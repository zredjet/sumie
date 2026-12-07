//! 計画の段の filter の層（M4 の単位 D2。ADR-197・ADR-198）。見積もり（[`Tree::est_ops`]）と計画（[`Tree::plan_ops`]）が
//! 同じ歩きで `OP_FILTER_BEGIN`・`OP_FILTER_END` を扱う。
//!
//! - 枠（[`fx_geo`]。M4 の単位 D2b）：描く変形が軸に平行（線形の部分を f32 に丸めて b = c = 0）なら描く先の格子で求め、ほかは
//!   局所の面（ADR-198 (4)(a)）：中身を局所の画素の枠（[`DrawFrame`]）で計画し、プリミティブを局所の画素で求め、最後に
//!   双線形で描く先へ写す。FB で外の枠と箱を積んで枠を替え、FE で戻す
//! - FB：filter の使いの幾何（[`crate::filter::geometry`]）と、今の要る範囲（局所の面は局所へ写したもの）から戻す後ろ向き
//!   （[`crate::filter::backward`]）で中身の要る範囲 S（源は filter の領域で切らないので、領域の外にも出うる）を求め、中身の層
//!   （群の層と同じ扱いで、和の上限は S）を積み、要る範囲を S にする
//! - FE：中身の層を下ろして中身の和の矩形 U を得て、外の要る範囲と枠を戻し、幾何と後ろ向きを求め直し、U から前向きで区域と
//!   遅れた値を、貪欲に区画を決める。出力の矩形（格子は最後の区域、局所の面はそれを描く先へ写したもの。∩ 描く先の上限）を
//!   描く先の層の和に足す
//! - 見積もりは見積もりの中身の箱（⊇ 計画の項目の箱）で同じに求めるので、区域・区画の数と大きさ・手間は計画と描く段の上限

use super::{
    Area, DrawFrame, EstLayer, ITEM_FILTER_BEGIN, ITEM_FILTER_END, LAYER_ITEM_WORK, PlanCx, PlanLayer, Totals,
    UNLIMITED, est_target, layer_item, plan_target, push_cost,
};
use crate::budget::Budget;
use crate::cost;
use crate::error::{Error, Resource, Stage};
use crate::filter::{self, PlanFilter, PlanPrim};
use crate::geom::Transform;
use crate::mem::{MVec, Plain};
use crate::raster::{Payer, PixelBox};
use crate::tree::filter::{FILTER_CSS, P_DROP_SHADOW};
use crate::tree::{Op, Tree};

/// filter の層の積み上げの 1 段（外の要る範囲と格子・外の枠・画像の 1 行の見分けの箱・使い・計画の filter と FB の項目の
/// 番号）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct FxFrame {
    prev: PixelBox,
    grid: PixelBox,
    frame: DrawFrame,
    rows: [i64; 2],
    fuse: u32,
    fi: u32,
    item: u32,
    pad: u32,
}

impl Plain for FxFrame {}

/// [`FxFrame`] の大きさ。
pub(super) const FX_FRAME_BYTES: u64 = size_of::<FxFrame>() as u64;

/// [`fx_geo`] の手間（変形の積・逆・列の長さ。見積もり・計画・据える clip の矩形がそれぞれ払う）。
pub(super) const FX_GEO_WORK: u64 = cost::OP_STEP * 16;

/// 局所の面の画素の数の上限（描く先の画素の数に対する倍。版に入る定数。ADR-198 (4)(a)）。
const LOCAL_AREA: f64 = 4.0;

/// filter の使いの描く枠（M4 の単位 D2b）。
#[derive(Debug, Clone, Copy)]
pub(super) enum FxGeo {
    /// 描く先の格子（D2a）：幾何は描く変形 `m`、中身は外の枠のまま
    Grid { m: Transform },
    /// 局所の面：幾何は `d`（diag(sx, sy) と整数のずらし）、中身の枠は利用者 → 局所 `pre`（D'·T⁻¹）と使いの変形 `base` から
    /// 作る（[`FxGeo::inner`]）、描く先 → 局所は `inv`（R⁻¹）、局所 → 描く先は `r`（R）
    Local { d: Transform, pre: Transform, base: Transform, inv: Transform, r: Transform },
    /// 描かない（描く変形が逆にできないか有限でない）。中身の要る範囲は空、枠は外のまま
    Skip,
}

impl FxGeo {
    /// 幾何の変形（描かないなら None）。
    fn m(&self) -> Option<Transform> {
        match self {
            FxGeo::Grid { m } => Some(*m),
            FxGeo::Local { d, .. } => Some(*d),
            FxGeo::Skip => None,
        }
    }

    /// 中身の枠（`frame` は [`fx_geo`] に渡した外の枠。格子と描かないものは外の枠のまま）。局所の面の枠の局所 → 描く先
    /// （キャンバス）とその逆は外の枠の分と積む（non-scaling の線の外形を描く先で作る）。
    pub(super) fn frame(&self, frame: &DrawFrame) -> DrawFrame {
        match self {
            FxGeo::Local { d, pre, base, inv, r } => DrawFrame {
                pre: *pre,
                post: frame.post.then(r),
                back: inv.then(&frame.back),
                base: *base,
                base_map: *d,
                scale: frame.scale,
                uniform: false,
                local: true,
            },
            _ => *frame,
        }
    }

