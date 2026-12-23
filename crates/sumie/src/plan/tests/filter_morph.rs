//! feMorphology（M4 の単位 E2a。ADR-212）を、読む → 木 → 計画 → 描く の全体で確かめる：Chrome 158 の出力との照らし、素朴な
//! 窓の最小・最大との一致、意味の決まり（入りのまま・頭打ち・operator）、描く段までの確かめ（`fuzzing::render_ops`：形の約束・
//! 見積もり ≥ 実際・範囲の一致）。

use super::filter_image::{check, doc64, draw};
use super::*;

mod data;

/// feMorphology は Chrome と同じ（ADR-212）：半径は軸ごとにプリミティブの座標系の画素へ `⌊v + 0.5⌋` で丸め（`RADIUS`・`UNITS`。
/// 積がちょうど x.5 になる書き方も同じ向きに丸まるよう、f32 で読んで単位・拡大の順に f32 で掛ける：`UNITS` の `tie-*`）、
/// 両方 0・負・壊れた文法は入りのまま、知らない operator は erode（`OPERATOR`）。値は自分の色の空間の乗算済み 8 ビットの成分
/// ごとの最小・最大（`SPACE`）、中身は filter の領域で切らずに読み、前の結果はその部分領域の外が透明で、結果は自分の部分領域で
/// 切る（`EDGE`）。半径は 256 画素で頭打ち（`CAP`）。どれも画素まで同じ。連鎖（`CHAIN`）はぼかしの縁の ±1 を除いて同じ。
/// 回した・斜めの群の下（`LOCAL`）は局所の面の縁の反エイリアスの差だけ（半径に掛ける倍率は Chrome の f32 の式：`f32-rot*`。回した
/// 要素の filter の層の中の子は外の層の倍率を受け継ぐ：`f32-layer-*`。marker の二等分の向きの中身：`f32-marker-mid-*`）。
/// 既知の差は `KNOWN`（ADR-212 (4)：Chrome の erode の見切り・Chrome の f32 の幾何（入れ子の変形の積・外接矩形）の
/// 誤差で決まる丸めの向き・合成の層の中の広がりを Chrome が切る形）。
#[test]
fn morphology_matches_chrome() {
    for (name, cases) in [
        ("radius", data::RADIUS),
        ("operator", data::OPERATOR),
        ("space", data::SPACE),
        ("edge", data::EDGE),
        ("chain", data::CHAIN),
        ("units", data::UNITS),
        ("cap", data::CAP),
        ("local", data::LOCAL),
        ("known", data::KNOWN),
    ] {
        let bad = check(cases);
        assert!(bad.is_empty(), "{name}：{bad:#?}");
    }
    // 半径・operator・色の空間・端・単位と拡大・頭打ちの組は、どれも Chrome と画素まで同じ
    let exact = data::RADIUS
        .iter()
        .chain(data::OPERATOR)
        .chain(data::SPACE)
        .chain(data::EDGE)
        .chain(data::UNITS)
        .chain(data::CAP);
    for c in exact {
        assert_eq!(c.4, 0, "{}", c.0);
    }
    // 連鎖はぼかしの縁の ±1 まで、回した・斜めの群の下は局所の面の縁の ±2 まで
    for c in data::CHAIN {
        assert!(c.4 <= 1, "{}：許す差 {}", c.0, c.4);
    }
    for c in data::LOCAL {
        assert!(c.4 <= 2, "{}：許す差 {}", c.0, c.4);
    }
    // sRGB の回した形は画素まで同じ（最後の写しの重みが Chrome と同じ）
    let turned: Vec<_> = data::KNOWN.iter().filter(|c| c.0.starts_with("rot30-srgb-")).collect();
    assert_eq!(turned.len(), 2);
    assert!(turned.iter().all(|c| c.4 == 0));
}

/// 120 × 80 の文書：中身（グラデーションの矩形・半透明の円・線）に `attr`（filter の並び）を掛ける（群の変形 `t`）。
fn doc(t: &str, defs: &str, attr: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs>\
         <linearGradient id=\"gr\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0\" stop-color=\"#f40\" stop-opacity=\".9\"/>\
         <stop offset=\".5\" stop-color=\"#2c4\" stop-opacity=\".5\"/><stop offset=\"1\" stop-color=\"#14f\"/></linearGradient>\
         <rect id=\"t\" x=\"2\" y=\"2\" width=\"14\" height=\"10\" fill=\"#c33\" fill-opacity=\".8\"/>{defs}</defs>\
         <g transform=\"{t}\"><g {attr}><rect x=\"30\" y=\"18\" width=\"50\" height=\"36\" fill=\"url(#gr)\"/>\
         <circle cx=\"80\" cy=\"52\" r=\"13\" fill=\"#fc0\" fill-opacity=\".7\"/>\
         <path d=\"M24 60 L52 66 L70 58\" fill=\"none\" stroke=\"#036\" stroke-width=\"3\"/></g></g></svg>"
    )
}

/// 格子・回転・斜めの群の変形。
const FRAMES: [&str; 3] = ["", "rotate(23 60 40)", "matrix(1.3 .2 -.4 .9 10 5)"];

/// 大きな領域の filter の要素。
fn big(id: &str, attrs: &str, body: &str) -> String {
    format!(
        "<filter id=\"{id}\" filterUnits=\"userSpaceOnUse\" x=\"-60\" y=\"-60\" width=\"240\" height=\"200\" {attrs}>{body}</filter>"
    )
}

const SRGB: &str = "color-interpolation-filters=\"sRGB\"";

/// 乗算済みの RGBA8 の絵 `px`（`w` × `h`。外は透明）の、半径 `rx`・`ry` の窓の成分ごとの最小（`dilate` なら最大）。
fn naive(px: &[u8], w: usize, h: usize, (rx, ry): (i64, i64), dilate: bool) -> Vec<u8> {
    let at = |x: i64, y: i64, c: usize| -> u8 {
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 { 0 } else { px[(y as usize * w + x as usize) * 4 + c] }
    };
    let mut out = vec![0u8; px.len()];
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            for c in 0..4 {
                let all =
                    (y - ry..=y + ry).flat_map(|v| (x - rx..=x + rx).map(move |u| (u, v))).map(|(u, v)| at(u, v, c));
                out[(y as usize * w + x as usize) * 4 + c] = if dilate { all.max() } else { all.min() }.unwrap();
            }
        }
    }
    out
}

/// 格子の sRGB の filter では、結果は filter のない絵（乗算済みの 8 ビット）の窓の成分ごとの最小・最大そのもの（中身は
/// キャンバスの内。半透明の重なり・反エイリアスの縁・端数の矩形・線を含む。グラデーションは層の左上からのディザの位置で
/// 値が変わるので入れない）：軸ごとの半径・片方だけ・倍率の下の丸め。
#[test]
fn morphology_is_the_window_extreme_of_the_plain_picture() {
    let flat = |size: &str, defs: &str, attr: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" {size}><defs>{defs}</defs><g {attr}>\
             <rect x=\"30\" y=\"18\" width=\"50\" height=\"36\" fill=\"#2c4\" fill-opacity=\".5\"/>\
             <circle cx=\"80\" cy=\"52\" r=\"13\" fill=\"#fc0\" fill-opacity=\".7\"/>\
             <rect x=\"40.5\" y=\"25.25\" width=\"12\" height=\"9.5\" fill=\"#f40\"/>\
             <path d=\"M24 60 L52 66 L70 58\" fill=\"none\" stroke=\"#036\" stroke-width=\"3\"/></g></svg>"
        )
    };
    let size = "width=\"120\" height=\"80\"";
    let plain = draw(&flat(size, "", ""));
    let (w, h) = (plain.1 as usize, plain.2 as usize);
    for (radius, r) in
        [("1", (1, 1)), ("2", (2, 2)), ("3 1", (3, 1)), ("0 4", (0, 4)), ("5 0", (5, 0)), ("7.5 2.49", (8, 2))]
    {
        for (op, dilate) in [("erode", false), ("dilate", true)] {
            let f = big("f", SRGB, &format!("<feMorphology operator=\"{op}\" radius=\"{radius}\"/>"));
            let got = draw(&flat(size, &f, "filter=\"url(#f)\""));
            assert!(got.0 == naive(&plain.0, w, h, r, dilate), "{op} {radius}");
        }
    }
    // 倍率 2 の下：半径は画素で 2 倍（1.2 → 2.4 → 2、0.3 → 0.6 → 1）
    let size = "width=\"240\" height=\"160\" viewBox=\"0 0 120 80\"";
    let plain = draw(&flat(size, "", ""));
    assert_eq!((plain.1, plain.2), (240, 160));
    for (op, dilate) in [("erode", false), ("dilate", true)] {
        let f = big("f", SRGB, &format!("<feMorphology operator=\"{op}\" radius=\"1.2 0.3\"/>"));
        let got = draw(&flat(size, &f, "filter=\"url(#f)\""));
        assert!(got.0 == naive(&plain.0, 240, 160, (2, 1), dilate), "{op}");
    }
}

