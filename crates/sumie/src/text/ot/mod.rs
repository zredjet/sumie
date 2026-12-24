//! OpenType の組版：GDEF・GSUB・GPOS と、OpenType の形の `kern`（architecture.md §7.2）。
//!
//! H が使う順：
//! 1. [`Layout::for_face`]（書体ごと）→ [`Plan::new`]（書体・文字の種類・言語・feature の組・座標ごと。覚えてよい）
//! 2. 区切りごとに、歩数の持ち分から [`Plan::steps`] を引く（計画を作ったときも、覚えに当たったときも）
//! 3. 字形の並びを作り、[`Layout::classify`] で分類の旗を付ける
//! 4. [`gsub::substitute`] → 送りを入れた位置を作る → [`gpos::Placing`]：`place` → この区切りで当てた GPOS に
//!    `kern` がなければ `kern`（GPOS を当てない区切りでは、`place` を呼ばず、書体の GPOS に `kern` があっても呼ぶ） → [`gpos::drop_marks`] → `drop_hidden`（見えない字の送りと横のずれを 0 に）→ `finish`。文字の種類によっては、
//!    `drop_marks` を `place` の前に呼ぶ（[`gpos::MarkWidths`]）。`trak` は、ここでは送りに足さない（`text::shaped` の `RunGlyph::tracks`）
//!
//! 方式の選び方・既定の feature の組・字の正規化・見えない字の扱いは H が決め、ここは渡されたとおりに当てる。どの段も、歩数か字形の
//! 数の頭打ちに当たれば、そこまでの字形と位置で終わる。横書きだけを作る（縦書きは M6 の単位 V1）。右から左では、4 の `place` のあとで並びを裏返す
//! （[`gpos`] の頭の注）。

mod context;
pub(crate) mod gdef;
pub(crate) mod gpos;
pub(crate) mod gsub;
mod kern;
pub(crate) mod plan;
mod table;
mod variations;

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::basic::Face;
use crate::font::bytes::u16_at;
use crate::font::sfnt::{Table, Tag};
use crate::text::buffer::{Glyph, IGNORABLE};
use gdef::{BASE, Combining, Gdef, MARK};
use plan::Side;
use table::LayoutTable;

/// 書体 1 つの、組版の表（借りるだけ）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Layout<'a> {
    gdef: Gdef<'a>,
    tables: [Option<LayoutTable<'a>>; 2],
    kern: Option<&'a [u8]>,
    /// 並びと交わる向きの `kern` の副表があるか
    crosses: bool,
}

/// 結合の記号ではない字のうち、壊れた GDEF を見分けるのに見るもの：引用符・Ƃ・ː（長音の印）・༼（チベット文字のかっこ）（版に入る）。
/// 順に Times New Roman・Courier New・Tahoma・Microsoft Himalaya で当たる。ˊ（U+02CA）などは使えない：結合の記号（U+0301）と同じ字形を割り当てた、壊れていない書体がある（Reggae One・
/// Kiwi Maru など）。
const NEVER_MARKS: [char; 4] = ['"', '\u{182}', '\u{2d0}', '\u{f3c}'];

