//! 値の形の確かめ（カスケードで壊れた値を無視するため。FR-ST-15）。値そのものは、計算した値を求めるとき（木を作る段）に
//! 文脈（文字の大きさ・表示の領域）を使って読み直す。

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind as Tk, Lexer, Token, dashed, ident_is};
use crate::error::Error;
use crate::mem::MVec;
use crate::style::props::{BoxRule, Kind};
use crate::style::text;
use crate::values::{self, MathAt, Quantity, Unit, Values};
use crate::xml::lex::Span;

/// CSS の全体の言葉（どのプロパティにも書ける）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wide {
    Inherit,
    Initial,
    Unset,
    /// `revert`（SVG の既定の規則（UA の規則）に戻す。既定の規則のないプロパティは `unset` と同じ。ADR-116 (1)）
    Revert,
    /// `revert-layer`（その宣言がないものとして、弱い宣言に戻す。ADR-74）
    RevertLayer,
}

/// 値が CSS の全体の言葉だけか。
pub(crate) fn wide(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<Wide>, Error> {
    let mut v = Values::new(s, range, budget_ref(budget));
    let w = if v.eat_ident(b"inherit")? {
        Wide::Inherit
    } else if v.eat_ident(b"initial")? {
        Wide::Initial
    } else if v.eat_ident(b"unset")? {
        Wide::Unset
    } else if v.eat_ident(b"revert")? {
        Wide::Revert
    } else if v.eat_ident(b"revert-layer")? {
        Wide::RevertLayer
    } else {
        return Ok(None);
    };
    Ok(v.at_end()?.then_some(w))
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// 確かめる文脈。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ctx {
    /// プレゼンテーション属性か（`transform` 属性・`d` 属性は SVG の書き方）
    pub(crate) attr: bool,
    /// 単位のない長さを受けるか（属性はどれも受ける。CSS では SVG のプロパティだけ。ADR-74）
    pub(crate) unitless: bool,
    /// 数学の関数の答えの単位のない数を長さとして受けるか（SVG のプロパティとプレゼンテーション属性。`style` 属性の
    /// `font-size:calc(9)` は、直に書いた `font-size:9` と違って壊れた値。Chrome と同じ）
    pub(crate) numbers: bool,
    /// 表示の領域で決まる単位（vw など）を受けるか（文書の大きさが決まるとき）
    pub(crate) viewport: bool,
}

/// 値を読む口（数学の関数は形と型だけを確かめる）。
fn shaped<'s, 'b>(s: &'s [u8], range: Span, cx: Ctx, budget: &'b Budget<'b>) -> Values<'s, 'b> {
    Values::new(s, range, budget).with_math(MathAt::shape(cx.viewport, cx.numbers))
}

/// 0 以上の長さか割合。
fn len_from_zero(v: &mut Values<'_, '_>, cx: Ctx) -> Result<bool, Error> {
    Ok(len_of(v, cx)?.is_some_and(|l| v.not_negative(l).is_some()))
}

/// 部品の範囲：数学の関数なら、読み終えた所まで（ほかは字句 1 つ）。
fn part_span(v: &mut Values<'_, '_>, t: &crate::css::lex::Token) -> Result<Span, Error> {
    let end = if t.kind == Tk::Function { v.peek()?.span.start } else { t.span.end };
    Ok(Span { start: t.span.start, end })
}

/// 長さか割合（単位のない数は `cx.unitless` のとき。表示の領域の単位は `cx.viewport` のとき）。
fn len_of(v: &mut Values<'_, '_>, cx: Ctx) -> Result<Option<values::Length>, Error> {
    Ok(v.length(cx.unitless)?.filter(|l| cx.viewport || !l.unit.viewport()))
}

/// 形を確かめた結果（`@supports` の 3 値のため。単位 3 の 8 回目のレビュー）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    /// 壊れた値
    Bad,
    /// 形を確かめて受けた
    Sure,
    /// 形を確かめずに受けた（`Kind::Raw`・CSS の箱のプロパティの読めない部品・`offset` の道。Chrome が受けるかは分からない）
    Unsure,
}

impl Check {
    pub(crate) const fn of(b: bool) -> Check {
        if b { Check::Sure } else { Check::Bad }
    }
}

/// 値が `kind` の形か。
pub(crate) fn valid(kind: Kind, s: &[u8], range: Span, cx: Ctx, budget: &Budget<'_>) -> Result<bool, Error> {
    Ok(check(kind, s, range, cx, budget)? != Check::Bad)
}

