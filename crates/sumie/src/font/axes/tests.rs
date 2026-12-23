//! 書体の指定から軸の値への写しの試験。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use std::sync::Arc;
use sumie_testkit::font_gen::{FontBuilder, NameRecord, english as en, fvar, name, utf16};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::FaceNo;
use crate::font::set::FontSet;
use crate::font::sfnt::Tag;
use crate::font::spec::{AxisValue, Families};
use crate::{FontKey, FontSource};

const PLAIN: FontSpec<'static> = FontSpec {
    families: Families { names: &[], ends: &[] },
    weight: 400.0,
    stretch: 100.0,
    slope: Slope::Normal,
    size: 16.0,
    optical: true,
    variations: &[],
    language: None,
};

/// 軸の値を、目盛りの数で返す。
fn read(f: &FontBuilder, spec: &FontSpec<'_>) -> Vec<f64> {
    counted(f, spec).0
}

/// [`read`] と、払った手間（置き場を確保しない 2 度目のもの）。
fn counted(f: &FontBuilder, spec: &FontSpec<'_>) -> (Vec<f64>, u64) {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(f.build()) };
    let set = FontSet::register(&b, &[source], u32::MAX).unwrap();
    let face = set.face(FaceNo(0)).unwrap();
    let mut out = MVec::new(&b);
    values(&b, face, &face.fvar().unwrap(), spec, &mut out).unwrap();
    let before = b.work();
    values(&b, face, &face.fvar().unwrap(), spec, &mut out).unwrap();
    (out.as_slice().iter().map(|&v| f64::from(v) / 65_536.0).collect(), b.work() - before)
}

/// 軸（名前と、最小・既定・最大の目盛り）だけの書体。
fn font(axes: &[(&[u8; 4], [f64; 3])]) -> FontBuilder {
    let axes: Vec<_> = axes.iter().map(|a| (*a.0, a.1.map(fixed))).collect();
    FontBuilder::new(1000, &[(500, 0)]).table(b"fvar", fvar(&axes, &[]))
}

/// CSS の値は、そのまま軸の値になり、範囲に収まる。登録していない軸は既定の値。
#[test]
fn css_values_move_the_axes() {
    let f = font(&[
        (b"wght", [100.0, 400.0, 900.0]),
        (b"GRAD", [-50.0, 3.0, 50.0]),
        (b"wdth", [75.0, 100.0, 125.0]),
        (b"opsz", [8.0, 14.0, 144.0]),
    ]);
    assert_eq!(read(&f, &PLAIN), [400.0, 3.0, 100.0, 16.0]);
    let spec = FontSpec { weight: 650.25, stretch: 87.5, size: 40.5, ..PLAIN };
    assert_eq!(read(&f, &spec), [650.25, 3.0, 87.5, 40.5]);
    let spec = FontSpec { weight: 1000.0, stretch: 50.0, size: 1e9, ..PLAIN };
    assert_eq!(read(&f, &spec), [900.0, 3.0, 75.0, 144.0]);
    // font-optical-sizing: none は、軸の既定の値
    assert_eq!(read(&f, &FontSpec { size: 40.0, optical: false, ..PLAIN }), [400.0, 3.0, 100.0, 14.0]);
}

/// `font-variation-settings` はいちばんあとに当たる。同じ軸はあとの指定が勝ち、大文字と小文字は別の軸。
#[test]
fn variation_settings_win() {
    let f = font(&[(b"wght", [100.0, 400.0, 900.0]), (b"slnt", [-10.0, 0.0, 0.0]), (b"GRAD", [0.0, 0.0, 9.0])]);
    let set = |tag: &[u8; 4], value| AxisValue { axis: Tag(*tag), pad: [0; 4], value };
    let list = [set(b"wght", 222.0), set(b"slnt", -99.0), set(b"wght", 333.5), set(b"grad", 5.0), set(b"none", 1.0)];
    let spec = FontSpec { weight: 700.0, slope: Slope::Normal, variations: &list, ..PLAIN };
    assert_eq!(read(&f, &spec), [333.5, -10.0, 0.0]);
}

