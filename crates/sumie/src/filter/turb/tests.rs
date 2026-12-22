//! feTurbulence の式の試験（M4 の単位 E2e。ADR-216）：形（オクターブ・周波数）・格子の表（仕様の乱数の参照の値・種の端・勾配の
//! 量子化）・つなぎ目の周波数の直し・点・1 画素の値・あふれる点・色・手間の内。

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
use crate::filter::{K_EMPTY, K_TURB, PRIM_ZERO, TABLE_VOID};
use crate::geom::Transform;
use crate::tree::filter::P_TURBULENCE;

/// feTurbulence 1 つの filter を持つ木。
fn tree(attrs: &str) -> Tree {
    let src = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><filter id=\"f\"><feTurbulence {attrs}/></filter>\
         <rect width=\"4\" height=\"4\" filter=\"url(#f)\"/></svg>"
    );
    let d = crate::doc::parse(src.as_bytes(), &crate::style::ParseOptions::DEFAULT, &Never).unwrap();
    d.build(&crate::fuzzing::fuzz_resources(), &Never).unwrap()
}

/// 変形 `m`（a・d・e・f）と部分領域 `sub`（ユーザー単位）の計画の枠。
fn frame(m: [f64; 4], sub: Option<[f64; 4]>) -> PrimCx {
    let [a, d, e, f] = m;
    PrimCx {
        m: Transform { a, b: 0.0, c: 0.0, d, e, f },
        ms: [a, d],
        unit: [0.0, 0.0, 1.0, 1.0],
        region: [0.0, 0.0, 8.0, 8.0],
        sub,
    }
}

const PLAIN: [f64; 4] = [1.0, 1.0, 0.0, 0.0];

/// 木のプリミティブ 0 を箱 `z` で描く計画のプリミティブ（形を決めたあと）。
fn prim_of(t: &Tree, cx: &PrimCx, z: PixelBox) -> PlanPrim {
    let p = t.prims.as_slice()[0];
    assert_eq!(p.kind, P_TURBULENCE);
    let s = p.nums[0] as usize;
    let mut q = PRIM_ZERO;
    (q.sub, q.zone, q.aux, q.slot) = (z, z, 0, 0);
    shape(&p, &t.prim_nums.as_slice()[s..s + p.nums[1] as usize], cx, &mut q);
    q
}

/// 表（作れなければ None）。作れた表は、払った手間も [`table_work`] と、長さも [`table_len`] とちょうど同じ。作れ
/// なければ何も足さず、手間は [`table_work`] の内。
fn table(t: &Tree, q: &PlanPrim, cx: &PrimCx) -> Option<Vec<f32>> {
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut out = MVec::with_capacity(&b, 1 + TABLE).unwrap();
    // 表の頭に前の表がある形（断っても前の分を汚さない）
    out.push(7.0f32).unwrap();
    let before = b.work();
    let ok = build(t, q, cx, &mut out, &b).unwrap();
    let spent = b.work() - before;
    if ok {
        assert_eq!(spent, table_work(q))
    } else {
        assert!(spent <= table_work(q))
    }
    let v = out.as_slice();
    assert_eq!(v[0], 7.0);
    assert_eq!(v.len() as u64 - 1, if ok { table_len(q) } else { 0 });
    assert!(v.iter().all(|x| x.is_finite()));
    ok.then(|| v[1..].to_vec())
}

/// 計画のプリミティブ `q` と表 `tab` で、箱 `z` の絵（乗算済みの RGBA8）を描く。払った手間は [`work`] とちょうど同じ（払わない
/// ループは中止も上限も効かないので、内に収まるだけでは足りない）。
fn painted(q: &PlanPrim, tab: &[f32], z: PixelBox) -> Vec<u8> {
    let n = z.area() as usize * 4;
    let mut px = vec![9u8; n];
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    paint(q, z, (&mut px, n), tab, &b).unwrap();
    assert_eq!(b.work(), work(q, z));
    px
}

