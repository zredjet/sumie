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

/// 変形・原点・フィルタ・`clip-path` の形・色の中の数学の関数（四角は 50 × 40、表示の領域は 200 × 100、文字は 10px）。
#[test]
fn math_functions_in_transforms_shapes_and_colors() {
    const RECT: &str = "<rect x='20' y='10' width='50' height='40' fill='red' style='PROP'/>";
    const TURNED: &str = "<rect x='20' y='10' width='50' height='40' fill='red' style='PROP;transform:rotate(30deg)'/>";
    const BOXED: &str = "<rect x='20' y='10' width='50' height='40' fill='red' style='PROP;transform-box:fill-box'/>";
    const CASES: &[(&str, &str, &str, &str)] = &[
        (RECT, "transform", "translate(calc(5px + 10%),calc(10% - 2px))", "translate(25px,8px)"),
        (RECT, "transform", "translate(min(10px,50%))", "translate(10px)"),
        (RECT, "transform", "translateX(calc(1em * 2))", "translateX(20px)"),
        (RECT, "transform", "scale(calc(2),calc(50%))", "scale(2,.5)"),
        (RECT, "transform", "rotate(calc(90deg / 2))", "rotate(45deg)"),
        (RECT, "transform", "rotate(calc(1deg * infinity))", "none"),
        (RECT, "transform", "matrix(calc(1),0,0,1,calc(5),calc(5px / 1px))", "matrix(1,0,0,1,5,5)"),
        (RECT, "transform", "translateZ(calc(1px * 2)) rotateX(calc(40deg))", "translateZ(2px) rotateX(40deg)"),
        (RECT, "transform", "perspective(calc(9px * 9)) rotateX(40deg)", "perspective(81px) rotateX(40deg)"),
        (RECT, "transform", "perspective(calc(-5px)) rotateX(40deg)", "perspective(0) rotateX(40deg)"),
        (RECT, "transform", "translateZ(calc(1px + 1%))", "-"),
        (RECT, "transform", "translate(calc(5))", "-"),
        (RECT, "transform", "rotate(calc(0))", "-"),
        (RECT, "transform", "scale(calc(50% + 1))", "-"),
        (RECT, "translate", "calc(5px + 10%) calc(5%)", "25px 5px"),
        (RECT, "translate", "min(10px,50%)", "10px"),
        (RECT, "translate", "1px 2px calc(1%)", "-"),
        (RECT, "translate", "calc(0)", "-"),
        (RECT, "rotate", "calc(45deg)", "45deg"),
        (RECT, "rotate", "x calc(45deg)", "x 45deg"),
        (RECT, "rotate", "calc(0)", "-"),
        (RECT, "scale", "calc(2) calc(50%)", "2 .5"),
        (RECT, "scale", "calc(1 + 50%)", "-"),
        (TURNED, "transform-origin", "calc(10px + 10%) calc(20px)", "30px 20px"),
        (TURNED, "transform-origin", "right calc(10px + 10%)", "right 20px"),
        (TURNED, "transform-origin", "min(10px,50%) 0", "10px 0"),
        (TURNED, "transform-origin", "calc(5px) left", "-"),
        (TURNED, "transform-origin", "1px 2px calc(3px + 1%)", "-"),
        // 参照の箱が図形の箱でも、長さと割合の和なら解ける
        (BOXED, "transform", "translate(calc(5px + 10%),calc(1px - 10%))", "translate(10px,-3px)"),
        (BOXED, "translate", "calc(5px + 10%) calc(1px - 10%)", "10px -3px"),
        (RECT, "filter", "blur(calc(1px * 2))", "blur(2px)"),
        (RECT, "filter", "blur(calc(-2px))", "blur(0)"),
        (RECT, "filter", "blur(calc(2))", "-"),
        (RECT, "filter", "blur(calc(1% + 1px))", "-"),
        (RECT, "filter", "brightness(calc(50%))", "brightness(.5)"),
        (RECT, "filter", "brightness(calc(-1))", "brightness(0)"),
        (RECT, "filter", "opacity(calc(1px / 1em))", "opacity(.1)"),
        (RECT, "filter", "hue-rotate(calc(1turn / 4))", "hue-rotate(90deg)"),
        (RECT, "filter", "drop-shadow(calc(1em) 3px calc(-2px) blue)", "drop-shadow(10px 3px 0 blue)"),
        (RECT, "filter", "drop-shadow(3px 3px rgb(0 0 calc(200)))", "drop-shadow(3px 3px rgb(0 0 200))"),
        (RECT, "clip-path", "inset(calc(10% + 2px))", "inset(6px 7px)"),
        (RECT, "clip-path", "inset(0 round calc(10% + 1px))", "inset(0 round 6px / 5px)"),
        (RECT, "clip-path", "circle(calc(-5px))", "circle(0)"),
        (RECT, "clip-path", "circle(20px at calc(50% - 5px) calc(50% + 5px))", "circle(20px at 20px 25px)"),
        (RECT, "clip-path", "circle(20px at left calc(10% + 1px) top calc(10% + 1px))", "circle(20px at 6px 5px)"),
        (RECT, "clip-path", "circle(20px at top calc(10% + 1px) left calc(10% + 1px))", "circle(20px at 6px 5px)"),
        (RECT, "clip-path", "circle(20px at left calc(10% + 1px))", "circle(20px at 0 5px)"),
        (RECT, "clip-path", "circle(20px at right calc(10% + 1px) bottom 5px)", "circle(20px at 44px 35px)"),
        (RECT, "clip-path", "circle(calc(1em + 1px))", "circle(11px)"),
        (RECT, "clip-path", "ellipse(calc(10% + 5px) calc(10% + 5px))", "ellipse(10px 9px)"),
        (RECT, "clip-path", "xywh(calc(5px) 5px calc(-5px) 5px)", "xywh(5px 5px 0 5px)"),
        (RECT, "clip-path", "xywh(calc(10% + 1px) calc(10% + 1px) 50% 50%)", "xywh(6px 5px 50% 50%)"),
        (RECT, "clip-path", "rect(calc(10% + 1px) auto auto calc(10% + 1px))", "rect(5px auto auto 6px)"),
        (
            RECT,
            "clip-path",
            "polygon(0 0,calc(100% - 5px) calc(10% + 1px),min(50%,10px) 100%)",
            "polygon(0 0,45px 5px,10px 40px)",
        ),
        (RECT, "fill", "rgb(calc(127.5) 0 0)", "rgb(127.5 0 0)"),
        (RECT, "fill", "rgb(calc(50%),0%,calc(20%))", "rgb(50%,0%,20%)"),
        (RECT, "fill", "rgb(calc(50%),0,0)", "-"),
        (RECT, "fill", "rgb(0 calc(infinity) 0)", "lime"),
        (RECT, "fill", "rgb(calc(NaN) 5 calc(-5))", "rgb(0 5 0)"),
        (RECT, "fill", "hsl(calc(120) 50% 50%)", "hsl(120 50% 50%)"),
        (RECT, "fill", "hsl(calc(1turn / 3) calc(50%) calc(50))", "hsl(120deg 50% 50%)"),
        (RECT, "fill", "hsl(120,calc(50),calc(50))", "-"),
        (RECT, "fill", "hwb(calc(120) calc(10%) 10%)", "hwb(120 10% 10%)"),
        (RECT, "fill", "rgb(0 0 255 / calc(50%))", "rgb(0 0 255 / .5)"),
        (RECT, "fill", "rgba(0,0,255,calc(2))", "blue"),
    ];
    for &(body, prop, math, plain) in CASES {
        let decl = |v: &str| if v == "-" { String::new() } else { format!("{prop}:{v}") };
        let want = drawn(&body.replace("PROP", &decl(plain)));
        assert!(drawn(&body.replace("PROP", &decl(math))) == want, "{prop}:{math} は {plain} と同じはず");
    }
}

