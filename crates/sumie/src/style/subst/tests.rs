//! `var()` の展開の試験。期待する値は Chrome 159 で測ったもの（requirements.md の FR-ST-17）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used
)]

mod edges;
mod lengths;
mod scenes;

use super::{Ctx, Late, late, reads};
use crate::cancel::Never;
use crate::doc::{Document, Watch, parse_watch};
use crate::error::{Error, Resource};
use crate::limits::Limits;
use crate::mem::MVec;
use crate::style::ParseOptions;
use crate::style::cascade::{ORIGIN_RULE, Specified, WIDE_PENDING};
use crate::style::props::{lookup_css, prop};
use crate::xml::lex::Span;
use crate::xml::{KIND_ELEMENT, NONE, NS_NONE};

fn budget() -> crate::budget::Budget<'static> {
    crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &Never)
}

/// 本体 `body` を `<svg>` で包んで読む（勘定も照らす）。
fn with<R>(body: &str, f: impl FnOnce(&Document<'_>) -> R) -> R {
    let src =
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">{body}</svg>");
    let mut w = Watch::default();
    let d = parse_watch(src.as_bytes(), &ParseOptions::DEFAULT, &Never, &mut w).unwrap();
    assert!(w.max_spend < crate::budget::CANCEL_INTERVAL, "{}", w.max_spend);
    assert!(!w.over_released);
    in_order(&d);
    f(&d)
}

/// 表の行は、文書でも影の木でもプロパティの番号の順（`spec_of` が 2 分で探す）。
fn in_order(d: &Document<'_>) {
    let roots = std::iter::once(NONE).chain(0..d.styles.shadow.roots.as_slice().len() as u32);
    for (r, i) in roots.flat_map(|r| (0..d.xml.nodes.len() as u32).map(move |i| (r, i))) {
        let specs = d.styles.of_in(r, i);
        assert!(specs.windows(2).all(|w| w[0].prop < w[1].prop || w[0].prop >= super::ATTR_FIRST), "{specs:?}");
    }
}

fn node(d: &Document<'_>, id: &str) -> u32 {
    let b = budget();
    (0..d.xml.nodes.len() as u32)
        .find(|&i| {
            let n = d.xml.node(i).unwrap();
            n.kind == KIND_ELEMENT && d.xml.attr(d.input, n, NS_NONE, b"id", &b).unwrap() == Some(id.as_bytes())
        })
        .unwrap()
}

/// 指定の値（全体の言葉は `<…>`、つなぎ目の注釈は除く。なければ `-`）。
fn text(d: &Document<'_>, specs: &[Specified], name: &str) -> String {
    assert!(specs.iter().all(|s| s.wide < WIDE_PENDING));
    assert!(specs.windows(2).all(|w| w[0].prop < w[1].prop));
    let Some(s) = specs.iter().find(|s| prop(s.prop).unwrap().name == name.as_bytes()) else { return "-".into() };
    match s.wide {
        0 => String::from_utf8_lossy(s.value.of(d.bufs().of(s.src))).replace("/**/", ""),
        1 => "<inherit>".into(),
        2 => "<initial>".into(),
        3 => "<unset>".into(),
        w => format!("<{w}>"),
    }
}

/// 文書の場所の、要素 `id` の指定の値。
fn of(body: &str, id: &str, name: &str) -> String {
    with(body, |d| text(d, d.styles.of(node(d, id)), name))
}

/// `use` の中身の影の木（1 つ目の影の根）の、要素 `id` の指定の値。
fn shadow(body: &str, id: &str, name: &str) -> String {
    with(body, |d| {
        assert!(!d.styles.shadow.is_empty());
        text(d, d.styles.of_in(0, node(d, id)), name)
    })
}

/// `style` 属性に `css` を書いた要素の `fill`。
fn fill(css: &str) -> String {
    of(&format!("<g style=\"--p:navy\"><path id=\"a\" style=\"{css}\"/></g>"), "a", "fill")
}

#[test]
fn simple_and_fallback() {
    assert_eq!(fill("--c:red;fill:var(--c)"), "red");
    assert_eq!(fill("fill:var(--c);--c:red"), "red");
    assert_eq!(fill("fill:var(--p)"), "navy");
    assert_eq!(fill("fill:var(--n,lime)"), "lime");
    assert_eq!(fill("fill:var( --n , lime )"), "lime");
    assert_eq!(fill("fill:VAR(--p)"), "navy");
    assert_eq!(fill("fill:v\\61r(--p)"), "navy");
    assert_eq!(fill("--\\63:red;fill:var(-\\-c)"), "red");
    // 名前は大文字と小文字を分ける
    assert_eq!(fill("--c:red;fill:var(--C)"), "<unset>");
    // 使わない代わりの値は、中が壊れた参照でもよい
    assert_eq!(fill("fill:var(--p,var(--nope))"), "navy");
    assert_eq!(fill("fill:var(--n,var(--m,var(--p)))"), "navy");
    assert_eq!(fill("fill:var(--n,var(--m))"), "<unset>");
    // 値の空のカスタムプロパティは「値がある」
    assert_eq!(fill("--e:;fill:var(--e,red) lime"), " lime");
    assert_eq!(fill("--e:;fill:var(--e,red)"), "<unset>");
    // 代わりの値はコンマを含む
    assert_eq!(fill("fill:rgb(var(--n,1,2,3))"), "rgb(1,2,3)");
    // 閉じていない関数は値の終わりで閉じる
    assert_eq!(fill("fill:var(--n,lime"), "lime");
    assert_eq!(fill("fill:var(--p"), "navy");
}

#[test]
fn joining_does_not_merge_tokens() {
    let w = |css: &str| of(&format!("<rect id=\"a\" style=\"{css}\"/>"), "a", "width");
    assert_eq!(w("--a:1;width:var(--a)0px"), "<unset>");
    assert_eq!(w("--a:1;width:var(--a)px"), "<unset>");
    assert_eq!(w("--a:10px;width:var(--a)"), "10px");
    // 同じ断片の並びは 1 度だけ書く
    let body = "<style>path{fill:rgb(var(--a),var(--b),3)}</style><g style=\"--a:1;--b:2\"><path/><path/></g>";
    with(body, |d| assert_eq!(d.styles.expanded.as_slice(), b"rgb(/**/1/**/,/**/2/**/,3)"));
}

/// 書き方の壊れた宣言は読んだ時点で落ち、前の宣言が生きる。
#[test]
fn values_ending_with_an_escape() {
    let g = |css: &str| fill(&format!("--b:n;{css}"));
    // escape の後ろの空白は値の終わりの空白でもあるので、つなぐ前に落とす（後ろの空白が escape に食われるのは、Chrome と同じ）
    for a in ["gre\\65 ", "gre\\65\t", "gre\\65", "gre\\65 /**/", "gre\\000065 ", "gre\\65  "] {
        for v in [&format!("--a:{a};fill:var(--a)"), &format!("fill:var(--z,{a})")] {
            let green = a.replace("/**/", "").trim_ascii().to_string() + " n";
            assert_eq!(g(&format!("{v} var(--b)")), green, "{a:?}");
            assert_eq!(g(&format!("{v} n")), green, "{a:?}");
            for next in ["var(--b)", "n"] {
                assert_eq!(g(&format!("{v}{next}")), "<unset>", "{a:?} {next}");
            }
        }
    }
    // 空白そのものを表す escape は、名前の字（代わりの値の終わりでは落ちる）
    let font = |css: &str| of(&format!("<rect id=\"a\" style=\"--b:n;{css}\"/>"), "a", "font-family");
    assert_eq!(font("--a:x\\ ;font-family:var(--a)"), "x\\ ");
    assert_eq!(font("--a:x\\ ;font-family:var(--a)var(--b)"), "x\\ n");
    let joined = "<rect style=\"--a:x\\ ;--b:n;font-family:var(--a)var(--b)\"/>";
    assert!(with(joined, |d| d.styles.expanded.as_slice().windows(8).any(|w| w == b"x\\ /**/n")));
    assert_eq!(font("--a:x\\ ;font-family:var(--a) var(--b)"), "x\\  n");
    assert_eq!(font("font-family:var(--z,x\\ )"), "x\\");
}

