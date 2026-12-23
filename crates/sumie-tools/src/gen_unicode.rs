//! `gen-unicode`：Unicode の文字のデータベース（UCD）から、ライブラリの表（`crates/sumie/src/unicode/tables.rs`）と試験の抜き出しを
//! 作る（architecture.md §7.2）。
//!
//! 元のデータは git の外（既定は `local/unicode-18.0.0/`。`--ucd <フォルダ>` で替える）で、[`SOURCES`] の SHA-256 と照らしてから読む。
//! 信用しないデータとして、行の形・値の名前・範囲が思ったとおりでなければ誤りにする（黙って読み飛ばさない）。
//!
//! - `gen-unicode`：書き出す。書いたあと、組み直して `--check` を流す（照らすのは組み込んだライブラリなので）
//! - `gen-unicode --check`：コミットした表が作り直したものと同じか。さらに、組み込んだライブラリの答えを、全部の字の属性・公式の
//!   試験（GraphemeBreakTest・NormalizationTest・BidiTest・BidiCharacterTest の全件）と照らす
//!
//! 表は使うものだけを出す。元のデータは手元にしかないので、CI では、書いたファイルのダイジェストと
//! 全部の字の属性のダイジェスト（`DIGESTS.txt`）を、ライブラリの試験が照らす。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use sumie::fuzzing::{BidiBase, bidi_levels, bidi_order, unicode_clusters, unicode_describe, unicode_normalize};

use crate::corpus::{arg, check_args, workspace_root};

const VERSION: &str = "18.0.0";

/// 書き出す所（workspace の根から）。
const OUT: &str = "crates/sumie/src/unicode";

/// 読むファイルと SHA-256（2026-12-22 と、双方向・接続・縦書きの 6 つは 2026-12-23 に `https://www.unicode.org/Public/18.0.0/ucd/` から
/// 取って測った値）。
const SOURCES: [(&str, &str); 20] = [
    ("ArabicShaping.txt", "8ccde4ebd070500a68e8bcb9d5514522fb0bebe57b9ebad3ff925b8e1e669f83"),
    ("BidiCharacterTest.txt", "045b24d2c8ab066951bd32fe8c6b4de34647f72b5b1c7df0265f24ab53573e01"),
    ("BidiMirroring.txt", "cd54810ebf52f0e61a730c8b9cb25975de6c85f6d788a559b416afd548923fd6"),
    ("BidiTest.txt", "9af2f882a4ab50912e388f069a673b94eacd82fa6d07d20a3ff7f3c759e905aa"),
    ("CompositionExclusions.txt", "c759b100e9ae8960ae6b50fc5765950a7581fd9f30d4ef95f68f25a6d97e818e"),
    ("DerivedCoreProperties.txt", "09c928886a178fcafd93c29e4bd59073a058e5a100b716d425cb563ab50f68c9"),
    ("DerivedNormalizationProps.txt", "98ac7f67d985fe781e317f6182e885e94cabb0c314769e6dd73e48b226931ccd"),
    ("NormalizationTest.txt", "25a50d816764b04abfb4a646d3eb2b2a803284c3873d9a06757b94fe4513dde3"),
    ("PropertyValueAliases.txt", "06c4c8eaf7b0bf34abe73b113da1215bd784ac254d4c223600b90267caa4bbbd"),
    ("ReadMe.txt", "b0ea442f29dee90584aacd3665a6e1ce87ffc917a4d31f34e1916d2d6f7f9205"),
    ("ScriptExtensions.txt", "5c9d34a922f687726f2a8bcf57d49f905987e51f1b21b58c95a00fbe255cec23"),
    ("Scripts.txt", "0071fd81b6aeae25f6e8bce8efec3066a6476a91b49bdb2f52dc76e817862a6a"),
    ("SpecialCasing.txt", "8538dea57c184f1ef3783885ea79677b10f6efa06423717157e63712f14d1ad2"),
    ("UnicodeData.txt", "0736451de439ae7baf1425136617da495e09ee5afbe6e394374db7009ea08950"),
    ("VerticalOrientation.txt", "0803e09669d7aa7137de678e55b848bd418c6632694fa1b05f0b40941103c748"),
    ("auxiliary/GraphemeBreakProperty.txt", "0839dcb79e4ac639ecd538b1abf7c9d22e3f9dd265b7e182d33627aa4d75b45a"),
    ("auxiliary/GraphemeBreakTest.txt", "b0cf047ee94485bbdc846de2b902f5f8a815f6b674f9d04223cddadd91c9df31"),
    ("emoji/emoji-data.txt", "80d00f8e616a0ef27fd6b8de3b758c06383b5d917e2977709578e68baf733bf1"),
    ("extracted/DerivedBidiClass.txt", "d9e23222522551348ea1ccfbb4f62efbf98982afb95840f8959c08ed992c5607"),
    ("extracted/DerivedJoiningType.txt", "e2408ff2c92b175b0f7bf62c989bbb54c7b077528fe31f8d69b96fa09e7d61ed"),
];

/// 符号位置の数。
const CODES: usize = 0x11_0000;

/// 種類の名前。並びは表の中の番号（`sumie` の `unicode::Category` と同じ）。
const CATEGORIES: [&str; 30] = [
    "Cn", "Cc", "Cf", "Co", "Cs", "Ll", "Lm", "Lo", "Lt", "Lu", "Mc", "Me", "Mn", "Nd", "Nl", "No", "Pc", "Pd", "Pe",
    "Pf", "Pi", "Po", "Ps", "Sc", "Sk", "Sm", "So", "Zl", "Zp", "Zs",
];
/// 区切りの属性の名前（`unicode::Break` と同じ順）。
const BREAKS: [&str; 14] = [
    "Other",
    "CR",
    "LF",
    "Control",
    "Extend",
    "ZWJ",
    "Regional_Indicator",
    "Prepend",
    "SpacingMark",
    "L",
    "V",
    "T",
    "LV",
    "LVT",
];
/// 子音のつながりの属性の名前（`unicode::Conjunct` と同じ順）。
const CONJUNCTS: [&str; 4] = ["None", "Consonant", "Extend", "Linker"];
/// 双方向の種類（Bidi_Class）の名前の全部（`unicode::Bidi` と同じ順。UAX #9 の表 4 の並び。知らない値は誤りにする）。
const BIDI_CLASSES: [&str; 23] = [
    "L", "R", "AL", "EN", "ES", "ET", "AN", "CS", "NSM", "BN", "B", "S", "WS", "ON", "LRE", "LRO", "RLE", "RLO", "PDF",
    "LRI", "RLI", "FSI", "PDI",
];
/// 双方向の種類ごとの、公式の試験（BidiTest.txt は種類の名前だけを書く）に使う字。
const BIDI_SAMPLES: [char; 23] = [
    'a', '\u{5d0}', '\u{627}', '0', '+', '#', '\u{661}', ',', '\u{300}', '\u{ad}', '\u{2029}', '\t', ' ', '!',
    '\u{202a}', '\u{202d}', '\u{202b}', '\u{202e}', '\u{202c}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
];
/// 接続の種類（`unicode::Joining` と同じ順）：Joining_Type の 6 つと、シリア文字の形を選ぶのに要る Joining_Group の 2 つ（どちらも
/// Joining_Type は R）。
const JOININGS: [&str; 8] = ["U", "L", "R", "D", "C", "T", "ALAPH", "DALATH RISH"];
/// 縦書きの向きの名前（`unicode::Vertical` と同じ順）。
const VERTICALS: [&str; 4] = ["R", "U", "Tr", "Tu"];
/// 双方向の並べ替えが要る字の種類（`unicode::Props::rtl` の説明）。
const RTL_CLASSES: [&str; 6] = ["R", "AL", "AN", "RLE", "RLO", "RLI"];

// 属性の旗（`unicode` の定数と同じ）
const FLAG_IGNORABLE: u8 = 1;
const FLAG_MIRROR: u8 = 2;
const FLAG_PICTOGRAPHIC: u8 = 4;
const FLAG_DECOMPOSES: u8 = 8;
const FLAG_UPPER: u8 = 16;
const FLAG_UPPER_MANY: u8 = 32;

