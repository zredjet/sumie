#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    clippy::panic
)]
//! 細い線（描く座標系の太さが 1 画素以下の反エイリアスの線。区間ごとに主軸の列で画素を置いて重ねる。ADR-183）の試験：
//! Chrome の画素と、見積もり ≥ 実際・範囲の一致。

use super::*;

/// 読む → 木 → 計画 → 描く（倍率 1）。画素の α を返す口。
fn alpha_at(src: &str) -> impl Fn(u32, u32) -> u8 + use<> {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::Resources::NONE, &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.width, plan.height);
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    move |x, y| px[((y * w + x) * 4 + 3) as usize]
}

fn doc(w: u32, h: u32, body: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" fill=\"none\" stroke=\"#000\">{body}</svg>"
    )
}

/// 行 `y` の `x0..x1` の α。
fn row(a: &impl Fn(u32, u32) -> u8, y: u32, x0: u32, x1: u32) -> Vec<u8> {
    (x0..x1).map(|x| a(x, y)).collect()
}

/// 端・長さ 0・太さ・不透明度・破線の画素が Chrome（`--disable-gpu`）と同じ（scratchpad の f/t/t1）。
#[test]
fn hairline_pixels_follow_chrome() {
    let a = alpha_at(&doc(
        40,
        40,
        concat!(
            "<path d=\"M5 2.5 H15\" stroke-linecap=\"round\"/>",
            "<path d=\"M22 2.5 H32\" stroke-linecap=\"square\"/>",
            "<path d=\"M5 5.5 H15\"/>",
            "<path d=\"M22 5.5 L22 5.5\" stroke-linecap=\"round\"/>",
            "<path d=\"M28 5.5 Z\" stroke-linecap=\"square\"/>",
            "<path d=\"M2 8.5 H18\" stroke-width=\"0.5\"/>",
            "<path d=\"M22 8.5 H38\" stroke-width=\"0.3\"/>",
            "<path d=\"M2 11.5 H18\" stroke-opacity=\"0.5\"/>",
            "<path d=\"M22 14 L38 17\"/>",
            "<path d=\"M2 31.5 H38\" stroke-dasharray=\"3 2\" stroke-linecap=\"round\"/>",
        ),
    ));
    // round の端は π/8、square は 1/2 延ばす（端の列は延ばした長さの 1/64 の床 × 4 の倍）
    let mut r = vec![103];
    r.extend([255; 10]);
    r.push(99);
    assert_eq!(row(&a, 2, 4, 16), r);
    let mut s = vec![127];
    s.extend([255; 10]);
    s.push(127);
    assert_eq!(row(&a, 2, 21, 33), s);
    // butt は延ばさない。長さ 0 の round と square は横の区間（Skia の細い線と同じ）
    assert_eq!((a(4, 5), a(5, 5), a(14, 5), a(15, 5)), (0, 255, 255, 0));
    assert_eq!(row(&a, 5, 21, 23), [103, 99]);
    assert_eq!(row(&a, 5, 27, 29), [127, 127]);
    // 太さの α：0.5 → 127・0.3 → 75（塗りの α 8 ビット × ⌊太さ × 256⌋ ≫ 8）。stroke-opacity 0.5 → 128
    assert!(row(&a, 8, 2, 18).iter().all(|&v| v == 127));
    assert!(row(&a, 8, 22, 38).iter().all(|&v| v == 75));
    assert!(row(&a, 11, 2, 18).iter().all(|&v| v == 128));
    // 傾いた線：列ごとに 2 画素へ分ける
    assert_eq!(row(&a, 14, 22, 30), [152, 200, 248, 215, 167, 119, 71, 23]);
    // 破線の部分ごとに round の端
    let dashes = row(&a, 31, 1, 39);
    let mut want = Vec::new();
    for k in 0..7 {
        want.extend([103, 255, 255, 255, 99]);
        let _ = k;
    }
    want.extend([103, 255, 99]);
    assert_eq!(dashes, want);
}

/// 区間ごとに重ねる：継ぎ目の列は両側の端の端数で 2 度塗る（Chrome は 127 と 127 を重ねて 190。合成の丸めで sumie は
/// 191：前からの ±1）・閉じた部分パスは閉じの区間を足し、端を作らない・重なる区間は 2 度塗る。
#[test]
fn hairline_segments_are_painted_one_by_one() {
    let a = alpha_at(&doc(
        20,
        20,
        "<path d=\"M2 3.5 L10.5 3.5 L18 3.5\"/><path d=\"M2 8.5 H18 M2 8.5 H18\" stroke-opacity=\"0.5\"/>",
    ));
    assert_eq!((a(9, 3), a(10, 3), a(11, 3)), (255, 191, 255));
    // 0.5 を 2 度：128 + 128 × (255 − 128) / 255 ≈ 192
    assert!((190..=193).contains(&a(10, 8)), "{}", a(10, 8));
    // 閉じた三角形：閉じの区間（縦）は描き、始めの点に端を作らない
    let t = alpha_at(&doc(20, 20, "<path d=\"M3.5 3 V15 H15 Z\" stroke-linecap=\"square\"/>"));
    assert!(t(3, 9) > 200, "{}", t(3, 9));
    assert_eq!(t(3, 1), 0);
}

