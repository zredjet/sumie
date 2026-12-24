//! 数学の関数の試験。受ける・受けないと値は Chrome 159 の `CSS.supports` と計算した値（`width`・`scale`・`rotate`）で測った。
//! 種つきの乱数の式 32,000 件とも照らした（違いは 17 件：em と px の和に ∞ を掛ける形・−0・丸めの最後の桁・引数が 1 つの
//! `min()` を引く形）。

#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing, clippy::float_cmp)]

use super::{MATH_DEPTH, Num, Percents, Read, SPLIT, Scene};
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::fuzzing::calc_value;
use crate::values::{Unit, Values};
use crate::xml::lex::Span;

/// 長さ（割合を長さとして受ける所）。
fn px(s: &str) -> Option<(f64, f64)> {
    calc_value(s.as_bytes(), 2).filter(|v| v.0 == 0).map(|v| (v.1, v.2))
}

fn number(s: &str) -> Option<f64> {
    calc_value(s.as_bytes(), 2).filter(|v| v.0 == 1).map(|v| v.1)
}

fn angle(s: &str) -> Option<f64> {
    calc_value(s.as_bytes(), 0).filter(|v| v.0 == 2).map(|v| v.1)
}

/// 長さとして受けるか（組で書けない式も型は合う）。
fn takes(s: &str) -> bool {
    calc_value(s.as_bytes(), 3).is_some_and(|v| v.0 == 0)
}

