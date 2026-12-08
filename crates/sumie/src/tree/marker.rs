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
    // markerUnits（既定 strokeWidth。前後の空白は許さない：Chrome と同じ。C5 の 2 回目のレビュー）
    if let Some(v) = doc.attr(input, n, NS_NONE, b"markerUnits", budget)?
        && v == b"userSpaceOnUse"
    {
        rec.stroke_units = 0;
    }
    // orient（auto・auto-start-reverse・角度（度。f32 に丸める）。単位のない数は度。壊れた値は 0。Chrome と同じに、言葉は前後の
    // 空白も許さず、角度の単位は小文字だけ、数の前後の空白は許し、CSS の注釈・escape は読まない。C5 の 1 回目・4 回目のレビュー）
    if let Some(v) = doc.attr(input, n, NS_NONE, b"orient", budget)? {
        if v == b"auto" {
            rec.orient = ORIENT_AUTO;
        } else if v == b"auto-start-reverse" {
            rec.orient = ORIENT_AUTO_REVERSE;
        } else if orient_chars_ok(crate::doc::trim_ws(v, budget)?, budget)? {
            // f32 であふれる角度は壊れた値（0。Chrome と同じ。C5 の 2 回目のレビュー）
            let mut vals = Values::new(v, Span::new(0, v.len()), budget);
            if let Some(deg) = vals.angle(true)?
                && vals.at_end()?
                && (deg as f32).is_finite()
            {
                rec.angle = f64::from(deg as f32);
            }
        }
    }
    // 表示の領域が空（markerWidth・markerHeight が 0 以下）：overflow が hidden・scroll なら描かない。visible・auto なら Chrome は
    // viewBox を使わず（単位の変形。refX・refY は中身の座標）、切り取らずに描く（入れ子の marker の 4 回目のレビュー。ADR-156 (5)
    // の「0 以下は描かない」は改め）
    let sized = mw > 0.0 && mh > 0.0;
    if !(mw.is_finite() && mh.is_finite()) || (!sized && item.clips) {
        return Ok((rec, None));
    }
    // viewBox → 表示の領域（0, 0, markerWidth, markerHeight）。空の viewBox は描かない
    let view_box = crate::doc::walk::view_box_of(doc, input, n, budget)?;
    let vbt = match view_box {
        Some((vb, _)) if !sized => {
            if !(vb.w > 0.0 && vb.h > 0.0) {
                return Ok((rec, None));
            }
            Transform::IDENTITY
        }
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

/// orient の角度の字句が Chrome の読む形か（Chrome の角度の読み手は CSS の字句でないので、数と小文字の単位の字だけを受ける：
/// 注釈・escape・中の空白は壊れた値。字を払って走査し、末尾の英字の並び（単位）は空か deg・rad・grad・turn の小文字。
/// C5 の 1 回目・4 回目のレビュー）。
fn orient_chars_ok(t: &[u8], budget: &Budget<'_>) -> Result<bool, Error> {
    let mut meter = crate::xml::lex::ScanMeter::new(0, t.len());
    for (k, &c) in t.iter().enumerate() {
        meter.pay(budget, k)?;
        if !(c.is_ascii_digit() || c.is_ascii_lowercase() || matches!(c, b'+' | b'-' | b'.' | b'E')) {
            return Ok(false);
        }
    }
    // 字を限ったので単位は 4 字までの英字の並び（末尾の 8 バイトに入る）
    let tail = t.get(t.len().saturating_sub(8)..).unwrap_or(t);
    let k = tail.iter().rposition(|b| !b.is_ascii_alphabetic()).map_or(0, |k| k.saturating_add(1));
    Ok(matches!(tail.get(k..), Some(b"" | b"deg" | b"rad" | b"grad" | b"turn")))
}

/// marker の頂点（節の座標。`angle` は orient: auto の向き（度。Chrome と同じに f32 に丸めた値）。`kinds` は [`VERTEX_START`]・
/// [`VERTEX_MID`]・[`VERTEX_END`] の和）。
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
    /// 移動の頂点（区間が続けば出の向きだけ、続かなければ前の点からの向き）
    mov: bool,
}

