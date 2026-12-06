//! 計画の段の filter の層（M4 の単位 D2。ADR-197・ADR-198）。見積もり（[`Tree::est_ops`]）と計画（[`Tree::plan_ops`]）が
//! 同じ歩きで `OP_FILTER_BEGIN`・`OP_FILTER_END` を扱う。
//!
//! - FB：filter の使いの幾何（[`crate::filter::geometry`]）と、今の要る範囲から戻す後ろ向き（[`crate::filter::backward`]）で
//!   中身の要る範囲 S（源は filter の領域で切らないので、領域の外にも出うる）を求め、中身の層（群の層と同じ扱いで、和の上限は S）を積み、要る範囲を S にする
//! - FE：中身の層を下ろして中身の和の矩形 U を得て、外の要る範囲を戻し、幾何と後ろ向きを求め直し、U から前向きで区域と遅れた値
//!   を、貪欲に区画を決める。出力の矩形（最後の区域 ∩ 描く先の上限）を描く先の層の和に足す
//! - 見積もりは見積もりの中身の箱（⊇ 計画の項目の箱）で同じに求めるので、区域・区画の数と大きさ・手間は計画と描く段の上限

use super::{
    Area, DrawFrame, EstLayer, ITEM_FILTER_BEGIN, ITEM_FILTER_END, LAYER_ITEM_WORK, PlanCx, PlanLayer, Totals,
    UNLIMITED, est_target, layer_item, plan_target, push_cost,
};
use crate::budget::Budget;
use crate::cost;
use crate::error::{Error, Resource, Stage};
use crate::filter::{self, PlanFilter, PlanPrim};
use crate::mem::{MVec, Plain};
use crate::raster::{Payer, PixelBox};
use crate::tree::{Op, Tree};

/// filter の層の積み上げの 1 段（外の要る範囲・画像の 1 行の見分けの箱・使い・計画の filter と FB の項目の番号）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct FxFrame {
    prev: PixelBox,
    rows: [i64; 2],
    fuse: u32,
    fi: u32,
    item: u32,
    pad: u32,
}

impl Plain for FxFrame {}

/// [`FxFrame`] の大きさ。
pub(super) const FX_FRAME_BYTES: u64 = size_of::<FxFrame>() as u64;

/// 型紙のプリミティブの数と入力の数の最大（filter の幾何の一時の置き場の容量。型紙ごとに払う）。
pub(super) fn fx_caps(tree: &Tree, budget: &Budget<'_>) -> Result<[u64; 2], Error> {
    let (mut np, mut ni) = (0u64, 0u64);
    if tree.fuses.is_empty() {
        return Ok([0, 0]);
    }
    let prims = tree.prims.as_slice();
    for d in tree.filters.as_slice() {
        budget.spend(cost::OP_STEP)?;
        np = np.max(u64::from(d.prims[1]));
        let start = d.prims[0] as usize;
        let mut sum = 0u64;
        let all = prims.get(start..start.saturating_add(d.prims[1] as usize)).unwrap_or(&[]);
        let mut pay = Payer::new(budget, all.len() as u64, cost::OP_STEP);
        for p in all {
            pay.step()?;
            sum = sum.saturating_add(u64::from(p.inputs[1]));
        }
        ni = ni.max(sum);
    }
    Ok([np, ni])
}

/// filter の層の一時の置き場のバイト（見積もりの幾何の置き場・要る範囲・空けた区画・積み上げ。計画の置き場はこの内）。`has` は
/// filter の使いがあること（プリミティブのない filter だけでも、空けた区画と積み上げの置き場は取る：D2a の 1 回目のレビューの
/// 重大）。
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
}

/// filter の使い 1 つ（プリミティブ `n` 個・入力 `ni` 個）に計画の段が払う手間の上限（FB と FE で幾何・要る範囲の置き場・
/// 後ろ向きを 2 度、FE で前向きと区画。filter の表と積み上げの push。項目と層の記録の push は層の項目と群の数で数える）。
pub(super) const fn plan_work(n: u64, ni: u64) -> u64 {
    let once = cost::OP_STEP
        .saturating_mul(8)
        .saturating_add(filter::geometry_work(n, ni))
        .saturating_add(n.saturating_mul(push_cost(size_of::<PixelBox>() as u64)))
        .saturating_add(filter::zone_work(n, ni));
    once.saturating_mul(2).saturating_add(push_cost(filter::FILTER_BYTES)).saturating_add(push_cost(FX_FRAME_BYTES))
}