/// CSS のプロパティでない長さの属性の数学の関数（答えは Chrome 159 で測った。`-` は書かなかったのと同じ）。
#[test]
fn math_functions_in_length_attributes() {
    const LINE: &str = "<line V x2='150' y1='20' y2='80' stroke='red' stroke-width='5'/>";
    const USE: &str = "<defs><rect id='r' width='20' height='10' fill='red'/></defs><use href='#r' V/>";
    const SVG: &str = "<svg V height='30'><rect width='999' height='999' fill='red'/></svg>";
    const SYMBOL: &str =
        "<symbol id='s'><rect width='999' height='999' fill='red'/></symbol><use href='#s' V height='30'/>";
    const FILLED: &str = "<rect x='20' y='10' width='100' height='40' fill='url(#p)'/>";
    const LINEAR: &str =
        "<linearGradient id='p' V x2='1'><stop stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient>";
    const LINEAR_USER: &str = "<linearGradient id='p' gradientUnits='userSpaceOnUse' V x2='200'><stop stop-color='red'/>\
         <stop offset='1' stop-color='blue'/></linearGradient>";
    const RADIAL_USER: &str = "<radialGradient id='p' gradientUnits='userSpaceOnUse' V cx='70' cy='30'>\
         <stop stop-color='red'/><stop offset='1' stop-color='blue'/></radialGradient>";
    const PATTERN: &str = "<pattern id='p' V height='1'><rect width='10' height='99' fill='red'/></pattern>";
    const PATTERN_USER: &str = "<pattern id='p' patternUnits='userSpaceOnUse' V width='30' height='30'>\
         <rect width='10' height='10' fill='red'/></pattern>";
    const FILTER: &str = "<filter id='f' V x='0' y='0' height='1'><feFlood flood-color='red'/></filter>";
    const FILTER_USER: &str =
        "<filter id='f' filterUnits='userSpaceOnUse' V x='0' y='0' height='90'><feFlood flood-color='red'/></filter>";
    const PART: &str = "<filter id='f' x='0' y='0' width='1' height='1'><feFlood flood-color='red' V/></filter>";
    const PART_BOX: &str = "<filter id='f' x='0' y='0' width='1' height='1' primitiveUnits='objectBoundingBox'>\
         <feFlood flood-color='red' V/></filter>";
    const FILTERED: &str = "<rect x='20' y='10' width='100' height='40' filter='url(#f)'/>";
    const MASK: &str = "<mask id='m' V x='0' y='0' height='1'><rect width='999' height='999' fill='white'/></mask>";
    const MASK_USER: &str = "<mask id='m' maskUnits='userSpaceOnUse' V x='0' y='0' height='90'>\
         <rect width='999' height='999' fill='white'/></mask>";
    const MASKED: &str = "<rect x='20' y='10' width='100' height='40' fill='red' mask='url(#m)'/>";
    const MARKER: &str = "<marker id='k' markerUnits='userSpaceOnUse' V markerHeight='20'>\
         <rect width='999' height='999' fill='red'/></marker><path d='M50 50h1' marker-start='url(#k)'/>";
    const REF: &str = "<marker id='k' markerUnits='userSpaceOnUse' overflow='visible' V markerWidth='9' markerHeight='9'>\
         <rect width='10' height='10' fill='red'/></marker><path d='M50 50h1' marker-start='url(#k)'/>";
    const CASES: &[(&[&str], &str, &str, &str)] = &[
        (&[LINE], "x1", "calc(10% + 5px)", "25"),
        (&[LINE], "x1", "calc(20)", "20"),
        (&[LINE], "x1", "calc(1em + 1)", "-"),
        (&[LINE], "x1", "max(5%,30px)", "30"),
        (&[USE], "x", "calc(10% + 5px)", "25"),
        (&[USE], "x", "calc(2em)", "20"),
        (&[USE], "x", "calc(1deg)", "-"),
        (&[USE], "x", "calc(5) 6", "-"),
        (&[USE], "y", "calc(10% + 5px)", "15"),
        (&[SVG], "width", "calc(10% + 5px)", "25"),
        (&[SVG], "width", "calc(-20px)", "0"),
        (&[SVG], "width", "min(5%,30px)", "10"),
        (&[SVG], "width", "calc(1deg)", "-"),
        (&[SVG], "width", "calc(0 * 5px)", "0"),
        (&[SYMBOL], "width", "calc(10% + 5px)", "25"),
        (&[SYMBOL], "width", "calc(-20)", "0"),
        (&[LINEAR, FILLED], "x1", "calc(25% + 25%)", "50%"),
        (&[LINEAR, FILLED], "x1", "min(50%,10px)", ".5"),
        (&[LINEAR, FILLED], "x1", "calc(.25 * 2)", ".5"),
        (&[LINEAR, FILLED], "x1", "calc(20% + .3px)", ".5"),
        (&[LINEAR, FILLED], "x1", "calc(50% + .1)", "0"),
        (&[LINEAR_USER, FILLED], "x1", "calc(25% + 10px)", "60"),
        (&[LINEAR_USER, FILLED], "x1", "min(50%,70px)", "70"),
        (&[LINEAR_USER, FILLED], "x1", "calc(1em * 7)", "70"),
        (&[LINEAR_USER, FILLED], "x1", "calc(10px + 1)", "0"),
        (&[RADIAL_USER, FILLED], "r", "calc(10% + 5px)", "20.811388300841898"),
        (&[RADIAL_USER, FILLED], "r", "calc(-5px)", "0"),
        (&[PATTERN, FILLED], "width", "calc(25% + .05px)", ".3"),
        (&[PATTERN, FILLED], "width", "min(50%,.25px)", ".25"),
        (&[PATTERN_USER, FILLED], "x", "calc(10% + 2px)", "22"),
        (&[FILTER, FILTERED], "width", "calc(50% + 1px)", "1.5"),
        (&[FILTER, FILTERED], "width", "min(50%,.25px)", ".25"),
        (&[FILTER, FILTERED], "width", "calc(.5)", ".5"),
        (&[FILTER_USER, FILTERED], "width", "calc(50%)", "50%"),
        (&[FILTER_USER, FILTERED], "width", "calc(25% + 10px)", "60"),
        (&[FILTER_USER, FILTERED], "width", "min(50%,30px)", "30"),
        (&[PART, FILTERED], "width", "calc(25% + 10px)", "60"),
        (&[PART, FILTERED], "width", "calc(50%)", "50%"),
        (&[PART_BOX, FILTERED], "width", "calc(25% + .1px)", ".35"),
        (&[MASK, MASKED], "width", "calc(25% + .1px)", ".35"),
        (&[MASK_USER, MASKED], "width", "calc(25% + 10px)", "60"),
        (&[MARKER], "markerWidth", "calc(10% + 5px)", "25"),
        (&[MARKER], "markerWidth", "min(20%,30px)", "30"),
        (&[REF], "refX", "calc(10% + 5px)", "25"),
        (&[REF], "refX", "calc(-5)", "-5"),
    ];
    for &(body, name, math, plain) in CASES {
        let of = |v: &str| {
            let attr = if v == "-" { String::new() } else { format!("{name}='{v}'") };
            body.iter().map(|b| b.replacen(" V", &format!(" {attr}"), 1)).collect::<String>()
        };
        assert!(drawn(&of(math)) == drawn(&of(plain)), "{} の {name}={math} は {plain} と同じはず", body[0]);
    }
}

