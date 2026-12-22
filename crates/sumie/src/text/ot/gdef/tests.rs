//! 字形の分類と、飛ばす旗の試験（lookup での効き方は `gsub` の隣）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use sumie_testkit::font_gen::ot::{Classes, Cover, GdefSpec};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

fn free() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

fn renamed(gdef: &Gdef<'_>, flags: u16, id: GlyphId, guess: u16) -> u16 {
    reclassed(&free(), gdef, flags, id, guess).unwrap()
}

fn glyph(id: u16, flags: u16) -> Glyph {
    Glyph { flags, ..Glyph::new(GlyphId(id), 0) }
}

/// 分類の旗は 1 つだけ立つ。知らない分類・書いていない字形は 0。
#[test]
fn class_flags() {
    let d = GdefSpec { classes: Some(Classes::of(&[(1, 1), (2, 2), (3, 3), (4, 4), (5, 9)])), ..GdefSpec::default() }
        .build();
    let g = Gdef::read(&d);
    assert!(g.has_classes());
    assert_eq!([1, 2, 3, 4, 5, 6].map(|i| g.class_flag(&free(), GlyphId(i)).unwrap()), [BASE, LIGATURE, MARK, 0, 0, 0]);
    assert!(!Gdef::default().has_classes());
    assert_eq!(with_class(MARK | MULTIPLIED, BASE), BASE | MULTIPLIED);
}

/// 置き換えた字形の分類：GDEF の分類、なければ推し量った分類、それもなければもとの分類。見えない字の旗は外れる。
#[test]
fn replaced_glyphs_are_classed_again() {
    let d = GdefSpec { classes: Some(Classes::of(&[(7, 3)])), ..GdefSpec::default() }.build();
    let old = BASE | MULTIPLIED | crate::text::buffer::IGNORABLE;
    assert_eq!(renamed(&Gdef::read(&d), old, GlyphId(7), LIGATURE), MARK | MULTIPLIED);
    assert_eq!(renamed(&Gdef::read(&d), old, GlyphId(8), LIGATURE), MULTIPLIED);
    assert_eq!(renamed(&Gdef::default(), old, GlyphId(7), LIGATURE), LIGATURE | MULTIPLIED);
    assert_eq!(renamed(&Gdef::default(), old, GlyphId(7), 0), BASE | MULTIPLIED);
}

/// 記号の分類と組は、記号の字形だけに効く。組の旗があれば、分類の桁は見ない。GDEF にない組を指す旗は、ないものとみる。
#[test]
fn filters_only_touch_marks() {
    let d = GdefSpec {
        classes: Some(Classes::of(&[(1, 3), (2, 3), (3, 3)])),
        mark_classes: Some(Classes::of(&[(1, 1), (2, 2)])),
        mark_sets: Some(vec![Cover::of(&[1]), Cover::of(&[])]),
        ..GdefSpec::default()
    }
    .build();
    let gdef = Gdef::read(&d);
    let skips = |flag, filter, g| gdef.skips(&free(), LookupProps { flag, filter }, &g).unwrap();
    let by = |flag, filter| [1, 2, 3].map(|i| skips(flag, filter, glyph(i, MARK)));
    assert_eq!(by(0, None), [false; 3]);
    assert_eq!(by(0x100, None), [false, true, true]);
    assert_eq!(by(0x10, Some(0)), [false, true, true]);
    assert_eq!(by(0x210, Some(0)), [false, true, true]);
    // 中身のない組と、ない組
    assert_eq!(by(0x10, Some(1)), [true; 3]);
    assert_eq!(by(0x10, Some(2)), [false; 3]);
    assert_eq!(by(0x210, Some(2)), [true, false, true]);
    assert_eq!(by(8, None), [true; 3]);
    assert!(
        !skips(0x118, Some(1), glyph(2, BASE)) && skips(2, None, glyph(2, BASE)) && skips(4, None, glyph(2, LIGATURE))
    );
}

/// 字形の分類のない GDEF では、記号の分類も使わない（組は使う）。
#[test]
fn mark_classes_need_glyph_classes() {
    let spec = GdefSpec {
        mark_classes: Some(Classes::of(&[(1, 1)])),
        mark_sets: Some(vec![Cover::of(&[1])]),
        ..GdefSpec::default()
    };
    let d = spec.build();
    let gdef = Gdef::read(&d);
    let skip = |flag, filter, i| gdef.skips(&free(), LookupProps { flag, filter }, &glyph(i, MARK)).unwrap();
    let skips = |flag, filter| [1, 2].map(|i| skip(flag, filter, i));
    assert_eq!([skips(0x100, None), skips(0x10, Some(0))], [[true, true], [false, true]]);
}

/// 途中で切れた表でも読める所だけを読む。
#[test]
fn broken_tables_read_what_is_there() {
    let d = GdefSpec {
        classes: Some(Classes::of(&[(1, 3)])),
        mark_classes: Some(Classes::of(&[(1, 1)])),
        mark_sets: Some(vec![Cover::of(&[1])]),
        ..GdefSpec::default()
    }
    .build();
    for n in 0..d.len() {
        let g = Gdef::read(d.get(..n).unwrap());
        assert!([MARK, 0].contains(&g.class_flag(&free(), GlyphId(1)).unwrap()));
        let _ = g.skips(&free(), LookupProps { flag: 0x110, filter: Some(0) }, &glyph(1, MARK)).unwrap();
    }
}
