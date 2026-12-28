//! 飾りの線の試験：Chrome 159 で測った値・別の書き方の素朴な計算（数は総当たりと整数の比べ、墨は細かく刻んだ点、残る所は升目）との突き合わせ・
//! 端の値・手間と確保。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::chacha::ChaCha;

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::cancel::Never;
use crate::error::Stage;
use crate::geom::{self, PathWriter};
use crate::text::baseline::screen_px;
use crate::values::path::path_data;

const ID: Transform = Transform::IDENTITY;
const STYLES: [LineStyle; 5] =
    [LineStyle::Solid, LineStyle::Double, LineStyle::Dotted, LineStyle::Dashed, LineStyle::Wavy];
const KINDS: [LineKind; 3] = [LineKind::Under, LineKind::Over, LineKind::Through];
const PLAIN: LineRule = LineRule::Plain { middle: false };
const WILD: [f64; 14] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.499_999,
    0.5,
    1e-320,
    1e9,
    1e300,
    -1e300,
    f64::MAX,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NAN,
];

fn free() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

fn px(v: f64) -> Weight {
    line_weight(Thickness::Length(v), 20.0)
}

fn run(x: f64, y: f64, len: f64) -> Run {
    Run { x, y, len, lead: 0.0, across: by(0.0), down: by(0.0), snap: WaveSnap::Both }
}

/// 画面と同じ向きの軸。
fn by(by: f64) -> Axis {
    Axis { by, back: false }
}

/// 画面と逆の向きの軸。
fn back(by: f64) -> Axis {
    Axis { by, back: true }
}

/// 上 16・下 4・20 px の字の線。
fn drawn(kind: LineKind, style: LineStyle, w: Weight) -> Line {
    line(kind, style, w, PLAIN, &Extents::new(16.0, 4.0, 10.0, 20.0)).unwrap()
}

/// 太さ：自動は 1/10（丸めない）、長さと % は四捨五入、0 以下になった長さと % だけが印つきの 0。
#[test]
fn weights() {
    let w = |t, z| Weight { t, zero: z };
    assert_eq!(line_weight(Thickness::Auto, 27.0), w(2.7, false));
    assert_eq!(line_weight(Thickness::Auto, 0.0), w(0.0, false));
    assert_eq!(line_weight(Thickness::FromFont(0.3), 27.0), w(0.3, false));
    assert_eq!(line_weight(Thickness::FromFont(-0.3), 27.0), w(0.0, false));
    for (v, want) in [(2.5, w(3.0, false)), (2.49, w(2.0, false)), (0.5, w(1.0, false)), (0.49, w(0.0, true))] {
        assert_eq!(line_weight(Thickness::Length(v), 27.0), want);
        assert_eq!(line_weight(Thickness::Percent(v * 5.0), 20.0), want);
    }
    // 長さは f32 に丸めてから四捨五入する：`0.58em` × 25 px は f64 で 14.499…、Chrome は 15（反対に `0.59em` × 50 px は 29.5 のまま 30）
    for (em, size, want) in [(0.58, 25.0, 15.0), (0.29, 50.0, 15.0), (0.7, 45.0, 32.0), (0.59, 50.0, 30.0)] {
        assert_eq!(line_weight(Thickness::Length(em * size), 27.0), w(want, false), "{em}em {size}");
    }
    // 先に大きさを掛ける（先に 100 で割ると 14.499… で 14。Chrome は 15）
    assert_eq!(line_weight(Thickness::Percent(58.0), 25.0), w(15.0, false));
    assert_eq!((px(0.0), px(-3.0)), (w(0.0, true), w(0.0, true)));
    // 小数の %：f32 で掛けて割った答えのちょうど .5 で決まる
    for size in 6..80 {
        for k in 0..9 {
            let percent = f64::from((100.0 * (f64::from(k) + 0.5) / f64::from(size)) as f32);
            let want = half_up(f64::from(percent as f32 * size as f32 / 100.0f32));
            assert_eq!(line_weight(Thickness::Percent(percent), f64::from(size)).t, want, "{percent}% {size}");
        }
    }
}

/// `from-font`：`post` の値（Chrome 159。40 px・1 em ＝ 1000）。0 は下の高さを切り上げた px から（Savoye LET・Hei・AppleMyungjo の実測）、負は
/// 1/1000 em。
#[test]
fn from_font_weights() {
    let written = |v, px| from_font(Some(v), 1000, 0.2, px);
    assert_eq!([written(50, 40.0), written(100, 40.0), written(1000, 40.0), written(1, 40.0)], [2.0, 4.0, 40.0, 0.04]);
    assert_eq!([written(-1, 40.0), written(i16::MIN, 40.0)], [0.04, 0.04]);
    let measured = [
        (0.5, 200.0, 23.62),
        (0.5, 33.0, 4.02),
        (0.200_195_312_5, 20.0, 1.19),
        (0.200_195_312_5, 50.0, 2.61),
        (0.200_195_312_5, 200.0, 9.69),
        (0.318_048_780_487_804_9, 150.0, 11.34),
        (0.279, 100.0, 6.62),
        (0.167, 33.0, 1.42),
    ];
    for (descent, px, want) in measured {
        for v in [Some(0), None] {
            let got = from_font(v, 1000, descent, px);
            assert!((got - want).abs() < 0.012, "{descent} {px}：{got}・Chrome は {want}");
        }
    }
    assert_eq!(from_font(Some(50), 0, 0.2, 40.0), 2000.0);
    // 先に掛ける（先に 1 em で割ると 14.499…。破線の棒の長さが変わる）
    assert_eq!(from_font(Some(145), 1000, 0.2, 100.0), 14.5);
    // 下の高さの比は 16.16 に四捨五入してから：50/1000 は少し大きくなり、40 px でちょうど 2 px にならない
    assert_eq!((from_font(None, 1000, 0.05, 40.0), from_font(None, 1024, 0.25, 40.0)), (3.0 * 0.2362, 10.0 * 0.2362));
}

/// 高さの式（A ＝ 16・D ＝ 4・20 px と、A − D が奇数の A ＝ 15・D ＝ 4・19 px）。上の端と、2 本目のずれ。
#[test]
fn heights_by_rule() {
    let even = Extents::new(16.0, 4.0, 10.0, 20.0);
    let odd = Extents::new(15.0, 4.0, 9.0, 19.0);
    let of = |kind, t: f64, rule, e: &Extents| {
        let l = line(kind, LineStyle::Double, Weight { t, zero: false }, rule, e).unwrap();
        (l.top, l.step)
    };
    let (under, over, through) = (LineKind::Under, LineKind::Over, LineKind::Through);
    assert_eq!(of(under, 2.0, PLAIN, &even), (1.0, 3.0));
    assert_eq!(of(under, 2.7, PLAIN, &even), (2.0, 3.7));
    assert_eq!(of(over, 2.7, PLAIN, &even), (-18.0, -3.7));
    assert_eq!(of(through, 2.7, PLAIN, &even), (-16.0 / 3.0 - 1.35, 3.0));
    let (up, down) = (LineRule::Central { above: true }, LineRule::Central { above: false });
    // 中心は、ベースラインから (A − D)/2 ＝ 6 上（奇数の方は 5.5 上）
    assert_eq!(of(under, 2.7, up, &even), (-16.0 - 2.0 - 1.0, -3.7));
    assert_eq!(of(under, 2.7, down, &even), (4.0 + 1.0, 3.7));
    assert_eq!(of(over, 2.7, up, &even), (5.0, 3.7));
    assert_eq!(of(over, 2.7, down, &even), (-18.0, -3.7));
    assert_eq!(of(under, 1.9, up, &odd), (-15.0 - 1.0 - 1.0, -2.9));
    assert_eq!(of(over, 1.9, down, &odd), (-15.0 - 1.0 - 1.0, -2.9));
    // 下線を字の上に出すときの、箱の端の半端は切り上げる（字の大きさの奇数・端数）
    assert_eq!(of(under, 1.9, up, &Extents::new(15.0, 4.0, 9.0, 20.0)).0, -16.0 - 1.0 - 1.0);
    assert_eq!(of(under, 1.9, up, &Extents::new(15.0, 4.0, 9.0, 19.5)).0, -16.0 - 1.0 - 1.0);
    // Arial の 12.5 px × 1.2：主な書体の大きさは 15 px ちょうど（f32 の積の 15.000001 だと 1 px 上がる。`m6-d1/refute1-size/fine.py`）
    assert_eq!(of(under, 1.5, up, &Extents::new(14.0, 3.0, 8.0, 15.0)).0, -15.0);
    assert_eq!(of(under, 1.5, up, &Extents::new(14.0, 3.0, 8.0, f64::from(12.5f32 * 1.2f32))).0, -16.0);
    // 太さが整数なら、そのまま（切り上げと同じにならない）
    assert_eq!(of(under, 2.0, up, &even), (-16.0 - 2.0 - 1.0, -3.0));
    // 字の下に出す線は、箱の端の半端を切り捨てる：(20 − 15 ＋ 4) ÷ 2 ＝ 4.5
    let half = Extents::new(15.0, 4.0, 9.0, 20.0);
    assert_eq!((of(under, 1.9, down, &half).0, of(over, 1.9, up, &half).0), (4.0 + 1.0, 4.0 + 1.0));
    // 下の方が高い書体でも、奇数は奇数
    let deep = Extents::new(4.0, 15.0, 9.0, 19.0);
    assert_eq!(of(over, 1.9, down, &deep).0, -4.0 - 1.0 - 1.0);
    assert_eq!(of(through, 3.0, up, &even), of(through, 3.0, PLAIN, &even));
}

/// `middle` の上線は、`x` の高さの半分（1/64 px に切り捨ててから）が整数でなければ 1 px 上。
#[test]
fn middle_raises_the_overline() {
    for (x, more) in [(14.0, 0.0), (14.001, 0.0), (14.02, 1.0), (13.0, 1.0), (13.999, 1.0), (0.0, 0.0), (-3.0, 1.0)] {
        let e = Extents::new(16.0, 4.0, x, 20.0);
        for (kind, middle, want) in
            [(LineKind::Over, true, -18.0 - more), (LineKind::Over, false, -18.0), (LineKind::Under, true, 1.0)]
        {
            assert_eq!(line(kind, LineStyle::Solid, px(2.0), LineRule::Plain { middle }, &e).unwrap().top, want, "{x}");
        }
    }
}