/// 傾き：`italic` は `ital`、なければ `slnt` の −14 度。`oblique` は時計回りに正で、`slnt` は反時計回りに正。`ital` には、14 度以上なら
/// 触れず、小さければ 0（どれも、軸の値を棒の高さで読む書体を作って、Chrome で確かめた）。
#[test]
fn slopes() {
    let slnt = font(&[(b"slnt", [-20.0, 0.0, 20.0])]);
    let narrow = font(&[(b"slnt", [-10.0, 0.0, 0.0])]);
    let ital = font(&[(b"ital", [0.0, 0.0, 1.0])]);
    let default_italic = font(&[(b"ital", [0.0, 1.0, 1.0])]);
    let both = font(&[(b"ital", [0.0, 0.0, 1.0]), (b"slnt", [-20.0, 0.0, 0.0])]);
    let get = |f: &FontBuilder, slope| read(f, &FontSpec { slope, ..PLAIN });
    let all = |slope| [&slnt, &narrow, &ital, &default_italic].map(|f| get(f, slope)).concat();
    assert_eq!(all(Slope::Normal), [0.0; 4]);
    assert_eq!(all(Slope::Italic), [-14.0, -10.0, 1.0, 1.0]);
    assert_eq!(all(Slope::Oblique(6.5)), [-6.5, -6.5, 0.0, 0.0]);
    assert_eq!(all(Slope::Oblique(13.5)), [-13.5, -10.0, 0.0, 0.0]);
    assert_eq!(all(Slope::Oblique(14.0)), [-14.0, -10.0, 0.0, 1.0]);
    assert_eq!(all(Slope::Oblique(90.0)), [-20.0, -10.0, 0.0, 1.0]);
    assert_eq!(all(Slope::Oblique(-6.5)), [6.5, 0.0, 0.0, 0.0]);
    assert_eq!(all(Slope::Oblique(0.0)), [0.0; 4]);
    assert_eq!(get(&both, Slope::Italic), [1.0, 0.0]);
    assert_eq!(get(&both, Slope::Oblique(6.0)), [0.0, -6.0]);
}

/// Skia と同じ 10 個の段（値は、段の番号と太さ・幅がわかる自作のもの）。
const STEPS: [&str; 10] = [
    "Black",
    "Extended",
    "Condensed",
    "Light",
    "Regular",
    "Black Extended",
    "Light Extended",
    "Black Condensed",
    "Light Condensed",
    "Bold",
];

fn stepped(names: &[NameRecord]) -> FontBuilder {
    let axes = [(*b"wght", [0.5, 1.0, 9.9].map(fixed)), (*b"wdth", [0.5, 1.0, 9.9].map(fixed))];
    let instances: Vec<_> = (0..STEPS.len() as u16)
        .map(|k| (300 + k, vec![fixed(1.0 + f64::from(k) / 8.0), fixed(2.0 + f64::from(k) / 8.0)]))
        .collect();
    FontBuilder::new(1000, &[(500, 0)]).table(b"fvar", fvar(&axes, &instances)).table(b"name", name(names))
}

/// 目盛りが CSS でない書体は、段の名前を CSS Fonts の照合の順で選ぶ（Skia を Chrome で描いて測った 442 通りの答えと同じ境。文書の中の順で
/// 答えの変わった 1 通りは、単独の文書の答えとみる）。
#[test]
fn unusual_scales_pick_a_named_step() {
    let names: Vec<_> = STEPS.iter().zip(300u16..).map(|(s, id)| en(id, s)).collect();
    let f = stepped(&names);
    let pick = |weight: f64, stretch: f64| {
        let v = read(&f, &FontSpec { weight, stretch, ..PLAIN });
        let k = ((v[0] - 1.0) * 8.0) as usize;
        assert_eq!(v, [1.0 + k as f64 / 8.0, 2.0 + k as f64 / 8.0]);
        STEPS[k]
    };
    for (stretch, words) in [
        (50.0, ["Light Condensed", "Condensed", "Black Condensed", "Black Condensed"]),
        (87.5, ["Light Condensed", "Condensed", "Black Condensed", "Black Condensed"]),
        (99.0, ["Light Condensed", "Condensed", "Black Condensed", "Black Condensed"]),
        (100.0, ["Light", "Regular", "Bold", "Black"]),
        (101.0, ["Light Extended", "Extended", "Black Extended", "Black Extended"]),
        (200.0, ["Light Extended", "Extended", "Black Extended", "Black Extended"]),
    ] {
        for (weights, want) in
            [[1.0, 300.0, 399.0], [400.0, 450.0, 500.0], [501.0, 600.0, 700.0], [701.0, 800.0, 1000.0]]
                .iter()
                .zip(words)
        {
            for &w in weights {
                assert_eq!(pick(w, stretch), want, "{w} {stretch}");
            }
        }
    }
    // 段の値を、font-variation-settings が上書きする
    let list = [AxisValue { axis: Tag(*b"wdth"), pad: [0; 4], value: 1.3 }];
    let v = read(&f, &FontSpec { weight: 700.0, variations: &list, ..PLAIN });
    assert_eq!((v[0], (v[1] - 1.3).abs() < 1e-4), (1.0 + 9.0 / 8.0, true));
}

