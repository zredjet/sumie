//! 組版の入力の型の試験。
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
use crate::font::spec::CjkLang;

/// 何も書いていない値の組。
fn plain() -> TextStyle {
    TextStyle {
        names: TextRange::default(),
        name_ends: TextRange::default(),
        lang: TextRange::default(),
        axes: TextRange::default(),
        features: TextRange::default(),
        weight: 400.0,
        stretch: 100.0,
        angle: 0.0,
        size: 16.0,
        letter_spacing: 0.0,
        word_spacing: 0.0,
        adjust: 0.0,
        variants: 0,
        posture: Posture::Normal,
        kerning: Kerning::Auto,
        caps: CapsVariant::Normal,
        rendering: TextRendering::Auto,
        trim: SpacingTrim::Normal,
        adjust_metric: AdjustMetric::None,
        adjust_from_font: false,
        optical: true,
        synth_weight: true,
        synth_style: true,
        synth_caps: true,
        pad: 0,
    }
}

fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, 0, &Never)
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
        TextStyle { features: range(0, 2), ..copy },
    ];
    let input = TextInput {
        chars: &[],
        styles: &styles,
        names: b"TimesTimeTimesTimeTimesTimf",
        name_ends: &[5, 9, 5, 9, 4, 9],
        langs: b"jajaen",
        axes: &[axis(400.0), axis(400.0), axis(401.0)],
        features: &[feature(1), feature(1), feature(0)],
    };
    let b = budget();
    assert!(input.alike(&b, 0, 0).unwrap());
    assert!(input.alike(&b, 0, 1).unwrap() && input.alike(&b, 1, 0).unwrap());
    for other in 2..styles.len() as u32 {
        assert!(!input.alike(&b, 0, other).unwrap() && !input.alike(&b, other, 1).unwrap(), "{other}");
    }
    // ない番号は、どれとも違う
    assert!(!input.alike(&b, 0, 99).unwrap());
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
    // 負の 0 は 0 と同じ
    styles.push(TextStyle { letter_spacing: -0.0, ..plain() });
    let input =
        TextInput { chars: &[], styles: &styles, names: b"", name_ends: &[], langs: b"", axes: &[], features: &[] };
    let last = styles.len() as u32 - 1;
    for no in 1..last {
        assert!(!input.alike(&budget(), 0, no).unwrap(), "{no}");
    }
    assert!(input.alike(&budget(), 0, last).unwrap());
}

/// 書体の指定に戻す。壊れた範囲は空とみる（落ちない）。
#[test]
fn specs_are_read_back() {
    let style = TextStyle {
        names: range(2, 7),
        name_ends: range(1, 2),
        lang: range(0, 5),
        posture: Posture::Oblique,
        angle: -10.0,
        ..plain()
    };
    let broken = TextStyle { names: range(5, 2), lang: range(3, 99), axes: range(0, u32::MAX), ..style };
    let styles = [style, broken];
    let input = TextInput {
        chars: &[],
        styles: &styles,
        names: b"xxArialyy",
        name_ends: &[9, 5],
        langs: b"ja-JP",
        axes: &[],
        features: &[],
    };
    let spec = input.spec(&budget(), &style).unwrap();
    assert_eq!((spec.families.get(0), spec.families.get(1)), (Some(&b"Arial"[..]), None));
    assert_eq!((spec.slope, spec.language, spec.size), (Slope::Oblique(-10.0), Some(CjkLang::Japanese), 16.0));
    let spec = input.spec(&budget(), &broken).unwrap();
    assert_eq!((spec.families.get(0), spec.language, spec.variations.len()), (None, None, 0));
}

/// 長い置き場の比べは、読む前に塊ごとに払う。
#[test]
fn long_pools_are_paid_in_chunks() {
    let names = vec![b'a'; 2 << 20];
    let half = 1 << 20;
    let styles =
        [TextStyle { names: range(0, half), ..plain() }, TextStyle { names: range(half, 2 * half), ..plain() }];
    let input =
        TextInput { chars: &[], styles: &styles, names: &names, name_ends: &[], langs: b"", axes: &[], features: &[] };
    let b = budget();
    assert!(input.alike(&b, 0, 1).unwrap());
    assert_eq!(b.work(), cost::STYLE_ALIKE + cost::copy(half.into()));
    assert!(b.max_spend() < CANCEL_INTERVAL);
    // 払えなければ、そこで止まる
    let poor = Budget::new(Stage::Build, 1000, 0, &Never);
    assert!(input.alike(&poor, 0, 1).is_err());
}
