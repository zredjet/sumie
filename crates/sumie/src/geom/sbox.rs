//! 線の箱（CSS Masking 1 の stroke bounding box：線の輪郭のちょうどの外接矩形。破線は見ない）を求める（`clip-path` の
//! stroke-box。Chrome と同じ。ADR-130）。
//!
//! 区間ごとに、区間の両端の点を法線の向きに線の太さの半分ずつ動かした点と、曲線・弧の接線が軸に沿う所の点を軸の向きに半分
//! 動かした点を足す。角は miter（比が上限の内なら尖りの先）・round（外の弧の軸に沿う点）・bevel（両端の点で足りる）、端は
//! square（端から外へ半分）・round（外の半円の軸に沿う点）・butt（両端の点で足りる）。長さ 0 の部分パスは round・square の
//! 端だけ（点を中心の円か、軸に沿う正方形）。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::{PathRef, PathSeg, Point, Rect, seg_tangents};
use crate::math;

/// 線の形（太さの半分と端・角）。`cap` は 0 butt・1 round・2 square、`join` は 0 miter・1 round・2 bevel。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pen {
    pub(crate) half: f64,
    pub(crate) cap: u8,
    pub(crate) join: u8,
    pub(crate) miter_limit: f64,
}

/// 線の箱を `r` に足す（区間ごとに [`cost::BOUNDS_SEGMENT`] を、曲線と弧はさらに [`cost::SBOX_CURVE`] を払う）。太さが 0
/// 以下か有限でなければ何も足さない。
pub(crate) fn add_stroke_bounds(r: &mut Rect, path: PathRef<'_>, pen: &Pen, budget: &Budget<'_>) -> Result<(), Error> {
    if !(pen.half > 0.0 && pen.half.is_finite()) {
        return Ok(());
    }
    let mut sub = Sub::new();
    for seg in path.segments() {
        budget.spend(cost::BOUNDS_SEGMENT)?;
        match seg {
            PathSeg::Move(p) => {
                sub.finish(r, pen);
                sub = Sub::new();
                sub.start = p;
            }
            _ => {
                let from = seg_start(&seg);
                if !sub.drawn {
                    sub.start = from;
                }
                sub.drawn = true;
                if let Some((t0, t1)) = seg_tangents(&seg) {
                    let (u0, u1) = (unit(t0), unit(t1));
                    side_points(r, &seg, pen.half);
                    if matches!(seg, PathSeg::Quad(..) | PathSeg::Cubic(..) | PathSeg::ArcTo(..)) {
                        budget.spend(cost::SBOX_CURVE)?;
                        cusp_points(r, &seg, pen.half);
                    }
                    match sub.last {
                        Some(prev) => join(r, from, prev, u0, pen),
                        None => sub.first = Some(u0),
                    }
                    sub.last = Some(u1);
                    sub.end = crate::geom::flatten::end_point(&seg);
                }
                if matches!(seg, PathSeg::Close(..)) {
                    sub.closed = true;
                    sub.finish(r, pen);
                    let start = sub.start;
                    sub = Sub::new();
                    // 閉じたあとの区間は同じ始めの点から
                    sub.start = start;
                }
            }
        }
    }
    sub.finish(r, pen);
    Ok(())
}

/// 部分パスの途中の状態。
struct Sub {
    start: Point,
    end: Point,
    /// 最初と最後の向き（長さのある区間の。単位の長さ）
    first: Option<Point>,
    last: Option<Point>,
    drawn: bool,
    closed: bool,
}

impl Sub {
    fn new() -> Sub {
        let o = Point::new(0.0, 0.0);
        Sub { start: o, end: o, first: None, last: None, drawn: false, closed: false }
    }

