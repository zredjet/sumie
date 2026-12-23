//! 組版の入力：`text` 要素 1 つ分の字の並びと、字ごとの値。木も計算した値（`style`）も知らない抽象の並びで、T が S の値を写して作る。
//!
//! - 並びは `text` 要素の全体を 1 度に渡す。約物の詰めと続けて組む範囲は、`tspan` の境をまたぐ（Chrome と同じ）
//! - 値の組（[`TextStyle`]）は平らな表に置き、字は番号で指す。長さの決まらない値（書体の名前・言語の札・軸・feature）は、共有の
//!   置き場（[`TextInput`] の並び）の範囲で持つ（借りた並びは `mem` の入れ物に入らない）
//! - 組版を分けるかは、値の組の番号でなく中身で決める（[`TextInput::alike`]）。色だけが違う `tspan` のように、組版に効く値が同じなら、
//!   番号が違っても続けて組む。だから T は、要素ごとに値の組を作ってよい
//! - 数はすべて有限（S が確かめる）

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::sfnt::Tag;
use crate::font::spec::{AxisValue, Families, FontSpec, Slope, cjk_lang};
use crate::mem::Plain;

/// 並びの中の範囲（始まりと、終わりの次）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct TextRange {
    pub(crate) from: u32,
    pub(crate) to: u32,
}

impl Plain for TextRange {}

impl TextRange {
    /// 並びから、この範囲を切り出す（外れていれば空）。
    pub(crate) fn of<T>(self, all: &[T]) -> &[T] {
        let (Ok(from), Ok(to)) = (usize::try_from(self.from), usize::try_from(self.to)) else { return &[] };
        all.get(from..to).unwrap_or(&[])
    }
}

/// 字 1 つ。空白のまとめと改行の扱いは済んでいる（S）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) struct TextChar {
    pub(crate) c: char,
    /// 値の組の番号（[`TextInput::styles`]）
    pub(crate) style: u32,
    /// この字の前で、いつも切るか：`x` か `y` を書いた字と頭の字、画面への倍率が 1 でないときの文字の節の頭など（立てる所は L が決める。
    /// 結合の記号に書いた `x`・`y` は数えない）。ここで区切り、まとまりも切り、合字をほどき、約物を詰めない。`dx`・`dy`・`rotate` は数えない
    pub(crate) placed: bool,
    /// 倍率が 1 でない文字の節の頭の字か（L が立てる）。ここで組みを切る（カーニングと合字は続かない）が、[`TextChar::placed`] と違って、
    /// 約物は境をまたいで詰める
    pub(crate) apart: bool,
    pub(crate) pad: [u8; 2],
}

impl Plain for TextChar {}

/// `font-style` の種類（角度は [`TextStyle::angle`]）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) enum Posture {
    Normal,
    Italic,
    Oblique,
}

impl Plain for Posture {}

/// `font-kerning`。`auto` と `normal` は別の値（境で区切りが切れる。Chrome と同じ）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) enum Kerning {
    Auto,
    Normal,
    None,
}

impl Plain for Kerning {}

/// `font-variant-caps`。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) enum CapsVariant {
    Normal,
    SmallCaps,
    AllSmallCaps,
    PetiteCaps,
    AllPetiteCaps,
    Unicase,
    TitlingCaps,
}

impl Plain for CapsVariant {}

/// `text-rendering`。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) enum TextRendering {
    Auto,
    OptimizeSpeed,
    OptimizeLegibility,
    GeometricPrecision,
}

impl Plain for TextRendering {}

/// `text-spacing-trim`（`space-first` は S が `Normal` にする）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) enum SpacingTrim {
    Normal,
    SpaceAll,
    TrimStart,
}

impl Plain for SpacingTrim {}

/// `font-size-adjust` の、合わせる寸法。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) enum AdjustMetric {
    /// `none`
    None,
    ExHeight,
    CapHeight,
    ChWidth,
    IcWidth,
    IcHeight,
}

impl Plain for AdjustMetric {}

/// `font-feature-settings` の 1 組。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) struct FeatureValue {
    pub(crate) tag: Tag,
    pub(crate) value: u32,
}

impl Plain for FeatureValue {}

