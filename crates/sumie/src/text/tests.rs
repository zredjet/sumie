//! 組版の試験の共通の道具：入力（`text` 1 つ分）の組み立て。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use std::sync::Arc;

use sumie_testkit::font_gen::FontBuilder;

use super::input::{
    AdjustMetric, CapsVariant, FeatureValue, Kerning, Posture, Seam, SpacingTrim, Stance, TextChar, TextInput,
    TextRange, TextRendering, TextStyle,
};
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::set::{FontKey, FontSet, FontSource};
use crate::font::spec::AxisValue;
use crate::limits::FontLimits;

pub(crate) fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

/// 版に入る表や、表で決まる答えを凍らせる印（FNV-1a の 64 ビット。32 ビットの語ごと）。試験の数と違ったら、変えたわけを確かめてから書き直す。
pub(crate) fn digest(words: impl IntoIterator<Item = u32>) -> u64 {
    words.into_iter().fold(0xcbf2_9ce4_8422_2325, |h: u64, w| (h ^ u64::from(w)).wrapping_mul(0x0100_0000_01b3))
}

/// 全部の字。
pub(crate) fn every_char() -> impl Iterator<Item = char> {
    '\0'..=char::MAX
}

pub(crate) fn font_set(fonts: &[FontBuilder]) -> FontSet {
    let sources: Vec<_> =
        fonts.iter().map(|f| FontSource { key: FontKey([0; 32]), data: Arc::new(f.build()) }).collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    assert_eq!(set.faces().len(), fonts.len());
    set
}

/// 何も書いていない値の組。
pub(crate) fn plain_style() -> TextStyle {
    TextStyle {
        names: TextRange::default(),
        name_ends: TextRange::default(),
        lang: TextRange::default(),
        axes: TextRange::default(),
        features: TextRange::default(),
        weight: 400.0,
        stretch: 100.0,
        angle: 0.0,
        size: 16.0,
        letter_spacing: 0.0,
        word_spacing: 0.0,
        adjust: 0.0,
        variants: 0,
        posture: Posture::Normal,
        kerning: Kerning::Auto,
        caps: CapsVariant::Normal,
        rendering: TextRendering::Auto,
        trim: SpacingTrim::Normal,
        adjust_metric: AdjustMetric::None,
        adjust_from_font: false,
        optical: true,
        synth_weight: true,
        synth_style: true,
        synth_caps: true,
        stance: Stance::Flat,
    }
}

/// `text` 1 つ分の字と値の組。
#[derive(Default)]
pub(crate) struct Doc {
    pub(crate) chars: Vec<TextChar>,
    pub(crate) styles: Vec<TextStyle>,
    names: Vec<u8>,
    name_ends: Vec<u32>,
    langs: Vec<u8>,
    pub(crate) axes: Vec<AxisValue>,
    pub(crate) features: Vec<FeatureValue>,
    pub(crate) directed: bool,
    /// 足す字の段が右から左か
    backward: bool,
}

impl Doc {
    /// 値の組を足す（`set` で、書いていない値を替える）。答えは番号。
    pub(crate) fn style(&mut self, families: &[&str], lang: &str, set: impl FnOnce(&mut TextStyle)) -> u32 {
        let at = |n: usize| u32::try_from(n).unwrap();
        let (names, ends, langs) = (at(self.names.len()), at(self.name_ends.len()), at(self.langs.len()));
        for f in families {
            self.names.extend(f.to_lowercase().bytes());
            self.name_ends.push(at(self.names.len()) - names);
        }
        self.langs.extend(lang.bytes());
        let mut style = TextStyle {
            names: TextRange { from: names, to: at(self.names.len()) },
            name_ends: TextRange { from: ends, to: at(self.name_ends.len()) },
            lang: TextRange { from: langs, to: at(self.langs.len()) },
            ..plain_style()
        };
        set(&mut style);
        self.styles.push(style);
        at(self.styles.len()) - 1
    }

    /// 字を足す。`|` の次の字には `x` を付け、`¦` の次の字は、倍率が 1 でない文字の節の頭にする。`┊`・`┃` の次の字は `unicode-bidi` の付いた
    /// 要素の境（`embed`・`isolate`）で、`⇄` からの字は、段の偶奇が替わる。どれも、字としては入らない。
    pub(crate) fn text(&mut self, style: u32, text: &str) {
        let (mut placed, mut apart, mut seam) = (false, false, Seam::None);
        for c in text.chars() {
            match c {
                '|' => placed = true,
                '¦' => apart = true,
                '┊' => (seam, self.directed) = (Seam::Shaping, true),
                '┃' => (seam, self.directed) = (Seam::Joining, true),
                '⇄' => self.backward = !self.backward,
                _ => {
                    let level = self.backward.into();
                    self.chars.push(TextChar { placed, apart, seam, level, ..TextChar::new(c, style) });
                    (placed, apart, seam) = (false, false, Seam::None);
                }
            }
        }
    }

    pub(crate) fn input(&self) -> TextInput<'_> {
        TextInput {
            chars: &self.chars,
            styles: &self.styles,
            names: &self.names,
            name_ends: &self.name_ends,
            langs: &self.langs,
            axes: &self.axes,
            features: &self.features,
            directed: self.directed,
        }
    }
}