    /// 部分パスを閉じる：閉じていれば始めの点の角、開いていれば両端の端。長さのない部分パスは round・square の端だけ。
    fn finish(&self, r: &mut Rect, pen: &Pen) {
        if !self.drawn {
            return;
        }
        match (self.first, self.last) {
            (Some(f), Some(l)) => {
                if self.closed {
                    join(r, self.start, l, f, pen);
                } else {
                    cap(r, self.start, Point::new(-f.x, -f.y), pen);
                    cap(r, self.end, l, pen);
                }
            }
            _ => {
                // 長さ 0：round は円、square は軸に沿う正方形（向きは x の正。SVG 2 §13.5.2）
                let h = pen.half;
                let p = self.start;
                if pen.cap == 1 || pen.cap == 2 {
                    r.add(Point::new(p.x - h, p.y - h));
                    r.add(Point::new(p.x + h, p.y + h));
                }
            }
        }
    }
}

/// 区間の始めの点。
fn seg_start(seg: &PathSeg) -> Point {
    match *seg {
        PathSeg::Move(p) | PathSeg::ArcTo(p, _) => p,
        PathSeg::Line(a, _) | PathSeg::Close(a, _) | PathSeg::Quad(a, _, _) | PathSeg::Cubic(a, _, _, _) => a,
    }
}

/// 単位の長さの向き（長さ 0 なら x の正）。
fn unit(d: Point) -> Point {
    let l = math::hypot(d.x, d.y);
    if l > 0.0 && l.is_finite() { Point::new(d.x / l, d.y / l) } else { Point::new(1.0, 0.0) }
}

/// 向き `d` の左の法線（単位の長さ）。
fn left(d: Point) -> Point {
    Point::new(-d.y, d.x)
}

fn off(p: Point, d: Point, k: f64) -> Point {
    Point::new(p.x + d.x * k, p.y + d.y * k)
}

/// 区間の両端の点を両側の法線へ `h` 動かした点と、曲線・弧の接線が軸に沿う所の点を軸の向きへ `h` 動かした点を足す。
fn side_points(r: &mut Rect, seg: &PathSeg, h: f64) {
    if let Some((t0, t1)) = seg_tangents(seg) {
        let (n0, n1) = (left(unit(t0)), left(unit(t1)));
        let (a, b) = (seg_start(seg), crate::geom::flatten::end_point(seg));
        for (p, n) in [(a, n0), (b, n1)] {
            r.add(off(p, n, h));
            r.add(off(p, n, -h));
        }
    }
    // 接線が縦（x の極）なら横へ、横（y の極）なら縦へ
    let mut axis_pt = |p: Point, vertical: bool| {
        if p.finite() {
            if vertical {
                r.add(Point::new(p.x - h, p.y));
                r.add(Point::new(p.x + h, p.y));
            } else {
                r.add(Point::new(p.x, p.y - h));
                r.add(Point::new(p.x, p.y + h));
            }
        }
    };
    match *seg {
        PathSeg::Quad(p0, p1, p2) => {
            for (t, vertical) in [
                (crate::geom::quad_extremum(p0.x, p1.x, p2.x), true),
                (crate::geom::quad_extremum(p0.y, p1.y, p2.y), false),
            ] {
                if let Some(t) = t {
                    axis_pt(crate::geom::quad_at(p0, p1, p2, t), vertical);
                }
            }
        }
        PathSeg::Cubic(p0, p1, p2, p3) => {
            for (axis, vertical) in [((p0.x, p1.x, p2.x, p3.x), true), ((p0.y, p1.y, p2.y, p3.y), false)] {
                for t in crate::geom::cubic_extrema(axis.0, axis.1, axis.2, axis.3).into_iter().flatten() {
                    axis_pt(crate::geom::cubic_at(p0, p1, p2, p3, t), vertical);
                }
            }
        }
        PathSeg::ArcTo(p, a) => {
            let [m0, m1, m2, m3] = a.m;
            for (base, vertical) in [(math::atan2(m1, m0), true), (math::atan2(m3, m2), false)] {
                for k in [0.0, core::f64::consts::PI] {
                    if let Some(th) = crate::geom::angle_in_sweep(base + k, a.theta1, a.dtheta) {
                        axis_pt(a.at_from(p, th), vertical);
                    }
                }
            }
        }
        _ => {}
    }
}

