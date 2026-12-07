//! 色の段の連鎖・feMerge の層・CSS の色の関数を、読む → 木 → 計画 → 描く の全体で Chrome 158 の出力と照らす（M4 の単位 E1a。
//! ADR-207）。源は 256 色の半透明の並びで、Chrome の値は 3 画素おきの 86 画素（`data`）。

use super::*;

mod data;
mod merge_rows;
mod rot_alpha;

/// 源の並び（x 番目の色は (x, 7x + 30, 13x + 100) mod 256、不透明度は ((37x mod 251) + 3) / 255 を小数 6 桁で）。
pub(super) fn ramp() -> String {
    (0..256u32)
        .map(|i| {
            let (g, b) = ((i * 7 + 30) % 256, (i * 13 + 100) % 256);
            let a = f64::from((i * 37) % 251 + 3) / 255.0;
            format!(
                "<rect x=\"{i}\" y=\"0\" width=\"1\" height=\"4\" fill=\"rgb({i},{g},{b})\" fill-opacity=\"{a:.6}\"/>"
            )
        })
        .collect()
}

/// 文書を描いて、2 行目（y = 1）の 3 画素おきの乗算済み RGBA8 を 16 進で返す。
pub(super) fn row(src: &str) -> String {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let (w, h) = (plan.width, plan.height);
    assert_eq!((w, h), (256, 4));
    let mut px = vec![0u8; (w * h * 4) as usize];
    plan.render(&mut PixmapMut::new(&mut px, w, h, (w * 4) as usize).unwrap(), &Never).unwrap();
    (0..256usize)
        .step_by(3)
        .flat_map(|x| px[(256 + x) * 4..(256 + x) * 4 + 4].to_vec())
        .map(|v| format!("{v:02x}"))
        .collect()
}

/// 違う画素の数と、頭の 3 つ（x・sumie・Chrome）。
pub(super) fn diff(got: &str, want: &str) -> (usize, Vec<(usize, &'static str)>) {
    let px = |s: &str, i: usize| s.get(i * 8..i * 8 + 8).unwrap_or("").to_string();
    let n = want.len() / 8;
    let bad: Vec<usize> = (0..n).filter(|&i| px(got, i) != px(want, i)).collect();
    let head = bad
        .iter()
        .take(3)
        .map(|&i| (i * 3, &*Box::leak(format!("{} ≠ {}", px(got, i), px(want, i)).into_boxed_str())))
        .collect();
    (bad.len(), head)
}

#[test]
fn color_filters_match_chrome() {
    let ramp = ramp();
    let doc = |defs: &str, attr: &str| {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"256\" height=\"4\">{defs}<g {attr}>{ramp}</g></svg>")
    };
    assert_eq!(row(&doc("", "")), data::SRC, "源");
    let mut bad = Vec::new();
    for (space, body, want) in data::FILTERS {
        let defs = format!(
            "<defs><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"256\" height=\"4\" color-interpolation-filters=\"{space}\">{body}</filter></defs>"
        );
        let (n, head) = diff(&row(&doc(&defs, "filter=\"url(#f)\"")), want);
        if n > 0 {
            bad.push(format!("{space} {body}：{n} 画素 {head:?}"));
        }
    }
    for (css, want) in data::CSS {
        let (n, head) = diff(&row(&doc("", &format!("style=\"filter:{css}\""))), want);
        if n > 0 {
            bad.push(format!("{css}：{n} 画素 {head:?}"));
        }
    }
    assert!(bad.is_empty(), "Chrome と違う：\n{}", bad.join("\n"));
}

