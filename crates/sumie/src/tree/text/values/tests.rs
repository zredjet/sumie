#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::cancel::Never;
use crate::doc::textflow::{FlowIds, text_flow};
use crate::doc::walk::walk_build;
use crate::error::Stage;
use crate::style::{GenericFamilies, ParseOptions, StyleDefaults};

const STYLE: StyleDefaults<'static> = StyleDefaults {
    font_family: "Base",
    generic: GenericFamilies {
        serif: &["S1", "S 2"],
        sans_serif: &["Sans"],
        cursive: &[],
        fantasy: &["Fan"],
        monospace: &["Mono"],
        system_ui: &["Sys1", "Sys2"],
        math: &["Ma"],
    },
    fallback: &["F1", "F2"],
    fallback_ja: &["J"],
    fallback_ko: &["K1", "K2"],
    ..StyleDefaults::USVG
};

/// 写した `text` 1 つを、試験で読む形にしたもの。
#[derive(Debug, Clone)]
struct Row {
    chars: Vec<TextChar>,
    /// 要素ごとの、位置の指定と値の組
    spans: Vec<PlaceSpan>,
    styles: Vec<TextStyle>,
    nodes: Vec<u32>,
    /// 値の組ごとの、書体の名前・言語・軸・feature
    names: Vec<Vec<String>>,
    langs: Vec<String>,
    axes: Vec<Vec<(String, f64)>>,
    features: Vec<Vec<(String, u32)>>,
}

impl Row {
    /// `i` 番の字の値の組の番号。
    fn of(&self, i: usize) -> usize {
        self.chars[i].style as usize
    }

    fn style(&self, i: usize) -> &TextStyle {
        &self.styles[self.of(i)]
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

fn rows_with(body: &str, style: StyleDefaults<'_>, scale: f64) -> Vec<Row> {
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\">{body}</svg>");
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions { style, ..ParseOptions::DEFAULT }, &Never).unwrap();
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut store = ValueStore::new(&b);
    let (ids, start) = (FlowIds::new(), core::cell::Cell::new(None));
    let mut out = Vec::new();
    walk_build(&d, d.refs.wants.as_slice(), &[], &b, &start, &mut |item| {
        let Some(s) = start.take() else { return Ok(()) };
        let flow = text_flow(&d, item, &s, &ids, &b)?;
        let rows = store.copy_text(&d, &flow, scale)?;
        let input = store.input(&rows);
        let mut row = Row {
            chars: rows.chars.as_slice().to_vec(),
            spans: rows.spans.as_slice().to_vec(),
            styles: rows.styles().to_vec(),
            nodes: rows.nodes.as_slice().to_vec(),
            names: Vec::new(),
            langs: Vec::new(),
            axes: Vec::new(),
            features: Vec::new(),
        };
        for s in rows.styles() {
            let list = input.families(s);
            row.names.push((0..list.ends.len()).map(|i| text(list.get(i).unwrap())).collect());
            row.langs.push(text(s.lang.of(input.langs)));
            row.axes.push(s.axes.of(input.axes).iter().map(|a| (text(&a.axis.0), a.value)).collect());
            row.features.push(s.features.of(input.features).iter().map(|f| (text(&f.tag.0), f.value)).collect());
        }
        out.push(row);
        Ok(())
    })
    .unwrap();
    assert!(b.max_spend() < crate::budget::CANCEL_INTERVAL && !b.over_released());
    out
}

fn rows(body: &str) -> Vec<Row> {
    rows_with(body, STYLE, 1.0)
}

/// `font-family` に `value` を書いた字の、書体の名前。
fn names(value: &str) -> Vec<String> {
    let r = rows(&format!("<style>text {{ font-family: {value} }}</style><text>a</text>"));
    r[0].names[r[0].of(0)].clone()
}

