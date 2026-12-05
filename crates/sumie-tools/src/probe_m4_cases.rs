//! `probe --set m4` の試しの中身（[`crate::probe_m4`]）。m4-plan.md §7 の B 群（B1〜B21）を群ごとに並べる。試しの SVG は
//! このリポジトリのために書いたもの。

use crate::probe::{GREEN, Probe, RED, svg};
use crate::probe_m3::{Px, Shot, hex, png_data_url};
use crate::probe_m4::{
    Edge, Im, Light, R, Tf, alpha_of, arithmetic, box3, box3_fixed, clip, color_matrix, color_matrix_lin, convert,
    convert_float, convolve, displace, flood, gauss, hue_m, l2s, lighting, local_scale, local_surface, morph, offset,
    offset_bilinear, over_im, pix, q8, rects, s2l, saturate_m, transfer, transfer8, turbulence, turbulence_at,
};

const BIG: &str = "x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"";
const SRGB: &str = "color-interpolation-filters=\"sRGB\"";
const BLACK: [u8; 3] = [0, 0, 0];

fn col() -> Px {
    hex("#2060a0", 1.0)
}

fn filt(attrs: &str, prims: &str) -> String {
    format!("<filter id=\"f\" {attrs}>{prims}</filter>")
}

/// 100 × 100 の中の rect（30..70）に filter `f` を掛けた本文。
fn on_rect(filter: &str, fill: &str) -> String {
    format!(
        "<defs>{filter}</defs><rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"{fill}\" filter=\"url(#f)\"/>"
    )
}

fn src_rect() -> Im {
    rects(100, 100, &[((30, 30, 70, 70), col())])
}

/// 周りに `pad` 画素の透明の余白をつけて `f` を当て、元の大きさに切り戻す（filter の領域がキャンバスより広いとき）。
fn padded(im: &Im, pad: usize, f: impl Fn(&Im) -> Im) -> Im {
    let (w, h) = (im.w + 2 * pad, im.h + 2 * pad);
    let big = Im::new(w, h).map(|x, y, _| im.get(x as i64 - pad as i64, y as i64 - pad as i64));
    let out = f(&big);
    Im::new(im.w, im.h).map(|x, y, _| out.get((x + pad) as i64, (y + pad) as i64))
}

/// Chrome の照らしで合ったぼかし（filter の領域 −10%・120% の 40 × 40 の rect）。
fn chrome_blur(im: &Im, sx: f64, sy: f64) -> Im {
    padded(im, 10, |b| box3_fixed(b, sx, sy))
}

// ---- B2 ぼかし ----

fn blur_shots() -> Vec<Shot> {
    let g = "B2 ぼかし";
    let mut v = Vec::new();
    for (name, s) in [
        ("blur-s0.3", 0.3),
        ("blur-s0.5", 0.5),
        ("blur-s0.8", 0.8),
        ("blur-s1", 1.0),
        ("blur-s1.5", 1.5),
        ("blur-s1.9", 1.9),
        ("blur-s2", 2.0),
        ("blur-s2.1", 2.1),
        ("blur-s3", 3.0),
        ("blur-s5", 5.0),
        ("blur-s10", 10.0),
        ("blur-s20", 20.0),
    ] {
        let body =
            on_rect(&filt(&format!("{BIG} {SRGB}"), &format!("<feGaussianBlur stdDeviation=\"{s}\"/>")), "#2060a0");
        v.push(
            Shot::new(g, name, "sRGB の中の 40 × 40 の rect のぼかし（σ の境と丸め）", 100, 100, &body)
                .model("箱 3 回（軸ごとに整数の和を 1 度だけ固定小数点で丸める）", pix(chrome_blur(&src_rect(), s, s)))
                .model("箱 3 回（f64）", pix(box3(&src_rect(), s, s, false)))
                .model("箱 3 回（箱ごとに丸め）", pix(box3(&src_rect(), s, s, true)))
                .model("ガウスの核（3σ）", pix(gauss(&src_rect(), s, s)))
                .sample("縁の外 2", 27, 50)
                .sample("縁", 30, 50)
                .sample("縁の内 2", 32, 50)
                .sample("角", 30, 30),
        );
    }
    let body = on_rect(&filt(&format!("{BIG} {SRGB}"), "<feGaussianBlur stdDeviation=\"2 6\"/>"), "#2060a0");
    v.push(
        Shot::new(g, "blur-s2x6", "x と y で違う σ", 100, 100, &body)
            .model("箱 3 回（軸ごとに固定小数点）", pix(chrome_blur(&src_rect(), 2.0, 6.0)))
            .model("箱 3 回（f64）", pix(box3(&src_rect(), 2.0, 6.0, false)))
            .model("ガウスの核（3σ）", pix(gauss(&src_rect(), 2.0, 6.0))),
    );
    // σ の上限：大きな σ を少し小さな σ と比べる（同じ絵なら、その間で切っている）
    for (name, s, r) in [
        ("blur-cap-1e30-vs-500", "1e30", "500"),
        ("blur-cap-600-vs-500", "600", "500"),
        ("blur-cap-300-vs-250", "300", "250"),
        ("blur-cap-150-vs-120", "150", "120"),
    ] {
        let mk = |s: &str| {
            format!(
                "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-2000\" y=\"-2000\" width=\"4000\" height=\"4000\" {SRGB}>\
                 <feGaussianBlur stdDeviation=\"{s}\"/></filter></defs><rect x=\"-200\" y=\"-200\" width=\"300\" height=\"300\" fill=\"#2060a0\" filter=\"url(#f)\"/>"
            )
        };
        v.push(
            Shot::new(g, name, "大きな σ を小さな σ と比べる（Chrome が σ を切るか）", 64, 64, &mk(s))
                .reference(&mk(r)),
        );
    }
    // σ の上限（横 1 列）：左の半平面を x だけぼかす。filter の領域は横に広く縦に狭い
    let row = |s: &str| {
        format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-5000\" y=\"-10\" width=\"10000\" height=\"30\" {SRGB}>\
             <feGaussianBlur stdDeviation=\"{s} 0\"/></filter></defs><rect x=\"-3000\" y=\"-5\" width=\"3800\" height=\"20\" fill=\"#000\" filter=\"url(#f)\"/>"
        )
    };
    for (name, a, b) in [
        ("blur-cap-row-1000-vs-800", "1000", "800"),
        ("blur-cap-row-5000-vs-1000", "5000", "1000"),
        ("blur-cap-row-1000-vs-532", "1000", "532"),
        ("blur-cap-row-1000-vs-500", "1000", "500"),
        ("blur-cap-row-128-vs-130", "128", "130"),
    ] {
        v.push(
            Shot::new(g, name, "横 1 列の大きな σ（Chrome は σ ≈ 532 で頭打ちか）", 1600, 6, &row(a))
                .reference(&row(b))
                .sample("x=800", 800, 3)
                .sample("x=1300", 1300, 3),
        );
    }
    // 大きな σ の式（横 1 列）：固定小数点の式は箱の幅 d ≥ 256 で精度が落ちる。d ≥ 256 は正確な割り算にした形と比べる
    for (name, sig, w, x0, x1) in [
        ("blur-big-row-s135", 135.0, 2000u32, 700i64, 1300i64),
        ("blur-big-row-s135.2", 135.2, 2000, 700, 1300),
        ("blur-big-row-s135.5", 135.5, 2000, 700, 1300),
        ("blur-big-row-s150", 150.0, 2000, 700, 1300),
        ("blur-big-row-s300", 300.0, 2600, 900, 1700),
        ("blur-big-row-s532", 532.0, 3600, 1700, 1900),
        ("blur-big-row-s600", 600.0, 3600, 1700, 1900),
        ("blur-big-row-s800", 800.0, 6000, 2900, 3100),
        ("blur-big-row-s1000", 1000.0, 6000, 2900, 3100),
    ] {
        let body = format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"{w}\" height=\"2\" {SRGB}>\
             <feGaussianBlur stdDeviation=\"{sig} 0\"/></filter></defs><rect x=\"{x0}\" y=\"0\" width=\"{}\" height=\"2\" fill=\"#000\" filter=\"url(#f)\"/>",
            x1 - x0
        );
        let src = flood(w as usize, 2, (x0, 0, x1, 2), [0.0, 0.0, 0.0, 1.0]);
        v.push(
            Shot::new(g, name, "横 1 列の大きな σ（d ≥ 256 は正確な割り算か。σ は 532 で頭打ちか）", w, 2, &body)
                .model(
                    "決めた形（d < 256 は固定小数点、d ≥ 256 は正確な割り算、σ は 532 で頭打ち）",
                    pix(crate::probe_m4::box3_decided(&src, sig, 0.0)),
                )
                .model("固定小数点の式のまま（頭打ちなし）", pix(box3_fixed(&src, sig, 0.0)))
                .model(
                    "d ≥ 256 は正確な割り算・σ は 800 で頭打ち",
                    pix(crate::probe_m4::box3_capped(&src, sig, 0.0, 800.0)),
                )
                .model(
                    "d ≥ 256 は正確な割り算・頭打ちなし",
                    pix(crate::probe_m4::box3_capped(&src, sig, 0.0, f64::MAX)),
                )
                .sample("中", ((x0 + x1) / 2) as u32, 1),
        );
    }
    // objectBoundingBox の σ（箱 40 の 0.05 = 2）
    let obb = on_rect(
        &filt(&format!("{BIG} {SRGB} primitiveUnits=\"objectBoundingBox\""), "<feGaussianBlur stdDeviation=\"0.05\"/>"),
        "#2060a0",
    );
    let user = on_rect(&filt(&format!("{BIG} {SRGB}"), "<feGaussianBlur stdDeviation=\"2\"/>"), "#2060a0");
    v.push(
        Shot::new(g, "blur-obb", "primitiveUnits が objectBoundingBox の σ（0.05 × 40 = 2）", 100, 100, &obb)
            .reference(&user),
    );
    // linearRGB の中のぼかし
    let lin = on_rect(&filt(BIG, "<feGaussianBlur stdDeviation=\"3\"/>"), "#2060a0");
    let s = src_rect();
    v.push(
        Shot::new(g, "blur-lin-s3", "既定（linearRGB）の中のぼかし", 100, 100, &lin)
            .model(
                "浮動小数で linear の 8 ビットの面へ・固定小数点の箱・浮動小数で戻す",
                pix(convert_float(&chrome_blur(&convert_float(&s, s2l), 3.0, 3.0), l2s)),
            )
            .model(
                "linearRGB（8 ビットの表で往復）",
                pix(convert(&q8(&box3(&convert(&s, s2l, true), 3.0, 3.0, false)), l2s, true)),
            )
            .model("linearRGB（f64）", pix(convert(&box3(&convert(&s, s2l, false), 3.0, 3.0, false), l2s, false)))
            .model("sRGB のまま", pix(box3(&s, 3.0, 3.0, false)))
            .sample("縁の外 2", 27, 50)
            .sample("縁", 30, 50),
    );
    // edgeMode（Filter Effects 1 の feGaussianBlur）
    let tight = |e: &str| {
        format!(
            "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" {SRGB}><feGaussianBlur stdDeviation=\"4\" {e}/></filter></defs>\
             <rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"#2060a0\" filter=\"url(#f)\"/>"
        )
    };
    v.push(
        Shot::new(
            g,
            "blur-edgemode-wrap",
            "feGaussianBlur の edgeMode=\"wrap\"（効くか。基準は書かない形）",
            100,
            100,
            &tight("edgeMode=\"wrap\""),
        )
        .reference(&tight("")),
    );
    let neg = |sd: &str| {
        on_rect(&filt(&format!("{BIG} {SRGB}"), &format!("<feGaussianBlur stdDeviation=\"{sd}\"/>")), "#2060a0")
    };
    v.push(
        Shot::new(
            g,
            "blur-neg-axis-vs-0",
            "stdDeviation=\"-1 3\" を \"0 3\" と比べる（負の軸は 0 か）",
            100,
            100,
            &neg("-1 3"),
        )
        .reference(&neg("0 3")),
    );
    v.push(
        Shot::new(
            g,
            "blur-edgemode-dup",
            "feGaussianBlur の edgeMode=\"duplicate\"（基準は書かない形）",
            100,
            100,
            &tight("edgeMode=\"duplicate\""),
        )
        .reference(&tight("")),
    );
    v
}

// ---- B3 linearRGB ----

fn lin_shots() -> Vec<Shot> {
    let g = "B3 linearRGB";
    let mut v = Vec::new();
    // 256 本の灰色の縦の縞（1 画素ずつ）
    let stripes = |a: f64| -> String {
        let mut s = String::new();
        for i in 0..256 {
            s += &format!(
                "<rect x=\"{i}\" y=\"0\" width=\"1\" height=\"8\" fill=\"rgb({i},{i},{i})\" fill-opacity=\"{a}\"/>"
            );
        }
        s
    };
    let src = |a: f64| -> Im {
        let list: Vec<(R, Px)> = (0..256).map(|i| ((i, 0, i + 1, 8), [i as f64, i as f64, i as f64, a])).collect();
        rects(256, 8, &list)
    };
    let ident = [Tf::Id, Tf::Id, Tf::Id, Tf::Id];
    let conv_id = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    let whole: R = (-100, -100, 400, 100);
    for (name, prim, what, kind) in [
        ("lin-stripes-offset0", "<feOffset dx=\"0\" dy=\"0\"/>", "feOffset 0（linearRGB の往復）", 0),
        ("lin-stripes-merge1", "<feMerge><feMergeNode/></feMerge>", "入り 1 つの feMerge（linearRGB の往復）", 0),
        ("lin-stripes-tile", "<feTile/>", "feTile（linearRGB の往復）", 0),
        ("lin-stripes-blur0", "<feGaussianBlur stdDeviation=\"0\"/>", "σ 0 のぼかし（linearRGB の往復）", 0),
        ("lin-stripes-blur-neg", "<feGaussianBlur stdDeviation=\"-1\"/>", "σ −1 のぼかし（linearRGB の往復）", 0),
        ("lin-stripes-morph0", "<feMorphology radius=\"0\"/>", "半径 0 の morphology（linearRGB の往復）", 0),
        ("lin-stripes-blur-bad", "<feGaussianBlur stdDeviation=\"abc\"/>", "壊れた σ のぼかし（linearRGB の往復）", 0),
        ("lin-stripes-offset3", "<feOffset dx=\"3\" dy=\"0\"/>", "整数の feOffset 3（linearRGB の往復）", 5),
        (
            "lin-stripes-offset2.4",
            "<feOffset dx=\"2.4\" dy=\"0\"/>",
            "端数の feOffset 2.4（整数 2 にしたあと linearRGB の往復をするか。後ろの縁の列は別）",
            6,
        ),
        (
            "lin-stripes-matrix",
            "<feColorMatrix type=\"saturate\" values=\"1\"/>",
            "恒等の色の行列（linearRGB の往復）",
            1,
        ),
        (
            "lin-stripes-sat0.5",
            "<feColorMatrix type=\"saturate\" values=\"0.5\"/>",
            "灰を変えない色の行列 saturate 0.5（間で 8 ビットに丸めるか）",
            4,
        ),
        (
            "lin-stripes-transfer",
            "<feComponentTransfer><feFuncR type=\"linear\" slope=\"1\"/></feComponentTransfer>",
            "恒等の転送（linearRGB の往復）",
            2,
        ),
        (
            "lin-stripes-conv",
            "<feConvolveMatrix order=\"3\" kernelMatrix=\"0 0 0 0 1 0 0 0 0\"/>",
            "恒等の feConvolveMatrix（linear の 8 ビットの面を通るか）",
            3,
        ),
    ] {
        for (suffix, a) in [("", 1.0), ("-half", 0.5)] {
            let n: &'static str = Box::leak(format!("{name}{suffix}").into_boxed_str());
            let body = format!(
                "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"256\" height=\"8\">{prim}</filter></defs>\
                 <g filter=\"url(#f)\">{}</g>",
                stripes(a)
            );
            // 5・6 はずらした絵を基にする（整数 3・端数 2.4 を ⌊dx + 0.5⌋ = 2 に）
            let s = match kind {
                5 => offset(&src(a), 3, 0),
                6 => offset(&src(a), 2, 0),
                _ => src(a),
            };
            let chrome = match kind {
                1 => color_matrix_lin(&s, &saturate_m(1.0)),
                4 => color_matrix_lin(&s, &saturate_m(0.5)),
                2 => transfer8(&s, &ident, true),
                3 => convert_float(
                    &convolve(
                        &convert_float(&s, s2l),
                        (3, 3),
                        &conv_id,
                        1.0,
                        0.0,
                        (1, 1),
                        (whole, Edge::Dup),
                        false,
                        false,
                    ),
                    l2s,
                ),
                _ => s.clone(),
            };
            v.push(
                Shot::new(g, n, what, 256, 8, &body)
                    .model(
                        "Chrome の形（色の行列は浮動小数のまま・転送は linear の添字・ほかは linear の 8 ビットの面）",
                        pix(chrome),
                    )
                    .model("変えない", pix(s.clone()))
                    .model("8 ビットの表で往復", pix(convert(&convert(&s, s2l, true), l2s, true)))
                    .model("linear を 8 ビット、戻しは f64", pix(convert(&convert(&s, s2l, true), l2s, false)))
                    .sample("v=10", 10, 4)
                    .sample("v=20", 20, 4)
                    .sample("v=128", 128, 4)
                    .sample("v=250", 250, 4),
            );
        }
    }
    // feFlood の色（linearRGB で満たして戻す）
    let mut floods = String::new();
    let mut list = Vec::new();
    for i in 0..256i64 {
        let (x, y) = ((i % 16) * 4, (i / 16) * 4);
        floods += &format!(
            "<filter id=\"f{i}\" filterUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"4\" height=\"4\"><feFlood flood-color=\"rgb({i},{i},{i})\"/></filter>\
             <rect x=\"{x}\" y=\"{y}\" width=\"4\" height=\"4\" filter=\"url(#f{i})\"/>"
        );
        list.push(((x, y, x + 4, y + 4), [i as f64, i as f64, i as f64, 1.0]));
    }
    let s = rects(64, 64, &list);
    v.push(
        Shot::new(g, "lin-flood-gray", "feFlood の灰色 256 段（linearRGB で満たして戻す）", 64, 64, &floods)
            .model("変えない", pix(s.clone()))
            .model("8 ビットの表で往復", pix(convert(&convert(&s, s2l, true), l2s, true))),
    );
    // auto
    let auto = on_rect(
        &filt(&format!("{BIG} color-interpolation-filters=\"auto\""), "<feGaussianBlur stdDeviation=\"3\"/>"),
        "#2060a0",
    );
    let srgb = on_rect(&filt(&format!("{BIG} {SRGB}"), "<feGaussianBlur stdDeviation=\"3\"/>"), "#2060a0");
    let linear = on_rect(
        &filt(&format!("{BIG} color-interpolation-filters=\"linearRGB\""), "<feGaussianBlur stdDeviation=\"3\"/>"),
        "#2060a0",
    );
    v.push(Shot::new(g, "lin-auto-vs-srgb", "auto を sRGB と比べる", 100, 100, &auto).reference(&srgb));
    v.push(Shot::new(g, "lin-auto-vs-linear", "auto を linearRGB と比べる", 100, 100, &auto).reference(&linear));
    // プリミティブごとの指定（filter の要素でなくプリミティブに書く）
    let per = on_rect(&filt(BIG, &format!("<feGaussianBlur stdDeviation=\"3\" {SRGB}/>")), "#2060a0");
    v.push(
        Shot::new(
            g,
            "lin-per-primitive",
            "プリミティブに書いた sRGB（filter の要素に書いた形と比べる）",
            100,
            100,
            &per,
        )
        .reference(&srgb),
    );
    v.extend(chain_shots(&stripes, &src));
    v
}

