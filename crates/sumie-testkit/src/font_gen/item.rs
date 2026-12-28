//! 組版の区切りと正規化（M5 の単位 H）の、試験の書体と試しの組。

use super::{
    Dice, FontBuilder, Os2, SelectSlope, Selector, cmap, cmap12, cmap14, english, fvar, name, os2, post, sbix,
};

/// 字 `chars` だけを持つ書体。字形の番号は並びの順に 1 から、送りは字形ごとに違う（1 em は 1,000）。
pub fn char_font(family: &str, style: &str, weight: u16, chars: &str) -> FontBuilder {
    char_font_with(family, style, weight, chars, Os2::default().selection, vec![])
}

/// [`char_font`] に、OS/2 の印と、`cmap` のほかの副表（前に置く）を足したもの。
pub fn char_font_with(
    family: &str,
    style: &str,
    weight: u16,
    chars: &str,
    selection: u16,
    mut tables: Vec<(u16, u16, Vec<u8>)>,
) -> FontBuilder {
    let mut all: Vec<[u32; 3]> = (1..).zip(chars.chars()).map(|(g, c)| [u32::from(c), u32::from(c), g]).collect();
    let metrics: Vec<(u16, i16)> = (0u16..).take(all.len() + 4).map(|g| (300 + 7 * (g % 100), 0)).collect();
    all.sort_unstable();
    tables.push((3, 10, cmap12(12, &all)));
    let postscript = format!("{}-{style}", family.replace(' ', ""));
    FontBuilder::new(1000, &metrics)
        .with_empty_outlines()
        .table(b"cmap", cmap(&tables))
        .table(b"name", name(&[english(1, family), english(2, style), english(6, &postscript)]))
        .table(b"OS/2", os2(&Os2 { weight, selection, x_height: 500, cap_height: 700, ..Os2::default() }))
        .table(b"post", post(0))
}

