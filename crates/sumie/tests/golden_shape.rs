//! 組版のゴールデン（`goldens/shape-v<N>.jsonl`。`goldens/README.md`）：字形の番号と位置の整数のダイジェスト。画素が動いたときに、組版か塗りかを
//! 見分ける。行は、組む入力（書体の並び・値の組・字）を全部持つので、行だけから組み直して照らす。
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::disallowed_types
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sumie::fuzzing::{FontQuery, FontSlope, ItemSpan, ItemValues, ShapeInput, ShapeMethod, shape_run, shape_spans};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::font_gen::glyph::{Pt, simple};
use sumie_testkit::font_gen::item::char_font;
use sumie_testkit::font_gen::ot::{Anchor, Classes, GdefSpec, LayoutSpec, Lookup, Script, Spec, Sub, Value};
use sumie_testkit::font_gen::{Be, FontBuilder};
use sumie_testkit::jsonl::Line;

/// 行の鍵（この順）と、値が文字列か。
const KEYS: [(&str, bool); 7] = [
    ("name", true),
    ("fonts", true),
    ("fallback", true),
    ("spans", true),
    ("runs", false),
    ("glyphs", false),
    ("shape", true),
];

fn path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
}

fn file() -> PathBuf {
    path(&format!("goldens/shape-v{}.jsonl", sumie::RENDERER.strip_prefix("sumie-render/").unwrap()))
}

/// 試験用の書体：BLAKE3 → 中身と、`tests/fonts/` からの道。
fn fonts() -> BTreeMap<String, (Arc<Vec<u8>>, String)> {
    let mut out = BTreeMap::new();
    for dir in ["resvg", "aat", "made"] {
        for f in std::fs::read_dir(path("../../tests/fonts").join(dir)).unwrap() {
            let f = f.unwrap().path();
            if f.extension().is_some_and(|e| e == "ttf" || e == "otf") {
                let data = std::fs::read(&f).unwrap();
                let name = format!("{dir}/{}", f.file_name().unwrap().to_str().unwrap());
                out.insert(blake3::hash(&data).to_hex().to_string(), (Arc::new(data), name));
            }
        }
    }
    out
}

/// 約物の墨の箱（左・下・右・上）。1 em は 1,000。閉じの端は、ちょうど半分に置く。
const PUNCTS: [(char, [i16; 4]); 8] = [
    ('「', [520, 100, 930, 860]),
    ('」', [70, -60, 500, 700]),
    ('（', [640, -80, 940, 880]),
    ('）', [60, -80, 360, 880]),
    ('、', [70, -90, 300, 160]),
    ('。', [60, -70, 330, 200]),
    ('・', [400, 280, 600, 480]),
    ('漢', [40, -80, 960, 860]),
];