/// 描く段が FB に払う決まった手間（項目・層の記録と要る範囲の push・走査の窓）。
pub(crate) const FB_WORK: u64 =
    LAYER_ITEM_WORK.saturating_add(push_cost(size_of::<PixelBox>() as u64)).saturating_add(cost::OP_STEP * 4);

/// 範囲の見積もりと描く段が filter のある計画で 1 度払う、filter の置き場（要る範囲の積み上げとプリミティブの箱）を取る手間。
pub(crate) const FX_REGION_ONCE: u64 = cost::ALLOC_STEP * 2;

/// 描く段が FE に払う決まった手間（層と要る範囲を下ろし、置き場を分ける）。
pub(crate) const FE_WORK: u64 = cost::OP_STEP * 8;

/// 描く段の filter の層の一時の置き場（行の置き場 2 本・プリミティブの箱・要る範囲の積み上げ）の手間と確保。範囲の見積もりと
/// 全体の見積もりが同じ式。
pub(crate) fn filter_frame(row_len: u64, max_prims: u64, depth: u64) -> (u64, u64) {
    if row_len == 0 && max_prims == 0 && depth == 0 {
        return (0, 0);
    }
    let rows = row_len.saturating_mul(2).saturating_mul(8);
    let work = cost::fill(rows).saturating_add(cost::ALLOC_STEP.saturating_mul(3)).saturating_add(cost::OP_STEP);
    let bytes = rows
        .saturating_add(max_prims.saturating_mul(filter::WORK_BYTES))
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
            });
        }
        let c = |n: u64| usize::try_from(n).map_err(|_| b.too_large());
        Ok(EstFx {
            prims: MVec::with_capacity(b, c(np)?)?,
            inputs: MVec::with_capacity(b, c(ni)?)?,
            needs: MVec::with_capacity(b, c(np)?)?,
            free: MVec::with_capacity(b, c(np.saturating_mul(2).saturating_add(2))?)?,
            stack: MVec::with_capacity(b, depth)?,
        })
    }
}

/// filter の使い `fuse` の幾何を `prims`・`inputs` の後ろに足し、要る範囲 `need` から戻す後ろ向きを `needs` に書く。filter の
/// 領域と、中身の要る範囲（領域で切らない。領域が空ならプリミティブを足さないので空）を返す。
#[allow(clippy::too_many_arguments, reason = "見積もりと計画の置き場を分けて渡す")]
fn source(
    tree: &Tree,
    fuse: u32,
    frame: &DrawFrame,
    need: PixelBox,
    prims: &mut MVec<'_, PlanPrim>,
    inputs: &mut MVec<'_, u32>,
    needs: &mut MVec<'_, PixelBox>,
    budget: &Budget<'_>,
) -> Result<(PixelBox, PixelBox, usize), Error> {
    budget.spend(cost::OP_STEP)?;
    let Some(u) = tree.fuses.as_slice().get(fuse as usize).copied() else {
        return Ok((PixelBox::EMPTY, PixelBox::EMPTY, prims.len()));
    };
    let m = frame.place(&u.transform);
    let at = prims.len();
    let fr = filter::geometry(tree, &u, &m, prims, inputs, budget)?;
    let n = prims.len().saturating_sub(at);
    needs.clear();
    for _ in 0..n {
        needs.push(PixelBox::EMPTY)?;
    }
    let ps = prims.as_slice().get(at..).unwrap_or(&[]);
    let src = filter::backward(ps, inputs.as_slice(), need, false, needs.as_mut_slice(), budget)?;
    Ok((fr, if src.is_empty() { PixelBox::EMPTY } else { src }, at))
}

