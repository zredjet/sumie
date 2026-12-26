//! feDisplacementMap（M4 の単位 E2c。ADR-214）を、読む → 木 → 計画 → 描く の全体で確かめる：Chrome 159 の出力との照らし、
//! 素朴な式との一致、文法の決まり、汚れた地図の素通しと空の地図、極端な scale、描く段までの確かめ（`fuzzing::render_ops`：
//! 形の約束・見積もり ≥ 実際・範囲の一致）、手間と確保の見積もり。

use super::filter_image::{check, doc64, draw};
use super::*;

mod data;

/// データの中身の置き換えの印（`{pic}`・`{m}`・`{ma}`・`{p}`）を絵に戻す。
fn expand(inner: &str) -> String {
    inner.replace("{pic}", data::PIC).replace("{ma}", data::MA).replace("{m}", data::M).replace("{p}", data::P)
}

/// データの組を Chrome の行と照らし（置き換えの印を戻してから）、許す差を超えたものを返す。
fn check_all(cases: &[(&str, &str, &str, &str, u8)]) -> Vec<String> {
    let inner: Vec<String> = cases.iter().map(|c| expand(c.1)).collect();
    let full: Vec<(&str, &str, &str, &str, u8)> =
        cases.iter().zip(&inner).map(|(c, s)| (c.0, s.as_str(), c.2, c.3, c.4)).collect();
    check(&full)
}

/// feDisplacementMap は Chrome と画素まで同じ（ADR-214）。ぼかした入りの連鎖（`CHAIN` の 1 つ）だけが ±1、回した・斜めの群の下
/// （`LOCAL`）は局所の面の縁の ±3 まで。組の中身は [`data`] に、既知の差（`KNOWN`）は ADR-214 (6) にある。
#[test]
fn displacement_matches_chrome() {
    let groups = [
        ("value", data::VALUE),
        ("syntax", data::SYNTAX),
        ("read", data::READ),
        ("space", data::SPACE),
        ("taint", data::TAINT),
        ("reach", data::REACH),
        ("origin", data::ORIGIN),
        ("units", data::UNITS),
        ("chain", data::CHAIN),
        ("local", data::LOCAL),
        ("known", data::KNOWN),
    ];
    for (name, cases) in groups {
        let bad = check_all(cases);
        assert!(bad.is_empty(), "{name}：{bad:#?}");
        let most = match name {
            "chain" => 1,
            "local" => 3,
            "known" => 255,
            _ => 0,
        };
        for c in cases {
            assert!(c.4 <= most, "{name} {}：許す差 {}", c.0, c.4);
        }
    }
    assert_eq!(groups.map(|(_, cases)| cases.len()), [57, 23, 139, 13, 50, 130, 17, 10, 16, 9, 5]);
    assert_eq!(data::CHAIN.iter().filter(|c| c.4 != 0).map(|c| c.0).collect::<Vec<_>>(), ["blur-then"]);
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

/// feDisplacementMap の要素（チャンネルは `ch` の 2 文字）。
fn dp(scale: &str, ch: &str, more: &str) -> String {
    let (x, y) = ch.split_at(1);
    format!("<feDisplacementMap scale=\"{scale}\" xChannelSelector=\"{x}\" yChannelSelector=\"{y}\" {more}/>")
}

/// 乗算済みの RGBA8 の絵 `src` を、同じ大きさの地図の絵 `map` で、SVG の式のとおりにずらす（実数で：読む位置は
/// (x + 0.5) + (c − 0.5) · scale の入る画素。境ちょうどに近い画素は None）。`loose` は、地図を丸めずに読む値（色の段）の地図：
/// `map` は 8 ビットに丸めた値なので、c の丸めの幅 1/α だけ境から離れた画素だけを見る。
fn naive(src: &[u8], map: &[u8], w: usize, h: usize, scale: f64, ch: [usize; 2], loose: bool) -> Vec<Option<[u8; 4]>> {
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let m = &map[(y * w + x) * 4..][..4];
            let c = |k: usize| match (k, m[3]) {
                (3, a) => f64::from(a) / 255.0,
                (_, 0) => 0.0,
                (k, a) => f64::from(m[k]) / f64::from(a),
            };
            let at = |p: usize, k: usize| p as f64 + 0.5 + (c(k) - 0.5) * scale;
            let (sx, sy) = (at(x, ch[0]), at(y, ch[1]));
            let wide = if loose { scale.abs() / f64::from(m[3].max(1)) } else { 0.0 };
            let tie = |v: f64| wide >= 0.5 || (v - v.round()).abs() < 1e-4 + wide;
            if tie(sx) || tie(sy) {
                out.push(None);
                continue;
            }
            let (sx, sy) = (sx.floor(), sy.floor());
            let inside = sx >= 0.0 && sy >= 0.0 && sx < w as f64 && sy < h as f64;
            out.push(Some(if inside {
                let i = (sy as usize * w + sx as usize) * 4;
                [src[i], src[i + 1], src[i + 2], src[i + 3]]
            } else {
                [0; 4]
            }));
        }
    }
    out
}