/// 両方の半径が 0（どの面でも 0 に丸まる値）・負・壊れた文法（Chrome の断る数の書き方：正の指数が 38 を超えるものを含む）の
/// feMorphology は入りをそのまま通す（同じ所に置いた feOffset と同じ絵）。片方が負ならその軸は 0。知らない operator は erode。
/// 頭・間・末のどこでも。
#[test]
fn zero_and_broken_radii_pass_the_input_through() {
    let around = |m: &str| {
        [
            big("f", "", m),
            big("g", SRGB, &format!("<feGaussianBlur stdDeviation=\"1.5\"/>{m}<feOffset dx=\"3\" dy=\"2\"/>")),
            big("h", "", &format!("<feColorMatrix type=\"hueRotate\" values=\"90\" result=\"k\"/><feFlood flood-color=\"#036\" flood-opacity=\".5\"/>{}", m.replace("/>", " in=\"k\"/>"))),
        ]
        .concat()
    };
    let pass = "<feOffset/>";
    for t in FRAMES {
        for id in ["f", "g", "h"] {
            let attr = format!("filter=\"url(#{id})\"");
            let want = draw(&doc(t, &around(pass), &attr));
            for radius in
                ["0", "0 0", "0.3", "0.2 0.4", "-1", "-3 -2", "abc", "1 2 3", "2;", "2 abc", "", "1e39", "2 1e300"]
            {
                for op in ["erode", "dilate"] {
                    let m = format!("<feMorphology operator=\"{op}\" radius=\"{radius}\"/>");
                    assert!(draw(&doc(t, &around(&m), &attr)) == want, "{t:?} {id} {op} {radius:?}");
                }
            }
            let m = "<feMorphology operator=\"dilate\"/>";
            assert!(draw(&doc(t, &around(m), &attr)) == want, "{t:?} {id}：radius を書かない");
            // 片方が負：その軸は 0
            for (a, b) in [("2 -1", "2 0"), ("-1 3", "0 3"), ("-0.4 2", "0 2")] {
                let m = |r: &str| format!("<feMorphology operator=\"dilate\" radius=\"{r}\"/>");
                assert!(draw(&doc(t, &around(&m(a)), &attr)) == draw(&doc(t, &around(&m(b)), &attr)), "{t:?} {id} {a}");
                assert!(draw(&doc(t, &around(&m(a)), &attr)) != want, "{t:?} {id} {a}：素通しでない");
            }
            // 知らない operator は erode
            let erode = draw(&doc(t, &around("<feMorphology operator=\"erode\" radius=\"2\"/>"), &attr));
            for op in ["foo", "DILATE", " dilate ", "", "erode dilate"] {
                let m = format!("<feMorphology operator=\"{op}\" radius=\"2\"/>");
                assert!(draw(&doc(t, &around(&m), &attr)) == erode, "{t:?} {id} {op:?}");
            }
            assert!(
                draw(&doc(t, &around("<feMorphology radius=\"2\"/>"), &attr)) == erode,
                "{t:?} {id}：operator を書かない"
            );
            assert!(erode != want, "{t:?} {id}：erode は素通しでない");
        }
    }
}

/// 半径は、プリミティブの座標系の画素で 256 で頭打ち（ADR-212 (1)）：257・1e6・1e38 は 256 と同じ絵で、255 とは違う。dilate は
/// 4 画素の四角が左右へ 256 ずつ広がり、erode は 256 より細い形を消して太い形を 256 ずつ削る（Chrome が透明にする、頭打ち前の
/// 半径の 2 倍 ≥ 入りの箱の癖は写さない：`KNOWN` の `erode-280`）。倍率の下でも画素で頭打ち。
#[test]
fn radii_beyond_the_cap_draw_the_capped_window() {
    let wide = |op: &str, r: &str, t: &str, body: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"640\" height=\"12\"><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-400\" y=\"-400\" width=\"1500\" height=\"900\" {SRGB}>\
             <feMorphology operator=\"{op}\" radius=\"{r}\"/></filter><g transform=\"{t}\"><g filter=\"url(#f)\">{body}</g></g></svg>"
        )
    };
    let dot = "<rect x=\"300\" y=\"4\" width=\"4\" height=\"4\" fill=\"#2060a0\"/>";
    let bar = "<rect x=\"20\" y=\"2\" width=\"600\" height=\"8\" fill=\"#2060a0\"/><rect x=\"4\" y=\"2\" width=\"12\" height=\"8\" fill=\"#fc0\"/>";
    // 行 6 の、α のある列の端
    let span = |src: &str| {
        let (px, w, _) = draw(src);
        let row = &px[6 * w as usize * 4..7 * w as usize * 4];
        let on: Vec<usize> = (0..w as usize).filter(|&x| row[x * 4 + 3] != 0).collect();
        (on.first().copied(), on.last().copied())
    };
    assert_eq!(span(&wide("dilate", "255 0", "", dot)), (Some(45), Some(558)));
    for r in ["256 0", "257 0", "300 0", "1e6 0", "1e38 0", "256.4 0", "255.5 0"] {
        assert_eq!(span(&wide("dilate", r, "", dot)), (Some(44), Some(559)), "{r}");
        assert!(draw(&wide("dilate", r, "", dot)) == draw(&wide("dilate", "256 0", "", dot)), "{r}");
    }
    // erode：600 幅の帯は 256 ずつ削れて 88 幅が残り、12 幅の四角は消える
    assert_eq!(span(&wide("erode", "255 0", "", bar)), (Some(275), Some(364)));
    for r in ["256 0", "257 0", "299 0", "300 0", "301 0", "1e6 0", "1e38 0"] {
        assert_eq!(span(&wide("erode", r, "", bar)), (Some(276), Some(363)), "{r}");
    }
    // 倍率 2 の下：128 が 256 画素（127 は 254）。局所の面（回した群）でも同じ頭打ち
    let half = "<rect x=\"150\" y=\"2\" width=\"2\" height=\"2\" fill=\"#2060a0\"/>";
    assert_eq!(span(&wide("dilate", "127 0", "scale(2)", half)), (Some(46), Some(557)));
    for r in ["128 0", "129 0", "1e6 0"] {
        assert_eq!(span(&wide("dilate", r, "scale(2)", half)), (Some(44), Some(559)), "{r}");
    }
    let turned = |r: &str| draw(&wide("dilate", r, "rotate(1 320 6)", dot));
    assert!(turned("256 3") == turned("1e6 3"));
    assert!(turned("256 3") != turned("255 3"));
}

