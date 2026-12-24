//! 右から左とつながる文字の組版（M6 の単位 J）を、組み立てた書体で固定する。期待値は `hb-shape` 15.2.0 の出力（書き方も同じ：
//! `[字形=もとの字@ずれ+送り|…]`）で、手で回す `write_answers_of_harfbuzz` が書く。
//!
//! 手元の書体では見えない所を通す：使う書体の少ない文字の種類・feature の段の順・ヘブライ文字の合成済みの字・前後の区切り・鏡の字・長い鎖など。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use sumie::fuzzing::{ShapeInput, ShapeMethod, shape_run};
use sumie::{Error, Feature, FontKey, FontLimits, FontSet, FontSource, Later, Never, Unsupported};
use sumie_testkit::font_gen::aat::{self, Chain, Machine, Track};
use sumie_testkit::font_gen::glyph::simple;
use sumie_testkit::font_gen::item::char_font;
use sumie_testkit::font_gen::ot::{
    Anchor, Classes, Cover, GdefSpec, KernPairs, LangSys, LayoutSpec, Lookup, Rule, Script, Spec, Sub, Value,
};
use sumie_testkit::font_gen::{Be, FontBuilder, stat};

/// 組む例 1 つ。
struct Case {
    name: String,
    file: Vec<u8>,
    parts: [String; 3],
    script: [u8; 4],
    rtl: bool,
    features: Vec<([u8; 4], u32)>,
    lang: &'static str,
    /// 文字の大きさ（`trak` だけが見る）
    size: Option<u16>,
}

impl Case {
    fn new(name: &str, font: &FontBuilder, script: &[u8; 4], rtl: bool, text: &str) -> Case {
        Case {
            name: name.into(),
            file: font.build(),
            parts: ["".into(), text.into(), "".into()],
            script: *script,
            rtl,
            features: vec![],
            lang: "",
            size: None,
        }
    }

    fn around(mut self, before: &str, after: &str) -> Case {
        self.parts[0] = before.into();
        self.parts[2] = after.into();
        self
    }

    fn asks(mut self, features: &[([u8; 4], u32)]) -> Case {
        self.features = features.to_vec();
        self
    }

    fn speaks(mut self, lang: &'static str) -> Case {
        self.lang = lang;
        self
    }

    fn sized(mut self, size: u16) -> Case {
        self.size = Some(size);
        self
    }

    fn input(&self) -> ShapeInput<'_> {
        ShapeInput {
            text: &self.parts[1],
            lang: self.lang,
            features: &self.features,
            variations: &[],
            point_size: self.size.map(f32::from),
            method: ShapeMethod::Auto,
            rtl: Some(self.rtl),
            script: Some(self.script),
            before: &self.parts[0],
            after: &self.parts[2],
        }
    }

    /// 組んで、`hb-shape` と同じ書き方にする。断ったら `None`。
    fn shape(&self) -> Option<String> {
        let sources = [FontSource { key: FontKey([1; 32]), data: Arc::new(self.file.clone()) }];
        let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
        let mut out: Vec<String> = Vec::new();
        let done = shape_run(&set, 0, &self.input(), &mut |g| {
            assert_eq!(g.advance[1], 0);
            let shift = match g.offset {
                [0, 0] => String::new(),
                [x, y] => format!("@{x},{y}"),
            };
            out.push(format!("{}={}{shift}+{}", g.glyph, g.cluster, g.advance[0]));
        });
        match done {
            Ok(done) => {
                assert!(done, "{}：組めない", self.name);
                Some(format!("[{}]", out.join("|")))
            }
            Err(Error::Unsupported(Unsupported { feature: Feature::NotYet(Later::Direction), .. })) => None,
            Err(e) => panic!("{}：{e:?}", self.name),
        }
    }
}

/// GSUB か GPOS の feature（名前と lookup の番号の並び）と lookup。どの文字の種類の名前にも、同じ組を持つ。
fn layout(tags: &[&[u8; 4]], features: &[(&[u8; 4], &[u16])], lookups: Vec<Lookup>) -> LayoutSpec {
    let mut features: Vec<_> = features.iter().map(|f| (*f.0, f.1.to_vec())).collect();
    features.sort();
    let mut spec = LayoutSpec::simple(&features, lookups);
    let default = spec.scripts[0].default.clone();
    spec.scripts = tags.iter().map(|&&tag| Script { tag, default: default.clone(), langs: vec![] }).collect();
    spec
}

fn singles(map: &[(u16, u16)]) -> Lookup {
    Lookup::new(1, vec![Sub::Single(map.to_vec())])
}

fn pairs(list: &[(u16, u16, i16)]) -> Lookup {
    let one = |&(a, b, v): &(u16, u16, i16)| (a, vec![(b, Value::advance(v), Value::default())]);
    Lookup::new(2, vec![Sub::Pairs([4, 0], list.iter().map(one).collect())])
}

fn ligature(parts: &[u16], to: u16) -> Lookup {
    Lookup::new(4, vec![Sub::Ligatures(vec![(parts[0], vec![(to, parts[1..].to_vec())])])])
}

fn classes(list: &[(u16, u16)]) -> Option<GdefSpec> {
    Some(GdefSpec { classes: Some(Classes::of(list)), ..GdefSpec::default() })
}

/// 四角の字形（左・下・右・上）。
fn boxed([l, b, r, t]: [i16; 4]) -> Vec<u8> {
    let corner = |x, y| (x, y, true);
    simple(&[&[corner(l, b), corner(l, t), corner(r, t), corner(r, b)]])
}

/// 字 `chars`（字形 1 から）と余りの字形 `more` 個・空白の書体。字形 `g` の送りは 300 ＋ 7 × g、箱は `boxes` の順（足りなければ決まった四角）。
fn drawn(chars: &str, more: u32, boxes: &[[i16; 4]]) -> FontBuilder {
    let extra = (0..more).map(|k| char::from_u32(0xf0000 + k).unwrap());
    let space = (!chars.contains(' ')).then_some(' ');
    let all: String = chars.chars().chain(extra).chain(space).collect();
    let n = all.chars().count();
    let shape = |g: usize| boxes.get(g - 1).copied().unwrap_or([20, 0, 200, 400]);
    let empty = |g: usize| g == 0 || g > n || all.chars().nth(g - 1) == Some(' ');
    let glyphs: Vec<Vec<u8>> = (0..n + 4).map(|g| if empty(g) { vec![] } else { boxed(shape(g)) }).collect();
    let left = |g: usize| if empty(g) { 0 } else { shape(g)[0] };
    let hmtx = (0..n + 4).fold(Be::new(), |b, g| b.u16(300 + 7 * g as u16).i16(left(g)));
    char_font("Joined", "Regular", 400, &all).with_glyf(&glyphs, false).table(b"hmtx", hmtx.0)
}

fn letters(chars: &str, more: u32) -> FontBuilder {
    drawn(chars, more, &[])
}

/// 右から左が本来の向きか（この試験で使う文字の種類の分）。
fn natural(script: &[u8; 4]) -> bool {
    !matches!(script, b"Mong" | b"Phag" | b"Latn" | b"Zyyy")
}

/// つなぎの feature の名前と、当てる形の番号。
const FORMS: [&[u8; 4]; 7] = [b"isol", b"init", b"medi", b"fina", b"fin2", b"fin3", b"med2"];

/// 形ごとに別の字形を持つ書体：字 `n` 個（字形 1 から）の、形 `k` の字形は `10 (k + 1) + 字の番号`。
fn formed(chars: &str, tags: &[&[u8; 4]]) -> FontBuilder {
    let n = u16::try_from(chars.chars().count()).unwrap();
    assert!(n < 10);
    let lookups = (0..7).map(|k| singles(&(1..=n).map(|g| (g, 10 * (k + 1) + g)).collect::<Vec<_>>())).collect();
    let features: Vec<(&[u8; 4], &[u16])> =
        FORMS.iter().zip([&[0], &[1], &[2], &[3], &[4], &[5], &[6]]).map(|(t, k)| (*t, &k[..])).collect();
    let gsub = Some(layout(tags, &features, lookups));
    Spec { gsub, ..Spec::default() }.tables(letters(chars, 80))
}

