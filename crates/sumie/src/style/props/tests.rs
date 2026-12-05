#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

#[test]
fn table_is_sorted_and_lookup_works() {
    for w in PROPS.windows(2) {
        assert!(
            w[0].name < w[1].name,
            "{:?} と {:?}",
            String::from_utf8_lossy(w[0].name),
            String::from_utf8_lossy(w[1].name)
        );
    }
    let fill = lookup(b"fill", false).unwrap();
    assert_eq!(prop(fill).unwrap().name, b"fill");
    assert_eq!(lookup(b"FILL", true), Some(fill));
    assert_eq!(lookup(b"FILL", false), None);
    assert_eq!(lookup(b"bogus", true), None);
    assert!(prop(lookup(b"stroke", false).unwrap()).unwrap().inherited);
    assert!(!prop(lookup(b"opacity", false).unwrap()).unwrap().inherited);
    assert!(!prop(lookup(b"mix-blend-mode", false).unwrap()).unwrap().attr);
}

/// fuzz/seeds/values の種の頭のバイト（表の番号）が、種の名前の狙うプロパティを指す（表に項を足すと番号がずれる。単位 B の
/// 5 回目のレビュー）。
#[test]
fn values_fuzz_seeds_point_at_their_properties() {
    let want = [
        ("aspect", "fill"),
        ("border", "border"),
        ("calc-size", "width"),
        ("color", "color"),
        ("d-css", "d"),
        ("dasharray", "stroke-dasharray"),
        ("fe-numbers", "filter"),
        ("filter", "filter"),
        ("filter-attr", "filter"),
        ("font", "font"),
        ("font-family", "font-family"),
        ("mask", "mask"),
        ("media", "fill"),
        ("numbers", "stroke-width"),
        ("offset", "offset"),
        ("offset-anchor", "offset"),
        ("origin", "transform-origin"),
        ("paint", "fill"),
        ("selector", "fill"),
        ("supports", "fill"),
        ("supports-unknown", "fill"),
        ("supports-unread", "fill"),
        ("transform-attr", "transform"),
        ("transform-css", "transform"),
        ("viewbox", "fill"),
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/values");
    // 隠しファイル（.DS_Store など）は種でない
    let seeds = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .count();
    assert_eq!(seeds, want.len(), "種と表の名前を合わせる");
    // 属性の書き方（頭のバイトの上の 1 ビット）で読む種
    let attr = ["fe-numbers", "filter-attr", "origin", "transform-attr"];
    for (file, name) in want {
        let data = std::fs::read(dir.join(file)).unwrap();
        let low = usize::from(data[0] & 0x7F);
        let index = if low == 0x7F { 0x7F + usize::from(data[1]) } else { low };
        assert_eq!(PROPS[index].name, name.as_bytes(), "{file}");
        assert_eq!(data[0] & 0x80 != 0, attr.contains(&file), "{file} の属性の印");
    }
}
