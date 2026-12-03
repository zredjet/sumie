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

/// [`hair_edge`] の区間を `out` に足す（None なら足さない）。
fn push_hair(a: Point, b: Point, out: &mut MVec<'_, Edge>) -> Result<(), Error> {
    match hair_edge(a, b) {
        Some(e) => out.push(e),
        None => Ok(()),
    }
}

/// 区間（両端の x・y）。
type Seg = ((f64, f64), (f64, f64));

/// 区間を描いた α の表（src-over で重ねる。黒・不透明）。
fn draw(segs: &[Seg], w: i64, h: i64) -> Vec<Vec<u8>> {
    let b = B::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut edges = MVec::new(&b);
    for &((ax, ay), (bx, by)) in segs {
        push_hair(Point::new(ax, ay), Point::new(bx, by), &mut edges).unwrap();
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
        push_hair(Point::new(ax, ay), Point::new(bx, by), &mut edges).unwrap();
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
    // Chrome は傾きを 16.16 の固定小数で足していくので、列 14・17 で 1 違う（173・90。閉じた式の床で求める。既知の差）
    assert_eq!(
        row(&img, 24, 2, 21),
        vec![4, 34, 62, 89, 117, 145, 172, 200, 228, 255, 228, 200, 172, 145, 117, 89, 62, 34, 4]
    );
    // 急な線（y が主軸）
    let img = draw(&[((7.25, 2.25), (9.25, 20.75))], 40, 24);
    // Chrome との 1 の差（固定小数の足し算）：行 11 の列 7・8（Chrome は 64・191）、行 14 の列 8・9（237・18）、行 17 の
    // 列 8・9（154・101）
    assert_eq!(col(&img, 6, 2, 5), vec![42, 29, 1]);
    assert_eq!(col(&img, 7, 2, 14), vec![148, 226, 254, 230, 202, 174, 147, 119, 91, 63, 36, 8]);
    assert_eq!(col(&img, 8, 5, 21), vec![25, 53, 81, 108, 136, 164, 192, 219, 247, 236, 209, 181, 153, 126, 98, 52]);
    assert_eq!(col(&img, 9, 14, 21), vec![19, 46, 74, 102, 129, 157, 138]);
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
            push_hair(Point::new(ax, ay), Point::new(bx, by), &mut edges).unwrap();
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
    push_hair(Point::new(0.5, 0.5), Point::new(1000.5, 100.5), &mut edges).unwrap();
    let e = edges.as_slice()[0];
    // y が 50 の近く（x が 500 の近く）だけ
    let r = PixelBox { x0: 0, y0: 50, x1: 1001, y1: 51 };
    let s = hair_steps(&e, &r);
    assert!((10..=30).contains(&s), "{s}");
    let r = PixelBox { x0: 0, y0: 200, x1: 1001, y1: 210 };
    assert_eq!(hair_steps(&e, &r), 0);
    // 箱の外の巨大な点も切ってから直す
    let mut edges = MVec::new(&b);
    push_hair(Point::new(-1e30, 5.5), Point::new(1e30, 5.5), &mut edges).unwrap();
    let r = PixelBox { x0: 0, y0: 0, x1: 100, y1: 10 };
    assert_eq!(hair_steps(&edges.as_slice()[0], &r), 100);
    // 長さ 0・有限でない点は足さない
    let mut edges = MVec::new(&b);
    push_hair(Point::new(3.0, 3.0), Point::new(3.0, 3.0), &mut edges).unwrap();
    push_hair(Point::new(f64::NAN, 3.0), Point::new(3.0, 3.0), &mut edges).unwrap();
    push_hair(Point::new(3.001, 3.0), Point::new(3.002, 3.0), &mut edges).unwrap();
    assert!(edges.is_empty());
}
