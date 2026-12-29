//! 文字だけに効く値の読み（FR-TX-03・04・07・09。ADR-223 (6)(8)(9)・ADR-227）。
//!
//! 続けて書く言葉の並び（`font-variant`・`white-space` など）は、カスケードが宣言ごとに 1 度だけ読んで 1 バイトにし、指定の値の
//! `pad[0]` に置く（[`ByteRule`]）：要素ごとに読み直さない。長さか数 1 つの値（`letter-spacing`・`font-weight` など）は、`stroke-width` と
//! 同じに要素ごとに読む（規則の長い値の手間は、重み（`doc::weights`）の「指定の値のバイト数」が数える）。長さの決まらない並び（`font-family`・`font-feature-settings`・
//! `font-variation-settings`）は宣言の場所のまま持ち、組版の前に [`families`]・[`features`]・[`variations`] で読む。
//! 受ける形は Chrome 159 と同じ（`calc()` などの関数は読まない。ADR-74 (2)）。

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind as Tk, Token, decode_string, ident_is};
use crate::error::Error;
use crate::mem::Plain;
use crate::style::props::Kind;
use crate::style::valid::{Check, Ctx};
use crate::values::{MathAt, Unit, Values};
use crate::xml::lex::Span;

/// 1 バイトに読む値の規則。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ByteRule {
    /// `font-variant-caps`・`-ligatures`・`-numeric`・`-east-asian`・`-position`（[`VariantSet`] の欄の番号）
    Variant(u8),
    /// `auto`（1）か `none`（0）：`font-synthesis-*`・`font-optical-sizing`
    Switch,
    /// `white-space` のまとめ（[`WS_PRESERVE`] と [`WS_WRAP`] の組）
    WhiteSpace,
    /// `text-wrap-mode`（折り返すなら [`WS_WRAP`]）
    WrapMode,
    /// `text-wrap` のまとめ（[`ByteRule::WrapMode`] の分だけを読む）
    Wrap,
    /// `white-space-collapse`
    Collapse,
    /// `text-orientation`（[`ORIENT_MIXED`] など）
    Orientation,
    /// `text-spacing-trim`（[`TRIM_NORMAL`] など）
    Trim,
    /// `text-transform`（[`TRANSFORM_NONE`] など）
    Transform,
    /// `text-decoration` のまとめ（線の種類だけを読む。[`LINE_UNDER`] など）
    Decoration,
    /// `text-decoration-line`
    DecorationLine,
    /// `text-shadow`（描かない影があれば 1）
    Shadow,
}

/// 空白をまとめる（`normal`・`nowrap`・`collapse`）。
pub(crate) const WS_COLLAPSE: u8 = 0;
/// 空白をまとめて、改行だけを残す（`pre-line`・`preserve-breaks`。SVG の文字では改行も空白になるので、まとめるのと同じ。違うのは、空白だけの
/// 文字の節を捨てるところだけ）。
pub(crate) const WS_BREAKS: u8 = 4;
/// 空白を残す（`pre`・`pre-wrap`・`break-spaces`・`preserve`）。
pub(crate) const WS_PRESERVE: u8 = 1;
/// 折り返す（`text-wrap-mode: wrap`）。SVG の文字は折り返さないが、空白を残すときは、空白だけの文字の節がないのと同じになる（Chrome と
/// 同じ）。
pub(crate) const WS_WRAP: u8 = 2;

/// `text-orientation`。
pub(crate) const ORIENT_MIXED: u8 = 0;
pub(crate) const ORIENT_UPRIGHT: u8 = 1;
pub(crate) const ORIENT_SIDEWAYS: u8 = 2;

/// `text-spacing-trim`：指定がないのと同じ（`normal`・`space-first`）・詰めない（`space-all`）・文の頭の開きも詰める
/// （`trim-start`）。
pub(crate) const TRIM_NORMAL: u8 = 0;
pub(crate) const TRIM_SPACE_ALL: u8 = 1;
pub(crate) const TRIM_START: u8 = 2;

/// `text-transform`（`math-auto` は、1 字だけの文字の節を数式の斜体の字に替える）。
pub(crate) const TRANSFORM_NONE: u8 = 0;
pub(crate) const TRANSFORM_UPPER: u8 = 1;
pub(crate) const TRANSFORM_LOWER: u8 = 2;
pub(crate) const TRANSFORM_CAPITALIZE: u8 = 3;
pub(crate) const TRANSFORM_MATH: u8 = 4;

