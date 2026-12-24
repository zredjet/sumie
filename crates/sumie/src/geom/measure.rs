//! Chrome が破線のために道の長さを測る細かさ（ADR-262）。`pathLength` の倍は倍率 1 で測った長さから、破線の置き場は描く倍率で
//! 測った長さで決まる。曲線は弦に分けて測るので、拡大した曲線では置き場の周のほうが長くなり、ちょうど 1 周で終わるはずの並びの
//! あとに、ごく短い次の破線が始まる（始めの角がつながり、端が付く）。ここでは 2 つの長さの比を求める。
//!
//! 測り方は Chrome 159 の出力から：
//! - 曲線を、弦からの離れ（x と y の差の大きい方。f32）が 0.5 ÷ 倍率 以下になるまで、媒介変数の半分に分け、弦の長さを足す。
//!   離れは、2 次曲線と弧では真ん中の点と弦の真ん中の差、3 次曲線では制御点と弦を 3 等分した点の差。弧は細い線と同じく 120°
//!   までの部分に等分し、部分ごとに重みつきの 2 次曲線（conic）の媒介変数で分ける（角で等分すると境が合わない）
//! - 長さの和は f32 なので、分けて増える長さが和の [`SEEN`] 倍ほどより短ければ、同じ長さになる（ほとんど平らな曲線）

use super::hairline::{HAIR_ARC_PARTS, arc_parts};
use super::{PathRef, PathSeg, Point, cubic_at, quad_at};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::math;

/// 倍率 1 の、弦からの離れの許し（要素の座標系の長さ）。
const TOL: f64 = 0.5;
/// 見分けられる長さの増えの、道の長さに対する比（2⁻²⁰、f32 の刻みの 8〜16 個分。平たい曲線の 1,728 形で、Chrome がつながない
/// のにつなぐ形が 0 になる値。これより短い増えでは、Chrome がつなぐかは f32 の足し算の丸めしだい）。
const SEEN: f64 = 1.0 / 1_048_576.0;
/// 分け方をたどる 1 歩の手間（弧は conic の点を 3 つ求める。弧の部分 1 つの三角関数もこの内）。
const STEP: u64 = cost::OP_STEP.saturating_mul(16);
/// 曲線 1 つでたどる歩数の上限（弧は部分の分を合わせて）。残りは弦 1 本とみなす（分けて増える長さは、曲線
/// が大きいほど長さに比べて小さい）。
const STEPS: u32 = 128;
/// 曲線 1 つの手間の上限（見積もりに使う）。
pub(crate) const CURVE_MOST: u64 = STEP.saturating_mul((STEPS as u64).saturating_add(HAIR_ARC_PARTS as u64));

/// 道の長さの、倍率 1 の測りと倍率 `scale` の測りの比（拡大なら 1 以下。1/2〜2）。
pub(crate) fn scale_ratio(path: PathRef<'_>, scale: f64, budget: &Budget<'_>) -> Result<f64, Error> {
    if !scale.is_finite() || scale <= 0.0 || scale == 1.0 {
        return Ok(1.0);
    }
    // 粗い方の許しで分け、部分ごとに、細かい方の許しで増える長さを足す
    let (tol, finer) = if scale > 1.0 { (TOL, scale) } else { (TOL / scale, 1.0 / scale) };
    let mut w = Walk { tol, finer, len: 0.0, gain: 0.0, left: 0, budget };
    for seg in path.segments() {
        budget.spend(cost::OP_STEP)?;
        w.left = STEPS;
        match seg {
            PathSeg::Move(_) => {}
            PathSeg::Line(a, b) | PathSeg::Close(a, b) => w.len += dist(a, b),
            PathSeg::Quad(a, b, e) => w.curve(&|t| quad_at(a, b, e, t), None)?,
            PathSeg::Cubic(a, b, c, e) => {
                // 部分 [t, t + h] の制御点の離れは、2 つの 2 階の差を t + h/3・t + 2h/3 で内挿したものの h² 倍
                let (u, v) = (second_diff(a, b, c), second_diff(b, c, e));
                let at = |t: f64| largest(Point::new(u.x + (v.x - u.x) * t, u.y + (v.y - u.y) * t));
                let far = |t: f64, h: f64| h * h * math::max(at(t + h / 3.0), at(t + 2.0 * h / 3.0));
                w.curve(&|t| cubic_at(a, b, c, e, t), Some(&far))?;
            }
            PathSeg::ArcTo(_, arc) => {
                let [m0, m1, m2, m3] = arc.m;
                let parts = arc_parts(arc.dtheta);
                let step = arc.dtheta / parts as f64;
                let (sin_half, cos_half) = (math::sin(step / 2.0), math::cos(step / 2.0));
                for i in 0..parts {
                    budget.spend(STEP)?;
                    let mid = arc.theta1 + step * (i as f64 + 0.5);
                    let (sn, cs) = (math::sin(mid), math::cos(mid));
                    // 部分の conic（重みは `cos(半角)`）の点（弧の中心から）：真ん中の角の向きと、それに直角の向きの成分で求める
                    let at = |t: f64| {
                        let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
                        let d = a + c + b * cos_half;
                        let (u, v) = (((a + c) * cos_half + b) / d, (c - a) * sin_half / d);
                        let (x, y) = (u * cs - v * sn, u * sn + v * cs);
                        Point::new(m0 * x + m1 * y, m2 * x + m3 * y)
                    };
                    w.curve(&at, None)?;
                }
            }
        }
    }
    if w.gain > w.len * SEEN {
        let r = w.len / (w.len + w.gain);
        let r = if scale > 1.0 { r } else { 1.0 / r };
        if r.is_finite() {
            return Ok(math::clamp(r, 0.5, 2.0));
        }
    }
    Ok(1.0)
}

