#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::cancel::Never;
use crate::css::sheet::SheetBuilder;
use crate::error::Stage;
use crate::limits::Limits;
use crate::style::ColorScheme;

/// 文書と CSS をカスケードし、id ごとの（プロパティの名前 → 値の文字列・どこから）。
type Row = (String, Vec<(String, String, u8)>);

fn run(svg: &str, css: &str) -> Vec<Row> {
    let input = svg.as_bytes();
    let b0 = Budget::new(Stage::EstimateParse, u64::MAX, u64::MAX, &Never);
    let counts = crate::xml::count(input, &Limits::DEFAULT, &b0, Stage::EstimateParse).unwrap();
    let b1 = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let doc = crate::xml::build(input, &counts, &Limits::DEFAULT, &b1, Stage::Parse).unwrap();
    let b2 = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let mut sb = SheetBuilder::new(&b2);
    sb.add(css.as_bytes(), None, 0).unwrap();
    let sheet = sb.finish().unwrap();
    let b3 = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let env = Env { color_scheme: ColorScheme::Light, size: Some((100.0, 100.0)), font_size: 12.0 };
    let st = cascade(&doc, input, &sheet, &env, true, &b3).unwrap();
    assert!(b3.max_spend() < crate::budget::CANCEL_INTERVAL);
    assert_eq!(st.index.len(), doc.nodes.len() + 1);
    let mut out = Vec::new();
    for (i, n) in doc.nodes.as_slice().iter().enumerate() {
        if n.kind != crate::xml::KIND_ELEMENT {
            continue;
        }
        let id = doc
            .attr(
                input,
                n,
                NS_NONE,
                b"id",
                &crate::budget::Budget::new(crate::error::Stage::Parse, u64::MAX, u64::MAX, &crate::cancel::Never),
            )
            .unwrap()
            .map(|v| String::from_utf8_lossy(v).to_string())
            .unwrap_or_else(|| String::from_utf8_lossy(n.local.of(input)).to_string());
        let specs = st
            .of(i as u32)
            .iter()
            .map(|s| {
                let buf = match s.src {
                    SRC_SHEET => sheet.text.as_slice(),
                    SRC_STORE => doc.store.as_slice(),
                    _ => input,
                };
                let name = String::from_utf8_lossy(prop(s.prop).unwrap().name).to_string();
                let v = match s.wide {
                    1 => "inherit".to_string(),
                    2 => "initial".to_string(),
                    3 => "unset".to_string(),
                    _ => String::from_utf8_lossy(s.value.of(buf)).to_string(),
                };
                (name, v, s.origin)
            })
            .collect();
        out.push((id, specs));
    }
    out
}

fn get<'a>(out: &'a [Row], id: &str, prop: &str) -> Option<&'a str> {
    out.iter().find(|(i, _)| i == id)?.1.iter().find(|(p, _, _)| p == prop).map(|(_, v, _)| v.as_str())
}

const SVG: &str = "xmlns=\"http://www.w3.org/2000/svg\"";

/// 文字の値の 1 バイト（id の要素の、名前の指定の値の全体の言葉と `pad[0]`）。`text` は文字のある文書としてカスケードするか。
fn byte_of(svg: &str, css: &str, text: bool, id: &str, name: &str) -> Option<(u8, u8)> {
    let input = svg.as_bytes();
    let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let counts = crate::xml::count(input, &Limits::DEFAULT, &b, Stage::Parse).unwrap();
    let doc = crate::xml::build(input, &counts, &Limits::DEFAULT, &b, Stage::Parse).unwrap();
    let mut sb = SheetBuilder::new(&b);
    sb.add(css.as_bytes(), None, 0).unwrap();
    let sheet = sb.finish().unwrap();
    let env = Env { color_scheme: ColorScheme::Light, size: Some((100.0, 100.0)), font_size: 12.0 };
    let st = cascade(&doc, input, &sheet, &env, text, &b).unwrap();
    let node = (0..doc.nodes.len() as u32).find(|&i| {
        let n = doc.node(i).unwrap();
        n.kind == crate::xml::KIND_ELEMENT && doc.attr(input, n, NS_NONE, b"id", &b).unwrap() == Some(id.as_bytes())
    })?;
    let want = lookup_css(name.as_bytes()).unwrap();
    st.of(node).iter().find(|s| s.prop == want).map(|s| (s.wide, s.pad[0]))
}