/// 飾りの線の種類の位（`blink` は描かないので 0。綴りの誤りの印（`spelling-error`・`grammar-error`）も線を引く）。
pub(crate) const LINE_UNDER: u8 = 1;
pub(crate) const LINE_OVER: u8 = 2;
pub(crate) const LINE_THROUGH: u8 = 4;
pub(crate) const LINE_ERROR: u8 = 8;
/// 線の種類の位の全部と、その上に置く線の形（`text-decoration` のまとめの `double` など。0 は実線）。
pub(crate) const LINE_KINDS: u8 = 0x0F;
pub(crate) const LINE_STYLE_SHIFT: u32 = 4;
pub(crate) const LINE_DOUBLE: u8 = 1;
pub(crate) const LINE_DOTTED: u8 = 2;
pub(crate) const LINE_DASHED: u8 = 3;
pub(crate) const LINE_WAVY: u8 = 4;

/// `font-variant` の長い名前の値（どれも 0 が `normal`）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct VariantSet {
    /// [`CAPS_SMALL`] など
    pub(crate) caps: u8,
    /// 2 ビットずつ：ふつう・任意・昔・文脈の合字（1 が当てる、2 が当てない）
    pub(crate) ligatures: u8,
    /// 数字の形（2 ビット：1 lining、2 oldstyle）・幅（2 ビット：1 proportional、2 tabular）・分数（2 ビット：1 diagonal、
    /// 2 stacked）・`ordinal`・`slashed-zero`
    pub(crate) numeric: u8,
    /// 漢字の形（3 ビット：1 jis78・2 jis83・3 jis90・4 jis04・5 simplified・6 traditional）・幅（2 ビット：1 full、
    /// 2 proportional）・`ruby`
    pub(crate) east_asian: u8,
    /// 1 `sub`・2 `super`
    pub(crate) position: u8,
}

impl Plain for VariantSet {}

impl VariantSet {
    /// `font-variant: none`（合字を全部やめる）。
    pub(crate) const NO_LIGATURES: u8 = 0b1010_1010;

    /// 長い名前の順（[`ByteRule::Variant`] の番号。`props::VARIANT_LONGHANDS` と同じ順）の値。
    pub(crate) fn bytes(self) -> [u8; 5] {
        [self.caps, self.ligatures, self.numeric, self.east_asian, self.position]
    }
}

/// [`VariantSet::caps`] の値。
pub(crate) const CAPS_SMALL: u8 = 1;
pub(crate) const CAPS_ALL_SMALL: u8 = 2;
pub(crate) const CAPS_PETITE: u8 = 3;
pub(crate) const CAPS_ALL_PETITE: u8 = 4;
pub(crate) const CAPS_UNICASE: u8 = 5;
pub(crate) const CAPS_TITLING: u8 = 6;

/// [`VariantSet::ligatures`] の組の位置（2 ビットの左への寄せ）と値。
pub(crate) const LIG_COMMON: u8 = 0;
pub(crate) const LIG_DISCRETIONARY: u8 = 2;
pub(crate) const LIG_HISTORICAL: u8 = 4;
pub(crate) const LIG_CONTEXTUAL: u8 = 6;
pub(crate) const LIG_ON: u8 = 1;
pub(crate) const LIG_OFF: u8 = 2;

/// [`VariantSet::numeric`] の位。
pub(crate) const NUM_LINING: u8 = 1;
pub(crate) const NUM_OLDSTYLE: u8 = 2;
pub(crate) const NUM_PROPORTIONAL: u8 = 1 << 2;
pub(crate) const NUM_TABULAR: u8 = 2 << 2;
pub(crate) const NUM_DIAGONAL: u8 = 1 << 4;
pub(crate) const NUM_STACKED: u8 = 2 << 4;
pub(crate) const NUM_ORDINAL: u8 = 1 << 6;
pub(crate) const NUM_ZERO: u8 = 1 << 7;

/// [`VariantSet::east_asian`] の位（漢字の形は 1〜6 の数）。
pub(crate) const EA_FORMS: u8 = 7;
pub(crate) const EA_FULL: u8 = 1 << 3;
pub(crate) const EA_PROPORTIONAL: u8 = 2 << 3;
pub(crate) const EA_RUBY: u8 = 1 << 5;

