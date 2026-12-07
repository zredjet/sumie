//! 木を作る段の終わり：描く木と効果（clip・mask の参照）を、計画と描く段が順になめる表示の並び（[`Op`]）に平らにする
//! （ADR-123）。
//!
//! - 描く木の節（持ち主 0）は節の順に [`OP_PAINT`]、層に描く群は始めで [`OP_PUSH`]・終わりで [`OP_POP`]。群の clip と mask は
//!   [`OP_POP`] の前に、clip、mask の順に描く
//! - 型紙（clipPath・mask の中身）は参照ごとに、型紙の座標系から根への変形を掛けた節の写しを節の置き場の後ろに足して描く
//!   （幾何は共有する）。写しの数は木を作る段の重み（参照ごとの実体の数）の内
//! - clip の型紙は、描く子が 42 以下で、子に none でない clip-path がなく、自身の clip-path が none か和の型の clipPath なら
//!   子の被覆の和（255 で頭打ち。shape-rendering を見ない）、ほかは子ごとの被覆を 1 − (1 − a)(1 − b) で重ねる（Chrome と同じ。
//!   ADR-114 (6)・ADR-125）。clipPath の要素自身の clip-path は、参照する要素の座標系と箱で被覆に掛ける
//! - 再帰しない：仕事の積み上げ（[`Task`]）で、節の並びの途中で効果を描くときは今の位置を積み直してから効果の仕事を積む
//! - filter の並びは群の [`OP_PUSH`] のあとに後ろの filter から [`OP_FILTER_BEGIN`] を積み、中身のあと（clip・mask の前）に
//!   [`OP_FILTER_END`] で下ろす。使いごとに写しの変形を掛けた [`FilterUse`] を足す（中身のない filter の群は、木を作る段が
//!   描かない節を 1 つ置いて範囲を持たせた。M4 の単位 D2）
//! - 要素を指す feImage（M4 の単位 E1c。ADR-209 (1)）：filter の層の中身のあと、その [`OP_FILTER_END`] の前に、feImage ごとに
//!   [`OP_IMAGE_BEGIN`]・参照先の型紙の節の写し（部分領域の原点へずらす）・[`OP_IMAGE_END`] を、プリミティブの順に並べる。
//!   [`OP_FILTER_END`] の `a` は並べた層の数（描く段は層を filter の終わりまで残す）

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::{Rect, Transform};
use crate::mem::{MVec, Plain, lower_bound};
use crate::tree::filter::{FILTER_CSS, FILTER_ELEMENT, FilterDef, Prim};
use crate::tree::{
    CLIP_BEGIN_SET, CLIP_EACH, CLIP_SUM, CRISP, Effect, FilterUse, Group, MarkerRec, MarkerUse, MaskInfo,
    OP_CLIP_BEGIN, OP_CLIP_CHILD_BEGIN, OP_CLIP_CHILD_END, OP_CLIP_END, OP_CLIP_PAINT, OP_CLIP_POP, OP_CLIP_SET,
    OP_FILTER_BEGIN, OP_FILTER_END, OP_IMAGE_BEGIN, OP_IMAGE_END, OP_MARKER, OP_MASK_BEGIN, OP_MASK_END, OP_PAINT,
    OP_POP, OP_PUSH, OWNER_SHAPE, Op, PAINT_FIRST, PAINT_SECOND, PathNode, TEMPLATE_CLIP, TEMPLATE_FILTER,
    TEMPLATE_IMAGE, TEMPLATE_MARKER, TEMPLATE_PATTERN, TEMPLATE_SHAPE, Template,
};
use crate::xml::NONE;

/// clip の子の和の型にする子の数の上限（Chrome と同じ。ADR-114 (6)）。
const CLIP_SUM_MAX: u32 = 42;

/// 仕事の種類。
const TASK_SEQ: u8 = 0;
const TASK_OP: u8 = 1;
const TASK_EFFECT: u8 = 2;
/// 群の filter の層を並びの頭から 1 つずつ下ろす（`gi` は群、`k` は次に見る filter の並びの位置。M4 の単位 E1c）
const TASK_FILTER_END: u8 = 3;
/// filter の使いの、要素を指す feImage の層を 1 つずつ並べ、終われば [`OP_FILTER_END`] を出す（`effect` は filter の効果、
/// `k` は次のプリミティブ（[`Prim::next_image`] の鎖。NONE で終わり）、`end` は並べた層の数。M4 の単位 E1c）
const TASK_IMAGE: u8 = 4;

/// 効果の仕事の印（[`Task::mode`]）：据える clip（ADR-131）。
const EFFECT_SET: u8 = 1;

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
    pad1: u8,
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
            pad1: 0,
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

    /// 据える clip の効果（和の型の被覆を据えて、群の中身を描く前に出す。ADR-131）。
    fn effect_set(e: u32, xform: Transform, bbox: Rect) -> Task {
        Task { mode: EFFECT_SET, ..Task::effect(e, xform, bbox) }
    }
}

/// 平らにした結果。
pub(crate) struct Flat<'b> {
    pub(crate) ops: MVec<'b, Op>,
    /// filter の使い（[`OP_FILTER_BEGIN`] の `a`。M4 の単位 D2）
    pub(crate) fuses: MVec<'b, FilterUse>,
    /// 描く木の並びの数（後ろは pattern の中身の並び。C4）
    pub(crate) main_ops: u32,
    pub(crate) masks: MVec<'b, MaskInfo>,
    /// 層（群・clip の被覆・mask）の入れ子の深さの最大（計画の開いた層の並びの容量）
    pub(crate) depth: u32,
}

