#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

fn budget() -> Budget<'static> {
    Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never)
}

fn span(s: &str) -> Span {
    Span::new(0, s.len())
}

fn num(s: &str) -> Option<f64> {
    number(s.as_bytes(), span(s), &budget()).unwrap()
}

fn pair(s: &str) -> Option<(f64, f64)> {
    number_pair(s.as_bytes(), span(s), &budget()).unwrap()
}

fn int(s: &str) -> Option<i32> {
    integer(s.as_bytes(), span(s), &budget()).unwrap()
}

fn ipair(s: &str) -> Option<(i32, i32)> {
    integer_pair(s.as_bytes(), span(s), &budget()).unwrap()
}

fn list(s: &str) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    let n = number_list(s.as_bytes(), span(s), &budget(), &mut |x| {
        out.push(x);
        Ok(())
    })
    .unwrap()?;
    assert_eq!(n, out.len());
    Some(out)
}

/// 数（feOffset の dx。Chrome 158 の SVG の DOM の反映。壊れた値は None）。
#[test]
fn number_follows_chrome() {
    for (s, v) in [
        ("1", 1.0),
        (" 1", 1.0),
        ("1 ", 1.0),
        ("\t1\n", 1.0),
        ("\u{c}1", 1.0),
        ("+1", 1.0),
        (".5", 0.5),
        ("+.5", 0.5),
        ("00.5", 0.5),
        ("01", 1.0),
        ("1e2", 100.0),
        ("1E+1", 10.0),
        ("-.5e-1", -0.05),
        ("1,", 1.0),
        ("1 ,", 1.0),
        ("1, ", 1.0),
        ("3.4e38", 3.4e38),
        ("1e-50", 1e-50),
        // f32 の最大の近く・指数の書き方（Chrome の境）
        ("3.4028235e38", 3.4028235e38),
        ("10e37", 1e38),
        ("100e-40", 1e-38),
        ("1e-400", 0.0),
        ("3e+38", 3e38),
        ("000000000000000000000000000000000000001", 1.0),
    ] {
        assert_eq!(num(s), Some(v), "{s:?}");
    }
    let z = num("-0").unwrap();
    assert!(z == 0.0 && z.is_sign_negative());
    for s in [
        "",
        " ",
        "1px",
        "1e",
        "1 2",
        "0x10",
        "1.",
        "1e400",
        "-1e400",
        "3.5e38",
        "1e39",
        "inf",
        "\u{663}",
        "1\u{a0}",
        "1,,",
        "1.5.5",
        "1e+",
        ".e1",
        "-",
        "+",
        "1E1x",
        "1x",
        "1;",
        "1e2.5",
        ",1",
        "\u{b}1",
        "1\u{b}",
        // Chrome の断る書き方：f32 に丸めて無限・正の指数が 38 を超える・整数の部分が前の 0 も数えて 39 桁を超える
        "3.4028236e38",
        "3.40282357e38",
        "0.001e39",
        ".1e39",
        "1e0039",
        "1e+39",
        "-0.001e39",
        "1000000000000000000000000000000000000000000e-10",
        "0000000000000000000000000000000000000000001e0",
    ] {
        assert_eq!(num(s), None, "{s:?}");
    }
}

fn num32(s: &str) -> Option<f64> {
    number_f32(s.as_bytes(), span(s), &budget()).unwrap()
}

fn list32(s: &str) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    let n = number_list_f32(s.as_bytes(), span(s), &budget(), &mut |x| {
        out.push(x);
        Ok(())
    })
    .unwrap()?;
    assert_eq!(n, out.len());
    Some(out)
}

fn bits(x: u32) -> f64 {
    f64::from(f32::from_bits(x))
}