/// CSS の色の関数だけの並びは、回転・斜めの下でも描く先の画素ごとに当てる（Chrome と同じ。ADR-207 (8)）：filter のない同じ絵の
/// 画素に連鎖を当てたものと同じ。blur() や url を含む並びは局所の面（縁で画素ごとの形と違う）。
#[test]
fn css_color_functions_apply_per_device_pixel() {
    use crate::filter::color::{apply, load8, premul, round_trip, store8};
    let art = "<rect width=\"60\" height=\"60\" fill=\"#f0c020\"/><circle cx=\"21\" cy=\"21\" r=\"15\" fill=\"#e03020\" fill-opacity=\"0.8\"/><circle cx=\"39\" cy=\"24\" r=\"13\" fill=\"#20a040\" fill-opacity=\"0.6\"/>";
    let doc = |t: &str, f: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"><filter id=\"m\" color-interpolation-filters=\"sRGB\"><feColorMatrix values=\"-1 0 0 0 1  0 -1 0 0 1  0 0 -1 0 1  0 0 0 1 0\"/></filter><g transform=\"{t}\"><g transform=\"translate(20 20)\" {f}>{art}</g></g></svg>"
        )
    };
    let draw = |src: &str| {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
        let mut px = vec![0u8; 100 * 100 * 4];
        plan.render(&mut PixmapMut::new(&mut px, 100, 100, 400).unwrap(), &Never).unwrap();
        px
    };
    // invert(1)：行列 diag(−1, −1, −1, 1) と足す項 1
    let mut inv = crate::filter::color::OP_IDENTITY;
    for k in 0..3 {
        inv.mat[k * 6] = -1.0;
        inv.mat[k * 5 + 4] = 1.0;
    }
    // filter のない絵 `base` の画素ごとに invert を `n` 回（段の間は乗算して外し直す）当てた形と違う画素の数
    let off = |base: &[u8], got: &[u8], n: usize| {
        let mut bad = 0usize;
        for (p, q) in base.chunks(4).zip(got.chunks(4)) {
            let mut c = apply(&inv, load8([p[0], p[1], p[2], p[3]]));
            for _ in 1..n {
                c = apply(&inv, round_trip(c));
            }
            bad += usize::from(store8(premul(c)) != [q[0], q[1], q[2], q[3]]);
        }
        bad
    };
    for t in ["rotate(30 50 50)", "rotate(-17 50 50)", "translate(10 20) skewX(10)"] {
        let base = draw(&doc(t, ""));
        assert_eq!(off(&base, &draw(&doc(t, "style=\"filter: invert(1) invert(1) invert(1)\"")), 3), 0, "{t}");
        assert_eq!(off(&base, &draw(&doc(t, "filter=\"invert(1)\"")), 1), 0, "{t}");
        for f in ["filter=\"url(#m)\"", "style=\"filter: invert(1) blur(0px)\""] {
            assert!(off(&base, &draw(&doc(t, f)), 1) > 50, "{t} {f}");
        }
    }
    // 線形の部分の a = d = 0 の変形（90°・270° の回転・軸の入れ替え）でも描く（幾何に単位の線形の部分を渡す。E1a の 1 回目の
    // レビュー：領域が空になり、要素が丸ごと消えた）
    for t in ["rotate(90 50 50)", "rotate(270 50 50)", "matrix(0 1 -1 0 100 0)", "matrix(0 1 1 0 0 0)"] {
        let base = draw(&doc(t, ""));
        assert!(base.chunks(4).filter(|p| p[3] == 255).count() > 3000, "{t}");
        assert_eq!(off(&base, &draw(&doc(t, "style=\"filter: invert(1) invert(1) invert(1)\"")), 3), 0, "{t}");
        assert_eq!(off(&base, &draw(&doc(t, "filter=\"invert(1)\"")), 1), 0, "{t}");
    }
}

/// 色の段のあとの α が f32 の非正規数で 1/α が有限でないときは、乗算を外した色を 0 にする（Chrome と同じ：1e-39 は透明、
/// 1/α が有限の 3e-39・1e-37 は α 126。∞・NaN を値に入れない。E1a の 1 回目のレビュー）。
#[test]
fn subnormal_alpha_clears_the_color() {
    let alpha = |a: &str| {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"><filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\"><feColorMatrix values=\"1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 {a} 0\"/><feColorMatrix type=\"luminanceToAlpha\"/></filter><rect x=\"10\" y=\"10\" width=\"80\" height=\"80\" fill=\"#80c0ff\" filter=\"url(#f)\"/></svg>"
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
        let mut px = vec![0u8; 100 * 100 * 4];
        plan.render(&mut PixmapMut::new(&mut px, 100, 100, 400).unwrap(), &Never).unwrap();
        // 真ん中の α・α の最大・α が 0 でない画素の数
        (px[5050 * 4 + 3], px.chunks(4).map(|p| p[3]).max().unwrap(), px.chunks(4).filter(|p| p[3] != 0).count())
    };
    assert_eq!(alpha("1e-39"), (0, 0, 0));
    for a in ["3e-39", "1e-37", "1"] {
        assert_eq!(alpha(a), (126, 126, 6400), "{a}");
    }
}

