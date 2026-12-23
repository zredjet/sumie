//! 組版の区切り：`text` の全体を、書体 1 つ・文字の種類 1 つ・値の組 1 つの続きに分ける。
//!
//! 字のまとまり（UAX #29）ごとに書体を選び、次のどれかが変わる所で切る（どれも Chrome 159 と照らした）：
//!
//! - 値の組の中身（[`StyleNumbers::alike`]。色のような組版に効かない値では切れない）。まとまりも、ここで必ず切れる
//! - `x`・`y` を書いた字（[`TextChar::placed`](super::input::TextChar::placed)）と、倍率が 1 でない文字の節の頭
//!   （[`TextChar::apart`](super::input::TextChar::apart)）の前。まとまりも切れる（国旗の 2 字も、ZWJ の絵文字の並びも）
//! - 文字の種類（[`super::script`]。全体で 1 度に決める）
//! - 選んだ書体
//! - 小型の大文字を合成するときの、縮める字と縮めない字の境
//!
//! 空白・改行・見えない字では切れない。区切りの中の字は、組む側（H の後半）がひと続きに組む。隣の区切りとは、U+3000 の所だけ関わる
//! （[`TextItem::blanks`]）。

use super::book::{StyleBook, StyleNumbers};
use super::caps::{CasedChar, CasedText, Treat, changes, treat};
use super::input::{CapsVariant, Posture, TextInput, TextRange, TextStyle};
use super::lang::LangTags;
use super::normalize::{NormChar, Normalizer, Ways};
use super::script::{ScriptRun, script_runs};
use super::shaped::marks;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::FaceNo;
use crate::font::fallback::{Font, FontSelector, Missing};
use crate::font::set::FontSet;
use crate::mem::{MVec, Plain};
use crate::unicode::case::CaseLang;
use crate::unicode::cluster::Breaker;
use crate::unicode::{Script, props};

/// 区切り 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextItem {
    /// もとの字（[`TextInput::chars`] の範囲）
    pub(crate) chars: TextRange,
    /// まとまり（[`TextItems::clusters`] の範囲）
    pub(crate) clusters: TextRange,
    pub(crate) face: FaceNo,
    /// 初めの字の値の組の番号
    pub(crate) style: u32,
    /// [`marks`] のビット（合成・縮めた大文字・右から左・2 つの警告）
    pub(crate) marks: u32,
    pub(crate) script: Script,
    /// 大文字に写した字で組む
    pub(crate) upper: bool,
    /// 正規化のあとの字を 1 字ずつ組む（絵の表を持つ書体。合字にすると、絵だけの字形になる）
    pub(crate) single: bool,
    /// 隣の字が、並びの後ろの書体が描く U+3000 か（[`BLANK_BEFORE`]・[`BLANK_AFTER`]）。組む側は、その端に空白（U+0020）の字形を足して組み、
    /// 足した字形だけを捨てる：空白との組で変わった隣の字の送り（Arial の `A` など）は残る（Chrome 159。書体が U+3000 を持たないとき、
    /// 空白の字形で組んでから、U+3000 だけを後ろの書体で描き直すため）
    pub(crate) blanks: u8,
}

impl Plain for TextItem {}

/// [`TextItem::blanks`] のビット：区切りの前・後ろ。
pub(crate) const BLANK_BEFORE: u8 = 1 << 0;
pub(crate) const BLANK_AFTER: u8 = 1 << 1;
/// 全角の空白。
const BLANK: char = '\u{3000}';

/// 字のまとまり 1 つ（始まりは、前のまとまりの終わり。区切りの初めなら、区切りの始まり）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextCluster {
    /// 終わりの次の字の番号
    pub(crate) end: u32,
    /// 基の字が書体にない
    base: bool,
    /// 基の字はあるが、ほかの字がない
    marks: bool,
    pad: [u8; 2],
}

impl Plain for TextCluster {}

impl TextCluster {
    /// 書体に足りないもの。
    pub(crate) fn missing(&self) -> Missing {
        match (self.base, self.marks) {
            (true, _) => Missing::Base,
            (false, true) => Missing::Marks,
            (false, false) => Missing::Nothing,
        }
    }
}