/// 式の選びは、字の直下の要素の値。`auto` は書字方向の既定。
#[test]
fn rule_from_the_own_baseline() {
    use Baseline::*;
    let plain = |middle| LineRule::Plain { middle };
    assert_eq!(LineRule::of(None, Alphabetic, true), plain(false));
    assert_eq!(LineRule::of(None, Central, true), LineRule::Central { above: true });
    assert_eq!(LineRule::of(Some(Central), Alphabetic, false), LineRule::Central { above: false });
    assert_eq!(LineRule::of(Some(Middle), Central, true), plain(true));
    for k in [Alphabetic, Hanging, Mathematical, Top, Bottom] {
        assert_eq!(LineRule::of(Some(k), Central, true), plain(false));
    }
}

/// `central` の下線が字の上に出る札（Chrome 159 で測った 160 ほどの札から、決めの違いが出るもの）。
#[test]
fn above_languages() {
    let up = [
        "",
        "ja",
        "ko",
        "JA",
        "ja-JP",
        "ja_JP",
        "ko-KR",
        "ja-",
        "ja-x-foo",
        "ja-Jpan",
        "ja-Hira",
        "ja-Kana",
        "ja-Hrkt",
        "ja-Hang",
        "ko-Kore",
        "zh-Jpan",
        "zh-Hang",
        "en-Jpan",
        "en-JPAN",
        "en-Kana",
        "en-Hang",
        "und-Jpan",
        "ja-Zzzz",
        "ja-Hanb",
        "ja-Qaaa",
        "ja-Zinh",
        "en-a-Jpan",
    ];
    let down = [
        "en",
        "zh",
        "zh-TW",
        "zh-JP",
        "ja-Hani",
        "ja-Latn",
        "ko-Latn",
        "ja-Zyyy",
        "und",
        "jpn",
        "kor",
        "jaa",
        " ja",
        "Jpan",
        "en-JP",
        "mul",
        "zh-Hant",
        "ja-Latn-JP",
    ];
    let b = free();
    for (tags, want) in [(&up[..], true), (&down[..], false)] {
        for tag in tags {
            assert_eq!(above(&b, tag.as_bytes()).unwrap(), want, "{tag:?}");
        }
    }
}

/// 描かない線：太さ 0（自動など）と、長さの 0 の実線・二重。
#[test]
fn lines_that_vanish() {
    let e = Extents::new(16.0, 4.0, 10.0, 20.0);
    for kind in KINDS {
        for style in STYLES {
            assert!(line(kind, style, line_weight(Thickness::Auto, 0.0), PLAIN, &e).is_none());
            let kept = matches!(style, LineStyle::Dotted | LineStyle::Dashed | LineStyle::Wavy);
            assert_eq!(line(kind, style, px(0.0), PLAIN, &e).is_some(), kept);
            for len in [0.0, -3.0, f64::NAN] {
                assert_eq!(drawn(kind, style, px(2.0)).form(&run(5.0, 40.0, len)), LineShape::Empty);
            }
        }
    }
}

/// 実線と二重は画素に寄せない（1/64 px の升に載るだけ：5.3 は 5 ＋ 19/64、40.7 は 40 ＋ 44/64、33.33 は 33 ＋ 22/64）。
#[test]
fn bars_are_not_snapped() {
    let (x, y, len) = (5.0 + 19.0 / 64.0, 40.0 + 44.0 / 64.0, 33.0 + 22.0 / 64.0);
    let l = drawn(LineKind::Under, LineStyle::Solid, line_weight(Thickness::Auto, 27.0));
    let LineShape::Bars(b) = l.form(&run(5.3, 40.7, 33.33)) else { panic!() };
    assert_eq!((b.from, b.to, b.top, b.t, b.second), (x, x + len, y + 2.0, 2.7, None));
    let l = drawn(LineKind::Over, LineStyle::Double, px(2.0));
    let LineShape::Bars(b) = l.form(&run(5.3, 40.7, 33.33)) else { panic!() };
    assert_eq!((b.top, b.second), (y - 18.0, Some(y - 18.0 - 3.0)));
    assert_eq!(
        LineShape::Bars(b).clip_area(),
        Rect { x0: x - 1.0, y0: y - 22.0, x1: x + len + 1.0, y1: y - 18.0 + 3.0 }
    );
}

fn dashes(style: LineStyle, w: Weight, r: &Run) -> Dashes {
    let LineShape::Dashes(d) = drawn(LineKind::Under, style, w).form(r) else { panic!("{style:?} {w:?} {r:?}") };
    d
}

/// 点線・破線の頭と終わりは 0 の側への切り捨て、終わりは 1/64 px に切り捨てた頭と切り上げた送りの和から。縦書きは箱の端で寄せる。
#[test]
fn dash_ends() {
    let ends = |x, len, lead| {
        let d = dashes(LineStyle::Dashed, px(2.0), &Run { lead, ..run(x, 40.0, len) });
        (d.from, d.to)
    };
    assert_eq!(ends(5.7, 40.0, 0.0), (5.0, 45.0));
    assert_eq!(ends(5.7, 40.4, 0.0), (5.0, 46.0));
    assert_eq!(ends(-5.7, 40.0, 0.0), (-5.0, 34.0));
    assert_eq!(ends(-5.7, 5.5, 0.0), (-5.0, 0.0));
    // 送りの切り上げで、整数に届く（1/64 px の 1 目盛りの中）
    assert_eq!(ends(5.0, 39.99, 0.0), (5.0, 45.0));
    assert_eq!(ends(5.0, 39.98, 0.0), (5.0, 44.0));
    // 頭の切り捨てで、整数に届かない
    assert_eq!(ends(5.01, 39.99, 0.0), (5.0, 45.0));
    assert_eq!(ends(5.0 - 0.001, 40.001, 0.0), (4.0, 45.0));
    // 箱の左の端（x − 4）で切り捨てる
    assert_eq!(ends(2.3, 40.0, 4.0), (3.0, 42.0));
    assert_eq!(ends(5.7, 40.0, 4.25), (5.25, 45.25));
}

/// 中心の高さ：太さが奇数なら半分の行、偶数なら整数の行。ベースラインは 1/64 px に切り捨ててから。
#[test]
fn dash_rows() {
    let y = |w: f64, y: f64| dashes(LineStyle::Dotted, px(w), &run(0.0, y, 100.0)).y;
    // 3 px の下線の上の端は 2：中心 3.5 → 3 ＋ .5
    assert_eq!([y(3.0, 40.0), y(3.0, 40.49), y(3.0, 40.5)], [43.5, 43.5, 44.5]);
    assert_eq!([y(4.0, 40.0), y(4.0, 40.99), y(4.0, -40.5)], [44.0, 44.0, -37.0]);
    // 40.499… の 1/64 px の切り捨て：.484 → まだ 43.5
    assert_eq!(y(3.0, 40.0 + 0.499_9), 43.5);
    // −39.501 は −39.5 に切り捨てる（0 の側）：中心 −36 ちょうど
    assert_eq!(y(3.0, -39.501), -35.5);
    // 取り消し線：上の高さが 3 の倍数なら、中心がちょうど整数の行（太さの足し引きの丸めで 1 行ずれない）
    // （太さの半分を引いて足し戻すと、(42, 5.38)・(45, 2.95) などで 1 行上になる）
    for t in [1.1, 1.3, 2.95, 3.1, 5.38, 5.84, 5.88, 10.98] {
        for up in [3.0, 9.0, 15.0, 18.0, 27.0, 33.0, 42.0, 45.0] {
            for y in [30.0, 31.0, 40.0] {
                let e = Extents::new(up, 4.0, 10.0, 20.0);
                let l = line(LineKind::Through, LineStyle::Dashed, Weight { t, zero: false }, PLAIN, &e).unwrap();
                let LineShape::Dashes(d) = l.form(&run(0.0, y, 100.0)) else { panic!() };
                assert_eq!(d.y.floor(), y - up / 3.0, "太さ {t}・上 {up}");
            }
        }
    }
}

/// 太さに端数がある点線・破線（自動の太さなど）：並べ方と、中心の行の偶奇は、四捨五入した太さで決まり、描く太さは丸めない。
#[test]
fn dashes_of_fractional_weights() {
    let of = |style, size: f64, y: f64| dashes(style, line_weight(Thickness::Auto, size), &run(0.0, y, 100.0));
    // 2.6 px は 3 px の並べ方
    let d = of(LineStyle::Dotted, 26.0, 40.0);
    assert_eq!((d.on, d.period, d.count, d.t, d.y), (3.0, 6.0, 17, 2.6, 43.5));
    let d = of(LineStyle::Dashed, 26.0, 40.0);
    assert_eq!((d.on, d.count, d.t, d.y), (6.0, 11, 2.6, 43.5));
    // 2.4 px は 2 px
    let d = of(LineStyle::Dotted, 24.0, 40.0);
    assert_eq!((d.on, d.period, d.count, d.t, d.y), (2.0, 4.0, 25, 2.4, 43.0));
    // 1 px に足りない取り消し線の中心は、上の端（−16/3 − .35）から .5
    let thin = drawn(LineKind::Through, LineStyle::Dashed, line_weight(Thickness::Auto, 7.0));
    let LineShape::Dashes(d) = thin.form(&run(0.0, 40.25, 100.0)) else { panic!() };
    assert_eq!(d.y, 35.5);
    // 3.6 px は丸い点（4 px）。頭と間も 4 px の点として並べる
    let d = of(LineStyle::Dotted, 36.0, 40.0);
    assert_eq!((d.from, d.to, d.period, d.count, d.t), (2.0, 98.0, 8.0, 13, 3.6));
    assert!(of(LineStyle::Dotted, 36.0, 40.0).round && !of(LineStyle::Dotted, 34.0, 40.0).round);
    // 1 px に足りない線の中心は、1 px とみて寄せる：下線の上の端 1 ＋ .5
    assert_eq!([40.45, 40.55].map(|y| of(LineStyle::Dotted, 7.0, y).y), [41.5, 42.5]);
}

