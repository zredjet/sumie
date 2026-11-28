#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

/// sRGB と linearRGB の行き来（0・255 は端、真ん中の灰は 0.2140）。
#[test]
fn linear_round_trip() {
    assert_eq!(to_linear(0.0), 0.0);
    assert!((to_linear(255.0) - 1.0).abs() < 1e-12);
    assert!((to_linear(128.0) - 0.2158605).abs() < 1e-6);
    for v in [0.0, 1.0, 10.0, 128.0, 200.0, 255.0] {
        assert!((to_srgb(to_linear(v)) - v).abs() < 1e-9, "{v}");
    }
}
