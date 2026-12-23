//! 仮の組み：1 字に 1 字形（合字・カーニング・約物の詰めなし）。組版の本体（`text::shape`）が入ったら、このファイルごと消して、その
//! `Shaper`・`TextDocs` に替える（口の形は同じ）。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::fallback::{Font, FontSelector};
use crate::font::set::FontSet;
use crate::font::var::Variations;
use crate::font::{CoordsNo, FaceNo};
use crate::mem::MVec;
use crate::text::book::StyleBook;
use crate::text::buffer::GlyphPos;
use crate::text::caps::CapsWay;
use crate::text::input::{AdjustMetric, TextInput, TextStyle};
use crate::text::item::TextItems;
use crate::text::normalize::{Normalizer, Ways, norm_flags};
use crate::text::shaped::{RunGlyph, ShapedRun, ShapedText, glyph_flags, marks};
use crate::unicode::{Category, props};

/// 文書に 1 つの相手。
pub(super) struct TextDocs<'r, 'a, 'b> {
    pub(super) selector: &'r mut FontSelector<'a, 'b>,
    pub(super) book: &'r mut StyleBook<'b>,
    pub(super) variations: &'r mut Variations<'b>,
}

/// 値の組の、主な書体（外接矩形の高さを決める）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MainFont {
    pub(super) face: FaceNo,
    pub(super) coords: CoordsNo,
    /// 文字の大きさに掛ける倍率（`font-size-adjust`）
    pub(super) scale: f64,
    /// `font-size-adjust` の計量の、1 em に対する値（計量がなければ 1）
    pub(super) aspect: f64,
}

/// 仮の組み手。
pub(super) struct Shaper<'a, 'b> {
    budget: &'b Budget<'b>,
    set: &'a FontSet,
    normalizer: Normalizer<'a, 'b>,
}

impl<'a, 'b> Shaper<'a, 'b> {
    pub(super) fn new(budget: &'b Budget<'b>, set: &'a FontSet) -> Shaper<'a, 'b> {
        Shaper { budget, set, normalizer: Normalizer::new(budget, set) }
    }

    /// `text` 1 つ分を組む。
    pub(super) fn shape_text(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
    ) -> Result<ShapedText<'b>, Error> {
        let budget = self.budget;
        let mut out = ShapedText { runs: MVec::new(budget), glyphs: MVec::new(budget) };
        let mut norm = MVec::new(budget);
        let items = TextItems::new(budget, input, self.set, docs.selector, docs.book, |_| Ok(CapsWay::Synthetic))?;
        let place = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        for item in items.items.as_slice() {
            budget.spend(cost::ITEM)?;
            let (Some(style), Some(face)) = (input.style(item.style), self.set.face(item.face)) else { continue };
            let numbers = docs.book.numbers(input, docs.selector, style)?;
            let spec = input.spec(style, numbers.fallback);
            let coords = docs.variations.locate(item.face, face, &spec, item.substitute)?;
            norm.clear();
            // 隣のまとまりの字も入る：番号が `item.chars` の外なら捨てる
            let _ = items.normalize(input, item, Ways { aat: false, thai: true }, &mut self.normalizer, &mut norm)?;
            let from = place(out.glyphs.len())?;
            for n in norm.as_slice() {
                budget.spend(cost::OP_STEP)?;
                if !(item.chars.from..item.chars.to).contains(&n.cluster) {
                    continue;
                }
                let hidden = n.flags & norm_flags::HIDDEN != 0;
                let mark = matches!(props(n.c).category(), Category::Mn | Category::Me);
                let wide = if hidden || mark { None } else { docs.variations.glyph_advance(face, coords, n.glyph)? };
                let missing = if n.flags & norm_flags::MISSING != 0 { glyph_flags::MISSING } else { 0 };
                let blank = if hidden || n.flags & norm_flags::STAND_IN != 0 { glyph_flags::BLANK } else { 0 };
                out.glyphs.push(RunGlyph {
                    id: n.glyph,
                    flags: missing | blank,
                    cluster: n.cluster,
                    source: n.source,
                    pos: GlyphPos { x_advance: wide.unwrap_or(0), ..GlyphPos::default() },
                    tracks: 0,
                })?;
            }
            out.runs.push(ShapedRun {
                chars: item.chars,
                glyphs: crate::text::input::TextRange { from, to: place(out.glyphs.len())? },
                face: item.face,
                coords,
                style: item.style,
                marks: item.marks,
                em: u32::from(face.record().upem),
                pad: 0,
                scale: if item.marks & marks::SMALL != 0 { 0.7 } else { 1.0 },
                track: 0.0,
            })?;
        }
        Ok(out)
    }

    /// 値の組の、主な書体。
    pub(super) fn main_font(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
        style: &TextStyle,
    ) -> Result<MainFont, Error> {
        let numbers = docs.book.numbers(input, docs.selector, style)?;
        let Font { main, .. } = numbers.font(input, docs.selector, style)?;
        let coords = match self.set.face(main) {
            Some(face) => docs.variations.locate(main, face, &input.spec(style, numbers.fallback), false)?,
            None => CoordsNo(0),
        };
        let aspect = match self.set.face(main).filter(|_| style.adjust_metric != AdjustMetric::None) {
            Some(face) => {
                f64::from(docs.variations.heights(face, coords).x_height) / f64::from(face.record().upem.max(1))
            }
            None => 1.0,
        };
        let scaled = style.adjust_metric != AdjustMetric::None && !style.adjust_from_font && aspect > 0.0;
        Ok(MainFont { face: main, coords, scale: if scaled { style.adjust / aspect } else { 1.0 }, aspect })
    }
}
