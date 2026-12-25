#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used
)]
//! 閉じた部分パスの全体が 1 本の破線に入るときの始めの角：道の全体が軸に沿う長方形 1 つのときだけつなぎ、ほかは始めの点で
//! 始まり終わる開いた線にする（条件は Chrome 159 の出力から）。見分けられないほど短い線分は、角にも端にも使わない。

use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::fuzzing::{Check, render_ops_limited};
use crate::geom::stroke::PolyBuf;
use crate::geom::{PathRef, PathWriter, Transform};
use crate::mem::MVec;
use crate::plan::{LoneRect, lone_rect};
use crate::{PixmapMut, RenderOptions};

fn doc(body: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"100\" fill=\"none\" stroke=\"#000\" stroke-width=\"12\">{body}</svg>"
    )
}

fn draw(body: &str) -> Vec<u8> {
    let src = doc(body);
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::Resources::NONE, &Never).unwrap();
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let mut px = vec![0u8; 120 * 100 * 4];
    plan.render(&mut PixmapMut::new(&mut px, 120, 100, 480).unwrap(), &Never).unwrap();
    px
}

/// 道 `d` の線（`at` は属性、`wrap` は変形の属性）。
fn path(d: &str, at: &str, wrap: &str) -> String {
    format!("<g {wrap}><path d=\"{d}\" {at}/></g>")
}

/// 道 `d` に全体より長い破線を付けた絵が、破線のない `closed` の道の絵と同じか、`open` の道の絵と同じか（2 つは違う絵）。
fn joined(d: &str, closed: &str, open: &str, at: &str, wrap: &str) -> bool {
    let [a, c, o] = [(d, " stroke-dasharray=\"1000\""), (closed, ""), (open, "")]
        .map(|(d, x)| draw(&path(d, &format!("{at}{x}"), wrap)));
    assert!(c != o, "{d} {at}");
    assert!(a == c || a == o, "どちらとも違う：{d} {at} {wrap}");
    a == c
}

const CLOSED: &str = "M30 20H90V75H30z";
const OPEN: &str = "M30 20H90V75H30V20";

#[test]
fn only_a_lone_axis_aligned_rectangle_joins_its_first_corner() {
    for (d, want) in [
        // 回る向き・始めの角・辺の途中の点・始めの点に戻る終わりの線・頭に続く移動・長さ 0 の線
        ("M30 20H90V75H30z", true),
        ("M30 20V75H90V20z", true),
        ("M30 20H50H90V60V75H60H30V40z", true),
        ("M30 20H90V75H30V20z", true),
        ("M5 5M9 9M30 20H90V75H30z", true),
        ("M30 20h0H90v0V75H30z", true),
        ("M30 20A0 0 0 0 1 90 20V75H30z", true),
        // f32 で同じ座標
        ("M30.0000001 20H90V75.0000001H30z", true),
        // 閉じのあとの、始めの点の空の部分パス
        ("M30 20H90V75H30zz", true),
        ("M30 20H90V75H30zm0 0z", true),
        ("M30 20H90V75H30zM5 5M30 20z", true),
        // 閉じのあとの、始めの点での長さ 0 の線だけの、閉じた部分パス
        ("M30 20H90V75H30zh0z", true),
        ("M30 20H90V75H30zL30 20h0z", true),
        ("M30 20H90V75H30zm0 0h0zz", true),
        ("M30 20H90V75H30zM5 5M30 20h0z", true),
        ("M30 20H90V75H30zh.0000001z", true),
        ("M30 20H90V75H30za0 0 0 0 1 0 0z", true),
        // 閉じない・軸からずれる・戻る辺・まっすぐな曲線・ほかの部分パス・末尾の移動
        ("M30 20H90V75H30V20", false),
        ("M30 20L90 20.00001V75H30z", false),
        ("M30.00001 20H90V75H30z", false),
        ("M30 20H70H50H90V75H30z", false),
        ("M30 20Q60 20 90 20V75H30z", false),
        ("M30 20C50 20 70 20 90 20V75H30z", false),
        ("M30 20H90V75H30zM30 20", false),
        ("M30 20H90V75H30zM5 5z", false),
        ("M30 20H90V75H30zM5 5zm0 0z", false),
        ("M30 20H90V75H30zm0 0", false),
        ("M30 20H90V75H30zh0", false),
        ("M30 20H90V75H30zM30 20h0", false),
        ("M30 20H90V75H30zM5 5h0z", false),
        ("M30 20H90V75H30zh0zM5 5", false),
        ("M30 20H90V75H30zc0 0 0 0 0 0z", false),
        ("M5 5zM30 20H90V75H30z", false),
    ] {
        // 角の大きさの等しい 2 つの絵（f32 の刻みだけのずれは画素に出ない）と比べる
        assert_eq!(joined(d, CLOSED, OPEN, "", ""), want, "{d}");
    }
    // ほかの形は、つながない
    for p in [
        "M30 20H90L60 75",
        "M60 12L100 48L60 84L20 48",
        "M40 20H80L90 75H30",
        "M30 20H90V45H60V75H30",
        "M30 20H90V75",
        "M30 20H95H90V75H30",
    ] {
        let first = p.split_at(1).1.split(['H', 'L']).next().unwrap();
        assert!(!joined(&format!("{p}z"), &format!("{p}z"), &format!("{p}L{first}"), "", ""), "{p}");
    }
    // 逆に曲がって、始めの辺に重なって閉じる（butt ではどちらも同じ絵なので、四角い端で）
    let p = "M30 20H90V75H70V20";
    assert!(!joined(&format!("{p}z"), &format!("{p}z"), &format!("{p}L30 20"), "stroke-linecap=\"square\"", ""));
}

/// f32 で 1 点につぶれる閉じた線は、端の点を描かない。f32 で違う点なら、開いた線の端を描く。
#[test]
fn closed_specks_draw_no_caps() {
    for cap in ["round", "square"] {
        for (d, want) in [("M60 40h.0000001z", false), ("M60 40l.0000001 .0000001v0z", false), ("M60 40h.0001z", true)]
        {
            let ink = draw(&path(d, &format!("stroke-linecap=\"{cap}\" stroke-dasharray=\"20 18\""), ""));
            assert_eq!(ink.iter().any(|&v| v > 0), want, "{d} {cap}");
        }
    }
}

/// 丸めの誤差だけの長さの辺は、端の向きに使わない：弧 2 つで相対に戻る円の閉じる線と、半円まで丸めた矩形の上の辺。どちらも、
/// 始めの点にちょうど戻る形とほぼ同じ絵（端が誤った向きなら 80 を超えて違う）。
#[test]
fn rounding_edges_do_not_turn_the_caps() {
    // f64 では、24.56 + 35.4 − 35.4 は 24.56 に戻らず、37.91 + 9.9 − 4.95 は 37.91 + 4.95 より小さい
    let [y, d, x, w, r] = [24.56, 35.4, 37.91, 9.9, 4.95].map(std::hint::black_box::<f64>);
    assert!((y + d - d - y).abs() > 0.0 && x + w - r < x + r);
    let circle = "M50.5 24.56a17.7 17.7 0 1 0 0 35.4a17.7 17.7 0 1 0 0 -35.4z";
    let speck = "M50.5 24.56v.0000001A17.7 17.7 0 1 0 50.5 59.96A17.7 17.7 0 1 0 50.5 24.56z";
    let exact = "M50.5 24.56A17.7 17.7 0 1 0 50.5 59.96A17.7 17.7 0 1 0 50.5 24.56z";
    let pill = "<rect x=\"37.91\" y=\"22\" width=\"9.9\" height=\"31.24\" rx=\"4.95\"";
    let arcs = "M42.86 22A4.95 4.95 0 0 1 47.81 26.95V48.29A4.95 4.95 0 0 1 42.86 53.24A4.95 4.95 0 0 1 37.91 48.29V26.95A4.95 4.95 0 0 1 42.86 22z";
    for cap in ["butt", "square", "round"] {
        for dash in ["1000", "1000 1 2 3", "30 400 1000 1"] {
            let at = format!("stroke-width=\"8\" stroke-linecap=\"{cap}\" stroke-dasharray=\"{dash}\"");
            let pairs = [
                (path(circle, &at, ""), path(exact, &at, ""), 24),
                (path(speck, &at, ""), path(exact, &at, ""), 24),
                (format!("{pill} {at}/>"), path(arcs, &at, ""), 24),
            ];
            for (a, b, most) in pairs {
                let far = draw(&a).iter().zip(draw(&b)).map(|(x, y)| x.abs_diff(y)).max();
                assert!(far <= Some(most), "{cap} {dash} {a} {far:?}");
            }
        }
    }
}

