//! 値の組の中身の番号の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::font::fallback::Fallbacks;
use crate::font::select::FamilyNames;
use crate::font::set::FontSet;
use crate::font::sfnt::Tag;
use crate::font::spec::AxisValue;
use crate::text::input::*;
use crate::text::tests::{budget, font_set, plain_style as plain};

/// 番号を付けて、`f` に渡す。
fn with<T>(set: &FontSet, f: impl FnOnce(&Budget<'_>, &mut FontSelector<'_, '_>, &mut StyleBook<'_>) -> T) -> T {
    let b = budget();
    let none = FamilyNames::new(&b);
    let mut selector =
        FontSelector::new(&b, set, Fallbacks { usual: none.families(), by_language: [none.families(); 4] });
    let mut book = StyleBook::new(&b);
    f(&b, &mut selector, &mut book)
}

/// 値の組の番号 2 つの中身が同じか。
fn compare(input: &TextInput<'_>) -> impl Fn(usize, usize) -> bool {
    let numbers: Vec<_> = with(&font_set(&[]), |_, selector, book| {
        input.styles.iter().map(|s| book.numbers(input, selector, s).unwrap()).collect()
    });
    let styles = input.styles.to_vec();
    move |a, b| numbers[a].alike(&styles[a], &numbers[b], &styles[b])
}

fn range(from: u32, to: u32) -> TextRange {
    TextRange { from, to }
}

/// 値の組は中身で比べる：番号と置き場の範囲が違っても、中身が同じなら同じ。
#[test]
fn styles_are_compared_by_content() {
    let axis = |value| AxisValue { axis: Tag(*b"wght"), pad: [0; 4], value };
    let feature = |value| FeatureValue { tag: Tag(*b"liga"), value };
    let first = TextStyle {
        names: range(0, 9),
        name_ends: range(0, 2),
        lang: range(0, 2),
        axes: range(0, 1),
        features: range(0, 1),
        ..plain()
    };
    let copy = TextStyle {
        names: range(9, 18),
        name_ends: range(2, 4),
        lang: range(2, 4),
        axes: range(1, 2),
        features: range(1, 2),
        ..plain()
    };
    let styles = [
        first,
        copy,
        TextStyle { names: range(18, 27), ..copy },
        TextStyle { name_ends: range(4, 6), ..copy },
        TextStyle { lang: range(4, 6), ..copy },
        TextStyle { lang: range(0, 0), ..copy },
        TextStyle { axes: range(2, 3), ..copy },
        TextStyle { features: range(2, 3), ..copy },
        TextStyle { features: range(0, 3), ..copy },
    ];
    let input = TextInput {
        chars: &[],
        styles: &styles,
        names: b"TimesTimeTimesTimeTimesTimf",
        name_ends: &[5, 9, 5, 9, 4, 9],
        langs: b"jajaen",
        axes: &[axis(400.0), axis(400.0), axis(401.0)],
        features: &[feature(1), feature(1), feature(0)],
        directed: false,
    };
    let alike = compare(&input);
    assert!(alike(0, 0) && alike(0, 1) && alike(1, 0));
    for other in 2..styles.len() {
        assert!(!alike(0, other) && !alike(other, 1), "{other}");
    }
}

