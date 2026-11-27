#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types, clippy::indexing_slicing)]

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::mem::MVec;

/// パスのデータ `d` の線の箱（太さ `w`・端・角・miter の上限）。
fn sbox(d: &str, w: f64, cap: u8, join: u8, limit: f64) -> Rect {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut verbs = MVec::new(&b);
    let mut coords = MVec::new(&b);
    let mut pw = crate::geom::PathWriter::new(&mut verbs, &mut coords);
    crate::values::path::path_data(d.as_bytes(), &mut pw, &b).unwrap();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut r = Rect::EMPTY;
    add_stroke_bounds(&mut r, path, &Pen { half: w / 2.0, cap, join, miter_limit: limit }, &b).unwrap();
    r
}

fn near(r: Rect, want: [f64; 4]) {
    let got = [r.x0, r.y0, r.x1, r.y1];
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 0.01, "{got:?} ≠ {want:?}");
    }
}

/// Chrome の線の箱（clip-path の stroke-box の縁から測った値。三角の尖りは計算した値で、Chrome は ±0.2 の内。ADR-130）。
#[test]
fn stroke_boxes_follow_chrome() {
    let tri = "M10 80L30 20L90 80Z";
    near(sbox(tri, 10.0, 0, 0, 4.0), [3.068, 10.743, 102.071, 85.0]);
    near(sbox(tri, 10.0, 0, 2, 4.0), [5.257, 16.464, 93.536, 85.0]);
    near(sbox(tri, 10.0, 0, 1, 4.0), [5.0, 15.0, 95.0, 85.0]);
    // 上限 1.8：A（比 1.71）だけ miter、B（1.90）・C（2.61）は bevel
    near(sbox(tri, 10.0, 0, 0, 1.8), [3.068, 16.464, 93.536, 85.0]);
    // 線の端：butt は伸びず、square・round は半分
    near(sbox("M10 50H90", 20.0, 0, 0, 4.0), [10.0, 40.0, 90.0, 60.0]);
    near(sbox("M10 50H90", 20.0, 2, 0, 4.0), [0.0, 40.0, 100.0, 60.0]);
    near(sbox("M10 50H90", 20.0, 1, 0, 4.0), [0.0, 40.0, 100.0, 60.0]);
    // 曲線は接線が軸に沿う所から半分、閉じる角は miter
    near(sbox("M10 50C10 0 90 0 90 50Z", 10.0, 0, 0, 4.0), [5.0, 7.5, 95.0, 55.0]);
    // rect の形（角は直角の miter）
    near(sbox("M20 30H80V70H20Z", 10.0, 0, 0, 4.0), [15.0, 25.0, 85.0, 75.0]);
    // 長さ 0 の部分パス：round・square は点の周り、butt は何もない
    near(sbox("M50 50Z", 10.0, 1, 0, 4.0), [45.0, 45.0, 55.0, 55.0]);
    assert!(sbox("M50 50Z", 10.0, 0, 0, 4.0).is_empty());
    // ちょうど折り返す round の角は外の半円（退化した多角形も）
    near(sbox("M10 50L60 50L10 50", 20.0, 0, 1, 4.0), [10.0, 40.0, 70.0, 60.0]);
    near(sbox("M20 50L70 50Z", 20.0, 0, 1, 4.0), [10.0, 40.0, 80.0, 60.0]);
    // 太さの半分が曲率の半径より大きい曲線は、内側の輪郭の尖りも入る（弧の下端 62.48・3 次曲線の上端 32.82。厳密な値）
    let a = sbox("M 20 50 A 40 5 0 0 1 100 50", 30.0, 0, 0, 4.0);
    assert!((a.y1 - 62.48).abs() < 0.05, "{a:?}");
    let b = sbox("M2.497 36.493 C1.385 43.531 91.442 39.979 99.738 86.458", 11.4, 0, 0, 4.0);
    assert!((b.y0 - 32.82).abs() < 0.05, "{b:?}");
    // 太さ 0 は何も足さない
    assert!(sbox(tri, 0.0, 0, 0, 4.0).is_empty());
}