/// 棒・点の並びの、別の書き方：数は 2 から順に全部試し、目安との差を整数の掛け算だけで比べる（同じなら多い方）。
fn naive_dashes(dotted: bool, w: i128, long: i128) -> (f64, f64, u64, bool) {
    // (棒の長さ, 頭から次の頭, 数, 丸いか)
    let f = |a: i128, b: i128| a as f64 / b as f64;
    // 全体 `room` を k 個に分けた 1 つ分が `want` にいちばん近い k（room/k − want の大きさを、通分して比べる）
    let best = |room: &dyn Fn(i128) -> i128, want: i128, most: i128| {
        let mut found = 1i128;
        for k in 2..=most {
            if room(k) <= 0 {
                break;
            }
            let (new, old) = ((room(k) - want * k).abs() * found, (room(found) - want * found).abs() * k);
            if new <= old {
                found = k;
            }
        }
        found
    };
    if dotted && w <= 3 {
        return if long <= 2 * w {
            (long as f64, long as f64, 1, false)
        } else if long < 3 * w {
            (f(long, 3), f(2 * long, 3), 2, false)
        } else {
            (w as f64, 2.0 * w as f64, ((long + 2 * w - 1) / (2 * w)) as u64, false)
        };
    }
    if dotted {
        return match long {
            _ if long < 2 * w => (0.0, 2.0 * w as f64, 1, true),
            _ if long == 2 * w => (w as f64, 2.0 * w as f64, 1, true),
            _ => {
                let k = best(&|_| long - w, 2 * w, long);
                (0.0, f(long - w, k), k as u64 + 1, true)
            }
        };
    }
    let (on, off) = if w < 3 { (3 * w, 2 * w) } else { (2 * w, w) };
    if long <= 2 * on {
        return (long as f64, long as f64, 1, false);
    }
    if long < 2 * on + off {
        return (f(on * long, 2 * on + off), f((on + off) * long, 2 * on + off), 2, false);
    }
    // k は間の数
    let k = best(&|k| long - (k + 1) * on, off, long);
    (on as f64, f(long - (k + 1) * on, k) + on as f64, k as u64 + 1, false)
}

#[test]
fn dash_counts_match_a_full_search() {
    let mut twice = 0;
    for w in 1..=24i128 {
        for long in 1..=600i128 {
            for style in [LineStyle::Dotted, LineStyle::Dashed] {
                let d = dashes(style, px(w as f64), &run(7.0, 40.0, long as f64));
                let (on, period, count, round) = naive_dashes(style == LineStyle::Dotted, w, long);
                let said = format!("{style:?} 太さ {w}・長さ {long}：{d:?}・総当たり {on} {period} {count}");
                assert_eq!((d.count, d.round), (count, round), "{said}");
                assert!((d.on - on).abs() < 1e-9 && (d.period - period).abs() < 1e-9, "{said}");
                // 両端：1 本目は頭から、最後の 1 本は終わりまで（四角い点は、途中で切れてよい）
                let r = if round { w as f64 / 2.0 } else { 0.0 };
                assert_eq!(d.from, 7.0 + r, "{said}");
                let (from, to) = d.dash(d.count - 1);
                assert!(from < d.to || round, "{said}");
                let one = round && long < 2 * w;
                let end = if one { 7.0 + r } else { 7.0 + long as f64 - r };
                let cut = style == LineStyle::Dotted && w <= 3 && long >= 3 * w;
                if cut {
                    assert!(to <= end && to + 2.0 * w as f64 > end, "{said}");
                } else {
                    assert!((to - end).abs() < 1e-9 && to <= end, "{said}");
                }
                assert!(d.count as i128 <= long, "{said}");
                twice += u32::from(style == LineStyle::Dashed && w >= 3 && long == 6 * w && count == 2);
            }
        }
    }
    assert_eq!(twice, 22, "棒 3 つ分ちょうどの長さ");
}

/// 太さが 1 px 未満の点線・破線：0.5 px から上は 1 px の並びで細く、下は通しの薄い線（数が増えない）。0 の長さは通しの 1 px。中心は整数の行。
#[test]
fn thin_dashes() {
    let auto = |style, size: f64| dashes(style, line_weight(Thickness::Auto, size), &run(5.0, 40.0, 60.0));
    let d = auto(LineStyle::Dotted, 5.0);
    assert_eq!((d.t, d.on, d.period, d.count, d.y), (0.5, 1.0, 2.0, 30, 41.5));
    let d = auto(LineStyle::Dashed, 9.9);
    assert_eq!((d.t, d.on, d.y), (0.99, 3.0, 41.5));
    for size in [4.99, 3.0, 0.1, 1e-9, 1e-300] {
        let t = size / 10.0;
        let (dot, dash) = (auto(LineStyle::Dotted, size), auto(LineStyle::Dashed, size));
        assert_eq!((dot.count, dot.t, dot.y, dot.to), (1, t / 2.0, 41.0, 65.0));
        assert_eq!((dash.count, dash.t, dash.y, dash.on), (1, t * 3.0 / 5.0, 41.0, 60.0));
    }
    for style in [LineStyle::Dotted, LineStyle::Dashed] {
        let d = dashes(style, px(-2.0), &run(5.0, 40.0, 60.0));
        assert_eq!((d.count, d.t, d.y, d.round), (1, 1.0, 41.0, false));
    }
}

fn wave(w: Weight, r: &Run) -> Wave {
    let LineShape::Wave(v) = drawn(LineKind::Under, LineStyle::Wavy, w).form(r) else { panic!() };
    v
}

/// 波の周期・振れ・中心。1 px 未満は 1 px の形を細く、0 の長さは 1 px で。
#[test]
fn wave_form() {
    // 太さ 2：下線の上の端 1 ＋ ずれ 3 ＝ 4
    let v = wave(px(2.0), &run(5.4, 40.3, 60.0));
    assert_eq!((v.half, v.amp, v.y, v.t, v.from, v.to), (5.5, 7.5, 44.5, 2.0, 5.0 + 25.0 / 64.0, 65.0 + 25.0 / 64.0));
    let v = wave(line_weight(Thickness::Auto, 27.0), &run(5.4, 40.3, 60.0));
    // 太さ 2.7：floor(6.4) ＋ .5・floor(9.1) ＋ .5・half_up(40.296875 ＋ 2 ＋ 3.7) ＋ .5
    assert_eq!((v.half, v.amp, v.y, v.t), (6.5, 9.5, 46.5, 2.7));
    let v = wave(line_weight(Thickness::Auto, 3.0), &run(5.4, 40.0, 60.0));
    assert_eq!((v.half, v.amp, v.y, v.t), (3.5, 4.5, 42.5, 0.3));
    let v = wave(px(0.0), &run(5.4, 40.0, 60.0));
    assert_eq!((v.half, v.amp, v.y, v.t), (3.5, 4.5, 42.5, 1.0));
    // 取り消し線はずれない：−16/3 − 1 ＝ −6.33 → −6
    let LineShape::Wave(v) = drawn(LineKind::Through, LineStyle::Wavy, px(2.0)).form(&run(5.4, 40.0, 60.0)) else {
        panic!()
    };
    assert_eq!(v.y, 34.5);
}

/// 波の寄せ：画面の座標で四捨五入（頭は画素の境、中心は画素の真ん中）。
#[test]
fn wave_snapping() {
    let mut rng = ChaCha::from_u64(0x3a7e);
    for _ in 0..2000 {
        let mut u = || rng.below(64_000) as f64 / 640.0 - 50.0;
        let r = Run { across: by(u()), down: by(u()), ..run(u(), u(), u() + 60.0) };
        let v = wave(px(2.0), &r);
        let one_piece = |v: f64| (v - v.round()).abs() < 1e-9;
        assert!(one_piece(v.head + r.across.by) && one_piece(v.y + r.down.by - 0.5), "{r:?} {v:?}");
        let mid = r.y + 4.0;
        assert!((v.y - 0.5 - mid).abs() <= 0.5 + 1.0 / 64.0, "{r:?} {v:?}");
        let phase = |v: &Wave| (v.head - v.from).rem_euclid(2.0 * v.half);
        let p = phase(&v);
        assert!(p <= 0.5 + 1e-9 || p >= 11.0 - 0.5 - 1e-9, "{r:?} {v:?}");
        let row = wave(px(2.0), &Run { snap: WaveSnap::Row, ..r });
        assert_eq!(row.y, v.y);
        let off = wave(px(2.0), &Run { snap: WaveSnap::Off, ..r });
        assert!((off.y - 0.5 - mid).abs() <= 1.0 / 64.0);
        for v in [&row, &off] {
            let p = phase(v);
            assert!(p < 1e-9 || p > 11.0 - 1e-9);
        }
    }
    // ちょうど .5 は大きい方へ
    let v = wave(px(2.0), &Run { across: by(0.25), down: by(0.25), ..run(5.25, 40.25, 60.0) });
    assert_eq!((v.head + 2.0 * 5.5 + 0.25, v.y + 0.25), (6.0, 45.5));
    // 0 より小さい側でも、軸が画面と逆を向いていても、文字の側で大きい方（Chrome 159 の縦の 40 例。`m6-d1/waveflip.py`）
    for axis in [by, back] {
        let v = wave(px(2.0), &Run { across: axis(0.0), down: axis(-0.25), ..run(-5.5, -44.25, 60.0) });
        assert_eq!((v.head + 2.0 * 5.5, v.y - 0.25), (-5.0, -39.5));
    }
    // 切る升は、寄せる前の中心（40.59375 ＋ 4）から。振れ 7.5 × .2887 ＋ 1 ＝ 3.165
    let v = wave(px(2.0), &run(5.0, 40.6, 60.0));
    assert_eq!((v.top, v.bottom), (44.59375 - 3.0, 44.59375 + 4.0));
}

