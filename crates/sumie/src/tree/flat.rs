//! 木を作る段の終わり：描く木と効果（clip・mask の参照）を、計画と描く段が順になめる表示の並び（[`Op`]）に平らにする
//! （ADR-123）。
//!
//! - 描く木の節（持ち主 0）は節の順に [`OP_PAINT`]、層に描く群は始めで [`OP_PUSH`]・終わりで [`OP_POP`]。群の clip と mask は
//!   [`OP_POP`] の前に、clip、mask の順に描く
//! - 型紙（clipPath・mask の中身）は参照ごとに、型紙の座標系から根への変形を掛けた節の写しを節の置き場の後ろに足して描く
//!   （幾何は共有する）。写しの数は木を作る段の重み（参照ごとの実体の数）の内
//! - clip の型紙は、描く子が 42 以下で子に clip-path がなければ子の被覆の和（255 で頭打ち）、ほかは子ごとの被覆を
//!   1 − (1 − a)(1 − b) で重ねる（Chrome と同じ。ADR-114 (6)）。clipPath の要素自身の clip-path は、参照する要素の座標系と箱で
//!   被覆に掛ける
//! - 再帰しない：仕事の積み上げ（[`Task`]）で、節の並びの途中で効果を描くときは今の位置を積み直してから効果の仕事を積む

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::{Rect, Transform};
use crate::mem::{MVec, Plain, lower_bound};
use crate::tree::{
    CLIP_EACH, CLIP_SUM, Effect, Group, MaskInfo, OP_CLIP_BEGIN, OP_CLIP_CHILD_BEGIN, OP_CLIP_CHILD_END, OP_CLIP_END,
    OP_CLIP_PAINT, OP_MASK_BEGIN, OP_MASK_END, OP_PAINT, OP_POP, OP_PUSH, Op, PathNode, TEMPLATE_CLIP, Template,
};
use crate::xml::NONE;

/// clip の子の和の型にする子の数の上限（Chrome と同じ。ADR-114 (6)）。
const CLIP_SUM_MAX: u32 = 42;

/// 仕事の種類。
const TASK_SEQ: u8 = 0;
const TASK_OP: u8 = 1;
const TASK_EFFECT: u8 = 2;

/// 節の並びの種類。
const SEQ_MAIN: u8 = 0;
const SEQ_CLIP: u8 = 1;

/// 仕事 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Task {
    kind: u8,
    /// 節の並びの種類（[`SEQ_MAIN`] は描く木と mask の中身、[`SEQ_CLIP`] は clip の中身）
    seq: u8,
    /// clip の型（[`CLIP_SUM`]・[`CLIP_EACH`]）
    mode: u8,
    pad: u8,
    /// 節の並び：持ち主・次の節・終わり・次に見る群・開いた群の積み上げの底
    owner: u32,
    k: u32,
    end: u32,
    gi: u32,
    gbase: u32,
    /// 表示の並びの 1 つ（[`TASK_OP`]）か効果の番号（[`TASK_EFFECT`]）
    op: Op,
    effect: u32,
    pad2: u32,
    /// 節の並び：型紙の座標系から根への変形。効果：要素のユーザー座標系から根への変形
    xform: Transform,
    /// 効果：要素の外接矩形
    bbox: Rect,
}

impl Plain for Task {}

/// [`Task`] の大きさ（木を作る段の重みの `TASK_BYTES` と照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) const fn task_size() -> u64 {
    size_of::<Task>() as u64
}

impl Task {
    #[allow(clippy::too_many_arguments, reason = "節の並びの欄をそのまま受ける")]
    fn seq(seq: u8, mode: u8, owner: u32, k: u32, end: u32, gi: u32, gbase: u32, xform: Transform) -> Task {
        Task {
            kind: TASK_SEQ,
            seq,
            mode,
            pad: 0,
            owner,
            k,
            end,
            gi,
            gbase,
            op: Op { kind: 0, mode: 0, pad: [0; 2], a: 0 },
            effect: NONE,
            pad2: 0,
            xform,
            bbox: Rect::EMPTY,
        }
    }

