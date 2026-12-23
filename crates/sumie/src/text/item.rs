//! 組版の区切り：`text` の全体を、書体 1 つ・文字の種類 1 つ・値の組 1 つの続きに分ける。
//!
//! 字のまとまり（UAX #29）ごとに書体を選び、次のどれかが変わる所で切る（どれも Chrome 159 と照らした）：
//!
//! - 値の組の中身（[`TextInput::alike`]。色のような組版に効かない値では切れない）。まとまりも、ここで必ず切れる
//! - [`TextChar::placed`](super::input::TextChar::placed) の字（`x`・`y` を書いた字など）の前。まとまりも切れる（国旗の 2 字も、ZWJ の
//!   絵文字の並びも。記号に書いた `x`・`y` は、立てる側が数えない）
//! - 文字の種類（[`super::script`]。全体で 1 度に決める）
//! - 選んだ書体
//! - 小型の大文字を合成するときの、縮める字と縮めない字の境
//!
//! 空白・改行・見えない字では切れない。区切りの中の字は、組む側（H の後半）がひと続きに組む。

use super::caps::{CasedChar, CasedText, Treat, changes, treat};
use super::input::{CapsVariant, Posture, TextInput, TextRange, TextStyle};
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
    pub(crate) pad: u8,
}

impl Plain for TextItem {}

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

/// 解いた書体の指定の覚え（値の組の番号ごと。値の組が交互に来る文で、同じ名前の並びを何度も解かない）。
struct FontMemo {
    slots: [Option<(u32, Font)>; FONT_MEMO],
    next: usize,
}

/// [`FontMemo`] の数。
const FONT_MEMO: usize = 4;

impl FontMemo {
    fn get(
        &mut self,
        budget: &Budget<'_>,
        input: &TextInput<'_>,
        selector: &mut FontSelector<'_, '_>,
        no: u32,
        style: &TextStyle,
    ) -> Result<Font, Error> {
        if let Some((_, font)) = self.slots.iter().flatten().find(|(k, _)| *k == no) {
            return Ok(*font);
        }
        let font = selector.font(&input.spec(budget, style)?)?;
        if let Some(slot) = self.slots.get_mut(self.next) {
            *slot = Some((no, font));
        }
        self.next = self.next.saturating_add(1) % FONT_MEMO;
        Ok(font)
    }
}

/// `text` 1 つ分の区切り。
pub(crate) struct TextItems<'b> {
    pub(crate) items: MVec<'b, TextItem>,
    pub(crate) clusters: MVec<'b, TextCluster>,
    /// 大文字に写した全体（写す値の組がなければ `None`）
    cased: Option<CasedText<'b>>,
}

impl<'b> TextItems<'b> {
    /// 区切る。`has_caps(書体, 文字の種類, 値の組の番号)` は、書体がその `font-variant-caps` の feature を持つか（持てば合成しない）。
    /// 合成しうる字のまとまりごとに呼ぶので、答えは呼び手が覚える。
    ///
    /// 手間は字の数に比例する（書体を選ぶ手間は、[`FontSelector`] の覚えが効く）。
    pub(crate) fn new(
        budget: &'b Budget<'b>,
        input: &TextInput<'_>,
        set: &FontSet,
        selector: &mut FontSelector<'_, '_>,
        has_caps: impl FnMut(FaceNo, Script, u32) -> Result<bool, Error>,
    ) -> Result<TextItems<'b>, Error> {
        let mut scripts: MVec<'b, ScriptRun> = MVec::new(budget);
        script_runs(budget, input.chars, |c| c.c, &mut scripts)?;
        let out =
            TextItems { items: MVec::new(budget), clusters: MVec::new(budget), cased: CasedText::new(budget, input)? };
        let fonts = FontMemo { slots: [None; FONT_MEMO], next: 0 };
        let mut work = Itemizer { budget, input, set, selector, has_caps, fonts, buffer: MVec::new(budget), out };
        let mut breaker = Breaker::new();
        // 文字の種類の並びの番号と、次の並びが始まる字
        let mut run = 0usize;
        let edge = |run: usize| scripts.get(run).and_then(|r| usize::try_from(r.end).ok()).unwrap_or(usize::MAX);
        let script = |run: usize| scripts.get(run).map_or(Script::COMMON, |r| r.script);
        // 今のまとまりの始まり
        let mut start = ClusterStart { at: 0, cut: true, apart: true };
        let mut before = None::<u32>;
        for (i, c) in input.chars.iter().enumerate() {
            budget.spend(cost::ITEM_CHAR)?;
            let same = match before {
                None => true,
                Some(b) => input.alike(budget, b, c.style)?,
            };
            before = Some(c.style);
            let apart = !same || c.placed;
            if apart {
                breaker = Breaker::new();
            }
            let next_script = i >= edge(run);
            let splits = breaker.next(props(c.c)) || next_script;
            if splits && i > 0 {
                work.add_cluster(start, i, script(run))?;
                start = ClusterStart { at: i, cut: apart || next_script, apart };
            }
            if next_script {
                run = run.saturating_add(1);
            }
        }
        if !input.chars.is_empty() {
            work.add_cluster(start, input.chars.len(), script(run))?;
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
    /// ここで区切りを切る
    cut: bool,
    /// 前の字とのつながりがない（値の組の続きの頭か、`placed` の字）
    apart: bool,
}

/// 区切りを作る途中。
struct Itemizer<'i, 'x, 'f, 's, 'b, F> {
    budget: &'b Budget<'b>,
    input: &'x TextInput<'i>,
    set: &'x FontSet,
    selector: &'x mut FontSelector<'f, 's>,
    has_caps: F,
    fonts: FontMemo,
    /// まとまりの字
    buffer: MVec<'b, char>,
    out: TextItems<'b>,
}