impl Tree {
    /// 見積もりの FB：中身の要る範囲 S を求め、中身の層（上限 S）を積む。中の要る範囲の箱を返す。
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
    ) -> Result<Area, Error> {
        fx.prims.clear();
        fx.inputs.clear();
        let (_, s, _) = source(self, op.a, frame, area.need, &mut fx.prims, &mut fx.inputs, &mut fx.needs, budget)?;
        fx.stack.push(FxFrame { prev: area.need, rows: [0; 2], fuse: op.a, fi: 0, item: 0, pad: 0 })?;
        let depth = open.last().map_or(0, |l| l.depth).saturating_add(1);
        open.push(EstLayer { union: PixelBox::EMPTY, child_peak: 0, depth, bpp: 0, active: 0, pad: [0; 6], limit: s })?;
        tot.layer_groups = tot.layer_groups.saturating_add(1);
        tot.layer_items = tot.layer_items.saturating_add(2);
        tot.layer_depth = tot.layer_depth.max(depth);
        tot.filter_depth = tot.filter_depth.max(fx.stack.len() as u64);
        tot.scan_width = tot.scan_width.max(s.width());
        Ok(Area::new(area.grid, s))
    }

    /// 見積もりの FE：中身の層を下ろし、見積もりの中身の和で区域と区画を求め、計画と描く段の手間と山を足す。外の要る範囲の
    /// 箱を返す（積み上げが空なら今の箱のまま）。
    pub(super) fn est_fx_end(
        &self,
        frame: &DrawFrame,
        area: Area,
        fx: &mut EstFx<'_>,
        open: &mut MVec<'_, EstLayer>,
        tot: &mut Totals,
        budget: &Budget<'_>,
    ) -> Result<Area, Error> {
        let Some(f) = fx.stack.pop() else { return Ok(area) };
        let Some(l) = open.pop() else { return Ok(area) };
        let u = l.union;
        fx.prims.clear();
        fx.inputs.clear();
        source(self, f.fuse, frame, f.prev, &mut fx.prims, &mut fx.inputs, &mut fx.needs, budget)?;
        let n = fx.prims.len() as u64;
        let ni = fx.inputs.len() as u64;
        filter::zones(fx.prims.as_mut_slice(), fx.inputs.as_slice(), u, fx.needs.as_slice(), budget)?;
        let slots = filter::assign_slots(fx.prims.as_mut_slice(), fx.inputs.as_slice(), &mut fx.free, budget)?;
        let prims = fx.prims.as_slice();
        let inputs = fx.inputs.as_slice();
        pay_layout(budget, n.saturating_mul(2).saturating_add(ni))?;
        let (slot_bytes, row_len) = filter::layout(prims, prims);
        let o = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
        // 描く段：FB（要る範囲・中身の層を透明に）と FE（要る範囲を求め直し、置き場を分け、求めて写す）
        let region = filter::region_work(n, ni);
        tot.layer_work = tot
            .layer_work
            .saturating_add(FB_WORK)
            .saturating_add(region)
            .saturating_add(cost::fill(u.area().saturating_mul(4)))
            .saturating_add(FE_WORK)
            .saturating_add(region)
            .saturating_add(n.saturating_mul(filter::LAYOUT_STEP))
            .saturating_add(filter::work_of(prims, inputs, prims, o));
        // 範囲の見積もり自身の手間（FB と FE で要る範囲を求め、FB で中身の要る範囲を積み、FE で置き場の大きさと手間を数える。
        // 置き場を取る分は filter のある描く木で 1 度：[`FX_REGION_ONCE`]）
        tot.region_self = tot
            .region_self
            .saturating_add(region.saturating_mul(2))
            .saturating_add(push_cost(size_of::<PixelBox>() as u64))
            .saturating_add(n.saturating_mul(2).saturating_add(ni).saturating_mul(filter::LAYOUT_STEP))
            .saturating_add(cost::OP_STEP.saturating_mul(4));
        // 計画の段の手間と表
        tot.plan_work = tot.plan_work.saturating_add(plan_work(n, ni));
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
            p.union = p.union.union(&o.intersect(&p.limit).intersect(&clip));
        }
        Ok(Area::new(area.grid, f.prev))
    }
}