    fn op(kind: u8, a: u32) -> Task {
        Task {
            kind: TASK_OP,
            op: Op { kind, mode: 0, pad: [0; 2], a },
            ..Task::seq(0, 0, 0, 0, 0, 0, 0, Transform::IDENTITY)
        }
    }

    fn effect(e: u32, xform: Transform, bbox: Rect) -> Task {
        Task { kind: TASK_EFFECT, effect: e, xform, bbox, ..Task::seq(0, 0, 0, 0, 0, 0, 0, Transform::IDENTITY) }
    }
}

/// 平らにした結果。
pub(crate) struct Flat<'b> {
    pub(crate) ops: MVec<'b, Op>,
    pub(crate) masks: MVec<'b, MaskInfo>,
    /// 群の層の入れ子の深さの最大（計画の開いた層の並びの容量）
    pub(crate) depth: u32,
}

/// 描く木と効果を表示の並びに平らにする（型紙の写しの節は `nodes` の後ろに足す。`ops_cap`・`masks_cap` は重みの上限）。
pub(crate) fn flatten<'b>(
    nodes: &mut MVec<'b, PathNode>,
    groups: &[Group],
    templates: &[Template],
    effects: &[Effect],
    ops_cap: usize,
    masks_cap: usize,
    budget: &'b Budget<'b>,
) -> Result<Flat<'b>, Error> {
    let main_end = u32::try_from(nodes.len()).map_err(|_| budget.too_large())?;
    let mut ops: MVec<'b, Op> = MVec::with_capacity(budget, ops_cap)?;
    let mut masks: MVec<'b, MaskInfo> = MVec::with_capacity(budget, masks_cap)?;
    // clip の型紙ごとの型：描く子の数と、子の clip-path
    let mut each: MVec<'_, u32> = MVec::with_capacity(budget, templates.len())?;
    each.resize_to(templates.len(), 0)?;
    for n in nodes.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if n.owner != 0
            && let Some(c) = each.as_mut_slice().get_mut(n.owner.saturating_sub(1) as usize)
        {
            *c = c.saturating_add(1);
        }
    }
    for g in groups {
        budget.spend(cost::OP_STEP)?;
        if g.owner != 0
            && g.clip != NONE
            && let Some(c) = each.as_mut_slice().get_mut(g.owner.saturating_sub(1) as usize)
        {
            *c = u32::MAX;
        }
    }
    let mut open: MVec<'_, u32> = MVec::new(budget);
    let mut stack: MVec<'_, Task> = MVec::new(budget);
    stack.push(Task::seq(SEQ_MAIN, 0, 0, 0, main_end, 0, 0, Transform::IDENTITY))?;
    let mut depth = 0u32;
    let mut max_depth = 0u32;
    while let Some(task) = stack.pop() {
        budget.spend(cost::OP_STEP)?;
        match task.kind {
            TASK_OP => {
                if task.op.kind == OP_POP {
                    depth = depth.saturating_sub(1);
                }
                ops.push(task.op)?;
            }
            TASK_EFFECT => {
                effect(task, groups, templates, effects, each.as_slice(), &mut ops, &mut masks, &mut stack, open.len())?
            }
            _ => {
                let before = ops.len();
                run_seq(task, nodes, groups, effects, &mut ops, &mut open, &mut stack, budget)?;
                // 積んだ層の数だけ深くなる（下ろす OP_POP は仕事として出る）
                for op in ops.as_slice().get(before..).unwrap_or(&[]) {
                    if op.kind == OP_PUSH {
                        depth = depth.saturating_add(1);
                        max_depth = max_depth.max(depth);
                    }
                }
            }
        }
    }
    drop((open, stack, each));
    Ok(Flat { ops, masks, depth: max_depth })
}

