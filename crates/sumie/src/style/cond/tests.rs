#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

fn m(q: &str, size: Option<(f64, f64)>, scheme: ColorScheme) -> bool {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let env = Env { color_scheme: scheme, size, font_size: 16.0 };
    media(q.as_bytes(), Span::new(0, q.len()), &env, &budget).unwrap()
}

#[test]
fn media_queries() {
    let s = Some((100.0, 50.0));
    let l = ColorScheme::Light;
    for (q, want) in [
        ("", true),
        ("screen", true),
        ("all", true),
        ("print", false),
        ("SCREEN", true),
        ("not print", true),
        ("not screen", false),
        ("only screen", true),
        ("print, screen", true),
        ("screen and (min-width: 50px)", true),
        ("screen and (min-width: 200px)", false),
        ("(max-width: 100px)", true),
        ("(width >= 101px)", false),
        ("(width > 99px)", true),
        ("(50px <= width <= 150px)", true),
        ("(width < 100px)", false),
        ("(width <= 100px)", true),
        ("(orientation: landscape)", true),
        ("(min-aspect-ratio: 1)", true),
        ("(prefers-color-scheme: dark)", false),
        ("(prefers-color-scheme: light)", true),
        ("(prefers-reduced-motion: reduce)", false),
        ("(prefers-reduced-motion)", false),
        ("(color)", true),
        ("(hover)", false),
        ("(bogus: 1)", false),
        ("not (bogus: 1)", false),
        ("(min-width: 10em)", false),
        ("(min-width: 3em)", true),
        ("not ((width < 10px) or (height < 10px))", true),
        ("(width > 10px) and (height > 60px)", false),
        ("screen and print", false),
        ("garbage!, screen", true),
        ("(width = 100px)", true),
        ("(width < = 100px)", false),
    ] {
        assert_eq!(m(q, s, l), want, "{q}");
    }
    // 大きさが決まらない文書では大きさの条件は偽
    assert!(!m("(min-width: 1px)", None, l));
    assert!(!m("not (min-width: 1px)", None, l));
    assert!(m("(prefers-color-scheme: dark)", None, ColorScheme::Dark));
}

#[test]
fn supports_conditions() {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let sp = |q: &str| {
        supports(q.as_bytes(), Span::new(0, q.len()), crate::css::select::NsTable::EMPTY, &budget).unwrap() == Tri::True
    };
    assert!(sp("(fill: green)"));
    assert!(sp("(FILL: inherit)"));
    assert!(!sp("(fill: 1px)"));
    assert!(!sp("(bogus: 1)"));
    assert!(sp("not (bogus: 1)"));
    assert!(sp("(fill: red) and (stroke-width: 2px)"));
    assert!(sp("(bogus: 1) or (fill: red)"));
    assert!(!sp("(fill: red) and (bogus: 1)"));
    assert!(sp("selector(rect > g:is(.a))"));
    assert!(!sp("selector(rect:bogus)"));
    assert!(!sp("(fill: red) and (stroke: red) or (opacity: 1)"));
    assert!(sp("((fill: red) or (bogus: 1)) and (opacity: 1)"));
    assert!(!sp("unknown(1)"));
}

/// 書き方の確かめ（Media Queries 4 の文法。Chrome 157 と同じ）と、特徴ごとの値の形。
#[test]
fn media_grammar_and_value_types() {
    let s = Some((100.0, 50.0));
    let l = ColorScheme::Light;
    for (q, want) in [
        ("(min-aspect-ratio: 1/1)", true),
        ("(aspect-ratio: 2/1)", true),
        ("(aspect-ratio: 2 / 1)", true),
        ("(max-aspect-ratio: 1/1)", false),
        ("(aspect-ratio > 1/1)", true),
        ("screen and (color) or (monochrome)", false),
        ("screen and ((color) or (monochrome))", true),
        ("not (monochrome) and (color)", false),
        ("(color) and not (monochrome)", false),
        ("(100px <= width >= 50px)", false),
        ("(50px < width < 150px)", true),
        ("(150px > width > 50px)", true),
        ("(50px = width = 50px)", false),
        ("(min-width: 100)", false),
        ("(min-width: 0)", true),
        ("(resolution: 1px)", false),
        ("(resolution: 96dpi)", true),
        ("(min-resolution: 1x)", true),
        ("(color: 8.0)", false),
        ("(color: 8)", true),
        ("((color) foo, (color)", false),
        ("(color) foo, (color)", true),
    ] {
        assert_eq!(m(q, s, l), want, "{q}");
    }
}

