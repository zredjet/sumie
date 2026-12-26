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

/// 区間ごとに重ねる：継ぎ目の列は両側の端の端数で 2 度塗る（Chrome は 127 と 127 を重ねて 190。細い線の合成の式
/// `s + ⌊d × (256 − s_a) / 256⌋`。ADR-185）・閉じた部分パスは閉じの区間を足し、端を作らない・重なる区間は 2 度塗る。
#[test]
fn hairline_segments_are_painted_one_by_one() {
    let a = alpha_at(&doc(
        20,
        20,
        "<path d=\"M2 3.5 L10.5 3.5 L18 3.5\"/><path d=\"M2 8.5 H18 M2 8.5 H18\" stroke-opacity=\"0.5\"/>",
    ));
    assert_eq!((a(9, 3), a(10, 3), a(11, 3)), (255, 190, 255));
    // 0.5 を 2 度：128 + ⌊128 × (256 − 128) / 256⌋ = 192
    assert_eq!(a(10, 8), 192);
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

/// 矩形の α（`x0`・`y0` から、行ごとに `rows`）が Chrome の値と ±1 の内（区間を重ねる合成の丸めの差。前からの ±1）。
fn check_rows(w: u32, h: u32, body: &str, x0: u32, y0: u32, rows: &[&[u8]]) {
    let a = alpha_at(&doc(w, h, body));
    for (dy, want) in rows.iter().enumerate() {
        let y = y0 + dy as u32;
        let got = row(&a, y, x0, x0 + want.len() as u32);
        let ok = got.iter().zip(want.iter()).all(|(&g, &v)| g.abs_diff(v) <= 1);
        assert!(ok, "{body} 行 {y}：{got:?} ≠ Chrome {want:?}");
    }
}

/// 端の決まり（ADR-184）が Chrome と同じ（scratchpad の f/new・f/p3）：端は区間の点のうち端の点と違う最初（終わりは最後）の
/// 点からの向きに延ばし、同じ制御点も動かす。長さ 0 の区間を含む部分パス・点がみな同じ閉じた部分パスにも端を付ける。
#[test]
fn hairline_caps_follow_chrome() {
    // 点がみな同じ閉じた部分パス：始めは +x、終わりは −x に延ばした 1 本の横の区間
    check_rows(20, 20, "<path d=\"M10.3 10.3 L10.3 10.3 Z\" stroke-linecap=\"round\"/>", 9, 9, &[&[7, 65], &[36, 203]]);
    check_rows(
        20,
        20,
        "<path d=\"M10.3 10.3 L10.3 10.3 Z\" stroke-linecap=\"square\"/>",
        9,
        9,
        &[&[19, 73], &[75, 221]],
    );
    // 終わりの長さ 0 の区間は −x に延ばし、前の区間は延ばさない
    let mut za: Vec<&[u8]> = vec![&[4, 19]];
    za.extend([&[51u8, 204][..]; 7]);
    za.extend([&[54u8, 207][..], &[32, 105], &[0, 0]]);
    check_rows(20, 20, "<path d=\"M10.3 2.3 V10.3 V10.3\" stroke-linecap=\"round\"/>", 9, 1, &za);
    let mut zb: Vec<&[u8]> = vec![&[10, 41]];
    zb.extend([&[51u8, 204][..]; 7]);
    zb.extend([&[51u8, 209][..], &[15, 138], &[0, 0]]);
    check_rows(20, 20, "<path d=\"M10.3 10.3 V10.3 V2.3\" stroke-linecap=\"square\"/>", 9, 1, &zb);
    // 2 次曲線：端の点を制御点からの向きに動かしてから分ける（曲線の中の点も変わる）
    let cc1 = "<path d=\"M10.3 50.3 Q10.3 10.3 50.3 10.3\" stroke-linecap=\"square\"/>";
    check_rows(100, 100, cc1, 9, 48, &[&[13, 242, 0], &[30, 225, 0], &[36, 166, 0], &[0, 0, 0]]);
    check_rows(100, 100, cc1, 24, 15, &[&[0, 10, 165], &[66, 245, 71]]);
    check_rows(100, 100, cc1, 48, 9, &[&[13, 30, 36, 0], &[242, 225, 166, 0], &[0, 0, 0, 0]]);
    // 3 次曲線：終わりと同じ制御点・始めと同じ 2 つの制御点
    check_rows(
        100,
        100,
        "<path d=\"M10.3 90.3 C10.3 90.3 40.3 90.3 40.3 60.3\" stroke-linecap=\"square\"/>",
        39,
        58,
        &[&[0, 0, 0], &[9, 42, 0], &[63, 192, 0], &[79, 176, 0]],
    );
    check_rows(
        100,
        100,
        "<path d=\"M10.3 90.3 C10.3 90.3 10.3 90.3 40.3 60.3\" stroke-linecap=\"square\"/>",
        10,
        88,
        &[&[0, 133, 144], &[68, 114, 0]],
    );
}

/// 弧は部分ごとの conic を割って 2 次曲線として描く（ADR-184）：半径 4 の 4 分の 1 の円は 1 つの conic を割らずに 2 次曲線
/// として 4 つに分ける（Chrome と同じ。円の上の点で分けると (38, 5) が 0 になる）。
#[test]
fn hairline_arcs_follow_chrome() {
    check_rows(
        48,
        48,
        "<path d=\"M38 6A4 4 0 0 1 42 10\"/>",
        38,
        5,
        &[&[85, 0, 0, 0, 0], &[170, 255, 170, 0, 0], &[0, 0, 141, 170, 0], &[0, 0, 0, 255, 0], &[0, 0, 0, 170, 85]],
    );
}

/// 閉じた部分パスの破線（ADR-184）：部分パス全体が線なら開いた線として始めの点の両側に端を付け、隙間があれば最後の部分を
/// 最初の部分へつなぐ（端を付けない）。
#[test]
fn closed_dashed_hairlines_follow_chrome() {
    check_rows(
        100,
        100,
        "<path d=\"M20.3 20.3 L60.3 25.3 L40.3 60.3 Z\" stroke-dasharray=\"200\" stroke-linecap=\"round\"/>",
        19,
        19,
        &[&[15, 49, 13], &[41, 250, 242], &[0, 155, 100], &[0, 27, 228]],
    );
    check_rows(
        100,
        100,
        "<polygon points=\"70.3,10.3 90.3,20.3 80.3,35.3\" stroke-dasharray=\"200\" stroke-linecap=\"round\"/>",
        69,
        9,
        &[&[18, 35, 0], &[37, 252, 155], &[0, 186, 142], &[0, 83, 172]],
    );
    check_rows(
        100,
        100,
        "<path d=\"M20.3 60.3 L80.6 70.2 L30.1 90.4 Z\" stroke-dasharray=\"11 4\" stroke-dashoffset=\"5\" stroke-linecap=\"round\"/>",
        19,
        59,
        &[&[0, 30, 1], &[24, 213, 254], &[0, 208, 47], &[0, 90, 92]],
    );
}

/// 矩形の α（`x0`・`y0` から、行ごとに `rows`）が Chrome の値とちょうど同じ。
fn exact_rows(w: u32, h: u32, body: &str, x0: u32, y0: u32, rows: &[&[u8]]) {
    let a = alpha_at(&doc(w, h, body));
    for (dy, want) in rows.iter().enumerate() {
        let y = y0 + dy as u32;
        let got = row(&a, y, x0, x0 + want.len() as u32);
        assert_eq!(&got[..], *want, "{body} 行 {y}");
    }
}

/// 2 回目のレビューからの決め（ADR-185）が Chrome の画素とちょうど同じ（scratchpad の f/r2・f/r3）：
/// 3 次曲線は曲がりの最も強い点（B′·B″ = 0 の根。ここでは t ≈ 0.052・0.5・0.948）で割ってから分ける。端は割る前に延ばす。
/// 長い傾いた線も 16.16 の傾きで列を進める。始めの区間が長さ 0 の閉じた部分パスは始めに端を付ける。
#[test]
fn hairline_cubic_chops_and_positions_follow_chrome() {
    let u2 = "<path d=\"M10.3 100.3 C8.3 45.3 192.3 45.3 190.3 100.3\"/>";
    exact_rows(
        200,
        200,
        u2,
        9,
        89,
        &[&[0, 0, 0, 232, 23], &[0, 0, 87, 168, 0], &[0, 0, 199, 56, 0], &[0, 38, 187, 0, 0], &[0, 98, 157, 0, 0]],
    );
    exact_rows(200, 200, u2, 98, 57, &[&[0; 6], &[108, 112, 103, 110, 106, 102], &[147, 143, 123, 145, 149, 153]]);
    exact_rows(
        200,
        200,
        "<path d=\"M10.3 100.3 C8.3 45.3 192.3 45.3 190.3 100.3\" stroke-linecap=\"square\"/>",
        9,
        99,
        &[&[31, 224, 0], &[35, 168, 0], &[0, 0, 0]],
    );
    exact_rows(
        200,
        64,
        "<path d=\"M0.3 0.7 L199.7 60.2\"/>",
        150,
        44,
        &[&[0; 6], &[253, 177, 101, 24, 0, 0], &[2, 78, 154, 231, 204, 127]],
    );
    exact_rows(
        100,
        100,
        "<path d=\"M3.5 3.3 L3.5 3.3 V15.3 H15.5 Z\" stroke-linecap=\"square\"/>",
        2,
        2,
        &[&[0, 25, 0, 0], &[0, 218, 124, 0], &[0, 255, 88, 167]],
    );
}

/// 3 回目のレビューからの決め（ADR-186 (2)(3)）が Chrome の画素と同じ（scratchpad の f/r4/rot・f/r4/dsq）：
/// 細い線の点は点と変形の成分を f32 にして f32 で写し、3 次曲線が素直かは f32 の内積で決める（手が弦に直角な曲線を回すと、
/// f64 では内積が負になって割り、Chrome は 0 で割らない。前は最大 59 違った）。破線の部分の区間の途中の始めの点は、延ばす前に
/// f32 に丸める（前は ±2）。
#[test]
fn hairline_mapping_and_dash_ends_follow_chrome() {
    let r17 = "<g transform=\"translate(60 60) rotate(17) scale(0.7)\"><path d=\"M-50 -50 C 0 -100 50 0 50 50\" \
               stroke-width=\"1.2\"/></g>";
    check_rows(
        120,
        120,
        r17,
        64,
        15,
        &[
            &[149, 0, 0, 0, 0, 0],
            &[87, 218, 47, 0, 0, 0],
            &[0, 18, 151, 72, 0, 0],
            &[0, 0, 0, 164, 89, 0],
            &[0, 0, 0, 0, 165, 50],
        ],
    );
    let r3 = "<g transform=\"rotate(3 60 60)\"><path d=\"M20 70 C20 30 100 30 100 70\" stroke-width=\"0.8\"/></g>";
    check_rows(
        120,
        120,
        r3,
        89,
        51,
        &[&[0, 118, 115, 0, 0], &[0, 0, 85, 123, 0], &[0, 0, 0, 82, 105], &[0, 0, 0, 0, 138]],
    );
    exact_rows(
        50,
        50,
        "<path d=\"M45.3 10.3 L5.3 40.3\" stroke-dasharray=\"0 10 40\" stroke-linecap=\"square\" \
         stroke-width=\"0.5\"/>",
        31,
        16,
        &[
            &[0, 0, 0, 0, 0, 79],
            &[0, 0, 0, 15, 111, 48],
            &[0, 0, 47, 111, 16, 0],
            &[0, 79, 79, 0, 0, 0],
            &[111, 48, 0, 0, 0, 0],
        ],
    );
}

/// 破線の部分が角でちょうど始まると、Chrome は前の区間の長さ 0 の切れ端から始める（ADR-185）：始めの点は延ばさず、
/// 角から +x へ端の長さの区間を足す。部分パスの頭からの長さが f32 で角と同じ境（5.3 から 45.3 の 40 は f64 で 40 に
/// 足りない）も角の境にする。隙間 0 で角で終わる部分は前の区間の向きに延ばす。
#[test]
fn hairline_dashes_at_vertices_follow_chrome() {
    for (cap, rows) in [("round", [[0u8, 19], [35, 177], [51, 204]]), ("square", [[0, 25], [35, 188], [51, 204]])] {
        let body = format!("<path d=\"M5.3 10.3 H45.3 V40.3\" stroke-dasharray=\"7 3\" stroke-linecap=\"{cap}\"/>");
        exact_rows(50, 50, &body, 44, 9, &[&rows[0], &rows[1], &rows[2]]);
    }
    exact_rows(
        60,
        60,
        "<path d=\"M5 10.5 H45 V40\" stroke-dasharray=\"7 3\" stroke-linecap=\"round\"/>",
        42,
        9,
        &[&[0, 0, 0, 0], &[99, 0, 63, 138], &[0, 0, 127, 128]],
    );
    exact_rows(
        60,
        60,
        "<path d=\"M5.3 10.3 H45.3 V40.3\" stroke-dasharray=\"40 0 10 0\" stroke-linecap=\"round\"/>",
        44,
        9,
        &[&[51, 51], &[211, 220]],
    );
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
        // 端で延ばした点がキャンバスの辺をまたぐ曲線と長さ 0 の区間（ADR-184）
        "<path d=\"M10 10 Q10 -5 50 -0.4 M99.8 50 C100.3 50 100.3 50 100.3 60 M50 99.9 L50 99.9 Z M0.2 0.2 L0.2 0.2 M-0.3 40 Q-0.3 40 30 70\" stroke-linecap=\"square\"/>".into(),
        format!("<path d=\"{}\" stroke-linecap=\"round\"/><path d=\"{}\" stroke-linecap=\"square\"/>", "M5 5 L5 5 Z ".repeat(600), "M7 7 Z M7 7 Q7 7 7 7 Z ".repeat(600)),
        // conic の制御点が弧の外接矩形より大きく外へ出る巨大な弧・キャンバスの外から入る弧
        "<path d=\"M-50 0.5 A1e4 1e4 0 0 1 150 0.5 M0 -1 A1e7 1e7 0 0 0 100 -1 M50 50 A49.9 49.9 0 1 1 50.1 50 M-10 50 A60 60 0 0 1 110 50\" stroke-linecap=\"round\"/>".into(),
        // 閉じた部分パスの破線：全体が線なら開いた線として両端に端・隙間があればつなぐ
        "<path d=\"M2 2 H98 V98 H2 Z M50 50 Q90 10 90 50 T 50 50 Z M20 20 A10 10 0 1 1 20.01 20 Z\" stroke-dasharray=\"1000\" stroke-linecap=\"round\"/><path d=\"M2 2 H98 V98 H2 Z M30 30 L70 35 L50 70 Z\" stroke-dasharray=\"7 3\" stroke-dashoffset=\"2\" stroke-linecap=\"square\"/>".into(),
        // 曲がりの極で割る 3 次曲線の多数と巨大なもの（ADR-185）
        format!(
            "<path d=\"{}M0 0 C-1e9 1e9 1e9 1e9 100 0 M50 -1e8 C1e8 3e8 -1e8 3e8 50.5 -1e8\" stroke-linecap=\"square\"/>",
            "M5 50 C-1e4 0 1e4 0 95 50 M10 90 C90 10 10 10 90 90 ".repeat(300)
        ),
        // 最初か最後の区間が長さ 0 の閉じた部分パスの多数（端を付ける。ADR-185）
        format!(
            "<path d=\"{}\" stroke-linecap=\"round\"/><path d=\"{}\" stroke-linecap=\"square\"/>",
            "M5 5 L5 5 L20 5 L20 20 Z ".repeat(400),
            "M30 30 L60 30 L60 60 L60 60 Z M70 70 Q70 70 70 70 L90 90 Z ".repeat(300)
        ),
        // 角でちょうど始まる破線の部分の多数（始めに長さ 0 の切れ端の区間を足す。ADR-185）
        format!(
            "<path d=\"M5.3 5.3{}\" stroke-dasharray=\"10 10\" stroke-linecap=\"round\"/><path d=\"M5 50{}\" stroke-dasharray=\"0 10\" stroke-linecap=\"square\"/>",
            " h10 v10 h-10 v10".repeat(200),
            " h10 v1 h-10 v1".repeat(200)
        ),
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
    let est = t.estimate_watch(&RenderOptions::DEFAULT, &Never, &mut crate::doc::Watch::default()).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    // 2000 本 × 20 列 × 置く画素（行 0 だけ）
    assert!(est.render.work >= 2000 * 20 * (cost::PAINT_PIXEL + cost::CLIP_PIXEL), "{}", est.render.work);
    let mut px = vec![0u8; 20 * 2 * 4];
    let mut w = crate::doc::Watch::default();
    let rect = PixelRect { x: 0, y: 0, width: 20, height: 2 };
    plan.render_region_watch(rect, &mut PixmapMut::new(&mut px, 20, 2, 80).unwrap(), &Never, &mut w).unwrap();
    assert!(w.work <= est.render.work, "{} > {}", w.work, est.render.work);
    let region = plan.estimate_region_watch(rect, &Never, &mut crate::doc::Watch::default()).unwrap();
    assert!(w.work <= region.work, "{} > {}", w.work, region.work);
}

/// Chrome のタイル（中身は 254 画素ごと・描く矩形は 1 画素の縁つき。ADR-186 (1)）で切った長い細い線が Chrome の画素と
/// ちょうど同じ（scratchpad の f/r4/long）：キャンバスの外から長く入る線は、タイルの描く矩形 ± 1 で切ってから 16.16 の
/// 傾きで進める（キャンバスの外の遠い点からでなく）。タイルの境（x = 254・255）では、両側のタイルがそれぞれの中身だけを
/// 置く。
#[test]
fn long_hairlines_follow_chrome_tiles() {
    exact_rows(
        100,
        100,
        "<path d=\"M-100000 10.3 L100000 90.9\"/>",
        0,
        49,
        &[&[0; 17], &[231, 231, 231, 231, 231, 231, 231, 231, 230, 230, 230, 230, 230, 230, 230, 230, 229]],
    );
    exact_rows(
        800,
        800,
        "<path d=\"M-3000.3 -2000.7 L3000.9 2600.2\"/>",
        645,
        795,
        &[
            &[0, 173, 142, 0, 0, 0, 0, 0, 0, 0],
            &[0, 0, 113, 201, 5, 0, 0, 0, 0, 0],
            &[0, 0, 0, 54, 250, 65, 0, 0, 0, 0],
            &[0, 0, 0, 0, 0, 190, 125, 0, 0, 0],
            &[0, 0, 0, 0, 0, 0, 130, 184, 0, 0],
        ],
    );
    exact_rows(
        1200,
        100,
        "<path d=\"M0.3 10.3 L300.7 90.9\"/>",
        249,
        76,
        &[
            &[87, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            &[168, 236, 206, 137, 69, 0, 0, 0, 0, 0, 0, 0],
            &[0, 0, 49, 118, 186, 255, 188, 119, 50, 0, 0, 0],
            &[0, 0, 0, 0, 0, 0, 67, 136, 205, 238, 169, 100],
            &[0, 0, 0, 0, 0, 0, 0, 0, 0, 17, 86, 155],
        ],
    );
}

/// タイルの境をまたぐ細い線（長い線・境に沿う線・境の上の長さ 0・破線・曲線・弧・巨大な区間・pattern の中）でも、見積もり
/// ≥ 実際と範囲の描画が全体と同じ（ADR-186 (1)。キャンバスは 3 × 3 のタイル）。
#[test]
fn tiled_hairlines_fit_estimates_and_regions() {
    let seams = |n: usize, long: f64| {
        let mut d = String::new();
        for i in 0..n {
            let v = [254.0, 254.5, 255.0, 508.7, 509.0][i % 5] + f64::from(i as u32 % 7) * 0.013;
            d.push_str(&format!(
                "M{v} {v} L{v} {v} M{} {v} L{} {} M{v} {} V{} ",
                v - 3.0,
                v + 2.0,
                v + 0.4,
                v - long,
                v + long
            ));
        }
        d
    };
    let docs = [
        format!("<path d=\"{}\" stroke-linecap=\"round\"/>", seams(200, 300.0)),
        format!("<path d=\"{}\" stroke-linecap=\"square\" stroke-dasharray=\"0.7 0.4\"/>", seams(20, 6.0)),
        "<path d=\"M-100000 10.3 L100000 590.9 M0.3 10.3 L600.7 500.9 M-3e9 -2e9 L3e9 2.6e9 M254.5 -1e9 L255.5 1e9\"/>".into(),
        "<path d=\"M5 5 C900 0 -300 600 595 515 M10 500 Q300 -400 590 500 M300 260 A250 250 0 1 1 300.1 260\" stroke-dasharray=\"13 7\" stroke-linecap=\"round\"/>".into(),
        "<path d=\"M-1e30 -1e30 L1e30 1e30 M-1e30 254.6 Q50 254.6 1e30 255.4 M-5 -5 L605 525\" stroke-dasharray=\"3 2\" stroke-linecap=\"square\"/>".into(),
        "<g transform=\"rotate(17 300 260) scale(1.3)\"><path d=\"M10 10 Q150 300 290 10 T 10 290 M200 195 H400\" stroke-width=\"0.4\" stroke-dasharray=\"5 3\"/></g><rect width=\"600\" height=\"520\" fill=\"url(#p)\" stroke=\"none\"/>".into(),
    ];
    let defs = "<defs><pattern id=\"p\" width=\"300\" height=\"300\" patternUnits=\"userSpaceOnUse\"><path d=\"M0 0 L300 300 M0 300 L300 0 M0 254.5 H300\" stroke=\"#000\" stroke-width=\"0.4\"/></pattern></defs>";
    for (i, body) in docs.iter().enumerate() {
        let src = doc(600, 520, &format!("{defs}{body}"));
        // 狙った道を通る：既定の上限で計画でき、タイル (0, 0) の外の符号を持つ細い線の辺がある（塗りの辺の向きは ±1、細い線の
        // タイルの符号は 1 + tx · 2¹⁵ + ty。4 回目のレビューの中 2）
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let plan = d.build(&crate::Resources::NONE, &Never).unwrap().plan(&RenderOptions::DEFAULT, &Never).unwrap();
        let codes = plan.edges.as_slice().iter().filter(|e| e.dir >= 2).count();
        assert!(codes > 0, "{i}");
        let mut reached = 0;
        for head in
            [[0u8, 0, 0, 0], [1, 3, 5, 7], [2, 40, 3, 20], [3, 0, 60, 9], [4, 7, 7, 7], [5, 90, 90, 1], [7, 1, 1, 50]]
        {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {i}");
            reached += usize::from(out.reached);
        }
        assert!(reached >= 3, "{reached} {i}");
    }
}

/// 3 回目のレビューの照らし（ADR-186。scratchpad の f/r6）：キャンバスの外を通る遠い線は何も描かない（タイルの箱で切って
/// から傾きを求める。前は遠い端からの傾きの切り捨てが積もり、y = 45 に 200 画素を描いた）。太い線の破線の境が f32 の長さで
/// 角に寄る（ADR-185 (5)。489.50001 は角の手前で終わり、Chrome は角の継ぎ目を描かない。前は描いて 255 違った）。
#[test]
fn far_lines_and_thick_dash_corners_follow_chrome() {
    let a = alpha_at(&doc(100, 100, "<path d=\"M-4194000 45 L4194000 171.7\"/>"));
    for y in 0..100 {
        assert_eq!(row(&a, y, 0, 100), vec![0; 100], "行 {y}");
    }
    let full = [0, 128, 255, 255, 255, 255, 255, 255, 255];
    let foot = [0, 128, 255, 255, 255, 255, 255, 128, 0];
    for (cap, top) in [("butt", [0, 0, 0, 0, 128, 255, 255, 255, 255]), ("square", full)] {
        let body = format!(
            "<path d=\"M500 10 H10.5 V50\" stroke-dasharray=\"489.50001 10\" stroke-width=\"6\" stroke-linecap=\"{cap}\"/>"
        );
        exact_rows(60, 60, &body, 6, 6, &[&[0; 9], &top, &top, &top, &top, &top, &top, &[0; 9]]);
        let first = if cap == "butt" { 20 } else { 17 };
        exact_rows(60, 60, &body, 6, first - 1, &[&[0; 9], &foot, &foot]);
    }
}

/// 1/64 画素の整数は 0 への切り捨て（ADR-186 (4)。scratchpad の f/r6/neg・f/r6/in）：タイルの箱で切った端や、square の端で
/// 延ばした端が [−1, 0) に来ると、床とは 1/64 画素違う（前は ±2〜4）。
#[test]
fn negative_hairline_ends_truncate_like_chrome() {
    exact_rows(
        100,
        100,
        "<path d=\"M-7.7 -7.1 L107.3 103.9\"/>",
        0,
        0,
        &[&[173, 0, 0, 0, 0], &[82, 182, 0, 0, 0], &[0, 73, 191, 0, 0], &[0, 0, 64, 200, 0]],
    );
    exact_rows(
        100,
        100,
        "<path d=\"M-0.3 10.3 L50.7 30.1\" stroke-linecap=\"square\"/>",
        0,
        9,
        &[&[0; 5], &[230, 130, 31, 0, 0], &[25, 125, 224, 188, 88]],
    );
    exact_rows(
        100,
        100,
        "<path d=\"M10.3 -0.37 L30.1 50.7\" stroke-linecap=\"square\"/>",
        9,
        0,
        &[&[0, 224, 31, 0], &[0, 124, 131, 0], &[0, 25, 230, 0]],
    );
}

/// 4 回目のレビューからの決め（ADR-187。scratchpad の f/r7）：タイルの描く矩形の原点を引いた座標で切り、丸め、1/64 画素に
/// 切り捨てる（タイル (1, 1) の角をまたぐ線の、原点の手前 [−1, 0) の端が床とは違う。前は ±4）。座標 10 万ほどを変形で
/// 打ち消す文書は f32 で写す（Chrome と同じ）。
#[test]
fn tile_local_truncation_and_f32_terms_follow_chrome() {
    exact_rows(
        300,
        300,
        "<path d=\"M245.127 247.182 L264.873 262.818\" stroke-linecap=\"round\"/>",
        252,
        252,
        &[
            &[123, 0, 0, 0, 0, 0, 0],
            &[132, 176, 0, 0, 0, 0, 0],
            &[0, 79, 230, 26, 0, 0, 0],
            &[0, 0, 26, 230, 79, 0, 0],
            &[0, 0, 0, 0, 176, 133, 0],
            &[0, 0, 0, 0, 0, 122, 186],
            &[0, 0, 0, 0, 0, 0, 69],
        ],
    );
    exact_rows(
        600,
        300,
        "<path d=\"M477.216 231.565 L540.784 277.435\"/>",
        505,
        252,
        &[
            &[120, 206, 22, 0, 0, 0, 0, 0],
            &[0, 49, 233, 93, 0, 0, 0, 0],
            &[0, 0, 0, 162, 164, 0, 0, 0],
            &[0, 0, 0, 0, 93, 233, 49, 0],
            &[0, 0, 0, 0, 0, 22, 206, 120],
            &[0, 0, 0, 0, 0, 0, 0, 135],
        ],
    );
    let m3 =
        "<g transform=\"translate(-100000 0)\"><path d=\"M100101.43 100 V200 M100150.61 100 L100170.67 200\"/></g>";
    exact_rows(300, 300, m3, 99, 100, &[&[0, 19, 236, 0], &[0, 19, 236, 0]]);
    exact_rows(300, 300, m3, 148, 100, &[&[0, 0, 202, 53, 0], &[0, 0, 150, 105, 0]]);
    // 項が 2¹⁷ を超えても f32 の丸めが 1/4 画素の内なら f32 で写す（5 回目のレビューの重大 1。前は f64 に落ちて 31・224 が
    // 35・220 だった。ADR-188 (1)）
    let d02 = "<svg viewBox=\"150000 150000 300 300\" width=\"300\" height=\"300\"><path d=\"M150010.3 150020.7 \
               L150290.6 150270.2 M150100.37 150005 V150295\"/></svg>";
    exact_rows(300, 300, d02, 98, 150, &[&[0, 31, 224, 0, 0], &[0, 31, 224, 0, 0]]);
    let c07 = "<svg viewBox=\"500000 4000000 800 700\" width=\"800\" height=\"700\"><path d=\"M500100.5 4000253.9 \
               L500795.3 4000262.1 M500254.37 4000010 L500262.9 4000690\"/></svg>";
    exact_rows(800, 700, c07, 252, 10, &[&[0, 30, 225, 0], &[0, 27, 228, 0]]);
    exact_rows(800, 700, c07, 517, 259, &[&[74, 77, 80, 83]]);
}

/// 変形の項が大きく打ち消し合う細い線（4 回目のレビューの重大 1）：f32 で写すと点が 1,000 画素ほどずれ、f64 の点で測る
/// 見積もりを外れた（計画が Limit、範囲の見積もりが全体の見積もりを超えた）。f32 の写しが f64 の写しから 1/4 画素を超えて
/// ずれれば f64 で写す（ADR-188 (1)。Chrome は座標を f32 で読むので何も描かず、sumie は f64 の点の短い破線を描く：
/// ADR-187 (5)(a) の既知の差）。f32 の丸めが短い区間を延ばす破線（5 回目のレビューの中 1。区間 0.0001 が f32 で 0.0078）は、
/// 破線の部分の数を計画が歩く f32 の弦の長さで数え、pathLength の倍も歩きの長さで決めうる（ADR-188 (2)(3)）。
#[test]
fn cancelling_terms_fit_estimates() {
    let path = "<path d=\"M8589935103.9 8589935103.9 L8589935104.1 8589935104.1\" stroke-dasharray=\"1 1\"/>";
    let zig = " L2000000.4 50 L2000000.3 50".repeat(200);
    for body in [
        format!("<g transform=\"translate(-8589934804 -8589934804)\">{path}</g>"),
        format!("<g transform=\"translate(-8589934804 -8589934804)\" opacity=\"0.5\">{path}</g>"),
        format!(
            "<g transform=\"translate(-8589934804 -8589934804)\">{}</g>",
            path.replace(" stroke-dasharray=\"1 1\"", "")
        ),
        "<g transform=\"translate(-100000 0)\"><path d=\"M100000.3007 50 L100000.3008 50\" \
         stroke-dasharray=\"0.0001 0.0001\"/></g>"
            .to_string(),
        "<g transform=\"translate(-100000 0)\"><path d=\"M100000.3007 50 L100000.3008 50\" pathLength=\"1\" \
         stroke-dasharray=\"0.01 0.01\"/></g>"
            .to_string(),
        format!(
            "<g transform=\"translate(-100000 0)\"><path d=\"M100000.3007 50{}\" stroke-dasharray=\"0.002 0.002\"/></g>",
            " L100000.3008 50 L100000.3007 50".repeat(20)
        ),
        "<g transform=\"translate(-100000 0)\" opacity=\"0.5\"><path d=\"M100000.3007 50 Q100000.3008 50 100000.3007 \
         50.0001\" stroke-dasharray=\"0.0001 0.0001\"/></g>"
            .to_string(),
        // pathLength の歩きの長さ：metric なし（non-scaling）・metric あり（回した変形）・2 次・3 次・弧（6 回目のレビューの軽微 2）
        format!(
            "<g transform=\"scale(0.5) translate(-2000000 0)\"><path d=\"M2000000.3 50{zig}\" pathLength=\"3\" \
             stroke-dasharray=\"0.001 0.001\" vector-effect=\"non-scaling-stroke\"/></g>"
        ),
        format!(
            "<g transform=\"translate(150 150) rotate(33) translate(-2000000 0)\"><path d=\"M2000000.3 50{zig}\" \
             pathLength=\"3\" stroke-dasharray=\"0.001 0.001\"/></g>"
        ),
        format!(
            "<g transform=\"translate(-2000000 0)\"><path d=\"M2000000.3 50{}\" pathLength=\"2\" \
             stroke-dasharray=\"0.001 0.001\"/></g>",
            " Q2000000.35 50.1 2000000.4 50 Q2000000.35 49.9 2000000.3 50".repeat(100)
        ),
        format!(
            "<g transform=\"translate(-2000000 0)\"><path d=\"M2000000.3 50{}\" pathLength=\"2\" \
             stroke-dasharray=\"0.001 0.001\"/></g>",
            " C2000000.35 50.1 2000000.31 49.9 2000000.4 50 C2000000.35 49.9 2000000.38 50.1 2000000.3 50".repeat(60)
        ),
        format!(
            "<g transform=\"translate(-2000000 0)\"><path d=\"M2000000.3 50{}\" pathLength=\"2\" \
             stroke-dasharray=\"0.001 0.001\"/></g>",
            " A0.05 0.05 0 0 1 2000000.4 50 A0.05 0.05 0 0 1 2000000.3 50".repeat(60)
        ),
    ] {
        let src = doc(1200, 1200, &body);
        for head in [[0u8, 0, 0, 0], [1, 3, 5, 7], [2, 40, 3, 20], [3, 0, 60, 9], [5, 90, 90, 1], [7, 1, 1, 50]] {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let out = crate::fuzzing::render_ops(&data);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {body}");
        }
    }
}

/// 小さな円の pathLength の倍（6 回目のレビューの中 1。ADR-189 (1)）：描く座標系の半径が 3 画素ほどより小さな円は、細い線の
/// 歩き（120° までの conic を 2 次曲線として分けた弦）が f64 の長さ（`Flat::Tol` の弦）の 1 ＋ 1/64 倍を超えるので、倍を
/// 歩きの長さで決める。Chrome（`--disable-gpu`）の α との差の和が、f64 の長さで倍を決めていた daaee70 の値（半径 2.6 で
/// 478、2.9 で 691）より小さい（今は 425・617。Chrome とちょうど同じではない：円の平坦化の違いが残る）。
#[test]
fn small_circle_path_lengths_measure_the_hairline_walk() {
    let cases: [(&str, u32, [[u8; 8]; 8]); 2] = [
        (
            "2.6",
            450,
            [
                [0, 0, 0, 9, 10, 0, 0, 0],
                [0, 0, 61, 124, 89, 90, 0, 0],
                [0, 67, 68, 0, 0, 83, 65, 0],
                [12, 154, 0, 0, 0, 0, 103, 3],
                [5, 105, 0, 0, 0, 0, 158, 7],
                [0, 63, 85, 0, 0, 72, 63, 0],
                [0, 0, 90, 88, 124, 58, 0, 0],
                [0, 0, 0, 9, 6, 0, 0, 0],
            ],
        ),
        (
            "2.9",
            650,
            [
                [0, 0, 0, 59, 37, 0, 0, 0],
                [0, 5, 127, 98, 54, 157, 0, 0],
                [6, 90, 2, 0, 0, 6, 123, 2],
                [69, 113, 0, 0, 0, 0, 65, 34],
                [36, 65, 0, 0, 0, 0, 115, 66],
                [2, 122, 7, 0, 0, 5, 92, 1],
                [0, 0, 158, 56, 99, 123, 3, 0],
                [0, 0, 0, 37, 55, 0, 0, 0],
            ],
        ),
    ];
    for (r, most, chrome) in cases {
        let body = format!(
            "<circle cx=\"20\" cy=\"20\" r=\"{r}\" pathLength=\"100\" stroke-dasharray=\"7 3\" stroke-width=\"0.8\"/>"
        );
        let a = alpha_at(&doc(40, 40, &body));
        let mut sum = 0u32;
        for y in 0..40u32 {
            for x in 0..40u32 {
                let inside = (16..24).contains(&x) && (16..24).contains(&y);
                let want = if inside { chrome[(y - 16) as usize][(x - 16) as usize] } else { 0 };
                sum += u32::from(a(x, y).abs_diff(want));
            }
        }
        assert!(sum <= most, "半径 {r}：Chrome との差の和 {sum} > {most}");
    }
}

/// 破線の細い線の辺を弦とタイルの組ごとに数える見積もり（ADR-191）が、タイルの境に沿う線・境の角を通る線・角でちょうど
/// 始まる部分・長さ 0 の部分・奇数個の破線・境をまたぐ曲線と 1 つのタイルに収まる曲線・歪める変形・長い歩き（境が
/// f32 の長さで角に寄る）でも、見積もり ≥ 実際。
#[test]
fn dashed_hairline_tiles_fit_estimates() {
    let along = |y: f64| format!("M0 {y} H600 M{y} 0 V520 ");
    let seams: String = [254.0, 254.5, 255.0, 255.5, 256.9, 508.4, 509.0, 510.2].iter().map(|&v| along(v)).collect();
    let stairs: String = " h10 v10 h-10 v10".repeat(40);
    let docs = [
        // タイルの境に沿う線（部分ごとに 2 つのタイル）と境の角を通る斜めの線
        format!("<path d=\"{seams}\" stroke-dasharray=\"0.3 0.2\" stroke-linecap=\"round\"/>"),
        format!("<path d=\"{seams}\" stroke-dasharray=\"0.05\" stroke-linecap=\"square\"/>"),
        format!("<path d=\"{seams}\" stroke-dasharray=\"0 0.7\" stroke-linecap=\"round\"/>"),
        "<path d=\"M200 200 L310 310 M560 460 L200 200 M509 0 L509.3 520 M0 255.2 L600 254.8\" stroke-dasharray=\"0.11 0.07 0.05\" stroke-linecap=\"square\"/>".into(),
        // 角でちょうど始まる部分（10 10・0 10）と隙間 0 の破線を、境の上の階段で
        format!(
            "<path d=\"M250 250{stairs}\" stroke-dasharray=\"10 10\" stroke-linecap=\"round\"/><path d=\"M500 249.5{stairs}\" stroke-dasharray=\"0 10\" stroke-linecap=\"square\"/><path d=\"M250 505{stairs}\" stroke-dasharray=\"10 0\" stroke-linecap=\"round\"/>"
        ),
        // 境をまたぐ曲線と、1 つのタイルに収まる小さな曲線の多数と、境の角に中心を置く円
        format!(
            "<path d=\"M0 255 Q300 250 600 258 M100 0 C300 600 400 -100 509 520\" stroke-dasharray=\"0.2 0.1\" stroke-linecap=\"round\"/><path d=\"{}\" stroke-dasharray=\"0.07\"/><circle cx=\"255\" cy=\"255\" r=\"3\" stroke-dasharray=\"0.01 0.02\" stroke-linecap=\"square\"/><circle cx=\"509\" cy=\"255\" r=\"40\" stroke-dasharray=\"0.3\"/>",
            "M100 100 q3 3 6 0 t6 0 t6 0 ".repeat(30)
        ),
        // 境の上の破線と、1 つのタイルに収まる小さな円の多数（部分が円の中の角をまたぐ）を同じ path に
        format!(
            "<path d=\"M0 254.9 H600{}\" stroke-dasharray=\"5 0.01\" stroke-linecap=\"round\"/>",
            " M100 100 a1 1 0 1 0 2 0 a1 1 0 1 0 -2 0 m3 0".repeat(300)
        ),
        // 閉じた部分パス（全体が線・隙間あり）を境の上に
        "<path d=\"M10 255 H509 V510 H10 Z M255 10 L400 255 L255 400 Z\" stroke-dasharray=\"1000\" stroke-linecap=\"round\"/><path d=\"M10 255 H509 V510 H10 Z\" stroke-dasharray=\"0.7 0.3\" stroke-dashoffset=\"0.45\" stroke-linecap=\"square\"/>".into(),
        // 歪める変形（要素の座標系の長さで区切る）と縮める変形
        "<g transform=\"matrix(1 0 3 1 -500 0)\"><path d=\"M0 255 H600 M170 0 V520\" stroke-width=\"0.3\" stroke-dasharray=\"0.1 0.1\" stroke-linecap=\"round\"/></g><g transform=\"scale(0.01 1)\"><path d=\"M0 255.3 H60000\" stroke-dasharray=\"30 20\" stroke-linecap=\"square\"/></g>".into(),
        // 長い歩き：遠くから来て境の上の角を通る（境が f32 の長さで角に寄る）
        "<path d=\"M-1000000 255 H300 V400 H509 V0\" stroke-dasharray=\"0.01 0.01\" stroke-linecap=\"round\"/><path d=\"M-3000000 254.5 H254.5 V600\" stroke-dasharray=\"0.3\" stroke-linecap=\"square\"/>".into(),
    ];
    for (i, body) in docs.iter().enumerate() {
        let src = doc(600, 520, body);
        let mut reached = 0;
        for head in [[0u8, 0, 0, 0], [1, 3, 5, 7], [2, 40, 3, 20], [3, 0, 60, 9], [5, 90, 90, 1], [7, 1, 1, 50]] {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let (limits, rl) = (crate::limits::Limits::DEFAULT, crate::limits::RenderLimits::DEFAULT);
            let out = crate::fuzzing::render_ops_limited(&data, &crate::Resources::NONE, &limits, &rl);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{head:?} {i}");
            reached += usize::from(out.reached);
        }
        assert!(reached >= 3, "{reached} {i}");
    }
}

/// 密な破線の細い線の見積もりは、実際の手間に近い（ADR-191。前は計画で 4〜5 倍、描く段で 10 倍ほど。弦とタイルの組ごとに
/// 数える前の式に戻すと超える）。タイルの境に沿う線と斜めの線、奇数個の破線（2 度並べた 1 周に数える）。
#[test]
fn dense_hairline_dashes_are_estimated_closely() {
    let cases = [
        (
            "<path d=\"M0 10 L600 300 M0 255 H600 M300 0 V520 M0 520 L600 0\" stroke-width=\"0.5\" stroke-dasharray=\"3 2\"/>",
            1.4,
            1.6,
        ),
        (
            "<path d=\"M0 10 L600 300 M0 255 H600 M300 0 V520 M0 520 L600 0\" stroke-dasharray=\"0.7\" stroke-linecap=\"round\"/>",
            1.4,
            1.6,
        ),
        ("<path d=\"M5 5 L595 515 M509 0 V520\" stroke-dasharray=\"0.05 0.05\" stroke-linecap=\"square\"/>", 1.4, 1.6),
    ];
    for (body, plan_most, render_most) in cases {
        let src = doc(600, 520, body);
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::Resources::NONE, &Never).unwrap();
        let est = t.estimate_watch(&RenderOptions::DEFAULT, &Never, &mut crate::doc::Watch::default()).unwrap();
        let mut pw = crate::doc::Watch::default();
        let plan = t.plan_watch(&RenderOptions::DEFAULT, crate::plan::Quality::DEFAULT, &Never, &mut pw).unwrap();
        let (w, h) = (plan.width, plan.height);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut rw = crate::doc::Watch::default();
        let rect = PixelRect { x: 0, y: 0, width: w, height: h };
        let mut pm = PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap();
        plan.render_region_watch(rect, &mut pm, &Never, &mut rw).unwrap();
        let (p, r) = (est.plan.work as f64 / pw.work as f64, est.render.work as f64 / rw.work as f64);
        assert!((1.0..=plan_most).contains(&p), "計画 {p} {body}");
        assert!((1.0..=render_most).contains(&r), "描く段 {r} {body}");
    }
}

/// 細い線の節ごとの辺と回る列の見積もり（[`bound_node`] の辺の数と置く回数の半分）の和と、計画の細い線の項目の実際（辺の数と
/// `cells`）の和：(辺の見積もり, 実際の辺, 列の見積もり, 実際の列)。全体の手間はほかの項のゆとりで下回りを隠すので、辺と列を
/// 別に見る（ADR-192。単位 G の 1 回目のレビュー）。既定の上限で計画が断るなら None。
fn hair_bounds(src: &str, scale: f64) -> Option<(u64, u64, u64, u64)> {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::Resources::NONE, &Never).unwrap();
    let opts = RenderOptions { scale, limits: crate::limits::RenderLimits::DEFAULT };
    let plan = t.plan(&opts, &Never).ok()?;
    let canvas = PixelBox { x0: 0, y0: 0, x1: i64::from(plan.width), y1: i64::from(plan.height) };
    let b = Budget::new(crate::error::Stage::Plan, u64::MAX, u64::MAX, &Never);
    let (mut e_est, mut s_est) = (0, 0);
    for n in t.nodes.as_slice() {
        let bd = bound_node(&t, n, &DrawFrame::canvas(scale), Area::whole(canvas), Quality::DEFAULT, &b).unwrap();
        if bd.hair {
            e_est += bd.edges;
            s_est += bd.hair_puts / 2;
        }
    }
    let (mut e_act, mut s_act) = (0, 0);
    for it in plan.items.as_slice().iter().filter(|it| it.is_hair()) {
        e_act += u64::from(it.edges[1]);
        s_act += it.cells;
    }
    Some((e_est, e_act, s_est, s_act))
}

