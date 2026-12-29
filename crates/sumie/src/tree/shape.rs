//! CSS の基本の形の clip（`clip-path` の `circle()` など。ADR-130）：要素の文脈で長さを解き（[`resolve_clip_shape`]）、参照の箱で
//! パスを書く（[`write_clip_shape`]）。
//!
//! - % は参照の箱に対して（circle の半径は √(幅² ＋ 高さ²) / √2、角の丸みも箱の幅・高さ）、位置の既定は中央、`right 5px` は
//!   右の端から。closest-side・farthest-side は中心から箱の辺まで
//! - `inset()` は向かい合う辺の和が箱を超えたら比で縮め、角の丸みは CSS の border-radius の縮め（辺の長さ ÷ 隣り合う半径の
//!   和の最小で全部を縮める）。`rect()`・`xywh()` は同じ形の inset に直す
//! - 座標の原点は箱の左上（`path()` はパスの節の変形で動かす）。Chrome と同じ

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::{PathWriter, Point, Rect, Transform};
use crate::mem::{MVec, Plain};
use crate::style::computed::{Axis, Base, Bufs, Computed, Metric, resolve, upright};
use crate::values::shape::{
    LP_AUTO, LP_CLOSEST, LP_FARTHEST, Lp, SHAPE_BOX, SHAPE_CIRCLE, SHAPE_ELLIPSE, SHAPE_INSET, SHAPE_PATH,
    SHAPE_POLYGON, SHAPE_RECT, SHAPE_XYWH, Shape,
};
use crate::values::{Length, MathAt, Unit, Values};
use crate::xml::lex::Span;

/// 要素の clip-path の形（% のほかの長さは px に解いたもの）と、polygon の点の長さを解く文脈。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShapeRec {
    pub(crate) shape: Shape,
    /// 要素の表示の領域（view-box の箱と、点の vw など）
    pub(crate) vp: [f64; 2],
    pub(crate) font_size: f64,
    pub(crate) line_height: f64,
    /// 宣言の置き場（polygon の点・path の文字列を読み直す）
    pub(crate) src: u8,
    pub(crate) has_vp: u8,
    /// 宣言した要素が縦書きか（polygon の点の `vi`・`vb` の向き）
    pub(crate) vertical: u8,
    pub(crate) pad: [u8; 5],
}

impl Plain for ShapeRec {}

/// 長さを px に解く（% と単位のない 0 はそのまま。`font` は宣言した要素の文字の大きさ・行の高さ・縦書きか。解けなければ None）。
fn fix(l: Length, font: (f64, f64, u8), base: &Base, axis: Axis) -> Option<Length> {
    match l.unit {
        Unit::Percent | Unit::None => Some(l),
        _ => resolve(upright(l, font.2), font.0, font.1, base, axis).map(|v| Length::new(v, Unit::Px)),
    }
}

/// 要素の clip-path の形を読み、% のほかの長さを要素の文脈で解く（読めない値・解けない長さは None：描かない）。
pub(crate) fn resolve_clip_shape(
    bufs: &Bufs<'_>,
    c: &Computed,
    base: &Base,
    budget: &Budget<'_>,
) -> Result<Option<ShapeRec>, Error> {
    let d = c.clip_shape;
    if d.set == 0 {
        return Ok(None);
    }
    // em・vi などは宣言した要素の文字の大きさと書字の向きで（inherit は親の値：Chrome と同じ）
    let font = (d.font_size, d.line_height, d.vertical);
    // 数学の関数の割合の基準（参照の箱）はまだ決まらないので、ここでは形と、長さが解けるかだけを見る
    let Some(sh) = fixed_shape(bufs.of(d.src), d.span, font, base, (100.0, 100.0), budget)? else { return Ok(None) };
    let (vw, vh, has_vp) = match base.viewport {
        Some((w, h)) => (w, h, 1),
        None => (0.0, 0.0, 0),
    };
    Ok(Some(ShapeRec {
        shape: sh,
        vp: [vw, vh],
        font_size: d.font_size,
        line_height: d.line_height,
        src: d.src,
        has_vp,
        vertical: d.vertical,
        pad: [0; 5],
    }))
}

