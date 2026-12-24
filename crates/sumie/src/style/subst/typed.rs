//! `attr()` の型（CSS Values 5 §7.7）と `env()` の名前。
//!
//! どれも Chrome 159 で測った：
//! - 型がない・`raw-string`：属性の字を文字列にする。型がなく、属性も代わりの値もなければ空の文字列
//! - `number`・`%`・単位：属性の初めの字句が数なら、それに単位を付ける（頭の空白は読めず、後ろの字は見ない）
//! - `type(*)`：どの値でもよい。`type(<length> | auto)` などは、並べた形のどれかに合うか。属性の字の中の `var()`・`attr()`・`env()` は、
//!   先に展開する
//! - 合わなければ代わりの値。書いてある形の誤り（知らない形の名前など）は、宣言ごと壊れた値

use super::{Budget, Ctx, Error, Late, Lexer, MVec, Plain, Span, cost, decode, ident_is, late, valid};
use crate::css::lex::{Kind as Tk, Token, closer};
use crate::style::props::Kind;
use crate::style::valid::length_unit;
use crate::values::calc::{Num, Percents, Read, Scene, is_math};
use crate::values::{MathAt, Values};

/// `attr()` の型。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct AttrType {
    /// 単位の字か、`type(…)` の中（宣言の置き場の中）
    pub(super) at: Span,
    /// `TYPE_*`
    pub(super) kind: u8,
    pad: [u8; 3],
}

impl Plain for AttrType {}

/// [`AttrType::kind`]：属性の字のままの文字列、数、単位を付けた数、どの値でも、`type(…)` の形、知らない型（合う値がない）。
pub(super) const TYPE_STRING: u8 = 0;
pub(super) const TYPE_NUMBER: u8 = 1;
pub(super) const TYPE_UNIT: u8 = 2;
pub(super) const TYPE_ANY: u8 = 3;
pub(super) const TYPE_SYNTAX: u8 = 4;
pub(super) const TYPE_UNKNOWN: u8 = 5;

impl AttrType {
    const fn new(kind: u8, at: Span) -> AttrType {
        AttrType { at, kind, pad: [0; 3] }
    }

    /// 名前の後ろの字句 `t` が表す型（型でなければ None）。`type(` なら `lex` を閉じのかっこの後ろまで進める。
    pub(super) fn read(s: &[u8], t: &Token, lex: &mut Lexer<'_, '_>) -> Result<Option<AttrType>, Error> {
        if t.is_delim(b'%') {
            return Ok(Some(AttrType::new(TYPE_UNIT, t.span)));
        }
        match t.kind {
            Tk::Ident => {
                let exact = |w: &[u8]| spelled(s, t, w);
                Ok(Some(match () {
                    () if exact(b"raw-string") => AttrType::new(TYPE_STRING, t.span),
                    () if exact(b"number") => AttrType::new(TYPE_NUMBER, t.span),
                    () if is_unit(s, t) => AttrType::new(TYPE_UNIT, t.span),
                    () => AttrType::new(TYPE_UNKNOWN, t.span),
                }))
            }
            Tk::Function if ident_is(s, t.inner, t.escaped, b"type") => {
                let from = t.span.end;
                let mut end = from;
                loop {
                    lex.budget().spend(cost::OP_STEP)?;
                    let u = lex.next()?;
                    match u.kind {
                        Tk::RParen | Tk::Eof => break,
                        _ if closer(u.kind).is_some() => return Ok(None),
                        _ => end = u.span.end,
                    }
                }
                let at = Span { start: from, end };
                let mut forms = Forms::new(s, at, lex.budget());
                let mut any = false;
                let mut n = 0u32;
                loop {
                    match forms.form()? {
                        Next::Form(f) => any |= f.what == What::Any,
                        Next::Bad => return Ok(None),
                        Next::End => break,
                    }
                    n = n.saturating_add(1);
                }
                Ok(match (any, n) {
                    (_, 0) => None,
                    (true, 1) => Some(AttrType::new(TYPE_ANY, at)),
                    (true, _) => None,
                    _ => Some(AttrType::new(TYPE_SYNTAX, at)),
                })
            }
            _ => Ok(None),
        }
    }
}

