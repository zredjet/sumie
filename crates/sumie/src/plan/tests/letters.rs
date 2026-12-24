//! 字形の並びの節（`plan::text`）の試験：型の数えと、実際に置いた辺の数えを直に比べる（文書の全体で比べると、ほかの項の余裕に隠れる）。

use std::sync::Arc;

use sumie_testkit::chacha::ChaCha;

use super::super::text::{PlanGlyph, PlanShape};
use super::super::{CELLS_PER_EDGE, edges_box, item_bounds};
use super::*;
use crate::raster::{Edge, ONE, PixelBox};
use crate::style::{ParseOptions, StyleDefaults};
use crate::{FontKey, FontLimits, FontSet, FontSource, RenderLimits, Resources};

fn noto() -> FontSet {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/NotoSans-Regular.ttf");
    let data = Arc::new(std::fs::read(path).unwrap());
    FontSet::new(&[FontSource { key: FontKey([1; 32]), data }], &FontLimits::DEFAULT, &Never).unwrap()
}

/// 90 × 90 の文書の木（書体は Noto Sans・40 px）。
fn tree_of(fonts: &FontSet, body: &str) -> crate::tree::Tree {
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"90\" height=\"90\">{body}</svg>");
    let style = StyleDefaults { font_family: "Noto Sans", font_size: 40.0, ..StyleDefaults::USVG };
    let doc = crate::doc::parse(svg.as_bytes(), &ParseOptions { style, ..ParseOptions::DEFAULT }, &Never).unwrap();
    doc.build(&Resources::with_fonts(fonts), &Never).unwrap()
}

const OPEN: RenderOptions = RenderOptions {
    limits: RenderLimits { estimate_work: u64::MAX, ..RenderLimits::DEFAULT },
    ..RenderOptions::DEFAULT
};

/// 見積もりの数えと、計画と、計画の段の実際の払いと確保の山。
fn planned(fonts: &FontSet, body: &str) -> (RenderEstimate, Totals, Plan, crate::doc::Watch) {
    let t = tree_of(fonts, body);
    let (est, _, tot) = t.estimate_with(&OPEN, Quality::DEFAULT, &Never).unwrap();
    let mut w = crate::doc::Watch::default();
    let plan = t.plan_watch(&OPEN, Quality::DEFAULT, &Never, &mut w).unwrap();
    assert!(w.work <= est.plan.work && w.peak <= est.plan.peak_bytes, "{body}：{w:?} {est:?}");
    assert!(plan.held_bytes() <= est.plan.result_bytes, "{body}");
    (est, tot, plan, w)
}

/// 型の数え（セル・行・交わり）は、どこに置いて、どの箱で切った実際の数えも下回らない。置いた箱は、ずらした辺の箱に等しい。
#[test]
fn shape_counts_cover_every_place() {
    let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let mut r = ChaCha::from_u64(7);
    let mut close = [0u32; 3];
    for _ in 0..4_000 {
        let long = [40, 300, 3_000, 40_000][r.below(4) as usize];
        let at = |r: &mut ChaCha| (r.below(2 * long + 1) as i64 - long as i64) as i32;
        let mut edges = Vec::new();
        for _ in 0..r.range(1, 4) {
            let (p, q) = ([at(&mut r), at(&mut r)], [at(&mut r), at(&mut r)]);
            if p[1] != q[1] {
                let (a, z) = if p[1] < q[1] { (p, q) } else { (q, p) };
                edges.push(Edge { x0: a[0], y0: a[1], x1: z[0], y1: z[1], dir: 1 });
            }
        }
        if edges.is_empty() {
            continue;
        }
        let shape = PlanShape::of(&edges, 0, &b).unwrap();
        let quarter = (ONE / 4) as i32;
        let g = PlanGlyph { shape: 0, x: at(&mut r) / quarter * quarter, y: at(&mut r) / quarter * quarter };
        let mut room = [Edge { x0: 0, y0: 0, x1: 0, y1: 0, dir: 0 }; 8];
        let paid = b.work();
        let moved = g.shift(&edges, &mut room, &b).unwrap().to_vec();
        assert_eq!(b.work() - paid, edges.len() as u64 * cost::GLYPH_EDGE);
        assert_eq!(shape.placed_box(&g), edges_box(&moved, &b).unwrap().0, "{edges:?} {g:?}");
        let (x, y) = (i64::from(at(&mut r)) / ONE, i64::from(at(&mut r)) / ONE);
        let whole = PixelBox { x0: -1 << 22, y0: -1 << 22, x1: 1 << 22, y1: 1 << 22 };
        let cut = PixelBox { x0: x, y0: y, x1: x + 1 + r.below(200) as i64, y1: y + 1 + r.below(200) as i64 };
        for bbox in [whole, cut] {
            let sum = moved.iter().fold([0u64; 3], |s, e| {
                let (rows, cells, crossings) = item_bounds(e, &bbox);
                [s[0] + cells, s[1] + rows, s[2] + crossings]
            });
            let kept = [shape.cells, shape.edge_rows, shape.crossings];
            for k in 0..3 {
                assert!(sum[k] <= kept[k], "{k}：{} > {}：{edges:?} {g:?} {bbox:?}", sum[k], kept[k]);
                close[k] += u32::from(sum[k] * 10 >= kept[k] * 9);
            }
        }
    }
    // 数えが、いつもゆるすぎるわけではない
    assert!(close.iter().all(|&n| n > 200) && CELLS_PER_EDGE > 0, "{close:?}");
}

