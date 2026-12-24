//! 文字のある文書と書体の集まりを、バイト列から組み立てる生成器（M5 の単位 T。ファズの対象 `text` と、種を固定した試験）。
//!
//! どんなバイト列からでも、整った SVG と、書体のファイル 1〜3 個（glyf・CFF・可変・組版の表つき・数バイト壊したもの）が 1 組できる。
//! 文字の置き場（本体・use・型紙の種類・feImage の参照先）・効果・値の文脈（倍率・%・言語）を混ぜる。

use std::fmt::Write as _;

use crate::chacha::ChaCha;
use crate::font_gen::item::char_font;
use crate::font_gen::join::joined;
use crate::font_gen::ot::random;
use crate::font_gen::outline_seeds::{PROGRAMS, glyf_shapes};
use crate::font_gen::var::{Tuple, glyph_variations, gvar};
use crate::font_gen::{FontBuilder, aat, fvar, glyph::Cff};

/// 1 組：書体のファイル・代わりの並び（いつもの並びと、日本語の並び）・文書。
#[derive(Debug, Clone, Default)]
pub struct TextCase {
    pub files: Vec<Vec<u8>>,
    pub fallback: Vec<&'static str>,
    pub japanese: Vec<&'static str>,
    pub svg: Vec<u8>,
}

/// 入力のバイトを前から読む（尽きたら 0）。
struct Dice<'a>(&'a [u8]);

impl Dice<'_> {
    fn byte(&mut self) -> u8 {
        let (&b, rest) = self.0.split_first().unwrap_or((&0, &[]));
        self.0 = rest;
        b
    }

    fn below(&mut self, n: usize) -> usize {
        usize::from(self.byte()) % n
    }

    /// `n` 回に 1 回ほど真（尽きたら偽）。
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == n - 1
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }

    fn rng(&mut self) -> ChaCha {
        ChaCha::from_u64(u64::from(self.byte()) << 8 | u64::from(self.byte()))
    }
}

const FAMILIES: [&str; 4] = ["Alpha", "Beta", "Gamma", "Nowhere"];

/// 書体が持つ字。組版の表の乱数は、頭の 24 の字形だけを使う。
const HELD: &str = "ABCDEFGabcdefg i.é\u{301}漢字かな「」、\u{200d}\u{ad}\u{1f600}クス";

/// つなぎの段を通る字（左から右のつながる文字と、強い字のない、右から左の文字の種類の数字と記号）。持つ書体では [`HELD`] の前に置く。
const JOINING: &str = "ᠠᠡᠨ\u{180b}\u{180e}ꡀꡁꡂ\u{6f1}\u{6f2}\u{2044}\u{64b}\u{7eb}";

/// [`JOINING`] の字の文。
const JOINED: [&str; 14] = [
    "ᠠ",
    "ᠠᠡᠨ",
    "ᠨ\u{180b}ᠠ",
    "ᠠ\u{180e}",
    "\u{180b}",
    "ᠠ\u{200d}",
    "\u{200c}ᠡ",
    "ꡀꡁꡂ",
    "ꡂ",
    "\u{6f1}\u{6f2}",
    "\u{6f1}\u{2044}\u{6f2}",
    "\u{64b}\u{64b}",
    "\u{7eb}",
    "ᠠꡀ",
];

/// 文に出す字と、書体のない字。
const WORDS: [&str; 22] = [
    "ij",
    "άυλος ή\u{301}",
    "Ab",
    "cafe\u{301}",
    " ",
    "  ",
    "\n\t",
    "漢字",
    "「かな」、",
    "ABA",
    "i",
    "\u{ad}",
    "\u{200d}\u{1f600}",
    "Z",
    "\u{e123}",
    "&#160;",
    "e\u{301}\u{301}",
    "\u{e0061}",
    "g",
    ".",
    "漢\u{e0100}",
    "<!-- -->",
];

