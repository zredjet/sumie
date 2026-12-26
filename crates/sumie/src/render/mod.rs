//! 段 6：描く（architecture.md §3・§4.5・§8・ADR-13・ADR-38）。範囲と交わる項目だけを選び、行ごとに被覆を求めて塗る。
//! 範囲の画素は、全体を描いて同じ矩形を切り出したものとビット単位で同じ（点と辺は範囲に依らずに計画で決め、セルは辺の
//! 元の両端から閉じた式で求める）。

use crate::budget::{Budget, Estimate};
use crate::cancel::Cancel;
use crate::cost;
use crate::error::{Error, Invalid, InvalidReason, Stage};
use crate::filter::{PlanFilter, PlanPrim, Work};
use crate::mem::{MVec, Plain};
use crate::pixmap::PixmapMut;
use crate::plan::{
    FB_WORK, FE_WORK, IMAGE_KEEP_WORK, ITEM_CLIP_BEGIN, ITEM_CLIP_CHILD_BEGIN, ITEM_CLIP_CHILD_END, ITEM_CLIP_END,
    ITEM_CLIP_PAINT, ITEM_CLIP_POP, ITEM_CLIP_SET, ITEM_CLIP_TEXT, ITEM_FILTER_BEGIN, ITEM_FILTER_END,
    ITEM_IMAGE_BEGIN, ITEM_IMAGE_END, ITEM_MASK_BEGIN, ITEM_MASK_END, ITEM_POP, ITEM_PUSH, Plan, PlanMask,
    RenderOptions, effect_layer, filter_frame, pay_layout,
    text::{PlanGlyph, PlanShape, TextTables, glyph_frame},
};
use crate::raster::{Edge, PixelBox, Scan, coverage_alpha, fill_region};
use crate::tree::Tree;

/// 画素の範囲（`x`・`y` から幅 `width`・高さ `height`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// 描く途中の開いた層（置き場の中の位置と長さ・範囲で切った矩形・不透明度・混ぜ方）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct OpenLayer {
    off: u64,
    len: u64,
    b: PixelBox,
    op8: u8,
    blend: u8,
    /// 1 画素のバイト数（群と mask の層 4、clip の被覆の層 1）と、積んだ項目の種類
    bpp: u8,
    kind: u8,
    /// mask の番号（[`Plan::masks`]）。feImage の層（[`ITEM_IMAGE_BEGIN`]）は filter の頭からのプリミティブの番号
    mask: u32,
    /// 範囲で切る前の層の矩形の左上（グラデーションのディザの位置の原点。範囲に依らない。ADR-143）
    origin: [i64; 2],
}

impl Plain for OpenLayer {}

impl OpenLayer {
    fn range(&self) -> core::ops::Range<usize> {
        let off = usize::try_from(self.off).unwrap_or(usize::MAX);
        off..off.saturating_add(usize::try_from(self.len).unwrap_or(0))
    }

    /// 被覆の層の画素 (x, y) の値（矩形の外は 0）。
    fn coverage(&self, buf: &[u8], x: i64, y: i64) -> u32 {
        if x < self.b.x0 || x >= self.b.x1 || y < self.b.y0 || y >= self.b.y1 {
            return 0;
        }
        let w = usize::try_from(self.b.width()).unwrap_or(0);
        let i = usize::try_from(y.saturating_sub(self.b.y0))
            .unwrap_or(0)
            .saturating_mul(w)
            .saturating_add(usize::try_from(x.saturating_sub(self.b.x0)).unwrap_or(0));
        u32::from(buf.get(i).copied().unwrap_or(0))
    }
}

/// 据えた clip の被覆の層を上から飛ばした描く先（なければ出力）と、掛ける被覆（いちばん上の据えた層。下の据えた層と掛け
/// 合わせてある。ADR-131）。
fn target_of(live: &[OpenLayer]) -> (Option<OpenLayer>, Option<OpenLayer>) {
    let clip = live.last().copied().filter(|l| l.kind == ITEM_CLIP_SET);
    let target = live.iter().rev().find(|l| l.kind != ITEM_CLIP_SET).copied();
    (target, clip)
}

/// filter の中身の層の上に残した feImage の層の並び（`base` は置き場の中の、残した層の画素の始まり。M4 の単位 E1c）。
struct Parked<'a> {
    layers: &'a [OpenLayer],
    base: u64,
}

impl crate::filter::LayerArr for Parked<'_> {
    fn layer(&self, k: usize) -> Option<(u32, PixelBox, usize, usize)> {
        let l = self.layers.get(k)?;
        let off = usize::try_from(l.off.checked_sub(self.base)?).ok()?;
        Some((l.mask, l.b, off, usize::try_from(l.len).ok()?))
    }
}

/// data: の画像の feImage の画素を、計画の塗りと画像の段から引く（[`crate::filter::Rasters`]。M4 の単位 E1c）。
struct PlanRasters<'a> {
    shaders: &'a [crate::paint::grad::Shader],
    levels: &'a [crate::plan::image::PlanLevel],
    px: &'a [u8],
}

impl crate::filter::Rasters for PlanRasters<'_> {
    fn sample(&self, shader: u32, x: i64, y: i64) -> Option<[u8; 4]> {
        crate::plan::image::shade(self.shaders.get(shader as usize)?, self.levels, self.px, x, y)
    }
}

/// 置き場の `off` から `len` バイトを 0 で埋める（塊ごとに払う）。
fn zero(arena: &mut [u8], off: usize, len: usize, budget: &Budget<'_>) -> Result<(), Error> {
    let step = crate::budget::chunk_len(1).saturating_mul(cost::FILL_BYTES_PER_UNIT as usize);
    let mut i = 0usize;
    while i < len {
        let end = i.saturating_add(step).min(len);
        budget.spend(cost::fill((end.saturating_sub(i)) as u64))?;
        if let Some(part) = arena.get_mut(off.saturating_add(i)..off.saturating_add(end)) {
            part.fill(0);
        }
        i = end;
    }
    Ok(())
}

/// 据える被覆 `top` に、下の据えた被覆 `below`（同じ描く先）を掛け合わせる（矩形の外の下の被覆は 0。行ごとに塊で払う。
/// ADR-131）。
fn combine_clip(top: &OpenLayer, below: &OpenLayer, arena: &mut [u8], budget: &Budget<'_>) -> Result<(), Error> {
    let w = usize::try_from(top.b.width()).unwrap_or(0);
    let r_t = top.range();
    let (head, tail) = arena.split_at_mut_checked(r_t.start).unwrap_or((&mut [], &mut []));
    let low = head.get(below.range()).unwrap_or(&[]);
    let dst = tail.get_mut(..r_t.len()).unwrap_or(&mut []);
    let step = crate::budget::chunk_len(cost::CLIP_PIXEL).max(1);
    for (k, y) in (top.b.y0..top.b.y1).enumerate() {
        budget.spend(cost::OP_STEP)?;
        let mut x = 0usize;
        while x < w {
            let n = step.min(w.saturating_sub(x));
            budget.spend((n as u64).saturating_mul(cost::CLIP_PIXEL))?;
            for i in x..x.saturating_add(n) {
                let at = k.saturating_mul(w).saturating_add(i);
                let m = below.coverage(low, top.b.x0.saturating_add(i as i64), y);
                if let Some(v) = dst.get_mut(at) {
                    *v = u8::try_from(crate::paint::div255(u32::from(*v).saturating_mul(m))).unwrap_or(u8::MAX);
                }
            }
            x = x.saturating_add(n);
        }
    }
    Ok(())
}

/// clip・mask の層 `l` を下ろして、1 つ下の層 `target`（同じ矩形）に掛ける（ADR-123）：子 1 つの被覆は下の被覆と
/// 1 − (1 − a)(1 − b) で重ね、clip の被覆は下の層の各成分に掛け、mask は輝度か α に直して領域で切ってから掛ける。行ごとに、
/// 画素は塊ごとに払う。
fn apply_effect(
    kind: u8,
    l: &OpenLayer,
    target: &OpenLayer,
    mask: Option<PlanMask>,
    arena: &mut [u8],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let w = usize::try_from(l.b.width()).unwrap_or(0);
    let per = if kind == ITEM_MASK_END { cost::MASK_PIXEL } else { cost::CLIP_PIXEL };
    let step = crate::budget::chunk_len(per).max(1);
    let src_bpp = usize::from(l.bpp);
    let dst_bpp = usize::from(target.bpp);
    let r_l = l.range();
    let (head, tail) = arena.split_at_mut_checked(r_l.start).unwrap_or((&mut [], &mut []));
    let src = tail.get(..r_l.len()).unwrap_or(&[]);
    let dst = head.get_mut(target.range()).unwrap_or(&mut []);
    for (k, y) in (l.b.y0..l.b.y1).enumerate() {
        budget.spend(cost::OP_STEP.saturating_mul(2))?;
        let row = k.saturating_mul(w);
        let mut x = 0usize;
        while x < w {
            let n = step.min(w.saturating_sub(x));
            budget.spend((n as u64).saturating_mul(per))?;
            for i in x..x.saturating_add(n) {
                let p = row.saturating_add(i);
                let s = src
                    .get(p.saturating_mul(src_bpp)..p.saturating_mul(src_bpp).saturating_add(src_bpp))
                    .unwrap_or(&[]);
                let d = dst.get_mut(p.saturating_mul(dst_bpp)..p.saturating_mul(dst_bpp).saturating_add(dst_bpp));
                let Some(d) = d else { continue };
                let v = match kind {
                    ITEM_MASK_END => match mask {
                        Some(m) => mask_value(s, &m, l.b.x0.saturating_add(i as i64), y),
                        None => 0,
                    },
                    _ => u32::from(s.first().copied().unwrap_or(0)),
                };
                if kind == ITEM_CLIP_CHILD_END {
                    // 子 1 つの被覆を下の被覆と重ねる（下は被覆の層）
                    if let Some(a) = d.first_mut() {
                        let b = u32::from(*a);
                        let o = b.saturating_add(v).saturating_sub(crate::paint::div255(b.saturating_mul(v)));
                        *a = u8::try_from(o.min(255)).unwrap_or(u8::MAX);
                    }
                } else {
                    for c in d.iter_mut() {
                        *c = u8::try_from(crate::paint::div255(u32::from(*c).saturating_mul(v))).unwrap_or(u8::MAX);
                    }
                }
            }
            x = x.saturating_add(n);
        }
    }
    Ok(())
}