#[allow(clippy::too_many_arguments, reason = "平らにする段の入力の表をそのまま受ける")]
/// 描く木と効果を表示の並びに平らにする（型紙の写しの節は `nodes` の後ろに足す。`ops_cap`・`masks_cap` は重みの上限）。
pub(crate) fn flatten<'b>(
    nodes: &mut MVec<'b, PathNode>,
    groups: &mut [Group],
    templates: &mut [Template],
    effects: &[Effect],
    (filters, prims): (&[FilterDef], &[Prim]),
    muses: &[MarkerUse],
    markers: &[MarkerRec],
    ops_cap: usize,
    masks_cap: usize,
    fuses_cap: usize,
    budget: &'b Budget<'b>,
) -> Result<Flat<'b>, Error> {
    let main_end = u32::try_from(nodes.len()).map_err(|_| budget.too_large())?;
    let mut ops: MVec<'b, Op> = MVec::with_capacity(budget, ops_cap)?;
    let mut masks: MVec<'b, MaskInfo> = MVec::with_capacity(budget, masks_cap)?;
    let mut fuses: MVec<'b, FilterUse> = MVec::with_capacity(budget, fuses_cap)?;
    // clip の型紙ごとの型：描く子の要素の数（木を作る段が数えた。ADR-124）が 42 を超えるか、木を作る段が子ごとの印を付けた
    // （子に none でない clip-path・自身の clip-path が引けない）か、自身の clip-path の鎖の先が子ごとなら子ごと（ADR-125）
    let each = clip_kinds(templates, effects, budget)?;
    // clip・mask がなければ不透明度を α に畳める群：clip が和の型だけ（mask なし）か、参照がみな引けなかったなら畳む
    // （Chrome は形の clip を描くたびに掛け、不透明度は命令 1 つに畳む。ADR-124）
    fold_groups(nodes, groups, templates, effects, each.as_slice(), budget)?;
    let groups: &[Group] = groups;
    let mut open: MVec<'_, u32> = MVec::new(budget);
    let mut stack: MVec<'_, Task> = MVec::new(budget);
    // 描く木の並び、続けて pattern の型紙ごとの中身の並び（中身の座標系。タイルへの変形は計画が掛ける。C4）
    let mut main_ops = 0u32;
    for job in 0..=templates.len() {
        budget.spend(cost::OP_STEP)?;
        let start = u32::try_from(ops.len()).map_err(|_| budget.too_large())?;
        let seq = if job == 0 {
            Task::seq(SEQ_MAIN, 0, 0, 0, main_end, 0, 0, Transform::IDENTITY)
        } else {
            let ti = job.saturating_sub(1);
            let Some(t) = templates.get(ti) else { continue };
            if t.kind != TEMPLATE_PATTERN && t.kind != TEMPLATE_MARKER {
                continue;
            }
            budget.spend(cost::search(groups.len() as u64))?;
            let gi = u32::try_from(lower_bound(groups, |g| g.first < t.first)).unwrap_or(u32::MAX);
            let owner = u32::try_from(job).map_err(|_| budget.too_large())?;
            let seq = Task::seq(SEQ_MAIN, 0, owner, t.first, t.end, gi, 0, Transform::IDENTITY);
            if t.kind == TEMPLATE_MARKER {
                // marker の中身：箱の切り取りは被覆を据えてから中身を描く（画素の中心で切る節。C5）。中の marker も描く（入れ子の
                // marker。Chrome と同じ）
                if t.clip != NONE {
                    ops.push(Op { kind: OP_CLIP_BEGIN, mode: CLIP_SUM, pad: [0; 2], a: CLIP_BEGIN_SET })?;
                    ops.push(Op { kind: OP_CLIP_PAINT, mode: 0, pad: [0; 2], a: t.clip })?;
                    ops.push(Op { kind: OP_CLIP_SET, mode: 0, pad: [0; 2], a: 0 })?;
                    stack.push(Task::op(OP_CLIP_POP, 0))?;
                }
            }
            seq
        };
        stack.push(seq)?;
        let templates_ro: &[Template] = templates;
        // pattern・marker の中身の filter も描く（枠は計画が仕事ごとに決める。M4 の単位 D2b2）
        let mut fo = FilterOut { fuses: &mut fuses, filters, prims };
        while let Some(task) = stack.pop() {
            budget.spend(cost::OP_STEP)?;
            match task.kind {
                TASK_OP => ops.push(task.op)?,
                TASK_FILTER_END => filter_end_next(task, groups, effects, &fo, &mut stack, budget)?,
                TASK_IMAGE => {
                    image_layer(task, groups, templates_ro, effects, &fo, &mut ops, &mut stack, open.len(), budget)?
                }
                TASK_EFFECT => effect(
                    task,
                    groups,
                    templates_ro,
                    effects,
                    each.as_slice(),
                    &mut ops,
                    &mut masks,
                    &mut stack,
                    open.len(),
                )?,
                _ => run_seq(
                    task,
                    nodes,
                    groups,
                    Ctx { templates: templates_ro, effects, each: each.as_slice(), muses },
                    &mut ops,
                    &mut open,
                    &mut stack,
                    &mut fo,
                    budget,
                )?,
            }
        }
        let end = u32::try_from(ops.len()).map_err(|_| budget.too_large())?;
        if job == 0 {
            main_ops = end;
        } else if let Some(t) = templates.get_mut(job.saturating_sub(1)) {
            t.ops = [start, end.saturating_sub(start)];
        }
    }
    drop((open, stack, each));
    // 層（群・clip の被覆・mask）の入れ子の深さの最大（計画と見積もりの開いた層の並びの容量）。marker の型紙の並びは付けた
    // 節の所の層の上に積むので、入れ子の鎖に沿った marker の型紙の深さの和の最大を足す（輪があれば総和。C5・ADR-162）
    let depth_of = |range: &[Op]| -> Result<u32, Error> {
        let (mut depth, mut max_depth) = (0u32, 0u32);
        for op in range {
            budget.spend(cost::OP_STEP)?;
            match op.kind {
                // feImage の層は filter の終わりまで残る（[`OP_IMAGE_END`] では下ろさず、[`OP_FILTER_END`] が `a` 個を
                // まとめて下ろす。M4 の単位 E1c）
                OP_PUSH | OP_CLIP_BEGIN | OP_CLIP_CHILD_BEGIN | OP_MASK_BEGIN | OP_FILTER_BEGIN | OP_IMAGE_BEGIN => {
                    depth = depth.saturating_add(1);
                    max_depth = max_depth.max(depth);
                }
                OP_POP | OP_CLIP_CHILD_END | OP_CLIP_END | OP_MASK_END | OP_CLIP_POP => depth = depth.saturating_sub(1),
                OP_FILTER_END => depth = depth.saturating_sub(op.a.saturating_add(1)),
                _ => {}
            }
        }
        Ok(max_depth)
    };
    let marker_depth =
        marker_chain_depth(templates, ops.as_slice(), nodes.as_slice(), muses, markers, &depth_of, budget)?;
    let max_depth = depth_of(ops.as_slice())?.saturating_add(marker_depth);
    Ok(Flat { ops, fuses, main_ops, masks, depth: max_depth })
}