/// 閉じの線分が、描く座標系で x も y も 1/16384 画素以下なら、長さ 0 とみなす（始めの角の継ぎ目と、破線の端の向きに使わない）。
/// 相対の命令で始めの点に戻る形の、丸めの残りがこれに当たる。境は Chrome 159 の出力から。
#[test]
fn a_closing_line_too_short_to_see_is_dropped() {
    let far = |a: &str, b: &str| draw(a).iter().zip(draw(b)).map(|(x, y)| x.abs_diff(y)).max().unwrap();
    // 相対で戻る三角とひし形：実線（はみ出す miter）・破線の全体・短い破線
    for (rel, abs) in [
        ("M12.1 4.3l7.7 14.4h-15.4l7.7-14.4z", "M12.1 4.3L19.8 18.7H4.4z"),
        ("M12.1 4.3l7.7 7.7l-7.7 7.7l-7.7-7.7l7.7-7.7z", "M12.1 4.3L19.8 12L12.1 19.7L4.4 12z"),
    ] {
        for at in [
            "",
            " stroke-dasharray=\"1000\"",
            " stroke-dasharray=\"9 2\"",
            " stroke-linecap=\"square\" stroke-dasharray=\"1000\"",
        ] {
            let at = format!("stroke-width=\"3\"{at}");
            let [a, b] = [rel, abs].map(|d| path(d, &at, "transform=\"scale(4)\""));
            assert!(far(&a, &b) <= 1, "{rel} {at}");
        }
    }
    // 境：描く画素で測る（倍率に依らない）。x と y を別に見る
    for k in [0.1, 1.0, 10.0] {
        for (x, y, dropped) in
            [(6e-5, 0.0, true), (-6e-5, 6e-5, true), (0.0, -6e-5, true), (6.5e-5, 0.0, false), (0.0, 6.5e-5, false)]
        {
            let p = |x: f64, y: f64| format!("{} {}", x / k, y / k);
            let ring = format!("M{}L{}L{}", p(16.0, 20.0), p(28.0, 80.0), p(4.0, 80.0));
            let wrap = format!("transform=\"scale({k})\"");
            let at = format!("stroke-width=\"{}\"", 6.0 / k);
            let [a, b] =
                [format!("{ring}L{}z", p(16.0 + x, 20.0 + y)), format!("{ring}z")].map(|d| path(&d, &at, &wrap));
            assert_eq!(far(&a, &b) <= 1, dropped, "{k} {x} {y}");
        }
    }
}

/// 長方形とみるのは、線を作る座標系の f32 の座標で：ふつうの線は要素の座標系、`non-scaling-stroke` は画面の座標系。
#[test]
fn rectangles_are_seen_in_the_stroking_space() {
    let nss = "vector-effect=\"non-scaling-stroke\"";
    for (wrap, at, want) in [
        ("transform=\"rotate(20 60 47)\"", "", true),
        ("transform=\"skewX(-10)\"", "", true),
        ("transform=\"translate(120 0) scale(-1 1)\"", "", true),
        ("transform=\"rotate(20 60 47)\"", nss, false),
        ("transform=\"skewX(-10)\"", nss, false),
        ("transform=\"scale(1.1 .9)\"", nss, true),
        ("transform=\"matrix(0 1 -1 0 107 -13)\"", nss, true),
    ] {
        assert_eq!(joined(CLOSED, CLOSED, OPEN, at, wrap), want, "{wrap} {at}");
    }
}

/// Chrome は、つないだ線と、端のある開いた線を重ねた絵を描く：端が継ぎ目を覆えば開いた線、継ぎ目が端を覆えば閉じた線。
#[test]
fn caps_of_a_whole_dash_rectangle_cover_or_are_covered() {
    for (cap, join, limit, want) in [
        ("butt", "miter", "4", true),
        ("butt", "miter", "1", true),
        ("butt", "round", "4", true),
        ("butt", "bevel", "4", true),
        ("round", "miter", "4", true),
        ("round", "miter", "1.42", true),
        ("round", "miter", "1.4", false),
        ("round", "bevel", "4", false),
        ("square", "miter", "1.4", false),
        ("square", "round", "4", false),
        ("square", "bevel", "4", false),
    ] {
        let at = format!("stroke-linecap=\"{cap}\" stroke-linejoin=\"{join}\" stroke-miterlimit=\"{limit}\"");
        assert_eq!(joined(CLOSED, CLOSED, OPEN, &at, ""), want, "{at}");
    }
    // 四角い端と miter も同じ形：角の縁の画素が濃くならないように、つないだ線で描く
    let at = "stroke-linecap=\"square\" stroke-width=\"11.3\"";
    assert_eq!(draw(&path(CLOSED, &format!("{at} stroke-dasharray=\"1000\""), "")), draw(&path(CLOSED, at, "")));
}

/// 長方形かを見る歩きは、節ごとに払い、違うと分かった所で止まる。見積もりはそれを覆う。
#[test]
fn looking_for_a_lone_rectangle_is_paid() {
    let walk = |d: &str| {
        let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
        let (mut verbs, mut coords): (MVec<'_, u8>, MVec<'_, f64>) = (MVec::new(&b), MVec::new(&b));
        crate::values::path::path_data(d.as_bytes(), &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
        (lone_rect(path, &Transform::IDENTITY, &b).unwrap(), b.work())
    };
    let n = 20_000u64;
    let (dots, zeros, moves) = ("h.001".repeat(n as usize), "h0".repeat(n as usize), "M1 1".repeat(n as usize));
    let closes = "z".repeat(n as usize);
    for d in [
        format!("M30 20{dots}H90V75H30z"),
        format!("M30 20{zeros}H90V75H30z"),
        format!("{moves}M30 20H90V75H30z"),
        format!("M30 20H90V75H30z{closes}"),
    ] {
        let (rect, work) = walk(&d);
        assert!(rect == LoneRect::Only && work >= n * super::super::LONE_RECT_STEP, "{} {work}", &d[..20]);
        for at in
            ["stroke-dasharray=\"1000\"", "stroke-dasharray=\"3 2\"", "stroke-dasharray=\"1000\" pathLength=\"9\""]
        {
            holds(&doc(&path(&d, at, "")), &format!("{} {at}", &d[..20]));
        }
    }
    // 見積もりは、歩きの分を節ごとに足している（実線との差で見る）
    let est = |n: usize, at: &str| {
        let src = doc(&path(&format!("M30 20H90V75H30z{}", "z".repeat(n)), at, ""));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::Resources::NONE, &Never).unwrap();
        t.estimate(&RenderOptions::DEFAULT, &Never).unwrap().plan.work
    };
    let more = |at: &str| est(1000, at) - est(0, at);
    let (dash, solid) = (more("stroke-dasharray=\"1000\""), more(""));
    assert!(dash >= solid + 1000 * super::super::LONE_RECT_STEP, "{dash} {solid}");
    let (rect, work) = walk(&format!("M30 20L40 30{dots}"));
    assert!(rect == LoneRect::No && work <= 2 * super::super::LONE_RECT_STEP, "{work}");
    let (rect, work) = walk(&"M30 20H90V75H30z".repeat(1000));
    assert!(rect == LoneRect::No && work <= 7 * super::super::LONE_RECT_STEP, "{work}");
}

/// 見積もり ≥ 実際・範囲 = 全体の切り出しなどの約束（[`render_ops_limited`]）。
fn holds(src: &str, what: &str) {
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
        assert!(out.reached, "断られた：{what}");
    }
}