fn dist(a: Point, b: Point) -> f64 {
    math::hypot(b.x - a.x, b.y - a.y)
}

fn second_diff(a: Point, b: Point, c: Point) -> Point {
    Point::new((a.x - b.x) + (c.x - b.x), (a.y - b.y) + (c.y - b.y))
}

fn largest(v: Point) -> f64 {
    math::max(v.x.abs(), v.y.abs())
}

/// 部分 [t, t + h] の弦からの離れ。
type Far<'a> = &'a dyn Fn(f64, f64) -> f64;

struct Walk<'a, 'b> {
    /// 粗い方の、弦からの離れの許し
    tol: f64,
    /// 細かい方の倍率の、粗い方に対する比（1 より大きい）
    finer: f64,
    /// 粗い方の長さの和
    len: f64,
    /// 細かい方で増える長さの和
    gain: f64,
    /// 曲線の残りの歩数
    left: u32,
    budget: &'a Budget<'b>,
}

impl Walk<'_, '_> {
    /// 曲線 `at` を粗い方の許しで分け、弦の長さと、細かい方で増える長さを足す（`far` がなければ、離れは真ん中の点と弦の
    /// 真ん中の差）。半分に分ける木を、部分の番号と数だけで左から順にたどる。
    fn curve(&mut self, at: &dyn Fn(f64) -> Point, far: Option<Far<'_>>) -> Result<(), Error> {
        // 部分 `i` / `n`（`n` は 2 の累乗）
        let (mut i, mut n) = (0u64, 1u64);
        while self.left > 0 {
            self.left = self.left.saturating_sub(1);
            self.budget.spend(STEP)?;
            let h = 1.0 / n as f64;
            let t = i as f64 * h;
            let (p, m, q) = (at(t), at(t + h / 2.0), at(t + h));
            let d = match far {
                Some(f) => f(t, h),
                None => largest(Point::new(m.x - (p.x + q.x) / 2.0, m.y - (p.y + q.y) / 2.0)),
            };
            let within = |d: f64| d as f32 <= self.tol as f32;
            // 許しを超える（NaN も）：半分に分ける
            if !within(d) {
                (i, n) = (i.saturating_mul(2), n.saturating_mul(2));
                continue;
            }
            let chord = dist(p, q);
            self.len += chord;
            // 半分に分けるごとに、離れも弧との長さの差も 1/4 になる：k 回分けて増える長さは、1 回目の増えの 4/3 (1 − 4⁻ᵏ) 倍
            let (mut e, mut rest) = (d * self.finer, 1.0);
            while !within(e) && rest > 1e-9 {
                (e, rest) = (e / 4.0, rest / 4.0);
            }
            if rest < 1.0 {
                self.gain += (dist(p, m) + dist(m, q) - chord) * (4.0 / 3.0) * (1.0 - rest);
            }
            i = i.saturating_add(1);
            while i.is_multiple_of(2) {
                (i, n) = (i / 2, n / 2);
            }
            if n <= 1 {
                return Ok(());
            }
        }
        self.len += dist(at(i as f64 / n as f64), at(1.0));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