#[test]
fn supports_general_enclosed_and_important() {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let sp = |q: &str| {
        supports(q.as_bytes(), Span::new(0, q.len()), crate::css::select::NsTable::EMPTY, &budget).unwrap() == Tri::True
    };
    // 知らない形は偽（CSS Conditional 3 §6.1）
    assert!(sp("not (foo)"));
    assert!(sp("(fill: red) and (not (foo))"));
    assert!(!sp("(foo)"));
    assert!(sp("not unknown(1)"));
    // `!important` と名前の escape
    assert!(sp("(fill: red !important)"));
    assert!(sp("(f\\69ll: red)"));
    // `not` の段に and を書けない
    assert!(!sp("not (fill: red) and (stroke: red)"));
    // 表示の領域の単位は形だけを見る
    assert!(sp("(width: 10vw)"));
}

#[test]
fn supports_selector_and_custom_properties() {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let sp = |q: &str| {
        supports(q.as_bytes(), Span::new(0, q.len()), crate::css::select::NsTable::EMPTY, &budget).unwrap() == Tri::True
    };
    assert!(sp("(--x: 1)"));
    // カスタムプロパティは値の書き方だけを見る（Chrome 159 と同じ）
    for q in ["(--x:)", "(--x:{a} b)", "(--x: a !important)", "(--x:var(--y,))", "(\\2d-x:a)", "(-\\-x:a)"] {
        assert!(sp(q), "{q}");
    }
    for q in ["(--:a)", "(--x:a])", "(--x:var(b))", "(--x:var())", "(--x:url(a b))", "(-x:a)"] {
        assert!(!sp(q) && sp(&format!("not {q}")), "{q}");
    }
    assert!(sp("(selector(a))"));
    // 1 つの複雑なセレクタだけ。当てないセレクタ（`:has()` など）は読めないので分からない（単位 3 の 9 回目のレビュー）
    assert!(!sp("selector(rect, a)"));
    let tri =
        |q: &str| supports(q.as_bytes(), Span::new(0, q.len()), crate::css::select::NsTable::EMPTY, &budget).unwrap();
    assert_eq!(tri("selector(:has(a))"), Tri::Unknown);
    assert_eq!(tri("not selector(:has(a))"), Tri::Unknown);
    assert_eq!(tri("font-tech(color-COLRv1)"), Tri::Unknown);
    assert_eq!(tri("foo(bar)"), Tri::False);
}

