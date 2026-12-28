//! 組版の区切りと正規化（sumie::fuzzing::shape_items）を通す。入力のバイトから、書体の集まり・代わりの並び・`text` 1 つ分の文（値の組と字）を
//! 組む（`sumie_testkit::font_gen::item::item_case`）。文字の種類の区切り・まとまりごとの書体・詰める約物が、別の書き方の答えと違ったり、
//! 正規化のあとの字がもとの字と正準に同じでなかったり、勘定が崩れたりしたら落とす（M5 の単位 H）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, FontQuery, FontSlope, ItemSpan, ItemValues, shape_items};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::font_gen::SelectSlope;
use sumie_testkit::font_gen::item::item_case;

fuzz_target!(|data: &[u8]| {
    let case = item_case(data);
    let sources: Vec<_> = (0u8..)
        .zip(&case.files)
        .map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) })
        .collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).expect("上限の内");
    let spans: Vec<ItemSpan<'_>> = case
        .spans
        .iter()
        .map(|s| ItemSpan {
            font: FontQuery {
                families: &s.families,
                weight: s.weight,
                stretch: s.stretch(),
                slope: match s.slope {
                    SelectSlope::Normal => FontSlope::Normal,
                    SelectSlope::Italic => FontSlope::Italic,
                    SelectSlope::Oblique(a) => FontSlope::Oblique(a),
                },
                language: s.language,
                text: &s.text,
            },
            caps: s.caps,
            trim: s.trim,
            features: s.features,
            proportional: s.proportional,
            spacing: s.spacing,
            axes: s.axes,
            synthesis: s.synthesis,
            placed: &s.placed,
            apart: &s.apart,
            turned: &s.turned,
            seams: &s.seams,
            values: ItemValues::default(),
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
    if let Check::Violation(what) = shape_items(&set, &style, &spans).check {
        panic!("shape_item：{what}");
    }
});
