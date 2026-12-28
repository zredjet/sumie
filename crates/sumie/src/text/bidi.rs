//! `text` 1 つの、字ごとの双方向の段と、`unicode-bidi` の付いた要素の境（FR-TX-11。Chrome 159 の実測）。計算そのもの（UAX #9）は
//! [`crate::unicode::bidi`]。ここは、要素の値を双方向の制御の字にして差し込んだ並びを作り、答えを字に戻す。差し込んだ字は、組版の入力には
//! 入らない（字の番号は変わらない）。
//!
//! - 段落は `text` 全体で 1 つ。向きは `text` の `direction`（`unicode-bidi: plaintext` なら、囲みの外の初めの強い字）。字で書いた段落の区切り
//!   （U+2029・U+0085）では切る。開いていた囲み・埋め込み・上書きは、そこで全部終わり（塊の囲みも）、次の塊か要素の始まりまで開き直さない。
//!   改行（U+000A・`&#13;`）は空白とみる
//! - `x`・`y` の当たった字（[`TextChar::placed`]。文の頭の字は数えない）の前で塊に分け、2 つ以上あれば、どの塊も `text` の `direction` の囲みで
//!   包む。要素の囲みと上書きは、塊の終わりで閉じて、次の頭で開き直す。次の塊の頭の字から始まる要素は、前の塊の終わりでも 1 度開いて閉じる
//! - 要素の値と制御の字は、CSS Writing Modes 4 §2.4.3 の表のとおり。`text` に書いた `embed`・`isolate` は効かず、`bidi-override`・
//!   `isolate-override` は、段落（塊が 2 つ以上なら塊ごと）の中の上書きになる
//! - [`MAX_DEPTH`] より深く入れ子になった要素の制御の字は差し込まない：段の上限を超えて、どれも効かない。塊ごとに開き直す数が、ここで
//!   頭打ちになる
//! - 見た目の順（[`crate::unicode::bidi::visual_order`]）には、差し込んだ囲みの字も要る：落とすと、隣り合う 2 つの囲みの順が入れ替わる。
//!   だから、その前に置く字と段を [`BidiMark`] で返す

use super::input::{Seam, TextChar};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::unicode::bidi::{Base, MAX_DEPTH, levels};
use crate::unicode::{Bidi, props};

/// `unicode-bidi`。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BidiWay {
    Normal = 0,
    Embed = 1,
    Isolate = 2,
    Override = 3,
    IsolateOverride = 4,
    Plaintext = 5,
}

impl Plain for BidiWay {}

impl BidiWay {
    /// 値の番号（`TextValues::bidi`）から。
    pub(crate) fn of(no: u8) -> BidiWay {
        match no {
            1 => BidiWay::Embed,
            2 => BidiWay::Isolate,
            3 => BidiWay::Override,
            4 => BidiWay::IsolateOverride,
            5 => BidiWay::Plaintext,
            _ => BidiWay::Normal,
        }
    }

    /// 要素の始めと終わりに差し込む字（使わない所は None）。
    fn controls(self, rtl: bool) -> ([Option<char>; 2], [Option<char>; 2]) {
        let pick = |ltr, by_rtl| Some(if rtl { by_rtl } else { ltr });
        match self {
            BidiWay::Normal => ([None; 2], [None; 2]),
            BidiWay::Embed => ([pick(LRE, RLE), None], [Some(PDF), None]),
            BidiWay::Isolate => ([pick(LRI, RLI), None], [Some(PDI), None]),
            BidiWay::Override => ([pick(LRO, RLO), None], [Some(PDF), None]),
            BidiWay::IsolateOverride => ([Some(FSI), pick(LRO, RLO)], [Some(PDF), Some(PDI)]),
            BidiWay::Plaintext => ([Some(FSI), None], [Some(PDI), None]),
        }
    }

    /// 要素の始まりと終わりの切れ目。
    fn seam(self) -> Seam {
        match self {
            BidiWay::Normal => Seam::None,
            BidiWay::Embed | BidiWay::Override => Seam::Shaping,
            BidiWay::Isolate | BidiWay::IsolateOverride | BidiWay::Plaintext => Seam::Joining,
        }
    }
}

const LRE: char = '\u{202a}';
const RLE: char = '\u{202b}';
const PDF: char = '\u{202c}';
const LRO: char = '\u{202d}';
const RLO: char = '\u{202e}';
const LRI: char = '\u{2066}';
const RLI: char = '\u{2067}';
const FSI: char = '\u{2068}';
const PDI: char = '\u{2069}';

/// 親がない印（[`BidiSpan::parent`]）。
pub(crate) const NO_PARENT: u32 = u32::MAX;

