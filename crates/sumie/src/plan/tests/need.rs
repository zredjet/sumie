//! 合成した要る範囲（負の原点・キャンバスの外へ出るもの・キャンバスの内のもの）で、見積もり → 計画 → 範囲の描画を通す
//! （M4 の単位 D1。ADR-204）。filter のない文書では描く木の要る範囲はいつもキャンバスなので、この道は試験だけが通す。

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::doc::Watch;

/// 標準の base64（試しの画像の data: の URL）。
fn base64(b: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let v =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                s.push(A[((v >> (18 - 6 * k)) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// 試しの画像（ファズのデコーダの形：幅・高さ・道と、くり返す RGBA8 の画素）の data: の URL。
fn image_url() -> String {
    let body = [5u8, 4, 0, 200, 40, 30, 255, 10, 220, 30, 200, 0, 0, 90, 120, 250, 250, 250, 255];
    format!("data:image/x-sumie-fuzz;base64,{}", base64(&body))
}

/// 読んで木を作る（幅 `w`・高さ `h`。試しの画像はファズのデコーダで読む）。
fn tree_sized(body: &str, attrs: &str, w: u32, h: u32) -> Tree {
    let src = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\"{attrs}>{body}</svg>");
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap()
}

/// 100 × 100 の木。
fn tree_of(body: &str, attrs: &str) -> Tree {
    tree_sized(body, attrs, 100, 100)
}

/// 描く木の描く先の箱 `main` で、既定の上限で見積もって計画する（計画の勘定は見積もりを上限にする：超えれば落ちる）。要る
/// 範囲の全体の範囲の見積もりは、全体を描く見積もりを超えない（FR-OUT-06）。
fn try_plan_area(t: &Tree, main: Area) -> Result<Plan, Error> {
    let opts = RenderOptions::DEFAULT;
    let q = Quality::DEFAULT;
    let px = t.pixel_size(1.0)?;
    let lim = &opts.limits;
    let eb = Budget::new(Stage::Estimate, lim.estimate_work, lim.estimate_bytes, &Never);
    let tb = Budget::new(Stage::Plan, lim.plan_work, lim.estimate_bytes, &Never);
    let (est, tot) = t.estimate_body(&opts, q, main, &eb, &tb)?;
    let pb = Budget::new(Stage::Plan, est.plan.work, est.plan.peak_bytes, &Never);
    let mut plan = t.plan_in(&pb, px, &main, tot, &opts, q)?;
    crate::render::render_tiles(&mut plan, &pb)?;
    assert!(Watch::of(&pb).max_spend < CANCEL_INTERVAL);
    let (whole, _) = plan.view().estimate_in(main.need, &Never, &mut Watch::default())?;
    assert!(whole.work <= est.render.work, "{} {}", whole.work, est.render.work);
    assert!(whole.peak_bytes <= est.render.peak_bytes, "{} {}", whole.peak_bytes, est.render.peak_bytes);
    Ok(plan)
}

/// [`try_plan_area`] が通るもの。
fn plan_area(t: &Tree, main: Area) -> Plan {
    try_plan_area(t, main).unwrap()
}

/// 範囲 `r` を描く（範囲の見積もりを上限にする）。
fn draw(plan: &Plan, r: PixelBox) -> Vec<u8> {
    let view = plan.view();
    let (rest, needs) = view.estimate_in(r, &Never, &mut Watch::default()).unwrap();
    let rb = Budget::new(Stage::Render, rest.work, rest.peak_bytes, &Never);
    let (w, h) = (r.width() as u32, r.height() as u32);
    let mut data = vec![0u8; (w * h * 4) as usize];
    view.render_in(&rb, r, needs, &mut PixmapMut::new(&mut data, w, h, (w * 4) as usize).unwrap()).unwrap();
    assert!(Watch::of(&rb).max_spend < CANCEL_INTERVAL);
    data
}

/// 見積もって計画し、範囲 `r` を描く。
fn render_area(t: &Tree, main: Area, r: PixelBox) -> Vec<u8> {
    draw(&plan_area(t, main), r)
}

/// 公開の道で全体を描いた画素。
fn public(t: &Tree) -> Vec<u8> {
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.width, plan.height);
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    px
}

/// `n` の画素 `full` から `r`（`n` の内）を切り出す。
fn crop(full: &[u8], n: PixelBox, r: PixelBox) -> Vec<u8> {
    let w = n.width() as usize;
    let mut out = Vec::new();
    for y in r.y0..r.y1 {
        let a = ((y - n.y0) as usize * w + (r.x0 - n.x0) as usize) * 4;
        out.extend_from_slice(&full[a..a + r.width() as usize * 4]);
    }
    out
}

/// 2 つの画素の列の、成分の差の絶対値の最大。
fn max_diff(a: &[u8], b: &[u8]) -> i32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (i32::from(*x) - i32::from(*y)).abs()).max().unwrap_or(0)
}

