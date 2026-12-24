//! 細い線の区間（ADR-183〜ADR-189）。描く座標系の太さが 1 画素以下の反エイリアスの線は、区間を描く
//! 座標系の曲線（線・2 次・3 次・弧の部分の conic）にし、Chrome（Skia の細い線）と同じ数に分けて、弦を 1 本ずつ描く。式は
//! Skia のコードでなく Chrome の画素から求めた。
//!
//! - 点は、点と変形の成分を f32 にして f32 で描く座標系に写す（[`hair_map`]。f64 で写した |座標| が [`HAIR_F32`] を超えるものは
//!   f64 で写して丸めない。f32 で写した点が f64 で写した点から [`HAIR_MAP_DEV`] を超えてずれるものは f64 で写して f32 に
//!   丸める：ADR-188 (1)。determinism.md §2.6 の f32 の注釈）
//! - 3 次曲線は、素直でなければ（制御点が両端を結ぶ向きで両端の外へ出る。f32 の内積で決める）、分ける数を決める前に曲がりの
//!   極（`B'(t)·B''(t)` の (0, 1) の根。3 つまで）で割る（[`hair_split`]。割った点は f32 に丸める。ADR-185 (1)）
//! - 2 次曲線：始めと終わりの中点と制御点の差の、軸ごとの天井 `ix`・`iy` の安い距離 `d = 大 ＋ 小 / 2`（整数）から、段
//!   `ℓ = ⌈d の 2 進の桁の数 / 2⌉`（5 まで）。`2^ℓ` に分ける
//! - 3 次曲線：`P1 − (2P0 + P3)/3` と `P2 − (P0 + 2P3)/3` の成分の絶対値の最大 `δ` が `4^ℓ / 8` 未満になる最小の段 `ℓ`
//!   （11 まで）。`2^ℓ` に分ける
//! - 弧：`⌈|Δθ| ÷ 120°⌉` 個（4 まで）の等しい角の部分の conic（両端は弧の上の点、制御点は両端の接線の交わる点、重みは
//!   `cos(半角)`）にする。conic は、2 次曲線への近似の誤差 `|w − 1| / (4(1 + w)) × |P0 − 2P1 + P2|` が 0.25 以下になるまで
//!   4 で割る回数 `p`（5 まで）だけ半分に割り（割った点と重みも f32 に丸める）、割った conic ごとに制御点をそのまま 2 次
//!   曲線として、上の 2 次曲線と同じに分ける（点は 2 次曲線の上で、弧の上でない）
//! - 点は t を均等に分けた位置を f32 の係数の式（2 次は `(A t + B) t + C`、3 次は `((A t + B) t + C) t + D`）で求める
//!   （Chrome の Skia は座標を f32 で持ち、点を同じ形の式で求める。1/64 画素の境にちょうど乗る点の床が Chrome と同じに
//!   なる）
//! - 端（ADR-184・ADR-185 (2)）：開いた部分パスは最初の区間の始めと最後の区間の終わりを、閉じた部分パスは長さ 0 の最初の
//!   描く区間の始めと長さ 0 の最後の描く区間の終わり（描く区間のない `M p Z` は閉じの区間の両端）を、平坦化の前に延ばす
//!   （[`hair_caps`]・[`HairEnds`]）。区間の点のうち端の点と違う最初の点から端の点への向き（違う点がなければ、始めは +x、
//!   終わりは −x）に、端の点と、それと同じ続く制御点を動かす

use super::flatten::outside_one_side;
use super::stroke::direction;
use super::{ArcSeg, PathSeg, Point, Segments, Transform, cubic_at, quad_at};
use crate::budget::{Budget, chunk_len};
use crate::cost;
use crate::error::Error;
use crate::math;

/// 細い線の 2 次曲線の段の上限（`2^5 = 32` に分ける）。
pub(crate) const HAIR_QUAD_LEVEL: u32 = 5;
/// 細い線の 3 次曲線の段の上限（`2^11 = 2048` に分ける）。
pub(crate) const HAIR_CUBIC_LEVEL: u32 = 11;
/// 細い線の弧の部分の conic を半分に割る回数の上限（32 個の conic）。
pub(crate) const HAIR_CONIC_LEVEL: u32 = 5;
/// 細い線の弧を分ける部分の数の上限（|Δθ| ≤ 2π なら 3。丸めの分を 1 つ足す）。
pub(crate) const HAIR_ARC_PARTS: usize = 4;
/// conic を 2 次曲線で近似する誤差の許し（画素）。
const HAIR_CONIC_TOL: f64 = 0.25;
/// 細い線の弧の 1 つの部分の角の上限（120°）。
const HAIR_ARC_PART: f64 = 2.0 * core::f64::consts::FRAC_PI_3;
/// 弧の部分 1 つの conic を求める手間（三角関数を 7 回ほど）。
pub(crate) const HAIR_ARC_PART_WORK: u64 = 256;
/// conic を半分に割る木の節 1 つの手間（割るか、葉の 2 次曲線の段を求める）。
pub(crate) const HAIR_CONIC_NODE: u64 = 32;
/// conic を割る木の明示の積み上げの深さ（段の上限 ＋ 1 の 6 を超える）。
const CONIC_STACK: usize = 8;
/// 素直でない 3 次曲線を分ける t の数の上限（`B'(t)·B''(t)` は t の 3 次の式で、(0, 1) の根は 3 つまで。分けた曲線は 4 つ
/// までで、[`HairCurves`] に収まる）。
const HAIR_CUBIC_SPLITS: usize = 3;
/// 3 次曲線の根を挟む区間ごとの二分法の回数（f64 の t の桁を尽くす）。
const HAIR_BISECT: u32 = 64;
/// 3 次曲線が素直かを見て、素直でなければ分ける t を求めて分ける手間（3 つの区間の二分法で式を 200 回ほど）。
pub(crate) const HAIR_CUBIC_SPLIT_WORK: u64 = 1024;

