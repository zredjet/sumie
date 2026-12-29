//! 段 2：値（architecture.md §4.2・requirements.md FR-ST-11・FR-SH-04・FR-PT-02・ADR-66 (4)）。プロパティの値を読む。
//!
//! - 値は CSS の字句（[`crate::css::lex`]）で読む（プレゼンテーション属性も CSS の値として読む。SVG 2）。`transform` 属性
//!   は SVG 1.1 の書き方だけ（6 つの関数・名前は大文字小文字を区別・単位のない数・省いてよい `,`・名前と `(` の間の空白。
//!   CSS Transforms 1 §7.2・Chrome と同じ）
//! - 数は有限のものだけ（FR-ST-15。有限でない数は壊れた値。単位を換えたあとも確かめる）
//! - 長さは単位のまま持ち、em・ex・ch・ic・cap・lh・%・vw などは計算した値を求めるとき（文脈が要る）に解く（ADR-74）
//! - 色は sRGB の 0〜255（丸めない）と α の 0〜1（塗る段で 8 ビットにする。M3）
//! - 壊れた値は None（呼び手は宣言・属性を無視して警告する）

#![allow(dead_code, reason = "値そのものは木を作る段（M2）から使う。M1 は形の確かめだけ")]

pub(crate) mod calc;
pub(crate) mod filter;
pub(crate) mod names;
pub(crate) mod path;
pub(crate) mod shape;
pub(crate) mod svgnum;

use core::cell::Cell;

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind, Lexer, Token, decode, ident_is};
use crate::error::Error;
use crate::geom::Chain;
use crate::math;
use crate::mem::{Plain, lower_bound};
use crate::xml::lex::Span;

/// 長さの単位。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    /// 単位なし（ユーザー単位）
    None,
    Px,
    Mm,
    Cm,
    In,
    Pt,
    Pc,
    Q,
    Em,
    Ex,
    /// 文字の幅（フォントがないので 0.5em。CSS Values 4 の代わりの値。ADR-74）
    Ch,
    /// 表意文字の幅（1em）
    Ic,
    /// 大文字の高さ（0.7em）
    Cap,
    /// 行の高さ（`line-height` の計算した値）
    Lh,
    /// 根の要素の行の高さ
    Rlh,
    Rem,
    Percent,
    Vw,
    Vh,
    Vmin,
    Vmax,
    /// 行の向きと並びの向きの表示の領域の 1%（横書きなので vw・vh と同じ）
    Vi,
    Vb,
    /// px と割合の和（[`Length::pair`]。割合は使う要素の基準で解く）
    Sum,
    /// 割合と長さに分けられない式の答えと、計算したときの割合の基準（[`Length::pair`]。ほかの基準では解けない）
    Split,
}

impl Unit {
    /// 表示の領域（文書の大きさ）で決まる単位か（大きさの決まらない文書では壊れた値。ADR-66 (4)）。
    pub(crate) const fn viewport(self) -> bool {
        matches!(self, Unit::Vw | Unit::Vh | Unit::Vmin | Unit::Vmax | Unit::Vi | Unit::Vb)
    }
}

impl Plain for Unit {}

/// 長さ（単位のまま）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Length {
    pub(crate) value: f64,
    pub(crate) unit: Unit,
    pub(crate) pad: [u8; 7],
}

impl Plain for Length {}

/// [`Length::pad`] の頭：数学の関数の場所だけを持つ長さ。
const UNSOLVED: u8 = 1;

impl Length {
    /// まだ計算していない数学の関数：値の置き場 `src` の範囲 `at`（使う要素が決まってから計算する値）。
    pub(crate) fn unsolved(src: u8, at: Span) -> Length {
        let [a, b, c, d] = at.end.saturating_sub(at.start).to_le_bytes();
        Length { value: f64::from(at.start), unit: Unit::None, pad: [UNSOLVED, src, a, b, c, d, 0] }
    }

    /// [`Length::unsolved`] の置き場と範囲。
    pub(crate) fn unsolved_at(&self) -> Option<(u8, Span)> {
        let [mark, src, a, b, c, d, _] = self.pad;
        let start = self.value as u32;
        let end = start.saturating_add(u32::from_le_bytes([a, b, c, d]));
        (mark == UNSOLVED).then_some((src, Span { start, end }))
    }

    pub(crate) const fn new(value: f64, unit: Unit) -> Length {
        Length { value, unit, pad: [0; 7] }
    }

    /// [`Unit::Sum`] か [`Unit::Split`] の長さ：有限の f32 の 2 つを `value` のビットに詰める（上の半分が有限なので、f64 としても有限。
    /// Chrome も f32 の組で持つ）。
    fn pair(unit: Unit, a: f64, b: f64) -> Length {
        let bits = u64::from((a as f32).to_bits()).wrapping_shl(32) | u64::from((b as f32).to_bits());
        Length::new(f64::from_bits(bits), unit)
    }

    /// 割合の基準で値が変わる長さか。
    pub(crate) fn relative(&self) -> bool {
        matches!(self.unit, Unit::Percent | Unit::Sum | Unit::Split)
    }

    /// 割合の基準で値が変わる長さを、100% が `basis` のときの px にする（基準がないか、[`Unit::Split`] の基準と違えば None）。
    pub(crate) fn on(&self, basis: Option<f64>) -> Option<f64> {
        let basis = basis?;
        let bits = self.value.to_bits();
        let part = |x: u64| f64::from(f32::from_bits(x as u32));
        let (a, b) = (part(bits.wrapping_shr(32)), part(bits));
        let v = match self.unit {
            Unit::Sum => a + b * basis / 100.0,
            Unit::Split if f64::from(basis as f32) == b => a,
            Unit::Split => return None,
            _ => self.value * basis / 100.0,
        };
        Some(v).filter(|x| x.is_finite())
    }

    /// 絶対の単位を px（ユーザー単位）にする（96 dpi）。文脈の要る単位は None。
    pub(crate) fn absolute_px(&self) -> Option<f64> {
        let k = match self.unit {
            Unit::None | Unit::Px => 1.0,
            Unit::In => 96.0,
            Unit::Cm => 96.0 / 2.54,
            Unit::Mm => 96.0 / 25.4,
            Unit::Q => 96.0 / 101.6,
            Unit::Pt => 96.0 / 72.0,
            Unit::Pc => 16.0,
            _ => return None,
        };
        Some(self.value * k).filter(|v| v.is_finite())
    }
}

/// 色（sRGB。r・g・b は 0〜255、a は 0〜1。丸めない）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Color {
    pub(crate) r: f32,
    pub(crate) g: f32,
    pub(crate) b: f32,
    pub(crate) a: f32,
}

impl Plain for Color {}

/// sRGB の 8 ビットの値から linearRGB の 8 ビットの値（`round(255 · EOTF(i / 255))`。EOTF は sRGB の式：`c ≤ 0.04045` なら
/// `c / 12.92`、ほかは `((c + 0.055) / 1.055)^2.4`。試験が `crate::math::pow` で確かめる）。
pub(crate) const LINEAR8: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 5,
    5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 10, 10, 10, 11, 11, 12, 12, 12, 13, 13, 13, 14, 14, 15, 15, 16,
    16, 17, 17, 17, 18, 18, 19, 19, 20, 20, 21, 22, 22, 23, 23, 24, 24, 25, 25, 26, 27, 27, 28, 29, 29, 30, 30, 31, 32,
    32, 33, 34, 35, 35, 36, 37, 37, 38, 39, 40, 41, 41, 42, 43, 44, 45, 45, 46, 47, 48, 49, 50, 51, 51, 52, 53, 54, 55,
    56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 76, 77, 78, 79, 80, 81, 82, 84, 85, 86,
    87, 88, 90, 91, 92, 93, 95, 96, 97, 99, 100, 101, 103, 104, 105, 107, 108, 109, 111, 112, 114, 115, 116, 118, 119,
    121, 122, 124, 125, 127, 128, 130, 131, 133, 134, 136, 138, 139, 141, 142, 144, 146, 147, 149, 151, 152, 154, 156,
    157, 159, 161, 163, 164, 166, 168, 170, 171, 173, 175, 177, 179, 181, 183, 184, 186, 188, 190, 192, 194, 196, 198,
    200, 202, 204, 206, 208, 210, 212, 214, 216, 218, 220, 222, 224, 226, 229, 231, 233, 235, 237, 239, 242, 244, 246,
    248, 250, 253, 255,
];

impl Color {
    pub(crate) const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    pub(crate) const TRANSPARENT: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

    /// r・g・b を 8 ビットに丸めて（四捨五入。0〜255 に切り詰める）linearRGB の 8 ビットの値にする（α はそのまま）。Chrome は
    /// mask の中身を描くとき、color-interpolation が linearRGB の要素の色をこう直してから描く（ADR-125 (6)）。
    pub(crate) fn to_linear(self) -> Color {
        let ch = |v: f32| -> f32 {
            let i = if v.is_nan() || v <= 0.0 {
                0usize
            } else if v >= 255.0 {
                255
            } else {
                v.round() as usize
            };
            f32::from(LINEAR8.get(i).copied().unwrap_or(0))
        };
        Color { r: ch(self.r), g: ch(self.g), b: ch(self.b), a: self.a }
    }

    const fn rgb24(v: u32) -> Color {
        Color { r: ((v >> 16) & 0xFF) as f32, g: ((v >> 8) & 0xFF) as f32, b: (v & 0xFF) as f32, a: 1.0 }
    }
}

/// 色の値（`currentColor` は計算した値を求めるときに解く）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ColorValue {
    Color(Color),
    CurrentColor,
}