/// `font-variant-ligatures`・`-numeric`・`-east-asian`・`-position` の値（[`TextStyle::variants`] のビット。0 は全部 `normal`）。
#[allow(dead_code, reason = "T が立て、H が feature に写す")]
pub(crate) mod variants {
    pub(crate) const COMMON_LIGATURES: u32 = 1 << 0;
    pub(crate) const NO_COMMON_LIGATURES: u32 = 1 << 1;
    pub(crate) const DISCRETIONARY_LIGATURES: u32 = 1 << 2;
    pub(crate) const NO_DISCRETIONARY_LIGATURES: u32 = 1 << 3;
    pub(crate) const HISTORICAL_LIGATURES: u32 = 1 << 4;
    pub(crate) const NO_HISTORICAL_LIGATURES: u32 = 1 << 5;
    pub(crate) const CONTEXTUAL: u32 = 1 << 6;
    pub(crate) const NO_CONTEXTUAL: u32 = 1 << 7;
    pub(crate) const LINING_NUMS: u32 = 1 << 8;
    pub(crate) const OLDSTYLE_NUMS: u32 = 1 << 9;
    pub(crate) const PROPORTIONAL_NUMS: u32 = 1 << 10;
    pub(crate) const TABULAR_NUMS: u32 = 1 << 11;
    pub(crate) const DIAGONAL_FRACTIONS: u32 = 1 << 12;
    pub(crate) const STACKED_FRACTIONS: u32 = 1 << 13;
    pub(crate) const ORDINAL: u32 = 1 << 14;
    pub(crate) const SLASHED_ZERO: u32 = 1 << 15;
    pub(crate) const JIS78: u32 = 1 << 16;
    pub(crate) const JIS83: u32 = 1 << 17;
    pub(crate) const JIS90: u32 = 1 << 18;
    pub(crate) const JIS04: u32 = 1 << 19;
    pub(crate) const SIMPLIFIED: u32 = 1 << 20;
    pub(crate) const TRADITIONAL: u32 = 1 << 21;
    pub(crate) const FULL_WIDTH: u32 = 1 << 22;
    pub(crate) const PROPORTIONAL_WIDTH: u32 = 1 << 23;
    pub(crate) const RUBY: u32 = 1 << 24;
    pub(crate) const SUB: u32 = 1 << 25;
    pub(crate) const SUPER: u32 = 1 << 26;
}

/// 組版に効く値の組。色のような効かない値は持たない。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) struct TextStyle {
    /// 書体の名前（[`TextInput::names`] の範囲と、[`TextInput::name_ends`] の範囲。終わりの位置は `names` の範囲の始めから数える）
    pub(crate) names: TextRange,
    pub(crate) name_ends: TextRange,
    /// 言語の札（[`TextInput::langs`] の範囲。空は指定なし）
    pub(crate) lang: TextRange,
    /// `font-variation-settings`（[`TextInput::axes`] の範囲）
    pub(crate) axes: TextRange,
    /// `font-feature-settings`（[`TextInput::features`] の範囲。書いた順）
    pub(crate) features: TextRange,
    /// 太さ（1〜1000）
    pub(crate) weight: f64,
    /// 幅（%。100 がふつう）
    pub(crate) stretch: f64,
    /// `oblique` の角度（度。ほかは 0）
    pub(crate) angle: f64,
    /// 文字の大きさ（ユーザー単位）
    pub(crate) size: f64,
    /// 字の間・語の間（ユーザー単位）。組版が見るのは、字の間が 0 か（合字をやめるか）と、境で値が同じか。足すのは L
    pub(crate) letter_spacing: f64,
    pub(crate) word_spacing: f64,
    /// `font-size-adjust` の値（[`TextStyle::adjust_from_font`] なら 0）
    pub(crate) adjust: f64,
    /// [`variants`] のビット
    pub(crate) variants: u32,
    pub(crate) posture: Posture,
    pub(crate) kerning: Kerning,
    pub(crate) caps: CapsVariant,
    pub(crate) rendering: TextRendering,
    pub(crate) trim: SpacingTrim,
    pub(crate) adjust_metric: AdjustMetric,
    /// `font-size-adjust: from-font` か
    pub(crate) adjust_from_font: bool,
    /// `font-optical-sizing: auto` か
    pub(crate) optical: bool,
    /// `font-synthesis` で合成してよいもの（太字・斜体・小型の大文字）
    pub(crate) synth_weight: bool,
    pub(crate) synth_style: bool,
    pub(crate) synth_caps: bool,
    pub(crate) pad: u8,
}

impl Plain for TextStyle {}