/// 向き（度）：Chrome と同じに atan2 を f32 に丸め、f32 の 180/π を f32 で掛ける（ちょうど正反対の向きの二等分がこの丸めで
/// 決まる。C5 の 1 回目のレビュー）。長さ 0 は 0（atan2(0, 0)）。
fn angle_of(dx: f64, dy: f64) -> f64 {
    let t = crate::math::atan2(dy, dx) as f32;
    f64::from(t * (180.0f32 / core::f32::consts::PI))
}

/// 2 点の向き（度。長さ 0 なら None）。
fn dir(from: Point, to: Point) -> Option<f64> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    (dx != 0.0 || dy != 0.0).then(|| angle_of(dx, dy))
}

/// 区間の始めと終わりの接線の向き（度。曲線は制御点が端と重なれば次の点。長さ 0 の区間の向きは 0：Chrome は atan2(0, 0) で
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
                ((tx != 0.0 || ty != 0.0) && tx.is_finite() && ty.is_finite()).then(|| angle_of(tx, ty))
            };
            let d = dir(a, arc.end);
            (arc.end, tangent(arc.theta1).or(d), tangent(arc.theta1 + arc.dtheta).or(d))
        }
        PathSeg::Move(p) => (p, None, None),
    };
    (b, sd.unwrap_or(0.0), ed.unwrap_or(0.0))
}

/// 入りと出の向き（度）の二等分：出から見た入りの差を [−180°, 180°) に畳んで半分にする（差がちょうど半周なら入りの向きから
/// −90°。中の頂点も閉じた部分パスの頭と尻も同じ。Chrome と同じ：C5 の 1 回目のレビューの照らしの 72 件がすべて合う）。
/// 結果は f32 に丸める（入りと出の向きは f32 の値：[`angle_of`]。和の半分を 1 度だけ丸める。Chrome 158 は二等分も f32 で持つ：
/// 整数の座標の直線と 3 次曲線の頂点（変形つきの祖先のない要素の、拡大つきの viewBox も中身の拡大もない marker）は、marker の
/// 中身の feMorphology の境の半径の丸めの向きで測った 696 形がすべて合う（f64 のままなら 100 形が違う）。E2a の 3 回目の
/// レビュー）。端数の座標・2 次曲線・弧・変形つきの祖先の下・入れ子の marker・2 の冪でない拡大の viewBox か中身の拡大を持つ
/// marker は、入りと出の向きや置く変形の積そのものが Chrome の f32 の幾何と 1 ulp ほど違うことがあり（座標と変形は f64 のまま）、
/// 二等分を丸めても合わないものが残る（個々の形では、丸める前に合っていたものが外れる入れ替わりもある）：ADR-212 (4)(g)(iv)。
fn bisect(a: f64, b: f64) -> f64 {
    let d = a - b;
    let a = if d > 180.0 || d <= -180.0 { a + 360.0 } else { a };
    f64::from(((a + b) / 2.0) as f32)
}

