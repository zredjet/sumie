//! `kerx`：位置の表（広い形）。対のカーニング（形 0・2・6）・状態機械のカーニング（形 1）・ほかの字形への結び（形 4）。
//!
//! harfrust 0.12.0 と HarfBuzz（Chrome）・CoreText が食い違う所は、後ろの 2 つに合わせる（architecture.md §7.2 の K）：「終わりから」の旗・
//! 形 1 の値の並びの終わり方と積み上げ、形 2 の値の位置（バイト）。

use super::ankr::Anchors;
use super::lookup::{Lookup, first_hit, search_steps};
use super::state::{Act, Entry, Machine, index, run_machine};
use super::{CROSS_STREAM, NONE, Order, Placing, SET_MARK, VERTICAL, next_subtable};
use crate::budget::Budget;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, i16_at, i32_at, tail, u16_at, u32_at};
use crate::text::steps::Steps;

/// 終わりの字形から当てる。対の形（0・2・6）では、この旗のある副表を HarfBuzz（Chrome）は使わない（例は Arial Hebrew の、ヘブライ
/// 文字の記号どうしの対だけ）。
const BACKWARDS: u32 = 0x1000_0000;

/// 形 1 の、覚えておく積んだ字形の数。
const DEPTH: usize = 8;

/// `kerx` を当てる。歩数を使い切ったら偽（当てた分は残る）。
pub(crate) fn apply_kerx(
    kerx: &[u8],
    ankr: Option<&[u8]>,
    p: &mut Placing<'_, '_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    if u16_at(kerx, 0).is_none_or(|v| v < 2) {
        return Ok(true);
    }
    let anchors = ankr.and_then(|d| Anchors::new(d, p.count));
    let mut rest = tail(kerx, 8).unwrap_or(&[]);
    let count = u32_at(kerx, 4).unwrap_or(0);
    for k in 1..=count {
        if !steps.take(budget, 1)? {
            return Ok(false);
        }
        let Some(s) = next_subtable(&mut rest, 12, k == count) else { break };
        let (coverage, tuples) = (u32_at(s, 4).unwrap_or(0), u32_at(s, 8).unwrap_or(0));
        // 縦だけの副表（例：ヒラギノ角ゴシック W8）は、横書きの左から右では使わない（HarfBuzz と同じ）。可変の書体の値（組の数が 0 で
        // ない。旗は見ない）も使わない：HarfBuzz は初めの組の値を当てるが、システムの書体に例がない
        if coverage & VERTICAL == 0 && tuples == 0 && !subtable(s, coverage, anchors, p, steps, budget)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 副表 1 つを当てる。形 0・2・6 の位置は副表の頭から、形 1・4 は状態機械の頭（12 バイトの頭のあと）から数える。
fn subtable(
    s: &[u8],
    coverage: u32,
    anchors: Option<Anchors<'_>>,
    p: &mut Placing<'_, '_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    let form = coverage & 0xff;
    let cross = coverage & CROSS_STREAM != 0;
    let order = Order { len: p.glyphs.len(), back: coverage & BACKWARDS != 0 };
    let body = tail(s, 12).unwrap_or(&[]);
    if p.pairs_only && (cross || !matches!(form, 0 | 2 | 6)) {
        return Ok(true);
    }
    if cross {
        p.links.cross_stream(order.len)?;
    }
    // カーニングを求めなくても、結び（形 4）と、行から離れる状態機械（形 1）は効く（HarfBuzz・harfrust）
    let kept = form == 4 || form == 1 && cross;
    if (!p.kern && !kept) || (matches!(form, 0 | 2 | 6) && order.back) {
        return Ok(true);
    }
    match form {
        0 => {
            let count = u32_at(s, 12).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
            let pairs = Records::new(s, 28, count, 6);
            p.pairs(cross, search_steps(pairs.len()), steps, budget, &|a, b| pair(pairs, a, b))
        }
        1 => {
            let (Some(m), Some(values)) = (Machine::wide(body, 2, p.count), part(body, 16)) else { return Ok(true) };
            run_machine(
                &m,
                &mut Shifts { p, order, values, cross, last: [0; DEPTH], top: 0, pushed: false },
                steps,
                budget,
            )
        }
        2 => {
            let side = |at: usize| part(s, at).and_then(|d| Lookup::new(d, 2, p.count));
            let (Some(rows), Some(columns), Some(values)) = (side(16), side(20), part(s, 24)) else { return Ok(true) };
            // どちらかの表にない字形の対は、動かさない（HarfBuzz・harfrust）
            let search = rows.search().saturating_add(columns.search());
            p.pairs(cross, search, steps, budget, &|a, b| {
                // 足した位置が奇数なら、1 つ前の値（HarfBuzz）
                let at = usize::from(rows.u16(a)?).checked_add(columns.u16(b)?.into())?;
                i16_at(values, at & !1).map(i32::from)
            })
        }
        4 => {
            let flags = u32_at(body, 16).unwrap_or(0);
            let actions = usize::try_from(flags & 0x00ff_ffff).ok().and_then(|o| tail(body, o));
            let (Some(m), Some(actions)) = (Machine::wide(body, 2, p.count), actions) else { return Ok(true) };
            run_machine(&m, &mut Attach { p, order, kind: flags >> 30, actions, anchors, mark: None }, steps, budget)
        }
        6 => {
            let long = u32_at(s, 12).unwrap_or(0) & 1 != 0;
            let size = if long { 4 } else { 2 };
            let side = |at: usize| part(s, at).and_then(|d| Lookup::new(d, size, p.count));
            let (Some(rows), Some(columns), Some(values)) = (side(20), side(24), part(s, 28)) else { return Ok(true) };
            let place = |l: &Lookup<'_>, g| usize::try_from(l.u32(g)?).ok();
            let search = rows.search().saturating_add(columns.search());
            p.pairs(cross, search, steps, budget, &|a, b| {
                let at = place(&rows, a)?.checked_add(place(&columns, b)?)?.checked_mul(size)?;
                if long { i32_at(values, at) } else { i16_at(values, at).map(i32::from) }
            })
        }
        _ => Ok(true),
    }
}

/// `at` に書いてある 32 ビットの位置から後ろ。
fn part(d: &[u8], at: usize) -> Option<&[u8]> {
    usize::try_from(u32_at(d, at)?).ok().and_then(|o| tail(d, o))
}

/// 状態機械のカーニング（形 1）。値の並びを、最後に積んだ字形からさかのぼって 1 つずつ当てる。当てても積み上げは減らない（仕様は
/// 「下ろす」と書くが、CoreText と HarfBuzz は、いつも最後に積んだ 8 つを見て、値がもっと続けば 8 つをくり返し回る。戻す旗（0x2000）も
/// 見ない）。
struct Shifts<'p, 'r, 'b, 'a> {
    p: &'p mut Placing<'r, 'b>,
    order: Order,
    values: &'a [u8],
    cross: bool,
    /// 最後に積んだ 8 つの字形（はじめは全部 1 つ目の字形）と、次に積む所
    last: [usize; DEPTH],
    top: usize,
    pushed: bool,
}

impl Act for Shifts<'_, '_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.p.id(self.order.place(at)?)
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        index(e, 0).is_some()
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
            self.pushed = true;
            if let Some(slot) = self.last.get_mut(self.top) {
                *slot = at;
            }
            self.top = self.top.saturating_add(1).checked_rem(DEPTH).unwrap_or(0);
        }
        // 1 つも積んでいなければ、何も動かさない（HarfBuzz・CoreText）
        let Some(first) = index(e, 0).filter(|_| self.pushed) else { return Ok(true) };
        let mut values = tail(self.values, first.saturating_mul(2)).unwrap_or(&[]);
        let mut slot = self.top;
        // −1（0xFFFF）か、表の終わりまで
        while let Some(v) = i16_at(values, 0).filter(|&v| v != -1) {
            if !steps.take(budget, 1)? {
                return Ok(false);
            }
            values = tail(values, 2).unwrap_or(&[]);
            slot = slot.checked_sub(1).unwrap_or(DEPTH - 1);
            let to = self.last.get(slot).and_then(|&at| self.order.place(at));
            if let Some(to) = to {
                self.p.shift(to, v, self.cross)?;
            }
        }
        Ok(true)
    }
}

