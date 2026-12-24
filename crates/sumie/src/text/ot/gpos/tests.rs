//! GPOS の型と形ごとの試験（表は手作り。答えは OpenType の「GPOS」の章から手で求めた。字形 g の送りは 500＋3g）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use sumie_testkit::font_gen::ot::{Anchor, Classes, Cover, GdefSpec, Lookup, Rule, Spec, Sub, Value, lettered};
use sumie_testkit::font_gen::{VarData, var_store};

use super::{MarkWidths, Placing};
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::GlyphId;
use crate::text::buffer::{Glyph, GlyphPos};
use crate::text::ot::gdef::{BASE, COMBINING, MARK};
use crate::text::ot::tests::{PLAIN, TEST, Try, classes, gpos, layout, places, places_by, point, shape, shape_font};

fn nums(nums: [i16; 4]) -> Value {
    Value { nums, ..Value::default() }
}

/// 型 1：形 1（どれも同じ値）と形 2。値の形の桁にない欄は、並びにない。
#[test]
fn single_adjustment() {
    let spec = |sub| gpos(&[0], vec![Lookup::new(1, vec![sub])]);
    let all = nums([5, 6, 10, 99]);
    assert_eq!(places(&spec(Sub::Value(Cover::of(&[1]), 0xf, all)), "ab"), "1+513@5,6 2+506");
    assert_eq!(places(&spec(Sub::Value(Cover::of(&[1]), 5, all)), "a"), "1+513@5,0");
    assert_eq!(places(&spec(Sub::Value(Cover::of(&[1]), 10, all)), "a"), "1+503@0,6");
    assert_eq!(places(&spec(Sub::Value(Cover::of(&[1]), 0, all)), "a"), "1+503");
    let list = vec![(1, nums([1, 0, 0, 0])), (3, nums([3, 0, -7, 0]))];
    assert_eq!(places(&spec(Sub::Values(5, list)), "abc"), "1+503@1,0 2+506 3+502@3,0");
}

/// 型 2 の形 1：2 つ目にも値の欄があれば、2 つ目は次の組の 1 つ目にならない。
#[test]
fn pair_adjustment() {
    let spec = |formats, list| gpos(&[0], vec![Lookup::new(2, vec![Sub::Pairs(formats, list)])]);
    let adv = Value::advance;
    let list = vec![(1, vec![(2, adv(-50), adv(-5))]), (2, vec![(1, adv(-20), adv(0)), (3, adv(9), adv(0))])];
    assert_eq!(places(&spec([4, 0], list.clone()), "abacb"), "1+453 2+486 1+503 3+509 2+506");
    assert_eq!(places(&spec([4, 4], list.clone()), "abab"), "1+453 2+501 1+453 2+501");
    assert_eq!(places(&spec([0, 4], list), "ab"), "1+503 2+501");
}

/// 型 2 の形 2：分類の組。1 つ目がカバレッジにあれば、値が 0 でも、後ろの中身は見ない。
#[test]
fn class_pair_adjustment() {
    let zero = Value::default();
    let rows = vec![vec![(zero, zero); 2], vec![(zero, zero), (Value::advance(-30), zero)]];
    let two = [Classes::of(&[(1, 1), (2, 1)]), Classes::of(&[(2, 1), (4, 1)])];
    let class = Sub::PairClasses([4, 0], Cover::of(&[1, 3]), two, rows);
    let later =
        Sub::Pairs([4, 0], vec![(1, vec![(3, Value::advance(-99), zero)]), (5, vec![(3, Value::advance(-9), zero)])]);
    let spec = gpos(&[0], vec![Lookup::new(2, vec![class, later])]);
    assert_eq!(places(&spec, "abadcb"), "1+473 2+506 1+473 4+512 3+509 2+506");
    assert_eq!(places(&spec, "acec"), "1+503 3+509 5+506 3+509");
}