/// 塗り（`fill`・`stroke`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Paint {
    None,
    Color(ColorValue),
    /// `url(#id)`（`href` は値の中の url の中身の範囲）と、参照先が使えないときの代わり
    Url {
        href: Span,
        escaped: bool,
        fallback: Fallback,
    },
    ContextFill,
    ContextStroke,
}

/// url の塗りの代わり。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Fallback {
    /// 書いていない（参照先がなければ none）
    Unset,
    None,
    Color(ColorValue),
}

/// 変形の行列（`geom` に置く。ADR-89 (5)）。
pub(crate) use crate::geom::{Matrix4, Transform};

/// `viewBox`。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ViewBox {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
}

/// `preserveAspectRatio` の揃え方（`none` と 9 つ）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    None,
    XMinYMin,
    XMidYMin,
    XMaxYMin,
    XMinYMid,
    XMidYMid,
    XMaxYMid,
    XMinYMax,
    XMidYMax,
    XMaxYMax,
}

/// `preserveAspectRatio`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Aspect {
    pub(crate) align: Align,
    pub(crate) slice: bool,
}

impl Aspect {
    pub(crate) const DEFAULT: Aspect = Aspect { align: Align::XMidYMid, slice: false };
}

/// 計算の答えを長さにする（数は [`MathAt::numbers`] のときだけ）。
fn length_of(x: calc::Num, math_at: MathAt<'_>) -> Option<Length> {
    // 組で書けない式は、基準がなければ決まらない
    if x.flags & calc::SPLIT != 0 && math_at.basis.is_none() {
        return None;
    }
    if let Some(n) = x.as_number() {
        return math_at.numbers.then(|| Length::new(n, Unit::None));
    }
    let (px, pct) = x.as_length()?;
    if x.flags & calc::HAS_PERCENT == 0 {
        Some(Length::new(px, Unit::Px))
    } else if x.pure_percent() {
        Some(Length::new(pct, Unit::Percent))
    } else {
        // 基準が要る
        math_at.basis.and(x.as_px()).map(|v| Length::new(v, Unit::Px))
    }
}

/// 値の字句を、空白を飛ばしながら読む口（複製すると、読めるかを試してから戻せる。読み直す分も払う）。
#[derive(Clone, Copy)]
pub(crate) struct Values<'s, 'b> {
    pub(crate) s: &'s [u8],
    lex: Lexer<'s, 'b>,
    peeked: Option<Token>,
    budget: &'b Budget<'b>,
    /// 最後に読んだ色が、昔の書き方（`,` で区切る）の rgb()・rgba() か（[`Values::color`]）
    pub(crate) comma_rgb: bool,
    /// 最後に読んだ数・長さ・角度が、数学の関数の答えか（範囲の外なら、捨てずに端に切る）
    computed: bool,
    /// 最後に読んだ数学の関数の答えが、割合の基準に依るか
    relative: bool,
    /// [`Values::is_percentage`] の計算の分
    percentage: bool,
    /// 数学の関数を計算する文脈（なければ数学の関数を読まない）
    math_at: Option<MathAt<'b>>,
}

/// 数学の関数（`calc()` など）を計算する文脈。
#[derive(Clone, Copy)]
pub(crate) struct MathAt<'f> {
    /// 文脈の要る長さの単位（em・vw など）を px にする口（[`calc::Scene`]）
    pub(crate) px: &'f (dyn Fn(f64, Unit) -> Option<f64> + 'f),
    /// 100% の長さ（決まらなければ None：割合と長さの混ざった式は読めない）
    pub(crate) basis: Option<f64>,
    /// 答えが単位のない数でも長さとして受けるか（SVG のプロパティとプレゼンテーション属性）
    pub(crate) numbers: bool,
}

impl MathAt<'static> {
    /// 文字の大きさや表示の領域に依らない計算だけを読む文脈（宣言ごとに 1 度だけ読んで、要素が分け合う値）。
    pub(crate) fn fixed() -> MathAt<'static> {
        fn none(_: f64, _: Unit) -> Option<f64> {
            None
        }
        MathAt { px: &none, basis: None, numbers: false }
    }

    /// 値の形だけを確かめる文脈（答えの数に意味はない）。`viewport` は表示の領域で決まる単位を受けるか。
    pub(crate) fn shape(viewport: bool, numbers: bool) -> MathAt<'static> {
        fn any(v: f64, _: Unit) -> Option<f64> {
            Some(v)
        }
        fn fixed(v: f64, u: Unit) -> Option<f64> {
            (!u.viewport()).then_some(v)
        }
        MathAt { px: if viewport { &any } else { &fixed }, basis: Some(100.0), numbers }
    }
}

/// 長さか割合（[`Values::len_or_sum`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Extent {
    One(Length),
    /// 長さ（px）と割合の和
    Sum(f64, f64),
    /// 長さと割合に分けられない式（`min(10px, 5%)` など。[`MathAt::basis`] での px。基準がなければ None）
    Whole(Option<f64>),
}

/// 数・長さ・角度のどれか（[`Values::quantity`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Quantity {
    Number(f64),
    Length(Length),
    Angle(f64),
}

impl<'s, 'b> Values<'s, 'b> {
    pub(crate) fn new(s: &'s [u8], range: Span, budget: &'b Budget<'b>) -> Values<'s, 'b> {
        let lex = Lexer::over(s, range, budget);
        Values {
            s,
            lex,
            peeked: None,
            budget,
            comma_rgb: false,
            computed: false,
            relative: false,
            percentage: false,
            math_at: None,
        }
    }

    /// 数学の関数を `math_at` で計算して読むようにする。
    pub(crate) fn with_math(mut self, math_at: MathAt<'b>) -> Values<'s, 'b> {
        self.math_at = Some(math_at);
        self
    }

    /// 100% の長さを替える（向きの違う長さが並ぶ値）。
    pub(crate) fn percents_of(&mut self, basis: Option<f64>) {
        if let Some(p) = self.math_at.as_mut() {
            p.basis = basis;
        }
    }

    /// 次が、この口が計算する数学の関数か。
    pub(crate) fn next_is_math(&mut self) -> Result<bool, Error> {
        let t = self.peek()?;
        Ok(self.math_at.is_some() && calc::is_math(self.s, &t))
    }

    /// 最後に読んだ数・長さ・角度が、数学の関数の答えか。
    pub(crate) fn is_computed(&self) -> bool {
        self.computed
    }

    /// 最後に読んだ長さが、割合の入った計算の答えか（割合だけの式も）。
    pub(crate) fn is_relative(&self) -> bool {
        self.computed && self.relative
    }

    /// 最後に読んだ長さが、割合だけの計算の答えか（`calc(5% * 2)`・`min(5%, 9%)`。長さの項があれば、0px でも違う）。
    pub(crate) fn is_percentage(&self) -> bool {
        self.computed && self.percentage
    }

    /// いま読んだ値 `v` を `lo` 以上にする：直に書いた値なら範囲の外は壊れた値、計算の答えなら端に切る。
    pub(crate) fn at_least(&self, v: f64, lo: f64) -> Option<f64> {
        if v >= lo { Some(v) } else { self.computed.then_some(lo) }
    }

    /// いま読んだ長さを 0 以上にする（[`Values::at_least`] と同じ決まり）。
    pub(crate) fn not_negative(&self, l: Length) -> Option<Length> {
        self.at_least(l.value, 0.0).map(|v| Length::new(v, l.unit))
    }

    /// 次が数学の関数なら、計算して `to_kind` の型で読む。文脈がない・書き方が違う・型が合わないなら、読む前の位置に戻して None。
    fn figure<T>(
        &mut self,
        percents: calc::Percents,
        to_kind: impl FnOnce(calc::Num) -> Option<T>,
    ) -> Result<Option<T>, Error> {
        let Some(math_at) = self.math_at else { return Ok(None) };
        let back = *self;
        if let calc::Read::Value(x) = self.math(&calc::Scene { percents, px: math_at.px, size: None })?
            && let (relative, percentage) = (x.needs_basis(), x.is_percentage())
            && let Some(x) = to_kind(x)
        {
            (self.computed, self.relative, self.percentage) = (true, relative, percentage);
            return Ok(Some(x));
        }
        *self = back;
        Ok(None)
    }

    /// 次の数・長さか割合・角度を、型を決めずに読む（数学の関数を型ごとに計算し直さないため）。
    pub(crate) fn quantity(&mut self) -> Result<Option<Quantity>, Error> {
        if let Some(x) = self.number_token()? {
            return Ok(Some(Quantity::Number(x)));
        }
        if self.peek()?.kind == Kind::Function {
            let math_at = self.math_at;
            return self.figure(calc::Percents::Of(math_at.and_then(|p| p.basis)), |x| {
                let length = |x| math_at.and_then(|p| length_of(x, p)).map(Quantity::Length);
                x.as_number().map(Quantity::Number).or_else(|| x.as_angle().map(Quantity::Angle)).or_else(|| length(x))
            });
        }
        if let Some(l) = self.length(false)? {
            return Ok(Some(Quantity::Length(l)));
        }
        Ok(self.angle(false)?.map(Quantity::Angle))
    }

    /// 長さか割合を、割合を解かずに読む（使う所で基準が変わりうる値）。
    pub(crate) fn len_or_sum(&mut self, unitless: bool) -> Result<Option<Extent>, Error> {
        let math_at = self.math_at;
        if let Some(math_at) = math_at
            && self.peek()?.kind == Kind::Function
        {
            return self.figure(calc::Percents::Of(math_at.basis), |x| {
                let px = x.as_px();
                if px.is_some() && x.flags & calc::SPLIT != 0 {
                    Some(Extent::Whole(math_at.basis.and(px)))
                } else if px.is_some() && x.flags & calc::HAS_PERCENT != 0 && !x.pure_percent() {
                    x.as_length().map(|(px, pct)| Extent::Sum(px, pct))
                } else {
                    length_of(x, math_at).map(Extent::One)
                }
            });
        }
        Ok(self.length(unitless)?.map(Extent::One))
    }

