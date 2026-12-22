//! feTurbulence（M4 の単位 E2e。ADR-216）を、読む → 木 → 計画 → 描く の全体で確かめる：Chrome 159 の出力との照らし、仕様の式を
//! そのまま f64 で書いた参照との照らし、属性の文法（既定に戻る値・透明にする値）、描く段までの確かめ（`fuzzing::render_ops`：
//! 形の約束・見積もり ≥ 実際・範囲の一致）、格子の表と手間の見積もり。

use super::filter_image::{check, doc64, draw};
use super::*;

mod data;

/// feTurbulence は Chrome と同じ（ADR-216）：値・種の端・大きな周波数・点の写し・つなぎ目・層の原点・丸めの順は、sRGB の filter の
/// 格子でどれも画素まで同じ。色の空間とつなぎは feTurbulence に固有でない ±1（linearRGB の 8 ビットの変換・ぼかし）まで、局所の面（回転・斜め）は
/// 最後の写しの双線形の差（sRGB で最大 8、linearRGB で ±1）まで。
#[test]
fn turbulence_matches_chrome() {
    let exact = [data::VALUE, data::SEED, data::BIG, data::POINT, data::STITCH, data::ORIGIN, data::ROUND];
    for cases in exact.iter().chain(&[data::CHAIN, data::LOCAL]) {
        let bad = check(cases);
        assert!(bad.is_empty(), "{bad:#?}");
    }
    let n: usize = exact.iter().map(|g| g.len()).sum();
    assert_eq!(n, 93);
    for c in exact.iter().flat_map(|g| g.iter()) {
        assert_eq!(c.4, 0, "{}", c.0);
    }
    for c in data::CHAIN {
        // 既定の linearRGB と、書いた色の空間の混ざるもの・ぼかしだけが ±1（linearRGB のぼかしは 2）
        let most = match c.0 {
            "l-blur" => 2,
            n if n.starts_with("l-") || n == "blur" || n == "mix-ls" => 1,
            _ => 0,
        };
        assert!(c.4 <= most, "{}：許す差 {}", c.0, c.4);
    }
    for c in data::LOCAL {
        let most = if c.0.ends_with("-l") { 1 } else { 8 };
        assert!(c.4 <= most, "{}：許す差 {}", c.0, c.4);
    }
}

/// 仕様（SVG 1.1 §15.24）の式をそのまま f64 で書いた雑音：種の漸化式（余りの分け方も仕様のまま）・格子・勾配・補間。
struct Spec {
    sel: Vec<usize>,
    grad: Vec<[[f64; 2]; 256]>,
}

impl Spec {
    fn new(seed: i64) -> Spec {
        const M: i64 = 2_147_483_647;
        let mut s = if seed <= 0 { -(seed % (M - 1)) + 1 } else { seed.min(M - 1) };
        let mut next = || {
            let r = 16807 * (s % 127_773) - 2836 * (s / 127_773);
            s = if r <= 0 { r + M } else { r };
            s
        };
        let mut grad = vec![[[0.0; 2]; 256]; 4];
        for g in grad.iter_mut().flat_map(|c| c.iter_mut()) {
            let mut v = || (next() % 512 - 256) as f64 / 256.0;
            let (x, y) = (v(), v());
            let l = crate::math::hypot(x, y);
            *g = if l > 0.0 { [x / l, y / l] } else { [0.0; 2] };
        }
        let mut sel: Vec<usize> = (0..256).collect();
        for i in (1..256).rev() {
            let j = (next() % 256) as usize;
            sel.swap(i, j);
        }
        Spec { sel, grad }
    }