/// 細い線の点を f32 で求める座標の大きさの上限（描く座標系の画素。2¹³）。これ以下の制御点の点の f32 の誤差は、1 つの点で
/// 0.2 画素・1 本の弦の長さで [`hair_curve_slack`] 以下（見積もりの見る箱の余白 2.5 画素と画素の届く 1.5 画素の差の内）。
pub(crate) const HAIR_F32: f64 = 8192.0;

/// [`hair_map`] が f32 の写しを使う、f64 の写しからのずれの上限（成分ごとに 1/4 画素）。倍率 1 なら座標がおよそ 2²¹
/// （約 210 万）までの点は必ず、それより大きな座標（viewBox の原点の大きな地図など）でも f32 の丸めがこの内の点は
/// Chrome と同じに写り、項が大きく打ち消し合う変形は f32 の途中の丸めがこれを超えるので f64 で写す。f64 の点で測る見積もりの外接（[`crate::plan`] の外接矩形と、タイルを
/// 選ぶ余白のうち丸めの分 0.4）の内（ADR-187 (1) を改める ADR-188 (1)）。
pub(crate) const HAIR_MAP_DEV: f64 = 0.25;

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

/// 細い線の座標を f32 に丸める（Chrome の Skia は座標を f32 で持つ。|v| が [`HAIR_F32`] を超えれば丸めない。f32 にするので
/// f64 の値と違いうるのは承知のうえ：determinism.md §2.6。ADR-183）。
pub(crate) fn hair_round(v: f64) -> f64 {
    if v.abs() <= HAIR_F32 { f64::from(v as f32) } else { v }
}

/// [`hair_round`] を点の両方の成分に。
pub(crate) fn hair_point(p: Point) -> Point {
    Point::new(hair_round(p.x), hair_round(p.y))
}

/// 細い線のユーザー単位の点 `p` を描く座標系に写す（ADR-186 (2)）。Chrome の Skia と同じく、点と変形の成分を f32 にし、
/// `(a x + c y) + e`・`(b x + d y) + f` を f32 で求める（f32 にするので f64 の値と違いうるのは承知のうえ：determinism.md
/// §2.6）。f64 で写した点の |座標| が [`HAIR_F32`] を超えるか、f32 の値が有限でないか、f64 の値から成分のどちらかが
/// [`HAIR_MAP_DEV`] を超えてずれれば、f64 で写して [`hair_point`] で丸める（項が大きく打ち消し合う変形では f32 の途中の
/// 丸めが点を大きくずらし、f64 で測る見積もりの外接を外れる。ADR-188 (1)）。
pub(crate) fn hair_map(t: &Transform, p: Point) -> Point {
    let q = t.apply(p);
    if !(q.x.abs() <= HAIR_F32 && q.y.abs() <= HAIR_F32) {
        return hair_point(q);
    }
    let k = |v: f64| v as f32;
    let (x, y) = (k(p.x), k(p.y));
    let fx = f64::from((k(t.a) * x + k(t.c) * y) + k(t.e));
    let fy = f64::from((k(t.b) * x + k(t.d) * y) + k(t.f));
    // 有限でない値は比べで偽になる
    if (fx - q.x).abs() <= HAIR_MAP_DEV && (fy - q.y).abs() <= HAIR_MAP_DEV {
        Point::new(fx, fy)
    } else {
        hair_point(q)
    }
}

