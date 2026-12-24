//! CSS の `filter` の値（Filter Effects 1 §9・§13）を読む（M4 の単位 B）。文法は Chrome に合わせる（照らしは共有のメモの
//! m4-unitB-design-notes.md。Chrome 158 の `CSS.supports` と、属性に書いたときの計算した値）：
//!
//! - `none` だけか、url と関数の並び（空白で区切る。区切りを省いてもよい。`,` は壊れた値）。関数の名前は大文字小文字を問わず、
//!   値の終わりで閉じない関数と url は閉じたものとする（CSS Syntax）
//! - `blur(<長さ>?)`：負・%・単位のない 0 でない数（属性でも）は壊れた値。空は 0
//! - `brightness`・`contrast`・`grayscale`・`invert`・`opacity`・`saturate`・`sepia`（`<数> | <%>`）?：負・単位のある数は壊れた値。
//!   空は 1。% は 100 で割り、grayscale・invert・opacity・sepia は 1 で頭打ち（計算した値。Chrome と同じ）
//! - `hue-rotate(<角度> | 0)?`：単位のない数は 0 だけ（属性でも）。% は壊れた値。空は 0
//! - `drop-shadow(<色>? && <長さ>{2,3})`：色は長さの前か後ろ。3 つ目の長さ（σ）が負なら壊れた値。% は壊れた値。単位のない数は
//!   CSS では 0 だけ、属性ではどれも受ける（Chrome と同じ。blur と hue-rotate は属性でも受けない）。色を書かなければ currentColor
//! - 長さに表示の領域の単位（vw など）があれば、大きさの決まらない文書では壊れた値（ほかのプロパティと同じ。ADR-66 (4)）
//! - `calc()` などの数学の関数も読む。答えが範囲の外なら端に切る（`blur(calc(-2px))` は 0）。答えの単位のない数は、属性の drop-shadow でも
//!   長さにならない（Chrome と同じ）。ほかの関数は、色の関数のほかは読まない（壊れた値）
//!
//! 読んだ順に url と関数を渡す。壊れた値なら途中まで渡したあとで `None` を返すので、呼び手は全部を読み終えてから使う。
//! 数の −0 は 0 にして渡す。

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind, ident_is};
use crate::error::Error;
use crate::values::{ColorValue, Length, MathAt, Unit, Values};
use crate::xml::lex::Span;

/// filter の関数の名前（小文字。`unread` が読む関数として扱う）。
pub(crate) const FUNCTIONS: &[&[u8]] = &[
    b"blur",
    b"brightness",
    b"contrast",
    b"drop-shadow",
    b"grayscale",
    b"hue-rotate",
    b"invert",
    b"opacity",
    b"saturate",
    b"sepia",
];

/// 量を 1 つ取る関数の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Amount {
    Brightness,
    Contrast,
    Grayscale,
    Invert,
    Opacity,
    Saturate,
    Sepia,
}

impl Amount {
    /// 量が 1 で頭打ちになる関数か（計算した値。Chrome と同じ）。
    pub(crate) const fn capped(self) -> bool {
        matches!(self, Amount::Grayscale | Amount::Invert | Amount::Opacity | Amount::Sepia)
    }
}

/// `filter` の値の 1 つ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FilterFn {
    /// `url(...)`（`href` は値の中の url の中身の範囲）
    Url { href: Span, escaped: bool },
    /// `blur()` の σ（0 以上）
    Blur(Length),
    /// 量の関数（% を 100 で割り、頭打ちを済ませた 0 以上の数）
    Amount(Amount, f64),
    /// `hue-rotate()` の角度（度）
    HueRotate(f64),
    /// `drop-shadow()`：色（書かなければ None で currentColor）・ずらし・σ（0 以上）
    DropShadow { color: Option<ColorValue>, dx: Length, dy: Length, std: Length },
}

/// 読む文脈。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FilterCx {
    /// プレゼンテーション属性か（drop-shadow の長さに単位のない数を受ける）
    pub(crate) attr: bool,
    /// 表示の領域の単位を受けるか（文書の大きさが決まるとき）
    pub(crate) viewport: bool,
}