/// 今の字の値の組と、その番号（`None` は、番号の外れた字）。
#[derive(Clone, Copy)]
struct Entered<'i> {
    no: u32,
    found: Option<(&'i TextStyle, StyleNumbers, Font)>,
}

impl Entered<'_> {
    /// 続けて組むか。
    fn goes_on(&self, other: &Entered<'_>) -> bool {
        self.no == other.no
            || match (&self.found, &other.found) {
                (Some((x, a, _)), Some((y, b, _))) => a.alike(x, b, y),
                _ => false,
            }
    }
}

/// 書体が、その `font-variant-caps` の feature を持つかの問い（持てば合成しない）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CapsQuery {
    pub(crate) face: FaceNo,
    pub(crate) script: Script,
    /// 言語の番号（[`StyleNumbers::lang`]。覚えの鍵に使う）と、書体の札
    pub(crate) lang: u32,
    pub(crate) tags: LangTags,
    pub(crate) caps: CapsVariant,
}

/// `text` 1 つ分の区切り。
pub(crate) struct TextItems<'b> {
    pub(crate) items: MVec<'b, TextItem>,
    pub(crate) clusters: MVec<'b, TextCluster>,
    /// 大文字に写した全体（写す値の組がなければ `None`）
    cased: Option<CasedText<'b>>,
}

impl<'b> TextItems<'b> {
    /// 区切る。`has_caps` は、書体がその `font-variant-caps` の feature を持つか（持てば合成しない）。合成しうる字のまとまりごとに呼ぶので、
    /// 答えは呼び手が覚える。
    ///
    /// 手間は字の数に比例する。書体の名前や言語の札の長さには依らない（`book` が文書で 1 度だけ読む。書体を選ぶ手間は、[`FontSelector`] の
    /// 覚えが効く）。
    pub(crate) fn new(
        budget: &'b Budget<'b>,
        input: &TextInput<'_>,
        set: &FontSet,
        selector: &mut FontSelector<'_, '_>,
        book: &mut StyleBook<'_>,
        has_caps: impl FnMut(CapsQuery) -> Result<bool, Error>,
    ) -> Result<TextItems<'b>, Error> {
        let mut scripts: MVec<'b, ScriptRun> = MVec::new(budget);
        script_runs(budget, input.chars, |c| c.c, &mut scripts)?;
        let out =
            TextItems { items: MVec::new(budget), clusters: MVec::new(budget), cased: CasedText::new(budget, input)? };
        let now = Entered { no: 0, found: None };
        let (buffer, last) = (MVec::new(budget), TextRange::default());
        let mut work = Itemizer { budget, input, set, selector, book, has_caps, now, buffer, last, out };
        let mut breaker = Breaker::new();
        // 文字の種類の並びの番号と、次の並びが始まる字
        let mut run = 0usize;
        let edge = |run: usize| scripts.get(run).and_then(|r| usize::try_from(r.end).ok()).unwrap_or(usize::MAX);
        let script = |run: usize| scripts.get(run).map_or(Script::COMMON, |r| r.script);
        // 今のまとまりの始まり
        let mut start = ClusterStart { at: 0, cut: true };
        for (i, c) in input.chars.iter().enumerate() {
            budget.spend(cost::ITEM_CHAR)?;
            let entered = if i > 0 && work.now.no == c.style { work.now } else { work.enter(c.style)? };
            let fresh = c.placed || c.apart || i > 0 && !work.now.goes_on(&entered);
            if fresh {
                breaker = Breaker::new();
            }
            let next_script = i >= edge(run);
            let splits = breaker.next(props(c.c)) || next_script;
            if splits && i > 0 {
                let cut = fresh || next_script;
                work.add_cluster(start, i, (!cut).then_some(c.c), script(run))?;
                start = ClusterStart { at: i, cut };
            }
            if next_script {
                run = run.saturating_add(1);
            }
            work.now = entered;
        }
        if !input.chars.is_empty() {
            work.add_cluster(start, input.chars.len(), None, script(run))?;
        }
        Ok(work.out)
    }

    /// 区切り `item` の字を、書体に合わせて正規化し、`out` の後ろに足す（書体は [`Normalizer::use_face`] でここが替える）。`ways` は、その
    /// 書体の組み方。
    pub(crate) fn normalize(
        &self,
        input: &TextInput<'_>,
        item: &TextItem,
        ways: Ways,
        normalizer: &mut Normalizer<'_, 'b>,
        out: &mut MVec<'_, NormChar>,
    ) -> Result<(), Error> {
        let budget = self.clusters.budget();
        normalizer.use_face(item.face, Ways { thai: ways.thai || item.script.tag() != *b"Thai", ..ways });
        let mut plain: MVec<'b, CasedChar> = MVec::new(budget);
        let mut from = item.chars.from;
        for cluster in item.clusters.of(self.clusters.as_slice()) {
            budget.spend(cost::OP_STEP)?;
            let range = TextRange { from, to: cluster.end };
            from = cluster.end;
            let chars = match self.cased.as_ref().filter(|_| item.upper) {
                Some(cased) => cased.within(range),
                None => {
                    plain.clear();
                    for (source, c) in (range.from..).zip(range.of(input.chars)) {
                        plain.push(CasedChar { c: c.c, source })?;
                    }
                    plain.as_slice()
                }
            };
            normalizer.put_cluster(chars, cluster.missing(), out)?;
        }
        Ok(())
    }
}

