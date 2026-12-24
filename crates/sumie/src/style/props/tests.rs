#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

#[test]
fn table_is_sorted_and_lookup_works() {
    for table in [PROPS, TEXT_PROPS] {
        for w in table.windows(2) {
            assert!(
                w[0].name < w[1].name,
                "{:?} と {:?}",
                String::from_utf8_lossy(w[0].name),
                String::from_utf8_lossy(w[1].name)
            );
        }
    }
    // 文字だけに効く表の番号は、元の表のあとに続く（名前はどちらか一方だけにある）
    for (i, p) in PROPS.iter().chain(TEXT_PROPS).enumerate() {
        assert_eq!(lookup(p.name, false).map(usize::from), Some(i));
        assert_eq!(prop(i as u16).unwrap().name, p.name);
        assert!(p.name.len() <= NAME_MAX);
    }
    assert!(prop((PROPS.len() + TEXT_PROPS.len()) as u16).is_none());
    for name in VARIANT_LONGHANDS.iter().chain(&SYNTHESIS_LONGHANDS) {
        assert!(TEXT_PROPS.iter().any(|p| p.name == *name));
    }
    // Chrome が属性としては読まないもの（ADR-223 (9)）
    for name in [b"font-size-adjust".as_slice(), b"white-space", b"font-kerning", b"font-feature-settings"] {
        assert!(!prop(lookup(name, false).unwrap()).unwrap().attr);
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

/// Chrome の名前の表は名前の順で、sumie の読むプロパティと別名を、Chrome がなくした 4 つのほかは全部含む。
#[test]
fn chrome_names_cover_the_table() {
    assert!(NAMES.windows(2).all(|w| w[0] < w[1]));
    assert!(NAMES.iter().all(|n| n.len() <= NAME_MAX && chrome_knows(n)));
    let own = PROPS.iter().chain(TEXT_PROPS).map(|p| p.name).chain(ALIASES.iter().map(|a| a.0));
    assert!(own.filter(|n| !chrome_knows(n)).eq(CHROME_DROPPED));
}

/// fuzz/seeds/values の種の頭のバイト（表の番号）が、種の名前の狙うプロパティを指す（表に項を足すと番号がずれる。単位 B の
/// 5 回目のレビュー）。
#[test]
fn values_fuzz_seeds_point_at_their_properties() {
    let want = [
        ("aspect", "fill"),
        ("border", "border"),
        ("calc-dasharray", "stroke-dasharray"),
        ("calc-filter", "filter"),
        ("calc-font", "font"),
        ("calc-media", "fill"),
        ("calc-nested", "stroke-dasharray"),
        ("calc-origin", "transform-origin"),
        ("calc-paint", "fill"),
        ("calc-size", "width"),
        ("calc-size-sum", "width"),
        ("calc-transform", "transform"),
        ("calc-variations", "font-variation-settings"),
        ("color", "color"),
        ("d-css", "d"),
        ("dasharray", "stroke-dasharray"),
        ("fe-numbers", "filter"),
        ("filter", "filter"),
        ("filter-attr", "filter"),
        ("font", "font"),
        ("font-family", "font-family"),
        ("font-features", "font-feature-settings"),
        ("font-size-adjust", "font-size-adjust"),
        ("font-synthesis", "font-synthesis"),
        ("font-variant", "font-variant"),
        ("font-variations", "font-variation-settings"),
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
        ("text-decoration", "text-decoration"),
        ("text-shadow", "text-shadow"),
        ("text-spacing-trim", "text-spacing-trim"),
        ("text-transform", "text-transform"),
        ("text-wrap", "text-wrap"),
        ("transform-attr", "transform"),
        ("transform-css", "transform"),
        ("viewbox", "fill"),
        ("white-space", "white-space"),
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
    let attr =
        ["calc-origin", "fe-numbers", "filter-attr", "font-variant", "origin", "text-decoration", "transform-attr"];
    for (file, name) in want {
        let data = std::fs::read(dir.join(file)).unwrap();
        let low = usize::from(data[0] & 0x7F);
        let index = if low == 0x7F { 0x7F + usize::from(data[1]) } else { low };
        assert_eq!(prop(index as u16).unwrap().name, name.as_bytes(), "{file}");
        assert_eq!(data[0] & 0x80 != 0, attr.contains(&file), "{file} の属性の印");
    }
}