    fn noise(&self, ch: usize, x: f64, y: f64) -> f64 {
        let (fx, fy) = (x.floor(), y.floor());
        let (bx, by) = (fx as i64, fy as i64);
        let (rx, ry) = (x - fx, y - fy);
        let at = |dx: i64, dy: i64| {
            let i = self.sel[((bx + dx) & 255) as usize];
            let g = self.grad[ch][self.sel[(i + ((by + dy) & 255) as usize) & 255]];
            (rx - dx as f64) * g[0] + (ry - dy as f64) * g[1]
        };
        let s = |t: f64| t * t * (3.0 - 2.0 * t);
        let mix = |t: f64, a: f64, b: f64| a + t * (b - a);
        mix(s(ry), mix(s(rx), at(0, 0), at(1, 0)), mix(s(rx), at(0, 1), at(1, 1)))
    }

    /// 点 (x, y) の乗算済みの色（0〜255 の実数）。
    fn color(&self, fractal: bool, f: [f64; 2], oct: u32, x: f64, y: f64) -> [f64; 4] {
        let mut v = [0.0; 4];
        for (ch, v) in v.iter_mut().enumerate() {
            let (mut k, mut sum) = (1.0, 0.0);
            for _ in 0..oct {
                let n = self.noise(ch, x * f[0] * k, y * f[1] * k);
                sum += if fractal { n } else { n.abs() } / k;
                k *= 2.0;
            }
            *v = crate::math::clamp(if fractal { (sum + 1.0) / 2.0 } else { sum }, 0.0, 1.0);
        }
        [v[0] * v[3] * 255.0, v[1] * v[3] * 255.0, v[2] * v[3] * 255.0, v[3] * 255.0]
    }
}