/// ほかの字形への結び（形 4）：今の字形の点を、印の字形の点に重ねる。
struct Attach<'p, 'r, 'b, 'a> {
    p: &'p mut Placing<'r, 'b>,
    order: Order,
    /// 点の書き方：1 は `ankr` の点の番号、2 は座標（0 の輪郭の点の番号は、システムの書体に例がないので動かさない）
    kind: u32,
    actions: &'a [u8],
    anchors: Option<Anchors<'a>>,
    mark: Option<usize>,
}

impl Attach<'_, '_, '_, '_> {
    /// `k` 番目の動きの、印の字形の点と今の字形の点。
    fn points(&self, k: usize, mark: GlyphId, now: GlyphId) -> Option<[[i16; 2]; 2]> {
        match self.kind {
            1 => {
                let at = k.checked_mul(4)?;
                let no = |at: usize| u16_at(self.actions, at).map(usize::from);
                let (a, b) = (no(at)?, no(at.checked_add(2)?)?);
                let point = |g, k| self.anchors.and_then(|t| t.point(g, k)).unwrap_or([0, 0]);
                Some([point(mark, a), point(now, b)])
            }
            2 => {
                let row = tail(self.actions, k.checked_mul(8)?)?;
                Some([[i16_at(row, 0)?, i16_at(row, 2)?], [i16_at(row, 4)?, i16_at(row, 6)?]])
            }
            _ => None,
        }
    }
}

