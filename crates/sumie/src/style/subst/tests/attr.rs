//! `attr()`・`env()` の試験。表はどれも Chrome 159 で測ったもの（`CSS.supports` と、`--q:attr(data-x 型,代わり)` の値）。

use super::{budget, node, of, with};
use crate::xml::lex::Span;

/// 書き方：値・`fill` の値として正しいか・カスタムプロパティの値として正しいか。
const SYNTAX: &[(&str, bool, bool)] = &[
    ("attr(x)", true, true),
    ("attr( x )", true, true),
    ("attr(x,)", true, true),
    ("attr(x, )", true, true),
    ("attr(x,red)", true, true),
    ("attr(x,red,blue)", true, true),
    ("attr(x,{a})", true, true),
    ("attr(x,{a} b)", true, true),
    ("attr(x,;)", false, false),
    ("attr()", false, false),
    ("attr(,red)", false, false),
    ("attr(x y)", true, true),
    ("attr(x px)", true, true),
    ("attr(x PX)", true, true),
    ("attr(x %)", true, true),
    ("attr(x px,1)", true, true),
    ("attr(x deg)", true, true),
    ("attr(x s)", true, true),
    ("attr(x hz)", true, true),
    ("attr(x dpi)", true, true),
    ("attr(x fr)", true, true),
    ("attr(x x)", true, true),
    ("attr(x em)", true, true),
    ("attr(x dvw)", true, true),
    ("attr(x cqw)", true, true),
    ("attr(x foo)", true, true),
    ("attr(x string)", true, true),
    ("attr(x raw-string)", true, true),
    ("attr(x RAW-STRING)", true, true),
    ("attr(x number)", true, true),
    ("attr(x integer)", true, true),
    ("attr(x color)", true, true),
    ("attr(x url)", true, true),
    ("attr(x length)", true, true),
    ("attr(x type(<color>))", true, true),
    ("attr(x TYPE(<color>))", true, true),
    ("attr(x type(<COLOR>))", false, false),
    ("attr(x type( <color> ))", true, true),
    ("attr(x type(<color> | <length>))", true, true),
    ("attr(x type(<color>|<length>))", true, true),
    ("attr(x type(<length>+))", true, true),
    ("attr(x type(<length>#))", true, true),
    ("attr(x type(<length> +))", false, false),
    ("attr(x type(<length>+#))", false, false),
    ("attr(x type(*))", true, true),
    ("attr(x type( * ))", true, true),
    ("attr(x type(* | <length>))", false, false),
    ("attr(x type(a))", true, true),
    ("attr(x type(a | b))", true, true),
    ("attr(x type(\"<color>\"))", false, false),
    ("attr(x type(\"*\"))", false, false),
    ("attr(x type())", false, false),
    ("attr(x type(<url>))", false, false),
    ("attr(x type(<image>))", true, true),
    ("attr(x type(<string>))", true, true),
    ("attr(x type(<number>))", true, true),
    ("attr(x type(<integer>))", true, true),
    ("attr(x type(<angle>))", true, true),
    ("attr(x type(<time>))", true, true),
    ("attr(x type(<resolution>))", true, true),
    ("attr(x type(<flex>))", false, false),
    ("attr(x type(<percentage>))", true, true),
    ("attr(x type(<length-percentage>))", true, true),
    ("attr(x type(<custom-ident>))", true, true),
    ("attr(x type(<ident>))", false, false),
    ("attr(x type(<dashed-ident>))", false, false),
    ("attr(x type(<transform-function>))", true, true),
    ("attr(x type(<transform-list>))", true, true),
    ("attr(x type(<transform-list>#))", false, false),
    ("attr(x type(<foo>))", false, false),
    ("attr(x type(<number [0,1]>))", false, false),
    ("attr(x type(<number>) red)", false, false),
    ("attr(x type(<color>),red)", true, true),
    ("attr(x type(<color>)px)", false, false),
    ("attr(x type(<color>) , red)", true, true),
    ("attr(a|x)", false, false),
    ("attr(|x)", false, false),
    ("attr(*|x)", false, false),
    ("attr(a | x)", false, false),
    ("attr(1x)", false, false),
    ("attr(\"x\")", false, false),
    ("attr(--x)", true, true),
    ("attr(\\78)", true, true),
    ("attr(x/**/px)", true, true),
    ("attr(x/**/,red)", true, true),
    ("attr(var(--a))", false, false),
    ("attr(x var(--a))", false, false),
    ("attr(x,var(--a))", true, true),
    ("attr(x,var(a))", false, false),
    ("attr(x,attr())", false, false),
    ("attr(x,attr(y))", true, true),
    ("attr(x,env())", false, false),
    ("ATTR(x)", true, true),
    ("attr(x", true, true),
    ("attr(x type(<color>)", true, true),
    ("attr(x !important)", false, false),
    ("attr(x type(inherit))", false, false),
    ("attr(x type(initial | b))", false, false),
    ("attr(x type(<color> || <length>))", false, false),
    ("attr(x type(|<color>))", false, false),
    ("env(x)", true, true),
    ("env(x,)", true, true),
    ("env(x,red)", true, true),
    ("env( x )", true, true),
    ("env()", false, false),
    ("env(1)", false, false),
    ("env(x 1)", true, true),
    ("env(x 1 2)", true, true),
    ("env(x 1 2,red)", true, true),
    ("env(x -1)", false, false),
    ("env(x 1.5)", false, false),
    ("env(x a)", false, false),
    ("env(x 1 a)", false, false),
    ("env(--x)", true, true),
    ("env(x,{a} b)", true, true),
    ("env(x,var(--a))", true, true),
    ("env(x,env())", false, false),
    ("env(x var(--a))", false, false),
    ("env(var(--a))", false, false),
    ("ENV(x)", true, true),
    ("env(x 1e0)", false, false),
    ("env(x +1)", true, true),
    ("env(x calc(1))", false, false),
    ("env(x,red,blue)", true, true),
    ("attr(x type(< color>))", false, false),
    ("attr(x type(<color >))", false, false),
    ("attr(x type(<color>/**/))", true, true),
    ("attr(x type(<color>/**/+))", true, true),
    ("attr(x type(<color", false, false),
    ("attr(x type(<color>", true, true),
    ("attr(x type(<length>|))", false, false),
    ("attr(x type(<length>||a))", false, false),
    ("attr(x type(a+))", true, true),
    ("attr(x type(a#))", true, true),
    ("attr(x type(a +))", false, false),
    ("attr(x type(A | a))", true, true),
    ("attr(x type(auto))", true, true),
    ("attr(x type(none | <color>))", true, true),
    ("attr(x type(default))", false, false),
    ("attr(x type(unset))", false, false),
    ("attr(x type(revert-layer))", false, false),
    ("attr(x type(a b))", false, false),
    ("attr(x type(<color> a))", false, false),
    ("attr(x type(<transform-list>+))", false, false),
    ("attr(x type(<transform-function>+))", true, true),
    ("attr(x type(<transform-function>#))", true, true),
    ("attr(x type(<string>+))", true, true),
    ("attr(x type(<custom-ident>+))", true, true),
    ("attr(x type(<image>+))", true, true),
    ("attr(x type(1))", false, false),
    ("attr(x type(\\2a))", true, true),
    ("attr(x type(--a))", true, true),
    ("attr(x type(<\\63olor>))", true, true),
    ("attr(x type(*) ,)", true, true),
    ("attr(x type(**))", false, false),
    ("attr(x type(*+))", false, false),
    ("attr(x type (<color>))", false, false),
    ("attr(x (px))", false, false),
    ("attr(x %%)", false, false),
    ("attr(x % px)", false, false),
    ("attr(x 5)", false, false),
    ("attr(x \"px\")", false, false),
    ("attr(inherit)", true, true),
    ("attr(x inherit)", true, true),
    ("attr(x,!)", false, false),
    ("attr(x,!important)", false, false),
    ("attr(x,a])", false, false),
    ("attr(x,\"a", true, true),
    ("attr(x,url(a b))", false, false),
    ("attr(x,{})", true, true),
    ("attr({x})", false, false),
    ("env(inherit)", true, true),
    ("env(x,!)", false, false),
    ("env(x,;)", false, false),
    ("env(x 0,)", true, true),
    ("env(x 00)", true, true),
    ("env(x -0)", true, true),
    ("env(x +0 1)", true, true),
    ("env(x,,)", true, true),
    ("env(x 99999999999)", true, true),
    ("env(x 1,2,3)", true, true),
    ("env(\"x\")", false, false),
    ("env(x y)", false, false),
    ("env(\\78)", true, true),
    ("var(--a,attr(x type(<color>)))", true, true),
    ("var(--a,attr(x y z))", false, false),
    ("var(--a,env(1))", false, false),
    ("{attr(x)}", true, true),
    ("a {attr(x)}", false, true),
    ("attr(x) {a}", false, true),
    ("attr(x);b", false, false),
    ("attr(x) !x", false, false),
    ("[attr(x)", true, true),
    ("attr(x))", false, false),
    ("attr(x type(<number>))attr(y px)", true, true),
    ("attr(x type(<syntax>))", false, false),
    ("attr(x type(<url>+))", false, false),
];