const CANVAS: PixelBox = PixelBox { x0: 0, y0: 0, x1: 100, y1: 100 };

/// キャンバスの内の画素が、要る範囲 ≠ キャンバスのとき公開の道とずれうる形（ADR-204）。
#[derive(Clone, Copy, PartialEq, Debug)]
enum Drift {
    /// ずれない
    Exact,
    /// キャンバスの辺をまたぐ細い線：要る範囲がキャンバスの外へ出ると端のタイルの切り取りが延びて ±2 まで
    CrossingHair,
    /// 層の中のグラデーション：ディザの原点は層の項目の箱（節の箱 ∩ 要る範囲）の左上なので、その左上がキャンバスの全体の
    /// ときと違えば ±2 まで
    LayerDither,
}

/// 試しの文書。どれもキャンバスの外へ出る中身を持つ。
struct Doc {
    /// 中身
    body: String,
    /// 根の属性
    attrs: &'static str,
    /// キャンバスの内が公開の道とずれうる形
    drift: Drift,
    /// 中身を (40, 24) ずらしてキャンバスの内に描いたものと、要る範囲の画素がビット単位で同じか（細い線のタイルと画像の歩みは
    /// 格子に結ぶので、ずらすと値が変わる。ディザの周期の倍数だけずらす）
    shifts: bool,
}

