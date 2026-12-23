//! 代わりの空白とハイフンの幅の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::panic,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::text::tests::{digest, every_char};

/// 1 em を 1,000 画素にして Chrome 159 で読んだ幅（空白 222・`0` 556・`.` 278・`,` 250・`-` 333 の書体）。
fn px(c: char, held: &str) -> i64 {
    let glyphs = [(' ', 222), ('0', 556), ('5', 500), ('.', 278), (',', 250), ('-', 333), ('\u{2010}', 400)];
    let of = |c: char| held.contains(c).then(|| glyphs.iter().find(|g| g.0 == c).unwrap().1);
    let s = stand_in(c).unwrap();
    let own = s.glyph.iter().find_map(|&g| of(g)).unwrap();
    let w = advance(s.width, 1000, own, |c| Ok::<_, ()>(of(c))).unwrap();
    // 書体の単位の整数にならない字は、印が付いている
    assert!(is_fine(s.width) || w % i64::from(EM_PARTS) == 0, "{c:?}");
    // 四捨五入
    (w * 2 + i64::from(EM_PARTS)) / (2 * i64::from(EM_PARTS))
}

#[test]
fn widths_match_chrome() {
    let all = " 05.,-\u{2010}";
    for (c, want) in [
        ('\u{a0}', 222),
        ('\u{2000}', 500),
        ('\u{2001}', 1000),
        ('\u{2002}', 500),
        ('\u{2003}', 1000),
        ('\u{2004}', 333),
        ('\u{2005}', 250),
        ('\u{2006}', 167),
        ('\u{2007}', 556),
        ('\u{2008}', 278),
        ('\u{2009}', 200),
        ('\u{200a}', 63),
        ('\u{2010}', 333),
        ('\u{2011}', 400),
        ('\u{2028}', 222),
        ('\u{2029}', 222),
        ('\u{202f}', 111),
        ('\u{205f}', 222),
    ] {
        assert_eq!(px(c, all), want, "{c:?}");
    }
    // 数字・句点・ハイフンがないとき
    assert_eq!(px('\u{2007}', " 5"), 500);
    assert_eq!(px('\u{2007}', " "), 222);
    assert_eq!(px('\u{2008}', " ,"), 250);
    assert_eq!(px('\u{2008}', " "), 222);
    assert_eq!(px('\u{2011}', " -"), 333);
    // 幅の決まりがないもの（全角の空白・ふつうの字）
    for c in ['\u{3000}', ' ', '-', 'a', '\u{200b}', '\u{2012}'] {
        assert_eq!(stand_in(c), None, "{c:?}");
    }
}

/// 版に入る表を凍らせる：代わりで描く字と、字形を借りる字。
#[test]
fn table_is_frozen() {
    let words = every_char().flat_map(|c| stand_in(c).map_or([0; 2], |s| s.glyph.map(u32::from)));
    assert_eq!(digest(words), 9_886_772_743_119_466_816);
}

/// どの幅も、刻みで割り切れる。
#[test]
fn every_width_is_exact() {
    let mut fine = 0;
    for (c, num, den) in [
        ('\u{2000}', 1, 2),
        ('\u{2001}', 1, 1),
        ('\u{2004}', 1, 3),
        ('\u{2005}', 1, 4),
        ('\u{2006}', 1, 6),
        ('\u{2009}', 1, 5),
        ('\u{200a}', 1, 16),
        ('\u{205f}', 4, 18),
    ] {
        let Width::Em(parts) = stand_in(c).unwrap().width else { panic!("{c:?}") };
        assert_eq!(parts * den, num * EM_PARTS, "{c:?}");
        fine += 1;
    }
    assert_eq!(fine, 8);
    // 空白の半分は、奇数の送りでも割り切れる
    assert_eq!(advance(Width::Half, 1000, 333, |_| Ok::<_, ()>(None)), Ok(333 * 360));
    // 書体の読みの誤りは、そのまま返す
    assert_eq!(advance(Width::Digit, 1000, 0, |_| Err(7)), Err(7));
    // 端の値でもあふれない
    assert_eq!(advance(Width::Em(EM_PARTS), u16::MAX, 0, |_| Ok::<_, ()>(None)), Ok(65_535 * 720));
    assert!(advance(Width::Same, 1, i32::MAX, |_| Ok::<_, ()>(None)).unwrap() > 0);
}

/// em を 720 に分けるのは、割り切れないことのある幅だけ。
#[test]
fn halves_need_the_fine_unit() {
    let half = advance(Width::Half, 1000, 333, |_| Ok::<_, ()>(None)).unwrap();
    assert!(half % i64::from(EM_PARTS) != 0 && is_fine(Width::Half));
    assert!(!is_fine(Width::Same) && !is_fine(Width::Digit) && !is_fine(Width::Period));
}
