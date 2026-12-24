//! 大文字と小文字の写し：大文字（Uppercase_Mapping：UnicodeData.txt の 1 → 1 と、SpecialCasing.txt の条件のない 1 → 多）と、小文字・語頭の
//! 大文字（`text-transform`）。大文字は小型の大文字の合成（FR-TX-17）も使う。
//!
//! 言語で変わるのはトルコ語とアゼルバイジャン語の `i`・`I` だけを持つ。リトアニア語の点の規則は持たない（Chrome は
//! 持つ。既知の差）。ギリシャ語（`el`）でアクセントを落とす写しは、前後の字で決まり、Unicode のデータにもないので、
//! [`super::greek`] に置く。語の終わりの `Σ` → `ς` も前後の字で決まるので、並びを見る呼び手（`doc::textflow`）が決める。

use super::{Category, UPPER, UPPER_MANY, find_packed, props, tables, unpack};
use crate::mem::lower_bound;

/// 大文字への写しを変える言語。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaseLang {
    /// 言語に依らない写し
    Root,
    /// トルコ語・アゼルバイジャン語
    Turkic,
}

impl CaseLang {
    /// 言語の札（BCP 47。`-` と `_` を同じとみなし、ASCII の大文字と小文字を区別しない）から。頭の言語が `tr` か `az` なら
    /// [`CaseLang::Turkic`]。頭の 3 バイトまでしか見ない。
    pub(crate) fn of(lang: &[u8]) -> CaseLang {
        match lang {
            [b't' | b'T', b'r' | b'R'] | [b't' | b'T', b'r' | b'R', b'-' | b'_', ..] => CaseLang::Turkic,
            [b'a' | b'A', b'z' | b'Z'] | [b'a' | b'A', b'z' | b'Z', b'-' | b'_', ..] => CaseLang::Turkic,
            _ => CaseLang::Root,
        }
    }
}

/// 大文字の写しの長さの上限（`gen-unicode` が確かめる）。
pub(crate) const MAX_UPPER: usize = 3;

/// 字 1 つを大文字にしたもの（1〜3 字）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Upper {
    chars: [char; MAX_UPPER],
    len: usize,
}

impl Upper {
    fn one(c: char) -> Upper {
        Upper { chars: [c, '\0', '\0'], len: 1 }
    }

    pub(crate) fn as_slice(&self) -> &[char] {
        self.chars.get(..self.len).unwrap_or(&[])
    }

    /// `c` を大文字にして変わったか（小型の大文字で、縮めた大文字に替える字か）。
    pub(crate) fn changed(&self, c: char) -> bool {
        self.as_slice() != [c]
    }
}

/// `c` を大文字にする（写しがなければその字のまま）。文字列には、**並べ替えも正規化もしない元の並びのまま** 1 字ずつ使う（Chrome と
/// 同じ）。下付きのイオタ（U+0345 と、それを含む U+1F80 など）は大文字でふつうの字（Ι）になるので、後ろに結合の記号があれば、その記号は
/// Ι に付く。手間は [`crate::cost::UNICODE_UPPER`] を呼び手が払う。
pub(crate) fn upper(c: char, lang: CaseLang) -> Upper {
    if lang == CaseLang::Turkic
        && let Some(u) = one_to_one(&tables::UPPER_TURKIC, c)
    {
        return Upper::one(u);
    }
    let p = props(c);
    if p.flag(UPPER_MANY) {
        if let Some(u) = one_to_many(&tables::UPPER_MANY, c) {
            return u;
        }
    } else if p.flag(UPPER)
        && let Some(u) = one_to_one(&tables::UPPER, c)
    {
        return Upper::one(u);
    }
    Upper::one(c)
}

/// `c` を語頭の大文字にする（`text-transform: capitalize`。Titlecase_Mapping。合字と `ß` は後ろの字が小文字のまま）。手間は
/// [`crate::cost::UNICODE_CASE`] を呼び手が払う。
pub(crate) fn title(c: char, lang: CaseLang) -> Upper {
    if let Some(u) = one_to_one(&tables::TITLE, c) {
        return Upper::one(u);
    }
    one_to_many(&tables::TITLE_MANY, c).unwrap_or_else(|| upper(c, lang))
}

/// `c` を小文字にする（`text-transform: lowercase`。Lowercase_Mapping）。前後の字で決まるもの（語の終わりの `Σ` → `ς`、トルコ語の
/// `I` の後ろの上の点）は呼び手が見る。手間は [`crate::cost::UNICODE_CASE`] を呼び手が払う。
pub(crate) fn lower(c: char, lang: CaseLang) -> Upper {
    match (c, lang) {
        ('\u{130}', CaseLang::Turkic) => Upper::one('i'),
        ('I', CaseLang::Turkic) => Upper::one('\u{131}'),
        // 1 → 多の小文字はこの 1 字だけ（`gen-unicode` が確かめる）
        ('\u{130}', CaseLang::Root) => Upper { chars: ['i', '\u{307}', '\0'], len: 2 },
        _ => Upper::one(one_to_one(&tables::LOWER, c).unwrap_or(c)),
    }
}

/// 大文字と小文字のある字か（Unicode の Cased。DerivedCoreProperties.txt 18.0.0 の、種類で決まるものと残り）。[`is_case_ignorable`]
/// の字は先に飛ばすので、ここでは答えない。
pub(crate) fn is_cased(c: char) -> bool {
    matches!(props(c).category(), Category::Lu | Category::Ll | Category::Lt)
        || matches!(
            c,
            '\u{aa}' | '\u{ba}' | '\u{2160}'..='\u{217f}' | '\u{24b6}'..='\u{24e9}'
                | '\u{1f130}'..='\u{1f149}' | '\u{1f150}'..='\u{1f169}' | '\u{1f170}'..='\u{1f189}'
        )
}

/// 前後の字を見るときに飛ばす字か（Unicode の Case_Ignorable。同じく、種類で決まるものと残り）。
pub(crate) fn is_case_ignorable(c: char) -> bool {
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

/// 1 → 1 の表を引く。
fn one_to_one(rows: &[u64], c: char) -> Option<char> {
    unpack(find_packed(rows, u32::from(c).into(), 21)?, 0)
}

/// 1 → 多の表を引く。
fn one_to_many(rows: &[[u32; 4]], c: char) -> Option<Upper> {
    let code = u32::from(c);
    let at = lower_bound(rows, |r| r[0] < code);
    let &[key, a, b, d] = rows.get(at)?;
    if key != code {
        return None;
    }
    let chars = [char::from_u32(a)?, char::from_u32(b)?, char::from_u32(d)?];
    Some(Upper { chars, len: if d == 0 { 2 } else { MAX_UPPER } })
}
