//! marker を頂点ごとの描く先でなめる歩き（入れ子の marker も明示の積み上げで。計画と見積もりで同じ歩きを使う。C5・入れ子の
//! marker の単位）。
//!
//! - 積み上げの 1 段は付けた節 1 つ（[`MarkStep`]）：種類（start・mid・end）と頂点を順に歩き、頂点ごとに marker の型紙の並びを
//!   描く先 translate(頂点) · rotate(向き) · scale(倍率) · 中身の変形でなめる。並びの中の `OP_MARKER` は段を 1 つ積む
//! - 頂点・据える clip の矩形は、段ごとに 1 つの置き場の後ろに足し、段を下ろすときに切り詰める（積み上げの使い方）
//! - 文脈の塗りは段ごとに外の段の解いた記録で解く（付けた要素の塗りが文脈の塗りなら外の文脈。Chrome と同じ）
//! - 輪の多くは参照の段が切るが、use の中身が受け継ぐ marker の輪は残りうるので、今なめている型紙と同じ型紙へは降りない
//!   （1 つの道の上で同じ型紙は 1 度だけ。終わりを保つ。層の深さは平らにする段が型紙の深さの総和で抑える）
//! - 計画は歩きの手間を払い、見積もりは同じ量を計画の手間に足す（[`MarkVisit`]）

use super::{DrawFrame, fx, node_box, push_cost};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Transform;
use crate::mem::{MVec, Plain};
use crate::raster::PixelBox;
use crate::tree::marker::{VERTEX_END, VERTEX_MID, VERTEX_START, Vertex, marker_scale, vertex_transform, vertices};
use crate::tree::{
    CTX_NONE, CTX_OUTER_FILL, CTX_OUTER_STROKE, MarkerUse, NON_SCALING, OP_CLIP_BEGIN, OP_CLIP_CHILD_BEGIN,
    OP_CLIP_CHILD_END, OP_CLIP_END, OP_CLIP_PAINT, OP_CLIP_SET, OP_FILTER_BEGIN, OP_FILTER_END, OP_MARKER,
    OP_MASK_BEGIN, OP_MASK_END, Op, Tree,
};
use crate::xml::NONE;

/// 積み上げの 1 段（付けた節 1 つ）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct MarkStep {
    /// 付けた節の描く先の変形（節の変形の前）
    pre: Transform,
    /// 今なめている型紙の並びの描く先の枠（頂点ごと。型紙の中の filter の層は FB で中の枠に替え、FE で戻す。M4 の単位 D2b2）
    run: DrawFrame,
    /// 外の段の文脈で解いた付けた記録
    ctx: MarkerUse,
    node: u32,
    /// 頂点の置き場の範囲
    v0: u32,
    v1: u32,
    /// 次に見る種類（0 start・1 mid・2 end）と頂点（`v0` からの番号）
    k: u32,
    vi: u32,
    /// 今なめている型紙（NONE ならなめていない）と、並びの次の位置と終わり
    template: u32,
    pos: u32,
    end: u32,
    /// 据える clip の矩形の置き場の範囲と、次の据える clip の番号（`a0` からの番号）
    a0: u32,
    a1: u32,
    ai: u32,
    pad: u32,
}

impl Plain for MarkStep {}

/// 積み上げの 1 段の大きさ（見積もりの置き場）。
pub(super) const MARK_STEP_BYTES: u64 = size_of::<MarkStep>() as u64;
/// 頂点 1 つの大きさ（見積もりの置き場）。
pub(super) const VERTEX_BYTES: u64 = size_of::<Vertex>() as u64;

/// 歩きの置き場（計画は見積もりの山の容量で仕事ごとに 1 度取り、見積もりは伸ばしながら使う）。
pub(super) struct MarkBufs<'b> {
    pub(super) verts: MVec<'b, Vertex>,
    pub(super) rects: MVec<'b, PixelBox>,
    /// 据える clip の矩形を求める間の入れ子の積み上げ（型紙の並びの長さまで）
    pub(super) rstack: MVec<'b, u32>,
    pub(super) steps: MVec<'b, MarkStep>,
    /// 型紙ごとの、いまなめているかの印（輪で降りない。型紙の数）
    pub(super) on: MVec<'b, u8>,
    /// 据える clip の矩形を求める間の枠の積み上げ（filter の局所の面。容量は層の深さで、filter の使いのない木は取らない。
    /// M4 の単位 D2b）
    pub(super) frames: MVec<'b, DrawFrame>,
}