/// 値が `kind` の形かを、確かめて受けたか・確かめずに受けたかと分けて返す。
pub(crate) fn check(kind: Kind, s: &[u8], range: Span, cx: Ctx, budget: &Budget<'_>) -> Result<Check, Error> {
    let budget = budget_ref(budget);
    match kind {
        Kind::Transform if cx.attr => return Ok(Check::of(values::transform_attr(s, range, budget)?.is_some())),
        Kind::Transform => return Ok(Check::of(values::transform_css_valid(s, range, cx.viewport, budget)?)),
        Kind::Translate => {
            let ok = values::translate_prop(s, range, cx.viewport, &|_, _| Some(0.0), budget)?.is_some();
            return Ok(Check::of(ok));
        }
        Kind::Rotate => {
            return Ok(Check::of(values::rotate_prop(s, range, MathAt::shape(cx.viewport, false), budget)?.is_some()));
        }
        Kind::Scale => {
            return Ok(Check::of(values::scale_prop(s, range, MathAt::shape(cx.viewport, false), budget)?.is_some()));
        }
        // `d` 属性はパスの書き方（SVG 2 では壊れた所までを描くので、形はパスを作る段で確かめる）
        Kind::Path if cx.attr => return Ok(Check::Sure),
        Kind::Font => return Ok(Check::of(font_parts(s, range, cx, budget)?.is_some())),
        // 文字の値（M5 の単位 S）
        Kind::FontVariant
        | Kind::FontSynthesis
        | Kind::Byte(_)
        | Kind::FontFeatures
        | Kind::FontVariations
        | Kind::FontSizeAdjust => return text::check(kind, s, range, cx, budget),
        // 画像の関数とグラデーションは引数を確かめずに受ける（`@supports` では分からない。単位 3 の 9 回目のレビュー）
        Kind::Background => {
            return Ok(match background_color(s, range, budget)? {
                None => Check::Bad,
                Some(b) if b.image & (IMAGE_GRADIENT | IMAGE_FUNCTION | IMAGE_UNCHECKED) != 0 => Check::Unsure,
                Some(_) => Check::Sure,
            });
        }
        Kind::BackgroundImage | Kind::MaskImage => {
            return Ok(match image_list(s, range, kind == Kind::MaskImage, budget)? {
                None => Check::Bad,
                Some(f) if f & (IMAGE_GRADIENT | IMAGE_FUNCTION | IMAGE_UNCHECKED) != 0 => Check::Unsure,
                Some(_) => Check::Sure,
            });
        }
        // mask のまとめ（画像の関数は引数を確かめずに受ける）
        Kind::Mask | Kind::WebkitMask => {
            return Ok(match mask_parts(s, range, kind == Kind::WebkitMask, cx.unitless, budget)? {
                None => Check::Bad,
                Some(m) if m.unsure || m.math => Check::Unsure,
                Some(_) => Check::Sure,
            });
        }
        Kind::MaskMode => return Ok(Check::of(mask_mode_list(s, range, budget)?)),
        // filter の url と関数の並び（関数の引数も確かめる。M4 の単位 B）
        Kind::Filter => {
            let fcx = values::filter::FilterCx { attr: cx.attr, viewport: cx.viewport };
            let math_at = MathAt::shape(cx.viewport, false);
            let n = values::filter::filter_list(s, range, fcx, math_at, budget, &mut |_| Ok(()))?;
            return Ok(Check::of(n.is_some()));
        }
        Kind::CssBox(rule) => {
            return Ok(match css_box(rule, s, range, cx, budget)? {
                None => Check::Bad,
                Some(b) if b.unknown => Check::Unsure,
                Some(_) => Check::Sure,
            });
        }
        Kind::Offset => {
            return Ok(match offset_form(s, range, cx, budget)? {
                None => Check::Bad,
                Some(true) => Check::Unsure,
                Some(false) => Check::Sure,
            });
        }
        _ => {}
    }
    // 破線は CSS でも単位のない数を受ける（SVG 2）
    let cx = if kind == Kind::Dasharray { Ctx { unitless: true, numbers: true, ..cx } } else { cx };
    let mut v = shaped(s, range, cx, budget);
    if v.at_end()? {
        return Ok(Check::Bad);
    }
    let ok = match kind {
        Kind::Paint => v.paint()?.is_some(),
        Kind::Color => v.color()?.is_some(),
        Kind::Opacity => v.ratio()?.is_some(),
        Kind::Length => len_of(&mut v, cx)?.is_some(),
        Kind::LengthNonNeg => len_from_zero(&mut v, cx)?,
        Kind::LengthAuto => v.eat_ident(b"auto")? || len_from_zero(&mut v, cx)?,
        Kind::SizeAuto => {
            v.eat_ident(b"auto")?
                || (!cx.attr && eat_any(&mut v, crate::style::props::SIZE_KEYWORDS)?)
                || (!cx.attr && calc_size(&mut v)?.is_some())
                || (!cx.attr && size_function(&mut v)?)
                || len_from_zero(&mut v, cx)?
        }
        // 負だけが壊れた値（0 以上 1 未満は継ぎ目がいつも bevel になる。SVG 2・Chrome と同じ）
        Kind::MiterLimit => v.number()?.is_some_and(|n| v.at_least(n, 0.0).is_some()),
        Kind::Keywords(list) => {
            let t = v.next()?;
            t.kind == Tk::Ident && list.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
        }
        Kind::UrlOrNone => v.eat_ident(b"none")? || url(&mut v)?,
        Kind::Dasharray => dash_form(&mut v, cx)?,
        Kind::FontFamily => font_family(&mut v, budget)?,
        Kind::FontSize => font_size(&mut v, cx)?,
        Kind::FontWeight => font_weight(&mut v)?,
        Kind::LineHeight => line_height(&mut v, cx)?,
        Kind::FontStyle => font_style(&mut v)?,
        Kind::FontStretch => {
            let t = v.peek()?;
            if t.kind == Tk::Ident {
                v.next()?;
                ident_is(s, t.inner, t.escaped, b"normal")
                    || crate::style::props::FONT_STRETCH.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
            } else {
                v.percent()?.is_some_and(|p| v.at_least(p, 0.0).is_some())
            }
        }
        Kind::Display => display(&mut v, budget)?,
        Kind::Overflow => {
            let mut n = 0u32;
            let mut ok = true;
            while !v.at_end()? {
                let t = v.next()?;
                n = n.saturating_add(1);
                if n > 2
                    || t.kind != Tk::Ident
                    || !crate::style::props::OVERFLOW.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
                {
                    ok = false;
                    break;
                }
            }
            ok && n > 0
        }
        Kind::Spacing => v.eat_ident(b"normal")? || len_of(&mut v, cx)?.is_some(),
        Kind::BaselineShift => {
            v.eat_ident(b"baseline")? || v.eat_ident(b"sub")? || v.eat_ident(b"super")? || len_of(&mut v, cx)?.is_some()
        }
        Kind::TransformOrigin => transform_origin(&mut v, cx, budget)?,
        Kind::PaintOrder => {
            if v.eat_ident(b"normal")? {
                true
            } else {
                let mut seen = [false; 3];
                let mut ok = true;
                let mut any = false;
                while !v.at_end()? {
                    let k = if v.eat_ident(b"fill")? {
                        0
                    } else if v.eat_ident(b"stroke")? {
                        1
                    } else if v.eat_ident(b"markers")? {
                        2
                    } else {
                        ok = false;
                        break;
                    };
                    match seen.get_mut(k) {
                        Some(x) if !*x => *x = true,
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                    any = true;
                }
                ok && any
            }
        }
        Kind::ClipPath => clip_path_form(&mut v, cx)?,
        Kind::Path => {
            // CSS の `d` は `none` か `path("…")`。文字列は最後までパスとして読めなければ壊れた値（Chrome と同じ。属性の `d`
            // と違い、誤りの前までを描かない。単位 3 の 9 回目のレビュー）
            if v.eat_ident(b"none")? {
                true
            } else {
                let t = v.next()?;
                if t.kind == Tk::Function && ident_is(s, t.inner, t.escaped, b"path") {
                    // 値の終わりで閉じない関数は閉じたものとする（CSS Syntax）
                    let a = v.next()?;
                    a.kind == Tk::Str && matches!(v.next()?.kind, Tk::RParen | Tk::Eof) && css_path_ok(s, a, budget)?
                } else {
                    false
                }
            }
        }
        Kind::Raw => {
            while !v.at_end()? {
                budget.spend(crate::cost::OP_STEP)?;
                let t = v.next()?;
                if matches!(t.kind, Tk::BadString | Tk::BadUrl) {
                    return Ok(Check::Bad);
                }
            }
            if v.at_end()? {
                return Ok(Check::Unsure);
            }
            false
        }
        Kind::Transform
        | Kind::Translate
        | Kind::Rotate
        | Kind::Scale
        | Kind::Font
        | Kind::FontVariant
        | Kind::FontSynthesis
        | Kind::Byte(_)
        | Kind::FontFeatures
        | Kind::FontVariations
        | Kind::FontSizeAdjust
        | Kind::Background
        | Kind::BackgroundImage
        | Kind::MaskImage
        | Kind::Mask
        | Kind::WebkitMask
        | Kind::MaskMode
        | Kind::CssBox(_)
        | Kind::Offset
        | Kind::Filter => false,
    };
    if !(ok && v.at_end()?) {
        return Ok(Check::Bad);
    }
    // clip-path の形の関数は引数を確かめずに受ける（`@supports` では分からない。単位 3 の 9 回目のレビュー。filter の関数は
    // M4 の単位 B から引数を確かめる）
    if kind == Kind::ClipPath && has_function(s, range, budget)? {
        return Ok(Check::Unsure);
    }
    Ok(Check::Sure)
}

/// `stroke-dasharray` の `none` か、負でない長さと割合の並び（数も書ける。SVG 2）。
#[inline(never)]
fn dash_form(v: &mut Values<'_, '_>, cx: Ctx) -> Result<bool, Error> {
    if v.eat_ident(b"none")? {
        return Ok(true);
    }
    let mut any = false;
    while !v.at_end()? {
        v.budget().spend(crate::cost::OP_STEP)?;
        if !len_from_zero(v, cx)? {
            return Ok(false);
        }
        any = true;
        if v.peek()?.kind == Tk::Comma {
            v.next()?;
            if v.at_end()? {
                return Ok(false);
            }
        }
    }
    Ok(any)
}

/// `clip-path` の `none`・url か、形の関数と箱の言葉（それぞれ高々 1 つ）。
#[inline(never)]
fn clip_path_form(v: &mut Values<'_, '_>, cx: Ctx) -> Result<bool, Error> {
    Ok(if v.eat_ident(b"none")? {
        true
    } else {
        // `shape()`（CSS Shapes 2）も受ける（まだ描かないので NotYet。単位 3 の 4 回目のレビュー）
        const FNS: &[&[u8]] = &[b"inset", b"circle", b"ellipse", b"polygon", b"path", b"rect", b"xywh", b"shape"];
        const BOXES: &[&[u8]] =
            &[b"fill-box", b"stroke-box", b"view-box", b"margin-box", b"border-box", b"padding-box", b"content-box"];
        if url(v)? {
            true
        } else {
            // 形の関数と箱の言葉を、それぞれ高々 1 つ（順は問わない）
            let (mut shape, mut boxed) = (0u32, 0u32);
            let mut ok = true;
            while !v.at_end()? {
                let t = v.next()?;
                match t.kind {
                    Tk::Function if FNS.iter().any(|w| ident_is(v.s, t.inner, t.escaped, w)) => {
                        shape = shape.saturating_add(1);
                        ok &= skip_args(v, cx)?;
                    }
                    Tk::Ident if BOXES.iter().any(|w| ident_is(v.s, t.inner, t.escaped, w)) => {
                        boxed = boxed.saturating_add(1);
                    }
                    _ => ok = false,
                }
                if !ok || shape > 1 || boxed > 1 {
                    ok = false;
                    break;
                }
            }
            ok && shape.saturating_add(boxed) > 0
        }
    })
}

/// CSS の `path("…")` の文字列（`a`）がパスのデータとして最後まで読めるか（escape を解いて読む。命令と座標は書かない）。
fn css_path_ok(s: &[u8], a: crate::css::lex::Token, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let mut verbs: crate::mem::MVec<'_, u8> = crate::mem::MVec::new(budget);
    let mut coords: crate::mem::MVec<'_, f64> = crate::mem::MVec::new(budget);
    let mut w = crate::geom::PathWriter::dry(&mut verbs, &mut coords);
    let r = if a.escaped {
        let mut text: crate::mem::MVec<'_, u8> = crate::mem::MVec::new(budget);
        for ch in crate::css::lex::decode_string(s, a.inner, budget) {
            let (b, k) = crate::css::select::utf8_pub(ch?);
            text.append_slice(b.get(..k).unwrap_or(&[]))?;
        }
        values::path::path_data(text.as_slice(), &mut w, budget)?
    } else {
        values::path::path_data(a.inner.of(s), &mut w, budget)?
    };
    Ok(matches!(r, values::path::Parsed::Complete))
}

/// sumie が読まないので壊れた値にした形か（関数（var・env・attr・読まない色の関数・3 次元の変形など）か、長さとして
/// 読まない単位（dvw・cqw など）の次元、システムの色と `-webkit-` の言葉（ADR-66 (4)）、有限でない数（ADR-32。度に直すと
/// 有限でない角度（`1e308turn`）も。Chrome は頭打ちにして受ける）を含む）。
/// `@supports` では偽でなく分からない（Chrome は受けうる。ADR-106 (4)(b)。単位 3 の 9・10 回目のレビュー）。字句ごとに払う。
pub(crate) fn unread(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<bool, Error> {
    const OTHER_UNITS: &[&[u8]] =
        &[b"deg", b"grad", b"rad", b"turn", b"s", b"ms", b"hz", b"khz", b"dpi", b"dpcm", b"dppx", b"x", b"fr"];
    let budget = budget_ref(budget);
    let mut lex = Lexer::over(s, range, budget);
    // 数学の関数があったか・要素の文脈に依る計算を読まない所（色の成分・`font-variation-settings` など）か
    let (mut math, mut fixed) = (false, false);
    loop {
        budget.spend(cost::OP_STEP)?;
        let t = lex.next()?;
        let math_call = is_math_call(s, &t);
        math |= math_call;
        fixed |= t.kind == Tk::Str || (t.kind == Tk::Function && named(s, &t, &[b"rgb", b"rgba", b"hsl", b"hsla"]));
        match t.kind {
            Tk::Eof => return Ok(false),
            // 数学の関数は読み切る（中の `sibling-index()` のような知らない関数は、ここで続けて見る）
            Tk::Function if math_call => {}
            Tk::Number | Tk::Percentage | Tk::Dimension if !t.finite => return Ok(true),
            Tk::Ident
                if SYSTEM_COLORS.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
                    || t.inner.of(s).get(..8).is_some_and(|h| h.eq_ignore_ascii_case(b"-webkit-")) =>
            {
                return Ok(true);
            }
            // url()・path()（CSS の d の文字列は最後まで読む）・filter の関数（M4 の単位 B から引数を確かめる。引数の中の関数は
            // この走査が見る）のほかの関数は、sumie が読み切らない形がある（anchor-size() の式・色の関数の `from` なども）
            Tk::Function
                if !ident_is(s, t.inner, t.escaped, b"url")
                    && !ident_is(s, t.inner, t.escaped, b"path")
                    && !values::filter::FUNCTIONS.iter().any(|w| ident_is(s, t.inner, t.escaped, w)) =>
            {
                return Ok(true);
            }
            Tk::Dimension => {
                let mut v = Values::new(s, t.span, budget);
                let l = v.length(false)?;
                if math && fixed && l.is_some_and(|l| l.absolute_px().is_none()) {
                    return Ok(true);
                }
                if l.is_none() && !OTHER_UNITS.iter().any(|w| ident_is(s, t.inner, t.escaped, w)) {
                    return Ok(true);
                }
                let angle =
                    [b"deg".as_slice(), b"grad", b"rad", b"turn"].iter().any(|w| ident_is(s, t.inner, t.escaped, w));
                if angle && Values::new(s, t.span, budget).angle(false)?.is_none() {
                    return Ok(true);
                }
            }
            _ => {}
        }
    }
}

/// 展開したあとの壊れた値の見分け（[`late`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Late {
    /// sumie が読まない部分がない（本当に壊れた値）
    No,
    /// 読まない部分を、同じ型の読める値に置き換えた写しを作った。写しが正しい値なら、sumie が読まないだけの値
    Swapped,
    /// 何にでも展開される関数がある（Chrome は使うときまで形を確かめない）
    Any,
}

/// 値 `s` の `range` の中の、sumie が読まない部分（Chrome 159 の `CSS.supports` がどれかのプロパティで受けるもの）を、同じ型の読める値に
/// 置き換えて `out` に書く。関数の引数は確かめない。`viewport` は表示の領域で決まる単位を読めるか。
pub(crate) fn late(
    kind: Option<Kind>,
    s: &[u8],
    range: Span,
    viewport: bool,
    out: &mut MVec<'_, u8>,
    budget: &Budget<'_>,
) -> Result<Late, Error> {
    let budget = budget_ref(budget);
    let mut lex = Lexer::over(s, range, budget);
    out.clear();
    let mut from = range.start;
    let mut swapped = false;
    let mut math = false;
    loop {
        budget.spend(cost::OP_STEP)?;
        let t = lex.next()?;
        let mut end = t.span.end;
        let word = match t.kind {
            Tk::Eof => break,
            Tk::Function if is_math_call(s, &t) => {
                math = true;
                None
            }
            Tk::Function => match late_call(kind, s, &t, math, &mut lex, &mut end)? {
                Call::Any => return Ok(Late::Any),
                Call::Late(w) => Some(w),
                Call::Read => None,
            },
            Tk::Ident => late_word(kind, s, &t),
            // 太さは 1000 まで
            Tk::Number if !t.finite && kind != Some(Kind::FontWeight) => Some(NUMBER),
            Tk::Percentage if !t.finite => Some(PERCENT),
            Tk::Dimension => late_unit(s, &t, viewport, math, budget)?,
            _ => None,
        };
        let Some(w) = word else { continue };
        out.append_slice(Span { start: from, end: t.span.start }.of(s))?;
        if matches!(t.kind, Tk::Number | Tk::Percentage | Tk::Dimension) && s.get(t.span.start as usize) == Some(&b'-')
        {
            out.push(b'-')?;
        }
        out.append_slice(w)?;
        from = end;
        swapped = true;
    }
    if !swapped {
        return Ok(Late::No);
    }
    out.append_slice(Span { start: from, end: range.end }.of(s))?;
    Ok(Late::Swapped)
}

/// [`late`] が置き換える値。
const COLOR: &[u8] = b"red";
const NUMBER: &[u8] = b"1";
const PERCENT: &[u8] = b"1%";
const LENGTH: &[u8] = b"1px";
const ANGLE: &[u8] = b"1deg";
/// どのプロパティでも壊れた値
const BROKEN: &[u8] = b"!";

/// 関数の見分け。
enum Call {
    /// 読む関数か、Chrome も読まない関数（どちらもそのままにする）
    Read,
    /// 読まない関数と、置き換える値
    Late(&'static [u8]),
    /// 何にでも展開される関数
    Any,
}

/// 名前 `t` が `list` のどれかか。
fn named(s: &[u8], t: &Token, list: &[&[u8]]) -> bool {
    list.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
}

/// 計算する数学の関数か（`calc-size()` も）。
fn is_math_call(s: &[u8], t: &Token) -> bool {
    t.kind == Tk::Function && (named(s, t, &[b"calc-size"]) || values::calc::is_math(s, t))
}

/// 何にでも展開される関数か（`--` で始まる名前は `@function`）。
fn is_free_call(s: &[u8], t: &Token) -> bool {
    named(s, t, &[b"if"]) || dashed(s, t.inner, t.escaped)
}

/// 関数 `t` の見分け。読まない関数なら `lex` を引数の終わりまで進め、`end` をその位置にする。`math` は数学の関数のあとか（数学の関数は
/// 計算して読むので、中の読まない部分だけを置き換える）。
fn late_call(
    kind: Option<Kind>,
    s: &[u8],
    t: &Token,
    math: bool,
    lex: &mut Lexer<'_, '_>,
    end: &mut u32,
) -> Result<Call, Error> {
    const COLORS: &[&[u8]] =
        &[b"color", b"color-mix", b"lab", b"lch", b"oklab", b"oklch", b"hwb", b"light-dark", b"contrast-color"];
    const TRANSFORMS: &[&[u8]] = &[
        b"matrix3d",
        b"translate3d",
        b"translatez",
        b"scale3d",
        b"scalez",
        b"rotate3d",
        b"rotatex",
        b"rotatey",
        b"rotatez",
        b"perspective",
    ];
    if is_free_call(s, t) {
        return Ok(Call::Any);
    }
    let known = if named(s, t, COLORS) || (named(s, t, &[b"rgb", b"rgba", b"hsl", b"hsla"]) && is_relative(s, *lex)?) {
        // 書体の名前と紛れない
        Some(if matches!(kind, Some(Kind::Font | Kind::FontFamily)) { BROKEN } else { COLOR })
    } else if named(s, t, TRANSFORMS) {
        Some(b"matrix(1,0,0,1,0,0)".as_slice())
    } else if named(s, t, &[b"sibling-index", b"sibling-count"]) {
        Some(NUMBER)
    } else if named(s, t, &[b"anchor-size"]) {
        // 大きさの言葉を受けるプロパティだけ
        let size =
            matches!(kind, Some(Kind::SizeAuto | Kind::CssBox(BoxRule::Logical | BoxRule::Lengths { auto: true, .. })));
        Some(match (math, size) {
            (_, false) => BROKEN,
            (true, _) => LENGTH,
            _ => b"auto".as_slice(),
        })
    } else if named(s, t, &[b"shape"]) {
        Some(b"circle()".as_slice())
    } else if named(s, t, &[b"stylistic", b"styleset", b"character-variant", b"swash", b"ornaments", b"annotation"]) {
        Some(if kind == Some(Kind::FontVariant) { b"historical-forms".as_slice() } else { BROKEN })
    } else if named(s, t, &[b"paint"]) {
        Some(b"linear-gradient(red,red)".as_slice())
    } else if named(s, t, &[b"random"]) {
        // 型は引数で決まる
        None
    } else {
        return Ok(Call::Read);
    };
    // 長さ > 角度 > 割合 > 数 の順に、引数の中の単位で決める
    let (mut length, mut angle, mut percent) = (false, false, false);
    let mut depth = 1u32;
    while depth > 0 {
        lex.budget().spend(cost::OP_STEP)?;
        let u = lex.next()?;
        *end = u.span.end;
        match u.kind {
            Tk::Eof => break,
            Tk::Function if is_free_call(s, &u) => return Ok(Call::Any),
            Tk::Function | Tk::LParen => {
                length |= u.kind == Tk::Function && named(s, &u, &[b"anchor-size"]);
                depth = depth.saturating_add(1);
            }
            Tk::RParen => depth = depth.saturating_sub(1),
            Tk::Percentage => percent = true,
            Tk::Dimension => {
                let turn = named(s, &u, ANGLE_UNITS);
                angle |= turn;
                length |= !turn;
            }
            _ => {}
        }
    }
    Ok(Call::Late(match known {
        Some(w) => w,
        None if length => LENGTH,
        None if angle => ANGLE,
        None if percent => PERCENT,
        None => NUMBER,
    }))
}

/// 色の関数の引数（`lex` から）が、元の色から作る形（`from <色> …`）か。
fn is_relative(s: &[u8], mut lex: Lexer<'_, '_>) -> Result<bool, Error> {
    let mut from = false;
    loop {
        lex.budget().spend(cost::OP_STEP)?;
        let t = lex.next()?;
        match t.kind {
            Tk::Whitespace => {}
            Tk::Ident if !from && named(s, &t, &[b"from"]) => from = true,
            Tk::RParen | Tk::Eof => return Ok(false),
            _ => return Ok(from),
        }
    }
}

/// 読まない言葉（システムの色・`font` の部品の書体）に置き換える値。
fn late_word(kind: Option<Kind>, s: &[u8], t: &Token) -> Option<&'static [u8]> {
    if kind == Some(Kind::Font) {
        return named(s, t, &[b"-webkit-control", b"-webkit-small-control", b"-webkit-mini-control"])
            .then_some(b"1px serif".as_slice());
    }
    (named(s, t, SYSTEM_COLORS) || named(s, t, &[b"-webkit-link", b"-webkit-activelink"])).then_some(COLOR)
}

/// 角度の単位。
const ANGLE_UNITS: &[&[u8]] = &[b"deg", b"grad", b"rad", b"turn"];
/// 長さの単位：いつでも読むもの、表示の領域で決まるもの、読まないもの。
const READ_UNITS: &[&[u8]] =
    &[b"px", b"mm", b"cm", b"in", b"pt", b"pc", b"q", b"em", b"ex", b"ch", b"ic", b"cap", b"lh", b"rlh", b"rem"];
const VIEWPORT_UNITS: &[&[u8]] = &[b"vw", b"vh", b"vi", b"vb", b"vmin", b"vmax"];
const LATE_UNITS: &[&[u8]] = &[
    b"dvw", b"dvh", b"dvi", b"dvb", b"dvmin", b"dvmax", b"svw", b"svh", b"svi", b"svb", b"svmin", b"svmax", b"lvw",
    b"lvh", b"lvi", b"lvb", b"lvmin", b"lvmax", b"cqw", b"cqh", b"cqi", b"cqb", b"cqmin", b"cqmax", b"rcap", b"rch",
    b"rex", b"ric",
];

/// 字句の名前（次元の単位か、単位だけの名前）が、CSS の長さの単位か（sumie が読まないものも）。
pub(crate) fn length_unit(s: &[u8], t: &Token) -> bool {
    [READ_UNITS, VIEWPORT_UNITS, LATE_UNITS].iter().any(|list| named(s, t, list))
}

/// 読まない単位か、有限でない数の次元に置き換える値。`math` なら要素の文脈に依る単位も（色の成分・`font-variation-settings` などは、
/// 文脈に依る計算を読まない）。
fn late_unit(
    s: &[u8],
    t: &Token,
    viewport: bool,
    math: bool,
    budget: &Budget<'_>,
) -> Result<Option<&'static [u8]>, Error> {
    if named(s, t, ANGLE_UNITS) {
        let read = Values::new(s, t.span, budget_ref(budget)).angle(false)?.is_some();
        return Ok((!read).then_some(ANGLE));
    }
    let mut late = named(s, t, LATE_UNITS)
        || (named(s, t, VIEWPORT_UNITS) && !(viewport && t.finite))
        || (!t.finite && named(s, t, READ_UNITS));
    if math && !late {
        let l = Values::new(s, t.span, budget_ref(budget)).length(false)?;
        late = l.is_some_and(|l| l.absolute_px().is_none());
    }
    Ok(late.then_some(LENGTH))
}