    /// 中身の枠と、外の要る範囲 `need` に対するプリミティブの座標系の出力の要る範囲と、何も折り返さないタイルを決める Chrome の
    /// 境の要る範囲（局所の面は写した外接矩形のまま。[`filter::plan_back`]）。
    fn inner(&self, frame: &DrawFrame, need: PixelBox) -> (DrawFrame, PixelBox, PixelBox) {
        match self {
            FxGeo::Grid { .. } => (*frame, need, need),
            FxGeo::Local { inv, .. } => {
                (self.frame(frame), filter::local_need(need, inv), filter::local_bound(need, inv))
            }
            FxGeo::Skip => (*frame, PixelBox::EMPTY, PixelBox::EMPTY),
        }
    }

    /// 中の格子（局所の面は外の格子を局所へ写した外接矩形。範囲に依らない）。
    fn grid(&self, grid: PixelBox) -> PixelBox {
        match self {
            FxGeo::Local { inv, .. } => filter::map_box(grid, inv),
            _ => grid,
        }
    }

    /// 最後の写し（最後の区域 `o` と外の要る範囲 `need` から。局所の面は描く先へ写した矩形と R⁻¹）。
    fn fin(&self, o: PixelBox, need: PixelBox) -> filter::Final {
        match self {
            FxGeo::Local { r, inv, .. } => filter::Final { out: filter::local_out(o, r, need), inv: Some(*inv) },
            FxGeo::Grid { .. } => filter::Final { out: o, inv: None },
            FxGeo::Skip => filter::Final { out: PixelBox::EMPTY, inv: None },
        }
    }
}

/// filter の使い `fuse` の描く枠（外の枠 `frame`）：描く変形 M = frame.place(使い.transform) の線形の部分を f32 に丸めて
/// b = c = 0 なら格子。CSS の色の関数だけの型紙（[`FilterDef::per_pixel`](crate::tree::filter::FilterDef)）も、回転・斜めの
/// 下で格子（描く先の画素ごと。ADR-207 (8)。幾何は M のずらしだけ）。ほかは局所の面：sx・sy は M の列の長さ（sx·sy > 4·|det M| なら大きい方（同じなら sx）を縮めて積を
/// 4·|det M| にする。比べるのは (sx / det)·sy と 4 で、積があふれても頭打ちが効く）、局所の画素 = diag(sx, sy) · 利用者の座標
/// − k（格子は利用者の座標の原点に揃う）。k は描く先の原点を局所へ写した点を整数に丸めたもの（範囲に依らない。描く先の近くの
/// 局所の座標を小さく保つ：利用者の座標が大きい文書でも幾何の箱（±2²² 画素）で切られない。D2b1 の 1 回目のレビュー）。det が 0
/// か、どれかが有限でないか逆にできなければ描かない。払うのは [`FX_GEO_WORK`]。
pub(super) fn fx_geo(tree: &Tree, fuse: u32, frame: &DrawFrame, budget: &Budget<'_>) -> Result<FxGeo, Error> {
    budget.spend(FX_GEO_WORK)?;
    let Some(u) = tree.fuses.as_slice().get(fuse as usize) else { return Ok(FxGeo::Skip) };
    let m = frame.place(&u.transform);
    // CSS の色の関数だけの型紙は、回転・斜めの下でも描く先の画素ごとに求める（Chrome と同じ。ADR-207 (8)）
    let per_pixel = tree.filters.as_slice().get(u.def as usize).is_some_and(|d| d.per_pixel != 0);
    if per_pixel {
        // 色の関数は幾何の拡大を使わず、領域は限りなし（ADR-198 (4)(b)）：線形の部分を単位にして渡す（90° の回転の a = d = 0
        // でも領域を空にしない。E1a の 1 回目のレビュー）。逆にできない・有限でない変形は局所の面と同じく描かない
        // 行列式があふれる（∞）大きな変形も、格子の道と同じく描く（成分が有限で逆にできればよい。2 回目のレビュー）
        let det = m.det();
        let finite = [m.a, m.b, m.c, m.d, m.e, m.f].iter().all(|v| v.is_finite());
        if !(finite && !det.is_nan() && det != 0.0) {
            return Ok(FxGeo::Skip);
        }
        return Ok(FxGeo::Grid { m: Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: m.e, f: m.f } });
    }
    if m.b as f32 == 0.0 && m.c as f32 == 0.0 {
        return Ok(FxGeo::Grid { m });
    }
    let det = m.det().abs();
    let (sx, sy) = (crate::math::hypot(m.a, m.b), crate::math::hypot(m.c, m.d));
    if det.is_nan() || det <= 0.0 || !det.is_finite() || !sx.is_finite() || !sy.is_finite() {
        return Ok(FxGeo::Skip);
    }
    // sx·sy ≥ det（Hadamard）なので比は 1 以上。縮めた辺は 4 · (det / 他方)（≤ 4 · 自分なので、あふれれば下で描かない）
    let (sx, sy) = if sx / det * sy <= LOCAL_AREA {
        (sx, sy)
    } else if sx >= sy {
        (LOCAL_AREA * (det / sy), sy)
    } else {
        (sx, LOCAL_AREA * (det / sx))
    };
    let (Some(ti), Some(mi)) = (u.transform.invert(), m.invert()) else { return Ok(FxGeo::Skip) };
    let s = Transform { a: sx, b: 0.0, c: 0.0, d: sy, e: 0.0, f: 0.0 };
    // 描く先の原点の局所の点（ずらす前）を整数に丸めて引く
    let o = s.then(&mi);
    let (kx, ky) = ((o.e + 0.5).floor(), (o.f + 0.5).floor());
    let d = Transform { e: -kx, f: -ky, ..s };
    let dinv = Transform { a: 1.0 / sx, b: 0.0, c: 0.0, d: 1.0 / sy, e: kx / sx, f: ky / sy };
    let pre = d.then(&ti);
    let (inv, r) = (d.then(&mi), m.then(&dinv));
    if !(d.finite() && dinv.finite() && pre.finite() && inv.finite() && r.finite()) {
        return Ok(FxGeo::Skip);
    }
    Ok(FxGeo::Local { d, pre, base: u.transform, inv, r })
}

