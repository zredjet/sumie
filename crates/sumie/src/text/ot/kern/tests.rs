//! `kern` 表の試験（表は手作り。値の半分を前の字形の送りに、残りを今の字形に足す）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use std::sync::Arc;

use sumie_testkit::font_gen::ot::{Classes, KernPairs, KernSub, LayoutSpec, Spec, kern, lettered};

use super::*;
use crate::error::Stage;
use crate::font::FaceNo;
use crate::text::ot::plan::{Ask, FontFeature};
use crate::text::ot::tests::{CHARS, PLAIN, Try, classes, places, places_by};
use crate::{FontKey, FontLimits, FontSet, FontSource, Never};

const ON: Try<'static> = Try { features: &[(*b"kern", 1, 0, false)], ..PLAIN };

fn spec(kern: Vec<KernSub>) -> Spec {
    Spec { kern, ..Spec::default() }
}

fn sorted(list: &[(u16, u16, i16)]) -> KernPairs {
    KernPairs::Sorted(list.to_vec())
}

/// 形 0：組を引く。奇数の値は、端数を今の字形に。feature `kern` を求めなければ当てない。
#[test]
fn sorted_pairs() {
    let one = spec(vec![(1, sorted(&[(1, 2, -51), (2, 1, 20), (2, 3, 7)]))]);
    assert_eq!(places_by(&one, "abac", ON), "1+477 2+491@-25,0 1+513@10,0 3+509");
    assert_eq!(places(&one, "ab"), "1+503 2+506");
    let part = Try { features: &[(*b"kern", 1, 0, true)], ranges: &[(*b"kern", 0, 2, 0)], ..PLAIN };
    assert_eq!(places_by(&one, "abab", part), "1+503 2+506 1+477 2+481@-25,0");
}

/// 形 2：分類の組。分類の表の外の字形と、分類 0 の組。
#[test]
fn class_pairs() {
    let left = Classes::of(&[(1, 1), (2, 0)]);
    let right = Classes::of(&[(1, 0), (2, 1)]);
    let two = spec(vec![(1, KernPairs::Classes(left, right, vec![vec![4, 6], vec![8, 10]]))]);
    assert_eq!(places_by(&two, "ab", ON), "1+508 2+511@5,0");
    assert_eq!(places_by(&two, "aa", ON), "1+507 1+507@4,0");
    assert_eq!(places_by(&two, "ba", ON), "2+508 1+505@2,0");
    assert_eq!(places_by(&two, "ac", ON), "1+503 3+509");
    assert_eq!(places_by(&two, "cb", ON), "3+509 2+506");
}

/// 同じ組がいくつもあれば、真ん中から探して初めに当たったもの（`hb-shape` 15.2.0 で測った。Perpetua Titling MT などにある）。
#[test]
fn repeated_pairs_stop_at_the_middle() {
    let many = |before: u16, n: i16| {
        let list = (0..before).map(|k| (0, k, 2)).chain((1..=n).map(|k| (1, 2, k * 20)));
        let line = places_by(&spec(vec![(1, KernPairs::Sorted(list.collect()))]), "ab", ON);
        line.split(' ').next().unwrap().split_once('+').unwrap().1.parse::<i32>().unwrap() - 503
    };
    assert_eq!([1, 2, 3, 4, 5, 6, 7].map(|n| many(0, n)), [10, 10, 20, 20, 30, 30, 40]);
    assert_eq!([1, 2, 3, 4].map(|n| many(3, n)), [10, 10, 20, 10]);
}

/// 副表の値は足し合わせる（横の並びのものだけ。「最小の値」「上書き」の旗は見ない）。
#[test]
fn subtables_add_up() {
    let list = || sorted(&[(1, 2, 10)]);
    let many = spec(vec![(1, list()), (0, list()), (3, list()), (9, list())]);
    assert_eq!(places_by(&many, "ab", ON), "1+518 2+521@15,0");
}

/// 副表は 64 個まで。
#[test]
fn subtables_stop_at_the_limit() {
    let many = |n: usize| spec((0..n).map(|_| (1, sorted(&[(1, 2, 2)]))).collect());
    assert_eq!(
        [63, 64, 65].map(|n| places_by(&many(n), "ab", ON)),
        ["1+566 2+569@63,0", "1+567 2+570@64,0", "1+567 2+570@64,0"]
    );
}

/// 交わる向きの副表があるか（記号をずらすか）も、64 個目までで見る。
#[test]
fn a_cross_stream_subtable_is_looked_for_in_the_first_64() {
    let list = || sorted(&[(9, 9, 1)]);
    let after = |n: usize| {
        let subs = (0..n).map(|_| (1, list())).chain([(5, list())]).collect();
        places_by(&Spec { gdef: classes(&[(3, 3)]), ..spec(subs) }, "ac", ON)
    };
    assert_eq!([0, 63, 64].map(after), ["1+503 3+0", "1+503 3+0", "1+503 3+0@-509,0"]);
}

