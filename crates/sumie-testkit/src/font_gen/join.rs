//! 右から左とつながる文字（M6 の単位 J）の、試しの組：書体 1 つと、1 つの区切りにする文・その前後の字・文字の種類・向き。
//!
//! 書体は、文字の種類ごとの字を持ち、つなぎの形・向き・記号・続け書きの feature に、乱数の lookup（[`ot::random`]）と、狙って作った lookup
//! （[`joined`]）をつなぐ。乱数の表だけでは、`init`・`rtla`・`stch` などの名前が出ない。

use super::item::char_font;
use super::ot::{Anchor, Classes, GdefSpec, LayoutSpec, Lookup, Spec, Sub, Value};
use super::{Dice, aat, ot, stat};
use crate::chacha::ChaCha;

/// 試しの組。
#[derive(Debug, Clone, Default)]
pub struct JoinCase {
    pub file: Vec<u8>,
    /// 前の字・組む字・後ろの字
    pub parts: [Vec<char>; 3],
    /// 前でつながりが切れる字（全体の字の番号）。組む字の中では、初めの字だけ
    pub cuts: Vec<u32>,
    pub script: [u8; 4],
    pub rtl: bool,
    pub language: &'static str,
    pub features: &'static [([u8; 4], u32)],
    pub size: f64,
}