/// 組版の区切りの試しの組（ファズの対象 `shape_item` と、種つきの試験）。
#[derive(Debug, Clone, Default)]
pub struct ItemCase {
    pub files: Vec<Vec<u8>>,
    /// いつもの代わりの並びと、言語ごとの 4 本（日本語・簡体・繁体・韓国語）
    pub fallback: Vec<&'static str>,
    pub languages: [Vec<&'static str>; 4],
    pub spans: Vec<ItemCaseSpan>,
}

/// `font-feature-settings` の並び。
type Features = &'static [([u8; 4], u32)];

/// 約物の詰めに効く値の組（`text-spacing-trim` の番号・feature・`proportional-width` か）。
const ITEM_TRIMS: [(u8, Features, bool); 15] = [
    (0, &[], false),
    (1, &[], false),
    (2, &[], false),
    (0, &[], false),
    (1, &[(*b"palt", 1)], false),
    (2, &[], false),
    (0, &[(*b"palt", 1)], false),
    (0, &[(*b"palt", 1), (*b"halt", 0)], false),
    (2, &[(*b"kern", 1), (*b"palt", 0)], false),
    (0, &[], false),
    (0, &[(*b"palt", 1), (*b"kern", 1), (*b"palt", 0)], false),
    (2, &[(*b"valt", 0), (*b"valt", 3)], false),
    (0, &[(*b"pwid", 0)], true),
    (0, &[(*b"chws", 1), (*b"fwid", 1)], false),
    (2, &[(*b"twid", 1)], false),
];

/// `font-variation-settings` の並び。
type Axes = &'static [([u8; 4], f64)];

/// `letter-spacing` と軸の組。軸の順・重なり・負の 0 だけの違いは、同じ値。
const ITEM_SPACINGS: [(f64, Axes); 12] = [
    (0.0, &[]),
    (0.0, &[]),
    (-0.0, &[]),
    (1.5, &[]),
    (0.0, &[(*b"wght", 700.0)]),
    (0.0, &[(*b"wght", 700.0), (*b"slnt", -0.0)]),
    (-0.0, &[(*b"slnt", 0.0), (*b"wght", 700.0)]),
    (1.5, &[]),
    (0.0, &[(*b"wght", 300.0), (*b"wght", 700.0)]),
    (0.0, &[(*b"wght", 700.0), (*b"wght", 300.0)]),
    (-0.0, &[(*b"XXXX", 0.1)]),
    (1.5, &[(*b"XXXX", 0.100_000_000_1)]),
];

/// 値の組 1 つと、その字。
#[derive(Debug, Clone)]
pub struct ItemCaseSpan {
    pub families: Vec<(&'static str, bool)>,
    pub weight: f64,
    pub slope: SelectSlope,
    pub language: &'static str,
    /// `font-variant-caps` と `text-spacing-trim` の番号・`letter-spacing`
    pub caps: u8,
    pub trim: u8,
    /// `font-feature-settings`（名前と値）と、`font-variant-east-asian: proportional-width` か
    pub features: Features,
    pub proportional: bool,
    pub spacing: f64,
    /// `font-variation-settings`（名前と値）
    pub axes: Axes,
    pub synthesis: [bool; 3],
    pub text: Vec<char>,
    /// `x` か `y` の付いた字と、倍率が 1 でない文字の節の頭の字
    pub placed: Vec<u32>,
    pub apart: Vec<u32>,
    /// 段の偶奇が前の字と替わる字と、`unicode-bidi` の付いた要素の境の字（つながりの形も切れるか）
    pub turned: Vec<u32>,
    pub seams: Vec<(u32, bool)>,
}

impl ItemCaseSpan {
    /// `font-stretch`（約物の詰めの値といっしょに替える）。
    pub fn stretch(&self) -> f64 {
        [100.0, 75.0, 125.0][usize::from(self.trim % 3)]
    }
}

/// 文に出す字（[`item_case`]）。並びは、近くの番号が 1 つのまとまりや対になりやすいように置く。
#[rustfmt::skip]
const ITEM_CHARS: [char; 208] = [
    // ラテン・ギリシャ・キリル文字と記号
    'A', 'e', '\u{301}', '\u{323}', '\u{302}', '\u{308}', '\u{e9}', '\u{1ec7}', '\u{1eb9}', 'ß', 'ﬁ', 'i', 'ı', 'я', '\u{483}', 'α',
    'ή', 'ά', 'υ', 'ϊ', 'ΐ', 'ᾳ', 'ς', '\u{342}', '\u{345}', '\u{344}', '\u{313}', '\u{307}', 'Ή', '1', '2', '.',
    // 空白・見えない字・制御文字
    ' ', ' ', '\u{a0}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2007}', '\u{2008}', '\u{200a}', '\u{202f}', '\u{3000}',
    '\u{2010}', '\u{2011}', '-', '\u{200b}', '\u{200d}', '\u{200c}', '\u{ad}', '\u{34f}', '\n', '\u{7f}', '\u{85}', '\u{2028}',
    '\u{115f}', '\u{3164}', '\u{fe00}', '\u{fe0e}', '\u{fe0f}', '\u{e0100}', '\u{e0101}', '\u{180b}',
    // 括弧と約物（終わりの 2 つは、前置きの字）
    '(', ')', '[', ']', '{', '}', '「', '」', '『', '』', '（', '）', '［', '］', '【', '】',
    '〈', '〉', '\u{2329}', '\u{232a}', '｟', '｠', '〚', '〛', '、', '。', '，', '．', '：', '；', '・', '·',
    '“', '”', '‘', '’', '〝', '〟', '…', '—', '«', '»', '！', '？', '⦅', '⦆', '\u{600}', '\u{6dd}',
    // 漢字・かな・注音・彝文字とハングル
    '漢', '字', '\u{f900}', '々', '〆', '㍻', 'か', 'が', '\u{3099}', 'ー', 'ア', 'ｱ', '､', 'ㄅ', 'ꀀ', '\u{302a}',
    '\u{1112}', '\u{1161}', '\u{11ab}', '하', '한', '\u{302e}', '\u{1100}', '\u{119e}', '가', '각', '\u{11a8}', '㈀', '\u{a960}', '\u{d7b0}', 'ㅎ', '\u{d7a3}',
    '가', '\u{302e}', '=', '\u{338}', '≠', '\u{25cc}', '\u{302f}', '\u{1112}',
    // ほかの文字：並べ替えの要るもの・右から左・つながるもの・タイ文字・前置きの字（U+0D4E・070F・110BD）
    'ก', '\u{e48}', 'ป', '\u{e31}', 'क', '\u{93f}', '\u{94d}', '\u{951}', '।', 'க', '\u{bc6}', 'ས', 'ש', '\u{5b0}', 'ب', '\u{64b}',
    '،', 'ᠠ', 'ꡀ', 'Ꭰ', 'Ⲁ', '\u{70f}', '\u{d4e}', '\u{1cd0}', '\u{20f0}', '\u{485}', '𐀀', '\u{110bd}', '\u{16fe4}', '\u{1d165}', '\u{e000}', '\u{378}',
    // タイ文字と、古い書体の私用領域の形
    'ฐ', '\u{e38}', '\u{f700}', '\u{f705}', '\u{f70a}', '\u{f713}', '\u{f718}', '\u{f88b}',
    // 絵文字
    '☺', '⌚', '\u{1f469}', '\u{1f3fb}', '\u{1f1ef}', '\u{1f1f5}', '\u{20e3}', '©', '€', '☃', '\u{fffc}', '\u{212b}', '\u{30a}', '\u{e0020}', '\u{e007f}', '\u{10ffff}',
];

/// 書体の家の名前と、当たらない名前。
const ITEM_NAMES: [&str; 6] = ["Alpha", "Beta", "Gamma", "Alpha", "serif", "Nowhere"];

/// 試しの書体 1 つと、字形の数。
fn item_face(d: &mut Dice<'_>, more: &str) -> (FontBuilder, String, usize) {
    let family = d.pick(&["Alpha", "Beta", "Alpha", "Gamma"]);
    let (style, weight) = d.pick(&[("Regular", 400), ("Regular", 400), ("Bold", 700), ("Light", 300)]);
    let shape = d.byte();
    // 字の候補を 8 つずつ、持つ・持たない・ばらばらに決める
    let mut held = String::new();
    for group in ITEM_CHARS.chunks(8) {
        let kind = d.byte();
        let mask = match kind & 3 {
            0 => 0,
            1 => 0xff,
            _ => d.byte(),
        };
        for (k, &c) in group.iter().enumerate() {
            if mask >> k & 1 != 0 && !held.contains(c) {
                held.push(c);
            }
        }
    }
    for chars in more.chars().collect::<Vec<_>>().chunks(8) {
        let mask = d.byte() | d.byte();
        held.extend(
            chars
                .iter()
                .enumerate()
                .filter(|(k, c)| mask >> k & 1 != 0 && !held.contains(**c))
                .map(|(_, c)| *c)
                .collect::<Vec<_>>(),
        );
    }
    // 小型の大文字のために、大文字も持つ書体と、大文字だけを持つ書体
    if shape >> 6 >= 2 {
        let lower: Vec<char> = held.chars().filter(|c| c.is_lowercase()).collect();
        for c in lower.iter().flat_map(|c| c.to_uppercase()) {
            if !held.contains(c) {
                held.push(c);
            }
        }
        if shape >> 6 == 3 {
            held.retain(|c| !lower.contains(&c));
        }
    }
    let selection = if shape & 7 == 0 { 0x01 } else { 0x40 };
    let tables = match shape >> 3 & 7 {
        0 | 1 => vec![(
            0,
            5,
            cmap14(&[
                Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0x31, 2), (0x6f22, 3)] },
                Selector { selector: 0xfe0f, defaults: vec![(0x263a, 0)], glyphs: vec![] },
                Selector { selector: 0xe0100, defaults: vec![(0x6f22, 0)], glyphs: vec![(0xe9, 1), (0x5b57, 2)] },
            ]),
        )],
        _ => vec![],
    };
    let font = char_font_with(family, style, weight, &held, selection, tables);
    // 細い書体は、幅も狭い
    let font = match style {
        "Light" => font.table(
            b"OS/2",
            os2(&Os2 { weight, selection, width: 3, x_height: 500, cap_height: 700, ..Os2::default() }),
        ),
        _ => font,
    };
    let one = 1 << 16;
    let font = match shape >> 6 {
        0 => font.table(b"sbix", sbix(u16::try_from(held.chars().count() + 4).expect("少ない"), &[vec![2, 5]])),
        // `ital` の軸は、`italic` のときだけ使う（正の角度の `oblique` では使わない）
        1 if shape & 4 != 0 => {
            font.table(b"fvar", fvar(&[(*b"wght", [300 * one, 400 * one, 500 * one]), (*b"ital", [0, 0, one])], &[]))
        }
        1 => font
            .table(b"fvar", fvar(&[(*b"wght", [100 * one, 400 * one, 900 * one]), (*b"slnt", [-10 * one, 0, 0])], &[])),
        _ => font,
    };
    let glyphs = held.chars().count() + 4;
    (font, held, glyphs)
}

