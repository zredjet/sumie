#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

/// 8 × 8 の順序ディザ（ADR-114 (1)）：64 の番号を 1 度ずつ使い、(0, 0) は −63/128。
#[test]
fn dither_covers_each_level_once() {
    let mut seen = [false; 64];
    for y in 0..8 {
        for x in 0..8 {
            let m = ((dither(x, y) * 128.0 + 63.0) / 2.0).round() as usize;
            assert!(!seen[m], "{x} {y}");
            seen[m] = true;
        }
    }
    assert_eq!(dither(0, 0), -63.0 / 128.0);
    assert_eq!(dither(8, 16), dither(0, 0));
}

/// 2 つの円の t：焦点が中心の放射・焦点が円の中・円の外（解がない所は None）・ほぼ縁の上の焦点・大きな座標の桁落ち。
#[test]
fn conical_roots() {
    // 中心の放射：t = 距離 / r
    assert!((conical((0.75, 0.5), (0.5, 0.5), 0.0, (0.5, 0.5), 0.5).unwrap() - 0.5).abs() < 1e-12);
    // 焦点が円の外：円錐の外は None
    assert_eq!(conical((0.0, 0.0), (-0.5, 0.5), 0.0, (0.5, 0.5), 0.5), None);
    // 焦点がほぼ縁の上（1/4096 の内）：縁の上として、半平面の全体に t がある
    assert!(conical((0.0, 0.0), (-0.0001, 0.5), 0.0, (0.5, 0.5), 0.5).is_some());
    // 大きな座標でも小さな座標と同じ t（q/a と cc/q）
    let big = conical((1300.0, 40.5), (1000.0, 100.0), 0.0, (1300.3, 100.0), 300.3).unwrap();
    let small = conical((300.0, 40.5), (0.0, 100.0), 0.0, (300.3, 100.0), 300.3).unwrap();
    assert!((big - small).abs() < 1e-9, "{big} {small}");
}

/// spread：pad は切り詰め、repeat は小数の部分、reflect は 2 の剰余で折る。
#[test]
fn spread_maps_into_unit() {
    assert_eq!(spread(-0.5, SPREAD_PAD), 0.0);
    assert_eq!(spread(1.5, SPREAD_PAD), 1.0);
    assert_eq!(spread(1.25, crate::tree::SPREAD_REPEAT), 0.25);
    assert_eq!(spread(-0.25, crate::tree::SPREAD_REPEAT), 0.75);
    assert_eq!(spread(1.25, SPREAD_REFLECT), 0.75);
    assert_eq!(spread(-0.25, SPREAD_REFLECT), 0.25);
    assert_eq!(spread(2.25, SPREAD_REFLECT), 0.25);
}
