//! 文字の値（S のたどり [`TextFlow`]）を、組版の入力（[`TextInput`]）と位置の指定（[`PlaceInput`]）に写す。
//!
//! - 長さの決まらない値（書体の名前・言語・軸・feature）の置き場は文書に 1 組で、後ろに足すだけ。宣言の場所ごとに 1 度だけ読んで、
//!   同じ範囲を指す（`text::input` の約束）。`use` の写しの数だけ読み直すことはない。違う場所に同じ中身を書いたもの（要素ごとに
//!   `font-family` を書き出す道具が多い）も、同じ範囲にする
//! - 値の組は、中身ごとに文書で 1 つの番号を付ける（組んだ結果を使い回す鍵になる）
//! - 総称の書体は、呼び手の割り当て（[`FontList`]）の名前の並びに置き換える。割り当てが空なら、何も足さない（次の名前へ進む）。
//!   `font-family` を書いていない字は、書体の既定の名前

use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::fonts::{FontDefaults, FontList};
use crate::doc::textflow::{FlowElem, NumRange, TextFlow};
use crate::error::Error;
use crate::font::fallback::Fallbacks;
use crate::font::select::{Generic, generic};
use crate::font::sfnt::Tag;
use crate::font::spec::{AxisValue, Families};
use crate::mem::{Interner, MVec, Memo, Plain};
use crate::style::computed::{Bufs, SIDE_DOWN, VERTICAL};
use crate::style::text::{self, FamilyPart, VariantSet, WS_PRESERVE, WS_WRAP};
use crate::style::text_values::{
    ANCHOR_END, ANCHOR_MIDDLE, KERN_NONE, KERN_NORMAL, SLANT_ITALIC, SLANT_OBLIQUE, TextDecl, TextValues,
};
use crate::text::bidi::{BidiInput, BidiSpan, BidiWay, NO_PARENT};
use crate::text::input::{
    AdjustMetric, CapsVariant, FeatureValue, Kerning, Posture, SpacingTrim, Stance, TextChar, TextInput, TextRange,
    TextRendering, TextStyle, WritingMode, variants,
};
use crate::text::layout::{ChunkAnchor, KeptSpaces, LengthFit, PlaceInput, PlaceSpan, usable_scale};

/// 書体の名前の範囲（[`TextStyle::names`]・[`TextStyle::name_ends`]）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct NameRanges {
    names: TextRange,
    ends: TextRange,
}

impl Plain for NameRanges {}

/// 文書に 1 つの、長さの決まらない値の置き場。
pub(super) struct ValueStore<'b> {
    budget: &'b Budget<'b>,
    names: MVec<'b, u8>,
    ends: MVec<'b, u32>,
    langs: MVec<'b, u8>,
    axes: MVec<'b, AxisValue>,
    features: MVec<'b, FeatureValue>,
    /// 宣言の場所ごとの範囲
    name_ranges: Memo<'b, NameRanges>,
    axis_ranges: Memo<'b, TextRange>,
    feature_ranges: Memo<'b, TextRange>,
    /// 言語を書いた属性ごとの範囲
    lang_ranges: Memo<'b, TextRange>,
    /// 中身ごとの範囲
    name_texts: Memo<'b, NameRanges>,
    axis_texts: Memo<'b, TextRange>,
    feature_texts: Memo<'b, TextRange>,
    lang_texts: Memo<'b, TextRange>,
    /// 値の組の中身ごとの番号
    style_keys: Interner<'b, u32>,
    key: MVec<'b, u32>,
}

