#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used
)]
//! 破線を付けた長さ 0 の部分パス：描くか描かないかが Chrome と同じ（道が線 1 本だけのときだけ点を描く）と、見積もり ≥ 実際。

use crate::cancel::Never;
use crate::fuzzing::{Check, render_ops_limited};
use crate::{PixmapMut, RenderOptions};

fn doc(body: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"80\" fill=\"none\" stroke=\"#000\">{body}</svg>"
    )
}

/// 点 (60, 40) のまわりの α の和。
fn ink(src: &str) -> u64 {
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::Resources::NONE, &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let mut px = vec![0u8; 120 * 80 * 4];
    plan.render(&mut PixmapMut::new(&mut px, 120, 80, 480).unwrap(), &Never).unwrap();
    (30..50).flat_map(|y| (48..72).map(move |x| (y, x))).map(|(y, x)| u64::from(px[(y * 120 + x) * 4 + 3])).sum()
}

/// 線の種類（太い・1 画素・1 画素より細い・non-scaling の太い線と細い線・縮めて細くなる線）。
const LINES: &[&str] = &[
    "stroke-width=\"14\"",
    "stroke-width=\"1\"",
    "stroke-width=\".6\"",
    "stroke-width=\"14\" vector-effect=\"non-scaling-stroke\" transform=\"translate(60 40) scale(2 1.5) translate(-60 -40)\"",
    "stroke-width=\"1\" vector-effect=\"non-scaling-stroke\" transform=\"translate(60 40) scale(2 1.5) translate(-60 -40)\"",
    "stroke-width=\"2\" transform=\"translate(60 40) scale(.4) translate(-60 -40)\"",
];

/// 描く・描かないの条件。Chrome 159 の出力から決めた（照らした形は 1 万ほどで、下の表はその中の代表）。
#[test]
fn dashed_dots_follow_chrome() {
    let shapes: &[(&str, bool)] = &[
        // 線 1 本だけの道：頭が線の部分にかかれば描く
        ("<path d=\"M60 40h0\"@/>", true),
        ("<path d=\"M60 40L60 40\"@/>", true),
        ("<path d=\"M60 40a0 0 0 0 0 0 0\"@/>", true),
        ("<path d=\"M5 5M20 20M60 40v0\"@/>", true),
        ("<line x1=\"60\" y1=\"40\" x2=\"60\" y2=\"40\"@/>", true),
        ("<polyline points=\"60,40 60,40\"@/>", true),
        // 長さ 0 ではないが、細い線の歩く f32 の点では同じ点になる
        ("<path d=\"M60 40h.000001\"@/>", true),
        ("<line x1=\"60\" y1=\"40\" x2=\"60.00000000000001\" y2=\"40\"@/>", true),
        // ほかは描かない
        ("<path d=\"M60 40h0h0\"@/>", false),
        ("<path d=\"M60 40c0 0 0 0 0 0\"@/>", false),
        ("<path d=\"M60 40q0 0 0 0\"@/>", false),
        ("<path d=\"M60 40h0M80 40\"@/>", false),
        ("<path d=\"M60 40h0M60 40h0\"@/>", false),
        ("<path d=\"M20 5H100M60 40h0\"@/>", false),
        ("<path d=\"M60 40h0M20 5H100\"@/>", false),
        ("<path d=\"M20 5zM60 40h0\"@/>", false),
        ("<path d=\"M60 40h0z\"@/>", false),
        ("<path d=\"M60 40z\"@/>", false),
        ("<polyline points=\"60,40 60,40 60,40\"@/>", false),
        ("<polygon points=\"60,40 60,40\"@/>", false),
    ];
    for &(shape, lone) in shapes {
        for &line in LINES {
            for cap in ["round", "square", "butt"] {
                for (dash, on) in
                    [("20 18", true), ("4 0 0 8", true), ("0 6", true), ("20 18\" stroke-dashoffset=\"25", false)]
                {
                    let at = format!(" {line} stroke-linecap=\"{cap}\" stroke-dasharray=\"{dash}\"");
                    let src = doc(&shape.replace('@', &at));
                    assert_eq!(ink(&src) > 0, lone && on && cap != "butt", "{src}");
                }
                // 破線がなければ（合計 0 も）、どれも点を描く
                let src =
                    doc(&shape.replace('@', &format!(" {line} stroke-linecap=\"{cap}\" stroke-dasharray=\"0 0\"")));
                assert_eq!(ink(&src) > 0, cap != "butt", "{src}");
            }
        }
    }
}