impl Act for Attach<'_, '_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.p.id(self.order.place(at)?)
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        index(e, 0).is_some()
    }

    fn act(
        &mut self,
        at: usize,
        e: &Entry<'_>,
        _: bool,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error> {
        let here = self.order.place(at);
        let action = index(e, 0).filter(|_| self.mark.is_some());
        // 2 つの字形の点を引く。1 歩と、番号で書いてあれば `ankr` の表を探す分
        let search = self.anchors.filter(|_| self.kind == 1).map_or(0, |t| t.point_search()).saturating_mul(2);
        if action.is_some() && !steps.take(budget, search.saturating_add(1))? {
            return Ok(false);
        }
        if let (Some(mark), Some(k), Some(here)) = (self.mark, action, here)
            && let (Some(a), Some(b)) = (self.p.id(mark), self.p.id(here))
            && let Some([a, b]) = self.points(k, a, b)
        {
            // 横のずれは、送りが決まってから相手の分を足す（`Links::settle`）。縦のずれには、今の相手のずれを足しておく：相手があとの
            // 副表で動いても、ついて行かない（HarfBuzz）。自分に結べば、書いたばかりの自分のずれが足される
            let up = i32::from(a[1]).saturating_sub(b[1].into());
            if let Some(p) = self.p.pos.get_mut(here) {
                p.x_offset = i32::from(a[0]).saturating_sub(b[0].into());
                p.y_offset = up;
            }
            let base = self.p.pos.get(mark).map_or(0, |p| p.y_offset);
            if let Some(p) = self.p.pos.get_mut(here) {
                p.y_offset = up.saturating_add(base);
            }
            let to = if mark == here { None } else { u32::try_from(mark).ok() };
            self.p.links.set(self.p.glyphs.len(), here, to.unwrap_or(NONE))?;
        }
        if e.flags & SET_MARK != 0 {
            self.mark = here;
        }
        Ok(true)
    }
}

/// 字形の対の並び（対の小さい順）から値を引く（`kern` の形 0 も同じ）。
pub(super) fn pair(pairs: Records<'_>, a: GlyphId, b: GlyphId) -> Option<i32> {
    let want = u32::from(a.0) << 16 | u32::from(b.0);
    let k = first_hit(pairs.len(), |k| Some(want.cmp(&u32_at(pairs.get(k)?, 0)?)))?;
    i16_at(pairs.get(k)?, 4).map(i32::from)
}

#[cfg(test)]
mod tests;