/// つながる文字の種類の全部：文字の種類・書体での名前・後ろにも前にもつながる字 2 つ。
const JOINED: [(&[u8; 4], &[u8; 4], &str); 13] = [
    (b"Arab", b"arab", "بل"),
    (b"Syrc", b"syrc", "ܒܠ"),
    (b"Adlm", b"adlm", "\u{1e922}\u{1e923}"),
    (b"Chrs", b"chrs", "\u{10fb0}\u{10fb2}"),
    (b"Mand", b"mand", "\u{841}\u{842}"),
    (b"Mani", b"mani", "\u{10ac0}\u{10ac1}"),
    (b"Mong", b"mong", "\u{1820}\u{1821}"),
    (b"Nkoo", b"nko ", "\u{7ca}\u{7cb}"),
    (b"Ougr", b"ougr", "\u{10f70}\u{10f71}"),
    (b"Phag", b"phag", "\u{a840}\u{a841}"),
    (b"Phlp", b"phlp", "\u{10b80}\u{10b82}"),
    (b"Rohg", b"rohg", "\u{10d01}\u{10d02}"),
    (b"Sogd", b"sogd", "\u{10f30}\u{10f31}"),
];

fn cases() -> Vec<Case> {
    let mut out = vec![];
    joins(&mut out);
    syllables(&mut out);
    stages(&mut out);
    directions(&mut out);
    marks(&mut out);
    bare_marks(&mut out);
    boxed_marks(&mut out);
    lines(&mut out);
    tracks(&mut out);
    deletions(&mut out);
    asked(&mut out);
    languages(&mut out);
    contexts(&mut out);
    out
}

/// つなぎの形：どの文字の種類でも・書体での名前・前後の区切り・アラフ・異体字セレクタ。
fn joins(out: &mut Vec<Case>) {
    for (script, tag, pair) in JOINED {
        let name = str::from_utf8(script).unwrap();
        let [a, b] = [0, 1].map(|k| pair.chars().nth(k).unwrap());
        let font = formed(&format!("{pair} "), &[tag]);
        let text = format!("{a}{b}{a} {b}");
        out.push(Case::new(&format!("{name} の 3 字と 1 字"), &font, script, natural(script), &text));
        // 前後の区切りの字とつながる
        out.push(Case::new(&format!("{name} の途中"), &font, script, natural(script), &text).around(&text, &text));
        // `DFLT` だけの書体
        let font = formed(&format!("{pair} "), &[b"DFLT"]);
        out.push(Case::new(&format!("{name} を DFLT で"), &font, script, natural(script), &text));
    }
    let arab = formed("بل\u{64b}\u{640}ا\u{200d}\u{200c}", &[b"arab"]);
    for (name, text, before, after) in [
        ("記号を飛ばしてつながる", "ب\u{64b}ل\u{64b}", "", ""),
        ("ZWJ・ZWNJ", "ب\u{200d}ل\u{200c}ب\u{200d}", "", ""),
        ("記号 5 字の外の字", "ب", "ل\u{64b}\u{64b}\u{64b}\u{64b}", "\u{64b}\u{64b}\u{64b}\u{64b}ل"),
        ("記号 6 字の外の字", "ب", "ل\u{64b}\u{64b}\u{64b}\u{64b}\u{64b}", "\u{64b}\u{64b}\u{64b}\u{64b}\u{64b}ل"),
        ("前へだけつながる字", "باب", "", ""),
        ("伸ばす線", "\u{640}ب\u{640}", "", ""),
    ] {
        out.push(Case::new(name, &arab, b"Arab", true, text).around(before, after));
    }
    let syriac = formed("ܒܐܕܘ ", &[b"syrc"]);
    for text in ["ܒܐ", "ܒܐܒ", "ܐܐ", "ܘܐ", "ܕܐ", "ܐ", "ܐܒ", "ܘܐܒ ܕܐ"] {
        out.push(Case::new(&format!("アラフ {text}"), &syriac, b"Syrc", true, text));
    }
    // アラフの形は、アラビア文字とシリア文字のほかでは、求めれば区切りの全体に当てるふつうの feature
    let nko = formed("\u{7ca}\u{7cb}\u{7de} ", &[b"nko "]);
    for tag in [b"fin2", b"fin3", b"med2", b"fina"] {
        for value in [0, 1] {
            let name = format!("アラフの形 {} = {value}", str::from_utf8(tag).unwrap());
            let text = "\u{7ca}\u{7cb}\u{7de} \u{7cb}";
            out.push(Case::new(&name, &nko, b"Nkoo", true, text).asks(&[(*tag, value)]));
        }
    }
    // つなぎの形より先の番号の lookup でも、つなぎの形のあとに当てる。選び替えの番号は、書いた値のまま
    let list =
        vec![Lookup::new(3, vec![Sub::Lists(vec![(1, vec![11, 12, 13]), (4, vec![14, 15, 16])])]), singles(&[(1, 5)])];
    let features: [(&[u8; 4], &[u16]); 4] = [(b"fin2", &[0]), (b"fin3", &[0]), (b"med2", &[0]), (b"init", &[1])];
    let nko = Spec { gsub: Some(layout(&[b"nko "], &features, list)), ..Spec::default() }
        .tables(letters("\u{7ca}\u{7cb}\u{7de} ", 20));
    for tag in [b"fin2", b"fin3", b"med2"] {
        for value in [1, 2, 3] {
            let name = format!("アラフの形の段 {} = {value}", str::from_utf8(tag).unwrap());
            out.push(Case::new(&name, &nko, b"Nkoo", true, "\u{7ca}\u{7cb}\u{7ca} ").asks(&[(*tag, value)]));
        }
    }
    let mongolian = formed("\u{1820}\u{1828}\u{180b}\u{180e}", &[b"mong"]);
    for text in ["\u{1820}\u{180b}\u{1828}\u{180b}", "\u{1820}\u{1828}\u{180e}\u{1820}", "\u{180b}\u{1820}"] {
        out.push(Case::new("モンゴル文字の異体字セレクタ", &mongolian, b"Mong", false, text));
    }
}

