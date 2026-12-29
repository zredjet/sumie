//! 文字を木に入れる段の試験（書体は `tests/fonts/resvg/`）。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::panic,
    clippy::arithmetic_side_effects
)]

use std::sync::Arc;

use crate::budget::{Budget, CANCEL_INTERVAL, Estimate};
use crate::cancel::Never;
use crate::doc::Watch;
use crate::error::{Error, Feature, Later, Resource, Stage};
use crate::geom::Rect;
use crate::report::WarningKind;
use crate::style::{ParseOptions, StyleDefaults};
use crate::text::GlyphItem;
use crate::tree::{HAS_FILL, HAS_STROKE, OP_FILTER_BEGIN, OP_PAINT, OP_POP, OP_PUSH, PathNode, SHAPE_GLYPHS, Tree};
use crate::{FontKey, FontLimits, FontSet, FontSource, Limits, Resources};

/// Noto Sans（1 em は 1000。上 1069・下 293）など。
fn fonts(names: &[&str]) -> FontSet {
    fonts_and(names, &[])
}

/// 置いてある書体（`tests/fonts/resvg/` の名前か、`../made/` からの名前）と、組み立てた書体。
fn fonts_and(names: &[&str], made: &[Vec<u8>]) -> FontSet {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/");
    let files = names.iter().map(|n| std::fs::read(format!("{dir}{n}.ttf")).unwrap()).chain(made.iter().cloned());
    let sources: Vec<FontSource> =
        (0u8..).zip(files).map(|(k, data)| FontSource { key: FontKey([k; 32]), data: Arc::new(data) }).collect();
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap()
}

fn noto() -> FontSet {
    fonts(&["NotoSans-Regular"])
}

const STYLE: StyleDefaults<'static> =
    StyleDefaults { font_family: "Noto Sans", font_size: 10.0, ..StyleDefaults::USVG };

fn svg(body: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\">{body}</svg>")
}

/// 木を作る。見積もりを上限にしても作れて、同じ木になること・払い方と確保の数え方・見積もりのゆとりを確かめる。
fn build_with(set: &FontSet, src: &str) -> Result<Tree, Error> {
    build_styled(set, STYLE, src)
}

fn build_styled(set: &FontSet, style: StyleDefaults<'_>, src: &str) -> Result<Tree, Error> {
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style, ..ParseOptions::DEFAULT }, &Never)?;
    let res = Resources::with_fonts(set);
    let mut w = Watch::default();
    let t = d.build_watch(&res, &Never, &mut w);
    let mut ew = Watch::default();
    let e = d.estimate_build_watch(&res, &Never, &mut ew);
    assert!(ew.max_spend < CANCEL_INTERVAL && !ew.over_released, "{src}");
    let t = t?;
    assert!(w.max_spend < CANCEL_INTERVAL && !w.over_released, "{src}");
    let e = e?;
    assert!(w.work <= e.work, "手間 {} > 見積もり {}: {src}", w.work, e.work);
    assert!(w.peak <= e.peak_bytes, "確保 {} > 見積もり {}: {src}", w.peak, e.peak_bytes);
    assert!(t.held_bytes() <= e.result_bytes, "持つ量 {} > 見積もり {}: {src}", t.held_bytes(), e.result_bytes);
    let again = d.build(&res, &Never)?;
    assert_eq!(again.nodes.as_slice(), t.nodes.as_slice());
    assert!(again.text.same_tables(&t.text));
    assert_eq!(again.report().fonts(), t.report().fonts());
    assert_eq!(again.report().missing_chars(), t.report().missing_chars());
    assert!(again.report().warnings().eq(t.report().warnings()));
    Ok(t)
}

fn tree(body: &str) -> Tree {
    build_with(&noto(), &svg(body)).unwrap()
}

/// 文字の節。
fn texts(t: &Tree) -> Vec<PathNode> {
    t.nodes.as_slice().iter().filter(|n| n.shape == SHAPE_GLYPHS).copied().collect()
}

fn glyphs(t: &Tree, n: &PathNode) -> Vec<GlyphItem> {
    t.glyph_run(n).unwrap().glyphs.to_vec()
}

/// 送りは画面の 1/64 px に丸める（並べ方の決め）ので、字ごとにその分までずれる。
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0 / 32.0
}

fn later(body: &str) -> Later {
    later_of(&svg(body))
}

fn later_of(src: &str) -> Later {
    match build_with(&noto(), src) {
        Err(Error::Unsupported(u)) => match u.feature {
            Feature::NotYet(l) => l,
            f => panic!("{f:?}"),
        },
        r => panic!("{:?}", r.map(|t| t.nodes.len())),
    }
}

/// 同じ要素の直の字の続きごとに節 1 つ。塗りと線は、その要素の値。
#[test]
fn one_node_per_run_of_an_element() {
    let t = tree("<text x='5' y='20' fill='red'>ab<tspan fill='none' stroke='blue' stroke-width='2'>c</tspan>d</text>");
    let n = texts(&t);
    assert_eq!(n.iter().map(|n| glyphs(&t, n).len()).collect::<Vec<_>>(), [2, 1, 1]);
    assert_eq!(n[0].fill, [255.0, 0.0, 0.0, 1.0]);
    assert_eq!(
        n.iter().map(|n| n.flags & (HAS_FILL | HAS_STROKE)).collect::<Vec<_>>(),
        [HAS_FILL, HAS_STROKE, HAS_FILL]
    );
    assert_eq!((n[1].stroke, n[1].stroke_width), ([0.0, 0.0, 255.0, 1.0], 2.0));
    // 字形の位置は送りの和（Noto Sans の a は 561、b は 615）
    let (a, b) = (glyphs(&t, &n[0]), glyphs(&t, &n[1]));
    assert!(near(a[0].x, 5.0) && near(a[0].y, 20.0) && near(a[1].x, 10.61) && near(b[0].x, 16.76), "{a:?} {b:?}");
    // 節の箱は、字の形の箱
    assert!(n[0].bounds.x0 > 5.0 && n[0].bounds.x1 < 16.76 && n[0].bounds.y1 > 20.0 && n[0].bounds.y0 > 10.0);
}

/// 字の原点は、かけらの箱の左上（基準線の、字の上の端の高さだけ上）を画面の 1/64 px に切り捨てた所。0 の側へ切るので、箱が 0 より左・上なら
/// 右・下へ動く。`rotate` と `textLength` は、切った分を回し、伸ばす。値は Chrome で測ったもの。
#[test]
fn pieces_start_on_the_grid_of_the_screen() {
    let q = 1.0 / 64.0;
    let first = |body: &str| {
        let t = tree(body);
        let g = glyphs(&t, &texts(&t)[0]);
        [g[0].x, g[0].y, g.last().unwrap().x]
    };
    let at = |attrs: &str| first(&format!("<text {attrs}>ab</text>"));
    // Noto Sans の 10 px の字の上の端は、基準線の 11 px 上（10.69 の四捨五入）
    let cases = [
        ("x='5.03' y='20.03'", [5.0 + q, 20.0 + q]),
        ("x='-5.03' y='20'", [-5.0 - q, 20.0]),
        ("x='5' y='11.03'", [5.0, 11.0 + q]),
        ("x='5' y='10.99'", [5.0, 11.0]),
        ("x='5' y='3.01'", [5.0, 3.0 + q]),
        ("x='5' y='-3.03'", [5.0, -3.0 - q]),
        // 1/64 px の倍数は動かない
        ("x='5.25' y='20.5'", [5.25, 20.5]),
        // 90° 回した字：切った分（左へ・上へ 0.03 − 1/64）も回る（右へ・上へ）
        ("x='5.03' y='20.03' rotate='90'", [5.06 - q, 20.0 + q]),
        // 2 倍に伸ばした字は、切った分も 2 倍
        ("x='5.03' y='20' textLength='23.5' lengthAdjust='spacingAndGlyphs'", [5.03 - 2.0 * (0.03 - q), 20.0]),
    ];
    for (attrs, to) in cases {
        let got = at(attrs);
        assert!((got[0] - to[0]).abs() < 1e-4 && (got[1] - to[1]).abs() < 1e-4, "{attrs}：{got:?}");
    }
    // 続く字は、切る前の送りのまま続く
    let [x, _, second] = at("x='5.03' y='20'");
    assert!((second - x - 5.61).abs() < 1e-3, "{second}");
    // 倍率のある字は、画面の px で切る（8.048 → 8.046875）
    let [x, ..] = first("<g transform='scale(1.6)'><text x='5.03' y='20'>a</text></g>");
    assert!((x * 1.6 - 8.046_875).abs() < 1e-6, "{x}");
    // 基準の箱は動かない
    let b = boxes(&svg("<text x='5.03' y='20.03'>ab</text>"))[0];
    assert!((b.x0 - 5.03).abs() < 1e-9 && (b.y0 - 9.03).abs() < 1e-9, "{b:?}");
    // 32 ビットの整数に入らない所は動かず、巨大な数でも有限のまま
    let [x, ..] = first("<g transform='translate(-40000000 0)'><text x='40000010.3' y='20'>a</text></g>");
    assert!((x - 40_000_010.3).abs() < 1e-6, "{x}");
    assert!(at("x='-3e38' y='3e38'").iter().all(|v| v.is_finite()));
}

/// 空白だけの字・隠した字・塗りも線もない字・大きさ 0 の字は、節にならない。位置は進む。
#[test]
fn unseen_letters_make_no_node() {
    let t = tree(
        "<text x='0' y='20'><tspan> </tspan>a<tspan visibility='hidden'>b</tspan><tspan fill='none'>b</tspan>\
         <tspan font-size='0'>b</tspan>c</text>",
    );
    let n = texts(&t);
    assert_eq!(n.len(), 2);
    assert!(near(glyphs(&t, &n[1])[0].x, 5.61 + 6.15 * 2.0));
    for body in ["<text/>", "<text> </text>", "<text visibility='hidden'>a</text>", "<text font-size='0'>a</text>"] {
        assert_eq!(tree(body).nodes.len(), 0, "{body}");
    }
}

/// 文字の中の要素の効果は、text の中の群になる。効果のない要素は群を作らず、text の群には畳まれる。
#[test]
fn inner_effects_open_groups() {
    let groups = |body: &str| {
        let t = tree(body);
        let mark = |kind| match kind {
            OP_PUSH => '(',
            OP_POP => ')',
            OP_PAINT => 'n',
            _ => '?',
        };
        t.ops.as_slice().iter().map(|o| mark(o.kind)).collect::<String>()
    };
    for (body, want) in [
        ("<text>a<tspan>b</tspan></text>", "nn"),
        ("<text>a<tspan opacity='.5'>b<tspan fill='red'>c</tspan></tspan>d</text>", "n(nn)n"),
        ("<text>a<tspan opacity='.5'><tspan opacity='.5'>b<tspan>b</tspan></tspan>c</tspan>d</text>", "n((nn)n)n"),
        ("<text opacity='.5'>a<tspan opacity='.5'>b<tspan fill='red'>c</tspan></tspan></text>", "(n(nn))"),
        // 要素を閉じてすぐ別の要素を開く・字のない要素は開かない
        (
            "<text><tspan opacity='.5'>a<tspan>b</tspan></tspan><tspan opacity='.5'>c<tspan>d</tspan></tspan></text>",
            "(nn)(nn)",
        ),
        ("<text><tspan opacity='.5'/>a</text>", "n"),
        ("<text><a opacity='.5'>a<tspan>b</tspan></a></text>", "(nn)"),
        // 箱のない要素（`display: contents`）は、外の効果を受け継がず、自分の群も作らない
        ("<text opacity='.5'>a<tspan display='contents'>b</tspan></text>", "(nn)"),
        ("<text>a<tspan opacity='.5'>c<tspan display='contents'>b</tspan></tspan></text>", "n(nn)"),
        ("<text>a<tspan display='contents' opacity='.5'>b</tspan></text>", "nn"),
    ] {
        assert_eq!(groups(body), want, "{body}");
    }
}

/// 箱を基準にする塗り・効果は、tspan でも text 全体の箱を使う。
#[test]
fn the_box_is_of_the_whole_text() {
    let grad = "<linearGradient id='g'><stop stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient>";
    // 送り 5.61 + 6.15 + 4.80（c）、高さは上 round(10.69) = 11、下 round(2.93) = 3
    let t = tree(&format!("{grad}<text x='10' y='50' fill='url(#g)'>a<tspan fill='url(#g)'>bc</tspan></text>"));
    let n = texts(&t);
    assert_eq!(n.len(), 2);
    let paints = t.paints.as_slice();
    assert_eq!(paints.len(), 2);
    for p in paints {
        let m = p.to_node;
        let r = Rect { x0: m.e, y0: m.f, x1: m.e + m.a, y1: m.f + m.d };
        assert!(near(r.x0, 10.0) && near(r.y0, 39.0) && near(r.x1, 26.56) && near(r.y1, 53.0), "{r:?}");
    }
    // 型の原点と大きさ（大きさは 2 倍にして持つ）
    let tile = "<pattern id='g' width='.5' height='.5'><rect width='3' height='3'/></pattern>";
    let t = tree(&format!("{tile}<text x='10' y='50' fill='url(#g)'>a<tspan fill='url(#g)'>bc</tspan></text>"));
    let paints = t.paints.as_slice();
    assert_eq!(paints.len(), 2);
    for p in paints {
        assert!(near(p.to_node.e, 10.0) && near(p.to_node.f, 39.0) && near(p.tile[0], 8.28), "{p:?}");
        assert_eq!(p.tile[1], 7.0);
    }
}

/// `use` の写しは、組んだ字形と輪郭を分け合う。塗りは写しごと。
#[test]
fn copies_share_glyphs() {
    let t =
        tree("<defs><text id='t'>ab</text></defs><use href='#t'/><use href='#t' x='20' fill='red'/><text>ba</text>");
    let n = texts(&t);
    assert_eq!(n.len(), 3);
    assert_eq!((n[0].verbs, n[0].coords), (n[1].verbs, n[1].coords));
    assert!(n[1].transform.e == 20.0 && n[1].fill == [255.0, 0.0, 0.0, 1.0]);
    assert_eq!(t.text.glyphs.len(), 4);
    assert_eq!(t.text.outlines.len(), 2);
    assert_eq!(t.text.linears.len(), 1);
}

/// 型紙の中の文字：使わないものは断らない。clipPath の中の文字は形だけ。
#[test]
fn text_in_templates() {
    let t = tree(
        "<clipPath id='c'><text fill='none' y='20'>a</text></clipPath><rect width='50' height='50' clip-path='url(#c)'/>",
    );
    // 使いごとに、型紙の節の写しが後ろに 1 つ付く
    let n = texts(&t);
    assert_eq!(n.len(), 2);
    assert!(n.iter().all(|n| n.flags & (HAS_FILL | HAS_STROKE) == HAS_FILL && n.verbs == [0, 1]));
    let vertical = "<text style='writing-mode:sideways-lr'>a</text>";
    assert_eq!(later(vertical), Later::VerticalText);
    let unused = format!("<mask id='m'>{vertical}</mask><rect width='9' height='9'/>");
    assert_eq!(tree(&unused).nodes.as_slice().iter().filter(|n| n.shape == SHAPE_GLYPHS).count(), 0);
    let used = format!("<mask id='m'>{vertical}</mask><rect width='9' height='9' mask='url(#m)'/>");
    assert_eq!(later(&used), Later::VerticalText);
}