/// `unicode-bidi` が `normal` でない、箱のある要素（`text` のほか）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BidiSpan {
    /// 中の字（空の要素では `from == to`）
    pub(crate) from: u32,
    pub(crate) to: u32,
    /// 中に入っている、いちばん近い [`BidiSpan`] の番号（なければ [`NO_PARENT`]）。空の要素と、同じ範囲の要素の開け閉めの順が、これで決まる
    pub(crate) parent: u32,
    pub(crate) way: BidiWay,
    /// 要素の `direction`
    pub(crate) rtl: bool,
    pub(crate) pad: [u8; 2],
}

impl Plain for BidiSpan {}

/// `text` 1 つの、双方向の値。
#[derive(Debug, Clone, Copy)]
pub(crate) struct BidiInput<'a> {
    /// 行きがけの順
    pub(crate) spans: &'a [BidiSpan],
    /// `text` の `direction` と `unicode-bidi`
    pub(crate) rtl: bool,
    pub(crate) way: BidiWay,
}

impl BidiInput<'_> {
    /// `text` 自身の上書き。
    fn forced(&self) -> bool {
        matches!(self.way, BidiWay::Override | BidiWay::IsolateOverride)
    }

    /// 双方向の値があるか（[`TextInput::directed`](super::input::TextInput::directed)。`text` に書いた `embed`・`isolate`・`plaintext` は数えない）。
    pub(crate) fn directed(&self) -> bool {
        self.rtl || self.forced() || !self.spans.is_empty()
    }
}

/// 差し込んだ囲みの字（LRI・RLI・FSI・PDI）の、前に置く字の番号（文の終わりなら字の数）と段。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BidiMark {
    pub(crate) at: u32,
    pub(crate) level: u8,
    pub(crate) pad: [u8; 3],
}

impl Plain for BidiMark {}

/// `chars`（`placed` は決まっている。`level` は 0、`seam` は [`Seam::None`]）の段と切れ目を決め、差し込んだ囲みの字を、もとの順に返す。右から左の字も
/// 双方向の値もない文では、何も書かない。
pub(crate) fn settle_levels<'b>(
    budget: &'b Budget<'b>,
    input: &BidiInput<'_>,
    chars: &mut [TextChar],
) -> Result<MVec<'b, BidiMark>, Error> {
    if chars.len() >= INSERTED as usize {
        return Err(budget.too_large());
    }
    let (mut plain, mut chunked) = (!input.directed(), false);
    for (i, c) in chars.iter().enumerate() {
        budget.spend(cost::BIDI_CLASS)?;
        plain = plain && !turns_levels(props(c.c).bidi());
        chunked = chunked || i != 0 && c.placed;
    }
    let mut weave = Weave {
        budget,
        input,
        chunked,
        forced: input.forced(),
        open: MVec::new(budget),
        next: 0,
        text: MVec::new(budget),
        from: MVec::new(budget),
        levels: MVec::new(budget),
        marks: MVec::new(budget),
    };
    if plain {
        return Ok(weave.marks);
    }
    weave.start_line()?;
    for (i, span) in (0u32..).zip(input.spans) {
        weave.close_until(chars, span.parent)?;
        weave.walk_to(chars, span.from)?;
        weave.open(chars, i, span)?;
    }
    weave.close_until(chars, NO_PARENT)?;
    weave.walk_to(chars, INSERTED)?;
    weave.end_line()?;
    weave.write_levels(chars)?;
    Ok(weave.marks)
}

/// 左から右の段落で、段が 0 でない字を作る字か。
fn turns_levels(b: Bidi) -> bool {
    matches!(
        b,
        Bidi::R
            | Bidi::Al
            | Bidi::An
            | Bidi::Lre
            | Bidi::Rle
            | Bidi::Lro
            | Bidi::Rlo
            | Bidi::Lri
            | Bidi::Rli
            | Bidi::Fsi
    )
}

/// 差し込んだ囲みの字の印（[`Weave::from`]。下のビットは、次の字の番号）。
const INSERTED: u32 = 1 << 31;
/// 差し込んだ、段の要らない字（X9 で除く字）。
const DROPPED: u32 = u32::MAX;

/// 制御の字を差し込みながら、段落 1 つずつの段を決める。
struct Weave<'a, 'b> {
    budget: &'b Budget<'b>,
    input: &'a BidiInput<'a>,
    /// 塊が 2 つ以上あるか
    chunked: bool,
    /// `text` が上書きか
    forced: bool,
    /// 開いている要素の番号
    open: MVec<'b, u32>,
    /// 次の字
    next: u32,
    /// いまの段落の、制御の字を差し込んだ並びと、もとの字の番号（差し込んだ字は [`INSERTED`] か [`DROPPED`]）
    text: MVec<'b, char>,
    from: MVec<'b, u32>,
    levels: MVec<'b, u8>,
    marks: MVec<'b, BidiMark>,
}

impl Weave<'_, '_> {
    fn put(&mut self, controls: [Option<char>; 2]) -> Result<(), Error> {
        for c in controls.into_iter().flatten() {
            self.budget.spend(cost::BIDI_WEAVE)?;
            self.text.push(c)?;
            self.from.push(if matches!(c, LRI | RLI | FSI | PDI) { INSERTED | self.next } else { DROPPED })?;
        }
        Ok(())
    }