/// erode は、子・子孫の要素の filter が図形の箱の外へ広げた中身もそのまま削る（ADR-212 (4)(a)。Chrome は「頭打ち前の半径の 2 倍 ≥
/// 図形の箱」で結果を透明にする：`KNOWN` の `child-*`・`deep-*`・`use-*`。その癖は写さない：ユーザーの判断）：6 × 6 の四角を子の
/// filter が広げ、包む群の erode が 3 削る。
#[test]
fn erode_reads_what_a_child_filter_grew() {
    // 包み方：0 = 子、1 = 群を 2 つ挟んだ子孫、2 = filter つきの要素を指す use
    let nested_as = |r: &str, child: &str, how: u8| {
        let rect = "<rect id=\"r\" x=\"28\" y=\"14\" width=\"6\" height=\"6\" fill=\"#2060a0\" filter=\"url(#g)\"/>";
        let body = match how {
            0 => format!("<g filter=\"url(#f)\">{rect}</g>"),
            1 => format!("<g filter=\"url(#f)\"><g><g>{rect}</g></g></g>"),
            _ => format!("<defs>{rect}</defs><g filter=\"url(#f)\"><use href=\"#r\"/></g>"),
        };
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"40\">\
             <filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-20\" y=\"-20\" width=\"104\" height=\"80\" {SRGB}><feMorphology operator=\"erode\" radius=\"{r}\"/></filter>\
             <filter id=\"g\" filterUnits=\"userSpaceOnUse\" x=\"-20\" y=\"-20\" width=\"104\" height=\"80\" {SRGB}>{child}</filter>\
             {body}</svg>"
        )
    };
    let nested = |r: &str, child: &str| nested_as(r, child, 0);
    // α のある画素の箱（x0・y0・x1・y1。端は含まない）と、その中がみな不透明か
    let painted = |src: &str| {
        let (px, w, h) = draw(src);
        let on: Vec<(usize, usize)> = (0..h as usize)
            .flat_map(|y| (0..w as usize).map(move |x| (x, y)))
            .filter(|&(x, y)| px[(y * w as usize + x) * 4 + 3] != 0)
            .collect();
        let x0 = on.iter().map(|p| p.0).min();
        let (x1, y0, y1) = (on.iter().map(|p| p.0).max(), on.iter().map(|p| p.1).min(), on.iter().map(|p| p.1).max());
        let solid = on.iter().all(|&(x, y)| px[(y * w as usize + x) * 4 + 3] == 255);
        x0.map(|x0| ([x0, y0.unwrap(), x1.unwrap() + 1, y1.unwrap() + 1], on.len(), solid))
    };
    // dilate 10 で 18..44 × 4..30 に広がった四角を 3（と 2）削る
    let grown = "<feMorphology operator=\"dilate\" radius=\"10\"/>";
    assert_eq!(painted(&nested("3", grown)), Some(([21, 7, 41, 27], 400, true)));
    assert_eq!(painted(&nested("2.9", grown)), Some(([21, 7, 41, 27], 400, true)));
    assert_eq!(painted(&nested("2", grown)), Some(([20, 6, 42, 28], 484, true)));
    // 子孫（群を 2 つ挟む・use）でも同じ絵
    for how in [1, 2] {
        assert_eq!(painted(&nested_as("3", grown, how)), Some(([21, 7, 41, 27], 400, true)), "{how}");
        assert_eq!(painted(&nested_as("2", grown, how)), Some(([20, 6, 42, 28], 484, true)), "{how}");
    }
    // 部分領域いっぱいの feFlood（10..54 × 2..36）を 3 削る。図形の箱（6 × 6）は 2r = 6 以上
    let flood = "<feFlood flood-color=\"#2060a0\" x=\"10\" y=\"2\" width=\"44\" height=\"34\"/>";
    assert_eq!(painted(&nested("3", flood)), Some(([13, 5, 51, 33], 38 * 28, true)));
    // 広げない子（図形の箱に収まる中身）は、核がもともと全部を削る
    assert_eq!(painted(&nested("3", "<feOffset/>")), None);
    assert_eq!(painted(&nested("3.5 0", "<feOffset/>")), None);
}

/// 合成の層（filter・opacity つきの群）の中の子の filter の結果は、窓・ずらしの結果のまま（ADR-212 (4)(h)。Chrome は、積がちょうど
/// x.5 になる半径・ずらしで、拡大した層の中の広がりの縁の半端な画素を落とすことがある：`KNOWN` の `layer-edge-*`。3 段以上の
/// 入れ子の filter では、広げた分を中身の箱で切る：`nest3-*`。その癖は写さない：ユーザーの判断）：層のない絵と画素まで同じ。
#[test]
fn layer_children_keep_the_window_result() {
    const FAR: &str = "filterUnits=\"userSpaceOnUse\" x=\"-200\" y=\"-200\" width=\"600\" height=\"600\"";
    // 素通しの filter（`p`）の層を `layers` 重ね、いちばん外に `outer`（拡大・opacity）を付けた群の中の、filter つきの四角
    let pic = |prim: &str, outer: &str, layers: usize| {
        let (open, close) = ("<g filter=\"url(#p)\">".repeat(layers), "</g>".repeat(layers));
        draw(&doc64(
            "",
            &format!(
                "<filter id=\"f\" {FAR} {SRGB}>{prim}</filter><filter id=\"p\" {FAR} {SRGB}><feOffset dx=\"0\"/></filter>\
                 <g transform=\"translate(32 20)\"><g {outer}>{open}\
                 <rect x=\"-9\" y=\"-6\" width=\"18\" height=\"12\" fill=\"#2060a0\" filter=\"url(#f)\"/>{close}</g></g>"
            ),
        ))
    };
    // y = 20 の行の α を、続く同じ値の数にまとめる
    let runs = |(px, w, _): &(Vec<u8>, u32, u32)| {
        let mut out: Vec<(u8, usize)> = Vec::new();
        for x in 0..*w as usize {
            let a = px[(20 * *w as usize + x) * 4 + 3];
            match out.last_mut() {
                Some(last) if last.0 == a => last.1 += 1,
                _ => out.push((a, 1)),
            }
        }
        out
    };
    let painted = |(px, _, _): &(Vec<u8>, u32, u32)| px.as_chunks::<4>().0.iter().filter(|p| p[3] != 0).count();
    let dilate = |r: &str| format!("<feMorphology operator=\"dilate\" radius=\"{r}\"/>");
    // 拡大 1.5 の層：四角は 18.5..45.5 で、積 1.5 の半径は 2 画素。両側の半端な画素（覆い 0.5）が残る
    let s15 = "transform=\"scale(1.5)\"";
    let edge = pic(&dilate("1 0"), s15, 1);
    assert_eq!(runs(&edge), [(0, 16), (128, 1), (255, 30), (128, 1), (0, 16)]);
    assert_eq!(painted(&edge), 32 * 18);
    for prim in [dilate("1 0"), dilate("3 0"), dilate("0 1"), dilate("1.03 0"), "<feOffset dx=\"1\"/>".into()] {
        let plain = pic(&prim, s15, 0);
        assert!(pic(&prim, s15, 1) == plain, "{prim}");
        assert!(pic(&prim, s15, 2) == plain, "{prim}");
    }
    // 拡大 0.5 の層（積 0.5 の半径は 1 画素）と、opacity の層（半端な画素は α が半分）
    let half = "transform=\"scale(0.5)\"";
    let small = |layers| {
        let (open, close) = ("<g filter=\"url(#p)\">".repeat(layers), "</g>".repeat(layers));
        draw(&doc64(
            "",
            &format!(
                "<filter id=\"f\" {FAR} {SRGB}>{}</filter><filter id=\"p\" {FAR} {SRGB}><feOffset dx=\"0\"/></filter>\
                 <g transform=\"translate(32 20)\"><g {half}>{open}\
                 <rect x=\"-27\" y=\"-18\" width=\"54\" height=\"36\" fill=\"#2060a0\" filter=\"url(#f)\"/>{close}</g></g>",
                dilate("1 0")
            ),
        ))
    };
    assert_eq!(runs(&small(1)), [(0, 17), (128, 1), (255, 28), (128, 1), (0, 17)]);
    assert!(small(1) == small(0));
    let faded = pic(&dilate("1 0"), "transform=\"scale(1.5)\" opacity=\"0.5\"", 0);
    assert_eq!(runs(&faded), [(0, 16), (64, 1), (128, 30), (64, 1), (0, 16)]);
    // 3 段・4 段の入れ子の filter（拡大なし）：広げた分・ずらした分を中身の箱で切らない
    let wide = pic(&dilate("2 0"), "", 0);
    assert_eq!(runs(&wide), [(0, 21), (255, 22), (0, 21)]);
    assert_eq!(painted(&wide), 22 * 12);
    let moved = pic("<feOffset dx=\"3\"/>", "", 0);
    assert_eq!(runs(&moved), [(0, 26), (255, 18), (0, 20)]);
    for layers in [1, 2, 3] {
        assert!(pic(&dilate("2 0"), "", layers) == wide, "{layers}");
        assert!(pic("<feOffset dx=\"3\"/>", "", layers) == moved, "{layers}");
    }
}

/// 境の半径の絵：64 × 40 の文書に、大きな領域の dilate（半径 `radius`）を `body` の `url(#f)` で掛ける。
fn tie_pic(attrs: &str, radius: &str, body: &str) -> (Vec<u8>, u32, u32) {
    tie_pic_op("dilate", attrs, radius, body)
}