/// filter の使いを足す置き場と、filter の型紙。
struct FilterOut<'x, 'b> {
    fuses: &'x mut MVec<'b, FilterUse>,
    filters: &'x [FilterDef],
    /// filter のプリミティブ（要素を指す feImage の鎖をたどる。M4 の単位 E1c）
    prims: &'x [Prim],
}

/// 群 `g` の filter の並びの `k` 番目の型紙（filter の型紙でなければ None）。
fn def_at<'f>(g: &Group, effects: &[Effect], filters: &'f [FilterDef], k: u32) -> Option<&'f FilterDef> {
    if k >= g.filters[1] {
        return None;
    }
    effects
        .get(g.filters[0].saturating_add(k) as usize)
        .filter(|e| e.kind == TEMPLATE_FILTER)
        .and_then(|e| filters.get(e.template as usize))
}

/// 群 `g` の filter の並びの `k` 番目を、前の url の filter の使いの末に畳むか：CSS の型紙（まだ描かない関数を含まない）の直前が
/// filter の要素の型紙のもの。畳んだ型紙は層を作らず、url の使いの [`FilterUse::post`] になる（Chrome は並び全体を 1 つの連鎖と
/// して、url のあとの CSS の関数をその url の filter の結果の色の空間で 8 ビットに置かずに当てる。ADR-207 (17)。E1a の 3 回目の
/// レビュー）。
fn folded_post(g: &Group, effects: &[Effect], filters: &[FilterDef], k: u32) -> bool {
    let Some(j) = k.checked_sub(1) else { return false };
    let (Some(a), Some(b)) = (def_at(g, effects, filters, k), def_at(g, effects, filters, j)) else { return false };
    a.kind == FILTER_CSS && a.later == 0 && a.prims[1] > 0 && b.kind == FILTER_ELEMENT
}

/// 群 `g` の filter の並びの `k` 番目を、次の url の filter の連鎖の頭に畳むか：並びの頭（前に url の filter がない）の色の関数だけの
/// CSS の型紙（`per_pixel`）の直後が filter の要素の型紙で、CSS の型紙が α を変えないか、url の型紙が SourceAlpha を読まないもの。
/// 畳んだ型紙は層を作らず、url の使いの [`FilterUse::pre`] になる（Chrome は色の段を遅らせ、url の filter の最後の値が連鎖なら
/// 局所の面を写したあとに、ぼかし・merge などで連鎖が切れればその前に当てる。ADR-207 (8)。E1a の 2 回目のレビュー）。url の filter のあとの CSS の型紙は前の url の末に畳む（[`folded_post`]）。
fn folded_pre(g: &Group, effects: &[Effect], filters: &[FilterDef], k: u32) -> bool {
    let after_url =
        k.checked_sub(1).and_then(|j| def_at(g, effects, filters, j)).is_some_and(|d| d.kind == FILTER_ELEMENT);
    let next = k.saturating_add(1);
    let (Some(a), Some(b)) = (def_at(g, effects, filters, k), def_at(g, effects, filters, next)) else { return false };
    !after_url
        && a.kind == FILTER_CSS
        && a.per_pixel != 0
        && a.later == 0
        && a.prims[1] > 0
        && b.kind == FILTER_ELEMENT
        && (a.keeps_alpha != 0 || b.reads_alpha == 0)
}

/// 群 `g` の filter の並びの `k` 番目を、隣の url の filter の使いに畳むか（層を作らない）。
fn folded(g: &Group, effects: &[Effect], filters: &[FilterDef], k: u32) -> bool {
    folded_pre(g, effects, filters, k) || folded_post(g, effects, filters, k)
}