fn face(d: &mut Dice<'_>) -> Vec<u8> {
    let family = d.pick(&FAMILIES[..3]);
    let (style, weight) = d.pick(&[("Regular", 400), ("Regular", 400), ("Bold", 700), ("Italic", 400), ("Light", 300)]);
    let shape = d.byte();
    let held: String = match shape & 3 {
        0 => HELD.chars().take(24).collect(),
        1 => HELD.chars().rev().collect(),
        2 => JOINING.chars().chain(HELD.chars()).collect(),
        _ => HELD.to_string(),
    };
    let glyphs = held.chars().count() + 4;
    let mut font = char_font(family, style, weight, &held);
    font = match shape >> 2 & 7 {
        0 => font,
        1 => {
            let programs: Vec<&str> = (0..glyphs).map(|k| PROGRAMS[(k + 1) % PROGRAMS.len()]).collect();
            font.with_cff(&Cff::new(&programs))
        }
        kind => {
            let shapes = glyf_shapes();
            let step = usize::from(shape >> 5) + 1;
            let list: Vec<Vec<u8>> = (0..glyphs).map(|k| shapes[k * step % shapes.len()].1.clone()).collect();
            let font = font.with_glyf(&list, true);
            if kind < 5 { font } else { varied(font, d, glyphs) }
        }
    };
    let mut rng = d.rng();
    font = match d.below(6) {
        3 | 4 if shape & 3 == 2 => {
            let marks: Vec<u16> = (1..)
                .zip(held.chars())
                .filter(|h| "\u{180b}\u{64b}\u{7eb}\u{301}".contains(h.1))
                .map(|h| h.0)
                .collect();
            let tag = d.pick(&[*b"mong", *b"mong", *b"phag", *b"arab"]);
            joined(&mut rng, u16::try_from(glyphs).expect("少ない"), &marks, tag).tables(font)
        }
        0 => font.table(b"morx", aat::random_morx(&mut rng)),
        1 => font.table(b"kerx", aat::random_kerx(&mut rng)).table(b"trak", aat::random_trak(&mut rng)),
        2 => {
            let want = random::Want { gsub: &[1, 2, 3, 4, 5, 6], gpos: &[1, 2, 4, 6], ..random::ALL };
            random::spec(&mut rng, &want).tables(font)
        }
        _ => font,
    };
    if d.one_in(8) {
        // 1 em の単位数
        font = font.patch(b"head", 18, &d.pick(&[16u16, 2048, 16_384, 0]).to_be_bytes());
    }
    let mut file = font.build();
    if d.one_in(5) {
        for _ in 0..=d.below(4) {
            let at = (usize::from(d.byte()) << 8 | usize::from(d.byte())) % file.len();
            file[at] = d.byte();
        }
    }
    file
}

/// 太さと傾きの軸を足す（字形ごとに、点を 1〜2 つ動かす）。
fn varied(font: FontBuilder, d: &mut Dice<'_>, glyphs: usize) -> FontBuilder {
    let one = 1 << 16;
    let second = d.pick(&[*b"slnt", *b"wdth", *b"opsz", *b"ital"]);
    let axes = [(*b"wght", [100 * one, 400 * one, 900 * one]), (second, [-20 * one, 0, 100 * one])];
    let (dx, dy) = (i16::from(d.byte()) - 128, i16::from(d.byte()) - 128);
    let data: Vec<Vec<u8>> = (0..glyphs)
        .map(|k| {
            let moves = [(0, dx, dy), (1 + (k % 5) as u16, dy, dx)];
            glyph_variations(None, &[Tuple::some(&[1 << 14, 0], &moves), Tuple::some(&[0, 1 << 14], &moves[..1])])
        })
        .collect();
    font.table(b"fvar", fvar(&axes, &[])).table(b"gvar", gvar(2, &[], &data, true))
}

/// 文字の置き場（前に置くもの・後ろに置くもの。`#` は文書の中の番号）。
const PLACES: [(&str, &str); 14] = [
    ("", ""),
    ("<g opacity='.5' transform='rotate(20)' font-weight='bold'>", "</g>"),
    ("<g id='u#'>", "</g><use href='#u#' y='30' font-size='17' xml:lang='ja'/><use href='#u#' font-family='Beta'/>"),
    ("<symbol id='s#' viewBox='0 0 100 100'>", "</symbol><use href='#s#' width='60' height='40' font-style='italic'/>"),
    ("<svg x='5' width='50%' height='40' viewBox='0 0 90 90'>", "</svg>"),
    ("<clipPath id='c#'>", "</clipPath><rect width='90' height='90' clip-path='url(#c#)'/>"),
    (
        "<mask id='m#' maskContentUnits='objectBoundingBox'><g transform='scale(.01)'>",
        "</g></mask><rect width='90' height='50' mask='url(#m#)'/>",
    ),
    (
        "<pattern id='p#' width='.5' height='.5' viewBox='0 0 90 90'>",
        "</pattern><rect width='90' height='90' fill='url(#p#)'/><text font-size='20' y='60' fill='url(#p#)'>Ab</text>",
    ),
    (
        "<marker id='k#' orient='auto' viewBox='0 0 40 40' markerWidth='9' markerHeight='7'>",
        "</marker><path d='M9 9H70L80 60' marker-start='url(#k#)' marker-mid='url(#k#)' marker-end='url(#k#)'/>",
    ),
    (
        "<g id='i#'>",
        "</g><filter id='f#'><feImage href='#i#'/></filter><rect width='90' height='90' filter='url(#f#)'/>",
    ),
    ("<defs>", "</defs>"),
    ("<switch><g systemLanguage='xx'><text>no</text></g><g>", "</g></switch>"),
    ("<g transform='scale(1e-9)'>", "</g>"),
    ("<g stroke='red' style='clip-path:inset(0) stroke-box'>", "<rect width='5' height='5'/></g>"),
];

