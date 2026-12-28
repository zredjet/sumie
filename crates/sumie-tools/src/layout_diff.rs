//! `layout-diff`：字の位置（M5 の単位 L。割り当て・並べ方・`text-anchor`・`textLength`）を、本物の組みを通して Chrome の DOM と照らす。
//!
//! 種つきの乱数の文を SVG で書き、Chrome にはそのまま、sumie には同じ SVG を読ませて（[`read_texts`]）、組版から並べ方まで通し、字ごとの始めと終わりを
//! 比べる。文は 3 種類：
//!
//! - 位置の指定の細目（[`sample`]）：位置の並び・入れ子・字の間・語の間・寄せ・`textLength`・変形・結合の記号・合字・頭と終わりの空白・空白を残す
//!   書き方。違いの元を並べ方に絞るため、カーニング・合字・約物の詰めを CSS で切る（一部の文では、M+ の `f` の合字を残す）
//! - 文字の節の境で組みが切れるか（[`seam_sample`]）：カーニングの効く 2 字の文
//! - 本物の組み（[`shaped_sample`]）：書体の並びと言葉（[`crate::layout_voices`]）に、組みに効く宣言・言語と、位置の指定を混ぜる
//!
//! 書体は `tests/fonts/`（Chrome には `@font-face` で埋め込む）で、`--fonts system` なら macOS のシステムの書体（手元だけ。3 つ目の文と、`trak` を
//! ねらう文（[`track_line`]）だけ）。
//! `--svg` は、書いてある SVG の `text` を同じように照らす。
//!
//! 比べ方：DOM は、字の始めを 1/64 px の下へ、終わりを上へ丸めて返すので、同じ丸めをしてから比べる。残りの差が [`NEAR`] を超えたら、
//! 分かっている理由（[`Reason`]）があるかを見て、なければ誤りにする。理由つきの差が画面で 1 px 以上なら、理由の元を抜いた文を測り直して
//! （[`retest`]）、ほかの違いが隠れていないことを確かめ、確かめられなければ誤りにする。乱数の文では、理由つきの文がふだんより多すぎても誤りにする
//! （[`USUAL`]）。[`ENOUGH`] 文からは、よく似た丸めの間違い方を見分けられる文が 1 つもないときも。DOM に出ない値（倍率・字の大きさ・かけらの幅・
//! 字形の原点）は、決めた式と、DOM と比べた送りの箱に合うかを見る（[`uneven`]）。合成と、まとまりの中の 2 つ目からの字形の原点は、`--ink` の絵
//! （[`ink`]）で見る。
//!
//! `font-size-adjust` の `from-font` などを子の要素が受け継ぐ形は、要素ごとに解き直すので、Chrome と違う（受け継ぎは、読む側の仕事）。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use resvg::usvg::roxmltree::{Attribute, Document, NS_XML_URI, Node};
use sumie::fuzzing::{TextCell, font_face_info, font_names, unicode_clusters, unicode_describe};
use sumie::{FontKey, FontLimits, FontSet, FontSource, GenericFamilies, StyleDefaults};
use sumie_testkit::chacha::ChaCha;

use crate::chrome_dom::{DomChar, DomFont, DomText, FRESH, in_turn, measure};
use crate::corpus::{arg, check_args, num_arg, workspace_root};
use crate::inject::WebFace;
use crate::layout_flow::{Span, Walked, lay_text, read_texts};
use crate::layout_voices::{EMBEDDED, EMBEDDED_TURNED, SYSTEM, SYSTEM_TURNED, Voice, declaration, language, line};
use crate::oracle::{Chrome, SYSTEM_FONT_DIRS, font_files};
use fit::Fit;

mod fit;
mod ink;
mod retest;
#[cfg(test)]
mod tests;

use retest::{Dug, Next, Retry, WIDE, dig, replaced, step, unlisted};

/// 合ったとみなす差（ユーザー単位か画面の px の大きい方で、DOM の丸めを除いたもの）。
const NEAR: f64 = 0.004;
/// 1 つの文書に入れる文の数。
const PER: usize = 60;
/// 位置の指定を照らす文の書体。半角カナを持つのは M+ だけ。
const FACES: [&str; 4] = ["Noto Sans", "Noto Mono", "Mplus 1p", "Source Sans Pro"];

/// 書体の集まりと、総称・代わりの書体の割り当て。
struct Fonts {
    set: FontSet,
    style: StyleDefaults<'static>,
    /// 書体ごとの PostScript の名前（小文字）
    names: Vec<String>,
    /// 書体ごとの、`kern` か `kerx` の表を持つか
    paired: Vec<bool>,
    /// 埋め込む書体ごとの性質（システムの書体では空）
    kinds: Vec<Kind>,
    /// 埋め込む書体：家の名前・ふつうの太さの立体か・`@font-face`
    web: Vec<(String, bool, String)>,
}

/// 埋め込む書体の性質：家の名前と、色の表（`COLR`）・`opsz` の軸を持つか。
#[derive(Debug, Clone, Default)]
struct Kind {
    family: String,
    colored: bool,
    optical: bool,
}

impl Fonts {
    /// `tests/fonts/` の、埋め込んで照らす書体（AAT の書体は入れない：Chrome は、ウェブの書体の AAT の表を読まない）。
    fn embedded() -> Result<Fonts, String> {
        let root = workspace_root().join("tests/fonts");
        let files = font_files(&[root.join("resvg"), root.join("made")]);
        let style = StyleDefaults { fallback: &["Noto Sans", "Mplus 1p"], ..StyleDefaults::USVG };
        let mut fonts = Fonts::read(&files, style)?;
        fonts.kinds = vec![Default::default(); fonts.names.len()];
        for f in &files {
            let bytes = std::fs::read(f).map_err(|e| format!("{}：{e}", f.display()))?;
            let face = WebFace::new(&bytes, 0).map_err(|e| format!("{}：{e}", f.display()))?;
            let plain = !["Black", "Bold", "Italic", "Light", "Thin"].iter().any(|n| face.post_script.ends_with(n));
            let css = format!("<style>{}</style>", face.css());
            if let Some(at) = fonts.names.iter().position(|n| *n == face.post_script.to_ascii_lowercase()) {
                let axes = table(&bytes, 0, b"fvar").unwrap_or_default();
                fonts.kinds[at] = Kind {
                    family: face.family.clone(),
                    colored: table(&bytes, 0, b"COLR").is_some(),
                    optical: axes.windows(4).any(|tag| tag == b"opsz"),
                };
            }
            fonts.web.push((face.family, plain, css));
        }
        if let Some(at) = fonts.kinds.iter().position(|k| k.family.is_empty()) {
            return Err(format!("書体 {} の家の名前が分からない", fonts.names[at]));
        }
        Ok(fonts)
    }

    /// macOS のシステムの書体（総称は Chrome の macOS の既定）。
    fn system() -> Result<Fonts, String> {
        let generic = GenericFamilies {
            serif: &["Times"],
            sans_serif: &["Helvetica"],
            cursive: &["Apple Chancery"],
            fantasy: &["Papyrus"],
            monospace: &["Courier"],
            system_ui: &["System Font"],
            math: &["STIX Two Math"],
        };
        let files = font_files(&SYSTEM_FONT_DIRS.map(PathBuf::from));
        Fonts::read(&files, StyleDefaults { font_family: "Times", generic, ..StyleDefaults::USVG })
    }

    fn read(files: &[PathBuf], style: StyleDefaults<'static>) -> Result<Fonts, String> {
        let load = |f: &PathBuf| {
            let data = std::fs::read(f).map_err(|e| format!("{}：{e}", f.display()))?;
            Ok(FontSource { key: FontKey([0; 32]), data: Arc::new(data) })
        };
        let sources = files.iter().map(load).collect::<Result<Vec<_>, String>>()?;
        let set = FontSet::new(&sources, &FontLimits::DEFAULT, &sumie::Never).map_err(|e| format!("{e:?}"))?;
        let mut names = vec![String::from("?"); set.faces().len()];
        font_names(&set, &mut |kind, name, face| {
            if kind == 2 {
                names[face as usize] = String::from_utf8_lossy(name).into_owned();
            }
        });
        let paired = |face| {
            let at = font_face_info(&set, face)?;
            let bytes = (*sources.get(at.source as usize)?.data).as_ref();
            Some([b"kern", b"kerx"].iter().any(|tag| table(bytes, at.index, tag).is_some()))
        };
        let paired = (0..names.len()).map(|face| paired(face).unwrap_or(false)).collect();
        Ok(Fonts { set, style, names, paired, kinds: Vec::new(), web: Vec::new() })
    }

    fn colored(&self, c: &TextCell) -> bool {
        self.kinds.get(c.face as usize).is_some_and(|k| k.colored)
    }

    /// 文書の中身 `body` が使う書体の、読ませ方。
    fn head(&self, body: &str) -> String {
        let styled = ["font-weight", "font-style", "font:"].iter().any(|k| body.contains(k));
        let used = |family: &str, plain: bool| body.contains(family) && (plain || styled);
        self.web.iter().filter(|w| used(&w.0, w.1)).map(|w| w.2.as_str()).collect()
    }
}

/// 書体のファイルの `index` 番目の書体の、表 `tag`。
fn table<'a>(bytes: &'a [u8], index: u32, tag: &[u8; 4]) -> Option<&'a [u8]> {
    let word = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
    let start = if bytes.starts_with(b"ttcf") { word(12 + 4 * index as usize)? } else { 0 };
    let count = word(start + 2)? & 0xffff;
    let at = (0..count).map(|i| start + 12 + 16 * i).find(|&at| bytes.get(at..at + 4) == Some(tag))?;
    let from = word(at + 8)?;
    bytes.get(from..from + word(at + 12)?)
}

/// 要素 1 つに書いたもの。
#[derive(Debug, Clone, Default)]
struct Elem {
    /// `x`・`y`・`dx`・`dy`・`rotate`
    lists: [Vec<f64>; 5],
    length: Option<f64>,
    glyphs: bool,
    size: Option<f64>,
    letter: Option<f64>,
    word: Option<f64>,
    face: Option<usize>,
    anchor: Option<u8>,
    /// [`SPACES`] の番号
    keeps: Option<usize>,
    /// 書体の並び（`font-family` の値。書けば `face` は見ない）・言語・ほかの宣言（名前と値。書いた順）
    families: Option<String>,
    language: Option<String>,
    css: Vec<(String, String)>,
    /// 数でない位置と `textLength`（割合や `em` など）の、書いてあるまま
    attrs: Vec<(String, String)>,
    kids: Vec<Kid>,
}

#[derive(Debug, Clone)]
enum Kid {
    Text(String),
    Elem(Box<Elem>),
}

/// 空白の書き方：`xml:space="preserve"` と、`white-space` の値。[`COLLAPSE`] だけが空白をまとめる。
const SPACES: [&str; 5] = ["preserve", "pre", "pre-wrap", "break-spaces", "normal"];
const COLLAPSE: usize = 4;

const LISTS: [&str; 5] = ["x", "y", "dx", "dy", "rotate"];
const ANCHORS: [&str; 3] = ["start", "middle", "end"];

/// 文 1 つ。
#[derive(Debug, Clone)]
struct Sample {
    name: String,
    root: Elem,
    matrix: [f64; 4],
    /// 変形の書き方（なければ `matrix(…)`）
    transform: Option<String>,
    /// `text-rendering: geometricPrecision` を外の要素に書くか
    precise: bool,
    /// [`aimed_line`] の、見分けたい間違い方の番号と、見分けられる文が見つかったか
    aim: Option<(u64, bool)>,
}

/// `f` の合字のある書体（M+）。
const LIGATURES: usize = 2;

/// 小数 `digits` 桁までの数。
fn number(r: &mut ChaCha, lo: f64, hi: f64) -> f64 {
    let p = [1.0, 10.0, 100.0][r.below(3) as usize];
    ((lo + r.unit_f64() * (hi - lo)) * p).round() / p
}

/// 混ぜる機能（文ごとに選ぶ。全部を混ぜた文だけだと、短い反例が出ない）。
#[derive(Debug, Clone, Copy)]
struct Mix {
    shifts: bool,
    turns: bool,
    spacing: bool,
    lengths: bool,
    marks: bool,
    odd: bool,
    faces: bool,
    /// 縮めた大文字（書体は、`smcp` を持たない M と P だけ）
    small: bool,
    /// 半角カナと濁点（書体は P だけ）
    kana: bool,
    /// `f` の合字（書体は P が多め）
    ligatures: bool,
    /// 空白を残す書き方（U+200C を多めに）
    keeps: bool,
    /// 本物の組みで照らす文の、書体の並びと言葉（あれば、`faces`・`small`・`kana`・`ligatures` は見ない）と、その選び元と、組みに効く宣言を書くか
    voice: Option<&'static Voice>,
    voices: &'static [Voice],
    values: bool,
    /// `direction` と `unicode-bidi`
    turned: bool,
}

/// 前の字に付く字を足す：下の点・U+200C・U+200D。半角カナの文では、カナと濁点も（英字の後ろの濁点は、組版の区切りが切れて別のまとまりに
/// なる）。
fn push_mark(r: &mut ChaCha, mix: Mix, out: &mut String) {
    match r.below(8) {
        0 => out.push('\u{200c}'),
        // 縮めた大文字の後ろの U+200D は、Chrome では自分のまとまりになる（ADR-249 の既知の差）
        1 if !mix.small && out.ends_with(|c: char| c.is_ascii_alphabetic()) => out.push('\u{200d}'),
        2..5 if mix.kana => out.push_str(r.pick(&["ｶ\u{ff9e}", "ﾊ\u{ff9f}"]).unwrap()),
        // 点の付いた `i` は、合字にならない
        _ if mix.ligatures || mix.keeps => out.push('\u{200c}'),
        _ => out.push('\u{323}'),
    }
}

fn text(r: &mut ChaCha, mix: Mix) -> String {
    if let Some(voice) = mix.voice {
        return line(r, voice, 4);
    }
    const LETTERS: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEHIMNORSTW0123456789.,";
    let mut out = String::new();
    if mix.marks && r.chance(1, 12) {
        push_mark(r, mix, &mut out);
    }
    if mix.ligatures && r.chance(1, 5) {
        out.push_str(r.pick(&["i", "l", "f", "fi", "fl"]).unwrap());
    }
    for _ in 0..r.range(1, 8) {
        match r.below(100) {
            24..44 if mix.ligatures => out.push_str(r.pick(&["fi", "fl", "ff", "ffi", "ffl", "f"]).unwrap()),
            0..12 => out.push_str(if r.chance(1, 3) { "  " } else { " " }),
            12..15 if mix.odd => out.push('\u{a0}'),
            15..18 if mix.odd => out.push('\u{200b}'),
            18..24 if mix.marks && out.ends_with(|c: char| c.is_ascii_alphanumeric()) => push_mark(r, mix, &mut out),
            _ => out.push(char::from(*r.pick(LETTERS).unwrap())),
        }
    }
    out
}