fn furthest(a: &str, b: &str) -> u8 {
    draw(a).iter().zip(draw(b)).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

/// 閉じの線分を落とす境は、線を作る座標系の x と y の差 × 変形の列の長さの大きい方：回しても傾けても、画面の差でなく要素の
/// 座標系の差で決まる。`non-scaling-stroke` は画面の差。f32 で同じ座標も落とす（どれも Chrome 159 の出力から）。
#[test]
fn the_closing_line_is_measured_before_turning() {
    let nss = "vector-effect=\"non-scaling-stroke\"";
    // 1/16384 ÷ .8 = 7.63e-5
    for (wrap, at, y, dropped) in [
        ("translate(60 50) rotate(45) scale(.8)", "", 7.5e-5, true),
        ("translate(60 50) rotate(45) scale(.8)", "", 1e-4, false),
        ("translate(60 50) rotate(45) scale(.8)", nss, 7.5e-5, true),
        ("translate(60 50) rotate(45) scale(.8)", nss, 1e-4, true),
        ("translate(60 50) scale(.8)", nss, 1e-4, false),
        // 描く画素の長さでは 4e-5 と 1.2e-4（倍率を 2 度掛けると逆になる）
        ("translate(60 50) scale(4)", nss, 1e-5, true),
        ("translate(60 50) scale(.25)", nss, 4.8e-4, false),
        ("translate(60 50) scale(.8 .1)", "", 1e-4, false),
        ("translate(60 50) scale(.5 .1)", "", 1e-4, true),
        // 列の長さは .721 と 1.556（いちばん伸びる向きの倍率は 1 と 1.76）
        ("translate(60 50) scale(1 .2) rotate(45)", "", 8e-5, true),
        ("translate(60 50) scale(1 .2) rotate(45)", "", 9e-5, false),
        ("translate(60 50) skewX(50)", "", 3.7e-5, true),
        ("translate(60 50) skewX(50)", "", 4e-5, false),
    ] {
        let wrap = format!("transform=\"{wrap}\"");
        let k = if wrap.contains("scale(4)") { 0.25 } else { 1.0 };
        let [w, h, top] = [17.0, 34.0, -20.0].map(|v| v * k);
        let [a, b] = [format!("M0 {top}l{w} {h}h-{h}L0 {}z", y + top), format!("M0 {top}l{w} {h}h-{h}z")]
            .map(|d| path(&d, at, &wrap));
        assert_eq!(furthest(&a, &b) <= 1, dropped, "{wrap} {at} {y}");
    }
    let wrap = "transform=\"scale(1000) translate(-12.04 -4.28)\"";
    let [a, b] = ["M12.1 4.3L12.14 4.36H12.06L12.1000004 4.3z", "M12.1 4.3L12.14 4.36H12.06z"]
        .map(|d| path(d, "stroke-width=\".01\"", wrap));
    assert!(furthest(&a, &b) <= 1);
}

/// 全体が見分けられないほど小さい四角は、閉じの線分を落とさない（落とすと三角になり、miter の先が出る）。
#[test]
fn a_speck_keeps_its_closing_line() {
    let dot = path("M55 35H65V45H55z", "fill=\"#000\" stroke=\"none\"", "");
    let nss = "vector-effect=\"non-scaling-stroke\" stroke-width=\"10\"";
    for a in [
        path("M60 40h.00003v.00003h-.00003z", "stroke-width=\"10\"", ""),
        path("M60 40h.0000001v.0000001h-.0000001z", "stroke-width=\"10\" stroke-linecap=\"square\"", ""),
        path("M0 0H10V10H0z", nss, "transform=\"translate(60 40) scale(1e-06)\""),
    ] {
        assert!(furthest(&a, &dot) <= 2, "{a}");
    }
}

/// 見分けられないほど短い線分（直前に残した点からの x と y の差が、どちらも 1/16384 画素以下）は、始め・途中・終わりの
/// どこにあっても、角にも端にも破線の点にも使わない。足して境を超えれば残す（どれも Chrome 159 の出力から）。
#[test]
fn a_short_line_is_dropped_anywhere() {
    for (at, d) in [
        ("始め", "M30 20{}L90 30L50 80z"),
        ("途中", "M30 20L90 30{}L50 80z"),
        ("閉じの前", "M30 20L90 30L50 80L30 20{}z"),
        ("開いた始め", "M30 20{}L90 30L50 80"),
        ("開いた終わり", "M30 20L90 30L50 80{}"),
        ("曲線の前", "M30 20{}C40 10 80 10 90 30L50 80z"),
        ("曲線のあと", "M30 20C40 10 80 10 90 30{}L50 80z"),
    ] {
        // どれも、境が角や終わりの点に当たらない並び（当たる並びは次の試験）
        for dash in ["", "1000", "0 5 1000 7", "60 7", "12 9"] {
            for cap in ["butt", "round", "square"] {
                let at_ = format!("stroke-width=\"10\" stroke-linecap=\"{cap}\" stroke-dasharray=\"{dash}\"");
                let draw_ = |s: &str| path(&d.replace("{}", s), &at_, "");
                for s in ["v.0000001", "v.00006", "h-.00006", "l.00005 .00005", "v.00005v-.00005", "v.00005h.00005"] {
                    assert!(furthest(&draw_(s), &draw_("")) <= 4, "{at} {dash} {cap} {s}");
                }
            }
        }
        // 2 つ目で境を超えるので残す（1e-4 の線分 1 本と同じ）
        let at_ = "stroke-width=\"10\" stroke-linecap=\"square\"";
        let [two, one, none] = ["v.00005v.00005", "v.0001", ""].map(|s| path(&d.replace("{}", s), at_, ""));
        assert!(furthest(&two, &one) <= 4 && furthest(&one, &none) > 100, "{at}");
    }
}

/// 落とした短い線分も、破線の長さには数える：周期の境のすぐ先に残る長さで、次の破線の点が出る。落とした線分だけの破線は、その
/// 線分の向きの点（どれも Chrome 159 の出力と同じ）。
#[test]
fn a_dropped_line_still_counts_in_the_dashes() {
    let caps = |c: &str, dash: &str| format!("stroke-width=\"6\" stroke-linecap=\"{c}\" stroke-dasharray=\"{dash}\"");
    let wiggle = "v.00005v-.00005".repeat(40);
    for (d, plain) in [
        // 全長が周期（10）の 3 倍
        ("M10 20H40{}", "M10 20H40"),
        ("M10 20{}H40", "M10 20H40"),
        ("M10 20H25{}H40", "M10 20H40"),
    ] {
        for (at, whole) in [(caps("square", "7 3"), "M10 20H40.00005"), (caps("round", "0 10"), "M10 20H40.00005")] {
            let [want, none] = [whole, plain].map(|d| path(d, &at, ""));
            assert!(furthest(&want, &none) > 200, "{at}");
            for s in ["v.000002", "v.00005", "v-.00003", wiggle.as_str()] {
                assert!(furthest(&path(&d.replace("{}", s), &at, ""), &want) <= 4, "{d} {s} {at}");
            }
            // f32 で同じ点になる線分は、長さも 0
            assert!(furthest(&path(&d.replace("{}", "v.0000001"), &at, ""), &none) <= 4, "{d} {at}");
        }
    }
    // `non-scaling-stroke` でも、画面の長さで同じ
    for (k, wrap) in [(0.25, "transform=\"scale(4)\""), (4.0, "transform=\"scale(.25)\"")] {
        let at = format!("{} vector-effect=\"non-scaling-stroke\"", caps("square", "7 3"));
        let [a, want, none] =
            ["M10 20H40v.00005", "M10 20H40.00005", "M10 20H40"].map(|d| path(&scaled(d, k), &at, wrap));
        assert!(furthest(&a, &want) <= 4 && furthest(&want, &none) > 200, "{k}");
    }
    // 次の弦の長さは、落とした線分の終わりから測る：進む向きの線分では全長が変わらず、戻る向きでは 2 倍伸びる
    for (s, grows) in [("h.00005", false), ("h-.00005", true)] {
        for d in [format!("M10 20{s}H40"), format!("M10 20H25{s}H40")] {
            let at = caps("square", "0 10");
            let want = path(if grows { "M10 20H40.00005" } else { "M10 20H40" }, &at, "");
            assert!(furthest(&path(&d, &at, ""), &want) <= 4, "{d}");
        }
    }
    // f32 で同じ点になる線分のあとに歩く線分が続いても、頭の長さ 0 の点は向きを持たない
    let turn = "transform=\"rotate(20 31 31) scale(3)\"";
    let dots = |s: &str| {
        let at = "stroke-width=\"4\" stroke-linecap=\"square\" stroke-dasharray=\"0 3.67\"";
        path(&format!("M2.666666666667 10{s}L18 8.67V11.33"), at, turn)
    };
    let two = dots("L2.6666666463 9.99999999455L2.666666626 9.9999999891");
    assert!(furthest(&two, &dots("")) <= 4);
    // 角の手前の境：butt の線が角の向こうへ動かない
    let at = caps("butt", "7 3");
    for (d, want) in [
        ("M10 15H36.99997v.00005V45", "M10 15H36.99997M37 18V25M37 28V35M37 38V45"),
        ("M10 15H37v.00005V45", "M10 15H37M37 18V25M37 28V35M37 38V45"),
        // 短い線分がなくても、境が角のすぐ手前か先なら同じ（曲線の前の角も）
        ("M10 15H36.99997V45", "M10 15H37M37 18V25M37 28V35M37 38V45"),
        ("M10 15H40.00003V45", "M10 15H40M40 15V45"),
        ("M10 15H40.00003C40 25 45 35 50 45", "M10 15H40M40 15C40 25 45 35 50 45"),
    ] {
        assert!(furthest(&path(d, &at, ""), &path(want, &at, "")) <= 4, "{d}");
        // 境の近さは描く画素で決まる：4 倍と .25 倍の中の同じ形（`non-scaling-stroke` でも同じ）
        for (k, wrap) in [(0.25, "transform=\"scale(4)\""), (4.0, "transform=\"scale(.25)\"")] {
            let small = |d: &str, nss: bool| {
                let at = if nss {
                    format!("{at} vector-effect=\"non-scaling-stroke\"")
                } else {
                    format!("stroke-width=\"{}\" stroke-dasharray=\"{} {}\"", 6.0 * k, 7.0 * k, 3.0 * k)
                };
                path(&scaled(d, k), &at, wrap)
            };
            for nss in [false, true] {
                assert!(furthest(&small(d, nss), &small(want, nss)) <= 4, "{d} {k} {nss}");
            }
        }
    }
    // 落とした線分だけの破線は、その線分の向き（始め・途中・終わり）
    // 短い線分が続いて曲がっても、両端は合計の向き
    for (s, dot) in [
        ("l.00003 .00004", "l.0003 .0004"),
        ("l.00005 0", "h.0005"),
        ("l0 -.00005", "v-.0005"),
        ("h.00003v-.00003", "l.0003 -.0003"),
        ("v-.00003h.00003", "l.0003 -.0003"),
        ("h.00003v-.00004h.00003", "l.0006 -.0004"),
    ] {
        let at = caps("square", "5 15");
        let lone = "stroke-width=\"6\" stroke-linecap=\"square\"";
        let a = path(&format!("M10 10l24 32{s}"), &at, "");
        let b = format!("{}{}", path("M10 10l24 32", &at, ""), path(&format!("M34 42{dot}"), lone, ""));
        assert!(furthest(&a, &b) <= 4, "{s}");
    }
    // 角のすぐ手前で始まり、短い線分の中で終わる部分も、合計の向きの 1 本の線（途中・最後）
    let solid = |d: &str| path(d, "stroke-width=\"12\" stroke-linecap=\"square\"", "");
    let wide = |d: &str, dash: &str| {
        path(d, &format!("stroke-width=\"12\" stroke-linecap=\"square\" stroke-dasharray=\"{dash}\""), "")
    };
    let head = solid("M10 15H25");
    for (d, dash, dot) in [
        ("M10 15H35.00003v.00005", "15 10", "l.0003 .0005"),
        ("M10 15H35.00003v.00005V45", "15 10 .00005 500", "l.0003 .0002"),
        // 短い線分がなくても、角をまたぐ短い部分は同じ
        ("M10 15H35V45", "15 9.99997 .00005 500", "l.0003 .0002"),
    ] {
        let want = format!("{head}{}", solid(&format!("M35 15{dot}")));
        assert!(furthest(&wide(d, dash), &want) <= 4, "{d}");
    }
    // 短い線分のちょうど終わりで終わる部分は残した角で終わり、角からの近さも残した角から測る
    for (dash, want) in [("27.0000505 500", "M10 15H37"), ("27.00008 500", "M10 15H37v.0005")] {
        assert!(furthest(&wide("M10 15H37v.00005V45", dash), &solid(want)) <= 4, "{dash}");
    }
    // butt なら、角からの近さを残した角から測ることが見える（継ぎ目が付く）
    let butt = |d: &str, dash: &str| path(d, &format!("stroke-width=\"12\" stroke-dasharray=\"{dash}\""), "");
    for (dash, want) in [("27.00006 500", "M10 15H37"), ("27.00008 500", "M10 15H37v.0005")] {
        assert!(furthest(&butt("M10 15H37v.00005V45", dash), &butt(want, "1000")) <= 4, "{dash}");
    }
    // 短くない先で終わるときも、始めの点からそこまでの 1 本の線（先の角でちょうど終わっても）
    for (d, dash) in [
        ("M12 12L42 52V12", "4 45.999963379 .000158691 500"),
        ("M12 12L42 52v-.00012207H52", "4 45.999963379 .000158691 500"),
        ("M12 12L42 52v-.00012207", "4 45.999963379 500"),
    ] {
        let want = format!("{}{}", solid("M12 12l2.4 3.2"), solid("M42 52l.0036 -.0152"));
        let gap = furthest(&wide(d, dash), &want);
        assert!(gap <= 16, "{d} {gap}");
    }
    // 角から出る曲線のすぐ先で終わる部分は、曲線の向きで終わる（角の継ぎ目が残る）
    let past = |e: f64| butt("M12 20H40C50 40 40 50 20 50", &format!("{} 500", 28.0 + e));
    assert!(furthest(&past(5e-5), &past(5e-4)) <= 4 && furthest(&past(5e-5), &past(0.0)) > 200);
    // 角のすぐ手前で始まる部分では、短さを部分の始めの点から見る：同じ向きの短い線分を足して長くなれば、角の継ぎ目が残る
    for (d, dash, want) in [
        ("M10 15H36.99996h.00005V45", "10 16.99992 500", "M10 15H20M36.999 15H37V45"),
        ("M10 15H36.99996v.00005V45", "10 16.99992 500", "M10 15H20M37 15V45"),
        // 長くなった短い線分の先で終わる部分も
        ("M10 15H36.99996h.00005V45", "10 16.99992 .0001 500", "M10 15H20M36.999 15H37"),
    ] {
        assert!(furthest(&butt(d, dash), &butt(want, "1000")) <= 4, "{d} {dash}");
    }
    // 始めの短い線分の中で終わる最初の部分は、最後の部分につながず、別の短い線として描く
    let ring = wide("M12 12v.00005H42V42H12z", ".00003 100 40 500");
    assert!(furthest(&ring, &solid("M12 32V12M12 12v.0003")) <= 4);
    // 短い線分のあとに曲線で始まる部分は、曲線の始めの向き
    let dashed = |s: &str| wide(&format!("M20 20{s}c0 5 7 5 7 0"), "100 1");
    assert!(furthest(&dashed("h.00005"), &dashed("")) <= 2);
    // 角のすぐ手前で始まって曲線の中で終わる短い部分も
    for cap in ["butt", "square"] {
        let into = |gap: &str| {
            let at = format!("stroke-width=\"12\" stroke-linecap=\"{cap}\" stroke-dasharray=\"10 {gap} 1 500\"");
            path("M10 15H37c0 9 9 9 12 0", &at, "")
        };
        assert!(furthest(&into("16.99997"), &into("17")) <= 8, "{cap}");
    }
    // 残した短い線分のすぐ先で終わる部分は、その線分の向きで終わる
    let ends = path(
        "M10 15H36.99996l.00005 .00006V45",
        "stroke-width=\"12\" stroke-linecap=\"square\" stroke-dasharray=\"10 16.9999 .000158 500\"",
        "",
    );
    assert!(furthest(&ends, &solid("M10 15H20M36.9999 15l.0011 .0006")) <= 8);
    // 角で始まる破線の部分は、前に落とした線分があっても、残した角から次の弦の向きで始まる（閉じの線分が行き過ぎても）
    for (d, want) in [
        ("M10 10L34 42l.00003 -.00004H55", "M10 10L34 42H55"),
        ("M30 14l12 16h-24l12.00003 -16.00004z", "M30 14l12 16h-24z"),
    ] {
        for cap in ["butt", "square", "round"] {
            let at = caps(cap, "5 3");
            assert!(furthest(&path(d, &at, ""), &path(want, &at, "")) <= 4, "{d} {cap}");
        }
    }
    // 閉じの線分の中の境：位相を短い線分の長さだけ進めた、短い線分のない形と同じで、始めの角をつながない
    let of = |d: &str, off: &str| path(d, &format!("{} stroke-dashoffset=\"{off}\"", caps("butt", "7 3")), "");
    let (d, plain) = ("M14 14h24v32l-24 0l.00004 -32z", "M14 14h24v32h-24z");
    assert!(furthest(&of(d, "5"), &of(plain, "5.00004")) <= 4);
    assert!(furthest(&of(d, "5"), &of(plain, "5")) > 200);
    // 閉じの弦の長さは、落とした閉じの線分の始めまで：周が 11 周期 ＋ 2 のまま変わらず、終わりに点が出ない（行き過ぎて戻る
    // 閉じの線分では、周が伸びて出る）
    let end = |d: &str| path(d, &format!("{} stroke-dashoffset=\"8\"", caps("square", "7 3")), "");
    let [same, over, whole] =
        ["M14 14h24v32h-24v-31.99995z", "M14 14h24v32h-24v-32.00005z", "M14 14h24v32h-24z"].map(end);
    assert!(furthest(&same, &whole) <= 4 && furthest(&over, &whole) > 200);
    // 落とした閉じの線分の手前で終わる破線でも、始めと終わりの端は 1 本の破線に入る形と同じ
    let ring = "M60 30a.05 .05 0 0 1 .05 .05V70H30L59.99996 30z";
    let long = |dash: &str| path(ring, &format!("stroke-width=\"20\" stroke-dasharray=\"{dash}\""), "");
    // 弧は小さいので弦 1 本で歩く
    let total = 0.05 * core::f64::consts::SQRT_2 + 39.95 + 30.05 + (29.99996f64 * 29.99996 + 1600.0).sqrt();
    for past in [0.00001, 0.00002, 0.00003] {
        assert!(furthest(&long(&format!("{} 500", total + past)), &long("1000")) <= 1, "{past}");
    }
    assert!(furthest(&long(&format!("{} 500", total - 0.001)), &long("1000")) > 200);
    // 短い線分の多い道でも、見積もりと範囲の約束を守る（境が短い線分の中に多くある並びも）
    let many = |n: usize, k: f64| -> String {
        let one =
            |i: usize| format!("M{} {}{wiggle}h{}{wiggle}v{}{wiggle}z", i % 11 * 10, i / 11 * 7, 9.0 * k, 5.0 * k);
        (0..n).map(one).collect()
    };
    let (many, few) = (many(150, 1.0), many(20, 0.001));
    for (many, dash) in [(&many, "7 3"), (&many, "0 9 5 0"), (&few, ".00002 .00003"), (&few, ".00007 .00001")] {
        for at in [caps("square", dash), format!("{} vector-effect=\"non-scaling-stroke\"", caps("round", dash))] {
            holds(&doc(&path(many, &at, "")), &at);
        }
    }
}

/// 破線の境が閉じた部分パスの始めの角のすぐ手前か先（見分けられないほど近く）のとき：最初の部分がすぐ先で終わるなら角をつながず、
/// 最後の部分がすぐ手前で始まるなら、軸に沿う長方形 1 つの道だけは角をつなぐ（どちらも Chrome 159 の出力から）。
#[test]
fn a_dash_boundary_next_to_the_start_corner() {
    let of = |d: &str, off: f64, style: &str| {
        path(d, &format!("stroke-width=\"10\" stroke-dasharray=\"7 3\" stroke-dashoffset=\"{off}\" {style}"), "")
    };
    // どちらも周は 11 周期で、境が当たるのは始めの角だけ
    let (rect, poly) = ("M12 12h33v22h-33z", "M10 12h46v12h-37z");
    let styles = [
        ("", true),
        ("stroke-linecap=\"round\"", true),
        ("stroke-linejoin=\"round\"", true),
        ("stroke-linejoin=\"bevel\" stroke-linecap=\"square\"", false),
        ("stroke-linejoin=\"round\" stroke-linecap=\"square\"", false),
    ];
    for (style, seen) in styles {
        for e in [1e-5, 5e-5] {
            for d in [rect, poly] {
                // 最初の部分がすぐ先で終わる：角でちょうど終わるのと同じ
                assert!(furthest(&of(d, 7.0 - e, style), &of(d, 7.0, style)) <= 1, "{d} {style} {e}");
            }
            // 最後の部分がすぐ手前で始まる
            assert!(furthest(&of(poly, e, style), &of(poly, 0.0, style)) <= 1, "{style} {e}");
            let joined = furthest(&of(rect, e, style), &of(rect, 1e-3, style));
            assert!(if seen { joined <= 2 } else { joined > 100 }, "{style} {e} {joined}");
        }
        assert!(furthest(&of(poly, 1e-3, style), &of(poly, 0.0, style)) > 100, "{style}");
    }
    // 周の 6 等分を 5 桁で書いた、ふつうの長方形
    let sixths = |dash: &str| {
        format!("<rect x=\"12\" y=\"12\" width=\"32\" height=\"20\" stroke-width=\"12\" stroke-dasharray=\"{dash}\"/>")
    };
    assert!(furthest(&sixths("17.33333"), &sixths("17.3333")) <= 1);
    // 始めの短い線分の中で終わる最初の部分は、間に短い線分だけの部分があっても、最後の部分につながない
    for cap in ["butt", "square", "round"] {
        let at = format!("stroke-width=\"10\" stroke-linecap=\"{cap}\" stroke-dasharray=\"0 30 0 30 70 10\"");
        let [a, want] = ["M12 12h.00005H42v.00005V42H12z", "M12 12H42V42H12z"].map(|d| path(d, &at, ""));
        assert!(furthest(&a, &want) <= 4, "{cap} {}", furthest(&a, &want));
    }
    // 最後の部分がすぐ手前で始まり、最初の部分が点か短い線なら、合わせて 1 本の線（点は最後の辺の向き）
    let at = "stroke-width=\"8\" stroke-linecap=\"square\"";
    let sevenths =
        |d: &str, v: &str| path(d, &format!("{at} pathLength=\"100\" stroke-dasharray=\"0 {v} {v} {v}\""), "");
    for d in ["M42 14L70 66H14z", "M42 18L66 42L42 66L18 42z"] {
        assert!(furthest(&sevenths(d, "14.28571"), &sevenths(d, "14.2857")) <= 8, "{d}");
    }
    // 曲線で始まる形でも、点はまとめる
    let curve = "M20 20Q70 10 60 50L38 66z";
    assert!(furthest(&sevenths(curve, "14.28571"), &sevenths(curve, "14.2857")) <= 8);
    // 長方形ではまとめず、軸に沿ったまま（閉じない同じ形と同じ。閉じたあとに移動が残っても）。ほかに線があれば、まとめる
    for join in ["stroke-linejoin=\"round\"", "stroke-linejoin=\"bevel\"", "stroke-miterlimit=\"1\""] {
        // 先が短いときと、短い線分より少し長いとき
        for dash in [".00003 139.99994 500 1", ".00010376 139.999841309 500 1"] {
            let of = |d: &str| path(d, &format!("{at} {join} stroke-dasharray=\"{dash}\""), "");
            let open = of("M16 18H56V48H16V18");
            for tail in ["z", "zz", "zM5 5", "zm0 0", "zh0"] {
                assert!(furthest(&of(&format!("M16 18H56V48H16{tail}")), &open) <= 1, "{join} {dash} {tail}");
            }
            assert!(furthest(&of("M16 18H56V48H16zM4 56H4.001"), &of("M16 18H56V48H16V18M4 56H4.001")) > 100, "{join}");
        }
        let sevenths = |end: &str| {
            let at =
                format!("{at} {join} pathLength=\"100\" stroke-dasharray=\"14.28571\" stroke-dashoffset=\"-42.85714\"");
            path(&format!("M17 20H65V60H17{end}"), &at, "")
        };
        assert!(furthest(&sevenths("z"), &sevenths("V20")) <= 1, "{join}");
    }
    // 最後の部分につなぐ点も、その始めの点から見て短ければ落とす（始めの短い線分が角を挟んでも）
    for cap in ["butt", "square"] {
        let of = |d: &str| {
            let at = format!("stroke-width=\"12\" stroke-linecap=\"{cap}\" stroke-dasharray=\"20 113.0376167\"");
            path(d, &at, "")
        };
        assert!(furthest(&of("M20 20v.00007L62 40L20 60z"), &of("M20 20L62 40L20 60z")) <= 4, "{cap}");
        // 短い点がいくつ続いても、すべて落とす（隣どうしは見分けられる長さ、部分の始めの点からは見分けられない所）
        for n in [0usize, 1, 2, 40] {
            let zigzag = "l.00005-.000066l-.00005 .000066".repeat(n);
            // 始めの点から短い点の終わりまでの長さ（`y` はその点の y）。最後の部分は、始めの点の .00004 手前から
            let of = |y: f64, short: f64, d: &str| {
                let gap = short + 42f64.hypot(40.0 - y) + 42f64.hypot(20.0) + 40.0 - 20.0 - 0.00004;
                let at = format!("stroke-width=\"12\" stroke-linecap=\"{cap}\" stroke-dasharray=\"20 {gap:.9} 500 1\"");
                path(d, &at, "")
            };
            let short = 0.00007 + n as f64 * 2.0 * 0.00005f64.hypot(0.000066);
            let long = of(20.00007, short, &format!("M20 20v.00007{zigzag}L62 40L20 60z"));
            let plain = of(20.0, 0.0, "M20 20L62 40L20 60z");
            assert!(furthest(&long, &plain) <= 4, "{cap} {n}");
        }
    }
    // 最初の部分が曲線の中で終わる（曲線で始まる・線のあとに曲線）ときは、最後の部分がない形と同じ
    for (d, ends) in [
        ("M20 20A20 20 0 0 1 40 40V60H20z", ["0.4480", "2.6880", "22.4000"]),
        ("M20 20H40A20 20 0 0 1 60 40V60H20z", ["15", "16.6000", "28.0000"]),
    ] {
        for cap in ["butt", "square"] {
            for e in ends {
                let of = |rest: &str| {
                    let at = format!("stroke-width=\"12\" stroke-linecap=\"{cap}\" pathLength=\"100\"");
                    path(d, &format!("{at} stroke-dasharray=\"{e} {rest}\""), "")
                };
                let last = of(&format!("{:.6} 500 1", 100.0 - e.parse::<f64>().unwrap() - 0.00002));
                assert!(furthest(&last, &of("500")) <= 4, "{d} {cap} {e}");
            }
        }
    }
    // 手前と先の長さを 1/16384 の .6 倍と、.8・2 倍にした、周が 120 の三角の始めの角
    for (dash, dot) in
        [(".000048828 119.999914551 500 1", "l-.0012 -.0064"), (".000122070 119.999841309 500 1", "l.006 -.016")]
    {
        let d = "M12 52L42 12V52z";
        let gap = furthest(
            &path(d, &format!("{at} stroke-dasharray=\"{dash}\""), ""),
            &path(&format!("M12 52{dot}"), at, ""),
        );
        assert!(gap <= 16, "{dash} {gap}");
    }
}

/// 道 `d` の数をすべて `k` 倍する。
fn scaled(d: &str, k: f64) -> String {
    let mut out = String::new();
    let mut num = String::new();
    for c in d.chars().chain(['\n']) {
        if c.is_ascii_digit() || c == '.' || c == '-' {
            num.push(c);
            continue;
        }
        if !num.is_empty() {
            out.push_str(&format!("{} ", num.parse::<f64>().unwrap() * k));
            num.clear();
        }
        out.push(c);
    }
    out
}

/// 細い線では、f32 で同じ点になる線分だけを落とす（Chrome は細い線の外形を作らない）：短い線分の向きで端が延びる。
#[test]
fn a_thin_line_keeps_its_short_lines() {
    let at = |w: &str| format!("stroke-width=\"{w}\" stroke-linecap=\"square\" stroke-dasharray=\"7 3\"");
    for (w, wrap) in [("1", ""), (".1", "transform=\"scale(10)\"")] {
        let k = if wrap.is_empty() { 1.0 } else { 0.1 };
        let d = |tail: f64| format!("M{} {}H{}v{tail}", 10.0 * k, 20.5 * k, 35.0 * k);
        let [short, long, none] = [5e-5 * k, 7e-5 * k, 0.0].map(|t| path(&d(t), &at(w), wrap));
        assert!(furthest(&short, &long) <= 1 && furthest(&short, &none) > 30, "{w}");
        assert!(furthest(&path(&d(1e-8), &at(w), wrap), &none) <= 1, "{w}");
    }
    // 同じ点かは、折れ線に置く点の写し（要素の座標も f32）で見る：置いた点が同じなら、閉じの短い線分の向きも残らない
    let d = |x: &str| {
        let at = "stroke-width=\".48\" stroke-linecap=\"square\" stroke-dasharray=\"480\"";
        path(
            &format!("M19.7 17.6L11.2 15L5.8 11.6L6.2 2.8L{x} 17.6z"),
            at,
            "transform=\"translate(5 5)scale(2.08333)\"",
        )
    };
    for x in ["19.70000048", "19.70000044", "19.6999999"] {
        assert!(furthest(&d(x), &d("19.7")) <= 1, "{x}");
    }
}

/// 全体がごく小さい部分パスでは、破線の境が角のすぐ手前か先でも、短い弦の向きを使う（短い線分も落とさない）。
#[test]
fn a_tiny_subpath_keeps_its_short_chords() {
    let at = |w: f64, dash: f64, off: f64| {
        format!(
            "stroke-width=\"{w}\" stroke-linecap=\"round\" stroke-dasharray=\"{dash} {}\" stroke-dashoffset=\"{off}\"",
            dash * 3.0
        )
    };
    // 1e-8 倍の中の長さ 1 の道と、同じ形を 1 倍で書いたもの（どちらも、太さ 12 の点のような絵）
    let tiny = path("M0 0h1z", &at(1.05e9, 1.0, -0.4375), "transform=\"translate(47.3566 40.5) scale(1.143e-8)\"");
    let big = path("M0 0h.001z", &at(12.0015, 0.001, -0.0004375), "transform=\"translate(47.3566 40.5)\"");
    assert!(furthest(&tiny, &big) <= 8);
    // `non-scaling-stroke` でも同じ（3e-5 画素の道と 1e-3 画素の道）
    let screen = |k: f64| {
        let at = format!("{} vector-effect=\"non-scaling-stroke\"", at(12.0, k, -0.4375 * k));
        path(&format!("M23.5 20.25h{}z", k / 2.0), &at, "transform=\"scale(2)\"")
    };
    assert!(furthest(&screen(3e-5), &screen(1e-3)) <= 8);
    // 残した短い線分の長さを 2 度数えない（数えると、斜めの辺から 2 本目が始まる）
    let square = |d: &str, w: f64, k: f64, wrap: &str| {
        let at = format!("stroke-width=\"{w}\" stroke-linecap=\"square\" stroke-dasharray=\"{k} {}\"", k * 3.0);
        path(&scaled(d, k), &at, wrap)
    };
    for d in ["M0 0h1v1z", "M0 0h1v1"] {
        let tiny = square(d, 1.05e9, 1.0, "transform=\"translate(47.3 40.5) scale(1.143e-8)\"");
        let big = square(d, 12.0015, 0.001, "transform=\"translate(47.3 40.5)\"");
        assert!(furthest(&tiny, &big) <= 8 && furthest(&tiny, "") > 200, "{d}");
    }
}

/// 短い線分を落とした折れ線は、はじめからない折れ線と同じ：始めの点のつなぎ目の滑らかさも、残した最初の区間で決める。
#[test]
fn a_dropped_line_leaves_no_trace() {
    let polys = |d: &str| {
        let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
        let (mut verbs, mut coords): (MVec<'_, u8>, MVec<'_, f64>) = (MVec::new(&b), MVec::new(&b));
        crate::values::path::path_data(d.as_bytes(), &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let (id, mut poly, mut out) = (Transform::IDENTITY, PolyBuf::new(&b), vec![]);
        let flat = super::super::Flat::Tol(0.1);
        super::super::subpaths(path, &id, flat, 0.0, &mut poly, Some(&id), &b, &mut |p, closed| {
            out.push((p.pts.len(), p.smooth.to_vec(), closed));
            Ok(())
        })
        .unwrap();
        out
    };
    let ring = "A20 20 0 0 1 40 80A20 20 0 0 1 40 40z";
    let plain = polys(&format!("M40 40{ring}M5 5H9"));
    assert!(plain[0].1[0] != 0 && plain[0].2 && plain.len() == 2);
    for s in ["v.00005", "h-.00005v.00005", "v.0000001"] {
        assert_eq!(polys(&format!("M40 40{s}{ring}M5 5H9{s}")), plain, "{s}");
    }
}

/// 短い線分を落とすと、前後の弦が残した点へ動く：見る箱の外から中へ入っても、水平から斜めへ変わっても、計画と描く段の
/// 手間は見積もりの内。
#[test]
fn the_moved_chords_are_counted() {
    let svg = |w: u32, h: u32, body: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" fill=\"none\" stroke=\"#000\" stroke-width=\"2\" stroke-linejoin=\"bevel\">{body}</svg>"
        )
    };
    // 破線の辺が見る箱の外から中へ（線分・曲線・細い線）
    for (d, at) in [
        ("M5 5h1M0 -2.999975V-50H400V-3.000025H0z", ""),
        ("M5 5h1M0 -2.999975V-50H400V-3.000025Q200 -3.000025 0 -3.000025z", ""),
        ("M5 5h1M0 -2.499975V-50H400V-2.500025H0z", "stroke-width=\".5\""),
        // 始め（線分・曲線・細い線）と途中と、閉じの始めの点
        ("M5 5h1M0 -2.999975V-3.000025H400V-50H0z", ""),
        ("M5 5h1M0 -2.999975V-3.000025Q200 -3.000025 400 -3.000025V-50H0z", ""),
        ("M5 5h1M0 -2.499975V-2.500025H400V-50H0z", "stroke-width=\".5\""),
        ("M5 5h1M9 -50L0 -2.999975V-3.000025H400V-50z", ""),
        ("M5 5h1M400 -3.000025V-50H0V-2.999975V-3.000025z", ""),
        // 変形のある細い線（閉じの始めの点・曲線の終わり・閉じの前）
        (
            "M5 -95h1M400 -102.500025V-150H0V-102.499975V-102.500025z",
            "stroke-width=\".5\" transform=\"translate(0 100)\"",
        ),
    ] {
        for dash in ["stroke-dasharray=\".25\"", "stroke-dasharray=\"1 1\" pathLength=\"4000\"", ""] {
            holds(&svg(400, 40, &format!("<path d=\"{d}\" {at} {dash}/>")), &format!("{d} {at} {dash}"));
        }
    }
    // 水平から斜めへ（縁の y が固定小数の丸めの境）
    let ring = "M0 10.001978125V11H4000V10.001928125H0z".repeat(200);
    let src = svg(4000, 40, &format!("<path d=\"{ring}\"/>"));
    holds(&src, "水平");
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    let t = d.build(&crate::Resources::NONE, &Never).unwrap();
    let est = t.estimate(&RenderOptions::DEFAULT, &Never).unwrap().render.work;
    let plan = t.plan(&RenderOptions::DEFAULT, &Never).unwrap();
    let all = crate::render::PixelRect { x: 0, y: 0, width: 4000, height: 40 };
    let real = plan.estimate_region(all, &Never).unwrap().work;
    assert!(est >= real, "{est} {real}");
    // f32 で同じ座標（描く画素では 20 画素ほど離れる）
    for dash in ["", "stroke-dasharray=\"1\""] {
        let body = format!(
            "<g transform=\"scale(16) translate(0 -16777216)\"><path stroke-width=\".5\" d=\"M1 16777217.35V16777219H11V16777216.6H1z\" {dash}/></g>"
        );
        holds(&svg(200, 80, &body), dash);
    }
}