/// 制御点がどれも [`HAIR_F32`] の内か（f32 の係数の式で求める条件）。
fn in_box(pts: &[Point]) -> bool {
    pts.iter().all(|p| p.x.abs() <= HAIR_F32 && p.y.abs() <= HAIR_F32)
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
fn hair_quad_level(p0: Point, p1: Point, p2: Point) -> u32 {
    hair_quad_level_of((p0.x + p2.x) / 2.0 - p1.x, (p0.y + p2.y) / 2.0 - p1.y)
}

/// 細い線の 3 次曲線（描く座標系）の段。
fn hair_cubic_level(p0: Point, p1: Point, p2: Point, p3: Point) -> u32 {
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

/// conic（描く座標系の制御点 `p`、重み `w`）を半分に割る回数（2 次曲線への近似の誤差の見積もりが 0.25 以下になるまで 4 で
/// 割る回数。5 まで。NaN は 5）。
fn hair_conic_level(p: &[Point; 3], w: f64) -> u32 {
    let [p0, p1, p2] = *p;
    let k = (w - 1.0) / (4.0 * (1.0 + w));
    let mut err = math::hypot(k * (p0.x - 2.0 * p1.x + p2.x), k * (p0.y - 2.0 * p1.y + p2.y));
    let mut level = 0u32;
    while level < HAIR_CONIC_LEVEL && (err > HAIR_CONIC_TOL || err.is_nan()) {
        err *= 0.25;
        level = level.saturating_add(1);
    }
    level
}

/// 細い線の区間の曲線（描く座標系。[`hair_point`] で丸めた点）。弧は部分ごとの conic（重みつき）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HairCurve {
    Line([Point; 2]),
    Quad([Point; 3]),
    Cubic([Point; 4]),
    Conic([Point; 3], f64),
}

impl HairCurve {
    /// 制御点（始めと終わりの点を含む）。
    pub(crate) fn pts(&self) -> &[Point] {
        match self {
            HairCurve::Line(p) => p,
            HairCurve::Quad(p) | HairCurve::Conic(p, _) => p,
            HairCurve::Cubic(p) => p,
        }
    }

    fn pts_mut(&mut self) -> &mut [Point] {
        match self {
            HairCurve::Line(p) => p,
            HairCurve::Quad(p) | HairCurve::Conic(p, _) => p,
            HairCurve::Cubic(p) => p,
        }
    }

    /// 始めの点。
    pub(crate) fn start_pt(&self) -> Point {
        self.pts().first().copied().unwrap_or(Point::new(0.0, 0.0))
    }

    /// 終わりの点。
    pub(crate) fn end_pt(&self) -> Point {
        self.pts().last().copied().unwrap_or(Point::new(0.0, 0.0))
    }
}

/// 1 つの区間の曲線の並び（弧は [`HAIR_ARC_PARTS`] 個までの conic。ほかは 1 つ、`Move` は空）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct HairCurves {
    items: [HairCurve; HAIR_ARC_PARTS],
    n: usize,
}

impl HairCurves {
    const EMPTY: HairCurves = HairCurves { items: [HairCurve::Line([Point::new(0.0, 0.0); 2]); HAIR_ARC_PARTS], n: 0 };

    fn push(&mut self, c: HairCurve) {
        if let Some(s) = self.items.get_mut(self.n) {
            *s = c;
            self.n = self.n.saturating_add(1);
        }
    }

    pub(crate) fn as_slice(&self) -> &[HairCurve] {
        self.items.get(..self.n).unwrap_or(&[])
    }

    /// 区間の端を延ばす（`start` は最初の曲線の始め、`end` は最後の曲線の終わり。[`hair_caps`]）。
    pub(crate) fn cap(&mut self, ext: f64, start: bool, end: bool) {
        let n = self.n;
        let Some(items) = self.items.get_mut(..n) else { return };
        if n == 1 {
            if let Some(c) = items.first_mut() {
                hair_caps(c, ext, start, end);
            }
            return;
        }
        if start && let Some(c) = items.first_mut() {
            hair_caps(c, ext, true, false);
        }
        if end && let Some(c) = items.last_mut() {
            hair_caps(c, ext, false, true);
        }
    }
}

/// ユーザー単位の区間を、描く座標系の曲線にする（変形 `t`。`Move` は空、`Close` は今の点から始めの点への線）。弧は
/// 部分ごとに [`HAIR_ARC_PART_WORK`] を払う。
pub(crate) fn hair_curves(seg: &PathSeg, t: &Transform, budget: &Budget<'_>) -> Result<HairCurves, Error> {
    let dev = |p: Point| hair_map(t, p);
    let mut out = HairCurves::EMPTY;
    match *seg {
        PathSeg::Move(_) => {}
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => out.push(HairCurve::Line([dev(a), dev(b)])),
        PathSeg::Quad(a, b, c) => out.push(HairCurve::Quad([dev(a), dev(b), dev(c)])),
        PathSeg::Cubic(a, b, c, d) => out.push(HairCurve::Cubic([dev(a), dev(b), dev(c), dev(d)])),
        PathSeg::ArcTo(from, a) => arc_conics(from, &a, t, budget, &mut out)?,
    }
    Ok(out)
}

/// 細い線の弧を分ける部分の数（`⌈|Δθ| ÷ 120°⌉` を 1〜[`HAIR_ARC_PARTS`] に）。
pub(super) fn arc_parts(dtheta: f64) -> usize {
    match ceil_count(dtheta.abs() / HAIR_ARC_PART) {
        0 => 1,
        k => usize::try_from(k).unwrap_or(HAIR_ARC_PARTS).min(HAIR_ARC_PARTS),
    }
}