/// 参照される効果。
const DEFS: &str = "<defs><clipPath id='ec' clipPathUnits='objectBoundingBox'><rect width='.6' height='.6'/></clipPath>\
<clipPath id='et'><text y='20'>AbA</text></clipPath><mask id='em'><rect width='70' height='90' fill='#fff'/></mask>\
<filter id='eb'><feGaussianBlur stdDeviation='2'/></filter><filter id='el'><feDiffuseLighting><fePointLight x='50' y='20' z='30'/>\
</feDiffuseLighting></filter><linearGradient id='eg'><stop stop-color='red'/><stop offset='1' stop-color='#00f'/></linearGradient>\
<pattern id='ep' width='.1' height='.2'><rect width='4' height='4' fill='#808'/></pattern></defs>";

/// 属性の候補（文字の要素に付ける）。
const ATTRIBUTES: [&str; 61] = [
    "font-family='Alpha'",
    "font-family='Beta, Gamma'",
    "font-family='Nowhere, serif'",
    "font-family='Gamma'",
    "font-size='20'",
    "font-size='150%'",
    "font-size='0'",
    "font-size='1e-7'",
    "font-size='30000'",
    "font-size='1e30'",
    "font-size='33.3'",
    "font-weight='bold'",
    "font-weight='650'",
    "font-style='italic'",
    "font-style='oblique'",
    "style='font-variation-settings:\"wght\" 750,\"slnt\" -9'",
    "style='font-optical-sizing:none;font-synthesis:none'",
    "style='font-feature-settings:\"test\" 1,\"liga\" 0'",
    "font-variant='small-caps'",
    "x='10'",
    "x='10 30 20% 50'",
    "y='40 60'",
    "y='1em'",
    "dx='3 -2 4'",
    "dy='-5 5'",
    "dy='1e20'",
    "rotate='30'",
    "rotate='0 45 90 -10'",
    "textLength='60'",
    "textLength='60' lengthAdjust='spacingAndGlyphs'",
    "textLength='0' lengthAdjust='spacingAndGlyphs'",
    "textLength='1e9' lengthAdjust='spacingAndGlyphs'",
    "letter-spacing='2'",
    "letter-spacing='-9'",
    "word-spacing='7'",
    "text-anchor='middle'",
    "text-anchor='end'",
    "xml:lang='ja'",
    "xml:lang='zh-Hant'",
    "xml:space='preserve'",
    "xml:lang='el'",
    "xml:lang='nl'",
    "style='text-transform:uppercase'",
    "style='text-transform:capitalize'",
    "style='white-space:pre-line'",
    "visibility='hidden'",
    "display='none'",
    "fill='none'",
    "fill='url(#eg)'",
    "fill='url(#ep)' stroke='#070'",
    "stroke='url(#eg)' stroke-width='3'",
    "stroke='red' stroke-width='5%' stroke-dasharray='4 2'",
    "stroke='red' stroke-width='1e308' stroke-dasharray='1e308 1' stroke-dashoffset='1e308' vector-effect='non-scaling-stroke'",
    "fill='url(#\\65\\67\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20\\20) red'",
    "opacity='.4'",
    "clip-path='url(#ec)'",
    "clip-path='url(#et)'",
    "mask='url(#em)'",
    "filter='url(#eb)'",
    "filter='url(#el)'",
    "style='mix-blend-mode:multiply;isolation:isolate'",
];

/// まだ描かない機能（M6。まれにしか出さない：木ができる割合を保つ）。
const LATER: [&str; 4] =
    ["baseline-shift='super'", "dominant-baseline='hanging'", "text-decoration='underline'", "direction='rtl'"];