/// `pathLength` の倍は倍率 1 の粗い測りで決まるので、拡大した曲線では、1 周で終わる並びのあとに短い破線が始まり、始めの角が
/// つながる。倍率 1 と、直線だけの形では、つながらない（Chrome 159 の出力から）。
#[test]
fn enlarged_curves_outrun_their_path_length() {
    // 角 (0, 0) の外側（miter の先）の画素
    let corner = |d: &str, s: f64, dash: &str| {
        let at = format!("pathLength=\"100\" stroke-dasharray=\"{dash}\" stroke-width=\"{}\"", 12.0 / s);
        let px = draw(&path(d, &at, &format!("transform=\"translate(30 70) scale({s})\"")));
        px[(74 * 120 + 25) * 4 + 3]
    };
    let (pie, square) = ("M0 0V-16A16 16 0 0 1 16 0z", "M0 0V-16H16V0z");
    for dash in ["100 0", "90 10", "50 50", "25 25", "10 10", "50 0"] {
        if dash != "50 0" {
            assert_eq!(corner(pie, 1.0, dash), 0, "{dash}");
        }
        assert_eq!(corner(pie, 3.0, dash), 255, "{dash}");
        assert_eq!(corner(square, 3.0, dash), 0, "{dash}");
    }
    // 比で増える破線の数も見積もる（倍率 1 では弦 1 本ずつの小さい円は、破線が 1 割増える。先に拡大した円では増えない）
    let est = |d: &str, w: f64, s: f64| {
        let at = format!("pathLength=\"20000\" stroke-dasharray=\"1 1\" stroke-width=\"{w}\"");
        let src = doc(&path(d, &at, &format!("transform=\"translate(60 50) scale({s})\"")));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::Resources::NONE, &Never).unwrap();
        t.estimate(&RenderOptions::DEFAULT, &Never).unwrap().plan.work as f64
    };
    let small = est("M0 -.4A.4 .4 0 1 1 0 .4A.4 .4 0 1 1 0 -.4z", 0.05, 64.0);
    let large = est("M0 -25.6A25.6 25.6 0 1 1 0 25.6A25.6 25.6 0 1 1 0 -25.6z", 3.2, 1.0);
    assert!(small > large * 1.08 && small < large * 1.2, "{small} {large}");
    let ring = "M0 -.4A.4 .4 0 1 1 0 .4A.4 .4 0 1 1 0 -.4z".repeat(20);
    for dash in ["1 1", "100 0", ".1 .1"] {
        for join in ["round", "miter"] {
            let at = format!(
                "pathLength=\"2000\" stroke-dasharray=\"{dash}\" stroke-width=\".1\" stroke-linejoin=\"{join}\" stroke-linecap=\"round\""
            );
            holds(&doc(&path(&ring, &at, "transform=\"translate(60 50) scale(60)\"")), dash);
        }
    }
}