/// 区間 1 つの両側の線（中心の線を法線の向きに ±h 動かしたもの）を `n` に分けて密になめた点の外接矩形。
fn dense(seg: &PathSeg, h: f64, n: u32) -> Rect {
    let mut r = Rect::EMPTY;
    for i in 0..=n {
        let t = f64::from(i) / f64::from(n);
        let (p, d) = match *seg {
            PathSeg::Quad(p0, p1, p2) => (
                crate::geom::quad_at(p0, p1, p2, t),
                Point::new(
                    (1.0 - t) * (p1.x - p0.x) + t * (p2.x - p1.x),
                    (1.0 - t) * (p1.y - p0.y) + t * (p2.y - p1.y),
                ),
            ),
            PathSeg::Cubic(p0, p1, p2, p3) => {
                let u = 1.0 - t;
                let k = |a: f64, b: f64, c: f64, d: f64| u * u * (b - a) + 2.0 * u * t * (c - b) + t * t * (d - c);
                (
                    crate::geom::cubic_at(p0, p1, p2, p3, t),
                    Point::new(k(p0.x, p1.x, p2.x, p3.x), k(p0.y, p1.y, p2.y, p3.y)),
                )
            }
            PathSeg::ArcTo(p, a) => {
                let th = a.theta1 + a.dtheta * t;
                let [m0, m1, m2, m3] = a.m;
                let (sn, cs) = (math::sin(th), math::cos(th));
                (a.at_from(p, th), Point::new(-m0 * sn + m1 * cs, -m2 * sn + m3 * cs))
            }
            _ => return r,
        };
        let l = math::hypot(d.x, d.y);
        if l > 0.0 {
            r.add(Point::new(p.x - d.y / l * h, p.y + d.x / l * h));
            r.add(Point::new(p.x + d.y / l * h, p.y - d.x / l * h));
        }
    }
    r
}

/// 内側の輪郭の尖りを確かに拾う：刻みの間の近い 2 つの根（3 回目のレビューの例。厳密な値 107.6156）と、乱数の 2 次・3 次
/// 曲線と弧で、密になめた両側の線の箱を外さず（1e-4 の内）、はみ出さない（0.05 の内）（ADR-134）。
#[test]
fn cusps_are_found_exactly() {
    let a = sbox("M2.76 24.59 C98.01 62.28 65.89 46.1 78.99 45.23", 68.28, 0, 0, 4.0);
    assert!((a.x1 - 107.6156).abs() < 0.001, "{a:?}");
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(7);
    let mut uni = |lo: f64, hi: f64| lo + (hi - lo) * ((rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64);
    let mut worst = (0.0f64, String::new());
    for case in 0..1800u32 {
        let mut c = [0.0f64; 8];
        for v in &mut c {
            *v = uni(0.0, 100.0);
        }
        let h = uni(0.5, 40.0);
        let d = match case % 3 {
            0 => format!("M{} {}C{} {} {} {} {} {}", c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]),
            1 => format!("M{} {}Q{} {} {} {}", c[0], c[1], c[2], c[3], c[4], c[5]),
            _ => format!(
                "M{} {}A{} {} {} {} {} {} {}",
                c[0],
                c[1],
                1.0 + c[2] / 2.0,
                1.0 + c[3] / 2.0,
                c[4] * 3.6,
                u8::from(c[5] < 50.0),
                u8::from(c[6] < 50.0),
                c[7],
                c[2]
            ),
        };
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let mut verbs = MVec::new(&b);
        let mut coords = MVec::new(&b);
        let mut pw = crate::geom::PathWriter::new(&mut verbs, &mut coords);
        crate::values::path::path_data(d.as_bytes(), &mut pw, &b).unwrap();
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let mut want = Rect::EMPTY;
        for seg in path.segments() {
            want = want.union(&dense(&seg, h, 20000));
        }
        let got = sbox(&d, 2.0 * h, 0, 0, 4.0);
        let miss = [got.x0 - want.x0, got.y0 - want.y0, want.x1 - got.x1, want.y1 - got.y1];
        let over = [want.x0 - got.x0, want.y0 - got.y0, got.x1 - want.x1, got.y1 - want.y1];
        for m in miss {
            assert!(m < 1e-4, "{d} h={h}: {got:?} ⊉ {want:?}");
        }
        for o in over {
            if o > worst.0 {
                worst = (o, d.clone());
            }
        }
    }
    assert!(worst.0 < 0.05, "{worst:?}");
}
