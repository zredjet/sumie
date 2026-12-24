//! 小型の大文字を合成する字の写し：どの字を大文字にし、どの字を縮めるか。
//!
//! 書体が小型の大文字の feature（`smcp` など）を持たないときに使う。何を持つか（[`CapsWay`]）を書体の表から答えるのは、組む側（`text::shape`）。
//!
//! - 縮めるかは、大文字にすると変わる字か（[`changes`]）で決まる（[`treat`]。Chrome 159 の実測）
//! - 大文字への写しは [`crate::unicode::case::upper`]。言語がギリシャ語（`el`）の字だけ、アクセントを落とす（[`Greek`]）
//!
//! ギリシャ語の写しは Unicode のデータになく、版に入る（determinism.md §8.1）。Chrome 159 で、字ごとに幅の違う書体を使って読んだ：
//!
//! - アクセント・気息記号・長音と短音の記号を落とし、分音記号を残し、下付きのイオタは Ι にする
//! - アクセントのある母音のすぐ後ろの ι・υ には、分音記号を足す（`άυλος` → `ΑΫΛΟΣ`。もう分音記号を持つ ι・υ の後ろには足さない）。
//!   分音記号が重なれば 1 つにする
//! - 前後に字のない 1 字だけの ή は、アクセントを残す（`ή` → `Ή`。「または」の意味の語を、冠詞の `η` と見分けるため）
//! - `text` の全体をこう写して字の数が変わるなら、上の 2 つ（前後の字を見る写し）はどこでも当てず、1 字ずつ写す。下付きのイオタや、
//!   分けて書いたアクセントが 1 つでもあれば、こうなる（Chrome と同じ）

use super::input::{CapsVariant, TextChar, TextInput, TextRange, TextStyle};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::unicode::case::{CaseLang, upper};
use crate::unicode::norm::{compose, decompose};
use crate::unicode::{Category, Script, props};

/// `font-variant-caps` の値を、書体のどの feature で描くか（Chrome 159 で、feature の組 64 通り × 値 6 つを、自作の書体で読んだ）。
///
/// | 値 | 自分の feature | 代わり | どちらもない |
/// |---|---|---|---|
/// | `small-caps` | `smcp` | — | 合成 |
/// | `all-small-caps` | `smcp`・`c2sc` の両方 | — | 合成 |
/// | `petite-caps` | `pcap` | `smcp` | 合成 |
/// | `all-petite-caps` | `pcap`・`c2pc` の両方 | `smcp`・`c2sc` の両方 | 合成 |
/// | `unicase` | `unic` | `smcp` | 合成 |
///
/// 持つかの見方は [`CapsQuery`](super::item::CapsQuery)。`normal` は何も当てず、`titling-caps` は `titl` を当てる（なければ素のまま）。どちらも [`CapsWay::Own`] とみる。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CapsWay {
    /// 自分の feature を、全部の字に当てる
    Own,
    /// 代わりの feature を当てる。字は写さず縮めないが、大文字にすると変わる字と変わらない字の境で切れる
    /// （`font-synthesis-small-caps: none` なら切れない）
    Borrowed,
    /// feature を当てない。大文字に写して縮める（`font-synthesis-small-caps: none` なら、素のまま）
    Synthetic,
}

impl Plain for CapsWay {}

/// 合成するときの、字の扱い。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Treat {
    /// 大文字に写す
    pub(crate) upper: bool,
    /// 縮めて描く
    pub(crate) small: bool,
}

impl Treat {
    /// 描き方が `way` の書体での、値 `caps` のまとまりの扱い。`changes` は、大文字にすると変わる字か（描き方が分かれない値なら `None`）。
    pub(crate) fn of(way: CapsWay, caps: CapsVariant, changes: Option<bool>) -> Treat {
        match changes.filter(|_| way == CapsWay::Synthetic) {
            Some(changes) => treat(caps, changes),
            None => Treat { upper: false, small: false },
        }
    }
}

/// 大文字にすると変わる字か。
pub(crate) fn changes(c: char, lang: CaseLang) -> bool {
    upper(c, lang).changed(c)
}

