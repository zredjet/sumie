#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

/// 弧：画素の箱を 1 画素ずつ広げ、格子の内に写す。辺以上は全体。
#[test]
fn arcs_wrap_and_saturate() {
    assert_eq!(arc(2.3, 4.7, 10), (1, 5));
    assert_eq!(arc(-3.5, -1.2, 10), (5, 5));
    assert_eq!(arc(0.0, 20.0, 10), (0, 10));
    assert_eq!(arc(f64::NAN, 1.0, 10), (0, 10));
}

/// 双線形：画素の中心では画素そのもの、真ん中の点は 4 点の平均。端は繰り返す。
#[test]
fn sample_is_bilinear_with_wrap() {
    let t = PlanTile {
        g: Transform::IDENTITY,
        w: 2,
        h: 1,
        template: 0,
        refs: 2,
        pad: 0,
        ref_node: 0,
        ref_box: [0; 4],
        win: [0, 2, 0, 1],
        items: [0, 0],
        px: 0,
    };
    let px = [255u8, 0, 0, 255, 0, 0, 255, 255];
    assert_eq!(sample(&t, &px, 0.5, 0.5), [255.0, 0.0, 0.0, 255.0]);
    assert_eq!(sample(&t, &px, 1.0, 0.5), [127.5, 0.0, 127.5, 255.0]);
    // 右の端の外は左の画素と混ぜる
    assert_eq!(sample(&t, &px, 2.0, 0.5), [127.5, 0.0, 127.5, 255.0]);
}