pub fn run(args: &[String]) -> Result<(), String> {
    check_args(args, &["--ucd"], &["--check"], 0)?;
    let root = workspace_root();
    let dir = arg(args, "--ucd").map(PathBuf::from).unwrap_or_else(|| root.join(format!("local/unicode-{VERSION}")));
    let src = Sources::read(&dir)?;
    let ucd = Ucd::parse(&src)?;
    let outputs = render(&src, &ucd)?;
    let out = root.join(OUT);
    if !args.iter().any(|a| a == "--check") {
        std::fs::create_dir_all(out.join("testdata")).map_err(|e| e.to_string())?;
        for (name, text) in &outputs {
            std::fs::write(out.join(name), text).map_err(|e| format!("{name}: {e}"))?;
            println!("{OUT}/{name} を書いた（{} バイト）", text.len());
        }
        println!("組み直して `gen-unicode --check` を流すと、全部の字と公式の試験で照らす");
        return Ok(());
    }
    for (name, text) in &outputs {
        let now = std::fs::read_to_string(out.join(name)).map_err(|e| format!("{OUT}/{name}: {e}"))?;
        if now != *text {
            return Err(format!("{OUT}/{name} が作り直したものと違う（`gen-unicode` で作り直す）"));
        }
        println!("{OUT}/{name} は作り直したものと同じ");
    }
    check_library(&src, &ucd)
}

/// 読んだファイル。
struct Sources {
    texts: BTreeMap<&'static str, String>,
}

impl Sources {
    fn read(dir: &Path) -> Result<Sources, String> {
        let mut texts = BTreeMap::new();
        for (name, sha) in SOURCES {
            let path = dir.join(name);
            let got = sha256_of(&path)?;
            if got != sha {
                return Err(format!("{} の SHA-256 が違う（{got}、期待 {sha}）", path.display()));
            }
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            // 途中で切れたファイルの SHA-256 を書いてしまわないように、終わりの印も見る（この 2 つには印がない）
            let ended = ["# EOF", "#EOF"].iter().any(|x| text.trim_end().ends_with(x));
            if !ended && !["UnicodeData.txt", "ReadMe.txt"].contains(&name) {
                return Err(format!("{} が「# EOF」で終わっていない", path.display()));
            }
            texts.insert(name, text);
        }
        let src = Sources { texts };
        if !src.text("ReadMe.txt").contains(&format!("version {VERSION} of the")) {
            return Err(format!("ReadMe.txt が {VERSION} の確定版でない"));
        }
        Ok(src)
    }

    fn text(&self, name: &str) -> &str {
        self.texts.get(name).map_or("", String::as_str)
    }

    /// 注釈と空の行を除いた行を、`;` で分けた欄で（行の番号つき）。
    fn rows(&self, name: &'static str) -> impl Iterator<Item = (Line, Vec<&str>)> {
        self.text(name).lines().enumerate().filter_map(move |(n, l)| {
            let l = l.split('#').next().unwrap_or("").trim();
            (!l.is_empty()).then(|| (Line(name, n + 1), l.split(';').map(str::trim).collect()))
        })
    }

    /// `# @missing: <範囲>; <値>` の行（載っていない符号位置の値。後ろの行が前の行に勝つ。UAX #44 §4.2.10）。
    fn missing(&self, name: &'static str) -> Result<Vec<Missing<'_>>, String> {
        let mut out = Vec::new();
        for (n, l) in self.text(name).lines().enumerate() {
            if let Some(rest) = l.strip_prefix("# @missing:") {
                let mut f = rest.split(';').map(str::trim);
                let (lo, hi) = Line(name, n + 1).range(f.next().unwrap_or(""))?;
                out.push((lo, hi, f.collect()));
            }
        }
        Ok(out)
    }
}

/// `@missing` の 1 行：範囲の両端と、残りの欄。
type Missing<'a> = (usize, usize, Vec<&'a str>);

/// ファイルの行（誤りの文に使う）。
#[derive(Clone, Copy)]
struct Line(&'static str, usize);

impl Line {
    fn bad<T>(self, what: impl std::fmt::Display) -> Result<T, String> {
        Err(format!("{}:{}：{what}", self.0, self.1))
    }

    fn code(self, s: &str) -> Result<u32, String> {
        let ok = (4..=6).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b));
        match u32::from_str_radix(s, 16) {
            Ok(v) if ok && (v as usize) < CODES => Ok(v),
            _ => self.bad(format!("符号位置でない「{s}」")),
        }
    }

    /// 空白で区切った符号位置（空なら空の並び）。
    fn codes(self, s: &str) -> Result<Vec<u32>, String> {
        s.split_ascii_whitespace().map(|x| self.code(x)).collect()
    }

    /// `XXXX` か `XXXX..YYYY`（両端を含む）。
    fn range(self, s: &str) -> Result<(usize, usize), String> {
        let (lo, hi) = s.split_once("..").unwrap_or((s, s));
        let (lo, hi) = (self.code(lo)? as usize, self.code(hi)? as usize);
        if lo > hi { self.bad(format!("範囲が逆「{s}」")) } else { Ok((lo, hi)) }
    }

    fn index(self, names: &[&str], s: &str) -> Result<u8, String> {
        match names.iter().position(|&n| n == s) {
            Some(i) => Ok(i as u8),
            None => self.bad(format!("知らない値「{s}」")),
        }
    }
}

/// 元のデータの、使う属性の全部（符号位置ごと）。
struct Ucd {
    category: Vec<u8>,
    ccc: Vec<u8>,
    /// 1 段の正準の分解（ハングルの音節は載らない）
    decomposition: BTreeMap<u32, Vec<u32>>,
    /// 合成の除外（Full_Composition_Exclusion）
    excluded: BTreeSet<u32>,
    /// 文字の種類の名前（4 文字）。頭は Zyyy・Zinh・Zzzz、あとは名前の順
    scripts: Vec<String>,
    script: Vec<u8>,
    /// Script_Extensions の組（種類の番号の並び）。頭から出てきた順
    script_sets: Vec<Vec<u8>>,
    /// 符号位置ごとの組の番号＋1（0 は載っていない）
    script_set: Vec<u8>,
    grapheme: Vec<u8>,
    conjunct: Vec<u8>,
    ignorable: Vec<bool>,
    pictographic: Vec<bool>,
    bidi: Vec<u8>,
    joining: Vec<u8>,
    vertical: Vec<u8>,
    /// 鏡の字（Bidi_Mirroring_Glyph）
    mirror: BTreeMap<u32, u32>,
    /// 大文字（言語なし。自分と同じものは載せない）
    upper: BTreeMap<u32, Vec<u32>>,
    /// トルコ語・アゼルバイジャン語で違うもの
    upper_turkic: BTreeMap<u32, Vec<u32>>,
    /// 小文字（条件のないもの。自分と同じものは載せない）
    lower: BTreeMap<u32, Vec<u32>>,
    /// 語頭の大文字（条件のないもの。自分と同じものは載せない）
    title: BTreeMap<u32, Vec<u32>>,
}

/// 1 字の写しの表 3 つ（自分と同じものは載せない）。
#[derive(Default)]
struct Cases {
    upper: BTreeMap<u32, Vec<u32>>,
    lower: BTreeMap<u32, Vec<u32>>,
    title: BTreeMap<u32, Vec<u32>>,
}

/// 値の並び `at` の範囲に `v` を置く。`seen` で、同じ符号位置に 2 度書いていないことを確かめる。
fn fill<T: Clone>(line: Line, at: &mut [T], seen: &mut [bool], (lo, hi): (usize, usize), v: T) -> Result<(), String> {
    for (x, s) in at[lo..=hi].iter_mut().zip(&mut seen[lo..=hi]) {
        if std::mem::replace(s, true) {
            return line.bad("同じ符号位置が 2 度出る");
        }
        *x = v.clone();
    }
    Ok(())
}

