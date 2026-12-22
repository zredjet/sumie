//! `shape-diff`：組版の照らし（m5-plan.md §5.3・A4）。書体・字の並び・feature・軸・大きさを与え、2 つの組版の、字形の番号・
//! まとまり・送り・ずれを全部比べる。軸と大きさ（`trak`）は [`Input`] に口があるだけで、`run` の入力はまだ渡さない（可変と `trak` を
//! 作る単位が足す）。
//!
//! `shape-diff [--fonts system|<dir>] [--filter <書体名の一部>] [--random N] [--seed N] [--against hb] [--jobs N] [--out <file>]`
//!
//! - 正は harfrust（resvg の下の依存と同じ版。出力だけを使い、コードは読まない）。
//! - 相手は、いまは手元の `hb-shape`（`--against hb`）だけ：この道具の組み立て方（書体の番号・文字の種類・言語・feature・まとまりの
//!   数え方）が合っているかの確かめ。sumie の組版は、単位 O・K・H が [`Engine`] に足す。
//! - 入力：書体の cmap にある字の乱数の並び（種つき。文字の種類ごと）と、言語ごとの短い文（書体が全部の字を持つものだけ）。
//!   それぞれ、既定の feature と、カーニングなし・合字なしで組む。
//! - 出力：入力ごとの違いを JSON の行で `--out` に書き、書体と種類ごとの数を出す。違いがあれば終わりの状態は 1。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use harfrust::{Feature, FontRef, Language, ShapeOptions, ShaperData, ShaperInstance, Tag, UnicodeBuffer, Variation};
use skrifa::MetadataProvider as _;
use skrifa::string::StringId;
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::jsonl::Line;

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
}

/// 書体 1 つ。
pub struct Face<'a> {
    pub file: &'a Path,
    pub index: u32,
    pub bytes: &'a [u8],
}

/// 組版の相手。
pub trait Engine: Sync {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Vec<Vec<Shaped>>, String>;
}

fn tag(s: &str) -> Tag {
    let mut t = [b' '; 4];
    for (d, b) in t.iter_mut().zip(s.bytes()) {
        *d = b;
    }
    Tag::new(&t)
}

/// harfrust（正）。
pub struct Harfrust;

impl Engine for Harfrust {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Vec<Vec<Shaped>>, String> {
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
        Ok(inputs.iter().map(one).collect())
    }
}

/// 手元の `hb-shape`（道具の確かめ）。同じ feature・軸の入力をまとめて、1 度の起動で組む。
pub struct HbShape;

