//! feConvolveMatrix の式の試験（M4 の単位 E2b。ADR-213）：形（order・target）・核の表（divisor・量子化・あふれうる値）・
//! 1 画素の式（8 ビットの入りと、丸めない決まった色の入り）・端のモード・読む箱と届く箱（総当たり）・手間の式。

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    reason = "試験"
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

const KA: &str = "0.3 -0.2 0.5 0.1 0.9 -0.4 0.2 0.6 -0.1";

/// feConvolveMatrix 1 つの filter を持つ木。
fn tree(attrs: &str) -> Tree {
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><filter id=\"f\"><feConvolveMatrix {attrs}/></filter>\
         <rect width=\"4\" height=\"4\" filter=\"url(#f)\"/></svg>"
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap()
}

/// 木のプリミティブ 0 の形。
fn shape_of(attrs: &str) -> Option<[u32; 4]> {
    let t = tree(attrs);
    let p = t.prims.as_slice()[0];
    assert_eq!(p.kind, P_CONVOLVE);
    let s = p.nums[0] as usize;
    shape(&p, &t.prim_nums.as_slice()[s..s + p.nums[1] as usize])
}

/// 木のプリミティブ 0 の核の表（作れなければ None）。払った手間も返す（計画と同じく、表の容量を前もって取った形で。
/// どの核でも [`build_work`] の内）。
fn table_of(attrs: &str) -> (Option<Vec<f32>>, u64) {
    let t = tree(attrs);
    let [ox, oy, ..] = shape_of(attrs).unwrap();
    let n = (ox * oy) as usize;
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = MVec::with_capacity(&b, 1 + CONV_HEAD + n).unwrap();
    // 表の頭に前の核がある形（断っても前の分を汚さない）
    out.push(7.0f32).unwrap();
    let before = b.work();
    let ok = build(&t, 0, n, &mut out, &b).unwrap();
    let spent = b.work() - before;
    assert!(spent <= build_work(n as u64), "{attrs}：{spent} > {}", build_work(n as u64));
    let v = out.as_slice().to_vec();
    assert_eq!(v[0], 7.0);
    if ok {
        assert_eq!(v.len(), 1 + CONV_HEAD + n);
    } else {
        assert_eq!(v.len(), 1, "断った核は表に足さない");
    }
    (ok.then(|| v[1..].to_vec()), spent)
}

/// 数の文字列を、読む段と同じ Chrome の f32 の積み方で読む（正しく丸めた f32 と 1 ulp 違う値がある：`0.9` など）。
fn float(v: &str) -> f32 {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let span = crate::xml::lex::Span::new(0, v.len());
    crate::values::svgnum::number_f32(v.as_bytes(), span, &b).unwrap().unwrap() as f32
}

fn floats(s: &str) -> Vec<f32> {
    s.split(' ').map(float).collect()
}

fn km(k: &str) -> String {
    format!("kernelMatrix=\"{k}\"")
}