/// 軸と feature は計算した値で比べる：順は見ず、同じ名前は後のもの。軸の値は f32 に丸め、負の 0 は 0 と同じ（どれも Chrome 159 の実測）。
#[test]
fn settings_are_compared_as_computed() {
    let (a, b) = (Tag(*b"slnt"), Tag(*b"wght"));
    let axis = |axis, value| AxisValue { axis, pad: [0; 4], value };
    let feature = |tag, value| FeatureValue { tag, value };
    type Set<'a> = &'a [(Tag, f64)];
    let sets: [(Set<'_>, Set<'_>, bool); 9] = [
        (&[(a, 1.0), (b, 400.0)], &[(b, 400.0), (a, 1.0)], true),
        (&[(b, 400.0), (b, 500.0)], &[(b, 500.0)], true),
        (&[(b, 500.0), (b, 400.0)], &[(b, 500.0)], false),
        (&[(b, 1.0), (a, 0.0), (b, 2.0)], &[(a, 0.0), (b, 2.0)], true),
        (&[(a, 0.0)], &[(a, -0.0)], true),
        (&[(a, 0.1)], &[(a, 0.1 + 1e-12)], true),
        (&[(a, 0.1)], &[(a, 0.1 + 1e-7)], false),
        (&[(a, 1.0)], &[(b, 1.0)], false),
        (&[(a, 0.0)], &[], false),
    ];
    for (x, y, want) in sets {
        let all = || x.iter().chain(y).copied();
        let axes: Vec<_> = all().map(|(t, v)| axis(t, v)).collect();
        let features: Vec<_> = all().map(|(t, v)| feature(t, v as u32)).collect();
        let (n, end) = (u32::try_from(x.len()).unwrap(), u32::try_from(axes.len()).unwrap());
        let styles = [(0, n), (n, end)];
        let input = TextInput {
            chars: &[],
            styles: &styles.map(|(from, to)| TextStyle { axes: range(from, to), ..plain() }),
            names: b"",
            name_ends: &[],
            langs: b"",
            axes: &axes,
            features: &features,
            directed: false,
        };
        assert_eq!(compare(&input)(0, 1), want, "軸 {x:?} {y:?}");
        if all().all(|(_, v)| v.fract() == 0.0) {
            let styles = styles.map(|(from, to)| TextStyle { features: range(from, to), ..plain() });
            assert_eq!(compare(&TextInput { styles: &styles, ..input })(0, 1), want, "feature {x:?} {y:?}");
        }
    }
}

/// 決まった欄は、どれが違っても別の組（Chrome 159 で境が切れると測ったもの）。
#[test]
fn every_field_separates() {
    let variations: &[fn(&mut TextStyle)] = &[
        |s| s.weight = 401.0,
        |s| s.stretch = 75.0,
        |s| s.angle = 5.0,
        |s| s.size = 16.5,
        |s| s.letter_spacing = 5.0,
        |s| s.word_spacing = 5.0,
        |s| s.adjust = 0.4,
        |s| s.variants = variants::TABULAR_NUMS,
        |s| s.posture = Posture::Italic,
        |s| s.kerning = Kerning::Normal,
        |s| s.caps = CapsVariant::SmallCaps,
        |s| s.rendering = TextRendering::GeometricPrecision,
        |s| s.trim = SpacingTrim::SpaceAll,
        |s| s.adjust_metric = AdjustMetric::ExHeight,
        |s| s.adjust_from_font = true,
        |s| s.optical = false,
        |s| s.synth_weight = false,
        |s| s.synth_style = false,
        |s| s.synth_caps = false,
    ];
    let mut styles = vec![plain()];
    for change in variations {
        let mut s = plain();
        change(&mut s);
        styles.push(s);
    }
    // 負の 0 は 0 と同じ。f32 に丸めて同じ値も同じ
    styles.push(TextStyle { letter_spacing: -0.0, weight: plain().weight + 1e-9, ..plain() });
    let input = TextInput {
        chars: &[],
        styles: &styles,
        names: b"",
        name_ends: &[],
        langs: b"",
        axes: &[],
        features: &[],
        directed: false,
    };
    let (alike, last) = (compare(&input), styles.len() - 1);
    for no in 1..last {
        assert!(!alike(0, no), "{no}");
    }
    assert!(alike(0, last));
}

/// 言語の札は、大文字と小文字だけの違いなら同じ（Chrome 159：`en` と `EN` の境では続けて組み、`en-US` と `en_US` の境では切れる）。
#[test]
fn language_case_is_ignored() {
    let styles = [(0, 5), (5, 10), (10, 15), (10, 12)].map(|(a, b)| TextStyle { lang: range(a, b), ..plain() });
    let langs = b"en-USEN-uSen_US";
    let input = TextInput {
        chars: &[],
        styles: &styles,
        names: b"",
        name_ends: &[],
        langs,
        axes: &[],
        features: &[],
        directed: false,
    };
    let alike = compare(&input);
    assert!(alike(0, 1) && !alike(0, 2) && !alike(1, 2) && !alike(0, 3));
}

