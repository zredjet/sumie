//! `check-aat`：AAT の組版（M5 の単位 K。`text::aat`）の照らし。`fuzzing::aat_shape` を、手元の `hb-shape` と harfrust（どちらも出力だけを
//! 使い、コードは読まない）の両方と比べる。
//!
//! `check-aat [--fonts system|none|<dir>] [--filter <書体のファイル名の一部>] [--texts N] [--sets N] [--random N] [--seed N] [--jobs N] [--out <file>]`
//!
//! - 書体：AAT の表を持つシステムの書体（`--fonts`）と、組み立て器の乱数の書体（`--random` 個。副表の形・旗・壊れた値の組み合わせ）
//! - 入力：決まった文と、書体が持つ字の乱数の並び（種つき）。前の段（正規化・記号と見えない字の扱い・字のまとまり・向き。単位 H）の
//!   かからない字だけ。既定の feature のほかに、カーニングなし・合字なし・小型の大文字と旧式の数字と、[`TAGS`] から乱数で選んだ
//!   `--sets` 個の組でも組む
//! - 書体に OpenType の表もあるときは、AAT の表で組む分だけを比べる：置き換えは `morx` があるか、`GSUB` がないとき。位置は `kerx` があるか、
//!   `GPOS` がなく、`kern` が Apple の形か、ないとき
//! - 正は hb-shape（Chrome の組版。ADR-232）。harfrust とだけ違うものは数を出す（どちらとも違うもの・hb-shape とだけ違うものは誤り）。
//!   ほかの単位の仕事による違いは、書体と種類ごとの [`KNOWN`] にあるものだけを許す
//! - 歩数（1 つの区切りと、1 字あたり）とまとまりの長さの最大も出す（頭打ちの値を決めるため）
//!
//! `hb-shape` は UTF-8 のロケールで動かす（`LC_ALL=en_US.UTF-8`）。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use skrifa::{FontRef, MetadataProvider as _, Tag};
use sumie::fuzzing::{AatInput, Check, aat_plain, aat_shape, font_face_info};
use sumie::{FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::aat::{RANDOM_GLYPHS, random};
use sumie_testkit::jsonl::Line;

use crate::inject::face_count;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};
use crate::shape_diff::{Engine, Face, Harfrust, HbShape, Input, Shaped};

/// 許す違い：書体のファイルと番号・種類・理由。
const KNOWN: &[(&str, &str, &str)] =
    &[("InaiMathi-MN.ttc#1", "送り", "結合の記号でない字の、記号の字形（GDEF）の送りを決めるのは H")];

/// 決まった文（書体が全部の字を持つときだけ使う）。
const SAMPLES: &[&str] = &[
    "AVATAR To Ty. We fly, office ffi fi ff",
    "\"Wo\" - 'Ta' 1/2 11:30 (r) ...",
    "fjord Qu LT f) L' Yo. P, ffl",
    "THE QUICK brown fox 0123456789",
];

/// 求める feature の組。
const SETS: [&[(&str, u32)]; 4] = [&[], &[("kern", 0)], &[("liga", 0), ("clig", 0)], &[("smcp", 1), ("onum", 1)]];

/// AAT の設定に写る feature の名前（書体ごとに、ここから乱数で選んだ組でも組む）。
const TAGS: &str = "aalt afrc c2pc c2sc calt case clig cpsp cswh dlig expt frac fwid halt hist hkna hlig hngl hojo hwid ital jp04 jp78 jp83 jp90 liga lnum mgrk nlck onum ordn palt pcap pkna pnum pwid qwid rlig ruby sinf smcp smpl ss01 ss02 ss03 ss04 ss05 ss06 ss07 ss08 ss09 ss10 ss11 ss12 ss13 ss14 ss15 ss16 ss17 ss18 ss19 ss20 subs sups swsh titl tnam tnum trad twid unic valt vert vhal vkna vpal vrt2 vrtr zero";

/// `trak` に渡す大きさ。
const SIZE: f32 = 24.0;

#[derive(Default)]
struct Tally {
    faces: usize,
    inputs: usize,
    later: usize,
    stopped: usize,
    /// harfrust とだけ違うもの（種類ごと）と、その書体
    rust_only: BTreeMap<&'static str, usize>,
    rust_faces: BTreeSet<String>,
    known: BTreeMap<String, usize>,
    bad: Vec<String>,
    /// 歩数・1 字あたりの歩数（×1000）・まとまりの字形の数の最大と、その書体と字
    most: [(u64, String); 3],
}

