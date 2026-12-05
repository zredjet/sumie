//! 細い線（描く座標系の太さが 1 画素以下の反エイリアスの線）の画素（ADR-183。Chrome（Skia の CPU の描き方）の描いた
//! ものを照らして決めた。Skia のコードは読んでいない）。
//!
//! - 区間は Chrome のタイル（[`HairGrid`]。キャンバスを 256 画素・縁 1 画素の格子に分けたもの。計画の要る範囲が格子の外へ
//!   出るとき、負の側はタイル 0 を延ばし、正の側は同じ並びのタイルを続けて要る範囲の端で切る。ADR-204）ごとに、描く矩形の原点を
//!   引いた座標で、描く矩形を 1 画素広げた箱で切ってから（y、x の順。切った端の座標は f32 に丸める）、1/64 画素の整数
//!   （0 への切り捨て）にして原点を足し戻し、そのタイルの中身の画素だけを置く（ADR-186 (1)・ADR-187 (2)）。pattern の
//!   タイルの中身は全体を 1 枚のタイルにする
//! - 主軸は `|dx| > |dy|` なら x、ほかは y（45° は y）。主軸の列（y が主軸なら行）ごとに、列の中心での線の副軸の座標 `y`
//!   を 16.16 の固定小数で求め（ADR-185：傾き `s = (dn · 2¹⁶) / dm` は 0 へ切り捨て、最初の列 `c₀ = ⌊m0 / 64⌋` は
//!   `(n0 · 2¹⁰) + ⌊(s · off + 32) / 64⌋`（`off = 64c₀ + 32 − m0`）、列 `c` は `y(c₀) + (c − c₀) · s`）、
//!   `v = ⌊y / 256⌋ − 128`（1/256 画素）の `r = ⌊v / 256⌋` の画素に `255 − a`、`r + 1` の画素に `a`（`a = v − 256r`）を
//!   置く。区間の端の列は、区間がその列にかかる長さ（1/64 画素）の 4 倍を 256 分の倍として掛ける（切り捨て）。長さが 0 の
//!   区間は何も置かない（Chrome の画素と、傾きの切り捨てと最初の列の丸めまで同じ）
//! - 位置は区間の両端から整数の閉じた式で求め、タイルは格子（キャンバス）と計画の要る範囲（範囲に依らない）だけで決まる
//!   ので、どの列から・どの範囲から描いても同じ値（ADR-30）
//! - 描く段は区間ごと・画素ごとに、この α で塗りを重ねる（単色は Chrome の細い線の合成の式 `paint::blend_span_hair`、
//!   グラデーションは src-over。ADR-185 (4)。重なる区間は 2 度塗る。区間の継ぎ目の列は両側の
//!   端の端数で 2 度塗るので Chrome と同じに薄くなる）
//! - 範囲を描くとき、区間ごとに回る主軸の列は、範囲（とタイルの中身）の主軸の幅と、副軸の画素が範囲の行（列）にかかる列
//!   だけ（両端から閉じた式で求める）。見積もりは同じ口（[`hair_steps`]）で数える

use super::{Edge, PixelBox};
use crate::budget::Budget;
use crate::error::Error;
use crate::geom::Point;
use crate::geom::hairline::hair_point;

/// 1 画素の 1/64 の単位。
pub(crate) const HAIR_ONE: i64 = 64;

/// タイルの描く矩形の原点からの座標を 1/64 画素の整数に（0 への切り捨て。Chrome と同じ：負の座標は床でなく 0 の側へ。
/// タイルの箱で切ったあとなので、負になるのは原点の手前の [−1, 0) と、要る範囲へ延ばしたタイル 0 の負の側だけ。
/// ADR-186 (4)・ADR-187 (2)・ADR-204。要る範囲（幾何の箱 ±2²² 画素の内）で ±2²⁹ に収まる。念のため ±2³⁰ で頭打ち）。
fn hair_fixed(v: f64) -> i32 {
    const LIM: f64 = (1u64 << 30) as f64;
    let f = (v * HAIR_ONE as f64).trunc();
    let c = if f < -LIM {
        -LIM
    } else if f > LIM {
        LIM
    } else if f.is_nan() {
        0.0
    } else {
        f
    };
    c as i32
}

