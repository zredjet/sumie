#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::style::props::{lookup, prop};

fn check(name: &str, value: &str, attr: bool, viewport: bool) -> bool {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    // Chrome の別名（`-webkit-mask-image` など）も引く
    let p = prop(lookup(name.as_bytes(), true).or_else(|| crate::style::props::lookup_css(name.as_bytes())).unwrap())
        .unwrap();
    let s = value.as_bytes();
    let cx = Ctx { attr, unitless: attr || p.unitless, numbers: attr || p.unitless, viewport };
    valid(p.kind, s, Span::new(0, s.len()), cx, &budget).unwrap()
}

/// CSS の宣言として（大きさの決まる文書）。
fn ok(name: &str, value: &str) -> bool {
    check(name, value, false, true)
}

#[test]
fn values_by_property() {
    for (name, good, bad) in [
        ("fill", &["red", "none", "url(#a) blue", "currentColor", "context-fill"][..], &["", "1px", "red blue"][..]),
        ("opacity", &[".5", "50%", "2"], &["a", "1px"]),
        ("stroke-width", &["2", "2px", "10%", "0"], &["-1", "auto"]),
        // CSS の width・font-size・letter-spacing・transform-origin は単位のない数を受けない（Chrome と同じ）
        ("width", &["auto", "0", "5em", "10px"], &["-5", "10"]),
        // 負だけが壊れた値（0〜1 は継ぎ目がいつも bevel。SVG 2・Chrome と同じ）
        ("stroke-miterlimit", &["4", "1", "0.5", "0"], &["-1", "4px"]),
        ("stroke-linecap", &["round", "SQUARE"], &["rounded", "round round"]),
        ("display", &["none", "inline", "contents"], &["hidden"]),
        ("marker-start", &["none", "url(#m)", "url(\"#m\")"], &["#m", "url(#m) none"]),
        ("stroke-dasharray", &["none", "5 10", "5, 10%, 2"], &["5 -1", "5,", "red"]),
        (
            "font-family",
            &[
                "Times New Roman, serif",
                "'A B', \"C\"",
                "default x",
                "x serif",
                "emoji One",
                "ui-serif x",
                "-apple-system x",
                "'serif'",
            ],
            &[
                "a,",
                ",a",
                "1px",
                "'a' b",
                "a, inherit",
                "default",
                "revert-rule",
                // 総称の言葉には、後ろの言葉を続けられない
                "serif x",
                "a, Sans-Serif Pro",
                "system-ui serif",
                "math x",
                "cursive x, b",
            ],
        ),
        ("font-size", &["medium", "12px", "1.5em", "larger", "math"], &["-1px", "big", "12"]),
        ("font-weight", &["bold", "100", "950"], &["0", "1001", "heavy"]),
        ("letter-spacing", &["normal", "2px", "-1px"], &["wide", "-1"]),
        ("stroke-width", &["2", "2px"], &["-2"]),
        ("x", &["5", "-5", "5%"], &["auto"]),
        ("line-height", &["normal", "1.5", "12px", "150%"], &["-1", "a"]),
        ("color-rendering", &["optimizeQuality", "auto"], &["crispEdges"]),
        ("stroke-linejoin", &["miter", "bevel", "round"], &["rounded", "arcs", "miter-clip"]),
        (
            "display",
            &[
                "-webkit-box",
                "-webkit-inline-flex",
                "inline",
                "inline flex",
                "block flow",
                "flow-root list-item",
                "list-item block",
                "ruby",
                "math",
                "table-row",
            ],
            &[
                "compact",
                "marker",
                "block inline",
                "flex grid",
                "list-item flex",
                "none block",
                "inline block flow",
                "run-in",
                "ruby-base",
                "ruby-base-container",
                "ruby-text-container",
                "-webkit-grid",
            ],
        ),
        ("vector-effect", &["none", "non-scaling-stroke"], &["non-scaling-size", "non-rotation", "fixed-position"]),
        ("mix-blend-mode", &["plus-lighter", "luminosity"], &["plus-darker"]),
        ("image-rendering", &["pixelated", "-webkit-optimize-contrast"], &["smooth", "high-quality"]),
        ("overflow", &["hidden", "auto clip", "overlay"], &["hidden auto scroll", "wrap"]),
        ("font-style", &["oblique 10deg", "italic", "oblique"], &["oblique 100deg", "oblique 10px"]),
        ("font-stretch", &["50%", "condensed", "normal"], &["-5%", "narrower"]),
        (
            "clip-path",
            &["circle(5px) fill-box", "view-box inset(1px)"],
            &["circle(5px) circle(5px)", "fill-box view-box"],
        ),
        ("alignment-baseline", &["middle"], &["top", "center", "bottom", "text-top"]),
        (
            "font",
            &[
                "12px serif",
                "italic bold 12px/1.5 'A B', serif",
                "small-caps 700 condensed 1em sans-serif",
                "caption",
                "normal normal normal normal 12px a",
                "oblique 10deg 12px a",
                // 角度でない長さは文字の大きさ
                "oblique 20px x",
                "bold oblique 40px x",
                "oblique 40px/2 x",
                "normal oblique 3em x",
                "oblique 10DEG 5% a",
            ],
            &[
                "12px",
                "serif",
                "bold serif",
                "12 serif",
                "12px/ serif",
                "italic italic 12px a",
                "12px a, inherit",
                "normal normal normal normal normal 12px a",
                "caption serif",
                "oblique 100deg 12px a",
                "oblique 12px 10deg a",
                "12px serif x",
            ],
        ),
        ("transform", &["rotate(45deg)", "none", "translate(10px, 5px) scale(2)"], &["rotate(45)", "translate(10 5)"]),
        (
            "transform-origin",
            &["center", "10px 20%", "left top 5px", "top left", "center center", "right 10px"],
            &["a", "10px 20px 5%", "top 10px", "left left", "10px left", "left top center", "10 20"],
        ),
        ("paint-order", &["normal", "stroke", "markers fill"], &["fill fill", "paint"]),
        ("filter", &["none", "url(#f)", "blur(2px) url(#g)"], &["bogus(1)", "red"]),
        ("clip-path", &["none", "url(#c)", "circle(5px) fill-box"], &["square(1)"]),
        ("d", &["none", "path(\"M0 0\")"], &["M0 0", "path(M0)"]),
        ("color", &["r\\65 d", "hsl(120deg 50% 50%)"], &["rgb(10deg, 20, 30)"]),
        ("text-decoration", &["underline red"], &[""]),
        ("color", &["#fff"], &["inherit-ish"]),
    ] {
        for v in good {
            assert!(ok(name, v), "{name}: {v} は正しい");
        }
        for v in bad {
            assert!(!ok(name, v), "{name}: {v} は壊れている");
        }
    }
}

