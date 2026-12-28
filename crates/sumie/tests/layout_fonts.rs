//! 組版から並べ方まで通した試験（M5 の単位 L）。期待値は、検証用の Chrome 159 で測ったもの。

#![allow(
    clippy::unwrap_used,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use sumie::fuzzing::{FontQuery, FontSlope, ItemSpan, ItemValues, shape_spans};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::font_gen::fvar;
use sumie_testkit::font_gen::item::char_font;

fn font_set(data: Vec<u8>) -> FontSet {
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(data) };
    FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap()
}

/// 1 つの家で組む文（大きさに合わせて動く `opsz` の軸は、既定のまま）。
fn span<'a>(families: &'a [(&'a str, bool)], text: &'a [char], slope: FontSlope) -> ItemSpan<'a> {
    ItemSpan {
        font: FontQuery { families, weight: 400.0, stretch: 100.0, slope, language: "", text },
        caps: 0,
        trim: 0,
        features: &[],
        proportional: false,
        spacing: 0.0,
        axes: &[],
        synthesis: [true; 3],
        placed: &[],
        apart: &[],
        turned: &[],
        seams: &[],
        values: ItemValues { fixed_optical: true, ..ItemValues::default() },
    }
}

/// 斜体の軸と合成の分かれ方：`ital` の軸だけの書体に `oblique` を求めると、軸は動かさずに合成で傾け、`italic` なら軸だけを動かす。`slnt` の軸を
/// 持つ書体は、どちらでも軸だけで傾く。どちらの軸もなければ合成する。
#[test]
fn slopes_move_an_axis_or_lean_the_glyphs() {
    let (none, full) = (0, 1 << 16);
    let ital = |default| {
        char_font("Leans", "Regular", 400, "I").table(b"fvar", fvar(&[(*b"ital", [none, default, full])], &[]))
    };
    let roboto = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/RobotoFlex.subset.ttf");
    let sets = [
        ("Leans", 'I', font_set(ital(none).build())),
        ("Leans", 'I', font_set(ital(full).build())),
        ("Roboto Flex", 'l', font_set(std::fs::read(roboto).unwrap())),
        ("Leans", 'I', font_set(char_font("Leans", "Regular", 400, "I").build())),
    ];
    // (軸が既定の値から動いたか, 合成で傾けるか)
    let seen = |slope| {
        sets.each_ref().map(|(family, c, set)| {
            let mut all = Vec::new();
            let mut run = |r: sumie::fuzzing::SpanRun| all.push((r.coords != 0, r.marks & 2 != 0));
            shape_spans(set, &StyleDefaults::USVG, &[span(&[(family, false)], &[*c], slope)], &mut run, &mut |_| {})
                .unwrap();
            assert_eq!(all.len(), 1);
            all[0]
        })
    };
    let (still, moved, leaned) = ((false, false), (true, false), (false, true));
    assert_eq!(seen(FontSlope::Normal), [still, moved, still, still]);
    assert_eq!(seen(FontSlope::Italic), [moved, still, moved, leaned]);
    // 14 度より小さい角度は、システムの書体の決まり（`@font-face` の書体では、Chrome は立体のまま描く）
    for angle in [14.0, 20.0, 10.0] {
        assert_eq!(seen(FontSlope::Oblique(angle)), [leaned, (true, true), moved, leaned], "{angle}");
    }
}
