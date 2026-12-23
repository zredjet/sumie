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

use crate::budget::{Budget, CANCEL_INTERVAL};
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
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/");
    let read = |(k, n): (u8, &&str)| FontSource {
        key: FontKey([k; 32]),
        data: Arc::new(std::fs::read(format!("{dir}{n}.ttf")).unwrap()),
    };
    let sources: Vec<FontSource> = (0u8..).zip(names).map(read).collect();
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
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never)?;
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
    match build_with(&noto(), &svg(body)) {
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
    let vertical = "<text style='writing-mode:vertical-rl'>a</text>";
    assert_eq!(later(vertical), Later::VerticalText);
    let unused = format!("<mask id='m'>{vertical}</mask><rect width='9' height='9'/>");
    assert_eq!(tree(&unused).nodes.as_slice().iter().filter(|n| n.shape == SHAPE_GLYPHS).count(), 0);
    let used = format!("<mask id='m'>{vertical}</mask><rect width='9' height='9' mask='url(#m)'/>");
    assert_eq!(later(&used), Later::VerticalText);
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
fn a_letter_without_width_counts_only_when_turned() {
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

/// 長い id の塗りを続きごとに解く手間も、見積もりに入る（[`build_with`] が比べる。1 回目のレビュー）。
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

/// 中身のない文字の filter（描く字の節がなくても、領域を塗るもの）を描くか。どれも Chrome 159 の絵から：`text` は箱に面積があれば描く
/// （隠れた字・残る空白・書体にない字でも）。`tspan`・`a` は、中に見える字（幅のない字も。大きさ 0 の字は除く）があれば描く。
#[test]
fn filters_of_empty_letters_follow_the_boxes() {
    let count = |body: &str| {
        let t = tree(&format!(
            "<filter id='f' filterUnits='userSpaceOnUse' width='90' height='90'><feFlood/></filter>{body}"
        ));
        t.ops.as_slice().iter().filter(|o| o.kind == OP_FILTER_BEGIN).count()
    };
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
    let src = "<svg xmlns='http://www.w3.org/2000/svg'><text x='3' y='20'>ab</text></svg>";
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never).unwrap();
    let t = d.build_watch(&Resources::with_fonts(&noto()), &Never, &mut Watch::default()).unwrap();
    let s = t.size();
    assert!(near(s.width, 14.76) && (s.height - 22.93).abs() < 1e-9, "{s:?}");
}

/// 描く段は、まだ字形の並びを描かない（単位 P まで）：木は作れて、描く段の見積もりが断る。描く字のない木は断らない。
#[test]
fn drawing_waits_for_the_next_stage() {
    let estimate = |body: &str| tree(body).estimate(&crate::RenderOptions::DEFAULT, &Never);
    match estimate("<text y='9'>a</text>") {
        Err(Error::Unsupported(u)) => assert_eq!(u.feature, Feature::NotYet(Later::Text)),
        r => panic!("{r:?}"),
    }
    assert!(estimate("<text y='9'> </text><rect width='9' height='9'/>").is_ok());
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
    let later = "<pattern id='p' width='9' height='9'><text>\u{5d0}\u{e000}a</text></pattern><rect width='0' height='9' fill='url(#p)'/>";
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

/// 組んだ `text` の覚えの鍵は、形を決めるものを 1 つも落とさない：似た 2 つを並べても、後ろのものは、それだけの木と同じ。
#[test]
fn known_blocks_are_told_apart() {
    let t = |attrs: &str, body: &str| format!("<text y='50' {attrs}>{body}</text>");
    let scaled = |k: &str| format!("<g transform='scale({k})'>{}</g>", t("", "abc"));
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
    ];
    // 節ごとの、箱と、字の形・線形の変形・位置
    let look = |t: &Tree, n: &PathNode| {
        let of = |g: &GlyphItem| (t.outline(g.outline).map(|o| (o.0.bounds, o.0.synth)), t.linear(g.linear), g.x, g.y);
        (n.bounds, n.transform, glyphs(t, n).iter().map(of).collect::<Vec<_>>())
    };
    for (one, two) in &pairs {
        for (a, b) in [(one, two), (two, one)] {
            let (both, alone) = (tree(&format!("{a}{b}")), tree(b));
            let (all, own) = (texts(&both), texts(&alone));
            let first = tree(a);
            assert_eq!(all.len(), own.len() + texts(&first).len());
            let last: Vec<_> = all[all.len() - own.len()..].iter().map(|n| look(&both, n)).collect();
            assert_eq!(last, own.iter().map(|n| look(&alone, n)).collect::<Vec<_>>(), "{a}{b}");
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
        let e = d.estimate_build(&res, &Never);
        assert_eq!(d.build(&res, &Never).err(), e.err());
        e
    };
    let full = limited(Limits::DEFAULT).unwrap();
    assert!(full.work > 100_000);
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