/// 格子の sRGB の filter では、結果は何もしない filter の絵を SVG の式のとおりにずらしたものそのもの（地図は中身自身・色の段を通した
/// 中身・地図の α の 0 の所を含む。境ちょうどの画素を除く）。倍率の下では scale も倍になる。
#[test]
fn displacement_is_the_plain_formula() {
    let region = "x=\"0\" y=\"0\" width=\"120\" height=\"80\"";
    let f = |body: &str| format!("<filter id=\"f\" filterUnits=\"userSpaceOnUse\" {region} {SRGB}>{body}</filter>");
    let on = "filter=\"url(#f)\"";
    // 元の絵：何もしない filter を掛けた中身（filter のない絵は層に置かないので、半透明の縁の丸めが違う）
    let plain = draw(&doc("", &f("<feOffset/>"), on));
    let (w, h) = (plain.1 as usize, plain.2 as usize);
    let swap = "<feColorMatrix values=\"0 1 0 0 0 0 0 1 0 0 1 0 0 0 0 0 0 0 .5 .2\" result=\"k\"/>";
    let map = draw(&doc("", &f(swap), on));
    let mut seen = 0;
    for scale in ["0", "1", "7.3", "-18.6", "40", "250"] {
        for (names, ch) in [("RG", [0, 1]), ("BA", [2, 3]), ("AR", [3, 0]), ("GB", [1, 2])] {
            let own = dp(scale, names, "in=\"SourceGraphic\" in2=\"SourceGraphic\"");
            let mapped = [swap.to_string(), dp(scale, names, "in=\"SourceGraphic\" in2=\"k\"")].concat();
            for (body, m, loose) in [(own, &plain, false), (mapped, &map, true)] {
                let got = draw(&doc("", &f(&body), on));
                let want = naive(&plain.0, &m.0, w, h, scale.parse().unwrap(), ch, loose);
                for (i, v) in want.iter().enumerate() {
                    let Some(v) = v else { continue };
                    seen += 1;
                    assert!(got.0[i * 4..][..4] == *v, "{scale} {names} ({}, {})", i % w, i / w);
                }
            }
        }
    }
    assert!(seen > 48 * w * h * 6 / 10, "{seen}");
    // 倍率 2 の下：ずらしも 2 倍
    let zoom = |s: String| {
        s.replace("width=\"120\" height=\"80\"><defs>", "width=\"240\" height=\"160\" viewBox=\"0 0 120 80\"><defs>")
    };
    let plain = draw(&zoom(doc("", &f("<feOffset/>"), on)));
    assert_eq!((plain.1, plain.2), (240, 160));
    let got = draw(&zoom(doc("", &f(&dp("9.7", "RG", "in=\"SourceGraphic\" in2=\"SourceGraphic\"")), on)));
    for (i, v) in naive(&plain.0, &plain.0, 240, 160, 2.0 * 9.7, [0, 1], false).iter().enumerate() {
        assert!(v.is_none_or(|v| got.0[i * 4..][..4] == v), "({}, {})", i % 240, i / 240);
    }
}

/// 壊れた・範囲の外の属性の決まり（ADR-214 (1)）を、同じ意味の書き方の絵と比べる（格子・回転・斜めの群の下。連鎖の頭・間）。
#[test]
fn broken_attributes_fall_back_like_chrome() {
    let around = |m: &str| {
        [
            big("f", "", m),
            big("g", SRGB, &format!("<feGaussianBlur stdDeviation=\"1.5\"/>{m}<feOffset dx=\"3\" dy=\"2\"/>")),
        ]
        .concat()
    };
    let el = |attrs: &str| format!("<feDisplacementMap in2=\"SourceGraphic\" {attrs}/>");
    // 同じ絵になる書き方の組（左が壊れた・変わった書き方）
    let zero = "scale=\"0\" xChannelSelector=\"R\"";
    let same = [
        ("xChannelSelector=\"R\"", zero),
        ("scale=\"\" xChannelSelector=\"R\"", zero),
        ("scale=\"abc\" xChannelSelector=\"R\"", zero),
        ("scale=\"20px\" xChannelSelector=\"R\"", zero),
        ("scale=\"20 30\" xChannelSelector=\"R\"", zero),
        ("scale=\"1e39\" xChannelSelector=\"R\"", zero),
        ("scale=\"NaN\" xChannelSelector=\"R\"", zero),
        (" scale=\" +2e1 \" xChannelSelector=\"R\"", "scale=\"20\" xChannelSelector=\"R\""),
        ("scale=\"20\"", "scale=\"20\" xChannelSelector=\"A\" yChannelSelector=\"A\""),
        ("scale=\"20\" xChannelSelector=\"r\"", "scale=\"20\" xChannelSelector=\"A\""),
        ("scale=\"20\" xChannelSelector=\" R\"", "scale=\"20\" xChannelSelector=\"A\""),
        ("scale=\"20\" xChannelSelector=\"RG\"", "scale=\"20\" xChannelSelector=\"A\""),
        ("scale=\"20\" yChannelSelector=\"\"", "scale=\"20\" yChannelSelector=\"A\""),
    ];
    for t in FRAMES {
        for id in ["f", "g"] {
            let attr = format!("filter=\"url(#{id})\"");
            let pic = |m: &str| draw(&doc(t, &around(&el(m)), &attr));
            for (a, b) in same {
                assert!(pic(a) == pic(b), "{t:?} {id} {a}");
            }
            // 違う絵になる組（決まりが効いていること）
            let base = pic("scale=\"20\" xChannelSelector=\"R\" yChannelSelector=\"G\"");
            for other in [
                "scale=\"-20\" xChannelSelector=\"R\" yChannelSelector=\"G\"",
                "scale=\"20\" xChannelSelector=\"G\" yChannelSelector=\"R\"",
                "scale=\"20\" xChannelSelector=\"R\"",
                "scale=\"30\" xChannelSelector=\"R\" yChannelSelector=\"G\"",
            ] {
                assert!(pic(other) != base, "{t:?} {id} {other}");
            }
        }
    }
}