/// 要る範囲の外の字は、型も置いた字も作らない。型は字の数でなく、字の種類の数だけ。
#[test]
fn only_reachable_letters_make_shapes() {
    let f = noto();
    let (_, tot, plan, _) = planned(&f, "<text x=\"10 40 900 950 1000\" y=\"60\">agRag</text>");
    assert_eq!((tot.shapes, tot.glyphs), (2, 2));
    assert_eq!((plan.text.shapes.as_slice().len(), plan.text.glyphs.as_slice().len()), (2, 2));
    let (_, tot, plan, _) = planned(&f, "<text font-size=\"5\" y=\"60\" stroke=\"red\">agagagagag</text>");
    assert_eq!((tot.shapes, tot.glyphs), (4, 20));
    assert_eq!(plan.text.shapes.as_slice().len(), 4);
}

/// 字 1 つずつの歩きを払い、番号を付ける並べ替えの確保も見積もりに入る（描く所にかからない字だけの文書で見る）。
#[test]
fn every_letter_is_paid_for() {
    let f = noto();
    let of = |n: usize| {
        let (est, _, _, w) = planned(&f, &format!("<text x=\"900\" font-size=\"1\">{}</text>", "a".repeat(n)));
        (est.plan, w)
    };
    let ((few, fw), (many, mw)) = (of(100), of(20_100));
    assert!(many.work - few.work >= 20_000 * cost::GLYPH_MAKE && mw.work - fw.work >= 20_000 * cost::GLYPH_MAKE);
    // 組の番号と、並べ替えの鍵とその一時の領域
    assert!(mw.peak - fw.peak >= 20_000 * 24, "{} {}", fw.peak, mw.peak);
}

/// タイルを描く順が見積もりと計画で違っても、計画の作る型の数は見積もりの内。
#[test]
fn shapes_do_not_leak_between_tiles() {
    let f = noto();
    let text = |rest: &str| format!("<text x=\"2\" y=\"40\" stroke=\"red\" {rest}>ag</text>");
    let tile = |id: &str, rest: &str| {
        format!(
            "<pattern id=\"{id}\" width=\"60\" height=\"60\" patternUnits=\"userSpaceOnUse\">{}</pattern>",
            text(rest)
        )
    };
    let rect = |id: &str, rest: &str| format!("<rect width=\"90\" height=\"90\" fill=\"url(#{id})\" {rest}/>");
    let mut most = 0;
    for (first, second) in [("a", "b"), ("b", "a")] {
        for hide in ["fill-opacity=\"0\"", "x=\"200\"", "opacity=\"0\"", "transform=\"scale(0)\""] {
            for tail in ["", "stroke-width=\"3\""] {
                let body = format!(
                    "{}{}{}{}{}{}",
                    tile("a", ""),
                    tile("b", "stroke-width=\"3\""),
                    rect(first, hide),
                    rect(second, ""),
                    rect(first, ""),
                    text(tail)
                );
                let (_, tot, plan, _) = planned(&f, &body);
                let made = plan.text.shapes.as_slice().len() as u64;
                assert!(made <= tot.shapes, "{made} > {}：{body}", tot.shapes);
                most = most.max(made);
            }
        }
    }
    // 仕事（描く木とタイル 2 つ）ごとに、塗りと線の 2 字ずつ
    assert_eq!(most, 12);
}