/// 総称は割り当ての並びに置き換わり、割り当てが空なら消えて次の名前へ進む。引用符で書いた名前は総称でない（`system-ui` だけは、
/// 引用符つきでも総称。Chrome と同じ）。
#[test]
fn generic_families_become_the_given_lists() {
    for (value, want) in [
        ("A, 'B C', serif", &["A", "B C", "S1", "S 2"][..]),
        ("serif, A", &["S1", "S 2", "A"]),
        ("cursive, A", &["A"]),
        ("A, cursive", &["A"]),
        ("cursive", &[]),
        ("\"serif\", Sans-Serif", &["serif", "Sans"]),
        ("fantasy,monospace,math", &["Fan", "Mono", "Ma"]),
        ("system-ui", &["Sys1", "Sys2"]),
        ("serif, serif", &["S1", "S 2", "S1", "S 2"]),
        ("My serif", &["My serif"]),
        ("ヒラギノ 角ゴ", &["ヒラギノ 角ゴ"]),
    ] {
        assert_eq!(names(value), want, "{value}");
    }
}

/// `font-family` を書いていない字は、書体の既定の名前。既定が総称の名前なら、割り当ての並び。
#[test]
fn unset_family_is_the_usual_font() {
    let bare = |style| {
        let r = rows_with("<text>a</text>", style, 1.0);
        r[0].names[0].clone()
    };
    assert_eq!(bare(STYLE), ["Base"]);
    assert_eq!(bare(StyleDefaults { font_family: "serif", ..STYLE }), ["S1", "S 2"]);
    assert_eq!(bare(StyleDefaults { font_family: "cursive", ..STYLE }), [""; 0]);
}

/// 同じ宣言の値は 1 度だけ読んで、同じ範囲を指す（use の写しでも）。違う場所の宣言も、中身が同じなら同じ範囲で、番号も同じ。
#[test]
fn one_declaration_is_copied_once() {
    let r = rows(
        "<defs><text id='t' style='font-family:A,serif;font-variation-settings:\"wght\" 1;font-feature-settings:\"liga\"' \
         xml:lang='ja'>a<tspan font-size='3'>b</tspan></text></defs>\
         <use href='#t'/><use href='#t' x='9'/><text style='font-family:A,serif'>c</text>\
         <text font-family='A, serif'>d</text><text font-family='A,serif,B'>e</text><text font-family='AS1,B'>f</text>\
         <text xml:lang='ja' style='font-family:A,serif;font-feature-settings:\"liga\" 1;font-variation-settings:\"wght\" 1.0'>g\
         </text><text xml:lang='j' style='font-feature-settings:\"liga\" 0;font-variation-settings:\"wght\" 1.5'>h</text>",
    );
    assert_eq!(r.len(), 8);
    let (a, b, copy) = (r[0].style(0), r[0].style(1), r[1].style(0));
    assert_ne!(r[0].of(0), r[0].of(1), "大きさが違うので別の組");
    for s in [b, copy] {
        assert_eq!((s.names, s.name_ends, s.lang), (a.names, a.name_ends, a.lang));
        assert_eq!((s.axes, s.features), (a.axes, a.features));
    }
    for k in [2, 3] {
        let same = r[k].style(0);
        assert_eq!((same.names, same.name_ends), (a.names, a.name_ends));
        assert_eq!(r[k].names[0], ["A", "S1", "S 2"]);
        assert_eq!((same.lang, same.axes, same.features), Default::default());
    }
    // 中身の違う並び（区切りの所だけ違うものも）は別の範囲。終わりの位置は、自分の範囲の頭から数える
    let (longer, joined) = (r[4].style(0), r[5].style(0));
    assert_eq!((longer.names.from, a.names.from), (a.names.to, 0));
    assert_eq!((r[4].names[0].len(), r[5].names[0].clone()), (4, vec!["AS1".to_string(), "B".to_string()]));
    assert_ne!(joined.name_ends, a.name_ends);
    let (same, other) = (r[6].style(0), r[7].style(0));
    assert_eq!((same.lang, same.axes, same.features), (a.lang, a.axes, a.features));
    assert_ne!(other.lang, a.lang);
    assert_ne!(other.axes, a.axes);
    assert_ne!(other.features, a.features);
}

