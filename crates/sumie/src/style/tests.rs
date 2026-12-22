//! 読みの設定の試験。
#![allow(clippy::disallowed_macros)]

use super::*;

/// 総称の書体の既定（版に入る定数。determinism.md §8.1）：usvg の既定と同じ名前 1 つずつで、`system-ui` は空。
#[test]
fn default_generic_families() {
    let g = StyleDefaults::USVG.generic;
    assert_eq!(g, GenericFamilies::USVG);
    let all = [g.serif, g.sans_serif, g.cursive, g.fantasy, g.monospace, g.system_ui];
    let want: [&[&str]; 6] = [&["Times New Roman"], &["Arial"], &["Comic Sans MS"], &["Impact"], &["Courier New"], &[]];
    assert_eq!(all, want);
}
