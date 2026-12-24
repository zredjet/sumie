//! 右から左とつながる文字の組版（sumie::fuzzing::shape_joined）を通す。入力のバイトから、書体 1 つと、1 つの区切りにする文・その前後の字・
//! 文字の種類・向きを組む（`sumie_testkit::font_gen::join::join_case`）。まとまりが見える順に並ばなかったり、裏返す区切りでないものを
//! 断ったり、覚えで答えが変わったり、勘定が崩れたりしたら落とす（M6 の単位 J）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, JoinedText, shape_joined};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never};
use sumie_testkit::font_gen::join::join_case;

fuzz_target!(|data: &[u8]| {
    let case = join_case(data);
    let sources = [FontSource { key: FontKey([0; 32]), data: Arc::new(case.file) }];
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).expect("上限の内");
    let text = JoinedText {
        parts: case.parts.each_ref().map(Vec::as_slice),
        cuts: &case.cuts,
        script: case.script,
        rtl: case.rtl,
        language: case.language,
        features: case.features,
        size: case.size,
    };
    if let Check::Violation(what) = shape_joined(&set, &text).check {
        panic!("shape_join：{what}");
    }
});