/// `href` で受け継いだ長さの数学の関数は、塗りが指した要素の単位・文字の大きさ・表示の領域で計算する。1 つの元を違う文脈の頭が
/// 受け継いでも混ざらず、元が自分で塗りにもなってよい。
#[test]
fn inherited_lengths_are_computed_where_they_are_used() {
    let stops = "<stop stop-color='red'/><stop offset='1' stop-color='blue'/>";
    let rects = "<rect width='60' height='30' fill='url(#a)'/><rect y='32' width='60' height='30' fill='url(#b)'/>\
        <rect y='64' width='60' height='30' fill='url(#c)'/><rect x='70' width='60' height='30' fill='url(#a)'/>";
    let of = |a: &str, b: &str, c: &str| {
        format!(
            "<linearGradient id='a' {a} x2='1'>{stops}</linearGradient>\
             <linearGradient id='b' href='#a' gradientUnits='userSpaceOnUse' {b} x2='60'/>\
             <g font-size='20'><linearGradient id='c' href='#b' {c}/></g>{rects}"
        )
    };
    let math = of("x1='min(2em,25%)'", "", "");
    assert!(drawn(&math) == drawn(&of("x1='.25'", "x1='20'", "x1='40'")), "{math}");
    let (tile, uses) = (
        "<rect width='5' height='5' fill='red'/>",
        "<rect width='60' height='30' fill='url(#a)'/><rect y='32' width='60' height='30' fill='url(#b)'/>",
    );
    let of = |a: &str, b: &str| {
        format!(
            "<pattern id='a' {a} height='.5'>{tile}</pattern>\
             <pattern id='b' href='#a' patternUnits='userSpaceOnUse' {b} height='10'/>{uses}"
        )
    };
    let math = of("width='min(1em,25%)'", "");
    assert!(drawn(&math) == drawn(&of("width='.25'", "width='10'")), "{math}");
}