/// 境の半径の絵（[`tie_pic`]。operator は `op`）。
fn tie_pic_op(op: &str, attrs: &str, radius: &str, body: &str) -> (Vec<u8>, u32, u32) {
    draw(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"40\">\
         <filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-200\" y=\"-200\" width=\"600\" height=\"600\" {attrs} {SRGB}>\
         <feMorphology operator=\"{op}\" radius=\"{radius}\"/></filter>{body}</svg>"
    ))
}

/// 積が実数でちょうど x.5 になる半径は、入れ子の変形の積と外接矩形（f64 の幾何）の実数の値のとおり切り上げる（ADR-212 (4)(g)。
/// Chrome は f32 の幾何の誤差で切り捨てることがある：`KNOWN` の `f32-nest-*`・`f32-obb-*`。その向きは写さない：ユーザーの判断）：
/// 入れ子の拡大（3 × 1.8 = 5.4）と、点から求める外接矩形（幅 5）の objectBoundingBox の単位。
#[test]
fn ties_round_up_in_exact_arithmetic() {
    // 境の半径 `tie` は、少し大きい `up` と同じ絵で、少し小さい `down` と違う
    let rounds_up = |attrs: &str, body: &str, [tie, up, down]: [&str; 3], what: &str| {
        assert!(tie_pic(attrs, tie, body) == tie_pic(attrs, up, body), "{what} {tie}");
        assert!(tie_pic(attrs, tie, body) != tie_pic(attrs, down, body), "{what} {tie}");
    };
    // 入れ子の拡大：2.5 × 5.4 = 13.5 → 14
    let nested = "<g transform=\"scale(3)\"><g transform=\"scale(1.8)\">\
                  <rect x=\"5\" y=\"0\" width=\"5\" height=\"5\" fill=\"#2060a0\" filter=\"url(#f)\"/></g></g>";
    rounds_up("", nested, ["2.5 0", "2.6 0", "2.4 0"], "入れ子の拡大");
    // 点から求める外接矩形（x が 3.4〜8.4：幅 5）：0.3 × 5 = 1.5 → 2
    let polygon = "<polygon points=\"3.4,4 8.4,4 8.4,30 3.4,30\" fill=\"#2060a0\" filter=\"url(#f)\"/>";
    rounds_up("primitiveUnits=\"objectBoundingBox\"", polygon, ["0.3 0", "0.31 0", "0.29 0"], "外接矩形");
}

/// 回した群の下の境の半径（積が実数でちょうど x.5）は、Chrome 158 と同じ向きに丸まる（ADR-212 (1)(a)。半径に掛ける倍率を Chrome の
/// f32 の式で求める：[`crate::filter::morph_scale`]。ユーザーの判断）：倍率が 1 のすぐ下になる角度（1°・6°・8°・15°・22.5°・45°・
/// 75°・135°・179°）は切り捨て、ちょうど 1 になる角度（30°・60°・90°・120°・150°）は切り上げる。向きは Chrome の絵で測った
/// （x の軸は 0.5・1.5・2.5、y の軸は 1.5。22.5° は 1.5 だけ）。
#[test]
fn rotated_ties_follow_chrome() {
    const CHROME: &[(&str, bool)] = &[
        ("1", false),
        ("6", false),
        ("8", false),
        ("15", false),
        ("22.5", false),
        ("30", true),
        ("45", false),
        ("60", true),
        ("75", false),
        ("90", true),
        ("120", true),
        ("135", false),
        ("150", true),
        ("179", false),
    ];
    for &(deg, up) in CHROME {
        let body = format!(
            "<g transform=\"rotate({deg} 32 20)\"><g filter=\"url(#f)\">\
             <rect x=\"22\" y=\"13\" width=\"20\" height=\"14\" fill=\"#2060a0\"/></g></g>"
        );
        let ties: &[[&str; 3]] = &[
            ["1.5", "1.6", "1.4"],
            ["1.5 0", "1.6 0", "1.4 0"],
            ["0 1.5", "0 1.6", "0 1.4"],
            ["0.5 0", "0.6 0", "0.4 0"],
            ["2.5 0", "2.6 0", "2.4 0"],
        ];
        let measured = if deg == "22.5" { 3 } else { ties.len() };
        for &[tie, above, below] in ties.iter().take(measured) {
            let (t, a, b) = (tie_pic("", tie, &body), tie_pic("", above, &body), tie_pic("", below, &body));
            assert!(a != b, "{deg} {tie}");
            assert!(t == if up { a } else { b }, "{deg} {tie}");
        }
    }
}

/// 回した要素の filter の層（局所の面）の中にある子の feMorphology は、外の層の Chrome の倍率を受け継ぐ（ADR-212 (1)(a)。3 回目の
/// レビュー：Chrome は外の層の倍率を掛けた、層からの相対の変形で中の倍率を求める）。外の層の回転が、倍率が 1 のすぐ下になる角度
/// （1°・6°・8°・45°・100°・135°）なら境の半径は切り捨て、ちょうど 1 になる角度（20°・30°・60°・150°）なら切り上げる。向きは
/// Chrome の絵で測った：外の層は素通しの filter・CSS の blur()・drop-shadow()、子は変形なし・translate だけ・marker の中身
/// （erode）・feImage が指す要素（erode。dilate は Chrome でも sumie でも参照先の箱で切れて読めない）。
#[test]
fn child_filters_inherit_the_layer_scale() {
    const CHROME: &[(&str, bool)] = &[
        ("1", false),
        ("6", false),
        ("8", false),
        ("20", true),
        ("30", true),
        ("45", false),
        ("60", true),
        ("100", false),
        ("135", false),
        ("150", true),
    ];
    const PASS: &str = "<filter id=\"p\" filterUnits=\"userSpaceOnUse\" x=\"-200\" y=\"-200\" width=\"600\" height=\"600\">\
                        <feOffset dx=\"0\"/></filter>";
    const RECT: &str = "<rect x=\"-9\" y=\"-6\" width=\"18\" height=\"12\" fill=\"#2060a0\"";
    let dilate: [&str; 3] = ["1.5 0", "1.545 0", "1.455 0"];
    let erode: [&str; 3] = ["2.5 0", "2.575 0", "2.425 0"];
    for &(deg, up) in CHROME {
        let at = format!("transform=\"translate(32 20) rotate({deg})\"");
        // （operator・境と上下の半径・中身）
        let cases: [(&str, [&str; 3], String); 7] = [
            ("dilate", dilate, format!("{PASS}<g {at} filter=\"url(#p)\">{RECT} filter=\"url(#f)\"/></g>")),
            ("erode", erode, format!("{PASS}<g {at} filter=\"url(#p)\">{RECT} filter=\"url(#f)\"/></g>")),
            (
                "dilate",
                dilate,
                format!(
                    "{PASS}<g {at} filter=\"url(#p)\"><g transform=\"translate(3.3 1.7)\" filter=\"url(#f)\">{RECT}/></g></g>"
                ),
            ),
            ("dilate", dilate, format!("<g {at} style=\"filter:blur(0.2px)\">{RECT} filter=\"url(#f)\"/></g>")),
            (
                "dilate",
                dilate,
                format!("<g {at} style=\"filter:drop-shadow(2px 2px 0 red)\">{RECT} filter=\"url(#f)\"/></g>"),
            ),
            (
                "erode",
                erode,
                format!(
                    "{PASS}<marker id=\"m\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\" markerWidth=\"40\" \
                     markerHeight=\"40\">{RECT} filter=\"url(#f)\"/></marker>\
                     <g {at} filter=\"url(#p)\"><path d=\"M-3 0 H0\" fill=\"none\" marker-end=\"url(#m)\"/></g>"
                ),
            ),
            (
                "erode",
                erode,
                format!(
                    "<filter id=\"i\" filterUnits=\"userSpaceOnUse\" x=\"-40\" y=\"-40\" width=\"80\" height=\"80\">\
                     <feImage href=\"#e\"/></filter>\
                     <defs><rect id=\"e\" x=\"31\" y=\"34\" width=\"18\" height=\"12\" fill=\"#2060a0\" filter=\"url(#f)\"/></defs>\
                     <g {at}><rect x=\"-1\" y=\"-1\" width=\"2\" height=\"2\" filter=\"url(#i)\"/></g>"
                ),
            ),
        ];
        for (n, (op, [tie, above, below], body)) in cases.iter().enumerate() {
            let pic = |r: &str| tie_pic_op(op, "", r, body);
            let (t, a, b) = (pic(tie), pic(above), pic(below));
            assert!(a != b, "{deg} {n}");
            assert!(t == if up { a } else { b }, "{deg} {n}");
        }
    }
    // 相対の変形が拡大だけの子（外の回転の中の拡大。5° 刻みで測った：半径 × 拡大 = 2.5・4.5）：Chrome は、外の層の倍率が 1 の
    // すぐ下になる角度（10°・15°・45°・75°・80°・100°・105°・135°・165°・170°）で切り捨て、ほかの角度（scale(9) で測った 5°・
    // 20°・30°・90°・120°）で切り上げる。5° 刻みでない角度には合わないものがある（ADR-212 (4)(g)(iii)）
    let scaled = |deg: &str, k: &str, half: &str, [tie, above, below]: [&str; 3], up: bool| {
        let body = format!(
            "{PASS}<g transform=\"translate(32 20) rotate({deg})\" filter=\"url(#p)\">\
             <g transform=\"scale({k})\" filter=\"url(#f)\">\
             <rect x=\"-{half}\" y=\"-{half}\" width=\"{half}\" height=\"{half}\" fill=\"#2060a0\"/></g></g>"
        );
        let (t, a, b) = (tie_pic("", tie, &body), tie_pic("", above, &body), tie_pic("", below, &body));
        assert!(a != b, "{deg} {k}");
        assert!(t == if up { a } else { b }, "{deg} {k}");
    };
    for deg in ["10", "15", "45", "75", "80", "100", "105", "135", "165", "170"] {
        scaled(deg, "2.5", "3", ["1 0", "1.03 0", "0.97 0"], false);
        scaled(deg, "4.5", "2", ["1 0", "1.03 0", "0.97 0"], false);
        scaled(deg, "9", "1", ["0.5 0", "0.515 0", "0.485 0"], false);
    }
    for deg in ["5", "20", "30", "90", "120"] {
        scaled(deg, "9", "1", ["0.5 0", "0.515 0", "0.485 0"], true);
    }
}