#[test]
fn css_wide_keywords() {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let w = |s: &str| wide(s.as_bytes(), Span::new(0, s.len()), &budget).unwrap();
    assert_eq!(w(" inherit "), Some(Wide::Inherit));
    assert_eq!(w("INITIAL"), Some(Wide::Initial));
    assert_eq!(w("revert"), Some(Wide::Revert));
    assert_eq!(w("unset"), Some(Wide::Unset));
    assert_eq!(w("revert-layer"), Some(Wide::RevertLayer));
    assert_eq!(w("inherit red"), None);
    assert_eq!(w("red"), None);
    // transform 属性は SVG の書き方
    assert!(check("transform", "rotate(45) translate(1 2)", true, true));
    assert!(!check("transform", "rotate(45) translate(1 2)", false, true));
}

/// 属性はどの長さも単位のない数を受ける。`d` 属性はパスの書き方（形はパスを作る段で確かめる）。表示の領域の単位は
/// 大きさの決まる文書だけ。
#[test]
fn attributes_and_viewport() {
    assert!(check("width", "10", true, true));
    assert!(check("font-size", "12", true, true));
    assert!(check("transform-origin", "10 20", true, true));
    assert!(check("d", "M0 0 L10 10 Z", true, true));
    assert!(check("d", "garbage", true, true));
    assert!(ok("width", "10vw"));
    assert!(!check("width", "10vw", false, false));
    assert!(!check("x", "5vmin", true, false));
    assert!(!check("font", "1vh serif", false, false));
    for (name, value) in [("text-decoration", "underline 1vw"), ("text-shadow", "1px 2vb red")] {
        assert!(check(name, value, false, true) && !check(name, value, false, false), "{name}");
    }
    // 関数の引数の vw も大きさの決まらない文書では壊れた値
    assert!(!check("clip-path", "circle(10vw)", false, false));
    assert!(check("clip-path", "circle(10vw)", false, true));
    // 値の終わりで閉じない関数は閉じたもの（Chrome と同じ）
    assert!(check("transform", "translate(10px", false, true));
    assert!(check("marker-start", "url(\"#m\"", false, true));
}

