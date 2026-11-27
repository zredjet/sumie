#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types, clippy::indexing_slicing)]

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::mem::MVec;

/// パスのデータ `d` の線の箱（太さ `w`・端・角・miter の上限）。
fn sbox(d: &str, w: f64, cap: u8, join: u8, limit: f64) -> Rect {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut verbs = MVec::new(&b);
    let mut coords = MVec::new(&b);
    let mut pw = crate::geom::PathWriter::new(&mut verbs, &mut coords);
    crate::values::path::path_data(d.as_bytes(), &mut pw, &b).unwrap();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut r = Rect::EMPTY;
    add_stroke_bounds(&mut r, path, &Pen { half: w / 2.0, cap, join, miter_limit: limit }, &b).unwrap();
    r
}

fn near(r: Rect, want: [f64; 4]) {
    let got = [r.x0, r.y0, r.x1, r.y1];
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 0.01, "{got:?} ≠ {want:?}");
    }
}

/// Chrome の線の箱（clip-path の stroke-box の縁から測った値。三角の尖りは計算した値で、Chrome は ±0.2 の内。ADR-130）。
#[test]
fn stroke_boxes_follow_chrome() {
    let tri = "M10 80L30 20L90 80Z";
    near(sbox(tri, 10.0, 0, 0, 4.0), [3.068, 10.743, 102.071, 85.0]);
    near(sbox(tri, 10.0, 0, 2, 4.0), [5.257, 16.464, 93.536, 85.0]);
    near(sbox(tri, 10.0, 0, 1, 4.0), [5.0, 15.0, 95.0, 85.0]);
    // 上限 1.8：A（比 1.71）だけ miter、B（1.90）・C（2.61）は bevel
    near(sbox(tri, 10.0, 0, 0, 1.8), [3.068, 16.464, 93.536, 85.0]);
    // 線の端：butt は伸びず、square・round は半分
    near(sbox("M10 50H90", 20.0, 0, 0, 4.0), [10.0, 40.0, 90.0, 60.0]);
    near(sbox("M10 50H90", 20.0, 2, 0, 4.0), [0.0, 40.0, 100.0, 60.0]);
    near(sbox("M10 50H90", 20.0, 1, 0, 4.0), [0.0, 40.0, 100.0, 60.0]);
    // 曲線は接線が軸に沿う所から半分、閉じる角は miter
    near(sbox("M10 50C10 0 90 0 90 50Z", 10.0, 0, 0, 4.0), [5.0, 7.5, 95.0, 55.0]);
    // rect の形（角は直角の miter）
    near(sbox("M20 30H80V70H20Z", 10.0, 0, 0, 4.0), [15.0, 25.0, 85.0, 75.0]);
    // 長さ 0 の部分パス：round・square は点の周り、butt は何もない
    near(sbox("M50 50Z", 10.0, 1, 0, 4.0), [45.0, 45.0, 55.0, 55.0]);
    assert!(sbox("M50 50Z", 10.0, 0, 0, 4.0).is_empty());
    // ちょうど折り返す round の角は外の半円（退化した多角形も）
    near(sbox("M10 50L60 50L10 50", 20.0, 0, 1, 4.0), [10.0, 40.0, 70.0, 60.0]);
    near(sbox("M20 50L70 50Z", 20.0, 0, 1, 4.0), [10.0, 40.0, 80.0, 60.0]);
    // 太さ 0 は何も足さない
    assert!(sbox(tri, 0.0, 0, 0, 4.0).is_empty());
}
