//! 文字の要素を木に入れる（FR-TX-08・architecture.md §4.4）：`text` 1 つを組み（[`TextMaker`]）、同じ要素の直の字の続きごとに
//! 「字形の並び」の節を 1 つ作る。`tspan` と文字の中の `a` の効果（不透明度・混ぜ方・clip-path・mask・filter）は、図形と同じ群にする。
//!
//! 箱（clip-path・mask・filter・グラデーション・pattern の割合の基準、線の箱、feImage の参照先の見える矩形、照明の中身の箱）は、どれも
//! `text` 全体の外接矩形から決める。`tspan` の塗りと効果でも同じ（Chrome と同じ）。

use super::{
    BLEND_SPAN, DeclKey, DeclSlot, FILT_EMPTY, Out, Painted, VALL_MARKER, attach_marks, budget_ref, cap_of, close_open,
    f32x, in_template, join_of, later_in, line_flags, lit, mark_empty, node_paints, open_group, paint, pend_paints,
    too_big, used_dash, visible_union,
};
use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::refs::{EDGE_USE, Edge};
use crate::doc::textflow::{FlowElem, TextFlow, text_flow};
use crate::doc::walk::{Goals, MODE_CLIP, MODE_MAIN, TextStart, WANT_IMAGE, WalkItem, walk_text};
use crate::error::{Error, Later};
use crate::font::set::FontSet;
use crate::geom::{Rect, Transform};
use crate::mem::MVec;
use crate::style::computed::{Base, Computed, FX_CLIP, FX_MASK, PAINT_NONE, VISIBLE};
use crate::style::text::LINE_KINDS;
use crate::tree::filter::image_targets;
use crate::tree::text::compose::{BlockPart, Composed, LineRun, TextMaker, TextOut, with_maker};
use crate::tree::{PathNode, SHAPE_GLYPHS, per_unit};
use crate::values::Color;
use crate::xml::{KIND_ELEMENT, NS_SVG};
use core::cell::Cell;

/// 節を作るのに要る、文書と置き場。
pub(super) struct TextPlace<'r, 'b> {
    pub(super) keys: &'r [DeclKey],
    pub(super) slots: &'r mut MVec<'b, DeclSlot>,
    pub(super) out: &'r mut Out<'b>,
}

/// 箱の辺がどれも有限で、空でないか。
fn usable(r: &Rect) -> bool {
    !r.is_empty() && [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite())
}

/// `item` が描く `text`（`start` に値がある）なら、組んで節にして真を返す。`text` の群は開いてある（開いた要素の積み上げのいちばん上）。
#[inline(never)]
pub(super) fn visit_text<'b>(
    d: &Document<'_>,
    item: &WalkItem,
    start: &Cell<Option<TextStart>>,
    maker: &mut TextMaker<'_, '_, 'b>,
    to: &mut TextPlace<'_, 'b>,
    budget: &'b Budget<'b>,
) -> Result<bool, Error> {
    let start = start.take();
    let Some(start) = &start else { return Ok(false) };
    // 組む段は深いので、字のたどりの結果はここに 1 つだけ置いて貸す
    let flow = text_flow(d, item, start, maker.ids(), budget);
    let flow = flow.as_ref().map_err(|e| *e)?;
    let made = maker.compose_text(d, item, start, flow)?;
    place_text(d, item, &made, maker, to, budget)?;
    Ok(true)
}