/// 行って戻る線の始めの折り返し（180°）で、丸めの残りの 1 + cos θ で割った点を使わない：丸い継ぎ目が欠けず、線の外へ
/// 棘が出ない。
#[test]
fn a_reversal_never_divides_by_the_rounding() {
    for (x, y, dx, dy) in [(4.3f64, 11.2f64, 10.3f64, -3.6f64), (5.1, 15.7, 11.2, -0.5), (14.6, 7.6, -10.3, 3.6)] {
        let d = format!("M{x} {y}l{dx} {dy}l{} {}z", -dx, -dy);
        let at = "stroke-width=\"3\" stroke-linejoin=\"round\" stroke-dasharray=\"12 3\"";
        let px = draw(&path(&d, at, "transform=\"translate(40 40) scale(2.25)\""));
        let mut seen = 0;
        for (n, p) in px.chunks(4).enumerate() {
            let (u, v) = ((n % 120) as f64 + 0.5 - 40.0 - x * 2.25, (n / 120) as f64 + 0.5 - 40.0 - y * 2.25);
            let l = dx.hypot(dy);
            let along = ((u * dx + v * dy) / l).clamp(0.0, l * 2.25);
            if (u - along * dx / l).hypot(v - along * dy / l) > 1.5 * 2.25 + 0.75 {
                assert_eq!(p[3], 0, "{d} {u} {v}");
            }
            if u.hypot(v) < 1.5 * 2.25 - 0.75 {
                assert_eq!(p[3], 255, "{d} {u} {v}");
                seen += 1;
            }
        }
        assert!(seen > 15);
    }
}