/// 文字の値のまとめは、文字のある文書でだけ長い名前に分け、値は宣言ごとに 1 度だけ 1 バイトに読む（M5 の単位 S）。
#[test]
fn text_shorthands_expand_only_with_text() {
    let t = |style: &str, name: &str| {
        let svg = format!("<svg {SVG}><text id=\"a\" style=\"{style}\">x</text></svg>");
        byte_of(&svg, "", true, "a", name)
    };
    let (none, initial) = (WIDE_NONE, WIDE_INITIAL);
    // font-variant のまとめは 5 つの長い名前に。あとの長い名前・前の長い名前との順が残る
    assert_eq!(t("font-variant:small-caps ordinal", "font-variant-caps"), Some((none, text::CAPS_SMALL)));
    assert_eq!(t("font-variant:small-caps ordinal", "font-variant-numeric"), Some((none, text::NUM_ORDINAL)));
    assert_eq!(t("font-variant:small-caps ordinal", "font-variant-ligatures"), Some((none, 0)));
    assert_eq!(t("font-variant:small-caps ordinal", "font-variant"), None);
    assert_eq!(t("font-variant-caps:unicase;font-variant:none", "font-variant-caps"), Some((none, 0)));
    assert_eq!(t("font-variant:none;font-variant-ligatures:contextual", "font-variant-ligatures"), Some((none, 64)));
    assert_eq!(t("font-variant:inherit", "font-variant-position"), Some((WIDE_INHERIT, 0)));
    // font のまとめ：小型の大文字だけを書け、ほかの長い名前と font-optical-sizing・font-size-adjust は初期の値に戻す。
    // font-synthesis と text-spacing-trim は戻さない（Chrome と同じ）
    let pre = "font-variant-numeric:ordinal;font-optical-sizing:none;font-synthesis:none;text-spacing-trim:space-all;font-size-adjust:1;";
    let f = |v: &str, name: &str| t(&format!("{pre}font:{v}"), name);
    assert_eq!(f("small-caps 12px a", "font-variant-caps"), Some((none, text::CAPS_SMALL)));
    assert_eq!(f("12px a", "font-variant-caps"), Some((initial, 0)));
    assert_eq!(f("small-caps 12px a", "font-variant"), None);
    for name in ["font-variant-numeric", "font-optical-sizing", "font-size-adjust", "font-variant-position"] {
        assert_eq!(f("small-caps 12px a", name).map(|x| x.0), Some(initial), "{name}");
    }
    assert_eq!(f("12px a", "font-synthesis-style"), Some((none, 0)));
    assert_eq!(f("12px a", "text-spacing-trim"), Some((none, text::TRIM_SPACE_ALL)));
    assert_eq!(f("inherit", "font-variant-caps").map(|x| x.0), Some(WIDE_INHERIT));
    // white-space と text-decoration は、効く部分の欄だけに置く
    assert_eq!(t("white-space:pre", "white-space-collapse"), Some((none, text::WS_PRESERVE)));
    assert_eq!(t("white-space-collapse:preserve;white-space:nowrap", "white-space-collapse"), Some((none, 0)));
    assert_eq!(t("white-space:pre;white-space-collapse:collapse", "white-space-collapse"), Some((none, 0)));
    assert_eq!(t("white-space:revert", "white-space-collapse"), Some((WIDE_REVERT, 0)));
    assert_eq!(t("white-space:pre", "white-space"), None);
    assert_eq!(t("white-space:pre-line", "white-space-collapse"), Some((none, text::WS_BREAKS)));
    assert_eq!(t("white-space:pre-line", "text-wrap-mode"), Some((none, text::WS_WRAP)));
    assert_eq!(t("white-space:pre-wrap", "white-space-collapse"), Some((none, text::WS_PRESERVE)));
    assert_eq!(t("white-space:pre-wrap", "text-wrap-mode"), Some((none, text::WS_WRAP)));
    assert_eq!(t("white-space:pre-wrap;text-wrap:nowrap balance", "text-wrap-mode"), Some((none, 0)));
    assert_eq!(t("text-wrap:nowrap;white-space:revert", "text-wrap-mode"), Some((WIDE_REVERT, 0)));
    assert_eq!(t("text-wrap:nowrap", "text-wrap"), None);
    assert_eq!(t("text-decoration:red wavy underline", "text-decoration-line"), Some((none, text::LINE_UNDER)));
    assert_eq!(t("font-synthesis:style", "font-synthesis-weight"), Some((none, 0)));
    assert_eq!(t("font-synthesis:style", "font-synthesis-style"), Some((none, 1)));
    // all：分けた長い名前に同じ言葉を置く
    assert_eq!(t("white-space:pre;all:initial", "white-space-collapse"), Some((initial, 0)));
    assert_eq!(t("all:inherit;font-variant:small-caps", "font-variant-caps"), Some((none, 1)));
    assert_eq!(t("all:inherit", "font-synthesis-weight"), Some((WIDE_INHERIT, 0)));
    // 規則から来たものも同じ
    let svg = format!("<svg {SVG}><text id=\"a\" font-variant=\"small-caps\" white-space=\"pre\">x</text></svg>");
    assert_eq!(
        byte_of(&svg, "text{font-variant:all-small-caps}", true, "a", "font-variant-caps"),
        Some((none, text::CAPS_ALL_SMALL))
    );
    // 属性で読むのは font-variant だけ（white-space・font-size-adjust は CSS だけ。ADR-223 (9)）
    assert_eq!(byte_of(&svg, "", true, "a", "font-variant-caps"), Some((none, text::CAPS_SMALL)));
    assert_eq!(byte_of(&svg, "", true, "a", "white-space-collapse"), None);
    // 文字のない文書では分けない（まとめのまま 1 つ。文字だけに効く名前は置かない）
    let g = format!(
        "<svg {SVG}><g id=\"a\" style=\"font-variant:small-caps;font-optical-sizing:none;white-space:pre\"/></svg>"
    );
    assert_eq!(byte_of(&g, "", false, "a", "font-variant"), Some((none, 0)));
    assert_eq!(byte_of(&g, "", false, "a", "white-space"), Some((none, 0)));
    assert_eq!(byte_of(&g, "", false, "a", "font-variant-caps"), None);
    assert_eq!(byte_of(&g, "", false, "a", "font-optical-sizing"), None);
}