/// 軸・feature・言語。負の feature の値は 2 の補数のまま。
#[test]
fn axes_features_and_language() {
    let r = rows(
        "<g xml:lang='ja-JP'><text style='font-variation-settings:\"wght\" 650.5,\"slnt\" -8;\
         font-feature-settings:\"liga\" 0,\"ss01\",\"aalt\" 3,\"zero\" -1'>a<tspan xml:lang=''>b</tspan>\
         <tspan xml:lang='ko'>c</tspan></text></g>",
    );
    let r = &r[0];
    let at = r.of(0);
    assert_eq!(r.axes[at], [("wght".to_string(), 650.5), ("slnt".to_string(), -8.0)]);
    let feature = |t: &str, v: u32| (t.to_string(), v);
    assert_eq!(r.features[at], [feature("liga", 0), feature("ss01", 1), feature("aalt", 3), feature("zero", u32::MAX)]);
    let langs: Vec<&str> = (0..3).map(|i| r.langs[r.of(i)].as_str()).collect();
    assert_eq!(langs, ["ja-JP", "", "ko"]);
}

/// 数と、印の値。
#[test]
fn plain_values_are_mapped() {
    let of = |style: &str| {
        let r = rows(&format!("<text style='{style}'>a</text>"));
        *r[0].style(0)
    };
    let usual = of("");
    assert_eq!((usual.weight, usual.stretch, usual.size, usual.variants), (400.0, 100.0, 12.0, 0));
    assert_eq!((usual.posture, usual.kerning, usual.caps), (Posture::Normal, Kerning::Auto, CapsVariant::Normal));
    assert_eq!((usual.rendering, usual.trim), (TextRendering::Auto, SpacingTrim::Normal));
    assert_eq!((usual.adjust_metric, usual.adjust_from_font), (AdjustMetric::None, false));
    assert_eq!((usual.optical, usual.synth_weight, usual.synth_style, usual.synth_caps), (true, true, true, true));
    let s = of("font:italic 700 condensed 20px A;letter-spacing:0.1em;word-spacing:-2px");
    assert_eq!((s.weight, s.stretch, s.size, s.posture), (700.0, 75.0, 20.0, Posture::Italic));
    assert_eq!((s.letter_spacing, s.word_spacing), (2.0, -2.0));
    let s =
        of("font-style:oblique 20deg;font-kerning:none;text-rendering:geometricPrecision;text-spacing-trim:space-all");
    assert_eq!((s.posture, s.angle), (Posture::Oblique, 20.0));
    assert_eq!((s.kerning, s.rendering), (Kerning::None, TextRendering::GeometricPrecision));
    assert_eq!(s.trim, SpacingTrim::SpaceAll);
    assert_eq!(of("font-kerning:normal").kerning, Kerning::Normal);
    assert_eq!(of("text-rendering:optimizeSpeed").rendering, TextRendering::OptimizeSpeed);
    assert_eq!(of("text-rendering:optimizeLegibility").rendering, TextRendering::OptimizeLegibility);
    assert_eq!(of("text-spacing-trim:trim-start").trim, SpacingTrim::TrimStart);
    let s = of("font-synthesis:style;font-optical-sizing:none");
    assert_eq!((s.optical, s.synth_weight, s.synth_style, s.synth_caps), (false, false, true, false));
    for (value, metric) in [
        ("0.5", AdjustMetric::ExHeight),
        ("ex-height 0.5", AdjustMetric::ExHeight),
        ("cap-height 0.5", AdjustMetric::CapHeight),
        ("ch-width 0.5", AdjustMetric::ChWidth),
        ("ic-width 0.5", AdjustMetric::IcWidth),
        ("ic-height 0.5", AdjustMetric::IcHeight),
    ] {
        let s = of(&format!("font-size-adjust:{value}"));
        assert_eq!((s.adjust_metric, s.adjust, s.adjust_from_font), (metric, 0.5, false), "{value}");
    }
    assert!(of("font-size-adjust:from-font").adjust_from_font);
}

