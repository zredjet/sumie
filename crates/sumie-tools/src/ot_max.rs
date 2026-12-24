//! `ot-max`：OpenType の組版が実際の書体で使う量（1 字あたりの歩数・計画の歩数・字形の伸び・時間）の最大を測る。版に入る頭打ち
//! （`text::steps` の持ち分・`text::ot` の `MAX_PLAN_STEPS`）の余裕を見るための道具（M5 の単位 O）。
//!
//! `ot-max [--fonts system|<dir>] [--filter <ファイル名の一部>] [--jobs N] [--top N]`（フォルダは中のフォルダまで見る）
//!
//! 書体の cmap にある字を 128 字ずつの区画に分け、多くて 16 の区画から種つきの乱数で 200 字と 8 字の並びを作り、ASCII の記号と字の
//! 200 回のくり返し（プログラム用の書体は、乱数の並びより、`=` や `<` の長い並びの方が多く使う）も足して、表にある文字の種類の
//! それぞれで、いつも当てる feature だけと、表にある feature 全部で組む。可変の書体は、既定の座標と、どの軸も端の座標で組む。正規化も並べ替えもしないので、字形は本番と違う（測るのは量
//! だけ）。8 字の方は、持ち分の決まった分が大きいので、頭打ちに当たらずに 1 字あたりの量が出る。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use skrifa::MetadataProvider as _;
use sumie::fuzzing::{OtInput, ot_shape};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never};
use sumie_testkit::chacha::ChaCha;

use crate::inject::face_count;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};

/// いつも当てる feature（横書き）。
const DEFAULT: [&[u8; 4]; 18] = [
    b"abvm", b"blwm", b"calt", b"ccmp", b"clig", b"curs", b"dist", b"kern", b"liga", b"locl", b"ltra", b"ltrm",
    b"mark", b"mkmk", b"rclt", b"rlig", b"rvrn", b"rand",
];

/// 測ったもの 1 つの、大きい順の一覧（値・書体・どう組んだか）。
type Top = BTreeMap<&'static str, Vec<(f64, String)>>;

fn number(b: &[u8], at: usize, n: usize) -> usize {
    b.get(at..at + n).map_or(0, |b| b.iter().fold(0, |v, &b| v << 8 | usize::from(b)))
}

/// GSUB・GPOS の、文字の種類と feature の名前。
fn tags(d: &[u8], list: usize) -> BTreeSet<[u8; 4]> {
    let at = number(d, list, 2);
    (0..number(d, at, 2)).filter_map(|k| d.get(at + 2 + 6 * k..)?.first_chunk().copied()).collect()
}