/// 組の間の記号は、旗があれば飛ばす。
#[test]
fn pairs_skip_marks() {
    let list = vec![(1, vec![(2, Value::advance(-50), Value::default())])];
    let spec = |flag| Spec {
        gdef: classes(&[(3, 3)]),
        ..gpos(&[0], vec![Lookup { flag, ..Lookup::new(2, vec![Sub::Pairs([4, 0], list.clone())]) }])
    };
    assert_eq!(places(&spec(8), "acb"), "1+453 3+0 2+506");
    assert_eq!(places(&spec(0), "acb"), "1+503 3+0 2+506");
}

/// 型 3：前の字形の送りを出口まで、今の字形を入口から。縦は、旗（1）がなければ頭の字形、あれば終わりの字形が並びの線に残る。
#[test]
fn cursive_attachment() {
    let list = vec![(1, None, point(400, 50)), (2, point(10, 20), point(450, 5)), (3, point(-3, 1), None)];
    let spec = |flag| gpos(&[0], vec![Lookup { flag, ..Lookup::new(3, vec![Sub::Cursive(list.clone())]) }]);
    assert_eq!(places(&spec(0), "ab"), "1+400 2+496@-10,30");
    assert_eq!(places(&spec(0), "abcb"), "1+400 2+440@-10,30 3+512@3,34 2+506");
    assert_eq!(places(&spec(1), "ab"), "1+400@0,-30 2+496@-10,0");
    assert_eq!(places(&spec(1), "abc"), "1+400@0,-34 2+440@-10,-4 3+512@3,0");
    // 入口か出口のない所では切れる
    assert_eq!(places(&spec(0), "acb"), "1+400 3+512@3,49 2+506");
    assert_eq!(places(&spec(0), "cb"), "3+509 2+506");
}

fn mark_spec(kind: u16, sub: Sub) -> Spec {
    Spec { gdef: classes(&[(3, 3), (4, 3)]), ..gpos(&[0], vec![Lookup::new(kind, vec![sub])]) }
}

/// 型 4：記号の点を、前の基本の字形の点に重ねる（送りの分は引く）。間の記号は飛ばす。点がなければ付けない。
#[test]
fn mark_to_base_attachment() {
    let marks = vec![(3, 0, Anchor::new(100, 20)), (4, 1, Anchor::new(0, 0))];
    let bases = vec![(1, vec![point(250, 700), None]), (2, vec![point(0, 0), point(7, 8)])];
    let spec = mark_spec(4, Sub::Marks(2, marks, bases));
    assert_eq!(places(&spec, "ac"), "1+503 3+0@-353,680");
    assert_eq!(places(&spec, "acc"), "1+503 3+0@-353,680 3+0@-353,680");
    assert_eq!(places(&spec, "ad"), "1+503 4+0");
    assert_eq!(places(&spec, "abd"), "1+503 2+506 4+0@-499,8");
    assert_eq!(places(&spec, "ca"), "3+0 1+503");
    assert_eq!(places(&spec, "ec"), "5+515 3+0");
}

/// 1 → 多で増えた字形には、1 つ目に付く。
#[test]
fn marks_attach_to_the_first_of_a_sequence() {
    let marks = vec![(3, 0, Anchor::new(0, 0))];
    let bases = vec![(10, vec![point(1, 2)]), (11, vec![point(3, 4)])];
    let split = |to: Vec<u16>| Spec {
        gsub: layout(&[0], vec![Lookup::new(2, vec![Sub::Lists(vec![(1, to)])])]),
        ..mark_spec(4, Sub::Marks(1, marks.clone(), bases.clone()))
    };
    assert_eq!(places(&split(vec![10, 12]), "ac"), "10+530 12+536 3+0@-1065,2");
    // 2 つ目からは、カバレッジにあるときだけ付く
    assert_eq!(places(&split(vec![12, 11]), "ac"), "12+536 11+533 3+0@-530,4");
}

