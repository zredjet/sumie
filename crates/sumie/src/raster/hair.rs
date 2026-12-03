//! 細い線（描く座標系の太さが 1 画素以下の反エイリアスの線）の画素（ADR-183。Chrome（Skia の CPU の描き方）の描いた
//! ものを照らして決めた。Skia のコードは読んでいない）。
//!
//! - 区間は描く座標系の 1/64 画素の整数（床）で持つ。決まった箱（±2²² 画素）で切ってから直す
//! - 主軸は `|dx| > |dy|` なら x、ほかは y（45° は y）。主軸の列（y が主軸なら行）ごとに、列の中心での線の副軸の座標 `y`
//!   を 16.16 の固定小数で求め（ADR-185：傾き `s = (dn · 2¹⁶) / dm` は 0 へ切り捨て、最初の列 `c₀ = ⌊m0 / 64⌋` は
//!   `(n0 · 2¹⁰) + ⌊(s · off + 32) / 64⌋`（`off = 64c₀ + 32 − m0`）、列 `c` は `y(c₀) + (c − c₀) · s`）、
//!   `v = ⌊y / 256⌋ − 128`（1/256 画素）の `r = ⌊v / 256⌋` の画素に `255 − a`、`r + 1` の画素に `a`（`a = v − 256r`）を
//!   置く。区間の端の列は、区間がその列にかかる長さ（1/64 画素）の 4 倍を 256 分の倍として掛ける（切り捨て）。長さが 0 の
//!   区間は何も置かない（Chrome の画素と、傾きの切り捨てと最初の列の丸めまで同じ）
//! - 位置は区間の両端から整数の閉じた式で求めるので、どの列から・どの範囲から描いても同じ値（ADR-30）
//! - 描く段は区間ごと・画素ごとに、この α で塗りを重ねる（単色は Chrome の細い線の合成の式 `paint::blend_span_hair`、
//!   グラデーションは src-over。ADR-185 (4)。重なる区間は 2 度塗る。区間の継ぎ目の列は両側の
//!   端の端数で 2 度塗るので Chrome と同じに薄くなる）
//! - 範囲を描くとき、区間ごとに回る主軸の列は、範囲の主軸の幅と、副軸の画素が範囲の行（列）にかかる列だけ（両端から閉じた
//!   式で求める）。見積もりは同じ口（[`hair_steps`]）で数える

use super::{Edge, PixelBox};
use crate::budget::Budget;
use crate::error::Error;
use crate::geom::Point;
use crate::geom::flatten::BOX;

/// 1 画素の 1/64 の単位。
pub(crate) const HAIR_ONE: i64 = 64;
/// 決まった箱の 1/64 画素の値（2²⁸）。
const HAIR_BOX: f64 = BOX * HAIR_ONE as f64;

/// 描く座標系の座標を 1/64 画素の整数に（床。箱で切ったあとなので ±2²⁸ に収まる）。
fn hair_fixed(v: f64) -> i32 {
    let f = (v * HAIR_ONE as f64).floor();
    let c = if f < -HAIR_BOX {
        -HAIR_BOX
    } else if f > HAIR_BOX {
        HAIR_BOX
    } else if f.is_nan() {
        0.0
    } else {
        f
    };
    c as i32
}

/// 描く座標系の区間 a → b を、決まった箱で切った細い線の区間（y0 ≤ y1 にそろえる。y が同じなら x0 ≤ x1）。有限でない点・
/// 箱にかからない区間・長さが 0 になる区間は None。区間の向きは描き方を変えない（列の中心の位置は両端から対称な式で求める）。
pub(crate) fn hair_edge(a: Point, b: Point) -> Option<Edge> {
    if !a.finite() || !b.finite() {
        return None;
    }
    let (p, q) = super::clip_y(a, b, -BOX, BOX)?;
    let (p, q) = super::clip_x(p, q, -BOX, BOX)?;
    let (x0, y0, x1, y1) = (hair_fixed(p.x), hair_fixed(p.y), hair_fixed(q.x), hair_fixed(q.y));
    if x0 == x1 && y0 == y1 {
        return None;
    }
    Some(if (y0, x0) <= (y1, x1) {
        Edge { x0, y0, x1, y1, dir: 0 }
    } else {
        Edge { x0: x1, y0: y1, x1: x0, y1: y0, dir: 0 }
    })
}