/// 音節の feature（ンコ文字など）：段の順・まとまりの中だけ・ZWJ。
fn syllables(out: &mut Vec<Case>) {
    // ンコ文字などの、音節の feature の段（同じ作り）
    for (script, tag, letter) in [(b"Nkoo", b"nko ", '\u{7ca}'), (b"Adlm", b"adlm", '\u{1e922}')] {
        let order: [&[u8; 4]; 7] = [b"rtla", b"ccmp", b"rphf", b"pref", b"half", b"isol", b"calt"];
        let lookups = (0..7u16).rev().map(|g| singles(&[(g + 1, g + 2)])).collect();
        let numbers: Vec<[u16; 1]> = (0..7).rev().map(|k| [k]).collect();
        let features: Vec<(&[u8; 4], &[u16])> = order.iter().zip(&numbers).map(|(t, n)| (*t, &n[..])).collect();
        let gsub = Some(layout(&[tag], &features, lookups));
        let font = Spec { gsub, ..Spec::default() }.tables(letters(&letter.to_string(), 12));
        let name = format!("音節の段の順 {}", str::from_utf8(script).unwrap());
        out.push(Case::new(&name, &font, script, true, &letter.to_string()));
    }
    // 音節の中だけの feature：字と次の字の合字は当たらず、字と記号の合字は当たる
    for tag in [b"ccmp", b"nukt", b"abvf", b"abvs", b"rlig"] {
        for (script, own, [a, b, m]) in [
            (b"Nkoo", b"nko ", ['\u{7ca}', '\u{7cb}', '\u{7eb}']),
            (b"Mong", b"mong", ['\u{1820}', '\u{1821}', '\u{18a9}']),
        ] {
            let list = vec![ligature(&[1, 2], 5), ligature(&[1, 3], 6)];
            let gsub = Some(layout(&[own], &[(tag, &[0, 1])], list));
            let spec = Spec { gdef: classes(&[(1, 1), (2, 1), (3, 3)]), gsub, ..Spec::default() };
            let font = spec.tables(letters(&format!("{a}{b}{m}\u{200d}"), 4));
            let name = format!("まとまりの中だけ {} {}", str::from_utf8(script).unwrap(), str::from_utf8(tag).unwrap());
            out.push(Case::new(&name, &font, script, natural(script), &format!("{a}{b}{a}{m}{a}\u{200d}{b}")));
        }
    }
    // 音節の feature の合字の並びの中の ZWJ（字と記号の間）
    for tag in [b"nukt", b"rkrf", b"half", b"cjct", b"ccmp", b"locl", b"abvs", b"calt"] {
        let gsub = Some(layout(&[b"nko "], &[(tag, &[0])], vec![ligature(&[1, 2], 5)]));
        let spec = Spec { gdef: classes(&[(1, 1), (2, 3)]), gsub, ..Spec::default() };
        let font = spec.tables(letters("\u{7ca}\u{7eb}\u{200d}", 4));
        let name = format!("ZWJ を挟む記号の合字 {}", str::from_utf8(tag).unwrap());
        out.push(Case::new(&name, &font, b"Nkoo", true, "\u{7ca}\u{7eb}\u{7ca}\u{200d}\u{7eb}"));
    }
}

/// 段の順の例の名前の頭（どの例でも、1 つ目の feature は当たる。[`every_pair_of_stages_does_something`]）。
const STAGES: &str = "段の順 ";

/// feature を当てる段の順と、当てる範囲・飛ばす印。
fn stages(out: &mut Vec<Case>) {
    // 2 つの feature：後の字形 11 を 12 にする lookup（番号 0）と、字を 11 にする lookup（番号 1）。1 つ目の feature の段が先のときだけ 12 になる
    const USUAL: [&[u8; 4]; 13] = [
        b"rvrn", b"rtla", b"stch", b"ccmp", b"locl", b"isol", b"rlig", b"calt", b"liga", b"clig", b"mset", b"rclt",
        b"rtlm",
    ];
    const OTHERS: [&[u8; 4]; 19] = [
        b"rvrn", b"rtla", b"ccmp", b"locl", b"nukt", b"akhn", b"rphf", b"pref", b"rkrf", b"half", b"cjct", b"isol",
        b"rlig", b"calt", b"liga", b"clig", b"abvs", b"haln", b"rclt",
    ];
    const PLAIN: [&[u8; 4]; 9] = [b"rvrn", b"rtla", b"ccmp", b"locl", b"rlig", b"calt", b"liga", b"clig", b"rclt"];
    // `calt` と残りを分けるかは、`GSUB` か `GPOS` の `rclt` で決まる
    const LATE: [&[u8; 4]; 5] = [b"rlig", b"calt", b"liga", b"clig", b"mset"];
    for (script, tag, letter, list, with_rclt) in [
        (b"Arab", b"arab", 'ب', &USUAL[..], None),
        (b"Syrc", b"syrc", 'ܒ', &USUAL, None),
        (b"Nkoo", b"nko ", '\u{7ca}', &OTHERS, None),
        (b"Hebr", b"hebr", 'א', &PLAIN, None),
        (b"Arab", b"arab", 'ب', &LATE, Some("GSUB")),
        (b"Syrc", b"syrc", 'ܒ', &LATE, Some("GSUB")),
        (b"Arab", b"arab", 'ب', &LATE, Some("GPOS")),
        (b"Syrc", b"syrc", 'ܒ', &LATE, Some("GPOS")),
    ] {
        let text = letter.to_string();
        for first in list {
            for second in list.iter().filter(|t| *t != first) {
                let mut features: Vec<(&[u8; 4], &[u16])> = vec![(first, &[1]), (second, &[0])];
                // `rclt` が指す lookup は、どの字形にも当たらない
                if with_rclt == Some("GSUB") {
                    features.push((b"rclt", &[2]));
                }
                let list = vec![singles(&[(11, 12)]), singles(&[(1, 11)]), singles(&[(9, 8)])];
                let gsub = Some(layout(&[tag], &features, list));
                let rclt = || layout(&[tag], &[(b"rclt", &[0])], vec![pairs(&[(9, 9, 1)])]);
                let gpos = (with_rclt == Some("GPOS")).then(rclt);
                let font = Spec { gsub, gpos, ..Spec::default() }.tables(letters(&text, 12));
                let [script_name, first, second] = [script, *first, *second].map(|t| str::from_utf8(t).unwrap());
                let name = format!("{STAGES}{script_name} {first} {second} {}", with_rclt.unwrap_or(""));
                out.push(Case::new(&name, &font, script, true, &text));
            }
        }
    }
    // 形どうしの段の順：前か後ろの字がもう形の字形なら、当てる字形が変わる（前 ＋ 10・後ろ ＋ 20・どちらでもない ＋ 30）
    let formed: Vec<u16> = (11..40).collect();
    let chars = "ܒܐܕܘ ";
    let own = Cover::of(&[1, 2, 3, 4]);
    let shifted = |by: u16| singles(&(1..=4).map(|g| (g, g + by)).collect::<Vec<_>>());
    let mut lookups: Vec<Lookup> = vec![shifted(10), shifted(20), shifted(30)];
    for _ in FORMS {
        let near = Cover::of(&formed);
        let seen =
            |back: Vec<Cover>, ahead: Vec<Cover>, to| Sub::Covers([back, vec![own.clone()], ahead], vec![(0, to)]);
        let subs = vec![seen(vec![near.clone()], vec![], 0), seen(vec![], vec![near], 1), seen(vec![], vec![], 2)];
        lookups.push(Lookup::new(6, subs));
    }
    // 名前の順とも、段の順とも違う番号
    let numbers: Vec<[u16; 1]> = [9, 3, 6, 5, 8, 4, 7].map(|k| [k]).to_vec();
    let features: Vec<(&[u8; 4], &[u16])> = FORMS.iter().zip(&numbers).map(|(t, n)| (*t, &n[..])).collect();
    let font =
        Spec { gsub: Some(layout(&[b"syrc"], &features, lookups)), ..Spec::default() }.tables(letters(chars, 40));
    for text in ["ܒܒ", "ܒܒܒ", "ܒܐ", "ܒܐܒ", "ܐܐ", "ܐܒ", "ܕܐ", "ܘܐܒ", "ܒܕܐ", "ܒܘܐ", "ܕܕ", "ܐܐܐ", "ܒܒܐܒ ܐܕܐ"]
    {
        out.push(Case::new(&format!("形の段の順 {text}"), &font, b"Syrc", true, text));
    }
    // 合字の並びの中の ZWJ
    for tag in [b"ccmp", b"rlig", b"calt", b"liga", b"clig", b"dlig", b"mset"] {
        let gsub = Some(layout(&[b"arab"], &[(tag, &[0])], vec![ligature(&[1, 2], 5)]));
        let font = Spec { gsub, ..Spec::default() }.tables(letters("بل\u{200d}\u{200c}", 4));
        let name = format!("ZWJ を挟む合字 {}", str::from_utf8(tag).unwrap());
        let case = Case::new(&name, &font, b"Arab", true, "بلب\u{200d}لب\u{200c}ل");
        out.push(case.asks(&[(*b"dlig", 1)]));
    }
}

