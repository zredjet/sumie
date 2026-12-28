//! `textLength`（B11。Chrome 159 の実測）。かけらの並び（[`Work`]）の仮の横の位置と、横の伸びを直す。
//!
//! 内側の要素から解く。要素の**項目**は、直に持つかけら 1 つか、内側の解いた要素 1 つ。今の長さは、中のかけらの始め・終わり・見えない字の
//! 位置（[`Extent`]）の端から端まで。
//! - `spacing`：項目が 2 つ以上なら、差 ÷（項目の数 − 1）を δ として、かけらを**見た目の順**（動かす前の、左から右）に見て、t 個の項目を過ぎた所の
//!   かけらを t·δ 動かす。過ぎるのは、直に持つかけらと、内側の要素の（**字の順で**）1 つ目のかけらの、すぐ後ろ。だから内側の要素は、1 つ目の
//!   かけらまでが t·δ で、その右は (t + 1)·δ（広げる間が、内側の 1 字目の後ろに入る）。間に見える、要素の外の字は数えない。後ろの字（字の順）は
//!   （項目の数 × δ）動く
//! - `spacingAndGlyphs`：今の長さが正なら、位置を左の端から k ＝ 指定 ÷ 今の長さ 倍に広げ、直に持つかけらの字形を k 倍に伸ばす（内側の解いた
//!   要素の字形は伸びない）。後ろの字は差の分だけ動く。今の長さが正でないか、k が 2⁶⁰ を超えれば、その要素は書いていないのと同じ
//! - 後ろの字へのずれは、次に `x` か `y` を書いた字の前で終わる
//!
//! 手間：入れ子の段ごとに字をなめると「段 × 字」になるので、解いた要素は**部分**（[`LengthPart`]）の並びにして外側に渡し、動かす量を溜めて、終わりに
//! 外から 1 度で配る。部分は、見た目で続くかけらを、要素の 1 つ目のかけらのすぐ後ろで分けたもので、外側のどの要素からも同じだけ動く。左から右
//! だけの文では、1 つ目のかけらと残りの 2 つまで。双方向では要素が見た目で割れるが、1 つの要素の部分の数は、段の深さで頭打ちになる（割れ目は、
//! 要素の始めか終わりをまたぐ段の固まりごとに 1 つまで）。字形が伸びない内側の端は `spacingAndGlyphs` を掛けると求め直しになるので、
//! そのときだけ内側のかけらをなめる（[`STRETCH_LEVELS`] 段まで。その外は、端が同じ割合で動くとみなす）。

use super::{Extent, LengthFit, NONE, PlaceSpan, Work, at, bounded, number, place_bits};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::math;
use crate::mem::{MVec, Plain, stable_sort};

/// 内側のかけらをなめて端を求め直す、`spacingAndGlyphs` の入れ子の段の数（版に入る定数）。
pub(crate) const STRETCH_LEVELS: u32 = 16;

/// 今の長さが、端の位置に対してこの割合までなら 0 とみなす（単精度で持つ Chrome には見分けられない小ささ。版に入る定数）。
const NOISE: f64 = 1.0 / (1u32 << 30) as f64;

/// 項目の並びの番号の印：立っていれば部分、なければかけら（下のビットが番号）。
const PART: u32 = 1 << 31;

/// 解いた要素の部分の種類。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartKind {
    Plain,
    /// 要素の 1 つ目のかけらで終わる
    Head,
    /// そのすぐ後ろ：1 つ目のかけらの見えない字と、見た目で続くかけら（ないこともある）
    After,
}

impl Plain for PartKind {}

/// 解いた要素の、見た目で続くかけら。横の動かし方は x → scale × x ＋ add。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct LengthPart {
    /// 見た目の順での範囲
    from: u32,
    to: u32,
    /// 要素の 1 つ目のかけら（[`PartKind::Plain`] では読まない）と、[`PartKind::After`] の部分（なければ [`NONE`]）
    head: u32,
    after: u32,
    /// 外側の解いた要素の部分と、並びの次の項目
    outer: u32,
    next: u32,
    kind: PartKind,
    pad: [u8; 7],
    /// 端
    lo: f64,
    hi: f64,
    /// 外側から受けた、まだ配っていない動かし方
    scale: f64,
    add: f64,
}