/// 型 5：記号は、もとの字の順の部分に付く。合字の終わりの字よりあとの記号は、終わりの部分に付く。
#[test]
fn mark_to_ligature_attachment() {
    let ligature = Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2])])])]) };
    let marks = vec![(3, 0, Anchor::new(10, 0))];
    let parts = vec![vec![point(100, 700)], vec![point(300, 600)]];
    let spec =
        Spec { gsub: layout(&[0], vec![ligature]), ..mark_spec(5, Sub::MarkLigatures(1, marks, vec![(10, parts)])) };
    assert_eq!(places(&spec, "acbc"), "10+530 3+0@-440,700 3+0@-240,600");
    assert_eq!(places(&spec, "abc"), "10+530 3+0@-240,600");
    assert_eq!(places(&spec, "acb"), "10+530 3+0@-440,700");
    // 合字のあとに別の字があれば、その字に付くもの（カバレッジになければ付かない）
    assert_eq!(places(&spec, "abec"), "10+530 5+515 3+0");
}

/// 型 6：記号を、すぐ前の記号に付ける。合字の別の部分に付いた記号どうしは付けない。
#[test]
fn mark_to_mark_attachment() {
    let base =
        Sub::Marks(1, vec![(3, 0, Anchor::new(100, 20))], vec![(1, vec![point(250, 700)]), (10, vec![point(0, 0)])]);
    let stack = Sub::Marks(1, vec![(4, 0, Anchor::new(20, 0))], vec![(3, vec![point(50, 300)])]);
    let lookups = vec![Lookup::new(4, vec![base]), Lookup::new(6, vec![stack])];
    let ligature = Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(10, vec![2])])])]) };
    let spec = Spec { gdef: classes(&[(3, 3), (4, 3)]), gsub: layout(&[0], vec![ligature]), ..gpos(&[0, 1], lookups) };
    assert_eq!(places(&spec, "acd"), "1+503 3+0@-353,680 4+0@-323,980");
    assert_eq!(places(&spec, "aecd"), "1+503 5+515 3+0 4+0@30,300");
    // 同じ部分・別の部分
    assert_eq!(places(&spec, "acdb"), "10+530 3+0@-630,-20 4+0@-600,280");
    assert_eq!(places(&spec, "acbd"), "10+530 3+0@-630,-20 4+0");
}

/// 型 7・8（文脈）と 9（位置の先に置いた中身）。
#[test]
fn contextual_positioning() {
    let covers = |list: &[u16]| list.iter().map(|&g| Cover::of(&[g])).collect::<Vec<_>>();
    let value = Lookup::new(1, vec![Sub::Value(Cover::of(&[1, 2]), 4, Value::advance(100))]);
    let spec = |kind, sub, extended| {
        let context = Lookup { extended, ..Lookup::new(kind, vec![sub]) };
        gpos(&[0], vec![context, Lookup { extended, ..value.clone() }])
    };
    let rule = Rule { back: vec![], input: vec![2], ahead: vec![], records: vec![(1, 1)] };
    for extended in [false, true] {
        let flat = Sub::Glyphs(vec![(1, vec![rule.clone()])]);
        assert_eq!(places(&spec(7, flat, extended), "abb"), "1+503 2+606 2+506");
        let chain = Sub::Covers([covers(&[3]), covers(&[1]), covers(&[2])], vec![(0, 1)]);
        assert_eq!(places(&spec(8, chain, extended), "abcab"), "1+503 2+506 3+509 1+603 2+506");
    }
}