/// 改行で切れた文字列で終わる値は、終わりまで続く文字列と見分けて、宣言ごと捨てる。
#[test]
fn values_ending_with_a_broken_string() {
    let g = |css: &str| of(&format!("<style>#a{{{css}}}</style><rect id=\"a\"/>"), "a", "fill");
    for end in ["\"\n", "\"b\n", "'\n ", "\"\n/**/", "\"\n;", "\"\n!important"] {
        assert_eq!(g(&format!("--g:cyan;--g:{end}}}#a{{fill:var(--g,lime)")), "cyan", "{end:?}");
        assert_eq!(g(&format!("--g:cyan;fill:red;fill:var(--g){end}")), "red", "{end:?}");
        let on = |leaf: &str| {
            of(&format!("<style>@supports ({leaf}){{#a{{fill:red}}}}</style><rect id=\"a\"/>"), "a", "fill")
        };
        if !end.ends_with(';') {
            assert_eq!(on(&format!("--a:{end}")), "-", "{end:?}");
            assert_eq!(on(&format!("fill:var(--a){end}")), "-", "{end:?}");
        }
    }
    // 終わりまで続く文字列は正しい
    assert_eq!(g("fill:red;--g:\"b"), "red");
    assert_eq!(fill("--g:cyan;--g:'b"), "-");
    assert_eq!(fill("--g:cyan;fill:red;fill:var(--n,lime)'b"), "<unset>");
}

#[test]
fn malformed_is_dropped_at_parse_time() {
    for bad in [
        "var()",
        "var(a)",
        "var(--)",
        "var(--a b)",
        "var(--p) ]",
        "var(--p) !",
        "var(--n,!)",
        "var(--n,;)",
        "var(--n,])",
        "var(--n,var(b))",
        "var({--c},x)",
        "{lime} var(--p)",
        "var(--p) {}",
        "var(--n,url(a b))",
        "url(var(--p))",
        "var(--p) !importan",
        "var(--p,a!b)",
    ] {
        assert_eq!(fill(&format!("fill:lime;fill:{bad}")), "lime", "{bad}");
    }
    // 塊 1 つだけの値と、代わりの値の中の塊は受けて、使うときに壊れる
    for late in ["{var(--p)}", "var(--n,{lime})", "var(--n,{lime} x)", "var(--n)", "var(--n,foo)", "src(var(--p))x"] {
        assert_eq!(fill(&format!("fill:lime;fill:{late}")), "<unset>", "{late}");
    }
    // カスタムプロパティ
    for bad in ["x!y", "x]", "url(a b)", "var(b)", "var()"] {
        assert_eq!(fill(&format!("--c:red;--c:{bad};fill:var(--c)")), "red", "{bad}");
    }
    assert_eq!(fill("--c:(x!y);fill:var(--c,lime)"), "<unset>");
}

#[test]
fn cycles_are_invalid_as_a_group() {
    // 自分・2 つ・8 の字
    assert_eq!(fill("--a:var(--a);fill:var(--a,lime)"), "lime");
    assert_eq!(fill("--a:var(--a,red);fill:var(--a,lime)"), "lime");
    assert_eq!(fill("--a:var(--b,red);--b:var(--a,red);fill:var(--a,lime)"), "lime");
    assert_eq!(fill("--a:var(--b,red);--b:var(--a,red);fill:var(--b,lime)"), "lime");
    let eight = "--a:var(--b) var(--c);--b:var(--a);--c:var(--a,red);";
    for n in ["a", "b", "c"] {
        assert_eq!(fill(&format!("{eight}fill:var(--{n},lime)")), "lime", "{n}");
    }
    // 輪に入っていない名前は、輪の代わりの値を使う
    assert_eq!(fill("--a:var(--a);--b:var(--a,red);fill:var(--b,lime)"), "red");
    // 使わなかった代わりの値の中の参照は輪に数えない
    assert_eq!(fill("--b:red;--a:var(--b,var(--a));fill:var(--a,lime)"), "red");
    // 相手のない参照の後ろの輪も輪
    assert_eq!(fill("--a:var(--nope) var(--b);--b:var(--a,lime);fill:var(--b,red)"), "red");
    // 親の同じ名前には戻らない
    assert_eq!(fill("--p:var(--p);fill:var(--p,lime)"), "lime");
    assert_eq!(fill("--p:var(--nope);fill:var(--p,lime)"), "lime");
}

#[test]
fn wide_keywords_after_substitution() {
    let g = |css: &str, name: &str| {
        of(&format!("<g style=\"--p:navy;fill:teal\"><path id=\"a\" style=\"{css}\"/></g>"), "a", name)
    };
    assert_eq!(g("fill:var(--n,inherit)", "fill"), "<inherit>");
    assert_eq!(g("fill:var(--n,initial)", "fill"), "<initial>");
    assert_eq!(g("fill:var(--n,unset)", "fill"), "<unset>");
    assert_eq!(g("fill:var(--n,revert)", "fill"), "<unset>");
    assert_eq!(g("--p:initial;fill:var(--p,lime)", "fill"), "lime");
    assert_eq!(g("--p:inherit;fill:var(--p,lime)", "fill"), "navy");
    assert_eq!(g("--p:unset;fill:var(--p,lime)", "fill"), "navy");
    assert_eq!(g("--p:var(--x,inherit);fill:var(--p,lime)", "fill"), "navy");
    assert_eq!(g("--p:var(--x,initial);fill:var(--p,lime)", "fill"), "lime");
    // まとめ
    assert_eq!(g("all:var(--x,inherit)", "fill"), "<inherit>");
    assert_eq!(g("marker:var(--x,none)", "marker-mid"), "none");
    assert_eq!(g("font:var(--x,20px a)", "font-size"), "20px");
    assert_eq!(g("font:var(--x,20px a)", "font-weight"), "<initial>");
    assert_eq!(g("font:italic 20px x;font:var(--x)", "font-style"), "<unset>");
    // まとめの後ろの長い名前は、その宣言が勝つ
    assert_eq!(g("font:var(--x,20px a);font-size:30px", "font-size"), "30px");
}

#[test]
fn revert_layer_goes_down_the_layers() {
    let f = |css: &str, attrs: &str| {
        of(&format!("<style>{css}</style><g fill=\"teal\"><path id=\"a\" {attrs}/></g>"), "a", "fill")
    };
    let l = "@layer a{path{fill:lime}}@layer b{path{fill:var(--x,revert-layer)}}";
    assert_eq!(f(l, ""), "lime");
    assert_eq!(
        f(
            "@layer a{path{fill:lime}}@layer b{path{fill:var(--x,revert-layer) !important}}@layer c{path{fill:blue}}",
            ""
        ),
        "lime"
    );
    // 同じ層の弱い宣言には戻らない
    assert_eq!(f("@layer a{path{fill:red}}@layer b{path{fill:blue;fill:var(--x,revert-layer)}}", ""), "red");
    // 戻った先も revert-layer
    let two =
        "@layer a{path{fill:red}}@layer b{path{fill:var(--x,revert-layer)}}@layer c{path{fill:var(--y,revert-layer)}}";
    assert_eq!(f(two, ""), "red");
    // 規則・style 属性から、プレゼンテーション属性へ
    assert_eq!(f("path{fill:var(--x,revert-layer)}", "fill=\"red\""), "red");
    assert_eq!(f("path{fill:lime}", "style=\"fill:var(--x,revert-layer)\""), "lime");
    // 同じ style 属性の中の宣言も飛ばす
    assert_eq!(f("path{fill:lime}", "style=\"fill:red;fill:var(--x,revert-layer)\""), "lime");
    assert_eq!(f("path{fill:lime}", "style=\"fill:red;fill:var(--x,revert-layer) !important\""), "lime");
    // 属性の revert-layer は書いていないのと同じ
    assert_eq!(f("path{stroke:red}", "fill=\"var(--x,revert-layer)\""), "-");
    // カスタムプロパティ：下の層の値。直に書いても
    let c =
        |v: &str| format!("@layer a{{path{{--c:lime}}}}@layer b{{path{{--c:red;--c:{v}}}}}path{{fill:var(--c,blue)}}");
    assert_eq!(f(&c("var(--x,revert-layer)"), ""), "lime");
    assert_eq!(f(&c("revert-layer"), ""), "lime");
    assert_eq!(f("path{--c:revert-layer;fill:var(--c,blue)}", ""), "blue");
}

