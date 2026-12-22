#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::indexing_slicing)]

use super::*;

/// 弧：画素の箱を 1 画素ずつ広げ、格子の内に写す。辺以上は全体。
#[test]
fn arcs_wrap_and_saturate() {
    assert_eq!(arc(2.3, 4.7, 10), (1, 5));
    assert_eq!(arc(-3.5, -1.2, 10), (5, 5));
    assert_eq!(arc(0.0, 20.0, 10), (0, 10));
    assert_eq!(arc(f64::NAN, 1.0, 10), (0, 10));
}

/// 双線形：画素の中心では画素そのもの、真ん中の点は 4 点の平均。端は繰り返す。
#[test]
fn sample_is_bilinear_with_wrap() {
    let t = PlanTile {
        g: Transform::IDENTITY,
        ref_inv: Transform::IDENTITY,
        w: 2,
        h: 1,
        template: 0,
        refs: 2,
        pad: 0,
        ref_node: 0,
        ref_box: [0; 4],
        win: [0, 2, 0, 1],
        items: [0, 0],
        px: 0,
    };
    let px = [255u8, 0, 0, 255, 0, 0, 255, 255];
    assert_eq!(sample(&t, &px, 0.5, 0.5), [255.0, 0.0, 0.0, 255.0]);
    assert_eq!(sample(&t, &px, 1.0, 0.5), [127.5, 0.0, 127.5, 255.0]);
    // 右の端の外は左の画素と混ぜる
    assert_eq!(sample(&t, &px, 2.0, 0.5), [127.5, 0.0, 127.5, 255.0]);
}

fn pattern_rec(tile: [f64; 2], to_node: Transform) -> PaintRec {
    PaintRec {
        to_node,
        geom: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        stops: [0, 0],
        kind: crate::tree::GRAD_PATTERN,
        spread: 0,
        linear_rgb: 0,
        pad: [0; 5],
        opacity: 1.0,
        tile,
    }
}

fn scale(sx: f64, sy: f64) -> Transform {
    Transform { a: sx, b: 0.0, c: 0.0, d: sy, e: 0.0, f: 0.0 }
}

/// 格子：列の長さを切り上げ（最小 1）、実数の面積が 2048² を超えれば縦横を同じ比で縮めてから切り上げる。描けない形は None。
#[test]
fn grids_ceil_shrink_and_refuse() {
    let g = grid_of(&pattern_rec([10.0, 4.0], Transform::IDENTITY), &scale(1.25, 2.0)).unwrap();
    assert_eq!((g.w, g.h), (13, 8));
    assert_eq!((g.g.a, g.g.d), (1.3, 2.0));
    // 1 未満は 1
    let g = grid_of(&pattern_rec([0.1, 0.1], Transform::IDENTITY), &Transform::IDENTITY).unwrap();
    assert_eq!((g.w, g.h), (1, 1));
    // 4096 × 4096 は 2048 × 2048 に縮める
    let g = grid_of(&pattern_rec([4096.0, 4096.0], Transform::IDENTITY), &Transform::IDENTITY).unwrap();
    assert_eq!((g.w, g.h), (2048, 2048));
    // 縮めたあとに片方が 1 未満なら切り上げで面積が上限を超えうる（Chrome と同じ式）
    let g = grid_of(&pattern_rec([1.0e-2, 1.0e9], Transform::IDENTITY), &Transform::IDENTITY).unwrap();
    assert_eq!(g.w, 1);
    assert!(f64::from(g.w) * f64::from(g.h) > TILE_AREA_MAX);
    // 幅 0・変形の潰れ・非有限は None
    assert!(grid_of(&pattern_rec([0.0, 4.0], Transform::IDENTITY), &Transform::IDENTITY).is_none());
    assert!(grid_of(&pattern_rec([4.0, 4.0], Transform::IDENTITY), &scale(0.0, 1.0)).is_none());
    assert!(grid_of(&pattern_rec([4.0, 4.0], Transform::IDENTITY), &scale(f64::INFINITY, 1.0)).is_none());
    // 辺は f32 で切り上げる（Chrome と同じ）：50 × 0.6 は f64 で 30 ちょうど、f32 で 30.000001。25 × 0.28 は f64 で 7.000…01、
    // f32 で 7 ちょうど
    let g = grid_of(&pattern_rec([50.0, 25.0], Transform::IDENTITY), &scale(0.6, 0.28)).unwrap();
    assert_eq!((g.w, g.h), (31, 7));
    // 倍率の組み合わせは、因子を f32 に丸めて項ごとに倍精度で掛けて足し f32 に丸める：0.4 × 0.4 は 0.16000001 なので
    // 100 の辺は 16.000002 で 17（f64 で掛けてから丸めると 0.16 で 16）
    let g = grid_of(&pattern_rec([100.0, 100.0], scale(0.4, 0.4)), &scale(0.4, 0.4)).unwrap();
    assert_eq!((g.w, g.h), (17, 17));
    // 2048² の縮めも f32：3344² は 2049²（f64 なら 2048²）
    let g = grid_of(&pattern_rec([3344.0, 3344.0], Transform::IDENTITY), &Transform::IDENTITY).unwrap();
    assert_eq!((g.w, g.h), (2049, 2049));
    // 列の長さの 2 乗が f32 で下にあふれて 0 になる倍率も f64 で求める（2⁻⁸⁰ の 2 乗は f32 で 0。2⁸² × 2⁻⁸⁰ = 4）
    let tiny = 1.0 / 1_208_925_819_614_629_174_706_176.0;
    let g = grid_of(
        &pattern_rec([4_835_703_278_458_516_698_824_704.0, 4_835_703_278_458_516_698_824_704.0], Transform::IDENTITY),
        &scale(tiny, tiny),
    )
    .unwrap();
    assert_eq!((g.w, g.h), (4, 4));
    // 列の長さの 2 乗が f32 であふれる倍率は f64 で求める
    // （2⁻⁵⁰ × 2⁷⁰ = 2²⁰。2⁷⁰ の 2 乗は f32 の最大を超える）
    let g = grid_of(
        &pattern_rec([1.0 / 1_125_899_906_842_624.0, 1.0], Transform::IDENTITY),
        &scale(1_180_591_620_717_411_303_424.0, 1.0),
    )
    .unwrap();
    assert_eq!((g.w, g.h), (1_048_576, 1));
    // to_node の平行移動は格子の大きさと g に効かず、inv にだけ効く
    let a = grid_of(&pattern_rec([4.0, 4.0], Transform::IDENTITY), &Transform::IDENTITY).unwrap();
    let mv = Transform { e: 17.0, f: 11.0, ..Transform::IDENTITY };
    let b = grid_of(&pattern_rec([4.0, 4.0], mv), &Transform::IDENTITY).unwrap();
    assert_eq!(TileKey::of(0, &a), TileKey::of(0, &b));
    assert_ne!((a.inv.e, a.inv.f), (b.inv.e, b.inv.f));
}