/// 色のプリミティブの数：Chrome と同じに f32 で 1 桁ずつ積む（Chrome 158 の feComponentTransfer の表の境と、壊れた値の既定で
/// 照らした。ADR-207）。
#[test]
fn number_f32_accumulates_like_chrome() {
    // 0.9 は正しく丸めた 0.9（0x3f666666）より 1 ulp 大きい。書き方で変わる
    for s in ["0.9", "9e-1", ".9", "0.90", "900e-3", " 0.9 ", "0.9,"] {
        assert_eq!(num32(s), Some(bits(0x3f66_6667)), "{s:?}");
    }
    for s in ["90e-2", "0.8999999999"] {
        assert_eq!(num32(s), Some(bits(0x3f66_6666)), "{s:?}");
    }
    for (s, b) in [
        ("0.3", 0x3e99_999a),
        ("0.7", 0x3f33_3333),
        ("0.6", 0x3f19_999a),
        ("1.1", 0x3f8c_cccd),
        ("-0.05", 0xbd4c_ccce),
        ("2.2", 0x400c_cccd),
        ("100e-40", 0x006c_e3c8),
        ("1e-45", 0x0000_0001),
        ("3e38", 0x7f61_b1e6),
        ("3.4028235e38", 0x7f7f_fffe),
        ("1", 0x3f80_0000),
        ("255", 0x437f_0000),
        ("1e2", 0x42c8_0000),
    ] {
        assert_eq!(num32(s), Some(bits(b)), "{s:?}");
    }
    // 整数の部分は下の桁から積み、位の重みを 10 倍ずつ f32 に丸める（E1a の 2 回目のレビュー）：1 のあとに 0 が 25 個は
    // 正しく丸めた 10²⁵ より大きい
    for (s, b) in [
        ("10000000000000000000000000", 0x6904_5952),
        ("100000000000000000000000000000000000000", 0x7e96_769a),
        ("1065911072", 0x4e7e_220c),
        ("2973335385", 0x4f31_397f),
    ] {
        assert_eq!(num32(s), Some(bits(b)), "{s:?}");
    }
    // Chrome 158 で照らした大きな整数の対の大小（白の上の feColorMatrix の行 [a 0 0 0 −b] と [b 0 0 0 −a]。上の桁から積む形・
    // 積と和を 1 度に丸める形・正しく丸めた 10 の冪を重みにする形は、それぞれ 4〜8 対が Chrome と違った）
    use core::cmp::Ordering;
    for (a, b, o) in [
        ("3792033592", "3792033603", Ordering::Equal),
        ("1271291275", "1271291315", Ordering::Less),
        ("7287550638", "7287550702", Ordering::Less),
        ("9891542208", "9891542008", Ordering::Greater),
        ("24604605969", "24604606969", Ordering::Equal),
        ("9435643128", "9435643384", Ordering::Equal),
        ("67530457152", "67530457408", Ordering::Less),
        ("36398409196", "36398408940", Ordering::Greater),
        ("36973336904", "36973335904", Ordering::Equal),
        ("66990753957", "66990754085", Ordering::Equal),
        ("495532953384", "495532953320", Ordering::Equal),
        ("70452793848", "70452793336", Ordering::Equal),
        ("943874547577711298310622134909268449", "943874497577711298310622134909268449", Ordering::Greater),
        ("179110028979273029263873489615", "179110033979273029263873489615", Ordering::Less),
        ("17050885741078709841402313774492970", "17050886641078709841402313774492970", Ordering::Less),
        ("54011800998336595941982032661987", "54011801088336595941982032661987", Ordering::Equal),
        ("542090390688787767685366364553", "542090391488787767685366364553", Ordering::Less),
        ("7432722554610018802543727540", "7432722546610018802543727540", Ordering::Greater),
        ("23602505368261278773118695156828363438", "23602504468261278773118695156828363438", Ordering::Equal),
        ("78431551021139168833131014103", "78431551821139168833131014103", Ordering::Less),
        ("18478698242011685851719386265609182430", "18478697642011685851719386265609182430", Ordering::Greater),
        ("17309530391221842318799788890188441658", "17309531191221842318799788890188441658", Ordering::Less),
        ("12345678901234567890123456789", "12345678000000000000000000000", Ordering::Greater),
    ] {
        let (x, y) = (num32(a).unwrap(), num32(b).unwrap());
        assert_eq!(x.total_cmp(&y), o, "{a} {b}");
    }
    // 負の大きな指数は 0（10^e が f32 で 0 に丸まる）
    for s in ["1e-46", "8e-46", "1e-50", "0e-999", "1e-99999999999"] {
        assert_eq!(num32(s), Some(0.0), "{s:?}");
    }
    let z = num32("-0").unwrap();
    assert!(z == 0.0 && z.is_sign_negative());
    // 壊れた値：Chrome の断る書き方（仮数が 0 でも正の指数が 38 を超える）・積んで無限・文法
    for s in ["1e39", "0e999", "-0e999", "0.0e400", "3.5e38", "-3.5e38", "1.", ".5e", "1e", "", "a", "1 2", "1,,"] {
        assert_eq!(num32(s), None, "{s:?}");
    }
    assert_eq!(num32(&"9".repeat(39)), None);
    // 並び：1 つでも壊れていれば全体が壊れた値
    assert_eq!(list32("0 0.9 1"), Some(vec![0.0, bits(0x3f66_6667), 1.0]));
    assert_eq!(list32("0.5,1e-50"), Some(vec![0.5, 0.0]));
    assert_eq!(list32(""), Some(vec![]));
    assert_eq!(list32("0.5 1e39"), None);
    assert_eq!(list32("0.5 1.e1"), None);
    // f64 の口は変わらない
    assert_eq!(num("0.9"), Some(0.9));
}

