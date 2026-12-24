#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::geom::PathWriter;
use crate::mem::MVec;

/// 道 `d` の比と、払った手間。
fn ratio(d: &str, scale: f64) -> (f64, u64) {
    let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let (mut verbs, mut coords): (MVec<'_, u8>, MVec<'_, f64>) = (MVec::new(&b), MVec::new(&b));
    crate::values::path::path_data(d.as_bytes(), &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    (scale_ratio(path, scale, &b).unwrap(), b.work())
}

/// 測りが倍率 1 と変わり始める倍率の境（Chrome 159 で、`pathLength="100"`・`stroke-dasharray="100 0"` の始めの角がつながらない
/// 最大の倍率と、つながる最小の倍率）。
#[test]
fn the_measure_changes_where_chrome_changes() {
    for (d, open, joined) in [
        // 四分円の扇：分けた 1 段目と 2 段目
        ("M0 0V-4A4 4 0 0 1 4 0z", 1.586, 1.649),
        ("M0 0V-7A7 7 0 0 1 7 0z", 3.758, 3.908),
        ("M0 0V-10A10 10 0 0 1 10 0z", 2.640, 2.746),
        ("M0 0V-16A16 16 0 0 1 16 0z", 1.649, 1.715),
        // 60°（1 つの部分）と 120°（90° ずつに分けると 2.096 になる）の扇
        ("M0 0L3.5 -6.06217782649107A7 7 0 0 1 7 0z", 2.087, 2.170),
        ("M0 0L-3.5 -6.06217782649107A7 7 0 0 1 7 0z", 1.784, 1.855),
        // 同じ四分円を 3 次曲線で
        ("M0 0V-7C3.865993 -7 7 -3.865993 7 0z", 2.640, 2.746),
        ("M0 0V-10C5.522847 -10 10 -5.522847 10 0z", 1.855, 1.929),
        // 2 次曲線：真ん中の点が弦の真ん中から .3
        ("M0 0H16V-8Q8 -8.6 0 -8z", 1.576, 1.686),
    ] {
        assert_eq!(ratio(d, open).0, 1.0, "{d}");
        assert!(ratio(d, joined).0 < 1.0, "{d}");
    }
    // 線だけの道と、弦の上に制御点のある曲線（増える長さがない）は、どの倍率でも変わらない
    for d in ["M14 16H44V42H14z", "M14 16H44V42Q30 42 14 42z", "M5 24H25V14C20 14 10 14 5 14z", "", "M3 3"] {
        for s in [0.01, 1.0, 1.7, 40.0, f64::NAN, f64::INFINITY, 0.0] {
            assert_eq!(ratio(d, s).0, 1.0, "{d} {s}");
        }
    }
}

/// 分けて増える長さが道の長さの 2⁻²⁰ 倍より短い平たい曲線では、測りは変わらない（長さの和は f32 なので、Chrome では増えない）。
#[test]
fn a_gain_too_short_to_see_is_ignored() {
    // 弦からの離れは .06（倍率 10 の許し .05 を超える）と 4。増えは長さの 1e-8 倍と 4e-5 倍
    assert_eq!(ratio("M0 0Q500 .12 1000 0", 10.0).0, 1.0);
    assert!(ratio("M0 0Q500 8 1000 0", 10.0).0 < 1.0);
}

/// 大きく拡大すれば、比は「倍率 1 の弦の長さの和 ÷ 曲線の長さ」になる。縮小はその逆の向き。
#[test]
fn the_ratio_tends_to_chords_over_arcs() {
    let pi = core::f64::consts::PI;
    // 半径 6 の四分円は 45° ずつの 2 本の弦、半径 2 は 1 本
    let chord = |deg: f64| 2.0 * (deg * pi / 360.0).sin();
    for (d, r, n) in [("M0 -6A6 6 0 0 1 6 0", 6.0, 2.0), ("M0 -2A2 2 0 0 1 2 0", 2.0, 1.0)] {
        let want = n * r * chord(90.0 / n) / (r * pi / 2.0);
        let got = ratio(d, 1e6).0;
        assert!((got - want).abs() < 2e-3, "{d} {got} {want}");
        assert!(got > ratio(d, 1e6).0 - 1e-12 && got <= ratio(d, 10.0).0 && ratio(d, 10.0).0 < 1.0);
    }
    // 縮小：倍率 1 のほうが細かく測るので 1 より大きい
    let r = ratio("M0 -60A60 60 0 0 1 60 0", 0.02).0;
    assert!(r > 1.0 && r < 1.2, "{r}");
    // 始めの点に戻るごく小さい曲線は、倍率 1 では長さが 0 に近い：比は 1/2 までで止める
    assert_eq!(ratio("M0 0C.3 .3 -.3 .3 0 0", 1000.0).0, 0.5);
}

/// 歩数には上限があり、曲線 1 つの手間は歩数の上限と弧の部分の数の内。
#[test]
fn every_curve_is_bounded() {
    let most = STEP * (u64::from(STEPS) + crate::geom::hairline::HAIR_ARC_PARTS as u64);
    for d in [
        "M0 0C1e9 1e9 -1e9 1e9 1 0",
        "M0 0Q1e30 1e30 1 0",
        "M0 0A1e8 1e8 0 1 1 1 0",
        "M0 0C1e300 1e300 -1e300 1e300 1 0",
        "M0 0A9 4 30 1 1 1 0",
    ] {
        for s in [1e-9, 0.5, 3.0, 1e9] {
            let (r, work) = ratio(d, s);
            assert!((0.5..=2.0).contains(&r), "{d} {s} {r}");
            assert!(work <= most + 2 * cost::OP_STEP, "{d} {s} {work}");
        }
    }
}