#[test]
fn accepts_what_chrome_accepts() {
    for s in [
        "calc(1px +/**/ 2px)",
        "calc(1px/**/ + 2px)",
        "calc(1px + /**/2px)",
        "calc(1px /**/+ 2px)",
        "calc( 1px )",
        "calc(+1px)",
        "calc(-1px)",
        "calc(1px * -infinity)",
        "calc(1px*e)",
        "calc(1px*E)",
        "calc(1px*PI)",
        "calc(1px*nan)",
        "round(nearest,1px,1px)",
        "round(NEAREST,1px,1px)",
        "calc(1px*round(up,1.5))",
        "calc(1px*round(1.5))",
        "round(1px,1%)",
        "mod(1px,1%)",
        "rem(5%,1%)",
        "hypot(1px,1%)",
        "hypot(1px)",
        "abs(1%)",
        "abs(1% + 1px)",
        "calc(1px*sign(1%))",
        "calc(1px*sign(1% + 1px))",
        "calc(1px*(atan2(1px,1px)/1deg))",
        "calc(1px*(atan2(1%,1%)/1deg))",
        "calc(1px*(atan2(1em,1px)/1deg))",
        "calc(1px*progress(1%,2%,3%))",
        "calc(1px*progress(1em,2px,3vw))",
        "calc(1px*progress(1,2,3))",
        "calc(1px*sin(1%/1%))",
        "calc(1px*sin(1%/1px))",
        "calc(1px*pow(1px/1px,2))",
        "calc(1px*pow(2,1%/1px))",
        "clamp(none,1px,none)",
        "clamp(NONE,1px,2px)",
        "min(1px,2px",
        "calc(1px*1px/1px)",
        "calc(1/(1/1px))",
        "calc(1/1px*1px*1px)",
        "calc(1%*1%/1%)",
        "calc(1%*1px/1%)",
        "calc(20%/1px*1px)",
        "calc((1% + 1px)/1%*1px)",
        "calc(1px + 1% + 1em)",
        "calc(1px*1deg/1turn)",
        "calc(1px*1s/1ms)",
        "calc(1px*1hz/1khz)",
        "calc(1px*1dppx/1dpi)",
        "calc(1px*1x/1dpcm)",
        "-webkit-calc(1px)",
        "calc(-webkit-calc(1px))",
        "c\\61lc(1px)",
        "calc(1px*\\65)",
        "calc(1px*p\\69)",
        "calc(1e400px)",
        "max(1px,2px,3px,4px,5px)",
        "calc(mod(5,3)*1px)",
        "calc(1px*(acos(1)/1deg))",
        "calc(1px*sin(1turn))",
        "calc(1px*tan(1grad))",
        "calc(1px*(atan(1px/1px)/1deg))",
        "calc(0*1px)",
        "calc(0px*0)",
        "calc(1px + 0*1px)",
        "calc(1 *1px)",
        "calc(2 / 1px * 1px * 1px)",
    ] {
        assert!(takes(s), "{s}");
    }
    for s in [
        "calc(1px/**/+ 2px)",
        "calc(1px +/**/2px)",
        "calc(1px/**/+/**/2px)",
        "calc(- 1px)",
        "calc(-(1px))",
        "calc(1px*+infinity)",
        "calc(1px + - 1px)",
        "calc(1px*-e)",
        "calc(e)",
        "round(line-width,1px,1px)",
        "round(up,1px)",
        "calc(1px*round(1px))",
        "round(1px,1)",
        "hypot()",
        "hypot(1px,1)",
        "abs(1px,2px)",
        "calc(1px*atan2(1px,1px))",
        "calc(1px*(atan2(1%,1px)/1deg))",
        "calc(1px*(atan2(1% + 1px,1px)/1deg))",
        "calc(1px*progress(1%,2px,3%))",
        "calc(1px*progress(1% + 1px,2px,3px))",
        "calc(1px*progress(1,2))",
        "calc(1px*progress(1,2,3,4))",
        "calc(1px*sin(1px))",
        "calc(1px*asin(1deg))",
        "calc(1px*pow(2))",
        "calc(1px*log(2,2,2))",
        "calc(1px*log())",
        "calc(1px*exp(1,1))",
        "sqrt(1px)",
        "clamp(1px,none,2px)",
        "clamp(1px,2px)",
        "clamp(1px,2px,3px,4px)",
        "clamp((none),1px,none)",
        "clamp(none + 1px,1px,2px)",
        "clamp(none,1px,none + 1px)",
        "min(none,1px)",
        "min(1px,)",
        "min(,1px)",
        "min(1px 2px)",
        "calc(1px))",
        "calc(1px*1s*1hz)",
        "calc(1px*1fr/1fr)",
        "calc([1px])",
        "calc({1px})",
        "calc(1px;)",
        "calc(\"a\")",
        "calc(#fff)",
        "calc(1px !important)",
        "calc(size)",
        "-webkit-min(1px)",
        "mod(5px,3)",
        "mod(5px)",
        "rem(5px,3px,1px)",
        "calc(0)",
        "calc(1px*0 + 0)",
        "calc(1px -1px)",
        "calc(1px- 1px)",
        "calc(1px-1px)",
        "calc()",
        "calc(1px*2px)",
        "calc(1px/2px)",
        "calc(5 + 1px)",
        "round(up,up,1px,1px)",
        "round(up 1px,1px)",
        "round(up)",
        "calc(1px +",
        "calc(1px*",
        "min(",
    ] {
        assert!(!takes(s), "{s}");
    }
}

#[test]
fn nesting_stops_at_chrome_depth() {
    let nest = |open: &str, n: usize| format!("calc({}1px{})", open.repeat(n), ")".repeat(n));
    for open in ["(", "calc(", "max("] {
        assert_eq!(px(&nest(open, MATH_DEPTH - 1)), Some((1.0, 0.0)), "{open}");
        assert_eq!(px(&nest(open, MATH_DEPTH)), None, "{open}");
    }
    // 並べた分は数えない
    let flat = format!("calc(0px{})", " + (1px)".repeat(500));
    assert_eq!(px(&flat), Some((500.0, 0.0)));
}

