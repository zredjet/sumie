//! 期待値は HarfBuzz 15.2.0 の出力。書体の単位で組ませると整数に丸まるので、照らすときだけ、同じ丸め（半分は大きい側へ）をかける。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{Track, trak};

use super::{reach, tracking};

fn sizes(v: &[i32]) -> Vec<i32> {
    v.iter().map(|x| x << 16).collect()
}

fn rounded(trak: &[u8], size: Option<f64>) -> i32 {
    (tracking(trak, size) + 0.5).floor() as i32
}

fn at(t: &Track, size: f64) -> i32 {
    rounded(&trak(Some(t), None), Some(size))
}

/// 大きさの間は線形に補い、外は端の値。大きさがなければ 12。
#[test]
fn sizes_are_interpolated() {
    let t = Track { sizes: sizes(&[10, 20, 40]), tracks: vec![(0, vec![100, 50, -31])] };
    let want = [
        (0.0, 90),
        (1.0, 100),
        (10.0, 100),
        (10.5, 98),
        (12.0, 90),
        (12.3, 89),
        (15.0, 75),
        (19.99, 50),
        (20.0, 50),
        (25.0, 30),
        (27.0, 22),
        (33.0, -3),
        (40.0, -31),
        (41.0, -31),
        (1e9, -31),
    ];
    for (size, v) in want {
        assert_eq!(at(&t, size), v, "{size}");
    }
    assert_eq!(rounded(&trak(Some(&t), None), None), 90);
    for size in [f64::NAN, f64::INFINITY, -5.0] {
        assert_eq!(at(&t, size), 90);
    }
}

/// 端数は残す（Chrome は、SF の 13.25 px の −14.5 を丸めない）。
#[test]
fn fractions_stay() {
    let t = Track { sizes: sizes(&[13, 14]), tracks: vec![(0, vec![-12, -22])] };
    let v = |size| tracking(&trak(Some(&t), None), Some(size));
    assert_eq!([v(13.0), v(13.25), v(13.5), v(14.0)], [-12.0, -14.5, -17.0, -22.0]);
}

/// 照らすときの丸め：半分は大きい側へ。
#[test]
fn halves_round_up() {
    for (to, want) in [(3, [0, 1, 1, 1, 2, 2, 2, 2, 3]), (-3, [0, -1, -1, -1, -1, -2, -2, -2, -3])] {
        let t = Track { sizes: sizes(&[10, 20]), tracks: vec![(0, vec![0, to])] };
        let got: Vec<i32> = (11..20).map(|s| at(&t, s.into())).collect();
        assert_eq!(got, want);
    }
}

/// トラック 0 があればそれ。なければ 0 をはさむ 2 本の間を補い、片側にしかなければ、0 に近い端。
#[test]
fn the_normal_track() {
    let one = 1 << 16;
    let v = |tracks: &[(i32, [i16; 2])]| {
        let t = Track { sizes: sizes(&[10, 20]), tracks: tracks.iter().map(|t| (t.0, t.1.to_vec())).collect() };
        at(&t, 15.0)
    };
    assert_eq!(v(&[(-one, [-100, -50]), (0, [10, 5]), (one, [100, 50])]), 8);
    assert_eq!(v(&[(-one, [-100, -50]), (one, [100, 40])]), -2);
    assert_eq!(v(&[(-one, [-100, -50]), (2 * one, [100, 40])]), -27);
    assert_eq!(v(&[(one, [100, 40]), (2 * one, [200, 80])]), 70);
    assert_eq!(v(&[(-2 * one, [200, 80]), (-one, [100, 40])]), 70);
}

/// 横書きの分がない表・知らない版・途中で切れた表は、0。
#[test]
fn missing_and_broken_tables() {
    let t = Track { sizes: sizes(&[10, 20]), tracks: vec![(0, vec![100, 100])] };
    assert_eq!(rounded(&trak(None, Some(&t)), Some(12.0)), 0);
    let whole = trak(Some(&t), None);
    let mut old = whole.clone();
    old[1] = 2;
    assert_eq!(rounded(&old, Some(12.0)), 0);
    for n in 0..whole.len() {
        let v = rounded(&whole[..n], Some(12.0));
        assert!((0..=100).contains(&v), "{n}：{v}");
    }
    assert_eq!(rounded(&trak(Some(&Track { sizes: vec![], tracks: vec![(0, vec![])] }), None), Some(12.0)), 0);
}