/// 縮める変形で、描く座標系の f32 の点が 1 つにまとまる細い線（線 1 本だけの道）も、点を描く。
#[test]
fn collapsed_thin_lines_keep_their_dot() {
    let shrunk = [
        "d=\"M0 0h1\" transform=\"translate(60.5 40.5) scale(.000001 1)\"",
        "d=\"M0 0v10\" transform=\"translate(60.5 40.5) scale(1 .0000001)\" vector-effect=\"non-scaling-stroke\"",
        "d=\"M3 3M0 0l1 1\" transform=\"translate(60.5 40.5) scale(.0000001)\" vector-effect=\"non-scaling-stroke\"",
    ];
    for at in shrunk {
        for (dash, on) in [("6 6", true), ("20 18\" stroke-dashoffset=\"25", false)] {
            let src =
                doc(&format!("<path {at} stroke-width=\"1\" stroke-linecap=\"square\" stroke-dasharray=\"{dash}\"/>"));
            assert_eq!(ink(&src) > 0, on, "{src}");
        }
    }
}

/// 見積もり ≥ 実際・範囲 = 全体の切り出しなどの約束（[`render_ops_limited`]）を、全体と、狭い範囲で確かめる。上限で断られずに
/// 計画まで通ることも見て、計画の手間の見積もりが実際の何倍かを返す。
fn holds(src: &str, what: &str) -> f64 {
    for head in [[0u8, 0, 0, 0], [8, 40, 20, 60], [3, 50, 30, 0x35]] {
        let mut data = head.to_vec();
        data.extend_from_slice(src.as_bytes());
        let out = render_ops_limited(
            &data,
            &crate::Resources::NONE,
            &crate::limits::Limits::DEFAULT,
            &crate::limits::RenderLimits::DEFAULT,
        );
        assert_eq!(out.check, Check::Ok, "{what}");
    }
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::Resources::NONE, &Never).unwrap();
    let mut w = crate::doc::Watch::default();
    let est = t.estimate_watch(&RenderOptions::DEFAULT, &Never, &mut crate::doc::Watch::default()).unwrap();
    t.plan_watch(&RenderOptions::DEFAULT, crate::plan::Quality::DEFAULT, &Never, &mut w).unwrap();
    est.plan.work as f64 / w.work as f64
}

/// 頭の点が重なっていても（長さ 0 の区間・細い線の歩く f32 で同じ点になる区間）、長さのある部分パスは分ける：全部の点が
/// 同じかを見る。
#[test]
fn leading_points_together_do_not_hide_the_line() {
    for line in LINES {
        for dash in ["20 18", "2 3", "20 18\" stroke-dashoffset=\"25"] {
            let at = format!("{line} stroke-linecap=\"round\" stroke-dasharray=\"{dash}\"");
            let plain = ink(&doc(&format!("<path d=\"M52 40H68\" {at}/>")));
            assert!(plain > 0, "{at}");
            for head in ["h0h0h0", "h.00000001h.00000001"] {
                assert_eq!(ink(&doc(&format!("<path d=\"M52 40{head}H68\" {at}/>"))), plain, "{head} {at}");
            }
        }
    }
}

/// 始めの点に戻る開いた線は、長さ 0 の部分パスではない。
#[test]
fn open_lines_that_return_to_the_start_are_dashed() {
    for line in LINES {
        for back in ["M52 36H68V44H52V36", "M60 40h8h-8", "M60 40h.5h-.5", "M52 40C68 20 68 60 52 40"] {
            for dash in ["20 18", "2 3"] {
                let src =
                    doc(&format!("<path d=\"{back}\" {line} stroke-linecap=\"round\" stroke-dasharray=\"{dash}\"/>"));
                assert!(ink(&src) > 0, "{src}");
            }
        }
    }
}

/// 線 1 本だけかを見る手間を、見た節の数だけ払う：移動が前に続く道は、後ろに続く道（2 つ目の節で見終わる）より、移動 1 つにつき
/// `OP_STEP` 1 つ多い。
#[test]
fn looking_for_a_lone_line_is_paid() {
    let work = |d: &str, line: &str| -> u64 {
        let src = doc(&format!("<path d=\"{d}\" {line} stroke-linecap=\"round\" stroke-dasharray=\"20 18\"/>"));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::Resources::NONE, &Never).unwrap();
        let mut w = crate::doc::Watch::default();
        t.plan_watch(&RenderOptions::DEFAULT, crate::plan::Quality::DEFAULT, &Never, &mut w).unwrap();
        w.work
    };
    let moves = "M60 40".repeat(500);
    for line in LINES {
        let at = format!("{line} stroke-linecap=\"round\" stroke-dasharray=\"20 18\"");
        let one = ink(&doc(&format!("<path d=\"M60 40h0\" {at}/>")));
        assert!(one > 0, "{line}");
        assert_eq!(ink(&doc(&format!("<path d=\"{moves}M60 40h0\" {at}/>"))), one, "{line}");
        let (before, after) = (work(&format!("{moves}M60 40h0"), line), work(&format!("M60 40h0{moves}"), line));
        assert!(before >= after + 499 * crate::cost::OP_STEP, "{line}：{before} {after}");
    }
}