/// `text` 1 つ分の、写した値。
pub(super) struct TextRows<'b> {
    /// [`TextFlow::values`] と同じ並び
    styles: MVec<'b, TextStyle>,
    pub(super) chars: MVec<'b, TextChar>,
    /// [`TextFlow::elems`] と同じ並び
    pub(super) spans: MVec<'b, PlaceSpan>,
    /// 文字の節の始めの字
    pub(super) nodes: MVec<'b, u32>,
    /// `styles` の、文書で 1 つの番号
    pub(super) style_nos: MVec<'b, u32>,
    /// 祖先が書いた `font-size-adjust: from-font` を受け継ぐ値の組
    borrowed: MVec<'b, Borrowed>,
    /// 行の向き（`text` のもの）
    pub(super) mode: WritingMode,
    /// `unicode-bidi` の付いた要素
    pub(super) bidi: MVec<'b, BidiSpan>,
    /// 双方向の値がある（[`TextInput::directed`]。段と一緒に決める）
    pub(super) directed: bool,
    /// 字の間が、書いた要素と違う文字の大きさでは解けない計算か（[`TextValues::unfit_spacing`]）
    pub(super) unfit: bool,
}

/// 祖先が書いた `font-size-adjust: from-font` を受け継ぐ値の組と、書いた要素の値の組（[`TextRows::styles`] の番号）。書いた要素の書体で
/// 数に直してから使う（[`TextRows::set_adjust`]）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Borrowed {
    pub(super) style: u32,
    pub(super) owner: u32,
}

impl Plain for Borrowed {}

/// 宣言の場所の鍵（書いていなければ、どの場所とも違う鍵）。
fn decl_key(d: &TextDecl) -> [u32; 3] {
    if d.set == 0 { [u32::MAX; 3] } else { [u32::from(d.src), d.span.start, d.span.end] }
}

/// 名前の並びを読んでいる途中：始まった名前の、置き場での頭と、引用符で書いたか。
struct NameReader<'r, 'b> {
    names: &'r mut MVec<'b, u8>,
    ends: &'r mut MVec<'b, u32>,
    /// 並びの頭（終わりの位置は、ここから数える）
    from: usize,
    open: Option<(usize, bool)>,
}

impl NameReader<'_, '_> {
    /// 読み終わった名前を閉じる。総称なら、割り当ての並びに置き換える。
    fn close_name(&mut self, fonts: &FontDefaults) -> Result<(), Error> {
        let Some((at, quoted)) = self.open.take() else { return Ok(()) };
        let Some(which) = generic(self.names.as_slice().get(at..).unwrap_or(&[]), quoted) else {
            return self.end_name();
        };
        self.names.truncate(at);
        self.add_list(fonts.list(match which {
            Generic::Serif => FontList::Serif,
            Generic::SansSerif => FontList::SansSerif,
            Generic::Cursive => FontList::Cursive,
            Generic::Fantasy => FontList::Fantasy,
            Generic::Monospace => FontList::Monospace,
            Generic::SystemUi => FontList::SystemUi,
            Generic::Math => FontList::Math,
        }))
    }

    /// 並び 1 本を、名前ごとに足す。
    fn add_list(&mut self, (names, ends): (&[u8], &[u32])) -> Result<(), Error> {
        let list = Families { names, ends };
        for i in 0..ends.len() {
            self.names.append_slice(list.get(i).unwrap_or(&[]))?;
            self.end_name()?;
        }
        Ok(())
    }

    fn end_name(&mut self) -> Result<(), Error> {
        let end = index_of(self.names.budget(), self.names.len().saturating_sub(self.from))?;
        self.ends.push(end)
    }

    fn take_part(&mut self, part: FamilyPart, fonts: &FontDefaults) -> Result<(), Error> {
        match part {
            FamilyPart::Start { quoted } => {
                self.close_name(fonts)?;
                self.open = Some((self.names.len(), quoted));
                Ok(())
            }
            FamilyPart::Char(c) => {
                let (bytes, n) = crate::css::select::utf8_pub(u32::from(c));
                self.names.append_slice(bytes.get(..n).unwrap_or(&[]))
            }
        }
    }
}