/// 区間の画素の外接矩形（端の列と、副軸の 2 画素が届く 1 画素の余白を含む）。
pub(crate) fn hair_box(e: &Edge) -> PixelBox {
    let floor = |v: i32| super::floor_div(i64::from(v), HAIR_ONE);
    PixelBox {
        x0: floor(e.x0.min(e.x1)).saturating_sub(1),
        y0: floor(e.y0).saturating_sub(1),
        x1: floor(e.x0.max(e.x1)).saturating_add(2),
        y1: floor(e.y1).saturating_add(2),
    }
}

/// 細い線の項目の画素の外接矩形（区間ごとの [`hair_box`] の和）と、区間の高さ（1/64 画素）の最大（範囲にかかりうる区間を
/// 2 分の探索で選ぶ。[`crate::plan::region_edges_of`]）。区間ごとに `cost::OP_STEP` を払う。
pub(crate) fn hair_edges_box(edges: &[Edge], budget: &Budget<'_>) -> Result<(PixelBox, u32), Error> {
    let mut b: Option<PixelBox> = None;
    let mut dy = 0i64;
    for e in edges {
        budget.spend(crate::cost::OP_STEP)?;
        let h = hair_box(e);
        b = Some(match b {
            Some(u) => PixelBox { x0: u.x0.min(h.x0), y0: u.y0.min(h.y0), x1: u.x1.max(h.x1), y1: u.y1.max(h.y1) },
            None => h,
        });
        dy = dy.max(i64::from(e.y1).saturating_sub(i64::from(e.y0)));
    }
    Ok((b.unwrap_or(PixelBox { x0: 0, y0: 0, x1: 0, y1: 0 }), u32::try_from(dy).unwrap_or(u32::MAX)))
}

/// 区間の主軸の向きと両端（主軸の始めが小さい向き。1/64 画素）。主軸が x なら `(true, [x0, y0, x1, y1])`、y なら
/// `(false, [y0, x0, y1, x1])`（主軸・副軸の順）。
fn oriented(e: &Edge) -> (bool, [i64; 4]) {
    let (x0, y0, x1, y1) = (i64::from(e.x0), i64::from(e.y0), i64::from(e.x1), i64::from(e.y1));
    let (dx, dy) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if dx.unsigned_abs() > dy.unsigned_abs() {
        if x0 <= x1 { (true, [x0, y0, x1, y1]) } else { (true, [x1, y1, x0, y0]) }
    } else if y0 <= y1 {
        (false, [y0, x0, y1, x1])
    } else {
        (false, [y1, x1, y0, x0])
    }
}

/// 細い線の区間の列の位置の式（ADR-185）。主軸の列 `c` の中心の副軸の座標（16.16 の固定小数）は `base + c · slope`。
#[derive(Debug, Clone, Copy)]
struct HairLine {
    major_x: bool,
    /// 主軸の両端（1/64 画素。`m0 < m1`）
    m0: i64,
    m1: i64,
    /// 傾き（16.16。0 へ切り捨て。|slope| ≤ 2¹⁶）と、列 0 に延ばした位置（16.16）
    slope: i64,
    base: i64,
}

