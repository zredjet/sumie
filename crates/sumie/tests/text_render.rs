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
    Error, FontKey, FontLimits, FontSet, FontSource, Never, ParseOptions, PixelRect, PixmapMut, Plan, RenderEstimate,
    RenderLimits, RenderOptions, Resource, Resources, StyleDefaults,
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

/// 層（群の不透明度・切り抜き・マスク・filter・模様のタイル）の中の、離れて並ぶ字を、片側の色が透明な塗りと線で描いても、見積もりは計画と
/// 描画の内に収まる：見積もりは透明な側も描くとみなすので、続きの分かれ方が計画と違う。
#[test]
fn layers_hold_letters_with_clear_paint() {
    let mut rng = ChaCha::from_u64(0x5eed_9003);
    let mut drew = 0;
    let n = 1_500;
    for k in 0..n {
        let mut pick = |list: &[&str]| list[rng.below(list.len() as u64) as usize].to_owned();
        let paint = ["transparent", "none", "red", "rgba(0,0,255,.5)", "url(#g)", "url(#q)"];
        let (fill, stroke) = (pick(&paint), pick(&paint));
        let opacity = pick(&["", "", "fill-opacity=\"0\"", "stroke-opacity=\"0\""]);
        let (size, width) = (pick(&["9", "14", "40", "300"]), pick(&["0", ".4", "2", "9"]));
        let place = |pick: &mut dyn FnMut(&[&str]) -> String| {
            (0..3).map(|_| pick(&["-40", "2", "25", "60", "95", "130"])).collect::<Vec<_>>().join(" ")
        };
        let (x, y) = (place(&mut pick), place(&mut pick));
        let order = pick(&["", "paint-order=\"stroke\""]);
        let mut body = format!(
            "<text x=\"{x}\" y=\"{y}\" font-family=\"Noto Sans\" font-size=\"{size}\" fill=\"{fill}\" stroke=\"{stroke}\" \
             stroke-width=\"{width}\" {opacity} {order}>abI</text>"
        );
        for _ in 0..3 {
            let turn = pick(&["", "", "transform=\"rotate(20 60 60)\"", "transform=\"scale(.7 1.2)\""]);
            let hold = pick(&[
                "opacity=\".5\"",
                "opacity=\".5\"",
                "clip-path=\"url(#c)\"",
                "clip-path=\"url(#c)\"",
                "clip-path=\"url(#t)\"",
                "mask=\"url(#m)\"",
                "filter=\"url(#f)\"",
                "",
            ]);
            body = format!("<g {hold} {turn}>{body}</g>");
        }
        if pick(&["", "", "p"]) == "p" {
            body = format!(
                "<pattern id=\"p\" width=\"120\" height=\"120\" patternUnits=\"userSpaceOnUse\">{body}</pattern>\
                 <rect width=\"120\" height=\"120\" fill=\"url(#p)\"/>"
            );
        }
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"120\"><defs><linearGradient id=\"g\"><stop \
             stop-color=\"red\"/><stop offset=\"1\" stop-color=\"#00f\"/></linearGradient><pattern id=\"q\" width=\"9\" \
             height=\"9\" patternUnits=\"userSpaceOnUse\"><rect width=\"5\" height=\"9\" fill=\"#0a0\"/></pattern><clipPath \
             id=\"c\"><circle cx=\"60\" cy=\"60\" r=\"30\"/></clipPath><clipPath id=\"t\"><path d=\"M60 9L111 60 60 111 9 60z\"/>\
             <circle cx=\"9\" cy=\"9\" r=\"9\"/></clipPath><mask id=\"m\"><circle cx=\"60\" cy=\"60\" r=\"40\" fill=\"#fff\"/>\
             </mask><filter id=\"f\"><feGaussianBlur stdDeviation=\"1\"/></filter></defs>{body}</svg>"
        );
        // 頭の 4 バイトは倍率と範囲
        let input: Vec<u8> = [0, 0, 0, 0].into_iter().chain(svg.bytes()).collect();
        let out =
            on_small_stack(move || text_render_ops(&input, &Resources::with_fonts(&noto()), &StyleDefaults::USVG));
        assert_eq!(out.check, Check::Ok, "{k} 件目：{svg}");
        drew += usize::from(out.drew);
    }
    assert!(drew * 3 >= n, "{drew}");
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
        // 角の限りが大きくても、型の本当の大きさで決める
        "stroke=\"#000\" stroke-width=\"2\" stroke-miterlimit=\"200000\"",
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

/// 寄せない大きな字も、寄せる字と同じ形（割り方だけが違う）：合成の太字と斜体の塗りと、細い線。境は、傾けたあとの大きさで 256 px。
#[test]
fn large_letters_keep_their_styles() {
    let f = noto();
    for (rest, limit) in [
        ("font-weight=\"bold\"", 256.0),
        ("font-style=\"italic\"", 248.35),
        ("font-weight=\"bold\" font-style=\"italic\"", 248.35),
        ("fill=\"none\" stroke=\"#000\" stroke-width=\".3\"", 256.0),
        ("fill=\"none\" stroke=\"#000\" stroke-width=\".3\" font-style=\"italic\"", 248.35),
    ] {
        let of =
            |size: f64, x: f64| draw(&f, &format!("<text x=\"{x}\" y=\"150\" font-size=\"{size}\" {rest}>a</text>"));
        let (small, large) = (of(limit, 0.0), of(limit + 0.01, 0.0));
        assert!(of(limit, 0.1) == small && of(limit + 0.01, 0.1) != large, "{rest}");
        let off = (ink(&small) - ink(&large)).abs() / ink(&small);
        // 1 画素より細い線は、寄せない字では図形の細い線の描き方になる
        let (far, more) = if rest.contains("stroke") { (110, 0.15) } else { (72, 0.02) };
        assert!(most(&small, &large) <= far && off < more, "{rest}：{} {off}", most(&small, &large));
    }
}

/// `textLength` と `lengthAdjust="spacingAndGlyphs"` で伸ばした字は、線も同じだけ横に伸びる：横に伸ばす変形の字と同じ絵
/// （型の変形を丸める大きさの測り方がそろうよう、変形の側は `geometricPrecision` で組む）。
#[test]
fn stretched_letters_stretch_their_strokes() {
    let f = noto();
    for rest in [
        "",
        "stroke=\"red\" stroke-width=\"5\"",
        "fill=\"none\" stroke=\"#000\" stroke-width=\"5\" stroke-dasharray=\"9 5\"",
    ] {
        // Noto Sans の「H」の送りは 741/1000 em
        let long = 0.741 * 80.0 * 2.0;
        let set = format!(
            "<text x=\"10\" y=\"90\" font-size=\"80\" textLength=\"{long}\" lengthAdjust=\"spacingAndGlyphs\" {rest}>H</text>"
        );
        let turned = format!(
            "<text transform=\"translate(10 90) scale(2 1)\" font-size=\"80\" text-rendering=\"geometricPrecision\" \
             {rest}>H</text>"
        );
        let plain = format!("<text x=\"10\" y=\"90\" font-size=\"80\" {rest}>H</text>");
        let [set, turned, plain] = [set, turned, plain].map(|b| draw(&f, &b));
        assert!(most(&set, &turned) <= 2 && most(&set, &plain) > 200, "{rest}：{}", most(&set, &turned));
    }
}