/// 組んだ `text` を節にする。
#[inline(never)]
fn place_text<'b>(
    d: &Document<'_>,
    item: &WalkItem,
    made: &Composed<'_, 'b>,
    maker: &mut TextMaker<'_, '_, 'b>,
    to: &mut TextPlace<'_, 'b>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if let Some((l, node)) = refused(item, made) {
        let t = if in_template(item.mode) { to.out.open.last().and_then(|o| o.owner.checked_sub(1)) } else { None };
        let pos = d.xml.node(node).map_or(0, |n| n.pos);
        return later_in(to.out.templates.as_mut_slice(), t, l, pos);
    }
    let Composed { flow, block, .. } = made;
    if flow.chars.is_empty() {
        // 描く字がない（畳まれて消える空白だけのものも）：filter も描かない。箱を作る要素が中にあれば、`text` の座標の原点の点を、外の要素の
        // 箱に足す（Chrome と同じ）
        mark_empty(to.out, item.node);
        if holds_a_box(flow, budget)? {
            add_boxes(to.out, &Rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 }, 0.0);
        }
        return Ok(());
    }
    if item.mode == MODE_MAIN && usable(&block.advance_box) {
        let seen = block.advance_box.transformed(&item.ctm);
        if usable(&seen) {
            to.out.bbox = to.out.bbox.union(&seen);
        }
    }
    super::refuse_unclipped(d, item, to.out)?;
    let reach = stroke_reach(&item.computed);
    let whole = if usable(&block.bounds) { block.bounds } else { Rect::EMPTY };
    add_boxes(to.out, &whole, reach);
    // 箱に面積のない `text`（大きさ 0 の字だけ・幅のない字だけなど）の filter は、箱の右端と下端が原点を越えるときだけ描く（Chrome と同じ。
    // 範囲が箱の割合なら、領域が解けないので描かない）。中の要素の filter は描かない
    let area = whole.has_area();
    if !area && !(whole.x1 > 0.0 && whole.y1 > 0.0) {
        mark_empty(to.out, item.node);
    }
    // 中の要素の効果と照明の箱は、面積のない箱を見ない
    let whole = if area { whole } else { Rect::EMPTY };
    // clipPath の中の見えない `text` は、中に見える要素があっても切り抜きに入らない（Chrome と同じ）
    if to.out.bbox_only || (item.mode == MODE_CLIP && item.computed.visibility != VISIBLE) {
        return Ok(());
    }
    let base = to.out.open.len();
    // 開いた要素の、字の範囲の終わり（積み上げの `base` から上と同じ並び）と、次に見る要素
    let mut ends = maker.lend_ends();
    let mut next = 1u32;
    for part in maker.parts_of(block) {
        budget.spend(cost::TEXT_PART)?;
        while ends.last().is_some_and(|&end| end <= part.from) {
            ends.pop();
            close_span(d, to.out, budget)?;
        }
        // 要素は行きがけの順：まだ見ていないもののうち、この字を中に持つものが、外から順に祖先になる
        while next <= part.elem {
            budget.spend(cost::OP_STEP)?;
            if let Some(e) = flow.elems.get(next as usize)
                && e.from <= part.from
                && part.from < e.to
                && e.boxless == 0
            {
                ends.push(e.to)?;
                open_span(d, &inner_item(item, flow, e), &whole, reach, to.out, budget)?;
            }
            next = next.saturating_add(1);
        }
        if area && part.sized != 0 && flow.elems.get(part.elem as usize).is_some_and(|e| e.visible != 0) {
            set_seen(to.out);
        }
        add_text_part(d, item, flow, part, (&whole, block.scale), to, budget)?;
    }
    while to.out.open.len() > base {
        budget.spend(cost::OP_STEP)?;
        close_span(d, to.out, budget)?;
    }
    maker.take_back(ends);
    Ok(())
}

/// 文字の見積もり（木を作る段の、重みの和に入っていない分）。
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TextCost {
    pub(super) work: u64,
    pub(super) peak: u64,
    pub(super) held: u64,
    /// 報告に足す警告の数
    pub(super) warns: u64,
}

