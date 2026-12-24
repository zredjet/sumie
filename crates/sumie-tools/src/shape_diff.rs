//! `shape-diff`：組版の照らし（m5-plan.md §5.3・A4）。書体・字の並び・feature・軸・大きさを与え、2 つの組版の、字形の番号・
//! まとまり・送り・ずれを全部比べる。軸は [`Input`] に口があるだけで、`run` の入力は渡さない（可変の書体は、既定の座標で照らす）。
//!
//! `shape-diff [--fonts system|<dir>] [--filter <書体名の一部>] [--random N] [--seed N] [--against hb|sumie] [--method auto|ot|aat]
//! [--jobs N] [--out <file>] [--text <文>] [--texts <file>] [--size <px>] [--base harfrust|hb] [--all-faces]
//! [--direction auto|ltr|rtl|ttb] [--against-direction <向き>]`（`--text` は、その文だけを組んで両方の並びを出す。`--texts` は、入力を作らずに、
//! ファイルの 1 行を 1 つの文として組む。`--size` は `trak` に渡す大きさ。`--all-faces` は、相手が扱わない書体も誤りにする）
//!
//! - 正は harfrust（resvg の下の依存と同じ版。出力だけを使い、コードは読まない）。`--base hb` なら手元の `hb-shape`：harfrust は本家の
//!   HarfBuzz より古い動きを残している所がある（ハングルの `calt` を切るなど）ので、違いが出たら両方と Chrome を見る。
//! - 向き：`--direction` で、どの入力も右から左（`rtl`）・縦（`ttb`）で組む（なければ、文字の種類から決まる向き）。字形は、どの
//!   相手も目に見える順（右から左なら、文の終わりの字が先）で返す。`--against sumie` で右から左に組めるのは `--method aat` だけで、ほかの
//!   方式と縦は誤りになる（黙って左から右に組まない）。左から右に書く文字に右から左を頼むと、本家も harfrust も字の並びを
//!   裏返して左から右に組むだけなので、`rtl` には右から左に書く字の並びも足す（[`extra_ranges`]）。`--against-direction` は相手だけの
//!   向き：わざと違えて、この照らしが向きの違いを見つけることを確かめるのに使う。正と相手が同じ組版で向きも同じなら、誤りにする（何も
//!   確かめていないのに「違い 0」になる）。
//! - `rtl` で見える所（どの道も `--base hb`）
//!   - シリア文字だけのつなぎの形（`fin2`・`fin3`・`med2`）と `rtla`（ティフナグ）は、`--method auto --direction rtl` だけ。アラビア文字のつなぎの形と、
//!     右から左の `kerx`（ヘブライの記号）は、`--method auto` なら向きを渡さなくても見える。
//!   - `--method ot` で見えるのは鏡の字まで（`rtlm` を持つシステムの書体は `.SFNS-Regular` と NotoSansOldItalic だけ）：足した字の並びは裏返しても
//!     変わらない書体がほとんどなので、GSUB・GPOS を読む順の誤りは `ot-diff` で見る。
//!   - `--method aat` で見えるのは `morx` まで（右から左の字と `kerx` の両方を持つシステムの書体は Arial Hebrew だけで、方式を決めた入力には
//!     記号がない）。
//! - 右から左と縦は `--base hb` を正にする（harfrust だけ違うもの。どちらが Chrome と同じかは見ていない）
//!   - 右から左：インドの文字の記号の並ぶ順（NotoSans の Kannada・Tirhuta・Malayalam、Tamil・Grantha Sangam MN。もともと左から右に書く文字）と、
//!     SF・New York の一部（数字用など）の送り。ヘブライの記号の横のずれ（Arial Hebrew・Raanana・New Peninim MT など）は、向きを渡さなくても違う。
//!   - 縦：縦の送りの表（`vmtx`）のない書体の送りを、harfrust は 1 em、`hb-shape` は「上 ＋ 下」にする（`tests/fonts/resvg/` では Yellowtail と
//!     CFF-and-SBIX）。縦に置く結合の記号の横のずれも違う（ヘブライ・キリルの文字。M PLUS 1p・NotoMono）。
//! - 相手は 3 つ。`--against harfrust`：正と同じもの（上の確かめ用）。`--against hb`：手元の `hb-shape`（この道具の組み立て方＝書体の番号・文字の種類・言語・feature・まとまりの数え方が
//!   合っているかの確かめ）。`--against sumie`：sumie の `fuzzing::shape_run`。
//! - `--method ot`・`aat`（`--against sumie` だけ）：組版の方式を決めて照らす。使わない方の表を隠した書体（[`hide_tables`]）を両方に
//!   渡し、入力は正規化も並べ替えもかからない字（[`PLAIN`]。結合の記号・見えない字・右から左の字を除く）だけにする。`ot` と
//!   `auto` には、正規化で形の変わらない「字＋結合の記号」の並び（[`marked_texts`]）も足す。GPOS のない書体では、記号（送りが 0 の字形）のずれだけは比べず、`aat` で
//!   `kerx` のない書体では、GDEF の記号の字形の送りとずれを比べない（どちらも、記号を形の大きさから置くのは組む本体。`auto` が比べる）。
//! - 入力：書体の cmap にある字の乱数の並び（種つき。文字の種類ごと）と、言語ごとの短い文（書体が全部の字を持つものだけ）。
//!   それぞれ、既定の feature と、カーニングなし・合字なしで組む。
//! - 書体の写しを一時フォルダに作る（終われば消す）。途中で落とすと残るので、手で消す。
//! - 出力：入力ごとの違いを JSON の行で `--out` に書き、書体と種類ごとの数を出す。違いがあれば終わりの状態は 1。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use harfrust::{Feature, FontRef, Language, ShapeOptions, ShaperData, ShaperInstance, Tag, UnicodeBuffer, Variation};
use skrifa::MetadataProvider as _;
use skrifa::string::StringId;
use sumie::fuzzing::{
    AatInput, Check, ShapeInput, ShapeMethod, ShapedGlyph, aat_shape, font_face_info, shape_run, unicode_normalize,
};
use sumie::{FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::jsonl::Line;

use crate::check_aat::glyph_classes;
use crate::inject::face_count;
use crate::json::Json;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};

/// 組んだ字形 1 つ（書体の単位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shaped {
    pub glyph: u32,
    /// まとまりの始めの字（符号位置の番号）
    pub cluster: u32,
    pub advance: [i32; 2],
    pub offset: [i32; 2],
}

/// 組む向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    /// 文字の種類から決める（HarfBuzz の推し量り）
    #[default]
    Auto,
    Ltr,
    Rtl,
    /// 上から下（縦書き）
    Ttb,
}

impl Direction {
    /// `--<name>` の値。
    pub fn parse(name: &str, value: &str) -> Result<Self, String> {
        Ok(match value {
            "auto" => Self::Auto,
            "ltr" => Self::Ltr,
            "rtl" => Self::Rtl,
            "ttb" => Self::Ttb,
            o => return Err(format!("{name} は auto・ltr・rtl・ttb（{o} は知らない）")),
        })
    }

    pub fn harfrust(self) -> Option<harfrust::Direction> {
        match self {
            Self::Auto => None,
            Self::Ltr => Some(harfrust::Direction::LeftToRight),
            Self::Rtl => Some(harfrust::Direction::RightToLeft),
            Self::Ttb => Some(harfrust::Direction::TopToBottom),
        }
    }