/// 節の並びを進める（効果を描くところで、今の位置を積み直して効果の仕事を積み、戻る）。
#[allow(clippy::too_many_arguments, reason = "平らにする途中の置き場をまとめて渡す")]
fn run_seq<'b>(
    mut t: Task,
    nodes: &mut MVec<'b, PathNode>,
    groups: &[Group],
    effects: &[Effect],
    ops: &mut MVec<'b, Op>,
    open: &mut MVec<'_, u32>,
    stack: &mut MVec<'_, Task>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    loop {
        budget.spend(cost::OP_STEP)?;
        // 終わった群を閉じる：clip と mask を描いてから層を下ろす
        if open.len() > t.gbase as usize
            && let Some(&gi) = open.last()
            && groups.get(gi as usize).is_none_or(|g| g.end <= t.k)
        {
            open.pop();
            let g = groups.get(gi as usize).copied();
            stack.push(t)?;
            stack.push(Task::op(OP_POP, gi))?;
            if let Some(g) = g {
                // 仕事は積んだ逆の順に進むので、mask を先に積む（clip を先に描く）
                for e in [g.mask, g.clip] {
                    if let Some(x) = effects.get(e as usize) {
                        stack.push(Task::effect(e, t.xform.then(&x.transform), x.bbox))?;
                    }
                }
            }
            return Ok(());
        }
        if t.k >= t.end {
            return Ok(());
        }
        // 始まる群を開く（clip の中身は層にしない：子の clip-path だけを覚える）
        let mut child_clip = NONE;
        while let Some(g) = groups.get(t.gi as usize) {
            if g.first > t.k {
                break;
            }
            budget.spend(cost::OP_STEP)?;
            if g.first == t.k && g.owner == t.owner && g.end > g.first && g.layered() {
                if t.seq == SEQ_CLIP {
                    if g.clip != NONE {
                        child_clip = g.clip;
                    }
                } else {
                    open.push(t.gi)?;
                    ops.push(Op { kind: OP_PUSH, mode: 0, pad: [0; 2], a: t.gi })?;
                }
            }
            t.gi = t.gi.saturating_add(1);
        }
        let k = t.k;
        t.k = t.k.saturating_add(1);
        let Some(n) = nodes.as_slice().get(k as usize).copied() else { continue };
        if n.owner != t.owner {
            continue;
        }
        // 描く木の節はそのまま、型紙の節は変形を掛けた写しを足す
        let at = if t.owner == 0 {
            k
        } else {
            let at = u32::try_from(nodes.len()).map_err(|_| budget.too_large())?;
            nodes.push(PathNode {
                transform: t.xform.then(&n.transform),
                bounds: n.bounds.transformed(&t.xform),
                ..n
            })?;
            at
        };
        if t.seq != SEQ_CLIP {
            ops.push(Op { kind: OP_PAINT, mode: 0, pad: [0; 2], a: at })?;
            continue;
        }
        if t.mode == CLIP_SUM {
            ops.push(Op { kind: OP_CLIP_PAINT, mode: 0, pad: [0; 2], a: at })?;
            continue;
        }
        // 子ごとの型：子の被覆を積み、子の clip-path を掛けてから重ねる
        ops.push(Op { kind: OP_CLIP_CHILD_BEGIN, mode: 0, pad: [0; 2], a: 0 })?;
        ops.push(Op { kind: OP_CLIP_PAINT, mode: 0, pad: [0; 2], a: at })?;
        match effects.get(child_clip as usize) {
            Some(x) => {
                stack.push(t)?;
                stack.push(Task::op(OP_CLIP_CHILD_END, 0))?;
                stack.push(Task::effect(child_clip, t.xform.then(&x.transform), x.bbox))?;
                return Ok(());
            }
            None => ops.push(Op { kind: OP_CLIP_CHILD_END, mode: 0, pad: [0; 2], a: 0 })?,
        }
    }
}

