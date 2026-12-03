//! 平坦化（architecture.md §6.1・ADR-30・ADR-38）。
//!
//! - 曲線を分ける数は、描く座標系に写した制御点（弧は楕円の行列）と許容の誤差 `tol`（画素）だけから、先に閉じた式で
//!   決める（適応的な分割をしない。切る矩形を見ない）。点は t（弧は角）を均等に分けた位置で求める
//!   - 2 次曲線：2 階の導関数は一定で `2(P0 − 2P1 + P2)`。区間の長さ h の弦の誤差は `|B''| h² / 8` 以下なので、
//!     `n = ⌈√(|P0 − 2P1 + P2| / (4 tol))⌉`
//!   - 3 次曲線：`|B''(t)| ≤ 6 max(|P0 − 2P1 + P2|, |P1 − 2P2 + P3|)` なので、`n = ⌈√(3M / (4 tol))⌉`
//!   - 弧：`|P''(θ)| ≤ r`（行列の最大の特異値）なので、`n = ⌈|Δθ| √(r / (8 tol))⌉`
//! - 制御点（弧は楕円の外接矩形）がすべて決まった箱（±2²² 画素）の外の同じ側にある曲線は分けない（1 本の線にする。箱の
//!   外の線は固定小数に直す前に切る）。巨大な図形でも点の数が増えない
//! - 点はユーザー単位で求める（線の外形と破線をユーザー単位で作るため）。最後の点は書いたとおりの終わりの点
//! - 細い線（[`Flat::Hair`]）は Chrome の細い線と同じ数に分ける（許容の誤差でなく、描く座標系の制御点から決まる 2 の冪。
//!   区間ごとの継ぎ目の画素が薄くなる所が Chrome と同じになる。ADR-183）：
//!   - 2 次曲線：始めと終わりの中点と制御点の差の、軸ごとの天井 `ix`・`iy` の安い距離 `d = 大 ＋ 小 / 2`（整数）から、段
//!     `ℓ = ⌈d の 2 進の桁の数 / 2⌉`（5 まで）。`2^ℓ` に分ける
//!   - 3 次曲線：`P1 − (2P0 + P3)/3` と `P2 − (P0 + 2P3)/3` の成分の絶対値の最大 `δ` が `4^ℓ / 8` 未満になる最小の段 `ℓ`
//!     （11 まで）。`2^ℓ` に分ける
//!   - 弧：`⌈|Δθ| ÷ 120°⌉` 個（4 まで）の等しい角の部分に分け、部分ごとに conic（重み `cos(半角)`）の 2 次曲線への近似の
//!     誤差 `|w − 1| / (4(1 + w)) × |P0 − 2P1 + P2|` が 0.25 以下になるまで 4 で割る回数 `p`（5 まで）だけ角を半分にし、
//!     その小さな弧ごとに、両端の接線の交わる点を制御点とする 2 次曲線を上の 2 次曲線と同じに分ける（点は 2 次曲線の上で、
//!     弧の上でない）
//!   - 点は t を均等に分けた位置（弧は小さな弧ごとの 2 次曲線の t）。細い線の点は描く座標系で返す：制御点を描く座標系に
//!     写して f32 に丸め、f32 の係数の式（2 次は `(A t + B) t + C`、3 次は `((A t + B) t + C) t + D`）で求める（Chrome
//!     の Skia は座標を f32 で持ち、点を同じ形の式で求める。1/64 画素の境にちょうど乗る点の床が Chrome と同じになる。
//!     |座標| が [`HAIR_F32`] を超えるものは丸めず f64 のまま（見積もりが f32 の誤差を弦ごとの余白で抑えられる範囲。
//!     determinism.md §2.6 の f32 の注釈）

use super::{ArcSeg, PathSeg, Point, Transform, cubic_at, quad_at, transform_seg};
use crate::budget::{Budget, chunk_len};
use crate::cost;
use crate::error::Error;
use crate::math;

/// 決まった箱の半分の幅（画素）。キャンバスにも範囲にも依らない（ADR-30 (2)）。
pub(crate) const BOX: f64 = 4_194_304.0;

/// 浮動小数の数を分ける数にする（有限でないか大きすぎれば `u64::MAX`、1 未満は 1）。
fn to_count(x: f64) -> u64 {
    if x.is_nan() || x >= 1.8e19 {
        return u64::MAX;
    }
    let n = x.ceil();
    if n < 1.0 { 1 } else { n as u64 }
}