/// 型と属性の値：型に合うか（合わなければ代わりの値）。
const VALUES: &[(&str, &str, bool)] = &[
    ("px", "12", true),
    ("px", " 12 ", false),
    ("px", "12px", false),
    ("px", "+12", true),
    ("px", "-3", true),
    ("px", "1e2", true),
    ("px", "1.5", true),
    ("px", ".5", true),
    ("px", "calc(1 + 2)", false),
    ("px", "", false),
    ("px", "12 13", true),
    ("px", "var(--n)", false),
    ("px", "attr(y px)", false),
    ("px", "attr(y)", false),
    ("px", "0x10", false),
    ("px", "1e999", true),
    ("px", "abc", false),
    ("px", "12/**/", true),
    ("px", "/**/12", true),
    ("px", "12;", true),
    ("px", "12!important", true),
    ("px", "min(3,4)", false),
    ("px", "--n", false),
    ("%", "12", true),
    ("%", "12%", false),
    ("%", "calc(1 + 2)", false),
    ("%", "", false),
    ("", "a b", true),
    ("", "", true),
    ("", "url(#x)", true),
    ("", "\"q\"", true),
    ("", "red", true),
    ("raw-string", "a b", true),
    ("raw-string", "", true),
    ("raw-string", "var(--n)", true),
    ("number", "12", true),
    ("number", "12px", false),
    ("number", "calc(1 + 2)", false),
    ("number", "", false),
    ("number", "a", false),
    ("type(<number>)", "12", true),
    ("type(<number>)", " .5 ", true),
    ("type(<number>)", "calc(1 + 2)", true),
    ("type(<number>)", "12px", false),
    ("type(<number>)", "calc(1em/1px)", true),
    ("type(<number>)", "NaN", false),
    ("type(<number>)", "calc(NaN)", true),
    ("type(<number>)", "calc(1/0)", true),
    ("type(<integer>)", "12", true),
    ("type(<integer>)", "1.5", false),
    ("type(<integer>)", "calc(1.5)", true),
    ("type(<integer>)", "1e2", false),
    ("type(<integer>)", "+3", true),
    ("type(<length>)", "12", false),
    ("type(<length>)", "12px", true),
    ("type(<length>)", "0", true),
    ("type(<length>)", "2em", true),
    ("type(<length>)", "calc(1px + 2em)", true),
    ("type(<length>)", "5%", false),
    ("type(<length>)", "calc(1px + 5%)", false),
    ("type(<length>)", "1dvw", true),
    ("type(<length>)", "1cqw", true),
    ("type(<length>)", "10vw", true),
    ("type(<length>)", "inherit", false),
    ("type(<length>)", "", false),
    ("type(<percentage>)", "5%", true),
    ("type(<percentage>)", "5", false),
    ("type(<percentage>)", "calc(5% + 1%)", true),
    ("type(<percentage>)", "0", false),
    ("type(<length-percentage>)", "5%", true),
    ("type(<length-percentage>)", "calc(5% + 1px)", true),
    ("type(<length-percentage>)", "0", true),
    ("type(<length-percentage>)", "3px", true),
    ("type(<angle>)", "5deg", true),
    ("type(<angle>)", "0", false),
    ("type(<angle>)", "1turn", true),
    ("type(<angle>)", "calc(1turn/2)", true),
    ("type(<color>)", "red", true),
    ("type(<color>)", "#f00", true),
    ("type(<color>)", "rgb(1 2 3)", true),
    ("type(<color>)", "currentcolor", true),
    ("type(<color>)", "Canvas", true),
    ("type(<color>)", "oklch(.5 0 0)", true),
    ("type(<color>)", "color-mix(in srgb,red,blue)", true),
    ("type(<color>)", "url(#x)", false),
    ("type(<color>)", "RED", true),
    ("type(<color>)", "transparent", true),
    ("type(<color>)", "inherit", false),
    ("type(<color>)", "", false),
    ("type(<custom-ident>)", "abc", true),
    ("type(<custom-ident>)", "red", true),
    ("type(<custom-ident>)", "inherit", false),
    ("type(<custom-ident>)", "initial", false),
    ("type(<custom-ident>)", "default", false),
    ("type(<custom-ident>)", "none", true),
    ("type(<custom-ident>)", "a b", false),
    ("type(<custom-ident>)", "\"a\"", false),
    ("type(<custom-ident>)", "--a", true),
    ("type(<custom-ident>)", "1a", false),
    ("type(<custom-ident>)", "revert-layer", false),
    ("type(<string>)", "\"a b\"", true),
    ("type(<string>)", "'x'", true),
    ("type(<string>)", "a", false),
    ("type(<string>)", "\"a\" \"b\"", false),
    ("type(<string>)", "\"\"", true),
    ("type(<length>)", "calc(1dvw + 1px)", true),
    ("type(<length>)", "calc(1dvw + 1)", false),
    ("type(<length>)", "calc(1dvw + 1%)", false),
    ("type(<length-percentage>)", "calc(1dvw + 1%)", true),
    ("type(<length>+)", "1px 2px", true),
    ("type(<length>+)", "1px", true),
    ("type(<length>+)", "", false),
    ("type(<length>+)", "1px,2px", false),
    ("type(<length>+)", "1px 2", false),
    ("type(<length>+)", "1em 2px", true),
    ("type(a#)", "a", true),
    ("type(a#)", "a,a", true),
    ("type(a#)", "a, a ,a", true),
    ("type(a#)", "a,A", false),
    ("type(a#)", "a,b", false),
    ("type(a#)", "a,", false),
    ("type(a#)", ",a", false),
    ("type(a#)", "a a", false),
    ("type(a#)", "", false),
    ("type(a+)", "a a", true),
    ("type(a+)", "a/**/a", true),
    ("type(a+)", "a  a/**/", true),
    ("type(a+)", "a,a", false),
    ("type(a+)", "a b", false),
    ("type(a+)", "a", true),
    ("type(a+)", "", false),
    ("type(a)", "a a", false),
    ("type(a)", "/**/a ", true),
    ("type(a)", "\\61", true),
    ("type(a#)", "\\61,a", true),
    ("type(b | a#)", "a,a", true),
    ("type(a# | b#)", "b,b", true),
    ("type(a+ | b#)", "b b", false),
    ("type(a|a#|a+)", "a a", true),
    ("type(<color># | a#)", "red,a", false),
    ("type(<color># | a#)", "a,a", true),
    ("type(a#)", "a,(a)", false),
    ("type(a+)", "a()", false),
    ("type(a)", "a()", false),
    ("type(a#)", "a,,a", false),
    ("type(<number># | <number>+)", "1 2", true),
    ("type(<number># | <number>#)", "1, 2", true),
    ("type(<number># | <number>)", "1 2", false),
    ("type(<length>#)", "1px, 2px", true),
    ("type(<length>#)", "1px 2px", false),
    ("type(<length>#)", "1px,", false),
    ("type(<length>#)", "1px", true),
    ("type(<length> | <percentage>)", "1px", true),
    ("type(<length> | <percentage>)", "5%", true),
    ("type(<length> | <percentage>)", "3", false),
    ("type(auto | <length>)", "auto", true),
    ("type(auto | <length>)", "AUTO", false),
    ("type(auto | <length>)", "1px", true),
    ("type(auto | <length>)", "none", false),
    ("type(<image>)", "url(#x)", true),
    ("type(<image>)", "linear-gradient(red,blue)", true),
    ("type(<image>)", "none", false),
    ("type(<transform-function>)", "rotate(5deg)", true),
    ("type(<transform-function>)", "rotate(5)", false),
    ("type(<transform-function>)", "rotate(5deg) scale(2)", false),
    ("type(<transform-function>)", "translate(1em)", true),
    ("type(<transform-list>)", "rotate(5deg) scale(2)", true),
    ("type(<transform-list>)", "none", true),
    ("type(<transform-list>)", "rotate(5deg)", true),
    ("type(<time>)", "5s", true),
    ("type(<time>)", "5", false),
    ("type(<resolution>)", "5dppx", true),
    ("type(<resolution>)", "5x", true),
    ("type(<resolution>)", "5dpi", true),
    ("type(*)", "a  b ", true),
    ("type(*)", "", true),
    ("type(*)", "url(#x)", true),
    ("type(*)", "{a}", true),
    ("type(*)", "a {b} c", true),
    ("type(*)", "(a", true),
    ("type(*)", "a;b", false),
    ("type(*)", "a]", false),
    ("type(*)", "var(--n)", true),
    ("type(*)", "inherit", false),
    ("type(*)", "\"a", true),
    ("type(*)", "a!b", false),
    ("type(*)", "/* */", true),
    ("type(*)", "a/*", true),
    ("type(*)", "calc(1 + 2)", true),
    ("em", "2", true),
    ("deg", "5", true),
    ("deg", "5deg", false),
    ("s", "5", true),
    ("foo", "5", false),
    ("string", "a", false),
    ("integer", "5", false),
    ("color", "red", false),
    ("url", "#x", false),
    ("dvw", "3", true),
    ("x", "3", false),
    ("fr", "3", true),
    ("hz", "3", true),
];