impl Ucd {
    fn parse(src: &Sources) -> Result<Ucd, String> {
        let UnicodeData { category, ccc, bidi, mirrored, decomposition, mut cases } = unicode_data(src)?;
        let (scripts, script, script_sets, script_set) = script_data(src)?;
        let one_default = |name: &'static str, want: &[&str]| {
            let all: Vec<_> = src.missing(name)?.into_iter().filter(|m| m.2.len() == want.len()).collect();
            match all.as_slice() {
                [(0, 0x10_ffff, v)] if v.as_slice() == want => Ok(()),
                _ => Err(format!("{name}：載っていない符号位置の値が {want:?} の 1 行でない")),
            }
        };
        one_default("auxiliary/GraphemeBreakProperty.txt", &["Other"])?;
        one_default("DerivedCoreProperties.txt", &["InCB", "None"])?;
        let (mut grapheme, mut seen) = (vec![0u8; CODES], vec![false; CODES]);
        for (line, f) in src.rows("auxiliary/GraphemeBreakProperty.txt") {
            let [range, name] = f[..] else { return line.bad("欄の数") };
            fill(line, &mut grapheme, &mut seen, line.range(range)?, line.index(&BREAKS, name)?)?;
        }
        let (mut conjunct, mut seen_c) = (vec![0u8; CODES], vec![false; CODES]);
        let (mut ignorable, mut seen_i) = (vec![false; CODES], vec![false; CODES]);
        // 大文字・小文字・語頭の大文字で変わる字（写しの照らし）
        const CHANGES: [&str; 3] = ["Changes_When_Uppercased", "Changes_When_Lowercased", "Changes_When_Titlecased"];
        let mut changed = [(); 3].map(|()| (vec![false; CODES], vec![false; CODES]));
        for (line, f) in src.rows("DerivedCoreProperties.txt") {
            match f[..] {
                [range, "InCB", name] => {
                    fill(line, &mut conjunct, &mut seen_c, line.range(range)?, line.index(&CONJUNCTS, name)?)?;
                }
                [range, "Default_Ignorable_Code_Point"] => {
                    fill(line, &mut ignorable, &mut seen_i, line.range(range)?, true)?;
                }
                [range, name] => {
                    if let Some(i) = CHANGES.iter().position(|x| *x == name) {
                        let (values, seen) = &mut changed[i];
                        fill(line, values, seen, line.range(range)?, true)?;
                    }
                }
                _ => return line.bad("欄の数"),
            }
        }
        let (mut pictographic, mut seen) = (vec![false; CODES], vec![false; CODES]);
        for (line, f) in src.rows("emoji/emoji-data.txt") {
            match f[..] {
                [range, "Extended_Pictographic"] => {
                    fill(line, &mut pictographic, &mut seen, line.range(range)?, true)?;
                }
                [_, _] => {}
                _ => return line.bad("欄の数"),
            }
        }
        for (name, some) in [("見えない字", &ignorable), ("絵文字", &pictographic)] {
            if !some.contains(&true) {
                return Err(format!("{name}の属性の行がない"));
            }
        }
        let bidi = bidi_data(src, &bidi)?;
        let joining = joining_data(src, &category)?;
        let mirror = mirror_data(src, &mirrored)?;
        let is = |c: usize, names: &[&str]| names.contains(&CATEGORIES[category[c] as usize]);
        // 開く・閉じる種類の鏡になる中立の字は、どれも鏡の字を持つ（対で落ちた行を見つける）
        for (c, _) in mirrored.iter().enumerate().filter(|x| *x.1) {
            if is(c, &["Ps", "Pe"]) && BIDI_CLASSES[bidi[c] as usize] == "ON" && !mirror.contains_key(&(c as u32)) {
                return Err(format!("U+{c:04X} が BidiMirroring.txt にない"));
            }
        }
        one_default("VerticalOrientation.txt", &["R"])?;
        let (mut vertical, mut seen) = (vec![0u8; CODES], vec![false; CODES]);
        for (line, f) in src.rows("VerticalOrientation.txt") {
            let [range, name] = f[..] else { return line.bad("欄の数") };
            fill(line, &mut vertical, &mut seen, line.range(range)?, line.index(&VERTICALS, name)?)?;
        }
        if let Some(c) = (0..CODES).find(|&c| !seen[c] && !is(c, &["Cn"])) {
            return Err(format!("U+{c:04X} が VerticalOrientation.txt にない"));
        }
        let excluded = exclusions(src, &decomposition, &ccc)?;
        let upper_turkic = special_casing(src, &mut cases)?;
        let Cases { upper, lower, title } = cases;
        let ucd = Ucd {
            category,
            ccc,
            decomposition,
            excluded,
            scripts,
            script,
            script_sets,
            script_set,
            grapheme,
            conjunct,
            ignorable,
            pictographic,
            bidi,
            joining,
            vertical,
            mirror,
            upper,
            upper_turkic,
            lower,
            title,
        };
        ucd.check_shape()?;
        // 写しの照らし：Changes_When_Uppercased などは「正準に分解した字を写すと変わる」（UAX #44）。語頭の大文字は、分解の頭の字が
        // 変わるかだけでは決まらない（後ろの字は小文字のまま）ので、分解しない字だけを照らす
        for (i, map) in [&ucd.upper, &ucd.lower, &ucd.title].into_iter().enumerate() {
            for (c, &want) in changed[i].0.iter().enumerate() {
                let full = ucd.full(c as u32);
                if (i < 2 || full.len() == 1) && full.iter().any(|d| map.contains_key(d)) != want {
                    return Err(format!("U+{c:04X} の写しが、DerivedCoreProperties.txt の {} と合わない", CHANGES[i]));
                }
            }
        }
        Ok(ucd)
    }

    /// ライブラリが当てにしている形を確かめる（版を上げて崩れたら、ここで止まる）。
    fn check_shape(&self) -> Result<(), String> {
        for (&c, d) in &self.decomposition {
            if !matches!(d.len(), 1 | 2) {
                return Err(format!("U+{c:04X} の正準の分解が 1 字か 2 字でない"));
            }
            if d.get(1).is_some_and(|x| self.decomposition.contains_key(x)) {
                return Err(format!("U+{c:04X} の分解の 2 つ目の字が、さらに分解する"));
            }
            if (0xac00..0xac00 + 11172).contains(&c) || self.full(c).len() > 4 {
                return Err(format!("U+{c:04X} の分解がハングルの音節か、4 字を超える"));
            }
        }
        for (&c, u) in self.upper.iter().chain(&self.upper_turkic) {
            if !(1..=3).contains(&u.len()) || u.contains(&0) {
                return Err(format!("U+{c:04X} の大文字が 1〜3 字でない"));
            }
        }
        for (&c, u) in self.title.iter() {
            if !(1..=3).contains(&u.len()) || u.contains(&0) {
                return Err(format!("U+{c:04X} の語頭の大文字が 1〜3 字でない"));
            }
        }
        // 1 → 多の小文字は `case.rs` が字で書いている
        let many: Vec<_> = self.lower.iter().filter(|(_, u)| u.len() != 1).collect();
        if many != [(&0x130, &vec![0x69, 0x307])] {
            return Err(format!("1 → 多の小文字が U+0130 だけでない：{many:x?}"));
        }
        if self.upper_turkic.values().any(|u| u.len() != 1) {
            return Err("トルコ語の大文字が 1 字でない".into());
        }
        // 対の括弧は BidiBrackets.txt を読まずに、その頭に書いてある決め（UAX #44）で導く：開く・閉じる種類（Ps・Pe）の中立の字（ON）
        // で、鏡の字を持つもの。鏡の字は反対の種類で、互いに相手を指す
        let brackets: Vec<(u32, u32)> =
            self.mirror.iter().map(|(&c, &m)| (c, m)).filter(|x| self.bracket(x.0)).collect();
        for &(c, m) in &brackets {
            if !self.bracket(m)
                || self.category[c as usize] == self.category[m as usize]
                || self.mirror.get(&m) != Some(&c)
            {
                return Err(format!("U+{c:04X} の対の括弧が、反対の種類の括弧でない"));
            }
        }
        // 正準に同じ括弧は 1 組だけ（UAX #9 の BD16。増えないと約束されている）
        let same: Vec<_> = brackets.iter().filter_map(|x| Some((x.0, self.decomposition.get(&x.0)?.clone()))).collect();
        if same != [(0x2329, vec![0x3008]), (0x232a, vec![0x3009])] {
            return Err(format!("正準に分解する括弧が U+2329・U+232A だけでない：{same:x?}"));
        }
        // GB11 と GB9 は絵文字と Extend が重ならないとして状態を持つ
        if (0..CODES).any(|c| self.pictographic[c] && self.grapheme[c] != 0) {
            return Err("絵文字の区切りの属性が Other でない".into());
        }
        Ok(())
    }

    /// 対の括弧の字か（Bidi_Paired_Bracket_Type が None でない）。
    fn bracket(&self, c: u32) -> bool {
        let k = c as usize;
        matches!(CATEGORIES[self.category[k] as usize], "Ps" | "Pe")
            && BIDI_CLASSES[self.bidi[k] as usize] == "ON"
            && self.mirror.contains_key(&c)
    }

    /// 双方向の並べ替えが要る字か（`unicode::Props::rtl`）。
    fn rtl(&self, c: usize) -> bool {
        RTL_CLASSES.contains(&BIDI_CLASSES[self.bidi[c] as usize])
    }

    /// 正準の分解の全部（並べ替えない）。
    fn full(&self, c: u32) -> Vec<u32> {
        let mut out = vec![c];
        while let Some(i) = out.iter().position(|x| self.decomposition.contains_key(x)) {
            let d = self.decomposition[&out[i]].clone();
            out.splice(i..=i, d);
        }
        out
    }

    /// `sumie` の `unicode::describe` が渡すはずのバイト。
    fn describe(&self, c: u32) -> Vec<u8> {
        let k = c as usize;
        let mut out = CATEGORIES[self.category[k] as usize].as_bytes().to_vec();
        out.push(self.ccc[k]);
        out.extend(self.scripts[self.script[k] as usize].bytes());
        let own = [self.script[k]];
        let set = match self.script_set[k] {
            0 => &own[..],
            n => &self.script_sets[n as usize - 1],
        };
        out.push(set.len() as u8);
        for &s in set {
            out.extend(self.scripts[s as usize].bytes());
        }
        out.extend([self.grapheme[k], self.conjunct[k]]);
        out.extend([self.ignorable[k], self.rtl(k), self.pictographic[k]].map(u8::from));
        out.extend([self.bidi[k], self.joining[k], self.vertical[k], u8::from(self.bracket(c))]);
        let mut chars = |v: &[u32]| {
            out.push(v.len() as u8);
            v.iter().for_each(|x| out.extend(x.to_be_bytes()));
        };
        match self.decomposition.get(&c) {
            Some(d) => chars(d),
            // ハングルの音節（Unicode の本文 §3.12）：終わりの子音があれば（LV・T）、なければ（L・V）
            None if (0xac00..=0xd7a3).contains(&c) => match (c - 0xac00) % 28 {
                0 => chars(&[0x1100 + (c - 0xac00) / 588, 0x1161 + (c - 0xac00) % 588 / 28]),
                t => chars(&[c - t, 0x11a7 + t]),
            },
            None => chars(&[]),
        }
        let upper = self.upper.get(&c).cloned().unwrap_or_else(|| vec![c]);
        chars(&upper);
        chars(self.upper_turkic.get(&c).unwrap_or(&upper));
        let own = vec![c];
        chars(self.lower.get(&c).unwrap_or(&own));
        chars(self.title.get(&c).unwrap_or(&own));
        chars(self.mirror.get(&c).map_or(&[], std::slice::from_ref));
        out
    }

    /// 全部の字の属性のダイジェスト：前の字と違うときだけ、符号位置（大きい桁が先の 4 バイト）と [`Ucd::describe`] のバイトを足す。
    fn digest(&self) -> String {
        let mut h = blake3::Hasher::new();
        let mut last = Vec::new();
        for c in ('\0'..=char::MAX).map(u32::from) {
            let d = self.describe(c);
            if d != last {
                h.update(&c.to_be_bytes());
                h.update(&d);
                last = d;
            }
        }
        h.finalize().to_hex().to_string()
    }
}

