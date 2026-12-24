//! 照合の試験：見えない字の飛ばし方と、長さの頭打ち（型ごとの当て方は `gsub`・`gpos` の隣）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use std::sync::Arc;

use sumie_testkit::font_gen::ot::{Anchor, Cover, LayoutSpec, Lookup, Rule, Spec, Sub, Value, lettered};

use super::*;
use crate::fuzzing::{OtInput, ShapedGlyph, ot_shape};
use crate::text::ot::tests::{TEST, classes, glyphs, gsub, places, single};
use crate::{FontKey, FontLimits, FontSet, FontSource, Never};

/// 字：a・b と、ZWNJ・ZWJ・単語をつなぐ字・タグの字。
const CHARS: [char; 6] = ['a', 'b', '\u{200c}', '\u{200d}', '\u{2060}', '\u{e0041}'];

/// a と b の間に置いて、当たる見えない字の番号（字形 3〜6）。
fn passed(spec: &Spec, tag: [u8; 4], hit: impl Fn(&[(u32, i32)]) -> bool) -> Vec<usize> {
    let one = |k: &usize| hit(&between(spec, tag, *k).iter().map(|g| (g.glyph, g.advance[0])).collect::<Vec<_>>());
    (2..6).filter(one).collect()
}

/// a と b の間に `k` 番目の見えない字を置いて組んだ、縦のずれの並び。
fn offsets(spec: &Spec, tag: [u8; 4], k: usize) -> Vec<i32> {
    between(spec, tag, k).iter().map(|g| g.offset[1]).collect()
}

fn between(spec: &Spec, tag: [u8; 4], k: usize) -> Vec<ShapedGlyph> {
    written(spec, &CHARS, tag, &format!("a{}b", CHARS.get(k).unwrap()))
}

/// `chars` の字を字形 1 から持つ書体で、feature `tag` を当てて組んだ並び。
fn written(spec: &Spec, chars: &[char], tag: [u8; 4], text: &str) -> Vec<ShapedGlyph> {
    let data = Arc::new(spec.tables(lettered(chars, 24)).build());
    let set = FontSet::new(&[FontSource { key: FontKey([0; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap();
    let input = OtInput {
        text,
        scripts: &[],
        langs: &[],
        features: &[(tag, 1, 0, false)],
        ranges: &[],
        coords: &[],
        join_marks: false,
        hide: false,
        rtl: false,
    };
    let mut out = Vec::new();
    let _ = ot_shape(&set, 0, &input, &Never, &mut |g| out.push(g));
    out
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

/// つなぐ印・つながない印を自分で扱う feature（`mark` など）では、置き換える並びで ZWJ を、文脈で ZWNJ を飛ばさない。位置では ZWJ だけを
/// 飛ばさない（値は `hb-shape` 15.2.0 と同じ）。
#[test]
fn some_features_see_the_joiners() {
    const MARK: [u8; 4] = *b"mark";
    let on = |lookups| Some(LayoutSpec::simple(&[(MARK, vec![0])], lookups));
    let joined = |out: &[(u32, i32)]| out.first().is_some_and(|g| g.0 == 10);
    let ligature = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2])])])]);
    assert_eq!(passed(&Spec { gsub: on(vec![ligature]), ..Spec::default() }, MARK, joined), [4]);
    let covers = |g| vec![Cover::of(&[g])];
    let chain = Lookup::new(6, vec![Sub::Covers([vec![], covers(1), covers(2)], vec![(0, 1)])]);
    let chain = Spec { gsub: on(vec![chain, single(&[(1, 10)])]), ..Spec::default() };
    assert_eq!(passed(&chain, MARK, joined), [3, 4]);
    let pair = Lookup::new(2, vec![Sub::Pairs([4, 0], vec![(1, vec![(2, Value::advance(-50), Value::default())])])]);
    let closer = |out: &[(u32, i32)]| out.first().is_some_and(|g| g.1 == 453);
    assert_eq!(passed(&Spec { gpos: on(vec![pair]), ..Spec::default() }, MARK, closer), [2, 4, 5]);
    // 記号 b を a に付ける：間の ZWJ は、付ける相手を探す所で止まる
    let marks = vec![(2, 0, Anchor::new(0, 0))];
    let base = vec![(1, vec![Some(Anchor::new(0, 70))])];
    let attach = Lookup::new(4, vec![Sub::Marks(1, marks, base)]);
    let attach = |tag| Spec {
        gdef: classes(&[(1, 1), (2, 3)]),
        gpos: Some(LayoutSpec::simple(&[(tag, vec![0])], vec![attach.clone()])),
        ..Spec::default()
    };
    let up = |tag| [2, 3, 4, 5].map(|k| offsets(&attach(tag), tag, k).last() == Some(&70));
    assert_eq!([up(TEST), up(MARK)], [[true; 4], [true, false, true, true]]);
}