/// 試しの文書の一覧。
fn docs() -> Vec<Doc> {
    let img = image_url();
    let d = |body: String, attrs: &'static str, drift: Drift, shifts: bool| Doc { body, attrs, drift, shifts };
    vec![
        // 塗り・太い線・破線
        d(
            concat!(
                "<rect x=\"-30\" y=\"-20\" width=\"160\" height=\"40\" fill=\"#3a7\"/>",
                "<circle cx=\"-5\" cy=\"110\" r=\"25\" fill=\"none\" stroke=\"#a37\" stroke-width=\"7\" stroke-dasharray=\"9 4\"/>",
                "<path d=\"M-30 60 C20 -50 80 170 135 60\" fill=\"none\" stroke=\"#00f\" stroke-width=\"3\" stroke-linejoin=\"round\" stroke-linecap=\"square\"/>"
            )
            .into(),
            "",
            Drift::Exact,
            true,
        ),
        // 細い線（キャンバスの辺をまたぐ区間・破線・曲線）
        d(
            concat!(
                "<path d=\"M-35 -20 L139 127 M-10 50.5 H130 M50.5 -22 V128\" fill=\"none\" stroke=\"#000\" stroke-width=\"0.6\"/>",
                "<path d=\"M-30 90 Q50 -60 130 90\" fill=\"none\" stroke=\"#c00\" stroke-width=\"0.4\" stroke-dasharray=\"5 2\"/>"
            )
            .into(),
            "",
            Drift::CrossingHair,
            false,
        ),
        // 細い線（キャンバスの内だけの区間。外の画素は塗りが置く）
        d(
            concat!(
                "<path d=\"M20 30 L60 45 M70.3 90 L95.2 71.7\" fill=\"none\" stroke=\"#06c\" stroke-width=\"0.5\"/>",
                "<path d=\"M10 80 Q40 60 60 95\" fill=\"none\" stroke=\"#c60\" stroke-width=\"0.3\" stroke-dasharray=\"3 1.5\"/>",
                "<rect x=\"-30\" y=\"-20\" width=\"25\" height=\"15\" fill=\"#888\"/>"
            )
            .into(),
            "",
            Drift::Exact,
            false,
        ),
        // グラデーション（層なし）
        d(
            concat!(
                "<defs><linearGradient id=\"g\" x1=\"0\" x2=\"1\"><stop offset=\"0\" stop-color=\"#f00\"/><stop offset=\"1\" stop-color=\"#00f\"/></linearGradient>",
                "<radialGradient id=\"r\" gradientUnits=\"userSpaceOnUse\" cx=\"0\" cy=\"0\" r=\"80\"><stop offset=\"0\" stop-color=\"#ff0\"/><stop offset=\"1\" stop-color=\"#0a0\" stop-opacity=\"0.5\"/></radialGradient></defs>",
                "<rect x=\"-30\" y=\"-20\" width=\"170\" height=\"60\" fill=\"url(#g)\"/><ellipse cx=\"10\" cy=\"90\" rx=\"45\" ry=\"30\" fill=\"url(#r)\"/>"
            )
            .into(),
            "",
            Drift::Exact,
            true,
        ),
        // 層：不透明度・clip・mask・混ぜ方
        d(
            concat!(
                "<defs><clipPath id=\"c\"><circle cx=\"0\" cy=\"0\" r=\"60\"/></clipPath>",
                "<mask id=\"m\"><rect x=\"-40\" y=\"-40\" width=\"200\" height=\"200\" fill=\"#fff\" fill-opacity=\"0.6\"/></mask></defs>",
                "<g opacity=\"0.7\"><rect x=\"-30\" y=\"-20\" width=\"80\" height=\"80\" fill=\"#08f\"/><circle cx=\"60\" cy=\"20\" r=\"15\" fill=\"#f08\"/></g>",
                "<g clip-path=\"url(#c)\"><rect x=\"-35\" y=\"-20\" width=\"170\" height=\"140\" fill=\"#f80\"/></g>",
                "<rect x=\"-35\" y=\"60\" width=\"60\" height=\"60\" fill=\"#480\" clip-path=\"url(#c)\"/>",
                "<g mask=\"url(#m)\"><circle cx=\"100\" cy=\"100\" r=\"35\" fill=\"#0c4\"/></g>",
                "<rect x=\"60\" y=\"-10\" width=\"70\" height=\"50\" fill=\"#93c\" style=\"mix-blend-mode:multiply\"/>"
            )
            .into(),
            "",
            Drift::Exact,
            true,
        ),
        // 層の中のグラデーション（子が 2 つなので不透明度に畳まれず層になる）
        d(
            concat!(
                "<defs><linearGradient id=\"g\" x1=\"0\" x2=\"1\"><stop offset=\"0\" stop-color=\"#f00\"/><stop offset=\"1\" stop-color=\"#00f\" stop-opacity=\"0.6\"/></linearGradient></defs>",
                "<g opacity=\"0.7\"><rect x=\"-30\" y=\"-21\" width=\"170\" height=\"140\" fill=\"url(#g)\"/><circle cx=\"50\" cy=\"50\" r=\"20\" fill=\"url(#g)\"/></g>"
            )
            .into(),
            "",
            Drift::LayerDither,
            true,
        ),
        // pattern
        d(
            concat!(
                "<defs><pattern id=\"p\" width=\"13\" height=\"11\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(20)\">",
                "<rect width=\"7\" height=\"5\" fill=\"#c06\"/><path d=\"M0 0 L13 11\" stroke=\"#000\" stroke-width=\"0.5\"/></pattern></defs>",
                "<rect x=\"-30\" y=\"-20\" width=\"170\" height=\"140\" fill=\"url(#p)\"/>"
            )
            .into(),
            "",
            Drift::Exact,
            true,
        ),
        // marker（中の細い線は 1 枚の格子）
        d(
            concat!(
                "<defs><marker id=\"k\" markerWidth=\"12\" markerHeight=\"12\" refX=\"6\" refY=\"6\" markerUnits=\"userSpaceOnUse\" overflow=\"visible\">",
                "<path d=\"M0 0 L12 6 L0 12 Z\" fill=\"#a50\"/><path d=\"M-20 6 H30\" stroke=\"#000\" stroke-width=\"0.5\"/></marker></defs>",
                "<path d=\"M-20 -10 L50 50 L120 110\" fill=\"none\" stroke=\"#555\" stroke-width=\"2\" marker-start=\"url(#k)\" marker-mid=\"url(#k)\" marker-end=\"url(#k)\"/>"
            )
            .into(),
            "",
            Drift::Exact,
            true,
        ),
        // 画像（軸に沿う・最近傍・回す・1 行に収まる：キャンバスの辺の上・下・外の上と下）
        d(
            format!(
                concat!(
                    "<image href=\"{0}\" x=\"-20\" y=\"-15\" width=\"60\" height=\"45\" preserveAspectRatio=\"none\"/>",
                    "<image href=\"{0}\" x=\"80\" y=\"70\" width=\"40\" height=\"45\" preserveAspectRatio=\"none\" style=\"image-rendering:pixelated\"/>",
                    "<image href=\"{0}\" x=\"-20\" y=\"40\" width=\"60\" height=\"45\" preserveAspectRatio=\"none\" transform=\"rotate(15 10 60)\"/>",
                    "<image href=\"{0}\" x=\"-30\" y=\"99.6\" width=\"160\" height=\"0.7\" preserveAspectRatio=\"none\"/>",
                    "<image href=\"{0}\" x=\"-30\" y=\"-0.4\" width=\"160\" height=\"0.8\" preserveAspectRatio=\"none\"/>",
                    "<image href=\"{0}\" x=\"-30\" y=\"-5\" width=\"160\" height=\"1\" preserveAspectRatio=\"none\"/>",
                    "<image href=\"{0}\" x=\"-30\" y=\"110.3\" width=\"160\" height=\"0.6\" preserveAspectRatio=\"none\"/>"
                ),
                img
            ),
            "",
            Drift::Exact,
            false,
        ),
        // 根の層（背景と混ぜ方）
        d(
            "<rect x=\"-30\" y=\"40\" width=\"160\" height=\"30\" fill=\"#06c\" style=\"mix-blend-mode:screen\"/><circle cx=\"95\" cy=\"5\" r=\"20\" fill=\"#c30\"/>".into(),
            " style=\"background-color:#ffe8a0\"",
            Drift::Exact,
            true,
        ),
        // 根の層の中のグラデーション（根の層の箱 = 描く木の要る範囲の左上がディザの原点）
        d(
            concat!(
                "<defs><linearGradient id=\"g\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0\" stop-color=\"#0cf\"/><stop offset=\"1\" stop-color=\"#f0c\" stop-opacity=\"0.7\"/></linearGradient></defs>",
                "<rect x=\"-30\" y=\"-20\" width=\"170\" height=\"140\" fill=\"url(#g)\" style=\"mix-blend-mode:multiply\"/>"
            )
            .into(),
            " style=\"background-color:#ffe8a0\"",
            Drift::LayerDither,
            true,
        ),
    ]
}

