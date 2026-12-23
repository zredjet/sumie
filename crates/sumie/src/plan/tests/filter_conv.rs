//! feConvolveMatrix（M4 の単位 E2b。ADR-213）を、読む → 木 → 計画 → 描く の全体で確かめる：Chrome 158 の出力との照らし、
//! 素朴な f32 の積和との一致、文法の決まり（既定に戻る値・透明にする値）、あふれうる大きさの値、描く段までの確かめ
//! （`fuzzing::render_ops`：形の約束・見積もり ≥ 実際・範囲の一致）、核の表と手間の見積もり。

use super::filter_image::{check, doc64, draw};
use super::*;

mod data;

/// データの中身の置き換えの印（`{stripes}`・`{alphas}`）を絵に戻す。
fn expand(inner: &str) -> String {
    inner.replace("{stripes}", data::STRIPES).replace("{alphas}", data::ALPHAS)
}

/// データの組を Chrome の行と照らし（置き換えの印を戻してから）、許す差を超えたものを返す。
fn check_all(cases: &[(&str, &str, &str, &str, u8)]) -> Vec<String> {
    let inner: Vec<String> = cases.iter().map(|c| expand(c.1)).collect();
    let full: Vec<(&str, &str, &str, &str, u8)> =
        cases.iter().zip(&inner).map(|(c, s)| (c.0, s.as_str(), c.2, c.3, c.4)).collect();
    check(&full)
}

/// feConvolveMatrix は Chrome と同じ（ADR-213）：核を文書の順の逆に、入りの行を上から・画素を左から、成分ごとに積と和を別々に
/// f32 に丸めて足す。divisor・bias・preserveAlpha・target（`VALUE`）。面積 28 以上の核は 8 ビットに量子化してから当てる
/// （`QUANT`）。duplicate・wrap は読む位置を、自分の部分領域 ∩ filter の領域を内へ丸めた箱へ寄せる・折り返す（出る箱は外へ
/// 丸めたまま。箱が空なら入りをどこも透明として読む）。none は外も読む（`EDGE`）。order は f32 で読んで切り捨て、壊れた値は既定へ、核の数が違う・
/// 面積 256 超・範囲の外の target は透明（`SYNTAX`）。決まった色（feFlood）は、読む箱の全体が決まった色の箱に収まれば 8 ビットに
/// 丸めずに読む（`FLAT`）。ここまではどれも画素まで同じ。色の空間（`SPACE`）・連鎖（`CHAIN`）・単位と拡大（`UNITS`）は、
/// feConvolveMatrix に固有でない ±1（linearRGB の 8 ビットの変換・端数の位置の中身の縁）を除いて同じ。回した・斜めの群の下
/// （`LOCAL`）は局所の面の縁の差だけ。既知の差は `KNOWN`（ADR-213 (4)）。
#[test]
fn convolution_matches_chrome() {
    for (name, cases) in [
        ("value", data::VALUE),
        ("quant", data::QUANT),
        ("edge", data::EDGE),
        ("syntax", data::SYNTAX),
        ("space", data::SPACE),
        ("chain", data::CHAIN),
        ("units", data::UNITS),
        ("local", data::LOCAL),
        ("flat", data::FLAT),
        ("known", data::KNOWN),
    ] {
        let bad = check_all(cases);
        assert!(bad.is_empty(), "{name}：{bad:#?}");
    }
    // 値・大きな核・端・文法・決まった色の組は、どれも Chrome と画素まで同じ
    for c in data::VALUE.iter().chain(data::QUANT).chain(data::EDGE).chain(data::SYNTAX).chain(data::FLAT) {
        assert_eq!(c.4, 0, "{}", c.0);
    }
    assert_eq!(data::FLAT.len(), 300);
    // 色の空間・連鎖・単位は ±1 まで。sRGB の連鎖はどれも同じ、単位は端数の移動だけが ±1
    for c in data::SPACE.iter().chain(data::CHAIN).chain(data::UNITS) {
        assert!(c.4 <= 1, "{}：許す差 {}", c.0, c.4);
    }
    for c in data::CHAIN.iter().filter(|c| c.0.starts_with("srgb-")) {
        assert_eq!(c.4, 0, "{}", c.0);
    }
    for c in data::UNITS {
        assert!(c.4 == 0 || c.0 == "translate-frac", "{}", c.0);
    }
    // 回した・斜めの群の下は局所の面の縁の ±2 まで
    for c in data::LOCAL {
        assert!(c.4 <= 2, "{}：許す差 {}", c.0, c.4);
    }
    // 既知の差の組：あふれうる大きさの値の 14 形（sumie では透明：`invalid_and_overflowing_kernels_draw_nothing` が確かめる。
    // Chrome と違う絵になる 10 形は許す差が 255 で、ここの照らしは値を見ていない。Chrome も透明の 4 形は許す差 0）と、sRGB の
    // filter の回した・斜めの局所の面の 10 形（最後の写しを Chrome と同じ重みにしてからは ±1 まで）と、決まった色を丸めずに読むかの決めが Chrome の中の要る範囲（filter を掛けた
    // 要素の箱・あとに続くプリミティブ）に依る 5 形（Chrome は 8 ビットに置いて読み、sumie は丸めない：行の成分（乗算済み）で 4）と、
    // 整数に近いずらしの境の 3 形（`flat-frac-*`：Chrome は読み手の側の箱の縁の座標に足した値で比べる。ADR-213 (4)(j)。
    // `flat-frac-tiny-far-wrap` は Chrome 159 では sumie と同じ絵）。許す差 4 は 2 つの読みの差そのものなので、この 8 形の
    // 照らしは sumie の決めを見ない：決めは `flat_colors_are_read_without_rounding_when_the_taps_stay_inside` と
    // `filter::tests::shifts_near_integers_are_whole` が見る
    assert_eq!(data::KNOWN.len(), 32);
    let flat: Vec<_> = data::KNOWN.iter().filter(|c| c.0.starts_with("flat-")).collect();
    assert_eq!(flat.len(), 8);
    for c in &flat {
        assert!((1..=4).contains(&c.4), "{}：許す差 {}", c.0, c.4);
    }
    let turned: Vec<_> = data::KNOWN.iter().filter(|c| c.0.ends_with("-srgb")).collect();
    assert_eq!(turned.len(), 10);
    assert!(turned.iter().all(|c| c.4 <= 1));
    let over: Vec<_> = data::KNOWN.iter().filter(|c| !c.0.ends_with("-srgb") && !c.0.starts_with("flat-")).collect();
    assert_eq!(over.len(), 14);
    assert_eq!(over.iter().filter(|c| c.4 == 255).count(), 10);
    assert_eq!(over.iter().filter(|c| c.4 == 0).count(), 4);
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
const KA: &str = "0.3 -0.2 0.5 0.1 0.9 -0.4 0.2 0.6 -0.1";

/// feConvolveMatrix の要素（order は空なら書かない）。
fn cv(order: &str, kernel: &str, more: &str) -> String {
    let o = if order.is_empty() { String::new() } else { format!(" order=\"{order}\"") };
    format!("<feConvolveMatrix{o} kernelMatrix=\"{kernel}\" {more}/>")
}

/// 素朴な核の当て方（[`naive`]）の引数。
struct Naive {
    order: (usize, usize),
    target: (usize, usize),
    /// 文書の順の核
    kernel: Vec<f32>,
    divisor: f32,
    bias: f32,
    keep: bool,
    /// 端のモード（0 = duplicate、1 = wrap、2 = none。端の矩形は絵の全体）
    mode: u8,
}

/// 乗算済みの RGBA8 の絵 `px`（`w` × `h`）に、SVG の式のとおりに核を当てる（f32。核は 180° 回して、入りの行を上から・画素を
/// 左から足す。積と和は別々に丸める）。
fn naive(px: &[u8], w: usize, h: usize, c: &Naive) -> Vec<u8> {
    let fold = |v: i64, n: i64| match c.mode {
        0 => Some(v.clamp(0, n - 1)),
        1 => Some(v.rem_euclid(n)),
        _ => (0..n).contains(&v).then_some(v),
    };
    let at = |x: i64, y: i64| -> [u8; 4] {
        match (fold(x, w as i64), fold(y, h as i64)) {
            (Some(x), Some(y)) => {
                let i = (y as usize * w + x as usize) * 4;
                [px[i], px[i + 1], px[i + 2], px[i + 3]]
            }
            _ => [0; 4],
        }
    };
    let unit = 1.0f32 / 255.0;
    let gain = 1.0f32 / c.divisor;
    let to8 = |v: f32| (v * 255.0).round_ties_even() as u8;
    let (ox, oy) = c.order;
    let mut out = vec![0u8; px.len()];
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let mut acc = [0.0f32; 4];
            for i in 0..oy {
                for j in 0..ox {
                    let k = c.kernel[(oy - 1 - i) * ox + (ox - 1 - j)];
                    let p = at(x - c.target.0 as i64 + j as i64, y - c.target.1 as i64 + i as i64);
                    let a = f32::from(p[3]) * unit;
                    for ch in 0..4 {
                        let v = f32::from(p[ch]) * unit;
                        if !c.keep {
                            acc[ch] += k * v;
                        } else if ch < 3 && p[3] != 0 {
                            acc[ch] += k * (v / a);
                        }
                    }
                }
            }
            let r = acc.map(|v| v * gain + c.bias);
            let o = (y as usize * w + x as usize) * 4;
            if c.keep {
                let a = at(x, y)[3];
                let af = f32::from(a) * unit;
                for ch in 0..3 {
                    out[o + ch] = to8(r[ch].clamp(0.0, 1.0) * af);
                }
                out[o + 3] = a;
            } else {
                let a = r[3].clamp(0.0, 1.0);
                for ch in 0..3 {
                    out[o + ch] = to8(r[ch].clamp(0.0, a));
                }
                out[o + 3] = to8(a);
            }
        }
    }
    out
}

