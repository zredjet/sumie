//! 文字を絵に描く段の試験（M5 の単位 P2）：乱数の文書と書体を描く段まで通す安全の確かめと、描き方の決まり（字の型の使い回し・寄せ方・
//! 重なり・置き場ごとの絵）。書体は `tests/fonts/` のものと、組み立てたものだけ。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use sumie::fuzzing::{Check, StageOutcome, text_render_ops};
use sumie::{
    FontKey, FontLimits, FontSet, FontSource, Never, ParseOptions, PixelRect, PixmapMut, Plan, RenderEstimate,
    RenderOptions, Resources, StyleDefaults,
};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::stack::on_small_stack;
use sumie_testkit::text_gen::{render_seeds, text_case};

fn font_set(files: &[Vec<u8>]) -> FontSet {
    let sources: Vec<_> =
        (0u8..).zip(files).map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) }).collect();
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap()
}

/// 段の確かめのヒープ（`tests/text.rs` と同じ）。
#[track_caller]
fn assert_stage_heap(heap: &Heap, out: &StageOutcome, what: &str) {
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert!(heap.total <= out.counted_total, "{what}：確保の合計 {} > 数えた {}", heap.total, out.counted_total);
    assert!(heap.count <= out.counted_count, "{what}：確保の回数 {} > 数えた {}", heap.count, out.counted_count);
    assert_eq!(heap.current, 0, "{what}：返していない確保");
}

/// ファズの対象 `text_render` と同じ組み立て（頭の 4 バイトは倍率と範囲）で 1 組を通す。
fn run_case(name: &str, data: &[u8]) -> StageOutcome {
    let (head, rest) = data.split_at(4);
    let case = text_case(rest);
    let shown = String::from_utf8_lossy(&case.svg).into_owned();
    let input: Vec<u8> = head.iter().copied().chain(case.svg.iter().copied()).collect();
    let (out, heap) = on_small_stack(move || {
        let set = font_set(&case.files);
        let style = StyleDefaults { fallback: &case.fallback, fallback_ja: &case.japanese, ..StyleDefaults::USVG };
        measure(|| text_render_ops(&input, &Resources::with_fonts(&set), &style))
    });
    assert_eq!(out.check, Check::Ok, "{name}：{head:?} {shown}");
    assert_stage_heap(&heap, &out, name);
    out
}

/// 種を固定した乱数の文書と書体を、見積もり・計画・範囲と全体の描画まで通す。
#[test]
fn generated_documents_and_fonts_are_drawn() {
    let mut rng = ChaCha::from_u64(0x5eed_9002);
    let n = 1_200;
    let (mut reached, mut drew, mut stroked) = (0, 0, 0);
    for k in 0..n {
        let data: Vec<u8> = (0..44 + rng.below(360)).map(|_| rng.next_u32() as u8).collect();
        let out = run_case(&format!("{k} 件目"), &data);
        reached += usize::from(out.reached);
        drew += usize::from(out.drew);
        stroked += usize::from(out.drew && out.stroked);
    }
    eprintln!("描く項目がある {reached}・絵がある {drew}・線もある {stroked}／{n}");
    assert!(reached * 10 >= n * 5 && drew * 10 >= n * 4 && stroked * 10 >= n, "{reached} {drew} {stroked}");
}