/// まだ描かない形は、文字の中の要素でも図形と同じに断る。clipPath の中の見えない要素の clip-path は、使わないので断らない。
#[test]
fn unfinished_shapes_are_refused_inside_text() {
    let inner = |style: &str| format!("<text y='9'>a<tspan style='{style}'>b</tspan></text>");
    let clip = "<clipPath id='c'><rect width='5' height='5'/></clipPath>";
    assert_eq!(later(&inner("mask-image:linear-gradient(red,blue)")), Later::Mask);
    let two = "clip-path:url(#c);-webkit-clip-path:none";
    let shape = |style: &str| format!("<rect width='9' height='9' style='{style}'/>");
    assert_eq!(later(&format!("{clip}{}", shape(two))), Later::Clip);
    assert_eq!(later(&format!("{clip}{}", inner(two))), Later::Clip);
    let in_clip = |more: &str| {
        let text = format!("<text y='9'>a<tspan {more} style='clip-path:path(\"M0 0\")'>b</tspan></text>");
        format!("<clipPath id='d'>{text}</clipPath><rect width='9' height='9' clip-path='url(#d)'/>")
    };
    assert_eq!(later(&in_clip("")), Later::Clip);
    tree(&in_clip("visibility='hidden'"));
    // 塗りに付いた、まだ描かない印は、文字の節にも残る
    let grad = "<linearGradient id='g'><stop stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient>";
    for body in ["<text y='9' fill='url(#g)'>a</text>", "<rect width='9' height='9' fill='url(#g)'/>"] {
        let mask = format!("<mask id='m' style='color-interpolation:linearRGB'>{body}</mask>");
        assert_eq!(later(&format!("{grad}{mask}<rect width='9' height='9' mask='url(#m)'/>")), Later::Gradient);
    }
    // 表示の領域の決まらない文書の、解けない位置
    let src = "<svg xmlns='http://www.w3.org/2000/svg'><text x='10vw' y='5'>a</text></svg>";
    assert_eq!(later_of(src), Later::TransformBox);
}

/// 節の値：破線の単位（根の `rem`・表示の領域）と、marker の中の `context-fill`・`context-stroke` の不透明度と印。
#[test]
fn nodes_keep_the_values_of_the_line_and_the_marker() {
    let sized = |attrs: &str, text: &str| {
        let src = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='100' height='50' {attrs}><text y='9' {text}>a</text></svg>"
        );
        texts(&build_with(&noto(), &src).unwrap())[0]
    };
    let dashed = "font-size='8' stroke='red' stroke-dasharray='10%' style='stroke-dashoffset:1rem'";
    let n = sized("font-size='30'", dashed);
    assert_eq!((n.dash_offset, n.viewport), (30.0, [100.0, 50.0]));
    let t = tree(
        "<marker id='m' markerWidth='9' markerHeight='9'>\
         <text y='5' fill='context-fill' stroke='context-stroke' fill-opacity='.5'>a</text></marker>\
         <path d='M0 0H9' marker-start='url(#m)' stroke='red'/>",
    );
    let n = texts(&t);
    assert!(!n.is_empty() && n.iter().all(|n| n.ctx_opacity == [0.5, 1.0]));
    assert_eq!(t.templates.as_slice().iter().map(|t| t.ctx).collect::<Vec<_>>(), [3]);
}

/// 文書の `text` ごとの外接矩形（たどる順）。
fn boxes(src: &str) -> Vec<Rect> {
    boxes_with(&noto(), src)
}

fn boxes_with(set: &FontSet, src: &str) -> Vec<Rect> {
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never).unwrap();
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = Vec::new();
    d.each_text_box(set, &budget, &mut |_, [b, _]| out.push(b)).unwrap();
    out
}

/// 型紙の中の文字の倍率は、型紙を置いた場所で決まる（使う側の変形・描かない入れ物の変形・型紙自身の変形は数えない）。倍率は箱の高さに出る：
/// 高さは画面の px で丸めるので、1 なら 11 + 3、0.3 なら (3 + 1) ÷ 0.3。
#[test]
fn letters_in_templates_are_sized_where_the_template_stands() {
    const T: &str = "<text x='9' y='50'>a</text>";
    let clip = |a: &str| format!("<clipPath id='p'{a}>{T}</clipPath>");
    let rect = "<rect width='90' height='90' clip-path='url(#p)'/>";
    let marker =
        |a: &str| format!("<marker id='p'{a}>{T}</marker><path d='M0 0H50' stroke-width='7' marker-start='url(#p)'/>");
    let image = "<filter id='f'><feImage href='#p'/></filter><rect width='90' height='90' filter='url(#f)'/>";
    let (one, three) = (14.0, 4.0 / 0.3);
    for (body, height) in [
        (clip("") + rect, one),
        (clip(" transform='scale(.3)'") + rect, one),
        (format!("{}<g transform='scale(.3)'>{rect}</g>", clip("")), one),
        (format!("<g transform='scale(.3)'>{}</g>{rect}", clip("")), three),
        (format!("<g transform='scale(.3)'><defs>{}</defs></g>{rect}", clip("")), three),
        (format!("<defs transform='scale(.3)'>{}</defs>{rect}", clip("")), one),
        (format!("<defs><a transform='scale(.3)'>{}</a></defs>{rect}", clip("")), three),
        (format!("<g display='none' transform='scale(.3)'>{}</g>{rect}", clip("")), one),
        (format!("<symbol viewBox='0 0 1000 1000'>{}</symbol>{rect}", clip("")), one),
        (format!("<svg width='30' height='30' viewBox='0 0 100 100'>{}</svg>{rect}", clip("")), three),
        (
            format!("<marker markerWidth='30' markerHeight='40' viewBox='0 0 100 100'>{}</marker>{rect}", clip("")),
            three,
        ),
        (format!("<mask id='m'><g transform='scale(.3)'>{}</g></mask><g mask='url(#m)'>{rect}</g>", clip("")), three),
        (marker(""), one),
        (marker(" viewBox='0 0 10 10'"), three),
        (marker(" transform='scale(.3)'"), one),
        (marker(" markerWidth='0' viewBox='0 0 10 10' overflow='visible'"), one),
        (
            format!(
                "<pattern id='p' width='1' height='1' viewBox='0 0 9 9' patternTransform='scale(.3)'>{T}</pattern><rect width='90' height='90' fill='url(#p)'/>"
            ),
            one,
        ),
        (format!("<g transform='scale(.3)'><g id='p' transform='scale(1)'>{T}</g></g>{image}"), three),
        (format!("<g transform='scale(.5)'><g id='p' transform='scale(.6)'>{T}</g></g>{image}"), three),
    ] {
        let got = boxes(&svg(&body));
        assert!(!got.is_empty() && got.iter().all(|b| (b.y1 - b.y0 - height).abs() < 1e-5), "{body}：{got:?}");
        build_with(&noto(), &svg(&body)).unwrap();
    }
}

/// 回した字は、送りの箱と字の形を足した箱を回す（合成の斜体の字は、送りの箱より右へ出る）。
#[test]
fn a_turned_letter_turns_its_whole_box() {
    let one = |a: &str| boxes(&svg(&format!("<text font-size='50' font-style='italic'{a}>l</text>")))[0];
    let (flat, turned) = (one(""), one(" rotate='90'"));
    assert!(flat.x1 > 13.0, "送りの箱より広い：{flat:?}");
    let want = Rect { x0: -flat.y1, y0: flat.x0, x1: -flat.y0, y1: flat.x1 };
    let off = [turned.x0 - want.x0, turned.y0 - want.y0, turned.x1 - want.x1, turned.y1 - want.y1];
    assert!(off.iter().all(|d| d.abs() < 1e-9), "{turned:?} {want:?}");
    // 横の伸びは、回す前の箱に掛かる（描く字は、回してから伸びる）
    let wide = one(" rotate='90' textLength='26' lengthAdjust='spacingAndGlyphs'");
    assert!((wide.x1 - turned.x1).abs() < 1e-9 && wide.y1 > flat.x1 * 1.9, "{wide:?}");
}

/// 幅のない字（ソフトハイフン）は、回して幅が出るときだけ箱に入る。
#[test]
fn a_letter_without_width_has_an_area_only_when_turned() {
    let one = |a: &str| boxes(&svg(&format!("<text x='20' y='40'{a}>i&#xad;</text>")))[0];
    let alone = |a: &str| boxes(&svg(&format!("<text x='20' y='40'{a}>i</text>")))[0];
    assert_eq!(one(""), alone(""));
    assert_eq!(one(" rotate='0 90'"), alone(""));
    let turned = one(" rotate='0 45'");
    // 高さは上 11・下 3。右端は、字の送りの終わりから上の角 11 ÷ √2
    assert!(turned.x1 > alone("").x1 + 7.0 && turned.y1 > 42.0, "{turned:?}");
}

/// 原点から遠い小さい字にも箱がある（測地の座標など。Chrome も 500002.031〜500002.298 × 4649776.000〜4649776.533）。
#[test]
fn small_letters_far_from_the_origin_have_boxes() {
    let src = "<svg xmlns='http://www.w3.org/2000/svg' width='600' height='600' viewBox='500000 4649770 10 10'>\
               <text x='500002' y='4649776' font-size='0.2'>a</text></svg>";
    let b = boxes(src)[0];
    assert!(b.x0 < 500_002.01 && b.x1 > 500_002.1 && b.y0 < 4_649_775.9 && b.y1 > 4_649_776.0, "{b:?}");
}

/// 輪になる filter は、文字の中の要素でも図形と同じに切る（輪のまま平らにする段へ渡さない）。`use` の中で受け継いだ値も同じ。
#[test]
fn filter_loops_through_letters_are_cut() {
    let count = |body: &str| {
        tree(&format!("<filter id='f'><feImage href='#t'/></filter><filter id='k'><feFlood/></filter>{body}"))
            .ops
            .as_slice()
            .iter()
            .filter(|o| o.kind == OP_FILTER_BEGIN)
            .count()
    };
    for (letters, shapes) in [
        ("<text id='t'>a<tspan F>b</tspan></text>", "<g id='t'><g F><rect width='9' height='9'/></g></g>"),
        (
            "<g id='t'><use href='#x' F/></g><defs><text id='x'>a<tspan filter='inherit'>b</tspan></text></defs>",
            "<g id='t'><use href='#x' F/></g><defs><g id='x'><g filter='inherit'><rect width='9' height='9'/></g></g></defs>",
        ),
    ] {
        for f in ["url(#f)", "url(#k)"] {
            let with = |body: &str| count(&body.replace(" F", &format!(" filter='{f}'")));
            assert_eq!(with(letters), with(shapes), "{f} {letters}");
        }
        assert_eq!(count(&letters.replace(" F", " filter='url(#f)'")), 0, "{letters}");
    }
}

/// 箱の高さは、TrueType の書体では 1 em の 16.16 の固定小数に丸めてから大きさを掛け、画面の px で四捨五入する。CFF の書体では丸めない：
/// ちょうど .5 になる所の向きが決まる（Chrome と同じ。Noto Sans は上 1.069・下 0.293、CFF の試験の書体は上 1・下 0.2）。
#[test]
fn box_heights_round_from_the_fixed_point_of_the_em() {
    let b = boxes(&svg("<text y='600' font-size='500'>a</text>"))[0];
    assert_eq!((b.y0, b.y1), (600.0 - 535.0, 600.0 + 146.0));
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/CFF-and-SBIX.otf")).unwrap();
    let source = FontSource { key: FontKey([9; 32]), data: Arc::new(data) };
    let cff = FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap();
    let b = boxes_with(&cff, &svg("<text y='600' font-size='62.5' font-family='CFF Outlines and SBIX'>A</text>"))[0];
    assert_eq!((b.y0, b.y1), (600.0 - 63.0, 600.0 + 13.0));
}

/// 文字の中の要素の mix-blend-mode は、外の群を隔てる印にならない（外の群は背景と混ざる）。図形の混ぜ方と、文字の `text` 自身の混ぜ方は隔てる。
#[test]
fn blending_inside_text_does_not_isolate_the_outside() {
    let groups = |body: &str| {
        let t = tree(body);
        (t.ops.as_slice().iter().filter(|o| o.kind == crate::tree::OP_PUSH).count(), t.root_blend)
    };
    let (iso, mix) = ("style='isolation:isolate'", "style='mix-blend-mode:multiply'");
    for (body, want) in [
        (format!("<g {iso}><text>a<tspan {mix}>b</tspan></text></g>"), 1),
        (format!("<text {iso}>a<tspan {mix}>b</tspan></text>"), 1),
        (format!("<text>a<tspan {iso}>c<tspan {mix}>b</tspan></tspan></text>"), 1),
        (format!("<text>a<a {mix}>b</a></text>"), 1),
        (format!("<text opacity='.5'>a<tspan {mix}>b</tspan></text>"), 2),
    ] {
        assert_eq!(groups(&body), (want, false), "{body}");
    }
    for (body, want) in [
        (format!("<g {iso}><text>a<tspan {mix}>b</tspan></text><rect width='9' height='9' {mix}/></g>"), 3),
        (format!("<g {iso}><text {mix}>a</text></g>"), 2),
    ] {
        assert_eq!(groups(&body).0, want, "{body}");
    }
    assert!(groups(&format!("<text {mix}>a</text>")).1);
    // 引けない mask と filter の群は、文字の中の要素の混ぜ方でも隔てる（引けない clip-path は隔てない。間の clip-path だけの群は通し、層に
    // なる群で止まる）
    let ok = "<clipPath id='ok'><rect width='9' height='9'/></clipPath>";
    for (dead, want) in [("mask='url(#no)'", 1), ("filter='url(#no)'", 1), ("clip-path='url(#no)'", 0)] {
        for (body, inner) in [
            (format!("<g {dead}><text>a<tspan {mix}>b</tspan></text></g>"), 1),
            (format!("<text {dead}>a<tspan {mix}>b</tspan></text>"), 1),
            (format!("<text>a<tspan {dead}>c<tspan {mix}>b</tspan></tspan></text>"), 1),
            (format!("{ok}<g {dead}><g clip-path='url(#ok)'><text>a<tspan {mix}>b</tspan></text></g></g>"), 1),
        ] {
            assert_eq!(groups(&body), (want + inner, false), "{body}");
        }
        let held = format!("<g {dead}><g opacity='.5'><text>a<tspan {mix}>b</tspan></text></g></g>");
        assert_eq!(groups(&held), (2, false), "{held}");
        let plain = format!("<g {dead}><text>a<tspan>b</tspan></text></g>");
        assert_eq!(groups(&plain), (0, false), "{plain}");
    }
}