#[test]
fn numbers_follow_chrome() {
    const BIG: f64 = f32::MAX as f64;
    for (s, want) in [
        ("calc(5 + log(1,nan))", 5.0),
        ("calc(1/log(1,.5))", BIG),
        ("calc(5 + log(1,1))", 0.0),
        ("calc(5 + log(5,1))", 0.0),
        ("calc(1/log(5,0))", -BIG),
        ("calc(5 + pow(1,nan))", 0.0),
        ("calc(5 + pow(-1,infinity))", 0.0),
        ("calc(5 + pow(nan,0))", 0.0),
        ("calc(5 + hypot(infinity,nan))", 0.0),
        ("calc(5 + mod(0,-infinity))", 0.0),
        ("calc(5 + mod(-0,infinity))", 0.0),
        ("calc(5 + mod(0,infinity))", 5.0),
        ("calc(1/mod(-0,3))", BIG),
        ("calc(1/mod(0,-3))", -BIG),
        ("calc(1/rem(-0,3))", -BIG),
        ("calc(1/mod(3,-3))", -BIG),
        ("calc(1/round(-0.2,1))", -BIG),
        ("calc(1/round(up,-0.2,1))", -BIG),
        ("calc(1/round(5,infinity))", BIG),
        ("calc(5 + progress(1,1,1))", 0.0),
        ("calc(5 + progress(2,1,1))", 6.0),
        ("calc(5 + progress(0,1,1))", 5.0),
        ("calc(1/progress(1,1,0))", -BIG),
        ("calc(1/progress(0,1,2))", BIG),
        ("calc(1/sign(-0))", -BIG),
        ("calc(1/abs(-0))", BIG),
        ("calc(1/min(0,-0))", -BIG),
        ("calc(1/max(-0,0))", BIG),
        ("calc(1/tan(180deg))", BIG),
        ("calc(1/sin(-180deg))", BIG),
        ("tan(-90deg)", -BIG),
        ("tan(270deg)", -BIG),
        ("tan(450deg)", BIG),
        ("calc(1/cos(270deg))", BIG),
        ("calc(1/(-0 - 0))", -BIG),
        ("calc(1/sqrt(-0))", -BIG),
        ("calc(5 + asin(2)/1deg)", 0.0),
        ("calc(1/hypot(-0))", BIG),
        ("mod(-7,3)", 2.0),
        ("rem(-7,3)", -1.0),
        ("mod(7,-3)", -2.0),
        ("round(2.5,1)", 3.0),
        ("round(-2.5,1)", -2.0),
        ("round(up,1.2)", 2.0),
        ("round(down,-1.2,1)", -2.0),
        ("round(to-zero,-1.7,1)", -1.0),
        ("round(up,-infinity,2)", -BIG),
        ("min(3,1,2)", 1.0),
        ("max(3,1,2)", 3.0),
        ("clamp(5,1,3)", 5.0),
        ("clamp(none,9,3)", 3.0),
        ("clamp(1,-9,none)", 1.0),
        ("hypot(3,4)", 5.0),
        ("sin(30deg)", 0.5),
        ("cos(60deg)", 0.5),
        ("tan(45deg)", 1.0),
        ("sin(90deg)", 1.0),
        ("sin(pi)", 0.0),
        ("cos(200grad)", -1.0),
        ("log(8,2)", 3.0),
        ("exp(0)", 1.0),
        ("sqrt(2)", 2f64.sqrt()),
        ("calc(100 - (10 - (5 - 1)))", 94.0),
        ("calc(100/2/5)", 10.0),
        ("calc(2*3*4)", 24.0),
        ("calc(1 + 2*3)", 7.0),
        ("sin(1e15)", 0.866025),
        ("sin(1e20)", 0.994522),
        ("sin(1e4)", -0.305614),
        ("mod(1e20,300)", 100.0),
        ("mod(1e200,1e-200)", 0.0),
    ] {
        let got = number(s).unwrap_or(f64::NAN);
        assert!((got - want).abs() <= 1e-6 * want.abs().max(1.0), "{s} {got}");
    }
}