    /// 受け継ぐ長さ：割合の混ざった計算は、使う要素の基準で解けるように、組か、基準と組にした答えで返す。
    pub(crate) fn carried(&mut self, unitless: bool) -> Result<Option<Length>, Error> {
        let basis = self.math_at.and_then(|p| p.basis);
        Ok(match self.len_or_sum(unitless)? {
            Some(Extent::One(l)) => Some(l),
            Some(Extent::Sum(px, pct)) => Some(Length::pair(Unit::Sum, px, pct)),
            Some(Extent::Whole(v)) => v.zip(basis).map(|(v, basis)| Length::pair(Unit::Split, v, basis)),
            None => None,
        })
    }

    /// `calc-size()` の 2 つ目の引数を、関数の閉じのかっこまで読む：式の答えの px。`size` は 1 つ目の引数の px
    /// （None なら `size` と書けない）。1 つ目の引数の長さか割合の px は [`Values::settled`]。
    pub(crate) fn sized(&mut self, size: Option<f64>) -> Result<Option<f64>, Error> {
        let Some(math_at) = self.math_at else { return Ok(None) };
        let scene = calc::Scene { percents: calc::Percents::Of(math_at.basis), px: math_at.px, size };
        Ok(self.size_sum(&scene)?.and_then(|x| self.settled(length_of(x, math_at)?)))
    }

    /// 長さか割合 `l` を、数学の関数の文脈で px にする。
    pub(crate) fn settled(&self, l: Length) -> Option<f64> {
        let math_at = self.math_at?;
        if l.relative() {
            return l.on(math_at.basis);
        }
        l.absolute_px().or_else(|| (math_at.px)(l.value, l.unit)).filter(|x| x.is_finite())
    }

    pub(crate) fn budget(&self) -> &'b Budget<'b> {
        self.budget
    }

    /// 次の空白でない字句を見る。
    pub(crate) fn peek(&mut self) -> Result<Token, Error> {
        if let Some(t) = self.peeked {
            return Ok(t);
        }
        loop {
            let t = self.lex.next()?;
            if t.kind != Kind::Whitespace {
                self.peeked = Some(t);
                return Ok(t);
            }
        }
    }

    pub(crate) fn next(&mut self) -> Result<Token, Error> {
        let t = self.peek()?;
        self.peeked = None;
        Ok(t)
    }

    pub(crate) fn at_end(&mut self) -> Result<bool, Error> {
        Ok(self.peek()?.kind == Kind::Eof)
    }