/// sumie が読まない値に展開された宣言は、直に書いたときと同じに、次に弱い宣言へ戻る。本当に壊れた値は戻らない。
#[test]
fn values_sumie_does_not_read_fall_back() {
    for v in
        ["color-mix(in srgb,var(--p),blue)", "var(--n,oklch(.5 .1 20))", "rgb(from var(--p) r g b)", "var(--n,Canvas)"]
    {
        assert_eq!(fill(&format!("fill:lime;fill:{v}")), "lime", "{v}");
        assert_eq!(fill(&format!("fill:{v}")), "-", "{v}");
    }
    for v in ["if(style(--q:1):red;else:blue)", "--f(1)", "RGB( FROM red r g b)"] {
        assert_eq!(fill(&format!("fill:lime;fill:var(--n,{v})")), "lime", "{v}");
    }
    for v in ["var(--n,foo)", "rgb(var(--p))", "var(--p) var(--p)", "var(--n,rgb(1,2))"] {
        assert_eq!(fill(&format!("fill:lime;fill:{v}")), "<unset>", "{v}");
    }
    // Chrome も読まない関数と、色の関数の引数でない `from`
    for v in [
        "linear-gradient(red,blue)",
        "foo(1)",
        "counter(a)",
        "from",
        "from red",
        "calc(1)",
        "calc(1*sibling-index())",
        "rgb(from)",
        "rgb(from )",
        "foo(oklch(1 1 1))",
    ] {
        assert_eq!(fill(&format!("fill:lime;fill:var(--n,{v})")), "<unset>", "{v}");
    }
    // 戻った先が待っている宣言なら、それも展開する
    assert_eq!(fill("fill:red;fill:var(--p);fill:var(--n,oklch(.5 .1 20))"), "navy");
    // Chrome だけが読む単位と、どこにもない単位
    let width = |v: &str| {
        of(&format!("<rect id=\"a\" style=\"width:9px;width:var(--n,{v});d:none;d:var(--n,{v})\"/>"), "a", "width")
    };
    for v in ["9dvw", "9SVH", "9cqmin", "9rlh", "9rcap"] {
        assert_eq!(width(v), if v == "9rlh" { v } else { "9px" }, "{v}");
    }
    for v in ["9foo", "9deg", "M1 2H50V50Z"] {
        assert_eq!(width(v), "<unset>", "{v}");
    }
}

/// 展開したあとの値を「読む・sumie が読まないだけ・壊れた値」に分けた結果が、Chrome 159 の `CSS.supports` が受けるプロパティと同じ。
#[test]
fn late_values_follow_the_property() {
    const PROPS: &str = "fill width x opacity transform clip-path mask-image font-family font-variant font-weight stroke-dasharray font stroke-width translate";
    const CASES: &[(&str, &str)] = &[
        ("color-mix(in srgb,red,blue)", "fill"),
        ("oklch(50% .1 1)", "fill"),
        ("rgb(from red r g b)", "fill"),
        ("rgb(from)", ""),
        ("color-contrast(red vs blue,lime)", ""),
        ("canvas", "fill font-family"),
        ("Canvas foo", "font-family"),
        ("oklch(1 1 1) foo", ""),
        ("url(#a) Canvas", "fill"),
        ("-webkit-link", "fill font-family"),
        ("-webkit-foo", "font-family"),
        ("random(1px,2px)", "width x stroke-dasharray stroke-width translate"),
        ("random(1%,2%)", "width x opacity stroke-dasharray stroke-width translate"),
        ("sibling-index()", "x opacity font-weight stroke-dasharray stroke-width"),
        ("progress(1,0,2)", "x opacity font-weight stroke-dasharray stroke-width"),
        ("pow(1,2)", "x opacity font-weight stroke-dasharray stroke-width"),
        ("-moz-calc(1px)", ""),
        ("calc-mix(50%,1px,2px)", ""),
        ("anchor-size(width)", "width"),
        ("calc-size(auto,size)", "width"),
        ("matrix3d(1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1)", "transform"),
        ("rotatex(1deg)", "transform"),
        ("perspective(1px)", "transform"),
        ("shape(from 0 0,line to 1px 1px)", "clip-path"),
        ("stylistic(a)", "font-variant"),
        ("small-caps stylistic(a)", "font-variant"),
        ("paint(x)", "mask-image"),
        ("-webkit-control", "font-family font"),
        ("1e999", "x opacity stroke-dasharray stroke-width"),
        ("1e999px", "width x stroke-dasharray stroke-width translate"),
        ("1e999%", "width x opacity stroke-dasharray stroke-width translate"),
        ("1e999deg", ""),
        ("1e999 foo", ""),
        ("10dvw", "width x stroke-dasharray stroke-width translate"),
        ("10dvw 5", "stroke-dasharray"),
        ("10svh 10%", "stroke-dasharray translate"),
        ("linear-gradient(red,blue)", "mask-image"),
        ("foo(1)", ""),
        ("from", "font-family"),
        ("linear(0,1)", ""),
        ("symbols('a')", ""),
        // 数学の関数の中
        ("calc(1px*sibling-index())", "width x stroke-dasharray stroke-width translate"),
        ("calc(1*sibling-index())", "x opacity font-weight stroke-dasharray stroke-width"),
        ("calc(1deg*sibling-index())", ""),
        ("calc(sibling-index()*1%)", "width x opacity stroke-dasharray stroke-width translate"),
        ("rgb(calc(1*sibling-index()) 0 0)", "fill"),
        ("rgb(calc(1em/1px) 0 0)", "fill"),
        ("calc(1em/1px)", "x opacity font-weight stroke-dasharray stroke-width"),
        ("calc(1em + 1)", ""),
        ("calc(1em) foo", "font"),
        ("calc(1em)", "width x stroke-dasharray stroke-width translate"),
        ("calc(1dvw + 1em)", "width x stroke-dasharray stroke-width translate"),
        ("calc(1dvw + 1)", ""),
        ("calc(1dvw + foo())", ""),
        ("min(1dvw,5%)", "width x stroke-dasharray stroke-width translate"),
        ("calc(1e999*1px)", "width x stroke-dasharray stroke-width translate"),
        ("translate(calc(1dvw)) rotate(calc(1deg*sibling-index()))", "transform"),
        ("rotate(calc(1em))", ""),
        ("sin(sibling-index()*1deg)", "x opacity font-weight stroke-dasharray stroke-width"),
        ("atan2(1dvw,1px)", ""),
        ("calc-size(auto,size*sibling-index())", "width"),
        ("calc-size(auto,foo)", ""),
        ("calc(anchor-size(width)*2)", "width"),
        ("calc(random(1px,2px)*2)", "width x stroke-dasharray stroke-width translate"),
        ("calc(1em*1em)", ""),
        ("calc()", ""),
        ("blur(calc(1dvw))", ""),
        ("circle(calc(1dvw))", "clip-path"),
        (
            "if(style(--a:b):red;else:blue)",
            "fill width x opacity transform clip-path mask-image font-family font-variant font-weight stroke-dasharray font stroke-width translate",
        ),
        (
            "attr(x)",
            "fill width x opacity transform clip-path mask-image font-family font-variant font-weight stroke-dasharray font stroke-width translate",
        ),
        (
            "env(x)",
            "fill width x opacity transform clip-path mask-image font-family font-variant font-weight stroke-dasharray font stroke-width translate",
        ),
        (
            "--f(1)",
            "fill width x opacity transform clip-path mask-image font-family font-variant font-weight stroke-dasharray font stroke-width translate",
        ),
        (
            "foo env(x)",
            "fill width x opacity transform clip-path mask-image font-family font-variant font-weight stroke-dasharray font stroke-width translate",
        ),
        (
            "color-mix(in srgb,env(x),red)",
            "fill width x opacity transform clip-path mask-image font-family font-variant font-weight stroke-dasharray font stroke-width translate",
        ),
        ("-10dvw", "x translate"),
        ("-1e999px", "x translate"),
    ];
    let budget = budget();
    let mut out = MVec::new(&budget);
    // 大きさの決まっていない文書では、表示の領域の単位も読まない
    let sizes = "width x stroke-dasharray stroke-width translate";
    let unsized_doc = [("10vw", sizes), ("-10vw", "x translate"), ("10dvw", sizes), ("10foo", "")];
    for (v, want, viewport) in
        CASES.iter().map(|c| (c.0, c.1, true)).chain(unsized_doc.iter().map(|c| (c.0, c.1, false)))
    {
        let all = Span { start: 0, end: v.len() as u32 };
        for name in PROPS.split(' ') {
            let p = prop(lookup_css(name.as_bytes()).unwrap()).unwrap();
            let cx = Ctx { attr: false, unitless: p.unitless_in(ORIGIN_RULE, true), numbers: p.unitless, viewport };
            let got = reads(Some(p.kind), v.as_bytes(), all, cx, &budget).unwrap()
                || match late(Some(p.kind), v.as_bytes(), all, viewport, &mut out, &budget).unwrap() {
                    Late::No => false,
                    Late::Any => true,
                    Late::Swapped => {
                        let all = Span { start: 0, end: out.len() as u32 };
                        reads(Some(p.kind), out.as_slice(), all, cx, &budget).unwrap()
                    }
                };
            assert_eq!(got, want.split(' ').any(|w| w == name), "{name}: {v}");
        }
    }
}

