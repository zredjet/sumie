#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::budget::Budget as B;
use crate::cancel::Never;
use crate::error::Stage;
use crate::mem::MVec;

/// 左上 0 の `w × h` の格子（要る範囲は格子の全体）。
fn whole(w: i64, h: i64, tiled: bool) -> HairGrid {
    let b = PixelBox { x0: 0, y0: 0, x1: w, y1: h };
    HairGrid::new(b, b, tiled)
}

/// 1 枚の格子（`w × h`）で [`hair_tile_edges`] の区間を `out` に足す。
fn push_hair(a: Point, b: Point, w: i64, h: i64, out: &mut MVec<'_, Edge>) -> Result<(), Error> {
    let g = whole(w, h, false);
    let b2 = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    hair_tile_edges(a, b, &g, &b2, &mut |e| out.push(e))
}

/// 区間（両端の x・y）。
type Seg = ((f64, f64), (f64, f64));

/// 区間を描いた α の表（src-over で重ねる。黒・不透明）。
fn draw(segs: &[Seg], w: i64, h: i64) -> Vec<Vec<u8>> {
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut edges = MVec::new(&b);
    for &((ax, ay), (bx, by)) in segs {
        push_hair(Point::new(ax, ay), Point::new(bx, by), w, h, &mut edges).unwrap();
    }
    let mut img = vec![vec![0u8; w as usize]; h as usize];
    let r = PixelBox { x0: 0, y0: 0, x1: w, y1: h };
    for e in edges.as_slice() {
        hair_segment(e, &r, &b, &mut |x, y, a| {
            let d = &mut img[y as usize][x as usize];
            let inv = 255 - u32::from(a);
            *d = (u32::from(a) + (u32::from(*d) * inv + 127) / 255) as u8;
            Ok(())
        })
        .unwrap();
    }
    img
}

/// 区間ごとの α（置いた順。区間ごとの (x, y, α) の並び）。
fn puts(segs: &[Seg], r: PixelBox) -> Vec<Vec<(i64, i64, u8)>> {
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut out = Vec::new();
    for &((ax, ay), (bx, by)) in segs {
        let mut edges = MVec::new(&b);
        push_hair(Point::new(ax, ay), Point::new(bx, by), r.x1, r.y1, &mut edges).unwrap();
        let mut v = Vec::new();
        for e in edges.as_slice() {
            hair_segment(e, &r, &b, &mut |x, y, a| {
                v.push((x, y, a));
                Ok(())
            })
            .unwrap();
        }
        out.push(v);
    }
    out
}

fn row(img: &[Vec<u8>], y: usize, x0: usize, x1: usize) -> Vec<u8> {
    img[y][x0..x1].to_vec()
}

fn col(img: &[Vec<u8>], x: usize, y0: usize, y1: usize) -> Vec<u8> {
    (y0..y1).map(|y| img[y][x]).collect()
}

/// 水平な線：端の列は区間がかかる長さで薄め、副軸の 2 画素に 255 − a と a を分ける（Chrome（Skia の CPU）の描いたものと
/// 同じ値。scratchpad の f/probe/h1）。
#[test]
fn horizontal_lines_match_chrome() {
    let img = draw(&[((2.25, 3.5), (10.75, 3.5))], 24, 40);
    assert_eq!(row(&img, 3, 1, 12), vec![0, 191, 255, 255, 255, 255, 255, 255, 255, 191, 0]);
    assert_eq!(row(&img, 2, 0, 24), vec![0; 24]);
    assert_eq!(row(&img, 4, 0, 24), vec![0; 24]);
    let img = draw(&[((2.25, 7.25), (10.75, 7.25))], 24, 40);
    assert_eq!(row(&img, 6, 2, 11), vec![47, 63, 63, 63, 63, 63, 63, 63, 47]);
    assert_eq!(row(&img, 7, 2, 11), vec![144, 192, 192, 192, 192, 192, 192, 192, 144]);
    let img = draw(&[((2.0, 11.0), (10.0, 11.0))], 24, 40);
    assert_eq!(row(&img, 10, 1, 11), vec![0, 127, 127, 127, 127, 127, 127, 127, 127, 0]);
    assert_eq!(row(&img, 11, 1, 11), vec![0, 128, 128, 128, 128, 128, 128, 128, 128, 0]);
    // 1/64 画素の床（15.1 → 15 + 6/64）
    let img = draw(&[((2.6, 15.1), (10.3, 15.1))], 24, 40);
    assert_eq!(row(&img, 14, 2, 11), vec![41, 103, 103, 103, 103, 103, 103, 103, 30]);
    assert_eq!(row(&img, 15, 2, 11), vec![61, 152, 152, 152, 152, 152, 152, 152, 45]);
    // 1 列の中の短い区間は長さで薄める
    let img = draw(&[((2.4, 19.5), (2.9, 19.5))], 24, 40);
    assert_eq!(row(&img, 19, 1, 4), vec![0, 127, 0]);
    let img = draw(&[((22.2, 17.5), (22.25, 17.5))], 40, 24);
    assert_eq!(img[17][22], 15);
}