/// 範囲の見積もり自身の払いは、文字のある文書でも、見積もりが `estimate_work` と比べる上限（`region_self`）の内。
#[test]
fn text_region_estimates_fit_their_own_bound() {
    let f = noto();
    let many = "gaS".repeat(300);
    for body in [
        format!("<text font-size=\"1\" y=\"60\">{many}</text>"),
        format!("<text font-size=\"1\" y=\"60\" stroke=\"red\" rotate=\"9\">{many}</text>"),
        "<text font-size=\"300\" y=\"90\" stroke=\"red\">ga</text>".to_owned(),
        "<text font-size=\"300\" y=\"90\" stroke=\"red\" stroke-width=\".2\">ga</text>".to_owned(),
    ] {
        let (_, tot, plan, _) = planned(&f, &body);
        for rect in [
            PixelRect { x: 0, y: 0, width: 90, height: 90 },
            PixelRect { x: 30, y: 20, width: 31, height: 46 },
            PixelRect { x: 89, y: 89, width: 1, height: 1 },
        ] {
            let mut w = crate::doc::Watch::default();
            plan.estimate_region_watch(rect, &Never, &mut w).unwrap();
            assert!(w.work <= tot.region_self, "{} > {}：{body}", w.work, tot.region_self);
        }
    }
}

/// 範囲を描く段の払いは、その範囲の見積もりの内（描く段は、範囲の見積もりを上限にして描く）：範囲の外の字を見る分と、範囲を
/// 塗りつぶす字の塗りの色の分。
#[test]
fn regions_are_drawn_within_their_estimates() {
    let f = noto();
    let stops: String =
        (0..200).map(|i| format!("<stop offset=\"{}\" stop-color=\"#{:03x}\"/>", f64::from(i) / 200.0, i)).collect();
    let paint = format!("<radialGradient id=\"g\" color-interpolation=\"linearRGB\">{stops}</radialGradient>");
    for (body, rect) in [
        (format!("<text font-size=\"2\" y=\"4\">{}</text>", "a".repeat(60)), [80, 80, 1, 1]),
        (format!("<text font-size=\"2\" y=\"4 80\" stroke=\"red\">{}</text>", "a".repeat(3_000)), [80, 0, 9, 1]),
        (format!("{paint}<text x=\"-150\" y=\"300\" font-size=\"4000\" fill=\"url(#g)\">I</text>"), [0, 0, 90, 90]),
        (format!("{paint}<text x=\"-3\" y=\"120\" font-size=\"250\" fill=\"url(#g)\">I</text>"), [25, 0, 12, 90]),
        (format!("{paint}<text x=\"-3\" y=\"120\" font-size=\"250\" fill=\"url(#g)\">I</text>"), [0, 0, 90, 90]),
    ] {
        let (_, _, plan, _) = planned(&f, &body);
        let [x, y, width, height] = rect;
        let mut px = vec![0u8; (width * height * 4) as usize];
        let mut out = PixmapMut::new(&mut px, width, height, width as usize * 4).unwrap();
        let drawn = plan.render_region(PixelRect { x, y, width, height }, &mut out, &Never);
        assert!(drawn.is_ok(), "{drawn:?}：{}", body.len());
    }
}

/// 上限の「描く節の数」は、文字では字の数で数える。
#[test]
fn letters_count_as_drawn_nodes() {
    let f = noto();
    let t = tree_of(&f, &format!("<text y=\"40\">{}</text>", "a".repeat(100)));
    let of = |n: u64| {
        let limits = RenderLimits { render_nodes: n, ..RenderLimits::DEFAULT };
        t.estimate(&RenderOptions { limits, ..RenderOptions::DEFAULT }, &Never).is_ok()
    };
    assert!(of(100) && !of(99));
}