/// order：読めない・1 未満は 3 × 3。f32 で読んで 0 の向きに切り捨てる。面積 256 超・核の数が違う形は透明。target：書かなければ
/// ⌊order/2⌋、読めなければ 0、範囲の外は透明。
#[test]
fn shapes_follow_the_order_and_target_rules() {
    let k = |n: usize| km(&vec!["1"; n].join(" "));
    assert_eq!(shape_of(&km(KA)), Some([3, 3, 1, 1]));
    assert_eq!(shape_of(&format!("order=\"3\" {}", km(KA))), Some([3, 3, 1, 1]));
    assert_eq!(shape_of(&format!("order=\"3 2\" {}", k(6))), Some([3, 2, 1, 1]));
    assert_eq!(shape_of(&format!("order=\"5 1\" {}", k(5))), Some([5, 1, 2, 0]));
    assert_eq!(shape_of(&format!("order=\"1 4\" {}", k(4))), Some([1, 4, 0, 2]));
    assert_eq!(shape_of(&format!("order=\"1\" {}", k(1))), Some([1, 1, 0, 0]));
    // 読めない・1 未満は 3 × 3
    for o in ["abc", "0", "-3", "3 0", "0 3", "0.9", "3 3 3", "", "1e39", "3,", "2 abc"] {
        assert_eq!(shape_of(&format!("order=\"{o}\" {}", km(KA))), Some([3, 3, 1, 1]), "{o:?}");
        assert_eq!(shape_of(&format!("order=\"{o}\" {}", k(4))), None, "{o:?}");
    }
    // f32 で読んで切り捨てる
    assert_eq!(shape_of(&format!("order=\"3.9\" {}", km(KA))), Some([3, 3, 1, 1]));
    assert_eq!(shape_of(&format!("order=\"2.9 3.1\" {}", k(6))), Some([2, 3, 1, 1]));
    assert_eq!(shape_of(&format!("order=\"2.9999999 3\" {}", km(KA))), Some([3, 3, 1, 1]));
    assert_eq!(shape_of(&format!("order=\"2.99999 3\" {}", k(6))), Some([2, 3, 1, 1]));
    assert_eq!(shape_of(&format!("order=\"0.99999999 3\" {}", k(3))), Some([1, 3, 0, 1]));
    assert_eq!(shape_of(&format!("order=\"16.9999999 1\" {}", k(17))), Some([17, 1, 8, 0]));
    // 面積の上限
    assert_eq!(shape_of(&format!("order=\"16\" {}", k(256))), Some([16, 16, 8, 8]));
    assert_eq!(shape_of(&format!("order=\"256 1\" {}", k(256))), Some([256, 1, 128, 0]));
    assert_eq!(shape_of(&format!("order=\"1 256\" {}", k(256))), Some([1, 256, 0, 128]));
    assert_eq!(shape_of(&format!("order=\"17\" {}", k(289))), None);
    assert_eq!(shape_of(&format!("order=\"257 1\" {}", k(257))), None);
    assert_eq!(shape_of(&format!("order=\"4294967299\" {}", km(KA))), None);
    // 核の数
    assert_eq!(shape_of("order=\"3\""), None);
    assert_eq!(shape_of(&k(8)), None);
    assert_eq!(shape_of(&k(10)), None);
    assert_eq!(shape_of("kernelMatrix=\"\""), None);
    assert_eq!(shape_of("kernelMatrix=\"1 2 3 4 abc 6 7 8 9\""), None);
    assert_eq!(shape_of("kernelMatrix=\"1 2 3 4 1e39 6 7 8 9\""), None);
    assert_eq!(shape_of("kernelMatrix=\"1,2,3 , 4,5,6,7,8,9\""), Some([3, 3, 1, 1]));
    // target
    assert_eq!(shape_of(&format!("targetX=\"0\" targetY=\"2\" {}", km(KA))), Some([3, 3, 0, 2]));
    assert_eq!(shape_of(&format!("targetX=\"2\" {}", km(KA))), Some([3, 3, 2, 1]));
    assert_eq!(shape_of(&format!("targetX=\"3\" {}", km(KA))), None);
    assert_eq!(shape_of(&format!("targetY=\"-1\" {}", km(KA))), None);
    assert_eq!(shape_of(&format!("order=\"3 2\" targetY=\"2\" {}", k(6))), None);
    for bad in ["abc", "1.5", "", "2 2", "2.0", "2e0"] {
        assert_eq!(shape_of(&format!("targetX=\"{bad}\" {}", km(KA))), Some([3, 3, 0, 1]), "{bad:?}");
        assert_eq!(shape_of(&format!("targetY=\"{bad}\" {}", km(KA))), Some([3, 3, 1, 0]), "{bad:?}");
    }
    assert_eq!(shape_of(&format!("targetX=\" 2 \" {}", km(KA))), Some([3, 3, 2, 1]));
    assert_eq!(shape_of(&format!("targetX=\"+2\" {}", km(KA))), Some([3, 3, 2, 1]));
}

