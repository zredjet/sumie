//! marker（M3 の C5。ADR-114 (7)(8)・ADR-87 (3)・ADR-156）。
//!
//! marker の中身は marker の要素ごとに 1 度だけ型紙にし（中身の座標系は viewBox の座標）、計画が付けた節の頂点ごとに
//! translate(頂点) · rotate(向き) · scale(stroke-width) · [`MarkerRec::content`] の変形で描く。箱の切り取り（overflow が
//! hidden か scroll のとき、markerWidth × markerHeight の表示の領域）は画素の中心で切る（反エイリアスなし。Chrome と同じ）。

use crate::budget::Budget;
use crate::doc::Document;
use crate::doc::walk::WalkItem;
use crate::error::Error;
use crate::geom::{PathRef, PathSeg, Point, Rect, Transform};
use crate::mem::{MVec, Plain};
use crate::style::computed::{Axis, Base};
use crate::tree::{MarkerRec, ORIENT_ANGLE, ORIENT_AUTO, ORIENT_AUTO_REVERSE};
use crate::values::Values;
use crate::xml::NS_NONE;
use crate::xml::lex::Span;

/// marker の要素の属性を読む（`template` は中身の型紙の番号、`base` は要素のいる所の長さの文脈）。箱で切るなら、中身の座標系の
/// 切り取りの矩形も返す。
pub(crate) fn marker_root(
    d: &Document<'_>,
    item: &WalkItem,
    base: &Base,
    template: u32,
    budget: &Budget<'_>,
) -> Result<(MarkerRec, Option<Rect>), Error> {
    let doc = &d.xml;
    let input = d.input;
    let c = &item.computed;
    let mut rec = MarkerRec {
        content: Transform::IDENTITY,
        angle: 0.0,
        template,
        node: item.node,
        orient: ORIENT_ANGLE,
        stroke_units: 1,
        ok: 0,
        pad: [0; 5],
    };
    let Some(n) = doc.node(item.node) else { return Ok((rec, None)) };
    // markerWidth・markerHeight（既定 3。0 以下は描かない。解けない % は既定）
    let side = |name: &[u8], axis: Axis| -> Result<f64, Error> {
        Ok(match crate::doc::walk::attr_len(doc, input, n, name, c, base, axis, budget)? {
            Some(Some(v)) => v,
            _ => 3.0,
        })
    };
    let (mw, mh) = (side(b"markerWidth", Axis::X)?, side(b"markerHeight", Axis::Y)?);
    // markerUnits（既定 strokeWidth）
    if let Some(v) = doc.attr(input, n, NS_NONE, b"markerUnits", budget)?
        && v.trim_ascii() == b"userSpaceOnUse"
    {
        rec.stroke_units = 0;
    }
    // orient（auto・auto-start-reverse・角度。単位のない数は度。壊れた値は 0）
    if let Some(v) = doc.attr(input, n, NS_NONE, b"orient", budget)? {
        let t = v.trim_ascii();
        if t == b"auto" {
            rec.orient = ORIENT_AUTO;
        } else if t == b"auto-start-reverse" {
            rec.orient = ORIENT_AUTO_REVERSE;
        } else {
            let mut vals = Values::new(v, Span::new(0, v.len()), budget);
            if let Some(deg) = vals.angle(true)?
                && vals.at_end()?
                && deg.is_finite()
            {
                rec.angle = deg * crate::math::DEG_TO_RAD;
            }
        }
    }
    if !(mw > 0.0 && mh > 0.0 && mw.is_finite() && mh.is_finite()) {
        return Ok((rec, None));
    }
    // viewBox → 表示の領域（0, 0, markerWidth, markerHeight）
    let view_box = crate::doc::walk::view_box_of(doc, input, n, budget)?;
    let vbt = match view_box {
        Some((vb, aspect)) => match crate::values::view_box_transform(&vb, aspect, mw, mh) {
            Some(t) => t,
            None => return Ok((rec, None)),
        },
        None => Transform::IDENTITY,
    };
    // refX・refY（viewBox の座標。SVG 2 の言葉 left・center・right などは Chrome が読まないので壊れた値と同じ 0。C5 の照らし）
    let refv = |name: &[u8], axis: Axis| -> Result<f64, Error> {
        Ok(match crate::doc::walk::attr_len(doc, input, n, name, c, base, axis, budget)? {
            Some(Some(v)) => v,
            _ => 0.0,
        })
    };
    let rx = refv(b"refX", Axis::X)?;
    let ry = refv(b"refY", Axis::Y)?;
    let r = vbt.apply(Point::new(rx, ry));
    let content = Transform { e: -r.x, f: -r.y, ..Transform::IDENTITY }.then(&vbt);
    if !(content.finite() && r.x.is_finite() && r.y.is_finite()) {
        return Ok((rec, None));
    }
    rec.content = content;
    rec.ok = 1;
    // 箱の切り取り：表示の領域を中身の座標系へ戻した矩形
    let clip = if item.clips {
        match vbt.invert() {
            Some(inv) => {
                let b = Rect { x0: 0.0, y0: 0.0, x1: mw, y1: mh }.transformed(&inv);
                [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()).then_some(b)
            }
            None => None,
        }
    } else {
        None
    };
    Ok((rec, clip))
}