    /// `hb-shape` の引数。
    pub fn hb(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Ltr => Some("--direction=ltr"),
            Self::Rtl => Some("--direction=rtl"),
            Self::Ttb => Some("--direction=ttb"),
        }
    }
}

/// 組む入力。
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub text: String,
    /// BCP 47（空なら渡さない）
    pub lang: String,
    pub features: Vec<(String, u32)>,
    pub variations: Vec<(String, f32)>,
    /// `trak` に渡す大きさ
    pub point_size: Option<f32>,
    pub direction: Direction,
}

/// 書体 1 つ。
pub struct Face<'a> {
    pub file: &'a Path,
    pub index: u32,
    pub bytes: &'a Arc<Vec<u8>>,
}

/// 組版の相手。
pub trait Engine: Sync {
    /// 入力ごとの字形の並び。この相手が扱わない書体なら `None`（理由は相手ごと）。
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Option<Vec<Vec<Shaped>>>, String>;
}

fn tag_bytes(s: &str) -> [u8; 4] {
    let mut t = [b' '; 4];
    for (d, b) in t.iter_mut().zip(s.bytes()) {
        *d = b;
    }
    t
}

fn tag(s: &str) -> Tag {
    Tag::new(&tag_bytes(s))
}

/// harfrust（正）。
pub struct Harfrust;

impl Engine for Harfrust {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Option<Vec<Vec<Shaped>>>, String> {
        let font = FontRef::from_index(face.bytes, face.index).map_err(|e| format!("書体を読めない：{e}"))?;
        let data = ShaperData::new(&font);
        let one = |input: &Input| {
            let vars = input.variations.iter().map(|(t, v)| Variation { tag: tag(t), value: *v });
            let instance = ShaperInstance::from_variations(&font, vars);
            let shaper = data.shaper(&font).instance(Some(&instance)).build();
            let mut buffer = UnicodeBuffer::new();
            for (i, c) in input.text.chars().enumerate() {
                buffer.add(c, i as u32);
            }
            if let Ok(l) = input.lang.parse::<Language>() {
                buffer.set_language(l);
            }
            buffer.guess_segment_properties();
            if let Some(d) = input.direction.harfrust() {
                buffer.set_direction(d);
            }
            let features: Vec<Feature> = input.features.iter().map(|(t, v)| Feature::new(tag(t), *v, ..)).collect();
            let out = shaper.shape(buffer, ShapeOptions::new().features(&features).point_size(input.point_size));
            out.glyph_infos()
                .iter()
                .zip(out.glyph_positions())
                .map(|(g, p)| Shaped {
                    glyph: g.glyph_id,
                    cluster: g.cluster,
                    advance: [p.x_advance, p.y_advance],
                    offset: [p.x_offset, p.y_offset],
                })
                .collect()
        };
        Ok(Some(inputs.iter().map(one).collect()))
    }
}

/// 手元の `hb-shape`（道具の確かめ）。同じ feature・軸の入力をまとめて、1 度の起動で組む。
pub struct HbShape;

impl Engine for HbShape {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Option<Vec<Vec<Shaped>>>, String> {
        hb_shape(face, inputs, &[]).map(Some)
    }
}

/// `hb-shape` で組む。`extra` は足す引数。
pub fn hb_shape(face: &Face<'_>, inputs: &[Input], extra: &[&str]) -> Result<Vec<Vec<Shaped>>, String> {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, p) in inputs.iter().enumerate() {
        let key = format!("{}{:?}{:?}{:?}{:?}", p.lang, p.features, p.variations, p.point_size, p.direction);
        groups.entry(key).or_default().push(i);
    }
    let mut out = vec![Vec::new(); inputs.len()];
    for ids in groups.into_values() {
        let p = &inputs[ids[0]];
        let mut c = Command::new("hb-shape");
        c.args(["--output-format=json", "--no-glyph-names", "--text-file=-"]).args(extra);
        c.arg(format!("--face-index={}", face.index)).args(p.direction.hb());
        if !p.lang.is_empty() {
            c.arg(format!("--language={}", p.lang));
        }
        if !p.features.is_empty() {
            let f: Vec<String> = p.features.iter().map(|(t, v)| format!("{t}={v}")).collect();
            c.arg(format!("--features={}", f.join(",")));
        }
        if !p.variations.is_empty() {
            let v: Vec<String> = p.variations.iter().map(|(t, v)| format!("{t}={v}")).collect();
            c.arg(format!("--variations={}", v.join(",")));
        }
        if let Some(s) = p.point_size {
            c.arg(format!("--font-ptem={s}"));
        }
        let mut child = c
            .arg(face.file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("hb-shape：{e}"))?;
        // 1 行が 1 つの入力（入力に改行はない）
        let text: String = ids.iter().map(|i| format!("{}\n", inputs[*i].text)).collect();
        let mut stdin = child.stdin.take().ok_or("hb-shape の入力がない")?;
        let writer = std::thread::spawn(move || std::io::Write::write_all(&mut stdin, text.as_bytes()));
        let got = child.wait_with_output().map_err(|e| format!("hb-shape：{e}"))?;
        writer.join().map_err(|_| "hb-shape に書けない")?.map_err(|e| format!("hb-shape：{e}"))?;
        if !got.status.success() {
            return Err(format!("hb-shape が失敗した：{}（{}）", face.file.display(), got.status));
        }
        let got = String::from_utf8_lossy(&got.stdout).into_owned();
        let lines: Vec<&str> = got.lines().collect();
        if lines.len() != ids.len() {
            return Err(format!("hb-shape の行の数が違う（{} と {}）", lines.len(), ids.len()));
        }
        for (i, l) in ids.iter().zip(lines) {
            let n = |g: &Json, k: &str| g.get(k).and_then(Json::num).unwrap_or(0.0);
            // 字形が 1 つも残らないと、空の行になる
            if l.is_empty() {
                continue;
            }
            out[*i] = Json::parse(l)?
                .arr()
                .iter()
                .map(|g| Shaped {
                    glyph: n(g, "g") as u32,
                    cluster: n(g, "cl") as u32,
                    advance: [n(g, "ax") as i32, n(g, "ay") as i32],
                    offset: [n(g, "dx") as i32, n(g, "dy") as i32],
                })
                .collect();
        }
    }
    Ok(out)
}

/// sumie がまだ組まない文（M6）の印。比べずに数える。
const LATER: Shaped = Shaped { glyph: u32::MAX, cluster: 0, advance: [0; 2], offset: [0; 2] };

/// sumie の組版（`fuzzing::shape_run`）。方式を選べる。登録で飛ばす書体は扱わない。
pub struct Sumie {
    pub method: ShapeMethod,
}

impl Sumie {
    /// 組める向きか（組めない向きは、黙って左から右に組まずに誤りにする）。右から左は、AAT の口（`aat_shape`）だけが受け取る。
    fn takes(&self, direction: Direction) -> Result<(), String> {
        match direction {
            Direction::Auto | Direction::Ltr => Ok(()),
            Direction::Rtl if self.method == ShapeMethod::Aat => Ok(()),
            _ => Err(format!("sumie は、方式 {:?} で向き {direction:?} をまだ受け取らない", self.method)),
        }
    }
}