/// 核の表：gain（1/divisor。書かない・0 は文書の順の f32 の和、和が 0 なら 1、読めなければ 1）・bias・走査の順（文書の順の逆）
/// の核。面積 28 未満は値そのまま。
#[test]
fn tables_hold_the_gain_the_bias_and_the_reversed_kernel() {
    let k = floats(KA);
    let sum = k.iter().fold(0.0f32, |a, v| a + v);
    let rev: Vec<f32> = k.iter().rev().copied().collect();
    let (t, _) = table_of(&km(KA));
    let t = t.unwrap();
    assert_eq!(t[0], 1.0 / sum);
    assert_eq!(t[1], 0.0);
    assert_eq!(&t[2..], &rev[..]);
    for (attrs, gain, bias) in [
        ("divisor=\"2\"", 0.5f32, 0.0f32),
        ("divisor=\"-4\"", -0.25, 0.0),
        ("divisor=\"0.3\"", 1.0 / float("0.3"), 0.0),
        ("divisor=\"0\"", 1.0 / sum, 0.0),
        ("divisor=\"-0\"", 1.0 / sum, 0.0),
        ("divisor=\"abc\"", 1.0, 0.0),
        ("divisor=\"1e39\"", 1.0, 0.0),
        ("divisor=\"2 3\"", 1.0, 0.0),
        ("bias=\"0.25\"", 1.0 / sum, 0.25),
        ("bias=\"-0.2\" divisor=\"2\"", 0.5, float("-0.2")),
        ("bias=\"abc\"", 1.0 / sum, 0.0),
        ("bias=\"1e39\"", 1.0 / sum, 0.0),
    ] {
        let (t, _) = table_of(&format!("{attrs} {}", km(KA)));
        let t = t.unwrap();
        assert_eq!((t[0], t[1]), (gain, bias), "{attrs}");
        assert_eq!(&t[2..], &rev[..], "{attrs}");
    }
    // 和が 0 の核：既定の divisor は 1
    let (t, _) = table_of(&km("1 -1 0 0 0 0 0 1 -1"));
    assert_eq!(t.unwrap()[0], 1.0);
    // 既定の divisor は f32 の和（文書の順）：0.1 を 10 個足した f32 の和は 1 でない
    let tenth = ["0.1"; 10].join(" ");
    let (t, _) = table_of(&format!("order=\"10 1\" {}", km(&tenth)));
    let s = (0..10).fold(0.0f32, |a, _| a + float("0.1"));
    assert_ne!(s, 1.0);
    assert_eq!(t.unwrap()[0], 1.0 / s);
    // 面積 27 は量子化しない
    let vals: Vec<String> = (0..27).map(|i| format!("{}", f64::from((i * 7) % 13) * 0.37 - 1.1)).collect();
    let (t, _) = table_of(&format!("order=\"27 1\" {}", km(&vals.join(" "))));
    let want: Vec<f32> = vals.iter().rev().map(|v| float(v)).collect();
    assert_eq!(&t.unwrap()[2..], &want[..]);
}

/// 面積 28 以上の核は、最小〜最大の間を 8 ビットに量子化して戻す（どの演算も f32 に 1 度ずつ丸める）。平らな核は最小の値。
#[test]
fn large_kernels_are_quantized_to_eight_bits() {
    for (order, n) in [("7 4", 28usize), ("28 1", 28), ("6", 36), ("16", 256)] {
        let vals: Vec<String> =
            (0..n).map(|i| format!("{}", f64::from(((i * 37) % 101) as u32) * 0.031 - 1.3)).collect();
        let k: Vec<f32> = vals.iter().map(|v| float(v)).collect();
        let (lo, hi) = k.iter().fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
        let span = hi - lo;
        let unit = 1.0f32 / 255.0;
        let want: Vec<f32> = k
            .iter()
            .rev()
            .map(|&v| {
                let scaled: f32 = (v - lo) * 255.0;
                let t: f32 = (scaled / span + 0.5).floor();
                let back: f32 = t * unit;
                back * span + lo
            })
            .collect();
        let (t, _) = table_of(&format!("order=\"{order}\" {}", km(&vals.join(" "))));
        let t = t.unwrap();
        assert_eq!(&t[2..], &want[..], "{order}");
        // 値は 256 段の内で、元の値から段の半分より離れない
        for (q, v) in t[2..].iter().zip(k.iter().rev()) {
            assert!((q - v).abs() <= span / 255.0 * 0.5 + span * 1e-6, "{order} {q} {v}");
        }
        // gain は量子化の前の和から
        let sum = k.iter().fold(0.0f32, |a, v| a + v);
        assert_eq!(t[0], 1.0 / sum, "{order}");
    }
    // 平らな核（幅 0）：どれも最小の値
    let (t, _) = table_of(&format!("order=\"7 4\" {}", km(&vec!["0.3"; 28].join(" "))));
    assert!(t.unwrap()[2..].iter().all(|&v| v == float("0.3")));
    let (t, _) = table_of(&format!("order=\"6 5\" bias=\"0.3\" {}", km(&vec!["0"; 30].join(" "))));
    let t = t.unwrap();
    assert_eq!((t[0], t[1]), (1.0, float("0.3")));
    assert!(t[2..].iter().all(|&v| v == 0.0));
}