    /// `depth` 番目に開いた要素の、始めと終わりの字。
    fn edges(&self, depth: usize) -> ([Option<char>; 2], [Option<char>; 2]) {
        let span = self.open.get(depth).filter(|_| depth < usize::from(MAX_DEPTH));
        let span = span.and_then(|&i| self.input.spans.get(i as usize));
        span.map_or(([None; 2], [None; 2]), |s| s.way.controls(s.rtl))
    }

    /// 開いている要素のうち、制御の字を差し込んだものの数。
    fn depth(&self) -> usize {
        self.open.len().min(usize::from(MAX_DEPTH))
    }

    /// 塊か段落の始め：塊の囲み・`text` の上書き・開いている要素を、外から開く。
    fn start_line(&mut self) -> Result<(), Error> {
        if self.chunked {
            self.put(BidiWay::Isolate.controls(self.input.rtl).0)?;
        }
        if self.forced {
            self.put(BidiWay::Override.controls(self.input.rtl).0)?;
        }
        for k in 0..self.depth() {
            self.put(self.edges(k).0)?;
        }
        Ok(())
    }

    /// 塊か段落の終わり：同じものを、中から閉じる。
    fn end_line(&mut self) -> Result<(), Error> {
        for k in (0..self.depth()).rev() {
            self.put(self.edges(k).1)?;
        }
        if self.forced {
            self.put(BidiWay::Override.controls(self.input.rtl).1)?;
        }
        if self.chunked {
            self.put(BidiWay::Isolate.controls(self.input.rtl).1)?;
        }
        Ok(())
    }

    /// 字 `to` の前まで進む。
    fn walk_to(&mut self, chars: &mut [TextChar], to: u32) -> Result<(), Error> {
        while self.next < to {
            let Some(&c) = chars.get(self.next as usize) else { break };
            self.budget.spend(cost::BIDI_WEAVE)?;
            if self.next != 0 && c.placed {
                self.end_line()?;
                self.start_line()?;
            }
            let ends = props(c.c).bidi() == Bidi::B && !matches!(c.c, '\n' | '\r');
            self.text.push(if matches!(c.c, '\n' | '\r') { ' ' } else { c.c })?;
            self.from.push(self.next)?;
            self.next = self.next.saturating_add(1);
            if ends {
                // 開き直さない。このあと差し込む終わりの字は、相手がなければ効かない
                self.write_levels(chars)?;
            }
        }
        Ok(())
    }

    /// 要素 `i` を開く（親の中の、次の字の前）。
    fn open(&mut self, chars: &mut [TextChar], i: u32, span: &BidiSpan) -> Result<(), Error> {
        self.budget.spend(cost::BIDI_WEAVE)?;
        self.sew(chars, span.way);
        self.open.push(i)?;
        self.put(self.edges(self.open.len().saturating_sub(1)).0)
    }

    /// いちばん内側が `parent` になるまで、中の字の終わりまで進んで閉じる。
    fn close_until(&mut self, chars: &mut [TextChar], parent: u32) -> Result<(), Error> {
        while let Some(&top) = self.open.last().filter(|&&top| top != parent) {
            self.budget.spend(cost::BIDI_WEAVE)?;
            if let Some(&span) = self.input.spans.get(top as usize) {
                self.walk_to(chars, span.to)?;
                self.sew(chars, span.way);
            }
            self.put(self.edges(self.open.len().saturating_sub(1)).1)?;
            self.open.pop();
        }
        Ok(())
    }

    /// 次の字の前に、要素の境の切れ目を付ける（強い方が残る）。
    fn sew(&self, chars: &mut [TextChar], way: BidiWay) {
        if let Some(c) = chars.get_mut(self.next as usize)
            && c.seam != Seam::Joining
        {
            c.seam = way.seam();
        }
    }

    /// 集めた段落 1 つの段を決めて、字と差し込んだ囲みの字に戻す。
    fn write_levels(&mut self, chars: &mut [TextChar]) -> Result<(), Error> {
        let base = match (self.input.way, self.input.rtl) {
            (BidiWay::Plaintext, _) => Base::Auto,
            (_, false) => Base::Ltr,
            (_, true) => Base::Rtl,
        };
        levels(self.budget, self.text.as_slice(), base, &mut self.levels)?;
        for (&from, &level) in self.from.as_slice().iter().zip(self.levels.as_slice()) {
            self.budget.spend(cost::BIDI_WEAVE)?;
            if from == DROPPED {
                continue;
            }
            if from & INSERTED != 0 {
                self.marks.push(BidiMark { at: from & !INSERTED, level, pad: [0; 3] })?;
            } else if let Some(c) = chars.get_mut(from as usize) {
                c.level = level;
            }
        }
        self.text.clear();
        self.from.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
