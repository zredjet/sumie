//! 文字の爆弾（m5-plan.md §4）の小さい版を、公開の口で通す。作り手は [`sumie_testkit::text_bombs`]。同じ形の大きい版は
//! `gen-heavy` の `text-*`・`font-*`（architecture.md §10）で、`bench-sumie --fonts` が時間を測る。
//!
//! 見込み（[`Expect`]）どおりに描くか断るかを、読む段から描く段まで照らす。断ってよいのは見積もりの段だけ（あとの段で断るのは、見積もりの漏れ）。
//!
//! 見込みは大きい版のもの。文字の爆弾（`text-*`）の小さい版は、`text-extreme-strokes`・`-doubles` のほかは量が少ないので、「描くか断る」のものも
//! 描けるはず（大きい版が見積もりの段で断られても、計画と描く段はここで通す）。`text-extreme-*` は、1 つの値が文書を断らせると
//! ほかの値が隠れるので、text を 1 つずつの文書にしても通す。
//!
//! 小さい版は、描く段の約束（見積もり ≥ 実際・範囲の描画が全体の切り出しと同じ・同じ入力で同じ画素など。[`render_ops_read`]）も照らす。
//! 大きい版の手間と確保の山の数は、単位 R の後半（m5-par-briefs/r2.md の完了条件 1・4）が受ける。

#![allow(clippy::unwrap_used, clippy::panic, clippy::disallowed_macros, clippy::disallowed_methods)]

use std::sync::Arc;

use sumie::fuzzing::{
    AatInput, Check, FontQuery, FontSlope, GlyphOutline, GlyphState, ItemSpan, ItemValues, OtInput, VarAsk, aat_shape,
    font_axes, font_glyph, font_has, font_outlines, font_picks, font_variant, font_variations, ot_shape,
    render_ops_read, text_items,
};
use sumie::{
    Error, Feature, FontKey, FontLimits, FontSet, FontSource, Limits, Never, ParseOptions, PixelRect, PixmapMut,
    RenderLimits, RenderOptions, Resource, Resources, SkipReason, Stage, StyleDefaults, Unsupported, WarningKind,
};
use sumie_testkit::font_gen::aat::table_of;
use sumie_testkit::stack::on_small_stack;
use sumie_testkit::text_bombs::{Expect, Input, Size, benches, bombs};

/// 渡した順の書体の集まり。
fn font_set(files: &[Vec<u8>]) -> Result<FontSet, Error> {
    let source = |(k, f): (usize, &Vec<u8>)| FontSource { key: FontKey([k as u8; 32]), data: Arc::new(f.clone()) };
    let sources: Vec<FontSource> = files.iter().enumerate().map(source).collect();
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never)
}

/// 書体を渡さなければ、読めて、見積もりと木を作る段が同じ理由で断る。
#[track_caller]
fn refused_without_fonts(name: &str, svg: &str) {
    let doc = sumie::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap_or_else(|e| panic!("{name}：{e:?}"));
    assert!(doc.needs().text, "{name}：文字がない");
    let expected = Error::Unsupported(Unsupported { feature: Feature::TextWithoutFonts, position: None });
    assert_eq!(doc.estimate_build(&Resources::NONE, &Never).unwrap_err(), expected, "{name}");
    assert_eq!(doc.build(&Resources::NONE, &Never).err(), Some(expected), "{name}");
}

/// 絵に何も残らなくてよい文字の爆弾の、名前の始め：極端な値、Chrome と同じに読まない `tref`、字を図の外へ送る空白。
const BARE: [&str; 3] = ["text-extreme-", "text-tref-", "text-spaces-"];

/// 見込みどおりに描くか、見積もりの段が上限で断る（あとの段が断るのは、見積もりの漏れ）。描ければ、計画と描く段の手間。
#[track_caller]
fn drawn_as_expected(i: &Input, svg: &str, set: &FontSet) -> Option<u64> {
    let doc = sumie::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let res = Resources::with_fonts(set);
    if let Err(e) = doc.estimate_build(&res, &Never) {
        assert!(matches!(e, Error::Limit(_)) && i.expect == Expect::Either, "{}：{e:?}", i.name);
        assert_eq!(doc.build(&res, &Never).err(), Some(e), "{}", i.name);
        return None;
    }
    let tree = doc.build(&res, &Never).unwrap_or_else(|e| panic!("{}：{e:?}", i.name));
    let warned = |kind| tree.report().warnings().any(|w| w.kind == kind);
    let limited = warned(WarningKind::ShapingLimit);
    // 置き換えた先が書体にない番号なら、輪郭も壊れている
    let replaced = limited && i.name == "font-morx-stuck-replacing";
    assert_eq!(warned(WarningKind::BrokenGlyph), i.expect == Expect::NoOutline || replaced, "{}", i.name);
    // 長い指定（機能と軸の札）も、途中で切って警告する
    let long = i.expect == Expect::Either || ["text-settings-", "text-axes-"].iter().any(|n| i.name.starts_with(n));
    assert!(limited == (i.expect == Expect::Capped) || limited && long, "{}", i.name);
    let est = match tree.estimate(&RenderOptions::DEFAULT, &Never) {
        Ok(e) => e,
        Err(e) => {
            assert!(matches!(e, Error::Limit(_)) && i.expect == Expect::Either, "{}：{e:?}", i.name);
            assert_eq!(tree.plan(&RenderOptions::DEFAULT, &Never).err(), Some(e), "{}", i.name);
            return None;
        }
    };
    let plan = tree.plan(&RenderOptions::DEFAULT, &Never).unwrap_or_else(|e| panic!("{}：{e:?}", i.name));
    let size = plan.pixel_size();
    let stride = (size.width as usize).checked_mul(4).unwrap();
    let mut px = vec![0u8; stride.checked_mul(size.height as usize).unwrap()];
    let mut out = PixmapMut::new(&mut px, size.width, size.height, stride).unwrap();
    let full = PixelRect { x: 0, y: 0, width: size.width, height: size.height };
    let region = plan.estimate_region(full, &Never).unwrap();
    assert!(region.work <= est.render.work && region.peak_bytes <= est.render.peak_bytes, "{}", i.name);
    plan.render(&mut out, &Never).unwrap_or_else(|e| panic!("{}：{e:?}", i.name));
    // 書体の爆弾は、輪郭が空・面積がない・字が図の外へ送られるものがある
    let bare = !i.name.starts_with("text-") || BARE.iter().any(|n| i.name.starts_with(n));
    assert!(bare || px.iter().any(|&v| v != 0), "{}：何も描いていない", i.name);
    Some(est.plan.work.saturating_add(est.render.work))
}