/// 文字を実際に組んで、払った手間と確保を見積もりにする（作ったものは捨てる。`tree::image::estimate` と同じ考え）。組む道具・覚え・表は
/// 同じ関数なので、組む分は木を作る段とちょうど同じ。たどる分は重みの和にも入っているので、二重に数える（文字の近くの要素だけ）。
#[inline(never)]
pub(super) fn estimate(d: &Document<'_>, set: &FontSet, budget: &Budget<'_>) -> Result<TextCost, Error> {
    let budget = budget_ref(budget);
    let mut placed = 0u64;
    let (out, [work, bytes]) = compose_all(d, set, budget, &mut |item, made, parts| {
        if let Some((l, node)) = refused(item, made)
            && !in_template(item.mode)
        {
            return later_in(&mut [], None, l, d.xml.node(node).map_or(0, |n| n.pos));
        }
        let steps = (made.flow.elems.len() as u64).saturating_mul(cost::OP_STEP.saturating_mul(2));
        let placing = (parts.len() as u64).saturating_mul(cost::TEXT_PART);
        placed = placed.saturating_add(steps).saturating_add(placing);
        // 塗りと線は続きごとに解く（id の長さ・escape・参照の辺の数だけ手間が掛かる）ので、同じに解いて払う
        for part in parts {
            // 続きの分（`placing`）は budget に払っていない
            budget.unpaid(cost::TEXT_PART)?;
            if let Some(inner) = drawn_part(item, made.flow, part) {
                part_paints(d, &inner, budget)?;
            }
            for run in &part.lines {
                if let Some(inner) = drawn_line(item, made.flow, part, run, budget)? {
                    part_paints(d, &inner, budget)?;
                }
            }
        }
        Ok(())
    })?;
    Ok(TextCost {
        work: budget.work().saturating_sub(work).saturating_add(placed),
        peak: budget.peak().saturating_sub(bytes),
        held: out.held_bytes(),
        warns: out.added().iter().fold(0, |n, (_, at)| n.saturating_add(at.len() as u64)),
    })
}

/// 組んだ `text` 1 つを受け取る（たどった要素・組んだ結果・部分）。
type OnText<'f, 'b> = &'f mut dyn FnMut(&WalkItem, &Composed<'_, 'b>, &[BlockPart]) -> Result<(), Error>;

/// 木を作る段と同じ順に、文字のある部分木と `use` だけをたどって（大きな図に題字が 1 つあるだけで、図の全部をたどらない）、`text` を組んで
/// `f` に渡す。返すのは、木の表と報告の中身と、組み始める前の手間と確保。
#[inline(never)]
fn compose_all<'b>(
    d: &Document<'_>,
    set: &FontSet,
    budget: &'b Budget<'b>,
    f: OnText<'_, 'b>,
) -> Result<(TextOut<'b>, [u64; 2]), Error> {
    let holds = text_holders(d, budget)?;
    let wants = d.refs.wants.as_slice();
    let mut image = false;
    for (w, h) in wants.iter().zip(holds.as_slice()) {
        budget.spend(cost::OP_STEP)?;
        image |= w & WANT_IMAGE != 0 && *h != 0;
    }
    let targets = if image { image_targets(d, budget)? } else { MVec::new(budget) };
    let before = [budget.work(), budget.bytes()];
    let goals = Goals { wants, images: targets.as_slice(), only: holds.as_slice() };
    let start = Cell::new(None);
    let out = with_maker(d, set, budget, &mut |maker| {
        walk_text(d, &goals, budget, &start, &mut |item| {
            let start = start.take();
            let Some(start) = start.as_ref().filter(|_| item.ctm_known) else { return Ok(()) };
            let flow = text_flow(d, item, start, maker.ids(), budget);
            let flow = flow.as_ref().map_err(|e| *e)?;
            let made = maker.compose_text(d, item, start, flow)?;
            f(item, &made, maker.parts_of(&made.block))
        })?;
        maker.finish()
    })?;
    Ok((out, before))
}

impl Document<'_> {
    /// 描く木に入りうる `text` を木を作る段と同じ順に組み、要素（たどった形）・全体の外接矩形・送りの箱を `f` に渡す（照合の道具が、Chrome の
    /// getBBox と照らす。箱がなければ空の矩形）。
    pub(crate) fn each_text_box(
        &self,
        set: &FontSet,
        budget: &Budget<'_>,
        f: &mut dyn FnMut(&WalkItem, [Rect; 2]),
    ) -> Result<(), Error> {
        compose_all(self, set, budget_ref(budget), &mut |item, made, _| {
            if refused(item, made).is_none() {
                f(item, [made.block.bounds, made.block.advance_box]);
            }
            Ok(())
        })?;
        Ok(())
    }
}