/// 並びの位置を番号にする。
fn index_of(budget: &Budget<'_>, n: usize) -> Result<u32, Error> {
    u32::try_from(n).map_err(|_| budget.too_large())
}

/// 並びの `from` から今の終わりまで。
fn since<T: Plain>(all: &MVec<'_, T>, from: usize) -> Result<TextRange, Error> {
    let budget = all.budget();
    Ok(TextRange { from: index_of(budget, from)?, to: index_of(budget, all.len())? })
}

/// `all` の `from` から後ろの範囲。前に同じ中身（`key`）があれば、足した分を捨てて、その範囲を返す。
fn one_copy<T: Plain>(
    all: &mut MVec<'_, T>,
    from: usize,
    known: &mut Memo<'_, TextRange>,
    key: &[u32],
) -> Result<TextRange, Error> {
    if let Some(same) = known.get(key)? {
        all.truncate(from);
        return Ok(same);
    }
    let new = since(all, from)?;
    known.put(new)?;
    Ok(new)
}

/// 数の鍵（負の 0 は 0 と同じ）。
pub(super) fn number_words(x: f64) -> [u32; 2] {
    let bits = (x + 0.0).to_bits();
    [bits as u32, bits.wrapping_shr(32) as u32]
}

/// バイト列を鍵に足す（長さと、4 バイトずつの語）。
fn put_bytes(key: &mut MVec<'_, u32>, bytes: &[u8]) -> Result<(), Error> {
    key.push(index_of(key.budget(), bytes.len())?)?;
    let (mut word, mut n) = (0u32, 0u8);
    for b in bytes {
        (word, n) = (word.wrapping_shl(8) | u32::from(*b), n.saturating_add(1));
        if n == 4 {
            key.push(word)?;
            (word, n) = (0, 0);
        }
    }
    key.push(word)
}

/// 値の組の中身の全部を鍵にする（長さの決まらない値は、中身ごとに 1 つの範囲なので、範囲で比べる）。
fn style_words(s: &TextStyle, key: &mut MVec<'_, u32>) -> Result<(), Error> {
    for r in [s.names, s.name_ends, s.lang, s.axes, s.features] {
        key.append_slice(&[r.from, r.to])?;
    }
    for x in [s.weight, s.stretch, s.angle, s.size, s.letter_spacing, s.word_spacing, s.adjust] {
        key.append_slice(&number_words(x))?;
    }
    let kinds = [s.posture as u8, s.kerning as u8, s.caps as u8, s.rendering as u8];
    let more = [s.trim as u8, s.adjust_metric as u8, u8::from(s.adjust_from_font), u8::from(s.optical)];
    let synth = [u8::from(s.synth_weight), u8::from(s.synth_style), u8::from(s.synth_caps), s.stance as u8];
    key.append_slice(&[s.variants, u32::from_le_bytes(kinds), u32::from_le_bytes(more), u32::from_le_bytes(synth)])
}

/// 代わりの書体の並び（[`crate::font::fallback::FontSelector`] に渡す）。
pub(super) fn fallbacks(fonts: &FontDefaults) -> Fallbacks<'_> {
    let list = |which| {
        let (names, ends) = fonts.list(which);
        Families { names, ends }
    };
    Fallbacks {
        usual: list(FontList::Fallback),
        by_language: [FontList::FallbackJa, FontList::FallbackZhHans, FontList::FallbackZhHant, FontList::FallbackKo]
            .map(list),
    }
}

fn rendering_of(v: &TextValues) -> TextRendering {
    match v.rendering {
        1 => TextRendering::OptimizeSpeed,
        2 => TextRendering::OptimizeLegibility,
        3 => TextRendering::GeometricPrecision,
        _ => TextRendering::Auto,
    }
}

/// % の字の間に掛かる、画面への倍率（画面の大きさで組む字だけ）。
fn screen_of(rendering: TextRendering, scale: f64) -> f64 {
    if rendering == TextRendering::GeometricPrecision { 1.0 } else { usable_scale(scale) }
}

