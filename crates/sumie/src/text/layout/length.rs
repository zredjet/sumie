//! `textLength`（B11。Chrome 159 の実測）。かけらの並び（[`Work`]）の仮の横の位置と、横の伸びを直す。
//!
//! 内側の要素から解く。要素の**項目**は、直に持つかけら 1 つか、内側の解いた要素 1 つ。今の長さは、中のかけらの始め・終わり・見えない字の
//! 位置（[`Extent`]）の端から端まで。
//! - `spacing`：項目が 2 つ以上なら、差 ÷（項目の数 − 1）を δ として、t 番目の項目を t·δ 動かす。ただし内側の要素は、1 つ目のかけらだけ
//!   t·δ で、残りは (t + 1)·δ（広げる間が、内側の 1 字目の後ろに入る）。後ろの字は（項目の数 × δ）動く
//! - `spacingAndGlyphs`：今の長さが正なら、位置を左の端から k ＝ 指定 ÷ 今の長さ 倍に広げ、直に持つかけらの字形を k 倍に伸ばす（内側の解いた
//!   要素の字形は伸びない）。後ろの字は差の分だけ動く。今の長さが正でないか、k が 2⁶⁰ を超えれば、その要素は書いていないのと同じ
//! - 後ろの字へのずれは、次に `x` か `y` を書いた字の前で終わる
//!
//! 手間：入れ子の段ごとに字をなめると「段 × 字」になるので、解いた要素は端だけ（1 つ目のかけらと残り）を外側に渡し、動かす量
//! （[`Move`]）を溜めて、終わりに外から 1 度で配る。字形が伸びない内側の端は `spacingAndGlyphs` を掛けると求め直しになるので、
//! そのときだけ内側のかけらをなめる（[`STRETCH_LEVELS`] 段まで。その外は、端が同じ割合で動くとみなす）。

use super::{Extent, LengthFit, PlaceSpan, Work, bounded, place_bits};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::math;
use crate::mem::{MVec, Plain};

/// 内側のかけらをなめて端を求め直す、`spacingAndGlyphs` の入れ子の段の数（版に入る定数）。
pub(crate) const STRETCH_LEVELS: u32 = 16;

/// 今の長さが、端の位置に対してこの割合までなら 0 とみなす（単精度で持つ Chrome には見分けられない小ささ。版に入る定数）。
const NOISE: f64 = 1.0 / (1u32 << 30) as f64;

/// 横の動かし方：x → scale × x ＋ add。要素の 1 つ目のかけらの頭は `head`、残り（1 つ目のかけらの見えない字を含む）は `rest`。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Move {
    scale: f64,
    head: f64,
    rest: f64,
}

impl Plain for Move {}

impl Move {
    const NONE: Move = Move { scale: 1.0, head: 0.0, rest: 0.0 };

    /// 内側の要素の動かし方 `inner` のあとに、これを掛ける（`first`：内側の 1 つ目のかけらが、外側の 1 つ目でもある）。
    fn after(&self, inner: &Move, first: bool) -> Move {
        Move {
            scale: bounded(self.scale * inner.scale),
            head: bounded(self.scale * inner.head + if first { self.head } else { self.rest }),
            rest: bounded(self.scale * inner.rest + self.rest),
        }
    }
}

/// 効く `textLength` を持ち、かけらのある要素 1 つ（行きがけの順）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Fitted {
    /// 終わりの次の字
    to: u32,
    /// 外側の要素（この並びの番号。なければ `u32::MAX`）と、子孫の終わりの次の番号
    parent: u32,
    end: u32,
    /// かけらの範囲
    first: u32,
    last: u32,
    length: f64,
    stretch: bool,
    /// 書いていないのと同じ（項目は外側の要素のものになる）。端は全部を `head` に入れる
    ignored: bool,
    pad: [u8; 2],
    /// 項目の数
    count: u32,
    /// 端を求め直した段の数
    levels: u32,
    /// 外側から受けた、まだ配っていない動かし方と、配るときの積
    pending: Move,
    total: Move,
    /// 端：1 つ目のかけらの始めと終わり・残り
    head_lo: f64,
    head_hi: f64,
    rest_lo: f64,
    rest_hi: f64,
    has_rest: bool,
    pad2: [u8; 3],
}

impl Plain for Fitted {}