#[test]
fn lengths_and_angles() {
    for (s, want) in [
        ("calc(1px + 2em)", (21.0, 0.0)),
        ("calc(10px + 5%)", (10.0, 5.0)),
        ("calc(100% - (5% + 1px)*2)", (-2.0, 90.0)),
        ("calc(5%*2 - 1%)", (0.0, 9.0)),
        ("min(5%,20%)", (0.0, 5.0)),
        ("max(5%,20%,-1%)", (0.0, 20.0)),
        ("round(17%,5%)", (0.0, 15.0)),
        ("abs(-5%)", (0.0, 5.0)),
        ("hypot(3%,4%)", (0.0, 5.0)),
        ("calc(100px*(5%/10%))", (50.0, 0.0)),
        ("calc(1px*sign(-3%))", (-1.0, 0.0)),
        ("calc(20%/1px*1px)", (0.0, 20.0)),
        ("calc(infinity*1px)", (33_554_432.0, 0.0)),
        ("calc(-1px/0)", (-33_554_432.0, 0.0)),
        ("calc(0px/0)", (0.0, 0.0)),
        ("calc(1e400px)", (33_554_432.0, 0.0)),
        ("calc(1px*-1e400)", (-33_554_432.0, 0.0)),
        ("calc(1in + 2.54cm)", (192.0, 0.0)),
        ("round(nearest,3q,0.5mm)", (96.0 / 50.8, 0.0)),
    ] {
        let got = px(s).unwrap_or((f64::NAN, f64::NAN));
        assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9, "{s} {got:?}");
    }
    // 基準が要る式（基準が分かれば計算できる）
    for (s, want) in [
        ("min(1px,5%)", 1.0),
        ("calc(1px*sign(5% - 1px))", 1.0),
        ("calc((5% + 1px)/1%*1px)", 5.5),
        ("calc(1%*1%/1%)", 2.0),
        ("hypot(30px,20%)", 50.0),
        ("round(55px,10%)", 60.0),
    ] {
        assert_eq!(calc_value(s.as_bytes(), 2).map(|v| v.0), Some(4), "{s}");
        let (k, v, _) = calc_value(s.as_bytes(), 3).unwrap_or((9, 0.0, 0.0));
        assert!(k == 0 && (v - want).abs() < 1e-9, "{s} {v}");
    }
    // 数になっても基準が要る
    assert_eq!(calc_value(b"calc(20%/1px)", 2).map(|v| v.0), Some(4));
    assert_eq!(calc_value(b"calc(20%/1px)", 3), Some((1, 40.0, 0.0)));
    for (s, want) in [
        ("calc(1turn/8)", 45.0),
        ("calc(1rad*pi)", 180.0),
        ("atan2(1px,1px)", 45.0),
        ("atan2(1,-1)", 135.0),
        ("asin(1)", 90.0),
        ("calc(infinity*1deg)", 0.0),
        ("calc(nan*1deg)", 0.0),
        ("calc(1deg*exp(100))", 0.0),
        ("calc(50grad + 45deg)", 90.0),
    ] {
        let got = angle(s).unwrap_or(f64::NAN);
        assert!((got - want).abs() < 1e-9, "{s} {got}");
    }
}

/// 割合の書けない所・割合という型の所。
#[test]
fn percents_follow_the_place() {
    assert_eq!(calc_value(b"calc(5%)", 0), None);
    assert_eq!(calc_value(b"calc(1deg*5%/1%)", 0), None);
    assert_eq!(calc_value(b"calc(50% + 10%)", 1), Some((3, 60.0, 0.0)));
    assert_eq!(calc_value(b"calc(5%*5%/1%)", 1), Some((3, 25.0, 0.0)));
    assert_eq!(calc_value(b"calc(5%/1%)", 1), Some((1, 5.0, 0.0)));
    assert_eq!(calc_value(b"calc(50% + 0.1)", 1), None);
    assert_eq!(calc_value(b"calc(1/50%)", 1), None, "1/割合の型は、どの値でもない");
    for (s, want) in [
        ("calc(1px/50%)", 0.02),
        ("calc((50% + 1px)/1px)", 51.0),
        ("calc((1em + 2px)/50%)", 0.24),
        ("sin(0%/1px)", 0.0),
    ] {
        assert_eq!(calc_value(s.as_bytes(), 1), Some((1, want, 0.0)), "{s}");
    }
    assert_eq!(calc_value(b"progress(1px + 2%,1px + 1%,3px + 3%)", 1), Some((1, 0.25, 0.0)));
    assert_eq!(calc_value(b"calc(atan2(1px + 1%,1px + 1%)/90deg)", 1), Some((1, 0.5, 0.0)));
    for s in ["calc(1px/1%*1%)", "calc(1%*1%)", "calc(1px*1px/1%)", "calc(1px/1deg)", "progress(1%,0px,3px)"] {
        assert!(!calc_value(s.as_bytes(), 1).is_some_and(|v| v.0 == 1 || v.0 == 3), "{s}");
    }
}