fn element(r: &mut ChaCha, depth: u32, mut mix: Mix) -> Elem {
    let mut e = Elem::default();
    let top = depth == 0;
    if mix.voice.is_some() && (top || r.chance(1, 6)) {
        mix.voice = r.pick(mix.voices);
        e.families = mix.voice.map(|v| v.families.into());
    }
    if mix.values && r.chance(1, 2) {
        for _ in 0..r.range(1, 2) {
            let (name, value) = declaration(r);
            // `system-ui` の `font-optical-sizing: none` は、Chrome が効かせない（既知の差。ADR-239）
            if name == "font-optical-sizing" && mix.voices.iter().any(|v| v.families == "system-ui") {
                continue;
            }
            // `tspan` だけの `geometricPrecision` は、変形の倍率が 1 でないと、Chrome では字が倍率の分だけ離れた所へ飛ぶ（不具合）
            if top || name != "text-rendering" {
                e.declare(name, value);
            }
        }
    }
    if mix.turned && r.chance(1, 2) {
        e.declare("direction", if r.chance(2, 3) { "rtl" } else { "ltr" });
    }
    if mix.turned && r.chance(if top { 1 } else { 3 }, 6) {
        let ways = ["embed", "isolate", "bidi-override", "isolate-override", "plaintext", "isolate"];
        e.declare("unicode-bidi", r.pick(&ways).unwrap());
    }
    if mix.values && r.chance(1, 10) {
        e.language = Some(language(r).into());
    }
    let list = |r: &mut ChaCha, lens: &[usize], lo: f64, hi: f64| {
        (0..*r.pick(lens).unwrap()).map(|_| number(r, lo, hi)).collect::<Vec<_>>()
    };
    if if top { r.chance(7, 10) } else { r.chance(1, 5) } {
        e.lists[0] = list(r, &[1, 1, 1, 2, 4], 0.0, 900.0);
    }
    if if top { r.chance(8, 10) } else { r.chance(3, 20) } {
        e.lists[1] = list(r, &[1, 1, 1, 2, 3], 20.0, 900.0);
    }
    if mix.shifts && r.chance(7, 20) {
        e.lists[2] = list(r, &[1, 1, 2, 3, 6], -30.0, 40.0);
    }
    if mix.shifts && r.chance(1, 5) {
        e.lists[3] = list(r, &[1, 1, 2, 3], -20.0, 20.0);
    }
    if mix.turns && r.chance(1, 5) {
        let n = *r.pick(&[1, 1, 2, 3]).unwrap();
        e.lists[4] = (0..n)
            .map(|_| match r.below(6) {
                0 | 1 => 0.0,
                2 => 30.0,
                3 => -45.0,
                4 => 90.0,
                _ => number(r, -180.0, 180.0),
            })
            .collect();
    }
    if mix.lengths && r.chance(7, 20) {
        e.length = Some(match r.below(20) {
            0 => 0.0,
            1..8 => number(r, 1.0, 500.0),
            _ => number(r, 50.0, 300.0),
        });
        e.glyphs = r.chance(1, 2);
    }
    if top || r.chance(1, 5) {
        e.size = Some(match r.below(8) {
            // 0.7 倍して .5 になる大きさのすぐ近くと、0 になる大きさ
            0 | 1 if mix.small => ((r.below(40) as f64 + 0.5) / 0.7 * 1e4).round() / 1e4,
            2 if mix.small => number(r, 0.1, 3.0),
            _ => number(r, 6.0, 60.0),
        });
    }
    if mix.spacing && r.chance(3, 10) {
        e.letter = Some(if r.chance(1, 2) { number(r, -30.0, 20.0) } else { number(r, 0.0, 8.0) });
    }
    if mix.spacing && r.chance(1, 5) {
        e.word = Some(number(r, -20.0, 30.0));
    }
    if mix.voice.is_none() && (top || (mix.faces && r.chance(3, 10))) {
        e.face = Some(match (mix.kana, mix.small) {
            (true, _) => 2,
            _ if mix.ligatures && r.chance(3, 4) => LIGATURES,
            (_, true) => r.range(1, 2) as usize,
            _ => r.below(4) as usize,
        });
        if mix.ligatures {
            e.declare("font-variant-ligatures", if e.face == Some(LIGATURES) { "common-ligatures" } else { "none" });
        }
    }
    if mix.small && (top || r.chance(1, 5)) {
        e.declare("font-variant-caps", if r.chance(3, 4) { "small-caps" } else { "normal" });
    }
    if mix.keeps && (top || r.chance(1, 4)) {
        e.keeps = Some(r.below(if top { 4 } else { 5 }) as usize);
    }
    if top || r.chance(2, 5) {
        e.anchor = Some(r.below(3) as u8);
    }
    let mut was_text = false;
    for _ in 0..if depth < 3 { r.range(1, 3) } else { 1 } {
        // 文字の節が続けば、あいだにコメントを書く
        if depth < 3 && (if was_text { r.chance(5, 6) } else { r.chance(9, 20) }) {
            let empty = r.chance(1, 12);
            let kid = if empty { Elem::default() } else { element(r, depth + 1, mix) };
            e.kids.push(Kid::Elem(Box::new(kid)));
            was_text = false;
        } else {
            e.kids.push(Kid::Text(text(r, mix)));
            was_text = true;
        }
    }
    e
}

/// `matrix(…)` のほかの書き方の変形：回転・斜め・拡大と、それらを重ねて倍率が 1 のすぐ近くになるもの。
fn transform_list(r: &mut ChaCha) -> String {
    let turn = if r.chance(1, 2) { r.range(1, 360) as f64 } else { number(r, -180.0, 180.0) };
    let [by, back] = *r.pick(&[[10.0, 0.1], [0.5, 2.0], [4.0, 0.25], [1.25, 0.8], [3.0, 0.5]]).unwrap();
    match r.below(6) {
        0 | 1 => format!("rotate({turn})"),
        2 => format!("scale({by}) scale({back})"),
        3 => format!("translate(10 20) rotate({turn} 50 60) scale({by})"),
        4 => format!("scale({by}) rotate({turn}) scale({back})"),
        _ => format!("{}({})", r.pick(&["skewX", "skewY"]).unwrap(), number(r, -60.0, 60.0)),
    }
}

/// 変形：恒等・拡大・縦横で違う拡大・でたらめ・4〜8 桁で書いた回転（倍率が 1 のすぐ近くになる）。
fn transform(r: &mut ChaCha) -> [f64; 4] {
    let plus = |r: &mut ChaCha| ((0.2 + r.unit_f64() * 4.0) * 100.0).round() / 100.0;
    let any = |r: &mut ChaCha| ((r.unit_f64() * 6.0 - 3.0) * 100.0).round() / 100.0;
    match r.below(6) {
        0 => [1.0, 0.0, 0.0, 1.0],
        1 => [16.0, 0.0, 0.0, 16.0],
        2 => {
            let v = plus(r);
            [v, 0.0, 0.0, v]
        }
        3 => [plus(r), 0.0, 0.0, plus(r)],
        4 => {
            let turn = if r.chance(1, 2) { r.range(1, 72) as f64 * 5.0 } else { r.unit_f64() * 360.0 };
            let digits = 10f64.powi(r.range(4, 8) as i32);
            let (sin, cos) = turn.to_radians().sin_cos();
            [cos, sin, -sin, cos].map(|v| (v * digits).round() / digits)
        }
        _ => [any(r), any(r), any(r), any(r)],
    }
}

fn node(t: &str) -> Kid {
    Kid::Text(t.into())
}

fn nest(e: Elem) -> Kid {
    Kid::Elem(Box::new(e))
}

/// 字ごとに切れる長い行：かけらの幅の丸めが、字の数だけ積もる。大きさは、よくあるもの（10 pt など）。
fn long_line(r: &mut ChaCha) -> Elem {
    let count = r.range(64, 100) as usize;
    let words = "2026-12-23 1,234,567.89 The quick brown fox ";
    let line = if r.chance(1, 2) { "1234567890" } else { words };
    let from = r.below(line.len() as u64) as usize;
    let one = line.as_bytes()[from] as char;
    let chars = line.chars().cycle().skip(from).map(|c| if one != ' ' && from.is_multiple_of(3) { one } else { c });
    let mut e = Elem { kids: vec![Kid::Text(chars.take(count).collect())], ..Elem::default() };
    e.size = r.pick(&[8.0, 10.0, 10.6667, 11.0, 12.0, 13.3333, 14.6667, 16.0, 18.6667, 21.3333]).copied();
    (e.lists[0], e.lists[1]) = (vec![700.0], vec![50.0]);
    match r.below(3) {
        0 => e.lists[4] = vec![0.0],
        1 => e.lists[3] = vec![0.0; count],
        _ => e.letter = Some(number(r, 0.0, 2.0)),
    }
    (e.face, e.anchor) = (Some(r.below(4) as usize), Some(r.below(3) as u8));
    e
}

/// 画面の px での 1 em の大きさ（縮めた大文字でないもの）：単精度の積を、0.01 px へ切り捨てる。
fn own_px(size: f64, scale: f64, grow: f64) -> f64 {
    f64::from(size as f32 * scale as f32 * grow as f32 * 100.0).floor() / 100.0
}

/// 1 字だけのかけらの幅（1/64 px の数。architecture.md §7.2。ライブラリの式とは別に書く）。`step` は書体の単位の送りと upem と 1 em の px、`gaps`
/// は字の間と語の間。`way` が 0 なら決めた丸め方、1 からは、よく似た間違い方。
fn own_ticks(way: u64, [units, em, px]: [f64; 3], gaps: [f64; 2], scale: f64) -> f64 {
    let single = |v: f64| f64::from(v as f32);
    let cut = |v: f64| match way {
        1 => single(v),
        2 => (single(v) * 65536.0).floor() / 65536.0,
        3 => (v * 65536.0).trunc() / 65536.0,
        _ => (single(v) * 65536.0).trunc() / 65536.0,
    };
    // 256 px の境で、送りの丸めの順が替わる
    let ratio = if way == 4 { px <= 256.0 } else { px > 256.0 };
    let step = match (ratio, way) {
        (true, _) => single(units / em) * single(px),
        (false, 7) => units * single(px) / em,
        (false, 10) => units * single(single(px) / em),
        (false, _) => units * (single(px) / em),
    };
    let gaps = gaps.map(|v| match way {
        5 => v * scale,
        8 => single(v) * scale,
        _ => single(v) * single(scale),
    });
    let gaps = if way == 6 { cut(single(gaps[0]) + single(gaps[1])) } else { cut(gaps[0]) + cut(gaps[1]) };
    // 9 は、倍率で割って掛け戻す誤差
    let sum = cut(step) + gaps;
    (single(if way == 9 { sum / scale * scale } else { sum }) * 64.0).ceil()
}

/// [`own_ticks`] の、間違い方の数。
const WAYS: u64 = 10;

