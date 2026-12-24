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
//! - 節の並び（描く木・型紙の中身）は、持ち主の同じ節と群だけを鎖（[`Links`]）でたどる：型紙の範囲の間に入ったほかの型紙の
//!   節と群は見ない。参照ごとの手間は、その型紙の自分の節と群の数だけ（見積もりの数え方と同じ。ADR-211）
//! - filter の並びは群の [`OP_PUSH`] のあとに後ろの層から [`OP_FILTER_BEGIN`] を積み、中身のあと（clip・mask の前）に
//!   [`OP_FILTER_END`] で下ろす。層ごとに、写しの変形を掛けた [`FilterUse`] を区間の数だけ続けて足す（中身のない filter の群は、
//!   木を作る段が描かない節を 1 つ置いて範囲を持たせた。M4 の単位 D2）。並びは Chrome と同じく 1 つの連鎖・1 つの層にする
//!   （M4 の単位 E1d。ADR-210）：続く url の filter と間・後ろの CSS の型紙は同じ層の区間（[`walk_next`]）。並びに 2 つ以上
//!   あるときの領域が空の url の filter は飛ばす（[`alive`]）
//! - 要素を指す feImage（M4 の単位 E1c。ADR-209 (1)）：filter の層の中身のあと、その [`OP_FILTER_END`] の前に、feImage ごとに
//!   [`OP_IMAGE_BEGIN`]・参照先の型紙の節の写し（部分領域の原点へずらす）・[`OP_IMAGE_END`] を、プリミティブの順に並べる。
//!   [`OP_FILTER_END`] の `a` は並べた層の数（描く段は層を filter の終わりまで残す）

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::{Rect, Transform};
use crate::mem::{MVec, Plain};
use crate::tree::filter::{FILTER_ELEMENT, FilterDef, Prim, READS_ALPHA, filter_tainted};
use crate::tree::{
    CLIP_BEGIN_SET, CLIP_EACH, CLIP_SUM, CRISP, EFFECT_VISIBLE, Effect, FilterUse, Group, MarkerRec, MarkerUse,
    MaskInfo, OP_CLIP_BEGIN, OP_CLIP_CHILD_BEGIN, OP_CLIP_CHILD_END, OP_CLIP_END, OP_CLIP_PAINT, OP_CLIP_POP,
    OP_CLIP_SET, OP_FILTER_BEGIN, OP_FILTER_END, OP_IMAGE_BEGIN, OP_IMAGE_END, OP_MARKER, OP_MASK_BEGIN, OP_MASK_END,
    OP_PAINT, OP_POP, OP_PUSH, OWNER_SHAPE, Op, PAINT_FIRST, PAINT_SECOND, PathNode, TEMPLATE_CLIP, TEMPLATE_FILTER,
    TEMPLATE_IMAGE, TEMPLATE_MARKER, TEMPLATE_PATTERN, TEMPLATE_SHAPE, Template,
};
use crate::xml::NONE;

/// clip の子の和の型にする子の数の上限（Chrome と同じ。ADR-114 (6)）。
const CLIP_SUM_MAX: u32 = 42;