/// 値と点の可変の差分（座標 0.5 で半分）。
#[test]
fn variable_values() {
    let store = var_store(
        1,
        &[vec![[0, 16384, 16384]]],
        &[VarData { long: false, words: 1, regions: vec![0], rows: vec![vec![100], vec![-41]] }],
    );
    let gdef = GdefSpec { classes: Some(Classes::of(&[(3, 3)])), store: Some(store), ..GdefSpec::default() };
    let at = |v: Value| Lookup::new(1, vec![Sub::Value(Cover::of(&[1]), 0x44, v)]);
    let value = Value { nums: [0, 0, 10, 0], vars: [None, None, Some((0, 0)), None] };
    let mark = Anchor { format: 3, at: [100, 20], vars: [Some((0, 1)), Some((0, 0))] };
    let marks = Sub::Marks(1, vec![(3, 0, mark)], vec![(1, vec![point(250, 700)])]);
    let spec = Spec { gdef: Some(gdef), ..gpos(&[0, 1], vec![at(value), Lookup::new(4, vec![marks])]) };
    let by = |c: i16| places_by(&spec, "ac", Try { coords: &[c], ..PLAIN });
    assert_eq!(by(0), "1+513 3+0@-363,680");
    assert_eq!(by(16384), "1+613 3+0@-422,580");
    // 100 − 20.5 = 79.5。250 − 79.5 = 170.5 は大きい方へ丸めて 171
    assert_eq!(by(8192), "1+563 3+0@-392,630");
}

/// 行を読まない差分の番号（何も指さない 0xFFFF・ない表・ない行）は、歩数を使わない。読む番号は、列の数だけ使う。
#[test]
fn deltas_that_read_nothing_are_free() {
    let regions = vec![vec![[0, 16384, 16384]]; 5];
    let rows = vec![vec![100; 5]; 2];
    let store = var_store(1, &regions, &[VarData { long: false, words: 5, regions: (0..5).collect(), rows }]);
    let by = |at| {
        let value = Value { nums: [0, 0, 10, 0], vars: [None, None, at, None] };
        let gdef =
            GdefSpec { classes: Some(Classes::of(&[(3, 3)])), store: Some(store.clone()), ..GdefSpec::default() };
        let lookup = Lookup::new(1, vec![Sub::Value(Cover::of(&[1]), 0x44, value)]);
        let (out, seen) =
            shape(&Spec { gdef: Some(gdef), ..gpos(&[0], vec![lookup]) }, "a", Try { coords: &[16384], ..PLAIN });
        (out.first().map(|g| g.advance[0]), seen.steps)
    };
    let (plain, free) = by(None);
    assert_eq!(plain, Some(513));
    assert_eq!(by(Some((0, 1))), (Some(1013), free + 5));
    for at in [(0xffff, 0xffff), (0, 0xffff), (0, 2), (1, 0)] {
        assert_eq!(by(Some(at)), (Some(513), free), "{at:?}");
    }
}

/// つなぎの向きが途中で変わって、結びが輪になりうる並びでも終わる。
#[test]
fn cursive_links_do_not_loop() {
    let list = (1..=4).map(|g| (g, point(1, 2), point(30, 40))).collect::<Vec<_>>();
    let one = |flag| Lookup { flag, ..Lookup::new(3, vec![Sub::Cursive(list.clone())]) };
    let spec = gpos(&[0, 1, 2], vec![one(0), one(1), one(0)]);
    // 3 つ目の lookup が、頭の字形を根に戻す
    assert_eq!(places(&spec, "abcd"), places(&gpos(&[0, 1, 2], vec![one(0), one(0), one(0)]), "abcd"));
}

/// 字形 `m` を、字形 `b` の点 (x, y) に付ける型 4 の lookup。
fn onto(m: u16, b: u16, x: i16, y: i16) -> Lookup {
    Lookup::new(4, vec![Sub::Marks(1, vec![(m, 0, Anchor::new(0, 0))], vec![(b, vec![point(x, y)])])])
}

/// 字形 `g` を (x, y) だけ動かす型 1 の lookup。
fn moved(g: u16, x: i16, y: i16) -> Lookup {
    Lookup::new(1, vec![Sub::Value(Cover::of(&[g]), 3, nums([x, y, 0, 0]))])
}