/// escape で書いたカスタムプロパティの名前でも、値の `{…}` は入れ子の規則にならない。
#[test]
fn escaped_custom_names_take_blocks() {
    for name in ["--c", "\\--c", "-\\-c", "\\2d-c", "\\2d\\2d c"] {
        // 値は `{a}`（塗りとしては壊れた値）
        assert_eq!(fill(&format!("{name}:{{a}};fill:var(--c,red)")), "<unset>", "{name}");
        // `;` までが値
        let css = format!("path{{fill:lime;{name}:{{a}} fill:red;stroke:var(--c)}}");
        assert_eq!(of(&format!("<style>{css}</style><path id=\"a\"/>"), "a", "fill"), "lime", "{name}");
        assert_eq!(fill(&format!("{name}:navy;fill:var(--c,red)")), "navy", "{name}");
    }
    // `--` で始まらない名前は入れ子の規則
    let css = "path{fill:lime;\\-c:{a} fill:red}";
    assert_eq!(of(&format!("<style>{css}</style><path id=\"a\"/>"), "a", "fill"), "red");
}

#[test]
fn presentation_attributes() {
    let a = |attrs: &str, css: &str, name: &str| {
        of(&format!("<style>{css}</style><g style=\"--c:navy;--n:30\"><rect id=\"a\" {attrs}/></g>"), "a", name)
    };
    assert_eq!(a("fill=\"var(--c)\"", "", "fill"), "navy");
    assert_eq!(a("fill=\"var(--c)\"", "rect{fill:lime}", "fill"), "lime");
    // 属性の !important は var() のある値でだけ読み、どの宣言にも勝つ
    assert_eq!(
        a("fill=\"var(--c) !important\" style=\"fill:red !important\"", "rect{fill:lime !important}", "fill"),
        "navy"
    );
    assert_eq!(a("fill=\"red !important\"", "", "fill"), "-");
    assert_eq!(a("fill=\"var(--c);\"", "", "fill"), "-");
    // 単位のない長さ：規則と属性は展開すると壊れ、style 属性は受ける。どこでも受けるプロパティは受ける
    assert_eq!(a("width=\"var(--n)\"", "", "width"), "<unset>");
    assert_eq!(a("", "rect{width:var(--n)}", "width"), "<unset>");
    assert_eq!(a("style=\"width:var(--n)\"", "", "width"), "30");
    assert_eq!(a("x=\"var(--n)\"", "", "x"), "30");
    assert_eq!(a("stroke-width=\"var(--n)\"", "", "stroke-width"), "30");
    // SVG の書き方の属性では展開しない
    assert_eq!(a("transform=\"var(--t,rotate(5))\"", "", "transform"), "-");
    // 参照を解いて置き場に書いた値も
    assert_eq!(a("fill=\"v&#97;r(--c)\"", "", "fill"), "navy");
}

/// 影の木（`:root` のある規則の並び）の中身も、参照先の書いてある場所の値から展開する（2 回目のレビューの重大 1）。
#[test]
fn shadow_tables_are_expanded() {
    let root = "<style>:root{--c:red} path{fill:var(--c)}</style><defs><g id=\"d\"><path id=\"a\"/></g></defs>\
                <use href=\"#d\"/>";
    assert_eq!(of(root, "a", "fill"), "red");
    assert_eq!(shadow(root, "a", "fill"), "red");
    // 影の木の中だけで当たる規則の --c
    let inner = "<style>:root{--c:red} g:first-child{--c:lime} path{fill:var(--c)}</style><defs><path/><g id=\"d\"><path \
                 id=\"a\"/></g></defs><use href=\"#d\"/>";
    assert_eq!(of(inner, "a", "fill"), "red");
    assert_eq!(shadow(inner, "a", "fill"), "lime");
    // 層の順だけの影の木（外側の参照先が中を兼ねる）
    let layers = "<style>@layer x,y;@layer y{path{fill:var(--c)}}@layer x{path{fill:var(--n,blue)}}</style><g \
                  style=\"--c:red\"><g id=\"d\"><path id=\"a\"/></g></g><use href=\"#d\"/>";
    assert_eq!(of(layers, "a", "fill"), "red");
    assert_eq!(shadow(layers, "a", "fill"), "blue");
}

/// 出た要素のカスタムプロパティは残らない。
#[test]
fn values_are_scoped_to_the_element() {
    let body = "<g style=\"--c:red\"><g style=\"--c:lime\"><path id=\"a\"/></g><path id=\"b\" fill=\"var(--c)\"/></g><path \
                id=\"c\" fill=\"var(--c,blue)\"/>";
    assert_eq!(of(body, "b", "fill"), "red");
    assert_eq!(of(body, "c", "fill"), "blue");
}

/// 印は、CSS の字句が `var` の関数を見つける値では必ず付く（字句を通さずに名前だけを見ているので、乱数の値で照らす）。
#[test]
fn attribute_marks_cover_the_css_lexer() {
    use crate::xml::lex::{CALL_VAR, Span, value_calls};
    const PARTS: &[&str] = &[
        "\\", "\n", "\r", " ", "v", "a", "r", "V", "76", "61", "72", "0000", "(", ")", "\"", "'", "/*", "*/", "-", "5",
        "%", ".", "é", "url(", ";", "var(", "\\76 ", "\\61", "\\72\n", "<!--",
    ];
    let budget = budget();
    let mut state = 1u64;
    let mut found = 0;
    for _ in 0..200_000 {
        let mut s = String::new();
        for _ in 0..8 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            s.push_str(PARTS[(state >> 33) as usize % PARTS.len()]);
        }
        if super::has_var(s.as_bytes(), Span::new(0, s.len()), &budget).unwrap() {
            found += 1;
            assert_eq!(value_calls(s.as_bytes(), &budget).unwrap(), CALL_VAR, "{s:?}");
        }
    }
    assert!(found > 1000, "{found}");
}

/// 値の分からない条件の規則のカスタムプロパティは、それを使った宣言だけが「分からない」。
#[test]
fn unsure_flows_through_custom_properties() {
    let s = "<style>@supports (fill:foo(1)){path{--c:red}}</style>";
    let unsure = |rest: &str| with(&format!("{s}{rest}"), |d| d.styles.unsure != NONE);
    assert!(unsure("<path fill=\"var(--c,lime)\"/>"));
    assert!(unsure("<path style=\"--d:var(--c);fill:var(--d,lime)\"/>"));
    assert!(!unsure("<path fill=\"var(--n,lime)\"/>"));
    assert!(!unsure("<path style=\"--c:lime\" fill=\"var(--c)\"/>"));
}