/// 周期の並びは、線の端（太さの分だけ外まで）を覆い、外に余らない。
#[test]
fn waves_cover_the_line() {
    let mut rng = ChaCha::from_u64(77);
    for _ in 0..3000 {
        let mut u = |n: u64| rng.below(n * 1000) as f64 / 1000.0;
        let (w, r) = (px(u(20)), run(u(50) - 25.0, 40.0, u(300) + 0.01));
        let v = wave(w, &r);
        let period = 2.0 * v.half;
        let end = v.head + v.count as f64 * period;
        assert!(v.head <= v.from - v.t && v.head + period > v.from - v.t - 1e-9, "{v:?}");
        assert!(end >= v.to + v.t - 1e-9 && end - period < v.to + v.t + 1e-9, "{v:?}");
        let [a, b, c, d] = v.cubic(1);
        assert_eq!([a.y, b.y, c.y, d.y], [v.y, v.y + v.amp, v.y - v.amp, v.y]);
        assert_eq!((a.x, d.x), (v.cubic(0)[3].x, v.cubic(2)[0].x));
        assert!((b.x - a.x - v.half).abs() < 1e-9 && b.x == c.x);
        // 切る升は、寄せる前の中心（40 ＋ 線の上の端 1 ＋ ずれ）のまわりで、曲線のいちばん遠い所に太さの半分を足したものを、整数に広げた範囲
        let far =
            (0..=4000).map(|k| cubic_at(a, b, c, d, f64::from(k) / 4000.0).y - v.y).fold(0.0, |m: f64, y| m.max(y));
        let area = LineShape::Wave(v).clip_area();
        assert_eq!((area.x0, area.x1, area.y0, area.y1), (v.from, v.to, v.top, v.bottom));
        let (up, down) = (v.y - 0.5 - v.top, v.bottom - v.y + 0.5);
        let reach = far + if w.zero { 0.0 } else { v.t / 2.0 };
        assert!(
            up.fract() == 0.0 && down == up + 1.0 && up + 0.5 >= reach - 1e-4 && up + 0.5 < reach + 1.0 + 1e-4,
            "{v:?}"
        );
    }
}

fn band(kind: LineKind, style: LineStyle, w: Weight, y: f64) -> (f64, f64) {
    let b = drawn(kind, style, w).band(y).unwrap();
    (b.lo, b.hi)
}

/// 帯：Chrome 159 で、四角の字と 1/4 px の棒の字から測った上下の端。
#[test]
fn bands() {
    use LineStyle::*;
    let auto = line_weight(Thickness::Auto, 20.0);
    for (style, w, want) in [
        (Solid, px(4.0), (2.5, 5.5)),
        (Solid, px(3.0), (2.5, 4.5)),
        (Solid, px(2.0), (1.5, 2.5)),
        // 1 点の高さ
        (Solid, px(1.0), (1.5, 1.5)),
        (Dotted, px(1.0), (1.0, 1.0)),
        (Dotted, px(0.0), (1.5, 1.5)),
        (Dashed, px(-3.0), (1.5, 1.5)),
        (Dotted, px(4.0), (2.5, 5.5)),
        (Dashed, auto, (1.5, 2.5)),
        // 点線・破線の帯は、四捨五入した太さから
        (Dotted, line_weight(Thickness::Auto, 26.0), (2.0, 4.0)),
        (Solid, line_weight(Thickness::Auto, 26.0), (2.5, 4.1)),
        // 波：0 の長さは、太さ 0 の波の帯（1 px の線で描いても）
        (Wavy, px(0.0), (1.5, 3.5)),
        (Wavy, px(1.0), (1.5, 5.5)),
        (Wavy, auto, (1.5, 7.5)),
        (Double, px(2.0), (1.5, 5.5)),
    ] {
        assert_eq!(band(LineKind::Under, style, w, 0.0), want, "{style:?} {w:?}");
        assert_eq!(band(LineKind::Under, style, w, 40.0), want, "{style:?} {w:?}");
    }
    // 上へ出る二重は、2 本を合わせた範囲
    assert_eq!(band(LineKind::Over, Double, px(2.0), 0.0), (-20.5, -16.5));
    // 実線は、小数のベースラインでも、そこから測れば同じ値。点線・破線は、整数の行に寄せた中心から
    assert_eq!(band(LineKind::Under, Solid, px(3.0), 40.3), (2.5, 4.5));
    let steady = |style| band(LineKind::Under, style, line_weight(Thickness::Auto, 27.0), 0.0);
    for y in [0.1, 40.3, 77.7, 1234.56, -9.9] {
        for style in [Solid, Double, Wavy] {
            let b = band(LineKind::Under, style, line_weight(Thickness::Auto, 27.0), y);
            assert_eq!([b.0.to_bits(), b.1.to_bits()], [steady(style).0.to_bits(), steady(style).1.to_bits()], "{y}");
        }
    }
    let (lo, hi) = band(LineKind::Under, Dotted, px(3.0), 40.75);
    assert!((40.75 + lo - 43.0).abs() < 1e-12 && (40.75 + hi - 45.0).abs() < 1e-12);
    for style in STYLES {
        assert!(drawn(LineKind::Through, style, px(2.0)).band(0.0).is_none());
    }
}

/// 後の線に残る行：上の端の行から、下の端の行まで（下の端がちょうど整数なら、その下の 1 行も）。平行移動の端数は、画面で数える。
#[test]
fn rows_left_for_later_lines() {
    let rows = |style, w: f64, y: f64, dy: f64| drawn(LineKind::Under, style, px(w)).rows(y, by(dy));
    assert_eq!(rows(LineStyle::Solid, 4.0, 50.0, 0.0), (52.0, 57.0));
    assert_eq!(rows(LineStyle::Solid, 4.0, 50.3, 0.0), (52.0, 57.0));
    assert_eq!(rows(LineStyle::Solid, 4.0, 50.0, 0.25), (51.75, 56.75));
    assert_eq!(rows(LineStyle::Double, 3.0, 50.0, 0.0), (52.0, 60.0));
    // 点線・破線は、途切れの帯と同じ中心から（7 px：上の端 54・中心 57・53.5〜60.5）
    assert_eq!(rows(LineStyle::Dashed, 7.0, 50.25, 0.0), (53.0, 61.0));
    assert_eq!(rows(LineStyle::Dotted, 4.0, 50.0, 0.0), (52.0, 57.0));
    // 波（2 px）：上の端 1 ＋ ずれ 3 の中心から、−3 と ＋4
    assert_eq!(rows(LineStyle::Wavy, 2.0, 50.0, 0.0), (51.0, 59.0));
    // 字の下が画面の上か左を向けば、画面で大きい方の端は、線の上の端
    let turned = |y, dy| drawn(LineKind::Under, LineStyle::Solid, px(4.0)).rows(y, back(dy));
    assert_eq!(
        (turned(50.0, 0.0), turned(50.0, 0.25), turned(50.25, 0.0)),
        ((51.0, 56.0), (51.75, 56.75), (52.0, 57.0))
    );
    // 1 px より細い線は、1 px とみる（8 px の字の自動の太さ ＝ .8 px）
    let thin = drawn(LineKind::Under, LineStyle::Solid, line_weight(Thickness::Auto, 8.0));
    assert_eq!((thin.rows(40.0, by(0.0)), thin.rows(40.0, back(0.0))), ((41.0, 43.0), (40.0, 42.0)));
}

/// 切れ目：余白は太さ（13 px まで。字を伸ばせば一緒に伸びる）、画面の画素へ四捨五入。
#[test]
fn gaps() {
    let ink = InkSpan { left: 14.0, right: 24.0 };
    let gap = |w, x, stretch, dx: Option<f64>| {
        let g = drawn(LineKind::Under, LineStyle::Solid, w).gap(ink, x, 0.0, stretch, dx.map(by)).unwrap();
        (g.from, g.to)
    };
    assert_eq!(gap(px(4.0), 16.0, 1.0, Some(0.0)), (26.0, 44.0));
    assert_eq!(gap(px(4.0), 16.5, 1.0, Some(0.0)), (27.0, 45.0));
    assert_eq!(gap(px(4.0), 16.49, 1.0, Some(0.0)), (26.0, 44.0));
    assert_eq!(gap(px(4.0), 16.25, 1.0, Some(0.25)), (26.75, 44.75));
    assert_eq!(gap(px(4.0), 16.25, 1.0, None), (26.25, 44.25));
    assert_eq!(gap(px(13.0), 16.0, 1.0, Some(0.0)), (17.0, 53.0));
    assert_eq!(gap(px(40.0), 16.0, 1.0, Some(0.0)), (17.0, 53.0));
    assert_eq!(gap(px(4.0), 16.0, 1.5, Some(0.0)), (24.0, 46.0));
    assert_eq!(gap(px(4.0), 16.0, -1.5, Some(0.0)), (24.0, 46.0));
    // 上限は、伸ばす前の太さに掛かる
    assert_eq!((gap(px(40.0), 16.0, 1.5, None), gap(px(10.0), 16.0, 1.5, None)), ((10.5, 59.5), (15.0, 55.0)));
    // ちょうど .5 は、画面で大きい方へ（0 より小さい側でも）。軸が逆を向けば、文字の側では小さい方
    assert_eq!(gap(px(4.0), -36.5, 1.0, Some(0.0)), (-26.0, -8.0));
    let turned =
        |x, dx| drawn(LineKind::Under, LineStyle::Solid, px(4.0)).gap(ink, x, 0.0, 1.0, Some(back(dx))).unwrap();
    assert_eq!(turned(16.5, 0.0), Gap { from: 26.0, to: 44.0 });
    assert_eq!(turned(16.51, 0.0), Gap { from: 26.0, to: 44.0 });
    assert_eq!(turned(16.52, 0.0), Gap { from: 27.0, to: 45.0 });
    assert_eq!(turned(-36.25, -0.25), Gap { from: -26.75, to: -8.75 });
    assert_eq!(gap(line_weight(Thickness::Auto, 27.0), 16.0, 1.0, None), (27.3, 42.7));
    // 余白 0 と、幅のない墨：切れ目なし
    let line = drawn(LineKind::Under, LineStyle::Dotted, px(0.0));
    assert_eq!(line.gap(InkSpan { left: 5.0, right: 5.0 }, 0.0, 0.0, 1.0, Some(by(0.0))), None);
    assert_eq!(line.gap(ink, 0.0, 0.0, 1.0, Some(by(0.0))), Some(Gap { from: 14.0, to: 24.0 }));
    // 線の頭は 1/64 px へ切り捨て、そこからの送りの和は丸めない
    assert_eq!(line.gap(ink, 0.51, 0.0, 1.0, None), Some(Gap { from: 14.5, to: 24.5 }));
    assert_eq!(line.gap(ink, 0.499, 0.01, 1.0, Some(by(0.0))), Some(Gap { from: 14.0, to: 24.0 }));
    assert_eq!(line.gap(ink, -0.51, 0.25, 1.0, None), Some(Gap { from: 13.75, to: 23.75 }));
}