/// 細い線の曲線は Chrome と同じ数に分け、点を描く座標系の f32 の係数の式で求める（1/64 画素の境に乗る点の床が Chrome と
/// 同じ。scratchpad の f/probe の qt10：x 95〜113 の行 9 の値が Chrome と同じ）。
#[test]
fn hairline_curves_follow_chrome() {
    let a = alpha_at(&doc(140, 29, "<path d=\"M5.3 22.1 Q69.4 -9.5 133.5 22.1\"/>"));
    // Chrome：行 9 の x 95〜101 は 163・210・253・206・159・112・59（f64 の点では 166・213・250・203・155・108・56）
    assert_eq!(row(&a, 9, 95, 102), [163, 210, 253, 206, 159, 112, 59]);
}

/// 細い線の見積もり ≥ 実際・範囲の描画が全体と同じ（ファズの `render` の約束。倍率と範囲を 8 通りずつ）：密な重なり（置く
/// 回が矩形の画素を超える）・巨大な曲線と弧（3 次は 2048 個・弧は 4 部分 × 32 個 × 32 個まで）・キャンバスの外へ長く出る線・
/// 破線と端・長さ 0・続く閉じ・グラデーションと据えた clip の下・mask・pattern の中・non-scaling・変形・pathLength。
#[test]
fn hairlines_fit_estimates_and_regions() {
    let mut dense = String::new();
    for i in 0..300 {
        dense.push_str(&format!("M{} 0 L{} 100 ", i % 7, 100 - i % 5));
    }
    let docs = [
        format!("<path d=\"{dense}\"/>"),
        format!("<path d=\"{dense}\" stroke=\"url(#g)\" clip-path=\"url(#c)\"/>"),
        "<path d=\"M5 5 C40000 90000 -40000 -90000 95 95\"/><path d=\"M0 50 C1e6 50 -1e6 50 100 50\"/>".into(),
        "<path d=\"M5 50 A1e5 1e5 0 1 1 95 50\"/><path d=\"M10 10 A40 3 30 1 0 90 90\"/><circle cx=\"50\" cy=\"1e5\" r=\"99950\"/>".into(),
        "<path d=\"M-1e9 3.5 H1e9 M50 -1e12 L50.5 1e12\"/><path d=\"M-1e30 -1e30 L1e30 1e30\"/>".into(),
        "<path d=\"M2 30.5 H98 M5 5 Q50 90 95 5\" stroke-dasharray=\"0 2\" stroke-linecap=\"round\"/>".into(),
        "<path d=\"M2 30 H98 V90 Z M10 10 L10 10 M20 20 Z M30 30\" stroke-dasharray=\"0.01 0.01\" stroke-linecap=\"square\"/>".into(),
        format!("<path d=\"M5 5{}\" stroke-linecap=\"round\"/>", "Z".repeat(2000)),
        "<g transform=\"rotate(30 50 50) scale(0.3)\"><path d=\"M10 10 Q150 300 290 10 T 10 290\" stroke-width=\"2\" stroke-dasharray=\"5 3\" pathLength=\"10\"/></g>".into(),
        "<path d=\"M10 10 L90 90 L10 90\" stroke-width=\"30\" vector-effect=\"non-scaling-stroke\" transform=\"scale(0.02)\"/><path d=\"M10 90 H90\" stroke-width=\"0.5\" vector-effect=\"non-scaling-stroke\" transform=\"scale(4 1)\"/>".into(),
        "<g mask=\"url(#m)\"><path d=\"M0 0 L100 100 M100 0 L0 100\" stroke-width=\"0.2\"/></g><rect width=\"100\" height=\"100\" fill=\"url(#p)\" stroke=\"none\"/>".into(),
        "<path d=\"M10 10 H90\" stroke-width=\"0.001\"/><path d=\"M10 20 H90\" stroke-width=\"1\" stroke-opacity=\"0.002\"/>".into(),
        // 箱で切る丸めで形を失う巨大な区間の破線と曲線
        "<path d=\"M-1e30 -1e30 L1e30 1e30 M-1e30 50 Q50 50 1e30 60 M50 -1e31 C60 0 40 100 50.5 1e31\" stroke-dasharray=\"3 2\" stroke-linecap=\"square\"/>".into(),
        "<path d=\"M-1e30 -1e30 L1e30 1e30 M1e30 50 Z M-3e9 -3e9 L3e9 3e9 M50 50 L1e300 1e300\" stroke-linecap=\"round\"/>".into(),
    ];
    let defs = concat!(
        "<defs><linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" x2=\"20\"><stop offset=\"0\" stop-color=\"red\"/><stop offset=\"1\" stop-color=\"blue\"/></linearGradient>",
        "<clipPath id=\"c\"><circle cx=\"50\" cy=\"50\" r=\"40\"/></clipPath>",
        "<mask id=\"m\"><path d=\"M0 50 H100\" stroke=\"white\" stroke-width=\"0.5\"/><rect x=\"10\" y=\"10\" width=\"50\" height=\"50\" fill=\"white\"/></mask>",
        "<pattern id=\"p\" width=\"0.1\" height=\"0.1\"><path d=\"M0 0 L10 10 M0 10 L10 0\" stroke=\"#000\" stroke-width=\"0.4\"/></pattern></defs>"
    );
    for body in &docs {
        let src = doc(100, 100, &format!("{defs}{body}"));
        for head in [
            [0u8, 0, 0, 0],
            [1, 3, 5, 7],
            [2, 40, 3, 20],
            [3, 0, 60, 9],
            [4, 7, 7, 7],
            [5, 90, 90, 1],
            [14, 33, 33, 0],
            [7, 1, 1, 50],
        ] {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {body}");
        }
    }
}

