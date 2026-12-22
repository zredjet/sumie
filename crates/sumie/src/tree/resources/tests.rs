//! 資源の口の試験（文字のある文書の断りの種類も）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types, clippy::unwrap_used)]

use std::sync::Arc;

use sumie_testkit::font_gen::FontBuilder;

use super::*;
use crate::error::{Error, Feature, Later, Unsupported};
use crate::fuzzing::FuzzDecoder;
use crate::{FontKey, FontLimits, FontSource, Never, ParseOptions};

fn set(file: Vec<u8>) -> FontSet {
    FontSet::new(&[FontSource { key: FontKey([0; 32]), data: Arc::new(file) }], &FontLimits::DEFAULT, &Never).unwrap()
}

/// 書体が 1 つの集まり。
fn some_fonts() -> FontSet {
    set(FontBuilder::new(1000, &[(500, 0)]).build())
}

/// 渡したファイルがすべて壊れている（書体が 1 つもない）集まり。
fn no_fonts() -> FontSet {
    set(vec![0; 16])
}

/// 継ぎ足しはもう片方を残す。
#[test]
fn chained_resources_keep_both() {
    let (f, g) = (some_fonts(), no_fonts());
    let dec = FuzzDecoder;
    let both = [Resources::with_images(&dec).and_fonts(&f), Resources::with_fonts(&f).and_images(&dec)];
    for r in both {
        assert!(r.fonts.is_some_and(|x| !x.is_empty()) && r.images.is_some());
    }
    let r = both[0].and_fonts(&g);
    assert!(r.fonts.is_some_and(|x| x.is_empty()) && r.images.is_some());
    assert!(Resources::default().fonts.is_none() && Resources::default().images.is_none());
}

/// 文字のある文書：フォントがないか空なら `TextWithoutFonts`、あればまだ描かない印。文字のない文書はフォントに依らない。
/// 見積もりと `build` は同じに断る。
#[test]
fn text_is_refused_by_what_was_given() {
    let (some, none) = (some_fonts(), no_fonts());
    let refused = |body: &str, r: &Resources<'_>| {
        let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\">{body}</svg>");
        let d = crate::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let e = d.estimate_build(r, &Never).err();
        assert_eq!(d.build(r, &Never).err(), e);
        e
    };
    let because = |feature| Some(Error::Unsupported(Unsupported { feature, position: None }));
    let text = "<text>a</text>";
    assert_eq!(refused(text, &Resources::NONE), because(Feature::TextWithoutFonts));
    assert_eq!(refused(text, &Resources::with_fonts(&none)), because(Feature::TextWithoutFonts));
    assert_eq!(refused(text, &Resources::with_fonts(&some)), because(Feature::NotYet(Later::Text)));
    for r in [Resources::NONE, Resources::with_fonts(&none), Resources::with_fonts(&some)] {
        assert_eq!(refused("<rect width=\"5\" height=\"5\"/>", &r), None);
    }
}