/// どの種類の線も、頭とベースラインは 1/64 px へ（0 の側へ）切り捨て、長さは切り上げる（`m6-d1/frac.py`・`fracx.py`：実線の縁の濃さ 700 例）。
#[test]
fn ends_sit_on_the_grid() {
    let bars = |x, y, len| match drawn(LineKind::Under, LineStyle::Solid, px(2.0)).form(&run(x, y, len)) {
        LineShape::Bars(b) => (b.from, b.to, b.top - 1.0),
        other => panic!("{other:?}"),
    };
    assert_eq!(bars(1.51, 40.99, 10.01), (1.5, 1.5 + 10.0 + 1.0 / 64.0, 40.0 + 63.0 / 64.0));
    assert_eq!(bars(-1.51, -40.99, 10.0), (-1.5, 8.5, -40.0 - 63.0 / 64.0));
    // 送りの和は、f32 にしてから切り上げる（f32 で落ちる端数では、1 目盛り伸びない）
    assert_eq!(bars(0.0, 0.0, 100.0 + 1e-7).1, 100.0);
    assert_eq!(bars(0.0, 0.0, 100.0 + 1e-5).1, 100.0 + 1.0 / 64.0);
    // 帯と、残る行も、升に載せた高さから
    for style in STYLES {
        let l = drawn(LineKind::Under, style, px(3.0));
        for dy in [0.3, 0.012] {
            assert_eq!(
                (l.band(40.99), l.rows(40.99, by(dy))),
                (l.band(40.984_375), l.rows(40.984_375, by(dy))),
                "{style:?}"
            );
        }
        assert_eq!(l.form(&run(3.99, 40.99, 50.99)), l.form(&run(3.984_375, 40.984_375, 51.0)), "{style:?}");
    }
}