/// 測りの倍率は、変形の列の長さの大きい方（傾きのある変形では、変形の最大の倍より小さい）。見積もりも同じ倍率で測る。
#[test]
fn the_measure_uses_the_longer_column() {
    // 下の辺のふくらみ q で、始めの角がつながり始める所（つながるのは、ずれ q/2 × 倍率 が 0.5 を超えるとき）
    for (wrap, open, joined) in [("skewX(55)", 0.56, 0.6), ("matrix(1 .6 .9 1 -20 -20)", 0.72, 0.8)] {
        let corner = |q: f64, dash: &str| {
            let d = format!("M20 20H60V50Q40 {} 20 50z", 50.0 + q);
            let body = path(&d, &format!("pathLength=\"100\" {dash}"), &format!("transform=\"{wrap}\""));
            holds(&doc(&body), &body);
            draw(&body)
        };
        let near = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        // つながった絵は、終わりにごく短い破線を足した並びと同じ
        let at = |q| corner(q, "stroke-dasharray=\"90 10\"");
        let whole = |q| corner(q, "stroke-dasharray=\"90 9.99 .01 0\"");
        assert!(near(&at(open), &at(open - 0.02)) < 40, "{wrap}");
        assert!(near(&at(joined), &at(joined + 0.02)) < 40, "{wrap}");
        assert!(near(&at(open), &at(joined)) > 200, "{wrap}");
        assert!(near(&at(joined), &whole(joined)) < 40, "{wrap}");
    }
}

