//! Apple の形の `kern`（版 1.0）：`kerx` の前の、狭い形の位置の表。形 0（対の並び）・1（狭い状態機械）・2（行と列）・3（行と列の、値の番号の
//! 表）。OpenType の形（版 0）は `ot` が読む。

use super::kerx::pair;
use super::lookup::search_steps;
use super::state::{Act, Entry, Machine, run_machine};
use super::{CROSS_STREAM, Order, Placing, SET_MARK, VERTICAL, next_subtable};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, clipped, cut, i16_at, tail, u16_at, u32_at};
use crate::text::steps::Steps;

/// 可変の書体の値（組の数は見ない。HarfBuzz と同じ）。
const VARIATION: u32 = 0x2000_0000;

/// 遷移の旗の下の 14 ビット：値の並びの位置。
const VALUES: u16 = 0x3fff;

/// [`kinds`] が見る副表の数（版に入る定数。OpenType の形の側と同じ）。書体を開くたびに読むので、表の大きさに依らないように限る。
const MOST_SUBTABLES: u32 = 64;

/// 積み上げの深さ。超えたら、積まずに空にする。
const DEPTH: usize = 8;

/// Apple の形の `kern` か（頭の 32 ビットの版が 1.0）。
pub(crate) fn is_apple(kern: &[u8]) -> bool {
    u32_at(kern, 0) == Some(0x0001_0000)
}

/// Apple の形の `kern` にある副表の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Kinds {
    /// 並びと交わる向きのもの（あれば、結合の記号の位置を決める表とみる。`hb-shape` 15.2.0）
    pub(crate) crosses: bool,
    /// 状態機械（形 1。向きによらない）。この表を使う区切りでは、結合の記号の送りを残す（同じ）
    pub(crate) machine: bool,
}

/// Apple の形の `kern` の、前から [`MOST_SUBTABLES`] 個の副表の種類。
pub(crate) fn kinds(kern: &[u8], budget: &Budget<'_>) -> Result<Kinds, Error> {
    let mut found = Kinds::default();
    let mut rest = tail(kern, 8).unwrap_or(&[]);
    let count = u32_at(kern, 4).unwrap_or(0);
    for k in 1..=count.min(MOST_SUBTABLES) {
        budget.spend(cost::SHAPE_STEP)?;
        let Some(s) = next_subtable(&mut rest, 8, k == count) else { break };
        let coverage = u16_at(s, 4).unwrap_or(0);
        found.crosses |= u32::from(coverage) << 16 & CROSS_STREAM != 0;
        found.machine |= coverage & 0xff == 1;
    }
    Ok(found)
}