/// [`VariantSet::position`] の値。
pub(crate) const POS_SUB: u8 = 1;
pub(crate) const POS_SUPER: u8 = 2;

/// 受けるだけで効かせない言葉の欄（`font-variant` のまとめの中の `font-variant-alternates`・`font-variant-emoji`。既知の差：
/// ADR-223 (9)）。
const IGNORED: u8 = 5;

/// `font-variant` の言葉：欄・同じ組の印（組の中は 1 つだけ書ける）・置く値。
struct Word {
    word: &'static [u8],
    set: u8,
    group: u8,
    bits: u8,
}

const fn w(word: &'static [u8], set: u8, group: u8, bits: u8) -> Word {
    Word { word, set, group, bits }
}

const VARIANT_WORDS: &[Word] = &[
    w(b"small-caps", 0, 0xFF, CAPS_SMALL),
    w(b"all-small-caps", 0, 0xFF, CAPS_ALL_SMALL),
    w(b"petite-caps", 0, 0xFF, CAPS_PETITE),
    w(b"all-petite-caps", 0, 0xFF, CAPS_ALL_PETITE),
    w(b"unicase", 0, 0xFF, CAPS_UNICASE),
    w(b"titling-caps", 0, 0xFF, CAPS_TITLING),
    w(b"common-ligatures", 1, 3, LIG_ON),
    w(b"no-common-ligatures", 1, 3, LIG_OFF),
    w(b"discretionary-ligatures", 1, 3 << 2, LIG_ON << 2),
    w(b"no-discretionary-ligatures", 1, 3 << 2, LIG_OFF << 2),
    w(b"historical-ligatures", 1, 3 << 4, LIG_ON << 4),
    w(b"no-historical-ligatures", 1, 3 << 4, LIG_OFF << 4),
    w(b"contextual", 1, 3 << 6, LIG_ON << 6),
    w(b"no-contextual", 1, 3 << 6, LIG_OFF << 6),
    w(b"lining-nums", 2, 3, NUM_LINING),
    w(b"oldstyle-nums", 2, 3, NUM_OLDSTYLE),
    w(b"proportional-nums", 2, 3 << 2, NUM_PROPORTIONAL),
    w(b"tabular-nums", 2, 3 << 2, NUM_TABULAR),
    w(b"diagonal-fractions", 2, 3 << 4, NUM_DIAGONAL),
    w(b"stacked-fractions", 2, 3 << 4, NUM_STACKED),
    w(b"ordinal", 2, 1 << 6, NUM_ORDINAL),
    w(b"slashed-zero", 2, 1 << 7, NUM_ZERO),
    w(b"jis78", 3, 7, 1),
    w(b"jis83", 3, 7, 2),
    w(b"jis90", 3, 7, 3),
    w(b"jis04", 3, 7, 4),
    w(b"simplified", 3, 7, 5),
    w(b"traditional", 3, 7, 6),
    w(b"full-width", 3, 3 << 3, EA_FULL),
    w(b"proportional-width", 3, 3 << 3, EA_PROPORTIONAL),
    w(b"ruby", 3, 1 << 5, EA_RUBY),
    w(b"sub", 4, 0xFF, POS_SUB),
    w(b"super", 4, 0xFF, POS_SUPER),
    // 重ねて書ける（Chrome と同じ）
    w(b"historical-forms", IGNORED, 0, 0),
    w(b"text", IGNORED, 2, 0),
    w(b"emoji", IGNORED, 2, 0),
    w(b"unicode", IGNORED, 2, 0),
];

/// 文字の値の形を確かめる（`valid::check` の文字の分。呼び手の積み上げを増やさないように分ける）。
#[inline(never)]
pub(crate) fn check(kind: Kind, s: &[u8], range: Span, cx: Ctx, budget: &Budget<'_>) -> Result<Check, Error> {
    Ok(Check::of(match kind {
        Kind::FontVariant => font_variant(s, range, budget)?.is_some(),
        Kind::FontSynthesis => font_synthesis(s, range, budget)?.is_some(),
        Kind::Byte(rule) => byte(rule, s, range, cx, budget)?.is_some(),
        Kind::FontFeatures => features(s, range, budget, &mut |_, _| Ok(()))?,
        Kind::FontVariations => variations(s, range, budget, &mut |_, _| Ok(()))?,
        Kind::FontSizeAdjust => size_adjust(s, range, MathAt::shape(cx.viewport, cx.numbers), budget)?.is_some(),
        _ => false,
    }))
}