/// clipPath の中の見えない `text` は、中の見える要素も切り抜きに入らない（mask では入る）。
#[test]
fn hidden_text_in_a_clip_path_holds_nothing() {
    let letters = |tag: &str, outer: &str, inner: &str| {
        let t = tree(&format!(
            "<{tag} id='c'><text y='9' visibility='{outer}'>A<tspan visibility='{inner}'>ip</tspan></text></{tag}>\
             <rect width='9' height='9' {}='url(#c)'/>",
            if tag == "mask" { "mask" } else { "clip-path" }
        ));
        texts(&t).iter().map(|n| glyphs(&t, n).len()).sum::<usize>()
    };
    for (tag, outer, inner, want) in [
        ("clipPath", "hidden", "visible", 0),
        ("clipPath", "collapse", "visible", 0),
        ("clipPath", "visible", "hidden", 1),
        ("clipPath", "visible", "visible", 3),
        ("mask", "hidden", "visible", 2),
    ] {
        // 節は、型紙のものと写しの 2 つずつ
        assert_eq!(letters(tag, outer, inner), want * 2, "{tag} {outer} {inner}");
    }
}

/// 型紙の写しで、掛けた変形が有限でなくなった節は木に入らない。
#[test]
fn copies_that_overflow_are_dropped() {
    for body in
        ["<rect transform='translate(1e300)' width='1' height='1'/>", "<text transform='translate(1e300)'>a</text>"]
    {
        let t = tree(&format!(
            "<mask id='m' maskContentUnits='objectBoundingBox'>{body}<rect width='.5' height='.5'/></mask>\
             <rect width='1e20' height='9' mask='url(#m)'/>"
        ));
        let bad = |n: &&PathNode| {
            !n.transform.finite() || !(n.bounds.is_empty() || n.bounds.x0.is_finite() && n.bounds.x1.is_finite())
        };
        assert_eq!(t.nodes.as_slice().iter().filter(bad).count(), 0, "{body}");
    }
}

/// 画面の単位の線は、画面への倍率 1 つで割った太さ・破線・位相のふつうの線になる。`text` の値は、中の要素の字には効かない。
#[test]
fn non_scaling_strokes_are_divided_by_the_scale() {
    let t = tree(
        "<g transform='scale(6 2)' stroke='red' stroke-width='3' stroke-dasharray='6 3' stroke-dashoffset='1'>\
         <text y='20' vector-effect='non-scaling-stroke'>a<tspan>b</tspan></text></g>",
    );
    let s = 20f64.sqrt();
    let n = texts(&t);
    let dash = |n: &PathNode| t.dash_list(n).iter().map(|&l| t.dash_value(n, l).unwrap()).collect::<Vec<_>>();
    assert_eq!((n[0].stroke_width, n[0].dash_offset, dash(&n[0])), (3.0 / s, 1.0 / s, vec![6.0 / s, 3.0 / s]));
    assert_eq!((n[1].stroke_width, n[1].dash_offset, dash(&n[1])), (3.0, 1.0, vec![6.0, 3.0]));
    assert!(n.iter().all(|n| n.flags & crate::tree::NON_SCALING == 0));
    // `geometricPrecision` の字は割らない（字の直の要素の値で決まる。ほかの値は割る）
    let t = tree(
        "<g transform='scale(2)' stroke='red' stroke-width='3' text-rendering='geometricPrecision'>\
         <text y='20' vector-effect='non-scaling-stroke'>a<tspan text-rendering='optimizeLegibility' \
         vector-effect='non-scaling-stroke'>b</tspan><tspan text-rendering='auto' vector-effect='non-scaling-stroke'>c\
         </tspan></text></g>",
    );
    assert_eq!(texts(&t).iter().map(|n| n.stroke_width).collect::<Vec<_>>(), [3.0, 1.5, 1.5]);
    // 倍率の使えない変形では、割らない
    let flat = tree("<g transform='scale(0)'><text stroke='red' vector-effect='non-scaling-stroke'>a</text></g>");
    assert!(texts(&flat).iter().all(|n| n.stroke_width == 1.0));
}

/// 見える `text` が子（use の参照先も）にある clipPath は、子ごとの型で描く。空の文字でも同じ。
#[test]
fn clip_paths_with_text_are_drawn_child_by_child() {
    let each = |child: &str| {
        let t = tree(&format!(
            "<defs><text id='t' y='20'>a</text><text id='h' visibility='hidden'>a</text></defs>\
             <clipPath id='c'><rect width='9' height='9'/>{child}</clipPath><rect width='9' height='9' clip-path='url(#c)'/>"
        ));
        t.templates.as_slice()[0].each
    };
    for child in ["<text>a</text>", "<text/>", "<text> </text>", "<use href='#t'/>", "<text font-size='0'>a</text>"] {
        assert_eq!(each(child), 1, "{child}");
    }
    for child in [
        "",
        "<text visibility='hidden'>a</text>",
        "<text display='none'>a</text>",
        "<use href='#h'/>",
        "<g><text>a</text></g>",
    ] {
        assert_eq!(each(child), 0, "{child}");
    }
}

/// 子ごとの型の clipPath の中の文字：`text`・`tspan`・`use` の clip-path は、その要素の全部の節の被覆に 1 度掛ける。
#[test]
fn clip_paths_of_letters_cover_every_part() {
    let mark = |kind| match kind {
        crate::tree::OP_CLIP_BEGIN => '<',
        crate::tree::OP_CLIP_END => '>',
        crate::tree::OP_CLIP_CHILD_BEGIN => '(',
        crate::tree::OP_CLIP_CHILD_END => ')',
        crate::tree::OP_CLIP_PAINT => 'c',
        _ => '.',
    };
    for (child, want) in [
        ("<text>a</text>", "<(c)>."),
        ("<text>a<tspan>b</tspan></text>", "<(c)(c)>."),
        ("<text C>a</text>", "<(c<c>)>."),
        ("<text C>a<tspan>b</tspan>c</text>", "<(ccc<c>)>."),
        ("<text>a<tspan C>b<tspan>c</tspan></tspan>d</text>", "<(c)(cc<c>)(c)>."),
        ("<text C>a<tspan C>b</tspan>c</text>", "<(c(c<c>)c<c>)>."),
        ("<text C>a<tspan C>b<tspan>c</tspan></tspan></text>", "<(c(cc<c>)<c>)>."),
        ("<text C><tspan C>b</tspan></text>", "<(c<c><c>)>."),
        ("<use href='#t' C/>", "<(ccc<c>)>."),
        ("<use href='#t' C/><text>a</text><rect width='9' height='9' C/>", "<(ccc<c>)(c)(c<c>)>."),
    ] {
        let t = tree(&format!(
            "<defs><text id='t'>a<tspan>b</tspan>c</text></defs><clipPath id='d'><circle r='9'/></clipPath>\
             <clipPath id='c'>{}</clipPath><rect width='9' height='9' opacity='.5' clip-path='url(#c)'/>",
            child.replace(" C", " clip-path='url(#d)'")
        ));
        let got: String = t.ops.as_slice().iter().map(|o| mark(o.kind)).filter(|c| *c != '.').collect();
        assert_eq!(got, want.replace('.', ""), "{child}");
    }
}

/// 自分の clip-path・mask で表示の領域で切らない入れ子の svg の中の、効果のある文字は、図形と同じに断る。
#[test]
fn letters_in_an_unclipped_svg_refuse_effects() {
    let ok = "<clipPath id='c'><rect width='9' height='9'/></clipPath>";
    for body in [
        "<text E>a</text>",
        "<text>a<tspan E>b</tspan></text>",
        "<g><a><text>a<a E>b</a></text></a></g>",
        "<rect width='9' height='9' E/>",
    ] {
        for effect in ["opacity='.5'", "clip-path='url(#c)'", "style='mix-blend-mode:multiply'", "filter='blur(1px)'"] {
            let of = |clip: &str, inner: &str| format!("{ok}<svg width='9' height='9'{clip}>{inner}</svg>");
            let inner = body.replace(" E", &format!(" {effect}"));
            assert_eq!(later(&of(" clip-path='url(#c)'", &inner)), Later::Viewport, "{inner}");
            tree(&of("", &inner));
            tree(&of(" clip-path='url(#c)'", &body.replace(" E", "")));
        }
    }
}

/// 線の箱は、`text` の要素の線の太さの全部だけ広がる（図形は半分）：どの要素の箱でも同じで、中の要素の線と画面の単位は見ない（Chrome 159 の
/// 絵から）。`clip-path: inset(0) stroke-box` の形の幅で見る。
#[test]
fn stroke_boxes_of_letters_reach_the_whole_width() {
    let width = |body: &str| {
        let t = tree(&body.replace(" B", " style='clip-path:inset(0) stroke-box'"));
        let e = t.effects.as_slice().iter().find(|e| e.kind == crate::tree::TEMPLATE_SHAPE).unwrap();
        let b = t.nodes.as_slice()[e.template as usize].bounds;
        b.x1 - b.x0
    };
    let bare = width("<text y='20' B>ab</text>");
    assert!(near(bare, 11.76), "{bare}");
    for (body, reach) in [
        ("<text y='20' stroke='red' stroke-width='4' B>ab</text>", 4.0),
        ("<g B><text y='20' stroke='red' stroke-width='4'>ab</text></g>", 4.0),
        ("<text y='20' stroke='red' stroke-width='4'>a<tspan stroke-width='9' B>b</tspan></text>", 4.0),
        ("<text y='20' stroke='red' stroke-width='4'>a<tspan stroke='none' B>b</tspan></text>", 4.0),
        ("<text y='20' B>a<tspan stroke='red' stroke-width='9'>b</tspan></text>", 0.0),
        ("<text y='20' stroke='red' stroke-width='0' B>ab</text>", 0.0),
        (
            "<g transform='scale(2)'><text y='20' stroke='red' stroke-width='4' vector-effect='non-scaling-stroke' B>ab</text></g>",
            4.0,
        ),
    ] {
        let got = width(body);
        assert!((got - bare - 2.0 * reach).abs() < 0.05, "{body}：{got}");
    }
}

/// 照明の中身の箱：数える箱は `text` 全体の箱に `text` の線の全部、描く箱は続きごとの字の形に自分の線の全部を足して、外へ丸めたもの。
#[test]
fn lit_boxes_of_letters_reach_the_whole_width() {
    let seen = |text: &str| {
        let light = "<filter id='f'><feDiffuseLighting><feDistantLight/></feDiffuseLighting></filter>";
        let t = tree(&format!("{light}<g filter='url(#f)'>{text}</g>"));
        let vis = t.effects.as_slice().iter().filter(|e| e.own == crate::tree::EFFECT_VISIBLE);
        let v: Vec<_> = vis.map(|e| [e.bbox.x0, e.bbox.y0, e.bbox.x1, e.bbox.y1]).collect();
        [v[0], v[1]]
    };
    // 送りの箱は 20〜31.77 × 39〜53、字の形はその中の 20.5〜31.3 × 42.3〜50.2 のあたり
    let [all, drawn] = seen("<text x='20' y='50'>ab</text>");
    assert!(all == [20.0, 39.0, 32.0, 53.0] && drawn == [20.0, 42.0, 32.0, 51.0], "{all:?} {drawn:?}");
    let [all, drawn] = seen("<text x='20' y='50' stroke='red' stroke-width='4'>ab</text>");
    assert!(all == [16.0, 35.0, 36.0, 57.0] && drawn == [16.0, 38.0, 36.0, 55.0], "{all:?} {drawn:?}");
    let [all, drawn] = seen("<text x='20' y='50'><tspan stroke='red' stroke-width='4'>ab</tspan></text>");
    assert!(all == [16.0, 38.0, 36.0, 55.0] && drawn == all, "描く箱も数える：{all:?} {drawn:?}");
    let [all, drawn] = seen("<text x='20' y='50' stroke='red' stroke-width='4'><tspan stroke='none'>ab</tspan></text>");
    assert!(all == [16.0, 35.0, 36.0, 57.0] && drawn == [20.0, 42.0, 32.0, 51.0], "{all:?} {drawn:?}");
}

/// % の字の間・語の間には画面への倍率も掛かる（`geometricPrecision` の字と、`em` には掛からない。Chrome 159 の DOM の箱から）。
#[test]
fn percent_spacing_follows_the_screen() {
    let width = |around: &str, a: &str| {
        let b = boxes(&svg(&format!("<g transform='{around}'><text {a}>i i</text></g>")))[0];
        b.x1 - b.x0
    };
    let precise = "text-rendering='geometricPrecision'";
    for (around, times) in [("scale(1)", 1.0), ("scale(2)", 2.0), ("scale(.5)", 0.5), ("rotate(30) scale(-2 2)", 2.0)] {
        for (a, per) in [("letter-spacing='20%'", 6.0), ("word-spacing='100%'", 10.0), ("word-spacing='-15%'", -1.5)] {
            let near = |got: f64, want: f64| assert!((got - want).abs() < 0.1, "{around} {a}：{got} {want}");
            near(width(around, a), width(around, "") + per * times);
            let fixed = format!("{a} {precise}");
            near(width(around, &fixed), width(around, precise) + per);
        }
        let em = width(around, "letter-spacing='.2em'") - width(around, "");
        assert!((em - 6.0).abs() < 0.1, "{around}：{em}");
    }
}

/// 節の箱は、極端な字の間でも、置いた字の形を覆う。
#[test]
fn node_bounds_cover_letters_with_huge_spacing() {
    for spacing in ["0", "1e6", "1e14", "1e17", "1e18", "1e30", "-1e18"] {
        let t = tree(&format!(
            "<text x='100' y='90' font-size='40' letter-spacing='{spacing}' text-anchor='middle'>Na</text>"
        ));
        for n in texts(&t) {
            for g in glyphs(&t, &n) {
                let m = t.text.linears.as_slice()[g.linear.0 as usize].0;
                let rec = t.text.outlines.as_slice()[g.outline.0 as usize];
                let box_of = crate::geom::Transform { a: m[0], b: m[1], c: m[2], d: m[3], e: g.x, f: g.y };
                let b = rec.bounds.transformed(&box_of);
                let inside = b.x0 >= n.bounds.x0 && b.x1 <= n.bounds.x1 && b.y0 >= n.bounds.y0 && b.y1 <= n.bounds.y1;
                assert!(inside, "{spacing}：{b:?} {:?}", n.bounds);
            }
        }
    }
}

/// 長い id の塗りを続きごとに解く手間も、見積もりに入る（[`build_with`] が比べる）。
#[test]
fn estimate_counts_paints_of_every_part() {
    for id in ["z".repeat(300), "\\7a ".repeat(300)] {
        for style in [format!("fill='url(#{id})' stroke='url(#{id})'"), format!("fill='url(#{id}) red'")] {
            let body = "a<tspan>b</tspan>".repeat(50);
            let t = tree(&format!("<linearGradient id='{}'/><text y='20' {style}>{body}</text>", "z".repeat(300)));
            assert_eq!(texts(&t).len(), 100);
        }
    }
}

/// 倍率で割った太さ・破線・位相があふれても、値は有限（端に切る）。
#[test]
fn divided_strokes_stay_finite() {
    let t = tree(
        "<text y='20' stroke='red' stroke-width='1e308' stroke-dasharray='1e308 1' stroke-dashoffset='1e308' \
         vector-effect='non-scaling-stroke' transform='scale(.001)'>a</text>",
    );
    let n = texts(&t)[0];
    assert_eq!((n.stroke_width, n.dash_offset), (f64::MAX, f64::MAX));
    let dashes: Vec<f64> = t.dash_list(&n).iter().map(|&l| t.dash_value(&n, l).unwrap()).collect();
    assert_eq!(dashes[0], f64::MAX);
    assert!(near(dashes[1], 1000.0), "{dashes:?}");
}

