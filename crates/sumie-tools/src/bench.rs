//! `bench`：resvg 単体の時間と確保の山を測る（ADR-19・ADR-35 (2)・NFR-07。M2 から sumie と並べる）。
//!
//! `bench [--root corpus|local/heavy] [--filter <道の一部>] [--without <道の一部>,…] [--all] [--repeat N]
//! [--timeout 秒] [--fonts system|none|<フォルダ>] [--out <file>]`
//!
//! 1 件ずつ子のプロセス（`bench-one`）で測る（遅い入力を時間で止め、確保の山をほかの件と混ぜない）。時間は木を作る分と
//! 描く分の最小（`--repeat` 回）、確保の山は 1 回目の木を作る・描くの間の山（allocation-counter。スレッドごと。ADR-46）。
//! `--timeout` は 1 回あたりの秒（子は `--repeat` 倍で止める）。フォントの集まりを作る時間と量は数えない（Kura の集まりは
//! プロセスで 1 つ）。一覧の行に `fonts` があれば（`gen-heavy` の書体の爆弾）、`--fonts` でなくそのフォルダの書体を渡し、結果の行にも
//! 書く。文字のある件には、resvg が使った書体の数（`fonts_used`。0 なら、字を 1 つも描いていない）と名前（`used`。8 つまで）も書く。
//! 一覧と中身（SVG と書体）の違う入力（作り直していない `local/heavy` など）は測らずに誤りにする。
//!
//! 計り方の違い（ADR-57 (4)）：時間は数える確保器（allocation-counter。確保ごとに数え、`alloc_zeroed`・`realloc` は既定の
//! 写しになる）のもとで測り、道具の release の設定（workspace の既定）は Kura の設定（codegen-units = 1・thin LTO）と違う。
//! どちらも resvg と sumie を同じ道具で測る比には効きにくいので、比（NFR-07）だけを約束に使い、絶対の時間は参考にする。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use resvg::tiny_skia;
use sumie_testkit::jsonl::Line;

use crate::corpus::{arg, check_args, num_arg, workspace_root};
use crate::oracle::{Fonts, Resvg};