fn one(file: &Path, bytes: &Arc<Vec<u8>>, index: u32, top: &mut Top) -> Result<(), String> {
    let font = skrifa::FontRef::from_index(bytes, index).map_err(|e| format!("{}：{e}", file.display()))?;
    let tables: Vec<&[u8]> =
        [b"GSUB", b"GPOS"].iter().filter_map(|t| font.table_data(skrifa::Tag::new(t)).map(|d| d.as_bytes())).collect();
    if tables.is_empty() {
        return Ok(());
    }
    let sources = [FontSource { key: FontKey([1; 32]), data: bytes.clone() }];
    let limits = FontLimits { work: u64::MAX, ..FontLimits::DEFAULT };
    let fonts = FontSet::new(&sources, &limits, &Never).map_err(|e| format!("{}：{e:?}", file.display()))?;
    let Some(face) = fonts.faces().iter().position(|f| f.index == index) else { return Ok(()) };
    let scripts: BTreeSet<[u8; 4]> = tables.iter().flat_map(|d| tags(d, 4)).collect();
    let every: BTreeSet<[u8; 4]> = tables.iter().flat_map(|d| tags(d, 6)).chain(DEFAULT.map(|t| *t)).collect();
    let mut blocks: BTreeMap<u32, Vec<char>> = BTreeMap::new();
    for (c, _) in font.charmap().mappings() {
        blocks.entry(c >> 7).or_default().extend(char::from_u32(c));
    }
    let blocks: Vec<&Vec<char>> = blocks.values().filter(|b| b.len() >= 8).collect();
    let mut rng = ChaCha::from_u64(u64::from(index) + 7);
    let mut texts: Vec<String> = Vec::new();
    for k in 0..blocks.len().min(16) {
        let block = blocks[if blocks.len() <= 16 { k } else { k * blocks.len() / 16 }];
        for n in [8, 200] {
            texts.push((0..n).filter_map(|_| rng.pick(block)).collect());
        }
    }
    // 同じ記号・記号の組・字の組のくり返し
    let has = |s: &&&str| s.chars().all(|c| font.charmap().map(c).is_some());
    const RUNS: [&str; 42] = [
        "=", "<", ">", "-", "!", "|", "/", "*", "+", "&", "#", ":", ".", "_", "~", "?", "%", "^", ";", "0", "w", "f",
        "a", "<!", "<=", "=>", "->", "<-", "|>", "<|", "==", "!=", "::", "/*", "</", "0x", "fi", "AV", "1/2", "=<",
        "~-", "#{",
    ];
    texts.extend(RUNS.iter().filter(has).map(|s| s.chars().cycle().take(200).collect::<String>()));
    let axes = font.axes().len();
    let mut places: Vec<Vec<i16>> = vec![Vec::new()];
    if axes > 0 {
        places.extend([1 << 14, -(1 << 14), 5000].map(|c| vec![c; axes]));
    }
    let name = file.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let sets: [(&str, Vec<_>); 2] = [
        ("既定", DEFAULT.iter().map(|t| (**t, 1, 0, false)).collect()),
        ("全部", every.iter().map(|t| (*t, 1, 0, false)).collect()),
    ];
    for script in &scripts {
        for (set, features) in &sets {
            for (text, coords) in texts.iter().flat_map(|t| places.iter().map(move |c| (t, c))) {
                let input = OtInput {
                    text,
                    scripts: &[*script],
                    langs: &[],
                    features,
                    ranges: &[],
                    coords,
                    join_marks: true,
                    hide: true,
                    rtl: false,
                };
                let run = || {
                    let from = Instant::now();
                    (ot_shape(&fonts, face, &input, &Never, &mut |_| ()), from.elapsed().as_nanos())
                };
                let (out, first) = run();
                let chars = out.chars as f64;
                let what = format!(
                    "{name}#{index} {} {:?}… {coords:?}",
                    String::from_utf8_lossy(script),
                    text.chars().take(2).collect::<String>()
                );
                let mut put = |key: &'static str, v: f64| {
                    let list = top.entry(key).or_default();
                    // 書体ごとに 1 番大きいものだけ
                    match list.iter_mut().find(|t| t.1.starts_with(&format!("{name}#{index} "))) {
                        Some(t) if t.0 < v => *t = (v, what.clone()),
                        Some(_) => {}
                        None => list.push((v, what.clone())),
                    }
                };
                let default = *set == "既定";
                put(if default { "計画の歩数・既定" } else { "計画の歩数・全部" }, out.plan_steps as f64);
                put(if default { "字形/字・既定" } else { "字形/字・全部" }, out.glyphs as f64 / chars);
                let quota = chars * 1024.0 + 16384.0;
                if out.chars <= 8 {
                    let own = out.steps.saturating_sub(out.plan_steps) as f64 / chars;
                    put(if default { "8 字の 1 字あたり・既定" } else { "8 字の 1 字あたり・全部" }, own);
                } else {
                    let own = out.steps as f64 / quota;
                    put("200 字の、1 字あたりの歩数", out.steps as f64 / chars);
                    // 3 回の最小（ほかの仕事に割り込まれた分を除く）
                    let time = (0..2).map(|_| run().1).fold(first, u128::min);
                    put("200 字の、手間 1 単位あたりの時間（ns）", time as f64 / out.work as f64);
                    put("200 字の、1 字あたりの時間（ns）", time as f64 / chars);
                    put(
                        if default {
                            "200 字の、持ち分に対する割合・既定"
                        } else {
                            "200 字の、持ち分に対する割合・全部"
                        },
                        own,
                    );
                }
                if out.exhausted || out.capped || out.complex {
                    put(if default { "頭打ち・既定" } else { "頭打ち・全部" }, out.steps as f64);
                }
            }
        }
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, num_arg};
    crate::corpus::check_args(args, &["--fonts", "--filter", "--jobs", "--top"], &[], 0)?;
    let dirs: Vec<PathBuf> = match arg(args, "--fonts").unwrap_or("system") {
        "system" => SYSTEM_FONT_DIRS.iter().map(PathBuf::from).collect(),
        d if Path::new(d).is_dir() => vec![PathBuf::from(d)],
        d => return Err(format!("--fonts は system かフォルダ（{d} がない）")),
    };
    let filter = arg(args, "--filter").unwrap_or("");
    let mut all = font_files(&dirs);
    if let [dir] = dirs.as_slice() {
        all.clear();
        crate::check_fonts::font_files(dir, &mut all)?;
    }
    let files: Vec<PathBuf> =
        all.into_iter().filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().contains(filter))).collect();
    let threads = num_arg::<usize>(args, "--jobs", 4)?.max(1);
    let shown = num_arg::<usize>(args, "--top", 5)?;
    let (next, all) = (AtomicUsize::new(0), Mutex::new((0usize, Top::new())));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Ok(bytes) = std::fs::read(file).map(Arc::new) else { continue };
                    let (mut top, mut faces) = (Top::new(), 0);
                    for index in 0..face_count(&bytes) {
                        match one(file, &bytes, index, &mut top) {
                            Ok(()) => faces += 1,
                            Err(e) => println!("読めない：{e}"),
                        }
                    }
                    let mut all = all.lock().unwrap_or_else(|e| e.into_inner());
                    all.0 += faces;
                    for (k, list) in top {
                        all.1.entry(k).or_default().extend(list);
                    }
                }
            });
        }
    });
    let (faces, top) = all.into_inner().unwrap_or_else(|e| e.into_inner());
    println!("書体 {faces}");
    for (k, mut list) in top {
        list.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        println!("{k}（{} 書体）", list.len());
        for (v, what) in list.iter().take(shown) {
            println!("  {v:.2}  {what}");
        }
    }
    Ok(())
}