/// 汚れた値（currentColor の色・要素を指す feImage・参照先のない feImage と、それを読むプリミティブ・CSS の並びの前の層）を
/// 地図にすると、`in` を部分領域でも filter の領域でも切らずにそのまま通す（ADR-214 (3)）。汚れていない同じ絵ではずれる。
#[test]
fn tainted_maps_pass_the_input_through() {
    let d = |more: &str| dp("30", "RG", &format!("in=\"SourceGraphic\" {more}"));
    let on = "filter=\"url(#f)\"";
    let plain = |t: &str| draw(&doc(t, &big("f", SRGB, "<feOffset/>"), on));
    let flood = |c: &str| format!("<feFlood flood-color=\"{c}\" flood-opacity=\".7\" result=\"k\"/>");
    let tainted = [
        flood("currentColor"),
        flood("CURRENTCOLOR"),
        "<feImage href=\"#t\" result=\"k\"/>".to_string(),
        "<feImage href=\"#none\" result=\"k\"/>".to_string(),
        "<feImage result=\"k\"/>".to_string(),
        "<feImage href=\"\" result=\"k\"/>".to_string(),
        "<feImage href=\"nofile.png\" result=\"k\"/>".to_string(),
        // 読めない data: の URL
        "<feImage href=\"data:image/png;base64,@@@\" result=\"k\"/>".to_string(),
        "<feImage href=\"data:image/png\" result=\"k\"/>".to_string(),
        "<feImage href=\"#t\" result=\"i\"/><feGaussianBlur in=\"i\" stdDeviation=\"2\" result=\"k\"/>".to_string(),
        "<feImage href=\"#t\" result=\"i\"/><feFlood flood-color=\"#123\" result=\"n\"/><feComposite in=\"n\" in2=\"i\" operator=\"over\" result=\"k\"/>".to_string(),
        "<feDropShadow in=\"SourceGraphic\" flood-color=\"currentColor\" result=\"k\"/>".to_string(),
    ];
    for t in FRAMES {
        let want = plain(t);
        for k in &tainted {
            for sub in ["", "x=\"40\" y=\"30\" width=\"20\" height=\"9\"", "width=\"0\" height=\"9\""] {
                let got = draw(&doc(t, &big("f", SRGB, &[k.as_str(), &d(&format!("in2=\"k\" {sub}"))].concat()), on));
                assert!(got == want, "{t:?} {k} {sub}");
            }
        }
        // 読めた data: の URL の、壊れた画像（短い・大きさを読めない・画素を読めない・幅 0）は汚れていない透明な地図
        let clear = "<feFlood flood-opacity=\"0\" result=\"k\"/>".to_string();
        let with = |k: &str| draw(&doc(t, &big("f", SRGB, &[k, &d("in2=\"k\"")].concat()), on));
        for data in ["AA==", "FxcB", "FxcC", "FxcH"] {
            let got = with(&format!("<feImage href=\"data:image/x-sumie-fuzz;base64,{data}\" result=\"k\"/>"));
            assert!(got == with(&clear) && got != want, "{t:?} {data}");
        }
        // 色を書けばずれる
        let got = draw(&doc(t, &big("f", SRGB, &[flood("#123"), d("in2=\"k\"")].concat()), on));
        assert!(got != want, "{t:?}");
        // 中身の中の currentColor は汚さない
        let own = doc(t, &big("f", SRGB, &d("in2=\"SourceGraphic\"")), on);
        assert!(draw(&own.replace("fill=\"#fc0\"", "color=\"#fc0\" fill=\"currentColor\"")) == draw(&own), "{t:?}");
    }
    // filter の領域でも切らない
    let small = format!(
        "<filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"40\" y=\"30\" width=\"9\" height=\"9\" {SRGB}>{}{}</filter>",
        flood("currentColor"),
        d("in2=\"k\"")
    );
    assert!(draw(&doc("", &small, on)) == plain(""));
    // CSS の並び：前の drop-shadow の色が currentColor なら、続く url の filter の SourceGraphic も汚れている
    let f = big("f", SRGB, &d("in2=\"SourceGraphic\""));
    let list = |l: &str| draw(&doc("", &f, &format!("style=\"filter: {l}\"")));
    assert!(list("drop-shadow(3px 2px currentcolor) url(#f)") == list("drop-shadow(3px 2px currentcolor)"));
    assert!(list("drop-shadow(3px 2px) url(#f)") == list("drop-shadow(3px 2px)"));
    assert!(list("drop-shadow(3px 2px #000) url(#f)") != list("drop-shadow(3px 2px #000)"));
}