/// 外の層の倍率は軸ごとに受け継ぐ（ADR-212 (1)(a)。4 回目のレビュー：軸の取り違えと、入れ子の marker への受け継ぎを守る）。
/// `rotate(θ) scale(2 3)` の層の中の変形のない子は、x の境（0.75 × 2）と y の境（0.5 × 3）の丸めの向きが角度ごとに別々に
/// 決まる。同じ層の中の marker の中身・marker の中身の marker（2 段）も同じ向き（5 回目のレビュー：marker の道の軸を守る）、
/// `rotate(90)` の子は軸が入れ替わる（子の x の境は層の y の向き：比は出る側の軸に掛かる）。回した層の中の入れ子の marker も、
/// 外の層の倍率を受け継ぐ。向きは Chrome 158 の絵で測った（5° 刻みの 36 角度から。ここに挙げた角度は sumie と Chrome が合う）。
#[test]
fn layer_scales_are_inherited_per_axis() {
    const PASS: &str = "<filter id=\"p\" filterUnits=\"userSpaceOnUse\" x=\"-200\" y=\"-200\" width=\"600\" height=\"600\">\
                        <feOffset dx=\"0\"/></filter>";
    let rounds = |op: &str, body: &str, [tie, above, below]: [&str; 3], up: bool, what: &str| {
        let pic = |r: &str| tie_pic_op(op, "", r, body);
        let (t, a, b) = (pic(tie), pic(above), pic(below));
        assert!(a != b, "{what}");
        assert!(t == if up { a } else { b }, "{what}");
    };
    // （角度・x は切り上げるか・y は切り上げるか）
    const AXES: &[(&str, bool, bool)] = &[
        ("5", true, false),
        ("10", false, true),
        ("20", false, true),
        ("25", true, true),
        ("30", true, false),
        ("45", false, false),
        ("100", false, true),
        ("175", true, false),
    ];
    for &(deg, x_up, y_up) in AXES {
        let body = format!(
            "{PASS}<g transform=\"translate(32 20) rotate({deg}) scale(2 3)\" filter=\"url(#p)\">\
             <rect x=\"-4\" y=\"-4\" width=\"8\" height=\"8\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>"
        );
        rounds("dilate", &body, ["0.75 0", "0.7725 0", "0.7275 0"], x_up, &format!("{deg} x"));
        rounds("dilate", &body, ["0 0.5", "0 0.515", "0 0.485"], y_up, &format!("{deg} y"));
        // marker の中身（向きのない marker）と、その中身の marker：層と同じ軸
        let layer = format!("<g transform=\"translate(32 20) rotate({deg}) scale(2 3)\" filter=\"url(#p)\">");
        let inner = "<marker id=\"i\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\" markerWidth=\"40\" markerHeight=\"40\">\
                     <rect x=\"-4\" y=\"-4\" width=\"8\" height=\"8\" fill=\"#2060a0\" filter=\"url(#f)\"/></marker>";
        let outer = "<marker id=\"m\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\" markerWidth=\"40\" markerHeight=\"40\">\
                     <path d=\"M-2 0 H0\" fill=\"none\" marker-end=\"url(#i)\"/></marker>";
        let plain = format!("{PASS}{inner}{layer}<path d=\"M-3 0 H0\" fill=\"none\" marker-end=\"url(#i)\"/></g>");
        let nested =
            format!("{PASS}{inner}{outer}{layer}<path d=\"M-3 0 H0\" fill=\"none\" marker-end=\"url(#m)\"/></g>");
        for (body, what) in [(&plain, "marker"), (&nested, "入れ子の marker")] {
            rounds("erode", body, ["1.25 0", "1.2875 0", "1.2125 0"], x_up, &format!("{deg} {what} x"));
            rounds("erode", body, ["0 0.5", "0 0.515", "0 0.485"], y_up, &format!("{deg} {what} y"));
        }
        // rotate(90) の子：子の x は層の y、子の y は層の x
        let turned = format!(
            "{PASS}{layer}<rect x=\"-4\" y=\"-4\" width=\"8\" height=\"8\" fill=\"#2060a0\" transform=\"rotate(90)\" \
             filter=\"url(#f)\"/></g>"
        );
        rounds("dilate", &turned, ["0.5 0", "0.515 0", "0.485 0"], y_up, &format!("{deg} rotate(90) x"));
        rounds("dilate", &turned, ["0 0.75", "0 0.7725", "0 0.7275"], x_up, &format!("{deg} rotate(90) y"));
    }
    // 入れ子の marker：外の層が 10°・15°・45° は切り捨て、20°・30° は切り上げ
    for (deg, up) in [("10", false), ("15", false), ("20", true), ("30", true), ("45", false)] {
        let body = format!(
            "{PASS}<marker id=\"i\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\" markerWidth=\"40\" markerHeight=\"40\">\
             <rect x=\"-9\" y=\"-6\" width=\"18\" height=\"12\" fill=\"#2060a0\" filter=\"url(#f)\"/></marker>\
             <marker id=\"m\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\" markerWidth=\"40\" markerHeight=\"40\">\
             <path d=\"M-2 0 H0\" fill=\"none\" marker-end=\"url(#i)\"/></marker>\
             <g transform=\"translate(32 20) rotate({deg})\" filter=\"url(#p)\">\
             <path d=\"M-3 0 H0\" fill=\"none\" marker-end=\"url(#m)\"/></g>"
        );
        rounds("erode", &body, ["2.5 0", "2.575 0", "2.425 0"], up, &format!("{deg} marker"));
    }
}