impl HairLine {
    /// 区間の式（主軸の長さが 0 なら None）。最初の列 `c₀ = ⌊m0 / 64⌋` の中心の位置を
    /// `(n0 · 2¹⁰) + ⌊(slope · off + 32) / 64⌋`（`off = 64c₀ + 32 − m0`）にし、そこから列ごとに `slope` を足す。
    fn of(e: &Edge) -> Option<HairLine> {
        let (major_x, [m0, n0, m1, n1]) = oriented(e);
        let dm = m1.saturating_sub(m0);
        if dm <= 0 {
            return None;
        }
        // |dn| ≤ dm ≤ 2²⁹、2¹⁶ 倍しても i64 に収まる
        let slope = n1.saturating_sub(n0).saturating_mul(1 << 16).checked_div(dm).unwrap_or(0);
        let c0 = super::floor_div(m0, HAIR_ONE);
        let off = c0.saturating_mul(HAIR_ONE).saturating_add(HAIR_ONE / 2).saturating_sub(m0);
        let first = n0.saturating_mul(1 << 10).saturating_add(slope.saturating_mul(off).saturating_add(32) >> 6);
        let base = first.saturating_sub(c0.saturating_mul(slope));
        Some(HairLine { major_x, m0, m1, slope, base })
    }

    /// 列 `c` の中心の副軸の位置 − 1/2（1/256 画素）。
    fn v(&self, c: i64) -> i64 {
        (self.base.saturating_add(c.saturating_mul(self.slope)) >> 8).saturating_sub(128)
    }
}

/// 床の割り算（i128。`d > 0`）。
fn floor_div128(n: i128, d: i128) -> i128 {
    n.checked_div_euclid(d).unwrap_or(0)
}

/// 天井の割り算（i128。`d > 0`）。
fn ceil_div128(n: i128, d: i128) -> i128 {
    floor_div128(n.saturating_add(d.saturating_sub(1)), d)
}

/// 区間の範囲 `b` の中で回る主軸の列（行）の範囲 `[lo, hi)` と主軸の向き。範囲の主軸の幅と区間の列の共通部分のうち、
/// 副軸の 2 画素のどちらかが範囲の副軸の幅にかかる列だけ（列の中心の副軸の位置は単調なので、閉じた式で端を求める）。
fn hair_range(e: &Edge, b: &PixelBox) -> (bool, i64, i64) {
    let Some(l) = HairLine::of(e) else { return (oriented(e).0, 0, 0) };
    let major_x = l.major_x;
    let (bm0, bm1, bn0, bn1) = if major_x { (b.x0, b.x1, b.y0, b.y1) } else { (b.y0, b.y1, b.x0, b.x1) };
    if b.is_empty() {
        return (major_x, 0, 0);
    }
    let lo = super::floor_div(l.m0, HAIR_ONE).max(bm0);
    let hi = super::floor_div(l.m1.saturating_add(HAIR_ONE - 1), HAIR_ONE).min(bm1);
    if hi <= lo {
        return (major_x, 0, 0);
    }
    // 列 c の v（1/256 画素）は ⌊N(c) / 256⌋ − 128、N(c) = A + B·c（A = base、B = slope。16.16）。
    // 副軸の画素 ⌊v / 256⌋ と次の画素のどちらかが [bn0, bn1) にかかる ⟺ v ∈ [256·(bn0 − 1), 256·bn1)
    // ⟺ N ∈ [(256·(bn0 − 1) + 128)·256, (256·bn1 + 128)·256)
    let a = i128::from(l.base);
    let bb = i128::from(l.slope);
    let lo_n = i128::from(bn0.saturating_sub(1)).saturating_mul(256).saturating_add(128).saturating_mul(256);
    let hi_n = i128::from(bn1).saturating_mul(256).saturating_add(128).saturating_mul(256);
    let (c_lo, c_hi) = if bb == 0 {
        if a >= lo_n && a < hi_n { (i128::from(lo), i128::from(hi)) } else { (0, 0) }
    } else if bb > 0 {
        // A + B·c ≥ lo_n ⟺ c ≥ ⌈(lo_n − A) / B⌉、A + B·c < hi_n ⟺ c < ⌈(hi_n − A) / B⌉
        (ceil_div128(lo_n.saturating_sub(a), bb), ceil_div128(hi_n.saturating_sub(a), bb))
    } else {
        // B < 0：A + B·c < hi_n ⟺ c > (A − hi_n) / |B| ⟺ c ≥ ⌊(A − hi_n) / |B|⌋ + 1、A + B·c ≥ lo_n ⟺ c ≤ ⌊(A − lo_n) / |B|⌋
        let nb = bb.saturating_neg();
        (
            floor_div128(a.saturating_sub(hi_n), nb).saturating_add(1),
            floor_div128(a.saturating_sub(lo_n), nb).saturating_add(1),
        )
    };
    let clamp = |v: i128| i64::try_from(v.max(i128::from(lo)).min(i128::from(hi))).unwrap_or(lo);
    let (s, t) = (clamp(c_lo), clamp(c_hi));
    if t <= s { (major_x, 0, 0) } else { (major_x, s, t) }
}