/// 文書の順の核の文字列を f32 の並びに。
fn floats(kernel: &str) -> Vec<f32> {
    kernel.split(' ').map(|v| v.parse::<f32>().unwrap()).collect()
}

/// 既定の divisor：文書の順の f32 の和（0 なら 1）。
fn default_divisor(k: &[f32]) -> f32 {
    let s = k.iter().fold(0.0f32, |a, v| a + v);
    if s == 0.0 { 1.0 } else { s }
}

/// 格子の sRGB の filter では、結果は filter のない絵（乗算済みの 8 ビット）に SVG の式の核を素朴に当てたものそのもの（中身は
/// キャンバスの内。半透明の重なり・反エイリアスの縁・端数の矩形・線を含む）：核の大きさと向き・target・divisor・bias・
/// preserveAlpha・端のモード（duplicate・wrap の端の矩形は filter の領域 = キャンバス）・倍率の下。
#[test]
fn convolution_is_the_plain_weighted_sum() {
    let flat = |size: &str, defs: &str, attr: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" {size}><defs>{defs}</defs><g {attr}>\
             <rect x=\"30\" y=\"18\" width=\"50\" height=\"36\" fill=\"#2c4\" fill-opacity=\".5\"/>\
             <circle cx=\"80\" cy=\"52\" r=\"13\" fill=\"#fc0\" fill-opacity=\".7\"/>\
             <rect x=\"40.5\" y=\"25.25\" width=\"12\" height=\"9.5\" fill=\"#f40\"/>\
             <path d=\"M24 60 L52 66 L70 58\" fill=\"none\" stroke=\"#036\" stroke-width=\"3\"/></g></svg>"
        )
    };
    let k12 = "0.5 -0.25 0.125 1 0.75 -0.5 0.25 0 -0.125 0.375 0.0625 0.3";
    let k5 = "0.1 0.2";
    // order・(orderX, orderY)・核・ほかの属性・(targetX, targetY)・divisor（None は既定）・bias・preserveAlpha
    type Case = (&'static str, (usize, usize), &'static str, &'static str, (usize, usize), Option<f32>, f32, bool);
    let cases: [Case; 9] = [
        ("", (3, 3), KA, "", (1, 1), None, 0.0, false),
        ("3 2", (3, 2), "1 2 3 4 5 6", "", (1, 1), None, 0.0, false),
        ("2 3", (2, 3), "1 2 3 4 5 6", "divisor=\"7.5\" bias=\"0.1\"", (1, 1), Some(7.5), 0.1, false),
        ("3", (3, 3), KA, "preserveAlpha=\"true\"", (1, 1), None, 0.0, true),
        ("3", (3, 3), KA, "preserveAlpha=\"true\" bias=\"-0.15\" divisor=\"0.8\"", (1, 1), Some(0.8), -0.15, true),
        ("4 3", (4, 3), k12, "targetX=\"3\" targetY=\"0\"", (3, 0), None, 0.0, false),
        ("4 3", (4, 3), k12, "targetX=\"0\" targetY=\"2\" bias=\"0.2\"", (0, 2), None, 0.2, false),
        ("2 1", (2, 1), k5, "divisor=\"-0.3\"", (1, 0), Some(-0.3), 0.0, false),
        ("1", (1, 1), "-1", "bias=\"1\"", (0, 0), None, 1.0, false),
    ];
    let size = "width=\"120\" height=\"80\"";
    let plain = draw(&flat(size, "", ""));
    let (w, h) = (plain.1 as usize, plain.2 as usize);
    for (order, shape, kernel, more, target, divisor, bias, keep) in cases {
        let k = floats(kernel);
        let divisor = divisor.unwrap_or_else(|| default_divisor(&k));
        for (mode, edge) in [(0u8, "duplicate"), (1, "wrap"), (2, "none")] {
            // duplicate・wrap は領域 = キャンバス（端の矩形が絵の全体）、none は広い領域（キャンバスの外は透明）
            let region = if mode == 2 {
                "x=\"-60\" y=\"-60\" width=\"240\" height=\"200\""
            } else {
                "x=\"0\" y=\"0\" width=\"120\" height=\"80\""
            };
            let f = format!(
                "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" {region} {SRGB}>{}</filter>",
                cv(order, kernel, &format!("{more} edgeMode=\"{edge}\""))
            );
            let got = draw(&flat(size, &f, "filter=\"url(#f)\""));
            let c = Naive { order: shape, target, kernel: k.clone(), divisor, bias, keep, mode };
            assert!(got.0 == naive(&plain.0, w, h, &c), "{order:?} {kernel} {more} {edge}");
        }
    }
    // 倍率 2 の下：核は画素にそのまま当てる（大きさを変えない）
    let size = "width=\"240\" height=\"160\" viewBox=\"0 0 120 80\"";
    let plain = draw(&flat(size, "", ""));
    assert_eq!((plain.1, plain.2), (240, 160));
    let f = big("f", SRGB, &cv("3 2", "1 2 3 4 5 6", "edgeMode=\"none\""));
    let got = draw(&flat(size, &f, "filter=\"url(#f)\""));
    let k = floats("1 2 3 4 5 6");
    let c = Naive {
        order: (3, 2),
        target: (1, 1),
        divisor: default_divisor(&k),
        kernel: k,
        bias: 0.0,
        keep: false,
        mode: 2,
    };
    assert!(got.0 == naive(&plain.0, 240, 160, &c));
}