/// かけらの始まりは、画面の 1/64 px に切り捨てる前に f32 に丸める：f64 の積の誤差で、1/4 px の境の字が隣の刻みへ動かない。
#[test]
fn places_are_rounded_before_they_are_cut() {
    let f = noto();
    // 44.375 × 1.4 = 62.125（刻みの境。f64 の積は、わずかに下）
    let scaled = draw(&f, "<g transform=\"scale(1.4)\"><text x=\"44.375\" y=\"30\" font-size=\"20\">H</text></g>");
    let of = |x: f64| draw(&f, &format!("<text x=\"{x}\" y=\"42\" font-size=\"28\">H</text>"));
    let off = [62.25, 62.0].map(|x| most(&scaled, &of(x)));
    assert!(off[0] <= 1 && off[1] > 8, "{off:?}");
}

/// 左の端から遠い字も、かけらの始まりを 1/64 px に切り捨ててから寄せる：1145.89 は 1145.875 になり、0.24 の移動を足しても 1146.125 の
/// 境に届かない。
#[test]
fn far_places_are_cut_too() {
    let f = noto();
    let far = draw(&f, "<g transform=\"translate(-1099.76)\"><text x=\"1145.89\" y=\"90\">g</text></g>");
    let of = |x: f64| draw(&f, &at(x, 90.0, ""));
    assert!(far == of(46.0) && far != of(46.25));
}

/// 続く節の見た目（変形の線形の部分・線の太さ・角・端・破線）が違えば、同じ字でも型を使い回さない：2 つの文字の絵は、1 つずつ描いた
/// 絵の上下に等しい。
#[test]
fn looks_do_not_share_shapes() {
    let f = noto();
    let line = "fill=\"none\" stroke=\"#000\" stroke-width=\"6\"";
    let looks = [
        // 線形の部分の、4 つの値の 1 つずつ
        ("fill=\"#000\"".to_owned(), "transform=\"matrix(-1 0 0 1 110 0)\""),
        ("fill=\"#000\"".to_owned(), "transform=\"matrix(1 .3 0 1 0 -10)\""),
        ("fill=\"#000\"".to_owned(), "transform=\"matrix(1 0 .3 1 -10 0)\""),
        ("fill=\"#000\"".to_owned(), "transform=\"matrix(1 0 0 .5 0 30)\""),
        (line.to_owned(), "stroke-width=\"3\""),
        (line.to_owned(), "transform=\"rotate(180 60 50)\""),
        (line.to_owned(), "stroke-linejoin=\"round\""),
        (line.to_owned(), "stroke-miterlimit=\"1\""),
        (line.to_owned(), "stroke-dasharray=\"9 5\""),
        (format!("{line} stroke-dasharray=\"9 5\""), "stroke-dasharray=\"5 9\""),
        (format!("{line} stroke-dasharray=\"9 5\""), "stroke-dashoffset=\"4\""),
        (format!("{line} stroke-dasharray=\"9 5\""), "stroke-linecap=\"square\""),
        (format!("{line} stroke-dasharray=\"5% 3%\""), ""),
    ];
    for (common, other) in &looks {
        // 同じ属性は、内側の `tspan` で上書きする（変形だけは `text` に書く）
        let inner = if other.starts_with("transform") { "" } else { other };
        let turn = if inner.is_empty() { *other } else { "" };
        let upper = format!("<text x=\"10\" y=\"60\" {common}>Mk</text>");
        let lower = format!("<text x=\"10\" y=\"60\" {common} {turn}><tspan {inner}>Mk</tspan></text>");
        // 破線の % は、外の svg の大きさで決まる
        let view = if other.is_empty() { "width=\"90\" height=\"60\"" } else { "width=\"160\" height=\"160\"" };
        let lower = format!("<svg y=\"80\" overflow=\"visible\" {view}>{lower}</svg>");
        let [both, a, b] = [format!("{upper}{lower}"), upper, lower].map(|body| draw(&f, &body));
        let half = SIDE * SIDE * 2;
        assert!(both[..half] == a[..half] && both[half..] == b[half..], "{common} {other}");
        assert!(ink(&a) > 50.0 && ink(&b) > 50.0 && a[..half] != b[half..], "{common} {other}");
    }
}

/// 同じ破線の並びを受け継ぐ文字でも、長さを解く文脈（破線の始まり・外の svg の大きさ・行の高さ・画面の単位の線）が違えば、型を使い回さない。
#[test]
fn shared_dashes_are_solved_for_each_text() {
    let f = noto();
    let whole = "width=\"160\" height=\"160\"";
    for (dash, view, upper, lower) in [
        ("9 5", [whole; 2], "", "stroke-dashoffset=\"4\""),
        ("9 5", [whole; 2], "stroke-width=\"3\"", "stroke-width=\"6\" vector-effect=\"non-scaling-stroke\""),
        ("5% 3%", [whole, "width=\"90\" height=\"60\""], "", ""),
        ("5% 3%", ["width=\"160\" height=\"60\"", "width=\"90\" height=\"60\""], "", ""),
        ("5% 3%", ["width=\"60\" height=\"160\"", "width=\"60\" height=\"90\""], "", ""),
        ("1lh .5lh", [whole; 2], "style=\"line-height:.3\"", "style=\"line-height:.2\""),
    ] {
        let part = |k: usize, rest: &str| {
            let text = format!("<text x=\"5\" y=\"30\" font-size=\"20\" {rest}>Mk</text>");
            format!("<svg y=\"{}\" overflow=\"visible\" {}><g transform=\"scale(2)\">{text}</g></svg>", 80 * k, view[k])
        };
        let of = |parts: &str| {
            draw(
                &f,
                &format!("<g fill=\"none\" stroke=\"#000\" stroke-width=\"3\" stroke-dasharray=\"{dash}\">{parts}</g>"),
            )
        };
        let (a, b) = (part(0, upper), part(1, lower));
        let [both, a, b] = [format!("{a}{b}"), a, b].map(|p| of(&p));
        let half = SIDE * SIDE * 2;
        assert!(both[..half] == a[..half] && both[half..] == b[half..], "{dash} {lower}");
        assert!(ink(&a) > 50.0 && ink(&b) > 50.0 && a[..half] != b[half..], "{dash} {lower}");
    }
}