/// あふれうる大きさの値は核を作らない（透明に描く。ADR-213 (4)）：核の絶対値の和・量子化した核の絶対値の和 × |gain|・|bias| が
/// 2¹¹⁸ を超える、divisor が非正規数。境の内は作る。作った表の値はどれも有限。
#[test]
fn overflowing_values_build_no_table() {
    let one = |v: &str| km(&format!("0 0 0 0 {v} 0 0 0 0"));
    for attrs in [
        km(&["3e38"; 9].join(" ")),
        one("3e38"),
        one("-3e38"),
        one("3.4e35"),
        format!("divisor=\"1\" {}", one("1e36")),
        km("3e38 -3e38 3e38 -3e38 3e38 -3e38 3e38 -3e38 0"),
        format!("divisor=\"1e-45\" {}", one("1")),
        format!("divisor=\"1e-39\" {}", one("1")),
        format!("divisor=\"-1e-40\" {}", one("1")),
        format!("bias=\"3e38\" {}", one("1")),
        format!("bias=\"-3e38\" {}", one("1")),
        format!("bias=\"3.4e35\" {}", one("1")),
        // 核は 2¹¹⁸ の内でも、gain との積が超える
        format!("divisor=\"1e-20\" {}", one("1e20")),
        format!("divisor=\"1e-37\" {}", one("1")),
        format!("order=\"7 4\" {}", km(&["3e38", "-3e38"].repeat(14).join(" "))),
        format!("order=\"7 4\" divisor=\"1e-35\" {}", km(&vec!["1"; 28].join(" "))),
    ] {
        assert_eq!(table_of(&attrs).0, None, "{attrs}");
    }
    for attrs in [
        one("1e29"),
        one("1e31"),
        one("-3.3e35"),
        format!("divisor=\"1\" {}", one("1e35")),
        format!("divisor=\"1.2e-38\" {}", one("1e-10")),
        format!("divisor=\"1e-30\" {}", one("1")),
        format!("divisor=\"-1e-35\" {}", one("1")),
        format!("bias=\"1e31\" {}", one("1")),
        format!("bias=\"-3.3e35\" {}", one("1")),
        format!("divisor=\"1e-10\" {}", one("1e20")),
        format!("order=\"7 4\" divisor=\"1e-30\" {}", km(&vec!["1e3"; 28].join(" "))),
    ] {
        let t = table_of(&attrs).0.unwrap_or_else(|| panic!("{attrs}"));
        assert!(t.iter().all(|v| v.is_finite()), "{attrs}");
    }
}

/// 核を作る手間は [`build_work`] の内（[`table_of`] がどの核でも確かめる）で、面積とともに増える。
#[test]
fn building_a_table_fits_its_estimate() {
    for (order, n) in [("1", 1u64), ("3", 9), ("7 4", 28), ("16", 256)] {
        let k = vec!["0.5"; n as usize].join(" ");
        let (t, spent) = table_of(&format!("order=\"{order}\" {}", km(&k)));
        assert!(t.is_some());
        assert!(spent <= build_work(n), "{order}：{spent} > {}", build_work(n));
        assert!(spent >= n, "{order}");
    }
    assert!(build_work(256) > build_work(9));
    assert!(build_work(256) < crate::budget::CANCEL_INTERVAL);
    // 断る核も同じ上限の内
    let (t, spent) = table_of(&km(&["3e38"; 9].join(" ")));
    assert!(t.is_none() && spent <= build_work(9));
}

/// 端のモード：duplicate は寄せる、wrap は折り返す、none（とほかの値）はそのまま。空の範囲はそのまま。
#[test]
fn edges_clamp_wrap_or_pass() {
    for v in -20..30 {
        let d = edge(v, 3, 9, EDGE_DUPLICATE);
        assert_eq!(d, v.clamp(3, 8), "{v}");
        let w = edge(v, 3, 9, EDGE_WRAP);
        assert!((3..9).contains(&w) && (w - v).rem_euclid(6) == 0, "{v} {w}");
        assert_eq!(edge(v, 3, 9, 2), v);
        assert_eq!(edge(v, 3, 9, 77), v);
        // 1 画素の範囲
        assert_eq!(edge(v, 5, 6, EDGE_DUPLICATE), 5);
        assert_eq!(edge(v, 5, 6, EDGE_WRAP), 5);
        // 空の範囲
        for mode in [EDGE_DUPLICATE, EDGE_WRAP, 2] {
            assert_eq!(edge(v, 4, 4, mode), v);
            assert_eq!(edge(v, 9, 3, mode), v);
        }
    }
    assert_eq!(edge(i64::MAX, 0, 10, EDGE_DUPLICATE), 9);
    assert_eq!(edge(i64::MIN, 0, 10, EDGE_DUPLICATE), 0);
    assert!((0..10).contains(&edge(i64::MAX, 0, 10, EDGE_WRAP)));
    assert!((0..10).contains(&edge(i64::MIN, 0, 10, EDGE_WRAP)));
}

/// 核 1 つ分の表（gain・bias・走査の順の核）。
fn table(gain: f32, bias: f32, taps: &[f32]) -> Vec<f32> {
    let mut v = vec![gain, bias];
    v.extend_from_slice(taps);
    v
}