/// 群 `g` の filter の層を積む（並びの後ろの filter から。中身に先に掛かるものがいちばん上。M4 の単位 D2）。描く変形が軸に
/// 平行でない filter は、計画が局所の面で描く（M4 の単位 D2b。ADR-198 (4)(a)）。pattern・marker の中身の filter も同じ
/// （描く変形はタイルと頂点ごとに計画が決める。D2b2）。
fn filter_begins(
    g: &Group,
    xform: &Transform,
    effects: &[Effect],
    ops: &mut MVec<'_, Op>,
    fo: &mut FilterOut<'_, '_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    for k in (0..g.filters[1]).rev() {
        budget.spend(cost::OP_STEP)?;
        let Some(e) = effects.get(g.filters[0].saturating_add(k) as usize).filter(|e| e.kind == TEMPLATE_FILTER) else {
            continue;
        };
        if folded(g, effects, fo.filters, k) {
            continue;
        }
        // 直前の CSS の色の関数の型紙を頭に、直後の CSS の型紙を末に畳む
        let template = |j: u32| effects.get(g.filters[0].saturating_add(j) as usize).map_or(NONE, |x| x.template);
        let pre = match k.checked_sub(1) {
            Some(j) if folded_pre(g, effects, fo.filters, j) => template(j),
            _ => NONE,
        };
        let next = k.saturating_add(1);
        let post = if folded_post(g, effects, fo.filters, next) { template(next) } else { NONE };
        let transform = xform.then(&e.transform);
        let at = u32::try_from(fo.fuses.len()).map_err(|_| budget.too_large())?;
        fo.fuses.push(FilterUse {
            transform,
            bbox: e.bbox,
            vp: e.vp,
            def: e.template,
            pre,
            post,
            vp_known: e.mode,
            pad: [0; 3],
        })?;
        ops.push(Op { kind: OP_FILTER_BEGIN, mode: 0, pad: [0; 2], a: at })?;
    }
    Ok(())
}

/// 群 `gi` の filter の層を下ろす仕事を積む（仕事は積んだ逆の順に進むので、clip・mask の仕事のあとに積む。層は並びの頭
/// （中身にいちばん近い層）から 1 つずつ下ろす：[`filter_end_next`]）。`xform` は群の要素の座標系から根への変形の外の分
/// （[`filter_begins`] と同じ）。
fn filter_ends(g: &Group, gi: u32, xform: &Transform, stack: &mut MVec<'_, Task>) -> Result<(), Error> {
    if g.filters[1] == 0 {
        return Ok(());
    }
    stack.push(Task { kind: TASK_FILTER_END, gi, k: 0, ..Task::seq(0, 0, 0, 0, 0, 0, 0, *xform) })
}

/// 群の filter の並びの `t.k` 番目から、次に層を下ろす filter（畳んだ型紙は層がない）を探し、続きの仕事と、その使いの
/// feImage の層を並べる仕事（終われば [`OP_FILTER_END`] を出す）を積む（M4 の単位 E1c）。
fn filter_end_next(
    t: Task,
    groups: &[Group],
    effects: &[Effect],
    fo: &FilterOut<'_, '_>,
    stack: &mut MVec<'_, Task>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Some(g) = groups.get(t.gi as usize) else { return Ok(()) };
    let mut k = t.k;
    while k < g.filters[1] {
        budget.spend(cost::OP_STEP)?;
        let ei = g.filters[0].saturating_add(k);
        let next = k.saturating_add(1);
        if let Some(e) = effects.get(ei as usize).filter(|e| e.kind == TEMPLATE_FILTER)
            && !folded(g, effects, fo.filters, k)
        {
            if next < g.filters[1] {
                stack.push(Task { k: next, ..t })?;
            }
            let first = fo.filters.get(e.template as usize).map_or(NONE, |d| d.first_image);
            return stack.push(Task { kind: TASK_IMAGE, effect: ei, k: first, end: 0, ..t });
        }
        k = next;
    }
    Ok(())
}

/// filter の使い（効果 `t.effect`）の、要素を指す feImage の層を 1 つ並べる（M4 の単位 E1c。ADR-209 (1)）：続きの仕事を積み、
/// [`OP_IMAGE_BEGIN`]（`a` は木のプリミティブの番号）を出し、[`OP_IMAGE_END`] と参照先の型紙の節の並びを積む。中身の変形は
/// 使いの変形 · 参照先の写し（[`crate::tree::filter::image_map`]：部分領域の原点へのずらし。参照先に % の長さがあれば、表示の
/// 領域 → 部分領域の写し。Chrome と同じ）。型紙がない・領域が解けない・写しが作れない feImage は層を作らない（透明）。鎖の終わりで [`OP_FILTER_END`]（`a` は並べた層の数）を出す。
#[allow(clippy::too_many_arguments, reason = "平らにする途中の置き場をまとめて渡す")]
fn image_layer<'b>(
    t: Task,
    groups: &[Group],
    templates: &[Template],
    effects: &[Effect],
    fo: &FilterOut<'_, '_>,
    ops: &mut MVec<'b, Op>,
    stack: &mut MVec<'_, Task>,
    gbase: usize,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Some(p) = fo.prims.get(t.k as usize) else {
        return ops.push(Op { kind: OP_FILTER_END, mode: 0, pad: [0; 2], a: t.end });
    };
    let e = effects.get(t.effect as usize);
    let tp = templates.get(p.image as usize).filter(|x| x.kind == TEMPLATE_IMAGE);
    let map = e.zip(tp).and_then(|(e, tp)| {
        let def = fo.filters.get(e.template as usize)?;
        let un = crate::tree::filter::Units::new(e.bbox, e.vp, e.mode != 0);
        crate::tree::filter::image_map(crate::tree::filter::image_sub(def, p, &un)?, tp)
    });
    let (Some(e), Some(tp), Some(map)) = (e, tp, map) else {
        return stack.push(Task { k: p.next_image, ..t });
    };
    stack.push(Task { k: p.next_image, end: t.end.saturating_add(1), ..t })?;
    ops.push(Op { kind: OP_IMAGE_BEGIN, mode: 0, pad: [0; 2], a: t.k })?;
    stack.push(Task::op(OP_IMAGE_END, 0))?;
    budget.spend(cost::search(groups.len() as u64))?;
    let gi = u32::try_from(lower_bound(groups, |g| g.first < tp.first)).unwrap_or(u32::MAX);
    let content = t.xform.then(&e.transform).then(&map);
    // 型紙の節の持ち主は型紙の番号 ＋ 1
    stack.push(Task::seq(
        SEQ_MAIN,
        0,
        p.image.saturating_add(1),
        tp.first,
        tp.end,
        gi,
        u32::try_from(gbase).unwrap_or(u32::MAX),
        content,
    ))
}

