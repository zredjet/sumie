//! 組版の入力：`text` 要素 1 つ分の字の並びと、字ごとの値。木も計算した値（`style`）も知らない抽象の並びで、T が S の値を写して作る。
//!
//! - 並びは `text` 要素の全体を 1 度に渡す。約物の詰めと続けて組む範囲は、`tspan` の境をまたぐ（Chrome と同じ）。続けて組む範囲は、
//!   [`TextChar::begins`] の字の前で切れる（約物の詰めが切れるのは、`placed` と `seam` だけ）
//! - 値の組（[`TextStyle`]）は平らな表に置き、字は番号で指す。長さの決まらない値（書体の名前・言語の札・軸・feature）は、共有の
//!   置き場（[`TextInput`] の並び）の範囲で持つ（借りた並びは `mem` の入れ物に入らない）
//! - 組版を分けるかは、値の組の番号でなく中身で決める（[`StyleNumbers::alike`](super::book::StyleNumbers::alike)）。色だけが違う `tspan` の
//!   ように、組版に効く値が同じなら、番号が違っても続けて組む。だから T は、要素ごとに値の組を作ってよい
//! - 長さの決まらない値の置き場は、文書に 1 組で、後ろに足すだけにする（同じ範囲は、いつも同じ中身）。2 つの範囲は、同じか、重ならない
//!   かのどちらか。受け継いだ値は同じ範囲を指す。範囲ごとに 1 度だけ読むので（[`super::book`]）、長い名前を多くの要素が受け継いでも、手間は
//!   要素の数と置き場の長さの和に比例する（範囲をずらして重ねると、重なりの分だけ読み直す）
//! - 数はすべて有限（S が確かめる）

use crate::font::sfnt::Tag;
use crate::font::spec::{AxisValue, CjkLang, Families, FontSpec, Slope};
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
pub(crate) struct TextChar {
    pub(crate) c: char,
    /// 値の組の番号（[`TextInput::styles`]）
    pub(crate) style: u32,
    /// `x` か `y` を書いた字か（頭の字も。立てる所は L が決める）。ここで区切り、まとまりも切り、合字をほどき、約物を詰めない。`dx`・`dy`・
    /// `rotate` は数えない。前の字に付く字（Grapheme_Extend：結合の記号・異体字セレクタ・半角の濁点と半濁点・U+200C など）に書いた `x`・`y` も
    /// 数えない（文の頭の字を除く）
    pub(crate) placed: bool,
    /// ここで組みを切る字か（L が立てる）。まとまりも切れ、カーニングと合字は続かないが、[`TextChar::placed`] と違って、約物は境をまたいで
    /// 詰める。立てる所は L（`text::layout`）が決める。いまは次の 3 つ（Chrome 159 の実測）：
    ///
    /// - 画面への倍率（√((a²+b²+c²+d²)/2)。回転・反転・移動では 1 のまま）が 1 でなく、`text-rendering` が `geometricPrecision` でも、文字の
    ///   大きさが 0 でもない字で、前に残った字と直の親の要素が違う、文字の節の頭の字（注釈や、字の残らない `tspan` をはさんだ同じ親の続きは切れない）
    /// - 文字の節の頭の U+200C（文の頭のほか。空白の書き方にも倍率にも依らない。ほかの見えない字では切れない）
    /// - 空白を残す書き方（`xml:space="preserve"`、`white-space` の `pre`・`pre-wrap`・`break-spaces`）の、節の途中の U+200C。ただし、
    ///   その節のそれより前に [`TextChar::placed`] の字があれば切れない（節の頭の字と、U+200C のすぐ後ろの字は数えない）
    pub(crate) apart: bool,
    /// 双方向の段（0〜126）。右から左かは奇数かで見る：左から右の字だけでも、`unicode-bidi` の付いた要素の中などでは 2 になる。右から左の字も、
    /// 字で書いた双方向の制御の字（LRE・LRO・LRI・FSI など）も、`direction: rtl` も `unicode-bidi` もない `text` では、どの字も 0
    pub(crate) level: u8,
    /// `unicode-bidi` の付いた要素の境（この字の前。いくつもあれば、強い方の [`Seam::Joining`]）
    pub(crate) seam: Seam,
}