/// 点の向きの大きさ。
fn norm(x: f64, y: f64) -> f64 {
    math::hypot(x, y)
}

/// 点がすべて、箱を `reach` だけ広げた矩形の外の同じ側にあるか（線は外形が中心の線から `reach` まで届くので、その分を
/// 広げて見る。塗りは 0。単位の 1 回目のレビュー）。
fn outside_one_side(pts: &[Point], reach: f64) -> bool {
    let b = BOX + reach;
    let all = |f: &dyn Fn(&Point) -> bool| pts.iter().all(f);
    all(&|p| p.x < -b) || all(&|p| p.x > b) || all(&|p| p.y < -b) || all(&|p| p.y > b)
}

/// 描く座標系の区間を分ける数（1 以上）。線・閉じ・始まりは 1。`reach` は外形が届く距離（画素。塗りは 0）。
pub(crate) fn pieces_device(seg: &PathSeg, tol: f64, reach: f64) -> u64 {
    match *seg {
        PathSeg::Move(_) | PathSeg::Line(..) | PathSeg::Close(..) => 1,
        PathSeg::Quad(p0, p1, p2) => {
            if outside_one_side(&[p0, p1, p2], reach) {
                return 1;
            }
            let m = norm(p0.x - 2.0 * p1.x + p2.x, p0.y - 2.0 * p1.y + p2.y);
            to_count((m / (4.0 * tol)).sqrt())
        }
        PathSeg::Cubic(p0, p1, p2, p3) => {
            if outside_one_side(&[p0, p1, p2, p3], reach) {
                return 1;
            }
            let a = norm(p0.x - 2.0 * p1.x + p2.x, p0.y - 2.0 * p1.y + p2.y);
            let b = norm(p1.x - 2.0 * p2.x + p3.x, p1.y - 2.0 * p2.y + p3.y);
            to_count((3.0 * math::max(a, b) / (4.0 * tol)).sqrt())
        }
        PathSeg::ArcTo(p, a) => {
            let [m0, m1, m2, m3] = a.m;
            let ex = norm(m0, m1);
            let ey = norm(m2, m3);
            let corners = [Point::new(a.c.x - ex, a.c.y - ey), Point::new(a.c.x + ex, a.c.y + ey), p, a.end];
            if outside_one_side(&corners, reach) {
                return 1;
            }
            let r = a.max_radius();
            to_count(a.dtheta.abs() * (r / (8.0 * tol)).sqrt())
        }
    }
}

/// ユーザー単位の区間を、変形 `t` の下で分ける数。
pub(crate) fn pieces(seg: &PathSeg, t: &Transform, tol: f64, reach: f64) -> u64 {
    pieces_device(&transform_seg(seg, t), tol, reach)
}

/// 平坦化の仕方：許容の誤差（画素）か、細い線（Chrome の細い線と同じ分け方。ADR-183）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Flat {
    Tol(f64),
    Hair,
}

/// 細い線の 2 次曲線の段の上限（`2^5 = 32` に分ける）。
pub(crate) const HAIR_QUAD_LEVEL: u32 = 5;
/// 細い線の 3 次曲線の段の上限（`2^11 = 2048` に分ける）。
pub(crate) const HAIR_CUBIC_LEVEL: u32 = 11;
/// 細い線の弧の conic の部分を半分にする回数の上限（32 個の小さな弧）。
pub(crate) const HAIR_CONIC_LEVEL: u32 = 5;
/// 細い線の弧を分ける部分の数の上限（|Δθ| ≤ 2π なら 3。丸めの分を 1 つ足す）。
pub(crate) const HAIR_ARC_PARTS: u64 = 4;
/// conic を 2 次曲線で近似する誤差の許し（画素）。
const HAIR_CONIC_TOL: f64 = 0.25;
/// 細い線の弧の 1 つの部分の角の上限（120°）。
const HAIR_ARC_PART: f64 = 2.0 * core::f64::consts::FRAC_PI_3;

/// 有限の正の数の天井を整数に（有限でないか大きすぎれば `u64::MAX`。負と 0 は 0）。
fn ceil_count(x: f64) -> u64 {
    if x.is_nan() || x >= 1.8e19 {
        return u64::MAX;
    }
    if x <= 0.0 { 0 } else { x.ceil() as u64 }
}

