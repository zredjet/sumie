//! GDEF：字形の分類・結合の記号の分類と組・可変の差分の置き場（OpenType の「GDEF」の章）と、lookup の旗で飛ばす字形。
//!
//! 分類は字形の旗（[`BASE`]・[`LIGATURE`]・[`MARK`]）に写して持つ。GDEF に字形の分類がない書体では、組む前に H が字の種類から付けた旗
//! （結合の記号なら [`MARK`]）を、置き換えのたびに仕様の決めで引き継ぐ。

use super::table::{IGNORE_MARKS, LookupProps, cover_index, glyph_class, sub, sub32};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::bytes::{Records, offset32_at, tail, u16_at};
use crate::font::varstore::{MAX_REGIONS, VarStore};
use crate::font::{Coord, GlyphId};
use crate::mem::MVec;
use crate::text::buffer::Glyph;
use crate::unicode::Category;

/// 字形の旗（[`Glyph::flags`]。下の 4 つの桁は `buffer` のもの）：基本の字形・合字・結合の記号（GDEF の分類の 1・2・3）。
pub(crate) const BASE: u16 = 0x10;
pub(crate) const LIGATURE: u16 = 0x20;
pub(crate) const MARK: u16 = 0x40;
const CLASSES: u16 = BASE | LIGATURE | MARK;
/// 1 → 多の置き換えで作った字形。
pub(super) const MULTIPLIED: u16 = 0x80;
/// もとの字が送りのない結合の記号（分類と違い、置き換えても変わらない。ほかの字と合字にまとめたときだけ外す：合字は字とみなす）。
/// 位置を決める表のない書体で、送りを 0 にするかに使う。
pub(super) const COMBINING: u16 = 0x100;
/// もとの字が、送りのある記号か囲む記号（合字にまとめても外さない）。
pub(super) const SPACING: u16 = 0x200;

/// もとの字の、結合の記号としての種類（値は旗の桁）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub(crate) enum Combining {
    /// 結合の記号でない
    No = 0,
    /// 送りのない記号（一般カテゴリ Mn）
    Spaceless = COMBINING,
    /// 送りのある記号と囲む記号（Mc・Me）：自分は送りを残すが、続く記号を重ねる字にはならない
    Spacing = SPACING,
}

impl Combining {
    /// 一般カテゴリ `category` の字の種類。前の字と組になる異体字セレクタ（U+FE00〜FE0F・U+E0100〜E01EF）は、Mn でも [`Combining::No`]
    /// とする：並びの始めのものと、組のすぐ後ろに続くセレクタだけが Mn のまま（`hb-shape` 15.2.0 の動き）。
    #[allow(dead_code, reason = "H が Layout::classify に渡す")]
    pub(crate) fn of(category: Category) -> Combining {
        match category {
            Category::Mn => Combining::Spaceless,
            Category::Mc | Category::Me => Combining::Spacing,
            _ => Combining::No,
        }
    }
}

/// GDEF の表。
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Gdef<'a> {
    classes: Option<&'a [u8]>,
    mark_classes: Option<&'a [u8]>,
    mark_sets: Option<&'a [u8]>,
    store: Option<(VarStore<'a>, &'a [u8])>,
}