/// 弧（ユーザー単位の始めの点 `from` と弧 `a`）を部分ごとの conic にして `out` に足す。部分の両端は弧の上の点（始めの点と
/// 終わりの点は書いたとおり）、制御点は弦の中点から弧の中の点へ `(1 + cos h) / cos h` 倍（両端の接線の交わる点。affine の
/// 写しで変わらない比なので、ユーザー単位で求めてから写して丸める）、重みは `cos h`（h は部分の半角）。
fn arc_conics(from: Point, a: &ArcSeg, t: &Transform, budget: &Budget<'_>, out: &mut HairCurves) -> Result<(), Error> {
    let parts = arc_parts(a.dtheta);
    let part = a.dtheta / parts as f64;
    let h = part / 2.0;
    let ch = math::cos(h);
    let k = (1.0 + ch) / ch;
    let k = if k.is_finite() { k } else { 1.0 };
    let w = hair_round(ch);
    let dev = |p: Point| hair_map(t, p);
    let mut p0 = from;
    for j in 0..parts {
        budget.spend(HAIR_ARC_PART_WORK)?;
        let next = j.saturating_add(1);
        let p2 = if next == parts { a.end } else { a.at_offset(from, part * next as f64) };
        let m = a.at_offset(from, part * j as f64 + h);
        let c = Point::new((p0.x + p2.x) / 2.0, (p0.y + p2.y) / 2.0);
        let p1 = Point::new(c.x + (m.x - c.x) * k, c.y + (m.y - c.y) * k);
        out.push(HairCurve::Conic([dev(p0), dev(p1), dev(p2)], w));
        p0 = p2;
    }
    Ok(())
}

/// 細い線の曲線の端を `ext`（描く座標系の画素）だけ延ばす（ADR-184）。`start` なら、点のうち始めの点と違う最初の点から
/// 始めの点への向き（なければ +x）に、始めの点と、それと同じ続く点（終わりの点を除く）を動かす。`end` なら、終わりの点と
/// 違う最後の点から終わりの点への向き（なければ −x）に、終わりの点と、それと同じ前の点（始めの点と、始めの端で動かした
/// 点を除く）を動かす。向きと同じ点は動かす前の点で決める。動かした点は f32 に丸める。
pub(crate) fn hair_caps(c: &mut HairCurve, ext: f64, start: bool, end: bool) {
    let orig = *c;
    let o = orig.pts();
    let mut moved = 0usize;
    if start && let Some(&p0) = o.first() {
        let d = o.iter().skip(1).find(|&&q| q != p0).and_then(|&q| direction(q, p0)).unwrap_or(Point::new(1.0, 0.0));
        let np = hair_point(Point::new(p0.x + d.x * ext, p0.y + d.y * ext));
        let pts = c.pts_mut();
        let n = pts.len().saturating_sub(1);
        for p in pts.iter_mut().take(n) {
            if *p != p0 {
                break;
            }
            *p = np;
            moved = moved.saturating_add(1);
        }
    }
    if end && let Some(&pn) = o.last() {
        let d =
            o.iter().rev().skip(1).find(|&&q| q != pn).and_then(|&q| direction(q, pn)).unwrap_or(Point::new(-1.0, 0.0));
        let np = hair_point(Point::new(pn.x + d.x * ext, pn.y + d.y * ext));
        let pts = c.pts_mut();
        let stop = moved.max(1);
        for (i, p) in pts.iter_mut().enumerate().skip(stop).rev() {
            if o.get(i) != Some(&pn) {
                break;
            }
            *p = np;
        }
    }
}

/// conic を割る木の節（制御点・重み・深さ）。
#[derive(Debug, Clone, Copy)]
struct ConicNode {
    p: [Point; 3],
    w: f64,
    depth: u32,
}

/// conic を半分に割る（割った点と重みは f32 に丸める）。
fn chop(n: &ConicNode) -> (ConicNode, ConicNode) {
    let [p0, p1, p2] = n.p;
    let w = n.w;
    let s = 1.0 + w;
    let a = hair_point(Point::new((p0.x + w * p1.x) / s, (p0.y + w * p1.y) / s));
    let b = hair_point(Point::new((w * p1.x + p2.x) / s, (w * p1.y + p2.y) / s));
    let m =
        hair_point(Point::new((p0.x + 2.0 * w * p1.x + p2.x) / (2.0 * s), (p0.y + 2.0 * w * p1.y + p2.y) / (2.0 * s)));
    let w2 = hair_round((s / 2.0).sqrt());
    let depth = n.depth.saturating_add(1);
    (ConicNode { p: [p0, a, m], w: w2, depth }, ConicNode { p: [m, b, p2], w: w2, depth })
}

/// conic（描く座標系の制御点 `p`、重み `w`）を [`hair_conic_level`] の段まで半分に割り、割った conic の制御点（2 次曲線
/// として描く）を順に `f` へ渡す（明示の積み上げ。節ごとに [`HAIR_CONIC_NODE`] を払う）。節の数を返す。
fn conic_walk(
    p: [Point; 3],
    w: f64,
    budget: &Budget<'_>,
    f: &mut dyn FnMut([Point; 3]) -> Result<(), Error>,
) -> Result<u64, Error> {
    let level = hair_conic_level(&p, w);
    let root = ConicNode { p, w, depth: 0 };
    let mut stack = [root; CONIC_STACK];
    let mut len = 1usize;
    let mut nodes = 0u64;
    while len > 0 {
        len = len.saturating_sub(1);
        let Some(&n) = stack.get(len) else { break };
        budget.spend(HAIR_CONIC_NODE)?;
        nodes = nodes.saturating_add(1);
        if n.depth >= level {
            f(n.p)?;
            continue;
        }
        // 右の半分を先に積み、左の半分を先に出す
        let (l, r) = chop(&n);
        for half in [r, l] {
            if let Some(s) = stack.get_mut(len) {
                *s = half;
                len = len.saturating_add(1);
            }
        }
    }
    Ok(nodes)
}