/// linearRGB の連鎖：結果をプリミティブごとに sRGB へ戻すか、linear のまま置いて画素を読む所でだけ丸めるか。
fn chain_shots(stripes: &dyn Fn(f64) -> String, src: &dyn Fn(f64) -> Im) -> Vec<Shot> {
    use crate::probe_m4::{ChainModel, ChainOp, chain};
    let g = "B3 linearRGB";
    let mat = |r: f64| -> ChainOp {
        ChainOp::Mat([r, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0])
    };
    let gam = || ChainOp::Tf(Box::new([Tf::Gamma(1.0, 0.5, 0.0), Tf::Id, Tf::Id, Tf::Id]));
    let (l, s) = (true, false);
    type Case = (&'static str, &'static str, Vec<(ChainOp, bool)>);
    let list: Vec<Case> = vec![
        ("lin-chain-mat-blur", "R × 0.5 の行列 → σ 0.3 のぼかし", vec![(mat(0.5), l), (ChainOp::Blur(0.3), l)]),
        ("lin-chain-blur-mat", "σ 0.3 のぼかし → R × 0.5 の行列", vec![(ChainOp::Blur(0.3), l), (mat(0.5), l)]),
        ("lin-chain-mat-mat", "R × 0.5 → R × 1.5 の行列", vec![(mat(0.5), l), (mat(1.5), l)]),
        (
            "lin-chain-mat-off-mat",
            "R × 0.5 → feOffset 0 → R × 1.5",
            vec![(mat(0.5), l), (ChainOp::Off0, l), (mat(1.5), l)],
        ),
        ("lin-chain-tf-mat", "R の gamma 0.5 の転送 → R × 0.5 の行列", vec![(gam(), l), (mat(0.5), l)]),
        ("lin-chain-mat-tf", "R × 0.5 の行列 → R の gamma 0.5 の転送", vec![(mat(0.5), l), (gam(), l)]),
        (
            "lin-chain-mat-merge",
            "R × 0.5 の行列 → それを 2 つ重ねる feMerge",
            vec![(mat(0.5), l), (ChainOp::MergeSelf, l)],
        ),
        (
            "lin-chain-blur-smat-blur",
            "σ 0.3（linearRGB）→ R × 0.5（sRGB）→ σ 0.3（linearRGB）",
            vec![(ChainOp::Blur(0.3), l), (mat(0.5), s), (ChainOp::Blur(0.3), l)],
        ),
        ("srgb-chain-mat-mat", "sRGB の R × 0.5 → R × 1.5 の行列", vec![(mat(0.5), s), (mat(1.5), s)]),
        (
            "lin-chain-4",
            "R × 0.5 → σ 0.3 → R × 1.5 → σ 0.3",
            vec![(mat(0.5), l), (ChainOp::Blur(0.3), l), (mat(1.5), l), (ChainOp::Blur(0.3), l)],
        ),
    ];
    let mut v = Vec::new();
    for (name, what, steps) in list {
        let mut prims = String::new();
        for (k, (op, lin)) in steps.iter().enumerate() {
            let cs = if *lin { "linearRGB" } else { "sRGB" };
            let prev = if k == 0 { "SourceGraphic".to_string() } else { format!("r{}", k - 1) };
            prims += &match op {
                ChainOp::Mat(m) => {
                    let vals: Vec<String> = m.iter().map(|x| format!("{x}")).collect();
                    format!(
                        "<feColorMatrix in=\"{prev}\" type=\"matrix\" values=\"{}\" color-interpolation-filters=\"{cs}\" result=\"r{k}\"/>",
                        vals.join(" ")
                    )
                }
                ChainOp::Tf(_) => format!(
                    "<feComponentTransfer in=\"{prev}\" color-interpolation-filters=\"{cs}\" result=\"r{k}\">\
                     <feFuncR type=\"gamma\" amplitude=\"1\" exponent=\"0.5\" offset=\"0\"/></feComponentTransfer>"
                ),
                ChainOp::Blur(sg) => format!(
                    "<feGaussianBlur in=\"{prev}\" stdDeviation=\"{sg}\" color-interpolation-filters=\"{cs}\" result=\"r{k}\"/>"
                ),
                ChainOp::Off0 => format!(
                    "<feOffset in=\"{prev}\" dx=\"0\" dy=\"0\" color-interpolation-filters=\"{cs}\" result=\"r{k}\"/>"
                ),
                ChainOp::MergeSelf => format!(
                    "<feMerge color-interpolation-filters=\"{cs}\" result=\"r{k}\"><feMergeNode in=\"{prev}\"/><feMergeNode in=\"{prev}\"/></feMerge>"
                ),
            };
        }
        for (suffix, a) in [("", 1.0), ("-half", 0.5)] {
            let n: &'static str = Box::leak(format!("{name}{suffix}").into_boxed_str());
            let body = format!(
                "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"256\" height=\"8\">{prims}</filter></defs>\
                 <g filter=\"url(#f)\">{}</g>",
                stripes(a)
            );
            let im = src(a);
            v.push(
                Shot::new(g, n, what, 256, 8, &body)
                    .model(
                        "遅らせる（色だけのものは浮動小数で重ね、画素を読む所で自分の空間の 8 ビットに置く。merge は 2 つ目を浮動小数で重ねる）",
                        pix(chain(&im, &steps, ChainModel::Delayed { q_blend: false })),
                    )
                    .model(
                        "遅らせる（merge の入力も先に 8 ビット）",
                        pix(chain(&im, &steps, ChainModel::Delayed { q_blend: true })),
                    )
                    .model("プリミティブごとに sRGB の 8 ビットへ戻す", pix(chain(&im, &steps, ChainModel::PerPrimitive)))
                    .model("自分の空間のまま、どの結果も 8 ビット", pix(chain(&im, &steps, ChainModel::Each8))),
            );
        }
    }
    v
}

// ---- B4 領域 ----

/// 端数の矩形を 1 色で満たす候補：外へ丸める・四捨五入・内へ丸める・面積の被覆。
fn region_models(s: Shot, w: usize, h: usize, r: (f64, f64, f64, f64), c: Px) -> Shot {
    let (x0, y0, x1, y1) = r;
    let out = flood(w, h, (x0.floor() as i64, y0.floor() as i64, x1.ceil() as i64, y1.ceil() as i64), c);
    let near = flood(w, h, (x0.round() as i64, y0.round() as i64, x1.round() as i64, y1.round() as i64), c);
    let inn = flood(w, h, (x0.ceil() as i64, y0.ceil() as i64, x1.floor() as i64, y1.floor() as i64), c);
    let cov = Im::new(w, h).map(|x, y, _| {
        let fx = ((x as f64 + 1.0).min(x1) - (x as f64).max(x0)).max(0.0);
        let fy = ((y as f64 + 1.0).min(y1) - (y as f64).max(y0)).max(0.0);
        let k = fx * fy;
        let p = crate::probe_m4::pmc(c);
        [p[0] * k, p[1] * k, p[2] * k, p[3] * k]
    });
    s.model("外へ丸める", pix(out))
        .model("四捨五入", pix(near))
        .model("内へ丸める", pix(inn))
        .model("面積の被覆", pix(cov))
}

fn region_shots() -> Vec<Shot> {
    let g = "B4 領域";
    let green = hex("#008000", 1.0);
    let mut v = Vec::new();
    let body = "<defs><filter id=\"f\"><feFlood flood-color=\"green\"/></filter></defs><rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" filter=\"url(#f)\"/>";
    v.push(region_models(
        Shot::new(g, "reg-default", "既定の領域（−10%・120%）を feFlood で見る", 100, 100, body),
        100,
        100,
        (26.0, 26.0, 74.0, 74.0),
        green,
    ));
    let body = "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"10.3\" y=\"10.7\" width=\"20.4\" height=\"30.2\"><feFlood flood-color=\"green\"/></filter></defs>\
                <rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>";
    v.push(region_models(
        Shot::new(g, "reg-frac", "端数の filter の領域の丸め", 64, 64, body),
        64,
        64,
        (10.3, 10.7, 30.7, 40.9),
        green,
    ));
    let body = "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"64\"><feFlood flood-color=\"green\" x=\"10.3\" y=\"10.7\" width=\"20.4\" height=\"30.2\"/></filter></defs>\
                <rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>";
    v.push(region_models(
        Shot::new(g, "reg-sub-frac", "端数の部分領域の丸め", 64, 64, body),
        64,
        64,
        (10.3, 10.7, 30.7, 40.9),
        green,
    ));
    // 部分領域の x だけを書く：残り（y・width・height）は入力の部分領域の和か、filter の領域か
    let body = "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"64\" color-interpolation-filters=\"sRGB\">\
                <feFlood flood-color=\"green\" x=\"5\" y=\"7\" width=\"10\" height=\"6\" result=\"a\"/><feOffset in=\"a\" dx=\"30\" dy=\"20\" x=\"20\"/></filter></defs>\
                <rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>";
    let s = Shot::new(
        g,
        "reg-sub-partial",
        "部分領域の x だけを書く（残りは入力の部分領域の和か filter の領域か）",
        64,
        64,
        body,
    );
    v.push(
        s.model("残りは入力の部分領域の和（y 7・幅 10・高さ 6）", pix(Im::new(64, 64)))
            .model("残りは filter の領域", pix(flood(64, 64, (35, 27, 45, 33), green))),
    );
    // 既定の部分領域：入力の部分領域の和か、filter の領域か（透明を不透明に写す転送で見る）
    let body = "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"64\" color-interpolation-filters=\"sRGB\">\
                <feFlood flood-color=\"green\" x=\"20\" y=\"20\" width=\"20\" height=\"20\" result=\"a\"/>\
                <feComponentTransfer in=\"a\"><feFuncA type=\"linear\" slope=\"0\" intercept=\"1\"/></feComponentTransfer></filter></defs>\
                <rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>";
    let a = flood(64, 64, (20, 20, 40, 40), green);
    let black_all = Im::new(64, 64).map(|_, _, _| [0.0, 0.0, 0.0, 255.0]);
    let whole = over_im(&black_all, &a);
    v.push(
        Shot::new(g, "reg-sub-default-union", "既定の部分領域（入力の部分領域の和か filter の領域か）", 64, 64, body)
            .model("入力の部分領域の和", pix(clip(&whole, (20, 20, 40, 40))))
            .model("filter の領域", pix(whole)),
    );
    // CSS の関数だけの filter の領域（B13）：大きな領域の SVG と比べる
    let css = "<rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"#2060a0\" style=\"filter: blur(8px)\"/>";
    let svg_big = "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\" color-interpolation-filters=\"sRGB\"><feGaussianBlur stdDeviation=\"8\"/></filter></defs>\
                   <rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"#2060a0\" filter=\"url(#f)\"/>";
    let svg_def = "<defs><filter id=\"f\" color-interpolation-filters=\"sRGB\"><feGaussianBlur stdDeviation=\"8\"/></filter></defs>\
                   <rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"#2060a0\" filter=\"url(#f)\"/>";
    v.push(
        Shot::new(g, "reg-css-vs-big", "CSS の blur(8px) を大きな領域・sRGB の SVG と比べる", 100, 100, css)
            .reference(svg_big),
    );
    v.push(
        Shot::new(g, "reg-css-vs-default", "CSS の blur(8px) を既定の領域・sRGB の SVG と比べる", 100, 100, css)
            .reference(svg_def),
    );
    v
}

// ---- B1 計算面 ----

/// 画像を (cx, cy) のまわりに deg 度回して双線形で写す（画素の中心で標本）。
fn rotate_bilinear(im: &Im, deg: f64, cx: f64, cy: f64) -> Im {
    let (s, c) = deg.to_radians().sin_cos();
    im.map(|x, y, _| {
        let (px, py) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
        // 逆の回転
        let u = c * px + s * py + cx - 0.5;
        let w = -s * px + c * py + cy - 0.5;
        let (u0, w0) = (u.floor(), w.floor());
        let (fu, fw) = (u - u0, w - w0);
        let (u0, w0) = (u0 as i64, w0 as i64);
        let a = im.get(u0, w0);
        let b = im.get(u0 + 1, w0);
        let cc = im.get(u0, w0 + 1);
        let d = im.get(u0 + 1, w0 + 1);
        let mut o = [0.0; 4];
        for k in 0..4 {
            o[k] = (a[k] * (1.0 - fu) + b[k] * fu) * (1.0 - fw) + (cc[k] * (1.0 - fu) + d[k] * fu) * fw;
        }
        o
    })
}

/// 回した矩形を 8 × 8 の標本で塗る。
fn rotated_rect(r: (f64, f64, f64, f64), deg: f64, cx: f64, cy: f64, c: Px) -> Im {
    let (s, co) = deg.to_radians().sin_cos();
    let p = crate::probe_m4::pmc(c);
    q8(&Im::new(100, 100).map(|x, y, _| {
        let mut k = 0.0;
        for j in 0..8 {
            for i in 0..8 {
                let px = x as f64 + (i as f64 + 0.5) / 8.0 - cx;
                let py = y as f64 + (j as f64 + 0.5) / 8.0 - cy;
                let u = co * px + s * py + cx;
                let w = -s * px + co * py + cy;
                if u >= r.0 && u < r.2 && w >= r.1 && w < r.3 {
                    k += 1.0 / 64.0;
                }
            }
        }
        [p[0] * k, p[1] * k, p[2] * k, p[3] * k]
    }))
}

fn surface_shots() -> Vec<Shot> {
    let g = "B1 計算面";
    let mut v = Vec::new();
    let body = format!(
        "<defs><filter id=\"f\" {BIG} {SRGB}><feGaussianBlur stdDeviation=\"2\"/></filter></defs>\
         <g transform=\"scale(2)\"><rect x=\"15\" y=\"15\" width=\"20\" height=\"20\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>"
    );
    v.push(
        Shot::new(g, "surf-scale2", "scale(2) の下の σ 2（描く先で σ 4 か）", 100, 100, &body)
            .model("描く先で σ 4（Chrome のぼかし）", pix(chrome_blur(&src_rect(), 4.0, 4.0)))
            .model("描く先で σ 4（箱 3 回）", pix(box3(&src_rect(), 4.0, 4.0, false)))
            .model("σ 2 で求めて 2 倍に写す", pix(box3(&src_rect(), 2.0, 2.0, false))),
    );
    let body = format!(
        "<defs><filter id=\"f\" {BIG} {SRGB}><feGaussianBlur stdDeviation=\"6 1\"/></filter></defs>\
         <g transform=\"rotate(30 50 50)\"><rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>"
    );
    let local = rotate_bilinear(&box3(&src_rect(), 6.0, 1.0, false), 30.0, 50.0, 50.0);
    let (sn, cs) = 30f64.to_radians().sin_cos();
    let m_rot = [cs, sn, -sn, cs, 50.0 - 50.0 * cs + 50.0 * sn, 50.0 - 50.0 * sn - 50.0 * cs];
    let blurred = chrome_blur(&src_rect(), 6.0, 1.0);
    let local_chrome = local_surface(100, 100, m_rot, local_scale(m_rot), &|i, j| blurred.get(i, j));
    let canvas = box3(&rotated_rect((30.0, 30.0, 70.0, 70.0), 30.0, 50.0, 50.0, col()), 6.0, 1.0, false);
    v.push(
        Shot::new(
            g,
            "surf-rot30-aniso",
            "rotate(30) の下の σ「6 1」（局所の面で求めて写すか、キャンバスの格子か）",
            100,
            100,
            &body,
        )
        .model("局所の面（列の長さ・ユーザーの原点）で Chrome のぼかしを求めて双線形で写す", pix(local_chrome))
        .model("局所の面で求めて双線形で写す", pix(local))
        .model("キャンバスの格子で σ（6, 1）", pix(canvas)),
    );
    let body = format!(
        "<defs><filter id=\"f\" {BIG} {SRGB}><feMorphology operator=\"dilate\" radius=\"4 0\"/></filter></defs>\
         <g transform=\"skewX(20)\"><rect x=\"20\" y=\"30\" width=\"30\" height=\"40\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>"
    );
    v.push(Shot::new(g, "surf-skew-morph", "skewX(20) の下の横だけの dilate（窓の向き）", 100, 100, &body));
    let body = format!(
        "<defs><filter id=\"f\" {BIG} {SRGB}><feGaussianBlur stdDeviation=\"2\"/></filter></defs>\
         <g transform=\"scale(1.5)\"><rect x=\"20\" y=\"20\" width=\"26.6667\" height=\"26.6667\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>"
    );
    v.push(
        Shot::new(g, "surf-scale1.5", "scale(1.5) の下の σ 2（描く先で σ 3 か）", 100, 100, &body)
            .model("描く先で σ 3（Chrome のぼかし）", pix(chrome_blur(&src_rect(), 3.0, 3.0)))
            .model("描く先で σ 3（箱 3 回）", pix(box3(&src_rect(), 3.0, 3.0, false))),
    );
    // 細い線の入った filter の入力（B17）：filter のない絵と比べる
    let lines = "<g stroke=\"#2060a0\" stroke-width=\"0.5\" fill=\"none\"><path d=\"M5 5 L95 60 M5 30 L95 90 M10 95 L90 5\"/><circle cx=\"50\" cy=\"50\" r=\"30\"/></g>";
    let with = format!(
        "<defs><filter id=\"f\" {BIG} {SRGB}><feOffset dx=\"0\" dy=\"0\"/></filter></defs><g filter=\"url(#f)\">{lines}</g>"
    );
    v.push(
        Shot::new(
            g,
            "surf-hairline-input",
            "細い線を filter の入力に描く（filter のない絵と比べる。タイルの格子の原点）",
            100,
            100,
            &with,
        )
        .reference(lines),
    );
    v.extend(xf_shots());
    v.extend(scale_shots());
    v.extend(skew_origin_shots());
    v
}

