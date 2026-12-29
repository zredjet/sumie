//! `font-size-adjust`：書体の寸法から、文字の大きさに掛ける倍率を決める。
//!
//! 決まりは Chrome 159 の実測（手作りの書体 76 個と、macOS の書体 480 面）：
//!
//! - `ex-height`：字形 `x` の上の端（太字の合成のあと。ほかの寸法は合成に依らない）。`x` がなければ `OS/2` の x の高さ、それもなければ `x` と `o`
//!   の上の端の平均、それもなければ上の高さの 2/3
//! - `cap-height`：`OS/2` の大文字の高さ。なければ `H` と `O` の上の端の平均、それもなければ上の高さの 8/9
//! - 上の端の平均は、`x`・`o`・`H`・`O` のどれかがある書体でだけ見て、ない字は「ない字」の字形で測る。0 なら、平均もないとみる
//! - `ch-width`：`0` の送り（なければ 0.5 em）、`ic-width`：`水` の送り（なければ 1 em）、`ic-height`：1 em（縦の送りの表は読まない）
//! - 0 以下になったら 1 em。表から作る値は、書体の単位に切り捨てる
//!   （macOS の書体で確かめたのは、`OS/2` の負の高さだけ〔Corsiva Hebrew・Raanana〕。`0`・`水` の送りが 0 の書体は、手元の 690 面にない。
//!   `@font-face` で渡した書体では、Chrome は送りが 0 なら倍率を掛けず、負の高さは書いていないとみる：Web フォントの読み方で、対象外）
//! - `font-family` に書いた 2 つ目からの書体は、自分の寸法でなく、主な書体の寸法で決まる
//! - 並びに書いていない代わりの書体は、どれも自分の寸法で決める。ここは Chrome と違える（ADR-258 (15)）：Chrome が自分の寸法で決めるのは、ヒラギノの
//!   ような標準の書体だけで、ほかの代わりの書体（ハングル・簡体字・デーヴァナーガリーなど）は主な書体の寸法で決める
//! - `opsz` と `trak` は、倍率を掛ける前の大きさで決まる（[`super::Shaper`] が `font-size` をそのまま渡す）

