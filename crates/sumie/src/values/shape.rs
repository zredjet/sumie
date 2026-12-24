//! CSS の基本の形（`clip-path` の `circle()`・`ellipse()`・`inset()`・`rect()`・`xywh()`・`polygon()`・`path()` と参照の箱。
//! CSS Shapes 1・CSS Masking 1）を読む（ADR-130）。
//!
//! Chrome が有効にする形の部分集合だけを読む（厳しい読み）。読めない値（壊れた値と、まだ描かない `polygon()` の `round`・
//! `shape()`）は None で、呼び手は描かない（`NotYet`）。読めた値は Chrome でも有効。
//! 長さは解かずに持つ（% は参照の箱で、ほかは要素の文脈で、木を作る段が解く）。数学の関数のある形は、参照の箱が決まってから
//! （パスを書くときに）読み直す（[`Shape::computed`]）。

use crate::budget::Budget;
use crate::css::lex::{Kind, Token, ident_is};
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::values::{Length, MathAt, Unit, Values};
use crate::xml::lex::Span;

/// 形の種類（[`Shape::kind`]）。0 は箱だけ。
pub(crate) const SHAPE_BOX: u8 = 0;
pub(crate) const SHAPE_CIRCLE: u8 = 1;
pub(crate) const SHAPE_ELLIPSE: u8 = 2;
pub(crate) const SHAPE_INSET: u8 = 3;
pub(crate) const SHAPE_RECT: u8 = 4;
pub(crate) const SHAPE_XYWH: u8 = 5;
pub(crate) const SHAPE_POLYGON: u8 = 6;
pub(crate) const SHAPE_PATH: u8 = 7;

/// 参照の箱（[`Shape::reference`]）：線の箱（既定・border-box・margin-box・stroke-box）・塗りの箱（fill-box・padding-box・
/// content-box）・表示の領域（view-box）。Chrome と同じ。
pub(crate) const BOX_STROKE: u8 = 0;
pub(crate) const BOX_FILL: u8 = 1;
pub(crate) const BOX_VIEW: u8 = 2;

/// 長さの部品の種類（[`Lp::kind`]）。
pub(crate) const LP_LEN: u8 = 0;
pub(crate) const LP_AUTO: u8 = 1;
pub(crate) const LP_CLOSEST: u8 = 2;
pub(crate) const LP_FARTHEST: u8 = 3;

/// 長さか割合（`len`）か、`auto`・`closest-side`・`farthest-side`。位置の成分なら `end` は右か下の端から測る。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Lp {
    pub(crate) len: Length,
    pub(crate) kind: u8,
    pub(crate) end: u8,
    pub(crate) pad: [u8; 6],
}

impl Plain for Lp {}

impl Lp {
    /// 0（長さ）。
    pub(crate) const ZERO: Lp = Lp { len: Length::new(0.0, Unit::None), kind: LP_LEN, end: 0, pad: [0; 6] };

    const fn len_of(len: Length) -> Lp {
        Lp { len, kind: LP_LEN, end: 0, pad: [0; 6] }
    }

    const fn word(kind: u8) -> Lp {
        Lp { len: Length::new(0.0, Unit::None), kind, end: 0, pad: [0; 6] }
    }

    /// 割合 `p`（0〜100）の長さ。
    const fn percent(p: f64) -> Lp {
        Lp::len_of(Length::new(p, Unit::Percent))
    }
}

