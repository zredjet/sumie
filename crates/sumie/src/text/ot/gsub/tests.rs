//! GSUB の型と形ごとの試験（表は手作り。答えは OpenType の「GSUB」の章から手で求めた）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use sumie_testkit::font_gen::ot::{Classes, Cover, GdefSpec, Lookup, Rule, Spec, Sub};

use crate::text::ot::tests::{PLAIN, TEST, Try, classes, glyphs, glyphs_by, gsub, layout, shape, single};

/// 型 1：形 1（番号をずらす。2¹⁶ で回る）と形 2（1 つずつ）。
#[test]
fn single_substitution() {
    let spec = |sub| gsub(&[0], vec![Lookup::new(1, vec![sub])]);
    assert_eq!(glyphs(&spec(Sub::Shift(Cover::of(&[1, 2]), 10)), "abc"), "11.0 12.1 3.2");
    assert_eq!(glyphs(&spec(Sub::Shift(Cover::of(&[5]), -4)), "ae"), "1.0 1.1");
    assert_eq!(glyphs(&spec(Sub::Shift(Cover::of(&[1]), -2)), "a"), "65535.0");
    assert_eq!(glyphs(&spec(Sub::Single(vec![(1, 9), (3, 2)])), "abc"), "9.0 2.1 2.2");
    // 初めに当たった中身だけ
    let two = Lookup::new(1, vec![Sub::Single(vec![(1, 2)]), Sub::Single(vec![(1, 9), (2, 10)])]);
    assert_eq!(glyphs(&gsub(&[0], vec![two]), "ab"), "2.0 10.1");
}

/// 型 2：増やす・1 つ・消す。まとまりは、もとの字のまま。消えた字は、隣のまとまりに入る。
#[test]
fn multiple_substitution() {
    let spec = gsub(&[0], vec![Lookup::new(2, vec![Sub::Lists(vec![(1, vec![10, 11]), (2, vec![]), (3, vec![12])])])]);
    assert_eq!(glyphs(&spec, "abc"), "10.0 11.0 12.2");
    assert_eq!(glyphs(&spec, "bd"), "4.0");
    assert_eq!(glyphs(&spec, "dbbe"), "4.0 5.3");
    assert_eq!(glyphs(&spec, "bb"), "");
    // 増えた字形は、同じ lookup ではもう見ない
    let twice = gsub(&[0], vec![Lookup::new(2, vec![Sub::Lists(vec![(1, vec![1, 1])])])]);
    assert_eq!(glyphs(&twice, "a"), "1.0 1.0");
}

/// 型 3：feature の値が、何番目を選ぶか（ない番号なら替えない）。
#[test]
fn alternate_substitution() {
    let spec = gsub(&[0], vec![Lookup::new(3, vec![Sub::Lists(vec![(1, vec![10, 11, 12])])])]);
    let by = |v| glyphs_by(&spec, "a", Try { features: &[(TEST, v, 0, false)], ..PLAIN });
    assert_eq!([0, 1, 2, 3, 4].map(by), ["1.0", "10.0", "11.0", "12.0", "1.0"]);
}

/// 型 4：書いた順に、初めに合った組。まとまりは、いちばん小さい字。
#[test]
fn ligature_substitution() {
    let spec = |list: Vec<(u16, Vec<u16>)>| gsub(&[0], vec![Lookup::new(4, vec![Sub::Ligatures(vec![(1, list)])])]);
    let long = spec(vec![(10, vec![2, 3]), (11, vec![2]), (12, vec![])]);
    assert_eq!(glyphs(&long, "abcaba"), "10.0 11.3 12.5");
    assert_eq!(glyphs(&spec(vec![(11, vec![2]), (10, vec![2, 3])]), "abc"), "11.0 3.2");
    assert_eq!(glyphs(&long, "cab"), "3.0 11.1");
}

/// 型 4 の間の記号：飛ばした記号は合字の後ろに残り、まとまりは 1 つになる。
#[test]
fn ligatures_skip_marks() {
    let lookup = |flag| Lookup { flag, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2])])])]) };
    let spec = |flag| Spec { gdef: classes(&[(3, 3)]), ..gsub(&[0], vec![lookup(flag)]) };
    assert_eq!(glyphs(&spec(8), "acbcd"), "10.0 3.0 3.3 4.4");
    assert_eq!(glyphs(&spec(0), "acbcd"), "1.0 3.1 2.2 3.3 4.4");
}