/// 合成の小型の大文字（書いた大きさの 0.7 倍で組む）と、その大きさで書いた大文字は、字の形が同じでも、`em` の破線の長さが違う（破線は
/// 書いた大きさで解く）ので、型を使い回さない。
#[test]
fn em_dashes_follow_the_written_size() {
    let f = noto();
    let of = |parts: &str| {
        let look = "fill=\"none\" stroke=\"#000\" style=\"line-height:20px\"";
        draw(&f, &format!("<g font-family=\"'Mplus 1p'\" {look}>{parts}</g>"))
    };
    for (written, small) in [(10, 7), (40, 28)] {
        let dash = "stroke-dasharray=\".3em .1em\"";
        let a =
            format!("<text x=\"5\" y=\"60\" font-size=\"{written}\" font-variant=\"small-caps\" {dash}>abab</text>");
        let b = format!("<text x=\"5\" y=\"140\" font-size=\"{small}\" {dash}>ABAB</text>");
        let [both, a, b] = [format!("{a}{b}"), a, b].map(|p| of(&p));
        let half = SIDE * SIDE * 2;
        assert!(both[..half] == a[..half] && both[half..] == b[half..], "{written}");
        assert!(ink(&a) > 20.0 && ink(&b) > 20.0 && a[..half] != b[half..], "{written}");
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

/// かけらごとに、塗りの全部のあとに線の全部を重ねる（`paint-order` で逆）。
#[test]
fn strokes_lie_over_every_fill() {
    let f = noto();
    // 1 本目の「I」の右の線と、それに重なる 2 本目の「I」の塗り。重なる所は、塗りの全部が先なら 1 本目の線の色、1 字ずつなら 2 本目の塗りの色
    let mark = |place: &str, rest: &str| {
        let body = format!(
            "<text {place} y=\"155\" font-size=\"200\" fill=\"#00f\" stroke=\"red\" stroke-width=\"5\" {rest}>II</text>"
        );
        let p = draw(&f, &body);
        let row = p[100 * SIDE * 4..].as_chunks::<4>().0[..SIDE].to_vec();
        // 左から、変わり目ごとの色
        let mut out = String::new();
        for px in row {
            let c = match px {
                [r, _, b, 255] if r > 250 && b < 5 => 'r',
                [r, _, b, 255] if r < 5 && b > 250 => 'b',
                _ => continue,
            };
            if !out.ends_with(c) {
                out.push(c);
            }
        }
        out
    };
    // 1 つのかけら（字間で寄せる）は、塗りの全部のあとに線の全部。字ごとのかけらは、かけらごとに塗りと線（2 本目の塗りが 1 本目の線を隠す）
    for (place, over, under) in
        [("x=\"20\" letter-spacing=\"-58.8\"", "rbrbrbr", "rbr"), ("x=\"20 29\"", "rbrbr", "rbrbr")]
    {
        assert_eq!(mark(place, ""), over, "{place}");
        assert_eq!(mark(place, "style=\"paint-order:stroke\""), under, "{place}");
        // 破線でも、順は同じ
        assert_eq!(mark(place, "stroke-dasharray=\"900 1\""), over, "{place}");
    }
}

/// 向きの違う marker の中の字は、同じ見た目でも、向きごとに型を作る。
#[test]
fn letters_in_turned_markers_are_made_again() {
    let f = noto();
    let marker = "<marker id=\"m\" orient=\"auto\" markerUnits=\"userSpaceOnUse\" markerWidth=\"160\" \
        markerHeight=\"160\" overflow=\"visible\"><text stroke=\"red\">R</text></marker>";
    let ends = "marker-start=\"url(#m)\" marker-end=\"url(#m)\"";
    let marked = draw(&f, &format!("{marker}<path d=\"M20 60H90V100\" fill=\"none\" {ends}/>"));
    let plain = draw(
        &f,
        "<text stroke=\"red\" transform=\"translate(20 60)\">R</text>\
         <text stroke=\"red\" transform=\"translate(90 100) rotate(90)\">R</text>",
    );
    assert!(most(&marked, &plain) <= 1 && ink(&plain) > 200.0, "{}", most(&marked, &plain));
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
    // 寄せない大きな字の、1 画素より細い線でも
    for look in ["stroke-width=\"1\"", "stroke-width=\".3\"", "stroke-width=\".5\" stroke-dasharray=\"9 4\""] {
        let of = |rest: &str| {
            draw(&f, &at(5.0, 100.0, &format!("font-size=\"300\" fill=\"none\" stroke=\"red\" {look} {rest}")))
        };
        let base = of("");
        assert!(ink(&base) > 50.0, "{look}");
        for v in ["crispEdges", "optimizeSpeed", "geometricPrecision"] {
            assert!(of(&format!("shape-rendering=\"{v}\"")) == base, "{look} {v}");
        }
    }
}

/// `geometricPrecision` の字では、画面の単位の線も、ふつうの線と同じ太さ。
#[test]
fn exact_letters_scale_their_strokes() {
    let f = noto();
    let of = |rest: &str| {
        let line = "fill=\"none\" stroke=\"#000\" stroke-width=\"2\"";
        draw(
            &f,
            &format!("<g transform=\"scale(4)\"><text x=\"2\" y=\"25\" font-size=\"20\" {line} {rest}>aR</text></g>"),
        )
    };
    let fixed = "vector-effect=\"non-scaling-stroke\"";
    assert!(
        of(&format!("{fixed} text-rendering=\"geometricPrecision\"")) == of("text-rendering=\"geometricPrecision\"")
    );
    assert!(ink(&of(fixed)) * 2.0 < ink(&of("")));
}

/// 寄せる字の形は、組んだ大きさに対する 1/1024 の刻みに変形を丸めたもの（Chrome と同じ）：`geometricPrecision` の縮小と、回した字は、
/// 丸めた成分を書いた変形の絵と同じになる。寄せない大きな字は丸めない。
#[test]
fn snapped_letters_round_their_transform() {
    let f = noto();
    let exact = "text-rendering=\"geometricPrecision\"";
    let of = |m: [f64; 4], size: f64, rest: &str| {
        let [a, b, c, d] = m;
        draw(&f, &format!("<text transform=\"matrix({a} {b} {c} {d} 30 120)\" font-size=\"{size}\" {rest}>g</text>"))
    };
    let q = |v: f64| v / 1024.0;
    let (sn, cs) = 24f64.to_radians().sin_cos();
    let turned = [cs, -sn, sn, cs];
    let turned_on = [q(935.0), -q(416.0), q(416.0), q(935.0)];
    let small = [1.0 / 35.0, 0.0, 0.0, 1.0 / 35.0];
    let small_on = [q(29.0), 0.0, 0.0, q(29.0)];
    for (look, pen) in [
        ("", 0.0),
        ("font-weight=\"bold\"", 0.0),
        ("fill=\"none\" stroke=\"#000\"", 3.0),
        ("stroke=\"#000\" stroke-dasharray=\"300 200\"", 3.0),
    ] {
        let (thin, wide) =
            (format!("{look} stroke-width=\"{pen}\""), format!("{look} stroke-width=\"{}\"", pen * 35.0));
        let snapped = of(turned, 100.0, &thin);
        assert!(ink(&snapped) > 100.0, "{look}");
        assert!(snapped == of(turned_on, 100.0, &format!("{thin} {exact}")), "回した字：{look}");
        let snapped = of(small, 3500.0, &format!("{wide} {exact}"));
        assert!(snapped == of(small_on, 3500.0, &format!("{wide} {exact}")), "縮めた字：{look}");
        assert!(snapped != of(small, 3500.0, &wide), "画面の大きさで組んだ字：{look}");
    }
    let large = |m: [f64; 4], size: f64| of(m, size, exact);
    assert!(large(turned, 300.0) != large(turned_on, 300.0) && large(small, 10_500.0) != large(small_on, 10_500.0));
}

/// `font-size` の計算値は 10,000 で頭打ち（Chrome と同じ）：超えた大きさの字は 10,000 の字と同じ絵で、子は頭打ちのあとの値を受け継ぐ。
#[test]
fn font_sizes_stop_at_ten_thousand() {
    let f = noto();
    let of = |body: &str| draw(&f, &format!("<g transform=\"translate(20 120) scale(.008)\">{body}</g>"));
    let whole = of("<text font-size=\"10000\">g</text>");
    let half = of("<text font-size=\"5000\">g</text>");
    assert!(ink(&whole) > 300.0 && ink(&half) > 80.0);
    for body in [
        "<text font-size=\"10001\">g</text>",
        "<text font-size=\"12000\">g</text>",
        "<text style=\"font-size:21300px\">g</text>",
        "<text font-size=\"1e30\">g</text>",
        "<text font-size=\"2000em\">g</text>",
        "<text style=\"font:21300px 'Noto Sans'\">g</text>",
        "<g font-size=\"9000\"><text font-size=\"larger\">g</text></g>",
        "<g font-size=\"21300\"><text>g</text></g>",
        "<g font-size=\"5000\"><text font-size=\"300%\">g</text></g>",
    ] {
        assert!(of(body) == whole, "{body}");
    }
    for body in [
        "<g font-size=\"21300\"><text font-size=\"50%\">g</text></g>",
        "<text font-size=\"21300\"><tspan font-size=\".5em\">g</tspan></text>",
    ] {
        assert!(of(body) == half, "{body}");
    }
    assert!(of("<text font-size=\"9900\">g</text>") != whole);
}

/// 変形も大きさも同じ字でも、`geometricPrecision` とほかの値では、型を使い回さない（丸め方が違う）。
#[test]
fn exact_letters_do_not_share_shapes() {
    let f = noto();
    // 117/4096 倍（29.25 刻み）の 2048 は 58.5 px。`geometricPrecision` なら、形は 58 px
    let of = |y: f64, rest: &str| {
        format!("<text x=\"350\" y=\"{}\" font-size=\"2048\" {rest}>Mk</text>", y * 4096.0 / 117.0)
    };
    let group = |body: &str| draw(&f, &format!("<g transform=\"scale(.028564453125)\">{body}</g>"));
    for look in ["", "fill=\"none\" stroke=\"#000\" stroke-width=\"100\""] {
        let (a, b) = (of(60.0, look), of(140.0, &format!("{look} text-rendering=\"geometricPrecision\"")));
        let [both, a, b] = [format!("{a}{b}"), a, b].map(|body| group(&body));
        let half = SIDE * SIDE * 2;
        assert!(both[..half] == a[..half] && both[half..] == b[half..], "{look}");
        assert!(ink(&a) > 50.0 && ink(&b) > 50.0 && a[..half] != b[half..], "{look}");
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
        (
            "marker の文脈の塗り",
            0,
            format!(
                "<marker id=\"a\" markerUnits=\"userSpaceOnUse\" markerWidth=\"160\" markerHeight=\"160\">\
                     <g fill=\"context-stroke\">{text}</g></marker><path d=\"M0 0L0 1\" stroke=\"#000\" \
                     stroke-width=\".001\" marker-start=\"url(#a)\"/>"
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

/// marker の中の字は、塗りと線のどちらも、文脈の塗りと線で塗れる。
#[test]
fn letters_in_markers_take_the_context_paints() {
    let f = noto();
    let of = |fill: &str, stroke: &str| {
        let text = format!("<text x=\"10\" y=\"60\" stroke-width=\"3\" fill=\"{fill}\" stroke=\"{stroke}\">Rag</text>");
        draw(
            &f,
            &format!(
                "<marker id=\"a\" markerUnits=\"userSpaceOnUse\" markerWidth=\"160\" markerHeight=\"160\">{text}</marker>\
                 <path d=\"M0 0L0 1\" fill=\"#0a0\" stroke=\"#00f\" stroke-width=\".001\" marker-start=\"url(#a)\"/>"
            ),
        )
    };
    assert!(of("context-fill", "context-stroke") == of("#0a0", "#00f"));
    assert!(of("context-stroke", "context-fill") == of("#00f", "#0a0"));
    assert!(of("#0a0", "#00f") != of("#00f", "#0a0"));
}

/// 同じ pattern で塗る字が離れて続いても、どの字の所の絵もタイルに入る：1 字ずつの絵を足したものと同じ。
#[test]
fn tiles_cover_every_letter() {
    let f = noto();
    let of = |text: &str| {
        draw(
            &f,
            &format!(
                "<pattern id=\"p\" patternUnits=\"userSpaceOnUse\" width=\"400\" height=\"300\"><rect width=\"80\" \
                 height=\"300\" fill=\"red\"/><rect x=\"80\" width=\"320\" height=\"300\" fill=\"#00f\"/></pattern>\
                 <text y=\"60\" fill=\"url(#p)\" {text}</text>"
            ),
        )
    };
    let (both, left, right) = (of("x=\"5 120\">HI"), of("x=\"5\">H"), of("x=\"120\">I"));
    let sum: Vec<u8> = left.iter().zip(&right).map(|(&a, &b)| a.max(b)).collect();
    assert!(both == sum && ink(&left) > 100.0 && ink(&right) > 100.0);
    assert!(right.as_chunks::<4>().0.contains(&[0, 0, 255, 255]));
    // 寄せない大きな字でも
    let (both, left, right) = (
        of("font-size=\"300\" x=\"-130 110\">HI"),
        of("font-size=\"300\" x=\"-130\">H"),
        of("font-size=\"300\" x=\"110\">I"),
    );
    let sum: Vec<u8> = left.iter().zip(&right).map(|(&a, &b)| a.max(b)).collect();
    assert!(both == sum && ink(&left) > 100.0 && ink(&right) > 100.0);
    // 後の字が左に来ても
    let (both, right, left) = (
        of("font-size=\"300\" x=\"20 -30\">ll"),
        of("font-size=\"300\" x=\"20\">l"),
        of("font-size=\"300\" x=\"-30\">l"),
    );
    let sum: Vec<u8> = left.iter().zip(&right).map(|(&a, &b)| a.max(b)).collect();
    assert!(both == sum && ink(&left) > 100.0 && ink(&right) > 100.0);
}

/// 斜めに縮む filter（いちばん縮む向きが 0.8 倍を下回る）の最後の写しは、中身の箱で縁を切る：四角い字（Noto Sans の「l」）は、同じ形の
/// 図形とちょうど同じ絵になる。
#[test]
fn filtered_letters_match_the_same_shape() {
    let f = noto();
    let of = |inner: &str| {
        let defs = "<filter id=\"f\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\" color-interpolation-filters=\"sRGB\"><feOffset/></filter>";
        draw(&f, &format!("{defs}<g transform=\"matrix(1 0 .8 .6 3.3 7.7)\"><g filter=\"url(#f)\">{inner}</g></g>"))
    };
    let text = of("<text x=\"-50\" y=\"210\" font-size=\"250\">l</text>");
    assert!(text == of("<path d=\"M-28.75 210V20H-6.75V210Z\"/>") && ink(&text) > 1000.0);
    let line = "stroke=\"red\" stroke-width=\"6\" stroke-linejoin=\"bevel\"";
    let text = of(&format!("<text x=\"-50\" y=\"210\" font-size=\"250\" {line}>l</text>"));
    assert!(text == of(&format!("<path d=\"M-28.75 210H-6.75V20H-28.75Z\" {line}/>")));
}

/// 寄せない字の、1 px より細い線の濃さは、字ごとの向きで変わる：1 つの節の中でも、単色でもグラデーションでも、字ごとに引いた絵と同じ。
#[test]
fn thin_strokes_keep_the_shade_of_each_letter() {
    let f = noto();
    let of = |paint: &str, x: &str, rotate: &str, s: &str| {
        draw(
            &f,
            &format!(
                "<linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x2=\"160\"><stop stop-color=\"red\"/><stop offset=\"1\" \
                 stop-color=\"#00f\"/></linearGradient><g transform=\"scale(1 .3)\"><text x=\"{x}\" rotate=\"{rotate}\" y=\"450\" \
                 font-size=\"300\" fill=\"none\" stroke=\"{paint}\" stroke-width=\".4\">{s}</text></g>"
            ),
        )
    };
    for paint in ["#000", "url(#g)"] {
        let (both, left, right) =
            (of(paint, "0 70", "0 60", "ll"), of(paint, "0", "0", "l"), of(paint, "70", "60", "l"));
        let sum: Vec<u8> = left.iter().zip(&right).map(|(&a, &b)| a.max(b)).collect();
        assert!(ink(&left) > 10.0 && ink(&right) > 10.0, "{paint}：{} {}", ink(&left), ink(&right));
        assert!(both == sum, "{paint}：{}", most(&both, &sum));
    }
}

/// 破線の並びは、数が同じでも単位が違えば別のもの。
#[test]
fn dashes_differ_by_their_unit() {
    let f = noto();
    let row = |y: u32, dash: &str| {
        format!("<text x=\"5\" y=\"{y}\" fill=\"none\" stroke=\"#000\" stroke-dasharray=\"{dash}\">ag</text>")
    };
    let (both, plain, em) =
        (draw(&f, &(row(50, "2") + &row(120, "2em"))), draw(&f, &row(50, "2")), draw(&f, &row(120, "2em")));
    let sum: Vec<u8> = plain.iter().zip(&em).map(|(&a, &b)| a.max(b)).collect();
    assert!(both == sum && ink(&em) > 1.2 * ink(&plain));
}

/// 範囲の外の字から届く線も、範囲に入る：1 列・1 行ずつ描いて、全体と同じ。
#[test]
fn strokes_reach_into_the_region() {
    let f = noto();
    for look in [
        "x=\"60\" y=\"100\" font-size=\"60\" stroke-width=\"24\"",
        "x=\"60.4\" y=\"100\" font-size=\"60\" stroke-width=\".4\"",
        "x=\"-10\" y=\"190\" font-size=\"300\" stroke-width=\"24\"",
        "x=\"-10.3\" y=\"190.3\" font-size=\"300\" stroke-width=\".4\"",
        "x=\"-10.3\" y=\"190.3\" font-size=\"300\" stroke-width=\"1\" font-weight=\"bold\"",
    ] {
        let plan = planned(&f, &format!("<text fill=\"none\" stroke=\"red\" {look}>l</text>")).1;
        let whole = region(&plan, 0, 0, SIDE, SIDE);
        assert!(ink(&whole) > 10.0, "{look}");
        for i in 0..SIDE {
            let (row, col) = (region(&plan, 0, i, SIDE, 1), region(&plan, i, 0, 1, SIDE));
            assert!(row[..] == whole[i * SIDE * 4..][..SIDE * 4], "{look}：{i} 行");
            for (y, p) in col.as_chunks::<4>().0.iter().enumerate() {
                assert!(p[..] == whole[(y * SIDE + i) * 4..][..4], "{look}：{i} 列 {y} 行");
            }
        }
    }
}

/// 塗りはキャンバスの外にあって、線だけが入ってくる字も描く：整数の画素だけずらして中に入れた絵の切り出しと同じ。「l」は幅
/// 0.085〜0.173 em の長方形で、どの例も右の端がキャンバスの左の端の外にある。終わりの例は、合成の太字のとがった先だけが入る「(」。
#[test]
fn thin_and_bold_strokes_reach_in_from_outside() {
    let f = noto();
    for look in [
        // 寄せる字
        "x=\"-20\" font-size=\"60\" stroke-width=\"24\"",
        // 寄せない字：太い線・1 px より細い線（太さの半分より外の画素にも届く）・合成の太字の縁に引く線
        "x=\"-58\" font-size=\"300\" stroke-width=\"24\"",
        "x=\"-52.25\" font-size=\"300\" stroke-width=\".25\"",
        "x=\"-55\" font-size=\"300\" stroke-width=\".25\" font-weight=\"bold\"",
        "x=\"-55\" font-size=\"300\" stroke-width=\"2\" font-weight=\"bold\"",
        "x=\"-109\" dy=\"-90\" font-size=\"300\" stroke-width=\".25\" stroke-linejoin=\"round\" font-weight=\"bold\" \
         font-family=\"'Mplus 1p'\"",
    ] {
        let letter = if look.contains("Mplus") { "(" } else { "l" };
        let text = format!("<text y=\"190\" fill=\"none\" stroke=\"red\" {look}>{letter}</text>");
        let outside = planned(&f, &text).1;
        let inside = planned(&f, &format!("<g transform=\"translate(80)\">{text}</g>")).1;
        let (a, b) = (region(&outside, 0, 0, SIDE - 80, SIDE), region(&inside, 80, 0, SIDE - 80, SIDE));
        assert!(ink(&a) > 1.0, "{look}：{}", ink(&a));
        // 細い線の濃さは、座標の丸めで 1 だけ違いうる
        assert!(most(&a, &b) <= 1, "{look}：{}", most(&a, &b));
    }
}

/// 輪郭の箱がキャンバスの外にある字も、太字の縁・とがった先・傾きと回転で入ってくる分を描く：整数の画素だけずらして中に入れた絵の
/// 切り出しと同じ。
#[test]
fn bold_and_slanted_letters_reach_in_from_outside() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/");
    let f =
        font_set(&["NotoSans-Regular", "Yellowtail-Regular"].map(|n| std::fs::read(format!("{dir}{n}.ttf")).unwrap()));
    for (text, (dx, dy)) in [
        // 寄せる字の、太字の塗りの縁
        ("<text x=\"0\" y=\"-1.65\" font-size=\"240\" font-weight=\"700\">H</text>", (0, 80)),
        // 寄せる太字の線の、限りの大きいとがった先
        (
            "<text x=\"-130.2\" y=\"176.9\" font-family=\"Yellowtail\" font-size=\"120\" font-weight=\"700\" fill=\"none\" \
             stroke=\"#000\" stroke-miterlimit=\"30\">F</text>",
            (80, 0),
        ),
    ] {
        let outside = planned(&f, text).1;
        let inside = planned(&f, &format!("<g transform=\"translate({dx} {dy})\">{text}</g>")).1;
        let (w, h) = (SIDE - dx, SIDE - dy);
        let (a, b) = (region(&outside, 0, 0, w, h), region(&inside, dx, dy, w, h));
        assert!(ink(&a) > 0.05, "{text}：{}", ink(&a));
        assert!(most(&a, &b) <= 1, "{text}：{}", most(&a, &b));
    }
}

/// 回した大きな斜体（寄せない字）は、傾けてから回す：傾き 1/4 の変形を書いた立体と同じ絵。
#[test]
fn large_italics_slant_before_they_turn() {
    let f = noto();
    let of = |turn: &str, rest: &str| {
        let text = format!("<text font-size=\"300\" {rest}>H</text>");
        draw(&f, &format!("<g transform=\"rotate(20 80 80) translate(20 150) {turn}\">{text}</g>"))
    };
    let (italic, skewed, plain) = (of("", "font-style=\"italic\""), of("matrix(1 0 -.25 1 0 0)", ""), of("", ""));
    assert!(most(&italic, &skewed) <= 2 && most(&italic, &plain) > 200, "{}", most(&italic, &skewed));
}

/// 塗りの全部のあとに線の全部を描く順は、寄せない字が混じっても守る：太すぎて寄せない線は、寄せる塗りをすべて覆う。
#[test]
fn huge_strokes_cover_every_fill() {
    let f = noto();
    let wide = ["65000", "66000", "70000", "200000"].map(|w| (w, "HagM"));
    // 1e39 は、点が f32 の範囲を超える（まっすぐな字だけ。型の箱が大きいので、1 字ずつ描く道に回る）
    for (width, text) in wide.into_iter().chain([("1e39", "l"), ("1e39", "H")]) {
        let p = draw(&f, &format!("<text x=\"10\" y=\"60\" stroke=\"red\" stroke-width=\"{width}\">{text}</text>"));
        assert!(p.as_chunks::<4>().0.iter().all(|c| *c == [255, 0, 0, 255]), "{width} {text}");
    }
    // 曲線のある字を桁外れに太い線で描くと、割る数が増えて手間で断る（線を黙って落とさない。`o` は、点を無限大に丸めると辺が 1 本も残らない）
    for text in ["a", "o"] {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"160\" height=\"160\">\
             <text x=\"10\" y=\"60\" stroke=\"red\" stroke-width=\"1e300\">{text}</text></svg>"
        );
        let opts = ParseOptions { style: STYLE, ..ParseOptions::DEFAULT };
        let tree = sumie::parse(svg.as_bytes(), &opts, &Never).unwrap();
        let tree = tree.build(&Resources::with_fonts(&f), &Never).unwrap();
        let limits = RenderLimits { plan_work: 1 << 28, ..RenderLimits::DEFAULT };
        let refused = tree.estimate(&RenderOptions { limits, ..RenderOptions::DEFAULT }, &Never);
        assert!(matches!(&refused, Err(Error::Limit(l)) if l.resource == Resource::Work), "{text} {refused:?}");
    }
}

/// 破線の長さを、書いた要素の縦書きの向きで解いた文字と、横書きの向きで解いた文字とで、型を使い回さない（`vi` は、縦書きならキャンバスの
/// 高さで決まる）。
#[test]
fn dashes_solved_in_vertical_text_are_not_shared() {
    let f = noto();
    let of = |parts: &str| {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"60\" fill=\"none\" stroke=\"#000\" \
             stroke-width=\"2\">{parts}</svg>"
        );
        let doc =
            sumie::parse(svg.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never).unwrap();
        let tree = doc.build(&Resources::with_fonts(&f), &Never).unwrap();
        region(&tree.plan(&RenderOptions::DEFAULT, &Never).unwrap(), 0, 0, 200, 60)
    };
    let a = "<text x=\"5\" y=\"40\" style=\"stroke-dasharray:3vi 2vi\">HH</text>";
    let b = "<g style=\"writing-mode:vertical-rl;stroke-dasharray:3vi 2vi\"><text x=\"105\" y=\"40\" \
             style=\"writing-mode:horizontal-tb\">HH</text></g>";
    let [both, a, b] = [format!("{a}{b}"), a.to_owned(), b.to_owned()].map(|p| of(&p));
    let sum: Vec<u8> = a.iter().zip(&b).map(|(&a, &b)| a.max(b)).collect();
    assert!(both == sum && ink(&a) > 50.0 && ink(&b) > 50.0);
    // 破線の刻みは違う
    assert!((0..60).any(|y| (0..90).any(|x| a[(y * 200 + x) * 4 + 3] != b[(y * 200 + x + 100) * 4 + 3])));
}

/// 輪郭が原点から約 2²² 画素離れた（壊れた書体の）字でも、線は決まった箱の縁で切れずに、置いた所まで届く。
#[test]
fn strokes_of_far_outlines_are_not_cut() {
    use sumie_testkit::font_gen::glyph::{Part, composite, simple};
    use sumie_testkit::font_gen::item::char_font;
    // 約 2,048 em 下の四角を、部品の行列でほぼ 2 倍ずつ、3 度離す（下の端は 16,382 em）
    let twice = |g| composite([0; 4], &[Part::at(g, 0, 0).matrix(&[0x7fff])]);
    let square = simple(&[&[(0, -32767, true), (2, -32767, true), (2, -32765, true), (0, -32765, true)]]);
    let shapes = [vec![], twice(2), twice(3), twice(4), square, vec![], vec![], vec![]];
    let f = font_set(&[char_font("Far", "Regular", 400, "ABCD").with_upem(16).with_glyf(&shapes, true).build()]);
    let text = "<text x=\"60\" y=\"-4194300\" font-family=\"Far\" font-size=\"256\" fill=\"none\" stroke=\"red\" \
                stroke-width=\"1200\">A</text>";
    // 線の下の縁は y = 92。箱の縁で切れると 4 になる
    let col: Vec<i32> = alpha(&draw(&f, text)).into_iter().skip(80).step_by(SIDE).collect();
    assert!(col[..91].iter().all(|&a| a == 255) && col[94..].iter().all(|&a| a == 0), "{col:?}");
}

/// 作った型の箱が 65,536 画素を超える線は寄せない（字の原点をずらしただけ縁が動く）。超えなければ寄せる。
#[test]
fn oversized_strokes_are_not_snapped() {
    let f = noto();
    for (width, snapped) in [(130_000.0, false), (65_600.0, false), (65_300.0, true)] {
        let of = |x: f64| {
            let x = x + width / 2.0;
            draw(
                &f,
                &format!("<text x=\"{x}\" y=\"60\" fill=\"none\" stroke=\"red\" stroke-width=\"{width}\">l</text>"),
            )
        };
        let (a, b) = (of(50.02), of(50.1));
        assert!(ink(&a) > 1_000.0 && ink(&a) < 24_000.0, "{width}：{}", ink(&a));
        assert_eq!(a == b, snapped, "{width}");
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

/// 字の本体がキャンバスの外でも、線の届く所は描く（寄せる字・寄せない字・太字・傾き）。
#[test]
fn strokes_reach_in_from_outside() {
    let f = noto();
    for (size, rest) in [
        (40, "stroke-width=\"24\""),
        (40, "stroke-width=\"24\" stroke-dasharray=\"9 1\""),
        (40, "stroke-width=\"24\" font-weight=\"bold\" font-style=\"italic\""),
        (300, "stroke-width=\"24\""),
    ] {
        // 右の端（送りの 0.1 em ほど手前）が x = 0 の 6 画素ほど左に来る字と、それを 80 画素ずらしたもの
        let of = |x: i32| {
            let text = format!(
                "<text x=\"{x}\" y=\"90\" font-size=\"{size}\" text-anchor=\"end\" fill=\"none\" stroke=\"#000\" {rest}>H</text>"
            );
            draw(&f, &text)
        };
        let at = size / 10 - 6;
        let (out, inside) = (of(at), of(at + 80));
        assert!(ink(&out) > 20.0, "{size} {rest} {}", ink(&out));
        assert!(is_shifted(&out, &inside, 80, 0), "{size} {rest}");
    }
}

/// 太字の線は、太字の幅だけ太い線になる：線の墨は、太さの和に比例する。傾けた字の線は、傾いた塗りの縁に沿う。
#[test]
fn synthetic_styles_reach_the_stroke() {
    let f = noto();
    let line = |rest: &str| {
        draw(&f, &format!("<text x=\"20\" y=\"110\" font-size=\"100\" fill=\"none\" stroke=\"#000\" {rest}>I</text>"))
    };
    // 100 px の太字の幅は 100 / 24 ほど（大きさで変わる）
    let (thin, wide, bold) = (
        ink(&line("stroke-width=\"2\"")),
        ink(&line("stroke-width=\"6\"")),
        ink(&line("stroke-width=\"2\" font-weight=\"bold\"")),
    );
    assert!(bold > thin * 1.8 && bold < wide * 1.2, "{thin} {bold} {wide}");
    // 塗りの縁（α が半ば）の画素は、線がほとんど覆う（寄せる字・破線を通る字・256 px を超える寄せない字）
    for (size, rest) in [
        (100, "stroke-width=\"3\""),
        (100, "stroke-width=\"3\" stroke-dasharray=\"40 .01\""),
        (300, "stroke-width=\"3\""),
    ] {
        let of = |rest: &str| {
            draw(&f, &format!("<text x=\"20\" y=\"150\" font-size=\"{size}\" font-style=\"italic\" {rest}>I</text>"))
        };
        let (fill, edge) = (of(""), of(&format!("fill=\"none\" stroke=\"#000\" {rest}")));
        let (mut on, mut all) = (0, 0);
        for (a, e) in alpha(&fill).into_iter().zip(alpha(&edge)) {
            if (64..192).contains(&a) {
                all += 1;
                on += u32::from(e > 200);
            }
        }
        assert!(all > 100 && on * 10 >= all * 9, "{size} {rest}：{on} / {all}");
    }
}

/// 曲がりの半径より太い線は、丸い所の中に穴を残し、角のある所は中まで塗る（図形の線と同じ。ADR-99 (2)）。寄せる字でも寄せない字でも、
/// 同じ輪郭の図形の線と穴の大きさが揃う。
#[test]
fn thick_strokes_leave_holes_in_round_parts() {
    let f = noto();
    for size in [60, 250, 260] {
        // 真ん中の画素：Noto Sans の「.」は丸、「l」は縦の棒
        let middle = |c: char, by: f64| {
            let (w, y) = (by * f64::from(size), 80.0 + f64::from(size) * if c == '.' { 0.06 } else { 0.35 });
            let text = format!(
                "<text x=\"80\" y=\"{y}\" font-size=\"{size}\" text-anchor=\"middle\" fill=\"none\" stroke=\"#000\" \
                 stroke-width=\"{w}\">{c}</text>"
            );
            alpha(&draw(&f, &text))[80 * SIDE + 80]
        };
        // 太さの半分（0.15 em）は、点の半径（約 0.065 em）より大きい：裏返った縁の内側に穴が残る
        assert_eq!((middle('.', 0.3), middle('l', 0.3)), (0, 255), "{size}");
    }
}

/// 合成の太字の線：256 px までは太字の幅だけ太い 1 本、超えれば、太らせた輪郭の 3 本（元と両側）に書いた太さで引く。
#[test]
fn large_bold_strokes_follow_three_outlines() {
    let f = noto();
    let of = |size: i32, x: i32, rest: &str| {
        draw(
            &f,
            &format!(
                "<text x=\"{x}\" y=\"180\" font-size=\"{size}\" font-weight=\"bold\" fill=\"none\" stroke=\"#000\" {rest}>I</text>"
            ),
        )
    };
    // 縦の棒を横に切った、墨の続きの数
    let runs = |p: &[u8]| {
        let row = &alpha(p)[90 * SIDE..91 * SIDE];
        row.iter().zip(row.iter().skip(1)).filter(|&(&a, &b)| a < 32 && b >= 32).count()
    };
    assert_eq!((runs(&of(250, 20, "")), runs(&of(300, 20, ""))), (2, 6));
    // 長方形 1 つの字（「l」）は、外側の 1 本だけ（Chrome と同じ）
    let bar = "<text x=\"20\" y=\"180\" font-size=\"300\" font-weight=\"bold\" fill=\"none\" stroke=\"#000\">l</text>";
    assert_eq!(runs(&draw(&f, bar)), 2);
    assert_eq!(runs(&of(300, 20, "stroke-dasharray=\"400 1\"")), 6);
    // 元の輪郭がキャンバスの外でも、外側の輪郭の線は届く（「l」は長方形なので、字の端がそのまま線の端になる）
    let bar = |x: i32| {
        let style = "font-size=\"600\" font-weight=\"bold\" fill=\"none\" stroke=\"#000\" stroke-linejoin=\"round\"";
        draw(&f, &format!("<text x=\"{x}\" y=\"180\" {style}>l</text>"))
    };
    let whole = alpha(&bar(20));
    let edge = whole[90 * SIDE..91 * SIDE].iter().position(|&a| a > 0).unwrap();
    for part in [9, 2] {
        let dx = SIDE - edge - part;
        let far = alpha(&bar(20 + dx as i32));
        let off = (0..SIDE * SIDE).filter(|i| i % SIDE >= dx).map(|i| (whole[i - dx] - far[i]).abs()).max();
        assert!(off <= Some(4) && far[91 * SIDE - part..91 * SIDE].iter().any(|&a| a > 32), "{part} {edge} {off:?}");
    }
}

/// 見積もりが通れば、計画と描く段は手間で断らない：札（1 枚ずつ違う角度）と行（交互の見た目）の升で、手間と確保の上限を公開の見積もりの
/// 値にしても描け、計画の手間をその 1/3 にすれば（返す値は本体の約 2 倍なので、本体を下回る）断る。本体ちょうどの境は
/// `plan/tests/letters.rs` の `estimates_count_the_estimate_inside` が見る。
#[test]
fn estimates_are_enough_for_the_later_stages() {
    let f = noto();
    let halo = "font-size=\"11\" stroke=\"#fff\" paint-order=\"stroke\"";
    let mut works = Vec::new();
    for (n, turned) in [(20, true), (200, true), (20, false), (200, false)] {
        for words in ["Marina Bay", "本町三丁目"] {
            let look = |i: i32| match turned {
                true => {
                    let (x, y, deg) = (i * 37 % 140, i * 53 % 150, f64::from(i) * 1.7);
                    format!("stroke-width=\"2.5\" transform=\"translate({x} {y}) rotate({deg})\"")
                }
                false => format!("y=\"{}\" stroke-width=\"{}\"", i % 16 * 10, 1 + i % 3),
            };
            let body: String = (0..n).map(|i| format!("<text {halo} {}>{words}</text>", look(i))).collect();
            let svg =
                format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{SIDE}\" height=\"{SIDE}\">{body}</svg>");
            let parsed = ParseOptions { style: STYLE, ..ParseOptions::DEFAULT };
            let doc = sumie::parse(svg.as_bytes(), &parsed, &Never).unwrap();
            let tree = doc.build(&Resources::with_fonts(&f), &Never).unwrap();
            let est = tree.estimate(&RenderOptions::DEFAULT, &Never).unwrap();
            let limits = RenderLimits {
                plan_work: est.plan.work,
                plan_bytes: est.plan.result_bytes,
                render_work: est.render.work,
                // 計画と描く段の、一時の確保の大きい方
                temp_bytes: est.render.peak_bytes.max(est.plan.peak_bytes - est.plan.result_bytes),
                ..RenderLimits::DEFAULT
            };
            let what = format!("{n} {turned} {words}");
            let tight = RenderOptions { limits, ..RenderOptions::DEFAULT };
            assert_eq!(tree.estimate(&tight, &Never), Ok(est), "{what}");
            let plan = tree.plan(&tight, &Never).unwrap_or_else(|e| panic!("{what}：{e:?}"));
            assert!(ink(&region(&plan, 0, 0, SIDE, SIDE)) > 100.0, "{what}");
            // 返す手間には、計画が中で走らせる見積もりの分も入っている。上限と比べるのは本体だけ
            let less = RenderLimits { plan_work: est.plan.work / 3, ..limits };
            let refused = tree.plan(&RenderOptions { limits: less, ..RenderOptions::DEFAULT }, &Never);
            assert!(matches!(&refused, Err(Error::Limit(l)) if l.resource == Resource::Work), "{what}：{refused:?}");
            works.push(est.plan.work);
        }
    }
    // 角度の違う札は型を使い回せず、数に比例する。行は、増えても型は増えない
    assert!(works[2] > 8 * works[0] && works[3] > 8 * works[1], "{works:?}");
    assert!(works[6] < 6 * works[4] && works[7] < 6 * works[5], "{works:?}");
}

/// clipPath の中で重なる字は、直に描いた字と同じに重なる（Chrome と同じ）：寄せる字・寄せない字・節の分かれた字。
#[test]
fn clip_paths_layer_letters_like_direct_ones() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/");
    let fonts =
        font_set(&["Yellowtail-Regular", "NotoSans-Regular"].map(|n| std::fs::read(format!("{dir}{n}.ttf")).unwrap()));
    for (style, text) in [
        ("font-family=\"Yellowtail\" font-size=\"12.5\"", "minimum hummingbird"),
        ("font-family=\"Yellowtail\" font-size=\"300\"", "mm"),
        ("font-family=\"Yellowtail\" font-size=\"20.5\"", "mi<tspan fill=\"red\">ni</tspan>mum"),
        ("font-size=\"40.5\" letter-spacing=\"-12\"", "Hag"),
        ("font-size=\"30.5\" letter-spacing=\"-9\" font-weight=\"700\" rotate=\"9\"", "Hag"),
    ] {
        let text = format!("<text x=\"4\" y=\"90\" {style}>{text}</text>");
        let direct = draw(&fonts, &text);
        assert!(alpha(&direct).contains(&255), "{text}");
        let cut =
            format!("<clipPath id=\"c\">{text}</clipPath><path d=\"M0 0H{SIDE}V{SIDE}H0z\" clip-path=\"url(#c)\"/>");
        let far = alpha(&direct).iter().zip(alpha(&draw(&fonts, &cut))).map(|(a, b)| (a - b).abs()).max().unwrap();
        // 節の分かれた字は、別の子の層なら丸めが 1 だけ違いうる
        assert!(far <= i32::from(text.contains("tspan")), "{far}：{text}");
    }
}

/// clipPath の中の、型の変形の丸めで大きくなる字（`geometricPrecision` の、大きな `font-size` を縮めた字）は、丸める前の箱で切れない。
#[test]
fn clip_paths_hold_letters_that_grow_by_rounding() {
    let f = noto();
    for (place, size) in [
        ("translate(4 150) scale(.0132)", 10_000),
        ("translate(150 150) scale(-.0132 .0132)", 10_000),
        ("translate(4 4) scale(.0132) rotate(90)", 10_000),
        ("translate(20 100) scale(.0125)", 5_000),
        ("translate(20 100)", 40),
    ] {
        let text =
            format!("<text transform=\"{place}\" font-size=\"{size}\" text-rendering=\"geometricPrecision\">H</text>");
        let direct = alpha(&draw(&f, &text));
        assert!(direct.contains(&255), "{place}");
        let cut =
            format!("<clipPath id=\"c\">{text}</clipPath><path d=\"M0 0H{SIDE}V{SIDE}H0z\" clip-path=\"url(#c)\"/>");
        let far = direct.iter().zip(alpha(&draw(&f, &cut))).map(|(a, b)| (a - b).abs()).max().unwrap();
        assert_eq!(far, 0, "{place}");
    }
}