/// 局所の面（拡大 `sc`、格子の原点は利用者の `org`）で利用者の矩形 `rect` を面積の被覆で塗り、σ（利用者の単位）で
/// Chrome の形にぼかし、区域 `region`（利用者）を局所の格子で外へ丸めて切り、描く先へ双線形で写す。
#[allow(clippy::too_many_arguments)]
fn local_blur(
    w: usize,
    h: usize,
    m: [f64; 6],
    sc: (f64, f64),
    org: (f64, f64),
    rect: (f64, f64, f64, f64),
    c: Px,
    sigma: f64,
    region: (f64, f64, f64, f64),
) -> Im {
    let (sx, sy) = sc;
    let i0 = ((region.0 - org.0) * sx).floor() as i64;
    let i1 = ((region.2 - org.0) * sx).ceil() as i64;
    let j0 = ((region.1 - org.1) * sy).floor() as i64;
    let j1 = ((region.3 - org.1) * sy).ceil() as i64;
    let p = crate::probe_m4::pmc(c);
    let src = q8(&Im::new((i1 - i0) as usize, (j1 - j0) as usize).map(|x, y, _| {
        let (i, j) = ((x as i64 + i0) as f64, (y as i64 + j0) as f64);
        let (ux0, ux1) = (org.0 + i / sx, org.0 + (i + 1.0) / sx);
        let (uy0, uy1) = (org.1 + j / sy, org.1 + (j + 1.0) / sy);
        let fx = (ux1.min(rect.2) - ux0.max(rect.0)).max(0.0) * sx;
        let fy = (uy1.min(rect.3) - uy0.max(rect.1)).max(0.0) * sy;
        p.map(|v| v * fx * fy)
    }));
    let bl = crate::probe_m4::box3_decided(&src, sigma * sx, sigma * sy);
    let m2 = [m[0], m[1], m[2], m[3], m[4] + m[0] * org.0 + m[2] * org.1, m[5] + m[1] * org.0 + m[3] * org.1];
    local_surface(w, h, m2, sc, &|i, j| bl.get(i - i0, j - j0))
}

/// 決めた局所の面の拡大（ADR-198 (4)(a)）：列の長さ。積が行列式の絶対値の 4 倍を超えれば、大きい方を縮めて 4 倍にする。
fn capped_scale(m: [f64; 6]) -> (f64, f64) {
    let (sx, sy) = local_scale(m);
    let det = (m[0] * m[3] - m[1] * m[2]).abs();
    if sx * sy <= 4.0 * det {
        (sx, sy)
    } else if sx >= sy {
        (4.0 * det / sy, sy)
    } else {
        (sx, 4.0 * det / sx)
    }
}

/// 斜めの変形が強いときの局所の面（Chrome が局所の面を縮めるか）と、局所の格子の原点（利用者の原点か区域の角か）。
fn skew_origin_shots() -> Vec<Shot> {
    let g = "B1 計算面";
    let mut v = Vec::new();
    for (name, deg) in [("surf-skew60-blur", 60.0f64), ("surf-skew80-blur", 80.0), ("surf-skew87-blur", 87.0)] {
        let t = deg.to_radians().tan();
        let m = [1.0, 0.0, t, 1.0, 20.0, 20.0];
        let body = format!(
            "<defs><filter id=\"f\" {BIG} {SRGB}><feGaussianBlur stdDeviation=\"2\"/></filter></defs>\
             <g transform=\"translate(20 20) skewX({deg})\"><rect width=\"20\" height=\"4\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>"
        );
        let region = (-20.0, -4.0, 40.0, 8.0);
        let rect = (0.0, 0.0, 20.0, 4.0);
        v.push(
            Shot::new(g, name, "強い skewX の下の σ 2（局所の面の拡大 = 列の長さのまま描くか）", 200, 60, &body)
                .model(
                    "局所の面（拡大 = 列の長さ・格子は利用者の原点）",
                    pix(local_blur(200, 60, m, local_scale(m), (0.0, 0.0), rect, col(), 2.0, region)),
                )
                .model(
                    "決めた形（拡大の積を行列式の絶対値の 4 倍に縛る）",
                    pix(local_blur(200, 60, m, capped_scale(m), (0.0, 0.0), rect, col(), 2.0, region)),
                )
                .model(
                    "局所の面（拡大 = 1・格子は利用者の原点）",
                    pix(local_blur(200, 60, m, (1.0, 1.0), (0.0, 0.0), rect, col(), 2.0, region)),
                ),
        );
    }
    // ほとんど退化した skewX：局所の面の縦の拡大は 57（filter の領域は userSpaceOnUse で狭く）
    {
        let (name, deg, ry0, ry1, rh) = ("surf-skew89-blur", 89.0f64, -2.0, 6.0, 1.0);
        let t = deg.to_radians().tan();
        let m = [1.0, 0.0, t, 1.0, 20.0, 20.0];
        let body = format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-20\" y=\"{ry0}\" width=\"60\" height=\"{}\" {SRGB}><feGaussianBlur stdDeviation=\"2\"/></filter></defs>\
             <g transform=\"translate(20 20) skewX({deg})\"><rect width=\"20\" height=\"{rh}\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>",
            ry1 - ry0
        );
        v.push(
            Shot::new(
                g,
                name,
                "ほとんど退化した skewX の下の σ 2（局所の面が大きくなる所。Chrome が縮めるか）",
                200,
                60,
                &body,
            )
            .model(
                "局所の面（拡大 = 列の長さ・σ は局所の画素で 532 で頭打ち）",
                pix(local_blur(
                    200,
                    60,
                    m,
                    local_scale(m),
                    (0.0, 0.0),
                    (0.0, 0.0, 20.0, rh),
                    col(),
                    2.0,
                    (-20.0, ry0, 40.0, ry1),
                )),
            )
            .model(
                "決めた形（拡大の積を行列式の絶対値の 4 倍に縛る）",
                pix(local_blur(
                    200,
                    60,
                    m,
                    capped_scale(m),
                    (0.0, 0.0),
                    (0.0, 0.0, 20.0, rh),
                    col(),
                    2.0,
                    (-20.0, ry0, 40.0, ry1),
                )),
            )
            .model(
                "局所の面（拡大 = 1）",
                pix(local_blur(
                    200,
                    60,
                    m,
                    (1.0, 1.0),
                    (0.0, 0.0),
                    (0.0, 0.0, 20.0, rh),
                    col(),
                    2.0,
                    (-20.0, ry0, 40.0, ry1),
                )),
            ),
        );
    }
    // 局所の格子の原点：区域の角が端数の位置の filter を rotate(30) の下で
    let (sn, cs) = 30f64.to_radians().sin_cos();
    let m = [cs, sn, -sn, cs, 50.0 - 50.0 * cs + 50.0 * sn, 50.0 - 50.0 * sn - 50.0 * cs];
    let body = format!(
        "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"3.3\" y=\"2.7\" width=\"93\" height=\"94\" {SRGB}>\
         <feGaussianBlur stdDeviation=\"3\"/></filter></defs>\
         <g transform=\"rotate(30 50 50)\"><rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>"
    );
    // feFlood の端数の部分領域を外へ丸める格子（利用者の原点か区域の角か）
    let body_fl = format!(
        "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"3.3\" y=\"2.7\" width=\"93\" height=\"94\" {SRGB}>\
         <feFlood x=\"10.5\" y=\"10.5\" width=\"40\" height=\"40\" flood-color=\"#2060a0\"/></filter></defs>\
         <g transform=\"rotate(30 50 50)\"><rect x=\"30\" y=\"30\" width=\"40\" height=\"40\" filter=\"url(#f)\"/></g>"
    );
    let fl = |org: (f64, f64)| {
        let r = (
            (10.5 - org.0).floor() as i64,
            (10.5 - org.1).floor() as i64,
            (50.5 - org.0).ceil() as i64,
            (50.5 - org.1).ceil() as i64,
        );
        let p = crate::probe_m4::pmc(col());
        let m2 = [m[0], m[1], m[2], m[3], m[4] + m[0] * org.0 + m[2] * org.1, m[5] + m[1] * org.0 + m[3] * org.1];
        local_surface(100, 100, m2, (1.0, 1.0), &move |i, j| {
            if i >= r.0 && i < r.2 && j >= r.1 && j < r.3 { p } else { [0.0; 4] }
        })
    };
    v.push(
        Shot::new(
            g,
            "surf-rot30-origin-flood",
            "rotate(30) の下の端数の部分領域の feFlood（局所の格子の原点：外へ丸める位置）",
            100,
            100,
            &body_fl,
        )
        .model("格子は利用者の原点（部分領域は 10..51）", pix(fl((0.0, 0.0))))
        .model("格子は filter の領域の角（部分領域は 10.3..51.3・10.2..50.7）", pix(fl((3.3, 2.7)))),
    );
    let region = (3.3, 2.7, 96.3, 96.7);
    let rect = (30.0, 30.0, 70.0, 70.0);
    v.push(
        Shot::new(
            g,
            "surf-rot30-origin",
            "rotate(30) の下で区域の角が端数の filter（局所の格子の原点）",
            100,
            100,
            &body,
        )
        .model(
            "格子は利用者の原点・区域は外へ丸める",
            pix(local_blur(100, 100, m, (1.0, 1.0), (0.0, 0.0), rect, col(), 3.0, region)),
        )
        .model("格子は区域の角", pix(local_blur(100, 100, m, (1.0, 1.0), (3.3, 2.7), rect, col(), 3.0, region))),
    );
    v
}

/// 反転・90°・180° の回転の下：描く先の格子で（パラメタを写して）求めるか、局所の面（利用者の格子）で求めて写すか。
fn xf_shots() -> Vec<Shot> {
    let g = "B1 計算面";
    // 描く先の画素 (X, Y) → 利用者の画素 (i, j)
    type Map = fn(i64, i64) -> (i64, i64);
    let cases: [(&'static str, &'static str, Map); 3] = [
        ("flipx", "translate(100 0) scale(-1 1)", |x, y| (99 - x, y)),
        ("rot90", "translate(100 0) rotate(90)", |x, y| (y, 99 - x)),
        ("rot180", "translate(100 100) rotate(180)", |x, y| (99 - x, 99 - y)),
    ];
    let yellow = hex("#e0a020", 1.0);
    let user = rects(100, 100, &[((20, 30, 50, 70), col()), ((24, 34, 32, 42), yellow)]);
    // filter の領域（objectBoundingBox の −1・3 の倍。利用者の座標）
    let region: R = (-10, -10, 80, 110);
    let in_region = |(i, j): (i64, i64)| i >= region.0 && i < region.2 && j >= region.1 && j < region.3;
    let shapes = "<rect x=\"20\" y=\"30\" width=\"30\" height=\"40\" fill=\"#2060a0\"/><rect x=\"24\" y=\"34\" width=\"8\" height=\"8\" fill=\"#e0a020\"/>";
    let body = |tr: &str, prims: &str| {
        format!(
            "<defs><filter id=\"f\" {BIG} {SRGB}>{prims}</filter></defs><g transform=\"{tr}\"><g filter=\"url(#f)\">{shapes}</g></g>"
        )
    };
    let whole: R = (-1000, -1000, 1000, 1000);
    let k = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    let conv = |im: &Im| convolve(im, (3, 3), &k, 2.0, 0.0, (1, 1), (whole, Edge::None), false, false);
    let mut map_im = Im::new(100, 100);
    for p in map_im.p.iter_mut() {
        *p = [255.0, 128.0, 0.0, 255.0];
    }
    let light = Light::Point { x: 20.0, y: 50.0, z: 20.0 };
    let mut v = Vec::new();
    for (key, tr, map) in cases {
        let to_dev =
            |l: &Im| Im::new(100, 100).map(|x, y, _| l.get(map(x as i64, y as i64).0, map(x as i64, y as i64).1));
        let clip_dev = |d: &Im| d.map(|x, y, p| if in_region(map(x as i64, y as i64)) { p } else { [0.0; 4] });
        let dev = to_dev(&user);
        let n = |op: &str| -> &'static str { Box::leak(format!("surf-{key}-{op}").into_boxed_str()) };
        v.push(
            Shot::new(
                g,
                n("conv"),
                "反転・回転の下の向きのある核（1 0 0 / 0 1 0 / 0 0 0、divisor 2）",
                100,
                100,
                &body(tr, "<feConvolveMatrix order=\"3\" kernelMatrix=\"1 0 0 0 1 0 0 0 0\" divisor=\"2\"/>"),
            )
            .model("描く先の格子で核をそのまま当てる", pix(clip_dev(&conv(&dev))))
            .model("局所の面（利用者の格子）で求めて写す（核も回る）", pix(to_dev(&clip(&conv(&user), region)))),
        );
        if key != "flipx" {
            v.push(
                Shot::new(
                    g,
                    n("blur2x6"),
                    "反転・回転の下の σ「2 6」（軸の順）",
                    100,
                    100,
                    &body(tr, "<feGaussianBlur stdDeviation=\"2 6\"/>"),
                )
                .model("局所の面で x を先に求めて写す", pix(to_dev(&clip(&box3_fixed(&user, 2.0, 6.0), region))))
                .model(
                    "描く先の格子で σ を写し、描く先の x を先",
                    pix(clip_dev(&if key == "rot90" {
                        box3_fixed(&dev, 6.0, 2.0)
                    } else {
                        box3_fixed(&dev, 2.0, 6.0)
                    })),
                ),
            );
        }
        let dev_region: R = {
            // 描く先の画素で filter の領域を囲む矩形（利用者の画素の矩形を写す）
            let mut b = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
            for y in -20..120 {
                for x in -20..120 {
                    if in_region(map(x, y)) {
                        b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
                    }
                }
            }
            b
        };
        let light_z = |lx: f64, ly: f64, lz: f64| {
            lighting(&alpha_of(&dev), dev_region, 3.0, 1.0, None, Light::Point { x: lx, y: ly, z: lz }, [1.0; 3], true)
        };
        let light_at = |lx: f64, ly: f64| light_z(lx, ly, 20.0);
        // 光源の位置の候補（描く先の座標）：変形で写す・写さない・拡大の大きさとずらしだけ・拡大だけ
        let (mapped, plain, abs_t, scale_only) = match key {
            "flipx" => ((80.0, 50.0), (20.0, 50.0), (120.0, 50.0), (-20.0, 50.0)),
            "rot90" => ((50.0, 20.0), (20.0, 50.0), (120.0, 50.0), (-50.0, 20.0)),
            _ => ((80.0, 50.0), (20.0, 50.0), (120.0, 150.0), (-20.0, -50.0)),
        };
        v.push(
            Shot::new(
                g,
                n("light"),
                "反転・回転の下の fePointLight（光源の位置を写す）",
                100,
                100,
                &body(
                    tr,
                    "<feDiffuseLighting in=\"SourceAlpha\" surfaceScale=\"3\" lighting-color=\"white\"><fePointLight x=\"20\" y=\"50\" z=\"20\"/></feDiffuseLighting>",
                ),
            )
            .model(
                "局所の面で求めて写す",
                pix(to_dev(&lighting(&alpha_of(&user), region, 3.0, 1.0, None, light, [1.0; 3], true))),
            )
            .model("描く先の格子・光源を変形で写す", pix(light_at(mapped.0, mapped.1)))
            .model("描く先の格子・光源を写さない", pix(light_at(plain.0, plain.1)))
            .model("描く先の格子・光源は拡大の大きさとずらしで写す", pix(light_at(abs_t.0, abs_t.1)))
            .model("描く先の格子・光源は拡大だけで写す", pix(light_at(scale_only.0, scale_only.1)))
            .model("描く先の格子・光源を変形で写し z を負に", pix(light_z(mapped.0, mapped.1, -20.0)))
            .model("描く先の格子・光源を写さず z を負に", pix(light_z(plain.0, plain.1, -20.0))),
        );
        if key != "rot180" {
            v.push(
                Shot::new(
                    g,
                    n("disp"),
                    "反転・回転の下の feDisplacementMap（地図の R = 1 で横に 10 ずらす向き）",
                    100,
                    100,
                    &body(
                        tr,
                        "<feFlood flood-color=\"rgb(255,128,0)\" result=\"m\"/><feDisplacementMap in=\"SourceGraphic\" in2=\"m\" scale=\"20\" xChannelSelector=\"R\" yChannelSelector=\"G\"/>",
                    ),
                )
                .model(
                    "局所の面で求めて写す（= scale を符号つきで写す）",
                    pix(to_dev(&clip(&displace(&user, &map_im, 20.0, 0, 1, true), region))),
                )
                .model(
                    "描く先の格子で地図の軸をそのまま・scale は正",
                    pix(clip_dev(&displace(&dev, &map_im, 20.0, 0, 1, true))),
                ),
            );
            let at = move |x: f64, y: f64| -> [f64; 2] {
                let (i, j) = map(x as i64, y as i64);
                [i as f64 + 1.0, j as f64 + 1.0]
            };
            v.push(
                Shot::new(
                    g,
                    n("turb"),
                    "反転・回転の下の turbulence",
                    100,
                    100,
                    &body(tr, "<feTurbulence type=\"turbulence\" baseFrequency=\"0.05\" numOctaves=\"2\"/>"),
                )
                .model(
                    "描く先の画素の中心を利用者の座標に写して + 0.5",
                    pix(clip_dev(&turbulence_at(100, 100, 0.05, 0.05, 2, 0, false, None, &at))),
                ),
            );
        }
    }
    v
}