/// `font-variant-caps` の値と、大文字にすると変わる字か（まとまりの最初の字で決め、結合の記号は基の字に従う）から、字の扱いを決める。
pub(crate) fn treat(caps: CapsVariant, changes: bool) -> Treat {
    match caps {
        CapsVariant::Normal | CapsVariant::TitlingCaps => Treat { upper: false, small: false },
        CapsVariant::SmallCaps | CapsVariant::PetiteCaps => Treat { upper: changes, small: changes },
        CapsVariant::AllSmallCaps | CapsVariant::AllPetiteCaps => Treat { upper: changes, small: true },
        CapsVariant::Unicase => Treat { upper: false, small: !changes },
    }
}

/// 値の組が、合成するときに字を大文字に写しうるか。
fn uppercases(s: &TextStyle) -> bool {
    s.synth_caps && treat(s.caps, true).upper
}

/// 言語の札がギリシャ語か（`el`。大文字と小文字、`-` と `_` は区別しない。`grc`・`ell` は当たらない）。
fn is_greek(lang: &[u8]) -> bool {
    matches!(lang, [b'e' | b'E', b'l' | b'L'] | [b'e' | b'E', b'l' | b'L', b'-' | b'_', ..])
}

/// 写したあとの字 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CasedChar {
    pub(crate) c: char,
    /// もとの字（[`TextInput::chars`] の番号）
    pub(crate) source: u32,
}

impl Plain for CasedChar {}

/// `text` の全体を写したもの。大文字に写しうる値の組の字は、どれも写す。どのまとまりで使うかは、まとまりの最初の字で決める（[`treat`]）。
pub(crate) struct CasedText<'b> {
    chars: MVec<'b, CasedChar>,
    /// もとの字ごとの、`chars` の中の始まり（終わりは次の字の始まり。もとの字の数 + 1 個）
    at: MVec<'b, u32>,
}

impl<'b> CasedText<'b> {
    /// 大文字に写す字があれば、写したものを作る（なければ `None`：もとの字をそのまま使えばよい）。手間は字の数に比例する。
    pub(crate) fn new(budget: &'b Budget<'b>, input: &TextInput<'_>) -> Result<Option<CasedText<'b>>, Error> {
        let (mut any, mut greek) = (false, false);
        let mut before = None::<u32>;
        for c in input.chars {
            budget.spend(cost::OP_STEP)?;
            // 値の組の表には、ほかの `text` の組もありうるので、字の使う組だけを見る
            if before.replace(c.style) == Some(c.style) {
                continue;
            }
            if let Some(s) = input.style(c.style).filter(|s| uppercases(s)) {
                any = true;
                greek |= is_greek(input.lang(s));
            }
        }
        if !any {
            return Ok(None);
        }
        // 前後の字を見る写しは、全体の字の数が変わらないときだけ
        let mut words = false;
        if greek {
            let mut walk = Greek::new(true);
            let mut n = 0usize;
            for i in 0..input.chars.len() {
                n = n.saturating_add(walk.next(budget, input.chars, i)?.len);
            }
            words = n == input.chars.len();
        }
        let mut out = CasedText { chars: MVec::new(budget), at: MVec::new(budget) };
        let mut walk = Greek::new(words);
        for (i, c) in input.chars.iter().enumerate() {
            budget.spend(cost::UNICODE_UPPER.saturating_mul(2).saturating_add(cost::UNICODE_PROPS))?;
            let number = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
            out.at.push(number(out.chars.len())?)?;
            let in_greek = if greek { Some(walk.next(budget, input.chars, i)?) } else { None };
            let style = input.style(c.style).filter(|s| uppercases(s));
            let lang = style.map_or(&[][..], |s| input.lang(s));
            let root = CaseLang::of(lang);
            let source = number(i)?;
            if style.is_none() {
                out.chars.push(CasedChar { c: c.c, source })?;
                continue;
            }
            match in_greek.filter(|_| is_greek(lang)) {
                Some(e) => {
                    for &c in e.as_slice() {
                        out.chars.push(CasedChar { c, source })?;
                    }
                }
                None => {
                    for &c in upper(c.c, root).as_slice() {
                        out.chars.push(CasedChar { c, source })?;
                    }
                }
            }
        }
        out.at.push(u32::try_from(out.chars.len()).map_err(|_| budget.too_large())?)?;
        Ok(Some(out))
    }

    /// もとの字 `range` を写した字（落とした記号だけなら空）。
    pub(crate) fn within(&self, range: TextRange) -> &[CasedChar] {
        let at = |k: u32| usize::try_from(k).ok().and_then(|k| self.at.get(k)).copied();
        let (Some(from), Some(to)) = (at(range.from), at(range.to)) else { return &[] };
        TextRange { from, to }.of(self.chars.as_slice())
    }
}

/// ギリシャ語の写しの、字 1 つ分（0〜3 字）。
#[derive(Debug, Clone, Copy)]
struct Emit {
    chars: [char; 4],
    len: usize,
}

impl Emit {
    const NONE: Emit = Emit { chars: ['\0'; 4], len: 0 };