pub fn run(args: &[String]) -> Result<(), String> {
    check_args(args, &["--root", "--repeat", "--timeout", "--fonts", "--out", "--filter", "--without"], &["--all"], 0)?;
    let ws = workspace_root();
    let root = arg(args, "--root").map(PathBuf::from).unwrap_or_else(|| ws.join("corpus"));
    let repeat = num_arg::<u32>(args, "--repeat", 3)?.max(1);
    let timeout = Duration::from_secs(num_arg::<u64>(args, "--timeout", 60)?);
    let fonts = arg(args, "--fonts").unwrap_or("system");
    Fonts::parse(fonts)?;
    let out = arg(args, "--out").map(PathBuf::from).unwrap_or_else(|| ws.join("local/bench/resvg.jsonl"));
    let index = std::fs::read_to_string(root.join("index.jsonl"))
        .map_err(|e| format!("{}/index.jsonl：{e}（先に corpus index）", root.display()))?;
    let all = args.iter().any(|a| a == "--all");
    let filter = arg(args, "--filter");
    let without: Vec<&str> = arg(args, "--without").unwrap_or("").split(',').filter(|w| !w.is_empty()).collect();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    // 頭の行に測ったときの設定を書く（あとから回数・CPU・道具の版を読めるように）
    let rev = std::process::Command::new("git")
        .args(["-C", &ws.to_string_lossy(), "describe", "--always", "--dirty"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let mut lines = Line::new()
        .bool("meta", true)
        .str("root", root.to_string_lossy())
        .int("repeat", repeat)
        .int("timeout_s", timeout.as_secs())
        .str("fonts", fonts)
        .str("cpu", crate::corpus::cpu_name())
        .str("rev", rev)
        .to_json();
    lines.push('\n');
    let (mut n, mut total_ms, mut timeouts, mut errors) = (0usize, 0.0f64, 0usize, 0usize);
    // 測る前に全部を照らす（途中で見つけて止まると、そこまでの長い計測が無駄になる）
    let mut inputs = Vec::new();
    for l in index.lines() {
        let line = Line::parse(l)?;
        let path = line.get_str("path").unwrap_or("");
        if (!all && line.get_str("scope") != Some("in")) || filter.is_some_and(|f| !path.contains(f)) {
            continue;
        }
        if without.iter().any(|w| path.contains(w)) {
            continue;
        }
        let file = root.join(path);
        fresh(&line, &file)?;
        inputs.push((line, file));
    }
    if inputs.is_empty() {
        return Err("測る入力がない（--filter・--without を確かめる）".into());
    }
    for (line, file) in inputs {
        let path = line.get_str("path").unwrap_or("");
        // 書体の爆弾は、自分の書体で測る
        let own = line.get_str("fonts").map(|f| root.join(f).to_string_lossy().into_owned());
        let r = run_child(&exe, &file, repeat, own.as_deref().unwrap_or(fonts), timeout.saturating_mul(repeat))?;
        let mut rl = Line::parse(&r).unwrap_or_else(|_| Line::new().str("error", r.as_str()));
        rl.fields.insert(0, ("path".into(), sumie_testkit::jsonl::Value::Str(path.into())));
        if let Some(f) = &own {
            rl = rl.str("fonts", f.as_str());
        }
        if rl.get_bool("timeout") == Some(true) {
            timeouts += 1;
        }
        if rl.get_str("error").is_some() {
            errors += 1;
        }
        if let (Some(p), Some(rn)) = (rl.get_int("parse_us"), rl.get_int("render_us")) {
            total_ms += (p + rn) as f64 / 1000.0;
        }
        eprintln!("{}", rl.to_json());
        lines.push_str(&rl.to_json());
        lines.push('\n');
        n += 1;
    }
    std::fs::write(&out, lines).map_err(|e| e.to_string())?;
    println!(
        "{n} 件（時間切れ {timeouts} 件・誤り {errors} 件）・描けた分の合計 {total_ms:.1} ms・CPU {} → {}",
        crate::corpus::cpu_name(),
        out.display()
    );
    Ok(())
}

/// 一覧に書いた中身のままか。`gen-heavy` の入力は、作り手が今作るものと同じかも見る。
fn fresh(line: &Line, file: &Path) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}：{e}", file.display()))?;
    if line.get_str("blake3").is_some_and(|b| *b != *blake3::hash(&bytes).to_hex()) {
        return Err(format!("{} が一覧（index.jsonl）と違う（作り直すか、一覧を作り直す）", file.display()));
    }
    if line.get_str("source") == Some("gen-heavy") && !crate::gen_heavy::is_current(line, &bytes, file)? {
        return Err(format!("{} か、その書体は、今の作り手の作るものと違う（gen-heavy で作り直す）", file.display()));
    }
    Ok(())
}