impl Engine for Sumie {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Option<Vec<Vec<Shaped>>>, String> {
        let source = FontSource { key: FontKey([0; 32]), data: Arc::clone(face.bytes) as _ };
        let set = FontSet::new(&[source], &FontLimits::DEFAULT, &sumie::Never).map_err(|e| format!("集まり：{e:?}"))?;
        let Some(no) = (0..set.faces().len()).find(|&k| font_face_info(&set, k).is_some_and(|i| i.index == face.index))
        else {
            return Ok(None);
        };
        let font = FontRef::from_index(face.bytes, face.index).map_err(|e| format!("書体：{e}"))?;
        let map = font.charmap();
        let has = |c: char| map.map(c).is_some();
        let one = |input: &Input| {
            self.takes(input.direction)?;
            let rtl = input.direction == Direction::Rtl;
            let features: Vec<([u8; 4], u32)> = input.features.iter().map(|(t, v)| (tag_bytes(t), *v)).collect();
            let variations: Vec<([u8; 4], f32)> = input.variations.iter().map(|(t, v)| (tag_bytes(t), *v)).collect();
            let (text, lang) = (input.text.as_str(), input.lang.as_str());
            let mut out = Vec::new();
            let mut push = |g: ShapedGlyph| {
                out.push(Shaped { glyph: g.glyph, cluster: g.cluster, advance: g.advance, offset: g.offset });
            };
            let shaped = if rtl {
                // 左から右に書く文字は、字の並びを裏返して、本来の向きで組む
                let native = text.chars().any(|c| {
                    [RTL_PLAIN, RTL_JOINED, RTL_MORE].concat().iter().any(|r| (r.0..=r.1).contains(&(c as u32)))
                });
                let point_size = input.point_size.map(f64::from);
                let (features, classes) = (&features[..], &[][..]);
                let text = &text.chars().map(|c| mirrored(c, has)).collect::<String>();
                let input = AatInput { text, features, lang, classes, point_size, rtl: native, turned: !native };
                Ok(aat_shape(&set, no, &input, &sumie::Never, &mut push).check == Check::Ok)
            } else {
                let (features, variations, point_size) = (&features[..], &variations[..], input.point_size);
                let input = ShapeInput { text, lang, features, variations, point_size, method: self.method };
                shape_run(&set, no, &input, &mut push)
            };
            match shaped {
                Ok(true) => Ok(out),
                // 右から左の字は M6
                Err(sumie::Error::Unsupported(sumie::Unsupported {
                    feature: sumie::Feature::NotYet(sumie::Later::Direction),
                    ..
                })) if self.method == ShapeMethod::Auto => Ok(vec![LATER]),
                Ok(false) => Err(format!("sumie は、方式 {:?} をまだ組めないか、組版の頭打ちに当たった", self.method)),
                Err(e) => Err(format!("sumie の組版：{e:?}")),
            }
        };
        inputs.iter().map(one).collect::<Result<_, _>>().map(Some)
    }
}

/// 鏡の字の多い範囲（矢印・数学・囲みの字）。AAT の右から左の入力から外す：[`mirrored`] が替えるのは括弧だけなので。
const MIRRORS: &[(u32, u32)] = &[(0x2190, 0x23ff), (0x2460, 0x27bf)];

/// 右から左に組むときの鏡の字（書体にあれば）。AAT の口は替えないので、渡す前に替える（替えるのは単位 H）。[`PLAIN`] の、[`MIRRORS`] のほかの字の分だけ。
fn mirrored(c: char, has: impl Fn(char) -> bool) -> char {
    let pairs = [
        "()", "<>", "[]", "{}", "«»", "‹›", "⁅⁆", "⁽⁾", "₍₎", "〈〉", "《》", "「」", "『』", "【】", "〔〕", "〖〗",
        "〘〙", "〚〛",
    ];
    let other = pairs.iter().find_map(|p| {
        let mut p = p.chars();
        let (a, b) = (p.next()?, p.next()?);
        if c == a { Some(b) } else { (c == b).then_some(a) }
    });
    other.filter(|&o| has(o)).unwrap_or(c)
}

/// `method` で使わない組版の表を隠した書体（隠す表がなければそのまま）。表の一覧の名前の終わりの 1 文字を次の文字に変えるだけ：一覧の
/// 名前の順が崩れない（隣の名前が、ちょうど次の名前のときだけ同じ名前が並ぶが、そんな表はない）。`kern` は形で見分ける。
fn hide_tables(file: &Arc<Vec<u8>>, index: u32, method: ShapeMethod) -> Arc<Vec<u8>> {
    let number = |at: usize, n: usize| {
        file.get(at..at + n).map_or(0, |b| b.iter().fold(0usize, |v, &b| v << 8 | usize::from(b)))
    };
    let head = if file.starts_with(b"ttcf") { number(12 + 4 * index as usize, 4) } else { 0 };
    let mut rows = Vec::new();
    for row in (0..number(head + 4, 2)).map(|k| head + 12 + 16 * k) {
        // Apple の `kern` の版は 32 ビットの 1.0、OpenType の `kern` は 16 ビットの 0
        let apple = number(number(row + 8, 4), 2) != 0;
        let hide = match (method, file.get(row..row + 4).unwrap_or(&[])) {
            (ShapeMethod::OpenType, b"morx" | b"mort" | b"kerx" | b"trak") => true,
            (ShapeMethod::OpenType, b"kern") => apple,
            (ShapeMethod::Aat, b"GSUB" | b"GPOS") => true,
            (ShapeMethod::Aat, b"kern") => !apple,
            _ => false,
        };
        if hide {
            rows.push(row);
        }
    }
    if rows.is_empty() {
        return Arc::clone(file);
    }
    let mut copy = Vec::clone(file);
    for row in rows {
        copy[row + 3] += 1;
    }
    Arc::new(copy)
}

/// 違いの種類（初めに違ったものだけ。字形が違えば、あとは比べても意味がない）。
pub fn difference(a: &[Shaped], b: &[Shaped]) -> Option<&'static str> {
    let ne = |f: fn(&Shaped) -> [i64; 2]| a.iter().map(f).ne(b.iter().map(f));
    if ne(|g| [i64::from(g.glyph), 0]) {
        Some("字形")
    } else if ne(|g| [i64::from(g.cluster), 0]) {
        Some("まとまり")
    } else if ne(|g| g.advance.map(i64::from)) {
        Some("送り")
    } else if ne(|g| g.offset.map(i64::from)) {
        Some("ずれ")
    } else {
        None
    }
}

/// 言語ごとの短い文（書体が全部の字を持つときだけ使う）。
const SAMPLES: &[(&str, &str)] = &[
    ("en", "AVATAR Tofu office fi ffl We To. 1/2 0123"),
    ("de", "Größe Übermaß „Zitat“"),
    ("tr", "fi Iğdır ışık İstanbul"),
    ("ro", "ştiinţă știință"),
    ("vi", "Tiếng Việt Nguyễn"),
    ("el", "Ελληνικά Ὅμηρος ΑΥΤΟ"),
    ("ru", "Съешь ещё этих булок"),
    ("sr", "Србија бгдпт"),
    ("ja", "漢字かなカナ「直骨」、。辻葛"),
    ("zh-Hans", "汉字直骨「角」，。"),
    ("ko", "한글 직골 漢字"),
    ("ar", "السلام عليكم ١٢٣"),
    ("he", "שָׁלוֹם עולם"),
    ("hi", "हिन्दी क्षत्रिय"),
    ("th", "ภาษาไทย ที่นี่"),
    ("", "e\u{301}\u{323} a\u{30a} x\u{332}y q\u{308}"),
];