/// XML の属性の値にする字。
fn quote(v: &str) -> String {
    v.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;").replace('\n', "&#10;")
}

/// 属性 `attrs` と `style` 属性 `css` を書いた `<path>` の、`name` の指定の値。
fn styled(attrs: &str, css: &str, name: &str) -> String {
    let css = quote(css);
    let body = format!("<g data-x=\"out\" style=\"--n:7\"><path id=\"a\" {attrs} style=\"{css}\"/></g>");
    of(&body, "a", name)
}

#[test]
fn syntax_is_checked_when_declared() {
    let b = budget();
    for &(v, plain, custom) in SYNTAX {
        let all = Span { start: 0, end: v.len() as u32 };
        assert_eq!(super::super::well_formed(v.as_bytes(), all, &b).unwrap(), plain, "{v}");
        // 深さ 0 の `;` は、宣言の並びの中では宣言の終わり
        if v.ends_with(";b") {
            continue;
        }
        // 壊れた宣言は落ち、前の宣言が生きる
        let got = styled("", &format!("--q:lime;fill:var(--q,red);--q:{v}"), "fill");
        assert_eq!(got != "lime", custom, "--q:{v}");
    }
}

#[test]
fn values_fit_their_types() {
    for &(ty, v, fits) in VALUES {
        let attrs = format!("y=\"4\" data-x=\"{}\"", quote(v));
        let got = styled(&attrs, &format!("--q:attr(data-x {ty},lime);fill:var(--q)"), "fill");
        assert_eq!(got != "lime", fits, "{ty} {v:?}: {got}");
    }
}

