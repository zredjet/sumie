//! 読みの口の端の値。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use super::*;

const D: &[u8] = &[0x80, 0x01, 0xff, 0xfe, 0x7f];

#[test]
fn numbers_at_the_edges() {
    assert_eq!((i8_at(D, 0), i8_at(D, 4), i8_at(D, 5)), (Some(-128), Some(127), None));
    assert_eq!((u16_at(D, 0), u16_at(D, 3), u16_at(D, 4)), (Some(0x8001), Some(0xfe7f), None));
    assert_eq!((i16_at(D, 0), i16_at(D, 2)), (Some(-32767), Some(-2)));
    assert_eq!((u32_at(D, 1), u32_at(D, 2)), (Some(0x01ff_fe7f), None));
    assert_eq!((i32_at(D, 0), i32_at(D, usize::MAX)), (Some(i32::from_be_bytes([0x80, 0x01, 0xff, 0xfe])), None));
    assert_eq!((offset32_at(D, 0), offset32_at(D, 2)), (Some(0x8001_fffe), None));
    assert_eq!((offset16_at(D, 1), offset16_at(D, 4)), (Some(0x01ff), None));
    // 0 は NULL
    let zero = [0u8; 4];
    assert_eq!((offset16_at(&zero, 0), offset32_at(&zero, 0), u32_at(&zero, 0)), (None, None, Some(0)));
    // 位置と長さの和があふれても、範囲の外として返る
    for at in [usize::MAX, usize::MAX - 1, usize::MAX - 3] {
        assert_eq!((i8_at(D, at), u16_at(D, at), u32_at(D, at)), (None, None, None));
    }
}

#[test]
fn ranges_at_the_edges() {
    assert_eq!(cut(D, 0, 5), Some(D));
    assert_eq!(cut(D, 5, 0), Some(&[][..]));
    assert_eq!((cut(D, 0, 6), cut(D, 6, 0), cut(D, 1, usize::MAX)), (None, None, None));
    assert_eq!((tail(D, 4), tail(D, 5), tail(D, 6)), (Some(&D[4..]), Some(&[][..]), None));
    assert_eq!(clipped(D, 3, 100), &D[3..]);
    assert_eq!(clipped(D, 3, usize::MAX), &D[3..]);
    assert_eq!(clipped(D, 1, 2), &D[1..3]);
    assert!(clipped(D, 6, 1).is_empty() && clipped(D, usize::MAX, usize::MAX).is_empty());
}

/// 数の嘘・途中で切れた記録・大きさ 0・かけ算のあふれ。
#[test]
fn records_hold_only_what_is_there() {
    let r = Records::new(D, 1, 2, 2);
    assert_eq!((r.len(), r.get(0), r.get(1), r.get(2)), (2, Some(&D[1..3]), Some(&D[3..5]), None));
    // 2 個半ぶんしかない
    let r = Records::new(D, 0, 1000, 2);
    assert_eq!((r.len(), r.get(1), r.get(2)), (2, Some(&D[2..4]), None));
    let r = Records::new(D, 0, usize::MAX, 4);
    assert_eq!((r.len(), r.get(0), r.get(usize::MAX)), (1, Some(&D[..4]), None));
    for r in [Records::new(D, 0, 5, 0), Records::new(D, 6, 5, 1), Records::new(D, 0, 0, 1), Records::new(D, 0, 1, 6)] {
        assert_eq!((r.len(), r.get(0)), (0, None));
    }
}
