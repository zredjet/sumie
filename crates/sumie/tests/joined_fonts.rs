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
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never};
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
    /// 箱から置く記号の字形：基がカーニングでずれても動かさない（Chrome 159）ので、本家の答えから、基のずれを引いて比べる
    stay: &'static [u16],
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
            stay: &[],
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

    fn stays(mut self, marks: &'static [u16]) -> Case {
        self.stay = marks;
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

    /// 組んで、`hb-shape` と同じ書き方にする。
    fn shape(&self) -> String {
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
        assert!(done.unwrap(), "{}：組めない", self.name);
        format!("[{}]", out.join("|"))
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
    staged(&mut out);
    staged_places(&mut out);
    stages(&mut out);
    fractions(&mut out);
    directions(&mut out);
    marks(&mut out);
    shifts(&mut out);
    bare_marks(&mut out);
    boxed_marks(&mut out);
    lines(&mut out);
    crowds(&mut out);
    missing(&mut out);
    tracks(&mut out);
    syllable_tracks(&mut out);
    deletions(&mut out);
    asked(&mut out);
    languages(&mut out);
    hebrew_marks(&mut out);
    contexts(&mut out);
    parted(&mut out);
    selectors(&mut out);
    out
}

/// 向きが文字の種類の本来の向きと逆の区切り（字の並びを裏返して組む）：[`cases`] の全部の向きを逆にしたものと、裏返し方だけの例。箱から置く記号が
/// カーニングで動く例（`stay`）は、本家と違う所を引く式が本来の向きのものなので、入れない。
fn turned_cases() -> Vec<Case> {
    let mut out: Vec<Case> = cases()
        .into_iter()
        .filter(|c| c.stay.is_empty())
        .map(|c| Case { name: format!("{}〔逆〕", c.name), rtl: !c.rtl, ..c })
        .collect();
    turning(&mut out);
    out
}

/// 裏返す単位と、並びの頭の記号。どの例も、両方の向きで。
fn turning(out: &mut Vec<Case>) {
    let chars = "abאב\u{301}\u{302}\u{323}\u{5b7}\u{5bc}áạ\u{200d}\u{200c}\u{1f1ee}\u{1f1f1}\u{1f1ef}\u{1f1f5}❤\u{1f525}\u{1f44d}\u{1f3fb}カ\u{ff9e}1٣۱.()½ก\u{e33}\u{e4d}\u{e32}\u{e48}가\u{1100}\u{1161}\u{11a8}\u{200b}\u{ad}\u{fe0f}²ߊ\u{7eb}\u{7ec}\u{e0067}\u{e007f}";
    let font = letters(chars, 0);
    let texts: &[(&[u8; 4], &str)] = &[
        (b"Latn", "ab\u{301}"),
        (b"Latn", "\u{301}ab"),
        (b"Latn", "\u{301}\u{302}a"),
        (b"Latn", "\u{301}\u{323}a"),
        (b"Latn", "\u{301}a\u{323}"),
        (b"Latn", "\u{323}a\u{301}"),
        (b"Latn", "\u{302}a\u{301}b"),
        (b"Latn", "\u{301}"),
        (b"Latn", "\u{301}\u{200c}a"),
        (b"Latn", "\u{301}\u{200d}a"),
        (b"Latn", "\u{200d}\u{301}a"),
        (b"Latn", "\u{200d}a"),
        (b"Latn", "a\u{200d}b"),
        (b"Latn", "a\u{200c}\u{301}b"),
        (b"Latn", "a\u{200b}\u{301}b"),
        (b"Latn", "a\u{ad}b\u{fe0f}"),
        (b"Latn", "a(b)."),
        (b"Latn", "1a2"),
        (b"Latn", "11"),
        (b"Hebr", "\u{5b7}אב"),
        (b"Hebr", "\u{5bc}\u{5b7}א"),
        (b"Hebr", "\u{5b7}א\u{5bc}ב"),
        (b"Hebr", "א(ב)1."),
        (b"Hebr", "11.()"),
        // 十進の数字でない数は、裏返さない理由にならない
        (b"Hebr", "²½"),
        (b"Hebr", "1²"),
        (b"Hebr", "1\u{301}."),
        (b"Arab", "٣."),
        (b"Hebr", ".()"),
        (b"Hebr", "\u{1f1ee}\u{1f1f1}"),
        (b"Hebr", "א\u{1f1ee}\u{1f1f1}\u{1f1ef}\u{1f1f5}"),
        (b"Hebr", "א\u{1f1ee}\u{1f1f1}\u{1f1ef}"),
        (b"Hebr", "\u{1f44d}\u{1f3fb}א\u{1f44d}\u{1f3fb}"),
        (b"Hebr", "❤\u{fe0f}\u{200d}\u{1f525}א"),
        (b"Hebr", "\u{1f3fb}א"),
        (b"Hebr", "\u{1f44d}\u{e0067}\u{e007f}א"),
        (b"Kana", "カ\u{ff9e}カ"),
        (b"Kana", "\u{ff9e}カ"),
        (b"Thai", "ก\u{e33}ก"),
        (b"Thai", "ก\u{e48}\u{e33}ก"),
        (b"Hang", "\u{1100}\u{1161}\u{11a8}가"),
        (b"Hang", "\u{1100}\u{1161}"),
        (b"Hang", "\u{1161}\u{1100}"),
        (b"Hang", "\u{11a8}\u{1161}\u{1100}가"),
        (b"Hang", "\u{11a8}가\u{1100}"),
        (b"Nkoo", "\u{7eb}\u{7ec}"),
        (b"Nkoo", "ߊ\u{7eb}\u{7ec}ߊ"),
        (b"Arab", "٣۱"),
        (b"Zyyy", ".(1)"),
        // 頭の記号が並べ替えで前へ出ると、基の字のまとまりも頭の字に入る（空白のない書体では、落とした字のまとまりは、並びで前の字形に入る）
        (b"Latn", "\u{323}b\u{301}"),
        (b"Latn", "\u{301}\u{323}b\u{302}\u{323}a"),
        (b"Latn", "\u{323}\u{200c}b\u{301}a"),
        (b"Hebr", "\u{5b7}א\u{5bc}\u{301}ב"),
        (b"Hebr", "\u{5b7}\u{301}ב\u{5bc}\u{5b7}א"),
        (b"Latn", "a\u{ad}b"),
        (b"Latn", "\u{ad}\u{ad}ab\u{ad}"),
        (b"Hebr", "\u{ad}א\u{ad}\u{ad}ב\u{ad}"),
    ];
    for (k, (script, text)) in texts.iter().enumerate() {
        for rtl in [false, true] {
            let way = if rtl { "右から左" } else { "左から右" };
            out.push(Case::new(&format!("裏返す単位 {k} {way}"), &font, script, rtl, text));
        }
    }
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
    for tag in CLUSTERED.into_iter().filter(|t| *t != b"isol") {
        let gsub = Some(layout(&[b"nko "], &[(tag, &[0])], vec![ligature(&[1, 2], 5)]));
        let spec = Spec { gdef: classes(&[(1, 1), (2, 3)]), gsub, ..Spec::default() };
        let font = spec.tables(letters("\u{7ca}\u{7eb}\u{200d}", 4));
        let name = format!("ZWJ を挟む記号の合字 {}", str::from_utf8(tag).unwrap());
        out.push(Case::new(&name, &font, b"Nkoo", true, "\u{7ca}\u{7eb}\u{7ca}\u{200d}\u{7eb}"));
    }
}

/// つながらないのに、ンコ文字などと同じ段で組む文字：段の順・いつも当てる組・まとまりの中だけ（ティフナグのほか）・ZWJ。
fn staged(out: &mut Vec<Case>) {
    const STAGED: [(&[u8; 4], &[u8; 4], [char; 2]); 7] = [
        (b"Tfng", b"tfng", ['\u{2d30}', '\u{2d31}']),
        (b"Yezi", b"yezi", ['\u{10e80}', '\u{10e81}']),
        (b"Elym", b"elym", ['\u{10fe0}', '\u{10fe1}']),
        (b"Sogo", b"sogo", ['\u{10f00}', '\u{10f01}']),
        (b"Khar", b"khar", ['\u{10a10}', '\u{10a11}']),
        (b"Sidt", b"sidt", ['\u{10940}', '\u{10941}']),
        (b"Gara", b"gara", ['\u{10d50}', '\u{10d51}']),
    ];
    let nko = (b"Nkoo", b"nko ", ['\u{7ca}', '\u{7cb}']);
    // 1 つの字を、段の順に 1 つずつ先の字形へ進める。同じ段の feature は番号の順、段の違うものは番号の逆の順
    let order = [&[1][..], &[3, 4, 5, 6], &[7], &[8], &[9, 10, 11, 12, 13, 14, 15], &[17, 18, 19, 20, 21, 22, 23, 24]];
    let order: Vec<Vec<usize>> = order.iter().map(|s| s.to_vec()).collect();
    for (script, tag, [a, b]) in STAGED.into_iter().chain([nko]) {
        let count = order.iter().map(Vec::len).sum::<usize>() as u16;
        let (mut features, mut lookups) = (vec![], vec![Lookup::new(1, vec![]); usize::from(count)]);
        let (mut glyph, mut end) = (1, usize::from(count));
        for stage in &order {
            for (k, &f) in stage.iter().enumerate() {
                let no = end - stage.len() + k;
                lookups[no] = singles(&[(glyph, if glyph == 1 { 3 } else { glyph + 1 })]);
                glyph = if glyph == 1 { 3 } else { glyph + 1 };
                features.push((CLUSTERED[f], [no as u16]));
            }
            end -= stage.len();
        }
        let features: Vec<(&[u8; 4], &[u16])> = features.iter().map(|(t, n)| (*t, &n[..])).collect();
        let name = str::from_utf8(script).unwrap();
        for own in [tag, b"DFLT", b"latn"] {
            let gsub = Some(layout(&[own], &features, lookups.clone()));
            let font = Spec { gsub, ..Spec::default() }.tables(letters(&format!("{a}{b}"), 40));
            let label = format!("いつも当てる組 {name} {}", str::from_utf8(own).unwrap());
            out.push(Case::new(&label, &font, script, true, &a.to_string()));
            if script == b"Tfng" {
                out.push(Case::new(&label, &font, script, false, &a.to_string()));
            }
        }
        // 字と次の字の合字（まとまりの中だけの段では、当たらない）と、その間の ZWJ
        for tag_of in [b"ccmp", b"nukt", b"half", b"abvs", b"rlig"] {
            let gsub = Some(layout(&[tag], &[(tag_of, &[0])], vec![ligature(&[1, 2], 5)]));
            let font = Spec { gsub, ..Spec::default() }.tables(letters(&format!("{a}{b}\u{200d}\u{200c}"), 4));
            let label = format!("字をまたぐ合字 {name} {}", str::from_utf8(tag_of).unwrap());
            // ティフナグの、つなぎの形より前の段は、既知の差
            if script != b"Tfng" || [b"abvs", b"rlig"].contains(&tag_of) {
                out.push(Case::new(&label, &font, script, true, &format!("{a}{b}{a}\u{200d}{b}{a}\u{200c}{b}")));
            }
        }
    }
}

/// ティフナグの結びと、`GPOS` にあるつなぎと段の feature。
fn staged_places(out: &mut Vec<Case>) {
    // ティフナグは、U+2D7F をはさんで音節が続く
    for tag in [b"ccmp", b"nukt", b"half", b"cjct", b"abvs"] {
        let list = vec![ligature(&[1, 3, 2], 5), ligature(&[2, 3], 6)];
        let gsub = Some(layout(&[b"tfng"], &[(tag, &[0, 1])], list));
        let font = Spec { gsub, ..Spec::default() }.tables(letters("\u{2d30}\u{2d31}\u{2d7f}", 4));
        let name = format!("ティフナグの結び {}", str::from_utf8(tag).unwrap());
        for rtl in [false, true] {
            out.push(Case::new(&name, &font, b"Tfng", rtl, "\u{2d30}\u{2d7f}\u{2d31}\u{2d7f}\u{2d30}"));
        }
    }
    // `GPOS` では、まとまりの外の字も見る。`GSUB` のない書体でも、つなぎの形は `GPOS` にあれば当てる
    for tag in [b"ccmp", b"nukt", b"rphf", b"half", b"abvs"] {
        let gpos = Some(layout(&[b"nko "], &[(tag, &[0])], vec![pairs(&[(1, 2, -50), (2, 1, 30)])]));
        let font = Spec { gpos, ..Spec::default() }.tables(letters("\u{7ca}\u{7cb}", 0));
        let name = format!("GPOS の {}", str::from_utf8(tag).unwrap());
        out.push(Case::new(&name, &font, b"Nkoo", true, "\u{7ca}\u{7cb}\u{7ca}"));
    }
    for (script, tag, pair) in JOINED {
        let wide = |by: i16| Lookup::new(1, vec![Sub::Value(Cover::of(&[1, 2]), 4, Value::advance(by))]);
        let features: [(&[u8; 4], &[u16]); 4] = [(b"isol", &[0]), (b"init", &[1]), (b"medi", &[2]), (b"fina", &[3])];
        for own in [tag, b"DFLT"] {
            let gpos = Some(layout(&[own], &features, vec![wide(10), wide(20), wide(40), wide(80)]));
            let font = Spec { gpos, ..Spec::default() }.tables(letters(&format!("{pair} "), 0));
            let name = format!("GPOS だけのつなぎ {}", str::from_utf8(script).unwrap());
            out.push(Case::new(&name, &font, script, natural(script), &format!("{pair}{pair} {pair}")));
        }
    }
}

/// 音節で組む文字に、いつも当てる 16 個と、同じ文字の残りの feature（段の順。同じ段のものは、本家がまとめて当てる）。
const CLUSTERED: [&[u8; 4]; 27] = [
    b"rvrn", b"rtla", b"rtlm", b"ccmp", b"locl", b"nukt", b"akhn", b"rphf", b"pref", b"rkrf", b"abvf", b"blwf",
    b"half", b"pstf", b"vatu", b"cjct", b"isol", b"abvs", b"blws", b"haln", b"pres", b"psts", b"rlig", b"calt",
    b"liga", b"rclt", b"clig",
];

/// 段の順の例の名前の頭（どの例でも、1 つ目の feature は当たる。[`every_pair_of_stages_does_something`]）。
const STAGES: &str = "段の順 ";

/// feature を当てる段の順と、当てる範囲・飛ばす印。
fn stages(out: &mut Vec<Case>) {
    // 2 つの feature：後の字形 11 を 12 にする lookup（番号 0）と、字を 11 にする lookup（番号 1）。1 つ目の feature の段が先のときだけ 12 になる
    const USUAL: [&[u8; 4]; 13] = [
        b"rvrn", b"rtla", b"stch", b"ccmp", b"locl", b"isol", b"rlig", b"calt", b"liga", b"clig", b"mset", b"rclt",
        b"rtlm",
    ];
    const PLAIN: [&[u8; 4]; 9] = [b"rvrn", b"rtla", b"ccmp", b"locl", b"rlig", b"calt", b"liga", b"clig", b"rclt"];
    // `calt` と残りを分けるかは、`GSUB` か `GPOS` の `rclt` で決まる
    const LATE: [&[u8; 4]; 5] = [b"rlig", b"calt", b"liga", b"clig", b"mset"];
    for (script, tag, letter, list, with_rclt) in [
        (b"Arab", b"arab", 'ب', &USUAL[..], None),
        (b"Syrc", b"syrc", 'ܒ', &USUAL, None),
        (b"Nkoo", b"nko ", '\u{7ca}', &CLUSTERED, None),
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
    for tag in [b"ccmp", b"locl", b"rlig", b"calt", b"liga", b"clig", b"dlig", b"mset"] {
        let gsub = Some(layout(&[b"arab"], &[(tag, &[0])], vec![ligature(&[1, 2], 5)]));
        let font = Spec { gsub, ..Spec::default() }.tables(letters("بل\u{200d}\u{200c}", 4));
        let name = format!("ZWJ を挟む合字 {}", str::from_utf8(tag).unwrap());
        let case = Case::new(&name, &font, b"Arab", true, "بلب\u{200d}لب\u{200c}ل");
        out.push(case.asks(&[(*b"dlig", 1)]));
    }
}

/// 分数の feature の段（数字だけに当てる）。
fn fractions(out: &mut Vec<Case>) {
    for (script, tag) in [(b"Arab", b"arab"), (b"Syrc", b"syrc"), (b"Nkoo", b"nko "), (b"Hebr", b"hebr")] {
        for part in [b"frac", b"numr", b"dnom"] {
            for other in [b"rvrn", b"rtla", b"stch", b"ccmp", b"locl", b"rphf", b"rlig", b"calt", b"liga", b"mset"] {
                for [first, second] in [[part, other], [other, part]] {
                    // `numr` と `dnom` は、両方を持つ書体だけで当たる（もう片方の lookup は、どの字形にも当たらない）
                    let more: [&[u8; 4]; 2] = [b"numr", b"dnom"];
                    let mut features: Vec<(&[u8; 4], &[u16])> = vec![(first, &[1]), (second, &[0])];
                    features.extend(more.iter().filter(|t| **t != part).map(|t| (*t, &[2][..])));
                    let list = vec![singles(&[(11, 12)]), singles(&[(1, 11)]), singles(&[(9, 8)])];
                    let gsub = Some(layout(&[tag], &features, list));
                    let font = Spec { gsub, ..Spec::default() }.tables(letters("1⁄", 12));
                    let names = [script, first, second].map(|t| str::from_utf8(t).unwrap()).join(" ");
                    out.push(Case::new(&format!("分数の段 {names}"), &font, script, true, "1⁄1"));
                }
            }
        }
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

/// 先にずらした字形の続け書き・交わる向きの `kern`。
fn shifts(out: &mut Vec<Case>) {
    let joined = vec![(1, at(300, 40), at(12, -30)), (2, at(290, 5), at(20, 60))];
    for flag in [0, 1] {
        let moved = |g: u16, x: i16, y: i16, a: i16| (g, Value { nums: [x, y, a, 0], ..Value::default() });
        let shift = Lookup::new(1, vec![Sub::Values(7, vec![moved(1, 35, 6, -20), moved(2, -15, 9, 45)])]);
        let curs = Lookup { flag, ..Lookup::new(3, vec![Sub::Cursive(joined.clone())]) };
        let gpos = Some(layout(&[b"arab"], &[(b"kern", &[0]), (b"curs", &[1])], vec![shift, curs]));
        let font = Spec { gpos, ..Spec::default() }.tables(letters("بل", 0));
        for text in ["بل", "بلب", "للبب"] {
            out.push(Case::new(&format!("ずらした字の続け書き {flag}"), &font, b"Arab", true, text));
        }
    }
    // 交わる向き（縦）の値：並びの前の字へ結ぶ
    let up = Machine {
        classes: 6,
        glyphs: vec![(1, 4), (2, 5)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1, 2]; 2],
        entries: vec![(0, 0, vec![u16::MAX]), (1, 0x8000, vec![u16::MAX]), (0, 0x8000, vec![0])],
    };
    for coverage in [0, 0x4000] {
        let table = aat::kern(&[(coverage | 1, aat::kern1(&up, &[41, 0]))]);
        let font = letters("بل\u{64b}", 0).table(b"kern", table);
        for text in ["بل", "بلبل", "ب\u{64b}لب"] {
            out.push(Case::new(&format!("Apple の kern の向き {coverage:x}"), &font, b"Arab", true, text));
        }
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

/// 1 つ目の字の後ろに、別々の見えない字が 4 つより多く並ぶ（番号を置き切れず、候補の全部を比べる）。合字と、分類で比べる文脈。
fn crowds(out: &mut Vec<Case>) {
    let hidden = "\u{200e}\u{2064}\u{2063}\u{200f}\u{2062}";
    let chars = format!("بل{hidden}م");
    let own = |g: &[u16]| Classes::of(&g.iter().map(|&g| (g, g)).collect::<Vec<_>>());
    let list = vec![(30, vec![2]), (31, vec![8])];
    let set = Lookup::new(4, vec![Sub::Ligatures(vec![(1, list)])]);
    let rule = |g: u16| Rule { back: vec![], input: vec![g], ahead: vec![], records: vec![(0, 0)] };
    let rules = |glyphs: &[u16]| Some(glyphs.iter().map(|&g| rule(g)).collect::<Vec<_>>());
    let classed =
        Sub::Classes(Cover::of(&[1]), [own(&[]), own(&[1, 2, 3, 4, 5, 6, 7, 8]), own(&[])], vec![None, rules(&[2, 8])]);
    let context = Lookup::new(5, vec![classed]);
    for (name, features) in [("合字", (b"liga", &[1u16][..])), ("文脈", (b"calt", &[2]))] {
        let gsub = Some(layout(&[b"arab"], &[features], vec![singles(&[(1, 40)]), set.clone(), context.clone()]));
        let font = Spec { gsub, ..Spec::default() }.tables(letters(&chars, 40));
        for n in 0..=5 {
            let between: String = hidden.chars().take(n).collect();
            for after in ["ل", "م", "ب"] {
                let text = format!("ب{between}{after}");
                out.push(Case::new(&format!("見えない字 {n} 種類の{name}"), &font, b"Arab", true, &text));
            }
        }
    }
}

/// 書体にない字の形・`morx` のある書体の `GSUB` と `GPOS`・記号にも当てる `rtlm`。
fn missing(out: &mut Vec<Case>) {
    let forms: [(&[u8; 4], &[u16]); 4] = [(b"isol", &[0]), (b"init", &[1]), (b"medi", &[2]), (b"fina", &[3])];
    let lookups = || (0..4u16).map(|k| singles(&[(0, 11 + k), (1, 21 + k)])).collect::<Vec<_>>();
    let gsub = || Some(layout(&[b"arab"], &forms, lookups()));
    let font = Spec { gsub: gsub(), ..Spec::default() }.tables(letters("ب", 40));
    for text in ["بلب", "ل", "للل"] {
        out.push(Case::new("書体にない字の形", &font, b"Arab", true, text));
    }
    let morx = aat::morx(&[Chain {
        default: 1,
        subtables: vec![(aat::BOTH | 4, 1, aat::lookup(6, &[(9, 9)], 2, 6))],
        ..Chain::default()
    }]);
    let font = font.table(b"morx", morx.clone());
    out.push(Case::new("morx のある書体の GSUB の形", &font, b"Arab", true, "ببب"));
    let wide = |by: i16| Lookup::new(1, vec![Sub::Value(Cover::of(&[1]), 4, Value::advance(by))]);
    let gpos = Some(layout(&[b"arab"], &forms, vec![wide(10), wide(20), wide(40), wide(80)]));
    let font = Spec { gpos, ..Spec::default() }.tables(letters("ب", 0));
    out.push(Case::new("GPOS の形", &font, b"Arab", true, "ببب ب"));
    out.push(Case::new("morx のある書体の GPOS の形", &font.table(b"morx", morx.clone()), b"Arab", true, "ببب ب"));
    // 左から右では、`rtlm` は求めれば区切りの全体に当てる
    let list = vec![Lookup::new(3, vec![Sub::Lists(vec![(1, vec![11, 12, 13]), (2, vec![14, 15, 16])])])];
    let gsub = Some(layout(&[b"latn", b"hebr"], &[(b"rtlm", &[0])], list));
    let font = Spec { gsub, ..Spec::default() }.tables(letters("a(", 20));
    for value in [0, 1, 2] {
        out.push(
            Case::new(&format!("左から右の rtlm = {value}"), &font, b"Latn", false, "a(a").asks(&[(*b"rtlm", value)]),
        );
    }
    for (script, tag, text) in [(b"Arab", b"arab", "ب\u{64b}("), (b"Hebr", b"hebr", "א\u{5b7}(")] {
        let turned = singles(&(1..=3).map(|g| (g, g + 10)).collect::<Vec<_>>());
        let gsub = Some(layout(&[tag], &[(b"rtlm", &[0])], vec![turned]));
        let font = Spec { gsub, gdef: classes(&[(1, 1), (2, 3)]), ..Spec::default() }.tables(letters(text, 20));
        out.push(Case::new("記号の rtlm", &font, script, true, text));
    }
    zeroed_marks(out, &morx);
}

/// `stch` のある書体で分けた、ほかの字と、シリア文字の記号の送り。
fn zeroed_marks(out: &mut Vec<Case>, morx: &[u8]) {
    let parts = |g: u16, to: &[u16]| Lookup::new(2, vec![Sub::Lists(vec![(g, to.to_vec())])]);
    let split = vec![parts(3, &[4, 5, 6]), parts(2, &[7, 8])];
    let gsub = Some(layout(&[b"syrc"], &[(b"stch", &[0]), (b"ccmp", &[1])], split));
    let font = Spec { gsub, ..Spec::default() }.tables(letters("ܒܠ\u{70f}", 5));
    out.push(Case::new("stch の書体で分けた字", &font, b"Syrc", true, "ܒܠܒ"));
    let places = || Some(layout(&[b"syrc"], &[(b"kern", &[0])], vec![pairs(&[(9, 9, 1)])]));
    for tag in [b"syrc", b"DFLT", b"latn"] {
        let gsub = Some(layout(&[tag], &[(b"liga", &[0])], vec![singles(&[(3, 3)])]));
        for (gdef, gpos) in [(classes(&[(1, 1), (2, 3)]), None), (None, None), (classes(&[(1, 1), (2, 3)]), places())] {
            let font = Spec { gsub: gsub.clone(), gdef, gpos, ..Spec::default() }.tables(letters("ܒ\u{730}", 2));
            let gone = format!("シリア文字の記号の送り {}", str::from_utf8(tag).unwrap());
            out.push(Case::new(&gone, &font, b"Syrc", true, "ܒ\u{730}ܒ"));
            let font = font.table(b"morx", morx.to_vec());
            out.push(Case::new(&format!("{gone}（morx）"), &font, b"Syrc", true, "ܒ\u{730}ܒ"));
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

/// 字の間を足す `trak` の表を付ける。
fn spaced(font: FontBuilder) -> FontBuilder {
    let track = Track { sizes: vec![12 << 16, 24 << 16], tracks: vec![(0, vec![-30, 80])] };
    font.table(b"trak", aat::trak(Some(&track), None)).table(b"STAT", stat())
}

/// `trak` で字の間を足す、右から左の区切り：足さない字形（記号・合字にした字）と、結んだ記号・箱から置く記号・見えない字の位置。
fn tracks(out: &mut Vec<Case>) {
    let gdef = || classes(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 2)]);
    let gsub = || Some(layout(&[b"arab"], &[(b"rlig", &[0])], vec![Lookup { flag: 8, ..ligature(&[2, 1], 5) }]));
    let stuck = vec![(3, 0, Anchor::new(10, 20)), (4, 0, Anchor::new(15, 25))];
    let mark = Lookup::new(4, vec![Sub::Marks(1, stuck, vec![(1, vec![at(150, 500)]), (2, vec![at(170, 600)])])]);
    let gpos = Some(layout(&[b"arab"], &[(b"mark", &[0])], vec![mark]));
    tracked(out, "GPOS の記号", Spec { gdef: gdef(), gsub: gsub(), gpos, ..Spec::default() }, None);
    tracked(out, "箱の記号", Spec { gsub: gsub(), ..Spec::default() }, None);
    let kern = vec![(1, KernPairs::Sorted(vec![(1, 2, -50), (2, 1, 30)]))];
    tracked(out, "箱の記号と分類", Spec { gdef: gdef(), kern, ..Spec::default() }, None);
    let apple = aat::kern(&[(0, aat::kern0(&[(1, 2, -50), (2, 1, 30)]))]);
    tracked(out, "Apple の kern", Spec { gdef: gdef(), ..Spec::default() }, Some(apple));
}

/// [`tracks`] の書体 1 つの例。
fn tracked(out: &mut Vec<Case>, name: &str, spec: Spec, apple: Option<Vec<u8>>) {
    let font = spec.tables(letters("بل\u{64b}\u{650}", 4));
    let font = spaced(if let Some(table) = apple { font.table(b"kern", table) } else { font });
    for text in [
        "بلب",
        "ب\u{64b}بل\u{650}\u{64b}ب",
        "\u{64b}بل\u{200d}ب\u{200c}\u{650}ل",
        "\u{64b}ب",
        "\u{64b}\u{650}ب",
        "\u{64b}",
    ] {
        for size in [12, 24] {
            let c = Case::new(&format!("字の間 {name} {size}"), &font, b"Arab", true, text).sized(size);
            out.push(if name.contains("箱") || name.contains("Apple") { c.stays(&[3, 4]) } else { c });
        }
    }
}

/// 位置を決める前に、記号の送りを 0 にする文字（ンコ文字など）の字の間（頭の記号に量が付かないのは、既知の差）。
fn syllable_tracks(out: &mut Vec<Case>) {
    let gdef = || classes(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 2)]);
    let [a, b, m, n] = ['\u{7ca}', '\u{7cb}', '\u{7eb}', '\u{7f2}'];
    let font = spaced(Spec { gdef: gdef(), ..Spec::default() }.tables(letters(&format!("{a}{b}{m}{n}"), 4)));
    for text in [format!("{a}{m}{b}{n}{m}{a}"), format!("{a}{n}"), format!("{b}{a}{m}{n}{b}")] {
        for size in [12, 24] {
            out.push(Case::new(&format!("字の間 ンコ {size}"), &font, b"Nkoo", true, &text).sized(size));
        }
    }
}

/// 分けた字・合字のあとの記号・並べ替える記号。
fn parted(out: &mut Vec<Case>) {
    // 合字（クラス 2）のあとの記号は、付く部分の中に箱から置く
    let gsub = Some(layout(&[b"arab"], &[(b"rlig", &[0])], vec![Lookup { flag: 8, ..ligature(&[1, 2], 5) }]));
    let gdef = classes(&[(1, 1), (2, 1), (3, 3), (4, 3), (5, 2)]);
    let font = Spec { gdef, gsub, ..Spec::default() }.tables(letters("لا\u{64e}\u{650}", 4));
    for text in ["لا\u{64e}", "ل\u{64e}ا", "ل\u{64e}ا\u{650}\u{64e}", "الا\u{650}ل"] {
        out.push(Case::new("合字のあとの箱の記号", &font, b"Arab", true, text));
    }
    // 分けて出た記号は、もとの字の形を持つ
    let forms: [(&[u8; 4], &[u16]); 4] = [(b"isol", &[0]), (b"init", &[1]), (b"medi", &[2]), (b"fina", &[3])];
    let gsub = Some(layout(&[b"arab"], &forms, (0..4).map(|k| singles(&[(4, 6 + k)])).collect()));
    let font = Spec { gsub, ..Spec::default() }.tables(letters("ابو\u{654}ي", 6));
    for text in ["\u{623}", "ب\u{623}", "ب\u{624}ب", "\u{626}", "ب\u{626}ب", "\u{626}ب"] {
        out.push(Case::new("分けた記号の形", &font, b"Arab", true, text));
    }
    // 鏡の字のない不等号は、分けたあとの字を裏返す
    let gsub = Some(layout(&[b"hebr"], &[(b"rtlm", &[0])], vec![singles(&[(1, 5), (2, 6)])]));
    let font = Spec { gsub, ..Spec::default() }.tables(letters("<>\u{338}א", 4));
    for text in ["א\u{226f}", "\u{226e}א", "א>\u{338}<"] {
        out.push(Case::new("分けた不等号の rtlm", &font, b"Hebr", true, text));
    }
    // 位置の表のない書体：送りのある記号の先の記号と、ふつうの字に分けた記号
    let font = letters("ب\u{903}\u{64e}\u{650}", 0);
    for text in ["ب\u{903}\u{64e}", "ب\u{64e}\u{903}\u{650}ب"] {
        out.push(Case::new("送りのある記号", &font, b"Arab", true, text));
    }
    let gdef = classes(&[(1, 1), (2, 1), (3, 1)]);
    let font = Spec { gdef, ..Spec::default() }.tables(letters("ب\u{64e}\u{650}", 0));
    for text in ["\u{64e}ب", "ب\u{64e}ب\u{650}", "\u{64e}\u{650}"] {
        out.push(Case::new("ふつうの字に分けた記号", &font, b"Arab", true, text));
    }
    // 略の印を、`stch` でない feature が分ける書体では、ふつうの字形
    let split = Lookup::new(2, vec![Sub::Lists(vec![(3, vec![4, 5, 6])])]);
    let gsub = Some(layout(&[b"syrc"], &[(b"ccmp", &[0])], vec![split]));
    let font = Spec { gsub, ..Spec::default() }.tables(letters("ܒܠ\u{70f}", 5));
    out.push(Case::new("ccmp で分けた略の印", &font, b"Syrc", true, "ܒ\u{70f}ܠܒ"));
}

/// シリア文字の記号の順（`GSUB` のどの文字の種類の組を使うか）と、モンゴル文字でない字の異体字セレクタ。
fn selectors(out: &mut Vec<Case>) {
    for tag in [None, Some(b"latn"), Some(b"DFLT"), Some(b"syrc")] {
        let gsub = tag.map(|tag| layout(&[tag], &[(b"liga", &[0])], vec![singles(&[(1, 1)])]));
        let font = Spec { gsub, ..Spec::default() }.tables(letters("ܒ\u{651}\u{64e}\u{654}\u{655}", 0));
        let name = format!("シリア文字の記号の順 {}", tag.map_or("GSUB なし", |t| str::from_utf8(t).unwrap()));
        for text in ["ܒ\u{651}\u{64e}\u{654}", "ܒ\u{64e}\u{655}\u{651}ܒ"] {
            out.push(Case::new(&name, &font, b"Syrc", true, text));
        }
    }
    for (script, tag, a) in [(b"Arab", b"arab", 'ب'), (b"Mong", b"mong", 'ᠠ')] {
        let gsub = Some(layout(
            &[tag],
            &[(b"init", &[0]), (b"fina", &[1])],
            vec![singles(&[(1, 4), (2, 5)]), singles(&[(1, 6), (2, 7)])],
        ));
        let font = Spec { gsub, ..Spec::default() }.tables(letters(&format!("{a}\u{180b}"), 6));
        out.push(Case::new("異体字セレクタの形", &font, script, natural(script), &format!("{a}\u{180b}{a}")));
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
    // つなぎの形と、ほかの feature が、同じ `GPOS` の lookup を指す：形を 0 と書けば、ZWJ を飛ばす
    for tag in [b"isol", b"init", b"medi", b"fina", b"fin2", b"rtlm", b"rlig"] {
        for other in [b"kern", b"ss01"] {
            let gpos = Some(layout(&[b"arab"], &[(tag, &[0]), (other, &[0])], vec![pairs(&[(1, 2, -70), (2, 1, 30)])]));
            let font = Spec { gpos, ..Spec::default() }.tables(letters("بل\u{200d}", 0));
            let name = [tag, other].map(|t| str::from_utf8(t).unwrap()).join("・");
            for asks in [vec![], vec![(*tag, 0)], vec![(*tag, 0), (*other, 1)], vec![(*tag, 2), (*other, 1)]] {
                let c = Case::new(&format!("同じ lookup の {name}"), &font, b"Arab", true, "ب\u{200d}لب\u{200d}ل");
                out.push(c.asks(&asks));
            }
        }
    }
    // 言語の系がいつも当てる feature が、つなぎの形：0 と書いても当てる
    for tag in [b"init", b"rtlm", b"rlig", b"kern"] {
        let mut gsub =
            layout(&[b"arab"], &[(tag, &[0]), (b"ccmp", &[1])], vec![singles(&[(1, 4)]), singles(&[(4, 5)])]);
        let k = gsub.features.iter().position(|f| f.0 == *tag).unwrap();
        for s in &mut gsub.scripts {
            s.default.as_mut().unwrap().required = Some(u16::try_from(k).unwrap());
        }
        let font = Spec { gsub: Some(gsub), ..Spec::default() }.tables(letters("بل(", 4));
        for value in [None, Some(0), Some(1)] {
            let c = Case::new(&format!("いつも当てる {}", str::from_utf8(tag).unwrap()), &font, b"Arab", true, "ب(ل");
            out.push(c.asks(&value.map(|v| (*tag, v)).into_iter().collect::<Vec<_>>()));
        }
    }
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

/// ヘブライ文字の `mark` の値と、`mark` が `GSUB` にある書体：合成済みの字に合わせるか。
fn hebrew_marks(out: &mut Vec<Case>) {
    let stuck = || Lookup::new(4, vec![Sub::Marks(1, vec![(2, 0, Anchor::new(5, 5))], vec![(1, vec![at(9, 9)])])]);
    let gpos = || Some(layout(&[b"hebr"], &[(b"mark", &[0])], vec![stuck()]));
    let turned = || Some(layout(&[b"hebr"], &[(b"mark", &[0])], vec![singles(&[(3, 4)])]));
    let kern = |tag| Some(layout(&[tag], &[(b"kern", &[0])], vec![pairs(&[(1, 1, -5)])]));
    let gdef = || classes(&[(1, 1), (2, 3), (3, 1)]);
    let chars = "\u{5e9}\u{5c1}\u{fb2a}";
    for (name, gsub, gpos) in [
        ("GPOS の mark", None, gpos()),
        ("GSUB の mark", turned(), None),
        ("GSUB の mark と GPOS の hebr", turned(), kern(b"hebr")),
        ("GSUB の mark と GPOS の DFLT", turned(), kern(b"DFLT")),
        ("両方の mark", turned(), gpos()),
        ("mark のない", None, None),
    ] {
        let font = Spec { gdef: gdef(), gsub, gpos, ..Spec::default() }.tables(letters(chars, 2));
        for value in [None, Some(0), Some(1), Some(255), Some(256), Some(65536), Some(u32::MAX)] {
            let label = format!("ヘブライ文字の {name} {value:?}");
            let c = Case::new(&label, &font, b"Hebr", true, "\u{5e9}\u{5c1}\u{5e9}");
            out.push(if let Some(v) = value { c.asks(&[(*b"mark", v)]) } else { c });
        }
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

fn answers(name: &str) -> String {
    format!("{}/tests/data/{name}.txt", env!("CARGO_MANIFEST_DIR"))
}

/// どの例も、`hb-shape` 15.2.0 の出力（`data/joined_fonts.txt`。`write_answers_of_harfbuzz` が書く）のとおりに組む。
#[test]
fn every_case_keeps_the_answer_of_harfbuzz() {
    keeps_answers("joined_fonts", &cases());
}

/// 向きが逆の区切りも（`data/turned_fonts.txt`）。
#[test]
fn every_turned_case_keeps_the_answer_of_harfbuzz() {
    keeps_answers("turned_fonts", &turned_cases());
}

fn keeps_answers(name: &str, all: &[Case]) {
    let file = std::fs::read_to_string(answers(name)).unwrap();
    assert_eq!(file.lines().count(), all.len(), "例を変えたら、答えを書き直す");
    let mut bad = vec![];
    for (c, line) in all.iter().zip(file.lines()) {
        let ours = format!("{}\t{}", c.name, c.shape());
        if ours != line {
            bad.push(format!("{:?}\n  本家 {line}\n  うち {ours}", c.parts));
        }
    }
    assert!(bad.is_empty(), "{} 件：\n{}", bad.len(), bad.join("\n"));
}

/// 段の順の例は、どれも 1 つ目の feature が当たる（当たらなければ、段の順を見ていない）。12 になる組と、11 のままの組の両方がある。
#[test]
fn every_pair_of_stages_does_something() {
    let file = std::fs::read_to_string(answers("joined_fonts")).unwrap();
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

/// 右から左の答え `line` の、記号 `marks` のずれから、基（右の、初めの送りのある字形）のずれを引く。
fn unmoved(line: &str, marks: &[u16]) -> String {
    let mut base = 0;
    let mut out: Vec<String> = line.trim_matches(['[', ']']).split('|').map(String::from).collect();
    for g in out.iter_mut().rev().filter(|_| !marks.is_empty()) {
        let (id, x) = (g.split('=').next().unwrap().parse().unwrap(), g.split_once('@').map(|(_, r)| r));
        let x: i32 = x.map_or(0, |r| r.split(',').next().unwrap().parse().unwrap());
        if !marks.contains(&id) {
            base = if g.ends_with("+0") { base } else { x };
        } else if g.contains('@') {
            *g = g.replacen(&format!("@{x},"), &format!("@{},", x - base), 1);
        }
    }
    format!("[{}]", out.join("|"))
}

/// 箱から置く記号は、基がカーニングでずれても、右から左でも動かない（横は、同じ作りの書体の Chrome 159 の絵の墨の位置から。`hb-shape` は一緒に
/// 動かす。縦は同じ）。
#[test]
fn marks_stay_when_the_letter_is_kerned() {
    let boxes = [[100, 0, 400, 200], [100, 0, 500, 200], [0, 300, 60, 340], [0, -140, 60, -100], [0, 300, 40, 330]];
    let chars = "بل\u{64e}\u{650}\u{651}";
    let hmtx = [(0, 0), (500, 100), (600, 100), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0)];
    let hmtx = hmtx.iter().fold(Be::new(), |b, m| b.u16(m.0).i16(m.1));
    let shape = |by: i16, text: &str| {
        let kern = vec![(1, KernPairs::Sorted(vec![(1, 2, by), (2, 1, by)]))];
        let font = Spec { kern, ..Spec::default() }.tables(drawn(chars, 0, &boxes)).table(b"hmtx", hmtx.0.clone());
        Case::new("", &font, b"Arab", true, text).shape()
    };
    for (by, text, want) in [
        (0, "ب\u{64e}ل", "[2=2+600|3=0@220,-19+0|1=0+500]"),
        (200, "ب\u{64e}ل", "[2=2+700|3=0@220,-19+0|1=0@100,0+600]"),
        (200, "بل\u{64e}", "[3=1@270,-19+0|2=1+700|1=0@100,0+600]"),
        (200, "بل\u{64e}ب\u{650}", "[4=3@220,0+0|1=3+600|3=1@270,-19+0|2=1@100,0+800|1=0@100,0+600]"),
        (200, "ب\u{650}\u{64e}\u{651}ل", "[2=4+700|4=0@220,0+0|3=0@220,73+0|5=0@230,-19+0|1=0@100,0+600]"),
        (-200, "ب\u{64e}ل", "[2=2+500|3=0@220,-19+0|1=0@-100,0+400]"),
        (-200, "بل\u{64e}ب\u{650}", "[4=3@220,0+0|1=3+400|3=1@270,-19+0|2=1@-100,0+400|1=0@-100,0+400]"),
    ] {
        assert_eq!(shape(by, text), want, "{by} {text}");
    }
}

/// 例の全部を手元の `hb-shape` で組んで、答えのファイルを書く。
#[test]
#[ignore = "手で回す：hb-shape（15.2.0）が要る"]
fn write_answers_of_harfbuzz() {
    write_answers("joined_fonts", &cases());
    write_answers("turned_fonts", &turned_cases());
}

fn write_answers(name: &str, all: &[Case]) {
    let path = std::env::temp_dir().join(format!("sumie-joined-{}.ttf", std::process::id()));
    let list = |s: &str| s.chars().map(|c| format!("{:X}", u32::from(c))).collect::<Vec<_>>().join(",");
    let mut out = String::new();
    for c in all {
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
        out += &format!("{}\t{}\n", c.name, unmoved(str::from_utf8(&got.stdout).unwrap().trim_end(), c.stay));
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::write(answers(name), out).unwrap();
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
        let shaped = Case::new("", &prefixed(false), script, false, text).shape();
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
    let shape = |font: &FontBuilder| Case::new("", font, b"Syrc", true, "ܒ\u{70f}ܠܒ").shape();
    // 9 は空白の字形（描くもののない字形は、空白で出る）
    assert_eq!(shape(&font(vec![4, 5, 6], b"stch")), "[1=3+307|2=2+314|9=1+0|9=1+0|9=1+0|1=0+307]");
    assert_eq!(shape(&font(vec![4], b"stch")), "[1=3+307|2=2+314|4=1+328|1=0+307]");
    assert_eq!(shape(&letters("ܒܠ\u{70f}", 5)), "[1=3+307|2=2+314|3=1+321|1=0+307]");
    // 字の間（24 の大きさで 80）も、線の分は足さない
    let spaced = |parts| {
        let font = spaced(font(parts, b"stch"));
        Case::new("", &font, b"Syrc", true, "ܒ\u{70f}ܠܒ").sized(24).shape()
    };
    assert_eq!(spaced(vec![4, 5, 6]), "[1=3+387|2=2+394|9=1+0|9=1+0|9=1+0|1=0+387]");
    assert_eq!(spaced(vec![4]), "[1=3+387|2=2+394|4=1+408|1=0+387]");
}
