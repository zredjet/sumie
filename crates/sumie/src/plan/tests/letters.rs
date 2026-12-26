//! 字形の並びの節（`plan::text`）の試験：型の数えと、実際に置いた辺の数えを直に比べる（文書の全体で比べると、ほかの項の余裕に隠れる）。

use std::sync::Arc;

use sumie_testkit::chacha::ChaCha;

use super::super::text::{PlanGlyph, PlanShape};
use super::super::{CELLS_PER_EDGE, edges_box, item_bounds};
use super::*;
use crate::error::{Error, Resource, Stage};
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

/// 字 1 つずつの歩きを払い、字ごとの組の番号の確保も見積もりに入る（描く所にかからない字だけの文書で見る）。
#[test]
fn every_letter_is_paid_for() {
    let f = noto();
    let of = |n: usize| {
        let (est, _, _, w) = planned(&f, &format!("<text x=\"900\" font-size=\"1\">{}</text>", "a".repeat(n)));
        (est.plan, w)
    };
    let ((few, fw), (many, mw)) = (of(100), of(20_100));
    assert!(many.work - few.work >= 20_000 * cost::GLYPH_MAKE && mw.work - fw.work >= 20_000 * cost::GLYPH_MAKE);
    // 字ごとの組の番号
    assert!(mw.peak - fw.peak >= 20_000 * 4, "{} {}", fw.peak, mw.peak);
    assert!(many.peak_bytes - few.peak_bytes >= 20_000 * 4, "{} {}", few.peak_bytes, many.peak_bytes);
}

/// 見た目の違う文字が交互に続いても、同じ見た目の字の型は 1 度だけ作る（ふつうの面でも、局所の面を挟んでも）。
#[test]
fn looks_in_turn_share_shapes() {
    let f = noto();
    let looks = [
        "stroke=\"red\"",
        "stroke=\"red\" stroke-width=\"3\"",
        "transform=\"rotate(20)\"",
        "transform=\"rotate(20)\" filter=\"url(#b)\"",
        "stroke=\"red\" stroke-dasharray=\"5 2\"",
    ];
    let of = |rounds: usize| {
        let row = |i: usize| format!("<text y=\"40\" {}>ag</text>", looks[i % looks.len()]);
        let rows: String = (0..rounds * looks.len()).map(row).collect();
        let body = format!("<filter id=\"b\"><feGaussianBlur stdDeviation=\"1\"/></filter>{rows}");
        let (_, tot, plan, _) = planned(&f, &body);
        (tot.shapes, plan.text.shapes.as_slice().len(), tot.glyphs)
    };
    let ((shapes, made, one), (again, made_again, all)) = (of(1), of(5));
    // 2 字ずつ、線が 3 つと、塗りが 3 つ（塗りの見た目は、線の値に依らない。回した局所の面の中は、同じ変形でも別に作る）
    assert_eq!((shapes, made), (12, 12));
    assert_eq!((again, made_again, all), (shapes, made, one * 5));
}

/// 計画だけが途中の文字を飛ばしても、作る型の数は見積もりの内。
#[test]
fn skipped_texts_do_not_add_shapes() {
    let f = noto();
    let mut r = ChaCha::from_u64(31);
    let looks = ["", "stroke=\"red\"", "stroke=\"red\" stroke-width=\"3\"", "transform=\"scale(.9)\""];
    // 色のない側・見えない塗りは、計画だけが飛ばす
    let hidden = ["", "", "fill-opacity=\"0\"", "stroke-opacity=\"0\"", "fill-opacity=\"0\" stroke-opacity=\"0\""];
    let mut fewer = 0;
    for _ in 0..300 {
        let body: String = (0..r.range(3, 9))
            .map(|_| {
                let (look, hide) = (looks[r.below(4) as usize], hidden[r.below(5) as usize]);
                format!("<text y=\"40\" {look} {hide}>{}</text>", ["a", "g", "ag"][r.below(3) as usize])
            })
            .collect();
        let (_, tot, plan, _) = planned(&f, &body);
        let made = plan.text.shapes.as_slice().len() as u64;
        assert!(made <= tot.shapes, "{made} > {}：{body}", tot.shapes);
        fewer += u32::from(made < tot.shapes);
    }
    assert!(fewer > 50, "{fewer}");
}