/// 見積もりは、動かない弦と、続く閉じを数え足さない。
#[test]
fn closes_do_not_count_the_moved_chord_again() {
    let est = |body: &str| {
        let src = doc(body);
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::Resources::NONE, &Never).unwrap();
        let e = t.estimate(&RenderOptions::DEFAULT, &Never).unwrap();
        (e.plan.work + e.render.work, t.plan(&RenderOptions::DEFAULT, &Never).is_ok())
    };
    // 終わりの点が始めの点からわずかにずれ、閉じの線分を落とす形（1e8 の曲線は平坦化が長く、`z` ごとに数えると、数百個で
    // 見積もりの手間の上限に届く）。`z` 1 つの分は、道の長さに依らない
    for (d, at, most) in [
        ("M10 10H90V90H10V10.00001", "", 2_000),
        ("M10 50C150 -90 150 190 10 50.00001", "", 6_000),
        ("M10 50C1e8 -1e8 -1e8 1e8 10 50.00001", "", 16_000),
        ("M10 10H90V90H10V10.00001", "stroke-width=\".5\"", 100),
    ] {
        let of = |n: usize| est(&path(&format!("{d}{}", "z".repeat(n)), at, ""));
        let ((one, _), (many, drawn)) = (of(1), of(2_001));
        assert!(drawn && many - one <= 2_000 * most, "{d} {at} {one} {many} {}", (many - one) / 2_000);
    }
    // 始めの点にちょうど戻る形は、動く弦がない：わずかにずれて戻る形より、弦 1 つの分少ない
    for d in ["M10 50C150 -90 150 190 10 50", "M10 50C1e8 -1e8 -1e8 1e8 10 50"] {
        let ((exact, _), (off, _)) = (est(&path(&format!("{d}z"), "", "")), est(&path(&format!("{d}.00001z"), "", "")));
        assert!(off - exact > 1_000, "{d} {exact} {off}");
    }
}

/// 弦 1 本になるごく小さな角丸の矩形に周より長い破線を付けても、始めの辺がやせない：実線との違いは始めの角のまわりだけ
/// （端の向きは、角丸の弦の 45° でなく、曲線の接線）。
#[test]
fn a_whole_dash_on_tiny_corners_starts_along_the_edge() {
    for rx in [0.05, 0.3, 0.5] {
        for w in [4.0f64, 8.0, 16.0] {
            for (wrap, k) in [("", 1.0), ("transform=\"scale(.05)\"", 20.0)] {
                let body = |dash: &str| {
                    let [x, y, bw, bh, r, sw] = [30.0, 25.0, 60.0, 45.0, rx, w].map(|v| v * k);
                    format!(
                        "<g {wrap}><rect x=\"{x}\" y=\"{y}\" width=\"{bw}\" height=\"{bh}\" rx=\"{r}\" stroke-width=\"{sw}\" {dash}/></g>"
                    )
                };
                let (dashed, solid) = (body("stroke-dasharray=\"20000\""), body(""));
                holds(&doc(&dashed), &dashed);
                for (n, (a, b)) in draw(&dashed).chunks(4).zip(draw(&solid).chunks(4)).enumerate() {
                    let (x, y) = ((n % 120) as f64 + 0.5 - 30.0, (n / 120) as f64 + 0.5 - 25.0);
                    if x.abs().max(y.abs()) > w / 2.0 + 1.0 {
                        assert!(a[3].abs_diff(b[3]) <= 2, "{dashed} {x} {y} {a:?} {b:?}");
                    }
                }
            }
        }
    }
    // 角の外側は、弦で切れずに、太さの半分の円弧まで塗る
    let px = draw(
        "<rect x=\"45\" y=\"40\" width=\"60\" height=\"45\" rx=\".3\" stroke-width=\"40\" stroke-dasharray=\"1000\"/>",
    );
    for (n, p) in px.chunks(4).enumerate() {
        let (x, y) = ((n % 120) as f64 + 0.5 - 45.0, (n / 120) as f64 + 0.5 - 40.0);
        if x < 0.0 && y < 0.0 && x.hypot(y) < 18.8 {
            assert_eq!(p[3], 255, "{x} {y}");
        }
    }
    // 左右を反転した道の絵は、絵を反転したもの（始めの曲線がどちらに回っても、外側を円弧で回る）
    for join in ["miter", "bevel"] {
        let at = format!("stroke-width=\"20\" stroke-linejoin=\"{join}\" stroke-dasharray=\"1000\"");
        let [a, b] = ["M60 30a.05 .05 0 0 0 -.05 .05V70H30z", "M60 30a.05 .05 0 0 1 .05 .05V70H90z"]
            .map(|d| draw(&path(d, &at, "")));
        for (n, p) in a.chunks(4).enumerate() {
            let (x, y) = (n % 120, n / 120);
            assert!(p[3].abs_diff(b[(y * 120 + 119 - x) * 4 + 3]) <= 1, "{join} {x} {y}");
        }
        // 始めの点のまわりの、太さの半分の円弧（線の始めは左向き、続く辺は下向きなので、外側は左上）
        for (n, p) in a.chunks(4).enumerate() {
            let (x, y) = ((n % 120) as f64 + 0.5 - 60.0, (n / 120) as f64 + 0.5 - 30.0);
            if x < 0.0 && y < 0.0 && x.hypot(y) < 9.0 {
                assert_eq!(p[3], 255, "{join} {x} {y}");
            }
        }
    }
    // 終わりの小さな曲線も、弦でなく接線の向きで終わる（始めの点の左下が、終わりの線の角の外側）。線を描く座標系で作る
    // `non-scaling-stroke` でも同じ
    for (at, k) in [("stroke-width=\"16\"", 1.0), ("stroke-width=\"16\" vector-effect=\"non-scaling-stroke\"", 0.5)] {
        let d = "M60 50V10H110V50.3H60.3A.3 .3 0 0 1 60 50z";
        let d: String = if k == 1.0 { d.into() } else { "M120 100V20H220V100.6H120.6A.6 .6 0 0 1 120 100z".into() };
        let px = draw(&path(&d, &format!("{at} stroke-dasharray=\"1000\""), &format!("transform=\"scale({k})\"")));
        for (n, p) in px.chunks(4).enumerate() {
            let (x, y) = ((n % 120) as f64 + 0.5 - 60.0, (n / 120) as f64 + 0.5 - 50.0);
            if x < 0.0 && y > 0.0 && x.hypot(y) < 7.0 {
                assert_eq!(p[3], 255, "{at} {x} {y}");
            }
        }
    }
    // 制御点が弦からほとんど離れない曲線（弦の長さの √1e-5 倍まで）は、端の向きも弦の向き：始めの点の外側（左上）を塗らない
    for (d, bare) in [("C40 29.9 70 30 90 30", true), ("Q40 29.9 90 30", true), ("C40 29 70 30 90 30", false)] {
        let px = draw(&path(&format!("M40 30{d}V80H40z"), "stroke-width=\"16\" stroke-dasharray=\"1000\"", ""));
        assert_eq!(px[(26 * 120 + 37) * 4 + 3] == 0, bare, "{d}");
    }
    // 終わりの手前が平らな曲線でも、閉じの線分があれば、終わりは閉じの線分の向き
    for curve in ["Q35 20 30 70", "C34 30 32.03 50 30 70"] {
        let [a, b] = [curve, "L30 70"]
            .map(|c| draw(&path(&format!("M90 70V20H35{c}Z"), "stroke-width=\"12\" stroke-dasharray=\"1000\"", "")));
        assert!(a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 24), "{curve}");
    }
    // 両端の接線が弦から大きく離れる小さな曲線の多い道でも、見積もりと範囲の約束を守る
    for join in ["miter", "round", "bevel"] {
        let drops: String =
            (0..300).map(|i| format!("M{} {}q.2 -.2 .1 .3q-.3 .1 -.1 -.3z", 5 + i % 20 * 5, 5 + i / 20 * 6)).collect();
        let body = path(&drops, &format!("stroke-width=\"4\" stroke-linejoin=\"{join}\" stroke-dasharray=\"900\""), "");
        holds(&doc(&body), &body);
    }
}