impl Plain for LengthPart {}

/// 部分 1 つの大きさ（見積もりの式が読む）。
pub(super) const PART_SIZE: u64 = size_of::<LengthPart>() as u64;

/// 効く `textLength` を持ち、かけらのある、開いている要素 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Fitted {
    length: f64,
    /// 終わりの次の字
    to: u32,
    /// 1 つ目のかけらと、開いたときの部分の数
    first: u32,
    parts: u32,
    /// 項目の並び（直に持つかけらと、内側の解いた要素の部分。[`PART`]）の、始めと終わり
    head: u32,
    tail: u32,
    /// 項目の数（内側の解いた要素は 1 つ）と、端を求め直した段の数
    count: u32,
    levels: u32,
    stretch: bool,
    /// 並びが見た目の順か
    sorted: bool,
    /// 端があるか
    any: bool,
    pad: [u8; 1],
    lo: f64,
    hi: f64,
}

impl Plain for Fitted {}

/// 要素 1 つの大きさ（見積もりの式が読む）。
pub(super) const FITTED_SIZE: u64 = size_of::<Fitted>() as u64;

impl Fitted {
    fn extent(&self) -> Extent {
        Extent(self.any.then_some((self.lo, self.hi)))
    }

    fn take_extent(&mut self, other: Extent) {
        let mut all = self.extent();
        all.unite(other, 0.0);
        if let Some((lo, hi)) = all.0 {
            (self.lo, self.hi, self.any) = (lo, hi, true);
        }
    }
}

/// 見た目の順に並べ直す途中の項目。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Keyed {
    key: u32,
    item: u32,
}

impl Plain for Keyed {}

/// 並べ直す項目 1 つの大きさ（見積もりの式が読む）。
pub(super) const KEYED_SIZE: u64 = size_of::<Keyed>() as u64;

/// 要素 1 つの動かし方。
#[derive(Debug, Clone, Copy)]
enum Fit {
    /// 項目の間を広げる
    Spread { gap: f64 },
    /// `lo` から `k` 倍にする。`exact` なら、内側のかけらをなめる
    Stretch { lo: f64, k: f64, exact: bool },
}

/// 作っている途中の、要素の部分の並び。
struct Made {
    /// 終わりの部分（まだなければ [`NONE`]）
    last: u32,
    /// 終わりの部分が、要素の 1 つ目のかけらで終わった
    split: bool,
}

struct Solver<'a, 'b> {
    budget: &'b Budget<'b>,
    works: &'a mut [Work],
    /// 見た目の順に並べた、かけらの番号（空なら、かけらの並びのまま）
    order: &'a [u32],
    /// 開いている要素（外から）
    open: MVec<'b, Fitted>,
    /// 作った順（外側の要素のものほど後ろ）
    parts: MVec<'b, LengthPart>,
    keyed: MVec<'b, Keyed>,
}