/// 3 次曲線が素直か（制御点が、両端を結ぶ向きで両端の外へ出ない：`(P1 − P0)·(P3 − P0)`・`(P2 − P0)·(P3 − P0)`・
/// `(P1 − P3)·(P0 − P3)`・`(P2 − P3)·(P0 − P3)` がみな 0 以上。NaN は素直でない。ADR-185）。制御点がみな [`HAIR_F32`] の
/// 内なら、差と内積を f32 で `dx₁ dx₂ + dy₁ dy₂` の順に求める（Chrome の Skia と同じ丸めで、ちょうど 0 の内積の符号が
/// Chrome と同じになる。ADR-186 (2)。f32 にするので f64 の値と違いうるのは承知のうえ：determinism.md §2.6）。外なら f64。
fn cubic_nice(p: &[Point; 4]) -> bool {
    let [p0, p1, p2, p3] = *p;
    if in_box(p) {
        let k = |q: Point| (q.x as f32, q.y as f32);
        let dot = |a: Point, o: Point, b: Point| {
            let ((ax, ay), (ox, oy), (bx, by)) = (k(a), k(o), k(b));
            (ax - ox) * (bx - ox) + (ay - oy) * (by - oy)
        };
        return dot(p1, p0, p3) >= 0.0 && dot(p2, p0, p3) >= 0.0 && dot(p1, p3, p0) >= 0.0 && dot(p2, p3, p0) >= 0.0;
    }
    let dot = |a: Point, o: Point, b: Point| (a.x - o.x) * (b.x - o.x) + (a.y - o.y) * (b.y - o.y);
    dot(p1, p0, p3) >= 0.0 && dot(p2, p0, p3) >= 0.0 && dot(p1, p3, p0) >= 0.0 && dot(p2, p3, p0) >= 0.0
}

/// 3 次曲線の曲がりの極の t（`B'(t)·B''(t) = 0` の (0, 1) の根。小さい順に `out` へ。数を返す）。式は、`A = P1 − P0`・
/// `B = P2 − 2P1 + P0`・`C = P3 + 3(P1 − P2) − P0` で `(C·C)t³ + 3(B·C)t² + (2B·B + C·A)t + A·B`（始めの点を引いて成分の
/// 絶対値の最大で割ってから求める。大きな座標であふれない）。根は、導関数（2 次）の根で分けた単調な区間のうち、両端の値の
/// 符号がはっきり違う（0 でない）ものごとに、決まった回数の二分法で求める（端にちょうど乗る根と重根は拾わない）。
fn cubic_max_curv(p: &[Point; 4], out: &mut [f64; HAIR_CUBIC_SPLITS]) -> usize {
    let [p0, p1, p2, p3] = *p;
    let mut s = 0.0f64;
    for q in [p1, p2, p3] {
        s = math::max(s, math::max((q.x - p0.x).abs(), (q.y - p0.y).abs()));
    }
    if !(s > 0.0 && s.is_finite()) {
        return 0;
    }
    let [q1, q2, q3] = [p1, p2, p3].map(|q| Point::new((q.x - p0.x) / s, (q.y - p0.y) / s));
    let a = q1;
    let b = Point::new(q2.x - 2.0 * q1.x, q2.y - 2.0 * q1.y);
    let c = Point::new(q3.x + 3.0 * (q1.x - q2.x), q3.y + 3.0 * (q1.y - q2.y));
    let dot = |u: Point, v: Point| u.x * v.x + u.y * v.y;
    let (k3, k2, k1, k0) = (dot(c, c), 3.0 * dot(b, c), 2.0 * dot(b, b) + dot(c, a), dot(a, b));
    let f = |t: f64| ((k3 * t + k2) * t + k1) * t + k0;
    // 導関数 3k3 t² + 2k2 t + k1 の根（2 次の式の桁を失わない形。NaN は無い根）
    let (qa, qb, qc) = (3.0 * k3, 2.0 * k2, k1);
    let mut roots = [f64::NAN; 2];
    if qa != 0.0 {
        let disc = qb * qb - 4.0 * qa * qc;
        if disc >= 0.0 {
            let sq = disc.sqrt();
            let q = if qb < 0.0 { -(qb - sq) / 2.0 } else { -(qb + sq) / 2.0 };
            roots = [q / qa, if q != 0.0 { qc / q } else { f64::NAN }];
        }
    } else if qb != 0.0 {
        roots = [-qc / qb, f64::NAN];
    }
    let [r0, r1] = roots;
    let sorted = if r1 < r0 { [r1, r0] } else { [r0, r1] };
    // (0, 1) の導関数の根で [0, 1] を単調な区間に分ける（区切りは小さい順）
    let mut cuts = [0.0f64; 4];
    let mut nc = 1usize;
    for r in sorted.into_iter().chain([1.0]) {
        let prev = nc.checked_sub(1).and_then(|j| cuts.get(j)).copied().unwrap_or(0.0);
        if r > prev
            && r <= 1.0
            && let Some(slot) = cuts.get_mut(nc)
        {
            *slot = r;
            nc = nc.saturating_add(1);
        }
    }
    let mut n = 0usize;
    for i in 0..nc.saturating_sub(1) {
        let (Some(&lo0), Some(&hi0)) = (cuts.get(i), cuts.get(i.saturating_add(1))) else { break };
        let (mut lo, mut hi) = (lo0, hi0);
        let (mut flo, fhi) = (f(lo), f(hi));
        if !((flo < 0.0 && fhi > 0.0) || (flo > 0.0 && fhi < 0.0)) {
            continue;
        }
        let mut root = f64::NAN;
        for _ in 0..HAIR_BISECT {
            let mid = 0.5 * (lo + hi);
            if !(mid > lo && mid < hi) {
                break;
            }
            let fm = f(mid);
            if fm == 0.0 {
                root = mid;
                break;
            }
            if (fm < 0.0) == (flo < 0.0) {
                lo = mid;
                flo = fm;
            } else {
                hi = mid;
            }
        }
        if root.is_nan() {
            root = 0.5 * (lo + hi);
        }
        let after = match n.checked_sub(1) {
            Some(j) => out.get(j).is_some_and(|&l| root > l),
            None => true,
        };
        if root > 0.0
            && root < 1.0
            && after
            && let Some(slot) = out.get_mut(n)
        {
            *slot = root;
            n = n.saturating_add(1);
        }
    }
    n
}