/// 1 画素：恒等の核は入りをそのまま返す（8 ビットの値はどれも f32 を通って戻る）。preserveAlpha は α を中心のまま保つ。
#[test]
fn identity_kernels_return_the_input() {
    let id = table(1.0, 0.0, &[1.0]);
    for a in 0..=255u8 {
        for c in [0, 1, a / 3, a / 2, a.saturating_sub(1), a] {
            // 乗算済み：色は α の内
            let c = c.min(a);
            let p = [c, a.min(c.saturating_add(7)), c / 2, a];
            assert_eq!(pixel(&id, 1, false, p, |_, _| p), p, "{p:?}");
            // preserveAlpha：乗算を外して掛け直す（±1 の内）。α はそのまま
            let k = pixel(&id, 1, true, p, |_, _| p);
            assert_eq!(k[3], a);
            for ch in 0..3 {
                assert!(k[ch].abs_diff(p[ch]) <= 1 && k[ch] <= a, "{p:?} {k:?}");
            }
        }
    }
    // 走査の順：核の i 番目は窓の (i mod orderX, i div orderX) に当たる
    let at = |j: usize, i: usize| [(10 + j * 20 + i * 60) as u8, 0, 0, 255];
    for (n, want) in [(0usize, (0usize, 0usize)), (1, (1, 0)), (2, (2, 0)), (3, (0, 1)), (4, (1, 1)), (5, (2, 1))] {
        let mut taps = [0.0f32; 6];
        taps[n] = 1.0;
        assert_eq!(pixel(&table(1.0, 0.0, &taps), 3, false, [0; 4], at), at(want.0, want.1), "{n}");
    }
}

/// 1 画素：gain と bias、0〜1（色は 0〜α）への切り、偶数への丸め、preserveAlpha の透明な入りと中心。
#[test]
fn pixels_scale_clamp_and_round() {
    let p = [100u8, 100, 100, 128];
    // 大きな gain：α は 1 に、色は α（1）に切る
    assert_eq!(pixel(&table(4.0, 0.0, &[1.0]), 1, false, p, |_, _| p), [255; 4]);
    // 負の結果は 0
    assert_eq!(pixel(&table(-1.0, 0.0, &[1.0]), 1, false, p, |_, _| p), [0; 4]);
    // bias だけ：0.5 は 127.5 → 偶数の 128。色は α の内
    assert_eq!(pixel(&table(1.0, 0.5, &[0.0]), 1, false, p, |_, _| p), [128; 4]);
    assert_eq!(pixel(&table(1.0, 0.25, &[0.0]), 1, false, p, |_, _| p), [64; 4]);
    assert_eq!(pixel(&table(1.0, -0.5, &[0.0]), 1, false, p, |_, _| p), [0; 4]);
    // 色は α に切る：α が減って色が残る窓
    let two = |j: usize, _: usize| if j == 0 { [200u8, 200, 200, 200] } else { [0, 0, 0, 100] };
    assert_eq!(pixel(&table(1.0, 0.0, &[1.0, -1.0]), 2, false, [0; 4], two), [100; 4]);
    // gain は和に掛ける：2 つを足して半分
    let mix = |j: usize, _: usize| if j == 0 { [200u8, 100, 0, 255] } else { [100, 200, 50, 255] };
    assert_eq!(pixel(&table(0.5, 0.0, &[1.0, 1.0]), 2, false, [0; 4], mix), [150, 150, 25, 255]);
    // preserveAlpha：透明な入りは色を持たない。結果は 0〜1 に切って中心の α を掛ける
    let half = [255u8, 0, 51, 255];
    let keep = pixel(&table(1.0, 0.0, &[1.0, 1.0]), 2, true, [9, 9, 9, 128], |j, _| if j == 0 { half } else { [0; 4] });
    assert_eq!(keep, [128, 0, 26, 128]);
    assert_eq!(pixel(&table(3.0, 0.0, &[1.0]), 1, true, [0, 0, 0, 51], |_, _| half), [51, 0, 31, 51]);
    assert_eq!(pixel(&table(1.0, 1.0, &[1.0]), 1, true, [0; 4], |_, _| half), [0; 4]);
    assert_eq!(pixel(&table(1.0, 1.0, &[0.0]), 1, true, [0, 0, 0, 77], |_, _| [0; 4]), [77; 4]);
    // 短い表（頭がない）でも落ちない
    assert_eq!(pixel(&[], 1, false, p, |_, _| p), [0; 4]);
    assert_eq!(pixel(&[2.0], 3, true, p, |_, _| p), [0, 0, 0, 128]);
}

/// 乗算済み 8 ビットの画素を、読む段と同じ式で f32 に。
fn wide(p: [u8; 4]) -> Px {
    p.map(|v| f32::from(v) * INV255)
}