/// 名前 `t` が、大文字小文字も同じ `want` か（escape は解く）。
fn spelled(s: &[u8], t: &Token, want: &[u8]) -> bool {
    if !t.escaped {
        return t.inner.of(s) == want;
    }
    decode(s, t.inner).eq(want.iter().map(|&b| u32::from(b)))
}

/// `attr()` の型に書ける単位か（解像度の単位は書けない）。
fn is_unit(s: &[u8], t: &Token) -> bool {
    const OTHERS: [&[u8]; 9] = [b"deg", b"grad", b"rad", b"turn", b"s", b"ms", b"hz", b"khz", b"fr"];
    length_unit(s, t) || OTHERS.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
}

/// 全体の言葉か、名前に使えない言葉。
fn is_reserved(s: &[u8], t: &Token) -> bool {
    const WORDS: [&[u8]; 6] = [b"initial", b"inherit", b"unset", b"revert", b"revert-layer", b"default"];
    WORDS.iter().any(|w| ident_is(s, t.inner, t.escaped, w))
}

/// `type(…)` に並べた形。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Form {
    what: What,
    /// 書いてある言葉（[`What::Word`]）
    word: Option<Token>,
    /// `+`（空白で並べる）・`#`（`,` で並べる）・なし（0）
    repeat: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Any,
    Word,
    Number,
    Integer,
    Length,
    Percentage,
    LengthPercentage,
    Angle,
    Time,
    Resolution,
    Str,
    Color,
    Image,
    CustomIdent,
    TransformFunction,
    TransformList,
}

const NAMES: [(&[u8], What); 14] = [
    (b"number", What::Number),
    (b"integer", What::Integer),
    (b"length", What::Length),
    (b"percentage", What::Percentage),
    (b"length-percentage", What::LengthPercentage),
    (b"angle", What::Angle),
    (b"time", What::Time),
    (b"resolution", What::Resolution),
    (b"string", What::Str),
    (b"color", What::Color),
    (b"image", What::Image),
    (b"custom-ident", What::CustomIdent),
    (b"transform-function", What::TransformFunction),
    (b"transform-list", What::TransformList),
];

/// 形の並びを `|` で分けて読む口。
struct Forms<'s, 'b> {
    s: &'s [u8],
    lex: Lexer<'s, 'b>,
    first: bool,
}

enum Next {
    Form(Form),
    End,
    Bad,
}

impl<'s, 'b> Forms<'s, 'b> {
    fn new(s: &'s [u8], at: Span, budget: &'b Budget<'b>) -> Forms<'s, 'b> {
        Forms { s, lex: Lexer::over(s, at, budget), first: true }
    }

    fn skip_space(&mut self) -> Result<Token, Error> {
        loop {
            let t = self.lex.next()?;
            if t.kind != Tk::Whitespace {
                return Ok(t);
            }
        }
    }

    /// 次の形と、その後ろの `|` まで（終わりの `|` は誤り）。
    fn form(&mut self) -> Result<Next, Error> {
        let mut t = self.skip_space()?;
        if t.kind == Tk::Eof {
            return Ok(if self.first { Next::Bad } else { Next::End });
        }
        if !self.first {
            if !t.is_delim(b'|') {
                return Ok(Next::Bad);
            }
            t = self.skip_space()?;
        }
        self.first = false;
        let mut form = Form { what: What::Any, word: None, repeat: 0 };
        if t.is_delim(b'*') {
            return Ok(Next::Form(form));
        }
        if t.kind == Tk::Ident && !is_reserved(self.s, &t) {
            form = Form { what: What::Word, word: Some(t), repeat: 0 };
        } else if t.is_delim(b'<') {
            let name = self.lex.next()?;
            let close = self.lex.next()?;
            let what = NAMES.iter().find(|(n, _)| name.kind == Tk::Ident && spelled(self.s, &name, n));
            let Some(&(_, what)) = what.filter(|_| close.is_delim(b'>')) else { return Ok(Next::Bad) };
            form.what = what;
        } else {
            return Ok(Next::Bad);
        }
        let back = self.lex;
        let u = self.lex.next()?;
        if u.is_delim(b'+') || u.is_delim(b'#') {
            form.repeat = u.delim as u8;
            if form.what == What::TransformList {
                return Ok(Next::Bad);
            }
        } else {
            self.lex = back;
        }
        Ok(Next::Form(form))
    }
}