/// 向きの feature・鏡の字・分数・裏返さない区切り・ふつうの詰めの対の順。
fn directions(out: &mut Vec<Case>) {
    let turned = [(b"ltra", [0u16]), (b"ltrm", [1]), (b"rtla", [2]), (b"rtlm", [3])];
    let lookups = || (0..4u16).map(|k| singles(&(1..=8).map(|g| (g, 10 + 10 * k + g)).collect::<Vec<_>>())).collect();
    for (tag, number) in &turned {
        let features: Vec<(&[u8; 4], &[u16])> = vec![(tag, number)];
        for (script, own, chars) in
            [(b"Hebr", b"hebr", "א(1<+≤)"), (b"Latn", b"latn", "a(1<+≤)"), (b"Arab", b"arab", "ب(1<+≤)")]
        {
            // 閉じ括弧のある書体と、ない書体（≤ の相手の ≥ は、どちらにもない）
            for held in [chars.to_owned(), chars.replace(')', "")] {
                let font = Spec { gsub: Some(layout(&[own], &features, lookups())), ..Spec::default() };
                let font = font.tables(letters(&held, 50));
                let name = format!("{} だけ {held}", str::from_utf8(*tag).unwrap());
                out.push(Case::new(&name, &font, script, natural(script), &format!("{held}⁄")));
            }
        }
    }
    let (numr, dnom, frac) = (singles(&[(1, 11), (2, 12)]), singles(&[(1, 21), (2, 22)]), singles(&[(3, 13)]));
    let gsub =
        layout(&[b"hebr", b"latn"], &[(b"numr", &[0]), (b"dnom", &[1]), (b"frac", &[2])], vec![numr, dnom, frac]);
    let font = Spec { gsub: Some(gsub), ..Spec::default() }.tables(letters("12⁄אa", 30));
    out.push(Case::new("右から左の分数", &font, b"Hebr", true, "א12⁄21א"));
    out.push(Case::new("左から右の分数", &font, b"Latn", false, "a12⁄21a"));
    // 裏返さない区切り：数字か国旗だけで、字のないもの
    let gpos = Some(layout(&[b"hebr"], &[(b"kern", &[0])], vec![pairs(&[(1, 2, -50), (2, 1, 30), (4, 5, -70)])]));
    let font = Spec { gpos, ..Spec::default() }.tables(letters("12 \u{1f1ee}\u{1f1f1}א", 0));
    for (name, text) in [("数字", "12 1"), ("国旗", "\u{1f1ee}\u{1f1f1}")] {
        out.push(Case::new(&format!("裏返さない{name}"), &font, b"Hebr", false, text));
        out.push(Case::new(&format!("右から左の{name}"), &font, b"Hebr", true, text));
    }
    for script in [b"Tfng", b"Ital", b"Hung", b"Runr"] {
        let text = match script {
            b"Tfng" => "ⴰⴱ",
            b"Ital" => "\u{10300}\u{10301}",
            b"Hung" => "\u{10c80}\u{10c81}",
            _ => "ᚠᚢ",
        };
        for rtl in [false, true] {
            let tag = script.map(|b| b.to_ascii_lowercase());
            let gpos = Some(layout(&[&tag], &[(b"kern", &[0])], vec![pairs(&[(1, 2, -50)])]));
            let font = Spec { gpos, ..Spec::default() }.tables(letters(text, 0));
            out.push(Case::new("どちらの向きでも", &font, script, rtl, text));
        }
    }
    // `GPOS` はもとの字の順の対、`kern` の表は見た目の順の対
    let list = [(1, 2, -50), (2, 1, 30)];
    let gpos = Some(layout(&[b"arab"], &[(b"kern", &[0])], vec![pairs(&list)]));
    let placed = Spec { gpos, ..Spec::default() }.tables(letters("بل", 0));
    out.push(Case::new("GPOS の詰め", &placed, b"Arab", true, "بلب"));
    let table = Spec { kern: vec![(1, KernPairs::Sorted(list.to_vec()))], ..Spec::default() }.tables(letters("بل", 0));
    out.push(Case::new("kern の表の詰め", &table, b"Arab", true, "بلب"));
}

fn at(x: i16, y: i16) -> Option<Anchor> {
    Some(Anchor::new(x, y))
}

/// 記号：送り・置き場・合字の部分・続け書き。
fn marks(out: &mut Vec<Case>) {
    let gdef = || classes(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 2)]);
    let on = |x, y| vec![at(x, y)];
    let stuck = |list: &[u16]| list.iter().map(|&g| (g, 0, Anchor::new(10, 20))).collect::<Vec<_>>();
    let placing = |tag: &'static [u8; 4]| {
        layout(
            &[tag],
            &[(b"mark", &[0, 1]), (b"mkmk", &[2]), (b"curs", &[3]), (b"kern", &[4])],
            vec![
                Lookup::new(4, vec![Sub::Marks(1, stuck(&[3, 4]), vec![(1, on(150, 500)), (2, on(170, 600))])]),
                Lookup::new(5, vec![Sub::MarkLigatures(1, stuck(&[3, 4]), vec![(5, vec![on(80, 700), on(260, 750)])])]),
                Lookup::new(6, vec![Sub::Marks(1, stuck(&[4]), vec![(3, on(30, 95))])]),
                Lookup::new(3, vec![Sub::Cursive(vec![(1, at(300, 40), at(12, -30)), (2, at(290, 5), at(20, 60))])]),
                pairs(&[(1, 1, -40), (2, 1, 25), (1, 2, 9)]),
            ],
        )
    };
    let marked = |tag, chars: &str| {
        let gsub = Some(layout(&[tag], &[(b"rlig", &[0])], vec![Lookup { flag: 8, ..ligature(&[1, 1], 5) }]));
        Spec { gdef: gdef(), gsub, gpos: Some(placing(tag)), ..Spec::default() }.tables(letters(chars, 4))
    };
    let (arab, nko) = (marked(b"arab", "بل\u{64b}\u{650}"), marked(b"nko ", "\u{7ca}\u{7cb}\u{7eb}\u{7f2}"));
    for (font, script, [a, b, m, n]) in [
        (&arab, b"Arab", ['ب', 'ل', '\u{64b}', '\u{650}']),
        (&nko, b"Nkoo", ['\u{7ca}', '\u{7cb}', '\u{7eb}', '\u{7f2}']),
    ] {
        for (name, text) in [
            ("基の字に付く記号", format!("{a}{m}{b}{m}{n}{b}")),
            ("続け書き", format!("{b}{a}{b}{b}{a}")),
            ("続け書きと記号", format!("{b}{m}{a}{n}{b}{m}{n}")),
            ("合字の部分に付く記号", format!("{b}{a}{m}{a}{n}{b}")),
            ("頭の記号", format!("{m}{a}{b}")),
        ] {
            let name = format!("{name} {}", str::from_utf8(script).unwrap());
            out.push(Case::new(&name, font, script, true, &text));
        }
    }
    // 右から左の旗のある続け書きと、記号を飛ばす続け書き
    for flag in [0, 1, 8, 9] {
        let list = vec![(1, at(300, 40), at(12, -30)), (2, at(290, 5), at(20, 60))];
        let gpos = Some(layout(
            &[b"arab"],
            &[(b"curs", &[0])],
            vec![Lookup { flag, ..Lookup::new(3, vec![Sub::Cursive(list)]) }],
        ));
        let font = Spec { gdef: gdef(), gpos, ..Spec::default() }.tables(letters("بل\u{64b}", 0));
        out.push(Case::new(&format!("続け書きの旗 {flag}"), &font, b"Arab", true, "بلب\u{64b}ل"));
    }
}

