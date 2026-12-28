//! 書体の境をまたぐ合字：前後の区切りの、どちらの書体で描くか。
//!
//! Chrome 159 は、並びの前の書体で続きの全部を組んでから、足りない字（.notdef）のあるまとまりだけを後ろの書体で組み直す。合字がまとまりを
//! 1 つにしていれば、足りない字と同じ合字の字も、後ろの書体になる（`f` と `i` ＋ U+0323：書体が U+0323 を持たず、`fi` の合字を持てば、`f` も
//! 後ろの書体）。区切り（[`super::super::item`]）は組む前に決めるので、ここで 1 度組んでみて、境を動かす。後ろの書体がその字を持たなければ、合字に
//! せずに、前の書体で描く（移す字が長すぎるとき〔[`MOST_MOVED`]〕も同じ）。

use super::{Budget, Error, ItemRun, Shaper, TextDocs, TextInput, TextItem, TextItems, TextRange, runs_backward};
use crate::cost;
use crate::font::CoordsNo;
use crate::font::fallback::counts;
use crate::mem::MVec;
use crate::text::item::beside;
use crate::text::shaped::{RunGlyph, ShapedText, glyph_flags};
use crate::unicode::props;

/// どの字も残す範囲。
const ALL: TextRange = TextRange { from: 0, to: u32::MAX };

/// 1 度に移す字の数の上限。書体が 1 つずつ違う区切りが続くと、移した字ごと次の区切りへ移っていくので、上限がなければ手間が字の数 × 区切りの数に
/// なる。
const MOST_MOVED: u32 = 32;