/// 拡大（軸にそろった変形。キャンバスの格子で求める。ADR-198 (4)(a)）の下の照明と convolve：光源の z・surfaceScale・
/// distant の向き・核を写すか。描く先の絵はどちらの拡大でも同じ（利用者の形を拡大で写した先）。
fn scale_shots() -> Vec<Shot> {
    let g = "B1 計算面";
    let yellow = hex("#e0a020", 1.0);
    let dev = rects(100, 100, &[((20, 30, 50, 70), col()), ((24, 34, 32, 42), yellow)]);
    let a = alpha_of(&dev);
    // filter の領域（objectBoundingBox の −1・3 の倍）を描く先へ写したもの
    let dr: R = (-10, -10, 80, 110);
    let wh = [1.0; 3];
    let whole: R = (-1000, -1000, 1000, 1000);
    let k = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    let conv = |im: &Im| convolve(im, (3, 3), &k, 2.0, 0.0, (1, 1), (whole, Edge::None), false, false);
    // (名前, 変形, 拡大, 利用者の形, 利用者の青い矩形, 利用者の黄の矩形)
    type Sc = (&'static str, &'static str, (f64, f64), &'static str, R, R);
    let cases: [Sc; 2] = [
        (
            "scale2",
            "scale(2)",
            (2.0, 2.0),
            "<rect x=\"10\" y=\"15\" width=\"15\" height=\"20\" fill=\"#2060a0\"/><rect x=\"12\" y=\"17\" width=\"4\" height=\"4\" fill=\"#e0a020\"/>",
            (10, 15, 25, 35),
            (12, 17, 16, 21),
        ),
        (
            "scale2x1",
            "scale(2 1)",
            (2.0, 1.0),
            "<rect x=\"10\" y=\"30\" width=\"15\" height=\"40\" fill=\"#2060a0\"/><rect x=\"12\" y=\"34\" width=\"4\" height=\"8\" fill=\"#e0a020\"/>",
            (10, 30, 25, 70),
            (12, 34, 16, 42),
        ),
    ];
    let mut v = Vec::new();
    for (key, tr, (sx, sy), shapes, ub, uy_r) in cases {
        let body = |prims: &str| {
            format!(
                "<defs><filter id=\"f\" {BIG} {SRGB}>{prims}</filter></defs><g transform=\"{tr}\"><g filter=\"url(#f)\">{shapes}</g></g>"
            )
        };
        let n = |op: &str| -> &'static str { Box::leak(format!("surf-{key}-{op}").into_boxed_str()) };
        let m = [sx, 0.0, 0.0, sy, 0.0, 0.0];
        let user = rects(100, 100, &[(ub, col()), (uy_r, yellow)]);
        let ua = alpha_of(&user);
        // 利用者の領域（描く先の領域を拡大で戻したもの）
        let ur: R = ((-10.0 / sx) as i64, (-10.0 / sy) as i64, (80.0 / sx) as i64, (110.0 / sy) as i64);
        let up = |l: &Im| pix(local_surface(100, 100, m, (1.0, 1.0), &|i, j| l.get(i, j)));
        let gm = (sx * sy).sqrt();
        let rms = ((sx * sx + sy * sy) / 2.0).sqrt();
        // 点光源：描く先 (20, 50)、z は利用者の 20
        let (ux, uy) = (20.0 / sx, 50.0 / sy);
        let pl = |z: f64, ss: f64| pix(lighting(&a, dr, ss, 1.0, None, Light::Point { x: 20.0, y: 50.0, z }, wh, true));
        let mut s = Shot::new(
            g,
            n("light-point"),
            "拡大の下の fePointLight（光源の z と surfaceScale を写すか）",
            100,
            100,
            &body(&format!(
                "<feDiffuseLighting in=\"SourceAlpha\" surfaceScale=\"3\" lighting-color=\"white\"><fePointLight x=\"{ux}\" y=\"{uy}\" z=\"20\"/></feDiffuseLighting>"
            )),
        )
        .model("x・y を写し、z と surfaceScale は写さない", pl(20.0, 3.0))
        .model("z を拡大の幾何平均で写す", pl(20.0 * gm, 3.0))
        .model("surfaceScale を拡大の幾何平均で写す", pl(20.0, 3.0 * gm))
        .model("z と surfaceScale を拡大の幾何平均で写す", pl(20.0 * gm, 3.0 * gm));
        if sx != sy {
            s = s
                .model("z を拡大の大きい方で写す", pl(20.0 * sx.max(sy), 3.0))
                .model("z を拡大の二乗平均の根で写す", pl(20.0 * rms, 3.0));
            // z と surfaceScale を同じ倍で写す形のうち、幾何平均と並んで近いもの（ほかの組み合わせは最大 11 以上）
            s = s.model("z と surfaceScale を拡大の二乗平均の根で写す", pl(20.0 * rms, 3.0 * rms));
        }
        s = s.model(
            "局所の面（利用者の格子）で求めて拡大で写す",
            up(&lighting(&ua, ur, 3.0, 1.0, None, Light::Point { x: ux, y: uy, z: 20.0 }, wh, true)),
        );
        v.push(s);
        // スポット：描く先 (10, 10) から (40, 40, 0) へ、z は利用者の 40
        let spot = |z: f64| Light::Spot {
            x: 10.0,
            y: 10.0,
            z,
            px: 40.0,
            py: 40.0,
            pz: 0.0,
            exp: 2.0,
            cone: Some(30.0),
            aa: 0.016,
        };
        let sl = |z: f64, ss: f64| pix(lighting(&a, dr, ss, 1.0, None, spot(z), wh, true));
        v.push(
            Shot::new(
                g,
                n("light-spot"),
                "拡大の下の feSpotLight（z・pointsAtZ と surfaceScale を写すか。円錐 30°・指数 2）",
                100,
                100,
                &body(&format!(
                    "<feDiffuseLighting in=\"SourceAlpha\" surfaceScale=\"3\" lighting-color=\"white\"><feSpotLight x=\"{}\" y=\"{}\" z=\"40\" pointsAtX=\"{}\" pointsAtY=\"{}\" pointsAtZ=\"0\" specularExponent=\"2\" limitingConeAngle=\"30\"/></feDiffuseLighting>",
                    10.0 / sx,
                    10.0 / sy,
                    40.0 / sx,
                    40.0 / sy
                )),
            )
            .model("x・y を写し、z と surfaceScale は写さない", sl(40.0, 3.0))
            .model("z を拡大の幾何平均で写す", sl(40.0 * gm, 3.0))
            .model("z と surfaceScale を拡大の幾何平均で写す", sl(40.0 * gm, 3.0 * gm)),
        );
        // 遠い光：azimuth 45・elevation 30 の向きを写すか
        let (az, el) = (45f64.to_radians(), 30f64.to_radians());
        let dir = [az.cos() * el.cos(), az.sin() * el.cos(), el.sin()];
        let ang = |d: [f64; 3]| {
            let h = (d[0] * d[0] + d[1] * d[1]).sqrt();
            Light::Distant { az: d[1].atan2(d[0]).to_degrees(), el: d[2].atan2(h).to_degrees() }
        };
        let dl = |l: Light, ss: f64| pix(lighting(&a, dr, ss, 1.0, None, l, wh, false));
        v.push(
            Shot::new(
                g,
                n("light-distant"),
                "拡大の下の feDistantLight（向きと surfaceScale を写すか）",
                100,
                100,
                &body(
                    "<feDiffuseLighting in=\"SourceAlpha\" surfaceScale=\"3\" lighting-color=\"white\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feDiffuseLighting>",
                ),
            )
            .model("向きも surfaceScale も写さない", dl(ang(dir), 3.0))
            .model("surfaceScale を拡大の幾何平均で写す", dl(ang(dir), 3.0 * gm))
            .model("向きの x・y を拡大で写す", dl(ang([dir[0] * sx, dir[1] * sy, dir[2]]), 3.0))
            .model("向きの x・y を拡大で、z を幾何平均で写す", dl(ang([dir[0] * sx, dir[1] * sy, dir[2] * gm]), 3.0)),
        );
        v.push(
            Shot::new(
                g,
                n("conv"),
                "拡大の下の向きのある核（1 0 0 / 0 1 0 / 0 0 0、divisor 2）",
                100,
                100,
                &body("<feConvolveMatrix order=\"3\" kernelMatrix=\"1 0 0 0 1 0 0 0 0\" divisor=\"2\"/>"),
            )
            .model("描く先の格子で核をそのまま当てる", pix(clip(&conv(&dev), dr)))
            .model("局所の面（利用者の格子）で求めて拡大で写す", up(&clip(&conv(&user), ur))),
        );
    }
    v
}

// ---- B5 turbulence ----

fn turb_body(w: u32, attrs: &str, cs: &str) -> String {
    format!(
        "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" {cs}><feTurbulence {attrs}/></filter></defs>\
         <rect width=\"{w}\" height=\"{w}\" filter=\"url(#f)\"/>"
    )
}

/// Chrome の照らしで合った標本の点：画素の中心をユーザー単位に写して 0.5 を足す。
/// 乗算済みの 1 画素を 8 ビットに丸める。
fn q8_px(v: [f64; 4]) -> [f64; 4] {
    let a = v[3].round().clamp(0.0, 255.0);
    let c = |c: f64| c.round().clamp(0.0, a);
    [c(v[0]), c(v[1]), c(v[2]), a]
}

fn chrome_at(scale: f64) -> impl Fn(f64, f64) -> [f64; 2] {
    move |x, y| [(x + 0.5) / scale + 0.5, (y + 0.5) / scale + 0.5]
}

fn turb_shots() -> Vec<Shot> {
    let g = "B5 turbulence";
    let mut v = Vec::new();
    for (name, attrs, fractal, oct) in [
        ("turb-fractal", "type=\"fractalNoise\" baseFrequency=\"0.05\" numOctaves=\"2\"", true, 2),
        ("turb-turbulence", "type=\"turbulence\" baseFrequency=\"0.05\" numOctaves=\"2\"", false, 2),
        ("turb-fractal-o4", "type=\"fractalNoise\" baseFrequency=\"0.1 0.03\" numOctaves=\"4\" seed=\"7\"", true, 4),
    ] {
        let (fx, fy, seed) = if name == "turb-fractal-o4" { (0.1, 0.03, 7) } else { (0.05, 0.05, 0) };
        v.push(
            Shot::new(g, name, "仕様の参照の実装（sRGB）", 64, 64, &turb_body(64, attrs, SRGB))
                .model(
                    "画素の中心 + 0.5（ユーザー単位）で標本",
                    pix(turbulence_at(64, 64, fx, fy, oct, seed, fractal, None, &chrome_at(1.0))),
                )
                .model("画素の角で標本", pix(turbulence(64, 64, fx, fy, oct, seed, fractal, None, 0.0, 1.0)))
                .model("画素の中心で標本", pix(turbulence(64, 64, fx, fy, oct, seed, fractal, None, 0.5, 1.0)))
                .sample("(0,0)", 0, 0)
                .sample("(10,20)", 10, 20),
        );
    }
    let t = turbulence(64, 64, 0.05, 0.05, 2, 0, true, None, 0.0, 1.0);
    let tch = turbulence_at(64, 64, 0.05, 0.05, 2, 0, true, None, &chrome_at(1.0));
    let tc = turbulence(64, 64, 0.05, 0.05, 2, 0, true, None, 0.5, 1.0);
    v.push(
        Shot::new(
            g,
            "turb-lin",
            "既定の linearRGB（求めた値を linearRGB とみなして sRGB へ戻すか）",
            64,
            64,
            &turb_body(64, "type=\"fractalNoise\" baseFrequency=\"0.05\" numOctaves=\"2\"", ""),
        )
        .model("中心 + 0.5・linear の 8 ビットの面を浮動小数で戻す", pix(convert_float(&q8(&tch), l2s)))
        .model("角・戻す（8 ビット）", pix(convert(&q8(&t), l2s, true)))
        .model("中心・戻す（8 ビット）", pix(convert(&q8(&tc), l2s, true)))
        .model("角・戻さない", pix(t)),
    );
    let st = turbulence(64, 64, 0.07, 0.07, 3, 0, false, Some((0.0, 0.0, 64.0, 64.0)), 0.0, 1.0);
    let stch = turbulence_at(64, 64, 0.07, 0.07, 3, 0, false, Some((0.0, 0.0, 64.0, 64.0)), &chrome_at(1.0));
    let stc = turbulence(64, 64, 0.07, 0.07, 3, 0, false, Some((0.0, 0.0, 64.0, 64.0)), 0.5, 1.0);
    v.push(
        Shot::new(
            g,
            "turb-stitch",
            "stitchTiles=\"stitch\"",
            64,
            64,
            &turb_body(64, "type=\"turbulence\" baseFrequency=\"0.07\" numOctaves=\"3\" stitchTiles=\"stitch\"", SRGB),
        )
        .model("中心 + 0.5（タイルは部分領域・つなぎ目を比べてから格子の番号を畳む）", pix(stch))
        .model("角（仕様の参照の実装の文字どおり：先に畳むのでつなぎ目が効かない）", pix(st))
        .model("中心（同じく文字どおり）", pix(stc)),
    );
    let body = format!(
        "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" {SRGB}><feTurbulence baseFrequency=\"0.05\" numOctaves=\"2\"/></filter></defs>\
         <g transform=\"scale(2)\"><rect width=\"32\" height=\"32\" filter=\"url(#f)\"/></g>"
    );
    v.push(
        Shot::new(g, "turb-scale2", "scale(2) の下（ユーザー単位で標本するか）", 64, 64, &body)
            .model(
                "描く先の画素の中心をユーザー単位に写して + 0.5",
                pix(turbulence_at(64, 64, 0.05, 0.05, 2, 0, false, None, &chrome_at(2.0))),
            )
            .model("ユーザー単位・角", pix(turbulence(64, 64, 0.05, 0.05, 2, 0, false, None, 0.0, 2.0)))
            .model("ユーザー単位・中心", pix(turbulence(64, 64, 0.05, 0.05, 2, 0, false, None, 0.5, 2.0))),
    );
    // 回した turbulence：局所の面（列の長さ・ユーザーの原点）で求めて写すか
    for (name, tr, m) in [
        ("turb-rot30", "translate(70 5) rotate(30)", {
            let (sn, cs) = 30f64.to_radians().sin_cos();
            [cs, sn, -sn, cs, 70.0, 5.0]
        }),
        ("turb-rot30-scale2x1", "translate(70 5) rotate(30) scale(2 1)", {
            let (sn, cs) = 30f64.to_radians().sin_cos();
            [2.0 * cs, 2.0 * sn, -sn, cs, 70.0, 5.0]
        }),
        ("turb-scale2x1-rot30", "translate(70 5) scale(2 1) rotate(30)", {
            let (sn, cs) = 30f64.to_radians().sin_cos();
            [2.0 * cs, sn, -2.0 * sn, cs, 70.0, 5.0]
        }),
        ("turb-skewx20", "translate(10 5) skewX(20)", [1.0, 0.0, 20f64.to_radians().tan(), 1.0, 10.0, 5.0]),
    ] {
        let body = format!(
            "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" {SRGB}><feTurbulence type=\"turbulence\" baseFrequency=\"0.05\" numOctaves=\"2\"/></filter></defs>\
             <g transform=\"{tr}\"><rect width=\"60\" height=\"60\" filter=\"url(#f)\"/></g>"
        );
        let lt = crate::probe_m4::lattice(0);
        let (sx, sy) = local_scale(m);
        // 部分領域（利用者の 0..60）は局所の面の格子で外へ丸める（ADR-198 (4)(b)）。切るのは局所の画素の番号で
        let one = |ux: f64, uy: f64| -> [f64; 4] {
            let mut c = [0.0; 4];
            for (ch, cv) in c.iter_mut().enumerate() {
                *cv = (crate::probe_m4::turb_at(&lt, ch, [ux + 0.5, uy + 0.5], 0.05, 0.05, 2, false, None, false)
                    * 255.0)
                    .clamp(0.0, 255.0);
            }
            let a = c[3] / 255.0;
            [c[0] * a, c[1] * a, c[2] * a, c[3]]
        };
        let inside = |i: i64, j: i64, kx: f64, ky: f64| {
            i >= 0 && j >= 0 && (i as f64) < (60.0 * kx).ceil() && (j as f64) < (60.0 * ky).ceil()
        };
        let local = local_surface(140, 140, m, (sx, sy), &|i, j| {
            if !inside(i, j, sx, sy) {
                return [0.0; 4];
            }
            q8_px(one((i as f64 + 0.5) / sx, (j as f64 + 0.5) / sy))
        });
        // 行の長さ（比べる候補）。局所の画素を行の長さの格子で求め、写すときも同じ拡大で読む
        let rows = (m[2] * m[2] + m[0] * m[0]).sqrt();
        let rows2 = (m[1] * m[1] + m[3] * m[3]).sqrt();
        let local_rows = local_surface(140, 140, m, (rows, rows2), &|i, j| {
            if !inside(i, j, rows, rows2) {
                return [0.0; 4];
            }
            q8_px(one((i as f64 + 0.5) / rows, (j as f64 + 0.5) / rows2))
        });
        v.push(
            Shot::new(g, name, "回した・斜めの変形の下の turbulence（局所の面の拡大と格子）", 140, 140, &body)
                .model(
                    "局所の面（拡大 = 列の長さ・ユーザーの原点・区域は局所の格子で外へ丸める）で求めて双線形で写す",
                    pix(local),
                )
                .model("局所の面（拡大 = 行の長さ）", pix(local_rows)),
        );
    }
    // オクターブの上限と読み方・seed の丸め：同じ相手の別の書き方と比べる
    for (name, a, b) in [
        ("turb-oct9-vs-255", "numOctaves=\"9\"", "numOctaves=\"255\""),
        ("turb-oct8-vs-9", "numOctaves=\"8\"", "numOctaves=\"9\""),
        ("turb-oct300-vs-255", "numOctaves=\"300\"", "numOctaves=\"255\""),
        ("turb-oct256-vs-255", "numOctaves=\"256\"", "numOctaves=\"255\""),
        // 2^31 を超える値は resvg が上限なしに回すので、ここでは試さない（Chrome だけで別に見る）
        ("turb-oct1000-vs-255", "numOctaves=\"1000\"", "numOctaves=\"255\""),
        ("turb-oct100-vs-30", "numOctaves=\"100\"", "numOctaves=\"30\""),
        ("turb-oct30-vs-24", "numOctaves=\"30\"", "numOctaves=\"24\""),
        ("turb-oct24-vs-16", "numOctaves=\"24\"", "numOctaves=\"16\""),
        ("turb-oct2.5-vs-2", "numOctaves=\"2.5\"", "numOctaves=\"2\""),
        ("turb-oct2.5-vs-1", "numOctaves=\"2.5\"", "numOctaves=\"1\""),
        ("turb-oct1e3-vs-1", "numOctaves=\"1e3\"", "numOctaves=\"1\""),
        ("turb-oct3.0-vs-1", "numOctaves=\"3.0\"", "numOctaves=\"1\""),
        ("turb-oct03-vs-3", "numOctaves=\"03\"", "numOctaves=\"3\""),
        ("turb-oct-sp3-vs-3", "numOctaves=\" 3 \"", "numOctaves=\"3\""),
        ("turb-oct-plus3-vs-3", "numOctaves=\"+3\"", "numOctaves=\"3\""),
        ("turb-oct-neg-vs-0", "numOctaves=\"-1\"", "numOctaves=\"0\""),
        ("turb-seed1.5-vs-2", "seed=\"1.5\"", "seed=\"2\""),
        ("turb-seed1.5-vs-1", "seed=\"1.5\"", "seed=\"1\""),
        ("turb-seed-2.5-vs-2", "seed=\"-2.5\"", "seed=\"-2\""),
        ("turb-seed-2.5-vs-3", "seed=\"-2.5\"", "seed=\"-3\""),
        ("turb-negfreq-vs-0", "baseFrequency=\"-0.05\"", "baseFrequency=\"0\""),
    ] {
        let base = "type=\"turbulence\" baseFrequency=\"0.05\"";
        let mk = |x: &str| {
            let attrs =
                if x.starts_with("baseFrequency") { format!("type=\"turbulence\" {x}") } else { format!("{base} {x}") };
            turb_body(32, &attrs, SRGB)
        };
        v.push(
            Shot::new(g, name, "同じ相手の別の書き方と比べる（上限・読み方・丸め）", 32, 32, &mk(a)).reference(&mk(b)),
        );
    }
    let frf = |f: &str| turb_body(32, &format!("type=\"fractalNoise\" baseFrequency=\"{f}\""), SRGB);
    v.push(
        Shot::new(
            g,
            "turb-fractal-negfreq-vs-0",
            "fractalNoise の負の baseFrequency を 0（灰の半透明）と比べる",
            32,
            32,
            &frf("-0.05"),
        )
        .reference(&frf("0")),
    );
    let fr = |o: &str| turb_body(32, &format!("type=\"fractalNoise\" baseFrequency=\"0.05\" numOctaves=\"{o}\""), SRGB);
    v.push(
        Shot::new(
            g,
            "turb-fractal-oct-neg-vs-0",
            "fractalNoise の numOctaves=\"-1\" を \"0\"（灰の半透明）と比べる",
            32,
            32,
            &fr("-1"),
        )
        .reference(&fr("0")),
    );
    let neg = turbulence(32, 32, 0.05, 0.05, 1, -3, false, None, 0.0, 1.0);
    v.push(
        Shot::new(
            g,
            "turb-seed-neg3",
            "seed=\"-3\"（setup の式）",
            32,
            32,
            &turb_body(32, "type=\"turbulence\" baseFrequency=\"0.05\" seed=\"-3\"", SRGB),
        )
        .model(
            "setup の式・画素の中心 + 0.5",
            pix(turbulence_at(32, 32, 0.05, 0.05, 1, -3, false, None, &chrome_at(1.0))),
        )
        .model("setup の式・角", pix(neg))
        .model(
            "seed を −4（負の無限大の向きに切り捨て）にしたもの・画素の中心 + 0.5",
            pix(turbulence_at(32, 32, 0.05, 0.05, 1, -4, false, None, &chrome_at(1.0))),
        ),
    );
    v
}

// ---- B6 morphology・convolve ----

fn morph_conv_shots() -> Vec<Shot> {
    let g = "B6 morphology と convolve";
    let mut v = Vec::new();
    let src64 = || rects(64, 64, &[((20, 20, 44, 44), col()), ((28, 28, 36, 36), hex("#ffcc00", 1.0))]);
    let body64 = |f: &str| {
        format!(
            "<defs>{f}</defs><g filter=\"url(#f)\"><rect x=\"20\" y=\"20\" width=\"24\" height=\"24\" fill=\"#2060a0\"/><rect x=\"28\" y=\"28\" width=\"8\" height=\"8\" fill=\"#ffcc00\"/></g>"
        )
    };
    let big: R = (-100, -100, 200, 200);
    for (name, op, r, rx, ry, dilate) in [
        ("morph-dilate-r2", "dilate", "2", 2, 2, true),
        ("morph-erode-r3", "erode", "3", 3, 3, false),
        ("morph-aniso-3-1", "dilate", "3 1", 3, 1, true),
    ] {
        let f = format!(
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\" {SRGB}><feMorphology operator=\"{op}\" radius=\"{r}\"/></filter>"
        );
        v.push(
            Shot::new(g, name, "morphology の窓", 64, 64, &body64(&f))
                .model("窓", pix(morph(&src64(), rx, ry, dilate, big, true))),
        );
    }
    let f = format!(
        "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\" {SRGB}><feMorphology operator=\"dilate\" radius=\"2.5\"/></filter>"
    );
    v.push(
        Shot::new(g, "morph-frac-2.5", "端数の半径", 64, 64, &body64(&f))
            .model("切り捨て 2", pix(morph(&src64(), 2, 2, true, big, true)))
            .model("四捨五入 3", pix(morph(&src64(), 3, 3, true, big, true))),
    );
    for (name, r, rx, ry) in [
        ("morph-frac-2.4", "2.4", 2, 2),
        ("morph-0x2", "0 2", 0, 2),
        ("morph-neg1x2", "-1 2", 0, 2),
        ("morph-0.6", "0.6", 1, 1),
    ] {
        let f = format!(
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\" {SRGB}><feMorphology operator=\"dilate\" radius=\"{r}\"/></filter>"
        );
        v.push(
            Shot::new(g, name, "半径の丸め（四捨五入か）・片方の軸だけ 0 か負", 64, 64, &body64(&f))
                .model("軸ごとに四捨五入（0 の軸は窓 1）", pix(morph(&src64(), rx, ry, true, big, true))),
        );
    }
    // 端の外の窓：領域が中身と同じ大きさ（0..1 の objectBoundingBox）
    let f = format!(
        "<filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" {SRGB}><feMorphology operator=\"erode\" radius=\"3\"/></filter>"
    );
    let rr: R = (20, 20, 44, 44);
    v.push(
        Shot::new(
            g,
            "morph-erode-edge",
            "端にかかる erode の窓（端の外を透明とみなすか、窓を切るか）",
            64,
            64,
            &body64(&f),
        )
        .model("端の外は透明", pix(clip(&morph(&src64(), 3, 3, false, rr, true), rr)))
        .model("窓を切る", pix(clip(&morph(&src64(), 3, 3, false, rr, false), rr))),
    );
    // 半径の上限：dilate の巨大な半径を領域の全体と比べる
    let mk = |r: &str| {
        format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"64\" {SRGB}><feMorphology operator=\"dilate\" radius=\"{r}\"/></filter></defs>\
             <rect x=\"30\" y=\"30\" width=\"4\" height=\"4\" fill=\"#2060a0\" filter=\"url(#f)\"/>"
        )
    };
    v.push(
        Shot::new(g, "morph-cap-1e6", "radius 1e6 の dilate（上限がなければ領域いっぱい）", 64, 64, &mk("1000000"))
            .model("上限なし", pix(flood(64, 64, (0, 0, 64, 64), col()))),
    );
    v.push(Shot::new(g, "morph-cap-300-vs-1e6", "radius 300 と 1e6", 64, 64, &mk("300")).reference(&mk("1000000")));
    // 半径の上限は 64 の領域では見分けられない。600 の幅で横だけ広げる
    let wide = |r: &str, tr: &str| {
        format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"600\" height=\"12\" {SRGB}><feMorphology operator=\"dilate\" radius=\"{r}\"/></filter></defs>\
             <g transform=\"{tr}\"><rect x=\"10\" y=\"4\" width=\"4\" height=\"4\" fill=\"#2060a0\" filter=\"url(#f)\"/></g>"
        )
    };
    let dil = |r: i64, x0: i64, x1: i64| {
        flood(600, 12, (0, 4, (x1 + r).min(600), 8), col())
            .map(|x, _, p| if (x as i64) < (x0 - r).max(0) { [0.0; 4] } else { p })
    };
    v.push(
        Shot::new(g, "morph-cap-wide-300", "横の radius 300（領域 600）。256 で頭打ちか", 600, 12, &wide("300 0", ""))
            .model("256 で頭打ち", pix(dil(256, 10, 14)))
            .model("上限なし", pix(dil(300, 10, 14)))
            .reference(&wide("256 0", "")),
    );
    v.push(
        Shot::new(g, "morph-cap-wide-255-vs-256", "横の radius 255 と 256（違うはず）", 600, 12, &wide("255 0", ""))
            .reference(&wide("256 0", "")),
    );
    v.push(
        Shot::new(
            g,
            "morph-cap-wide-scale2",
            "scale(2 1) の下の radius 150（描く先の画素で 256 に頭打ちか）",
            600,
            12,
            &wide("150 0", "scale(2 1)"),
        )
        .model("局所の面の画素で 256 に頭打ち", pix(dil(256, 20, 28)))
        .model("利用者の単位で頭打ち（300）", pix(dil(300, 20, 28))),
    );
    // convolve
    let s = src64();
    let full: R = (-100, -100, 200, 200);
    let conv = |attrs: &str| {
        format!(
            "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\" {SRGB}><feConvolveMatrix {attrs}/></filter>"
        )
    };
    let ones = [1.0; 9];
    v.push(
        Shot::new(
            g,
            "conv-box3",
            "order 3 の 1 の核（既定の divisor）",
            64,
            64,
            &body64(&conv("order=\"3\" kernelMatrix=\"1 1 1 1 1 1 1 1 1\"")),
        )
        .model("仕様の式", pix(convolve(&s, (3, 3), &ones, 9.0, 0.0, (1, 1), (full, Edge::Dup), false, true))),
    );
    let lap = [0.0, -1.0, 0.0, -1.0, 4.0, -1.0, 0.0, -1.0, 0.0];
    v.push(
        Shot::new(
            g,
            "conv-edge-bias",
            "縁を取る核と bias 0.5（divisor は和が 0 なので 1）",
            64,
            64,
            &body64(&conv("order=\"3\" kernelMatrix=\"0 -1 0 -1 4 -1 0 -1 0\" bias=\"0.5\"")),
        )
        .model("bias × α", pix(convolve(&s, (3, 3), &lap, 1.0, 0.5, (1, 1), (full, Edge::Dup), false, true)))
        .model("bias をそのまま", pix(convolve(&s, (3, 3), &lap, 1.0, 0.5, (1, 1), (full, Edge::Dup), false, false))),
    );
    let sharp = [0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0];
    v.push(
        Shot::new(
            g,
            "conv-preserve",
            "preserveAlpha=\"true\" の鋭くする核",
            64,
            64,
            &body64(&conv("order=\"3\" kernelMatrix=\"0 -1 0 -1 5 -1 0 -1 0\" preserveAlpha=\"true\"")),
        )
        .model("乗算しない色で", pix(convolve(&s, (3, 3), &sharp, 1.0, 0.0, (1, 1), (full, Edge::Dup), true, true))),
    );
    // 端の矩形（B6・B21）：部分領域 10..40 で、中身は 0..40 にまたがる
    let src_e = rects(64, 64, &[((0, 0, 40, 40), col()), ((12, 12, 20, 20), hex("#ffcc00", 1.0))]);
    let body_e = |e: &str| {
        format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"64\" {SRGB}>\
             <feConvolveMatrix x=\"10\" y=\"10\" width=\"30\" height=\"30\" order=\"5\" kernelMatrix=\"{}\" edgeMode=\"{e}\"/></filter></defs>\
             <g filter=\"url(#f)\"><rect width=\"40\" height=\"40\" fill=\"#2060a0\"/><rect x=\"12\" y=\"12\" width=\"8\" height=\"8\" fill=\"#ffcc00\"/></g>",
            ["1"; 25].join(" ")
        )
    };
    let k25 = [1.0; 25];
    let own: R = (10, 10, 40, 40);
    let region: R = (0, 0, 64, 64);
    for (name, e, edge) in [
        ("conv-edge-dup", "duplicate", Edge::Dup),
        ("conv-edge-wrap", "wrap", Edge::Wrap),
        ("conv-edge-none", "none", Edge::None),
    ] {
        v.push(
            Shot::new(g, name, "端の矩形：自分の部分領域か、入力（filter の領域）か", 64, 64, &body_e(e))
                .model(
                    "自分の部分領域",
                    pix(clip(&convolve(&src_e, (5, 5), &k25, 25.0, 0.0, (2, 2), (own, edge), false, true), own)),
                )
                .model(
                    "入力の画像（filter の領域）",
                    pix(clip(&convolve(&src_e, (5, 5), &k25, 25.0, 0.0, (2, 2), (region, edge), false, true), own)),
                ),
        );
    }
    v.push(
        Shot::new(
            g,
            "conv-target0",
            "targetX=\"0\" targetY=\"0\"",
            64,
            64,
            &body64(&conv("order=\"3\" kernelMatrix=\"1 1 1 1 1 1 1 1 1\" targetX=\"0\" targetY=\"0\"")),
        )
        .model("仕様の式", pix(convolve(&s, (3, 3), &ones, 9.0, 0.0, (0, 0), (full, Edge::Dup), false, true))),
    );
    v.push(
        Shot::new(
            g,
            "conv-divisor0-vs-default",
            "divisor=\"0\"（書かない形と比べる）",
            64,
            64,
            &body64(&conv("order=\"3\" kernelMatrix=\"1 1 1 1 1 1 1 1 1\" divisor=\"0\"")),
        )
        .reference(&body64(&conv("order=\"3\" kernelMatrix=\"1 1 1 1 1 1 1 1 1\""))),
    );
    let k6 = [1.0, 2.0, 1.0, 0.0, 1.0, 0.0];
    v.push(
        Shot::new(
            g,
            "conv-order-3x2",
            "order=\"3 2\"",
            64,
            64,
            &body64(&conv("order=\"3 2\" kernelMatrix=\"1 2 1 0 1 0\"")),
        )
        .model("仕様の式", pix(convolve(&s, (3, 2), &k6, 5.0, 0.0, (1, 1), (full, Edge::Dup), false, true))),
    );
    let k40 = vec!["1"; 1600].join(" ");
    v.push(Shot::new(
        g,
        "conv-order40",
        "order 40（Chrome が order を切るか）",
        64,
        64,
        &body64(&conv(&format!("order=\"40\" kernelMatrix=\"{k40}\""))),
    ));
    v
}