/// 丸めない入りの 1 画素（[`pixel_wide`]）は、入りが 8 ビットの値そのものなら 8 ビットの入りの 1 画素（[`pixel`]）とビットまで
/// 同じ（同じ足し方。preserveAlpha の α は中心の α を丸め直しても元の値）。
#[test]
fn wide_pixels_agree_with_eight_bit_pixels_on_eight_bit_inputs() {
    let mut r = Rng(0x5eed_c0de_1234_5678);
    for a in 0..=255u8 {
        assert_eq!(to8(f32::from(a) * INV255), a);
    }
    for round in 0..4000 {
        let (ox, oy) = (1 + r.below(4) as usize, 1 + r.below(4) as usize);
        let taps: Vec<f32> = (0..ox * oy).map(|_| (r.below(4001) - 2000) as f32 / 1000.0).collect();
        let gain = [1.0, 0.5, 1.0 / 3.0, -1.0, 2.5][r.below(5) as usize];
        let bias = [0.0, 0.0, 0.1, -0.05, 0.5][r.below(5) as usize];
        let k = table(gain, bias, &taps);
        let px: Vec<[u8; 4]> = (0..ox * oy + 1)
            .map(|_| {
                let a = [0, 1, 26, 128, 254, 255, r.below(256) as u8][r.below(7) as usize];
                let c = |r: &mut Rng| (r.below(u64::from(a) + 1)) as u8;
                [c(&mut r), c(&mut r), c(&mut r), a]
            })
            .collect();
        let center = px[ox * oy];
        for keep in [false, true] {
            let narrow = pixel(&k, ox, keep, center, |j, i| px[i * ox + j]);
            let full = pixel_wide(&k, ox, keep, wide(center), |j, i| wide(px[i * ox + j]));
            assert_eq!(narrow, full, "{round} keep {keep} {k:?} {px:?}");
        }
    }
}

/// 丸めない入りの 1 画素：決まった色（`#101820`・不透明度 0.1：乗算済み f32 の `f32(f32(色/255)·f32(0.1))`）に 3 × 3 の 1 の核を
/// 当てると、Chrome 158 と同じ (14, 22, 29, 230)。8 ビットに置いた入り (2, 2, 3, 26) からは (18, 18, 27, 234)。bias・
/// preserveAlpha・透明な入り（決まった色の箱の外）・切り。
#[test]
fn wide_pixels_keep_the_precision_of_a_flat_color() {
    let c: Px = [16.0f32 / 255.0 * 0.1, 24.0f32 / 255.0 * 0.1, 32.0f32 / 255.0 * 0.1, 0.1];
    let ones = table(1.0, 0.0, &[1.0; 9]);
    assert_eq!(pixel_wide(&ones, 3, false, c, |_, _| c), [14, 22, 29, 230]);
    assert_eq!(pixel(&ones, 3, false, [2, 2, 3, 26], |_, _| [2, 2, 3, 26]), [18, 18, 27, 234]);
    // bias 0.05（Chrome：27, 34, 42, 242）
    assert_eq!(pixel_wide(&table(1.0, 0.05, &[1.0; 9]), 3, false, c, |_, _| c), [27, 34, 42, 242]);
    // preserveAlpha：乗算を外した色を足して 0〜1 に切り、中心の α（丸めない 0.1）を掛ける。α は中心の α を丸めた 26
    assert_eq!(pixel_wide(&ones, 3, true, c, |_, _| c), [14, 22, 26, 26]);
    // 1 × 1 の核（gain 1・核 9：Chrome は 14, 22, 29, 230）と、その bias −0.05・preserveAlpha
    let nine = table(1.0, 0.0, &[9.0]);
    assert_eq!(pixel_wide(&nine, 1, false, c, |_, _| c), [14, 22, 29, 230]);
    assert_eq!(pixel_wide(&table(1.0, -0.05, &[9.0]), 1, false, c, |_, _| c), [2, 9, 16, 217]);
    assert_eq!(pixel_wide(&nine, 1, true, c, |_, _| c), [14, 22, 26, 26]);
    // 決まった色の箱の外は透明：窓の左の列だけが箱の内（3 つ分）
    let left = |j: usize, _: usize| if j == 0 { c } else { [0.0; 4] };
    assert_eq!(pixel_wide(&ones, 3, false, [0.0; 4], left), [5, 7, 10, 76]);
    // preserveAlpha の中心が透明なら透明（色は中心の α を掛ける）
    assert_eq!(pixel_wide(&ones, 3, true, [0.0; 4], left), [0; 4]);
    // 切り：大きな gain は α を 1 に、色を α に切る。負は 0。短い表でも落ちない
    assert_eq!(pixel_wide(&table(40.0, 0.0, &[1.0]), 1, false, c, |_, _| c), [64, 96, 128, 255]);
    assert_eq!(pixel_wide(&table(4000.0, 0.0, &[1.0]), 1, false, c, |_, _| c), [255; 4]);
    assert_eq!(pixel_wide(&table(-1.0, 0.0, &[1.0]), 1, false, c, |_, _| c), [0; 4]);
    assert_eq!(pixel_wide(&[], 1, false, c, |_, _| c), [0; 4]);
    assert_eq!(pixel_wide(&[2.0], 3, true, c, |_, _| c), [0, 0, 0, 26]);
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> i64 {
        (self.next() % n) as i64
    }
}