#[test]
fn cascade_order() {
    let svg = format!(
        "<svg {SVG}><rect id=\"a\" class=\"c\" fill=\"red\" stroke=\"blue\" style=\"stroke: green; opacity: .5 !important\"/><rect id=\"b\" fill=\"red\"/></svg>"
    );
    let css = "rect { fill: yellow; stroke: black !important; opacity: 1 !important } #b { fill: purple } .c { fill: orange }";
    let out = run(&svg, css);
    // 規則は属性に勝ち、詳細度の高い規則が勝つ
    assert_eq!(get(&out, "a", "fill"), Some("orange"));
    assert_eq!(get(&out, "b", "fill"), Some("purple"));
    // 規則の !important は style 属性に勝ち、style 属性の !important は規則の !important に勝つ
    assert_eq!(get(&out, "a", "stroke"), Some("black"));
    assert_eq!(get(&out, "a", "opacity"), Some(".5"));
    // 同じ規則の後の宣言が勝つ・壊れた値は前の宣言を残す
    let out = run(&svg, "rect { fill: blue; fill: nonsense } rect { stroke: green; stroke: 1px }");
    assert_eq!(get(&out, "b", "fill"), Some("blue"));
    assert_eq!(get(&out, "b", "stroke"), Some("green"));
    // 属性より規則が強いので、a の style 属性（stroke: green）と規則が同じ値
    assert_eq!(get(&out, "a", "stroke"), Some("green"));
}

#[test]
fn layers_and_conditions() {
    let svg = format!("<svg {SVG}><rect id=\"a\"/></svg>");
    let css = "@layer base, top; @layer top { rect { fill: red; stroke: red !important } } @layer base { rect { fill: blue; stroke: blue !important } } rect { opacity: .3 } @layer top { rect { opacity: .9 } }";
    let out = run(&svg, css);
    // 後の層が勝つ・!important は前の層が勝つ・層のない規則が層の規則に勝つ
    assert_eq!(get(&out, "a", "fill"), Some("red"));
    assert_eq!(get(&out, "a", "stroke"), Some("blue"));
    assert_eq!(get(&out, "a", "opacity"), Some(".3"));
    let out = run(
        &svg,
        "@media print { rect { fill: red } } @media (min-width: 50px) { rect { stroke: green } } @supports (bogus: 1) { rect { opacity: .5 } }",
    );
    assert_eq!(get(&out, "a", "fill"), None);
    assert_eq!(get(&out, "a", "stroke"), Some("green"));
    assert_eq!(get(&out, "a", "opacity"), None);
}