/// 歩数が尽きたら、そこまでの組だけを詰める。副表に入る 1 歩と、字形ごとの 1 歩。
#[test]
fn kerning_stops_when_the_steps_run_out() {
    let one = spec(vec![(1, sorted(&[(1, 2, 10), (2, 1, 20)])), (1, sorted(&[(1, 2, 100)]))]);
    let data = Arc::new(one.tables(lettered(&CHARS, 24)).build());
    let set = FontSet::new(&[FontSource { key: FontKey([0; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap();
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let layout = Layout::for_face(&set.face(FaceNo(0)).unwrap(), &budget).unwrap();
    let feature = FontFeature { tag: KERN, value: 1, stage: 0, ranged: false, keep_zwj: false, keep_zwnj: false };
    let plan =
        Plan::new(&budget, &layout, &Ask { scripts: &[], langs: &[], features: &[feature], coords: &[] }).unwrap();
    let glyphs = [1, 2, 1].map(|g| Glyph::new(GlyphId(g), 0));
    let run = |n: u64| {
        let (mut steps, mut pos) = (Steps::fixed(n), [GlyphPos::default(); 3]);
        apply(&budget, &mut steps, &layout, (&plan, &[]), &glyphs, &mut pos, || Ok(())).unwrap();
        (pos.map(|p| p.x_advance), steps.exhausted())
    };
    assert_eq!(
        [0, 2, 3, 4, 6, 7, 8].map(run),
        [
            ([0, 0, 0], true),
            ([0, 0, 0], true),
            ([5, 5, 0], true),
            ([5, 15, 10], true),
            ([5, 15, 10], true),
            ([55, 65, 10], true),
            ([55, 65, 10], false),
        ]
    );
}

/// 並びと交わる向き：動いた字形から後ろに、ずれが残る。
#[test]
fn cross_stream_shifts_the_rest() {
    let cross = spec(vec![(5, sorted(&[(1, 2, 30), (3, 1, -10)]))]);
    assert_eq!(places_by(&cross, "abca", ON), "1+503 2+506@0,30 3+509@0,30 1+503@0,20");
}

/// 記号は組の間に入らない。
#[test]
fn marks_are_skipped() {
    let one = Spec { gdef: classes(&[(3, 3)]), ..spec(vec![(1, sorted(&[(1, 2, 10), (1, 3, 99)]))]) };
    assert_eq!(places_by(&one, "acb", ON), "1+508 3+0@-509,0 2+511@5,0");
}

/// GPOS の選んだ言語に `kern` があれば、`kern` 表は当てない。
#[test]
fn gpos_kerning_wins() {
    let table = |tag: [u8; 4]| Spec {
        gpos: Some(LayoutSpec::simple(&[(tag, vec![])], vec![])),
        ..spec(vec![(1, sorted(&[(1, 2, 10)]))])
    };
    assert_eq!(places_by(&table(*b"kern"), "ab", ON), "1+503 2+506");
    assert_eq!(places_by(&table(*b"mark"), "ab", ON), "1+508 2+511@5,0");
}

/// 長さの欄は 2 バイトなので、大きな副表では桁が落ちる。終わりの副表は、表の終わりまでを中身とみなす。
#[test]
fn the_last_subtable_runs_to_the_end() {
    let list: Vec<(u16, u16, i16)> =
        (0..11_000u16).map(|k| (k / 200, k % 200, if k == 402 { 40 } else { 0 })).collect();
    let big = kern(&[(1, KernPairs::Sorted(list.clone()))]);
    assert!(big.len() > 1 << 16);
    assert_eq!(subtables(&big).count(), 1);
    assert_eq!(places_by(&spec(vec![(1, KernPairs::Sorted(list))]), "bb", ON), "2+526 2+526@20,0");
}

/// 版 0（OpenType の形）だけを読み、短い・嘘の長さの表でも終わる。
#[test]
fn broken_tables_end() {
    assert!(is_open_type(&kern(&[])));
    assert!(!is_open_type(&[0, 1, 0, 0, 0, 0, 0, 1]));
    let good = kern(&[(1, sorted(&[(1, 2, 3)])), (1, sorted(&[(1, 2, 3)]))]);
    assert_eq!(subtables(&good).count(), 2);
    assert!((0..good.len()).all(|n| subtables(good.get(..n).unwrap_or(&[])).count() <= 2));
    let mut zero = good.clone();
    zero.splice(6..8, [0, 0]);
    assert!(subtables(&zero).count() <= 2);
}
