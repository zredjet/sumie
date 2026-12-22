//! 読みの設定の試験。
#![allow(clippy::disallowed_macros)]

use super::*;

/// 代わりの書体の並びの既定は、いつもの並びも言語ごとの 4 本も空（渡さなければ、言語で絵が変わらない）。
#[test]
fn default_fallbacks_are_empty() {
    let s = StyleDefaults::USVG;
    let all = [s.fallback, s.fallback_ja, s.fallback_zh_hans, s.fallback_zh_hant, s.fallback_ko];
    assert!(all.iter().all(|f| f.is_empty()));
}

/// 総称の書体の既定（版に入る定数。determinism.md §8.1）：usvg の既定と同じ名前 1 つずつで、`system-ui` と `math` は空。
#[test]
fn default_generic_families() {
    let g = StyleDefaults::USVG.generic;
    assert_eq!(g, GenericFamilies::USVG);
    let all = [g.serif, g.sans_serif, g.cursive, g.fantasy, g.monospace, g.system_ui, g.math];
    let want: [&[&str]; 7] =
        [&["Times New Roman"], &["Arial"], &["Comic Sans MS"], &["Impact"], &["Courier New"], &[], &[]];
    assert_eq!(all, want);
}
