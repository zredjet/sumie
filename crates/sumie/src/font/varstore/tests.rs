//! 可変の差分の置き場の試験。手で求めた値と、正確な分数（i128）で求めた値と照らす。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation
)]

use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::var::index_map;
use sumie_testkit::font_gen::{VarData, var_store};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

/// F2DOT14 の 1。
const D: i16 = 1 << 14;

fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

fn delta(store: &[u8], at: (u16, u16), coords: &[i16]) -> i64 {
    let b = budget();
    let s = VarStore::read(store).unwrap();
    let coords: Vec<Coord> = coords.iter().map(|&c| Coord(c)).collect();
    let k = s.scalars(&b, &coords).unwrap();
    s.delta(&b, at.0, at.1, k.as_slice()).unwrap()
}

#[test]
fn one_axis_triangle() {
    // 0 → 1 で増える領域と、0.25 → 0.5 → 1 の山
    let store = var_store(
        1,
        &[vec![[0, D, D]], vec![[D / 4, D / 2, D]]],
        &[VarData { regions: vec![0, 1], words: 1, long: false, rows: vec![vec![1000, 100], vec![-1000, 0]] }],
    );
    let at = |c| delta(&store, (0, 0), &[c]);
    assert_eq!(at(0), 0);
    assert_eq!(at(D), 1000 << 16);
    assert_eq!(at(D / 2), (500 + 100) << 16);
    assert_eq!(at(3 * (D / 4)), (750 + 50) << 16);
    assert_eq!(at(D / 4), 250 << 16);
    assert_eq!(at(-D), 0);
    assert_eq!(delta(&store, (0, 1), &[D / 2]), -(500 << 16));
    // 軸が足りなければ既定の 0、余れば読まない
    assert_eq!(delta(&store, (0, 0), &[]), 0);
    assert_eq!(delta(&store, (0, 0), &[D, D, D]), 1000 << 16);
}

/// 仕様の「効かない軸」：始まり ≤ 頂点 ≤ 終わりでない・0 をまたぐ・頂点が 0。頂点と端が同じ領域。
#[test]
fn axis_edges() {
    for (c, r, want) in [
        (D / 2, [D, D / 2, D], ONE),
        (D / 2, [0, D, D / 2], ONE),
        (D / 2, [-D, D, D], ONE),
        (D / 2, [0, 0, 0], ONE),
        (-D, [0, 0, D], ONE),
        (D, [D, D, D], ONE),
        (D - 1, [D, D, D], 0),
        (0, [0, D, D], 0),
        (D, [0, D / 2, D], 0),
        (-D / 2, [-D, -D, 0], ONE / 2),
        (i16::MIN, [i16::MIN, i16::MIN, 0], ONE),
        (i16::MAX, [i16::MIN, i16::MIN, -1], 0),
        // 1/3 は四捨五入
        (1, [0, 3, 3], 21845),
        (2, [0, 3, 3], 43691),
    ] {
        assert_eq!(axis_scalar(c, r[0], r[1], r[2]), want, "{c} {r:?}");
    }
}

/// 重みの積の丸め（版に入る値）。1/3 は 21845、2/3 は 43691（割り算の四捨五入）なので、1/3 × 1/3 は 21845² ÷ 2¹⁶ = 7281.56 →
/// 7282、1/3 × 2/3 は 14563.44 → 14563、2/3 × 2/3 は 29127.56 → 29128。
#[test]
fn products_round_to_nearest() {
    let store = var_store(2, &[vec![[0, 3, 3]; 2]], &[]);
    let at = |c: [i16; 2]| VarStore::read(&store).unwrap().scalars(&budget(), &c.map(Coord)).unwrap().as_slice()[0];
    assert_eq!([at([1, 1]), at([1, 2]), at([2, 1]), at([2, 2]), at([3, 1])], [7282, 14563, 14563, 29128, 21845]);
}

