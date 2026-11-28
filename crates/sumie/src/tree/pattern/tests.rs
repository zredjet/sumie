#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

/// 合わせ方の番号の行き来。
#[test]
fn aligns_round_trip() {
    for (k, a) in ALIGNS.iter().enumerate() {
        assert_eq!(usize::from(align_index(*a)), k);
    }
}