/// 破線の細い線の辺と回る列の見積もり ≥ 実際を、節ごとの数で確かめる（ADR-191 (3) の項ごと。ADR-192）：タイルの境に沿う線・
/// 境の角・階段・境をまたぐ曲線と 1 つのタイルに収まる曲線・閉じた矩形・遠い線を、破線と端と変形と倍率の組で。長い破線
/// （`1000 0.01`）の 1 つのタイルに収まる円は曲線の中の角をまたぐ分（セルの点）が要る（消すと辺 27 < 32）。
#[test]
fn dashed_hairline_edges_and_columns_fit_node_bounds() {
    let lines = [
        "M0 254.5 H600 M-5 509 H605".to_string(),
        "M254.5 0 V520 M509 -5 V525".to_string(),
        "M0 0 L520 520 M0 509 L509 0 M253 0 L256 520".to_string(),
        format!("M250 250{}", " h1 v1".repeat(60)),
        format!("M254 0{}", " h1 v1 h-1 v1".repeat(40)),
        "M0 255 Q300 250 600 258 M100 0 C300 600 400 -100 509 520".to_string(),
        "M240 254 q3 3 6 0 t6 0 t6 0 ".repeat(10),
        " M253 255 a2 2 0 1 0 4 0 a2 2 0 1 0 -4 0 m0 0".repeat(20),
        "M10 255 H509 V510 H10 Z M-100000 254.5 H600".to_string(),
    ];
    let dashes = ["0.3 0.2", "0.05", "1 0", "0 0.3", "0.11 0.07 0.05", "3 2", "1 1", "1000 0.01"];
    let frames = ["", "matrix(1 0 3 1 -500 0)", "scale(1 0.3)", "rotate(45 255 255)"];
    let mut cases = Vec::new();
    for (i, d) in lines.iter().enumerate() {
        for (j, dash) in dashes.iter().enumerate() {
            // 端と変形は組ごとに回す（全部の組は多すぎる）
            let cap = ["butt", "round", "square"][(i + j) % 3];
            let tf = frames[(i * 3 + j) % 4];
            cases.push(format!(
                "<g transform=\"{tf}\"><path d=\"{d}\" stroke-dasharray=\"{dash}\" stroke-linecap=\"{cap}\"/></g>"
            ));
        }
    }
    // レビューで狙った形：1 つのタイルに収まる長い破線の円（round・square）と多数の円、隙間 0 の直線、弦と同じ長さの破線の階段
    for cap in ["round", "square"] {
        cases.push(format!(
            "<circle cx=\"100\" cy=\"100\" r=\"40\" stroke-dasharray=\"1000 0.01\" stroke-linecap=\"{cap}\"/>"
        ));
    }
    cases.push(
        (0..20)
            .map(|i| {
                format!(
                    "<circle cx=\"{}\" cy=\"128\" r=\"{}\" stroke-dasharray=\"1000 0.01\"/>",
                    128 + i % 3,
                    20 + i * 5
                )
            })
            .collect(),
    );
    cases.push(format!(
        "<path d=\"M20 20{}\" stroke-dasharray=\"1000 0.01\" stroke-linecap=\"round\"/>",
        " q3 3 6 0 t6 0".repeat(15)
    ));
    cases.push(
        "<path d=\"M0 254.5 H600\" stroke-dasharray=\"1 0\"/><path d=\"M0.5 100.5 H600\" stroke-dasharray=\"1 0\"/>"
            .into(),
    );
    cases.push(format!(
        "<path d=\"M20.5 20.5{}\" stroke-dasharray=\"1 1\" stroke-linecap=\"round\"/>",
        " h1 v1".repeat(100)
    ));
    cases.push(format!(
        "<path d=\"M20.5 20.5{}\" stroke-dasharray=\"2 1\" stroke-linecap=\"square\"/>",
        " h1 v1".repeat(100)
    ));
    cases.push(format!("<path d=\"M0 100.5{}\" stroke-dasharray=\"1 0 1 1\"/>", " h1".repeat(590)));
    for body in &cases {
        let src = doc(600, 520, body);
        for scale in [1.0, 0.5, 2.0] {
            let (ee, ea, se, sa) = hair_bounds(&src, scale).unwrap();
            assert!(ee >= ea, "辺 {ee} < {ea}（倍率 {scale}）{body}");
            assert!(se >= sa, "列 {se} < {sa}（倍率 {scale}）{body}");
        }
    }
}

