//! pattern のタイル（M3 の C4。ADR-114 (3)・ADR-113 (5)・ADR-148）。
//!
//! タイルは描く座標系の解像度の格子で描く：格子の辺はタイルの辺 × 描く変形（節 → 描く座標 × タイル → 節）の線形の部分の列の
//! 長さを切り上げ（面積が 2048² を超えれば縦横を同じ比で縮めてから。Chrome と同じ丸めの f32 で。ADR-152・ADR-153）、中身は格子に
//! 合うように引き伸ばして描く。同じ型紙・同じ格子の変形・同じ大きさのタイルは共有する。タイルの画素は窓（格子の座標の、塗る項目が
//! 使う区間）に抑える：参照が 1 つ（同じ節で格子への写しも同じ参照は 1 つ。ADR-150。空の箱の参照は数えない。ADR-151）ならその
//! 項目の画素の箱を格子に戻した区間、2 つ以上なら全体（見積もりの節の箱は計画の項目の箱を含むので、見積もりの窓 ⊇ 計画の窓）。
//! 窓が格子の端をまたぐ軸は全体にする（窓はいつも格子の中の 1 つの矩形で、中身を描くのは 1 度。端で分けて描くと、辺の行・層・
//! filter の中身を切れ端の数だけ描き直し、見積もりも分かれうる窓のすべてでその数だけ要る。ADR-218）。格子の座標が大きすぎて、窓の
//! 1 画素の余白が丸めで足りなくなりうる軸（[`REACH_MAX`]）も全体にする。窓は値に効かない（タイルの画素は格子の位置と中身だけで
//! 決まる：範囲の描画と同じ）。

use crate::geom::{Point, Transform};
use crate::mem::Plain;
use crate::raster::PixelBox;
use crate::tree::PaintRec;

/// 格子の面積の上限（Chrome と同じ。ADR-114 (3)）。
pub(crate) const TILE_AREA_MAX: f64 = 2048.0 * 2048.0;

/// タイルの格子（中身 → 格子・描く座標 → 格子の変形と、格子の幅・高さ）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Grid {
    pub(crate) g: Transform,
    pub(crate) inv: Transform,
    pub(crate) w: u32,
    pub(crate) h: u32,
}

/// 描く変形 `t`（節 → 描く座標）の pattern の塗り `rec` の格子（描けない形は None）。
pub(crate) fn grid_of(rec: &PaintRec, t: &Transform) -> Option<Grid> {
    let tt = t.then(&rec.to_node);
    let (tw, th) = (rec.tile[0], rec.tile[1]);
    if !(tw > 0.0 && th > 0.0) {
        return None;
    }
    let (w, h) = match grid_side_f32(&linear_f32(t, &rec.to_node), tw, th) {
        Some(wh) => wh,
        None => grid_side_f64(&tt, tw, th)?,
    };
    if !(w <= f64::from(u32::MAX) && h <= f64::from(u32::MAX)) {
        return None;
    }
    let s = Transform { a: w / tw, b: 0.0, c: 0.0, d: h / th, e: 0.0, f: 0.0 };
    let [a, b, c, d, e, f] = rec.geom;
    let g = s.then(&Transform { a, b, c, d, e, f });
    let inv = s.then(&tt.invert()?);
    (g.finite() && inv.finite()).then_some(Grid { g, inv, w: w as u32, h: h as u32 })
}

/// 描く変形 `t` × タイル → 節の変形 `n` の線形の部分の 4 項（a・b・c・d）を Chrome と同じ丸めで求める：どちらの因子も f32 に
/// 丸め、項ごとに倍精度で掛けて足し（f32 どうしの積は倍精度でちょうど）、f32 に丸める（倍率の組み合わせ（viewBox ×
/// patternTransform・入れ子・要素の変形）でも Chrome の格子と同じ辺になる。ADR-153）。
fn linear_f32(t: &Transform, n: &Transform) -> [f32; 4] {
    let f = |v: f64| f64::from(v as f32);
    let (ta, tb, tc, td) = (f(t.a), f(t.b), f(t.c), f(t.d));
    let (na, nb, nc, nd) = (f(n.a), f(n.b), f(n.c), f(n.d));
    [(ta * na + tc * nb) as f32, (tb * na + td * nb) as f32, (ta * nc + tc * nd) as f32, (tb * nc + td * nd) as f32]
}

