//! 組版の入力の型の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use super::*;
use crate::text::tests::plain_style as plain;

fn range(from: u32, to: u32) -> TextRange {
    TextRange { from, to }
}

/// 書体の指定に戻す。壊れた範囲は空とみる（落ちない）。
#[test]
fn specs_are_read_back() {
    let style = TextStyle {
        names: range(2, 7),
        name_ends: range(1, 2),
        lang: range(0, 5),
        posture: Posture::Oblique,
        angle: -10.0,
        ..plain()
    };
    let broken = TextStyle { names: range(5, 2), lang: range(3, 99), axes: range(0, u32::MAX), ..style };
    let styles = [style, broken];
    let input = TextInput {
        chars: &[],
        styles: &styles,
        names: b"xxArialyy",
        name_ends: &[9, 5],
        langs: b"ja-JP",
        axes: &[],
        features: &[],
        directed: false,
    };
    let spec = input.spec(&style, Some(CjkLang::Japanese));
    assert_eq!((spec.families.get(0), spec.families.get(1)), (Some(&b"Arial"[..]), None));
    assert_eq!((spec.slope, spec.language, spec.size), (Slope::Oblique(-10.0), Some(CjkLang::Japanese), 16.0));
    let spec = input.spec(&broken, None);
    assert_eq!((spec.families.get(0), spec.language, spec.variations.len()), (None, None, 0));
}