/// まとまりの始まり。
#[derive(Clone, Copy)]
struct ClusterStart {
    /// 初めの字の番号
    at: usize,
    /// 前の字と、書体が同じでも続けて組まない（値の組・文字の種類の境と、`placed`・`apart` の字）
    cut: bool,
}

/// 区切りを作る途中。
struct Itemizer<'i, 'x, 'f, 's, 'k, 'b, F> {
    budget: &'b Budget<'b>,
    input: &'x TextInput<'i>,
    set: &'x FontSet,
    selector: &'x mut FontSelector<'f, 's>,
    book: &'x mut StyleBook<'k>,
    has_caps: F,
    /// 足していないまとまりの値の組
    now: Entered<'i>,
    /// まとまりの字
    buffer: MVec<'b, char>,
    /// 最後に足したまとまりの字
    last: TextRange,
    out: TextItems<'b>,
}

impl<'i, F: FnMut(CapsQuery) -> Result<bool, Error>> Itemizer<'i, '_, '_, '_, '_, '_, F> {
    /// 値の組に入る。
    fn enter(&mut self, no: u32) -> Result<Entered<'i>, Error> {
        self.budget.spend(cost::STYLE_ALIKE)?;
        let Some(style) = self.input.style(no) else { return Ok(Entered { no, found: None }) };
        let numbers = self.book.numbers(self.input, self.selector, style)?;
        let font = numbers.font(self.input, self.selector, style)?;
        Ok(Entered { no, found: Some((style, numbers, font)) })
    }

    /// まとまり `start.at..to` の書体を選び、前の区切りに続けるか、新しい区切りにする。`next` は、続けて組みうる次の字。
    fn add_cluster(&mut self, start: ClusterStart, to: usize, next: Option<char>, script: Script) -> Result<(), Error> {
        let budget = self.budget;
        budget.spend(cost::ITEM)?;
        let chars = self.input.chars.get(start.at..to).unwrap_or(&[]);
        // 番号の外れた字（入力の誤り）は、区切りに入れない
        let Some((first, (style, numbers, font))) = chars.first().zip(self.now.found) else { return Ok(()) };
        self.buffer.clear();
        let mut found = if COMPLEX.contains(&script) { marks::WARN_COMPLEX } else { 0 };
        if CURSIVE.contains(&script) {
            found |= marks::CURSIVE;
        }
        for (k, c) in chars.iter().enumerate() {
            let p = props(c.c);
            let next = k.checked_add(1).and_then(|k| chars.get(k)).map(|n| n.c);
            if p.rtl() {
                found |= marks::LATER_BIDI;
            }
            if in_color(c.c, p.pictographic(), next) {
                found |= marks::WARN_EMOJI;
            }
            self.buffer.push(c.c)?;
        }
        let mut pick = self.selector.pick(&font, self.buffer.as_slice())?;
        let mut how = Treat { upper: false, small: false };
        let synthetic = style.synth_caps && !matches!(style.caps, CapsVariant::Normal | CapsVariant::TitlingCaps);
        let number = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let range = TextRange { from: number(start.at)?, to: number(to)? };
        // 結合の記号は基の字の扱いに従う。続けて組む並びの頭の記号は、後ろの初めの、記号でない字に従い、なければ、そのままの大きさ
        let is_mark = |c: char| props(c).ccc() != 0;
        let lead = if start.cut && is_mark(first.c) {
            chars.iter().map(|c| c.c).find(|&c| !is_mark(c)).or(next)
        } else {
            Some(first.c)
        };
        let asked = CapsQuery { face: pick.face, script, lang: numbers.lang, tags: numbers.tags, caps: style.caps };
        if let Some(lead) = lead.filter(|_| synthetic)
            && !(self.has_caps)(asked)?
        {
            how = treat(style.caps, changes(lead, CaseLang::of(self.input.lang(style))));
            if let Some(cased) = self.out.cased.as_ref().filter(|_| how.upper) {
                self.buffer.clear();
                for c in cased.within(range) {
                    self.buffer.push(c.c)?;
                }
                pick = self.selector.pick(&font, self.buffer.as_slice())?;
            }
        }
        if how.small {
            found |= marks::SMALL;
        }
        let at = number(self.out.clusters.len())?;
        let end = at.checked_add(1).ok_or_else(|| budget.too_large())?;
        self.out.clusters.push(TextCluster {
            end: range.to,
            base: pick.missing == Missing::Base,
            marks: pick.missing == Missing::Marks,
            pad: [0; 2],
        })?;
        let last = core::mem::replace(&mut self.last, range);
        let mut blanks = 0;
        if !start.cut
            && let Some(item) = self.out.items.last().copied()
            && item.upper == how.upper
            && (item.marks & marks::SMALL != 0) == how.small
        {
            let goes_on = item.face == pick.face;
            let after = first.c == BLANK && !goes_on && self.comes_first(item.face, pick.face, last, &font)?;
            let blank_before =
                start.at.checked_sub(1).and_then(|k| self.input.chars.get(k)).is_some_and(|c| c.c == BLANK);
            if blank_before && !goes_on && self.comes_first(pick.face, item.face, range, &font)? {
                blanks = BLANK_BEFORE;
            }
            if let Some(item) = self.out.items.last_mut() {
                if goes_on {
                    (item.chars.to, item.clusters.to) = (range.to, end);
                    item.marks |= found;
                    return Ok(());
                }
                item.blanks |= if after { BLANK_AFTER } else { 0 };
            }
        }
        if let Some(face) = self.selector.style(pick.face, &font) {
            if style.synth_weight && style.weight > BOLD_ABOVE && !face.bold && !face.reached {
                found |= marks::EMBOLDEN;
            }
            let leans = match style.posture {
                Posture::Normal => false,
                Posture::Italic => true,
                Posture::Oblique => style.angle != 0.0,
            };
            if style.synth_style && leans && !face.sloped && !face.slants {
                found |= marks::SLANT;
            }
        }
        self.out.items.push(TextItem {
            chars: range,
            clusters: TextRange { from: at, to: end },
            face: pick.face,
            style: first.style,
            marks: found,
            script,
            upper: how.upper,
            single: self.set.record(pick.face).is_some_and(|r| r.metrics.pictures),
            blanks,
        })
    }

    /// `cluster` を描く書体 `face` が、隣の U+3000 を描く書体 `blank` より、並びの前にあるか：主な書体は初めに来る。ほかは、`blank` が
    /// `cluster` の字を全部持てば、前にある（後ろなら `blank` が描いている）。どちらでもない形（2 番目からの書体どうしで、`blank` が字を
    /// 持たない）は分からないので、後ろとみる。
    fn comes_first(&self, face: FaceNo, blank: FaceNo, cluster: TextRange, font: &Font) -> Result<bool, Error> {
        if face == font.main {
            return Ok(true);
        }
        for c in cluster.of(self.input.chars) {
            if !self.set.has(self.budget, blank, c.c)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// 太字を合成しはじめる太さ（これを超える太さを求めたとき。Chrome と同じ）。
const BOLD_ABOVE: f64 = 500.0;

/// 字の並べ替えか、字の並びに応じた形の替えが要る文字の種類（v1 では並べ替えずに描いて警告する。ADR-14 (5)）。`hb-shape` 15.2.0 が、左から
/// 右の文で字を並べ替えたもの 36 と、子音の結びの形だけが要るテルグ文字・カンナダ文字。
#[rustfmt::skip]
pub(crate) static COMPLEX: [Script; 38] = Script::all_named(&[
    *b"Deva", *b"Beng", *b"Guru", *b"Gujr", *b"Orya", *b"Taml", *b"Telu", *b"Knda", *b"Mlym", *b"Sinh", *b"Tibt", *b"Mymr", *b"Khmr",
    *b"Bugi", *b"Bali", *b"Sund", *b"Lepc", *b"Cham", *b"Lana", *b"Java", *b"Mtei", *b"Kthi", *b"Cakm", *b"Shrd", *b"Takr", *b"Gran",
    *b"Sidd", *b"Sind", *b"Tirh", *b"Ahom", *b"Marc", *b"Newa", *b"Dogr", *b"Maka", *b"Nand", *b"Diak", *b"Kawi", *b"Tutg",
]);

/// 字がつながる文字の種類（[`marks::CURSIVE`]。Chrome 159 で、173 種類に字の間を入れて読んだ）。
pub(crate) static CURSIVE: [Script; 7] =
    Script::all_named(&[*b"Arab", *b"Syrc", *b"Mong", *b"Phag", *b"Nkoo", *b"Mand", *b"Rohg"]);

/// 色の絵で描かれるはずの字か（警告だけに使う）：国旗の字、U+1F000 から先の絵文字、U+FE0F の付いた字、はじめから絵で描く決まりの、
/// それより前の字（emoji-data.txt 18.0.0 の Emoji_Presentation）。U+FE0E の付いた字は、白黒の字。
pub(crate) fn in_color(c: char, pictographic: bool, next: Option<char>) -> bool {
    match next {
        Some('\u{fe0e}') => return false,
        Some('\u{fe0f}') => return pictographic || matches!(c, '0'..='9' | '#' | '*'),
        _ => {}
    }
    matches!(c, '\u{1f1e6}'..='\u{1f1ff}')
        || (pictographic
            && (c >= '\u{1f000}'
                || matches!(
                    c,
                    '\u{231a}' | '\u{231b}' | '\u{23e9}'..='\u{23ec}' | '\u{23f0}' | '\u{23f3}'
                        | '\u{25fd}' | '\u{25fe}' | '\u{2614}' | '\u{2615}' | '\u{2648}'..='\u{2653}'
                        | '\u{267f}' | '\u{2693}' | '\u{26a1}' | '\u{26aa}' | '\u{26ab}' | '\u{26bd}'
                        | '\u{26be}' | '\u{26c4}' | '\u{26c5}' | '\u{26ce}' | '\u{26d4}' | '\u{26ea}'
                        | '\u{26f2}' | '\u{26f3}' | '\u{26f5}' | '\u{26fa}' | '\u{26fd}' | '\u{2705}'
                        | '\u{270a}' | '\u{270b}' | '\u{2728}' | '\u{274c}' | '\u{274e}'
                        | '\u{2753}'..='\u{2755}' | '\u{2757}' | '\u{2795}'..='\u{2797}' | '\u{27b0}'
                        | '\u{27bf}' | '\u{2b1b}' | '\u{2b1c}' | '\u{2b50}' | '\u{2b55}'
                )))
}

#[cfg(test)]
mod tests;