/// 不透明度の群は、中の節が 1 つでも α に畳まない：1 つの節に重なる字がありうる（畳むと重なりが濃くなる）。図形の群は畳む。
#[test]
fn opacity_groups_of_letters_are_kept() {
    let pushes = |body: &str| {
        let t = tree(body);
        let alpha = t.nodes.as_slice()[0].fill[3];
        (t.ops.as_slice().iter().filter(|o| o.kind == OP_PUSH).count(), alpha)
    };
    assert_eq!(pushes("<g opacity='.5'><text y='9'>a</text></g>"), (1, 1.0));
    assert_eq!(pushes("<text y='9' opacity='.5'>aa</text>"), (1, 1.0));
    assert_eq!(pushes("<g opacity='.5'><rect width='9' height='9'/></g>"), (0, 0.5));
}

/// 領域を塗る filter の、描く層の数。
fn floods(body: &str, units: &str) -> usize {
    let t = tree(&format!("<filter id='f' {units}><feFlood/></filter>{body}"));
    t.ops.as_slice().iter().filter(|o| o.kind == OP_FILTER_BEGIN).count()
}

const WHOLE: &str = "filterUnits='userSpaceOnUse' width='90' height='90'";

/// 中身のない文字の filter（描く字の節がなくても、領域を塗るもの）を描くか。どれも Chrome 159 の絵から：`text` は箱に面積があれば描く
/// （隠れた字・残る空白・書体にない字でも。面積のないものは [`filters_of_empty_boxes_follow_the_origin`]）。`tspan`・`a` は、中に見える
/// 字（幅のない字も。大きさ 0 の字は除く）があれば描く。
#[test]
fn filters_of_empty_letters_follow_the_boxes() {
    let count = |body: &str| floods(body, WHOLE);
    for (body, want) in [
        ("<text F>a</text>", 1),
        ("<text F/>", 0),
        ("<text F> </text>", 0),
        ("<text F xml:space='preserve'> </text>", 1),
        ("<text F xml:space='preserve' word-spacing='-50'> </text>", 0),
        ("<text F>\u{a0}</text>", 1),
        ("<text F font-size='0'>a</text>", 0),
        ("<text F font-size='0.009'>a</text>", 0),
        ("<text F visibility='hidden'>a</text>", 1),
        ("<text F visibility='hidden' font-size='0'>a</text>", 0),
        ("<text F><tspan/></text>", 0),
        ("<text F><tspan display='none'>a</tspan></text>", 0),
        ("<text F><tspan visibility='hidden'>a</tspan></text>", 1),
        ("<text F><tspan font-size='0'>a</tspan></text>", 0),
        ("<text F><title>a</title></text>", 0),
        ("<text F>\u{ad}</text>", 0),
        ("<text F>\u{200b}</text>", 0),
        ("<text F stroke='red' stroke-width='5'>\u{ad}</text>", 0),
        ("<text F>\u{e123}</text>", 1),
        ("<g F><text/></g>", 1),
        ("<text>a<tspan F>b</tspan></text>", 1),
        ("<text>a<tspan F/></text>", 0),
        ("<text>a<tspan F> </tspan></text>", 0),
        ("<text>a<tspan F> </tspan>b</text>", 1),
        ("<text>a<tspan F visibility='hidden'>b</tspan></text>", 0),
        ("<text>a<a F visibility='hidden'>b</a></text>", 0),
        ("<text>a<tspan F display='none'>b</tspan></text>", 0),
        ("<text>a<tspan F font-size='0'>b</tspan></text>", 0),
        ("<text>a<tspan F font-size='0'><tspan font-size='9'>b</tspan></tspan></text>", 1),
        ("<text>a<tspan F><tspan/></tspan></text>", 0),
        ("<text>a<tspan F><tspan>b</tspan></tspan></text>", 1),
        ("<text>a<tspan F><tspan>\u{ad}</tspan></tspan></text>", 1),
        ("<text>a<tspan F><tspan visibility='hidden'>b</tspan></tspan></text>", 0),
        ("<text>a<tspan F visibility='hidden'><tspan visibility='visible'>b</tspan></tspan></text>", 1),
        ("<text>a<tspan F>b<tspan visibility='hidden'>c</tspan></tspan></text>", 1),
        ("<text>a<tspan F visibility='hidden'><tspan F visibility='visible'>b</tspan></tspan></text>", 2),
        ("<text>a<tspan F>\u{ad}</tspan></text>", 1),
        ("<text>a<tspan F>\u{200d}</tspan></text>", 1),
        ("<text><tspan F>\u{ad}</tspan></text>", 0),
        ("<text F><tspan F visibility='hidden'>b</tspan></text>", 1),
        ("<text visibility='hidden'>a<tspan F>b</tspan></text>", 0),
        ("<text visibility='hidden'>a<tspan F visibility='visible'>b</tspan></text>", 1),
    ] {
        assert_eq!(count(&body.replace(" F", " y='20' filter='url(#f)'")), want, "{body}");
    }
}

/// 箱に面積のない `text` の filter は、範囲が userSpaceOnUse で、最後のかけらの箱の右端と下端がどちらも原点を越えるときだけ描く（ADR-227 (7)。
/// 原点の分は Chrome 159 の絵から）。中の要素の filter は描かない。
#[test]
fn filters_of_empty_boxes_follow_the_origin() {
    let zero = "<text AT F font-size='0'>a</text>";
    let thin = "<text AT F>\u{ad}</text>";
    let two = "<text AT F font-size='0'>a<tspan dx='10' dy='5'>b</tspan></text>";
    for (at, want) in [
        ("", [0, 0, 1]),
        ("y='20'", [0, 0, 1]),
        ("x='10' y='20'", [1, 1, 1]),
        ("x='10'", [0, 1, 1]),
        ("x='-10' y='20'", [0, 0, 0]),
        ("x='10' y='-5'", [0, 0, 0]),
        ("x='.5' y='20'", [1, 1, 1]),
        ("dx='10' y='20'", [1, 1, 1]),
        ("y='20' transform='translate(10 0)'", [0, 0, 1]),
        ("x='-10' y='-10' transform='translate(30 30)'", [0, 0, 0]),
    ] {
        for (body, want) in [zero, thin, two].iter().zip(want) {
            let body = body.replace(" AT", &format!(" {at}")).replace(" F", " filter='url(#f)'");
            assert_eq!(floods(&body, WHOLE), want, "{body}");
            // 範囲が箱の割合なら、箱がないので、領域が解けない
            let t = tree(&format!("<filter id='f'><feFlood/></filter>{body}"));
            let mut filters = t.effects.as_slice().iter().filter(|e| e.kind == crate::tree::TEMPLATE_FILTER);
            assert!(filters.all(|e| !e.bbox.has_area()), "{body}");
        }
    }
    for body in [
        "<text x='10' y='20' F/>",
        "<text x='10' y='20' F> </text>",
        "<text x='10' y='20'><tspan F>\u{ad}</tspan></text>",
        "<text x='10' y='20'><tspan F font-size='0'>a</tspan></text>",
        "<text x='10' y='20'>a<tspan F font-size='0'>b</tspan></text>",
        "<text x='10' y='20' F><tspan/></text>",
        // 前のかけらが原点の右下にあっても、最後のかけらで決まる
        "<text x='10 -10' y='20 20' F font-size='0'>ab</text>",
        "<text x='10 10' y='20 -40' F font-size='0'>ab</text>",
        "<text x='10 -10' y='-40 20' F>\u{ad}\u{ad}</text>",
    ] {
        assert_eq!(floods(&body.replace(" F", " filter='url(#f)'"), WHOLE), 0, "{body}");
    }
    for body in
        ["<text x='-10 10' y='20 20' F font-size='0'>ab</text>", "<text x='10 10' y='-40 20' F>\u{ad}\u{ad}</text>"]
    {
        assert_eq!(floods(&body.replace(" F", " filter='url(#f)'"), WHOLE), 1, "{body}");
    }
}

/// 面積のない `text` が、外の要素の箱に足すもの（Chrome 159 の絵から）：面積のある字があればその和だけ、なければ最後のかけらの箱（幅か高さが
/// 0）、字がなく箱を作る要素が中にあれば `text` の座標の原点の点。線の箱には、`text` に線があっても足さない。
#[test]
fn texts_without_area_reach_the_boxes_outside() {
    let of_in = |outer: &str, body: &str, stroke: bool| {
        // 線の箱は形の clip-path、外接矩形は箱の割合の clipPath で見る
        let clip = if stroke { "style='clip-path:inset(0) stroke-box'" } else { "clip-path='url(#c)'" };
        let t = tree(&format!(
            "<marker id='m'><path d='M0 0h1v1z'/></marker>\
             <clipPath id='c' clipPathUnits='objectBoundingBox'><path d='M0 0H1V1H0z'/></clipPath>\
             <g transform='{outer}'><g {clip}><rect x='60' y='50' width='40' height='30'/>{body}</g></g>"
        ));
        let kind = if stroke { crate::tree::TEMPLATE_SHAPE } else { crate::tree::TEMPLATE_CLIP };
        let e = t.effects.as_slice().iter().find(|e| e.kind == kind).unwrap();
        let b = if stroke { t.nodes.as_slice()[e.template as usize].bounds } else { e.bbox };
        [b.x0, b.y0, b.x1, b.y1]
    };
    let of = |body: &str, stroke: bool| of_in("", body, stroke);
    let alone = [60.0, 50.0, 100.0, 80.0];
    // 書体の大きさ 10：上 11・下 3
    for (body, want) in [
        ("<text/>", alone),
        ("<text> </text>", alone),
        ("<text><title>a</title></text>", alone),
        ("<text><tspan display='none'/></text>", alone),
        ("<text><tspan display='contents'/></text>", alone),
        ("<text x='120' y='20'><tspan/></text>", [0.0, 0.0, 100.0, 80.0]),
        ("<text><tspan x='120' y='20'> </tspan></text>", [0.0, 0.0, 100.0, 80.0]),
        ("<text><tspan display='contents'><a/></tspan></text>", [0.0, 0.0, 100.0, 80.0]),
        ("<text visibility='hidden'><tspan/></text>", [0.0, 0.0, 100.0, 80.0]),
        ("<text transform='translate(150 20)'><tspan/></text>", [60.0, 20.0, 150.0, 80.0]),
        ("<text x='30' y='20' font-size='0'><tspan/></text>", [0.0, 0.0, 100.0, 80.0]),
        ("<text x='30' y='20' font-size='0'>ab</text>", [30.0, 20.0, 100.0, 80.0]),
        ("<text x='30 40' y='20 30' font-size='0'>ab</text>", [40.0, 30.0, 100.0, 80.0]),
        ("<text x='30' y='20'>\u{ad}</text>", [30.0, 9.0, 100.0, 80.0]),
        ("<text x='30 120' y='20 95'>\u{ad}\u{ad}</text>", [60.0, 50.0, 120.0, 98.0]),
        ("<text x='30' y='20' rotate='90'>\u{ad}</text>", [27.0, 20.0, 100.0, 80.0]),
        ("<text x='70 30' y='70 20'>a\u{ad}</text>", alone),
        ("<text x='30 70' y='20 70'>\u{ad}a</text>", alone),
        (
            "<text x='30' y='20' font-size='0'>a</text><text x='120' y='95' font-size='0'>b</text>",
            [30.0, 20.0, 120.0, 95.0],
        ),
        // 入れ物の箱は、描く要素・変形のある入れ物・箱が原点の点でない入れ物が直の子にあるときだけできる（Chrome 159 の絵から）
        ("<g><text><tspan/></text></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g transform='translate(9)'><text><tspan/></text></g>", [9.0, 0.0, 100.0, 80.0]),
        ("<g transform='translate(0 9)'><text><tspan/></text></g>", [0.0, 9.0, 100.0, 80.0]),
        ("<g><g><text><tspan/></text></g></g>", alone),
        ("<g><g><g><text><tspan/></text></g></g></g>", alone),
        ("<g transform='scale(2)'><g><text><tspan/></text></g></g>", alone),
        ("<g><g transform='scale(2)'><text><tspan/></text></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g transform='scale(1)'><text><tspan/></text></g></g>", alone),
        ("<g><svg width='70' height='70'><text><tspan/></text></svg></g>", alone),
        ("<g><svg width='70' height='70' viewBox='0 0 35 35'><text><tspan/></text></svg></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><text><tspan/></text></g><rect x='70' y='60' width='9' height='9'/></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><text><tspan/></text></g><g/></g>", alone),
        ("<g><g><text><tspan/></text></g><defs><path/></defs></g>", alone),
        ("<g><g><text><tspan/></text></g><path/></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><text/><g><text><tspan/></text></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g transform='scale(2)'/><g><text><tspan/></text></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><text><tspan/></text></g><g><path/></g></g>", alone),
        ("<g><g><text><tspan/></text></g><g display='contents'><path/></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><text><tspan/></text></g><g display='contents'/></g>", alone),
        ("<g><g display='contents'><text><tspan/></text></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><path d='M0 0z'/></g></g>", alone),
        ("<g><path d='M0 0z'/></g>", [0.0, 0.0, 100.0, 80.0]),
        // 線か、描かれる marker で広がる図形があれば、原点の点でも外へ伝わる（面積のない `text` の線では伝わらない）
        ("<g><g><path d='M0 0h0' stroke='red' stroke-width='9'/></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g display='contents'><g><path d='M0 0z' stroke='red'/></g></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><g display='contents'><path d='M0 0z' stroke='red'/></g></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><svg width='70' height='70'><path d='M0 0z' stroke='red'/></svg></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><g><path d='M0 0z' stroke='red'/></g></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><path d='M0 0z' stroke='red' stroke-width='0'/></g></g>", alone),
        ("<g><g><path d='M0 0z' stroke='none' stroke-width='9'/></g></g>", alone),
        ("<g><g><path d='M0 0z' marker-start='url(#m)'/></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><path d='M0 0' marker-start='url(#m)'/></g></g>", alone),
        ("<g><g><path d='M0 0' marker-end='url(#m)'/></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><path d='M0 0z' marker-mid='url(#m)'/></g></g>", alone),
        ("<g><g><path d='M0 0h0z' marker-mid='url(#m)'/></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><polyline points='0,0 0,0' marker-mid='url(#m)'/></g></g>", alone),
        ("<g><g><polyline points='0,0 0,0 0,0' marker-mid='url(#m)'/></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><path d='M0 0M0 0' marker-start='url(#m)'/></g></g>", [0.0, 0.0, 100.0, 80.0]),
        ("<g><g><text stroke='red' stroke-width='9'><tspan/></text></g></g>", alone),
        // どの描く要素の子も数える（`image` は `tree::image` の試験）
        ("<g><rect x='30' y='30' width='9' height='9'/></g>", [30.0, 30.0, 100.0, 80.0]),
        ("<g><circle cx='30' cy='30' r='9'/></g>", [21.0, 21.0, 100.0, 80.0]),
        ("<g><ellipse cx='30' cy='30' rx='9' ry='4'/></g>", [21.0, 26.0, 100.0, 80.0]),
        ("<g><line x1='30' y1='20' x2='70' y2='60'/></g>", [30.0, 20.0, 100.0, 80.0]),
        ("<g><polyline points='30,20 70,60'/></g>", [30.0, 20.0, 100.0, 80.0]),
        ("<g><polygon points='30,20 70,60'/></g>", [30.0, 20.0, 100.0, 80.0]),
        ("<g><g><path d='M30 30z'/></g></g>", [30.0, 30.0, 100.0, 80.0]),
    ] {
        assert_eq!(of(body, false), want, "{body}");
        let lined = body.replacen("<text", "<text stroke='red' stroke-width='9'", 1);
        // 線の箱には、表示の領域の切り取りと、面積のある図形・字が入る
        if body.contains("<text")
            && ["<svg", "stroke", ">a\u{ad}"].iter().all(|x| !body.contains(x))
            && !body.contains("\u{ad}a<")
        {
            assert_eq!(of(&lined, true), alone, "{lined}");
        }
    }
    // 平行移動のない変形では、原点の点は原点のまま（画面への変形を通した丸めを受けない）
    for outer in ["translate(2.1 1.3)", "scale(4.2857) translate(-.9 -3.7)", "rotate(30) translate(2.1 1.3)"] {
        for x in ["matrix(.94 .3 -.3 .94 0 0)", "rotate(30)", "scale(.3)"] {
            for dot in ["<path d='M0 0z' T/>", "<text T><tspan/></text>"] {
                let body = format!("<g><g>{}</g></g>", dot.replace('T', &format!("transform='{x}'")));
                assert_eq!(of_in(outer, &body, false), alone, "{outer} {body}");
            }
        }
    }
}