/// 前の字形の出口の高さ `y` に、次の字形の入口（高さ 0）を重ねる型 3 の lookup。
fn linked(flag: u16, pairs: &[(u16, u16, i16)]) -> Lookup {
    let row = |g: u16| {
        let entry = pairs.iter().find(|p| p.1 == g).and_then(|_| point(0, 0));
        (g, entry, pairs.iter().find(|p| p.0 == g).and_then(|p| point(500, p.2)))
    };
    let rows = (1..=8).map(row).filter(|r| r.1.is_some() || r.2.is_some()).collect();
    Lookup { flag, ..Lookup::new(3, vec![Sub::Cursive(rows)]) }
}

/// lookup を順に全部当てたあとの、縦のずれの並び。
fn heights(gdef: Option<GdefSpec>, lookups: Vec<Lookup>, text: &str) -> Vec<i32> {
    let on: Vec<u16> = (0..lookups.len() as u16).collect();
    shape(&Spec { gdef, ..gpos(&on, lookups) }, text, PLAIN).0.iter().map(|g| g.offset[1]).collect()
}

/// 記号の縦の位置は、付けた時点の相手の位置（つなぎの鎖の分も足す）で決まり、あとで相手が動いても変わらない。値は、どれも本家の
/// HarfBuzz（`hb-shape` 15.2.0）のもの。Chrome 159 で描いても同じ（harfrust は、あとの動きも足す）。
#[test]
fn marks_keep_the_height_they_were_attached_at() {
    let on = |lookups| heights(None, lookups, "abc");
    let (cb, ba, up) = (onto(3, 2, 10, 100), onto(2, 1, 20, 1000), moved(2, 3, 7));
    assert_eq!(on(vec![ba.clone(), cb.clone()]), [0, 1000, 1100]);
    assert_eq!(on(vec![cb.clone(), ba.clone()]), [0, 1000, 100]);
    assert_eq!(on(vec![up.clone(), cb.clone()]), [0, 7, 107]);
    assert_eq!(on(vec![cb.clone(), up]), [0, 7, 100]);
    assert_eq!(on(vec![ba, cb.clone(), moved(1, 3, 7)]), [7, 1000, 1100]);
    let chain = linked(0, &[(1, 2, 1000)]);
    assert_eq!(on(vec![chain.clone(), cb.clone()]), [0, 1000, 1100]);
    assert_eq!(on(vec![cb.clone(), chain]), [0, 1000, 100]);
    // 横は、いつも相手に付いて動く
    assert_eq!(places(&gpos(&[0, 1], vec![cb, moved(2, 3, 7)]), "abc"), "1+503 2+506@3,7 3+509@-493,100");
}

/// つなぎが輪になったとき、記号の縦の位置は、並びの長さと同じ数の字形を足して止まる（値は本家の HarfBuzz のもの）。
#[test]
fn heights_stop_on_a_loop_of_links() {
    let gdef = || classes(&[(2, 1), (5, 3)]);
    let ring = || vec![linked(2, &[(1, 3, 40)]), linked(0, &[(1, 2, 1000), (2, 3, 20000)])];
    let with = |more: Vec<Lookup>| [ring(), more].concat();
    assert_eq!(heights(gdef(), ring(), "abc"), [20920, 960, 20960]);
    assert_eq!(heights(gdef(), with(vec![onto(5, 3, 0, 1)]), "abce"), [20920, 960, 20960, 40961]);
    let tail = with(vec![linked(0, &[(3, 4, 300)]), onto(5, 4, 0, 1)]);
    assert_eq!(heights(gdef(), tail, "abcde"), [20920, 960, 20960, 21260, 41261]);
}