/// 使い 1 つのプリミティブの数と入力の数の最大（filter の幾何の一時の置き場の容量。型紙ごとに払う）：型紙ごとの最大と、
/// url の filter に CSS の型紙を畳んだ使い（頭の [`crate::tree::FilterUse::pre`] と末の [`crate::tree::FilterUse::post`]。CSS の
/// プリミティブは入力 1 つ）の分として、filter の要素の型紙の最大と、頭に畳める CSS の型紙の最大と、CSS の型紙の最大の和
/// （ADR-207 (8)(17)）。feDropShadow は計画の 3 つのプリミティブ（入力は 4 つ）に広げるので、1 つにつきプリミティブ 2 つと
/// 入力 3 つを足す（M4 の単位 E1b）。
pub(super) fn fx_caps(tree: &Tree, budget: &Budget<'_>) -> Result<[u64; 2], Error> {
    let (mut np, mut ni) = (0u64, 0u64);
    let (mut ep, mut ei, mut cp, mut ca, mut cai) = (0u64, 0u64, 0u64, 0u64, 0u64);
    if tree.fuses.is_empty() {
        return Ok([0, 0]);
    }
    let prims = tree.prims.as_slice();
    for d in tree.filters.as_slice() {
        budget.spend(cost::OP_STEP)?;
        let n0 = u64::from(d.prims[1]);
        let start = d.prims[0] as usize;
        let (mut sum, mut drops) = (0u64, 0u64);
        let all = prims.get(start..start.saturating_add(d.prims[1] as usize)).unwrap_or(&[]);
        let mut pay = Payer::new(budget, all.len() as u64, cost::OP_STEP);
        for p in all {
            pay.step()?;
            sum = sum.saturating_add(u64::from(p.inputs[1]));
            drops = drops.saturating_add(u64::from(p.kind == P_DROP_SHADOW));
        }
        let n = n0.saturating_add(drops.saturating_mul(2));
        let sum = sum.saturating_add(drops.saturating_mul(3));
        np = np.max(n);
        ni = ni.max(sum);
        if d.kind == FILTER_CSS {
            ca = ca.max(n);
            cai = cai.max(sum);
            // 頭に畳むのは色の段だけ（入力 1 つ）
            if d.per_pixel != 0 {
                cp = cp.max(n0);
            }
        } else {
            ep = ep.max(n);
            ei = ei.max(sum);
        }
    }
    if ca > 0 && ep > 0 {
        np = np.max(ep.saturating_add(cp).saturating_add(ca));
        ni = ni.max(ei.saturating_add(cp).saturating_add(cai));
    }
    Ok([np, ni])
}

/// filter の層の一時の置き場のバイト（見積もりの幾何の置き場・要る範囲・空けた区画・積み上げと、据える clip の矩形を求める
/// 間の枠の積み上げ（仕事ごと。M4 の単位 D2b）。計画の置き場はこの内）。`has` は filter の使いがあること（プリミティブのない
/// filter だけでも、空けた区画と積み上げの置き場は取る：D2a の 1 回目のレビューの重大）。
pub(super) fn fx_scratch_bytes(caps: [u64; 2], depth: u64, has: bool) -> u64 {
    let [np, ni] = caps;
    if !has {
        return 0;
    }
    np.saturating_mul(filter::PRIM_BYTES)
        .saturating_add(ni.saturating_mul(4))
        .saturating_add(np.saturating_mul(size_of::<PixelBox>() as u64))
        .saturating_add(np.saturating_mul(2).saturating_add(2).saturating_mul(4))
        .saturating_add(depth.saturating_mul(FX_FRAME_BYTES))
        .saturating_add(depth.saturating_mul(FRAME_BYTES))
}

