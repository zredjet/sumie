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

const FORMS: [u16; 6] = [0, 2, 4, 6, 8, 10];

/// どの形も、同じ対応なら同じ値になる。表にない字形は、続きの並びの形（0・8・10）だけ 0 になる。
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
                        8 | 10 => (map[0].0..=map[map.len() - 1].0).contains(&g),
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

/// 形 8 の値はいつも 2 バイト（上の試験）。形 10 は、表に書いてある 1・2・4 バイト（ほかの大きさは値なし）。
#[test]
fn trimmed_arrays_with_their_own_width() {
    let ten = |size: u16, data: &[u8]| {
        let mut d = vec![0, 10];
        for v in [size, 5, 2] {
            d.extend(v.to_be_bytes());
        }
        d.extend(data);
        d
    };
    let at = |d: &[u8], g| Lookup::new(d, 2, 20).unwrap().u32(GlyphId(g));
    assert_eq!([at(&ten(1, &[7, 8]), 5), at(&ten(1, &[7, 8]), 6), at(&ten(1, &[7, 8]), 7)], [Some(7), Some(8), None]);
    assert_eq!(at(&ten(4, &[0, 1, 0, 2, 0, 0, 0, 9]), 5), Some(0x10002));
    assert_eq!(Lookup::new(&ten(4, &[0, 1, 0, 2]), 2, 20).unwrap().u16(GlyphId(5)), None);
    for size in [0, 3, 8] {
        assert_eq!(at(&ten(size, &[0; 16]), 5), None, "{size}");
    }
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
