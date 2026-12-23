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
    let (state, moves, _) = counted(data, c, points, contours, [0; 2]);
    (state, moves)
}

/// [`moved`] と、払った手間（置き場を確保しない 2 度目のもの）。`before` は、先に数えてある組と差分の数。
fn counted(
    data: &[u8],
    c: i16,
    points: &[(f64, f64)],
    contours: &[u32],
    before: [usize; 2],
) -> (State, Vec<(f64, f64)>, u64) {
    let file = FontBuilder::new(1000, &[(500, 0)])
        .table(b"fvar", fvar(&[(*b"wght", [100 << 16, 400 << 16, 900 << 16])], &[]))
        .table(b"gvar", gvar(1, &[vec![D]], &[data.to_vec()], true));
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(file.build()) };
    let set = FontSet::register(&b, &[source], u32::MAX).unwrap();
    let gvar = Gvar::open(set.face(FaceNo(0)).unwrap(), 1).unwrap();
    let mut room = Room::new(&b);
    let coords = [Coord(c)];
    let own = || points.iter().chain(&[(0.0, 0.0); 4]);
    let mut read = || {
        let mut deltas = Deltas::new(Some(gvar), &coords, &mut room);
        [deltas.tuples, deltas.deltas] = before;
        let mut p: Vec<Point> = own().map(|p| Point { x: p.0, y: p.1 }).collect();
        let start = b.work();
        let state = deltas.vary(&b, GlyphId(0), &mut p, contours).unwrap();
        (state, p.iter().zip(own()).map(|(p, o)| (p.x - o.0, p.y - o.1)).collect::<Vec<_>>(), b.work() - start)
    };
    let first = read();
    let again = read();
    assert_eq!((first.0, first.1), (again.0, again.1.clone()));
    again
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
    let p = [0.0, 1.0, 2.0, 3.0];
    let two = [Tuple::some(&[D], &[(0, 0, 0), (3, 1, 0)]), Tuple::some(&[D], &[(0, 100, 0), (3, 100, 0)])];
    let part = |v: f64| 100.0 + v / 65_536.0;
    assert_eq!(xs(&two, D, &p, &[4]), [100.0, part(21_845.0), part(43_691.0), 101.0]);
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

/// 壊れた字形は動かない（途中までの組も足さない）。
#[test]
fn broken_glyphs() {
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
    // 点の番号は 65,535 まで（ない点の差分は読み飛ばす）。16 ビットを超えても、0 番へは戻らない
    let listed = |first: u16, step: u16| {
        let mut own = vec![2, 0x81];
        own.extend([first, step].iter().flat_map(|v| v.to_be_bytes()));
        own.extend([0x01, 9, 7, 0x81]);
        read(&[&[0, 1, 0, 10, 0, 10, 0xa0, 0, 0x40, 0][..], &own].concat())
    };
    let mut nine = none.clone();
    nine[0].0 = 9.0;
    assert_eq!([listed(0, 65_535).1, listed(1, 65_535).1], [nine, none.clone()]);
    // 組の数の、決まりのない 3 ビットは見ない
    let mut flagged = whole.clone();
    flagged[0] |= 0x70;
    assert_eq!(read(&flagged), read(&whole));
}