/// 飛ばす旗：基本の字形（2）・合字（4）・記号（8）・記号の分類（上の 8 桁）・記号の組（0x10）。
#[test]
fn lookup_flags_choose_what_to_skip() {
    let gdef = GdefSpec {
        classes: Some(Classes::of(&[(3, 1), (4, 2), (5, 3), (6, 3)])),
        mark_classes: Some(Classes::of(&[(5, 1), (6, 2)])),
        mark_sets: Some(vec![Cover::of(&[5]), Cover::of(&[6])]),
        ..GdefSpec::default()
    };
    // 「a?b」が合字になる「?」
    let skips = |flag, filter| {
        let sub = Sub::Ligatures(vec![(1, vec![(10, vec![2])])]);
        let spec =
            Spec { gdef: Some(gdef.clone()), ..gsub(&[0], vec![Lookup { flag, filter, ..Lookup::new(4, vec![sub]) }]) };
        "cdefg".chars().filter(|c| glyphs(&spec, &format!("a{c}b")).starts_with("10")).collect::<String>()
    };
    assert_eq!(skips(0, None), "");
    assert_eq!(skips(2, None), "c");
    assert_eq!(skips(4, None), "d");
    assert_eq!(skips(8, None), "ef");
    assert_eq!(skips(0xe, None), "cdef");
    // 残す記号の分類・組。それ以外の記号を飛ばす。ない組なら、組の旗はないものとみる
    assert_eq!(skips(0x100, None), "f");
    assert_eq!(skips(0x200, None), "e");
    assert_eq!(skips(0, Some(0)), "f");
    assert_eq!(skips(0, Some(1)), "e");
    assert_eq!([skips(0, Some(9)), skips(0x100, Some(9))], ["", "f"]);
    assert_eq!(skips(0x100, Some(1)), "e");
}

/// 型 5 の 3 つの形と、記録の順。
#[test]
fn contextual_substitution() {
    let rest = || vec![single(&[(1, 11), (2, 12)]), single(&[(2, 13), (12, 14)])];
    let spec = |sub| gsub(&[0], [vec![Lookup::new(5, vec![sub])], rest()].concat());
    let rule = |input: &[u16], records: &[(u16, u16)]| Rule {
        input: input.to_vec(),
        records: records.to_vec(),
        ..Rule::default()
    };
    let glyph = spec(Sub::Glyphs(vec![(1, vec![rule(&[2], &[(1, 1), (0, 1), (1, 2)])])]));
    assert_eq!(glyphs(&glyph, "abacb"), "11.0 14.1 1.2 3.3 2.4");
    let of = |list: &[(u16, u16)]| Classes::of(list);
    let class = spec(Sub::Classes(
        Cover::of(&[1, 2]),
        [of(&[]), of(&[(1, 1), (2, 2), (3, 2)]), of(&[])],
        vec![None, Some(vec![rule(&[2], &[(0, 1)])]), Some(vec![rule(&[0], &[(0, 2)])])],
    ));
    // a（分類 1）の次が分類 2（b・c）、b（分類 2）の次が分類 0
    assert_eq!(glyphs(&class, "acabdbd"), "11.0 3.1 11.2 2.3 4.4 13.5 4.6");
    let cover = spec(Sub::Covers([vec![], vec![Cover::of(&[1]), Cover::of(&[2, 3])], vec![]], vec![(0, 1), (1, 1)]));
    assert_eq!(glyphs(&cover, "acab"), "11.0 3.1 11.2 12.3");
}

/// 型 6 の 3 つの形：前の文脈は近い順、後ろの文脈は並びの次から。
#[test]
fn chained_substitution() {
    let spec = |sub| gsub(&[0], vec![Lookup::new(6, vec![sub]), single(&[(1, 11)])]);
    let rule = |back: &[u16], ahead: &[u16]| {
        vec![Rule { back: back.to_vec(), input: vec![2], ahead: ahead.to_vec(), records: vec![(0, 1)] }]
    };
    let hit = "4.0 3.1 11.2 2.3 5.4 6.5";
    let miss = ["cdabef", "dcabfe", "dcabe", "cabef"];
    let check = |sub: Sub| {
        let spec = spec(sub);
        assert_eq!(glyphs(&spec, "dcabef"), hit);
        assert!(miss.iter().all(|t| !glyphs(&spec, t).contains("11.")));
    };
    check(Sub::Glyphs(vec![(1, rule(&[3, 4], &[5, 6]))]));
    let of = |list: &[(u16, u16)]| Classes::of(list);
    let sets = vec![None, Some(rule(&[1, 2], &[1, 2]))];
    let input = of(&[(1, 1), (2, 2)]);
    check(Sub::Classes(Cover::of(&[1]), [of(&[(3, 1), (4, 2)]), input, of(&[(5, 1), (6, 2)])], sets));
    let covers = |list: &[u16]| list.iter().map(|&g| Cover::of(&[g])).collect::<Vec<_>>();
    check(Sub::Covers([covers(&[3, 4]), covers(&[1, 2]), covers(&[5, 6])], vec![(0, 1)]));
}