impl Tally {
    fn add(&mut self, other: Tally) {
        self.faces += other.faces;
        self.inputs += other.inputs;
        self.later += other.later;
        self.stopped += other.stopped;
        self.rust_faces.extend(other.rust_faces);
        self.bad.extend(other.bad);
        for (k, n) in other.rust_only {
            *self.rust_only.entry(k).or_default() += n;
        }
        for (k, n) in other.known {
            *self.known.entry(k).or_default() += n;
        }
        for (a, b) in self.most.iter_mut().zip(other.most) {
            if b.0 > a.0 {
                *a = b;
            }
        }
    }
}

/// 書体 1 つと、その中で AAT の表で組む分。
struct Job<'a> {
    name: String,
    face: Face<'a>,
    /// 位置も AAT の表で決めるか（違えば、字形とまとまりだけを比べる）
    positions: bool,
}

/// 初めに違ったものの種類。
fn difference(a: &[Shaped], b: &[Shaped], positions: bool) -> Option<&'static str> {
    if a.iter().map(|g| g.glyph).ne(b.iter().map(|g| g.glyph)) {
        Some("字形")
    } else if a.iter().map(|g| g.cluster).ne(b.iter().map(|g| g.cluster)) {
        Some("まとまり")
    } else if !positions {
        None
    } else if a.iter().map(|g| g.advance).ne(b.iter().map(|g| g.advance)) {
        Some("送り")
    } else if a.iter().map(|g| g.offset).ne(b.iter().map(|g| g.offset)) {
        Some("ずれ")
    } else {
        None
    }
}

fn describe(s: &[Shaped]) -> String {
    let mut o = String::new();
    for g in s {
        let _ =
            write!(o, "{}={}+{},{}@{},{}|", g.glyph, g.cluster, g.advance[0], g.advance[1], g.offset[0], g.offset[1]);
    }
    o
}

/// 書体 1 つの入力の全部を、3 者で組んで比べる。
fn compare(job: &Job<'_>, inputs: &[Input], out: &mut Tally) -> Result<(), String> {
    let source = FontSource { key: FontKey([0; 32]), data: Arc::clone(job.face.bytes) as _ };
    let limits = FontLimits { faces: 256, work: u64::MAX, index_bytes: u64::MAX };
    let set = FontSet::new(&[source], &limits, &sumie::Never).map_err(|e| format!("{}：{e:?}", job.name))?;
    let index = job.face.index;
    let Some(no) = (0..set.faces().len()).find(|&k| font_face_info(&set, k).is_some_and(|i| i.index == index)) else {
        println!("{}：集まりに入らない書体", job.name);
        return Ok(());
    };
    let font = FontRef::from_index(job.face.bytes, index).map_err(|e| format!("{}：{e}", job.name))?;
    let feat = font.table_data(Tag::new(b"feat"));
    let shaped = |e: &dyn Engine| {
        e.shape(&job.face, inputs)
            .and_then(|v| v.ok_or_else(|| "組まない".to_owned()))
            .map_err(|e| format!("{}：{e}", job.name))
    };
    let (hb, rust) = (shaped(&HbShape)?, shaped(&Harfrust)?);
    out.faces += 1;
    for ((input, hb), rust) in inputs.iter().zip(&hb).zip(&rust) {
        out.inputs += 1;
        let features: Vec<([u8; 4], u32)> =
            input.features.iter().map(|(t, v)| (t.as_bytes().try_into().unwrap_or(*b"    "), *v)).collect();
        let feat = feat.as_ref().map(|d| d.as_ref());
        let point_size = input.point_size.map(f64::from);
        let mut got = Vec::new();
        let r = aat_shape(
            &set,
            no,
            &AatInput { text: &input.text, features: &features, feat, point_size },
            &sumie::Never,
            &mut |g| got.push(Shaped { glyph: g.glyph, cluster: g.cluster, advance: g.advance, offset: g.offset }),
        );
        let what = format!("{} {:?} {:?}", job.name, input.text, input.features);
        if let Check::Violation(v) = r.check {
            out.bad.push(format!("検査：{v}：{what}"));
            continue;
        }
        // 途中までの組版は、比べる相手がない
        out.later += usize::from(r.later);
        out.stopped += usize::from(r.stopped);
        if r.later || r.stopped {
            continue;
        }
        let run = got.chunk_by(|a, b| a.cluster == b.cluster).map(<[_]>::len).max().unwrap_or(0) as u64;
        let chars = input.text.chars().count().max(1) as u64;
        for (most, n) in out.most.iter_mut().zip([r.steps, r.steps * 1000 / chars, run]) {
            if n > most.0 {
                *most = (n, what.clone());
            }
        }
        match (difference(&got, hb, job.positions), difference(&got, rust, job.positions)) {
            (None, None) => {}
            (None, Some(kind)) => {
                *out.rust_only.entry(kind).or_default() += 1;
                out.rust_faces.insert(job.name.clone());
            }
            (Some(kind), _) => match KNOWN.iter().find(|k| k.0 == job.name && k.1 == kind) {
                Some(k) => *out.known.entry(format!("{}・{kind}：{}", k.0, k.2)).or_default() += 1,
                None => out.bad.push(
                    Line::new()
                        .str("face", job.name.as_str())
                        .str("kind", kind)
                        .str("text", input.text.as_str())
                        .str("features", format!("{:?}", input.features))
                        .str("hb", describe(hb))
                        .str("harfrust", describe(rust))
                        .str("sumie", describe(&got))
                        .to_json(),
                ),
            },
        }
    }
    Ok(())
}