/// 言語の札から決まるものは、直に読んだものと同じ。
#[test]
fn language_rows_are_what_the_tag_says() {
    let tags = ["", "ja", "ja-JP", "zh-Hant-TW", "zh", "ko", "en", "ro-MD", "i-navajo", "x-abc"];
    let mut langs = vec![];
    let styles = tags.map(|t| {
        let from = u32::try_from(langs.len()).unwrap();
        langs.extend(t.bytes());
        TextStyle { lang: range(from, u32::try_from(langs.len()).unwrap()), ..plain() }
    });
    let input = TextInput {
        chars: &[],
        styles: &styles,
        names: b"",
        name_ends: &[],
        langs: &langs,
        axes: &[],
        features: &[],
        directed: false,
    };
    with(&font_set(&[]), |b, selector, book| {
        for (s, t) in styles.iter().zip(tags) {
            for _ in 0..2 {
                let n = book.numbers(&input, selector, s).unwrap();
                let t = t.as_bytes();
                assert_eq!((n.tags, n.fallback), (font_langs(b, t).unwrap(), cjk_lang(b, t).unwrap()), "{t:?}");
            }
        }
    });
}

/// 計算した値の形にするとき、同じ名前が続く並びでも、1 組ごとに払う（中止を見ずに長くなめない）。
#[test]
fn repeated_names_are_paid_for() {
    let work = |same: bool, n: u32| {
        let b = budget();
        let mut all: MVec<'_, Setting> = MVec::new(&b);
        for k in 0..n {
            all.push(Setting { name: if same { 7 } else { k }, value: k }).unwrap();
        }
        let before = b.work();
        let out = settle(&b, &mut all).unwrap();
        assert_eq!(out.as_slice().len(), if same { 2 } else { 2 * n as usize });
        let sorted = b.work();
        stable_sort(&b, all.as_mut_slice(), |a, b| a.name < b.name).unwrap();
        // 並べ替えの分を引いた残り
        (sorted - before) - (b.work() - sorted)
    };
    for n in [1_000, 100_000] {
        assert!(work(true, n) >= u64::from(n) * cost::OP_STEP, "{n}：{}", work(true, n));
        assert!(work(false, n) > work(true, n));
    }
}

/// 長い置き場は、範囲ごとに 1 度だけ、塊ごとに払って読む。2 度目からは、長さに依らない。
#[test]
fn long_pools_are_read_once() {
    let n = 1 << 20;
    let names = vec![b'a'; n];
    let langs = vec![b'b'; n];
    let axes = vec![AxisValue { axis: Tag(*b"wght"), pad: [0; 4], value: 1.0 }; n / 16];
    let features = vec![FeatureValue { tag: Tag(*b"liga"), value: 1 }; n / 8];
    let at = |n: usize| u32::try_from(n).unwrap();
    let style = TextStyle {
        names: range(0, at(n)),
        name_ends: range(0, 1),
        lang: range(0, at(n)),
        axes: range(0, at(axes.len())),
        features: range(0, at(features.len())),
        ..plain()
    };
    // 太さと大きさだけが違う組
    let styles: Vec<_> = (1..=1000).map(|k| TextStyle { weight: f64::from(k), size: f64::from(k), ..style }).collect();
    let ends = [at(n)];
    let input = TextInput {
        chars: &[],
        styles: &styles,
        names: &names,
        name_ends: &ends,
        langs: &langs,
        axes: &axes,
        features: &features,
        directed: false,
    };
    with(&font_set(&[]), |b, selector, book| {
        let first = book.numbers(&input, selector, &styles[0]).unwrap();
        assert!(b.max_spend() < CANCEL_INTERVAL);
        let before = b.work();
        assert!(before > n as u64);
        for s in &styles {
            let numbers = book.numbers(&input, selector, s).unwrap();
            assert_eq!(numbers, first);
            numbers.font(&input, selector, s).unwrap();
        }
        let each = (b.work() - before) / 1000;
        assert!(each < 2_000, "1 組あたり {each}");
    });
}