/// 仕様の式と照らす形：baseFrequency の字・fractalNoise か・周波数・オクターブ・種・x の倍率（y は絶対値）・ずらし x・y。
type Case = (&'static str, bool, [f64; 2], u32, i64, f64, f64, f64);

/// 格子の上の sRGB の feTurbulence は、仕様の式（点は画素の中心をユーザー単位に戻して 0.5 を足したもの）を f64 で求めた値の
/// 8 ビットの丸めと ±1 まで（f32 の計算と勾配の 16 ビットの量子化で、丸めの境の画素だけが動く：0.51 を超えて外れない）。
#[test]
fn turbulence_is_the_specified_noise() {
    let cases: [Case; 7] = [
        ("0.05 0.08", true, [0.05, 0.08], 3, 3, 1.0, 0.0, 0.0),
        ("0.05 0.08", false, [0.05, 0.08], 3, 0, 1.0, 0.0, 0.0),
        ("0.31", false, [0.31, 0.31], 9, -7, 1.0, 0.0, 0.0),
        ("0.9 0.4", true, [0.9, 0.4], 2, 2_147_483_520, 2.0, 0.0, 0.0),
        ("0.013", true, [0.013, 0.013], 5, 12, 0.5, -700.0, 3.5),
        ("0.21", false, [0.21, 0.21], 1, -2_147_483_520, -1.0, 64.0, 7.25),
        ("0 0.1", true, [0.0, 0.1], 4, 99, 1.0, 0.0, 0.0),
    ];
    for (text, fractal, f, oct, seed, scale, tx, ty) in cases {
        let ty_name = if fractal { "fractalNoise" } else { "turbulence" };
        let src = doc64(
            "",
            &format!(
                "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-3000\" y=\"-3000\" width=\"6000\" height=\"6000\" {SRGB}>\
                 <feTurbulence type=\"{ty_name}\" baseFrequency=\"{text}\" numOctaves=\"{oct}\" seed=\"{seed}\"/></filter>\
                 <g transform=\"translate({tx} {ty}) scale({scale} {})\"><rect width=\"1\" height=\"1\" filter=\"url(#f)\"/></g>",
                scale.abs()
            ),
        );
        let (px, w, h) = draw(&src);
        let spec = Spec::new(seed);
        let (mut worst, mut moved) = (0.0f64, 0);
        for y in 0..h {
            for x in 0..w {
                let ux = (f64::from(x) + 0.5 - tx) / scale + 0.5;
                let uy = (f64::from(y) + 0.5 - ty) / scale.abs() + 0.5;
                let want = spec.color(fractal, f, oct, ux, uy);
                let at = ((y * w + x) * 4) as usize;
                for (g, e) in px[at..at + 4].iter().zip(want) {
                    worst = crate::math::max(worst, (f64::from(*g) - e).abs());
                    moved += u32::from((f64::from(*g) - e).abs() > 0.5);
                }
            }
        }
        assert!(worst <= 0.51, "{text} {ty_name}：{worst}");
        assert!(moved < w * h * 4 / 100, "{text} {ty_name}：{moved}");
    }
}

const SRGB: &str = "color-interpolation-filters=\"sRGB\"";

/// 64 × 40 の全面の feTurbulence（属性 `attrs`）の絵。
fn full(attrs: &str) -> Vec<u8> {
    let f = format!(
        "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\" {SRGB}><feTurbulence {attrs}/></filter>\
         <rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"
    );
    draw(&doc64("", &f)).0
}

/// 属性の文法（Chrome 159 で 77 の書き方を照らした決まり。ADR-216 (1)）：
/// - baseFrequency は 1〜2 個の数。書かない・読めない・3 個・片方でも負は 0 0（fractalNoise は灰、turbulence は透明）
/// - numOctaves は整数。読めない・i32 の外は 1、10 以上は 9 と同じ、負は透明、0 は雑音なし
/// - seed は数。0 の向きに切り捨て、±2147483520 で頭打ち、読めなければ 0。type・stitchTiles はちょうどの言葉だけ
#[test]
fn attributes_follow_the_grammar() {
    let same = |a: &str, b: &str| assert_eq!(full(a), full(b), "{a} ／ {b}");
    let differ = |a: &str, b: &str| assert_ne!(full(a), full(b), "{a} ／ {b}");
    let gray = |a: &str| {
        let px = full(a);
        assert!(px.chunks(4).all(|p| p == [64, 64, 64, 128]), "{a}：灰でない（{:?}）", &px[..4]);
    };
    let clear = |a: &str| assert!(full(a).iter().all(|&v| v == 0), "{a}：透明でない");
    let f = |v: &str| format!("type=\"fractalNoise\" numOctaves=\"2\" seed=\"3\" baseFrequency=\"{v}\"");
    let t = |v: &str| format!("numOctaves=\"2\" seed=\"3\" baseFrequency=\"{v}\"");
    for v in ["0.11 0.11", "0.11,", " 0.11 ", "+0.11", ".11e0", "0.11 , 0.11", "11e-2"] {
        same(&f(v), &f("0.11"));
    }
    differ(&f("0.11 0.07"), &f("0.11"));
    for v in [
        "0",
        "0 0",
        "",
        "abc",
        "0.11 abc",
        "0.11 0.07 0.05",
        "11%",
        "0.11px",
        "-0.11",
        "-0.11 0.11",
        "0.11 -0.11",
        "1e39",
        "1e39 0.11",
        "0.11 0.07,,",
        "-0",
    ] {
        gray(&f(v));
        clear(&t(v));
    }
    gray("type=\"fractalNoise\"");
    clear("");
    let o = |ty: &str, v: &str| format!("type=\"{ty}\" baseFrequency=\"0.11\" seed=\"3\" numOctaves=\"{v}\"");
    let (fr, tu) = ("fractalNoise", "turbulence");
    for ty in [fr, tu] {
        same(&o(ty, "1"), &format!("type=\"{ty}\" baseFrequency=\"0.11\" seed=\"3\""));
        for v in [
            "abc",
            "",
            "2.5",
            "3.0",
            "3e0",
            "3px",
            "2147483648",
            "4294967296",
            "4e9",
            "4000000000",
            "-4000000000",
            "3 3",
        ] {
            same(&o(ty, v), &o(ty, "1"));
        }
        for v in [" 3 ", "+3", "03"] {
            same(&o(ty, v), &o(ty, "3"));
        }
        for v in ["10", "255", "256", "1000", "2147483647"] {
            same(&o(ty, v), &o(ty, "9"));
        }
        differ(&o(ty, "8"), &o(ty, "9"));
        for v in ["-1", "-5", "-2147483648"] {
            clear(&o(ty, v));
        }
    }
    gray(&o(fr, "0"));
    clear(&o(tu, "0"));
    // オクターブ 0 の灰は周波数に依らない（点のあふれる周波数でも）
    for v in ["1e38", "3e38 0.1"] {
        gray(&format!("type=\"fractalNoise\" numOctaves=\"0\" baseFrequency=\"{v}\""));
    }
    let s = |v: &str| format!("type=\"fractalNoise\" baseFrequency=\"0.31 0.17\" numOctaves=\"2\" seed=\"{v}\"");
    for (v, w) in [
        ("3.9", "3"),
        ("+3", "3"),
        (" 3 ", "3"),
        ("3,", "3"),
        ("0.9999", "0"),
        ("-0.9", "0"),
        ("-1.5", "-1"),
        ("", "0"),
        ("abc", "0"),
        ("3px", "0"),
        ("1e39", "0"),
        ("3 4", "0"),
        // 種 0 と −0 は 1 と同じ（仕様の −(s % m) + 1）
        ("0", "1"),
        ("2147483647", "2147483520"),
        ("1e30", "2147483520"),
        ("-1e30", "-2147483520"),
        // f32 で読む
        ("16777217", "16777216"),
        ("123456789", "123456784"),
    ] {
        same(&s(v), &s(w));
    }
    for (v, w) in [("3", "4"), ("0", "-1"), ("2147483520", "2147483392"), ("-1e30", "1e30")] {
        differ(&s(v), &s(w));
    }
    let y = |v: &str| format!("baseFrequency=\"0.11\" numOctaves=\"2\" {v}");
    for v in [
        "type=\"fractalnoise\"",
        "type=\" fractalNoise\"",
        "type=\"\"",
        "type=\"abc\"",
        "type=\"turbulence\"",
        "stitchTiles=\"Stitch\"",
        "stitchTiles=\" stitch\"",
        "stitchTiles=\"\"",
        "stitchTiles=\"noStitch\"",
    ] {
        same(&y(v), &y(""));
    }
    differ(&y("type=\"fractalNoise\""), &y(""));
    differ(&y("stitchTiles=\"stitch\""), &y(""));
}

/// つなぎ目のあるタイルは継ぎ目なく続く：タイルの左の外の 1 列は右端の列と、上の外の 1 行は下端の行と同じ点の雑音になる。
/// ここでは、タイルの幅 32・高さ 16 の feTurbulence を feTile で並べたとき、継ぎ目の隣り合う画素の差が、タイルの中の隣り合う画素の
/// 差の最大を超えない（つながない形では超える）。
#[test]
fn stitched_tiles_join() {
    let tile = |st: &str| {
        let f = format!(
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"40\" {SRGB}>\
             <feTurbulence type=\"fractalNoise\" baseFrequency=\"0.07 0.09\" numOctaves=\"1\" seed=\"5\" stitchTiles=\"{st}\" x=\"0\" y=\"0\" width=\"32\" height=\"16\"/><feTile/></filter>\
             <rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>"
        );
        let (px, w, _) = draw(&doc64("", &f));
        let a = |x: u32, y: u32| i32::from(px[((y * w + x) * 4 + 3) as usize]);
        // 継ぎ目の列（31 と 32）・行（15 と 16）の差の最大と、中の差の最大
        let (mut seam, mut inner) = (0, 0);
        for y in 0..32 {
            for x in 0..63 {
                let d = (a(x, y) - a(x + 1, y)).abs();
                if x == 31 {
                    seam = seam.max(d)
                } else {
                    inner = inner.max(d)
                }
                if y < 31 {
                    let d = (a(x, y) - a(x, y + 1)).abs();
                    if y == 15 { seam = seam.max(d) } else { inner = inner.max(d) }
                }
            }
        }
        (seam, inner)
    };
    let (seam, inner) = tile("stitch");
    assert!(seam <= inner, "継ぎ目 {seam}・中 {inner}");
    let (seam, inner) = tile("noStitch");
    assert!(seam > inner * 2, "継ぎ目 {seam}・中 {inner}");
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

/// feTurbulence の要素。
fn tb(ty: &str, f: &str, oct: u32, more: &str) -> String {
    format!("<feTurbulence type=\"{ty}\" baseFrequency=\"{f}\" numOctaves=\"{oct}\" {more}/>")
}

const FR: &str = "fractalNoise";
const TU: &str = "turbulence";

/// 確かめに通す文書：データの組のすべて（64 × 40）。
fn data_docs() -> Vec<String> {
    let groups = [
        data::VALUE,
        data::SEED,
        data::BIG,
        data::POINT,
        data::STITCH,
        data::ORIGIN,
        data::ROUND,
        data::CHAIN,
        data::LOCAL,
    ];
    groups.iter().flat_map(|g| g.iter()).map(|c| doc64(c.2, c.1)).collect()
}

/// 確かめに使う filter の要素の並びと、その id。
const IDS: [&str; 15] = ["a", "b", "s", "n", "d", "l", "t", "i", "v", "z", "e", "u", "o", "k", "m"];

fn defs() -> String {
    let stitch = "stitchTiles=\"stitch\"";
    [
        big("a", SRGB, &tb(FR, "0.05 0.08", 3, "seed=\"3\"")),
        big("b", "", &tb(TU, "0.31", 9, "")),
        // 端数の部分領域のつなぎ目と feTile・部分領域の中だけの雑音
        big("s", SRGB, &format!("{}<feTile/>", tb(FR, "0.07", 2, &format!("{stitch} x=\"40.5\" y=\"24.25\" width=\"30\" height=\"22.5\"")))),
        big("n", "", &tb(TU, "0.1 0.02", 2, "x=\"36.4\" y=\"20.6\" width=\"3.2\" height=\"30.1\"")),
        // 雑音のない灰・透明（オクターブ 0・負、周波数 0）
        big("d", SRGB, &format!("{}<feComposite in2=\"SourceGraphic\" operator=\"xor\"/>", tb(FR, "0.3", 0, ""))),
        // ぼかし・色の段・ずらし・feImage との前後
        big("l", "", &format!("{}<feGaussianBlur stdDeviation=\"2 0\"/><feColorMatrix type=\"hueRotate\" values=\"90\"/><feOffset dx=\"3.4\" dy=\"-2.6\"/>", tb(TU, "0.06", 4, ""))),
        big("t", SRGB, &format!("{}<feColorMatrix values=\"0 0 0 9 -4 0 0 0 9 -4 0 0 0 9 -4 0 0 0 0 1\"/><feComposite in2=\"SourceGraphic\" operator=\"in\"/>", tb(TU, "0.05", 2, ""))),
        big("i", SRGB, &format!("<feImage href=\"#t0\" x=\"8\" y=\"6\" result=\"i\"/>{}<feMerge><feMergeNode in=\"i\"/><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>", tb(FR, "0.2", 1, "x=\"30\" y=\"18\" width=\"20\" height=\"14\""))),
        // 点のあふれる周波数（透明）・空の部分領域
        big("v", SRGB, &format!("{}<feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>", tb(TU, "3e38 1e36", 9, ""))),
        big("z", SRGB, &format!("{}<feBlend in2=\"SourceGraphic\"/>", tb(FR, "0.1", 2, "width=\"0\""))),
        // 既定の領域・objectBoundingBox の単位
        format!("<filter id=\"e\">{}</filter>", tb(FR, "0.04", 3, stitch)),
        format!(
            "<filter id=\"u\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\" primitiveUnits=\"objectBoundingBox\">{}</filter>",
            tb(TU, "0.09", 3, &format!("{stitch} x=\"0.1\" y=\"0.1\" width=\"0.7\" height=\"0.7\""))
        ),
        // 2 つの雑音を重ね、形態と畳み込みに渡す・読まれない雑音
        big("o", SRGB, &format!("{}{}{}<feBlend in=\"p\" in2=\"q\" mode=\"screen\"/>", tb(FR, "0.05", 2, "result=\"p\""), tb(TU, "0.4", 1, "seed=\"9\""), tb(TU, "0.12", 3, "seed=\"-4\" result=\"q\""))),
        big("k", "", &format!("{}<feMorphology radius=\"2 1\"/><feConvolveMatrix kernelMatrix=\"0 1 0 1 -3 1 0 1 0\"/>", tb(FR, "0.15", 2, "color-interpolation-filters=\"sRGB\""))),
        big("m", "", &format!("{}<feDropShadow dx=\"2\" dy=\"1\" stdDeviation=\"1\"/>", tb(TU, "0.07", 2, "x=\"30\" y=\"14\" width=\"50\" height=\"40\""))),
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
        doc("", &defs, "style=\"filter: url(#t) url(#s) blur(1px) url(#o)\""),
        doc("rotate(-9 60 40)", &defs, "style=\"filter: invert(.3) url(#a) url(#a) url(#n) opacity(.7)\""),
        doc(
            "matrix(1.1 .2 -.3 .9 8 4)",
            &defs,
            "style=\"filter: drop-shadow(2px 2px 1px #036) url(#d) saturate(2) url(#k)\"",
        ),
        doc("translate(-30 -20) scale(1.7)", &defs, "filter=\"url(#s)\""),
        doc("scale(.37)", &defs, "filter=\"url(#b)\""),
        doc("matrix(-1 0 0 1 120 0)", &defs, "filter=\"url(#e)\""),
        doc("scale(3 .5)", &defs, "filter=\"url(#u)\""),
        doc("translate(120 0) rotate(90)", &defs, "filter=\"url(#a)\""),
        doc("", &defs, "filter=\"url(#k)\"").replace("<circle", "<circle filter=\"url(#o) url(#a)\""),
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs><rect id=\"t0\" x=\"2\" y=\"2\" width=\"14\" height=\"10\" fill=\"#c33\"/>{defs}\
             <pattern id=\"pt\" x=\"3\" y=\"5\" width=\"40\" height=\"30\" patternUnits=\"userSpaceOnUse\"><rect x=\"8\" y=\"8\" width=\"20\" height=\"12\" fill=\"#fc0\" filter=\"url(#a)\"/></pattern>\
             <marker id=\"mk\" markerWidth=\"30\" markerHeight=\"30\" refX=\"15\" refY=\"15\" markerUnits=\"userSpaceOnUse\" orient=\"auto\"><circle cx=\"15\" cy=\"15\" r=\"7\" fill=\"#fc0\" filter=\"url(#t)\"/></marker>\
             <clipPath id=\"ck\"><circle cx=\"60\" cy=\"40\" r=\"36\"/></clipPath>\
             <mask id=\"mm\"><rect x=\"10\" y=\"10\" width=\"90\" height=\"50\" fill=\"#fff\" filter=\"url(#b)\"/></mask></defs>\
             <rect width=\"120\" height=\"50\" fill=\"url(#pt)\"/><path d=\"M10 65 L60 60 L110 70\" fill=\"none\" stroke=\"#333\" marker-mid=\"url(#mk)\" marker-end=\"url(#mk)\"/>\
             <rect x=\"30\" y=\"20\" width=\"50\" height=\"40\" fill=\"#06c\" clip-path=\"url(#ck)\" mask=\"url(#mm)\" filter=\"url(#s) url(#o)\"/></svg>"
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

/// 範囲の見積もり自身の払い（見積もりの段の手間）は、feTurbulence の文書でも見積もりが `estimate_work` と比べる上限
/// （`region_self`）の内。
#[test]
fn turbulence_region_estimates_fit_their_own_bound() {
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

/// 見積もりと計画の表の大きさ、層の描く手間。
fn sizes(src: &str) -> (u64, u64, u64) {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let (_, _, tot) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    (tot.fkernels, plan.fkernels.as_slice().len() as u64, tot.layer_work)
}

/// 格子の表（計画の `fkernels`）は feTurbulence 1 つに決まった大きさ（2,314 個）で、雑音のない灰と透明の形は持たない。作れない
/// 値（有限でない写し）は足さない。
#[test]
fn lattice_tables_fit_their_estimate() {
    let one = |m: &str| {
        let (e, r, _) = sizes(&doc("", &big("f", SRGB, m), "filter=\"url(#f)\""));
        (e, r)
    };
    let len = 2314;
    assert_eq!(one(&tb(FR, "0.1", 1, "")), (len, len));
    assert_eq!(one(&tb(TU, "0.1", 9, "stitchTiles=\"stitch\"")), (len, len));
    assert_eq!(one(&[tb(FR, "0.1", 1, ""), tb(TU, "0.1", 2, "")].concat()), (2 * len, 2 * len));
    for (ty, f, oct) in [(FR, "0.1", 0), (FR, "0", 3), (FR, "-1", 3), (TU, "0.1", 0), (TU, "0", 3)] {
        assert_eq!(one(&tb(ty, f, oct, "")), (0, 0), "{ty} {f} {oct}");
    }
    // つなぎ目の周波数の直しがあふれる値は、見積もりだけが表の分を持つ
    assert_eq!(one(&tb(FR, "3e38", 1, "stitchTiles=\"stitch\"")), (len, 0));
    for src in docs() {
        let (est, real, _) = sizes(&src);
        assert!(real <= est, "{real} > {est}：{src}");
    }
}

/// 格子の表を作る手間（1 つ約 1.5 万）は、計画の見積もりに feTurbulence の数だけ入る。
#[test]
fn lattice_work_is_in_the_plan_estimate() {
    let plan_work = |n: usize, oct: u32| {
        let src = doc("", &big("f", SRGB, &tb(FR, "0.1", oct, "").repeat(n)), "filter=\"url(#f)\"");
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap().2.plan_work
    };
    // 勾配 1,024 と並べ替えの 256 歩：オクターブ 0（表を持たない灰）との差で見る
    let lattice = 256 * (4 * crate::cost::TURB_GRAD + crate::cost::OP_STEP);
    for n in [1usize, 5] {
        let more = plan_work(n, 1) - plan_work(n, 0);
        let want = n as u64 * lattice;
        assert!(more >= want && more <= want * 2, "{n} 個：{more} と {want}");
    }
}

/// 描く手間はオクターブの数に比例する（10 以上は 9 と同じ）。
#[test]
fn turbulence_work_grows_with_the_octaves() {
    let est = |oct: u32| {
        sizes(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"200\"><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"200\" height=\"200\" {SRGB}>{}</filter>\
             <rect width=\"200\" height=\"200\" fill=\"#2060a0\" filter=\"url(#f)\"/></svg>",
            tb(TU, "0.1", oct, "")
        ))
        .2
    };
    let (one, three, nine) = (est(1), est(3), est(9));
    let px = 200 * 200;
    assert!(three - one >= 2 * px * crate::cost::TURB_OCTAVE, "{one} {three}");
    assert!(nine - three >= 6 * px * crate::cost::TURB_OCTAVE, "{three} {nine}");
    assert_eq!(est(10), nine);
    assert_eq!(est(1000), nine);
}