/// 文脈の中で字形の数が変わると、あとの記録の番号は、変わったあとの並びで数える。
#[test]
fn records_count_the_changed_sequence() {
    let spec = |records: &[(u16, u16)]| {
        let covers = [1, 2, 3].map(|g| Cover::of(&[g])).to_vec();
        let lookups = vec![
            Lookup::new(5, vec![Sub::Covers([vec![], covers, vec![]], records.to_vec())]),
            Lookup::new(2, vec![Sub::Lists(vec![(1, vec![10, 11])])]),
            Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(12, vec![2])])])]),
            single(&[(2, 13), (3, 14), (11, 15)]),
            Lookup::new(2, vec![Sub::Lists(vec![(2, vec![])])]),
        ];
        gsub(&[0], lookups)
    };
    assert_eq!(glyphs(&spec(&[(0, 1), (1, 3)]), "abc"), "10.0 15.0 2.1 3.2");
    assert_eq!(glyphs(&spec(&[(0, 1), (2, 3)]), "abc"), "10.0 11.0 13.1 3.2");
    assert_eq!(glyphs(&spec(&[(0, 2), (1, 3)]), "abc"), "12.0 14.2");
    assert_eq!(glyphs(&spec(&[(1, 4), (1, 3)]), "abc"), "1.0 14.2");
    // 合った並びの外を指す記録と、ない lookup の記録は、何もしない
    assert_eq!(glyphs(&spec(&[(3, 3), (0, 99), (2, 3)]), "abc"), "1.0 2.1 14.2");
    // 合った並びの次から続ける
    assert_eq!(glyphs(&spec(&[(0, 1)]), "abcabc"), "10.0 11.0 2.1 3.2 10.3 11.3 2.4 3.5");
}

/// 型 7 は、どの型でも中身を直に置いたのと同じ。
#[test]
fn extension_substitution() {
    let lookups = |extended| {
        let covers = |list: &[u16]| list.iter().map(|&g| Cover::of(&[g])).collect::<Vec<_>>();
        let lookups = vec![
            Lookup::new(5, vec![Sub::Covers([vec![], covers(&[1, 2]), vec![]], vec![(0, 1)])]),
            single(&[(1, 11)]),
            Lookup::new(2, vec![Sub::Lists(vec![(3, vec![10, 4])])]),
            Lookup::new(4, vec![Sub::Ligatures(vec![(4, vec![(12, vec![5])])])]),
            Lookup::new(8, vec![Sub::Reverse(vec![], vec![(6, 13)], covers(&[7]))]),
        ];
        lookups.into_iter().map(|l| Lookup { extended, ..l }).collect::<Vec<_>>()
    };
    for extended in [false, true] {
        assert_eq!(glyphs(&gsub(&[0, 2, 3, 4], lookups(extended)), "abcefg"), "11.0 2.1 10.2 12.2 13.4 7.5");
    }
}

/// 型 8：終わりから当てるので、置き換えたあとの後ろの字形が文脈になる。
#[test]
fn reverse_chained_substitution() {
    let reverse = |back: &[u16], ahead: &[u16]| {
        let covers = |list: &[u16]| list.iter().map(|&g| Cover::of(&[g])).collect::<Vec<_>>();
        gsub(&[0], vec![Lookup::new(8, vec![Sub::Reverse(covers(back), vec![(1, 2)], covers(ahead))])])
    };
    assert_eq!(glyphs(&reverse(&[], &[2]), "aaba"), "2.0 2.1 2.2 1.3");
    assert_eq!(glyphs(&reverse(&[1], &[]), "aaa"), "1.0 2.1 2.2");
    assert_eq!(glyphs(&reverse(&[3, 4], &[5]), "dcaecda"), "4.0 3.1 2.2 5.3 3.4 4.5 1.6");
}

