//! 組む前の割り当て：要素に書いた `x`・`y`・`dx`・`dy`・`rotate` を、字（符号位置）ごとに割り当てる（B9。Chrome 159 の実測）。
//!
//! - 内側の要素の並びが勝つ。`rotate` は、並びの終わりの値がその要素の後ろの字へ続く
//! - 前の字に付く字（Grapheme_Extend：結合の記号・異体字の指定・半角の濁点・U+200C など。文の頭のものを除く）には位置を付けない。書いた
//!   `x`・`y`・`rotate` は読み飛ばし、`dx`・`dy` は次の字に足す
//! - 倍率が 1 でなければ、直の親が前の字と違う節の頭で、組みを切る（[`TextChar::apart`]。カーニングと合字は続かず、約物の詰めは続く。同じ値の
//!   `tspan` が並んでいても切れる）。同じ親の節（コメント・CDATA・空の要素で分かれたもの）と、倍率 1・`geometricPrecision`・大きさ 0 の字では
//!   続けて組む。まとまりが節の境をまたぐときの扱いは、組んだあと（[`super::arrange_text`]）
//! - U+200C の前では、倍率によらず組みを切る（[`TextChar::apart`]）所が 2 つある。1 つは文字の節の頭。もう 1 つは、空白を残す書き方
//!   （[`PlaceSpan::keeps`]）の節の途中で、ここは文字の節の頭と同じに扱う（かけらも切る）。ただし、節の途中の字に `x`・`y` を書くと、そこから
//!   節の終わりまでは切らない（U+200C とそれに付いた字のすぐ後ろの字に書いたものは数えない）
//! - [`KeptSpaces::Wrap`] の、文の頭に続く空白のすぐ後ろは、文字の節の頭と同じに扱う：かけらだけを切り、組みは続く（空白は U+0020 だけで、同じ節の
//!   中だけ。文の 2 字目から後ろのどこかに `x`・`y` を書けば、切らない）。すぐ後ろが結合の記号なら、節の境をまたぐまとまりの残りになる
//! - かけらは、文字の節の頭・位置か回転を書いた字・`textLength`（`spacing`）の中の字と、その直後の字・上の 2 つの所で切れる

use super::{ChunkAnchor, KeptSpaces, LengthFit, PlaceInput, PlaceSpan, Toll, at, bounded, number, usable_scale};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::text::input::{TextChar, TextRange, TextRendering, TextStyle};
use crate::unicode::{self, Break, Category};

/// [`CharPlace::set`] のビット。
pub(crate) mod place_bits {
    pub(crate) const X: u32 = 1 << 0;
    pub(crate) const Y: u32 = 1 << 1;
    pub(crate) const DX: u32 = 1 << 2;
    pub(crate) const DY: u32 = 1 << 3;
    pub(crate) const ROTATE: u32 = 1 << 4;
    /// この字の前でかけらを切る
    pub(crate) const CUT: u32 = 1 << 5;
    /// 文字の節の頭の字と、それと同じに扱う字（U+200C と、文の頭の空白のすぐ後ろ）。[`CUT`] と一緒に立つ：前の字と 1 つのまとまりに組まれて
    /// いても、残りのかけらのすぐ後ろでも、この字からかけらを始める
    pub(crate) const NODE: u32 = 1 << 6;
}

/// 字 1 つに割り当てた位置（書いていないものは 0 で、ビットが立たない）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CharPlace {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) dx: f64,
    pub(crate) dy: f64,
    /// 回転（度）
    pub(crate) rotate: f64,
    /// [`place_bits`]
    pub(crate) set: u32,
    /// 字のある、いちばん内側の要素の `text-anchor`。その要素の `direction` が `rtl` なら、`start` と `end` を入れ替えてある（どちらも、左の端から
    /// 数えたもの）
    pub(crate) anchor: ChunkAnchor,
    pub(crate) pad: [u8; 3],
}

impl Plain for CharPlace {}

impl CharPlace {
    pub(crate) const EMPTY: CharPlace =
        CharPlace { x: 0.0, y: 0.0, dx: 0.0, dy: 0.0, rotate: 0.0, set: 0, anchor: ChunkAnchor::Start, pad: [0; 3] };

    fn put(&mut self, bit: u32, v: f64) {
        self.set |= bit;
        match bit {
            place_bits::X => self.x = v,
            place_bits::Y => self.y = v,
            place_bits::DX => self.dx = v,
            place_bits::DY => self.dy = v,
            _ => self.rotate = v,
        }
    }