/// 1 字ごとに切れる同じ字の並びで、`way` の丸め方の違いがあれば、かけらの幅が 1 目盛り変わるように、大きさと間を選んだもの（差は、字の数だけ
/// 積もる。乱数だけの文では、1/64 px の境の 1/65,536 px となりに来る幅は、ほとんど出ない）。変形は、[`chrome_number`] で読んでも変わらない
/// 数だけで書く：違いが [`Reason::Matrix`] に紛れない。
fn aimed_line(fonts: &Fonts, r: &mut ChaCha, name: String, way: u64) -> Result<Sample, String> {
    const EMS: [f64; 4] = [1000.0, 2048.0, 1000.0, 1000.0];
    const FLAT: [f64; 9] = [1.0, 1.0, 2.0, 3.5, 16.0, 0.25, 1.7, 3.1, 0.37];
    // 縦横で違う拡大・回転つきの拡大・斜め：倍率は、単精度でちょうどの数にならない
    const SKEW: [[f64; 4]; 6] = [
        [1.0, 0.0, 0.0, 0.8],
        [2.5, 0.0, 0.0, 1.5],
        [0.5, 0.0, 0.0, 3.0],
        [1.5, 0.5, -0.5, 1.5],
        [0.0, 1.25, -2.0, 0.0],
        [1.0, 0.0, 0.5, 1.0],
    ];
    let mut out = Sample {
        name,
        root: Elem::default(),
        matrix: [1.0, 0.0, 0.0, 1.0],
        transform: None,
        precise: false,
        aim: Some((way, false)),
    };
    // 見つからない組（その間違い方では値の変わらない書体と倍率など）もあるので、字と変形から選び直す
    for _ in 0..400 {
        let s = *r.pick(&FLAT).unwrap();
        out.matrix = if way == 8 || r.chance(1, 4) { *r.pick(&SKEW).unwrap() } else { [s, 0.0, 0.0, s] };
        if out.matrix.iter().any(|&v| chrome_number(v) != f64::from(v as f32)) {
            continue;
        }
        let s = own_scale(&out);
        let (space, face) = (way == 6 || r.chance(1, 4), r.below(4) as usize);
        let one =
            if space { ' ' } else { char::from(*r.pick(b"abcdeghknopqrsuvwxyzABCDEGHKNORSUVXYZ0123456789").unwrap()) };
        let kids = vec![node(&one.to_string().repeat(r.range(10, 30) as usize))];
        let mut e = Elem { size: Some(EMS[face] / s), face: Some(face), kids, ..Elem::default() };
        (e.lists[0], e.lists[1], e.lists[4]) = (vec![10.0], vec![100.0], vec![0.0]);
        (e.keeps, e.anchor) = (Some(1), Some(0));
        out.root = e;
        // 1 em が upem と同じ px のときの送りは、書体の単位
        let units = lay(fonts, &out.walk()?, out.matrix)?.first().map_or(0.0, |c| (c.to * s).round());
        for _ in 0..5_000 {
            // 割る順の違いは、送りが大きい所に出やすい（f32 の終わりの桁が、1/65,536 px に近い）
            let on_screen = match way {
                // 境のすぐそばと、少し離れた所
                4 if r.chance(1, 2) => 255.0 + (r.unit_f64() * 200.0).round() / 100.0,
                4 => number(r, 200.0, 320.0),
                7 => number(r, 100.0, 256.0),
                9 => number(r, 300.0, 900.0),
                _ => number(r, 6.0, 400.0),
            };
            let size = ((on_screen + 0.003) / s * 1e5).round() / 1e5;
            let step = [units, EMS[face], own_px(size, s, 1.0)];
            let other = if way == 6 || (space && r.chance(1, 2)) { (r.unit_f64() * 6e6).round() / 1e6 } else { 0.0 };
            // 境のすぐ近くへ行く間。端数は、1/65,536 px ほどか、単精度の終わりの桁ほど
            let wide = own_ticks(0, step, [other, 0.0], s) / 64.0;
            let gap = (r.range(0, 900) as f64 / 64.0 - 6.0) + wide - units * step[2] / step[1] - other * s;
            let noise = if r.chance(1, 2) { 1.5 / 65536.0 } else { gap.abs() * 1.2e-7 };
            let near = (gap * 65536.0).round() / 65536.0 + (r.unit_f64() * 2.0 - 1.0) * noise;
            let gap = (near / s * 1e10).round() / 1e10;
            let ticks = |way| own_ticks(way, step, [other, gap], s);
            if ticks(0) > 64.0 && ticks(way) != ticks(0) {
                out.root.size = Some(size);
                (out.root.letter, out.root.word) = match (space, other != 0.0) {
                    (true, true) => (Some(other), Some(gap)),
                    (true, false) => (None, Some(gap)),
                    _ => (Some(gap), None),
                };
                out.aim = Some((way, true));
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// 節の境で残る字（記号・合字の後ろ）の形と、その後ろの切れ目の形の組。
fn leftover(r: &mut ChaCha) -> Elem {
    let of = |t: &str| Elem { kids: vec![node(t)], ..Elem::default() };
    let list = |at: usize, v: &[f64], t: &str| {
        let mut e = of(t);
        e.lists[at] = v.to_vec();
        e
    };
    let mut kids = match r.below(18) {
        // 合字の 2 つ目の字に書いたずれは次の字へ行き、次の字の `x`・`y` が、その向きのずれを消す
        way @ 14.. => {
            let axis = (way % 2) as usize;
            let to = nest(list(axis, &[120.0], "bc"));
            match way {
                14 | 15 => vec![nest(list(2 + axis, &[0.0, 7.0], "fi")), to],
                _ => vec![node("f"), nest(list(2 + axis, &[7.0], "i")), to],
            }
        }
        0 => vec![node("e"), nest(of("\u{323}"))],
        1 => vec![node("e"), nest(of("\u{323}\u{200c}"))],
        2 => vec![node("f"), nest(of("fi"))],
        3 => vec![node("f"), nest(of("f")), nest(of("i"))],
        4 => vec![node("ff"), nest(of("i"))],
        5 => vec![nest(of("f")), node("i")],
        6 => vec![node("a"), nest(of("\u{323}\u{200c}b"))],
        7 => vec![node("f"), nest(of("fib"))],
        8 => vec![node("f"), nest(list(2, &[3.0], "ib"))],
        9 => vec![node("f"), nest(list(3, &[4.0, 2.0], "fi"))],
        10 => vec![node("f"), nest(list(4, &[20.0], "ib"))],
        // 残りの 2 字目と、残りに続くまとまりに書いた `dx`・`dy` は、その次の字へ行く
        11 => vec![node("f"), nest(list(2, &[0.0, 5.0], "fib"))],
        12 => vec![node("f"), nest(list(r.range(2, 3) as usize, &[0.0, -60.0], "ib"))],
        _ => vec![nest(list(4, &[20.0], "f")), node("i")],
    };
    let long = |length, glyphs| Elem { length: Some(length), glyphs, ..of("xyz") };
    kids.extend(match r.below(11) {
        0 => vec![node("xyz")],
        1 => vec![nest(list(2, &[5.0], "xyz"))],
        2 => {
            vec![nest(Elem { lists: [vec![], vec![], vec![0.0, 5.0, 5.0], vec![0.0, 3.0, 3.0], vec![]], ..of("xyz") })]
        }
        3 => vec![nest(list(0, &[90.0], "xyz"))],
        4 => vec![nest(list(1, &[70.0, 80.0], "xyz"))],
        5 => vec![nest(list(4, &[30.0], "xyz"))],
        6 => vec![nest(long(80.0, false)), node("w")],
        7 => vec![nest(long(80.0, true)), node("w")],
        8 => vec![nest(Elem { letter: Some(3.0), ..of("xyz") }), node("q")],
        9 => vec![node("x"), nest(list(4, &[10.0, 20.0], "yz")), node("w")],
        _ => vec![node("ab"), nest(list(3, &[2.0, 5.0, 7.0, 9.0], "wxyz")), node("w")],
    });
    let mut e = Elem { size: Some(20.0), face: Some(LIGATURES), kids, ..Elem::default() };
    e.declare("font-variant-ligatures", "common-ligatures");
    (e.lists[0], e.lists[1]) = (vec![50.0], vec![50.0]);
    e.anchor = Some(r.below(3) as u8);
    if r.chance(1, 4) {
        // 大きさ 0 の字：節の境でも、記号は前の字に付いたまま（字の間か `textLength` の配り方で見える）
        e.kids = vec![node("e"), nest(of("\u{323}b")), node("xyz")];
        (e.size, e.length) = (Some(0.0), Some(80.0));
        if r.chance(1, 2) {
            (e.letter, e.length) = (Some(4.0), None);
        }
    }
    e
}

/// 文の頭の空白と、そのすぐ後ろの字（記号・U+200C・U+00A0 も）の形。
fn indent(r: &mut ChaCha) -> Elem {
    let mut line = " ".repeat(r.range(1, 3) as usize);
    line.push_str(
        r.pick(&["", "", "\u{323}", "\u{323}\u{323}", "\u{200c}", "\u{200c}\u{323}", "\u{323}\u{200c}", "\u{a0}"])
            .unwrap(),
    );
    line.push_str(r.pick(&["abc", "b", "a c", "Wxyz", ""]).unwrap());
    let mut e = Elem { size: Some(number(r, 8.0, 40.0)), face: Some(r.below(3) as usize), ..Elem::default() };
    e.keeps = Some(r.range(1, 3) as usize);
    (e.lists[0], e.lists[1], e.anchor) = (vec![300.0], vec![50.0], Some(r.below(3) as u8));
    if r.chance(1, 2) {
        e.letter = Some(number(r, -20.0, 10.0));
    }
    if r.chance(1, 3) {
        e.lists[4] = (0..r.range(1, 5)).map(|i| i as f64 * 20.0).collect();
    }
    if r.chance(1, 3) {
        e.lists[2] = (0..r.range(1, 5)).map(|_| number(r, -10.0, 10.0)).collect();
    }
    if r.chance(1, 3) {
        (e.length, e.glyphs) = (Some(number(r, 50.0, 200.0)), r.chance(1, 2));
    }
    // 後ろの節と、そこに書いた位置（空白の後ろで切れなくなる）
    let mut inner = Elem { kids: vec![node(r.pick(&["de", " f"]).unwrap())], ..Elem::default() };
    if r.chance(1, 4) {
        inner.lists[1] = vec![70.0];
    }
    e.kids = match r.below(4) {
        0 => vec![nest(Elem { kids: vec![node(&line)], ..Elem::default() })],
        // 頭の空白の途中で、文字の節が分かれる（空白だけの節は、`pre` でないと消える）
        1 => {
            let kept = Elem { keeps: e.keeps, kids: vec![node(&line)], ..Elem::default() };
            e.keeps = Some(1);
            vec![node(" "), nest(kept)]
        }
        _ => vec![node(&line)],
    };
    if r.chance(1, 2) {
        e.kids.push(nest(inner));
    }
    e
}

fn sample(fonts: &Fonts, seed: u64, no: usize) -> Result<Sample, String> {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    key[8..16].copy_from_slice(&(no as u64).to_le_bytes());
    let mut r = ChaCha::chacha8(key);
    let r = &mut r;
    let flag = |r: &mut ChaCha| r.chance(1, 2);
    let name = format!("種 {seed} の {no}");
    // 20 文に 1 つずつは、形の決まった文
    if no % 20 == 15 {
        let mut s = aimed_line(fonts, r, name, (no / 20) as u64 % WAYS + 1)?;
        s.root.cut_shaping();
        return Ok(s);
    }
    if let Some(mut root) = match no % 20 {
        0 => Some(long_line(r)),
        5 => Some(indent(r)),
        10 => Some(leftover(r)),
        _ => None,
    } {
        let matrix = if r.chance(1, 2) { [1.0, 0.0, 0.0, 1.0] } else { transform(r) };
        let singular = matrix[0] * matrix[3] - matrix[1] * matrix[2];
        let matrix = if singular.abs() > 0.01 { matrix } else { [1.0, 0.0, 0.0, 1.0] };
        root.cut_shaping();
        return Ok(Sample { name, root, matrix, transform: None, precise: false, aim: None });
    }
    loop {
        let mix = Mix {
            shifts: flag(r),
            turns: flag(r),
            spacing: flag(r),
            lengths: flag(r),
            marks: flag(r),
            odd: flag(r),
            faces: flag(r),
            small: r.chance(1, 4),
            kana: r.chance(1, 6),
            ligatures: r.chance(1, 4),
            keeps: r.chance(1, 6),
            voice: None,
            voices: &[],
            values: false,
            turned: false,
        };
        let mut root = element(r, 0, mix);
        root.cut_shaping();
        // 20 文に 1 つは、変形を `matrix(…)` のほかの書き方で
        let written = (no % 20 == 17).then(|| transform_list(r));
        let matrix = written.as_ref().map_or_else(|| transform(r), |v| linear(v, &|v| v).unwrap());
        let singular = matrix[0] * matrix[3] - matrix[1] * matrix[2];
        let precise = r.chance(1, 8);
        let s = Sample { name: name.clone(), root, matrix, transform: written, precise, aim: None };
        if singular.abs() > 0.01 && !s.walk()?.chars.is_empty() {
            return Ok(s);
        }
    }
}

/// カーニング・合字・約物の詰めを切る宣言。
const OFF: [(&str, &str); 3] =
    [("font-kerning", "none"), ("font-variant-ligatures", "none"), ("text-spacing-trim", "space-all")];

impl Elem {
    fn declare(&mut self, name: &str, value: &str) {
        self.css.push((name.into(), value.into()));
    }

    /// カーニング・合字・約物の詰めを切る（前に書いてある宣言が勝つ）。
    fn cut_shaping(&mut self) {
        self.css.splice(0..0, OFF.map(|(name, value)| (name.into(), value.into())));
    }
}

/// `system-ui` の `trak` をねらう文：軸が既定の値のままなので（`opsz` の既定は 28）、許す量なしに比べられる。量を 1 字ごとに 1/65,536 px へ切ると
/// どこかの字の端が 1/64 px の目盛りをまたぐように、言葉と大きさを選ぶ。
fn track_line(fonts: &Fonts, seed: u64, no: usize) -> Result<Sample, String> {
    let mut key = [0x7au8; 32];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    key[8..16].copy_from_slice(&(no as u64).to_le_bytes());
    let r = &mut ChaCha::chacha8(key);
    let mut out = Sample {
        name: format!("間 {seed} の {no}"),
        root: Elem::default(),
        matrix: [1.0, 0.0, 0.0, 1.0],
        transform: None,
        precise: false,
        aim: Some((1, false)),
    };
    for _ in 0..40 {
        let line: String = (0..r.range(40, 80)).map(|_| char::from(*r.pick(b"nou mheaxsATV.").unwrap())).collect();
        out.root = Elem { kids: vec![Kid::Text(line.trim().into())], ..Elem::default() };
        (out.root.families, out.root.size) = (Some("system-ui".into()), Some(number(r, 6.0, 40.0)));
        (out.root.lists[0], out.root.lists[1]) = (vec![10.0], vec![50.0]);
        out.root.declare("font-variation-settings", "'opsz' 28");
        let scale = *r.pick(&[1.0, 1.0, 2.0, 0.5]).unwrap();
        out.matrix = [scale, 0.0, 0.0, scale];
        let cells = lay(fonts, &out.walk()?, out.matrix)?;
        // 書体の送りとカーニングは 1/65,536 px の倍数なので、端数は `trak` の分だけ（字の数だけ積もる）
        let step = |c: &TextCell| c.to * c.scale * 65536.0;
        let part = cells.first().map_or(0.0, |c| step(c).rem_euclid(1.0));
        let seen = |cut: f64| {
            let ticks = |c: &TextCell, by: f64| ((step(c) - by) / 1024.0).ceil();
            cells.iter().zip(1..).any(|(c, n)| ticks(c, 0.0) != ticks(c, cut * f64::from(n)))
        };
        // 0 の側へも、下へも
        if (0.01..0.99).contains(&part) && seen(part) && seen(part - 1.0) {
            out.aim = Some((1, true));
            return Ok(out);
        }
    }
    Ok(out)
}

/// 本物の組みで照らす文：カーニング・合字・約物の詰めを切らず、`voices` の書体と言葉に、位置の指定と組みに効く宣言を混ぜる。`turned` は、双方向の
/// 値も混ぜるか。
fn shaped_sample(seed: u64, no: usize, voices: &'static [Voice], turned: bool) -> Result<Sample, String> {
    let mut key = [if turned { 0x52u8 } else { 0x51 }; 32];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    key[8..16].copy_from_slice(&(no as u64).to_le_bytes());
    let r = &mut ChaCha::chacha8(key);
    loop {
        let flag = |r: &mut ChaCha| r.chance(1, 3);
        let mix = Mix {
            shifts: flag(r),
            turns: flag(r),
            spacing: flag(r),
            lengths: flag(r),
            marks: false,
            odd: false,
            faces: false,
            small: false,
            kana: false,
            ligatures: false,
            keeps: r.chance(1, 6),
            voice: voices.first(),
            voices,
            values: r.chance(2, 3),
            turned,
        };
        let root = element(r, 0, mix);
        let matrix = if r.chance(1, 2) { [1.0, 0.0, 0.0, 1.0] } else { transform(r) };
        let singular = matrix[0] * matrix[3] - matrix[1] * matrix[2];
        let s = Sample {
            name: format!("{} {seed} の {no}", if turned { "双" } else { "組" }),
            root,
            matrix,
            transform: None,
            precise: r.chance(1, 12),
            aim: None,
        };
        // 太さ 450〜550 の STIX は、Chrome が名前つきの段で描く（既知の差。ADR-239）
        let svg = s.svg();
        let named = svg.contains("STIX") && svg.contains("font-weight:550");
        if singular.abs() > 0.01 && !named && !s.walk()?.chars.is_empty() {
            return Ok(s);
        }
    }
}

/// 文字の節の境と U+200C で組みが切れるか（カーニングが効くか）を照らす文：`A<tspan>V</tspan>`・`<tspan>A</tspan><tspan>V</tspan>` と、同じ親の
/// 2 つの節（コメントか空の要素で分かれる）と、それらに U+200C・`y`・もう 1 組の AV を入れたもの。
fn seam_sample(seed: u64, no: usize) -> Sample {
    let mut key = [0xa5u8; 32];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    key[8..16].copy_from_slice(&(no as u64).to_le_bytes());
    let r = &mut ChaCha::chacha8(key);
    let text = node;
    let nest = |kids| nest(Elem { kids, ..Elem::default() });
    // 節の途中の字に書いた `y`（値は同じなので、字は縦に動かない）
    let rows = |n: usize, t: &str| {
        let mut e = Elem { kids: vec![node(t)], ..Elem::default() };
        e.lists[1] = vec![50.0; n];
        Kid::Elem(Box::new(e))
    };
    let pairs = [
        vec![text("A"), nest(vec![text("V")])],
        vec![nest(vec![text("A")]), nest(vec![text("V")])],
        vec![text("A"), text("V")],
        vec![text("A"), nest(Vec::new()), text("V")],
        // U+200C が節の頭・節の終わり・節の途中
        vec![text("A"), nest(vec![text("\u{200c}V")])],
        vec![text("A"), text("\u{200c}V")],
        vec![text("A\u{200c}"), nest(vec![text("V")])],
        vec![text("A\u{200c}"), text("V")],
        vec![text("A\u{200c}V")],
        vec![text("AV"), nest(vec![text("A\u{200c}V")])],
        vec![text("A\u{200c}VA\u{200c}V")],
        vec![text("AVA\u{200c}\u{200c}V")],
        vec![rows(1, "A\u{200c}VAV")],
        vec![rows(2, "A\u{200c}VA\u{200c}V")],
        vec![rows(3, "A\u{200c}VA\u{200c}V")],
        vec![rows(4, "A\u{200c}VA\u{200c}V")],
        vec![text("AV"), rows(2, "A\u{200c}V"), text("A\u{200c}V")],
        // U+200C に結合の記号が付いた、すぐ後ろの字（と、その次の字）に書いたもの
        vec![rows(3, "A\u{200c}\u{323}VA\u{200c}V")],
        vec![rows(4, "A\u{200c}\u{323}VA\u{200c}V")],
        vec![rows(5, "A\u{200c}\u{323}VA\u{200c}V")],
    ];
    let kids = r.pick(&pairs).unwrap().clone();
    let keeps = r.chance(1, 3).then(|| r.below(4) as usize);
    Sample {
        name: format!("境 {seed} の {no}"),
        root: Elem { size: Some(40.0), face: Some(0), keeps, kids, ..Elem::default() },
        matrix: transform(r),
        transform: None,

        precise: r.chance(1, 8),
        aim: None,
    }
}

/// 要素を SVG に書く。
fn write_elem(e: &Elem, tag: &str, out: &mut String) {
    let _ = write!(out, "<{tag}");
    let one = |(name, value): &(String, String)| match name.as_str() {
        "" => format!("{value};"),
        _ => format!("{name}:{value};"),
    };
    let css: String = e.css.iter().map(one).collect();
    let keeps = match e.keeps {
        Some(0) => {
            out.push_str(" xml:space=\"preserve\"");
            String::new()
        }
        Some(k) => format!("white-space:{};", SPACES[k]),
        None => String::new(),
    };
    if !css.is_empty() || !keeps.is_empty() {
        let _ = write!(out, " style=\"{css}{keeps}\"");
    }
    if let Some(v) = &e.language {
        let _ = write!(out, " xml:lang=\"{v}\"");
    }
    for (name, v) in LISTS.iter().zip(&e.lists) {
        if !v.is_empty() {
            let v: Vec<String> = v.iter().map(f64::to_string).collect();
            let _ = write!(out, " {name}=\"{}\"", v.join(" "));
        }
    }
    if let Some(v) = e.length {
        let _ = write!(out, " textLength=\"{v}\"");
    }
    for (name, v) in &e.attrs {
        let _ = write!(out, " {name}=\"{v}\"");
    }
    if e.glyphs && (e.length.is_some() || e.attrs.iter().any(|a| a.0 == "textLength")) {
        out.push_str(" lengthAdjust=\"spacingAndGlyphs\"");
    }
    for (name, v) in [("font-size", e.size), ("letter-spacing", e.letter), ("word-spacing", e.word)] {
        if let Some(v) = v {
            let _ = write!(out, " {name}=\"{v}\"");
        }
    }
    match (&e.families, e.face) {
        (Some(v), _) => {
            let _ = write!(out, " font-family=\"{v}\"");
        }
        (None, Some(f)) => {
            let _ = write!(out, " font-family=\"'{}'\"", FACES[f]);
        }
        (None, None) => {}
    }
    if let Some(a) = e.anchor {
        let _ = write!(out, " text-anchor=\"{}\"", ANCHORS[usize::from(a)]);
    }
    out.push('>');
    for (i, k) in e.kids.iter().enumerate() {
        match k {
            Kid::Elem(e) => write_elem(e, "tspan", out),
            Kid::Text(t) => {
                if i > 0 && matches!(e.kids[i - 1], Kid::Text(_)) {
                    out.push_str("<!---->");
                }
                for c in t.chars() {
                    if c == ' ' || c.is_ascii_alphanumeric() || c == '.' || c == ',' {
                        out.push(c);
                    } else {
                        let _ = write!(out, "&#x{:x};", u32::from(c));
                    }
                }
            }
        }
    }
    let _ = write!(out, "</{tag}>");
}

impl Sample {
    fn svg(&self) -> String {
        let [a, b, c, d] = self.matrix;
        let mut out = match &self.transform {
            Some(v) => format!("<g transform=\"{v}\""),
            None => format!("<g transform=\"matrix({a} {b} {c} {d} 0 0)\""),
        };
        if self.precise {
            out.push_str(" text-rendering=\"geometricPrecision\"");
        }
        out.push('>');
        write_elem(&self.root, "text", &mut out);
        out.push_str("</g>");
        out
    }

    /// sumie のたどりで読んだ、字と要素の並び（字が残らなければ空）。
    fn walk(&self) -> Result<Walked, String> {
        let svg =
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"2000\" height=\"2000\">{}</svg>", self.svg());
        let all = read_texts(&svg).map_err(|e| format!("{}：{e}", self.name))?;
        let w = all.into_iter().next().unwrap_or_default();
        w.odd.clone().map_or(Ok(w), |e| Err(format!("{}：{e}", self.name)))
    }
}

/// 変形の並びの線形の部分（DOM の位置はユーザー単位なので、平行移動は効かない）。数は `read` で読み替える。
fn linear(v: &str, read: &dyn Fn(f64) -> f64) -> Option<[f64; 4]> {
    let mut at = [1.0, 0.0, 0.0, 1.0];
    for one in v.split(')').map(str::trim).filter(|v| !v.is_empty()) {
        let (name, args) = one.split_once('(')?;
        let args = args.split([',', ' ']).filter(|v| !v.is_empty()).map(|v| v.parse().ok().map(read));
        let args = args.collect::<Option<Vec<f64>>>()?;
        let turned = |v: f64| [v.to_radians().cos(), v.to_radians().sin(), -v.to_radians().sin(), v.to_radians().cos()];
        let [a, b, c, d] = match (name.trim_start_matches(',').trim(), &args[..]) {
            ("matrix", &[a, b, c, d, _, _]) => [a, b, c, d],
            ("translate", _) => continue,
            ("scale", &[x]) => [x, 0.0, 0.0, x],
            ("scale", &[x, y]) => [x, 0.0, 0.0, y],
            ("rotate", &[v] | &[v, _, _]) => turned(v),
            ("skewX", &[v]) => [1.0, 0.0, v.to_radians().tan(), 1.0],
            ("skewY", &[v]) => [1.0, v.to_radians().tan(), 0.0, 1.0],
            _ => return None,
        };
        at = [at[0] * a + at[2] * b, at[1] * a + at[3] * b, at[0] * c + at[2] * d, at[1] * c + at[3] * d];
    }
    Some(at)
}

/// `viewBox` の倍率を、変形の書き方で（1 倍なら、ない）。大きさを書いていない根は、`viewBox` の大きさで描くとみる。
fn view_scale(n: Node<'_, '_>) -> Option<Result<String, String>> {
    let view = n.attribute("viewBox").filter(|_| n.has_tag_name(("http://www.w3.org/2000/svg", "svg")))?;
    let all =
        view.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|v| !v.is_empty()).map(str::parse::<f64>);
    let root = n.parent_element().is_none();
    let found = (|| {
        let [_, _, w, h] = all.collect::<Result<Vec<_>, _>>().ok()?[..] else { return None };
        let sized = ["width", "height"].iter().any(|k| n.attribute(*k).is_some());
        let side = |k: &str, own: f64| match n.attribute(k) {
            None => (root && !sized).then_some(1.0),
            Some(v) => v.trim_end_matches("px").parse::<f64>().ok().map(|v| v / own),
        };
        Some([side("width", w)?, side("height", h)?]).filter(|s| s.iter().all(|v| v.is_finite() && *v > 0.0))
    })();
    let Some([x, y]) = found else { return Some(Err(format!("viewBox {view} の倍率が分からない"))) };
    let [x, y] = match n.attribute("preserveAspectRatio").unwrap_or_default() {
        v if v.trim_start().starts_with("none") => [x, y],
        v if v.contains("slice") => [x.max(y); 2],
        _ => [x.min(y); 2],
    };
    (x != 1.0 || y != 1.0).then(|| Ok(format!("scale({x} {y})")))
}

/// SVG の名前空間の要素 `tag` か。
fn is_svg(n: Node<'_, '_>, tag: &str) -> bool {
    n.has_tag_name(("http://www.w3.org/2000/svg", tag))
}

/// `@font-face` のほかの規則がある `<style>` か（書体の埋め込みだけなら、宣言は変わらない）。
fn has_rules(n: Node<'_, '_>) -> bool {
    let text: String = n.children().filter_map(|k| k.text()).collect();
    let mut rest = text.trim();
    while let Some((_, after)) = rest.strip_prefix("@font-face").and_then(|r| r.split_once('}')) {
        rest = after.trim_start();
    }
    n.is_element() && n.tag_name().name() == "style" && !rest.is_empty()
}

/// `style` に書いても、[`Elem`] の欄に読む宣言（位置の属性の名前などは、`style` では効かないので、そのまま写す）。
const CSS: [&str; 6] = ["font-size", "letter-spacing", "word-spacing", "text-anchor", "font-family", "white-space"];

/// 属性で書いても `style` と同じに効く宣言（[`Elem`] の欄に読むもののほか）。Chrome は、`font-kerning`・`font-size-adjust`・`white-space` などの
/// 属性を読まない。
const ATTRS: [&str; 10] = [
    "font-style",
    "font-weight",
    "font-stretch",
    "font-variant",
    "text-rendering",
    "direction",
    "display",
    "visibility",
    "fill",
    "stroke",
];

/// 書いてあっても、字の位置に関わらない属性か（名前空間のあるものは、`xml:` のほかは全部）。
fn harmless(a: &Attribute<'_, '_>) -> bool {
    const NAMES: [&str; 10] =
        ["id", "class", "href", "opacity", "color", "paint-order", "clip-path", "mask", "role", "pointer-events"];
    let of = |start: &&str| a.name().starts_with(*start);
    a.namespace().is_some_and(|n| n != NS_XML_URI)
        || NAMES.contains(&a.name())
        || ["fill", "stroke", "aria-", "data-"].iter().any(of)
}

/// まとめて書く `font` の値の、大きさの前（太さ・傾きなど）・大きさと行の高さ・書体の並び。その形でなければ `None`。
fn font_parts(value: &str) -> Option<[&str; 3]> {
    const SIZES: [&str; 5] = ["small", "medium", "large", "smaller", "larger"];
    let words = || value.split_ascii_whitespace().map(|v| (v.as_ptr() as usize - value.as_ptr() as usize, v));
    let sized = |v: &str| {
        let v = v.split('/').next().unwrap_or(v);
        let unit = v.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '+'));
        let angle = ["deg", "grad", "rad", "turn"].contains(&unit);
        SIZES.contains(&v.rsplit('-').next().unwrap_or(v)) || unit.len() < v.len() && !unit.is_empty() && !angle
    };
    let (from, size) = words().find(|&(_, v)| sized(v))?;
    let after = |at: usize| words().find(|w| w.0 >= at);
    let mut to = from + size.len();
    let slash = after(to).filter(|w| w.1.starts_with('/'));
    to = slash.map_or(to, |w| w.0 + w.1.len());
    // 斜線の後ろの空白の次も、行の高さ
    if value[..to].ends_with('/') {
        to = after(to).map(|w| w.0 + w.1.len())?;
    }
    let list = value[to..].trim();
    (!list.is_empty()).then(|| [value[..from].trim(), &value[from..to], list])
}