/// システムの色（CSS Color 4 §6.2 と、古いシステムの色 §6.2.1。sumie は読まない：ADR-66 (4)）。
const SYSTEM_COLORS: &[&[u8]] = &[
    b"accentcolor",
    b"accentcolortext",
    b"activetext",
    b"buttonborder",
    b"buttonface",
    b"buttontext",
    b"canvas",
    b"canvastext",
    b"field",
    b"fieldtext",
    b"graytext",
    b"highlight",
    b"highlighttext",
    b"linktext",
    b"mark",
    b"marktext",
    b"selecteditem",
    b"selecteditemtext",
    b"visitedtext",
    b"activeborder",
    b"activecaption",
    b"appworkspace",
    b"background",
    b"buttonhighlight",
    b"buttonshadow",
    b"captiontext",
    b"inactiveborder",
    b"inactivecaption",
    b"inactivecaptiontext",
    b"infobackground",
    b"infotext",
    b"menu",
    b"menutext",
    b"scrollbar",
    b"threeddarkshadow",
    b"threedface",
    b"threedhighlight",
    b"threedlightshadow",
    b"threedshadow",
    b"window",
    b"windowframe",
    b"windowtext",
];

/// 色を 1 つ読む。sumie が読まない色（システムの色と、新しい色の関数）は、名前だけを見て読み飛ばす（色を使わず、値の形だけを見る所。
/// 新しい関数の引数は確かめない）。
pub(crate) fn any_color(v: &mut Values<'_, '_>) -> Result<bool, Error> {
    const WORDS: &[&[u8]] = &[b"-webkit-link", b"-webkit-activelink", b"-webkit-text", b"-webkit-focus-ring-color"];
    const NEW: &[&[u8]] =
        &[b"lab", b"lch", b"oklab", b"oklch", b"color", b"color-mix", b"light-dark", b"contrast-color"];
    // 元の色から作る形（`rgb(from …)`）
    const FROM: &[&[u8]] = &[b"rgb", b"rgba", b"hsl", b"hsla", b"hwb"];
    let mut known = *v;
    if known.color()?.is_some() {
        *v = known;
        return Ok(true);
    }
    let s = v.s;
    let t = v.next()?;
    let is = |words: &[&[u8]]| words.iter().any(|w| ident_is(s, t.inner, t.escaped, w));
    if t.kind == Tk::Ident {
        return Ok(is(SYSTEM_COLORS) || is(WORDS));
    }
    if t.kind != Tk::Function || !(is(NEW) || (is(FROM) && v.eat_ident(b"from")?)) {
        return Ok(false);
    }
    let mut depth = 1u32;
    loop {
        v.budget().spend(cost::OP_STEP)?;
        match v.next()?.kind {
            Tk::Eof => return Ok(true),
            Tk::Function | Tk::LParen | Tk::LBracket | Tk::LBrace => depth = depth.saturating_add(1),
            Tk::RParen | Tk::RBracket | Tk::RBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(true);
                }
            }
            Tk::BadString | Tk::BadUrl => return Ok(false),
            _ => {}
        }
    }
}

/// 値に `url()` でない関数があるか。字句ごとに払う。
fn has_function(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let mut lex = Lexer::over(s, range, budget);
    loop {
        budget.spend(cost::OP_STEP)?;
        let t = lex.next()?;
        match t.kind {
            Tk::Eof => return Ok(false),
            Tk::Function if !ident_is(s, t.inner, t.escaped, b"url") => return Ok(true),
            _ => {}
        }
    }
}