/// Chrome だけが知るプロパティの名前（[`crate::style::chrome_props`]）。答えは Chrome 159 の `CSS.supports` と同じ。
#[test]
fn supports_names_known_to_chrome() {
    const TRUE: &[&str] = &[
        "(gap: 1px)",
        "(GAP: 1px)",
        "(g\\61p: 1px)",
        "(g\\61 p: 1px)",
        "(\\67\\61\\70: 1px)",
        "(gap: 1px !important)",
        "(gap: 1px 2px)",
        "(gap: inherit)",
        "(gap: revert-layer)",
        "(gap: var(--x))",
        "(gap: calc(1px + 1px))",
        "(gap: attr(x px))",
        "(gap: env(x, 1px))",
        "(aspect-ratio: 1/2)",
        "(backdrop-filter: blur(1px))",
        "(-webkit-appearance: none)",
        "(grid-template-columns: subgrid)",
        "(size: a4)",
        "(-epub-word-break: break-all)",
        "(anchor-name: --a)",
        "(gap: 1px) and (fill: red)",
        "((gap: 1px))",
        "not (foo: bar)",
    ];
    const FALSE: &[&str] = &[
        "(gap:)",
        "(gap: )",
        "(gap: /**/)",
        "(gap: 1px;)",
        "(gap: !important)",
        "(gap: 1px !foo)",
        "(gap: ])",
        "(gap: var(x))",
        "(gap: env())",
        "(gap:url(a b))",
        "(gap: \"a\nb)",
        "(gap 1px)",
        "not (gap: 1px)",
        "(-webkit-backdrop-filter: blur(1px))",
        "(-webkit-gap: 1px)",
        "(foo: bar)",
        "(-moz-appearance: none)",
        "(src: url(x))",
        "(font-display: swap)",
        "(css-float: left)",
        "(-internal-visited-color: red)",
        "(kerning: 1)",
        "(enable-background: new)",
        "(solid-color: red)",
        // どの名前よりも長い名前
        "(gapgapgapgapgapgapgapgapgapgapgapgapgapgapgap: 1px)",
        "(\\67 apgapgapgapgapgapgapgapgapgapgapgapgapgapgap: 1px)",
        "(g\\e9 p: 1px)",
    ];
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let ns = crate::css::select::NsTable::EMPTY;
    for (list, want) in [(TRUE, Tri::True), (FALSE, Tri::False)] {
        for q in list {
            assert_eq!(supports(q.as_bytes(), Span::new(0, q.len()), ns, &budget).unwrap(), want, "{q}");
        }
    }
    // 既知の差：値の文法は見ない（Chrome では偽）
    let q = "(gap: red)";
    assert_eq!(supports(q.as_bytes(), Span::new(0, q.len()), ns, &budget).unwrap(), Tri::True);
    let q = "gap: 1px";
    assert_eq!(supports_import(q.as_bytes(), Span::new(0, q.len()), ns, &budget).unwrap(), Tri::True);
}

/// かっこの中が条件として読めなければ、そのかっこは知らない形として続ける（Media Queries 4・CSS Conditional 3）。言葉の
/// 特徴の知らない値は分からない。長さの単位は初期の文字の大きさと表示の領域で解く。
#[test]
fn general_enclosed_and_feature_values() {
    let s = Some((100.0, 50.0));
    let l = ColorScheme::Light;
    for (q, want) in [
        ("(not foo) or (min-width: 1px)", true),
        ("((color) foo) or (color)", true),
        ("not (prefers-color-scheme: bogus)", false),
        ("not (orientation: bogus)", false),
        ("(prefers-color-scheme: light)", true),
        ("(min-width: 12ex)", true),
        ("(min-width: 13ex)", false),
        ("(width: 100vw)", true),
        ("(height: 100vh)", true),
        ("(overflow-block: scroll)", true),
        ("(-webkit-min-device-pixel-ratio: 1)", true),
        ("(not (color)) or (color)", true),
    ] {
        assert_eq!(m(q, s, l), want, "{q}");
    }
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let sp = |q: &str| {
        supports(q.as_bytes(), Span::new(0, q.len()), crate::css::select::NsTable::EMPTY, &budget).unwrap() == Tri::True
    };
    assert!(sp("(not foo) or (fill: red)"));
    assert!(!sp("(fill: red;)"));
    // 閉じないまま終わったかっこは閉じたものとする（CSS Syntax。単位 3 の 9 回目のレビュー）
    assert!(sp("((fill: red)"));
    assert!(sp("(fill: red) and ((fill: blue)"));
    assert!(!sp("(fill: red) and ((fill: banana)"));
    let tri =
        |q: &str| supports(q.as_bytes(), Span::new(0, q.len()), crate::css::select::NsTable::EMPTY, &budget).unwrap();
    assert_eq!(tri("((offset-path: ray(45deg))"), Tri::Unknown);
    // 個別の変形は形を確かめる（ADR-113 (1)）
    assert_eq!(tri("((rotate: 1deg)"), Tri::True);
    assert_eq!(tri("(rotate: banana)"), Tri::False);
    // 軸の数 3 つは 0 で始まってもよく、単位のない 0 は角度でない（Chrome と同じ。単位 B の 2 回目のレビュー）
    assert_eq!(tri("(rotate: 0 0 1 45deg)"), Tri::True);
    assert_eq!(tri("(rotate: 45deg 0 1 0)"), Tri::True);
    assert_eq!(tri("(rotate: 0)"), Tri::False);
    assert_eq!(tri("(rotate: x 0)"), Tri::False);
    assert_eq!(tri("(translate: 1px 2px 3px)"), Tri::True);
    assert_eq!(tri("(translate: 1px 2px 3%)"), Tri::False);
    assert_eq!(tri("(scale: 1 2 3 4)"), Tri::False);
    // @import の supports(…)：宣言の形・条件の形・どちらでもない形
    let imp = |q: &str| {
        supports_import(q.as_bytes(), Span::new(0, q.len()), crate::css::select::NsTable::EMPTY, &budget).unwrap()
    };
    assert_eq!(imp("fill: red"), Tri::True);
    assert_eq!(imp("fill: banana"), Tri::False);
    assert_eq!(imp("foo: bar"), Tri::False);
    assert_eq!(imp("offset-path: ray(45deg)"), Tri::Unknown);
    assert_eq!(imp("(fill: red) and (offset-path: ray(45deg))"), Tri::Unknown);
    // 3 次元の変形の関数と個別の変形は確かめる（ADR-113 (1)）
    assert_eq!(imp("rotate: 1deg"), Tri::True);
    assert_eq!(imp("transform: translateZ(1px)"), Tri::True);
    assert_eq!(imp("fill red"), Tri::False);
    assert_eq!(imp("(fill: red) banana"), Tri::False);
}

