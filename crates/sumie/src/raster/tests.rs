#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;

/// 閉じた多角形（描く座標系の点）の辺を y0 の順に並べる。
fn edges_of(polys: &[&[(f64, f64)]], budget: &Budget<'_>) -> Vec<Edge> {
    let mut out = MVec::new(budget);
    for poly in polys {
        let n = poly.len();
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            push_segment(Point::new(a.0, a.1), Point::new(b.0, b.1), &mut out).unwrap();
        }
    }
    let mut v = out.as_slice().to_vec();
    v.sort_by_key(|e| e.y0);
    v
}

/// 範囲 `rect` の被覆の格子（行ごと、範囲の幅）。
fn grid(edges: &[Edge], rect: PixelBox, rule: FillRule, aa: bool) -> Vec<i64> {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let w = rect.width() as usize;
    let mut scan = Scan::new(rect.x0, w, edges.len(), &budget).unwrap();
    let mut g = vec![0i64; w * rect.height() as usize];
    fill_region(edges, rule, aa, rect, &mut scan, &budget, &mut |x, y, len, c| {
        for k in 0..len as i64 {
            let i = ((y - rect.y0) as usize) * w + (x + k - rect.x0) as usize;
            assert_eq!(g[i], 0, "同じ画素を 2 度");
            g[i] = c;
        }
        Ok(())
    })
    .unwrap();
    g
}

fn rect_px(x0: i64, y0: i64, x1: i64, y1: i64) -> PixelBox {
    PixelBox { x0, y0, x1, y1 }
}

#[test]
fn coverage_of_a_square() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let sq: &[(f64, f64)] = &[(1.5, 1.5), (3.5, 1.5), (3.5, 3.5), (1.5, 3.5)];
    let e = edges_of(&[sq], &budget);
    let g = grid(&e, rect_px(0, 0, 5, 5), FillRule::NonZero, true);
    let at = |x: usize, y: usize| g[y * 5 + x];
    assert_eq!(at(1, 1), FULL / 4);
    assert_eq!(at(2, 2), FULL);
    assert_eq!(at(2, 1), FULL / 2);
    assert_eq!(at(1, 2), FULL / 2);
    assert_eq!(at(0, 0), 0);
    assert_eq!(at(4, 4), 0);
    // 向きを逆にしても同じ（非ゼロ）
    let rev: Vec<(f64, f64)> = sq.iter().rev().copied().collect();
    let e2 = edges_of(&[&rev], &budget);
    assert_eq!(grid(&e2, rect_px(0, 0, 5, 5), FillRule::NonZero, true), g);
}

#[test]
fn total_coverage_is_the_area() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let tri: &[(f64, f64)] = &[(0.3, 0.7), (17.9, 3.1), (6.2, 15.4)];
    let e = edges_of(&[tri], &budget);
    let g = grid(&e, rect_px(0, 0, 20, 20), FillRule::NonZero, true);
    let sum: i64 = g.iter().sum();
    let area = ((17.9f64 - 0.3) * (15.4 - 0.7) - (6.2 - 0.3) * (3.1 - 0.7)).abs() / 2.0;
    let got = sum as f64 / FULL as f64;
    assert!((got - area).abs() < 0.05, "{got} {area}");
}

#[test]
fn even_odd_and_nonzero() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let outer: &[(f64, f64)] = &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let inner: &[(f64, f64)] = &[(3.0, 3.0), (7.0, 3.0), (7.0, 7.0), (3.0, 7.0)];
    let e = edges_of(&[outer, inner], &budget);
    let nz = grid(&e, rect_px(0, 0, 10, 10), FillRule::NonZero, true);
    let eo = grid(&e, rect_px(0, 0, 10, 10), FillRule::EvenOdd, true);
    assert_eq!(nz[5 * 10 + 5], FULL);
    assert_eq!(eo[5 * 10 + 5], 0);
    assert_eq!(eo[11], FULL);
}