/// 値 `buf` の `span` の形を読み、% のほかの長さを解く（数学の関数は、参照の箱の幅と高さ `sides` で計算する）。
fn fixed_shape(
    buf: &[u8],
    span: Span,
    font: (f64, f64, u8),
    base: &Base,
    sides: (f64, f64),
    budget: &Budget<'_>,
) -> Result<Option<Shape>, Error> {
    let metric = Metric { font: font.0, line: font.1, vertical: font.2, base };
    let unit_px = |v, unit| metric.unit_px(v, unit);
    let math_at = MathAt { px: &unit_px, basis: None, numbers: false };
    let cx = crate::values::shape::ShapeCx { math_at, sides };
    let Some(mut sh) = crate::values::shape::read_clip_shape(buf, span, &cx, budget)? else { return Ok(None) };
    let axes: [Axis; 4] = match sh.kind {
        SHAPE_CIRCLE => [Axis::Diag; 4],
        SHAPE_ELLIPSE | SHAPE_XYWH => [Axis::X, Axis::Y, Axis::X, Axis::Y],
        _ => [Axis::Y, Axis::X, Axis::Y, Axis::X],
    };
    let mut ok = true;
    let mut lp = |p: &mut Lp, axis: Axis| {
        if p.kind == crate::values::shape::LP_LEN {
            match fix(p.len, font, base, axis) {
                Some(l) => p.len = l,
                None => ok = false,
            }
        }
    };
    for (p, axis) in sh.v.iter_mut().zip(axes) {
        lp(p, axis);
    }
    let [ax, ay] = &mut sh.at;
    lp(ax, Axis::X);
    lp(ay, Axis::Y);
    for (k, r) in sh.radii.iter_mut().enumerate() {
        match fix(*r, font, base, if k < 4 { Axis::X } else { Axis::Y }) {
            Some(l) => *r = l,
            None => ok = false,
        }
    }
    if !ok {
        return Ok(None);
    }
    // polygon の点の長さも解けるか（解けなければ描かない。ほかの形と同じ）
    if sh.kind == SHAPE_POLYGON {
        let budget = budget_ref(budget);
        let mut vals = Values::new(buf, sh.list, budget).with_math(MathAt { basis: Some(100.0), ..math_at });
        loop {
            budget.spend(cost::OP_STEP)?;
            let (Some(lx), Some(ly)) = (vals.length(false)?, vals.length(false)?) else { break };
            if fix(lx, font, base, Axis::X).is_none() || fix(ly, font, base, Axis::Y).is_none() {
                return Ok(None);
            }
            if !vals.eat(crate::css::lex::Kind::Comma)? {
                break;
            }
        }
    }
    Ok(Some(sh))
}

/// 解いた長さ（% は `basis` に対して）。
fn px(l: Length, basis: f64) -> f64 {
    match l.unit {
        Unit::Percent => l.value / 100.0 * basis,
        _ => l.value,
    }
}