/// 描く順：依存の辺の後順（内が先）。辺は外の番号の順。菱形の依存でも 1 度ずつ。
#[test]
fn order_is_post_order() {
    let b = crate::budget::Budget::new(crate::error::Stage::Plan, u64::MAX, u64::MAX, &crate::cancel::Never);
    let deps = [
        TileDep { outer: 0, inner: 1 },
        TileDep { outer: 0, inner: 2 },
        TileDep { outer: 1, inner: 3 },
        TileDep { outer: 2, inner: 3 },
    ];
    let o = order(5, &deps, &b).unwrap();
    assert_eq!(o.as_slice(), [3, 1, 2, 0, 4]);
    let o = order(3, &[], &b).unwrap();
    assert_eq!(o.as_slice(), [0, 1, 2]);
}

/// 参照の足し方：同じ節で格子への写しが同じなら箱を合わせ、写しが違う（塗りと線の to_node の平行移動が違う）か違う節なら全体。
#[test]
fn refs_merge_only_with_the_same_mapping() {
    let rec = pattern_rec([40.0, 40.0], Transform::IDENTITY);
    let grid = grid_of(&rec, &Transform::IDENTITY).unwrap();
    let bx = |x0: i64, y0: i64, x1: i64, y1: i64| PixelBox { x0, y0, x1, y1 };
    let id = ref_id(None, 3);
    let mut t = new_tile(&grid, 0, id, &bx(10, 10, 25, 25));
    assert_eq!(t.win, [9, 17, 9, 17]);
    add_ref(&mut t, id, &bx(9, 9, 26, 26), &grid.inv);
    assert_eq!((t.refs, t.win), (1, [8, 19, 8, 19]));
    // 同じ節・同じ鍵で写しが違う（線の pattern の x・y）
    let moved = grid_of(
        &pattern_rec([40.0, 40.0], Transform { e: 17.0, f: 11.0, ..Transform::IDENTITY }),
        &Transform::IDENTITY,
    )
    .unwrap();
    assert_eq!(TileKey::of(0, &grid), TileKey::of(0, &moved));
    add_ref(&mut t, id, &bx(9, 9, 26, 26), &moved.inv);
    assert_eq!((t.refs, t.win), (2, [0, 40, 0, 40]));
    // 違う節
    let mut t = new_tile(&grid, 0, id, &bx(10, 10, 25, 25));
    add_ref(&mut t, ref_id(None, 4), &bx(10, 10, 25, 25), &grid.inv);
    assert_eq!((t.refs, t.win), (2, [0, 40, 0, 40]));
    // 違う仕事の同じ番号の節
    assert_ne!(ref_id(Some(0), 3), ref_id(None, 3));
    // 空の箱の参照は数えない（窓も変えない）。空の箱で始めたタイルは、次の空でない参照がただ 1 つの参照になる
    let mut t = new_tile(&grid, 0, id, &PixelBox::EMPTY);
    assert_eq!((t.refs, t.win), (0, [0, 0, 0, 0]));
    add_ref(&mut t, ref_id(None, 9), &PixelBox::EMPTY, &moved.inv);
    assert_eq!((t.refs, t.win), (0, [0, 0, 0, 0]));
    add_ref(&mut t, ref_id(None, 4), &bx(10, 10, 25, 25), &grid.inv);
    assert_eq!((t.refs, t.ref_node, t.win), (1, ref_id(None, 4), [9, 17, 9, 17]));
    add_ref(&mut t, ref_id(None, 5), &PixelBox::EMPTY, &grid.inv);
    assert_eq!((t.refs, t.win), (1, [9, 17, 9, 17]));
}

