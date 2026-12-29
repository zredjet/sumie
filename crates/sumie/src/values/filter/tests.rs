#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

fn read(src: &str, attr: bool) -> Option<Vec<FilterFn>> {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let mut out = Vec::new();
    let cx = FilterCx { attr, viewport: true };
    let n = filter_list(
        src.as_bytes(),
        Span::new(0, src.len()),
        cx,
        MathAt::shape(cx.viewport, false),
        &budget,
        &mut |f| {
            out.push(f);
            Ok(())
        },
    )
    .unwrap()?;
    assert_eq!(n, out.len());
    Some(out)
}

fn css(src: &str) -> Option<Vec<FilterFn>> {
    read(src, false)
}

fn one(src: &str) -> FilterFn {
    let v = css(src).unwrap_or_else(|| panic!("{src} は受ける"));
    assert_eq!(v.len(), 1, "{src}");
    v[0]
}

fn px(v: f64) -> Length {
    Length::new(v, Unit::Px)
}

/// Chrome 158 の `CSS.supports('filter', …)` が受ける値と受けない値（共有のメモの m4-unitB-design-notes.md。calc などの sumie が
/// まだ読まない値は除く）。
#[test]
fn css_validity_follows_chrome() {
    let ok = [
        "none",
        "blur()",
        "blur(0)",
        "blur(2px)",
        "blur(1em)",
        "blur(1vw)",
        "blur(1Q)",
        "blur(1in)",
        "blur(0.0)",
        "blur(-0)",
        "brightness()",
        "brightness(0)",
        "brightness(2)",
        "brightness(150%)",
        "contrast(3)",
        "grayscale(2)",
        "grayscale(150%)",
        "invert(2)",
        "opacity(2)",
        "sepia(2)",
        "saturate(5)",
        "hue-rotate()",
        "hue-rotate(0)",
        "hue-rotate(90deg)",
        "hue-rotate(1turn)",
        "hue-rotate(-90deg)",
        "hue-rotate(1rad)",
        "hue-rotate(100grad)",
        "hue-rotate(-0)",
        "hue-rotate(0.0)",
        "hue-rotate(1e1deg)",
        "drop-shadow(1px 2px)",
        "drop-shadow(1px 2px 3px)",
        "drop-shadow(red 1px 2px)",
        "drop-shadow(1px 2px red)",
        "drop-shadow(1px 2px 3px red)",
        "drop-shadow(0 0)",
        "drop-shadow(currentcolor 1px 2px)",
        "drop-shadow(1px 2px transparent)",
        "drop-shadow(rgb(1 2 3) 1px 2px)",
        "drop-shadow(1px 2px 0)",
        "drop-shadow(1px 2px 0px red)",
        "blur(1px) invert(1)",
        "url(#a) blur(1px)",
        "blur(1px) url(#a)",
        "url(#a) url(#b)",
        "BLUR(1px)",
        "Blur(1px)",
        "blur( 1px )",
        "blur(1px",
        "invert(1",
        "url(#a",
        "invert(+1)",
        "invert(.5)",
        "invert(1e0)",
        "invert(1E-1)",
        "opacity(50%)",
        "invert(100.5%)",
        "grayscale(1.0000001)",
        "url(\"#a\")",
        "url(a.svg#b)",
        "url()",
        "blur(1px)url(#a)",
        "invert(1)invert(1)",
        "blur(calc(1px + 2px))",
        "blur(calc(-2px))",
        "invert(calc(50%))",
        "brightness(calc(-1))",
        "hue-rotate(calc(1turn / 4))",
        "drop-shadow(calc(1px) 0 calc(-1px) red)",
        "drop-shadow(1px 2px rgb(calc(1) 2 3))",
    ];
    for v in ok {
        assert!(css(v).is_some(), "{v} は受ける");
    }
    let bad = [
        "",
        "blur(2)",
        "blur(-1px)",
        "blur(10%)",
        "blur(1px 2px)",
        "blur(1px,)",
        "brightness(-1)",
        "brightness(1px)",
        "brightness(1 2)",
        "contrast(-0.1)",
        "grayscale(-1)",
        "saturate(-1)",
        "hue-rotate(90)",
        "hue-rotate(10%)",
        "drop-shadow()",
        "drop-shadow(1px)",
        "drop-shadow(1px 2px -3px)",
        "drop-shadow(1px 2px 3px 4px)",
        "drop-shadow(1px red 2px)",
        "drop-shadow(red 1px 2px blue)",
        "drop-shadow(inset 1px 2px)",
        "drop-shadow(1 2)",
        "drop-shadow(1px, 2px)",
        "drop-shadow(red)",
        "blur(1px),invert(1)",
        "url(#a),url(#b)",
        "none blur(1px)",
        "blur(1px) none",
        "foo(1)",
        "blur(1px) foo(1)",
        "red",
        "blur(calc(2))",
        "blur(calc(1%))",
        "blur(calc(1% + 1px))",
        "hue-rotate(calc(0))",
        "invert(calc(1px))",
        "drop-shadow(1px 0 calc(3) red)",
        // sumie がまだ読まない値（Chrome は受ける。M7。ADR-83 (3)）
        "invert(var(--x))",
    ];
    for v in bad {
        assert!(css(v).is_none(), "{v} は壊れた値");
    }
}