/// `text` 要素 1 つ分の入力。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "T が作り、H が読む")]
pub(crate) struct TextInput<'a> {
    pub(crate) chars: &'a [TextChar],
    pub(crate) styles: &'a [TextStyle],
    /// 書体の名前（UTF-8）を続けたもの（総称は、T が呼び手の割り当ての名前に置き換える）
    pub(crate) names: &'a [u8],
    pub(crate) name_ends: &'a [u32],
    /// 言語の札を続けたもの
    pub(crate) langs: &'a [u8],
    pub(crate) axes: &'a [AxisValue],
    pub(crate) features: &'a [FeatureValue],
}

#[allow(dead_code, reason = "H が使う")]
impl<'a> TextInput<'a> {
    /// 値の組。
    pub(crate) fn style(&self, no: u32) -> Option<&'a TextStyle> {
        self.styles.get(usize::try_from(no).ok()?)
    }

    /// 書体の名前の並び。
    pub(crate) fn families(&self, style: &TextStyle) -> Families<'a> {
        Families { names: style.names.of(self.names), ends: style.name_ends.of(self.name_ends) }
    }

    /// 言語の札（空は指定なし）。
    pub(crate) fn lang(&self, style: &TextStyle) -> &'a [u8] {
        style.lang.of(self.langs)
    }

    /// `font-feature-settings` の並び。
    pub(crate) fn features(&self, style: &TextStyle) -> &'a [FeatureValue] {
        style.features.of(self.features)
    }

    /// 書体の指定。
    pub(crate) fn spec(&self, budget: &Budget<'_>, style: &TextStyle) -> Result<FontSpec<'a>, Error> {
        Ok(FontSpec {
            families: self.families(style),
            weight: style.weight,
            stretch: style.stretch,
            slope: match style.posture {
                Posture::Normal => Slope::Normal,
                Posture::Italic => Slope::Italic,
                Posture::Oblique => Slope::Oblique(style.angle),
            },
            size: style.size,
            optical: style.optical,
            variations: style.axes.of(self.axes),
            language: cjk_lang(budget, self.lang(style))?,
        })
    }

    /// 2 つの値の組の中身が同じか（境をまたいで続けて組むか）。どれか 1 つでも違えば、そこで区切る：`font-kerning` の `auto` と
    /// `normal`、`letter-spacing` の値、言語の札の違いでも切れる（Chrome 159 の実測。色・`opacity`・`dx`・`rotate` は組に入らない）。
    pub(crate) fn alike(&self, budget: &Budget<'_>, a: u32, b: u32) -> Result<bool, Error> {
        if a == b {
            return Ok(true);
        }
        budget.spend(cost::STYLE_ALIKE)?;
        let (Some(x), Some(y)) = (self.style(a), self.style(b)) else { return Ok(false) };
        let plain = |s: &TextStyle| {
            let numbers = [s.weight, s.stretch, s.angle, s.size, s.letter_spacing, s.word_spacing, s.adjust];
            let kinds = (s.variants, s.posture, s.kerning, s.caps, s.rendering, s.trim, s.adjust_metric);
            (numbers, kinds, [s.adjust_from_font, s.optical, s.synth_weight, s.synth_style, s.synth_caps])
        };
        Ok(plain(x) == plain(y)
            && same(budget, x.lang, y.lang, self.langs)?
            && same(budget, x.name_ends, y.name_ends, self.name_ends)?
            && same(budget, x.names, y.names, self.names)?
            && same(budget, x.axes, y.axes, self.axes)?
            && same(budget, x.features, y.features, self.features)?)
    }
}

/// 1 度に払って比べる要素の数。
const SAME_CHUNK: usize = 1 << 12;

/// 置き場の 2 つの範囲の中身が同じか（同じ範囲なら読まない）。
fn same<T: Plain + PartialEq>(budget: &Budget<'_>, a: TextRange, b: TextRange, all: &[T]) -> Result<bool, Error> {
    if a == b {
        return Ok(true);
    }
    let (mut a, mut b) = (a.of(all), b.of(all));
    if a.len() != b.len() {
        return Ok(false);
    }
    while !a.is_empty() {
        let n = a.len().min(SAME_CHUNK);
        budget.spend(cost::copy((n as u64).saturating_mul(size_of::<T>() as u64)))?;
        if a.get(..n) != b.get(..n) {
            return Ok(false);
        }
        (a, b) = (a.get(n..).unwrap_or(&[]), b.get(n..).unwrap_or(&[]));
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