/// feImage の参照先に箱のある `text` があれば、% を書いていなくても、参照先を「表示の領域 → 部分領域」の写しで描く（Chrome 159 の絵から）。
#[test]
fn letters_make_image_targets_relative() {
    let rel = |inner: &str| {
        let t = tree(&format!(
            "<g id='p'><rect width='9' height='9'/>{inner}</g><filter id='f'><feImage href='#p'/></filter><rect width='90' height='90' filter='url(#f)'/>"
        ));
        t.templates.as_slice()[0].rel
    };
    for inner in ["<text x='5' textLength='9'>a</text>", "<text/>", "<g><a><text visibility='hidden'>a</text></a></g>"]
    {
        assert_eq!(rel(inner), 1, "{inner}");
    }
    for inner in
        ["", "<text display='none'>a</text>", "<clipPath><text>a</text></clipPath>", "<defs><text>a</text></defs>"]
    {
        assert_eq!(rel(inner), 0, "{inner}");
    }
}

/// `text` の中に置いた型紙は使えず、中の要素を指す feImage は何も描かない（Chrome 159 の絵から）。中の要素の群は 1 度だけ開く。
#[test]
fn text_holds_no_templates() {
    for body in [
        "<text>a<a><clipPath id='c'><rect width='9' height='9'/></clipPath></a></text><rect width='9' height='9' clip-path='url(#c)'/>",
        "<text>a<tspan><mask id='c'/></tspan></text><rect width='9' height='9' mask='url(#c)'/>",
        "<text>a<a id='c'>b</a></text><filter id='f'><feImage href='#c'/></filter><rect width='9' height='9' filter='url(#f)'/>",
        "<text>a<tspan id='c'>b</tspan></text><filter id='f'><feImage href='#c'/></filter><rect width='9' height='9' filter='url(#f)'/>",
    ] {
        let t = tree(body);
        assert_eq!((t.templates.len(), texts(&t).len()), (0, if body.contains(">b<") { 2 } else { 1 }), "{body}");
    }
    // グラデーション・pattern は代わりの色になり、marker は描かない
    let stop = "<stop stop-color='red'/>";
    for server in [
        format!("<linearGradient id='c'>{stop}</linearGradient>"),
        "<pattern id='c' width='1' height='1'><rect width='9' height='9'/></pattern>".to_string(),
        "<marker id='c' markerWidth='9' markerHeight='9'><rect width='9' height='9'/></marker>".to_string(),
    ] {
        let used = "<path d='M0 0H9V9' fill='url(#c) blue' marker-start='url(#c)'/>";
        let t = tree(&format!("<text>a<tspan>{server}</tspan></text>{used}"));
        let n = *t.nodes.as_slice().last().unwrap();
        assert_eq!((n.fill, t.paints.len(), t.markers.len()), ([0.0, 0.0, 255.0, 1.0], 0, 0), "{server}");
    }
}

/// 大きさを中身で決める文書は、送りの箱の右下で決まる（字の形でも、丸めた高さでもない）。
#[test]
fn content_size_uses_the_advance_box() {
    let set = fonts(&["NotoSans-Regular", "MPLUS1p-Regular"]);
    let is = |body: &str, width: f64, height: f64| {
        let s = build_with(&set, &format!("<svg xmlns='http://www.w3.org/2000/svg'>{body}</svg>")).unwrap().size();
        assert!(near(s.width, width) && (s.height - height).abs() < 1e-9, "{s:?}: {body}");
    };
    is("<text x='3' y='20'>ab</text>", 14.76, 22.93);
    // 代わりの書体の続きは、その書体の高さ
    is("<text x='3' y='20'>a\u{3042}</text>", 18.61, 23.2);
    // 型紙の中の文字は、文書の大きさに入らない
    let inside = "<pattern id='p' width='9' height='9'><text x='100' y='90'>abc</text></pattern>";
    is(&format!("{inside}<rect width='30' height='30'/><rect width='5' height='5' fill='url(#p)'/>"), 30.0, 30.0);
}

/// 1 つのかけらの中で大きさの替わる字（合成した小型の大文字）は、続きごとに線形の変形を持つ。
#[test]
fn synthetic_capitals_have_their_own_scale() {
    // 小型の大文字の字形を持たない書体
    let set = fonts(&["MPLUS1p-Regular"]);
    let t = build_with(&set, &svg("<text y='50' font-variant='small-caps'>Ab</text>")).unwrap();
    let n = texts(&t);
    let scale = |g: &GlyphItem| t.linear(g.linear).unwrap()[0];
    assert_eq!(glyphs(&t, &n[0]).iter().map(scale).collect::<Vec<_>>(), [10.0, 7.0]);
}

/// 報告：使った書体（登録した順）・見つからなかった字（符号位置の順。use の写しの数だけ数える）。
#[test]
fn report_lists_fonts_and_missing_letters() {
    let set = fonts(&["NotoSans-Regular", "NotoSerif-Regular", "MPLUS1p-Regular"]);
    let t = build_with(
        &set,
        &svg("<text id='t' y='9'>a\u{10ffff}\u{e000}\u{10ffff}<tspan font-family='\"Mplus 1p\"'>b</tspan></text>\
              <use href='#t'/><text visibility='hidden'>\u{e000}</text>"),
    )
    .unwrap();
    let r = t.report();
    assert_eq!(r.fonts(), &[set.faces()[0], set.faces()[2]]);
    let missing: Vec<_> = r.missing_chars().iter().map(|m| (m.c, m.count)).collect();
    assert_eq!(missing, [('\u{e000}', 3), ('\u{10ffff}', 4)]);
    assert_eq!(r.warnings().collect::<Vec<_>>(), []);
    let none = tree("<rect width='9' height='9'/>");
    assert!(none.report().fonts().is_empty() && none.report().missing_chars().is_empty());
}

/// 見つからなかった字の数は、続けて組んだ `text` の境目で混ざらない。
#[test]
fn missing_letters_are_counted_per_text() {
    let count = |body: &str| tree(body).report().missing_chars().iter().map(|m| (m.c, m.count)).collect::<Vec<_>>();
    let c = '\u{e000}';
    for (body, want) in [
        ("<text>X</text><text y='5'>X</text>", 2),
        ("<text>Xa</text><text y='5'>Xb</text><text y='9'>Xc</text>", 3),
        ("<text>aX</text><text y='5'>Xb</text><text y='7'>Xb</text><text y='9'>Xb</text>", 4),
        ("<text id='t'>aX</text><text y='5'>Xb</text><use href='#t'/><use href='#t'/><use href='#t'/>", 5),
        ("<text>XX<tspan>X</tspan>aX</text><text y='5'>XXa</text>", 6),
    ] {
        assert_eq!(count(&body.replace('X', "\u{e000}")), [(c, want)], "{body}");
    }
}

/// 報告の警告：`text` の要素ごと・種類ごとに 1 度（`use` の写しでは足さない）。数は写しの数だけ数え、型紙の中は 1 度。
#[test]
fn report_warns_once_per_element() {
    let warned = |set: &FontSet, body: &str| {
        let t = build_with(set, &svg(body)).unwrap();
        let missing: Vec<_> = t.report().missing_chars().iter().map(|m| (m.c, m.count)).collect();
        (t.report().warnings().map(|w| (w.kind, w.position.is_some())).collect::<Vec<_>>(), missing)
    };
    // 輪郭の表を壊した書体：輪郭のある字形はどれも壊れている
    let mut data =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/NotoSans-Regular.ttf")).unwrap();
    let be = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    let row = (0..usize::from(data[5])).map(|k| 12 + 16 * k).find(|&at| &data[at..at + 4] == b"glyf").unwrap();
    let (from, len) = (be(row + 8), be(row + 12));
    data[from..from + len].fill(0x7f);
    let source = FontSource { key: FontKey([9; 32]), data: Arc::new(data) };
    let broken = FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap();
    let twice = "<text id='t' y='9'>aa<tspan>b</tspan></text><use href='#t'/><text y='9'>a</text><text y='9'> </text>";
    assert_eq!(warned(&broken, twice), (vec![(WarningKind::BrokenGlyph, true); 2], vec![]));
    assert_eq!(warned(&noto(), twice), (vec![], vec![]));
    let script = "<text id='t' y='9'>\u{915}</text><use href='#t'/>";
    assert_eq!(warned(&noto(), script), (vec![(WarningKind::UnsupportedScript, true)], vec![('\u{915}', 2)]));
    let emoji = "<text y='9'>\u{1f600}</text>";
    assert_eq!(warned(&noto(), emoji).0, [(WarningKind::UnsupportedScript, true)]);
    let mask = "<mask id='m'><text y='9'>\u{e000}</text></mask><rect width='9' height='9' mask='url(#m)'/>";
    assert_eq!(warned(&noto(), &format!("{mask}<rect width='8' height='9' mask='url(#m)'/>")).1, [('\u{e000}', 1)]);
    // `CFF ` の頭が読めない書体（絵の表は外す）：どの字形も壊れている。後ろの書体には回さない
    let mut data =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/CFF-and-SBIX.otf")).unwrap();
    let row =
        |data: &[u8], tag: &[u8]| (0..usize::from(data[5])).map(|k| 12 + 16 * k).find(|&at| &data[at..at + 4] == tag);
    let sbix = row(&data, b"sbix").unwrap();
    data[sbix] = b'x';
    let cff = row(&data, b"CFF ").unwrap() + 8;
    let cff = u32::from_be_bytes(data[cff..cff + 4].try_into().unwrap()) as usize;
    let letter = "<text y='20' font-family='CFF Outlines and SBIX'>A</text>";
    let with = |data: &Vec<u8>| {
        let source = FontSource { key: FontKey([9; 32]), data: Arc::new(data.clone()) };
        FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap()
    };
    assert_eq!(warned(&with(&data), letter), (vec![], vec![]));
    data[cff] = 9;
    assert_eq!(warned(&with(&data), letter), (vec![(WarningKind::BrokenGlyph, true)], vec![]));
    // 断る `text`（使われない型紙の中）の書体と字は載せない
    let later = "<pattern id='p' width='9' height='9'><text writing-mode='sideways-lr'>\u{e000}a</text></pattern><rect width='0' height='9' fill='url(#p)'/>";
    let t = tree(later);
    assert!(t.report().fonts().is_empty() && t.report().missing_chars().is_empty());
}

/// 見つからなかった字の種類は、符号位置の小さい方から 4,096 まで。
#[test]
fn report_keeps_the_lowest_missing_letters() {
    let letters: String = (0..4_100u32).rev().map(|k| char::from_u32(0xe000 + k).unwrap()).collect();
    let t = tree(&format!("<text y='9'>{letters}</text>"));
    let got: Vec<u32> = t.report().missing_chars().iter().map(|m| u32::from(m.c)).collect();
    assert_eq!(got, (0xe000..0xe000 + 4096).collect::<Vec<u32>>());
}

/// Times・Helvetica・Courier の家の箱は、足した高さの 15% を上に足す（Chrome が macOS で足す分）。似た名前の家には足さない。
#[test]
fn tall_families_get_a_taller_box() {
    let tall = |family: &str| {
        let data = sumie_testkit::font_gen::named_font(family, "Regular", 400).build();
        let source = FontSource { key: FontKey([7; 32]), data: Arc::new(data) };
        let set = FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap();
        let src = svg(&format!("<text y='90' font-family='{family}' font-size='50'>AB</text>"));
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never);
        let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let mut out = Vec::new();
        d.unwrap().each_text_box(&set, &budget, &mut |_, [b, _]| out.push((90.0 - b.y0, b.y1 - 90.0))).unwrap();
        out[0]
    };
    // 上 0.8・下 0.2 em：40 と 10
    assert_eq!(tall("Arial"), (40.0, 10.0));
    for family in ["Times", "Helvetica", "Courier"] {
        assert_eq!(tall(family), (48.0, 10.0), "{family}");
        assert_eq!(tall(&format!("{family} Neue")), (40.0, 10.0), "{family}");
    }
}

/// 合成の太字の分は、`text` の外接矩形にも入る：送りの箱から左右へ出る字は、太らせる量の半分だけ外へ動く。
#[test]
fn synthetic_bold_widens_the_box() {
    let of = |weight: u32| {
        boxes(&svg(&format!("<text x='20' y='60' font-size='40' font-weight='{weight}'>\u{c5}</text>")))[0]
    };
    let (thin, bold) = (of(400), of(700));
    let grow = thin.x0 - bold.x0;
    assert!((0.5..0.75).contains(&grow) && (bold.x1 - thin.x1 - grow).abs() < 0.05, "{thin:?} {bold:?}");
    assert_eq!((thin.y0, thin.y1), (bold.y0, bold.y1));
}

/// 合成の太字の、描きうる所の箱は、太らせる量の 4 倍（線の角の限り）まで広い。
#[test]
fn synthetic_bold_reaches_wider() {
    let node = |weight: u32| {
        let t = tree(&format!("<text x='20' y='60' font-size='40' font-weight='{weight}'>M</text>"));
        let n = texts(&t)[0];
        let grow = t.outline(glyphs(&t, &n)[0].outline).unwrap().0.synth.bold;
        (n.bounds, grow != 0)
    };
    let ((thin, plain), (bold, grown)) = (node(400), node(700));
    assert!(!plain && grown);
    let wider = [thin.x0 - bold.x0, thin.y0 - bold.y0, bold.x1 - thin.x1, bold.y1 - thin.y1];
    // 太らせる量は字の大きさの 1/24 を超えない（1 倍なら 1 px に届かない）
    assert!(wider.iter().all(|&w| w > 1.0 && w < 8.0), "{wider:?}");
}