impl<'b> ValueStore<'b> {
    pub(super) fn new(budget: &'b Budget<'b>) -> ValueStore<'b> {
        ValueStore {
            budget,
            names: MVec::new(budget),
            ends: MVec::new(budget),
            langs: MVec::new(budget),
            axes: MVec::new(budget),
            features: MVec::new(budget),
            name_ranges: Memo::new(budget),
            axis_ranges: Memo::new(budget),
            feature_ranges: Memo::new(budget),
            lang_ranges: Memo::new(budget),
            name_texts: Memo::new(budget),
            axis_texts: Memo::new(budget),
            feature_texts: Memo::new(budget),
            lang_texts: Memo::new(budget),
            style_keys: Interner::new(budget),
            key: MVec::new(budget),
        }
    }

    /// `text` 1 つ分の値を写す（`scale` は画面への倍率。[`PlaceInput::scale`]）。
    pub(super) fn copy_text(
        &mut self,
        d: &Document<'_>,
        flow: &TextFlow<'_>,
        scale: f64,
    ) -> Result<TextRows<'b>, Error> {
        let budget = self.budget;
        let mut styles = MVec::with_capacity(budget, flow.values.len())?;
        let mut style_nos = MVec::with_capacity(budget, flow.values.len())?;
        let mut borrowed = MVec::new(budget);
        // 書字の向きは、`text` のもの
        let mode = match flow.elems.get(0).and_then(|e| flow.values.get(e.values as usize)).map_or(0, |v| v.vertical) {
            0 => WritingMode::Horizontal,
            VERTICAL => WritingMode::VerticalRl,
            SIDE_DOWN => WritingMode::SidewaysRl,
            _ => WritingMode::SidewaysLr,
        };
        let vertical = mode != WritingMode::Horizontal;
        let mut unfit = false;
        for (i, v) in (0u32..).zip(flow.values.as_slice()) {
            unfit = unfit || v.unfit_spacing(screen_of(rendering_of(v), scale));
            let style = self.copy_style(d, v, scale, mode)?;
            // 受け継ぐ数は、書いた要素の値の組で決まる
            let mut owner = u32::MAX;
            if v.adjust_from != 0 && v.adjust_owner != i {
                owner = style_nos.get(v.adjust_owner as usize).copied().unwrap_or(u32::MAX);
                borrowed.push(Borrowed { style: i, owner: v.adjust_owner })?;
            }
            self.key.clear();
            style_words(&style, &mut self.key)?;
            self.key.push(owner)?;
            style_nos.push(self.style_keys.number(self.key.as_slice())?.0)?;
            styles.push(style)?;
        }
        let elems = flow.elems.as_slice();
        let mut chars = MVec::with_capacity(budget, flow.chars.len())?;
        let mut nodes = MVec::new(budget);
        // 続きの字はほとんど同じ要素
        let (mut seen, mut style) = (u32::MAX, 0);
        for (i, c) in (0u32..).zip(flow.chars.as_slice()) {
            if c.elem != seen {
                (seen, style) = (c.elem, elems.get(c.elem as usize).map_or(0, |e| e.values));
            }
            if c.first != 0 {
                nodes.push(i)?;
            }
            chars.push(TextChar::new(c.c, style))?;
        }
        let mut spans = MVec::with_capacity(budget, elems.len())?;
        for e in elems {
            let mut span = place_span(e, flow.values.get(e.values as usize));
            if vertical {
                (span.x, span.y, span.dx, span.dy) = (span.y, span.x, span.dy, span.dx);
            }
            spans.push(span)?;
        }
        let bidi = bidi_spans(budget, flow)?;
        Ok(TextRows { styles, chars, spans, nodes, style_nos, borrowed, mode, bidi, directed: false, unfit })
    }

    /// 組版の入力。
    pub(super) fn input<'i>(&'i self, rows: &'i TextRows<'_>) -> TextInput<'i> {
        TextInput {
            chars: rows.chars.as_slice(),
            styles: rows.styles.as_slice(),
            names: self.names.as_slice(),
            name_ends: self.ends.as_slice(),
            langs: self.langs.as_slice(),
            axes: self.axes.as_slice(),
            features: self.features.as_slice(),
            directed: rows.directed,
        }
    }

    fn copy_style(
        &mut self,
        d: &Document<'_>,
        v: &TextValues,
        scale: f64,
        mode: WritingMode,
    ) -> Result<TextStyle, Error> {
        let bufs = d.bufs();
        let NameRanges { names, ends } = self.copy_families(&bufs, &v.family, &d.fonts)?;
        let axes = self.axis_values(&bufs, &v.variations)?;
        let features = self.feature_values(&bufs, &v.features)?;
        let lang = self.copy_lang(v.lang_attr(), v.lang(&d.xml, d.input))?;
        let [synth_weight, synth_style, synth_caps] = v.synth.map(|s| s != 0);
        let rendering = rendering_of(v);
        let screen = screen_of(rendering, scale);
        Ok(TextStyle {
            names,
            name_ends: ends,
            lang,
            axes,
            features,
            weight: v.weight,
            stretch: v.stretch,
            angle: v.angle,
            size: v.size,
            letter_spacing: v.letter_spacing(screen),
            word_spacing: v.word_spacing(screen),
            adjust: v.adjust,
            variants: variant_bits(v.variant),
            posture: match v.slant {
                SLANT_ITALIC => Posture::Italic,
                SLANT_OBLIQUE => Posture::Oblique,
                _ => Posture::Normal,
            },
            kerning: match v.kerning {
                KERN_NORMAL => Kerning::Normal,
                KERN_NONE => Kerning::None,
                _ => Kerning::Auto,
            },
            caps: match v.variant.caps {
                text::CAPS_SMALL => CapsVariant::SmallCaps,
                text::CAPS_ALL_SMALL => CapsVariant::AllSmallCaps,
                text::CAPS_PETITE => CapsVariant::PetiteCaps,
                text::CAPS_ALL_PETITE => CapsVariant::AllPetiteCaps,
                text::CAPS_UNICASE => CapsVariant::Unicase,
                text::CAPS_TITLING => CapsVariant::TitlingCaps,
                _ => CapsVariant::Normal,
            },
            rendering,
            trim: match v.trim {
                // 縦書きの約物は詰めない
                _ if mode != WritingMode::Horizontal => SpacingTrim::SpaceAll,
                text::TRIM_SPACE_ALL => SpacingTrim::SpaceAll,
                text::TRIM_START => SpacingTrim::TrimStart,
                _ => SpacingTrim::Normal,
            },
            adjust_metric: match v.adjust_metric {
                text::ADJUST_EX => AdjustMetric::ExHeight,
                text::ADJUST_CAP => AdjustMetric::CapHeight,
                text::ADJUST_CH => AdjustMetric::ChWidth,
                text::ADJUST_IC_WIDTH => AdjustMetric::IcWidth,
                text::ADJUST_IC_HEIGHT => AdjustMetric::IcHeight,
                _ => AdjustMetric::None,
            },
            adjust_from_font: v.adjust_from != 0,
            optical: v.optical != 0,
            synth_weight,
            synth_style,
            synth_caps,
            stance: match (mode, v.orient) {
                (WritingMode::Horizontal, _) => Stance::Flat,
                (WritingMode::VerticalRl | WritingMode::VerticalLr, text::ORIENT_MIXED) => Stance::Mixed,
                (WritingMode::VerticalRl | WritingMode::VerticalLr, text::ORIENT_UPRIGHT) => Stance::Upright,
                _ => Stance::Sideways,
            },
        })
    }

    /// `font-family` の名前の範囲。
    fn copy_families(&mut self, bufs: &Bufs<'_>, decl: &TextDecl, fonts: &FontDefaults) -> Result<NameRanges, Error> {
        if let Some(known) = self.name_ranges.get(&decl_key(decl))? {
            return Ok(known);
        }
        let (names_from, ends_from) = (self.names.len(), self.ends.len());
        let mut reader = NameReader { names: &mut self.names, ends: &mut self.ends, from: names_from, open: None };
        if decl.set == 0 {
            // 書体の既定も、引用符のない名前と同じに読む（総称の名前なら、割り当ての並び）
            reader.open = Some((names_from, false));
            reader.names.append_slice(fonts.list(FontList::Usual).0)?;
        } else {
            let mut take = |p: FamilyPart| reader.take_part(p, fonts);
            text::families(bufs.of(decl.src), decl.span, self.budget, &mut take)?;
        }
        reader.close_name(fonts)?;
        let ends = self.ends.as_slice().get(ends_from..).unwrap_or(&[]);
        self.key.clear();
        self.key.push(index_of(self.budget, ends.len())?)?;
        self.key.append_slice(ends)?;
        put_bytes(&mut self.key, self.names.as_slice().get(names_from..).unwrap_or(&[]))?;
        let ranges = match self.name_texts.get(self.key.as_slice())? {
            Some(same) => {
                self.names.truncate(names_from);
                self.ends.truncate(ends_from);
                same
            }
            None => {
                let new = NameRanges { names: since(&self.names, names_from)?, ends: since(&self.ends, ends_from)? };
                self.name_texts.put(new)?;
                new
            }
        };
        self.name_ranges.put(ranges)?;
        Ok(ranges)
    }

    /// `font-variation-settings` の範囲。
    fn axis_values(&mut self, bufs: &Bufs<'_>, decl: &TextDecl) -> Result<TextRange, Error> {
        if decl.set == 0 {
            return Ok(TextRange::default());
        }
        if let Some(known) = self.axis_ranges.get(&decl_key(decl))? {
            return Ok(known);
        }
        let from = self.axes.len();
        let axes = &mut self.axes;
        text::variations(bufs.of(decl.src), decl.span, self.budget, &mut |axis, value| {
            axes.push(AxisValue { axis: Tag(axis), pad: [0; 4], value })
        })?;
        self.key.clear();
        for a in self.axes.as_slice().get(from..).unwrap_or(&[]) {
            let [low, high] = number_words(a.value);
            self.key.append_slice(&[u32::from_be_bytes(a.axis.0), low, high])?;
        }
        let range = one_copy(&mut self.axes, from, &mut self.axis_texts, self.key.as_slice())?;
        self.axis_ranges.put(range)?;
        Ok(range)
    }

    /// `font-feature-settings` の範囲。
    fn feature_values(&mut self, bufs: &Bufs<'_>, decl: &TextDecl) -> Result<TextRange, Error> {
        if decl.set == 0 {
            return Ok(TextRange::default());
        }
        if let Some(known) = self.feature_ranges.get(&decl_key(decl))? {
            return Ok(known);
        }
        let from = self.features.len();
        let features = &mut self.features;
        text::features(bufs.of(decl.src), decl.span, self.budget, &mut |tag, value| {
            // 負の数は、2 の補数のまま（Chrome と同じ）
            features.push(FeatureValue { tag: Tag(tag), value: value.cast_unsigned() })
        })?;
        self.key.clear();
        for f in self.features.as_slice().get(from..).unwrap_or(&[]) {
            self.key.append_slice(&[u32::from_be_bytes(f.tag.0), f.value])?;
        }
        let range = one_copy(&mut self.features, from, &mut self.feature_texts, self.key.as_slice())?;
        self.feature_ranges.put(range)?;
        Ok(range)
    }

    /// 言語の札の範囲（`attr` は書いた属性の番号）。
    fn copy_lang(&mut self, attr: u32, tag: &[u8]) -> Result<TextRange, Error> {
        if tag.is_empty() {
            return Ok(TextRange::default());
        }
        if let Some(known) = self.lang_ranges.get(&[attr])? {
            return Ok(known);
        }
        let from = self.langs.len();
        self.langs.append_slice(tag)?;
        self.key.clear();
        put_bytes(&mut self.key, tag)?;
        let range = one_copy(&mut self.langs, from, &mut self.lang_texts, self.key.as_slice())?;
        self.lang_ranges.put(range)?;
        Ok(range)
    }
}