    /// 次が ident `w`（小文字）なら読む。
    pub(crate) fn eat_ident(&mut self, w: &[u8]) -> Result<bool, Error> {
        let t = self.peek()?;
        if t.kind == Kind::Ident && ident_is(self.s, t.inner, t.escaped, w) {
            self.next()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn eat(&mut self, k: Kind) -> Result<bool, Error> {
        if self.peek()?.kind == k {
            self.next()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// 単位の名前（dimension の単位。大文字小文字を問わない）。
    fn unit(&self, t: &Token) -> Option<Unit> {
        let is = |w: &[u8]| ident_is(self.s, t.inner, t.escaped, w);
        Some(if is(b"px") {
            Unit::Px
        } else if is(b"mm") {
            Unit::Mm
        } else if is(b"cm") {
            Unit::Cm
        } else if is(b"in") {
            Unit::In
        } else if is(b"pt") {
            Unit::Pt
        } else if is(b"pc") {
            Unit::Pc
        } else if is(b"q") {
            Unit::Q
        } else if is(b"em") {
            Unit::Em
        } else if is(b"ex") {
            Unit::Ex
        } else if is(b"ch") {
            Unit::Ch
        } else if is(b"ic") {
            Unit::Ic
        } else if is(b"cap") {
            Unit::Cap
        } else if is(b"lh") {
            Unit::Lh
        } else if is(b"rlh") {
            Unit::Rlh
        } else if is(b"rem") {
            Unit::Rem
        } else if is(b"vi") {
            Unit::Vi
        } else if is(b"vb") {
            Unit::Vb
        } else if is(b"vw") {
            Unit::Vw
        } else if is(b"vh") {
            Unit::Vh
        } else if is(b"vmin") {
            Unit::Vmin
        } else if is(b"vmax") {
            Unit::Vmax
        } else {
            return None;
        })
    }

    /// 直に書いた数（有限のものだけ）。
    fn number_token(&mut self) -> Result<Option<f64>, Error> {
        let t = self.peek()?;
        if t.kind == Kind::Number && t.finite {
            self.next()?;
            self.computed = false;
            return Ok(Some(t.value));
        }
        Ok(None)
    }

    /// 数（有限のものだけ）。
    pub(crate) fn number(&mut self) -> Result<Option<f64>, Error> {
        if self.peek()?.kind == Kind::Function {
            return self.figure(calc::Percents::No, |x| x.as_number());
        }
        self.number_token()
    }

    /// 整数（計算の答えは、近い整数に丸める。ちょうど半分は大きい方。Chrome と同じ）。
    pub(crate) fn integer(&mut self) -> Result<Option<f64>, Error> {
        let whole = self.peek()?.flag;
        let Some(x) = self.number()? else { return Ok(None) };
        Ok(if self.computed { Some((x + 0.5).floor()) } else { whole.then_some(x) })
    }

    /// 数か割合（割合は 100 分の 1 の数で）。
    pub(crate) fn ratio(&mut self) -> Result<Option<f64>, Error> {
        if self.peek()?.kind == Kind::Function {
            return self.figure(calc::Percents::Own, |x| x.as_number().or_else(|| x.as_percent().map(|p| p / 100.0)));
        }
        if let Some(x) = self.number_token()? {
            return Ok(Some(x));
        }
        Ok(self.percent()?.map(|p| p / 100.0))
    }

    /// 割合（`50%` は 50）。
    pub(crate) fn percent(&mut self) -> Result<Option<f64>, Error> {
        let t = self.peek()?;
        if t.kind == Kind::Function {
            return self.figure(calc::Percents::Own, |x| x.as_percent());
        }
        if t.kind != Kind::Percentage || !t.finite {
            return Ok(None);
        }
        self.next()?;
        self.computed = false;
        Ok(Some(t.value))
    }

    /// `font-weight` の数（1〜1000。計算の答えは端に切り、1/4 刻みにする。Chrome と同じ）。
    pub(crate) fn weight_number(&mut self) -> Result<Option<f64>, Error> {
        let Some(x) = self.number()? else { return Ok(None) };
        if self.computed {
            return Ok(Some((math::clamp(x, 1.0, 1000.0) * 4.0).trunc() / 4.0));
        }
        Ok(Some(x).filter(|x| (1.0..=1000.0).contains(x)))
    }

    /// `oblique` の角度（度。−90〜90。計算の答えは、∞ も端に切る）。
    pub(crate) fn oblique(&mut self) -> Result<Option<f64>, Error> {
        if self.peek()?.kind == Kind::Function {
            return self.figure(calc::Percents::No, |x| x.as_angle_raw().map(|a| math::clamp(a, -90.0, 90.0)));
        }
        Ok(self.angle(false)?.filter(|a| (-90.0..=90.0).contains(a)))
    }

    /// 長さか割合（`unitless` なら直に書いた単位のない数も受ける。計算の答えの数は [`MathAt::numbers`]）。割合と長さの混ざった式は
    /// [`MathAt::basis`] で px にし、割合だけの式は割合のまま返す。
    pub(crate) fn length(&mut self, unitless: bool) -> Result<Option<Length>, Error> {
        let t = self.peek()?;
        if !t.finite {
            return Ok(None);
        }
        let l = match t.kind {
            Kind::Function => {
                let Some(math_at) = self.math_at else { return Ok(None) };
                return self.figure(calc::Percents::Of(math_at.basis), |x| length_of(x, math_at));
            }
            Kind::Number if unitless || t.value == 0.0 => Length::new(t.value, Unit::None),
            Kind::Percentage => Length::new(t.value, Unit::Percent),
            Kind::Dimension => match self.unit(&t) {
                Some(u) => Length::new(t.value, u),
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        self.next()?;
        self.computed = false;
        Ok(Some(l))
    }

    /// 単位のある角度だけを度で（`rotate` プロパティ：単位のない 0 は角度でない。Chrome と同じ。単位 B の 2 回目のレビュー）。
    pub(crate) fn angle_dim(&mut self) -> Result<Option<f64>, Error> {
        if !matches!(self.peek()?.kind, Kind::Dimension | Kind::Function) {
            return Ok(None);
        }
        self.angle(false)
    }

    /// 角度を度で（`unitless` なら単位のない数も度として受ける。単位のない 0 はいつも受ける）。
    pub(crate) fn angle(&mut self, unitless: bool) -> Result<Option<f64>, Error> {
        let t = self.peek()?;
        if !t.finite {
            return Ok(None);
        }
        let deg = match t.kind {
            Kind::Function => return self.figure(calc::Percents::No, |x| x.as_angle()),
            Kind::Number if unitless || t.value == 0.0 => t.value,
            Kind::Dimension => {
                let is = |w: &[u8]| ident_is(self.s, t.inner, t.escaped, w);
                if is(b"deg") {
                    t.value
                } else if is(b"rad") {
                    t.value * math::RAD_TO_DEG
                } else if is(b"grad") {
                    t.value * 0.9
                } else if is(b"turn") {
                    t.value * 360.0
                } else {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        };
        if !deg.is_finite() {
            return Ok(None);
        }
        self.next()?;
        self.computed = false;
        Ok(Some(deg))
    }

    /// 色（`currentColor` を含む）。
    pub(crate) fn color(&mut self) -> Result<Option<ColorValue>, Error> {
        self.budget.spend(cost::OP_STEP)?;
        let t = self.peek()?;
        match t.kind {
            Kind::Hash => {
                self.next()?;
                let mut buf = [0u8; 24];
                Ok(short_name(self.s, &t, &mut buf).and_then(hex).map(ColorValue::Color))
            }
            Kind::Ident => {
                self.next()?;
                if ident_is(self.s, t.inner, t.escaped, b"currentcolor") {
                    return Ok(Some(ColorValue::CurrentColor));
                }
                if ident_is(self.s, t.inner, t.escaped, b"transparent") {
                    return Ok(Some(ColorValue::Color(Color::TRANSPARENT)));
                }
                let mut buf = [0u8; 24];
                Ok(short_name(self.s, &t, &mut buf).and_then(named).map(ColorValue::Color))
            }
            Kind::Function => {
                self.next()?;
                let is = |w: &[u8]| ident_is(self.s, t.inner, t.escaped, w);
                let c = if is(b"rgb") || is(b"rgba") {
                    self.rgb()?
                } else if is(b"hsl") || is(b"hsla") {
                    self.hsl()?
                } else if is(b"hwb") {
                    self.hwb()?
                } else {
                    None
                };
                Ok(c.map(ColorValue::Color))
            }
            _ => Ok(None),
        }
    }

    /// 色の関数の引数：昔の書き方（`,` で区切る。3 つか 4 つ）と新しい書き方（空白で区切り、`/` のあとに α）。
    /// 返すのは成分と α と、昔の書き方だったか。
    fn components(&mut self, legacy_ok: bool) -> Result<Option<([Comp; 3], f64, bool)>, Error> {
        let mut comps = [Comp::None; 3];
        let first = self.comp()?;
        let Some(c0) = first else { return Ok(None) };
        comps[0] = c0;
        let legacy = legacy_ok && self.eat(Kind::Comma)?;
        for k in 1..3 {
            let Some(c) = self.comp()? else { return Ok(None) };
            if let Some(x) = comps.get_mut(k) {
                *x = c;
            }
            if legacy && k < 2 && !self.eat(Kind::Comma)? {
                return Ok(None);
            }
        }
        let mut alpha = 1.0;
        let sep = if legacy {
            self.eat(Kind::Comma)?
        } else if self.peek()?.is_delim(b'/') {
            self.next()?;
            true
        } else {
            false
        };
        if sep {
            alpha = match self.comp()? {
                Some(Comp::Num(v)) => v,
                Some(Comp::Pct(p)) => p / 100.0,
                Some(Comp::NoneKw) if !legacy => 0.0,
                _ => return Ok(None),
            };
        }
        if !self.eat(Kind::RParen)? && !self.at_end()? {
            return Ok(None);
        }
        // 昔の書き方は `none` を書けない
        if legacy && comps.iter().any(|c| matches!(c, Comp::NoneKw)) {
            return Ok(None);
        }
        Ok(Some((comps, math::clamp(alpha, 0.0, 1.0), legacy)))
    }

    fn comp(&mut self) -> Result<Option<Comp>, Error> {
        let t = self.peek()?;
        if !t.finite {
            return Ok(None);
        }
        let c = match t.kind {
            Kind::Number => Comp::Num(t.value),
            Kind::Percentage => Comp::Pct(t.value),
            Kind::Dimension => match self.angle(false)? {
                Some(d) => return Ok(Some(Comp::Angle(d))),
                None => return Ok(None),
            },
            Kind::Ident if ident_is(self.s, t.inner, t.escaped, b"none") => Comp::NoneKw,
            // 数学の関数：色を読む所には要素の文脈がないので、文字の大きさや表示の領域に依る計算（`calc(1em / 1px)`）は読まない
            Kind::Function => {
                let math_at = self.math_at.replace(MathAt::fixed());
                let c = self.figure(calc::Percents::Own, |x| {
                    let num = x.as_number().map(Comp::Num);
                    num.or_else(|| x.as_percent().map(Comp::Pct)).or_else(|| x.as_angle().map(Comp::Angle))
                });
                self.math_at = math_at;
                return c;
            }
            _ => return Ok(None),
        };
        self.next()?;
        Ok(Some(c))
    }

    fn rgb(&mut self) -> Result<Option<Color>, Error> {
        let Some((c, a, legacy)) = self.components(true)? else { return Ok(None) };
        let ch = |x: Comp| match x {
            Comp::Num(v) => math::clamp(v, 0.0, 255.0),
            Comp::Pct(p) => math::clamp(p * 2.55, 0.0, 255.0),
            Comp::NoneKw | Comp::None | Comp::Angle(_) => 0.0,
        };
        // 角度は rgb() に書けない
        if c.iter().any(|x| matches!(x, Comp::Angle(_))) {
            return Ok(None);
        }
        self.comma_rgb = legacy;
        // 昔の書き方は、3 つとも数か 3 つとも割合（CSS Color 4 §5.1）
        let pct = c.iter().filter(|x| matches!(x, Comp::Pct(_))).count();
        if legacy && pct != 0 && pct != 3 {
            return Ok(None);
        }
        Ok(Some(Color { r: ch(c[0]) as f32, g: ch(c[1]) as f32, b: ch(c[2]) as f32, a: a as f32 }))
    }

    fn hsl(&mut self) -> Result<Option<Color>, Error> {
        let Some((c, a, legacy)) = self.components(true)? else { return Ok(None) };
        // 昔の書き方の彩度と明度は割合だけ
        if legacy && !(matches!(c[1], Comp::Pct(_)) && matches!(c[2], Comp::Pct(_))) {
            return Ok(None);
        }
        // 色相だけが角度を書ける
        let h = match c[0] {
            Comp::Num(v) | Comp::Angle(v) => v,
            Comp::NoneKw => 0.0,
            _ => return Ok(None),
        };
        let pct = |x: Comp| match x {
            Comp::Pct(p) => Some(math::clamp(p, 0.0, 100.0) / 100.0),
            Comp::Num(n) => Some(math::clamp(n, 0.0, 100.0) / 100.0),
            Comp::NoneKw => Some(0.0),
            Comp::None | Comp::Angle(_) => None,
        };
        let (Some(s), Some(l)) = (pct(c[1]), pct(c[2])) else { return Ok(None) };
        let (r, g, b) = hsl_to_rgb(h, s, l);
        Ok(Some(Color { r: (r * 255.0) as f32, g: (g * 255.0) as f32, b: (b * 255.0) as f32, a: a as f32 }))
    }

    fn hwb(&mut self) -> Result<Option<Color>, Error> {
        let Some((c, a, _)) = self.components(false)? else { return Ok(None) };
        let h = match c[0] {
            Comp::Num(v) | Comp::Angle(v) => v,
            Comp::NoneKw => 0.0,
            _ => return Ok(None),
        };
        let pct = |x: Comp| match x {
            Comp::Pct(p) => Some(math::clamp(p, 0.0, 100.0) / 100.0),
            Comp::Num(n) => Some(math::clamp(n, 0.0, 100.0) / 100.0),
            Comp::NoneKw => Some(0.0),
            Comp::None | Comp::Angle(_) => None,
        };
        let (Some(w), Some(bk)) = (pct(c[1]), pct(c[2])) else { return Ok(None) };
        let (r, g, b) = if w + bk >= 1.0 {
            let gray = w / (w + bk);
            (gray, gray, gray)
        } else {
            let (r, g, b) = hsl_to_rgb(h, 1.0, 0.5);
            let k = 1.0 - w - bk;
            (r * k + w, g * k + w, b * k + w)
        };
        Ok(Some(Color { r: (r * 255.0) as f32, g: (g * 255.0) as f32, b: (b * 255.0) as f32, a: a as f32 }))
    }

    /// 塗り（`none`・色・`url(...)`［代わり］・`context-fill`・`context-stroke`）。
    pub(crate) fn paint(&mut self) -> Result<Option<Paint>, Error> {
        if self.eat_ident(b"none")? {
            return Ok(Some(Paint::None));
        }
        if self.eat_ident(b"context-fill")? {
            return Ok(Some(Paint::ContextFill));
        }
        if self.eat_ident(b"context-stroke")? {
            return Ok(Some(Paint::ContextStroke));
        }
        let t = self.peek()?;
        let url = match t.kind {
            Kind::Url => {
                self.next()?;
                Some((t.inner, t.escaped))
            }
            Kind::Function if ident_is(self.s, t.inner, t.escaped, b"url") => {
                self.next()?;
                let v = self.next()?;
                if v.kind != Kind::Str || !self.eat(Kind::RParen)? {
                    return Ok(None);
                }
                Some((v.inner, v.escaped))
            }
            _ => None,
        };
        if let Some((href, escaped)) = url {
            if self.at_end()? {
                return Ok(Some(Paint::Url { href, escaped, fallback: Fallback::Unset }));
            }
            let fb = if self.eat_ident(b"none")? {
                Fallback::None
            } else {
                match self.color()? {
                    Some(c) => Fallback::Color(c),
                    None => return Ok(None),
                }
            };
            return Ok(Some(Paint::Url { href, escaped, fallback: fb }));
        }
        Ok(self.color()?.map(Paint::Color))
    }

    /// 数の並び（`,` か空白で区切る。`viewBox`・`stroke-dasharray` など）。`f` に順に渡し、並べ終えた数を返す。
    pub(crate) fn number_list(&mut self, f: &mut dyn FnMut(f64) -> Result<(), Error>) -> Result<Option<usize>, Error> {
        let mut n = 0usize;
        loop {
            self.budget.spend(cost::OP_STEP)?;
            match self.number()? {
                Some(v) => {
                    f(v)?;
                    n = n.saturating_add(1);
                }
                None => return Ok(if self.at_end()? && n > 0 { Some(n) } else { None }),
            }
            if self.at_end()? {
                return Ok(Some(n));
            }
            let comma = self.eat(Kind::Comma)?;
            if comma && self.at_end()? {
                return Ok(None);
            }
        }
    }
}

/// 色の成分。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Comp {
    None,
    Num(f64),
    Pct(f64),
    /// 角度（度。色相だけに書ける）
    Angle(f64),
    NoneKw,
}

/// 短い名前（ident・hash の中身）を escape を解いて ASCII で `buf` に写す（長いか ASCII でなければ None）。
fn short_name<'a>(s: &[u8], t: &Token, buf: &'a mut [u8; 24]) -> Option<&'a [u8]> {
    if !t.escaped {
        let raw = t.inner.of(s);
        let n = raw.len();
        if n > buf.len() {
            return None;
        }
        for (d, &b) in buf.iter_mut().zip(raw) {
            *d = b;
        }
        return buf.get(..n);
    }
    let mut n = 0usize;
    for c in decode(s, t.inner) {
        let b = u8::try_from(c).ok().filter(u8::is_ascii)?;
        *buf.get_mut(n)? = b;
        n = n.saturating_add(1);
    }
    buf.get(..n)
}

/// `#rgb`・`#rgba`・`#rrggbb`・`#rrggbbaa`（16 進は大文字小文字を問わない）。
fn hex(h: &[u8]) -> Option<Color> {
    let d = |c: u8| -> Option<u32> {
        match c {
            b'0'..=b'9' => Some(u32::from(c.saturating_sub(b'0'))),
            b'a'..=b'f' => Some(u32::from(c.saturating_sub(b'a')).saturating_add(10)),
            b'A'..=b'F' => Some(u32::from(c.saturating_sub(b'A')).saturating_add(10)),
            _ => None,
        }
    };
    let mut v = [0u32; 8];
    for (k, &c) in h.iter().enumerate() {
        *v.get_mut(k)? = d(c)?;
    }
    let two = |hi: u32, lo: u32| (hi.saturating_mul(16).saturating_add(lo)) as f32;
    let one = |x: u32| x.saturating_mul(17) as f32;
    Some(match h.len() {
        3 => Color { r: one(v[0]), g: one(v[1]), b: one(v[2]), a: 1.0 },
        4 => Color { r: one(v[0]), g: one(v[1]), b: one(v[2]), a: one(v[3]) / 255.0 },
        6 => Color { r: two(v[0], v[1]), g: two(v[2], v[3]), b: two(v[4], v[5]), a: 1.0 },
        8 => Color { r: two(v[0], v[1]), g: two(v[2], v[3]), b: two(v[4], v[5]), a: two(v[6], v[7]) / 255.0 },
        _ => return None,
    })
}

/// 名前の色（大文字小文字を問わない）。
fn named(name: &[u8]) -> Option<Color> {
    if name.len() > 24 || !name.is_ascii() {
        return None;
    }
    let mut buf = [0u8; 24];
    let lower = buf.get_mut(..name.len())?;
    for (d, &s) in lower.iter_mut().zip(name) {
        *d = if s.is_ascii_uppercase() { s.saturating_add(32) } else { s };
    }
    let lower: &[u8] = lower;
    let table = names::NAMED;
    let i = lower_bound(table, |(n, _)| *n < lower);
    table.get(i).filter(|(n, _)| *n == lower).map(|&(_, v)| Color::rgb24(v))
}

/// HSL（h は度、s・l は 0〜1）を sRGB の 0〜1 に（CSS Color 4 §7.1 の式）。
fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let h = math::rem_euclid(h, 360.0);
    let f = |n: f64| {
        let k = math::rem_euclid(n + h / 30.0, 12.0);
        let a = s * math::min(l, 1.0 - l);
        l - a * math::max(-1.0, math::min(math::min(k - 3.0, 9.0 - k), 1.0))
    };
    (f(0.0), f(8.0), f(4.0))
}

/// `transform` の値が none か（CSS の `none`。属性（`attr`）は空の値と `none`）。グラデーションの href の鎖が変形を受け継ぐかを
/// 決める（Chrome と同じ。ADR-143 (5)・ADR-145）。
pub(crate) fn transform_none(s: &[u8], range: Span, attr: bool, budget: &Budget<'_>) -> Result<bool, Error> {
    let mut v = Values::new(s, range, budget_ref(budget));
    if v.at_end()? {
        return Ok(true);
    }
    let t = v.next()?;
    // 属性（SVG の書き方）はエスケープを書けない。CSS はエスケープを解いて大小を問わない（`n\6f ne` も none。Chrome と同じ）
    let none = t.kind == Kind::Ident
        && if attr {
            !t.escaped && t.inner.of(s) == b"none"
        } else {
            crate::css::lex::ident_is(s, t.inner, t.escaped, b"none")
        };
    Ok(none && v.at_end()?)
}

/// `transform` 属性（SVG 1.1 の書き方。CSS Transforms 1 §7.2）を行列にする。関数は `matrix`・`translate`・`scale`・
/// `rotate`・`skewX`・`skewY`（名前は大文字小文字を区別する）、引数は単位のない数で `,` は省いてよく、名前と `(` の間に
/// 空白を書ける。CSS の注釈（`/` を含むもの）は書けない。空の値と `none` は単位の行列。読めなければ None。
pub(crate) fn transform_attr(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<Transform>, Error> {
    transform_attr_as(s, range, None, budget)
}

/// [`transform_attr`]。関数を 1 つずつ `chain` に積む（数は Chrome の f32 の積み方で読む。M4 の単位 E2d）。
pub(crate) fn transform_attr_chain(
    s: &[u8],
    range: Span,
    chain: &mut Chain,
    budget: &Budget<'_>,
) -> Result<Option<Transform>, Error> {
    transform_attr_as(s, range, Some(chain), budget)
}

fn transform_attr_as(
    s: &[u8],
    range: Span,
    mut chain: Option<&mut Chain>,
    budget: &Budget<'_>,
) -> Result<Option<Transform>, Error> {
    let budget = budget_ref(budget);
    // `/` は SVG の書き方にない（CSS の字句は注釈を黙って飛ばすので、先にバイトで見る）
    if has_byte(s, range, b'/', budget)? {
        return Ok(None);
    }
    let mut v = Values::new(s, range, budget);
    let mut m = Transform::IDENTITY;
    let t = v.peek()?;
    if t.kind == Kind::Ident && !t.escaped && t.inner.of(s) == b"none" {
        v.next()?;
        return Ok(if v.at_end()? { Some(m) } else { None });
    }
    let mut first = true;
    loop {
        budget.spend(cost::OP_STEP)?;
        if v.at_end()? {
            return Ok(Some(m));
        }
        if !first && v.eat(Kind::Comma)? && v.at_end()? {
            // 終わりの `,`
            return Ok(None);
        }
        let f = v.next()?;
        let name = match f.kind {
            Kind::Function if !f.escaped => f.inner.of(s),
            // 名前と `(` の間の空白
            Kind::Ident if !f.escaped && v.eat(Kind::LParen)? => f.inner.of(s),
            _ => return Ok(None),
        };
        let (min, max): (usize, usize) = match name {
            b"matrix" => (6, 6),
            b"translate" | b"scale" => (1, 2),
            b"rotate" => (1, 3),
            b"skewX" | b"skewY" => (1, 1),
            _ => return Ok(None),
        };
        let mut a = [0.0f64; 6];
        let mut a32 = [0.0f64; 6];
        let mut n = 0usize;
        loop {
            if v.eat(Kind::RParen)? {
                break;
            }
            if n >= max || (n > 0 && v.eat(Kind::Comma)? && v.peek()?.kind == Kind::RParen) {
                return Ok(None);
            }
            let t = v.peek()?;
            let Some(x) = v.number()? else { return Ok(None) };
            if let Some(slot) = a.get_mut(n) {
                *slot = x;
            }
            if chain.is_some()
                && let Some(slot) = a32.get_mut(n)
            {
                // SVG の数の文法で読めない書き方（CSS の字句だけが受ける `1.` など）と f32 の外は f64 の値を丸める
                *slot = svgnum::number_f32(s, t.span, budget)?.unwrap_or(f64::from(x as f32));
            }
            n = n.saturating_add(1);
        }
        if n < min || (name == b"rotate" && n == 2) {
            return Ok(None);
        }
        let [a0, a1, a2, a3, a4, a5] = a;
        let t = match name {
            b"matrix" => Transform { a: a0, b: a1, c: a2, d: a3, e: a4, f: a5 },
            b"translate" => Transform { e: a0, f: if n > 1 { a1 } else { 0.0 }, ..Transform::IDENTITY },
            b"scale" => Transform { a: a0, d: if n > 1 { a1 } else { a0 }, ..Transform::IDENTITY },
            // 属性の角度は Chrome と同じに f32 で読む（rotate(180.000001) は rotate(180) と同じ絵。C7 の 7 回目のレビュー）
            b"rotate" => rotate(f64::from(a0 as f32), if n == 3 { Some((a1, a2)) } else { None }),
            b"skewX" => Transform { c: math::tan(a0 * math::DEG_TO_RAD), ..Transform::IDENTITY },
            _ => Transform { b: math::tan(a0 * math::DEG_TO_RAD), ..Transform::IDENTITY },
        };
        if let Some(c) = chain.as_deref_mut() {
            let [a0, a1, a2, a3, a4, a5] = a32;
            match name {
                b"matrix" => c.matrix(&Transform { a: a0, b: a1, c: a2, d: a3, e: a4, f: a5 }),
                b"translate" => c.translate(a0, if n > 1 { a1 } else { 0.0 }, 0.0),
                b"scale" => c.scale(a0, if n > 1 { a1 } else { a0 }, 1.0),
                b"rotate" if n == 3 => {
                    c.translate(a1, a2, 0.0);
                    turn_chain(c, [0.0, 0.0, 1.0], a0);
                    c.translate(-a1, -a2, 0.0);
                }
                b"rotate" => turn_chain(c, [0.0, 0.0, 1.0], a0),
                _ => c.turn(&t),
            }
        }
        m = m.then(&t);
        if !m.finite() {
            return Ok(None);
        }
        first = false;
    }
}

/// `deg` 度の sin と cos（先に 360 で割った余りをとり、90 の倍数はちょうどの 0・±1。Chrome と同じ：`rotate(180)` は
/// `matrix(-1 0 0 -1 0 0)` と全画素が同じ絵。C7 の 6 回目・7 回目のレビュー）。
fn sin_cos_deg(deg: f64) -> (f64, f64) {
    if !deg.is_finite() {
        let rad = deg * math::DEG_TO_RAD;
        return (math::sin(rad), math::cos(rad));
    }
    let r = deg % 360.0;
    if r % 90.0 == 0.0 {
        let q = ((r / 90.0) as i64).checked_rem_euclid(4).unwrap_or(0);
        return match q {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        };
    }
    let rad = r * math::DEG_TO_RAD;
    (math::sin(rad), math::cos(rad))
}

/// 照明の中身の箱を積む並びに、軸 (x, y, z) のまわりの `deg` 度の回転を足す。sin と cos は、角度を近い方の 90 度の倍数に折り返して
/// から求める（Chrome 159 の箱の辺から：60 度の cos も 240 度の cos も sin 30° = .49999999999999994 の大きさ。描く変形の
/// [`sin_cos_deg`] とは最後の 1 ビットが違うことがあり、箱の辺が画素の境に載る形で縁が変わる。M4 の単位 E2d）。
pub(crate) fn turn_chain(chain: &mut Chain, axis: [f64; 3], deg: f64) {
    let r = deg % 360.0;
    if r == 0.0 || axis == [0.0; 3] {
        return chain.still();
    }
    let q = (r / 90.0 + 0.5).floor();
    let near = r - q * 90.0;
    let rad = near * math::DEG_TO_RAD;
    let (mut s, c) = (math::sin(rad), math::cos(rad));
    // 45 度の奇数倍は、sin と cos の大きさを同じにする（対角線の上の角が、ちょうど 0 の辺に載る）
    if near.abs() == 45.0 {
        s = if near < 0.0 { -c } else { c };
    }
    let (sn, cs) = match (q as i64).checked_rem_euclid(4).unwrap_or(0) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    };
    let [x, y, z] = axis;
    chain.solid(&Matrix4::spun(x, y, z, sn, cs));
}

/// `deg` 度の回転（`center` があればその点のまわり）。
fn rotate(deg: f64, center: Option<(f64, f64)>) -> Transform {
    let (sn, cs) = sin_cos_deg(deg);
    let r = Transform { a: cs, b: sn, c: -sn, d: cs, e: 0.0, f: 0.0 };
    match center {
        Some((cx, cy)) => {
            let to = Transform { e: cx, f: cy, ..Transform::IDENTITY };
            let back = Transform { e: -cx, f: -cy, ..Transform::IDENTITY };
            to.then(&r).then(&back)
        }
        None => r,
    }
}

/// `range` の中に `b` があるか（読むバイトを塊ずつ払う）。
pub(crate) fn has_byte(s: &[u8], range: Span, b: u8, budget: &Budget<'_>) -> Result<bool, Error> {
    let bytes = range.of(s);
    let mut meter = crate::xml::lex::ScanMeter::new(0, bytes.len());
    for (i, &c) in bytes.iter().enumerate() {
        meter.pay(budget, i)?;
        if c == b {
            return Ok(true);
        }
    }
    Ok(false)
}

/// CSS の `transform` プロパティの形が正しいか（CSS Transforms 1・2 の 2 次元と 3 次元の関数。長さはどの単位も受け、行列に
/// するのは [`transform_css`] で文脈を使って行う。`viewport` が偽なら vw などの単位は壊れた値）。
pub(crate) fn transform_css_valid(s: &[u8], range: Span, viewport: bool, budget: &Budget<'_>) -> Result<bool, Error> {
    Ok(transform_css(s, range, viewport, &|_, _| Some(0.0), budget)?.is_some())
}

/// CSS の変形（[`transform_css`] と個別の変形の結果）：行列と、3 次元の関数を含むか（含まなければ `m` は 2 次元の行列を
/// そのまま埋めたもの）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CssTransform {
    pub(crate) m: Matrix4,
    pub(crate) is_3d: bool,
}

impl CssTransform {
    pub(crate) const IDENTITY: CssTransform = CssTransform { m: Matrix4::IDENTITY, is_3d: false };
}

/// [`transform_css`] の答え。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CssRead {
    pub(crate) t: CssTransform,
    /// 長さがすべて解けたか（解けない長さは 0 にしてある）
    pub(crate) resolved: bool,
    /// 割合があったか
    pub(crate) pct: bool,
    /// 長さと割合に分けられない式（[`Extent::Whole`]）があったか：行列は、ほかの基準では使えない
    pub(crate) whole: bool,
}

/// 変形の値を読む口。数学の関数の中の長さは `solve` で px にし、解けない長さは 0 にして `failed` に印を付ける。
fn unit_solver<'f>(
    solve: &'f dyn Fn(Length, bool) -> Option<f64>,
    viewport: bool,
    failed: &'f Cell<bool>,
) -> impl Fn(f64, Unit) -> Option<f64> + 'f {
    move |v, unit| {
        if unit.viewport() && !viewport {
            return None;
        }
        let x = solve(Length::new(v, unit), true);
        if x.is_none() {
            failed.set(true);
        }
        Some(x.unwrap_or(0.0))
    }
}

