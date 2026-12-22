//! 字形から値を引く表の試験。形は仕様の文から書いた。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::aat::lookup;

use super::Lookup;
use crate::font::GlyphId;

const FORMS: [u16; 5] = [0, 2, 4, 6, 8];

/// どの形も、同じ対応なら同じ値になる。表にない字形は、続きの並びの形（0・8）だけ 0 になる。
#[test]
fn every_form_gives_the_same_values() {
    let mut rng = ChaCha::from_u64(1);
    for _ in 0..200 {
        let mut map: Vec<(u16, u32)> =
            (0..rng.range(1, 30)).map(|_| (rng.below(60) as u16, rng.range(1, 0xfffe) as u32)).collect();
        map.sort_by_key(|m| m.0);
        map.dedup_by_key(|m| m.0);
        for form in FORMS {
            for size in [2, 4] {
                let d = lookup(form, &map, size, 60);
                let l = Lookup::new(&d, size, 60).unwrap();
                for g in 0..70u16 {
                    let want = map.iter().find(|m| m.0 == g).map(|m| m.1);
                    let got = l.u32(GlyphId(g));
                    let inside = match form {
                        0 => g < 60,
                        8 => (map[0].0..=map[map.len() - 1].0).contains(&g),
                        _ => want.is_some(),
                    };
                    assert_eq!(
                        got,
                        if inside { Some(want.unwrap_or(0)) } else { None },
                        "形 {form}・{size} バイト・{g}"
                    );
                    assert_eq!(l.u16(GlyphId(g)).map(u32::from), got);
                }
            }
        }
    }
}

/// 番兵の行（0xFFFF）は数に入らないので、消した字形（0xFFFF）はどの形でも当たらない。
#[test]
fn the_sentinel_is_not_a_glyph() {
    for form in FORMS {
        let mut d = lookup(form, &[(1, 5), (2, 5), (9, 7)], 2, 20);
        if form == 6 {
            let n = d.len();
            d[n - 2..].copy_from_slice(&[0, 21]);
        }
        assert_eq!(Lookup::new(&d, 2, 20).unwrap().u16(GlyphId(0xffff)), None, "形 {form}");
    }
}

/// 行をそのまま並べた表（形 2・4・6）。
fn rows(form: u16, unit: u16, rows: &[&[u16]]) -> Vec<u8> {
    let head = [form, unit, rows.len() as u16, 0, 0, 0];
    head.iter().chain(rows.iter().copied().flatten()).flat_map(|v| v.to_be_bytes()).collect()
}

/// 同じ字形の行が 2 つ以上あれば、2 分で探して初めに当たったもの。終わりの印の行は、数に入っていても、1 つだけ除いてから探す（片方だけ
/// 0xFFFF の範囲は印でない）。期待値は HarfBuzz の出力。
#[test]
fn repeated_rows_and_the_counted_sentinel() {
    let value = |d: &[u8], g: u16| Lookup::new(d, 2, 20).unwrap().u16(GlyphId(g));
    let six = |values: &[u16], ends: usize| {
        let all: Vec<[u16; 2]> = values.iter().map(|&v| [3, v]).chain(vec![[0xffff, 0]; ends]).collect();
        value(&rows(6, 4, &all.iter().map(|r| &r[..]).collect::<Vec<_>>()), 3)
    };
    assert_eq!([six(&[11, 12], 0), six(&[11, 12, 13], 0), six(&[11, 12, 13, 14], 0)], [Some(11), Some(12), Some(12)]);
    assert_eq!([six(&[11, 12], 1), six(&[11, 12, 13], 1), six(&[11, 12, 13, 14], 1)], [Some(11), Some(12), Some(12)]);
    assert_eq!(six(&[11, 12], 2), Some(12));
    let two = |end: &[u16]| {
        let all: [&[u16]; 4] = [&[4, 2, 11], &[4, 3, 12], &[5, 3, 13], end];
        let d = rows(2, 6, &all[..if end.is_empty() { 3 } else { 4 }]);
        [2, 3, 4, 5].map(|g| value(&d, g).unwrap())
    };
    for end in [&[][..], &[0xffff, 0xffff, 0], &[0xffff, 0xfffe, 0]] {
        assert_eq!(two(end), [11, 12, 12, 13], "{end:?}");
    }
    assert_eq!([2, 3, 4].map(|g| value(&rows(2, 6, &[&[4, 2, 11], &[4, 3, 12]]), g)), [Some(11); 3]);
    // 印を除くかどうかで真ん中が変わる並び
    let four = |end: &[u16]| value(&rows(2, 6, &[&[4, 3, 11], &[4, 3, 12], end]), 3);
    assert_eq!([four(&[0xffff, 0xffff, 0]), four(&[0xffff, 0xfffe, 0])], [Some(11), Some(12)]);
}

/// 形 10 は、どの大きさでも値がない（`morx`・`ankr` では HarfBuzz・CoreText も。システムの書体に例はない）。知らない形も。
#[test]
fn the_last_form_has_no_values() {
    for size in [1, 2, 4] {
        let d = lookup(10, &[(1, 5), (2, 5)], size, 20);
        let l = Lookup::new(&d, 2, 20).unwrap();
        assert_eq!([0, 1, 2, 3].map(|g| l.u32(GlyphId(g))), [None; 4], "{size}");
    }
    assert!(Lookup::new(&[0, 12, 0, 2, 0, 0], 2, 20).is_none());
}

/// 表が途中で切れていても、範囲の外を指していても、値がないだけ。
#[test]
fn broken_tables_give_nothing() {
    for form in FORMS {
        let d = lookup(form, &[(1, 5), (2, 6), (9, 7)], 2, 20);
        for n in 0..d.len() {
            if let Some(l) = Lookup::new(&d[..n], 2, 20) {
                for g in [0, 1, 2, 9, 19, 20, 0xffff] {
                    let _ = l.u16(GlyphId(g));
                }
            }
        }
    }
    assert!(Lookup::new(&[0, 1, 0, 0], 2, 20).is_none());
    assert!(Lookup::new(&[0, 12, 0, 0], 2, 20).is_none());
    // 1 行の大きさが、値の入らない大きさ
    assert!(Lookup::new(&[0, 6, 0, 3, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0], 2, 20).is_none());
}