/// 地図の箱が、自分の部分領域と `in` の箱を ⌈scale/2⌉ だけ広げた箱との交わりにかからなければ、`in` を −scale/2 だけ動かす
/// feOffset と同じ（ADR-214 (4)）。境ちょうど（1 画素だけかかる）からは式のとおり（地図の外は +scale/2 の側へ動く）。
#[test]
fn maps_out_of_reach_shift_the_input_backwards() {
    let on = "filter=\"url(#f)\"";
    let rect = |c: &str, x: i32, w: i32, r: &str| {
        format!("<feFlood flood-color=\"{c}\" x=\"{x}\" y=\"20\" width=\"{w}\" height=\"16\" result=\"{r}\"/>")
    };
    let wide = "x=\"-60\" y=\"-60\" width=\"240\" height=\"200\"";
    let pic = |tail: &str, x: i32| {
        let body = [rect("#777", x, 10, "k"), rect("#c33", 40, 8, "n"), tail.to_string()].concat();
        draw(&doc("", &big("f", SRGB, &body), on))
    };
    for scale in [2i32, 6, 14, 20] {
        let disp = dp(&scale.to_string(), "RG", &format!("in=\"n\" in2=\"k\" {wide}"));
        let shift = |d: i32| format!("<feOffset in=\"n\" dx=\"{d}\" dy=\"{d}\" {wide}/>");
        let half = scale / 2;
        // 地図は `in`（40〜48）の右。左端が 48 + half からは届かない
        for x in [48 + half, 90] {
            assert!(pic(&disp, x) == pic(&shift(-half), x), "scale {scale}、地図 x = {x}");
        }
        // 1 画素手前なら届く：地図の左の列は、+half だけ動かした絵と同じ
        let x = 48 + half - 1;
        let (got, want) = (pic(&disp, x), pic(&shift(half), x));
        assert!(got != pic(&shift(-half), x), "scale {scale}");
        for (i, (a, b)) in got.0.as_chunks::<4>().0.iter().zip(want.0.as_chunks::<4>().0).enumerate() {
            assert!((i % 120) as i32 >= x || a == b, "scale {scale} ({}, {})", i % 120, i / 120);
        }
    }
    // 部分領域の外の地図（中身を読む `in` でも）：中身を置く層の箱が違う（元の届きで読む）ので、グラデーションの丸めの ±1 まで
    let sub = "x=\"20\" y=\"10\" width=\"80\" height=\"60\"";
    let far = |tail: &str| {
        let body = ["<feFlood x=\"-40\" y=\"-40\" width=\"9\" height=\"9\" result=\"k\"/>", tail].concat();
        draw(&doc("", &big("f", SRGB, &body), on))
    };
    let got = far(&dp("12", "RG", &format!("in=\"SourceGraphic\" in2=\"k\" {sub}")));
    let want = far(&format!("<feOffset in=\"SourceGraphic\" dx=\"-6\" dy=\"-6\" {sub}/>"));
    assert!(got.0.iter().zip(&want.0).all(|(a, b)| a.abs_diff(*b) <= 1));
    assert!(got.0.iter().any(|&v| v != 0));
}

/// どんなに大きな scale でも、確保と手間の見積もりは中身と領域の大きさで頭打ち（読む範囲の幅で行の置き場を取らない）。近くを
/// 読む画素の絵は変わらず出る。f32 で有限でなくなる scale は透明。
#[test]
fn huge_scales_stay_cheap() {
    let est = |scale: &str| {
        let body =
            ["<feFlood flood-color=\"#ff8080\" result=\"k\"/>", &dp(scale, "RG", "in=\"SourceGraphic\" in2=\"k\"")]
                .concat();
        let src = doc("", &big("f", SRGB, &body), "filter=\"url(#f)\"");
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (e, _, tot) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
        (e, tot.layer_work, draw(&src))
    };
    let (base, work, _) = est("100");
    for scale in ["1e3", "1e6", "8388608", "16777217", "-1e9", "3e38"] {
        let (e, w, pic) = est(scale);
        assert!(e.render.peak_bytes <= base.render.peak_bytes * 2 && w <= work * 2, "{scale}：{e:?} {base:?}");
        assert!(pic.0.iter().all(|&v| v == 0), "{scale}");
    }
    // 地図が部分領域の外にあって、どの箱にも届かない形（始めから feOffset に替わる）も：走査の幅を中身の幅で数える（3 回目の
    // レビュー：直しの前は scale 1.3e7 で山の見積もりが 1 GiB を超えた）
    let far = |scale: &str| {
        let body = [
            "<feFlood x=\"-50\" y=\"-50\" width=\"4\" height=\"4\" result=\"k\"/>",
            &dp(scale, "RG", "in=\"SourceGraphic\" in2=\"k\" x=\"0\" y=\"0\" width=\"64\" height=\"64\""),
        ];
        let src = doc("", &big("f", SRGB, &body.concat()), "filter=\"url(#f)\"");
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (e, _, _) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
        (e.render.peak_bytes, e.render.work)
    };
    let near = far("30");
    for scale in ["1e5", "1e6", "1.3e7", "-2e7", "3e38"] {
        let (peak, work) = far(scale);
        assert!(peak <= near.0 * 2 && work <= near.1 * 2, "届かない地図 {scale}：{peak} {work} {near:?}");
    }
    // 前後や中身に、ほかの filter や CSS の関数があっても（外の filter の要る範囲が広がり、中の層の走査の幅も中身の幅で数える：
    // 2 回目のレビュー）
    let around = |scale: &str, inner: &str, outer: &str| {
        let body =
            ["<feFlood flood-color=\"#8080a0\" result=\"k\"/>", &dp(scale, "RG", "in=\"SourceGraphic\" in2=\"k\"")];
        let blur = "<filter id=\"g\"><feGaussianBlur stdDeviation=\"2\"/></filter>";
        let image = "<filter id=\"i\"><feImage href=\"#t\"/><feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge></filter>";
        let defs = [&big("f", SRGB, &body.concat()), blur, image].concat();
        let src = doc("", &defs, outer).replace("<circle", &format!("<circle style=\"filter:{inner}\""));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (e, _, tot) = t.estimate_with(&RenderOptions::DEFAULT, Quality::DEFAULT, &Never).unwrap();
        (e.render.peak_bytes, e.render.work, tot.layer_work)
    };
    let on = "filter=\"url(#f)\"";
    for (inner, outer) in [
        ("blur(2px)", on),
        ("drop-shadow(2px 2px 2px #000)", on),
        ("url(#g)", on),
        ("url(#i)", on),
        ("none", "style=\"filter:blur(2px) url(#f)\""),
        ("none", "style=\"filter:url(#f) blur(2px)\""),
        ("url(#i)", "style=\"filter:url(#g) url(#f)\""),
    ] {
        let (base, far) = (around("100", inner, outer), around("1e7", inner, outer));
        assert!(far.0 <= base.0 * 2 && far.1 <= base.1 * 2 && far.2 <= base.2 * 2, "{inner} {outer}：{far:?} {base:?}");
    }
    // 倍率で f32 の外へ出る scale：全部透明
    let f = big("f", SRGB, &dp("3e38", "RG", "in=\"SourceGraphic\" in2=\"SourceGraphic\""));
    assert!(draw(&doc("scale(4)", &f, "filter=\"url(#f)\"")).0.iter().all(|&v| v == 0));
}