/// 段の名前は英語の記録だけを読む。知らない語・同じ種類の 2 語・長すぎる名前は段でなく、段が 1 つもなければ軸の既定の値。
#[test]
fn step_names() {
    let pick = |names: &[NameRecord]| read(&stepped(names), &FontSpec { weight: 700.0, ..PLAIN })[0];
    let of = |k: u16| 1.0 + f64::from(k) / 8.0;
    assert_eq!(pick(&[en(301, "Bold")]), of(1));
    assert_eq!(pick(&[(1, 0, 0, 302, b"bOLD".to_vec())]), of(2));
    assert_eq!(pick(&[(0, 3, 0, 303, utf16("Bold"))]), of(3));
    assert_eq!(pick(&[(1, 0, 11, 302, b"Bold".to_vec()), (3, 1, 0x411, 303, utf16("Bold"))]), 1.0);
    let odd = ["Heavy", "Bold Black", "Condensed Extended", "", "Bold  Condensed", "Demi Bold"];
    assert_eq!(pick(&odd.map(|s| en(301, s))), 1.0);
    assert_eq!(pick(&[en(301, &"Bold ".repeat(20))]), 1.0);
    // 同じ段が 2 つあれば、前の実体
    assert_eq!(pick(&[en(308, "Bold"), en(302, "Bold"), en(305, "Bold")]), of(2));
    // 名前の表がない
    assert_eq!(read(&stepped(&[]).without(b"name"), &FontSpec { weight: 700.0, ..PLAIN }), [1.0, 1.0]);
}

/// 太さの目盛りが CSS なら、太さはその値のまま動き、幅だけが段の値になる。
#[test]
fn only_the_unusual_axis_uses_the_step() {
    let axes = [(*b"wght", [1.0, 400.0, 1000.0].map(fixed)), (*b"wdth", [0.5, 1.0, 1.5].map(fixed))];
    let instances = [(300, vec![fixed(400.0), fixed(0.75)]), (301, vec![fixed(700.0), fixed(1.25)])];
    let f = FontBuilder::new(1000, &[(500, 0)])
        .table(b"fvar", fvar(&axes, &instances))
        .table(b"name", name(&[en(300, "Condensed"), en(301, "Extended")]));
    assert_eq!(read(&f, &FontSpec { weight: 555.0, stretch: 80.0, ..PLAIN }), [555.0, 0.75]);
    assert_eq!(read(&f, &FontSpec { weight: 555.0, stretch: 110.0, ..PLAIN }), [555.0, 1.25]);
}

/// 目盛りが CSS とみるのは、`wght`・`wdth` とも 1〜1000 の内。同じ名前の軸が 2 つあれば、前のもので決める。
#[test]
fn the_scale_is_judged_by_the_first_axis() {
    let spec = FontSpec { weight: 700.0, stretch: 125.0, ..PLAIN };
    for tag in [b"wght", b"wdth"] {
        let of = |min: f64, max: f64| read(&font(&[(tag, [min, 100.0, max])]), &spec)[0];
        let css = if tag == b"wght" { 700.0 } else { 125.0 };
        assert_eq!([of(1.0, 1000.0), of(1.0, 1000.5), of(0.5, 1000.0)], [css, 100.0, 100.0]);
        let (inside, outside) = ((tag, [1.0, 100.0, 1000.0]), (tag, [0.5, 1.0, 9.0]));
        assert_eq!(read(&font(&[inside, outside]), &spec), [css, 9.0]);
        assert_eq!(read(&font(&[outside, inside]), &spec), [1.0, 100.0]);
    }
}

/// `n` 個の実体（`k` 番の太さは `k` ÷ 64、名前は 300 + `k` 番）を持つ、目盛りの違う書体。
fn many_steps(n: u16, names: &[NameRecord]) -> FontBuilder {
    let instances: Vec<_> = (0..n).map(|k| (300 + k, vec![fixed(f64::from(k) / 64.0)])).collect();
    FontBuilder::new(1000, &[(500, 0)])
        .table(b"fvar", fvar(&[(*b"wght", [0.0, 9.0, 9.0].map(fixed))], &instances))
        .table(b"name", name(names))
}

/// 段を探すのは、前から 64 個の実体と 4,096 個の名前まで（版に入る定数）。
#[test]
fn step_caps_are_exact() {
    let pick = |id: u16, before: usize| {
        let mut names = vec![en(1, ""); before];
        names.push(en(id, "Regular"));
        read(&many_steps(65, &names), &PLAIN)[0]
    };
    assert_eq!([pick(300 + 63, 0), pick(300 + 64, 0)], [63.0 / 64.0, 9.0]);
    assert_eq!([pick(310, 4095), pick(310, 4096)], [10.0 / 64.0, 9.0]);
}

