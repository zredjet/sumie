//! 書体の索引の書き出しと測り（`sumie-tools check-fonts`。M5 の単位 F）。フォントのファイルを 1 つの集まりにし、`FontSet::new` の
//! 時間・手間・確保を測って、書体ごとの値と名前を JSON の行で書く。`--against skrifa` は、索引を skrifa の読みと照らす
//! （`font_truth.rs`）。
//!
//! システムの書体から作った結果は手元（`local/`）だけに置き、リポジトリに入れない。

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use sumie::fuzzing::{font_axes, font_face_info, font_names, font_ranges, font_set_cost};
use sumie::{FontKey, FontLimits, FontSet, FontSource};

use crate::corpus::{arg, check_args, num_arg, workspace_root};

/// フォルダの下のフォントのファイル（道の順）。
pub fn font_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}：{e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            font_files(&p, out)?;
        } else if p
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| ["ttf", "otf", "ttc", "otc"].iter().any(|y| x.eq_ignore_ascii_case(y)))
        {
            out.push(p);
        }
    }
    Ok(())
}

/// JSON の文字列。
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if u32::from(c) < 0x20 => _ = write!(out, "\\u{:04x}", u32::from(c)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 索引を作る手間を使い切ろうとする書体で、払った手間が時間に見合うか（1 単位 2 ns まで。ADR-190 (4)）。払わずに回る所があれば、桁で
/// 外れる。
fn hostile(repeat: u32) -> Result<(), String> {
    let mut slow = 0;
    for (name, file) in sumie_testkit::font_gen::hostile_fonts(256) {
        let sources = [FontSource { key: FontKey([0; 32]), data: Arc::new(file) }];
        let (best, work) = (fastest(&sources, repeat)?, font_set_cost(&sources).map_err(|e| format!("{e:?}"))?.1);
        let per = best * 1e9 / work as f64;
        slow += usize::from(per >= 2.0);
        println!(
            "{name}：{:.2} ms・手間 {work}（既定の上限の {:.1}%）・{per:.2} ns／単位",
            best * 1e3,
            work as f64 * 100.0 / FontLimits::DEFAULT.work as f64
        );
    }
    if slow > 0 { Err(format!("1 単位が 2 ns 以上の書体が {slow} 件ある")) } else { Ok(()) }
}

/// 集まりを作る時間（秒。いちばん速い回）。
fn fastest(sources: &[FontSource], repeat: u32) -> Result<f64, String> {
    let mut best = f64::INFINITY;
    for _ in 0..repeat {
        let start = Instant::now();
        let set = FontSet::new(sources, &FontLimits::DEFAULT, &sumie::Never).map_err(|e| format!("{e:?}"))?;
        best = best.min(start.elapsed().as_secs_f64());
        drop(set);
    }
    Ok(best)
}

pub fn run(args: &[String]) -> Result<(), String> {
    check_args(args, &["--fonts", "--out", "--repeat", "--against", "--jobs"], &["--ranges", "--hostile"], 0)?;
    if args.iter().any(|a| a == "--hostile") {
        if let Some(a) = args.iter().find(|a| !["--hostile", "--repeat"].contains(&a.as_str()) && a.starts_with("--")) {
            return Err(format!("{a} は --hostile と合わせて使えない"));
        }
        return hostile(num_arg::<u32>(args, "--repeat", 9)?.max(1));
    }
    let dir = PathBuf::from(arg(args, "--fonts").unwrap_or("/System/Library/Fonts"));
    let out = arg(args, "--out").map(PathBuf::from).unwrap_or_else(|| workspace_root().join("local/fonts/index.jsonl"));
    let repeat = num_arg::<u32>(args, "--repeat", 5)?.max(1);
    let against = match arg(args, "--against") {
        None => false,
        Some("skrifa") => true,
        Some(o) => return Err(format!("--against は skrifa（{o} は知らない）")),
    };
    if !against && arg(args, "--jobs").is_some() {
        return Err("--jobs は --against skrifa と合わせて使う".into());
    }
    let jobs = num_arg::<usize>(args, "--jobs", 6)?;
    let with_ranges = args.iter().any(|a| a == "--ranges");

    let mut files = Vec::new();
    font_files(&dir, &mut files)?;
    let sources: Vec<FontSource> = files
        .iter()
        .zip(0u32..)
        .map(|(p, n)| {
            let mut key = [0u8; 32];
            key[..4].copy_from_slice(&n.to_be_bytes());
            let data = std::fs::read(p).map_err(|e| format!("{}：{e}", p.display()))?;
            Ok(FontSource { key: FontKey(key), data: Arc::new(data) })
        })
        .collect::<Result<_, String>>()?;

    // 時間（いちばん速い回）と、確保の山
    let best = fastest(&sources, repeat)?;
    let mut built = None;
    let heap = allocation_counter::measure(|| built = Some(font_set_cost(&sources)));
    let (set, work, peak) = built.ok_or("集まりを作れない")?.map_err(|e| format!("{e:?}"))?;
    println!(
        "ファイル {}・書体 {}・飛ばした {}：{:.2} ms、手間 {work}（{:.2} ns／単位・既定の上限の {:.1}%）、数えた山 {peak}・持ち続ける {}・ヒープの山 {} バイト",
        files.len(),
        set.faces().len(),
        set.report().skipped().len(),
        best * 1e3,
        best * 1e9 / work as f64,
        work as f64 * 100.0 / FontLimits::DEFAULT.work as f64,
        set.held_bytes(),
        heap.bytes_max,
    );
    for s in set.report().skipped() {
        let n = u32::from_be_bytes([s.key.0[0], s.key.0[1], s.key.0[2], s.key.0[3]]);
        println!("飛ばした：{}#{:?}：{:?}", files[n as usize].display(), s.index, s.reason);
    }

    let mut names = vec![[const { Vec::<String>::new() }; 3]; set.faces().len()];
    let mut distinct = [0usize; 3];
    let mut last = None;
    font_names(&set, &mut |kind, name, face| {
        let name = Some((kind, quoted(&String::from_utf8_lossy(name))));
        distinct[usize::from(kind)] += usize::from(name != last);
        names[face as usize][usize::from(kind)].extend(name.iter().map(|n| n.1.clone()));
        last = name;
    });
    println!("名前：家 {}・太さまで入った家 {}・PostScript {}", distinct[0], distinct[1], distinct[2]);
    let mut lines = String::new();
    let (mut ranges, mut most) = (0u64, 0u32);
    for (n, names) in names.iter().enumerate() {
        let i = font_face_info(&set, n).ok_or("書体が読めない")?;
        ranges += u64::from(i.ranges);
        most = most.max(i.ranges);
        let mut axes = Vec::new();
        font_axes(&set, n, &mut |tag, [min, default, max]| {
            axes.push(format!("[{},{min},{default},{max}]", quoted(&String::from_utf8_lossy(&tag))));
        });
        let path = quoted(&files[i.source as usize].display().to_string());
        _ = write!(
            lines,
            "{{\"file\":{path},\"index\":{},\"upem\":{},\"glyphs\":{},\"weight\":{},\"stretch\":{},\"bold\":{},\"sloped\":{},\"plain\":{},\"angle\":{},\
             \"ascent\":{},\"descent\":{},\"x_height\":{},\"cap_height\":{},\"ranges\":{},\"last_resort\":{},\
             \"instances\":{},\"stat\":{},\"family_size\":{},\"axes\":[{}],\"family\":[{}],\"legacy\":[{}],\"postscript\":[{}]",
            i.index,
            i.upem,
            i.glyphs,
            i.weight,
            i.stretch,
            i.bold,
            i.sloped,
            i.plain,
            i.angle,
            i.ascent,
            i.descent,
            i.x_height,
            i.cap_height,
            i.ranges,
            i.last_resort,
            i.instances,
            i.stat,
            i.family,
            axes.join(","),
            names[0].join(","),
            names[1].join(","),
            names[2].join(","),
        );
        if with_ranges {
            let mut r = Vec::new();
            font_ranges(&set, n, &mut |a, b| r.push(format!("[{a},{b}]")));
            _ = write!(lines, ",\"has\":[{}]", r.join(","));
        }
        lines.push_str("}\n");
    }
    println!("範囲：のべ {ranges}・1 書体の最大 {most}");
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    std::fs::write(&out, lines).map_err(|e| format!("{}：{e}", out.display()))?;
    if against {
        let bytes: Vec<&[u8]> = sources.iter().map(|s| (*s.data).as_ref()).collect();
        crate::font_truth::run(&set, &files, &bytes, jobs)?;
    }
    Ok(())
}
