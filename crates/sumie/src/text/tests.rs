//! 組版の試験の共通の道具：入力（`text` 1 つ分）の組み立て。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use std::sync::Arc;

use sumie_testkit::font_gen::FontBuilder;

use super::input::{
    AdjustMetric, CapsVariant, Kerning, Posture, SpacingTrim, TextChar, TextInput, TextRange, TextRendering, TextStyle,
};
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::set::{FontKey, FontSet, FontSource};
use crate::limits::FontLimits;

pub(crate) fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

pub(crate) fn font_set(fonts: &[FontBuilder]) -> FontSet {
    let sources: Vec<_> =
        fonts.iter().map(|f| FontSource { key: FontKey([0; 32]), data: Arc::new(f.build()) }).collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    assert_eq!(set.faces().len(), fonts.len());
    set
}

/// `text` 1 つ分の字と値の組。
#[derive(Default)]
pub(crate) struct Doc {
    pub(crate) chars: Vec<TextChar>,
    pub(crate) styles: Vec<TextStyle>,
    names: Vec<u8>,
    name_ends: Vec<u32>,
    langs: Vec<u8>,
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
            pad: 0,
        };
        set(&mut style);
        self.styles.push(style);
        at(self.styles.len()) - 1
    }

    /// 字を足す。`|` の次の字には `x` を付ける（`|` は入らない）。
    pub(crate) fn text(&mut self, style: u32, text: &str) {
        let mut placed = false;
        for c in text.chars() {
            if c == '|' {
                placed = true;
                continue;
            }
            self.chars.push(TextChar { c, style, placed, pad: [0; 3] });
            placed = false;
        }
    }

    pub(crate) fn input(&self) -> TextInput<'_> {
        TextInput {
            chars: &self.chars,
            styles: &self.styles,
            names: &self.names,
            name_ends: &self.name_ends,
            langs: &self.langs,
            axes: &[],
            features: &[],
        }
    }
}