/// つなぎの縦は、2 つの点の差を取ってから丸める（本家と同じ。harfrust は 1 つずつ丸める）。横は 1 つずつ。
#[test]
fn cursive_heights_round_once() {
    let rows = (0..8).map(|k| vec![k]).collect();
    let store = var_store(1, &[vec![[0, 16384, 16384]]], &[VarData { long: false, words: 1, regions: vec![0], rows }]);
    let at = |x, k| Some(Anchor { format: 3, at: [x, x / 3], vars: [Some((0, k)), Some((0, k))] });
    let one = |entry, exit| {
        let list = vec![(1, None, at(300, exit)), (2, at(0, entry), None)];
        let gdef =
            GdefSpec { classes: Some(Classes::of(&[(8, 1)])), store: Some(store.clone()), ..GdefSpec::default() };
        let spec = Spec { gdef: Some(gdef), ..gpos(&[0], vec![Lookup::new(3, vec![Sub::Cursive(list)])]) };
        places_by(&spec, "ab", Try { coords: &[2048], ..PLAIN })
    };
    assert_eq!(one(1, 5), "1+301 2+506@0,100");
    assert_eq!(one(5, 2), "1+300 2+505@-1,100");
    assert_eq!(one(1, 7), "1+301 2+506@0,101");
}

/// 見えない字の送りは、結びを足し込む前に 0 にする：間に見えない字があっても、記号は相手の点から動かない。
#[test]
fn hidden_advances_go_before_the_marks_are_placed() {
    let spec = Spec { gdef: classes(&[(3, 3)]), ..gpos(&[0], vec![onto(3, 1, 10, 100)]) };
    let run = |hide| shape_font(spec.tables(lettered(&['a', '\u{2060}', 'c'], 24)).build(), "a\u{2060}c", hide);
    assert_eq!(run(true), [(1, 503, [0, 0]), (3, 0, [-493, 100])]);
    assert_eq!(run(false), [(1, 503, [0, 0]), (2, 506, [0, 0]), (3, 0, [-999, 100])]);
}

/// feature を切った字は、記号の相手に数える：その字にも、その前の字にも付けない。
#[test]
fn marks_stop_at_a_base_that_is_switched_off() {
    let spec = Spec { gdef: classes(&[(3, 3)]), ..gpos(&[0], vec![onto(3, 1, 10, 100)]) };
    let by = |ranges: &[([u8; 4], u32, u32, u32)], text| {
        places_by(&spec, text, Try { features: &[(TEST, 1, 0, true)], ranges, ..PLAIN })
    };
    assert_eq!(by(&[], "ac"), "1+503 3+0@-493,100");
    assert_eq!(by(&[(TEST, 0, 1, 0)], "ac"), "1+503 3+0");
    assert_eq!(by(&[(TEST, 1, 2, 0)], "aac"), "1+503 1+503 3+0");
    assert_eq!(by(&[(TEST, 0, 1, 0)], "aac"), "1+503 1+503 3+0@-493,100");
}

/// 1 → 多で増えた字形の 2 つ目からは、型 5 でも、カバレッジにあるときだけ相手になる。型 4 と違い、すぐ前の字形は見ない。
#[test]
fn later_glyphs_of_a_sequence_are_passed_over() {
    let split = |to: Vec<u16>| layout(&[0], vec![Lookup::new(2, vec![Sub::Lists(vec![(1, to)])])]);
    let on = |kind, gsub, base: u16| {
        let marks = vec![(3, 0, Anchor::new(0, 0))];
        let sub = if kind == 4 {
            Sub::Marks(1, marks, vec![(base, vec![point(10, 100)])])
        } else {
            Sub::MarkLigatures(1, marks, vec![(base, vec![vec![point(10, 100)]])])
        };
        let gdef = classes(&[(3, 3), (15, 3)]);
        places(&Spec { gdef, gsub, ..gpos(&[0], vec![Lookup::new(kind, vec![sub])]) }, "bac")
    };
    for kind in [4, 5] {
        assert_eq!(on(kind, split(vec![13, 14]), 13), "2+506 13+539 14+542 3+0@-1071,100");
        assert_eq!(on(kind, split(vec![13, 14]), 14), "2+506 13+539 14+542 3+0@-532,100");
    }
    // 1 つ目が記号なら、型 4 は 2 つ目で止まり、型 5 はその前の字形まで進む
    assert_eq!(on(4, split(vec![15, 14]), 2), "2+506 15+0 14+542 3+0");
    assert_eq!(on(5, split(vec![15, 14]), 2), "2+506 15+0 14+542 3+0@-1038,100");
}