/// 要素 1 つの大きさ（見積もりの式が読む）。
pub(super) const FITTED_SIZE: u64 = size_of::<Fitted>() as u64;

impl Fitted {
    fn set_extent(&mut self, head: Extent, rest: Extent) {
        // `spacing` は、入れ子の段ごとに長さを倍にしうるので、段ごとに頭打ちにする
        let ends = |e: Extent| e.0.map_or((0.0, 0.0), |(lo, hi)| (bounded(lo), bounded(hi)));
        (self.head_lo, self.head_hi) = ends(head);
        self.has_rest = rest.0.is_some();
        (self.rest_lo, self.rest_hi) = ends(rest);
    }

    fn head(&self) -> Extent {
        Extent(Some((self.head_lo, self.head_hi)))
    }

    fn rest(&self) -> Extent {
        Extent(self.has_rest.then_some((self.rest_lo, self.rest_hi)))
    }
}

/// 項目 1 つ。
enum Item {
    TextPiece(u32),
    Inner(u32),
}

/// 要素の項目を前から数える。書いていないのと同じ内側の要素は、`enter` なら中の項目に分け、そうでなければ 1 つで渡す（中を何度も
/// なめない）。
struct Items {
    enter: bool,
    piece: u32,
    last: u32,
    inner: u32,
    end: u32,
}

impl Items {
    fn new(no: u32, f: &Fitted, enter: bool) -> Items {
        Items { enter, piece: f.first, last: f.last, inner: no.saturating_add(1), end: f.end }
    }

    fn step(&mut self, budget: &Budget<'_>, fitted: &[Fitted]) -> Result<Option<Item>, Error> {
        while self.piece < self.last {
            budget.spend(cost::LENGTH_STEP)?;
            if self.inner < self.end
                && let Some(f) = fitted.get(super::at(self.inner))
                && f.first == self.piece
            {
                if f.ignored && self.enter {
                    self.inner = self.inner.saturating_add(1);
                    continue;
                }
                let no = self.inner;
                (self.piece, self.inner) = (f.last, f.end);
                return Ok(Some(Item::Inner(no)));
            }
            let no = self.piece;
            self.piece = self.piece.saturating_add(1);
            return Ok(Some(Item::TextPiece(no)));
        }
        Ok(None)
    }
}

/// かけらの仮の位置と伸びを、`textLength` のとおりに直す。
pub(super) fn settle_lengths(budget: &Budget<'_>, spans: &[PlaceSpan], works: &mut [Work]) -> Result<(), Error> {
    let mut fitted: MVec<'_, Fitted> = MVec::new(budget);
    let mut spans = spans.iter();
    let mut next = next_fitted(budget, &mut spans)?;
    if next.is_none() {
        return Ok(());
    }
    let mut open = u32::MAX;
    // 解いた要素の後ろの字のずれ
    let mut drift = 0.0;
    let count = super::number(budget, works.len())?;
    for no in 0..count {
        budget.spend(cost::LENGTH_STEP)?;
        let Some(head) = works.get(super::at(no)).map(|w| w.head_char) else { break };
        while let Some(f) = fitted.get(super::at(open)).filter(|f| f.to <= head) {
            let outer = f.parent;
            drift = bounded(drift + close(budget, &mut fitted, works, open, no)?);
            open = outer;
        }
        while let Some(span) = next.filter(|s| s.chars.from <= head) {
            if span.chars.to > head {
                open = open_fitted(budget, &mut fitted, span, open, no)?;
            }
            next = next_fitted(budget, &mut spans)?;
        }
        let Some(w) = works.get_mut(super::at(no)) else { break };
        if w.head.set & (place_bits::X | place_bits::Y) != 0 {
            drift = 0.0;
        }
        (w.x, w.rest, w.rest_end) = (w.x + drift, w.rest + drift, w.rest_end + drift);
        w.owner = open;
    }
    while let Some(f) = fitted.get(super::at(open)) {
        let outer = f.parent;
        close(budget, &mut fitted, works, open, count)?;
        open = outer;
    }
    let all = super::number(budget, fitted.len())?;
    hand_down(budget, fitted.as_mut_slice(), works, 0, all)
}

/// 次の、`textLength` の効く要素。
fn next_fitted<'s>(
    budget: &Budget<'_>,
    spans: &mut core::slice::Iter<'s, PlaceSpan>,
) -> Result<Option<&'s PlaceSpan>, Error> {
    for span in spans.by_ref() {
        budget.spend(cost::LENGTH_STEP)?;
        if span.length > 0.0 {
            return Ok(Some(span));
        }
    }
    Ok(None)
}