/// mask のまとめ・長い名前の形（Chrome で確かめた有効・無効。scratchpad の c2bb-gram。ADR-136）。
#[test]
fn mask_values_follow_chrome() {
    let good = [
        "url(#B)",
        "url(#B) alpha",
        "alpha url(#B)",
        "url(#B) match-source",
        "url(#B) 10px 20px",
        "url(#B) left 10px top",
        "url(#B) 10px top",
        "url(#B) top left 10px",
        "url(#B) 10px 20px / 30px 40px",
        "url(#B) 0 0 / cover",
        "url(#B) 0 0 / 10px auto",
        "url(#B) center/10px",
        "url(#B) repeat space",
        "url(#B) no-repeat no-repeat",
        "url(#B) fill-box stroke-box",
        "url(#B) fill-box fill-box",
        "url(#B) no-clip view-box",
        "url(#B) view-box no-clip",
        "url(#B) exclude",
        "url(#B) calc(10px + 5%)",
        "10px url(#B) alpha no-repeat fill-box add",
        "none",
        "none alpha",
        "alpha",
        "fill-box",
        "linear-gradient(red, blue)",
        "url(#B), url(#A)",
        "URL(#B) ALPHA",
    ];
    let bad = [
        "",
        "url(#B),",
        "url(#B) alpha luminance",
        "url(#B) alpha alpha",
        "url(#B) / 10px",
        "url(#B) repeat repeat-x",
        "url(#B) margin-box",
        "url(#B) border-box border-box border-box",
        "url(#B) no-clip no-clip",
        "url(#B) fill-box view-box no-clip",
        "url(#B) bogus",
        "url(#B) url(#A)",
        "url(#B) 10",
        "url(#B) 10px / 10px 20px 30px",
        "url(#B) add add",
        "url(#B) xor",
        "url(#B) source-over",
        "url(#B) linear-gradient(red, blue)",
        "url(#B) padding",
        "url(#B) text",
        "url(#B) border-area",
        "url(#B) 10px 20px 30px 40px",
        "url(#B) auto",
        "url(#B) 0 0/-10px",
        "url(#B) top 10px",
        "url(#B) 10px left",
        "url(#B) left left",
        "url(#B) inherit",
    ];
    for v in good {
        assert!(ok("mask", v), "mask: {v}");
        assert!(check("mask", v, true, true), "mask 属性: {v}");
    }
    for v in bad {
        assert!(!ok("mask", v), "mask: {v}");
    }
    // -webkit-mask：箱は古い言葉（border・padding・content・text）も受け、fill-box などは受けない
    for v in
        ["url(#B) padding", "url(#B) border text", "url(#B) padding padding", "url(#B) content-box", "url(#B) subtract"]
    {
        assert!(ok("-webkit-mask", v), "-webkit-mask: {v}");
    }
    for v in [
        "url(#B) fill-box",
        "url(#B) view-box",
        "url(#B) no-clip",
        "url(#B) text text",
        "url(#B) padding border content",
        "url(#B) clear",
        "url(#B) xor",
    ] {
        assert!(!ok("-webkit-mask", v), "-webkit-mask: {v}");
    }
    // mask-image（-webkit-mask-image は別名）・mask-mode
    for (name, good, bad) in [
        (
            "mask-image",
            &["url(#B)", "none", "url(#B), url(#A)", "linear-gradient(red, blue)"][..],
            &["url(#B) alpha", "bogus", "url(#B),"][..],
        ),
        ("-webkit-mask-image", &["url(#B)"], &["url(#B) alpha"]),
        (
            "mask-mode",
            &["alpha", "luminance", "match-source", "alpha, luminance", "ALPHA"],
            &["bogus", "alpha luminance", "", "alpha,"],
        ),
    ] {
        for v in good {
            assert!(ok(name, v), "{name}: {v}");
        }
        for v in bad {
            assert!(!ok(name, v), "{name}: {v}");
        }
    }
}