/// 境の近くの破線の細い線を種つきの乱数で組み立て（ADR-191 (6) の乱数の試しの小さな形。ADR-192）、どの段も見積もり ≥ 実際・
/// 範囲 = 全体の切り出しと、節ごとの辺と列の見積もり ≥ 実際を確かめる。
#[test]
fn random_dashed_hairlines_near_seams_fit_estimates() {
    use sumie_testkit::chacha::ChaCha;
    let num = |r: &mut ChaCha, lo: f64, hi: f64| lo + (hi - lo) * r.unit_f64();
    let pt = |r: &mut ChaCha| {
        if r.chance(1, 2) {
            [254.0, 255.0, 509.0, 0.0, 600.0, 520.0][r.below(6) as usize] + num(r, -4.0, 4.0)
        } else {
            num(r, -50.0, 650.0)
        }
    };
    let (mut reached, mut n) = (0, 0);
    for seed in 0..120u64 {
        let mut r = ChaCha::from_u64(seed);
        let mut d = String::new();
        for _ in 0..1 + r.below(3) {
            d.push_str(&format!("M{:.3} {:.3} ", pt(&mut r), pt(&mut r)));
            for _ in 0..1 + r.below(10) {
                match r.below(7) {
                    0 => d.push_str(&format!("L{:.3} {:.3} ", pt(&mut r), pt(&mut r))),
                    1 => d.push_str(&format!("H{:.3} ", pt(&mut r))),
                    2 => d.push_str(&format!("V{:.3} ", pt(&mut r))),
                    3 => d.push_str(&format!(
                        "Q{:.3} {:.3} {:.3} {:.3} ",
                        pt(&mut r),
                        pt(&mut r),
                        pt(&mut r),
                        pt(&mut r)
                    )),
                    4 => {
                        let v: Vec<f64> = (0..6).map(|_| pt(&mut r)).collect();
                        d.push_str(&format!(
                            "C{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} ",
                            v[0], v[1], v[2], v[3], v[4], v[5]
                        ));
                    }
                    5 => {
                        let rx = num(&mut r, 0.5, 40.0);
                        let ry = rx * num(&mut r, 0.3, 1.0);
                        let large = r.below(2);
                        d.push_str(&format!("A{rx:.3} {ry:.3} 0 {large} 1 {:.3} {:.3} ", pt(&mut r), pt(&mut r)));
                    }
                    _ => d.push_str(&format!("l{:.3} {:.3} ", num(&mut r, -3.0, 3.0), num(&mut r, -3.0, 3.0))),
                }
            }
            if r.chance(1, 3) {
                d.push_str("Z ");
            }
        }
        let dash = match r.below(6) {
            0 => format!("{:.4}", num(&mut r, 0.001, 0.5)),
            1 => format!("{:.4} {:.4}", num(&mut r, 0.0, 2.0), num(&mut r, 0.0, 2.0)),
            2 => format!("{:.4} {:.4} {:.4}", num(&mut r, 0.0, 1.0), num(&mut r, 0.0, 1.0), num(&mut r, 0.0, 1.0)),
            3 => "0 1".into(),
            4 => format!("{:.4} 0", num(&mut r, 0.1, 3.0)),
            _ => format!("{:.3} {:.3}", num(&mut r, 1.0, 30.0), num(&mut r, 0.0, 10.0)),
        };
        let cap = *r.pick(&["butt", "round", "square"]).unwrap();
        let tf = *r
            .pick(&[
                "",
                "rotate(17 300 260)",
                "matrix(1 0 2 1 -300 0)",
                "scale(0.5 1.7)",
                "translate(0.37 0.61)",
                "scale(1.3)",
            ])
            .unwrap();
        let w = *r.pick(&["1", "0.5", "0.1"]).unwrap();
        let off = num(&mut r, 0.0, 3.0);
        let src = doc(
            600,
            520,
            &format!(
                "<g transform=\"{tf}\"><path d=\"{d}\" stroke-width=\"{w}\" stroke-dasharray=\"{dash}\" stroke-dashoffset=\"{off:.3}\" stroke-linecap=\"{cap}\"/></g>"
            ),
        );
        for head in [[0u8, 0, 0, 0], [1, 3, 5, 7], [6, 2, 200, 4]] {
            let mut data = head.to_vec();
            data.extend_from_slice(src.as_bytes());
            let (limits, rl) = (crate::limits::Limits::DEFAULT, crate::limits::RenderLimits::DEFAULT);
            let out = crate::fuzzing::render_ops_limited(&data, &crate::Resources::NONE, &limits, &rl);
            assert_eq!(out.check, crate::fuzzing::Check::Ok, "{seed} {head:?} {src}");
            reached += usize::from(out.reached);
            n += 1;
        }
        for scale in [1.0, 0.5] {
            // 既定の上限で断る文書（極小の破線の長い線）は数えない（上の render_ops_limited が安全に断ることを確かめた）
            let Some((ee, ea, se, sa)) = hair_bounds(&src, scale) else { continue };
            assert!(ee >= ea && se >= sa, "{seed} 辺 {ee}/{ea} 列 {se}/{sa}（倍率 {scale}）{src}");
        }
    }
    // 多くは描く段まで届く（境の近くの破線の細い線を試している）
    assert!(reached * 10 >= n * 8, "{reached}/{n}");
}