/// mask の層の画素 `s`（乗算済みの RGBA）の値（0〜255）。画素の中心が領域の外なら 0（画素の中心で切る。中心が縁に乗るときは
/// 左と上の縁は外、右と下の縁は内：Chrome と同じ。ADR-114 (7)・ADR-124）。
/// 輝度は Rec.709 の実数の重みで乗算済みの 8 ビットから 1 度だけ丸める（linearRGB の mask は木を作る段が中身の色を直して
/// 描いたので、ここでは直さない。ADR-125 (6)）。mask-type: alpha は α（ADR-114 (8)）。
fn mask_value(s: &[u8], m: &PlanMask, x: i64, y: i64) -> u32 {
    if m.ok == 0 {
        return 0;
    }
    let p = m.inv.apply(crate::geom::Point::new(x as f64 + 0.5, y as f64 + 0.5));
    let inside = p.x > m.rect.x0 && p.x <= m.rect.x1 && p.y > m.rect.y0 && p.y <= m.rect.y1;
    if !inside {
        return 0;
    }
    let ch = |k: usize| f64::from(s.get(k).copied().unwrap_or(0));
    let a = ch(3);
    if m.alpha != 0 {
        return a as u32;
    }
    if a <= 0.0 {
        return 0;
    }
    // 乗算済みの値の輝度（linearRGB の mask は中身の色を直して描いた。ADR-125）
    let lum = 0.2126 * ch(0) + 0.7152 * ch(1) + 0.0722 * ch(2);
    let r = crate::math::clamp(lum, 0.0, 255.0).round();
    if r.is_nan() { 0 } else { r as u32 }
}

/// 範囲で切った層の積み上げの山（バイト）と深さ、走査の置き場の幅（範囲の幅と filter の層の中身の要る範囲の幅の最大）、
/// filter の層の行の置き場 1 本の長さ（M4 の単位 D2）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct LayerNeeds {
    peak: u64,
    depth: u64,
    scan_width: u64,
    row_len: u64,
}

fn argument() -> Error {
    Error::Invalid(Invalid { reason: InvalidReason::Argument, position: None })
}

/// 描く段が読む計画の表（描く木の項目か、タイル 1 枚の中身の項目。タイルの画素は描き終えたものだけ。C4）。
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    pub(crate) items: &'a [crate::plan::DrawItem],
    pub(crate) edges: &'a [crate::raster::Edge],
    pub(crate) masks: &'a [PlanMask],
    pub(crate) shaders: &'a [crate::paint::grad::Shader],
    pub(crate) stops: &'a [crate::paint::grad::PlanStop],
    pub(crate) tiles: &'a [crate::plan::tile::PlanTile],
    pub(crate) tile_px: &'a [u8],
    /// 画像の段とその画素（C7）
    pub(crate) levels: &'a [crate::plan::image::PlanLevel],
    pub(crate) level_px: &'a [u8],
    pub(crate) max_item_edges: u64,
    pub(crate) background: [u8; 4],
    pub(crate) limits: crate::limits::RenderLimits,
    /// filter の使い・プリミティブ・入力と、プリミティブの数の最大・filter の層の入れ子の深さの最大（M4 の単位 D2）
    pub(crate) filters: &'a [PlanFilter],
    pub(crate) fprims: &'a [PlanPrim],
    pub(crate) finputs: &'a [u32],
    /// filter の色の段の表（M4 の単位 E1a）
    pub(crate) fcolors: &'a [crate::filter::ColorOp],
    /// プリミティブの f32 の表（feConvolveMatrix の核など。M4 の単位 E2b）
    pub(crate) fkernels: &'a [f32],
    pub(crate) max_fprims: u64,
    pub(crate) filter_depth: u64,
    /// 置いた字と字の型（M5 の単位 P）
    pub(crate) text: &'a TextTables,
}

impl Plan {
    /// 描く木の項目の表。
    pub(crate) fn view(&self) -> View<'_> {
        View {
            items: self.items.as_slice().get(..self.main_items as usize).unwrap_or(&[]),
            edges: self.edges.as_slice(),
            masks: self.masks.as_slice(),
            shaders: self.shaders.as_slice(),
            stops: self.stops.as_slice(),
            tiles: self.tiles.as_slice(),
            tile_px: self.tile_px.as_slice(),
            levels: self.levels.as_slice(),
            level_px: self.level_px.as_slice(),
            max_item_edges: self.max_item_edges,
            background: self.background,
            limits: self.limits,
            filters: self.filters.as_slice(),
            fprims: self.fprims.as_slice(),
            finputs: self.finputs.as_slice(),
            fcolors: self.fcolors.as_slice(),
            fkernels: self.fkernels.as_slice(),
            max_fprims: self.max_fprims,
            filter_depth: self.filter_depth,
            text: &self.text,
        }
    }

    /// 範囲を描く見積もり（範囲が全体に含まれるなら `RenderEstimate.render` を超えない。FR-OUT-06）。手間は `render_region` を呼んだときの全体：
    /// 始めに見積もりをもう 1 度走らせるので、その分を足す（上限と比べるのは本体の手間だけ）。
    pub fn estimate_region(&self, rect: PixelRect, cancel: &dyn Cancel) -> Result<Estimate, Error> {
        let mut own = crate::doc::Watch::default();
        let est = self.estimate_region_watch(rect, cancel, &mut own)?;
        Ok(Estimate { work: est.work.saturating_add(own.work), ..est })
    }

    /// [`Plan::estimate_region`] と同じに見積もり、描く本体の見積もり（中で走らせる見積もりの手間を足す前の値）を返す。見積もりの段の勘定
    /// （手間と、filter の層の置き場の確保）を `watch` に書く（試験とファズが確保の合計を照らす）。
    pub(crate) fn estimate_region_watch(
        &self,
        rect: PixelRect,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<Estimate, Error> {
        let r = self.region(rect)?;
        Ok(self.view().estimate_in(r, cancel, watch)?.0)
    }
}

/// filter の層の要る範囲の積み上げとプリミティブの箱（範囲の見積もりと描く段。M4 の単位 D2）。
struct FxBufs<'b> {
    needs: MVec<'b, PixelBox>,
    work: MVec<'b, Work>,
}