/// `font-variant` の言葉の並びを終わりまで読む。`only` があれば、その欄の言葉だけを受ける。
fn variant_words(v: &mut Values<'_, '_>, only: Option<u8>) -> Result<Option<[u8; 6]>, Error> {
    let (mut out, mut used) = ([0u8; 6], [0u8; 6]);
    let mut any = false;
    while !v.at_end()? {
        v.budget().spend(cost::OP_STEP)?;
        let t = v.next()?;
        if t.kind != Tk::Ident {
            return Ok(None);
        }
        let found =
            VARIANT_WORDS.iter().find(|x| only.is_none_or(|o| o == x.set) && ident_is(v.s, t.inner, t.escaped, x.word));
        let Some(x) = found else { return Ok(None) };
        let k = usize::from(x.set);
        let (Some(u), Some(o)) = (used.get_mut(k), out.get_mut(k)) else { return Ok(None) };
        if *u & x.group != 0 {
            return Ok(None);
        }
        *u |= x.group;
        *o |= x.bits;
        any = true;
    }
    Ok(any.then_some(out))
}

/// `font-variant` のまとめ：`normal`・`none`（合字を全部やめる）・長い名前の言葉の並び（順を問わない）。
pub(crate) fn font_variant(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<VariantSet>, Error> {
    let mut v = Values::new(s, range, budget_ref(budget));
    if v.eat_ident(b"normal")? {
        return Ok(v.at_end()?.then_some(VariantSet::default()));
    }
    if v.eat_ident(b"none")? {
        return Ok(v.at_end()?.then_some(VariantSet { ligatures: VariantSet::NO_LIGATURES, ..VariantSet::default() }));
    }
    Ok(variant_words(&mut v, None)?.map(|[caps, ligatures, numeric, east_asian, position, _]| VariantSet {
        caps,
        ligatures,
        numeric,
        east_asian,
        position,
    }))
}

/// `font-synthesis` のまとめ：`none` か、`weight`・`style`・`small-caps` を 1 度ずつ。返すのは長い名前の順
/// （`props::SYNTHESIS_LONGHANDS`：太さ・傾き・小型の大文字）に、合成してよければ 1。
pub(crate) fn font_synthesis(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<[u8; 3]>, Error> {
    let mut v = Values::new(s, range, budget_ref(budget));
    let mut out = [0u8; 3];
    if v.eat_ident(b"none")? {
        return Ok(v.at_end()?.then_some(out));
    }
    let mut any = false;
    while !v.at_end()? {
        v.budget().spend(cost::OP_STEP)?;
        let k = if v.eat_ident(b"weight")? {
            0
        } else if v.eat_ident(b"style")? {
            1
        } else if v.eat_ident(b"small-caps")? {
            2
        } else {
            return Ok(None);
        };
        match out.get_mut(k) {
            Some(x) if *x == 0 => *x = 1,
            _ => return Ok(None),
        }
        any = true;
    }
    Ok(any.then_some(out))
}

/// 規則 `rule` の値を 1 バイトに読む（壊れた値は None）。
pub(crate) fn byte(rule: ByteRule, s: &[u8], range: Span, cx: Ctx, budget: &Budget<'_>) -> Result<Option<u8>, Error> {
    let math_at = MathAt::shape(cx.viewport, cx.numbers);
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(math_at);
    let one = |v: &mut Values<'_, '_>, words: &[(&[u8], u8)]| -> Result<Option<u8>, Error> {
        let t = v.next()?;
        let found = words.iter().find(|(w, _)| t.kind == Tk::Ident && ident_is(v.s, t.inner, t.escaped, w));
        Ok(if v.at_end()? { found.map(|&(_, b)| b) } else { None })
    };
    match rule {
        ByteRule::Variant(set) => {
            if v.eat_ident(b"normal")? {
                return Ok(v.at_end()?.then_some(0));
            }
            // `none` は合字の名前だけが受ける
            if set == 1 && v.eat_ident(b"none")? {
                return Ok(v.at_end()?.then_some(VariantSet::NO_LIGATURES));
            }
            Ok(variant_words(&mut v, Some(set))?.and_then(|o| o.get(usize::from(set)).copied()))
        }
        ByteRule::Switch => one(&mut v, &[(b"auto", 1), (b"none", 0)]),
        ByteRule::Collapse => one(&mut v, COLLAPSE_WORDS),
        ByteRule::WhiteSpace => white_space(&mut v),
        ByteRule::WrapMode => one(&mut v, WRAP_WORDS),
        ByteRule::Wrap => text_wrap(&mut v),
        ByteRule::Orientation => one(
            &mut v,
            &[
                (b"mixed", ORIENT_MIXED),
                (b"upright", ORIENT_UPRIGHT),
                (b"sideways", ORIENT_SIDEWAYS),
                (b"sideways-right", ORIENT_SIDEWAYS),
            ],
        ),
        ByteRule::Trim => one(
            &mut v,
            &[
                (b"normal", TRIM_NORMAL),
                (b"space-first", TRIM_NORMAL),
                (b"space-all", TRIM_SPACE_ALL),
                (b"trim-start", TRIM_START),
            ],
        ),
        ByteRule::Transform => one(
            &mut v,
            &[
                (b"none", TRANSFORM_NONE),
                (b"uppercase", TRANSFORM_UPPER),
                (b"lowercase", TRANSFORM_LOWER),
                (b"capitalize", TRANSFORM_CAPITALIZE),
                (b"math-auto", TRANSFORM_MATH),
            ],
        ),
        ByteRule::DecorationLine => {
            let line = decoration_line(&mut v)?;
            Ok(if v.at_end()? { line } else { None })
        }
        ByteRule::Decoration => decoration(&mut v, cx),
        ByteRule::Shadow => shadow(&mut v, cx),
    }
}

/// `text-shadow`（CSS Text Decoration 4）：`none`（0）か、影の並び（1）。影は、続いた 2 つか 3 つの長さ（3 つ目はぼかしで、負は
/// 書けない）と、その前か後ろの色。描かずに警告する（`IgnoredProperty`）。
fn shadow(v: &mut Values<'_, '_>, cx: Ctx) -> Result<Option<u8>, Error> {
    if v.eat_ident(b"none")? {
        return Ok(v.at_end()?.then_some(0));
    }
    loop {
        let (mut lengths, mut color) = (0u32, false);
        while !v.at_end()? && v.peek()?.kind != Tk::Comma {
            v.budget().spend(cost::OP_STEP)?;
            let length_next = |v: &mut Values<'_, '_>| -> Result<bool, Error> {
                Ok(matches!(v.peek()?.kind, Tk::Number | Tk::Dimension) || v.next_is_math()?)
            };
            if lengths == 0 && length_next(v)? {
                while lengths < 3 && length_next(v)? {
                    // 割合は書けない（計算の中でも）
                    let ok = v.length(cx.unitless)?.is_some_and(|l| {
                        (cx.viewport || !l.unit.viewport())
                            && l.unit != Unit::Percent
                            && (lengths < 2 || v.not_negative(l).is_some())
                    });
                    if !ok {
                        return Ok(None);
                    }
                    lengths = lengths.saturating_add(1);
                }
            } else if color || !super::valid::any_color(v)? {
                return Ok(None);
            } else {
                color = true;
            }
        }
        if lengths < 2 {
            return Ok(None);
        }
        if !v.eat(Tk::Comma)? {
            return Ok(Some(1));
        }
    }
}

/// `white-space-collapse` の言葉（`preserve-spaces` と `discard` は Chrome が受けない）。
const COLLAPSE_WORDS: &[(&[u8], u8)] = &[
    (b"collapse", WS_COLLAPSE),
    (b"preserve", WS_PRESERVE),
    (b"preserve-breaks", WS_BREAKS),
    (b"break-spaces", WS_PRESERVE),
];

/// `text-wrap-mode` の言葉。
const WRAP_WORDS: &[(&[u8], u8)] = &[(b"wrap", WS_WRAP), (b"nowrap", 0)];

/// `text-wrap`：`text-wrap-mode` の言葉と `text-wrap-style` の言葉を、順を問わずに 1 つずつ（書いていない折り返しは `wrap`）。
fn text_wrap(v: &mut Values<'_, '_>) -> Result<Option<u8>, Error> {
    const STYLES: &[&[u8]] = &[b"auto", b"balance", b"pretty", b"stable"];
    let (mut mode, mut style) = (None, false);
    // 2 つを超える言葉は、どちらかが 2 度目になる
    loop {
        let t = v.next()?;
        let is = |x: &[u8]| t.kind == Tk::Ident && ident_is(v.s, t.inner, t.escaped, x);
        if let Some(&(_, b)) = WRAP_WORDS.iter().find(|(x, _)| is(x)) {
            if mode.is_some() {
                return Ok(None);
            }
            mode = Some(b);
        } else if !style && STYLES.iter().any(|x| is(x)) {
            style = true;
        } else {
            return Ok(None);
        }
        if v.at_end()? {
            return Ok(Some(mode.unwrap_or(WS_WRAP)));
        }
    }
}

/// `white-space`：昔の 1 つの言葉か、`white-space-collapse` の言葉と `text-wrap-mode` の言葉を順を問わずに 1 つずつ。
fn white_space(v: &mut Values<'_, '_>) -> Result<Option<u8>, Error> {
    const SINGLE: &[(&[u8], u8)] = &[
        (b"normal", WS_COLLAPSE | WS_WRAP),
        (b"pre", WS_PRESERVE),
        (b"pre-wrap", WS_PRESERVE | WS_WRAP),
        (b"pre-line", WS_BREAKS | WS_WRAP),
    ];
    let (mut collapse, mut wrap) = (None, None);
    let mut n = 0u32;
    while !v.at_end()? {
        v.budget().spend(cost::OP_STEP)?;
        let t = v.next()?;
        let is = |x: &[u8]| t.kind == Tk::Ident && ident_is(v.s, t.inner, t.escaped, x);
        if n == 0
            && let Some(&(_, b)) = SINGLE.iter().find(|(x, _)| is(x))
        {
            return Ok(v.at_end()?.then_some(b));
        }
        if let Some(&(_, b)) = COLLAPSE_WORDS.iter().find(|(x, _)| is(x)) {
            if collapse.is_some() {
                return Ok(None);
            }
            collapse = Some(b);
        } else if let Some(&(_, b)) = WRAP_WORDS.iter().find(|(x, _)| is(x)) {
            if wrap.is_some() {
                return Ok(None);
            }
            wrap = Some(b);
        } else {
            return Ok(None);
        }
        n = n.saturating_add(1);
    }
    Ok((n > 0).then_some(collapse.unwrap_or(WS_COLLAPSE) | wrap.unwrap_or(WS_WRAP)))
}

/// 飾りの線の種類（`none`・`spelling-error`・`grammar-error`、または `underline`・`overline`・`line-through`・`blink` を
/// 1 度ずつ）。頭が線の言葉でなければ None（読み進めない）。
fn decoration_line(v: &mut Values<'_, '_>) -> Result<Option<u8>, Error> {
    if v.eat_ident(b"none")? {
        return Ok(Some(0));
    }
    if v.eat_ident(b"spelling-error")? || v.eat_ident(b"grammar-error")? {
        return Ok(Some(LINE_ERROR));
    }
    // `blink` は線を引かないが、2 度は書けない（上の位で覚えて、返すときに落とす）
    const BLINK: u8 = 0x80;
    const WORDS: &[(&[u8], u8)] =
        &[(b"underline", LINE_UNDER), (b"overline", LINE_OVER), (b"line-through", LINE_THROUGH), (b"blink", BLINK)];
    let (mut bits, mut any) = (0u8, false);
    loop {
        v.budget().spend(cost::OP_STEP)?;
        let t = v.peek()?;
        let found = WORDS.iter().find(|(x, _)| t.kind == Tk::Ident && ident_is(v.s, t.inner, t.escaped, x));
        let Some(&(_, b)) = found else { break };
        v.next()?;
        if bits & b != 0 {
            return Ok(None);
        }
        bits |= b;
        any = true;
    }
    Ok(any.then_some(bits & !BLINK))
}

/// `text-decoration` のまとめ：線の種類・形・色・太さを順を問わずに 1 度ずつ（色と太さは確かめるだけで、描くのには使わない）。
fn decoration(v: &mut Values<'_, '_>, cx: Ctx) -> Result<Option<u8>, Error> {
    const STYLES: &[&[u8]] = &[b"solid", b"double", b"dotted", b"dashed", b"wavy"];
    let (mut line, mut style, mut thick, mut color) = (None, None::<u8>, false, false);
    let mut any = false;
    while !v.at_end()? {
        v.budget().spend(cost::OP_STEP)?;
        any = true;
        let t = v.peek()?;
        let is = |x: &[u8]| t.kind == Tk::Ident && ident_is(v.s, t.inner, t.escaped, x);
        if let Some(k) = STYLES.iter().position(|x| is(x)) {
            if style.is_some() {
                return Ok(None);
            }
            v.next()?;
            style = u8::try_from(k).ok();
            continue;
        }
        if is(b"auto") || is(b"from-font") {
            if thick {
                return Ok(None);
            }
            v.next()?;
            thick = true;
            continue;
        }
        if matches!(t.kind, Tk::Number | Tk::Percentage | Tk::Dimension) || v.next_is_math()? {
            let ok = v.length(cx.unitless)?.is_some_and(|l| cx.viewport || !l.unit.viewport());
            if thick || !ok {
                return Ok(None);
            }
            thick = true;
            continue;
        }
        let before = t.span.start;
        let read = decoration_line(v)?;
        if let Some(b) = read {
            if line.is_some() {
                return Ok(None);
            }
            line = Some(b);
            continue;
        }
        // 線の言葉でなければ読み進めていないので、色として読む（2 度書いた線の言葉は読み進めたので壊れた値）
        if color || v.peek()?.span.start != before || !super::valid::any_color(v)? {
            return Ok(None);
        }
        color = true;
    }
    Ok(any.then_some(line.unwrap_or(0) | (style.unwrap_or(0) << LINE_STYLE_SHIFT)))
}

/// 4 文字の札（`"liga"`・`"wght"`。U+0020〜U+007E の 4 つ。escape を解いて読む）。
fn tag(s: &[u8], t: &Token, budget: &Budget<'_>) -> Result<Option<[u8; 4]>, Error> {
    if t.kind != Tk::Str {
        return Ok(None);
    }
    let budget = budget_ref(budget);
    let mut out = [0u8; 4];
    let mut n = 0usize;
    for c in decode_string(s, t.inner, budget) {
        let b = u8::try_from(c?).ok().filter(|b| (0x20..=0x7E).contains(b));
        let (Some(b), Some(x)) = (b, out.get_mut(n)) else { return Ok(None) };
        *x = b;
        n = n.saturating_add(1);
    }
    Ok((n == 4).then_some(out))
}

/// 札の値を受ける口。
type TagFn<'f, T> = &'f mut dyn FnMut([u8; 4], T) -> Result<(), Error>;

/// `font-feature-settings`：`normal` か、札と値（整数・`on`・`off`。なければ 1）の並び。書いた順に `f` へ渡す（同じ札は後が勝つ）。
/// 整数は i32 に収める（Chrome と同じ。負の数も受ける）。返すのは形が正しいか。
pub(crate) fn features(s: &[u8], range: Span, budget: &Budget<'_>, f: TagFn<'_, i32>) -> Result<bool, Error> {
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(MathAt::fixed());
    if v.eat_ident(b"normal")? {
        return v.at_end();
    }
    loop {
        v.budget().spend(cost::OP_STEP)?;
        let t = v.next()?;
        let Some(name) = tag(s, &t, budget)? else { return Ok(false) };
        let value = if v.peek()?.kind == Tk::Number || v.next_is_math()? {
            let Some(x) = v.integer()? else { return Ok(false) };
            // 範囲に収めてから切るので、値はそのまま
            crate::math::max(crate::math::min(x, f64::from(i32::MAX)), f64::from(i32::MIN)) as i32
        } else if v.eat_ident(b"off")? {
            0
        } else {
            v.eat_ident(b"on")?;
            1
        };
        f(name, value)?;
        if v.at_end()? {
            return Ok(true);
        }
        if !v.eat(Tk::Comma)? {
            return Ok(false);
        }
    }
}

/// `font-variation-settings`：`normal` か、札と数の並び。書いた順に `f` へ渡す（同じ札は後が勝つ）。返すのは形が正しいか。
pub(crate) fn variations(s: &[u8], range: Span, budget: &Budget<'_>, f: TagFn<'_, f64>) -> Result<bool, Error> {
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(MathAt::fixed());
    if v.eat_ident(b"normal")? {
        return v.at_end();
    }
    loop {
        v.budget().spend(cost::OP_STEP)?;
        let t = v.next()?;
        let Some(name) = tag(s, &t, budget)? else { return Ok(false) };
        let Some(value) = v.number()? else { return Ok(false) };
        f(name, value)?;
        if v.at_end()? {
            return Ok(true);
        }
        if !v.eat(Tk::Comma)? {
            return Ok(false);
        }
    }
}

/// `font-size-adjust` の値（`none` は [`SizeAdjust::NONE`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SizeAdjust {
    /// 高さ・幅の種類（[`ADJUST_NONE`]・[`ADJUST_EX`] など）
    pub(crate) metric: u8,
    /// 数。`from-font` なら None
    pub(crate) value: Option<f64>,
}

pub(crate) const ADJUST_NONE: u8 = 0;
pub(crate) const ADJUST_EX: u8 = 1;
pub(crate) const ADJUST_CAP: u8 = 2;
pub(crate) const ADJUST_CH: u8 = 3;
pub(crate) const ADJUST_IC_WIDTH: u8 = 4;
pub(crate) const ADJUST_IC_HEIGHT: u8 = 5;

impl SizeAdjust {
    pub(crate) const NONE: SizeAdjust = SizeAdjust { metric: ADJUST_NONE, value: None };
}

/// `font-size-adjust`：`none` か、`[ex-height | cap-height | ch-width | ic-width | ic-height]? [from-font | 負でない数]`。
pub(crate) fn size_adjust(
    s: &[u8],
    range: Span,
    math_at: MathAt<'_>,
    budget: &Budget<'_>,
) -> Result<Option<SizeAdjust>, Error> {
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(math_at);
    if v.eat_ident(b"none")? {
        return Ok(v.at_end()?.then_some(SizeAdjust::NONE));
    }
    let metric = if v.eat_ident(b"cap-height")? {
        ADJUST_CAP
    } else if v.eat_ident(b"ch-width")? {
        ADJUST_CH
    } else if v.eat_ident(b"ic-width")? {
        ADJUST_IC_WIDTH
    } else if v.eat_ident(b"ic-height")? {
        ADJUST_IC_HEIGHT
    } else {
        v.eat_ident(b"ex-height")?;
        ADJUST_EX
    };
    let value = if v.eat_ident(b"from-font")? {
        None
    } else {
        match v.number()?.and_then(|n| v.at_least(n, 0.0)) {
            Some(n) => Some(n),
            None => return Ok(None),
        }
    };
    Ok(v.at_end()?.then_some(SizeAdjust { metric, value }))
}

/// 書体の並びの 1 つの部分。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FamilyPart {
    /// 名前の始まり（引用符で書いたか：引用符のない `serif` などは総称で、引用符があれば名前）
    Start { quoted: bool },
    /// 名前の符号位置（引用符のない言葉の間は、空白 1 つ）
    Char(char),
}

/// 確かめた `font-family` の値を、書いた順に名前ごとに読む（escape を解く。引用符のない名前の言葉の間の空白と注釈は空白 1 つ、
/// 引用符の中はそのまま。Chrome と同じ）。
pub(crate) fn families(
    s: &[u8],
    range: Span,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(FamilyPart) -> Result<(), Error>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let mut v = Values::new(s, range, budget);
    let mut start = true;
    let char_of = |c: u32| FamilyPart::Char(char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER));
    while !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        let t = v.next()?;
        match t.kind {
            Tk::Str => {
                f(FamilyPart::Start { quoted: true })?;
                for c in decode_string(s, t.inner, budget) {
                    f(char_of(c?))?;
                }
                start = false;
            }
            Tk::Ident => {
                f(if start { FamilyPart::Start { quoted: false } } else { FamilyPart::Char(' ') })?;
                start = false;
                // 名前には改行の続きがないので、文字列と同じ口（読む分を払う）で解ける
                for c in decode_string(s, t.inner, budget) {
                    f(char_of(c?))?;
                }
            }
            _ => start = true,
        }
    }
    Ok(())
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