/// `not` の先読みは同じ字句の口で行い、`not` の長い並びでも手間は長さに比例する。
#[test]
fn many_not_queries_stay_linear() {
    let q = format!("{} screen", "not a,".repeat(20_000));
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let env = Env { color_scheme: ColorScheme::Light, size: None, font_size: 16.0 };
    assert!(media(q.as_bytes(), Span::new(0, q.len()), &env, &budget).unwrap());
    assert!(budget.work() < 40 * q.len() as u64, "{}", budget.work());
}

/// `@supports` の filter：関数の引数を確かめて Chrome 158 と同じ真偽にする（M4 の単位 B。前は関数があれば分からない）。sumie が
/// まだ読まない引数（`sibling-index()` など）と、読まない形の色の関数を含むものは分からない。`-webkit-filter` は filter の別名。
#[test]
fn supports_filter_functions() {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let tri =
        |q: &str| supports(q.as_bytes(), Span::new(0, q.len()), crate::css::select::NsTable::EMPTY, &budget).unwrap();
    for (q, want) in [
        ("(filter: blur(2px))", Tri::True),
        ("(filter: url(#a) invert(1))", Tri::True),
        ("(filter: drop-shadow(red 1px 2px 3px))", Tri::True),
        ("(filter: grayscale(150%) hue-rotate(0))", Tri::True),
        ("(filter: blur(-1px))", Tri::False),
        ("(filter: blur(2))", Tri::False),
        ("(filter: hue-rotate(90))", Tri::False),
        ("(filter: drop-shadow(1px))", Tri::False),
        ("(filter: drop-shadow(1px 2px -3px))", Tri::False),
        ("(filter: invert(1), blur(1px))", Tri::False),
        ("(filter: brightness(-1))", Tri::False),
        ("(-webkit-filter: blur(1px))", Tri::True),
        ("(-webkit-filter: blur(-1px))", Tri::False),
        ("(filter: blur(calc(1px + 2px)))", Tri::True),
        ("(filter: blur(calc(1px + 2%)))", Tri::False),
        ("(filter: blur(calc(1px + 1px * sibling-index())))", Tri::Unknown),
        ("(filter: invert(var(--x)))", Tri::True),
        // filter の関数の名前は「読まない関数」に数えないので、ほかのプロパティでは壊れた値（Chrome と同じ）
        ("(fill: blur(1px))", Tri::False),
        ("(clip-path: blur(1px))", Tri::False),
        // 度に直すと有限でない角度は sumie が読まない（Chrome は頭打ちにして受ける）ので分からない
        ("(filter: hue-rotate(1e308turn))", Tri::Unknown),
        ("(rotate: 1e308turn)", Tri::Unknown),
        ("(filter: hue-rotate(1e300turn))", Tri::True),
    ] {
        assert_eq!(tri(q), want, "{q}");
    }
}