impl View<'_> {
    /// filter の層の置き場（filter がなければ取らない）。
    fn fx_bufs<'b>(&self, budget: &'b Budget<'b>) -> Result<FxBufs<'b>, Error> {
        if self.filter_depth == 0 && self.max_fprims == 0 {
            return Ok(FxBufs { needs: MVec::new(budget), work: MVec::new(budget) });
        }
        let c = |n: u64| usize::try_from(n).map_err(|_| budget.too_large());
        Ok(FxBufs {
            needs: MVec::with_capacity(budget, c(self.filter_depth)?)?,
            work: MVec::with_capacity(budget, c(self.max_fprims)?)?,
        })
    }

    /// 項目の filter（`edges[0]` の番号）とそのプリミティブ。
    fn fx_of(&self, it: &crate::plan::DrawItem) -> Option<(PlanFilter, &[PlanPrim])> {
        let f = self.filters.get(it.edges[0] as usize).copied()?;
        let s = f.prims[0] as usize;
        Some((f, self.fprims.get(s..s.saturating_add(f.prims[1] as usize)).unwrap_or(&[])))
    }

    /// FB：今の要る範囲 `need` から範囲のプリミティブの箱を求め、中身の要る範囲（∩ 計画の中身の矩形）を返して積む。払うのは
    /// [`crate::filter::region_work`] の内。
    fn fx_begin(
        &self,
        it: &crate::plan::DrawItem,
        need: PixelBox,
        fx: &mut FxBufs<'_>,
        budget: &Budget<'_>,
    ) -> Result<PixelBox, Error> {
        let s = match self.fx_of(it) {
            Some((f, prims)) => {
                let src = crate::filter::region(&f, prims, self.finputs, need, &mut fx.work, budget)?;
                let s = src.intersect(&it.pixel_box());
                if s.is_empty() { PixelBox::EMPTY } else { s }
            }
            None => PixelBox::EMPTY,
        };
        fx.needs.push(s)?;
        Ok(s)
    }

    /// FE：中身の要る範囲を下ろし、外の要る範囲（なければ範囲 `r`）から範囲のプリミティブの箱を求め直す。filter と
    /// プリミティブ・中身の要る範囲・外の要る範囲を返す。
    fn fx_end<'v>(
        &'v self,
        it: &crate::plan::DrawItem,
        r: PixelBox,
        fx: &mut FxBufs<'_>,
        budget: &Budget<'_>,
    ) -> Result<(PlanFilter, &'v [PlanPrim], PixelBox, PixelBox), Error> {
        let s = fx.needs.pop().unwrap_or(PixelBox::EMPTY);
        let outer = fx.needs.last().copied().unwrap_or(r);
        let Some((f, prims)) = self.fx_of(it) else {
            fx.work.clear();
            return Ok((PlanFilter::EMPTY, &[], s, outer));
        };
        crate::filter::region(&f, prims, self.finputs, outer, &mut fx.work, budget)?;
        Ok((f, prims, s, outer))
    }

    /// 要素を指す feImage の層の始め：外の要る範囲（filter の中身の要る範囲の 1 つ下。なければ範囲 `r`）から範囲の
    /// プリミティブの箱を求め直し、層の箱（そのプリミティブの区域 ∩ 計画の層の和の矩形）を要る範囲として積んで返す。払うのは
    /// [`crate::filter::region_work`] の内（M4 の単位 E1c）。
    fn fx_image(
        &self,
        it: &crate::plan::DrawItem,
        r: PixelBox,
        fx: &mut FxBufs<'_>,
        budget: &Budget<'_>,
    ) -> Result<PixelBox, Error> {
        let outer = fx.needs.len().checked_sub(2).and_then(|i| fx.needs.as_slice().get(i)).copied().unwrap_or(r);
        let z = match self.fx_of(it) {
            Some((f, prims)) => {
                crate::filter::region(&f, prims, self.finputs, outer, &mut fx.work, budget)?;
                let zone = fx.work.as_slice().get(it.edges[1] as usize).map_or(PixelBox::EMPTY, |w| w.zone);
                let z = zone.intersect(&it.pixel_box());
                if z.is_empty() { PixelBox::EMPTY } else { z }
            }
            None => PixelBox::EMPTY,
        };
        fx.needs.push(z)?;
        Ok(z)
    }

    /// 項目の辺。
    pub(crate) fn edges_of(&self, it: &crate::plan::DrawItem) -> &[crate::raster::Edge] {
        let start = it.edges[0] as usize;
        self.edges.get(start..start.saturating_add(it.edge_count() as usize)).unwrap_or(&[])
    }

    /// 項目の辺のうち、画素の行の範囲 `b` にかかりうるもの（[`Plan::region_edges`] と同じ）。
    pub(crate) fn region_edges(
        &self,
        it: &crate::plan::DrawItem,
        b: &PixelBox,
        budget: &Budget<'_>,
    ) -> Result<&[crate::raster::Edge], Error> {
        crate::plan::region_edges_of(self.edges_of(it), it, b, budget)
    }

    /// 寄せた字の項目の、置いた字（M5 の単位 P）。
    fn glyphs_of(&self, it: &crate::plan::DrawItem) -> &[PlanGlyph] {
        let start = it.edges[0] as usize;
        self.text.glyphs.as_slice().get(start..start.saturating_add(it.edges[1] as usize)).unwrap_or(&[])
    }

    /// 置いた字 `g` の型と、範囲 `b` の中の画素の箱（字ごとの決まった手間を払う。空の箱なら描かない）。
    fn glyph_at(
        &self,
        g: &PlanGlyph,
        b: &PixelBox,
        budget: &Budget<'_>,
    ) -> Result<Option<(&PlanShape, PixelBox)>, Error> {
        budget.spend(cost::GLYPH_DRAW)?;
        let Some(s) = self.text.shapes.as_slice().get(g.shape as usize) else { return Ok(None) };
        let own = s.placed_box(g).intersect(b);
        Ok((!own.is_empty()).then_some((s, own)))
    }

    /// 塗りの画素 1 つの、塗りの色と据えた被覆の手間（単色で被覆がなければ 0）。
    fn per_pixel(&self, it: &crate::plan::DrawItem) -> u64 {
        let clip = if it.under_clip != 0 { cost::CLIP_PIXEL } else { 0 };
        let shade = |sh: &crate::paint::grad::Shader| {
            crate::plan::shader_cost(sh.kind, u64::from(sh.stops[1]), sh.linear_rgb != 0)
        };
        self.shaders.get(it.shader as usize).map_or(0, shade).saturating_add(clip)
    }

    /// 範囲 `r` を描く見積もりと、範囲で切った層の積み上げの山（バイト）と深さ（描く段が置き場を取る大きさ）。`r` は描く木の
    /// 範囲の要る範囲（計画の要る範囲の内。負の原点を持ちうる）で、項目と層の矩形をこれで切る（ADR-204）。
    pub(crate) fn estimate_in(
        &self,
        r: PixelBox,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<(Estimate, LayerNeeds), Error> {
        let budget = Budget::new(Stage::Estimate, self.limits.estimate_work, self.limits.estimate_bytes, cancel);
        let res = self.estimate_body(r, &budget);
        *watch = crate::doc::Watch::of(&budget);
        res
    }

    /// [`View::estimate_in`] の本体（見積もりの段の Budget `budget` で払い、filter の層の置き場を取る）。
    pub(crate) fn estimate_body(&self, r: PixelBox, budget: &Budget<'_>) -> Result<(Estimate, LayerNeeds), Error> {
        let mut work = 0u64;
        // 層：範囲で切った層の積み上げの山と深さ（積む項目と下ろす項目は同じ矩形を持つ）
        let (mut cur, mut peak, mut depth, mut max_depth) = (0u64, 0u64, 0u64, 0u64);
        // filter の層（描く段と同じに要る範囲を積み、プリミティブの箱を求める。M4 の単位 D2）
        let mut fx = self.fx_bufs(budget_of(budget))?;
        // filter の層ごとの、残した feImage の層のバイト（描く段は開いた層の並びが持つ。M4 の単位 E1c）
        let mut parked: MVec<'_, u64> = MVec::new(budget_of(budget));
        if self.filter_depth > 0 {
            let n = usize::try_from(self.filter_depth).map_err(|_| budget.too_large())?;
            parked = MVec::with_capacity(budget_of(budget), n)?;
        }
        let (mut scan_width, mut row_len) = (r.width(), 0u64);
        for it in self.items {
            budget.spend(cost::OP_STEP)?;
            let need = fx.needs.last().copied().unwrap_or(r);
            let b = it.pixel_box().intersect(&need);
            match it.kind {
                ITEM_FILTER_BEGIN => {
                    let s = self.fx_begin(it, need, &mut fx, budget)?;
                    let (n, ni) = self.fx_of(it).map_or((0, 0), |(f, p)| (p.len() as u64, u64::from(f.ninputs)));
                    work = work
                        .saturating_add(FB_WORK)
                        .saturating_add(crate::filter::region_work(n, ni))
                        .saturating_add(cost::fill(s.area().saturating_mul(4)));
                    cur = cur.saturating_add(s.area().saturating_mul(4));
                    peak = peak.max(cur);
                    depth = depth.saturating_add(1);
                    max_depth = max_depth.max(depth);
                    scan_width = scan_width.max(s.width());
                    parked.push(0)?;
                    continue;
                }
                // 要素を指す feImage の層：filter の終わりまで残る（M4 の単位 E1c）
                ITEM_IMAGE_BEGIN => {
                    let z = self.fx_image(it, r, &mut fx, budget)?;
                    let (n, ni) = self.fx_of(it).map_or((0, 0), |(f, p)| (p.len() as u64, u64::from(f.ninputs)));
                    let bytes = z.area().saturating_mul(4);
                    work = work
                        .saturating_add(FB_WORK)
                        .saturating_add(crate::filter::region_work(n, ni))
                        .saturating_add(cost::fill(bytes));
                    cur = cur.saturating_add(bytes);
                    peak = peak.max(cur);
                    depth = depth.saturating_add(1);
                    max_depth = max_depth.max(depth);
                    scan_width = scan_width.max(z.width());
                    if let Some(p) = parked.as_mut_slice().last_mut() {
                        *p = p.saturating_add(bytes);
                    }
                    continue;
                }
                ITEM_IMAGE_END => {
                    fx.needs.pop();
                    continue;
                }
                ITEM_FILTER_END => {
                    let (f, prims, s, outer) = self.fx_end(it, r, &mut fx, budget)?;
                    let n = prims.len() as u64;
                    let ni = u64::from(f.ninputs);
                    pay_layout(budget, n.saturating_mul(2).saturating_add(ni))?;
                    let (slot_bytes, rl) = crate::filter::layout(prims, fx.work.as_slice());
                    // 区画は中身の層と残した feImage の層の後ろ
                    peak = peak.max(cur.saturating_add(slot_bytes.saturating_mul(u64::from(f.slots))));
                    let kept = u64::from(it.edges[1]);
                    cur = cur.saturating_sub(s.area().saturating_mul(4)).saturating_sub(parked.pop().unwrap_or(0));
                    depth = depth.saturating_sub(kept.saturating_add(1));
                    row_len = row_len.max(rl);
                    let fin = crate::filter::final_of(&f, prims.len(), fx.work.as_slice(), outer);
                    work = work
                        .saturating_add(FE_WORK)
                        .saturating_add(kept.saturating_mul(IMAGE_KEEP_WORK))
                        .saturating_add(crate::filter::region_work(n, ni))
                        .saturating_add(n.saturating_mul(crate::filter::LAYOUT_STEP))
                        .saturating_add(crate::filter::work_of(prims, self.finputs, fx.work.as_slice(), &fin));
                    continue;
                }
                ITEM_PUSH => {
                    work = work.saturating_add(crate::plan::LAYER_ITEM_WORK);
                    cur = cur.saturating_add(b.area().saturating_mul(4));
                    peak = peak.max(cur);
                    depth = depth.saturating_add(1);
                    max_depth = max_depth.max(depth);
                    if !b.is_empty() {
                        work = work.saturating_add(cost::layer_work(b.width(), b.height(), it.rule));
                    }
                    continue;
                }
                ITEM_CLIP_BEGIN | ITEM_CLIP_CHILD_BEGIN | ITEM_MASK_BEGIN => {
                    let (bpp, per) = effect_layer(it.kind);
                    work = work.saturating_add(crate::plan::LAYER_ITEM_WORK).saturating_add(cost::effect_work(
                        b.width(),
                        b.height(),
                        bpp,
                        per,
                    ));
                    cur = cur.saturating_add(b.area().saturating_mul(bpp));
                    peak = peak.max(cur);
                    depth = depth.saturating_add(1);
                    max_depth = max_depth.max(depth);
                    continue;
                }
                ITEM_POP | ITEM_MASK_END => {
                    cur = cur.saturating_sub(b.area().saturating_mul(4));
                    depth = depth.saturating_sub(1);
                    // 据えた clip の下の合成は画素ごとに被覆を掛ける（ADR-131）
                    if it.under_clip != 0 {
                        work = work.saturating_add(b.area().saturating_mul(cost::CLIP_PIXEL));
                    }
                    continue;
                }
                ITEM_CLIP_CHILD_END | ITEM_CLIP_END | ITEM_CLIP_POP => {
                    cur = cur.saturating_sub(b.area());
                    depth = depth.saturating_sub(1);
                    continue;
                }
                // 据える：残す（下の据えた被覆と掛け合わせる手間。ADR-131）
                ITEM_CLIP_SET => {
                    work = work.saturating_add(cost::OP_STEP.saturating_mul(4)).saturating_add(
                        b.height()
                            .saturating_mul(cost::OP_STEP)
                            .saturating_add(b.area().saturating_mul(cost::CLIP_PIXEL)),
                    );
                    continue;
                }
                _ => {}
            }
            // 寄せた字：字ごとの決まった手間と、範囲の中の箱に型を描く手間（M5 の単位 P）
            if it.is_glyphs() {
                if b.is_empty() {
                    continue;
                }
                let per = self.per_pixel(it);
                for g in self.glyphs_of(it) {
                    work = work.saturating_add(cost::GLYPH_DRAW);
                    if let Some((s, own)) = self.glyph_at(g, &b, budget)? {
                        work = work.saturating_add(s.draw_work(&own)).saturating_add(own.area().saturating_mul(per));
                    }
                }
                continue;
            }
            // 細い線：範囲にかかりうる区間ごとの決まった手間、範囲の中で回る列ごとの手間、列ごとに 2 画素まで置く手間（据えた
            // clip の被覆とグラデーションの色は置く回ごと。ADR-183）。全体の範囲なら計画が数えた列の数
            if it.is_hair() {
                if b.is_empty() {
                    continue;
                }
                let mut per = cost::PAINT_PIXEL;
                if it.under_clip != 0 {
                    per = per.saturating_add(cost::CLIP_PIXEL);
                }
                if let Some(sh) = self.shaders.get(it.shader as usize) {
                    per = per.saturating_add(crate::plan::shader_cost(
                        sh.kind,
                        u64::from(sh.stops[1]),
                        sh.linear_rgb != 0,
                    ));
                }
                let whole = b == it.pixel_box();
                let edges = if whole { self.edges_of(it) } else { self.region_edges(it, &b, budget)? };
                let steps = if whole {
                    it.cells
                } else {
                    let mut steps = 0u64;
                    for e in edges {
                        budget.spend(crate::raster::hair::HAIR_SEGMENT)?;
                        steps = steps.saturating_add(crate::raster::hair::hair_steps(e, &b));
                    }
                    steps
                };
                work = work
                    .saturating_add((edges.len() as u64).saturating_mul(crate::raster::hair::HAIR_SEGMENT))
                    .saturating_add(steps.saturating_mul(crate::raster::hair::HAIR_STEP))
                    .saturating_add(steps.saturating_mul(2).saturating_mul(per))
                    .saturating_add(crate::plan::region_search(u64::from(it.edge_count())));
                continue;
            }
            // 据えた clip の下の塗りは画素ごとに被覆を掛ける（ADR-131）
            if it.under_clip != 0 {
                work = work.saturating_add(b.area().saturating_mul(cost::CLIP_PIXEL));
            }
            // グラデーションの塗りは画素ごとに色を求める（C3）
            if let Some(sh) = self.shaders.get(it.shader as usize) {
                work = work.saturating_add(b.area().saturating_mul(crate::plan::shader_cost(
                    sh.kind,
                    u64::from(sh.stops[1]),
                    sh.linear_rgb != 0,
                )));
            }
            if b.is_empty() {
                continue;
            }
            // 範囲の行にかかりうる辺だけ（2 分の探索で選ぶ）の、範囲の行の中の行とセルの上限（§6.1）。全体の範囲なら計画が
            // 項目ごとに数えた上限と同じ
            let edges = if b == it.pixel_box() { self.edges_of(it) } else { self.region_edges(it, &b, budget)? };
            let (cells, rows, crossings, started, skipped) = if b == it.pixel_box() {
                (it.cells, it.edge_rows, it.crossings, edges.len() as u64, 0u64)
            } else {
                // 範囲の右の外の辺は足さない（描く段と同じ判定。`raster::skips_right`）
                let right = b.x1.saturating_mul(crate::raster::ONE);
                let (mut cells, mut rows, mut crossings, mut started, mut skipped) = (0u64, 0u64, 0u64, 0u64, 0u64);
                for e in edges {
                    budget.spend(cost::OP_STEP)?;
                    if crate::raster::skips_right(e, right) {
                        skipped = skipped.saturating_add(1);
                        continue;
                    }
                    let (er, ec, ex) = crate::plan::item_bounds(e, &b);
                    cells = cells.saturating_add(ec);
                    rows = rows.saturating_add(er);
                    crossings = crossings.saturating_add(ex);
                    started = started.saturating_add(1);
                }
                (cells, rows, crossings, started, skipped)
            };
            // 副走査線の手間は交わりの数で（ADR-103・ADR-104）
            work = work
                .saturating_add(b.height().saturating_mul(crate::plan::row_work(b.width())))
                .saturating_add(started.saturating_mul(crate::plan::EDGE_START_WORK))
                .saturating_add(skipped.saturating_mul(cost::OP_STEP))
                .saturating_add(rows.saturating_mul(crate::plan::EDGE_ROW_WORK))
                .saturating_add(crossings.saturating_mul(cost::SUB_CROSS_WORK))
                .saturating_add(cells.saturating_mul(cost::RASTER_CELL))
                .saturating_add(cost::raster_spans(cells, b.height(), b.width()))
                .saturating_add(crate::plan::region_search(u64::from(it.edge_count())));
        }
        drop((fx, parked));
        let (frame, peak_bytes) =
            crate::plan::render_frame(r.width(), r.height(), scan_width, self.max_item_edges, self.items.len() as u64);
        let bg = crate::plan::background_work(self.background, r.width().saturating_mul(r.height()));
        let (lw, lb) = crate::plan::layer_frame(peak, max_depth);
        let (xw, xb) = filter_frame(row_len, self.max_fprims, self.filter_depth);
        let (tw, tb) = glyph_frame(self.text.max_shape);
        let est = Estimate {
            work: work
                .saturating_add(frame)
                .saturating_add(bg)
                .saturating_add(lw)
                .saturating_add(xw)
                .saturating_add(tw),
            peak_bytes: peak_bytes.saturating_add(lb).saturating_add(xb).saturating_add(tb),
            result_bytes: 0,
        };
        Ok((est, LayerNeeds { peak, depth: max_depth, scan_width, row_len }))
    }
}