/// Chrome のタイルの中身の幅（画素。ADR-186 (1)）。タイル i の中身は `[254i + 1, 254i + 255)`（i = 0 は `[0, 255)`）。
const TILE_STEP: i64 = 254;
/// タイルの描く矩形の幅（`[254i, 254i + 256)`。中身と両側の縁の 1 画素）。
const TILE_SIZE: i64 = 256;
/// 辺の向きの欄に入れるタイルの符号の、y の番号の幅（2¹⁵。要る範囲は幾何の箱 ±2²² 画素の内なので番号は 2¹⁵ 未満）。
const TILE_CODE: i64 = 1 << 15;
/// タイルの中身の、限らない側の端。
const FAR: i64 = 1 << 40;

/// 細い線を切るタイルの格子（ADR-186 (1)・ADR-204）。キャンバスは Chrome（GPU なし）のタイル：256 画素の正方形に縁 1 画素を付け、
/// 中身を 254 画素ごとに並べたもの（錨は原点 0。要る範囲 ⊆ キャンバスなら、どちらの軸もキャンバスの端で切る）。描く木でない描く枠（pattern のタイルの
/// 中身・marker の中身）は全体を 1 枚のタイルにする（Chrome は型紙を 1 枚の画像に描く）。
///
/// 区間は計画の要る範囲（[`crate::plan::Area`]。範囲に依らない）で切ってタイルを選び、画素は要る範囲の内だけに置く。要る範囲が
/// 格子の外へ出る側は、端のタイルを延ばす：Chrome のタイルでは、タイル 0 が負の側をすべて受け（描く矩形の下の端を延ばす。
/// 局所の原点は 0 のまま）、正の側はキャンバスの外へもタイルを同じ間隔で続けて要る範囲の端で切る（画像の歩みの
/// `raster_tile` と同じ並び）。1 枚のタイルは描く矩形を延ばす（局所の原点は格子の左上のまま）。要る範囲 ⊆ 格子なら、タイルと
/// 描く矩形は格子だけで決まる（要る範囲に依らない）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct HairGrid {
    x: GridAxis,
    y: GridAxis,
    /// Chrome のタイルで切る（キャンバス）。偽なら全体を 1 枚
    tiled: bool,
}

/// 格子の 1 つの軸（画素）。
#[derive(Debug, Clone, Copy)]
struct GridAxis {
    /// 要る範囲 `[lo, hi)`（`lo ≤ hi`）
    lo: i64,
    hi: i64,
    /// 描く矩形の外の端（格子と要る範囲の外接）
    ext_lo: i64,
    ext_hi: i64,
    /// 1 枚のタイルの局所の原点（格子の始め）
    origin: i64,
}

impl GridAxis {
    /// 格子 `[g0, g1)` と要る範囲 `[n0, n1)` の軸（空の区間は幅 0 にする）。
    fn new(g0: i64, g1: i64, n0: i64, n1: i64) -> GridAxis {
        let (g1, n1) = (g1.max(g0), n1.max(n0));
        GridAxis { lo: n0, hi: n1, ext_lo: g0.min(n0), ext_hi: g1.max(n1), origin: g0 }
    }
}

impl HairGrid {
    /// 格子 `grid`（Chrome のタイルなら左上は 0：キャンバス）と計画の要る範囲 `need` の格子。`tiled` が偽なら 1 枚。
    pub(crate) fn new(grid: PixelBox, need: PixelBox, tiled: bool) -> HairGrid {
        HairGrid {
            x: GridAxis::new(grid.x0, grid.x1, need.x0, need.x1),
            y: GridAxis::new(grid.y0, grid.y1, need.y0, need.y1),
            tiled,
        }
    }

    /// 要る範囲。
    fn need(&self) -> PixelBox {
        PixelBox { x0: self.x.lo, y0: self.y.lo, x1: self.x.hi, y1: self.y.hi }
    }

    /// 軸の画素 `p` のタイルの番号（254 以下は 0：負の画素も）。
    fn tile_of(&self, p: i64) -> i64 {
        if !self.tiled || p <= TILE_STEP { 0 } else { p.saturating_sub(1).checked_div(TILE_STEP).unwrap_or(0) }
    }

