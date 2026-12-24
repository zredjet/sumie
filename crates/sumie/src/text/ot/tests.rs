//! OpenType の組版の試験の道具と、段をまたぐ試験。手作りの表の書体で組み、手で求めた字形・まとまり・位置と照らす。表と型ごとの試験は、
//! それぞれのモジュールの隣にある。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use sumie_testkit::font_gen::ot::{
    Anchor, Classes, Cover, GdefSpec, KernPairs, LangSys, LayoutSpec, Lookup, Script, Spec, Sub, Value, lettered,
};
use sumie_testkit::font_gen::{cmap, cmap12};

use super::plan::{Ask, FontFeature, Plan, Side};
use super::{Layout, gpos, gsub};
use crate::budget::Budget;
use crate::cost;
use crate::error::Stage;
use crate::font::FaceNo;
use crate::font::sfnt::Tag;
use crate::fuzzing::{Check, OtInput, OtOutcome, ShapedGlyph, ot_shape, ot_shape_most};
use crate::text::buffer::GlyphBuffer;
use crate::text::steps::Steps;
use crate::{FontKey, FontLimits, FontSet, FontSource, Never};

/// 字形 1〜12 の字（9 からの 4 つは、壊れた GDEF を見分ける字）。送りは 500＋3×番号。
pub(super) const CHARS: [char; 12] = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', '"', '\u{182}', '\u{2d0}', '\u{f3c}'];
pub(super) const TEST: [u8; 4] = *b"test";

/// 求め（書かない所は、文字の種類・言語の名前なし・`test` を 1）。
#[derive(Clone, Copy)]
pub(super) struct Try<'a> {
    pub(super) scripts: &'a [[u8; 4]],
    pub(super) langs: &'a [[u8; 4]],
    pub(super) features: &'a [([u8; 4], u32, u32, bool)],
    pub(super) ranges: &'a [([u8; 4], u32, u32, u32)],
    pub(super) coords: &'a [i16],
}

pub(super) const PLAIN: Try<'static> =
    Try { scripts: &[], langs: &[], features: &[(TEST, 1, 0, false)], ranges: &[], coords: &[] };