    /// `from` の `dx`・`dy` を足す。
    pub(super) fn take_shift(&mut self, from: &CharPlace) {
        self.dx = bounded(self.dx + from.dx);
        self.dy = bounded(self.dy + from.dy);
        self.set |= from.set & (place_bits::DX | place_bits::DY);
    }
}

/// 開いている要素。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct OpenSpan {
    /// 終わりの次の字
    to: u32,
    /// 要素の番号（開いた順）
    no: u32,
    /// いちばん内側の `rotate` の並びと、それを持つ要素の始めの字
    rotate: TextRange,
    rotate_from: u32,
    /// `spacing` の `textLength` の中か
    spaced: bool,
    anchor: ChunkAnchor,
    /// [`PlaceSpan::keeps`]
    keeps: KeptSpaces,
    pad: [u8; 1],
}

impl Plain for OpenSpan {}

/// 開いている要素 1 つの大きさ（見積もりの式が読む）。
pub(super) const OPEN_SIZE: u64 = size_of::<OpenSpan>() as u64;

/// 字に位置を割り当て、`chars` の `placed`（頭の字と、`x` か `y` を書いた字）と `apart`（倍率が 1 でないときの、直の親が替わる節の頭と、
/// 節の頭か空白を残す書き方の U+200C）を立てる。どちらの字でも組みを切る。答えの並びは `chars` と同じ長さ。
#[allow(dead_code, reason = "T が呼ぶ")]
pub(crate) fn assign_places<'b>(
    budget: &'b Budget<'b>,
    place: &PlaceInput<'_>,
    styles: &[TextStyle],
    chars: &mut [TextChar],
) -> Result<MVec<'b, CharPlace>, Error> {
    let count = number(budget, chars.len())?;
    let mut out = MVec::new(budget);
    out.resize_to(chars.len(), CharPlace::EMPTY)?;
    write_lists(budget, place, out.as_mut_slice())?;
    let mut open: MVec<'_, OpenSpan> = MVec::new(budget);
    let mut spans = place.spans.iter().peekable();
    let mut nodes = place.nodes.iter().peekable();
    let mut toll = Toll::new(chars.len(), cost::PLACE_CHAR);
    let mut carry = CharPlace::EMPTY;
    let mut spaced_before = false;
    // 前の字の、直の親
    let (mut opened, mut owner_before) = (0u32, 0u32);
    let scaled = usable_scale(place.scale) != 1.0;
    // この節で、`x`・`y` を書いた字の後ろか・前の字が U+200C（かそれに付いた字）か
    let (mut held, mut after_joiner) = (false, false);
    // 文の頭から空白だけが続いているか・その空白のすぐ後ろの字・2 字目から後ろに `x`・`y` を書いた字があるか
    let (mut leading, mut indent, mut parted) = (true, None, false);
    for ((no, c), p) in (0..count).zip(chars.iter_mut()).zip(out.as_mut_slice()) {
        toll.step(budget)?;
        while open.last().is_some_and(|o| o.to <= no) {
            budget.spend(cost::PLACE_CLOSE)?;
            open.pop();
        }
        while let Some(span) = spans.next_if(|s| s.chars.from <= no) {
            budget.spend(cost::PLACE_OPEN)?;
            opened = opened.saturating_add(1);
            open_span(&mut open, span, no, opened)?;
        }
        let mut node = false;
        while nodes.next_if(|&&n| n <= no).is_some() {
            budget.spend(cost::PLACE_NODE)?;
            node = true;
        }
        let top = open.last();
        let spaced = top.is_some_and(|o| o.spaced);
        let owner = top.map_or(0, |o| o.no);
        if let Some(o) = top {
            p.anchor = o.anchor;
            if let Some(v) = rotate_at(o, no, place.numbers) {
                p.put(place_bits::ROTATE, v);
            }
        }
        // 節の頭で組みが切れるか
        let unscaled = |s: &TextStyle| s.rendering == TextRendering::GeometricPrecision || bounded(s.size) == 0.0;
        let whole = styles.get(at(c.style)).is_some_and(unscaled);
        let apart = no > 0 && node && owner != owner_before && scaled && !whole;
        let joiner = c.c == '\u{200c}';
        if node {
            (held, after_joiner, leading) = (false, false, no == 0);
        }
        let keeps = top.map_or(KeptSpaces::None, |o| o.keeps);
        let split = no > 0 && joiner && (node || !held && keeps != KeptSpaces::None);
        if leading && c.c != ' ' {
            leading = false;
            indent = if no > 0 && keeps == KeptSpaces::Wrap { Some(no) } else { None };
        }
        let follows = no > 0 && follows(c.c);
        c.apart = apart || split;
        if follows {
            carry.take_shift(p);
            *p = CharPlace { anchor: p.anchor, ..CharPlace::EMPTY };
            c.placed = false;
            after_joiner = after_joiner || joiner;
            // 前の字と別のまとまりに組まれたとき（書体が替わるなど）だけ読まれる
            if spaced || spaced_before {
                p.set |= place_bits::CUT;
            }
            if split {
                p.set |= place_bits::CUT | place_bits::NODE;
            }
        } else {
            c.placed = no == 0 || p.set & (place_bits::X | place_bits::Y) != 0;
            parted = parted || (c.placed && no > 0);
            held = held || (c.placed && no > 0 && !node && !after_joiner);
            after_joiner = joiner;
            p.take_shift(&carry);
            carry = CharPlace::EMPTY;
            if no == 0 || spaced || spaced_before || p.set != 0 {
                p.set |= place_bits::CUT;
            }
        }
        if node {
            p.set |= place_bits::CUT | place_bits::NODE;
        }
        (spaced_before, owner_before) = (spaced, owner);
    }
    if let Some(i) = indent.filter(|_| !parted).map(at)
        && let Some(p) = out.get_mut(i)
    {
        p.set |= place_bits::CUT | place_bits::NODE;
    }
    Ok(out)
}