    fn push(&mut self, c: char) {
        if let Some(slot) = self.chars.get_mut(self.len) {
            *slot = c;
            self.len = self.len.saturating_add(1);
        }
    }

    fn all(chars: &[char]) -> Emit {
        let mut out = Emit::NONE;
        for &c in chars {
            out.push(c);
        }
        out
    }

    fn as_slice(&self) -> &[char] {
        self.chars.get(..self.len).unwrap_or(&[])
    }
}

const DIAERESIS: char = '\u{308}';
const DIALYTIKA_TONOS: char = '\u{344}';
const YPOGEGRAMMENI: char = '\u{345}';
const ACUTE: char = '\u{301}';
const ETA: char = '\u{397}';

/// アクセントとみる記号（鋭・重・曲。形の似たサーカムフレックス・チルダ・逆さのブレーヴェも。Chrome の実測）。
fn is_accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{303}' | '\u{311}' | '\u{342}' | DIALYTIKA_TONOS)
}

/// ギリシャ文字の後ろで落とす記号：アクセントと、長音・短音・気息記号。
fn is_dropped(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{304}' | '\u{306}' | '\u{311}' | '\u{313}' | '\u{314}' | '\u{342}' | '\u{343}')
}

/// すぐ前の母音のアクセント。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Accent {
    None,
    /// 字の中にあった（`ά`）
    Own,
    /// 後ろに分けて書いてあった（`α` ＋ U+0301）
    Mark,
}

/// ギリシャ語の写しを、前から 1 字ずつ。
struct Greek {
    /// 前後の字を見るか
    words: bool,
    /// 語の中か（見飛ばす字を除いて、すぐ前の字が、大文字と小文字のある字）
    after_letter: bool,
    /// ギリシャ文字とその記号が続いているか
    in_letter: bool,
    accent: Accent,
    /// 今の字に、もう分音記号があるか（後ろに分けて書いた分音記号を重ねない）
    dialytika: bool,
    /// 今の字が 1 字だけの η で、後ろの記号のアクセントを 1 つ残すか
    keep_accent: bool,
}

impl Greek {
    fn new(words: bool) -> Greek {
        Greek {
            words,
            after_letter: false,
            in_letter: false,
            accent: Accent::None,
            dialytika: false,
            keep_accent: false,
        }
    }

    /// `i` 番目の字を写す（0 から順に呼ぶ）。
    fn next(&mut self, budget: &Budget<'_>, chars: &[TextChar], i: usize) -> Result<Emit, Error> {
        budget.spend(cost::GREEK_UPPER)?;
        let Some(&TextChar { c, placed, .. }) = chars.get(i) else { return Ok(Emit::NONE) };
        let root = |c: char| upper(c, CaseLang::Root);
        if self.words && self.in_letter && props(c).category().is_mark() {
            return Ok(self.mark(c));
        }
        self.keep_accent = false;
        let parts = decompose(c);
        let (base, marks) = match parts.as_slice() {
            [base, marks @ ..] => (*base, marks),
            [] => (c, &[][..]),
        };
        let letter = props(base).script() == Script::GREK && is_cased(base);
        if !letter {
            if !is_skipped(c) {
                self.after_letter = is_cased(c);
            }
            (self.in_letter, self.accent) = (false, Accent::None);
            return Ok(Emit::all(root(c).as_slice()));
        }
        let any_mark = |f: fn(char) -> bool| marks.iter().any(|&m| f(m));
        let own_accent = any_mark(is_accent);
        let dialytika = any_mark(|m| m == DIAERESIS);
        let iota = any_mark(|m| m == YPOGEGRAMMENI);
        let big = root(base).as_slice().first().copied().unwrap_or(base);
        // 前の母音のアクセントは、`x`・`y` の境を越えない
        let before = if placed && i > 0 { Accent::None } else { self.accent };
        let mut out = Emit::NONE;
        let mut added = false;
        if big == ETA && !iota && !(self.words && self.after_letter) {
            // 1 字だけの η か。後ろの記号と、その次の字を見る（見飛ばす字の並びは、すぐ前の η からだけなめるので、全体で 1 度ずつ）
            let (alone, accented) = if self.words { followed(budget, chars, i)? } else { (true, false) };
            if alone && own_accent {
                out.push(compose(ETA, ACUTE).unwrap_or(ETA));
            } else {
                self.keep_accent = alone && accented;
                out.push(big);
            }
        } else if dialytika || (matches!(big, '\u{399}' | '\u{3a5}') && self.words && before != Accent::None) {
            added = true;
            if !dialytika && before == Accent::Mark {
                out.push(big);
                out.push(DIAERESIS);
            } else {
                out.push(compose(big, DIAERESIS).unwrap_or(big));
            }
        } else {
            out.push(big);
        }
        if iota {
            out.push('\u{399}');
        }
        self.accent = if own_accent && !added { Accent::Own } else { Accent::None };
        self.dialytika = added;
        self.after_letter = true;
        self.in_letter = true;
        Ok(out)
    }