/// 仕事の種類。
const TASK_SEQ: u8 = 0;
const TASK_OP: u8 = 1;
const TASK_EFFECT: u8 = 2;
/// 群の filter の層を並びの頭から下ろす：層の区間ごとに、要素を指す feImage の層を 1 つずつ並べ、層の終わりで
/// [`OP_FILTER_END`] を出す（`gi` は群、`owner`・`mode` は並びの歩き（[`ListWalk`] の位置と状態）、`pad1` は開いた層がある印、
/// `effect` は今の区間の filter の効果、`k` は次のプリミティブ（[`Prim::next_image`] の鎖。NONE なら次の区間へ進む）、`end` は
/// 今の層に並べた feImage の層の数。M4 の単位 E1c・E1d）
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
    /// 節の並び：持ち主・持ち主の同じ次の節（なければ NONE）・終わり・持ち主の同じ次の群（なければ NONE）・開いた群の
    /// 積み上げの底（節と群は [`Links`] の鎖でたどる）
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
    paints: &[crate::tree::PaintRec],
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
    // 持ち主ごとの節と群の鎖（節の並びは鎖でたどる。ADR-211）
    let links = links(nodes.as_slice(), groups, templates.len().saturating_add(1), budget)?;
    // clip・mask がなければ不透明度を α に畳める群：clip が和の型だけ（mask なし）か、参照がみな引けなかったなら畳む
    // （Chrome は形の clip を描くたびに掛け、不透明度は命令 1 つに畳む。ADR-124）
    let own = links.group_node.as_slice();
    fold_groups(nodes, groups, templates, effects, (filters, paints), (each.as_slice(), own), budget)?;
    let groups: &[Group] = groups;
    let chains = links.chains();
    let mut open: MVec<'_, u32> = MVec::new(budget);
    let mut stack: MVec<'_, Task> = MVec::new(budget);
    // 描く木の並び、続けて pattern の型紙ごとの中身の並び（中身の座標系。タイルへの変形は計画が掛ける。C4）
    let mut main_ops = 0u32;
    for job in 0..=templates.len() {
        budget.spend(cost::OP_STEP)?;
        let start = u32::try_from(ops.len()).map_err(|_| budget.too_large())?;
        let seq = if job == 0 {
            let (k, gi) = chains.start(0);
            Task::seq(SEQ_MAIN, 0, 0, k, main_end, gi, 0, Transform::IDENTITY)
        } else {
            let ti = job.saturating_sub(1);
            let Some(t) = templates.get(ti) else { continue };
            if t.kind != TEMPLATE_PATTERN && t.kind != TEMPLATE_MARKER {
                continue;
            }
            let owner = u32::try_from(job).map_err(|_| budget.too_large())?;
            let (k, gi) = chains.start(owner);
            let seq = Task::seq(SEQ_MAIN, 0, owner, k, t.end, gi, 0, Transform::IDENTITY);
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
                TASK_IMAGE => image_layer(
                    task,
                    groups,
                    templates_ro,
                    effects,
                    &fo,
                    chains,
                    &mut ops,
                    &mut stack,
                    open.len(),
                    budget,
                )?,
                TASK_EFFECT => effect(
                    task,
                    templates_ro,
                    effects,
                    each.as_slice(),
                    chains,
                    &mut ops,
                    &mut masks,
                    &mut stack,
                    open.len(),
                )?,
                _ => run_seq(
                    task,
                    nodes,
                    groups,
                    Ctx { templates: templates_ro, effects, each: each.as_slice(), muses, chains },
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
    drop((open, stack, each, links));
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

/// 持ち主ごとの節と群の鎖（[`links`]）。型紙の節と群は描く木と同じ置き場にあり、型紙の範囲の間にほかの型紙の節と群が入る
/// （入れ子の型紙・描かない入れ物の中の型紙・外の群）。節の並びを参照ごとに範囲でなめると、間に入ったものの数だけ手間が
/// かかる（見積もりは参照ごとに持ち主の同じ節と群だけを数えるので、入れ子の深さや間の型紙の数だけ下回る）。持ち主の同じ
/// 節と群だけを鎖でたどる（ADR-211）。
struct Links<'b> {
    /// 節ごとの、持ち主の同じ次の節（なければ NONE）。持ち主が番兵の節は鎖に入れない：CSS の基本の形の clip と表示の領域の
    /// 切り取りは、効果が節の番号で指す節 1 つだけの並び。marker の箱は、並びを通らずに型紙の `clip` の番号でじかに描く
    node_next: MVec<'b, u32>,
    /// 群ごとの、持ち主の同じ次の群（なければ NONE）
    group_next: MVec<'b, u32>,
    /// 群ごとの、群の始まり以後の持ち主の同じ最初の節（なければ NONE。群の範囲の内かは使う側が見る）
    group_node: MVec<'b, u32>,
    /// 持ち主（0 は描く木、ほかは型紙の番号 ＋ 1）ごとの最初の節と最初の群（なければ NONE）
    node_head: MVec<'b, u32>,
    group_head: MVec<'b, u32>,
}

/// [`Links`] の欄 1 つの大きさ（木を作る段の重みの `LINK_BYTES` と照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) const fn link_size() -> u64 {
    size_of::<u32>() as u64
}

impl Links<'_> {
    fn chains(&self) -> Chains<'_> {
        Chains {
            node_next: self.node_next.as_slice(),
            group_next: self.group_next.as_slice(),
            node_head: self.node_head.as_slice(),
            group_head: self.group_head.as_slice(),
        }
    }
}

/// 節の並びをたどる鎖（[`Links`] の借り）。
#[derive(Clone, Copy)]
struct Chains<'a> {
    node_next: &'a [u32],
    group_next: &'a [u32],
    node_head: &'a [u32],
    group_head: &'a [u32],
}

impl Chains<'_> {
    /// 持ち主 `owner` の節の並びの始まり（最初の節と最初の群。なければ NONE）。
    fn start(&self, owner: u32) -> (u32, u32) {
        let at = owner as usize;
        (self.node_head.get(at).copied().unwrap_or(NONE), self.group_head.get(at).copied().unwrap_or(NONE))
    }

    /// 節 `k` の、持ち主の同じ次の節（なければ NONE）。
    fn node_after(&self, k: u32) -> u32 {
        self.node_next.get(k as usize).copied().unwrap_or(NONE)
    }

    /// 群 `gi` の、持ち主の同じ次の群（なければ NONE）。
    fn group_after(&self, gi: u32) -> u32 {
        self.group_next.get(gi as usize).copied().unwrap_or(NONE)
    }
}