/// `font-variant` の値は 1 つずつ別の印になる。
#[test]
fn variants_have_their_own_bits() {
    use crate::text::input::variants as v;
    let of = |value: &str| {
        let r = rows(&format!("<text style='font-variant:{value}'>a</text>"));
        *r[0].style(0)
    };
    let mut seen = 0u32;
    for (value, bit) in [
        ("common-ligatures", v::COMMON_LIGATURES),
        ("no-common-ligatures", v::NO_COMMON_LIGATURES),
        ("discretionary-ligatures", v::DISCRETIONARY_LIGATURES),
        ("no-discretionary-ligatures", v::NO_DISCRETIONARY_LIGATURES),
        ("historical-ligatures", v::HISTORICAL_LIGATURES),
        ("no-historical-ligatures", v::NO_HISTORICAL_LIGATURES),
        ("contextual", v::CONTEXTUAL),
        ("no-contextual", v::NO_CONTEXTUAL),
        ("lining-nums", v::LINING_NUMS),
        ("oldstyle-nums", v::OLDSTYLE_NUMS),
        ("proportional-nums", v::PROPORTIONAL_NUMS),
        ("tabular-nums", v::TABULAR_NUMS),
        ("diagonal-fractions", v::DIAGONAL_FRACTIONS),
        ("stacked-fractions", v::STACKED_FRACTIONS),
        ("ordinal", v::ORDINAL),
        ("slashed-zero", v::SLASHED_ZERO),
        ("jis78", v::JIS78),
        ("jis83", v::JIS83),
        ("jis90", v::JIS90),
        ("jis04", v::JIS04),
        ("simplified", v::SIMPLIFIED),
        ("traditional", v::TRADITIONAL),
        ("full-width", v::FULL_WIDTH),
        ("proportional-width", v::PROPORTIONAL_WIDTH),
        ("ruby", v::RUBY),
        ("sub", v::SUB),
        ("super", v::SUPER),
    ] {
        assert_eq!(of(value).variants, bit, "{value}");
        assert_eq!(seen & bit, 0, "{value}");
        seen |= bit;
    }
    for (value, caps) in [
        ("small-caps", CapsVariant::SmallCaps),
        ("all-small-caps", CapsVariant::AllSmallCaps),
        ("petite-caps", CapsVariant::PetiteCaps),
        ("all-petite-caps", CapsVariant::AllPetiteCaps),
        ("unicase", CapsVariant::Unicase),
        ("titling-caps", CapsVariant::TitlingCaps),
    ] {
        let s = of(value);
        assert_eq!((s.caps, s.variants), (caps, 0), "{value}");
    }
    let s = of("oldstyle-nums tabular-nums no-contextual ruby");
    assert_eq!(s.variants, v::OLDSTYLE_NUMS | v::TABULAR_NUMS | v::NO_CONTEXTUAL | v::RUBY);
}

/// 値の組の鍵は、欄を 1 つ替えるたびに違うものになる（替えた欄が鍵にないと、番号も組んだ形も、ほかの値のものを使う）。
#[test]
fn every_style_field_is_in_the_key() {
    let range = TextRange { from: 3, to: 5 };
    let sets: [fn(&mut TextStyle, TextRange); 26] = [
        |_, _| (),
        |s, r| s.names = r,
        |s, r| s.name_ends = r,
        |s, r| s.lang = r,
        |s, r| s.axes = r,
        |s, r| s.features = r,
        |s, _| s.weight = 9.0,
        |s, _| s.stretch = 9.0,
        |s, _| s.angle = 9.0,
        |s, _| s.size = 9.0,
        |s, _| s.letter_spacing = 9.0,
        |s, _| s.word_spacing = 9.0,
        |s, _| s.adjust = 9.0,
        |s, _| s.variants = 1,
        |s, _| s.posture = Posture::Italic,
        |s, _| s.kerning = Kerning::None,
        |s, _| s.caps = CapsVariant::SmallCaps,
        |s, _| s.rendering = TextRendering::OptimizeSpeed,
        |s, _| s.trim = SpacingTrim::SpaceAll,
        |s, _| s.adjust_metric = AdjustMetric::CapHeight,
        |s, _| s.adjust_from_font = true,
        |s, _| s.optical = false,
        |s, _| s.synth_weight = false,
        |s, _| s.synth_style = false,
        |s, _| s.synth_caps = false,
        |s, _| s.stance = Stance::Sideways,
    ];
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let plain = rows("<text>a</text>")[0].styles[0];
    // 欄を足すと、ここが組み立たない：下の並びにも足す
    let TextStyle {
        names: _,
        name_ends: _,
        lang: _,
        axes: _,
        features: _,
        weight: _,
        stretch: _,
        angle: _,
        size: _,
        letter_spacing: _,
        word_spacing: _,
        adjust: _,
        variants: _,
        posture: _,
        kerning: _,
        caps: _,
        rendering: _,
        trim: _,
        adjust_metric: _,
        adjust_from_font: _,
        optical: _,
        synth_weight: _,
        synth_style: _,
        synth_caps: _,
        stance: _,
    } = plain;
    let mut seen = std::collections::BTreeSet::new();
    for (i, set) in sets.iter().enumerate() {
        let (mut style, mut key) = (plain, MVec::new(&b));
        set(&mut style, range);
        style_words(&style, &mut key).unwrap();
        assert!(seen.insert(key.as_slice().to_vec()), "{i}");
    }
}