/// marker の頂点（節の座標。`angle` は orient: auto の向き（ラジアン）。`kinds` は [`VERTEX_START`]・[`VERTEX_MID`]・
/// [`VERTEX_END`] の和）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Vertex {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) angle: f64,
    pub(crate) kinds: u8,
    pub(crate) pad: [u8; 7],
}

impl Plain for Vertex {}

/// 頂点の種類（[`Vertex::kinds`]）：パスの最初の頂点・ほかの頂点・最後の頂点。
pub(crate) const VERTEX_START: u8 = 1;
pub(crate) const VERTEX_MID: u8 = 2;
pub(crate) const VERTEX_END: u8 = 4;

/// 区間の向きを求める途中の頂点（入りと出の向き。なければ None）。
#[derive(Clone, Copy)]
struct Draft {
    x: f64,
    y: f64,
    din: Option<f64>,
    dout: Option<f64>,
    /// 閉じる区間の終わりの頂点（二等分は差が半周を超えたときだけ 1 周を足す）
    closing: bool,
}

/// 2 点の向き（長さ 0 なら None）。
fn dir(from: Point, to: Point) -> Option<f64> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    (dx != 0.0 || dy != 0.0).then(|| crate::math::atan2(dy, dx))
}

/// 区間の始めと終わりの接線の向き（曲線は制御点が端と重なれば次の点。長さ 0 の区間の向きは 0：Chrome は atan2(0, 0) で
/// 求める。C5 の照らし）。
fn seg_dirs(seg: &PathSeg) -> (Point, f64, f64) {
    let (b, sd, ed) = match *seg {
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => (b, dir(a, b), dir(a, b)),
        PathSeg::Quad(a, c, b) => (b, dir(a, c).or_else(|| dir(a, b)), dir(c, b).or_else(|| dir(a, b))),
        PathSeg::Cubic(a, c1, c2, b) => (
            b,
            dir(a, c1).or_else(|| dir(a, c2)).or_else(|| dir(a, b)),
            dir(c2, b).or_else(|| dir(c1, b)).or_else(|| dir(a, b)),
        ),
        PathSeg::ArcTo(a, arc) => {
            // 角 θ の接線は M · (−sin θ, cos θ)（角の幅の符号の向き）
            let tangent = |theta: f64| -> Option<f64> {
                let [m0, m1, m2, m3] = arc.m;
                let (s, c) = (crate::math::sin(theta), crate::math::cos(theta));
                let k = if arc.dtheta < 0.0 { -1.0 } else { 1.0 };
                let (tx, ty) = ((m0 * -s + m1 * c) * k, (m2 * -s + m3 * c) * k);
                ((tx != 0.0 || ty != 0.0) && tx.is_finite() && ty.is_finite()).then(|| crate::math::atan2(ty, tx))
            };
            let d = dir(a, arc.end);
            (arc.end, tangent(arc.theta1).or(d), tangent(arc.theta1 + arc.dtheta).or(d))
        }
        PathSeg::Move(p) => (p, None, None),
    };
    (b, sd.unwrap_or(0.0), ed.unwrap_or(0.0))
}

/// 入りと出の向きの二等分（差が半周以上なら片方に 1 周を足して平均：Chrome は中の頂点の角を f32 で持つので、ちょうど正反対の
/// 向きは差が半周をわずかに超えて 180° 回った側になる。閉じた部分パスの頭と尻の二等分は差が半周を超えたときだけ足す（Chrome と
/// 同じ。C5 の照らし））。
fn bisect(a: f64, b: f64) -> f64 {
    let pi = core::f64::consts::PI;
    let a = if (a - b).abs() >= pi { a + 2.0 * pi } else { a };
    (a + b) / 2.0
}

/// 閉じた部分パスの頭と尻の二等分（差が半周を超えたときだけ 1 周を足す）。
fn bisect_closing(a: f64, b: f64) -> f64 {
    let pi = core::f64::consts::PI;
    let a = if (a - b).abs() > pi { a + 2.0 * pi } else { a };
    (a + b) / 2.0
}

