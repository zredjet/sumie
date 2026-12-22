//! 資源の口の試験（文字のある文書の断りの種類も）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types, clippy::unwrap_used)]

use std::sync::Arc;

use super::*;
use crate::error::{Error, Feature, Later, Unsupported};
use crate::fuzzing::FuzzDecoder;
use crate::{FontKey, FontLimits, FontSource, Never, ParseOptions};

fn fonts(n: usize) -> FontSet {
    let data = Arc::new(vec![0u8; 16]);
    let s: Vec<FontSource> = (0..n).map(|_| FontSource { key: FontKey([0; 32]), data: data.clone() }).collect();
    FontSet::new(&s, &FontLimits::DEFAULT, &Never).unwrap()
}

/// 継ぎ足しはもう片方を残す。
#[test]
fn chained_resources_keep_both() {
    let (f, g) = (fonts(1), fonts(0));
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
    let (some, none) = (fonts(1), fonts(0));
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