/// 確かめに通す文書：データの組のすべて（64 × 40）。
fn data_docs() -> Vec<String> {
    let groups = [
        data::VALUE,
        data::SYNTAX,
        data::READ,
        data::SPACE,
        data::TAINT,
        data::REACH,
        data::ORIGIN,
        data::UNITS,
        data::CHAIN,
        data::LOCAL,
        data::KNOWN,
    ];
    groups.iter().flat_map(|g| g.iter()).map(|c| doc64(c.2, &expand(c.1))).collect()
}

/// 確かめに使う filter の要素の並び（印は 1 文字の id）。
fn defs() -> (String, Vec<&'static str>) {
    let own = "in=\"SourceGraphic\" in2=\"SourceGraphic\"";
    let k = "in=\"SourceGraphic\" in2=\"k\"";
    let flood = "<feFlood flood-color=\"#a52\" flood-opacity=\".4\" result=\"k\"/>";
    let list: Vec<(&str, &str, String)> = vec![
        ("a", SRGB, dp("20", "RG", own)),
        ("b", "", dp("-35.5", "BA", own)),
        // 丸めずに読む決まった色・色の段・ずらし・タイル・箱つき
        ("c", SRGB, [flood, &dp("90", "RG", k)].concat()),
        ("d", "", [flood, "<feColorMatrix type=\"hueRotate\" values=\"70\" result=\"k\"/>", &dp("60", "GB", k)].concat()),
        ("e", SRGB, [flood, "<feOffset dx=\"3.4\" dy=\"-2\" result=\"k\"/>", &dp("60", "GB", k)].concat()),
        ("f", SRGB, [flood.replace("/>", " x=\"30\" y=\"20\" width=\"9\" height=\"7\"/>").as_str(), "<feTile result=\"k\"/>", &dp("44", "RB", k)].concat()),
        ("g", "", [flood.replace("/>", " x=\"30\" y=\"20\" width=\"40\" height=\"27\"/>").as_str(), &dp("44", "RB", k)].concat()),
        // 地図と入りが前のプリミティブ
        ("h", SRGB, ["<feGaussianBlur stdDeviation=\"2 1\" result=\"k\"/>", &dp("30", "AR", k), &dp("-12", "GB", "in2=\"k\"")].concat()),
        ("i", SRGB, ["<feImage href=\"#t\" x=\"8\" y=\"6\" result=\"i\"/>", &dp("30", "RG", "in=\"i\" in2=\"SourceGraphic\""), "<feMerge><feMergeNode/><feMergeNode in=\"SourceGraphic\"/></feMerge>"].concat()),
        ("j", "", ["<feConvolveMatrix kernelMatrix=\"1 1 1 1 2 1 1 1 1\" result=\"k\"/><feMorphology radius=\"1\" result=\"m\"/>", &dp("25", "RG", "in=\"m\" in2=\"k\""), "<feGaussianBlur stdDeviation=\"1\"/>"].concat()),
        // 素通し・空の地図・離れた地図
        ("l", SRGB, ["<feImage href=\"#t\" result=\"k\"/>", &dp("30", "RG", k), "<feOffset dx=\"4\"/>"].concat()),
        ("m", SRGB, ["<feFlood x=\"-50\" y=\"-50\" width=\"4\" height=\"4\" result=\"k\"/>", &dp("13", "RG", &format!("{k} x=\"20\" y=\"9\" width=\"70\" height=\"60\""))].concat()),
        ("n", "", ["<feFlood x=\"90\" y=\"50\" width=\"14\" height=\"14\" result=\"k\"/><feFlood flood-color=\"#28c\" x=\"30\" y=\"20\" width=\"14\" height=\"14\" result=\"n\"/>", &dp("13", "RG", "in=\"n\" in2=\"k\"")].concat()),
        // 部分領域・極端な scale
        ("o", SRGB, dp("40", "RG", &format!("{own} x=\"40.5\" y=\"24.25\" width=\"30\" height=\"22.5\""))),
        ("p", SRGB, dp("1e6", "RG", own)),
        ("q", "", dp("3e38", "AB", own)),
        ("r", SRGB, dp("255", "RG", own)),
    ];
    let mut s: String = list.iter().map(|(id, a, b)| big(id, a, b)).collect();
    let mut ids: Vec<&str> = list.iter().map(|v| v.0).collect();
    // 既定の領域・objectBoundingBox の単位
    s.push_str(&format!("<filter id=\"s\">{}</filter>", dp("15", "RG", own)));
    s.push_str(&format!(
        "<filter id=\"u\" x=\"-1\" y=\"-1\" width=\"3\" height=\"3\" primitiveUnits=\"objectBoundingBox\">{}</filter>",
        dp("0.3", "RG", own)
    ));
    ids.extend(["s", "u"]);
    (s, ids)
}