impl<'a> Gdef<'a> {
    pub(super) fn read(d: &'a [u8]) -> Gdef<'a> {
        if u16_at(d, 0) != Some(1) {
            return Gdef::default();
        }
        let minor = u16_at(d, 2).unwrap_or(0);
        let store = sub32(d, 14).filter(|_| minor >= 3).and_then(|s| Some((VarStore::read(s)?, s)));
        let classes = sub(d, 4);
        Gdef {
            classes,
            // 字形の分類がなければ、記号の分類も使わない（HarfBuzz と同じ）
            mark_classes: classes.and_then(|_| sub(d, 10)),
            mark_sets: sub(d, 12).filter(|s| minor >= 2 && u16_at(s, 0) == Some(1)),
            store,
        }
    }

    /// 字形の分類を持つか。
    pub(super) fn has_classes(&self) -> bool {
        self.classes.is_some()
    }

    /// 字形 `id` の分類の旗（分類がない・知らない分類なら 0）。
    pub(super) fn class_flag(&self, budget: &Budget<'_>, id: GlyphId) -> Result<u16, Error> {
        Ok(match self.classes.map_or(Ok(0), |d| glyph_class(budget, d, id))? {
            1 => BASE,
            2 => LIGATURE,
            3 => MARK,
            _ => 0,
        })
    }

    /// 結合の記号の組 `set` に入る字形か（組が GDEF になければ `None`。中身のない組には、どれも入らない）。
    fn in_mark_set(&self, budget: &Budget<'_>, set: u16, id: GlyphId) -> Result<Option<bool>, Error> {
        let Some(d) = self.mark_sets else { return Ok(None) };
        let Some(count) = u16_at(d, 2).filter(|&n| set < n) else { return Ok(None) };
        let sets = Records::new(d, 4, usize::from(count), 4);
        let cover = sets.get(usize::from(set)).and_then(|r| tail(d, offset32_at(r, 0)?));
        Ok(Some(cover.map_or(Ok(None), |c| cover_index(budget, c, id))?.is_some()))
    }

    /// 旗 `props` の lookup が飛ばす字形か。飛ばす字形の種類は旗の桁（2・4・8）が分類の順に並ぶ。
    pub(super) fn skips(&self, budget: &Budget<'_>, props: LookupProps, g: &Glyph) -> Result<bool, Error> {
        let kinds = (props.flag & 0xe) << 3;
        if g.flags & kinds & CLASSES != 0 {
            return Ok(true);
        }
        if g.flags & MARK == 0 {
            return Ok(false);
        }
        // GDEF にない組を指す旗は、ないものとみる（HarfBuzz・Chrome と同じ。harfrust は記号を全部飛ばす）
        if let Some(set) = props.filter
            && let Some(inside) = self.in_mark_set(budget, set, g.id)?
        {
            return Ok(!inside);
        }
        // 上の 8 桁は、残す記号の分類（0 なら分類で飛ばさない）
        let wanted = props.flag >> 8;
        Ok(wanted != 0 && self.mark_classes.map_or(Ok(0), |d| glyph_class(budget, d, g.id))? != wanted)
    }

    /// 可変の差分を足すための、領域の重み（置き場がないか、座標がすべて既定なら空）。
    pub(super) fn region_weights<'b>(&self, budget: &'b Budget<'b>, coords: &[Coord]) -> Result<MVec<'b, i32>, Error> {
        match self.store {
            // 手間：軸の数（`fvar` は 64 まで）
            Some((store, _)) if coords.iter().any(|c| c.0 != 0) => store.scalars(budget, coords),
            _ => Ok(MVec::new(budget)),
        }
    }

    /// 番号の指す差分（16.16）と、掛けて足した列の数（歩に数える）。
    pub(super) fn store_delta(
        &self,
        budget: &Budget<'_>,
        (outer, inner): (u16, u16),
        scalars: &[i32],
    ) -> Result<(i64, u64), Error> {
        let Some((store, d)) = self.store else { return Ok((0, 0)) };
        budget.spend(cost::OP_STEP)?;
        let columns = delta_columns(d, outer, inner);
        Ok((store.delta(budget, outer, inner, scalars)?, columns))
    }
}

/// 差分の置き場 `d` で、番号の指す行を読むときに掛ける列の数。[`VarStore::delta`] が行を読まずに 0 を返す番号（表の外・位置が 0・
/// 数の合わない表）では 0。行だけが表の終わりで切れていれば、差分は 0 でも列の数を返す（数えすぎる側）。
fn delta_columns(d: &[u8], outer: u16, inner: u16) -> u64 {
    let items = Records::new(d, 8, u16_at(d, 6).map_or(0, usize::from), 4);
    let Some(item) = items.get(usize::from(outer)).and_then(|r| tail(d, offset32_at(r, 0)?)) else { return 0 };
    let (Some(rows), Some(words), Some(n)) = (u16_at(item, 0), u16_at(item, 2), u16_at(item, 4)) else { return 0 };
    if words & 0x7fff > n || usize::from(n) > MAX_REGIONS || inner >= rows { 0 } else { u64::from(n) }
}

/// 置き換えた字形の旗：GDEF に分類があればその字形の分類、なければ `guess`（0 なら、もとの旗のまま）。
pub(super) fn reclassed(
    budget: &Budget<'_>,
    gdef: &Gdef<'_>,
    flags: u16,
    id: GlyphId,
    guess: u16,
) -> Result<u16, Error> {
    let class = if gdef.has_classes() {
        gdef.class_flag(budget, id)?
    } else if guess != 0 {
        guess
    } else {
        flags & CLASSES
    };
    Ok(with_class(flags & !crate::text::buffer::IGNORABLE, class))
}

/// 旗 `flags` の、分類の桁だけを `class` に替える。
pub(super) fn with_class(flags: u16, class: u16) -> u16 {
    flags & !CLASSES | class
}

/// 結合の記号だけを飛ばす lookup の旗（結合の記号が付く相手を探すとき）。
pub(super) const SKIP_MARKS: LookupProps = LookupProps { flag: IGNORE_MARKS, filter: None };

#[cfg(test)]
mod tests;