/// f32 で求める点の丸めが効く大きな座標（キャンバスの右の端の近く）の短い区間と曲線でも、見積もり ≥ 実際（ADR-183）。
#[test]
fn hairlines_at_large_coordinates_fit_estimates() {
    let mut d = String::new();
    for i in 0..1500 {
        let x = 4090.0 + f64::from(i % 9) * 0.37;
        let y = 0.6 + f64::from(i % 5) * 0.41;
        d.push_str(&format!("M{x} {y} q0.013 0.021 0.029 0.007 t0.031 0.0 l0.0001 0.00003 "));
    }
    let bodies = [
        format!("<path d=\"{d}\"/>"),
        format!("<path d=\"{d}\" stroke-dasharray=\"0.01 0.02\" stroke-linecap=\"round\"/>"),
        "<path d=\"M8191.99 1 L4095.999 2.999 M4096.0001 0 C8193 0 -1 3 4095.5 2.5 M8192 3 A8191 8191 0 0 1 4100 0\"/>"
            .into(),
    ];
    for body in &bodies {
        let src = doc(4100, 3, body);
        for head in [[0u8, 0, 0, 0], [1, 3, 5, 7], [3, 255, 60, 9], [5, 250, 1, 1]] {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {body}");
        }
    }
}

/// 置く回が矩形の画素を大きく超える重なり（同じ所を何度も通る細い線）でも、描く手間の見積もりが実際を下回らない（据えた
/// clip の被覆とグラデーションの色は置く回ごと）。
#[test]
fn overlapping_hairlines_pay_per_put() {
    let mut d = String::new();
    for _ in 0..2000 {
        d.push_str("M0 0.5 H20 ");
    }
    let src = doc(
        20,
        2,
        &format!(
            "<defs><linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" x2=\"20\"><stop offset=\"0\" stop-color=\"red\"/><stop offset=\"1\" stop-color=\"blue\"/></linearGradient><clipPath id=\"c\"><rect width=\"20\" height=\"2\"/></clipPath></defs><g clip-path=\"url(#c)\"><path d=\"{d}\" stroke=\"url(#g)\" stroke-opacity=\"0.01\"/></g>"
        ),
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::Resources::NONE, &Never).unwrap();
    let est = t.estimate(&RenderOptions::DEFAULT, &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    // 2000 本 × 20 列 × 置く画素（行 0 だけ）
    assert!(est.render.work >= 2000 * 20 * (cost::PAINT_PIXEL + cost::CLIP_PIXEL), "{}", est.render.work);
    let mut px = vec![0u8; 20 * 2 * 4];
    let mut w = crate::doc::Watch::default();
    let rect = PixelRect { x: 0, y: 0, width: 20, height: 2 };
    plan.render_region_watch(rect, &mut PixmapMut::new(&mut px, 20, 2, 80).unwrap(), &Never, &mut w).unwrap();
    assert!(w.work <= est.render.work, "{} > {}", w.work, est.render.work);
    let region = plan.estimate_region(rect, &Never).unwrap();
    assert!(w.work <= region.work, "{} > {}", w.work, region.work);
}