/// 持ち主ごとの節と群の鎖を作る（`owners` は持ち主の数：型紙の数 ＋ 1）。節と群を後ろから 1 度ずつなめ、持ち主ごとの頭に
/// つなぐ。群の表は始まりの昇順（木を作る段が開いた順に足し、節は増えるだけ）なので、節 `k` を見る前に始まりが `k` 以後の
/// 群を見れば、そのときの節の頭が「群の始まり以後の持ち主の同じ最初の節」。手間は節と群の数だけ（ADR-211）。
fn links<'b>(nodes: &[PathNode], groups: &[Group], owners: usize, budget: &'b Budget<'b>) -> Result<Links<'b>, Error> {
    let filled = |n: usize| -> Result<MVec<'b, u32>, Error> {
        let mut v: MVec<'b, u32> = MVec::with_capacity(budget, n)?;
        v.resize_to(n, NONE)?;
        Ok(v)
    };
    let mut node_next = filled(nodes.len())?;
    let mut group_next = filled(groups.len())?;
    let mut group_node = filled(groups.len())?;
    let mut node_head = filled(owners)?;
    let mut group_head = filled(owners)?;
    let mut k = nodes.len();
    let mut gi = groups.len();
    loop {
        // 始まりが k 以後の群（まだ見ていないもの）
        while let Some(at) = gi.checked_sub(1) {
            let Some(g) = groups.get(at) else { break };
            if (g.first as usize) < k {
                break;
            }
            budget.spend(cost::OP_STEP)?;
            gi = at;
            let own = g.owner as usize;
            let Some(head) = group_head.as_mut_slice().get_mut(own) else { continue };
            if let Some(x) = group_next.as_mut_slice().get_mut(at) {
                *x = *head;
            }
            *head = u32::try_from(at).map_err(|_| budget.too_large())?;
            if let Some(x) = group_node.as_mut_slice().get_mut(at) {
                *x = node_head.get(own).copied().unwrap_or(NONE);
            }
        }
        let Some(at) = k.checked_sub(1) else { break };
        budget.spend(cost::OP_STEP)?;
        k = at;
        let Some(n) = nodes.get(at) else { continue };
        let Some(head) = node_head.as_mut_slice().get_mut(n.owner as usize) else { continue };
        if let Some(x) = node_next.as_mut_slice().get_mut(at) {
            *x = *head;
        }
        *head = u32::try_from(at).map_err(|_| budget.too_large())?;
    }
    Ok(Links { node_next, group_next, group_node, node_head, group_head })
}

/// filter の使いを足す置き場と、filter の型紙。
struct FilterOut<'x, 'b> {
    fuses: &'x mut MVec<'b, FilterUse>,
    filters: &'x [FilterDef],
    /// filter のプリミティブ（要素を指す feImage の鎖をたどる。M4 の単位 E1c）
    prims: &'x [Prim],
}

/// 群の filter の並びの歩き（層と連鎖の区切りを決める。前向きに 1 度なめる。M4 の単位 E1d。ADR-210 (2)）。層を積む所
/// （[`filter_begins`]）と下ろす所（[`image_layer`]）が同じ歩きをする。
#[derive(Debug, Clone, Copy)]
struct ListWalk {
    /// 次に見る並びの位置
    k: u32,
    /// [`WALK_NONE`]・[`WALK_CHAIN`]・[`WALK_PRE`]・[`WALK_PRE_ALPHA`]・[`WALK_CSS`]
    state: u8,
}

/// 開いた連鎖がない（次の生きた型紙は層の頭）。
const WALK_NONE: u8 = 0;
/// url の filter の連鎖が開いている（続く url の filter と CSS の型紙は同じ層の区間）。
const WALK_CHAIN: u8 = 1;
/// 層の頭からの CSS の型紙の続きが開いている（前に生きた url の filter がない）：みな色の関数だけで、α を変えない（続く CSS の
/// 型紙と url の filter は同じ層の区間）。CSS の続きの 3 つの印は弱い方ほど大きい（続きの印は大きい方を取る）。
const WALK_PRE: u8 = 2;
/// CSS の型紙の続きが開いている：みな色の関数だけで、α を変えるものがある（続く CSS の型紙と、SourceAlpha を読まない url の
/// filter は同じ層の区間）。
const WALK_PRE_ALPHA: u8 = 3;
/// CSS の型紙の続きが開いている：色の関数だけでないもの（ぼかし・影）がある（続く CSS の型紙は同じ層の区間。url の filter は
/// 層の頭）。
const WALK_CSS: u8 = 4;

/// 群 `g` の filter の並びの `k` 番目の、生きた型紙（層の区間になるもの）とその効果：filter の効果で型紙があり、url の filter
/// なら、並びが url 1 つだけ（[`Effect::single`]）か、領域が解けるもの。並びに 2 つ以上あるときの、領域が空か解けない url の
/// filter は飛ばす（Chrome 158 と同じ：結果も、後ろの CSS の関数の色の空間も変えない。url 1 つだけなら飛ばさず、幾何が空を
/// 返して要素を描かない。ADR-210 (3)）。
fn alive<'f>(g: &Group, effects: &[Effect], filters: &'f [FilterDef], k: u32) -> Option<(&'f FilterDef, Effect)> {
    if k >= g.filters[1] {
        return None;
    }
    let e = effects.get(g.filters[0].saturating_add(k) as usize).filter(|e| e.kind == TEMPLATE_FILTER)?;
    let d = filters.get(e.template as usize)?;
    if d.kind == FILTER_ELEMENT && e.single == 0 {
        crate::tree::filter::Units::new(e.bbox, e.vp, e.mode != 0).region(d)?;
    }
    Some((d, *e))
}