/// 約物を詰める書体：名前と、組み立て器で作った中身。1 つ目は `halt` だけ、2 つ目は `chws` も持つ。
fn punct_fonts() -> [(&'static str, Vec<u8>); 2] {
    // 角の丸い（曲線の操作点が箱の角にある）字形
    let shape = |[l, b, r, t]: [i16; 4]| {
        let (x, y) = (l + (r - l) / 2, b + (t - b) / 2);
        let points: [Pt; 8] = [
            (l, y, true),
            (l, t, false),
            (x, t, true),
            (r, t, false),
            (r, y, true),
            (r, b, false),
            (x, b, true),
            (l, b, false),
        ];
        simple(&[&points])
    };
    let chars: String = PUNCTS.iter().map(|p| p.0).collect();
    let none = [const { Vec::new() }; 4];
    let glyphs: Vec<Vec<u8>> = none
        .iter()
        .take(1)
        .cloned()
        .chain(PUNCTS.iter().map(|p| shape(p.1)))
        .chain(none.iter().skip(1).cloned())
        .collect();
    let left = |g: usize| g.checked_sub(1).and_then(|g| PUNCTS.get(g)).map_or(0, |p| p.1[0]);
    let hmtx = (0..glyphs.len()).fold(Be::new(), |b, g| b.u16(1000).i16(left(g)));
    // 開きは左へ寄せてから、閉じと句読点はそのまま、送りを半分にする
    let half = |g: u16| Value { nums: [if g == 1 || g == 3 { -500 } else { 0 }, 0, -500, 0], ..Value::default() };
    let halves = Lookup::new(1, vec![Sub::Values(5, (1..=6).map(|g| (g, half(g))).collect())]);
    // 閉じの後ろに閉じか開きが続けば、閉じの送りを半分にする
    let closes = [2, 4, 5, 6].map(|g| (g, (1..=6).map(|n| (n, Value::advance(-500), Value::default())).collect()));
    let pairs = Lookup::new(2, vec![Sub::Pairs([4, 0], closes.into())]);
    let build = |family: &str, features: &[([u8; 4], Vec<u16>)]| {
        let gpos = Some(LayoutSpec::simple(features, vec![halves.clone(), pairs.clone()]));
        let base = char_font(family, "Regular", 400, &chars).with_glyf(&glyphs, false).table(b"hmtx", hmtx.0.clone());
        Spec { gpos, ..Spec::default() }.tables(base).build()
    };
    [
        ("SumieTestHalt-Regular.ttf", build("Sumie Test Halt", &[(*b"halt", vec![0])])),
        ("SumieTestChws-Regular.ttf", build("Sumie Test Chws", &[(*b"chws", vec![1]), (*b"halt", vec![0])])),
    ]
}

/// ヘブライ文字の書体の字（1 〜）：文字・記号・括弧・合成済みの字。
const HEBREW: &str = "אבשל\u{5b0}\u{5b7}\u{5bc}\u{5c1}()1\u{fb2a}\u{fb2e}\u{fb49}";
/// つながる文字の書体の字（1 〜）：シリア文字・ンコ文字・モンゴル文字・記号。
const JOINED: &str = "ܒܐܕܘ\u{7ca}\u{7cb}\u{1820}\u{1828}\u{730}\u{7eb}";

/// 四角の字形の書体（字 `chars` が字形 1 から。形の違う写しを `copies` 組、うしろに足す）。送りと箱は、字形ごとに変える。
fn box_font(family: &str, chars: &str, marks: &[u16], copies: u32) -> FontBuilder {
    let n = u16::try_from(chars.chars().count()).unwrap();
    let extra = (0..u32::from(n) * copies).map(|k| char::from_u32(0xf0000 + k).unwrap());
    let all: String = chars.chars().chain(extra).collect();
    let last = all.chars().count() as u16;
    let mark = |g: u16| marks.contains(&((g - 1) % n + 1));
    let shape = |g: u16| {
        let g = g as i16;
        let [l, b, r, t] = if mark(g as u16) {
            [30, 500, 130 + g, 590 + g]
        } else {
            [40 + g, -10 * (g % 4), 420 + 3 * g, 480 + 5 * g]
        };
        simple(&[&[(l, b, true), (l, t, true), (r, t, true), (r, b, true)]])
    };
    let drawn = |g: u16| (1..=last).contains(&g);
    let glyphs: Vec<Vec<u8>> = (0..last + 4).map(|g| if drawn(g) { shape(g) } else { vec![] }).collect();
    let left = |g: u16| {
        if !drawn(g) {
            0
        } else if mark(g) {
            30
        } else {
            40 + g as i16
        }
    };
    let hmtx = (0..last + 4).fold(Be::new(), |b, g| b.u16(500 + 7 * g).i16(left(g)));
    char_font(family, "Regular", 400, &all).with_glyf(&glyphs, false).table(b"hmtx", hmtx.0)
}

/// 右から左とつながる文字の書体：ヘブライ文字（`GPOS` のあるものと、ないもの）と、つなぎの形・続け書きの結び・記号を持つもの。
fn joined_fonts() -> [(&'static str, Vec<u8>); 3] {
    let tagged = |tags: &[&[u8; 4]], features: &[([u8; 4], Vec<u16>)], lookups| {
        let mut spec = LayoutSpec::simple(features, lookups);
        let default = spec.scripts[0].default.clone();
        spec.scripts = tags.iter().map(|t| Script { tag: **t, default: default.clone(), langs: vec![] }).collect();
        spec
    };
    let gdef = |n: u16, marks: &[u16]| {
        let class = |g| if marks.contains(&((g - 1) % n + 1)) { 3 } else { 1 };
        Some(GdefSpec {
            classes: Some(Classes::of(&(1..=n).map(|g| (g, class(g))).collect::<Vec<_>>())),
            ..GdefSpec::default()
        })
    };
    let hebrew = [5, 6, 7, 8];
    let anchors = |g: u16| vec![Some(Anchor::new(200 + 9 * g as i16, 510)), Some(Anchor::new(180, -40 - g as i16))];
    let stuck = vec![
        (5, 1, Anchor::new(70, 560)),
        (6, 1, Anchor::new(75, 555)),
        (7, 1, Anchor::new(60, 520)),
        (8, 0, Anchor::new(90, 500)),
    ];
    let on_marks = vec![(8, 0, Anchor::new(90, 500))];
    let kern =
        |a, list: &[(u16, i16)]| (a, list.iter().map(|&(b, v)| (b, Value::advance(v), Value::default())).collect());
    let gpos = tagged(
        &[b"DFLT", b"hebr"],
        &[(*b"kern", vec![0]), (*b"mark", vec![1]), (*b"mkmk", vec![2])],
        vec![
            Lookup {
                flag: 8,
                ..Lookup::new(2, vec![Sub::Pairs([4, 0], vec![kern(1, &[(2, -60), (4, 35)]), kern(4, &[(1, -25)])])])
            },
            Lookup::new(4, vec![Sub::Marks(2, stuck, (1..=4).map(|g| (g, anchors(g))).collect())]),
            Lookup::new(6, vec![Sub::Marks(1, on_marks, vec![(7, vec![Some(Anchor::new(65, 610))])])]),
        ],
    );
    let mirrored = Lookup::new(1, vec![Sub::Single(vec![(11, 9)])]);
    let gsub = tagged(&[b"hebr"], &[(*b"rtlm", vec![0])], vec![mirrored]);
    let placed = Spec { gdef: gdef(14, &hebrew), gsub: Some(gsub), gpos: Some(gpos), ..Spec::default() };
    let bare = Spec { gdef: gdef(14, &hebrew), ..Spec::default() };
    // 形 `k` の字形は 10 (k + 1) ＋ 字の番号
    let forms: [[u8; 4]; 7] = [*b"fin2", *b"fin3", *b"fina", *b"init", *b"isol", *b"med2", *b"medi"];
    let lookups = (0..7u16)
        .map(|k| Lookup::new(1, vec![Sub::Single((1..=8).map(|g| (g, 10 * (k + 1) + g)).collect())]))
        .collect();
    let features: Vec<_> = (0u16..).zip(forms).map(|(k, t)| (t, vec![k])).collect();
    let tags: [&[u8; 4]; 3] = [b"mong", b"nko ", b"syrc"];
    // 続け書きの結びは、語の終わりの字から上へ積む
    let ends = (1..=78u16)
        .filter(|g| (1..=8).contains(&(g % 10)))
        .map(|g| (g, Some(Anchor::new(20, 60)), Some(Anchor::new(450, 15))))
        .collect();
    let cursive = Lookup { flag: 9, ..Lookup::new(3, vec![Sub::Cursive(ends)]) };
    let bases = (1..=78u16)
        .filter(|g| (1..=8).contains(&(g % 10)))
        .map(|g| (g, vec![Some(Anchor::new(150 + g as i16, 640))]))
        .collect();
    let marks =
        Lookup::new(4, vec![Sub::Marks(1, vec![(9, 0, Anchor::new(80, 520)), (10, 0, Anchor::new(85, 515))], bases)]);
    let joined = Spec {
        gdef: gdef(10, &[9, 10]),
        gsub: Some(tagged(&tags, &features, lookups)),
        gpos: Some(tagged(&tags, &[(*b"curs", vec![0]), (*b"mark", vec![1])], vec![cursive, marks])),
        ..Spec::default()
    };
    [
        ("SumieTestHebrew-Regular.ttf", placed.tables(box_font("Sumie Test Hebrew", HEBREW, &hebrew, 0)).build()),
        (
            "SumieTestHebrewBare-Regular.ttf",
            bare.tables(box_font("Sumie Test Hebrew Bare", HEBREW, &hebrew, 0)).build(),
        ),
        ("SumieTestJoined-Regular.ttf", joined.tables(box_font("Sumie Test Joined", JOINED, &[9, 10], 7)).build()),
    ]
}

/// 組み立てた書体（`tests/fonts/made/`）の全部。
fn made_fonts() -> Vec<(&'static str, Vec<u8>)> {
    punct_fonts().into_iter().chain(joined_fonts()).collect()
}

/// 置いてある書体は、組み立て器で作ったものとバイトまで同じ。
#[test]
fn made_fonts_match_the_builder() {
    for (name, data) in made_fonts() {
        assert!(std::fs::read(path("../../tests/fonts/made").join(name)).unwrap() == data, "{name}");
    }
}

/// 組み立て器を変えたときに、書体を作り直す（組版のゴールデンの行の鍵も変わる）。
#[test]
#[ignore = "手で回す：tests/fonts/made/ を作り直す"]
fn write_made_fonts() {
    for (name, data) in made_fonts() {
        std::fs::write(path("../../tests/fonts/made").join(name), data).unwrap();
    }
}

/// 値の組 1 つ：`鍵=値` を `;` でつなぐ。書いていない鍵は初めの値。`text` は字の 16 進を空白でつないだもの。
#[derive(Default)]
struct Span {
    families: Vec<(String, bool)>,
    weight: f64,
    stretch: f64,
    italic: bool,
    lang: String,
    caps: u8,
    trim: u8,
    features: Vec<([u8; 4], u32)>,
    axes: Vec<([u8; 4], f64)>,
    proportional: bool,
    spacing: f64,
    /// 太字・斜体・小型の大文字の合成を止める（書いたものだけ偽）
    synthesis: [bool; 3],
    placed: Vec<u32>,
    apart: Vec<u32>,
    turned: Vec<u32>,
    /// `x` の付いた番号は、つながりの形も切れる境
    seams: Vec<(u32, bool)>,
    values: ItemValues,
    /// 文を 1 つの区切りとして、文字の種類と向きを決めて組む。あれば、
    /// ほかの鍵は `features`・`before`・`after`・`text` だけを読み、書体は初めの 1 つ
    whole: Option<([u8; 4], bool)>,
    /// `whole` の区切りの、前と後ろの字（つなぎの形が見る）
    around: [Vec<char>; 2],
    text: Vec<char>,
}

fn named<T: std::str::FromStr>(v: &str) -> Vec<([u8; 4], T)>
where
    T::Err: std::fmt::Debug,
{
    v.split(',')
        .map(|f| f.split_once(' ').unwrap())
        .map(|(n, v)| (*n.as_bytes().as_array().unwrap(), v.parse().unwrap()))
        .collect()
}

fn span(text: &str) -> Span {
    let mut s = Span { weight: 400.0, stretch: 100.0, synthesis: [true; 3], ..Span::default() };
    for (k, v) in text.split(';').map(|p| p.split_once('=').unwrap()) {
        let n = || v.parse::<f64>().unwrap();
        let places = || v.split(' ').map(|k| k.parse().unwrap()).collect::<Vec<u32>>();
        let chars = || {
            let c = |c: &str| char::from_u32(u32::from_str_radix(c, 16).unwrap()).unwrap();
            v.split(' ').filter(|c| !c.is_empty()).map(c).collect::<Vec<char>>()
        };
        match k {
            "font" => s.families = v.split(',').map(|n| (n.to_owned(), false)).collect(),
            "weight" => s.weight = n(),
            "stretch" => s.stretch = n(),
            "italic" => s.italic = v == "1",
            "lang" => v.clone_into(&mut s.lang),
            "caps" => s.caps = v.parse().unwrap(),
            "trim" => s.trim = v.parse().unwrap(),
            "features" => s.features = named(v),
            "axes" => s.axes = named(v),
            "proportional" => s.proportional = v == "1",
            "letter-spacing" => s.spacing = n(),
            "no-synthesis" => {
                for k in places() {
                    s.synthesis[k as usize] = false;
                }
            }
            "placed" => s.placed = places(),
            "apart" => s.apart = places(),
            "turned" => s.turned = places(),
            "seams" => {
                let one = |k: &str| (k.trim_end_matches('x').parse().unwrap(), k.ends_with('x'));
                s.seams = v.split(' ').map(one).collect();
            }
            "size" => s.values.size = n(),
            "variants" => s.values.variants = v.parse().unwrap(),
            "kerning" => s.values.kerning = v.parse().unwrap(),
            "rendering" => s.values.rendering = v.parse().unwrap(),
            "adjust" => {
                s.values.adjust = v.split_once(' ').map(|(m, a)| (m.parse().unwrap(), a.parse().unwrap())).unwrap()
            }
            "whole" => {
                let (script, direction) = v.split_once(' ').unwrap();
                assert!(["ltr", "rtl"].contains(&direction), "{v}");
                s.whole = Some((*script.as_bytes().as_array().unwrap(), direction == "rtl"));
            }
            "before" => s.around[0] = chars(),
            "after" => s.around[1] = chars(),
            "text" => s.text = chars(),
            _ => panic!("知らない鍵 {k}"),
        }
    }
    s
}

/// 行の入力を組んで、答えを付けた行を返す。
fn shaped(
    have: &BTreeMap<String, (Arc<Vec<u8>>, String)>,
    name: &str,
    fonts: &str,
    fallback: &str,
    spans: &str,
) -> Line {
    let sources: Vec<FontSource> = (0u8..)
        .zip(fonts.split(','))
        .map(|(k, f)| {
            let data = &have.get(f).unwrap_or_else(|| panic!("{name}：書体 {f} が tests/fonts/ にない")).0;
            FontSource { key: FontKey([k; 32]), data: data.clone() }
        })
        .collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    let parsed: Vec<Span> = spans.split('/').map(span).collect();
    let families: Vec<Vec<(&str, bool)>> =
        parsed.iter().map(|s| s.families.iter().map(|(n, g)| (&**n, *g)).collect()).collect();
    let items: Vec<ItemSpan<'_>> = parsed
        .iter()
        .zip(&families)
        .map(|(s, families)| ItemSpan {
            font: FontQuery {
                families,
                weight: s.weight,
                stretch: s.stretch,
                slope: if s.italic { FontSlope::Italic } else { FontSlope::Normal },
                language: &s.lang,
                text: &s.text,
            },
            caps: s.caps,
            trim: s.trim,
            features: &s.features,
            proportional: s.proportional,
            spacing: s.spacing,
            axes: &s.axes,
            synthesis: s.synthesis,
            placed: &s.placed,
            apart: &s.apart,
            turned: &s.turned,
            seams: &s.seams,
            values: s.values,
        })
        .collect();
    // 並びは u32 の始め・終わり・書体・座標・値の組・印・1 em と、f64 の倍率・`trak`。字形は、欄を i64 で並べる。どれもリトルエンディアン
    let (mut runs, mut glyphs) = (Vec::new(), Vec::new());
    let (mut run_count, mut glyph_count) = (0u32, 0u32);
    // 区切りを決めて組む行は、並びの欄が 0 で、字形の欄は番号・まとまり・送り・ずれだけ
    if let [Span { whole: Some((script, rtl)), text, around, features, .. }] = &parsed[..] {
        let [text, before, after] = [text, &around[0], &around[1]].map(|c| c.iter().collect::<String>());
        let input = ShapeInput {
            text: &text,
            lang: "",
            features,
            variations: &[],
            point_size: None,
            method: ShapeMethod::Auto,
            rtl: Some(*rtl),
            script: Some(*script),
            before: &before,
            after: &after,
        };
        let done = shape_run(&set, 0, &input, &mut |g| {
            glyph_count += 1;
            let numbers = [0, g.glyph, 0, g.cluster, 0, 0].map(i64::from);
            let places = [g.advance[0], g.advance[1], g.offset[0], g.offset[1]].map(i64::from);
            glyphs.extend(numbers.iter().chain(&places).flat_map(|v| v.to_le_bytes()));
        });
        assert_eq!(done, Ok(true), "{name}");
        return line([name, fonts, fallback, spans], (1, &[]), (glyph_count, &glyphs));
    }
    assert!(parsed.iter().all(|s| s.whole.is_none()), "{name}：`whole` は 1 つの組だけ");
    let list: Vec<&'static str> =
        fallback.split(',').filter(|n| !n.is_empty()).map(|n| &*n.to_owned().leak()).collect();
    let style = StyleDefaults { fallback: &list, ..StyleDefaults::USVG };
    shape_spans(
        &set,
        &style,
        &items,
        &mut |r| {
            run_count += 1;
            for v in [r.start, r.end, r.face, r.coords, r.style, r.marks, r.em] {
                runs.extend(v.to_le_bytes());
            }
            runs.extend([r.scale, r.track].iter().flat_map(|v| v.to_bits().to_le_bytes()));
        },
        &mut |g| {
            glyph_count += 1;
            let numbers = [g.run, g.glyph.into(), g.flags.into(), g.cluster, g.source, g.tracks].map(i64::from);
            let places = [g.advance[0], g.advance[1], g.offset[0], g.offset[1]].map(i64::from);
            glyphs.extend(numbers.iter().chain(&places).flat_map(|v| v.to_le_bytes()));
        },
    )
    .unwrap();
    line([name, fonts, fallback, spans], (run_count, &runs), (glyph_count, &glyphs))
}

/// 入力と、答え（並びと字形の、数と欄のバイト）の行。
fn line([name, fonts, fallback, spans]: [&str; 4], runs: (u32, &[u8]), glyphs: (u32, &[u8])) -> Line {
    let mut hash = blake3::Hasher::new();
    hash.update(&runs.0.to_le_bytes()).update(runs.1).update(&glyphs.0.to_le_bytes()).update(glyphs.1);
    Line::new()
        .str("name", name)
        .str("fonts", fonts)
        .str("fallback", fallback)
        .str("spans", spans)
        .int("runs", runs.0)
        .int("glyphs", glyphs.0)
        .str("shape", hash.finalize().to_hex().to_string())
}

/// 今の版のファイルのどの行も、組み直すとバイトまで同じ。
#[test]
fn shapes_match_the_goldens() {
    let have = fonts();
    let text = std::fs::read_to_string(file()).unwrap();
    assert!(text.ends_with('\n') && !text.contains('\r'), "改行で終わり、CR を持たない");
    let (mut names, mut bad) = (BTreeSet::new(), Vec::new());
    for (no, l) in text.lines().enumerate() {
        let line = Line::parse(l).unwrap_or_else(|e| panic!("{} 行目：{e}", no + 1));
        for (k, string) in KEYS {
            assert!(
                if string { line.get_str(k).is_some() } else { line.get_int(k).is_some() },
                "{} 行目の {k}",
                no + 1
            );
        }
        let at = |k| line.get_str(k).unwrap();
        assert!(names.insert(at("name").to_owned()), "名前が重なる：{}", at("name"));
        let now = shaped(&have, at("name"), at("fonts"), at("fallback"), at("spans")).to_json();
        if now != l {
            bad.push(format!("{l}\n  → {now}"));
        }
    }
    assert!(bad.is_empty(), "組みが変わった行 {}：\n{}", bad.len(), bad.join("\n"));
}

/// ファイルの例は、一覧（[`cases`]）と同じ名前・同じ順（例が黙って減らない・足し忘れない）。
#[test]
fn the_file_has_every_case() {
    let text = std::fs::read_to_string(file()).unwrap();
    let name = |l: &str| Line::parse(l).unwrap().get_str("name").unwrap().to_owned();
    let have: Vec<String> = text.lines().map(name).collect();
    assert_eq!(have, cases().into_iter().map(|c| c.0).collect::<Vec<_>>());
}

/// 版の順のファイルの中身から、次の版に受け継いでいない例を並べる（名前・書体・代わりの並び・値の組。結果は変わってよい）。
fn lost_cases(versions: &[String]) -> Vec<String> {
    let rows = |text: &String| -> BTreeSet<Vec<String>> {
        let row = |l: &str| {
            let line = Line::parse(l).unwrap();
            ["name", "fonts", "fallback", "spans"].iter().map(|k| line.get_str(k).unwrap().to_owned()).collect()
        };
        text.lines().map(row).collect()
    };
    let pairs = versions.iter().zip(versions.iter().skip(1));
    pairs.flat_map(|(a, b)| rows(a).difference(&rows(b)).map(|r| r[0].clone()).collect::<Vec<_>>()).collect()
}

/// ゴールデンの見張り（`scripts/check-goldens-append-only.sh`）が `src/lib.rs` の文面から読む版が、本当の版と同じ：`RENDERER` の出る行は、行の注釈の
/// ほかには 1 つだけで、決めた形。
#[test]
fn the_guard_reads_the_real_version() {
    let lib = std::fs::read_to_string(path("src/lib.rs")).unwrap();
    let rows: Vec<&str> = lib.lines().filter(|l| l.contains("RENDERER") && !l.trim_start().starts_with("//")).collect();
    assert_eq!(rows, [format!("pub const RENDERER: &str = \"{}\";", sumie::RENDERER)]);
    let number = sumie::RENDERER.strip_prefix("sumie-render/").unwrap();
    assert_eq!(number.parse::<u32>().unwrap().to_string(), number);
}

/// 版は 0 から切れ目なくあり、古い版の例は、次の版にも同じ入力である（ADR-41 (7)）。
#[test]
fn old_cases_stay_in_later_versions() {
    let current: u32 = sumie::RENDERER.rsplit('/').next().unwrap().parse().unwrap();
    let folder = file().parent().unwrap().to_owned();
    let read = |v| std::fs::read_to_string(folder.join(format!("shape-v{v}.jsonl"))).unwrap();
    assert_eq!(lost_cases(&(0..=current).map(read).collect::<Vec<_>>()), Vec::<String>::new());
    // 確かめる関数の自己試験
    let row = |name: &str, spans: &str| {
        format!("{{\"name\":\"{name}\",\"fonts\":\"\",\"fallback\":\"\",\"spans\":\"{spans}\"}}\n")
    };
    let first = row("a", "x") + &row("b", "y");
    assert_eq!(lost_cases(&[first.clone(), first.clone() + &row("c", "z")]), Vec::<String>::new());
    assert_eq!(lost_cases(&[first.clone(), row("a", "x")]), ["b"]);
    assert_eq!(lost_cases(&[first, row("a", "x") + &row("b", "z")]), ["b"]);
}

/// 版 0 の間だけ：例の一覧から、ファイルを作り直す（版 1 からは、行を後ろに足すだけにする）。
#[test]
#[ignore = "手で回す：組みを変えたときに、版 0 の行を作り直す"]
fn regenerate_shapes() {
    assert_eq!(sumie::RENDERER, "sumie-render/0", "凍結した版の行は作り直さない");
    let have = fonts();
    let key = |name: &str| {
        let found = have.iter().find(|(_, f)| f.1 == name).unwrap_or_else(|| panic!("{name} がない"));
        found.0.clone()
    };
    let mut out = String::new();
    for (name, files, fallback, spans) in cases() {
        let fonts: Vec<String> = files.iter().map(|f| key(f)).collect();
        out.push_str(&shaped(&have, &name, &fonts.join(","), fallback, &spans).to_json());
        out.push('\n');
    }
    std::fs::write(file(), out).unwrap();
}

/// 名前・書体のファイル・代わりの並び・値の組。
type Case = (String, Vec<&'static str>, &'static str, String);

const SANS: &str = "resvg/NotoSans-Regular.ttf";
const BOLD: &str = "resvg/NotoSans-Bold.ttf";
const ITALIC: &str = "resvg/NotoSans-Italic.ttf";
const JAPANESE: &str = "resvg/MPLUS1p-Regular.ttf";
const FLEX: &str = "resvg/RobotoFlex.subset.ttf";
const SOURCE: &str = "resvg/SourceSansPro-Regular.ttf";

/// 書体 1 つずつに当てる文。
const TEXTS: [(&str, &str); 8] = [
    ("kerning", "AVATAR To, Yo. LT r."),
    ("ligatures", "office fjord afflict ffl fi\u{323}"),
    ("marks", "e\u{301}x a\u{323}\u{302} é ệ o\u{308}\u{304} i\u{307} j\u{301} q\u{303}"),
    ("fractions", "1\u{2044}2 11/12 3\u{2044}4\u{2044}5"),
    ("spaces", "a\u{2003}b\u{2009}c\u{a0}d\u{2007}e\u{202f}f\u{3000}g\u{2010}h\u{2011}i"),
    ("invisible", "a\u{200b}b\u{200d}c\u{ad}d\u{fe0f}e\u{2060}f\u{200c}i"),
    ("greek", "Ελλάδα ΐ ᾳ ώς ΰ"),
    ("cyrillic", "Привет й и\u{306} Ђ Ґ"),
];

fn text(t: &str) -> String {
    t.chars().map(|c| format!("{:x}", u32::from(c))).collect::<Vec<_>>().join(" ")
}

/// 書体ごとに、どの文も（方式：OpenType・AAT・両方・表のない書体）。
fn cases_of_each_font(out: &mut Vec<Case>) {
    let faces: [(&str, &'static str, &str); 13] = [
        ("noto-sans", SANS, "Noto Sans"),
        ("noto-serif", "resvg/NotoSerif-Regular.ttf", "Noto Serif"),
        ("noto-mono", "resvg/NotoMono-Regular.ttf", "Noto Mono"),
        ("source", SOURCE, "Source Sans Pro"),
        ("yellowtail", "resvg/Yellowtail-Regular.ttf", "Yellowtail"),
        ("sedgwick", "resvg/SedgwickAveDisplay-Regular.ttf", "Sedgwick Ave Display"),
        ("roboto-flex", FLEX, "Roboto Flex"),
        ("mplus", JAPANESE, "Mplus 1p"),
        ("aat", "aat/SumieTestAAT-Regular.ttf", "Sumie Test AAT"),
        ("aat-kern", "aat/SumieTestAATKern-Regular.ttf", "Sumie Test AAT Kern"),
        ("aat-mixed", "aat/SumieTestAATMixed-Regular.ttf", "Sumie Test AAT Mixed"),
        ("aat-track", "aat/SumieTestAATTrack-Regular.ttf", "Sumie Test AAT Track"),
        ("aat-later", "aat/SumieTestAATLater-Regular.ttf", "Sumie Test AAT Later"),
    ];
    for (short, file, family) in faces {
        for (what, t) in TEXTS {
            out.push((format!("{short}/{what}"), vec![file], "", format!("font={family};text={}", text(t))));
        }
    }
}

fn cases() -> Vec<Case> {
    let mut out: Vec<Case> = Vec::new();
    cases_of_each_font(&mut out);
    let mut add = |name: &str, files: &[&'static str], fallback: &'static str, spans: &[(&str, &str)]| {
        let spans: Vec<String> = spans.iter().map(|(v, t)| format!("{v};text={}", text(t))).collect();
        out.push((name.to_owned(), files.to_vec(), fallback, spans.join("/")));
    };
    // 値の組
    let source = |v: &str| format!("font=Source Sans Pro{v}");
    for (name, values) in [
        ("small-caps", ";caps=1"),
        ("all-small-caps", ";caps=2"),
        ("unicase", ";caps=5"),
        ("features", ";features=onum 1,ss01 1,liga 0,frac 1"),
        ("no-kerning", ";kerning=2"),
        ("speed", ";rendering=1"),
        ("letter-spacing", ";letter-spacing=2"),
        ("ex-height", ";adjust=1 0.6"),
        ("from-font", ";adjust=2 -1"),
        ("large", ";size=96"),
    ] {
        add(&format!("source/{name}"), &[SOURCE], "", &[(&source(values), "Office AVATAR ﬁ 1\u{2044}2 012 é")]);
    }
    for caps in 1..=6 {
        // 小型の大文字の字形のない書体
        let v = format!("font=Noto Sans;caps={caps}");
        add(&format!("noto-sans/caps-{caps}"), &[SANS], "", &[(&v, "Straße ﬁ ŉ 12 (a) Ή")]);
    }
    for (name, v) in [
        ("light", "weight=300"),
        ("heavy", "weight=900"),
        ("narrow", "stretch=75"),
        ("small", "size=8"),
        ("large", "size=144"),
        ("axes", "axes=GRAD 100,slnt -7.5"),
        ("axes-width", "axes=XTRA 380"),
        ("oblique", "italic=1"),
    ] {
        add(
            &format!("roboto-flex/{name}"),
            &[FLEX],
            "",
            &[(&format!("font=Roboto Flex;{v}"), "AVATAR To fig e\u{301}")],
        );
    }
    for (name, v) in [("tracks-12", "size=12"), ("tracks-40", "size=40"), ("tracks-spaced", "size=40;letter-spacing=1")]
    {
        let v = format!("font=Sumie Test AAT Track;{v}");
        add(name, &["aat/SumieTestAATTrack-Regular.ttf"], "", &[(&v, "Track e\u{301}a fi")]);
    }
    // Apple の表と値（`kerx` と `morx`・状態機械の `kern`・足す量）
    for (short, file, family) in [
        ("aat", "aat/SumieTestAAT-Regular.ttf", "Sumie Test AAT"),
        ("aat-kern", "aat/SumieTestAATKern-Regular.ttf", "Sumie Test AAT Kern"),
        ("aat-mixed", "aat/SumieTestAATMixed-Regular.ttf", "Sumie Test AAT Mixed"),
        ("aat-track", "aat/SumieTestAATTrack-Regular.ttf", "Sumie Test AAT Track"),
    ] {
        for (name, v) in [
            ("no-kerning", "kerning=2"),
            ("letter-spacing", "letter-spacing=2"),
            ("features", "features=liga 0,smcp 1,dlig 1,kern 256"),
            ("small-caps", "caps=1"),
            ("variants", "variants=2"),
            ("adjusted", "size=12;adjust=1 0.9"),
            ("synthetic", "weight=700;italic=1"),
        ] {
            let v = format!("font={family};{v}");
            add(&format!("{short}/{name}"), &[file], "", &[(&v, "AVA office fi\u{301} e\u{301}x To 1\u{2044}2")]);
        }
    }
    // `morx` の並べ替え（`ki`）と挿入（`=`）
    for (name, v) in [
        ("moves", ""),
        ("moves-spaced", ";letter-spacing=2"),
        ("moves-synthetic", ";weight=700;italic=1"),
        ("moves-all-small-caps", ";caps=2"),
    ] {
        let v = format!("font=Sumie Test AAT Later{v}");
        let t = "kiki=k=i ki\u{301}\u{323} =\u{301} a=\u{2003}=b";
        add(&format!("aat-later/{name}"), &["aat/SumieTestAATLater-Regular.ttf"], "", &[(&v, t)]);
    }
    // `font-variant-*`（ビット 1 つずつ。この書体で字形の替わるもの）
    for bit in [1, 9, 10, 12, 14, 15, 25, 26] {
        let v = source(&format!(";variants={}", 1u32 << bit));
        add(&format!("source/variants-{bit}"), &[SOURCE], "", &[(&v, "Office fjord 0123 1\u{2044}2 1st H2O a")]);
    }
    for (name, v) in [("other-tables", "frac 0"), ("off", "frac 0,numr 0")] {
        let v = format!("font=Noto Sans;features={v}");
        add(&format!("noto-sans/fraction-{name}"), &[SANS], "", &[(&v, "1\u{2044}2 13\u{2044}40")]);
    }
    // 書体にない太字・斜体の、記号の置き場（位置の表のない書体）
    for (name, v) in
        [("plain", ""), ("bold", ";weight=700"), ("slanted", ";italic=1"), ("both", ";weight=700;italic=1")]
    {
        let v = format!("font=Noto Mono{v}");
        add(
            &format!("noto-mono/marks-{name}"),
            &["resvg/NotoMono-Regular.ttf"],
            "",
            &[(&v, "a\u{301} b\u{323} x\u{302}\u{327}")],
        );
    }
    cases_of_borders(&mut add);
    cases_of_japanese(&mut add);
    cases_of_many_fonts(&mut add);
    cases_of_joined(&mut out);
    out
}

/// 右から左とつながる文字：区切り 1 つを、文字の種類と向きを決めて組む。
fn cases_of_joined(out: &mut Vec<Case>) {
    let mut add = |name: &str, file: &'static str, whole: &str, more: &str, t: &str| {
        out.push((format!("joined/{name}"), vec![file], "", format!("whole={whole}{more};text={}", text(t))));
    };
    for (name, more, t) in [
        ("arabic", "", "السلام عليكم"),
        ("arabic-marks", "", "مُحَمَّدٌ رَسُولُ ٱللَّهِ"),
        ("arabic-digits", "", "١٢٣ (بيت) 45"),
        ("arabic-inside", ";before=628 64e;after=64e 644", "ب"),
        ("arabic-marks-order", "", "ب\u{64e}\u{651}\u{655}ل\u{651}\u{670}\u{6dc}"),
        ("arabic-joiners", "", "ب\u{200d}ل\u{200c}ب\u{200d}"),
        ("arabic-plain", ";features=init 0,medi 0,kern 0,liga 0", "السلام"),
        ("arabic-signs", "", "\u{600}١٢ \u{6dd}٣"),
    ] {
        add(name, "resvg/Amiri-Regular.ttf", "Arab rtl", more, t);
    }
    add("arabic-numbers", "resvg/Amiri-Regular.ttf", "Arab ltr", "", "١٢٣");
    let hebrew = "ש\u{5b0}\u{5c1}אב (ל1) א\u{5b7}ל\u{5bc}\u{5c1}";
    add("hebrew", "made/SumieTestHebrew-Regular.ttf", "Hebr rtl", "", hebrew);
    add("hebrew-unplaced", "made/SumieTestHebrew-Regular.ttf", "Hebr rtl", ";features=mark 0", hebrew);
    add("hebrew-bare", "made/SumieTestHebrewBare-Regular.ttf", "Hebr rtl", "", hebrew);
    let joined = "made/SumieTestJoined-Regular.ttf";
    add("syriac", joined, "Syrc rtl", "", "ܒܐܒ ܒܐ ܘܐ\u{730} ܕܐ ܒ\u{730}ܒܒ");
    add("nko", joined, "Nkoo rtl", "", "\u{7ca}\u{7eb}\u{7cb}\u{7ca} \u{7cb}");
    add("mongolian", joined, "Mong ltr", "", "\u{1820}\u{1828}\u{180b}\u{1820} \u{1828}");
}

/// 例を足す口：名前・書体のファイル・代わりの並び・値の組と文。
type Add<'a> = &'a mut dyn FnMut(&str, &[&'static str], &'static str, &[(&str, &str)]);

/// 合成を止める値と、位置の付いた字・倍率の付いた頭の字の手前で切る組み。
fn cases_of_borders(add: Add<'_>) {
    // カーニング・合字・約物の詰め
    for (name, v) in [
        ("no-bold", "weight=700;italic=1;no-synthesis=0"),
        ("no-slant", "weight=700;italic=1;no-synthesis=1"),
        ("no-small-caps", "caps=1;no-synthesis=2"),
        ("placed", "placed=1 9"),
        ("apart", "apart=1 9"),
    ] {
        let v = format!("font=Noto Sans;{v}");
        add(&format!("noto-sans/{name}"), &[SANS], "", &[(&v, "AVA offices")]);
    }
    for (name, v) in [("placed", "placed=1"), ("apart", "apart=1"), ("proportional", "proportional=1")] {
        let v = format!("font=Sumie Test Halt;lang=ja;{v}");
        add(&format!("halt/{name}"), &["made/SumieTestHalt-Regular.ttf"], "", &[(&v, "」「漢）（字」。「")]);
    }
}

fn cases_of_japanese(add: Add<'_>) {
    // 約物の詰め（1 つ目の書体は詰める幅を持たないので、どの値でも同じ）
    for trim in 0..3 {
        let v = format!("font=Mplus 1p;lang=ja;trim={trim}");
        add(&format!("mplus/trim-{trim}"), &[JAPANESE], "", &[(&v, "「漢字」（かな）。、「重ね『二重』」・：；「")]);
    }
    for (short, file, family) in [
        ("halt", "made/SumieTestHalt-Regular.ttf", "Sumie Test Halt"),
        ("chws", "made/SumieTestChws-Regular.ttf", "Sumie Test Chws"),
    ] {
        for (name, v) in [
            ("trim-0", "trim=0"),
            ("trim-1", "trim=1"),
            ("trim-2", "trim=2"),
            ("synthetic", "weight=700;italic=1"),
            ("off", "features=halt 0,chws 0"),
            ("on", "trim=1;features=halt 1"),
        ] {
            let v = format!("font={family};lang=ja;{v}");
            add(&format!("{short}/{name}"), &[file], "", &[(&v, "「漢」（漢）。、「漢」・）「（漢」")]);
        }
    }
    add("mplus/voiced", &[JAPANESE], "", &[("font=Mplus 1p;lang=ja", "か\u{3099}が は\u{309a}ぱ ゝ\u{3099} ｶﾞ")]);
    add("mplus/chinese", &[JAPANESE], "", &[("font=Mplus 1p;lang=zh-Hant", "「漢」、。")]);
}

fn cases_of_many_fonts(add: Add<'_>) {
    // 書体の替わる文
    let both = &[SANS, JAPANESE];
    add("mixed/fallback", both, "Mplus 1p", &[("font=Noto Sans", "abc漢字 deか\u{3099}f\u{3000}g「x」")]);
    add("mixed/families", both, "", &[("font=Mplus 1p,Noto Sans", "abc漢字 Ελλ ệ")]);
    add("mixed/no-font", both, "", &[("font=Noto Sans", "a\u{e000}b\u{1f600}\u{1f1ef}\u{1f1f5}")]);
    let weights = &[SANS, BOLD, ITALIC];
    let parts = [("font=Noto Sans", "AV"), ("font=Noto Sans;weight=700", "AV"), ("font=Noto Sans;italic=1", "AV")];
    add("mixed/weights", weights, "", &parts);
    let same = [("font=Noto Sans", "A"), ("font=Noto Sans;size=16", "V e"), ("font=Noto Sans", "\u{301}")];
    add("mixed/same-values", weights, "", &same);
    add("mixed/synthetic", &[SANS], "", &[("font=Noto Sans;weight=700;italic=1", "Bold")]);
    // 書体の境をまたぐ合字と、境が動いて続いた区切り（1 つ目の書体は U+0331・U+0323 を持たない）
    let across = &["aat/SumieTestAAT-Regular.ttf", SANS];
    for (name, t) in
        [("one", "affi\u{323}n"), ("touching", "f\u{331}fi\u{331} T\u{331}o"), ("apart", "f\u{331}afi\u{331}")]
    {
        add(&format!("border/{name}"), across, "", &[("font=Sumie Test AAT,Noto Sans", t)]);
    }
    add(
        "mixed/languages",
        &[SANS],
        "",
        &[("font=Noto Sans;lang=tr", "fi iI"), ("font=Noto Sans;lang=ro", "ş fi"), ("font=Noto Sans", "ş fi")],
    );
    // 絵の書体は 1 字ずつ・M6 で描くもの・並べ替えの要る文字
    let sbix = &["resvg/CFF-and-SBIX.otf", SANS];
    add("sbix/letters", sbix, "", &[("font=CFF Outlines and SBIX,Noto Sans", "ABAB fi")]);
    // 右から左の区切り・逆の向き・`unicode-bidi` の付いた要素の境
    add(
        "bidi/arabic",
        &["resvg/Amiri-Regular.ttf"],
        "",
        &[("font=Amiri;turned=4 8", "abc \u{633}\u{644}\u{627}\u{645} x")],
    );
    add("bidi/hebrew", &[SANS], "", &[("font=Noto Sans;turned=2 4", "a \u{5e9}\u{5dc} b")]);
    add(
        "bidi/numbers",
        &["resvg/Amiri-Regular.ttf"],
        "",
        &[("font=Amiri;turned=0 4 7", "\u{633}\u{639}\u{631} 125 \u{631}\u{64a}\u{627}\u{644}")],
    );
    add(
        "bidi/brackets",
        &["resvg/Amiri-Regular.ttf"],
        "",
        &[("font=Amiri;turned=0", "(\u{633}\u{644}\u{627}\u{645}) \u{ab}\u{644}\u{627}\u{bb} [\u{628}]")],
    );
    add(
        "bidi/marks",
        &["resvg/Amiri-Regular.ttf"],
        "",
        &[(
            "font=Amiri;turned=0",
            "\u{628}\u{650}\u{633}\u{652}\u{645}\u{650} \u{671}\u{644}\u{644}\u{64e}\u{651}\u{647}\u{650} \u{644}\u{64e}\u{627}",
        )],
    );
    add(
        "bidi/spaced",
        &["resvg/Amiri-Regular.ttf"],
        "",
        &[("font=Amiri;turned=0;letter-spacing=3", "\u{633}\u{644}\u{627}\u{645} \u{644}\u{627}")],
    );
    add("bidi/against-latin", &[SANS], "", &[("font=Noto Sans;turned=0;seams=0", "AV (fi) \u{e9} 1\u{2044}2")]);
    add(
        "bidi/against-arabic",
        &["resvg/Amiri-Regular.ttf"],
        "",
        &[("font=Amiri;seams=0", "\u{633}\u{644}\u{627}\u{645} \u{644}\u{627} \u{661}\u{662}")],
    );
    add(
        "bidi/against-aat",
        &["aat/SumieTestAATLater-Regular.ttf"],
        "",
        &[("font=Sumie Test AAT Later;turned=0;seams=0", "AVo office kiki")],
    );
    add("bidi/against-caps", &[SANS], "", &[("font=Noto Sans;caps=1;turned=0;seams=0", "Abc dE")]);
    add("bidi/seams", &[SANS], "", &[("font=Noto Sans;seams=1 4x", "AVAV fi AV")]);
    add(
        "bidi/seams-joining",
        &["resvg/Amiri-Regular.ttf"],
        "",
        &[("font=Amiri;turned=0;seams=2 7x", "\u{633}\u{644}\u{627}\u{645} \u{633}\u{644}\u{627}\u{645}")],
    );
    add("bidi/directed-digits", &[SANS], "", &[("font=Noto Sans;seams=2", "1234")]);
    let complex = "resvg/NotoSansDevanagari-Regular.ttf";
    add("complex/devanagari", &[complex], "", &[("font=Noto Sans Devanagari", "क\u{94d}ष\u{93f} न\u{947}")]);
    let complex = "resvg/NotoSansMalayalam-Regular.ttf";
    add("complex/malayalam", &[complex], "", &[("font=Noto Sans Malayalam", "മ\u{d32}യ\u{d3e}ളം")]);
}