/// 格子の辺（最小 1）を f32 で求める（Chrome の格子と同じ丸め：線形の部分の 4 項 `m`（[`linear_f32`]）とタイルの辺を f32 にし、
/// 列の長さ（2 乗の和の平方根）・辺の長さ・面積・縮めの比・切り上げを f32 で。実数の積がちょうど整数になる辺で f64 と 1 違いうる。
/// ADR-152・ADR-153）。f32 で上か下にあふれる（面積が無限、列の長さか辺の長さが 0）か描けない形なら None（f64 で求め直す）。
fn grid_side_f32(m: &[f32; 4], tw: f64, th: f64) -> Option<(f64, f64)> {
    let f = |v: f64| v as f32;
    let [a, b, c, d] = *m;
    let sx = (a * a + b * b).sqrt();
    let sy = (c * c + d * d).sqrt();
    let (mut fw, mut fh) = (sx * f(tw), sy * f(th));
    let area = fw * fh;
    if !(fw > 0.0 && fh > 0.0 && area.is_finite()) {
        return None;
    }
    let max = TILE_AREA_MAX as f32;
    if area > max {
        let k = (max / area).sqrt();
        fw *= k;
        fh *= k;
    }
    let side = |v: f32| {
        let c = f64::from(v.ceil());
        if c >= 1.0 { c } else { 1.0 }
    };
    Some((side(fw), side(fh)))
}

/// 格子の辺（最小 1）を f64 で求める（f32 であふれる大きさの変形だけ）。
fn grid_side_f64(tt: &Transform, tw: f64, th: f64) -> Option<(f64, f64)> {
    let sx = crate::math::hypot(tt.a, tt.b);
    let sy = crate::math::hypot(tt.c, tt.d);
    let (mut fw, mut fh) = (tw * sx, th * sy);
    if !(fw > 0.0 && fh > 0.0 && fw.is_finite() && fh.is_finite()) {
        return None;
    }
    let area = fw * fh;
    if area > TILE_AREA_MAX {
        let k = (TILE_AREA_MAX / area).sqrt();
        fw *= k;
        fh *= k;
    }
    let (cw, ch) = (fw.ceil(), fh.ceil());
    Some((if cw >= 1.0 { cw } else { 1.0 }, if ch >= 1.0 { ch } else { 1.0 }))
}

/// タイルの鍵（型紙・格子の大きさ・中身 → 格子の変形の 6 項のビット）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TileKey {
    pub(crate) template: u32,
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) pad: u32,
    pub(crate) g: [u64; 6],
}

impl Plain for TileKey {}

impl TileKey {
    pub(crate) fn of(template: u32, grid: &Grid) -> TileKey {
        let t = grid.g;
        TileKey {
            template,
            w: grid.w,
            h: grid.h,
            pad: 0,
            g: [t.a.to_bits(), t.b.to_bits(), t.c.to_bits(), t.d.to_bits(), t.e.to_bits(), t.f.to_bits()],
        }
    }
}

/// 計画のタイル。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanTile {
    /// 中身 → 格子の変形
    pub(crate) g: Transform,
    /// ただ 1 つの参照の、描く座標 → 格子の変形（同じ節の塗りと線でも `to_node` の平行移動が違えば違う。窓の元。ADR-150）
    pub(crate) ref_inv: Transform,
    /// 格子の幅・高さ
    pub(crate) w: u32,
    pub(crate) h: u32,
    /// 中身の型紙（[`crate::tree::Tree::templates`]）
    pub(crate) template: u32,
    /// 参照の数（2 つ以上なら窓は全体。同じ節で格子への写しがビット単位で同じ参照は 1 つ。空の箱の参照は数えない）と、ただ 1 つの
    /// 参照の節と画素の箱（窓の元）
    pub(crate) refs: u32,
    pub(crate) pad: u32,
    /// ただ 1 つの参照の目印（仕事の番号 × 2³² ＋ 節の番号）
    pub(crate) ref_node: u64,
    pub(crate) ref_box: [i64; 4],
    /// 窓（格子の座標：横の始めと幅、縦の始めと高さ。格子の中の矩形：端をまたがない）
    pub(crate) win: [u32; 4],
    /// 中身の項目の範囲（[`crate::plan::Plan`] の項目の始めと数）
    pub(crate) items: [u32; 2],
    /// 画素の置き場の位置（バイト。窓の幅 × 高さ × 4）
    pub(crate) px: u64,
}