/// 言葉の並びのどれか 1 つを読む。
fn eat_any(v: &mut Values<'_, '_>, words: &[&[u8]]) -> Result<bool, Error> {
    for w in words {
        if v.eat_ident(w)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `url(...)` を 1 つ読む。
fn url(v: &mut Values<'_, '_>) -> Result<bool, Error> {
    let t = v.peek()?;
    match t.kind {
        Tk::Url => {
            v.next()?;
            Ok(true)
        }
        Tk::Function if ident_is(v.s, t.inner, t.escaped, b"url") => {
            v.next()?;
            let a = v.next()?;
            Ok(a.kind == Tk::Str && matches!(v.next()?.kind, Tk::RParen | Tk::Eof))
        }
        _ => Ok(false),
    }
}

/// 関数の引数を組の `)` まで飛ばす（かっこは種類ごとに組で）。大きさの決まらない文書で表示の領域の単位があれば偽。
fn skip_args(v: &mut Values<'_, '_>, cx: Ctx) -> Result<bool, Error> {
    let mut nest = crate::css::lex::Nest::new(v.budget());
    let mut ok = true;
    loop {
        let t = v.next()?;
        match t.kind {
            Tk::Eof => return Ok(ok),
            Tk::RParen if nest.top() => return Ok(ok),
            Tk::Dimension if !cx.viewport => {
                let is = |w: &[u8]| ident_is(v.s, t.inner, t.escaped, w);
                if is(b"vw") || is(b"vh") || is(b"vmin") || is(b"vmax") || is(b"vi") || is(b"vb") {
                    ok = false;
                }
            }
            _ => {}
        }
        nest.feed(&t)?;
    }
}

/// CSS の width・height の `calc-size()` を 1 つ読む：px（0 より小さいこともある）と、1 つ目の引数が割合に依るか。基準が大きさの言葉なら、式の書き方と型を
/// 確かめて 0（Chrome の SVG の図形と同じ。画像も描かない）。`calc-size()` でなければ何も読まずに None、書き方の壊れた値も None（読む前に
/// 戻す）。
pub(crate) fn calc_size(v: &mut Values<'_, '_>) -> Result<Option<(f64, bool)>, Error> {
    let is_call = |v: &mut Values<'_, '_>| -> Result<bool, Error> {
        let t = v.peek()?;
        Ok(t.kind == Tk::Function && ident_is(v.s, t.inner, t.escaped, b"calc-size"))
    };
    if !is_call(v)? {
        return Ok(None);
    }
    let back = *v;
    // 1 つ目の引数の入れ子の calc-size( を数える（再帰しない）
    let mut depth = 0u32;
    while is_call(v)? {
        v.next()?;
        depth = depth.saturating_add(1);
    }
    let word = eat_any(v, crate::style::props::SIZE_BASIS)?;
    let mut relative = false;
    let mut size = if word {
        Some(0.0)
    } else if v.eat_ident(b"any")? {
        None
    } else {
        let l = v.length(false)?.filter(|l| l.unit != Unit::None);
        relative = v.is_relative() || l.is_some_and(|l| l.unit == Unit::Percent);
        let Some(px) = l.and_then(|l| v.settled(l)) else {
            *v = back;
            return Ok(None);
        };
        Some(px)
    };
    for _ in 0..depth {
        let sum = if v.eat(Tk::Comma)? { v.sized(size)? } else { None };
        let Some(x) = sum else {
            *v = back;
            return Ok(None);
        };
        size = Some(if word { 0.0 } else { x });
    }
    Ok(size.map(|x| (x, relative && !word)))
}

/// width・height の大きさの関数で、Chrome が SVG の rect で `auto` と同じに扱うもの（単位 3 の 6・7 回目のレビュー）を 1 つ
/// 読む：fallback のない `anchor-size()`（anchor の名前と大きさの言葉をそれぞれ 1 つまで）。fallback のある `anchor-size()` は長さになり、
/// 読まない（偽を返す。字句は読み進めてよい：値は壊れたもの）。`calc-size()` は [`calc_size`]。
pub(crate) fn size_function(v: &mut Values<'_, '_>) -> Result<bool, Error> {
    let t = v.peek()?;
    if t.kind != Tk::Function {
        return Ok(false);
    }
    if ident_is(v.s, t.inner, t.escaped, b"anchor-size") {
        v.next()?;
        let (mut name, mut size) = (false, false);
        loop {
            let t = v.next()?;
            match t.kind {
                Tk::RParen | Tk::Eof => return Ok(true),
                Tk::Ident
                    if !size
                        && crate::style::props::ANCHOR_SIZES.iter().any(|w| ident_is(v.s, t.inner, t.escaped, w)) =>
                {
                    size = true;
                }
                Tk::Ident if !name && v.s.get(t.inner.start as usize..).is_some_and(|b| b.starts_with(b"--")) => {
                    name = true;
                }
                // fallback（長さになる）と、ほかの字句（壊れた値）
                _ => return Ok(false),
            }
        }
    }
    Ok(false)
}

/// `offset` のまとめの形（CSS Motion Path 1 §2.6：`[ 位置? [ 道 [ 距離 || 回転 ]? ]? ]! [ / anchor ]?`）を確かめ、要素を
/// 動かしうるかを返す（壊れた値は None）。道のない形（位置・`auto`・`normal`・`none`・箱の言葉と距離）は Chrome の文法で
/// 確かめて Some(false)（Chrome でも SVG の要素は動かない）。道の関数（`path()`・`ray()`・`url()`・基本の形）か、道のあとの距離・回転が
/// あれば、中身を確かめずに Some(true)（効けば NotYet。`@supports` では分からない）。読めない字句は、道の関数があれば
/// Some(true)、なければ壊れた値（Chrome は壊れた値を捨てて前の宣言を生かす。単位 3 の 6〜8 回目のレビュー）。字句ごとに払う。
pub(crate) fn offset_form(s: &[u8], range: Span, cx: Ctx, budget: &Budget<'_>) -> Result<Option<bool>, Error> {
    const BOXES: &[&[u8]] =
        &[b"content-box", b"padding-box", b"border-box", b"margin-box", b"fill-box", b"stroke-box", b"view-box"];
    let budget = budget_ref(budget);
    let cx = Ctx { unitless: false, ..cx };
    let mut v = Values::new(s, range, budget);
    if v.at_end()? {
        return Ok(None);
    }
    // 位置（`auto`・`normal` か 1〜4 つの項）。3 つの項は形を確かめない（Some(None)）
    let position = |v: &mut Values<'_, '_>, words: bool| -> Result<Option<Option<bool>>, Error> {
        if words && (v.eat_ident(b"auto")? || v.eat_ident(b"normal")?) {
            return Ok(Some(Some(true)));
        }
        // 項の種類：0 横の言葉（left・right）、1 縦の言葉（top・bottom）、2 center、3 長さか割合
        let mut items = [0u8; 4];
        let mut n = 0usize;
        while n < 4 {
            budget.spend(cost::OP_STEP)?;
            let item = if v.eat_ident(b"left")? || v.eat_ident(b"right")? {
                0
            } else if v.eat_ident(b"top")? || v.eat_ident(b"bottom")? {
                1
            } else if v.eat_ident(b"center")? {
                2
            } else if len_of(v, cx)?.is_some() {
                3
            } else {
                break;
            };
            if let Some(x) = items.get_mut(n) {
                *x = item;
            }
            n = n.saturating_add(1);
        }
        let [a, b, c, d] = items;
        Ok(match n {
            0 => None,
            1 => Some(Some(true)),
            // 言葉 2 つは順を問わない（同じ向きの 2 つは書けない）。長さを含む形は 横、縦 の順
            2 => Some(Some(match (a, b) {
                (0, 0) | (1, 1) => false,
                (0..=2, 0..=2) => true,
                (x, y) => matches!(x, 0 | 2 | 3) && matches!(y, 1..=3),
            })),
            3 => Some(None),
            // 言葉 長さ 言葉 長さ（横と縦が 1 つずつ）
            _ => Some(Some(a <= 1 && c <= 1 && a != c && b == 3 && d == 3)),
        })
    };
    let mut unsure = false;
    // 位置
    let placed = match position(&mut v, true)? {
        Some(Some(false)) => return Ok(None),
        Some(None) => {
            unsure = true;
            true
        }
        Some(Some(true)) => true,
        None => false,
    };
    // 道（関数・url・`none`）と箱の言葉（どちらも 1 つまで、順を問わない）
    let (mut func, mut none, mut boxed) = (false, false, false);
    loop {
        budget.spend(cost::OP_STEP)?;
        let t = v.peek()?;
        if !func && !none && matches!(t.kind, Tk::Function | Tk::Url) {
            v.next()?;
            if t.kind == Tk::Function {
                skip_args(&mut v, cx)?;
            }
            func = true;
        } else if !func && !none && !boxed && v.eat_ident(b"none")? {
            none = true;
        } else if !boxed && !none && eat_any(&mut v, BOXES)? {
            boxed = true;
        } else {
            break;
        }
    }
    // 距離と回転（道のあとだけ。どちらも 1 つまで、順を問わない）
    let (mut distance, mut rotate) = (false, false);
    if func || none || boxed {
        loop {
            budget.spend(cost::OP_STEP)?;
            if !distance && len_of(&mut v, cx)?.is_some() {
                distance = true;
            } else if !rotate && (v.eat_ident(b"auto")? || v.eat_ident(b"reverse")?) {
                rotate = true;
                v.angle(false)?;
            } else if !rotate && v.angle(false)?.is_some() {
                rotate = true;
                let _ = v.eat_ident(b"auto")? || v.eat_ident(b"reverse")?;
            } else {
                break;
            }
        }
    }
    // anchor（`auto` か位置。`normal` は書けない。前に位置も道もなければ壊れた値：`]!`。単位 3 の 9 回目のレビュー）
    let mut anchored = false;
    if v.peek()?.is_delim(b'/') {
        v.next()?;
        if !(placed || func || none || boxed) {
            return Ok(None);
        }
        if !v.eat_ident(b"auto")? {
            anchored = true;
            match position(&mut v, false)? {
                None | Some(Some(false)) => return Ok(if func { Some(true) } else { None }),
                Some(None) => unsure = true,
                Some(Some(true)) => {}
            }
        }
    }
    if !v.at_end()? {
        return Ok(if func { Some(true) } else { None });
    }
    // 箱の言葉と距離だけなら Chrome でも動かない（単位 3 の 7 回目のレビュー）。`none` のあとの距離・回転と、箱の言葉のあとの
    // 回転は確かめていないので、動かしうるとみなす。箱の言葉に auto でない anchor を添えると Chrome は動かす（単位 3 の 10 回目の
    // レビュー）
    Ok(Some(func || unsure || (none && (distance || rotate)) || (boxed && (rotate || anchored))))
}

/// `font-style`：`normal`・`italic`・`oblique <角度 -90deg〜90deg>?`（CSS Fonts 4 §2.4）。
fn font_style(v: &mut Values<'_, '_>) -> Result<bool, Error> {
    if v.eat_ident(b"normal")? || v.eat_ident(b"italic")? {
        return Ok(true);
    }
    if !v.eat_ident(b"oblique")? {
        return Ok(false);
    }
    if matches!(v.peek()?.kind, Tk::Dimension | Tk::Function) {
        return Ok(v.oblique()?.is_some());
    }
    Ok(true)
}

/// `display`（CSS Display 3）：昔の 1 つの言葉か、外の言葉・中の言葉（・`list-item`）を 1 つずつ順を問わずに。
fn display(v: &mut Values<'_, '_>, budget: &Budget<'_>) -> Result<bool, Error> {
    // `run-in` と ruby の内側の `ruby-base`・`ruby-base-container`・`ruby-text-container` は Chrome が壊れた値にする（Chrome に
    // 寄せる。ADR-74 (12)・ADR-76 (5) を改める。単位 3 の 10・11 回目のレビュー）
    const OUTSIDE: &[&[u8]] = &[b"block", b"inline"];
    const INSIDE: &[&[u8]] = &[b"flow", b"flow-root", b"table", b"flex", b"grid", b"ruby", b"math"];
    const SINGLE: &[&[u8]] = &[b"ruby", b"ruby-text", b"math", b"flow"];
    let s = v.s;
    let first = v.peek()?;
    if first.kind != Tk::Ident {
        return Ok(false);
    }
    // 1 つの言葉
    let one = |t: &crate::css::lex::Token| {
        crate::style::props::DISPLAY.iter().chain(SINGLE).any(|w| ident_is(s, t.inner, t.escaped, w))
    };
    let (mut outside, mut inside, mut item) = (false, None::<bool>, false);
    let mut n = 0u32;
    let mut single = false;
    while !v.at_end()? {
        budget.spend(crate::cost::OP_STEP)?;
        let t = v.next()?;
        if t.kind != Tk::Ident {
            return Ok(false);
        }
        n = n.saturating_add(1);
        let is = |w: &[u8]| ident_is(s, t.inner, t.escaped, w);
        if n == 1 && one(&t) {
            single = true;
        }
        if OUTSIDE.iter().any(|w| is(w)) && !outside {
            outside = true;
        } else if INSIDE.iter().any(|w| is(w)) && inside.is_none() {
            inside = Some(is(b"flow") || is(b"flow-root"));
        } else if is(b"list-item") && !item {
            item = true;
        } else if n > 1 || !single {
            return Ok(false);
        }
    }
    Ok(match n {
        1 => single || outside || inside.is_some() || item,
        // list-item と組む中の言葉は flow か flow-root だけ。list-item なしは 2 つまで
        2 | 3 => (item && inside.is_none_or(|f| f)) || (!item && n == 2 && outside && inside.is_some()),
        _ => false,
    })
}

/// 書体の名前に使えない言葉（CSS の全体の言葉と `default`。CSS Fonts 4 §2.1）。
const RESERVED_FAMILY: &[&[u8]] =
    &[b"inherit", b"initial", b"unset", b"revert", b"revert-layer", b"revert-rule", b"default"];

/// 後ろに言葉を続けて名前にできない総称の言葉（`serif bold` は壊れた値。`emoji One`・`ui-serif x` は名前になる。Chrome と同じ）。
const LONE_FAMILY: &[&[u8]] =
    &[b"serif", b"sans-serif", b"cursive", b"fantasy", b"monospace", b"system-ui", b"math", b"-webkit-body"];

/// 書体の名前の並び（文字列か、ident の続き。`,` で区切る）。ident 1 つだけの名前に全体の言葉は書けない。
fn font_family(v: &mut Values<'_, '_>, budget: &Budget<'_>) -> Result<bool, Error> {
    // 0：名前を待つ、1：文字列のあと、2：ident の続きのあと
    let mut state = 0u8;
    let mut idents = 0u32;
    let mut reserved = false;
    let mut lone = false;
    let mut any = false;
    while !v.at_end()? {
        budget.spend(crate::cost::OP_STEP)?;
        let t = v.next()?;
        let is = |words: &[&[u8]]| words.iter().any(|w| ident_is(v.s, t.inner, t.escaped, w));
        match (t.kind, state) {
            (Tk::Str, 0) => {
                state = 1;
                any = true;
            }
            (Tk::Ident, 0 | 2) => {
                if state == 0 {
                    idents = 0;
                    reserved = false;
                    lone = is(LONE_FAMILY);
                } else if lone {
                    return Ok(false);
                }
                idents = idents.saturating_add(1);
                reserved |= is(RESERVED_FAMILY);
                state = 2;
                any = true;
            }
            (Tk::Comma, 1 | 2) => {
                if state == 2 && idents == 1 && reserved {
                    return Ok(false);
                }
                state = 0;
            }
            _ => return Ok(false),
        }
    }
    if state == 2 && idents == 1 && reserved {
        return Ok(false);
    }
    Ok(any && state != 0)
}

/// 文字の大きさの言葉。
const FONT_SIZE_WORDS: &[&[u8]] = &[
    b"math",
    b"xx-small",
    b"x-small",
    b"small",
    b"medium",
    b"large",
    b"x-large",
    b"xx-large",
    b"xxx-large",
    b"-webkit-xxx-large",
    b"larger",
    b"smaller",
];

fn font_size(v: &mut Values<'_, '_>, cx: Ctx) -> Result<bool, Error> {
    let t = v.peek()?;
    if t.kind == Tk::Ident {
        v.next()?;
        return Ok(FONT_SIZE_WORDS.iter().any(|w| ident_is(v.s, t.inner, t.escaped, w)));
    }
    len_from_zero(v, cx)
}

fn font_weight(v: &mut Values<'_, '_>) -> Result<bool, Error> {
    let t = v.peek()?;
    if t.kind == Tk::Ident {
        v.next()?;
        let words = [b"normal".as_slice(), b"bold", b"bolder", b"lighter"];
        return Ok(words.iter().any(|w| ident_is(v.s, t.inner, t.escaped, w)));
    }
    Ok(v.weight_number()?.is_some())
}

/// `line-height`：`normal`・負でない数・負でない長さか割合。
fn line_height(v: &mut Values<'_, '_>, cx: Ctx) -> Result<bool, Error> {
    if v.eat_ident(b"normal")? {
        return Ok(true);
    }
    Ok(match v.quantity()? {
        Some(Quantity::Number(n)) => v.at_least(n, 0.0).is_some(),
        Some(Quantity::Length(l)) => (cx.viewport || !l.unit.viewport()) && v.not_negative(l).is_some(),
        _ => false,
    })
}

/// `transform-origin`（CSS Transforms 1 §6）：1 つ・2 つ（横・縦。言葉 2 つは順を問わない）・それに長さ。
fn transform_origin(v: &mut Values<'_, '_>, cx: Ctx, budget: &Budget<'_>) -> Result<bool, Error> {
    // 項の種類：0 横の言葉（left・right）、1 縦の言葉（top・bottom）、2 center、3 長さか割合
    let mut items = [0u8; 3];
    let mut n = 0usize;
    let mut third_is_length = false;
    while !v.at_end()? {
        budget.spend(crate::cost::OP_STEP)?;
        if n >= 3 {
            return Ok(false);
        }
        let item = if v.eat_ident(b"left")? || v.eat_ident(b"right")? {
            0
        } else if v.eat_ident(b"top")? || v.eat_ident(b"bottom")? {
            1
        } else if v.eat_ident(b"center")? {
            2
        } else {
            if n == 2 {
                // 3 つ目の長さに割合は書けない
                v.percents_of(None);
            }
            match len_of(v, cx)? {
                Some(l) => {
                    if n == 2 {
                        third_is_length = l.unit != Unit::Percent;
                    }
                    3
                }
                None => return Ok(false),
            }
        };
        if let Some(x) = items.get_mut(n) {
            *x = item;
        }
        n = n.saturating_add(1);
    }
    let [a, b, _] = items;
    let pair_ok = || match (a, b) {
        // 言葉 2 つは順を問わない（同じ向きの 2 つは書けない）
        (0, 0) | (1, 1) => false,
        (0..=2, 0..=2) => true,
        // 長さを含む形は 横、縦 の順
        (x, y) => matches!(x, 0 | 2 | 3) && matches!(y, 1..=3),
    };
    Ok(match n {
        1 => true,
        2 => pair_ok(),
        3 => pair_ok() && third_is_length,
        _ => false,
    })
}

/// `font` のまとめの書き方を長い名前ごとの範囲に分けたもの（書いていないものは None）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FontParts {
    pub(crate) style: Option<Span>,
    pub(crate) variant: Option<Span>,
    pub(crate) weight: Option<Span>,
    pub(crate) stretch: Option<Span>,
    pub(crate) size: Option<Span>,
    pub(crate) line_height: Option<Span>,
    pub(crate) family: Option<Span>,
    /// システムの書体の言葉（`caption` など。環境で決まるので、どの長い名前も初期の値にする。ADR-74）
    pub(crate) system: bool,
}

/// 文字の幅の言葉（`font-stretch`）。
const STRETCH: &[&[u8]] = &[
    b"ultra-condensed",
    b"extra-condensed",
    b"condensed",
    b"semi-condensed",
    b"semi-expanded",
    b"expanded",
    b"extra-expanded",
    b"ultra-expanded",
];

/// `font`（CSS Fonts 4 §2.8）：`[ 字形 || small-caps || 太さ || 幅 ]? 大きさ [ / 行の高さ ]? 書体の並び` か、システムの
/// 書体の言葉。長い名前ごとの範囲に分ける。
pub(crate) fn font_parts(s: &[u8], range: Span, cx: Ctx, budget: &Budget<'_>) -> Result<Option<FontParts>, Error> {
    let budget = budget_ref(budget);
    let cx = Ctx { unitless: false, numbers: false, ..cx };
    let mut v = shaped(s, range, cx, budget);
    let mut p = FontParts::default();
    let first = v.peek()?;
    if first.kind == Tk::Ident
        && [b"caption".as_slice(), b"icon", b"menu", b"message-box", b"small-caption", b"status-bar"]
            .iter()
            .any(|w| ident_is(s, first.inner, first.escaped, w))
    {
        v.next()?;
        p.system = true;
        return Ok(v.at_end()?.then_some(p));
    }
    // 頭の 4 つ（どれも 1 度だけ。`normal` はどれにも数える）
    let mut count = 0u32;
    while count < 4 {
        budget.spend(crate::cost::OP_STEP)?;
        let t = v.peek()?;
        let is = |w: &[u8]| t.kind == Tk::Ident && ident_is(s, t.inner, t.escaped, w);
        if is(b"normal") {
            v.next()?;
        } else if p.style.is_none() && (is(b"italic") || is(b"oblique")) {
            v.next()?;
            let mut span = t.span;
            if is(b"oblique") {
                // 次が角度なら `oblique` の角度、ほかの長さなら文字の大きさ
                let a = v.peek()?;
                let angle = [b"deg".as_slice(), b"grad", b"rad", b"turn"];
                if a.kind == Tk::Dimension && angle.iter().any(|w| ident_is(s, a.inner, a.escaped, w)) {
                    if v.oblique()?.is_none() {
                        return Ok(None);
                    }
                    span.end = a.span.end;
                } else if a.kind == Tk::Function && v.oblique()?.is_some() {
                    span.end = part_span(&mut v, &a)?.end;
                }
            }
            p.style = Some(span);
        } else if p.variant.is_none() && is(b"small-caps") {
            v.next()?;
            p.variant = Some(t.span);
        } else if p.weight.is_none()
            && (is(b"bold")
                || is(b"bolder")
                || is(b"lighter")
                || (t.kind == Tk::Number && t.finite && (1.0..=1000.0).contains(&t.value)))
        {
            v.next()?;
            p.weight = Some(t.span);
        } else if p.weight.is_none() && t.kind == Tk::Function && v.weight_number()?.is_some() {
            p.weight = Some(part_span(&mut v, &t)?);
        } else if p.stretch.is_none() && STRETCH.iter().any(|w| is(w)) {
            v.next()?;
            p.stretch = Some(t.span);
        } else {
            break;
        }
        count = count.saturating_add(1);
    }
    // 大きさ（書かなければ壊れている）
    let t = v.peek()?;
    let size_ok = if t.kind == Tk::Ident {
        v.next()?;
        FONT_SIZE_WORDS.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
    } else {
        len_from_zero(&mut v, cx)?
    };
    if !size_ok {
        return Ok(None);
    }
    p.size = Some(part_span(&mut v, &t)?);
    if v.peek()?.is_delim(b'/') {
        v.next()?;
        let lh = v.peek()?;
        if !line_height(&mut v, cx)? {
            return Ok(None);
        }
        p.line_height = Some(part_span(&mut v, &lh)?);
    }
    let f = v.peek()?;
    if f.kind == Tk::Eof {
        return Ok(None);
    }
    let family = Span { start: f.span.start, end: range.end.max(f.span.start) };
    let mut fv = Values::new(s, family, budget);
    if !font_family(&mut fv, budget)? {
        return Ok(None);
    }
    p.family = Some(family);
    Ok(Some(p))
}

/// CSS の箱のプロパティの値を確かめた結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BoxCheck {
    /// 読めた部品が初期の値と同じ絵になる
    pub(crate) same: bool,
    /// 読めない部品がある（Chrome は受けうる。同じ絵になるかは分からない）
    pub(crate) unknown: bool,
}

