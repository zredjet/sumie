#![allow(clippy::disallowed_macros, clippy::disallowed_methods)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::style::{GenericFamilies, ParseOptions};

fn names(d: &FontDefaults, which: FontList) -> Vec<String> {
    let (names, ends) = d.list(which);
    let mut from = 0;
    ends.iter()
        .map(|&to| {
            let name = names.get(from..to as usize).unwrap();
            from = to as usize;
            String::from_utf8(name.to_vec()).unwrap()
        })
        .collect()
}

const STYLE: StyleDefaults<'static> = StyleDefaults {
    font_family: "ヒラギノ角ゴシック",
    generic: GenericFamilies { serif: &["Times", "Hiragino Mincho ProN"], cursive: &[], ..GenericFamilies::USVG },
    fallback: &["", "A"],
    fallback_ja: &["J1", "J2", "J3"],
    fallback_zh_hant: &["H"],
    fallback_ko: &["K"],
    ..StyleDefaults::USVG
};

#[test]
fn copies_every_list_in_order() {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let d = FontDefaults::copy_of(&STYLE, &budget).unwrap();
    let all = [
        (FontList::Usual, &["ヒラギノ角ゴシック"][..]),
        (FontList::Serif, &["Times", "Hiragino Mincho ProN"]),
        (FontList::SansSerif, &["Arial"]),
        (FontList::Cursive, &[]),
        (FontList::Fantasy, &["Impact"]),
        (FontList::Monospace, &["Courier New"]),
        (FontList::SystemUi, &[]),
        (FontList::Math, &[]),
        (FontList::Fallback, &["", "A"]),
        (FontList::FallbackJa, &["J1", "J2", "J3"]),
        (FontList::FallbackZhHans, &[]),
        (FontList::FallbackZhHant, &["H"]),
        (FontList::FallbackKo, &["K"]),
    ];
    assert_eq!(all.len(), LISTS);
    for (which, want) in all {
        assert_eq!(names(&d, which), want, "{which:?}");
    }
    // 持つ量は、数えた分のちょうど
    let bytes: usize = all.iter().flat_map(|(_, l)| l.iter()).map(|n| n.len() + 4).sum();
    assert_eq!(d.bytes(), (bytes + LISTS * 8) as u64);
    assert!(all.iter().all(|&(which, _)| names(&FontDefaults::EMPTY, which).is_empty()));
}

/// 写すのは文字のある文書だけ：文字のない文書の見積もりは、書体の名前がいくらあっても変わらない。
#[test]
fn only_documents_with_text_keep_the_names() {
    let opts = ParseOptions { style: STYLE, ..ParseOptions::DEFAULT };
    let svg = |body: &str| format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\">{body}</svg>");
    let of = |body: &str, opts: &ParseOptions<'_>| {
        let svg = svg(body);
        let e = crate::estimate_parse(svg.as_bytes(), opts, &Never).unwrap();
        let d = crate::parse(svg.as_bytes(), opts, &Never).unwrap();
        assert_eq!(d.held_bytes(), e.result_bytes, "{body}");
        (e, d.fonts.bytes())
    };
    let (plain, none) = of("<rect/>", &opts);
    assert_eq!((plain, none), of("<rect/>", &ParseOptions::DEFAULT));
    assert_eq!(none, 0);
    let ((_, long), (_, short)) = (of("<text>a</text>", &opts), of("<text>a</text>", &ParseOptions::DEFAULT));
    assert!(long > short && short > 0);
}