/// 前の字に付いて動く字か（Grapheme_Extend。Grapheme_Cluster_Break の Extend から、肌の色の 5 字（Sk）を除いたもの）。
fn follows(c: char) -> bool {
    let props = unicode::props(c);
    props.grapheme_break() == Break::Extend && props.category() != Category::Sk
}

/// 並びを行きがけの順に書く（内側の要素があとなので勝つ）。
fn write_lists(budget: &Budget<'_>, place: &PlaceInput<'_>, out: &mut [CharPlace]) -> Result<(), Error> {
    for span in place.spans {
        budget.spend(cost::PLACE_SPAN)?;
        let Some(range) = out.get_mut(at(span.chars.from)..) else { continue };
        let count = at(span.chars.to.saturating_sub(span.chars.from));
        let lists =
            [(span.x, place_bits::X), (span.y, place_bits::Y), (span.dx, place_bits::DX), (span.dy, place_bits::DY)];
        for (list, bit) in lists {
            let list = list.of(place.numbers);
            let n = list.len().min(count).min(range.len());
            let mut toll = Toll::new(n, cost::PLACE_NUMBER);
            for (p, &v) in range.iter_mut().zip(list).take(n) {
                toll.step(budget)?;
                p.put(bit, bounded(v));
            }
        }
    }
    Ok(())
}

/// 字 `at` の前で、`no` 番目の要素を開く（中に字がなければ何もしない。親をはみ出す範囲は親で切る）。
fn open_span(open: &mut MVec<'_, OpenSpan>, span: &PlaceSpan, at: u32, no: u32) -> Result<(), Error> {
    if span.chars.to <= at {
        return Ok(());
    }
    let outer = open.last().copied();
    let (rotate, rotate_from) = match outer {
        Some(o) if span.rotate.to <= span.rotate.from => (o.rotate, o.rotate_from),
        _ => (span.rotate, span.chars.from),
    };
    let spaced = span.length > 0.0 && span.fit == LengthFit::Spacing;
    open.push(OpenSpan {
        to: outer.map_or(span.chars.to, |o| span.chars.to.min(o.to)),
        no,
        rotate,
        rotate_from,
        spaced: spaced || outer.is_some_and(|o| o.spaced),
        anchor: match (span.anchor, span.rtl) {
            (ChunkAnchor::Start, true) => ChunkAnchor::End,
            (ChunkAnchor::End, true) => ChunkAnchor::Start,
            (anchor, _) => anchor,
        },
        keeps: span.keeps,
        pad: [0; 1],
    })
}

/// 開いている要素の `rotate` の、字 `no` の値。
fn rotate_at(o: &OpenSpan, no: u32, numbers: &[f64]) -> Option<f64> {
    let list = o.rotate.of(numbers);
    list.get(at(no.saturating_sub(o.rotate_from))).or(list.last()).map(|&v| bounded(v))
}
