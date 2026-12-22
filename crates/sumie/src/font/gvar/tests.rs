//! 点の差分の試験（手で計算した値。全体は `tests/mutate_font_var.rs` が、別に書いた読みと照らす）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use std::sync::Arc;
use sumie_testkit::font_gen::FontBuilder;
use sumie_testkit::font_gen::fvar;
use sumie_testkit::font_gen::var::{D, Tuple, glyph_variations, gvar, pack_deltas, pack_points, packed_variations};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::FaceNo;
use crate::font::set::FontSet;
use crate::{FontKey, FontSource};

/// 1 軸の書体の 0 番の字形の、点の動き。`points` は輪郭の点（仮の点は足す）、`contours` は輪郭ごとの点の数。
fn moved(data: &[u8], c: i16, points: &[(f64, f64)], contours: &[u32]) -> (State, Vec<(f64, f64)>) {
    let file = FontBuilder::new(1000, &[(500, 0)])
        .table(b"fvar", fvar(&[(*b"wght", [100 << 16, 400 << 16, 900 << 16])], &[]))
        .table(b"gvar", gvar(1, &[vec![D]], &[data.to_vec()], true));
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(file.build()) };
    let set = FontSet::register(&b, &[source], u32::MAX).unwrap();
    let gvar = Gvar::open(set.face(FaceNo(0)).unwrap(), 1).unwrap();
    let mut room = Room::new(&b);
    let coords = [Coord(c)];
    let mut deltas = Deltas::new(Some(gvar), &coords, &mut room);
    let mut p: Vec<Point> = points.iter().chain(&[(0.0, 0.0); 4]).map(|p| Point { x: p.0, y: p.1 }).collect();
    let state = deltas.vary(&b, GlyphId(0), &mut p, contours).unwrap();
    let own = points.iter().chain(&[(0.0, 0.0); 4]);
    (state, p.iter().zip(own).map(|(p, o)| (p.x - o.0, p.y - o.1)).collect())
}

/// x だけの動きの、輪郭の点の分。
fn xs(tuples: &[Tuple], c: i16, points: &[f64], contours: &[u32]) -> Vec<f64> {
    let p: Vec<(f64, f64)> = points.iter().map(|x| (*x, 0.0)).collect();
    let (state, moves) = moved(&glyph_variations(None, tuples), c, &p, contours);
    assert_eq!(state, State::Read);
    moves[..points.len()].iter().map(|m| m.0).collect()
}

/// 触れていない点の補い（仕様の場合分け）。
#[test]
fn untouched_points_are_inferred() {
    let some = |moves: &[(u16, i16, i16)]| [Tuple::some(&[D], moves)];
    // 間は比、外は近い方の差分。輪郭を回って前後を探す
    let p = [0.0, 100.0, 150.0, 200.0, 300.0];
    assert_eq!(xs(&some(&[(1, 10, 0), (3, 30, 0)]), D, &p, &[5]), [10.0, 10.0, 20.0, 30.0, 30.0]);
    // 触れた点が 1 つなら、全部がその差分
    assert_eq!(xs(&some(&[(2, -7, 0)]), D, &p, &[5]), [-7.0; 5]);
    // 触れた点のない輪郭は動かない
    assert_eq!(xs(&some(&[(4, 9, 0)]), D, &p, &[3, 2]), [0.0, 0.0, 0.0, 9.0, 9.0]);
    // 触れた 2 点が同じ位置：差分が同じならその差分、違えば 0
    let p = [50.0, 0.0, 50.0, 90.0];
    assert_eq!(xs(&some(&[(0, 8, 0), (2, 8, 0)]), D, &p, &[4]), [8.0; 4]);
    assert_eq!(xs(&some(&[(0, 8, 0), (2, 9, 0)]), D, &p, &[4]), [8.0, 0.0, 9.0, 0.0]);
    // 仮の点にだけ触れる組は、輪郭を動かさない
    assert_eq!(xs(&some(&[(5, 99, 0)]), D, &p, &[4]), [0.0; 4]);
    // 補いは元の位置で決まり（組を足した順に依らない）、割り切れない比は 16.16 に丸める
    let p = [0.0, 1.0, 3.0];
    let two = [Tuple::some(&[D], &[(0, 0, 0), (2, 1, 0)]), Tuple::some(&[D], &[(0, 100, 0), (2, 100, 0)])];
    assert_eq!(xs(&two, D, &p, &[3]), [100.0, 100.0 + 21_845.0 / 65_536.0, 101.0]);
}

/// 点の間と差分がいちばん大きくても、比は正しい（積は 64 ビットに入らない）。
#[test]
fn far_points_and_large_moves_are_inferred() {
    let far = 32_767.0 * 65_535.0;
    let (low, high) = (-(1i64 << 47), 1i64 << 47);
    let at = |t: f64| between(t, (0.0, low), (far, high));
    assert_eq!([at(0.0), at(far), at(-1.0), at(far + 1.0)], [low, high, low, high]);
    // 真ん中（far は奇数）は 0 のすぐそば、4 分の 1 は端の半分のすぐそば
    let step = 1i64 << 18;
    assert!(at((far - 1.0) / 2.0).abs() <= step && (at((far - 1.0) / 4.0) - low / 2).abs() <= step);
    assert_eq!(at(1.0) - low, ((1i128 << 48) as f64 / far).round() as i64);
}

