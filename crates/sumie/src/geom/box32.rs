//! Chrome と同じ f32 の演算で求める、パスの区間の外接矩形（照明の中身の箱。M4 の単位 E2d。ADR-215 (3)(イ)）。
//!
//! 箱の辺が整数の単位にちょうど載る曲線では、f32 の最後の 1 ビットで箱の辺が 1 単位動く。式は、箱の辺の f32 の値を Chrome 159 の
//! 絵から 1 ulp ずつ読んで決めた：
//!
//! - 2 次曲線：極の t を f32 で求め、値を `((c − 2b + a) t + 2 (b − a)) t + a` で求める
//! - 3 次曲線：導関数の判別式だけ f64、ほかは f32。値は同じくホーナー法
//! - 弧：中心を半径 1 の円の座標で求め、120 度以下ずつの重みつき 2 次曲線に分けた点から求める。90 度ずつに分かれ、（拡げたあとの）
//!   半径と終わりの点がどれも整数なら、分けた点も整数に丸める。回る角が π/10⁶ 以下なら線（両端の点だけ）。重みつき 2 次曲線の
//!   極の判別式とその平方根だけ f64
//!
//! 有限でない値が出たら、f64 の [`super::add_bounds`] の値を使う。

use super::{ArcKind, ArcSeg, PathRef, PathSeg, Point, Rect, Transform, endpoint_to_center};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::math;

/// 区間の外接矩形を `r` に足す（点はどれも f32 の値）。弧は [`arc`] が作ったもの。
pub(crate) fn cover(r: &mut Rect, seg: &PathSeg) {
    let xs = |p: [Point; 4]| p.map(|p| p.x as f32);
    let ys = |p: [Point; 4]| p.map(|p| p.y as f32);
    let mut b = Rect::EMPTY;
    let mut fine = true;
    // 端の点と、x と y の極の点（どちらの軸の極でも、その t の点の x と y の両方）
    let mut put = |b: &mut Rect, x: f32, y: f32| {
        fine = fine && x.is_finite() && y.is_finite();
        b.add(Point::new(f64::from(x), f64::from(y)));
    };
    match *seg {
        PathSeg::Quad(p0, p1, p2) => {
            let (x, y) = (xs([p0, p1, p2, p2]), ys([p0, p1, p2, p2]));
            b.add(p0);
            b.add(p2);
            for t in [quad_turn(&x), quad_turn(&y)].into_iter().flatten() {
                put(&mut b, quad_at(&x, t), quad_at(&y, t));
            }
        }
        PathSeg::Cubic(p0, p1, p2, p3) => {
            let (x, y) = (xs([p0, p1, p2, p3]), ys([p0, p1, p2, p3]));
            b.add(p0);
            b.add(p3);
            for t in cubic_turns(&x).into_iter().chain(cubic_turns(&y)).flatten() {
                put(&mut b, cubic_at(&x, t), cubic_at(&y, t));
            }
        }
        PathSeg::ArcTo(p, a) => {
            let [x0, y0, x1, y1] = a.m;
            b = Rect { x0, y0, x1, y1 };
            b.add(p);
            b.add(a.end);
        }
        _ => fine = false,
    }
    if fine {
        *r = r.union(&b);
    } else {
        super::add_bounds(r, seg);
    }
}

/// 変形 `t` で写したパスの、制御点まで含めた箱（太さが画面の単位の線のとき、Chrome は曲線の極でなく制御点の箱を広げる）。弧の
/// 制御点は、分けた重みつき 2 次曲線（[`arc`] と同じ分け方）の両端の接線の交わる点。点は f32 に丸めてから写す。続く移動に
/// 置き換わる移動は入れない。
pub(crate) fn hull(path: PathRef<'_>, t: &Transform, budget: &Budget<'_>) -> Result<Rect, Error> {
    let near = |p: Point| Point::new(f64::from(p.x as f32), f64::from(p.y as f32));
    let mut r = Rect::EMPTY;
    let mut last: Option<Point> = None;
    for seg in path.segments() {
        budget.spend(cost::BOUNDS_SEGMENT)?;
        let mut put = |p: Point| r.add(t.apply(near(p)));
        last = None;
        match seg {
            PathSeg::Move(p) => last = Some(p),
            PathSeg::Line(a, b) | PathSeg::Close(a, b) => {
                put(a);
                put(b);
            }
            PathSeg::Quad(a, b, c) => {
                put(a);
                put(b);
                put(c);
            }
            PathSeg::Cubic(a, b, c, d) => {
                put(a);
                put(b);
                put(c);
                put(d);
            }
            PathSeg::ArcTo(a, arc) => {
                put(a);
                put(arc.end);
                let n = parts(arc.dtheta);
                let half = arc.dtheta / f64::from(n) / 2.0;
                let k = 1.0 / math::cos(half);
                let m = arc.m.map(|v| v * k);
                let wide = ArcSeg { m, ..arc };
                for i in 0..n {
                    put(arc.at(arc.theta1 + half * f64::from(i.saturating_mul(2))));
                    put(wide.at(arc.theta1 + half * f64::from(i.saturating_mul(2).saturating_add(1))));
                }
            }
        }
    }
    if let Some(p) = last {
        r.add(t.apply(near(p)));
    }
    Ok(r)
}