// ---- B7 照明 ----

fn light_shots() -> Vec<Shot> {
    let g = "B7 照明";
    let mut v = Vec::new();
    // 高さ：α 0.4 の全面と α 1 の内の矩形（段）
    let src = rects(64, 64, &[((0, 0, 64, 64), [0.0, 0.0, 0.0, 0.4]), ((16, 16, 48, 48), [0.0, 0.0, 0.0, 1.0])]);
    let body = |lc: &str, cs: &str, prim: &str| {
        format!(
            // lighting-color は受け継がないので、プリミティブに書く
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"64\" {cs}>{}</filter></defs>\
             <g filter=\"url(#f)\"><rect width=\"64\" height=\"64\" fill-opacity=\"0.4\"/><rect x=\"16\" y=\"16\" width=\"32\" height=\"32\"/></g>",
            prim.replacen("Lighting ", &format!("Lighting lighting-color=\"{lc}\" "), 1)
        )
    };
    let r: R = (0, 0, 64, 64);
    let wh = [1.0, 1.0, 1.0];
    let d = Light::Distant { az: 45.0, el: 30.0 };
    v.push(
        Shot::new(g, "light-diff-distant", "feDiffuseLighting・feDistantLight（Sobel の法線・surfaceScale 3）", 64, 64,
            &body("white", SRGB, "<feDiffuseLighting surfaceScale=\"3\" diffuseConstant=\"1\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feDiffuseLighting>"))
            .model("仕様の式", pix(lighting(&src, r, 3.0, 1.0, None, d, wh, false)))
            .sample("平ら（外）", 5, 5)
            .sample("段の左の縁", 15, 30)
            .sample("段の左の縁の内", 16, 30)
            .sample("平ら（内）", 32, 32)
            .sample("領域の角", 0, 0),
    );
    let p = Light::Point { x: 32.0, y: 32.0, z: 20.0 };
    v.push(
        Shot::new(
            g,
            "light-diff-point",
            "fePointLight（光源の座標と画素の位置）",
            64,
            64,
            &body(
                "white",
                SRGB,
                "<feDiffuseLighting surfaceScale=\"3\"><fePointLight x=\"32\" y=\"32\" z=\"20\"/></feDiffuseLighting>",
            ),
        )
        .model("画素の角", pix(lighting(&src, r, 3.0, 1.0, None, p, wh, false)))
        .model("画素の中心", pix(lighting(&src, r, 3.0, 1.0, None, p, wh, true))),
    );
    let sp =
        Light::Spot { x: 10.0, y: 10.0, z: 40.0, px: 40.0, py: 40.0, pz: 0.0, exp: 2.0, cone: Some(30.0), aa: 0.0 };
    let sp_aa =
        Light::Spot { x: 10.0, y: 10.0, z: 40.0, px: 40.0, py: 40.0, pz: 0.0, exp: 2.0, cone: Some(30.0), aa: 0.016 };
    v.push(
        Shot::new(g, "light-diff-spot", "feSpotLight（specularExponent 2・limitingConeAngle 30 の縁）", 64, 64,
            &body("white", SRGB, "<feDiffuseLighting surfaceScale=\"3\"><feSpotLight x=\"10\" y=\"10\" z=\"40\" pointsAtX=\"40\" pointsAtY=\"40\" pointsAtZ=\"0\" specularExponent=\"2\" limitingConeAngle=\"30\"/></feDiffuseLighting>"))
            .model("画素の中心・縁を cos で 0.016 の幅でなめらかに", pix(lighting(&src, r, 3.0, 1.0, None, sp_aa, wh, true)))
            .model("画素の中心・縁は切る", pix(lighting(&src, r, 3.0, 1.0, None, sp, wh, true))),
    );
    v.push(
        Shot::new(g, "light-spec-distant", "feSpecularLighting（exponent 10。α は色の最大）", 64, 64,
            &body("white", SRGB, "<feSpecularLighting surfaceScale=\"3\" specularConstant=\"1\" specularExponent=\"10\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feSpecularLighting>"))
            .model("仕様の式", pix(lighting(&src, r, 3.0, 0.0, Some((1.0, 10.0)), d, wh, false))),
    );
    let c = [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0];
    let cl = [s2l(200.0) / 255.0, s2l(100.0) / 255.0, s2l(50.0) / 255.0];
    let lin = lighting(&src, r, 3.0, 1.0, None, d, cl, false);
    v.push(
        Shot::new(g, "light-color-lin", "lighting-color と既定の linearRGB", 64, 64,
            &body("rgb(200,100,50)", "", "<feDiffuseLighting surfaceScale=\"3\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feDiffuseLighting>"))
            .model("色を浮動小数で linear にして求め、linear の 8 ビットの面を浮動小数で戻す", pix(convert_float(&q8(&lin), l2s)))
            .model("色を linear にして求め、戻す（8 ビットの表）", pix(convert(&q8(&lin), l2s, true)))
            .model("sRGB のまま", pix(lighting(&src, r, 3.0, 1.0, None, d, c, false))),
    );
    for (name, k) in [("light-kul-0.25-vs-none", "0.25"), ("light-kul-3x1-vs-none", "3 1")] {
        v.push(
            Shot::new(g, name, "kernelUnitLength を書かない形と比べる（読むか）", 64, 64,
                &body("white", SRGB, &format!("<feDiffuseLighting surfaceScale=\"3\" kernelUnitLength=\"{k}\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feDiffuseLighting>")))
                .reference(&body("white", SRGB, "<feDiffuseLighting surfaceScale=\"3\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feDiffuseLighting>")),
        );
    }
    let sb = |e: &str| {
        body(
            "white",
            SRGB,
            &format!(
                "<feSpecularLighting surfaceScale=\"3\" specularExponent=\"{e}\"><fePointLight x=\"32\" y=\"32\" z=\"30\"/></feSpecularLighting>"
            ),
        )
    };
    for (name, a, b) in [
        ("light-spec-exp200-vs-128", "200", "128"),
        ("light-spec-exp0.5-vs-1", "0.5", "1"),
        ("light-spec-exp33.7-vs-34", "33.7", "34"),
    ] {
        v.push(
            Shot::new(g, name, "specularExponent の範囲（1〜128 に切るか）と端数", 64, 64, &sb(a)).reference(&sb(b)),
        );
    }
    let spb = |e: &str| {
        body(
            "white",
            SRGB,
            &format!(
                "<feDiffuseLighting surfaceScale=\"3\"><feSpotLight x=\"10\" y=\"10\" z=\"40\" pointsAtX=\"40\" pointsAtY=\"40\" pointsAtZ=\"0\" specularExponent=\"{e}\"/></feDiffuseLighting>"
            ),
        )
    };
    for (name, a, b) in [("light-spot-exp200-vs-128", "200", "128"), ("light-spot-exp0.5-vs-1", "0.5", "1")] {
        v.push(
            Shot::new(g, name, "feSpotLight の specularExponent（円錐の指数）も 1〜128 に切るか", 64, 64, &spb(a))
                .reference(&spb(b)),
        );
    }
    v.push(
        Shot::new(g, "light-ss-neg", "surfaceScale=\"-3\"", 64, 64,
            &body("white", SRGB, "<feDiffuseLighting surfaceScale=\"-3\"><feDistantLight azimuth=\"45\" elevation=\"30\"/></feDiffuseLighting>"))
            .model("仕様の式", pix(lighting(&src, r, -3.0, 1.0, None, d, wh, false))),
    );
    v
}