/// 横と縦の差分は 1 本の並び：塊が境をまたいでも、切ってあっても同じ。
#[test]
fn runs_may_cross_the_axes() {
    let t = [Tuple::all(&[D], &[(1, 5), (2, 6), (3, 7), (4, 8), (0, 0), (9, 0), (1, 0), (1, 0)])];
    let p = [(0.0, 0.0); 4];
    let [apart, joined] = [false, true].map(|j| packed_variations(None, &t, j));
    assert_ne!(apart.len(), joined.len());
    let want = moved(&apart, D, &p, &[4]);
    assert_eq!((want.0, want.1[3], want.1[5]), (State::Read, (4.0, 8.0), (9.0, 0.0)));
    assert_eq!(moved(&joined, D, &p, &[4]), want);
}

/// 組の重み：頂点までの比・間の領域・反対の側。同じ点の差分は積む。
#[test]
fn tuples_scale_and_add_up() {
    let one = |t: Tuple, c: i16| xs(&[t], c, &[0.0], &[1])[0];
    let t = || Tuple::all(&[D], &[(100, 0), (0, 0), (0, 0), (0, 0), (0, 0)]);
    assert_eq!([one(t(), D), one(t(), D / 4), one(t(), -D)], [100.0, 25.0, 0.0]);
    let mut half = t();
    half.peak = vec![D / 2];
    // 頂点を超えたら 0（始まりと終わりのない組）
    assert_eq!([one(half.clone(), D / 2), one(half.clone(), D / 2 + 1)], [100.0, 0.0]);
    let between = half.between(&[D / 4], &[D]);
    assert_eq!(
        [D / 4, 3 * (D / 8), D / 2, 3 * (D / 4), D].map(|c| one(between.clone(), c)),
        [0.0, 50.0, 100.0, 50.0, 0.0]
    );
    assert_eq!(one(Tuple::some(&[D], &[(0, 5, 0), (0, 6, 0)]), D), 11.0);
    // 共有の頂点
    assert_eq!(one(Tuple { peak: vec![], ..t() }, D / 2), 50.0);
}

/// 壊れた字形は動かない（途中までの組も足さない）。頭打ちを超えた字形はそう答える。
#[test]
fn broken_and_crowded_glyphs() {
    let good = Tuple::all(&[D], &[(100, 0); 5]);
    let none = vec![(0.0, 0.0); 5];
    let read = |d: &[u8]| moved(d, D, &[(0.0, 0.0)], &[1]);
    let whole = glyph_variations(None, &[good.clone(), good.clone()]);
    assert_eq!(read(&whole), (State::Read, vec![(200.0, 0.0); 5]));
    for cut in 0..whole.len() {
        assert_eq!(read(&whole[..cut]), (State::Read, none.clone()), "{cut}");
    }
    // ない共有の頂点・決まりのない差分の形・数より長い点の並び
    assert_eq!(read(&glyph_variations(None, &[Tuple { peak: vec![], shared: 1, ..good.clone() }])).1, none);
    let mut odd = whole.clone();
    *odd.last_mut().unwrap() = 0xc0;
    assert_eq!(read(&odd).1, none);
    // 共有の点の並び（数 1・並び 1 つ・差 0）の、並びの長さを 2 にする
    let mut long = glyph_variations(Some(&[0]), std::slice::from_ref(&good));
    assert_eq!((read(&long).1, &long[10..13]), (vec![(100.0, 0.0); 5], &[1, 0, 0][..]));
    long[11] = 1;
    assert_eq!(read(&long).1, none);
    // 組の数
    let zero = Tuple { peak: vec![-D], ..Tuple::all(&[], &[(0, 0); 5]) };
    assert_eq!(read(&glyph_variations(None, &vec![zero.clone(); 4095])).0, State::Read);
}

/// 詰め方：並びの長さの境と、2 バイトの数。
#[test]
fn packed_numbers() {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = MVec::new(&b);
    for n in [1u16, 127, 128, 129, 300] {
        let points: Vec<u16> = (0..n).map(|k| k * 200 + if k > 60 { 300 } else { 0 }).collect();
        let d = pack_points(&points);
        let (mut at, mut deltas) = (0, 5);
        assert!(matches!(read_points(&b, &d, &mut at, &mut deltas, &mut out), Ok(Points::Listed)), "{n}");
        assert_eq!((out.as_slice(), at, deltas), (&points[..], d.len(), 5 + usize::from(n)), "{n}");
        // 書いてある数で頭打ちに届けば、1 つも読まない
        let (mut at, mut deltas) = (0, MAX_DELTAS + 1 - usize::from(n));
        assert!(matches!(read_points(&b, &d, &mut at, &mut deltas, &mut out), Err(Stop::TooComplex)), "{n}");
        assert!(out.is_empty(), "{n}");
        deltas = MAX_DELTAS - usize::from(n);
        assert!(matches!(read_points(&b, &d, &mut 0, &mut deltas, &mut out), Ok(Points::Listed)), "{n}");
    }
    let deltas: Vec<i16> = (0..400).map(|k| if k % 90 < 70 { 0 } else { k * 37 % 500 - 250 }).collect();
    let d = pack_deltas(&deltas);
    let mut v = Values { d: &d, at: 0, left: 0, kind: 0 };
    for (k, want) in deltas.iter().enumerate() {
        assert_eq!(v.next(), Some(i32::from(*want)), "{k}");
    }
    assert_eq!((v.next(), v.at), (None, d.len()));
}