/// [`DrawFrame`] の大きさ（据える clip の矩形を求める間の枠の積み上げ）。
pub(super) const FRAME_BYTES: u64 = size_of::<DrawFrame>() as u64;

/// filter の使い 1 つ（プリミティブ `n` 個・入力 `ni` 個）に計画の段が払う手間の上限（FB と FE で枠・幾何・要る範囲の
/// 置き場・後ろ向きを 2 度、FE で前向きと区画。filter の表と積み上げの push。据える clip の矩形を求める間の枠と積み上げ。
/// 項目と層の記録の push は層の項目と群の数で数える）。
pub(super) const fn plan_work(n: u64, ni: u64) -> u64 {
    let once = cost::OP_STEP
        .saturating_mul(8)
        .saturating_add(FX_GEO_WORK)
        .saturating_add(filter::geometry_work(n, ni))
        .saturating_add(n.saturating_mul(push_cost(size_of::<PixelBox>() as u64)))
        .saturating_add(filter::zone_work(n, ni));
    once.saturating_mul(2)
        .saturating_add(push_cost(filter::FILTER_BYTES))
        .saturating_add(push_cost(FX_FRAME_BYTES))
        .saturating_add(FX_GEO_WORK)
        .saturating_add(push_cost(FRAME_BYTES))
}

/// 描く段が FB に払う決まった手間（項目・層の記録と要る範囲の push・走査の窓）。
pub(crate) const FB_WORK: u64 =
    LAYER_ITEM_WORK.saturating_add(push_cost(size_of::<PixelBox>() as u64)).saturating_add(cost::OP_STEP * 4);

/// 範囲の見積もりと描く段が filter のある計画で 1 度払う、filter の置き場（要る範囲の積み上げとプリミティブの箱）を取る手間。
pub(crate) const FX_REGION_ONCE: u64 = cost::ALLOC_STEP * 2;

/// 描く段が FE に払う決まった手間（層と要る範囲を下ろし、置き場を分ける）。
pub(crate) const FE_WORK: u64 = cost::OP_STEP * 8;

/// 描く段の filter の層の一時の置き場（行の置き場 2 本・プリミティブの箱・色の段の並び・要る範囲の積み上げ）の手間と確保。範囲の見積もりと
/// 全体の見積もりが同じ式。
pub(crate) fn filter_frame(row_len: u64, max_prims: u64, depth: u64) -> (u64, u64) {
    if row_len == 0 && max_prims == 0 && depth == 0 {
        return (0, 0);
    }
    let rows = row_len.saturating_mul(2).saturating_mul(8);
    let work = cost::fill(rows).saturating_add(cost::ALLOC_STEP.saturating_mul(4)).saturating_add(cost::OP_STEP);
    let bytes = rows
        .saturating_add(max_prims.saturating_mul(filter::WORK_BYTES))
        .saturating_add(max_prims.saturating_mul(filter::LEVEL_BYTES))
        .saturating_add(depth.saturating_mul(size_of::<PixelBox>() as u64));
    (work, bytes)
}

/// 範囲の見積もりと描く段が FE で [`filter::layout`]・[`filter::work_of`] の前に払う手間（歩み `n` 個：`layout` はプリミティブ
/// 1 つに 1 歩、`work_of` はプリミティブ 1 つと feMerge の入力 1 つに 1 歩）。
pub(crate) fn pay_layout(budget: &Budget<'_>, n: u64) -> Result<(), Error> {
    let mut pay = Payer::new(budget, n, filter::LAYOUT_STEP);
    pay.steps(n)
}

/// 見積もりの filter の置き場（幾何の一時の置き場・要る範囲・空けた区画・積み上げ）。
pub(super) struct EstFx<'b> {
    prims: MVec<'b, PlanPrim>,
    inputs: MVec<'b, u32>,
    needs: MVec<'b, PixelBox>,
    free: MVec<'b, u32>,
    stack: MVec<'b, FxFrame>,
    /// いちばん外の filter の層を開いたときの描く手間（`render_work` ＋ `layer_work`。閉じたときとの差を `fx_work` に足す。
    /// D2b2 の 1 回目のレビュー）
    mark: u64,
}