/// 値の記録の形の、上の 8 桁（予約）は数えない：記録の大きさにも、2 つ目の字形を動かしたかにも。
#[test]
fn reserved_bits_of_a_value_format_do_not_count() {
    let list = |format| Sub::Values(format, vec![(1, Value::advance(20)), (2, Value::advance(30))]);
    for format in [4, 0x204, 0xff04] {
        assert_eq!(places(&gpos(&[0], vec![Lookup::new(1, vec![list(format)])]), "ab"), "1+523 2+536", "{format:x}");
    }
    let pairs = vec![(1, vec![(1, Value::advance(20), Value::default()), (2, Value::advance(30), Value::default())])];
    for second in [0, 0x100] {
        let sub = Sub::Pairs([4, second], pairs.clone());
        assert_eq!(places(&gpos(&[0], vec![Lookup::new(2, vec![sub])]), "aab"), "1+523 1+533 2+506", "{second:x}");
    }
}

/// 合字の部分ごとの点（横は 100×部分、縦は部分）を持つ書体：字形 10 は 2 つ、11 は 5 つの部分。記号は字形 3・4・13。
fn parted(lookups: Vec<Lookup>) -> Spec {
    let parts = |n: i16| (1..=n).map(|k| vec![point(100 * k, k)]).collect::<Vec<_>>();
    let marks = vec![(3, 0, Anchor::new(0, 0)), (4, 0, Anchor::new(0, 0)), (13, 0, Anchor::new(0, 0))];
    let sub = Sub::MarkLigatures(1, marks, vec![(10, parts(2)), (11, parts(5))]);
    let on: Vec<u16> = (0..lookups.len() as u16).collect();
    Spec {
        gdef: classes(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 1), (6, 1), (7, 1), (10, 2), (11, 2), (13, 3)]),
        gsub: layout(&on, lookups),
        ..gpos(&[0], vec![Lookup::new(5, vec![sub])])
    }
}

/// 置き換えの後の、「番号」か、記号なら「番号:付いた部分」の並び（部分は、点の縦の位置）。
fn attached(lookups: Vec<Lookup>, text: &str) -> String {
    let one = |g: &crate::fuzzing::ShapedGlyph| match g.offset[1] {
        0 => g.glyph.to_string(),
        part => format!("{}:{part}", g.glyph),
    };
    shape(&parted(lookups), text, PLAIN).0.iter().map(one).collect::<Vec<_>>().join(" ")
}

/// `first` と `rest` を `to` にまとめる（記号は飛ばす）。
fn join(first: u16, rest: &[u16], to: u16) -> Lookup {
    Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(first, vec![(to, rest.to_vec())])])]) }
}

fn split(from: u16, to: &[u16]) -> Lookup {
    Lookup::new(2, vec![Sub::Lists(vec![(from, to.to_vec())])])
}

/// 合字をさらに合字にまとめても、間と後ろの記号は、もとの字の部分に付いたまま（値は `hb-shape` 15.2.0 と同じ）。
#[test]
fn marks_keep_their_part_in_nested_ligatures() {
    let nested = || vec![join(1, &[2], 10), join(10, &[5, 10], 11)];
    assert_eq!(attached(nested(), "acbdecadbc"), "11 3:1 4:2 3:3 4:4 3:5");
    assert_eq!(attached(nested(), "abeabc"), "11 3:5");
    assert_eq!(attached(nested(), "acbeabcd"), "11 3:1 3:5 4:5");
    // 記号だけの合字は、1 つ目の記号の部分に付く
    let marks = |flag| Lookup { flag, ..Lookup::new(4, vec![Sub::Ligatures(vec![(3, vec![(13, vec![4])])])]) };
    assert_eq!(attached(vec![join(1, &[2], 10), marks(0)], "acdb"), "10 13:1");
    assert_eq!(attached(vec![join(1, &[2], 10), marks(4)], "acbd"), "10 13:1");
    assert_eq!(attached(vec![join(1, &[2], 10), marks(0)], "abcd"), "10 13:2");
}