/// UnicodeData.txt：種類・結合のクラス・双方向の種類（照らすだけ）・右から左で鏡になるか（照らすだけ）・正準の分解・1 → 1 の大文字と小文字と
/// 語頭の大文字。
struct UnicodeData {
    category: Vec<u8>,
    ccc: Vec<u8>,
    bidi: Vec<Option<String>>,
    mirrored: Vec<bool>,
    decomposition: BTreeMap<u32, Vec<u32>>,
    cases: Cases,
}

fn unicode_data(src: &Sources) -> Result<UnicodeData, String> {
    let name = "UnicodeData.txt";
    let (mut category, mut ccc, mut bidi) = (vec![0u8; CODES], vec![0u8; CODES], vec![None; CODES]);
    let (mut decomposition, mut cases) = (BTreeMap::new(), Cases::default());
    let (mut mirrored, mut seen) = (vec![false; CODES], vec![false; CODES]);
    // `<…, First>` の行の、続きを待っている始まり
    let mut first: Option<(usize, String)> = None;
    for (n, l) in src.text(name).lines().enumerate() {
        let line = Line(name, n + 1);
        let f: Vec<&str> = l.split(';').collect();
        if f.len() != 15 {
            return line.bad("欄の数が 15 でない");
        }
        let code = line.code(f[0])?;
        let mut from = code as usize;
        if let Some((start, label)) = first.take() {
            if f[1].strip_prefix('<').and_then(|x| x.strip_suffix(", Last>")) != Some(label.as_str()) {
                return line.bad("First の行の次が、対になる Last でない");
            }
            from = start;
        } else if let Some(label) = f[1].strip_prefix('<').and_then(|x| x.strip_suffix(", First>")) {
            first = Some((from, label.to_string()));
            continue;
        }
        let class: u8 = f[3].parse().or_else(|_| line.bad("結合のクラス"))?;
        let gc = line.index(&CATEGORIES, f[2])?;
        if gc == 0 || from > code as usize {
            return line.bad("種類か範囲");
        }
        fill(line, &mut category, &mut seen, (from, code as usize), gc)?;
        ccc[from..=code as usize].fill(class);
        bidi[from..=code as usize].fill(Some(f[4].to_string()));
        match f[9] {
            "Y" => mirrored[from..=code as usize].fill(true),
            "N" => {}
            _ => return line.bad("鏡になるかの欄"),
        }
        let mapped = !f[5].is_empty() || f[12..].iter().any(|x| !x.is_empty());
        if mapped && from != code as usize {
            return line.bad("範囲の行に写しがある");
        }
        // `<…>` で始まるのは互換の分解（使わない）
        if !f[5].is_empty() && !f[5].starts_with('<') {
            decomposition.insert(code, line.codes(f[5])?);
        }
        // 語頭の大文字の欄は、空なら大文字と同じ（UAX #44）
        let title = if f[14].is_empty() { f[12] } else { f[14] };
        for (map, to) in [(&mut cases.upper, f[12]), (&mut cases.lower, f[13]), (&mut cases.title, title)] {
            if !to.is_empty() {
                let u = line.code(to)?;
                if u != code {
                    map.insert(code, vec![u]);
                }
            }
        }
    }
    if first.is_some() {
        return Err(format!("{name}：First の行のまま終わった"));
    }
    Ok(UnicodeData { category, ccc, bidi, mirrored, decomposition, cases })
}

type ScriptData = (Vec<String>, Vec<u8>, Vec<Vec<u8>>, Vec<u8>);

/// Scripts.txt・ScriptExtensions.txt（名前は PropertyValueAliases.txt で 4 文字に直す）。
fn script_data(src: &Sources) -> Result<ScriptData, String> {
    let mut short: BTreeMap<&str, &str> = BTreeMap::new();
    for (line, f) in src.rows("PropertyValueAliases.txt") {
        if f[0] == "sc" {
            let [_, tag, long, ..] = f[..] else { return line.bad("欄の数") };
            if tag.len() != 4 || !tag.bytes().all(|b| b.is_ascii_alphabetic()) || short.insert(long, tag).is_some() {
                return line.bad(format!("文字の種類の名前「{tag}」"));
            }
        }
    }
    let rows: Vec<_> = src.rows("Scripts.txt").collect();
    let mut used = BTreeSet::new();
    for (line, f) in &rows {
        let [_, long] = f[..] else { return line.bad("欄の数") };
        match short.get(long) {
            Some(&tag) => used.insert(tag),
            None => return line.bad(format!("知らない文字の種類「{long}」")),
        };
    }
    let head = ["Zyyy", "Zinh", "Zzzz"];
    let scripts: Vec<String> =
        head.into_iter().chain(used.into_iter().filter(|t| !head.contains(t))).map(str::to_string).collect();
    if scripts.len() > 256 {
        return Err("文字の種類が 256 を超えた（表の欄を広げる）".into());
    }
    let index = |line: Line, tag: &str| match scripts.iter().position(|s| s == tag) {
        Some(i) => Ok(i as u8),
        None => line.bad(format!("Scripts.txt に出ない文字の種類「{tag}」")),
    };
    match src.missing("Scripts.txt")?.as_slice() {
        [(0, 0x10_ffff, v)] if v[..] == ["Unknown"] => {}
        _ => return Err("Scripts.txt：載っていない符号位置の値が Unknown の 1 行でない".into()),
    }
    let (mut script, mut seen) = (vec![2u8; CODES], vec![false; CODES]);
    for (line, f) in &rows {
        fill(*line, &mut script, &mut seen, line.range(f[0])?, index(*line, short[f[1]])?)?;
    }
    match src.missing("ScriptExtensions.txt")?.as_slice() {
        [(0, 0x10_ffff, v)] if v[..] == ["<script>"] => {}
        _ => return Err("ScriptExtensions.txt：載っていない符号位置の値が <script> の 1 行でない".into()),
    }
    let mut sets: Vec<Vec<u8>> = Vec::new();
    let (mut set, mut seen) = (vec![0u8; CODES], vec![false; CODES]);
    for (line, f) in src.rows("ScriptExtensions.txt") {
        let [range, tags] = f[..] else { return line.bad("欄の数") };
        let mut tags: Vec<&str> = tags.split_ascii_whitespace().collect();
        tags.sort_unstable();
        tags.dedup();
        let list: Vec<u8> = tags.into_iter().map(|t| index(line, t)).collect::<Result<_, _>>()?;
        if list.is_empty() {
            return line.bad("文字の種類がない");
        }
        let k = sets.iter().position(|s| *s == list).unwrap_or_else(|| {
            sets.push(list);
            sets.len() - 1
        });
        let k = u8::try_from(k + 1).or_else(|_| line.bad("Script_Extensions の組が 255 を超えた（表の欄を広げる）"))?;
        fill(line, &mut set, &mut seen, line.range(range)?, k)?;
    }
    Ok((scripts, script, sets, set))
}