/// 値の端の表でも、あふれない。
#[test]
fn extreme_values() {
    let t = Track {
        sizes: vec![i32::MIN, i32::MAX],
        tracks: vec![(i32::MIN, vec![i16::MIN; 2]), (i32::MAX, vec![i16::MAX; 2])],
    };
    assert!((-2..=2).contains(&at(&t, 100.0)));
    let same = Track { sizes: vec![10 << 16; 3], tracks: vec![(0, vec![7, 20, 40])] };
    assert_eq!(at(&same, 10.0), 7);
}

/// 端数は、書体の単位のまま送りの和に足し、最後に 1 度だけ「大きさ ÷ upem」を掛ける。期待値は、SF（upem 2048）の「n」を 1,000 字並べて
/// Chrome 159 で測った幅（1/2048 em：11.3 px で 1203.398、31 px で 1105.501、77 px で 1080.313）と、`f64` のビットの並び
/// （同じ式を Python で計算したもの）。
#[test]
fn fractions_are_added_before_scaling() {
    let sizes = sizes(&[11, 12, 28, 32, 64, 80]);
    let t = trak(Some(&Track { sizes, tracks: vec![(0, vec![12, 0, 28, 26, 7, 0])] }), None);
    for (size, advance, chrome, bits) in [
        (11.3, 1_195_000, 1203.398, 0x40b9_efda_8000_0000),
        (31.0, 1_079_000, 1105.501, 0x40d0_5769_2000_0000),
        (77.0, 1_079_000, 1080.313, 0x40e3_d526_fa00_0000),
    ] {
        let w = reach(advance, 1000, tracking(&t, Some(size)), size, 2048);
        assert!((w / size / 1000.0 * 2048.0 - chrome).abs() < 0.003, "{size}: {w}");
        assert_eq!(w.to_bits(), bits, "{size}: {w}");
    }
}

/// 始めから数えるので、途中の位置は、どこで切って数えても同じ。
#[test]
fn positions_do_not_accumulate() {
    let (by, size) = (-14.5, 13.25);
    for k in 0..2000i32 {
        let exact = (f64::from(k) * 1195.0 + f64::from(k) * by) * size / 2048.0;
        let got = reach(i64::from(k) * 1195, k.into(), by, size, 2048);
        assert!((got - exact).abs() <= exact * f64::EPSILON, "{k}");
    }
    assert_eq!(reach(0, 0, by, size, 2048), 0.0);
}

/// `f64` の計算の順（determinism.md §8.1）。期待値は、同じ式を Python で計算したビットの並びで、ほかの順（先に割る・先に大きさを掛ける・
/// 量を分けて掛ける・`b` の側から補う・掛けてから割る）では、どれかの桁が違う。
#[test]
fn the_order_of_the_operations() {
    for (k, bits) in [
        (5, 0x4043_77c6_a7ef_9db3_u64),
        (7, 0x404b_4149_5182_a994),
        (115, 0x408b_fc2d_9168_72b1),
        (183, 0x4096_4431_9ce0_75f7),
    ] {
        assert_eq!(reach(600 * k, k, -14.5, 13.3, 1000).to_bits(), bits, "{k}");
    }
    for (a, b, size, bits) in [
        (3, -7, 11.0, 0x3ff5_5555_5555_5556_u64),
        (-9, -2, 12.0, 0xc01a_aaaa_aaaa_aaab),
        (-9, 2, 15.0, 0x3fc5_5555_5555_5580),
        (-9, 5, 14.0, 0x3fd5_5555_5555_5540),
    ] {
        let t = Track { sizes: sizes(&[10, 16]), tracks: vec![(0, vec![a, b])] };
        assert_eq!(tracking(&trak(Some(&t), None), Some(size)).to_bits(), bits, "{a}..{b}");
    }
}