fn input(text: String, set: &[(&str, u32)], size: Option<f32>) -> Input {
    let features = set.iter().map(|(t, v)| ((*t).to_owned(), *v)).collect();
    Input { text, features, point_size: size, ..Input::default() }
}

/// ファイルの中の、AAT の表で置き換える書体の全部。
fn system(path: &Path, texts: u64, sets: u64, seed: u64, out: &mut Tally) -> Result<(), String> {
    let bytes = Arc::new(std::fs::read(path).map_err(|e| format!("{}：{e}", path.display()))?);
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    for index in 0..face_count(&bytes) {
        let name = format!("{file}#{index}");
        let font = FontRef::from_index(&bytes, index).map_err(|e| format!("{name}：{e}"))?;
        let has = |t: &[u8; 4]| font.table_data(Tag::new(t)).is_some();
        let kern = font.table_data(Tag::new(b"kern")).map(|d| d.as_ref().starts_with(&[0, 1, 0, 0]));
        let aat = has(b"morx") || has(b"kerx") || has(b"trak") || kern == Some(true);
        if !aat || !(has(b"morx") || !has(b"GSUB")) {
            continue;
        }
        let positions = has(b"kerx") || (!has(b"GPOS") && kern != Some(false));
        let chars: Vec<char> =
            font.charmap().mappings().filter_map(|m| char::from_u32(m.0)).filter(|&c| aat_plain(c)).collect();
        if chars.is_empty() {
            continue;
        }
        let ascii: Vec<char> = chars.iter().copied().filter(char::is_ascii).collect();
        let held = |t: &&&str| t.chars().all(|c| chars.contains(&c));
        let mut words: Vec<String> = SAMPLES.iter().filter(held).map(|t| (*t).to_owned()).collect();
        let mut rng = ChaCha::from_u64(seed ^ u64::from(index) << 32);
        for k in 0..texts {
            // 半分は ASCII、残りは、近くの字の並び（文字の種類をあまり混ぜない）
            let near = 90.min(chars.len());
            let from = (rng.below(chars.len() as u64) as usize).min(chars.len() - near);
            let pool = if k % 2 == 0 && ascii.len() > 20 { &ascii[..] } else { &chars[from..from + near] };
            words.push((0..rng.range(2, 14)).filter_map(|_| rng.pick(pool)).collect());
        }
        let mut inputs: Vec<Input> =
            SETS.iter().flat_map(|s| words.iter().map(|w| input(w.clone(), s, Some(SIZE)))).collect();
        // 同じ組はまとめて 1 度の起動で組むので、組の数を絞り、決まった文と乱数の並びのいくつかに当てる
        let tags: Vec<&str> = TAGS.split(' ').collect();
        for _ in 0..sets {
            let one = |rng: &mut ChaCha| (*rng.pick(&tags).unwrap_or(&"kern"), if rng.chance(1, 4) { 0 } else { 1 });
            let set: Vec<(&str, u32)> = (0..rng.range(1, 3)).map(|_| one(&mut rng)).collect();
            inputs.extend(words.iter().take(16).map(|w| input(w.clone(), &set, Some(SIZE))));
        }
        compare(&Job { name, face: Face { file: path, index, bytes: &bytes }, positions }, &inputs, out)?;
    }
    Ok(())
}