/// 書いてある SVG の `text` を読む。位置・大きさ・間・寄せ・書体・空白の書き方は [`Elem`] の欄に、ほかの宣言はそのまま持つ。先祖からは、変形
/// （`viewBox` の倍率も）と `text-rendering` だけを読む（`--list` の印字をそのまま読める）。数でない値は、書いてあるまま写す。読み落とすと別の文に
/// なるもの（規則のある `<style>`・`use`・知らない要素と先祖の宣言・Chrome の読まない属性・割合の位置など）があれば、断る。
fn read_svg(path: &Path) -> Result<Vec<Sample>, String> {
    fn elem(n: Node<'_, '_>) -> Result<Elem, String> {
        let mut e = Elem::default();
        let one = |v: &str| v.trim_end_matches("px").parse::<f64>().map_err(drop);
        let style = n.attribute("style").unwrap_or_default();
        let parts = style.split(';').filter(|d| !d.trim().is_empty()).map(|d| d.split_once(':').unwrap_or(("", d)));
        let parts: Vec<_> = parts.map(|(k, v)| (k.trim(), v.trim())).collect();
        // まとめて書く `font` は、前後の宣言との順が効くので、`style` を全部、書いてあるまま写す
        let as_is = parts.iter().any(|d| d.0 == "font");
        let mut put = |k: &str, v: &str, css: bool| -> Result<(), String> {
            let odd = || Err(format!("{k} の値 {v} は読めない"));
            let of = |list: &[&str]| list.iter().position(|a| *a == v.trim());
            if v.contains('!') {
                return odd();
            }
            if css && !CSS.contains(&k) {
                e.css.push((k.into(), v.replace('"', "'")));
                return Ok(());
            }
            // あとの宣言が、前の宣言と属性に勝つ
            e.css.retain(|c| one(v).is_err() || c.0 != k);
            if !css && k == "white-space" {
                return Err(format!("{k} の属性は読めない"));
            }
            match (k, one(v)) {
                ("textLength" | "x" | "y" | "dx" | "dy", _) if v.contains('%') => return odd(),
                ("textLength", Ok(v)) => e.length = Some(v),
                ("textLength", _) => e.attrs.push((k.into(), v.into())),
                ("lengthAdjust", _) => match of(&["spacing", "spacingAndGlyphs"]) {
                    Some(at) => e.glyphs = at == 1,
                    None => return odd(),
                },
                ("font-size", Ok(v)) => e.size = Some(v),
                ("letter-spacing", Ok(v)) => e.letter = Some(v),
                ("word-spacing", Ok(v)) => e.word = Some(v),
                ("text-anchor", _) => match of(&ANCHORS) {
                    Some(at) => e.anchor = Some(at as u8),
                    None => return odd(),
                },
                ("font-family", _) => e.families = Some(v.replace('"', "'")),
                ("lang", _) => e.language = Some(v.into()),
                ("space", _) => e.keeps = Some(if v == "preserve" { 0 } else { COLLAPSE }),
                ("white-space", _) => match of(&SPACES[1..]) {
                    Some(at) => e.keeps = Some(at + 1),
                    None => return odd(),
                },
                _ => match LISTS.iter().position(|l| *l == k) {
                    Some(list) => {
                        let all = v.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter(|v| !v.is_empty());
                        match all.map(one).collect::<Result<_, _>>() {
                            Ok(all) => e.lists[list] = all,
                            Err(()) => e.attrs.push((k.into(), v.replace('"', "'"))),
                        }
                    }
                    None if !css && !ATTRS.contains(&k) && !CSS.contains(&k) => {
                        return Err(format!("{k} の属性は読めない"));
                    }
                    None => e.css.push((k.into(), v.replace('"', "'"))),
                },
            }
            Ok(())
        };
        // `a` の位置と長さの属性を、Chrome は読まない
        let own = |a: &Attribute<'_, '_>| ["style", "transform"].contains(&a.name());
        let place = |k: &str| LISTS.contains(&k) || k == "textLength";
        for a in n.attributes().filter(|a| !own(a) && (ATTRS.contains(&a.name()) || !harmless(a))) {
            if is_svg(n, "a") && place(a.name()) {
                return Err(format!("a の {} は読めない", a.name()));
            }
            put(a.name(), a.value(), false)?;
        }
        for &(k, v) in parts.iter().filter(|_| !as_is) {
            put(k, v, true)?;
        }
        if as_is {
            if style.contains('!') || parts.iter().any(|d| d.0 == "font" && font_parts(d.1).is_none()) {
                return Err(format!("style の値 {style} は読めない"));
            }
            e.css.extend(parts.iter().map(|(k, v)| ((*k).into(), v.replace('"', "'"))));
        }
        for k in n.children() {
            if k.is_text() {
                // どちらの書き方でも、改行とタブは空白になる
                e.kids.push(Kid::Text(k.text().unwrap_or("").replace(['\t', '\n', '\r'], " ")));
            } else if is_svg(k, "tspan") || is_svg(k, "a") {
                e.kids.push(Kid::Elem(Box::new(elem(k)?)));
            } else if k.is_element() {
                return Err(format!("<{}> は読めない", k.tag_name().name()));
            }
        }
        Ok(e)
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let text = std::fs::read_to_string(path).map_err(|e| format!("{name}：{e}"))?;
    let doc = Document::parse(&text).map_err(|e| format!("{name}：{e}"))?;
    if doc.descendants().any(|n| is_svg(n, "use") || has_rules(n)) {
        return Err(format!("{name}：use か、style の規則がある"));
    }
    let one = |(i, node): (usize, Node<'_, '_>)| {
        let name = if i == 0 { name.clone() } else { format!("{name} の {}", i + 1) };
        // 先祖の宣言は写さないので、字の並べ方に効かないと分かっているもののほかがあれば、読まない
        let read = ["transform", "text-rendering", "viewBox", "preserveAspectRatio", "version", "x", "y"];
        let more = ["width", "height", "overflow", "baseProfile", "zoomAndPan"];
        for n in node.ancestors().skip(1).filter(Node::is_element) {
            let known = |a: &Attribute<'_, '_>| harmless(a) || read.contains(&a.name()) || more.contains(&a.name());
            if let Some(a) = n.attributes().find(|a| !known(a)) {
                return Err(format!("{name}：先祖に {} がある", a.name()));
            }
            if !["svg", "g", "a"].iter().any(|tag| is_svg(n, tag)) {
                return Err(format!("{name}：<{}> の中にある", n.tag_name().name()));
            }
        }
        let precise = match node.ancestors().skip(1).find_map(|n| n.attribute("text-rendering")) {
            None | Some("auto") => false,
            Some("geometricPrecision") => true,
            Some(v) => return Err(format!("{name}：先祖の text-rendering が {v}")),
        };
        // `text` にかかる変形の全部を、外から順に並べる
        let mut list = Vec::new();
        for n in node.ancestors() {
            let view = view_scale(n).transpose().map_err(|e| format!("{name}：{e}"))?;
            list.extend(view.into_iter().chain(n.attribute("transform").map(String::from)));
        }
        list.reverse();
        let transform = (!list.is_empty()).then(|| list.join(" "));
        let mut matrix = [1.0, 0.0, 0.0, 1.0];
        if let Some(v) = &transform {
            matrix = linear(v, &|v| v).ok_or_else(|| format!("{name}：変形 {v}"))?;
        }
        let root = elem(node).map_err(|e| format!("{name}：{e}"))?;
        // Chrome だけに効いてしまう
        if let Some(c) =
            root.css.iter().find(|c| ["transform", "translate", "scale", "zoom"].iter().any(|k| c.0.starts_with(k)))
        {
            return Err(format!("{name}：text の {} は読めない", c.0));
        }
        Ok(Sample { name, root, matrix, transform, precise, aim: None })
    };
    let list = doc.descendants().filter(|n| is_svg(*n, "text")).enumerate().map(one).collect::<Result<Vec<_>, _>>()?;
    if list.is_empty() { Err(format!("{name}：text がない")) } else { Ok(list) }
}

/// sumie の答え：まとまりごと。`nudges` は、送りを少しだけ変えるまとまり（[`edges`]）。
fn lay_with(fonts: &Fonts, w: &Walked, matrix: [f64; 4], nudges: &[(u32, f64)]) -> Result<Vec<TextCell>, String> {
    lay_text(&fonts.set, &fonts.style, w, matrix, nudges)
}

fn lay(fonts: &Fonts, w: &Walked, matrix: [f64; 4]) -> Result<Vec<TextCell>, String> {
    lay_with(fonts, w, matrix, &[])
}

/// 右から左のまとまりか。かけらの中では、字の順に、右の端から並ぶ。
fn back(c: &TextCell) -> bool {
    c.level & 1 != 0
}

/// かけらのいちばん左・いちばん右のまとまりか。
fn leftmost(c: &TextCell) -> bool {
    if back(c) { c.last } else { c.head }
}

fn rightmost(c: &TextCell) -> bool {
    if back(c) { c.head } else { c.last }
}

/// 分かっている、合わない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reason {
    /// Chrome は変形の数を単精度で 1 桁ずつ読むので、f32 の終わりの桁が違い、0.01 px の切り捨ての境をまたぐか、倍率が 1 になるかが変わる（その
    /// 倍率で並べ直すと合う。sumie の倍率が、その倍率のすぐ近くにあることも確かめる）
    Matrix,
    /// かけらの幅が 1/64 px の境のすぐ近くで、Chrome の送りの足し方の誤差で切り上げが 1 目盛りずれる（境のかけらのどれかを 1 目盛り動かして
    /// 並べ直すと合う）
    Edge,
    /// 字形のないかけら（節の境で残った記号か合字の残りだけの節と、残りのすぐ後ろの字が `x`・`y` を持つ所）があると、Chrome は後ろのかけらの
    /// 切れ目を取り違える。その字が合わせて m 個（2 以上）なら、後ろの、節の頭でも `x`・`y` を書いた字でもない切れ目（`dx`・`dy`・`rotate`・
    /// `textLength`）が m − 1 個消え、切れなかったかけらは前のかけらに続く（[`fuse`] で同じに並べて比べる）。1 個なら、後ろの切れ目
    /// ごとに、1 字あとでも切れて、幅の切り上げが 1 回増えるだけ。節の境で残った字を抜いた文（[`relieve`]）を測り直して、ほかの違いが隠れて
    /// いないことを確かめる
    Shifted,
    /// [`Reason::Shifted`] のうち、並べ直せないもの：残りの後ろに `spacing` の `textLength`（その要素の後ろの字も動く）か、送りが負の字と `x`・`y` を
    /// 書いた字（その並びが負の送りの分だけずれる）か、U+200C か切れた記号のような、自分だけのまとまりになる字（その次の字の値が落ちる）か、入れ子の
    /// `spacingAndGlyphs`（余分な切れ目の後ろの字が動く）がある。残りより前の字だけを比べ、残りを抜いた文を測り直す
    Pulled,
    /// 結合の記号で始まる文字の節で、記号のすぐ後ろの字から区切りが替わる（縮めた大文字・書体・文字の種類）と、DOM の答えが、そのかけらの終わりまで
    /// 1 字ずれた字のものになる。描いた位置は合っている（絵で確かめた）ので、その字だけを比べない
    Renumbered,
    /// 可変の書体の軸を動かした字の送りを、sumie は書体の単位の整数に丸め、Chrome は丸めない（既知の差。ADR-239）。差が、1 字形につき半単位の
    /// 積もった分の内にある
    Varied,
    /// カーニングの値が奇数の組（`kern`・`kerx`）：値の半分ずつを 2 つの字に分けるとき、Chrome は半単位を残し、sumie は書体の単位の整数にする。2 つ目の
    /// 字の始まりだけが半単位違い、描く位置と文の長さは同じ（既知の差。ADR-258）
    Halved,
    /// 見えない字（U+200B・U+200C）だけを、Chrome は別の区切りにするので、前後のカーニングと合字が切れる：縮めた大文字の小文字の後ろ（縮めない）と、
    /// 主な書体が持たない字の後ろ（主な書体で描く）。どちらも既知の差（ADR-249）
    Veiled,
    /// 前の字と文字の種類が違う、前の字に付く字（ラテンの字の後ろの、タイ文字やミャンマー文字の記号）：Chrome はその前で組みを切り、sumie は切らない
    /// （既知の差。ADR-249 (4)）
    Foreign,
    /// 並びの書体が持たない字（プロポーショナルにした全角空白も）を、違う書体で補った（埋め込んだ書体では、Chrome がシステムの書体に移ったときだけ。
    /// 選び方の照らしは `font-pick`・`shape-diff`）
    Fallback,
    /// 色の表（`COLR`）を持つウェブの書体は、Chrome が文字の大きさ（画面の px）を 1/64 px に切り捨てて送りを決める（システムの書体では起きない）
    Colored,
    /// `font-size-adjust` の倍率：`font-family` に書いた 2 つ目からの書体は、システムの書体なら主な書体の寸法、ウェブの書体なら自分の寸法で決まる。
    /// sumie はシステムの書体の決まりなので、埋め込んだ書体では、2 つ目からの書体の字と、大きさを切り捨てる [`Reason::Colored`] の書体の字がずれる。
    /// 太さ 501〜599 も、ウェブの書体では太字に合成し（x の高さが変わる）、システムの書体では `system-ui` でだけ合成する（sumie はしない。ADR-224
    /// (5)）。自動の `opsz` は、ウェブの書体では倍率を掛けたあとの大きさで決まる。システムの書体（`--fonts system`）では、ほかに、書体の寸法の終わりの
    /// 桁で、掛けたあとの大きさの切り捨てが 0.01 px 変わる分と、可変の書体の送りで決まる倍率（`ch-width`・`ic-width`）の丸めの分だけを許す
    Adjusted,
    /// `spacing` の `textLength` の要素が 24 字以上で、右から左の、記号の付いたまとまりがある：Chrome は、23 字までなら記号の見えない位置を、基の字より
    /// 間 1 つ分だけ先に置き、24 字からは置かないことがある（字の混ざり方で変わる）。長さの端に来る記号なら、文がその分だけ横にずれる。sumie は、いつも
    /// 23 字までの方（既知の差）
    Crowded,
    /// 1 文だけの文書で測れば合う：Chrome は、同じ文書のほかの文が作った、ごく近い大きさの書体を使い回す
    Neighbor,
}