/// 群の変形。
const TRANSFORMS: [&str; 9] = [
    "scale(3)",
    "scale(.31 2)",
    "rotate(33) skewX(20)",
    "matrix(1 1 1 1 0 0)",
    "scale(1e6)",
    "scale(-1 1)",
    "translate(9 9)",
    "scale(0)",
    "scale(1e308 1)",
];

/// 重ならない属性を `most` 個まで書く。
fn attributes(d: &mut Dice<'_>, most: usize, out: &mut String) {
    let mut used: Vec<&str> = Vec::new();
    for _ in 0..d.below(most + 1) {
        let one = if d.one_in(120) { d.pick(&LATER) } else { d.pick(&ATTRIBUTES) };
        let names =
            |s: &'static str| s.split(['=', ' ']).filter(|n| !n.contains('\'') && n.chars().any(char::is_alphabetic));
        if names(one).any(|n| used.contains(&n)) {
            continue;
        }
        used.extend(names(one));
        let _ = write!(out, " {one}");
    }
}

/// `text` 1 つ。
fn text(d: &mut Dice<'_>, out: &mut String) {
    out.push_str("<text y='20'");
    let mut own = String::new();
    attributes(d, 4, &mut own);
    if own.contains(" y=") {
        out.truncate(out.len() - " y='20'".len());
    }
    out.push_str(&own);
    out.push('>');
    let mut open: Vec<&str> = Vec::new();
    for _ in 0..1 + d.below(14) {
        match d.below(5) {
            0 if open.len() < 6 => {
                let name = if d.one_in(60) { "textPath" } else { d.pick(&["tspan", "tspan", "tspan", "a", "tref"]) };
                let _ = write!(out, "<{name}");
                attributes(d, 3, out);
                out.push('>');
                open.push(name);
            }
            1 if !open.is_empty() => {
                let _ = write!(out, "</{}>", open.pop().unwrap_or(""));
            }
            _ if d.one_in(6) => out.push_str(d.pick(&JOINED)),
            _ => out.push_str(d.pick(&WORDS)),
        }
    }
    while let Some(name) = open.pop() {
        let _ = write!(out, "</{name}>");
    }
    out.push_str("</text>");
}

/// `data` から、書体の集まりと文書を作る。
pub fn text_case(data: &[u8]) -> TextCase {
    let mut d = Dice(data);
    let files = (0..1 + d.below(3)).map(|_| face(&mut d)).collect();
    let fallback = (0..d.below(3)).map(|_| d.pick(&FAMILIES)).collect();
    let japanese = (0..d.below(2)).map(|_| d.pick(&FAMILIES)).collect();
    let size =
        d.pick(&["width='90' height='90'", "viewBox='0 0 90 90'", "", "width='40%' height='1e3' viewBox='0 0 9 9'"]);
    let mut out = format!("<svg xmlns='http://www.w3.org/2000/svg' {size} font-family='Alpha'>{DEFS}");
    for k in 0..1 + d.below(4) {
        let (before, after) = d.pick(&PLACES);
        out.push_str(&before.replace('#', &k.to_string()));
        let moved = d.one_in(3);
        if moved {
            let _ = write!(out, "<g transform='{}'>", d.pick(&TRANSFORMS));
        }
        for _ in 0..1 + d.below(2) {
            text(&mut d, &mut out);
        }
        if moved {
            out.push_str("</g>");
        }
        // 参照は「#名前」と番号
        out.push_str(
            &after.replace("='#", "='\u{1}").replace("(#", "(\u{1}").replace('#', &k.to_string()).replace('\u{1}', "#"),
        );
    }
    out.push_str("</svg>");
    TextCase { files, fallback, japanese, svg: out.into_bytes() }
}

/// ファズの対象 `text` の種。
pub fn text_seeds() -> Vec<(String, Vec<u8>)> {
    let mut rng = ChaCha::from_u64(0x5eed_07e1);
    (0..24).map(|k| (format!("case-{k:02}"), (0..60 + 12 * k).map(|_| rng.next_u32() as u8).collect())).collect()
}

/// ファズの対象 `text_render` の種：頭の 4 バイト（倍率と範囲）と、[`text_case`] に渡すバイト。
pub fn render_seeds() -> Vec<(String, Vec<u8>)> {
    let mut rng = ChaCha::from_u64(0x5eed_9001);
    (0..24)
        .map(|k| {
            let data = (0..64 + 12 * k).map(|_| rng.next_u32() as u8);
            (format!("case-{k:02}"), data.collect())
        })
        .collect()
}