/// `@property` で登録した名前を使った宣言が勝てば、描かずに断る（使わなければ、いまのまま飛ばす）。登録が効く形は Chrome 159 で測った。
#[test]
fn registered_names_are_refused_when_used() {
    const B: &str = "{syntax:\"*\";inherits:false;initial-value:lime}";
    let refused = |css: &str, rest: &str| {
        with(&format!("<style>{css}</style>{rest}"), |d| {
            assert_eq!(d.styles.registered, d.styles.unsure != NONE, "{css} {rest}");
            d.styles.registered
        })
    };
    let used = "<g style=\"--c:red\"><path fill=\"var(--c)\"/></g>";
    for at in ["@property --c", "@PROPERTY  --c ", "@property/**/--c/**/", "@property --\\63 "] {
        assert!(refused(&format!("{at}{B}"), used), "{at}");
    }
    assert!(refused(&format!("@media screen{{@layer x{{@property --c{B}}}}}"), used));
    for css in [
        format!("@media print{{@property --c{B}}}"),
        format!("@supports (a:b){{@property --c{B}}}"),
        format!("@property --c, --d{B}"),
        format!("@property --C{B}"),
        format!("@property c{B}"),
        format!("g{{@property --c{B}}}"),
        "@property --c;".to_string(),
    ] {
        assert!(!refused(&css, used), "{css}");
    }
    let on = |rest: &str| refused(&format!("@property --c{B}"), rest);
    // 間のカスタムプロパティ・代わりの値・まとめ・長さの属性・`use` の中身を通る
    assert!(on("<path style=\"--d:var(--c);fill:var(--d)\"/>"));
    assert!(on("<path fill=\"var(--n,var(--c,red))\"/>"));
    assert!(on("<path style=\"marker:var(--c)\"/>"));
    assert!(on("<line x1=\"var(--c)\"/>"));
    assert!(on("<defs><path id=\"p\" fill=\"var(--d)\"/></defs><use href=\"#p\" style=\"--d:var(--c)\"/>"));
    // 使わない・負ける・使わない代わりの値の中
    assert!(!on("<g style=\"--c:red\"><path fill=\"red\"/></g>"));
    assert!(!on("<path style=\"fill:red\" fill=\"var(--c)\"/>"));
    assert!(!on("<path style=\"--d:red;fill:var(--d,var(--c))\"/>"));
    assert!(!on("<path style=\"--d:var(--c)\"/>"));
    // 効かない属性（光源の位置は長さでない）
    let light =
        |x: &str| format!("<filter><feDiffuseLighting><fePointLight {x}=\"var(--c)\"/></feDiffuseLighting></filter>");
    assert!(!on(&light("x")));
    assert!(!on(&light("y").replace("Point", "Spot")));
    assert!(on(&light("x").replace("<feDiffuseLighting", "<feDiffuseLighting x=\"var(--c)\"")));
    // 読まない値に展開された宣言から次に弱い宣言へ戻っても、印は残る（戻った先が、直に書いた値でも、展開を待つ値でも）
    assert!(on("<path style=\"--c:color(srgb 1 0 0);fill:blue;fill:var(--c)\"/>"));
    assert!(on("<path style=\"--c:color(srgb 1 0 0);--n:blue;fill:var(--n);fill:var(--c)\"/>"));
}

/// 読まない長さの属性は、属性がないのと同じ（壊れた値なら 0）。
#[test]
fn unread_lengths_use_the_default() {
    let body = |x2: &str, defs: &str| {
        format!(
            "{defs}<linearGradient id=\"g\" {x2}><stop stop-color=\"red\"/><stop offset=\"1\" \
             stop-color=\"blue\"/></linearGradient><rect width=\"90\" height=\"20\" fill=\"url(#g)\"/>"
        )
    };
    let var = |v: &str| body("x2=\"var(--c)\"", &format!("<style>:root{{--c:{v}}}</style>"));
    same(&var("9dvw"), &body("", ""));
    same(&var("foo"), &body("x2=\"0\"", ""));
    same(&var("30%"), &body("x2=\"30%\"", ""));
}

/// 根の大きさの `em` は、展開した文字の大きさ。
#[test]
fn root_size_uses_the_expanded_font_size() {
    let size = |attrs: &str| {
        let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {attrs}/>");
        crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap().size().unwrap()
    };
    let want = size("width=\"120\" height=\"60\"");
    for attrs in [
        "style=\"--f:30px;font-size:var(--f)\" width=\"4em\" height=\"2em\"",
        "style=\"--f:30px;--w:4em;font-size:var(--f)\" width=\"var(--w)\" height=\"60\"",
        "style=\"--w:4em;font-size:30px\" width=\"var(--w)\" height=\"var(--n,2em)\"",
    ] {
        assert_eq!(size(attrs), want, "{attrs}");
    }
}

/// 縦書きの組で決めた大きさも展開する。
#[test]
fn logical_sizes() {
    let r = |css: &str, name: &str| of(&format!("<rect id=\"a\" style=\"--w:10px;{css}\"/>"), "a", name);
    assert_eq!(r("inline-size:var(--w)", "width"), "10px");
    assert_eq!(r("inline-size:var(--w)", "inline-size"), "10px");
    assert_eq!(r("width:5px;block-size:var(--w)", "block-size"), "10px");
    assert_eq!(r("width:var(--w);inline-size:3px", "block-size"), "10px");
    assert_eq!(r("width:var(--w);inline-size:3px", "width"), "3px");
    // `style` 属性の論理の大きさは、展開した値でだけ単位なしを受ける（Chrome 159 で測った）
    for name in ["inline-size", "-webkit-logical-width"] {
        assert_eq!(r(&format!("--v:5;width:9px;{name}:var(--v)"), "width"), "5");
        assert_eq!(r(&format!("width:9px;{name}:var(--n,5)"), "width"), "5");
        assert_eq!(r(&format!("width:9px;{name}:5"), "width"), "9px");
        let rule = format!("<style>#a{{width:9px;{name}:var(--n,5)}}</style><rect id=\"a\"/>");
        assert_eq!(of(&rule, "a", "width"), "<unset>");
    }
    let rect = |size: &str| format!("<rect {size}/>");
    let want = rect("width=\"30\" height=\"40\"");
    same(&rect("height=\"40\" style=\"--v:30;inline-size:var(--v)\""), &want);
    same(&rect("width=\"30\" style=\"--v:40;block-size:var(--v)\""), &want);
    let vertical = "writing-mode:vertical-rl;--v:40;--w:30;inline-size:var(--v);block-size:var(--w)";
    same(&rect(&format!("style=\"{vertical}\"")), &want);
}

fn parse_with(src: &str, limits: Limits) -> Result<u64, Error> {
    let opts = ParseOptions { limits, ..ParseOptions::DEFAULT };
    let mut w = Watch::default();
    let r = parse_watch(src.as_bytes(), &opts, &Never, &mut w).map(|d| d.styles.expanded.len() as u64);
    assert!(w.max_spend < crate::budget::CANCEL_INTERVAL);
    assert!(!w.over_released);
    r
}

/// 倍々の値：2²¹ 文字を超えた段から上だけが壊れた値になる。
#[test]
fn doubling_stops_at_the_length_limit() {
    let doubled = |n: usize, seed: &str, gap: &str| {
        let mut css = format!("--a0:{seed};");
        for k in 1..=n {
            css += &format!("--a{k}:var(--a{}){gap}var(--a{});", k - 1, k - 1);
        }
        css
    };
    // 長さは 2^(n+1) − 1（空白を含む）。20 段は 2,097,151 字で通り、21 段は壊れる
    let used = |n: usize, seed: &str| {
        format!("<path id=\"a\" style=\"{}--z:var(--a{n},);fill:var(--z,lime)\"/>", doubled(n, seed, " "))
    };
    with(&used(20, "x"), |d| {
        assert_eq!(text(d, d.styles.of(node(d, "a")), "fill"), "<unset>");
        assert!(d.styles.expanded.len() < 5 << 20, "{}", d.styles.expanded.len());
    });
    let over = format!("<path id=\"a\" style=\"{}fill:var(--a21,lime)\"/>", doubled(100, "x", " "));
    with(&over, |d| {
        assert_eq!(text(d, d.styles.of(node(d, "a")), "fill"), "lime");
        assert!(d.styles.expanded.len() < 5 << 20, "{}", d.styles.expanded.len());
    });
    // 空の値の倍々は 1 バイトも書かない
    let empty = format!("<path id=\"a\" style=\"{}fill:var(--a100) lime\"/>", doubled(100, "", ""));
    with(&empty, |d| {
        assert_eq!(text(d, d.styles.of(node(d, "a")), "fill"), " lime");
        assert_eq!(d.styles.expanded.len(), 0);
    });
}

/// 長さは UTF-16 の単位で数える（つなぎ目の注釈は数えない）。
#[test]
fn length_is_counted_in_utf16_units() {
    // 4 バイトの字は 2 単位、3 バイトの字は 1 単位
    for (c, n, ok) in [
        ("\u{1F600}", 1 << 20, true),
        ("\u{1F600}", (1 << 20) + 1, false),
        ("あ", 1 << 21, true),
        ("あ", (1 << 21) + 1, false),
    ] {
        let body = format!("<path id=\"a\" style=\"--a:{};--b:var(--a);fill:var(--b,lime)\"/>", c.repeat(n));
        assert_eq!(of(&body, "a", "fill"), if ok { "<unset>" } else { "lime" }, "{c} {n}");
    }
}