/// 払う手間は、見積もりで数える「1 バイト 72 単位」（`cost` の式）を超えない。
#[test]
fn work_fits_the_byte_weight() {
    let px = |v: f64, _: Unit| Some(v);
    let mut worst = (0, String::new());
    let long = |f: &dyn Fn(usize) -> String| f(99);
    let cases = [
        "log(e,e)".into(),
        "sin(9)".into(),
        "exp(9)".into(),
        "mod(9e9,9)".into(),
        "mod(1e99,1e-99)".into(),
        "rem(9e99,9)".into(),
        "rem(9e99%,9%)".into(),
        "round(9e99%,9%)".into(),
        "round(up,9e99%,9%)".into(),
        "progress(9%,9%,9%)".into(),
        "calc(9)".into(),
        "min(9)".into(),
        "abs(9)".into(),
        "sin(9e99)".into(),
        "round(9e99)".into(),
        "pow(9,9)".into(),
        long(&|n| format!("calc({}9{})", "(".repeat(n), ")".repeat(n))),
        long(&|n| format!("{}9", "sin(".repeat(n))),
        long(&|n| format!("{}9", "min(".repeat(n))),
        long(&|n| format!("{}9", "log(".repeat(n))),
        "calc(".to_owned() + &"(".repeat(99),
        format!("min(9{})", ",9".repeat(500)),
        format!("max({}9)", "log(e,e),".repeat(500)),
        format!("max({}9)", "mod(9e99,9),".repeat(500)),
        format!("max({}9%)", "mod(9e99%,9%),".repeat(500)),
        format!("calc(9{})", "*9".repeat(500)),
    ];
    for s in cases {
        let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
        let mut v = Values::new(s.as_bytes(), Span { start: 0, end: s.len() as u32 }, &b);
        let _ = v.math(&Scene { percents: Percents::Own, px: &px, size: None });
        let per = b.work() * 10 / s.len() as u64;
        if per > 500 {
            println!("{} / 10 {}", per, s.chars().take(40).collect::<String>());
        }
        if per > worst.0 {
            worst = (per, s.chars().take(40).collect());
        }
    }
    println!("1 バイトの手間のいちばん重い形：{} / 10 {}", worst.0, worst.1);
    assert!(worst.0 <= 720, "{worst:?}");
}

#[test]
fn numbers_need_a_basis_when_split() {
    let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let px = |v: f64, _: Unit| Some(v);
    let mut v = Values::new(b"min(1px,2%) 3", Span { start: 0, end: 13 }, &b);
    let scene = Scene { percents: Percents::Of(None), px: &px, size: None };
    assert!(matches!(v.math(&scene), Ok(Read::Value(Num { flags, .. })) if flags & SPLIT != 0));
    // 関数でなければ何も読まない
    assert!(matches!(v.math(&scene), Ok(Read::Other)));
    assert!(matches!(v.number(), Ok(Some(n)) if n == 3.0));
}

/// 名前の表のどれも、XML の属性の値と宣言を読む段の印（見積もりの重みを決める）に掛かる。ほかの関数は掛からない。
#[test]
fn every_name_is_marked() {
    for (n, _) in super::FUNCTIONS {
        assert!(crate::xml::lex::MATH_NAMES.contains(n), "{}", String::from_utf8_lossy(n));
    }
    for n in crate::values::filter::FUNCTIONS {
        assert!(!crate::xml::lex::names_math(n), "{}", String::from_utf8_lossy(n));
    }
    for n in "rgb rgba hsl hsla hwb lab lch oklab oklch color color-mix url var path matrix matrix3d translate translatex \
              translatey translatez translate3d scale scalex scaley scalez scale3d rotate rotatex rotatey rotatez rotate3d \
              skew skewx skewy perspective circle ellipse polygon inset rect xywh shape linear-gradient image-set"
        .split_ascii_whitespace()
    {
        assert!(!crate::xml::lex::names_math(n.as_bytes()), "{n}");
    }
}