// ---- B10 feImage・feTile ----

fn image_shots() -> Vec<Shot> {
    let g = "B10 feImage と feTile";
    let mut v = Vec::new();
    let r = "<rect id=\"r\" x=\"10\" y=\"10\" width=\"20\" height=\"20\" fill=\"#2060a0\"/>";
    let mk = |fe: &str| {
        format!(
            "<defs>{r}<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\">{fe}</filter></defs>\
             <rect width=\"100\" height=\"100\" fill=\"#ffcc00\" filter=\"url(#f)\"/>"
        )
    };
    v.push(
        Shot::new(
            g,
            "feimg-elem",
            "要素を指す feImage（use と同じ所に描くか）",
            100,
            100,
            &mk("<feImage href=\"#r\"/>"),
        )
        .reference(&format!("<defs>{r}</defs><use href=\"#r\"/>")),
    );
    v.push(
        Shot::new(
            g,
            "feimg-elem-xy-vs-use",
            "x・y を書いた feImage を use の x・y と比べる",
            100,
            100,
            &mk("<feImage href=\"#r\" x=\"30\" y=\"30\"/>"),
        )
        .reference(&format!("<defs>{r}</defs><use href=\"#r\" x=\"30\" y=\"30\"/>")),
    );
    v.push(
        Shot::new(g, "feimg-elem-xy-vs-clip", "x・y を書いた feImage を「部分領域で切るだけ」と比べる", 100, 100, &mk("<feImage href=\"#r\" x=\"15\" y=\"15\"/>"))
            .reference(&format!("<defs>{r}<clipPath id=\"c\"><rect x=\"15\" y=\"15\" width=\"85\" height=\"85\"/></clipPath></defs><use href=\"#r\" clip-path=\"url(#c)\"/>")),
    );
    let rt =
        "<rect id=\"r\" x=\"10\" y=\"10\" width=\"20\" height=\"20\" fill=\"#2060a0\" transform=\"rotate(20 20 20)\"/>";
    v.push(
        Shot::new(g, "feimg-elem-transform", "変形を持つ要素を指す feImage（use と比べる）", 100, 100,
            &format!("<defs>{rt}<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feImage href=\"#r\"/></filter></defs><rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>"))
            .reference(&format!("<defs>{rt}</defs><use href=\"#r\"/>")),
    );
    let el =
        "<g transform=\"translate(20 0)\"><rect width=\"100\" height=\"100\" fill=\"#ffcc00\" filter=\"url(#f)\"/></g>";
    v.push(
        Shot::new(g, "feimg-elem-under-transform", "変形の下の要素の filter の feImage（参照先は filter を持つ要素の座標で描くか）", 100, 100,
            &format!("<defs>{r}<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feImage href=\"#r\"/></filter></defs>{el}"))
            .reference(&format!("<defs>{r}</defs><use href=\"#r\" transform=\"translate(20 0)\"/>")),
    );
    // data: の画像（resvg は Kura の設定で画像を描かない）。<image> と比べる
    let px: Vec<[u8; 4]> = vec![[255, 0, 0, 255], [0, 128, 0, 255], [0, 0, 255, 255], [255, 204, 0, 255]];
    let url = png_data_url(2, 2, &px);
    // 置き方（画像の左上・縦横の倍率）と、見える部分の画素の矩形（この外は端の画素で延ばす）
    for (name, par, place, rect) in [
        ("feimg-data-meet", "xMidYMid meet", (25.0, 20.0, 15.0, 15.0), (0, 0, 1, 1)),
        ("feimg-data-slice", "xMinYMin slice", (10.0, 20.0, 30.0, 30.0), (0, 0, 1, 0)),
        ("feimg-data-none", "none", (10.0, 20.0, 30.0, 15.0), (0, 0, 1, 1)),
    ] {
        v.push(
            Shot::new(g, name, "data: の画像の feImage を同じ部分領域の <image> と比べる", 100, 100,
                &format!("<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feImage href=\"{url}\" x=\"10\" y=\"20\" width=\"60\" height=\"30\" preserveAspectRatio=\"{par}\"/></filter></defs>\
                  <rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>"))
                .reference(&format!("<image href=\"{url}\" x=\"10\" y=\"20\" width=\"60\" height=\"30\" preserveAspectRatio=\"{par}\"/>"))
                .model("Mitchell（B = C = 1/3）の三次の核・見える部分の画素の外は端で延ばす", pix(mitchell_2x2(&px, place, rect))),
        );
    }
    // feTile：入力の部分領域を基準のタイルにする
    let body = "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"64\" color-interpolation-filters=\"sRGB\">\
                <feFlood flood-color=\"#2060a0\" x=\"5\" y=\"7\" width=\"10\" height=\"6\" result=\"a\"/>\
                <feFlood flood-color=\"#ffcc00\" x=\"5\" y=\"7\" width=\"4\" height=\"3\" result=\"b\"/>\
                <feMerge x=\"5\" y=\"7\" width=\"10\" height=\"6\"><feMergeNode in=\"a\"/><feMergeNode in=\"b\"/></feMerge>\
                <feTile/></filter></defs><rect width=\"64\" height=\"64\" filter=\"url(#f)\"/>";
    let tile = Im::new(64, 64).map(|x, y, _| {
        let (tx, ty) = ((x as i64 - 5).rem_euclid(10), (y as i64 - 7).rem_euclid(6));
        let c = if tx < 4 && ty < 3 { hex("#ffcc00", 1.0) } else { col() };
        crate::probe_m4::pmc(c)
    });
    v.push(
        Shot::new(g, "fetile-basic", "feTile（基準のタイルは入力の部分領域）", 64, 64, body)
            .model("入力の部分領域を基準のタイルにし、feTile の既定の部分領域は filter の領域", pix(tile)),
    );
    v
}

/// 2 × 2 の不透明の画像を Mitchell の核（B = C = 1/3）で拡大して部分領域（10, 20, 60, 30）に置いた絵。
/// `place` は画像の左上と縦横の倍率、`rect` は見える部分の画素の矩形（i0, j0, i1, j1。両端を含む）。
fn mitchell_2x2(src: &[[u8; 4]], place: (f64, f64, f64, f64), rect: (i64, i64, i64, i64)) -> Im {
    let k = |x: f64| {
        let (b, c) = (1.0 / 3.0, 1.0 / 3.0);
        let x = x.abs();
        if x < 1.0 {
            ((12.0 - 9.0 * b - 6.0 * c) * x * x * x + (-18.0 + 12.0 * b + 6.0 * c) * x * x + (6.0 - 2.0 * b)) / 6.0
        } else if x < 2.0 {
            ((-b - 6.0 * c) * x * x * x
                + (6.0 * b + 30.0 * c) * x * x
                + (-12.0 * b - 48.0 * c) * x
                + (8.0 * b + 24.0 * c))
                / 6.0
        } else {
            0.0
        }
    };
    let (x0, y0, sx, sy) = place;
    let (i0, j0, i1, j1) = rect;
    Im::new(100, 100).map(|x, y, _| {
        let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
        // 部分領域と画像の両方の内だけ
        if !(10.0..70.0).contains(&fx)
            || !(20.0..50.0).contains(&fy)
            || fx < x0
            || fx > x0 + 2.0 * sx
            || fy < y0
            || fy > y0 + 2.0 * sy
        {
            return [0.0; 4];
        }
        let (u, v) = ((fx - x0) / sx - 0.5, (fy - y0) / sy - 0.5);
        let mut acc = [0.0; 3];
        for j in (v.floor() as i64 - 1)..=(v.floor() as i64 + 2) {
            for i in (u.floor() as i64 - 1)..=(u.floor() as i64 + 2) {
                let w = k(u - i as f64) * k(v - j as f64);
                let p = src[(j.clamp(j0, j1) * 2 + i.clamp(i0, i1)) as usize];
                for (a, c) in acc.iter_mut().zip(p) {
                    *a += w * f64::from(c);
                }
            }
        }
        [acc[0].round().clamp(0.0, 255.0), acc[1].round().clamp(0.0, 255.0), acc[2].round().clamp(0.0, 255.0), 255.0]
    })
}

// ---- B11・B13 CSS の関数 ----

fn css_shots() -> Vec<Shot> {
    let g = "B11 CSS の関数";
    let mut v = Vec::new();
    let content = "<rect x=\"25\" y=\"25\" width=\"50\" height=\"50\" fill=\"rgb(200,120,40)\"/><rect x=\"40\" y=\"40\" width=\"20\" height=\"20\" fill=\"rgb(40,160,220)\" fill-opacity=\"0.5\"/>";
    let css = |f: &str| format!("<g style=\"filter: {f}\">{content}</g>");
    let svg_f = |cs: &str, prims: &str| {
        format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\" {cs}>{prims}</filter></defs><g filter=\"url(#f)\">{content}</g>"
        )
    };
    let gm = |a: f64| {
        let b = 1.0 - a;
        format!(
            "{} {} {} 0 0 {} {} {} 0 0 {} {} {} 0 0 0 0 0 1 0",
            0.2126 + 0.7874 * b,
            0.7152 - 0.7152 * b,
            0.0722 - 0.0722 * b,
            0.2126 - 0.2126 * b,
            0.7152 + 0.2848 * b,
            0.0722 - 0.0722 * b,
            0.2126 - 0.2126 * b,
            0.7152 - 0.7152 * b,
            0.0722 + 0.9278 * b
        )
    };
    let sm = |a: f64| {
        let b = 1.0 - a;
        format!(
            "{} {} {} 0 0 {} {} {} 0 0 {} {} {} 0 0 0 0 0 1 0",
            0.393 + 0.607 * b,
            0.769 - 0.769 * b,
            0.189 - 0.189 * b,
            0.349 - 0.349 * b,
            0.686 + 0.314 * b,
            0.168 - 0.168 * b,
            0.272 - 0.272 * b,
            0.534 - 0.534 * b,
            0.131 + 0.869 * b
        )
    };
    let cases: Vec<(&'static str, String, String)> = vec![
        ("css-grayscale", "grayscale(0.7)".into(), format!("<feColorMatrix type=\"matrix\" values=\"{}\"/>", gm(0.7))),
        ("css-sepia", "sepia(0.6)".into(), format!("<feColorMatrix type=\"matrix\" values=\"{}\"/>", sm(0.6))),
        ("css-saturate", "saturate(2)".into(), "<feColorMatrix type=\"saturate\" values=\"2\"/>".into()),
        ("css-hue-rotate", "hue-rotate(90deg)".into(), "<feColorMatrix type=\"hueRotate\" values=\"90\"/>".into()),
        (
            "css-invert",
            "invert(0.8)".into(),
            "<feComponentTransfer><feFuncR type=\"table\" tableValues=\"0.8 0.2\"/><feFuncG type=\"table\" tableValues=\"0.8 0.2\"/><feFuncB type=\"table\" tableValues=\"0.8 0.2\"/></feComponentTransfer>".into(),
        ),
        ("css-opacity", "opacity(0.5)".into(), "<feComponentTransfer><feFuncA type=\"table\" tableValues=\"0 0.5\"/></feComponentTransfer>".into()),
        (
            "css-brightness",
            "brightness(1.5)".into(),
            "<feComponentTransfer><feFuncR type=\"linear\" slope=\"1.5\"/><feFuncG type=\"linear\" slope=\"1.5\"/><feFuncB type=\"linear\" slope=\"1.5\"/></feComponentTransfer>".into(),
        ),
        (
            "css-contrast",
            "contrast(1.5)".into(),
            "<feComponentTransfer><feFuncR type=\"linear\" slope=\"1.5\" intercept=\"-0.25\"/><feFuncG type=\"linear\" slope=\"1.5\" intercept=\"-0.25\"/><feFuncB type=\"linear\" slope=\"1.5\" intercept=\"-0.25\"/></feComponentTransfer>".into(),
        ),
        ("css-blur", "blur(3px)".into(), "<feGaussianBlur stdDeviation=\"3\"/>".into()),
    ];
    for (name, f, prims) in cases {
        v.push(
            Shot::new(g, name, "CSS の関数を sRGB の同じ式の SVG と比べる", 100, 100, &css(&f))
                .reference(&svg_f(SRGB, &prims)),
        );
    }
    v.push(
        Shot::new(g, "css-blur-vs-linear", "CSS の blur を linearRGB の SVG と比べる", 100, 100, &css("blur(3px)"))
            .reference(&svg_f("", "<feGaussianBlur stdDeviation=\"3\"/>")),
    );
    let ds = |sd: &str| {
        format!(
            "<feGaussianBlur in=\"SourceAlpha\" stdDeviation=\"{sd}\"/><feOffset dx=\"4\" dy=\"6\" result=\"o\"/><feFlood flood-color=\"rgb(0,80,0)\"/>\
             <feComposite in2=\"o\" operator=\"in\"/><feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>"
        )
    };
    v.push(
        Shot::new(
            g,
            "css-drop-shadow-s4",
            "drop-shadow(4px 6px 4px) を σ 4 の SVG と比べる",
            100,
            100,
            &css("drop-shadow(4px 6px 4px rgb(0,80,0))"),
        )
        .reference(&svg_f(SRGB, &ds("4"))),
    );
    v.push(
        Shot::new(
            g,
            "css-drop-shadow-s2",
            "drop-shadow(4px 6px 4px) を σ 2（半径の半分）の SVG と比べる",
            100,
            100,
            &css("drop-shadow(4px 6px 4px rgb(0,80,0))"),
        )
        .reference(&svg_f(SRGB, &ds("2"))),
    );
    v.push(
        Shot::new(g, "css-chain", "grayscale(1) blur(2px) の並び", 100, 100, &css("grayscale(1) blur(2px)")).reference(
            &svg_f(
                SRGB,
                &format!("<feColorMatrix type=\"matrix\" values=\"{}\"/><feGaussianBlur stdDeviation=\"2\"/>", gm(1.0)),
            ),
        ),
    );
    let mixed = format!(
        "<defs><filter id=\"g\" {BIG} {SRGB}><feOffset dx=\"10\" dy=\"0\"/></filter></defs><g style=\"filter: url(#g) blur(2px)\">{content}</g>"
    );
    let mixed_ref = format!(
        "<defs><filter id=\"g\" {BIG} {SRGB}><feOffset dx=\"10\" dy=\"0\"/></filter>\
         <filter id=\"h\" filterUnits=\"userSpaceOnUse\" x=\"-100\" y=\"-100\" width=\"300\" height=\"300\" {SRGB}><feGaussianBlur stdDeviation=\"2\"/></filter></defs>\
         <g filter=\"url(#h)\"><g filter=\"url(#g)\">{content}</g></g>"
    );
    v.push(
        Shot::new(g, "css-url-then-func", "url と関数の並び（入れ子の filter と比べる）", 100, 100, &mixed)
            .reference(&mixed_ref),
    );
    v
}

// ---- B14 色の式（行列・転送の丸め） ----

/// 乗算しない色を 8 ビットに丸めてから乗算し直す（乗算を外す段で 8 ビットに丸める候補）。
fn unpm8(im: &Im) -> Im {
    im.map(|_, _, v| {
        let a = v[3] / 255.0;
        if a <= 0.0 {
            return [0.0; 4];
        }
        let u = |c: f64| (c / a).round().clamp(0.0, 255.0) * a;
        [u(v[0]), u(v[1]), u(v[2]), v[3]]
    })
}