/// SVG の道のデータ（上が正の書体の座標でなく、下が正の px）の墨。
fn ink_of(d: &str, lo: f64, hi: f64) -> Option<(f64, f64)> {
    let b = free();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    path_data(d.as_bytes(), &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    ink(path, &ID, Band { lo, hi }, 0.0, &b).unwrap().map(|i| (i.left, i.right))
}

/// 合成の太字：帯と左右を、太らせる幅の半分だけ広げる（負と NaN は 0）。
#[test]
fn ink_grows_with_the_bold() {
    let b = free();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    path_data(b"M2 0H6V4H2Z", &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let of = |lo, hi, grow| ink(path, &ID, Band { lo, hi }, grow, &b).unwrap().map(|i| (i.left, i.right));
    let at = |lo, grow| of(lo, 9.0, grow);
    assert_eq!((at(3.0, 0.0), at(3.0, 0.5)), (Some((2.0, 6.0)), Some((1.5, 6.5))));
    // 下の端（4）より下の帯は、広げて届くときだけ切る
    assert_eq!((at(4.25, 0.0), at(4.25, 0.125), at(4.25, 0.5)), (None, None, Some((1.5, 6.5))));
    // 上の端（0）より上の帯も同じ
    assert_eq!((of(-9.0, -0.25, 0.125), of(-9.0, -0.25, 0.5)), (None, Some((1.5, 6.5))));
    assert_eq!((at(3.0, -0.5), at(3.0, f64::NAN)), (at(3.0, 0.0), at(3.0, 0.0)));
    let far = at(3.0, f64::INFINITY).unwrap();
    assert!(far.0.is_finite() && far.1.is_finite());
}

/// 帯の端に触れる字（Chrome 159 で測った組。`m6-d1/edge.py`〜`edge3.py`）。
#[test]
fn ink_at_the_edges_of_the_band() {
    let of = |d: &str| ink_of(d, 2.5, 5.5);
    // 通り抜ける・中だけ・ちょうど帯と同じ
    assert_eq!(of("M20 -5H30V13H20Z"), Some((20.0, 30.0)));
    assert_eq!(of("M20 3H30V4H20Z"), Some((20.0, 30.0)));
    assert_eq!(of("M20 2.5H30V5.5H20Z"), Some((20.0, 30.0)));
    assert_eq!(of("M20 2.5H30V3H20Z"), Some((20.0, 30.0)));
    // 外から触れるだけの 1 つの形：始めの点で触れる所は 1 つなので、幅がない
    for d in ["M20 5.5H30V13H20Z", "M20 -5H30V2.5H20Z", "M25 5.5L30 13H20Z", "M25 2.5L20 -5H30Z"] {
        assert_eq!(of(d), None, "{d}");
        assert_eq!(ink_of(d, 5.5, 5.5), None);
        assert_eq!(ink_of(d, 2.5, 2.5), None);
    }
    // 足が 2 本触れれば、触れるだけでも切る（Courier New の太字 16 px の「#」）
    assert_eq!(of("M20 -5H22V2.5H20Z M28 -5H30V2.5H28Z"), Some((20.0, 28.0)));
    // 帯の上と下に分かれた字の、帯の中に落ちた点 1 つ（Palatino 24 px の「ș」の、曲線の外の制御点）
    assert_eq!(of("M20 -5H30V2H20Z M22 13L25 3L28 13Z"), Some((24.25, 25.75)));
    assert_eq!(of("M20 -5H30V2H20Z M22 13Q25 3 28 13Z"), None);
    assert_eq!(of("M20 5.375H30V13H20Z"), Some((20.0, 30.0)));
    // 帯の上と下に分かれた字（間を何も通らない）
    assert_eq!(of("M20 -5H30V2H20Z M22 6H28V9H22Z"), None);
    // ほかに通り抜ける棒があれば、触れる線も、始めの点で触れる方だけ数える
    let bar = "M10 -5V13H15V-5Z ";
    assert_eq!(of(&format!("{bar}M30 13V5.5H35V13Z")), Some((10.0, 35.0)));
    assert_eq!(of(&format!("{bar}M35 13V5.5H30V13Z")), Some((10.0, 30.0)));
    assert_eq!(of(&format!("{bar}M32 5.5L35 13H30Z")), Some((10.0, 32.0)));
    // 1 点の帯
    assert_eq!(ink_of("M20 -5L30 13L40 -5Z", 4.0, 4.0), Some((25.0, 35.0)));
}

/// 曲線が帯の端にちょうど触れる・ちょうどそこで始まる・終わる。
#[test]
fn ink_of_curves_at_the_edges() {
    // 2 次の根：触れる（重なる根）・始めの点（0）・終わりの点（1 は次の線の始めで数える）・まっすぐ横
    assert_eq!(quad_roots(1.0, -1.0, 0.25), [Some(0.5), Some(0.5)]);
    assert_eq!(quad_roots(1.0, 0.0, 0.0), [Some(0.0), None]);
    assert_eq!(quad_roots(0.0, 0.0, 0.0), [None, None]);
    assert_eq!(quad_roots(1.0, 0.0, -1.0), [None, None]);
    assert_eq!(quad_roots(0.0, 2.0, -1.0), [None, Some(0.5)]);
    assert_eq!(quad_roots(1.0, 0.0, 1.0), [None, None]);
    // 帯の上の端 (9, 2.5) から外へ出る 3 次曲線：始めの点を数える（前の線は、終わりの点を数えない）
    assert_eq!(ink_of("M20 4H12V3L9 2.5C8 1 7 -3 20 -5Z", 2.5, 5.5), Some((9.0, 20.0)));
    assert_eq!(ink_of("M20 4H12V3L9 2.5Q8 -3 20 -5Z", 2.5, 5.5), Some((9.0, 20.0)));
    // 帯の下の端で終わる曲線は、終わりの点も数える（続きが縁に沿う線なら、そこを始めの点に持つ線がない）。直線は始めの点だけ
    for d in ["M20 9Q22 8 24 5.5H30V9Z", "M20 9C21 8 22 7 24 5.5H30V9Z"] {
        assert_eq!(ink_of(d, 2.5, 5.5), Some((24.0, 30.0)), "{d}");
    }
    assert_eq!(ink_of("M20 9L24 5.5H30V9Z", 2.5, 5.5), None);
    // 3 次曲線の頂点がちょうど触れる（1 つなら幅がない）
    let bowl = |x: i32| format!("M{x} 9C{x} 4 {0} 4 {0} 9Z", x + 8);
    assert_eq!(ink_of(&bowl(0), 5.25, 5.25), None);
    assert_eq!(ink_of(&format!("{}{}", bowl(0), bowl(20)), 5.25, 5.25), Some((4.0, 24.0)));
    // 終わりの点で触れるだけの曲線：式で解いた交わりが同じ点からわずかにずれても、幅とみない
    let mut rng = ChaCha::from_u64(77);
    for _ in 0..2000 {
        let mut n = || rng.below(9000) as f64 / 700.0;
        let (x0, x1, x2, x3) = (n(), n(), n(), n());
        let (y0, y1, y2) = (5.6 + n(), 5.6 + n(), 5.6 + n());
        for d in [
            format!("M{x0} {y0}Q{x1} {y1} {x2} 5.5L{x3} 20Z"),
            format!("M{x0} {y0}C{x1} {y1} {x3} {y2} {x2} 5.5L{x3} 20Z"),
        ] {
            assert_eq!(ink_of(&d, 2.5, 5.5), None, "{d}");
        }
    }
    // 縁に沿ってまっすぐ横に走る曲線は数えない
    assert_eq!(ink_of("M20 9L24 5.5Q27 5.5 30 5.5L35 9Z", 2.5, 5.5), None);
    assert_eq!(ink_of("M20 9L24 5.5C26 5.5 28 5.5 30 5.5L35 9Z", 2.5, 5.5), None);
}

/// 帯の中の制御点は、曲線の上になくても数える。ただし、当たった点が 1 つだけなら幅がないので切らない。
#[test]
fn ink_counts_control_points() {
    // 頂点は −0.75 で帯の外、制御点は帯の中
    let arch = "M15 -5Q25 3.5 35 -5Z";
    assert_eq!(ink_of(arch, 2.5, 5.5), None);
    // 制御点が 2 つなら、曲線が帯に入らなくても切る
    assert_eq!(ink_of(&format!("{arch}M45 -5Q55 3.5 65 -5Z"), 2.5, 5.5), Some((25.0, 55.0)));
    // 通り抜ける棒があれば、制御点の x まで広がる
    assert_eq!(ink_of(&format!("M10 -5V13H15V-5Z {arch}"), 2.5, 5.5), Some((10.0, 25.0)));
    // 頂点が帯の中で、制御点は外：帯の端を横切る 2 点だけ（いちばん左の極の x は数えない）
    let Some((left, right)) = ink_of("M20 -5Q4 4 20 13Z", 2.5, 5.5) else { panic!() };
    assert_eq!(right, 20.0);
    let t = (2.5 + 5.0) / 18.0;
    let x = |t: f64| 20.0 * (1.0 - t) * (1.0 - t) + 8.0 * t * (1.0 - t) + 20.0 * t * t;
    // 制御点 (4, 4) は帯の中なので、そこまで
    assert_eq!(left, 4.0);
    let Some((left, _)) = ink_of("M20 -5Q4 -4 20 13Z", 2.5, 5.5) else { panic!() };
    assert!(left > 4.0 && left < x(t) + 1.0);
}

/// 乱数の輪郭を、細かく刻んだ線と、制御点の決めをそのまま書いた計算と照らす。
#[test]
fn ink_matches_a_fine_walk() {
    let mut rng = ChaCha::from_u64(0x1234);
    let (mut some, mut none) = (0, 0);
    for case in 0..1500 {
        let b = free();
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        let mut p = || Point::new(rng.below(4000) as f64 / 100.0, rng.below(4000) as f64 / 100.0 - 20.0);
        let mut points = Vec::new();
        for _ in 0..4 {
            points.push(p());
        }
        let kinds: Vec<u64> = (0..2 + case % 5).map(|_| rng.below(3)).collect();
        let mut p = || Point::new(rng.below(4000) as f64 / 100.0, rng.below(4000) as f64 / 100.0 - 20.0);
        {
            let mut w = PathWriter::new(&mut verbs, &mut coords);
            w.move_to(points[0]).unwrap();
            for k in &kinds {
                match k {
                    0 => w.line_to(p()).unwrap(),
                    1 => w.quad_to(p(), p()).unwrap(),
                    _ => w.cubic_to(p(), p(), p()).unwrap(),
                }
            }
            w.close().unwrap();
        }
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let lo = rng.below(120) as f64 / 10.0 - 4.0;
        let hi = if case % 4 == 0 { lo } else { lo + rng.below(80) as f64 / 10.0 };
        // 上が正の 1 em の座標から、縮めて裏返す
        let t = Transform { a: 0.5, b: 0.0, c: 0.125, d: -0.25, e: 1.0, f: 2.0 };
        let got = ink(path, &t, Band { lo, hi }, 0.0, &b).unwrap();
        let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut hit = |x: f64| {
            left = left.min(x);
            right = right.max(x);
        };
        for seg in path.segments() {
            let seg = geom::transform_seg(&seg, &t);
            let at = |k: f64| match seg {
                PathSeg::Line(a, b) | PathSeg::Close(a, b) => Point::new(a.x + k * (b.x - a.x), a.y + k * (b.y - a.y)),
                PathSeg::Quad(a, b, c) => quad_at(a, b, c, k),
                PathSeg::Cubic(a, b, c, d) => cubic_at(a, b, c, d, k),
                _ => Point::new(0.0, 1e9),
            };
            let controls = match seg {
                PathSeg::Line(a, b) | PathSeg::Close(a, b) => vec![a, b],
                PathSeg::Quad(a, b, c) => vec![a, b, c],
                PathSeg::Cubic(a, b, c, d) => vec![a, b, c, d],
                _ => vec![],
            };
            for q in controls {
                if q.y > lo && q.y < hi {
                    hit(q.x);
                }
            }
            const N: u32 = 4000;
            let mut last = at(0.0);
            for k in 1..=N {
                let q = at(f64::from(k) / f64::from(N));
                for y in [lo, hi] {
                    if (last.y < y) != (q.y < y) {
                        hit(last.x + (q.x - last.x) * (y - last.y) / (q.y - last.y));
                    }
                }
                last = q;
            }
        }
        match got {
            Some(i) => {
                some += 1;
                assert!(i.left < i.right, "{case} {i:?}");
                assert!((i.left - left).abs() < 2e-2 && (i.right - right).abs() < 2e-2, "{case} {i:?} {left} {right}");
            }
            None => {
                none += 1;
                assert!(right - left < 2e-2, "{case} {lo} {hi} {left} {right}");
            }
        }
    }
    assert!(some > 800 && none > 100, "{some} {none}");
}

/// 3 次曲線の交わりは、縦に行って戻る曲線でも落とさない。
#[test]
fn ink_of_a_folding_cubic() {
    // 縦に S の字：3 度横切る
    let d = "M0 -5C10 30 20 -30 30 5";
    let (left, right) = ink_of(d, 0.0, 0.0).unwrap();
    let b = free();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    path_data(d.as_bytes(), &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
    let PathSeg::Cubic(p, q, r, s) =
        (PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() }).segments().nth(1).unwrap()
    else {
        panic!()
    };
    let y = |x: f64| cubic_at(p, q, r, s, x / 30.0).y;
    assert!(y(left).abs() < 1e-6 && y(right).abs() < 1e-6);
    assert!(left < 10.0 && right > 20.0);
}

/// 残る所：升目に書いた絵と同じで、重ならず、上から下・左から右の順。
#[test]
fn keep_matches_a_grid() {
    let mut rng = ChaCha::from_u64(9);
    for case in 0..3000 {
        let mut n = |m: u64| rng.below(m) as f64;
        let (x0, y0) = (n(5), n(5));
        let area = Rect { x0, y0, x1: x0 + n(20), y1: y0 + n(12) };
        let lines: Vec<(f64, f64)> = (0..case % 4).map(|_| (n(18) - 2.0, n(18))).collect();
        let cuts: Vec<InkCut> = (0..n(9) as usize)
            .map(|_| {
                let from = n(26) - 2.0;
                let gap = Gap { from, to: from + n(7) };
                let row = n(lines.len() as u64 + 1) as usize;
                InkCut::new(gap, lines.get(row).copied())
            })
            .collect();
        let b = free();
        let mut out = MVec::new(&b);
        out.push(Rect::EMPTY).unwrap();
        let before = (b.work(), b.bytes());
        keep_rects(area, &cuts, &mut out, &b).unwrap();
        let (work, bytes) = keep_cost(cuts.len() as u64, lines.len() as u64);
        assert!(b.work() - before.0 <= work && b.peak() - before.1 <= bytes, "{case}");
        let mut grid = vec![[0u32; 40]; 40];
        for r in out.as_slice() {
            assert!(r.has_area(), "{case} {r:?}");
            for row in &mut grid[r.y0 as usize..r.y1 as usize] {
                for v in &mut row[r.x0 as usize..r.x1 as usize] {
                    *v += 1;
                }
            }
        }
        for (y, row) in grid.iter().enumerate() {
            for (x, &v) in row.iter().enumerate() {
                let (x, y) = (x as f64, y as f64);
                let inside = x >= area.x0 && x < area.x1 && y >= area.y0 && y < area.y1;
                let cut = cuts.iter().any(|c| x >= c.from && x < c.to && y >= c.top && y < c.bottom);
                assert_eq!(v, u32::from(inside && !cut), "{case} {x} {y} {area:?} {cuts:?}");
            }
        }
        let order = |r: &Rect| (r.y0, r.x0);
        assert!(out.as_slice().windows(2).all(|w| order(&w[0]) < order(&w[1])), "{case}");
    }
}

/// 外の線の行が 1 つずつ狭まる入れ子では、行の組が `2 × 組 ＋ 1` まで増え、手間が [`keep_cost`] に近づく。
#[test]
fn keep_cost_of_nested_rows() {
    for n in [1u64, 4, 16, 60] {
        let area = Rect { x0: -1.0, y0: 0.0, x1: 10.0 * n as f64, y1: 200.0 };
        let cuts: Vec<InkCut> = (0..n)
            .map(|k| {
                let from = 10.0 * k as f64;
                InkCut::new(Gap { from, to: from + 5.0 }, Some((1.0 + k as f64, 199.0 - k as f64)))
            })
            .collect();
        let b = free();
        let mut out = MVec::new(&b);
        keep_rects(area, &cuts, &mut out, &b).unwrap();
        // 切れ目が 1 つずつ増えて減る行の組：1 ＋ 2 ＋ … ＋ (n ＋ 1) ＋ … ＋ 2 ＋ 1 個
        assert_eq!(out.len() as u64, (n + 1) * (n + 1), "{n}");
        let (work, bytes) = keep_cost(n, n);
        assert!(b.work() <= work && b.peak() <= bytes, "{n}：{} ≤ {work}、{} ≤ {bytes}", b.work(), b.peak());
    }
}

/// 行の組が 1 つで切れ目が多い線：始まりがばらばらでも、並べ替えと境の分まで [`keep_cost`] の内。
#[test]
fn keep_cost_of_many_cuts() {
    for n in [32u64, 64, 1000, 4096] {
        let area = Rect { x0: -1.0, y0: 0.0, x1: 10.0 * n as f64, y1: 200.0 };
        // 2 で割り切れない歩幅で、全部の位置を 1 度ずつ回る
        let step = 2 * (n / 3) + 1;
        let cuts: Vec<InkCut> = (0..n)
            .map(|k| 10.0 * ((k * step) % n) as f64)
            .map(|from| InkCut::new(Gap { from, to: from + 5.0 }, Some((1.0, 199.0))))
            .collect();
        let b = free();
        let mut out = MVec::new(&b);
        keep_rects(area, &cuts, &mut out, &b).unwrap();
        let (work, bytes) = keep_cost(n, 1);
        assert!(b.work() <= work && b.peak() <= bytes, "{n}：{} ≤ {work}、{} ≤ {bytes}", b.work(), b.peak());
        // 緩すぎない
        assert!(b.work() * 2 > work, "{n}：{} と {work}", b.work());
    }
}

/// 払いの値そのもの：払い忘れた所があれば、ここで減る（見積もりとの大小だけでは見つからない）。
#[test]
fn work_is_paid_everywhere() {
    let b = free();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    let mut w = PathWriter::new(&mut verbs, &mut coords);
    w.move_to(Point::new(0.0, 0.0)).unwrap();
    w.line_to(Point::new(9.0, 8.0)).unwrap();
    w.quad_to(Point::new(4.0, 12.0), Point::new(3.0, 1.0)).unwrap();
    w.cubic_to(Point::new(2.0, 9.0), Point::new(1.0, -9.0), Point::new(-1.0, 6.0)).unwrap();
    w.close().unwrap();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let before = b.work();
    ink(path, &Transform::IDENTITY, Band { lo: 2.0, hi: 4.0 }, 0.0, &b).unwrap();
    assert_eq!(b.work() - before, 1584, "墨");
    let cut = |from: f64, rows| InkCut::new(Gap { from, to: from + 2.0 }, rows);
    let cuts = [cut(1.0, None), cut(5.0, Some((2.0, 4.0))), cut(9.0, Some((3.0, 6.0))), cut(4.0, Some((50.0, 60.0)))];
    let mut out = MVec::new(&b);
    let before = b.work();
    keep_rects(Rect { x0: 0.0, y0: 0.0, x1: 20.0, y1: 10.0 }, &cuts, &mut out, &b).unwrap();
    assert_eq!(b.work() - before, 800, "残す矩形");
    // 全部が覆われて、矩形を 1 つも書かない
    let cuts: Vec<InkCut> = (0..8).map(|_| InkCut::new(Gap { from: -1.0, to: 30.0 }, None)).collect();
    let before = b.work();
    keep_rects(Rect { x0: 0.0, y0: 0.0, x1: 20.0, y1: 10.0 }, &cuts, &mut out, &b).unwrap();
    assert!(out.is_empty());
    assert_eq!(b.work() - before, 546, "書かない");
}

/// 桁の大きな位置でも、点の数は長さに見合う（足し算の丸めで、長さが伸びない）。半分にすると 0 になる太さは 0 とみる。
#[test]
fn counts_do_not_grow_with_the_position() {
    let two = |n: i32| f64::from_bits(((1023 + n) as u64) << 52);
    let l = drawn(LineKind::Under, LineStyle::Dotted, px(1.0));
    for (x, lead, len) in [(two(60), 0.0, 129.0), (0.0, -two(60), 129.0), (two(70), 0.0, 131_073.0), (0.0, 0.0, 129.0)]
    {
        let shape = l.form(&Run { lead, ..run(x, 40.0, len) });
        assert!(shape.count() as f64 <= len / 2.0 + 1.0, "{x} {lead} {len}：{}", shape.count());
        let waves = drawn(LineKind::Under, LineStyle::Wavy, px(1.0)).form(&run(x, 40.0, len)).count();
        assert!(waves as f64 <= len / 7.0 + 3.0, "{x} {len}：{waves}");
    }
    // 二重は 2 本
    let bars = |style| drawn(LineKind::Under, style, px(1.0)).form(&run(0.0, 40.0, 9.0)).count();
    assert_eq!((bars(LineStyle::Solid), bars(LineStyle::Double)), (1, 2));
    // 整数の升に載せると長さが 0 になる点線・破線は、描かない
    for style in [LineStyle::Dotted, LineStyle::Dashed] {
        assert_eq!(drawn(LineKind::Under, style, px(1.0)).form(&run(0.25, 40.0, 0.5)), LineShape::Empty);
    }
    assert_eq!(line_weight(Thickness::FromFont(5e-324), 20.0), Weight { t: 0.0, zero: false });
}

/// 途切れない文字の表は昇順で重ならず、C が先に測った字と合う。
#[test]
fn uncut_characters() {
    use noskip::uncut;
    for c in "/\\_漢字かナ한ㄅＡ１、。「」①⑳㍿Ⅲ†‡‰※℃★♪😀🈂𠀀𮯠\u{1b170}\u{ff1d}\u{fe30}".chars()
    {
        assert!(uncut(c), "{c:?} U+{:04X}", u32::from(c));
    }
    let kept = "aZ0.,;:()[]{}|-+=~^\"'`<>!?@#$%&*éßΩяאبกक→←…–—“”·\u{ff0d}\u{ff1b}\u{ff1c}\u{ff1e}\u{a000}\u{fe13}𐀀𝐀𒀀\u{30000}\u{e000}\u{10ffff}\0";
    for c in kept.chars() {
        assert!(!uncut(c), "{c:?} U+{:04X}", u32::from(c));
    }
    let set: Vec<bool> = (0..0x11_0000u32).map(|c| char::from_u32(c).is_some_and(uncut)).collect();
    let edges = set.windows(2).filter(|w| w[0] != w[1]).count();
    assert_eq!(edges, 2 * noskip::RANGES, "範囲が、つながるか重なっている");
    assert_eq!(cost::UNCUT_CHAR, cost::search(noskip::RANGES as u64));
    assert_eq!(set.iter().filter(|&&x| x).count(), 116_915);
}

/// 覚えの鍵は、帯の値が同じなら同じ（0 の符号を分けない）。
#[test]
fn ink_keys() {
    let key = |lo, hi| InkKey::new(3, 4, Band { lo, hi });
    assert_eq!(key(0.0, 1.0), key(-0.0, 1.0));
    assert!(key(0.0, 1.0) != key(0.0, 1.5) && key(0.5, 1.0) != key(0.25, 1.0));
    assert!(InkKey::new(3, 5, Band { lo: 0.0, hi: 1.0 }) != key(0.0, 1.0));
}

/// どんな値でも、答えは有限で、数は長さで決まる（太さが小さくなっても増えない）。
#[test]
fn wild_values_stay_finite() {
    let good = |r: Rect| r.all_finite() && r.x0 <= r.x1 && r.y0 <= r.y1;
    let b = free();
    for a in WILD {
        for c in WILD {
            assert!(from_font(Some(5), 7, a, c).is_finite() && from_font(None, 7, a, c).is_finite());
            for th in [Thickness::Auto, Thickness::FromFont(a), Thickness::Length(a), Thickness::Percent(a)] {
                let w = line_weight(th, c);
                assert!(w.t.is_finite() && w.t >= 0.0);
                for (i, kind) in KINDS.into_iter().enumerate() {
                    for style in STYLES {
                        let rule = [PLAIN, LineRule::Central { above: true }, LineRule::Central { above: false }][i];
                        let Some(l) = line(kind, style, w, rule, &Extents::new(c, a, c, a)) else { continue };
                        for y in [40.0, a, c] {
                            let r = Run { lead: y, across: by(a), down: back(c), ..run(a, y, c) };
                            let shape = l.form(&r);
                            if shape != LineShape::Empty {
                                assert!(good(shape.clip_area()), "{l:?} {r:?} {shape:?}");
                            }
                            // 点は 2 px に 1 つ、波は 7 px に 1 つまで
                            let long = math::max(bounded(c), 0.0);
                            let least = if style == LineStyle::Wavy { 7.0 } else { 2.0 };
                            assert!(shape.count() as f64 <= long / least * 1.001 + 4.0, "{l:?} {r:?} {shape:?}");
                            let (top, bottom) = l.rows(y, Axis { by: a, back: i == 1 });
                            assert!(top.is_finite() && bottom.is_finite() && top <= bottom);
                            let Some(band) = l.band(y) else { continue };
                            assert!(band.lo.is_finite() && band.hi.is_finite() && band.lo <= band.hi, "{band:?}");
                            if let Some(g) = l.gap(
                                InkSpan { left: -bounded(a).abs(), right: 3.0 },
                                c,
                                y,
                                a,
                                Some(Axis { by: c, back: i == 1 }),
                            ) {
                                assert!(g.from.is_finite() && g.to.is_finite());
                                let mut out = MVec::new(&b);
                                let cuts = [InkCut::new(g, None), InkCut::new(g, Some((top, bottom)))];
                                if shape != LineShape::Empty {
                                    keep_rects(shape.clip_area(), &cuts, &mut out, &b).unwrap();
                                }
                                assert!(out.as_slice().iter().all(|r| good(*r)));
                            }
                        }
                    }
                }
            }
        }
    }
}

/// 墨の手間は式の内。払いは 1 度に中止の間隔より小さい。NaN・大きな変形でも、答えは有限。
#[test]
fn ink_cost_and_wild_transforms() {
    let mut rng = ChaCha::from_u64(5);
    for case in 0..400 {
        let b = free();
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        let p = |rng: &mut ChaCha| Point::new(rng.unit_f64(), rng.unit_f64());
        let cubics = rng.below(60);
        {
            let mut w = PathWriter::new(&mut verbs, &mut coords);
            w.move_to(Point::new(0.0, 0.0)).unwrap();
            for _ in 0..cubics {
                w.cubic_to(p(&mut rng), p(&mut rng), p(&mut rng)).unwrap();
            }
            w.close().unwrap();
        }
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let wild = |rng: &mut ChaCha| WILD[rng.below(WILD.len() as u64) as usize];
        let t = if case % 2 == 0 {
            ID
        } else {
            Transform { a: wild(&mut rng), b: 0.0, c: wild(&mut rng), d: wild(&mut rng), e: 0.0, f: wild(&mut rng) }
        };
        let c = free();
        let lo = rng.unit_f64();
        let got = ink(path, &t, Band { lo, hi: lo + 0.2 * rng.unit_f64() }, 0.0, &c).unwrap();
        assert!(c.work() <= ink_cost(verbs.len() as u64, cubics) && c.max_spend() < CANCEL_INTERVAL);
        assert!(got.is_none_or(|i| i.left.is_finite() && i.right.is_finite() && i.left <= i.right));
    }
    // 上限は、大きすぎない：3 度折り返す曲線で、払うのは式の半分より多い
    let d = "M0 0C0.1 3 0.2 -2 1 1";
    let b = free();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    path_data(d.as_bytes(), &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
    let c = free();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    ink(path, &ID, Band { lo: 0.45, hi: 0.55 }, 0.0, &c).unwrap();
    assert!(c.work() * 2 > ink_cost(2, 1), "{} {}", c.work(), ink_cost(2, 1));
}

/// 文字の大きさと倍率は f32 で掛けてから 1/10 にする。
#[test]
fn auto_weight_from_screen_px() {
    assert_eq!(line_weight(Thickness::Auto, screen_px(16.1, 1.1)).t, f64::from(16.1f32 * 1.1f32) / 10.0);
}

/// 答えのダイジェスト（FNV-1a）：基準線の置き場・線の形・帯・墨・切れ目・残る矩形。どのターゲット・どのビルドの設定でも同じ値
/// （determinism.md §1.1）。変わったら、値が変わっている。
#[test]
fn digest_is_the_same_everywhere() {
    use crate::text::baseline::{Placing, Shift, Shifts, x_height};
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    let mut put = |v: f64| {
        for b in v.to_bits().to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
        }
    };
    let baselines = [
        Baseline::Alphabetic,
        Baseline::Middle,
        Baseline::Central,
        Baseline::Hanging,
        Baseline::Mathematical,
        Baseline::Top,
        Baseline::Bottom,
    ];
    let mut r = ChaCha::from_u64(0xD16E_57DC);
    let b = free();
    for _ in 0..4000 {
        let size = screen_px(4.0 + r.unit_f64() * 60.0, [1.0, 0.75, 1.5, 2.0][r.below(4) as usize]);
        let (up, down) = (half_up(size * 0.9), half_up(size * 0.22));
        let e = Extents::new(up, down, x_height(None, r.unit_f64(), 0.9, 1.0, size), size);
        let mut pick = || baselines[r.below(7) as usize];
        let (text, own, align) = (pick(), pick(), pick());
        let shifts = Shifts::NONE
            .with(e.shift_of(Shift::Length { len: r.unit_f64() * 9.0 - 4.0, scale: 1.0 }))
            .with(e.shift_of(Shift::Percent { percent: r.unit_f64() * 90.0, px: size, scale: 1.0 }));
        let own = (r.below(2) == 0).then_some(own);
        let placed = Placing {
            text,
            own,
            align: (r.below(2) == 0).then_some(align),
            usual: Baseline::Alphabetic,
            shifts,
            snapped: r.below(3) > 0,
        }
        .settle(&e);
        let y = placed.line_y(40.0 + r.unit_f64() * 50.0);
        [placed.at, placed.nudge, y].into_iter().for_each(&mut put);
        let thick = match r.below(4) {
            0 => Thickness::Auto,
            1 => Thickness::FromFont(from_font(Some(r.below(200) as i16 - 9), 2048, 0.21, size)),
            2 => Thickness::Length(r.unit_f64() * 12.0),
            _ => Thickness::Percent(r.unit_f64() * 40.0),
        };
        let rule = LineRule::of(own, Baseline::Alphabetic, r.below(2) == 0);
        let Some(line) =
            line(KINDS[r.below(3) as usize], STYLES[r.below(5) as usize], line_weight(thick, size), rule, &e)
        else {
            put(-1.0);
            continue;
        };
        let shift = Point::new(r.unit_f64(), r.unit_f64());
        let run = Run {
            x: r.unit_f64() * 40.0 - 10.0,
            y,
            len: r.unit_f64() * 200.0,
            lead: 0.0,
            across: by(shift.x),
            down: by(shift.y),
            snap: WaveSnap::Both,
        };
        let shape = line.form(&run);
        match shape {
            LineShape::Empty => put(-2.0),
            LineShape::Bars(s) => [s.from, s.to, s.top, s.t, s.second.unwrap_or(-3.0)].into_iter().for_each(&mut put),
            LineShape::Dashes(s) => {
                let (from, to) = s.dash(s.count - 1);
                [s.from, s.to, s.y, s.t, s.on, s.period, s.count as f64, from, to].into_iter().for_each(&mut put);
            }
            LineShape::Wave(s) => {
                [s.from, s.to, s.top, s.bottom, s.t].into_iter().for_each(&mut put);
                s.cubic(s.count - 1).into_iter().for_each(|p| [p.x, p.y].into_iter().for_each(&mut put));
            }
        }
        let mut cuts = Vec::new();
        if let Some(band) = line.band(y) {
            let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
            let mut p = || Point::new(r.unit_f64(), 1.4 * r.unit_f64() - 0.7);
            let mut w = PathWriter::new(&mut verbs, &mut coords);
            w.move_to(p()).unwrap();
            w.line_to(p()).unwrap();
            w.quad_to(p(), p()).unwrap();
            w.cubic_to(p(), p(), p()).unwrap();
            w.close().unwrap();
            let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
            let t = Transform { a: size, b: 0.0, c: 0.0, d: -size, e: 0.0, f: 0.0 };
            if let Some(ink) = ink(path, &t, band, 0.0, &b).unwrap() {
                [ink.left, ink.right].into_iter().for_each(&mut put);
                for at in [0.0, size * 1.1, size * 2.3] {
                    cuts.extend(line.gap(ink, run.x, at, 1.0, Some(by(shift.x))).map(|g| InkCut::new(g, None)));
                }
            }
        }
        let mut out = MVec::new(&b);
        keep_rects(shape.clip_area(), &cuts, &mut out, &b).unwrap();
        out.as_slice().iter().for_each(|q| [q.x0, q.y0, q.x1, q.y1].into_iter().for_each(&mut put));
    }
    assert_eq!(format!("{h:016x}"), "d7c8746b51edb654");
}

/// 途切れの切り抜きの範囲：実線は矩形そのもの、点線・破線・二重は、丸い端も入れて 1 px 広い。波は、左右と升の上下の端ちょうど。
#[test]
fn areas_cover_the_shapes() {
    let area = |style, w: f64| {
        let a = drawn(LineKind::Under, style, px(w)).form(&run(10.0, 40.0, 60.0)).clip_area();
        (a.x0, a.y0, a.x1, a.y1)
    };
    assert_eq!(area(LineStyle::Solid, 4.0), (10.0, 42.0, 70.0, 46.0));
    assert_eq!(area(LineStyle::Double, 4.0), (9.0, 41.0, 71.0, 52.0));
    assert_eq!(area(LineStyle::Dashed, 4.0), (9.0, 41.0, 71.0, 47.0));
    // 丸い点：1 つ目の中心は 12、丸は 10 から
    assert_eq!(area(LineStyle::Dotted, 4.0), (9.0, 41.0, 71.0, 47.0));
    assert_eq!(area(LineStyle::Dotted, 3.0), (9.0, 41.0, 71.0, 46.0));
    assert_eq!(area(LineStyle::Wavy, 2.0), (10.0, 41.0, 70.0, 48.0));
}

/// 手間の係数の校正（`cargo test --release -p sumie --lib decor::tests::calibrate -- --ignored --nocapture`）。
#[test]
#[ignore = "計測"]
fn calibrate() {
    use std::time::Instant;
    let say = |name: &str, run: &dyn Fn(&Budget<'_>)| {
        let (mut best, mut work) = (f64::MAX, 0);
        for _ in 0..30 {
            let b = free();
            let at = Instant::now();
            run(&b);
            best = best.min(at.elapsed().as_nanos() as f64);
            work = b.work();
        }
        println!("{name}：{work} 単位・{best} ns・{:.3} ns/単位", best / work as f64);
    };
    for (name, seg) in [
        ("線", "l3 9l3 -9"),
        ("2 次", "q3 9 6 0q3 -9 6 0"),
        ("3 次・交わり 6", "c30 60 -30 -60 9 9c-9 -60 9 60 9 -9"),
        ("3 次・交わり 2", "c3 60 6 60 9 60c3 0 6 0 9 -60"),
    ] {
        let b = free();
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        let d = format!("M0 0{}Z", seg.repeat(2000));
        path_data(d.as_bytes(), &mut PathWriter::new(&mut verbs, &mut coords), &b).unwrap();
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        say(name, &|b| {
            std::hint::black_box(ink(path, &ID, Band { lo: 2.5, hi: 5.5 }, 0.0, b).unwrap());
        });
    }
    let area = Rect { x0: 0.0, y0: 0.0, x1: 9000.0, y1: 40.0 };
    for (name, n, lines) in [("切れ目 1 つ", 1u32, 1u32), ("切れ目 4 千", 4000, 1), ("外の線 20 本 × 200", 4000, 20)]
    {
        let cuts: Vec<InkCut> = (0..n)
            .map(|k| {
                let (from, row) = (f64::from(k.wrapping_mul(7919) % n) * 2.0, f64::from(k % lines));
                InkCut::new(Gap { from, to: from + 1.0 }, (lines > 1).then_some((row, 40.0 - row)))
            })
            .collect();
        say(name, &|b| {
            let mut out = MVec::new(b);
            keep_rects(area, &cuts, &mut out, b).unwrap();
            std::hint::black_box(out.len());
        });
    }
}