/// 形のパスを参照の箱 `rbox` で書き、パスの節の変形（`path()` は箱の左上へ動かす。ほかは恒等）を返す。`buf` は宣言の置き場、
/// `base` は polygon の点の長さを解く文脈（表示の領域と文字の大きさは `rec` のもの）。
pub(crate) fn write_clip_shape(
    rec: &ShapeRec,
    buf: &[u8],
    rbox: Rect,
    base: &Base,
    w: &mut PathWriter<'_, '_>,
    budget: &Budget<'_>,
) -> Result<Transform, Error> {
    let budget = budget_ref(budget);
    let font = (rec.font_size, rec.line_height, rec.vertical);
    let r = if rbox.is_empty() || ![rbox.x0, rbox.y0, rbox.x1, rbox.y1].iter().all(|v| v.is_finite()) {
        Rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 }
    } else {
        rbox
    };
    let (x0, y0, bw, bh) = (r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0);
    // 数学の関数のある形は、参照の箱が決まったので読み直す（形は前に確かめた）
    let again =
        if rec.shape.computed != 0 { fixed_shape(buf, rec.shape.list, font, base, (bw, bh), budget)? } else { None };
    let sh = again.as_ref().unwrap_or(&rec.shape);
    let v = |k: usize| sh.v.get(k).copied().unwrap_or(Lp { kind: LP_AUTO, ..Lp::ZERO });
    match sh.kind {
        SHAPE_CIRCLE | SHAPE_ELLIPSE => {
            let [ax, ay] = sh.at;
            let cx = x0 + if ax.end != 0 { bw - px(ax.len, bw) } else { px(ax.len, bw) };
            let cy = y0 + if ay.end != 0 { bh - px(ay.len, bh) } else { px(ay.len, bh) };
            let (dl, dr, dt, db) = ((cx - r.x0).abs(), (r.x1 - cx).abs(), (cy - r.y0).abs(), (r.y1 - cy).abs());
            let side = |p: Lp, near: f64, far: f64, basis: f64| match p.kind {
                LP_CLOSEST => near,
                LP_FARTHEST => far,
                _ => px(p.len, basis),
            };
            let (rx, ry) = if sh.kind == SHAPE_CIRCLE {
                let near = crate::math::min(crate::math::min(dl, dr), crate::math::min(dt, db));
                let far = crate::math::max(crate::math::max(dl, dr), crate::math::max(dt, db));
                let diag = crate::values::shape::diagonal(bw, bh);
                let rr = side(v(0), near, far, diag);
                (rr, rr)
            } else {
                (
                    side(v(0), crate::math::min(dl, dr), crate::math::max(dl, dr), bw),
                    side(v(1), crate::math::min(dt, db), crate::math::max(dt, db), bh),
                )
            };
            crate::geom::ellipse(w, cx, cy, rx, ry)?;
            Ok(Transform::IDENTITY)
        }
        SHAPE_BOX | SHAPE_INSET | SHAPE_RECT | SHAPE_XYWH => {
            // 上・右・下・左の内側への量
            let len = |k: usize, basis: f64| px(v(k).len, basis);
            let (mut t, mut rt, mut b, mut l) = match sh.kind {
                SHAPE_BOX => (0.0, 0.0, 0.0, 0.0),
                SHAPE_INSET => (len(0, bh), len(1, bw), len(2, bh), len(3, bw)),
                SHAPE_RECT => {
                    let edge =
                        |k: usize, basis: f64, auto: f64| if v(k).kind == LP_AUTO { auto } else { len(k, basis) };
                    let (top, right, bottom, left) =
                        (edge(0, bh, 0.0), edge(1, bw, bw), edge(2, bh, bh), edge(3, bw, 0.0));
                    (top, bw - right, bh - bottom, left)
                }
                _ => {
                    let (x, y, ww, hh) = (len(0, bw), len(1, bh), len(2, bw), len(3, bh));
                    (y, bw - x - ww, bh - y - hh, x)
                }
            };
            // 向かい合う和が箱を超えたら比で縮める
            if l + rt > bw && l + rt > 0.0 {
                let f = bw / (l + rt);
                (l, rt) = (l * f, rt * f);
            }
            if t + b > bh && t + b > 0.0 {
                let f = bh / (t + b);
                (t, b) = (t * f, b * f);
            }
            let (rw, rh) = (bw - l - rt, bh - t - b);
            let mut radii = [0.0f64; 8];
            if sh.round != 0 {
                for (k, (out, rl)) in radii.iter_mut().zip(sh.radii).enumerate() {
                    *out = px(rl, if k < 4 { bw } else { bh });
                }
                shrink(&mut radii, rw, rh);
            }
            crate::geom::round_rect(w, x0 + l, y0 + t, rw, rh, radii)?;
            Ok(Transform::IDENTITY)
        }
        SHAPE_POLYGON => {
            let metric = Metric { font: font.0, line: font.1, vertical: font.2, base };
            let unit_px = |v, unit| metric.unit_px(v, unit);
            let math_at = MathAt { px: &unit_px, basis: Some(bw), numbers: false };
            let mut vals = Values::new(buf, sh.list, budget).with_math(math_at);
            let resolve_pt = |l: Length, basis: f64, axis: Axis| -> f64 {
                match l.unit {
                    Unit::Percent | Unit::None => px(l, basis),
                    _ => resolve(upright(l, rec.vertical), rec.font_size, rec.line_height, base, axis).unwrap_or(0.0),
                }
            };
            let mut first = true;
            loop {
                budget.spend(cost::OP_STEP)?;
                vals.percents_of(Some(bw));
                let Some(lx) = vals.length(false)? else { break };
                vals.percents_of(Some(bh));
                let Some(ly) = vals.length(false)? else { break };
                let p = Point::new(x0 + resolve_pt(lx, bw, Axis::X), y0 + resolve_pt(ly, bh, Axis::Y));
                if first {
                    w.move_to(p)?;
                    first = false;
                } else {
                    w.line_to(p)?;
                }
                if !vals.eat(crate::css::lex::Kind::Comma)? {
                    break;
                }
            }
            if !first {
                w.close()?;
            }
            Ok(Transform::IDENTITY)
        }
        SHAPE_PATH => {
            path_text(buf, sh, budget, |text| crate::values::path::path_data(text, w, budget).map(|_| ()))?;
            Ok(Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: x0, f: y0 })
        }
        _ => Ok(Transform::IDENTITY),
    }
}

/// CSS の border-radius の縮め（辺の長さ ÷ 隣り合う半径の和の最小が 1 未満なら、全部をその比で縮める）。
fn shrink(radii: &mut [f64; 8], w: f64, h: f64) {
    let [a, b, c, d, e, f, g, k] = *radii;
    let mut m = 1.0f64;
    for (side, sum) in [(w, a + b), (w, d + c), (h, e + k), (h, f + g)] {
        if sum > 0.0 && side / sum < m {
            m = side / sum;
        }
    }
    if m < 1.0 {
        let m = crate::math::max(m, 0.0);
        for x in radii.iter_mut() {
            *x *= m;
        }
    }
}

/// path の文字列の中身（escape を解いたもの）で `f` を呼ぶ。
fn path_text(
    buf: &[u8],
    sh: &Shape,
    budget: &Budget<'_>,
    f: impl FnOnce(&[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    if sh.escaped != 0 {
        let mut text: MVec<'_, u8> = MVec::new(budget);
        for ch in crate::css::lex::decode_string(buf, sh.list, budget) {
            let (b, k) = crate::css::select::utf8_pub(ch?);
            text.append_slice(b.get(..k).unwrap_or(&[]))?;
        }
        f(text.as_slice())
    } else {
        f(sh.list.of(buf))
    }
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}