/// 頭に続く移動の多い道（線 1 本だけかを見る手間は、移動の分の見積もりで払う）と、点の多い道。
#[test]
fn dashed_dots_hold_the_estimates() {
    let many = |s: &str, n: usize| s.repeat(n);
    let paths = [
        format!("{}M60 40h0", many("M5 5", 600)),
        format!("{}M60 40h0M7 7", many("M5 5", 600)),
        format!("{}M600 400h0", many("M5 5", 600)),
        many("M60 40h0", 300),
        format!("M60 40{}", many("h0", 300)),
        format!("M60 40{}", many("c0 0 0 0 0 0", 300)),
        format!("M20 40{}H90", many("h0", 300)),
        many("M60 40h0h5", 300),
        many("M60 40z", 300),
        "M60 40h0".to_string(),
    ];
    for (k, d) in paths.iter().enumerate() {
        for line in LINES {
            for (dash, off) in [("20 18", 0), ("4 0 0 8", 4), ("1", 1), ("0 6 0 0 0 0 0 0", 0)] {
                let src = doc(&format!(
                    "<path d=\"{d}\" {line} stroke-linecap=\"round\" stroke-dasharray=\"{dash}\" stroke-dashoffset=\"{off}\"/>"
                ));
                let slack = holds(&src, &format!("{k} {line} {dash}"));
                assert!(slack >= 1.0, "{slack}");
            }
        }
    }
}

/// 頭に移動の続く道を何度も使っても（use・marker・pattern・mask）、見る手間は使うたびに見積もりに入っている。
#[test]
fn shared_dashed_dots_hold_the_estimates() {
    let path = format!(
        "<path id=\"p\" d=\"{}M6 4h0\" LINE stroke-linecap=\"round\" stroke-dasharray=\"20 18\"/>",
        "M5 5".repeat(400)
    );
    let uses = |n: usize| -> String {
        (0..n).map(|i| format!("<use href=\"#p\" x=\"{}\" y=\"{}\"/>", i % 11 * 10, i / 11 * 9)).collect()
    };
    let bodies: [(&str, String); 5] = [
        ("use", format!("<defs>{path}</defs>{}", uses(60))),
        (
            "marker",
            format!(
                "<marker id=\"m\" markerUnits=\"userSpaceOnUse\" markerWidth=\"12\" markerHeight=\"8\">{path}</marker><path d=\"M10 10{}\" stroke=\"none\" marker-mid=\"url(#m)\"/>",
                "l2 1".repeat(40)
            ),
        ),
        (
            "pattern",
            format!(
                "<pattern id=\"t\" width=\"12\" height=\"8\" patternUnits=\"userSpaceOnUse\">{path}</pattern><path d=\"M0 0H120V80H0z\" fill=\"url(#t)\"/><path d=\"M5 40H110\" stroke=\"url(#t)\" stroke-width=\"20\"/>"
            ),
        ),
        (
            "mask",
            format!(
                "<mask id=\"k\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"120\" height=\"80\">{path}</mask>{}",
                "<path d=\"M0 0H120V80H0z\" fill=\"#080\" mask=\"url(#k)\"/>".repeat(20)
            ),
        ),
        (
            "use の中の use",
            format!(
                "<defs>{path}<g id=\"g\">{}</g></defs><use href=\"#g\" y=\"3\"/><use href=\"#g\" x=\"3\"/>",
                uses(20)
            ),
        ),
    ];
    for (what, body) in &bodies {
        for line in LINES {
            // marker と pattern の中の non-scaling はまだ描かない（NotYet）
            if matches!(*what, "marker" | "pattern") && line.contains("non-scaling") {
                continue;
            }
            // 点 (6, 4) が動かない変形にする（見る箱の外へ出ると、見積もりも計画も道を見ない）
            let line = &line.replace("(60 40)", "(6 4)").replace("(-60 -40)", "(-6 -4)");
            let src = doc(&body.replace("LINE", line));
            let slack = holds(&src, &format!("{what} {line}"));
            // 1 度だけ使う道では 80 倍ほど。使うたびに数えていなければ、使う数（20〜60）で割った値に落ちる
            assert!(slack >= 20.0, "{what} {line}：見積もりは実際の {slack} 倍");
        }
    }
}