/// 区間が範囲 `b` の中で回る主軸の列の数（描く段の手間と見積もりが同じに数える）。
pub(crate) fn hair_steps(e: &Edge, b: &PixelBox) -> u64 {
    let (_, lo, hi) = hair_range(e, b);
    u64::try_from(hi.saturating_sub(lo)).unwrap_or(0)
}

/// 列 1 つの手間（位置の床の割り算と 2 画素の切り出し。塗りは呼び手が画素ごとに払う）。
pub(crate) const HAIR_STEP: u64 = 8;
/// 区間 1 つの決まった手間（向きと回る範囲を求める）。
pub(crate) const HAIR_SEGMENT: u64 = 64;

/// 区間 `e` の、範囲 `b` の中の画素を `put(x, y, α)` に渡す（α は 1〜255。主軸の列の順に、副軸の小さい画素が先）。列の
/// 手間を塊ごとに前払いする（[`HAIR_SEGMENT`] は呼び手が払う）。
pub(crate) fn hair_segment(
    e: &Edge,
    b: &PixelBox,
    budget: &Budget<'_>,
    put: &mut dyn FnMut(i64, i64, u8) -> Result<(), Error>,
) -> Result<(), Error> {
    let (major_x, lo, hi) = hair_range(e, b);
    if hi <= lo {
        return Ok(());
    }
    let Some(l) = HairLine::of(e) else { return Ok(()) };
    let (m0, m1) = (l.m0, l.m1);
    let (bn0, bn1) = if major_x { (b.y0, b.y1) } else { (b.x0, b.x1) };
    let step = i64::try_from(crate::budget::chunk_len(HAIR_STEP)).unwrap_or(1).max(1);
    let mut c = lo;
    while c < hi {
        let end = c.saturating_add(step).min(hi);
        budget.spend(u64::try_from(end.saturating_sub(c)).unwrap_or(0).saturating_mul(HAIR_STEP))?;
        while c < end {
            let start = c.saturating_mul(HAIR_ONE);
            // 区間がこの列にかかる長さ（1/64 画素）の 4 倍（0〜256）
            let cover = m1.min(start.saturating_add(HAIR_ONE)).saturating_sub(m0.max(start)).saturating_mul(4);
            if cover > 0 {
                // 列の中心での副軸の位置 − 1/2（1/256 画素の床）
                let v = l.v(c);
                let r = super::floor_div(v, 256);
                let a = v.saturating_sub(r.saturating_mul(256));
                let near = 255i64.saturating_sub(a).saturating_mul(cover) >> 8;
                let far = a.saturating_mul(cover) >> 8;
                for (k, alpha) in [(r, near), (r.saturating_add(1), far)] {
                    if alpha > 0 && k >= bn0 && k < bn1 {
                        let a8 = u8::try_from(alpha).unwrap_or(u8::MAX);
                        if major_x { put(c, k, a8)? } else { put(k, c, a8)? }
                    }
                }
            }
            c = c.saturating_add(1);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