/// 写した量の合計が `expanded_bytes` を超えたら断る（1 文字も余計に書かない）。
#[test]
fn total_expansion_is_limited() {
    let svg = |n: usize| {
        let p: String = (0..n).map(|k| format!("<path style=\"--i:{k}\"/>")).collect();
        let long = "x".repeat(1000);
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><style>path{{fill:{long} var(--i)}}</style>{p}</svg>")
    };
    let need = parse_with(&svg(20), Limits::DEFAULT).unwrap();
    assert!(need > 20_000);
    let at = |expanded_bytes| Limits { expanded_bytes, ..Limits::DEFAULT };
    assert_eq!(parse_with(&svg(20), at(need)), Ok(need));
    match parse_with(&svg(20), at(need - 1)) {
        Err(Error::Limit(l)) => {
            assert_eq!((l.resource, l.needed, l.allowed), (Resource::Expanded, need, need - 1));
        }
        r => panic!("{r:?}"),
    }
}

/// 深い鎖・入れ子の代わりの値・大きな輪は、小さい積み上げで解ける（再帰しない）。
#[test]
fn deep_chains_do_not_recurse() {
    sumie_testkit::stack::on_small_stack(|| {
        let n = 20_000usize;
        let mut css = String::from("--a0:red;");
        for k in 1..=n {
            css += &format!("--a{k}:var(--a{});", k - 1);
        }
        assert_eq!(fill(&format!("{css}fill:var(--a{n})")), "red");
        // 大きな輪
        assert_eq!(fill(&format!("{css}--a0:var(--a{n});fill:var(--a7,lime)")), "lime");
        // 代わりの値の入れ子
        let nest = format!("{}lime{}", "var(--n,".repeat(n), ")".repeat(n));
        assert_eq!(fill(&format!("fill:{nest}")), "lime");
        assert_eq!(fill(&format!("fill:{}lime", "var(--n,".repeat(n))), "lime");
    });
}

/// 使うときに壊れた値の警告は、宣言ごとに 1 度。
#[test]
fn invalid_use_warns_once_per_declaration() {
    let body = "<style>path{fill:var(--n)}</style><path/><path/><path/>";
    with(body, |d| {
        let n =
            d.styles.warnings.as_slice().iter().filter(|w| w.kind == crate::report::WarningKind::InvalidValue).count();
        assert_eq!(n, 1);
    });
}

/// 使うときに壊れた値の警告の位置は、直に書いた壊れた値と同じ（`<style>` か宣言か属性の始まり）。
#[test]
fn invalid_use_warns_at_the_declaration() {
    let at = |src: &str| {
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        d.report().warnings().map(|w| w.position).collect::<Vec<_>>()
    };
    let head = "<svg xmlns=\"http://www.w3.org/2000/svg\">";
    for body in [
        "<rect/><rect style=\"--x:1 2;fill:@\"/>",
        "<style>g{--x:1 2}rect{stroke:red;fill:@}</style><g><rect/></g>",
        "<g style=\"--x:1 2\"><rect fill=\"@\"/></g>",
    ] {
        let src = format!("{head}{body}</svg>");
        let want = at(&src.replace('@', "1 2"));
        assert_eq!(want.len(), 1, "{body}");
        assert!(want[0].is_some_and(|x| x >= head.len() as u64), "{body}：{want:?}");
        assert_eq!(at(&src.replace('@', "var(--x)")), want, "{body}");
    }
}

/// 読んで描く（見積もり ≥ 実際も確かめる）。
fn pixels(body: &str) -> Vec<u8> {
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"100\" \
         height=\"100\">{body}</svg>"
    );
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    drawn(&d, &src)
}

/// 100×100 の文書を描く。
fn drawn(d: &Document<'_>, src: &str) -> Vec<u8> {
    use crate::pixmap::PixmapMut;
    use crate::plan::RenderOptions;
    let est = d.estimate_build(&crate::Resources::NONE, &Never).unwrap();
    let mut w = Watch::default();
    let t = d.build_watch(&crate::Resources::NONE, &Never, &mut w).unwrap();
    assert!(w.work <= est.work, "手間 {} < {}: {src}", est.work, w.work);
    assert!(w.peak <= est.peak_bytes, "確保 {} < {}: {src}", est.peak_bytes, w.peak);
    assert!(!w.over_released);
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let mut px = vec![0u8; 100 * 100 * 4];
    plan.render(&mut PixmapMut::new(&mut px, 100, 100, 400).unwrap(), &Never).unwrap();
    px
}

/// `var()` で書いた文書と、値を直に書いた文書の絵が同じで、何かは描いている。
fn same(var: &str, plain: &str) {
    let want = pixels(plain);
    assert!(want.iter().any(|&x| x != 0), "{plain}");
    assert!(pixels(var) == want, "{var}");
}

/// 同じ範囲を、違うプロパティ・違う要素・違う置き場の値が指しても、引いた先を取り違えない（`doc::refs` の共有の鍵）。
#[test]
fn shared_ranges_keep_their_kinds() {
    let defs = "<defs><marker id=\"m\" markerWidth=\"9\" markerHeight=\"9\" markerUnits=\"userSpaceOnUse\"><rect \
                width=\"9\" height=\"9\" fill=\"red\"/></marker><linearGradient id=\"g\"><stop \
                stop-color=\"red\"/><stop offset=\"1\" stop-color=\"blue\"/></linearGradient><clipPath id=\"c\"><path \
                d=\"M0 0H50V90H0Z\"/></clipPath><mask id=\"k\"><path d=\"M0 0H90V50H0Z\" fill=\"#fff\"/></mask></defs>";
    let p = "<path id=\"p\" d=\"M10 10H60V60H20Z\"";
    // 塗りと marker・clip-path と mask が同じ --x を指す（どちらが先でも）
    for (x, body, plain) in [
        ("url(#m)", "fill:var(--x);marker-start:var(--x)", "fill:none;marker-start:url(#m)"),
        ("url(#g)", "marker-start:var(--x);fill:var(--x)", "fill:url(#g)"),
        ("url(#c)", "clip-path:var(--x);mask:var(--x)", "clip-path:url(#c);mask:url(#c)"),
        ("url(#k)", "clip-path:var(--x);mask:var(--x)", "clip-path:url(#k);mask:url(#k)"),
        ("url(#c)", "clip-path:var(--x)", "clip-path:url(#c)"),
    ] {
        let q = "<path d=\"M70 10H90V90H70Z\"";
        same(
            &format!(
                "<style>path.p{{{body}}}</style>{defs}<g style=\"--x:{x}\">{p} class=\"p\"/>{q} class=\"p\"/></g>"
            ),
            &format!("{defs}<g>{p} style=\"{plain}\"/>{q} style=\"{plain}\"/></g>"),
        );
        // --x を規則に書いた形
        same(
            &format!("<style>g{{--x:{x}}} path.p{{{body}}}</style>{defs}<g>{p} class=\"p\"/>{q} class=\"p\"/></g>"),
            &format!("{defs}<g>{p} style=\"{plain}\"/>{q} style=\"{plain}\"/></g>"),
        );
    }
}

/// 覚えの鍵は、値の置き場も見る：`<style>` の中の範囲と、展開した文字の範囲が、たまたま同じ位置でも取り違えない。
#[test]
fn shared_ranges_keep_their_buffers() {
    // 確かめた値：展開した「1 2」（塗りでは壊れた値）と、`<style>` の red が、どちらも 7..10
    let dash = "<path stroke-dasharray=\"1\" d=\"M0 0h9\" style=\"stroke-dasharray:var(--a) 2 3 4\"/>";
    same(
        &format!(
            "<style>#b{{--x:red}}</style><g style=\"--a:1\">{dash}<path d=\"M0 0h9v9\" style=\"fill:var(--a) 2\"/><rect \
             id=\"b\" width=\"20\" height=\"20\" style=\"fill:var(--x)\"/></g>"
        ),
        "<path d=\"M0 0h9v9\"/><rect width=\"20\" height=\"20\" fill=\"red\"/>",
    );
    // つないだ値：`<style>` の「7 5」と、展開した「1 1」が、どちらも 7..10
    let line = |at: u32, dash: &str| {
        format!("<path d=\"M0 {at}h90\" fill=\"none\" stroke=\"red\" stroke-dasharray=\"{dash}\"/>")
    };
    same(
        &format!(
            "<style>#b{{--a:7 5}}.k{{fill:none;stroke:red;stroke-dasharray:var(--a) 9}}</style><g \
             style=\"--a:1\">{dash}<path class=\"k\" d=\"M0 5h90\" style=\"--a:var(--b) 1;--b:1\"/><path class=\"k\" \
             id=\"b\" d=\"M0 9h90\"/></g>"
        ),
        &format!("{}{}", line(5, "1 1 9"), line(9, "7 5 9")),
    );
}