/// 文字の種類の名前・書体の表での名前・その字（つながる字・記号・数字・前置きの字など）。
type Letters = ([u8; 4], [u8; 4], &'static str);

const SCRIPTS: [Letters; 16] = [
    (
        *b"Arab",
        *b"arab",
        "بلاهمرد\u{622}\u{627}\u{653}\u{654}\u{64b}\u{651}\u{650}\u{670}\u{640}\u{600}\u{6dd}١\u{6f2}،ی",
    ),
    (
        *b"Syrc",
        *b"syrc",
        "\u{710}\u{712}\u{715}\u{72a}\u{718}\u{71d}\u{730}\u{733}\u{711}\u{70f}\u{710}\u{712}\u{308}\u{707}",
    ),
    (*b"Hebr", *b"hebr", "אבשלו\u{5b0}\u{5bc}\u{5c1}\u{5c2}\u{5bf}\u{5b7}\u{5bd}\u{fb2a}\u{fb35}\u{fb1d}יּ"),
    (*b"Thaa", *b"thaa", "\u{780}\u{781}\u{782}\u{7a6}\u{7a7}\u{7b0}\u{7b1}"),
    (*b"Nkoo", *b"nko ", "\u{7ca}\u{7d0}\u{7d3}\u{7de}\u{7eb}\u{7f2}\u{7fa}\u{7c1}\u{7f8}"),
    (*b"Mong", *b"mong", "ᠠᠡᠨᠮᡳ\u{180b}\u{180c}\u{180e}\u{180f}\u{18a9}\u{1807}\u{1811}"),
    (*b"Phag", *b"phag", "ꡀꡁꡂꡏ\u{a866}\u{a873}"),
    (*b"Adlm", *b"adlm", "\u{1e900}\u{1e922}\u{1e923}\u{1e944}\u{1e94b}\u{1e951}\u{1e95e}"),
    (*b"Rohg", *b"rohg", "\u{10d00}\u{10d02}\u{10d07}\u{10d22}\u{10d24}\u{10d31}"),
    (*b"Mand", *b"mand", "\u{840}\u{841}\u{845}\u{849}\u{859}\u{85a}"),
    (*b"Mani", *b"mani", "\u{10ac0}\u{10ac1}\u{10ac5}\u{10ae5}\u{10aeb}"),
    (*b"Sogd", *b"sogd", "\u{10f30}\u{10f31}\u{10f32}\u{10f46}\u{10f51}"),
    (*b"Khar", *b"khar", "\u{10a10}\u{10a11}\u{10a01}\u{10a0c}\u{10a3f}\u{10a40}"),
    (*b"Latn", *b"latn", "fiA\u{e9}\u{301}\u{323}"),
    // どちらの向きでも組むもの
    (*b"Tfng", *b"tfng", "ⴰⴱ\u{2d7f}"),
    (*b"Zyyy", *b"DFLT", "+=…"),
];

/// どの文字の種類の文にも出る字：つなぐ印・つながない印・見えない字・鏡の字・分数・空白・国旗・異体字セレクタ・双方向の制御の字。
const SHARED: &str = "\u{200d}\u{200c}\u{34f}()«<\u{2044}12 \u{a0}\u{2003}\u{1f1ef}\u{1f1f5}\u{fe00}\u{200f}\u{202b}\u{2067}\u{25cc}≠\u{338}\u{ad}-";

/// 向き・つなぎ・音節の feature の名前（名前の順。GSUB）。
const JOINING: [[u8; 4]; 29] = [
    *b"abvs", *b"akhn", *b"blwf", *b"calt", *b"ccmp", *b"clig", *b"dnom", *b"fin2", *b"fin3", *b"fina", *b"frac",
    *b"init", *b"isol", *b"liga", *b"locl", *b"ltra", *b"ltrm", *b"med2", *b"medi", *b"mset", *b"nukt", *b"numr",
    *b"pref", *b"pres", *b"rclt", *b"rlig", *b"rtla", *b"rtlm", *b"stch",
];

/// 位置の feature の名前（名前の順。GPOS）。
const PLACING: [[u8; 4]; 7] = [*b"abvm", *b"curs", *b"dist", *b"kern", *b"mark", *b"mkmk", *b"rclt"];

/// `font-feature-settings` の候補。
const FEATURES: [&[([u8; 4], u32)]; 9] = [
    &[],
    &[(*b"kern", 0)],
    &[(*b"mark", 0)],
    &[(*b"init", 0), (*b"medi", 0)],
    &[(*b"rtla", 0), (*b"rtlm", 0)],
    &[(*b"liga", 0), (*b"calt", 0)],
    &[(*b"frac", 1), (*b"fina", 2)],
    &[(*b"stch", 0), (*b"ss01", 1)],
    &[(*b"curs", 0), (*b"rlig", 0)],
];

/// 言語の系の名前（名前の順。[`join_case`] の言語のもの）。
const LANGS: [[u8; 4]; 4] = [*b"ARA ", *b"FAR ", *b"IWR ", *b"URD "];

/// 狙って作った表：形ごとの 1 → 1、続く 2 字の合字、線の印の 1 → 多、続け書きの点、記号の点。`glyphs` は字形の数。
pub(crate) fn joined(rng: &mut ChaCha, glyphs: u16, marks: &[u16], tag: [u8; 4]) -> Spec {
    let all = || 1..glyphs;
    let next = |g: u16, by: u16| 1 + (g - 1 + by) % (glyphs - 1);
    let single = |by: u16| Lookup::new(1, vec![Sub::Single(all().map(|g| (g, next(g, by))).collect())]);
    let skip = if rng.chance(1, 2) { 8 } else { 0 };
    let pairs = all().map(|g| (g, vec![(next(g, 5), vec![next(g, 1)]), (next(g, 6), vec![next(g, 2)])])).collect();
    let split = all().filter(|g| g % 3 != 1).map(|g| (g, vec![g, next(g, 3), next(g, 4)])).collect();
    let lookups = vec![
        single(1),
        single(2),
        single(3),
        Lookup { flag: skip, ..Lookup::new(4, vec![Sub::Ligatures(pairs)]) },
        Lookup::new(2, vec![Sub::Lists(split)]),
    ];
    let mut features: Vec<([u8; 4], Vec<u16>)> = Vec::new();
    for name in JOINING {
        if rng.chance(1, 2) {
            let own = match &name {
                b"stch" => 4,
                b"rlig" | b"liga" | b"calt" | b"abvs" => 3,
                _ => rng.below(5) as u16,
            };
            features.push((name, vec![own]));
        }
    }
    let mut spec = Spec { gsub: Some(LayoutSpec::simple(&features, lookups)), ..Spec::default() };
    if rng.chance(2, 3) {
        let list = all().map(|g| (g, if marks.contains(&g) { 3 } else { 1 })).collect();
        spec.gdef = Some(GdefSpec { classes: Some(Classes { list, ranges: false }), ..GdefSpec::default() });
    }
    if rng.chance(3, 4) {
        let edge = |x: i16, y: u16| Some(Anchor::new(x, 10 * i16::try_from(y).expect("少ない") - 60));
        let chain = all().filter(|g| !marks.contains(g)).map(|g| (g, edge(400, g), edge(5, g / 2))).collect();
        let stuck = marks.iter().map(|&g| (g, 0, Anchor::new(20, 7))).collect();
        let bases = all().map(|g| (g, vec![Some(Anchor::new(150, 400))])).collect();
        let on_marks = marks.iter().map(|&g| (g, vec![Some(Anchor::new(25, 90))])).collect();
        let more = marks.iter().map(|&g| (g, 0, Anchor::new(30, 11))).collect();
        let kerns = all().map(|g| (g, vec![(next(g, 1), Value::advance(-40), Value::advance(7))])).collect();
        // 旗の 1（後ろの字形を動かさない）と、記号を飛ばす印
        let flag = u16::from(rng.chance(1, 2)) | if rng.chance(1, 2) { 8 } else { 0 };
        let places = vec![
            Lookup { flag, ..Lookup::new(3, vec![Sub::Cursive(chain)]) },
            Lookup::new(2, vec![Sub::Pairs([4, 4], kerns)]),
            Lookup::new(4, vec![Sub::Marks(1, stuck, bases)]),
            Lookup::new(6, vec![Sub::Marks(1, more, on_marks)]),
        ];
        let mut on: Vec<([u8; 4], Vec<u16>)> =
            vec![(*b"curs", vec![0]), (*b"kern", vec![1]), (*b"mark", vec![2]), (*b"mkmk", vec![3])];
        on.retain(|_| rng.chance(4, 5));
        spec.gpos = Some(LayoutSpec::simple(&on, places));
    }
    named(rng, &mut spec, tag);
    spec
}

/// 乱数の表の lookup を、つなぎと向きの feature にもつなぐ。
fn renamed(rng: &mut ChaCha, spec: &mut Spec) {
    for (table, names) in [(&mut spec.gsub, &JOINING[..]), (&mut spec.gpos, &PLACING[..])] {
        let Some(t) = table.as_mut().filter(|t| !t.lookups.is_empty()) else { continue };
        let lookups = t.lookups.len() as u64;
        let mut features = t.features.clone();
        for &name in names {
            if rng.chance(1, 3) {
                features.retain(|f| f.0 != name);
                let own: Vec<u16> = (0..lookups).filter(|_| rng.chance(1, 3)).map(|k| k as u16).collect();
                features.push((name, own));
            }
        }
        features.sort();
        *t = LayoutSpec::simple(&features, core::mem::take(&mut t.lookups));
    }
}

/// 文字の種類の名前を付ける（なければ `DFLT` だけ：つながる文字の多くは、つなぎの形を当てない）。
fn named(rng: &mut ChaCha, spec: &mut Spec, tag: [u8; 4]) {
    for t in [&mut spec.gsub, &mut spec.gpos].into_iter().flatten() {
        if tag == *b"DFLT" || rng.chance(1, 6) {
            continue;
        }
        let default = t.scripts.first().and_then(|s| s.default.clone());
        // 言語の系：既定の系から、いくつかの feature を抜いたもの
        let mut langs = Vec::new();
        for name in LANGS {
            if let Some(mut own) = default.clone().filter(|_| rng.chance(1, 2)) {
                own.features.retain(|_| rng.chance(2, 3));
                langs.push((name, own));
            }
        }
        t.scripts.push(ot::Script { tag, default, langs });
        if rng.chance(1, 4) {
            t.scripts.remove(0);
        }
    }
}

/// 書体のファイル。
fn face(d: &mut Dice<'_>, tag: [u8; 4], letters: &str) -> Vec<u8> {
    let kinds = d.byte();
    let rng = &mut ChaCha::from_u64(u64::from_le_bytes([d.byte(), d.byte(), d.byte(), 1, 0, 0, 0, 0]));
    // 持たない字もある。字形の番号は、文字の種類の字を先に
    let mut held = String::new();
    for c in letters.chars().chain(SHARED.chars()) {
        if !held.contains(c) && rng.chance(7, 8) {
            held.push(c);
        }
    }
    if held.is_empty() {
        held.push('a');
    }
    let glyphs = u16::try_from(held.chars().count() + 4).expect("少ない");
    let mut font = char_font("Alpha", "Regular", 400, &held);
    if kinds & 3 == 0 {
        let mut spec = ot::random::spec(rng, &ot::random::Want { varied: false, ..ot::random::ALL });
        renamed(rng, &mut spec);
        named(rng, &mut spec, tag);
        font = spec.tables(font);
    } else if kinds & 3 != 3 {
        // 記号の字形（分類のない書体では、字から決まる）
        let mark = |c: char| matches!(u32::from(c), 0x300..=0x36f | 0x5b0..=0x5c2 | 0x64b..=0x670 | 0x711 | 0x730..=0x74a | 0x7a6..=0x7b0 | 0x7eb..=0x7f3 | 0x180b..=0x180f | 0x18a9 | 0x859 | 0x1e944..=0x1e94a | 0x10d24..=0x10d27 | 0x10ae5 | 0x10f46 | 0x10a01..=0x10a0f | 0x10a3f);
        let marks: Vec<u16> = (1..).zip(held.chars()).filter(|h| mark(h.1)).map(|h| h.0).collect();
        font = joined(rng, glyphs, &marks, tag).tables(font);
    }
    if kinds & 0x18 == 0x18 {
        // Apple の表（`morx` があれば、OpenType の置き換えは使わない）
        type Made = (&'static [u8; 4], fn(&mut ChaCha) -> Vec<u8>);
        let some: [Made; 5] = [
            (b"morx", aat::random_morx),
            (b"kerx", aat::random_kerx),
            (b"kern", aat::random_kern),
            (b"ankr", aat::random_ankr),
            (b"trak", aat::random_trak),
        ];
        for (name, make) in some {
            if rng.chance(2, 3) {
                font = font.table(name, make(rng));
            }
        }
        if rng.chance(2, 3) {
            font = font.table(b"STAT", stat());
        }
    }
    let mut file = font.build();
    // ときどき、数バイトを壊す
    if d.below(4) == 0 {
        for _ in 0..d.below(5) {
            let at = usize::from(d.byte()) << 8 | usize::from(d.byte());
            let len = file.len();
            file[at % len] = d.byte();
        }
    }
    file
}

/// `data` から、書体と文を作る（どんなバイト列でも作れる）。
pub fn join_case(data: &[u8]) -> JoinCase {
    let mut d = Dice(data);
    // つながる文字の多いものと、右から左のものを多めに
    let (script, tag, letters) =
        SCRIPTS[d.pick(&[0, 0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 4, 5, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15])];
    let mut case = JoinCase { script, file: face(&mut d, tag, letters), ..JoinCase::default() };
    let flags = d.byte();
    let natural = !matches!(&script, b"Mong" | b"Phag" | b"Latn" | b"Zyyy");
    // 向きは、本来のものを多めに
    case.rtl = if flags & 7 == 0 { !natural } else { natural };
    case.language = d.pick(&["", "", "ar", "ur", "fa", "he"]);
    case.features = d.pick(&FEATURES);
    case.size = d.pick(&[16.0, 16.0, 9.0, 72.0]);
    let own: Vec<char> = letters.chars().collect();
    let shared: Vec<char> = SHARED.chars().collect();
    let long = if flags & 0x18 == 0x18 { 40 } else { 14 };
    let sizes = [d.below(9), 1 + d.below(long), d.below(9)];
    for (part, n) in case.parts.iter_mut().zip(sizes) {
        for _ in 0..n {
            let b = usize::from(d.byte());
            part.push(if b & 3 == 0 { shared[(b >> 2) % shared.len()] } else { own[(b >> 2) % own.len()] });
        }
    }
    let [before, text, after] = case.parts.each_ref().map(|p| u32::try_from(p.len()).expect("少ない"));
    if flags & 0x20 != 0 {
        case.cuts.push(before);
    }
    for k in (0..before).chain(before + text..before + text + after) {
        if d.byte() >= 0xe0 {
            case.cuts.push(k);
        }
    }
    case
}

/// ファズの対象 `shape_join` の種。
pub fn join_seeds() -> Vec<(String, Vec<u8>)> {
    let mut rng = ChaCha::from_u64(0x5eed_0b10);
    (0..40).map(|k| (format!("case-{k:02}"), (0..40 + 2 * k).map(|_| rng.next_u32() as u8).collect())).collect()
}