#[test]
fn presentation_attributes() {
    let svg = format!(
        "<svg {SVG}><text id=\"t\" x=\"1 2 3\" font-size=\"20\" FILL=\"red\" mix-blend-mode=\"multiply\" transform=\"rotate(45)\"/><rect id=\"r\" x=\"5\" width=\"bogus\" style=\"marker: url(#m); FILL: Green\"/></svg>"
    );
    let out = run(&svg, "");
    // text の x は幾何のプロパティでない・大文字の属性は読まない・mix-blend-mode は属性で読まない
    assert_eq!(get(&out, "t", "x"), None);
    assert_eq!(get(&out, "t", "font-size"), Some("20"));
    assert_eq!(get(&out, "t", "fill"), None);
    assert_eq!(get(&out, "t", "mix-blend-mode"), None);
    assert_eq!(get(&out, "t", "transform"), Some("rotate(45)"));
    assert_eq!(get(&out, "r", "x"), Some("5"));
    // 壊れた属性の値は無視・style 属性のプロパティの名前は大文字小文字を問わない・marker は 3 つに分ける
    assert_eq!(get(&out, "r", "width"), None);
    assert_eq!(get(&out, "r", "fill"), Some("Green"));
    for m in ["marker-start", "marker-mid", "marker-end"] {
        assert_eq!(get(&out, "r", m), Some("url(#m)"));
    }
    // 全体の言葉
    let out = run(&format!("<svg {SVG}><g id=\"g\" fill=\"inherit\" style=\"stroke: unset\"/></svg>"), "");
    assert_eq!(get(&out, "g", "fill"), Some("inherit"));
    assert_eq!(get(&out, "g", "stroke"), Some("unset"));
}

#[test]
fn foreign_elements_have_no_styles() {
    let svg = format!("<svg {SVG} xmlns:x=\"urn:x\"><x:a id=\"f\" fill=\"red\"/><rect id=\"r\"/></svg>");
    let out = run(&svg, "* { stroke: blue }");
    assert!(out.iter().find(|(i, _)| i == "f").unwrap().1.is_empty());
    assert_eq!(get(&out, "r", "stroke"), Some("blue"));
}

/// `font` のまとめは長い名前に分け、書いていない長い名前は initial（あとの長い名前の宣言との順が残る。Chrome と同じ）。
#[test]
fn font_shorthand_expands() {
    let svg = format!(
        "<svg {SVG}><text id=\"a\" style=\"font-size:10px; font: italic 30px/2 serif\"/><text id=\"b\" style=\"font: 30px serif; font-size:10px\"/><text id=\"c\" style=\"font: inherit\"/><text id=\"d\" style=\"font: caption\"/></svg>"
    );
    let out = run(&svg, "");
    assert_eq!(get(&out, "a", "font-size"), Some("30px"));
    assert_eq!(get(&out, "a", "font-style"), Some("italic"));
    assert_eq!(get(&out, "a", "line-height"), Some("2"));
    assert_eq!(get(&out, "a", "font-family"), Some("serif"));
    assert_eq!(get(&out, "a", "font-weight"), Some("initial"));
    assert_eq!(get(&out, "a", "font-kerning"), Some("initial"));
    assert_eq!(get(&out, "b", "font-size"), Some("10px"));
    assert_eq!(get(&out, "b", "font-family"), Some("serif"));
    assert_eq!(get(&out, "c", "font-size"), Some("inherit"));
    assert_eq!(get(&out, "c", "font-family"), Some("inherit"));
    assert_eq!(get(&out, "d", "font-family"), Some("initial"));
}

/// `revert-layer` は宣言がないものとして弱い宣言に戻す。名前の escape を解く。`d` 属性はパスの書き方。アニメーションの
/// 要素の `fill` は塗りでない。
#[test]
fn revert_layer_escapes_and_attributes() {
    let svg = format!(
        "<svg {SVG}><rect id=\"r\" fill=\"green\" style=\"fill: revert-layer; f\\69ll-opacity: .5\"/><path id=\"p\" d=\"M0 0 L1 1\"/><animate id=\"a\" fill=\"freeze\"/></svg>"
    );
    let out = run(&svg, "@layer a { rect { stroke: blue } } rect { stroke: revert-layer }");
    assert_eq!(get(&out, "r", "fill"), Some("green"));
    assert_eq!(get(&out, "r", "fill-opacity"), Some(".5"));
    assert_eq!(get(&out, "r", "stroke"), Some("blue"));
    assert_eq!(get(&out, "p", "d"), Some("M0 0 L1 1"));
    assert_eq!(get(&out, "a", "fill"), None);
}