/// 関数の引数の種類。
#[derive(Clone, Copy, PartialEq)]
enum Arg {
    /// 長さか割合
    Lp,
    /// 長さ（割合は書けない。z）
    Len,
    Ang,
    /// 数か割合（scale）
    NumPct,
    Num,
    /// `none` か負でない長さ（perspective）
    LenOrNone,
}

const NUM6: [Arg; 6] = [Arg::Num; 6];
const NUM16: [Arg; 16] = [Arg::Num; 16];

/// CSS の `transform` プロパティを行列にする。長さと割合は `resolve`（長さ, 横の向きか）でユーザー単位に解く（割合は参照の
/// 箱の幅か高さに対して。数学の関数の中の割合の基準にも使う）。形が壊れていれば None、形は正しいが解けない長さがあれば
/// [`CssRead::resolved`] が偽（行列は解けない長さを 0 にしたもの）。行列が有限かは呼び手が見る（形の正しさに入れない）。3 次元の関数（`matrix3d`・`translate3d`・`translateZ`・
/// `scale3d`・`scaleZ`・`rotate3d`・`rotateX`・`rotateY`・`perspective`）は 4 × 4 で掛け、呼び手が原点の移動まで含めてから
/// 2 次元の 6 項を取る（Chrome と同じ。ADR-113 (1)・ADR-114 (8)）。2 次元の関数だけなら、2 次元の行列で掛けたものを埋める
/// （M2 の値を変えない）。
pub(crate) fn transform_css(
    s: &[u8],
    range: Span,
    viewport: bool,
    resolve: &dyn Fn(Length, bool) -> Option<f64>,
    budget: &Budget<'_>,
) -> Result<Option<CssRead>, Error> {
    transform_css_as(s, range, viewport, resolve, None, budget)
}