/// 箱から置く記号：置き場の種類・2 字にかかる記号・箱の読めない基。
fn boxed_marks(out: &mut Vec<Case>) {
    let boxes = [[50, 0, 250, 400], [40, -100, 280, 700], [10, 500, 90, 620], [20, -200, 120, -90], [60, 0, 90, 20]];
    for (script, [a, b, m, n, k]) in [
        (b"Arab", ['ب', 'ل', '\u{64b}', '\u{650}', '\u{651}']),
        (b"Hebr", ['\u{5d0}', '\u{5d1}', '\u{5c4}', '\u{5b0}', '\u{5bf}']),
        (b"Syrc", ['ܒ', 'ܠ', '\u{730}', '\u{731}', '\u{732}']),
        (b"Tfng", ['ⴰ', 'ⴱ', '\u{301}', '\u{323}', '\u{302}']),
    ] {
        let font = drawn(&format!("{a}{b}{m}{n}{k}"), 0, &boxes);
        for text in [format!("{a}{m}{b}{n}"), format!("{b}{m}{k}{n}{a}"), format!("{m}{a}")] {
            let name = format!("箱から置く記号 {}", str::from_utf8(script).unwrap());
            out.push(Case::new(&name, &font, script, true, &text));
        }
    }
    // 2 字にかかる記号（置き場のクラス 233・234）
    for (script, a, b) in [(b"Tfng", 'ⴰ', 'ⴱ'), (b"Arab", 'ب', 'ل')] {
        for rtl in [false, true] {
            if !rtl && script == b"Arab" {
                continue;
            }
            let font = drawn(&format!("{a}{b}\u{361}\u{35c}\u{35d}"), 0, &boxes);
            for text in [format!("{a}\u{361}{b}"), format!("{b}\u{35c}{a}\u{35d}")] {
                out.push(Case::new("2 字にかかる記号", &font, script, rtl, &text));
            }
        }
    }
    // 基の字形の箱を読めない（書体にない番号の字形に替わる）。`GDEF` が記号をふつうの字に分けた書体では、記号の送りがここまで残っている
    for (script, tag, [a, b, m]) in
        [(b"Arab", b"arab", ['ب', 'ل', '\u{64b}']), (b"Latn", b"latn", ['a', 'b', '\u{301}'])]
    {
        // 状態機械のある Apple の形の `kern` を持つ書体では、記号の送りがここまで残っている
        for machine in [false, true] {
            let gsub = Some(layout(&[tag], &[(b"ccmp", &[0])], vec![singles(&[(1, 999)])]));
            let font = Spec { gsub, ..Spec::default() }.tables(drawn(&format!("{a}{b}{m}"), 0, &boxes));
            let still = Machine {
                classes: 4,
                glyphs: vec![],
                form: 6,
                states: vec![vec![0; 4]; 2],
                entries: vec![(0, 0, vec![u16::MAX])],
            };
            let table = aat::kern(&[(1, aat::kern1(&still, &[]))]);
            let font = if machine { font.table(b"kern", table) } else { font };
            let name = if machine {
                "箱の読めない基の記号と Apple の kern"
            } else {
                "箱の読めない基の記号"
            };
            out.push(Case::new(name, &font, script, natural(script), &format!("{b}{a}{m}{b}{m}")));
            // 見えない字は、基にならない
            for text in [format!("{a}\u{200d}{m}"), format!("{b}{a}\u{200d}{m}{m}{b}"), format!("\u{200d}{m}{a}{m}")] {
                out.push(Case::new(&format!("{name}・見えない字"), &font, script, natural(script), &text));
            }
        }
    }
}

/// 位置の表のない書体の記号（ヘブライ文字は合成済みの字に合わせ、ほかは箱から置く）と、`morx` で置き換えて `GPOS` で置く書体。
fn bare_marks(out: &mut Vec<Case>) {
    let chars = "\u{5e9}\u{5d0}\u{5b7}\u{5bc}\u{5c1}\u{5c2}\u{fb2a}\u{fb2e}\u{fb30}\u{fb49}\u{fb2c}\u{5b0}";
    let texts = [
        "\u{5e9}\u{5c1}",
        "\u{5d0}\u{5b7}",
        "\u{5d0}\u{5bc}",
        "\u{5e9}\u{5bc}\u{5c1}",
        "\u{5e9}\u{5b0}\u{5c1}",
        "\u{5e9}\u{5c2}\u{5d0}",
    ];
    let mark = classes(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 3), (6, 3), (12, 3)]);
    let empty =
        || vec![Lookup::new(4, vec![Sub::Marks(1, vec![(3, 0, Anchor::new(5, 5))], vec![(2, vec![at(9, 9)])])])];
    let with_mark = Some(layout(&[b"hebr"], &[(b"mark", &[0])], empty()));
    let with_kern = Some(layout(&[b"hebr"], &[(b"kern", &[0])], vec![pairs(&[(1, 2, -5)])]));
    for (name, gpos) in [("ない", None), ("mark の", with_mark), ("kern だけの", with_kern)] {
        let font = Spec { gdef: mark.clone(), gpos, ..Spec::default() }.tables(letters(chars, 0));
        for text in texts {
            out.push(Case::new(&format!("ヘブライ文字の合成（GPOS は{name}）"), &font, b"Hebr", true, text));
        }
    }
    // `GPOS` に `hebr` の組がなければ、`GPOS` を当てない
    for tag in [b"DFLT", b"latn", b"arab", b"hebr"] {
        for feature in [b"mark", b"kern", b"liga"] {
            for table in [vec![], vec![(1, KernPairs::Sorted(vec![(1, 2, -40), (2, 1, 25)]))]] {
                let list = if feature == b"mark" { empty() } else { vec![pairs(&[(1, 2, -5)])] };
                let gpos = Some(layout(&[tag], &[(feature, &[0])], list));
                let name = [tag, feature].map(|t| str::from_utf8(t).unwrap()).join(" ");
                let name = format!("ヘブライ文字の GPOS {name}{}", if table.is_empty() { "" } else { " と kern" });
                let font = Spec { gdef: mark.clone(), gpos, kern: table, ..Spec::default() }.tables(letters(chars, 0));
                for text in ["\u{5e9}\u{5b0}\u{5d0}\u{5b7}", "\u{5d0}\u{5bc}\u{5e9}"] {
                    out.push(Case::new(&name, &font, b"Hebr", true, text));
                }
            }
        }
    }
    // `morx` で置き換え、`GPOS` で置く書体：`hebr` の組がなくても当てる
    for tag in [b"hebr", b"DFLT"] {
        let gone = aat::lookup(6, &[(2, 1)], 2, 6);
        let chain = Chain { default: 1, subtables: vec![(aat::BOTH | 4, 1, gone)], ..Chain::default() };
        let gpos = Some(layout(&[tag], &[(b"kern", &[0])], vec![pairs(&[(1, 1, -33)])]));
        let font = Spec { gpos, ..Spec::default() }.tables(letters("\u{5d0}\u{5d1}", 3));
        let name = format!("GPOS の {}", str::from_utf8(tag).unwrap());
        out.push(Case::new(&name, &font, b"Hebr", true, "\u{5d0}\u{5d0}\u{5d1}\u{5d0}"));
        let font = font.table(b"morx", aat::morx(&[chain]));
        out.push(Case::new(&format!("morx と {name}"), &font, b"Hebr", true, "\u{5d0}\u{5d0}\u{5d1}\u{5d0}"));
    }
}