/// 払う手間：軸 1 つにつき、名前つきの軸を探す 3 度と値。目盛りの違う書体は、名前ごとと、段の名前なら実体ごと。
#[test]
fn pays_by_the_counts() {
    let work = |f: &FontBuilder| counted(f, &PLAIN).1;
    let axes = |n: usize| font(&vec![(b"GRAD", [0.0, 0.0, 9.0]); n]);
    let stored = cost::OP_STEP + cost::copy(4);
    assert_eq!(work(&axes(5)) - work(&axes(2)), 3 * (4 * cost::VAR_AXIS + stored));
    let steps = |n: u16, names: &[NameRecord]| work(&many_steps(n, names));
    let (none, odd, bold) = (steps(9, &[]), steps(9, &[en(300, "Heavy")]), steps(9, &[en(300, "Bold")]));
    assert_eq!([odd - none, bold - odd], [cost::OP_STEP + cost::LOOKUP, 9 * cost::OP_STEP]);
    assert_eq!(steps(20, &[en(300, "Bold")]) - bold, 11 * cost::OP_STEP);
    // 英語でない記録は、中を見ない
    assert_eq!(steps(9, &[(3, 1, 0x411, 300, utf16("Bold"))]) - none, cost::OP_STEP);
    // 指定 1 つにつき、軸ごと
    let list = [AxisValue { axis: Tag(*b"GRAD"), pad: [0; 4], value: 1.0 }; 3];
    let set = |k: usize| counted(&axes(5), &FontSpec { variations: &list[..k], ..PLAIN }).1;
    assert_eq!(set(3) - set(1), 2 * 5 * cost::OP_STEP);
}

/// 指定の数は、四捨五入して 16.16 にする。
#[test]
fn settings_are_rounded() {
    let f = font(&[(b"ital", [0.0, 0.0, 1.0])]);
    let of = |v: f64| {
        let list = [AxisValue { axis: Tag(*b"ital"), pad: [0; 4], value: v / 65_536.0 }];
        read(&f, &FontSpec { variations: &list, ..PLAIN })[0] * 65_536.0
    };
    assert_eq!([of(100.4), of(100.6)], [100.0, 101.0]);
}

/// 同じ名前の軸が 2 つあれば、`font-variation-settings` は両方に当たる。
#[test]
fn settings_reach_every_axis_of_the_name() {
    let f = font(&[(b"GRAD", [0.0, 0.0, 9.0]), (b"GRAD", [0.0, 1.0, 5.0])]);
    let list = [AxisValue { axis: Tag(*b"GRAD"), pad: [0; 4], value: 8.0 }];
    assert_eq!(read(&f, &FontSpec { variations: &list, ..PLAIN }), [8.0, 5.0]);
}

/// 目盛りの違う書体では、登録していない軸と `font-optical-sizing: none` の `opsz` も、選んだ段の値。
#[test]
fn other_axes_follow_the_step() {
    let axes = [
        (*b"wght", [0.5, 1.0, 9.9].map(fixed)),
        (*b"opsz", [8.0, 14.0, 144.0].map(fixed)),
        (*b"GRAD", [0.0, 0.0, 9.0].map(fixed)),
    ];
    let f = FontBuilder::new(1000, &[(500, 0)])
        .table(b"fvar", fvar(&axes, &[(300, vec![fixed(3.0), fixed(30.0), fixed(7.0)])]))
        .table(b"name", name(&[en(300, "Bold")]));
    assert_eq!(read(&f, &FontSpec { optical: false, ..PLAIN }), [3.0, 30.0, 7.0]);
    assert_eq!(read(&f, &PLAIN), [3.0, 16.0, 7.0]);
}

/// ちょうど 100% を求めて 100% の段がなければ、狭い方から探す（CSS Fonts）。
#[test]
fn normal_width_prefers_the_narrow_step() {
    let f = stepped(&[en(301, "Extended"), en(302, "Condensed")]);
    assert_eq!(read(&f, &PLAIN)[0], 1.0 + 2.0 / 8.0);
}

/// Unicode（platform 0）の名前は、符号の番号に依らず読む。
#[test]
fn unicode_names_of_any_encoding() {
    let pick = |encoding: u16| {
        read(&stepped(&[(0, encoding, 0, 303, utf16("Bold"))]), &FontSpec { weight: 700.0, ..PLAIN })[0]
    };
    assert_eq!([0, 1, 3, 4].map(pick), [1.0 + 3.0 / 8.0; 4]);
}