/// 見積もりの段は、破線の細い線の弦ごとのタイルの歩き（[`crate::raster::hair::hair_tile_cover`]）にタイルごとに
/// [`crate::raster::hair::HAIR_COVER_TILE`] を払う（ADR-192 (2)・ADR-193。前は `cost::OP_STEP` だけで、時間 ≤ 手間 × 2 ns を
/// 破った）。1024² の横の線 8,192 本は、どれも x のタイル 4 つ以上を歩く。タイル 1 つは約 29 ns（M4 Max の release）なので、
/// 2 ns／単位に収めるにはタイルごとに 16 単位以上を払う。見積もりの段の手間は中止の印を読んだ回数（手間の
/// [`crate::budget::CANCEL_INTERVAL`] ごとに 1 回）で読み、破線と実線の差を比べる。
#[test]
fn hairline_dash_cover_walk_is_paid_per_tile() {
    struct Polls(std::sync::atomic::AtomicU64);
    impl crate::Cancel for Polls {
        fn cancelled(&self) -> bool {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            false
        }
    }
    let n = 8192u64;
    let polls = |dash: &str| {
        let body: String =
            (0..n).map(|i| format!("<path d=\"M0 {:.3} H1024\"{dash}/>", i as f64 * 1024.0 / n as f64)).collect();
        let src = doc(1024, 1024, &body);
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::Resources::NONE, &Never).unwrap();
        let p = Polls(std::sync::atomic::AtomicU64::new(0));
        t.estimate(&RenderOptions::DEFAULT, &p).unwrap();
        p.0.load(std::sync::atomic::Ordering::Relaxed)
    };
    let (dashed, solid) = (polls(" stroke-dasharray=\"3 2\""), polls(""));
    let paid = n * 4 * 16;
    // 印は手間の間隔ごとに読むので、差は ±1 回ずれうる
    assert!((dashed - solid + 1) * crate::budget::CANCEL_INTERVAL >= paid, "{dashed} {solid}");
}