fn open_fitted(
    budget: &Budget<'_>,
    fitted: &mut MVec<'_, Fitted>,
    span: &PlaceSpan,
    parent: u32,
    first: u32,
) -> Result<u32, Error> {
    let no = super::number(budget, fitted.len())?;
    let outer = fitted.get(super::at(parent)).map_or(u32::MAX, |f| f.to);
    fitted.push(Fitted {
        to: span.chars.to.min(outer),
        parent,
        end: no,
        first,
        last: first,
        length: bounded(span.length),
        stretch: span.fit == LengthFit::SpacingAndGlyphs,
        ignored: false,
        pad: [0; 2],
        count: 0,
        levels: 0,
        pending: Move::NONE,
        total: Move::NONE,
        head_lo: 0.0,
        head_hi: 0.0,
        rest_lo: 0.0,
        rest_hi: 0.0,
        has_rest: false,
        pad2: [0; 3],
    })?;
    Ok(no)
}

/// 要素 `no` を閉じて解く。後ろの字が動く量を返す。
fn close(
    budget: &Budget<'_>,
    fitted: &mut MVec<'_, Fitted>,
    works: &mut [Work],
    no: u32,
    last: u32,
) -> Result<f64, Error> {
    let end = super::number(budget, fitted.len())?;
    let fitted = fitted.as_mut_slice();
    let Some(f) = fitted.get_mut(super::at(no)) else { return Ok(0.0) };
    (f.last, f.end) = (last, end);
    let f = *f;
    // 今の長さと項目の数
    let (mut extent, mut count, mut levels) = (Extent::default(), 0u32, 0u32);
    let mut items = Items::new(no, &f, false);
    while let Some(item) = items.step(budget, fitted)? {
        match item {
            Item::TextPiece(p) => {
                count = count.saturating_add(1);
                if let Some(w) = works.get(super::at(p)) {
                    extent.add_piece(w);
                    extent.add_rest(w);
                }
            }
            Item::Inner(i) => {
                if let Some(i) = fitted.get(super::at(i)) {
                    extent.unite(i.head(), 0.0);
                    extent.unite(i.rest(), 0.0);
                    levels = levels.max(i.levels);
                    count = count.saturating_add(if i.ignored { i.count } else { 1 });
                }
            }
        }
    }
    let Some((lo, hi)) = extent.0 else { return Ok(0.0) };
    let now = hi - lo;
    if f.stretch {
        let k = f.length / now;
        // 打ち消し合ってちょうど 0 になる長さに、丸めの誤差が残っても割らない
        let noise = (math::max(lo, -lo) + math::max(hi, -hi)) * NOISE;
        if !(now > noise && k <= super::SCALE_MAX) {
            if let Some(f) = fitted.get_mut(super::at(no)) {
                (f.ignored, f.levels, f.count) = (true, levels, count);
                f.set_extent(extent, Extent::default());
            }
            return Ok(0.0);
        }
        let levels = levels.saturating_add(1);
        stretch(budget, fitted, works, no, lo, k, levels)?;
        return Ok(bounded(f.length - now));
    }
    let gap = if count > 1 { (f.length - now) / f64::from(count.saturating_sub(1)) } else { 0.0 };
    spread(budget, fitted, works, no, gap, levels)?;
    Ok(bounded(gap * f64::from(count)))
}

/// `spacing`：項目を `gap` ずつ離す。
fn spread(
    budget: &Budget<'_>,
    fitted: &mut [Fitted],
    works: &mut [Work],
    no: u32,
    gap: f64,
    levels: u32,
) -> Result<(), Error> {
    let Some(f) = fitted.get(super::at(no)).copied() else { return Ok(()) };
    let (mut head, mut rest) = (Extent::default(), Extent::default());
    let mut items = Items::new(no, &f, true);
    let mut nth = 0.0;
    while let Some(item) = items.step(budget, fitted)? {
        let (own, after) = (nth * gap, (nth + 1.0) * gap);
        let start = if nth == 0.0 { &mut head } else { &mut rest };
        match item {
            Item::TextPiece(p) => {
                if let Some(w) = works.get_mut(super::at(p)) {
                    w.x = bounded(w.x + own);
                    (w.rest, w.rest_end) = (bounded(w.rest + after), bounded(w.rest_end + after));
                    start.add_piece(w);
                    rest.add_rest(w);
                }
            }
            Item::Inner(i) => {
                if let Some(i) = fitted.get_mut(super::at(i)) {
                    i.pending = Move { scale: 1.0, head: own, rest: after };
                    start.unite(i.head(), own);
                    rest.unite(i.rest(), after);
                }
            }
        }
        nth += 1.0;
    }
    if let Some(f) = fitted.get_mut(super::at(no)) {
        f.set_extent(head, rest);
        f.levels = levels;
    }
    Ok(())
}