/// 浅い線・急な線・45° の線（Chrome の描いたものと同じ値。scratchpad の f/probe/h1・v1）。
#[test]
fn sloped_lines_match_chrome() {
    let img = draw(&[((2.25, 23.5), (20.75, 25.5))], 24, 40);
    assert_eq!(row(&img, 23, 2, 11), vec![186, 221, 193, 166, 138, 110, 83, 55, 27]);
    // 傾きは 16.16 の固定小数（0 へ切り捨て）で足していく（列 14・17 の 173・90。ADR-185）
    assert_eq!(
        row(&img, 24, 2, 21),
        vec![4, 34, 62, 89, 117, 145, 172, 200, 228, 255, 228, 200, 173, 145, 117, 90, 62, 34, 4]
    );
    // 急な線（y が主軸）。行 11 の列 7・8（64・191）、行 14 の列 8・9（237・18）、行 17 の列 8・9（154・101）も Chrome と同じ
    let img = draw(&[((7.25, 2.25), (9.25, 20.75))], 40, 24);
    assert_eq!(col(&img, 6, 2, 5), vec![42, 29, 1]);
    assert_eq!(col(&img, 7, 2, 14), vec![148, 226, 254, 230, 202, 174, 147, 119, 91, 64, 36, 8]);
    assert_eq!(col(&img, 8, 5, 21), vec![25, 53, 81, 108, 136, 164, 191, 219, 247, 237, 209, 181, 154, 126, 98, 52]);
    assert_eq!(col(&img, 9, 14, 21), vec![18, 46, 74, 101, 129, 157, 138]);
    // 45° は y が主軸で、列の中心にちょうど乗るので 1 画素の幅
    let img = draw(&[((12.25, 2.25), (20.75, 10.75))], 40, 24);
    for k in 0..9 {
        let want = if k == 0 || k == 8 { 191 } else { 255 };
        assert_eq!(img[2 + k][12 + k], want);
        assert_eq!(img[2 + k][13 + k], 0);
        assert_eq!(img[2 + k][11 + k], 0);
    }
}

/// 継ぎ目・往復・密な折れ線は区間ごとに置く（継ぎ目の列は両側の端の端数を 2 度置く。Chrome は src-over で重ねて薄く
/// なる。scratchpad の f/probe/j1）。
#[test]
fn joins_put_each_segment() {
    let r = PixelBox { x0: 0, y0: 0, x1: 40, y1: 30 };
    let p = puts(&[((2.5, 2.5), (10.5, 2.5)), ((10.5, 2.5), (10.5, 8.5))], r);
    assert!(p[0].contains(&(10, 2, 127)));
    assert!(p[1].contains(&(10, 2, 127)));
    assert_eq!(p[0].len(), 9);
    // 1 画素の長さの区間を 8 つ：中の列は 2 度ずつ 127
    let segs: Vec<_> = (0..8).map(|k| ((14.5 + k as f64, 13.5), (15.5 + k as f64, 13.5))).collect();
    let p = puts(&segs, r);
    for (k, s) in p.iter().enumerate() {
        assert_eq!(s, &vec![(14 + k as i64, 13, 127), (15 + k as i64, 13, 127)]);
    }
    // 列の境の継ぎ目は 2 度置かない
    let p = puts(&[((2.5, 12.5), (6.0, 12.5)), ((6.0, 12.5), (10.5, 12.5))], r);
    assert_eq!(p[0].last(), Some(&(5, 12, 255)));
    assert_eq!(p[1].first(), Some(&(6, 12, 255)));
    // V の字（x が主軸、傾き −3/4）
    let img = draw(&[((2.5, 18.5), (6.5, 15.5))], 40, 30);
    assert_eq!(col(&img, 2, 15, 20), vec![0, 0, 0, 127, 0]);
    assert_eq!(col(&img, 3, 15, 20), vec![0, 0, 191, 64, 0]);
    assert_eq!(col(&img, 4, 15, 20), vec![0, 127, 128, 0, 0]);
    assert_eq!(col(&img, 5, 15, 20), vec![63, 192, 0, 0, 0]);
    assert_eq!(col(&img, 6, 14, 17), vec![0, 127, 0]);
}