/// 数 1〜2 個の f32 の読み（feMorphology の radius。ADR-212 (1)(a)）：文法は [`number_pair`] と同じで、値は Chrome の積み方の f32
/// （`1.17`・`0.59` は最も近い f32 より 1 つ上）。
#[test]
fn number_pair_f32_follows_chrome() {
    let p32 = |s: &str| number_pair_f32(s.as_bytes(), span(s), &budget()).unwrap();
    let f = |bits: u32| f64::from(f32::from_bits(bits));
    assert_eq!(p32("1.17"), Some((f(0x3f95_c290), f(0x3f95_c290))));
    assert_eq!(p32("0.59 2.1"), Some((f(0x3f17_0a3e), f(0x4006_6666))));
    assert_eq!(p32(" 0.145,1.18 "), Some((f(0x3e14_7ae1), f(0x3f97_0a3e))));
    assert!(f(0x3f95_c290) != f64::from(1.17f32) && f(0x3f17_0a3e) != f64::from(0.59f32));
    // 文法は同じ（壊れた値・3 つ・f32 の外）
    for s in ["", "a", "1 2 3", "1e39", "2 1e39", "1px"] {
        assert_eq!(p32(s), None, "{s:?}");
        assert_eq!(pair(s), None, "{s:?}");
    }
    for s in ["0", "-3 2", "1e6", "2e0 .5", "+1,-1", "1,", "1 , 2"] {
        let (a, b) = pair(s).unwrap();
        assert_eq!(p32(s), Some((f64::from(a as f32), f64::from(b as f32))), "{s:?}");
    }
}

/// 数 1〜2 個（feGaussianBlur の stdDeviation）。
#[test]
fn number_pair_follows_chrome() {
    for (s, v) in [
        ("1", (1.0, 1.0)),
        ("1 2", (1.0, 2.0)),
        ("1,2", (1.0, 2.0)),
        ("1 ,2", (1.0, 2.0)),
        ("1, 2", (1.0, 2.0)),
        ("1 , 2", (1.0, 2.0)),
        ("1  2", (1.0, 2.0)),
        ("1\t2", (1.0, 2.0)),
        (" 1 2 ", (1.0, 2.0)),
        ("1,", (1.0, 1.0)),
        ("1 2,", (1.0, 2.0)),
        ("1,2,", (1.0, 2.0)),
        ("1e1 2", (10.0, 2.0)),
        ("-1 3", (-1.0, 3.0)),
        (".5 .5", (0.5, 0.5)),
        ("1-2", (1.0, -2.0)),
        ("1+2", (1.0, 2.0)),
        ("1.5.5", (1.5, 0.5)),
    ] {
        assert_eq!(pair(s), Some(v), "{s:?}");
    }
    for s in ["", "1 2 3", ",1", " ,1", "a", "1,,2", "1px 2", "1e39 2", "1 1e39", "1.", "1. 2", "1 2 3,"] {
        assert_eq!(pair(s), None, "{s:?}");
    }
}

/// 整数（feTurbulence の numOctaves）。
#[test]
fn integer_follows_chrome() {
    for (s, v) in [
        ("+3", 3),
        ("03", 3),
        (" 3 ", 3),
        ("3 ", 3),
        ("\t3\n", 3),
        ("\u{c}3", 3),
        ("2147483647", i32::MAX),
        ("-2147483648", i32::MIN),
        ("-1", -1),
        ("-0", 0),
        ("00000000000000000003", 3),
        ("\u{b}3", 3),
        ("3\u{b}", 3),
        (" \u{b} 3", 3),
    ] {
        assert_eq!(int(s), Some(v), "{s:?}");
    }
    for s in [
        "",
        "2.5",
        "3.0",
        "1e3",
        "3e0",
        "2147483648",
        "-2147483649",
        "4000000000",
        "99999999999999999999",
        "3px",
        "0x3",
        "3,",
        " 3,",
        "3 ,",
        "3\u{a0}",
        "+-3",
        "--3",
        "+",
        "-",
        "3 4",
    ] {
        assert_eq!(int(s), None, "{s:?}");
    }
}