/// 双方向の種類（DerivedBidiClass.txt。載っていない符号位置は @missing の行の値）。UnicodeData.txt の値とも照らす。
fn bidi_data(src: &Sources, listed: &[Option<String>]) -> Result<Vec<u8>, String> {
    let name = "extracted/DerivedBidiClass.txt";
    let mut class = vec![""; CODES];
    for (lo, hi, v) in src.missing(name)? {
        let v = match v[..] {
            ["Left_To_Right"] => "L",
            ["Right_To_Left"] => "R",
            ["Arabic_Letter"] => "AL",
            ["European_Terminator"] => "ET",
            _ => return Err(format!("{name}：知らない @missing の値 {v:?}")),
        };
        class[lo..=hi].fill(v);
    }
    let mut seen = vec![false; CODES];
    for (line, f) in src.rows(name) {
        let [range, v] = f[..] else { return line.bad("欄の数") };
        line.index(&BIDI_CLASSES, v)?;
        fill(line, &mut class, &mut seen, line.range(range)?, v)?;
    }
    for (c, (got, want)) in class.iter().zip(listed).enumerate() {
        if got.is_empty() || want.as_ref().is_some_and(|w| w != got) {
            return Err(format!("{name}：U+{c:04X} の値が UnicodeData.txt と違うか、ない"));
        }
    }
    class.into_iter().map(|c| Line(name, 0).index(&BIDI_CLASSES, c)).collect()
}

/// 接続の種類（DerivedJoiningType.txt。載っていなければ U）と、シリア文字の 2 つの組（ArabicShaping.txt）。ArabicShaping.txt の値と、
/// その頭の決め（載っていない字は、種類が Mn・Me・Cf なら T、ほかは U）とも照らす。
fn joining_data(src: &Sources, category: &[u8]) -> Result<Vec<u8>, String> {
    let name = "extracted/DerivedJoiningType.txt";
    if src.missing(name)? != [(0, 0x10_ffff, vec!["Non_Joining"])] {
        return Err(format!("{name}：載っていない符号位置の値が Non_Joining の 1 行でない"));
    }
    let (mut joining, mut seen) = (vec![0u8; CODES], vec![false; CODES]);
    for (line, f) in src.rows(name) {
        let [range, v] = f[..] else { return line.bad("欄の数") };
        fill(line, &mut joining, &mut seen, line.range(range)?, line.index(&JOININGS[..6], v)?)?;
    }
    let mut want: Vec<u8> =
        category.iter().map(|&g| if matches!(CATEGORIES[g as usize], "Mn" | "Me" | "Cf") { 5 } else { 0 }).collect();
    let (mut groups, mut listed) = (Vec::new(), vec![false; CODES]);
    for (line, f) in src.rows("ArabicShaping.txt") {
        let [code, _, kind, group] = f[..] else { return line.bad("欄の数") };
        let (c, kind) = (line.code(code)? as usize, line.index(&JOININGS[..6], kind)?);
        fill(line, &mut want, &mut listed, (c, c), kind)?;
        if let Some(g) = JOININGS[6..].iter().position(|&g| g == group) {
            if JOININGS[kind as usize] != "R" {
                return line.bad("シリア文字の組の接続の種類が R でない");
            }
            groups.push((c, g as u8 + 6));
        }
    }
    if let Some(c) = (0..CODES).find(|&c| joining[c] != want[c]) {
        return Err(format!("U+{c:04X} の接続の種類が、DerivedJoiningType.txt と ArabicShaping.txt で違う"));
    }
    if (6..8).any(|g| !groups.iter().any(|x| x.1 == g)) {
        return Err("ArabicShaping.txt にシリア文字の組がない".into());
    }
    groups.into_iter().for_each(|(c, g)| joining[c] = g);
    Ok(joining)
}

/// 鏡の字（BidiMirroring.txt）。UnicodeData.txt の「右から左で鏡になる」字だけが持つ。
fn mirror_data(src: &Sources, mirrored: &[bool]) -> Result<BTreeMap<u32, u32>, String> {
    let mut out = BTreeMap::new();
    for (line, f) in src.rows("BidiMirroring.txt") {
        let [c, m] = f[..] else { return line.bad("欄の数") };
        let (c, m) = (line.code(c)?, line.code(m)?);
        if !mirrored[c as usize] || c == m || out.insert(c, m).is_some() {
            return line.bad("鏡にならない字か、自分か、2 度出る字");
        }
    }
    // どの行も互いに相手を指す（片側だけなら、行が落ちているか、相手が違う）
    if let Some((c, m)) = out.iter().find(|&(c, m)| out.get(m) != Some(c)) {
        return Err(format!("BidiMirroring.txt：U+{c:04X} の相手 U+{m:04X} が、U+{c:04X} を指さない"));
    }
    if out.is_empty() { Err("BidiMirroring.txt に行がない".into()) } else { Ok(out) }
}

/// 合成の除外（DerivedNormalizationProps.txt の Full_Composition_Exclusion）。UAX #15 §5.1 の 4 つの種類（CompositionExclusions.txt に
/// 載るもの・1 字への分解・クラスが 0 でない字の絡む分解）から求めたものとも照らす。
fn exclusions(src: &Sources, decomposition: &BTreeMap<u32, Vec<u32>>, ccc: &[u8]) -> Result<BTreeSet<u32>, String> {
    let set = |name: &'static str, prop: Option<&str>| {
        let mut out = BTreeSet::new();
        for (line, f) in src.rows(name) {
            if prop.is_none() || f.get(1).copied() == prop {
                let (lo, hi) = line.range(f[0])?;
                out.extend(lo as u32..=hi as u32);
            }
        }
        Ok::<_, String>(out)
    };
    let full = set("DerivedNormalizationProps.txt", Some("Full_Composition_Exclusion"))?;
    let mut derived = set("CompositionExclusions.txt", None)?;
    let starter = |c: u32| ccc[c as usize] == 0;
    for (&c, d) in decomposition {
        if d.len() == 1 || !starter(c) || !starter(d[0]) {
            derived.insert(c);
        }
    }
    if full.is_empty() || full != derived {
        return Err("合成の除外が、UAX #15 の決めから求めたものと違う".into());
    }
    Ok(full)
}

/// SpecialCasing.txt：条件のない行で写しを直し、トルコ語・アゼルバイジャン語で違う大文字を返す。
fn special_casing(src: &Sources, cases: &mut Cases) -> Result<BTreeMap<u32, Vec<u32>>, String> {
    let mut conditional = Vec::new();
    for (line, f) in src.rows("SpecialCasing.txt") {
        // <符号位置>; <小文字>; <見出し>; <大文字>;（<条件>;）
        let (condition, tail) = match f[..] {
            [_, _, _, _, tail] => ("", tail),
            [_, _, _, _, condition, tail] => (condition, tail),
            _ => return line.bad("欄の数"),
        };
        if !tail.is_empty() {
            return line.bad("行の終わりに知らない欄");
        }
        let (code, to) = (line.code(f[0])?, [line.codes(f[3])?, line.codes(f[1])?, line.codes(f[2])?]);
        if condition.is_empty() {
            for (map, to) in [&mut cases.upper, &mut cases.lower, &mut cases.title].into_iter().zip(to) {
                if to == [code] {
                    map.remove(&code);
                } else {
                    map.insert(code, to);
                }
            }
        } else {
            conditional.push((line, code, to, condition));
        }
    }
    let mut langs: BTreeMap<&str, BTreeMap<u32, Vec<u32>>> = BTreeMap::new();
    // 条件つきの小文字と語頭の大文字（`case.rs` が字で書いているもの。リトアニア語は持たない）
    let mut written = Vec::new();
    for (line, code, [upper, lower, title], condition) in conditional {
        let of = |map: &BTreeMap<u32, Vec<u32>>| map.get(&code).cloned().unwrap_or_else(|| vec![code]);
        if !condition.starts_with("lt") {
            if lower != of(&cases.lower) {
                written.push((condition, code, lower));
            }
            if title != of(&cases.title) {
                written.push((condition, code, title));
            }
        }
        if upper == of(&cases.upper) {
            continue; // 小文字か見出しだけの行
        }
        match condition {
            "tr" | "az" => {
                langs.entry(condition).or_default().insert(code, upper);
            }
            // リトアニア語：点のある字の後ろの、上の点（U+0307）を大文字で消す。持たない
            "lt After_Soft_Dotted" if code == 0x307 && upper.is_empty() => {}
            _ => return line.bad(format!("知らない条件の大文字「{condition}」")),
        }
    }
    let mut want = vec![("Final_Sigma", 0x3a3, vec![0x3c2])];
    for [lang, after, before] in [["tr", "tr After_I", "tr Not_Before_Dot"], ["az", "az After_I", "az Not_Before_Dot"]]
    {
        want.extend([(lang, 0x130, vec![0x69]), (after, 0x307, vec![]), (before, 0x49, vec![0x131])]);
        want.push((lang, 0x69, vec![0x130]));
    }
    want.sort();
    written.sort();
    if written != want {
        return Err(format!("SpecialCasing.txt：条件つきの小文字か語頭の大文字が知っているものと違う：{written:x?}"));
    }
    let (tr, az) = (langs.remove("tr").unwrap_or_default(), langs.remove("az").unwrap_or_default());
    if tr.is_empty() || tr != az {
        return Err("SpecialCasing.txt：トルコ語とアゼルバイジャン語の大文字が同じでない".into());
    }
    Ok(tr)
}