/// 属性（プレゼンテーション属性）では drop-shadow の長さだけが単位のない数を受ける（Chrome 158 の計算した値）。
#[test]
fn attribute_accepts_unitless_only_in_drop_shadow() {
    for v in [
        "drop-shadow(1 2)",
        "drop-shadow(1 2 3 red)",
        "drop-shadow(red 1 2)",
        "drop-shadow(1px 2px 3)",
        "drop-shadow(1em 2)",
    ] {
        assert!(read(v, true).is_some(), "{v} は属性で受ける");
    }
    for v in [
        "blur(2)",
        "blur(-1)",
        "hue-rotate(90)",
        "drop-shadow(1 2 -3)",
        "drop-shadow(1, 2)",
        "brightness(1px)",
        "blur(1e1)",
    ] {
        assert!(read(v, true).is_none(), "{v} は属性でも壊れた値");
    }
    assert_eq!(
        read("drop-shadow(1 2 3 red)", true).unwrap(),
        vec![FilterFn::DropShadow {
            color: Some(ColorValue::Color(crate::values::Color { r: 255.0, g: 0.0, b: 0.0, a: 1.0 })),
            dx: Length::new(1.0, Unit::None),
            dy: Length::new(2.0, Unit::None),
            std: Length::new(3.0, Unit::None),
        }]
    );
}

/// 値：空の引数の既定・% と頭打ち（Chrome の計算した値と同じ）・角度の単位・url の中身。
#[test]
fn values_match_chrome_computed() {
    assert_eq!(one("blur()"), FilterFn::Blur(Length::new(0.0, Unit::None)));
    assert_eq!(one("blur(1em)"), FilterFn::Blur(Length::new(1.0, Unit::Em)));
    assert_eq!(one("brightness()"), FilterFn::Amount(Amount::Brightness, 1.0));
    assert_eq!(one("brightness(150%)"), FilterFn::Amount(Amount::Brightness, 1.5));
    assert_eq!(one("contrast(300%)"), FilterFn::Amount(Amount::Contrast, 3.0));
    assert_eq!(one("saturate(5)"), FilterFn::Amount(Amount::Saturate, 5.0));
    assert_eq!(one("grayscale(2)"), FilterFn::Amount(Amount::Grayscale, 1.0));
    assert_eq!(one("grayscale(150%)"), FilterFn::Amount(Amount::Grayscale, 1.0));
    assert_eq!(one("invert(100.5%)"), FilterFn::Amount(Amount::Invert, 1.0));
    assert_eq!(one("opacity(50%)"), FilterFn::Amount(Amount::Opacity, 0.5));
    assert_eq!(one("sepia(2)"), FilterFn::Amount(Amount::Sepia, 1.0));
    assert_eq!(one("invert(.5)"), FilterFn::Amount(Amount::Invert, 0.5));
    // −0 は 0
    match one("invert(-0)") {
        FilterFn::Amount(Amount::Invert, x) => assert!(x == 0.0 && x.is_sign_positive()),
        f => panic!("{f:?}"),
    }
    assert_eq!(one("hue-rotate()"), FilterFn::HueRotate(0.0));
    assert_eq!(one("hue-rotate(1turn)"), FilterFn::HueRotate(360.0));
    assert_eq!(one("hue-rotate(100grad)"), FilterFn::HueRotate(90.0));
    assert_eq!(
        one("drop-shadow(1px 2px)"),
        FilterFn::DropShadow { color: None, dx: px(1.0), dy: px(2.0), std: Length::new(0.0, Unit::None) }
    );
    assert_eq!(
        one("drop-shadow(currentcolor 1px 2px 3px)"),
        FilterFn::DropShadow { color: Some(ColorValue::CurrentColor), dx: px(1.0), dy: px(2.0), std: px(3.0) }
    );
    let src = "url(#a) blur(1px) url(\"#b\")";
    let v = css(src).unwrap();
    assert_eq!(v.len(), 3);
    match (v[0], v[2]) {
        (FilterFn::Url { href: a, .. }, FilterFn::Url { href: b, .. }) => {
            assert_eq!(a.of(src.as_bytes()), b"#a");
            assert_eq!(b.of(src.as_bytes()), b"#b");
        }
        f => panic!("{f:?}"),
    }
    assert_eq!(v[1], FilterFn::Blur(px(1.0)));
    assert_eq!(css("none").unwrap(), vec![]);
}