/// 値の合い方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fit {
    No,
    Yes,
    /// 単位のない 0 の長さ（`0px` にする：計算の中では、単位のない 0 は長さでない）
    ZeroLength,
}

/// 値 `v`（`s` の中）が、`type(…)` の形 `forms`（`syntax` の中）のどれかに合うか。`swap` は一時の置き場。
///
/// 値は、形の種類（型の名前 × 並べ方）ごとに 1 度だけ読む。言葉の形は、値の並びがどれも同じ言葉かを先に 1 度だけ見て、その言葉と比べる
/// （形の数 × 値の長さの手間にしない）。
pub(super) fn fits_type(
    syntax: &[u8],
    forms: Span,
    s: &[u8],
    v: Span,
    viewport: bool,
    swap: &mut MVec<'_, u8>,
    budget: &Budget<'_>,
) -> Result<Fit, Error> {
    let budget = super::budget_ref(budget);
    let list = |repeat: u8| Items { s, lex: Lexer::over(s, v, budget), comma: repeat == b'#', more: true };
    let mut forms = Forms::new(syntax, forms, budget);
    let mut seen = 0u64;
    let mut words: [Option<Option<Token>>; 3] = [None; 3];
    while let Next::Form(f) = forms.form()? {
        budget.spend(cost::OP_STEP)?;
        let way = match f.repeat {
            0 => 0usize,
            b'+' => 1,
            _ => 2,
        };
        if let Some(word) = f.word {
            let Some(slot) = words.get_mut(way) else { continue };
            let same = match *slot {
                Some(x) => x,
                None => *slot.insert(list(f.repeat).same_word(f.repeat != 0)?),
            };
            if same.is_some_and(|t| decode(syntax, word.inner).eq(decode(s, t.inner))) {
                return Ok(Fit::Yes);
            }
            continue;
        }
        let bit = 1u64.checked_shl((f.what as u32).saturating_mul(3).saturating_add(way as u32)).unwrap_or(0);
        if seen & bit != 0 {
            continue;
        }
        seen |= bit;
        if f.repeat == 0 {
            match form_fits(&f, s, v, viewport, swap, budget)? {
                Fit::No => continue,
                fit => return Ok(fit),
            }
        }
        let mut items = list(f.repeat);
        let mut good = false;
        while let Some(item) = items.item()? {
            good = item.start < item.end && form_fits(&f, s, item, viewport, swap, budget)? != Fit::No;
            if !good {
                break;
            }
        }
        if good {
            return Ok(Fit::Yes);
        }
    }
    Ok(Fit::No)
}

/// 並びの値の項（成分ごと。`comma` なら `,` で分けた範囲）。
struct Items<'s, 'b> {
    s: &'s [u8],
    lex: Lexer<'s, 'b>,
    comma: bool,
    more: bool,
}

impl Items<'_, '_> {
    /// 項がどれも同じ言葉 1 つなら、その言葉（`many` でなければ、項は 1 つだけ）。
    fn same_word(&mut self, many: bool) -> Result<Option<Token>, Error> {
        let mut same: Option<Token> = None;
        while let Some(item) = self.item()? {
            let mut lex = Lexer::over(self.s, item, self.lex.budget());
            let t = lex.next()?;
            let fits = t.kind == Tk::Ident
                && t.span.end == item.end
                && same.is_none_or(|x| many && decode(self.s, x.inner).eq(decode(self.s, t.inner)));
            if !fits {
                return Ok(None);
            }
            same = Some(t);
        }
        Ok(same)
    }

    /// 次の項（空の項は空の範囲。`,` のない終わりのあとは None）。
    fn item(&mut self) -> Result<Option<Span>, Error> {
        if !self.more {
            return Ok(None);
        }
        let mut item: Option<Span> = None;
        let mut depth = 0u32;
        loop {
            self.lex.budget().spend(cost::OP_STEP)?;
            let t = self.lex.next()?;
            match t.kind {
                Tk::Eof => {
                    self.more = false;
                    break;
                }
                Tk::Whitespace => continue,
                Tk::Comma if depth == 0 && self.comma => {
                    let at = Span { start: t.span.start, end: t.span.start };
                    return Ok(Some(item.unwrap_or(at)));
                }
                Tk::RParen | Tk::RBracket | Tk::RBrace => depth = depth.saturating_sub(1),
                _ if closer(t.kind).is_some() => depth = depth.saturating_add(1),
                _ => {}
            }
            item = Some(Span { start: item.map_or(t.span.start, |i| i.start), end: t.span.end });
            if depth == 0 && !self.comma {
                return Ok(item);
            }
        }
        let end = Span { start: self.s.len() as u32, end: self.s.len() as u32 };
        Ok(item.or(self.comma.then_some(end)))
    }
}