/// キャンバスの外へ出る負の原点の要る範囲：範囲（負の原点・キャンバスの辺をまたぐもの・キャンバスの外だけのもの）で描いた
/// 画素は要る範囲の全体の切り出しとビット単位で同じで、見積もり ≥ 実際（勘定を見積もりで止める）。キャンバスの外の画素も
/// 描く。要る範囲 = キャンバスなら公開の道と同じ。キャンバスの内は公開の道と同じ（ずれうる形だけ ±2。[`Drift`]）。
#[test]
fn regions_of_a_negative_need_match_the_whole() {
    let need = PixelBox { x0: -37, y0: -23, x1: 141, y1: 129 };
    let main = Area::new(CANVAS, need);
    let regions = [
        need,
        PixelBox { x0: -37, y0: -23, x1: -1, y1: 5 },
        PixelBox { x0: -10, y0: -5, x1: 30, y1: 40 },
        PixelBox { x0: 90, y0: 95, x1: 141, y1: 129 },
        CANVAS,
        PixelBox { x0: 13, y0: -23, x1: 14, y1: 129 },
        PixelBox { x0: -37, y0: 64, x1: 141, y1: 65 },
        PixelBox { x0: -2, y0: -2, x1: 2, y1: 2 },
    ];
    for Doc { body, attrs, drift, .. } in docs() {
        let t = tree_of(&body, attrs);
        let plan = plan_area(&t, main);
        let full = draw(&plan, need);
        let outside = (need.y0..need.y1).any(|y| {
            (need.x0..need.x1).any(|x| {
                let inside = (0..100).contains(&x) && (0..100).contains(&y);
                let a = (((y - need.y0) * need.width() as i64 + (x - need.x0)) * 4 + 3) as usize;
                !inside && full[a] != 0
            })
        });
        assert!(outside, "キャンバスの外の画素がない：{body}");
        for r in regions {
            assert_eq!(draw(&plan, r), crop(&full, need, r), "{r:?} {body}");
        }
        let p = public(&t);
        assert_eq!(render_area(&t, Area::whole(CANVAS), CANVAS), p, "{body}");
        let max = max_diff(&crop(&full, need, CANVAS), &p);
        let tol = if drift == Drift::Exact { 0 } else { 2 };
        assert!(max <= tol, "{max} {drift:?} {body}");
    }
}