/// [`transform_css`]。`chain` があれば、関数を 1 つずつ積む（移動と拡大の数は最も近い f32、ほかは f64。M4 の単位 E2d）。
pub(crate) fn transform_css_as(
    s: &[u8],
    range: Span,
    viewport: bool,
    resolve: &dyn Fn(Length, bool) -> Option<f64>,
    mut chain: Option<&mut Chain>,
    budget: &Budget<'_>,
) -> Result<Option<CssRead>, Error> {
    let failed = Cell::new(false);
    let px = unit_solver(resolve, viewport, &failed);
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(MathAt { px: &px, basis: None, numbers: false });
    if v.eat_ident(b"none")? {
        let none = CssRead { t: CssTransform::IDENTITY, resolved: true, pct: false, whole: false };
        return Ok(v.at_end()?.then_some(none));
    }
    if v.at_end()? {
        return Ok(None);
    }
    let mut m2 = Transform::IDENTITY;
    let mut m4 = Matrix4::IDENTITY;
    let mut is_3d = false;
    let (mut resolved, mut pct, mut whole) = (true, false, false);
    while !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        let f = v.next()?;
        if f.kind != Kind::Function {
            return Ok(None);
        }
        let is = |w: &[u8]| ident_is(s, f.inner, f.escaped, w);
        // 関数の番号：0 matrix、1 translate、2 translateX、3 translateY、4 scale、5 scaleX、6 scaleY、7 rotate、
        // 8 skewX、9 skewY、10 skew、11 matrix3d、12 translateZ、13 translate3d、14 scaleZ、15 scale3d、16 rotateX、
        // 17 rotateY、18 rotate3d、19 perspective
        let (func, kinds, min): (u8, &[Arg], usize) = if is(b"matrix") {
            (0, &NUM6, 6)
        } else if is(b"translate") {
            (1, &[Arg::Lp, Arg::Lp], 1)
        } else if is(b"translatex") {
            (2, &[Arg::Lp], 1)
        } else if is(b"translatey") {
            (3, &[Arg::Lp], 1)
        } else if is(b"scale") {
            (4, &[Arg::NumPct, Arg::NumPct], 1)
        } else if is(b"scalex") {
            (5, &[Arg::NumPct], 1)
        } else if is(b"scaley") {
            (6, &[Arg::NumPct], 1)
        } else if is(b"rotate") || is(b"rotatez") {
            (7, &[Arg::Ang], 1)
        } else if is(b"skewx") {
            (8, &[Arg::Ang], 1)
        } else if is(b"skewy") {
            (9, &[Arg::Ang], 1)
        } else if is(b"skew") {
            (10, &[Arg::Ang, Arg::Ang], 1)
        } else if is(b"matrix3d") {
            (11, &NUM16, 16)
        } else if is(b"translatez") {
            (12, &[Arg::Len], 1)
        } else if is(b"translate3d") {
            (13, &[Arg::Lp, Arg::Lp, Arg::Len], 3)
        } else if is(b"scalez") {
            (14, &[Arg::NumPct], 1)
        } else if is(b"scale3d") {
            (15, &[Arg::NumPct, Arg::NumPct, Arg::NumPct], 3)
        } else if is(b"rotatex") {
            (16, &[Arg::Ang], 1)
        } else if is(b"rotatey") {
            (17, &[Arg::Ang], 1)
        } else if is(b"rotate3d") {
            (18, &[Arg::Num, Arg::Num, Arg::Num, Arg::Ang], 4)
        } else if is(b"perspective") {
            (19, &[Arg::LenOrNone], 1)
        } else {
            return Ok(None);
        };
        let mut a = [0.0f64; 16];
        let mut n = 0usize;
        // perspective(none)
        let mut none = false;
        loop {
            // 値の終わりで閉じない関数は閉じたものとする（CSS Syntax。Chrome と同じ）
            if v.eat(Kind::RParen)? || v.at_end()? {
                break;
            }
            let Some(&kind) = kinds.get(n) else { return Ok(None) };
            if n > 0 && !v.eat(Kind::Comma)? {
                return Ok(None);
            }
            let x = match kind {
                Arg::Num => v.number()?,
                Arg::Ang => v.angle(false)?,
                Arg::NumPct => v.ratio()?,
                Arg::LenOrNone if v.eat_ident(b"none")? => {
                    none = true;
                    Some(0.0)
                }
                Arg::Lp | Arg::Len | Arg::LenOrNone => {
                    // translate の 2 つめと translateY は縦の向き
                    let horizontal = !(func == 3 || ((func == 1 || func == 13) && n == 1));
                    if v.next_is_math()? {
                        // z と perspective は割合を書けない（基準がなければ、割合の混ざった式は読めない）
                        let hundred = Length::new(100.0, Unit::Percent);
                        v.percents_of(if kind == Arg::Lp { resolve(hundred, horizontal) } else { None });
                    }
                    let got = match v.len_or_sum(false)? {
                        Some(Extent::One(l)) if !viewport && l.unit.viewport() => None,
                        Some(Extent::One(l)) if kind == Arg::LenOrNone => v.not_negative(l).map(Extent::One),
                        x => x,
                    };
                    let x = match got {
                        None => return Ok(None),
                        Some(Extent::One(l)) if kind != Arg::Lp && l.unit == Unit::Percent => return Ok(None),
                        Some(Extent::Sum(..) | Extent::Whole(_)) if kind != Arg::Lp => return Ok(None),
                        Some(Extent::One(l)) => {
                            pct |= l.unit == Unit::Percent;
                            resolve(l, horizontal)
                        }
                        Some(Extent::Sum(px, p)) => {
                            pct = true;
                            resolve(Length::new(p, Unit::Percent), horizontal).map(|x| px + x)
                        }
                        Some(Extent::Whole(x)) => {
                            (pct, whole) = (true, true);
                            x
                        }
                    };
                    resolved &= x.is_some();
                    Some(x.unwrap_or(0.0))
                }
            };
            let Some(x) = x else { return Ok(None) };
            if let Some(slot) = a.get_mut(n) {
                *slot = x;
            }
            n = n.saturating_add(1);
        }
        if n < min {
            return Ok(None);
        }
        let tan = |deg: f64| math::tan(deg * math::DEG_TO_RAD);
        let at = |k: usize| a.get(k).copied().unwrap_or(0.0);
        let (a0, a1, a2, a3) = (at(0), at(1), at(2), at(3));
        let t2 = match func {
            0 => Some(Transform { a: a0, b: a1, c: a2, d: a3, e: at(4), f: at(5) }),
            1 => Some(Transform { e: a0, f: if n > 1 { a1 } else { 0.0 }, ..Transform::IDENTITY }),
            2 => Some(Transform { e: a0, ..Transform::IDENTITY }),
            3 => Some(Transform { f: a0, ..Transform::IDENTITY }),
            4 => Some(Transform { a: a0, d: if n > 1 { a1 } else { a0 }, ..Transform::IDENTITY }),
            5 => Some(Transform { a: a0, ..Transform::IDENTITY }),
            6 => Some(Transform { d: a0, ..Transform::IDENTITY }),
            7 => Some(rotate(a0, None)),
            8 => Some(Transform { c: tan(a0), ..Transform::IDENTITY }),
            9 => Some(Transform { b: tan(a0), ..Transform::IDENTITY }),
            10 => Some(Transform { c: tan(a0), b: if n > 1 { tan(a1) } else { 0.0 }, ..Transform::IDENTITY }),
            _ => None,
        };
        let t4 = match (t2, func) {
            (Some(t), _) => Matrix4::from_2d(&t),
            // matrix3d の 16 の数は列の順
            (None, 11) => Matrix4 {
                m: core::array::from_fn(|r| core::array::from_fn(|c| at(c.saturating_mul(4).saturating_add(r)))),
            },
            (None, 12) => Matrix4::translate(0.0, 0.0, a0),
            (None, 13) => Matrix4::translate(a0, a1, a2),
            (None, 14) => Matrix4::scale(1.0, 1.0, a0),
            (None, 15) => Matrix4::scale(a0, a1, a2),
            (None, 16) => Matrix4::rotate(1.0, 0.0, 0.0, a0),
            (None, 17) => Matrix4::rotate(0.0, 1.0, 0.0, a0),
            (None, 18) => Matrix4::rotate(a0, a1, a2, a3),
            (None, _) if none => Matrix4::IDENTITY,
            (None, _) => Matrix4::perspective(a0),
        };
        if let Some(c) = chain.as_deref_mut() {
            let r = |v: f64| f64::from(v as f32);
            if (11..=18).contains(&func) {
                c.raise();
            }
            match (func, &t2) {
                (1..=3, Some(t)) => c.translate(r(t.e), r(t.f), 0.0),
                (4..=6, Some(t)) => c.scale(r(t.a), r(t.d), 1.0),
                (0, Some(t)) => c.matrix(t),
                (7, _) => turn_chain(c, [0.0, 0.0, 1.0], a0),
                (_, Some(t)) => c.turn(t),
                (12, _) => c.translate(0.0, 0.0, r(a0)),
                (13, _) => c.translate(r(a0), r(a1), r(a2)),
                (14, _) => c.scale(1.0, 1.0, r(a0)),
                (15, _) => c.scale(r(a0), r(a1), r(a2)),
                (16, _) => turn_chain(c, [1.0, 0.0, 0.0], a0),
                (17, _) => turn_chain(c, [0.0, 1.0, 0.0], a0),
                (18, _) => turn_chain(c, [a0, a1, a2], a3),
                (19, _) if none => c.still(),
                _ => c.solid(&t4),
            }
        }
        if let Some(t) = t2 {
            m2 = m2.then(&t);
        } else {
            is_3d = true;
        }
        m4 = m4.then(&t4);
    }
    let m = if is_3d { m4 } else { Matrix4::from_2d(&m2) };
    Ok(Some(CssRead { t: CssTransform { m, is_3d }, resolved: resolved && !failed.get(), pct, whole }))
}