/// 3 次曲線を t で 2 つに分ける（f64 の de Casteljau。新しい点は [`hair_point`] で丸め、両端の点はそのまま）。
fn cubic_chop(p: &[Point; 4], t: f64) -> ([Point; 4], [Point; 4]) {
    let [a, b, c, d] = *p;
    let lerp = |u: Point, v: Point| Point::new(u.x + (v.x - u.x) * t, u.y + (v.y - u.y) * t);
    let (ab, bc, cd) = (lerp(a, b), lerp(b, c), lerp(c, d));
    let (abc, bcd) = (lerp(ab, bc), lerp(bc, cd));
    let m = hair_point(lerp(abc, bcd));
    ([a, hair_point(ab), hair_point(abc), m], [m, hair_point(bcd), hair_point(cd), d])
}

/// 細い線の曲線を、分ける数を決める前に分けた曲線の並び（ADR-185）。3 次曲線（端を延ばしたあとの点）は
/// [`HAIR_CUBIC_SPLIT_WORK`] を払い、素直でなければ（[`cubic_nice`]）曲がりの極の t（[`cubic_max_curv`]）で順に分ける
/// （2 つめからの t は、残りの曲線の上の t `(t − 前の t) / (1 − 前の t)`）。ほかの曲線と、制御点がみな決まった箱を `reach`
/// だけ広げた矩形の外の同じ側にある 3 次曲線は、そのまま 1 つ。
pub(crate) fn hair_split(c: &HairCurve, reach: f64, budget: &Budget<'_>) -> Result<HairCurves, Error> {
    let mut out = HairCurves::EMPTY;
    let HairCurve::Cubic(p) = *c else {
        out.push(*c);
        return Ok(out);
    };
    budget.spend(HAIR_CUBIC_SPLIT_WORK)?;
    if outside_one_side(&p, reach) || cubic_nice(&p) {
        out.push(*c);
        return Ok(out);
    }
    let mut ts = [0.0f64; HAIR_CUBIC_SPLITS];
    let n = cubic_max_curv(&p, &mut ts);
    let (mut cur, mut last) = (p, 0.0f64);
    for &t in ts.iter().take(n) {
        let (l, r) = cubic_chop(&cur, (t - last) / (1.0 - last));
        out.push(HairCurve::Cubic(l));
        cur = r;
        last = t;
    }
    out.push(HairCurve::Cubic(cur));
    Ok(out)
}

/// 分けた細い線の曲線（[`hair_split`] の 1 つ）を分ける数（弦の数）と、conic の木の節の数（[`HAIR_CONIC_NODE`] を払う
/// 回数）。制御点がみな決まった箱を `reach` だけ広げた矩形の外の同じ側にある曲線は分けない（1）。
pub(crate) fn hair_piece_count(c: &HairCurve, reach: f64, budget: &Budget<'_>) -> Result<(u64, u64), Error> {
    if matches!(c, HairCurve::Line(_)) || outside_one_side(c.pts(), reach) {
        return Ok((1, 0));
    }
    Ok(match *c {
        HairCurve::Quad([p0, p1, p2]) => (pow2(hair_quad_level(p0, p1, p2)), 0),
        HairCurve::Cubic([p0, p1, p2, p3]) => (pow2(hair_cubic_level(p0, p1, p2, p3)), 0),
        HairCurve::Conic(p, w) => {
            let mut n = 0u64;
            let nodes = conic_walk(p, w, budget, &mut |[q0, q1, q2]| {
                n = n.saturating_add(pow2(hair_quad_level(q0, q1, q2)));
                Ok(())
            })?;
            (n.max(1), nodes)
        }
        HairCurve::Line(_) => (1, 0),
    })
}