impl<'b> EstFx<'b> {
    /// 容量 `caps`（[`fx_caps`]）と積み上げの深さ `depth` の置き場（filter の使いがなければ（`has` が偽）取らない）。
    pub(super) fn new(caps: [u64; 2], depth: usize, has: bool, b: &'b Budget<'b>) -> Result<EstFx<'b>, Error> {
        let [np, ni] = caps;
        if !has {
            return Ok(EstFx {
                prims: MVec::new(b),
                inputs: MVec::new(b),
                needs: MVec::new(b),
                free: MVec::new(b),
                stack: MVec::new(b),
                mark: 0,
            });
        }
        let c = |n: u64| usize::try_from(n).map_err(|_| b.too_large());
        Ok(EstFx {
            prims: MVec::with_capacity(b, c(np)?)?,
            inputs: MVec::with_capacity(b, c(ni)?)?,
            needs: MVec::with_capacity(b, c(np)?)?,
            free: MVec::with_capacity(b, c(np.saturating_mul(2).saturating_add(2))?)?,
            stack: MVec::with_capacity(b, depth)?,
            mark: 0,
        })
    }

    /// いちばん外の filter の層を閉じたなら（積み上げが空）、開いてから足した描く手間（中身・入れ子の層・FB と FE）を
    /// `tot.fx_work` に足す（pattern のタイルの切れ端ごとに中身の要る範囲で描き直しうる分。D2b2 の 1 回目のレビュー）。
    fn close_outer(&self, tot: &mut Totals) {
        if self.stack.is_empty() {
            let now = tot.render_work.saturating_add(tot.layer_work);
            tot.fx_work = tot.fx_work.saturating_add(now.saturating_sub(self.mark));
        }
    }
}

/// filter の使い `fuse` の幾何（プリミティブの座標系への変形 `m`。描かないなら None）を `prims`・`inputs` の後ろに足し、
/// Chrome の境の要る範囲 `bound` で何も折り返さないタイルを決め、出力の要る範囲 `need`（プリミティブの座標系）から戻す
/// 後ろ向きを `needs` に書く（[`filter::plan_back`]）。filter の領域と、中身の要る範囲（領域で
/// 切らない。領域が空ならプリミティブを足さないので空）を返す。
#[allow(clippy::too_many_arguments, reason = "見積もりと計画の置き場を分けて渡す")]
fn source(
    tree: &Tree,
    fuse: u32,
    m: Option<Transform>,
    need: PixelBox,
    bound: PixelBox,
    prims: &mut MVec<'_, PlanPrim>,
    inputs: &mut MVec<'_, u32>,
    needs: &mut MVec<'_, PixelBox>,
    budget: &Budget<'_>,
) -> Result<(PixelBox, PixelBox, usize), Error> {
    budget.spend(cost::OP_STEP)?;
    let (Some(u), Some(m)) = (tree.fuses.as_slice().get(fuse as usize).copied(), m) else {
        needs.clear();
        return Ok((PixelBox::EMPTY, PixelBox::EMPTY, prims.len()));
    };
    let at = prims.len();
    let fr = filter::geometry(tree, &u, &m, prims, inputs, budget)?;
    let n = prims.len().saturating_sub(at);
    needs.clear();
    for _ in 0..n {
        needs.push(PixelBox::EMPTY)?;
    }
    let ps = prims.as_mut_slice().get_mut(at..).unwrap_or(&mut []);
    let src = filter::plan_back(ps, inputs.as_slice(), need, bound, needs.as_mut_slice(), budget)?;
    Ok((fr, if src.is_empty() { PixelBox::EMPTY } else { src }, at))
}

impl Tree {
    /// 見積もりの FB：中身の要る範囲 S を求め、中身の層（上限 S）を積む。中の箱と枠を返す。
    #[allow(clippy::too_many_arguments, reason = "見積もりの途中の置き場をまとめて渡す")]
    pub(super) fn est_fx_begin(
        &self,
        op: &Op,
        frame: &DrawFrame,
        area: Area,
        fx: &mut EstFx<'_>,
        open: &mut MVec<'_, EstLayer>,
        tot: &mut Totals,
        budget: &Budget<'_>,
    ) -> Result<(Area, DrawFrame), Error> {
        fx.prims.clear();
        fx.inputs.clear();
        let geo = fx_geo(self, op.a, frame, budget)?;
        let (inner, need, bound) = geo.inner(frame, area.need);
        let (_, s, _) = source(self, op.a, geo.m(), need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, budget)?;
        if fx.stack.is_empty() {
            fx.mark = tot.render_work.saturating_add(tot.layer_work);
        }
        fx.stack.push(FxFrame {
            prev: area.need,
            grid: area.grid,
            frame: *frame,
            rows: [0; 2],
            fuse: op.a,
            fi: 0,
            item: 0,
            pad: 0,
        })?;
        let depth = open.last().map_or(0, |l| l.depth).saturating_add(1);
        open.push(EstLayer { union: PixelBox::EMPTY, child_peak: 0, depth, bpp: 0, active: 0, pad: [0; 6], limit: s })?;
        tot.layer_groups = tot.layer_groups.saturating_add(1);
        tot.layer_items = tot.layer_items.saturating_add(2);
        tot.layer_depth = tot.layer_depth.max(depth);
        tot.filter_depth = tot.filter_depth.max(fx.stack.len() as u64);
        tot.scan_width = tot.scan_width.max(s.width());
        Ok((Area::new(geo.grid(area.grid), s), inner))
    }