use super::{MainFont, SYNTH, Shaper, TextDocs, TextInput, TextItem, TextStyle, single, synth_marks};
use crate::error::Error;
use crate::font::bytes::{i16_at, u16_at};
use crate::font::outline::Outlines;
use crate::font::sfnt::Table;
use crate::font::var::Variations;
use crate::font::{CoordsNo, FaceNo, GlyphId};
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
        let own = self.aspect_of(docs.variations, (item.face, coords, item.marks & SYNTH), metric)?;
        let numbers = docs.book.numbers(input, docs.selector, style)?;
        let font = numbers.font(input, docs.selector, style)?;
        let main = font.main;
        let first = if main == item.face {
            own
        } else {
            let at = self.item_coords((docs.book, docs.variations), input, (main, false), style, &numbers)?;
            let synth = synth_marks(docs.selector.style(main, &font), style);
            self.aspect_of(docs.variations, (main, at, synth), metric)?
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
            aspect = self.aspect_of(docs.variations, (face, coords, synth), metric)?;
            if !style.adjust_from_font {
                scale = f64::from(single(style.adjust)) / aspect;
            }
        }
        Ok(MainFont { face, coords, scale: if scale < MOST { scale } else { MOST }, aspect })
    }

    /// 値の組 `style` の主な書体の、`x` の高さ（1 em に対する比。いつも正）。
    pub(crate) fn ex_height(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
        style: &TextStyle,
    ) -> Result<f64, Error> {
        let numbers = docs.book.numbers(input, docs.selector, style)?;
        let font = numbers.font(input, docs.selector, style)?;
        let coords = self.item_coords((docs.book, docs.variations), input, (font.main, false), style, &numbers)?;
        let synth = synth_marks(docs.selector.style(font.main, &font), style);
        self.aspect_of(docs.variations, (font.main, coords, synth), AdjustMetric::ExHeight)
    }

    /// 書体の寸法（1 em に対する比。いつも正）。
    fn aspect_of(
        &mut self,
        variations: &mut Variations<'b>,
        (no, coords, synth): (FaceNo, CoordsNo, u32),
        metric: AdjustMetric,
    ) -> Result<f64, Error> {
        let budget = self.budget;
        let Some(parts) = self.parts(no)? else { return Ok(1.0) };
        // 合成を見るのは `ex-height` だけ
        let synth = if metric == AdjustMetric::ExHeight { synth } else { 0 };
        if let Some(known) = self.aspects.get(&[no.0, coords.0, synth, metric as u32])? {
            return Ok(known);
        }
        let heights = variations.heights(parts.face, coords);
        // 負の値は、書いていない（0）とみずに、そのまま使う（macOS の Corsiva Hebrew・Raanana など 5 書体。答えは 1 em になる）
        let os2 = parts.face.table(Table::Os2).filter(|d| u16_at(d, 0).is_some_and(|version| version >= 2));
        let below = |at: usize| os2.and_then(|d| i16_at(d, at)).is_some_and(|h| h < 0);
        let written = |height: i32, at: usize| if height == 0 && below(at) { -1 } else { height };
        let (x_height, cap_height) = (written(heights.x_height, 86), written(heights.cap_height, 88));
        let upem = f64::from(parts.face.record().upem);
        let Shaper { advances, boxes, .. } = self;
        let mut top = |variations: &mut Variations<'b>, c: char, synth: u32| {
            let id = parts.face.glyph(budget, c)?.unwrap_or(GlyphId(0));
            let Some(outlines) = Outlines::open(budget, parts.face)? else { return Ok(0.0) };
            let drawn = boxes.trace_box(budget, variations, (parts.face, &outlines), (coords, synth), id)?;
            Ok::<_, Error>(if drawn.is_empty() { 0.0 } else { drawn.y1 * upem })
        };
        let has = |c: char| Ok::<bool, Error>(parts.face.glyph(budget, c)?.is_some());
        // 上の端の平均（どの字もないか 0 なら、上の高さの `share` 倍）
        let mut mean = |variations: &mut Variations<'b>, [a, b]: [char; 2], share: f64| {
            let some = has('x')? || has('o')? || has('H')? || has('O')?;
            let mean = if some { ((top(variations, a, 0)? + top(variations, b, 0)?) / 2.0).floor() } else { 0.0 };
            Ok::<_, Error>(if mean != 0.0 { mean } else { (f64::from(heights.ascent) * share).floor() })
        };
        let mut advance = |variations: &mut Variations<'b>, c: char| {
            let Some(id) = parts.face.glyph(budget, c)? else { return Ok(None) };
            Ok::<_, Error>(Some(f64::from(advances.advance_at(budget, variations, &parts, coords, id)?)))
        };
        let units = match metric {
            AdjustMetric::ExHeight if has('x')? => top(variations, 'x', synth)?,
            AdjustMetric::ExHeight if x_height != 0 => x_height.into(),
            AdjustMetric::ExHeight => mean(variations, ['x', 'o'], 2.0 / 3.0)?,
            AdjustMetric::CapHeight if cap_height != 0 => cap_height.into(),
            AdjustMetric::CapHeight => mean(variations, ['H', 'O'], 8.0 / 9.0)?,
            AdjustMetric::ChWidth => advance(variations, '0')?.unwrap_or(upem / 2.0),
            AdjustMetric::IcWidth => advance(variations, '水')?.unwrap_or(upem),
            AdjustMetric::None | AdjustMetric::IcHeight => upem,
        };
        let aspect = if units > 0.0 && upem > 0.0 { units / upem } else { 1.0 };
        self.aspects.put(aspect)?;
        Ok(aspect)
    }
}