impl TextRows<'_> {
    /// 位置の指定（`scale` は画面への倍率）。
    pub(super) fn place<'i>(&'i self, flow: &'i TextFlow<'_>, scale: f64) -> PlaceInput<'i> {
        let (spans, nodes) = (self.spans.as_slice(), self.nodes.as_slice());
        PlaceInput { spans, numbers: flow.nums.as_slice(), nodes, scale, mode: self.mode }
    }

    /// 双方向の値。
    pub(super) fn bidi_input<'i>(&'i self, flow: &TextFlow<'_>) -> BidiInput<'i> {
        let rtl = self.spans.get(0).is_some_and(|s| s.rtl);
        BidiInput {
            spans: self.bidi.as_slice(),
            rtl,
            way: flow.elems.get(0).map_or(BidiWay::Normal, |e| bidi_way(flow, e)),
        }
    }

    pub(super) fn styles(&self) -> &[TextStyle] {
        self.styles.as_slice()
    }

    /// `i` 番目の、数に直す値の組。
    pub(super) fn borrowed(&self, i: usize) -> Option<Borrowed> {
        self.borrowed.get(i).copied()
    }

    /// 受け継いだ `from-font` を、書いた要素の書体の計量の数にする。
    pub(super) fn set_adjust(&mut self, style: u32, value: f64) {
        if let Some(s) = self.styles.get_mut(style as usize) {
            (s.adjust, s.adjust_from_font) = (value, false);
        }
    }
}