    /// ギリシャ文字の後ろの記号。
    fn mark(&mut self, c: char) -> Emit {
        if is_accent(c) && self.accent == Accent::None {
            self.accent = Accent::Mark;
        }
        if matches!(c, DIAERESIS | DIALYTIKA_TONOS) {
            let known = core::mem::replace(&mut self.dialytika, true);
            return if known { Emit::NONE } else { Emit::all(&[DIAERESIS]) };
        }
        if is_dropped(c) {
            if is_accent(c) && self.keep_accent {
                self.keep_accent = false;
                return Emit::all(&[ACUTE]);
            }
            return Emit::NONE;
        }
        // 知らない記号の後ろは、もうギリシャ文字の記号とみない
        self.in_letter = c == YPOGEGRAMMENI;
        if !self.in_letter {
            self.accent = Accent::None;
        }
        Emit::all(upper(c, CaseLang::Root).as_slice())
    }
}

/// `i` 番目の η の後ろを見て、（前後に字がないか・後ろに分けて書いたアクセントがあるか）を返す。下付きのイオタがあれば、1 字だけとは
/// みない。
fn followed(budget: &Budget<'_>, chars: &[TextChar], i: usize) -> Result<(bool, bool), Error> {
    let (mut marks, mut accented) = (true, false);
    for t in chars.get(i.saturating_add(1)..).unwrap_or(&[]) {
        budget.spend(cost::UNICODE_PROPS.saturating_add(cost::OP_STEP))?;
        marks &= is_dropped(t.c) || matches!(t.c, DIAERESIS | DIALYTIKA_TONOS | YPOGEGRAMMENI);
        if marks {
            accented |= is_accent(t.c);
            if t.c == YPOGEGRAMMENI {
                return Ok((false, accented));
            }
        }
        if !is_skipped(t.c) {
            return Ok((!is_cased(t.c), accented));
        }
    }
    Ok((true, accented))
}

/// 大文字と小文字のある字か（Unicode の Cased。DerivedCoreProperties.txt 18.0.0 の、種類で決まるものと残り）。[`is_skipped`] の字は
/// 先に飛ばすので、ここでは答えない。
fn is_cased(c: char) -> bool {
    matches!(props(c).category(), Category::Lu | Category::Ll | Category::Lt)
        || matches!(
            c,
            '\u{aa}' | '\u{ba}' | '\u{2160}'..='\u{217f}' | '\u{24b6}'..='\u{24e9}'
                | '\u{1f130}'..='\u{1f149}' | '\u{1f150}'..='\u{1f169}' | '\u{1f170}'..='\u{1f189}'
        )
}

/// 前後の字を見るときに飛ばす字か（Unicode の Case_Ignorable。同じく、種類で決まるものと残り）。
fn is_skipped(c: char) -> bool {
    matches!(props(c).category(), Category::Mn | Category::Me | Category::Cf | Category::Lm | Category::Sk)
        || matches!(
            c,
            '\'' | '.'
                | ':'
                | '\u{b7}'
                | '\u{387}'
                | '\u{55f}'
                | '\u{5f4}'
                | '\u{2018}'
                | '\u{2019}'
                | '\u{2024}'
                | '\u{2027}'
                | '\u{fe13}'
                | '\u{fe52}'
                | '\u{fe55}'
                | '\u{ff07}'
                | '\u{ff0e}'
                | '\u{ff1a}'
        )
}

#[cfg(test)]
mod tests;