/// 文字の分の手間は、計画の段の上限で払う：見積もりの段の手間の上限には当たらない。確保は、見積もりの段の上限で払う。
#[test]
fn letters_are_paid_from_the_plan_limits() {
    let f = noto();
    // 1 つずつ違う角度の札
    let label = |i: u32| format!("<text y=\"40\" transform=\"rotate({i})\" stroke=\"red\">agRS</text>");
    let t = tree_of(&f, &(0..60).map(label).collect::<String>());
    let of = |limits: RenderLimits| t.estimate(&RenderOptions { limits, ..RenderOptions::DEFAULT }, &Never);
    let full = of(RenderLimits::DEFAULT).unwrap();
    let small = 1 << 18;
    assert!(full.plan.work > small * 8);
    assert_eq!(of(RenderLimits { estimate_work: small, ..RenderLimits::DEFAULT }), Ok(full));
    let refused = |limits| match of(limits) {
        Err(Error::Limit(l)) => (l.resource, l.stage),
        r => panic!("{r:?}"),
    };
    // 返す手間は、計画の本体と、計画が中で走らせる見積もりの和。比べるのは本体だけ
    let plan_work = full.plan.work / 3;
    assert_eq!(refused(RenderLimits { plan_work, ..RenderLimits::DEFAULT }), (Resource::Work, Stage::Plan));
    let few = RenderLimits { estimate_bytes: 10_000, ..RenderLimits::DEFAULT };
    assert_eq!(refused(few), (Resource::Memory, Stage::Estimate));
}