/// 大きさの決まらない文書では vw などは壊れた値（警告して属性の値に戻る）。規則の width は単位のない数を受けない。
#[test]
fn viewport_units_and_unitless_css() {
    let svg =
        format!("<svg {SVG}><rect id=\"r\" width=\"5\" style=\"width: 10vw\"/><rect id=\"s\" width=\"5\"/></svg>");
    let input = svg.as_bytes();
    let b0 = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let counts = crate::xml::count(input, &Limits::DEFAULT, &b0, Stage::Parse).unwrap();
    let doc = crate::xml::build(input, &counts, &Limits::DEFAULT, &b0, Stage::Parse).unwrap();
    let mut sb = SheetBuilder::new(&b0);
    sb.add(b"#s { width: 100 }", None, 0).unwrap();
    let sheet = sb.finish().unwrap();
    let env = Env { color_scheme: ColorScheme::Light, size: None, font_size: 12.0 };
    let st = cascade(&doc, input, &sheet, &env, true, &b0).unwrap();
    // どちらも属性の width が勝ち、警告が 2 つ
    for node in [1u32, 2] {
        let w: Vec<_> = st.of(node).iter().filter(|s| prop(s.prop).unwrap().name == b"width").collect();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].origin, ORIGIN_ATTR);
    }
    assert_eq!(st.warnings.len(), 2);
    let out = run(&svg, "");
    assert_eq!(get(&out, "r", "width"), Some("10vw"));
}

/// `style` 属性の宣言だけは、`font-size`・`letter-spacing`・`word-spacing`・`width`・`height` の単位のない長さを受ける（規則と
/// `font` のまとめ・`transform-origin` では受けない。Chrome と同じ。M5 の単位 S）。
#[test]
fn style_attribute_takes_unitless_lengths() {
    let names = ["font-size", "letter-spacing", "word-spacing", "width", "height"];
    for name in names {
        let svg = format!("<svg {SVG}><rect id=\"r\" {name}=\"7\" style=\"{name}: 30\"/></svg>");
        assert_eq!(get(&run(&svg, ""), "r", name), Some("30"), "{name}");
        // 規則の 40 は壊れた値：style 属性が勝つ・なければ属性の値
        assert_eq!(get(&run(&svg, &format!("rect {{ {name}: 40 !important }}")), "r", name), Some("30"), "{name}");
        let svg = format!("<svg {SVG}><rect id=\"r\" {name}=\"7\"/></svg>");
        assert_eq!(get(&run(&svg, &format!("rect {{ {name}: 40 }}")), "r", name), Some("7"), "{name}");
    }
    let svg = format!("<svg {SVG}><rect id=\"r\" style=\"width: -5; font: 30 Arial; transform-origin: 5 5\"/></svg>");
    let out = run(&svg, "");
    assert_eq!((get(&out, "r", "width"), get(&out, "r", "font-size")), (None, None));
    assert_eq!(get(&out, "r", "transform-origin"), None);
}

/// use・symbol・入れ子の svg の width・height の属性は CSS のプロパティにしない（外側の svg・rect は読む）。規則と `style` 属性の値は、子が
/// `inherit` で受けるので、どの要素も持つ。`font` の長い値は宣言ごとに 1 度だけ分ける。
#[test]
fn geometry_width_height_and_font_once() {
    let svg = format!(
        "<svg {SVG} id=\"o\" width=\"10\"><use id=\"u\" width=\"10\"/><svg id=\"n\" width=\"30\"/><rect id=\"r\" width=\"5\"/></svg>"
    );
    let of = |css: &str| {
        let out = run(&svg, css);
        ["u", "n", "o", "r"].map(|id| get(&out, id, "width").map(String::from))
    };
    assert_eq!(of("use, svg, rect { width: 50px }"), [(); 4].map(|()| Some("50px".to_string())));
    assert_eq!(of(""), [None, None, Some("10".to_string()), Some("5".to_string())]);
    // 長い font の値を多くの要素に当てても、手間は要素の数に比例する
    let fams = vec!["a"; 2000].join(",");
    let svg = format!("<svg {SVG}>{}</svg>", "<text/>".repeat(2000));
    let input = svg.as_bytes();
    let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let counts = crate::xml::count(input, &Limits::DEFAULT, &b, Stage::Parse).unwrap();
    let doc = crate::xml::build(input, &counts, &Limits::DEFAULT, &b, Stage::Parse).unwrap();
    let mut sb = SheetBuilder::new(&b);
    let css = format!("text {{ font: 12px {fams} }}");
    sb.add(css.as_bytes(), None, 0).unwrap();
    let sheet = sb.finish().unwrap();
    let env = Env { color_scheme: ColorScheme::Light, size: None, font_size: 12.0 };
    let b3 = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    cascade(&doc, input, &sheet, &env, true, &b3).unwrap();
    assert!(b3.work() < 20_000_000, "{}", b3.work());
}