/// 理由つきの文の、ふだんの数：埋め込む書体の 25,200 文と、システムの書体の 15,120 文（どちらも種 1〜12）での数。ない理由は 0。規則が壊れると、違いが
/// これらの理由に紛れて増えることがあるので、[`most`] を超えたら誤りにする（`--svg` の文は、理由の起きる形をねらって書くので、見ない）。
const USUAL: [(Reason, f64, f64); 12] = [
    (Reason::Matrix, 177.0, 60.0),
    (Reason::Edge, 7.0, 0.0),
    (Reason::Shifted, 71.0, 0.0),
    (Reason::Pulled, 18.0, 0.0),
    (Reason::Renumbered, 5.0, 0.0),
    (Reason::Varied, 501.0, 120.0),
    (Reason::Halved, 14.0, 1249.0),
    (Reason::Veiled, 1.0, 9.0),
    (Reason::Fallback, 0.0, 33.0),
    (Reason::Colored, 384.0, 0.0),
    (Reason::Adjusted, 198.0, 4.0),
    (Reason::Neighbor, 4.0, 0.0),
];
/// [`USUAL`] を数えた文の数。
const COUNTED: [f64; 2] = [25_200.0, 15_120.0];

/// 丸めの間違い方の全部に、見分けられる文があることを求める、文の数（`--count`）の下限。
const ENOUGH: usize = 20 * WAYS as usize;

/// 割合 `rate` の違いが `count` 文に出てよい数：平均に、ばらつき（平方根）の 4 倍と 2 を足したもの。
fn most(rate: f64, count: usize) -> usize {
    let mean = rate * count as f64;
    (mean + 4.0 * mean.sqrt() + 2.0) as usize
}

/// Chrome の変形の数の読み方に合う丸め（単精度で 1 桁ずつ）。
fn chrome_number(v: f64) -> f64 {
    let text = v.abs().to_string();
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let digit = |c: char| c.to_digit(10).unwrap_or(0) as f32;
    let whole = whole.chars().fold(0.0f32, |x, c| x * 10.0 + digit(c));
    let (mut sum, mut unit) = (0.0f32, 1.0f32);
    for c in part.chars() {
        unit *= 0.1;
        sum += digit(c) * unit;
    }
    f64::from(whole + sum).copysign(v)
}

/// 数を [`chrome_number`] で読んだ変形。
fn heard(s: &Sample) -> [f64; 4] {
    let list = s.transform.as_ref().and_then(|v| linear(v, &chrome_number));
    list.unwrap_or_else(|| s.matrix.map(chrome_number))
}

/// Chrome の読んだ変形と同じ倍率の変形：[`heard`] の倍率も単精度にする（ちょうど 1 になるかどうかが、これで決まる）。
fn chrome_matrix(s: &Sample) -> [f64; 4] {
    let norm = heard(s).iter().map(|v| v * v).sum::<f64>();
    let scale = f64::from((norm / 2.0).sqrt() as f32);
    [scale, 0.0, 0.0, scale]
}

/// `slack` を超えた分。数でなければ、限りなく外れているとみる（`f64::max` は NaN を捨てるので、先に見る）。
fn over(v: f64, slack: f64) -> f64 {
    let v = v.abs() - slack;
    if v.is_nan() { f64::INFINITY } else { v.max(0.0) }
}

/// 字 1 つの、いちばん大きい差（DOM の丸めの分を除く）。`d` の始めと終わりは左右の順。`first` はかけらのいちばん左の字、`alone` は 1 字だけのかけら、`across` は、送りの長さで動かない
/// もの（回転と、かけらの頭か、回していない字の縦の位置）だけを見る。
fn gap(c: &TextCell, d: &DomChar, first: bool, alone: bool, across: bool) -> f64 {
    let s = c.scale;
    let floor = |v: f64| (f64::from((v * s) as f32) * 64.0).floor() / 64.0 / s;
    let ceil = |v: f64| (f64::from((v * s) as f32) * 64.0).ceil() / 64.0 / s;
    let (a, b) = match (c.to < c.from, alone) {
        (false, _) => (c.from, c.to),
        // 負の幅：1 字だけのかけらは点、2 字以上は左右を入れ替える
        (true, true) => (c.from, c.from),
        (true, false) => (c.to, c.from),
    };
    let (from, to) = (floor(a), if a == b { floor(a) } else { ceil(b) });
    let (cos, sin) = (c.rotate.to_radians().cos(), c.rotate.to_radians().sin());
    let point = |u: f64| [c.origin[0] + c.stretch * u * cos, c.origin[1] + u * sin];
    let tick = 1.0 / 64.0 / s;
    // 負の幅で左右を入れ替えた字の始めは、字の終わり
    let head = first && (alone || c.to >= c.from);
    let slack = [if head { 0.0 } else { c.stretch * tick }, if head { 0.0 } else { tick }];
    let (p, q) = (point(from), point(to));
    let turn = (c.rotate - d.rotation).rem_euclid(360.0);
    let turn = over(turn.min(360.0 - turn), 0.0);
    let level = over(p[1] - d.start[1], slack[1]).max(over(q[1] - d.end[1], tick));
    if across {
        // 回した字でも、かけらの頭は動かない（幅が負なら、始まりと終わりのどちらか）
        let head = || (c.origin[1] - d.start[1]).abs().min((c.origin[1] - d.end[1]).abs());
        return turn.max(if c.rotate == 0.0 { level } else { over(if first { head() } else { 0.0 }, tick) });
    }
    let along = over(p[0] - d.start[0], slack[0]).max(over(q[0] - d.end[0], c.stretch * tick));
    turn.max(level).max(along)
}

/// 比べ方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Strict,
    /// 負の幅の字は、1 字だけのかけらとしても、続きの字としてもよい（かけらの切れ目がずれているとき）
    Loose,
    /// [`Reason::Renumbered`] の字を比べない
    Skip,
    /// この番号より前の字だけを比べる
    Before(u32),
    /// 送りの長さで動かないものだけを比べる
    Across,
}

/// [`Reason::Renumbered`] の起きるまとまり：残りのすぐ後ろで区切りが替わるかけらの、残りから終わりまで。
fn renumbered(cells: &[TextCell]) -> Vec<bool> {
    let mut on = false;
    let mut out = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        if c.head {
            on = c.tail && !c.last && cells.get(i + 1).is_some_and(|n| n.run != c.run);
        }
        out.push(on);
    }
    out
}

/// まとまり `x` の中の、`i` 番目の字の持ち分：Chrome の DOM は、まとまりの幅を、中の書記素（UAX #29）の数で等しく分ける（合字の中の字が
/// これで、`heads` は書記素の頭の字）。書記素が 1 つならそのまま。右から左では、右の端から分ける。
fn part(x: &TextCell, heads: &[bool], i: usize) -> TextCell {
    let (from, to) = (x.chars[0] as usize, x.chars[1] as usize);
    let count = |to: usize| 1 + heads[from + 1..to].iter().filter(|&&h| h).count();
    let (k, n) = (count(i + 1) - 1, count(to));
    let at = |k: usize| x.from + (x.to - x.from) * k as f64 / n as f64;
    let (left, right) = if back(x) { (n - 1 - k, n - k) } else { (k, k + 1) };
    if n == 1 {
        *x
    } else {
        TextCell { from: at(left), to: at(right), head: x.head && k == 0, last: x.last && k + 1 == n, ..*x }
    }
}

/// DOM の字の答えを、始めが左の端になるようにしたもの（右から左の字の始めは、右の端）。
fn sided(c: &TextCell, d: &DomChar) -> DomChar {
    if back(c) { DomChar { start: d.end, end: d.start, ..d.clone() } } else { d.clone() }
}

/// 書記素の頭の字か。Chrome は、組みの区切りごとに数える（区切りの境が、書記素の途中に来ることがある）。
fn grapheme_heads(cells: &[TextCell], w: &Walked) -> Vec<bool> {
    let mut out = vec![false; w.chars.len()];
    for run in cells.chunk_by(|a, b| a.run == b.run) {
        let (from, to) = (run[0].chars[0] as usize, run[run.len() - 1].chars[1] as usize);
        // 数えない口なので、誤りにはならない
        let _ = unicode_clusters(&w.chars[from..to], &mut |at, _| out[from + at as usize] = true);
    }
    out
}

/// まとまりごとの、そこへずれを伝えうる、いちばん大きい横の伸び（1 以上）：`x` を書いた字から、次の `x` を書いた字まで。
fn reach(cells: &[TextCell], w: &Walked) -> Vec<f64> {
    let placed = |c: &TextCell| {
        let at = c.chars[0];
        c.head && w.spans.iter().any(|s| s.from <= at && at < s.to.min(s.from + s.lists[0].len() as u32))
    };
    let mut out: Vec<f64> = Vec::new();
    let mut from = 0;
    for (i, c) in cells.iter().enumerate() {
        if placed(c) {
            from = i;
        }
        let wide = if i > from { c.stretch.max(out[i - 1]) } else { c.stretch.max(1.0) };
        out.push(wide);
        out[from..].fill(wide);
    }
    out
}

/// 文 1 つの、いちばん大きい差（[`widened`] に収まる字を除く）と、その字。`ticks` は、許す 1/64 px の目盛りの数（横の伸びを掛ける。0 なら厳しく比べる）。
fn worst(cells: &[TextCell], w: &Walked, d: &DomText, look: Look, ticks: f64) -> (f64, usize) {
    let units: usize = w.chars.iter().map(|c| c.len_utf16()).sum();
    if units != d.chars.len() {
        return (f64::INFINITY, 0);
    }
    let skip = if look == Look::Skip { renumbered(cells) } else { vec![false; cells.len()] };
    let wide = reach(cells, w);
    let heads = grapheme_heads(cells, w);
    let mut out = (0.0, 0);
    let mut unit = 0;
    for (i, c) in w.chars.iter().enumerate() {
        let found = cells.iter().position(|x| x.chars[0] as usize <= i && i < x.chars[1] as usize);
        let v = found.map_or(f64::INFINITY, |no| {
            let (x, d) = (&part(&cells[no], &heads, i), &sided(&cells[no], &d.chars[unit]));
            // 右から左では、いちばん左の書記素の頭の字
            let lead = if back(x) { heads[i] } else { x.chars[0] as usize == i };
            let (first, alone) = (leftmost(x) && lead, x.piece_chars == 1);
            // 見えない U+200C だけのまとまりが、DOM では、回さずに、かけらの終わりか次のかけらの頭にあることがある（合字の後ろ・節の境の残りの後ろ・
            // 前へ動く記号のある音節の前）
            let still = w.chars[i] == '\u{200c}' && d.rotation == 0.0 && d.start == d.end;
            let end = [x.origin[0] + x.stretch * x.width, x.origin[1]];
            let next = cells[no + 1..].iter().find(|c| c.head).map_or(end, |c| c.origin);
            let far = |at: [f64; 2], k: usize| over(at[k] - d.start[k], wide[no] / 64.0 / x.scale);
            let along = |at| if look == Look::Across { 0.0 } else { far(at, 0) };
            let next = along(next).max(far(next, 1));
            if still && x.rotate != 0.0 {
                return along(end).max(far(end, 1)).min(next);
            }
            let v = match look {
                Look::Skip if skip[no] => 0.0,
                Look::Before(end) if i as u32 >= end => 0.0,
                Look::Loose => gap(x, d, first, true, false).min(gap(x, d, first, false, false)),
                _ => gap(x, d, first, alone, look == Look::Across),
            };
            let v = over(v, ticks * wide[no] / 64.0 / x.scale);
            let v = if still && x.from == x.to { v.min(next) } else { v };
            // 横の伸びは、縦の位置と回転を変えない
            if look != Look::Across && v < widened(x) { 0.0 } else { v }
        });
        if v > out.0 {
            out = (v, i);
        }
        unit += c.len_utf16();
    }
    out
}

/// 字形のないかけらの字が m 個（2 以上）あるときの、Chrome の並べ方：後ろの切れ目が m − 1 個消える（[`Reason::Shifted`]）。
fn fuse(cells: &[TextCell], w: &Walked) -> Vec<TextCell> {
    let mut out: Vec<TextCell> = Vec::new();
    let (mut bare, mut gone, mut joins) = (0u32, 0, false);
    for c in cells {
        let mut c = *c;
        let hard = w.nodes.contains(&c.chars[0]) || written(w, c.chars[0]);
        // 前のかけらに続くか（続くかけらの、2 つ目からのまとまりも）
        joins = if c.head { !hard && bare > gone + 1 } else { joins };
        if c.head && c.tail && c.last {
            bare += c.chars[1] - c.chars[0];
        } else if c.head && joins {
            gone += 1;
        }
        if joins && let Some(p) = out.last() {
            let far = c.to - c.from;
            c = TextCell {
                origin: p.origin,
                rotate: p.rotate,
                stretch: p.stretch,
                from: p.to,
                to: p.to + far,
                head: false,
                ..c
            };
        }
        out.push(c);
    }
    out
}