/// 節 1 つの見え方：変形・箱・塗り・線と、かけらの字形の数、字形ごとの輪郭（命令と座標そのもの）・合成の量・線形の変形・位置。表の番号には
/// 依らない。
fn drawn_look(t: &Tree, n: &PathNode) -> String {
    let run = t.glyph_run(n).unwrap();
    let mut out = format!("{:?} {:?} {:?} {:?} {}", n.transform, n.bounds, n.fill, n.stroke, n.stroke_width);
    out += &format!(" {:?}", run.pieces.iter().map(|p| p.glyphs[1]).collect::<Vec<_>>());
    for g in run.glyphs {
        let (rec, path) = t.outline(g.outline).unwrap();
        out += &format!(" {:?}{:?}{:?}{:?}{:?}", rec.synth, path.verbs, path.coords, t.linear(g.linear), (g.x, g.y));
    }
    out
}

/// 輪郭の表は、書体・可変の座標・合成・字形のどれが違っても別の行にし、書体を取り違えない：覚える書体の数（4 つ）より多い書体の字を交互に
/// 並べても、1 字ずつの木と同じ輪郭になる。
#[test]
fn outlines_are_kept_apart_by_face_and_axes() {
    let names = [
        "NotoSans-Regular",
        "NotoSerif-Regular",
        "MPLUS1p-Regular",
        "SourceSansPro-Regular",
        "NotoMono-Regular",
        "Yellowtail-Regular",
        "RobotoFlex.subset",
    ];
    let set = fonts(&names);
    let families = [
        "Noto Sans",
        "Noto Serif",
        "&quot;Mplus 1p&quot;",
        "Source Sans Pro",
        "Noto Mono",
        "Yellowtail",
        "Roboto Flex",
    ];
    let mut letters: Vec<String> = Vec::new();
    for round in 0..3 {
        for f in families {
            letters.push(format!("font-family='{f}'>{}", ["o", "n", "o"][round]));
        }
    }
    for (weight, stretch) in [(100, "100%"), (400, "100%"), (900, "100%"), (400, "60%"), (400, "100%")] {
        letters.push(format!("font-family='Roboto Flex' style='font-weight:{weight};font-stretch:{stretch}'>o"));
    }
    letters.extend(["400", "700"].map(|w| format!("font-family='Noto Sans' font-weight='{w}'>o")));
    letters.push("font-family='Noto Sans' font-style='italic'>o".to_string());
    let text = |l: &String| format!("<text y='50' {l}</text>");
    let of = |body: &str| {
        let t = build_with(&set, &svg(body)).unwrap();
        texts(&t).iter().map(|n| drawn_look(&t, n)).collect::<Vec<_>>()
    };
    let all = of(&letters.iter().map(text).collect::<String>());
    let each: Vec<String> = letters.iter().flat_map(|l| of(&text(l))).collect();
    assert!(all.len() == letters.len() && all == each);
    // 1 つの `text` の中で替わっても同じ輪郭（大きさ・位置は違う）
    let one = letters.iter().map(|l| format!("<tspan x='0' {l}</tspan>")).collect::<String>();
    assert_eq!(of(&format!("<text y='50'>{one}</text>")), each);
    // 違う字：書体 7 つの o・n と、Roboto Flex の 4 通り（1 つは、書かない太さと同じ）と、合成の太字と斜体
    let mut different = each;
    different.sort();
    different.dedup();
    assert_eq!(different.len(), 7 * 2 + 3 + 2);
}

/// `text` をいくつか並べた文書は、1 つずつの文書を並べたものと同じ：節の見え方・見つからなかった字の数・使った書体・警告の数（覚えと表は文書に
/// 1 つなので、前の `text` の跡が残らないことを見る）。
#[test]
fn a_document_is_the_sum_of_its_texts() {
    let set = fonts(&["NotoSans-Regular", "RobotoFlex.subset", "MPLUS1p-Regular"]);
    let parts = [
        "<text y='9'>abc</text>",
        "<text y='9'>abX</text>",
        "<text y='9'>Xab</text>",
        "<text x='5'>X</text>",
        "<text x='5 9 30' y='20'>fiX fi</text>",
        "<text y='20' letter-spacing='3'>abc</text>",
        "<text y='20' letter-spacing='30%'>abc<tspan letter-spacing='0'>bc</tspan></text>",
        "<g transform='scale(3)'><text y='9'>abc</text></g>",
        "<g transform='scale(3)'><text y='9'>f<tspan>i</tspan>X</text></g>",
        "<text y='30' font-family='Roboto Flex' font-weight='300'>abc</text>",
        "<text y='30' font-family='Roboto Flex' font-weight='800'>abcX</text>",
        "<text y='30' font-weight='800'>ab<tspan font-style='italic'>c</tspan></text>",
        "<text y='30' textLength='50'>abc<tspan textLength='9' lengthAdjust='spacingAndGlyphs'>de</tspan></text>",
        "<text y='30' text-anchor='middle'>ab<tspan x='50'>c</tspan></text>",
        "<text y='30' rotate='10 20'>漢字ab</text>",
        "<text y='30' visibility='hidden'>aX<tspan visibility='visible'>X漢</tspan></text>",
        "<text y='30' font-size='0'>aX</text>",
        "<text y='30' stroke='red' stroke-width='2'>a&#x5d0;b</text>",
        "<text y='30' xml:space='preserve'> a  X </text>",
        "<text/>",
    ];
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(0x5eed_5e17);
    let look = |body: &str| {
        let t = build_with(&set, &svg(body)).ok()?;
        let nodes: Vec<String> = texts(&t).iter().map(|n| drawn_look(&t, n)).collect();
        let missing: u64 = t.report().missing_chars().iter().map(|m| m.count).sum();
        let mut faces: Vec<u8> = t.report().fonts().iter().map(|f| f.key.0[0]).collect();
        faces.sort_unstable();
        Some((nodes, missing, faces, t.report().warnings().count()))
    };
    let alone: Vec<_> = parts.iter().map(|p| look(&p.replace('X', "\u{e000}"))).collect();
    assert!(alone.iter().all(Option::is_some));
    for _ in 0..120 {
        let picks: Vec<usize> = (0..2 + rng.below(4)).map(|_| rng.below(parts.len() as u64) as usize).collect();
        let body: String = picks.iter().map(|&k| parts[k].replace('X', "\u{e000}")).collect();
        let want = picks.iter().map(|&k| alone[k].clone()).collect::<Option<Vec<_>>>().map(|each| {
            let mut sum = (Vec::new(), 0, Vec::new(), 0);
            for (nodes, missing, faces, warns) in each {
                sum.0.extend(nodes);
                sum.1 += missing;
                sum.2.extend(faces);
                sum.3 += warns;
            }
            sum.2.sort_unstable();
            sum.2.dedup();
            sum
        });
        assert_eq!(look(&body), want, "{body}");
    }
}

/// 組んだ `text` の覚えの鍵は、形を決めるものを 1 つも落とさない：似た 2 つを並べても、後ろのものは、それだけの木と同じ。
#[test]
fn known_blocks_are_told_apart() {
    use sumie_testkit::font_gen::{Segment4, cmap, cmap4, named_font};
    let t = |attrs: &str, body: &str| format!("<text y='50' {attrs}>{body}</text>");
    let scaled = |k: &str| format!("<g transform='scale({k})'>{}</g>", t("", "abc"));
    let small = |body: String| format!("<g transform='scale(1.37)'>{body}</g>");
    let mplus = |attrs: &str, body: &str| t(&format!("font-family='&quot;Mplus 1p&quot;' {attrs}"), body);
    let half = |style: &str| t(&format!("font-family='Sumie Test Halt' style='{style}'"), "」「漢）（字」。「");
    let flex = |style: &str| t(&format!("font-family='Roboto Flex' style='{style}'"), "o");
    let pairs = [
        (scaled("1"), scaled("3.7")),
        (t("textLength='60'", "abc"), t("textLength='90'", "abc")),
        (t("textLength='60'", "abc"), t("textLength='60' lengthAdjust='spacingAndGlyphs'", "abc")),
        (t("x='50'", "abc"), t("x='50' text-anchor='middle'", "abc")),
        (t("x='50' text-anchor='middle'", "abc"), t("x='50' text-anchor='end'", "abc")),
        (t("x='5'", "abc"), t("x='50'", "abc")),
        (t("x='5 20'", "ab"), t("x='5' dx='20'", "ab")),
        (t("dx='5 20'", "ab"), t("rotate='5 20'", "ab")),
        (t("x='5 20'", "ab"), "<text x='5' y='20'>ab</text>".to_string()),
        (t("dx='7'", "ab"), t("dy='7'", "ab")),
        (t("", "ab"), t("", "a<tspan/>b")),
        (t("", "fi"), t("", "f<!-- -->i")),
        (scaled("3").replace("abc", "fi"), scaled("3").replace("abc", "f<!-- -->i")),
        // 位置を書いた字と、倍率のある所の要素の頭の字は、前の字と結ばない（合字のある書体で）
        (mplus("", "fi"), mplus("x='0 30'", "fi")),
        (small(mplus("", "fi")), small(mplus("", "f<tspan>i</tspan>"))),
        (t("", "a<tspan>b</tspan>"), t("", "a<tspan x='9'>b</tspan>")),
        (t("", "a<tspan x='9'>b</tspan>"), t("", "a<tspan dx='9'>b</tspan>")),
        (t("", "abc"), t("", "ab<tspan>c</tspan>")),
        (t("", "a<tspan>bc</tspan>"), t("", "ab<tspan>c</tspan>")),
        (t("font-size='20'", "abc"), t("font-size='30'", "abc")),
        (t("", "a<tspan font-size='20'>b</tspan>c"), t("", "a<tspan font-size='20'>bc</tspan>")),
        (t("letter-spacing='1'", "abc"), t("letter-spacing='2'", "abc")),
        (t("font-style='italic'", "abc"), t("", "abc")),
        (t("font-weight='700'", "abc"), t("", "abc")),
        (t("", "abc"), t("", "abd")),
        // 展開で増えた字は、もとの字 1 つとして位置の値を受ける
        (
            t("x='5 30 60' style='text-transform:uppercase'", "ßa"),
            t("x='5 30 60' style='text-transform:uppercase'", "ssa"),
        ),
        // 字の並びも要素も同じで、要素の値だけが違う
        (
            t("", "a<tspan font-size='20'>b</tspan><tspan>c</tspan>"),
            t("", "a<tspan font-size='20'>b</tspan><tspan font-size='20'>c</tspan>"),
        ),
        (t("", "a\u{200c}\u{200c}b"), t("xml:space='preserve'", "a\u{200c}\u{200c}b")),
        (t("style='font-size-adjust:.4'", "abc"), t("style='font-size-adjust:.8'", "abc")),
        (t("style='font-size-adjust:.5'", "abc"), t("style='font-size-adjust:cap-height .5'", "abc")),
        (t("font-variant='small-caps'", "abc"), t("", "abc")),
        (
            t("font-variant='small-caps' font-family='&quot;Mplus 1p&quot;'", "abc"),
            t(
                "font-variant='small-caps' font-family='&quot;Mplus 1p&quot;' style='font-synthesis-small-caps:none'",
                "abc",
            ),
        ),
        (t("font-weight='700'", "abc"), t("font-weight='700' style='font-synthesis-weight:none'", "abc")),
        (t("font-style='italic'", "abc"), t("font-style='italic' style='font-synthesis-style:none'", "abc")),
        (
            small(t("font-size='9.777'", "abc")),
            small(t("font-size='9.777' text-rendering='geometricPrecision'", "abc")),
        ),
        (flex(""), flex("font-size:90px")),
        (flex("font-size:90px"), flex("font-size:90px;font-optical-sizing:none")),
        (flex(""), flex("font-variation-settings:&quot;wght&quot; 900")),
        (flex(""), flex("font-stretch:60%")),
        (flex("font-style:oblique 10deg"), flex("font-style:oblique 5deg")),
        (t("lang='ja'", "\u{76f4}"), t("lang='zh-Hans'", "\u{76f4}")),
        (t("", "AVAV"), t("style='font-kerning:none'", "AVAV")),
        (t("", "120"), t("style='font-feature-settings:&quot;onum&quot;'", "120")),
        (t("", "120"), t("style='font-variant-numeric:oldstyle-nums'", "120")),
        (half(""), half("text-spacing-trim:space-all")),
    ];
    // 和文と簡体字の代わりの書体は、同じ字を違う送りで持つ、違う家
    let han = |family: &str, delta: u16| {
        let map = cmap4(&[Segment4::new(0x76f4, 0x76f4, delta), Segment4::new(0xffff, 0xffff, 1)]);
        named_font(family, "Regular", 400).table(b"cmap", cmap(&[(3, 1, map)])).build()
    };
    let names = ["NotoSans-Regular", "MPLUS1p-Regular", "RobotoFlex.subset", "../made/SumieTestHalt-Regular"];
    let set = fonts_and(&names, &[han("Ja Han", 0x890d), han("Hans Han", 0x890f)]);
    let style = StyleDefaults { fallback_ja: &["Ja Han"], fallback_zh_hans: &["Hans Han"], ..STYLE };
    let made = |body: &str| {
        let src = svg(body);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style, ..ParseOptions::DEFAULT }, &Never).unwrap();
        let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let mut out = Vec::new();
        d.each_text_box(&set, &budget, &mut |_, b| out.push(format!("{b:?}"))).unwrap();
        let t = build_styled(&set, style, &src).unwrap();
        (texts(&t).iter().map(|n| drawn_look(&t, n)).collect::<Vec<_>>(), out)
    };
    for (one, two) in &pairs {
        for (a, b) in [(one, two), (two, one)] {
            let ((all, boxes), (own, own_boxes)) = (made(&format!("{a}{b}")), made(b));
            assert_eq!(all.len(), own.len() + made(a).0.len());
            assert_eq!(all[all.len() - own.len()..], own, "{a}{b}");
            assert_eq!(boxes[1..], own_boxes, "{a}{b}");
        }
    }
}

/// 組版の結果は、場所と倍率だけが違う同じ文で使い回す（組み直した木と、形も報告も同じ）。
#[test]
fn shaping_is_done_once_for_equal_text() {
    let work = |body: &str| {
        let src = svg(body);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never);
        let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        super::estimate(&d.unwrap(), &noto(), &budget).unwrap().work
    };
    let text = "長い文 ".repeat(200);
    let label = |x: usize, more: &str| format!("<text x='{x}' y='{x}' {more}>{text}</text>");
    let one = work(&label(1, ""));
    let many = |more: &dyn Fn(usize) -> String| work(&(0..20).map(|i| label(i, &more(i))).collect::<String>());
    for more in [
        &(|_: usize| String::new()) as &dyn Fn(usize) -> String,
        &|i| format!("transform='scale({})'", 1.0 + i as f64 / 7.0),
        &|_| "font-family='Noto Sans'".to_string(),
    ] {
        let same = many(more);
        assert!(same < one * 13, "{same} {one}");
    }
    // 大きさが違えば組み直す（書体の座標が替わりうる）
    let sizes = many(&|i| format!("font-size='{}'", 10 + i));
    assert!(sizes > one * 16, "{sizes} {one}");
    // 使い回しても、1 つずつの木と同じ字形と位置
    let both = tree(&format!("{}{}", label(1, ""), label(3, "transform='scale(2)'")));
    let alone = tree(&label(3, "transform='scale(2)'"));
    let last = |t: &Tree| {
        let n = *texts(t).last().unwrap();
        glyphs(t, &n)
    };
    assert_eq!(last(&both).len(), last(&alone).len());
    for (a, b) in last(&both).iter().zip(last(&alone)) {
        assert_eq!((a.x, a.y), (b.x, b.y));
    }
}