impl Plain for TextChar {}

impl TextChar {
    /// 印のない、左から右の字。
    pub(crate) fn new(c: char, style: u32) -> TextChar {
        TextChar { c, style, placed: false, apart: false, level: 0, seam: Seam::None }
    }

    /// 段が右から左か。
    pub(crate) fn backward(&self) -> bool {
        self.level & 1 != 0
    }

    /// 前の字 `before` と続けて組まないか（値の組と文字の種類の違いは、ここでは見ない）：[`TextChar::placed`]・[`TextChar::apart`]・
    /// [`TextChar::seam`] の字の前と、段の偶奇の変わり目。どれでも、まとまりも切れる。偶奇の同じ段（0 と 2）は続けて組む（Chrome 159）。
    pub(crate) fn begins(&self, before: Option<&TextChar>) -> bool {
        let turns = before.is_some_and(|b| b.backward() != self.backward());
        self.placed || self.apart || self.seam != Seam::None || turns
    }
}

/// `unicode-bidi` が `normal` でない、箱のある要素の始まりか終わりが、字の前にあるか（空の要素も数える。Chrome 159 の実測）。どちらでも、組みと
/// 約物の詰めが切れ、まとまりも切れる。[`TextChar::apart`] の境では、詰めは続く。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seam {
    None = 0,
    /// `embed`・`bidi-override`：アラビア文字のつながりの形は、OpenType の書体なら境をまたぐ
    Shaping = 1,
    /// `isolate`・`isolate-override`・`plaintext`：つながりの形も切れる
    Joining = 2,
}

impl Plain for Seam {}

/// 字の立て方（`writing-mode` は `text` のもの、`text-orientation` は字の要素のもの）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "M6 の V1（縦書きの組版）が使う")]
pub(crate) enum Stance {
    /// 横書き
    Flat = 0,
    /// 縦書きの中の、字ごとに決まる向き
    Mixed = 1,
    /// 縦書きの中の、どの字も立てる
    Upright = 2,
    /// 縦書きの中の、どの字も寝かせる（`text` が `sideways-rl`・`sideways-lr` なら、`text-orientation` に依らずこれ）
    Sideways = 3,
}

impl Plain for Stance {}

/// 行の向き（`text` の `writing-mode`。`tspan` に書いたものは効かない）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "M6 の V2（縦書きの並べ）が使う")]
pub(crate) enum WritingMode {
    Horizontal = 0,
    VerticalRl = 1,
    VerticalLr = 2,
    SidewaysRl = 3,
    SidewaysLr = 4,
}

/// `font-style` の種類（角度は [`TextStyle::angle`]）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Posture {
    Normal,
    Italic,
    Oblique,
}

impl Plain for Posture {}

/// `font-kerning`。`auto` と `normal` は別の値（境で区切りが切れる。Chrome と同じ）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kerning {
    Auto,
    Normal,
    None,
}

impl Plain for Kerning {}

/// `font-variant-caps`。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
pub(crate) enum SpacingTrim {
    Normal,
    SpaceAll,
    TrimStart,
}

impl Plain for SpacingTrim {}

/// `font-size-adjust` の、合わせる寸法。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
pub(crate) struct FeatureValue {
    pub(crate) tag: Tag,
    pub(crate) value: u32,
}

impl Plain for FeatureValue {}

/// `font-variant-ligatures`・`-numeric`・`-east-asian`・`-position` の値（[`TextStyle::variants`] のビット。0 は全部 `normal`）。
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
pub(crate) struct TextStyle {
    /// 書体の名前（[`TextInput::names`] の範囲と、[`TextInput::name_ends`] の範囲。終わりの位置は `names` の範囲の始めから数える）
    pub(crate) names: TextRange,
    pub(crate) name_ends: TextRange,
    /// 言語の札（[`TextInput::langs`] の範囲。空は指定なし）
    pub(crate) lang: TextRange,
    /// `font-variation-settings`（[`TextInput::axes`] の範囲）
    pub(crate) axes: TextRange,
    /// `font-feature-settings`（[`TextInput::features`] の範囲。書いた順。同じ名前は後のものが効く）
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
    pub(crate) stance: Stance,
}