/// 前置きの字・略の印の線・長い鎖・文脈と合字の前ふるい。
fn lines(out: &mut Vec<Case>) {
    let font = letters("بل\u{600}\u{6dd}١\u{64b}", 0);
    for text in ["ب\u{600}ب", "\u{600}١١", "\u{6dd}\u{64b}١", "ب\u{600}\u{600}\u{64b}ل"] {
        out.push(Case::new("前置きの字の番号", &font, b"Arab", true, text));
    }
    for (script, text) in PREFIXED {
        out.push(Case::new("前置きの字のまとまり（morx）", &prefixed(true), script, false, text));
    }
    // 結びの高さは、鎖の長さだけ積み上がる（切れない）。旗のない書体では、`hb-shape` は 65 字ごとに積み直す（既知の差）
    let gpos = Lookup::new(3, vec![Sub::Cursive(vec![(1, Some(Anchor::new(300, 0)), Some(Anchor::new(20, 10)))])]);
    let gpos = Some(layout(&[b"arab"], &[(b"curs", &[0])], vec![Lookup { flag: 1, ..gpos }]));
    let font = Spec { gpos, ..Spec::default() }.tables(letters("ب", 0));
    out.push(Case::new("200 字の鎖", &font, b"Arab", true, &"ب".repeat(200)));
    // 2 つ目の字形で先にふるう候補：飛ばす記号・見えない字の向こうの 2 つ目
    let many: Vec<(u16, Vec<u16>)> = (2..30).map(|g| (40 + g, vec![g, 3])).collect();
    let set = Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, many)])]) };
    let covers = Sub::Covers([vec![], vec![Cover::of(&[2]), Cover::of(&[3]), Cover::of(&[2])], vec![]], vec![(1, 0)]);
    let context = Lookup { flag: 8, ..Lookup::new(5, vec![covers]) };
    let one = singles(&[(3, 9)]);
    let gsub = Some(layout(&[b"arab"], &[(b"rlig", &[1]), (b"liga", &[2])], vec![one, set, context]));
    let gdef = classes(&[(1, 1), (2, 1), (3, 1), (4, 3)]);
    let font = Spec { gdef, gsub, ..Spec::default() }.tables(letters("بلم\u{64b}\u{34f}\u{200d}", 80));
    for text in ["بلم", "ب\u{64b}ل\u{64b}م", "ب\u{34f}لم", "ب\u{200d}لم", "لملم", "ل\u{64b}م\u{34f}ل", "بل", "ب", "لم"]
    {
        out.push(Case::new("前ふるい", &font, b"Arab", true, text));
    }
    // 1 つ目の字の後ろに、見えない字がいくつも並ぶ（合わなければ飛ばす字の、どれも 2 つ目になりうる）
    let hidden = "\u{200b}\u{200e}\u{200f}\u{2060}\u{ad}";
    let list = vec![(30, vec![2, 3]), (31, vec![4, 2]), (32, vec![8]), (33, vec![6, 7, 2]), (34, vec![2])];
    for flag in [0, 8] {
        let set = Lookup { flag, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, list.clone())])]) };
        let rule = |input: &[u16]| Rule { back: vec![], input: input.to_vec(), ahead: vec![], records: vec![(0, 0)] };
        let rules = [&[9][..], &[5, 2], &[4, 5, 6], &[8, 3], &[2, 2]].map(rule).to_vec();
        let context = Lookup { flag, ..Lookup::new(5, vec![Sub::Glyphs(vec![(1, rules)])]) };
        let gsub = [(b"liga", &[1][..]), (b"calt", &[2])];
        let gsub = Some(layout(&[b"arab"], &gsub, vec![singles(&[(1, 40)]), set, context]));
        let gdef = classes(&[(1, 1), (2, 1), (3, 1), (9, 3)]);
        let font = Spec { gdef, gsub, ..Spec::default() }.tables(letters(&format!("بلم{hidden}\u{64b}"), 40));
        for between in
            ["", "\u{200f}", "\u{200b}", "\u{200e}\u{200f}", "\u{200f}\u{200f}\u{200f}", "\u{ad}\u{2060}", hidden]
        {
            for after in ["ل", "لم", "لل", "م", ""] {
                let text = format!("لب{between}{after}");
                out.push(Case::new(&format!("見えない字の並ぶ前ふるい {flag}"), &font, b"Arab", true, &text));
            }
        }
    }
}

/// `morx` が消した字形のまとまりの番号（位置を決める表ごと）。
fn deletions(out: &mut Vec<Case>) {
    let chars = "\u{5d0}\u{5d1}\u{5d2}\u{5d3}";
    // 5d1 と 5d3 を消す。初めに、5d1 から 5d2 までを入れ替えて 1 つのまとまりにするものも
    let start: &[u16] = &[0, 0, 0, 0, 1, 0];
    let turn = Machine {
        classes: 6,
        glyphs: vec![(2, 4), (3, 5)],
        states: vec![start.to_vec(), start.to_vec(), vec![2, 2, 2, 2, 2, 3]],
        entries: vec![(0, 0, vec![]), (2, 0x8000, vec![]), (2, 0, vec![]), (0, 0x2001, vec![])],
        form: 6,
    };
    let gone = |g: &[u16]| aat::lookup(6, &g.iter().map(|&g| (g, 0xffff)).collect::<Vec<_>>(), 2, 6);
    let chain = |subtables| Chain { default: 1, subtables, ..Chain::default() };
    let kern = || vec![(1, KernPairs::Sorted(vec![(1, 3, -50), (3, 1, 30)]))];
    let kerx = || aat::kerx(2, &[(0, aat::kerx0(&[(1, 3, -40), (3, 1, 20)]))]);
    let gpos = || Some(layout(&[b"hebr"], &[(b"kern", &[0])], vec![pairs(&[(1, 3, -33), (3, 1, 11)])]));
    let shifts = [
        ("消す", vec![(aat::BOTH | 4, 1, gone(&[2, 4]))]),
        (
            "まとめて消す",
            vec![(aat::BOTH | 0x1000_0000, 1, aat::rearrangement(&turn, 6)), (aat::BOTH | 4, 1, gone(&[2, 4]))],
        ),
    ];
    for (shift, subtables) in shifts {
        let morx = aat::morx(&[chain(subtables)]);
        let fonts = [
            ("だけ", Spec::default(), false),
            ("と kerx", Spec::default(), true),
            ("と kern", Spec { kern: kern(), ..Spec::default() }, false),
            ("と GPOS", Spec { gpos: gpos(), ..Spec::default() }, false),
            ("と GPOS と kerx", Spec { gpos: gpos(), ..Spec::default() }, true),
        ];
        for (name, spec, extended) in fonts {
            let font = spec.tables(letters(chars, 1)).table(b"morx", morx.clone());
            let font = if extended { font.table(b"kerx", kerx()) } else { font };
            for text in ["012", "102", "021", "0112", "01312", "1301", "2012130", "00112"] {
                let text: String = text.bytes().map(|k| chars.chars().nth(usize::from(k - b'0')).unwrap()).collect();
                out.push(Case::new(&format!("{shift} morx {name}"), &font, b"Hebr", true, &text));
            }
        }
    }
}