fn color_shots() -> Vec<Shot> {
    let g = "B14 色の式";
    let mut v = Vec::new();
    let cols: Vec<(R, Px)> =
        (0..256i64).map(|i| ((i, 0, i + 1, 8), [i as f64, (255 - i) as f64, ((i * 3) % 256) as f64, 0.6])).collect();
    let src = rects(256, 8, &cols);
    let body = |prim: &str| {
        let mut s = format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"256\" height=\"8\" {SRGB}>{prim}</filter></defs><g filter=\"url(#f)\">"
        );
        for i in 0..256 {
            s += &format!(
                "<rect x=\"{i}\" width=\"1\" height=\"8\" fill=\"rgb({i},{},{})\" fill-opacity=\"0.6\"/>",
                255 - i,
                (i * 3) % 256
            );
        }
        s + "</g>"
    };
    let both = |s: Shot, f: &dyn Fn(&Im) -> Im| {
        s.model("乗算を外して f64", pix(f(&src)))
            .model("乗算を外して 8 ビットに丸める", pix(f(&unpm8(&src))))
            .sample("i=10", 10, 4)
            .sample("i=100", 100, 4)
            .sample("i=200", 200, 4)
    };
    v.push(both(
        Shot::new(
            g,
            "color-saturate",
            "feColorMatrix saturate 0.3（α 0.6）",
            256,
            8,
            &body("<feColorMatrix type=\"saturate\" values=\"0.3\"/>"),
        ),
        &|im| color_matrix(im, &saturate_m(0.3)),
    ));
    v.push(both(
        Shot::new(
            g,
            "color-hue",
            "feColorMatrix hueRotate 90（α 0.6）",
            256,
            8,
            &body("<feColorMatrix type=\"hueRotate\" values=\"90\"/>"),
        ),
        &|im| color_matrix(im, &hue_m(90.0)),
    ));
    // 色のある feColorMatrix を linearRGB の中で（乗算を外して f64 で linear にし、行列をかけて f64 で戻すか）
    for (name, op) in [("color-saturate-lin", 0.6), ("color-saturate-lin-opaque", 1.0)] {
        let cols: Vec<(R, Px)> =
            (0..256i64).map(|i| ((i, 0, i + 1, 8), [i as f64, (255 - i) as f64, ((i * 3) % 256) as f64, op])).collect();
        let src = rects(256, 8, &cols);
        let mut body = "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"256\" height=\"8\"><feColorMatrix type=\"saturate\" values=\"0.2\"/></filter></defs><g filter=\"url(#f)\">".to_string();
        for i in 0..256 {
            body += &format!(
                "<rect x=\"{i}\" width=\"1\" height=\"8\" fill=\"rgb({i},{},{})\" fill-opacity=\"{op}\"/>",
                255 - i,
                (i * 3) % 256
            );
        }
        body += "</g>";
        v.push(
            Shot::new(g, name, "linearRGB の中の feColorMatrix saturate 0.2（色のある 256 色）", 256, 8, &body)
                .model(
                    "乗算を外して f64 で linear・行列・f64 で戻して 1 度だけ丸める",
                    pix(color_matrix_lin(&src, &saturate_m(0.2))),
                )
                .model("sRGB のまま", pix(color_matrix(&src, &saturate_m(0.2))))
                .sample("i=40", 40, 4)
                .sample("i=200", 200, 4),
        );
    }
    let tfs = [
        Tf::Table(vec![0.0, 0.5, 1.0, 0.2]),
        Tf::Discrete(vec![0.2, 0.8, 0.4]),
        Tf::Gamma(1.5, 2.2, 0.1),
        Tf::Linear(0.8, 0.1),
    ];
    let prim = "<feComponentTransfer><feFuncR type=\"table\" tableValues=\"0 0.5 1 0.2\"/><feFuncG type=\"discrete\" tableValues=\"0.2 0.8 0.4\"/>\
                <feFuncB type=\"gamma\" amplitude=\"1.5\" exponent=\"2.2\" offset=\"0.1\"/><feFuncA type=\"linear\" slope=\"0.8\" intercept=\"0.1\"/></feComponentTransfer>";
    v.push(
        both(
            Shot::new(
                g,
                "color-transfer",
                "feComponentTransfer の table・discrete・gamma・linear（α 0.6）",
                256,
                8,
                &body(prim),
            ),
            &|im| transfer(im, &tfs),
        )
        .model("8 ビットの表（値 × 255 を切り捨て・四捨五入した添字）", pix(transfer8(&src, &tfs, false))),
    );
    let tf_id = [Tf::Id, Tf::Id, Tf::Id, Tf::Linear(1.0, 0.0)];
    v.push(both(
        Shot::new(
            g,
            "color-transfer-id",
            "恒等の feComponentTransfer（乗算を外す往復の丸め。α 0.6）",
            256,
            8,
            &body("<feComponentTransfer><feFuncA type=\"linear\" slope=\"1\"/></feComponentTransfer>"),
        ),
        &|im| transfer(im, &tf_id),
    ));
    v
}

// ---- B12 displacement・B14 端数 ----

fn misc_shots() -> Vec<Shot> {
    let g = "B12・B14 displacement と端数";
    let mut v = Vec::new();
    // 縦の縞（4 画素ごと）
    let stripes = "<g>".to_string()
        + &(0..16)
            .map(|i| {
                format!(
                    "<rect x=\"{}\" y=\"0\" width=\"4\" height=\"64\" fill=\"{}\"/>",
                    i * 4,
                    if i % 2 == 0 { "#2060a0" } else { "#ffcc00" }
                )
            })
            .collect::<String>()
        + "</g>";
    let src = rects(
        64,
        64,
        &(0..16)
            .map(|i| ((i * 4, 0, i * 4 + 4, 64), if i % 2 == 0 { col() } else { hex("#ffcc00", 1.0) }))
            .collect::<Vec<_>>(),
    );
    let map = |cs: &str, op: &str| {
        format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"64\" height=\"64\" {cs}>\
             <feFlood flood-color=\"rgb(191,64,0)\" flood-opacity=\"{op}\" result=\"m\"/>\
             <feDisplacementMap in=\"SourceGraphic\" in2=\"m\" scale=\"8\" xChannelSelector=\"R\" yChannelSelector=\"G\"/></filter></defs>\
             <g filter=\"url(#f)\">{stripes}</g>"
        )
    };
    let m = flood(64, 64, (0, 0, 64, 64), [191.0, 64.0, 0.0, 1.0]);
    v.push(
        Shot::new(g, "disp-flood-srgb", "一様な地図（r 0.75・g 0.25）で scale 8（sRGB）", 64, 64, &map(SRGB, "1"))
            .model("最近傍（⌊x + 0.5 + ずれ⌋）", pix(displace(&src, &m, 8.0, 0, 1, false)))
            .model("round(x + ずれ)（.5 ちょうどだけ違う）", pix(displace(&src, &m, 8.0, 0, 1, true))),
    );
    let ml = convert(&m, s2l, true);
    v.push(
        Shot::new(g, "disp-flood-lin", "同じ地図で linearRGB（地図の色を linear にして読むか）", 64, 64, &map("", "1"))
            .model(
                "入力と地図を linear の 8 ビットの面にして最近傍で引き、浮動小数で戻す（ADR-198 (1)(d)）",
                pix(convert_float(
                    &displace(&convert_float(&src, s2l), &convert_float(&m, s2l), 8.0, 0, 1, false),
                    l2s,
                )),
            )
            .model("地図を linear にして最近傍", pix(displace(&src, &ml, 8.0, 0, 1, false)))
            .model("地図はそのまま・最近傍", pix(displace(&src, &m, 8.0, 0, 1, false))),
    );
    let mh = flood(64, 64, (0, 0, 64, 64), [191.0, 64.0, 0.0, 0.5]);
    let mh_pm = mh.map(|_, _, p| [p[0], p[1], p[2], 255.0]);
    v.push(
        Shot::new(
            g,
            "disp-map-alpha",
            "地図の α 0.5（乗算しない色で読むか、乗算済みのまま読むか）",
            64,
            64,
            &map(SRGB, "0.5"),
        )
        .model("乗算しない色", pix(displace(&src, &mh, 8.0, 0, 1, false)))
        .model("乗算済みのまま", pix(displace(&src, &mh_pm, 8.0, 0, 1, false))),
    );
    let body = format!(
        "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"32\" height=\"32\" {SRGB}>\
         <feFlood flood-color=\"rgb(191,64,0)\" result=\"m\"/>\
         <feDisplacementMap in=\"SourceGraphic\" in2=\"m\" scale=\"8\" xChannelSelector=\"R\" yChannelSelector=\"G\"/></filter></defs>\
         <g transform=\"scale(2)\" filter=\"url(#f)\">{}</g>",
        (0..8)
            .map(|i| format!("<rect x=\"{}\" y=\"0\" width=\"2\" height=\"32\" fill=\"{}\"/>", i * 4, "#2060a0"))
            .collect::<String>()
            + &(0..8)
                .map(|i| format!("<rect x=\"{}\" y=\"0\" width=\"2\" height=\"32\" fill=\"#ffcc00\"/>", i * 4 + 2))
                .collect::<String>()
    );
    v.push(
        Shot::new(g, "disp-scale2", "scale(2) の下の scale 8（描く先で 16 か）", 64, 64, &body)
            .model("描く先で 16・切り捨て", pix(displace(&src, &m, 16.0, 0, 1, false))),
    );
    // 傾きの源（列ごとに α を変える）で、ずらしの丸めを見る
    let ramp_src = rects(
        40,
        4,
        &(0..40).map(|i| ((i, 0, i + 1, 4), [0.0, 0.0, 255.0, (i * 6 + 10) as f64 / 255.0])).collect::<Vec<_>>(),
    );
    let ramp_body = |m: u32, sc: u32| {
        format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"40\" height=\"4\" {SRGB}>\
             <feFlood flood-color=\"rgb({m},128,0)\" result=\"m\"/><feDisplacementMap in=\"SourceGraphic\" in2=\"m\" scale=\"{sc}\" xChannelSelector=\"R\" yChannelSelector=\"G\"/></filter></defs>\
             <g filter=\"url(#f)\">{}</g>",
            (0..40)
                .map(|i| format!(
                    "<rect x=\"{i}\" width=\"1\" height=\"4\" fill=\"rgb(0,0,255)\" fill-opacity=\"{:.6}\"/>",
                    (i * 6 + 10) as f64 / 255.0
                ))
                .collect::<String>()
        )
    };
    for (name, m, sc) in [
        ("disp-ramp-0.51", 160u32, 4u32),
        ("disp-ramp-0.20", 140, 4),
        ("disp-ramp-neg0.86", 100, 8),
        ("disp-ramp-2.27", 200, 8),
    ] {
        let map = flood(40, 4, (0, 0, 40, 4), [m as f64, 128.0, 0.0, 1.0]);
        v.push(
            Shot::new(g, name, "一様な地図で端数のずらし（ずらした画素の中心の最近傍か）", 40, 4, &ramp_body(m, sc))
                .model(
                    "ずらした中心の最近傍（⌊x + 0.5 + ずれ⌋）",
                    pix(displace(&ramp_src, &map, sc as f64, 0, 1, false)),
                )
                .model("round(x + ずれ)（.5 ちょうどだけ違う）", pix(displace(&ramp_src, &map, sc as f64, 0, 1, true))),
        );
    }
    // 端数のずらし
    for (name, dx) in
        [("frac-offset-0.5", 0.5), ("frac-offset-0.25", 0.25), ("frac-offset-0.75", 0.75), ("frac-offset-neg0.5", -0.5)]
    {
        let body = on_rect(&filt(&format!("{BIG} {SRGB}"), &format!("<feOffset dx=\"{dx}\" dy=\"0\"/>")), "#2060a0");
        v.push(
            Shot::new(g, name, "端数の feOffset", 100, 100, &body)
                .model("整数（⌊dx + 0.5⌋）でずらす", pix(offset(&src_rect(), (dx + 0.5f64).floor() as i64, 0)))
                .model("双線形", pix(offset_bilinear(&src_rect(), dx, 0.0)))
                .model("四捨五入", pix(offset(&src_rect(), dx.round() as i64, 0)))
                .model("切り捨て", pix(offset(&src_rect(), dx.floor() as i64, 0)))
                .sample("左の縁", 30, 50)
                .sample("右の縁", 70, 50),
        );
    }
    let body = on_rect(
        &filt(&format!("{BIG} {SRGB}"), "<feDropShadow dx=\"2.5\" dy=\"0\" stdDeviation=\"1\" flood-color=\"black\"/>"),
        "#2060a0",
    );
    v.push(Shot::new(g, "frac-dropshadow", "端数の feDropShadow のずらし", 100, 100, &body));
    // arithmetic の頭打ちと丸め
    let body = on_rect(
        &filt(
            &format!("{BIG} {SRGB}"),
            "<feFlood flood-color=\"rgb(255,128,0)\" flood-opacity=\"0.6\" result=\"b\"/><feComposite in=\"SourceGraphic\" in2=\"b\" operator=\"arithmetic\" k1=\"0.5\" k2=\"0.5\" k3=\"0.5\" k4=\"0.1\"/>",
        ),
        "#2060a0",
    );
    let fl = rects(100, 100, &[((-100, -100, 200, 200), [255.0, 128.0, 0.0, 0.6])]);
    let fl_big = clip(&fl, (-100, -100, 200, 200));
    let a = arithmetic(&src_rect(), &fl_big, [0.5, 0.5, 0.5, 0.1]);
    let a_noclamp = {
        let (s, b) = (src_rect(), fl_big.clone());
        s.map(|x, y, i1| {
            let i2 = b.p[y * b.w + x];
            let mut o = [0.0; 4];
            for c in 0..4 {
                let (p, q) = (i1[c] / 255.0, i2[c] / 255.0);
                o[c] = (0.5 * p * q + 0.5 * p + 0.5 * q + 0.1).clamp(0.0, 1.0) * 255.0;
            }
            o
        })
    };
    v.push(
        Shot::new(g, "frac-arith", "arithmetic（0〜1 に切り、色は α を超えないか）", 100, 100, &body)
            .model("色を α で切る", pix(a))
            .model("色を切らない", pix(a_noclamp))
            .sample("中", 50, 50)
            .sample("外（flood だけ）", 10, 10),
    );
    // 色が α を超える状態は透明の地の上では見えないので、黒の地に重ねる
    let body = on_rect(
        &filt(
            &format!("{BIG} {SRGB}"),
            "<feFlood flood-color=\"rgb(51,51,51)\" flood-opacity=\"0.5\" result=\"a\"/><feComposite in=\"a\" in2=\"a\" operator=\"arithmetic\" k2=\"-1\" k4=\"1\" result=\"r\"/>\
             <feFlood flood-color=\"black\" result=\"k\"/><feMerge><feMergeNode in=\"k\"/><feMergeNode in=\"r\"/></feMerge>",
        ),
        "#2060a0",
    );
    let fa = rects(100, 100, &[((-10, -10, 110, 110), [51.0, 51.0, 51.0, 0.5])]);
    let black = Im::new(100, 100).map(|_, _, _| [0.0, 0.0, 0.0, 255.0]);
    // filter の領域（BIG）はキャンバスの全体を覆う
    let neg = over_im(&black, &arithmetic(&fa, &fa, [0.0, -1.0, 0.0, 1.0]));
    let neg_noclamp = over_im(
        &black,
        &fa.map(|_, _, i1| {
            let mut o = [0.0; 4];
            for c in 0..4 {
                o[c] = (1.0 - i1[c] / 255.0).clamp(0.0, 1.0) * 255.0;
            }
            o
        }),
    );
    v.push(
        Shot::new(
            g,
            "frac-arith-color-over-alpha",
            "arithmetic で色が α を超える（k2 = −1・k4 = 1。黒の地に重ねて見る）",
            100,
            100,
            &body,
        )
        .model("色を α で切る", pix(neg))
        .model("色を切らない", pix(neg_noclamp))
        .sample("中", 50, 50),
    );
    let _ = alpha_of(&Im::new(1, 1));
    v
}

// ---- そのほか（照らしの基準の絵） ----

fn other_shots() -> Vec<Shot> {
    let g = "B15〜B21 そのほか";
    let mut v = Vec::new();
    let a =
        on_rect(&filt(&format!("{BIG} {SRGB} filterRes=\"10\""), "<feGaussianBlur stdDeviation=\"3\"/>"), "#2060a0");
    let b = on_rect(&filt(&format!("{BIG} {SRGB}"), "<feGaussianBlur stdDeviation=\"3\"/>"), "#2060a0");
    v.push(Shot::new(g, "filterres-vs-none", "filterRes=\"10\"（書かない形と比べる）", 100, 100, &a).reference(&b));
    let clip_f = "<defs><filter id=\"f\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"><feOffset dx=\"20\" dy=\"0\"/></filter>\
                  <clipPath id=\"c\"><rect x=\"20\" y=\"20\" width=\"30\" height=\"30\" filter=\"url(#f)\"/></clipPath></defs>\
                  <rect width=\"100\" height=\"100\" fill=\"#2060a0\" clip-path=\"url(#c)\"/>";
    let clip_n = "<defs><clipPath id=\"c\"><rect x=\"20\" y=\"20\" width=\"30\" height=\"30\"/></clipPath></defs>\
                  <rect width=\"100\" height=\"100\" fill=\"#2060a0\" clip-path=\"url(#c)\"/>";
    v.push(
        Shot::new(
            g,
            "clip-child-filter",
            "clipPath の子の filter（形に効かないか。filter のない clipPath と比べる）",
            100,
            100,
            clip_f,
        )
        .reference(clip_n),
    );
    v
}

pub(crate) fn shots() -> Vec<Shot> {
    let mut v = blur_shots();
    v.extend(lin_shots());
    v.extend(region_shots());
    v.extend(surface_shots());
    v.extend(turb_shots());
    v.extend(morph_conv_shots());
    v.extend(light_shots());
    v.extend(image_shots());
    v.extend(css_shots());
    v.extend(misc_shots());
    v.extend(color_shots());
    v.extend(other_shots());
    v
}

// ---- 点の試し ----

fn pt(
    group: &'static str,
    name: &'static str,
    what: &'static str,
    body: &str,
    yes: [u8; 3],
    no: [u8; 3],
    point: (u32, u32),
) -> Probe {
    Probe { group, name, what, body: svg(body), yes, no, point }
}