impl Plain for PlanTile {}

impl PlanTile {
    /// 窓の画素の置き場のバイト数（窓の幅 × 高さ × 4）。
    pub(crate) fn bytes(&self) -> u64 {
        u64::from(self.win[1]).saturating_mul(u64::from(self.win[3])).saturating_mul(4)
    }
}

/// タイルの依存の辺（外のタイルの中身が内のタイルを使う。内を先に描く）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TileDep {
    pub(crate) outer: u32,
    pub(crate) inner: u32,
}

impl Plain for TileDep {}

/// 窓を使う区間に抑える、格子の座標の大きさの上限（写す式の 2 つの積と平行移動の絶対値の和）。これより小さければ、箱の角と標本の
/// 点を写す丸めは 1 点あたり 3 × 2⁻⁵³ × 2⁴⁸ = 3/32 以下（積・積の和・平行移動の和の 3 度）で、両方を合わせても 1/2 に満たない
/// ので、標本の 4 点は 1 画素の余白の内に入る。2⁵³ を超えると余白そのものが消え、窓の外（透明）を読んで絵が窓に依っていた
/// （ADR-218 (1)）。
const REACH_MAX: f64 = (1u64 << 48) as f64;

/// 1 つの軸の弧（始め・長さ）を、画素の箱を格子に写した区間 [lo, hi] から求める（双線形の隣の 1 画素ずつ広げる。長さが
/// 格子の辺以上か、格子の端をまたぐなら全体：弧は格子の中で 1 続き）。
fn arc(lo: f64, hi: f64, n: u32) -> (u32, u32) {
    let full = (0, n);
    if !(lo.is_finite() && hi.is_finite()) || n == 0 {
        return full;
    }
    let a = lo.floor() - 1.0;
    let b = hi.ceil() + 1.0;
    let len = b - a;
    if len.is_nan() || len >= f64::from(n) {
        return full;
    }
    let nf = f64::from(n);
    let start = a - nf * (a / nf).floor();
    let start = if start >= 0.0 && start < nf { start as u32 } else { 0 };
    let len = len as u32;
    if u64::from(start).saturating_add(u64::from(len)) > u64::from(n) { full } else { (start, len) }
}

/// 描く座標の画素の箱 `b` を、描く座標 → 格子の変形 `inv` で格子に写した窓（参照が 1 つのとき。空の箱は空の窓：描く画素が
/// ない。写した座標が大きすぎる軸は全体）。外の箱の窓は内の箱の窓を含む（区間も座標の大きさも、箱を広げて小さくならない）。
pub(crate) fn window_of(b: &PixelBox, inv: &Transform, w: u32, h: u32) -> [u32; 4] {
    if b.is_empty() {
        return [0, 0, 0, 0];
    }
    let (mut lo_x, mut hi_x, mut lo_y, mut hi_y) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for (x, y) in [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)] {
        let p = inv.apply(Point::new(x as f64, y as f64));
        lo_x = crate::math::min(lo_x, p.x);
        hi_x = crate::math::max(hi_x, p.x);
        lo_y = crate::math::min(lo_y, p.y);
        hi_y = crate::math::max(hi_y, p.y);
    }
    let side = |p: i64, q: i64| p.unsigned_abs().max(q.unsigned_abs()) as f64;
    let (mx, my) = (side(b.x0, b.x1), side(b.y0, b.y1));
    // 打ち消し合って小さくなる座標でも、丸めは途中の項の大きさで決まる（NaN は全体）
    let near = |p: f64, q: f64, r: f64| p.abs() * mx + q.abs() * my + r.abs() < REACH_MAX;
    let (x0, ww) = if near(inv.a, inv.c, inv.e) { arc(lo_x, hi_x, w) } else { (0, w) };
    let (y0, wh) = if near(inv.b, inv.d, inv.f) { arc(lo_y, hi_y, h) } else { (0, h) };
    [x0, ww, y0, wh]
}