/// 描く段の約束（[`render_ops_read`]）。
#[track_caller]
fn drawing_keeps_its_promises(i: &Input, svg: &str, set: &FontSet) {
    // 倍率 0.5、範囲は左上の近く
    let data = [&[1, 3, 9, 0xff], svg.as_bytes()].concat();
    let res = Resources::with_fonts(set);
    let out = render_ops_read(&data, &res, &ParseOptions::DEFAULT, &RenderLimits::DEFAULT);
    assert_eq!(out.check, Check::Ok, "{}", i.name);
}

/// 文字の爆弾と計測の文が名指しする試験の書体（`tests/fonts/resvg` と `tests/fonts/aat` の全部。ファイルの名前つき）。
fn test_fonts() -> Vec<(String, Vec<u8>)> {
    let folders = ["resvg", "aat"].map(|f| format!("{}/../../tests/fonts/{f}", env!("CARGO_MANIFEST_DIR")));
    let files = folders.iter().flat_map(|f| std::fs::read_dir(f).unwrap()).map(|e| e.unwrap().path());
    let mut files: Vec<_> = files.filter(|p| p.extension().is_some_and(|e| e == "ttf" || e == "otf")).collect();
    files.sort();
    files.iter().map(|p| (p.file_name().unwrap().to_string_lossy().into(), std::fs::read(p).unwrap())).collect()
}

/// text を 1 つずつの文書に分ける（`text-extreme-*`）。
fn one_by_one(svg: &str) -> Vec<String> {
    let (head, body) = svg.split_once('\n').unwrap();
    body.lines().filter(|l| l.starts_with("<text")).map(|l| format!("{head}{l}</svg>")).collect()
}

/// 全部の入力。書体の爆弾は自分の書体を、ほかは試験の書体の全部を渡す。
fn every_input_is_drawn_or_refused(size: Size) {
    let ours: Vec<Vec<u8>> = test_fonts().into_iter().map(|f| f.1).collect();
    for i in &[bombs(size), benches(size)].concat() {
        refused_without_fonts(i.name, &i.svg);
        let set = font_set(if i.fonts.is_empty() { &ours } else { &i.fonts });
        let set = match (i.expect, set) {
            (Expect::NoSet, Err(e)) => {
                let Error::Limit(l) = e else { panic!("{}：{e:?}", i.name) };
                assert_eq!((l.stage, l.resource, l.needed), (Stage::FontSet, Resource::Faces, 4097), "{}", i.name);
                continue;
            }
            (Expect::NoSet, Ok(_)) => panic!("{}：断るはずの集まりを作った", i.name),
            (_, set) => set.unwrap_or_else(|e| panic!("{}：{e:?}", i.name)),
        };
        assert!(!set.is_empty(), "{}", i.name);
        let skipped: Vec<SkipReason> = set.report().skipped().map(|s| s.reason).collect();
        assert_eq!(skipped.is_empty(), i.expect != Expect::Skipped, "{}：{skipped:?}", i.name);
        let built = drawn_as_expected(i, &i.svg, &set);
        // 小さい版は量が少ないので、とても太い線と、1 字が 65,536 点の字形のほかは、どれも描ける
        let heavy = ["text-extreme-strokes", "font-glyf-turned-each"].contains(&i.name);
        assert!(built.is_some() || size == Size::Full || heavy, "{}", i.name);
        // 何度も描く確かめは、軽いものだけ
        if size == Size::Small && built.is_some_and(|w| w < 100_000_000) {
            drawing_keeps_its_promises(i, &i.svg, &set);
        }
        if i.name.starts_with("text-extreme-") {
            let all = one_by_one(&i.svg);
            assert_eq!(all.len(), i.svg.matches("<text").count());
            for svg in all {
                drawn_as_expected(i, &svg, &set);
            }
        }
    }
}

#[test]
fn every_text_input_is_drawn() {
    on_small_stack(|| every_input_is_drawn_or_refused(Size::Small));
}