/// 記録の lookup が字形を減らしても、並びの終わりは、当てた場所より前には来ない（値は `hb-shape` 15.2.0 と同じ）。
#[test]
fn a_shrinking_record_keeps_its_own_place() {
    let first = Sub::Covers([vec![], vec![Cover::of(&[1, 4, 5])], vec![]], vec![(0, 1), (0, 2)]);
    let join = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2, 3])])])]);
    let spec = gsub(&[0], vec![Lookup::new(5, vec![first]), join, single(&[(4, 5), (5, 6)])]);
    assert_eq!(glyphs(&spec, "dabcd"), "5.0 10.1 5.4");
}

/// GDEF に分類のない書体で、合字を 1 → 多で分けた字形は、基本の字形とみなす（値は `hb-shape` 15.2.0 と同じ）。
#[test]
fn split_ligatures_become_bases_without_gdef() {
    let join = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2])])])]);
    let split = Lookup::new(2, vec![Sub::Lists(vec![(10, vec![5, 6])])]);
    let by = |flag| {
        let last = Lookup { flag, ..single(&[(5, 9), (10, 9)]) };
        let whole = glyphs(&gsub(&[0, 1], vec![join.clone(), last.clone()]), "ab");
        [whole, glyphs(&gsub(&[0, 1, 2], vec![join.clone(), split.clone(), last]), "ab")]
    };
    // 飛ばすもの：なし・基本の字形・合字
    assert_eq!(by(0), ["9.0", "9.0 6.0"]);
    assert_eq!(by(2), ["9.0", "5.0 6.0"]);
    assert_eq!(by(4), ["10.0", "9.0 6.0"]);
}

/// 文脈が自分を呼ぶ・互いを呼ぶ表でも、深さと歩数の頭打ちで終わり、字形は残る。
#[test]
fn contexts_that_call_each_other_stop() {
    let call =
        |to: u16| Lookup::new(5, vec![Sub::Covers([vec![], vec![Cover::of(&[1])], vec![]], vec![(0, to), (0, to)])]);
    for lookups in [vec![call(0)], vec![call(1), call(0)]] {
        let (out, seen) = shape(&gsub(&[0], lookups), "aab", PLAIN);
        assert_eq!(out.iter().map(|g| g.glyph).collect::<Vec<_>>(), [1, 1, 2]);
        assert!(seen.exhausted);
    }
    // 記録 1 つで自分を呼ぶだけなら、深さの頭打ちで済む
    let once = Lookup::new(5, vec![Sub::Covers([vec![], vec![Cover::of(&[1])], vec![]], vec![(0, 0), (0, 1)])]);
    let (out, seen) = shape(&gsub(&[0], vec![once, single(&[(1, 9)])]), "ab", PLAIN);
    assert_eq!((out[0].glyph, seen.exhausted), (9, false));
}

/// 入れ子は 64 段まで（値は `hb-shape` 15.2.0 と同じ）。
#[test]
fn nesting_stops_at_the_limit() {
    let call = |to: u16| Sub::Covers([vec![], vec![Cover::of(&[1])], vec![]], vec![(0, to)]);
    let nested =
        |n: u16| gsub(&[0], (1..=n).map(|k| Lookup::new(5, vec![call(k)])).chain([single(&[(1, 9)])]).collect());
    assert_eq!([64, 65].map(|n| glyphs(&nested(n), "a")), ["9.0", "1.0"]);
}

/// 倍々に増やす表は、字形の数の頭打ちで止まる。
#[test]
fn doubling_stops_at_the_limit() {
    let double = Lookup::new(2, vec![Sub::Lists(vec![(1, vec![1, 1])])]);
    let on: Vec<u16> = (0..30).collect();
    let (out, seen) = shape(&gsub(&on, vec![double; 30]), "aa", PLAIN);
    assert!(seen.capped && out.len() <= 2 * 32 + 1024 && out.len() > 512);
}

/// lookup を 1 つも指さない feature は、求めても何も当てない。
#[test]
fn a_feature_without_lookups_does_nothing() {
    let spec = Spec { gsub: layout(&[], vec![single(&[(1, 9)])]), ..Spec::default() };
    assert_eq!(glyphs(&spec, "a"), "1.0");
}