/// 幅が 1/64 px の境のすぐ近くのかけら：切り上げを反対の側へ 1 目盛り動かすための、終わりのまとまりの頭の字と、足す長さ。1/65,536 px に切った
/// 送りは、256 px までなら単精度でも誤差なしに足せる。その先は、2 つ目から 1 つ足すごとに、幅の最後の桁の半分まで動く。Chrome はほかに、書体の送り
/// （1/65,536 px に切り捨てる）とカーニング（四捨五入する）を別々に丸めるので、字ごとに 1/65,536 px まで動く。色の表を持つ書体では、書体の 1 単位の
/// 長さ（1/64 px に切り捨てた大きさから決める）も 1/65,536 の 1/64 px に丸めるので、送りの単位の数だけ、その半分が積もる。
fn edges(fonts: &Fonts, cells: &[TextCell]) -> Vec<(u32, f64)> {
    let (mut out, mut own, mut count, mut units) = (Vec::new(), None, 0.0, 0.0);
    let mut long = 0.0;
    for c in cells {
        long = if rightmost(c) { c.to } else { long };
        count += 1.0;
        units += if fonts.colored(c) { (c.to - c.from).abs() / c.unit } else { 0.0 };
        // 幅のないまとまりに足すと、負の幅になりうる
        own = if c.tail || c.to == c.from { own } else { Some(c.chars[0]) };
        if !c.last {
            continue;
        }
        let width = (long * c.scale) as f32;
        let ticks = f64::from(width) * 64.0;
        let half = if width.abs() > 256.0 { f64::from(width.abs().next_up() - width.abs()) * 32.0 } else { 0.0 };
        let drift = (count - 1.0) * half + (count + 0.5) / 1024.0 + units / 131_072.0;
        let over = ticks - ticks.round();
        if let Some(at) = own.filter(|_| ticks != 0.0 && over.abs() < drift) {
            let past = if over > 0.0 { -0.01 } else { 0.01 };
            out.push((at, (past - over) / 64.0 / c.scale));
        }
        (own, count, units) = (None, 0.0, 0.0);
    }
    out
}

