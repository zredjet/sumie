//! 試験用のフォント（`tests/fonts/`）を集まりにする試験。値を照らすのは、読む単位（F・G・O・K・V）の試験。

#![allow(clippy::unwrap_used, clippy::panic, clippy::disallowed_macros, clippy::disallowed_methods)]

use std::sync::Arc;

use sumie::fuzzing::{Check, font_sfnt};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never};

/// `tests/fonts/resvg/` の書体（名前の順）。
fn resvg_fonts() -> Vec<(String, FontSource)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg");
    let mut names: Vec<String> =
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.retain(|n| n.ends_with(".ttf") || n.ends_with(".otf"));
    names.sort();
    let load = |(k, n): (u8, String)| {
        let data = std::fs::read(format!("{dir}/{n}")).unwrap();
        (n, FontSource { key: FontKey([k; 32]), data: Arc::new(data) })
    };
    (0u8..).zip(names).map(load).collect()
}

/// どれも 1 書体として登録でき、飛ばすものがない。順は渡した順。
#[test]
fn every_font_registers() {
    let (names, sources): (Vec<_>, Vec<_>) = resvg_fonts().into_iter().unzip();
    assert_eq!(names.len(), 18, "{names:?}");
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    assert_eq!(set.report().skipped().len(), 0);
    let faces: Vec<_> = set.faces().iter().map(|f| (f.key, f.index)).collect();
    let want: Vec<_> = sources.iter().map(|s| (s.key, 0)).collect();
    assert_eq!(faces, want);
}

/// 基本の表と可変の差分の置き場の決まり（ファズの対象と同じ確かめ）。置き場を持つのは、可変の RobotoFlex
/// だけ（HVAR・MVAR・GDEF の 3 つ）。
#[test]
fn every_font_keeps_the_rules() {
    for (name, source) in resvg_fonts() {
        let out = font_sfnt(&source);
        assert_eq!((out.check, out.faces), (Check::Ok, 1), "{name}");
        assert_eq!(out.stores, if name.starts_with("RobotoFlex") { 3 } else { 0 }, "{name}");
    }
}