#[test]
fn crisp_edges_sample_the_centre() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let sq: &[(f64, f64)] = &[(1.3, 1.6), (3.5, 1.6), (3.5, 3.4), (1.3, 3.4)];
    let e = edges_of(&[sq], &budget);
    let g = grid(&e, rect_px(0, 0, 5, 5), FillRule::NonZero, false);
    let at = |x: usize, y: usize| g[y * 5 + x];
    // 中心 1.5 は 1.3 より右 → 中。行 1 の中心 1.5 は 1.6 より上 → 外
    assert_eq!(at(1, 2), FULL);
    assert_eq!(at(1, 1), 0);
    // 中心 3.5 はちょうど右の縁：右の縁は内（中心が縁より右の画素から足し、右の縁で引く。Skia と同じ。C5 の 1 回目のレビュー）
    assert_eq!(at(3, 2), FULL);
    assert_eq!(at(2, 3), 0);
    assert!(g.iter().all(|&c| c == 0 || c == FULL));
    // 中心がちょうど縁に乗る：左と上の縁は外、右と下の縁は内（mask の領域と同じ）
    let tie: &[(f64, f64)] = &[(1.5, 1.5), (3.5, 1.5), (3.5, 3.5), (1.5, 3.5)];
    let e = edges_of(&[tie], &budget);
    let g = grid(&e, rect_px(0, 0, 5, 5), FillRule::NonZero, false);
    let at = |x: usize, y: usize| g[y * 5 + x];
    assert_eq!((at(1, 2), at(2, 1), at(2, 2), at(3, 2), at(2, 3), at(3, 3)), (0, 0, FULL, FULL, FULL, FULL));
}

#[test]
fn shapes_beyond_the_box() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    // 左の外（箱の外）から右へ 5.5 まで：画素 0〜4 は全部、5 は半分
    let big: &[(f64, f64)] = &[(-1e12, -3.0), (5.5, -3.0), (5.5, 30.0), (-1e12, 30.0)];
    let e = edges_of(&[big], &budget);
    let g = grid(&e, rect_px(0, 0, 8, 2), FillRule::NonZero, true);
    assert_eq!(&g[0..8], &[FULL, FULL, FULL, FULL, FULL, FULL / 2, 0, 0]);
    // 右の外まで伸びる形は範囲の右の終わりまで塗る
    let right: &[(f64, f64)] = &[(2.0, 0.0), (1e12, 0.0), (1e12, 1.0), (2.0, 1.0)];
    let e = edges_of(&[right], &budget);
    let g = grid(&e, rect_px(0, 0, 8, 1), FillRule::NonZero, true);
    assert_eq!(g, [0, 0, FULL, FULL, FULL, FULL, FULL, FULL]);
    // 有限でない点は辺にしない
    let mut out = MVec::new(&budget);
    push_segment(Point::new(f64::INFINITY, 0.0), Point::new(1.0, 1.0), &mut out).unwrap();
    assert!(out.is_empty());
}

/// 種つきの xorshift。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn f(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * ((self.next() % 1_000_000) as f64 / 1_000_000.0)
    }

    fn i(&mut self, n: i64) -> i64 {
        (self.next() % n as u64) as i64
    }
}

/// 範囲の被覆は、全体の被覆の同じ矩形とビット単位で同じ（ADR-13・ADR-30）。
#[test]
fn regions_match_the_full_render() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut r = Rng(0x5eed_2a5e_0001);
    for case in 0..200 {
        // 乱れた多角形 3 つ（キャンバスの外にも出る）
        let mut polys: Vec<Vec<(f64, f64)>> = Vec::new();
        for _ in 0..3 {
            let n = 3 + r.i(8) as usize;
            polys.push((0..n).map(|_| (r.f(-20.0, 60.0), r.f(-20.0, 60.0))).collect());
        }
        let refs: Vec<&[(f64, f64)]> = polys.iter().map(|p| p.as_slice()).collect();
        let e = edges_of(&refs, &budget);
        for (rule, aa) in [(FillRule::NonZero, true), (FillRule::EvenOdd, true), (FillRule::NonZero, false)] {
            let full = grid(&e, rect_px(0, 0, 40, 40), rule, aa);
            for _ in 0..8 {
                let x0 = r.i(40);
                let y0 = r.i(40);
                let x1 = x0 + 1 + r.i(40 - x0);
                let y1 = y0 + 1 + r.i(40 - y0);
                let part = grid(&e, rect_px(x0, y0, x1, y1), rule, aa);
                let w = (x1 - x0) as usize;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let a = full[(y * 40 + x) as usize];
                        let b = part[((y - y0) as usize) * w + (x - x0) as usize];
                        assert_eq!(a, b, "{case} 件目 ({x}, {y}) 範囲 {x0},{y0},{x1},{y1}");
                    }
                }
            }
        }
    }
}