/// 2 の `k` 乗（細い線の分ける数。`k` は 11 以下だが、64 以上でも折り返さず頭打ち）。
fn pow2(k: u32) -> u64 {
    1u64.checked_shl(k).unwrap_or(u64::MAX)
}

/// 細い線の点を f32 で求める座標の大きさの上限（描く座標系の画素。2¹³）。これ以下の制御点の点の f32 の誤差は、1 つの点で
/// 0.2 画素・1 本の弦の長さで [`hair_slack`] 以下（見積もりの見る箱の余白 2.5 画素と画素の届く 1.5 画素の差の内）。
pub(crate) const HAIR_F32: f64 = 8192.0;

/// 細い線の座標を f32 に丸める（Chrome の Skia は座標を f32 で持つ。|v| が [`HAIR_F32`] を超えれば丸めない。f32 にするので
/// f64 の値と違いうるのは承知のうえ：determinism.md §2.6。ADR-183）。
pub(crate) fn hair_round(v: f64) -> f64 {
    if v.abs() <= HAIR_F32 { f64::from(v as f32) } else { v }
}

/// [`hair_round`] を点の両方の成分に。
pub(crate) fn hair_point(p: Point) -> Point {
    Point::new(hair_round(p.x), hair_round(p.y))
}

/// 制御点がどれも [`HAIR_F32`] の内か（f32 の係数の式で求める条件）。
fn in_box(pts: &[Point]) -> bool {
    pts.iter().all(|p| p.x.abs() <= HAIR_F32 && p.y.abs() <= HAIR_F32)
}

/// 細い線の区間（ユーザー単位。描く座標系への変形 `t`）の弦 1 本の長さが、f32 の丸めと係数の式で f64 の曲線（線分）から
/// ずれる量の上限（画素）：制御点の座標の大きさ `m`（[`HAIR_F32`] で頭打ち。弧は中心 ± 半径の 2 倍）の `(m + 1) × 2⁻¹⁴`。
/// 3 次の係数の式の丸めは 1 つの座標で `m × 2⁻¹⁶` 以下（係数は 8m・12m・6m まで、途中の値は 27m までで、丸めの和が 256 回
/// 分の 2⁻²⁴ を超えない）。弦の長さは両端の点の誤差の和で、点は 2 次元なので 4 倍まで見る。見積もりが f64 の長さに弦ごとに
/// 足す（ADR-183）。
pub(crate) fn hair_slack(seg: &PathSeg, t: &Transform) -> f64 {
    let mut m: f64 = 0.0;
    let mut see = |p: Point| {
        let p = t.apply(p);
        m = math::max(m, math::max(p.x.abs(), p.y.abs()));
    };
    match *seg {
        PathSeg::Move(p) => see(p),
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => {
            see(a);
            see(b);
        }
        PathSeg::Quad(a, b, c) => {
            see(a);
            see(b);
            see(c);
        }
        PathSeg::Cubic(a, b, c, d) => {
            see(a);
            see(b);
            see(c);
            see(d);
        }
        PathSeg::ArcTo(a, arc) => {
            let da = arc.transformed(t);
            let r = 2.0 * da.max_radius();
            m = math::max(t.apply(a).x.abs(), t.apply(a).y.abs());
            m = math::max(m, math::max(da.c.x.abs() + r, da.c.y.abs() + r));
        }
    }
    let m = if m.is_nan() || m > HAIR_F32 { HAIR_F32 } else { m };
    (m + 1.0) * (1.0 / 16384.0)
}

/// 細い線の区間が、決まった箱で切るときに丸めで形を失いうるほど大きいか（描く座標系の制御点（弧は中心 ± 半径）のどれかの
/// |座標| が 2³⁰ を超えるか、有限でない）。見積もりはそういう弦の長さを信じず、弦ごとにキャンバスの辺の長さで数える
/// （ADR-183）。
pub(crate) fn hair_huge(seg: &PathSeg, t: &Transform) -> bool {
    const WELL: f64 = (1u64 << 30) as f64;
    let big = |p: Point| {
        let p = t.apply(p);
        !(p.x.abs() <= WELL && p.y.abs() <= WELL)
    };
    match *seg {
        PathSeg::Move(p) => big(p),
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => big(a) || big(b),
        PathSeg::Quad(a, b, c) => big(a) || big(b) || big(c),
        PathSeg::Cubic(a, b, c, d) => big(a) || big(b) || big(c) || big(d),
        PathSeg::ArcTo(a, arc) => {
            let da = arc.transformed(t);
            let r = da.max_radius();
            big(a) || !(da.c.x.abs() + r <= WELL && da.c.y.abs() + r <= WELL)
        }
    }
}