/// `translate` プロパティの読んだ値。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shift {
    /// 平行移動の 3 成分（割合の分は入れない）と、横と縦の割合
    pub(crate) by: [f64; 3],
    pub(crate) pct: [f64; 2],
    /// 長さがすべて解けたか（解けない長さは 0 にしてある）
    pub(crate) resolved: bool,
    /// 長さと割合に分けられない式（[`Extent::Whole`]）があったか：`by` は、ほかの基準では使えない
    pub(crate) whole: bool,
}

/// CSS の `translate` プロパティ（`none` か 長さか割合 [長さか割合 長さ?]?。CSS Transforms 2）。`resolve` は
/// [`transform_css`] と同じ。形が壊れていれば None、`none` は `Some(None)`。
pub(crate) fn translate_prop(
    s: &[u8],
    range: Span,
    viewport: bool,
    resolve: &dyn Fn(Length, bool) -> Option<f64>,
    budget: &Budget<'_>,
) -> Result<Option<Option<Shift>>, Error> {
    let failed = Cell::new(false);
    let px = unit_solver(resolve, viewport, &failed);
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(MathAt { px: &px, basis: None, numbers: false });
    if v.eat_ident(b"none")? {
        return Ok(v.at_end()?.then_some(None));
    }
    let mut out = Shift { by: [0.0; 3], pct: [0.0; 2], resolved: true, whole: false };
    let mut n = 0usize;
    while !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        if n >= 3 {
            return Ok(None);
        }
        if v.next_is_math()? {
            v.percents_of(if n < 2 { resolve(Length::new(100.0, Unit::Percent), n != 1) } else { None });
        }
        let (x, p) = match v.len_or_sum(false)? {
            Some(Extent::One(l)) if !viewport && l.unit.viewport() => return Ok(None),
            // z は割合を書けない
            Some(Extent::One(l)) if n == 2 && l.unit == Unit::Percent => return Ok(None),
            Some(Extent::Sum(..) | Extent::Whole(_)) if n == 2 => return Ok(None),
            Some(Extent::One(l)) if l.unit == Unit::Percent => (Some(0.0), l.value),
            Some(Extent::One(l)) => (resolve(l, n != 1), 0.0),
            Some(Extent::Sum(px, p)) => (Some(px), p),
            Some(Extent::Whole(x)) => {
                out.whole = true;
                (x, 0.0)
            }
            None => return Ok(None),
        };
        out.resolved &= x.is_some();
        if let Some(slot) = out.by.get_mut(n) {
            *slot = x.unwrap_or(0.0);
        }
        if let Some(slot) = out.pct.get_mut(n) {
            *slot = p;
        }
        n = n.saturating_add(1);
    }
    if n == 0 {
        return Ok(None);
    }
    out.resolved &= !failed.get();
    Ok(Some(Some(out)))
}