/// 整数 1〜2 個（feConvolveMatrix の order。正でないものを断るのは order の定めなので、ここでは読んだ値を見る）。
#[test]
fn integer_pair_truncates_and_saturates() {
    for (s, v) in [
        ("3", (3, 3)),
        ("3 2", (3, 2)),
        ("3,2", (3, 2)),
        ("3 ,2", (3, 2)),
        ("3,", (3, 3)),
        ("3 2,", (3, 2)),
        ("3.5", (3, 3)),
        ("3.9 2.1", (3, 2)),
        ("1.9", (1, 1)),
        ("1e1", (10, 10)),
        ("2147483648", (i32::MAX, i32::MAX)),
        ("2147483647.5", (i32::MAX, i32::MAX)),
        ("3e9", (i32::MAX, i32::MAX)),
        ("0.5", (0, 0)),
        ("-1", (-1, -1)),
        ("-3e9 2", (i32::MIN, 2)),
        // Chrome の f32 の積み方で読んでから切り捨てる（ADR-213 (1)。ADR-200 (5) の既知の差を改めた）
        ("2.9999999", (3, 3)),
        ("2.999999", (2, 2)),
        ("0.99999999 3", (1, 3)),
        ("16.9999999 1", (17, 1)),
    ] {
        assert_eq!(ipair(s), Some(v), "{s:?}");
    }
    for s in ["3 2 1", "1e39", "", "a"] {
        assert_eq!(ipair(s), None, "{s:?}");
    }
}

/// 数の並び（feColorMatrix の values。壊れた値は空の並び）。
#[test]
fn number_list_follows_chrome() {
    for (s, v) in [
        ("1 2 3", vec![1.0, 2.0, 3.0]),
        ("1,2,3", vec![1.0, 2.0, 3.0]),
        ("1, 2 ,3", vec![1.0, 2.0, 3.0]),
        ("1\t2\n3", vec![1.0, 2.0, 3.0]),
        ("1 2,", vec![1.0, 2.0]),
        ("1 2 ,", vec![1.0, 2.0]),
        ("1,", vec![1.0]),
        ("1, ", vec![1.0]),
        (" 1 2 ", vec![1.0, 2.0]),
        ("1e1 2", vec![10.0, 2.0]),
        (".5 +.5", vec![0.5, 0.5]),
        ("1-2", vec![1.0, -2.0]),
        ("1+2", vec![1.0, 2.0]),
        ("1.5.5", vec![1.5, 0.5]),
        ("1e-50", vec![1e-50]),
        ("", vec![]),
        (" ", vec![]),
    ] {
        assert_eq!(list(s), Some(v), "{s:?}");
    }
    for s in ["1,,2", "1 a 2", ",1 2", "1px 2", "1.", "1. 2", "1e", "1e39", "1 1e39", ",", "1,2,,"] {
        assert_eq!(list(s), None, "{s:?}");
    }
}

/// 範囲：値の中の範囲だけを読む。
#[test]
fn reads_only_the_range() {
    let s = b"x=\"1 2\" y";
    let r = Span::new(3, 6);
    assert_eq!(number_pair(s, r, &budget()).unwrap(), Some((1.0, 2.0)));
    assert_eq!(number(s, r, &budget()).unwrap(), None);
}

/// 種つきの変異：どんなバイト列でも panic せず、読めた数は有限で f32 の内。
#[test]
fn mutated_values_are_safe() {
    let seeds = ["1 2,3", "-.5e-1, 2147483647", "  +03\t", "1e38 -3.4e38 .5.5"];
    let dict: &[&[u8]] =
        &[b",", b" ", b"-", b"+", b".", b"e", b"E", b"9", b"0", b"1e39", b"2147483648", b"\x0c", b"\xa0"];
    let ok = |x: f64| x.is_finite() && (x as f32).is_finite();
    for b in sumie_testkit::mutate::cases(0x5EED_5A77, 6_000, &seeds.map(str::as_bytes), dict, 128) {
        let r = Span::new(0, b.len());
        let bu = budget();
        if let Some(x) = number(&b, r, &bu).unwrap() {
            assert!(ok(x));
        }
        if let Some((x, y)) = number_pair(&b, r, &bu).unwrap() {
            assert!(ok(x) && ok(y));
        }
        let _ = integer(&b, r, &bu).unwrap();
        let _ = integer_pair(&b, r, &bu).unwrap();
        let _ = number_list(&b, r, &bu, &mut |x| {
            assert!(ok(x));
            Ok(())
        })
        .unwrap();
        // f32 の口：値は f32 で表せ、f64 の口が壊れた値とするものは壊れた値
        let f32_ok = |x: f64| x.is_finite() && f64::from(x as f32) == x;
        let a = number_f32(&b, r, &bu).unwrap();
        if let Some(x) = a {
            assert!(f32_ok(x));
        }
        if number(&b, r, &bu).unwrap().is_none() {
            assert!(a.is_none() || a.is_some_and(|x| x.abs() > 3.4e38), "{b:?}");
        }
        let _ = number_list_f32(&b, r, &bu, &mut |x| {
            assert!(f32_ok(x));
            Ok(())
        })
        .unwrap();
    }
}