/// CSS の 3 回目のレビューの指摘（Chrome 157 と照らした形）。
#[test]
fn third_review_cascade_cases() {
    let svg =
        format!("<svg {SVG} xmlns:x=\"urn:x\"><rect id=\"t\"/><x:q id=\"q\" lang=\"fr\"><rect id=\"in\"/></x:q></svg>");
    // `@import` の層のあとの条件が偽なら、層は層の順に入らない（q は r より前にならない）
    let out = run(&svg, "@import url(x.css) layer(q) print; @layer r{#t{fill:red}} @layer q{#t{fill:blue}}");
    assert_eq!(get(&out, "t", "fill"), Some("blue"));
    let out =
        run(&svg, "@import url(x.css) layer(q) supports(foo: bar); @layer r{#t{fill:red}} @layer q{#t{fill:blue}}");
    assert_eq!(get(&out, "t", "fill"), Some("blue"));
    // 真の条件（宣言の形・条件の形）なら層の順に入る
    for cond in ["supports(fill: red)", "supports((fill: red) and (stroke: red)) screen", "all"] {
        let out = run(
            &svg,
            &format!("@import url(x.css) layer(q) {cond}; @layer r{{#t{{fill:red}}}} @layer q{{#t{{fill:blue}}}}"),
        );
        assert_eq!(get(&out, "t", "fill"), Some("red"), "{cond}");
    }
    // 壊れた `@supports` のあとの `@namespace` は読む（正しい規則に数えない）。正しい `@supports` のあとは読まない
    let out = run(&svg, "@supports foo {} @namespace x url(urn:x); x|q, #t{stroke:blue}");
    assert_eq!(get(&out, "t", "stroke"), Some("blue"));
    let out = run(&svg, "@supports (foo) {} @namespace x url(urn:x); x|q, #t{stroke:blue}");
    assert_eq!(get(&out, "t", "stroke"), None);
    for bad in ["foo", "(a) and (b) or (c)", "not (a) and (b)", "(a) (b)", "not", "(a) and"] {
        let out = run(&svg, &format!("@supports {bad} {{}} @namespace x url(urn:x); x|q, #t{{stroke:blue}}"));
        assert_eq!(get(&out, "t", "stroke"), Some("blue"), "{bad}");
    }
    // `@media` の `[…]` の中の `,` で次の問いを始めない
    let out = run(&svg, "@media [, screen, ] { #t { opacity: .5 } }");
    assert_eq!(get(&out, "t", "opacity"), None);
    // 名前空間のない lang は SVG の要素のもの（ほかの名前空間の要素の lang は受け継がない）
    let out = run(&svg, ":lang(fr) { opacity: .5 }");
    assert_eq!(get(&out, "in", "opacity"), None);
    // `:lang()` の文字列と並びは Chrome が捨てる（単位 3 の 11 回目のレビュー）
    let svg2 = format!("<svg {SVG}><rect id=\"e\" lang=\"en\"/></svg>");
    let out = run(&svg2, ":lang(\"xx,en\") { opacity: .5 } :lang(xx, en) { stroke: red } :lang(en) { fill: blue }");
    assert_eq!(get(&out, "e", "opacity"), None);
    assert_eq!(get(&out, "e", "stroke"), None);
    assert_eq!(get(&out, "e", "fill"), Some("blue"));
}