/// 窓は値に効かない：窓の画素だけを持つタイルと、格子の全体を持つタイルで、箱のどの画素も同じ色になる（原点が 2⁵³ を超えて
/// 1 画素の余白が丸めで消える所・大きな積が打ち消し合う所でも。S4 の 3 回目のレビューの重大：窓が狭くなり、関係のない参照を
/// 足して窓が全体になると絵が変わっていた）。
#[test]
fn windows_do_not_change_pixels() {
    let mut r = sumie_testkit::chacha::ChaCha::from_u64(218);
    let (mut part, mut huge) = (0u32, 0u32);
    for i in 0..60_000 {
        let (w, h) = (2 + r.below(60) as u32, 2 + r.below(40) as u32);
        let mag = f64::from_bits((1023 + 40 + r.below(24)) << 52);
        let mag = [1.0, 100.0, mag, mag, mag][r.below(5) as usize];
        let k = [1.0, 0.5, 0.25, 1.375, 0.999_999_999_9][r.below(5) as usize];
        let turn = r.chance(1, 4);
        // 箱の場所も大きくする（平行移動と打ち消し合って、格子の座標は小さい）
        let far = if r.chance(1, 4) { 1i64 << (30 + r.below(25)) } else { 0 };
        let mut v = || r.unit_f64() * 2.0 - 1.0;
        let (a, b, c, d) = if turn { (v(), v(), v(), v()) } else { (k, 0.0, 0.0, k) };
        let (e, f) = (v() * mag, v() * mag);
        let off = far as f64;
        let inv = Transform { a, b, c, d, e: e - (a + c) * off, f: f - (b + d) * off };
        let (x0, y0) = (far + r.below(40) as i64 - 20, far + r.below(40) as i64 - 20);
        let bx = PixelBox { x0, y0, x1: x0 + 1 + r.below(12) as i64, y1: y0 + 1 + r.below(12) as i64 };
        let mut t = PlanTile {
            g: Transform::IDENTITY,
            ref_inv: inv,
            w,
            h,
            template: 0,
            refs: 1,
            pad: 0,
            ref_node: 0,
            ref_box: [0; 4],
            win: [0, w, 0, h],
            items: [0, 0],
            px: 0,
        };
        let mut all = vec![0u8; (w * h * 4) as usize];
        r.fill(&mut all);
        let full = t;
        t.win = window_of(&bx, &inv, w, h);
        let [wx, ww, wy, wh] = t.win.map(|v| v as usize);
        let mut px = Vec::new();
        for y in wy..wy + wh {
            px.extend_from_slice(&all[(y * w as usize + wx) * 4..][..ww * 4]);
        }
        let smaller = ww < w as usize || wh < h as usize;
        part += u32::from(smaller);
        huge += u32::from(smaller && (mag > 1e14 || far > 1 << 46));
        for y in bx.y0..bx.y1 {
            for x in bx.x0..bx.x1 {
                let p = inv.apply(Point::new(x as f64 + 0.5, y as f64 + 0.5));
                let (got, want) = (sample(&t, &px, p.x, p.y), sample(&full, &all, p.x, p.y));
                assert_eq!(got, want, "{i}：({x}, {y}) 窓 {:?} / {w} × {h} {inv:?}", t.win);
            }
        }
    }
    assert!(part > 10_000 && huge > 500, "一部の窓 {part}・大きな座標で {huge}");
}