/// CGJ は、記号の並べ替えを止めている所でだけ、置き換える並びの邪魔をする。ハングルの埋め字は、見えない字ではない（値は `hb-shape`
/// 15.2.0 と同じ）。
#[test]
fn a_joiner_that_stops_reordering_is_not_passed() {
    const TEXT: [char; 6] = ['a', 'b', '\u{34f}', '\u{301}', '\u{323}', '\u{3164}'];
    let ligature = Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2])])])]) };
    let spec = Spec { gdef: classes(&[(1, 1), (2, 1), (4, 3), (5, 3)]), ..gsub(&[0], vec![ligature]) };
    let joined = |text: &str| written(&spec, &TEXT, TEST, text).first().unwrap().glyph == 10;
    let cgj = ["a\u{34f}b", "a\u{301}\u{34f}b", "a\u{323}\u{34f}\u{301}b", "a\u{301}\u{34f}\u{301}b"];
    assert_eq!(cgj.map(joined), [true; 4]);
    assert_eq!(
        ["a\u{301}\u{34f}\u{34f}\u{323}b", "a\u{301}\u{34f}\u{323}b", "a\u{3164}b"].map(joined),
        [true, false, false]
    );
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
    let ligature =
        |n: usize| gsub(&[0], vec![Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![1; n - 1])])])])]);
    assert_eq!(glyphs(&ligature(MAX_CONTEXT), &run(MAX_CONTEXT)), "10.0");
    assert!(!glyphs(&ligature(MAX_CONTEXT + 1), &run(MAX_CONTEXT + 1)).contains("10."));
    let rule = Rule { back: vec![1; 100], input: vec![], ahead: vec![1; 100], records: vec![(0, 1)] };
    let around = gsub(&[0], vec![Lookup::new(6, vec![Sub::Glyphs(vec![(2, vec![rule])])]), single(&[(2, 10)])]);
    assert!(glyphs(&around, &format!("{}b{}", run(100), run(100))).contains("10.100"));
    assert!(!glyphs(&around, &format!("{}b{}", run(100), run(99))).contains("10."));
}

/// 合字の別の部分に付いた記号どうしは続きにならない。ただし、その合字を飛ばす lookup では続きになる：置き換えだけで、位置ではならない。
#[test]
fn marks_of_different_parts_match_only_in_substitution() {
    let ligature = Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2])])])]) };
    let marks = |flag| Lookup { flag, ..Lookup::new(4, vec![Sub::Ligatures(vec![(3, vec![(11, vec![3])])])]) };
    let gdef = || classes(&[(3, 3), (10, 2)]);
    let joined = |flag| Spec { gdef: gdef(), ..gsub(&[0, 1], vec![ligature.clone(), marks(flag)]) };
    assert_eq!(glyphs(&joined(4), "acbc"), "10.0 11.0");
    assert_eq!(glyphs(&joined(0), "acbc"), "10.0 3.0 3.3");
    let twice = Rule { back: vec![], input: vec![3], ahead: vec![], records: vec![(0, 1)] };
    let raise = |flag| Lookup { flag, ..Lookup::new(7, vec![Sub::Glyphs(vec![(3, vec![twice.clone()])])]) };
    let up = Lookup::new(1, vec![Sub::Value(Cover::of(&[3]), 2, Value { nums: [0, 40, 0, 0], ..Value::default() })]);
    let placed = |flag| Spec {
        gpos: Some(LayoutSpec::simple(&[(TEST, vec![0])], vec![raise(flag), up.clone()])),
        ..Spec { gdef: gdef(), ..gsub(&[0], vec![ligature.clone()]) }
    };
    let raised = |flag, text| places(&placed(flag), text).contains("@0,40");
    assert_eq!([raised(4, "acbc"), raised(0, "acbc"), raised(0, "cc")], [false, false, true]);
}