/// [`marker_chain_depth`] の積み上げの 1 段：型紙・次に見る並びの位置・その `OP_MARKER` の次の種類・降りる先の鎖の深さの最大。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ChainStep {
    t: u32,
    pos: u32,
    k: u32,
    below: u32,
}

impl Plain for ChainStep {}

/// [`ChainStep`] の大きさ（木を作る段の重みの `CHAIN_STEP_BYTES` と照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) const fn chain_step_size() -> u64 {
    size_of::<ChainStep>() as u64
}

/// 入れ子の marker の鎖に沿った型紙の層の深さの和の最大（型紙の並びの `OP_MARKER` が付けた marker の型紙へ降りる。明示の
/// 積み上げ。入れ子の marker の単位）。型紙の間に輪がなければ型紙ごとに覚えた深さで決まる。use の中身が受け継ぐ marker の輪は
/// 参照の段が切らずに残りうる：計画の歩きは 1 つの道の上で同じ型紙へ二度降りないので、輪に当たったら marker の型紙の自分の
/// 深さの総和を上限にする（覚えた深さは入り口に依るので使い回せない。入れ子の marker の 1 回目のレビュー）。
fn marker_chain_depth(
    templates: &[Template],
    ops: &[Op],
    nodes: &[PathNode],
    muses: &[MarkerUse],
    markers: &[MarkerRec],
    depth_of: &dyn Fn(&[Op]) -> Result<u32, Error>,
    budget: &Budget<'_>,
) -> Result<u32, Error> {
    if markers.is_empty() {
        return Ok(0);
    }
    let n = templates.len();
    // 型紙ごとの状態（0 まだ・1 積み上げの上・2 済み）と、鎖の深さ（済みなら自分の深さ ＋ 降りる先の最大）
    let mut state: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
    state.resize_to(n, 0)?;
    let mut chain: MVec<'_, u32> = MVec::with_capacity(budget, n)?;
    chain.resize_to(n, 0)?;
    let mut stack: MVec<'_, ChainStep> = MVec::new(budget);
    let range = |t: usize| {
        templates
            .get(t)
            .map_or(0..0, |tp| (tp.ops[0] as usize)..(tp.ops[0] as usize).saturating_add(tp.ops[1] as usize))
    };
    let mut best = 0u32;
    // marker の型紙の自分の深さの総和と、輪に当たったか
    let mut total = 0u32;
    let mut cyclic = false;
    for root in 0..n {
        budget.spend(cost::OP_STEP)?;
        if templates.get(root).is_none_or(|t| t.kind != TEMPLATE_MARKER) || state.get(root) != Some(&0) {
            continue;
        }
        if let Some(x) = state.as_mut_slice().get_mut(root) {
            *x = 1;
        }
        stack.push(ChainStep {
            t: u32::try_from(root).unwrap_or(NONE),
            pos: u32::try_from(range(root).start).unwrap_or(NONE),
            k: 0,
            below: 0,
        })?;
        while let Some(top) = stack.last().copied() {
            budget.spend(cost::OP_STEP)?;
            let ChainStep { t, pos, k, below } = top;
            let r = range(t as usize);
            // 次の OP_MARKER の次の種類の marker の型紙
            let mut next: Option<(u32, u32, u32)> = None;
            let (mut p, mut kk) = (pos as usize, k);
            while p < r.end {
                budget.spend(cost::OP_STEP)?;
                let Some(op) = ops.get(p) else { break };
                if op.kind == OP_MARKER && kk < 3 {
                    let child = nodes
                        .get(op.a as usize)
                        .and_then(|nd| muses.get(nd.marks as usize))
                        .and_then(|u| u.markers.get(kk as usize))
                        .and_then(|&m| markers.get(m as usize))
                        .filter(|rec| rec.ok != 0)
                        .map(|rec| rec.template);
                    kk = kk.saturating_add(1);
                    if let Some(c) = child {
                        next = Some((c, u32::try_from(p).unwrap_or(NONE), kk));
                        break;
                    }
                    continue;
                }
                p = p.saturating_add(1);
                kk = 0;
            }
            match next {
                Some((c, p, kk)) => {
                    if let Some(x) = stack.as_mut_slice().last_mut() {
                        *x = ChainStep { t, pos: p, k: kk, below };
                    }
                    match state.get(c as usize).copied() {
                        Some(0) => {
                            if let Some(x) = state.as_mut_slice().get_mut(c as usize) {
                                *x = 1;
                            }
                            stack.push(ChainStep {
                                t: c,
                                pos: u32::try_from(range(c as usize).start).unwrap_or(NONE),
                                k: 0,
                                below: 0,
                            })?;
                        }
                        Some(2) => {
                            let d = chain.get(c as usize).copied().unwrap_or(0);
                            if let Some(x) = stack.as_mut_slice().last_mut() {
                                x.below = x.below.max(d);
                            }
                        }
                        // 積み上げの上（輪）：降りない（上限は総和）。表の外も降りない
                        Some(1) => cyclic = true,
                        _ => {}
                    }
                }
                None => {
                    let own = depth_of(ops.get(r).unwrap_or(&[]))?;
                    total = total.saturating_add(own);
                    let d = own.saturating_add(below);
                    if let Some(x) = chain.as_mut_slice().get_mut(t as usize) {
                        *x = d;
                    }
                    if let Some(x) = state.as_mut_slice().get_mut(t as usize) {
                        *x = 2;
                    }
                    best = best.max(d);
                    stack.pop();
                    if let Some(x) = stack.as_mut_slice().last_mut() {
                        x.below = x.below.max(d);
                    }
                }
            }
        }
    }
    Ok(if cyclic { best.max(total) } else { best })
}