/// 範囲の描画：どの範囲で切っても、全体を描いた値の切り出しと同じで、回る列は範囲にかかる列だけ（ADR-30）。
#[test]
fn regions_match_the_whole() {
    let segs = [
        ((1.3, 10.3), (301.6, 30.9)),
        ((5.7, 2.2), (9.1, 77.9)),
        ((70.0, 70.0), (3.0, 3.25)),
        ((40.2, 60.8), (90.6, 1.1)),
        ((-30.5, 40.5), (130.25, 40.5)),
        ((20.5, -10.0), (20.5, 100.0)),
    ];
    let whole = draw(&segs, 96, 80);
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    for (x0, y0, x1, y1) in
        [(0, 0, 96, 80), (3, 5, 17, 9), (40, 30, 41, 31), (10, 0, 90, 2), (50, 20, 96, 80), (0, 39, 96, 42)]
    {
        let r = PixelBox { x0, y0, x1, y1 };
        let mut img = vec![vec![0u8; 96]; 80];
        for &((ax, ay), (bx, by)) in &segs {
            let mut edges = MVec::new(&b);
            push_hair(Point::new(ax, ay), Point::new(bx, by), 96, 80, &mut edges).unwrap();
            for e in edges.as_slice() {
                let steps = hair_steps(e, &r);
                let mut n = 0u64;
                let mut cols = std::collections::BTreeSet::new();
                hair_segment(e, &r, &b, &mut |x, y, a| {
                    assert!(x >= x0 && x < x1 && y >= y0 && y < y1);
                    let d = &mut img[y as usize][x as usize];
                    let inv = 255 - u32::from(a);
                    *d = (u32::from(a) + (u32::from(*d) * inv + 127) / 255) as u8;
                    n += 1;
                    cols.insert(if (e.x1 - e.x0).unsigned_abs() > (e.y1 - e.y0).unsigned_abs() { x } else { y });
                    Ok(())
                })
                .unwrap();
                assert!(cols.len() as u64 <= steps, "{e:?} {r:?}");
                assert!(n <= 2 * steps);
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                assert_eq!(img[y as usize][x as usize], whole[y as usize][x as usize], "{x} {y} {r:?}");
            }
        }
    }
}

/// 回る列の数は、範囲の行にかからない列を数えない（長い浅い線が範囲の上を通る）。
#[test]
fn steps_skip_rows_outside() {
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut edges = MVec::new(&b);
    push_hair(Point::new(0.5, 0.5), Point::new(1000.5, 100.5), 1001, 210, &mut edges).unwrap();
    let e = edges.as_slice()[0];
    // y が 50 の近く（x が 500 の近く）だけ
    let r = PixelBox { x0: 0, y0: 50, x1: 1001, y1: 51 };
    let s = hair_steps(&e, &r);
    assert!((10..=30).contains(&s), "{s}");
    let r = PixelBox { x0: 0, y0: 200, x1: 1001, y1: 210 };
    assert_eq!(hair_steps(&e, &r), 0);
    // 箱の外の巨大な点も切ってから直す
    let mut edges = MVec::new(&b);
    push_hair(Point::new(-1e30, 5.5), Point::new(1e30, 5.5), 100, 10, &mut edges).unwrap();
    let r = PixelBox { x0: 0, y0: 0, x1: 100, y1: 10 };
    assert_eq!(hair_steps(&edges.as_slice()[0], &r), 100);
    // 長さ 0・有限でない点は足さない
    let mut edges = MVec::new(&b);
    push_hair(Point::new(3.0, 3.0), Point::new(3.0, 3.0), 100, 10, &mut edges).unwrap();
    push_hair(Point::new(f64::NAN, 3.0), Point::new(3.0, 3.0), 100, 10, &mut edges).unwrap();
    push_hair(Point::new(3.001, 3.0), Point::new(3.002, 3.0), 100, 10, &mut edges).unwrap();
    assert!(edges.is_empty());
}

/// 試験の乱数（線形合同。0〜1）。
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
}