/// 要素の `unicode-bidi`（箱のない要素では効かない）。
pub(super) fn bidi_way(flow: &TextFlow<'_>, e: &FlowElem) -> BidiWay {
    if e.boxless != 0 {
        BidiWay::Normal
    } else {
        flow.values.get(e.values as usize).map_or(BidiWay::Normal, |v| BidiWay::of(v.bidi))
    }
}

/// `unicode-bidi` の付いた、`text` の中の要素（行きがけの順）。
fn bidi_spans<'b>(budget: &'b Budget<'b>, flow: &TextFlow<'_>) -> Result<MVec<'b, BidiSpan>, Error> {
    let elems = flow.elems.as_slice();
    let mut out = MVec::new(budget);
    // 要素ごとの、自分か、それを含むいちばん近い [`BidiSpan`]。初めの 1 つが出るまでは作らない
    let mut near: MVec<'_, u32> = MVec::new(budget);
    for (i, e) in elems.iter().enumerate().skip(1) {
        budget.spend(cost::OP_STEP)?;
        let way = bidi_way(flow, e);
        if way == BidiWay::Normal && out.is_empty() {
            continue;
        }
        near.resize_to(i, NO_PARENT)?;
        let parent = near.get(e.parent as usize).copied().unwrap_or(NO_PARENT);
        if way == BidiWay::Normal {
            near.push(parent)?;
            continue;
        }
        near.push(index_of(budget, out.len())?)?;
        let rtl = flow.values.get(e.values as usize).is_some_and(|v| v.rtl != 0);
        out.push(BidiSpan { from: e.from, to: e.to, parent, way, rtl, pad: [0; 2] })?;
    }
    Ok(out)
}