/// 確かめに通す文書：120 × 80 の中身に、群の変形 `t` の下で filter を 1 つずつ掛けた形。
fn framed(t: &str) -> Vec<String> {
    let (defs, ids) = defs();
    ids.iter().map(|id| doc(t, &defs, &format!("filter=\"url(#{id})\""))).collect()
}

/// 確かめに通す文書：filter の並び・拡大と反転・入れ子・pattern と mask の中身。
fn mixed() -> Vec<String> {
    let (defs, _) = defs();
    vec![
        doc("", &defs, "style=\"filter: url(#a) url(#h) blur(1px) url(#c)\""),
        doc("rotate(-9 60 40)", &defs, "style=\"filter: invert(.3) url(#a) url(#a) opacity(.7)\""),
        doc("", &defs, "style=\"filter: drop-shadow(2px 2px 1px currentcolor) url(#a) saturate(2) url(#d)\""),
        doc("matrix(1.1 .2 -.3 .9 8 4)", &defs, "style=\"filter: drop-shadow(2px 2px 1px #036) url(#b) url(#l)\""),
        doc("translate(-30 -20) scale(1.7)", &defs, "filter=\"url(#h)\""),
        doc("scale(.37)", &defs, "filter=\"url(#a)\""),
        doc("matrix(-1 0 0 1 120 0)", &defs, "filter=\"url(#e)\""),
        doc("scale(3 .5)", &defs, "filter=\"url(#b)\""),
        doc("", &defs, "filter=\"url(#a)\"").replace("<circle", "<circle filter=\"url(#l) url(#s)\""),
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\"><defs><rect id=\"t\" x=\"2\" y=\"2\" width=\"14\" height=\"10\" fill=\"#c33\"/>{defs}\
             <pattern id=\"pt\" x=\"3\" y=\"5\" width=\"40\" height=\"30\" patternUnits=\"userSpaceOnUse\"><rect x=\"8\" y=\"8\" width=\"20\" height=\"12\" fill=\"#fc0\" filter=\"url(#s)\"/></pattern>\
             <mask id=\"mm\"><rect x=\"10\" y=\"10\" width=\"90\" height=\"50\" fill=\"#fff\" filter=\"url(#a)\"/></mask></defs>\
             <rect width=\"120\" height=\"50\" fill=\"url(#pt)\"/>\
             <rect x=\"30\" y=\"20\" width=\"50\" height=\"40\" fill=\"#06c\" mask=\"url(#mm)\" filter=\"url(#b) url(#h)\"/></svg>"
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

/// 同じ確かめ：格子の群の下の 1 つずつの filter と、filter の並び・拡大と反転・入れ子・pattern と mask の中身。
#[test]
fn grid_documents_pass_the_render_checks() {
    pass(&framed(FRAMES[0]), &HEADS);
    pass(&mixed(), &HEADS);
}

/// 見積もり ≥ 計画の数え方（回した群の下）：最後の写しは 1 画素に 4 回、値の色の空間で読む。feDisplacementMap が計画でだけ feOffset に
/// 替わるか、タイルが値を区画に置くかで、値の空間が変わる形（3 回目のレビュー。直しの前は見積もりが実際の 0.39〜0.94 倍）。
#[test]
fn turned_copies_of_loosened_values_fit_the_estimate() {
    const L: &str = "color-interpolation-filters=\"linearRGB\"";
    let doc = |t: &str, body: &str, rect: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"800\" height=\"700\"><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"800\" height=\"700\">{body}</filter><g transform=\"{t}\"><rect {rect} fill=\"#08f\" filter=\"url(#f)\"/></g></svg>"
        )
    };
    let flood = "<feFlood flood-color=\"#a52\" y=\"506\" height=\"20\" result=\"k\"/>";
    let docs = [
        // SourceAlpha（黒：どちらの空間でもない）をずらす feOffset に替わる
        doc(
            "rotate(.01)",
            &[
                flood,
                &dp("4", "RG", "in=\"SourceAlpha\" in2=\"k\" x=\"100\" y=\"480\" width=\"40\" height=\"40\""),
                "<feTile x=\"0\" y=\"0\" width=\"800\" height=\"495\"/>",
            ]
            .concat(),
            "x=\"100\" y=\"100\" width=\"600\" height=\"400\" stroke=\"#f80\" stroke-width=\"4\"",
        ),
        // sRGB のタイルの連鎖を、linearRGB の feDisplacementMap（替わらない）が読む
        doc(
            "rotate(10 200 200)",
            &[
                format!(
                    "<feOffset x=\"100\" y=\"100\" width=\"40\" height=\"40\" {SRGB}/><feTile {SRGB} result=\"t\"/>"
                ),
                dp(
                    "10",
                    "RG",
                    &format!("in=\"t\" in2=\"SourceGraphic\" {L} x=\"150\" y=\"150\" width=\"40\" height=\"40\""),
                ),
                format!("<feTile {SRGB}/>"),
            ]
            .concat(),
            "x=\"90\" y=\"90\" width=\"120\" height=\"120\"",
        ),
        // 値を区画に置く linearRGB のタイルのあとの、sRGB のタイル
        doc(
            "rotate(33 80 80)",
            &[
                dp("60", "RG", &format!("in2=\"SourceAlpha\" {SRGB} x=\"38\" y=\"16\" width=\"73\" height=\"89\"")),
                format!("<feOffset dx=\"-1\" {L} x=\"48\" y=\"4\" width=\"116\" height=\"98\"/>"),
                format!("<feTile {L} x=\"28\" y=\"10\" width=\"92\" height=\"79\"/>"),
                format!("<feTile {SRGB} width=\"160\" height=\"160\"/>"),
            ]
            .concat(),
            "x=\"10\" y=\"10\" width=\"130\" height=\"120\" stroke=\"#f80\" stroke-width=\"3\"",
        ),
        // 要素を指す feImage の層が、描く先の外の遠くまで届く：走査の幅は層の幅（読む範囲が広がる分）
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\"><defs><path id=\"t\" d=\"M-3000 50L4000 0L4000 100Z\" fill=\"#5a3\"/><filter id=\"f\" filterUnits=\"userSpaceOnUse\" x=\"-2000\" y=\"0\" width=\"5000\" height=\"100\" {SRGB}><feFlood flood-color=\"#a52\" result=\"k\"/><feImage href=\"#t\" result=\"e\"/>{}</filter></defs><rect x=\"10\" width=\"4\" height=\"4\" fill=\"#08f\" filter=\"url(#f)\"/></svg>",
            dp("2000", "RG", "in=\"e\" in2=\"k\"")
        ),
    ];
    let open = RenderOptions {
        limits: RenderLimits { render_work: u64::MAX, estimate_work: u64::MAX, ..RenderLimits::DEFAULT },
        ..RenderOptions::DEFAULT
    };
    for (n, src) in docs.iter().enumerate() {
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (est, _, _) = t.estimate_with(&open, Quality::DEFAULT, &Never).unwrap();
        let plan = t.plan(&open, &Never).unwrap();
        let whole = PixelRect { x: 0, y: 0, width: plan.width, height: plan.height };
        let real = plan.estimate_region_watch(whole, &Never, &mut crate::doc::Watch::default()).unwrap();
        assert!(
            est.render.work >= real.work && est.render.peak_bytes >= real.peak_bytes,
            "{n} 件目：見積もり {:?} < 計画 {real:?}\n{src}",
            est.render
        );
    }
}

