//! 組む前の割り当て：要素に書いた `x`・`y`・`dx`・`dy`・`rotate` を、字（符号位置）ごとに割り当てる（B9。Chrome 159 の実測）。
//!
//! - 内側の要素の並びが勝つ。`rotate` は、並びの終わりの値がその要素の後ろの字へ続く
//! - 結合の記号（Mn・Me。異体字の指定を含む。文の頭のものを除く）は前の字と動くので、位置を付けない。書いた `x`・`y`・`rotate` は
//!   読み飛ばし、`dx`・`dy` は次の字に足す
//! - 倍率が 1 でなければ、文字の節の頭で組みを切る（Chrome は、画面の大きさに直した書体を節ごとに持つので、同じ値の節でも続けて組まない。
//!   倍率 1 と `geometricPrecision` では続けて組む）。まとまりが節の境をまたぐときの扱いは、組んだあと（[`super::arrange_text`]）
//! - かけらは、文字の節の頭・位置か回転を書いた字・`textLength`（`spacing`）の中の字と、その直後の字で切れる

use super::{ChunkAnchor, LengthFit, PlaceInput, PlaceSpan, Toll, at, bounded, number, usable_scale};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::text::input::{TextChar, TextRange, TextRendering, TextStyle};
use crate::unicode::{self, Category};

/// [`CharPlace::set`] のビット。
pub(crate) mod place_bits {
    pub(crate) const X: u32 = 1 << 0;
    pub(crate) const Y: u32 = 1 << 1;
    pub(crate) const DX: u32 = 1 << 2;
    pub(crate) const DY: u32 = 1 << 3;
    pub(crate) const ROTATE: u32 = 1 << 4;
    /// この字の前でかけらを切る
    pub(crate) const CUT: u32 = 1 << 5;
    /// 文字の節の頭の字（[`CUT`] と一緒に立つ）：前の字と 1 つのまとまりに組まれていても、この字からかけらを始める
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
    /// 字のある、いちばん内側の要素の `text-anchor`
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
    /// いちばん内側の `rotate` の並びと、それを持つ要素の始めの字
    rotate: TextRange,
    rotate_from: u32,
    /// `spacing` の `textLength` の中か
    spaced: bool,
    anchor: ChunkAnchor,
    pad: [u8; 2],
}

impl Plain for OpenSpan {}

/// 開いている要素 1 つの大きさ（見積もりの式が読む）。
pub(super) const OPEN_SIZE: u64 = size_of::<OpenSpan>() as u64;

/// 字に位置を割り当て、`chars` の `placed`（ここで組みを切る字：頭の字・`x` か `y` を書いた字・倍率が 1 でないときの節の頭）を立てる。
/// 答えの並びは `chars` と同じ長さ。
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
    let scaled = usable_scale(place.scale) != 1.0;
    for ((no, c), p) in (0..count).zip(chars.iter_mut()).zip(out.as_mut_slice()) {
        toll.step(budget)?;
        while open.last().is_some_and(|o| o.to <= no) {
            budget.spend(cost::PLACE_CLOSE)?;
            open.pop();
        }
        while let Some(span) = spans.next_if(|s| s.chars.from <= no) {
            budget.spend(cost::PLACE_OPEN)?;
            open_span(&mut open, span, no)?;
        }
        let mut node = false;
        while nodes.next_if(|&&n| n <= no).is_some() {
            budget.spend(cost::PLACE_NODE)?;
            node = true;
        }
        let top = open.last();
        let spaced = top.is_some_and(|o| o.spaced);
        if let Some(o) = top {
            p.anchor = o.anchor;
            if let Some(v) = rotate_at(o, no, place.numbers) {
                p.put(place_bits::ROTATE, v);
            }
        }
        // 節の頭で組みが切れるか
        let precise = styles.get(at(c.style)).is_some_and(|s| s.rendering == TextRendering::GeometricPrecision);
        let apart = node && scaled && !precise;
        if no > 0 && follows(c.c) {
            carry.take_shift(p);
            *p = CharPlace { anchor: p.anchor, ..CharPlace::EMPTY };
            c.placed = apart;
        } else {
            c.placed = no == 0 || apart || p.set & (place_bits::X | place_bits::Y) != 0;
            p.take_shift(&carry);
            carry = CharPlace::EMPTY;
            if no == 0 || spaced || spaced_before || p.set != 0 {
                p.set |= place_bits::CUT;
            }
        }
        if node {
            p.set |= place_bits::CUT | place_bits::NODE;
        }
        spaced_before = spaced;
    }
    Ok(out)
}

/// 前の字と一緒に動く結合の記号か。
fn follows(c: char) -> bool {
    matches!(unicode::props(c).category(), Category::Mn | Category::Me)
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

/// 要素を開く（中に字がなければ何もしない。親をはみ出す範囲は親で切る）。
fn open_span(open: &mut MVec<'_, OpenSpan>, span: &PlaceSpan, no: u32) -> Result<(), Error> {
    if span.chars.to <= no {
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
        rotate,
        rotate_from,
        spaced: spaced || outer.is_some_and(|o| o.spaced),
        anchor: span.anchor,
        pad: [0; 2],
    })
}

/// 開いている要素の `rotate` の、字 `no` の値。
fn rotate_at(o: &OpenSpan, no: u32, numbers: &[f64]) -> Option<f64> {
    let list = o.rotate.of(numbers);
    list.get(at(no.saturating_sub(o.rotate_from))).or(list.last()).map(|&v| bounded(v))
}