/// 書き出すファイル（名前と中身）。
fn render(src: &Sources, ucd: &Ucd) -> Result<Vec<(&'static str, String)>, String> {
    let mut out = vec![
        ("tables.rs", render_tables(ucd)?),
        ("testdata/graphemes.txt", grapheme_excerpt(src)?),
        ("testdata/normalization.txt", normalization_excerpt(src)?),
        ("testdata/bidi.txt", bidi_excerpt(src)?),
    ];
    let mut d = format!(
        "# gen-unicode が書く（手で変えない）。Unicode {VERSION}\n# source：元のデータと SHA-256。output：書いたファイルと BLAKE3。\
         properties：全部の字の属性の BLAKE3\n"
    );
    for (name, sha) in SOURCES {
        let _ = writeln!(d, "source {name} {sha}");
    }
    for (name, text) in &out {
        let _ = writeln!(d, "output {name} {}", blake3::hash(text.as_bytes()).to_hex());
    }
    let _ = writeln!(d, "properties {}", ucd.digest());
    out.push(("DIGESTS.txt", d));
    Ok(out)
}

/// 同じ塊を 1 つにまとめる（出てきた順）。塊の並びと、塊の番号の並びを返す。
fn blocks(v: &[u16], size: usize) -> (Vec<u16>, Vec<u16>) {
    let mut ids: BTreeMap<&[u16], u16> = BTreeMap::new();
    let (mut data, mut index) = (Vec::new(), Vec::new());
    for b in v.chunks_exact(size) {
        let next = ids.len() as u16;
        let id = *ids.entry(b).or_insert(next);
        if id == next && usize::from(id) * size == data.len() {
            data.extend_from_slice(b);
        }
        index.push(id);
    }
    (data, index)
}

/// 符号位置を 21 ビットずつ詰める（前のものが上）。
fn pack(v: &[u32]) -> u64 {
    v.iter().fold(0, |x, &c| (x << 21) | u64::from(c))
}

fn render_tables(ucd: &Ucd) -> Result<String, String> {
    let mut rows: Vec<[u8; 9]> = Vec::new();
    let mut ids: BTreeMap<[u8; 9], u16> = BTreeMap::new();
    let mut leaf = Vec::with_capacity(CODES);
    for k in 0..CODES {
        let c = k as u32;
        let flag = |on: bool, bit: u8| if on { bit } else { 0 };
        let upper = ucd.upper.get(&c).map_or(0, Vec::len);
        let flags = flag(ucd.ignorable[k], FLAG_IGNORABLE)
            | flag(ucd.mirror.contains_key(&c), FLAG_MIRROR)
            | flag(ucd.pictographic[k], FLAG_PICTOGRAPHIC)
            | flag(ucd.decomposition.contains_key(&c), FLAG_DECOMPOSES)
            | flag(upper == 1, FLAG_UPPER)
            | flag(upper > 1, FLAG_UPPER_MANY);
        let row = [
            ucd.category[k],
            ucd.ccc[k],
            ucd.script[k],
            ucd.script_set[k],
            ucd.grapheme[k],
            ucd.conjunct[k],
            flags,
            ucd.bidi[k],
            ucd.joining[k] | (ucd.vertical[k] << 4),
        ];
        let id = *ids.entry(row).or_insert_with(|| {
            rows.push(row);
            (rows.len() - 1) as u16
        });
        leaf.push(id);
    }
    if rows.len() > usize::from(u16::MAX) {
        return Err("属性の行が多すぎる".into());
    }
    let (leaf, middle) = blocks(&leaf, 16);
    let (middle, top) = blocks(&middle, 32);
    if top.iter().any(|&b| b > 255) {
        return Err("上の段の塊の番号が 255 を超えた（表の欄を広げる）".into());
    }
    let (mut at, mut sets) = (vec![0usize], Vec::<u8>::new());
    for s in &ucd.script_sets {
        sets.extend(s);
        at.push(sets.len());
    }
    let decompose: Vec<u64> =
        ucd.decomposition.iter().map(|(&c, d)| pack(&[c, d[0], d.get(1).copied().unwrap_or(0)])).collect();
    let mut compose: Vec<u64> = ucd
        .decomposition
        .iter()
        .filter(|(c, d)| d.len() == 2 && !ucd.excluded.contains(c))
        .map(|(&c, d)| pack(&[d[0], d[1], c]))
        .collect();
    compose.sort_unstable();
    if compose.windows(2).any(|w| w[0] >> 21 == w[1] >> 21) {
        return Err("同じ 2 字が 2 つの字に合成される".into());
    }
    let single = |m: &BTreeMap<u32, Vec<u32>>| -> Vec<u64> {
        m.iter().filter(|(_, u)| u.len() == 1).map(|(&c, u)| pack(&[c, u[0]])).collect()
    };
    let several = |m: &BTreeMap<u32, Vec<u32>>| -> Vec<[u32; 4]> {
        let longer = m.iter().filter(|(_, u)| u.len() > 1);
        longer.map(|(&c, u)| [c, u[0], u[1], u.get(2).copied().unwrap_or(0)]).collect()
    };
    let many = several(&ucd.upper);
    // 語頭の大文字は、大文字と違うものだけ（変わらない字は自分を書く）
    let mut title = BTreeMap::new();
    for &c in ucd.upper.keys().chain(ucd.title.keys()) {
        let t = ucd.title.get(&c).cloned().unwrap_or_else(|| vec![c]);
        if ucd.upper.get(&c) != Some(&t) {
            title.insert(c, t);
        }
    }
    let mut s = format!(
        "//! Unicode {VERSION} の表。`cargo run -p sumie-tools -- gen-unicode` が作る。**手で変えない**（作り方は\n\
         //! `crates/sumie-tools/src/gen_unicode.rs`、元のデータの出どころとライセンス（Unicode License v3）は `README.md`・\n\
         //! `LICENSE-UNICODE`）。\n\
         //!\n\
         //! © 2026 Unicode®, Inc. の Unicode Character Database {VERSION} から作った。\n"
    );
    let mut table = |doc: &str, name: &str, ty: &str, items: Vec<String>| {
        let _ = write!(s, "\n/// {doc}\n#[rustfmt::skip]\npub(super) static {name}: [{ty}; {}] = [\n", items.len());
        let mut line = String::new();
        for i in items {
            if line.len() + i.len() + 2 > 114 {
                let _ = writeln!(s, "   {line}");
                line.clear();
            }
            let _ = write!(line, " {i},");
        }
        let _ = write!(s, "   {line}\n];\n");
    };
    fn dec<T: ToString>(v: &[T]) -> Vec<String> {
        v.iter().map(T::to_string).collect()
    }
    fn hex<T: std::fmt::LowerHex>(v: &[T]) -> Vec<String> {
        v.iter().map(|x| format!("{x:#x}")).collect()
    }
    table("符号位置の上の桁（>> 9）から `MIDDLE` の塊（32 個ずつ）の番号。", "TOP", "u8", dec(&top));
    table("次の 5 ビットから `LEAF` の塊（16 個ずつ）の番号。", "MIDDLE", "u16", dec(&middle));
    table("下の 4 ビットから `ROWS` の行の番号。", "LEAF", "u16", dec(&leaf));
    table(
        "属性の行：種類・結合のクラス・文字の種類・Script_Extensions の組（0 は載っていない）・区切り・子音のつながり・旗・双方向の種類・\
         接続の種類（下の 4 ビット）と縦書きの向き。",
        "ROWS",
        "[u8; 9]",
        rows.iter().map(|r| format!("{r:?}")).collect(),
    );
    table(
        "文字の種類の名前（ISO 15924）。",
        "SCRIPT_TAGS",
        "[u8; 4]",
        ucd.scripts.iter().map(|t| format!("*b\"{t}\"")).collect(),
    );
    table(
        "Script_Extensions の組の、`SCRIPT_SETS` の中の始まり（終わりは次の組の始まり）。",
        "SCRIPT_SET_AT",
        "u16",
        dec(&at),
    );
    table("Script_Extensions の組の中身（文字の種類の番号）。", "SCRIPT_SETS", "u8", dec(&sets));
    table(
        "1 段の正準の分解：字・1 つ目・2 つ目（ないときは 0）を 21 ビットずつ詰めて、小さい順に。",
        "DECOMPOSE",
        "u64",
        hex(&decompose),
    );
    table(
        "正準の合成：1 つ目・2 つ目・合成した字を 21 ビットずつ詰めて、小さい順に（合成の除外を除く）。",
        "COMPOSE",
        "u64",
        hex(&compose),
    );
    table("1 → 1 の大文字：字・大文字を 21 ビットずつ詰めて、小さい順に。", "UPPER", "u64", hex(&single(&ucd.upper)));
    table(
        "1 → 多の大文字：字・大文字 3 つ（2 字なら終わりは 0）。小さい順に。",
        "UPPER_MANY",
        "[u32; 4]",
        many.iter().map(|r| format!("[{}]", hex(r).join(", "))).collect(),
    );
    table(
        "トルコ語・アゼルバイジャン語だけの大文字（`UPPER` と同じ形）。",
        "UPPER_TURKIC",
        "u64",
        hex(&single(&ucd.upper_turkic)),
    );
    table("1 → 1 の小文字（`UPPER` と同じ形）。", "LOWER", "u64", hex(&single(&ucd.lower)));
    table(
        "大文字と違う、1 → 1 の語頭の大文字（`UPPER` と同じ形。変わらない字は自分）。",
        "TITLE",
        "u64",
        hex(&single(&title)),
    );
    table(
        "大文字と違う、1 → 多の語頭の大文字（`UPPER_MANY` と同じ形）。",
        "TITLE_MANY",
        "[u32; 4]",
        several(&title).iter().map(|r| format!("[{}]", hex(r).join(", "))).collect(),
    );
    let mirror: Vec<u64> = ucd.mirror.iter().map(|(&c, &m)| pack(&[c, m])).collect();
    table("右から左の鏡の字（`UPPER` と同じ形）。", "MIRROR", "u64", hex(&mirror));
    Ok(s)
}

