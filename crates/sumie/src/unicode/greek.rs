//! ギリシャ語（`el`）の大文字：アクセントを落とす写し。小型の大文字の合成（`text::caps`）と、`text-transform: uppercase`（`doc::textflow`）が使う。
//!
//! Unicode のデータになく、版に入る（determinism.md §8.1）。Chrome 159 で、字ごとに幅の違う書体を使って読んだ：
//!
//! - アクセント・気息記号・長音と短音の記号を落とし、分音記号を残し、下付きのイオタは Ι にする
//! - アクセントのある母音のすぐ後ろの ι・υ には、分音記号を足す（`άυλος` → `ΑΫΛΟΣ`。もう分音記号を持つ ι・υ の後ろには足さない）。
//!   分音記号が重なれば 1 つにする
//! - 前後に字のない 1 字だけの ή は、アクセントを残す（`ή` → `Ή`。「または」の意味の語を、冠詞の `η` と見分けるため）

use super::case::{CaseLang, is_case_ignorable, is_cased, upper};
use super::norm::{compose, decompose};
use super::{Script, props};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;

/// 言語の札がギリシャ語か（`el`。大文字と小文字、`-` と `_` は区別しない。`grc`・`ell` は当たらない）。
pub(crate) fn is_greek(lang: &[u8]) -> bool {
    matches!(lang, [b'e' | b'E', b'l' | b'L'] | [b'e' | b'E', b'l' | b'L', b'-' | b'_', ..])
}

/// ギリシャ語の写しの、字 1 つ分（0〜3 字）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Emit {
    chars: [char; 4],
    len: usize,
}

impl Emit {
    pub(crate) const NONE: Emit = Emit { chars: ['\0'; 4], len: 0 };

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

    pub(crate) fn as_slice(&self) -> &[char] {
        self.chars.get(..self.len).unwrap_or(&[])
    }
}

const DIAERESIS: char = '\u{308}';
const DIALYTIKA_TONOS: char = '\u{344}';
const YPOGEGRAMMENI: char = '\u{345}';
const ACUTE: char = '\u{301}';
const ETA: char = '\u{397}';

/// アクセントとみる記号（鋭・重・曲。形の似たサーカムフレックス・チルダ・逆さのブレーヴェも。Chrome の実測）。
pub(crate) fn is_accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{303}' | '\u{311}' | '\u{342}' | DIALYTIKA_TONOS)
}

/// ギリシャ文字の後ろで落とす記号：アクセントと、長音・短音・気息記号。
pub(crate) fn is_dropped(c: char) -> bool {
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
pub(crate) struct Greek {
    /// 前後の字を見るか（見なければ、どの字も 1 字だけの文と同じに写す）
    words: bool,
    /// 語の中か（見飛ばす字を除いて、すぐ前の字が、大文字と小文字のある字）
    after_letter: bool,
    /// ギリシャ文字とその記号が続いているか
    in_letter: bool,
    /// 今の字の後ろに分けて書いたアクセントが、次の字に効くか（母音だけ）
    passes: bool,
    accent: Accent,
    /// 今の字に、もう分音記号があるか（後ろに分けて書いた分音記号を重ねない）
    dialytika: bool,
    /// 今の字が 1 字だけの η で、後ろの記号のアクセントを 1 つ残すか
    keep_accent: bool,
}

impl Greek {
    pub(crate) fn new(words: bool) -> Greek {
        Greek {
            words,
            after_letter: false,
            in_letter: false,
            passes: false,
            accent: Accent::None,
            dialytika: false,
            keep_accent: false,
        }
    }

    /// 次の字 `c` を写す（文の頭から順に呼ぶ）。`split` なら、前の母音のアクセントは `c` に届かない。`rest` は `c` の後ろの字の並び（1 字だけの η
    /// かを決めるときだけ見る。並びの全体で、どの字も 1 度しか見ない）。
    pub(crate) fn feed(
        &mut self,
        budget: &Budget<'_>,
        c: char,
        split: bool,
        rest: impl Iterator<Item = char>,
    ) -> Result<Emit, Error> {
        budget.spend(cost::GREEK_UPPER)?;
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
            if !is_case_ignorable(c) {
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
        let before = if split { Accent::None } else { self.accent };
        let mut out = Emit::NONE;
        let mut added = false;
        if big == ETA && !iota && !(self.words && self.after_letter) {
            // 1 字だけの η か。後ろの記号と、その次の字を見る（見飛ばす字の並びは、すぐ前の η からだけなめるので、全体で 1 度ずつ）
            let (alone, accented) = if self.words { followed(budget, rest)? } else { (true, false) };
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
        // 分音記号の付いた ι・υ のアクセントは、次の字に効かない。分けて書いたアクセントのために足したものだけは別（Chrome と同じ）
        let bare = !added || !dialytika && before == Accent::Mark;
        self.passes = bare && matches!(big, 'Α' | 'Ε' | 'Η' | 'Ι' | 'Ο' | 'Υ' | 'Ω');
        self.accent = if bare && own_accent { Accent::Own } else { Accent::None };
        self.dialytika = added;
        self.after_letter = true;
        self.in_letter = true;
        Ok(out)
    }

    /// ギリシャ文字の後ろの記号。
    fn mark(&mut self, c: char) -> Emit {
        if self.passes && is_accent(c) && self.accent == Accent::None {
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

/// η の後ろの字の並び `rest` を見て、（前後に字がないか・後ろに分けて書いたアクセントがあるか）を返す。下付きのイオタがあれば、1 字だけとは
/// みない。
fn followed(budget: &Budget<'_>, rest: impl Iterator<Item = char>) -> Result<(bool, bool), Error> {
    let (mut marks, mut accented) = (true, false);
    for c in rest {
        budget.spend(cost::UNICODE_PROPS.saturating_add(cost::OP_STEP))?;
        marks &= is_dropped(c) || matches!(c, DIAERESIS | DIALYTIKA_TONOS | YPOGEGRAMMENI);
        if marks {
            accented |= is_accent(c);
            if c == YPOGEGRAMMENI {
                return Ok((false, accented));
            }
        }
        if !is_case_ignorable(c) {
            return Ok((!is_cased(c), accented));
        }
    }
    Ok((true, accented))
}