    /// 軸 `a` のタイル `i` の局所の原点と描く矩形 `[lo, hi)`。
    fn raster(&self, i: i64, a: &GridAxis) -> (i64, i64, i64) {
        if !self.tiled {
            return (a.origin, a.ext_lo, a.ext_hi);
        }
        let o = i.saturating_mul(TILE_STEP);
        let lo = if i == 0 { a.ext_lo.min(o) } else { o };
        (o, lo, o.saturating_add(TILE_SIZE).min(a.ext_hi))
    }

    /// 軸 `a` のタイル `i` の中身 `[lo, hi)`。
    fn interior(&self, i: i64, a: &GridAxis) -> (i64, i64) {
        if !self.tiled {
            return (a.ext_lo, a.ext_hi);
        }
        let lo = if i == 0 { a.ext_lo.min(0) } else { i.saturating_mul(TILE_STEP).saturating_add(1) };
        (lo, i.saturating_mul(TILE_STEP).saturating_add(TILE_STEP + 1).min(a.ext_hi))
    }

    /// 軸 `a` のタイル `i` に画素の床で入る座標の範囲（[`HairGrid::tile_of`] と [`pixel`]。要る範囲の最初と最後のタイルは外へ
    /// 限りがない）を `m` 広げ、要る範囲を `clip` 広げた範囲で切ったもの。
    fn reach(&self, i: i64, a: &GridAxis, m: f64, clip: f64) -> (f64, f64) {
        let (lo, hi) = self.interior(i, a);
        let first = self.tile_of(a.lo);
        let last = self.tile_of(a.hi.saturating_sub(1).max(a.lo));
        let (start, end) = (a.lo as f64 - clip, a.hi as f64 + clip);
        let lo = if i <= first { start } else { crate::math::max(lo as f64 - m, start) };
        let hi = if i >= last { end } else { crate::math::min(hi as f64 + m, end) };
        (lo, hi)
    }

    /// 辺の向きの欄に入れるタイルの符号（0 は限らない。ほかは `1 + tx · 2¹⁵ + ty`）。
    fn code(&self, tx: i64, ty: i64) -> i32 {
        if !self.tiled {
            return 0;
        }
        i32::try_from(tx.saturating_mul(TILE_CODE).saturating_add(ty).saturating_add(1)).unwrap_or(0)
    }

    /// 描く座標系の矩形（x0・y0・x1・y1）を `m` 画素広げたものが、どちらの軸も 1 つのタイルの中身に収まるか（要る範囲に
    /// かからない側は収まるとみなす。有限でなければ偽）。収まる項目の区間は、どれもタイルを 1 つしか選ばない。
    pub(crate) fn one_cell(&self, r: [f64; 4], m: f64) -> bool {
        if !self.tiled {
            return true;
        }
        if !r.iter().all(|v| v.is_finite()) {
            return false;
        }
        let one = |lo: f64, hi: f64, a: &GridAxis| self.tile_of(pixel(lo - m, a)) == self.tile_of(pixel(hi + m, a));
        one(r[0], r[2], &self.x) && one(r[1], r[3], &self.y)
    }
}

/// 座標 `v` の画素を軸 `a` の要る範囲 `[lo, hi − 1]` に切り詰めたもの（NaN は lo）。
fn pixel(v: f64, a: &GridAxis) -> i64 {
    let top = a.hi.saturating_sub(1).max(a.lo);
    if v.is_nan() || v < a.lo as f64 {
        a.lo
    } else if v >= top as f64 {
        top
    } else {
        v.floor() as i64
    }
}

/// 辺のタイルの中身（[`HairGrid::code`] の符号から。限らない側は ±2⁴⁰。タイル 0 は負の側へ限りがなく、最後に選ぶタイルの中身は
/// 要る範囲の端を越えうるので、呼び手が範囲（要る範囲の内）と交わる）。
fn tile_interior(dir: i32) -> PixelBox {
    let k = i64::from(dir).saturating_sub(1);
    if k < 0 {
        return PixelBox { x0: -FAR, y0: -FAR, x1: FAR, y1: FAR };
    }
    let (tx, ty) = (k >> 15, k & (TILE_CODE - 1));
    let lo = |i: i64| if i == 0 { -FAR } else { i.saturating_mul(TILE_STEP).saturating_add(1) };
    let hi = |i: i64| i.saturating_mul(TILE_STEP).saturating_add(TILE_STEP + 1);
    PixelBox { x0: lo(tx), y0: lo(ty), x1: hi(tx), y1: hi(ty) }
}