/// 窓は格子の中の 1 つの矩形：格子の端をまたぐ軸は全体（ADR-218）。箱が内にあれば窓も内（極端な原点・回した変形でも。見積もりの
/// 窓が計画の窓を含むので、置き場と描く手間の見積もりが計画の実際を下回らない）。
#[test]
fn windows_are_single_rectangles() {
    let at = |x0: i64, x1: i64| window_of(&PixelBox { x0, y0: 12, x1, y1: 20 }, &Transform::IDENTITY, 40, 40);
    // 内・左の端に接する（隣の 1 画素が端をまたぐ）・右の端にちょうど届く・右の端をまたぐ・2 周めの内・負の側・格子より広い
    for (x0, x1, want) in [
        (1, 20, [0, 21]),
        (0, 20, [0, 40]),
        (20, 39, [19, 21]),
        (20, 40, [0, 40]),
        (81, 100, [0, 21]),
        (-39, -20, [0, 21]),
        (5, 60, [0, 40]),
    ] {
        assert_eq!(at(x0, x1), [want[0], want[1], 11, 10], "{x0}..{x1}");
    }
    // 格子の座標が 2⁵² 未満なら使う区間のまま（途中の項が大きくても、打ち消し合えばよい）、以上なら全体。どちらも 40 の倍数の所
    let far = |x0: i64, e: f64| {
        window_of(&PixelBox { x0, y0: 12, x1: x0 + 19, y1: 20 }, &Transform { e, ..Transform::IDENTITY }, 40, 40)
    };
    let k = 40.0 * (1u64 << 46) as f64;
    for (x0, e, want) in [
        (1, k, [0, 21]),
        (1, -k, [0, 21]),
        (1 + (40 << 47), -2.0 * k, [0, 21]),
        (1, 2.0 * k, [0, 40]),
        (1, -2.0 * k, [0, 40]),
        (1, 1e300, [0, 40]),
    ] {
        assert_eq!(far(x0, e), [want[0], want[1], 11, 10], "{x0}・{e}");
    }
    // 積があふれて ∞・NaN になる角がある（全体に倒す）
    for (a, c) in [(f64::MAX, 0.0), (f64::MAX, f64::MIN), (f64::MIN, f64::MAX)] {
        for (x0, y0) in [(0, 0), (1, 1), (2, 2), (-3, 5)] {
            let inv = Transform { a, c, ..Transform::IDENTITY };
            let win = window_of(&PixelBox { x0, y0, x1: x0 + 3, y1: y0 + 3 }, &inv, 40, 40);
            assert_eq!([win[0], win[1]], [0, 40], "{a}・{c}・({x0}, {y0})");
        }
    }
    let mut r = sumie_testkit::chacha::ChaCha::from_u64(217);
    let mut part = 0;
    for i in 0..200_000 {
        let (w, h) = (1 + r.below(if i % 2 == 0 { 30 } else { 3000 }) as u32, 1 + r.below(50) as u32);
        let mag = [1.0, 1e3, 1e9, 1e14, 9e15, 1e17, 1e20][r.below(7) as usize];
        let k = [1.0, 0.999_999_999_9, 0.3, 7.7][r.below(4) as usize];
        let turn = r.chance(1, 2);
        let mut v = || r.unit_f64() * 2.0 - 1.0;
        let (a, b, c) = if turn { (v(), v(), v()) } else { (k, 0.0, 0.0) };
        let inv = Transform { a, b, c, d: k, e: v() * mag, f: v() * mag };
        // 外の箱と、その内の箱
        let mut span = |lo: i64, hi: i64| {
            let a = lo + r.below((hi - lo) as u64) as i64;
            (a, a + 1 + r.below((hi - a) as u64) as i64)
        };
        let (x, y) = (span(-50, 60), span(-50, 60));
        let (u, v) = (span(x.0, x.1), span(y.0, y.1));
        let win =
            |x: (i64, i64), y: (i64, i64)| window_of(&PixelBox { x0: x.0, y0: y.0, x1: x.1, y1: y.1 }, &inv, w, h);
        let (big, small) = (win(x, y), win(u, v));
        for (b, s, n) in [([big[0], big[1]], [small[0], small[1]], w), ([big[2], big[3]], [small[2], small[3]], h)] {
            for [at, len] in [b, s] {
                assert!(u64::from(at) + u64::from(len) <= u64::from(n), "{i}：{at} + {len} > {n}");
            }
            assert!(s[1] <= b[1], "{i}：内の窓 {s:?} ⊄ {b:?}（{n}）{inv:?}");
            part += u32::from(b[1] < n);
        }
    }
    assert!(part > 50_000, "一部の窓 {part}");
}