/// 組んでわかった、まだ描かない機能と、使う要素。
fn refused(item: &WalkItem, made: &Composed<'_, '_>) -> Option<(Later, u32)> {
    // 解けない長さ（表示の領域の決まらない単位）は、変形の解けない要素と同じに断る
    made.later.or(made.flow.unsure.then_some((Later::TransformBox, item.node)))
}

/// 自分か子孫に、`use` の参照先まで含めて `text` のある節の印（取り除いた輪の辺も通るので、広めの印）。
fn text_holders<'b>(d: &Document<'_>, budget: &'b Budget<'b>) -> Result<MVec<'b, u8>, Error> {
    let nodes = d.xml.nodes.as_slice();
    let mut holds: MVec<'b, u8> = MVec::with_capacity(budget, nodes.len())?;
    let mut stack: MVec<'b, u32> = MVec::new(budget);
    for (i, n) in (0u32..).zip(nodes) {
        budget.spend(cost::OP_STEP)?;
        let text = n.kind == KIND_ELEMENT && n.ns == NS_SVG && n.local.of(d.input) == b"text";
        holds.push(u8::from(text))?;
        if text {
            stack.push(i)?;
        }
    }
    // 参照先の節ごとに、中身を写して使う `use` の並び（数えてから並べる）
    let copies = |e: &Edge| e.kind == EDGE_USE;
    let mut ends: MVec<'b, u32> = MVec::with_capacity(budget, nodes.len())?;
    ends.resize_to(nodes.len(), 0)?;
    for e in d.refs.edges.as_slice().iter().filter(|e| copies(e)) {
        budget.spend(cost::OP_STEP)?;
        if let Some(x) = ends.get_mut(e.target as usize) {
            *x = x.saturating_add(1);
        }
    }
    let mut total = 0u32;
    for x in ends.as_mut_slice() {
        budget.spend(cost::OP_STEP)?;
        total = total.saturating_add(*x);
        *x = total;
    }
    let mut from: MVec<'b, u32> = MVec::with_capacity(budget, total as usize)?;
    from.resize_to(total as usize, 0)?;
    for i in 0..nodes.len() {
        budget.spend(cost::OP_STEP)?;
        let no = u32::try_from(i).map_err(|_| budget.too_large())?;
        for e in d.refs.of(no).iter().filter(|e| copies(e)) {
            budget.spend(cost::OP_STEP)?;
            // 後ろから詰めるので、終わったあとの `ends` は並びの頭になる
            if let Some(x) = ends.get_mut(e.target as usize) {
                *x = x.saturating_sub(1);
                if let Some(slot) = from.get_mut(*x as usize) {
                    *slot = no;
                }
            }
        }
    }
    let mut mark = |i: u32, stack: &mut MVec<'b, u32>| -> Result<(), Error> {
        match holds.get_mut(i as usize) {
            Some(h) if *h == 0 => {
                *h = 1;
                stack.push(i)
            }
            _ => Ok(()),
        }
    };
    while let Some(i) = stack.pop() {
        budget.spend(cost::OP_STEP)?;
        if let Some(n) = nodes.get(i as usize) {
            mark(n.parent, &mut stack)?;
        }
        let at = ends.get(i as usize).copied().unwrap_or(0) as usize;
        let end = ends.get((i as usize).saturating_add(1)).copied().unwrap_or(total) as usize;
        for &user in from.as_slice().get(at..end).unwrap_or(&[]) {
            budget.spend(cost::OP_STEP)?;
            mark(user, &mut stack)?;
        }
    }
    Ok(holds)
}

/// 文字の中の要素を、たどりの要素の形にしたもの：座標系は `text` と同じ（変形は効かない）。
fn inner_item(text: &WalkItem, flow: &TextFlow<'_>, e: &FlowElem) -> WalkItem {
    let up = flow.elems.get(e.parent as usize).map_or(text.node, |p| p.node);
    let mut computed: Computed = flow.styles.get(e.style as usize).copied().unwrap_or(text.computed);
    computed.transform = Transform::IDENTITY;
    WalkItem { node: e.node, parent: up, computed, parent_ctm: text.ctm, parent_known: text.ctm_known, ..*text }
}

