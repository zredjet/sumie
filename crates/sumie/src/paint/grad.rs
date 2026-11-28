//! グラデーションの画素の色（M3 の C3。ADR-114 (1)(2)・ADR-142）。描く座標の画素の中心をグラデーションの座標へ戻して t を
//! 求め、spread で 0〜1 に写し、stop の表を 2 分で引いて乗算しない色で補間する（linearRGB なら linearRGB で補間して sRGB に
//! 戻す）。塗りの不透明度（8 ビット）を掛けた α を先に 8 ビットにし、乗算済みの r・g・b にキャンバスの画素の位置の 8 × 8 の
//! 順序ディザを足して四捨五入し、[0, α] に切り詰める（Chrome の `--disable-gpu` と同じ。単位 A の照らし）。値は画素の位置と
//! 塗りだけで決まる（範囲の描画と同じ）。

use crate::geom::Transform;
use crate::mem::Plain;
use crate::tree::{GRAD_LINEAR, GRAD_RADIAL_EDGE, SPREAD_PAD, SPREAD_REFLECT};

/// 描く項目のグラデーション（計画が節の塗りと描く変形から作る）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shader {
    /// 描く座標（キャンバスの画素の単位）からグラデーションの座標への変形
    pub(crate) inv: Transform,
    /// 線形は x1・y1・x2・y2、放射は cx・cy・r・fx・fy・fr（`tree::PaintRec::geom`）
    pub(crate) geom: [f64; 6],
    /// stop の範囲（[`crate::plan::Plan`] の stop の表の始めと数）
    pub(crate) stops: [u32; 2],
    pub(crate) kind: u8,
    pub(crate) spread: u8,
    pub(crate) linear_rgb: u8,
    pub(crate) pad: [u8; 5],
}

impl Plain for Shader {}

/// 計画の stop（乗算しない sRGB の色と、linearRGB の r・g・b（0〜1））。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanStop {
    pub(crate) offset: f64,
    pub(crate) color: [f64; 4],
    pub(crate) lin: [f64; 3],
}

impl Plain for PlanStop {}

/// 8 × 8 の順序ディザの量（色の 0〜255 の単位。−63/128〜63/128）。x と x ^ y の下 3 ビットを互い違いに並べた 6 ビットの
/// 番号 M から (2M − 63)/128（ADR-114 (1)）。
pub(crate) fn dither(x: i64, y: i64) -> f64 {
    let (a, b) = (x as u64, (x ^ y) as u64);
    let m = ((b & 1) << 5) | ((a & 1) << 4) | ((b & 2) << 2) | ((a & 2) << 1) | ((b & 4) >> 1) | ((a & 4) >> 2);
    ((m as f64) * 2.0 - 63.0) / 128.0
}

/// 2 つの円（焦点の円 `f`・`fr` から終わりの円 `c`・`r`）の点 `p` の t（半径が負でない解の大きい方。なければ None）。
fn conical(p: (f64, f64), f: (f64, f64), fr: f64, c: (f64, f64), r: f64) -> Option<f64> {
    let (cdx, cdy) = (c.0 - f.0, c.1 - f.1);
    let (pdx, pdy) = (p.0 - f.0, p.1 - f.1);
    let dr = r - fr;
    let a = cdx * cdx + cdy * cdy - dr * dr;
    let b = pdx * cdx + pdy * cdy + fr * dr;
    let cc = pdx * pdx + pdy * pdy - fr * fr;
    let ok = |t: f64| fr + t * dr >= 0.0;
    if a.abs() < 1e-12 {
        if b.abs() < 1e-12 {
            return None;
        }
        let t = cc / (2.0 * b);
        return ok(t).then_some(t);
    }
    let disc = b * b - a * cc;
    if disc < 0.0 {
        return None;
    }
    let s = disc.sqrt();
    let (t1, t2) = ((b + s) / a, (b - s) / a);
    let (hi, lo) = if t1 > t2 { (t1, t2) } else { (t2, t1) };
    if ok(hi) {
        Some(hi)
    } else if ok(lo) {
        Some(lo)
    } else {
        None
    }
}

/// spread で t を 0〜1 に写す。
fn spread(t: f64, s: u8) -> f64 {
    if s == SPREAD_PAD {
        crate::math::clamp(t, 0.0, 1.0)
    } else if s == SPREAD_REFLECT {
        let u = t - 2.0 * (t / 2.0).floor();
        if u > 1.0 { 2.0 - u } else { u }
    } else {
        t - t.floor()
    }
}

/// 画素 (`x`, `y`)（キャンバスの位置）の乗算済みの色（塗らない所は None）。`alpha8` は塗りの不透明度（8 ビット）。
pub(crate) fn shade(sh: &Shader, stops: &[PlanStop], alpha8: u8, x: i64, y: i64) -> Option<[u8; 4]> {
    let p = sh.inv.apply(crate::geom::Point::new(x as f64 + 0.5, y as f64 + 0.5));
    let g = sh.geom;
    let t = if sh.kind == GRAD_LINEAR {
        let (dx, dy) = (g[2] - g[0], g[3] - g[1]);
        ((p.x - g[0]) * dx + (p.y - g[1]) * dy) / (dx * dx + dy * dy)
    } else if sh.kind == GRAD_RADIAL_EDGE {
        let (dx, dy) = (p.x - g[0], p.y - g[1]);
        if (dx * dx + dy * dy).sqrt() < g[2] { 0.0 } else { 1.0 }
    } else {
        conical((p.x, p.y), (g[3], g[4]), g[5], (g[0], g[1]), g[2])?
    };
    if !t.is_finite() {
        return None;
    }
    let t = spread(t, sh.spread);
    let range = (sh.stops[0] as usize)..(sh.stops[0] as usize).saturating_add(sh.stops[1] as usize);
    let st = stops.get(range)?;
    let (first, last) = (st.first()?, st.last()?);
    let linear = sh.linear_rgb != 0;
    let pick = |s: &PlanStop| if linear { [s.lin[0], s.lin[1], s.lin[2], s.color[3]] } else { s.color };
    let c = if t <= first.offset {
        pick(first)
    } else {
        // t より大きい最初の stop（2 分の探索）
        let (mut lo, mut hi) = (0usize, st.len());
        while lo < hi {
            let mid = lo.saturating_add(hi.saturating_sub(lo) / 2);
            if st.get(mid).is_some_and(|s| s.offset > t) {
                hi = mid;
            } else {
                lo = mid.saturating_add(1);
            }
        }
        match (lo.checked_sub(1).and_then(|k| st.get(k)), st.get(lo)) {
            (Some(a), Some(b)) => {
                let f = (t - a.offset) / (b.offset - a.offset);
                let (ca, cb) = (pick(a), pick(b));
                let mut out = [0.0f64; 4];
                for ((o, u), v) in out.iter_mut().zip(ca).zip(cb) {
                    *o = u + (v - u) * f;
                }
                out
            }
            _ => pick(last),
        }
    };
    let rgb = if linear {
        let s = |v: f64| crate::tree::paint::to_srgb(v);
        [s(c[0]), s(c[1]), s(c[2])]
    } else {
        [c[0], c[1], c[2]]
    };
    let a = c[3] * f64::from(alpha8) / 255.0;
    let a8 = crate::math::clamp((a * 255.0).round(), 0.0, 255.0);
    let d = dither(x, y);
    let q = |v: f64| crate::math::clamp((v * a + d).round(), 0.0, a8) as u8;
    Some([q(rgb[0]), q(rgb[1]), q(rgb[2]), a8 as u8])
}

#[cfg(test)]
mod tests;