/// タイルを選ぶ余白（画素）。区間の画素 (c, r) は、主軸の列 c に区間の点 (x′, y′)（x′ ∈ [c, c + 1]）があり、副軸の画素
/// r は y′ − 2 〜 y′ + 1 に入る（列の中心の位置は区間の端から主軸に 0.5 画素まで延び（傾きは 1 以下）、近い画素は位置
/// − 1.5、遠い画素は + 0.5）。帯の軸が主軸でも副軸でも済むように、帯の軸に 1、横切る軸に 2 をとり、丸め（1/64 の切り捨て・f32・
/// 傾きの切り捨て。0.03 以下）の 0.1 を足す。要る範囲から 1 画素より外の部分は画素を置かないので、区間は要る範囲を
/// `clip` 広げた箱で切ってから選ぶ。
struct TileMargins {
    clip: f64,
    band: f64,
    cross: f64,
}

/// 計画の余白。
const PLAN_MARGINS: TileMargins = TileMargins { clip: 1.1, band: 1.1, cross: 2.1 };
/// 見積もりの余白（計画の区間は、見積もりの数える区間を端で 0.5 画素まで延ばしたものと f32 の丸めの内なので 0.6 広い）。
const WIDE_MARGINS: TileMargins = TileMargins { clip: 1.7, band: 1.7, cross: 2.7 };

/// 区間 a → b（描く座標系）の画素が届きうるタイルを、帯（`major_x` なら x のタイルの列、偽なら y のタイルの行）ごとに
/// `f(帯の番号, 横切る軸の番号の最小, 最大)` に渡す。区間を要る範囲を `m.clip` 広げた箱で切り、帯は切った区間の帯の軸の
/// 範囲を `m.band` 広げたものにかかるタイル、帯ごとの横切る軸は、帯の中身を `m.band` 広げた範囲の区間の横切る軸の
/// 範囲を `m.cross` 広げたものにかかるタイル（どちらも要る範囲の内に切り詰める）。有限でない点・箱にかからない区間・空の
/// 要る範囲は何も渡さない。
fn for_tiles(
    a: Point,
    b: Point,
    g: &HairGrid,
    m: &TileMargins,
    major_x: bool,
    f: &mut dyn FnMut(i64, i64, i64) -> Result<(), Error>,
) -> Result<(), Error> {
    if !a.finite() || !b.finite() || g.x.hi <= g.x.lo || g.y.hi <= g.y.lo {
        return Ok(());
    }
    let Some((p, q)) = super::clip_y(a, b, g.y.lo as f64 - m.clip, g.y.hi as f64 + m.clip) else { return Ok(()) };
    let Some((p, q)) = super::clip_x(p, q, g.x.lo as f64 - m.clip, g.x.hi as f64 + m.clip) else { return Ok(()) };
    // 帯の軸の座標・横切る軸の座標・帯の軸・横切る軸
    let (pu, pv, qu, qv, nu, nv) =
        if major_x { (p.x, p.y, q.x, q.y, &g.x, &g.y) } else { (p.y, p.x, q.y, q.x, &g.y, &g.x) };
    let (lo, hi) = if pu <= qu { (pu, qu) } else { (qu, pu) };
    let cross_at = |u: f64| {
        if major_x { super::at_x(p, q, u).y } else { super::at_y(p, q, u).x }
    };
    let (first, last) = (g.tile_of(pixel(lo - m.band, nu)), g.tile_of(pixel(hi + m.band, nu)));
    let mut t = first;
    while t <= last {
        let (ilo, ihi) = g.interior(t, nu);
        let s0 = crate::math::max(lo, ilo as f64 - m.band);
        let s1 = crate::math::min(hi, ihi as f64 + m.band);
        let (v0, v1) = if pu == qu || s0 > s1 {
            (crate::math::min(pv, qv), crate::math::max(pv, qv))
        } else {
            let (c0, c1) = (cross_at(s0), cross_at(s1));
            (crate::math::min(c0, c1), crate::math::max(c0, c1))
        };
        let (k0, k1) = (g.tile_of(pixel(v0 - m.cross, nv)), g.tile_of(pixel(v1 + m.cross, nv)));
        f(t, k0, k1)?;
        t = t.saturating_add(1);
    }
    Ok(())
}

