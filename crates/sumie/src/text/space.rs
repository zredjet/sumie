//! 書体が持たない、幅の決まった空白とハイフン（16 字と、行と段落の区切りの字）を、書体のほかの字で描くときの、使う字形と送り。
//!
//! 字を持つとみるか（書体を選ぶ所）は `font::fallback` が決める。ここは、選ばれた書体がその字を持たないときに呼ぶ。
//!
//! 幅の決め（Chrome 159 で、手作りの書体の 1 em を 1,000 画素にして読んだ。版に入る。determinism.md §8.1）：
//!
//! | 字 | 送り |
//! |---|---|
//! | U+2000・2002／2001・2003 | 1/2 em／1 em |
//! | U+2004・2005・2006 | 1/3・1/4・1/6 em |
//! | U+2009・200A・205F | 1/5・1/16・4/18 em |
//! | U+202F／U+00A0・2028・2029 | 空白の半分／空白 |
//! | U+2007 | `0`〜`9` のうち、書体が持つ最初の字の送り（どれもなければ空白） |
//! | U+2008 | `.`、なければ `,` の送り（どちらもなければ空白） |
//! | U+2010・2011 | 使った字形のまま |
//!
//! U+2000 と U+2002 のように、正準の分解でつながる字は、先に分解して探す（[`super::normalize`]）。カーニングは、この送りの上に足される
//! （空白の字形との対。`text::shape`）。

/// 1 em を割る数。1/3・1/4・1/5・1/6・1/16・4/18 em と、空白の半分が割り切れる。
pub(crate) const EM_PARTS: i32 = 720;

/// 代わりに描く字の、送りの決め方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Width {
    /// 1 em の `EM_PARTS` 分のいくつか
    Em(i32),
    /// 使った字形（空白）の送りの半分
    Half,
    /// 使った字形の送り
    Same,
    /// 数字の送り
    Digit,
    /// 句点の送り
    Period,
}

/// 代わり。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StandIn {
    /// 字形を借りる字を、試す順に
    pub(crate) glyph: [char; 2],
    pub(crate) width: Width,
}

/// 字 `c` の代わり（なければ `None`）。
pub(crate) fn stand_in(c: char) -> Option<StandIn> {
    let space = |width| Some(StandIn { glyph: [' ', ' '], width });
    match c {
        '\u{a0}' | '\u{2028}' | '\u{2029}' => space(Width::Same),
        '\u{2000}' | '\u{2002}' => space(Width::Em(EM_PARTS / 2)),
        '\u{2001}' | '\u{2003}' => space(Width::Em(EM_PARTS)),
        '\u{2004}' => space(Width::Em(EM_PARTS / 3)),
        '\u{2005}' => space(Width::Em(EM_PARTS / 4)),
        '\u{2006}' => space(Width::Em(EM_PARTS / 6)),
        '\u{2007}' => space(Width::Digit),
        '\u{2008}' => space(Width::Period),
        '\u{2009}' => space(Width::Em(EM_PARTS / 5)),
        '\u{200a}' => space(Width::Em(EM_PARTS / 16)),
        '\u{202f}' => space(Width::Half),
        '\u{205f}' => space(Width::Em(EM_PARTS / 18 * 4)),
        '\u{2010}' => Some(StandIn { glyph: ['-', '-'], width: Width::Same }),
        '\u{2011}' => Some(StandIn { glyph: ['\u{2010}', '-'], width: Width::Same }),
        _ => None,
    }
}

/// 送り。答えは、1 em を `upem × EM_PARTS` とする単位（割り切れない幅のある区切りだけ、全体をこの単位にする）。
///
/// `own` は使った字形の送り、`of` は書体の字の送り（どちらも書体の単位。書体にない字なら `None`）。`of` は多くて 10 回呼ぶ。数字の
/// 幅は、`tnum` を当てた字形の送りを渡すかを、呼び手が決める。
pub(crate) fn advance<E>(
    width: Width,
    upem: u16,
    own: i32,
    mut of: impl FnMut(char) -> Result<Option<i32>, E>,
) -> Result<i64, E> {
    let unit = |x: i32| i64::from(x).saturating_mul(i64::from(EM_PARTS));
    let mut first = |chars: &[char]| -> Result<i32, E> {
        for &c in chars {
            if let Some(x) = of(c)? {
                return Ok(x);
            }
        }
        Ok(own)
    };
    Ok(match width {
        Width::Em(parts) => i64::from(upem).saturating_mul(i64::from(parts)),
        Width::Half => unit(own) / 2,
        Width::Same => unit(own),
        Width::Digit => unit(first(&['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'])?),
        Width::Period => unit(first(&['.', ','])?),
    })
}

/// 送りが、書体の単位の整数にならないことのある決め方か（この字のある区切りは、単位を細かくする）。
pub(crate) fn is_fine(width: Width) -> bool {
    matches!(width, Width::Em(_) | Width::Half)
}

#[cfg(test)]
mod tests;