/// `data` から、書体の集まり・代わりの並び・文を作る（どんなバイト列でも作れる）。
pub fn item_case(data: &[u8]) -> ItemCase {
    item_case_with(data, "", &mut |_, font, _, _| font.build()).0
}

/// [`item_case`] の、書体をファイルにする所を替えたもの（渡すのは、書体の持つ字〔字形 1 から〕と、字形の数）。書体は `more` の字も持つことがある。使い残したバイトも返す。
pub(super) fn item_case_with<'x>(
    data: &'x [u8],
    more: &str,
    build: &mut dyn FnMut(&mut Dice<'x>, FontBuilder, &str, usize) -> Vec<u8>,
) -> (ItemCase, &'x [u8]) {
    let mut d = Dice(data);
    let mut case = ItemCase::default();
    for _ in 0..d.below(5) {
        let (font, held, glyphs) = item_face(&mut d, more);
        case.files.push(build(&mut d, font, &held, glyphs));
    }
    let list = |d: &mut Dice<'_>| -> Vec<&'static str> { (0..d.below(3)).map(|_| d.pick(&ITEM_NAMES)).collect() };
    case.fallback = list(&mut d);
    for l in &mut case.languages {
        *l = list(&mut d);
    }
    for _ in 0..d.below(6) + 1 {
        // 多くは、前の値の組の 1 か所だけを変える
        let change = d.below(12);
        let mut s = case.spans.last().cloned().unwrap_or_else(|| ItemCaseSpan {
            families: vec![],
            weight: 400.0,
            slope: SelectSlope::Normal,
            language: "",
            caps: 0,
            trim: 0,
            features: &[],
            proportional: false,
            spacing: 0.0,
            axes: &[],
            synthesis: [true; 3],
            text: vec![],
            placed: vec![],
            apart: vec![],
            turned: vec![],
            seams: vec![],
        });
        let all = change == 0 || case.spans.is_empty();
        if all || change == 1 {
            s.families = (0..d.below(4)).map(|_| (d.pick(&ITEM_NAMES), false)).collect();
        }
        if all || change == 2 {
            // 500.00001 は、f32 では 500 と同じ
            s.weight = d.pick(&[400.0, 400.0, 500.0, 500.000_01, 501.0, 700.0, 900.0, 100.0]);
        }
        if all || change == 3 {
            let (up, italic, oblique) = (SelectSlope::Normal, SelectSlope::Italic, SelectSlope::Oblique);
            // 1e-60 は、f32 では 0 と同じ
            s.slope = d.pick(&[up, up, italic, oblique(0.0), oblique(1e-60), oblique(14.0), oblique(-14.0)]);
        }
        if all || change == 4 {
            s.language = d.pick(&["", "", "el", "EL-gr", "ja", "tr", "ell", "zh-Hant", "ko", "lt"]);
        }
        if all || change == 5 {
            s.caps = d.pick(&[0, 0, 0, 1, 2, 3, 4, 5, 6]);
        }
        if all || change == 6 {
            (s.trim, s.features, s.proportional) = d.pick(&ITEM_TRIMS);
        }
        if all || change == 7 {
            (s.spacing, s.axes) = d.pick(&ITEM_SPACINGS);
        }
        if all || change == 8 {
            let bits = d.byte();
            s.synthesis = [bits & 1 == 0, bits & 2 == 0, bits & 12 != 12];
        }
        // 字は、今いる所のまわりから選ぶ（ときどき跳ぶ）
        (s.text, s.placed, s.apart, s.turned, s.seams) = (vec![], vec![], vec![], vec![], vec![]);
        let mut at = d.below(ITEM_CHARS.len());
        for k in 0..u32::try_from(d.below(24)).expect("少ない") {
            let b = usize::from(d.byte());
            at = if b & 3 == 0 { b * 26 / 32 } else { (at & !7) + (b >> 2 & 7) };
            s.text.push(ITEM_CHARS[at % ITEM_CHARS.len()]);
            match b {
                0xf4.. => s.placed.push(k),
                0xec..=0xf3 => s.apart.push(k),
                0xe4..=0xeb => s.seams.push((k, b & 1 != 0)),
                0xd8..=0xe3 => s.turned.push(k),
                _ => {}
            }
        }
        case.spans.push(s);
    }
    (case, d.0)
}

/// ファズの対象 `shape_item` の種。
pub fn item_seeds() -> Vec<(String, Vec<u8>)> {
    let mut rng = crate::chacha::ChaCha::from_u64(0x5eed_0a10);
    (0..24).map(|k| (format!("case-{k:02}"), (0..80 + 16 * k).map(|_| rng.next_u32() as u8).collect())).collect()
}
