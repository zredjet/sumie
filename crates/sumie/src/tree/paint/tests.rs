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

/// stop の並べ方：offset は前より小さければ前の値、同じ offset の 3 つ目からは端の 2 つに畳む（硬い境は 2 つ残る）。
#[test]
fn stops_collapse_runs() {
    let b = crate::budget::Budget::new(crate::error::Stage::Build, u64::MAX, u64::MAX, &crate::cancel::Never);
    let st = |offset: f64, r: f64| GStop { grad: 0, unsure: 0, offset, color: [r, 0.0, 0.0, 1.0] };
    let mut gs = crate::mem::MVec::new(&b);
    for s in [st(0.0, 1.0), st(0.5, 2.0), st(0.5, 3.0), st(0.5, 4.0), st(0.5, 5.0), st(0.25, 6.0), st(1.0, 7.0)] {
        gs.push(s).unwrap();
    }
    let mut grads = [GradRec {
        transform: Transform::IDENTITY,
        lens: [ZERO; 6],
        inh_color: Color::BLACK,
        inh_opacity: 1.0,
        vp: [0.0; 2],
        font: 16.0,
        line: 16.0,
        node: 0,
        href: NONE,
        stops: [0, 0],
        set: 0,
        ok: 0,
        kind: GRAD_LINEAR,
        units: 0,
        spread: 0,
        linear_rgb: 0,
        has_transform: 0,
        cut: 0,
        has_vp: 0,
        inh: [0; 2],
        stop_unsure: 0,
        tf_unsure: 0,
        vertical: 0,
        pad: [0; 2],
    }];
    let mut out = crate::mem::MVec::new(&b);
    finish_stops(&mut grads, &mut gs, &mut out, &b).unwrap();
    let got: Vec<(f64, f64)> = out.as_slice().iter().map(|s| (s.offset, s.color[0])).collect();
    assert_eq!(got, [(0.0, 1.0), (0.5, 2.0), (0.5, 6.0), (1.0, 7.0)]);
    assert_eq!(grads[0].stops, [0, 4]);
}