/// 公開の見積もりの手間は、段を呼んだときの全体：計画と範囲の描画は、始めに見積もりをもう 1 度走らせるので、その分も足してある。上限と
/// 比べるのは本体だけで、本体ちょうどの上限で計画でき、描ける。
#[test]
fn estimates_count_the_estimate_inside() {
    let f = noto();
    let label = |i: u32| format!("<text y=\"40\" transform=\"rotate({i})\" stroke=\"red\">agRS</text>");
    let shapes = "<path d=\"M0 0C9 40 40 9 80 80Q30 80 0 0\" stroke=\"red\"/>".repeat(40);
    for (body, letters) in [((0..40).map(label).collect::<String>(), true), (shapes, false)] {
        let t = tree_of(&f, &body);
        let (mut own, mut paid) = (crate::doc::Watch::default(), crate::doc::Watch::default());
        let main = t.estimate_watch(&RenderOptions::DEFAULT, &Never, &mut own).unwrap();
        let whole = t.estimate(&RenderOptions::DEFAULT, &Never).unwrap();
        let plan = t.plan_watch(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never, &mut paid).unwrap();
        assert!(paid.work <= main.plan.work && own.work + paid.work <= whole.plan.work, "{own:?} {paid:?} {whole:?}");
        assert_eq!(whole.plan.work, own.work + main.plan.work);
        // 足さなければ、実際を下回る
        assert!(!letters || own.work + paid.work > main.plan.work * 3 / 2, "{own:?} {paid:?} {main:?}");
        let with = |plan_work: u64| {
            let limits = RenderLimits { plan_work, ..RenderLimits::DEFAULT };
            t.plan(&RenderOptions { limits, ..RenderOptions::DEFAULT }, &Never)
        };
        assert!(with(main.plan.work).is_ok());
        assert!(matches!(with(main.plan.work - 1), Err(Error::Limit(l)) if l.resource == Resource::Work));
        // 描く手間の上限も、本体ちょうどでよい（見積もりの段が比べ、計画が写して、描く段がもう 1 度比べる。1 つ減らした側は、計画の
        // 頭の見積もりが断る）
        let drawn = |render_work: u64| {
            let limits = RenderLimits { render_work, ..RenderLimits::DEFAULT };
            let plan = t.plan(&RenderOptions { limits, ..RenderOptions::DEFAULT }, &Never)?;
            let mut px = vec![0u8; 90 * 90 * 4];
            let mut out = PixmapMut::new(&mut px, 90, 90, 90 * 4).unwrap();
            plan.render(&mut out, &Never)
        };
        assert_eq!(drawn(main.render.work), Ok(()));
        assert!(matches!(drawn(main.render.work - 1), Err(Error::Limit(l)) if l.resource == Resource::Work));
        // 範囲の描画も同じ
        for rect in [PixelRect { x: 0, y: 0, width: 90, height: 90 }, PixelRect { x: 30, y: 30, width: 9, height: 9 }] {
            let (mut own, mut paid) = (crate::doc::Watch::default(), crate::doc::Watch::default());
            let main = plan.estimate_region_watch(rect, &Never, &mut own).unwrap();
            let region = plan.estimate_region(rect, &Never).unwrap();
            let mut px = vec![0u8; (rect.width * rect.height * 4) as usize];
            let mut out = PixmapMut::new(&mut px, rect.width, rect.height, rect.width as usize * 4).unwrap();
            plan.render_region_watch(rect, &mut out, &Never, &mut paid).unwrap();
            assert_eq!(region.work, own.work + main.work);
            assert!(paid.work <= main.work && region.work <= whole.render.work, "{region:?} {whole:?}");
        }
    }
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
    let clipped = |text: &str| {
        format!("<clipPath id=\"c\"><path d=\"M0 0L90 9L70 90L5 60z\"/></clipPath><g clip-path=\"url(#c)\">{text}</g>")
    };
    // 斜めに並ぶ 2,000 字の、続きの箱の角（箱の中だが、どの字にもかからない）
    let slant = format!("<text font-size=\".05\" y=\".1\" transform=\"rotate(45)\">{}</text>", "a".repeat(2_000));
    for (body, rect) in [
        (slant, [35, 1, 1, 1]),
        (format!("<text font-size=\"2\" y=\"4 80\" stroke=\"red\">{}</text>", "a".repeat(3_000)), [80, 0, 9, 1]),
        (format!("{paint}<text x=\"-150\" y=\"300\" font-size=\"4000\" fill=\"url(#g)\">I</text>"), [0, 0, 90, 90]),
        // 切り抜きの下の字（重ねる層の数だけ、行を直に掛ける）
        (clipped(&format!("<text x=\"-150\" y=\"300\" font-size=\"4000\">{}</text>", "I".repeat(60))), [0, 0, 90, 90]),
        (
            clipped(&format!("<text font-size=\"9\" y=\"8\" letter-spacing=\"-4\">{}</text>", "a".repeat(900))),
            [3, 2, 80, 9],
        ),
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

/// 局所の面の中身の箱は、字の絵（線と合成の太字で広がる分も）を含み、広すぎない。字の形がなければ空。
#[test]
fn ink_boxes_hold_the_letters() {
    let f = noto();
    let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let id = Transform::IDENTITY;
    let of = |rest: &str| {
        let t = tree_of(&f, &format!("<text x=\"25\" y=\"55\" {rest}</text>"));
        let Some(n) = t.nodes.as_slice().first() else { return (PixelBox::EMPTY, PixelBox::EMPTY) };
        let got = t.text_ink(n, &n.transform, &id, &b).unwrap();
        // 絵のある画素の箱
        let plan = t.plan(&OPEN, &Never).unwrap();
        let mut px = vec![0u8; 90 * 90 * 4];
        plan.render(&mut PixmapMut::new(&mut px, 90, 90, 360).unwrap(), &Never).unwrap();
        let mut seen = PixelBox::EMPTY;
        for (i, _) in px.as_chunks::<4>().0.iter().enumerate().filter(|(_, p)| p[3] > 0) {
            let (x, y) = ((i % 90) as i64, (i / 90) as i64);
            seen = seen.union(&PixelBox { x0: x, y0: y, x1: x + 1, y1: y + 1 });
        }
        (got, seen)
    };
    for rest in [
        ">g",
        "font-weight=\"bold\">g",
        "font-weight=\"bold\" font-style=\"italic\">ag",
        "stroke=\"red\" stroke-width=\"6\" stroke-linejoin=\"round\">g",
        "font-size=\"20\" transform=\"translate(9 -9) scale(1.5 1)\">ag",
    ] {
        let (got, seen) = of(rest);
        assert!(!seen.is_empty(), "{rest}");
        let out = [seen.x0 - got.x0, seen.y0 - got.y0, got.x1 - seen.x1, got.y1 - seen.y1];
        assert!(out.iter().all(|d| (0..=4).contains(d)), "{rest}：{got:?} {seen:?}");
    }
    assert!(of("> ").0.is_empty());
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

/// 寄せない字の細い線の手間も、見積もりに入る（ほかの項の少ない文書で見る）。
#[test]
fn hairlines_are_in_the_estimate() {
    let f = noto();
    for rest in ["", "stroke-dasharray=\"3 2\"", "stroke-linecap=\"round\"", "transform=\"rotate(3)\""] {
        let text = "font-size=\"300\" y=\"90\" fill=\"none\" stroke=\"red\" stroke-width=\".2\"";
        let (est, _, plan, _) = planned(&f, &format!("<text {text} {rest}>ga</text>"));
        let whole = plan
            .estimate_region_watch(
                PixelRect { x: 0, y: 0, width: 90, height: 90 },
                &Never,
                &mut crate::doc::Watch::default(),
            )
            .unwrap();
        assert!(whole.work > 2_000 && whole.work <= est.render.work, "{rest}：{} > {}", whole.work, est.render.work);
    }
}

/// 寄せない字の項目の、セル・行・交わりの数えは、辺から数え直したものと同じ（範囲が箱の全体なら、範囲の見積もりはこの数えをそのまま
/// 使う）。
#[test]
fn own_letters_keep_the_counts_of_their_edges() {
    let f = noto();
    let mut seen = 0;
    for rest in ["", "transform=\"rotate(9)\"", "stroke=\"red\" stroke-width=\"9\""] {
        let body = format!("<text font-size=\"300\" y=\"80\" {rest}>ga</text>");
        let plan = planned(&f, &body).2;
        for it in plan.items.as_slice().iter().filter(|it| !it.is_glyphs() && !it.is_hair()) {
            let bbox = it.pixel_box();
            let start = it.edges[0] as usize;
            let edges = &plan.edges.as_slice()[start..start + it.edge_count() as usize];
            let sum = edges.iter().fold([0u64; 3], |s, e| {
                let (rows, cells, crossings) = item_bounds(e, &bbox);
                [s[0] + cells, s[1] + rows, s[2] + crossings]
            });
            assert_eq!([it.cells, it.edge_rows, it.crossings], sum, "{body}");
            seen += usize::from(sum[1] > 0);
        }
    }
    assert!(seen >= 4, "{seen}");
}

/// 層の矩形は、窓で切った字の箱の和だけ広がる：窓を覆う図形の層を、窓の外へはみ出す大きな字の層が超えない。
#[test]
fn layers_of_letters_stay_in_their_window() {
    let f = noto();
    let defs = "<clipPath id=\"c\"><circle cx=\"48\" cy=\"48\" r=\"30\"/></clipPath><mask id=\"m\"><circle cx=\"48\" cy=\"48\" \
                r=\"40\" fill=\"#fff\"/></mask><filter id=\"f\"><feGaussianBlur stdDeviation=\"1\"/></filter>";
    for hold in ["filter=\"url(#f)\"", "mask=\"url(#m)\"", "opacity=\".5\""] {
        let boxes = |what: &str| {
            let body = format!("{defs}<g {hold}><g clip-path=\"url(#c)\">{what}</g></g>");
            let plan = planned(&f, &body).2;
            let layers = plan.items.as_slice().iter().filter(|it| !matches!(it.kind, ITEM_PAINT | ITEM_CLIP_PAINT));
            layers.map(|it| (it.kind, it.pixel_box())).collect::<Vec<_>>()
        };
        let (full, letters) = (
            boxes("<path d=\"M-300-300H400V400H-300z\"/>"),
            boxes("<text x=\"13\" y=\"72\" font-size=\"250\">HMH</text>"),
        );
        assert!(full.len() >= 4 && full.len() == letters.len(), "{hold}：{full:?} {letters:?}");
        for ((k, a), (kind, b)) in full.iter().zip(&letters) {
            assert_eq!(k, kind, "{hold}");
            assert!(a.x0 <= b.x0 && a.y0 <= b.y0 && b.x1 <= a.x1 && b.y1 <= a.y1, "{hold}：{b:?} が {a:?} の外");
        }
    }
}

/// 局所の面の中の箱を求める手間も、見積もりに入る（描く所にかからない字の多い文字で見る。`planned` が払いと比べる）。
#[test]
fn boxes_of_layers_are_paid_for() {
    let f = noto();
    let of = |n: usize| {
        let body = format!(
            "<filter id=\"b\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"90\" height=\"90\">\
             <feGaussianBlur stdDeviation=\"1\"/></filter><g transform=\"rotate(9)\"><text filter=\"url(#b)\" \
             y=\"40\" x=\"5 900\" font-size=\"1\">{}</text></g>",
            "a".repeat(n)
        );
        planned(&f, &body).3.work
    };
    assert!(of(20_000) > of(10) + 19_000 * cost::GLYPH_MAKE);
}

/// 計画の手間の見積もりの余りは、中身をくり返しても減らない：決まった余りに隠れた、項目に比例する漏れを見つける。
#[test]
fn repeated_contents_keep_the_margin() {
    let f = noto();
    let defs = "<defs><linearGradient id=\"g\"><stop stop-color=\"red\"/><stop offset=\"1\"/></linearGradient>\
        <radialGradient id=\"r\"><stop stop-color=\"red\"/><stop offset=\"1\"/></radialGradient>\
        <pattern id=\"p\" width=\"9\" height=\"9\" patternUnits=\"userSpaceOnUse\"><rect width=\"5\" height=\"5\"/>\
        </pattern><filter id=\"b\"><feGaussianBlur stdDeviation=\"1\"/></filter>\
        <clipPath id=\"c\"><rect width=\"60\" height=\"60\"/></clipPath>\
        <mask id=\"m\"><rect width=\"60\" height=\"60\" fill=\"#fff\"/></mask></defs>";
    for (text, inner) in [
        ("fill=\"url(#g)\"", "a"),
        ("fill=\"url(#g)\" stroke=\"url(#g)\"", "Label"),
        ("fill=\"url(#r)\"", "a"),
        ("fill=\"url(#p)\" stroke=\"url(#g)\"", "ab"),
        ("stroke=\"url(#g)\" stroke-dasharray=\"3 1\"", "a"),
        ("fill=\"url(#g)\" stroke=\"#00f\" stroke-width=\".4\" font-size=\"300\"", "a"),
        ("fill=\"url(#g)\" font-size=\"300\" font-weight=\"bold\"", "a"),
        ("fill=\"url(#g)\"", "a<tspan fill=\"#000\">b</tspan>c"),
        ("fill=\"url(#g)\" stroke=\"red\" paint-order=\"stroke\"", "a<tspan dx=\"3\" dy=\"1\">b</tspan>"),
        ("fill=\"url(#g)\" fill-opacity=\".5\" opacity=\".5\"", "ab"),
        ("fill=\"url(#g)\" filter=\"url(#b)\"", "a"),
        ("fill=\"url(#g)\" clip-path=\"url(#c)\"", "a"),
        ("fill=\"url(#g)\" mask=\"url(#m)\"", "a"),
        ("stroke=\"red\" text-rendering=\"geometricPrecision\"", "a b"),
        // 縦横の倍率が違う所で回した字は、細い線の濃さが 1 字ずつ違う
        (
            "fill=\"none\" stroke=\"url(#g)\" stroke-width=\".6\" font-size=\"300\" transform=\"scale(1 .4)\" \
             rotate=\"0 15 30 45 60 75 90\" dx=\"0 -150 -150 -150 -150 -150 -150\"",
            "abcdefg",
        ),
    ] {
        let margin = |n: u32| {
            let row = |i: u32| format!("<text x=\"{}\" y=\"{}\" {text}>{inner}</text>", i % 7 * 9, 20 + i % 5 * 9);
            let (est, _, _, w) = planned(&f, &format!("{defs}{}", (0..n).map(row).collect::<String>()));
            est.plan.work - w.work
        };
        let (few, many) = (margin(35), margin(140));
        assert!(many >= few, "{text} {inner}：{few} → {many}");
    }
}

/// 描く段は、範囲の中に絵のない字にも、1 字ずつ手間を払う。
#[test]
fn drawing_pays_for_every_letter() {
    let f = noto();
    let of = |n: usize| {
        // 下の端の点だけが範囲に入る字と、上のほうに重ねた字
        let list = |first: &str, rest: &str| format!("{first}{}", rest.repeat(n));
        let body = format!("<text x=\"{}\" y=\"{}\">.{}</text>", list("80", " 5"), list("88", " 30"), "a".repeat(n));
        let plan = planned(&f, &body).2;
        let rect = crate::PixelRect { x: 40, y: 60, width: 1, height: 1 };
        let (mut px, mut w) = ([0u8; 4], crate::doc::Watch::default());
        plan.render_region_watch(rect, &mut PixmapMut::new(&mut px, 1, 1, 4).unwrap(), &Never, &mut w).unwrap();
        w.work
    };
    assert!(of(300) >= of(100) + 200 * cost::GLYPH_DRAW);
}