/// `env()` の名前。どの表示の余白も 0 で、番号を付けた名前には値がない。
#[test]
fn environment_names() {
    let env = |v: &str| styled("", &format!("--n:5;stroke-dasharray:{v}"), "stroke-dasharray");
    for side in ["top", "right", "bottom", "left"] {
        for kind in ["safe-area-inset", "safe-area-max-inset", "keyboard-inset"] {
            assert_eq!(env(&format!("env({kind}-{side},9)")), "0px");
            assert_eq!(env(&format!("env({kind}-{side} 0,9)")), "9");
        }
    }
    assert_eq!(env("env(keyboard-inset-width)"), "0px");
    assert_eq!(env("env(keyboard-inset-height,9)"), "0px");
    assert_eq!(env("env(preferred-text-scale,9)"), "1");
    assert_eq!(env("env(preferred-text-scale 0,9)"), "9");
    for none in [
        "SAFE-AREA-INSET-TOP",
        "titlebar-area-x",
        "titlebar-area-width",
        "viewport-segment-width",
        "viewport-segment-top 0 0",
        "fold-top",
        "hairline-width",
        "x",
    ] {
        assert_eq!(env(&format!("env({none},9)")), "9");
        assert_eq!(env(&format!("env({none})")), "<unset>");
    }
    assert_eq!(env("env(x,var(--n))"), "5");
    assert_eq!(env("env(x,)3"), "3");
    assert_eq!(env("ENV(safe-area-inset-top)"), "0px");
    assert_eq!(env("calc(env(safe-area-inset-left) + 3px)"), "calc(0px + 3px)");
}