impl<'a> Layout<'a> {
    /// 決まった字（[`NEVER_MARKS`]）の字形を結合の記号に分類する GDEF は、壊れたものとして読まない（macOS では、
    /// Times New Roman の斜体・Courier New の立体・Tahoma の 6 書体。読むと、その字の送りが 0 になる。Chrome と HarfBuzz も、これらの
    /// 書体の GDEF を使わない。手元の約 6,300 書体で当たるのは、これらと Microsoft Himalaya だけ）。
    pub(crate) fn for_face(face: &Face<'a>, budget: &Budget<'_>) -> Result<Layout<'a>, Error> {
        let read = |t: Table| face.table(t);
        let mut gdef = read(Table::Gdef).map(Gdef::read).unwrap_or_default();
        // 手間：決まった数（`glyph` と `class_flag` が払う）
        for c in NEVER_MARKS {
            if gdef.has_classes()
                && let Some(g) = face.glyph(budget, c)?
                && gdef.class_flag(budget, g)? == MARK
            {
                gdef = Gdef::default();
            }
        }
        let tables = [Table::Gsub, Table::Gpos].map(|t| read(t).and_then(LayoutTable::read));
        let kern = read(Table::Kern).filter(|d| kern::is_open_type(d));
        let crosses = kern.map_or(Ok(false), |d| kern::has_cross_stream(budget, d))?;
        Ok(Layout { gdef, tables, kern, crosses })
    }

    fn side_table(&self, side: Side) -> Option<LayoutTable<'a>> {
        self.tables.get(side as usize).copied().flatten()
    }

    /// GSUB か GPOS を持つか（H が組版の方式を選ぶのに見る）。
    pub(crate) fn has(&self, side: Side) -> bool {
        self.side_table(side).is_some()
    }

    /// GSUB か GPOS で、文字の種類の名前 `scripts` から選ばれる名前（書体に名前が 1 つも当たらなければ、代わりに試す `DFLT` など。それもなければ
    /// `None`）。
    pub(crate) fn chosen_script(&self, budget: &Budget<'_>, side: Side, scripts: &[Tag]) -> Result<Option<Tag>, Error> {
        self.side_table(side).map_or(Ok(None), |t| t.chosen(budget, scripts))
    }

    /// `scripts` から選ばれる文字の種類の、`langs` から選ばれる言語の系（空なら既定の系）に、名前 `wanted` の feature があるか（`found` の同じ
    /// 番目を立てる）。
    pub(crate) fn find_features(
        &self,
        budget: &Budget<'_>,
        side: Side,
        (scripts, langs): (&[Tag], &[Tag]),
        wanted: &[Tag],
        found: &mut [bool],
    ) -> Result<(), Error> {
        let Some(table) = self.side_table(side) else { return Ok(()) };
        let Some(script) = table.script(budget, scripts)? else { return Ok(()) };
        let Some(lang) = LayoutTable::lang_sys(budget, script, langs)? else { return Ok(()) };
        for r in 0..lang.features.len() {
            budget.spend(cost::OP_STEP.saturating_mul(2))?;
            let tag = lang.features.get(r).and_then(|r| u16_at(r, 0)).and_then(|i| table.feature_tag(i));
            // 手間：`wanted` は決まった短い並び
            for (w, f) in wanted.iter().zip(found.iter_mut()) {
                *f |= tag == Some(*w);
            }
        }
        Ok(())
    }

    /// 記号の位置を決めうる表（GPOS か、並びと交わる向きの `kern`）があるか。`gpos` は、この区切りで GPOS を当てるか（書体が持っていても、
    /// H が当てないと決める区切りがある）。`kern` は、この区切りの文字の種類と GSUB で選ばれた名前が `kern` 表を許すか
    /// （architecture.md §7.1。タイなどでは許さない。feature の値は見ない）。Apple の形の `kern` の交わる向きの副表は、HarfBuzz は数えるが、
    /// ここでは見ない（`text::shape` の `FaceParts::places_marks` が合わせる）。なければ、もとの字が結合の記号なら、GDEF の分類によらず
    /// 送りを 0 にし、その分だけ左へずらす（[`gpos::drop_marks`]）。
    pub(crate) fn places_marks(&self, gpos: bool, kern: bool) -> bool {
        gpos && self.has(Side::Gpos) || kern && self.crosses
    }

    /// 組む前の字形に、分類の旗を付ける（見えない字の旗を付けたあとに呼ぶ）。`combining` は、もとの字の記号の種類
    /// （[`Combining::of`]）。GDEF に字形の分類がなければ、送りのない記号で、見えない字でないものを記号とする。
    pub(crate) fn classify(&self, budget: &Budget<'_>, g: &mut Glyph, combining: Combining) -> Result<(), Error> {
        let class = if self.gdef.has_classes() {
            self.gdef.class_flag(budget, g.id)?
        } else if combining == Combining::Spaceless && g.flags & IGNORABLE == 0 {
            MARK
        } else {
            BASE
        };
        g.flags = gdef::with_class(g.flags, class) | combining as u16;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