/// CSS の 4 回目のレビューの指摘（Chrome 157 と照らした形）。
#[test]
fn fourth_review_cascade_cases() {
    let svg = format!("<svg {SVG}><rect id=\"a\"/></svg>");
    // `@import` の層は url のすぐあとだけ（条件のあとの layer() は媒体の問いの一部で、層の順に入らない）
    for imp in ["@import url(x.css) supports(display:block) layer(foo);", "@import url(x.css) screen layer(foo);"] {
        let out =
            run(&svg, &format!("{imp}@layer bar, foo;@layer foo{{#a{{fill:green}}}}@layer bar{{#a{{fill:red}}}}"));
        assert_eq!(get(&out, "a", "fill"), Some("green"), "{imp}");
    }
    let out =
        run(&svg, "@import url(x.css) layer(foo);@layer bar, foo;@layer foo{#a{fill:green}}@layer bar{#a{fill:red}}");
    assert_eq!(get(&out, "a", "fill"), Some("red"));
    // 形の壊れた `@supports` の中の規則は窓を閉じない
    let out = run(
        &svg,
        "@supports (a) and (b) or (c) { #z{fill:red} } @namespace s url(http://www.w3.org/2000/svg); s|rect{fill:green}",
    );
    assert_eq!(get(&out, "a", "fill"), Some("green"));
    let out = run(
        &svg,
        "@supports not (a) and (b) { @layer q { #z{fill:red} } } @namespace s url(http://www.w3.org/2000/svg); s|rect{stroke:green}",
    );
    assert_eq!(get(&out, "a", "stroke"), Some("green"));
    // `::slotted()` のあとの木に沿う擬似要素は正しい（並びの #a に当たる）
    let out = run(&svg, "::slotted(*)::before, #a {opacity:.5} ::column::scroll-marker, #a {stroke-width:2}");
    assert_eq!(get(&out, "a", "opacity"), Some(".5"));
    assert_eq!(get(&out, "a", "stroke-width"), Some("2"));
    let out = run(&svg, "::slotted(*)::first-line, #a {opacity:.5}");
    assert_eq!(get(&out, "a", "opacity"), None);
}

/// `mask`・`-webkit-mask` のまとめは `mask-image` と `mask-mode` に分ける（書かなければ initial）。`-webkit-mask-image` は
/// `mask-image` の別名、`!important` の mask-mode は後のまとめに勝つ（Chrome と同じ。ADR-136）。
#[test]
fn mask_shorthand_expands() {
    let cases = [
        ("a", "mask: url(#m) alpha", "url(#m)", "alpha"),
        ("b", "mask-mode: alpha; -webkit-mask: url(#m)", "url(#m)", "initial"),
        ("c", "mask: url(#m); mask-mode: alpha", "url(#m)", "alpha"),
        ("d", "mask: url(#m) alpha; -webkit-mask-image: url(#n)", "url(#n)", "alpha"),
        ("e", "-webkit-mask-image: url(#n); mask: url(#m) 0 0 / 10px no-repeat", "url(#m)", "initial"),
        ("f", "mask: url(#m); mask-mode: alpha !important; mask: url(#m) luminance", "url(#m)", "alpha"),
        ("g", "mask: alpha", "initial", "alpha"),
        ("h", "mask: inherit", "inherit", "inherit"),
        ("i", "mask: url(#m), url(#n) alpha", "url(#m), url(#n) alpha", "initial"),
        ("j", "mask: url(#m) luminance; mask: url(#n) bogus", "url(#m)", "luminance"),
    ];
    let mut body = String::new();
    for (id, style, _, _) in cases {
        body.push_str(&format!("<rect id=\"{id}\" style=\"{style}\"/>"));
    }
    // 属性の mask もまとめの文法（mode は書かなければ initial。CSS の mask-mode が勝つ）
    body.push_str(
        "<rect id=\"k\" mask=\"url(#m) alpha\"/><rect id=\"l\" mask=\"url(#m) alpha\" style=\"mask-mode: luminance\"/>",
    );
    let out = run(&format!("<svg {SVG}>{body}</svg>"), "");
    for (id, style, image, mode) in cases {
        assert_eq!(get(&out, id, "mask-image"), Some(image), "{style}");
        assert_eq!(get(&out, id, "mask-mode"), Some(mode), "{style}");
        assert_eq!(get(&out, id, "mask"), None, "{style}");
    }
    assert_eq!((get(&out, "k", "mask-image"), get(&out, "k", "mask-mode")), (Some("url(#m)"), Some("alpha")));
    assert_eq!(get(&out, "l", "mask-mode"), Some("luminance"));
}