/// 乱数の並びを作る字の範囲（1 つの並びの中で文字の種類を混ぜない。混ぜると、区切り方の違いを組版の違いと取り違える）。
const RANGES: &[(u32, u32)] = &[
    (0x21, 0x7e),
    (0xa1, 0x24f),
    (0x370, 0x3ff),
    (0x400, 0x52f),
    (0x590, 0x5ff),
    (0x600, 0x6ff),
    (0x900, 0x97f),
    (0xe00, 0xe7f),
    (0x1e00, 0x1eff),
    (0x3041, 0x30ff),
    (0x4e00, 0x9fff),
    (0xac00, 0xd7a3),
];

/// 正規化も並べ替えもかからない字の範囲（方式を決めて照らすとき。合成済みの字は入れ、結合の記号・見えない字・右から左の字・組み方の
/// 特別な文字の種類は入れない）。文字の種類ごとに分ける。
const PLAIN: &[(u32, u32)] = &[
    (0x21, 0x7e),
    (0xae, 0x24f),
    (0x250, 0x2ff),
    (0x388, 0x3ff),
    (0x400, 0x482),
    (0x48a, 0x52f),
    (0x531, 0x556),
    (0x561, 0x587),
    (0x10d0, 0x10fa),
    (0x13a0, 0x13f5),
    (0x1e00, 0x1eff),
    (0x1f00, 0x1ffe),
    (0x2010, 0x2027),
    (0x2030, 0x205e),
    (0x2070, 0x209c),
    (0x20a0, 0x20c0),
    (0x2100, 0x218b),
    (0x2190, 0x23ff),
    (0x2460, 0x27bf),
    (0x3041, 0x3096),
    (0x309b, 0x30ff),
    (0x4e00, 0x9fff),
    (0xac00, 0xd7a3),
];

/// 右から左に書く字の範囲（方式を決めて `rtl` で照らすとき、[`PLAIN`] に足す。結合の記号のない所だけ）：ヘブライ・ターナ。
const RTL_PLAIN: &[(u32, u32)] = &[(0x5d0, 0x5ea), (0x780, 0x7a5)];

/// つながる字（アラビア文字）の範囲。`morx` のある書体にだけ足す：つなぎの形は書体の表が決めるので、方式の照らしだけで比べられる。macOS の
/// 書体のヘブライ・ターナの `morx`・`kerx` には向きで結果の変わるものがなく、この字がないと、表を逆に読む組版でも違いが出ない。
/// `morx` のない書体では、組む側がつなぎの形を決めるので、方式の照らしには入れない。
const RTL_JOINED: &[(u32, u32)] = &[(0x621, 0x63a), (0x641, 0x64a), (0x671, 0x6d3)];

/// 方式を決めない `rtl` で [`RANGES`] に足す範囲：シリア文字（つなぎの形が 3 つ多い）・ンコ・ティフナグ（`rtla` を持つただ 1 つのシステムの
/// 書体が NotoSansTifinagh）。ふつうの向きの入力には足さない（乱数の並びが変わらないように）。
const RTL_MORE: &[(u32, u32)] = &[(0x710, 0x72f), (0x7ca, 0x7ea), (0x2d30, 0x2d67)];

/// `rtl` で [`SAMPLES`] に足す文：シリア文字の `init`・`medi`・`fina`・`med2`・`fin2`・`fin3` と、ティフナグの `rtla` が、どれも 1 度は当たる
/// （乱数の並びだけでは、当たる並びが出ないことがある。本家で 1 つずつ切って、形が変わることを確かめた）。終わりの 1 つは、右から左の字と
/// 並ぶ括弧（範囲ごとの並びでは、括弧が右から左の字と混ざらない）で、方式を決めた照らしにも入る。
const RTL_SAMPLES: &[(&str, &str)] = &[
    ("syr", "\u{717}\u{710} \u{715}\u{710} \u{712}\u{717}\u{710} \u{717}\u{710}\u{712} \u{715}\u{710}\u{712}"),
    ("syr", "\u{721}\u{720}\u{71f}\u{710} \u{715}\u{72a}\u{710} \u{712}\u{710}\u{72a}\u{710}\u{712}"),
    ("", "\u{2d5c}\u{2d49}\u{2d3c}\u{2d49}\u{2d4f}\u{2d30}\u{2d56}"),
    ("he", "(\u{5d0}\u{5d1}\u{5d2}) [\u{5d3}] <\u{5d4}>"),
];

/// 向きが `rtl` のときに、[`RANGES`]・[`PLAIN`] に足す範囲。
fn extra_ranges(method: ShapeMethod, direction: Direction, morx: bool) -> Vec<(u32, u32)> {
    match (direction, method) {
        (Direction::Rtl, ShapeMethod::Auto) => RTL_MORE.to_vec(),
        (Direction::Rtl, _) => [RTL_PLAIN, if morx { RTL_JOINED } else { &[] }].concat(),
        _ => Vec::new(),
    }
}

fn is_plain(c: char) -> bool {
    c == ' ' || (0x3001..=0x3029).contains(&(c as u32)) || PLAIN.iter().any(|r| (r.0..=r.1).contains(&(c as u32)))
}

/// 字に結合の記号（U+0300〜036F）が 1〜3 個ずつ付く並び。正規化で形が変わらないもの（分解しても合成しても同じ）だけを選ぶ。
fn marked_texts(map: &skrifa::charmap::Charmap<'_>, count: usize, rng: &mut ChaCha) -> Vec<String> {
    let has = |list: &[(u32, u32)]| -> Vec<char> {
        let all = list.iter().flat_map(|r| r.0..=r.1).filter_map(char::from_u32);
        all.filter(|&c| c != '\u{34f}' && map.map(c).is_some()).collect()
    };
    let bases = has(&[(0x41, 0x5a), (0x61, 0x7a), (0x250, 0x2a8), (0x3b1, 0x3c9), (0x430, 0x44f)]);
    let marks = has(&[(0x300, 0x36f)]);
    if bases.is_empty() || marks.is_empty() {
        return Vec::new();
    }
    let same = |c: &[char]| {
        [false, true].iter().all(|&compose| {
            let mut out = Vec::new();
            unicode_normalize(c, compose, &mut |c| out.push(c)).is_ok() && out == c
        })
    };
    let mut out = Vec::new();
    for _ in 0..count {
        let mut text = Vec::new();
        for _ in 0..200 {
            let mut one = vec![*rng.pick(&bases).expect("空でない")];
            for _ in 0..rng.range(1, 3) {
                one.push(*rng.pick(&marks).expect("空でない"));
            }
            if same(&one) {
                text.extend(one);
                if text.len() > 6 {
                    break;
                }
            }
        }
        if !text.is_empty() {
            out.push(text.into_iter().collect());
        }
    }
    out
}