/// タイルの境の近く・境に沿う・巨大・長さ 0・45° を混ぜた区間（[`hair_point`] で丸めた点）。
fn chord(r: &mut Lcg, w: f64, h: f64) -> (Point, Point) {
    let anywhere = |r: &mut Lcg, m: f64| Point::new(r.range(-m, w + m), r.range(-m, h + m));
    let seam = |r: &mut Lcg| [254.0, 255.0, 508.0, 509.0][(r.next() * 4.0) as usize] + r.range(-3.0, 3.0);
    let (a, b) = match (r.next() * 9.0) as u32 {
        0 => (anywhere(r, 60.0), anywhere(r, 60.0)),
        1 => {
            let a = anywhere(r, 4.0);
            (a, Point::new(a.x + r.range(-12.0, 12.0), a.y + r.range(-12.0, 12.0)))
        }
        2 => {
            let y = seam(r);
            (Point::new(r.range(-10.0, w + 10.0), y), Point::new(r.range(-10.0, w + 10.0), y + r.range(-2.0, 2.0)))
        }
        3 => {
            let x = seam(r);
            (Point::new(x, r.range(-10.0, h + 10.0)), Point::new(x + r.range(-2.0, 2.0), r.range(-10.0, h + 10.0)))
        }
        4 => (Point::new(r.range(-1e7, -1e6), r.range(-1e6, 1e6)), Point::new(r.range(1e6, 1e7), r.range(-1e6, 1e6))),
        5 => {
            let a = Point::new(seam(r), seam(r));
            (a, Point::new(a.x + r.range(-4.0, 4.0), a.y + r.range(-4.0, 4.0)))
        }
        6 => {
            let a = Point::new(seam(r), seam(r));
            (a, a)
        }
        7 => {
            let (x, y, d) = (r.range(-20.0, w), r.range(-20.0, h), r.range(-600.0, 600.0));
            (Point::new(x, y), Point::new(x + d, y + d))
        }
        _ => {
            let a = anywhere(r, 2.0);
            (a, Point::new(r.range(-2000.0, w + 2000.0), a.y + r.range(-0.6, 0.6)))
        }
    };
    (hair_point(a), hair_point(b))
}

/// Chrome のタイル（ADR-186 (1)）：中身は 0〜254・255〜508…（254 画素ごと）、描く矩形は 254i から 256 画素で、どちらも
/// キャンバスの端で切る。中身の始めがキャンバスの内にあるタイルだけ（幅 256・510・764 は最後のタイルの中身が 1 画素。
/// Chrome の画素で確かめた。scratchpad の f/r5/edge）。pattern のタイルの中身は 1 枚。
#[test]
fn chrome_tiles_follow_the_canvas() {
    let grid = whole;
    for (n, k) in [(1, 1), (255, 1), (256, 2), (509, 2), (510, 3), (763, 3), (764, 4)] {
        assert_eq!(grid(n, 10, true).tile_of(n - 1) + 1, k, "{n}");
    }
    let g = grid(600, 520, true);
    assert_eq!((g.interior(0, &g.x), g.raster(0, &g.x)), ((0, 255), (0, 0, 256)));
    assert_eq!((g.interior(1, &g.x), g.raster(1, &g.x)), ((255, 509), (254, 254, 510)));
    assert_eq!((g.interior(2, &g.x), g.raster(2, &g.x)), ((509, 600), (508, 508, 600)));
    assert_eq!(tile_interior(g.code(2, 1)), PixelBox { x0: 509, y0: 255, x1: 763, y1: 509 });
    assert_eq!(tile_interior(g.code(0, 0)), PixelBox { x0: -FAR, y0: -FAR, x1: 255, y1: 255 });
    let one = grid(600, 520, false);
    assert_eq!(
        (one.tile_of(599), one.interior(0, &one.x), one.raster(0, &one.x), one.code(0, 0)),
        (0, (0, 600), (0, 0, 600), 0)
    );
    assert_eq!(tile_interior(0), PixelBox { x0: -FAR, y0: -FAR, x1: FAR, y1: FAR });
    // 1 つのタイルに収まる矩形
    assert!(g.one_cell([10.0, 10.0, 240.0, 240.0], 3.0));
    assert!(!g.one_cell([10.0, 10.0, 253.0, 240.0], 3.0));
    assert!(g.one_cell([-500.0, 300.0, 100.0, 400.0], 3.0));
    assert!(!g.one_cell([f64::NAN, 0.0, 1.0, 1.0], 3.0));
    assert!(one.one_cell([-1e9, -1e9, 1e9, 1e9], 3.0));
}

