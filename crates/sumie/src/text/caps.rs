//! 小型の大文字を合成する字の写し：どの字を大文字にし、どの字を縮めるか。
//!
//! 書体が小型の大文字の feature（`smcp` など）を持たないときに使う。何を持つか（[`CapsWay`]）を書体の表から答えるのは、組む側（`text::shape`）。
//!
//! - 縮めるかは、大文字にすると変わる字か（[`changes`]）で決まる（[`treat`]。Chrome 159 の実測）
//! - 大文字への写しは [`crate::unicode::case::upper`]。言語がギリシャ語（`el`）の字だけ、アクセントを落とす（[`crate::unicode::greek`]）
//!
//! ギリシャ語の写しは、`text` の全体をこう写して字の数が変わるなら、前後の字を見る写しをどこでも当てず、1 字ずつ写す。下付きのイオタや、分けて
//! 書いたアクセントが 1 つでもあれば、こうなる（Chrome と同じ）。

use super::input::{CapsVariant, TextChar, TextInput, TextRange, TextStyle};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::unicode::case::{CaseLang, upper};
use crate::unicode::greek::{Emit, Greek, is_greek};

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

/// `i` 番目の字を、ギリシャ語で写す（0 から順に呼ぶ）。前の母音のアクセントは、`x`・`y` の境を越えない。
fn cased_greek(walk: &mut Greek, budget: &Budget<'_>, chars: &[TextChar], i: usize) -> Result<Emit, Error> {
    let Some(t) = chars.get(i) else { return Ok(Emit::NONE) };
    let rest = chars.get(i.saturating_add(1)..).unwrap_or(&[]).iter().map(|t| t.c);
    walk.feed(budget, t.c, t.placed && i > 0, rest)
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
                n = n.saturating_add(cased_greek(&mut walk, budget, input.chars, i)?.as_slice().len());
            }
            words = n == input.chars.len();
        }
        let mut out = CasedText { chars: MVec::new(budget), at: MVec::new(budget) };
        let mut walk = Greek::new(words);
        for (i, c) in input.chars.iter().enumerate() {
            budget.spend(cost::UNICODE_UPPER.saturating_mul(2).saturating_add(cost::UNICODE_PROPS))?;
            let number = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
            out.at.push(number(out.chars.len())?)?;
            let in_greek = if greek { Some(cased_greek(&mut walk, budget, input.chars, i)?) } else { None };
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

#[cfg(test)]
mod tests;