/// 細い線の 2 次曲線（描く座標系。[`hair_point`] で丸めた制御点）の t の点。制御点が決まった箱の内なら f32 の係数の式
/// `(A t + B) t + C`（Chrome と同じ丸め。determinism.md §2.6 の f32）、外なら f64 の式。
fn hair_quad_at(p0: Point, p1: Point, p2: Point, t: f64) -> Point {
    if !in_box(&[p0, p1, p2]) {
        return quad_at(p0, p1, p2, t);
    }
    let tf = t as f32;
    let ev = |a0: f64, a1: f64, a2: f64| {
        let (a0, a1, a2) = (a0 as f32, a1 as f32, a2 as f32);
        let a = a2 - 2.0 * a1 + a0;
        let b = 2.0 * (a1 - a0);
        f64::from((a * tf + b) * tf + a0)
    };
    Point::new(ev(p0.x, p1.x, p2.x), ev(p0.y, p1.y, p2.y))
}

/// 細い線の 3 次曲線（描く座標系。丸めた制御点）の t の点（f32 の係数の式 `((A t + B) t + C) t + D`。箱の外は f64）。
fn hair_cubic_at(p0: Point, p1: Point, p2: Point, p3: Point, t: f64) -> Point {
    if !in_box(&[p0, p1, p2, p3]) {
        return cubic_at(p0, p1, p2, p3, t);
    }
    let tf = t as f32;
    let ev = |a0: f64, a1: f64, a2: f64, a3: f64| {
        let (a0, a1, a2, a3) = (a0 as f32, a1 as f32, a2 as f32, a3 as f32);
        let a = a3 + 3.0 * (a1 - a2) - a0;
        let b = 3.0 * (a2 - (a1 + a1) + a0);
        let c = 3.0 * (a1 - a0);
        f64::from(((a * tf + b) * tf + c) * tf + a0)
    };
    Point::new(ev(p0.x, p1.x, p2.x, p3.x), ev(p0.y, p1.y, p2.y, p3.y))
}

/// 2 次曲線の段：差の成分の大きさ `dx`・`dy`（描く座標系）の天井の安い距離の、2 進の桁の数の半分の切り上げ（5 まで）。
fn hair_quad_level_of(dx: f64, dy: f64) -> u32 {
    let (ix, iy) = (ceil_count(dx.abs()), ceil_count(dy.abs()));
    let d = if ix > iy { ix.saturating_add(iy / 2) } else { iy.saturating_add(ix / 2) };
    let bits = 64u32.saturating_sub(d.leading_zeros());
    (bits.saturating_add(1) / 2).min(HAIR_QUAD_LEVEL)
}

/// 細い線の 2 次曲線（描く座標系）の段。
pub(crate) fn hair_quad_level(p0: Point, p1: Point, p2: Point) -> u32 {
    hair_quad_level_of((p0.x + p2.x) / 2.0 - p1.x, (p0.y + p2.y) / 2.0 - p1.y)
}

/// 細い線の 3 次曲線（描く座標系）の段。
pub(crate) fn hair_cubic_level(p0: Point, p1: Point, p2: Point, p3: Point) -> u32 {
    let third = 1.0 / 3.0;
    let comps = [
        (p1.x - (2.0 * p0.x + p3.x) * third).abs(),
        (p1.y - (2.0 * p0.y + p3.y) * third).abs(),
        (p2.x - (p0.x + 2.0 * p3.x) * third).abs(),
        (p2.y - (p0.y + 2.0 * p3.y) * third).abs(),
    ];
    let mut diff = 0.0f64;
    for v in comps {
        // NaN は上限の段にする（比べがみな偽）
        diff = if v.is_nan() || diff.is_nan() { f64::NAN } else { math::max(diff, v) };
    }
    let mut tol = 0.125f64;
    for level in 0..HAIR_CUBIC_LEVEL {
        if diff < tol {
            return level;
        }
        tol *= 4.0;
    }
    HAIR_CUBIC_LEVEL
}