/// 文脈の記録が前の場所へ戻ったら、記号の付く相手を探し直す（値は `hb-shape` 15.2.0 と同じ）。
#[test]
fn records_that_go_back_look_for_the_base_again() {
    let sub = Sub::Marks(1, vec![(3, 0, Anchor::new(0, 0))], vec![(1, vec![point(10, 300)])]);
    let four = [1, 3, 1, 3].map(|g| Cover::of(&[g])).to_vec();
    let back = Sub::Covers([vec![], four, vec![]], vec![(3, 1), (1, 1)]);
    let spec = Spec {
        gdef: classes(&[(1, 1), (3, 3)]),
        ..gpos(&[0], vec![Lookup::new(7, vec![back]), Lookup::new(4, vec![sub])])
    };
    assert_eq!(places(&spec, "acac"), "1+503 3+0@-493,300 1+503 3+0@-493,300");
}

/// 1 → 多で増えた 2 つ目からの字形は、合字の 2 番目からにまとめるとき、部分に数えない（値は `hb-shape` 15.2.0・Chrome 159 と同じ）。
#[test]
fn later_glyphs_of_a_sequence_are_not_parts() {
    assert_eq!(attached(vec![split(1, &[5, 6]), join(5, &[6, 2], 10)], "acb"), "10 3:1");
    let twice = || vec![split(2, &[5, 5]), join(1, &[5, 5], 10), join(10, &[7], 11)];
    assert_eq!(attached(twice(), "abcg"), "11 3:2");
    let thrice = || vec![split(1, &[5, 6, 5]), join(5, &[6, 5], 10), join(10, &[7], 11)];
    assert_eq!(attached(thrice(), "acg"), "11 3:1");
    assert_eq!(attached(thrice(), "agc"), "11 3:5");
    let marked = vec![split(2, &[3, 5]), join(1, &[5], 10), join(10, &[7], 11)];
    assert_eq!(attached(marked, "abdg"), "11 3:1 4:1");
}

/// どの字形を記号とみるかは、文字の種類で違う（値は、`a U+0301 b` を `hb-shape` 15.2.0 の `--script` を変えて組んだものと同じ）。
#[test]
fn scripts_choose_which_marks_lose_their_advance() {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    // GDEF がふつうの字に分類した記号・GDEF の記号で、（ずれ, 送り）。3 つ目は、GPOS のある書体の GDEF の記号
    let drop = |by_class, by_char| {
        [(BASE, true), (MARK, true), (MARK, false)].map(|(class, pull)| {
            let mut glyphs = [Glyph::new(GlyphId(1), 0), Glyph::new(GlyphId(3), 1)];
            (glyphs[0].flags, glyphs[1].flags) = (BASE, class | COMBINING);
            let mut pos = [503, 509].map(|x_advance| GlyphPos { x_advance, ..GlyphPos::default() });
            let mut placing = Placing::new(&budget, &glyphs, &mut pos, false).unwrap();
            placing.drop_mark_advances(&budget, MarkWidths { by_class, by_char }, pull).unwrap();
            placing.finish(&budget).unwrap();
            assert_eq!(pos[0].x_advance, 503);
            (pos[1].x_offset, pos[1].x_advance)
        })
    };
    let (kept, pulled, zero) = ((0, 509), (-509, 0), (0, 0));
    assert_eq!(drop(true, true), [pulled, pulled, zero], "latn");
    assert_eq!(drop(true, false), [kept, pulled, zero], "thai");
    assert_eq!(drop(false, true), [pulled, pulled, kept], "hang");
    assert_eq!(drop(false, false), [kept, kept, kept], "deva");
}