/// 値 `v` の全体が、形 `f`（言葉でない）の 1 つに合うか。sumie が読まない書き方（Chrome では正しい値）も合うとみる。
fn form_fits(
    f: &Form,
    s: &[u8],
    v: Span,
    viewport: bool,
    swap: &mut MVec<'_, u8>,
    budget: &Budget<'_>,
) -> Result<Fit, Error> {
    let budget = super::budget_ref(budget);
    let cx = Ctx { attr: false, unitless: false, numbers: false, viewport };
    let kind = match f.what {
        What::Color => Kind::Color,
        What::TransformFunction | What::TransformList => Kind::Transform,
        What::Image => Kind::MaskImage,
        _ => return simple(f, s, v, viewport, swap, budget),
    };
    let mut lex = Lexer::over(s, v, budget);
    let mut t = lex.next()?;
    while t.kind == Tk::Whitespace {
        t = lex.next()?;
    }
    // 関数 1 つ（画像は `url()` も）の形
    let call = match f.what {
        What::TransformFunction => Some(t.kind == Tk::Function),
        What::Image => Some(matches!(t.kind, Tk::Function | Tk::Url)),
        _ => None,
    };
    if let Some(call) = call {
        let mut items = Items { s, lex: Lexer::over(s, v, budget), comma: false, more: true };
        if !call || items.item()?.is_none() || items.item()?.is_some() {
            return Ok(Fit::No);
        }
    }
    let read = valid(kind, s, v, cx, budget)?
        || match late(Some(kind), s, v, viewport, swap, budget)? {
            Late::No => false,
            Late::Any => true,
            Late::Swapped => valid(kind, swap.as_slice(), Span { start: 0, end: swap.len() as u32 }, cx, budget)?,
        };
    Ok(if read { Fit::Yes } else { Fit::No })
}

/// 字句 1 つか、数学の関数 1 つの形。
fn simple(
    f: &Form,
    s: &[u8],
    v: Span,
    viewport: bool,
    swap: &mut MVec<'_, u8>,
    budget: &Budget<'_>,
) -> Result<Fit, Error> {
    let budget = super::budget_ref(budget);
    let mut lex = Lexer::over(s, v, budget);
    let mut t = lex.next()?;
    while t.kind == Tk::Whitespace {
        t = lex.next()?;
    }
    if is_math(s, &t) {
        if math_fits(f.what, s, v, viewport, budget)? {
            return Ok(Fit::Yes);
        }
        // 読まない単位・関数の入った式は、同じ型の読める値に置き換えて確かめる
        let read = match late(None, s, v, viewport, swap, budget)? {
            Late::No => false,
            Late::Any => true,
            Late::Swapped => {
                let all = Span { start: 0, end: swap.len() as u32 };
                math_fits(f.what, swap.as_slice(), all, viewport, budget)?
            }
        };
        return Ok(if read { Fit::Yes } else { Fit::No });
    }
    loop {
        match lex.next()?.kind {
            Tk::Eof => break,
            Tk::Whitespace => {}
            _ => return Ok(Fit::No),
        }
    }
    let unit = |list: &[&[u8]]| t.kind == Tk::Dimension && list.iter().any(|w| ident_is(s, t.inner, t.escaped, w));
    let is_length = || t.kind == Tk::Dimension && length_unit(s, &t);
    let zero = t.kind == Tk::Number && t.value == 0.0;
    let yes = match f.what {
        What::Number => t.kind == Tk::Number,
        What::Integer => t.kind == Tk::Number && t.flag,
        What::Length | What::LengthPercentage if zero => return Ok(Fit::ZeroLength),
        What::Length => is_length(),
        What::Percentage => t.kind == Tk::Percentage,
        What::LengthPercentage => t.kind == Tk::Percentage || is_length(),
        What::Angle => unit(&[b"deg", b"grad", b"rad", b"turn"]),
        What::Time => unit(&[b"s", b"ms"]),
        What::Resolution => unit(&[b"dpi", b"dpcm", b"dppx", b"x"]),
        What::Str => t.kind == Tk::Str,
        What::CustomIdent => t.kind == Tk::Ident && !is_reserved(s, &t),
        _ => false,
    };
    Ok(if yes { Fit::Yes } else { Fit::No })
}

