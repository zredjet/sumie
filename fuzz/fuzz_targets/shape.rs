//! 組版の通し（書体選びから字形の並びまで。sumie::fuzzing::shape_texts）。入力の頭が書体の集まりとその組版の表、残りが文と値の組
//! （`sumie_testkit::font_gen::shape::shape_case`）。並びが字の全部を覆わない・まとまりの順が崩れる・頭打ちを超える・覚えで組みが変わる・勘定が
//! 崩れるなどしたら落とす（M5 の単位 H）。組んだ結果は、並べ方まで通す（単位 L。sumie::fuzzing::lay_texts）。
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use sumie::fuzzing::{Check, FontQuery, FontSlope, ItemSpan, ItemValues, lay_texts, shape_texts};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::font_gen::SelectSlope;
use sumie_testkit::font_gen::shape::shape_case;

fuzz_target!(|data: &[u8]| {
    let case = shape_case(data);
    let sources: Vec<_> = (0u8..)
        .zip(&case.item.files)
        .map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) })
        .collect();
    let Ok(set) = FontSet::new(&sources, &FontLimits::DEFAULT, &Never) else { return };
    let spans: Vec<ItemSpan<'_>> = case
        .item
        .spans
        .iter()
        .zip(&case.values)
        .map(|(s, v)| ItemSpan {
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
            values: ItemValues {
                size: v.size,
                word_spacing: v.word_spacing,
                variants: v.variants,
                kerning: v.kerning,
                rendering: v.rendering,
                fixed_optical: v.fixed_optical,
                adjust: v.adjust,
            },
        })
        .collect();
    let style = StyleDefaults {
        fallback: &case.item.fallback,
        fallback_ja: &case.item.languages[0],
        fallback_zh_hans: &case.item.languages[1],
        fallback_zh_hant: &case.item.languages[2],
        fallback_ko: &case.item.languages[3],
        ..StyleDefaults::USVG
    };
    let out = shape_texts(&set, &style, &spans);
    if let Check::Violation(what) = out.check {
        panic!("shape：{what}");
    }
    // 組んだ結果を、並べ方まで通す（位置の指定も同じバイト列から。M5 の単位 L）
    if let Check::Violation(what) = lay_texts(&set, &style, &spans, data).check {
        panic!("layout：{what}");
    }
});