/// 実数の重みの双線形で窓の画素を写す（格子の座標 `u`・`v` は画素の左上が整数。端は繰り返し、窓の外は透明）。乗算済みの
/// 8 ビットの 4 点を混ぜた実数の値を返す。
pub(crate) fn sample(t: &PlanTile, px: &[u8], u: f64, v: f64) -> [f64; 4] {
    let (u, v) = (u - 0.5, v - 0.5);
    let (x0, y0) = (u.floor(), v.floor());
    let (fx, fy) = (u - x0, v - y0);
    let (w, h) = (i64::from(t.w), i64::from(t.h));
    if w <= 0 || h <= 0 || !(x0.is_finite() && y0.is_finite()) {
        return [0.0; 4];
    }
    let wrap = |a: f64, n: i64| -> i64 {
        let n_f = n as f64;
        let r = a - n_f * (a / n_f).floor();
        let r = r as i64;
        if r >= 0 && r < n { r } else { 0 }
    };
    let (bx, by) = (wrap(x0, w), wrap(y0, h));
    let ww = usize::try_from(t.win[1]).unwrap_or(0);
    let at = |xi: i64, yi: i64| -> [f64; 4] {
        let dx = xi.saturating_sub(i64::from(t.win[0])).checked_rem_euclid(w).unwrap_or(0);
        let dy = yi.saturating_sub(i64::from(t.win[2])).checked_rem_euclid(h).unwrap_or(0);
        if dx >= i64::from(t.win[1]) || dy >= i64::from(t.win[3]) {
            return [0.0; 4];
        }
        let i = usize::try_from(dy)
            .unwrap_or(0)
            .saturating_mul(ww)
            .saturating_add(usize::try_from(dx).unwrap_or(0))
            .saturating_mul(4)
            .saturating_add(usize::try_from(t.px).unwrap_or(usize::MAX));
        match px.get(i..i.saturating_add(4)) {
            Some(&[r, g, b, a]) => [f64::from(r), f64::from(g), f64::from(b), f64::from(a)],
            _ => [0.0; 4],
        }
    };
    let mut out = [0.0f64; 4];
    for (dx, dy, wgt) in
        [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)]
    {
        let p = at(bx.saturating_add(dx), by.saturating_add(dy));
        for (o, c) in out.iter_mut().zip(p) {
            *o += c * wgt;
        }
    }
    out
}

#[cfg(test)]
mod tests;

/// pattern の塗りの画素 (`x`, `y`) の乗算済みの色（タイルの窓を実数の重みの双線形で写し、塗りの不透明度を掛けて四捨五入。
/// ディザなし）。
pub(crate) fn shade(sh: &crate::paint::grad::Shader, tiles: &[PlanTile], px: &[u8], x: i64, y: i64) -> Option<[u8; 4]> {
    let t = tiles.get(sh.stops[0] as usize)?;
    let p = sh.inv.apply(Point::new(x as f64 + 0.5, y as f64 + 0.5));
    if !(p.x.is_finite() && p.y.is_finite()) {
        return None;
    }
    let s = sample(t, px, p.x, p.y);
    let a = f64::from(sh.alpha8) / 255.0 * sh.opacity;
    let q = |v: f64| crate::math::clamp((v * a).round(), 0.0, 255.0);
    let out_a = q(s[3]);
    let c = |v: f64| crate::math::min(q(v), out_a) as u8;
    Some([c(s[0]), c(s[1]), c(s[2]), out_a as u8])
}