/// 要素 1 つの位置の指定。
fn place_span(e: &FlowElem, v: Option<&TextValues>) -> PlaceSpan {
    let range = |r: NumRange| TextRange { from: r.from, to: r.to };
    PlaceSpan {
        chars: TextRange { from: e.from, to: e.to },
        x: range(e.x),
        y: range(e.y),
        dx: range(e.dx),
        dy: range(e.dy),
        rotate: range(e.rotate),
        length: e.text_length,
        fit: if e.glyphs != 0 { LengthFit::SpacingAndGlyphs } else { LengthFit::Spacing },
        anchor: match v.map(|v| v.anchor) {
            Some(ANCHOR_MIDDLE) => ChunkAnchor::Middle,
            Some(ANCHOR_END) => ChunkAnchor::End,
            _ => ChunkAnchor::Start,
        },
        keeps: match v {
            Some(v) if v.space == WS_PRESERVE && v.wrap == WS_WRAP => KeptSpaces::Wrap,
            Some(v) if v.space == WS_PRESERVE => KeptSpaces::Pre,
            _ => KeptSpaces::None,
        },
        rtl: v.is_some_and(|v| v.rtl != 0),
        pad: [0; 4],
    }
}

/// `font-variant-ligatures`・`-numeric`・`-east-asian`・`-position` の値を、組版の印に写す。
fn variant_bits(v: VariantSet) -> u32 {
    let mut out = 0u32;
    let mut add = |on: bool, bit: u32| out |= if on { bit } else { 0 };
    for (at, yes, no) in [
        (text::LIG_COMMON, variants::COMMON_LIGATURES, variants::NO_COMMON_LIGATURES),
        (text::LIG_DISCRETIONARY, variants::DISCRETIONARY_LIGATURES, variants::NO_DISCRETIONARY_LIGATURES),
        (text::LIG_HISTORICAL, variants::HISTORICAL_LIGATURES, variants::NO_HISTORICAL_LIGATURES),
        (text::LIG_CONTEXTUAL, variants::CONTEXTUAL, variants::NO_CONTEXTUAL),
    ] {
        let state = v.ligatures.checked_shr(u32::from(at)).unwrap_or(0) & 3;
        add(state == text::LIG_ON, yes);
        add(state == text::LIG_OFF, no);
    }
    let (figure, spacing, fraction) = (v.numeric & 3, v.numeric & 0x0C, v.numeric & 0x30);
    add(figure == text::NUM_LINING, variants::LINING_NUMS);
    add(figure == text::NUM_OLDSTYLE, variants::OLDSTYLE_NUMS);
    add(spacing == text::NUM_PROPORTIONAL, variants::PROPORTIONAL_NUMS);
    add(spacing == text::NUM_TABULAR, variants::TABULAR_NUMS);
    add(fraction == text::NUM_DIAGONAL, variants::DIAGONAL_FRACTIONS);
    add(fraction == text::NUM_STACKED, variants::STACKED_FRACTIONS);
    add(v.numeric & text::NUM_ORDINAL != 0, variants::ORDINAL);
    add(v.numeric & text::NUM_ZERO != 0, variants::SLASHED_ZERO);
    let forms = [
        variants::JIS78,
        variants::JIS83,
        variants::JIS90,
        variants::JIS04,
        variants::SIMPLIFIED,
        variants::TRADITIONAL,
    ];
    if let Some(bit) = (v.east_asian & text::EA_FORMS).checked_sub(1).and_then(|k| forms.get(usize::from(k))) {
        add(true, *bit);
    }
    add(v.east_asian & text::EA_FULL != 0, variants::FULL_WIDTH);
    add(v.east_asian & text::EA_PROPORTIONAL != 0, variants::PROPORTIONAL_WIDTH);
    add(v.east_asian & text::EA_RUBY != 0, variants::RUBY);
    add(v.position == text::POS_SUB, variants::SUB);
    add(v.position == text::POS_SUPER, variants::SUPER);
    out
}

#[cfg(test)]
mod tests;