/// 節の並びを進める（効果を描くところで、今の位置を積み直して効果の仕事を積み、戻る）。
#[allow(clippy::too_many_arguments, reason = "平らにする途中の置き場をまとめて渡す")]
fn run_seq<'b>(
    mut t: Task,
    nodes: &mut MVec<'b, PathNode>,
    groups: &[Group],
    cx: Ctx<'_>,
    ops: &mut MVec<'b, Op>,
    open: &mut MVec<'_, u32>,
    stack: &mut MVec<'_, Task>,
    fo: &mut FilterOut<'_, '_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Ctx { templates, effects, each: _, muses } = cx;
    loop {
        budget.spend(cost::OP_STEP)?;
        // 終わった群を閉じる：clip と mask を描いてから層を下ろす（据えた clip の群は外すだけ。ADR-131）
        if open.len() > t.gbase as usize
            && let Some(&gi) = open.last()
            && groups.get(gi as usize).is_none_or(|g| g.end <= t.k)
        {
            open.pop();
            let g = groups.get(gi as usize).copied();
            stack.push(t)?;
            if g.is_some_and(|g| clip_only(&g, cx)) {
                stack.push(Task::op(OP_CLIP_POP, gi))?;
                return Ok(());
            }
            stack.push(Task::op(OP_POP, gi))?;
            if let Some(g) = g {
                // 仕事は積んだ逆の順に進むので、mask を先に積む（clip を先に描く）。filter の層はその前に下ろす
                for e in [g.mask, g.clip] {
                    if let Some(x) = effects.get(e as usize) {
                        stack.push(Task::effect(e, t.xform.then(&x.transform), x.bbox))?;
                    }
                }
                if t.seq != SEQ_CLIP {
                    filter_ends(&g, gi, &t.xform, stack)?;
                }
            }
            return Ok(());
        }
        if t.k >= t.end {
            return Ok(());
        }
        // 始まる群を開く（clip の中身は層にしない：子の clip-path は、節を描いてから掛ける）
        let mut child_clips = 0u32;
        let gi_start = t.gi;
        while let Some(g) = groups.get(t.gi as usize) {
            if g.first > t.k {
                break;
            }
            budget.spend(cost::OP_STEP)?;
            if g.first == t.k && g.owner == t.owner && g.end > g.first && g.layered() {
                if t.seq == SEQ_CLIP {
                    if g.clip != NONE {
                        child_clips = child_clips.saturating_add(1);
                    }
                } else if clip_only(g, cx)
                    && let Some(x) = effects.get(g.clip as usize)
                {
                    // 層の要らない clip の群：被覆を据えてから中身を描く（Chrome は描くたびに掛ける。ADR-131）
                    open.push(t.gi)?;
                    let e = g.clip;
                    t.gi = t.gi.saturating_add(1);
                    stack.push(t)?;
                    stack.push(Task::effect_set(e, t.xform.then(&x.transform), x.bbox))?;
                    return Ok(());
                } else {
                    open.push(t.gi)?;
                    ops.push(Op { kind: OP_PUSH, mode: 0, pad: [0; 2], a: t.gi })?;
                    filter_begins(g, &t.xform, effects, ops, fo, budget)?;
                }
            }
            t.gi = t.gi.saturating_add(1);
        }
        // 中に入った別の型紙の節と群は飛ばす（型紙は節と群の範囲が続いている。参照ごとになめない。始まる群を開いてから。
        // 型紙の頭に別の型紙があっても、範囲の途中から終わりへ飛ぶ：範囲は入れ子なので、くり返せば外の型紙も飛ぶ。ADR-124・
        // C2a の 2 回目のレビュー）
        if let Some(n) = nodes.as_slice().get(t.k as usize)
            && n.owner != t.owner
            && let Some(inner) = templates.get(n.owner.saturating_sub(1) as usize)
            && n.owner != 0
            && inner.first <= t.k
            && inner.end > t.k
        {
            t.k = inner.end;
            budget.spend(cost::search(groups.len() as u64))?;
            let gi = lower_bound(groups, |g| g.first < inner.end);
            t.gi = u32::try_from(gi).unwrap_or(u32::MAX).max(t.gi);
            continue;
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
            // 和の型の clip の子は shape-rendering を見ずに反エイリアスで切る（Chrome と同じ。子ごとの型は crispEdges も使う。
            // ADR-125）
            let flags = if t.seq == SEQ_CLIP && t.mode == CLIP_SUM { n.flags & !CRISP } else { n.flags };
            nodes.push(PathNode {
                transform: t.xform.then(&n.transform),
                bounds: n.bounds.transformed(&t.xform),
                flags,
                ..n
            })?;
            at
        };
        if t.seq != SEQ_CLIP {
            // marker（paint-order の位置。marker の中身の中の marker も。C5・入れ子の marker）
            let at_mark = muses.get(n.marks as usize).filter(|u| u.markers.iter().any(|&m| m != NONE)).map(|u| u.at);
            let paint = |mode: u8| Op { kind: OP_PAINT, mode, pad: [0; 2], a: at };
            let mark = Op { kind: OP_MARKER, mode: 0, pad: [0; 2], a: at };
            match at_mark {
                None => ops.push(paint(0))?,
                Some(crate::style::computed::MARKERS_FIRST) => {
                    ops.push(mark)?;
                    ops.push(paint(0))?;
                }
                Some(crate::style::computed::MARKERS_BETWEEN) => {
                    ops.push(paint(PAINT_FIRST))?;
                    ops.push(mark)?;
                    ops.push(paint(PAINT_SECOND))?;
                }
                Some(_) => {
                    ops.push(paint(0))?;
                    ops.push(mark)?;
                }
            }
            continue;
        }
        if t.mode == CLIP_SUM {
            ops.push(Op { kind: OP_CLIP_PAINT, mode: 0, pad: [0; 2], a: at })?;
            continue;
        }
        // 子ごとの型：子の被覆を積み、子の clip-path（use とその参照先の両方なら両方）を順に掛けてから重ねる
        ops.push(Op { kind: OP_CLIP_CHILD_BEGIN, mode: 0, pad: [0; 2], a: 0 })?;
        ops.push(Op { kind: OP_CLIP_PAINT, mode: 0, pad: [0; 2], a: at })?;
        if child_clips == 0 {
            ops.push(Op { kind: OP_CLIP_CHILD_END, mode: 0, pad: [0; 2], a: 0 })?;
            continue;
        }
        // 今の位置と子の終わりを積み、その上に節で始まる群の clip を積む（掛け合わせは順に依らない）
        let k = t.k.saturating_sub(1);
        let gi_end = t.gi;
        stack.push(t)?;
        stack.push(Task::op(OP_CLIP_CHILD_END, 0))?;
        for gi in gi_start..gi_end {
            budget.spend(cost::OP_STEP)?;
            let Some(g) = groups.get(gi as usize) else { break };
            if g.first == k
                && g.owner == t.owner
                && g.end > g.first
                && g.layered()
                && let Some(x) = effects.get(g.clip as usize)
            {
                stack.push(Task::effect(g.clip, t.xform.then(&x.transform), x.bbox))?;
            }
        }
        return Ok(());
    }
}