#[test]
fn scanning_pays() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let big: &[(f64, f64)] = &[(0.0, 0.0), (3000.0, 1.0), (3000.0, 2000.0), (0.0, 2000.0)];
    let e = edges_of(&[big], &budget);
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut scan = Scan::new(0, 3000, e.len(), &b).unwrap();
    fill_region(&e, FillRule::NonZero, true, rect_px(0, 0, 3000, 2000), &mut scan, &b, &mut |_, _, _, _| Ok(()))
        .unwrap();
    assert!(b.work() > 2000 * cost_row());
    assert!(b.max_spend() < crate::budget::CANCEL_INTERVAL);
}

fn cost_row() -> u64 {
    crate::cost::RASTER_ROW
}

/// 副走査線ごとに交わりを並べて求めた被覆（どの画素も、副走査線 4 本の、中にある長さの和）と、画素の中の交わりの数の最大・
/// 巻き数の幅（左の境と、交わりごとの値）。交わりのある列の答え合わせに使う。
fn counted(edges: &[Edge], x: i64, y: i64, rule: FillRule) -> (i64, usize, (i64, i64)) {
    let (left, right) = (x * ONE, (x + 1) * ONE);
    let (mut total, mut most, mut lo, mut hi) = (0i64, 0usize, i64::MAX, i64::MIN);
    for s in 0..SUB_ROWS {
        let at = y * ONE + sub_y(s);
        let mut hits: Vec<(i64, i64)> = edges
            .iter()
            .filter(|e| i64::from(e.y0) <= at && at < i64::from(e.y1))
            .map(|e| (x_at(e, at), if e.dir > 0 { 1 } else { -1 }))
            .collect();
        hits.sort_unstable();
        most = most.max(hits.iter().filter(|h| (left..right).contains(&h.0)).count());
        let (before, from_left): (Vec<(i64, i64)>, Vec<_>) = hits.into_iter().partition(|h| h.0 < left);
        let (mut w, mut from): (i64, i64) = (before.iter().map(|h| h.1).sum(), left);
        (lo, hi) = (lo.min(w), hi.max(w));
        for (hx, d) in from_left.into_iter().filter(|h| h.0 < right) {
            total += if inside(w, rule) { hx - from } else { 0 };
            from = hx;
            w += d;
            (lo, hi) = (lo.min(w), hi.max(w));
        }
        total += if inside(w, rule) { right - from } else { 0 };
    }
    (total * FULL / (ONE * SUB_ROWS as i64), most, (lo, hi))
}

/// `n` 枚の四角を、ほぼ同じ所に重ねた辺（`slack` までの幅で点ごとにずらす）。
fn stacked(r: &mut Rng, n: usize, slack: f64, budget: &Budget<'_>) -> Vec<Edge> {
    let base: Vec<(f64, f64)> = (0..4).map(|_| (r.f(2.0, 22.0), r.f(2.0, 22.0))).collect();
    let polys: Vec<Vec<(f64, f64)>> =
        (0..n).map(|_| base.iter().map(|p| (p.0 + r.f(-slack, slack), p.1 + r.f(-slack, slack))).collect()).collect();
    let refs: Vec<&[(f64, f64)]> = polys.iter().map(|p| p.as_slice()).collect();
    edges_of(&refs, budget)
}

/// 同じ所に重なる辺は、交わりが上限（[`SUB_MAX_CROSS`]）までなら、いくつ重なっても数え上げた被覆と同じ（巻き数の幅が規則の
/// 線形な区間に収まる画素は、面積の被覆）。
#[test]
fn stacked_edges_keep_the_counted_coverage() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut r = Rng(0x5eed_2a5e_0007);
    let (mut few, mut many, mut over) = (0, 0, 0);
    for n in [3usize, 7, 8, 9, 10, 17, 40, 63, 64, 65, 100, 127, 128, 129, 200] {
        for (case, slack) in [0.0, 0.0, 0.004, 0.3, 1.5, 6.0].into_iter().enumerate() {
            let e = stacked(&mut r, n, slack, &budget);
            for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                let g = grid(&e, rect_px(0, 0, 24, 24), rule, true);
                for y in 0..24i64 {
                    for x in 0..24i64 {
                        let (want, most, (lo, hi)) = counted(&e, x, y, rule);
                        if affine(lo, hi, rule) {
                            continue;
                        }
                        match most {
                            0..=SUB_INSERT => few += 1,
                            _ if most <= SUB_MAX_CROSS => many += 1,
                            _ => {
                                over += 1;
                                continue;
                            }
                        }
                        assert_eq!(g[(y * 24 + x) as usize], want, "{n} 枚 {case} ({x}, {y})");
                    }
                }
            }
        }
    }
    assert!(few > 1000 && many > 1000 && over > 200, "{few} {many} {over}");
}