/// 効果 1 つを始める（始めの印を出し、終わりの印・clipPath 自身の clip-path・型紙の節の並びを積む）。`t.xform` は要素の
/// ユーザー座標系から根への変形、`t.bbox` は要素の外接矩形。
#[allow(clippy::too_many_arguments, reason = "平らにする途中の置き場をまとめて渡す")]
fn effect<'b>(
    t: Task,
    groups: &[Group],
    templates: &[Template],
    effects: &[Effect],
    each: &[u32],
    ops: &mut MVec<'b, Op>,
    masks: &mut MVec<'b, MaskInfo>,
    stack: &mut MVec<'_, Task>,
    gbase: usize,
) -> Result<(), Error> {
    let Some(e) = effects.get(t.effect as usize) else { return Ok(()) };
    let Some(tp) = templates.get(e.template as usize) else { return Ok(()) };
    let base = t.xform;
    let bbox = t.bbox;
    let (bw, bh) = (bbox.x1 - bbox.x0, bbox.y1 - bbox.y0);
    // objectBoundingBox の中身：箱の幅か高さが 0（空）なら中身を描かない（clip は何も残さず、mask は何も見せない）
    let degenerate = !(bw > 0.0 && bh > 0.0 && bw.is_finite() && bh.is_finite());
    // clipPath の変形は要素のユーザー座標系で、objectBoundingBox の箱の変形の外（Chrome と同じ）
    let outer = base.then(&tp.transform);
    let content = if tp.units_obb != 0 {
        outer.then(&Transform { a: bw, b: 0.0, c: 0.0, d: bh, e: bbox.x0, f: bbox.y0 })
    } else {
        outer
    };
    let skip = tp.units_obb != 0 && degenerate;
    let gi = u32::try_from(lower_bound(groups, |g| g.first < tp.first)).unwrap_or(u32::MAX);
    let gbase = u32::try_from(gbase).unwrap_or(u32::MAX);
    // 型紙の節の持ち主は型紙の番号 ＋ 1
    let owner = e.template.saturating_add(1);
    let end = if skip { tp.first } else { tp.end };
    if tp.kind == TEMPLATE_CLIP {
        let count = each.get(e.template as usize).copied().unwrap_or(0);
        let mode = if count > CLIP_SUM_MAX { CLIP_EACH } else { CLIP_SUM };
        ops.push(Op { kind: OP_CLIP_BEGIN, mode, pad: [0; 2], a: 0 })?;
        stack.push(Task::op(OP_CLIP_END, 0))?;
        // clipPath の要素自身の clip-path は、参照する要素の座標系と箱で被覆に掛ける
        if tp.clip != NONE {
            stack.push(Task::effect(tp.clip, base, bbox))?;
        }
        stack.push(Task::seq(SEQ_CLIP, mode, owner, tp.first, end, gi, gbase, content))?;
        return Ok(());
    }
    // mask の領域（objectBoundingBox なら箱に対する割合）
    let r = tp.region;
    let (rx, ry, rw, rh) = (r[0], r[1], r[2], r[3]);
    let rect = if tp.region_obb != 0 {
        if degenerate {
            Rect::EMPTY
        } else {
            Rect {
                x0: bbox.x0 + rx * bw,
                y0: bbox.y0 + ry * bh,
                x1: bbox.x0 + (rx + rw) * bw,
                y1: bbox.y0 + (ry + rh) * bh,
            }
        }
    } else {
        Rect { x0: rx, y0: ry, x1: rx + rw, y1: ry + rh }
    };
    let rect = if rect.x1 > rect.x0 && rect.y1 > rect.y0 { rect } else { Rect::EMPTY };
    let m = u32::try_from(masks.len()).unwrap_or(u32::MAX);
    masks.push(MaskInfo { transform: base, rect, alpha: tp.alpha, linear: tp.linear, pad: [0; 6] })?;
    ops.push(Op { kind: OP_MASK_BEGIN, mode: 0, pad: [0; 2], a: m })?;
    stack.push(Task::op(OP_MASK_END, m))?;
    stack.push(Task::seq(SEQ_MAIN, 0, owner, tp.first, end, gi, gbase, content))?;
    Ok(())
}