impl Engine for HbShape {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Vec<Vec<Shaped>>, String> {
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, p) in inputs.iter().enumerate() {
            groups
                .entry(format!("{}{:?}{:?}{:?}", p.lang, p.features, p.variations, p.point_size))
                .or_default()
                .push(i);
        }
        let mut out = vec![Vec::new(); inputs.len()];
        for ids in groups.into_values() {
            let p = &inputs[ids[0]];
            let mut c = Command::new("hb-shape");
            c.args(["--output-format=json", "--no-glyph-names", "--text-file=-"]);
            c.arg(format!("--face-index={}", face.index));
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
}

/// 違いの種類（初めに違ったものだけ。字形が違えば、あとは比べても意味がない）。
fn difference(a: &[Shaped], b: &[Shaped]) -> Option<&'static str> {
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

/// 書体 1 つの入力：文と乱数の並びのそれぞれに、既定・カーニングなし・合字なしを当てる。
fn inputs_for(font: &FontRef<'_>, random: usize, seed: u64) -> Vec<Input> {
    let map = font.charmap();
    let mut texts: Vec<(String, String)> = SAMPLES
        .iter()
        .filter(|(_, t)| t.chars().all(|c| map.map(c).is_some()))
        .map(|(l, t)| (l.to_string(), t.to_string()))
        .collect();
    let mut rng = ChaCha::from_u64(seed);
    for (lo, hi) in RANGES {
        let has: Vec<char> = (*lo..=*hi).filter_map(char::from_u32).filter(|c| map.map(*c).is_some()).collect();
        if has.len() < 2 {
            continue;
        }
        for _ in 0..random {
            let n = rng.range(2, 12);
            texts.push((String::new(), (0..n).filter_map(|_| rng.pick(&has)).collect()));
        }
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

fn describe(s: &[Shaped]) -> String {
    let mut o = String::new();
    for g in s {
        let _ = write!(o, "{}={}+{}", g.glyph, g.cluster, g.advance[0]);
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
}

/// 1 書体の結果：名前・入力の数（`--filter` で外した書体は None）・違い（種類と行）。
type Done = Result<(String, Option<usize>, Vec<(&'static str, String)>), String>;

fn one(job: &Job, filter: Option<&str>, random: usize, seed: u64, other: &dyn Engine) -> Done {
    let at = format!("{}#{}", job.file.display(), job.index);
    let bytes = std::fs::read(&job.file).map_err(|e| format!("{at}：{e}"))?;
    let font = FontRef::from_index(&bytes, job.index).map_err(|e| format!("{at}：{e}"))?;
    let name = font
        .localized_strings(StringId::POSTSCRIPT_NAME)
        .english_or_first()
        .map_or_else(|| at.clone(), |s| s.chars().collect::<String>());
    if filter.is_some_and(|f| !name.contains(f)) {
        return Ok((name, None, Vec::new()));
    }
    let face = Face { file: &job.file, index: job.index, bytes: &bytes };
    let inputs = inputs_for(&font, random, seed);
    let (a, b) = (Harfrust.shape(&face, &inputs)?, other.shape(&face, &inputs).map_err(|e| format!("{at}：{e}"))?);
    let mut bad = Vec::new();
    for ((input, a), b) in inputs.iter().zip(&a).zip(&b) {
        if let Some(kind) = difference(a, b) {
            let features: Vec<String> = input.features.iter().map(|(t, v)| format!("{t}={v}")).collect();
            let line = Line::new()
                .str("face", name.as_str())
                .str("kind", kind)
                .str("text", input.text.as_str())
                .str("lang", input.lang.as_str())
                .str("features", features.join(","))
                .str("harfrust", describe(a))
                .str("other", describe(b));
            bad.push((kind, line.to_json()));
        }
    }
    Ok((name, Some(inputs.len()), bad))
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, num_arg};
    crate::corpus::check_args(
        args,
        &["--fonts", "--filter", "--random", "--seed", "--against", "--out", "--jobs"],
        &[],
        0,
    )?;
    let dirs: Vec<PathBuf> = match arg(args, "--fonts").unwrap_or("system") {
        "system" => SYSTEM_FONT_DIRS.iter().map(PathBuf::from).collect(),
        d if Path::new(d).is_dir() => vec![PathBuf::from(d)],
        d => return Err(format!("--fonts は system かフォルダ（{d} がない）")),
    };
    let other: Box<dyn Engine> = match arg(args, "--against").unwrap_or("hb") {
        "hb" => Box::new(HbShape),
        o => return Err(format!("--against は hb（{o} は知らない）")),
    };
    let random = num_arg::<usize>(args, "--random", 4)?;
    let seed = num_arg::<u64>(args, "--seed", 5)?;
    let mut jobs = Vec::new();
    for file in font_files(&dirs) {
        let bytes = std::fs::read(&file).map_err(|e| format!("{}：{e}", file.display()))?;
        jobs.extend((0..face_count(&bytes)).map(|index| Job { file: file.clone(), index }));
    }
    let threads = num_arg::<usize>(args, "--jobs", 6)?.max(1);
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some((k, job)) =
                    Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, jobs.get(k)?)))
                {
                    let r = one(job, arg(args, "--filter"), random, seed, other.as_ref());
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, r));
                }
            });
        }
    });
    let mut results: Vec<(usize, Done)> = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(k, _)| *k);
    let mut lines = String::new();
    let (mut faces, mut empty, mut inputs, mut failed) = (0usize, 0usize, 0usize, 0usize);
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, r) in results {
        match r {
            Err(e) => {
                failed += 1;
                println!("読めない：{e}");
            }
            Ok((_, None, _)) => {}
            Ok((name, Some(n), bad)) => {
                faces += usize::from(n > 0);
                empty += usize::from(n == 0);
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
        "書体 {faces}・入力 {inputs}・違い {wrong} {kinds:?}・読めない書体 {failed}・入力を作れない書体（見る範囲の字が 2 つない）{empty}"
    );
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, lines).map_err(|e| format!("{out}：{e}"))?;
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
    }

    #[test]
    fn tags_are_padded() {
        assert_eq!(tag("kern"), Tag::new(b"kern"));
        assert_eq!(tag("ab"), Tag::new(b"ab  "));
    }
}
