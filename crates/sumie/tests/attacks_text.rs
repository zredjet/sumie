//! 文字の爆弾（m5-plan.md §4）の小さい版を、公開の口で通す。作り手は [`sumie_testkit::text_bombs`]。同じ形の大きい版は
//! `gen-heavy` の `text-*`・`font-*`（architecture.md §10）で、`bench-sumie --fonts` が時間を測る。
//!
//! 今は文字を木に入れない（M5 の単位 T の前）ので、文字のある文書はどれも木を作る前に断る。ここでは、断り方がどの入力でも
//! 同じこと（書体を渡さなければ `TextWithoutFonts`、渡せば `NotYet(Text)`）と、書体の集まりが見込みどおりに作れるか（飛ばす・
//! 断る）を確かめる。T が、見込み（[`Expect`]）どおりに描くか断るかの照らしに替える。

#![allow(clippy::unwrap_used, clippy::panic, clippy::disallowed_macros, clippy::disallowed_methods)]

use std::sync::Arc;

use sumie::fuzzing::{AatInput, Check, GlyphState, OtInput, aat_shape, font_glyph, font_outlines, ot_shape};
use sumie::{
    Error, Feature, FontKey, FontLimits, FontSet, FontSource, Later, Limits, Never, ParseOptions, Resource, Resources,
    SkipReason, Stage, Unsupported,
};
use sumie_testkit::stack::on_small_stack;
use sumie_testkit::text_bombs::{Expect, Input, Size, benches, bombs};

/// 渡した順の書体の集まり。
fn font_set(files: &[Vec<u8>]) -> Result<FontSet, Error> {
    let source = |(k, f): (usize, &Vec<u8>)| FontSource { key: FontKey([k as u8; 32]), data: Arc::new(f.clone()) };
    let sources: Vec<FontSource> = files.iter().enumerate().map(source).collect();
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never)
}

/// 読めて、見積もりと木を作る段が同じ理由で断る。
#[track_caller]
fn refused(name: &str, svg: &str, res: &Resources<'_>, why: Feature) {
    let doc = sumie::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap_or_else(|e| panic!("{name}：{e:?}"));
    assert!(doc.needs().text, "{name}：文字がない");
    let expected = Error::Unsupported(Unsupported { feature: why, position: None });
    assert_eq!(doc.estimate_build(res, &Never).unwrap_err(), expected, "{name}");
    assert_eq!(doc.build(res, &Never).err(), Some(expected), "{name}");
}

/// 全部の入力の小さい版。書体の爆弾は自分の書体を、ほかは Noto Sans を渡す。
#[test]
fn every_text_input_is_refused_until_text_is_drawn() {
    let noto = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/NotoSans-Regular.ttf"));
    let noto = [noto.unwrap()];
    let inputs: Vec<Input> = [bombs(Size::Small), benches(Size::Small)].concat();
    on_small_stack(move || {
        for i in &inputs {
            refused(i.name, &i.svg, &Resources::NONE, Feature::TextWithoutFonts);
            let set = font_set(if i.fonts.is_empty() { &noto } else { &i.fonts });
            let set = match (i.expect, set) {
                (Expect::NoSet, Err(e)) => {
                    let Error::Limit(l) = e else { panic!("{}：{e:?}", i.name) };
                    assert_eq!((l.stage, l.resource, l.needed), (Stage::FontSet, Resource::Faces, 4097), "{}", i.name);
                    continue;
                }
                (_, set) => set.unwrap_or_else(|e| panic!("{}：{e:?}", i.name)),
            };
            assert!(!set.is_empty(), "{}", i.name);
            let skipped: Vec<SkipReason> = set.report().skipped().map(|s| s.reason).collect();
            assert_eq!(skipped.is_empty(), i.expect != Expect::Skipped, "{}：{skipped:?}", i.name);
            refused(i.name, &i.svg, &Resources::with_fonts(&set), Feature::NotYet(Later::Text));
        }
    });
}