impl<'a, 'b> Shaper<'a, 'b> {
    /// 区切りごとの、描く字の範囲を決める。境をまたぐ合字があれば、足りない字のある側の区切りを広げる。
    ///
    /// 縮んだ側の区切りは、もとのまま組んで、範囲の外の字形を捨てる（残る字の送りは、合字と並べて組んだもの。Chrome と同じ）。範囲は、字の順に
    /// 隙間も重なりもなく並ぶ。空の範囲（字を全部渡した区切り）もある。
    pub(super) fn settle_borders(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
        items: &mut TextItems<'b>,
        coords: &[CoordsNo],
    ) -> Result<MVec<'b, TextRange>, Error> {
        let budget = self.budget;
        let mut keeps: MVec<'b, TextRange> = MVec::with_capacity(budget, items.items.len())?;
        for item in items.items.as_slice() {
            budget.spend(cost::OP_STEP)?;
            keeps.push(item.chars)?;
        }
        for k in 0..items.items.len() {
            budget.spend(cost::OP_STEP)?;
            let Some(item) = items.items.get(k).copied().filter(|i| i.beside != 0 && !i.single) else { continue };
            let at = coords.get(k).copied().unwrap_or(CoordsNo(0));
            let mut tried = ShapedText { runs: MVec::new(budget), glyphs: MVec::new(budget) };
            let run = ItemRun { item: &item, coords: at, keep: ALL, rtl: runs_backward(input, &item) };
            self.shape_item(docs, input, items, run, &[], &mut tried)?;
            let glyphs = tried.glyphs.as_slice();
            // 手間：決まった 2 回
            for (side, near) in [(beside::AFTER, k.checked_add(1)), (beside::BEFORE, k.checked_sub(1))] {
                let Some(near) = near.filter(|_| item.beside & side != 0) else { continue };
                let after = side == beside::AFTER;
                let Some((border, missing)) = crossed(budget, glyphs, &item, after)? else { continue };
                let (Some(own), Some(other)) = (keeps.get(k).copied(), items.items.get(near).copied()) else {
                    continue;
                };
                let border = border.max(own.from).min(own.to);
                let moved = if after {
                    TextRange { from: border, to: own.to }
                } else {
                    TextRange { from: own.from, to: border }
                };
                let short = moved.to.saturating_sub(moved.from) <= MOST_MOVED;
                if !(missing && short && self.can_draw(input, items, &other, moved)?) {
                    // 合字が隣の字も描いてしまうので、隣とは一緒に組まない
                    if let Some(item) = items.items.get_mut(k) {
                        item.beside &= !side;
                    }
                    continue;
                }
                let wide = widened(self, items, &other, moved)?;
                if let Some(slot) = items.items.get_mut(near) {
                    *slot = wide;
                }
                if let Some(slot) = keeps.get_mut(near) {
                    if after { slot.from = border } else { slot.to = border }
                }
                if let Some(slot) = keeps.get_mut(k) {
                    if after { slot.to = border } else { slot.from = border }
                }
            }
        }
        join_touching(budget, items.items.as_mut_slice(), keeps.as_mut_slice(), coords)?;
        Ok(keeps)
    }

    /// `item` の書体が、`range` の字（大文字に写す区切りなら、写した字）を全部持つか。
    fn can_draw(
        &mut self,
        input: &TextInput<'_>,
        items: &TextItems<'b>,
        item: &TextItem,
        range: TextRange,
    ) -> Result<bool, Error> {
        let budget = self.budget;
        let Some(parts) = self.parts(item.face)? else { return Ok(false) };
        let mut plain = MVec::new(budget);
        for c in items.letters(input, item, range, &mut plain)? {
            budget.spend(cost::UNICODE_PROPS)?;
            if counts(c.c, props(c.c)) && parts.face.glyph(budget, c.c)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// 間の区切りが字を全部渡して、同じ書体の区切りが続いた所を、1 つの区切りにする：Chrome 159 は、足りない字の続きをまとめて後ろの書体で組むので、
/// 間のカーニングが効く（`fi` の合字を持ち U+0331 を持たない書体での `f̱fi̱`）。縮んだ区切りは、もとのまま組んで外を捨てるので、つなげない。
pub(super) fn join_touching(
    budget: &Budget<'_>,
    items: &mut [TextItem],
    keeps: &mut [TextRange],
    coords: &[CoordsNo],
) -> Result<(), Error> {
    // 空でない、前の区切り
    let mut last: Option<usize> = None;
    for k in 0..items.len() {
        budget.spend(cost::OP_STEP)?;
        let (Some(&item), Some(&keep)) = (items.get(k), keeps.get(k)) else { break };
        if item.opens {
            last = None;
        }
        if keep.from >= keep.to {
            continue;
        }
        let Some(before) = last.replace(k) else { continue };
        let (Some(slot), Some(kept)) = (items.get_mut(before), keeps.get_mut(before)) else { continue };
        // `opens` のない境では、値の組と文字の種類は同じ
        let alike = |i: &TextItem| (i.face, i.marks, i.caps, i.upper);
        let same = alike(slot) == alike(&item) && coords.get(before) == coords.get(k) && !item.single;
        if !(same && *kept == slot.chars && keep == item.chars && kept.to == keep.from) {
            continue;
        }
        slot.chars.to = item.chars.to;
        slot.clusters.to = item.clusters.to;
        slot.joins |= item.joins;
        slot.beside = slot.beside & beside::BEFORE | item.beside & beside::AFTER;
        *kept = slot.chars;
        if let Some(gone) = keeps.get_mut(k) {
            gone.from = gone.to;
        }
        last = Some(before);
    }
    Ok(())
}

/// `item` の境を 1 つのまとまりの字形がまたいでいれば、そのまとまりの反対の端と、足りない字があるか（またがなければ `None`）。`glyphs` は、隣の
/// まとまりと一緒に組んだもの（まとまりの番号の順は、小さい順でも大きい順でもよい）。
pub(super) fn crossed(
    budget: &Budget<'_>,
    glyphs: &[RunGlyph],
    item: &TextItem,
    after: bool,
) -> Result<Option<(u32, bool)>, Error> {
    // 境の後ろのまとまりの初めの字（そこから始まる字形があれば、またいでいない）
    let edge = if after { item.chars.to } else { item.chars.from };
    // またいだ字形のまとまり、その次のまとまり、足りない字があるか
    let (mut joined, mut next, mut missing) = (None, None, false);
    for g in glyphs {
        budget.spend(cost::OP_STEP)?;
        if g.cluster == edge {
            return Ok(None);
        }
        if g.cluster > edge {
            next = Some(next.map_or(g.cluster, |n: u32| n.min(g.cluster)));
            continue;
        }
        if joined.is_none_or(|j| j < g.cluster) {
            (joined, missing) = (Some(g.cluster), false);
        }
        missing |= joined == Some(g.cluster) && g.flags & glyph_flags::MISSING != 0;
    }
    let border = if after { joined } else { Some(next.unwrap_or(item.chars.to)) };
    Ok(border.map(|border| (border, missing)))
}

/// `moved` の字も入れた区切り。
fn widened(
    shaper: &Shaper<'_, '_>,
    items: &TextItems<'_>,
    item: &TextItem,
    moved: TextRange,
) -> Result<TextItem, Error> {
    let mut wide = *item;
    let all = items.clusters.as_slice();
    let end = |k: Option<u32>| k.and_then(|k| usize::try_from(k).ok()).and_then(|k| all.get(k)).map(|c| c.end);
    wide.chars = TextRange { from: item.chars.from.min(moved.from), to: item.chars.to.max(moved.to) };
    // まとまりの始まりは、前のまとまりの終わり
    while wide.clusters.from > 0 && end(wide.clusters.from.checked_sub(1)).is_some_and(|e| e > wide.chars.from) {
        shaper.budget.spend(cost::OP_STEP)?;
        wide.clusters.from = wide.clusters.from.saturating_sub(1);
    }
    while end(wide.clusters.to.checked_sub(1)).is_some_and(|e| e < wide.chars.to) {
        shaper.budget.spend(cost::OP_STEP)?;
        wide.clusters.to = wide.clusters.to.saturating_add(1);
    }
    Ok(wide)
}