/// 境の近くのかけらのどれかを 1 目盛り動かすと、合うか（組み合わせを全部試す）。
fn near_with_edges(fonts: &Fonts, w: &Walked, d: &DomText, matrix: [f64; 4], near: f64) -> Result<bool, String> {
    let all = edges(fonts, &lay_with(fonts, w, matrix, &[])?);
    for mask in 1..1u32 << all.len().min(12) {
        let on: Vec<_> =
            all.iter().enumerate().filter(|(i, _)| *i < 12 && mask >> i & 1 != 0).map(|(_, &e)| e).collect();
        if worst(&lay_with(fonts, w, matrix, &on)?, w, d, Look::Strict, 0.0).0 < near {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 字形のないかけら（前の節から続くまとまりの残りだけのもの）の字。
fn bare_chars(cells: &[TextCell]) -> Vec<u32> {
    let bare = cells.iter().filter(|c| c.tail && c.head && c.last);
    bare.flat_map(|c| c.chars[0]..c.chars[1]).collect()
}

/// `s` から、節の境をまたいだまとまりの残りの字を全部抜いた文（[`Reason::Shifted`]・[`Reason::Renumbered`] の起きない形）。残りは、書いた行列で並べた
/// ときにできるものも、Chrome の読み方の行列で並べたときにできるものも抜く。
fn relieve(fonts: &Fonts, mut s: Sample) -> Result<Sample, String> {
    loop {
        let w = s.walk()?;
        let mut cells = lay(fonts, &w, s.matrix)?;
        cells.extend(lay(fonts, &w, chrome_matrix(&s))?);
        cells.retain(|c| c.tail);
        if cells.is_empty() {
            return Ok(s);
        }
        drop_cells(&mut s.root, &w, &cells);
    }
}

/// 文から、まとまり `cells` の字（空白のほか）を抜く。
fn drop_cells(root: &mut Elem, w: &Walked, cells: &[TextCell]) {
    drop_chars(root, w, cells.iter().flat_map(|c| c.chars[0]..c.chars[1]));
}

/// 文から、番号 `chars` の字（空白のほか）を抜く。
fn drop_chars(root: &mut Elem, w: &Walked, chars: impl Iterator<Item = u32>) {
    change_chars(root, w, chars, None);
}

/// 文の、番号 `chars` の字（空白のほか）を `into` に替える（なければ抜く）。
fn change_chars(root: &mut Elem, w: &Walked, chars: impl Iterator<Item = u32>, into: Option<char>) {
    /// 空白でない字を頭から数えて、`found` にある番号の字を替える。
    fn go(e: &mut Elem, found: &BTreeSet<usize>, into: Option<char>, at: &mut usize) {
        // 描かない要素の字は、番号に数えない
        if e.css.iter().rev().find(|c| c.0 == "display").is_some_and(|c| c.1 == "none") {
            return;
        }
        for k in &mut e.kids {
            match k {
                Kid::Elem(e) => go(e, found, into, at),
                Kid::Text(t) => {
                    let change = |c: char| {
                        *at += usize::from(c != ' ');
                        if c == ' ' || !found.contains(at) { Some(c) } else { into }
                    };
                    *t = t.chars().filter_map(change).collect();
                }
            }
        }
    }
    let count = |i: u32| w.chars[..=i as usize].iter().filter(|&&c| c != ' ').count();
    go(root, &chars.map(count).collect(), into, &mut 0);
}

/// 字の文字の種類（Script_Extensions）。決まった種類のない字（共通・受け継ぐ）では空。
fn scripts(c: char) -> Vec<[u8; 4]> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    unicode_describe(c, &mut |bytes| out.push(bytes.to_vec()));
    // 分類・結合の順・種類・種類の数・種類の並び
    let count = usize::from(out[3][0]);
    let tags = out[4..4 + count].iter().filter_map(|t| t.as_slice().try_into().ok());
    tags.filter(|t| !matches!(t, b"Zyyy" | b"Zinh")).collect()
}

/// 前の字に付くのに、その前の（種類の決まった）字と文字の種類が違う字。
fn foreign(w: &Walked) -> Vec<bool> {
    let mut out = vec![true; w.chars.len()];
    // 数えない口なので、誤りにはならない
    let _ = unicode_clusters(&w.chars, &mut |at, _| out[at as usize] = false);
    let mut last: Vec<[u8; 4]> = Vec::new();
    for (i, on) in out.iter_mut().enumerate() {
        let own = scripts(w.chars[i]);
        *on = *on && !own.is_empty() && !last.is_empty() && !own.iter().any(|t| last.contains(t));
        if !own.is_empty() && !*on {
            // 種類をいくつも持つ字（ラテンにもカナにも付く記号など）は、前の字と同じ種類だけに絞る
            let both: Vec<_> = own.iter().copied().filter(|t| last.contains(t)).collect();
            last = if both.is_empty() { own } else { both };
        }
    }
    out
}

/// 要素とその中の要素の全部に、`change` をかける。
fn each(e: &mut Elem, change: &dyn Fn(&mut Elem)) {
    change(e);
    for k in &mut e.kids {
        if let Kid::Elem(inner) = k {
            each(inner, change);
        }
    }
}

/// 文 1 つの答え合わせ。
enum Verdict {
    /// 合った（いちばん大きい差と、外接の箱）
    Near(f64, Sides),
    /// 理由と、いちばん大きい差
    Known(Reason, f64),
    /// 差と、その字の番号
    Bad(f64, usize),
}

/// 送りの箱の左右と、Chrome の外接の箱の左右の比べ。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Sides {
    /// 回転がある（箱に高さがいる）か、幅のあるかけらがないか、2 px より小さい字がある（Chrome の箱の高さは丸めた px なので、0 になって箱が消える）
    Skipped,
    Same,
    /// Chrome の箱の方が広い。Chrome の箱は送りの箱と字の形の和なので、`f`・`j`・記号・負の間の文でふつうに起きる（和を取るのは木の仕事）
    Wider,
    /// 送りの箱が Chrome の箱からはみ出した（その量）
    Outside(f64),
}

/// いちばん大きい横の伸び（1 以上）。
fn widest(cells: &[TextCell]) -> f64 {
    cells.iter().map(|c| c.stretch).fold(1.0, f64::max)
}

/// `textLength` で伸ばした字の、伸びた単精度の誤差（Chrome の位置は単精度で、400 px で 3e-5）の上限。伸びの倍率と、字の位置の大きさ（負の字の間で、
/// 今の長さより遠くへ出た字は、倍率よりさらに広がる）で決める。
fn widened(c: &TextCell) -> f64 {
    if c.stretch > 1.0 { (c.stretch * 2.5e-4).max(c.origin[0].abs() * 1e-5) } else { 0.0 }
}

/// 送りと大きさの丸め方の違い（[`Reason::Varied`]・[`Reason::Colored`]・[`Reason::Adjusted`]）で、まとまりごとに、幅が違ってよい量。`main` は
/// [`mains`]。
fn roundings(fonts: &Fonts, cells: &[TextCell], w: &Walked, main: &[TextCell]) -> Vec<f64> {
    let cut = |px: f64| (px - (px * 64.0).floor() / 64.0) / px;
    let of = |c: &TextCell| {
        let span = &w.spans[w.owners[c.chars[0] as usize] as usize];
        // 足した間は、大きさによらない
        let wide = (c.to - c.from).abs() + span.letter.abs() + span.word.abs();
        let varied = if c.varied { c.unit * f64::from(c.glyphs) / 2.0 } else { 0.0 };
        let colored = if fonts.colored(c) && c.px > 0.0 { wide * cut(c.px) } else { 0.0 };
        if c.grow == 1.0 || c.small || c.px <= 0.0 {
            return varied + colored;
        }
        // 書体の寸法の終わりの桁で、大きさの切り捨てが 0.01 px 変わる。`ch-width` と `ic-width` の倍率は主な書体の送りで決まるので、可変の書体では、
        // 送りを整数に丸めた分だけ違う（倍率を掛けたあとの送りは、書いた値 × 文字の大きさ）
        let first = main.iter().find(|m| m.chars[0] == c.chars[0]).filter(|m| m.varied);
        let ratio = match (span.set.values.adjust, first) {
            ((3 | 4, v), Some(m)) if v > 0.0 => m.unit / 2.0 / (v * span.size),
            _ => 0.0,
        };
        varied + colored + wide * (0.01 / c.px + ratio)
    };
    cells.iter().map(of).collect()
}

/// `font-size-adjust` の倍率が送りで決まる文（`ch-width`・`ic-width`）の、どの字も主な書体で描いた並べ方。ほかの文では空。
fn mains(fonts: &Fonts, s: &Sample, w: &Walked, matrix: [f64; 4]) -> Result<Vec<TextCell>, String> {
    if !w.spans.iter().any(|s| matches!(s.set.values.adjust, (3 | 4, v) if v > 0.0)) {
        return Ok(Vec::new());
    }
    lay(fonts, &retest::with_n(s, w, None)?.walk()?, matrix)
}

/// [`roundings`] の分だけ、字の位置がずれてよい量。その字がなければ 0。
fn rounded(cells: &[TextCell], roundings: &[f64]) -> f64 {
    let sum: f64 = roundings.iter().sum();
    let ticks = cells.iter().filter(|c| c.head).map(|c| 1.0 / 64.0 / c.scale).sum::<f64>();
    if sum > 0.0 { (sum + ticks) * widest(cells) } else { 0.0 }
}

/// カーニングの半単位（[`Reason::Halved`]）でずれてよい量。`kern`・`kerx` を持つ書体の、カーニングを切っていない字も、横にずらした字もなければ 0。
/// 回した字では、始まりと向きの両方が動く。
fn halved(fonts: &Fonts, cells: &[TextCell], w: &Walked) -> f64 {
    let moved = || cells.iter().filter(|c| c.offset[0] != 0.0 || kerned(fonts, w, c));
    let half = |c: &TextCell| if c.rotate == 0.0 { c.unit / 2.0 } else { c.unit };
    let ticks = moved().filter(|c| c.head).take(3).map(|c| 1.0 / 64.0 / c.scale).sum::<f64>();
    (moved().map(half).fold(0.0, f64::max) + ticks) * widest(cells)
}

/// Chrome の書体 `f` が、名前（小文字）`name` の書体か。可変の書体の名前には、`_` と軸の値か太さの名前が続く（`HelveticaNeue` を `Helvetica` と
/// 取り違えないように、`_` まで見る）。`system-ui` の太字の名前は `.SFNS-Bold` なので、斜体かどうかだけを見る。
fn is_face(f: &DomFont, name: &str) -> bool {
    let own = f.post_script.to_ascii_lowercase();
    let own = own.split('_').next().filter(|o| *o == name || o.starts_with(".sfns-")).unwrap_or(&own);
    let slanted = |n: &str| n.strip_prefix(".sfns-").map(|style| style.ends_with("italic"));
    own == name || slanted(own).is_some() && slanted(own) == slanted(name)
}

/// 使った書体の名前（小文字）：sumie・Chrome。
fn font_names_of(fonts: &Fonts, cells: &[TextCell], d: &DomText) -> (BTreeSet<String>, BTreeSet<String>) {
    let ours: BTreeSet<_> =
        cells.iter().filter(|c| c.glyphs > 0).map(|c| fonts.names[c.face as usize].clone()).collect();
    let own = |f: &DomFont| ours.iter().find(|o| is_face(f, o)).cloned();
    let theirs = d.fonts.iter().map(|f| own(f).unwrap_or_else(|| f.post_script.to_ascii_lowercase())).collect();
    (ours, theirs)
}

/// [`rounded`] と [`halved`] の量は、許す（字の位置は 1/64 px の目盛りに広げた値なので、合って見えても、箱の幅が 1 目盛り違うことがある）。
fn sides(fonts: &Fonts, cells: &[TextCell], w: &Walked, d: &DomText) -> Sides {
    let slack = rounded(cells, &roundings(fonts, cells, w, &[])) + halved(fonts, cells, w);
    let tiny = |s: &Span| s.from < s.to && s.size * cells[0].scale < 2.0;
    if cells.iter().any(|c| c.rotate != 0.0) || w.spans.iter().any(tiny) {
        return Sides::Skipped;
    }
    let boxes = cells.iter().filter(|c| c.head && c.width > 0.0);
    let ends = boxes.map(|c| (c.origin[0], c.origin[0] + c.stretch * c.width));
    let Some((from, to)) = ends.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else { return Sides::Skipped };
    let (left, right) = (d.bbox[0] - from, to - d.bbox[0] - d.bbox[2]);
    // 端のかけらの幅が 1/64 px の境にあれば、1 目盛りは違ってよい
    let tick = if !edges(fonts, cells).is_empty() { widest(cells) / 64.0 / cells[0].scale } else { 0.0 };
    if left.max(right) >= NEAR + tick + slack {
        Sides::Outside(left.max(right))
    } else if left.min(right) <= -NEAR {
        Sides::Wider
    } else {
        Sides::Same
    }
}

/// 字 `i` に、[`LISTS`] の `list` 番目の属性の値が書いてあるか。
fn listed(w: &Walked, i: u32, list: usize) -> bool {
    w.spans.iter().any(|s| (s.from..s.to).contains(&i) && i < s.from + s.lists[list].len() as u32)
}

/// 字 `i` に `x` か `y` が書いてあるか。
fn written(w: &Walked, i: u32) -> bool {
    listed(w, i, 0) || listed(w, i, 1)
}

/// 画面への倍率：√((a² ＋ b² ＋ c² ＋ d²) ÷ 2)（成分は単精度）で、1 のすぐ近くは 1（architecture.md §7.2。ライブラリの式とは別に書く）。
fn own_scale(s: &Sample) -> f64 {
    if s.precise { 1.0 } else { matrix_scale(s.matrix) }
}

fn matrix_scale(matrix: [f64; 4]) -> f64 {
    let norm: f64 = matrix.iter().map(|&v| f64::from(v as f32).powi(2)).sum();
    let scale = (norm / 2.0).sqrt();
    if (scale - 1.0).abs() < 4.3e-8 { 1.0 } else { scale }
}

/// 変形のいちばん大きい伸び（特異値の大きい方）：ユーザー単位の差が、画面で何 px まで見えるか。縦と横の伸びが違えば、[`matrix_scale`] より大きい。
fn on_screen(matrix: [f64; 4]) -> f64 {
    let [a, b, c, d] = matrix;
    let (sum, area) = (a * a + b * b + c * c + d * d, a * d - b * c);
    ((sum + (sum * sum - 4.0 * area * area).max(0.0).sqrt()) / 2.0).sqrt()
}

/// DOM に出ない値（倍率・字の大きさ・かけらの幅・字形の原点）が、決めた式と、DOM と比べる送りの箱に合わない、始めのまとまりの字。
fn uneven(cells: &[TextCell], s: &Sample, w: &Walked) -> Option<usize> {
    let scale = matrix_scale(s.matrix);
    let close = |a: f64, b: f64| over(a - b, 1e-9 * (1.0 + b.abs())) == 0.0;
    let fits = |c: &TextCell| {
        let span = &w.spans[w.owners[c.chars[0] as usize] as usize];
        // 3 は `geometricPrecision`
        let (size, scale) = (span.size, if span.set.values.rendering == 3 { 1.0 } else { scale });
        let small = f64::from(size as f32 * scale as f32 * 0.7).round();
        let px = if c.small { small } else { own_px(size, scale, c.grow) };
        // 送りと間は 1/65,536 px の倍数なので、倍率で割って掛け戻した誤差は、丸めると消える。倍数から離れているのは、切らずに足す `trak` があるとき
        let steps = c.to * scale * 65536.0;
        let steps = if (steps - steps.round()).abs() < 1e-3 { steps.round() } else { steps };
        let wide = f64::from((steps / 65536.0) as f32);
        let (sin, cos) = c.rotate.to_radians().sin_cos();
        let (u, v) = (c.from + c.offset[0], c.offset[1]);
        let start = [c.origin[0] + c.stretch * (u * cos - v * sin), c.origin[1] + u * sin + v * cos];
        close(c.scale, scale)
            && close(c.px, px)
            && close(c.size * scale, px)
            && (!rightmost(c) || close(c.width * scale, (wide * 64.0).ceil() / 64.0))
            && c.glyph.map_or(c.tail, |g| !c.tail && close(g[0], start[0]) && close(g[1], start[1]))
    };
    cells.iter().find(|c| !fits(c)).map(|c| c.chars[0] as usize)
}

/// [`Reason::Veiled`] の見えない字。
fn is_veil(c: char) -> bool {
    matches!(c, '\u{200b}' | '\u{200c}')
}

/// 見えない字のすぐ前か後ろに、カーニングか合字を切っていない字があるか（全部切ってあれば、[`Reason::Veiled`] は起きない）。
fn joined(w: &Walked) -> bool {
    let on = |i: usize| {
        let set = &w.spans[w.owners[i] as usize].set;
        let named = |tag: &[u8; 4]| [b"kern", b"calt", b"liga"].contains(&tag) || tag.ends_with(b"lig");
        // カーニングの 2 は `none`、合字の 4 組（2 ビットずつ）の 2 は切る
        set.values.kerning != 2 || set.values.variants & 0xff != 0xaa || set.features.iter().any(|f| named(&f.0))
    };
    let near = |i: usize| i.saturating_sub(1)..(i + 2).min(w.chars.len());
    (0..w.chars.len()).filter(|&i| is_veil(w.chars[i])).any(|i| near(i).any(on))
}

/// 字 `i` が、縮めた大文字にする小文字か。
fn shrinks(w: &Walked, i: usize) -> bool {
    w.chars[i].is_lowercase() && w.spans[w.owners[i] as usize].set.caps != 0
}

/// プロポーショナルにする全角空白。
fn wide_space(w: &Walked, c: &TextCell) -> bool {
    let at = c.chars[0] as usize;
    let set = &w.spans[w.owners[at] as usize].set;
    let on = set.values.variants >> 23 & 1 == 1 || set.features.iter().any(|f| f.0 == *b"pwid" && f.1 != 0);
    on && w.chars[at] == '\u{3000}'
}

/// 文 1 つを答え合わせする。送りの幅だけの理由は、[`fitted`] で確かめる。
fn judge(fonts: &Fonts, s: &Sample, d: &DomText) -> Result<Verdict, String> {
    let found = reason_of(fonts, s, d)?;
    Ok(match (&found, fitted(fonts, s, d, &found)?) {
        (&Verdict::Known(_, v), Fit::Bad) => Verdict::Bad(v, 0),
        _ => found,
    })
}

/// 送りの幅だけの理由で許した差が、画面で [`WIDE`] 以上なら、違ってよいまとまりの幅を Chrome の答えに当てはめて、ほかの全部が合うかを確かめる
/// （[`fit`]）。それより小さい差と、ほかの理由は、確かめない。
fn fitted(fonts: &Fonts, s: &Sample, d: &DomText, found: &Verdict) -> Result<Fit, String> {
    let seen = on_screen(s.matrix);
    let widths =
        |r| matches!(r, Reason::Varied | Reason::Halved | Reason::Colored | Reason::Fallback | Reason::Adjusted);
    if !matches!(*found, Verdict::Known(r, v) if widths(r) && v * seen >= WIDE) {
        return Ok(Fit::Good);
    }
    let w = &s.walk()?;
    // かけらの長さは 1/64 px に切り上げた値しか見えないので、かけらの多い文では、正しい並べ方でも半 px ほど残る
    let near = WIDE * 0.75 / seen;
    let mut out = Fit::Bad;
    for matrix in [s.matrix, chrome_matrix(s)] {
        match fit::fits(fonts, s, d, matrix, &limits(fonts, s, w, d, matrix)?, near)? {
            Fit::Good => return Ok(Fit::Good),
            Fit::Unsure => out = Fit::Unsure,
            Fit::Bad => {}
        }
    }
    Ok(out)
}

/// 送りの幅が Chrome と違ってよい量（ユーザー単位）を、まとまりごとに。違う書体で描いた字と、大きさが違ってよい字は、いくらでも。
fn limits(fonts: &Fonts, s: &Sample, w: &Walked, d: &DomText, matrix: [f64; 4]) -> Result<fit::Limits, String> {
    let cells = lay(fonts, w, matrix)?;
    let mut out = fit::Limits::new();
    let roundings = roundings(fonts, &cells, w, &mains(fonts, s, w, matrix)?);
    for (c, rounding) in cells.iter().zip(roundings) {
        let half = if c.rotate == 0.0 { c.unit / 2.0 } else { c.unit };
        let halved = if c.offset[0] != 0.0 || kerned(fonts, w, c) { half } else { 0.0 };
        out.insert(c.chars[0], rounding + halved);
    }
    let sized = cells.iter().copied().filter(|c| unlike(fonts, w, c)).chain(oversized(fonts, s, w, &cells)?);
    let odd = replaced(fonts, s, w, d, &cells)?.into_iter().chain(sized);
    out.extend(odd.map(|c| (c.chars[0], f64::INFINITY)));
    Ok(out)
}

/// `font-size-adjust` を書いた所の、Chrome の幅が違ってよいまとまりか：埋め込んだ書体では、色の表か `opsz` の軸を持つもの・2 つ目からのもの・
/// 太さ 501〜599 のもの。システムの書体では、`system-ui` の 501〜599（Chrome は、太字に合成した字で x の高さを測ることがある）。
fn unlike(fonts: &Fonts, w: &Walked, c: &TextCell) -> bool {
    let set = &w.spans[w.owners[c.chars[0] as usize] as usize].set;
    let bold = set.weight > 500.0 && set.weight < 600.0;
    let own = |k: &Kind| {
        let first = set.families.first().is_some_and(|f| f.0 == k.family);
        k.colored || !first || bold || c.varied || k.optical && !set.values.fixed_optical
    };
    let ui = || bold && fonts.names[c.face as usize].starts_with(".sfns-");
    set.values.adjust.0 != 0 && if fonts.kinds.is_empty() { ui() } else { own(&fonts.kinds[c.face as usize]) }
}

/// `font-size-adjust` を書いた所の、並びに書いていない書体で補った字（システムの書体。埋め込んだ書体では、[`unlike`] で見る）。
fn oversized(fonts: &Fonts, s: &Sample, w: &Walked, cells: &[TextCell]) -> Result<Vec<TextCell>, String> {
    let sized = |c: &TextCell| w.spans[w.owners[c.chars[0] as usize] as usize].set.values.adjust.0 != 0;
    if !fonts.kinds.is_empty() || !cells.iter().any(sized) {
        return Ok(Vec::new());
    }
    Ok(unlisted(fonts, s, w, cells)?.into_iter().filter(sized).collect())
}

/// カーニングの表を持つ書体の、カーニングを切っていない字か。
fn kerned(fonts: &Fonts, w: &Walked, c: &TextCell) -> bool {
    let set = &w.spans[w.owners[c.chars[0] as usize] as usize].set;
    // 2 は `none`。機能の札は、`font-kerning` より強い
    fonts.paired[c.face as usize] && (set.values.kerning != 2 || set.features.iter().any(|f| f.0 == *b"kern"))
}

fn reason_of(fonts: &Fonts, s: &Sample, d: &DomText) -> Result<Verdict, String> {
    let w = &s.walk()?;
    let lay = |matrix| lay_with(fonts, w, matrix, &[]);
    let cells = lay(s.matrix)?;
    if let Some(at) = uneven(&cells, s, w) {
        return Ok(Verdict::Bad(f64::INFINITY, at));
    }
    let (v, at) = worst(&cells, w, d, Look::Strict, 0.0);
    let near = NEAR.min(WIDE / 2.0 / on_screen(s.matrix));
    let read = lay(chrome_matrix(s))?;
    // 横の伸びも、送りの丸め方の違いも、縦の位置と回転は変えない
    let level = |cells: &[TextCell]| worst(cells, w, d, Look::Across, 0.0).0 < near;
    if v < near && level(&cells) {
        let found = [&cells, &read].map(|cells| sides(fonts, cells, w, d));
        return Ok(Verdict::Near(v, if matches!(found[0], Sides::Outside(_)) { found[1] } else { found[0] }));
    }
    // 並べ直しに使う倍率は道具が求めるので、ライブラリの倍率の式が違えば、ここで誤りにする
    let scales = (cells[0].scale, read[0].scale);
    if (scales.0 / scales.1 - 1.0).abs() > 1e-6 {
        return Ok(Verdict::Bad(v, at));
    }
    // 変形の数を Chrome の読み方で読んでも、倍率が 1 かどうかも、字の大きさも変わらないなら、読み方のせいにはできない
    let moved = heard(s).map(|v| v as f32) != s.matrix.map(|v| v as f32);
    let other = |a: &TextCell, b: &TextCell| a.px != b.px || (a.scale == 1.0) != (b.scale == 1.0);
    let moved = moved || cells.len() != read.len() || cells.iter().zip(&read).any(|(a, b)| other(a, b));
    // 外の `spacingAndGlyphs` は、内側の要素の中の差も、長さの比で広げる（`spacing` は広げない）
    let lengths = |any: bool| w.spans.iter().filter(move |s| s.length > 0.0 && (any || s.glyphs)).map(|s| s.length);
    let spread = lengths(false).fold(0.0, f64::max) / lengths(true).fold(f64::INFINITY, f64::min);
    let spread = if spread > 1.0 { spread } else { 1.0 };
    let chrome_read = if moved { worst(&read, w, d, Look::Strict, 0.0).0 } else { f64::INFINITY };
    if chrome_read < near && level(&read) {
        return Ok(Verdict::Known(Reason::Matrix, v));
    }
    let half = halved(fonts, &cells, w) * spread;
    if half > 0.0 && (v < near + half && level(&cells) || chrome_read < near + half && level(&read)) {
        return Ok(Verdict::Known(Reason::Halved, v));
    }
    let main = mains(fonts, s, w, s.matrix)?;
    let [slack, read_slack] =
        [&cells, &read].map(|cells| rounded(cells, &roundings(fonts, cells, w, &main)) * spread + half);
    let fits = slack > half && v < near + slack && level(&cells);
    if fits || read_slack > half && chrome_read < near + read_slack && level(&read) {
        let reason = match () {
            () if cells.iter().any(|c| fonts.colored(c)) => Reason::Colored,
            () if cells.iter().any(|c| c.varied) => Reason::Varied,
            () => Reason::Adjusted,
        };
        return Ok(Verdict::Known(reason, v));
    }
    let sized = cells.iter().any(|c| unlike(fonts, w, c)) || !oversized(fonts, s, w, &cells)?.is_empty();
    if sized && level(&cells) {
        return Ok(Verdict::Known(Reason::Adjusted, v));
    }
    let (ours, theirs) = font_names_of(fonts, &cells, d);
    // 書体の並びは同じで、主な書体の字形が、見えない字の分だけ多い
    let main = |f: &DomFont| {
        let own = cells.iter().filter(|c| is_face(f, &fonts.names[c.face as usize]));
        f.glyphs.saturating_sub(own.map(|c| u64::from(c.glyphs)).sum())
    };
    let more: u64 = d.fonts.iter().map(main).sum();
    let count = w.chars.iter().filter(|&&c| is_veil(c)).count() as u64;
    let small = (1..w.chars.len()).any(|i| is_veil(w.chars[i]) && shrinks(w, i - 1));
    if (small || (more > 0 && more <= count)) && joined(w) {
        return Ok(Verdict::Known(Reason::Veiled, v));
    }
    // 全角空白をプロポーショナルにする値：Chrome は、替わった字形を使わず、主な書体に戻って 1 em で描く（`system-ui` なら `trak` も付く）。使った書体の
    // 集まりは、ほかの字があると同じになる
    // 縮めた大文字の区切りでも、主な書体の空白は縮まない
    let back = |c: &TextCell| c.size * if c.small { 0.05 + 3.0 / 7.0 } else { 0.05 };
    let moved: f64 = cells.iter().filter(|c| wide_space(w, c)).map(back).sum();
    // 埋め込んだ書体では、Chrome が、渡していないシステムの書体に移ったときだけ
    let outside = theirs.iter().any(|t| !fonts.names.iter().any(|n| n == t));
    let swapped = if fonts.kinds.is_empty() { ours != theirs || v < near + slack + moved * spread } else { outside };
    if swapped && level(&cells) {
        return Ok(Verdict::Known(Reason::Fallback, v));
    }
    if foreign(w).contains(&true) {
        return Ok(Verdict::Known(Reason::Foreign, v));
    }
    if !crowded(&cells, w).is_empty() && level(&cells) {
        return Ok(Verdict::Known(Reason::Crowded, v));
    }
    // 残りの字は、Chrome の読み方の行列で並べたときだけできることがある（倍率がちょうど 1 になり、節の境で組みが続く）
    let known = tail_reason(&cells, w, d).or_else(|| tail_reason(&read, w, d));
    // 残りの後ろで増えた切り上げも 1 目盛りなので、境の近くの違いより先に見る（こちらは、残りを抜いた文で測り直す）
    if let Some(reason @ (Reason::Shifted | Reason::Renumbered)) = known {
        return Ok(Verdict::Known(reason, v));
    }
    for matrix in [s.matrix, chrome_matrix(s)] {
        if near_with_edges(fonts, w, d, matrix, near)? {
            return Ok(Verdict::Known(Reason::Edge, v));
        }
    }
    Ok(known.map_or(Verdict::Bad(v, at), |r| Verdict::Known(r, v)))
}

/// [`Reason::Crowded`] の元：24 字以上の `spacing` の `textLength` の中の、右から左のまとまりの、2 字目からの字。
fn crowded(cells: &[TextCell], w: &Walked) -> Vec<u32> {
    let long = |s: &Span| s.length > 0.0 && !s.glyphs && s.to - s.from >= 24;
    let within = |c: &TextCell| w.spans.iter().any(|s| long(s) && s.from <= c.chars[0] && c.chars[0] < s.to);
    cells.iter().filter(|c| back(c) && within(c)).flat_map(|c| c.chars[0] + 1..c.chars[1]).collect()
}

/// `first` より後ろの、自分だけのまとまりになった字のうち、U+200C（前が見えない字でも）と、前の字に付くのに、字の間か大きさが替わって切れた記号。
fn lone_chars(cells: &[TextCell], w: &Walked, first: u32) -> Vec<u32> {
    let mut follows = vec![true; w.chars.len()];
    // 数えない口なので、誤りにはならない
    let _ = unicode_clusters(&w.chars, &mut |at, _| follows[at as usize] = false);
    let joins = |at: usize| follows[at] || w.chars[at] == '\u{200c}';
    let lone = cells.iter().filter(|c| !c.tail && c.chars[0] > first && joins(c.chars[0] as usize));
    lone.flat_map(|c| c.chars[0]..c.chars[1]).collect()
}

/// `at` より前の字とその始まりが、そこからの字の幅に引かれないか（寄せと、またぐ `textLength` がない）。
fn steady(w: &Walked, at: u32) -> bool {
    w.spans.iter().all(|s| s.anchor == 0 && (s.length <= 0.0 || s.to <= at || s.from >= at))
}

/// 字形のないかけらのせいで、Chrome の DOM の答えか並べ方が違う文か。
fn tail_reason(cells: &[TextCell], w: &Walked, d: &DomText) -> Option<Reason> {
    let tail = cells.iter().find(|c| c.tail)?.chars[0];
    let bare = bare_chars(cells);
    let (tails, first) = (bare.len(), bare.first().copied().unwrap_or(u32::MAX));
    let renumbered = renumbered(cells).contains(&true);
    // その後ろの、`x`・`y` を書いた字
    let later = |s: &Span| s.lists[..2].iter().any(|l| !l.is_empty() && s.to.min(s.from + l.len() as u32) > first);
    let stretches = w.spans.iter().filter(|s| s.glyphs && s.length > 0.0 && s.to > first);
    let nested = first != u32::MAX && stretches.count() > 1;
    // 切れ目の消え方が [`fuse`] と違うことがある（最後の切れ目が、消えずに 1 字あとへずれる）
    let pulled = nested
        || tails > 1
        || (cells.iter().any(|c| c.to < c.from) && w.spans.iter().any(later))
        || !lone_chars(cells, w, first).is_empty();
    if steady(w, tail) && worst(cells, w, d, Look::Before(tail), 0.0).0 >= NEAR {
        return None;
    }
    let cuts = cells.iter().filter(|c| c.head && c.chars[0] > first).count();
    if renumbered && worst(cells, w, d, Look::Skip, 0.0).0 < NEAR {
        Some(Reason::Renumbered)
    } else if tails > 0 && worst(&fuse(cells, w), w, d, Look::Loose, cuts.max(1) as f64).0 < NEAR {
        // 後ろの切れ目ごとに、幅の切り上げが 1 回（1 目盛り）増えうる
        Some(Reason::Shifted)
    } else {
        pulled.then_some(Reason::Pulled)
    }
}

/// 文を `per` 個ずつ 1 つの文書に入れて、Chrome で測る。
fn measure_all(
    chrome: &Chrome,
    samples: &[&Sample],
    per: usize,
    fonts: &Fonts,
    dir: &Path,
) -> Result<Vec<DomText>, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for (i, c) in samples.chunks(per).enumerate() {
        let body: String = c.iter().map(|s| s.svg()).collect();
        let head = fonts.head(&body);
        let doc =
            format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"2000\" height=\"2000\">{head}{body}</svg>");
        let f = dir.join(format!("{i:03}.svg"));
        std::fs::write(&f, doc).map_err(|e| e.to_string())?;
        files.push(f);
    }
    let work = std::env::temp_dir().join(format!("sumie-layout-chrome-{}", std::process::id()));
    let found = in_turn(files.len(), &work, |i, work| measure(chrome, &files[i], &[FRESH], work));
    let _ = std::fs::remove_dir_all(&work);
    let mut texts = Vec::new();
    for d in found? {
        if let Some(f) = d.faces.iter().find(|f| f.1 != "loaded" && f.1 != "unloaded") {
            return Err(format!("書体 {} が {}", f.0, f.1));
        }
        texts.extend(d.texts);
    }
    if texts.len() != samples.len() {
        return Err(format!("文 {} に、測れた text が {}", samples.len(), texts.len()));
    }
    Ok(texts)
}