    /// 見積もりの FE：中身の層を下ろし、見積もりの中身の和で区域と区画を求め、計画と描く段の手間と山を足す。外の箱と枠を
    /// 返す（積み上げが空なら今のまま）。
    #[allow(clippy::too_many_arguments, reason = "見積もりの途中の置き場をまとめて渡す")]
    pub(super) fn est_fx_end(
        &self,
        frame: &DrawFrame,
        area: Area,
        fx: &mut EstFx<'_>,
        open: &mut MVec<'_, EstLayer>,
        tot: &mut Totals,
        budget: &Budget<'_>,
    ) -> Result<(Area, DrawFrame), Error> {
        let Some(f) = fx.stack.pop() else { return Ok((area, *frame)) };
        let outer = Area::new(f.grid, f.prev);
        let Some(l) = open.pop() else {
            fx.close_outer(tot);
            return Ok((outer, f.frame));
        };
        let u = l.union;
        fx.prims.clear();
        fx.inputs.clear();
        let geo = fx_geo(self, f.fuse, &f.frame, budget)?;
        let (_, need, bound) = geo.inner(&f.frame, f.prev);
        source(self, f.fuse, geo.m(), need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, budget)?;
        let n = fx.prims.len() as u64;
        let ni = fx.inputs.len() as u64;
        filter::zones(fx.prims.as_mut_slice(), fx.inputs.as_slice(), u, fx.needs.as_slice(), budget)?;
        let slots = filter::assign_slots(fx.prims.as_mut_slice(), fx.inputs.as_slice(), &mut fx.free, budget)?;
        let prims = fx.prims.as_slice();
        let inputs = fx.inputs.as_slice();
        // `layout` と `work_of` の歩みに、色の段を数える歩み（下の `nc`）をプリミティブ 1 つに 1 歩足す（E1a の 1 回目のレビュー）
        pay_layout(budget, n.saturating_mul(3).saturating_add(ni))?;
        let (slot_bytes, row_len) = filter::layout(prims, prims);
        let o = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
        // 最後の写し（局所の面は描く先へ写した矩形 ∩ 外の要る範囲。M4 の単位 D2b）
        let fin = geo.fin(o, f.prev);
        // 描く段：FB（要る範囲・中身の層を透明に）と FE（要る範囲を求め直し、置き場を分け、求めて写す）
        let region = filter::region_work(n, ni);
        let fx_work = FB_WORK
            .saturating_add(region)
            .saturating_add(cost::fill(u.area().saturating_mul(4)))
            .saturating_add(FE_WORK)
            .saturating_add(region)
            .saturating_add(n.saturating_mul(filter::LAYOUT_STEP))
            .saturating_add(filter::work_of(prims, inputs, prims, &fin));
        tot.layer_work = tot.layer_work.saturating_add(fx_work);
        fx.close_outer(tot);
        // 範囲の見積もり自身の手間（FB と FE で要る範囲を求め、FB で中身の要る範囲を積み、FE で置き場の大きさと手間を数える。
        // 置き場を取る分は filter のある描く木で 1 度：[`FX_REGION_ONCE`]）
        tot.region_self = tot
            .region_self
            .saturating_add(region.saturating_mul(2))
            .saturating_add(push_cost(size_of::<PixelBox>() as u64))
            .saturating_add(n.saturating_mul(3).saturating_add(ni).saturating_mul(filter::LAYOUT_STEP))
            .saturating_add(cost::OP_STEP.saturating_mul(4));
        // 計画の段の手間と表
        tot.plan_work = tot.plan_work.saturating_add(plan_work(n, ni));
        // 色の段の表（計画の FE が作る。M4 の単位 E1a）
        let nc = prims.iter().filter(|p| p.kind == filter::K_COLOR).count() as u64;
        tot.fcolors = tot.fcolors.saturating_add(nc);
        tot.plan_work = tot
            .plan_work
            .saturating_add(n.saturating_mul(cost::OP_STEP))
            .saturating_add(nc.saturating_mul(color_op_work()));
        tot.filters = tot.filters.saturating_add(1);
        tot.fprims = tot.fprims.saturating_add(n);
        tot.finputs = tot.finputs.saturating_add(ni);
        tot.max_fprims = tot.max_fprims.max(n);
        tot.filter_rows = tot.filter_rows.max(row_len);
        // 層の山：中身の層と、中の子の層か区画の大きい方
        let peak =
            u.area().saturating_mul(4).saturating_add(l.child_peak.max(slot_bytes.saturating_mul(u64::from(slots))));
        match open.last_mut() {
            Some(p) => p.child_peak = p.child_peak.max(peak),
            None => tot.layer_peak = tot.layer_peak.max(peak),
        }
        // 出力は描く先の層の和へ（群の層なら。上限と据えた矩形で切る）
        let (t, clip) = est_target(open.as_slice());
        if let Some(p) = t.and_then(|i| open.as_mut_slice().get_mut(i))
            && p.bpp == 0
        {
            p.union = p.union.union(&fin.out.intersect(&p.limit).intersect(&clip));
        }
        Ok((outer, f.frame))
    }
}

