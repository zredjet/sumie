//! 書体の選び方と代わりの書体（sumie::fuzzing::font_select）を通す。入力のバイトから、書体の集まり・代わりの並び・問い（名前・太さ・幅・
//! 傾き・言語・文字）を組む（`sumie_testkit::font_gen::select_case`）。選んだ書体が、覚えを捨てて選んだものや、CSS の照合を書いてある
//! とおりに段ごとに絞る別の書き方の答えと違ったり、勘定が崩れたりしたら落とす（M5 の単位 F）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, FontQuery, FontSlope, font_select};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::font_gen::{SelectSlope, select_case};

fuzz_target!(|data: &[u8]| {
    let case = select_case(data);
    let sources: Vec<_> = (0u8..)
        .zip(&case.files)
        .map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) })
        .collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).expect("上限の内");
    let queries: Vec<FontQuery<'_>> = case
        .queries
        .iter()
        .map(|q| FontQuery {
            families: &q.families,
            weight: q.weight,
            stretch: q.stretch,
            slope: match q.slope {
                SelectSlope::Normal => FontSlope::Normal,
                SelectSlope::Italic => FontSlope::Italic,
                SelectSlope::Oblique(a) => FontSlope::Oblique(a),
            },
            language: q.language,
            text: &q.text,
        })
        .collect();
    let style = StyleDefaults {
        fallback: &case.fallback,
        fallback_ja: &case.languages[0],
        fallback_zh_hans: &case.languages[1],
        fallback_zh_hant: &case.languages[2],
        fallback_ko: &case.languages[3],
        ..StyleDefaults::USVG
    };
    if let Check::Violation(what) = font_select(&set, &style, &queries).check {
        panic!("font_select：{what}");
    }
});
