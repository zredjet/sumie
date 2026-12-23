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
    counted(f, spec, false).0
}

/// [`read`] の、代わりの書体として選んだとき。
fn read_substitute(f: &FontBuilder, spec: &FontSpec<'_>) -> Vec<f64> {
    counted(f, spec, true).0
}

/// [`read`] と、払った手間（置き場を確保しない 2 度目のもの）。
fn counted(f: &FontBuilder, spec: &FontSpec<'_>, substitute: bool) -> (Vec<f64>, u64) {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(f.build()) };
    let set = FontSet::register(&b, &[source], u32::MAX).unwrap();
    let face = set.face(FaceNo(0)).unwrap();
    let mut out = MVec::new(&b);
    values(&b, face, &face.fvar().unwrap(), (spec, substitute), &mut out).unwrap();
    let before = b.work();
    values(&b, face, &face.fvar().unwrap(), (spec, substitute), &mut out).unwrap();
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

/// 傾き：`italic` は、1 に届く `ital` があれば 1 で、`slnt` は既定のまま。なければ `slnt` の −14 度。`oblique` は、角度に依らず `ital` が 0
/// で、`slnt` は符号を変えた角度（CSS は時計回りに正、`slnt` は反時計回りに正）。どれも、軸の値を棒の高さで読む書体を作り、1 つの文書に
/// 1 つの指定で Chrome に描かせて確かめた（1 つの文書に並べると、先の指定の答えがほかにも使われる）。
#[test]
fn slopes() {
    let slnt = font(&[(b"slnt", [-20.0, 0.0, 20.0])]);
    let narrow = font(&[(b"slnt", [-10.0, 0.0, 0.0])]);
    let ital = font(&[(b"ital", [0.0, 0.0, 1.0])]);
    let default_italic = font(&[(b"ital", [0.0, 1.0, 1.0])]);
    let get = |f: &FontBuilder, slope| read(f, &FontSpec { slope, ..PLAIN });
    let all = |slope| [&slnt, &narrow, &ital, &default_italic].map(|f| get(f, slope)).concat();
    assert_eq!(all(Slope::Normal), [0.0; 4]);
    assert_eq!(all(Slope::Italic), [-14.0, -10.0, 1.0, 1.0]);
    assert_eq!(all(Slope::Oblique(6.5)), [-6.5, -6.5, 0.0, 0.0]);
    assert_eq!(all(Slope::Oblique(14.0)), [-14.0, -10.0, 0.0, 0.0]);
    assert_eq!(all(Slope::Oblique(90.0)), [-20.0, -10.0, 0.0, 0.0]);
    assert_eq!(all(Slope::Oblique(-6.5)), [6.5, 0.0, 0.0, 0.0]);
    assert_eq!(all(Slope::Oblique(0.0)), [0.0; 4]);
    // 両方の軸（`slnt` の既定は −3）
    let both = |top: f64| font(&[(b"ital", [-1.0, 0.0, top]), (b"slnt", [-20.0, -3.0, 0.0])]);
    assert_eq!(get(&both(1.0), Slope::Normal), [0.0, 0.0]);
    assert_eq!(get(&both(1.0), Slope::Italic), [1.0, -3.0]);
    assert_eq!(get(&both(1.0), Slope::Oblique(6.0)), [0.0, -6.0]);
    // 1 に届かない `ital` は、ないものとみる
    for top in [0.0, 0.5, 1.0 - 1.0 / 65_536.0] {
        assert_eq!(get(&both(top), Slope::Italic), [0.0, -14.0], "{top}");
    }
}

/// 太さの軸（300〜900・既定 350）と、`names` の名前の実体を持つ書体。`k` 番の実体の太さは、CSS の数でない 310 + 10`k`。
fn named_steps(names: &[&str]) -> FontBuilder {
    let axes = [(*b"wght", [300.0, 350.0, 900.0].map(fixed)), (*b"wdth", [50.0, 100.0, 200.0].map(fixed))];
    let instances: Vec<_> =
        (0..names.len() as u16).map(|k| (300 + k, vec![fixed(310.0 + 10.0 * f64::from(k)), fixed(99.0)])).collect();
    let records: Vec<_> = names.iter().zip(300u16..).map(|(s, id)| en(id, s)).collect();
    FontBuilder::new(1000, &[(500, 0)]).table(b"fvar", fvar(&axes, &instances)).table(b"name", name(&records))
}

/// 代わりの書体は、太さを 100 刻みに丸め、その名前の実体の値になる。段の足りない書体の答えは、macOS の書体の Chrome の答え。
#[test]
fn substitutes_use_the_named_steps() {
    let pick = |names: &[&str], weight: f64, stretch: f64| {
        let v = read_substitute(&named_steps(names), &FontSpec { weight, stretch, ..PLAIN });
        assert_eq!(v[1], 99.0, "幅も実体の値");
        names[((v[0] - 310.0) / 10.0) as usize].to_owned()
    };
    let sf = ["Ultralight", "Thin", "Light", "Regular", "Medium", "Semibold", "Bold", "Heavy", "Black"];
    let noto = ["Thin", "ExtraLight", "Light", "Regular", "Medium", "SemiBold", "Bold", "ExtraBold", "Black"];
    // CJK Symbols Fallback・New York・Thonburi UI・Kefa III・Noto Sans Nag Mundari
    let cases: [(&[&str], [usize; 9]); 7] = [
        (&sf, [0, 1, 2, 3, 4, 5, 6, 7, 8]),
        (&noto, [0, 1, 2, 3, 4, 5, 6, 7, 8]),
        (&["Thin", "Light", "Regular", "Medium", "Semibold", "Bold", "Heavy"], [0, 0, 1, 2, 3, 4, 5, 6, 6]),
        (&["Regular", "Medium", "Semibold", "Bold", "Heavy", "Black"], [0, 0, 0, 0, 1, 2, 3, 4, 5]),
        (&["Light", "Regular", "Bold"], [0, 0, 0, 1, 2, 2, 2, 2, 2]),
        (&["Light", "Regular", "Bold", "ExtraBold"], [0, 0, 0, 1, 2, 2, 2, 3, 3]),
        (&["Regular", "Medium", "SemiBold", "Bold"], [0, 0, 0, 0, 1, 2, 3, 3, 3]),
    ];
    for (names, want) in cases {
        for (k, want) in want.into_iter().enumerate() {
            let weight = 100.0 * (k + 1) as f64;
            // 半分は大きい方へ丸める。幅は見ない
            for (weight, stretch) in [(weight, 100.0), (weight - 50.0, 50.0), (weight + 49.5, 200.0)] {
                assert_eq!(pick(names, weight, stretch), names[want], "{names:?} の {weight}");
            }
        }
    }
    // 100〜900 の外は、端の段
    assert_eq!([1.0, 1000.0].map(|w| pick(&sf, w, 100.0)), ["Ultralight", "Black"]);
    // 幅が 100% に近い段から選び、同じ近さなら前の実体。傾きの語は読み飛ばし、知らない語のある名前は段でない
    assert_eq!(pick(&["Bold Condensed", "Black Extended", "Light"], 700.0, 75.0), "Light");
    assert_eq!(pick(&["Bold Condensed", "Black Extended"], 900.0, 75.0), "Black Extended");
    assert_eq!(pick(&["Bold G1", "Light", "Bold Italic", "Bold", "DemiBold Oblique"], 700.0, 100.0), "Bold Italic");
    assert_eq!(pick(&["Bold", "Italic"], 400.0, 100.0), "Italic");
}

/// 代わりの書体でも、`opsz`・`slnt` と `font-variation-settings` は CSS のとおり。段の名前の実体がなければ、太さと幅も CSS の数。
#[test]
fn substitutes_keep_the_other_values() {
    let axes = [
        (*b"wght", [100.0, 400.0, 900.0].map(fixed)),
        (*b"opsz", [8.0, 14.0, 144.0].map(fixed)),
        (*b"slnt", [-20.0, 0.0, 0.0].map(fixed)),
        (*b"GRAD", [0.0, 0.0, 9.0].map(fixed)),
    ];
    let of = |step: &str| {
        FontBuilder::new(1000, &[(500, 0)])
            .table(b"fvar", fvar(&axes, &[(300, vec![fixed(674.0), fixed(30.0), fixed(-7.0), fixed(5.0)])]))
            .table(b"name", name(&[en(300, step)]))
    };
    let spec = FontSpec { weight: 700.0, slope: Slope::Italic, ..PLAIN };
    assert_eq!(read_substitute(&of("Bold"), &spec), [674.0, 16.0, -14.0, 5.0]);
    assert_eq!(read_substitute(&of("Bold"), &FontSpec { optical: false, ..spec }), [674.0, 30.0, -14.0, 5.0]);
    let list = [AxisValue { axis: Tag(*b"wght"), pad: [0; 4], value: 222.0 }];
    assert_eq!(read_substitute(&of("Bold"), &FontSpec { variations: &list, ..spec }), [222.0, 16.0, -14.0, 5.0]);
    assert_eq!(read_substitute(&of("Bold G1"), &spec), [700.0, 16.0, -14.0, 0.0]);
    // 目盛りの違う書体も同じ選び方（求めた家として選んだときは、500 は Regular）
    let steps: Vec<_> = STEPS.iter().zip(300u16..).map(|(s, id)| en(id, s)).collect();
    let spec = FontSpec { weight: 500.0, ..PLAIN };
    let at = |k: usize| 1.0 + k as f64 / 8.0;
    assert_eq!([read_substitute(&stepped(&steps), &spec)[0], read(&stepped(&steps), &spec)[0]], [at(9), at(4)]);
}

/// 太さ 600 以上なら、登録していない軸が、幅 100% の Bold の実体の値になる（SFNSItalic の `YAXS`。Chrome で、599 は動かず 600 は動くことを
/// 確かめた）。ほかの軸は CSS のとおり。
#[test]
fn bold_moves_the_unregistered_axes() {
    let axes = [
        (*b"opsz", [17.0, 28.0, 28.0].map(fixed)),
        (*b"YAXS", [400.0, 400.0, 1000.0].map(fixed)),
        (*b"wght", [1.0, 400.0, 1000.0].map(fixed)),
    ];
    let of = |names: [&str; 4]| {
        let at = |yaxs: f64, wght: f64| vec![fixed(20.0), fixed(yaxs), fixed(wght)];
        let steps =
            [(300, at(410.0, 600.0)), (301, at(420.0, 700.0)), (302, at(430.0, 700.0)), (303, at(440.0, 900.0))];
        FontBuilder::new(1000, &[(500, 0)])
            .table(b"fvar", fvar(&axes, &steps))
            .table(b"name", name(&[0, 1, 2, 3].map(|k| en(300 + k, names[usize::from(k)]))))
    };
    let sf = of(["Semibold Italic", "Bold Condensed", "Bold Italic", "Black Italic"]);
    let get = |f: &FontBuilder, weight: f64| read(f, &FontSpec { weight, ..PLAIN });
    assert_eq!(
        [599.0, 599.99].map(|w| get(&sf, w)),
        [[17.0, 400.0, 599.0], [17.0, 400.0, f64::from(fixed(599.99)) / 65_536.0]]
    );
    for w in [600.0, 700.0, 1000.0] {
        assert_eq!(get(&sf, w), [17.0, 430.0, w]);
    }
    // 境は、`wght` に入る 16.16 の値で比べる
    assert_eq!(get(&sf, 599.999_995), [17.0, 430.0, 600.0]);
    assert_eq!(get(&sf, 599.999_99), [17.0, 400.0, f64::from(fixed(600.0) - 1) / 65_536.0]);
    // 太さは、`font-variation-settings` でなく `font-weight`
    let list = [AxisValue { axis: Tag(*b"wght"), pad: [0; 4], value: 900.0 }];
    assert_eq!(read(&sf, &FontSpec { variations: &list, ..PLAIN }), [17.0, 400.0, 900.0]);
    // Bold がなければ、既定の値
    assert_eq!(get(&of(["Semibold", "Bold Condensed", "Heavy", "Black"]), 700.0), [17.0, 400.0, 700.0]);
    // 登録済みの軸は、CSS が値を決めないときも、太字の実体の値にしない（`none` の `opsz`・`ital` で傾けるときの `slnt`）
    let axes = [
        (*b"opsz", [17.0, 28.0, 28.0].map(fixed)),
        (*b"slnt", [-20.0, -5.0, 0.0].map(fixed)),
        (*b"ital", [0.0, 0.0, 1.0].map(fixed)),
        (*b"YAXS", [400.0, 400.0, 1000.0].map(fixed)),
    ];
    let f = FontBuilder::new(1000, &[(500, 0)])
        .table(b"fvar", fvar(&axes, &[(300, [20.0, -12.0, 0.5, 430.0].map(fixed).to_vec())]))
        .table(b"name", name(&[en(300, "Bold")]));
    let spec = FontSpec { weight: 700.0, optical: false, slope: Slope::Italic, ..PLAIN };
    assert_eq!(read(&f, &spec), [28.0, -5.0, 1.0, 430.0]);
    // 代わりの書体は、CSS が決めない軸の全部が実体の値
    assert_eq!(read_substitute(&f, &spec), [20.0, -12.0, 1.0, 430.0]);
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
    let odd = ["Heavy", "Bold Black", "Condensed Extended", "", "Bold  Condensed", "Demi Bold", "Bold G1"];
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

/// 段を探すのは、前から 512 個の実体と 4,096 個の名前まで（版に入る定数）。
#[test]
fn step_caps_are_exact() {
    let pick = |id: u16, before: usize| {
        let mut names = vec![en(1, ""); before];
        names.push(en(id, "Regular"));
        read(&many_steps(513, &names), &PLAIN)[0]
    };
    assert_eq!([pick(300 + 511, 0), pick(300 + 512, 0)], [511.0 / 64.0, 9.0]);
    assert_eq!([pick(310, 4095), pick(310, 4096)], [10.0 / 64.0, 9.0]);
}

/// 払う手間：軸 1 つにつき、軸を探す 4 度と値。目盛りの違う書体は、名前ごとと、段の名前なら実体ごと。
#[test]
fn pays_by_the_counts() {
    let work = |f: &FontBuilder| counted(f, &PLAIN, false).1;
    let axes = |n: usize| font(&vec![(b"GRAD", [0.0, 0.0, 9.0]); n]);
    let stored = cost::OP_STEP + cost::copy(4);
    assert_eq!(work(&axes(5)) - work(&axes(2)), 3 * (5 * cost::VAR_AXIS + stored));
    let steps = |n: u16, names: &[NameRecord]| work(&many_steps(n, names));
    let (none, odd, bold) = (steps(9, &[]), steps(9, &[en(300, "Heavy")]), steps(9, &[en(300, "Bold")]));
    assert_eq!([odd - none, bold - odd], [cost::OP_STEP + cost::LOOKUP, 9 * cost::OP_STEP]);
    assert_eq!(steps(20, &[en(300, "Bold")]) - bold, 11 * cost::OP_STEP);
    // 太字の実体も、代わりの書体の段も、同じ探し方。探さない指定（599・登録していない軸のない書体）は、名前ごとの手間を払わない
    let names: Vec<_> = vec![en(1, "Bold"); 7];
    let found = 7 * (cost::OP_STEP + cost::LOOKUP);
    let of = |tag: &[u8; 4]| font(&[(tag, [0.0, 0.0, 9.0])]);
    let more = |tag, weight: f64, substitute: bool| {
        let spec = FontSpec { weight, ..PLAIN };
        counted(&of(tag).table(b"name", name(&names)), &spec, substitute).1 - counted(&of(tag), &spec, substitute).1
    };
    assert_eq!([more(b"GRAD", 600.0, false), more(b"opsz", 400.0, true)], [found; 2]);
    assert_eq!(more(b"GRAD", 599.0, false), 0);
    for tag in [b"wght", b"wdth", b"opsz", b"ital", b"slnt"] {
        // 目盛りが CSS の範囲の軸にする（そうでない `wght`・`wdth` は、段を探す書体）
        let of = || font(&[(tag, [1.0, 1.0, 9.0])]);
        let spec = FontSpec { weight: 700.0, ..PLAIN };
        let named = of().table(b"name", name(&names));
        assert_eq!(counted(&named, &spec, false).1, counted(&of(), &spec, false).1, "{tag:?}");
    }
    // 英語でない記録は、中を見ない
    assert_eq!(steps(9, &[(3, 1, 0x411, 300, utf16("Bold"))]) - none, cost::OP_STEP);
    // 指定 1 つにつき、軸ごと
    let list = [AxisValue { axis: Tag(*b"GRAD"), pad: [0; 4], value: 1.0 }; 3];
    let set = |k: usize| counted(&axes(5), &FontSpec { variations: &list[..k], ..PLAIN }, false).1;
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
    // `ital` で傾けるときの `slnt` も
    let axes = [
        (*b"wght", [0.5, 1.0, 9.9].map(fixed)),
        (*b"ital", [0.0, 0.0, 1.0].map(fixed)),
        (*b"slnt", [-20.0, 0.0, 0.0].map(fixed)),
    ];
    let f = FontBuilder::new(1000, &[(500, 0)])
        .table(b"fvar", fvar(&axes, &[(300, [3.0, 0.5, -7.0].map(fixed).to_vec())]))
        .table(b"name", name(&[en(300, "Bold")]));
    assert_eq!(read(&f, &FontSpec { slope: Slope::Italic, ..PLAIN }), [3.0, 1.0, -7.0]);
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