impl BoxCheck {
    /// 初期の値と同じ絵になると分かるか。
    pub(crate) const fn plain(self) -> bool {
        self.same && !self.unknown
    }
}

/// CSS の箱のプロパティの値を Chrome と同じ形で確かめ、初期の値と同じ絵になるかを返す（壊れた値は None：宣言ごと捨てる。
/// [`BoxRule`]。宣言ごとに 1 度だけ求める。ADR-103）。字句ごとに払う。
pub(crate) fn css_box(
    rule: BoxRule,
    s: &[u8],
    range: Span,
    cx: Ctx,
    budget: &Budget<'_>,
) -> Result<Option<BoxCheck>, Error> {
    let budget = budget_ref(budget);
    const LINE: &[&[u8]] =
        &[b"none", b"hidden", b"dotted", b"dashed", b"solid", b"double", b"groove", b"ridge", b"inset", b"outset"];
    const WIDTHS: &[&[u8]] = &[b"thin", b"medium", b"thick"];
    let mut v = Values::new(s, range, budget);
    if v.at_end()? {
        return Ok(None);
    }
    // 線の形の言葉を 1 つ読む（読めたら Some(同じ絵か)）。outline は auto も受け、hidden は受けない
    let style = |v: &mut Values<'_, '_>, outline: bool| -> Result<Option<bool>, Error> {
        let t = v.peek()?;
        if t.kind != Tk::Ident {
            return Ok(None);
        }
        let is = |w: &[u8]| ident_is(s, t.inner, t.escaped, w);
        if outline && is(b"auto") {
            v.next()?;
            return Ok(Some(false));
        }
        for w in LINE {
            if is(w) && !(outline && *w == b"hidden") {
                v.next()?;
                return Ok(Some(*w == b"none" || *w == b"hidden"));
            }
        }
        Ok(None)
    };
    // 読めない部品（sumie が読まない色の関数・ほかの関数・知らない単位の次元・知らない言葉）を 1 つ読み飛ばす。Chrome は
    // 受けうるので壊れた値にせず、同じ絵にならないとみなす（NotYet。単位 3 の 7 回目のレビュー）。形の誤り（負の値・
    // 2 つ目の太さなど）だけを壊れた値にする
    let unknown_piece = |v: &mut Values<'_, '_>, idents: bool| -> Result<bool, Error> {
        let t = v.peek()?;
        match t.kind {
            Tk::Function => {
                v.next()?;
                skip_args(v, cx)?;
                Ok(true)
            }
            Tk::Dimension => {
                v.next()?;
                Ok(true)
            }
            Tk::Ident if idents => {
                v.next()?;
                Ok(true)
            }
            _ => Ok(false),
        }
    };
    let mut unknown = false;
    let out = match rule {
        BoxRule::BorderLine | BoxRule::OutlineLine => {
            let outline = rule == BoxRule::OutlineLine;
            let (mut width, mut line, mut color) = (false, None::<bool>, false);
            // 2 つ目の太さ・形・色と、負か割合の太さは壊れた値（Chrome と同じ。読めない部品として読み飛ばさない。単位 3 の
            // 8 回目のレビュー）
            while !v.at_end()? {
                budget.spend(crate::cost::OP_STEP)?;
                if let Some(n) = style(&mut v, outline)? {
                    if line.is_some() {
                        return Ok(None);
                    }
                    line = Some(n);
                    continue;
                }
                if eat_any(&mut v, WIDTHS)? {
                    if width {
                        return Ok(None);
                    }
                    width = true;
                    continue;
                }
                if let Some(l) = len_of(&mut v, cx)? {
                    if width || l.value < 0.0 || l.unit == Unit::Percent {
                        return Ok(None);
                    }
                    width = true;
                    continue;
                }
                let mut probe = v;
                if probe.color()?.is_some() {
                    if color {
                        return Ok(None);
                    }
                    v = probe;
                    color = true;
                    continue;
                }
                if unknown_piece(&mut v, true)? {
                    unknown = true;
                    continue;
                }
                return Ok(None);
            }
            Some(line.unwrap_or(true))
        }
        BoxRule::Styles(_) | BoxRule::OutlineStyle => {
            let (max, outline) = match rule {
                BoxRule::Styles(max) => (max, false),
                _ => (1, true),
            };
            let mut n = 0u8;
            let mut same = true;
            while !v.at_end()? {
                budget.spend(crate::cost::OP_STEP)?;
                let Some(x) = style(&mut v, outline)? else { return Ok(None) };
                n = n.saturating_add(1);
                same &= x;
            }
            (n >= 1 && n <= max).then_some(same)
        }
        BoxRule::Lengths { max, auto, neg } => {
            let mut n = 0u8;
            let mut same = true;
            while !v.at_end()? {
                budget.spend(crate::cost::OP_STEP)?;
                if auto && v.eat_ident(b"auto")? {
                } else if let Some(l) = len_of(&mut v, cx)? {
                    if !neg && l.value < 0.0 {
                        return Ok(None);
                    }
                    same &= l.value == 0.0;
                } else if unknown_piece(&mut v, false)? {
                    unknown = true;
                } else {
                    return Ok(None);
                }
                n = n.saturating_add(1);
            }
            (n >= 1 && n <= max).then_some(same)
        }
        BoxRule::Radius { max, slash } => {
            let (mut n, mut m, mut after) = (0u8, 0u8, false);
            let mut same = true;
            while !v.at_end()? {
                budget.spend(crate::cost::OP_STEP)?;
                let t = v.peek()?;
                if slash && !after && n >= 1 && t.is_delim(b'/') {
                    v.next()?;
                    after = true;
                    continue;
                }
                if let Some(l) = len_of(&mut v, cx)? {
                    if l.value < 0.0 {
                        return Ok(None);
                    }
                    same &= l.value == 0.0;
                } else if unknown_piece(&mut v, false)? {
                    unknown = true;
                } else {
                    return Ok(None);
                }
                if after {
                    m = m.saturating_add(1);
                } else {
                    n = n.saturating_add(1);
                }
            }
            (n >= 1 && n <= max && (!after || (m >= 1 && m <= max))).then_some(same)
        }
        BoxRule::NoneOnly => {
            let none = v.eat_ident(b"none")? && v.at_end()?;
            while !v.at_end()? {
                budget.spend(crate::cost::OP_STEP)?;
                if matches!(v.next()?.kind, Tk::BadString | Tk::BadUrl) {
                    return Ok(None);
                }
            }
            Some(none)
        }
        BoxRule::Logical => {
            // 負の長さは読めない部品を試す前に壊れた値（単位 3 の 8 回目のレビュー）
            if v.eat_ident(b"auto")? || eat_any(&mut v, crate::style::props::SIZE_KEYWORDS)? {
                Some(false)
            } else if let Some(l) = len_of(&mut v, cx)? {
                (l.value >= 0.0).then_some(false)
            } else if unknown_piece(&mut v, false)? {
                unknown = true;
                Some(false)
            } else {
                None
            }
        }
        BoxRule::Keyword { words, neutral } => {
            let t = v.next()?;
            let ok = t.kind == Tk::Ident && words.iter().any(|w| ident_is(s, t.inner, t.escaped, w));
            ok.then(|| ident_is(s, t.inner, t.escaped, neutral))
        }
        BoxRule::Gutter => {
            if v.eat_ident(b"auto")? {
                Some(true)
            } else {
                let (mut stable, mut both) = (false, false);
                while !v.at_end()? {
                    budget.spend(crate::cost::OP_STEP)?;
                    if !stable && v.eat_ident(b"stable")? {
                        stable = true;
                    } else if !both && v.eat_ident(b"both-edges")? {
                        both = true;
                    } else {
                        return Ok(None);
                    }
                }
                stable.then_some(false)
            }
        }
    };
    Ok(if v.at_end()? { out.map(|same| BoxCheck { same, unknown }) } else { None })
}