/// 緑の rect（10..90）に filter を掛けて、描かれるか（緑）を見る。
fn green_with(group: &'static str, name: &'static str, what: &'static str, defs: &str, filter_ref: &str) -> Probe {
    pt(
        group,
        name,
        what,
        &format!(
            "<defs>{defs}</defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" filter=\"{filter_ref}\"/>"
        ),
        GREEN,
        RED,
        (50, 50),
    )
}

/// 前のプリミティブの結果（青の上の 50% の赤 = 紫）か SourceGraphic（緑）かを見る点の試し。
fn prev(group: &'static str, name: &'static str, what: &'static str, inp: &str) -> Probe {
    pt(
        group,
        name,
        what,
        &format!(
            "<defs><filter id=\"f\" {BIG} {SRGB}><feFlood flood-color=\"blue\" result=\"bg\"/><feFlood flood-color=\"red\" flood-opacity=\"0.5\"/>\
             <feOffset in=\"{inp}\" dx=\"0\" result=\"x\"/><feMerge><feMergeNode in=\"bg\"/><feMergeNode in=\"x\"/></feMerge></filter></defs>\
             <rect x=\"25\" y=\"25\" width=\"50\" height=\"50\" fill=\"green\" filter=\"url(#f)\"/>"
        ),
        [128, 0, 127],
        [0, 128, 0],
        (50, 50),
    )
}

pub(crate) fn points() -> Vec<Probe> {
    let br = "B8 壊れた filter";
    let bg = "B9 BackgroundImage など";
    let rg = "B4 領域";
    let ot = "B2・B6・B16〜B20 そのほか";
    let fx = |p: &str| format!("<filter id=\"f\" {BIG}>{p}</filter>");
    let fxs = |p: &str| format!("<filter id=\"f\" {BIG} {SRGB}>{p}</filter>");
    // 中心（既定の target）だけ 1 の核
    let ident = |ox: usize, oy: usize| {
        let mut k = vec!["0"; ox * oy];
        k[(oy / 2) * ox + ox / 2] = "1";
        format!("<feConvolveMatrix order=\"{ox} {oy}\" kernelMatrix=\"{}\"/>", k.join(" "))
    };
    let mut v = vec![
        green_with(br, "broken-missing-url", "参照先のない url（描くか）", "", "url(#nope)"),
        green_with(br, "broken-not-filter", "filter でない要素を指す url", "<rect id=\"f\" width=\"1\" height=\"1\"/>", "url(#f)"),
        green_with(br, "broken-empty-filter", "プリミティブのない filter（透明になるか）", "<filter id=\"f\"/>", "url(#f)"),
        green_with(br, "broken-unknown-prim", "知らないプリミティブだけの filter", &fx("<feFoo/>"), "url(#f)"),
        green_with(br, "broken-unknown-plus-offset", "知らないプリミティブ ＋ feOffset", &fx("<feFoo/><feOffset dx=\"0\"/>"), "url(#f)"),
        green_with(br, "broken-in-unknown", "in に知らない名前（既定の入力になるか）", &fx("<feOffset in=\"nope\" dx=\"0\"/>"), "url(#f)"),
        pt(
            br,
            "broken-in-later",
            "in が後ろの result を指す（緑なら既定の入力、赤なら後ろの結果）",
            &format!("<defs>{}</defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" filter=\"url(#f)\"/>", fx("<feOffset in=\"later\" dx=\"0\" result=\"x\"/><feFlood flood-color=\"red\" result=\"later\"/><feMerge><feMergeNode in=\"x\"/></feMerge>")),
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            br,
            "broken-result-dup",
            "同じ result の名前が 2 つ（緑なら後の方を使う）",
            &format!("<defs>{}</defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"blue\" filter=\"url(#f)\"/>", fx("<feFlood flood-color=\"red\" result=\"a\"/><feFlood flood-color=\"green\" result=\"a\"/><feOffset in=\"a\" dx=\"0\"/>")),
            GREEN,
            RED,
            (50, 50),
        ),
        green_with(br, "broken-blur-bad", "stdDeviation=\"abc\"", &fx("<feGaussianBlur stdDeviation=\"abc\"/>"), "url(#f)"),
        green_with(br, "broken-blur-neg", "stdDeviation=\"-1\"", &fx("<feGaussianBlur stdDeviation=\"-1\"/>"), "url(#f)"),
        green_with(br, "broken-blur-zero", "stdDeviation=\"0\"（入力をそのまま通すか）", &fx("<feGaussianBlur stdDeviation=\"0\"/>"), "url(#f)"),
        green_with(br, "broken-blur-zero-x", "stdDeviation=\"0 3\"（片方 0）", &fx("<feGaussianBlur stdDeviation=\"0 3\"/>"), "url(#f)"),
        pt(
            br,
            "broken-flood-bad-color",
            "flood-color=\"nope\"（黒になるか）",
            &format!("<defs>{}</defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" filter=\"url(#f)\"/>", fx("<feFlood flood-color=\"nope\"/>")),
            BLACK,
            GREEN,
            (50, 50),
        ),
        green_with(br, "broken-filter-display-none", "display:none の filter の要素も使うか", "<filter id=\"f\" style=\"display:none\"><feOffset dx=\"0\"/></filter>", "url(#f)"),
        pt(
            br,
            "broken-url-and-func",
            "参照先のない url と関数の並び（関数が効けば invert の色で「効く」、並び全体を捨てるなら緑）",
            "<rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" style=\"filter: url(#nope) invert(1)\"/>",
            [255, 127, 255],
            GREEN,
            (50, 50),
        ),
        pt(
            br,
            "broken-url-nonfilter-and-func",
            "filter でない要素を指す url と関数の並び（関数が効けば invert の色で「効く」、並び全体を捨てるなら緑）",
            "<defs><rect id=\"nf\" width=\"1\" height=\"1\"/></defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" style=\"filter: url(#nf) invert(1)\"/>",
            [255, 127, 255],
            GREEN,
            (50, 50),
        ),
        pt(
            br,
            "broken-func-then-url",
            "関数のあとの参照先のない url（関数が効けば invert の色で「効く」、並び全体を捨てるなら緑）",
            "<rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" style=\"filter: invert(1) url(#nope)\"/>",
            [255, 127, 255],
            GREEN,
            (50, 50),
        ),
        pt(
            br,
            "broken-href-chain",
            "filter の href の鎖（緑ならプリミティブを受け継ぐ）",
            "<defs><filter id=\"b\"><feFlood flood-color=\"green\"/></filter><filter id=\"a\" href=\"#b\"/></defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"red\" filter=\"url(#a)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        green_with(br, "broken-morph-zero", "morphology の radius=\"0\"（入力をそのまま通すか）", &fx("<feMorphology radius=\"0\"/>"), "url(#f)"),
        green_with(br, "broken-morph-neg", "morphology の radius=\"-1\"", &fx("<feMorphology radius=\"-1\"/>"), "url(#f)"),
        green_with(br, "broken-conv-no-kernel", "kernelMatrix のない feConvolveMatrix", &fx("<feConvolveMatrix order=\"3\"/>"), "url(#f)"),
        green_with(br, "broken-conv-bad-count", "kernelMatrix の数が order² と合わない", &fx("<feConvolveMatrix order=\"3\" kernelMatrix=\"1 1 1\"/>"), "url(#f)"),
        green_with(br, "broken-conv-order0", "order=\"0\"", &fx("<feConvolveMatrix order=\"0\" kernelMatrix=\"1\"/>"), "url(#f)"),
        green_with(br, "conv-area-40000", "order=\"200\" の恒等の核（面積 40,000。sRGB。透明なら面積の上限で断る）", &fxs(&ident(200, 200)), "url(#f)"),
        green_with(br, "conv-area-256", "order=\"16\" の恒等の核（面積 256。sRGB。描くはず）", &fxs(&ident(16, 16)), "url(#f)"),
        green_with(br, "conv-area-255-3x85", "order=\"3 85\" の恒等の核（面積 255。描くはず）", &fxs(&ident(3, 85)), "url(#f)"),
        green_with(br, "conv-area-257-1x257", "order=\"1 257\" の恒等の核（面積 257。透明なら上限で断る）", &fxs(&ident(1, 257)), "url(#f)"),
        pt(
            br,
            "conv-area-289-lin",
            "linearRGB の中の order 17 の恒等の核（Chrome の崩れ：入力を linear に変えずに戻して (0,188,0) になるか）",
            &format!("<defs>{}</defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"rgb(0,128,0)\" filter=\"url(#f)\"/>", fx(&ident(17, 17))),
            [0, 188, 0],
            [0, 128, 0],
            (50, 50),
        ),
        green_with(br, "conv-divisor-neg", "中心 −1・divisor −1 の核（負の divisor も普通に求めるか）", &fxs("<feConvolveMatrix order=\"3\" kernelMatrix=\"0 0 0 0 -1 0 0 0 0\" divisor=\"-1\"/>"), "url(#f)"),
        pt(
            br,
            "conv-divisor-neg9",
            "すべて 1 の核と divisor −9（普通に求めれば負で透明。透明なら下の赤）",
            &format!(
                "<rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"red\"/><defs>{}</defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" filter=\"url(#f)\"/>",
                fxs("<feConvolveMatrix order=\"3\" kernelMatrix=\"1 1 1 1 1 1 1 1 1\" divisor=\"-9\"/>")
            ),
            RED,
            GREEN,
            (50, 50),
        ),
        green_with(br, "conv-area-289-srgb", "sRGB の order 17 の恒等の核（面積 289。透明なら面積の上限で断る）", &fxs(&ident(17, 17)), "url(#f)"),
        green_with(br, "conv-target-out", "targetX が order の外（透明か）", &fxs("<feConvolveMatrix order=\"3\" kernelMatrix=\"0 0 0 0 1 0 0 0 0\" targetX=\"5\"/>"), "url(#f)"),
        green_with(br, "ext-url-filter", "外のファイルを指す filter の url（filter なしで描くか）", "", "url(other.svg#f)"),
        green_with(br, "broken-turb-negfreq", "baseFrequency=\"-0.05\" の feTurbulence を in に使わない（filter 全体が壊れるか）", &fx("<feTurbulence baseFrequency=\"-0.05\" result=\"t\"/><feOffset in=\"SourceGraphic\" dx=\"0\"/>"), "url(#f)"),
        green_with(br, "broken-colormatrix-count", "values の数が 20 でない feColorMatrix", &fx("<feColorMatrix type=\"matrix\" values=\"1 0 0\"/>"), "url(#f)"),
        green_with(br, "broken-merge-empty", "feMergeNode のない feMerge", &fx("<feMerge/>"), "url(#f)"),
        green_with(br, "broken-image-missing", "参照先のない feImage", &fx("<feImage href=\"#nope\"/><feMerge><feMergeNode in=\"SourceGraphic\"/></feMerge>"), "url(#f)"),
        prev(bg, "bg-backgroundimage", "in=\"BackgroundImage\"（紫なら前の結果、緑なら SourceGraphic、青なら透明）", "BackgroundImage"),
        prev(bg, "bg-backgroundalpha", "in=\"BackgroundAlpha\"", "BackgroundAlpha"),
        prev(bg, "bg-fillpaint", "in=\"FillPaint\"", "FillPaint"),
        prev(bg, "bg-strokepaint", "in=\"StrokePaint\"", "StrokePaint"),
        prev(bg, "bg-unknown-name", "in に知らない名前", "nope"),
        prev(bg, "bg-wrong-case", "in=\"sourcegraphic\"（大文字と小文字）", "sourcegraphic"),
        prev(bg, "bg-self", "in が自分の result（前の結果か）", "x"),
        prev(bg, "bg-sourcegraphic", "in=\"SourceGraphic\"（比べる相手。緑になるはず）", "SourceGraphic"),
        pt(
            rg,
            "reg-empty-width",
            "filter の領域の幅 0（描かないか）",
            "<defs><filter id=\"f\" width=\"0\"><feOffset dx=\"0\"/></filter></defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" filter=\"url(#f)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            rg,
            "reg-empty-group-obb",
            "空の群に objectBoundingBox の feFlood（描かないか）",
            "<defs><filter id=\"f\"><feFlood flood-color=\"green\"/></filter></defs><g filter=\"url(#f)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            rg,
            "reg-empty-group-user",
            "空の群に userSpaceOnUse の feFlood（描くか）",
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feFlood flood-color=\"green\"/></filter></defs><g filter=\"url(#f)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            rg,
            "reg-line-obb",
            "高さ 0 の line（箱の高さ 0）に objectBoundingBox の filter",
            "<defs><filter id=\"f\"><feFlood flood-color=\"green\"/></filter></defs><line x1=\"10\" y1=\"50\" x2=\"90\" y2=\"50\" stroke=\"green\" stroke-width=\"20\" filter=\"url(#f)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        Probe {
            group: rg,
            name: "reg-root-svg",
            what: "根の svg の filter（効くか）",
            body: "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" filter=\"url(#f)\"><defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feFlood flood-color=\"green\"/></filter></defs><rect width=\"100\" height=\"100\" fill=\"red\"/></svg>\n".into(),
            yes: GREEN,
            no: RED,
            point: (50, 50),
        },
        pt(
            ot,
            "lighter",
            "feComposite operator=\"lighter\"（和になるか）",
            "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" color-interpolation-filters=\"sRGB\"><feFlood flood-color=\"rgb(0,64,0)\" result=\"a\"/><feFlood flood-color=\"rgb(0,64,0)\"/><feComposite in2=\"a\" operator=\"lighter\"/></filter></defs><rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>",
            [0, 128, 0],
            [0, 64, 0],
            (50, 50),
        ),
        pt(
            ot,
            "vis-hidden",
            "visibility:hidden の要素の feFlood（描くか）",
            "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feFlood flood-color=\"green\"/></filter></defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" visibility=\"hidden\" filter=\"url(#f)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            ot,
            "no-paint",
            "塗りも線もない要素の feFlood（描くか）",
            "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feFlood flood-color=\"green\"/></filter></defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"none\" filter=\"url(#f)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            ot,
            "marker-self-filter",
            "marker の要素自身の filter（効くか。緑の flood）",
            "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feFlood flood-color=\"green\"/></filter>\
             <marker id=\"m\" markerWidth=\"40\" markerHeight=\"40\" refX=\"20\" refY=\"20\" markerUnits=\"userSpaceOnUse\" filter=\"url(#f)\"><rect width=\"40\" height=\"40\" fill=\"red\"/></marker></defs>\
             <path d=\"M50 50 h1\" marker-start=\"url(#m)\" stroke=\"none\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            ot,
            "pattern-self-filter",
            "pattern の要素自身の filter（効くか）",
            "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feFlood flood-color=\"green\"/></filter>\
             <pattern id=\"p\" width=\"100\" height=\"100\" patternUnits=\"userSpaceOnUse\" filter=\"url(#f)\"><rect width=\"100\" height=\"100\" fill=\"red\"/></pattern></defs>\
             <rect width=\"100\" height=\"100\" fill=\"url(#p)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            ot,
            "contents-use-filter",
            "display:contents の use の filter（中身に効くか）",
            "<defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feFlood flood-color=\"green\"/></filter><rect id=\"r\" x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"red\"/></defs>\
             <use href=\"#r\" style=\"display:contents\" filter=\"url(#f)\"/>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            ot,
            "feimg-ctx",
            "feImage の中身の塗りの文脈（緑なら feImage の側、赤なら文書の位置）",
            "<defs><g fill=\"red\"><rect id=\"r\" x=\"10\" y=\"10\" width=\"80\" height=\"80\"/></g>\
             <filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"100\" height=\"100\"><feImage href=\"#r\"/></filter></defs>\
             <g fill=\"green\"><rect width=\"100\" height=\"100\" fill-opacity=\"0\" filter=\"url(#f)\"/></g>",
            GREEN,
            RED,
            (50, 50),
        ),
        pt(
            ot,
            "blur-edgemode-none-attr",
            "feGaussianBlur の edgeMode=\"none\" を書いても描くか",
            &format!("<defs>{}</defs><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"green\" filter=\"url(#f)\"/>", fx("<feGaussianBlur stdDeviation=\"1\" edgeMode=\"none\"/>")),
            GREEN,
            RED,
            (50, 50),
        ),
    ];
    v.push(pt(
        ot,
        "turb-numoctaves-0",
        "numOctaves=\"0\"（透明か。緑の上の feTurbulence）",
        "<rect width=\"100\" height=\"100\" fill=\"green\"/><defs><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feTurbulence baseFrequency=\"0.05\" numOctaves=\"0\"/></filter></defs><rect width=\"100\" height=\"100\" filter=\"url(#f)\"/>",
        GREEN,
        RED,
        (50, 50),
    ));
    let lit = |lights: &str| {
        format!(
            "<defs><filter id=\"f\" {BIG} {SRGB}><feFlood flood-color=\"blue\" result=\"bg\"/>\
             <feDiffuseLighting in=\"SourceGraphic\" surfaceScale=\"0\" lighting-color=\"white\" result=\"l\">{lights}</feDiffuseLighting>\
             <feMerge><feMergeNode in=\"bg\"/><feMergeNode in=\"l\"/></feMerge></filter></defs>\
             <rect x=\"25\" y=\"25\" width=\"50\" height=\"50\" fill=\"green\" filter=\"url(#f)\"/>"
        )
    };
    v.push(pt(
        ot,
        "light-none",
        "光源のない feDiffuseLighting（透明なら下の青が見える。黒なら光 0 で求めた）",
        &lit(""),
        [0, 0, 255],
        BLACK,
        (50, 50),
    ));
    v.push(pt(
        ot,
        "light-two",
        "光源が 2 つ（初めの真上の distant を使えば白、後ろの横の遠くの point なら黒）",
        &lit("<feDistantLight azimuth=\"0\" elevation=\"90\"/><fePointLight x=\"-100000\" y=\"50\" z=\"0\"/>"),
        [255, 255, 255],
        BLACK,
        (50, 50),
    ));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shots_and_points_have_unique_names_and_parse() {
        let mut names: Vec<&'static str> = shots().iter().map(|s| s.name).collect();
        names.extend(points().iter().map(|p| p.name));
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(n, names.len(), "試しの名前が重なる");
        let ok = |t: &str| resvg::usvg::roxmltree::Document::parse(t).is_ok();
        for s in shots() {
            assert!(ok(&s.body), "{}", s.name);
            if let Some(r) = &s.reference {
                assert!(ok(r), "{} の基準", s.name);
            }
        }
        for p in points() {
            assert!(ok(&p.body), "{}", p.name);
        }
    }
}