/// 見積もり ≥ 計画の数え方：見積もりの中身の箱（線の外接の余裕を含む）には地図が届き、計画の箱には届かない feDisplacementMap。
/// 計画では値を通すだけの feOffset に替わり、読み手が `in` の連鎖や空間の違う中身をじかに読む：見積もりはその手間と、連鎖の深さの
/// 上限・タイルの置く区画を足す（2 回目のレビュー。直しの前は見積もり < 実際）。箱の余裕の分の手間に隠れないように、大きな中身で
/// 数だけを比べる（描かない）。
#[test]
fn maps_out_of_reach_only_in_the_plan_fit_the_estimate() {
    let hues: String = (0..31).map(|k| format!("<feColorMatrix type=\"hueRotate\" values=\"{}\"/>", k + 1)).collect();
    let merge = |n: usize| format!("<feMerge>{}</feMerge>", "<feMergeNode in=\"d\"/>".repeat(n));
    let region = "filterUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"800\" height=\"700\"";
    // 中身の下の縁は y = 502、線の余裕（留め継ぎの 4 倍）を足した見積もりの箱の下の縁は 508。地図の上の縁 `y` は、その間に
    // ずらしの届き 2（ぼかしと影が続けば、その広がりも）を足した所
    let late = |cs: &str, y: i32, pre: &str, tail: &str| {
        let own = if pre.is_empty() { "SourceGraphic" } else { "c" };
        let pre = if pre.is_empty() { String::new() } else { format!("{pre}<feOffset result=\"c\"/>") };
        format!(
            "<filter id=\"f\" {region} {cs}>{pre}<feFlood flood-color=\"#a52\" y=\"{y}\" height=\"20\" result=\"k\"/>{}{tail}</filter>",
            dp("4", "RG", &format!("in=\"{own}\" in2=\"k\" result=\"d\""))
        )
    };
    let glow = "<feGaussianBlur stdDeviation=\"2\" result=\"b\"/><feMerge><feMergeNode in=\"b\"/><feMergeNode in=\"d\"/></feMerge>";
    let part = "x=\"-3\" y=\"506\" width=\"20\" height=\"9\"";
    let tile = |cs: &str, tail: &str| {
        format!(
            "<filter id=\"f\" {region} {cs}><feFlood flood-color=\"#28c\" {part} result=\"n\"/><feOffset in=\"SourceGraphic\" result=\"k\"/>{}<feTile height=\"400\"/>{tail}</filter>",
            dp("4", "RG", &format!("in=\"n\" in2=\"k\" {part}"))
        )
    };
    // 要る範囲が部分領域の外で、値のありうる箱が空：替わった feOffset の値は透明で、読み手は `in` の連鎖を払わない
    let hollow = format!(
        "<filter id=\"f\" {region} {SRGB}><feFlood flood-color=\"#28c\"/>{hues}<feOffset result=\"c\"/><feFlood flood-color=\"#a52\" result=\"k\"/>{}<feMerge><feMergeNode in=\"k\"/>{}</feMerge><feOffset y=\"0\" height=\"500\"/></filter>",
        dp("4", "RG", "in=\"c\" in2=\"k\" y=\"504\" height=\"100\" result=\"d\""),
        "<feMergeNode in=\"d\"/>".repeat(8)
    );
    let filters = [
        hollow,
        late(SRGB, 506, &hues, &merge(1)),
        late(SRGB, 506, &hues, &merge(16)),
        late(SRGB, 506, &hues, &format!("{hues}{}", merge(2))),
        late("", 506, &hues, &merge(5)),
        late("", 506, "", &merge(3)),
        late("", 506, "", "<feBlend in=\"d\" in2=\"d\" mode=\"multiply\"/>"),
        late("", 515, "", glow),
        late("", 519, "", "<feDropShadow dx=\"2\" dy=\"2\" stdDeviation=\"2\"/>"),
        late("", 506, "<feFlood flood-color=\"#28c\" y=\"50\" height=\"452\"/>", &merge(4)),
        late("", 506, "", &format!("<feConvolveMatrix height=\"500\" order=\"1\" kernelMatrix=\"1\"/>{hues}")),
        tile(SRGB, ""),
        tile("", "<feMorphology radius=\"1\"/>"),
    ];
    let open = RenderOptions {
        limits: RenderLimits { render_work: u64::MAX, estimate_work: u64::MAX, ..RenderLimits::DEFAULT },
        ..RenderOptions::DEFAULT
    };
    for (n, f) in filters.iter().enumerate() {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"800\" height=\"700\">{f}<rect x=\"100\" y=\"100\" width=\"600\" height=\"400\" fill=\"#08f\" stroke=\"#f80\" stroke-width=\"4\" filter=\"url(#f)\"/></svg>"
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        let (est, _, _) = t.estimate_with(&open, Quality::DEFAULT, &Never).unwrap();
        let plan = t.plan(&open, &Never).unwrap();
        // 計画では feOffset に替わっている
        assert!(plan.fprims.as_slice().iter().all(|p| p.kind != crate::filter::K_DISP), "{n} 件目");
        let whole = PixelRect { x: 0, y: 0, width: plan.width, height: plan.height };
        let real = plan.estimate_region_watch(whole, &Never, &mut crate::doc::Watch::default()).unwrap();
        assert!(
            est.render.work >= real.work && est.render.peak_bytes >= real.peak_bytes,
            "{n} 件目：見積もり {:?} < 計画 {real:?}\n{src}",
            est.render
        );
        // 値の区域が空なら、見積もりも `in` の連鎖を数えない
        assert!(n != 0 || est.render.work < 200_000_000, "{:?}", est.render);
    }
}