/// 要素を 1 か所だけ減らした形の全部。
fn smaller(e: &Elem) -> Vec<Elem> {
    let mut out = Vec::new();
    let mut put = |change: &dyn Fn(&mut Elem)| {
        let mut made = e.clone();
        change(&mut made);
        out.push(made);
    };
    for i in 0..e.kids.len() {
        put(&|m| drop(m.kids.remove(i)));
        match &e.kids[i] {
            Kid::Text(t) => {
                let chars: Vec<char> = t.chars().collect();
                let half = chars.len() / 2;
                let mut part = |chars: &[char]| put(&|m| m.kids[i] = Kid::Text(chars.iter().collect()));
                if half > 0 {
                    part(&chars[..half]);
                    part(&chars[half..]);
                }
                for at in 0..chars.len().min(16) {
                    part(&[&chars[..at], &chars[at + 1..]].concat());
                }
            }
            Kid::Elem(inner) => {
                put(&|m| drop(m.kids.splice(i..=i, inner.kids.clone())));
                for less in smaller(inner) {
                    put(&|m| m.kids[i] = Kid::Elem(Box::new(less.clone())));
                }
            }
        }
    }
    for i in 0..e.css.len() {
        put(&|m| drop(m.css.remove(i)));
    }
    for i in 0..e.attrs.len() {
        put(&|m| drop(m.attrs.remove(i)));
    }
    for i in (0..5).filter(|&i| !e.lists[i].is_empty()) {
        put(&|m| m.lists[i].clear());
        put(&|m| m.lists[i].truncate(m.lists[i].len() - 1));
    }
    if e.families.as_ref().is_some_and(|f| f.contains(',')) {
        put(&|m| m.families = m.families.take().map(|f| f.split_once(',').unwrap().0.into()));
    }
    put(&|m| m.language = None);
    put(&|m| m.length = None);
    put(&|m| m.glyphs = false);
    put(&|m| m.letter = None);
    put(&|m| m.word = None);
    put(&|m| m.anchor = None);
    put(&|m| m.keeps = None);
    out
}

/// 合わないまま、文を縮める（Chrome が集まりの外の書体で補う形にはしない）。
fn shrink(chrome: &Chrome, fonts: &Fonts, mut s: Sample, dir: &Path) -> Result<Sample, String> {
    for _ in 0..60 {
        let now = s.svg();
        let mut list: Vec<Sample> = smaller(&s.root).into_iter().map(|root| Sample { root, ..s.clone() }).collect();
        list.push(Sample { matrix: [1.0, 0.0, 0.0, 1.0], transform: None, ..s.clone() });
        list.push(Sample { precise: false, ..s.clone() });
        list.retain(|c| c.svg().len() < now.len() && c.walk().is_ok_and(|w| !w.chars.is_empty()));
        list.sort_by_key(|c| c.svg().len());
        let texts = measure_all(chrome, &list.iter().collect::<Vec<_>>(), PER, fonts, dir)?;
        let mut found = None;
        for (c, d) in list.into_iter().zip(&texts) {
            let ours = |f: &DomFont| fonts.names.iter().any(|n| is_face(f, n));
            if d.fonts.iter().all(ours) && matches!(judge(fonts, &c, d)?, Verdict::Bad(..)) {
                found = Some(c);
                break;
            }
        }
        let Some(next) = found else { break };
        s = next;
    }
    Ok(s)
}

/// 合わない文 1 つを印字する：文・sumie の並び・Chrome の並び・両方の書体。
fn show(fonts: &Fonts, s: &Sample, d: &DomText, v: f64, at: usize) -> Result<(), String> {
    let w = s.walk()?;
    println!("-- {}：差 {v:.4}、{at} 番目の字 {:?}\n   {}", s.name, w.chars.get(at), s.svg());
    let cells = lay(fonts, &w, s.matrix)?;
    for c in &cells {
        let cos = c.rotate.to_radians().cos();
        let [start, end] = [c.from, c.to].map(|u| c.origin[0] + c.stretch * u * cos);
        print!(" {}:{start:.3}..{end:.3}@{:.3}", c.chars[0], c.origin[1]);
    }
    println!();
    for (i, c) in d.chars.iter().enumerate() {
        print!(" {i}:{:.3}..{:.3}@{:.3}", c.start[0], c.end[0], c.start[1]);
    }
    let mut ours: BTreeMap<&str, u32> = BTreeMap::new();
    for c in &cells {
        *ours.entry(&fonts.names[c.face as usize]).or_default() += c.glyphs;
    }
    let theirs: Vec<_> = d.fonts.iter().map(|f| (&f.post_script, f.glyphs)).collect();
    println!("\n   書体：sumie {ours:?}・Chrome {theirs:?}");
    Ok(())
}

/// `layout-diff [--count N] [--seed N] [--fonts embedded|system] [--svg <file>,…] [--list N] [--shrink] [--keep <dir>] [--ink] [--turned]`。`--shrink` は、印字する
/// 合わない文を、合わないまま縮める。`--ink` は、字の位置でなく、字形の絵を比べる（[`ink`]。`--keep` は、合わない絵の置き場）。
pub fn run(args: &[String]) -> Result<(), String> {
    check_args(
        args,
        &["--count", "--seed", "--fonts", "--svg", "--list", "--keep"],
        &["--shrink", "--ink", "--turned"],
        0,
    )?;
    let (count, seed) = (num_arg::<usize>(args, "--count", 1200)?, num_arg::<u64>(args, "--seed", 1)?);
    let list = num_arg::<usize>(args, "--list", 10)?;
    let system = match arg(args, "--fonts").unwrap_or("embedded") {
        "embedded" => false,
        "system" => true,
        f => return Err(format!("知らない書体の集まり {f}（embedded か system）")),
    };
    let turned = args.iter().any(|a| a == "--turned");
    let fonts = if system { Fonts::system()? } else { Fonts::embedded()? };
    if args.iter().any(|a| a == "--ink") {
        if args.iter().any(|a| a == "--shrink") {
            return Err("--shrink は、位置の照らしだけ".into());
        }
        return ink::run(&fonts, args, system);
    }
    let mut samples = Vec::new();
    let mut skipped = 0usize;
    match arg(args, "--svg") {
        Some(files) => {
            for f in files.split(',') {
                match read_svg(Path::new(f)) {
                    Ok(list) => {
                        for s in list {
                            match s.walk().and_then(|w| lay(&fonts, &w, s.matrix)) {
                                Ok(_) => samples.push(s),
                                Err(e) => {
                                    skipped += 1;
                                    println!("飛ばした {}：{e}", s.name);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        skipped += 1;
                        println!("飛ばした {e}");
                    }
                }
            }
        }
        None if turned => {
            let voices = if system { SYSTEM_TURNED } else { EMBEDDED_TURNED };
            for no in 0..count {
                samples.push(shaped_sample(seed, no, voices, true)?);
            }
        }
        // システムの書体では、組みの混ざった文だけ（位置の指定の細目は、埋め込む書体で見る）
        None if system => {
            for no in 0..count {
                samples.push(shaped_sample(seed, no, SYSTEM, false)?);
            }
            for no in 0..count / 20 {
                samples.push(track_line(&fonts, seed, no)?);
            }
        }
        None => {
            for no in 0..count {
                samples.push(sample(&fonts, seed, no)?);
            }
            samples.extend((0..count / 4).map(|no| seam_sample(seed, no)));
            for no in 0..count / 2 {
                samples.push(shaped_sample(seed, no, EMBEDDED, false)?);
            }
        }
    }
    let work = std::env::temp_dir().join(format!("sumie-layout-{}", std::process::id()));
    let put = arg(args, "--keep").map_or_else(|| work.join("docs"), PathBuf::from);
    let chrome = Chrome::find()?;
    chrome.guard.check(samples.len().div_ceil(PER))?;
    let all: Vec<&Sample> = samples.iter().collect();
    let texts = measure_all(&chrome, &all, PER, &fonts, &put).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&work);
    })?;
    // 理由ごとの、文の数・いちばん大きい差（画面の px）・その文
    let mut known: BTreeMap<Reason, (usize, f64, String)> = BTreeMap::new();
    // 書体の違い（sumie と Chrome の名前）ごとの、文の数と初めの文
    let mut swaps: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut explain = |r: Reason, v: f64, s: &Sample| {
        let (e, v) = (known.entry(r).or_default(), v * on_screen(s.matrix));
        e.0 += 1;
        if v > e.1 {
            (e.1, e.2) = ((v * 1e4).round() / 1e4, s.name.clone());
        }
    };
    let (mut near, mut bad) = (0.0f64, Vec::new());
    let (mut same, mut wider, mut outside) = (0usize, 0usize, 0usize);
    // 縮めた大文字の字が入る文：全部・合った数
    let has_small = |w: &Walked| {
        w.chars.iter().zip(&w.owners).any(|(c, &o)| c.is_ascii_lowercase() && w.spans[o as usize].set.caps != 0)
    };
    let mut chars = 0usize;
    let mut small = [0usize; 2];
    // 理由つきの文と、そのうち、送りの当てはめでは決められないもの・理由の元を抜いて測り直す文・抜き方のない文
    let (mut found, mut unsure) = (Vec::new(), Vec::new());
    let (mut todo, mut stuck) = (Vec::new(), Vec::new());
    for (s, d) in samples.iter().zip(&texts) {
        let (verdict, w) = (judge(&fonts, s, d)?, s.walk()?);
        chars += w.chars.len();
        if has_small(&w) {
            small[0] += 1;
            small[1] += usize::from(matches!(verdict, Verdict::Near(..)));
        }
        match verdict {
            Verdict::Near(v, b) => {
                near = near.max(v);
                match b {
                    Sides::Skipped => {}
                    Sides::Same => same += 1,
                    Sides::Wider => wider += 1,
                    Sides::Outside(by) => bad.push((s, by)),
                }
            }
            Verdict::Known(r, v) => found.push((s, d.clone(), r, v)),
            Verdict::Bad(v, _) => bad.push((s, v)),
        }
    }
    // 合わない文と、箱がはみ出した文は、1 文だけの文書で測り直す
    let list_of: Vec<&Sample> = bad.iter().map(|b| b.0).collect();
    let alone = measure_all(&chrome, &list_of, 1, &fonts, &work.join("alone"))?;
    let mut left = Vec::new();
    for ((s, before), d) in bad.into_iter().zip(alone) {
        match judge(&fonts, s, &d)? {
            Verdict::Near(_, Sides::Outside(by)) => {
                outside += 1;
                println!("-- {}：箱が {by:.4} はみ出す\n   {}", s.name, s.svg());
            }
            Verdict::Near(..) => {
                println!("ほかの文と並べたときだけ {before:.4} 違う：{}\n   {}", s.name, s.svg());
                explain(Reason::Neighbor, before, s);
            }
            Verdict::Known(r, v) => found.push((s, d, r, v)),
            Verdict::Bad(v, at) => left.push((s.clone(), d, v, at)),
        }
    }
    for (s, d, r, v) in found {
        explain(r, v, s);
        if r == Reason::Fallback {
            let (ours, theirs) = font_names_of(&fonts, &lay(&fonts, &s.walk()?, s.matrix)?, &d);
            let only =
                |a: &BTreeSet<String>, b: &BTreeSet<String>| a.difference(b).cloned().collect::<Vec<_>>().join("+");
            let key = format!("{} → {}", only(&ours, &theirs), only(&theirs, &ours));
            swaps.entry(key).or_insert_with(|| (0, s.name.clone())).0 += 1;
        }
        if fitted(&fonts, s, &d, &Verdict::Known(r, v))? == Fit::Unsure {
            unsure.push(s.name.clone());
        }
        let first = Retry::new(s);
        match step(&fonts, &first, &d, r, v)? {
            Next::Fine => {}
            Next::Again(next) => todo.extend(next),
            Next::Stuck => stuck.push((s.clone(), d, v, 0)),
        }
    }
    // 元を抜いた文は、その理由のせいにできないので、合うか、ほかの理由があるはず。ほかの理由も、元を抜いて確かめる
    let dug = dig(&fonts, todo, &mut |list| measure_all(&chrome, list, 1, &fonts, &work.join("relieved")))?;
    let Dug { again, fewer: [lone, fixed], left: more } = dug;
    let hidden = more.len() + stuck.len();
    left.extend(more);
    left.extend(stuck);
    left.sort_by_key(|b| b.0.svg().len());
    println!(
        "{}：文 {}・字 {}：合った {}（いちばん大きい差 {near:.5}）・理由つき {known:?}（送りの当てはめで決められない {}）・理由の元を抜いて測り直した {}（書体を初めの 1 つにした {lone}・固定した {fixed}・合わない {hidden}）・合わない {}。縮めた大文字の入る文は {}（そのうち合った {}）。箱の左右は、同じ {same}・字の形で広い {wider}・はみ出す {outside}",
        chrome.version,
        samples.len(),
        chars,
        samples.len() + hidden - known.values().map(|k| k.0).sum::<usize>() - left.len(),
        unsure.len(),
        again.len(),
        left.len(),
        small[0],
        small[1]
    );
    // 手で書いた文では、もとの形のまま合ったのではない文を、全部出す
    if arg(args, "--svg").is_some() {
        again.iter().for_each(|name| println!("測り直した文：{name}"));
    }
    unsure.iter().for_each(|name| println!("送りの当てはめでは決められない文：{name}"));
    for (key, (n, first)) in &swaps {
        println!("書体の違い {n} 文：{key}（{first}）");
    }
    for (s, d, v, at) in left.iter().take(list) {
        if !args.iter().any(|a| a == "--shrink") {
            show(&fonts, s, d, *v, *at)?;
            continue;
        }
        let less = shrink(&chrome, &fonts, s.clone(), &work.join("shrink"))?;
        let d = measure_all(&chrome, &[&less], 1, &fonts, &work.join("shrink"))?;
        let (v, at) = match judge(&fonts, &less, &d[0])? {
            Verdict::Bad(v, at) => (v, at),
            _ => (*v, *at),
        };
        show(&fonts, &less, &d[0], v, at)?;
    }
    let (mut many, mut blind) = (0usize, 0usize);
    if arg(args, "--svg").is_none() {
        for (reason, &(found, ..)) in &known {
            let usual = USUAL.iter().find(|u| u.0 == *reason).map_or([0.0; 2], |u| [u.1, u.2]);
            let most = most(usual[usize::from(system)] / COUNTED[usize::from(system)], samples.len());
            if found > most {
                many += 1;
                println!("-- 理由 {reason:?} の文が {found}：ふだんの上限 {most} を超える");
            }
        }
    }
    if arg(args, "--svg").is_none() {
        // 丸めの間違い方ごとの、見分けられる文の数。どれかが 0 なら、その間違いは見えていない
        let mut aims = vec![0usize; if system { 1 } else { WAYS as usize }];
        for (way, hit) in samples.iter().filter_map(|s| s.aim) {
            aims[way as usize - 1] += usize::from(hit);
        }
        println!("丸め方の違いが見える文（間違い方ごと）：{aims:?}");
        if count >= ENOUGH {
            blind = aims.iter().filter(|&&n| n == 0).count();
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    if left.is_empty() && outside + skipped + many + blind == 0 {
        Ok(())
    } else {
        Err(format!(
            "理由の分からない違いが {} 文、箱のはみ出しが {outside} 文、多すぎる理由が {many}、見えていない丸めの間違い方が {blind}、読めずに飛ばしたものが {skipped}",
            left.len()
        ))
    }
}