/// 計画の filter の置き場（filter の表・プリミティブ・入力は計画が持ち続ける。要る範囲・空けた区画・積み上げは一時）。
pub(super) struct PlanFx<'b> {
    pub(super) filters: MVec<'b, PlanFilter>,
    pub(super) prims: MVec<'b, PlanPrim>,
    pub(super) inputs: MVec<'b, u32>,
    /// 色の段の表（M4 の単位 E1a）
    pub(super) colors: MVec<'b, filter::ColorOp>,
    needs: MVec<'b, PixelBox>,
    free: MVec<'b, u32>,
    stack: MVec<'b, FxFrame>,
    /// 1 つの filter のプリミティブの数の最大と、入れ子の深さの最大（描く段の置き場）
    pub(super) max_prims: u64,
    pub(super) depth: u64,
}

impl<'b> PlanFx<'b> {
    /// 空の置き場（取らない）。
    pub(super) fn empty(b: &'b Budget<'b>) -> PlanFx<'b> {
        PlanFx {
            filters: MVec::new(b),
            prims: MVec::new(b),
            inputs: MVec::new(b),
            colors: MVec::new(b),
            needs: MVec::new(b),
            free: MVec::new(b),
            stack: MVec::new(b),
            max_prims: 0,
            depth: 0,
        }
    }

    /// 見積もりの数（`tot`）の容量を取る（filter がなければ取らない。計画の本体の積み上げの枠を小さくするため分ける）。
    #[inline(never)]
    pub(super) fn reserve(&mut self, tot: &Totals, depth: usize) -> Result<(), Error> {
        if tot.filters == 0 {
            return Ok(());
        }
        let b = self.filters.budget();
        let c = |n: u64| usize::try_from(n).map_err(|_| b.too_large());
        let np = tot.fx_caps[0];
        self.filters = MVec::with_capacity(b, c(tot.filters)?)?;
        self.prims = MVec::with_capacity(b, c(tot.fprims)?)?;
        self.inputs = MVec::with_capacity(b, c(tot.finputs)?)?;
        self.colors = MVec::with_capacity(b, c(tot.fcolors)?)?;
        self.needs = MVec::with_capacity(b, c(np)?)?;
        self.free = MVec::with_capacity(b, c(np.saturating_mul(2).saturating_add(2))?)?;
        self.stack = MVec::with_capacity(b, depth)?;
        Ok(())
    }
}

/// 番号が u32 に入らない（上限を上げすぎた）。
fn too_many() -> Error {
    Error::limit(Resource::Memory, u64::MAX, u64::from(u32::MAX), Stage::Plan)
}

impl Tree {
    /// 計画の FB：中身の要る範囲 S を求め（幾何は表の後ろに一時に置いて捨てる）、filter の表に場所を取り、FB の項目と中身の
    /// 層（上限 S）を積む。中の箱と枠を返す。
    pub(super) fn plan_fx_begin(
        &self,
        cx: &mut PlanCx<'_, '_>,
        op: &Op,
        frame: &DrawFrame,
        area: Area,
        b: &Budget<'_>,
    ) -> Result<(Area, DrawFrame), Error> {
        let fx = &mut *cx.fx;
        let (pl, il) = (fx.prims.len(), fx.inputs.len());
        let geo = fx_geo(self, op.a, frame, b)?;
        let (inner, need, bound) = geo.inner(frame, area.need);
        let (_, s, _) = source(self, op.a, geo.m(), need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, b)?;
        fx.prims.truncate(pl);
        fx.inputs.truncate(il);
        let fi = u32::try_from(fx.filters.len()).map_err(|_| too_many())?;
        fx.filters.push(PlanFilter::EMPTY)?;
        let item = u32::try_from(cx.items.len()).map_err(|_| too_many())?;
        let mut it = layer_item(ITEM_FILTER_BEGIN, PixelBox::EMPTY, 255, 0);
        it.edges = [fi, 0];
        cx.items.push(it)?;
        cx.layers.push(PlanLayer { push: item, effect: 0, union: PixelBox::EMPTY, limit: s })?;
        fx.stack.push(FxFrame {
            prev: area.need,
            grid: area.grid,
            frame: *frame,
            rows: cx.image_rows,
            fuse: op.a,
            fi,
            item,
            pad: 0,
        })?;
        fx.depth = fx.depth.max(fx.stack.len() as u64);
        let a = Area::new(geo.grid(area.grid), s);
        // 画像の 1 行の見分けの行：格子の面は層の要る範囲との外接に広げ、局所の面は中の格子と要る範囲の外接（局所の座標。
        // 描く先の行と混ぜない。D2b1 の 1 回目のレビュー）
        if matches!(geo, FxGeo::Local { .. }) {
            cx.image_rows = a.hull_rows();
        } else if !s.is_empty() {
            cx.image_rows = [cx.image_rows[0].min(s.y0), cx.image_rows[1].max(s.y1)];
        }
        Ok((a, inner))
    }