/// 属性 `attrs` の箱 [`Z`] の絵。
fn picture(attrs: &str, cx: &PrimCx) -> Vec<u8> {
    let t = tree(attrs);
    let mut q = prim_of(&t, cx, Z);
    assert_eq!(q.kind, K_TURB, "{attrs}");
    let tab = if table_len(&q) == 0 { None } else { table(&t, &q, cx) };
    if tab.is_none() {
        q.aux = TABLE_VOID;
    }
    painted(&q, &tab.unwrap_or_default(), Z)
}

const Z: PixelBox = PixelBox { x0: 0, y0: 0, x1: 24, y1: 16 };

/// 形：オクターブは 9 で頭打ち、負と turbulence の 0 は空、周波数 0・0（書かない・読めない・片方でも負）は雑音なし
/// （fractalNoise は灰、turbulence は空）。
#[test]
fn shapes_follow_the_octaves_and_the_frequency() {
    let cx = frame(PLAIN, None);
    let of = |attrs: &str| {
        let q = prim_of(&tree(attrs), &cx, Z);
        (q.kind, q.d[0], q.keep)
    };
    let fr = "type=\"fractalNoise\"";
    for (o, n) in [("1", 1), ("2", 2), ("8", 8), ("9", 9), ("10", 9), ("4000", 9), ("2147483647", 9), ("4000000000", 1)]
    {
        assert_eq!(of(&format!("baseFrequency=\".1\" numOctaves=\"{o}\"")), (K_TURB, n, 0), "{o}");
        assert_eq!(of(&format!("{fr} baseFrequency=\".1\" numOctaves=\"{o}\"")), (K_TURB, n, 1), "{o}");
    }
    for o in ["-1", "-2147483648"] {
        assert_eq!(of(&format!("baseFrequency=\".1\" numOctaves=\"{o}\"")).0, K_EMPTY);
        assert_eq!(of(&format!("{fr} baseFrequency=\".1\" numOctaves=\"{o}\"")).0, K_EMPTY);
        assert_eq!(of(&format!("{fr} numOctaves=\"{o}\"")).0, K_EMPTY);
    }
    assert_eq!(of("baseFrequency=\".1\" numOctaves=\"0\"").0, K_EMPTY);
    assert_eq!(of(&format!("{fr} baseFrequency=\".1\" numOctaves=\"0\"")), (K_TURB, 0, 1));
    for f in ["", "0", "abc", "-1 2", "2 -1", "1 2 3"] {
        let f = if f.is_empty() { String::new() } else { format!("baseFrequency=\"{f}\"") };
        assert_eq!(of(&f).0, K_EMPTY, "{f}");
        assert_eq!(of(&format!("{fr} {f}")), (K_TURB, 0, 1), "{f}");
    }
    assert_eq!(of("baseFrequency=\"0 .1\""), (K_TURB, 1, 0));
    // 表は雑音のあるものだけが持つ
    let q = prim_of(&tree(&format!("{fr} numOctaves=\"3\"")), &cx, Z);
    assert_eq!((table_len(&q), table_work(&q)), (0, 0));
    let q = prim_of(&tree("baseFrequency=\"1\""), &cx, Z);
    assert_eq!(table_len(&q), 2314);
}

/// 仕様（SVG 1.1 §15.24）の乱数：種 1 から 10,000 回目の値は 1,043,618,065（Park と Miller の確かめの値）。種は 0 の向きに
/// 切り捨て、±2147483520 で頭打ち、0 以下は −s + 1。
#[test]
fn the_random_numbers_are_the_specified_ones() {
    let mut s = 1u64;
    for _ in 0..10_000 {
        next(&mut s);
    }
    assert_eq!(s, 1_043_618_065);
    for (seed, want) in [
        (0.0, 1),
        (-0.0, 1),
        (1.0, 1),
        (1.99, 1),
        (0.99, 1),
        (-0.99, 1),
        (-1.0, 2),
        (-7.5, 8),
        (3.0, 3),
        (2_147_483_520.0, 2_147_483_520),
        (1e30, 2_147_483_520),
        (-1e30, 2_147_483_521),
        (-2_147_483_648.0, 2_147_483_521),
    ] {
        let s = setup_seed(seed);
        assert_eq!(s, want, "{seed}");
        assert!((1..RAND_M).contains(&s), "{seed}");
    }
    // 漸化式の値は 1〜2³¹ − 2 に留まる（種の両端から）
    for seed in [1, RAND_M - 1, 2_147_483_521] {
        let mut s = seed;
        for _ in 0..5_000 {
            assert!((1..RAND_M).contains(&next(&mut s)));
        }
    }
}

