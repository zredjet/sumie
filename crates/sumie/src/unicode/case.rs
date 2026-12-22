//! 大文字への写し（Uppercase_Mapping：UnicodeData.txt の 1 → 1 と、SpecialCasing.txt の条件のない 1 → 多）。小型の大文字の合成
//! （FR-TX-17。H）が使う。言語で変わるのはトルコ語とアゼルバイジャン語の `i` → `İ` だけを持つ。リトアニア語の、点を消す行は持たない
//! （Chrome でも言語なしと同じ）。ギリシャ語（`el`）でアクセントを落とす写しは、Chrome に合わせて持つと決めた。前後の字で決まり、Unicode の
//! データにもないので、この口でなく H が足す。

use super::{UPPER, UPPER_MANY, find_packed, props, tables, unpack};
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
        let code = u32::from(c);
        let at = lower_bound(&tables::UPPER_MANY, |r| r[0] < code);
        if let Some(&[key, a, b, d]) = tables::UPPER_MANY.get(at)
            && key == code
            && let (Some(a), Some(b), Some(d)) = (char::from_u32(a), char::from_u32(b), char::from_u32(d))
        {
            return Upper { chars: [a, b, d], len: if d == '\0' { 2 } else { MAX_UPPER } };
        }
    } else if p.flag(UPPER)
        && let Some(u) = one_to_one(&tables::UPPER, c)
    {
        return Upper::one(u);
    }
    Upper::one(c)
}

/// 1 → 1 の表を引く。
fn one_to_one(rows: &[u64], c: char) -> Option<char> {
    unpack(find_packed(rows, u32::from(c).into(), 21)?, 0)
}