/// `trak` で字の間を足す、右から左の区切り：足さない字形（記号・合字にした字）と、結んだ記号・箱から置く記号・見えない字の位置。
fn tracks(out: &mut Vec<Case>) {
    let track = Track { sizes: vec![12 << 16, 24 << 16], tracks: vec![(0, vec![-30, 80])] };
    let spaced = |font: FontBuilder| font.table(b"trak", aat::trak(Some(&track), None)).table(b"STAT", stat());
    let chars = "بل\u{64b}\u{650}";
    let gdef = || classes(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 2)]);
    let gsub = || Some(layout(&[b"arab"], &[(b"rlig", &[0])], vec![Lookup { flag: 8, ..ligature(&[2, 1], 5) }]));
    let stuck = vec![(3, 0, Anchor::new(10, 20)), (4, 0, Anchor::new(15, 25))];
    let mark = Lookup::new(4, vec![Sub::Marks(1, stuck, vec![(1, vec![at(150, 500)]), (2, vec![at(170, 600)])])]);
    let gpos = Some(layout(&[b"arab"], &[(b"mark", &[0])], vec![mark]));
    let kern = vec![(1, KernPairs::Sorted(vec![(1, 2, -50), (2, 1, 30)]))];
    let fonts = [
        ("GPOS の記号", Spec { gdef: gdef(), gsub: gsub(), gpos, ..Spec::default() }),
        ("箱の記号", Spec { gsub: gsub(), ..Spec::default() }),
        ("箱の記号と分類", Spec { gdef: gdef(), kern, ..Spec::default() }),
    ];
    let apple = aat::kern(&[(0, aat::kern0(&[(1, 2, -50), (2, 1, 30)]))]);
    let apple = Spec { gdef: gdef(), ..Spec::default() }.tables(letters(chars, 4)).table(b"kern", apple);
    let fonts = fonts.into_iter().map(|(name, spec)| (name, spec.tables(letters(chars, 4))));
    for (name, font) in fonts.chain([("Apple の kern", apple)]) {
        let font = spaced(font);
        for text in [
            "بلب",
            "ب\u{64b}بل\u{650}\u{64b}ب",
            "\u{64b}بل\u{200d}ب\u{200c}\u{650}ل",
            "\u{64b}ب",
            "\u{64b}\u{650}ب",
            "\u{64b}",
        ] {
            for size in [12, 24] {
                out.push(Case::new(&format!("字の間 {name} {size}"), &font, b"Arab", true, text).sized(size));
            }
        }
    }
    // 位置を決める前に、記号の送りを 0 にする文字（頭の記号に量が付かないのは、既知の差）
    let [a, b, m, n] = ['\u{7ca}', '\u{7cb}', '\u{7eb}', '\u{7f2}'];
    let font = spaced(Spec { gdef: gdef(), ..Spec::default() }.tables(letters(&format!("{a}{b}{m}{n}"), 4)));
    for text in [format!("{a}{m}{b}{n}{m}{a}"), format!("{a}{n}"), format!("{b}{a}{m}{n}{b}")] {
        for size in [12, 24] {
            out.push(Case::new(&format!("字の間 ンコ {size}"), &font, b"Nkoo", true, &text).sized(size));
        }
    }
}

/// 書いた値。
fn asked(out: &mut Vec<Case>) {
    // 選び替え：つなぎの形と `rtlm` は、書いた値に 1 の桁を足す
    let turns = |g: u16| Lookup::new(3, vec![Sub::Lists(vec![(g, (11..16).collect())])]);
    let features: [(&[u8; 4], &[u16]); 5] =
        [(b"init", &[0]), (b"medi", &[0]), (b"fina", &[0]), (b"isol", &[0]), (b"rtlm", &[1])];
    let gsub = Some(layout(&[b"arab"], &features, vec![turns(1), turns(2)]));
    let font = Spec { gsub, ..Spec::default() }.tables(letters("ب(", 20));
    for tag in [b"init", b"medi", b"fina", b"isol", b"rtlm"] {
        for value in 0..5 {
            let name = format!("書いた値 {} = {value}", str::from_utf8(tag).unwrap());
            out.push(Case::new(&name, &font, b"Arab", true, "ببب(ب").asks(&[(*tag, value)]));
        }
    }
    let both = [(*b"init", 2), (*b"fina", 3)];
    out.push(Case::new("書いた値を 2 つ", &font, b"Arab", true, "ببب(ب").asks(&both));
}

/// 言語の系：feature の組が違う（`rclt` があるかも、`GPOS` を当てるかも、選ばれた系で決まる）。
fn languages(out: &mut Vec<Case>) {
    let speaking = |mut spec: LayoutSpec, usual: &[u16], own: &[u16]| {
        for s in &mut spec.scripts {
            s.default = Some(LangSys { required: None, features: usual.to_vec() });
            s.langs = vec![(*b"URD ", LangSys { required: None, features: own.to_vec() })];
        }
        spec
    };
    // feature は名前の順：calt・liga・rclt
    let features: [(&[u8; 4], &[u16]); 3] = [(b"calt", &[1]), (b"liga", &[0]), (b"rclt", &[2])];
    let list = vec![singles(&[(11, 12)]), singles(&[(1, 11)]), singles(&[(9, 8)])];
    let gsub = Some(speaking(layout(&[b"arab"], &features, list), &[0, 1], &[0, 1, 2]));
    let font = Spec { gsub, ..Spec::default() }.tables(letters("ب", 12));
    for lang in ["", "ar", "ur"] {
        out.push(Case::new("言語の系の rclt", &font, b"Arab", true, "ب").speaks(lang));
    }
    let gpos = Some(speaking(layout(&[b"arab"], &[(b"rclt", &[0])], vec![pairs(&[(9, 9, 1)])]), &[], &[0]));
    let list = vec![singles(&[(11, 12)]), singles(&[(1, 11)])];
    let gsub = Some(layout(&[b"arab"], &[(b"calt", &[1]), (b"liga", &[0])], list));
    let font = Spec { gsub, gpos, ..Spec::default() }.tables(letters("ب", 12));
    for lang in ["", "ur"] {
        out.push(Case::new("言語の系の GPOS の rclt", &font, b"Arab", true, "ب").speaks(lang));
    }
    // ヘブライ文字：`mark` が、言語の系にだけある（なければ、合成済みの字に合わせる）
    let stuck = Lookup::new(4, vec![Sub::Marks(1, vec![(2, 0, Anchor::new(5, 5))], vec![(1, vec![at(9, 9)])])]);
    let mut table = layout(&[b"hebr"], &[(b"mark", &[0])], vec![stuck]);
    table.scripts[0].default = Some(LangSys { required: None, features: vec![] });
    table.scripts[0].langs = vec![(*b"IWR ", LangSys { required: None, features: vec![0] })];
    let gdef = classes(&[(1, 1), (2, 3), (3, 1)]);
    let font = Spec { gdef, gpos: Some(table), ..Spec::default() }.tables(letters("\u{5e9}\u{5c1}\u{fb2a}", 0));
    for lang in ["", "he", "yi"] {
        out.push(Case::new("言語の系の mark", &font, b"Hebr", true, "\u{5e9}\u{5c1}\u{5e9}").speaks(lang));
    }
}

/// まとまりの中だけの feature は、文脈もまとまりの外を見ない。
fn contexts(out: &mut Vec<Case>) {
    let [a, b, m] = ['\u{7ca}', '\u{7cb}', '\u{7eb}'];
    for tag in [b"ccmp", b"nukt", b"akhn", b"abvf", b"abvs", b"calt"] {
        let one = |g: u16| vec![Cover::of(&[g])];
        let seen = |back, ahead, to| Sub::Covers([back, one(1), ahead], vec![(0, to)]);
        let subs = vec![seen(one(2), vec![], 0), seen(vec![], one(2), 1), seen(vec![], one(3), 2)];
        let list = vec![singles(&[(1, 5)]), singles(&[(1, 6)]), singles(&[(1, 7)]), Lookup::new(6, subs)];
        let gsub = Some(layout(&[b"nko "], &[(tag, &[3])], list));
        let spec = Spec { gdef: classes(&[(1, 1), (2, 1), (3, 3)]), gsub, ..Spec::default() };
        let font = spec.tables(letters(&format!("{a}{b}{m}"), 8));
        let name = format!("まとまりの中の文脈 {}", str::from_utf8(tag).unwrap());
        for text in [format!("{b}{a}"), format!("{a}{b}"), format!("{a}{m}{b}"), format!("{b}{a}{m}")] {
            out.push(Case::new(&name, &font, b"Nkoo", true, &text));
        }
    }
}

fn answers() -> String {
    format!("{}/tests/data/joined_fonts.txt", env!("CARGO_MANIFEST_DIR"))
}