/// SourceAlpha を動かす feDisplacementMap は、中身と同じく空間が決まっている：読み手ごとに空間を直す分を見積もりに数えない。
#[test]
fn displaced_alpha_is_not_estimated_with_a_conversion() {
    let open = RenderOptions {
        limits: RenderLimits { render_work: u64::MAX, estimate_work: u64::MAX, ..RenderLimits::DEFAULT },
        ..RenderOptions::DEFAULT
    };
    let work = |own: &str| {
        let src = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"400\" height=\"300\"><filter id=\"f\" {SRGB}>{}<feMerge>{}</feMerge></filter><rect width=\"400\" height=\"300\" filter=\"url(#f)\"/></svg>",
            dp("20", "RG", &format!("in=\"{own}\" in2=\"SourceGraphic\" result=\"d\"")),
            "<feMergeNode in=\"d\"/>".repeat(8)
        );
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
        t.estimate_with(&open, Quality::DEFAULT, &Never).unwrap().0.render.work
    };
    let (alpha, graphic) = (work("SourceAlpha"), work("SourceGraphic"));
    assert!(alpha <= graphic + graphic / 10, "{alpha} {graphic}");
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

/// 座標の上限（±2²² 画素）の端から端まで届く中身の、右・下の端の画素をキャンバスへ運んでも、範囲の描画は全体と同じ：読む位置の
/// 原点を頭打ちにしないと、位置と原点の和がちょうど 2²³ になる画素だけが、読む箱の 1 画素外を読む（1 回目のレビュー）。区域が
/// 800 万行になるので、文書は 1 つだけ。
#[test]
fn sources_at_the_coordinate_limit_stay_within_reach() {
    let wide = r##"x="-1e6" y="-1e7" width="2e6" height="2e7""##;
    let src = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="600"><filter id="f" {SRGB} filterUnits="userSpaceOnUse" {wide}><feFlood flood-color="#f00" result="k"/>{}<feOffset in="d" dy="-4194100" result="a"/><feOffset in="d" dy="4194304" x="-1e6" y="0" width="2e6" height="9" result="b"/><feMerge><feMergeNode in="a"/><feMergeNode in="b"/></feMerge></filter><g transform="scale(.001 1)" filter="url(#f)"><rect x="-20000" y="-4.2e6" width="40000" height="6000" fill="#08f"/><rect x="-20000" y="4193900" width="40000" height="1000" fill="#08f"/></g></svg>"##,
        dp("-11.6875", "RR", "in=\"SourceGraphic\" in2=\"k\" result=\"d\"")
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let shot = |y: u32, h: u32| {
        let mut px = vec![0u8; h as usize * 4];
        let rect = PixelRect { x: 0, y, width: 1, height: h };
        plan.render_region(rect, &mut PixmapMut::new(&mut px, 1, h, 4).unwrap(), &Never).unwrap();
        px
    };
    // 出る画素の下の端（行 204）の前後を 1 行ずつ
    let all = shot(0, 600);
    for y in 200..206u32 {
        assert_eq!(all[y as usize * 4..][..4], shot(y, 1), "{y}");
    }
    assert!(all[203 * 4..][..4].iter().any(|&v| v != 0));
}

/// 範囲の見積もり自身の払い（見積もりの段の手間）は、feDisplacementMap の文書でも見積もりが `estimate_work` と比べる上限
/// （`region_self`）の内。
#[test]
fn displacement_region_estimates_fit_their_own_bound() {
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