/// 回した url の filter の色の段は、局所の面を双線形で写したあとに描く先の画素ごとに当てる（Chrome と同じ。ADR-207 (7)）：
/// 1 枚の黒い矩形の α の表（透明を保つ 0 1 1・透明を塗る 0.2 1 1）を、区域（14〜86）の縁を除いて Chrome の α と照らす。
/// 段を 4 画素それぞれに当ててから混ぜる形では、矩形の縁の α が表で持ち上がらず 8 を超えて違う。
#[test]
fn url_color_chains_apply_after_the_local_copy() {
    let mut bad = Vec::new();
    for (ang, tab, want) in rot_alpha::ROT_ALPHA {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"><defs><filter id=\"f\" color-interpolation-filters=\"sRGB\"><feComponentTransfer><feFuncA type=\"table\" tableValues=\"{tab}\"/></feComponentTransfer></filter></defs><g transform=\"rotate({ang} 50 50)\"><rect x=\"20\" y=\"20\" width=\"60\" height=\"60\" fill=\"#000\" filter=\"url(#f)\"/></g></svg>"
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
        let mut px = vec![0u8; 100 * 100 * 4];
        plan.render(&mut PixmapMut::new(&mut px, 100, 100, 400).unwrap(), &Never).unwrap();
        let r = f64::from(ang) * core::f64::consts::PI / 180.0;
        let (s, c) = (crate::math::sin(r), crate::math::cos(r));
        let (mut n, mut over1, mut max) = (0usize, 0usize, 0u8);
        for y in 0..100usize {
            for x in 0..100usize {
                let (dx, dy) = (x as f64 + 0.5 - 50.0, y as f64 + 0.5 - 50.0);
                let (u, v) = (c * dx + s * dy + 50.0, -s * dx + c * dy + 50.0);
                if !(15.5..=84.5).contains(&u) || !(15.5..=84.5).contains(&v) {
                    continue;
                }
                let i = y * 100 + x;
                let w = u8::from_str_radix(want.get(i * 2..i * 2 + 2).unwrap(), 16).unwrap();
                let d = px[i * 4 + 3].abs_diff(w);
                n += 1;
                over1 += usize::from(d > 1);
                max = max.max(d);
            }
        }
        if over1 > 4 || max > 2 {
            bad.push(format!("{ang}° {tab}：{n} 画素のうち ±1 を超える {over1}・最大 {max}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// 畳みの試験の絵（60×60。左寄りの暗い縦の帯と半透明の円）。
const ART: &str = "<rect width=\"60\" height=\"60\" fill=\"#f0c020\"/><rect x=\"8\" width=\"7\" height=\"60\" fill=\"#202020\"/><circle cx=\"30\" cy=\"34\" r=\"15\" fill=\"#e03020\" fill-opacity=\"0.7\"/>";

/// 100×100 の文書の中で、変換 `t` の下の `translate(20 20)` の群（属性 `attr`・中身 `inner`）を描いた乗算済み RGBA8。
fn draw(t: &str, defs: &str, attr: &str, inner: &str) -> Vec<u8> {
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"><defs>{defs}</defs><g transform=\"{t}\"><g transform=\"translate(20 20)\" {attr}>{inner}</g></g></svg>"
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let tr = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let plan = tr.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let mut px = vec![0u8; 100 * 100 * 4];
    plan.render(&mut PixmapMut::new(&mut px, 100, 100, 400).unwrap(), &Never).unwrap();
    px
}

/// 同じ並びで url の filter の直前にある色の関数だけの CSS の型紙は、層を作らず url の filter の SourceGraphic の上の色の段に
/// 畳む（Chrome と同じく、回転の下でも局所の面を写したあとに当たる。ADR-207 (8)。E1a の 2 回目のレビュー）：その色の行列を頭に
/// 足した filter の要素と画素まで同じ。α を変える関数（opacity()）のあとで SourceAlpha を読む url の filter は畳まず、入れ子の
/// 群の filter と同じ。
#[test]
fn css_color_functions_fold_into_the_next_url_filter() {
    let art = ART;
    let filter = |id: &str, body: &str| {
        format!(
            "<filter id=\"{id}\" color-interpolation-filters=\"sRGB\" x=\"-0.2\" y=\"-0.2\" width=\"1.4\" height=\"1.4\">{body}</filter>"
        )
    };
    // contrast(4) は行列 diag(4, 4, 4, 1)・足す項 −1.5、opacity(0.5) は α の行 0.5（どれも f32 で正確）
    let fns = [
        ("contrast(4)", "4 0 0 0 -1.5  0 4 0 0 -1.5  0 0 4 0 -1.5  0 0 0 1 0"),
        ("contrast(4) opacity(0.5)", "4 0 0 0 -1.5  0 4 0 0 -1.5  0 0 4 0 -1.5  0 0 0 0.5 0"),
    ];
    // url の filter の中身（前の result を読むもの・SourceGraphic と merge するもの・ぼかしで連鎖が切れるもの）。SOURCE は
    // SourceGraphic（畳んだ形と比べる filter の要素では頭に足した色の段）
    let bodies = [
        "<feOffset dx=\"0\" dy=\"0\"/>",
        "<feColorMatrix type=\"saturate\" values=\"0.4\" result=\"a\"/><feOffset in=\"a\" dx=\"3\" dy=\"-2\" result=\"b\"/><feMerge><feMergeNode in=\"SOURCE\"/><feMergeNode in=\"b\"/></feMerge>",
        "<feComponentTransfer in=\"SOURCE\"><feFuncR type=\"table\" tableValues=\"0 0.3 1\"/></feComponentTransfer><feGaussianBlur stdDeviation=\"1.5\"/>",
    ];
    for t in ["", "rotate(23 50 50)", "rotate(90 50 50)", "translate(3 4) skewX(12)"] {
        for (css, m) in fns {
            for (i, b) in bodies.iter().enumerate() {
                let defs = format!(
                    "{}{}",
                    filter("u", &b.replace("SOURCE", "SourceGraphic")),
                    filter(
                        "w",
                        &format!("<feColorMatrix values=\"{m}\" result=\"pre\"/>{}", b.replace("SOURCE", "pre"))
                    )
                );
                let folded = draw(t, &defs, &format!("style=\"filter: {css} url(#u)\""), art);
                assert!(folded == draw(t, &defs, "filter=\"url(#w)\"", art), "{t} {css} 中身 {i}");
            }
        }
        // 畳まないもの：opacity() のあとで SourceAlpha を読む url の filter（入れ子の群の filter と同じ）
        let defs = filter(
            "s",
            "<feOffset in=\"SourceAlpha\" dx=\"3\" dy=\"3\" result=\"s\"/><feMerge><feMergeNode in=\"s\"/><feMergeNode in=\"SourceGraphic\"/></feMerge>",
        );
        let list = draw(t, &defs, "style=\"filter: contrast(4) opacity(0.5) url(#s)\"", art);
        let nested = draw(
            t,
            &defs,
            "style=\"filter: url(#s)\"",
            &format!("<g style=\"filter: contrast(4) opacity(0.5)\">{art}</g>"),
        );
        assert!(list == nested, "{t} SourceAlpha");
        if t.starts_with("rotate(23") || t.contains("skew") {
            // 回転（90° でない）・斜めの下で最後の値が連鎖のままなら、畳んだ形（写したあとに当てる）は入れ子の群（写す前に当てる）と違う
            // （試験が畳む道を通っている印）
            let defs = filter("o", bodies[0]);
            let folded = draw(t, &defs, "style=\"filter: contrast(4) url(#o)\"", art);
            let nested =
                draw(t, &defs, "style=\"filter: url(#o)\"", &format!("<g style=\"filter: contrast(4)\">{art}</g>"));
            assert!(folded != nested, "{t}");
        }
    }
}

/// 畳んだ色の段の部分領域は限りなし（CSS の型紙の段と同じ）：url の filter の領域の外の中身も、feOffset で引き込むと・ぼかしで
/// 混ぜると見える。格子の上では入れ子の群（CSS の型紙の層を作ってから url の filter）と画素まで同じ（ADR-207 (8)。E1a の
/// 3 回目のレビュー）。領域の外を切った形では、引き込んだ右半分・ぼかしの縁が欠けて違う。
#[test]
fn folded_color_functions_see_outside_the_url_filter_region() {
    // f：左半分だけの領域に右の 30 を引き込む（既定の linearRGB）。b：中ほど半分の領域で σ 8 のぼかし（sRGB）
    let defs = "<filter id=\"f\" x=\"0\" y=\"0\" width=\"0.5\" height=\"1\"><feOffset dx=\"-30\" dy=\"0\"/></filter><filter id=\"b\" color-interpolation-filters=\"sRGB\" x=\"0.25\" y=\"0.25\" width=\"0.5\" height=\"0.5\"><feGaussianBlur stdDeviation=\"8\"/></filter>";
    for t in ["", "translate(7 -3)"] {
        for (css, id) in
            [("grayscale(1)", "f"), ("contrast(4) grayscale(0.5)", "f"), ("invert(1)", "b"), ("sepia(0.7)", "b")]
        {
            let folded = draw(t, defs, &format!("style=\"filter: {css} url(#{id})\""), ART);
            let nested = draw(
                t,
                defs,
                &format!("style=\"filter: url(#{id})\""),
                &format!("<g style=\"filter: {css}\">{ART}</g>"),
            );
            assert!(folded == nested, "{t} {css} url(#{id})");
            // 領域の外から来た中身がある印：f は引き込んだ円の右端（群の x 41〜45 → 円の x 71〜75 の赤）が見える
            if id == "f" {
                let (dx, dy) = if t.is_empty() { (0, 0) } else { (7, -3) };
                let i = ((20 + 34 + dy) * 100 + (20 + 43 + dx - 30)) as usize;
                assert!(folded[i * 4 + 3] > 0, "{t} {css}");
            }
        }
    }
}

/// url の filter のあとの CSS の関数は、その filter の末に足したプリミティブと同じ：空間は最後のプリミティブの空間（feFlood は
/// sRGB）で、8 ビットに置かずに続き、ぼかしは url の filter の領域で切らない（Chrome 158 で、並びと末に足した 1 つの filter が
/// 12 の url の filter × 4 の関数でビット単位で一致したのと同じ形。ADR-207 (17)。E1a の 3 回目のレビュー）。
#[test]
fn css_functions_after_a_url_filter_continue_it_in_its_space() {
    // invert(0.25)・contrast(4) の CSS の行列は f32 で正確（要素の値の読みと同じ係数）
    let inv = "<feColorMatrix values=\"0.5 0 0 0 0.25  0 0.5 0 0 0.25  0 0 0.5 0 0.25  0 0 0 1 0\" SPACE/>";
    let con = "<feColorMatrix values=\"4 0 0 0 -1.5  0 4 0 0 -1.5  0 0 4 0 -1.5  0 0 0 1 0\" SPACE/>";
    let blur = "<feGaussianBlur stdDeviation=\"4\" SPACE/>";
    let space = |s: &str| format!("color-interpolation-filters=\"{s}\"");
    // （url の filter の中身, 末の空間）
    let bodies = [
        ("<feOffset dx=\"3\" dy=\"2\"/>", "linearRGB"),
        ("<feOffset dx=\"3\" dy=\"2\" color-interpolation-filters=\"sRGB\"/>", "sRGB"),
        ("<feColorMatrix type=\"saturate\" values=\"0.4\"/>", "linearRGB"),
        ("<feComponentTransfer><feFuncR type=\"table\" tableValues=\"0 0.3 1\"/></feComponentTransfer>", "linearRGB"),
        ("<feFlood flood-color=\"#3080c0\" flood-opacity=\"0.6\"/>", "sRGB"),
        (
            "<feFlood flood-color=\"#3080c0\" flood-opacity=\"0.6\" color-interpolation-filters=\"sRGB\"/><feOffset dx=\"3\" dy=\"2\"/>",
            "linearRGB",
        ),
        (
            "<feOffset dx=\"3\" dy=\"2\"/><feMerge color-interpolation-filters=\"sRGB\"><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>",
            "sRGB",
        ),
    ];
    // （CSS の関数, 末に足す要素）
    let fns = [
        ("invert(0.25)", inv.to_string()),
        ("contrast(4)", con.to_string()),
        ("invert(0.25) contrast(4)", format!("{inv}{con}")),
    ];
    let region = "x=\"-1\" y=\"-1\" width=\"3\" height=\"3\"";
    for t in ["", "rotate(23 50 50)", "translate(3 4) skewX(12)"] {
        for (body, sp) in bodies {
            for (css, el) in &fns {
                let defs = format!(
                    "<filter id=\"u\" {region}>{body}</filter><filter id=\"w\" {region}>{body}{}</filter>",
                    el.replace("SPACE", &space(sp))
                );
                let list = draw(t, &defs, &format!("style=\"filter: url(#u) {css}\""), ART);
                assert!(list == draw(t, &defs, "filter=\"url(#w)\"", ART), "{t} url({body}) {css}");
            }
        }
    }
    // ぼかしは領域で切らない：既定の領域の url のあとの blur() は、大きな領域で末にぼかしを足したものと同じ
    for t in ["", "rotate(23 50 50)"] {
        let defs = format!(
            "<filter id=\"u\"><feOffset dx=\"3\" dy=\"2\"/></filter><filter id=\"w\" {region}><feOffset dx=\"3\" dy=\"2\"/>{}</filter><filter id=\"c\"><feOffset dx=\"3\" dy=\"2\"/>{}</filter>",
            blur.replace("SPACE", ""),
            blur.replace("SPACE", "")
        );
        let list = draw(t, &defs, "style=\"filter: url(#u) blur(4px)\"", ART);
        assert!(list == draw(t, &defs, "filter=\"url(#w)\"", ART), "{t} blur");
        assert!(list != draw(t, &defs, "filter=\"url(#c)\"", ART), "{t} 領域で切った形と違う");
    }
    // 2 つの url の間の CSS の関数は前の url の末に続き（次の url の頭には畳まない）、並びの頭の色の関数だけを次の url の頭に畳む
    // （sRGB。ADR-207 (17)(c)）。格子では 1 つの filter と同じ。回した群では、url の filter を 2 つ並べた並びは使いごとの層なので
    // 1 つの filter とは違う（Chrome は並び全体を 1 つの連鎖にする。CSS の関数のない url（contrast(4) と feOffset）url（saturate）
    // でも最大 80 の前からの差。ADR-207 (17)(e)。E1a の外）が、要素の filter の末に足した 2 つの url（a2・b2）と画素まで同じで、
    // 次の url の頭に足した形（a1・b1）とは違う（格子では 3 つとも同じになるので、畳む先の違いは回した群で見る。E1a の 4 回目の
    // レビュー）
    let (c, i) = (con.replace("SPACE", &space("sRGB")), inv.replace("SPACE", &space("linearRGB")));
    let (o, sat) = ("<feOffset dx=\"3\" dy=\"2\"/>", "<feColorMatrix type=\"saturate\" values=\"0.4\"/>");
    let f = |id: &str, body: &str| format!("<filter id=\"{id}\" {region}>{body}</filter>");
    let defs = [
        f("a", o),
        f("b", sat),
        f("w", &format!("{c}{o}{i}{sat}{i}")),
        f("a2", &format!("{c}{o}{i}")),
        f("b2", &format!("{sat}{i}")),
        f("a1", &format!("{c}{o}")),
        f("b1", &format!("{i}{sat}{i}")),
    ]
    .concat();
    for t in ["", "rotate(23 50 50)"] {
        let list = draw(t, &defs, "style=\"filter: contrast(4) url(#a) invert(0.25) url(#b) invert(0.25)\"", ART);
        assert!(list == draw(t, &defs, "style=\"filter: url(#a2) url(#b2)\"", ART), "{t} 前の url の末に畳む");
        if t.is_empty() {
            assert!(list == draw(t, &defs, "filter=\"url(#w)\"", ART), "2 つの url");
        } else {
            assert!(
                list != draw(t, &defs, "style=\"filter: url(#a1) url(#b1)\"", ART),
                "{t} 次の url の頭に畳む形と違う"
            );
        }
    }
}

/// feMerge の 2 つ目からの入りで空間を直す連鎖でない値（linearRGB の merge の SourceGraphic・feFlood、sRGB の feOffset の結果）は、
/// Chrome と同じく f32 の変換の段で読んで 8 ビットに丸めない（ADR-207 (6)。E1a の 5 回目のレビュー：読み手の空間の 8 ビットに
/// 丸めてから重ねると、半透明の中身の上で ±2〜4 違った）。白の上の 2 つの行を Chrome 158 の値と照らす。
#[test]
fn merge_layers_convert_plain_inputs_without_rounding() {
    let flood = "<feFlood flood-color=\"#3080c0\" flood-opacity=\"0.6\" result=\"f\"";
    let bodies = [
        format!("{flood}/><feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>"),
        format!(
            "<feOffset dx=\"0\"/>{flood}/><feMerge><feMergeNode in=\"f\"/><feMergeNode in=\"SourceGraphic\"/></feMerge>"
        ),
        format!("{flood}/><feMerge><feMergeNode in=\"SourceGraphic\"/><feMergeNode in=\"f\"/></feMerge>"),
        format!(
            "{flood} color-interpolation-filters=\"sRGB\"/><feOffset in=\"SourceGraphic\" dx=\"3\" dy=\"3\" color-interpolation-filters=\"sRGB\" result=\"o\"/><feMerge><feMergeNode in=\"f\"/><feMergeNode in=\"o\"/></feMerge>"
        ),
    ];
    let draw = |transform: &str, body: &str| {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"><rect width=\"100\" height=\"100\" fill=\"#fff\"/><defs><filter id=\"u\">{body}</filter></defs><g transform=\"{transform}\" filter=\"url(#u)\"><rect width=\"56\" height=\"56\" fill=\"#c08040\" fill-opacity=\"0.8\"/><rect x=\"10\" y=\"4\" width=\"8\" height=\"48\" fill=\"#203040\"/><rect x=\"30\" y=\"20\" width=\"20\" height=\"30\" fill=\"#40a0e0\" fill-opacity=\"0.5\"/></g></svg>"
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
        let mut px = vec![0u8; 100 * 100 * 4];
        plan.render(&mut PixmapMut::new(&mut px, 100, 100, 400).unwrap(), &Never).unwrap();
        px
    };
    let row = |px: &[u8], y: usize| -> Vec<u8> {
        (20..80usize).flat_map(|x| px[(y * 100 + x) * 4..(y * 100 + x) * 4 + 3].to_vec()).collect()
    };
    let hex = |v: &[u8]| -> String { v.iter().map(|v| format!("{v:02x}")).collect() };
    for (body, (name, r30, r50)) in bodies.iter().zip(merge_rows::MERGE_ROWS) {
        let px = draw("translate(22 22)", body);
        for (y, want) in [(30usize, r30), (50, r50)] {
            assert_eq!(hex(&row(&px, y)), want, "{name} y = {y}");
        }
    }
    // 区画（ぼかし・merge の結果）を直して読む道と、局所の面の中の merge：Chrome と ±1 以内（直す前は最大 2〜3）
    let blur =
        "<feGaussianBlur in=\"SourceGraphic\" stdDeviation=\"1.5\" color-interpolation-filters=\"sRGB\" result=\"b\"/>";
    let near = [
        (
            "translate(22 22)",
            format!("{flood}/>{blur}<feMerge><feMergeNode in=\"f\"/><feMergeNode in=\"b\"/></feMerge>"),
        ),
        ("translate(50 8) rotate(31)", bodies[0].clone()),
        (
            "translate(22 22)",
            format!(
                "{flood}/><feFlood flood-color=\"#80c030\" flood-opacity=\"0.3\" result=\"g\"/><feMerge result=\"m\"><feMergeNode in=\"g\"/><feMergeNode in=\"SourceGraphic\"/></feMerge><feMerge color-interpolation-filters=\"sRGB\"><feMergeNode in=\"f\"/><feMergeNode in=\"m\"/></feMerge>"
            ),
        ),
    ];
    for ((transform, body), (name, r30, r50)) in near.iter().zip(merge_rows::MERGE_ROWS_NEAR) {
        let px = draw(transform, body);
        for (y, want) in [(30usize, r30), (50, r50)] {
            let got = row(&px, y);
            let w = want.as_bytes();
            let nib = |b: u8| if b.is_ascii_digit() { b - b'0' } else { b - b'a' + 10 };
            assert_eq!(w.len(), got.len() * 2, "{name} y = {y}");
            let far = (0..got.len()).filter(|&i| got[i].abs_diff(nib(w[i * 2]) * 16 + nib(w[i * 2 + 1])) > 1).count();
            assert!(far == 0, "{name} y = {y}：Chrome と ±1 を超える値 {far}（{} と {want}）", hex(&got));
        }
    }
}