/// 文字を組む見積もりは、手間を木を作る段の上限で、確保を見積もりの段の上限で払う：見積もりの段の手間の上限では断らない。どちらの段の
/// 上限を超えても `Limit`（`build` も同じに断る）。
#[test]
fn text_estimate_pays_work_from_the_build_limit_and_memory_from_its_own() {
    let src = svg(&format!("<text y='9'>{}</text>", "a長い文 ".repeat(200)));
    let set = noto();
    let res = Resources::with_fonts(&set);
    let limited = |limits: Limits| {
        let opts = ParseOptions { style: STYLE, limits };
        let d = crate::doc::parse(src.as_bytes(), &opts, &Never).unwrap();
        let e = d.estimate_build_watch(&res, &Never, &mut Watch::default());
        assert_eq!(d.build(&res, &Never).err(), e.err());
        e
    };
    let full = limited(Limits::DEFAULT).unwrap();
    assert!(full.work > 100_000);
    // 公開の見積もりの手間は、`build` を呼んだときの全体：始めに走らせる見積もり（文字を組む）の分も足してある
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never).unwrap();
    let (mut own, mut paid) = (Watch::default(), Watch::default());
    d.estimate_build_watch(&res, &Never, &mut own).unwrap();
    d.build_watch(&res, &Never, &mut paid).unwrap();
    let whole = d.estimate_build(&res, &Never).unwrap();
    assert_eq!(whole, Estimate { work: full.work + own.work, ..full });
    assert!(
        own.work + paid.work <= whole.work && own.work + paid.work > full.work * 3 / 2,
        "{own:?} {paid:?} {full:?}"
    );
    assert_eq!(limited(Limits { estimate_work: 1 << 12, ..Limits::DEFAULT }), Ok(full));
    // 文字を組む見積もりの確保の山は、木を作る段の見積もりの内
    let exact = Limits {
        build_work: full.work,
        build_bytes: full.peak_bytes,
        estimate_bytes: full.peak_bytes,
        ..Limits::DEFAULT
    };
    assert_eq!(limited(exact), Ok(full));
    for (limits, resource, stage) in [
        (Limits { build_work: full.work - 1, ..exact }, Resource::Work, Stage::Build),
        (Limits { build_work: full.work / 2, ..exact }, Resource::Work, Stage::Build),
        (Limits { build_bytes: full.peak_bytes - 1, ..exact }, Resource::Memory, Stage::Build),
        (Limits { build_bytes: full.peak_bytes / 2, ..exact }, Resource::Memory, Stage::Build),
        (Limits { estimate_bytes: 1 << 12, ..exact }, Resource::Memory, Stage::EstimateBuild),
    ] {
        match limited(limits) {
            Err(Error::Limit(l)) => {
                assert_eq!((l.resource, l.stage), (resource, stage));
                assert!(l.needed > l.allowed, "{l:?}");
            }
            r => panic!("{r:?}"),
        }
    }
}

/// 文字の見積もりは、続きを節にする手間を budget に払わずに足すので、その分も中止の印を多く読む（`var()` の 4 回目のレビュー）。
#[test]
fn many_text_parts_are_polled() {
    let count = 2_000u64;
    let src = svg(&format!("<text y='9'>{}</text>", "<tspan>a</tspan>".repeat(count as usize)));
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let polls = crate::tree::build::tests::Polls::new();
    let budget = Budget::new(Stage::EstimateBuild, u64::MAX, u64::MAX, &polls);
    super::estimate(&d, &noto(), &budget).unwrap();
    let work = budget.work() + count * crate::cost::TEXT_PART;
    assert!(polls.seen() >= work, "{} < {work}", polls.seen());
}

/// 見積もりの段が、まだ描かない書き方を断り、文字のほかの分だけで上限を超える文書では組まない。
#[test]
fn the_estimate_refuses_before_building() {
    let set = noto();
    let res = Resources::with_fonts(&set);
    let estimate = |src: &str, limits: Limits| {
        let opts = ParseOptions { style: STYLE, limits };
        crate::doc::parse(src.as_bytes(), &opts, &Never).unwrap().estimate_build(&res, &Never)
    };
    let vertical = "<text style='writing-mode:sideways-lr'>a</text>";
    let refused = |body: &str| match estimate(&svg(body), Limits::DEFAULT) {
        Err(Error::Unsupported(u)) => Some(u.feature),
        r => r.map(|_| None).unwrap(),
    };
    assert_eq!(refused(vertical), Some(Feature::NotYet(Later::VerticalText)));
    assert_eq!(refused("<text direction='rtl'>&#x5d0;a</text>"), None);
    // 型紙の中のものは、使われるかがわからないので断らない（使われれば木を作る段が断る）
    let pattern = format!("<pattern id='p' width='9' height='9'>{vertical}</pattern>");
    assert_eq!(refused(&format!("{pattern}<rect width='9' height='9' fill='url(#p)'/>")), None);
    // 図だけで上限を超えていれば、断る値は図の分だけ（文字の分は足さない）で、文字のまだ描かない書き方も見ない
    let shapes = "<rect width='9' height='9'/>".repeat(200);
    let full = estimate(&svg(&shapes), Limits::DEFAULT).unwrap();
    let small = Limits { build_work: full.work / 2, ..Limits::DEFAULT };
    let long = "a長い文 ".repeat(200);
    for body in [format!("{shapes}<text>{long}</text>"), format!("{shapes}{vertical}")] {
        match estimate(&svg(&body), small) {
            Err(Error::Limit(l)) => {
                assert_eq!((l.resource, l.stage), (Resource::Work, Stage::Build));
                assert!(l.needed < full.work + 40_000, "{} {}", l.needed, full.work);
            }
            r => panic!("{r:?}"),
        }
    }
}

/// 字形はいつも非ゼロの規則で塗る（`fill-rule` は効かない。clipPath の中の `clip-rule` も）。
#[test]
fn letters_ignore_the_fill_rule() {
    let flags = |body: &str| texts(&tree(body)).iter().map(|n| n.flags & crate::tree::EVEN_ODD).collect::<Vec<_>>();
    assert_eq!(flags("<g fill-rule='evenodd'><text fill-rule='evenodd'>a</text></g>"), [0]);
    let clip = "<clipPath id='c'><text clip-rule='evenodd'>a</text></clipPath>";
    assert!(flags(&format!("{clip}<rect width='9' height='9' clip-path='url(#c)'/>")).iter().all(|&f| f == 0));
}

/// 根の viewBox の幅か高さが 0 の、大きさを中身で決める文書は、大きさだけを使い、文字の表も持たない（報告には載る）。
#[test]
fn documents_that_draw_nothing_keep_no_letters() {
    let head = "<svg xmlns='http://www.w3.org/2000/svg'";
    let of = |view: &str| build_with(&noto(), &format!("{head} {view}><text x='5' y='20'>ab</text></svg>")).unwrap();
    let (empty, drawn) = (of("viewBox='0 0 0 9'"), of(""));
    assert!(empty.nodes.is_empty() && empty.text.same_tables(&crate::tree::text::TextParts::EMPTY));
    assert_eq!((texts(&drawn).len(), drawn.text.glyphs.len()), (1, 2));
    assert_eq!(empty.report().fonts(), drawn.report().fonts());
    assert_eq!(empty.report().fonts().len(), 1);
}

/// 文字の中の要素の変形は、どの書き方でも効かず（解けない値でも断らない）、木も計算した値も変えない。
#[test]
fn inner_elements_have_no_transform() {
    let nodes = |a: &str| {
        let t = tree(&format!(
            "<g transform='scale(2)'><text x='9' y='50' transform='translate(3 4)'>a<tspan {a}>b<a {a}>c</a></tspan></text></g>"
        ));
        (t.nodes.as_slice().to_vec(), t.effects.as_slice().to_vec())
    };
    let plain = nodes("opacity='.5' clip-path='inset(0)'");
    for how in [
        "transform='rotate(10)'",
        "style='transform:rotate(10deg) translate(5%, 1em)'",
        "style='transform:inherit;transform-origin:3px 4px;transform-box:fill-box'",
        "style='transform:rotateX(30deg) perspective(9px)'",
        "style='translate:5px;rotate:9deg;scale:2'",
        "style='transform:calc(broken'",
    ] {
        assert!(nodes(&format!("opacity='.5' clip-path='inset(0)' {how}")) == plain, "{how}");
    }
}

/// 箱のない `tspan`（`display: contents`）の効果は開かず、箱も数えない。箱のある `tspan` の効果の箱は `text` 全体。
#[test]
fn boxes_of_inner_elements() {
    let effect = |body: &str| {
        let t = tree(&format!(
            "<clipPath id='c' clipPathUnits='objectBoundingBox'><path d='M0 0H1V1H0z'/></clipPath>{body}"
        ));
        let fx = t.effects.as_slice().iter().filter(|e| e.kind == crate::tree::TEMPLATE_CLIP);
        fx.map(|e| e.bbox).collect::<Vec<_>>()
    };
    let whole = boxes(&svg("<text x='10' y='50'>a<tspan>bc</tspan></text>"))[0];
    let clipped = "clip-path='url(#c)'";
    assert_eq!(effect(&format!("<text x='10' y='50' {clipped}>a<tspan>bc</tspan></text>")), [whole]);
    assert_eq!(effect(&format!("<text x='10' y='50'>a<tspan {clipped}>bc</tspan></text>")), [whole]);
    assert_eq!(effect(&format!("<text x='10' y='50'>a<tspan display='contents' {clipped}>bc</tspan></text>")), []);
    let nested = format!("<text x='10' y='50'>a<tspan display='contents'><tspan {clipped}>bc</tspan></tspan></text>");
    assert_eq!(effect(&nested), [whole]);
}

/// 写すとあふれる子の箱は、外の要素の箱に足さない（木に NaN・±∞ を入れない）。文字も図形も同じ。
#[test]
fn boxes_that_overflow_are_not_added() {
    for shape in
        ["<text transform='scale(1e308 1)' y='9'>ab</text>", "<rect transform='scale(1e308 1)' width='9' height='9'/>"]
    {
        let boxes = |more: &str| {
            let t = tree(&format!(
                "<filter id='f'><feOffset/></filter><g filter='url(#f)'>{shape}{more}</g><rect width='1' height='1'/>"
            ));
            t.effects.as_slice().iter().map(|e| e.bbox).collect::<Vec<_>>()
        };
        assert!(boxes("").iter().all(Rect::is_empty), "{shape}");
        let near = boxes("<rect x='2' y='3' width='4' height='5'/>");
        assert_eq!(near[..], [Rect { x0: 2.0, y0: 3.0, x1: 6.0, y1: 8.0 }], "{shape}");
        // 線の箱も同じ
        let edges = |shapes: &str| {
            let t = tree(&format!("<g stroke='red' style='clip-path:inset(0) stroke-box'>{shapes}</g>"));
            let e = t.effects.as_slice().iter().find(|e| e.kind == crate::tree::TEMPLATE_SHAPE).unwrap();
            t.nodes.as_slice()[e.template as usize].bounds
        };
        let small = "<rect x='2' y='3' width='4' height='5'/>";
        assert_eq!(edges(&format!("{shape}{small}")), edges(small), "{shape}");
        assert!(edges(small).has_area());
    }
}

/// 幅のない字だけの `text` の箱は、直角に回しても、計算の誤差の幅を持たない。
#[test]
fn turned_boxes_stay_thin() {
    for size in ["10", "33.3", "71.7"] {
        for turn in ["0", "90", "180", "270", "-90"] {
            let body = format!("<text x='30' y='20' font-size='{size}' rotate='{turn}'>\u{ad}</text>");
            let b = boxes(&svg(&body))[0];
            assert!(!b.has_area() && !b.is_empty(), "{body}：{b:?}");
        }
    }
}

/// feImage の参照先の見える矩形は、`text` 全体の外接矩形を、`text` の線の太さの全部だけ広げたもの。
#[test]
fn image_targets_see_the_whole_text() {
    let seen = |text: &str| {
        let t = tree(&format!(
            "<filter id='f'><feImage href='#t'/></filter>{text}<rect width='90' height='90' filter='url(#f)'/>"
        ));
        let x = t.templates.as_slice().iter().find(|x| x.kind == crate::tree::TEMPLATE_IMAGE).unwrap();
        assert_eq!(x.vis_all, 0);
        x.region
    };
    let b = boxes(&svg("<text x='10' y='50'>abc</text>"))[0];
    let grown = |by: f64| [b.x0 - by, b.y0 - by, b.x1 + by, b.y1 + by];
    let two = boxes(&svg("<text x='10' y='50'>a<tspan>bc</tspan></text>"))[0];
    assert_eq!(seen("<text id='t' x='10' y='50'>abc</text>"), grown(0.0));
    assert_eq!(seen("<text id='t' x='10' y='50' stroke='red' stroke-width='3'>abc</text>"), grown(3.0));
    assert_eq!(
        seen("<text id='t' x='10' y='50'>a<tspan stroke='red' stroke-width='3'>bc</tspan></text>"),
        [two.x0, two.y0, two.x1, two.y1]
    );
    // 面積のない箱は、線があっても足さない
    let none = seen("<text id='t' x='10' y='50' font-size='0' stroke='red' stroke-width='3'>abc</text>");
    assert!(none[0] >= none[2] && none[1] >= none[3], "{none:?}");
    let moved = seen("<g id='t' transform='translate(7 0)'><text x='10' y='50'>abc</text></g>");
    assert_eq!(moved, [b.x0 + 7.0, b.y0, b.x1 + 7.0, b.y1]);
}

/// 文字を組む見積もりは、文字のある所だけをたどる：大きな図に題字を 1 つ足しても、図の分の手間は増えない。輪になる参照・型紙の中の
/// 文字・`use` の先の文字は、木を作る段と同じにたどる（漏れがあれば [`build_with`] が見つける）。
#[test]
fn estimate_walks_only_where_text_is() {
    let work = |body: &str| {
        let src = svg(body);
        let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never);
        let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        super::estimate(&d.unwrap(), &noto(), &budget).unwrap().work
    };
    // 2^12 個に展開する図（節は 30 個ほど）
    let mut picture = String::from("<defs><g id='g0'><rect width='1' height='1'/></g>");
    for i in 1..=12 {
        let to = i - 1;
        picture += &format!("<g id='g{i}'><use href='#g{to}'/><use href='#g{to}'/></g>");
    }
    picture += "</defs><use href='#g12'/>";
    let title = "<text y='9'>title</text>";
    let (with, alone) = (work(&format!("{title}{picture}")), work(title));
    assert!(with < alone + 60_000, "{with} {alone}");
    for body in [
        "<g id='a'><use href='#b'/><text y='9'>x</text></g><g id='b'><use href='#a'/><text y='9'>y</text></g>",
        "<defs><text id='t' y='9'>x</text><g id='u'><use href='#t'/></g></defs><g><use href='#u'/></g>",
        "<filter id='f'><feImage href='#t'/></filter><defs><text id='t' y='9'>x</text></defs>\
         <rect width='9' height='9' filter='url(#f)'/>",
        "<filter id='f'><feImage href='#u'/></filter><defs><g id='u'><use href='#t'/></g><text id='t' y='9'>x</text></defs>\
         <rect width='9' height='9' filter='url(#f)'/>",
        "<pattern id='p' width='9' height='9' patternUnits='userSpaceOnUse'><use href='#t'/></pattern>\
         <defs><text id='t' y='9' fill='url(#q)'>x</text></defs><rect width='9' height='9' fill='url(#p)'/>",
        "<symbol id='s'><switch><text y='9'>x</text><text y='9'>y</text></switch></symbol><use href='#s'/>",
    ] {
        let t = tree(body);
        assert!(!t.text.glyphs.is_empty(), "{body}");
    }
}