/// 壊れた・範囲の外の属性の決まり（ADR-213 (1)）を、同じ意味の書き方の絵と比べる（格子・回転・斜めの群の下。連鎖の頭・間）：
/// order（読めない・1 未満は 3 × 3。f32 で読んで 0 の向きに切り捨てる）・target（読めなければ 0）・divisor（読めなければ 1、
/// 0 は既定）・bias（読めなければ 0）・edgeMode（知らない言葉は duplicate）・preserveAlpha（true のほかは false）。
#[test]
fn broken_attributes_fall_back_like_chrome() {
    let around = |m: &str| {
        [
            big("f", "", m),
            big("g", SRGB, &format!("<feGaussianBlur stdDeviation=\"1.5\"/>{m}<feOffset dx=\"3\" dy=\"2\"/>")),
        ]
        .concat()
    };
    let k6 = "0.3 -0.2 0.5 0.1 0.9 -0.4";
    // 同じ絵になる書き方の組（左が壊れた・変わった書き方）
    let same: [(String, String); 27] = [
        // order
        (cv("abc", KA, ""), cv("3", KA, "")),
        (cv("-3", KA, ""), cv("3", KA, "")),
        (cv("0", KA, ""), cv("3", KA, "")),
        (cv("3 0", KA, ""), cv("3", KA, "")),
        (cv("0.9", KA, ""), cv("3", KA, "")),
        (cv("3 3 3", KA, ""), cv("3", KA, "")),
        (cv("1e39", KA, ""), cv("3", KA, "")),
        (cv("", KA, ""), cv("3", KA, "")),
        (cv("3.5", KA, ""), cv("3", KA, "")),
        (cv("2.9 3.1", k6, ""), cv("2 3", k6, "")),
        (cv("2.9999999 3", KA, ""), cv("3", KA, "")),
        (cv("2.99999 3", k6, ""), cv("2 3", k6, "")),
        (cv("0.99999999 3", "0.2 0.5 0.3", ""), cv("1 3", "0.2 0.5 0.3", "")),
        // target
        (cv("3", KA, "targetX=\"abc\""), cv("3", KA, "targetX=\"0\"")),
        (cv("3", KA, "targetY=\"1.5\""), cv("3", KA, "targetY=\"0\"")),
        (cv("3", KA, "targetX=\"\""), cv("3", KA, "targetX=\"0\"")),
        (cv("5 3", &[KA, k6].join(" "), ""), cv("5 3", &[KA, k6].join(" "), "targetX=\"2\" targetY=\"1\"")),
        // divisor
        (cv("3", KA, "divisor=\"abc\""), cv("3", KA, "divisor=\"1\"")),
        (cv("3", KA, "divisor=\"1e39\""), cv("3", KA, "divisor=\"1\"")),
        (cv("3", KA, "divisor=\"0\""), cv("3", KA, "")),
        (cv("3", KA, "divisor=\"-0\""), cv("3", KA, "")),
        (cv("3", "1 -1 0 0 0 0 0 1 -1", ""), cv("3", "1 -1 0 0 0 0 0 1 -1", "divisor=\"1\"")),
        // bias
        (cv("3", KA, "bias=\"abc\""), cv("3", KA, "bias=\"0\"")),
        (cv("3", KA, "bias=\"1e39\""), cv("3", KA, "")),
        // edgeMode・preserveAlpha
        (cv("3", KA, "edgeMode=\"foo\""), cv("3", KA, "edgeMode=\"duplicate\"")),
        (cv("3", KA, "edgeMode=\"WRAP\""), cv("3", KA, "")),
        (cv("3", KA, "preserveAlpha=\"TRUE\""), cv("3", KA, "preserveAlpha=\"false\"")),
    ];
    for t in FRAMES {
        for id in ["f", "g"] {
            let attr = format!("filter=\"url(#{id})\"");
            for (a, b) in &same {
                assert!(draw(&doc(t, &around(a), &attr)) == draw(&doc(t, &around(b), &attr)), "{t:?} {id} {a}");
            }
            // 違う絵になる組（決まりが効いていること）
            let base = draw(&doc(t, &around(&cv("3", KA, "")), &attr));
            for other in [
                cv("3", KA, "targetX=\"0\""),
                cv("3", KA, "divisor=\"1\""),
                cv("3", KA, "bias=\"0.2\""),
                cv("3", KA, "preserveAlpha=\"true\""),
                cv("3", KA, "edgeMode=\"none\" bias=\"0.2\""),
            ] {
                assert!(draw(&doc(t, &around(&other), &attr)) != base, "{t:?} {id} {other}");
            }
        }
    }
}

/// 透明に描く書き方（ADR-213 (1)）：核の数が order の積と違う・核がない・読めない、面積が 256 を超える、target が範囲の外
/// （負・order 以上）。あふれうる大きさの値（ADR-213 (4)：核の絶対値の和・量子化した核の絶対値の和 × |gain|・|bias| が 2¹¹⁸ を
/// 超える、divisor が非正規数）。端の矩形が空で bias のない duplicate・wrap（入りを透明として読む。ADR-213 (3)）。境の内の値は描く。
#[test]
fn invalid_and_overflowing_kernels_draw_nothing() {
    let pic = |m: &str, t: &str| draw(&doc(t, &big("f", SRGB, m), "filter=\"url(#f)\""));
    let blank = |p: &(Vec<u8>, u32, u32)| p.0.iter().all(|&v| v == 0);
    let ones = |n: usize| vec!["0.01"; n].join(" ");
    let big3 = ["3e38"; 9].join(" ");
    let void = [
        cv("3", "0.3 -0.2 0.5 0.1 0.9 -0.4 0.2 0.6", ""),
        cv("3", &format!("{KA} 0.25"), ""),
        cv("3", "0.3 -0.2 0.5 0.1 abc -0.4 0.2 0.6 -0.1", ""),
        cv("3", "", ""),
        "<feConvolveMatrix order=\"3\"/>".to_string(),
        cv("2", KA, ""),
        cv("17", &ones(289), ""),
        cv("257 1", &ones(257), ""),
        cv("1 257", &ones(257), ""),
        cv("3", KA, "targetX=\"3\""),
        cv("3", KA, "targetY=\"-1\""),
        cv("3 2", "1 2 3 4 5 6", "targetY=\"2\""),
        // あふれうる大きさ
        cv("3", &big3, ""),
        cv("3", "0 0 0 0 3e38 0 0 0 0", ""),
        cv("3", "0 0 0 0 1e36 0 0 0 0", "divisor=\"1\""),
        cv("3", "0 0 0 0 3.4e35 0 0 0 0", ""),
        cv("3", "3e38 -3e38 3e38 -3e38 3e38 -3e38 3e38 -3e38 0", ""),
        cv("3", "0 0 0 0 1 0 0 0 0", "divisor=\"1e-45\""),
        cv("3", "0 0 0 0 1 0 0 0 0", "divisor=\"1e-39\""),
        cv("3", "0 0 0 0 1 0 0 0 0", "divisor=\"1e-37\""),
        cv("3", KA, "divisor=\"1e-36\""),
        cv("3", "0 0 0 0 1 0 0 0 0", "bias=\"3e38\""),
        cv("3", "0 0 0 0 1 0 0 0 0", "bias=\"-3e38\""),
        cv("3", "0 0 0 0 1 0 0 0 0", "bias=\"3.4e35\""),
        cv("7 4", &["3e38", "-3e38"].repeat(14).join(" "), ""),
    ];
    // 端の矩形が空（内へ丸めると幅か高さがなくなる部分領域。格子の群の下：局所の面は部分領域の写り方が違う）で bias が
    // ない：入りをどこも透明として読むので透明（正の bias は `empty_edge_rectangles_read_a_transparent_input`）
    for m in [
        cv("3", KA, "edgeMode=\"duplicate\" x=\"40.2\" y=\"20\" width=\"1.5\" height=\"30\""),
        cv("3", KA, "edgeMode=\"wrap\" x=\"30\" y=\"20.3\" width=\"40\" height=\"1.4\""),
        cv("3", KA, "x=\"40.2\" y=\"20.3\" width=\"0.6\" height=\"0.4\""),
    ] {
        assert!(blank(&pic(&m, "")), "{m}");
    }
    // 同じ部分領域でも、none と、内へ丸めて 1 画素残る duplicate は描く
    for m in [
        cv("3", KA, "edgeMode=\"none\" x=\"40.2\" y=\"20\" width=\"1.5\" height=\"30\""),
        cv("3", KA, "edgeMode=\"duplicate\" x=\"40.2\" y=\"20\" width=\"1.9\" height=\"30\""),
    ] {
        assert!(!blank(&pic(&m, "")), "{m}");
    }
    for t in FRAMES {
        for m in &void {
            assert!(blank(&pic(m, t)), "{t:?} {m}");
        }
        // 境の内は描く：面積 256・端の target・2¹¹⁸ の内の値と divisor
        for m in [
            cv("16", &ones(256), ""),
            cv("256 1", &ones(256), ""),
            cv("3", KA, "targetX=\"2\" targetY=\"0\""),
            cv("3", "0 0 0 0 1e29 0 0 0 0", ""),
            cv("3", "0 0 0 0 1e29 0 0 0 0", "divisor=\"1\""),
            cv("3", "0 0 0 0 1e31 0 0 0 0", ""),
            cv("3", "0 0 0 0 1e35 0 0 0 0", "divisor=\"1\""),
            cv("3", KA, "divisor=\"1e-30\""),
            cv("3", "0 0 0 0 1 0 0 0 0", "bias=\"1e31\""),
            cv("3", "0 0 0 0 1 0 0 0 0", "divisor=\"1e-30\""),
            cv("3", "0 0 0 0 1 0 0 0 0", "bias=\"1e29\""),
        ] {
            assert!(!blank(&pic(&m, t)), "{t:?} {m}");
        }
    }
}