/// marker の二等分の向き（marker-mid・閉じた部分パスの頭）の中身の境の半径も、Chrome 158 と同じ向きに丸まる（二等分の向きを
/// f32 に丸める：[`crate::tree`] の marker の頂点。3 回目のレビュー）。向きは Chrome の絵で測った（頂点は原点、`orient="auto"`）。
#[test]
fn marker_bisectors_follow_chrome() {
    // （marker の属性・パス・Chrome が切り上げるか）
    const CHROME: &[(&str, &str, bool)] = &[
        ("marker-mid", "M-7 -7L0 0L5 1", true),
        ("marker-mid", "M1 -1L0 0L-3 -7", true),
        ("marker-mid", "M9 0L0 0L-9 7", false),
        ("marker-mid", "M4 -4L0 0L-6 -4", false),
        ("marker-mid", "M-9 -4L0 0L-1 1", false),
        ("marker-mid", "M7 -4L0 0L-8 8", true),
        ("marker-start", "M0 0L-5 9L-5 4Z", false),
        ("marker-start", "M0 0L-8 -4L-1 -4Z", true),
        ("marker-start", "M0 0L3 -2L5 -1Z", false),
        ("marker-start", "M0 0L5 9L-8 -1Z", true),
    ];
    for &(which, d, up) in CHROME {
        let body = format!(
            "<marker id=\"m\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\" markerWidth=\"40\" markerHeight=\"40\" \
             orient=\"auto\"><rect x=\"-9\" y=\"-6\" width=\"18\" height=\"12\" fill=\"#2060a0\" filter=\"url(#f)\"/></marker>\
             <g transform=\"translate(32 20)\"><path d=\"{d}\" fill=\"none\" {which}=\"url(#m)\"/></g>"
        );
        let (t, a, b) = (tie_pic("", "1.5 0", &body), tie_pic("", "1.545 0", &body), tie_pic("", "1.455 0", &body));
        assert!(a != b, "{d}");
        assert!(t == if up { a } else { b }, "{d}");
    }
}

/// 文書の filter の使い `fuse` の描く枠（外の枠 `frame`）。
fn geo_in(t: &Tree, fuse: u32, frame: &DrawFrame) -> fx::FxGeo {
    let b = Budget::new(Stage::Estimate, u64::MAX, u64::MAX, &Never);
    fx::fx_geo(t, fuse, frame, &b).unwrap()
}