/// 選んだタイルだけで描いた画素は、すべてのタイルで切って描いた画素と同じ（タイルの選び方が画素の届くタイルを落とさない）。
/// 画素はどれも 1 つのタイルの区間だけが置く。
#[test]
fn chosen_tiles_cover_every_pixel() {
    let (w, h) = (700i64, 560i64);
    let g = whole(w, h, true);
    let canvas = PixelBox { x0: 0, y0: 0, x1: w, y1: h };
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut r = Lcg(7);
    for _ in 0..4000 {
        let (a, c) = chord(&mut r, w as f64, h as f64);
        let mut got = Vec::new();
        hair_tile_edges(a, c, &g, &b, &mut |e| {
            hair_segment(&e, &canvas, &b, &mut |x, y, al| {
                got.push((x, y, al));
                Ok(())
            })
        })
        .unwrap();
        let mut want = Vec::new();
        for tx in 0..=g.tile_of(w - 1) {
            for ty in 0..=g.tile_of(h - 1) {
                if let Some(e) = tile_edge(a, c, &g, tx, ty) {
                    hair_segment(&e, &canvas, &b, &mut |x, y, al| {
                        want.push((x, y, al));
                        Ok(())
                    })
                    .unwrap();
                }
            }
        }
        got.sort();
        want.sort();
        assert_eq!(got, want, "{a:?} {c:?}");
        let mut at: Vec<_> = want.iter().map(|&(x, y, _)| (x, y)).collect();
        at.dedup();
        assert_eq!(at.len(), want.len(), "{a:?} {c:?}");
    }
}

/// 見積もりの数（[`hair_tile_more`]）は、計画が選ぶタイルの数 − 1 以上（端を 0.5 画素まで延ばした区間と、長さ 0 の区間の
/// 横の区間でも）。1 本ずつ見ない区間の上限（[`hair_tile_generic`]）も、キャンバスを 1.1 画素広げた箱の中の長さで超えない。
#[test]
fn tile_counts_bound_the_plan() {
    let (w, h) = (900i64, 780i64);
    let g = whole(w, h, true);
    let b = B::new(Stage::Estimate, u64::MAX, u64::MAX, &Never);
    let count = |a: Point, c: Point| {
        let mut n = 0u64;
        let major_x = (c.x - a.x).abs() > (c.y - a.y).abs();
        for_tiles(a, c, &g, &PLAN_MARGINS, major_x, &mut |_, k0, k1| {
            n += (k1 - k0 + 1) as u64;
            Ok(())
        })
        .unwrap();
        n
    };
    let inside = |a: Point, c: Point| {
        let m = PLAN_MARGINS.clip;
        let Some((p, q)) = crate::raster::clip_y(a, c, -m, h as f64 + m) else { return 0.0 };
        let Some((p, q)) = crate::raster::clip_x(p, q, -m, w as f64 + m) else { return 0.0 };
        crate::math::hypot(q.x - p.x, q.y - p.y)
    };
    let mut r = Lcg(11);
    let mut multi = 0;
    for _ in 0..20000 {
        let (a, c) = chord(&mut r, w as f64, h as f64);
        let more = hair_tile_more(a, c, &g, &b).unwrap();
        let n = count(a, c);
        multi += usize::from(n > 1);
        assert!(n <= 1 + more, "{a:?} {c:?} {n} {more}");
        assert!(n <= 1 + hair_tile_generic(1, inside(a, c)), "{a:?} {c:?} {n}");
        // 端を延ばした区間（長さ 0 の区間は横に延ばす）
        let len = crate::math::hypot(c.x - a.x, c.y - a.y);
        let (ux, uy) = if len > 0.0 { ((c.x - a.x) / len, (c.y - a.y) / len) } else { (1.0, 0.0) };
        let (s0, s1) = (r.range(0.0, 0.5), r.range(0.0, 0.5));
        let a2 = hair_point(Point::new(a.x - ux * s0, a.y - uy * s0));
        let c2 = hair_point(Point::new(c.x + ux * s1, c.y + uy * s1));
        assert!(count(a2, c2) <= 1 + more, "{a:?} {c:?} → {a2:?} {c2:?}");
    }
    assert!(multi > 2000, "{multi}");
    // 1 枚の格子は 1 本
    let one = whole(w, h, false);
    assert_eq!(hair_tile_more(Point::new(-5.0, 3.0), Point::new(5000.0, 700.0), &one, &b).unwrap(), 0);
    assert_eq!(hair_tile_generic(3, 250.0), 15);
}