/// `pathLength` の倍は、細い線と `non-scaling-stroke` でも同じ粗い測りで決まる（どちらも Chrome 159 の出力から）。粗い測りの
/// 手間も見積もりに入る。
#[test]
fn thin_and_non_scaling_lines_share_the_coarse_measure() {
    let pie = "M0 0V-16A16 16 0 0 1 16 0z";
    for (at, s) in [("vector-effect=\"non-scaling-stroke\" stroke-width=\"12\"", 3.0), ("stroke-width=\".2\"", 3.0)] {
        // 拡大した曲線では、並び 1 周と、次の短い破線の始めが見える
        let of = |s: f64, dash: &str| {
            draw(&path(
                pie,
                &format!("pathLength=\"100\" {at} stroke-dasharray=\"{dash}\""),
                &format!("transform=\"translate(30 70) scale({s})\""),
            ))
        };
        let count = |px: &[u8]| px.chunks(4).filter(|p| p[3] > 0).count();
        assert!(count(&of(s, "0 100 .4 0")) > 0, "{at}");
        assert_eq!(count(&of(1.0, "0 100 .4 0")), 0, "{at}");
    }
    let blobs: String = (0..200).map(|i| format!("M{} 0C1e4 1e4 -1e4 1e4 {i} .5A9 4 30 1 1 {i} 0z", i % 9)).collect();
    for at in ["stroke-width=\".1\"", "stroke-width=\"2\" vector-effect=\"non-scaling-stroke\"", "stroke-width=\"1\""] {
        let body = path(
            &blobs,
            &format!("{at} pathLength=\"3\" stroke-dasharray=\"2 1\""),
            "transform=\"translate(60 50) scale(7)\"",
        );
        holds(&doc(&body), &body[..80]);
    }
    // 縮小した大きな曲線：倍率 1 の測りは、描く平坦化より細かく分ける
    let big = "M0 0C1e6 1e6 -1e6 1e6 0 1".repeat(400);
    for at in ["stroke-width=\"3000\"", "stroke-width=\"300\""] {
        let body = path(&big, &format!("{at} pathLength=\"3\" stroke-dasharray=\"2 1\""), "transform=\"scale(.001)\"");
        holds(&doc(&body), &body[..80]);
    }
    // 粗い測りの手間は、実際に払う分がそのまま見積もりに足される（ほかの所のゆとりに隠れないよう、`pathLength` の有無で比べる）
    let work = |at: &str| {
        let src = doc(&path(
            &big,
            &format!("stroke-width=\"3000\" stroke-dasharray=\"1e9\" {at}"),
            "transform=\"scale(.001)\"",
        ));
        let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
        let t = d.build(&crate::Resources::NONE, &Never).unwrap();
        t.estimate(&RenderOptions::DEFAULT, &Never).unwrap().plan.work
    };
    let (with, without) = (work("pathLength=\"3\""), work(""));
    assert!(with > without + 400 * 96 * 16 * crate::cost::OP_STEP, "{with} {without}");
}

/// `pathLength` のある破線で、位相が並びの境にちょうど当たるとき（75 = 25 ＋ 25 ＋ 25）、倍の丸めで残るごく短い線が端の点に
/// ならない：倍率と道の長さがどれでも、始めの点のまわりに何も描かない。境が長さ 0 の線（`0 10` の 30 など）なら、いつも点を描く。
#[test]
fn a_phase_on_a_boundary_leaves_no_dot() {
    for (dash, offset, len, want) in [
        ("25 25", 75.0, 100.0, 0),
        ("10 10", 90.0, 100.0, 0),
        (".1 .1", 0.5, 1.0, 0),
        ("20 5", 95.0, 100.0, 0),
        ("0 10", 30.0, 100.0, 255),
        ("0 25", 75.0, 100.0, 255),
        ("0 .1", 0.7, 1.0, 255),
        ("5 0 0 5", 35.0, 100.0, 255),
    ] {
        for k in 0..60 {
            let (r, s) = (15.0 + f64::from(k) * 0.137, [1.0, 1.7, 0.31][k as usize % 3]);
            let d = format!("M{} 0A{0} {0} 0 0 1 0 {0}L0 {}", r / s, -r * 1.3 / s);
            let at = format!(
                "pathLength=\"{len}\" stroke-dasharray=\"{dash}\" stroke-dashoffset=\"{offset}\" stroke-linecap=\"square\" stroke-width=\"{}\"",
                6.0 / s
            );
            let body = path(&d, &at, &format!("transform=\"translate(60 50) scale({s})\""));
            // 始めの点から外（隙間の側の逆）へ 2 画素の所
            let px = draw(&body);
            let (x, y) = ((60.0 + r + 1.0) as usize, 48);
            assert_eq!(px[(y * 120 + x) * 4 + 3], want, "{body}");
        }
    }
    // `pathLength` のない破線は寄せない：.5 − .2 × 2 は .1 にわずかに届かず、始めの点に端の点が出る（Chrome 159 と同じ）
    let at = "stroke-dasharray=\".1 .1\" stroke-dashoffset=\".5\" stroke-linecap=\"square\" stroke-width=\".1\"";
    let px = draw(&path("M0 0H1", at, "transform=\"translate(20 50) scale(80)\""));
    assert_eq!(px[(50 * 120 + 18) * 4 + 3], 255);
}

/// 長方形の見分け：何も描かない命令だけが残る道は「残りのある長方形」、別の図形が続く道は長方形とみない（Chrome 159 は、前者の
/// 2 本以上の破線でだけ始めの角をつながない。いまはどれもつなぐ＝既知の差。ADR-262）。
#[test]
fn what_follows_a_closed_rectangle() {
    let kind = |d: &str| {
        let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
        let (mut verbs, mut coords): (MVec<'_, u8>, MVec<'_, f64>) = (MVec::new(&b), MVec::new(&b));
        crate::values::path::path_data(d.as_bytes(), &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
        lone_rect(PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() }, &Transform::IDENTITY, &b).unwrap()
    };
    for rect in ["M14 14H44V46H14", "M14 14L44 14L44 46L14 46", "M14 14H44V46H14V14"] {
        for tail in ["z", "zz", "zm0 0z", "zh0z"] {
            assert_eq!(kind(&format!("{rect}{tail}")), LoneRect::Only, "{rect}{tail}");
        }
        for tail in ["zM5 5", "zm0 0", "zh0", "zL14 14", "ZM5 5M6 6"] {
            assert_eq!(kind(&format!("{rect}{tail}")), LoneRect::Trailed, "{rect}{tail}");
        }
        for tail in ["zM36 36H56V56H36z", "zM50 50L60 60L50 60z", "zM50 50h.5", "zm36 0h9v9h-9z", "z M5 5H9V9", ""] {
            assert_eq!(kind(&format!("{rect}{tail}")), LoneRect::No, "{rect}{tail}");
        }
    }
    // 始めの角は、どの残りでもつなぐ（ふつうの `z` と同じ絵。続く図形は離れた所に描く）
    let at = "stroke-width=\"12\" stroke-dasharray=\"60 7\"";
    let plain = path("M14 14H44V46H14z", at, "");
    for tail in ["zM5 5", "zm0 0", "zh0", "zL14 14"] {
        assert_eq!(furthest(&path(&format!("M14 14H44V46H14{tail}"), at, ""), &plain), 0, "{tail}");
    }
    let two = path("M14 14H44V46H14zM70 14H100V46H70z", at, "");
    let apart = format!("{plain}{}", path("M70 14H100V46H70z", at, ""));
    assert_eq!(furthest(&two, &apart), 0);
}

/// 線が描かれていくアニメーションと円グラフの書き方では、倍率と大きさがどれでも、余分な端の点が出ない（Chrome 159 と同じ）。
#[test]
fn the_usual_line_drawing_and_pie_dashes() {
    for k in 0..60 {
        let (r, s) = (15.0 + f64::from(k) * 0.137, [1.0, 1.7, 0.31][k as usize % 3]);
        let to = format!("transform=\"translate(60 50) scale({s})\"");
        let (r, w) = (r / s, 6.0 / s);
        let open = format!("M{r} 0A{r} {r} 0 0 1 0 {r}L0 {}", -r * 1.3);
        let round = format!("M{r} 0A{r} {r} 0 1 1 {} 0A{r} {r} 0 1 1 {r} 0z", -r);
        for cap in ["butt", "round", "square"] {
            let at = |dash: &str| format!("stroke-width=\"{w}\" stroke-linecap=\"{cap}\" {dash}");
            // 始まりの 1 コマ：線はまだ何も見えない
            for d in [&open, &round] {
                for dash in [
                    "pathLength=\"1\" stroke-dasharray=\"1\" stroke-dashoffset=\"1\"",
                    "pathLength=\"1\" stroke-dasharray=\"1\" stroke-dashoffset=\"-1\"",
                    "stroke-dasharray=\"1000\" stroke-dashoffset=\"1000\"",
                ] {
                    let px = draw(&path(d, &at(dash), &to));
                    assert!(px.iter().all(|&v| v == 0), "{dash} {cap} {r} {s} {d}");
                }
            }
            // 円グラフ：12 時から 3 時までの 1/4 だけ（端の形の分の 3 画素と、縁の 1 画素を除いて、外には何も描かない）
            let pie = "pathLength=\"100\" stroke-dasharray=\"25 75\" stroke-dashoffset=\"25\"";
            let px = draw(&path(&round, &at(pie), &to));
            for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
                assert!(p[3] == 0 || (i % 120 >= 56 && i / 120 <= 53), "{cap} {r} {s} {} {}", i % 120, i / 120);
            }
            let mid = r * s * std::f64::consts::FRAC_1_SQRT_2;
            let (x, y) = ((60.0 + mid) as usize, (50.0 - mid) as usize);
            assert_eq!(px[(y * 120 + x) * 4 + 3], 255, "{cap} {r} {s}");
        }
    }
}