impl<F: FnMut(FaceNo, Script, u32) -> Result<bool, Error>> Itemizer<'_, '_, '_, '_, '_, F> {
    /// まとまり `start.at..to` の書体を選び、前の区切りに続けるか、新しい区切りにする。
    fn add_cluster(&mut self, start: ClusterStart, to: usize, script: Script) -> Result<(), Error> {
        let budget = self.budget;
        budget.spend(cost::ITEM)?;
        let chars = self.input.chars.get(start.at..to).unwrap_or(&[]);
        // 番号の外れた字（入力の誤り）は、区切りに入れない
        let Some((first, style)) = chars.first().and_then(|c| Some((c, self.input.style(c.style)?))) else {
            return Ok(());
        };
        let font = self.fonts.get(budget, self.input, self.selector, first.style, style)?;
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
        // 結合の記号は基の字の扱いに従う。前の字とのつながりがなければ、そのままの大きさ
        let alone = start.apart && props(first.c).ccc() != 0;
        if synthetic && !alone && !(self.has_caps)(pick.face, script, first.style)? {
            how = treat(style.caps, changes(first.c, CaseLang::of(self.input.lang(style))));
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
        if !start.cut
            && let Some(item) = self.out.items.last_mut()
            && item.face == pick.face
            && item.upper == how.upper
            && (item.marks & marks::SMALL != 0) == how.small
        {
            (item.chars.to, item.clusters.to) = (range.to, end);
            item.marks |= found;
            return Ok(());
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
            pad: 0,
        })
    }
}

/// 太字を合成しはじめる太さ（これを超える太さを求めたとき。Chrome と同じ）。
const BOLD_ABOVE: f64 = 500.0;

/// 字の並べ替えか、字の並びに応じた形の替えが要る文字の種類（v1 では並べ替えずに描いて警告する。ADR-14 (5)）。`hb-shape` 15.2.0 が、左から
/// 右の文で字を並べ替えたもの 36 と、子音の結びの形だけが要るテルグ文字・カンナダ文字。
#[rustfmt::skip]
static COMPLEX: [Script; 38] = Script::all_named(&[
    *b"Deva", *b"Beng", *b"Guru", *b"Gujr", *b"Orya", *b"Taml", *b"Telu", *b"Knda", *b"Mlym", *b"Sinh", *b"Tibt", *b"Mymr", *b"Khmr",
    *b"Bugi", *b"Bali", *b"Sund", *b"Lepc", *b"Cham", *b"Lana", *b"Java", *b"Mtei", *b"Kthi", *b"Cakm", *b"Shrd", *b"Takr", *b"Gran",
    *b"Sidd", *b"Sind", *b"Tirh", *b"Ahom", *b"Marc", *b"Newa", *b"Dogr", *b"Maka", *b"Nand", *b"Diak", *b"Kawi", *b"Tutg",
]);

/// 字がつながる文字の種類（[`marks::CURSIVE`]。Chrome 159 で、173 種類に字の間を入れて読んだ）。
static CURSIVE: [Script; 7] =
    Script::all_named(&[*b"Arab", *b"Syrc", *b"Mong", *b"Phag", *b"Nkoo", *b"Mand", *b"Rohg"]);

/// 色の絵で描かれるはずの字か（警告だけに使う）：国旗の字、U+1F000 から先の絵文字、U+FE0F の付いた字、はじめから絵で描く決まりの、
/// それより前の字（emoji-data.txt 18.0.0 の Emoji_Presentation）。U+FE0E の付いた字は、白黒の字。
fn in_color(c: char, pictographic: bool, next: Option<char>) -> bool {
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