/// タイルで切った区間の範囲の描画：どの範囲で切っても全体を描いた値の切り出しと同じで、回る列は範囲とタイルの中身に
/// かかる列だけ（ADR-30）。
#[test]
fn tiled_regions_match_the_whole() {
    let (w, h) = (600i64, 520i64);
    let g = whole(w, h, true);
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut r = Lcg(3);
    let mut edges = MVec::new(&b);
    for _ in 0..60 {
        let (a, c) = chord(&mut r, w as f64, h as f64);
        hair_tile_edges(a, c, &g, &b, &mut |e| edges.push(e)).unwrap();
    }
    let paint = |r: &PixelBox, img: &mut Vec<Vec<u8>>| {
        for e in edges.as_slice() {
            let steps = hair_steps(e, r);
            let mut n = 0u64;
            let mut cols = std::collections::BTreeSet::new();
            hair_segment(e, r, &b, &mut |x, y, a| {
                assert!(x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1);
                let d = &mut img[y as usize][x as usize];
                let inv = 255 - u32::from(a);
                *d = (u32::from(a) + (u32::from(*d) * inv + 127) / 255) as u8;
                n += 1;
                cols.insert(if (e.x1 - e.x0).unsigned_abs() > (e.y1 - e.y0).unsigned_abs() { x } else { y });
                Ok(())
            })
            .unwrap();
            assert!(cols.len() as u64 <= steps && n <= 2 * steps, "{e:?} {r:?}");
        }
    };
    let whole_box = PixelBox { x0: 0, y0: 0, x1: w, y1: h };
    let mut whole = vec![vec![0u8; w as usize]; h as usize];
    paint(&whole_box, &mut whole);
    for (x0, y0, x1, y1) in
        [(250, 250, 260, 260), (240, 500, 520, 520), (254, 0, 256, 520), (100, 253, 600, 257), (508, 508, 511, 511)]
    {
        let rb = PixelBox { x0, y0, x1, y1 };
        let mut img = vec![vec![0u8; w as usize]; h as usize];
        paint(&rb, &mut img);
        for y in y0..y1 {
            for x in x0..x1 {
                assert_eq!(img[y as usize][x as usize], whole[y as usize][x as usize], "{x} {y} {rb:?}");
            }
        }
    }
}

/// 要る範囲が格子（キャンバス）の外へ出る側は端のタイルを延ばす（ADR-204）：タイル 0 は負の側をすべて受け（局所の原点は 0
/// のまま）、正の側はキャンバスの外へもタイルを同じ間隔で続けて要る範囲の端で切る。1 枚の格子は描く矩形を延ばす（局所の
/// 原点は格子の左上のまま）。画素は要る範囲の内だけに置き、キャンバスの外の画素も置く。
#[test]
fn need_beyond_the_grid_extends_the_edge_tiles() {
    let canvas = PixelBox { x0: 0, y0: 0, x1: 600, y1: 520 };
    let need = PixelBox { x0: -300, y0: -40, x1: 900, y1: 560 };
    let g = HairGrid::new(canvas, need, true);
    assert_eq!((g.interior(0, &g.x), g.raster(0, &g.x)), ((-300, 255), (0, -300, 256)));
    assert_eq!((g.interior(2, &g.x), g.raster(2, &g.x)), ((509, 763), (508, 508, 764)));
    assert_eq!(g.tile_of(899), 3);
    assert_eq!((g.interior(3, &g.x), g.raster(3, &g.x)), ((763, 900), (762, 762, 900)));
    assert_eq!((g.interior(0, &g.y), g.raster(0, &g.y)), ((-40, 255), (0, -40, 256)));
    assert_eq!((g.interior(2, &g.y), g.raster(2, &g.y)), ((509, 560), (508, 508, 560)));
    // 符号の中身は要る範囲の端を覆う（タイル 0 は負の側へ限りがない）
    assert_eq!(tile_interior(g.code(0, 2)), PixelBox { x0: -FAR, y0: 509, x1: 255, y1: 763 });
    assert_eq!(tile_interior(g.code(3, 0)), PixelBox { x0: 763, y0: -FAR, x1: 1017, y1: 255 });
    let one = HairGrid::new(canvas, need, false);
    assert_eq!((one.interior(0, &one.x), one.raster(0, &one.x)), ((-300, 900), (0, -300, 900)));
    assert_eq!((one.interior(0, &one.y), one.raster(0, &one.y)), ((-40, 560), (0, -40, 560)));
    // 要る範囲の左上から右下へ渡る区間：主軸の列は要る範囲の内で途切れず、画素は要る範囲の内だけ
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let (a, c) = (hair_point(Point::new(-450.3, -160.7)), hair_point(Point::new(1000.2, 590.1)));
    for grid in [g, one] {
        let mut px = Vec::new();
        hair_tile_edges(a, c, &grid, &b, &mut |e| {
            hair_segment(&e, &need, &b, &mut |x, y, al| {
                px.push((x, y, al));
                Ok(())
            })
        })
        .unwrap();
        assert!(px.iter().all(|&(x, y, _)| x >= need.x0 && x < need.x1 && y >= need.y0 && y < need.y1));
        let mut cols: Vec<i64> = px.iter().map(|&(x, _, _)| x).collect();
        cols.sort_unstable();
        cols.dedup();
        assert!(cols.windows(2).all(|w| w[1] == w[0] + 1), "{cols:?}");
        assert!(cols[0] < -200 && *cols.last().unwrap() > 800, "{:?} {:?}", cols.first(), cols.last());
        assert!(px.iter().any(|&(x, y, _)| x < 0 && y < 0));
    }
}

