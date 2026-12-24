#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;
use crate::cancel::Never;
use crate::doc::Watch;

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

/// 200×100 の表示の領域に `body` を入れて作った木（見積もり ≥ 実際も確かめる）。
fn built(body: &str) -> crate::Tree {
    let src =
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\" font-size=\"10\">{body}</svg>");
    let d = crate::doc::parse(src.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
    let est = d.estimate_build(&crate::Resources::NONE, &Never).unwrap();
    let mut w = Watch::default();
    let t = d.build_watch(&crate::Resources::NONE, &Never, &mut w).unwrap();
    assert!(w.work <= est.work, "手間 {} < {}: {src}", est.work, w.work);
    assert!(w.peak <= est.peak_bytes, "確保 {} < {}: {src}", est.peak_bytes, w.peak);
    t
}

/// 200 × 100 に描いた画素。
fn drawn(body: &str) -> Vec<u8> {
    use crate::pixmap::PixmapMut;
    use crate::plan::RenderOptions;
    let t = built(body);
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let mut px = vec![0u8; 200 * 100 * 4];
    plan.render(&mut PixmapMut::new(&mut px, 200, 100, 800).unwrap(), &Never).unwrap();
    px
}

/// 数学の関数で書いた値は、答えを直に書いた値と同じ絵になる（答えは Chrome 159 で測った）。`-` は、書かなかったのと同じ
/// （受けない形）。
#[test]
fn math_functions_in_properties() {
    // 形ごとの土台：この中の `PROP` に宣言を入れる
    const LINE: &str = "<path d='M20 50H180L30 80' fill='none' stroke='red' stroke-width='6' style='PROP'/>";
    const RECT: &str = "<rect x='20' y='10' width='50' height='40' fill='red' style='PROP'/>";
    const CIRCLE: &str = "<circle cx='90' cy='50' r='20' fill='red' style='PROP'/>";
    const EM: &str = "<g style='PROP'><rect width='4em' height='2em' fill='red'/></g>";
    const LH: &str = "<g style='PROP'><rect width='2lh' height='3lh' fill='red'/></g>";
    for (body, prop, math, plain) in [
        (LINE, "stroke-width", "calc(3)", "3"),
        (LINE, "stroke-width", "calc(-3)", "0"),
        (LINE, "stroke-width", "calc(-3px)", "0"),
        (LINE, "stroke-width", "calc(1em - 3px)", "7px"),
        (LINE, "stroke-width", "min(1em,8px)", "8px"),
        (LINE, "stroke-width", "calc(5% * 2)", "10%"),
        (LINE, "stroke-width", "calc(1px + 1)", "-"),
        (LINE, "stroke-miterlimit", "calc(2 * 4)", "8"),
        (LINE, "stroke-miterlimit", "calc(-1)", "0"),
        (LINE, "stroke-opacity", "calc(1px / 1em)", "0.1"),
        (LINE, "stroke-opacity", "calc(20% + 0.5 * 20%)", "30%"),
        (LINE, "stroke-opacity", "calc(20% + 0.5)", "-"),
        (LINE, "stroke-opacity", "calc(-1)", "0"),
        (RECT, "opacity", "calc(1 / 4)", "0.25"),
        (RECT, "opacity", "calc(300%)", "1"),
        (RECT, "opacity", "calc(1px)", "-"),
        (RECT, "fill-opacity", "max(0.1, 40%)", "-"),
        (RECT, "fill-opacity", "max(10%, 40%)", "0.4"),
        (RECT, "x", "calc(5)", "5"),
        (RECT, "x", "calc(-5px)", "-5px"),
        (RECT, "x", "calc(10% + 1px)", "21px"),
        (RECT, "y", "calc(10% + 1px)", "11px"),
        (RECT, "width", "calc(50% - 1em)", "90px"),
        (RECT, "width", "calc(5)", "-"),
        (RECT, "width", "calc(0)", "-"),
        (RECT, "width", "calc(-5px)", "0"),
        (RECT, "height", "max(5%, 30px)", "30px"),
        (RECT, "height", "clamp(10px, 50%, 20px)", "20px"),
        (RECT, "rx", "calc(1em / 2)", "5px"),
        (RECT, "ry", "calc(10%)", "10%"),
        (CIRCLE, "r", "calc(-5px)", "0"),
        (CIRCLE, "r", "calc(-5)", "0"),
        (CIRCLE, "r", "calc(1vw * 10)", "20px"),
        (CIRCLE, "cx", "calc(50%)", "50%"),
        (CIRCLE, "cy", "round(down, 47px, 10px)", "40px"),
        (EM, "font-size", "calc(1em * 2)", "20px"),
        (EM, "font-size", "calc(50% + 1px)", "6px"),
        (EM, "font-size", "calc(5)", "-"),
        (EM, "font-size", "calc(-5px)", "0"),
        (EM, "font", "calc(5px + 1em)/calc(1.5) serif", "15px/1.5 serif"),
        (LH, "font", "calc(400) 10px/calc(1em * 2) serif", "10px/2em serif"),
        (LH, "font", "oblique calc(5deg) calc(20px) serif", "oblique 20px serif"),
        (LH, "line-height", "calc(3 / 2)", "1.5"),
        (LH, "line-height", "calc(-1)", "0"),
        (LH, "line-height", "calc(-1px)", "0"),
        (LH, "line-height", "calc(150% + 1px)", "16px"),
        (LH, "line-height", "calc(2em)", "20px"),
        (LH, "line-height", "calc(1deg)", "-"),
    ] {
        let decl = |v: &str| if v == "-" { String::new() } else { format!("{prop}:{v}") };
        let want = drawn(&body.replace("PROP", &decl(plain)));
        assert!(drawn(&body.replace("PROP", &decl(math))) == want, "{prop}:{math} は {plain} と同じはず");
    }
    // プレゼンテーション属性は、答えの単位のない数も受ける
    for (math, plain) in [
        ("<rect width='calc(5*8)' height='calc(1em + 10%)'/>", "<rect width='40' height='20'/>"),
        ("<rect width='calc(5 + 1px)' height='20'/>", ""),
        ("<g font-size='calc(5 * 4)'><rect width='1em' height='1em'/></g>", "<rect width='20' height='20'/>"),
        ("<g style='font-size:calc(5 * 4)'><rect width='1em' height='1em'/></g>", "<rect width='10' height='10'/>"),
    ] {
        assert!(drawn(math) == drawn(plain), "{math}");
    }
}