#[cfg(test)]
mod tests;

/// `background` のまとめの読み（最後の層の色の範囲と、グラデーションの層があるか）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Background {
    pub(crate) color: Option<Span>,
    /// 画像の層の印（[`IMAGE_GRADIENT`]・[`IMAGE_DATA`]・[`IMAGE_FUNCTION`]・[`IMAGE_UNCHECKED`]・[`IMAGE_MODIFIED`]）
    pub(crate) image: u8,
}

/// 画像の層にグラデーションがある（関数の引数の中も）。
pub(crate) const IMAGE_GRADIENT: u8 = 1;
/// 画像の層に `data:` の画像がある（Chrome は img の中でも描く）。
pub(crate) const IMAGE_DATA: u8 = 2;
/// 画像の層に `image()`（色の画像など。Chrome は描く）がある（単位 3 の 5 回目のレビュー）。
pub(crate) const IMAGE_FUNCTION: u8 = 4;
/// 画像の層に引数を確かめない関数（`image-set()` などの包む関数・mask の `light-dark()`）がある（`@supports` では分からない。
/// C2b-B の 2 回目のレビュー。ADR-138）。
pub(crate) const IMAGE_UNCHECKED: u8 = 8;
/// 画像の url に URL の要求の修飾子（`cross-origin()` など）がある（形は確かめた。mask はまだ描かない：url ただ 1 つでない。
/// ADR-140）。
pub(crate) const IMAGE_MODIFIED: u8 = 16;

/// `referrer-policy()` の言葉（Referrer Policy §3）。
const REFERRER_POLICIES: &[&[u8]] = &[
    b"no-referrer",
    b"no-referrer-when-downgrade",
    b"same-origin",
    b"origin",
    b"strict-origin",
    b"origin-when-cross-origin",
    b"strict-origin-when-cross-origin",
    b"unsafe-url",
];

/// グラデーションの関数の名前。
const GRADIENTS: &[&[u8]] = &[
    b"linear-gradient",
    b"radial-gradient",
    b"conic-gradient",
    b"repeating-linear-gradient",
    b"repeating-radial-gradient",
    b"repeating-conic-gradient",
    b"-webkit-linear-gradient",
    b"-webkit-radial-gradient",
    b"-webkit-repeating-linear-gradient",
    b"-webkit-repeating-radial-gradient",
    b"-webkit-gradient",
];

/// 画像を包む関数の名前（引数の中のグラデーションと url を見る）。接頭辞のない `cross-fade()` と `element()` は Chrome では
/// 壊れた値（単位 3 の 4 回目のレビュー）。
const IMAGE_WRAPPERS: &[&[u8]] = &[b"image", b"image-set", b"-webkit-image-set", b"-webkit-cross-fade"];

/// URL が `data:` で始まるか（Chrome の URL の読みと同じく、頭の C0 の制御の字と空白を除き、どこにある ASCII の tab・LF・CR も
/// 除いてから見る。単位 3 の 5 回目・6 回目のレビュー）。
pub(crate) fn starts_data(b: &[u8], budget: &Budget<'_>) -> Result<bool, Error> {
    let mut head = [0u8; 5];
    let mut n = 0usize;
    let mut leading = true;
    let mut meter = crate::xml::lex::ScanMeter::new(0, b.len());
    for (i, &c) in b.iter().enumerate() {
        meter.pay(budget, i)?;
        if leading && c <= 0x20 {
            continue;
        }
        leading = false;
        if matches!(c, b'\t' | b'\n' | b'\r') {
            continue;
        }
        let Some(x) = head.get_mut(n) else { break };
        *x = c;
        n = n.saturating_add(1);
    }
    Ok(n == 5 && head.eq_ignore_ascii_case(b"data:"))
}

/// 部分が画像（`none`・url・グラデーション・画像を包む関数）なら、その印（[`IMAGE_GRADIENT`]・[`IMAGE_DATA`]・
/// [`IMAGE_FUNCTION`]・[`IMAGE_UNCHECKED`]・[`IMAGE_MODIFIED`]）。画像でなければ
/// None。包む関数は引数の中のグラデーションの関数と `data:` の url を探す。
fn image_flags(s: &[u8], p: &Part, budget: &Budget<'_>) -> Result<Option<u8>, Error> {
    let budget = budget_ref(budget);
    let is_fn = |t: &crate::css::lex::Token, names: &[&[u8]]| {
        t.kind == Tk::Function && names.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
    };
    // url（字句の url か、文字列の url() 関数）が data: か
    let data_url = |t: &crate::css::lex::Token, lex: &mut Lexer<'_, '_>| -> Result<bool, Error> {
        let text = |sp: Span| s.get(sp.start as usize..sp.end as usize).unwrap_or(&[]);
        // escape を含む url は中身を読み直さず、data: とみなす（まだ描かない側に倒す）
        if t.kind == Tk::Url {
            return Ok(t.escaped || starts_data(text(t.inner), budget)?);
        }
        if is_fn(t, &[b"url"]) {
            loop {
                let a = lex.next()?;
                match a.kind {
                    Tk::Whitespace => continue,
                    Tk::Str => return Ok(a.escaped || starts_data(text(a.inner), budget)?),
                    _ => return Ok(false),
                }
            }
        }
        // 画像を包む関数（image-set など）の引数の文字列も URL（単位 3 の 6 回目のレビュー）
        if t.kind == Tk::Str {
            return Ok(t.escaped || starts_data(text(t.inner), budget)?);
        }
        Ok(false)
    };
    if p.t.kind == Tk::Ident && ident_is(s, p.t.inner, p.t.escaped, b"none") {
        return Ok(Some(0));
    }
    if is_fn(&p.t, GRADIENTS) {
        return Ok(Some(IMAGE_GRADIENT));
    }
    if p.t.kind == Tk::Url {
        let mut lex = Lexer::over(s, p.span, budget);
        let t = lex.next()?;
        return Ok(Some(if data_url(&t, &mut lex)? { IMAGE_DATA } else { 0 }));
    }
    // url( の関数は文字列 1 つと、URL の要求の修飾子（`cross-origin(anonymous | use-credentials)`・`integrity(<文字列>)`・
    // `referrer-policy(<言葉>)` を、それぞれ 1 度まで・順は自由）だけ（前後の空白はよい。`url("#a" foo)`・壊れた修飾子は壊れた
    // 値。Chrome と同じ。C2b-B の 2〜4 回目のレビュー。ADR-138〜ADR-140）。修飾子があれば [`IMAGE_MODIFIED`]
    if is_fn(&p.t, &[b"url"]) {
        let mut lex = Lexer::over(s, p.span, budget);
        let _ = lex.next()?;
        let mut next = || -> Result<crate::css::lex::Token, Error> {
            loop {
                budget.spend(cost::OP_STEP)?;
                let t = lex.next()?;
                if t.kind != Tk::Whitespace {
                    return Ok(t);
                }
            }
        };
        let a = next()?;
        if a.kind != Tk::Str {
            return Ok(None);
        }
        let ident = |t: &crate::css::lex::Token, words: &[&[u8]]| {
            t.kind == Tk::Ident && words.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
        };
        let (mut seen, mut flags) = (0u8, 0u8);
        loop {
            let t = next()?;
            if t.kind == Tk::RParen {
                if next()?.kind != Tk::Eof {
                    return Ok(None);
                }
                break;
            }
            // 値の終わりで閉じない関数は閉じたものとする（CSS Syntax）
            if t.kind == Tk::Eof {
                break;
            }
            let bit = if is_fn(&t, &[b"cross-origin"]) {
                1u8
            } else if is_fn(&t, &[b"integrity"]) {
                2
            } else if is_fn(&t, &[b"referrer-policy"]) {
                4
            } else {
                return Ok(None);
            };
            if seen & bit != 0 {
                return Ok(None);
            }
            seen |= bit;
            let arg = next()?;
            let ok = match bit {
                1 => ident(&arg, &[b"anonymous", b"use-credentials"]),
                2 => arg.kind == Tk::Str,
                _ => ident(&arg, REFERRER_POLICIES),
            };
            if !ok || !matches!(next()?.kind, Tk::RParen | Tk::Eof) {
                return Ok(None);
            }
            flags |= IMAGE_MODIFIED;
        }
        let data =
            a.escaped || starts_data(s.get(a.inner.start as usize..a.inner.end as usize).unwrap_or(&[]), budget)?;
        return Ok(Some(flags | if data { IMAGE_DATA } else { 0 }));
    }
    if !is_fn(&p.t, IMAGE_WRAPPERS) {
        return Ok(None);
    }
    // 包む関数：引数の中を字句ごとに見る（どの字句でも 1 つ進む）。`image()` はどこにあっても印にする（色の画像も描く）。
    // 引数の形は確かめない（[`IMAGE_UNCHECKED`]）
    let mut lex = Lexer::over(s, p.span, budget);
    let head = lex.next()?;
    let mut flags = IMAGE_UNCHECKED | if is_fn(&head, &[b"image"]) { IMAGE_FUNCTION } else { 0 };
    loop {
        budget.spend(cost::OP_STEP)?;
        let t = lex.next()?;
        if t.kind == Tk::Eof {
            break;
        }
        if is_fn(&t, GRADIENTS) {
            flags |= IMAGE_GRADIENT;
        } else if is_fn(&t, &[b"image"]) {
            flags |= IMAGE_FUNCTION;
        } else if data_url(&t, &mut lex)? {
            flags |= IMAGE_DATA;
        }
    }
    Ok(Some(flags))
}