/// 弧を分ける数（120 度以下ずつ。1〜4）。
fn parts(turn: f64) -> u32 {
    let n = (turn / (core::f64::consts::PI * (2.0 / 3.0))).abs().ceil();
    if n <= 1.0 {
        1
    } else if n <= 4.0 {
        n as u32
    } else {
        4
    }
}

/// 2 次曲線の 1 つの軸（終わりの値は使わない）の極の t。
fn quad_turn(&[a, b, c, _]: &[f32; 4]) -> Option<f32> {
    let den = (a - b) - b + c;
    let t = (a - b) / den;
    // den が 0 なら t は有限でなく、区間の外
    (t > 0.0 && t < 1.0).then_some(t)
}

fn quad_at(&[a, b, c, _]: &[f32; 4], t: f32) -> f32 {
    (((c - 2.0 * b) + a) * t + 2.0 * (b - a)) * t + a
}

/// 3 次曲線の 1 つの軸の極の t。
fn cubic_turns(&[a, b, c, d]: &[f32; 4]) -> [Option<f32>; 2] {
    roots((d - a) + 3.0 * (b - c), 2.0 * (((a - b) - b) + c), b - a)
}

fn cubic_at(&[a, b, c, d]: &[f32; 4], t: f32) -> f32 {
    let (p, q, r) = ((d + 3.0 * (b - c)) - a, 3.0 * ((c - 2.0 * b) + a), 3.0 * (b - a));
    ((p * t + q) * t + r) * t + a
}

/// 2 次式 `a t² + b t + c` の、0 と 1 の間の根。
fn roots(a: f32, b: f32, c: f32) -> [Option<f32>; 2] {
    let v = f64::from;
    let disc = v(b) * v(b) - 4.0 * v(a) * v(c);
    if disc.is_nan() || disc < 0.0 {
        return [None, None];
    }
    let r = disc.sqrt() as f32;
    let q = if b < 0.0 { -(b - r) / 2.0 } else { -(b + r) / 2.0 };
    // 0 で割った値は区間の外
    [q / a, c / q].map(|t| (t > 0.0 && t < 1.0).then_some(t))
}

/// 重み `w` の 2 次曲線の 1 つの軸の極の t。
fn conic_turns([p0, p1, p2]: [f32; 3], w: f32) -> [Option<f32>; 2] {
    let (d, e) = (p2 - p0, w * (p1 - p0));
    roots(w * d - d, d - 2.0 * e, e)
}

fn conic_at([p0, p1, p2]: [f32; 3], w: f32, t: f32) -> f32 {
    let g = p1 * w;
    let (a, b) = ((p2 - 2.0 * g) + p0, 2.0 * (g - p0));
    let u = 2.0 * (w - 1.0);
    ((a * t + b) * t + p0) / ((-u * t + u) * t + 1.0)
}

/// 度の角の (cos, sin)（90 度の倍数はちょうどの値）。
fn turn(deg: f64) -> (f32, f32) {
    let q = deg / 90.0;
    if q == q.floor() {
        return match (q - 4.0 * (q / 4.0).floor()) as i64 {
            0 => (1.0, 0.0),
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            _ => (0.0, -1.0),
        };
    }
    let r = f64::from((deg * math::DEG_TO_RAD) as f32);
    (math::cos(r) as f32, math::sin(r) as f32)
}

/// 0 とみなす sin・cos の大きさ（分けた点の角。2⁻¹⁶）。
const NEAR_ZERO: f32 = 1.0 / 65_536.0;
/// 90 度ずつとみなす、90 度からのずれ（ラジアン。2⁻¹²）。
const NEAR_QUARTER: f64 = 1.0 / 4096.0;
/// 線とみなす、弧の回る角（ラジアン。Chrome の絵では f32 の 3.0994e-6 が線、3.2187e-6 が弧）。
const LINE_TURN: f64 = core::f64::consts::PI / 1e6;

/// 中心の真左の点の角：π に最も近い f32 の 1 つ下（π を超えない最大の f32。Chrome 159 の、上端と左端が 0 に載る半円の箱から）。
const LEFT: f32 = 3.141_592_5;

/// 端点の形の弧（点と数はどれも f32 の値）を、`m` に外接矩形 [左, 上, 右, 下] を入れた弧にする（[`cover`] だけが読む。線になる
/// 弧は None）。
pub(crate) fn arc(p: Point, rx: f64, ry: f64, phi: f64, large: bool, sweep: bool, end: Point) -> Option<ArcSeg> {
    let ArcKind::Curve(exact) = endpoint_to_center(p, rx, ry, phi, large, sweep, end) else { return None };
    let b = arc_box(p, [rx.abs(), ry.abs()].map(|v| v as f32), phi, large != sweep, sweep, end).unwrap_or_else(|| {
        let mut r = Rect::EMPTY;
        super::add_bounds(&mut r, &PathSeg::ArcTo(p, exact));
        r
    });
    Some(ArcSeg { c: Point::new(0.0, 0.0), m: [b.x0, b.y0, b.x1, b.y1], theta1: 0.0, dtheta: 0.0, end })
}