/// 格子の表：並べ替えは 0〜255 の並べ替え、勾配は長さ 1（量子化で 1/32767.5 まで動く）か 0 の近く。どの種でも値は有限で、
/// 種が違えば違う表。
#[test]
fn lattices_hold_a_permutation_and_unit_gradients() {
    let make = |seed: f64| {
        let (mut sel, mut grad) = (vec![0.0f32; LATTICE], vec![0.0f32; LATTICE * GRAD]);
        lattice(seed, &mut sel, &mut grad);
        (sel, grad)
    };
    for seed in [0.0, 3.0, -9.0, 1e30, -1e30, 77_777.0] {
        let (sel, grad) = make(seed);
        let mut seen = [false; LATTICE];
        for v in &sel {
            assert_eq!(v.fract(), 0.0);
            assert!(!core::mem::replace(&mut seen[*v as usize], true), "{seed}");
        }
        for g in grad.chunks(GRAD) {
            for ch in 0..4 {
                let (x, y) = (f64::from(g[ch]), f64::from(g[ch + 4]));
                let l = (x * x + y * y).sqrt();
                assert!((l - 1.0).abs() < 1e-4 || l < 1e-4, "{seed}：{l}");
            }
        }
    }
    assert_ne!(make(1.0), make(2.0));
    // 種 0 と 1 は同じ乱数の列
    assert_eq!(make(0.0), make(1.0));
    // 成分ごとに 256 の勾配を続けて引く：1 つ目の成分の頭の勾配は乱数の 1・2 個目、2 つ目の成分は 513・514 個目
    let mut s = 3u64;
    let r: Vec<u64> = (0..514).map(|_| next(&mut s)).collect();
    let (_, grad) = make(3.0);
    for (ch, at) in [(0usize, 0usize), (1, 512)] {
        let v = |i: usize| ((r[at + i] % 512) as f64 - 256.0) / 256.0;
        let l = (v(0) * v(0) + v(1) * v(1)).sqrt();
        assert!((f64::from(grad[ch]) - v(0) / l).abs() < 4e-5, "{ch}");
        assert!((f64::from(grad[ch + 4]) - v(1) / l).abs() < 4e-5, "{ch}");
    }
}

/// 勾配の成分は 16 ビットに量子化して戻す：端はちょうど ±1、0 はちょうど 0 には戻らない。長さ 0 の勾配は 0 のまま渡す。
#[test]
fn gradients_are_quantized_to_sixteen_bits() {
    assert_eq!(quantize(1.0), 1.0);
    assert_eq!(quantize(-1.0), -1.0);
    let zero = quantize(0.0);
    assert!(zero != 0.0 && zero.abs() <= 1.0 / 32_767.5, "{zero}");
    for i in 0..=2_000u16 {
        let v = f32::from(i) / 1_000.0 - 1.0;
        assert!((quantize(v) - v).abs() <= 1.6e-5, "{v}");
        // 2 度当てても同じ
        assert_eq!(quantize(quantize(v)), quantize(v), "{v}");
    }
    assert_eq!(unit(0.0, 0.0), [0.0; 2]);
    assert_eq!(unit(-1.0, 0.0), [-1.0, 0.0]);
    assert_eq!(unit(0.0, 0.5), [0.0, 1.0]);
}