/// 試験の抜き出しの頭の文。
fn excerpt_head(file: &str, what: &str) -> String {
    format!(
        "# gen-unicode が {file}（Unicode {VERSION}）から抜き出した。手で変えない。{what}\n\
         # © 2026 Unicode®, Inc. ライセンスは ../LICENSE-UNICODE\n"
    )
}

/// GraphemeBreakTest の 1 行：注釈を除いた文・字の並び・区切る位置（字の番号）。
type GraphemeTest = (Line, String, Vec<u32>, Vec<u32>);

fn grapheme_tests(src: &Sources) -> Result<Vec<GraphemeTest>, String> {
    let mut out = Vec::new();
    for (line, f) in src.rows("auxiliary/GraphemeBreakTest.txt") {
        let [text] = f[..] else { return line.bad("欄の数") };
        let (mut chars, mut cuts) = (Vec::new(), Vec::new());
        for (i, x) in text.split_ascii_whitespace().enumerate() {
            match (i % 2, x) {
                (0, "÷") => cuts.push(chars.len() as u32),
                (0, "×") => {}
                (1, x) => chars.push(line.code(x)?),
                _ => return line.bad("÷・× と字が交互でない"),
            }
        }
        if chars.is_empty() || cuts.first() != Some(&0) || cuts.last() != Some(&(chars.len() as u32)) {
            return line.bad("両端が ÷ でない");
        }
        out.push((line, text.to_string(), chars, cuts));
    }
    if out.is_empty() { Err("GraphemeBreakTest.txt に試験がない".into()) } else { Ok(out) }
}

fn grapheme_excerpt(src: &Sources) -> Result<String, String> {
    let mut s = excerpt_head("auxiliary/GraphemeBreakTest.txt", "注釈を除いた全部の行");
    for (_, text, _, _) in grapheme_tests(src)? {
        let _ = writeln!(s, "{text}");
    }
    Ok(s)
}

/// NormalizationTest の 1 行：部の番号・5 つの欄。
type NormalizationTest = (Line, u32, [Vec<u32>; 5]);

fn normalization_tests(src: &Sources) -> Result<Vec<NormalizationTest>, String> {
    let (mut out, mut part) = (Vec::new(), None);
    for (line, f) in src.rows("NormalizationTest.txt") {
        if let [p] = f[..] {
            match p.strip_prefix("@Part").and_then(|x| x.parse().ok()) {
                Some(n) => part = Some(n),
                None => return line.bad("部の行でない"),
            }
            continue;
        }
        let (Some(part), [a, b, c, d, e, ""]) = (part, &f[..]) else { return line.bad("欄の数") };
        let v = [line.codes(a)?, line.codes(b)?, line.codes(c)?, line.codes(d)?, line.codes(e)?];
        if v.iter().any(Vec::is_empty) {
            return line.bad("空の欄");
        }
        out.push((line, part, v));
    }
    if out.is_empty() { Err("NormalizationTest.txt に試験がない".into()) } else { Ok(out) }
}

fn normalization_excerpt(src: &Sources) -> Result<String, String> {
    let mut s = excerpt_head("NormalizationTest.txt", "部ごとに間を置いて抜いた行（欄は 元; NFC; NFD; NFKC; NFKD）");
    let mut counts = BTreeMap::new();
    for (_, part, v) in normalization_tests(src)? {
        let n: &mut usize = counts.entry(part).or_default();
        // 部 0（決まった例）と部 5（続けて合成する字）は全部、1 字ずつの部 1 はまばらに（全部の字はダイジェストが見る）
        let every = match part {
            1 => 100,
            2 => 16,
            3 => 4,
            4 => 8,
            _ => 1,
        };
        if n.is_multiple_of(every) {
            let col = |c: &Vec<u32>| c.iter().map(|x| format!("{x:04X}")).collect::<Vec<_>>().join(" ");
            let _ = writeln!(s, "{}", v.iter().map(col).collect::<Vec<_>>().join(";"));
        }
        *n += 1;
    }
    Ok(s)
}

/// 双方向の試験の 1 件。
struct BidiCase {
    line: Line,
    chars: Vec<u32>,
    /// 段落の向き（0：左から右・1：右から左・2：初めの強い字）
    base: u32,
    /// 段落の段（BidiCharacterTest だけが書く）
    paragraph: Option<u32>,
    /// 字ごとの段（取り除く字は `None`）
    levels: Vec<Option<u8>>,
    /// 見た目の順（取り除く字を除いた番号）
    order: Vec<u32>,
}

impl BidiCase {
    /// 抜き出しの行：字; 向き; 段落の段（書いてなければ空）; 段; 順
    fn row(&self) -> String {
        let join = |v: Vec<String>| v.join(" ");
        format!(
            "{};{};{};{};{}",
            join(self.chars.iter().map(|c| format!("{c:04X}")).collect()),
            self.base,
            self.paragraph.map(|p| p.to_string()).unwrap_or_default(),
            join(self.levels.iter().map(|l| l.map_or("x".into(), |l| l.to_string())).collect()),
            join(self.order.iter().map(u32::to_string).collect()),
        )
    }
}

/// 段の並び（`x` は取り除く字）と、見た目の順を読む。段のある字がちょうど 1 度ずつ順に出ることも確かめる。
fn bidi_answer(line: Line, levels: &str, order: &str) -> Result<(Vec<Option<u8>>, Vec<u32>), String> {
    let mut v = Vec::new();
    for x in levels.split_ascii_whitespace() {
        v.push(if x == "x" { None } else { Some(x.parse().or_else(|_| line.bad("段"))?) });
    }
    let mut o: Vec<u32> = Vec::new();
    for x in order.split_ascii_whitespace() {
        o.push(x.parse().or_else(|_| line.bad("順"))?);
    }
    let mut sorted = o.clone();
    sorted.sort_unstable();
    if !sorted.into_iter().eq((0u32..).zip(&v).filter(|x| x.1.is_some()).map(|x| x.0)) {
        return line.bad("順に出る番号が、段のある字と合わない");
    }
    Ok((v, o))
}