/// 描かない `text-shadow` は、宣言した要素ごとに 1 度だけ警告する（文字のない文書では、値を確かめるだけで警告しない）。
#[test]
fn text_shadow_is_ignored_with_a_warning() {
    let count = |body: &str| {
        let svg = format!("<svg {SVG} width=\"9\" height=\"9\">{body}</svg>");
        let d = crate::doc::parse(svg.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        d.report().warnings().filter(|w| w.kind == WarningKind::IgnoredProperty).count()
    };
    let on = "text-shadow:1px 1px red";
    assert_eq!(count(&format!("<text style=\"{on}\">a</text>")), 1);
    assert_eq!(count(&format!("<g style=\"{on}\"><text>a<tspan style=\"{on}\">b</tspan></text></g>")), 2);
    assert_eq!(count(&format!("<style>text{{{on}}}</style><text style=\"{on};outline:1px solid red\">a</text>")), 1);
    for body in [
        "<text style=\"text-shadow:none\">a</text>".to_string(),
        "<text style=\"text-shadow:initial\">a</text>".to_string(),
        format!("<text style=\"{on};text-shadow:none\">a</text>"),
        "<text style=\"text-shadow:1px\">a</text>".to_string(),
        "<text text-shadow=\"1px 1px\">a</text>".to_string(),
        format!("<g style=\"{on}\"><rect width=\"5\" height=\"5\"/></g>"),
    ] {
        assert_eq!(count(&body), 0, "{body}");
    }
}

/// 文字の名前の別名（Chrome が同じプロパティとして読むもの。属性の名前では引かない）。
#[test]
fn text_names_have_aliases() {
    let get = |style: &str, name: &str| {
        let svg = format!("<svg {SVG}><text id=\"a\" style=\"{style}\">x</text></svg>");
        get(&run(&svg, ""), "a", name).map(str::to_string)
    };
    let smcp = "'smcp'";
    assert_eq!(get(&format!("-webkit-font-feature-settings:{smcp}"), "font-feature-settings").as_deref(), Some(smcp));
    let last = format!("font-feature-settings:'kern';-webkit-font-feature-settings:{smcp}");
    assert_eq!(get(&last, "font-feature-settings").as_deref(), Some(smcp));
    assert_eq!(get("-epub-text-transform:uppercase", "text-transform").as_deref(), Some("uppercase"));
    assert_eq!(get("-webkit-text-decoration:underline", "text-decoration-line"), None);
}

/// 値の分からない `@supports` の中の論理の大きさも、分からない宣言として数える（縦書きの勝ちに写したあとも）。
#[test]
fn unsure_logical_sizes_are_counted() {
    let with = |decl: &str, own: &str| {
        let svg = format!(
            "<svg {SVG} width=\"9\" height=\"9\"><style>@supports (width: calc(1px + 1%)) {{ rect {{ {decl} }} }}</style>\
             <rect style=\"{own}\"/></svg>"
        );
        let d = crate::doc::parse(svg.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        d.styles().unsure != NONE
    };
    let unsure = |decl: &str| with(decl, "");
    assert!(unsure("fill: red") && unsure("inline-size: 5px") && unsure("block-size: 5px"));
    // 横書きの組で負けた物理の名前も、縦書きの組で勝つ
    assert!(with("width: 5px", "inline-size:3px") && !with("width: 5px", "inline-size:3px;width:3px;block-size:3px"));
}

/// 値の分からない条件の中の、`use`・`symbol`・入れ子の `svg` の大きさは、`inherit` で受ける要素があるときだけ分からない。
#[test]
fn unsure_nested_sizes_need_an_heir() {
    let with = |name: &str, own: &str| {
        let svg = format!(
            "<svg {SVG} width=\"9\" height=\"9\"><style>@supports (width: calc(1px + 1%)) {{ .n {{ width: 5px }} }}\
             </style><{name} class=\"n\"/><g class=\"n\"/><rect style=\"{own}\"/></svg>"
        )
        .replace("<g class=\"n\"/>", if name == "g" { "<g class=\"n\"/>" } else { "" });
        let d = crate::doc::parse(svg.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        d.styles().unsure != NONE
    };
    for name in ["use", "symbol", "svg"] {
        assert!(!with(name, "fill:red") && !with(name, "fill:inherit") && with(name, "width:inherit"), "{name}");
    }
    assert!(with("g", "fill:red"));
}