/// 曲線の内側の輪郭の尖り（太さの半分 × 曲率 = 1 の所。そこでは輪郭の向きが 0 になり、外接矩形の端になりうる）の点を足す。
/// `g(t) = h²·(p′ × p″)² − |p′|⁶` の符号の変わる所を、決まった刻み（[`CUSP_STEPS`]）でなめて 2 分（[`CUSP_HALVINGS`] 回）で
/// 絞り、そこの両側の輪郭の点を足す（2 乗して多項式にした式。Skia の線の輪郭の外接矩形に合わせる。ADR-133）。
fn cusp_points(r: &mut Rect, seg: &PathSeg, h: f64) {
    // 導関数（t か θ）
    let d = |t: f64| -> Option<(Point, Point, Point)> {
        match *seg {
            PathSeg::Quad(p0, p1, p2) => {
                let d1 = Point::new(
                    2.0 * ((1.0 - t) * (p1.x - p0.x) + t * (p2.x - p1.x)),
                    2.0 * ((1.0 - t) * (p1.y - p0.y) + t * (p2.y - p1.y)),
                );
                let d2 = Point::new(2.0 * (p2.x - 2.0 * p1.x + p0.x), 2.0 * (p2.y - 2.0 * p1.y + p0.y));
                Some((crate::geom::quad_at(p0, p1, p2, t), d1, d2))
            }
            PathSeg::Cubic(p0, p1, p2, p3) => {
                let u = 1.0 - t;
                let d1 = Point::new(
                    3.0 * (u * u * (p1.x - p0.x) + 2.0 * u * t * (p2.x - p1.x) + t * t * (p3.x - p2.x)),
                    3.0 * (u * u * (p1.y - p0.y) + 2.0 * u * t * (p2.y - p1.y) + t * t * (p3.y - p2.y)),
                );
                let d2 = Point::new(
                    6.0 * (u * (p2.x - 2.0 * p1.x + p0.x) + t * (p3.x - 2.0 * p2.x + p1.x)),
                    6.0 * (u * (p2.y - 2.0 * p1.y + p0.y) + t * (p3.y - 2.0 * p2.y + p1.y)),
                );
                Some((crate::geom::cubic_at(p0, p1, p2, p3, t), d1, d2))
            }
            PathSeg::ArcTo(p, a) => {
                let th = a.theta1 + a.dtheta * t;
                let (sn, cs) = (math::sin(th), math::cos(th));
                let [m0, m1, m2, m3] = a.m;
                let k = a.dtheta;
                let d1 = Point::new(k * (-m0 * sn + m1 * cs), k * (-m2 * sn + m3 * cs));
                let d2 = Point::new(-k * k * (m0 * cs + m1 * sn), -k * k * (m2 * cs + m3 * sn));
                Some((a.at_from(p, th), d1, d2))
            }
            _ => None,
        }
    };
    let g = |t: f64| -> f64 {
        let Some((_, d1, d2)) = d(t) else { return f64::NAN };
        let cross = d1.x * d2.y - d1.y * d2.x;
        let sq = d1.x * d1.x + d1.y * d1.y;
        h * h * cross * cross - sq * sq * sq
    };
    let mut prev_t = 0.0f64;
    let mut prev = g(0.0);
    for i in 1..=CUSP_STEPS {
        let t = f64::from(i) / f64::from(CUSP_STEPS);
        let cur = g(t);
        if prev.is_finite() && cur.is_finite() && (prev < 0.0) != (cur < 0.0) && prev != 0.0 {
            let (mut lo, mut hi, mut glo) = (prev_t, t, prev);
            for _ in 0..CUSP_HALVINGS {
                let mid = (lo + hi) / 2.0;
                let gm = g(mid);
                if !gm.is_finite() {
                    break;
                }
                if (gm < 0.0) == (glo < 0.0) {
                    lo = mid;
                    glo = gm;
                } else {
                    hi = mid;
                }
            }
            if let Some((pt, d1, _)) = d((lo + hi) / 2.0) {
                let n = left(unit(d1));
                for k in [h, -h] {
                    let q = off(pt, n, k);
                    if q.finite() {
                        r.add(q);
                    }
                }
            }
        }
        prev_t = t;
        prev = cur;
    }
}