/// 書体 1 つの入力：文と乱数の並び（`ot` と `auto` なら記号の付く並びも）のそれぞれに、既定・カーニングなし・合字なしを当てる。
fn inputs_for(font: &FontRef<'_>, random: usize, seed: u64, method: ShapeMethod, direction: Direction) -> Vec<Input> {
    let map = font.charmap();
    let (plain, marked) = (method != ShapeMethod::Auto, method != ShapeMethod::Aat);
    let extra = extra_ranges(method, direction, font.table_data(Tag::new(b"morx")).is_some());
    let fits = |c: char| !plain || is_plain(c) || extra.iter().any(|r| (r.0..=r.1).contains(&(c as u32)));
    let more = if direction == Direction::Rtl { RTL_SAMPLES } else { &[] };
    let mut texts: Vec<(String, String)> = SAMPLES
        .iter()
        .chain(more)
        .filter(|(_, t)| t.chars().all(|c| map.map(c).is_some() && fits(c)))
        .map(|(l, t)| (l.to_string(), t.to_string()))
        .collect();
    let mut rng = ChaCha::from_u64(seed);
    let mirrors: &[_] = if (method, direction) == (ShapeMethod::Aat, Direction::Rtl) { MIRRORS } else { &[] };
    let ranges = if plain { PLAIN } else { RANGES }.iter().filter(|r| !mirrors.contains(r));
    for (lo, hi) in ranges.chain(&extra) {
        let has: Vec<char> = (*lo..=*hi).filter_map(char::from_u32).filter(|c| map.map(*c).is_some()).collect();
        if has.len() < 2 {
            continue;
        }
        // 範囲の字を順に全部（1 字だけの分類の誤りは、乱数の並びでは当たりにくい。漢字とハングルは除く）
        if plain && *hi < 0x3000 {
            texts.extend(has.chunks(40).map(|c| (String::new(), c.iter().collect())));
        }
        for _ in 0..random {
            let n = rng.range(2, 12);
            texts.push((String::new(), (0..n).filter_map(|_| rng.pick(&has)).collect()));
        }
        // 方式を決めて照らすときは、長い並びも 1 つ（歩数の持ち分は、長いほど決まった分の余裕がなくなる）。同じ字の続きに当たる
        // 規則があるので、ときどき 2 つ続ける
        if plain {
            let one = |rng: &mut ChaCha| rng.pick(&has).map(|&c| [c].repeat(if rng.chance(1, 4) { 2 } else { 1 }));
            texts.push((String::new(), (0..160).filter_map(|_| one(&mut rng)).flatten().collect()));
        }
    }
    if marked {
        texts.extend(marked_texts(&map, 4 * random, &mut rng).into_iter().map(|t| (String::new(), t)));
    }
    let off = |t: &[&str]| t.iter().map(|t| (t.to_string(), 0)).collect::<Vec<_>>();
    let sets = [Vec::new(), off(&["kern"]), off(&["liga", "clig"])];
    texts
        .iter()
        .flat_map(|(lang, text)| {
            sets.iter().map(|f| Input {
                text: text.clone(),
                lang: lang.clone(),
                features: f.clone(),
                ..Input::default()
            })
        })
        .collect()
}

pub fn describe(s: &[Shaped]) -> String {
    let mut o = String::new();
    for g in s {
        let _ = write!(o, "{}={}+{}", g.glyph, g.cluster, g.advance[0]);
        if g.advance[1] != 0 {
            let _ = write!(o, ",{}", g.advance[1]);
        }
        if g.offset != [0, 0] {
            let _ = write!(o, "@{},{}", g.offset[0], g.offset[1]);
        }
        o.push('|');
    }
    o
}

struct Job {
    file: PathBuf,
    index: u32,
    /// 通しの番号（写しのファイルの名前）
    no: usize,
}