/// キャンバスの内の要る範囲：要る範囲の画素は公開の道の切り出しと同じ（細い線のタイル・画像の歩みは格子で決まる）。層の中の
/// グラデーションだけは、ディザの原点（層の箱 ∩ 要る範囲の左上）が要る範囲の左上に移ると ±2 まで（ADR-204）。
#[test]
fn needs_inside_the_canvas_keep_the_canvas_values() {
    for Doc { body, attrs, drift, .. } in docs() {
        let t = tree_of(&body, attrs);
        let p = public(&t);
        for need in [
            PixelBox { x0: 20, y0: 15, x1: 70, y1: 81 },
            PixelBox { x0: 0, y0: 0, x1: 70, y1: 81 },
            PixelBox { x0: 0, y0: 50, x1: 100, y1: 51 },
            PixelBox { x0: 97, y0: 0, x1: 100, y1: 100 },
        ] {
            let got = render_area(&t, Area::new(CANVAS, need), need);
            let max = max_diff(&got, &crop(&p, CANVAS, need));
            let moved = (need.x0, need.y0) != (0, 0);
            let tol = if drift == Drift::LayerDither && moved { 2 } else { 0 };
            assert!(max <= tol, "{max} {need:?} {body}");
        }
    }
}

/// キャンバスの外の画素の値：中身を (40, 24)（ディザの周期の倍数）ずらし、要る範囲がキャンバスの内に入る大きなキャンバスで
/// 描いたものと、要る範囲の画素がビット単位で同じ（細い線と画像の文書は除く。[`Doc::shifts`]）。
#[test]
fn pixels_outside_the_canvas_match_a_shifted_canvas() {
    let need = PixelBox { x0: -37, y0: -23, x1: 141, y1: 129 };
    let moved = PixelBox { x0: need.x0 + 40, y0: need.y0 + 24, x1: need.x1 + 40, y1: need.y1 + 24 };
    let big = PixelBox { x0: 0, y0: 0, x1: 190, y1: 160 };
    let mut n = 0;
    for Doc { body, attrs, shifts, .. } in docs() {
        if !shifts {
            continue;
        }
        let t = tree_of(&body, attrs);
        let full = render_area(&t, Area::new(CANVAS, need), need);
        let wide = format!("{attrs} viewBox=\"-40 -24 190 160\"");
        let s = tree_sized(&body, &wide, 190, 160);
        assert_eq!(full, crop(&public(&s), big, moved), "{body}");
        n += 1;
    }
    assert_eq!(n, 8);
}