/// 選んだタイルだけで描いた画素は、要る範囲にかかるすべてのタイルで切って描いた画素と同じで、画素はどれも 1 つのタイルの
/// 区間だけが置く（要る範囲が格子の外へ出る形・格子の内の形。ADR-204）。範囲で切った描画は全体の切り出しと同じ。
#[test]
fn chosen_tiles_cover_every_pixel_of_the_need() {
    let canvas = PixelBox { x0: 0, y0: 0, x1: 700, y1: 560 };
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut r = Lcg(19);
    for need in [
        PixelBox { x0: -330, y0: -45, x1: 1020, y1: 600 },
        PixelBox { x0: 120, y0: 260, x1: 530, y1: 515 },
        PixelBox { x0: -7, y0: 300, x1: 260, y1: 900 },
    ] {
        let g = HairGrid::new(canvas, need, true);
        for k in 0..1500 {
            // 半分はキャンバスの継ぎ目の近く、半分は要る範囲の全体
            let (a, c) = if k % 2 == 0 {
                chord(&mut r, 700.0, 560.0)
            } else {
                let (a, c) = chord(&mut r, need.width() as f64, need.height() as f64);
                let at = |p: Point| hair_point(Point::new(p.x + need.x0 as f64, p.y + need.y0 as f64));
                (at(a), at(c))
            };
            let mut got = Vec::new();
            hair_tile_edges(a, c, &g, &b, &mut |e| {
                hair_segment(&e, &need, &b, &mut |x, y, al| {
                    got.push((x, y, al));
                    Ok(())
                })
            })
            .unwrap();
            let mut want = Vec::new();
            for tx in g.tile_of(need.x0)..=g.tile_of(need.x1 - 1) {
                for ty in g.tile_of(need.y0)..=g.tile_of(need.y1 - 1) {
                    if let Some(e) = tile_edge(a, c, &g, tx, ty) {
                        hair_segment(&e, &need, &b, &mut |x, y, al| {
                            want.push((x, y, al));
                            Ok(())
                        })
                        .unwrap();
                    }
                }
            }
            got.sort_unstable();
            want.sort_unstable();
            assert_eq!(got, want, "{need:?} {a:?} {c:?}");
            let mut at: Vec<_> = want.iter().map(|&(x, y, _)| (x, y)).collect();
            at.dedup();
            assert_eq!(at.len(), want.len(), "{need:?} {a:?} {c:?}");
            // 範囲（負の原点を含む）で切った描画は全体の切り出し
            let sub = PixelBox { x0: need.x0 + 3, y0: need.y0 + 5, x1: need.x0 + 260, y1: need.y1 - 2 };
            let mut part = Vec::new();
            hair_tile_edges(a, c, &g, &b, &mut |e| {
                hair_segment(&e, &sub, &b, &mut |x, y, al| {
                    part.push((x, y, al));
                    Ok(())
                })
            })
            .unwrap();
            part.sort_unstable();
            let cut: Vec<_> = want
                .iter()
                .copied()
                .filter(|&(x, y, _)| x >= sub.x0 && x < sub.x1 && y >= sub.y0 && y < sub.y1)
                .collect();
            assert_eq!(part, cut, "{need:?} {sub:?} {a:?} {c:?}");
        }
    }
}