fn seeds_dir() -> String {
    format!("{}/../../fuzz/seeds/text_render", env!("CARGO_MANIFEST_DIR"))
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）で、3 つに 1 つは絵が残る。書き直すのは `write_render_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    let mut drew = 0;
    for (name, data) in render_seeds() {
        let file = std::fs::read(format!("{}/{name}", seeds_dir())).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert!(file == data, "{name}");
        drew += usize::from(run_case(&name, &data).drew);
    }
    assert!(drew * 3 >= render_seeds().len(), "{drew}");
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_render_seeds() {
    std::fs::create_dir_all(seeds_dir()).unwrap();
    for (name, data) in render_seeds() {
        std::fs::write(format!("{}/{name}", seeds_dir()), data).unwrap();
    }
}

// ---- 描き方の決まり

fn noto() -> FontSet {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/");
    let files = ["NotoSans-Regular", "NotoSerif-Regular", "MPLUS1p-Regular", "SourceSansPro-Regular"]
        .map(|n| std::fs::read(format!("{dir}{n}.ttf")).unwrap());
    font_set(&files)
}

const STYLE: StyleDefaults<'static> = StyleDefaults {
    font_family: "Noto Sans",
    font_size: 40.0,
    fallback: &["Mplus 1p", "Noto Serif"],
    ..StyleDefaults::USVG
};

/// キャンバスの一辺。
const SIDE: usize = 160;

fn planned(fonts: &FontSet, body: &str) -> (RenderEstimate, Plan) {
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{SIDE}\" \
         height=\"{SIDE}\">{body}</svg>"
    );
    let doc = sumie::parse(svg.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never).unwrap();
    let tree = doc.build(&Resources::with_fonts(fonts), &Never).unwrap_or_else(|e| panic!("{e:?}：{body}"));
    let options = RenderOptions::DEFAULT;
    let est = tree.estimate(&options, &Never).unwrap_or_else(|e| panic!("{e:?}：{body}"));
    (est, tree.plan(&options, &Never).unwrap())
}

fn region(plan: &Plan, x: usize, y: usize, w: usize, h: usize) -> Vec<u8> {
    let mut px = vec![0; w * h * 4];
    let mut out = PixmapMut::new(&mut px, w as u32, h as u32, w * 4).unwrap();
    let rect = PixelRect { x: x as u32, y: y as u32, width: w as u32, height: h as u32 };
    plan.render_region(rect, &mut out, &Never).unwrap();
    px
}

/// 全体の絵（RGBA8）。
fn draw(fonts: &FontSet, body: &str) -> Vec<u8> {
    region(&planned(fonts, body).1, 0, 0, SIDE, SIDE)
}

fn alpha(p: &[u8]) -> Vec<i32> {
    p.iter().skip(3).step_by(4).map(|&a| i32::from(a)).collect()
}

/// 墨（不透明度の合計。1 画素を 1 とする）。
fn ink(p: &[u8]) -> f64 {
    alpha(p).iter().map(|&a| f64::from(a)).sum::<f64>() / 255.0
}

/// いちばん違う画素の差。
fn most(a: &[u8], b: &[u8]) -> i32 {
    a.iter().zip(b).map(|(&x, &y)| (i32::from(x) - i32::from(y)).abs()).max().unwrap()
}

/// `q` が、`p` を右へ `dx`・下へ `dy` 画素ずらした絵か（端の外は見ない）。
fn is_shifted(p: &[u8], q: &[u8], dx: usize, dy: usize) -> bool {
    let (a, b) = (alpha(p), alpha(q));
    (0..SIDE - dy).all(|y| (0..SIDE - dx).all(|x| a[y * SIDE + x] == b[(y + dy) * SIDE + x + dx]))
}

/// 1 字だけの文字（寄せる刻みは、字ごとの位置に当たる）。
fn at(x: f64, y: f64, rest: &str) -> String {
    format!("<text x=\"{x}\" y=\"{y}\" {rest}>g</text>")
}

/// 字は、並ぶ向きに 1/4 画素、直角の向きに 1 画素の刻みへ寄せる。256 px を超える字は寄せない。
#[test]
fn letters_snap_to_the_grid() {
    let f = noto();
    let base = draw(&f, &at(10.0, 60.0, ""));
    assert!(ink(&base) > 80.0);
    for (x, y, same) in [(10.12, 60.0, true), (9.88, 60.4, true), (10.13, 60.0, false), (9.87, 60.0, false)] {
        assert_eq!(draw(&f, &at(x, y, "")) == base, same, "{x} {y}");
    }
    assert!(is_shifted(&base, &draw(&f, &at(13.0, 65.0, "")), 3, 5));
    assert!(is_shifted(&base, &draw(&f, &at(10.0, 60.5, "")), 0, 1), "ちょうど半分は下へ");
    // 縦に並ぶ向き（90° 回した字）は、縦が 1/4 画素
    let turned = |x: f64, y: f64| draw(&f, &format!("<text transform=\"matrix(0 1 -1 0 {x} {y})\">g</text>"));
    let base = turned(40.0, 10.0);
    assert!(turned(40.4, 10.12) == base && turned(40.0, 10.13) != base);
    // 斜めの字は、縦横とも 1/4 画素
    let tilted = |x: f64, y: f64| draw(&f, &format!("<text transform=\"translate({x} {y}) rotate(30)\">g</text>"));
    let base = tilted(40.0, 40.0);
    assert!(tilted(40.12, 39.88) == base && tilted(40.0, 40.13) != base && tilted(40.13, 40.0) != base);
    // 境は 256 px ちょうどまで
    let big = |x: f64, size: f64| draw(&f, &format!("<text x=\"{x}\" y=\"150\" font-size=\"{size}\">a</text>"));
    assert!(big(0.1, 256.0) == big(0.0, 256.0) && big(0.1, 256.02) != big(0.0, 256.02));
    // 割り方が変わるだけで、形は同じ（曲線の縁で 1/4 画素まで）
    assert!(most(&big(0.0, 256.0), &big(0.0, 256.02)) <= 64);
}

/// 線つき・太字・斜体・種類の違う塗りの字も、同じ刻みへ寄せる。
#[test]
fn styled_letters_snap_too() {
    let f = noto();
    for rest in [
        "stroke=\"#000\" stroke-width=\"2\" fill=\"none\"",
        "stroke=\"#000\" stroke-width=\".4\" fill=\"none\"",
        "stroke=\"#000\" stroke-dasharray=\"4 2\"",
        "font-weight=\"bold\"",
        "font-weight=\"bold\" font-style=\"italic\" stroke=\"red\"",
    ] {
        let base = draw(&f, &at(10.0, 60.0, rest));
        assert!(ink(&base) > 20.0, "{rest}");
        assert!(draw(&f, &at(10.1, 60.3, rest)) == base, "{rest}");
        assert!(is_shifted(&base, &draw(&f, &at(17.0, 69.0, rest)), 7, 9), "{rest}");
        assert!(draw(&f, &at(10.2, 60.0, rest)) != base, "{rest}");
    }
}

/// 同じ字は型を使い回す：字を増やしても、計画に持つ量は置いた所の分しか増えない。
#[test]
fn repeated_letters_share_one_shape() {
    let f = noto();
    for rest in ["", "stroke=\"#000\"", "font-weight=\"bold\"", "transform=\"rotate(10)\""] {
        let held = |n: usize| {
            let text = "gaS".repeat(n);
            planned(&f, &format!("<text y=\"20\" font-size=\"3\" {rest}>{text}</text>")).0.plan.result_bytes
        };
        let (few, many) = (held(4), held(16));
        assert!(many > few && many - few <= 36 * 2 * 16 + 512, "{rest}：{few} → {many}");
    }
}

/// 半透明の塗りや線は 1 字ずつ重なって濃くなり、`opacity` は文字の全体に 1 度だけ掛かる。
#[test]
fn overlapping_letters_darken_only_with_paint_opacity() {
    let f = noto();
    let peak = |rest: &str, x: &str| {
        *alpha(&draw(&f, &format!("<text x=\"{x}\" y=\"100\" font-size=\"90\" {rest}>II</text>"))).iter().max().unwrap()
    };
    let half = "fill-opacity=\".5\"";
    assert!((127..=128).contains(&peak(half, "20")), "{}", peak(half, "20"));
    assert!((190..=192).contains(&peak(half, "20 20")), "{}", peak(half, "20 20"));
    let line = "fill=\"none\" stroke=\"#000\" stroke-width=\"8\" stroke-opacity=\".5\"";
    assert!((127..=128).contains(&peak(line, "20 80")) && (190..=192).contains(&peak(line, "20 20")));
    assert!((127..=128).contains(&peak("opacity=\".5\"", "20 20")));
    assert_eq!(peak("", "20 20"), 255);
    // 塗りと線の重なる所も、`opacity` では濃くならない
    assert!((127..=128).contains(&peak("opacity=\".5\" stroke=\"#000\" stroke-width=\"6\"", "20 20")));
    assert!(peak("fill-opacity=\".5\" stroke-opacity=\".5\" stroke=\"#000\" stroke-width=\"6\"", "20") >= 190);
}

/// 塗りの全部のあとに線の全部を重ねる（`paint-order` で逆）。
#[test]
fn strokes_lie_over_every_fill() {
    let f = noto();
    let red = |rest: &str| {
        let body = format!(
            "<text x=\"20 34\" y=\"100\" font-size=\"90\" fill=\"#00f\" stroke=\"red\" stroke-width=\"10\" {rest}>II</text>"
        );
        draw(&f, &body).as_chunks::<4>().0.iter().filter(|p| p[0] > 250 && p[3] == 255).count()
    };
    let (over, under) = (red(""), red("style=\"paint-order:stroke\""));
    assert!(over > under * 3 / 2 && under > 0, "{over} {under}");
}

/// 細い線の墨は、太さに比例する（1 画素より細くても、本当の太さの外形を塗る）。
#[test]
fn thin_strokes_keep_their_ink() {
    let f = noto();
    let of = |w: f64| ink(&draw(&f, &at(10.0, 60.0, &format!("fill=\"none\" stroke=\"#000\" stroke-width=\"{w}\""))));
    let one = of(1.0);
    for w in [0.25, 0.5, 0.8] {
        assert!((of(w) / one - w).abs() < 0.03, "{w} {}", of(w) / one);
    }
}

/// `text-rendering` と `shape-rendering` は、塗り方を変えない。
#[test]
fn rendering_hints_do_not_change_the_paint() {
    let f = noto();
    let base = draw(&f, &at(10.0, 60.0, "stroke=\"red\""));
    for v in ["optimizeSpeed", "optimizeLegibility", "geometricPrecision", "auto"] {
        assert!(draw(&f, &at(10.0, 60.0, &format!("stroke=\"red\" text-rendering=\"{v}\""))) == base, "{v}");
    }
    for v in ["crispEdges", "optimizeSpeed", "geometricPrecision"] {
        assert!(draw(&f, &at(10.0, 60.0, &format!("stroke=\"red\" shape-rendering=\"{v}\""))) == base, "{v}");
    }
}

/// どこに置いた字も、じかに置いた字と同じ絵になる（許しは、色と面の丸めの分）。
#[test]
fn letters_look_the_same_in_every_place() {
    let f = noto();
    let text = "<text x=\"10\" y=\"60\">Rag</text>";
    let full = "width=\"160\" height=\"160\"";
    let base = draw(&f, text);
    let boxed = "x=\"0\" y=\"0\" width=\"160\" height=\"160\"";
    let units = "filterUnits=\"userSpaceOnUse\"";
    for (name, off, body) in [
        ("g", 0, format!("<g>{text}</g>")),
        ("use", 0, format!("<defs><g id=\"a\">{text}</g></defs><use xlink:href=\"#a\"/>")),
        ("svg", 0, format!("<svg {full} viewBox=\"0 0 160 160\">{text}</svg>")),
        ("clipPath", 0, format!("<clipPath id=\"a\">{text}</clipPath><rect {full} clip-path=\"url(#a)\"/>")),
        // 切り抜きは、塗りと線の見た目に依らない
        (
            "線つきの clipPath",
            0,
            format!(
                "<clipPath id=\"a\" fill=\"none\" stroke=\"red\" stroke-width=\"9\" opacity=\".5\">{text}</clipPath>\
                     <rect {full} clip-path=\"url(#a)\"/>"
            ),
        ),
        (
            "mask",
            1,
            format!(
                "<mask id=\"a\" maskUnits=\"userSpaceOnUse\" {boxed}><g fill=\"#fff\">{text}</g></mask>\
                     <rect {full} mask=\"url(#a)\"/>"
            ),
        ),
        (
            "pattern",
            1,
            format!(
                "<pattern id=\"a\" patternUnits=\"userSpaceOnUse\" {full}>{text}</pattern>\
                     <rect {full} fill=\"url(#a)\"/>"
            ),
        ),
        (
            "marker",
            0,
            format!(
                "<marker id=\"a\" markerUnits=\"userSpaceOnUse\" markerWidth=\"160\" markerHeight=\"160\">{text}\
                     </marker><path d=\"M0 0L0 1\" marker-start=\"url(#a)\"/>"
            ),
        ),
        ("filter", 0, format!("<filter id=\"a\" {units} {boxed}><feOffset/></filter><g filter=\"url(#a)\">{text}</g>")),
        (
            "feImage",
            0,
            format!(
                "<defs><g id=\"b\">{text}</g></defs><filter id=\"a\" {units} {boxed}>\
                     <feImage xlink:href=\"#b\"/></filter><rect {full} filter=\"url(#a)\"/>"
            ),
        ),
        ("opacity", 1, format!("<g opacity=\".999\">{text}</g>")),
    ] {
        let d = most(&base, &draw(&f, &body));
        assert!(d <= off, "{name}：{d}");
    }
}

/// 範囲の描画は、どこで切っても全体の切り出しと同じ。
#[test]
fn tiles_match_the_whole() {
    let f = noto();
    let body = "<linearGradient id=\"g\"><stop stop-color=\"red\"/><stop offset=\"1\" stop-color=\"#00f\"/></linearGradient>\
        <filter id=\"b\"><feGaussianBlur stdDeviation=\"2\"/></filter>\
        <mask id=\"m\"><text y=\"90\" fill=\"#fff\" font-size=\"70\">mask</text></mask>\
        <text x=\"3\" y=\"30\" stroke=\"red\" stroke-width=\".5\">ag漢字S</text>\
        <text x=\"-9\" y=\"70\" font-weight=\"bold\" fill=\"url(#g)\" fill-opacity=\".7\" letter-spacing=\"-9\">Overlap</text>\
        <text x=\"80\" y=\"80\" rotate=\"40\" stroke=\"#070\" stroke-dasharray=\"3 2\" fill=\"none\">turn</text>\
        <text x=\"20\" y=\"150\" font-size=\"300\" fill-opacity=\".2\" stroke=\"#000\" stroke-width=\".3\">g</text>\
        <text x=\"60\" y=\"120\" filter=\"url(#b)\">blur</text><rect width=\"160\" height=\"160\" fill=\"#a0a\" mask=\"url(#m)\"/>";
    let plan = planned(&f, body).1;
    let whole = region(&plan, 0, 0, SIDE, SIDE);
    for size in [7, 16, 53] {
        for y in (0..SIDE).step_by(size) {
            for x in (0..SIDE).step_by(size) {
                let (w, h) = (size.min(SIDE - x), size.min(SIDE - y));
                let part = region(&plan, x, y, w, h);
                for row in 0..h {
                    let from = ((y + row) * SIDE + x) * 4;
                    assert!(part[row * w * 4..][..w * 4] == whole[from..][..w * 4], "{size} {x} {y} {row}");
                }
            }
        }
    }
}

/// 極端な位置・大きさ・送りの字があっても、ほかの字は残る。
#[test]
fn extreme_values_leave_the_right_letters() {
    let f = noto();
    let plain = draw(&f, "<text x=\"10\" y=\"60\">R</text>");
    for (what, body) in [
        ("遠い字", "<text x=\"10 1e30\" y=\"60\">Ra</text>"),
        ("遠い送り", "<text x=\"10\" y=\"60\" dx=\"0 3e38\">Ra</text>"),
        ("大きな字間", "<text x=\"10\" y=\"60\" letter-spacing=\"1e20\">Ra</text>"),
        ("大きすぎる字", "<text x=\"10\" y=\"60\">R<tspan x=\"900\" y=\"-9e9\" font-size=\"1e9\">a</tspan></text>"),
        ("大きさのない字", "<text x=\"10\" y=\"60\">R<tspan font-size=\"0\">a</tspan></text>"),
        ("遠い線", "<text x=\"10\" y=\"60\">R<tspan x=\"-1e9\" stroke=\"red\" stroke-width=\"3\">a</tspan></text>"),
        ("つぶれた字", "<text x=\"10\" y=\"60\">R</text><text x=\"10\" y=\"60\" transform=\"scale(1 0)\">a</text>"),
        ("座標の箱の外", "<text x=\"10 5e6\" y=\"60\" stroke=\"none\">Ra</text>"),
    ] {
        assert!(draw(&f, body) == plain, "{what}");
    }
}