/// BidiTest.txt：種類の並びを、種類ごとの字（[`BIDI_SAMPLES`]）に直す。1 行が、向きの数だけの試験になる。
fn bidi_class_tests(src: &Sources) -> Result<Vec<BidiCase>, String> {
    let name = "BidiTest.txt";
    let (mut out, mut levels, mut order, mut answer) = (Vec::new(), None, None, None);
    for (line, f) in src.rows(name) {
        if let Some(x) = f[0].strip_prefix("@Levels:") {
            (levels, answer) = (Some(x), None);
            continue;
        }
        if let Some(x) = f[0].strip_prefix("@Reorder:") {
            (order, answer) = (Some(x), None);
            continue;
        }
        let ([classes, bits], Some(l), Some(o)) = (&f[..], levels, order) else { return line.bad("行の形") };
        if answer.is_none() {
            answer = Some(bidi_answer(line, l, o)?);
        }
        let Some((levels, order)) = &answer else { return line.bad("答えがない") };
        let mut chars = Vec::new();
        for c in classes.split_ascii_whitespace() {
            chars.push(u32::from(BIDI_SAMPLES[line.index(&BIDI_CLASSES, c)? as usize]));
        }
        let bits = u32::from_str_radix(bits, 16).or_else(|_| line.bad("向きのビット"))?;
        if chars.len() != levels.len() || bits == 0 || bits > 7 {
            return line.bad("字の数か、向きのビット");
        }
        for (bit, base) in [(1, 2), (2, 0), (4, 1)] {
            if bits & bit != 0 {
                let (chars, levels, order) = (chars.clone(), levels.clone(), order.clone());
                out.push(BidiCase { line, chars, base, paragraph: None, levels, order });
            }
        }
    }
    if out.is_empty() { Err(format!("{name} に試験がない")) } else { Ok(out) }
}

fn bidi_character_tests(src: &Sources) -> Result<Vec<BidiCase>, String> {
    let name = "BidiCharacterTest.txt";
    let mut out = Vec::new();
    for (line, f) in src.rows(name) {
        let [chars, base, paragraph, levels, order] = f[..] else { return line.bad("欄の数") };
        let chars = line.codes(chars)?;
        let (levels, order) = bidi_answer(line, levels, order)?;
        let (Ok(base @ 0..=2), Ok(p @ 0..=1)) = (base.parse(), paragraph.parse()) else { return line.bad("向き") };
        if chars.len() != levels.len() {
            return line.bad("字の数");
        }
        out.push(BidiCase { line, chars, base, paragraph: Some(p), levels, order });
    }
    if out.is_empty() { Err(format!("{name} に試験がない")) } else { Ok(out) }
}

/// 決まった種のハッシュで `every` 件に 1 件を選ぶ。
fn picked(row: &str, every: u64) -> bool {
    let h = blake3::hash(format!("sumie bidi {row}").as_bytes());
    h.as_bytes()[..8].iter().fold(0u64, |x, &b| (x << 8) | u64::from(b)).is_multiple_of(every)
}

fn bidi_excerpt(src: &Sources) -> Result<String, String> {
    let what = "手で書かれた例の全部と、ほかから決まった種のハッシュで抜いた行（欄は 字; 向き 0 左から右・1 右から左・2 初めの強い字; 段落の段（BidiTest.txt の行は、元に書いていないので空）; 段（x は X9 で取り除く字）; 見た目の順）";
    let mut s = excerpt_head("BidiCharacterTest.txt・BidiTest.txt", what);
    // 手で書かれた例（括弧の並べ替えの節より前）は全部、機械で作られた例はまばらに
    let made = src.text("BidiCharacterTest.txt").lines().position(|l| l.starts_with("# Permutations of sequences"));
    let made = made.ok_or("BidiCharacterTest.txt の節の見出しが変わった")?;
    for t in bidi_character_tests(src)? {
        let row = t.row();
        if t.line.1 <= made || picked(&row, 400) {
            let _ = writeln!(s, "{row}");
        }
    }
    for t in bidi_class_tests(src)? {
        let row = t.row();
        if picked(&row, 1500) {
            let _ = writeln!(s, "{row}");
        }
    }
    Ok(s)
}

/// 双方向の公式の試験の全件を、ライブラリと照らす。
fn check_bidi(src: &Sources) -> Result<(), String> {
    for (name, tests) in
        [("BidiTest.txt", bidi_class_tests(src)?), ("BidiCharacterTest.txt", bidi_character_tests(src)?)]
    {
        for t in &tests {
            let base = [BidiBase::Ltr, BidiBase::Rtl, BidiBase::Auto][t.base as usize];
            let (mut levels, mut order) = (Vec::new(), Vec::new());
            let paragraph = bidi_levels(&chars_of(&t.chars)?, base, &mut |l| levels.push(l));
            let paragraph = paragraph.map_err(|e| format!("{e:?}"))?;
            bidi_order(&levels, &mut |i| order.push(i)).map_err(|e| format!("{e:?}"))?;
            let shown: Vec<Option<u8>> = levels.iter().zip(&t.levels).map(|(&l, w)| w.map(|_| l)).collect();
            order.retain(|&i| t.levels.get(i as usize).is_some_and(Option::is_some));
            if levels.len() != t.levels.len()
                || shown != t.levels
                || order != t.order
                || t.paragraph.is_some_and(|p| p != u32::from(paragraph))
            {
                return t.line.bad(format!("{}：段落 {paragraph}・段 {levels:?}・順 {order:?}", t.row()));
            }
        }
        println!("{name} の {} 件が全部合った", tests.len());
    }
    Ok(())
}

fn chars_of(v: &[u32]) -> Result<Vec<char>, String> {
    v.iter().map(|&x| char::from_u32(x).ok_or_else(|| format!("代用符号位置 {x:04X}"))).collect()
}

/// 組み込んだライブラリの答えを、元のデータと公式の試験の全件で照らす。
fn check_library(src: &Sources, ucd: &Ucd) -> Result<(), String> {
    let mut chars = 0usize;
    for c in '\0'..=char::MAX {
        let mut got = Vec::new();
        unicode_describe(c, &mut |b| got.extend_from_slice(b));
        let want = ucd.describe(c.into());
        if got != want {
            return Err(format!("U+{:04X} の属性が元のデータと違う：\n  {got:02x?}\n  {want:02x?}", u32::from(c)));
        }
        chars += 1;
    }
    println!("全部の字の属性 {chars} が元のデータと同じ");

    let tests = grapheme_tests(src)?;
    for (line, text, chars, cuts) in &tests {
        let mut got = vec![0];
        unicode_clusters(&chars_of(chars)?, &mut |start, end| {
            if got.last() == Some(&start) {
                got.push(end);
            }
        })
        .map_err(|e| format!("{e:?}"))?;
        if got != *cuts {
            return line.bad(format!("{text}：区切りが {got:?}（期待 {cuts:?}）"));
        }
    }
    println!("GraphemeBreakTest.txt の {} 件が全部合った", tests.len());

    let normalize = |v: &[u32], compose: bool| -> Result<Vec<u32>, String> {
        let mut out = Vec::new();
        unicode_normalize(&chars_of(v)?, compose, &mut |c| out.push(u32::from(c))).map_err(|e| format!("{e:?}"))?;
        Ok(out)
    };
    let tests = normalization_tests(src)?;
    let mut listed = BTreeSet::new();
    for (line, part, v) in &tests {
        let [source, nfc, nfd, nfkc, nfkd] = v;
        if *part == 1 {
            let [c] = source[..] else { return line.bad("部 1 の元の欄が 1 字でない") };
            listed.insert(c);
        }
        // ファイルの頭の決まり（NFKC・NFKD への写しは持たないので、NFC・NFD の分だけ）
        for (from, compose, want) in [
            (source, true, nfc),
            (nfc, true, nfc),
            (nfd, true, nfc),
            (nfkc, true, nfkc),
            (nfkd, true, nfkc),
            (source, false, nfd),
            (nfc, false, nfd),
            (nfd, false, nfd),
            (nfkc, false, nfkd),
            (nfkd, false, nfkd),
        ] {
            let got = normalize(from, compose)?;
            if got != *want {
                let form = if compose { "NFC" } else { "NFD" };
                return line.bad(format!("{from:04X?} の {form} が {got:04X?}（期待 {want:04X?}）"));
            }
        }
    }
    let mut others = 0usize;
    for c in ('\0'..=char::MAX).map(u32::from).filter(|c| !listed.contains(c)) {
        if normalize(&[c], true)? != [c] || normalize(&[c], false)? != [c] {
            return Err(format!("NormalizationTest.txt の部 1 にない U+{c:04X} が変わる"));
        }
        others += 1;
    }
    println!("NormalizationTest.txt の {} 件（NFC・NFD）と、部 1 にない {others} 字が全部合った", tests.len());
    check_bidi(src)
}

fn sha256_of(path: &Path) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!("{} がない（--ucd で元のデータのフォルダを渡す）", path.display()));
    }
    for (cmd, args) in [("shasum", &["-a", "256"][..]), ("sha256sum", &[])] {
        if let Ok(o) = Command::new(cmd).args(args).arg(path).output()
            && o.status.success()
        {
            return Ok(String::from_utf8_lossy(&o.stdout).split_whitespace().next().unwrap_or("").to_string());
        }
    }
    Err("shasum も sha256sum もない".into())
}