/// パスの marker の頂点を `out` に書く（SVG 2 の頂点：部分パスの始め・区間の終わり・閉じる区間の終わり。弧は分けない。Chrome と
/// 同じに：部分パスの始めの移動は出の向きだけ、閉じた部分パスの頭と尻は閉じる区間と最初の区間の二等分、z のあとに移動なしで
/// 続く部分パスの暗黙の頭（閉じた直後の、閉じた部分パスの始めの点への移動。読む段が足す）は頂点にしない。ADR-114 (8)・
/// ADR-156）。
pub(crate) fn vertices(path: PathRef<'_>, out: &mut MVec<'_, Vertex>, budget: &Budget<'_>) -> Result<(), Error> {
    out.clear();
    let mut open: Option<Draft> = None;
    // 部分パスの始めの頂点（out の番号）と始めの点、その最初の区間の出の向き。閉じた直後か
    let mut sub_start: Option<usize> = None;
    let mut start_pt = Point::new(0.0, 0.0);
    let mut first_out: Option<f64> = None;
    let mut closed = false;
    let flush = |o: &Draft, out: &mut MVec<'_, Vertex>| -> Result<(), Error> {
        let angle = match (o.din, o.dout) {
            (Some(a), Some(b)) if o.closing => bisect_closing(a, b),
            (Some(a), Some(b)) => bisect(a, b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => 0.0,
        };
        out.push(Vertex { x: o.x, y: o.y, angle, kinds: VERTEX_MID, pad: [0; 7] })
    };
    for seg in path.segments() {
        budget.spend(crate::cost::OP_STEP.saturating_mul(4))?;
        let is_close = matches!(seg, PathSeg::Close(..));
        // 閉じた頂点の出の向き：次も閉じる区間ならその向き、ほかは部分パスの最初の区間の向き
        if closed
            && !is_close
            && let Some(mut o) = open.take()
        {
            o.dout = first_out;
            flush(&o, out)?;
        }
        if let PathSeg::Move(p) = seg {
            if let Some(o) = open.take() {
                flush(&o, out)?;
            }
            // z のあとの暗黙の頭：頂点にせず、閉じた頂点の向きも変えない
            if closed && p == start_pt {
                sub_start = None;
                first_out = None;
                closed = false;
                continue;
            }
            open = Some(Draft { x: p.x, y: p.y, din: None, dout: None, closing: false });
            sub_start = Some(out.len());
            start_pt = p;
            first_out = None;
            closed = false;
            continue;
        }
        let (b, sd, ed) = seg_dirs(&seg);
        // 長さ 0 の閉じる区間の向きは部分パスの最初の区間の向き（ふつうの長さ 0 の区間は 0。Chrome と同じ）
        let zero_close = is_close && matches!(seg, PathSeg::Close(a, b) if a == b);
        let (sd, ed) = match first_out {
            Some(f) if zero_close => (f, f),
            _ => (sd, ed),
        };
        if closed && !is_close {
            // z のあとに移動なしで続く区間：部分パスの最初の区間は新しく数え直す
            sub_start = None;
            first_out = None;
        }
        closed = false;
        if let Some(o) = open.as_mut()
            && o.dout.is_none()
        {
            o.dout = Some(sd);
        }
        if first_out.is_none() {
            first_out = Some(sd);
        }
        if let Some(o) = open.take() {
            flush(&o, out)?;
        }
        open = Some(Draft { x: b.x, y: b.y, din: Some(ed), dout: None, closing: is_close });
        if is_close {
            // 閉じた部分パス：頭は最後の閉じる区間と最初の区間の二等分（尻は次の区間で決める）
            if let Some(v) = sub_start.and_then(|k| out.as_mut_slice().get_mut(k)) {
                v.angle = first_out.map_or(ed, |f| bisect_closing(ed, f));
            }
            closed = true;
        }
    }
    if let Some(mut o) = open.take() {
        if closed {
            o.dout = first_out;
        }
        flush(&o, out)?;
    }
    let n = out.len();
    if let Some(v) = out.as_mut_slice().first_mut() {
        v.kinds = VERTEX_START;
    }
    if let Some(v) = n.checked_sub(1).and_then(|k| out.as_mut_slice().get_mut(k)) {
        v.kinds = if n == 1 { VERTEX_START | VERTEX_END } else { VERTEX_END };
    }
    Ok(())
}

/// 頂点の marker の変形（頂点 → 中身の座標系の逆：translate(頂点) · rotate(向き) · scale(倍率) · `rec.content`）。
pub(crate) fn vertex_transform(rec: &MarkerRec, v: &Vertex, kind: u8, scale: f64) -> Transform {
    let angle = match rec.orient {
        ORIENT_AUTO => v.angle,
        ORIENT_AUTO_REVERSE if kind == VERTEX_START => v.angle + core::f64::consts::PI,
        ORIENT_AUTO_REVERSE => v.angle,
        _ => rec.angle,
    };
    let (s, c) = (crate::math::sin(angle), crate::math::cos(angle));
    let place = Transform { a: c * scale, b: s * scale, c: -s * scale, d: c * scale, e: v.x, f: v.y };
    place.then(&rec.content)
}

#[cfg(test)]
mod tests;