/// mask のまとめの属性は単位のない数も受け、位置・大きさの数学の関数は確かめずに受けて（`Unsure`）まだ描かない。CSS の
/// 有限でない単位のない数は壊れた値。background の calc の中の round() の丸め方・clamp() の none は受ける（C2b-B の 1 回目の
/// レビュー。ADR-137）。
#[test]
fn mask_review1_values() {
    let cx = |attr: bool| Ctx { attr, unitless: attr, numbers: attr, viewport: true };
    let kind = |name: &str| prop(lookup(name.as_bytes(), true).unwrap()).unwrap().kind;
    let run = |name: &str, v: &str, attr: bool| {
        let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
        super::check(kind(name), v.as_bytes(), Span::new(0, v.len()), cx(attr), &budget).unwrap()
    };
    for v in [
        "url(#B) 10 20",
        "url(#B) 0 0 / 10 20",
        "url(#B) alpha 10",
        "url(#B) left 10 top 20 alpha",
        "url(#B) +10 alpha",
        "url(#B) 10e1",
    ] {
        assert_eq!(run("mask", v, true), Check::Sure, "属性 {v}");
        assert_eq!(run("mask", v, false), Check::Bad, "CSS {v}");
    }
    for v in ["url(#B) 1e400 alpha", "url(#B) -1e400 alpha", "url(#B) 0 0 / 1e400 alpha", "url(#B) 1e400%"] {
        assert_eq!(run("mask", v, false), Check::Bad, "{v}");
    }
    for v in [
        "url(#B) calc(10px + 5)",
        "url(#B) calc(10px + red)",
        "url(#B) calc(round(up, 5px, 2px))",
        "url(#B) clamp(none, 10px, none)",
        "url(#B) 0 0 / calc(10px)",
        "url(#B) abs(-10px) alpha",
    ] {
        assert_eq!(run("mask", v, false), Check::Unsure, "{v}");
        assert_eq!(run("-webkit-mask", v, false), Check::Unsure, "-webkit-mask {v}");
    }
    assert_eq!(run("mask", "url(#B) calc(10)", true), Check::Unsure);
    for v in
        ["red calc(round(up, 5px, 2px)) 0", "red clamp(none, 10px, none) 0", "red calc(round(nearest, 5px, 2px)) 0"]
    {
        assert_ne!(run("background", v, false), Check::Bad, "{v}");
    }
}