fn run_child(exe: &Path, file: &Path, repeat: u32, fonts: &str, timeout: Duration) -> Result<String, String> {
    let mut child = Command::new(exe)
        .arg("bench-one")
        .arg(file)
        .args(["--repeat", &repeat.to_string(), "--fonts", fonts])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    // 誤りの出力は、子が詰まらないように別のスレッドで読む
    let told = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut b = Vec::new();
            let _ = e.read_to_end(&mut b);
            String::from_utf8_lossy(&b)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        })
    });
    let start = Instant::now();
    loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            let mut s = String::new();
            if let Some(mut o) = child.stdout.take() {
                use std::io::Read;
                let _ = o.read_to_string(&mut s);
            }
            if !st.success() {
                let why = told.and_then(|t| t.join().ok()).unwrap_or_default();
                return Ok(Line::new().str("error", format!("子が終わった：{st}：{why}")).to_json());
            }
            return Ok(s.trim().to_string());
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Line::new().bool("timeout", true).int("timeout_s", timeout.as_secs()).to_json());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 子のプロセス：1 件を測って JSON の 1 行を出す。
pub fn one(args: &[String]) -> Result<(), String> {
    check_args(args, &["--repeat", "--fonts"], &[], 1)?;
    let file = PathBuf::from(args.first().ok_or("bench-one <file>")?);
    let repeat = num_arg::<u32>(args, "--repeat", 3)?.max(1);
    let fonts = Fonts::parse(arg(args, "--fonts").unwrap_or("system"))?;
    let svg = std::fs::read(&file).map_err(|e| e.to_string())?;
    // 文字を含むときだけフォントを読む（Kura もフォントの集まりは文字のある SVG で初めて作る）
    let has_text = crate::corpus::features(&svg).contains(&"text");
    let resvg = crate::gate_fonts::resvg_for(if has_text { &fonts } else { &Fonts::None })?;
    if has_text && matches!(fonts, Fonts::Dir(_)) && resvg.faces() == 0 {
        return Err("--fonts のフォルダに読める書体がない（文字を書体 0 で描いてしまう）".into());
    }
    let (mut best_parse, mut best_render) = (u128::MAX, u128::MAX);
    let mut size = (0, 0);
    let mut peak = 0u64;
    let mut last = None;
    for k in 0..repeat {
        let mut err = None;
        let info = allocation_counter::measure(|| {
            let t = Instant::now();
            let tree = match resvg.tree(&svg) {
                Ok(t) => t,
                Err(e) => {
                    err = Some(e);
                    return;
                }
            };
            let parse = t.elapsed().as_micros();
            size = Resvg::size(&tree);
            let t = Instant::now();
            let Some(mut pm) = tiny_skia::Pixmap::new(size.0.max(1), size.1.max(1)) else {
                err = Some(format!("画素の領域を作れない（{}×{}）", size.0, size.1));
                return;
            };
            resvg::render(&tree, tiny_skia::Transform::default(), &mut pm.as_mut());
            let render = t.elapsed().as_micros();
            best_parse = best_parse.min(parse);
            best_render = best_render.min(render);
            // 使った書体は、最後の回の木から読む（木をもう 1 度作ると、その分も `--timeout` に入る。途中の回の木は、次の回の前に捨てる）
            if k + 1 == repeat {
                last = Some(tree);
            }
        });
        if let Some(e) = err {
            println!("{}", Line::new().str("error", e).to_json());
            return Ok(());
        }
        if k == 0 {
            peak = info.bytes_max;
        }
    }
    let mut line = Line::new()
        .int("w", size.0)
        .int("h", size.1)
        .int("parse_us", best_parse as u64)
        .int("render_us", best_render as u64)
        .int("peak_bytes", peak)
        .bool("text", has_text)
        .int("faces", resvg.faces() as u64);
    if let Some(tree) = last.filter(|_| has_text) {
        let used: Vec<String> = crate::oracle::faces_used(&tree).into_iter().map(|(family, _)| family).collect();
        line = line.int("fonts_used", used.len() as u64).str("used", used[..used.len().min(8)].join("・"));
    }
    println!("{}", line.to_json());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 子が誤りで終わる・時間切れのときに、誤りの行・時間切れの行を返す。
    #[test]
    fn child_errors_and_timeouts_are_lines() {
        let dir = std::env::temp_dir().join(format!("sumie-bench-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            let _ = Command::new("chmod").arg("+x").arg(&p).status();
            p
        };
        let fail = script("fail.sh", "echo 書体がない >&2; exit 3");
        let r = run_child(&fail, Path::new("x.svg"), 1, "none", Duration::from_secs(60)).unwrap();
        assert!(Line::parse(&r).unwrap().get_str("error").is_some_and(|e| e.contains("3：書体がない")), "{r}");
        let slow = script("slow.sh", "sleep 5");
        let r = run_child(&slow, Path::new("x.svg"), 1, "none", Duration::from_millis(300)).unwrap();
        assert_eq!(Line::parse(&r).unwrap().get_bool("timeout"), Some(true), "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
