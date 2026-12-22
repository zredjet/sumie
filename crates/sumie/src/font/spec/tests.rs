//! 書体の指定の試験。
#![allow(clippy::disallowed_macros)]

use super::*;

/// 名前の並びは、終わりの位置で切り出す（空の名前も 1 つ。並びの外と、壊れた位置は `None`）。
#[test]
fn families_are_cut_by_their_ends() {
    let f = Families { names: "Arial細明朝".as_bytes(), ends: &[5, 5, 14] };
    assert_eq!(f.get(0), Some(&b"Arial"[..]));
    assert_eq!(f.get(1), Some(&b""[..]));
    assert_eq!(f.get(2), Some("細明朝".as_bytes()));
    assert_eq!((f.get(3), f.get(usize::MAX)), (None, None));
    let broken = Families { names: b"abc", ends: &[2, 1, 9] };
    assert_eq!((broken.get(0), broken.get(1), broken.get(2)), (Some(&b"ab"[..]), None, None));
    assert_eq!(Families { names: b"", ends: &[] }.get(0), None);
}
