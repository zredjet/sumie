//! 照合の試験：見えない字の飛ばし方と、長さの頭打ち（型ごとの当て方は `gsub`・`gpos` の隣）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use std::sync::Arc;

use sumie_testkit::font_gen::ot::{Cover, LayoutSpec, Lookup, Rule, Spec, Sub, Value, lettered};

use super::*;
use crate::fuzzing::{OtInput, ot_shape};
use crate::text::ot::tests::{TEST, glyphs, gsub, single};
use crate::{FontKey, FontLimits, FontSet, FontSource, Never};

/// 字：a・b と、ZWNJ・ZWJ・単語をつなぐ字・タグの字。
const CHARS: [char; 6] = ['a', 'b', '\u{200c}', '\u{200d}', '\u{2060}', '\u{e0041}'];

/// a と b の間に置いて、当たる見えない字の番号（字形 3〜6）。
fn passed(spec: &Spec, tag: [u8; 4], hit: impl Fn(&[(u32, i32)]) -> bool) -> Vec<usize> {
    let data = Arc::new(spec.tables(lettered(&CHARS, 24)).build());
    let set = FontSet::new(&[FontSource { key: FontKey([0; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap();
    let one = |k: &usize| {
        let text = format!("a{}b", CHARS.get(*k).unwrap());
        let mut out = Vec::new();
        let features = [(tag, 1, 0, false)];
        let input = OtInput { text: &text, scripts: &[], langs: &[], features: &features, ranges: &[], coords: &[], join_marks: false };
        let _ = ot_shape(&set, 0, &input, &Never, &mut |g| out.push((g.glyph, g.advance[0])));
        hit(&out)
    };
    (2..6).filter(one).collect()
}

/// 置き換える並びでは ZWNJ（つながない印）とほかの字に効く字を飛ばさず、文脈では ZWNJ も飛ばす。位置では、どれも飛ばす。
#[test]
fn hidden_characters_are_passed() {
    let ligature = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2])])])]);
    let ligature = gsub(&[0], vec![ligature]);
    let joined = |out: &[(u32, i32)]| out.first().is_some_and(|g| g.0 == 10);
    assert_eq!(passed(&ligature, TEST, joined), [3, 4]);
    let covers = |g| vec![Cover::of(&[g])];
    let chain = Lookup::new(6, vec![Sub::Covers([vec![], covers(1), covers(2)], vec![(0, 1)])]);
    let chain = gsub(&[0], vec![chain, single(&[(1, 10)])]);
    assert_eq!(passed(&chain, TEST, joined), [2, 3, 4]);
    let pair = Lookup::new(2, vec![Sub::Pairs([4, 0], vec![(1, vec![(2, Value::advance(-50), Value::default())])])]);
    let pair = |tag| Spec { gpos: Some(LayoutSpec::simple(&[(tag, vec![0])], vec![pair.clone()])), ..Spec::default() };
    let closer = |out: &[(u32, i32)]| out.first().is_some_and(|g| g.1 == 453);
    assert_eq!(passed(&pair(TEST), TEST, closer), [2, 3, 4, 5]);
}

/// 見えない字も、求める字形に合えば使う。
#[test]
fn hidden_characters_can_match() {
    let ligature = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![4, 2])])])]);
    let spec = gsub(&[0], vec![ligature]);
    assert_eq!(passed(&spec, TEST, |out| out.first().is_some_and(|g| g.0 == 10)), [3]);
}

/// 置き換える並びは 64 字形まで、前後の文脈には決めた長さがない。
#[test]
fn long_sequences_do_not_match() {
    let run = |n: usize| "a".repeat(n);
    let ligature = |n: usize| gsub(&[0], vec![Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![1; n - 1])])])])]);
    assert_eq!(glyphs(&ligature(MAX_CONTEXT), &run(MAX_CONTEXT)), "10.0");
    assert!(!glyphs(&ligature(MAX_CONTEXT + 1), &run(MAX_CONTEXT + 1)).contains("10."));
    let rule = Rule { back: vec![1; 100], input: vec![], ahead: vec![1; 100], records: vec![(0, 1)] };
    let around = gsub(&[0], vec![Lookup::new(6, vec![Sub::Glyphs(vec![(2, vec![rule])])]), single(&[(2, 10)])]);
    assert!(glyphs(&around, &format!("{}b{}", run(100), run(100))).contains("10.100"));
    assert!(!glyphs(&around, &format!("{}b{}", run(100), run(99))).contains("10."));
}