/// 64 × 40 の文書の木（素通しの filter `p` と、半径 1 の dilate `f` つき）。
fn layer_tree(body: &str) -> Tree {
    let src = doc64(
        "",
        &format!(
            "<filter id=\"p\"><feOffset dx=\"0\"/></filter>\
             <filter id=\"f\"><feMorphology operator=\"dilate\" radius=\"1\"/></filter>{body}"
        ),
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap()
}

/// 局所の面の中の枠は、面の Chrome の倍率と面の倍率の比を運ぶ（[`DrawFrame::morph`]）：変形のない子（格子）の倍率は外の層の
/// 倍率とビットで同じ、相対の変形が拡大だけの子は外の層の倍率 × 拡大から 2 ulp の内（描く変形 D·T⁻¹·(T·S) の斜めの成分に丸めの
/// 残りが乗る角度は、Chrome の式が 1〜2 ulp 動かす）。局所の面でない枠の比は 1（格子の倍率は描く変形の拡大のまま）。
#[test]
fn layer_frames_carry_the_scale_ratio() {
    let canvas = DrawFrame::canvas(1.0);
    assert_eq!(canvas.morph, [1.0, 1.0]);
    let mut below = 0;
    for deg in 0..36 {
        let deg = deg * 5 + 1;
        let t = layer_tree(&format!(
            "<g transform=\"rotate({deg})\" filter=\"url(#p)\"><rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>\
             <rect width=\"9\" height=\"9\" transform=\"scale(2.5)\" filter=\"url(#f)\"/>\
             <rect width=\"9\" height=\"9\" transform=\"scale(2.5 0.75)\" filter=\"url(#f)\"/></g>"
        ));
        assert_eq!(t.fuses.len(), 4, "{deg}");
        let outer = geo_in(&t, 0, &canvas);
        let fx::FxGeo::Local { d, ms, .. } = outer else { panic!("{deg} {outer:?}") };
        assert_eq!(Some(ms), crate::filter::morph_scale(&t.fuses.as_slice()[0].transform), "{deg}");
        below += usize::from(ms[0] < 1.0);
        let frame = outer.frame(&canvas);
        assert_eq!(frame.morph, [f64::from(ms[0]) / d.a, f64::from(ms[1]) / d.d], "{deg}");
        // 変形のない子：格子で、倍率は外の層のもの
        let fx::FxGeo::Grid { ms: plain, .. } = geo_in(&t, 1, &frame) else { panic!("{deg}") };
        assert_eq!(plain, ms, "{deg}");
        // 拡大だけの子：外の層の倍率 × 拡大
        for (fuse, [kx, ky]) in [(2, [2.5, 2.5]), (3, [2.5, 0.75])] {
            let child = geo_in(&t, fuse, &frame);
            let (fx::FxGeo::Grid { ms: got, .. } | fx::FxGeo::Local { ms: got, .. }) = child else { panic!("{deg}") };
            for (g, p) in [(got[0], f64::from(ms[0]) * kx), (got[1], f64::from(ms[1]) * ky)] {
                assert!((f64::from(g) - p).abs() <= 2.0 * f64::from(f32::EPSILON) * p, "{deg} {fuse} {g} {p}");
            }
            // 中の枠の比は、その面の倍率に対するもの
            if let fx::FxGeo::Local { d: dd, .. } = child {
                assert_eq!(child.frame(&frame).morph, [f64::from(got[0]) / dd.a, f64::from(got[1]) / dd.d]);
            }
        }
    }
    // 倍率が 1 のすぐ下になる角度と、ちょうど 1 になる角度の両方を通った
    assert!(below > 0 && below < 36, "{below}");
    // 軸で倍率の違う層（1° 刻み）でも、変形のない子の倍率は外の層のものとビットで同じ（比は f64 のまま掛ける。5 回目のレビュー）
    for deg in 1..180 {
        for scale in ["2 3", "1.5", "3"] {
            let t = layer_tree(&format!(
                "<g transform=\"rotate({deg}) scale({scale})\" filter=\"url(#p)\">\
                 <rect width=\"9\" height=\"9\" filter=\"url(#f)\"/></g>"
            ));
            let outer = geo_in(&t, 0, &canvas);
            let ms = match outer {
                fx::FxGeo::Local { ms, .. } | fx::FxGeo::Grid { ms, .. } => ms,
                fx::FxGeo::Skip => panic!("{deg} {scale}"),
            };
            let fx::FxGeo::Grid { ms: plain, .. } = geo_in(&t, 1, &outer.frame(&canvas)) else {
                panic!("{deg} {scale}")
            };
            assert_eq!(plain, ms, "{deg} {scale}");
        }
    }
    // 格子（軸に平行）の層は枠を替えない：中の倍率は描く変形の拡大のまま
    let t = layer_tree(
        "<g transform=\"scale(1.5 2)\" filter=\"url(#p)\"><rect width=\"9\" height=\"9\" filter=\"url(#f)\"/></g>",
    );
    let outer = geo_in(&t, 0, &canvas);
    assert!(matches!(outer, fx::FxGeo::Grid { ms: [1.5, 2.0], .. }), "{outer:?}");
    assert_eq!(outer.frame(&canvas).morph, [1.0, 1.0]);
}

/// 局所の面を縮めた軸（面積の頭打ち：ADR-198 (4)(a)）の倍率は面の倍率を f32 に丸めたもの、縮めない軸は Chrome の式
/// （[`crate::filter::morph_scale`]）のもの（ADR-212 (1)(a)。3 回目のレビュー：軸の分けを守る）。式が求まらない変形（f32 で列の
/// 長さの 2 乗があふれる）は面の倍率。
#[test]
fn shrunk_axes_use_the_surface_scale() {
    let canvas = DrawFrame::canvas(1.0);
    let local = |transform: &str| {
        let t = layer_tree(&format!("<rect width=\"9\" height=\"9\" transform=\"{transform}\" filter=\"url(#f)\"/>"));
        let m = t.fuses.as_slice()[0].transform;
        let fx::FxGeo::Local { d, ms, .. } = geo_in(&t, 0, &canvas) else { panic!("{transform}") };
        (d, ms, crate::filter::morph_scale(&m), [crate::math::hypot(m.a, m.b), crate::math::hypot(m.c, m.d)])
    };
    // y の軸を縮める（列の長さ √5・5、行列式 2：5 → 4 · 2 / √5）
    let (d, ms, k, len) = local("matrix(1 2 3 4 0 0)");
    let k = k.unwrap();
    assert!(d.a == len[0] && d.d < len[1], "{d:?}");
    assert_eq!(ms, [k[0], d.d as f32]);
    assert!(k[0] != d.a as f32 && k[1] != d.d as f32, "{k:?}");
    // x の軸を縮める
    let (d, ms, k, len) = local("rotate(8) skewY(80)");
    let k = k.unwrap();
    assert!(d.a < len[0] && d.d == len[1], "{d:?}");
    assert_eq!(ms, [d.a as f32, k[1]]);
    assert!(k[0] != d.a as f32 && k[1] != d.d as f32, "{k:?}");
    // 縮めない
    let (d, ms, k, len) = local("rotate(8)");
    assert!(d.a == len[0] && d.d == len[1], "{d:?}");
    assert_eq!(Some(ms), k);
    assert!(ms[0] != d.a as f32, "{ms:?}");
    // 式が求まらない：面の倍率
    let (d, ms, k, _) = local("matrix(1e20 1e20 -1e20 1e20 0 0)");
    assert_eq!(k, None);
    assert_eq!(ms, [d.a as f32, d.d as f32]);
    // 列の長さが軸で違っても、軸を取り違えない（4 回目のレビュー）
    let (d, ms, k, len) = local("matrix(1e20 1e20 -2e20 2e20 0 0)");
    assert_eq!(k, None);
    assert!(d.a == len[0] && d.d == len[1] && d.a != d.d, "{d:?}");
    assert_eq!(ms, [d.a as f32, d.d as f32]);
}

/// 枠の比（[`DrawFrame::morph`]）は、子の描く変形の出る側の軸（外の面の x・y）に掛かる（ADR-212 (1)(a)。4 回目のレビュー：軸の
/// 取り違えを守る）：格子の子は対角に掛けて f32 に丸め、局所の子は行に掛けてから Chrome の式（[`crate::filter::morph_scale`]）に
/// 通す。式が求まらない子は面の倍率のまま（比を掛けない）。軸ごとに違う比の枠を作って確かめる。
#[test]
fn frame_ratios_scale_the_output_axes() {
    let [qx, qy] = [1.25, 0.5];
    let frame = DrawFrame { morph: [qx, qy], ..DrawFrame::canvas(1.0) };
    let child = |transform: &str| {
        let t = layer_tree(&format!("<rect width=\"9\" height=\"9\" transform=\"{transform}\" filter=\"url(#f)\"/>"));
        (t.fuses.as_slice()[0].transform, geo_in(&t, 0, &frame))
    };
    // 格子の子：拡大 × 比
    let (_, geo) = child("scale(2 3)");
    assert!(matches!(geo, fx::FxGeo::Grid { ms: [2.5, 1.5], .. }), "{geo:?}");
    let (_, geo) = child("translate(3 2)");
    assert!(matches!(geo, fx::FxGeo::Grid { ms: [1.25, 0.5], .. }), "{geo:?}");
    // 局所の子：行（出る側の軸）に比を掛けた変形の式の値。列に掛けたもの・比を掛けないものとは違う
    for transform in ["rotate(30)", "rotate(10) scale(2 3)", "skewX(30)", "rotate(100) skewY(20)"] {
        let (m, geo) = child(transform);
        let fx::FxGeo::Local { ms, .. } = geo else { panic!("{transform} {geo:?}") };
        let rows = crate::filter::morph_scale(&Transform { a: m.a * qx, b: m.b * qy, c: m.c * qx, d: m.d * qy, ..m });
        let cols = crate::filter::morph_scale(&Transform { a: m.a * qx, b: m.b * qx, c: m.c * qy, d: m.d * qy, ..m });
        assert_eq!(Some(ms), rows, "{transform}");
        assert!(rows != cols && rows != crate::filter::morph_scale(&m), "{transform}");
    }
    // 式が求まらない子：面の倍率のまま
    let (_, geo) = child("matrix(1e20 1e20 -2e20 2e20 0 0)");
    let fx::FxGeo::Local { d, ms, .. } = geo else { panic!("{geo:?}") };
    assert_eq!(ms, [d.a as f32, d.d as f32]);
}

/// 枠の比は有限の正の数（[`fx::morph_ratio`]。4 回目のレビュー：守りを守る）：倍率が f32 で 0 に潰れる・有限でないときは 1。
/// 片方の列が f32 で 0 に潰れる局所の面（式が求まらず、代わりの面の倍率も f32 で 0）の枠も、その軸の比は 1。
#[test]
fn frame_ratios_stay_finite_and_positive() {
    assert_eq!(fx::morph_ratio(1.5, 1.5), 1.0);
    assert_eq!(fx::morph_ratio(0.999_999_94, 1.0), f64::from(0.999_999_94_f32));
    for (ms, s) in [
        (0.0, 2.0),
        (-1.0, 1.0),
        (1.0, 0.0),
        (1.0, -2.0),
        (1.0, 1e-320),
        (f32::NAN, 1.0),
        (f32::INFINITY, 1.0),
        (1.0, f64::NAN),
        (1.0, f64::INFINITY),
    ] {
        assert_eq!(fx::morph_ratio(ms, s), 1.0, "{ms} {s}");
    }
    let canvas = DrawFrame::canvas(1.0);
    let t = layer_tree("<rect width=\"9\" height=\"9\" transform=\"matrix(1 1 1e-60 1e-50 0 0)\" filter=\"url(#f)\"/>");
    let geo = geo_in(&t, 0, &canvas);
    let fx::FxGeo::Local { d, ms, .. } = geo else { panic!("{geo:?}") };
    assert!(d.d > 0.0 && ms[1] == 0.0, "{d:?} {ms:?}");
    let q = geo.frame(&canvas).morph;
    assert!(q[0].is_finite() && q[0] > 0.0 && q[1] == 1.0, "{q:?}");
}

/// 確かめに通す文書：データの組のすべて（64 × 40）。
fn data_docs() -> Vec<String> {
    let groups = [
        data::RADIUS,
        data::OPERATOR,
        data::SPACE,
        data::EDGE,
        data::CHAIN,
        data::UNITS,
        data::CAP,
        data::LOCAL,
        data::KNOWN,
    ];
    groups.iter().flat_map(|g| g.iter()).map(|c| doc64(c.2, c.1)).collect()
}

/// 確かめに使う filter の要素の並び。
fn defs() -> String {
    let m = |op: &str, r: &str| format!("<feMorphology operator=\"{op}\" radius=\"{r}\"/>");
    [
        big("e", SRGB, &m("erode", "2")),
        big("d", "", &m("dilate", "3 1")),
        big("y", SRGB, &m("dilate", "0 5")),
        // 輪郭：α を広げて色を付け、元を重ねる
        big(
            "o",
            SRGB,
            "<feMorphology in=\"SourceAlpha\" operator=\"dilate\" radius=\"2\" result=\"m\"/><feFlood flood-color=\"#102030\"/>\
             <feComposite in2=\"m\" operator=\"in\"/><feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>",
        ),
        // 閉じる・開く
        big("c", "", &[m("dilate", "4"), m("erode", "4")].concat()),
        big("p", SRGB, &[m("erode", "3 2"), m("dilate", "2 3")].concat()),
        // ぼかし・色の段・ずらし・タイル・feImage との前後
        big("l", "", &format!("<feGaussianBlur stdDeviation=\"1.5\"/>{}<feColorMatrix type=\"hueRotate\" values=\"90\"/>", m("erode", "1"))),
        big("s", SRGB, &format!("{}<feGaussianBlur stdDeviation=\"2 0\"/><feOffset dx=\"3.4\" dy=\"-2.6\"/>", m("dilate", "2"))),
        big(
            "t",
            SRGB,
            &format!("<feOffset x=\"30\" y=\"18\" width=\"20\" height=\"14\"/><feTile/>{}", m("erode", "1")),
        ),
        big(
            "i",
            SRGB,
            &format!(
                "<feImage href=\"#t\" x=\"8\" y=\"6\" result=\"i\"/>{}<feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>",
                m("dilate", "2 1").replace("/>", " in=\"i\"/>")
            ),
        ),
        // 部分領域・単位・既定の領域
        big("u", SRGB, &m("dilate", "6").replace("/>", " x=\"40.5\" y=\"24.25\" width=\"30\" height=\"22.5\"/>")),
        "<filter id=\"b\"><feMorphology operator=\"dilate\" radius=\"2\"/></filter>".to_string(),
        "<filter id=\"q\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\" primitiveUnits=\"objectBoundingBox\"><feMorphology operator=\"erode\" radius=\"0.05 0.02\"/></filter>".to_string(),
        // 頭打ちの半径・片方だけ大きい半径
        big("h", SRGB, &m("dilate", "1e6")),
        big("k", "", &m("erode", "0 1e38")),
        big("w", SRGB, &m("dilate", "70 1")),
    ]
    .concat()
}

/// 確かめに通す文書：120 × 80 の中身（グラデーション・半透明の円・線）に、群の変形 `t` の下で filter を 1 つずつ掛けた形。
fn framed(t: &str) -> Vec<String> {
    let defs = defs();
    ["e", "d", "y", "o", "c", "p", "l", "s", "t", "i", "u", "b", "q", "h", "k", "w"]
        .iter()
        .map(|id| doc(t, &defs, &format!("filter=\"url(#{id})\"")))
        .collect()
}

/// 確かめに通す文書：filter の並び・拡大と反転・入れ子・pattern と marker と mask の中身。
fn mixed() -> Vec<String> {
    let defs = defs();
    vec![
        // 並び：続く url の filter・前後と間の CSS の関数・同じ型紙のくり返し
        doc("", &defs, "style=\"filter: url(#e) url(#d) blur(1px) url(#o)\""),
        doc("rotate(-9 60 40)", &defs, "style=\"filter: invert(.3) url(#d) url(#d) url(#d) opacity(.7)\""),
        doc(
            "matrix(1.1 .2 -.3 .9 8 4)",
            &defs,
            "style=\"filter: drop-shadow(2px 2px 1px #036) url(#c) saturate(2) url(#e)\"",
        ),
        // 拡大・縮小・反転の下
        doc("translate(-30 -20) scale(1.7)", &defs, "filter=\"url(#p)\""),
        doc("scale(.37)", &defs, "filter=\"url(#d)\""),
        doc("matrix(-1 0 0 1 120 0)", &defs, "filter=\"url(#s)\""),
        doc("scale(3 .5)", &defs, "filter=\"url(#y)\""),
        // 入れ子：feMorphology の群の中の feMorphology の要素
        doc("", &defs, "filter=\"url(#c)\"").replace("<circle", "<circle filter=\"url(#o) url(#e)\""),
        // pattern・marker・mask・clip-path の中身と、mask と clip-path のある要素
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs><rect id=\"t\" x=\"2\" y=\"2\" width=\"14\" height=\"10\" fill=\"#c33\"/>{defs}\
             <pattern id=\"pt\" x=\"3\" y=\"5\" width=\"40\" height=\"30\" patternUnits=\"userSpaceOnUse\"><rect x=\"8\" y=\"8\" width=\"20\" height=\"12\" fill=\"#fc0\" filter=\"url(#d)\"/></pattern>\
             <marker id=\"mk\" markerWidth=\"30\" markerHeight=\"30\" refX=\"15\" refY=\"15\" markerUnits=\"userSpaceOnUse\" orient=\"auto\"><circle cx=\"15\" cy=\"15\" r=\"7\" fill=\"#fc0\" filter=\"url(#o)\"/></marker>\
             <clipPath id=\"ck\"><circle cx=\"60\" cy=\"40\" r=\"36\"/></clipPath>\
             <mask id=\"m\"><rect x=\"10\" y=\"10\" width=\"90\" height=\"50\" fill=\"#fff\" filter=\"url(#e)\"/></mask></defs>\
             <rect width=\"120\" height=\"50\" fill=\"url(#pt)\"/><path d=\"M10 65 L60 60 L110 70\" fill=\"none\" stroke=\"#333\" marker-mid=\"url(#mk)\" marker-end=\"url(#mk)\"/>\
             <rect x=\"30\" y=\"20\" width=\"50\" height=\"40\" fill=\"#06c\" clip-path=\"url(#ck)\" mask=\"url(#m)\" filter=\"url(#c) url(#o)\"/></svg>"
        ),
    ]
}

