//! 文字の関門に渡す書体（m5-plan.md §5.1）：同じ書体・同じ総称の割り当て・同じ「指定がないときの書体」を、sumie・resvg・
//! Chrome の 3 つに渡す。
//!
//! - 試験の書体（`--fonts <フォルダ>`。集まり X1）：フォルダの書体だけを使い、Chrome へは処理命令で注ぎ込む
//!   （[`crate::inject`]）。どの書体にもない字は、Chrome だけがシステムの書体で描く（既知の差）
//! - システムの書体（`--fonts system`。集まり X2）：Kura と同じフォルダと順と総称の割り当て。Chrome へは
//!   `antialiased`（字の太らせを切る。A8）と、総称と既定の書体だけを注ぎ込む
//!
//! 渡したもの（書体のバイト列と順・割り当て・注ぎ込む CSS）から印（[`GateFonts::mark`]）を作り、報告と写しの鍵に入れる：書体が
//! 1 つでも違えば、前の回の絵も合否も使わない。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::image::Rgba;
use crate::inject::{Inject, Shot, faces_from};
use crate::oracle::{Chrome, FontFile, Fonts, KURA_GENERIC, Resvg, font_files};

/// 試験の書体の総称の割り当て（resvg の試験の書体から選んだもの）。
const TEST_GENERIC: [(&str, &str); 5] = [
    ("serif", "Noto Serif"),
    ("sans-serif", "Noto Sans"),
    ("cursive", "Yellowtail"),
    ("fantasy", "Sedgwick Ave Display"),
    ("monospace", "Noto Mono"),
];

/// 関門に渡す書体。
pub struct GateFonts {
    /// 報告と写しの鍵に入れる印
    pub mark: String,
    /// 要約の頭に書く説明（書体の数・OS の版・印）
    pub about: String,
    pub resvg: Resvg,
    inject: Inject,
}

impl GateFonts {
    /// `--fonts` の値から（`none` は何も渡さない今までの関門）。
    pub fn parse(s: &str) -> Result<Option<GateFonts>, String> {
        match Fonts::parse(s)? {
            Fonts::None => Ok(None),
            fonts => GateFonts::load(&fonts).map(Some),
        }
    }

    fn load(fonts: &Fonts) -> Result<GateFonts, String> {
        let system = matches!(fonts, Fonts::System);
        let generic = if system { KURA_GENERIC } else { TEST_GENERIC };
        let files = read_files(&fonts.dirs())?;
        if files.is_empty() {
            return Err("--fonts：書体がない".into());
        }
        let default_family = generic[0].1.to_string();
        let generics = generic.iter().map(|(g, f)| (g.to_string(), f.to_string())).collect();
        let faces = if system { Vec::new() } else { faces_from(&files)? };
        if let Some((g, f)) = generic.iter().find(|(_, f)| !system && !faces.iter().any(|x| x.family == *f)) {
            return Err(format!("--fonts：{g} に当てる書体 {f} がフォルダにない"));
        }
        let inject = Inject {
            faces,
            system: Vec::new(),
            antialiased: true,
            generics,
            default_family: Some(default_family.clone()),
        };
        let mark = mark(&files, &inject);
        let what = if system {
            format!("システムの書体（macOS {}）", os_version())
        } else {
            "試験の書体".to_string()
        };
        let about = format!("{what} {} ファイル・既定の書体 {default_family}・印 {mark}", files.len());
        let resvg = Resvg::with_fonts(files.iter().map(|(_, b)| b.clone()), &generic, &default_family);
        Ok(GateFonts { mark, about, resvg, inject })
    }

    /// Chrome で撮る。文字のある文書だけに注ぎ込む（ほかは、書体を渡さない関門と同じ撮り方）。
    pub fn shoot(
        &self,
        chrome: &Chrome,
        svg: &[u8],
        (w, h): (u32, u32),
        css: (f32, f32),
        work: &Path,
    ) -> Result<(Rgba, u32), String> {
        let inject = self.inject.only_named_in(svg);
        let shot = Shot { svg: inject.apply(svg)?, px: (w, h), css };
        let (mut out, attempts) = chrome.render_injected(&[shot], &inject, work)?;
        Ok((out.pop().ok_or("絵がない")?, attempts))
    }
}