/// 組と差分の頭打ちの、ちょうどの境。差分は、読む点の番号の数と、重みが 0 でない組ごとの、点（仮の点を含む）・輪郭・番号の数の和。
#[test]
fn caps_are_exact() {
    let p = [(0.0, 0.0), (9.0, 0.0), (9.0, 9.0)];
    let state = |d: &[u8], contours: &[u32], before| counted(d, D, &p, contours, before).0;
    // 数えた差分が `want` なら、残りがちょうどのとき読め、1 つ足りなければ読めない
    let check = |d: &[u8], contours: &[u32], want: usize| {
        assert_eq!(state(d, contours, [0, MAX_DELTAS - want]), State::Read);
        assert_eq!(state(d, contours, [0, MAX_DELTAS - want + 1]), State::TooComplex);
    };
    let all = Tuple::all(&[D], &[(1, 1); 7]);
    let some = Tuple::some(&[D], &[(0, 1, 1), (2, 1, 1)]);
    let none = Tuple { peak: vec![-D], ..some.clone() };
    check(&glyph_variations(None, std::slice::from_ref(&all)), &[3], 7 + 1);
    check(&glyph_variations(None, std::slice::from_ref(&all)), &[1, 1, 1], 7 + 3);
    check(&glyph_variations(None, std::slice::from_ref(&some)), &[3], 2 + 7 + 1 + 2);
    // 共有の並びを読むのは 1 度で、使う組ごとに番号の数を足す。重みが 0 の組は、自分の並びも読まない
    let shared = Tuple { points: None, ..some.clone() };
    let mixed = [shared.clone(), shared, all, none.clone()];
    check(&glyph_variations(Some(&[0, 2]), &mixed[..2]), &[2, 1], 2 + 2 * (7 + 2 + 2));
    check(&glyph_variations(None, &mixed[2..]), &[3], 7 + 1);
    // 組は、重みが 0 でも数える
    let two = glyph_variations(None, &[none.clone(), none]);
    assert_eq!(state(&two, &[3], [MAX_TUPLES - 2, 0]), State::Read);
    assert_eq!(state(&two, &[3], [MAX_TUPLES - 1, 0]), State::TooComplex);
}

/// 払う手間：組・番号・差分・補い・足し合わせの数に比例する。
#[test]
fn pays_by_the_counts() {
    let points = |n: usize| -> Vec<(f64, f64)> { (0..n).map(|k| (k as f64, 0.0)).collect() };
    let work = |tuples: &[Tuple], n: usize, contours: &[u32]| {
        let (state, _, work) = counted(&glyph_variations(None, tuples), D, &points(n), contours, [0; 2]);
        assert_eq!(state, State::Read);
        work
    };
    let sizes = [size_of::<Move>() as u64, size_of::<Touch>() as u64];
    let filled = |n: u64, size: u64| cost::OP_STEP + cost::fill(n * size);
    // 組が 1 つもなくても、和を 0 で埋めて、点ごとに足す
    let base = |n: u64| cost::OP_STEP + filled(n + 4, sizes[0]) + (n + 4) * cost::VAR_DELTA;
    assert_eq!(work(&[], 9, &[9]), base(9));
    // 組の頭：軸ごとと 1 つ
    let head = 2 * cost::VAR_AXIS;
    let off = Tuple { peak: vec![-D], ..Tuple::all(&[], &[(1, 1); 13]) };
    assert_eq!(work(&vec![off; 3], 9, &[9]), base(9) + 3 * head);
    // 全部の点：横と縦の差分
    let all = Tuple::all(&[D], &[(1, 1); 13]);
    assert_eq!(work(&vec![all; 2], 9, &[9]), base(9) + 2 * (head + 2 * 13 * cost::VAR_DELTA));
    // 挙げた点（1 番と 5 番。輪郭は 9 点と 0 点）：番号・点ごとの置き場・横と縦の差分・輪郭・手前の飛ばし・触れた点・間の点の数えと補い・足し合わせ
    let some = Tuple::some(&[D], &[(1, 1, 1), (5, 1, 1)]);
    let number = cost::VAR_DELTA + cost::OP_STEP + cost::copy(2);
    let inferred = (1 + 2) * cost::OP_STEP + 7 * (cost::OP_STEP + 2 * cost::VAR_DELTA);
    let one = 2 * number + filled(13, sizes[1]) + 4 * cost::VAR_DELTA + 2 * cost::OP_STEP + inferred;
    assert_eq!(work(&[some], 9, &[9, 0]), base(9) + head + one + 13 * cost::VAR_DELTA);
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

/// 組の頭の、決まりのないビット（0x1000）は、頂点の番号に混ぜない。
#[test]
fn the_reserved_tuple_bit_is_ignored() {
    let plain = glyph_variations(None, &[Tuple::some(&[], &[(0, 9, 0)])]);
    let mut flagged = plain.clone();
    flagged[6] |= 0x10;
    let read = |d: &[u8]| moved(d, D, &[(0.0, 0.0), (9.0, 0.0)], &[2]);
    assert_eq!(read(&plain).1[0].0, 9.0);
    assert_eq!(read(&flagged), read(&plain));
}