/// 尖りを探す刻みの数と、2 分の回数（[`cusp_points`]。手間は [`cost::SBOX_CURVE`] の内）。
const CUSP_STEPS: u32 = 16;
const CUSP_HALVINGS: u32 = 16;

/// 頂点 `v` の角（入る向き `u`・出る向き `w`。単位の長さ）。
fn join(r: &mut Rect, v: Point, u: Point, w: Point, pen: &Pen) {
    let h = pen.half;
    let cross = u.x * w.y - u.y * w.x;
    let dot = u.x * w.x + u.y * w.y;
    // まっすぐ（向きが同じ）なら足すものはない（両端の点で足りる）
    if cross == 0.0 && dot > 0.0 {
        return;
    }
    // 外の側の法線（曲がる向きの逆）
    let (n1, n2) = if cross > 0.0 {
        (Point::new(-left(u).x, -left(u).y), Point::new(-left(w).x, -left(w).y))
    } else {
        (left(u), left(w))
    };
    // ちょうど折り返す：round は外の半円（2 つの 4 分の 1 の弧）、miter は比が限りなく bevel（足すものはない）
    if cross == 0.0 && dot < 0.0 {
        if pen.join == 1 {
            let n1 = left(u);
            arc_axes(r, v, n1, u, h);
            arc_axes(r, v, u, Point::new(-n1.x, -n1.y), h);
        }
        return;
    }
    match pen.join {
        0 => {
            // 尖りの比 1 / cos(α/2)（α は曲がる角）が上限の内なら尖りの先
            let c = ((1.0 + dot) / 2.0).sqrt();
            if c > 0.0 && 1.0 / c <= pen.miter_limit {
                let b = unit(Point::new(n1.x + n2.x, n1.y + n2.y));
                r.add(off(v, b, h / c));
            }
        }
        1 => arc_axes(r, v, n1, n2, h),
        _ => {}
    }
}

/// 端（点 `p`、外への向き `o`）。
fn cap(r: &mut Rect, p: Point, o: Point, pen: &Pen) {
    let h = pen.half;
    let n = left(o);
    match pen.cap {
        2 => {
            let q = off(p, o, h);
            r.add(off(q, n, h));
            r.add(off(q, n, -h));
        }
        1 => {
            // 外の半円（n から o を通って −n まで）の軸に沿う点
            arc_axes(r, p, n, o, h);
            arc_axes(r, p, o, Point::new(-n.x, -n.y), h);
        }
        _ => {}
    }
}

/// 中心 `c`・半径 `h` の、向き `a` から `b` まで（短い方。半円以下）の弧の、軸に沿う向きの点を足す。
fn arc_axes(r: &mut Rect, c: Point, a: Point, b: Point, h: f64) {
    let ab = a.x * b.y - a.y * b.x;
    for d in [Point::new(1.0, 0.0), Point::new(-1.0, 0.0), Point::new(0.0, 1.0), Point::new(0.0, -1.0)] {
        let ad = a.x * d.y - a.y * d.x;
        let db = d.x * b.y - d.y * b.x;
        // d が a と b の間（同じ回りの向き）にあり、a・b のどちらかと同じ側
        let between = if ab >= 0.0 { ad >= 0.0 && db >= 0.0 } else { ad <= 0.0 && db <= 0.0 };
        let near = a.x * d.x + a.y * d.y + b.x * d.x + b.y * d.y > 0.0;
        if between && near {
            r.add(off(c, d, h));
        }
    }
}

#[cfg(test)]
mod tests;