/// `d` と破線を展開した値から読む（木を作る段の読みは、同じ範囲を 1 度だけ）。
#[test]
fn geometry_and_dashes_expand() {
    let n = 30;
    let many = |attr: &str| (0..n).map(|k| format!("<path transform=\"translate({k})\" {attr}/>")).collect::<String>();
    same(
        &format!(
            "<style>path{{d:var(--d);stroke-dasharray:var(--e);stroke:var(--s);fill:none}}</style><g \
             style=\"--d:path('M10 10H60V60');--e:3,var(--f);--f:2 1;--s:blue\">{}</g>",
            many("")
        ),
        &many("d=\"M10 10H60V60\" stroke-dasharray=\"3 2 1\" stroke=\"blue\" fill=\"none\""),
    );
}

/// `use` の中身は `use` の場所の値を受け継ぐ。どの形も、値を直に書いた写しと同じ絵（Chrome 159 で測った形）。
#[test]
fn use_content_inherits_custom_properties() {
    let p = "d=\"M0 0H20V20H0Z\"";
    let sym = format!("<symbol id=\"s\" overflow=\"visible\"><path {p} style=\"fill:var(--c,gray)\"/></symbol>");
    let at = |x: u32, y: u32, c: &str| format!("<path transform=\"translate({x} {y})\" {p} fill=\"{c}\"/>");
    // 部品を違う色で使う（defs・symbol の中。書いてある場所には値がない）
    same(
        &format!(
            "{sym}<use href=\"#s\" style=\"--c:red\"/><use href=\"#s\" x=\"30\" style=\"--c:blue\"/><use href=\"#s\" \
             x=\"60\"/><g style=\"--c:lime\"><use href=\"#s\" y=\"30\"/><use href=\"#s\" x=\"30\" y=\"30\"/></g>"
        ),
        &[at(0, 0, "red"), at(30, 0, "blue"), at(60, 0, "gray"), at(0, 30, "lime"), at(30, 30, "lime")].concat(),
    );
    // 入れ子：中の use が値を変える・外の値がそのまま届く
    same(
        &format!(
            "{sym}<defs><g id=\"o\"><use href=\"#s\"/><use href=\"#s\" x=\"30\" style=\"--c:blue\"/><g \
             style=\"--c:var(--d)\"><use href=\"#s\" x=\"60\"/></g></g></defs><use href=\"#o\" \
             style=\"--c:red;--d:lime\"/><use href=\"#o\" y=\"40\" style=\"--c:navy;--d:teal\"/>"
        ),
        &[
            at(0, 0, "red"),
            at(30, 0, "blue"),
            at(60, 0, "lime"),
            at(0, 40, "navy"),
            at(30, 40, "blue"),
            at(60, 40, "teal"),
        ]
        .concat(),
    );
    // 参照先の自分の宣言・規則の宣言が勝つ
    same(
        &format!(
            "<style>.k{{--c:teal}}</style><defs><g id=\"a\" style=\"--c:lime\"><path {p} fill=\"var(--c)\"/></g><g \
             id=\"b\"><path class=\"k\" {p} fill=\"var(--c)\"/></g></defs><g style=\"--c:red\"><use href=\"#a\"/><use \
             href=\"#b\" x=\"30\"/></g>"
        ),
        &[at(0, 0, "lime"), at(30, 0, "teal")].concat(),
    );
    // 書いてある場所で描く要素は、書いてある場所の値のまま
    same(
        &format!(
            "<g style=\"--c:red\"><path id=\"a\" {p} fill=\"var(--c)\"/></g><g style=\"--c:blue\"><use href=\"#a\" \
             x=\"30\"/></g>"
        ),
        &[at(0, 0, "red"), at(30, 0, "blue")].concat(),
    );
}

/// グラデーション・clipPath・mask・pattern・marker の中身は、参照の場所でなく、書いてある場所の値を使う。その中の `use` も。
#[test]
fn referenced_content_uses_its_own_place() {
    let defs = |c: &str| {
        format!(
            "<linearGradient id=\"g\"><stop stop-color=\"{c}\"/></linearGradient><pattern id=\"p\" width=\"1\" \
             height=\"1\"><use href=\"#s\"/></pattern><marker id=\"m\" markerWidth=\"9\" markerHeight=\"9\" \
             markerUnits=\"userSpaceOnUse\"><use href=\"#s\"/></marker><symbol id=\"s\"><path d=\"M0 0H20V20H0Z\" \
             fill=\"{c}\"/></symbol>"
        )
    };
    let body = "<path d=\"M10 10H40V40H10Z\" fill=\"url(#g)\"/><path d=\"M50 10H80V40H50Z\" fill=\"url(#p)\"/><path \
                d=\"M50 60H80V80\" fill=\"none\" marker-start=\"url(#m)\"/>";
    same(
        &format!("<g style=\"--c:red\">{}</g><g style=\"--c:blue\">{body}</g>", defs("var(--c)")),
        &format!("{}{body}", defs("red")),
    );
}

/// 影の木の表（`:root` のある規則の並び）を、`use` の場所の値で展開し直す。
#[test]
fn contextual_rules_and_copies() {
    let p = "d=\"M0 0H20V20H0Z\"";
    let at = |x: u32, c: &str| format!("<path transform=\"translate({x})\" {p} fill=\"{c}\"/>");
    for css in [
        ":root{--c:red} path{fill:var(--c)}",
        "@layer x,y;@layer y{path{fill:var(--c,red)}}@layer x{path{fill:var(--c,red)}}",
    ] {
        same(
            &format!(
                "<style>{css}</style><defs><g id=\"i\"><path {p}/></g><g id=\"o\"><use href=\"#i\"/><use href=\"#i\" \
                 x=\"25\" style=\"--c:lime\"/></g></defs><use href=\"#o\"/><use href=\"#o\" x=\"50\" style=\"--c:blue\"/>"
            ),
            &[at(0, "red"), at(25, "lime"), at(50, "blue"), at(75, "lime")].concat(),
        );
    }
}

/// 写しは、値の違う使い方の数だけ。書いてある場所と同じ値・同じ組なら使い回す。
#[test]
fn copies_are_shared_by_the_environment() {
    let roots = |body: &str| with(body, |d| d.styles.shadow.roots.len());
    let sym = "<symbol id=\"s\"><path fill=\"var(--c)\"/></symbol>";
    let use_ = "<use href=\"#s\"/>";
    // 値を根で決めただけ・展開を待つ値のない部品
    assert_eq!(roots(&format!("<g style=\"--c:red\">{sym}{use_}{use_}</g>")), 0);
    assert_eq!(roots(&format!("{sym}{use_}<path fill=\"var(--c)\"/>")), 0);
    assert_eq!(roots("<symbol id=\"s\"><path/></symbol><use href=\"#s\" style=\"--c:red\" fill=\"var(--c)\"/>"), 0);
    // 使わない defs の中の use からは作らない
    assert_eq!(roots(&format!("{sym}<defs><g id=\"d\" style=\"--c:red\">{use_}</g></defs>")), 0);
    assert_eq!(roots(&format!("{sym}<g style=\"--c:red\">{use_}{use_}</g>{use_}")), 1);
    assert_eq!(roots(&format!("{sym}<g style=\"--c:red\">{use_}</g><g style=\"--c:red\">{use_}</g>")), 2);
    // 幅を参照先の値で展開しても、`use` の場所の組は変わらない
    let own = "<symbol id=\"s\" style=\"--w:9\"><path fill=\"var(--c)\"/></symbol>";
    let sized = "<use href=\"#s\" width=\"var(--w)\"/>";
    assert_eq!(roots(&format!("{own}<g style=\"--c:red\">{sized}{sized}</g>")), 1);
}