/// 歩きを進め、次の区間（並びの位置と、層の頭か）を返す（終わりは None）。なめた型紙 1 つに 1 歩を払う（先を読まない：
/// 区切りは今までの型紙だけで決まる）。
/// - url の filter：開いた連鎖があれば（前に生きた url の filter があるか、層の頭からの CSS の型紙の続きが色の関数だけ
///   （`per_pixel`）で、α を変えないか url の型紙が SourceAlpha を読まないなら）その区間、なければ層の頭。Chrome は並び全体を
///   1 つの連鎖として求める：続く url の filter は前の区間の結果を SourceGraphic に、その α を SourceAlpha にする（ADR-210
///   (1)）。頭に畳んだ色の関数は url の filter の SourceGraphic の上の色の段になる（Chrome は色の段を遅らせ、連鎖の最後の値が
///   色の段の連鎖なら局所の面を写したあとに、ぼかし・merge などで連鎖が切れればその前に当てる。ADR-207 (8)）
/// - CSS の型紙：開いた url の filter の連鎖か CSS の型紙の続きがあればその区間（前の区間の
///   結果の続き。その色の空間で 8 ビットに置かずに当たる。ADR-207 (17)）。なければ層の頭で、CSS の型紙の続きを開く。木を作る
///   段は引けた url ごとに CSS の型紙を切るので、間の url の filter を飛ばした CSS の関数は 2 つの型紙になる：同じ層の区間に
///   して、書かなかった並び（1 つの型紙）と同じ絵にする（Chrome と同じ。E1d の 1 回目のレビューの重大。ADR-210 (3)）
fn walk_next(
    w: &mut ListWalk,
    g: &Group,
    effects: &[Effect],
    filters: &[FilterDef],
    budget: &Budget<'_>,
) -> Result<Option<(u32, bool)>, Error> {
    while w.k < g.filters[1] {
        budget.spend(cost::OP_STEP)?;
        let k = w.k;
        w.k = k.saturating_add(1);
        let Some((d, _)) = alive(g, effects, filters, k) else { continue };
        if d.kind == FILTER_ELEMENT {
            let joins = match w.state {
                WALK_CHAIN | WALK_PRE => true,
                WALK_PRE_ALPHA => d.reads & READS_ALPHA == 0,
                _ => false,
            };
            w.state = WALK_CHAIN;
            return Ok(Some((k, !joins)));
        }
        if w.state == WALK_CHAIN {
            return Ok(Some((k, false)));
        }
        // 層の頭からの CSS の型紙の続き：印は弱い方へ
        let own = if d.per_pixel == 0 {
            WALK_CSS
        } else if d.keeps_alpha == 0 {
            WALK_PRE_ALPHA
        } else {
            WALK_PRE
        };
        let head = w.state == WALK_NONE;
        w.state = if head { own } else { w.state.max(own) };
        return Ok(Some((k, head)));
    }
    Ok(None)
}

/// 群 `g` の filter の層を積む（並びの後ろの層から。中身に先に掛かるものがいちばん上。M4 の単位 D2）。層ごとに、区間の
/// [`FilterUse`] を並びの順に続けて足し（頭の区間が区間の数を持つ）、[`OP_FILTER_BEGIN`] は頭の区間を指す（M4 の単位 E1d）。
/// 描く変形が軸に平行でない filter は、計画が局所の面で描く（M4 の単位 D2b。ADR-198 (4)(a)）。pattern・marker の中身の filter も
/// 同じ（描く変形はタイルと頂点ごとに計画が決める。D2b2）。
fn filter_begins(
    g: &Group,
    xform: &Transform,
    effects: &[Effect],
    ops: &mut MVec<'_, Op>,
    fo: &mut FilterOut<'_, '_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if g.filters[1] == 0 {
        return Ok(());
    }
    let start = fo.fuses.len();
    // 中身の見える矩形（並びのすぐ後ろの効果。M4 の単位 E2d）
    let after = g.filters[0].saturating_add(g.filters[1]);
    let seen = effects.get(after as usize).is_some_and(|e| e.kind == TEMPLATE_FILTER && e.own == EFFECT_VISIBLE);
    let vis = if seen { after } else { crate::xml::NONE };
    let mut w = ListWalk { k: 0, state: WALK_NONE };
    let mut head = start;
    let mut dirty = false;
    while let Some((k, is_head)) = walk_next(&mut w, g, effects, fo.filters, budget)? {
        let Some(e) = effects.get(g.filters[0].saturating_add(k) as usize) else { continue };
        let at = fo.fuses.len();
        if is_head {
            head = at;
        }
        // 色の関数だけの CSS の型紙（url の filter の型紙は 0）
        let pixel = fo.filters.get(e.template as usize).is_some_and(|d| d.per_pixel != 0);
        fo.fuses.push(FilterUse {
            transform: xform.then(&e.transform),
            bbox: e.bbox,
            vp: e.vp,
            def: e.template,
            segs: 0,
            vp_known: e.mode,
            pixel: u8::from(is_head && pixel),
            dirty: u8::from(dirty),
            pad: 0,
            vis,
        })?;
        if let Some(d) = fo.filters.get(e.template as usize) {
            // 層の頭になるのは、初めの区間と色の関数の CSS の型紙のあとだけ（中身の空間は sRGB。区間の内は計画が受け継ぐ）
            dirty |= filter_tainted(d, fo.prims, dirty, 0);
        }
        if let Some(h) = fo.fuses.as_mut_slice().get_mut(head) {
            h.segs = h.segs.saturating_add(1);
            if !pixel {
                h.pixel = 0;
            }
        }
    }
    // 層を積む：後ろの層から
    let mut i = fo.fuses.len();
    while i > start {
        budget.spend(cost::OP_STEP)?;
        i = i.saturating_sub(1);
        if fo.fuses.as_slice().get(i).is_some_and(|u| u.segs > 0) {
            let a = u32::try_from(i).map_err(|_| budget.too_large())?;
            ops.push(Op { kind: OP_FILTER_BEGIN, mode: 0, pad: [0; 2], a })?;
        }
    }
    Ok(())
}