/// パスの marker の頂点を `out` の後ろに足す（SVG 2 の頂点：部分パスの始め・区間の終わり・閉じる区間の終わり。弧は分けない。Chrome と
/// 同じに：部分パスの始めの移動は、区間が続けば出の向きだけ、続かなければ前の点（最初は原点）からの向き。閉じた部分パスの頭と尻は
/// 閉じる区間と最初の区間の二等分、z のあとに移動なしで続く部分パスの暗黙の頭（閉じた直後の、閉じた部分パスの始めの点への移動。
/// 読む段が足す）は頂点にしない。頂点が 1 つなら終わりだけ。ADR-114 (8)・ADR-156〜ADR-159）。
pub(crate) fn vertices(path: PathRef<'_>, out: &mut MVec<'_, Vertex>, budget: &Budget<'_>) -> Result<(), Error> {
    // 置き場の後ろに足す（入れ子の marker は 1 つの置き場を積み上げで使う）
    let base = out.len();
    let mut open: Option<Draft> = None;
    // 部分パスの始めの頂点（out の番号）と、その最初の区間の出の向き。閉じた直後か。今の点（最初は原点）
    let mut sub_start: Option<usize> = None;
    let mut first_out: Option<f64> = None;
    let mut closed = false;
    let mut cur = Point::new(0.0, 0.0);
    let flush = |o: &Draft, out: &mut MVec<'_, Vertex>| -> Result<(), Error> {
        let angle = match (o.din, o.dout) {
            (_, Some(b)) if o.mov => b,
            (Some(a), Some(b)) => bisect(a, b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => 0.0,
        };
        out.push(Vertex { x: o.x, y: o.y, angle, kinds: VERTEX_MID, pad: [0; 7] })
    };
    for (k, seg) in path.segments().enumerate() {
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
            // z のあとの暗黙の頭（読む段が足した移動。明示の M は同じ点でも頂点：Chrome と同じ。C5 の 2 回目のレビュー）：
            // 頂点にせず、閉じた頂点の向きも変えない
            if path.implicit_move(k) {
                // 暗黙の頭は新しい部分パスの記録を始めない（あとの Z のたびに頭の向きを元の最初の区間との二等分で決め直し、
                // 閉じた頂点の出と長さ 0 の閉じる区間も元の最初の区間を使う。Chrome と同じ。C5 の 3 回目のレビュー）
                closed = false;
                continue;
            }
            // 区間が続かない移動の頂点の向きは、前の点から移動先への向き（長さ 0 は 0）
            let din = Some(angle_of(p.x - cur.x, p.y - cur.y));
            open = Some(Draft { x: p.x, y: p.y, din, dout: None, mov: true });
            sub_start = Some(out.len());
            cur = p;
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
        open = Some(Draft { x: b.x, y: b.y, din: Some(ed), dout: None, mov: false });
        cur = b;
        if is_close {
            // 閉じた部分パス：頭は最後の閉じる区間と最初の区間の二等分（尻は次の区間で決める）
            if let Some(v) = sub_start.and_then(|k| out.as_mut_slice().get_mut(k)) {
                v.angle = first_out.map_or(ed, |f| bisect(ed, f));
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
    let n = out.len().saturating_sub(base);
    if n > 1
        && let Some(v) = out.as_mut_slice().get_mut(base)
    {
        v.kinds = VERTEX_START;
    }
    if let Some(v) = out.len().checked_sub(1).filter(|_| n > 0).and_then(|k| out.as_mut_slice().get_mut(k)) {
        v.kinds = VERTEX_END;
    }
    Ok(())
}

/// markerUnits の倍率：userSpaceOnUse は 1、strokeWidth は付けた要素の stroke-width。付けた要素が non-scaling-stroke なら、節の
/// 変形 `t` の倍率 √((a² + b² + c² + d²) / 2) で割る（変形が逆にならなければ 0。Chrome と同じ。C5 の 1 回目のレビュー）。
pub(crate) fn marker_scale(rec: &MarkerRec, stroke_width: f64, non_scaling: bool, t: &Transform) -> f64 {
    if rec.stroke_units == 0 {
        return 1.0;
    }
    if !non_scaling {
        return stroke_width;
    }
    if t.invert().is_none() {
        return 0.0;
    }
    let k = ((t.a * t.a + t.b * t.b + t.c * t.c + t.d * t.d) / 2.0).sqrt();
    if k > 0.0 && k.is_finite() { stroke_width / k } else { 0.0 }
}

/// 頂点の marker の変形（頂点 → 中身の座標系の逆：translate(頂点) · rotate(向き) · scale(倍率) · `rec.content`）。
pub(crate) fn vertex_transform(rec: &MarkerRec, v: &Vertex, kind: u8, scale: f64) -> Transform {
    let deg = match rec.orient {
        ORIENT_AUTO => v.angle,
        ORIENT_AUTO_REVERSE if kind == VERTEX_START => v.angle + 180.0,
        ORIENT_AUTO_REVERSE => v.angle,
        _ => rec.angle,
    };
    let angle = deg * crate::math::DEG_TO_RAD;
    let (s, c) = (crate::math::sin(angle), crate::math::cos(angle));
    let place = Transform { a: c * scale, b: s * scale, c: -s * scale, d: c * scale, e: v.x, f: v.y };
    place.then(&rec.content)
}

#[cfg(test)]
mod tests;