/// 区間 a → b をタイル (tx, ty) の描く矩形を 1 画素広げた箱で切った細い線の区間。Chrome はタイルを、描く矩形の原点
/// (ox, oy) を引いた座標で描くので、その座標で y、x の順に切り、切った端を [`hair_point`] で f32 に丸め、1/64 画素の
/// 整数（0 への切り捨て）にしてから、原点の 64 倍を足し戻す（ADR-186 (4)・ADR-187 (2)）。y0 ≤ y1 にそろえ、y が同じなら
/// x0 ≤ x1。箱にかからない区間・長さが 0 になる区間・画素がタイルの中身と要る範囲にかからない区間は None。区間の向きは
/// 描き方を変えない。要る範囲へ延ばした端のタイルも原点は名目のまま（[`HairGrid`]）なので、延ばした側の局所の座標は
/// −1 より小さくなりうる（1/64 画素の整数は同じく 0 への切り捨て。ADR-204）。
fn tile_edge(a: Point, b: Point, g: &HairGrid, tx: i64, ty: i64) -> Option<Edge> {
    // 局所の原点と描く矩形（画素）と、原点を引いた座標
    let (rx, rx0, rx1) = g.raster(tx, &g.x);
    let (ry, ry0, ry1) = g.raster(ty, &g.y);
    let (ox, oy) = (rx as f64, ry as f64);
    let local = |p: Point| Point::new(p.x - ox, p.y - oy);
    let (p, q) =
        super::clip_y(local(a), local(b), ry0.saturating_sub(ry) as f64 - 1.0, ry1.saturating_sub(ry) as f64 + 1.0)?;
    let (p, q) = super::clip_x(
        hair_point(p),
        hair_point(q),
        rx0.saturating_sub(rx) as f64 - 1.0,
        rx1.saturating_sub(rx) as f64 + 1.0,
    )?;
    let (p, q) = (hair_point(p), hair_point(q));
    // 1/64 画素の整数にしてから原点を足し戻す
    let fixed = |v: f64, o: i64| -> i32 {
        let f = i64::from(hair_fixed(v)).saturating_add(o.saturating_mul(HAIR_ONE));
        i32::try_from(f).unwrap_or(if f < 0 { i32::MIN } else { i32::MAX })
    };
    let (x0, y0, x1, y1) = (fixed(p.x, rx), fixed(p.y, ry), fixed(q.x, rx), fixed(q.y, ry));
    if x0 == x1 && y0 == y1 {
        return None;
    }
    let dir = g.code(tx, ty);
    let e =
        if (y0, x0) <= (y1, x1) { Edge { x0, y0, x1, y1, dir } } else { Edge { x0: x1, y0: y1, x1: x0, y1: y0, dir } };
    if hair_box(&e).intersect(&g.need()).is_empty() { None } else { Some(e) }
}

/// 区間 a → b（描く座標系の、[`hair_point`] で丸めた点）を、画素が届きうるタイルごとに切った細い線の区間にして `out` に
/// 渡す（ADR-186 (1)。帯は区間の `|dx| > |dy|` なら x のタイルの列）。選んだタイルごとに [`HAIR_TILE`] を払う（帯ごとに
/// タイルを 1 つは選ぶので、帯の手間もその内）。
pub(crate) fn hair_tile_edges(
    a: Point,
    b: Point,
    g: &HairGrid,
    budget: &Budget<'_>,
    out: &mut dyn FnMut(Edge) -> Result<(), Error>,
) -> Result<(), Error> {
    let major_x = (b.x - a.x).abs() > (b.y - a.y).abs();
    for_tiles(a, b, g, &PLAN_MARGINS, major_x, &mut |t, k0, k1| {
        let mut k = k0;
        while k <= k1 {
            budget.spend(HAIR_TILE)?;
            let (tx, ty) = if major_x { (t, k) } else { (k, t) };
            if let Some(e) = tile_edge(a, b, g, tx, ty) {
                out(e)?;
            }
            k = k.saturating_add(1);
        }
        Ok(())
    })
}