/// 端の矩形が空の duplicate・wrap は、入りをどこも透明として読む（ADR-213 (3)。Chrome 158 と同じ）：preserveAlpha でない正の
/// bias は、出る箱（外へ丸めた部分領域）を `to8(bias)` の乗算済みの白で塗る。負の bias・preserveAlpha（中心の α が 0）は透明。
/// 核・divisor に依らない。none は入りをそのまま読む（別の絵）。
#[test]
fn empty_edge_rectangles_read_a_transparent_input() {
    let pic = |m: &str| draw(&doc("", &big("f", SRGB, m), "filter=\"url(#f)\""));
    // 部分領域と、出る箱（x0, y0, x1, y1）：内へ丸めると幅（1・3 つ目）か高さ（2・3 つ目）がなくなる
    let subs = [
        ("x=\"40.2\" y=\"20\" width=\"1.5\" height=\"30\"", [40usize, 20, 42, 50]),
        ("x=\"30\" y=\"20.3\" width=\"40\" height=\"1.4\"", [30, 20, 70, 22]),
        ("x=\"40.2\" y=\"20.3\" width=\"0.6\" height=\"0.4\"", [40, 20, 41, 21]),
    ];
    // bias と、塗る値（偶数への丸めの `to8`：0.25 → 64、0.5 → 128、0.1 → 26、0.002 → 1、0.0019 → 0、2 → 255）
    let biases = [("0.25", 64u8), ("0.5", 128), ("0.1", 26), ("0.002", 1), ("0.0019", 0), ("2", 255)];
    for mode in ["duplicate", "wrap"] {
        for (sub, [x0, y0, x1, y1]) in subs {
            for (bias, v) in biases {
                for (order, kernel, more) in
                    [("3", KA, ""), ("1", "5", ""), ("5 2", "1 2 3 4 5 6 7 8 9 10", "divisor=\"-3\"")]
                {
                    let m = cv(order, kernel, &format!("edgeMode=\"{mode}\" bias=\"{bias}\" {more} {sub}"));
                    let (px, w, h) = pic(&m);
                    for y in 0..h as usize {
                        for x in 0..w as usize {
                            let want = if (x0..x1).contains(&x) && (y0..y1).contains(&y) { [v; 4] } else { [0; 4] };
                            let at = (y * w as usize + x) * 4;
                            assert_eq!(px[at..at + 4], want, "{m}：({x}, {y})");
                        }
                    }
                }
            }
            // 負の bias・preserveAlpha は透明
            for more in
                ["bias=\"-0.25\"", "bias=\"0.25\" preserveAlpha=\"true\"", "bias=\"-0.0\"", "preserveAlpha=\"true\""]
            {
                let m = cv("3", KA, &format!("edgeMode=\"{mode}\" {more} {sub}"));
                assert!(pic(&m).0.iter().all(|&b| b == 0), "{m}");
            }
            // none は入りを読む：bias で塗っただけの絵と違う
            let flat = pic(&cv("3", KA, &format!("edgeMode=\"{mode}\" bias=\"0.25\" {sub}")));
            let none = pic(&cv("3", KA, &format!("edgeMode=\"none\" bias=\"0.25\" {sub}")));
            assert!(none.0 != flat.0, "{mode} {sub}");
        }
    }
    // 部分領域 ∩ filter の領域が空になる（領域の外の部分領域）ときは、出る箱も空で透明
    let out = "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"30\" y=\"18\" width=\"20\" height=\"20\" color-interpolation-filters=\"sRGB\">\
               <feConvolveMatrix order=\"3\" kernelMatrix=\"0.3 -0.2 0.5 0.1 0.9 -0.4 0.2 0.6 -0.1\" bias=\"0.25\" x=\"60.2\" y=\"20\" width=\"1.5\" height=\"10\"/></filter>";
    assert!(draw(&doc("", out, "filter=\"url(#f)\"")).0.iter().all(|&b| b == 0));
}

/// 決まった色（`#101820`・不透明度 0.1）を読む 64 × 40 の文書：filter の属性 `region`・feFlood の属性 `flood`・間の
/// プリミティブ `mid`・feConvolveMatrix の属性 `conv`。中身は透明。
fn flood_doc(region: &str, flood: &str, mid: &str, conv: &str) -> String {
    doc64(
        "",
        &format!(
            "<filter id=\"f\" {region}><feFlood flood-color=\"#101820\" flood-opacity=\"0.1\" {flood} result=\"a\"/>{mid}\
             <feConvolveMatrix {conv}/></filter><rect width=\"64\" height=\"40\" fill=\"#fff\" fill-opacity=\"0\" filter=\"url(#f)\"/>"
        ),
    )
}

/// 文書のただ 1 つの feConvolveMatrix の計画の決め（[`crate::filter::PlanPrim::flat`]）と、中の区画を持つか。
fn flat_of(src: &str) -> (u8, bool) {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let c: Vec<_> = plan.fprims.as_slice().iter().filter(|p| p.kind == crate::filter::K_CONV).collect();
    assert_eq!(c.len(), 1, "{src}");
    (c[0].flat, c[0].mid_slot != crate::filter::NO_SLOT)
}