/// 乱数の書体 1 つ。
fn made(seed: u64, dir: &Path, out: &mut Tally) -> Result<(), String> {
    let mut rng = ChaCha::from_u64(seed);
    let bytes = Arc::new(random(&mut rng));
    let mut word =
        || (0..rng.range(1, 14)).map(|_| char::from(b'A' + rng.below(u64::from(RANDOM_GLYPHS) - 1) as u8)).collect();
    let words: Vec<String> = (0..4).map(|_| word()).collect();
    // 大きさは整数（端数だと、hb-shape の単精度の計算と、ちょうど .5 の境目で違いうる）
    let size = Some(rng.range(3, 100) as f32);
    let inputs: Vec<Input> = SETS[..2].iter().flat_map(|s| words.iter().map(|w| input(w.clone(), s, size))).collect();
    let file = dir.join(format!("{seed}.ttf"));
    std::fs::write(&file, &bytes[..]).map_err(|e| format!("{}：{e}", file.display()))?;
    let face = Face { file: &file, index: 0, bytes: &bytes };
    let r = compare(&Job { name: format!("乱数の書体 {seed}"), face, positions: true }, &inputs, out);
    if r.is_ok() {
        let _ = std::fs::remove_file(&file);
    }
    r
}

/// 仕事を分けて回し、結果を仕事の順に足す。
fn in_parallel(n: usize, threads: usize, one: impl Fn(usize, &mut Tally) -> Result<(), String> + Sync) -> Tally {
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= n {
                        break;
                    }
                    let mut t = Tally::default();
                    if let Err(e) = one(k, &mut t) {
                        t.bad.push(format!("読めない：{e}"));
                    }
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, t));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(k, _)| *k);
    let mut all = Tally::default();
    results.into_iter().for_each(|(_, t)| all.add(t));
    all
}

fn report(what: &str, t: &Tally) {
    println!(
        "{what}：書体 {}・入力 {}・M6 が要る {}・歩数切れ {}・harfrust とだけ違う {:?}（書体 {}）・誤り {}",
        t.faces,
        t.inputs,
        t.later,
        t.stopped,
        t.rust_only,
        t.rust_faces.len(),
        t.bad.len()
    );
    for (k, n) in &t.known {
        println!("  許す違い {n} 件：{k}");
    }
    for (name, (n, at)) in ["歩数", "1 字あたりの歩数（×1000）", "1 つのまとまりの字形"].iter().zip(&t.most)
    {
        println!("  {name}の最大 {n}：{at}");
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, check_args, num_arg};
    check_args(args, &["--fonts", "--filter", "--texts", "--sets", "--random", "--seed", "--jobs", "--out"], &[], 0)?;
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    if !locale.is_some_and(|v| v.to_ascii_uppercase().contains("UTF-8")) {
        return Err("hb-shape は UTF-8 のロケールが要る（LC_ALL=en_US.UTF-8 を付けて流す）".into());
    }
    let dirs: Vec<PathBuf> = match arg(args, "--fonts").unwrap_or("system") {
        "system" => SYSTEM_FONT_DIRS.iter().map(PathBuf::from).collect(),
        "none" => Vec::new(),
        d if Path::new(d).is_dir() => vec![PathBuf::from(d)],
        d => return Err(format!("--fonts は system・none かフォルダ（{d} がない）")),
    };
    let seed = num_arg::<u64>(args, "--seed", 5)?;
    let threads = num_arg::<usize>(args, "--jobs", 6)?.max(1);
    let texts = num_arg::<u64>(args, "--texts", 12)?;
    let sets = num_arg::<u64>(args, "--sets", 8)?;
    let count = num_arg::<usize>(args, "--random", 1000)?;
    let filter = arg(args, "--filter").unwrap_or("");
    let files: Vec<PathBuf> = font_files(&dirs).into_iter().filter(|f| f.to_string_lossy().contains(filter)).collect();
    let mut bad = Vec::new();
    let mut inputs = 0;
    if !files.is_empty() {
        let t = in_parallel(files.len(), threads, |k, t| system(&files[k], texts, sets, seed + k as u64 * 1000, t));
        report("書体のファイル", &t);
        inputs += t.inputs;
        bad.extend(t.bad);
    }
    if count > 0 {
        let dir = std::env::temp_dir().join(format!("sumie-check-aat-{}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| format!("{}：{e}", dir.display()))?;
        let t = in_parallel(count, threads, |k, t| made(seed.wrapping_mul(1 << 20) + k as u64, &dir, t));
        let _ = std::fs::remove_dir(&dir);
        report("乱数の書体", &t);
        inputs += t.inputs;
        bad.extend(t.bad);
    }
    for b in bad.iter().take(10) {
        println!("{}", b.chars().take(300).collect::<String>());
    }
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, bad.iter().map(|b| format!("{b}\n")).collect::<String>())
            .map_err(|e| format!("{out}：{e}"))?;
    }
    if inputs == 0 {
        return Err("組んだ入力が 1 つもない（--fonts・--filter を確かめる）".into());
    }
    if bad.is_empty() { Ok(()) } else { Err(format!("誤り {}", bad.len())) }
}