/// 見積もり：区間 a → b を計画が切る辺の数（選ぶタイルの数）の、1 を超える分の上限（ADR-186 (1)）。余白を広くとり
/// （[`WIDE_MARGINS`]。端の延びと丸めの分）、帯をどちらの軸にとっても足りるように両方で数えた大きい方。帯ごとに
/// `cost::OP_STEP` を払う。1 枚の格子は 0。
pub(crate) fn hair_tile_more(a: Point, b: Point, g: &HairGrid, budget: &Budget<'_>) -> Result<u64, Error> {
    if !g.tiled {
        return Ok(0);
    }
    let mut best = 0u64;
    for major_x in [true, false] {
        let mut n = 0u64;
        for_tiles(a, b, g, &WIDE_MARGINS, major_x, &mut |_, k0, k1| {
            budget.spend(crate::cost::OP_STEP)?;
            n = n.saturating_add(u64::try_from(k1.saturating_sub(k0).saturating_add(1)).unwrap_or(0));
            Ok(())
        })?;
        best = best.max(n);
    }
    Ok(best.saturating_sub(1))
}

/// 見積もり：区間を 1 本ずつ見ない `n` 本（要る範囲を 1.1 画素広げた箱の中の長さの和 `len` 以下）の、計画が切る辺の
/// 数の 1 本を超える分の上限 `4n + ⌈len / 100⌉`（ADR-186 (1)）。帯の数は `(X + 2.2) / 254 + 2` 以下、帯ごとのタイルは
/// `(帯の横切る軸の幅 + 4.2) / 254 + 2` 以下、帯の横切る軸の幅の和は `Y + 2.2 × 帯の数` 以下（X・Y は箱の中の部分の
/// 帯の軸と横切る軸の幅。X ≥ Y）なので、1 本の辺の数は `4.07 + (2.03X + Y) / 254 ≤ 4.07 + 長さ / 112` 以下。
pub(crate) fn hair_tile_generic(n: u64, len: f64) -> u64 {
    let l = len / 100.0;
    let up = if l.is_nan() || l >= 1.8e19 {
        u64::MAX
    } else if l <= 0.0 {
        0
    } else {
        l.ceil() as u64
    };
    n.saturating_mul(4).saturating_add(up)
}

/// 見積もり：破線の細い線の区間がタイルを選ぶ数を抑える量（ADR-191）。弦 a → b（描く座標系）が選びうるタイルごとに、
/// 弦のうち、要る範囲を 1.7 広げた箱と、タイルの範囲（画素の床でそのタイルに入る座標。外のタイルは限りがない）を両軸に
/// 2.7 広げた矩形の中の長さを足したものと、タイルの数を返す。計画の区間（弦の部分を端で 0.5 画素まで
/// 延ばして f32 に丸めたもの。丸めは |座標| が [`crate::geom::hairline::HAIR_F32`] 以下だけで 2⁻¹¹ 画素以下）があるタイルを
/// 選ぶなら、延ばす前の部分はそのタイルの矩形にかかる（計画の余白の帯の軸 1.1・横切る軸 2.1 に、延びと丸めの 0.6 を足した
/// 大きい方を両軸にとるので、区間の主軸に依らない）。弦は計画の弦と同じ点（[`crate::plan`] の細い線の数え）。タイルごとに
/// [`HAIR_COVER_TILE`] を払う。
pub(crate) fn hair_tile_cover(a: Point, b: Point, g: &HairGrid, budget: &Budget<'_>) -> Result<(f64, u64), Error> {
    let m = TileMargins { clip: WIDE_MARGINS.clip, band: WIDE_MARGINS.cross, cross: WIDE_MARGINS.cross };
    let major_x = (b.x - a.x).abs() > (b.y - a.y).abs();
    let (mut len, mut n) = (0.0, 0u64);
    for_tiles(a, b, g, &m, major_x, &mut |t, k0, k1| {
        let mut k = k0;
        while k <= k1 {
            budget.spend(HAIR_COVER_TILE)?;
            n = n.saturating_add(1);
            let (tx, ty) = if major_x { (t, k) } else { (k, t) };
            let (x0, x1) = g.reach(tx, &g.x, m.cross, m.clip);
            let (y0, y1) = g.reach(ty, &g.y, m.cross, m.clip);
            if let Some((p, q)) = super::clip_y(a, b, y0, y1).and_then(|(p, q)| super::clip_x(p, q, x0, x1)) {
                len += crate::math::hypot(q.x - p.x, q.y - p.y);
            }
            k = k.saturating_add(1);
        }
        Ok(())
    })?;
    Ok((len, n))
}