/// つなぎ目：タイルに格子が整数個入る前後の周波数のうち比の近い方に直し、格子の数を四捨五入の整数で返す。大きさは整数へ
/// 切り捨て、どちらかが 1 未満なら何もしない。周波数 0 の軸は 0 のまま。前の周波数が 0 なら後ろ。
#[test]
fn stitching_adjusts_the_frequency_to_whole_cells() {
    // 40 × 0.03 = 1.2 → 前 1/40 = 0.025（比 1.2）、後ろ 2/40 = 0.05（比 1.67）。40 × 0.045 = 1.8 → 後ろ
    assert_eq!(stitch([0.03, 0.045], [40.0, 40.0]), ([1.0 / 40.0, 2.0 / 40.0], [1.0, 2.0]));
    // 端数は切り捨てる
    assert_eq!(stitch([0.03, 0.045], [40.9, 40.5]), stitch([0.03, 0.045], [40.0, 40.0]));
    // ちょうど入る周波数は変えない
    assert_eq!(stitch([0.5, 0.25], [40.0, 8.0]), ([0.5, 0.25], [20.0, 2.0]));
    // 1 つも入らない周波数は 1 つ入る周波数に
    assert_eq!(stitch([0.001, 0.5], [40.0, 8.0]), ([1.0 / 40.0, 0.5], [1.0, 4.0]));
    assert_eq!(stitch([0.0, 0.5], [40.0, 8.0]), ([0.0, 0.5], [0.0, 4.0]));
    for size in [[0.9, 40.0], [40.0, 0.9], [0.0, 0.0], [-5.0, 9.0], [f64::INFINITY, 9.0]] {
        assert_eq!(stitch([0.03, 0.5], size), ([0.03, 0.5], [0.0, 0.0]), "{size:?}");
    }
    // 格子の数は i32 の上限で頭打ち
    assert_eq!(stitch([1e30, 0.5], [40.0, 8.0]).1, [2_147_483_648.0, 4.0]);
}

/// 点：画素の中心をユーザー単位に戻して 0.5 を足し、周波数を掛ける。原点（箱の左上の 1 画素手前）を変えても、端数のない写しでは
/// 同じ点。
#[test]
fn points_are_user_space_pixel_centers_plus_a_half() {
    let t = tree("baseFrequency=\"0.5 0.25\"");
    for (m, x, want) in [
        (PLAIN, 0, [0.5, 0.25]),
        (PLAIN, 7, [4.0, 2.0]),
        ([2.0, 2.0, 0.0, 0.0], 7, [2.125, 1.0625]),
        ([-1.0, 1.0, 8.0, -4.0], 7, [0.5, 3.0]),
        ([0.5, 4.0, 3.0, 2.0], 1, [-1.25, 0.09375]),
    ] {
        for z in [Z, PixelBox { x0: 5, y0: 3, x1: 9, y1: 9 }, PixelBox { x0: -9, y0: -4, x1: 9, y1: 9 }] {
            let cx = frame(m, None);
            let tab = table(&t, &prim_of(&t, &cx, z), &cx).unwrap();
            let tab = Table::of(&tab).unwrap();
            assert_eq!([tab.point(0, x), tab.point(1, x)], want, "{m:?} {x} {z:?}");
        }
    }
    // 写しのずらしは、f32 に丸めたずらしと原点の差に f32 の逆を掛けたもの（f64 で差を取ると、
    // ずらしが大きいとき、普通の周波数で ±1、大きな周波数ではもっと違う）
    let e = 1234.567f32;
    assert_eq!(inverse(1.0, 1234.567, 1233.0), (1.0, -(e - 1233.0)));
    assert_ne!(e - 1233.0, (1234.567f64 - 1233.0) as f32);
    assert_eq!(inverse(0.7, 1234.567, 1233.0), (1.0 / 0.7f32, -(e - 1233.0) * (1.0 / 0.7f32)));
}