/// CSS の `rotate` プロパティ（`none` か 角度、か [`x` | `y` | `z` | 数 3 つ] と 角度（順はどちらでも）。CSS Transforms 2）。
/// 値は [軸 x, 軸 y, 軸 z, 度]（角度だけなら軸は z）。`none` は `Some(None)`。
pub(crate) fn rotate_prop(
    s: &[u8],
    range: Span,
    math_at: MathAt<'_>,
    budget: &Budget<'_>,
) -> Result<Option<Option<[f64; 4]>>, Error> {
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(math_at);
    if v.eat_ident(b"none")? {
        return Ok(v.at_end()?.then_some(None));
    }
    let mut angle: Option<f64> = None;
    let mut axis: Option<(f64, f64, f64)> = None;
    while !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        if angle.is_none()
            && let Some(a) = v.angle_dim()?
        {
            angle = Some(a);
            continue;
        }
        if axis.is_some() {
            return Ok(None);
        }
        axis = Some(if v.eat_ident(b"x")? {
            (1.0, 0.0, 0.0)
        } else if v.eat_ident(b"y")? {
            (0.0, 1.0, 0.0)
        } else if v.eat_ident(b"z")? {
            (0.0, 0.0, 1.0)
        } else {
            let (Some(x), Some(y), Some(z)) = (v.number()?, v.number()?, v.number()?) else { return Ok(None) };
            (x, y, z)
        });
    }
    let Some(a) = angle else { return Ok(None) };
    let (x, y, z) = axis.unwrap_or((0.0, 0.0, 1.0));
    Ok(Some(Some([x, y, z, a])))
}

/// CSS の `scale` プロパティ（`none` か 数か割合を 1〜3 つ。CSS Transforms 2）。値は [x, y, z]（1 つなら y は x、z は 1）。
pub(crate) fn scale_prop(
    s: &[u8],
    range: Span,
    math_at: MathAt<'_>,
    budget: &Budget<'_>,
) -> Result<Option<Option<[f64; 3]>>, Error> {
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(math_at);
    if v.eat_ident(b"none")? {
        return Ok(v.at_end()?.then_some(None));
    }
    let mut xs = [1.0f64; 3];
    let mut n = 0usize;
    while !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        if n >= 3 {
            return Ok(None);
        }
        let Some(x) = v.ratio()? else { return Ok(None) };
        if let Some(slot) = xs.get_mut(n) {
            *slot = x;
        }
        n = n.saturating_add(1);
    }
    if n == 0 {
        return Ok(None);
    }
    let [x, y0, z] = xs;
    Ok(Some(Some([x, if n == 1 { x } else { y0 }, z])))
}

/// `translate` の値の行列。
pub(crate) fn translate_matrix(t: [f64; 3]) -> CssTransform {
    let [x, y, z] = t;
    if z == 0.0 {
        CssTransform { m: Matrix4::from_2d(&Transform { e: x, f: y, ..Transform::IDENTITY }), is_3d: false }
    } else {
        CssTransform { m: Matrix4::translate(x, y, z), is_3d: true }
    }
}

/// `rotate` の値の行列（軸が z なら 2 次元の回転。M2 の `rotate()` と同じ式）。
pub(crate) fn rotate_matrix(r: [f64; 4]) -> CssTransform {
    let [x, y, z, a] = r;
    if x == 0.0 && y == 0.0 && z > 0.0 {
        CssTransform { m: Matrix4::from_2d(&rotate(a, None)), is_3d: false }
    } else {
        CssTransform { m: Matrix4::rotate(x, y, z, a), is_3d: true }
    }
}

/// `scale` の値の行列。
pub(crate) fn scale_matrix(sv: [f64; 3]) -> CssTransform {
    let [x, y, z] = sv;
    if z == 1.0 {
        CssTransform { m: Matrix4::from_2d(&Transform { a: x, d: y, ..Transform::IDENTITY }), is_3d: false }
    } else {
        CssTransform { m: Matrix4::scale(x, y, z), is_3d: true }
    }
}

/// 表示の領域の `w` × `h` に `viewBox` を合わせる変形（SVG 2 §8.2 の「表示の領域の同じ変形」。表示の領域の原点は 0, 0。
/// 呼び手が x・y の平行移動を前に掛ける）。viewBox の幅か高さが 0 なら None（描かない）。
pub(crate) fn view_box_transform(vb: &ViewBox, aspect: Aspect, w: f64, h: f64) -> Option<Transform> {
    if vb.w <= 0.0 || vb.h <= 0.0 {
        return None;
    }
    let (mut sx, mut sy) = (w / vb.w, h / vb.h);
    if aspect.align != Align::None {
        let k = if aspect.slice { math::max(sx, sy) } else { math::min(sx, sy) };
        sx = k;
        sy = k;
    }
    let mut tx = -vb.x * sx;
    let mut ty = -vb.y * sy;
    let (xpart, ypart) = match aspect.align {
        Align::None | Align::XMinYMin => (0u8, 0u8),
        Align::XMidYMin => (1, 0),
        Align::XMaxYMin => (2, 0),
        Align::XMinYMid => (0, 1),
        Align::XMidYMid => (1, 1),
        Align::XMaxYMid => (2, 1),
        Align::XMinYMax => (0, 2),
        Align::XMidYMax => (1, 2),
        Align::XMaxYMax => (2, 2),
    };
    let room_x = w - vb.w * sx;
    let room_y = h - vb.h * sy;
    match xpart {
        1 => tx += room_x / 2.0,
        2 => tx += room_x,
        _ => {}
    }
    match ypart {
        1 => ty += room_y / 2.0,
        2 => ty += room_y,
        _ => {}
    }
    let t = Transform { a: sx, b: 0.0, c: 0.0, d: sy, e: tx, f: ty };
    t.finite().then_some(t)
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// `viewBox`（4 つの数。幅と高さは負でない。0 は呼び手が扱う）。
pub(crate) fn view_box(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<ViewBox>, Error> {
    // SVG の数の並び（CSS の注釈は書けない）
    if has_byte(s, range, b'/', budget)? {
        return Ok(None);
    }
    let mut v = Values::new(s, range, budget_ref(budget));
    let mut xs = [0.0f64; 4];
    let mut k = 0usize;
    let n = v.number_list(&mut |x| {
        if let Some(slot) = xs.get_mut(k) {
            *slot = x;
        }
        k = k.saturating_add(1);
        Ok(())
    })?;
    if n != Some(4) {
        return Ok(None);
    }
    let [x, y, w, h] = xs;
    Ok((w >= 0.0 && h >= 0.0).then_some(ViewBox { x, y, w, h }))
}

/// `preserveAspectRatio`（言葉は大文字小文字を区別する。SVG 2 で除かれた `defer` は書けない。Chrome と同じ）。
pub(crate) fn aspect(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<Aspect>, Error> {
    if has_byte(s, range, b'/', budget)? {
        return Ok(None);
    }
    let mut v = Values::new(s, range, budget_ref(budget));
    let t = v.next()?;
    if t.kind != Kind::Ident || t.escaped {
        return Ok(None);
    }
    let align = match t.inner.of(s) {
        b"none" => Align::None,
        b"xMinYMin" => Align::XMinYMin,
        b"xMidYMin" => Align::XMidYMin,
        b"xMaxYMin" => Align::XMaxYMin,
        b"xMinYMid" => Align::XMinYMid,
        b"xMidYMid" => Align::XMidYMid,
        b"xMaxYMid" => Align::XMaxYMid,
        b"xMinYMax" => Align::XMinYMax,
        b"xMidYMax" => Align::XMidYMax,
        b"xMaxYMax" => Align::XMaxYMax,
        _ => return Ok(None),
    };
    let n = v.next()?;
    let slice = match n.kind {
        Kind::Eof => return Ok(Some(Aspect { align, slice: false })),
        Kind::Ident if !n.escaped && n.inner.of(s) == b"meet" => false,
        Kind::Ident if !n.escaped && n.inner.of(s) == b"slice" => true,
        _ => return Ok(None),
    };
    Ok(v.at_end()?.then_some(Aspect { align, slice }))
}

#[cfg(test)]
mod tests;
