//! feature の求め方の試験。期待値は HarfBuzz 15.2.0 の出力。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{Chain, feat, letters, lookup, morx};

use super::{NAMES, wanted};
use crate::fuzzing::AatInput;
use crate::text::aat::tests::{ALL, budget, shape};

#[test]
fn names_are_sorted() {
    assert!(NAMES.windows(2).all(|w| w[0].0 < w[1].0));
}

/// 旗 k が立つと、k 番目の字（字形 k+1）が字形 k+11 になる書体で、立った旗の番号を並べる。
fn flags(default: u32, rows: &[(u16, u16, u32, u32)], kinds: &[(u16, u16)], features: &[(&[u8; 4], u32)]) -> String {
    let subtables = (0..8u16).map(|k| (4, 1 << k, lookup(6, &[(k + 1, u32::from(k) + 11)], 2, ALL))).collect();
    let feat = feat(&kinds.iter().map(|k| (k.0, k.1, vec![0, 1])).collect::<Vec<_>>());
    let morx = morx(&[Chain { default, features: rows.to_vec(), subtables }]);
    let font = letters(ALL).table(b"feat", feat).table(b"morx", morx).build();
    let features: Vec<([u8; 4], u32)> = features.iter().map(|f| (*f.0, f.1)).collect();
    let input = AatInput { text: "ABCDEFGH", features: &features, point_size: None };
    let (_, glyphs) = shape(font, &input);
    glyphs.iter().enumerate().filter(|g| g.1.glyph > 10).map(|g| g.0.to_string()).collect()
}

const KEEP: u32 = !0;
/// `feat` の旗：この種類の設定は 1 つしか選べない
const ONE: u16 = 0x8000;

/// 鎖の行は、求めた順でなく、ファイルの順に当てる。
#[test]
fn rows_apply_in_file_order() {
    let kinds = [(1, 0)];
    assert_eq!(flags(3, &[], &kinds, &[]), "01");
    let (add, clear) = ((1, 18, 1, KEEP), (1, 3, 0, !1));
    for ask in [[(b"liga", 0), (b"clig", 1)], [(b"clig", 1), (b"liga", 0)]] {
        for default in [0, 1] {
            assert_eq!(flags(default, &[add, clear], &kinds, &ask), "");
            assert_eq!(flags(default, &[clear, add], &kinds, &ask), "0");
        }
    }
}

/// 同じ種類を 2 度求めたら、後のものが勝つ（HarfBuzz。harfrust は先のもの）。1 つしか選べない種類でなければ、組ごとに。
#[test]
fn the_last_request_wins() {
    let rows: Vec<_> = (0..8u16).map(|k| (20, k, 1 << k, KEEP)).collect();
    let (one, many) = ([(20, ONE)], [(20, 0)]);
    let (trad, smpl, jp78, jp83, jp90) = (b"trad", b"smpl", b"jp78", b"jp83", b"jp90");
    assert_eq!(flags(0, &rows, &one, &[(trad, 1), (smpl, 1)]), "1");
    assert_eq!(flags(0, &rows, &one, &[(smpl, 1), (trad, 1)]), "0");
    assert_eq!(flags(0, &rows, &one, &[(jp78, 1), (jp90, 1), (jp83, 1)]), "3");
    assert_eq!(flags(0, &rows, &many, &[(jp78, 1), (jp90, 1), (jp83, 1)]), "34");
    assert_eq!(flags(0, &rows, &many, &[(jp90, 1), (jp78, 1)]), "24");
    let rows =
        [(1, 2, 1, KEEP), (1, 3, 2, KEEP), (1, 18, 4, KEEP), (1, 19, 8, KEEP), (1, 4, 16, KEEP), (1, 5, 32, KEEP)];
    let (liga, clig, dlig) = (b"liga", b"clig", b"dlig");
    assert_eq!(flags(0, &rows, &[(1, 0)], &[(liga, 0), (clig, 0)]), "13");
    assert_eq!(flags(0, &rows, &[(1, 0)], &[(liga, 1), (dlig, 1), (liga, 0)]), "14");
    assert_eq!(flags(0, &rows, &[(1, ONE)], &[(liga, 0), (clig, 0)]), "3");
    assert_eq!(flags(0, &rows, &[(1, ONE)], &[(liga, 0), (dlig, 1), (liga, 1)]), "0");
}

/// `smcp` は、新しい書き方（種類 37）と古い書き方（種類 3）の両方の行に当たる。切るときは新しい書き方だけ。
#[test]
fn small_capitals_have_two_spellings() {
    let rows = [(3, 3, 1, KEEP), (37, 1, 2, KEEP), (3, 0, 4, KEEP), (37, 0, 8, KEEP)];
    for kinds in [vec![(3, 0)], vec![(37, 0)], vec![(3, 0), (37, 0)]] {
        assert_eq!(flags(0, &rows, &kinds, &[(b"smcp", 1)]), "01", "{kinds:?}");
        assert_eq!(flags(0, &rows, &kinds, &[(b"smcp", 0)]), "3", "{kinds:?}");
    }
    assert_eq!(flags(0, &rows, &[(1, 0)], &[(b"smcp", 1)]), "");
}

/// `aalt` は値がそのまま設定になる。書体が載せていない種類・知らない名前・`feat` がないとき・知らない版は、何も効かない。
#[test]
fn values_and_unknown_names() {
    let rows: Vec<_> = (0..8u16).map(|k| (17, k, 1 << k, KEEP)).collect();
    for v in 0..4 {
        assert_eq!(flags(0, &rows, &[(17, ONE)], &[(b"aalt", v)]), v.to_string());
    }
    assert_eq!(flags(0, &rows, &[(17, ONE)], &[(b"aalt", 70_000)]), "");
    assert_eq!(flags(0, &rows, &[(16, ONE)], &[(b"aalt", 1), (b"zzzz", 1)]), "");
    let b = budget();
    let table = feat(&[(1, 0, vec![0])]);
    let ask = [(*b"liga", 0)];
    assert_eq!(wanted(&b, &ask, Some(&table)).unwrap().len(), 1);
    assert_eq!(wanted(&b, &ask, None).unwrap().len(), 0);
    let mut two = table.clone();
    two[1] = 2;
    assert_eq!(wanted(&b, &ask, Some(&two)).unwrap().len(), 0);
}