/// `background-image`・`mask-image` の値（`,` で分けた層ごとに画像 1 つ）を確かめ、画像の印（[`IMAGE_GRADIENT`]・
/// [`IMAGE_DATA`] など）を返す（壊れていれば None）。`mask` なら `light-dark()` も確かめずに画像として受ける（mask の層には色が
/// ない。Chrome は受ける。ADR-138）。
pub(crate) fn image_list(s: &[u8], range: Span, mask: bool, budget: &Budget<'_>) -> Result<Option<u8>, Error> {
    let budget = budget_ref(budget);
    let mut lex = Lexer::over(s, range, budget);
    let mut flags = 0u8;
    let mut in_layer = false;
    loop {
        budget.spend(cost::OP_STEP)?;
        let t = lex.next()?;
        match t.kind {
            Tk::Eof => return Ok(in_layer.then_some(flags)),
            Tk::Whitespace => continue,
            Tk::Comma => {
                if !in_layer {
                    return Ok(None);
                }
                in_layer = false;
                continue;
            }
            Tk::BadString | Tk::BadUrl => return Ok(None),
            _ => {}
        }
        if in_layer {
            return Ok(None);
        }
        // 部分（関数なら対応する `)` まで）
        let mut end = t.span.end;
        if t.kind == Tk::Function {
            let mut depth = 1u32;
            loop {
                let u = lex.next()?;
                match u.kind {
                    Tk::Eof => {
                        end = range.end;
                        break;
                    }
                    Tk::Function | Tk::LParen | Tk::LBracket | Tk::LBrace => depth = depth.saturating_add(1),
                    Tk::RParen | Tk::RBracket | Tk::RBrace => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            end = u.span.end;
                            break;
                        }
                    }
                    Tk::BadString | Tk::BadUrl => return Ok(None),
                    _ => {}
                }
            }
        }
        let p = Part::of(s, Span { start: t.span.start, end }, budget)?;
        if mask && light_dark(s, &p) {
            flags |= IMAGE_UNCHECKED;
        } else {
            match image_flags(s, &p, budget)? {
                Some(f) => flags |= f,
                None => return Ok(None),
            }
        }
        in_layer = true;
    }
}

/// 部分が `light-dark()` の関数か（mask の画像の位置では、引数を確かめずに画像として受ける）。
fn light_dark(s: &[u8], p: &Part) -> bool {
    p.t.kind == Tk::Function && ident_is(s, p.t.inner, p.t.escaped, b"light-dark")
}

/// まとめの部分（字句 1 つか、関数なら対応する `)` まで）と、その頭の字句（範囲から読み直す）。
#[derive(Debug, Clone, Copy)]
struct Part {
    t: crate::css::lex::Token,
    span: Span,
}

impl Part {
    fn of(s: &[u8], span: Span, budget: &Budget<'_>) -> Result<Part, Error> {
        let mut v = Values::new(s, span, budget_ref(budget));
        Ok(Part { t: v.peek()?, span })
    }
}

/// `background` のまとめ（CSS Backgrounds 3 §3.10）の形を確かめ、最後の層の色の範囲とグラデーションの層があるかを返す（形が
/// 壊れていれば None）。層は `,` で分け、層ごとに 画像（`none`・`url()`・グラデーション・`image-set()` など）・位置（続いた
/// `<bg-position>`）と、その直後の `/` と大きさ（負でない長さか割合か `auto` を 2 つまで、か `cover`・`contain`）・繰り返し
/// （`repeat-x`・`repeat-y` か、続いた 2 つまでの言葉）・付き方・箱 2 つまでを、それぞれ 1 度まで。色は最後の層に 1 つまで
/// （Chrome と同じ。ADR-99 (4)・ADR-101）。
pub(crate) fn background_color(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<Background>, Error> {
    let budget = budget_ref(budget);
    let mut lex = Lexer::over(s, range, budget);
    let mut out = Background { color: None, image: 0 };
    let mut layer: crate::mem::MVec<'_, Span> = crate::mem::MVec::new(budget);
    let mut ended = false;
    let mut last_layer = false;
    while !ended {
        // 層を 1 つ集める
        layer.clear();
        loop {
            let t = lex.next()?;
            match t.kind {
                Tk::Eof => {
                    ended = true;
                    last_layer = true;
                    break;
                }
                Tk::Comma => break,
                Tk::Whitespace => continue,
                Tk::BadString | Tk::BadUrl => return Ok(None),
                _ => {}
            }
            let mut end = t.span.end;
            if t.kind == Tk::Function {
                let mut depth = 1u32;
                loop {
                    let u = lex.next()?;
                    match u.kind {
                        Tk::Eof => {
                            end = range.end;
                            break;
                        }
                        Tk::Function | Tk::LParen | Tk::LBracket | Tk::LBrace => depth = depth.saturating_add(1),
                        Tk::RParen | Tk::RBracket | Tk::RBrace => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                end = u.span.end;
                                break;
                            }
                        }
                        Tk::BadString | Tk::BadUrl => return Ok(None),
                        _ => {}
                    }
                }
            } else if matches!(t.kind, Tk::LParen | Tk::LBracket | Tk::LBrace) {
                return Ok(None);
            }
            layer.push(Span { start: t.span.start, end })?;
        }
        match layer_of(s, layer.as_slice(), last_layer, budget)? {
            Some((color, image)) => {
                if last_layer {
                    out.color = color;
                }
                out.image |= image;
            }
            None => return Ok(None),
        }
    }
    Ok(Some(out))
}

/// 位置と大きさの長さの部分か：長さか割合（負でもよい）・0 の数か、長さか割合の calc()・min()・max()・clamp()（中に長さでない
/// 次元があれば壊れた値。字句をなめるだけの緩い確かめ。単位 3 の 4 回目のレビュー）。`background` のまとめが使う（`mask` の
/// まとめは数学の関数を確かめずに受けてまだ描かない：[`mask_layer_of`]）。
fn position_length(s: &[u8], p: &Part, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let fname = |p: &Part, w: &[u8]| p.t.kind == Tk::Function && ident_is(s, p.t.inner, p.t.escaped, w);
    if [b"calc".as_slice(), b"min", b"max", b"clamp"].iter().any(|w| fname(p, w)) {
        let mut lex = Lexer::over(s, p.span, budget);
        let _ = lex.next()?;
        let mut length = false;
        loop {
            budget.spend(cost::OP_STEP)?;
            let t = lex.next()?;
            match t.kind {
                Tk::Eof => return Ok(length),
                Tk::Percentage => length = true,
                Tk::Dimension => {
                    let mut v = Values::new(s, t.span, budget);
                    if v.length(false)?.is_none() {
                        return Ok(false);
                    }
                    length = true;
                }
                _ => {}
            }
        }
    }
    // 有限でない数（`1e400`）は壊れた値（FR-ST-15。Chrome と同じ。C2b-B の 1 回目のレビュー）
    match p.t.kind {
        Tk::Percentage => Ok(p.t.finite),
        Tk::Number => Ok(p.t.finite && p.t.value == 0.0),
        Tk::Dimension => {
            let mut v = Values::new(s, p.span, budget);
            Ok(v.length(false)?.is_some() && v.at_end()?)
        }
        _ => Ok(false),
    }
}

/// 1 つの層を確かめる（色の範囲と画像の印。壊れていれば None）。部分は範囲で受け、頭の字句をその都度読み直す。
fn layer_of(s: &[u8], spans: &[Span], last: bool, budget: &Budget<'_>) -> Result<Option<(Option<Span>, u8)>, Error> {
    let budget = budget_ref(budget);
    if spans.is_empty() {
        return Ok(None);
    }
    let part = |i: usize| -> Result<Option<Part>, Error> {
        match spans.get(i) {
            Some(&sp) => Ok(Some(Part::of(s, sp, budget)?)),
            None => Ok(None),
        }
    };
    let is = |p: &Part, w: &[u8]| p.t.kind == Tk::Ident && ident_is(s, p.t.inner, p.t.escaped, w);
    let lp = |p: &Part| position_length(s, p, budget);
    let h = |p: &Part| is(p, b"left") || is(p, b"right");
    let vt = |p: &Part| is(p, b"top") || is(p, b"bottom");
    let c = |p: &Part| is(p, b"center");
    let pos_token = |p: &Part| -> Result<bool, Error> { Ok(h(p) || vt(p) || c(p) || lp(p)?) };
    let mut color: Option<Span> = None;
    let (mut image, mut position, mut repeat, mut attach, mut boxes) = (false, false, false, false, 0u8);
    let mut flags = 0u8;
    let mut i = 0usize;
    while let Some(p) = part(i)? {
        budget.spend(cost::OP_STEP)?;
        // 色（最後の層だけ。1 つまで）
        if matches!(p.t.kind, Tk::Hash | Tk::Ident | Tk::Function) && {
            let mut v = Values::new(s, p.span, budget);
            v.color()?.is_some() && v.at_end()?
        } {
            if !last || color.is_some() {
                return Ok(None);
            }
            color = Some(p.span);
            i = i.saturating_add(1);
            continue;
        }
        // 画像（包む関数の引数の中のグラデーションと data: の url も印にする）
        if let Some(f) = image_flags(s, &p, budget)? {
            if image {
                return Ok(None);
            }
            image = true;
            flags |= f;
            i = i.saturating_add(1);
            continue;
        }
        // 位置（続いた 4 つまでの字句）と、直後の `/` と大きさ
        if pos_token(&p)? {
            if position {
                return Ok(None);
            }
            position = true;
            let mut run: [Option<Part>; 4] = [None; 4];
            let mut n = 0usize;
            while n < 4 {
                match part(i)? {
                    Some(q) if pos_token(&q)? => {
                        if let Some(slot) = run.get_mut(n) {
                            *slot = Some(q);
                        }
                        n = n.saturating_add(1);
                        i = i.saturating_add(1);
                    }
                    _ => break,
                }
            }
            if !position_ok(run.get(..n).unwrap_or(&[]), &h, &vt, &c, &lp)? {
                return Ok(None);
            }
            if part(i)?.is_some_and(|q| q.t.kind == Tk::Delim && q.t.is_delim(b'/')) {
                i = i.saturating_add(1);
                if part(i)?.is_some_and(|q| is(&q, b"cover") || is(&q, b"contain")) {
                    i = i.saturating_add(1);
                    continue;
                }
                let mut k = 0u32;
                while k < 2 {
                    match part(i)? {
                        Some(q) if is(&q, b"auto") || (lp(&q)? && q.t.value >= 0.0) => {
                            k = k.saturating_add(1);
                            i = i.saturating_add(1);
                        }
                        _ => break,
                    }
                }
                if k == 0 {
                    return Ok(None);
                }
            }
            continue;
        }
        // 繰り返し（repeat-x・repeat-y は 1 つで、ほかは続いた 2 つまで）
        if is(&p, b"repeat-x") || is(&p, b"repeat-y") {
            if repeat {
                return Ok(None);
            }
            repeat = true;
            i = i.saturating_add(1);
            continue;
        }
        let rep = |q: &Part| is(q, b"repeat") || is(q, b"space") || is(q, b"round") || is(q, b"no-repeat");
        if rep(&p) {
            if repeat {
                return Ok(None);
            }
            repeat = true;
            i = i.saturating_add(1);
            if part(i)?.is_some_and(|q| rep(&q)) {
                i = i.saturating_add(1);
            }
            continue;
        }
        if is(&p, b"scroll") || is(&p, b"fixed") || is(&p, b"local") {
            if attach {
                return Ok(None);
            }
            attach = true;
            i = i.saturating_add(1);
            continue;
        }
        // 箱（background-origin と background-clip。clip は text と border-area も。Chrome と同じ）
        if is(&p, b"border-box")
            || is(&p, b"padding-box")
            || is(&p, b"content-box")
            || is(&p, b"text")
            || is(&p, b"border-area")
        {
            if boxes >= 2 {
                return Ok(None);
            }
            boxes = boxes.saturating_add(1);
            i = i.saturating_add(1);
            continue;
        }
        return Ok(None);
    }
    Ok(Some((color, flags)))
}