/// 種から作るプリミティブ（order・target・端のモード・端の矩形と、それより辺ごとに 0〜3 画素広い部分領域）。
fn random_prim(r: &mut Rng) -> PlanPrim {
    let mut p = super::super::PRIM_ZERO;
    p.kind = super::super::K_CONV;
    let (ox, oy) = (1 + r.below(6) as u32, 1 + r.below(6) as u32);
    p.d = [ox, oy];
    p.r3 = [r.below(u64::from(ox)) as u32, r.below(u64::from(oy)) as u32];
    p.edge = r.below(3) as u8;
    p.keep = r.below(2) as u8;
    let (x0, y0) = (r.below(9) - 4, r.below(9) - 4);
    let tile = PixelBox { x0, y0, x1: x0 + 1 + r.below(7), y1: y0 + 1 + r.below(7) };
    // 部分領域は端の矩形から辺ごとに 0〜3 画素出る（計画の幾何では 1 画素まで。区域の式はそれに頼らない）
    p.sub = PixelBox {
        x0: tile.x0 - r.below(4),
        y0: tile.y0 - r.below(4),
        x1: tile.x1 + r.below(4),
        y1: tile.y1 + r.below(4),
    };
    p.tile = if bounded(&p) { tile } else { PixelBox::EMPTY };
    p
}

fn random_box(r: &mut Rng, within: &PixelBox) -> PixelBox {
    let (w, h) = (within.x1 - within.x0, within.y1 - within.y0);
    let (x0, y0) = (within.x0 + r.below(w as u64), within.y0 + r.below(h as u64));
    PixelBox { x0, y0, x1: x0 + 1 + r.below((within.x1 - x0) as u64), y1: y0 + 1 + r.below((within.y1 - y0) as u64) }
}

/// 出る画素 (x, y) が読む入りの位置（窓のすべてと中心。端のモードを当てたあと）。
fn taps_of(p: &PlanPrim, x: i64, y: i64) -> Vec<(i64, i64)> {
    let e = p.tile;
    let mut v = vec![(edge(x, e.x0, e.x1, p.edge), edge(y, e.y0, e.y1, p.edge))];
    for i in 0..i64::from(p.d[1]) {
        for j in 0..i64::from(p.d[0]) {
            v.push((
                edge(x - i64::from(p.r3[0]) + j, e.x0, e.x1, p.edge),
                edge(y - i64::from(p.r3[1]) + i, e.y0, e.y1, p.edge),
            ));
        }
    }
    v
}

fn inside(b: &PixelBox, (x, y): (i64, i64)) -> bool {
    x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1
}

/// [`reads`] は、出力の箱のどの画素が読む位置も含む（総当たり）。none と duplicate ではちょうどその外接の箱。
#[test]
fn reads_cover_every_tap() {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    for round in 0..4000 {
        let p = random_prim(&mut r);
        let b = random_box(&mut r, &p.sub);
        let got = reads(&p, b);
        let mut hull = PixelBox::EMPTY;
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                for (qx, qy) in taps_of(&p, x, y) {
                    assert!(inside(&got, (qx, qy)), "{round}：{p:?} {b:?} ({x}, {y}) → ({qx}, {qy}) が {got:?} の外");
                    hull = hull.union(&PixelBox { x0: qx, y0: qy, x1: qx + 1, y1: qy + 1 });
                }
            }
        }
        if p.edge != EDGE_WRAP {
            assert_eq!(got, hull, "{round}：{p:?} {b:?}");
        } else {
            // wrap：端の矩形の内
            assert!(
                got.x0 >= p.tile.x0 && got.x1 <= p.tile.x1 && got.y0 >= p.tile.y0 && got.y1 <= p.tile.y1,
                "{round}"
            );
        }
    }
    // 空の箱・端の矩形が空の duplicate・wrap は空
    let mut p = random_prim(&mut r);
    assert!(reads(&p, PixelBox::EMPTY).is_empty());
    p.edge = EDGE_WRAP;
    p.tile = PixelBox::EMPTY;
    assert!(reads(&p, p.sub).is_empty());
    p.edge = EDGE_DUPLICATE;
    assert!(reads(&p, p.sub).is_empty());
}