/// 要素ごとの位置の指定と、文字の節の頭。
#[test]
fn spans_and_nodes_follow_the_elements() {
    let r = rows(
        "<text x='1 2' text-anchor='middle'>ab<tspan dy='3' rotate='4 5' textLength='9' \
         lengthAdjust='spacingAndGlyphs' style='white-space:pre'> c </tspan>d<tspan text-anchor='end' \
         style='white-space:pre-wrap'>e</tspan></text>",
    );
    let r = &r[0];
    let (s, count) = (&r.spans, |r: TextRange| r.to - r.from);
    assert_eq!(s.len(), 3);
    assert_eq!([s[0].chars, s[1].chars, s[2].chars].map(|c| (c.from, c.to)), [(0, 7), (2, 5), (6, 7)]);
    assert_eq!([s[0].x, s[0].y, s[1].dy, s[1].rotate].map(count), [2, 0, 1, 2]);
    assert_eq!((s[1].length, s[1].fit, s[0].fit), (9.0, LengthFit::SpacingAndGlyphs, LengthFit::Spacing));
    assert_eq!([s[0].anchor, s[1].anchor, s[2].anchor], [ChunkAnchor::Middle, ChunkAnchor::Middle, ChunkAnchor::End]);
    assert_eq!([s[0].keeps, s[1].keeps, s[2].keeps], [KeptSpaces::None, KeptSpaces::Pre, KeptSpaces::Wrap]);
    assert_eq!(r.nodes, [0, 2, 5, 6]);
    assert_eq!(r.chars.iter().map(|c| c.c).collect::<String>(), "ab c de");
    assert_eq!((r.of(0), r.of(5)), (r.of(1), r.of(1)), "同じ要素の字は同じ値の組");
    // `direction` は要素の計算した値。`unicode-bidi` にも、箱があるかにも依らない
    let r = rows(
        "<text>a<tspan direction='rtl'>b<tspan>c</tspan><tspan direction='ltr' unicode-bidi='embed'>d</tspan></tspan>\
         <tspan direction='rtl' unicode-bidi='isolate'>e</tspan><tspan style='display:contents;direction:rtl'>f</tspan></text>",
    );
    assert_eq!(r[0].spans.iter().map(|s| s.rtl).collect::<Vec<_>>(), [false, true, true, false, true, true]);
}

/// 代わりの書体の並び。
#[test]
fn fallbacks_keep_the_five_lists() {
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><text>a</text></svg>";
    let d = crate::doc::parse(svg, &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never).unwrap();
    let f = fallbacks(&d.fonts);
    let all = |l: &Families<'_>| (0..l.ends.len()).map(|i| text(l.get(i).unwrap())).collect::<Vec<_>>();
    assert_eq!(all(&f.usual), ["F1", "F2"]);
    let [ja, hans, hant, ko] = f.by_language.map(|l| all(&l));
    assert_eq!((ja, hans, hant, ko), (vec!["J".to_string()], vec![], vec![], vec!["K1".to_string(), "K2".to_string()]));
}