/// 要る範囲 ⊆ 格子なら、区間の辺は格子の全体を要る範囲にしたときの辺のうち要る範囲にかかるものと同じ（タイルと描く矩形は
/// 格子だけで決まる：filter の層の中身の値がキャンバスに描いた値と同じ。ADR-204）。1 枚の格子も同じ。
#[test]
fn need_inside_the_grid_keeps_the_grid_edges() {
    let canvas = PixelBox { x0: 0, y0: 0, x1: 700, y1: 560 };
    let need = PixelBox { x0: 100, y0: 250, x1: 530, y1: 515 };
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut r = Lcg(23);
    for tiled in [true, false] {
        let (gw, gn) = (whole(700, 560, tiled), HairGrid::new(canvas, need, tiled));
        for _ in 0..3000 {
            let (a, c) = chord(&mut r, 700.0, 560.0);
            let (mut ew, mut en) = (Vec::new(), Vec::new());
            hair_tile_edges(a, c, &gw, &b, &mut |e| {
                ew.push(e);
                Ok(())
            })
            .unwrap();
            hair_tile_edges(a, c, &gn, &b, &mut |e| {
                en.push(e);
                Ok(())
            })
            .unwrap();
            assert!(en.iter().all(|e| ew.contains(e)), "{a:?} {c:?}");
            let paint = |es: &[Edge]| {
                let mut px = Vec::new();
                for e in es {
                    hair_segment(e, &need, &b, &mut |x, y, al| {
                        px.push((x, y, al));
                        Ok(())
                    })
                    .unwrap();
                }
                px.sort_unstable();
                px
            };
            assert_eq!(paint(&en), paint(&ew), "{a:?} {c:?}");
        }
    }
}

/// 要る範囲が格子の外へ出ても、見積もりの数（[`hair_tile_more`]）は計画が選ぶタイルの数 − 1 以上で、1 本ずつ見ない区間の
/// 上限（[`hair_tile_generic`]）も要る範囲を 1.1 画素広げた箱の中の長さで超えない（ADR-204）。
#[test]
fn tile_counts_bound_the_plan_with_a_need() {
    let canvas = PixelBox { x0: 0, y0: 0, x1: 900, y1: 780 };
    let need = PixelBox { x0: -520, y0: -300, x1: 1400, y1: 1010 };
    let g = HairGrid::new(canvas, need, true);
    let b = B::new(Stage::Estimate, u64::MAX, u64::MAX, &Never);
    let count = |a: Point, c: Point| {
        let mut n = 0u64;
        let major_x = (c.x - a.x).abs() > (c.y - a.y).abs();
        for_tiles(a, c, &g, &PLAN_MARGINS, major_x, &mut |_, k0, k1| {
            n += (k1 - k0 + 1) as u64;
            Ok(())
        })
        .unwrap();
        n
    };
    let inside = |a: Point, c: Point| {
        let m = PLAN_MARGINS.clip;
        let Some((p, q)) = crate::raster::clip_y(a, c, need.y0 as f64 - m, need.y1 as f64 + m) else { return 0.0 };
        let Some((p, q)) = crate::raster::clip_x(p, q, need.x0 as f64 - m, need.x1 as f64 + m) else { return 0.0 };
        crate::math::hypot(q.x - p.x, q.y - p.y)
    };
    let mut r = Lcg(29);
    let mut multi = 0;
    for k in 0..20000 {
        let (a, c) = if k % 2 == 0 {
            chord(&mut r, 900.0, 780.0)
        } else {
            let (a, c) = chord(&mut r, need.width() as f64, need.height() as f64);
            let at = |p: Point| hair_point(Point::new(p.x + need.x0 as f64, p.y + need.y0 as f64));
            (at(a), at(c))
        };
        let more = hair_tile_more(a, c, &g, &b).unwrap();
        let n = count(a, c);
        multi += usize::from(n > 1);
        assert!(n <= 1 + more, "{a:?} {c:?} {n} {more}");
        assert!(n <= 1 + hair_tile_generic(1, inside(a, c)), "{a:?} {c:?} {n}");
    }
    assert!(multi > 2000, "{multi}");
}