/// [`window`] は、出力の箱のどの画素の窓の位置（端のモードを当てる前）もちょうど含む外接の箱（総当たり）。none の読む箱と
/// 同じ。窓が端の矩形に収まれば、duplicate・wrap の読む箱も窓そのもの（どの位置も寄せない・折り返さない）。
#[test]
fn windows_bound_the_unmapped_taps() {
    let mut r = Rng(0x0dd_ba11_5eed_0042);
    let mut fits = 0;
    for _ in 0..3000 {
        let p = random_prim(&mut r);
        let b = random_box(&mut r, &p.sub);
        let (mut lo, mut hi) = ((i64::MAX, i64::MAX), (i64::MIN, i64::MIN));
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                for i in 0..i64::from(p.d[1]) {
                    for j in 0..i64::from(p.d[0]) {
                        let (qx, qy) = (x - i64::from(p.r3[0]) + j, y - i64::from(p.r3[1]) + i);
                        lo = (lo.0.min(qx), lo.1.min(qy));
                        hi = (hi.0.max(qx), hi.1.max(qy));
                    }
                }
            }
        }
        let w = window(&p, b);
        assert_eq!((w.x0, w.y0, w.x1, w.y1), (lo.0, lo.1, hi.0 + 1, hi.1 + 1), "{p:?} {b:?}");
        if !bounded(&p) {
            assert_eq!(reads(&p, b), w);
        } else if p.tile.x0 <= w.x0 && p.tile.y0 <= w.y0 && w.x1 <= p.tile.x1 && w.y1 <= p.tile.y1 {
            assert_eq!(reads(&p, b), w, "{p:?} {b:?}");
            fits += 1;
        }
    }
    assert!(fits > 20, "{fits}");
    assert!(window(&random_prim(&mut r), PixelBox::EMPTY).is_empty());
}

/// [`spreads`] は、入りの箱の画素を読みうる出力の画素（部分領域の内）をみな含む（総当たり）。
#[test]
fn spreads_cover_every_reader() {
    let mut r = Rng(0x2545_f491_4f6c_dd1d);
    for round in 0..4000 {
        let p = random_prim(&mut r);
        // 入りの箱：部分領域のまわり（外へはみ出すものも）
        let around = PixelBox { x0: p.sub.x0 - 3, y0: p.sub.y0 - 3, x1: p.sub.x1 + 3, y1: p.sub.y1 + 3 };
        let zi = random_box(&mut r, &around);
        let got = spreads(&p, zi);
        for y in p.sub.y0..p.sub.y1 {
            for x in p.sub.x0..p.sub.x1 {
                let reads = taps_of(&p, x, y).iter().any(|&q| inside(&zi, q));
                if reads {
                    assert!(inside(&got, (x, y)), "{round}：{p:?} 入り {zi:?}：({x}, {y}) が {got:?} の外");
                }
                // none・duplicate は、部分領域の内ではちょうど読む画素だけ（窓は矩形なので、読む画素の集まりも矩形）
                if p.edge != EDGE_WRAP && inside(&got, (x, y)) {
                    assert!(reads, "{round}：{p:?} 入り {zi:?}：({x}, {y}) は読まないのに {got:?} の内");
                }
            }
        }
        // 端の矩形の外だけの入りは、duplicate・wrap では読まれない
        if bounded(&p) && super::super::meet(zi, p.tile).is_empty() {
            assert!(got.is_empty(), "{round}");
        }
    }
    let mut p = random_prim(&mut r);
    assert!(spreads(&p, PixelBox::EMPTY).is_empty());
    // 端の矩形が空の duplicate・wrap は、どの入りも読まない（入りを透明として読む）
    for mode in [EDGE_DUPLICATE, EDGE_WRAP] {
        p.edge = mode;
        p.tile = PixelBox::EMPTY;
        assert!(spreads(&p, p.sub).is_empty());
        p.tile = PixelBox { x0: p.sub.x0 + 1, y0: p.sub.y0, x1: p.sub.x0 + 1, y1: p.sub.y1 };
        assert!(spreads(&p, p.sub).is_empty());
    }
}

/// 画素 1 つの手間：核の面積に比例し、preserveAlpha は重い。面積いっぱい（256）でも中止を見る間隔の内。
#[test]
fn pixel_work_scales_with_the_area() {
    assert!(pixel_work(9, false) < pixel_work(81, false));
    assert!(pixel_work(81, false) < pixel_work(81, true));
    assert_eq!(pixel_work(4, false) - pixel_work(3, false), cost::CONV_TAP);
    assert_eq!(pixel_work(4, true) - pixel_work(3, true), cost::CONV_TAP_KEEP);
    assert!(pixel_work(u64::from(CONV_AREA), true) < crate::budget::CANCEL_INTERVAL);
    assert_eq!(pixel_work(u64::MAX, true), u64::MAX);
}