/// 根は節の昇順（`Sweep` の前提）、`use` の表は文脈・節の昇順で重ならない。倍々の部品も、値が同じなら写しは段ごとに 1 つ。
#[test]
fn doubled_parts_make_one_copy_per_level() {
    let mut body = String::from("<g id=\"a0\"><path fill=\"var(--c)\"/></g>");
    for k in 1..=60 {
        body += &format!("<g id=\"a{k}\"><use href=\"#a{0}\"/><use href=\"#a{0}\"/></g>", k - 1);
    }
    let src = format!("<defs>{body}</defs><use href=\"#a60\" style=\"--c:red\"/>");
    with(&src, |d| {
        let s = &d.styles.shadow;
        assert_eq!(s.roots.len(), 61);
        assert!(s.roots.as_slice().windows(2).all(|w| w[0].node <= w[1].node));
        assert!(s.uses.as_slice().windows(2).all(|w| (w[0].ctx, w[0].node) < (w[1].ctx, w[1].node)));
        assert_eq!(s.uses.len(), 121);
    });
    // 段ごとに値を変えると、使う数だけ要る：`instances` で断る（1 つも使わなければ読める）
    let mut body = String::from("<g id=\"a0\"><path fill=\"var(--c)\"/></g>");
    for k in 1..=30 {
        let u = |c: u32| format!("<use href=\"#a{}\" style=\"--c:{c}\"/>", k - 1);
        body += &format!("<g id=\"a{k}\">{}{}</g>", u(1), u(2));
    }
    let ns = "xmlns=\"http://www.w3.org/2000/svg\"";
    let limits = Limits { instances: 1 << 12, ..Limits::DEFAULT };
    assert_eq!(parse_with(&format!("<svg {ns}><defs>{body}</defs></svg>"), limits), Ok(0));
    match parse_with(&format!("<svg {ns}><defs>{body}</defs><use href=\"#a30\"/></svg>"), limits) {
        Err(Error::Limit(l)) => {
            assert_eq!((l.resource, l.needed, l.allowed), (Resource::Instances, (1 << 12) + 1, 1 << 12));
        }
        r => panic!("{r:?}"),
    }
}

/// 写しの中の `:lang()` は、`use` の場所の言語で照らす。
#[test]
fn copies_take_the_language_of_the_use() {
    let rect = "<rect id=\"r\" width=\"20\" height=\"20\"/>";
    same(
        &format!(
            "<style>rect:lang(ja){{fill:var(--c,red)}}</style><defs>{rect}</defs><use lang=\"ja\" href=\"#r\" \
             style=\"--c:lime\"/><use lang=\"en\" href=\"#r\" y=\"30\" style=\"--c:blue\"/>"
        ),
        "<rect width=\"20\" height=\"20\" fill=\"lime\"/><rect y=\"30\" width=\"20\" height=\"20\"/>",
    );
}

/// 写しごとに違う長い値の長さの属性も、見積もりが抑える（[`drawn`] が確かめる）。
#[test]
fn long_lengths_in_copies_are_estimated() {
    let uses =
        (0..8).map(|k| format!("<use href=\"#r\" style=\"--n:{}{k};--m:3 \"/>", "0".repeat(3000))).collect::<String>();
    pixels(&format!(
        "<defs><line id=\"r\" stroke=\"red\" x1=\"var(--n)\" x2=\"var(--n)\" y1=\"var(--m)\" \
         y2=\"var(--n)\"/></defs>{uses}"
    ));
}

/// `use` の輪は写さずに止まる（輪のために欠けた写しを使い回さないことは `scenes` が見る）。
#[test]
fn reference_cycles_terminate() {
    let p = "<path d=\"M0 0H20V20H0Z\" fill=\"var(--c,gray)\"/>";
    for body in [
        // 自分を含む参照先
        format!("<g id=\"a\" style=\"--c:red\">{p}<use href=\"#a\"/></g><use href=\"#a\" x=\"30\"/>"),
        // 2 つの輪。1 周ごとに値が伸びる形
        format!(
            "<defs><g id=\"a\" style=\"--c:var(--d)x\">{p}<use href=\"#b\"/></g><g id=\"b\" \
             style=\"--d:var(--c)\">{p}<use href=\"#a\"/></g></defs><use href=\"#a\"/><use href=\"#b\" x=\"30\"/>"
        ),
        // 互いに全部を指す
        {
            let all =
                |k: u32| (0..6).map(|j| format!("<use href=\"#c{j}\" style=\"--c:{k}{j}\"/>")).collect::<String>();
            let gs = (0..6).map(|k| format!("<g id=\"c{k}\">{p}{}</g>", all(k))).collect::<String>();
            format!("<defs>{gs}</defs><use href=\"#c0\"/>")
        },
    ] {
        with(&body, |d| assert!(d.styles.shadow.roots.len() < 5000, "{body}"));
    }
}

/// 使うときに壊れた値の警告は、描く所の分だけ（`<symbol>` の中の、`use` で値を渡す `var()` では出さない）。
#[test]
fn warnings_only_where_content_is_drawn() {
    let bad = |body: &str| {
        with(body, |d| {
            d.styles.warnings.as_slice().iter().filter(|w| w.kind == crate::report::WarningKind::InvalidValue).count()
        })
    };
    let sym = "<symbol id=\"s\"><path fill=\"var(--c)\"/><path fill=\"var(--d,red)\"/></symbol>";
    assert_eq!(bad(sym), 0);
    assert_eq!(bad(&format!("{sym}<use href=\"#s\" style=\"--c:red\"/>")), 0);
    assert_eq!(bad(&format!("{sym}<use href=\"#s\"/><use href=\"#s\"/>")), 1);
    assert_eq!(bad(&format!("{sym}<use href=\"#s\" style=\"--d:foo\"/>")), 2);
    let root = "<style>:root{--k:red}</style>";
    assert_eq!(bad(&format!("{root}{sym}<use href=\"#s\" style=\"--c:red\"/>")), 0);
    assert_eq!(bad(&format!("{root}{sym}<use href=\"#s\"/><use href=\"#s\"/>")), 1);
    // グラデーション・clipPath・フィルタの中身は、defs の中でも書いてある場所で使う
    for body in [
        "<linearGradient><stop stop-color=\"var(--c)\"/></linearGradient>",
        "<radialGradient><stop stop-color=\"var(--c)\"/></radialGradient>",
        "<clipPath><path fill=\"var(--c)\"/></clipPath>",
        "<mask><path fill=\"var(--c)\"/></mask>",
        "<filter><feFlood flood-color=\"var(--c)\"/></filter>",
    ] {
        assert_eq!(bad(&format!("<defs>{body}</defs>")), 1, "{body}");
    }
    assert_eq!(bad("<defs><path fill=\"var(--c)\"/></defs>"), 0);
    // 描かない枠の警告も、親から受け継ぐ値と `use` の写しで出す
    let boxed = |body: &str| with(body, |d| d.styles.warnings.len());
    let rect = "<rect width=\"9\" height=\"9\"";
    let plain = |o: &str| boxed(&format!("<g style=\"outline:{o}\">{rect} style=\"outline:inherit\"/></g>"));
    assert!(plain("1px solid red") > plain("none"));
    assert_eq!(
        boxed(&format!("<g style=\"--o:1px solid red;outline:var(--o)\">{rect} style=\"outline:inherit\"/></g>")),
        plain("1px solid red")
    );
    let used = |o: &str| {
        let uses = format!("<use href=\"#r\" style=\"--o:{o}\"/>").repeat(2);
        boxed(&format!("<defs>{rect} id=\"r\" style=\"outline:var(--o)\"/></defs>{uses}"))
    };
    assert!(used("1px solid red") > used("none"), "{} {}", used("1px solid red"), used("none"));
    // 影の木の根の親は `use`（書いてある所の親ではない）
    let copied = |fill: &str| {
        boxed(&format!(
            "<style>use #r{{fill:red}}</style><g style=\"outline:1px solid red\"><g id=\"r\" \
             style=\"outline:inherit\">{rect} fill=\"{fill}\"/></g></g><use href=\"#r\"/>"
        ))
    };
    assert_eq!(copied("var(--c,lime)"), copied("lime"));
}