/// url( の関数は文字列 1 つだけ。引数を確かめない画像の関数（包む関数・mask の light-dark()）は `Unsure`（`@supports` で
/// 分からない）。Chrome と同じ（C2b-B の 2 回目のレビュー。ADR-138）。
#[test]
fn image_functions_review2() {
    let kind = |name: &str| prop(lookup(name.as_bytes(), true).unwrap()).unwrap().kind;
    let run = |name: &str, v: &str| {
        let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
        let cx = Ctx { attr: false, unitless: false, numbers: false, viewport: true };
        super::check(kind(name), v.as_bytes(), Span::new(0, v.len()), cx, &budget).unwrap()
    };
    for name in ["mask", "mask-image", "background-image", "background"] {
        for v in ["url(\"#B\" foo)", "url(\"#B\", \"#A\")", "url(foo \"#B\")"] {
            assert_eq!(run(name, v), Check::Bad, "{name}: {v}");
        }
        for v in ["url( \"#B\" )", "url()", "url(#B)", "url('#B'"] {
            assert_eq!(run(name, v), Check::Sure, "{name}: {v}");
        }
        for v in ["image-set(foo)", "image-set()", "-webkit-image-set(foo)", "-webkit-cross-fade(foo)"] {
            assert_eq!(run(name, v), Check::Unsure, "{name}: {v}");
        }
    }
    for name in ["mask", "mask-image", "-webkit-mask"] {
        assert_eq!(run(name, "light-dark(url(#B), url(#A))"), Check::Unsure, "{name}");
    }
    assert_eq!(run("mask", "light-dark(url(#B), none) alpha"), Check::Unsure);
    assert_eq!(run("background-image", "light-dark(url(#B), url(#A))"), Check::Bad);
}

/// url の要求の修飾子（`cross-origin(anonymous | use-credentials)`・`integrity(<文字列>)`・`referrer-policy(<言葉>)` を
/// それぞれ 1 度まで）は受け、壊れた修飾子は捨てる（Chrome と同じ。C2b-B の 3・4 回目のレビュー。ADR-140）。
#[test]
fn url_modifiers_review3() {
    let kind = |name: &str| prop(lookup(name.as_bytes(), true).unwrap()).unwrap().kind;
    let run = |name: &str, v: &str| {
        let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
        let cx = Ctx { attr: false, unitless: false, numbers: false, viewport: true };
        super::check(kind(name), v.as_bytes(), Span::new(0, v.len()), cx, &budget).unwrap()
    };
    for name in ["mask", "mask-image", "background-image", "background", "-webkit-mask"] {
        for v in [
            "url(\"#B\" cross-origin(anonymous))",
            "url('#B' referrer-policy(no-referrer))",
            "url('#B' integrity('x') CROSS-ORIGIN(use-credentials))",
            "url('#B'integrity('')referrer-policy(strict-origin-when-cross-origin))",
            "url('#B' cross-origin(\\61nonymous))",
        ] {
            assert_eq!(run(name, v), Check::Sure, "{name}: {v}");
        }
        for m in [
            "foo",
            "foo(bar)",
            "src(x)",
            "cross-origin(foo)",
            "cross-origin()",
            "cross-origin(none)",
            "cross-origin(anonymous,)",
            "integrity()",
            "integrity(x)",
            "integrity('a' 'b')",
            "integrity(url(x))",
            "referrer-policy(foo)",
            "referrer-policy(default)",
            "referrer-policy(no-referrer origin)",
            "cross-origin(anonymous) cross-origin(anonymous)",
        ] {
            let v = format!("url('#B' {m})");
            assert_eq!(run(name, &v), Check::Bad, "{name}: {v}");
        }
    }
    assert_eq!(run("background", "url('#x' cross-origin(foo)) red"), Check::Bad);
    // 正しい修飾子のあとの別の字句は壊れた値。値の終わりで閉じない修飾子は引数があれば受ける（Chrome と同じ。5 回目のレビュー）
    assert_eq!(run("background-image", "url('#B' cross-origin(anonymous) foo)"), Check::Bad);
    assert_eq!(run("background", "#ff0000 url('#x' cross-origin(anonymous"), Check::Sure);
    assert_eq!(run("background", "#ff0000 url('#x' cross-origin("), Check::Bad);
}