/// 読んだ形。`v` は circle の半径・ellipse の 2 つの半径・inset と rect の上・右・下・左・xywh の x・y・幅・高さ。`at` は
/// 中心の x・y。`radii` は角の丸みの横 4 つと縦 4 つ（左上・右上・右下・左下）。`list` は polygon の点の並びの範囲か、
/// path の文字列の中身の範囲（`escaped` は escape があるか）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shape {
    pub(crate) v: [Lp; 4],
    pub(crate) at: [Lp; 2],
    pub(crate) radii: [Length; 8],
    pub(crate) list: Span,
    pub(crate) kind: u8,
    pub(crate) reference: u8,
    pub(crate) evenodd: u8,
    pub(crate) round: u8,
    pub(crate) escaped: u8,
    /// 数学の関数があったか：割合の混ざった式は参照の箱で決まるので、パスを書くときに読み直す（`list` は宣言の値の範囲。
    /// polygon の点は、もともと書くときに読む）
    pub(crate) computed: u8,
    pub(crate) pad: [u8; 2],
}

impl Plain for Shape {}

/// 形の長さを読む文脈：数学の関数を計算する口と、参照の箱の幅と高さ（割合の基準。形だけを読む段では何でもよい）。
pub(crate) struct ShapeCx<'f> {
    pub(crate) math_at: MathAt<'f>,
    pub(crate) sides: (f64, f64),
}

/// 割合の基準：参照の箱の幅・高さ・対角（circle の半径）。
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Width,
    Height,
    Diagonal,
}

/// 形の長さを読む口。
struct ShapeReader<'s, 'b> {
    v: Values<'s, 'b>,
    sides: (f64, f64),
    computed: bool,
}

/// 参照の箱の対角（circle の半径の割合の基準）。
pub(crate) fn diagonal(w: f64, h: f64) -> f64 {
    crate::math::hypot(w, h) / core::f64::consts::SQRT_2
}

impl<'s, 'b> core::ops::Deref for ShapeReader<'s, 'b> {
    type Target = Values<'s, 'b>;
    fn deref(&self) -> &Values<'s, 'b> {
        &self.v
    }
}

impl core::ops::DerefMut for ShapeReader<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.v
    }
}

impl ShapeReader<'_, '_> {
    /// 長さか割合（単位のない数は 0 だけ）。`nonneg` なら負を受けない（計算の答えは 0 に切る）。
    fn lp(&mut self, nonneg: bool, side: Side) -> Result<Option<Length>, Error> {
        let t = self.v.peek()?;
        if self.v.next_is_math()? {
            self.computed = true;
            let (w, h) = self.sides;
            self.v.percents_of(Some(match side {
                Side::Width => w,
                Side::Height => h,
                Side::Diagonal => diagonal(w, h),
            }));
            let l = self.v.length(false)?;
            return Ok(l.and_then(|l| if nonneg { self.v.not_negative(l) } else { Some(l) }));
        }
        // 負を受けないなら読む前に見る（読み進めない）
        if !matches!(t.kind, Kind::Number | Kind::Percentage | Kind::Dimension) || (nonneg && t.value < 0.0) {
            return Ok(None);
        }
        self.v.length(false)
    }
}

impl Shape {
    const EMPTY: Shape = Shape {
        v: [Lp::word(LP_AUTO); 4],
        at: [Lp::percent(50.0), Lp::percent(50.0)],
        radii: [Length::new(0.0, Unit::None); 8],
        list: Span { start: 0, end: 0 },
        kind: SHAPE_BOX,
        reference: BOX_STROKE,
        evenodd: 0,
        round: 0,
        escaped: 0,
        computed: 0,
        pad: [0; 2],
    };
}