    /// 計画の FE：中身の層を下ろし、幾何と後ろ向きを求め直して表に残し、中身の和から区域と遅れた値と区画を求め、FE の項目を
    /// 足し、出力の矩形を描く先の層の和に足す。外の箱と枠を返す。
    pub(super) fn plan_fx_end(
        &self,
        cx: &mut PlanCx<'_, '_>,
        frame: &DrawFrame,
        area: Area,
        b: &Budget<'_>,
    ) -> Result<(Area, DrawFrame), Error> {
        let fx = &mut *cx.fx;
        let Some(f) = fx.stack.pop() else { return Ok((area, *frame)) };
        cx.image_rows = f.rows;
        let outer = Area::new(f.grid, f.prev);
        let Some(l) = cx.layers.pop() else { return Ok((outer, f.frame)) };
        let u = l.union;
        let il = fx.inputs.len();
        let geo = fx_geo(self, f.fuse, &f.frame, b)?;
        let (_, need, bound) = geo.inner(&f.frame, f.prev);
        let (fr, _, at) = source(self, f.fuse, geo.m(), need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, b)?;
        let n = fx.prims.len().saturating_sub(at);
        let ninputs = u32::try_from(fx.inputs.len().saturating_sub(il)).map_err(|_| too_many())?;
        let prims = fx.prims.as_mut_slice().get_mut(at..).unwrap_or(&mut []);
        filter::zones(prims, fx.inputs.as_slice(), u, fx.needs.as_slice(), b)?;
        let slots = filter::assign_slots(prims, fx.inputs.as_slice(), &mut fx.free, b)?;
        // 色の段の表を作り、プリミティブの番号を表の番号に置き換える（M4 の単位 E1a）
        for p in prims.iter_mut() {
            b.spend(cost::OP_STEP)?;
            if p.kind != filter::K_COLOR {
                continue;
            }
            let op = filter::color::build_op(self, p.aux, b)?;
            p.aux = u32::try_from(fx.colors.len()).map_err(|_| too_many())?;
            fx.colors.push(op)?;
        }
        let o = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
        let fin = geo.fin(o, f.prev);
        // 出力の矩形は描く先の上限と据えた矩形で切る（群の層なら上限、clip・mask の層ならその矩形）
        let (t, clip) = plan_target(cx.layers.as_slice());
        let bound = t
            .and_then(|i| cx.layers.as_slice().get(i))
            .map_or(UNLIMITED, |p| if p.effect == 0 { p.limit } else { p.union });
        let out = fin.out.intersect(&bound).intersect(&clip);
        let out = if out.is_empty() { PixelBox::EMPTY } else { out };
        let start = u32::try_from(at).map_err(|_| too_many())?;
        let count = u32::try_from(n).map_err(|_| too_many())?;
        if let Some(x) = fx.filters.get_mut(f.fi as usize) {
            *x = PlanFilter {
                region: fr,
                out,
                inv: fin.inv.unwrap_or(Transform::IDENTITY),
                prims: [start, count],
                slots,
                ninputs,
                local: u32::from(fin.inv.is_some()),
                pad: 0,
            };
        }
        fx.max_prims = fx.max_prims.max(n as u64);
        if let Some(it) = cx.items.get_mut(f.item as usize) {
            it.bbox = [u.x0, u.y0, u.x1, u.y1];
        }
        let mut it = layer_item(ITEM_FILTER_END, out, 255, 0);
        it.edges = [f.fi, 0];
        cx.items.push(it)?;
        if let Some(p) = t.and_then(|i| cx.layers.as_mut_slice().get_mut(i))
            && p.effect == 0
        {
            p.union = p.union.union(&out);
        }
        Ok((outer, f.frame))
    }
}

impl<'b> PlanFx<'b> {
    /// 計画が持ち続ける表（filter・プリミティブ・入力）と、描く段の置き場の大きさ（プリミティブの数の最大・入れ子の深さの
    /// 最大）。一時の置き場は捨てる。
    pub(super) fn finish(self) -> FxTables {
        let PlanFx { filters, prims, inputs, colors, needs, free, stack, max_prims, depth } = self;
        drop(needs);
        drop(free);
        drop(stack);
        FxTables {
            filters: filters.freeze(),
            prims: prims.freeze(),
            inputs: inputs.freeze(),
            colors: colors.freeze(),
            max_prims,
            depth,
        }
    }
}

/// 色の段 1 つを計画の FE で作る手間（作る・表に積む。プリミティブごとの 1 歩は別。M4 の単位 E1a）。
pub(super) const fn color_op_work() -> u64 {
    filter::color::COLOR_OP_WORK.saturating_add(push_cost(filter::COLOR_OP_BYTES))
}

/// 計画が持ち続ける filter の表（[`PlanFx::finish`]）。
pub(super) struct FxTables {
    pub(super) filters: crate::mem::Frozen<PlanFilter>,
    pub(super) prims: crate::mem::Frozen<PlanPrim>,
    pub(super) inputs: crate::mem::Frozen<u32>,
    pub(super) colors: crate::mem::Frozen<filter::ColorOp>,
    pub(super) max_prims: u64,
    pub(super) depth: u64,
}