/// 交わりの多い画素も、範囲の左の外にまとめた列も、範囲だけを描くと全体の切り出しと同じ。
#[test]
fn stacked_edges_match_in_every_column() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut r = Rng(0x5eed_2a5e_000a);
    for n in [9usize, 64, 127, 128, 129, 200] {
        for (case, slack) in [0.0, 0.004, 0.3, 1.5, 6.0, 12.0].into_iter().enumerate() {
            let e = stacked(&mut r, n, slack, &budget);
            for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                let full = grid(&e, rect_px(0, 0, 24, 24), rule, true);
                for x in 0..24i64 {
                    let part = grid(&e, rect_px(x, 0, x + 1, 24), rule, true);
                    for (y, got) in (0..24i64).zip(part) {
                        assert_eq!(got, full[(y * 24 + x) as usize], "{n} 枚 {case} ({x}, {y})");
                    }
                }
            }
        }
    }
}

/// 交わりの多い列の道と少ない列の道は、同じ交わりから同じ被覆と巻き数の幅を求める。払う上限は、交わり 1 つにつき
/// [`crate::cost::SUB_SWEEP`] の内で、集めと並べの回数（多い列は m × ⌈log₂ m⌉）より小さくない。
#[test]
fn both_ways_of_sorting_agree() {
    let budget = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut r = Rng(0x5eed_2a5e_0008);
    for case in 0..400 {
        let n = 1 + r.i(if case % 2 == 0 { 8 } else { 140 }) as usize;
        let cells = {
            let mut c = RowCells::new(0, 4, &budget).unwrap();
            c.clear(&budget).unwrap();
            c
        };
        let mut subs = SubRows::new(4, n, &budget).unwrap();
        subs.start_row();
        for _ in 0..n {
            // 同じ x の交わりも作る
            let x = 1.0 + (r.i(9) as f64) / 8.0 * 0.999;
            let (a, b) = (Point::new(x, -1.0), Point::new(x, 2.0));
            let mut out = MVec::new(&budget);
            if r.i(2) == 0 {
                push_segment(a, b, &mut out).unwrap()
            } else {
                push_segment(b, a, &mut out).unwrap()
            };
            subs.add_edge(&cells, &out.as_slice()[0], 0).unwrap();
        }
        for idx in 0..5usize {
            let most = usize::from(subs.column_bound(idx).1);
            let counts = (0..SUB_ROWS).map(|s| u64::from(subs.cells.as_slice()[idx * SUB_ROWS + s].n));
            let all: u64 = counts.clone().sum();
            let sorting = |m: u64| if m > SUB_INSERT as u64 { m * u64::from(m.next_power_of_two().ilog2()) } else { m };
            let least: u64 = counts.map(|m| m.min(SUB_MAX_CROSS as u64)).map(|m| 1 + m + sorting(m)).sum();
            let bound = subs.column_bound(idx).0;
            assert!(all == 0 || (least..=all * crate::cost::SUB_SWEEP).contains(&bound), "{least} {bound} {all}");
            if most == 0 || most > SUB_INSERT {
                continue;
            }
            let w = [r.i(5) - 2, r.i(5) - 2, 0, 1];
            for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                let left = (idx as i64 - 1) * ONE;
                let (a, b) = (subs.sum_few(idx, left, &w, rule), subs.sum_many(idx, left, &w, rule));
                assert_eq!((a.lo, a.hi, a.total), (b.lo, b.hi, b.total), "{case}");
            }
        }
    }
}

/// 併合の並べ替えは、どの長さでも小さい順にし、後ろの値に触れない。
#[test]
fn merging_sorts_every_length() {
    let mut r = Rng(0x5eed_2a5e_0009);
    for n in 0..=SUB_MAX_CROSS {
        let mut row = [0i64; SUB_MAX_CROSS];
        row.iter_mut().for_each(|v| *v = r.i(40) - 20);
        let mut want = row;
        want[..n].sort_unstable();
        merge_sort(&mut row, n);
        assert_eq!(row, want, "{n}");
    }
}
