//! AAT の組版（`morx`・`kerx`・`ankr`・Apple の `kern`・`trak`。sumie::fuzzing::aat_shape）を、組み立て器の書体の種から通す。頭の 3 バイトで
//! 求める feature・大きさ・字の数と言語と向きを選び、続きが字、残りが書体（`sumie_testkit::font_gen::aat::Case`）。字形が頭打ちより増えたり、
//! 消した字形が残ったり、まとまりが入力の外を指したり、手間が見積もりの式を超えたり、同じ入力で違う結果になったりしたら落とす（M5 の単位 K・M6 の単位 M）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{AatInput, Check, aat_shape};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never};
use sumie_testkit::font_gen::aat::Case;

fuzz_target!(|data: &[u8]| {
    let Some(case) = Case::read(data) else { return };
    let source = FontSource { key: FontKey([7; 32]), data: Arc::new(case.font.to_vec()) };
    let Ok(set) = FontSet::new(&[source], &FontLimits::DEFAULT, &Never) else { return };
    let input = AatInput {
        text: &case.text,
        features: &case.features,
        lang: case.lang,
        classes: &case.classes,
        point_size: Some(case.size),
        rtl: case.rtl,
        turned: case.turned,
    };
    let one = || {
        let mut glyphs = Vec::new();
        (aat_shape(&set, 0, &input, &Never, &mut |g| glyphs.push(g)), glyphs)
    };
    let first = one();
    if let Check::Violation(what) = first.0.check {
        panic!("shape_aat：{what}");
    }
    assert!(first == one(), "shape_aat：同じ入力で違う結果");
});