/// 選んだタイル 1 つの手間（タイルの箱で切り、固定小数にして、画素の矩形を求める。帯の手間を含む）。
pub(crate) const HAIR_TILE: u64 = 48;

/// [`hair_tile_cover`] がタイル 1 つに払う手間（タイルの矩形を求め、弦を両軸で切り、切った長さを `hypot` で求める。M4 Max の
/// release で 1 つ約 29 ns。前は `cost::OP_STEP` で、破線の細い線の文書の `Tree::estimate` が 2.2 ns／単位になった。ADR-192）。
pub(crate) const HAIR_COVER_TILE: u64 = 32;

/// 区間の画素の外接矩形（端の列と、副軸の 2 画素が届く 1 画素の余白を含み、区間のタイルの中身と交わったもの）。
pub(crate) fn hair_box(e: &Edge) -> PixelBox {
    let floor = |v: i32| super::floor_div(i64::from(v), HAIR_ONE);
    PixelBox {
        x0: floor(e.x0.min(e.x1)).saturating_sub(1),
        y0: floor(e.y0).saturating_sub(1),
        x1: floor(e.x0.max(e.x1)).saturating_add(2),
        y1: floor(e.y1).saturating_add(2),
    }
    .intersect(&tile_interior(e.dir))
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

/// 区間の範囲 `b`（区間のタイルの中身と交わったもの。[`hair_clip`]）の中で回る主軸の列（行）の範囲 `[lo, hi)` と主軸の
/// 向き。範囲の主軸の幅と区間の列の共通部分のうち、副軸の 2 画素のどちらかが範囲の副軸の幅にかかる列だけ（列の中心の
/// 副軸の位置は単調なので、閉じた式で端を求める）。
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

/// 範囲 `b` を区間のタイルの中身に限ったもの（区間はそのタイルの画素だけを置く。ADR-186 (1)）。
fn hair_clip(e: &Edge, b: &PixelBox) -> PixelBox {
    b.intersect(&tile_interior(e.dir))
}

/// 区間が範囲 `b` の中で回る主軸の列の数（描く段の手間と見積もりが同じに数える）。
pub(crate) fn hair_steps(e: &Edge, b: &PixelBox) -> u64 {
    let (_, lo, hi) = hair_range(e, &hair_clip(e, b));
    u64::try_from(hi.saturating_sub(lo)).unwrap_or(0)
}

/// 列 1 つの手間（位置の床の割り算と 2 画素の切り出し。塗りは呼び手が画素ごとに払う）。
pub(crate) const HAIR_STEP: u64 = 8;
/// 区間 1 つの決まった手間（向きと回る範囲を求める）。
pub(crate) const HAIR_SEGMENT: u64 = 64;

/// 区間 `e` の、範囲 `b` とタイルの中身の中の画素を `put(x, y, α)` に渡す（α は 1〜255。主軸の列の順に、副軸の小さい
/// 画素が先）。列の手間を塊ごとに前払いする（[`HAIR_SEGMENT`] は呼び手が払う）。
pub(crate) fn hair_segment(
    e: &Edge,
    b: &PixelBox,
    budget: &Budget<'_>,
    put: &mut dyn FnMut(i64, i64, u8) -> Result<(), Error>,
) -> Result<(), Error> {
    let b = &hair_clip(e, b);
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