const G: &str = "data-x=\"url(#g)\"";

/// 場面ごとの値：属性・宣言・見るプロパティ・値。
const SCENES: &[(&str, &str, &str, &str)] = &[
    // 数に単位を付ける
    ("data-x=\"5\"", "width:attr(data-x px)", "width", "5px"),
    ("data-x=\"5\"", "width:attr(data-x%)", "width", "5%"),
    ("data-x=\"5\"", "width:attr(/**/data-x/**/ /**/px/**/ , 3)", "width", "5px"),
    ("data-x=\"5\"", "stroke-width:attr(data-x type(<number>))", "stroke-width", "5"),
    ("data-x=\"5\"", "stroke-dasharray:attr(data-x px)attr(data-x px)", "stroke-dasharray", "5px5px"),
    ("data-x=\"5\"", "width:attr(DATA-X px)", "width", "<unset>"),
    // 代わりの値
    ("", "width:attr(data-y px,3px)", "width", "3px"),
    ("", "width:attr(data-y px)", "width", "<unset>"),
    ("data-x=\"1\"", "--q:attr(data-x px,var(--q));width:var(--q)", "width", "1px"),
    ("", "--q:attr(data-y px,var(--q));width:var(--q)", "width", "<unset>"),
    ("", "fill:attr(data-y type(*),inherit)", "fill", "<inherit>"),
    // カスタムプロパティは、それを書いた要素の属性を引く
    ("data-x=\"7\"", "--q:attr(data-x px);width:var(--q)", "width", "7px"),
    // 属性の値の中の参照と輪
    ("data-x=\"attr(data-y type(*))\" data-y=\"red\"", "fill:attr(data-x type(<color>))", "fill", "red"),
    ("data-x=\"var(--n)\"", "stroke-width:attr(data-x type(<number>))", "stroke-width", "7"),
    ("data-x=\"attr(data-x type(*))\"", "fill:attr(data-x type(*),lime)", "fill", "lime"),
    ("data-x=\"attr(data-x type(*),red)\"", "fill:attr(data-x type(*),lime)", "fill", "lime"),
    (
        "data-x=\"attr(data-y type(*),red)\" data-y=\"attr(data-x type(*),blue)\"",
        "fill:attr(data-x type(*),lime)",
        "fill",
        "lime",
    ),
    ("data-x=\"attr(data-x)\"", "font-family:attr(data-x type(*),serif)", "font-family", "serif"),
    ("data-x=\"attr(data-x px,3)\"", "font-family:attr(data-x type(*),serif)", "font-family", "serif"),
    ("data-x=\"attr(data-x)\"", "font-family:attr(data-x)", "font-family", "\"attr(data-x)\""),
    (
        "data-x=\"attr(data-y)\" data-y=\"attr(data-x)\"",
        "font-family:attr(data-x type(*))",
        "font-family",
        "\"attr(data-x)\"",
    ),
    ("data-x=\"var(--q,red)\"", "--q:attr(data-x type(*),lime);fill:var(--q)", "fill", "<unset>"),
    ("data-x=\"var(--q,red)\"", "--q:attr(data-x type(*),lime);fill:var(--q,blue)", "fill", "blue"),
    // 輪で壊れた属性の値は、輪の外では解き直す
    ("data-x=\"var(--q,red)\"", "--q:attr(data-x type(*));fill:attr(data-x type(*),lime)", "fill", "red"),
    (
        "data-x=\"attr(data-y type(*))\" data-y=\"3\"",
        "stroke-dasharray:attr(data-x type(*)) attr(data-y type(*))",
        "stroke-dasharray",
        "3 3",
    ),
    // 使った代わりの値の中で、同じ属性をもう 1 度引けば輪（書いた所の外側だけ）
    ("", "font-family:attr(data-y px,attr(data-y))", "font-family", "<unset>"),
    ("data-x=\"red\"", "fill:attr(data-x px,attr(data-x type(*)))", "fill", "<unset>"),
    ("data-x=\"red\"", "fill:attr(data-x px,var(--no,attr(data-x type(*),lime)))", "fill", "<unset>"),
    ("data-y=\"5\"", "width:attr(data-x px,attr(data-y px,attr(data-x px)))", "width", "5px"),
    ("", "stroke-dasharray:attr(data-x px,1) attr(data-x px,2)", "stroke-dasharray", "1 2"),
    ("", "width:attr(data-x px,attr(data-y px,attr(data-z px,attr(data-x px,3px))))", "width", "<unset>"),
    (
        "",
        "stroke-dasharray:attr(data-x px,var(--n,attr(data-x px,1)) attr(data-x px,2))",
        "stroke-dasharray",
        "<unset>",
    ),
    // 属性どうしの輪で壊れた属性の、代わりの値の中の `var()` は壊れる
    ("data-x=\"attr(data-x type(*))\"", "stroke-width:attr(data-x type(*),var(--n))", "stroke-width", "<unset>"),
    ("data-x=\"attr(data-x type(*))\"", "stroke-width:attr(data-x type(*),env(x,var(--n)))", "stroke-width", "<unset>"),
    ("data-x=\"attr(data-x type(*))\"", "stroke-dasharray:attr(data-x type(*),3) var(--n)", "stroke-dasharray", "3 7"),
    (
        "data-x=\"attr(data-x type(*))\" data-y=\"var(--n)\"",
        "stroke-width:attr(data-x type(*),attr(data-y type(*)))",
        "stroke-width",
        "7",
    ),
    (
        "data-x=\"attr(data-y type(*))\" data-y=\"attr(data-x type(*))\"",
        "stroke-width:attr(data-x type(*),var(--n))",
        "stroke-width",
        "<unset>",
    ),
    (
        "data-x=\"attr(data-y type(*))\" data-y=\"attr(data-y type(*))\"",
        "stroke-width:attr(data-x type(*),var(--n))",
        "stroke-width",
        "7",
    ),
    (
        "data-x=\"red\" data-y=\"attr(data-x px,attr(data-x type(*)))\"",
        "stroke-width:attr(data-y type(*),var(--n))",
        "stroke-width",
        "7",
    ),
    // カスタムプロパティを通る輪なら壊れない
    (
        "data-x=\"var(--p)\"",
        "--p:attr(data-x type(*),1);--q:attr(data-x type(*),var(--n));stroke-width:var(--q)",
        "stroke-width",
        "7",
    ),
    // `attr()` から来た `url()` は使えない
    (G, "fill:lime;fill:attr(data-x type(*))", "fill", "<unset>"),
    (G, "--q:attr(data-x type(*));fill:var(--q)", "fill", "<unset>"),
    ("", "fill:attr(data-y type(*),url(#g))", "fill", "<unset>"),
    ("", "--u:url(#g);fill:attr(data-y type(*),var(--u))", "fill", "<unset>"),
    ("data-x=\"var(--u)\"", "--u:url(#g);fill:attr(data-x type(*))", "fill", "<unset>"),
    ("", "fill:attr(data-y type(*),var(--no,url(#g)))", "fill", "<unset>"),
    ("", "fill:attr(data-y type(*),) url(#g)", "fill", " url(#g)"),
    ("", "fill:var(--no,attr(data-y type(*),) url(#g))", "fill", " url(#g)"),
    // 値の頭のものだけは、読み飛ばして残りを使う
    (G, "fill:attr(data-x type(*)) url(#h)", "fill", "<unset>"),
    (G, "filter:attr(data-x type(*)) url(#h)", "filter", "<unset>"),
    (G, "mask-image:attr(data-x type(*)) none", "mask-image", "<unset>"),
    (G, "marker-start:attr(data-x type(*)) none", "marker-start", "<unset>"),
    (G, "fill:attr(data-x type(*)) lime", "fill", "lime"),
    (G, "fill:attr(data-x type(*)) none", "fill", "<unset>"),
    (G, "fill:attr(data-x type(*)) currentColor", "fill", "currentColor"),
    (G, "fill:attr(data-x type(*)) foo", "fill", "<unset>"),
    (G, "stroke:attr(data-x type(*)) rgb(1 2 3)", "stroke", "rgb(1 2 3)"),
    (G, "filter:attr(data-x type(*))", "filter", "<unset>"),
    (G, "filter:attr(data-x type(*)) blur(5px)", "filter", "blur(5px)"),
    (G, "filter:blur(5px) attr(data-x type(*))", "filter", "<unset>"),
    (G, "clip-path:attr(data-x type(*)) fill-box", "clip-path", "fill-box"),
    (G, "mask-image:attr(data-x type(*)),linear-gradient(red,blue)", "mask-image", "<unset>"),
    ("data-x=\"red\"", "fill:url(#g) attr(data-x type(<color>))", "fill", "url(#g) red"),
    ("data-x=\"#g\"", "fill:lime;fill:url(attr(data-x type(*)))", "fill", "lime"),
    // 引ける名前
    ("fill=\"red\"", "stroke:attr(fill type(<color>))", "stroke", "red"),
    ("viewBox=\"5\"", "width:attr(viewBox px)", "width", "5px"),
    ("viewBox=\"5\"", "width:attr(viewbox px)", "width", "<unset>"),
    ("xlink:href=\"5\"", "width:attr(href px,3px)", "width", "3px"),
    // 値の書き方
    ("data-x=\"red!important\"", "fill:attr(data-x type(*),lime)", "fill", "lime"),
    ("data-x=\"\\72 ed\"", "fill:attr(data-x type(<color>))", "fill", "\\72 ed"),
    ("data-x=\"inherit\"", "fill:attr(data-x type(*))", "fill", "<unset>"),
    ("data-x=\"revert-layer\"", "--a:1;--q:attr(data-x type(*),2);--r:3;stroke-width:var(--q)", "stroke-width", "2"),
    // 単位のない 0 の長さは、計算の中でも使える
    ("data-x=\"0\"", "width:calc(attr(data-x type(<length>)) + 1px)", "width", "calc(0px + 1px)"),
    // 属性の多い要素
    (
        "a='1' b='2' c='3' e='5' f='6' g='7' h='8' i='9' j='10' k='11' l='12' m='13' n='14' o='15' p='16' q='17' r='18'",
        "stroke-dasharray:attr(a type(*)) attr(d type(*),0) attr(j type(*)) attr(r type(*)) attr(s type(*),0) attr(A type(*),0)",
        "stroke-dasharray",
        "1 0 10 18 0 0",
    ),
    ("data-x=\"red \"", "fill:attr(data-x type(*))", "fill", "red"),
    // 文字列
    ("data-x=\"Foo, Bar\"", "font-family:attr(data-x)", "font-family", "\"Foo, Bar\""),
    ("data-x=\"a\\b&quot;&#10;c\"", "font-family:attr(data-x)", "font-family", "\"a\\\\b\\\"\\a c\""),
    ("", "font-family:attr(data-y)", "font-family", "\"\""),
    ("", "font-family:attr(data-y,serif)", "font-family", "serif"),
    ("", "font-family:attr(data-y raw-string)", "font-family", "<unset>"),
];