/// どの例も、`hb-shape` 15.2.0 の出力（`data/joined_fonts.txt`。`write_answers_of_harfbuzz` が書く）のとおりに組む。
#[test]
fn every_case_keeps_the_answer_of_harfbuzz() {
    let file = std::fs::read_to_string(answers()).unwrap();
    let all = cases();
    assert_eq!(file.lines().count(), all.len(), "例を変えたら、答えを書き直す");
    let mut bad = vec![];
    for (c, line) in all.iter().zip(file.lines()) {
        let ours = format!("{}\t{}", c.name, c.shape().unwrap_or("断った".into()));
        if ours != line {
            bad.push(format!("{:?}\n  本家 {line}\n  うち {ours}", c.parts));
        }
    }
    assert!(bad.is_empty(), "{} 件：\n{}", bad.len(), bad.join("\n"));
}

/// 段の順の例は、どれも 1 つ目の feature が当たる（当たらなければ、段の順を見ていない）。12 になる組と、11 のままの組の両方がある。
#[test]
fn every_pair_of_stages_does_something() {
    let file = std::fs::read_to_string(answers()).unwrap();
    for script in ["Arab ", "Hebr ", "Nkoo ", "Syrc "] {
        // 11 のまま・12 になる
        let mut seen = [0; 2];
        for line in file.lines().filter_map(|l| l.strip_prefix(STAGES)?.strip_prefix(script)) {
            let answer = line.split_once('\t').unwrap().1;
            let k = ["[11=0+377]", "[12=0+384]"].iter().position(|a| *a == answer);
            seen[k.unwrap_or_else(|| panic!("{script}{line}"))] += 1;
        }
        println!("{script}{seen:?}");
        assert!(seen[0] > 60 && seen[1] >= 8, "{script}{seen:?}");
    }
}

/// 例の全部を手元の `hb-shape` で組んで、答えのファイルを書く。
#[test]
#[ignore = "手で回す：hb-shape（15.2.0）が要る"]
fn write_answers_of_harfbuzz() {
    let path = std::env::temp_dir().join(format!("sumie-joined-{}.ttf", std::process::id()));
    let list = |s: &str| s.chars().map(|c| format!("{:X}", u32::from(c))).collect::<Vec<_>>().join(",");
    let mut out = String::new();
    for c in cases() {
        std::fs::write(&path, &c.file).unwrap();
        let mut run = std::process::Command::new("hb-shape");
        run.args(["--no-glyph-names", &format!("--direction={}", if c.rtl { "rtl" } else { "ltr" })]);
        run.arg(format!("--script={}", str::from_utf8(&c.script).unwrap()));
        run.arg(format!("--unicodes={}", list(&c.parts[1])));
        for (name, part) in [("before", &c.parts[0]), ("after", &c.parts[2])] {
            if !part.is_empty() {
                run.arg(format!("--unicodes-{name}={}", list(part)));
            }
        }
        // 何度も渡すと、終わりの 1 つだけが効く
        if !c.features.is_empty() {
            let list = c.features.iter().map(|(tag, value)| format!("{}={value}", str::from_utf8(tag).unwrap()));
            run.arg(format!("--features={}", list.collect::<Vec<_>>().join(",")));
        }
        if !c.lang.is_empty() {
            run.arg(format!("--language={}", c.lang));
        }
        run.args(c.size.map(|s| format!("--font-ptem={s}")));
        let got = run.arg(&path).stdin(std::process::Stdio::null()).output().unwrap();
        assert!(got.status.success(), "{}：{}", c.name, String::from_utf8_lossy(&got.stderr));
        out += &format!("{}\t{}\n", c.name, str::from_utf8(&got.stdout).unwrap().trim_end());
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::write(answers(), out).unwrap();
}

/// 字の並びを裏返して組む区切りは、断る（単位 B2 がつなぐ）。裏返さないものは組む。
#[test]
fn refuses_only_items_to_be_turned() {
    let font = letters("אבa1٣\u{1f1ee}\u{1f1f1}\u{301}.ᠠ", 0);
    let refused = |script: &[u8; 4], rtl: bool, text: &str| Case::new("", &font, script, rtl, text).shape().is_none();
    for (script, text) in
        [(b"Hebr", "אב"), (b"Hebr", "א1"), (b"Hebr", "."), (b"Arab", "ب"), (b"Hebr", "\u{1f1ee}\u{1f1f1}א")]
    {
        assert!(refused(script, false, text), "左から右の {text}");
        assert!(!refused(script, true, text), "右から左の {text}");
    }
    for text in ["1", "٣.", "\u{1f1ee}\u{1f1f1}", "1\u{301}"] {
        assert!(!refused(b"Hebr", false, text) && !refused(b"Arab", false, text), "数字と国旗 {text}");
    }
    for (script, text) in [(b"Latn", "a"), (b"Latn", "1"), (b"Mong", "ᠠ"), (b"Zyyy", ".")] {
        assert!(refused(script, true, text) && !refused(script, false, text), "{text}");
    }
}

/// 書式の字でない前置きの字（U+0D4E など）が、同じ文字の種類の字の間にある文。
const PREFIXED: [(&[u8; 4], &str); 2] = [(b"Soyo", "\u{11a5c}\u{11a84}\u{11a5c}"), (b"Mlym", "\u{d15}\u{d4e}\u{d15}")];

fn prefixed(aat: bool) -> FontBuilder {
    let font = letters("\u{11a84}\u{11a5c}\u{d4e}\u{d15}", 0);
    let gone = aat::lookup(6, &[(9, 9)], 2, 6);
    let chain = Chain { default: 1, subtables: vec![(aat::BOTH | 4, 1, gone)], ..Chain::default() };
    if aat { font.table(b"morx", aat::morx(&[chain])) } else { font }
}

/// 書式の字でない前置きの字は、OpenType の書体では後ろの字とひとまとまり（`hb-shape` も番号は 0・1・1。並べ替えは、インド系の規則なので v1 の外）。
#[test]
fn prefixes_of_syllables_share_the_cluster() {
    for (script, text) in PREFIXED {
        let shaped = Case::new("", &prefixed(false), script, false, text).shape().unwrap();
        let clusters: Vec<_> = shaped.split(['=', '+']).skip(1).step_by(2).map(|c| c.to_owned()).collect();
        assert_eq!(clusters, ["0", "1", "1"], "{text}");
    }
}

/// シリア文字の略の印（U+070F）を、`stch` で語の上の線に伸ばす書体：線は描かず（既知の差）、幅も持たない。ほかの字の位置は変わらない。`stch` の
/// ない書体や、印だけを分けない書体では、ふつうの字形。
#[test]
fn abbreviation_lines_take_no_room() {
    let font = |parts: Vec<u16>, tag: &'static [u8; 4]| {
        let split = Lookup::new(2, vec![Sub::Lists(vec![(3, parts)])]);
        let gsub = Some(layout(&[b"syrc"], &[(tag, &[0])], vec![split]));
        Spec { gsub, ..Spec::default() }.tables(letters("ܒܠ\u{70f}", 5))
    };
    let shape = |font: &FontBuilder| Case::new("", font, b"Syrc", true, "ܒ\u{70f}ܠܒ").shape().unwrap();
    // 9 は空白の字形（描くもののない字形は、空白で出る）
    assert_eq!(shape(&font(vec![4, 5, 6], b"stch")), "[1=3+307|2=2+314|9=1+0|9=1+0|9=1+0|1=0+307]");
    assert_eq!(shape(&font(vec![4], b"stch")), "[1=3+307|2=2+314|4=1+328|1=0+307]");
    assert_eq!(shape(&letters("ܒܠ\u{70f}", 5)), "[1=3+307|2=2+314|3=1+321|1=0+307]");
}