/// 大きい版は、見込みが「描くか断る」のものだけが、見積もりの段で断られてよい（ほかは、断れば落ちる）。
#[test]
#[ignore = "大きい版（release でも数分）"]
fn large_text_inputs_are_drawn_or_refused_by_the_estimate() {
    on_small_stack(|| every_input_is_drawn_or_refused(Size::Full));
}

/// 文字の爆弾と計測の文は、狙いの書体（可変・和文・AAT）を使う。足りない字は、名前に `-missing-` のあるものだけ。
fn fonts_are_the_ones_named(size: Size) {
    let (names, files): (Vec<String>, Vec<Vec<u8>>) = test_fonts().into_iter().unzip();
    let set = font_set(&files).unwrap();
    let (noto, mplus) = ("NotoSans-Regular.ttf", "MPLUS1p-Regular.ttf");
    for i in [bombs(size), benches(size)].concat().iter().filter(|i| i.fonts.is_empty()) {
        let wanted: &[&str] = match i.name {
            "text-optical-sizes-10000" | "text-axes-inherited" | "text-axes-texts-2000" | "text-bench-variable" => {
                &["RobotoFlex.subset.ttf"]
            }
            "text-usual-japanese"
            | "text-usual-looks"
            | "text-usual-map-japanese"
            | "text-bench-japanese"
            | "text-bench-large" => &[mplus],
            "text-bench-mixed" => &[mplus, noto],
            "text-bench-aat" => &["SumieTestAAT-Regular.ttf"],
            _ => &[noto],
        };
        let (_, family) = i.svg.split_once(" font-family=\"").unwrap();
        // `F0,F1,…` は、ない名前
        let families =
            family.split_once('"').unwrap().0.split(',').map(|n| (n.trim_matches('\''), n.starts_with('\'')));
        let families: Vec<(&str, bool)> = families.collect();
        let text: String = i.svg.split('<').skip(1).map(|p| p.split_once('>').unwrap().1.trim_matches('\n')).collect();
        let text: Vec<char> = text.chars().collect();
        let query = FontQuery {
            families: &families,
            weight: 400.0,
            stretch: 100.0,
            slope: FontSlope::Normal,
            language: "",
            text: &text,
        };
        let (mut used, mut missing) = (Vec::new(), false);
        font_picks(&set, &StyleDefaults::USVG, &[query], &mut |_, p| {
            missing |= p.missing != 0;
            let file = set.faces().get(p.face as usize).unwrap().key.0.first().copied().unwrap();
            used.push(names.get(usize::from(file)).unwrap().as_str());
        })
        .unwrap();
        used.sort_unstable();
        used.dedup();
        assert_eq!(missing, i.name.contains("-missing-"), "{}：足りない字", i.name);
        assert!(missing || used == wanted, "{}：{used:?}", i.name);
    }
}

#[test]
fn texts_use_the_fonts_they_name() {
    fonts_are_the_ones_named(Size::Small);
}

#[test]
#[ignore = "大きい版（debug では長い）"]
fn large_texts_use_the_fonts_they_name() {
    fonts_are_the_ones_named(Size::Full);
}

