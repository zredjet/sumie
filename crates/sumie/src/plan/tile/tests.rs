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
    let mut t = new_tile(&grid, 0, id, &bx(30, 30, 45, 45));
    assert_eq!(t.win, [29, 17, 29, 17]);
    add_ref(&mut t, id, &bx(29, 29, 46, 46), &grid.inv);
    assert_eq!((t.refs, t.win), (1, [28, 19, 28, 19]));
    // 同じ節・同じ鍵で写しが違う（線の pattern の x・y）
    let moved = grid_of(
        &pattern_rec([40.0, 40.0], Transform { e: 17.0, f: 11.0, ..Transform::IDENTITY }),
        &Transform::IDENTITY,
    )
    .unwrap();
    assert_eq!(TileKey::of(0, &grid), TileKey::of(0, &moved));
    add_ref(&mut t, id, &bx(29, 29, 46, 46), &moved.inv);
    assert_eq!((t.refs, t.win), (2, [0, 40, 0, 40]));
    // 違う節
    let mut t = new_tile(&grid, 0, id, &bx(30, 30, 45, 45));
    add_ref(&mut t, ref_id(None, 4), &bx(30, 30, 45, 45), &grid.inv);
    assert_eq!((t.refs, t.win), (2, [0, 40, 0, 40]));
    // 違う仕事の同じ番号の節
    assert_ne!(ref_id(Some(0), 3), ref_id(None, 3));
    // 空の箱の参照は数えない（窓も変えない）。空の箱で始めたタイルは、次の空でない参照がただ 1 つの参照になる
    let mut t = new_tile(&grid, 0, id, &PixelBox::EMPTY);
    assert_eq!((t.refs, t.win), (0, [0, 0, 0, 0]));
    add_ref(&mut t, ref_id(None, 9), &PixelBox::EMPTY, &moved.inv);
    assert_eq!((t.refs, t.win), (0, [0, 0, 0, 0]));
    add_ref(&mut t, ref_id(None, 4), &bx(30, 30, 45, 45), &grid.inv);
    assert_eq!((t.refs, t.ref_node, t.win), (1, ref_id(None, 4), [29, 17, 29, 17]));
    add_ref(&mut t, ref_id(None, 5), &PixelBox::EMPTY, &grid.inv);
    assert_eq!((t.refs, t.win), (1, [29, 17, 29, 17]));
}