/// 文字の中の要素の群を開き、箱に `text` 全体の外接矩形を入れておく（`reach` は [`stroke_reach`]）。
fn open_span(
    d: &Document<'_>,
    item: &WalkItem,
    whole: &Rect,
    reach: f64,
    out: &mut Out<'_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let c = &item.computed;
    let pos = d.xml.node(item.node).map_or(0, |n| n.pos);
    let t = if in_template(item.mode) { out.open.last().and_then(|o| o.owner.checked_sub(1)) } else { None };
    open_group(d, item, out, budget)?;
    // まだ描かない形の clip-path・mask（図形と同じ決め。[`super::visit`]）
    let shaped = out.open.last().is_some_and(|o| o.shaped != 0);
    let unseen = item.mode == MODE_CLIP && c.visibility != VISIBLE;
    if c.fx & FX_CLIP != 0 && !shaped && !unseen {
        later_in(out.templates.as_mut_slice(), t, Later::Clip, pos)?;
    } else if c.fx & FX_MASK != 0 {
        later_in(out.templates.as_mut_slice(), t, Later::Mask, pos)?;
    }
    super::refuse_unclipped(d, item, out)?;
    add_boxes(out, whole, reach);
    // 見える字が来るまでは、中身のない要素とみる（[`set_seen`]）
    mark_empty(out, item.node);
    Ok(())
}

/// いちばん上の開いた要素に、見える字（幅のない字も。大きさ 0 の字は除く）があった：filter を、中身の節がなくても描く。
fn set_seen(out: &mut Out<'_>) {
    if let Some(o) = out.open.as_mut_slice().last_mut() {
        o.filt &= !FILT_EMPTY;
    }
}

/// 文字の中の要素の群を閉じ、見える字があったことを外の要素へ伝える。混ぜ方は、文字の中の要素のものとして伝える（[`BLEND_SPAN`]：
/// 引けない mask・filter の群のほかは、外の群を隔てる印にならない。Chrome と同じ）。
fn close_span(d: &Document<'_>, out: &mut Out<'_>, budget: &Budget<'_>) -> Result<(), Error> {
    let seen = out.open.last().is_some_and(|o| o.filt & FILT_EMPTY == 0);
    let outer = out.open.len().checked_sub(2);
    let had = outer.and_then(|k| out.open.get_mut(k)).map_or(0, |o| core::mem::take(&mut o.style_blend));
    close_open(d, out, budget)?;
    if let Some(o) = outer.and_then(|k| out.open.get_mut(k)) {
        o.style_blend = had | if o.style_blend != 0 { BLEND_SPAN } else { 0 };
    }
    if seen {
        set_seen(out);
    }
    Ok(())
}

/// 線の太さと破線の長さを割る数。画面の単位の線（non-scaling-stroke）は、図形と違い、画面への倍率 1 つで割った太さの線を、変形で写す：
/// 縦と横の倍率が違えば太さも向きで違う（Chrome と同じ。`textLength` の伸びと `rotate` も掛かる）。`geometricPrecision` の字（`exact`）は、
/// 画面の大きさで組まないので割らない：画面の単位の線も、ふつうの線と同じになる（これも Chrome と同じ）。
fn line_unit(c: &Computed, exact: bool, scale: f64) -> f64 {
    if c.line.non_scaling != 0 && !exact { scale } else { 1.0 }
}

/// 線の箱を外接矩形から広げる量：`text` の要素の線の太さの全部（図形は半分）。中の `tspan`・`a` の線は見ず、`text` の分をそのまま使う。
/// 画面の単位の線も、倍率で割らない（どれも Chrome と同じ）。
fn stroke_reach(c: &Computed) -> f64 {
    if c.stroke.kind != PAINT_NONE && c.stroke_width > 0.0 { c.stroke_width } else { 0.0 }
}