/// 計画の filter の置き場（filter の表・プリミティブ・入力は計画が持ち続ける。要る範囲・空けた区画・積み上げは一時）。
pub(super) struct PlanFx<'b> {
    pub(super) filters: MVec<'b, PlanFilter>,
    pub(super) prims: MVec<'b, PlanPrim>,
    pub(super) inputs: MVec<'b, u32>,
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
    /// 層（上限 S）を積む。中の要る範囲の箱を返す。
    pub(super) fn plan_fx_begin(
        &self,
        cx: &mut PlanCx<'_, '_>,
        op: &Op,
        frame: &DrawFrame,
        area: Area,
        b: &Budget<'_>,
    ) -> Result<Area, Error> {
        let fx = &mut *cx.fx;
        let (pl, il) = (fx.prims.len(), fx.inputs.len());
        let (_, s, _) = source(self, op.a, frame, area.need, &mut fx.prims, &mut fx.inputs, &mut fx.needs, b)?;
        fx.prims.truncate(pl);
        fx.inputs.truncate(il);
        let fi = u32::try_from(fx.filters.len()).map_err(|_| too_many())?;
        fx.filters.push(PlanFilter {
            region: PixelBox::EMPTY,
            out: PixelBox::EMPTY,
            prims: [0; 2],
            slots: 0,
            ninputs: 0,
        })?;
        let item = u32::try_from(cx.items.len()).map_err(|_| too_many())?;
        let mut it = layer_item(ITEM_FILTER_BEGIN, PixelBox::EMPTY, 255, 0);
        it.edges = [fi, 0];
        cx.items.push(it)?;
        cx.layers.push(PlanLayer { push: item, effect: 0, union: PixelBox::EMPTY, limit: s })?;
        fx.stack.push(FxFrame { prev: area.need, rows: cx.image_rows, fuse: op.a, fi, item, pad: 0 })?;
        fx.depth = fx.depth.max(fx.stack.len() as u64);
        if !s.is_empty() {
            cx.image_rows = [cx.image_rows[0].min(s.y0), cx.image_rows[1].max(s.y1)];
        }
        Ok(Area::new(area.grid, s))
    }

    /// 計画の FE：中身の層を下ろし、幾何と後ろ向きを求め直して表に残し、中身の和から区域と遅れた値と区画を求め、FE の項目を
    /// 足し、出力の矩形を描く先の層の和に足す。外の要る範囲の箱を返す。
    pub(super) fn plan_fx_end(
        &self,
        cx: &mut PlanCx<'_, '_>,
        frame: &DrawFrame,
        area: Area,
        b: &Budget<'_>,
    ) -> Result<Area, Error> {
        let fx = &mut *cx.fx;
        let Some(f) = fx.stack.pop() else { return Ok(area) };
        cx.image_rows = f.rows;
        let Some(l) = cx.layers.pop() else { return Ok(area) };
        let u = l.union;
        let il = fx.inputs.len();
        let (fr, _, at) = source(self, f.fuse, frame, f.prev, &mut fx.prims, &mut fx.inputs, &mut fx.needs, b)?;
        let n = fx.prims.len().saturating_sub(at);
        let ninputs = u32::try_from(fx.inputs.len().saturating_sub(il)).map_err(|_| too_many())?;
        let prims = fx.prims.as_mut_slice().get_mut(at..).unwrap_or(&mut []);
        filter::zones(prims, fx.inputs.as_slice(), u, fx.needs.as_slice(), b)?;
        let slots = filter::assign_slots(prims, fx.inputs.as_slice(), &mut fx.free, b)?;
        let o = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
        // 出力の矩形は描く先の上限と据えた矩形で切る（群の層なら上限、clip・mask の層ならその矩形）
        let (t, clip) = plan_target(cx.layers.as_slice());
        let bound = t
            .and_then(|i| cx.layers.as_slice().get(i))
            .map_or(UNLIMITED, |p| if p.effect == 0 { p.limit } else { p.union });
        let out = o.intersect(&bound).intersect(&clip);
        let out = if out.is_empty() { PixelBox::EMPTY } else { out };
        let start = u32::try_from(at).map_err(|_| too_many())?;
        let count = u32::try_from(n).map_err(|_| too_many())?;
        if let Some(x) = fx.filters.get_mut(f.fi as usize) {
            *x = PlanFilter { region: fr, out, prims: [start, count], slots, ninputs };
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
        Ok(Area::new(area.grid, f.prev))
    }
}

impl<'b> PlanFx<'b> {
    /// 計画が持ち続ける表（filter・プリミティブ・入力）と、描く段の置き場の大きさ（プリミティブの数の最大・入れ子の深さの
    /// 最大）。一時の置き場は捨てる。
    pub(super) fn finish(self) -> FxTables {
        let PlanFx { filters, prims, inputs, needs, free, stack, max_prims, depth } = self;
        drop(needs);
        drop(free);
        drop(stack);
        FxTables { filters: filters.freeze(), prims: prims.freeze(), inputs: inputs.freeze(), max_prims, depth }
    }
}

/// 計画が持ち続ける filter の表（[`PlanFx::finish`]）。
pub(super) struct FxTables {
    pub(super) filters: crate::mem::Frozen<PlanFilter>,
    pub(super) prims: crate::mem::Frozen<PlanPrim>,
    pub(super) inputs: crate::mem::Frozen<u32>,
    pub(super) max_prims: u64,
    pub(super) depth: u64,
}