/// 平らにする段が引く型紙・効果・clip の型の数・節に付けた marker。
#[derive(Clone, Copy)]
struct Ctx<'a> {
    muses: &'a [MarkerUse],
    templates: &'a [Template],
    effects: &'a [Effect],
    each: &'a [u32],
}

/// 層の要らない clip の群か（不透明度 1・混ぜ方なし・mask なし・filter なし・部分木に様式の混ぜ方がない（隔てだけの群も
/// 据える）で、clip が CSS の基本の形か和の型の clipPath）。
/// Chrome は層を作らず、clip を描くたびに掛ける（ADR-131）。
fn clip_only(g: &Group, cx: Ctx<'_>) -> bool {
    // 隔ては、部分木に様式で混ぜ方があるときだけ層が要る（混ぜ方のある clip の群も隔てる：Chrome と同じ）
    if g.mask != NONE
        || g.opacity < 1.0
        || g.blend != crate::style::computed::BLEND_NORMAL
        || g.sblend != 0
        || g.filters[1] > 0
    {
        return false;
    }
    match cx.effects.get(g.clip as usize) {
        Some(e) if e.kind == TEMPLATE_SHAPE => true,
        Some(e) => {
            cx.templates.get(e.template as usize).is_some_and(|t| t.kind == TEMPLATE_CLIP)
                && cx.each.get(e.template as usize).is_some_and(|&c| c <= CLIP_SUM_MAX)
        }
        None => false,
    }
}