/// かけらの仮の位置と伸びを、`textLength` のとおりに直す。
pub(super) fn settle_lengths<'b>(
    budget: &'b Budget<'b>,
    spans: &[PlaceSpan],
    works: &mut [Work],
    order: &[u32],
) -> Result<(), Error> {
    let mut spans = spans.iter();
    let mut next = next_fitted(budget, &mut spans)?;
    if next.is_none() {
        return Ok(());
    }
    let count = number(budget, works.len())?;
    if count >= PART {
        return Err(budget.too_large());
    }
    let (open, parts, keyed) = (MVec::new(budget), MVec::new(budget), MVec::new(budget));
    let mut s = Solver { budget, works, order, open, parts, keyed };
    // 解いた要素の後ろの字のずれ
    let mut drift = 0.0;
    for no in 0..count {
        budget.spend(cost::LENGTH_STEP)?;
        let Some(head) = s.works.get(at(no)).map(|w| w.head_char) else { break };
        while s.open.last().is_some_and(|f| f.to <= head) {
            drift = bounded(drift + s.close(no)?);
        }
        while let Some(span) = next.filter(|s| s.chars.from <= head) {
            if span.chars.to > head {
                s.open_fitted(span, no)?;
            }
            next = next_fitted(budget, &mut spans)?;
        }
        let Some(w) = s.works.get_mut(at(no)) else { break };
        if w.head.set & (place_bits::X | place_bits::Y) != 0 {
            drift = 0.0;
        }
        (w.x, w.rest, w.rest_end) = (w.x + drift, w.rest + drift, w.rest_end + drift);
        let mut extent = Extent::default();
        extent.add_piece(w);
        extent.add_rest(w);
        if let Some(f) = s.open.last_mut() {
            f.count = f.count.saturating_add(1);
            f.take_extent(extent);
            s.append(no);
        }
    }
    while !s.open.is_empty() {
        s.close(count)?;
    }
    s.hand_down(0, 0..count)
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

impl Solver<'_, '_> {
    /// かけら `first` の前で、要素を開く。
    fn open_fitted(&mut self, span: &PlaceSpan, first: u32) -> Result<(), Error> {
        let outer = self.open.last().map_or(u32::MAX, |f| f.to);
        let parts = number(self.budget, self.parts.len())?;
        self.open.push(Fitted {
            length: bounded(span.length),
            to: span.chars.to.min(outer),
            first,
            parts,
            head: NONE,
            tail: NONE,
            count: 0,
            levels: 0,
            stretch: span.fit == LengthFit::SpacingAndGlyphs,
            sorted: true,
            any: false,
            pad: [0; 1],
            lo: 0.0,
            hi: 0.0,
        })
    }

    /// 項目の、見た目の順での場所。1 つ目のかけらの後ろの部分は、かけらがなくても、そのかけらと次のかけらの間に来る。
    fn key(&self, item: u32) -> u32 {
        if item & PART == 0 {
            return self.works.get(at(item)).map_or(0, |w| w.rank.saturating_mul(2));
        }
        let Some(p) = self.parts.get(at(item & !PART)) else { return 0 };
        let key = p.from.saturating_mul(2);
        if p.kind == PartKind::After { key.saturating_sub(1) } else { key }
    }

    /// 並びの次の項目の置き場。
    fn link(&mut self, item: u32) -> Option<&mut u32> {
        if item & PART == 0 {
            self.works.get_mut(at(item)).map(|w| &mut w.next)
        } else {
            self.parts.get_mut(at(item & !PART)).map(|p| &mut p.next)
        }
    }

    /// いちばん内側の開いている要素の並びに、項目（か、ほかの並びの `item` から `tail` まで）を足す。
    fn append_list(&mut self, item: u32, tail: u32, sorted: bool) {
        let Some(f) = self.open.last().copied() else { return };
        let follows = f.tail == NONE || self.key(f.tail) < self.key(item);
        if let Some(link) = self.link(f.tail).filter(|_| f.tail != NONE) {
            *link = item;
        }
        if let Some(own) = self.open.last_mut() {
            own.head = if f.tail == NONE { item } else { f.head };
            own.tail = tail;
            own.sorted = f.sorted && sorted && follows;
        }
    }

    fn append(&mut self, item: u32) {
        self.append_list(item, item, true);
    }

    /// いちばん内側の要素を閉じて解く（中のかけらは `last` の前まで）。後ろの字が動く量を返す。
    fn close(&mut self, last: u32) -> Result<f64, Error> {
        self.budget.spend(cost::LENGTH_STEP)?;
        let Some(mut f) = self.open.pop() else { return Ok(0.0) };
        let Some((lo, hi)) = f.extent().0 else { return Ok(0.0) };
        let now = hi - lo;
        let (fit, moved) = if f.stretch {
            let k = f.length / now;
            // 打ち消し合ってちょうど 0 になる長さに、丸めの誤差が残っても割らない
            let noise = (math::max(lo, -lo) + math::max(hi, -hi)) * NOISE;
            if !(now > noise && k <= super::SCALE_MAX) {
                // 書いていないのと同じ：項目は、外側の要素のものになる
                self.append_list(f.head, f.tail, f.sorted);
                self.tell(ends(f.extent()), f.count, f.levels);
                return Ok(0.0);
            }
            f.levels = f.levels.saturating_add(1);
            (Fit::Stretch { lo, k, exact: f.levels <= STRETCH_LEVELS }, bounded(f.length - now))
        } else {
            let gap = if f.count > 1 { (f.length - now) / f64::from(f.count.saturating_sub(1)) } else { 0.0 };
            (Fit::Spread { gap }, bounded(gap * f64::from(f.count)))
        };
        if !f.sorted {
            f.head = self.sort(f.head)?;
        }
        if let Fit::Stretch { exact: true, .. } = fit {
            self.hand_down(f.parts, f.first..last)?;
        }
        let made = self.parts.len();
        self.solve(&f, fit)?;
        // 外側の要素には、1 つの項目として渡す
        for no in made..self.parts.len() {
            self.budget.spend(cost::LENGTH_STEP)?;
            let extent = self.parts.get(no).map_or(Extent::default(), |p| Extent(Some((p.lo, p.hi))));
            self.append(number(self.budget, no)? | PART);
            self.tell(extent, 0, f.levels);
        }
        self.tell(Extent::default(), 1, 0);
        Ok(moved)
    }

    /// いちばん内側の開いている要素に、足した項目の端と数と段を入れる。
    fn tell(&mut self, extent: Extent, count: u32, levels: u32) {
        if let Some(f) = self.open.last_mut() {
            f.take_extent(extent);
            f.count = f.count.saturating_add(count);
            f.levels = f.levels.max(levels);
        }
    }

    /// `head` から続く並びを、見た目の順につなぎ直す。新しい始めの項目を返す。
    fn sort(&mut self, head: u32) -> Result<u32, Error> {
        self.keyed.clear();
        let mut item = head;
        while item != NONE {
            self.budget.spend(cost::LENGTH_STEP)?;
            let key = self.key(item);
            self.keyed.push(Keyed { key, item })?;
            item = self.link(item).map_or(NONE, |next| *next);
        }
        stable_sort(self.budget, self.keyed.as_mut_slice(), |a, b| a.key < b.key)?;
        let mut next = NONE;
        for i in (0..self.keyed.len()).rev() {
            self.budget.spend(cost::LENGTH_STEP)?;
            let Some(item) = self.keyed.get(i).map(|k| k.item) else { break };
            if let Some(link) = self.link(item) {
                *link = next;
            }
            next = item;
        }
        Ok(next)
    }

    /// 要素の項目を見た目の順に動かし、要素の部分を作る。
    fn solve(&mut self, f: &Fitted, fit: Fit) -> Result<(), Error> {
        let mut made = Made { last: NONE, split: false };
        let mut nth = 0.0;
        let mut item = f.head;
        while item != NONE {
            self.budget.spend(cost::LENGTH_STEP)?;
            let next = self.link(item).map_or(NONE, |next| *next);
            if item & PART == 0 {
                self.move_piece(f, fit, nth, item, &mut made)?;
                nth += 1.0;
            } else if self.move_part(f, fit, nth, item & !PART, &mut made)? {
                nth += 1.0;
            }
            item = next;
        }
        Ok(())
    }

    /// 直に持つかけら `no` を動かして、部分に入れる。`nth` は、過ぎた項目の数。
    fn move_piece(&mut self, f: &Fitted, fit: Fit, nth: f64, no: u32, made: &mut Made) -> Result<(), Error> {
        let Some(w) = self.works.get_mut(at(no)) else { return Ok(()) };
        match fit {
            Fit::Spread { gap } => {
                let after = (nth + 1.0) * gap;
                w.x = bounded(w.x + nth * gap);
                (w.rest, w.rest_end) = (bounded(w.rest + after), bounded(w.rest_end + after));
            }
            Fit::Stretch { lo, k, .. } => {
                stretch(w, lo, k);
                w.stretch = k;
                w.width = bounded(w.width * k);
            }
        }
        let rank = w.rank;
        let (mut own, mut rest) = (Extent::default(), Extent::default());
        own.add_piece(w);
        rest.add_rest(w);
        let part = self.join_part(made, f.first, rank, rank.saturating_add(1), own)?;
        if let Some(w) = self.works.get_mut(at(no)) {
            w.part = part;
        }
        if no == f.first {
            self.split(made, f.first);
        }
        if rest.0.is_some() {
            // 1 つ目のかけらの見えない字は、すぐ後ろの部分になる
            let end = rank.saturating_add(1);
            self.join_part(made, f.first, end, end, rest)?;
        }
        Ok(())
    }

    /// 内側の解いた要素の部分 `no` を動かして、この要素の部分に入れる。内側の要素の 1 つ目のかけらを過ぎたら真。
    fn move_part(&mut self, f: &Fitted, fit: Fit, nth: f64, no: u32, made: &mut Made) -> Result<bool, Error> {
        let Some(p) = self.parts.get_mut(at(no)) else { return Ok(false) };
        let extent = match fit {
            Fit::Spread { gap } => {
                let by = nth * gap;
                (p.scale, p.add) = (1.0, by);
                Extent(Some((p.lo + by, p.hi + by)))
            }
            Fit::Stretch { lo, k, exact: false } => {
                (p.scale, p.add) = (k, lo - lo * k);
                Extent(Some((stretched(p.lo, lo, k), stretched(p.hi, lo, k))))
            }
            Fit::Stretch { lo, k, exact: true } => {
                let p = *p;
                self.stretch_part(&p, lo, k)?
            }
        };
        let Some(p) = self.parts.get(at(no)).copied() else { return Ok(false) };
        let part = self.join_part(made, f.first, p.from, p.to, extent)?;
        if let Some(p) = self.parts.get_mut(at(no)) {
            p.outer = part;
        }
        if p.kind == PartKind::Head && p.head == f.first {
            self.split(made, f.first);
        }
        Ok(p.kind == PartKind::Head)
    }

    /// 部分 `p` のかけらを 1 つずつ動かして、端を求め直す（溜めた動かし方は、もう配ってある）。
    fn stretch_part(&mut self, p: &LengthPart, lo: f64, k: f64) -> Result<Extent, Error> {
        let mut extent = Extent::default();
        if p.kind == PartKind::After
            && let Some(w) = self.works.get(at(p.head))
        {
            // 1 つ目のかけらは、すぐ前の部分で動かしてある
            extent.add_rest(w);
        }
        for rank in p.from..p.to {
            self.budget.spend(cost::LENGTH_STEP)?;
            let no = if self.order.is_empty() { Some(rank) } else { self.order.get(at(rank)).copied() };
            let Some(w) = no.and_then(|no| self.works.get_mut(at(no))) else { break };
            stretch(w, lo, k);
            extent.add_piece(w);
            if !(p.kind == PartKind::Head && no == Some(p.head)) {
                extent.add_rest(w);
            }
        }
        Ok(extent)
    }

    /// 見た目の順で `from..to` のかけらを、要素の終わりの部分に足す。続いていないか、要素の 1 つ目のかけら `head` の後ろなら、新しい部分を始める。
    /// 入れた部分の番号を返す。
    fn join_part(&mut self, made: &mut Made, head: u32, from: u32, to: u32, extent: Extent) -> Result<u32, Error> {
        let (last, split) = (made.last, made.split);
        let follows = self.parts.get(at(last)).is_some_and(|p| p.to == from);
        if follows && !split {
            if let Some(p) = self.parts.get_mut(at(last)) {
                p.to = to;
                let mut all = Extent(Some((p.lo, p.hi)));
                all.unite(ends(extent), 0.0);
                (p.lo, p.hi) = all.0.unwrap_or((0.0, 0.0));
            }
            return Ok(last);
        }
        let no = number(self.budget, self.parts.len())?;
        // [`NONE`] と紛れない番号まで
        if no >= !PART {
            return Err(self.budget.too_large());
        }
        let kind = if follows { PartKind::After } else { PartKind::Plain };
        let (lo, hi) = ends(extent).0.unwrap_or((0.0, 0.0));
        self.parts.push(LengthPart {
            from,
            to,
            head,
            after: NONE,
            outer: NONE,
            next: NONE,
            kind,
            pad: [0; 7],
            lo,
            hi,
            scale: 1.0,
            add: 0.0,
        })?;
        if let Some(p) = self.parts.get_mut(at(last)).filter(|_| follows) {
            p.after = no;
        }
        (made.last, made.split) = (no, false);
        Ok(no)
    }

    /// 終わりの部分を、要素の 1 つ目のかけら `head` で終わらせる。
    fn split(&mut self, made: &mut Made, head: u32) {
        if let Some(p) = self.parts.get_mut(at(made.last)) {
            (p.kind, p.head) = (PartKind::Head, head);
        }
        made.split = true;
    }

    /// `from` 番目から後ろの部分（ある要素の子孫の全部か、全部）に溜めた動かし方を、かけら `pieces` まで配って空にする。
    fn hand_down(&mut self, from: u32, pieces: core::ops::Range<u32>) -> Result<(), Error> {
        // 外側の部分ほど後ろにある
        for no in (at(from)..self.parts.len()).rev() {
            self.budget.spend(cost::LENGTH_STEP)?;
            let Some(p) = self.parts.get(no) else { break };
            let outer = self.parts.get(at(p.outer)).filter(|_| p.outer >= from).map(|o| (o.scale, o.add));
            if let (Some((scale, add)), Some(p)) = (outer, self.parts.get_mut(no)) {
                (p.scale, p.add) = (bounded(scale * p.scale), bounded(scale * p.add + add));
            }
        }
        for no in pieces {
            self.budget.spend(cost::LENGTH_STEP)?;
            let Some(w) = self.works.get_mut(at(no)) else { break };
            let Some(p) = self.parts.get(at(w.part)).filter(|_| w.part >= from) else { continue };
            let head = p.kind == PartKind::Head && p.head == no;
            let rest = if head { self.parts.get(at(p.after)) } else { Some(p) };
            w.x = bounded(p.scale * w.x + p.add);
            if let Some(m) = rest {
                (w.rest, w.rest_end) = (bounded(m.scale * w.rest + m.add), bounded(m.scale * w.rest_end + m.add));
            }
        }
        for no in at(from)..self.parts.len() {
            self.budget.spend(cost::LENGTH_STEP)?;
            if let Some(p) = self.parts.get_mut(no) {
                (p.scale, p.add) = (1.0, 0.0);
            }
        }
        Ok(())
    }
}

/// 端を、段ごとに頭打ちにする（`spacing` は、入れ子の段ごとに長さを倍にしうる）。
fn ends(e: Extent) -> Extent {
    Extent(e.0.map(|(lo, hi)| (bounded(lo), bounded(hi))))
}

/// `x` を、`lo` から `k` 倍に広げた位置。
fn stretched(x: f64, lo: f64, k: f64) -> f64 {
    bounded(lo + (x - lo) * k)
}

/// かけらの頭と見えない字の位置を、`lo` から `k` 倍に広げる。
fn stretch(w: &mut Work, lo: f64, k: f64) {
    (w.x, w.rest, w.rest_end) = (stretched(w.x, lo, k), stretched(w.rest, lo, k), stretched(w.rest_end, lo, k));
}