/// 数学の関数のある文書の見積もり：いちばん重い形・いちばん深い入れ子を、どの要素でも読み直す文書で足りる（[`built`] が比べる）。
/// 関数のない文書は、重みも積み上げの分も足さない。
#[test]
fn math_functions_fit_the_estimate() {
    let deep = format!("calc({}9px{})", "(".repeat(98), ")".repeat(98));
    let long = format!("max({}9px)", "rem(9e99%,9%),".repeat(200));
    for v in ["rem(9e99%,9%)", "round(up,9e99%,9%)", "log(e,e)", "calc(9)", &deep, &long] {
        let one = format!(
            "<g style='font-size:{v};line-height:{v}'><path d='M0 0H9' style='stroke:red;stroke-width:{v};\
             stroke-miterlimit:{v};stroke-dashoffset:{v};opacity:{v};stroke-opacity:{v};fill-opacity:{v}'/>\
             <rect style='x:{v};y:{v};width:{v};height:{v};rx:{v};ry:{v}'/></g>"
        );
        built(&one);
        built(&one.repeat(20));
    }
    let build = |body: &str| {
        let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{body}</svg>");
        let d = crate::doc::parse(src.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
        d.estimate_build(&crate::Resources::NONE, &Never).unwrap()
    };
    let (plain, math) = (build("<rect width='rgb(1)'/>"), build("<rect width='abs(1)'/>"));
    let least = 6 * crate::cost::BUILD_BYTE * (crate::cost::MATH_TIMES - 1);
    assert!((least..least * 8).contains(&(math.work - plain.work)), "{} {}", math.work, plain.work);
    assert!(math.peak_bytes > plain.peak_bytes);
}