pub(super) fn shape(spec: &Spec, text: &str, by: Try<'_>) -> (Vec<ShapedGlyph>, OtOutcome) {
    let data = Arc::new(spec.tables(lettered(&CHARS, 24)).build());
    let set = FontSet::new(&[FontSource { key: FontKey([0; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap();
    let Try { scripts, langs, features, ranges, coords } = by;
    let mut out = Vec::new();
    let seen = ot_shape(
        &set,
        0,
        &OtInput { text, scripts, langs, features, ranges, coords, join_marks: false, hide: false, rtl: false },
        &Never,
        &mut |g| {
            out.push(g);
        },
    );
    assert_eq!((seen.check, seen.limited, seen.cancelled), (Check::Ok, false, false));
    assert_eq!(seen.glyphs, out.len());
    (out, seen)
}

/// 字の表も手で書いた書体で組んだ、（番号・送り・ずれ）の並び。`hide` は、見えない字を消すか。
pub(super) fn shape_font(data: Vec<u8>, text: &str, hide: bool) -> Vec<(u32, i32, [i32; 2])> {
    let data = Arc::new(data);
    let set = FontSet::new(&[FontSource { key: FontKey([0; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap();
    let Try { scripts, langs, features, ranges, coords } = PLAIN;
    let input = OtInput { text, scripts, langs, features, ranges, coords, join_marks: false, hide, rtl: false };
    let mut out = Vec::new();
    let seen = ot_shape(&set, 0, &input, &Never, &mut |g| out.push((g.glyph, g.advance[0], g.offset)));
    assert_eq!((seen.check, seen.limited, seen.cancelled), (Check::Ok, false, false));
    out
}

/// 「番号.まとまり」の並び。
pub(super) fn glyphs_by(spec: &Spec, text: &str, by: Try<'_>) -> String {
    let one = |g: &ShapedGlyph| format!("{}.{}", g.glyph, g.cluster);
    shape(spec, text, by).0.iter().map(one).collect::<Vec<_>>().join(" ")
}

pub(super) fn glyphs(spec: &Spec, text: &str) -> String {
    glyphs_by(spec, text, PLAIN)
}

/// 「番号+送り@ずれ」の並び（ずれが 0 なら書かない）。
pub(super) fn places_by(spec: &Spec, text: &str, by: Try<'_>) -> String {
    let one = |g: &ShapedGlyph| match g.offset {
        [0, 0] => format!("{}+{}", g.glyph, g.advance[0]),
        [x, y] => format!("{}+{}@{x},{y}", g.glyph, g.advance[0]),
    };
    shape(spec, text, by).0.iter().map(one).collect::<Vec<_>>().join(" ")
}

pub(super) fn places(spec: &Spec, text: &str) -> String {
    places_by(spec, text, PLAIN)
}

/// `test` の feature が `on` の lookup を当てる表。
pub(super) fn layout(on: &[u16], lookups: Vec<Lookup>) -> Option<LayoutSpec> {
    Some(LayoutSpec::simple(&[(TEST, on.to_vec())], lookups))
}

pub(super) fn gsub(on: &[u16], lookups: Vec<Lookup>) -> Spec {
    Spec { gsub: layout(on, lookups), ..Spec::default() }
}

pub(super) fn gpos(on: &[u16], lookups: Vec<Lookup>) -> Spec {
    Spec { gpos: layout(on, lookups), ..Spec::default() }
}

/// 字形の分類（1 基本・2 合字・3 記号）。
pub(super) fn classes(list: &[(u16, u16)]) -> Option<GdefSpec> {
    Some(GdefSpec { classes: Some(Classes::of(list)), ..GdefSpec::default() })
}

pub(super) fn single(map: &[(u16, u16)]) -> Lookup {
    Lookup::new(1, vec![Sub::Single(map.to_vec())])
}

pub(super) fn point(x: i16, y: i16) -> Option<Anchor> {
    Some(Anchor::new(x, y))
}

/// 覚えた計画で組むとき、当てるもののない lookup（表にない番号・字形の残っていない並び）も、1 つずつ手間を払う。
#[test]
fn a_remembered_plan_pays_for_every_lookup() {
    const N: u16 = 1000;
    let on: Vec<u16> = (0..N).map(|k| if k < N / 2 { k } else { 5000 + k }).collect();
    let lookups = vec![single(&[(1, 2)]); usize::from(N / 2)];
    let spec = Spec { gsub: layout(&on, lookups.clone()), gpos: layout(&on, lookups), ..Spec::default() };
    let data = Arc::new(spec.tables(lettered(&CHARS, 24)).build());
    let set = FontSet::new(&[FontSource { key: FontKey([0; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap();
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let layout = Layout::for_face(&set.face(FaceNo(0)).unwrap(), &budget).unwrap();
    let feature = FontFeature {
        tag: Tag(TEST),
        value: 1,
        stage: 0,
        ranged: false,
        keep_zwj: false,
        keep_zwnj: false,
        within: false,
    };
    let plan =
        Plan::new(&budget, &layout, &Ask { scripts: &[], langs: &[], features: &[feature], coords: &[] }).unwrap();
    let mut steps = Steps::new(0);
    let least = u64::from(N) * cost::SHAPE_STEP;
    let before = budget.work();
    let mut buffer = GlyphBuffer::new(&budget, 0);
    gsub::substitute(&budget, &mut steps, &layout, &plan, &[], &mut buffer).unwrap();
    let middle = budget.work();
    let mut placing = gpos::Placing::new(&budget, &[], &mut [], false).unwrap();
    placing.place(&budget, &mut steps, &layout, &plan, &[]).unwrap();
    assert!(middle - before >= least && budget.work() - middle >= least, "{before} {middle} {}", budget.work());
    assert_eq!(steps.left(), Steps::new(0).left());
}

/// 1 つの lookup を指す feature がいくつあっても、値を見るたびに 1 つずつ払う（歩数が足りなければ、見る前に止まる）。
#[test]
fn values_are_paid_for_one_by_one() {
    let names: Vec<[u8; 4]> = (0..32u8).map(|k| [b'f', b'0' + k / 10, b'0' + k % 10, b' ']).collect();
    let on: Vec<([u8; 4], Vec<u16>)> = names.iter().map(|&t| (t, vec![0])).collect();
    let spec = Spec { gsub: Some(LayoutSpec::simple(&on, vec![single(&[(1, 2)])])), ..Spec::default() };
    let data = Arc::new(spec.tables(lettered(&CHARS, 24)).build());
    let set = FontSet::new(&[FontSource { key: FontKey([0; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap();
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let layout = Layout::for_face(&set.face(FaceNo(0)).unwrap(), &budget).unwrap();
    let one = |t| FontFeature {
        tag: Tag(t),
        value: 0,
        stage: 0,
        ranged: true,
        keep_zwj: false,
        keep_zwnj: false,
        within: false,
    };
    let features: Vec<FontFeature> = names.iter().map(|&t| one(t)).collect();
    let plan = Plan::new(&budget, &layout, &Ask { scripts: &[], langs: &[], features: &features, coords: &[] });
    let plan = plan.unwrap();
    let paid = |n: u64| {
        let (before, mut steps) = (budget.work(), Steps::fixed(n));
        let mut buffer = GlyphBuffer::new(&budget, 9);
        buffer.push(crate::text::buffer::Glyph::new(crate::font::GlyphId(1), 0)).unwrap();
        gsub::substitute(&budget, &mut steps, &layout, &plan, &[], &mut buffer).unwrap();
        budget.work() - before
    };
    for n in 3..20 {
        assert_eq!(paid(n + 1) - paid(n), cost::SHAPE_STEP, "{n}");
    }
}

/// 字の範囲の並びは文書から来る：GSUB・GPOS でも `kern` でも、字ごとの値を引くたびに、範囲の数に応じた探索の手間を払う。
#[test]
fn values_pay_for_the_ranges_they_search() {
    const KERN: [u8; 4] = *b"kern";
    let kern = vec![(1, KernPairs::Sorted(vec![(1, 2, 1)]))];
    let pair = Lookup::new(2, vec![Sub::Pairs([4, 0], vec![(1, vec![(2, Value::advance(1), Value::default())])])]);
    let each = |spec: &Spec, tag: [u8; 4], n: u32| {
        // 組む字より後ろの範囲
        let ranges: Vec<_> = (0..n).map(|k| (tag, 1000 + 2 * k, 1001 + 2 * k, 0)).collect();
        let by = Try { features: &[(tag, 1, 0, true)], ranges: &ranges, ..PLAIN };
        let work = |chars: usize| {
            let seen = shape(spec, &"a".repeat(chars), by).1;
            assert!(seen.work <= ot_shape_most(&seen), "{seen:?}");
            seen.work
        };
        work(32) - work(31)
    };
    let specs = [
        (gsub(&[0], vec![single(&[(1, 2)])]), TEST),
        (gpos(&[0], vec![pair]), TEST),
        (Spec { kern, ..Spec::default() }, KERN),
    ];
    for (k, (spec, tag)) in specs.iter().enumerate() {
        let (few, many) = (each(spec, *tag, 1), each(spec, *tag, 1 << 14));
        // 組の lookup は、次の字の値も引く
        let times = if k == 1 { 2 } else { 1 };
        assert_eq!(many - few, times * cost::ot_search(1 << 14), "{k}");
    }
}

/// 書体の feature 1 つごとに、求めの並びを探す手間を払う（どちらの数も、外から来る）。
#[test]
fn features_pay_for_the_list_they_search() {
    let name = |k: u32| (0x6161_6161 + k).to_be_bytes();
    let asked: Vec<_> = (0..3000).map(|k| (name(k), 1, 0, false)).collect();
    let by = |n: u32| {
        let own: Vec<_> = (0..n).map(|k| (name(k), vec![])).collect();
        let spec = Spec { gsub: Some(LayoutSpec::simple(&own, vec![])), ..Spec::default() };
        shape(&spec, "", Try { features: &asked, ..PLAIN }).1
    };
    let (none, all) = (by(0), by(3000));
    assert_eq!(all.steps - none.steps, 3000);
    assert_eq!(all.work - none.work, 3000 * (cost::SHAPE_STEP + cost::OP_STEP + cost::ot_search(3000)));
    assert!(all.work <= ot_shape_most(&all), "{all:?}");
}

/// 手間の式（`cost::ot_shape`）は、計画だけ・求めだけが大きいときも、払った手間の上で、離れすぎてもいない。
#[test]
fn the_formula_covers_plans_and_long_asks() {
    let on: Vec<u16> = (0..16_000).collect();
    let spec = gsub(&on, vec![single(&[(1, 2)])]);
    let seen = shape(&spec, "", PLAIN).1;
    assert_eq!((seen.steps, seen.complex), (seen.plan_steps, false));
    assert!(seen.plan_steps > 16_000 && seen.work > seen.plan_steps * 80, "{seen:?}");
    assert!(seen.work <= ot_shape_most(&seen) && ot_shape_most(&seen) < 2 * seen.work, "{seen:?}");
    for n in [500u32, 9000] {
        let name = |k: u32| [b'a' + (k % 26) as u8, b'a' + (k / 26 % 26) as u8, b'a' + (k / 676) as u8, b' '];
        let asked: Vec<_> = (0..n).map(|k| (name(k), 1, 0, false)).collect();
        let seen = shape(&spec, "a", Try { features: &asked, ..PLAIN }).1;
        assert!(seen.work <= ot_shape_most(&seen) && ot_shape_most(&seen) < 4 * seen.work, "{n} {seen:?}");
    }
    // 字がなくても、範囲・名前・座標を写して探す分
    let ranges: Vec<_> = (0..100_000).map(|k| (TEST, k, k + 1, 1)).collect();
    let (names, coords) = (vec![*b"zzzz"; 60_000], vec![1; 60_000]);
    let long = [
        Try { ranges: &ranges, ..PLAIN },
        Try { scripts: &names, ..PLAIN },
        Try { langs: &names, ..PLAIN },
        Try { coords: &coords, ..PLAIN },
    ];
    for by in long {
        let seen = shape(&gsub(&[0], vec![single(&[(1, 2)])]), "", by).1;
        assert!(seen.work > 250_000 && seen.work <= ot_shape_most(&seen), "{seen:?}");
    }
    // 名前は、GSUB と GPOS の一覧で 1 度ずつ探す
    let list = |k: u16| Script { tag: [b'a', b'a', (k >> 8) as u8, k as u8], default: None, langs: vec![] };
    let both = LayoutSpec { scripts: (0..5000).map(list).collect(), ..LayoutSpec::simple(&[], vec![]) };
    let spec = Spec { gsub: Some(both.clone()), gpos: Some(both), ..Spec::default() };
    let seen = shape(&spec, "", Try { scripts: &names, ..PLAIN }).1;
    assert!(seen.work <= ot_shape_most(&seen) && ot_shape_most(&seen) * 2 < 3 * seen.work, "{seen:?}");
}

/// 表のない書体は、字のまま。
#[test]
fn a_font_without_tables_is_left_alone() {
    assert_eq!(glyphs(&Spec::default(), "abc"), "1.0 2.1 3.2");
    assert_eq!(places(&Spec::default(), "ab"), "1+503 2+506");
    assert_eq!(places(&Spec::default(), ""), "");
}

/// lookup は、feature の順でなく、段・番号の順に当てる。
#[test]
fn lookups_go_in_the_order_of_stages_and_numbers() {
    let lookups = vec![single(&[(1, 10), (11, 13)]), single(&[(1, 11), (10, 12)])];
    let features = [(*b"aaaa", vec![1]), (*b"bbbb", vec![0])];
    let spec = Spec { gsub: Some(LayoutSpec::simple(&features, lookups)), ..Spec::default() };
    let by =
        |a, b| glyphs_by(&spec, "a", Try { features: &[(*b"aaaa", 1, a, false), (*b"bbbb", 1, b, false)], ..PLAIN });
    // 同じ段なら番号の順：1 → 10 → 12
    assert_eq!(by(0, 0), "12.0");
    // `aaaa` が先の段なら：1 → 11 → 13
    assert_eq!(by(0, 1), "13.0");
    assert_eq!(by(1, 0), "12.0");
}

/// 引用符・Ƃ・ː・༼ のどれかを記号に分類する GDEF は、丸ごと使わない（使うと送りが 0 になる）。
#[test]
fn a_gdef_that_calls_a_letter_a_mark_is_not_used() {
    for (k, c) in [(9, '"'), (10, '\u{182}'), (11, '\u{2d0}'), (12, '\u{f3c}')] {
        let text = format!("a{c}c");
        let bad = Spec { gdef: classes(&[(3, 3), (k, 3)]), ..Spec::default() };
        let own = 500 + 3 * k;
        assert_eq!(places(&bad, &text), format!("1+503 {k}+{own} 3+509"));
        // 基本の字形なら、記号の送りは 0 になる（位置の表がないので、その分だけ左へずれる）
        let good = Spec { gdef: classes(&[(3, 3), (k, 1)]), ..Spec::default() };
        assert_eq!(places(&good, &text), format!("1+503 {k}+{own} 3+0@-509,0"));
    }
}

/// 結合の記号（U+0301）と同じ字形をほかの字（ˊ）にも割り当てた書体の GDEF は、壊れていない（Reggae One・Kiwi Maru など）。
#[test]
fn a_letter_that_shares_the_glyph_of_a_mark_is_fine() {
    let spec = Spec { gdef: classes(&[(1, 1), (3, 3)]), ..Spec::default() };
    let shared = spec
        .tables(lettered(&['a', 'b', '\u{301}'], 24))
        .table(b"cmap", cmap(&[(3, 10, cmap12(12, &[[0x61, 0x62, 1], [0x2ca, 0x2ca, 3], [0x301, 0x301, 3]]))]));
    let out = shape_font(shared.build(), "a\u{2ca}b", false);
    assert_eq!(out, [(1, 503, [0, 0]), (3, 0, [-509, 0]), (2, 506, [0, 0])]);
}

/// 記号の送りは、GPOS があれば 0 にするだけ、なければ左へもずらす。交わる向きの `kern` は、位置を決める表に数える。
#[test]
fn marks_lose_their_advance() {
    let gdef = classes(&[(3, 3)]);
    let nothing = Spec { gdef: gdef.clone(), ..Spec::default() };
    assert_eq!(places(&nothing, "ac"), "1+503 3+0@-509,0");
    let with = Spec { gpos: layout(&[], vec![]), ..nothing.clone() };
    assert_eq!(places(&with, "ac"), "1+503 3+0");
    let kern = |flags| Spec { kern: vec![(flags, KernPairs::Sorted(vec![(7, 8, 1)]))], ..nothing.clone() };
    assert_eq!(places(&kern(1), "ac"), "1+503 3+0@-509,0");
    assert_eq!(places(&kern(5), "ac"), "1+503 3+0");
}

/// 位置を決める表のない書体では、もとの字が結合の記号なら、GDEF がふつうの字に分類していても送りを 0 にして左へずらす（Georgia の
/// U+0301 など）。前に字形のない所では 0 にしない。ほかの字と合字にまとめれば、もう記号とみなさない（どれも `hb-shape` 15.2.0 と同じ）。
#[test]
fn combining_characters_lose_their_advance_without_gpos() {
    let marked = |spec: &Spec| {
        spec.tables(lettered(&['a', 'b', '\u{301}', '\u{34f}'], 24))
            .table(b"cmap", cmap(&[(3, 10, cmap12(12, &[[0x61, 0x62, 1], [0x301, 0x301, 3], [0x34f, 0x34f, 4]]))]))
            .build()
    };
    let (a, b) = ((1, 503, [0, 0]), (2, 506, [0, 0]));
    let (kept, gone) = ((3, 509, [0, 0]), (3, 0, [-509, 0]));
    for class in [0, 1, 2] {
        let plain = Spec { gdef: classes(&[(3, class)]), ..Spec::default() };
        let seen = |text| shape_font(marked(&plain), text, false);
        assert_eq!(seen("a\u{301}\u{301}b"), [a, gone, gone, b]);
        assert_eq!(seen("\u{301}\u{301}b\u{301}"), [kept, kept, b, gone]);
        let placed = Spec { gpos: layout(&[], vec![]), ..plain.clone() };
        assert_eq!(shape_font(marked(&placed), "a\u{301}b", false), [a, kept, b]);
    }
    // 送りのある記号・囲む記号・並びの始めの異体字セレクタ・見えない記号も、重ねる字にはならない。次の字と合字にまとめたら、送りのある
    // 記号と囲む記号のほかは、字とみなす（値は `hb-shape` 15.2.0 と同じ）
    let kinds = [
        ('\u{903}', false, false),
        ('\u{20dd}', false, false),
        ('\u{fe0f}', false, true),
        ('\u{e0100}', false, true),
        ('\u{34f}', false, true),
        (' ', true, true),
    ];
    for (c, on, joined_on) in kinds {
        let mut groups = [[0x61, 0x62, 1], [0x301, 0x301, 3], [c as u32, c as u32, 4]];
        groups.sort_unstable();
        let join = Lookup::new(4, vec![Sub::Ligatures(vec![(4, vec![(7, vec![2])])])]);
        let spec = Spec { gdef: classes(&[(1, 1)]), ..gsub(&[0], vec![join]) };
        let font = spec.tables(lettered(&['a'], 24)).table(b"cmap", cmap(&[(3, 10, cmap12(12, &groups))])).build();
        let seen = |text: String| shape_font(font.clone(), &text, false);
        let mark = |on| if on { gone } else { kept };
        assert_eq!(seen(format!("{c}\u{301}b")), [(4, 512, [0, 0]), mark(on), b], "{c:?}");
        assert_eq!(seen(format!("{c}b\u{301}")), [(7, 521, [0, 0]), mark(joined_on)], "{c:?}");
        // 前の字と組になる異体字セレクタは記号でない。その次のものは記号
        if matches!(c, '\u{fe0f}' | '\u{e0100}') {
            let after = seen(format!("b{c}{c}\u{301}"));
            assert_eq!(after, [b, (4, 512, [0, 0]), (4, 0, [-512, 0]), gone]);
            let third = seen(format!("b{c}{c}{c}\u{301}"));
            assert_eq!(third, [b, (4, 512, [0, 0]), (4, 0, [-512, 0]), (4, 0, [-512, 0]), gone]);
        }
    }
    let joined = |rest: Vec<u16>| {
        let sub = Sub::Ligatures(vec![(3, vec![(7, rest)])]);
        marked(&Spec { gsub: layout(&[0], vec![Lookup::new(4, vec![sub])]), ..Spec::default() })
    };
    assert_eq!(shape_font(joined(vec![2]), "a\u{301}b", false), [a, (7, 521, [0, 0])]);
    assert_eq!(shape_font(joined(vec![3]), "a\u{301}\u{301}", false), [a, (7, 0, [-521, 0])]);
    // GDEF のない書体で、見えない結合の記号（U+034F）は、分類の上では記号ではない
    let bare = |gpos| shape_font(marked(&Spec { gpos, ..Spec::default() }), "a\u{34f}\u{301}", false);
    assert_eq!(bare(layout(&[], vec![])), [a, (4, 512, [0, 0]), (3, 0, [0, 0])]);
    assert_eq!(bare(None), [a, (4, 0, [-512, 0]), gone]);
    // 並びと交わる向きの `kern` があれば、縦の並びのものでも、ずらさない
    for (flag, value) in [(1, gone), (8, gone), (4, (3, 0, [0, 0])), (12, (3, 0, [0, 0]))] {
        let kern = vec![(flag, KernPairs::Sorted(vec![(9, 9, 1)]))];
        let spec = Spec { gdef: classes(&[(3, 3)]), kern, ..Spec::default() };
        assert_eq!(shape_font(marked(&spec), "a\u{301}b", false), [a, value, b], "{flag}");
    }
    // 前の字が消えれば、並びの始め
    let deleted = Spec {
        gdef: classes(&[(3, 1)]),
        gsub: layout(&[0], vec![Lookup::new(2, vec![Sub::Lists(vec![(1, vec![])])])]),
        ..Spec::default()
    };
    assert_eq!(shape_font(marked(&deleted), "a\u{301}b", false), [kept, b]);
}

/// 置き換えで記号になった字形は、記号として置く（分類は、置き換えたあとの字形で決まる）。
#[test]
fn classes_follow_the_replaced_glyph() {
    let spec = Spec {
        gdef: classes(&[(1, 1), (13, 3)]),
        gsub: layout(&[0], vec![single(&[(2, 13)])]),
        gpos: layout(
            &[0],
            vec![Lookup::new(
                1,
                vec![Sub::Value(Cover::of(&[13]), 1, Value { nums: [7, 0, 0, 0], ..Value::default() })],
            )],
        ),
        ..Spec::default()
    };
    assert_eq!(places(&spec, "ab"), "1+503 13+0@7,0");
}

/// 1 つの lookup に中身が 2,479 個あっても（BM Kirang Haerang の `calt` と同じ形：同じ字が続いたら 2 つ目を替える）、200 字の文の
/// 持ち分に収まる。
#[test]
fn a_lookup_of_many_subtables_fits_the_quota() {
    let twice = |g: u16| Sub::Covers([vec![Cover::of(&[g])], vec![Cover::of(&[g])], vec![]], vec![(0, 1)]);
    let subs = (0..2479).map(|k| twice(if k == 2478 { 1 } else { 20 })).collect();
    let calt = Lookup { extended: true, ..Lookup::new(6, subs) };
    let spec = Spec { gsub: layout(&[0], vec![calt, single(&[(1, 7)])]), ..Spec::default() };
    let (out, _) = shape(&spec, &"a".repeat(200), PLAIN);
    let ids: Vec<u32> = out.iter().map(|g| g.glyph).collect();
    assert_eq!(ids, [1, 7].repeat(100));
}

/// 選ばれる文字の種類の名前と、その既定の言語の系が持つ feature。
#[test]
fn chosen_scripts_and_their_features() {
    let script = |tag: &[u8; 4], on: &[u16]| Script {
        tag: *tag,
        default: Some(LangSys { required: None, features: on.to_vec() }),
        langs: vec![(*b"JAN ", LangSys { required: None, features: vec![2] })],
    };
    let table = |scripts: Vec<Script>| LayoutSpec {
        scripts,
        features: [b"aaaa", b"bbbb", b"cccc"].map(|t| (*t, vec![0])).to_vec(),
        lookups: vec![single(&[(1, 2)])],
        variations: vec![],
    };
    let spec = Spec {
        gsub: Some(table(vec![script(b"DFLT", &[0]), script(b"kana", &[1])])),
        gpos: Some(table(vec![script(b"grek", &[0])])),
        ..Spec::default()
    };
    let data = Arc::new(spec.tables(lettered(&CHARS, 24)).build());
    let set = FontSet::new(&[FontSource { key: FontKey([0; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap();
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let layout = Layout::for_face(&set.face(FaceNo(0)).unwrap(), &budget).unwrap();
    let see = |side, script: &[u8; 4]| {
        let mut found = [false; 3];
        let wanted = [*b"cccc", *b"bbbb", *b"aaaa"].map(Tag);
        layout.find_features(&budget, side, (&[Tag(*script)], &[]), &wanted, &mut found).unwrap();
        (layout.chosen_script(&budget, side, &[Tag(*script)]).unwrap().map(|t| t.0), found)
    };
    assert_eq!(see(Side::Gsub, b"kana"), (Some(*b"kana"), [false, true, false]));
    assert_eq!(see(Side::Gsub, b"cyrl"), (Some(*b"DFLT"), [false, false, true]));
    assert_eq!(see(Side::Gpos, b"cyrl"), (None, [false; 3]));
}