/// Apple の形の `kern` を当てる。歩数を使い切ったら偽（当てた分は残る）。
pub(crate) fn apply_kern(
    kern: &[u8],
    p: &mut Placing<'_, '_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    if !is_apple(kern) {
        return Ok(true);
    }
    let mut rest = tail(kern, 8).unwrap_or(&[]);
    let count = u32_at(kern, 4).unwrap_or(0);
    for k in 1..=count {
        if !steps.take(budget, 1)? {
            return Ok(false);
        }
        let Some(s) = next_subtable(&mut rest, 8, k == count) else { break };
        // coverage の旗は `kerx` と同じ並びで、上の 16 ビットにある。可変の書体の値は使わない（Skia にある。HarfBuzz と同じ）
        let coverage = u16_at(s, 4).unwrap_or(0);
        let flags = u32::from(coverage) << 16;
        if flags & (VERTICAL | VARIATION) == 0
            && !subtable(s, coverage & 0xff, flags & CROSS_STREAM != 0, p, steps, budget)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn subtable(
    s: &[u8],
    form: u16,
    cross: bool,
    p: &mut Placing<'_, '_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    if p.pairs_only && (cross || form == 1) {
        return Ok(true);
    }
    if cross {
        p.links.cross_stream(p.glyphs.len())?;
    }
    // カーニングを求めなくても、行から離れる状態機械（形 1）は効く（HarfBuzz・harfrust）
    if !p.kern && !(form == 1 && cross) {
        return Ok(true);
    }
    match form {
        0 => {
            let pairs = Records::new(s, 16, u16_at(s, 8).unwrap_or(0).into(), 6);
            p.pairs(cross, search_steps(pairs.len()), steps, budget, &|a, b| pair(pairs, a, b))
        }
        1 => {
            let body = tail(s, 8).unwrap_or(&[]);
            let Some(m) = Machine::narrow(body) else { return Ok(true) };
            // 「終わりから」の旗はない
            let order = Order { len: p.glyphs.len(), back: false };
            run_machine(&m, &mut Shifts { p, order, body, cross, stack: [0; DEPTH], len: 0 }, steps, budget)
        }
        2 => {
            // 左の値は、副表の頭から行までの位置。右の値は、行の中の列の位置。どちらかの表にない字形の対は、動かさない。値 1 も、表に
            // ないのと同じ。足した位置が、値の並びの始めから数えて奇数なら、1 つ前の値（どちらも HarfBuzz。システムの書体に例はない）
            let side = |at: usize| u16_at(s, at).and_then(|o| tail(s, o.into()));
            let (Some(rows), Some(columns), Some(start)) = (side(10), side(12), u16_at(s, 14)) else { return Ok(true) };
            p.pairs(cross, 0, steps, budget, &|a, b| {
                let side = |d, g| class(d, g).filter(|&v| v != 1);
                let start = usize::from(start);
                let at = side(rows, a)?.checked_add(side(columns, b)?)?.checked_sub(start)?;
                i16_at(s, start.checked_add(at & !1)?).map(i32::from)
            })
        }
        3 => {
            let Some(t) = Indexed::new(s) else { return Ok(true) };
            p.pairs(cross, 0, steps, budget, &|a, b| t.value(a, b))
        }
        _ => Ok(true),
    }
}

/// 形 2 の片側の表：初めの字形と、そこから順に並んだ値。
fn class(d: &[u8], g: GlyphId) -> Option<usize> {
    let k = g.0.checked_sub(u16_at(d, 0)?)?;
    if k >= u16_at(d, 2)? {
        return None;
    }
    u16_at(d, usize::from(k).checked_mul(2)?.checked_add(4)?).map(usize::from)
}

/// 形 3：字形ごとの左右のクラスと、クラスの対ごとの値の番号。
struct Indexed<'a> {
    values: Records<'a>,
    left: &'a [u8],
    right: &'a [u8],
    index: &'a [u8],
    columns: usize,
    rows: usize,
}

impl<'a> Indexed<'a> {
    fn new(s: &'a [u8]) -> Option<Indexed<'a>> {
        let glyphs = usize::from(u16_at(s, 8)?);
        let one = |k: usize| s.get(k).map(|&n| usize::from(n));
        let (values, rows, columns) = (one(10)?, one(11)?, one(12)?);
        let left = values.checked_mul(2)?.checked_add(14)?;
        let right = left.checked_add(glyphs)?;
        let index = right.checked_add(glyphs)?;
        Some(Indexed {
            values: Records::new(s, 14, values, 2),
            left: clipped(s, left, glyphs),
            right: clipped(s, right, glyphs),
            index: tail(s, index)?,
            columns,
            rows,
        })
    }

    fn value(&self, a: GlyphId, b: GlyphId) -> Option<i32> {
        // 表の外の字形（消した字形も）はクラス 0（HarfBuzz・CoreText。harfrust は動かさない）
        let class = |d: &[u8], g: GlyphId| usize::from(d.get(usize::from(g.0)).copied().unwrap_or(0));
        let (row, column) = (class(self.left, a), class(self.right, b));
        if row >= self.rows || column >= self.columns {
            return None;
        }
        let k = *self.index.get(row.checked_mul(self.columns)?.checked_add(column)?)?;
        i16_at(self.values.get(k.into())?, 0).map(i32::from)
    }
}

/// 状態機械のカーニング（形 1）。値の並びを、積んだ字形を下ろしながら 1 つずつ当てる。奇数の値が並びの終わり（値はその 1 を引いたもの）。
struct Shifts<'p, 'r, 'b, 'a> {
    p: &'p mut Placing<'r, 'b>,
    order: Order,
    /// 状態機械の頭から
    body: &'a [u8],
    cross: bool,
    stack: [usize; DEPTH],
    len: usize,
}

impl Act for Shifts<'_, '_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.p.id(self.order.place(at)?)
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        e.flags & VALUES != 0
    }

    fn act(
        &mut self,
        at: usize,
        e: &Entry<'_>,
        _: bool,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error> {
        if e.flags & SET_MARK != 0 {
            match self.stack.get_mut(self.len) {
                Some(slot) => {
                    *slot = at;
                    self.len = self.len.saturating_add(1);
                }
                None => self.len = 0,
            }
        }
        let mut from = usize::from(e.flags & VALUES);
        if from == 0 {
            return Ok(true);
        }
        // 積んだ数だけの値が副表に残っていなければ、何も当てずに積み上げを空にする（HarfBuzz。harfrust は、ある分だけ当てる）
        if cut(self.body, from, self.len.saturating_mul(2)).is_none() {
            self.len = 0;
            return Ok(true);
        }
        while let Some(top) = self.len.checked_sub(1) {
            let Some(v) = i16_at(self.body, from) else { break };
            if !steps.take(budget, 1)? {
                return Ok(false);
            }
            self.len = top;
            from = from.saturating_add(2);
            // 文の終わりで積んだ「終わり」の分の値は、並びの終わりかどうかも見ずに捨てる（HarfBuzz・harfrust）
            let Some(to) = self.stack.get(top).and_then(|&at| self.order.place(at)) else { continue };
            self.p.shift(to, v & !1, self.cross)?;
            if v & 1 != 0 {
                break;
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