/// 書体のファイル（道と中身。Kura と同じ順）。
fn read_files(dirs: &[PathBuf]) -> Result<Vec<FontFile>, String> {
    font_files(dirs)
        .into_iter()
        .map(|p| std::fs::read(&p).map(|b| (p.clone(), Arc::new(b))).map_err(|e| format!("{}：{e}", p.display())))
        .collect()
}

/// 印：書体のバイト列と順・注ぎ込む中身と割り当て。置き場所（道）は入れない。
fn mark(files: &[FontFile], inject: &Inject) -> String {
    let mut h = blake3::Hasher::new();
    for (_, b) in files {
        h.update(blake3::hash(b).as_bytes());
    }
    h.update(inject.mark().as_bytes());
    h.finalize().to_hex()[..16].to_string()
}

/// macOS の版（わからなければ `不明`）。
fn os_version() -> String {
    let get = |k: &str| {
        let out = std::process::Command::new("/usr/bin/sw_vers").arg(k).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    match (get("-productVersion"), get("-buildVersion")) {
        (Some(v), Some(b)) => format!("{v}・{b}"),
        _ => "不明".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_follows_the_bytes_and_the_settings() {
        let file = |p: &str, b: &[u8]| (PathBuf::from(p), Arc::new(b.to_vec()));
        let inject = Inject { antialiased: true, ..Inject::default() };
        let base = mark(&[file("a", b"1"), file("b", b"2")], &inject);
        assert_eq!(base, mark(&[file("x", b"1"), file("y", b"2")], &inject), "置き場所には依らない");
        assert_ne!(base, mark(&[file("a", b"2"), file("b", b"1")], &inject), "順に依る");
        assert_ne!(base, mark(&[file("a", b"12"), file("b", b"")], &inject));
        let serif = Inject { default_family: Some("Times".into()), ..inject.clone() };
        assert_ne!(base, mark(&[file("a", b"1"), file("b", b"2")], &serif), "既定の書体に依る");
    }

    /// 総称・指定なし・名指し・文書の `<style>` のどれでも、resvg と Chrome が同じ書体で描く（違う書体なら墨の大半が違う）。
    #[test]
    #[ignore = "Chrome と tests/fonts/ が要る"]
    fn resvg_and_chrome_use_the_same_fonts() {
        let dir = crate::corpus::workspace_root().join("tests/fonts/resvg");
        let fonts = GateFonts::parse(&dir.display().to_string()).unwrap().unwrap();
        let chrome = Chrome::find().unwrap();
        let work = std::env::temp_dir().join(format!("sumie-gate-fonts-{}", std::process::id()));
        let text = "x=\"10\" y=\"70\" font-size=\"60\"";
        for (root, style, attrs) in [
            ("", "", ""),
            ("", "", "font-family=\"serif\""),
            ("", "", "font-family=\"monospace\""),
            ("", "", "font-family=\"Nothing, cursive\""),
            ("", "", "font-family=\"Noto Sans\" font-weight=\"900\""),
            ("font-family=\"sans-serif\"", "", ""),
            ("", "<style>svg{font-family:fantasy}</style>", ""),
            ("style=\"font-family:'Source Sans Pro'\"", "", ""),
        ] {
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"400\" height=\"100\" {root}>{style}<text {text} {attrs}>Hag5 Rxe</text></svg>"
            );
            let a = fonts.resvg.render(svg.as_bytes(), 1.0).unwrap().img;
            let (b, _) = fonts.shoot(&chrome, svg.as_bytes(), (400, 100), (400.0, 100.0), &work).unwrap();
            let ink = a.px.chunks(4).filter(|p| p[3] > 0).count();
            let far = a.px.chunks(4).zip(b.px.chunks(4)).filter(|(p, q)| p[3].abs_diff(q[3]) > 128).count();
            assert!(ink > 1000 && far * 50 < ink, "{root}{style}{attrs}：墨 {ink}・違い {far}");
        }
        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn no_fonts_means_the_old_gate() {
        assert!(GateFonts::parse("none").unwrap().is_none());
        assert!(GateFonts::parse("/nonexistent").is_err());
    }
}