/// 生成した文書（`svg_gen`）で、キャンバスを四方へ広げた要る範囲の範囲の描画が全体の切り出しと同じで、見積もり ≥ 実際。
/// 要る範囲 = キャンバスなら公開の道と同じ（木を作れない文書・公開の道か広げた要る範囲の見積もりが断る文書は飛ばす）。
#[test]
fn generated_documents_with_a_wider_need_match_the_whole() {
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(0x00D1_6E4E);
    let mut done = 0;
    for _ in 0..80 {
        let mut bytes = vec![0u8; 160];
        rng.fill(&mut bytes);
        let svg = sumie_testkit::svg_gen::svg(&bytes);
        let Ok(d) = crate::doc::parse(&svg, &crate::style::ParseOptions::DEFAULT, &Never) else { continue };
        let Ok(t) = d.build(&crate::fuzzing::fuzz_resources(), &Never) else { continue };
        let Ok(p) = t.plan(&RenderOptions::DEFAULT, &Never) else { continue };
        let Ok(px) = t.pixel_size(1.0) else { continue };
        let canvas = PixelBox { x0: 0, y0: 0, x1: i64::from(px.width), y1: i64::from(px.height) };
        let need = PixelBox { x0: -37, y0: -23, x1: canvas.x1 + 41, y1: canvas.y1 + 29 };
        let Ok(plan) = try_plan_area(&t, Area::new(canvas, need)) else { continue };
        let full = draw(&plan, need);
        let (x, y) = (rng.range(0, 60) as i64 - 37, rng.range(0, 40) as i64 - 23);
        for r in [
            PixelBox { x0: x, y0: y, x1: x + 1 + rng.range(0, 90) as i64, y1: y + 1 + rng.range(0, 70) as i64 },
            canvas,
            PixelBox { x0: -1, y0: need.y0, x1: 0, y1: need.y1 },
        ] {
            let r = r.intersect(&need);
            if !r.is_empty() {
                assert_eq!(draw(&plan, r), crop(&full, need, r), "{r:?} {}", String::from_utf8_lossy(&svg));
            }
        }
        let mut out = vec![0u8; (p.width * p.height * 4) as usize];
        p.render(&mut PixmapMut::new(&mut out, p.width, p.height, (p.width * 4) as usize).unwrap(), &Never).unwrap();
        assert_eq!(render_area(&t, Area::whole(canvas), canvas), out, "{}", String::from_utf8_lossy(&svg));
        done += 1;
    }
    assert!(done >= 40, "{done}");
}