impl Plain for TextStyle {}

/// `text` 要素 1 つ分の入力。
///
/// `chars` のほかは、文書に 1 組の置き場：後ろに足すだけにし、どの `text` にも同じ置き場を渡す。[`super::book::StyleBook`] が範囲で覚えるので、
/// `text` ごとに別の置き場を渡すと、誤りにならずに、前の `text` の書体や設定で組んでしまう。
#[derive(Debug, Clone, Copy)]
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
    /// 双方向の値がある：`text` が `direction: rtl` か上書き（`bidi-override`・`isolate-override`）か、`unicode-bidi` が `normal` でない、箱のある要素が
    /// 1 つでもある（空でも、文の終わりでも）。数字と記号だけの文を、ラテン文字とみなさない（[`script_runs`](super::script::script_runs)）
    pub(crate) directed: bool,
}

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

    /// `font-variation-settings` の並び。
    pub(crate) fn axes(&self, style: &TextStyle) -> &'a [AxisValue] {
        style.axes.of(self.axes)
    }

    /// 書体の指定。`language` は、言語の札が当たる代わりの並び（[`StyleNumbers::fallback`](super::book::StyleNumbers)）。
    ///
    /// 数は、続けて組むかの比べと同じく f32 に丸めて渡す（[`single`]）：続けて組む 2 つの値の組は、書体の選びでも同じ指定になる。
    /// 軸の値（`variations`）は置き場のまま（書体の選びは軸の値を見ない）。座標を決める側は、並べて f32 に丸めたもの
    /// （[`StyleBook::axis_values`](super::book::StyleBook)）に替えて渡す。
    pub(crate) fn spec(&self, style: &TextStyle, language: Option<CjkLang>) -> FontSpec<'a> {
        let rounded = |n: f64| f64::from(single(n));
        FontSpec {
            families: self.families(style),
            weight: rounded(style.weight),
            stretch: rounded(style.stretch),
            slope: match style.posture {
                Posture::Normal => Slope::Normal,
                Posture::Italic => Slope::Italic,
                Posture::Oblique => Slope::Oblique(rounded(style.angle)),
            },
            size: rounded(style.size),
            optical: style.optical,
            variations: self.axes(style),
            language,
        }
    }
}

/// 値の組を比べるときの数：f32 に丸める（入らない大きさは f32 の端にし、±∞ にしない）。
pub(crate) fn single(n: f64) -> f32 {
    let x = n as f32;
    if x == f32::INFINITY {
        f32::MAX
    } else if x == f32::NEG_INFINITY {
        f32::MIN
    } else {
        x
    }
}

/// 値の組の、長さの決まった欄（[`TextStyle::fixed`]）。
type FixedValues =
    ([f32; 7], (u32, Posture, Kerning, CapsVariant, TextRendering, SpacingTrim, AdjustMetric, Stance), [bool; 5]);

impl TextStyle {
    /// 長さの決まった欄の全部（中身が同じかを比べる）。数は f32 に丸める（[`single`]。14 px の `0.1em` と `1.4px` の境では、Chrome 159 は
    /// 切れない）。
    pub(crate) fn fixed(&self) -> FixedValues {
        let numbers =
            [self.weight, self.stretch, self.angle, self.size, self.letter_spacing, self.word_spacing, self.adjust]
                .map(single);
        let kinds = (
            self.variants,
            self.posture,
            self.kerning,
            self.caps,
            self.rendering,
            self.trim,
            self.adjust_metric,
            self.stance,
        );
        let flags = [self.adjust_from_font, self.optical, self.synth_weight, self.synth_style, self.synth_caps];
        (numbers, kinds, flags)
    }
}

#[cfg(test)]
mod tests;