/// 飛ばす理由と、残る書体の数（理由の `TooComplex` は、長さで止まっても歩数で止まっても同じ）。
fn faces_are_skipped(size: Size) {
    let inputs = bombs(size);
    let ranges = size.of(&[SkipReason::TooComplex; 2][..], &[SkipReason::TooComplex]);
    for (name, faces, reasons) in [
        ("font-cmap4-overlap", 2, &[][..]),
        ("font-cmap12-ranges", 1, ranges),
        ("font-name-records", 1, &[SkipReason::TooComplex]),
        ("font-name-long", 1, &[SkipReason::TooComplex]),
        ("font-name-same", 1, &[SkipReason::TooComplex]),
        ("font-name-many", 1, &[SkipReason::TooComplex]),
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
    assert!(set.faces().len().checked_add(broken) == Some(256) && broken > 200, "{broken}");
}

#[test]
fn hostile_faces_are_skipped_one_by_one() {
    faces_are_skipped(Size::Small);
}

#[test]
#[ignore = "大きい版（debug では長い）"]
fn hostile_faces_are_skipped_one_by_one_at_full_size() {
    faces_are_skipped(Size::Full);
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

/// text の中身。同じものは 1 度だけ（書体の爆弾の文は、`font-same-family-4096` のような tspan のもののほかは、字だけ）。
fn texts(svg: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for element in svg.split("<text").skip(1) {
        let (_, inside) = element.split_once('>').unwrap();
        let text = inside.split_once("</text>").unwrap().0;
        if !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// 初めの text の中身。
fn first_text(svg: &str) -> &str {
    texts(svg).first().unwrap()
}

/// 組版の頭打ちに当たる爆弾と、当たる頭打ち。どれも OpenType は「計画・歩数・字形の数」、AAT は「歩数」のどれか。
const STOPS: [(&str, &str); 21] = [
    ("font-gsub-variations", "計画"),
    ("font-gsub-plans-10000", "計画"),
    ("font-gsub-doubling", "字形の数"),
    ("font-gsub-doubling-short", "字形の数"),
    ("font-gsub-nested-doubling", "字形の数"),
    ("font-gsub-nested-growth", "歩数"),
    ("font-gsub-mutual", "歩数"),
    ("font-gsub-shared-features", "計画"),
    ("font-gsub-repeated-feature", "計画"),
    ("font-gpos-cursive-swing", "歩数"),
    ("font-gpos-mark-chain", "歩数"),
    ("font-gpos-ring", "歩数"),
    ("font-gsub-long-rules", "歩数"),
    ("font-gsub-many-subtables", "歩数"),
    ("font-gsub-long-joins", "歩数"),
    ("font-morx-stuck", "AAT の歩数"),
    ("font-morx-stuck-quiet", "AAT の歩数"),
    ("font-morx-stuck-replacing", "AAT の歩数"),
    ("font-morx-stuck-ligature", "AAT の歩数"),
    ("font-kerx-stuck", "AAT の歩数"),
    ("font-kern-stuck", "AAT の歩数"),
];

/// 頭打ちに当たらない爆弾が、それでも使う歩数の下限（大きい版・小さい版。ふつうの書体なら 0 歩）。
const STEPS: [(&str, [u64; 2]); 8] = [
    ("font-gpos-cursive-few", [4_500_000, 2_200_000]),
    ("font-gpos-cursive-chain", [18_000; 2]),
    ("font-gpos-mark-chain-once", [18_000, 9000]),
    ("font-gsub-cluster-positions", [6000, 60]),
    ("font-gpos-far-pairs", [3_000_000, 6000]),
    ("font-gsub-one-cluster", [600_000, 6000]),
    ("font-kern-wide", [380_000, 3800]),
    ("font-morx-chains", [200; 2]),
];

/// 1 字形の輪郭の手間の上の限り（ほかの頭打ちで止まるか、数えるだけで描けてしまう爆弾）。
const LIGHT: [(&str, u64); 2] = [("font-glyf-self", 10_000), ("font-cff-fdselect", 2000)];

/// 頭打ちが 1 つなくなっても、ほかの頭打ちで止まるか描けてしまう爆弾の、数の上の限り（大きい版・小さい版）。
const MOST: [(&str, &str, [u64; 2]); 6] = [
    ("font-gsub-doubling", "字形", [200_000, 3000]),
    ("font-gsub-mutual", "確保", [600_000, 8000]),
    ("font-gsub-mutual", "手間", [66_000_000, 850_000]),
    ("font-gsub-cluster-positions", "手間", [1_000_000, 10_500]),
    ("font-kern-wide", "歩数", [400_000, 4500]),
    ("font-morx-stuck-replacing", "確保", [500_000, 20_000]),
];

/// 輪郭が空になる字。
const EMPTY: [(&str, &str, GlyphState); 7] = [
    ("font-glyf-self", "ABC", GlyphState::TooComplex),
    ("font-glyf-doubling", "A", GlyphState::TooComplex),
    ("font-glyf-points", "A", GlyphState::TooComplex),
    ("font-cff-calls", "A", GlyphState::TooComplex),
    ("font-gvar-tuples", "A", GlyphState::TooComplex),
    ("font-loca-reversed", "ABC", GlyphState::Broken),
    ("font-cff-fdselect", "ABC", GlyphState::Broken),
];

/// 四角（5 つの命令）でない字：初めの字の、命令の数と手間の下限。
const HEAVY: [(&str, usize, u64); 10] = [
    ("font-cff-curves-bold", 15_000, 700_000),
    ("font-huge-glyphs", 9, 0),
    ("font-huge-glyphs-256", 9, 0),
    ("font-huge-glyphs-20", 9, 0),
    ("font-far-positions", 9, 0),
    ("font-glyf-flags", 65_535, 1_500_000),
    ("font-gvar-heavy", 65_535, 15_000_000),
    ("font-cff-curves", 15_000, 700_000),
    ("font-cff-rolls", 0, 1_500_000),
    ("font-glyf-turned-each", 65_536, 6_000_000),
];

/// 表の中に残っているはずの嘘。
const LIES: [(&str, &[u8; 4], &[u8]); 5] = [
    ("font-cmap12-count", b"cmap", &[0xff; 4]),
    ("font-cmap14-count", b"cmap", &[0xff; 4]),
    ("font-sbix-strikes", b"sbix", &[0, 1, 0, 1, 0xff, 0xff, 0xff, 0xff]),
    ("font-loca-reversed", b"loca", &[0xff; 4]),
    ("font-cff-fdselect", b"CFF ", &[3, 0xff, 0xff, 0, 0, 0, 0, 4]),
];

/// 太さ 900 での字形 1 つの輪郭の、状態・命令の数・手間（可変の書体でなければ、そのままの輪郭）。
fn outline(file: &[u8], glyph: u32) -> (GlyphState, usize, u64) {
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(file.to_vec()) };
    let black = VarAsk {
        weight: 900.0,
        stretch: 100.0,
        style: (0, 0.0),
        size: 20.0,
        optical: true,
        substitute: false,
        settings: &[],
    };
    let mut seen = Vec::new();
    let mut keep = |o: &GlyphOutline<'_>| seen.push((o.state, o.verbs.len(), o.work));
    let one = glyph..glyph.saturating_add(1);
    let varied = font_variations(&source, Some(0), &[black], one.clone(), &Never, &mut |v| keep(&v.outline));
    let read = if varied.glyphs == 0 { font_outlines(&source, Some(0), one, &Never, &mut keep) } else { varied };
    assert_eq!(read.check, Check::Ok);
    let [one] = seen.as_slice() else { panic!("字形 1 つのはずが {seen:?}") };
    *one
}

/// 書体の爆弾は、組版と輪郭の段だけを通しても、狙いの所に当たる：頭打ちはどれに当たるか、輪郭はどう空になるか、描くものはどれだけ
/// 重いか、嘘は表に残っているか。
#[test]
fn hostile_fonts_do_what_is_expected() {
    on_small_stack(|| hit_their_marks(Size::Small));
}

/// 大きい版でも同じ所に当たり、組版の手間は見積もりの段の既定の上限の内（`Capped` は「断る」でなく「頭打ちで続ける」）。
#[test]
#[ignore = "大きい版（debug では長い）"]
fn large_hostile_fonts_do_what_is_expected() {
    on_small_stack(|| hit_their_marks(Size::Full));
    have_the_sizes_they_say(Size::Full);
}

fn hit_their_marks(size: Size) {
    let inputs = bombs(size);
    let mut left: Vec<&str> = [STOPS.map(|s| s.0).to_vec(), STEPS.map(|s| s.0).to_vec()].concat();
    left.extend(MOST.map(|m| m.0));
    left.extend(LIGHT.map(|l| l.0));
    left.extend([EMPTY.map(|e| e.0).to_vec(), HEAVY.map(|h| h.0).to_vec(), LIES.map(|l| l.0).to_vec()].concat());
    left.retain(|name| !inputs.iter().any(|i| i.name == *name));
    assert!(left.is_empty(), "表だけにある名前：{left:?}");

    for i in inputs.iter().filter(|i| !i.fonts.is_empty() && i.expect != Expect::NoSet) {
        let set = font_set(&i.fonts).unwrap();
        // 飛ばされなければ、集まりの 0 番は 1 つ目のファイルの書体
        let file = if i.expect == Expect::Skipped { i.fonts.last() } else { i.fonts.first() }.unwrap();
        for text in texts(&i.svg) {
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
                rtl: false,
            };
            let ot = ot_shape(&set, 0, &input, &Never, &mut |_| ());
            let aat = aat_shape(&set, 0, &AatInput { text, ..AatInput::default() }, &Never, &mut |_| ());
            assert_eq!((ot.check, aat.check), (Check::Ok, Check::Ok), "{}", i.name);
            assert!(ot.work.max(aat.work) < Limits::DEFAULT.estimate_work, "{}：{ot:?} {aat:?}", i.name);
            let stops =
                [(ot.complex, "計画"), (ot.exhausted, "歩数"), (ot.capped, "字形の数"), (aat.stopped, "AAT の歩数")];
            let stops: Vec<&str> = stops.iter().filter(|s| s.0).map(|s| s.1).collect();
            let expected: Vec<&str> = STOPS.iter().filter(|s| s.0 == i.name).map(|s| s.1).collect();
            assert_eq!(stops, expected, "{}：{ot:?} {aat:?}", i.name);
            // 短い文の並びは、字の数に依らない分が重なって、頭打ちに当たる前に断られてもよい
            let short = i.expect == Expect::Either;
            assert!(short || expected.is_empty() == (i.expect != Expect::Capped), "{}", i.name);
            if let Some((_, least)) = STEPS.iter().find(|s| s.0 == i.name) {
                assert!(ot.steps.max(aat.steps) >= size.of(least[0], least[1]), "{}：{ot:?} {aat:?}", i.name);
            }
            for (_, what, most) in MOST.iter().filter(|m| m.0 == i.name) {
                let seen = match *what {
                    "歩数" => ot.steps.max(aat.steps),
                    "手間" => ot.work.max(aat.work),
                    "字形" => ot.glyphs.max(aat.glyphs) as u64,
                    _ => ot.counted_peak.max(aat.counted_peak),
                };
                assert!(seen <= size.of(most[0], most[1]), "{} の{what}：{ot:?} {aat:?}", i.name);
            }
        }

        let text = first_text(&i.svg);
        if let Some((_, tag, lie)) = LIES.iter().find(|l| l.0 == i.name) {
            assert!(table_of(file, tag).unwrap().windows(lie.len()).any(|w| w == *lie), "{}", i.name);
        }
        let empty = EMPTY.iter().find(|e| e.0 == i.name);
        assert_eq!(empty.is_some(), i.expect == Expect::NoOutline, "{}", i.name);
        assert_eq!(LIES.iter().any(|l| l.0 == i.name) && empty.is_none(), i.expect == Expect::Ignored, "{}", i.name);
        let heavy = HEAVY.iter().find(|h| h.0 == i.name);
        // 中身が tspan で始まる爆弾は、どれも A を描く
        let letters = if text.contains('<') { "A" } else { text };
        let mut seen = Vec::new();
        for c in letters.chars().filter(|c| c.is_alphabetic()) {
            if seen.contains(&c) || (heavy.is_some() && !seen.is_empty()) {
                continue;
            }
            seen.push(c);
            let (state, verbs, work) = outline(file, font_glyph(&set, 0, c).unwrap().into());
            let expected = empty.filter(|e| e.1.contains(c)).map_or(GlyphState::Read, |e| e.2);
            assert_eq!(state, expected, "{} の {c}", i.name);
            let light = LIGHT.iter().find(|l| l.0 == i.name);
            assert!(light.is_none_or(|l| work <= l.1), "{} の {c}：{work}", i.name);
            match heavy {
                Some((_, v, w)) => assert!(verbs >= *v && work >= *w, "{} の {c}：{verbs} {work}", i.name),
                None => {
                    assert!(verbs == if state == GlyphState::Read { 5 } else { 0 }, "{} の {c}", i.name)
                }
            }
        }
        assert!(!seen.is_empty(), "{}", i.name);
    }
}

/// 区切りと正規化の段：合成の太字と斜体の印と、数えた確保の山。
fn items_are_built_as_they_say(inputs: &[Input]) {
    let input = |name: &str| inputs.iter().find(|i| i.name == name).unwrap();
    // 太らせだけを見る：線があると、太らせなくても断る
    let bold = &input("font-cff-curves-bold").svg;
    assert!(
        ["font-weight=\"700\"", "font-style=\"italic\""].iter().all(|a| bold.contains(a)) && !bold.contains("stroke")
    );
    // 書体は太字でも斜体でもないので、どちらも合成する
    let slanted = FontQuery {
        families: &[("Sumie Bomb", true)],
        weight: 700.0,
        stretch: 100.0,
        slope: FontSlope::Italic,
        language: "",
        text: &['A'; 4],
    };
    let span = ItemSpan {
        font: slanted,
        caps: 0,
        trim: 0,
        features: &[],
        proportional: false,
        axes: &[],
        spacing: 0.0,
        synthesis: [true; 3],
        placed: &[],
        apart: &[],
        turned: &[],
        seams: &[],
        values: ItemValues::default(),
    };
    let mut marks = Vec::new();
    let bold = font_set(&input("font-cff-curves-bold").fonts).unwrap();
    text_items(&bold, &StyleDefaults::USVG, &[span], &|_, _, _| 0, &mut |p| marks.push(p.marks & 3), &mut |_| ())
        .unwrap();
    assert_eq!(marks, [3; 4]);
    // 異体字の選択子の数（2^32−1）で確保しない
    let text = ['A', '\u{fe00}', 'B'];
    let plain = FontQuery { text: &text, weight: 400.0, slope: FontSlope::Normal, ..slanted };
    let selectors = font_set(&input("font-cmap14-count").fonts).unwrap();
    let span = ItemSpan { font: plain, ..span };
    let peak = text_items(&selectors, &StyleDefaults::USVG, &[span], &|_, _, _| 0, &mut |_| (), &mut |_| ()).unwrap().1;
    assert!(peak < 100_000, "{peak}");
}

/// 頭打ちに当たらない爆弾も、説明に書いた大きさの中身を持つ：領域の数・まとまりの数・持つ字の範囲・text の指定。
fn have_the_sizes_they_say(size: Size) {
    let inputs = bombs(size);
    items_are_built_as_they_say(&inputs);
    let input = |name: &str| inputs.iter().find(|i| i.name == name).unwrap();
    let shape = |name: &str, coords: &[i16]| {
        let i = input(name);
        let text = first_text(&i.svg);
        let text = if text.contains('<') { "A" } else { text };
        let features = [(*b"ccmp", 1, 0, false)];
        let base = OtInput {
            text,
            scripts: &[*b"latn"],
            langs: &[],
            features: &features,
            ranges: &[],
            coords,
            join_marks: true,
            hide: false,
            rtl: false,
        };
        let mut clusters = Vec::new();
        let done = ot_shape(&font_set(&i.fonts).unwrap(), 0, &base, &Never, &mut |g| clusters.push(g.cluster));
        clusters.dedup();
        (done, text.chars().count(), clusters.len())
    };
    let mut coords = [0; 64];
    coords[0] = 8192;
    // 領域の重み（領域 × 軸 × 8）は、組版と送りのそれぞれで払う
    let regions = size.of(2048u16, 64);
    let weights = u64::from(regions).saturating_mul(64 * 8);
    let done = shape("font-var-regions", &coords).0;
    assert!(done.regions == usize::from(regions) && done.work >= weights, "{}", done.work);
    assert_eq!(shape("font-gsub-cluster-positions", &[]).1, size.of(6000, 60));
    assert_eq!(shape("font-gsub-cluster-positions", &[]).2, 1);
    for what in [" x=\"0 1 ", " rotate=\"0 1 ", " dx=\"0 1 ", " letter-spacing=\"1\"", " textLength=\"400\""] {
        assert!(input("font-gsub-cluster-positions").svg.contains(what), "{what}");
    }
    // 鎖の向きと、飛ばす記号は、組んだ結果に出る：つなぎの根は終わりの字、記号はどれも初めの字に付き、組は記号を挟んで当たる
    let glyphs = |name: &str| {
        let features = [(*b"mark", 1, 0, false), (*b"kern", 1, 0, false)];
        let i = input(name);
        let text = first_text(&i.svg);
        let base = OtInput {
            text,
            scripts: &[*b"latn"],
            langs: &[],
            features: &features,
            ranges: &[],
            coords: &[],
            join_marks: true,
            hide: false,
            rtl: false,
        };
        let mut out = Vec::new();
        ot_shape(&font_set(&i.fonts).unwrap(), 0, &base, &Never, &mut |g| out.push((g.advance, g.offset)));
        assert_eq!(out.len(), text.chars().count());
        out
    };
    let ends = |name: &str| {
        let all = glyphs(name);
        (*all.first().unwrap(), *all.last().unwrap())
    };
    let ((_, first), (_, last)) = ends("font-gpos-cursive-chain");
    assert!(first[1] < -200_000 && last[1] == 0, "{first:?} {last:?}");
    // 向きの旗は、lookup ごとに入れ替わる。根の移し替えの再帰は、小さい版でも 3,000 字で見える
    let swing = input("font-gpos-cursive-swing");
    assert!(first_text(&swing.svg).len() >= 3000);
    let gpos = table_of(swing.fonts.first().unwrap(), b"GPOS").unwrap();
    let word = |at: usize| usize::from(u16::from_be_bytes(*gpos.get(at..).unwrap().first_chunk().unwrap()));
    let list = word(8);
    let lookup = |k: usize| list.saturating_add(word(list.saturating_add(k.saturating_mul(2)).saturating_add(2)));
    let flags: Vec<usize> = (0..word(list)).map(|k| word(lookup(k).saturating_add(2)) & 1).collect();
    assert!(flags.len() >= size.of(600, 60) && flags.iter().enumerate().all(|(k, f)| *f == k & 1), "{flags:?}");
    let marks = glyphs("font-gpos-mark-chain-once");
    assert!(marks.iter().skip(1).all(|m| m.1[1] == 4), "{:?}", marks.last());
    let ((first, _), (last, _)) = ends("font-gpos-far-pairs");
    assert!(first[0] >= last[0].saturating_add(90), "{first:?} {last:?}");
    // 曲線の字は、字の型に寄る大きさ（1 em の内）
    for name in ["font-cff-curves", "font-cff-curves-bold"] {
        let source = FontSource { key: FontKey([0; 32]), data: Arc::new(input(name).fonts.first().unwrap().clone()) };
        let mut bounds = None;
        font_outlines(&source, Some(0), 1..2, &Never, &mut |o| bounds = o.bounds);
        assert!(bounds.is_some_and(|b| b.iter().all(|v| (0.0..1.0).contains(v)) && b[2] > 0.1), "{name}：{bounds:?}");
    }
    let set = |name: &str| font_set(&input(name).fonts).unwrap();
    assert!(['A', '\u{ffff}', '\u{10ffff}'].iter().all(|&c| font_has(&set("font-cmap13-all"), 0, c)));
    // 重なる区切り 8,000 個（小さい版は 200 個）。形 4 の区切りは 1 つ 8 バイトで、後ろに字形の並び 65,536 個がある
    let cmap = table_of(input("font-cmap4-overlap").fonts.first().unwrap(), b"cmap").unwrap();
    assert!(cmap.len() >= size.of(131_072 + 64_000, 131_072 + 1600), "{}", cmap.len());
    for (name, px) in [("font-huge-glyphs", "1000"), ("font-huge-glyphs-256", "256"), ("font-huge-glyphs-20", "20")] {
        assert!(input(name).svg.contains(&format!("font-size=\"{px}\"")), "{name}");
    }

    // 軸は 64 本。領域は、送りを本当に変える
    let mut axes = Vec::new();
    font_axes(&font_set(&input("font-var-regions").fonts).unwrap(), 0, &mut |tag, _| axes.push(tag));
    assert_eq!(axes.len(), 64);
    let regions = input("font-var-regions").fonts.first().unwrap();
    let regions = FontSource { key: FontKey([0; 32]), data: Arc::new(regions.clone()) };
    let ask = |weight: f64| VarAsk {
        weight,
        stretch: 100.0,
        style: (0, 0.0),
        size: 20.0,
        optical: true,
        substitute: false,
        settings: &[],
    };
    let mut advances = Vec::new();
    let asks = [400.0, 650.0, 900.0].map(ask);
    let mut paid = Vec::new();
    let done = font_variations(&regions, Some(0), &asks, 0..2, &Never, &mut |v| {
        paid.push(v.advance_work);
        advances.extend(v.advance);
    });
    // 既定の太さの 400 のほかの 2 組は、重みを 1 度ずつと、字形ごとに差分（領域 1 つに 4）を払う
    let deltas = weights / 128;
    assert!(paid.iter().skip(2).all(|p| *p >= deltas), "{paid:?}");
    assert!(done.work >= weights.saturating_mul(2), "{}", done.work);
    advances.sort_unstable();
    advances.dedup();
    assert_eq!(advances.len(), 3, "{advances:?}");

    // 同じ家の書体：太さごとに違う書体を選び、「漢」はどこにもない
    let family = input("font-same-family-4096");
    let weights: Vec<f64> =
        family.svg.split(" font-weight=\"").skip(1).map(|s| s.split_once('"').unwrap().0.parse().unwrap()).collect();
    let (_, span) = family.svg.split_once("<tspan").unwrap();
    let letters: Vec<char> = span.split_once('>').unwrap().1.split_once('<').unwrap().0.chars().collect();
    let query = |&weight: &f64| FontQuery {
        families: &[("Sumie Bomb", true)],
        weight,
        stretch: 100.0,
        slope: FontSlope::Normal,
        language: "",
        text: &letters,
    };
    let queries: Vec<FontQuery<'_>> = weights.iter().map(query).collect();
    let (mut faces, mut missing) = (Vec::new(), Vec::new());
    font_picks(&set(family.name), &StyleDefaults::USVG, &queries, &mut |_, p| {
        faces.push(p.face);
        missing.extend((p.missing == 2).then_some(p.start));
    })
    .unwrap();
    faces.sort_unstable();
    faces.dedup();
    assert_eq!((weights.len(), missing.len()), (size.of(1000, 20), weights.len()));
    assert!(faces.len() >= size.of(900, 15), "{}", faces.len());

    // 同じ組のくり返し：1 度だけ選べば軽く、組ごとに選び直せば、大きい版は断る
    let again = input("font-same-family-repeated");
    let spans = again.svg.matches(">漢</tspan>").count();
    let weights: Vec<f64> = (0..10u16).map(|k| f64::from(k) * 100.0 + 1.0).cycle().take(spans).collect();
    let letters = ['漢'];
    let query = |&weight: &f64| FontQuery {
        families: &[("Sumie Bomb", true)],
        weight,
        stretch: 100.0,
        slope: FontSlope::Normal,
        language: "",
        text: &letters,
    };
    let queries: Vec<FontQuery<'_>> = weights.iter().map(query).collect();
    let set = set(again.name);
    let work = |queries: &[FontQuery<'_>]| {
        let mut missing = Vec::new();
        let done = font_picks(&set, &StyleDefaults::USVG, queries, &mut |_, p| missing.push(p.missing == 2));
        assert!(missing.len() == queries.len() && missing.iter().all(|m| *m));
        done.unwrap().0
    };
    let (all, first) = (work(&queries), work(queries.get(..1).unwrap()));
    assert_eq!(spans, size.of(10_000, 100));
    assert!(all < Limits::DEFAULT.estimate_work / 20, "{all}");
    let each = first.saturating_mul(spans as u64);
    assert!(size == Size::Small || each > Limits::DEFAULT.estimate_work, "{first}");
}

#[test]
fn hostile_fonts_have_the_sizes_they_say() {
    have_the_sizes_they_say(Size::Small);
}

/// 数の嘘は、本物の行も巻き込む：絵の表では、絵のない A まで「絵がある」（字の書体としては持たない字）になり、異体字の表では、本物の
/// 組も引けない。別々の字の爆弾は、字ごとに別の字形を指す。
#[test]
fn lies_and_letters_are_seen_as_described() {
    let inputs = bombs(Size::Small);
    let set = |name: &str| font_set(&inputs.iter().find(|i| i.name == name).unwrap().fonts).unwrap();
    let sbix = set("font-sbix-strikes");
    assert_eq!(['A', 'B', 'C'].map(|c| font_has(&sbix, 0, c)), [false, false, true]);
    let selectors = set("font-cmap14-count");
    assert_eq!(['A', 'B'].map(|c| font_variant(&selectors, 0, c, '\u{fe00}')), [None, None]);
    let turned = inputs.iter().find(|i| i.name == "font-glyf-turned-each").unwrap();
    let mut glyphs: Vec<u16> =
        first_text(&turned.svg).chars().map(|c| font_glyph(&set(turned.name), 0, c).unwrap()).collect();
    glyphs.sort_unstable();
    glyphs.dedup();
    assert_eq!(glyphs.len(), first_text(&turned.svg).chars().count());
}

/// 巨大な字は、描く座標の箱（±2^22）の境を、置いた位置だけでも、字の箱の端でも、両側からまたぐ。
#[test]
fn far_positions_cross_the_edge_of_the_drawing_box() {
    let inputs = bombs(Size::Small);
    let far = inputs.iter().find(|i| i.name == "font-far-positions").unwrap();
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(far.fonts[0].clone()) };
    let mut bounds = None;
    font_outlines(&source, Some(0), 1..2, &Never, &mut |o| bounds = o.bounds);
    // 1 em の 2,048 倍の四角の、大きさ 256 での箱の端
    let half = 256.0 * 32767.0 / 16.0;
    assert_eq!(bounds.unwrap().map(|v| v * 256.0), [-half, -half, half, half]);
    let edge = f64::from(1 << 22);
    for axis in ["x", "y"] {
        let at = |svg: &str| -> Vec<f64> {
            let key = format!(" {axis}=\"");
            svg.split("<text")
                .skip(1)
                .map(|t| t.split_once(&key).unwrap().1.split_once('"').unwrap().0.parse().unwrap())
                .collect()
        };
        let at = at(&far.svg);
        for sign in [1.0, -1.0] {
            // 原点・近い方の端・遠い方の端が、境のちょうど上と、1 つ内と、1 つ外
            for shift in [0.0, half, -half] {
                for d in [-1.0, 0.0, 1.0] {
                    assert!(at.contains(&(sign * (edge + shift + d))), "{axis} {sign} {shift} {d}");
                }
            }
            // 32 ビットの整数で 1/256 px・1/64 px を数えると、ちょうど 1 周する所
            for turn in [256.0, 64.0] {
                assert!(at.contains(&(sign * 65536.0 * 65536.0 / turn)), "{axis} {sign} {turn}");
            }
        }
    }
}