/// 決めの表の 1 行：filter の属性・feFlood の属性・間のプリミティブ・核・feConvolveMatrix のほかの属性・none／duplicate／wrap の
/// 決め（[`crate::filter::PlanPrim::flat`]）。
type FlatCase = (&'static str, &'static str, &'static str, &'static str, &'static str, [u8; 3]);

/// 決まった色を読む feConvolveMatrix の決め（ADR-213 (2)(e)。Chrome 158 の出力で照らした形）：sRGB の読み手は、読む箱の全体が
/// 決まった色の箱に収まれば、決まった色を 8 ビットに丸めずに核を当てる（3 × 3 の 1 の核・divisor 1 の真ん中の画素は
/// (14, 22, 29, 230)。8 ビットに置いて読めば (18, 18, 27, 234)）。丸めない形は中の区画を持たない。
#[test]
fn flat_colors_are_read_without_rounding_when_the_taps_stay_inside() {
    const BIG: &str = "filterUnits=\"userSpaceOnUse\" x=\"-20\" y=\"-20\" width=\"104\" height=\"80\" color-interpolation-filters=\"sRGB\"";
    const CAN: &str = "filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\" color-interpolation-filters=\"sRGB\"";
    const LIN: &str = "filterUnits=\"userSpaceOnUse\" x=\"-20\" y=\"-20\" width=\"104\" height=\"80\"";
    const F: &str = "x=\"10\" y=\"8\" width=\"40\" height=\"24\"";
    const SMALL: &str = "x=\"10\" y=\"8\" width=\"8\" height=\"6\"";
    const TILE: &str = "<feTile x=\"0\" y=\"0\" width=\"64\" height=\"40\"/>";
    const TILED: &str = "x=\"4\" y=\"4\" width=\"30\" height=\"24\"";
    const OFF2_TILE: &str = "<feOffset dx=\"2\" x=\"10\" y=\"8\" width=\"8\" height=\"6\"/><feTile x=\"0\" y=\"0\" width=\"64\" height=\"40\"/>";
    const OFF25_TILE: &str = "<feOffset dx=\"2.5\" x=\"10\" y=\"8\" width=\"8\" height=\"6\"/><feTile x=\"0\" y=\"0\" width=\"64\" height=\"40\"/>";
    const ONES: &str = "order=\"3\" kernelMatrix=\"1 1 1 1 1 1 1 1 1\" divisor=\"1\"";
    const ONE: &str = "order=\"1\" kernelMatrix=\"9\" divisor=\"1\"";
    use crate::filter::{FLAT_ALL as ALL, FLAT_EACH as EACH};
    let cases: &[FlatCase] = &[
        // 読む箱が決まった色の箱に収まるか（none は核の届きだけ広げる。duplicate・wrap は端の矩形へ寄せる・折り返す）
        (BIG, F, "", ONES, "x=\"11\" y=\"9\" width=\"38\" height=\"22\"", [ALL, ALL, ALL]),
        (BIG, F, "", ONES, "x=\"10\" y=\"9\" width=\"39\" height=\"22\"", [0, ALL, ALL]),
        (BIG, F, "", ONES, F, [0, ALL, ALL]),
        (BIG, F, "", ONES, "x=\"5\" y=\"4\" width=\"50\" height=\"32\"", [0, 0, 0]),
        (BIG, F, "", ONES, "", [0, ALL, ALL]),
        // 領域がキャンバスより広ければ、要る範囲（キャンバス）で切った出る箱の窓は決まった色の箱に収まる
        (BIG, "", "", ONES, "", [ALL, ALL, ALL]),
        (CAN, "", "", ONES, "", [0, ALL, ALL]),
        // preserveAlpha・bias は同じ決まり（preserveAlpha でない 0 でない bias の出る箱は前向きで切らない）
        (BIG, "", "", ONES, "preserveAlpha=\"true\"", [ALL, ALL, ALL]),
        (BIG, F, "", ONES, "x=\"11\" y=\"9\" width=\"38\" height=\"22\" bias=\"0.05\"", [ALL, ALL, ALL]),
        (BIG, "x=\"-5\" y=\"-5\" width=\"74\" height=\"50\"", "", ONES, "bias=\"0.05\"", [ALL, ALL, ALL]),
        // 1 × 1 の核：preserveAlpha か bias が 0 なら、どの箱でも丸めない。ほかは上の決まり
        (BIG, F, "", ONE, "x=\"5\" y=\"4\" width=\"50\" height=\"32\"", [EACH, EACH, EACH]),
        (
            BIG,
            F,
            "",
            ONE,
            "x=\"5\" y=\"4\" width=\"50\" height=\"32\" bias=\"0.1\" preserveAlpha=\"true\"",
            [EACH, EACH, EACH],
        ),
        (BIG, F, "", ONE, "x=\"5\" y=\"4\" width=\"50\" height=\"32\" bias=\"0.1\"", [0, 0, 0]),
        (BIG, "", "", ONE, "bias=\"0.05\"", [ALL, ALL, ALL]),
        // 値を通すだけの feOffset・入り 1 つの feMerge 越し
        (BIG, "", "<feOffset dx=\"3\" dy=\"2\"/>", ONES, "", [ALL, ALL, ALL]),
        (BIG, F, "<feOffset dx=\"3\" dy=\"2\"/>", ONES, "", [0, 0, 0]),
        (BIG, "", "<feMerge><feMergeNode in=\"a\"/></feMerge>", ONES, "", [ALL, ALL, ALL]),
        // linearRGB の読み手・空間の違う値を通すだけのプリミティブ越し・色の段越しは 8 ビット
        (LIN, "", "", ONES, "", [0, 0, 0]),
        (BIG, "", "", ONES, "color-interpolation-filters=\"linearRGB\"", [0, 0, 0]),
        (BIG, "", "<feOffset dx=\"1\" color-interpolation-filters=\"linearRGB\"/>", ONES, "", [0, 0, 0]),
        (BIG, "", "<feColorMatrix type=\"saturate\" values=\"1\"/>", ONES, "", [0, 0, 0]),
        // 決まった色で埋まった 1 段のタイル：寄せる・折り返す所があれば 8 ビット。穴のあるタイル・2 段のタイルも 8 ビット
        (BIG, SMALL, TILE, ONES, "x=\"4\" y=\"4\" width=\"50\" height=\"30\"", [ALL, 0, 0]),
        (BIG, SMALL, TILE, ONE, "x=\"4\" y=\"4\" width=\"50\" height=\"30\"", [EACH, EACH, EACH]),
        (
            BIG,
            SMALL,
            "<feTile x=\"-20\" y=\"-20\" width=\"104\" height=\"80\"/>",
            ONES,
            "x=\"-5\" y=\"-5\" width=\"74\" height=\"50\"",
            [ALL, ALL, ALL],
        ),
        (
            BIG,
            "x=\"10\" y=\"8\" width=\"6\" height=\"4\"",
            "<feOffset dx=\"1\" dy=\"1\" x=\"10\" y=\"8\" width=\"10\" height=\"8\"/><feTile x=\"0\" y=\"0\" width=\"64\" height=\"40\"/>",
            ONE,
            "x=\"4\" y=\"4\" width=\"50\" height=\"30\"",
            [0, 0, 0],
        ),
        (
            BIG,
            "x=\"10\" y=\"8\" width=\"4\" height=\"4\"",
            "<feTile x=\"10\" y=\"8\" width=\"12\" height=\"8\"/><feTile x=\"0\" y=\"0\" width=\"64\" height=\"40\"/>",
            ONES,
            "x=\"4\" y=\"4\" width=\"50\" height=\"30\"",
            [0, 0, 0],
        ),
    ];
    let shifted: &[FlatCase] = &[
        // 端数の feOffset 越し：1 つまで。寄せる・折り返す所があれば 8 ビット。wrap は端の矩形の全体が決まった色の箱（端数で
        // ずれた側の 1 画素を除く）に収まることも要る。2 つ目の端数の feOffset・あとのタイルは 8 ビットに置く
        (BIG, "", "<feOffset dx=\"2.5\"/>", ONES, "", [ALL, ALL, 0]),
        (BIG, "", "<feOffset dx=\"2.5\"/>", ONE, "", [EACH, EACH, 0]),
        (BIG, "", "<feOffset dx=\"2.5\"/>", ONES, "x=\"-5\" y=\"-5\" width=\"74\" height=\"50\"", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dx=\"2.5\"/>", ONES, "x=\"0\" y=\"0\" width=\"64\" height=\"40\"", [ALL, 0, 0]),
        (BIG, "", "<feOffset dx=\"2.75\"/>", ONES, "x=\"-17\" y=\"-19\" width=\"103\" height=\"78\"", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dx=\"2.75\"/>", ONES, "x=\"-18\" y=\"-19\" width=\"104\" height=\"78\"", [ALL, ALL, 0]),
        (BIG, "", "<feOffset dx=\"-2.75\"/>", ONES, "x=\"-22\" y=\"-19\" width=\"103\" height=\"78\"", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dx=\"-2.75\"/>", ONES, "x=\"-22\" y=\"-19\" width=\"104\" height=\"78\"", [ALL, ALL, 0]),
        (BIG, "", "<feOffset dx=\"0.5\"/><feOffset dx=\"0.5\"/>", ONES, "", [0, 0, 0]),
        (BIG, "", "<feOffset dx=\"2.5\"/><feOffset dx=\"1\" dy=\"1\"/>", ONES, "", [ALL, ALL, 0]),
        (
            BIG,
            "",
            "<feOffset dx=\"2.5\"/><feTile x=\"-20\" y=\"-20\" width=\"104\" height=\"80\"/>",
            ONES,
            "",
            [0, 0, 0],
        ),
        // 整数から 0.001 の内のずらしは整数のずらし（端数に数えない）。比べは f32 に丸めた値で（`filter::shift_whole`）：
        // 4.001（f32 で 4.0009999…）・0.999 は整数、8.001（f32 で 8.0010004…）・8.999 は端数（どれも Chrome 158 と同じ決め）
        (BIG, "", "<feOffset dx=\"0.001\"/>", ONES, "", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dx=\"4.001\"/>", ONES, "", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dx=\"0.999\" dy=\"-4.001\"/>", ONES, "", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dx=\"8.001\"/>", ONES, "", [ALL, ALL, 0]),
        (BIG, "", "<feOffset dy=\"8.999\"/>", ONES, "", [ALL, ALL, 0]),
        (BIG, "", "<feOffset dx=\"2.9999999\" dy=\"-0.001\"/>", ONES, "", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dx=\"0.001\"/><feOffset dx=\"2.999\"/>", ONES, "", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dx=\"0.002\"/>", ONES, "", [ALL, ALL, 0]),
        (BIG, "", "<feOffset dy=\"-0.002\"/>", ONES, "", [ALL, ALL, 0]),
        // 欠ける側（`filter::shift_frac`）：端数が負なら終わりの側・正なら始めの側の 1 画素だけを除く。x の終わりと y の両側
        // （x の始めは上の 2.75 の 2 行。E2b の 5 回目のレビュー。Chrome 159 で照らした）
        (
            BIG,
            "",
            "<feOffset dx=\"-0.002\"/>",
            ONES,
            "x=\"-20\" y=\"-20\" width=\"103\" height=\"80\"",
            [ALL, ALL, ALL],
        ),
        (BIG, "", "<feOffset dx=\"-0.002\"/>", ONES, "x=\"-19\" y=\"-20\" width=\"103\" height=\"80\"", [ALL, ALL, 0]),
        (BIG, "", "<feOffset dy=\"0.002\"/>", ONES, "x=\"-20\" y=\"-19\" width=\"104\" height=\"79\"", [ALL, ALL, ALL]),
        (BIG, "", "<feOffset dy=\"0.002\"/>", ONES, "x=\"-20\" y=\"-20\" width=\"104\" height=\"79\"", [ALL, ALL, 0]),
        (
            BIG,
            "",
            "<feOffset dy=\"-0.002\"/>",
            ONES,
            "x=\"-20\" y=\"-20\" width=\"104\" height=\"79\"",
            [ALL, ALL, ALL],
        ),
        (BIG, "", "<feOffset dy=\"-0.002\"/>", ONES, "x=\"-20\" y=\"-19\" width=\"104\" height=\"79\"", [ALL, ALL, 0]),
        // .5 のすぐ下のずらし（f64 では 0 へ、f32 の値は 0.5）：欠ける側は sumie が実際にずらす整数 0 からの符号で決めて始めの側
        (BIG, F, "<feOffset dx=\"0.4999999999\"/>", ONES, "x=\"12\" y=\"12\" width=\"37\" height=\"16\"", [ALL, 0, 0]),
        (BIG, F, "<feOffset dx=\"0.4999999999\"/>", ONES, "x=\"11\" y=\"12\" width=\"38\" height=\"16\"", [0, 0, 0]),
        // 折り返すタイルの入りが端数の feOffset を通っていれば 8 ビット（整数のずらしなら丸めない）
        (BIG, TILED, OFF2_TILE, ONES, "x=\"4\" y=\"4\" width=\"50\" height=\"30\"", [ALL, 0, 0]),
        (BIG, TILED, OFF25_TILE, ONES, "x=\"4\" y=\"4\" width=\"50\" height=\"30\"", [0, 0, 0]),
        // 非対称の窓（target 0・0 は右と下へ 2 つ読む）：none は、入りの区域を核の届きだけ広げた箱 ∩ 部分領域のために読む箱が
        // 決まった色の箱に収まるか。preserveAlpha でも同じ箱で決める（区域は入りの区域のまま）
        (BIG, F, "", ONES, "targetX=\"0\" targetY=\"0\" x=\"10\" y=\"8\" width=\"38\" height=\"22\"", [ALL, ALL, ALL]),
        (BIG, F, "", ONES, "targetX=\"0\" targetY=\"0\" x=\"9\" y=\"8\" width=\"39\" height=\"22\"", [0, 0, 0]),
        (
            BIG,
            F,
            "",
            ONES,
            "targetX=\"0\" targetY=\"0\" preserveAlpha=\"true\" x=\"10\" y=\"8\" width=\"38\" height=\"22\"",
            [ALL, ALL, ALL],
        ),
        (
            BIG,
            F,
            "",
            ONES,
            "targetX=\"0\" targetY=\"0\" preserveAlpha=\"true\" x=\"9\" y=\"8\" width=\"39\" height=\"22\"",
            [0, 0, 0],
        ),
        (
            BIG,
            F,
            "",
            ONES,
            "targetX=\"2\" targetY=\"2\" preserveAlpha=\"true\" x=\"12\" y=\"10\" width=\"39\" height=\"22\"",
            [0, 0, 0],
        ),
    ];
    assert_eq!(cases.len() + shifted.len(), 61);
    for (n, (region, flood, mid, kernel, more, want)) in cases.iter().chain(shifted).enumerate() {
        for (mode, want) in ["none", "duplicate", "wrap"].iter().zip(want) {
            let src = flood_doc(region, flood, mid, &format!("{kernel} edgeMode=\"{mode}\" {more}"));
            let (flat, mid_slot) = flat_of(&src);
            assert_eq!(flat, *want, "{n} {mode}：{src}");
            // 丸めない形は入りを写さない
            assert!(flat == 0 || !mid_slot, "{n} {mode}");
        }
    }
    // 値：丸めない読みと 8 ビットの読み（3 × 3 の 1 の核。真ん中の画素）
    let at = |src: &str| {
        let (px, w, _) = draw(src);
        let i = ((20 * w + 30) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    let ones = |mode: &str, more: &str| format!("{ONES} edgeMode=\"{mode}\" {more}");
    for mode in ["none", "duplicate", "wrap"] {
        assert_eq!(at(&flood_doc(BIG, "", "", &ones(mode, ""))), [14, 22, 29, 230], "{mode}");
        assert_eq!(
            at(&flood_doc(BIG, F, "", &ones(mode, "x=\"5\" y=\"4\" width=\"50\" height=\"32\""))),
            [18, 18, 27, 234],
            "{mode}"
        );
        // linearRGB の読み手は 8 ビット（α は 9 × 26。色は linearRGB の 8 ビットで 0）
        assert_eq!(at(&flood_doc(LIN, "", "", &ones(mode, ""))), [0, 0, 0, 234], "{mode}");
        assert_eq!(at(&flood_doc(BIG, "", "", &ones(mode, "bias=\"0.05\""))), [27, 34, 42, 242], "{mode}");
        assert_eq!(at(&flood_doc(BIG, "", "", &ones(mode, "preserveAlpha=\"true\""))), [14, 22, 26, 26], "{mode}");
        // 1 × 1 の核：決まった色の箱の内は丸めない値、外は透明（none）か、端の矩形へ寄せた・折り返した先の値
        let one =
            flood_doc(BIG, F, "", &format!("{ONE} edgeMode=\"{mode}\" x=\"5\" y=\"4\" width=\"50\" height=\"32\""));
        let (px, w, _) = draw(&one);
        let p = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(p(30, 20), [14, 22, 29, 230], "{mode}");
        assert_eq!(p(10, 8), [14, 22, 29, 230], "{mode}");
        assert_eq!(p(9, 20), [0; 4], "{mode}");
        assert_eq!(p(4, 20), [0; 4], "{mode}");
        // 作れない核は丸めない形でも透明
        assert_eq!(
            at(&flood_doc(
                BIG,
                "",
                "",
                &format!("order=\"1\" kernelMatrix=\"3e38\" divisor=\"1\" edgeMode=\"{mode}\"")
            )),
            [0; 4],
            "{mode}"
        );
        assert_eq!(at(&flood_doc(BIG, "", "", &ones(mode, "bias=\"3e38\""))), [0; 4], "{mode}");
    }
    // 手間：丸めない形（1 画素を求めて置く）は、8 ビットに置いて画素ごとに核を当てる形より軽い
    let work = |src: &str| {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap().2.layer_work
    };
    assert!(work(&flood_doc(BIG, "", "", &ones("none", ""))) < work(&flood_doc(LIN, "", "", &ones("none", ""))));
}

/// duplicate・wrap の端の矩形は、自分の部分領域 ∩ filter の領域を内へ丸めた箱で、出る箱は外へ丸めたまま（ADR-213 (3)）：
/// 1 画素の縦の帯の絵を右へ 3 ずらして読む核（`1 0 0 0 0 0 0`）で、出る列がどの列の色を持つかを見る。
#[test]
fn bounded_edges_use_the_inward_rounded_rectangle() {
    // 列 x の色は (4x, 100, 200)
    let stripes: String = (0..64)
        .map(|x| format!("<rect x=\"{x}\" y=\"0\" width=\"1\" height=\"40\" fill=\"rgb({},100,200)\"/>", x * 4))
        .collect();
    // 行 13 の、出ている列ごとの元の列
    let cols = |mode: &str, kernel: &str, region: &str, sub: &str| -> Vec<(usize, usize)> {
        let f = format!(
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" {region} {SRGB}><feConvolveMatrix order=\"7 1\" kernelMatrix=\"{kernel}\" edgeMode=\"{mode}\" {sub}/></filter>"
        );
        let (px, w, _) = draw(&doc64("", &format!("{f}<g filter=\"url(#f)\">{stripes}</g>")));
        (0..w as usize)
            .filter(|&x| px[(13 * w as usize + x) * 4 + 3] != 0)
            .map(|x| (x, usize::from(px[(13 * w as usize + x) * 4]) / 4))
            .collect()
    };
    let far = "x=\"-20\" y=\"-20\" width=\"104\" height=\"80\"";
    let (right, left) = ("1 0 0 0 0 0 0", "0 0 0 0 0 0 1");
    // 部分領域 23.5〜38：出る箱は 23〜38、端の矩形は 24〜38
    let sub = "x=\"23.5\" y=\"8.25\" width=\"14.5\" height=\"10\"";
    let got = cols("duplicate", right, far, sub);
    assert_eq!(got.first(), Some(&(23, 26)));
    assert_eq!(&got[11..], [(34, 37), (35, 37), (36, 37), (37, 37)]);
    let got = cols("duplicate", left, far, sub);
    assert_eq!(&got[..5], [(23, 24), (24, 24), (25, 24), (26, 24), (27, 24)]);
    let got = cols("wrap", right, far, sub);
    assert_eq!(&got[11..], [(34, 37), (35, 24), (36, 25), (37, 26)]);
    let got = cols("wrap", left, far, sub);
    assert_eq!(&got[..5], [(23, 34), (24, 35), (25, 36), (26, 37), (27, 24)]);
    // none はそのまま読む
    let got = cols("none", left, far, sub);
    assert_eq!(&got[..2], [(23, 20), (24, 21)]);
    // 端数の領域 17.5〜42.5 と、その外へ出る端数の部分領域 10.3〜30.6：交わり 17.5〜30.6 を内へ丸めた 18〜30
    let region = "x=\"17.5\" y=\"6.25\" width=\"25\" height=\"13.5\"";
    let sub = "x=\"10.3\" y=\"2.4\" width=\"20.3\" height=\"12.2\"";
    let got = cols("duplicate", left, region, sub);
    assert_eq!(got.first(), Some(&(17, 18)));
    assert_eq!(got.len(), 14);
    let got = cols("wrap", right, region, sub);
    assert_eq!(&got[10..], [(27, 18), (28, 19), (29, 20), (30, 21)]);
    // 1 画素の端の矩形（23.2〜25.1 → 24〜25）：どの列もその 1 列
    let got = cols("wrap", right, far, "x=\"23.2\" y=\"8\" width=\"1.9\" height=\"10\"");
    assert_eq!(got, [(23, 24), (24, 24), (25, 24)]);
}

/// 確かめに通す文書：データの組のすべて（64 × 40）。
fn data_docs() -> Vec<String> {
    let groups = [
        data::VALUE,
        data::QUANT,
        data::EDGE,
        data::SYNTAX,
        data::SPACE,
        data::CHAIN,
        data::UNITS,
        data::LOCAL,
        data::FLAT,
        data::KNOWN,
    ];
    groups.iter().flat_map(|g| g.iter()).map(|c| doc64(c.2, &expand(c.1))).collect()
}

/// 確かめに使う filter の要素の並びと、その id。
const IDS: [&str; 18] = ["a", "b", "w", "d", "n", "q", "h", "l", "s", "t", "i", "v", "p", "e", "u", "o", "k", "z"];

fn defs() -> String {
    let k25: String = (0..25).map(|i| format!("{} ", f64::from((i * 7) % 11 - 3) * 0.125)).collect();
    let k36: String = (0..36).map(|i| format!("{} ", f64::from((i * 5) % 13 - 4) * 0.25)).collect();
    let k256 = vec!["0.004"; 256].join(" ");
    [
        big("a", SRGB, &cv("3", KA, "")),
        big("b", "", &cv("5", k25.trim_end(), "divisor=\"3\" bias=\"0.05\"")),
        // 端数の部分領域の wrap・preserveAlpha の duplicate・target を端に置いた none
        big("w", SRGB, &cv("3", KA, "edgeMode=\"wrap\" x=\"40.5\" y=\"24.25\" width=\"30\" height=\"22.5\"")),
        big("d", "", &cv("3", KA, "edgeMode=\"duplicate\" preserveAlpha=\"true\" x=\"36.4\" y=\"20.6\" width=\"40.2\" height=\"30.1\"")),
        big("n", SRGB, &cv("4 3", "0.5 -0.25 0.125 1 0.75 -0.5 0.25 0 -0.125 0.375 0.0625 0.3", "edgeMode=\"none\" targetX=\"0\" targetY=\"2\"")),
        // 量子化する大きな核・面積いっぱいの核（狭い部分領域）
        big("q", "", &cv("6", k36.trim_end(), "edgeMode=\"none\"")),
        big("h", SRGB, &cv("16", &k256, "x=\"44\" y=\"26\" width=\"24\" height=\"16\"")),
        // ぼかし・色の段・ずらし・タイル・feImage との前後
        big("l", "", &format!("<feGaussianBlur stdDeviation=\"1.5\"/>{}<feColorMatrix type=\"hueRotate\" values=\"90\"/>", cv("3", KA, ""))),
        big("s", SRGB, &format!("{}<feGaussianBlur stdDeviation=\"2 0\"/><feOffset dx=\"3.4\" dy=\"-2.6\"/>", cv("3", KA, "edgeMode=\"none\""))),
        big("t", SRGB, &format!("<feOffset x=\"30\" y=\"18\" width=\"20\" height=\"14\"/><feTile/>{}", cv("3", KA, "edgeMode=\"wrap\""))),
        big(
            "i",
            SRGB,
            &format!(
                "<feImage href=\"#t\" x=\"8\" y=\"6\" result=\"i\"/>{}<feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>",
                cv("3 2", "1 2 3 4 5 6", "in=\"i\" edgeMode=\"none\"")
            ),
        ),
        // 核を作れない値（透明）・正の bias（透明の所も塗る）
        big("v", SRGB, &cv("3", "0 0 0 0 3e38 0 0 0 0", "")),
        big("p", SRGB, &cv("3", KA, "edgeMode=\"none\" bias=\"0.2\" x=\"20\" y=\"10\" width=\"70\" height=\"50\"")),
        // 既定の領域・objectBoundingBox の単位
        format!("<filter id=\"e\">{}</filter>", cv("3", KA, "edgeMode=\"wrap\"")),
        format!(
            "<filter id=\"u\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\" primitiveUnits=\"objectBoundingBox\">{}</filter>",
            cv("3", KA, "x=\"0.1\" y=\"0.1\" width=\"0.7\" height=\"0.7\"")
        ),
        // 輪郭（α に核を当てて色を付け、元を重ねる）・核の連ね（端のモードを替える）
        big(
            "o",
            SRGB,
            &format!(
                "{}<feFlood flood-color=\"#102030\"/><feComposite in2=\"m\" operator=\"in\"/><feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>",
                cv("3", "1 1 1 1 1 1 1 1 1", "in=\"SourceAlpha\" edgeMode=\"none\" divisor=\"1\" result=\"m\"")
            ),
        ),
        big("k", "", &[cv("3", KA, "edgeMode=\"wrap\""), cv("3 1", "0.25 0.5 0.25", "edgeMode=\"none\""), cv("1 3", "-1 3 -1", "preserveAlpha=\"true\"")].concat()),
        // 空の端の矩形（透明）のあとに続く連鎖
        big("z", SRGB, &format!("{}<feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>", cv("3", KA, "x=\"40.2\" y=\"20\" width=\"1.5\" height=\"30\""))),
    ]
    .concat()
}

/// 確かめに通す文書：120 × 80 の中身（グラデーション・半透明の円・線）に、群の変形 `t` の下で filter を 1 つずつ掛けた形。
fn framed(t: &str) -> Vec<String> {
    let defs = defs();
    IDS.iter().map(|id| doc(t, &defs, &format!("filter=\"url(#{id})\""))).collect()
}

/// 確かめに通す文書：filter の並び・拡大と反転・入れ子・pattern と marker と mask の中身。
fn mixed() -> Vec<String> {
    let defs = defs();
    vec![
        // 並び：続く url の filter・前後と間の CSS の関数・同じ型紙のくり返し
        doc("", &defs, "style=\"filter: url(#a) url(#w) blur(1px) url(#o)\""),
        doc("rotate(-9 60 40)", &defs, "style=\"filter: invert(.3) url(#a) url(#a) url(#n) opacity(.7)\""),
        doc(
            "matrix(1.1 .2 -.3 .9 8 4)",
            &defs,
            "style=\"filter: drop-shadow(2px 2px 1px #036) url(#d) saturate(2) url(#k)\"",
        ),
        // 拡大・縮小・反転の下
        doc("translate(-30 -20) scale(1.7)", &defs, "filter=\"url(#w)\""),
        doc("scale(.37)", &defs, "filter=\"url(#b)\""),
        doc("matrix(-1 0 0 1 120 0)", &defs, "filter=\"url(#s)\""),
        doc("scale(3 .5)", &defs, "filter=\"url(#n)\""),
        // 入れ子：feConvolveMatrix の群の中の feConvolveMatrix の要素
        doc("", &defs, "filter=\"url(#k)\"").replace("<circle", "<circle filter=\"url(#o) url(#a)\""),
        // pattern・marker・mask・clip-path の中身と、mask と clip-path のある要素
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs><rect id=\"t\" x=\"2\" y=\"2\" width=\"14\" height=\"10\" fill=\"#c33\"/>{defs}\
             <pattern id=\"pt\" x=\"3\" y=\"5\" width=\"40\" height=\"30\" patternUnits=\"userSpaceOnUse\"><rect x=\"8\" y=\"8\" width=\"20\" height=\"12\" fill=\"#fc0\" filter=\"url(#a)\"/></pattern>\
             <marker id=\"mk\" markerWidth=\"30\" markerHeight=\"30\" refX=\"15\" refY=\"15\" markerUnits=\"userSpaceOnUse\" orient=\"auto\"><circle cx=\"15\" cy=\"15\" r=\"7\" fill=\"#fc0\" filter=\"url(#o)\"/></marker>\
             <clipPath id=\"ck\"><circle cx=\"60\" cy=\"40\" r=\"36\"/></clipPath>\
             <mask id=\"m\"><rect x=\"10\" y=\"10\" width=\"90\" height=\"50\" fill=\"#fff\" filter=\"url(#n)\"/></mask></defs>\
             <rect width=\"120\" height=\"50\" fill=\"url(#pt)\"/><path d=\"M10 65 L60 60 L110 70\" fill=\"none\" stroke=\"#333\" marker-mid=\"url(#mk)\" marker-end=\"url(#mk)\"/>\
             <rect x=\"30\" y=\"20\" width=\"50\" height=\"40\" fill=\"#06c\" clip-path=\"url(#ck)\" mask=\"url(#m)\" filter=\"url(#b) url(#o)\"/></svg>"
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

/// 範囲の見積もり自身の払い（見積もりの段の手間）は、feConvolveMatrix の文書でも見積もりが `estimate_work` と比べる上限
/// （`region_self`）の内。
#[test]
fn convolution_region_estimates_fit_their_own_bound() {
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

/// 核の表（計画の `fkernels`）：見積もりは feConvolveMatrix ごとに面積 + 2、実際は作れた核だけ（作れない値・透明に描く形は
/// 表に足さない）。feConvolveMatrix のない文書は表を持たず、見積もりも 0。
#[test]
fn kernel_tables_fit_their_estimate() {
    let sizes = |src: &str| {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (_, _, tot) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
        let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
        (tot.fkernels, plan.fkernels.as_slice().len() as u64)
    };
    let one = |m: &str| sizes(&doc("", &big("f", SRGB, m), "filter=\"url(#f)\""));
    assert_eq!(one(&cv("3", KA, "")), (11, 11));
    assert_eq!(one(&cv("3 2", "1 2 3 4 5 6", "")), (8, 8));
    assert_eq!(one(&[cv("3", KA, ""), cv("3 2", "1 2 3 4 5 6", "")].concat()), (19, 19));
    assert_eq!(one(&cv("16", &vec!["0.004"; 256].join(" "), "")), (258, 258));
    // 作れない核は表に足さない（見積もりは面積の分を持つ）。透明に描く形（核の数が違う）は見積もりにも入らない
    assert_eq!(one(&cv("3", "0 0 0 0 3e38 0 0 0 0", "")), (11, 0));
    assert_eq!(one(&cv("3", "1 2 3", "")), (0, 0));
    assert_eq!(one("<feOffset dx=\"2\"/>"), (0, 0));
    // 同じ型紙を 2 度使えば 2 つ分
    let twice = doc("", &big("f", SRGB, &cv("3", KA, "")), "style=\"filter: url(#f) url(#f)\"");
    assert_eq!(sizes(&twice), (22, 22));
    for src in docs() {
        let (est, real) = sizes(&src);
        assert!(real <= est, "{real} > {est}：{src}");
    }
}

/// 描く手間は核の面積に比例する：同じ要る範囲なら、9 × 9 の核の filter の層の手間の見積もりは 3 × 3 の核の 4 倍を超え、
/// preserveAlpha はさらに重い（入りの画素ごとに割り算）。
#[test]
fn convolution_work_grows_with_the_kernel_area() {
    let est = |order: &str, n: usize, more: &str| {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"200\"><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"200\" height=\"200\" {SRGB}>{}</filter>\
             <rect width=\"200\" height=\"200\" fill=\"#2060a0\" filter=\"url(#f)\"/></svg>",
            cv(order, &vec!["0.01"; n].join(" "), more)
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (_, _, tot) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
        // filter の層の描く手間（中身の走査は `render_work` の側）
        tot.layer_work
    };
    let (small, large, keep) = (est("3", 9, ""), est("9", 81, ""), est("9", 81, "preserveAlpha=\"true\""));
    assert!(large > small.saturating_mul(4), "3 × 3：{small}、9 × 9：{large}");
    assert!(large < small.saturating_mul(12), "3 × 3：{small}、9 × 9：{large}");
    assert!(keep > large, "{large} {keep}");
}
