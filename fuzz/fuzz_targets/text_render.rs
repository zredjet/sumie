//! 文字のある SVG を、書体の集まりといっしょに描く段まで通す（sumie::fuzzing::text_render_ops）。頭の 4 バイトは倍率と範囲、残りから書体
//! （壊したものも）と整った SVG を組む（`sumie_testkit::text_gen`）。見積もりが通ったのに断ったり、範囲の描画が全体と違ったり、段が
//! 見積もりを超えたりしたら落とす（M5 の単位 P2）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, text_render_ops};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never, Resources, StyleDefaults};
use sumie_testkit::text_gen::text_case;

fuzz_target!(|data: &[u8]| {
    let (head, rest) = data.split_at(data.len().min(4));
    let case = text_case(rest);
    let mut input = head.to_vec();
    input.resize(4, 0);
    input.extend_from_slice(&case.svg);
    let sources: Vec<_> = (0u8..)
        .zip(&case.files)
        .map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) })
        .collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).expect("上限の内");
    let style = StyleDefaults { fallback: &case.fallback, fallback_ja: &case.japanese, ..StyleDefaults::USVG };
    if let Check::Violation(what) = text_render_ops(&input, &Resources::with_fonts(&set), &style).check {
        panic!("text_render：{what}：{:?} {}", &input[..4], String::from_utf8_lossy(&case.svg));
    }
});