/// 続いた位置の字句が `<bg-position>` の形か（1 つ：どれでも。2 つ：言葉どうしは横 2 つ・縦 2 つでなければ順を問わず、長さを
/// 含めば 1 つ目が横（left・center・right・長さ）で 2 つ目が縦（top・center・bottom・長さ）。3・4 つ：`center` か「言葉
/// 長さ?」の 2 つの組で、横と縦が 1 つずつ）。
fn position_ok(
    run: &[Option<Part>],
    h: &dyn Fn(&Part) -> bool,
    v: &dyn Fn(&Part) -> bool,
    c: &dyn Fn(&Part) -> bool,
    lp: &dyn Fn(&Part) -> Result<bool, Error>,
) -> Result<bool, Error> {
    let kw = |p: &Part| h(p) || v(p) || c(p);
    match run {
        [Some(_)] => Ok(true),
        [Some(a), Some(b)] => {
            if kw(a) && kw(b) {
                return Ok(!(h(a) && h(b)) && !(v(a) && v(b)));
            }
            Ok((h(a) || c(a) || lp(a)?) && (v(b) || c(b) || lp(b)?))
        }
        _ => {
            // 組の種類：1 横・2 縦・3 center
            let mut kinds = [0u8; 2];
            let mut count = 0usize;
            let mut i = 0usize;
            while let Some(Some(p)) = run.get(i) {
                let kind = if c(p) {
                    3
                } else if h(p) {
                    1
                } else if v(p) {
                    2
                } else {
                    return Ok(false);
                };
                i = i.saturating_add(1);
                if kind != 3
                    && let Some(Some(q)) = run.get(i)
                    && !kw(q)
                    && lp(q)?
                {
                    i = i.saturating_add(1);
                }
                match kinds.get_mut(count) {
                    Some(k) => *k = kind,
                    None => return Ok(false),
                }
                count = count.saturating_add(1);
            }
            let [a, b] = kinds;
            Ok(count == 2 && (a != b || a == 3))
        }
    }
}

/// `mask`・`-webkit-mask` のまとめの値（[`mask_parts`]）。範囲は頭の層のもの。
#[derive(Debug, Clone, Copy)]
pub(crate) struct MaskParts {
    /// 画像（`none`・url・画像の関数）の範囲（書かなければ None）
    pub(crate) image: Option<Span>,
    /// mask-mode の言葉（alpha・luminance・match-source）の範囲（書かなければ None）
    pub(crate) mode: Option<Span>,
    /// 層の数
    pub(crate) layers: u32,
    /// 引数を確かめない画像の関数（グラデーション・image-set・light-dark() など）がある
    pub(crate) unsure: bool,
    /// 位置か大きさに数学の関数（calc() など）がある（Chrome が受けるかは型と形で決まる：確かめずに受け、まだ描かない）
    pub(crate) math: bool,
}

/// `mask`（と属性）・`-webkit-mask` のまとめ（CSS Masking 1 §7.1）の形を確かめる（壊れていれば None）。層は `,` で分け、層
/// ごとに 画像（`none`・`url()`・画像の関数）・位置（続いた `<bg-position>`）と直後の `/` と大きさ・繰り返し・箱 2 つまで・
/// 合成（add・subtract・intersect・exclude）・mode（alpha・luminance・match-source）を、それぞれ 1 度まで（順は問わない）。
/// 箱は `mask` が border-box・padding-box・content-box・fill-box・stroke-box・view-box と no-clip（1 つまで）、`-webkit-mask`
/// が border-box・padding-box・content-box・border・padding・content と text（1 つまで）。`unitless`（プレゼンテーション属性）
/// なら位置と大きさに単位のない数も受ける。位置と大きさの数学の関数は確かめずに受ける（[`MaskParts::math`]）。Chrome と同じ
/// （scratchpad の c2bb-gram の照らし。ADR-136・ADR-137）。
pub(crate) fn mask_parts(
    s: &[u8],
    range: Span,
    webkit: bool,
    unitless: bool,
    budget: &Budget<'_>,
) -> Result<Option<MaskParts>, Error> {
    let budget = budget_ref(budget);
    let mut lex = Lexer::over(s, range, budget);
    let mut out = MaskParts { image: None, mode: None, layers: 0, unsure: false, math: false };
    let mut layer: crate::mem::MVec<'_, Span> = crate::mem::MVec::new(budget);
    let mut ended = false;
    while !ended {
        // 層を 1 つ集める（`background` のまとめと同じ分け方）
        layer.clear();
        loop {
            let t = lex.next()?;
            match t.kind {
                Tk::Eof => {
                    ended = true;
                    break;
                }
                Tk::Comma => break,
                Tk::Whitespace => continue,
                Tk::BadString | Tk::BadUrl => return Ok(None),
                _ => {}
            }
            let mut end = t.span.end;
            if t.kind == Tk::Function {
                let mut depth = 1u32;
                loop {
                    let u = lex.next()?;
                    match u.kind {
                        Tk::Eof => {
                            end = range.end;
                            break;
                        }
                        Tk::Function | Tk::LParen | Tk::LBracket | Tk::LBrace => depth = depth.saturating_add(1),
                        Tk::RParen | Tk::RBracket | Tk::RBrace => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                end = u.span.end;
                                break;
                            }
                        }
                        Tk::BadString | Tk::BadUrl => return Ok(None),
                        _ => {}
                    }
                }
            } else if matches!(t.kind, Tk::LParen | Tk::LBracket | Tk::LBrace) {
                return Ok(None);
            }
            layer.push(Span { start: t.span.start, end })?;
        }
        let Some(l) = mask_layer_of(s, layer.as_slice(), webkit, unitless, budget)? else {
            return Ok(None);
        };
        if out.layers == 0 {
            (out.image, out.mode) = (l.image, l.mode);
        }
        out.unsure |= l.unsure;
        out.math |= l.math;
        out.layers = out.layers.saturating_add(1);
    }
    Ok(Some(out))
}

/// 位置と大きさに書ける CSS の数学の関数（CSS Values 4。mask のまとめでは確かめずに受ける）。
const MATH_FUNCTIONS: &[&[u8]] = &[
    b"calc",
    b"-webkit-calc",
    b"min",
    b"max",
    b"clamp",
    b"round",
    b"mod",
    b"rem",
    b"abs",
    b"sign",
    b"sin",
    b"cos",
    b"tan",
    b"asin",
    b"acos",
    b"atan",
    b"atan2",
    b"pow",
    b"sqrt",
    b"hypot",
    b"log",
    b"exp",
];

/// mask の層 1 つ（[`mask_layer_of`]）。
struct MaskLayer {
    image: Option<Span>,
    mode: Option<Span>,
    unsure: bool,
    math: bool,
}

/// mask の層 1 つを確かめる（画像と mode の範囲と、引数を確かめない画像の関数・数学の関数があるか。壊れていれば None）。
fn mask_layer_of(
    s: &[u8],
    spans: &[Span],
    webkit: bool,
    unitless: bool,
    budget: &Budget<'_>,
) -> Result<Option<MaskLayer>, Error> {
    let budget = budget_ref(budget);
    if spans.is_empty() {
        return Ok(None);
    }
    let part = |i: usize| -> Result<Option<Part>, Error> {
        match spans.get(i) {
            Some(&sp) => Ok(Some(Part::of(s, sp, budget)?)),
            None => Ok(None),
        }
    };
    let is = |p: &Part, w: &[u8]| p.t.kind == Tk::Ident && ident_is(s, p.t.inner, p.t.escaped, w);
    let isany = |p: &Part, ws: &[&[u8]]| ws.iter().any(|w| is(p, w));
    let math_fn =
        |p: &Part| p.t.kind == Tk::Function && MATH_FUNCTIONS.iter().any(|w| ident_is(s, p.t.inner, p.t.escaped, w));
    // 長さか割合（数学の関数は確かめずに受ける。属性なら有限の単位のない数も。負でもよい：位置）
    let lp = |p: &Part| -> Result<bool, Error> {
        if math_fn(p) || (unitless && p.t.kind == Tk::Number && p.t.finite) {
            return Ok(true);
        }
        match p.t.kind {
            Tk::Percentage => Ok(p.t.finite),
            Tk::Number => Ok(p.t.finite && p.t.value == 0.0),
            Tk::Dimension => {
                let mut v = Values::new(s, p.span, budget);
                Ok(v.length(false)?.is_some() && v.at_end()?)
            }
            _ => Ok(false),
        }
    };
    let h = |p: &Part| is(p, b"left") || is(p, b"right");
    let vt = |p: &Part| is(p, b"top") || is(p, b"bottom");
    let c = |p: &Part| is(p, b"center");
    let pos_token = |p: &Part| -> Result<bool, Error> { Ok(h(p) || vt(p) || c(p) || lp(p)?) };
    let boxes_ok: &[&[u8]] = if webkit {
        &[b"border-box", b"padding-box", b"content-box", b"border", b"padding", b"content"]
    } else {
        &[b"border-box", b"padding-box", b"content-box", b"fill-box", b"stroke-box", b"view-box"]
    };
    // 1 度だけの言葉の箱（mask は no-clip、-webkit-mask は text）
    let once_box: &[u8] = if webkit { b"text" } else { b"no-clip" };
    let (mut image, mut mode) = (None::<Span>, None::<Span>);
    let (mut position, mut repeat, mut composite, mut boxes, mut once, mut unsure) =
        (false, false, false, 0u8, false, false);
    let mut math = false;
    let mut i = 0usize;
    while let Some(p) = part(i)? {
        budget.spend(cost::OP_STEP)?;
        let flags = if light_dark(s, &p) { Some(IMAGE_UNCHECKED) } else { image_flags(s, &p, budget)? };
        if let Some(f) = flags {
            if image.is_some() {
                return Ok(None);
            }
            image = Some(p.span);
            // url のほかの関数（グラデーション・包む関数・light-dark()）は確かめずに受ける
            unsure |=
                f & IMAGE_UNCHECKED != 0 || (p.t.kind == Tk::Function && !ident_is(s, p.t.inner, p.t.escaped, b"url"));
            i = i.saturating_add(1);
            continue;
        }
        // 位置（続いた 4 つまでの字句）と、直後の `/` と大きさ
        if pos_token(&p)? {
            if position {
                return Ok(None);
            }
            position = true;
            let mut run: [Option<Part>; 4] = [None; 4];
            let mut n = 0usize;
            while n < 4 {
                match part(i)? {
                    Some(q) if pos_token(&q)? => {
                        math |= math_fn(&q);
                        if let Some(slot) = run.get_mut(n) {
                            *slot = Some(q);
                        }
                        n = n.saturating_add(1);
                        i = i.saturating_add(1);
                    }
                    _ => break,
                }
            }
            if !position_ok(run.get(..n).unwrap_or(&[]), &h, &vt, &c, &lp)? {
                return Ok(None);
            }
            if part(i)?.is_some_and(|q| q.t.kind == Tk::Delim && q.t.is_delim(b'/')) {
                i = i.saturating_add(1);
                if part(i)?.is_some_and(|q| is(&q, b"cover") || is(&q, b"contain")) {
                    i = i.saturating_add(1);
                    continue;
                }
                let mut k = 0u32;
                while k < 2 {
                    match part(i)? {
                        Some(q) if is(&q, b"auto") || (lp(&q)? && q.t.value >= 0.0) => {
                            math |= math_fn(&q);
                            k = k.saturating_add(1);
                            i = i.saturating_add(1);
                        }
                        _ => break,
                    }
                }
                if k == 0 {
                    return Ok(None);
                }
            }
            continue;
        }
        // 繰り返し（repeat-x・repeat-y は 1 つで、ほかは続いた 2 つまで）
        let rep = |q: &Part| isany(q, &[b"repeat", b"space", b"round", b"no-repeat"]);
        if is(&p, b"repeat-x") || is(&p, b"repeat-y") || rep(&p) {
            if repeat {
                return Ok(None);
            }
            repeat = true;
            i = i.saturating_add(1);
            if rep(&p) && part(i)?.is_some_and(|q| rep(&q)) {
                i = i.saturating_add(1);
            }
            continue;
        }
        if isany(&p, boxes_ok) || is(&p, once_box) {
            if boxes >= 2 || (is(&p, once_box) && once) {
                return Ok(None);
            }
            once |= is(&p, once_box);
            boxes = boxes.saturating_add(1);
            i = i.saturating_add(1);
            continue;
        }
        if isany(&p, &[b"add", b"subtract", b"intersect", b"exclude"]) {
            if composite {
                return Ok(None);
            }
            composite = true;
            i = i.saturating_add(1);
            continue;
        }
        if isany(&p, &[b"alpha", b"luminance", b"match-source"]) {
            if mode.is_some() {
                return Ok(None);
            }
            mode = Some(p.span);
            i = i.saturating_add(1);
            continue;
        }
        return Ok(None);
    }
    Ok(Some(MaskLayer { image, mode, unsure, math }))
}

/// `mask-mode` の形か（alpha・luminance・match-source の `,` で分けた並び。1 つ以上）。
fn mask_mode_list(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let mut lex = Lexer::over(s, range, budget);
    let mut want_word = true;
    loop {
        budget.spend(cost::OP_STEP)?;
        let t = lex.next()?;
        match t.kind {
            Tk::Whitespace => continue,
            Tk::Eof => return Ok(!want_word),
            Tk::Comma if !want_word => want_word = true,
            Tk::Ident
                if want_word
                    && [b"alpha".as_slice(), b"luminance", b"match-source"]
                        .iter()
                        .any(|w| ident_is(s, t.inner, t.escaped, w)) =>
            {
                want_word = false;
            }
            _ => return Ok(false),
        }
    }
}