/// clip の型紙ごとの型の数（42 以下なら和の型。子ごとなら `u32::MAX`）：描く子の要素の数か、木を作る段の子ごとの印、または
/// 自身の clip-path の鎖の先（引けた clipPath）が子ごと（Chrome と同じ。輪は取り除いてあるので鎖は有限。型紙ごとに 1 度だけ
/// たどる。ADR-125）。
fn clip_kinds<'b>(templates: &[Template], effects: &[Effect], budget: &'b Budget<'b>) -> Result<MVec<'b, u32>, Error> {
    let n = templates.len();
    let mut each: MVec<'_, u32> = MVec::with_capacity(budget, n)?;
    for t in templates {
        budget.spend(cost::OP_STEP)?;
        each.push(if t.each != 0 { u32::MAX } else { t.children })?;
    }
    // 0 まだ・1 決まった・2 たどっている
    let mut state: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
    state.resize_to(n, 0)?;
    let mut path: MVec<'_, u32> = MVec::new(budget);
    let next_of = |j: u32| -> Option<u32> {
        let t = templates.get(j as usize)?;
        let e = effects.get(t.clip as usize).filter(|e| e.kind == TEMPLATE_CLIP)?;
        let u = e.template;
        templates.get(u as usize).filter(|x| x.kind == TEMPLATE_CLIP).map(|_| u)
    };
    for i in 0..n {
        budget.spend(cost::OP_STEP)?;
        if state.as_slice().get(i).copied() != Some(0) {
            continue;
        }
        path.clear();
        let mut j = i as u32;
        let tail_each = loop {
            budget.spend(cost::OP_STEP)?;
            if let Some(s) = state.as_mut_slice().get_mut(j as usize) {
                *s = 2;
            }
            path.push(j)?;
            match next_of(j) {
                None => break false,
                Some(u) => match state.as_slice().get(u as usize).copied() {
                    Some(0) => j = u,
                    Some(1) => break each.as_slice().get(u as usize).is_some_and(|&c| c > CLIP_SUM_MAX),
                    _ => break false,
                },
            }
        };
        // 鎖の後ろから決める
        let mut next_each = tail_each;
        while let Some(p) = path.pop() {
            budget.spend(cost::OP_STEP)?;
            if let Some(c) = each.as_mut_slice().get_mut(p as usize) {
                if next_each {
                    *c = u32::MAX;
                }
                next_each = *c > CLIP_SUM_MAX;
            }
            if let Some(s) = state.as_mut_slice().get_mut(p as usize) {
                *s = 1;
            }
        }
    }
    Ok(each)
}

/// clip・mask がなければ不透明度を α に畳める群（木を作る段の `fold` の印）を、clip が和の型だけ（mask なし）か参照がみな
/// 引けなかったときに畳む：群の持ち主の同じ 1 つの節の塗りか線の α に不透明度を掛け、群の不透明度を 1 にする（ADR-124）。
fn fold_groups(
    nodes: &mut MVec<'_, PathNode>,
    groups: &mut [Group],
    templates: &[Template],
    effects: &[Effect],
    each: &[u32],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    for g in groups.iter_mut() {
        budget.spend(cost::OP_STEP)?;
        if g.fold == 0 {
            continue;
        }
        g.fold = 0;
        if g.mask != NONE {
            continue;
        }
        let sum_clip = match effects.get(g.clip as usize) {
            None => true,
            // CSS の基本の形はいつも和の型（ADR-130）
            Some(e) if e.kind == TEMPLATE_SHAPE => true,
            Some(e) => {
                let ok = templates.get(e.template as usize).is_some_and(|t| t.kind == TEMPLATE_CLIP);
                ok && each.get(e.template as usize).is_some_and(|&c| c <= CLIP_SUM_MAX)
            }
        };
        if !sum_clip {
            continue;
        }
        // 群の持ち主の同じ節（ただ 1 つ）を探す（範囲に入った型紙の節は飛ばす）
        let mut found = false;
        for k in g.first..g.end {
            budget.spend(cost::OP_STEP)?;
            let Some(n) = nodes.as_mut_slice().get_mut(k as usize) else { break };
            if n.owner != g.owner {
                continue;
            }
            // marker の中身の文脈の塗りの不透明度にも掛ける（計画が付けた要素の色に掛ける。C5 の 1 回目のレビュー）
            if n.flags & crate::tree::HAS_FILL != 0 {
                n.fill[3] *= g.opacity;
                n.ctx_opacity[0] *= g.opacity;
            } else {
                n.stroke[3] *= g.opacity;
                n.ctx_opacity[1] *= g.opacity;
            }
            found = true;
            break;
        }
        if found {
            g.opacity = 1.0;
            g.isolate = 0;
        }
    }
    Ok(())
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
    // CSS の基本の形：clip の節 1 つを和の型で描く（節の写しの変形は効果の変形。ADR-130）
    if e.kind == TEMPLATE_SHAPE {
        let k = e.template;
        let gi = u32::try_from(lower_bound(groups, |g| g.first < k)).unwrap_or(u32::MAX);
        let set = t.mode == EFFECT_SET;
        ops.push(Op { kind: OP_CLIP_BEGIN, mode: CLIP_SUM, pad: [0; 2], a: if set { CLIP_BEGIN_SET } else { 0 } })?;
        stack.push(Task::op(if set { OP_CLIP_SET } else { OP_CLIP_END }, 0))?;
        stack.push(Task::seq(
            SEQ_CLIP,
            CLIP_SUM,
            OWNER_SHAPE,
            k,
            k.saturating_add(1),
            gi,
            u32::try_from(gbase).unwrap_or(u32::MAX),
            t.xform,
        ))?;
        return Ok(());
    }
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
        let set = t.mode == EFFECT_SET && mode == CLIP_SUM;
        ops.push(Op { kind: OP_CLIP_BEGIN, mode, pad: [0; 2], a: if set { CLIP_BEGIN_SET } else { 0 } })?;
        stack.push(Task::op(if set { OP_CLIP_SET } else { OP_CLIP_END }, 0))?;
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
    // 参照する要素の mask-mode（alpha・luminance）は mask の要素の mask-type に勝つ（ADR-136）
    let alpha = match e.mode {
        crate::style::computed::MASK_MODE_ALPHA => 1,
        crate::style::computed::MASK_MODE_LUMINANCE => 0,
        _ => tp.alpha,
    };
    masks.push(MaskInfo { transform: base, rect, alpha, pad: [0; 7] })?;
    ops.push(Op { kind: OP_MASK_BEGIN, mode: 0, pad: [0; 2], a: m })?;
    stack.push(Task::op(OP_MASK_END, m))?;
    stack.push(Task::seq(SEQ_MAIN, 0, owner, tp.first, end, gi, gbase, content))?;
    Ok(())
}
