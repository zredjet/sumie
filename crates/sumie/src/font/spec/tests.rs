//! 書体の指定の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::cancel::Never;
use crate::error::Stage;

/// 名前の並びは、終わりの位置で切り出す（空の名前も 1 つ。並びの外と、壊れた位置は `None`）。
#[test]
fn families_are_cut_by_their_ends() {
    let f = Families { names: "Arial細明朝".as_bytes(), ends: &[5, 5, 14] };
    assert_eq!(f.get(0), Some(&b"Arial"[..]));
    assert_eq!(f.get(1), Some(&b""[..]));
    assert_eq!(f.get(2), Some("細明朝".as_bytes()));
    assert_eq!((f.get(3), f.get(usize::MAX)), (None, None));
    let broken = Families { names: b"abc", ends: &[2, 1, 9] };
    assert_eq!((broken.get(0), broken.get(1), broken.get(2)), (Some(&b"ab"[..]), None, None));
    assert_eq!(Families { names: b"", ends: &[] }.get(0), None);
}

fn lang(tag: &str) -> Option<CjkLang> {
    cjk_lang(&Budget::new(Stage::Build, u64::MAX, 0, &Never), tag.as_bytes()).unwrap()
}

/// Chrome で測った札 225 と、文字体系の札 210 が全部合う（表は単位 A の測りの写し）。
#[test]
fn language_tags_match_chrome() {
    let mut n = 0;
    for line in include_str!("languages.tsv").lines().filter(|l| !l.starts_with('#')) {
        let (tag, want) = line.split_once('\t').unwrap();
        let want = match want {
            "-" => None,
            "ja" => Some(CjkLang::Japanese),
            "hans" => Some(CjkLang::Simplified),
            "hant" => Some(CjkLang::Traditional),
            "ko" => Some(CjkLang::Korean),
            w => panic!("{w}"),
        };
        assert_eq!(lang(tag), want, "{tag:?}");
        n += 1;
    }
    assert_eq!(n, 435);
}

/// 札の端の形（空の部分・空白・順の違い）も、Chrome で測った答えのとおり。
#[test]
fn odd_language_tags() {
    use CjkLang::{Japanese, Korean, Simplified, Traditional};
    for (tag, want) in [
        ("zh--TW", Some(Simplified)),
        ("zh-", Some(Simplified)),
        ("zh_", Some(Simplified)),
        ("-zh", None),
        ("zh-TW-", Some(Traditional)),
        ("zh- TW", Some(Simplified)),
        (" zh", None),
        ("zh-Hant-", Some(Traditional)),
        ("zh-Hans--Hant", Some(Traditional)),
        ("ja-", Some(Japanese)),
        ("zh-tw-hans", Some(Simplified)),
        ("zh-CN-TW", Some(Simplified)),
        ("zh-Hanb-TW", Some(Simplified)),
        ("zh-HKG", Some(Simplified)),
        ("fr-Jpan", Some(Japanese)),
        ("x-Hant", Some(Traditional)),
        ("Hant", None),
        ("i-hak", None),
        ("ja-Hani", None),
        ("ko-Kore", Some(Korean)),
        ("zh-hanb-hant-latn-zyyy", None),
        ("", None),
    ] {
        assert_eq!(lang(tag), want, "{tag:?}");
    }
}

/// 当てない文字体系の札の表は、小さい順で重ならない。
#[test]
fn other_scripts_are_sorted() {
    assert!(OTHER_SCRIPTS.windows(2).all(|w| w[0] < w[1]));
}

/// 長い札も、長さに比例する手間を塊ごとに払い、途中で止まる。
#[test]
fn long_language_tags_are_paid_in_chunks() {
    for (len, tail) in [(1usize << 20, "-Hant"), (TAG_CHUNK - 5, "-Hant"), (0, "zh-Hant")] {
        let tag = "a".repeat(len) + tail;
        let b = Budget::new(Stage::Build, u64::MAX, 0, &Never);
        assert_eq!(cjk_lang(&b, tag.as_bytes()).unwrap(), Some(CjkLang::Traditional));
        assert_eq!(b.work(), tag.len() as u64 * cost::LANG_BYTE + cost::LANG_TAG);
        assert!(b.max_spend() < CANCEL_INTERVAL);
        let short = Budget::new(Stage::Build, b.work() - 1, 0, &Never);
        assert!(cjk_lang(&short, tag.as_bytes()).is_err());
    }
}