/// 2 次・3 次曲線の点を、t を `n` に均等に分けた位置で `out` に渡す（始めの点を除く。最後は `end`）。点ごとの手間を塊ごとに
/// 前払いする。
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

/// 細い線の曲線を [`hair_split`] で分け、分けた曲線ごとに [`hair_piece_flatten`] で分けた点を順に `out` に渡す。
pub(crate) fn hair_curve_flatten(
    c: &HairCurve,
    reach: f64,
    budget: &Budget<'_>,
    out: &mut dyn FnMut(Point) -> Result<(), Error>,
) -> Result<(), Error> {
    for pc in hair_split(c, reach, budget)?.as_slice() {
        hair_piece_flatten(pc, reach, budget, out)?;
    }
    Ok(())
}

/// 分けた細い線の曲線（[`hair_split`] の 1 つ）を分けた点を、始めの点を除いて順に `out` に渡す（最後は終わりの点。分ける
/// 数は [`hair_piece_count`]）。点ごとに `cost::FLATTEN_POINT` を、conic は木の節ごとに [`HAIR_CONIC_NODE`] を払う。
pub(crate) fn hair_piece_flatten(
    c: &HairCurve,
    reach: f64,
    budget: &Budget<'_>,
    out: &mut dyn FnMut(Point) -> Result<(), Error>,
) -> Result<(), Error> {
    if matches!(c, HairCurve::Line(_)) || outside_one_side(c.pts(), reach) {
        budget.spend(cost::FLATTEN_POINT)?;
        return out(c.end_pt());
    }
    match *c {
        HairCurve::Quad([p0, p1, p2]) => {
            emit_uniform(pow2(hair_quad_level(p0, p1, p2)), &|u| hair_quad_at(p0, p1, p2, u), p2, budget, out)
        }
        HairCurve::Cubic([p0, p1, p2, p3]) => {
            emit_uniform(pow2(hair_cubic_level(p0, p1, p2, p3)), &|u| hair_cubic_at(p0, p1, p2, p3, u), p3, budget, out)
        }
        HairCurve::Conic(p, w) => {
            conic_walk(p, w, budget, &mut |[q0, q1, q2]| {
                emit_uniform(pow2(hair_quad_level(q0, q1, q2)), &|u| hair_quad_at(q0, q1, q2, u), q2, budget, &mut *out)
            })?;
            Ok(())
        }
        HairCurve::Line(_) => Ok(()),
    }
}

/// 細い線の平坦化（[`super::flatten::Flat::Hair`]。端は延ばさない）：区間を描く座標系の曲線にして分けた点を、始めの点を
/// 除いて `out` に渡す。曲線の区間は決まった手間 `cost::FLATTEN_CURVE` を払う。
pub(crate) fn flatten_seg_hair(
    seg: &PathSeg,
    t: &Transform,
    reach: f64,
    budget: &Budget<'_>,
    out: &mut dyn FnMut(Point) -> Result<(), Error>,
) -> Result<(), Error> {
    match *seg {
        PathSeg::Move(_) | PathSeg::Close(..) => return Ok(()),
        PathSeg::Line(_, b) => {
            budget.spend(cost::FLATTEN_POINT)?;
            return out(hair_map(t, b));
        }
        _ => budget.spend(cost::FLATTEN_CURVE)?,
    }
    let cs = hair_curves(seg, t, budget)?;
    for c in cs.as_slice() {
        hair_curve_flatten(c, reach, budget, out)?;
    }
    Ok(())
}

/// 細い線の曲線の弦 1 本の長さが、f32 の係数の式で f64 の曲線からずれる量の上限（画素）：点の座標の大きさ `m`
/// （[`HAIR_F32`] で頭打ち）の `(m + 1) × 2⁻¹⁴`。3 次の係数の式の丸めは 1 つの座標で `m × 2⁻¹⁶` 以下（係数は 8m・12m・6m
/// まで、途中の値は 27m までで、丸めの和が 256 回分の 2⁻²⁴ を超えない）。弦の長さは両端の点の誤差の和で、点は 2 次元なので
/// 4 倍まで見る。conic を割った 2 次曲線の点は conic の制御点の凸包の内。見積もりが制御多角形の長さに弦ごとに足す（ADR-183）。
pub(crate) fn hair_curve_slack(c: &HairCurve) -> f64 {
    let mut m: f64 = 0.0;
    for p in c.pts() {
        m = math::max(m, math::max(p.x.abs(), p.y.abs()));
    }
    let m = if m.is_nan() || m > HAIR_F32 { HAIR_F32 } else { m };
    (m + 1.0) * (1.0 / 16384.0)
}