/// 複数のタイルにまたがる要る範囲（キャンバスの外へ続くタイル・負の側・キャンバスの内・外だけ）：乱数の細い線（実線と破線）
/// で、範囲の描画は要る範囲の全体の切り出しと同じで、見積もり ≥ 実際。要る範囲 ⊆ キャンバスなら公開の道の切り出しと同じ。
#[test]
fn needs_across_many_tiles_match_the_whole() {
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(0x00D1_4EED);
    let mut at = |lo: f64, hi: f64| lo + (hi - lo) * rng.unit_f64();
    let canvas = PixelBox { x0: 0, y0: 0, x1: 600, y1: 520 };
    let needs = [
        PixelBox { x0: -330, y0: -45, x1: 1020, y1: 600 },
        PixelBox { x0: 300, y0: 260, x1: 560, y1: 515 },
        PixelBox { x0: 600, y0: 520, x1: 900, y1: 800 },
        PixelBox { x0: -300, y0: -200, x1: -10, y1: 30 },
    ];
    let mut drawn = [false; 4];
    for k in 0..12 {
        let mut body = String::new();
        for _ in 0..6 {
            let dash = if k % 2 == 0 {
                format!(" stroke-dasharray=\"{:.2} {:.2}\"", at(0.3, 9.0), at(0.3, 9.0))
            } else {
                String::new()
            };
            body.push_str(&format!(
                "<path d=\"M{:.2} {:.2} Q{:.2} {:.2} {:.2} {:.2} L{:.2} {:.2}\" fill=\"none\" stroke=\"#000\" stroke-width=\"{:.2}\"{dash}/>",
                at(-500.0, 1100.0),
                at(-400.0, 1000.0),
                at(-500.0, 1100.0),
                at(-400.0, 1000.0),
                at(-500.0, 1100.0),
                at(-400.0, 1000.0),
                at(-500.0, 1100.0),
                at(-400.0, 1000.0),
                at(0.2, 1.0),
            ));
        }
        let t = tree_sized(&body, "", 600, 520);
        let p = public(&t);
        for (i, need) in needs.into_iter().enumerate() {
            let plan = plan_area(&t, Area::new(canvas, need));
            let full = draw(&plan, need);
            drawn[i] |= full.chunks(4).any(|px| px[3] != 0);
            for sub in [
                PixelBox { x0: need.x0 + 3, y0: need.y0 + 5, x1: need.x0 + 200, y1: need.y1 - 2 },
                PixelBox { x0: need.x1 - 77, y0: need.y0, x1: need.x1, y1: need.y0 + 64 },
                PixelBox { x0: 253, y0: need.y0, x1: 256, y1: need.y1 },
            ] {
                let sub = sub.intersect(&need);
                if !sub.is_empty() {
                    assert_eq!(draw(&plan, sub), crop(&full, need, sub), "{need:?} {sub:?} {body}");
                }
            }
            if need.intersect(&canvas) == need {
                assert_eq!(full, crop(&p, canvas, need), "{need:?} {body}");
            }
        }
    }
    assert_eq!(drawn, [true; 4]);
}

/// 要る範囲は幾何の決まった箱（±2²² 画素）で切る（細い線のタイルの符号と固定小数の座標の前提。ADR-204）。
#[test]
fn needs_are_cut_to_the_geometry_box() {
    let e = 1i64 << 22;
    let a = Area::new(CANVAS, PixelBox { x0: -e - 9, y0: i64::MIN, x1: e + 1, y1: 40 });
    assert_eq!(a.need, PixelBox { x0: -e, y0: -e, x1: e, y1: 40 });
    assert_eq!(a.grid, CANVAS);
    assert_eq!(Area::whole(CANVAS).need, CANVAS);
    assert_eq!(a.hull_rows(), [-e, 100]);
    // 空の要る範囲（箱の外・逆転）は格子の左上の空の箱
    let empty = PixelBox { x0: 0, y0: 0, x1: 0, y1: 0 };
    for n in
        [PixelBox::EMPTY, PixelBox { x0: 3 * e, y0: 0, x1: 4 * e, y1: 9 }, PixelBox { x0: 50, y0: 9, x1: 40, y1: 90 }]
    {
        let a = Area::new(CANVAS, n);
        assert_eq!(a.need, empty, "{n:?}");
        assert_eq!(a.hull_rows(), [0, 100]);
    }
}

/// 空の要る範囲：何も描かずに見積もりと計画が通る（D2 の画面の外の filter の領域）。
#[test]
fn empty_needs_draw_nothing() {
    for Doc { body, attrs, .. } in docs() {
        let t = tree_of(&body, attrs);
        let plan = plan_area(&t, Area::new(CANVAS, PixelBox::EMPTY));
        let r = PixelBox { x0: 0, y0: 0, x1: 1, y1: 1 };
        let (est, _) = plan.view().estimate_in(r, &Never, &mut Watch::default()).unwrap();
        assert!(est.work < 1 << 20, "{} {body}", est.work);
    }
}
