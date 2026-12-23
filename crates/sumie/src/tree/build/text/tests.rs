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
use crate::style::{ParseOptions, StyleDefaults};
use crate::text::GlyphItem;
use crate::tree::{HAS_FILL, HAS_STROKE, OP_PAINT, OP_POP, OP_PUSH, PathNode, SHAPE_GLYPHS, Tree};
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
    let d = crate::doc::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never).unwrap();
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = Vec::new();
    d.each_text_box(&noto(), &budget, &mut |_, [b, _]| out.push(b)).unwrap();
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

/// 文字を組む見積もりは、木を作る段の上限で払う：見積もりの段の上限では断らず、木を作る段の上限を超えれば `Limit`（`build` も同じに断る）。
#[test]
fn text_estimate_pays_from_the_build_limits() {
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
    assert_eq!(limited(Limits { estimate_work: 1 << 12, estimate_bytes: 1 << 12, ..Limits::DEFAULT }), Ok(full));
    let exact = Limits { build_work: full.work, build_bytes: full.peak_bytes, ..Limits::DEFAULT };
    assert_eq!(limited(exact), Ok(full));
    for (limits, resource) in [
        (Limits { build_work: full.work - 1, ..exact }, Resource::Work),
        (Limits { build_work: full.work / 2, ..exact }, Resource::Work),
        (Limits { build_bytes: full.peak_bytes - 1, ..exact }, Resource::Memory),
        (Limits { build_bytes: full.peak_bytes / 2, ..exact }, Resource::Memory),
    ] {
        match limited(limits) {
            Err(Error::Limit(l)) => assert_eq!((l.resource, l.stage), (resource, Stage::Build)),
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
