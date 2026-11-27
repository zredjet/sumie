#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

fn base(viewport: Option<(f64, f64)>, doc: Option<(f64, f64)>) -> Base {
    Base { default_font: 12.0, root_font: 20.0, root_line: 30.0, viewport, doc, outermost: false, content_sized: false }
}

#[test]
fn units_resolve_against_their_context() {
    let b = base(Some((300.0, 400.0)), Some((100.0, 50.0)));
    let r = |v: f64, u: Unit, axis: Axis| resolve(Length::new(v, u), 10.0, 15.0, &b, axis);
    assert_eq!(r(2.0, Unit::Em, Axis::X), Some(20.0));
    assert_eq!(r(2.0, Unit::Ex, Axis::X), Some(10.0));
    assert_eq!(r(1.0, Unit::Cap, Axis::X), Some(7.0));
    assert_eq!(r(2.0, Unit::Lh, Axis::X), Some(30.0));
    assert_eq!(r(1.0, Unit::Rem, Axis::X), Some(20.0));
    assert_eq!(r(1.0, Unit::Rlh, Axis::X), Some(30.0));
    assert_eq!(r(1.0, Unit::In, Axis::X), Some(96.0));
    assert_eq!(r(10.0, Unit::Percent, Axis::X), Some(30.0));
    assert_eq!(r(10.0, Unit::Percent, Axis::Y), Some(40.0));
    // 対角 ÷ √2（500 ÷ √2）
    let d = r(10.0, Unit::Percent, Axis::Diag).unwrap();
    assert!((d - 50.0 / core::f64::consts::SQRT_2).abs() < 1e-9, "{d}");
    // vw などは文書の大きさ
    assert_eq!(r(10.0, Unit::Vw, Axis::X), Some(10.0));
    assert_eq!(r(10.0, Unit::Vmax, Axis::X), Some(10.0));
    assert_eq!(r(10.0, Unit::Vmin, Axis::X), Some(5.0));
    assert_eq!(r(10.0, Unit::Vb, Axis::X), Some(5.0));
    // 基準がなければ解けない
    let none = base(None, None);
    assert_eq!(resolve(Length::new(10.0, Unit::Percent), 10.0, 15.0, &none, Axis::X), None);
    assert_eq!(resolve(Length::new(10.0, Unit::Vw), 10.0, 15.0, &none, Axis::X), None);
    // 有限でない値は解けない
    assert_eq!(resolve(Length::new(1e308, Unit::In), 10.0, 15.0, &none, Axis::X), None);
}

#[test]
fn initial_values() {
    let c = Computed::initial(16.0);
    assert_eq!(c.fill, CPaint::BLACK);
    assert_eq!(c.stroke, CPaint::NONE);
    assert_eq!((c.stroke_width, c.opacity, c.font_size), (1.0, 1.0, 16.0));
    assert!((c.line_height - 19.2).abs() < 1e-9);
    assert_eq!(c.transform, Transform::IDENTITY);
    // `compute` が受け継がない欄に置く初期の値は、初期の値の全体と同じ（`compute` は積み上げの枠のため全体を作らない）
    assert_eq!((c.opacity, c.display_none, c.transform_known, c.box_vb), (1.0, 0, 1, 1));
    assert_eq!(c.transform_raw, Transform::IDENTITY);
    assert_eq!((c.clip_url, c.mask_url), (CPaint::NONE, CPaint::NONE));
}

/// 混ぜ方の番号が、言葉の表（props）・番号の定数・合成の式（`paint::blend` の分離できる 1〜11 と分離できない 12〜15）で
/// ずれない。
#[test]
fn blend_numbers_agree() {
    let entry = crate::style::props::PROPS.iter().find(|p| p.name == b"mix-blend-mode").unwrap();
    let crate::style::props::Kind::Keywords(words) = entry.kind else { panic!("mix-blend-mode は言葉の表") };
    assert_eq!(words, &BLEND_MODES[..]);
    assert_eq!(BLEND_MODES[usize::from(BLEND_NORMAL)], b"normal");
    assert_eq!(BLEND_MODES[usize::from(BLEND_HUE)], b"hue");
    assert_eq!(BLEND_MODES[usize::from(BLEND_PLUS_LIGHTER)], b"plus-lighter");
    let separable: [&[u8]; 11] = [
        b"multiply",
        b"screen",
        b"overlay",
        b"darken",
        b"lighten",
        b"color-dodge",
        b"color-burn",
        b"hard-light",
        b"soft-light",
        b"difference",
        b"exclusion",
    ];
    for (k, w) in separable.iter().enumerate() {
        assert_eq!(BLEND_MODES[k + 1], *w);
    }
    assert_eq!(&BLEND_MODES[12..16], &[&b"hue"[..], b"saturation", b"color", b"luminosity"]);
    // 手間の式（cost は下の層なので数で書いている）
    use crate::cost::{BLEND_NONSEP_PIXEL, BLEND_PIXEL, LAYER_PIXEL, composite_pixel};
    assert_eq!(composite_pixel(BLEND_NORMAL), LAYER_PIXEL);
    for k in 1..BLEND_HUE {
        assert_eq!(composite_pixel(k), BLEND_PIXEL);
    }
    for k in BLEND_HUE..BLEND_PLUS_LIGHTER {
        assert_eq!(composite_pixel(k), BLEND_NONSEP_PIXEL);
    }
    assert_eq!(composite_pixel(BLEND_PLUS_LIGHTER), BLEND_PIXEL);
}