/// −0 は 0 にして渡す。
#[test]
fn negative_zero_becomes_zero() {
    let pos = |x: f64| x == 0.0 && x.is_sign_positive();
    match one("blur(-0)") {
        FilterFn::Blur(l) => assert!(pos(l.value)),
        f => panic!("{f:?}"),
    }
    match one("hue-rotate(-0deg)") {
        FilterFn::HueRotate(a) => assert!(pos(a)),
        f => panic!("{f:?}"),
    }
    match one("drop-shadow(-0px -0 -0px)") {
        FilterFn::DropShadow { dx, dy, std, .. } => assert!(pos(dx.value) && pos(dy.value) && pos(std.value)),
        f => panic!("{f:?}"),
    }
}

/// 関数の名前の escape・url の中の空白と escape。
#[test]
fn escapes_and_url_spaces() {
    assert_eq!(one("bl\\75r(1px)"), FilterFn::Blur(px(1.0)));
    assert_eq!(one("\\62 lur(1px)"), FilterFn::Blur(px(1.0)));
    let src = "url( #a ) url(#b\\63) url( \"#d\" )";
    let v = css(src).unwrap();
    let urls: Vec<(&[u8], bool)> = v
        .iter()
        .map(|f| match f {
            FilterFn::Url { href, escaped } => (href.of(src.as_bytes()), *escaped),
            f => panic!("{f:?}"),
        })
        .collect();
    assert_eq!(urls, [(b"#a".as_slice(), false), (b"#b\\63".as_slice(), true), (b"#d".as_slice(), false)]);
}

/// `FUNCTIONS`（`unread` が読む関数として扱う表）の名前は、どれも `filter_list` が読む（表と読みが食い違わない）。
#[test]
fn listed_functions_are_read() {
    for name in FUNCTIONS {
        let name = core::str::from_utf8(name).unwrap();
        let read = ["", "1px 2px", "0"].iter().any(|a| css(&format!("{name}({a})")).is_some());
        assert!(read, "{name}");
        let upper = name.to_ascii_uppercase();
        assert!(["", "1px 2px"].iter().any(|a| css(&format!("{upper}({a})")).is_some()), "{upper}");
    }
    // 表にない名前は読まない
    assert!(css("drop_shadow(1px 2px)").is_none());
}

/// 表示の領域の単位は、大きさの決まらない文書では壊れた値。
#[test]
fn viewport_units_need_a_viewport() {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let cx = FilterCx { attr: false, viewport: false };
    for (src, ok) in [("blur(1vw)", false), ("drop-shadow(1vh 2px)", false), ("blur(1px)", true)] {
        let r = filter_list(
            src.as_bytes(),
            Span::new(0, src.len()),
            cx,
            MathAt::shape(cx.viewport, false),
            &budget,
            &mut |_| Ok(()),
        )
        .unwrap();
        assert_eq!(r.is_some(), ok, "{src}");
    }
}

/// 種つきの変異：どんなバイト列でも panic せず、読めた値は有限で、σ と量は 0 以上（壊れた入力の試験）。
#[test]
fn mutated_values_are_safe() {
    let seeds = [
        "blur(2px) drop-shadow(red 1px 2px 3px) url(#a) hue-rotate(1turn)",
        "grayscale(50%) invert(1) opacity(0.5) sepia(2) saturate(3) contrast(2) brightness(150%)",
        "drop-shadow(rgb(1 2 3 / 50%) 1e3px -2em 0)",
    ];
    let dict: &[&[u8]] = &[
        b"blur(",
        b"drop-shadow(",
        b"hue-rotate(",
        b"invert(",
        b"url(",
        b")",
        b"(",
        b",",
        b"-",
        b"%",
        b"px",
        b"em",
        b"vw",
        b"deg",
        b"turn",
        b"1e308",
        b"1e-400",
        b"9e999",
        b"calc(",
        b"none",
        b"red",
        b"currentcolor",
        b"\\",
        b"\"",
        b"/**/",
    ];
    for b in sumie_testkit::mutate::cases(0x5EED_F17E, 6_000, &seeds.map(str::as_bytes), dict, 256) {
        let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
        for attr in [false, true] {
            let cx = FilterCx { attr, viewport: true };
            let _ = filter_list(&b, Span::new(0, b.len()), cx, MathAt::shape(cx.viewport, false), &budget, &mut |f| {
                match f {
                    FilterFn::Blur(l) => assert!(l.value >= 0.0 && l.value.is_finite()),
                    FilterFn::Amount(_, x) => assert!(x >= 0.0 && x.is_finite()),
                    FilterFn::HueRotate(a) => assert!(a.is_finite()),
                    FilterFn::DropShadow { dx, dy, std, .. } => {
                        assert!(dx.value.is_finite() && dy.value.is_finite());
                        assert!(std.value >= 0.0 && std.value.is_finite());
                    }
                    FilterFn::Url { .. } => {}
                }
                Ok(())
            })
            .unwrap();
        }
    }
}