/// 数学の関数 1 つの値の型が `what` か。
fn math_fits(what: What, s: &[u8], v: Span, viewport: bool, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = super::budget_ref(budget);
    let math_at = MathAt::shape(viewport, false);
    let percents = match what {
        What::Percentage => Percents::Own,
        What::LengthPercentage => Percents::Of(Some(100.0)),
        _ => Percents::No,
    };
    let mut values = Values::new(s, v, budget).with_math(math_at);
    let Read::Value(x) = values.math(&Scene { percents, px: math_at.px, size: None })? else { return Ok(false) };
    let typed = |x: &Num| match what {
        What::Number | What::Integer => x.as_number().is_some(),
        What::Length | What::LengthPercentage => x.as_length().is_some(),
        What::Percentage => x.as_percent().is_some(),
        What::Angle => x.as_angle().is_some(),
        What::Resolution => x.as_dppx().is_some(),
        What::Time => x.is_time(),
        _ => false,
    };
    Ok(typed(&x) && values.at_end()?)
}

/// `env()` の値：`0px`・`1`・値のない名前。
pub(super) const ENV_ZERO: u32 = 0;
pub(super) const ENV_ONE: u32 = 1;
pub(super) const ENV_NONE: u32 = 2;

/// `env()` の名前 `t` の値（大文字小文字を分ける。表示の道具の余白は、どれも 0）。
pub(super) fn env_of(s: &[u8], t: &Token) -> u32 {
    const ZERO: [&[u8]; 14] = [
        b"safe-area-inset-top",
        b"safe-area-inset-right",
        b"safe-area-inset-bottom",
        b"safe-area-inset-left",
        b"safe-area-max-inset-top",
        b"safe-area-max-inset-right",
        b"safe-area-max-inset-bottom",
        b"safe-area-max-inset-left",
        b"keyboard-inset-top",
        b"keyboard-inset-right",
        b"keyboard-inset-bottom",
        b"keyboard-inset-left",
        b"keyboard-inset-width",
        b"keyboard-inset-height",
    ];
    if ZERO.iter().any(|w| spelled(s, t, w)) {
        ENV_ZERO
    } else if spelled(s, t, b"preferred-text-scale") {
        ENV_ONE
    } else {
        ENV_NONE
    }
}

/// 値 `v` に `url()` があるか（`attr()` から来た `url()` は使えない）。
pub(super) fn calls_url(s: &[u8], v: Span, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = super::budget_ref(budget);
    let mut lex = Lexer::over(s, v, budget);
    loop {
        let t = lex.next()?;
        if t.kind == Tk::Eof || is_url(s, &t) {
            return Ok(t.kind != Tk::Eof);
        }
    }
}

/// 字句 `t` が `url()` か、その関数の始まりか。
fn is_url(s: &[u8], t: &Token) -> bool {
    let spells = |w: &[u8]| ident_is(s, t.inner, t.escaped, w);
    t.kind == Tk::Url || (t.kind == Tk::Function && (spells(b"url") || spells(b"src")))
}

/// 値 `v` の頭の `url()` の後ろの、使える値（`paint` なら色だけ。ほかに `url()` があるか、何も残らなければ None）。
pub(super) fn after_url(
    s: &[u8],
    v: Span,
    paint: bool,
    viewport: bool,
    swap: &mut MVec<'_, u8>,
    budget: &Budget<'_>,
) -> Result<Option<Span>, Error> {
    let budget = super::budget_ref(budget);
    let mut items = Items { s, lex: Lexer::over(s, v, budget), comma: false, more: true };
    let Some(first) = items.item()? else { return Ok(None) };
    let Some(next) = items.item()? else { return Ok(None) };
    let rest = Span { start: next.start, end: v.end };
    let color = Form { what: What::Color, word: None, repeat: 0 };
    let usable = is_url(s, &Lexer::over(s, first, budget).next()?)
        && !calls_url(s, rest, budget)?
        && (!paint || form_fits(&color, s, rest, viewport, swap, budget)? != Fit::No);
    Ok(usable.then_some(rest))
}