impl Plan {
    /// 全体を描く（出力は計画の大きさ）。
    pub fn render(&self, out: &mut PixmapMut<'_>, cancel: &dyn Cancel) -> Result<(), Error> {
        let rect = PixelRect { x: 0, y: 0, width: self.width, height: self.height };
        self.render_region(rect, out, cancel)
    }

    /// 範囲を描く（出力は範囲の大きさ）。全体の描画の同じ矩形とビット単位で同じ（ADR-13）。
    pub fn render_region(&self, rect: PixelRect, out: &mut PixmapMut<'_>, cancel: &dyn Cancel) -> Result<(), Error> {
        self.render_region_watch(rect, out, cancel, &mut crate::doc::Watch::default())
    }

    /// [`Plan::render_region`] と同じに描き、描く段の勘定の見張りの値を `watch` に書く（試験とファズが実際の山で照らす）。
    pub(crate) fn render_region_watch(
        &self,
        rect: PixelRect,
        out: &mut PixmapMut<'_>,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<(), Error> {
        let r = self.region(rect)?;
        if out.width != rect.width || out.height != rect.height {
            return Err(argument());
        }
        let view = self.view();
        let mut ew = crate::doc::Watch::default();
        let estimated = view.estimate_in(r, cancel, &mut ew);
        *watch = ew;
        let (est, needs) = estimated?;
        if est.work > self.limits.render_work {
            return Err(Error::limit(crate::error::Resource::Work, est.work, self.limits.render_work, Stage::Render));
        }
        if est.peak_bytes > self.limits.temp_bytes {
            return Err(Error::limit(
                crate::error::Resource::Memory,
                est.peak_bytes,
                self.limits.temp_bytes,
                Stage::Render,
            ));
        }
        let budget = Budget::new(Stage::Render, est.work, est.peak_bytes, cancel);
        let res = view.render_in(&budget, r, needs, out);
        *watch = ew.then(&crate::doc::Watch::of(&budget));
        res
    }