/// 細い線の弧の、小さな弧ごとの 2 次曲線の 1 つ（角は始めの角からの差。`half` は小さな弧の半角）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct HairArcQuad {
    pub(crate) from: f64,
    pub(crate) to: f64,
    pub(crate) half: f64,
    /// 2 次曲線の段（`2^level` に分ける）
    pub(crate) level: u32,
    /// 弧の最後の小さな弧（終わりの点は書いたとおりの点）
    pub(crate) last: bool,
}

/// 細い線の弧の小さな弧の手間（三角関数を 1 つの小さな弧で 6 回まで。数えと平坦化が払う）。
pub(crate) const HAIR_ARC_QUAD: u64 = 160;

/// 細い線の弧（`dev` は描く座標系の弧）を、小さな弧の 2 次曲線ごとに `f` へ渡す（[`Flat::Hair`]）。小さな弧ごとに
/// [`HAIR_ARC_QUAD`] を払う。
pub(crate) fn hair_arc_walk(
    dev: &ArcSeg,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(HairArcQuad) -> Result<(), Error>,
) -> Result<(), Error> {
    let total = dev.dtheta;
    let parts = match ceil_count(total.abs() / HAIR_ARC_PART) {
        0 => 1,
        k if k > HAIR_ARC_PARTS => HAIR_ARC_PARTS,
        k => k,
    };
    let part = total / parts as f64;
    let ph = part / 2.0;
    let (cos_ph, sin_ph) = (math::cos(ph), math::sin(ph));
    let [m0, m1, m2, m3] = dev.m;
    // 角 θ の向きの楕円の上の向き（中心からの差。M · (cos θ, sin θ)）の長さ
    let radial = |theta: f64| {
        let (s, c) = (math::sin(theta), math::cos(theta));
        (m0 * c + m1 * s, m2 * c + m3 * s)
    };
    for j in 0..parts {
        budget.spend(HAIR_ARC_QUAD)?;
        let a0 = part * j as f64;
        // 部分の conic：P0 − 2P1 + P2 = −2 (sin² h / cos h) · M·U(θ の中)（h は部分の半角）
        let (ux, uy) = radial(dev.theta1 + a0 + ph);
        let k = if cos_ph != 0.0 { 2.0 * sin_ph * sin_ph / cos_ph } else { f64::INFINITY };
        let w = cos_ph;
        let ratio = ((w - 1.0) / (4.0 * (1.0 + w))).abs();
        let mut err = ratio * (k * math::hypot(ux, uy)).abs();
        let mut p = 0u32;
        while p < HAIR_CONIC_LEVEL && (err > HAIR_CONIC_TOL || err.is_nan()) {
            err *= 0.25;
            p = p.saturating_add(1);
        }
        let n = pow2(p);
        let sub = part / n as f64;
        let sh = sub / 2.0;
        let (cos_sh, sin_sh) = (math::cos(sh), math::sin(sh));
        let ks = if cos_sh != 0.0 { sin_sh * sin_sh / cos_sh } else { f64::INFINITY };
        for i in 0..n {
            budget.spend(HAIR_ARC_QUAD)?;
            let from = a0 + sub * i as f64;
            let (vx, vy) = radial(dev.theta1 + from + sh);
            // 2 次曲線の中点と制御点の差 = −(sin² h / cos h) · M·U(θ の中)
            let level = hair_quad_level_of(ks * vx, ks * vy);
            let last = j.saturating_add(1) == parts && i.saturating_add(1) == n;
            f(HairArcQuad { from, to: from + sub, half: sh, level, last })?;
        }
    }
    Ok(())
}