/// 格子の角（点がどの軸も整数）では雑音は 0：turbulence は透明、fractalNoise は灰。画素の値は描く区域の取り方に依らない。
#[test]
fn values_depend_only_on_the_pixel() {
    let cx = frame(PLAIN, None);
    // 周波数 2：点は (x + 1)·2 でどれも整数
    assert!(picture("baseFrequency=\"2\"", &cx).iter().all(|&v| v == 0));
    let gray = picture("type=\"fractalNoise\" baseFrequency=\"2\"", &cx);
    assert!(gray.chunks(4).all(|p| p == [64, 64, 64, 128]), "{:?}", &gray[..4]);
    assert_eq!(picture("type=\"fractalNoise\" numOctaves=\"4\"", &cx), gray);
    for attrs in [
        "baseFrequency=\"0.31 0.17\" numOctaves=\"4\" seed=\"5\"",
        "type=\"fractalNoise\" baseFrequency=\"0.13\" numOctaves=\"9\"",
        "stitchTiles=\"stitch\" baseFrequency=\"0.13\" numOctaves=\"3\"",
    ] {
        let cx = frame([1.3, 0.7, 2.5, -1.5], Some([1.0, 1.0, 12.5, 9.5]));
        let t = tree(attrs);
        let q = prim_of(&t, &cx, Z);
        let tab = table(&t, &q, &cx).unwrap();
        let all = painted(&q, &tab, Z);
        assert!(all.chunks(4).any(|p| p != &all[..4]), "{attrs}");
        for z in [
            PixelBox { x0: 3, y0: 2, x1: 17, y1: 11 },
            PixelBox { x0: 23, y0: 15, x1: 24, y1: 16 },
            PixelBox { x0: 0, y0: 7, x1: 24, y1: 8 },
        ] {
            let part = painted(&q, &tab, z);
            for y in z.y0..z.y1 {
                for x in z.x0..z.x1 {
                    let a = ((y * 24 + x) * 4) as usize;
                    let b = (((y - z.y0) * (z.x1 - z.x0) + x - z.x0) * 4) as usize;
                    assert_eq!(all[a..a + 4], part[b..b + 4], "{attrs} {x} {y}");
                }
            }
        }
    }
}

/// あふれる値は、使う値に NaN・∞ を入れずに透明：有限でない写し・つなぎ目の周波数のあふれは表を作らず、点がどれかのオクターブであふれる
/// 画素だけを透明にする（ほかの画素は描く）。
#[test]
fn overflowing_values_are_transparent() {
    let fr = "type=\"fractalNoise\"";
    let none = |attrs: &str, cx: &PrimCx| {
        let t = tree(attrs);
        table(&t, &prim_of(&t, cx, Z), cx).is_none()
    };
    let clear = |attrs: &str, cx: &PrimCx| picture(attrs, cx).iter().all(|&v| v == 0);
    // 1/a があふれる・ずらしがあふれる変形
    for m in [[1e-40, 1.0, 0.0, 0.0], [1.0, 1e-45, 0.0, 0.0], [1e-30, 1.0, 1e20, 0.0], [1e-60, 1.0, 0.0, 0.0]] {
        let (attrs, cx) = (format!("{fr} baseFrequency=\".1\""), frame(m, None));
        assert!(none(&attrs, &cx) && clear(&attrs, &cx), "{m:?}");
    }
    // つなぎ目の幅 × 周波数があふれる
    let cx = frame(PLAIN, Some([0.0, 0.0, 40.0, 30.0]));
    let attrs = format!("{fr} stitchTiles=\"stitch\" baseFrequency=\"3e38\"");
    assert!(none(&attrs, &cx) && clear(&attrs, &cx));
    // 点のあふれ：x の点 (x + 1)·f（オクターブごとに 2 倍）が f32 の最大を超える画素だけ
    let cx = frame(PLAIN, None);
    for (oct, first) in [(1, 11), (3, 2)] {
        let px = picture(&format!("{fr} baseFrequency=\"3e37 0.1\" numOctaves=\"{oct}\""), &cx);
        for (i, p) in px.chunks(4).enumerate() {
            assert_eq!(p[3] == 0, i % 24 >= first, "{oct} {i}");
        }
    }
    // 点は有限でも、あとのオクターブであふれるなら描かない（NaN は色の段で 0 に切られるので、絵だけでは分からない）
    let (max, half) = (f32::MAX, f32::MAX / 2.0);
    for (v, oct, want) in
        [(max, 1, true), (half, 2, true), (max, 2, false), (-half, 3, false), (2e36, 8, true), (2e36, 9, false)]
    {
        assert_eq!(fits(v, oct), want, "{v} {oct}");
    }
    assert!(!fits(f32::INFINITY, 1) && !fits(f32::NAN, 1));
    for v in ["3.4e38", "1e38 1e38"] {
        assert!(clear(&format!("{fr} baseFrequency=\"{v}\" numOctaves=\"9\""), &cx), "{v}");
    }
    // 大きくても有限の点は描く（格子の番号は i32 の端で止まる）
    for v in ["1e10", "1e20 3e30", "1e34"] {
        assert!(!clear(&format!("{fr} baseFrequency=\"{v}\" numOctaves=\"9\""), &cx), "{v}");
    }
    // 雑音のない灰は写しにも周波数にも依らない
    let cx = frame([1e-40, 1.0, 0.0, 0.0], None);
    assert_eq!(picture(&format!("{fr} numOctaves=\"0\" baseFrequency=\"3e38\""), &cx)[..4], [64, 64, 64, 128]);
}

