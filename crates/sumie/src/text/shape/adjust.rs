//! `font-size-adjust`：書体の寸法から、文字の大きさに掛ける倍率を決める。
//!
//! 決まりは Chrome 159 の実測（手作りの書体 28 個と、macOS の書体 480 面）：
//!
//! - `ex-height`：字形 `x` の上の端（太字の合成のあと。ほかの寸法は合成に依らない）。`x` がなければ `OS/2` の x の高さ、それもなければ上の高さの 2/3
//! - `cap-height`：`OS/2` の大文字の高さ。なければ `H` と `O` の上の端の平均（片方がなければ 0 とみる）、どちらもなければ上の高さの 8/9
//! - `ch-width`：`0` の送り（なければ 0.5 em）、`ic-width`：`水` の送り（なければ 1 em）、`ic-height`：1 em（縦の送りの表は読まない）
//! - 0 以下になったら 1 em。表から作る値は、書体の単位に切り捨てる
//! - `font-family` に書いた 2 つ目からの書体は、自分の寸法でなく、主な書体の寸法で決まる。代わりの書体は自分の寸法で決まる
//! - `opsz` と `trak` は、倍率を掛ける前の大きさで決まる（[`super::Shaper`] が `font-size` をそのまま渡す）

use super::{MainFont, SYNTH, Shaper, TextDocs, TextInput, TextItem, TextStyle, single, synth_marks};
use crate::error::Error;
use crate::font::outline::Outlines;
use crate::font::var::Variations;
use crate::font::{CoordsNo, FaceNo};
use crate::text::input::AdjustMetric;

/// 倍率の上限（[`super::ShapedRun::scale`] を、どの値でも描ける大きさの内に置く。Chrome 159 は、送りを 32,768 px で止める）。
const MOST: f64 = 65_536.0;

impl<'a, 'b> Shaper<'a, 'b> {
    /// 区切りの字の大きさに掛ける倍率。
    pub(super) fn size_scale(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
        (item, coords): (&TextItem, CoordsNo),
        style: &TextStyle,
    ) -> Result<f64, Error> {
        let metric = style.adjust_metric;
        if metric == AdjustMetric::None {
            return Ok(1.0);
        }
        let own = self.aspect(docs.variations, (item.face, coords, item.marks & SYNTH), metric)?;
        let numbers = docs.book.numbers(input, docs.selector, style)?;
        let font = numbers.font(input, docs.selector, style)?;
        let main = font.main;
        let first = if main == item.face {
            own
        } else {
            let at = self.item_coords((docs.book, docs.variations), input, (main, false), style, &numbers)?;
            let synth = synth_marks(docs.selector.style(main, &font), style);
            self.aspect(docs.variations, (main, at, synth), metric)?
        };
        let used = if item.substitute { own } else { first };
        let value = if style.adjust_from_font { first } else { f64::from(single(style.adjust)) };
        let scale = value / used;
        Ok(if scale < MOST { scale } else { MOST })
    }

    /// 値の組 `style` の主な書体。字を描くかによらない（外接矩形の高さと、`font-size-adjust: from-font` の受け継ぎに使う）。書体が 1 つもない集まりでは、番号に意味はない。
    pub(crate) fn main_font(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
        style: &TextStyle,
    ) -> Result<MainFont, Error> {
        let numbers = docs.book.numbers(input, docs.selector, style)?;
        let font = numbers.font(input, docs.selector, style)?;
        let face = font.main;
        let coords = self.item_coords((docs.book, docs.variations), input, (face, false), style, &numbers)?;
        let metric = style.adjust_metric;
        let (mut scale, mut aspect) = (1.0, 1.0);
        if metric != AdjustMetric::None {
            let synth = synth_marks(docs.selector.style(face, &font), style);
            aspect = self.aspect(docs.variations, (face, coords, synth), metric)?;
            if !style.adjust_from_font {
                scale = f64::from(single(style.adjust)) / aspect;
            }
        }
        Ok(MainFont { face, coords, scale: if scale < MOST { scale } else { MOST }, aspect })
    }

    /// 書体の寸法（1 em に対する比。いつも正）。
    fn aspect(
        &mut self,
        variations: &mut Variations<'b>,
        (no, coords, synth): (FaceNo, CoordsNo, u32),
        metric: AdjustMetric,
    ) -> Result<f64, Error> {
        let budget = self.budget;
        let Some(parts) = self.parts(no)? else { return Ok(1.0) };
        if let Some(known) = self.aspects.get(&[no.0, coords.0, synth, metric as u32])? {
            return Ok(known);
        }
        let heights = variations.heights(parts.face, coords);
        let upem = f64::from(parts.face.record().upem);
        let Shaper { advances, boxes, .. } = self;
        let mut top = |variations: &mut Variations<'b>, c: char, synth: u32| {
            let Some(id) = parts.face.glyph(budget, c)? else { return Ok(None) };
            let Some(outlines) = Outlines::open(budget, parts.face)? else { return Ok(Some(0.0)) };
            let drawn = boxes.trace_box(budget, variations, (parts.face, &outlines), (coords, synth), id)?;
            Ok::<_, Error>(Some(if drawn.is_empty() { 0.0 } else { drawn.y1 * upem }))
        };
        let mut advance = |variations: &mut Variations<'b>, c: char| {
            let Some(id) = parts.face.glyph(budget, c)? else { return Ok(None) };
            Ok::<_, Error>(Some(f64::from(advances.advance_at(budget, variations, &parts, coords, id)?)))
        };
        let units = match metric {
            AdjustMetric::ExHeight => match top(variations, 'x', synth)? {
                Some(top) => top,
                None if heights.x_height > 0 => heights.x_height.into(),
                None => (f64::from(heights.ascent) * 2.0 / 3.0).floor(),
            },
            AdjustMetric::CapHeight if heights.cap_height > 0 => heights.cap_height.into(),
            AdjustMetric::CapHeight => match (top(variations, 'H', 0)?, top(variations, 'O', 0)?) {
                (None, None) => (f64::from(heights.ascent) * 8.0 / 9.0).floor(),
                (h, o) => ((h.unwrap_or(0.0) + o.unwrap_or(0.0)) / 2.0).floor(),
            },
            AdjustMetric::ChWidth => advance(variations, '0')?.unwrap_or(upem / 2.0),
            AdjustMetric::IcWidth => advance(variations, '水')?.unwrap_or(upem),
            AdjustMetric::None | AdjustMetric::IcHeight => upem,
        };
        let aspect = if units > 0.0 && upem > 0.0 { units / upem } else { 1.0 };
        self.aspects.put(aspect)?;
        Ok(aspect)
    }
}
