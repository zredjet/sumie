//! GPOS の型と形ごとの試験（表は手作り。答えは OpenType の「GPOS」の章から手で求めた。字形 g の送りは 500＋3g）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use sumie_testkit::font_gen::ot::{Anchor, Classes, Cover, GdefSpec, Lookup, Rule, Spec, Sub, Value};
use sumie_testkit::font_gen::{VarData, var_store};

use crate::text::ot::tests::{PLAIN, Try, classes, gpos, layout, places, places_by, point};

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

/// つなぎの向きが途中で変わって、結びが輪になりうる並びでも終わる。
#[test]
fn cursive_links_do_not_loop() {
    let list = (1..=4).map(|g| (g, point(1, 2), point(30, 40))).collect::<Vec<_>>();
    let one = |flag| Lookup { flag, ..Lookup::new(3, vec![Sub::Cursive(list.clone())]) };
    let spec = gpos(&[0, 1, 2], vec![one(0), one(1), one(0)]);
    // 3 つ目の lookup が、頭の字形を根に戻す
    assert_eq!(places(&spec, "abcd"), places(&gpos(&[0, 1, 2], vec![one(0), one(0), one(0)]), "abcd"));
}