/// 細い線で区間（ユーザー単位）を分ける数（線・閉じ・始まりは 1）と、弧の部分と小さな弧の数（[`HAIR_ARC_QUAD`] を払う
/// 回数）。弧は小さな弧ごとに払って数える。
pub(crate) fn hair_pieces(seg: &PathSeg, t: &Transform, reach: f64, budget: &Budget<'_>) -> Result<(u64, u64), Error> {
    let dev = transform_seg(seg, t);
    let r = hair_point;
    Ok(match dev {
        PathSeg::Move(_) | PathSeg::Line(..) | PathSeg::Close(..) => (1, 0),
        PathSeg::Quad(p0, p1, p2) => {
            if outside_one_side(&[p0, p1, p2], reach) {
                return Ok((1, 0));
            }
            (pow2(hair_quad_level(r(p0), r(p1), r(p2))), 0)
        }
        PathSeg::Cubic(p0, p1, p2, p3) => {
            if outside_one_side(&[p0, p1, p2, p3], reach) {
                return Ok((1, 0));
            }
            (pow2(hair_cubic_level(r(p0), r(p1), r(p2), r(p3))), 0)
        }
        PathSeg::ArcTo(p, a) => {
            if arc_outside(p, &a, reach) {
                return Ok((1, 0));
            }
            let (mut total, mut steps) = (0u64, 0u64);
            hair_arc_walk(&a, budget, &mut |q| {
                total = total.saturating_add(pow2(q.level));
                steps = steps.saturating_add(1);
                Ok(())
            })?;
            // 部分ごとの払いも数える（部分は小さな弧より多くない）
            (total.max(1), steps.saturating_mul(2))
        }
    })
}

/// 弧（描く座標系）の楕円の外接矩形と両端が、箱の外の同じ側にあるか。
fn arc_outside(p: Point, a: &ArcSeg, reach: f64) -> bool {
    let [m0, m1, m2, m3] = a.m;
    let ex = norm(m0, m1);
    let ey = norm(m2, m3);
    let corners = [Point::new(a.c.x - ex, a.c.y - ey), Point::new(a.c.x + ex, a.c.y + ey), p, a.end];
    outside_one_side(&corners, reach)
}

/// 区間を平坦化した点（ユーザー単位）を、始めの点を除いて順に `out` に渡す（最後は終わりの点）。分ける数は描く座標系で
/// 決める（[`pieces`]）。曲線は分ける数を求める決まった手間（[`cost::FLATTEN_CURVE`]）を払い、分ける数の分の手間を塊ごとに
/// 前払いする。`Move`・`Close` は何も渡さない（呼び手が扱う）。
pub(crate) fn flatten_seg(
    seg: &PathSeg,
    t: &Transform,
    tol: f64,
    reach: f64,
    budget: &Budget<'_>,
    out: &mut dyn FnMut(Point) -> Result<(), Error>,
) -> Result<(), Error> {
    flatten_seg_with(seg, t, Flat::Tol(tol), reach, budget, out)
}

/// [`flatten_seg`] を平坦化の仕方 `flat` で（細い線は [`Flat::Hair`]：Chrome の細い線と同じ数に分け、点は描く座標系で
/// 渡す。ADR-183）。
pub(crate) fn flatten_seg_with(
    seg: &PathSeg,
    t: &Transform,
    flat: Flat,
    reach: f64,
    budget: &Budget<'_>,
    out: &mut dyn FnMut(Point) -> Result<(), Error>,
) -> Result<(), Error> {
    let tol = match flat {
        Flat::Tol(tol) => tol,
        Flat::Hair => return flatten_hair(seg, t, reach, budget, out),
    };
    let n = match seg {
        PathSeg::Move(_) | PathSeg::Close(..) => return Ok(()),
        PathSeg::Line(_, b) => {
            budget.spend(cost::FLATTEN_POINT)?;
            return out(*b);
        }
        _ => {
            budget.spend(cost::FLATTEN_CURVE)?;
            pieces(seg, t, tol, reach)
        }
    };
    let step = chunk_len(cost::FLATTEN_POINT) as u64;
    let nf = n as f64;
    // 終わった点の数（n が u64::MAX でも終わる。単位 1 の 4 回目のレビュー）
    let mut done = 0u64;
    while done < n {
        let k = step.min(n.saturating_sub(done));
        budget.spend(k.saturating_mul(cost::FLATTEN_POINT))?;
        for j in 1..=k {
            let i = done.saturating_add(j);
            let p = if i == n {
                end_point(seg)
            } else {
                let u = (i as f64) / nf;
                match *seg {
                    PathSeg::Quad(p0, p1, p2) => quad_at(p0, p1, p2, u),
                    PathSeg::Cubic(p0, p1, p2, p3) => cubic_at(p0, p1, p2, p3, u),
                    PathSeg::ArcTo(from, a) => a.at_offset(from, a.dtheta * u),
                    _ => end_point(seg),
                }
            };
            out(p)?;
        }
        done = done.saturating_add(k);
    }
    Ok(())
}