/// 弧を分けた重みつき 2 次曲線の外接矩形（有限でない値が出たら None）。`plus`：中心の側（大きい弧と向きの印が違う）。
fn arc_box(p: Point, [mut rx, mut ry]: [f32; 2], phi: f64, plus: bool, sweep: bool, end: Point) -> Option<Rect> {
    let (x0, y0, x1, y1) = (p.x as f32, p.y as f32, end.x as f32, end.y as f32);
    let (c, s) = turn(phi);
    // 半径が足りなければ拡げる
    let (dx, dy) = ((x0 - x1) * 0.5, (y0 - y1) * 0.5);
    let (px, py) = (c * dx + s * dy, -s * dx + c * dy);
    let need = (px * px) / (rx * rx) + (py * py) / (ry * ry);
    if need > 1.0 {
        let k = need.sqrt();
        (rx, ry) = (rx * k, ry * k);
    }
    // 半径 1 の円の座標で中心を求める
    let (ix, iy) = (1.0 / rx, 1.0 / ry);
    let m = [ix * c, ix * s, -iy * s, iy * c];
    let unit = |x: f32, y: f32| (m[0] * x + m[1] * y, m[2] * x + m[3] * y);
    let ((ax, ay), (bx, by)) = (unit(x0, y0), unit(x1, y1));
    let (ex, ey) = (bx - ax, by - ay);
    let q = 1.0 / (ex * ex + ey * ey) - 0.25;
    let k = if q > 0.0 { q.sqrt() } else { 0.0 };
    let k = if plus { k } else { -k };
    let (ex, ey) = (ex * k, ey * k);
    let (cx, cy) = ((ax + bx) * 0.5 - ey, (ay + by) * 0.5 + ex);
    let angle = |x: f32, y: f32| {
        let (u, v) = (x - cx, y - cy);
        if v == 0.0 && u < 0.0 {
            return if v.is_sign_negative() { -LEFT } else { LEFT };
        }
        math::atan2(f64::from(v), f64::from(u)) as f32
    };
    let from = angle(ax, ay);
    let mut turn = angle(bx, by) - from;
    let full = (2.0 * core::f64::consts::PI) as f32;
    if turn < 0.0 && sweep {
        turn += full;
    } else if turn > 0.0 && !sweep {
        turn -= full;
    }
    if !turn.is_finite() {
        return None;
    }
    let mut b = Rect::EMPTY;
    b.add(p);
    b.add(end);
    // 回る角がごく小さい弧（半径が弦の 3 × 10⁵ 倍を超える）は線になる
    if f64::from(turn).abs() <= LINE_TURN {
        return Some(b);
    }
    let n = parts(f64::from(turn));
    let step = turn / n as f32;
    let t = math::tan(f64::from(0.5 * step)) as f32;
    let w = (0.5 + math::cos(f64::from(step)) as f32 * 0.5).sqrt();
    let whole = |v: f32| v == v.floor();
    let quarter = (f64::from(step).abs() - core::f64::consts::FRAC_PI_2).abs() < NEAR_QUARTER;
    let round = quarter && whole(rx) && whole(ry) && whole(x1) && whole(y1);
    let put = |v: f32| if round { (v + 0.5).floor() } else { v };
    let m = [c * rx, -s * ry, s * rx, c * ry];
    let map = |x: f32, y: f32| [put(m[0] * x + m[1] * y), put(m[2] * x + m[3] * y)];
    let flat = |v: f64| if (v as f32).abs() <= NEAR_ZERO { 0.0 } else { v as f32 };
    let (mut cur, mut at) = ([x0, y0], from);
    let mut fine = true;
    for i in 1..=n {
        at += step;
        let (ce, se) = (flat(math::cos(f64::from(at))), flat(math::sin(f64::from(at))));
        let (x, y) = (ce + cx, se + cy);
        let mid = map(x + t * se, y - t * ce);
        let to = if i == n { [x1, y1] } else { map(x, y) };
        let mut add = |x: f32, y: f32| {
            fine = fine && x.is_finite() && y.is_finite();
            b.add(Point::new(f64::from(x), f64::from(y)));
        };
        add(to[0], to[1]);
        let (xs, ys) = ([cur[0], mid[0], to[0]], [cur[1], mid[1], to[1]]);
        for t in conic_turns(xs, w).into_iter().chain(conic_turns(ys, w)).flatten() {
            add(conic_at(xs, w, t), conic_at(ys, w, t));
        }
        cur = to;
    }
    fine.then_some(b)
}

#[cfg(test)]
mod tests;