/// 差分の 4 つの幅と、正の数・負の数の端。
#[test]
fn delta_widths() {
    let full = vec![vec![[0, D, D]]; 2];
    for (long, words, row) in [
        (false, 0, [-128, 127]),
        (false, 1, [-32768, 127]),
        (false, 2, [-32768, 32767]),
        (true, 0, [-32768, 32767]),
        (true, 1, [i32::MIN, 32767]),
        (true, 2, [i32::MIN, i32::MAX]),
    ] {
        let store = var_store(1, &full, &[VarData { regions: vec![0, 1], words, long, rows: vec![row.to_vec()] }]);
        assert_eq!(delta(&store, (0, 0), &[D]), (i64::from(row[0]) + i64::from(row[1])) << 16, "{long} {words}");
    }
}

/// 番号の外・数の嘘・壊れた表は差分 0（落ちない）。
#[test]
fn broken_stores_have_no_delta() {
    let good = VarData { regions: vec![0], words: 0, long: false, rows: vec![vec![5]] };
    let store = var_store(1, &[vec![[0, D, D]]], core::slice::from_ref(&good));
    assert_eq!(delta(&store, (0, 0), &[D]), 5 << 16);
    for at in [(0, 1), (1, 0), (0xffff, 0xffff)] {
        assert_eq!(delta(&store, at, &[D]), 0);
    }
    // 差分の表の位置が 0（NULL）：置き場の頭を差分の表と読まない
    let mut null = store.clone();
    null[8..12].fill(0);
    for at in [(0, 0), (0, 1), (0, 9)] {
        assert_eq!(delta(&null, at, &[D]), 0);
    }
    let mut null = store.clone();
    null[2..6].fill(0);
    assert!(VarStore::read(&null).is_none());
    // 差分の表が、ない領域を指す
    let store = var_store(1, &[vec![[0, D, D]]], &[VarData { regions: vec![7], ..good.clone() }]);
    assert_eq!(delta(&store, (0, 0), &[D]), 0);
    // 大きい方で書く列が、列の数より多い（words の欄は表の頭から 2 バイト目）。読めるだけのバイトが後ろにあっても差分 0
    let mut store = var_store(1, &[vec![[0, D, D]]], &[VarData { rows: vec![vec![5]; 9], ..good }]);
    let at = usize::try_from(u32::from_be_bytes(store[8..12].try_into().unwrap())).unwrap();
    store[at + 3] = 2;
    assert_eq!(delta(&store, (0, 0), &[D]), 0);
    // どこで切れても落ちない
    let store = var_store(
        2,
        &[vec![[0, D, D]; 2]],
        &[VarData { regions: vec![0], words: 1, long: true, rows: vec![vec![70_000]; 3] }],
    );
    assert_eq!(delta(&store, (0, 2), &[D, D]), 70_000 << 16);
    for n in 0..store.len() {
        let b = budget();
        if let Some(s) = VarStore::read(&store[..n]) {
            let k = s.scalars(&b, &[Coord(D), Coord(D)]).unwrap();
            assert_eq!(s.delta(&b, 0, 2, k.as_slice()).unwrap(), 0, "{n}");
        }
    }
}

/// 軸と領域の数の頭打ち・形の番号。
#[test]
fn caps() {
    let store = |axes: u16, regions: usize| var_store(axes, &vec![vec![[0, D, D]; usize::from(axes)]; regions], &[]);
    assert!(VarStore::read(&store(64, 1)).is_some() && VarStore::read(&store(65, 1)).is_none());
    assert!(VarStore::read(&store(1, 2048)).is_some() && VarStore::read(&store(1, 2049)).is_none());
    // 差分の表の列の数（同じ領域を何度でも指せる）
    let wide = |n: usize| {
        let data = VarData { regions: vec![0; n], words: 0, long: false, rows: vec![vec![1; n]] };
        delta(&var_store(1, &[vec![[0, D, D]]], &[data]), (0, 0), &[D])
    };
    assert_eq!((wide(2048), wide(2049)), (2048 << 16, 0));
    // 軸が 0：領域は大きさ 0 の記録なので 1 つもない
    let b = budget();
    let zero = store(0, 3);
    assert_eq!(VarStore::read(&zero).unwrap().scalars(&b, &[]).unwrap().len(), 0);
    let mut two = store(1, 1);
    two[1] = 2;
    assert!(VarStore::read(&two).is_none());
}