    /// 範囲を確かめて画素の矩形にする（空・キャンバスの外は呼び手の誤り）。
    fn region(&self, rect: PixelRect) -> Result<PixelBox, Error> {
        let x1 = u64::from(rect.x).saturating_add(u64::from(rect.width));
        let y1 = u64::from(rect.y).saturating_add(u64::from(rect.height));
        if rect.width == 0 || rect.height == 0 || x1 > u64::from(self.width) || y1 > u64::from(self.height) {
            return Err(argument());
        }
        Ok(PixelBox { x0: i64::from(rect.x), y0: i64::from(rect.y), x1: x1 as i64, y1: y1 as i64 })
    }
}

impl View<'_> {
    /// 出力を透明にして、背景を置く（描く段の本体の積み上げの枠を小さくするため分ける）。
    #[inline(never)]
    fn clear_out(&self, out: &mut PixmapMut<'_>, budget: &Budget<'_>) -> Result<(), Error> {
        // 出力を透明にする（行ごとに、塊に分けて払う）
        let row_len = (out.width as usize).saturating_mul(4);
        let step = crate::budget::chunk_len(1).saturating_mul(cost::FILL_BYTES_PER_UNIT as usize);
        for y in 0..out.height as usize {
            budget.spend(cost::OP_STEP)?;
            let start = y.saturating_mul(out.stride);
            let mut i = 0usize;
            while i < row_len {
                let end = i.saturating_add(step).min(row_len);
                budget.spend(cost::fill((end.saturating_sub(i)) as u64))?;
                if let Some(part) = out.data.get_mut(start.saturating_add(i)..start.saturating_add(end)) {
                    for b in part.iter_mut() {
                        *b = 0;
                    }
                }
                i = end;
            }
        }
        // 背景（根の svg の background-color。透明な出力の上なので置くだけ。塊ごとに払う。ADR-97 (4)）
        if self.background[3] != 0 {
            let px_step = crate::budget::chunk_len(cost::PAINT_PIXEL);
            for y in 0..out.height as usize {
                let start = y.saturating_mul(out.stride);
                let mut x = 0usize;
                while x < out.width as usize {
                    let end = x.saturating_add(px_step).min(out.width as usize);
                    budget.spend((end.saturating_sub(x) as u64).saturating_mul(cost::PAINT_PIXEL))?;
                    let a = start.saturating_add(x.saturating_mul(4));
                    let b = start.saturating_add(end.saturating_mul(4));
                    for (k, v) in out.data.get_mut(a..b).into_iter().flatten().enumerate() {
                        *v = self.background.get(k & 3).copied().unwrap_or(0);
                    }
                    x = end;
                }
            }
        }
        Ok(())
    }

    /// 寄せた字の続き `it` を、1 字ずつ、型の辺をずらして塗る（重なった半透明の字は、重なった所が濃くなる。M5 の単位 P）。
    #[inline(never)]
    fn fill_glyphs(
        &self,
        it: &crate::plan::DrawItem,
        b: &PixelBox,
        scan: &mut Scan<'_>,
        placed: &mut [Edge],
        budget: &Budget<'_>,
        span: &mut dyn FnMut(i64, i64, u64, i64) -> Result<(), Error>,
    ) -> Result<(), Error> {
        for g in self.glyphs_of(it) {
            let Some((s, own)) = self.glyph_at(g, b, budget)? else { continue };
            let from = s.edges[0] as usize;
            let shape = self.edges.get(from..from.saturating_add(s.edges[1] as usize)).unwrap_or(&[]);
            let edges = g.shift(shape, placed, budget)?;
            fill_region(edges, it.fill_rule(), true, own, scan, budget, span)?;
        }
        Ok(())
    }

    /// 描く段の本体（`budget` は範囲の見積もりを上限にしたもの。`r` は [`View::estimate_in`] と同じ範囲の要る範囲で、出力の
    /// 左上の画素）。
    pub(crate) fn render_in(
        &self,
        budget: &Budget<'_>,
        r: PixelBox,
        needs: LayerNeeds,
        out: &mut PixmapMut<'_>,
    ) -> Result<(), Error> {
        let budget = budget_of(budget);
        self.clear_out(out, budget)?;
        let LayerNeeds { peak, depth: max_depth, scan_width, row_len } = needs;
        // 走査の置き場は範囲と filter の層の中身の要る範囲の幅の最大で取り、窓を今の要る範囲にする（M4 の単位 D2）
        let width = usize::try_from(scan_width.max(r.width())).map_err(|_| argument())?;
        let max_edges = usize::try_from(self.max_item_edges).map_err(|_| budget.too_large())?;
        let mut scan = Scan::new(r.x0, width, max_edges, budget)?;
        scan.window(&r);
        // filter の層の置き場（要る範囲の積み上げ・プリミティブの箱・行の置き場 2 本。範囲の見積もりと同じ大きさ）
        let mut fx = self.fx_bufs(budget)?;
        let mut rows: MVec<'_, u64> = MVec::new(budget);
        if row_len > 0 {
            let n = usize::try_from(row_len.saturating_mul(2)).map_err(|_| budget.too_large())?;
            rows = MVec::with_capacity(budget, n)?;
            rows.resize_to(n, 0)?;
        }
        // 色の段の並び（読み手 1 つ分。段の数はプリミティブの数以下。M4 の単位 E1a）
        let mut levels: MVec<'_, crate::filter::Level> = MVec::new(budget);
        if self.max_fprims > 0 {
            levels = MVec::with_capacity(budget, usize::try_from(self.max_fprims).map_err(|_| budget.too_large())?)?;
        }
        // 層の置き場（範囲の見積もりが数えた、範囲で切った層の積み上げの山を 1 度だけ取る）
        let mut arena: MVec<'_, u8> = MVec::new(budget);
        let mut live: MVec<'_, OpenLayer> = MVec::new(budget);
        if peak > 0 || max_depth > 0 {
            arena = MVec::with_capacity(budget, usize::try_from(peak).map_err(|_| budget.too_large())?)?;
            arena.resize_to(arena.capacity(), 0)?;
            live = MVec::with_capacity(budget, usize::try_from(max_depth).map_err(|_| budget.too_large())?)?;
        }
        // 字の型の辺をずらして置く所（M5 の単位 P）
        let mut placed: MVec<'_, Edge> = MVec::new(budget);
        if self.text.max_shape > 0 {
            let n = usize::try_from(self.text.max_shape).map_err(|_| budget.too_large())?;
            placed = MVec::with_capacity(budget, n)?;
            placed.resize_to(n, Edge { x0: 0, y0: 0, x1: 0, y1: 0, dir: 0 })?;
        }
        for it in self.items {
            budget.spend(cost::OP_STEP)?;
            let need = fx.needs.last().copied().unwrap_or(r);
            let b = it.pixel_box().intersect(&need);
            match it.kind {
                // filter の層の始め：中身の要る範囲を求めて積み、中身の層（透明）を積む（M4 の単位 D2）
                ITEM_FILTER_BEGIN => {
                    let s = self.fx_open(it, need, &mut fx, &mut live, arena.as_mut_slice(), budget)?;
                    scan.window(&s);
                    continue;
                }
                // filter の層の終わり：中身の層を下ろし、プリミティブを求めて結果を下の層に写す
                ITEM_FILTER_END => {
                    let outer = self.fx_close(
                        it,
                        r,
                        &mut fx,
                        &mut live,
                        arena.as_mut_slice(),
                        (rows.as_mut_slice(), &mut levels),
                        budget,
                    )?;
                    scan.window(&outer);
                    continue;
                }
                // 要素を指す feImage の層の始め：層の箱を求めて積み、層（透明）を積む（M4 の単位 E1c）
                ITEM_IMAGE_BEGIN => {
                    let z = self.fx_image_open(it, r, &mut fx, &mut live, arena.as_mut_slice(), budget)?;
                    scan.window(&z);
                    continue;
                }
                // 層の終わり：層は filter の終わりまで残し、要る範囲を filter の中身のものに戻す
                ITEM_IMAGE_END => {
                    fx.needs.pop();
                    scan.window(&fx.needs.last().copied().unwrap_or(r));
                    continue;
                }
                ITEM_PUSH | ITEM_CLIP_BEGIN | ITEM_CLIP_CHILD_BEGIN | ITEM_MASK_BEGIN => {
                    let bpp: u64 = if it.kind == ITEM_PUSH || it.kind == ITEM_MASK_BEGIN { 4 } else { 1 };
                    let len = usize::try_from(b.area().saturating_mul(bpp)).map_err(|_| budget.too_large())?;
                    let off = live.last().map_or(0, |l| l.off.saturating_add(l.len));
                    let off_u = usize::try_from(off).map_err(|_| budget.too_large())?;
                    if !b.is_empty() {
                        budget.spend(cost::OP_STEP.saturating_mul(2))?;
                        zero(arena.as_mut_slice(), off_u, len, budget)?;
                    }
                    live.push(OpenLayer {
                        off,
                        len: len as u64,
                        b,
                        op8: it.color[3],
                        blend: it.rule,
                        bpp: bpp as u8,
                        kind: it.kind,
                        mask: it.edges[0],
                        origin: [it.bbox[0], it.bbox[1]],
                    })?;
                    continue;
                }
                ITEM_CLIP_CHILD_END | ITEM_CLIP_END | ITEM_MASK_END => {
                    let Some(l) = live.pop() else { continue };
                    let Some(target) = live.last().copied() else { continue };
                    if l.len > 0 {
                        budget.spend(cost::OP_STEP.saturating_mul(2))?;
                        let mask = self.masks.get(l.mask as usize).copied();
                        apply_effect(it.kind, &l, &target, mask, arena.as_mut_slice(), budget)?;
                    }
                    continue;
                }
                ITEM_POP => {
                    let Some(l) = live.pop() else { continue };
                    if l.len > 0 {
                        budget.spend(cost::OP_STEP.saturating_mul(2))?;
                        let (target, clip) = target_of(live.as_slice());
                        self.composite_layer(&l, target, clip, arena.as_mut_slice(), out, r, budget)?;
                    }
                    continue;
                }
                // 据える：下の据えた被覆（同じ描く先）と掛け合わせて残す（ADR-131）
                ITEM_CLIP_SET => {
                    let n = live.len();
                    if let Some(top) = live.as_mut_slice().last_mut() {
                        top.kind = ITEM_CLIP_SET;
                    }
                    let (Some(&top), Some(&below)) =
                        (live.as_slice().get(n.saturating_sub(1)), live.as_slice().get(n.saturating_sub(2)))
                    else {
                        continue;
                    };
                    if n >= 2 && below.kind == ITEM_CLIP_SET && top.len > 0 {
                        combine_clip(&top, &below, arena.as_mut_slice(), budget)?;
                    }
                    continue;
                }
                ITEM_CLIP_POP => {
                    live.pop();
                    continue;
                }
                _ => {}
            }
            if b.is_empty() {
                continue;
            }
            let color = it.color;
            // 描く先：開いた層（据えた clip の被覆の層は飛ばす。なければ出力）。層の矩形で切る（mask の層の中身は層の外へ
            // 描かない。ADR-123）。据えた被覆があれば、その矩形で切り、画素ごとに掛ける（ADR-131）
            let (target, clip) = target_of(live.as_slice());
            let b = match target {
                Some(l) => b.intersect(&l.b),
                None => b,
            };
            let b = match clip {
                Some(c) => b.intersect(&c.b),
                None => b,
            };
            if b.is_empty() {
                continue;
            }
            let clip_text = it.kind == ITEM_CLIP_TEXT;
            let clip_paint = clip_text || it.kind == ITEM_CLIP_PAINT;
            let shader = self.shaders.get(it.shader as usize);
            let stops = self.stops;
            let px_bytes = if clip_paint { 1usize } else { 4 };
            // 据えた被覆は描く先より上（置き場の後ろ）にある
            let split = clip.map_or(arena.len(), |c| usize::try_from(c.off).unwrap_or(usize::MAX).min(arena.len()));
            let (lo, hi) = arena.as_mut_slice().split_at_mut_checked(split).unwrap_or((&mut [], &mut []));
            let mask_buf: &[u8] = match clip {
                Some(c) => hi.get(..usize::try_from(c.len).unwrap_or(0)).unwrap_or(&[]),
                None => &[],
            };
            // グラデーションのディザの位置の原点（描く先の層の左上。出力ならキャンバスの原点。ADR-143）
            let origin = target.map_or((0, 0), |l| (l.origin[0], l.origin[1]));
            let (data, stride, ox, oy): (&mut [u8], usize, i64, i64) = match target {
                Some(l) => (
                    lo.get_mut(l.range()).unwrap_or(&mut []),
                    usize::try_from(l.b.width()).unwrap_or(0).saturating_mul(usize::from(l.bpp)),
                    l.b.x0,
                    l.b.y0,
                ),
                None => (&mut *out.data, out.stride, r.x0, r.y0),
            };

            // 行 y の x から len 画素に α `a` で塗る（塗りの被覆の区間と、細い線の画素の両方。ADR-183。細い線の単色は
            // Chrome の細い線の合成の式で重ねる。ADR-185）
            let blend = if it.is_hair() { crate::paint::blend_span_hair } else { crate::paint::blend_span };
            let mut paint = |x: i64, y: i64, len: u64, a: u8| -> Result<(), Error> {
                // 区間は描く先の矩形で切る（塗るのは範囲の行の全体の幅で求めた被覆なので、層の矩形より広い形は区間が
                // 層の外へはみ出す。画素の値は位置だけで決まる。ADR-123）
                let x0 = x.max(b.x0);
                let x1 = x.saturating_add(i64::try_from(len).unwrap_or(i64::MAX)).min(b.x1);
                if x1 <= x0 {
                    return Ok(());
                }
                let row = usize::try_from(y.saturating_sub(oy)).unwrap_or(0).saturating_mul(stride);
                let col = usize::try_from(x0.saturating_sub(ox)).unwrap_or(0).saturating_mul(px_bytes);
                let mut start = row.saturating_add(col);
                let mut left = usize::try_from(x1.saturating_sub(x0)).unwrap_or(0);
                // 塊ごとに払ってから合成する（中止を見ない間を間隔の内に。掃く・副走査線の前払いと同時に残るので塊は
                // 4 分の 1。単位 2 の 8 回目のレビュー）
                let per =
                    if clip.is_some() { cost::PAINT_PIXEL.saturating_add(cost::CLIP_PIXEL) } else { cost::PAINT_PIXEL };
                let per = match shader {
                    Some(sh) if !clip_paint => per.saturating_add(crate::plan::shader_cost(
                        sh.kind,
                        u64::from(sh.stops[1]),
                        sh.linear_rgb != 0,
                    )),
                    _ => per,
                };
                let step = (crate::budget::chunk_len(per) / 4).max(1);
                let mut px_x = x0;
                while left > 0 {
                    let k = left.min(step);
                    budget.spend((k as u64).saturating_mul(per))?;
                    let n = k.saturating_mul(px_bytes);
                    if let Some(px) = data.get_mut(start..start.saturating_add(n)) {
                        if clip_text {
                            // clip の字の被覆：直に描いた不透明な字の α と同じ
                            crate::paint::blend_span(px, [u8::MAX; 4], a);
                        } else if clip_paint {
                            // clip の図形の被覆：足して 255 で頭打ち（子の形の和。ADR-114 (6)）
                            for v in px.iter_mut() {
                                *v = v.saturating_add(a);
                            }
                        } else if let Some(sh) = shader {
                            // グラデーション：画素ごとの色（据えた被覆があれば掛ける。C3）
                            for i in 0..k {
                                let xi = px_x.saturating_add(i as i64);
                                let cov = match clip {
                                    Some(c) => {
                                        crate::paint::div255(u32::from(a).saturating_mul(c.coverage(mask_buf, xi, y)))
                                    }
                                    None => u32::from(a),
                                };
                                let at = i.saturating_mul(4);
                                if cov > 0
                                    && let Some(src) = if sh.kind == crate::tree::GRAD_PATTERN {
                                        crate::plan::tile::shade(sh, self.tiles, self.tile_px, xi, y)
                                    } else if sh.kind == crate::tree::GRAD_IMAGE {
                                        crate::plan::image::shade(sh, self.levels, self.level_px, xi, y)
                                    } else {
                                        crate::paint::grad::shade(sh, stops, origin, xi, y)
                                    }
                                    && let Some(one) = px.get_mut(at..at.saturating_add(4))
                                {
                                    crate::paint::blend_span(one, src, u8::try_from(cov).unwrap_or(u8::MAX));
                                }
                            }
                        } else if let Some(c) = clip {
                            // 据えた被覆を画素ごとに掛ける（Chrome は描くたびに掛ける。ADR-131）
                            for i in 0..k {
                                let m = c.coverage(mask_buf, px_x.saturating_add(i as i64), y);
                                let a2 = crate::paint::div255(u32::from(a).saturating_mul(m));
                                let at = i.saturating_mul(4);
                                if a2 > 0
                                    && let Some(one) = px.get_mut(at..at.saturating_add(4))
                                {
                                    blend(one, color, u8::try_from(a2).unwrap_or(u8::MAX));
                                }
                            }
                        } else {
                            blend(px, color, a);
                        }
                    }
                    start = start.saturating_add(n);
                    left = left.saturating_sub(k);
                    px_x = px_x.saturating_add(k as i64);
                }
                Ok(())
            };
            if it.is_hair() {
                // 細い線：範囲にかかりうる区間ごとに、範囲の中の画素を順に重ねる（ADR-183）
                for e in self.region_edges(it, &b, budget)? {
                    budget.spend(crate::raster::hair::HAIR_SEGMENT)?;
                    crate::raster::hair::hair_segment(e, &b, budget, &mut |x, y, a| paint(x, y, 1, a))?;
                }
                continue;
            }
            let mut span = |x: i64, y: i64, len: u64, cov: i64| {
                let a = coverage_alpha(cov);
                if a == 0 {
                    return Ok(());
                }
                paint(x, y, len, a)
            };
            if it.is_glyphs() {
                self.fill_glyphs(it, &b, &mut scan, placed.as_mut_slice(), budget, &mut span)?;
                continue;
            }
            fill_region(
                self.region_edges(it, &b, budget)?,
                it.fill_rule(),
                it.aa != 0,
                b,
                &mut scan,
                budget,
                &mut span,
            )?;
        }
        Ok(())
    }

    /// filter の層の始め：中身の要る範囲を求めて積み、中身の層（透明）を積む。中身の要る範囲を返す（描く段の本体の積み上げの
    /// 枠を小さくするため分ける。M4 の単位 D2）。
    #[inline(never)]
    fn fx_open(
        &self,
        it: &crate::plan::DrawItem,
        need: PixelBox,
        fx: &mut FxBufs<'_>,
        live: &mut MVec<'_, OpenLayer>,
        arena: &mut [u8],
        budget: &Budget<'_>,
    ) -> Result<PixelBox, Error> {
        let s = self.fx_begin(it, need, fx, budget)?;
        let len = usize::try_from(s.area().saturating_mul(4)).map_err(|_| budget.too_large())?;
        let off = live.last().map_or(0, |l| l.off.saturating_add(l.len));
        let off_u = usize::try_from(off).map_err(|_| budget.too_large())?;
        if !s.is_empty() {
            budget.spend(cost::OP_STEP.saturating_mul(2))?;
            zero(arena, off_u, len, budget)?;
        }
        live.push(OpenLayer {
            off,
            len: len as u64,
            b: s,
            op8: 255,
            blend: 0,
            bpp: 4,
            kind: ITEM_FILTER_BEGIN,
            mask: it.edges[0],
            origin: [it.bbox[0], it.bbox[1]],
        })?;
        Ok(s)
    }

    /// 要素を指す feImage の層の始め：層の箱を求めて要る範囲に積み、層（透明）を積む。層の箱を返す（描く段の本体の積み上げの
    /// 枠を小さくするため分ける。M4 の単位 E1c）。
    #[inline(never)]
    fn fx_image_open(
        &self,
        it: &crate::plan::DrawItem,
        r: PixelBox,
        fx: &mut FxBufs<'_>,
        live: &mut MVec<'_, OpenLayer>,
        arena: &mut [u8],
        budget: &Budget<'_>,
    ) -> Result<PixelBox, Error> {
        let z = self.fx_image(it, r, fx, budget)?;
        let len = usize::try_from(z.area().saturating_mul(4)).map_err(|_| budget.too_large())?;
        let off = live.last().map_or(0, |l| l.off.saturating_add(l.len));
        let off_u = usize::try_from(off).map_err(|_| budget.too_large())?;
        if !z.is_empty() {
            budget.spend(cost::OP_STEP.saturating_mul(2))?;
            zero(arena, off_u, len, budget)?;
        }
        live.push(OpenLayer {
            off,
            len: len as u64,
            b: z,
            op8: 255,
            blend: 0,
            bpp: 4,
            kind: ITEM_IMAGE_BEGIN,
            mask: it.edges[1],
            origin: [it.bbox[0], it.bbox[1]],
        })?;
        Ok(z)
    }

    /// filter の層の終わり：範囲のプリミティブの箱を求め直し、区画を中身の層と残した feImage の層の後ろに置いてプリミティブを
    /// 求め、結果を下の層に写して、残した層と中身の層を下ろす。外の要る範囲を返す（M4 の単位 D2・E1c）。
    #[inline(never)]
    #[allow(clippy::too_many_arguments, reason = "描く段の置き場を分けて渡す")]
    fn fx_close(
        &self,
        it: &crate::plan::DrawItem,
        r: PixelBox,
        fx: &mut FxBufs<'_>,
        live: &mut MVec<'_, OpenLayer>,
        arena: &mut [u8],
        (rows, levels): (&mut [u64], &mut MVec<'_, crate::filter::Level>),
        budget: &Budget<'_>,
    ) -> Result<PixelBox, Error> {
        let (f, prims, _, outer) = self.fx_end(it, r, fx, budget)?;
        // 中身の層の上に残した feImage の層（プリミティブの順）を数える
        let all = live.as_slice();
        let mut kept = 0usize;
        while all
            .len()
            .checked_sub(kept.saturating_add(1))
            .and_then(|i| all.get(i))
            .is_some_and(|l| l.kind == ITEM_IMAGE_BEGIN)
        {
            budget.spend(IMAGE_KEEP_WORK)?;
            kept = kept.saturating_add(1);
        }
        // 中身の層と描く先は必ずある（並びは OP_PUSH → FB … FE → OP_POP で、層は矩形が空でも積む。描く先は群の層か外の filter
        // の中身の層・feImage の層で 4 バイト）。なければ数え違い：黙って違う絵にしない（D2a の 2 回目のレビューの軽）
        let at_l = all.len().checked_sub(kept.saturating_add(1));
        let Some(l) = at_l.and_then(|i| all.get(i)).copied() else { return Err(budget.too_large()) };
        let Some(t) = at_l.and_then(|i| i.checked_sub(1)).and_then(|i| all.get(i)).copied().filter(|t| t.bpp == 4)
        else {
            return Err(budget.too_large());
        };
        let parked = all.get(all.len().saturating_sub(kept)..).unwrap_or(&[]);
        pay_layout(budget, prims.len() as u64)?;
        let (slot_bytes, _) = crate::filter::layout(prims, fx.work.as_slice());
        budget.spend(cost::OP_STEP.saturating_mul(2))?;
        let sb = usize::try_from(slot_bytes).map_err(|_| budget.too_large())?;
        let slots_len = sb.saturating_mul(f.slots as usize);
        let at = usize::try_from(l.off).map_err(|_| budget.too_large())?;
        let (head, tail) = arena.split_at_mut_checked(at).ok_or_else(|| budget.too_large())?;
        let src_len = usize::try_from(l.len).map_err(|_| budget.too_large())?;
        let (src, rest) = tail.split_at_mut_checked(src_len).ok_or_else(|| budget.too_large())?;
        // 残した層は中身の層のすぐ後ろに続く。区画はその後ろ（範囲の見積もりが山に数えた。足りなければ数え違い：黙って違う
        // 絵にしない）
        let base = l.off.saturating_add(l.len);
        let kept_end = parked.last().map_or(base, |p| p.off.saturating_add(p.len));
        let kept_len = usize::try_from(kept_end.saturating_sub(base)).map_err(|_| budget.too_large())?;
        let (layer_px, rest) = rest.split_at_mut_checked(kept_len).ok_or_else(|| budget.too_large())?;
        let slots = rest.get_mut(..slots_len).ok_or_else(|| budget.too_large())?;
        let data = head.get_mut(t.range()).ok_or_else(|| budget.too_large())?;
        let stride = usize::try_from(t.b.width()).unwrap_or(0).saturating_mul(4);
        let fin = crate::filter::final_of(&f, prims.len(), fx.work.as_slice(), outer);
        let images = PlanRasters { shaders: self.shaders, levels: self.levels, px: self.level_px };
        crate::filter::execute(
            prims,
            self.finputs,
            fx.work.as_slice(),
            (self.fcolors, self.fkernels, &images),
            crate::filter::Bufs {
                src,
                src_b: l.b,
                slots,
                slot_bytes: sb,
                rows,
                layers: &Parked { layers: parked, base },
                layer_px,
            },
            levels,
            (crate::filter::Target { data, stride, b: t.b }, fin),
            budget,
        )?;
        for _ in 0..=kept {
            live.pop();
        }
        Ok(outer)
    }

    /// 層 `l` を、1 つ下の層 `parent`（なければ出力）に、不透明度と混ぜ方で行ごとに重ねる（塊ごとに払う）。
    #[allow(clippy::too_many_arguments, reason = "据えた clip の被覆を足した")]
    fn composite_layer(
        &self,
        l: &OpenLayer,
        parent: Option<OpenLayer>,
        clip: Option<OpenLayer>,
        arena: &mut [u8],
        out: &mut PixmapMut<'_>,
        r: PixelBox,
        budget: &Budget<'_>,
    ) -> Result<(), Error> {
        let w = usize::try_from(l.b.width()).unwrap_or(0);
        let row_len = w.saturating_mul(4);
        let per = cost::composite_pixel(l.blend);
        let step = crate::budget::chunk_len(per).max(1);
        // 下の層は置き場の前の方、この層はそのあと（積み上げ）
        let r_l = l.range();
        let (head, tail) = arena.split_at_mut_checked(r_l.start).unwrap_or((&mut [], &mut []));
        let src = tail.get(..r_l.len()).unwrap_or(&[]);
        // 据えた被覆は描く先とこの層の間にある（ADR-131）
        let split = clip.map_or(head.len(), |c| usize::try_from(c.off).unwrap_or(usize::MAX).min(head.len()));
        let (head, mid) = head.split_at_mut_checked(split).unwrap_or((&mut [], &mut []));
        let mask_buf: &[u8] = match clip {
            Some(c) => mid.get(..usize::try_from(c.len).unwrap_or(0)).unwrap_or(&[]),
            None => &[],
        };
        let per = if clip.is_some() { per.saturating_add(cost::CLIP_PIXEL) } else { per };
        let (dst, stride, ox, oy): (&mut [u8], usize, i64, i64) = match parent {
            Some(p) => (
                head.get_mut(p.range()).unwrap_or(&mut []),
                usize::try_from(p.b.width()).unwrap_or(0).saturating_mul(4),
                p.b.x0,
                p.b.y0,
            ),
            None => (&mut *out.data, out.stride, r.x0, r.y0),
        };
        for (k, y) in (l.b.y0..l.b.y1).enumerate() {
            budget.spend(cost::OP_STEP.saturating_mul(2))?;
            let s0 = k.saturating_mul(row_len);
            let d0 = usize::try_from(y.saturating_sub(oy))
                .unwrap_or(0)
                .saturating_mul(stride)
                .saturating_add(usize::try_from(l.b.x0.saturating_sub(ox)).unwrap_or(0).saturating_mul(4));
            let mut x = 0usize;
            while x < w {
                let n = step.min(w.saturating_sub(x));
                budget.spend((n as u64).saturating_mul(per))?;
                let a = x.saturating_mul(4);
                let bytes = n.saturating_mul(4);
                if let (Some(dp), Some(sp)) = (
                    dst.get_mut(d0.saturating_add(a)..d0.saturating_add(a).saturating_add(bytes)),
                    src.get(s0.saturating_add(a)..s0.saturating_add(a).saturating_add(bytes)),
                ) {
                    match clip {
                        None => crate::paint::blend::composite(dp, sp, l.op8, l.blend),
                        Some(c) => {
                            // 画素ごとに、重ねた値と元の値を被覆で混ぜる（lerp。ADR-131）
                            let gx = l.b.x0.saturating_add(x as i64);
                            for i in 0..n {
                                let at = i.saturating_mul(4);
                                let (Some(d1), Some(s1)) =
                                    (dp.get_mut(at..at.saturating_add(4)), sp.get(at..at.saturating_add(4)))
                                else {
                                    break;
                                };
                                let m = c.coverage(mask_buf, gx.saturating_add(i as i64), y);
                                if m == 0 {
                                    continue;
                                }
                                let mut t = [0u8; 4];
                                if let Some(src4) = d1.get(..4) {
                                    for (tv, dv) in t.iter_mut().zip(src4) {
                                        *tv = *dv;
                                    }
                                }
                                if l.blend == crate::style::computed::BLEND_NORMAL {
                                    // Chrome は被覆のある合成を 255 で割る丸めで（不透明度を掛けてから source-over）
                                    let sa = crate::paint::div255(
                                        u32::from(s1.get(3).copied().unwrap_or(0)).saturating_mul(u32::from(l.op8)),
                                    );
                                    for (k2, tv) in t.iter_mut().enumerate() {
                                        let sv = crate::paint::div255(
                                            u32::from(s1.get(k2).copied().unwrap_or(0))
                                                .saturating_mul(u32::from(l.op8)),
                                        );
                                        let v = sv.saturating_add(crate::paint::div255(
                                            u32::from(*tv).saturating_mul(255u32.saturating_sub(sa)),
                                        ));
                                        *tv = u8::try_from(v).unwrap_or(u8::MAX);
                                    }
                                } else {
                                    crate::paint::blend::composite(&mut t, s1, l.op8, l.blend);
                                }
                                for (dv, tv) in d1.iter_mut().zip(t) {
                                    let v = crate::paint::div255(
                                        u32::from(tv)
                                            .saturating_mul(m)
                                            .saturating_add(u32::from(*dv).saturating_mul(255u32.saturating_sub(m))),
                                    );
                                    *dv = u8::try_from(v).unwrap_or(u8::MAX);
                                }
                            }
                        }
                    }
                }
                x = x.saturating_add(n);
            }
        }
        Ok(())
    }
}

