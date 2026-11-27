//! 線の箱（CSS Masking 1 の stroke bounding box：線の輪郭のちょうどの外接矩形。破線は見ない）を求める（`clip-path` の
//! stroke-box。Chrome と同じ。ADR-130）。
//!
//! 区間ごとに、区間の両端の点を法線の向きに線の太さの半分ずつ動かした点と、曲線・弧の接線が軸に沿う所の点を軸の向きに半分
//! 動かした点を足す。角は miter（比が上限の内なら尖りの先）・round（外の弧の軸に沿う点）・bevel（両端の点で足りる）、端は
//! square（端から外へ半分）・round（外の半円の軸に沿う点）・butt（両端の点で足りる）。長さ 0 の部分パスは round・square の
//! 端だけ（点を中心の円か、軸に沿う正方形）。曲線・弧は、内側の線の尖り（太さの半分 × 曲率 = 1 の所）の両側の点も足す
//! （ADR-133・ADR-134）。足すのはどれも両側の線と端・角の上の点なので、箱が線の輪郭の外接矩形を超えない。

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

/// 線の箱を `r` に足す（区間ごとに [`cost::BOUNDS_SEGMENT`] を、曲線と弧はさらに [`cost::SBOX_QUAD`]・[`cost::SBOX_CUBIC`]・
/// [`cost::SBOX_ARC`] を払う）。太さが 0 以下か有限でなければ何も足さない。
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
                    budget.spend(curve_cost(&seg))?;
                    side_points(r, &seg, (u0, u1), pen.half);
                    cusp_points(r, &seg, pen.half);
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