/// すべての文書。
fn docs() -> Vec<String> {
    let mut v = data_docs();
    for t in FRAMES {
        v.extend(framed(t));
    }
    v.extend(mixed());
    v
}

/// 文書を、描く段までの確かめ（頭の 4 バイト `heads` で倍率と範囲を変える）に通す。
fn pass(docs: &[String], heads: &[[u8; 4]]) {
    for src in docs {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap_or_else(|e| panic!("{e:?} {src}"));
        for head in heads {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops_limited(
                &data,
                &crate::fuzzing::fuzz_resources(),
                &crate::limits::Limits::DEFAULT,
                &crate::limits::RenderLimits::DEFAULT,
            );
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {src}");
        }
    }
}

const HEADS: [[u8; 4]; 6] =
    [[0, 0, 0, 0], [8, 0, 0, 0], [1, 37, 41, 0x35], [3, 200, 10, 0xf2], [5, 9, 99, 0x77], [15, 3, 2, 0]];

/// どの文書も木を作れて、描く段までの確かめ（倍率と範囲を変える）を通る（木を作る段・計画・描く段の見積もり ≥ 実際と、範囲の
/// 描画の一致）：データの組（倍率と範囲は 3 通り）。
#[test]
fn data_documents_pass_the_render_checks() {
    pass(&data_docs(), &[HEADS[0], HEADS[2], HEADS[3]]);
}

/// 同じ確かめ：格子の群の下の 1 つずつの filter と、filter の並び・拡大と反転・入れ子・pattern と marker と mask の中身。
#[test]
fn grid_documents_pass_the_render_checks() {
    pass(&framed(FRAMES[0]), &HEADS);
    pass(&mixed(), &HEADS);
}

/// 同じ確かめ：回した群の下（局所の面）。
#[test]
fn rotated_documents_pass_the_render_checks() {
    pass(&framed(FRAMES[1]), &HEADS);
}

/// 同じ確かめ：斜めの群の下（局所の面）。
#[test]
fn skewed_documents_pass_the_render_checks() {
    pass(&framed(FRAMES[2]), &HEADS);
}

/// 範囲の見積もり自身の払い（見積もりの段の手間）は、feMorphology の文書でも見積もりが `estimate_work` と比べる上限
/// （`region_self`）の内。
#[test]
fn morphology_region_estimates_fit_their_own_bound() {
    let open = RenderOptions {
        limits: RenderLimits { estimate_work: u64::MAX, ..RenderLimits::DEFAULT },
        ..RenderOptions::DEFAULT
    };
    for (k, src) in docs().iter().enumerate() {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (_, _, tot) = t.estimate_with(&open, Quality::DEFAULT, &Never).unwrap();
        let plan = t.plan(&open, &Never).unwrap();
        let (w, h) = (plan.width, plan.height);
        for rect in [
            PixelRect { x: 0, y: 0, width: w, height: h },
            PixelRect { x: w / 3, y: h / 4, width: w / 3 + 1, height: h / 2 + 1 },
            PixelRect { x: w - 1, y: h - 1, width: 1, height: 1 },
        ] {
            let mut watch = crate::doc::Watch::default();
            plan.estimate_region_watch(rect, &Never, &mut watch).unwrap();
            assert!(
                watch.work <= tot.region_self,
                "{k} 件目 {rect:?}：範囲の見積もりの払い {} > 上限 {}",
                watch.work,
                tot.region_self
            );
        }
    }
}

/// 描く手間は半径に依らない（窓の幅ごとの塊の走る最小・最大）：同じ要る範囲なら、半径 2 と半径 60 の filter の層の手間の
/// 見積もりは入る画素の数（要る範囲の広がり）の分しか違わない。半径に比例する手間（素朴な窓）なら 30 倍になる。
#[test]
fn morphology_work_does_not_grow_with_the_window() {
    let est = |r: &str| {
        // 中身はキャンバスより大きい：要る範囲はどちらも中身の箱で頭打ち
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"200\"><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"200\" height=\"200\" {SRGB}>\
             <feMorphology operator=\"dilate\" radius=\"{r}\"/></filter><rect width=\"200\" height=\"200\" fill=\"#2060a0\" filter=\"url(#f)\"/></svg>"
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (_, _, tot) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
        // filter の層の描く手間（中身の走査は `render_work` の側で、半径に依らない）
        tot.layer_work
    };
    let (small, large) = (est("2"), est("60"));
    assert!(large >= small, "{small} {large}");
    assert!(large < small.saturating_mul(2), "半径 2：{small}、半径 60：{large}");
}