/// `spacingAndGlyphs`：`lo` から `k` 倍に広げ、直に持つかけらを伸ばす。
fn stretch(
    budget: &Budget<'_>,
    fitted: &mut [Fitted],
    works: &mut [Work],
    no: u32,
    lo: f64,
    k: f64,
    levels: u32,
) -> Result<(), Error> {
    let Some(f) = fitted.get(super::at(no)).copied() else { return Ok(()) };
    let exact = levels <= STRETCH_LEVELS;
    if exact {
        hand_down(budget, fitted, works, no.saturating_add(1), f.end)?;
    }
    let to = |x: f64| bounded(lo + (x - lo) * k);
    let (mut head, mut rest) = (Extent::default(), Extent::default());
    let mut items = Items::new(no, &f, true);
    while let Some(item) = items.step(budget, fitted)? {
        let (from, end, own) = match item {
            Item::TextPiece(p) => (p, p.saturating_add(1), true),
            Item::Inner(i) => {
                let Some(i) = fitted.get_mut(super::at(i)) else { continue };
                if exact {
                    (i.first, i.last, false)
                } else {
                    i.pending = Move { scale: k, head: lo - lo * k, rest: lo - lo * k };
                    let start = if i.first == f.first { &mut head } else { &mut rest };
                    start.unite(Extent(Some((to(i.head_lo), to(i.head_hi)))), 0.0);
                    rest.unite(Extent(i.rest().0.map(|(a, b)| (to(a), to(b)))), 0.0);
                    continue;
                }
            }
        };
        for p in from..end {
            budget.spend(cost::LENGTH_STEP)?;
            let Some(w) = works.get_mut(super::at(p)) else { break };
            (w.x, w.rest, w.rest_end) = (to(w.x), to(w.rest), to(w.rest_end));
            if own {
                w.stretch = k;
                w.width = bounded(w.width * k);
            }
            let start = if p == f.first { &mut head } else { &mut rest };
            start.add_piece(w);
            rest.add_rest(w);
        }
    }
    if let Some(f) = fitted.get_mut(super::at(no)) {
        f.set_extent(head, rest);
        f.levels = levels;
    }
    Ok(())
}

/// 要素 `from..to`（ある要素の子孫の全部か、全部の要素）に溜めた動かし方を、かけらまで配って空にする。
fn hand_down(budget: &Budget<'_>, fitted: &mut [Fitted], works: &mut [Work], from: u32, to: u32) -> Result<(), Error> {
    let (mut first, mut last) = (u32::MAX, 0u32);
    for no in from..to {
        budget.spend(cost::LENGTH_STEP)?;
        let Some(f) = fitted.get(super::at(no)).copied() else { break };
        let outer = if f.parent >= from { fitted.get(super::at(f.parent)) } else { None };
        let total = outer.map_or(f.pending, |o| o.total.after(&f.pending, o.first == f.first));
        (first, last) = (first.min(f.first), last.max(f.last));
        if let Some(f) = fitted.get_mut(super::at(no)) {
            (f.total, f.pending) = (total, Move::NONE);
        }
    }
    for no in first..last {
        budget.spend(cost::LENGTH_STEP)?;
        let Some(w) = works.get_mut(super::at(no)) else { break };
        if w.owner < from || w.owner >= to {
            continue;
        }
        let Some(f) = fitted.get(super::at(w.owner)) else { continue };
        let m = f.total;
        w.x = bounded(m.scale * w.x + if f.first == no { m.head } else { m.rest });
        (w.rest, w.rest_end) = (bounded(m.scale * w.rest + m.rest), bounded(m.scale * w.rest_end + m.rest));
    }
    Ok(())
}