/// 字のない `text` の中に、箱を作る要素（`tspan`・`a`・`textPath`。`display` が `none`・`contents` のものは除く）があるか。
fn holds_a_box(flow: &TextFlow<'_>, budget: &Budget<'_>) -> Result<bool, Error> {
    for e in flow.elems.as_slice().iter().skip(1) {
        budget.spend(cost::OP_STEP)?;
        if e.boxless == 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// いちばん上の開いた要素の箱に、`text` 全体の外接矩形を足す（要る箱だけ）。線の箱と見える箱には、面積のある矩形だけを、`reach` だけ四方へ
/// 広げて足す（線があっても。Chrome と同じ）。
fn add_boxes(out: &mut Out<'_>, whole: &Rect, reach: f64) {
    let (boxes, visible) = (out.bbox_need > 0, out.vbox_need > 0);
    if !(boxes || visible) || whole.is_empty() {
        return;
    }
    let Some(o) = out.open.as_mut_slice().last_mut() else { return };
    let grown = Rect { x0: whole.x0 - reach, y0: whole.y0 - reach, x1: whole.x1 + reach, y1: whole.y1 + reach };
    if boxes {
        o.bbox = o.bbox.union(whole);
        o.vall |= super::VALL_BOXED;
        if whole.has_area() && usable(&grown) {
            o.sbox = o.sbox.union(&grown);
        }
    }
    if visible && whole.has_area() {
        if usable(&grown) {
            o.vbox = visible_union(o.vbox, grown);
        } else {
            o.vall |= VALL_MARKER;
        }
    }
}

/// 描く字形のある、見える続きの要素（たどりの要素の形）。
fn drawn_part(text: &WalkItem, flow: &TextFlow<'_>, part: &BlockPart) -> Option<WalkItem> {
    let e = flow.elems.get(part.elem as usize)?;
    (e.visible != 0 && part.glyphs[1] != 0).then(|| inner_item(text, flow, e))
}

/// 飾りの線 `run` を塗る要素（たどりの要素の形）：線をいちばん近くで書いた、箱のある祖先（自分も。なければ `text`）。描く線がなければ None。
fn drawn_line(
    text: &WalkItem,
    flow: &TextFlow<'_>,
    part: &BlockPart,
    run: &LineRun,
    budget: &Budget<'_>,
) -> Result<Option<WalkItem>, Error> {
    let mut at = flow.elems.get(part.elem as usize).filter(|e| e.visible != 0 && run.glyphs[1] != 0);
    while let Some(e) = at {
        budget.spend(cost::OP_STEP)?;
        let own = flow.values.get(e.values as usize).is_some_and(|v| v.own_lines & LINE_KINDS != 0);
        match flow.elems.get(e.parent as usize) {
            Some(up) if !(own && e.boxless == 0) => at = Some(up),
            _ => return Ok(Some(inner_item(text, flow, e))),
        }
    }
    Ok(None)
}

/// 続き 1 つの塗りと線。clipPath の中身は形だけ（塗り・線・不透明度を見ない）。
fn part_paints(d: &Document<'_>, item: &WalkItem, budget: &Budget<'_>) -> Result<(Painted, Painted), Error> {
    if item.mode == MODE_CLIP {
        return Ok((Painted::Color(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), Painted::None));
    }
    let c = &item.computed;
    let stroke = if c.stroke_width > 0.0 { paint(d, item, c.stroke, false, budget)? } else { Painted::None };
    Ok((paint(d, item, c.fill, true, budget)?, stroke))
}

/// 同じ要素の直の字の続き 1 つを節にする（描く字形がないか、見えないか、塗りも線もなければ作らない）。
#[inline(never)]
fn add_text_part(
    d: &Document<'_>,
    text: &WalkItem,
    flow: &TextFlow<'_>,
    part: &BlockPart,
    (whole, scale): (&Rect, f64),
    to: &mut TextPlace<'_, '_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let out = &mut *to.out;
    if out.lit.need > 0 {
        let style = flow.elems.get(part.elem as usize).and_then(|e| flow.styles.get(e.style as usize));
        let line = stroke_reach(style.unwrap_or(&text.computed));
        lit::lit_text(out, (whole, stroke_reach(&text.computed)), (&part.bounds, line))?;
    }
    let [before, after] = &part.lines;
    let line_box = part.line_bounds.transformed(&text.ctm);
    if let Some(item) = &drawn_line(text, flow, part, before, budget)? {
        add_run(d, item, (before.glyphs, before.pieces, true), line_box, (whole, scale), to, budget)?;
    }
    if let Some(item) = &drawn_part(text, flow, part) {
        let bounds = part.bounds.transformed(&text.ctm);
        add_run(d, item, (part.glyphs, part.pieces, part.exact != 0), bounds, (whole, scale), to, budget)?;
    }
    if let Some(item) = &drawn_line(text, flow, part, after, budget)? {
        add_run(d, item, (after.glyphs, after.pieces, true), line_box, (whole, scale), to, budget)?;
    }
    Ok(())
}

/// 字形の項目の並び 1 つ（字か、飾りの線の部品）を節にする。
#[inline(never)]
fn add_run(
    d: &Document<'_>,
    item: &WalkItem,
    (glyphs, pieces, exact): ([u32; 2], [u32; 2], bool),
    bounds: Rect,
    (whole, scale): (&Rect, f64),
    to: &mut TextPlace<'_, '_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if !usable(&bounds) {
        return Ok(());
    }
    let out = &mut *to.out;
    let c = &item.computed;
    let (fill, stroke) = part_paints(d, item, budget)?;
    let p = node_paints(d, item, fill, stroke)?;
    let paints = p.fill.is_some() || p.stroke.is_some();
    if out.lit.need > 0 {
        lit::drawn(&mut out.lit, out.open.as_mut_slice(), &item.ctm, paints, budget)?;
    }
    if !paints {
        return Ok(());
    }
    let (dashes, dash_offset) = if p.stroke.is_some() {
        let base = Base {
            default_font: d.font_size,
            root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
            root_line: out.root.as_ref().map_or(c.line_height, |r| r.line_height),
            viewport: item.viewport,
            doc: d.media_size,
            outermost: false,
            content_sized: false,
        };
        used_dash(d, item, to.keys, to.slots, out, &base, None, budget)?
    } else {
        ([0, 0], 0.0)
    };
    if p.grads.iter().any(Option::is_some) {
        let b = if whole.is_empty() { Rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 } } else { *whole };
        let (x0, y0) = (f32x(b.x0), f32x(b.y0));
        pend_paints(out, &p.grads, b, [x0, y0, f32x(b.x1) - x0, f32x(b.y1) - y0])?;
    }
    let unit = line_unit(c, exact, scale);
    let (w, h) = item.viewport.unwrap_or((0.0, 0.0));
    out.nodes.push(PathNode {
        transform: item.ctm,
        bounds,
        fill: p.fill.unwrap_or([0.0; 4]),
        stroke: p.stroke.unwrap_or([0.0; 4]),
        stroke_width: per_unit(c.stroke_width, unit),
        miter_limit: c.line.miter_limit,
        dash_offset: per_unit(dash_offset, unit),
        path_length: if dashes[1] > 0 { unit } else { 0.0 },
        font_size: c.font_size,
        line_height: c.line_height,
        viewport: [w, h],
        verbs: glyphs,
        coords: pieces,
        dashes,
        // 字形はいつも非ゼロの規則で塗り、`shape-rendering` は効かない（Chrome と同じ）。画面の単位の線は、割った太さのふつうの線にしてある
        flags: line_flags(item, p.fill.is_some(), p.stroke.is_some())
            & !(crate::tree::EVEN_ODD | crate::tree::NON_SCALING | crate::tree::CRISP),
        cap: cap_of(c.line.cap),
        join: join_of(c.line.join),
        shape: SHAPE_GLYPHS,
        owner: out.open.last().map_or(0, |o| o.owner),
        paints: p.marks,
        marks: crate::tree::NO_MARKS,
        pad: (if c.line.dash_vertical != 0 { crate::tree::DASH_VERTICAL } else { 0 })
            | (if exact { crate::tree::TEXT_EXACT } else { 0 }),
        ctx_opacity: p.ctx_opacity,
    })?;
    attach_marks(out, p.ctx_bits, [crate::xml::NONE; 3], None, c)?;
    let at = u32::try_from(out.nodes.len().saturating_sub(1)).map_err(|_| too_big())?;
    if let Some(o) = out.open.last_mut() {
        o.nodes = o.nodes.saturating_add(1);
        o.last = at;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