/// `clip-path` の値（`range`）を読む（形の関数と箱の言葉をそれぞれ 1 つまで、順は問わない。どちらかは要る）。読めなければ
/// None（壊れた値と、まだ描かない形）。
pub(crate) fn read_clip_shape(
    s: &[u8],
    range: Span,
    cx: &ShapeCx<'_>,
    budget: &Budget<'_>,
) -> Result<Option<Shape>, Error> {
    let v = Values::new(s, range, budget_ref(budget)).with_math(cx.math_at);
    let mut v = ShapeReader { v, sides: cx.sides, computed: false };
    let mut out = Shape::EMPTY;
    let (mut has_fn, mut has_box) = (false, false);
    while !v.at_end()? {
        budget.spend(crate::cost::OP_STEP)?;
        let t = v.next()?;
        match t.kind {
            Kind::Ident => {
                let Some(b) = box_word(s, &t) else { return Ok(None) };
                if has_box {
                    return Ok(None);
                }
                has_box = true;
                out.reference = b;
            }
            Kind::Function => {
                if has_fn {
                    return Ok(None);
                }
                has_fn = true;
                let ok = if fname(s, &t, b"circle") {
                    out.kind = SHAPE_CIRCLE;
                    circle(&mut v, &mut out, false)?
                } else if fname(s, &t, b"ellipse") {
                    out.kind = SHAPE_ELLIPSE;
                    circle(&mut v, &mut out, true)?
                } else if fname(s, &t, b"inset") {
                    out.kind = SHAPE_INSET;
                    inset(&mut v, &mut out)?
                } else if fname(s, &t, b"rect") {
                    out.kind = SHAPE_RECT;
                    four(&mut v, &mut out, true, false)?
                } else if fname(s, &t, b"xywh") {
                    out.kind = SHAPE_XYWH;
                    four(&mut v, &mut out, false, true)?
                } else if fname(s, &t, b"polygon") {
                    out.kind = SHAPE_POLYGON;
                    polygon(&mut v, &mut out)?
                } else if fname(s, &t, b"path") {
                    out.kind = SHAPE_PATH;
                    path(&mut v, &mut out)?
                } else {
                    false
                };
                if !ok {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        }
    }
    if v.computed && out.kind != SHAPE_POLYGON {
        out.computed = 1;
        out.list = range;
    }
    Ok((has_fn || has_box).then_some(out))
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

fn fname(s: &[u8], t: &Token, w: &[u8]) -> bool {
    ident_is(s, t.inner, t.escaped, w)
}

/// 箱の言葉（Chrome と同じ対応：margin-box・border-box は線の箱、padding-box・content-box は塗りの箱）。
fn box_word(s: &[u8], t: &Token) -> Option<u8> {
    let is = |w: &[u8]| ident_is(s, t.inner, t.escaped, w);
    if is(b"stroke-box") || is(b"border-box") || is(b"margin-box") {
        Some(BOX_STROKE)
    } else if is(b"fill-box") || is(b"padding-box") || is(b"content-box") {
        Some(BOX_FILL)
    } else if is(b"view-box") {
        Some(BOX_VIEW)
    } else {
        None
    }
}

/// 閉じかっこまで読んだか（引数の終わり）。
fn close(v: &mut ShapeReader<'_, '_>) -> Result<bool, Error> {
    v.eat(Kind::RParen)
}

/// `circle( [<半径>]? [at <位置>]? )`・`ellipse( [<半径>{2}]? [at <位置>]? )`。半径は負でない長さか割合か closest-side・
/// farthest-side。
fn circle(v: &mut ShapeReader<'_, '_>, out: &mut Shape, ellipse: bool) -> Result<bool, Error> {
    let radius = |v: &mut ShapeReader<'_, '_>, side: Side| -> Result<Option<Lp>, Error> {
        if v.eat_ident(b"closest-side")? {
            return Ok(Some(Lp::word(LP_CLOSEST)));
        }
        if v.eat_ident(b"farthest-side")? {
            return Ok(Some(Lp::word(LP_FARTHEST)));
        }
        Ok(v.lp(true, side)?.map(Lp::len_of))
    };
    let n = if ellipse { 2 } else { 1 };
    // 既定は closest-side
    for k in 0..n {
        if let Some(x) = out.v.get_mut(k) {
            *x = Lp::word(LP_CLOSEST);
        }
    }
    if let Some(r) = radius(v, if ellipse { Side::Width } else { Side::Diagonal })? {
        if let Some(x) = out.v.get_mut(0) {
            *x = r;
        }
        if ellipse {
            let Some(r2) = radius(v, Side::Height)? else { return Ok(false) };
            if let Some(x) = out.v.get_mut(1) {
                *x = r2;
            }
        }
    }
    if v.eat_ident(b"at")? && !position(v, out)? {
        return Ok(false);
    }
    close(v)
}

/// 位置（CSS Values 4 の `<position>`：値 1 つ・2 つ・4 つ。3 つは Chrome も読まない）。
fn position(v: &mut ShapeReader<'_, '_>, out: &mut Shape) -> Result<bool, Error> {
    // 部品：横の言葉（left・right）・縦の言葉（top・bottom）・center・長さ
    #[derive(Clone, Copy, PartialEq)]
    enum P {
        H(bool),
        V(bool),
        C,
        L(Length),
    }
    let mut parts: [Option<P>; 4] = [None; 4];
    let mut n = 0usize;
    while n < 4 {
        let p = if v.eat_ident(b"left")? {
            P::H(false)
        } else if v.eat_ident(b"right")? {
            P::H(true)
        } else if v.eat_ident(b"top")? {
            P::V(false)
        } else if v.eat_ident(b"bottom")? {
            P::V(true)
        } else if v.eat_ident(b"center")? {
            P::C
        } else {
            // 長さの向き：1 つ目は横、2 つ目は縦。言葉と長さの組 2 つの形では、前の言葉の向き
            let after = n.checked_sub(1).and_then(|k| parts.get(k).copied().flatten());
            let wide = n == 0 || (n == 3 && matches!(after, Some(P::H(_))));
            let back = v.v;
            let Some(l) = v.lp(false, if wide { Side::Width } else { Side::Height })? else { break };
            let l = if n == 1 && matches!(after, Some(P::H(_))) && v.is_computed() && v.peek()?.kind == Kind::Ident {
                // `left <長さ> top …`：縦の言葉が続くなら、この長さは横（`left <長さ>` だけなら縦）
                v.v = back;
                v.lp(false, Side::Width)?.unwrap_or(l)
            } else {
                l
            };
            P::L(l)
        };
        if let Some(x) = parts.get_mut(n) {
            *x = Some(p);
        }
        n = n.saturating_add(1);
    }
    let edge = |end: bool| Lp { end: u8::from(end), ..Lp::percent(0.0) };
    let center = Lp::percent(50.0);
    let (x, y) = match parts {
        [Some(a), None, None, None] => match a {
            P::H(e) => (edge(e), center),
            P::V(e) => (center, edge(e)),
            P::C => (center, center),
            P::L(l) => (Lp::len_of(l), center),
        },
        [Some(a), Some(b), None, None] => {
            let h = |p: P| match p {
                P::H(e) => Some(edge(e)),
                P::C => Some(center),
                P::L(l) => Some(Lp::len_of(l)),
                P::V(_) => None,
            };
            let vt = |p: P| match p {
                P::V(e) => Some(edge(e)),
                P::C => Some(center),
                P::L(l) => Some(Lp::len_of(l)),
                P::H(_) => None,
            };
            // 言葉どうしは順を問わない（縦が先でもよい）。長さを含めば 1 つ目が横
            let kw = |p: P| !matches!(p, P::L(_));
            match (h(a), vt(b)) {
                (Some(x), Some(y)) => (x, y),
                _ if kw(a) && kw(b) => match (h(b), vt(a)) {
                    (Some(x), Some(y)) => (x, y),
                    _ => return Ok(false),
                },
                _ => return Ok(false),
            }
        }
        [Some(a), Some(b), Some(c), Some(d)] => {
            // 言葉と長さの組 2 つ（横と縦が 1 つずつ。center は組を作らない）
            let pair = |k: P, l: P| match (k, l) {
                (P::H(e), P::L(len)) => Some((true, Lp { end: u8::from(e), ..Lp::len_of(len) })),
                (P::V(e), P::L(len)) => Some((false, Lp { end: u8::from(e), ..Lp::len_of(len) })),
                _ => None,
            };
            match (pair(a, b), pair(c, d)) {
                (Some((true, x)), Some((false, y))) | (Some((false, y)), Some((true, x))) => (x, y),
                _ => return Ok(false),
            }
        }
        _ => return Ok(false),
    };
    out.at = [x, y];
    Ok(true)
}

/// `round <border-radius>` の続き（横 1〜4 つと、`/` のあとに縦 1〜4 つ。負でない長さか割合）。
fn round(v: &mut ShapeReader<'_, '_>, out: &mut Shape) -> Result<bool, Error> {
    let list = |v: &mut ShapeReader<'_, '_>, side: Side| -> Result<Option<[Length; 4]>, Error> {
        let mut got: [Length; 4] = [Length::new(0.0, Unit::None); 4];
        let mut n = 0usize;
        while n < 4 {
            let Some(l) = v.lp(true, side)? else { break };
            if let Some(x) = got.get_mut(n) {
                *x = l;
            }
            n = n.saturating_add(1);
        }
        let [a, b, c, d] = got;
        // 書いていない角は向かいの角（CSS の border-radius と同じ）
        Ok(match n {
            1 => Some([a, a, a, a]),
            2 => Some([a, b, a, b]),
            3 => Some([a, b, c, b]),
            4 => Some([a, b, c, d]),
            _ => None,
        })
    };
    let back = v.v;
    let Some(h) = list(v, Side::Width)? else { return Ok(false) };
    let vt = if v.peek()?.is_delim(b'/') {
        v.next()?;
        match list(v, Side::Height)? {
            Some(x) => x,
            None => return Ok(false),
        }
    } else if v.computed {
        // 縦を書いていなければ、同じ式を高さに対して計算し直す
        v.v = back;
        list(v, Side::Height)?.unwrap_or(h)
    } else {
        h
    };
    let [a, b, c, d] = h;
    let [e, f, g, k] = vt;
    out.radii = [a, b, c, d, e, f, g, k];
    out.round = 1;
    Ok(true)
}

/// `inset( <長さか割合>{1,4} [round <border-radius>]? )`（上・右・下・左。書いていない辺は向かいの辺）。
fn inset(v: &mut ShapeReader<'_, '_>, out: &mut Shape) -> Result<bool, Error> {
    let mut got: [Length; 4] = [Length::new(0.0, Unit::None); 4];
    let mut n = 0usize;
    let back = v.v;
    while n < 4 {
        let Some(l) = v.lp(false, if n.is_multiple_of(2) { Side::Height } else { Side::Width })? else { break };
        if let Some(x) = got.get_mut(n) {
            *x = l;
        }
        n = n.saturating_add(1);
    }
    let [a, b, c, d] = got;
    let sides = match n {
        1 if v.computed => {
            // 左右を書いていなければ、同じ式を幅に対して計算し直す
            v.v = back;
            let wide = v.lp(false, Side::Width)?.unwrap_or(a);
            [a, wide, a, wide]
        }
        1 => [a, a, a, a],
        2 => [a, b, a, b],
        3 => [a, b, c, b],
        4 => [a, b, c, d],
        _ => return Ok(false),
    };
    out.v = sides.map(Lp::len_of);
    if v.eat_ident(b"round")? && !round(v, out)? {
        return Ok(false);
    }
    close(v)
}

/// `rect( [<長さか割合> | auto]{4} [round …]? )`（上・右・下・左の辺の位置）と `xywh( x y 幅 高さ [round …]? )`（幅と高さは
/// 負でない）。
fn four(v: &mut ShapeReader<'_, '_>, out: &mut Shape, auto: bool, xywh: bool) -> Result<bool, Error> {
    for k in 0..4usize {
        let item = if auto && v.eat_ident(b"auto")? {
            Lp::word(LP_AUTO)
        } else {
            // rect は上・右・下・左、xywh は横・縦の順
            let side = if k.is_multiple_of(2) == xywh { Side::Width } else { Side::Height };
            match v.lp(xywh && k >= 2, side)? {
                Some(l) => Lp::len_of(l),
                None => return Ok(false),
            }
        };
        if let Some(x) = out.v.get_mut(k) {
            *x = item;
        }
    }
    if v.eat_ident(b"round")? && !round(v, out)? {
        return Ok(false);
    }
    close(v)
}

/// 塗りの規則（`nonzero`・`evenodd`）と続く `,`。書いていなければ nonzero。
fn fill_rule(v: &mut ShapeReader<'_, '_>, out: &mut Shape) -> Result<bool, Error> {
    let even = if v.eat_ident(b"evenodd")? {
        true
    } else if v.eat_ident(b"nonzero")? {
        false
    } else {
        return Ok(true);
    };
    out.evenodd = u8::from(even);
    v.eat(Kind::Comma)
}

/// `polygon( [<塗りの規則>,]? [<長さか割合> <長さか割合>]# )`（点は 1 つ以上。`round` はまだ描かない）。点の並びの範囲を持つ。
fn polygon(v: &mut ShapeReader<'_, '_>, out: &mut Shape) -> Result<bool, Error> {
    if !fill_rule(v, out)? {
        return Ok(false);
    }
    let start = v.peek()?.span.start;
    let mut end = start;
    loop {
        v.budget().spend(crate::cost::OP_STEP)?;
        if v.lp(false, Side::Width)?.is_none() {
            return Ok(false);
        }
        let t = v.peek()?;
        if v.lp(false, Side::Height)?.is_none() {
            return Ok(false);
        }
        // 関数の字句は名前だけなので、読み終えた所まで
        end = if t.kind == Kind::Function { v.peek()?.span.start } else { end.max(t.span.end) };
        if !v.eat(Kind::Comma)? {
            break;
        }
    }
    out.list = Span { start, end };
    close(v)
}

/// `path( [<塗りの規則>,]? <文字列> )`（パスのデータとして最後まで読めること。空は読まない）。文字列の中身の範囲を持つ。
fn path(v: &mut ShapeReader<'_, '_>, out: &mut Shape) -> Result<bool, Error> {
    if !fill_rule(v, out)? {
        return Ok(false);
    }
    let t = v.next()?;
    if t.kind != Kind::Str || !close(v)? {
        return Ok(false);
    }
    out.list = t.inner;
    out.escaped = u8::from(t.escaped);
    let budget = v.budget();
    let mut verbs: MVec<'_, u8> = MVec::new(budget);
    let mut coords: MVec<'_, f64> = MVec::new(budget);
    let mut w = crate::geom::PathWriter::dry(&mut verbs, &mut coords);
    let (parsed, any) = with_path_text(v.s, &t, budget, |text| {
        Ok((crate::values::path::path_data(text, &mut w, budget)?, text.iter().any(|b| !b.is_ascii_whitespace())))
    })?;
    Ok(matches!(parsed, crate::values::path::Parsed::Complete) && any)
}

/// path の文字列の中身（escape を解いたもの）で `f` を呼ぶ。
pub(crate) fn with_path_text<T>(
    s: &[u8],
    t: &Token,
    budget: &Budget<'_>,
    f: impl FnOnce(&[u8]) -> Result<T, Error>,
) -> Result<T, Error> {
    let budget = budget_ref(budget);
    if t.escaped {
        let mut text: MVec<'_, u8> = MVec::new(budget);
        for ch in crate::css::lex::decode_string(s, t.inner, budget) {
            let (b, k) = crate::css::select::utf8_pub(ch?);
            text.append_slice(b.get(..k).unwrap_or(&[]))?;
        }
        f(text.as_slice())
    } else {
        f(t.inner.of(s))
    }
}

#[cfg(test)]
mod tests;