impl Tree {
    /// 計画を作る（見積もりが上限の内なら、見積もりを上限にして作る）。pattern のタイルは計画の終わりにここで描いて持つ（C4）。
    pub fn plan(&self, opts: &RenderOptions, cancel: &dyn Cancel) -> Result<Plan, Error> {
        self.plan_with(opts, crate::plan::Quality::DEFAULT, cancel)
    }

    pub(crate) fn plan_with(
        &self,
        opts: &RenderOptions,
        q: crate::plan::Quality,
        cancel: &dyn Cancel,
    ) -> Result<Plan, Error> {
        self.plan_watch(opts, q, cancel, &mut crate::doc::Watch::default())
    }

    /// [`Tree::plan`] と同じに作り、計画の段の勘定の見張りの値（手間・確保の山・1 回の払い・返しすぎ）を `watch` に書く
    /// （試験とファズが実際の山で照らす）。
    pub(crate) fn plan_watch(
        &self,
        opts: &RenderOptions,
        q: crate::plan::Quality,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<Plan, Error> {
        // 見積もりが上限と比べる（超えれば Limit）
        let mut ew = crate::doc::Watch::default();
        let estimated = self.estimate_with_watch(opts, q, cancel, &mut ew);
        let (est, px, tot) = match estimated {
            Ok(x) => x,
            Err(e) => {
                *watch = ew;
                return Err(e);
            }
        };
        let budget = Budget::new(Stage::Plan, est.plan.work, est.plan.peak_bytes, cancel);
        let main = crate::plan::Area::canvas(px);
        let r = self.plan_in(&budget, px, &main, tot, opts, q).and_then(|mut plan| {
            render_tiles(&mut plan, budget_of(&budget))?;
            Ok(plan)
        });
        // 見積もりの確保（計画の前に返し終えている）も数えに入れる
        let pw = crate::doc::Watch::of(&budget);
        *watch = crate::doc::Watch {
            peak: pw.peak.max(ew.peak),
            charged: pw.charged.saturating_add(ew.charged),
            charges: pw.charges.saturating_add(ew.charges),
            max_spend: pw.max_spend.max(ew.max_spend),
            over_released: pw.over_released || ew.over_released,
            ..pw
        };
        r
    }

    /// 計画して全体を描く（出力は `pixel_size(scale)` の大きさ）。
    pub fn render(&self, opts: &RenderOptions, out: &mut PixmapMut<'_>, cancel: &dyn Cancel) -> Result<(), Error> {
        let plan = self.plan(opts, cancel)?;
        let rect = PixelRect { x: 0, y: 0, width: plan.width, height: plan.height };
        plan.render_region(rect, out, cancel)
    }
}

fn budget_of<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// 項目 `items` の辺の数の最大（[`crate::plan::DrawItem::edge_count`]。項目ごとに 1 歩払う）。
pub(crate) fn max_item_edges(items: &[crate::plan::DrawItem], b: &Budget<'_>) -> Result<u64, Error> {
    let mut max = 0u64;
    for it in items {
        b.spend(cost::OP_STEP)?;
        max = max.max(u64::from(it.edge_count()));
    }
    Ok(max)
}

/// 計画の pattern のタイルを、描く順（内のタイルが先）に窓の画素の置き場へ描く（窓は格子の中の 1 つの矩形。
/// 値は窓に依らない：範囲の描画と同じ。計画の段の勘定で払う。C4）。
pub(crate) fn render_tiles<'b>(plan: &mut Plan, b: &'b Budget<'b>) -> Result<(), Error> {
    if plan.tiles.as_slice().is_empty() {
        return Ok(());
    }
    let mut total = 0u64;
    for t in plan.tiles.as_slice() {
        b.spend(cost::OP_STEP)?;
        total = total.saturating_add(t.bytes());
    }
    let mut px: MVec<'_, u8> = MVec::with_capacity(b, usize::try_from(total).map_err(|_| b.too_large())?)?;
    px.resize_to(px.capacity(), 0)?;
    for &k in plan.tile_order.as_slice() {
        b.spend(cost::OP_STEP)?;
        let Some(t) = plan.tiles.as_slice().get(k as usize).copied() else { continue };
        let at = usize::try_from(t.px).map_err(|_| b.too_large())?;
        let (lo, hi) = px.as_mut_slice().split_at_mut_checked(at).unwrap_or((&mut [], &mut []));
        let range = (t.items[0] as usize)..(t.items[0] as usize).saturating_add(t.items[1] as usize);
        let items = plan.items.as_slice().get(range).unwrap_or(&[]);
        // 行の置き場はタイルの中身の項目の辺の最大で取る（見積もりと同じ）
        let max_edges = max_item_edges(items, b)?;
        let view = View {
            items,
            edges: plan.edges.as_slice(),
            masks: plan.masks.as_slice(),
            shaders: plan.shaders.as_slice(),
            stops: plan.stops.as_slice(),
            tiles: plan.tiles.as_slice(),
            tile_px: lo,
            levels: plan.levels.as_slice(),
            level_px: plan.level_px.as_slice(),
            max_item_edges: max_edges,
            background: [0; 4],
            limits: plan.limits,
            filters: plan.filters.as_slice(),
            fprims: plan.fprims.as_slice(),
            finputs: plan.finputs.as_slice(),
            fcolors: plan.fcolors.as_slice(),
            fkernels: plan.fkernels.as_slice(),
            max_fprims: plan.max_fprims,
            filter_depth: plan.filter_depth,
            text: &plan.text,
        };
        let [x0, ww, y0, wh] = t.win;
        if ww == 0 || wh == 0 {
            continue;
        }
        let r = PixelBox {
            x0: i64::from(x0),
            y0: i64::from(y0),
            x1: i64::from(x0).saturating_add(i64::from(ww)),
            y1: i64::from(y0).saturating_add(i64::from(wh)),
        };
        let mut out = PixmapMut::new(hi, ww, wh, (ww as usize).saturating_mul(4))?;
        // 窓の範囲の見積もり（層と filter の層の置き場の大きさ）も計画の段の勘定で払う（filter の層の置き場の確保を計画の見張りが
        // 数える。見積もりは `TileEst::region_self` を足す。M4 の単位 D2b2）
        let (_, needs) = view.estimate_body(r, b)?;
        view.render_in(b, r, needs, &mut out)?;
    }
    plan.tile_px = px.freeze();
    Ok(())
}