/// タイルを描く順（内のタイルが先：依存の辺の後順。明示の積み上げ）。`deps` は外のタイルの番号の順。
pub(crate) fn order<'b>(
    n: usize,
    deps: &[TileDep],
    budget: &'b crate::budget::Budget<'b>,
) -> Result<crate::mem::MVec<'b, u32>, crate::error::Error> {
    use crate::mem::MVec;
    let mut out: MVec<'b, u32> = MVec::with_capacity(budget, n)?;
    let mut seen: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
    seen.resize_to(n, 0)?;
    // 積み上げの 1 段：タイルと、次に見る辺の位置
    let mut stack: MVec<'_, TileDep> = MVec::new(budget);
    for root in 0..n {
        budget.spend(crate::cost::OP_STEP)?;
        if seen.as_slice().get(root).copied() != Some(0) {
            continue;
        }
        let r = u32::try_from(root).map_err(|_| budget.too_large())?;
        if let Some(x) = seen.as_mut_slice().get_mut(root) {
            *x = 1;
        }
        let first = crate::mem::lower_bound_try(budget, deps, |d| Ok(d.outer < r))?;
        stack.push(TileDep { outer: r, inner: u32::try_from(first).map_err(|_| budget.too_large())? })?;
        while let Some(top) = stack.as_slice().last().copied() {
            budget.spend(crate::cost::OP_STEP)?;
            let at = top.inner as usize;
            match deps.get(at).filter(|d| d.outer == top.outer) {
                Some(d) => {
                    if let Some(x) = stack.as_mut_slice().last_mut() {
                        x.inner = x.inner.saturating_add(1);
                    }
                    let child = d.inner as usize;
                    if seen.as_slice().get(child).copied() == Some(0) {
                        if let Some(x) = seen.as_mut_slice().get_mut(child) {
                            *x = 1;
                        }
                        let first = crate::mem::lower_bound_try(budget, deps, |e| Ok(e.outer < d.inner))?;
                        stack.push(TileDep {
                            outer: d.inner,
                            inner: u32::try_from(first).map_err(|_| budget.too_large())?,
                        })?;
                    }
                }
                None => {
                    stack.pop();
                    out.push(top.outer)?;
                }
            }
        }
    }
    Ok(out)
}

/// タイルに参照を 1 つ足す（`node` の画素の箱 `b`、描く座標 → 格子の変形 `inv`）。空の箱の参照（キャンバスや格子の外：描く画素が
/// ない）は数えない。同じ節で `inv` がビット単位で同じ参照は箱を合わせて窓を求め直し、それ以外の参照が来れば窓は全体（同じ鍵でも
/// 塗りと線の `to_node` の平行移動が違えば `inv` が違う。ADR-150・ADR-151）。見積もりは節の箱（計画の項目の箱を含む：計画の空で
/// ない箱は見積もりでも空でない）で同じに足すので、見積もりの窓 ⊇ 計画の窓。
pub(crate) fn add_ref(t: &mut PlanTile, node: u64, b: &PixelBox, inv: &Transform) {
    if b.is_empty() {
        return;
    }
    if t.refs == 0 {
        t.refs = 1;
        t.ref_node = node;
        t.ref_inv = *inv;
        t.ref_box = [b.x0, b.y0, b.x1, b.y1];
        t.win = window_of(b, inv, t.w, t.h);
    } else if t.refs == 1 && t.ref_node == node && same_bits(&t.ref_inv, inv) {
        let prev = PixelBox { x0: t.ref_box[0], y0: t.ref_box[1], x1: t.ref_box[2], y1: t.ref_box[3] };
        let u = prev.union(b);
        t.ref_box = [u.x0, u.y0, u.x1, u.y1];
        t.win = window_of(&u, inv, t.w, t.h);
    } else {
        t.refs = t.refs.saturating_add(1);
        t.win = [0, t.w, 0, t.h];
    }
}

/// 2 つの変形の 6 項がビット単位で同じか。
fn same_bits(a: &Transform, b: &Transform) -> bool {
    [a.a, a.b, a.c, a.d, a.e, a.f].iter().zip([b.a, b.b, b.c, b.d, b.e, b.f]).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// 参照の目印（仕事 `job`（描く木は 0、タイル k の中身は k ＋ 1）と節）。
pub(crate) fn ref_id(job: Option<usize>, node: u32) -> u64 {
    let j = job.map_or(0u64, |k| (k as u64).saturating_add(1));
    j.checked_shl(32).unwrap_or(u64::MAX) | u64::from(node)
}

/// 新しいタイル（参照 1 つ。空の箱なら参照 0 で窓も空）。
pub(crate) fn new_tile(grid: &Grid, template: u32, node: u64, b: &PixelBox) -> PlanTile {
    let mut t = PlanTile {
        g: grid.g,
        ref_inv: grid.inv,
        w: grid.w,
        h: grid.h,
        template,
        refs: 0,
        pad: 0,
        ref_node: node,
        ref_box: [0; 4],
        win: [0, 0, 0, 0],
        items: [0, 0],
        px: 0,
    };
    add_ref(&mut t, node, b, &grid.inv);
    t
}
