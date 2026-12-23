//! 文字のある SVG を、書体の集まりといっしょに木を作る段まで通す（sumie::fuzzing::text_ops）。入力のバイトから、書体（壊したものも）・代わりの
//! 並び・整った SVG を組む（`sumie_testkit::text_gen`）。見積もりが実際を下回ったり、払いの勘定が崩れたり、同じ入力で結果が違ったりしたら
//! 落とす（M5 の単位 T）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, text_ops};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never, Resources, StyleDefaults};
use sumie_testkit::text_gen::text_case;

fuzz_target!(|data: &[u8]| {
    let case = text_case(data);
    let sources: Vec<_> = (0u8..)
        .zip(&case.files)
        .map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) })
        .collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).expect("上限の内");
    let style = StyleDefaults { fallback: &case.fallback, fallback_ja: &case.japanese, ..StyleDefaults::USVG };
    if let Check::Violation(what) = text_ops(&case.svg, &Resources::with_fonts(&set), &style).check {
        panic!("text：{what}：{}", String::from_utf8_lossy(&case.svg));
    }
});
