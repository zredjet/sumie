#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

/// sRGB と linearRGB の行き来（0・255 は端、真ん中の灰は 0.2140）。
#[test]
fn linear_round_trip() {
    assert_eq!(to_linear(0.0), 0.0);
    assert!((to_linear(255.0) - 1.0).abs() < 1e-12);
    assert!((to_linear(128.0) - 0.2158605).abs() < 1e-6);
    for v in [0.0, 1.0, 10.0, 128.0, 200.0, 255.0] {
        assert!((to_srgb(to_linear(v)) - v).abs() < 1e-9, "{v}");
    }
}

/// 退化の判定（ADR-143）：1/32768 以下の長さ・差は 0 とみなす。
#[test]
fn shapes_follow_the_thresholds() {
    let lin = |x2: f64| matches!(shape_of(GRAD_LINEAR, [0.5, 0.0, x2, 0.0, 0.0, 0.0], SPREAD_PAD), Form::Degenerate);
    assert!(lin(0.5));
    assert!(lin(0.5 + 2.9e-5));
    assert!(!lin(0.5 + 3.1e-5));
    let rad = |g: [f64; 6], spread: u8| shape_of(GRAD_RADIAL, g, spread);
    // 同心で半径が同じ：pad で半径が正なら内外、ほかは退化
    assert!(matches!(rad([0.5, 0.5, 0.3, 0.5, 0.5, 0.3], SPREAD_PAD), Form::Draw(GRAD_RADIAL_EDGE, _)));
    assert!(matches!(rad([0.5, 0.5, 0.3, 0.50001, 0.5, 0.3], SPREAD_PAD), Form::Draw(GRAD_RADIAL_EDGE, _)));
    assert!(matches!(rad([0.5, 0.5, 0.3, 0.5, 0.5, 0.3], SPREAD_REPEAT), Form::Degenerate));
    assert!(matches!(rad([0.5, 0.5, 0.0, 0.5, 0.5, 0.0], SPREAD_PAD), Form::Degenerate));
    // r = 0 でも fr > 0 なら逆向きの円、焦点が違えば 2 つの円のまま
    assert!(matches!(rad([0.5, 0.5, 0.0, 0.5, 0.5, 0.3], SPREAD_PAD), Form::Draw(GRAD_RADIAL, _)));
    assert!(matches!(rad([0.5, 0.5, 0.0, 0.2, 0.5, 0.0], SPREAD_PAD), Form::Draw(GRAD_RADIAL, _)));
    // 半径の差が 1/32768 以下なら同じ半径（pad は内外、repeat は退化）
    assert!(matches!(rad([0.5, 0.5, 2.0e-5, 0.5, 0.5, 0.0], SPREAD_PAD), Form::Draw(GRAD_RADIAL_EDGE, _)));
    assert!(matches!(rad([0.5, 0.5, 2.0e-5, 0.5, 0.5, 0.0], SPREAD_REPEAT), Form::Degenerate));
    match rad([0.5, 0.5, 0.4, 0.50001, 0.5, 1.0e-6], SPREAD_PAD) {
        Form::Draw(k, g) => assert_eq!((k, g), (GRAD_RADIAL, [0.5, 0.5, 0.4, 0.5, 0.5, 0.0])),
        Form::Degenerate => panic!(),
    }
}

/// 平均の色は sRGB の乗算しない色の積分（端は最初と最後の stop を延ばす）。
#[test]
fn average_is_the_integral() {
    let st = [
        StopRec { offset: 0.25, color: [255.0, 0.0, 0.0, 1.0] },
        StopRec { offset: 0.75, color: [0.0, 0.0, 255.0, 0.5] },
    ];
    let b = crate::budget::Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &crate::cancel::Never);
    let a = average(&st, &b).unwrap();
    assert_eq!(a, [127.5, 0.0, 127.5, 0.75]);
}