impl<'b> MarkBufs<'b> {
    /// 置き場を取る（容量は見積もりの山。見積もりは 0 から伸ばす）。`templates` は型紙の数、`fx_depth` は枠の積み上げの
    /// 容量（filter の使いのない木と marker のない木は 0）。
    pub(super) fn new(
        b: &'b Budget<'b>,
        caps: [usize; 4],
        templates: usize,
        any: bool,
        fx_depth: usize,
    ) -> Result<MarkBufs<'b>, Error> {
        let [v, r, s, st] = caps;
        let mut on = MVec::with_capacity(b, if any { templates } else { 0 })?;
        if any {
            on.resize_to(templates, 0)?;
        }
        Ok(MarkBufs {
            verts: MVec::with_capacity(b, v)?,
            rects: MVec::with_capacity(b, r)?,
            rstack: MVec::with_capacity(b, s)?,
            steps: MVec::with_capacity(b, st)?,
            on,
            frames: MVec::with_capacity(b, if any { fx_depth } else { 0 })?,
        })
    }
}

/// 歩きの見張り（計画と見積もりで違う所）。
pub(super) trait MarkVisit {
    /// 呼び手の計画の要る範囲（据える clip の被覆の矩形を切る。見張りが持つ `Area` の要る範囲：並びの 1 つと同じ箱。ADR-204）
    fn need(&self) -> PixelBox;
    /// 歩きが払う手間（計画は払い、見積もりは計画の手間に足して自分も決まった分を払う）
    fn charge(&mut self, work: u64) -> Result<(), Error>;
    /// 共有の口（頂点・据える clip の矩形・置き場の push）が置き場の勘定に払った分（見積もりだけが計画の手間に足す）
    fn shared(&mut self, work: u64);
    /// 置き場の長さと、据える clip の矩形を求める入れ子の積み上げに要る長さ（見積もりが山を覚える）
    fn peaks(&mut self, bufs: &MarkBufs<'_>, rstack_need: usize);
    /// 型紙の並びの 1 つ（頂点ごとの描く先・据える clip の矩形とその位置・解いた文脈）。filter の層の FB と FE は枠 `frame`
    /// を中の枠に替えて戻し、中の要る範囲は見張りが持つ（描く木の並びと同じ歩き。M4 の単位 D2b2）
    fn op(
        &mut self,
        op: &Op,
        frame: &mut DrawFrame,
        active: &[PixelBox],
        ai: &mut usize,
        ctx: &MarkerUse,
    ) -> Result<(), Error>;
}

/// 入れ子の付けた記録の文脈の塗りを外の段の解いた記録で解く（付けた要素の塗りが文脈の塗りなら、外の文脈の種類と色。外が
/// なければ塗らない。currentColor は中身の color のまま。Chrome と同じ）。
fn resolve(u: &MarkerUse, outer: Option<&MarkerUse>) -> MarkerUse {
    let mut r = *u;
    for side in 0..2usize {
        let k = u.ctx_kind.get(side).copied().unwrap_or(CTX_NONE);
        if k != CTX_OUTER_FILL && k != CTX_OUTER_STROKE {
            continue;
        }
        let (ok, oc) = match outer {
            Some(o) if k == CTX_OUTER_FILL => (o.ctx_kind[0], o.ctx_fill),
            Some(o) => (o.ctx_kind[1], o.ctx_stroke),
            None => (CTX_NONE, [0.0; 4]),
        };
        if let Some(x) = r.ctx_kind.get_mut(side) {
            *x = ok;
        }
        if side == 0 {
            r.ctx_fill = oc;
        } else {
            r.ctx_stroke = oc;
        }
    }
    r
}

/// 型紙の並びの据える clip の被覆の矩形（節の画素の箱と計画の要る範囲 `need` の交わりの和）を `out` の後ろに足す（`stack` は
/// 入れ子の積み上げ。[`super::active_rects`] もこれを呼ぶ。払うのは並びの 1 つごとの OP_STEP と push）。filter の層の中
/// （[`OP_FILTER_BEGIN`] から [`OP_FILTER_END`] まで）は要る範囲を幾何の決まった箱にする：中の要る範囲は filter の層の中身の
/// 要る範囲で、計画と見積もりはそれを中身の層の上限（据える被覆の矩形を切る描く先の上限）にするので、矩形は同じになる
/// （外の要る範囲で切ると、filter の層の中の被覆が欠ける。ADR-204・M4 の単位 D2）。局所の面の中の節は局所の画素の枠で
/// 求める（FB で外の枠を `frames` に積み、FE で戻す。払いは [`fx::fx_geo`] の分を足す。M4 の単位 D2b）。
pub(super) fn active_rects_into(
    ops: &[Op],
    tree: &Tree,
    f: &DrawFrame,
    need: PixelBox,
    (out, stack, frames): (&mut MVec<'_, PixelBox>, &mut MVec<'_, u32>, &mut MVec<'_, DrawFrame>),
    budget: &Budget<'_>,
) -> Result<(), Error> {
    stack.clear();
    frames.clear();
    let nodes = tree.nodes.as_slice();
    let mut f = *f;
    let geom = PixelBox {
        x0: (crate::geom::flatten::BOX as i64).saturating_neg(),
        y0: (crate::geom::flatten::BOX as i64).saturating_neg(),
        x1: crate::geom::flatten::BOX as i64,
        y1: crate::geom::flatten::BOX as i64,
    };
    let mut fx = 0u32;
    for op in ops {
        budget.spend(cost::OP_STEP)?;
        match op.kind {
            OP_FILTER_BEGIN => {
                fx = fx.saturating_add(1);
                frames.push(f)?;
                f = fx::fx_geo(tree, op.a, &f, budget)?.frame(&f);
            }
            OP_FILTER_END => {
                fx = fx.saturating_sub(1);
                if let Some(p) = frames.pop() {
                    f = p;
                }
            }
            OP_CLIP_BEGIN if op.a == crate::tree::CLIP_BEGIN_SET => {
                stack.push(u32::try_from(out.len()).unwrap_or(u32::MAX))?;
                out.push(PixelBox::EMPTY)?;
            }
            OP_CLIP_BEGIN | OP_CLIP_CHILD_BEGIN | OP_MASK_BEGIN => stack.push(u32::MAX)?,
            OP_CLIP_END | OP_CLIP_CHILD_END | OP_MASK_END | OP_CLIP_SET => {
                stack.pop();
            }
            OP_CLIP_PAINT => {
                if let Some(&top) = stack.last()
                    && let Some(r) = out.as_mut_slice().get_mut(top as usize)
                    && let Some(n) = nodes.get(op.a as usize)
                {
                    *r = r.union(&node_box(n, &f, 0.0, if fx > 0 { geom } else { need }));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// [`active_rects_into`] が置き場の勘定に払う分の上限（並びの 1 つごとの OP_STEP と入れ子の積み上げの push、矩形の push）。
fn active_rects_work(tops: usize, rects: usize) -> u64 {
    (tops as u64)
        .saturating_mul(cost::OP_STEP.saturating_add(push_cost(4)))
        .saturating_add((rects as u64).saturating_mul(push_cost(size_of::<PixelBox>() as u64)))
}

/// 段の種類（0 start・1 mid・2 end）の頂点の印。
const KINDS: [u8; 3] = [VERTEX_START, VERTEX_MID, VERTEX_END];

impl Tree {
    /// 描く木かタイルの中身の `OP_MARKER`（`op`）を、描く先 `base` で入れ子の marker も含めてなめる（`v` が型紙の並びの 1 つを
    /// 見る。呼び手の計画の要る範囲は `v` が持つ）。`b` は歩く段の勘定（計画か見積もり）。
    #[allow(clippy::too_many_lines, reason = "積み上げの歩きを 1 つの関数に保つ")]
    pub(super) fn walk_marks(
        &self,
        op: &Op,
        base: &DrawFrame,
        bufs: &mut MarkBufs<'_>,
        v: &mut dyn MarkVisit,
        b: &Budget<'_>,
    ) -> Result<(), Error> {
        bufs.steps.clear();
        bufs.verts.clear();
        bufs.rects.clear();
        let nodes = self.nodes.as_slice();
        let ops = self.ops.as_slice();
        let scale = base.scale;
        self.push_mark(op.a, base, None, bufs, v, b)?;
        while let Some(top) = bufs.steps.last().copied() {
            v.charge(cost::OP_STEP)?;
            let ti = bufs.steps.len().saturating_sub(1);
            if top.template != NONE {
                if top.pos < top.end {
                    if let Some(x) = bufs.steps.as_mut_slice().get_mut(ti) {
                        x.pos = x.pos.saturating_add(1);
                    }
                    let Some(&o) = ops.get(top.pos as usize) else { continue };
                    // 入れ子の marker は今の枠（型紙の中の filter の局所の面の中なら、その局所の画素への変形）で積む
                    if o.kind == OP_MARKER {
                        self.push_mark(o.a, &top.run, Some(&top.ctx), bufs, v, b)?;
                        continue;
                    }
                    let mut frame = top.run;
                    let active = bufs.rects.as_slice().get(top.a0 as usize..top.a1 as usize).unwrap_or(&[]);
                    let mut ai = top.ai as usize;
                    v.op(&o, &mut frame, active, &mut ai, &top.ctx)?;
                    if let Some(x) = bufs.steps.as_mut_slice().get_mut(ti) {
                        x.ai = u32::try_from(ai).unwrap_or(u32::MAX);
                        x.run = frame;
                    }
                    continue;
                }
                // 型紙の並びを終えた：据える clip の矩形を下ろし、型紙の印を外す
                bufs.rects.truncate(top.a0 as usize);
                if let Some(x) = bufs.on.as_mut_slice().get_mut(top.template as usize) {
                    *x = 0;
                }
                if let Some(x) = bufs.steps.as_mut_slice().get_mut(ti) {
                    x.template = NONE;
                }
                continue;
            }
            // 次の頂点の型紙の並びを始める（なければ段を下ろす）
            let Some(n) = nodes.get(top.node as usize) else {
                bufs.steps.pop();
                continue;
            };
            let nv = top.v1.saturating_sub(top.v0);
            let (mut k, mut vi) = (top.k, top.vi);
            let mut started = false;
            while k < 3 {
                let kind = KINDS.get(k as usize).copied().unwrap_or(0);
                let rec = top.ctx.markers.get(k as usize).and_then(|&m| self.markers.as_slice().get(m as usize));
                let tp = rec.and_then(|r| self.templates.as_slice().get(r.template as usize));
                let (Some(rec), Some(tp)) = (rec, tp) else {
                    v.charge(cost::OP_STEP.saturating_mul(4))?;
                    k = k.saturating_add(1);
                    vi = 0;
                    continue;
                };
                if rec.ok == 0 || vi >= nv {
                    v.charge(cost::OP_STEP.saturating_mul(4))?;
                    k = k.saturating_add(1);
                    vi = 0;
                    continue;
                }
                let Some(vert) = bufs.verts.as_slice().get(top.v0.saturating_add(vi) as usize).copied() else {
                    vi = nv;
                    continue;
                };
                vi = vi.saturating_add(1);
                v.charge(cost::OP_STEP.saturating_mul(8))?;
                // 輪：今なめている型紙と同じ型紙へは降りない
                if vert.kinds & kind == 0 || bufs.on.get(rec.template as usize).is_some_and(|&x| x != 0) {
                    continue;
                }
                // non-scaling-stroke の付けた要素は描く木の並びの節だけ（型紙の中の節は木を作る段が断る：入れ子の marker の 3 回目の
                // レビュー）。描く木の節の変形は根からの変形（描く木の並びに写した mask の中身の節は参照する要素の変形込みで、Chrome の
                // mask の要素の置き場所の変形と違う：前からの違い。G）
                let s = marker_scale(rec, top.ctx.stroke_width, n.flags & NON_SCALING != 0, &n.transform);
                let pre = top.pre.then(&n.transform).then(&vertex_transform(rec, &vert, kind, s));
                if !pre.finite() {
                    continue;
                }
                let start = tp.ops[0] as usize;
                let end = start.saturating_add(tp.ops[1] as usize);
                let tops = ops.get(start..end).unwrap_or(&[]);
                // feMorphology の倍率の比は付けた要素の枠のもの（局所の面の中の marker の中身。`run` に覚えてある）
                let frame = DrawFrame { scale, morph: top.run.morph, ink: top.run.ink, ..DrawFrame::tile(pre) };
                let a0 = bufs.rects.len();
                active_rects_into(
                    tops,
                    self,
                    &frame,
                    v.need(),
                    (&mut bufs.rects, &mut bufs.rstack, &mut bufs.frames),
                    b,
                )?;
                let a1 = bufs.rects.len();
                v.shared(active_rects_work(tops.len(), a1.saturating_sub(a0)));
                if let Some(x) = bufs.on.as_mut_slice().get_mut(rec.template as usize) {
                    *x = 1;
                }
                if let Some(x) = bufs.steps.as_mut_slice().get_mut(ti) {
                    x.k = k;
                    x.vi = vi;
                    x.template = rec.template;
                    x.pos = u32::try_from(start).unwrap_or(u32::MAX);
                    x.end = u32::try_from(end).unwrap_or(u32::MAX);
                    x.run = frame;
                    x.a0 = u32::try_from(a0).unwrap_or(u32::MAX);
                    x.a1 = u32::try_from(a1).unwrap_or(u32::MAX);
                    x.ai = 0;
                }
                v.peaks(bufs, tops.len());
                started = true;
                break;
            }
            if !started {
                // 段を下ろす（頂点の置き場を切り詰める）
                bufs.verts.truncate(top.v0 as usize);
                bufs.steps.pop();
            }
        }
        Ok(())
    }

    /// 付けた節 `node` の段を積む（頂点を置き場の後ろに足し、文脈を外の段で解く）。
    fn push_mark(
        &self,
        node: u32,
        frame: &DrawFrame,
        outer: Option<&MarkerUse>,
        bufs: &mut MarkBufs<'_>,
        v: &mut dyn MarkVisit,
        b: &Budget<'_>,
    ) -> Result<(), Error> {
        v.charge(cost::OP_STEP.saturating_mul(4))?;
        let Some(n) = self.nodes.as_slice().get(node as usize) else { return Ok(()) };
        let Some(u) = self.marker_uses.as_slice().get(n.marks as usize) else { return Ok(()) };
        let ctx = resolve(u, outer);
        let v0 = bufs.verts.len();
        vertices(self.path(n), &mut bufs.verts, b)?;
        let v1 = bufs.verts.len();
        // 頂点を求める手間（区間ごと）と頂点の push
        v.shared(
            u64::from(n.verbs[1])
                .saturating_add(1)
                .saturating_mul(cost::OP_STEP.saturating_mul(4))
                .saturating_add((v1.saturating_sub(v0) as u64).saturating_mul(push_cost(VERTEX_BYTES))),
        );
        bufs.steps.push(MarkStep {
            pre: frame.pre,
            run: DrawFrame { morph: frame.morph, ink: frame.ink, ..DrawFrame::tile(Transform::IDENTITY) },
            ctx,
            node,
            v0: u32::try_from(v0).unwrap_or(u32::MAX),
            v1: u32::try_from(v1).unwrap_or(u32::MAX),
            k: 0,
            vi: 0,
            template: NONE,
            pos: 0,
            end: 0,
            a0: 0,
            a1: 0,
            ai: 0,
            pad: 0,
        })?;
        v.shared(push_cost(MARK_STEP_BYTES));
        v.peaks(bufs, 0);
        Ok(())
    }
}
