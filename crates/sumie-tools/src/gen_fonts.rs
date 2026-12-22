//! `gen-fonts`：AAT の試験の書体（`tests/fonts/aat/`）を作る（architecture.md §10）。
//!
//! 作るのは `tests/fonts/aat/gen_fonts.py`（fontTools 4.69.1）。元の書体は `tests/fonts/resvg/NotoSans-Regular.ttf`。fontTools は git の外の
//! 仮想環境にあるもの（既定は `local/fonttools-4.69.1/venv/bin/python`。`--python <道>` で替える）を使う。台本が、fontTools の版と元の書体の
//! SHA-256 を確かめる。
//!
//! - `gen-fonts`：作って `tests/fonts/aat/` に書き、一覧に書く大きさと SHA-256 を出す
//! - `gen-fonts --check`：作り直したものが、置いてあるファイルとバイト単位で同じか

use std::path::PathBuf;
use std::process::Command;

use crate::corpus::{arg, check_args, workspace_root};

const DIR: &str = "tests/fonts/aat";

pub fn run(args: &[String]) -> Result<(), String> {
    check_args(args, &["--python"], &["--check"], 0)?;
    let root = workspace_root();
    let python =
        arg(args, "--python").map_or_else(|| root.join("local/fonttools-4.69.1/venv/bin/python"), PathBuf::from);
    let made = tempfile_dir()?;
    let result = make(&root, &python, &made, args.iter().any(|a| a == "--check"));
    let _ = std::fs::remove_dir_all(&made);
    result
}

/// このプロセスだけの、空のフォルダ。
fn tempfile_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("sumie-gen-fonts-{}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|e| format!("{} を作れない：{e}", dir.display()))?;
    Ok(dir)
}

fn make(root: &std::path::Path, python: &std::path::Path, made: &std::path::Path, check: bool) -> Result<(), String> {
    let out = Command::new(python)
        .arg("-I")
        .arg(root.join(DIR).join("gen_fonts.py"))
        .arg(root.join("tests/fonts/resvg/NotoSans-Regular.ttf"))
        .arg(made)
        .output()
        .map_err(|e| format!("{} を動かせない：{e}", python.display()))?;
    if !out.status.success() {
        return Err(format!("gen_fonts.py が失敗した：{}", String::from_utf8_lossy(&out.stderr)));
    }
    let list = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut different = Vec::new();
    for line in list.lines() {
        let mut row = line.split('\t');
        let (Some(name), Some(size), Some(sha)) = (row.next(), row.next(), row.next()) else {
            return Err(format!("台本の出力が読めない：{line}"));
        };
        let new = std::fs::read(made.join(name)).map_err(|e| format!("{name}：{e}"))?;
        let place = root.join(DIR).join(name);
        if !check {
            std::fs::write(&place, new).map_err(|e| format!("{}：{e}", place.display()))?;
        } else if std::fs::read(&place).ok().as_deref() != Some(&new[..]) {
            different.push(name.to_owned());
        }
        println!("{name}：{size} バイト・SHA-256 {sha}");
    }
    if list.lines().count() == 0 {
        return Err("台本が何も作らなかった".into());
    }
    if different.is_empty() {
        Ok(())
    } else {
        Err(format!("作り直したものと違う：{}", different.join("・")))
    }
}