/// `filter` の値を読み、url と関数を順に `f` に渡す（`math_at` は数学の関数を計算する文脈。割合の基準と、数を長さとする印は使わない）。`none` なら `Some(0)`、並びなら `Some(並びの長さ)`、壊れた値なら `None`。
pub(crate) fn filter_list(
    s: &[u8],
    range: Span,
    cx: FilterCx,
    math_at: MathAt<'_>,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(FilterFn) -> Result<(), Error>,
) -> Result<Option<usize>, Error> {
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(MathAt { basis: None, ..math_at });
    if v.at_end()? {
        return Ok(None);
    }
    if v.eat_ident(b"none")? {
        return Ok(v.at_end()?.then_some(0));
    }
    let mut n = 0usize;
    while !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        let Some(item) = filter_fn(&mut v, cx)? else { return Ok(None) };
        f(item)?;
        n = n.saturating_add(1);
    }
    Ok(Some(n))
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// url か関数を 1 つ読む（読めなければ None）。
fn filter_fn(v: &mut Values<'_, '_>, cx: FilterCx) -> Result<Option<FilterFn>, Error> {
    let t = v.next()?;
    if t.kind == Kind::Url {
        return Ok(Some(FilterFn::Url { href: t.inner, escaped: t.escaped }));
    }
    if t.kind != Kind::Function {
        return Ok(None);
    }
    let src = v.s;
    let is = |w: &[u8]| ident_is(src, t.inner, t.escaped, w);
    let item = if is(b"url") {
        let a = v.next()?;
        if a.kind != Kind::Str {
            return Ok(None);
        }
        FilterFn::Url { href: a.inner, escaped: a.escaped }
    } else if is(b"blur") {
        if closed(v)? {
            return Ok(Some(FilterFn::Blur(Length::new(0.0, Unit::None))));
        }
        // 単位のない数は 0 だけ（属性でも。Chrome と同じ）
        match filter_len(v, false, cx)? {
            Some(l) => match v.not_negative(l) {
                Some(l) => FilterFn::Blur(plus_zero(l)),
                None => return Ok(None),
            },
            None => return Ok(None),
        }
    } else if is(b"hue-rotate") {
        if closed(v)? {
            return Ok(Some(FilterFn::HueRotate(0.0)));
        }
        match v.angle(false)? {
            // −0 は 0 にする（`+ 0.0` は −0 を 0 にし、ほかの値を変えない）
            Some(a) => FilterFn::HueRotate(a + 0.0),
            None => return Ok(None),
        }
    } else if is(b"drop-shadow") {
        match drop_shadow(v, cx)? {
            Some(d) => d,
            None => return Ok(None),
        }
    } else if let Some(kind) = amount_kind(&is) {
        if closed(v)? {
            return Ok(Some(FilterFn::Amount(kind, 1.0)));
        }
        let Some(x) = v.ratio()? else { return Ok(None) };
        let Some(x) = v.at_least(x, 0.0) else { return Ok(None) };
        // −0 は 0 にする（`+ 0.0` は −0 を 0 にし、ほかの値を変えない）
        let x = x + 0.0;
        FilterFn::Amount(kind, if kind.capped() { crate::math::min(x, 1.0) } else { x })
    } else {
        return Ok(None);
    };
    Ok(closed(v)?.then_some(item))
}

/// 量の関数の種類。
fn amount_kind(is: &dyn Fn(&[u8]) -> bool) -> Option<Amount> {
    Some(if is(b"brightness") {
        Amount::Brightness
    } else if is(b"contrast") {
        Amount::Contrast
    } else if is(b"grayscale") {
        Amount::Grayscale
    } else if is(b"invert") {
        Amount::Invert
    } else if is(b"opacity") {
        Amount::Opacity
    } else if is(b"saturate") {
        Amount::Saturate
    } else if is(b"sepia") {
        Amount::Sepia
    } else {
        return None;
    })
}

/// 関数の終わり（`)` か値の終わり）なら読んで真。
fn closed(v: &mut Values<'_, '_>) -> Result<bool, Error> {
    Ok(v.eat(Kind::RParen)? || v.at_end()?)
}

/// 長さ（% は受けない。単位のない数は `unitless` のときか 0。表示の領域の単位は `cx.viewport` のとき）。
fn filter_len(v: &mut Values<'_, '_>, unitless: bool, cx: FilterCx) -> Result<Option<Length>, Error> {
    let t = v.peek()?;
    if t.kind == Kind::Percentage {
        return Ok(None);
    }
    Ok(v.length(unitless)?.filter(|l| l.unit != Unit::Percent && (cx.viewport || !l.unit.viewport())))
}

/// `drop-shadow(<色>? && <長さ>{2,3})` の引数（関数の名前のあと）。
fn drop_shadow(v: &mut Values<'_, '_>, cx: FilterCx) -> Result<Option<FilterFn>, Error> {
    let mut color = try_color(v)?;
    let mut lens = [Length::new(0.0, Unit::None); 3];
    let mut n = 0usize;
    while let Some(slot) = lens.get_mut(n) {
        let mut probe = *v;
        match filter_len(&mut probe, cx.attr, cx)? {
            Some(l) => {
                // 3 つ目（σ）は、直に書いた負なら壊れた値、計算の答えなら 0
                let Some(l) = (if n == 2 { probe.not_negative(l) } else { Some(l) }) else { return Ok(None) };
                *slot = l;
                *v = probe;
                n = n.saturating_add(1);
            }
            None => break,
        }
    }
    if n < 2 {
        return Ok(None);
    }
    if color.is_none() {
        color = try_color(v)?;
    }
    let [dx, dy, std] = lens;
    Ok(Some(FilterFn::DropShadow { color, dx: plus_zero(dx), dy: plus_zero(dy), std: plus_zero(std) }))
}

/// 長さの −0 を 0 にする（`+ 0.0` は −0 を 0 にし、ほかの値を変えない）。
fn plus_zero(l: Length) -> Length {
    Length::new(l.value + 0.0, l.unit)
}

/// 色を読めれば読む（読めなければ進まない）。
fn try_color(v: &mut Values<'_, '_>) -> Result<Option<ColorValue>, Error> {
    let mut probe = *v;
    let c = probe.color()?;
    if c.is_some() {
        *v = probe;
    }
    Ok(c)
}

#[cfg(test)]
mod tests;