/// 見積もり：破線の数学の関数は線を描く要素ごとに計算して並べ、`calc-size()` は入れ子の数だけ計算する。
#[test]
fn math_for_each_element_fits_the_estimate() {
    let sizes = format!("{}20px{}", "calc-size(".repeat(60), ",rem(9e99%,9%) + size)".repeat(60));
    for (css, count) in [
        ("stroke-dasharray:calc(1px),2,3,4,5,6,7,8,9,1,2,3,4,5,6,7,8,9", 300),
        ("stroke-dasharray:calc(1%)", 300),
        ("stroke-dasharray:rem(9e99%,9%) log(e,e)", 300),
        ("stroke-dasharray:calc(1px) banana", 300),
        (&format!("width:{sizes};height:{sizes}"), 20),
        (&format!("width:{}", sizes.replace("20px", "auto")), 20),
        (&format!("width:{sizes} 3"), 20),
    ] {
        let one = "<rect width='9' height='9' stroke='red'/>";
        built(&format!(
            "<style>rect{{{css}}}</style><defs><g id='a'>{one}</g></defs>{}<use href='#a'/>",
            one.repeat(count)
        ));
        built(&format!("<g style='{css}'>{}</g>", one.repeat(count)));
    }
}

/// 文書の見積もり：長さの属性の数学の関数を、鎖の頭の数だけ計算し直す形・大きさを中身で決める文書でも足りる。
#[test]
fn math_in_attributes_fits_the_estimate() {
    let heavy = format!("max({}1px)", "rem(9e99%,9%),".repeat(60));
    for v in ["rem(9e99%,9%)", "log(e,e)", "calc(1px + 1%)", "calc(1vw + 1px)", &heavy] {
        let lens = |names: &[&str]| names.iter().map(|n| format!("{n}='{v}' ")).collect::<String>();
        let four = lens(&["x", "y", "width", "height"]);
        let mut body = format!(
            "<radialGradient id='g0' {}><stop/></radialGradient><pattern id='p0' {four}><rect width='1' height='1'/></pattern>\
             <filter id='f' {four}><feFlood {four}/></filter><mask id='m' {four}/>\
             <marker id='k' {}><rect width='1' height='1'/></marker><symbol id='s' {four}/>",
            lens(&["cx", "cy", "r", "fx", "fy", "fr"]),
            lens(&["refX", "refY", "markerWidth", "markerHeight"]),
        );
        for i in 1..20 {
            body.push_str(&format!(
                "<radialGradient id='g{i}' href='#g0'/><pattern id='p{i}' href='#p0'/>\
                 <rect width='9' height='9' fill='url(#g{i})' stroke='url(#p{i})' filter='url(#f)' mask='url(#m)'/>\
                 <line {} stroke='red' marker-start='url(#k)'/><use href='#s' {four}/><svg {four}/>",
                lens(&["x1", "x2", "y1", "y2"]),
            ));
        }
        for size in ["width='200' height='100'", ""] {
            let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {size}>{body}</svg>");
            let d = crate::doc::parse(src.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
            let est = d.estimate_build(&crate::Resources::NONE, &Never).unwrap();
            let mut w = Watch::default();
            let built = d.build_watch(&crate::Resources::NONE, &Never, &mut w);
            assert!(built.is_ok() || size.is_empty(), "{v}: {:?}", built.err());
            assert!(w.work <= est.work, "手間 {} < {}: {v} {size}", est.work, w.work);
            assert!(w.peak <= est.peak_bytes, "確保 {} < {}: {v} {size}", est.peak_bytes, w.peak);
        }
    }
}

/// 受け継ぐ長さの、割合の混ざった計算は、使う要素の表示の領域で解く（Chrome 159 と同じ）。破線は要素ごとに計算する。
#[test]
fn inherited_math_uses_the_basis_of_each_element() {
    // 外は 200 × 100（対角 / √2 は 158.11…）、中は 50 × 50（50）
    let doc = |css: &str, outer: &str, inner: &str| {
        let line = |s: &str| format!("<path d='M5 25H45' stroke='red' fill='none' style='{s}'/>");
        format!(
            "<g style='stroke-width:9px;{css}'>{}<svg x='60' width='50' height='50'>{}</svg><g style='font-size:30px'>\
             <svg x='120' width='50' height='50'>{}</svg></g></g>",
            line(outer),
            line(inner),
            line(inner)
        )
    };
    let diag = (200.0f64 * 200.0 + 100.0 * 100.0).sqrt() / 2f64.sqrt();
    for (css, prop, px, pct) in [
        ("stroke-width:calc(2px + 5%)", "stroke-width", 2.0, 5.0),
        ("stroke-width:calc(1em - 4%)", "stroke-width", 10.0, -4.0),
        ("stroke-width:calc(-2px + 5%)", "stroke-width", -2.0, 5.0),
        ("stroke-width:calc(-20px + 5%)", "stroke-width", -20.0, 5.0),
        ("stroke-dasharray:9px;stroke-dashoffset:calc(2px + 5%)", "stroke-dashoffset", 2.0, 5.0),
        ("stroke-dasharray:calc(2px + 5%)", "stroke-dasharray", 2.0, 5.0),
        ("stroke-dasharray:calc(2px + 5%),3 4%,calc(6)", "stroke-dasharray", 2.0, 5.0),
        ("stroke-dasharray:calc(-20px + 5%) 5px", "stroke-dasharray", -20.0, 5.0),
        ("stroke-dasharray:min(9px,8%) max(1px,5%)", "", 0.0, 0.0),
    ] {
        let at = |basis: f64| {
            let v = f64::from(px as f32) + pct * basis / 100.0;
            let v = if prop == "stroke-dashoffset" { v } else { v.max(0.0) };
            let more = match css {
                c if c.contains(",3 4%") => format!(",3 {}px,6", 4.0 * basis / 100.0),
                c if c.ends_with(" 5px") => String::from(" 5px"),
                _ => String::new(),
            };
            if prop.is_empty() {
                format!("stroke-dasharray:{}px {}px", (8.0 * basis / 100.0).min(9.0), (5.0 * basis / 100.0).max(1.0))
            } else {
                format!("{prop}:{v}px{more}")
            }
        };
        let plain = if css.starts_with("stroke-dasharray:9px") { "stroke-dasharray:9px" } else { "" };
        assert!(drawn(&doc(css, "", "")) == drawn(&doc(plain, &at(diag), &at(50.0))), "{css}");
    }
}

/// CSS の width・height の `calc-size()`（答えは Chrome 159 で測った。`-` は壊れた値）。
#[test]
fn calc_size_in_widths() {
    for (v, want) in [
        ("calc-size(auto, size + 10px)", "0"),
        ("calc-size(auto, (size))", "0"),
        ("calc-size(min-content, max(size,40px))", "0"),
        ("calc-size(calc-size(auto, size), size + 5px)", "0"),
        ("calc-size(any, 10px)", "10"),
        ("calc-size(any, 5px + 10%)", "25"),
        ("calc-size(any, size)", "-"),
        ("calc-size(20px, size)", "20"),
        ("CALC-SIZE( 20px , SIZE*2 )", "40"),
        ("calc-size(20px, size + 10%)", "40"),
        ("calc-size(20px, 10%)", "20"),
        ("calc-size(10%, size + 5px)", "25"),
        ("calc-size(calc(10% + 5px), size*2)", "50"),
        ("calc-size(min(20px,50%), size)", "20"),
        ("calc-size(calc-size(20px, size*2), size + 1px)", "41"),
        ("calc-size(calc-size(20px, size 3px), size*2)", "40"),
        ("calc-size(calc-size(any, 5px), size + 5px)", "10"),
        ("calc-size(20px, (size)*2)", "40"),
        ("calc-size(20px, min(size,5px))", "5"),
        ("calc-size(20px, size*size/1px)", "400"),
        ("calc-size(20px, sign(size)*30px)", "30"),
        ("calc-size(20px, round(size,30px))", "30"),
        ("calc-size(20px, clamp(size, 30px, none))", "30"),
        ("calc-size(20px, size + 1em)", "30"),
        ("calc-size(2em, size)", "20"),
        ("calc-size(10vw, size)", "20"),
        ("calc-size(-20px, size)", "0"),
        ("calc-size(-20px, size * -1)", "20"),
        // 式のあとは、閉じのかっこまで見ない
        ("calc-size(20px, size,)", "20"),
        ("calc-size(20px, size +1px)", "20"),
        ("calc-size(20px, size + 1px 3)", "21"),
        ("calc-size(20px, size (3px) {4})", "20"),
        ("calc-size(20px, size", "20"),
        ("calc-size(20px, size+ 1px)", "-"),
        ("calc-size(20px, size * )", "-"),
        ("calc-size(20px, size*1px)", "-"),
        ("calc-size(20px, 5)", "-"),
        ("calc-size(20px, 0)", "-"),
        ("calc-size(20px, --x)", "-"),
        ("calc-size(20px size)", "-"),
        ("calc-size(20px, size) 5px", "-"),
        ("calc-size(20px)", "-"),
        ("calc-size(20, size)", "-"),
        ("calc-size(0, size + 5px)", "-"),
        ("calc-size(none, 5px)", "-"),
        ("calc(calc-size(20px, size))", "-"),
    ] {
        let rect = |w: &str, css: &str| format!("<rect width='{w}' height='9' fill='red' style='{css}'/>");
        let plain = rect(if want == "-" { "77" } else { want }, "");
        assert!(drawn(&rect("77", &format!("width:{v}"))) == drawn(&plain), "{v} は {want} のはず");
        let both =
            format!("<style>@supports (width:{v}) {{ rect {{ fill:blue }} }}</style><rect width='9' height='9'/>");
        let blue = "<rect width='9' height='9' fill='blue'/>";
        let black = "<rect width='9' height='9'/>";
        if !v.ends_with("size") {
            assert!(drawn(&both) == drawn(if want == "-" { black } else { blue }), "@supports {v}");
        }
    }
}

/// 長さと割合に分けられない式は、書いた要素の基準とほかの基準で使うときだけ断る（黙って違う絵にしない）。
#[test]
fn math_that_needs_another_basis_is_refused() {
    let refused = |body: &str| {
        let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\">{body}</svg>");
        let d = crate::doc::parse(src.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
        match d.build(&crate::Resources::NONE, &Never) {
            Err(crate::Error::Unsupported(e)) => matches!(e.feature, crate::error::Feature::NotYet(_)),
            Err(e) => panic!("{e:?}: {body}"),
            Ok(_) => false,
        }
    };
    for v in ["transform:translate(min(10px,50%))", "translate:min(10px,50%)"] {
        assert!(refused(&format!("<rect width='9' height='9' style='transform-box:fill-box;{v}'/>")), "{v}");
        assert!(!refused(&format!("<rect width='9' height='9' style='{v}'/>")), "{v}");
        // 受け継いだ値は、ほかの要素の基準で使う
        let name = v.split(':').next().unwrap();
        assert!(refused(&format!("<g style='{v}'><rect width='9' height='9' style='{name}:inherit'/></g>")), "{v}");
        // 使わなければ断らない
        assert!(!refused(&format!("<g style='{v}'><rect width='9' height='9'/></g>")), "{v}");
    }
    let origin = "transform-origin:min(10px,50%) 0;transform:rotate(9deg)";
    assert!(refused(&format!("<rect width='9' height='9' style='transform-box:fill-box;{origin}'/>")));
    assert!(!refused(&format!("<rect width='9' height='9' style='{origin}'/>")));
    // filter の領域の割合の混ざった計算は、根の表示の領域で決める：違う表示の領域の中で使えば断る
    let f = "<filter id='f' filterUnits='userSpaceOnUse' x='0' y='0' width='calc(10% + 5px)' height='9'><feFlood/></filter>";
    let r = "<rect width='9' height='9' filter='url(#f)'/>";
    assert!(!refused(&format!("{f}{r}")));
    assert!(refused(&format!("{f}<svg width='50' height='50'>{r}</svg>")));
    assert!(!refused(&format!("{f}<svg width='50' height='50'><rect width='9' height='9'/></svg>")));
    assert!(!refused(&format!("{}<svg width='50' height='50'>{r}</svg>", f.replace("10% + 5px", "10%"))));
    // 受け継ぐ線の太さと位相：基準の違う要素の線に効くときだけ断る
    for css in ["stroke-width:min(10px,10%)", "stroke-dasharray:3px;stroke-dashoffset:min(10px,10%)"] {
        let of = |style: &str, stroke: &str| {
            format!(
                "<g style='{css}'><path d='M0 5H9' stroke='red'/><svg width='50' height='50'>\
                 <path d='M0 5H9' stroke='{stroke}' style='{style}'/></svg></g>"
            )
        };
        assert!(refused(&of("", "red")), "{css}");
        assert!(!refused(&of("", "none")), "{css}");
        assert!(!refused(&of("stroke-width:2px;stroke-dasharray:none", "red")), "{css}");
        assert!(!refused(&of("", "red").replace("width='50' height='50'", "width='200' height='100'")), "{css}");
    }
    // 形の箱は書くときに決まるので、どの式も解ける
    assert!(!refused("<rect width='9' height='9' style='clip-path:circle(min(10px,50%))'/>"));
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
        // 変形・原点・フィルタ・形（どの長さも読み直す。長さでない答えの形は、`clip-path` だけが断る）
        let one = if one.contains("calc(9)") || one.contains("log(") {
            one
        } else {
            format!(
                "<rect width='9' height='9' style='transform:translate({v}) translate({v},{v}) translate({v});\
                 translate:{v} {v};transform-origin:{v} {v};filter:blur({v}) drop-shadow({v} {v} {v}) blur({v});\
                 clip-path:inset({v} {v} {v} {v} round {v} {v} {v} {v} / {v} {v} {v} {v})'/>\
                 <rect width='9' height='9' style='clip-path:inset({v} round {v} {v} {v} {v})'/>\
                 <rect width='9' height='9' style='clip-path:circle({v} at left {v} top {v})'/>\
                 <rect width='9' height='9' style='clip-path:polygon({v} {v},{v} {v},{v} {v},{v} {v})'/>"
            )
        };
        built(&one);
        built(&one.repeat(if v.len() > 999 { 3 } else { 20 }));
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
