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