/// 細い線の曲線が、決まった箱で切るときに丸めで形を失いうるほど大きいか（点のどれかの |座標| が 2³⁰ を超えるか、有限で
/// ない）。見積もりはそういう弦の長さを信じず、弦ごとにキャンバスの辺の長さで数える（ADR-183）。
pub(crate) fn hair_curve_huge(c: &HairCurve) -> bool {
    const WELL: f64 = (1u64 << 30) as f64;
    c.pts().iter().any(|p| !(p.x.abs() <= WELL && p.y.abs() <= WELL))
}

/// 細い線の部分パスの端（ADR-184・ADR-185）。部分パスの頭で先を読み、最初と最後の描く区間と、それぞれに端を付けるかを
/// 決める。開いた部分パスは最初の区間の始めと最後の区間の終わりに付ける。閉じた部分パスは、最初の描く区間が長さ 0（描く
/// 座標系の丸めた点がみな区間の始めの点と同じ）なら始めに、最後の描く区間が長さ 0 なら終わりに付ける。描く区間のない閉じた
/// 部分パス（`M p Z`）は閉じの区間の両端に付ける。延ばす長さが 0 なら付けない。
#[derive(Debug, Clone, Copy)]
pub(crate) struct HairEnds {
    ext: f64,
    /// 今の部分パスの描く区間の番号（最初が 1）と、最後の描く区間の番号（0 なら描く区間がない）
    k: u64,
    last: u64,
    /// 最初と最後の描く区間に端を付けるか
    first_cap: bool,
    last_cap: bool,
}

impl HairEnds {
    pub(crate) fn new(ext: f64) -> HairEnds {
        HairEnds { ext, k: 0, last: 0, first_cap: false, last_cap: false }
    }

    fn on(&self) -> bool {
        self.ext > 0.0
    }

    /// 部分パスの頭（`Move` の次からの歩き `ahead`）で、部分パスを先に読む（区間ごとに `cost::OP_STEP` を払う。
    /// 閉じた部分パスは最初と最後の描く区間が長さ 0 かを 1 度ずつ見る（同じ区間なら 1 度）。弧は両端が同じときだけ conic を
    /// 求め、その手間も払う）。
    pub(crate) fn begin(&mut self, ahead: Segments<'_>, t: &Transform, budget: &Budget<'_>) -> Result<(), Error> {
        self.k = 0;
        self.last = 0;
        self.first_cap = false;
        self.last_cap = false;
        if !self.on() {
            return Ok(());
        }
        let (mut closed, mut k) = (false, 0u64);
        let (mut first, mut last) = (None, None);
        for seg in ahead {
            budget.spend(cost::OP_STEP)?;
            match seg {
                PathSeg::Move(_) => break,
                PathSeg::Close(..) => {
                    closed = true;
                    break;
                }
                _ => {
                    k = k.saturating_add(1);
                    if first.is_none() {
                        first = Some(seg);
                    }
                    last = Some(seg);
                }
            }
        }
        self.last = k;
        if !closed {
            self.first_cap = true;
            self.last_cap = true;
            return Ok(());
        }
        if let Some(f) = first {
            self.first_cap = zero_length(&f, t, budget)?;
        }
        self.last_cap = match last {
            Some(_) if k == 1 => self.first_cap,
            Some(l) => zero_length(&l, t, budget)?,
            None => false,
        };
        Ok(())
    }

    /// 次の描く区間（`Move`・`Close` でない）の始めと終わりの端を付けるか。
    pub(crate) fn next(&mut self) -> (bool, bool) {
        self.k = self.k.saturating_add(1);
        (self.first_cap && self.k == 1, self.last_cap && self.k == self.last)
    }

    /// 描く区間のない閉じた部分パス（`M p Z`）の閉じの区間の両端を付けるか。
    pub(crate) fn bare_close(&self) -> bool {
        self.on() && self.last == 0
    }

    /// 端を延ばす長さ。
    pub(crate) fn ext(&self) -> f64 {
        self.ext
    }
}

/// 描く区間が長さ 0 か（描く座標系の丸めた点がみな区間の始めの点と同じか。弧は両端が同じときだけ conic を求めて見る）。
fn zero_length(seg: &PathSeg, t: &Transform, budget: &Budget<'_>) -> Result<bool, Error> {
    let dev = |p: Point| hair_map(t, p);
    Ok(match *seg {
        PathSeg::Move(_) => true,
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => dev(a) == dev(b),
        PathSeg::Quad(a, b, c) => {
            let s = dev(a);
            dev(b) == s && dev(c) == s
        }
        PathSeg::Cubic(a, b, c, d) => {
            let s = dev(a);
            dev(b) == s && dev(c) == s && dev(d) == s
        }
        PathSeg::ArcTo(from, a) => {
            let s = dev(from);
            dev(a.end) == s && hair_curves(seg, t, budget)?.as_slice().iter().all(|c| c.pts().iter().all(|&p| p == s))
        }
    })
}

#[cfg(test)]
mod tests;