#[test]
fn scenes() {
    for &(attrs, css, name, want) in SCENES {
        assert_eq!(styled(attrs, css, name), want, "{attrs} {css}");
        // `<style>` の規則でも同じ（置き場が違う）
        let sheet = format!("<style><![CDATA[#a{{{css}}}]]></style>");
        let body = format!("{sheet}<g data-x=\"out\" style=\"--n:7\"><path id=\"a\" {attrs}/></g>");
        assert_eq!(of(&body, "a", name), want, "<style> {attrs} {css}");
    }
}

/// `use` の `width`・`height` を渡す参照先の写しでは、`attr(width …)` は `use` に書いた値。
#[test]
fn sizes_of_use_replace_the_attributes() {
    let height = |target: &str, sizes: &str| {
        let body = format!("<symbol id=\"s\" {target}/><use id=\"a\" href=\"#s\" {sizes}/>");
        with(&body, |d| {
            d.styles.of(node(d, "a")).iter().map(|s| s.value.of(d.bufs().of(s.src)).to_vec()).collect::<Vec<_>>()
        })
    };
    assert_eq!(height("width=\"40\"", "width=\"70\" height=\"attr(width px)\""), [b"70px"]);
    assert_eq!(height("width=\"40\"", "height=\"attr(width px)\""), [b"40px"]);
    assert_eq!(height("data-w=\"30\"", "data-w=\"9\" height=\"attr(data-w px)\""), [b"30px"]);
    // 上書きは、渡す写しの中だけ
    let after = |style: &str| {
        let body = format!(
            "<symbol id=\"s\" width=\"40\"/><use id=\"u\" href=\"#s\" width=\"70\" height=\"attr(width px)\" style=\"{style}\"/>\
             <rect id=\"a\" width=\"9\" style=\"stroke-width:attr(width px)\"/>"
        );
        with(&body, |d| {
            ["u", "a"].map(|id| {
                let specs = d.styles.of(node(d, id));
                let s = specs
                    .iter()
                    .find(|s| crate::style::props::prop(s.prop).is_some_and(|p| p.name == b"stroke-width"))
                    .unwrap();
                String::from_utf8(s.value.of(d.bufs().of(s.src)).to_vec()).unwrap()
            })
        })
    };
    assert_eq!(after("stroke-width:attr(width px)"), ["70px", "9px"]);
    let custom = "width=\"40\" style=\"--h:attr(width px)\"";
    assert_eq!(height(custom, "width=\"70\" height=\"var(--h)\""), [b"70px"]);
}