/// 色：0〜1 に切ってから、切る前の α を掛けてまた切り、偶数への丸めで置く（乗算済みの色は α を超えない）。
#[test]
fn colors_are_premultiplied_by_the_unclamped_alpha() {
    assert_eq!(color([0.5; 4]), [64, 64, 64, 128]);
    assert_eq!(color([2.0, 0.5, -1.0, 1.0]), [255, 128, 0, 255]);
    // α 1.5：0.5 × 1.5 = 0.75
    assert_eq!(color([0.5, 0.9, 0.0, 1.5]), [191, 255, 0, 255]);
    assert_eq!(color([0.5, 1.0, 0.0, -0.5]), [0; 4]);
    for v in [f32::MIN, f32::MAX, -0.0] {
        let c = color([v; 4]);
        assert!(c[..3].iter().all(|&x| x <= c[3]));
    }
}

/// 画素 1 つの手間はオクターブの数に比例し、頭打ちの 9 でも中止を見る間隔の内。表の手間も内。大きな箱でもあふれない。計画の表と
/// 合わない位置・短い表は透明（落ちない）。
#[test]
fn work_scales_with_the_octaves() {
    assert_eq!(pixel_work(0), cost::TURB_PIXEL + cost::FILTER_PUT);
    assert_eq!(pixel_work(5) - pixel_work(4), cost::TURB_OCTAVE);
    assert!(pixel_work(TURB_OCTAVES) < crate::budget::CANCEL_INTERVAL);
    const { assert!(LATTICE_WORK < crate::budget::CANCEL_INTERVAL) };
    let mut q = PRIM_ZERO;
    (q.kind, q.d, q.keep, q.sub, q.zone, q.slot) = (K_TURB, [TURB_OCTAVES, 0], 1, Z, Z, 0);
    assert_eq!(work(&q, PixelBox::EMPTY), cost::OP_STEP);
    let huge = PixelBox { x0: -(1 << 40), y0: -(1 << 40), x1: 1 << 40, y1: 1 << 40 };
    assert_eq!(work(&q, huge), u64::MAX);
    assert_eq!(spreads(&q), Z);
    for (aux, tab) in
        [(TABLE_VOID, vec![]), (0, vec![]), (0, vec![1.0f32; HEAD]), (0, vec![1.0; TABLE - 1]), (9, vec![1.0; TABLE])]
    {
        q.aux = aux;
        assert!(painted(&q, &tab, Z).iter().all(|&v| v == 0), "{aux} {}", tab.len());
    }
}