/// 群 `gi` の filter の層を下ろす仕事を積む（仕事は積んだ逆の順に進むので、clip・mask の仕事のあとに積む。層は並びの頭
/// （中身にいちばん近い層）から下ろす：[`image_layer`]）。`xform` は群の要素の座標系から根への変形の外の分
/// （[`filter_begins`] と同じ）。
fn filter_ends(g: &Group, gi: u32, xform: &Transform, stack: &mut MVec<'_, Task>) -> Result<(), Error> {
    if g.filters[1] == 0 {
        return Ok(());
    }
    stack.push(Task {
        kind: TASK_IMAGE,
        gi,
        owner: 0,
        mode: WALK_NONE,
        pad1: 0,
        effect: NONE,
        k: NONE,
        end: 0,
        ..Task::seq(0, 0, 0, 0, 0, 0, 0, *xform)
    })
}

/// 群 `t.gi` の filter の層を、並びの頭から下ろしていく（M4 の単位 E1c・E1d。ADR-209 (1)・ADR-210 (2)）。今の区間（効果
/// `t.effect`）の、要素を指す feImage の層を 1 つ並べる：続きの仕事を積み、[`OP_IMAGE_BEGIN`]（`a` は木のプリミティブの番号）を
/// 出し、[`OP_IMAGE_END`] と参照先の型紙の節の並びを積む。中身の変形は使いの変形 · 参照先の写し
/// （[`crate::tree::filter::image_map`]：部分領域の原点へのずらし。参照先に % の長さがあれば、表示の領域 → 部分領域の写し。
/// Chrome と同じ）。型紙がない・領域が解けない・写しが作れない feImage は層を作らない（透明）。区間の鎖が終われば並びの歩きを
/// 進めて次の区間へ移り（url の filter の区間だけが feImage の層を持つ）、層の区切りと並びの終わりで [`OP_FILTER_END`]（`a` は
/// その層に並べた feImage の層の数）を出す。同じ型紙を 2 度使う連鎖でも、層は区間の順・プリミティブの順に並ぶ（計画は
/// 前から順に照らす：`filter::image_zone`）。
#[allow(clippy::too_many_arguments, reason = "平らにする途中の置き場をまとめて渡す")]
fn image_layer<'b>(
    mut t: Task,
    groups: &[Group],
    templates: &[Template],
    effects: &[Effect],
    fo: &FilterOut<'_, '_>,
    chains: Chains<'_>,
    ops: &mut MVec<'b, Op>,
    stack: &mut MVec<'_, Task>,
    gbase: usize,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Some(g) = groups.get(t.gi as usize) else { return Ok(()) };
    let p = loop {
        if let Some(p) = fo.prims.get(t.k as usize) {
            break p;
        }
        // 次の区間へ（歩きは区間ごとに 1 歩以上を払う。終わりは払わずに抜ける）
        let mut w = ListWalk { k: t.owner, state: t.mode };
        let next = walk_next(&mut w, g, effects, fo.filters, budget)?;
        t.owner = w.k;
        t.mode = w.state;
        let Some((k, head)) = next else {
            if t.pad1 != 0 {
                ops.push(Op { kind: OP_FILTER_END, mode: 0, pad: [0; 2], a: t.end })?;
            }
            return Ok(());
        };
        if head && t.pad1 != 0 {
            ops.push(Op { kind: OP_FILTER_END, mode: 0, pad: [0; 2], a: t.end })?;
            t.end = 0;
        }
        t.pad1 = 1;
        t.effect = g.filters[0].saturating_add(k);
        t.k = effects
            .get(t.effect as usize)
            .and_then(|e| fo.filters.get(e.template as usize))
            .filter(|d| d.kind == FILTER_ELEMENT)
            .map_or(NONE, |d| d.first_image);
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
    let content = t.xform.then(&e.transform).then(&map);
    // 型紙の節の持ち主は型紙の番号 ＋ 1
    let owner = p.image.saturating_add(1);
    let (k, gi) = chains.start(owner);
    stack.push(Task::seq(SEQ_MAIN, 0, owner, k, tp.end, gi, u32::try_from(gbase).unwrap_or(u32::MAX), content))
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

/// 節の並びを進める（効果を描くところで、今の位置を積み直して効果の仕事を積み、戻る）。見る位置は、持ち主の同じ節と、
/// 持ち主の同じ群の始まりだけ（[`Links`] の鎖。間に入ったほかの型紙の節と群は見ない：範囲をなめたときと同じ順に、終わった
/// 群を閉じ、その位置で始まる群を開き、節を描く。ADR-211）。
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
    let Ctx { templates: _, effects, each: _, muses, chains } = cx;
    loop {
        budget.spend(cost::OP_STEP)?;
        // 次に見る位置：持ち主の同じ次の節か、次の群の始まりの手前の方（どちらもなければ並びの終わり）。群の頭にほかの型紙が
        // 入っていれば、群の始まりは節のない位置
        let pos = groups.get(t.gi as usize).map_or(t.k, |g| g.first.min(t.k)).min(t.end);
        // 終わった群を閉じる：clip と mask を描いてから層を下ろす（据えた clip の群は外すだけ。ADR-131）
        if open.len() > t.gbase as usize
            && let Some(&gi) = open.last()
            && groups.get(gi as usize).is_none_or(|g| g.end <= pos)
        {
            open.pop();
            let g = groups.get(gi as usize).copied();
            stack.push(t)?;
            if t.seq == SEQ_CLIP {
                // 節が 2 つ以上ある、clip の子（文字）：全部の節の被覆に、子の clip-path を 1 度掛けてから重ねる
                stack.push(Task::op(OP_CLIP_CHILD_END, 0))?;
                if let Some(g) = g
                    && let Some(x) = effects.get(g.clip as usize)
                {
                    stack.push(Task::effect(g.clip, t.xform.then(&x.transform), x.bbox))?;
                }
                return Ok(());
            }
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
                filter_ends(&g, gi, &t.xform, stack)?;
            }
            return Ok(());
        }
        if pos >= t.end {
            return Ok(());
        }
        // この位置で始まる群を開く（clip の中身は層にしない：子の clip-path は、節を描いてから掛ける。文字は 1 つの群に節がいくつもある
        // ので、群の終わりまで被覆を開いておく）。鎖の群は始まりの昇順なので、ここで見る群の始まりはみな今の位置
        let mut child_clips = 0u32;
        let mut gi_start = t.gi;
        while let Some(g) = groups.get(t.gi as usize) {
            if g.first > pos {
                break;
            }
            budget.spend(cost::OP_STEP)?;
            let here = t.gi;
            t.gi = chains.group_after(here);
            if g.end > g.first && g.layered() {
                if t.seq == SEQ_CLIP {
                    if g.clip == NONE || t.mode == CLIP_SUM {
                        continue;
                    }
                    if t.k == pos && chains.node_after(t.k) >= g.end {
                        child_clips = child_clips.saturating_add(1);
                    } else {
                        open.push(here)?;
                        ops.push(Op { kind: OP_CLIP_CHILD_BEGIN, mode: 0, pad: [0; 2], a: 0 })?;
                        gi_start = t.gi;
                    }
                } else if clip_only(g, cx)
                    && let Some(x) = effects.get(g.clip as usize)
                {
                    // 層の要らない clip の群：被覆を据えてから中身を描く（Chrome は描くたびに掛ける。ADR-131）
                    open.push(here)?;
                    let e = g.clip;
                    stack.push(t)?;
                    stack.push(Task::effect_set(e, t.xform.then(&x.transform), x.bbox))?;
                    return Ok(());
                } else {
                    open.push(here)?;
                    ops.push(Op { kind: OP_PUSH, mode: 0, pad: [0; 2], a: here })?;
                    filter_begins(g, &t.xform, effects, ops, fo, budget)?;
                }
            }
        }
        // 群の始まりだけの位置（群の頭にほかの型紙が入っている）：節はない。範囲をなめていた歩きと同じ位置で群を開くために
        // 止まる（次の節の位置まで待たない）
        if t.k != pos {
            continue;
        }
        let k = pos;
        t.k = chains.node_after(k);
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
            let (transform, bounds) = (t.xform.then(&n.transform), n.bounds.transformed(&t.xform));
            // 掛けた変形か範囲が有限でなくなった節は描かない（箱の割合 × 大きい移動など。NaN・±∞ を木に入れない）
            let edges = [bounds.x0, bounds.y0, bounds.x1, bounds.y1];
            if !(transform.finite() && (bounds.is_empty() || edges.iter().all(|v| v.is_finite()))) {
                continue;
            }
            nodes.push(PathNode { transform, bounds, flags, ..n })?;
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
        // 和の型と、開いた子の被覆の中の節（自分の clip-path がないもの）は、そのまま重ねる
        if t.mode == CLIP_SUM || (child_clips == 0 && open.len() > t.gbase as usize) {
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
        // 今の位置と子の終わりを積み、その上に節で始まる群（この位置で見た鎖の群）の clip を積む（掛け合わせは順に依らない）
        let gi_end = t.gi;
        stack.push(t)?;
        stack.push(Task::op(OP_CLIP_CHILD_END, 0))?;
        let mut gi = gi_start;
        while gi != gi_end {
            budget.spend(cost::OP_STEP)?;
            let Some(g) = groups.get(gi as usize) else { break };
            if g.end > g.first
                && g.layered()
                && let Some(x) = effects.get(g.clip as usize)
            {
                stack.push(Task::effect(g.clip, t.xform.then(&x.transform), x.bbox))?;
            }
            gi = chains.group_after(gi);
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
    /// 持ち主ごとの節と群の鎖（ADR-211）
    chains: Chains<'a>,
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

/// clip・mask・filter がなければ不透明度を α に畳める群（木を作る段の `fold` の印）を、clip が和の型だけ（mask なし）か参照が
/// みな引けなかったときに畳む：群の持ち主の同じ 1 つの節の塗りか線の α に不透明度を掛け、群の不透明度を 1 にする（ADR-124）。
/// filter の群は、並びの filter がみな飛ばされ（[`alive`] なものがない。ADR-210 (3)）、不透明度が 1 のときだけ畳み、並びを
/// 外す：Chrome 158 は効く filter の残らない filter の群も層にするが、不透明度 1 の「層・描く命令 1 つ・層を下ろす」の並びは
/// 層なしと同じに描く（グラデーションのディザの位置が、層の左上からでなくキャンバスからになる）。不透明度が 1 未満なら、filter の
/// ない群と違って α に畳まず、層のまま描く（半透明のグラデーションの矩形で、どちらも Chrome と画素まで同じ）。
///
/// 絵の文脈（群の持ち主の型紙が pattern か feImage の参照先）では、Chrome 158 が「層・描く命令 1 つ・層を下ろす」の並びを
/// 1 つの描く命令の鎖で 2 度まで畳むのに合わせる（E1d の 1・2 回目のレビュー。ADR-210 (3)(c)）：
/// - いちばん内の層が、効く filter の残らない不透明度 1 未満の filter の群なら、α を 8 ビットで掛けて畳む（[`fold_second`]）。
///   その外の群は畳まない（木を作る段が印を付けない）
/// - 2 度目（中のただ 1 つの層を 1 度目が外したあと）の filter のない群は、木を作る段が [`FOLD_SECOND`](crate::tree::FOLD_SECOND)
///   の印を付ける：α を 8 ビットで掛けて畳む。不透明度 1 の飛ばすだけの filter の群は、1 度目でも 2 度目でも層を外すだけ
/// - 2 度目の畳みは clip-path つきの群にも掛かる（Chrome は切り取りの内側で層を畳む：切り取りは残る。和の型の clip だけ・
///   mask なしかはここで見る。3 回目のレビュー）
/// - 引けない url の mask を持つ filter の群は、Chrome が層を 2 つ作る：木を作る段は、絵の文脈のいちばん内のときだけ畳む
///   印を付ける。輪で切った参照を持つ filter の群は、Chrome が戻る参照だけを切って残りを掛け、畳めない層を残す：印を
///   付けない（4・5 回目のレビュー。層の左上の既知の差は ADR-210 (4)(j)）
/// - 8 ビットの畳みは、塗りを解いたあとのここで掛ける（グラデーション・pattern の塗りは、計画が塗りの不透明度を 8 ビットにして
///   から節の α の残りを実数で掛けるので、塗りの記録が要る）
///
/// marker・mask の中身・use の影の木・描く木では 1 度だけで、不透明度つきの飛ばすだけの filter の群は層のまま。
fn fold_groups(
    nodes: &mut MVec<'_, PathNode>,
    groups: &mut [Group],
    templates: &[Template],
    effects: &[Effect],
    (filters, paints): (&[FilterDef], &[crate::tree::PaintRec]),
    (each, own): (&[u32], &[u32]),
    budget: &Budget<'_>,
) -> Result<(), Error> {
    for (gi, g) in groups.iter_mut().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let mark = g.fold;
        if mark == 0 {
            continue;
        }
        g.fold = 0;
        if g.mask != NONE {
            continue;
        }
        // filter の群：不透明度が 1 未満か（pattern の中身と feImage の参照先の中身を除く）、効く filter が 1 つでもあれば
        // 畳まない（頭の 1 つは群の歩みの内。続きは 1 つに 1 歩）
        let picture = g
            .owner
            .checked_sub(1)
            .and_then(|k| templates.get(k as usize))
            .is_some_and(|t| t.kind == TEMPLATE_PATTERN || t.kind == TEMPLATE_IMAGE);
        if g.filters[1] > 0 && g.opacity < 1.0 && !picture {
            continue;
        }
        let mut live = false;
        for k in 0..g.filters[1] {
            if k > 0 {
                budget.spend(cost::OP_STEP)?;
            }
            if alive(g, effects, filters, k).is_some() {
                live = true;
                break;
            }
        }
        if live {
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
        // 群の持ち主の同じ節（ただ 1 つ）：群の始まり以後の最初のもの（`own`。[`Links::group_node`]。範囲に入ったほかの型紙の
        // 節をなめない。ADR-211）
        let mut found = false;
        budget.spend(cost::OP_STEP)?;
        let at = own.get(gi).copied().unwrap_or(NONE);
        if at >= g.first
            && at < g.end
            && let Some(n) = nodes.as_mut_slice().get_mut(at as usize)
            && n.owner == g.owner
        {
            // 絵の文脈の 2 度目の畳み（不透明度 1 未満の filter の群と、中の層を外した filter のない群）は α を 8 ビットで
            // 掛ける（ADR-210 (3)(c)）
            let second = mark == crate::tree::FOLD_SECOND || (g.filters[1] > 0 && g.opacity < 1.0);
            let k = usize::from(n.flags & crate::tree::HAS_FILL == 0);
            let rec = n.paints.get(k).and_then(|&p| paints.get(p as usize));
            let mul = |a: f64, rec| if second { fold_second(a, g.opacity, rec) } else { a * g.opacity };
            if k == 0 {
                n.fill[3] = mul(n.fill[3], rec);
            } else {
                n.stroke[3] = mul(n.stroke[3], rec);
            }
            // marker の中身の文脈の塗りの不透明度にも掛ける（計画が付けた要素の色に掛ける。C5 の 1 回目のレビュー）
            if let Some(c) = n.ctx_opacity.get_mut(k) {
                *c = mul(*c, None);
            }
            found = true;
        }
        if found {
            g.opacity = 1.0;
            g.isolate = 0;
            g.filters = [0; 2];
        }
    }
    Ok(())
}

/// 絵の文脈の 2 度目の畳み（[`crate::tree::fold_alpha8`]）を、節の塗りか線の α `a` に掛ける（`rec` は節の塗りの記録：
/// グラデーション・pattern・画像）。グラデーションと pattern の塗りは、計画が塗りの不透明度 `fo` を 8 ビット（`a8`）にして
/// 「節の α ÷ `fo`」を実数で掛ける（ADR-143）：その積が Chrome の描く命令の α なので、それに層の不透明度を 8 ビットで掛けた
/// 値 r に計画が戻るように、節の α を `fo`・r／`a8` にする（`fo` が 1 なら r／255：同じ値の不透明度の filter のない群の 1 度目の
/// 畳みと同じ節になる）。画像は塗りの不透明度を 8 ビットにしない。単色と文脈の塗りは節の α にそのまま掛ける。
pub(super) fn fold_second(a: f64, layer: f64, rec: Option<&crate::tree::PaintRec>) -> f64 {
    let fold = |draw: f64| f64::from(crate::tree::fold_alpha8(draw, layer));
    let Some(r) = rec else { return fold(a) / 255.0 };
    let fo = crate::math::clamp(r.opacity, 0.0, 1.0);
    if fo <= 0.0 {
        return a;
    }
    // 1 度目の畳みが掛けた群の不透明度（実数）
    let prior = crate::math::clamp(a / fo, 0.0, 1.0);
    if r.kind == crate::tree::GRAD_IMAGE {
        return fo * (fold(prior) / 255.0);
    }
    let a8 = f64::from(crate::tree::paint_alpha8(fo));
    if a8 <= 0.0 {
        return a;
    }
    fo * (fold(a8 / 255.0 * prior) / a8)
}

/// 効果 1 つを始める（始めの印を出し、終わりの印・clipPath 自身の clip-path・型紙の節の並びを積む）。`t.xform` は要素の
/// ユーザー座標系から根への変形、`t.bbox` は要素の外接矩形。
#[allow(clippy::too_many_arguments, reason = "平らにする途中の置き場をまとめて渡す")]
fn effect<'b>(
    t: Task,
    templates: &[Template],
    effects: &[Effect],
    each: &[u32],
    chains: Chains<'_>,
    ops: &mut MVec<'b, Op>,
    masks: &mut MVec<'b, MaskInfo>,
    stack: &mut MVec<'_, Task>,
    gbase: usize,
) -> Result<(), Error> {
    let Some(e) = effects.get(t.effect as usize) else { return Ok(()) };
    // CSS の基本の形：clip の節 1 つを和の型で描く（節の写しの変形は効果の変形。ADR-130）
    if e.kind == TEMPLATE_SHAPE {
        // clip の節 1 つだけの並び（群は持たない）
        let k = e.template;
        let set = t.mode == EFFECT_SET;
        ops.push(Op { kind: OP_CLIP_BEGIN, mode: CLIP_SUM, pad: [0; 2], a: if set { CLIP_BEGIN_SET } else { 0 } })?;
        stack.push(Task::op(if set { OP_CLIP_SET } else { OP_CLIP_END }, 0))?;
        stack.push(Task::seq(
            SEQ_CLIP,
            CLIP_SUM,
            OWNER_SHAPE,
            k,
            k.saturating_add(1),
            NONE,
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
    let gbase = u32::try_from(gbase).unwrap_or(u32::MAX);
    // 型紙の節の持ち主は型紙の番号 ＋ 1（並びは持ち主の同じ節と群の鎖の頭から。描かないときは終わりを始まりにする：鎖の頭は
    // 型紙の範囲の内なので、何も見ずに終わる）
    let owner = e.template.saturating_add(1);
    let (first, gi) = chains.start(owner);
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
        stack.push(Task::seq(SEQ_CLIP, mode, owner, first, end, gi, gbase, content))?;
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
    stack.push(Task::seq(SEQ_MAIN, 0, owner, first, end, gi, gbase, content))?;
    Ok(())
}