/// `p0` → `p2` の 2 次曲線（制御点 `p1`）の点を、t を `n` に均等に分けた位置で `out` に渡す（始めの点を除く。最後は
/// `p2`）。点ごとの手間を塊ごとに前払いする。
fn emit_uniform(
    n: u64,
    at: &dyn Fn(f64) -> Point,
    end: Point,
    budget: &Budget<'_>,
    out: &mut dyn FnMut(Point) -> Result<(), Error>,
) -> Result<(), Error> {
    let step = chunk_len(cost::FLATTEN_POINT) as u64;
    let nf = n as f64;
    let mut done = 0u64;
    while done < n {
        let k = step.min(n.saturating_sub(done));
        budget.spend(k.saturating_mul(cost::FLATTEN_POINT))?;
        for j in 1..=k {
            let i = done.saturating_add(j);
            out(if i == n { end } else { at((i as f64) / nf) })?;
        }
        done = done.saturating_add(k);
    }
    Ok(())
}

/// 細い線の平坦化（[`Flat::Hair`]）。分ける数も点も描く座標系で決め、点は描く座標系（[`hair_point`] で f32 に丸めた制御点
/// から f32 の係数の式で求めたもの）で渡す。最後は終わりの点を写して丸めたもの。
fn flatten_hair(
    seg: &PathSeg,
    t: &Transform,
    reach: f64,
    budget: &Budget<'_>,
    out: &mut dyn FnMut(Point) -> Result<(), Error>,
) -> Result<(), Error> {
    let dev = |p: Point| hair_point(t.apply(p));
    match *seg {
        PathSeg::Move(_) | PathSeg::Close(..) => Ok(()),
        PathSeg::Line(_, b) => {
            budget.spend(cost::FLATTEN_POINT)?;
            out(dev(b))
        }
        PathSeg::Quad(p0, p1, p2) => {
            budget.spend(cost::FLATTEN_CURVE)?;
            let (n, _) = hair_pieces(seg, t, reach, budget)?;
            let (d0, d1, d2) = (dev(p0), dev(p1), dev(p2));
            emit_uniform(n, &|u| hair_quad_at(d0, d1, d2, u), d2, budget, out)
        }
        PathSeg::Cubic(p0, p1, p2, p3) => {
            budget.spend(cost::FLATTEN_CURVE)?;
            let (n, _) = hair_pieces(seg, t, reach, budget)?;
            let (d0, d1, d2, d3) = (dev(p0), dev(p1), dev(p2), dev(p3));
            emit_uniform(n, &|u| hair_cubic_at(d0, d1, d2, d3, u), d3, budget, out)
        }
        PathSeg::ArcTo(from, a) => {
            budget.spend(cost::FLATTEN_CURVE)?;
            let da = a.transformed(t);
            if arc_outside(t.apply(from), &da, reach) {
                budget.spend(cost::FLATTEN_POINT)?;
                return out(dev(a.end));
            }
            let mut p0 = from;
            hair_arc_walk(&da, budget, &mut |q| {
                // 小さな弧の 2 次曲線：両端は弧の上の点、制御点は両端の接線の交わる点（弦の中点から弧の中の点へ
                // (1 + cos h) / cos h 倍。affine の写しで変わらない比）。ユーザー単位で求めてから写して丸める
                let p2 = if q.last { a.end } else { a.at_offset(from, q.to) };
                let m = a.at_offset(from, (q.from + q.to) / 2.0);
                let c = Point::new((p0.x + p2.x) / 2.0, (p0.y + p2.y) / 2.0);
                let ch = math::cos(q.half);
                let k = (1.0 + ch) / ch;
                let k = if k.is_finite() { k } else { 1.0 };
                let p1 = Point::new(c.x + (m.x - c.x) * k, c.y + (m.y - c.y) * k);
                let (d0, d1, d2) = (dev(p0), dev(p1), dev(p2));
                emit_uniform(pow2(q.level), &|u| hair_quad_at(d0, d1, d2, u), d2, budget, &mut *out)?;
                p0 = p2;
                Ok(())
            })
        }
    }
}

/// 区間の終わりの点。
pub(crate) fn end_point(seg: &PathSeg) -> Point {
    match *seg {
        PathSeg::Move(p) | PathSeg::Line(_, p) | PathSeg::Quad(_, _, p) | PathSeg::Cubic(_, _, _, p) => p,
        PathSeg::ArcTo(_, a) => a.end,
        PathSeg::Close(_, s) => s,
    }
}

#[cfg(test)]
mod tests;
