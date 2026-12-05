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
        // 既知の差：Chrome は f32 で積んで読むので (3, 3)（ADR-200 (5)。f32 に丸めるかとあわせて M7 で問う）
        ("2.9999999", (2, 2)),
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
    }
}