/// 飛ばす理由と、残る書体の数。
#[test]
fn hostile_faces_are_skipped_one_by_one() {
    let inputs = bombs(Size::Small);
    for (name, faces, reasons) in [
        ("font-cmap4-overlap", 2, &[][..]),
        ("font-cmap12-ranges", 1, &[SkipReason::TooComplex]),
        ("font-name-records", 1, &[SkipReason::TooComplex]),
        ("font-ttc-count", 256, &[SkipReason::TooManyFaces]),
    ] {
        let set = font_set(&inputs.iter().find(|i| i.name == name).unwrap().fonts).unwrap();
        assert_eq!(set.faces().len(), faces, "{name}");
        assert_eq!(set.report().skipped().map(|s| s.reason).collect::<Vec<_>>(), reasons, "{name}");
    }
    // 並びの後ろは書体の中身を位置と読むので、同じ書体の頭を指すほかは壊れた書体になる
    let set = font_set(&inputs.iter().find(|i| i.name == "font-ttc-truncated").unwrap().fonts).unwrap();
    assert!(set.faces().len() >= 2);
    let broken = set.report().skipped().filter(|s| s.reason == SkipReason::BrokenFace).count();
    assert!(set.faces().len() + broken == 256 && broken > 200, "{broken}");
}

/// 入れ子の tspan が既定の深さの上限（1,024）を超えれば、読む段が断る。
#[test]
fn deep_tspans_are_refused_while_reading() {
    let nested = |n: usize| {
        let (open, close) = ("<tspan>".repeat(n), "</tspan>".repeat(n));
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><text>{open}a{close}</text></svg>")
    };
    let read = |n: usize| sumie::parse(nested(n).as_bytes(), &ParseOptions::DEFAULT, &Never).err();
    assert_eq!(read(1000), None);
    let limit = u64::from(Limits::DEFAULT.depth);
    match read(1100) {
        Some(Error::Limit(l)) => assert_eq!((l.stage, l.resource, l.allowed), (Stage::Parse, Resource::Depth, limit)),
        e => panic!("{e:?}"),
    }
}

/// 初めの text の中身（書体の爆弾の文は、`font-same-family-4096` のほかは、字だけ）。
fn first_text(svg: &str) -> &str {
    let (_, element) = svg.split_once("<text").unwrap();
    let (_, inside) = element.split_once('>').unwrap();
    inside.split_once("</text>").unwrap().0
}

/// 書体の爆弾の見込みは、組版と輪郭の段だけを通しても同じ：頭打ちに当たる爆弾は当たり、輪郭を空にする爆弾は空にし、ほかはふつうに
/// 通る。
#[test]
fn hostile_fonts_do_what_is_expected() {
    let mut seen = [0; 3];
    for i in bombs(Size::Small).iter().filter(|i| !i.fonts.is_empty() && i.expect != Expect::NoSet) {
        let set = font_set(&i.fonts).unwrap();
        // 飛ばされなければ、集まりの 0 番は 1 つ目のファイルの書体
        let file = if i.expect == Expect::Skipped { i.fonts.last() } else { i.fonts.first() }.unwrap();
        let text = first_text(&i.svg);
        let features = [b"ccmp", b"kern", b"liga", b"mark", b"rvrn"].map(|t| (*t, 1, 0, false));
        let input = OtInput {
            text,
            scripts: &[*b"latn"],
            langs: &[],
            features: &features,
            ranges: &[],
            coords: &[0, 0],
            join_marks: true,
            hide: false,
        };
        let ot = ot_shape(&set, 0, &input, &Never, &mut |_| ());
        let aat = aat_shape(&set, 0, &AatInput { text, ..AatInput::default() }, &Never, &mut |_| ());
        assert_eq!((ot.check, aat.check), (Check::Ok, Check::Ok), "{}", i.name);
        let capped = ot.capped || ot.complex || ot.exhausted || aat.stopped;
        assert_eq!(capped, i.expect == Expect::Capped, "{}：{ot:?} {aat:?}", i.name);
        seen[0] += usize::from(capped);

        // 太さの違う家の爆弾は、中身が tspan で始まる（ほかの書体の爆弾と同じ、四角の字形）
        let Some(glyph) = font_glyph(&set, 0, text.chars().next().unwrap()).map(u32::from) else {
            assert_eq!(i.name, "font-same-family-4096");
            continue;
        };
        let source = FontSource { key: FontKey([0; 32]), data: Arc::new(file.clone()) };
        let mut states = Vec::new();
        let read = font_outlines(&source, Some(0), glyph..glyph + 1, &Never, &mut |o| states.push(o.state));
        assert_eq!((read.check, states.len()), (Check::Ok, 1), "{}", i.name);
        // 可変の値を当てるのは単位 V なので、`gvar` の爆弾の輪郭はまだ既定の位置で読める
        let empty = i.expect == Expect::NoOutline && i.name != "font-gvar-tuples";
        assert_eq!(states[0] != GlyphState::Read, empty, "{}：{states:?}", i.name);
        seen[if empty { 1 } else { 2 }] += 1;
    }
    assert_eq!(seen, [16, 5, 36], "頭打ち・空の輪郭・読める輪郭");
}