/// `font-size-adjust: from-font` は、書いた要素の書体で数に直してから受け継ぐ：違う書体の子は、書いた要素の書体の計量（Noto Sans の
/// x の高さ 0.536）を数で書いたのと同じ大きさになる。同じ文でも、書いた要素の書体が違えば組み直す。
#[test]
fn from_font_is_settled_where_it_is_written() {
    let set = fonts(&["NotoSans-Regular", "SedgwickAveDisplay-Regular"]);
    let grad = "<linearGradient id='g'><stop stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient>";
    // 塗りの箱の高さと、字の位置
    let of = |body: &str| {
        let t = build_with(&set, &svg(&format!("{grad}<g fill='url(#g)'>{body}</g>"))).unwrap();
        let n = texts(&t);
        let heights: Vec<f64> = t.paints.as_slice().iter().map(|p| p.to_node.d).collect();
        let xs: Vec<Vec<f64>> = n.iter().map(|n| glyphs(&t, n).iter().map(|g| g.x).collect()).collect();
        (heights, xs)
    };
    let hand = "font-size:40px;font-family:Sedgwick Ave Display";
    let text = |style: &str| format!("<text y='50' style='{hand};{style}'>nnn</text>");
    let number = of(&text("font-size-adjust:0.536"));
    assert_ne!(number.0, of(&text("")).0);
    let from = "font-family:Noto Sans;font-size-adjust:from-font";
    // 祖先に書いた形・`text` に書いた形・間の要素を挟んだ形
    assert_eq!(of(&format!("<g style='{from}'>{}</g>", text(""))), number);
    assert_eq!(of(&format!("<text y='50' style='{from}'><tspan style='{hand}'>nnn</tspan></text>")), number);
    assert_eq!(of(&format!("<g style='{from}'><g style='{hand}'>{}</g></g>", text(""))), number);
    // 自分で書けば、自分の書体の計量なので変わらない
    assert_eq!(of(&text("font-size-adjust:from-font")), of(&text("")));
    let both = of(&format!("{}<g style='{from}'>{}</g>{}", text(""), text(""), text("font-size-adjust:from-font")));
    let usual = of(&text(""));
    assert_eq!(both.0, [usual.0[0], number.0[0], usual.0[0]]);
}

/// つながる文字は、文書から組んでも、つなぎの形になる：要素や大きさが替わってもつながり、`x` で置き直した字の前で切れる。
#[test]
fn joined_letters_take_their_forms() {
    use sumie_testkit::font_gen::glyph::simple;
    use sumie_testkit::font_gen::item::char_font;
    use sumie_testkit::font_gen::ot::{LayoutSpec, Lookup, Script, Spec, Sub};
    // 字形 g の箱は、幅が 10 g。字は 1 と 2、形 k の字形は 10 k ＋ 字の番号
    let boxed = |g: i16| simple(&[&[(0, 0, true), (0, 400, true), (10 * g, 400, true), (10 * g, 0, true)]]);
    let more: String = (0..42u32).filter_map(|k| char::from_u32(0xf0000 + k)).collect();
    let all: Vec<Vec<u8>> = (0..48).map(boxed).collect();
    let forms: Vec<([u8; 4], Vec<u16>)> =
        (0..).zip([*b"fina", *b"init", *b"isol", *b"medi"]).map(|(k, tag)| (tag, vec![k])).collect();
    let to = |k: u16| Lookup::new(1, vec![Sub::Single(vec![(1, 10 * k + 1), (2, 10 * k + 2)])]);
    let mut gsub = LayoutSpec::simple(&forms, (1..5).map(to).collect());
    let default = gsub.scripts[0].default.clone();
    gsub.scripts = [*b"mong", *b"phag"].map(|tag| Script { tag, default: default.clone(), langs: vec![] }).to_vec();
    let font = char_font("Joined", "Regular", 400, &format!("ᠠꡀ{more}")).with_glyf(&all, false);
    let set = fonts_and(&[], &[Spec { gsub: Some(gsub), ..Spec::default() }.tables(font).build()]);
    let look = |body: &str| -> Vec<u32> {
        let src = svg(&format!("<text y='50' font-family='Joined' font-size='10'>{body}</text>"));
        let t = build_with(&set, &src).unwrap();
        let wide = |g: &GlyphItem| {
            let (_, path) = t.outline(g.outline).unwrap();
            (path.coords.iter().step_by(2).fold(0.0, |a, &x| if x > a { x } else { a }) * 100.0).round() as u32
        };
        texts(&t).iter().flat_map(|n| glyphs(&t, n).iter().map(wide).collect::<Vec<_>>()).collect()
    };
    let [fina, init, isol, medi] = [11, 21, 31, 41];
    for (body, want) in [
        ("ᠠ", vec![isol]),
        ("ᠠᠠᠠ", vec![init, medi, fina]),
        ("ꡀꡀ", vec![init + 1, fina + 1]),
        ("ᠠ<tspan fill='red'>ᠠ</tspan>ᠠ", vec![init, medi, fina]),
        ("ᠠ<tspan font-size='20'>ᠠ</tspan>ᠠ", vec![init, medi, fina]),
        ("ᠠ<tspan x='50'>ᠠ</tspan>ᠠ", vec![isol, init, fina]),
        // 0 は、空白の字形（輪郭がない）
        ("ᠠ ᠠ", vec![isol, 0, isol]),
        ("ᠠ&#x200d;", vec![init]),
    ] {
        assert_eq!(look(body), want, "{body}");
    }
}

/// 飾りの線は、下線と上線が字の前、取り消し線が字の後の節になり、線をいちばん近くで書いた要素の塗りを使う。
#[test]
fn decoration_lines_become_nodes() {
    let t = tree(
        "<text x='5' y='50' font-size='20' fill='red' text-decoration='underline'>ab\
         <tspan fill='blue'>c</tspan><tspan fill='lime' text-decoration='line-through'>d</tspan></text>",
    );
    let n = texts(&t);
    let color = |n: &PathNode| (n.fill[0] > 0.0, n.fill[1] > 0.0, n.fill[2] > 0.0);
    let (red, lime, blue) = ((true, false, false), (false, true, false), (false, false, true));
    assert_eq!(n.iter().map(color).collect::<Vec<_>>(), [red, red, red, blue, lime, lime, lime]);
    // 部品の置き場（四角の左下）：下線はベースラインの下、取り消し線は上
    assert!((50.0..54.0).contains(&glyphs(&t, &n[0])[0].y));
    assert!((40.0..48.0).contains(&glyphs(&t, &n[6])[0].y));
    // 点線は、点ごとの部品にする
    let dots = |len: &str| {
        let t = tree(&format!(
            "<text font-size='20' textLength='{len}' lengthAdjust='spacingAndGlyphs' \
             style='text-decoration:underline dotted'>aaaaaaaaaa</text>"
        ));
        glyphs(&t, &texts(&t)[0]).len()
    };
    assert!(dots("100") > 10);
}

/// 縦書き：`y` から下へ進み、既定ではラテン文字を寝かせ、`text-orientation: upright` では立てて真ん中を `x` に置く。`x` は字の並ぶ線の位置。
#[test]
fn vertical_text_runs_down() {
    let one = |style: &str, more: &str| {
        let t = tree(&format!(
            "<text x='50' y='10' font-size='20' style='writing-mode:vertical-rl;{style}' {more}>aba</text>"
        ));
        let n = texts(&t)[0];
        let g = glyphs(&t, &n).to_vec();
        let l = t.text.linears.as_slice()[g[0].linear.0 as usize].0;
        (g, l)
    };
    let (g, l) = one("", "");
    assert!(g[0].x == g[1].x && g[0].x < 50.0 && g[0].y == 10.0 && g[1].y > 15.0 && g[2].y > g[1].y);
    // 右は下へ、上は右へ向く
    assert_eq!(l.map(|v| v + 0.0), [0.0, 20.0, 20.0, 0.0]);
    let (g, l) = one("text-orientation:upright", "");
    assert!(g[0].x > 40.0 && g[0].x < 50.0 && g[0].y > 20.0 && g[1].y > g[0].y + 20.0);
    assert_eq!(l.map(|v| v + 0.0), [20.0, 0.0, 0.0, -20.0]);
    let (g, _) = one("text-orientation:sideways", "text-anchor='end'");
    assert!(g[0].x == 50.0 && g[0].y < 0.0 && g[2].y < 10.0);
}

/// 道に沿う文字：字の真ん中を道に置いて、道の向きに回す。はみ出す字は出ず、後ろの字は道の終わりから続く。道がなければ中の字は出ない。
#[test]
fn text_follows_a_path() {
    let one = |defs: &str, body: &str| {
        let t = tree(&format!("<defs>{defs}</defs><text font-size='10'>{body}</text>"));
        let mut out = Vec::new();
        for n in texts(&t) {
            for g in glyphs(&t, &n) {
                out.push((
                    g.x,
                    g.y,
                    t.text.linears.as_slice()[g.linear.0 as usize].0.map(|v| (v * 1e6).round() / 1e6 + 0.0),
                ));
            }
        }
        out
    };
    let down = "<path id='p' d='M30 10V60' pathLength='5'/>";
    let g = one(down, "<textPath href='#p'>aba</textPath>");
    assert_eq!(g.len(), 3);
    assert!(g.iter().all(|g| (g.0 - 30.0).abs() < 0.02 && g.2 == [0.0, 10.0, 10.0, 0.0]), "{g:?}");
    assert!((g[0].1 - 10.0).abs() < 0.02 && g[1].1 > 14.0 && g[2].1 > g[1].1);
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.02, "{a} {b}");
    for offset in ["50%", "2.5", "+2.5e0"] {
        near(one(down, &format!("<textPath href='#p' startOffset='{offset}'>a</textPath>"))[0].1, 35.0);
    }
    // 計算と変数（割合は道の長さから。2.5 は `pathLength` の 5 の半分）
    for (offset, y) in [("calc(20% + 1px)", 30.0), ("var(--o)", 35.0), ("calc(var(--o) - 2px)", 15.0)] {
        let body = format!("<textPath style='--o:50%' href='#p' startOffset='{offset}'>a</textPath>");
        near(one(down, &body)[0].1, y);
    }
    // 道の外の字は出ない。`x` は道に沿うずれ
    assert_eq!(one(down, "<textPath href='#p'>aaaaaaaaaaaaaaaaaaaa</textPath>").len(), 9);
    let shifted =
        tree(&format!("<defs>{down}</defs><text x='7' y='9' font-size='10'><textPath href='#p'>a</textPath></text>"));
    near(glyphs(&shifted, &texts(&shifted)[0])[0].y, 17.0);
    // 後ろの字
    let g = one(down, "<textPath href='#p'>a</textPath>b");
    near(g[1].0, 30.0);
    near(g[1].1, 60.0);
    // 道の変形・`path` 属性・裏返し
    near(one("<path id='p' d='M30 10V60' transform='translate(5 1)'/>", "<textPath href='#p'>a</textPath>")[0].0, 35.0);
    near(one(down, "<textPath href='#p' path='M3 4H90'>a</textPath>")[0].0, 3.0);
    let g = one(down, "<textPath href='#p' side='right'>a</textPath>")[0];
    assert!((g.1 - 60.0).abs() < 0.02 && g.2 == [0.0, -10.0, -10.0, 0.0], "{g:?}");
    // 決まらない道
    for defs in [
        "",
        "<rect id='p' width='9' height='9'/>",
        "<path id='p'/>",
        "<path id='p' d='M1 1'/>",
        "<path id='p' d='M1 1H1e300'/>",
    ] {
        assert_eq!(one(defs, "<textPath href='#p'>a</textPath>").len(), 0, "{defs}");
    }
    assert_eq!(one("", "<textPath href='#p'>a</textPath>b")[0].1.round(), 0.0);
    assert_eq!(
        one("<path id='p' d='M1 1H99' pathLength='0'/>", "<textPath href='#p' startOffset='1'>a</textPath>").len(),
        0
    );
}

/// 基準線の指定：字は、種類と書体の高さで決まる分だけ上下に動く。`baseline-shift` は中の要素へ積もる。
#[test]
fn text_moves_to_its_baseline() {
    let at = |attrs: &str, body: &str| {
        let t = tree(&format!("<text y='50' font-size='20' {attrs}>{body}</text>"));
        let mut out = Vec::new();
        for n in texts(&t) {
            out.extend(glyphs(&t, &n).iter().map(|g| g.y - 50.0));
        }
        out
    };
    let one = |attrs: &str| at(attrs, "a")[0];
    let span = |attrs: &str| at("", &format!("<tspan {attrs}>a</tspan>"))[0];
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.6, "{a} {b}");
    assert_eq!(one(""), one("dominant-baseline='alphabetic'"));
    let (top, bottom) = (one("dominant-baseline='text-before-edge'"), one("dominant-baseline='ideographic'"));
    assert!(top > 10.0 && bottom < 0.0);
    near(one("dominant-baseline='central'"), (top + bottom) / 2.0);
    near(one("dominant-baseline='hanging'"), top * 0.8);
    near(one("dominant-baseline='mathematical'"), top * 0.5);
    let middle = one("dominant-baseline='middle'");
    assert!(middle > 1.0 && middle < top / 2.0);
    near(span("alignment-baseline='middle'"), middle);
    assert_eq!(one("alignment-baseline='middle'"), one(""));
    // ずれ：正は上。割合は文字の大きさから。中へ積もる
    near(span("baseline-shift='5'"), -5.0);
    near(span("baseline-shift='-50%'"), 10.0);
    near(span("baseline-shift='calc(1em - 5px)'"), -15.0);
    near(one("baseline-shift='5'"), -5.0);
    let rise = span("baseline-shift='super'");
    near(rise, (bottom - top) / 2.0);
    // `tspan` の中のずれは整数の px に寄る（ちょうど .5 は下へ）
    assert!((span("baseline-shift='sub'") + rise).abs() < 1.1);
    let g = at("", "a<tspan baseline-shift='super'>a<tspan baseline-shift='5'>a</tspan></tspan>a");
    near(g[1], rise);
    near(g[2], rise - 5.0);
    assert_eq!((g[0], g[3]), (0.0, 0.0));
}