/// 区間 1 つの線の箱で、曲線・弧の区間に払う手間（直線は 0。見積もりの重み `doc::weights::path_scan` も同じ値を足す）。
pub(crate) fn curve_cost(seg: &PathSeg) -> u64 {
    match seg {
        PathSeg::Quad(..) => cost::SBOX_QUAD,
        PathSeg::Cubic(..) => cost::SBOX_CUBIC,
        PathSeg::ArcTo(..) => cost::SBOX_ARC,
        _ => 0,
    }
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

/// 区間の両端の点を両側の法線へ `h` 動かした点と、曲線・弧の接線が軸に沿う所の点を軸の向きへ `h` 動かした点を足す
/// （`(u0, u1)` は両端の向き。単位の長さ）。
fn side_points(r: &mut Rect, seg: &PathSeg, (u0, u1): (Point, Point), h: f64) {
    let (n0, n1) = (left(u0), left(u1));
    let (a, b) = (seg_start(seg), crate::geom::flatten::end_point(seg));
    for (p, n) in [(a, n0), (b, n1)] {
        r.add(off(p, n, h));
        r.add(off(p, n, -h));
    }
    // 接線が軸に沿う所（x・y の極）の両側の点。向きはその所の本当の接線から（取っ手が端点に重なると、端で導関数が 0 に
    // なって極の t が端の近くに出る：そこは接線が軸に沿わないので、軸の向きに足すと箱が輪郭を超える。導関数がほぼ 0 の所は
    // 飛ばす：端は両端の点で足りる。C2b-A・C2c の 4 回目のレビューの試験で見つけた）
    let mut axis_pt = |p: Point, d: Point, scale: f64| {
        if p.finite() && math::hypot(d.x, d.y) > 1e-12 * scale {
            add_sides(r, p, d, h);
        }
    };
    let big = |v: &[Point]| v.iter().fold(0.0f64, |m, d| math::max(m, math::max(d.x.abs(), d.y.abs())));
    match *seg {
        PathSeg::Quad(p0, p1, p2) => {
            let (a, b) = (Point::new(p1.x - p0.x, p1.y - p0.y), Point::new(p2.x - p1.x, p2.y - p1.y));
            let scale = big(&[a, b]);
            for t in [crate::geom::quad_extremum(p0.x, p1.x, p2.x), crate::geom::quad_extremum(p0.y, p1.y, p2.y)]
                .into_iter()
                .flatten()
            {
                let d = Point::new((1.0 - t) * a.x + t * b.x, (1.0 - t) * a.y + t * b.y);
                axis_pt(crate::geom::quad_at(p0, p1, p2, t), d, scale);
            }
        }
        PathSeg::Cubic(p0, p1, p2, p3) => {
            let diff = |u: Point, v: Point| Point::new(v.x - u.x, v.y - u.y);
            let (a, b, c) = (diff(p0, p1), diff(p1, p2), diff(p2, p3));
            let scale = big(&[a, b, c]);
            for axis in [(p0.x, p1.x, p2.x, p3.x), (p0.y, p1.y, p2.y, p3.y)] {
                for t in crate::geom::cubic_extrema(axis.0, axis.1, axis.2, axis.3).into_iter().flatten() {
                    let u = 1.0 - t;
                    let (k0, k1, k2) = (u * u, 2.0 * u * t, t * t);
                    let d = Point::new(k0 * a.x + k1 * b.x + k2 * c.x, k0 * a.y + k1 * b.y + k2 * c.y);
                    axis_pt(crate::geom::cubic_at(p0, p1, p2, p3, t), d, scale);
                }
            }
        }
        PathSeg::ArcTo(p, a) => {
            let [m0, m1, m2, m3] = a.m;
            let scale = math::max(math::max(m0.abs(), m1.abs()), math::max(m2.abs(), m3.abs()));
            for base in [math::atan2(m1, m0), math::atan2(m3, m2)] {
                for k in [0.0, core::f64::consts::PI] {
                    if let Some(th) = crate::geom::angle_in_sweep(base + k, a.theta1, a.dtheta) {
                        let (sn, cs) = (math::sin(th), math::cos(th));
                        let d = Point::new(-m0 * sn + m1 * cs, -m2 * sn + m3 * cs);
                        axis_pt(a.at_from(p, th), d, scale);
                    }
                }
            }
        }
        _ => {}
    }
}

/// 曲線の内側の輪郭の尖り（太さの半分 × 曲率 = 1 の所。そこで輪郭の向きが 0 になり、外接矩形の端になりうる）の点を足す。
/// 尖りは `g = h²·(p′ × p″)² − |p′|⁶` の符号の変わる所。2 次曲線（p′ × p″ が一定）と弧（楕円の弧。|p′|² が 2θ の余弦の形）は
/// 閉じた式で、3 次曲線は g（t の 12 次）の Bernstein の形を分けて根を確かに囲んでから 2 分で絞る（ADR-134）。輪郭の上の点
/// しか足さないので、箱が線の輪郭より大きくはならない。
fn cusp_points(r: &mut Rect, seg: &PathSeg, h: f64) {
    match *seg {
        PathSeg::Quad(p0, p1, p2) => quad_cusps(r, p0, p1, p2, h),
        PathSeg::Cubic(p0, p1, p2, p3) => cubic_cusps(r, [p0, p1, p2, p3], h),
        PathSeg::ArcTo(p, a) => arc_cusps(r, p, &a, h),
        _ => {}
    }
}

/// 点 `p`（向き `d`）の両側の輪郭の点を足す（向きが 0 なら足さない）。
fn add_sides(r: &mut Rect, p: Point, d: Point, h: f64) {
    if d.x == 0.0 && d.y == 0.0 {
        return;
    }
    let n = left(unit(d));
    for k in [h, -h] {
        let q = off(p, n, k);
        if q.finite() {
            r.add(q);
        }
    }
}

/// 2 次曲線：p′ = 2(a + t·d)（a = p1 − p0、d = p2 − 2p1 + p0）で p′ × p″ = 4(a × d) は一定。g = 0 は
/// |a + t·d|² = (h·|a × d| / 2)^(2/3)。|a + t·d|² の最小は t_v = −(a·d)/|d|² の (a × d)²/|d|² なので、
/// t = t_v ± √(K/|d|² − (a × d)²/|d|⁴)。
fn quad_cusps(r: &mut Rect, p0: Point, p1: Point, p2: Point, h: f64) {
    let a = Point::new(p1.x - p0.x, p1.y - p0.y);
    let d = Point::new(p2.x - 2.0 * p1.x + p0.x, p2.y - 2.0 * p1.y + p0.y);
    let dd = d.x * d.x + d.y * d.y;
    if !(dd > 0.0 && dd.is_finite()) {
        return;
    }
    let x = a.x * d.y - a.y * d.x;
    let hx = h * x / 2.0;
    let k = math::cbrt(hx * hx);
    let tv = -(a.x * d.x + a.y * d.y) / dd;
    let xd = x / dd;
    let disc = k / dd - xd * xd;
    if !(disc > 0.0 && disc.is_finite() && tv.is_finite()) {
        return;
    }
    let w = disc.sqrt();
    for t in [tv - w, tv + w] {
        if t > 0.0 && t < 1.0 {
            let dir = Point::new(a.x + t * d.x, a.y + t * d.y);
            add_sides(r, crate::geom::quad_at(p0, p1, p2, t), dir, h);
        }
    }
}

/// 弧：点 = c + M·(cos θ, sin θ)、向き = M·(−sin θ, cos θ)。p′ × p″ は θ に依らず det M（掃く速さの 3 乗を除いて）で、
/// Q(θ) = |M·(−sin θ, cos θ)|² = P + X·cos 2θ + Y·sin 2θ（A = M の 1 列め、B = 2 列めとして P = (|A|² + |B|²)/2、
/// X = (|B|² − |A|²)/2、Y = −A·B）。g = 0 は Q = (h·|det M|)^(2/3) =: L で、R = √(X² + Y²)、φ = atan2(Y, X) として
/// θ = (φ ± acos((L − P)/R))/2 + kπ（円は R = 0 で尖りがない）。
fn arc_cusps(r: &mut Rect, p: Point, a: &crate::geom::ArcSeg, h: f64) {
    let [m0, m1, m2, m3] = a.m;
    let (aa, bb, ab) = (m0 * m0 + m2 * m2, m1 * m1 + m3 * m3, m0 * m1 + m2 * m3);
    let hd = h * (m0 * m3 - m1 * m2);
    let l = math::cbrt(hd * hd);
    let (x, y) = ((bb - aa) / 2.0, -ab);
    let rr = math::hypot(x, y);
    let q = (l - (aa + bb) / 2.0) / rr;
    if !(rr > 0.0 && q.is_finite() && q > -1.0 && q < 1.0) {
        return;
    }
    let phi = math::atan2(y, x);
    let al = math::acos(q);
    for base in [(phi + al) / 2.0, (phi - al) / 2.0] {
        for k in [0.0, core::f64::consts::PI] {
            if let Some(th) = crate::geom::angle_in_sweep(base + k, a.theta1, a.dtheta) {
                let (sn, cs) = (math::sin(th), math::cos(th));
                let dir = Point::new(-m0 * sn + m1 * cs, -m2 * sn + m3 * cs);
                add_sides(r, a.at_from(p, th), dir, h);
            }
        }
    }
}

/// 2 項係数 C(n, k)（n ≤ 12。Bernstein の形の積と次数の上げに使う）。
const BINOM: [[f64; 13]; 13] = [
    [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 3.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 4.0, 6.0, 4.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 5.0, 10.0, 10.0, 5.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 6.0, 15.0, 20.0, 15.0, 6.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 7.0, 21.0, 35.0, 35.0, 21.0, 7.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 8.0, 28.0, 56.0, 70.0, 56.0, 28.0, 8.0, 1.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 9.0, 36.0, 84.0, 126.0, 126.0, 84.0, 36.0, 9.0, 1.0, 0.0, 0.0, 0.0],
    [1.0, 10.0, 45.0, 120.0, 210.0, 252.0, 210.0, 120.0, 45.0, 10.0, 1.0, 0.0, 0.0],
    [1.0, 11.0, 55.0, 165.0, 330.0, 462.0, 462.0, 330.0, 165.0, 55.0, 11.0, 1.0, 0.0],
    [1.0, 12.0, 66.0, 220.0, 495.0, 792.0, 924.0, 792.0, 495.0, 220.0, 66.0, 12.0, 1.0],
];

fn binom(n: usize, k: usize) -> f64 {
    BINOM.get(n).and_then(|row| row.get(k)).copied().unwrap_or(0.0)
}

/// Bernstein の形の積：次数 m の係数 `a` と次数 n の係数 `b` から、次数 m + n の係数を `out`（長さ m + n + 1）に書く。
fn bern_mul(a: &[f64], b: &[f64], out: &mut [f64]) {
    let (m, n) = (a.len().saturating_sub(1), b.len().saturating_sub(1));
    for o in out.iter_mut() {
        *o = 0.0;
    }
    for (i, &x) in a.iter().enumerate() {
        for (j, &y) in b.iter().enumerate() {
            if let Some(o) = out.get_mut(i.saturating_add(j)) {
                *o += binom(m, i) * binom(n, j) * x * y;
            }
        }
    }
    let mn = m.saturating_add(n);
    for (k, o) in out.iter_mut().enumerate() {
        *o /= binom(mn, k);
    }
}

/// 3 次曲線の g の区間（Bernstein の係数・両端の t・分けた深さ）。
#[derive(Clone, Copy)]
struct Piece {
    c: [f64; 13],
    lo: f64,
    hi: f64,
    depth: u32,
}

/// 区間を真ん中で 2 つに分ける（de Casteljau）。
fn halve(p: &Piece) -> (Piece, Piece) {
    let mut w = p.c;
    let (mut l, mut r) = ([0.0f64; 13], [0.0f64; 13]);
    for k in 0..13usize {
        let last = 12usize.saturating_sub(k);
        if let (Some(lk), Some(&w0)) = (l.get_mut(k), w.first()) {
            *lk = w0;
        }
        if let (Some(rk), Some(&wl)) = (r.get_mut(last), w.get(last)) {
            *rk = wl;
        }
        for i in 0..last {
            let next = w.get(i.saturating_add(1)).copied().unwrap_or(0.0);
            if let Some(v) = w.get_mut(i) {
                *v = (*v + next) * 0.5;
            }
        }
    }
    let mid = (p.lo + p.hi) * 0.5;
    let depth = p.depth.saturating_add(1);
    (Piece { c: l, lo: p.lo, hi: mid, depth }, Piece { c: r, lo: mid, hi: p.hi, depth })
}

/// 係数の符号の変わる回数（0 は飛ばす）。
fn sign_changes(c: &[f64]) -> u32 {
    let (mut v, mut prev) = (0u32, 0i8);
    for &x in c {
        let s = if x > 0.0 {
            1
        } else if x < 0.0 {
            -1
        } else {
            0
        };
        if s != 0 {
            if prev != 0 && s != prev {
                v = v.saturating_add(1);
            }
            prev = s;
        }
    }
    v
}

/// 3 次曲線：g の Bernstein の係数（次数 12）を、符号の変わりが 1 回で両端の符号が違う区間（根がちょうど 1 つ）か、
/// 変わりのない区間（根がない）になるまで真ん中で分ける（明示の積み上げ。深さ [`CUSP_DEPTH`]・区間 [`CUSP_PIECES`]・
/// 根 [`CUSP_ROOTS`] まで）。根を囲んだ区間は g を直に求めて [`CUSP_HALVINGS`] 回の 2 分で絞る。深さの上限まで分けても
/// 囲めない（近い根か接する根）区間と、区間・根の上限で止めたときに残った符号の変わる区間は、真ん中の点を足す。座標は
/// 導関数の大きさで割ってから（あふれない）。
fn cubic_cusps(r: &mut Rect, p: [Point; 4], h: f64) {
    let [p0, p1, p2, p3] = p;
    let diff = |a: Point, b: Point| Point::new(3.0 * (b.x - a.x), 3.0 * (b.y - a.y));
    let raw = [diff(p0, p1), diff(p1, p2), diff(p2, p3)];
    let mut big = 0.0f64;
    for d in raw {
        big = math::max(big, math::max(d.x.abs(), d.y.abs()));
    }
    if !(big > 0.0 && big.is_finite()) {
        return;
    }
    // 導関数（次数 2）と 2 階の導関数（次数 1）の係数（big で割った）
    let dn = raw.map(|d| Point::new(d.x / big, d.y / big));
    let [d0, d1, d2] = dn;
    let en =
        [Point::new(2.0 * (d1.x - d0.x), 2.0 * (d1.y - d0.y)), Point::new(2.0 * (d2.x - d1.x), 2.0 * (d2.y - d1.y))];
    let hn = h / big;
    let (dx, dy) = (dn.map(|d| d.x), dn.map(|d| d.y));
    let (ex, ey) = (en.map(|e| e.x), en.map(|e| e.y));
    // c = p′ × p″（次数 3）・s = |p′|²（次数 4）
    let (mut c1, mut c2) = ([0.0f64; 4], [0.0f64; 4]);
    bern_mul(&dx, &ey, &mut c1);
    bern_mul(&dy, &ex, &mut c2);
    let mut c = [0.0f64; 4];
    for (k, v) in c.iter_mut().enumerate() {
        *v = c1.get(k).copied().unwrap_or(0.0) - c2.get(k).copied().unwrap_or(0.0);
    }
    let (mut s1, mut s2) = ([0.0f64; 5], [0.0f64; 5]);
    bern_mul(&dx, &dx, &mut s1);
    bern_mul(&dy, &dy, &mut s2);
    let mut s = [0.0f64; 5];
    for (k, v) in s.iter_mut().enumerate() {
        *v = s1.get(k).copied().unwrap_or(0.0) + s2.get(k).copied().unwrap_or(0.0);
    }
    // g = hn²·c²（次数 6 を 12 に上げる）− s³
    let mut cc = [0.0f64; 7];
    bern_mul(&c, &c, &mut cc);
    let mut cc12 = [0.0f64; 13];
    bern_mul(&cc, &[1.0; 7], &mut cc12);
    let mut ss = [0.0f64; 9];
    bern_mul(&s, &s, &mut ss);
    let mut sss = [0.0f64; 13];
    bern_mul(&ss, &s, &mut sss);
    let mut g = [0.0f64; 13];
    for (k, v) in g.iter_mut().enumerate() {
        *v = hn * hn * cc12.get(k).copied().unwrap_or(0.0) - sss.get(k).copied().unwrap_or(0.0);
    }
    if !g.iter().all(|v| v.is_finite()) {
        return;
    }
    // 導関数（big で割った）と g を t で直に
    let deriv = |t: f64| -> (Point, Point) {
        let u = 1.0 - t;
        let (b0, b1, b2) = (u * u, 2.0 * u * t, t * t);
        let [e0, e1] = en;
        (
            Point::new(b0 * d0.x + b1 * d1.x + b2 * d2.x, b0 * d0.y + b1 * d1.y + b2 * d2.y),
            Point::new(u * e0.x + t * e1.x, u * e0.y + t * e1.y),
        )
    };
    let g_at = |t: f64| -> f64 {
        let (a, b) = deriv(t);
        let cr = a.x * b.y - a.y * b.x;
        let sq = a.x * a.x + a.y * a.y;
        hn * hn * cr * cr - sq * sq * sq
    };
    let add = |r: &mut Rect, t: f64| {
        add_sides(r, crate::geom::cubic_at(p0, p1, p2, p3, t), deriv(t).0, h);
    };
    let mut stack = [Piece { c: [0.0; 13], lo: 0.0, hi: 0.0, depth: 0 }; CUSP_DEPTH as usize + 1];
    if let Some(top) = stack.first_mut() {
        *top = Piece { c: g, lo: 0.0, hi: 1.0, depth: 0 };
    }
    let (mut len, mut pieces, mut roots) = (1usize, 0u32, 0u32);
    while let Some(k) = len.checked_sub(1) {
        if pieces >= CUSP_PIECES || roots >= CUSP_ROOTS {
            break;
        }
        len = k;
        let Some(&piece) = stack.get(k) else { break };
        pieces = pieces.saturating_add(1);
        let v = sign_changes(&piece.c);
        if v == 0 {
            continue;
        }
        let (g0, g1) = (piece.c.first().copied().unwrap_or(0.0), piece.c.last().copied().unwrap_or(0.0));
        if v == 1 && g0 != 0.0 && g1 != 0.0 && (g0 < 0.0) != (g1 < 0.0) {
            // 根がちょうど 1 つ：2 分で絞る
            let (mut lo, mut hi) = (piece.lo, piece.hi);
            let neg = g0 < 0.0;
            for _ in 0..CUSP_HALVINGS {
                let mid = (lo + hi) * 0.5;
                if (g_at(mid) < 0.0) == neg {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            roots = roots.saturating_add(1);
            add(r, (lo + hi) * 0.5);
            continue;
        }
        if piece.depth >= CUSP_DEPTH {
            roots = roots.saturating_add(1);
            add(r, (piece.lo + piece.hi) * 0.5);
            continue;
        }
        let (left_half, right_half) = halve(&piece);
        // 左を先に（右を下に積む）
        for half in [right_half, left_half] {
            if let Some(slot) = stack.get_mut(len) {
                *slot = half;
                len = len.saturating_add(1);
            }
        }
    }
    // 上限で止めたら、積み上げに残った区間のうち符号の変わるものの真ん中の点を足す（右の側の尖りを黙って落とさない。
    // 多くて深さ ＋ 1 個。C2b-A・C2c の 4 回目のレビュー）
    for piece in stack.get(..len).unwrap_or(&[]) {
        if sign_changes(&piece.c) > 0 {
            add(r, (piece.lo + piece.hi) * 0.5);
        }
    }
}

/// 3 次曲線の尖りを探す深さ・区間・根・2 分の上限（[`cubic_cusps`]。手間は [`cost::SBOX_CUBIC`] の内）。深さ 20 で分けた
/// 区間の幅は 2⁻²⁰、根は多くて 8（曲率の極は p′ × p″ の根 2 つと、次数 5 の式の根 5 つまで）。
const CUSP_DEPTH: u32 = 20;
const CUSP_PIECES: u32 = 96;
const CUSP_ROOTS: u32 = 8;
const CUSP_HALVINGS: u32 = 12;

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