/// 特徴の値の数学の関数（答えは Chrome 159 で測った。`None` は壊れた問い＝`not` を付けても偽）。
#[test]
fn math_functions_in_media_features() {
    let size = Some((200.0, 100.0));
    for (q, want) in [
        ("(min-width: calc(1px * 100))", Some(true)),
        ("(min-width: calc(1em * 13))", Some(false)),
        ("(min-width: calc(100))", None),
        ("(min-width: calc(0))", Some(true)),
        ("(min-width: calc(10%))", None),
        ("(min-width: calc(1px + 1))", None),
        ("(width >= calc(10px + 5em))", Some(true)),
        ("(calc(10px) <= width <= calc(999px))", Some(true)),
        ("(calc(1px) < width)", Some(true)),
        ("(calc(1) < color)", Some(true)),
        ("(1px < calc(5px))", None),
        ("(width = calc(100vw))", Some(true)),
        ("(width > calc(100vw - 1px))", Some(true)),
        ("(min-width: min(10px, 99999px))", Some(true)),
        ("(min-width: max(10px, 99999px))", Some(false)),
        ("(min-width: calc(-5px))", Some(true)),
        ("(max-width: calc(-5px))", Some(false)),
        ("(min-width: calc(1px * infinity))", Some(false)),
        ("(max-width: calc(1px * infinity))", Some(true)),
        ("(min-width:calc(1px * NaN))", Some(true)),
        ("(min-aspect-ratio: calc(1)/calc(100))", Some(true)),
        ("(min-aspect-ratio: calc(1/100))", Some(true)),
        ("(min-aspect-ratio: 5/calc(2))", Some(false)),
        ("(aspect-ratio > calc(1))", Some(true)),
        ("(min-aspect-ratio: 1/calc(0))", Some(false)),
        ("(max-aspect-ratio: calc(-1)/1)", None),
        ("(max-aspect-ratio: 1/calc(-1))", Some(true)),
        ("(min-color: calc(8.4))", Some(true)),
        ("(min-color: calc(8.5))", Some(false)),
        ("(color: calc(7.5))", Some(true)),
        ("(min-color: calc(-1))", Some(true)),
        ("(min-color: calc(8px/1px))", Some(true)),
        ("(grid: calc(.4))", Some(true)),
        ("(grid: calc(1))", Some(false)),
        ("(min-resolution: calc(96dpi))", Some(true)),
        ("(min-resolution: calc(1dppx + 1dpi))", Some(false)),
        ("(min-resolution: calc(1))", None),
        ("(max-resolution: calc(-1dppx))", Some(false)),
        ("(resolution: calc(48dpi * 2))", Some(true)),
        ("(-webkit-min-device-pixel-ratio: calc(.5 + .5))", Some(true)),
        ("(min-width: sign(1px))", None),
        ("(min-width: calc(1px*sign(1em)))", Some(true)),
        ("(min-width: CALC(1px))", Some(true)),
        ("(min-width: calc(1px)5px)", None),
        ("(min-width: calc(1px +))", None),
        ("(min-width: calc(1px)) and (min-height: calc(1px))", Some(true)),
        ("(min-width: calc(1px)/calc(2))", None),
        ("(min-width: calc((1px)", Some(true)),
        ("(min-width: calc(var(--x)))", None),
        ("(hover: calc(1))", None),
        ("(width: calc(1deg))", None),
    ] {
        assert_eq!(m(q, size, ColorScheme::Light), want == Some(true), "{q}");
        // `not` は、書き方の壊れた問いを真にしない
        assert_eq!(m(&format!("not {q}"), size, ColorScheme::Light), want == Some(false), "not {q}");
    }
    // 大きさの決まらない文書では、表示の領域の単位は分からない
    assert!(!m("(min-height: calc(1vw))", None, ColorScheme::Light));
}