#[test]
fn rounding_is_half_up() {
    for (d, want) in [
        (0, 0),
        (0x7fff, 0),
        (0x8000, 1),
        (-0x8000, 0),
        (-0x8001, -1),
        (0x1_8000, 2),
        (-0x1_8000, -1),
        (i64::MAX, i32::MAX),
        (i64::MIN, i32::MIN),
    ] {
        assert_eq!(round_delta(d), want, "{d}");
    }
}

/// 乱数の領域と座標で、重みが正確な分数の積から決まった誤差の内（軸ごとに丸めは 2 回、1 回 1/2 単位まで）。
#[test]
fn scalars_are_close_to_exact() {
    let mut rng = ChaCha::from_u64(0x5eed_0a01);
    let pick = |rng: &mut ChaCha| i16::try_from(rng.below(2 * D as u64 + 1) as i64 - i64::from(D)).unwrap();
    let mut partial = 0;
    for _ in 0..3000 {
        let axes = 1 + rng.below(4) as usize;
        let region: Vec<[i16; 3]> = (0..axes)
            .map(|_| {
                let mut r = [pick(&mut rng), pick(&mut rng), pick(&mut rng)];
                r.sort_unstable();
                r
            })
            .collect();
        let coords: Vec<i16> = (0..axes).map(|_| pick(&mut rng)).collect();
        // 正確な分数
        let (mut num, mut den) = (1i128, 1i128);
        for (&c, r) in coords.iter().zip(&region) {
            let [s, p, e] = r.map(i128::from);
            let c = i128::from(c);
            let (n, d) = if (s < 0 && e > 0) || p == 0 || c == p {
                (1, 1)
            } else if c <= s || c >= e {
                (0, 1)
            } else if c < p {
                (c - s, p - s)
            } else {
                (e - c, e - p)
            };
            (num, den) = (num * n, den * d);
        }
        let store = var_store(axes as u16, &[region], &[]);
        let b = budget();
        let cs: Vec<Coord> = coords.iter().map(|&c| Coord(c)).collect();
        let got = i128::from(VarStore::read(&store).unwrap().scalars(&b, &cs).unwrap().as_slice()[0]);
        assert!((got * den - (num << 16)).abs() <= den * axes as i128, "{coords:?} {got}");
        partial += usize::from(got > 0 && got < 1 << 16);
    }
    assert!(partial > 300, "途中の重みの例が少ない（{partial}）");
}

/// 払う手間は、領域 × 軸と、行の差分の数で決まる。
#[test]
fn pays_by_the_counts() {
    let store = var_store(
        3,
        &vec![vec![[0, D, D]; 3]; 5],
        &[VarData { regions: vec![0, 1, 2, 3], words: 0, long: false, rows: vec![vec![1; 4]] }],
    );
    let b = budget();
    let s = VarStore::read(&store).unwrap();
    let k = s.scalars(&b, &[]).unwrap();
    assert_eq!(b.work(), cost::ALLOC_STEP + 5 * (3 * cost::VAR_AXIS + cost::OP_STEP + cost::copy(4)));
    let before = b.work();
    s.delta(&b, 0, 0, k.as_slice()).unwrap();
    assert_eq!(b.work() - before, cost::OP_STEP + 4 * cost::VAR_DELTA);
}

/// 番号の写し：16 ビットに入らない差分の表の番号は、回さず「ない表」。形 1 の項の数は 32 ビット。写しの外は最後の項。
#[test]
fn index_maps_with_large_numbers() {
    let wide = index_map(1, 4, 4, &[(0x1_0001, 2), (0xffff, 15), (1, 3)]);
    let map = IndexMap::read(&wide).unwrap();
    assert_eq!([0, 1, 2, 9].map(|k| map.get(k).unwrap()), [(0xffff, 2), (0xffff, 15), (1, 3), (1, 3)]);
    let mut entries = vec![(1, 0); 0x1_0002];
    entries[0x1_0001] = (2, 5);
    let long = index_map(1, 1, 4, &entries);
    let map = IndexMap::read(&long).unwrap();
    assert_eq!([1, 2, 0x1_0000, 0x1_0001].map(|k| map.get(k).unwrap()), [(1, 0), (1, 0), (1, 0), (2, 5)]);
}