/// 1 書体の結果：名前・組んだ入力の数と断った数（`--filter` で外した書体と相手が扱わない書体は None）・違い（種類と行）。
type Done = Result<(String, Option<[usize; 2]>, Vec<(&'static str, String)>), String>;

/// 照らしの組み立て。
struct Plan<'a> {
    filter: Option<&'a str>,
    random: usize,
    seed: u64,
    method: ShapeMethod,
    /// 正（harfrust か、手元の `hb-shape`）と相手
    base: Box<dyn Engine>,
    other: Box<dyn Engine>,
    /// 正の `hb-shape` に、表を隠した写しのファイルを渡すか
    hb_reads_copy: bool,
    /// 入力を作らずに、この文だけを組んで両方を出す
    text: Option<&'a str>,
    /// 正と相手の向き（ふだんは同じ）
    directions: [Direction; 2],
    /// 入力を作らずに、このファイルの行ごとの文を組む
    lines: Option<&'a [String]>,
    /// `trak` に渡す大きさ
    size: Option<f32>,
}

fn one(job: &Job, plan: &Plan<'_>) -> Done {
    let at = format!("{}#{}", job.file.display(), job.index);
    let bytes = Arc::new(std::fs::read(&job.file).map_err(|e| format!("{at}：{e}"))?);
    let bytes = hide_tables(&bytes, job.index, plan.method);
    let font = FontRef::from_index(&bytes, job.index).map_err(|e| format!("{at}：{e}"))?;
    let name = font
        .localized_strings(StringId::POSTSCRIPT_NAME)
        .english_or_first()
        .map_or_else(|| at.clone(), |s| s.chars().collect::<String>());
    if plan.filter.is_some_and(|f| !name.contains(f)) {
        return Ok((name, None, Vec::new()));
    }
    // `hb-shape` にはファイルで渡すので、使わない方の表を隠したときは、その写しを書く
    let hidden = std::env::temp_dir().join(format!("sumie-shape-diff-{}-{}.font", std::process::id(), job.no));
    let copied = plan.hb_reads_copy;
    if copied {
        std::fs::write(&hidden, bytes.as_slice()).map_err(|e| format!("{at}：{e}"))?;
    }
    let done = compare(
        name,
        &at,
        &font,
        &Face { file: if copied { &hidden } else { &job.file }, index: job.index, bytes: &bytes },
        plan,
    );
    if copied {
        std::fs::remove_file(&hidden).map_err(|e| format!("{at}：{e}"))?;
    }
    done
}

fn compare(name: String, at: &str, font: &FontRef<'_>, face: &Face<'_>, plan: &Plan<'_>) -> Done {
    // 記号の位置は GPOS が決める。なければ、本家は形の大きさから置く（組む本体の仕事なので、`ot` では送りまでを比べる）
    let unplaced = plan.method == ShapeMethod::OpenType && font.table_data(Tag::new(b"GPOS")).is_none();
    // AAT の方式で `kerx` がなければ、本家は GDEF の記号の字形（ArialMT の U+02DE など）の送りを 0 にして、形の大きさから置く（H が作る）
    let aat = plan.method == ShapeMethod::Aat && font.table_data(Tag::new(b"kerx")).is_none();
    let classes = if aat { glyph_classes(font) } else { Vec::new() };
    let seen = |all: &[Shaped]| -> Vec<Shaped> {
        let one = |g: &Shaped| match classes.get(g.glyph as usize) {
            Some(3) => Shaped { advance: [0, 0], offset: [0, 0], ..*g },
            _ if unplaced && g.advance == [0, 0] => Shaped { offset: [0, 0], ..*g },
            _ => *g,
        };
        all.iter().map(one).collect()
    };
    let line = |t: &str| Input { text: t.into(), ..Input::default() };
    let mut inputs = match (plan.text, plan.lines) {
        (Some(t), _) => vec![line(t)],
        (None, Some(all)) => all.iter().map(|t| line(t)).collect(),
        (None, None) => inputs_for(font, plan.random, plan.seed, plan.method, plan.directions[0]),
    };
    inputs.iter_mut().for_each(|i| i.point_size = plan.size);
    let shaped = |e: &dyn Engine, direction: Direction| {
        let inputs: Vec<Input> = inputs.iter().map(|i| Input { direction, ..i.clone() }).collect();
        e.shape(face, &inputs).map_err(|e| format!("{at}：{e}"))
    };
    let [own, against] = plan.directions;
    let (Some(a), Some(b)) = (shaped(plan.base.as_ref(), own)?, shaped(plan.other.as_ref(), against)?) else {
        println!("{name}（{at}）：相手が扱わない書体");
        return Ok((name, None, Vec::new()));
    };
    if plan.text.is_some() {
        for (a, b) in a.iter().zip(&b) {
            println!("{name}\n  正   {}\n  相手 {}", describe(a), describe(b));
        }
    }
    let mut bad = Vec::new();
    let later = b.iter().filter(|b| b.as_slice() == [LATER]).count();
    for ((input, a), b) in inputs.iter().zip(&a).zip(&b).filter(|(_, b)| b.as_slice() != [LATER]) {
        if let Some(kind) = difference(&seen(a), &seen(b)) {
            let features: Vec<String> = input.features.iter().map(|(t, v)| format!("{t}={v}")).collect();
            let line = Line::new()
                .str("face", name.as_str())
                .str("directions", format!("{own:?}・{against:?}"))
                .str("kind", kind)
                .str("text", input.text.as_str())
                .str("lang", input.lang.as_str())
                .str("features", features.join(","))
                .str("base", describe(a))
                .str("other", describe(b));
            bad.push((kind, line.to_json()));
        }
    }
    if later > 0 {
        println!("{name}：{later} / {} は M6 の分なので組まない", inputs.len());
    }
    Ok((name, Some([inputs.len() - later, later]), bad))
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, num_arg};
    crate::corpus::check_args(
        args,
        &[
            "--fonts",
            "--filter",
            "--random",
            "--seed",
            "--against",
            "--method",
            "--out",
            "--jobs",
            "--text",
            "--texts",
            "--size",
            "--base",
            "--direction",
            "--against-direction",
        ],
        &["--all-faces"],
        0,
    )?;
    let dirs: Vec<PathBuf> = match arg(args, "--fonts").unwrap_or("system") {
        "system" => SYSTEM_FONT_DIRS.iter().map(PathBuf::from).collect(),
        d if Path::new(d).is_dir() => vec![PathBuf::from(d)],
        d => return Err(format!("--fonts は system かフォルダ（{d} がない）")),
    };
    let method = match arg(args, "--method").unwrap_or("auto") {
        "auto" => ShapeMethod::Auto,
        "ot" => ShapeMethod::OpenType,
        "aat" => ShapeMethod::Aat,
        o => return Err(format!("--method は auto・ot・aat（{o} は知らない）")),
    };
    let names = [arg(args, "--base").unwrap_or("harfrust"), arg(args, "--against").unwrap_or("hb")];
    let other: Box<dyn Engine> = match names[1] {
        "hb" if method == ShapeMethod::Auto => Box::new(HbShape),
        "hb" => return Err("--method は --against sumie と合わせて使う".into()),
        "harfrust" if method == ShapeMethod::Auto => Box::new(Harfrust),
        "harfrust" => return Err("--method は --against sumie と合わせて使う".into()),
        "sumie" => Box::new(Sumie { method }),
        o => return Err(format!("--against は harfrust・hb・sumie（{o} は知らない）")),
    };
    let direction = Direction::parse("--direction", arg(args, "--direction").unwrap_or("auto"))?;
    let directions = match arg(args, "--against-direction") {
        Some(d) => [direction, Direction::parse("--against-direction", d)?],
        None => [direction; 2],
    };
    if arg(args, "--against") == Some("sumie") {
        Sumie { method }.takes(directions[1])?;
    }
    let base: Box<dyn Engine> = match names[0] {
        "harfrust" => Box::new(Harfrust),
        "hb" => Box::new(HbShape),
        o => return Err(format!("--base は harfrust・hb（{o} は知らない）")),
    };
    if names[0] == names[1] && directions[0] == directions[1] && arg(args, "--text").is_none() {
        return Err(format!(
            "正と相手がどちらも {} で、向きも同じ：--against か --against-direction を変える",
            names[0]
        ));
    }
    if arg(args, "--text").is_some() && arg(args, "--texts").is_some() {
        return Err("--text と --texts は、どちらか 1 つ".into());
    }
    let lines = match arg(args, "--texts") {
        Some(p) => {
            let all = std::fs::read_to_string(p).map_err(|e| format!("{p}：{e}"))?;
            Some(all.lines().map(String::from).collect::<Vec<_>>())
        }
        None => None,
    };
    let plan = Plan {
        hb_reads_copy: method != ShapeMethod::Auto && arg(args, "--base") == Some("hb"),
        base,
        filter: arg(args, "--filter"),
        random: num_arg::<usize>(args, "--random", 4)?,
        seed: num_arg::<u64>(args, "--seed", 5)?,
        method,
        other,
        text: arg(args, "--text"),
        directions,
        lines: lines.as_deref(),
        size: arg(args, "--size").map(|s| s.parse().map_err(|_| format!("--size は数（{s}）"))).transpose()?,
    };
    let mut jobs = Vec::new();
    for file in font_files(&dirs) {
        let bytes = std::fs::read(&file).map_err(|e| format!("{}：{e}", file.display()))?;
        let from = jobs.len();
        jobs.extend((0..face_count(&bytes)).map(|index| Job { file: file.clone(), index, no: from + index as usize }));
    }
    let threads = num_arg::<usize>(args, "--jobs", 6)?.max(1);
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some((k, job)) =
                    Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, jobs.get(k)?)))
                {
                    let r = one(job, &plan);
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, r));
                }
            });
        }
    });
    let mut results: Vec<(usize, Done)> = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(k, _)| *k);
    let mut lines = String::new();
    let (mut faces, mut empty, mut inputs, mut failed) = (0usize, 0usize, 0usize, 0usize);
    let (mut left_out, mut refused, mut all_refused) = (0usize, 0usize, 0usize);
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, r) in results {
        match r {
            Err(e) => {
                failed += 1;
                println!("読めない：{e}");
            }
            Ok((name, None, _)) => left_out += usize::from(plan.filter.is_none_or(|f| name.contains(f))),
            Ok((name, Some([n, later]), bad)) => {
                faces += usize::from(n > 0);
                empty += usize::from(n + later == 0);
                all_refused += usize::from(n == 0 && later > 0);
                refused += later;
                inputs += n;
                if !bad.is_empty() {
                    println!("{name}：{} / {n} が違う", bad.len());
                }
                for (kind, line) in bad {
                    *kinds.entry(kind).or_default() += 1;
                    lines.push_str(&line);
                    lines.push('\n');
                }
            }
        }
    }
    let wrong: usize = kinds.values().sum();
    println!(
        "正 {}（{:?}）・相手 {}（{:?}）・書体 {faces}・入力 {inputs}・違い {wrong} {kinds:?}・読めない書体 {failed}・入力を作れない書体（見る範囲の字が 2 つない）{empty}・相手が扱わない書体 {left_out}・M6 の分で断った入力 {refused}（全部を断った書体 {all_refused}）",
        names[0], directions[0], names[1], directions[1]
    );
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, lines).map_err(|e| format!("{out}：{e}"))?;
    }
    if left_out > 0 && args.iter().any(|a| a == "--all-faces") {
        return Err(format!("相手が扱わない書体が {left_out} ある"));
    }
    if inputs == 0 {
        return Err("組んだ入力が 1 つもない（--fonts・--filter を確かめる）".into());
    }
    if wrong + failed > 0 { Err(format!("違い {wrong}・読めない書体 {failed}")) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_are_named_in_order() {
        let g = Shaped { glyph: 1, cluster: 0, advance: [10, 0], offset: [0, 0] };
        assert_eq!(difference(&[g], &[g]), None);
        assert_eq!(difference(&[g], &[g, g]), Some("字形"));
        assert_eq!(difference(&[g], &[Shaped { glyph: 2, cluster: 3, ..g }]), Some("字形"));
        assert_eq!(difference(&[g], &[Shaped { cluster: 3, advance: [0, 0], ..g }]), Some("まとまり"));
        assert_eq!(difference(&[g], &[Shaped { advance: [10, 1], ..g }]), Some("送り"));
        assert_eq!(difference(&[g], &[Shaped { offset: [0, -1], ..g }]), Some("ずれ"));
        assert_eq!(describe(&[g, Shaped { offset: [2, -1], ..g }]), "1=0+10|1=0+10@2,-1|");
        assert_eq!(describe(&[Shaped { advance: [0, -1000], ..g }]), "1=0+0,-1000|");
    }

    /// 使わない方の表だけが見えなくなり、残りの表は harfrust が引ける。
    #[test]
    fn hides_the_tables_of_the_other_method() {
        use harfrust::FontRef;
        use sumie_testkit::font_gen::{FontBuilder, collection};
        let kern = |apple: bool| if apple { vec![0, 1, 0, 0, 0, 0, 0, 0] } else { vec![0, 0, 0, 0] };
        let font = |apple| {
            [b"GDEF", b"GPOS", b"GSUB", b"kerx", b"morx", b"trak"]
                .iter()
                .fold(FontBuilder::new(1000, &[(500, 0)]), |f, t| f.table(t, vec![0; 8]))
                .table(b"kern", kern(apple))
        };
        let file = Arc::new(collection(&[font(false), font(true)]));
        let seen = |f: &[u8], i: u32| {
            let f = FontRef::from_index(f, i).unwrap();
            let has = |t: &&[u8; 4]| f.table_data(Tag::new(t)).is_some();
            [b"GDEF", b"GPOS", b"GSUB", b"kern", b"kerx", b"morx", b"trak", b"hmtx", b"maxp"]
                .iter()
                .filter(|t| has(t))
                .map(|t| String::from_utf8_lossy(*t).into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let all = "GDEF GPOS GSUB kern kerx morx trak hmtx maxp";
        assert_eq!(seen(&hide_tables(&file, 0, ShapeMethod::Auto), 0), all);
        let ot = hide_tables(&file, 0, ShapeMethod::OpenType);
        assert_eq!((seen(&ot, 0).as_str(), seen(&ot, 1).as_str()), ("GDEF GPOS GSUB kern hmtx maxp", all));
        assert_eq!(seen(&hide_tables(&file, 1, ShapeMethod::OpenType), 1), "GDEF GPOS GSUB hmtx maxp");
        assert_eq!(seen(&hide_tables(&file, 0, ShapeMethod::Aat), 0), "GDEF kerx morx trak hmtx maxp");
        assert_eq!(seen(&hide_tables(&file, 1, ShapeMethod::Aat), 1), "GDEF kern kerx morx trak hmtx maxp");
    }

    /// 方式を決めた照らしの入力には、正規化・並べ替えのかかる字がない。
    #[test]
    fn plain_text_has_no_marks() {
        for c in [
            '\u{301}', '\u{ad}', '\u{34f}', '\u{483}', '\u{5d0}', '\u{627}', '\u{915}', '\u{e33}', '\u{200d}',
            '\u{2028}',
        ] {
            assert!(!is_plain(c), "{c:?}");
        }
        assert!("Größe Ὅμηρος Съешь 漢字かなカナ「直」、。한글".chars().all(is_plain));
    }

    /// 記号を足す並びは、分解しても合成しても変わらない。
    #[test]
    fn marked_text_is_already_normal() {
        let file = std::fs::read(TEST_FONTS.to_string() + "/NotoSans-Regular.ttf").unwrap();
        let font = FontRef::from_index(&file, 0).unwrap();
        let texts = marked_texts(&font.charmap(), 50, &mut ChaCha::from_u64(1));
        assert_eq!(texts.len(), 50);
        for t in texts {
            let c: Vec<char> = t.chars().collect();
            for compose in [false, true] {
                let mut out = Vec::new();
                unicode_normalize(&c, compose, &mut |c| out.push(c)).unwrap();
                assert_eq!(out, c);
            }
            assert!(!is_plain(*c.get(1).unwrap()));
        }
    }

    const TEST_FONTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg");

    /// 試験用の書体を OpenType の表だけで組むと、harfrust と全部同じ（システムの書体は手元だけで `shape-diff` を回す）。
    #[test]
    fn open_type_matches_harfrust_on_the_test_fonts() {
        let args = [
            "--fonts",
            TEST_FONTS,
            "--against",
            "sumie",
            "--method",
            "ot",
            "--random",
            "2",
            "--jobs",
            "4",
            "--all-faces",
        ];
        run(&args.map(String::from)).unwrap();
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// AAT の試験の書体を右から左に組んでも、harfrust と全部同じ（左から右に書く文字なので、裏返して組む道）。向きを違えると見つかり、右から左を
    /// まだ組めない方式と縦は断る。
    #[test]
    fn right_to_left_aat_matches_harfrust_on_the_test_fonts() {
        let aat = format!("{TEST_FONTS}/../aat");
        let base = ["--fonts", &aat, "--against", "sumie", "--random", "2", "--jobs", "4", "--method"];
        let with = |more: &[&str]| run(&args(&[&base[..], more].concat()));
        with(&["aat", "--direction", "rtl"]).unwrap();
        assert!(with(&["aat", "--direction", "rtl", "--against-direction", "ltr"]).unwrap_err().contains("違い"));
        for (method, direction) in [("ot", "rtl"), ("auto", "rtl"), ("aat", "ttb")] {
            assert!(with(&[method, "--direction", direction]).unwrap_err().contains("受け取らない"));
        }
    }

    /// 方式を書体から選んでも（`auto`）、AAT の表を持つ自作の書体の全部と、OpenType の書体 1 つで、harfrust と同じ。
    #[test]
    fn chosen_methods_match_harfrust_on_the_test_fonts() {
        const AAT_FONTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/aat");
        for (fonts, filter) in [(AAT_FONTS, "SumieTestAAT"), (TEST_FONTS, "NotoSans-Regular")] {
            let base = ["--fonts", fonts, "--filter", filter, "--base", "harfrust", "--against", "sumie"];
            run(&args(&[&base[..], &["--method", "auto", "--random", "3", "--size", "13", "--jobs", "4"]].concat()))
                .unwrap();
        }
    }

    /// 向きが同じなら違いがなく、相手だけ向きを替えると、どの組でも違いが出る（向きの口が、組む所まで届いている）。同じ組版どうしを
    /// 同じ向きで比べられるのは、文を渡したときだけ。
    #[test]
    fn a_wrong_direction_is_found() {
        let all = ["ltr", "rtl", "ttb"];
        for own in all {
            for against in all {
                let base =
                    ["--fonts", TEST_FONTS, "--filter", "NotoSans-Regular", "--random", "1", "--against", "harfrust"];
                let text: &[&str] = if own == against { &["--text", "Hamlet AVATAR"] } else { &[] };
                let r = run(&args(&[&base[..], &["--direction", own, "--against-direction", against], text].concat()));
                assert_eq!(r.is_ok(), own == against, "{own} {against}：{r:?}");
            }
        }
    }

    /// 右から左は、目に見える順（終わりの字が先）に並び、縦は、横の送りがなく下へ進む。
    #[test]
    fn directions_change_the_order_and_the_advance() {
        let bytes = Arc::new(std::fs::read(TEST_FONTS.to_string() + "/NotoSans-Regular.ttf").unwrap());
        let face = Face { file: Path::new(""), index: 0, bytes: &bytes };
        let shape = |direction| {
            let input = Input { text: "Hamlet".into(), direction, ..Input::default() };
            Harfrust.shape(&face, &[input]).unwrap().unwrap().remove(0)
        };
        let clusters = |s: &[Shaped]| s.iter().map(|g| g.cluster).collect::<Vec<_>>();
        let (ltr, rtl, ttb) = (shape(Direction::Ltr), shape(Direction::Rtl), shape(Direction::Ttb));
        assert_eq!(shape(Direction::Auto), ltr);
        assert_eq!(clusters(&ltr), [0, 1, 2, 3, 4, 5]);
        assert_eq!(clusters(&rtl), [5, 4, 3, 2, 1, 0]);
        assert_eq!(clusters(&ttb), clusters(&ltr));
        assert!(ltr.iter().chain(&rtl).all(|g| g.advance[0] > 0 && g.advance[1] == 0));
        assert!(ttb.iter().all(|g| g.advance[0] == 0 && g.advance[1] < 0), "{ttb:?}");
    }

    /// `hb-shape` に渡す向きの引数（手元に `hb-shape` がなくても確かめられる分）。
    #[test]
    fn directions_have_the_names_of_hb_shape() {
        let names = [Direction::Auto, Direction::Ltr, Direction::Rtl, Direction::Ttb].map(Direction::hb);
        assert_eq!(names, [None, Some("--direction=ltr"), Some("--direction=rtl"), Some("--direction=ttb")]);
    }

    /// `rtl` の入力には、右から左に書く字の並びも入る（左から右の字だけでは、裏返して左から右に組む道しか通らない）。つながる字は、
    /// 方式を決めないときと、`morx` のある書体だけ。
    #[test]
    fn right_to_left_inputs_have_right_to_left_letters() {
        use ShapeMethod::{Aat, Auto, OpenType};
        let read = |file: &str| std::fs::read(format!("{TEST_FONTS}/{file}")).unwrap();
        let count = |bytes: &[u8], letters: core::ops::RangeInclusive<char>, method, direction| {
            let font = FontRef::from_index(bytes, 0).unwrap();
            let all = |i: &Input| i.text.chars().all(|c| letters.contains(&c));
            inputs_for(&font, 2, 1, method, direction).iter().filter(|i| all(i)).count()
        };
        let (mplus, amiri) = (read("MPLUS1p-Regular.ttf"), read("Amiri-Regular.ttf"));
        // `name` を `morx` と呼び替えたもの（表の並びは崩れない。中身は読まない）
        let mut morx = amiri.clone();
        let at = morx.windows(4).position(|w| w == b"name").unwrap();
        morx[at..at + 4].copy_from_slice(b"morx");
        let hebrew = |method, direction| count(&mplus, '\u{5d0}'..='\u{5ea}', method, direction);
        let arabic = |bytes: &[u8], method, direction| count(bytes, '\u{621}'..='\u{6d3}', method, direction);
        for method in [OpenType, Aat] {
            for direction in [Direction::Auto, Direction::Ltr, Direction::Ttb] {
                assert_eq!((hebrew(method, direction), arabic(&morx, method, direction)), (0, 0));
            }
            assert!(hebrew(method, Direction::Rtl) >= 9);
            assert_eq!(arabic(&amiri, method, Direction::Rtl), 0);
            assert!(arabic(&morx, method, Direction::Rtl) >= 27);
        }
        // 右から左の字と並ぶ括弧
        let mixed = |method, direction| {
            let font = FontRef::from_index(&mplus, 0).unwrap();
            let one = |i: &Input| i.text.contains('(') && i.text.contains('\u{5d0}');
            inputs_for(&font, 0, 1, method, direction).iter().filter(|i| one(i)).count()
        };
        for method in [Auto, OpenType, Aat] {
            assert_eq!((mixed(method, Direction::Auto), mixed(method, Direction::Rtl)), (0, 3));
        }
        // 方式を決めないときは、ふつうの向きの入力はそのままで、`rtl` にだけ足す
        assert_eq!(extra_ranges(Auto, Direction::Auto, true), []);
        assert_eq!(extra_ranges(Auto, Direction::Rtl, true), RTL_MORE);
    }

    /// シリア文字だけのつなぎの形が必ず当たる語と、ティフナグの語が、足した文にある（この道具の試験は組まない：字を持つ書体が
    /// `tests/fonts/` にない。形が変わることは、本家で 1 つずつ切って確かめた）。
    #[test]
    fn the_added_texts_reach_every_joining_form() {
        let has = |part: &str| RTL_SAMPLES.iter().flat_map(|s| s.1.split(' ')).any(|w| w == part || w.ends_with(part));
        // `fin2`：つながらない字のあとの、語の終わりのアラフ。`fin3`：ダラト・リシュのあと
        assert!(has("\u{717}\u{710}") && has("\u{715}\u{710}") && has("\u{72a}\u{710}"));
        // `init`・`medi`・`fina`：つながる字が 3 つ以上。`med2`：リシュのあとの、語の中のアラフ
        assert!(has("\u{721}\u{720}\u{71f}\u{710}") && has("\u{72a}\u{710}\u{712}"));
        assert!(RTL_SAMPLES.iter().any(|s| s.1.chars().all(|c| ('\u{2d30}'..='\u{2d67}').contains(&c))));
    }

    /// 同じ組版どうしを同じ向きで比べると、何も確かめていないのに「違い 0」になるので、組む前に断る。
    #[test]
    fn the_same_engine_on_both_sides_is_an_error() {
        let same =
            |list: &[&str]| run(&args(&[&["--fonts", TEST_FONTS], list].concat())).unwrap_err().contains("向きも同じ");
        assert!(same(&["--base", "hb"]));
        assert!(same(&["--base", "hb", "--direction", "rtl"]));
        assert!(same(&["--against", "harfrust"]));
        assert!(!same(&["--against", "harfrust", "--against-direction", "rtl", "--filter", "どの書体でもない"]));
    }

    /// sumie に渡せない向きは、左から右に組まずに誤りにする。
    #[test]
    fn sumie_refuses_directions_it_cannot_take() {
        let bytes = Arc::new(std::fs::read(TEST_FONTS.to_string() + "/NotoSans-Regular.ttf").unwrap());
        let face = Face { file: Path::new(""), index: 0, bytes: &bytes };
        let shape = |direction| {
            Sumie { method: ShapeMethod::OpenType }
                .shape(&face, &[Input { text: "Hamlet".into(), direction, ..Input::default() }])
        };
        assert_eq!(shape(Direction::Ltr).unwrap().unwrap()[0].len(), 6);
        for (d, name) in [(Direction::Rtl, "rtl"), (Direction::Ttb, "ttb")] {
            assert!(shape(d).is_err_and(|e| e.contains("向き")), "{d:?}");
            // 道具としても、組む前に断る
            let list = ["--fonts", TEST_FONTS, "--method", "ot", "--against", "sumie", "--direction", name];
            assert!(run(&args(&list)).is_err_and(|e| e.contains("向き")), "{d:?}");
        }
        assert!(Direction::parse("--direction", "up").is_err());
    }

    #[test]
    fn tags_are_padded() {
        assert_eq!(tag("kern"), Tag::new(b"kern"));
        assert_eq!(tag("ab"), Tag::new(b"ab  "));
    }
}
