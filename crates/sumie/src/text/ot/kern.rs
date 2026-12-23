//! OpenType の形の `kern` 表（版 0）：字形の組の間を詰める。Apple の形（版 1.0）は AAT の組版（K）が読む。
//!
//! 副表は形 0（組の表）・形 2（行と列の表）・形 3（行と列の、値の番号の表。OpenType の仕様にはないが、HarfBuzz は当てる）。横書きの副表を
//! 順に当てて足し、縦書きのものは当てない。「最小の値」「上書き」の旗は見ずに足す（HarfBuzz と同じ）。形 1（状態機械）は当てない：HarfBuzz は
//! 版 0 でも当てるが、仕様になく、手元の 1,676 書体にもない。
//! 長さや数の欄が中身より大きい表でも、読める所を当てる（形 3 は、切れた副表だけを当てない。HarfBuzz は `kern` 表を丸ごと使わない）。
//! 詰める量は 2 つに分け、前の字形の送りと、後ろの字形の送り・ずれに足す（HarfBuzz と同じ）。

use super::Layout;
use super::gdef::SKIP_MARKS;
use super::plan::{FeatureRange, FontFeature, Plan, value_at};
use super::table::find_record;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, i16_at, tail, u16_at, u32_at};
use crate::font::sfnt::Tag;
use crate::text::buffer::{Glyph, GlyphPos, IGNORABLE};
use crate::text::steps::Steps;

/// 見る副表の数の頭打ち（版に入る定数。実際の書体は数個）。
const MAX_SUBTABLES: usize = 64;

const KERN: Tag = Tag(*b"kern");
/// 副表の旗（下の 8 桁）：横書き・並びと交わる向き。
const HORIZONTAL: u16 = 1;
const CROSS_STREAM: u16 = 4;

/// OpenType の形か。
pub(super) fn is_open_type(d: &[u8]) -> bool {
    u16_at(d, 0) == Some(0)
}

/// 副表 1 つ：旗と形（上の 8 桁）・頭からの中身。
type Subtable<'a> = (u16, &'a [u8]);

/// 横書きの副表を順に。
fn subtables(d: &[u8]) -> impl Iterator<Item = Subtable<'_>> {
    let count = u16_at(d, 2).unwrap_or(0);
    let mut at = Some(4usize);
    // 手間：回す側が 1 つずつ（どれも `MAX_SUBTABLES` まで）
    (1..=count).map_while(move |i| {
        let from = at?;
        let rest = tail(d, from)?;
        let (length, coverage) = (usize::from(u16_at(rest, 2)?), u16_at(rest, 4)?);
        // 長さ 0 の副表の後ろへは進めない
        at = if length == 0 { None } else { from.checked_add(length) };
        // 長さの欄は 2 バイトなので、大きな副表では桁が落ちる：最後の副表は、表の終わりまでとみなす
        Some((coverage, if i == count { rest } else { rest.get(..length).unwrap_or(rest) }))
    })
}

/// 並びと交わる向きに動かす副表があるか。縦の並びの副表も数える（当てない副表でも、あれば記号をずらさない。HarfBuzz を動かした
/// 結果と同じ）。副表は多くて数個で、壊れた表でも 6 バイトずつ離れているとは限らないので、見る数を限る。
pub(super) fn has_cross_stream(budget: &Budget<'_>, d: &[u8]) -> Result<bool, Error> {
    for (coverage, _) in subtables(d).take(MAX_SUBTABLES) {
        budget.spend(cost::SHAPE_LIGHT)?;
        if coverage & CROSS_STREAM != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `kern` 表を当てる。計画の feature `kern` の値が 0 の字は詰めない。1 歩は、副表 1 つに
/// 入る・副表 1 つごとに字形 1 つを見る（組を引くのを含む。大きな表の探索の手間は別に払う）。
///
/// 並びと交わる向きの副表は、`cross` のときだけ当てる。字形を動かしたら、`chain` を呼んで（1 度だけ）、どの字形もすぐ前の字形に
/// 連ねる：ずれが、次の字形にも残る。動かしたら真。
#[allow(clippy::too_many_arguments, reason = "表を当てる仕事の、読むものと書くもの")]
pub(super) fn apply(
    budget: &Budget<'_>,
    steps: &mut Steps,
    layout: &Layout<'_>,
    (plan, ranges): (&Plan<'_>, &[FeatureRange]),
    cross: bool,
    glyphs: &[Glyph],
    pos: &mut [GlyphPos],
    mut chain: impl FnMut() -> Result<(), Error>,
) -> Result<bool, Error> {
    let Some(d) = layout.kern else { return Ok(false) };
    let wanted = plan.feature(budget, KERN)?;
    let mut moved = false;
    for (coverage, sub) in subtables(d).take(MAX_SUBTABLES) {
        if !steps.take(budget, 1)? {
            break;
        }
        let across = coverage & CROSS_STREAM != 0;
        if coverage & HORIZONTAL == 0 || across && !cross {
            continue;
        }
        if let Some(pairs) = Pairs::read(sub, coverage >> 8)
            && run_subtable(budget, steps, layout, &pairs, across, (wanted, ranges), glyphs, pos)?
            && !moved
        {
            moved = true;
            chain()?;
        }
    }
    Ok(moved)
}

#[allow(clippy::too_many_arguments, reason = "副表 1 つを当てる仕事の、読むものと書くもの")]
fn run_subtable(
    budget: &Budget<'_>,
    steps: &mut Steps,
    layout: &Layout<'_>,
    pairs: &Pairs<'_>,
    cross: bool,
    (wanted, ranges): (Option<FontFeature>, &[FeatureRange]),
    glyphs: &[Glyph],
    pos: &mut [GlyphPos],
) -> Result<bool, Error> {
    let mut moved = false;
    // 前の字形：値が 0 でない、組の 1 つ目になる字形
    let mut before: Option<(usize, GlyphId)> = None;
    for (k, g) in glyphs.iter().enumerate() {
        if !steps.take(budget, 1)? {
            break;
        }
        // 結合の記号と見えない字は、組の 2 つ目にならない（並びの頭か、`kern` を切った字のすぐ後なら、1 つ目にはなる）
        if before.is_some() && (g.flags & IGNORABLE != 0 || layout.gdef.skips(budget, SKIP_MARKS, g)?) {
            continue;
        }
        let on = wanted.map_or(Ok(0), |f| value_at(budget, &f, ranges, g.source))? != 0;
        if let Some((i, first)) = before.filter(|_| on) {
            let value = i32::from(pairs.pair_value(budget, first, g.id)?);
            let half = value >> 1;
            if cross {
                if let Some(p) = pos.get_mut(k).filter(|_| value != 0) {
                    p.y_offset = value;
                    moved = true;
                }
            } else {
                let rest = value.saturating_sub(half);
                if let Some(p) = pos.get_mut(i) {
                    p.x_advance = p.x_advance.saturating_add(half);
                }
                if let Some(p) = pos.get_mut(k) {
                    p.x_advance = p.x_advance.saturating_add(rest);
                    p.x_offset = p.x_offset.saturating_add(rest);
                }
            }
        }
        before = on.then_some((k, g.id));
    }
    Ok(moved)
}

/// 副表 1 つの、組の値の引き方。
enum Pairs<'a> {
    /// 形 0：組（2 つの字形の番号）の順に並ぶ、組と値
    Sorted(Records<'a>),
    /// 形 2：左右の字形の値の和が、副表の頭からの、組の値の位置。値の並びは `array` から
    Classes { d: &'a [u8], left: &'a [u8], right: &'a [u8], array: usize },
    /// 形 3：字形ごとの左右の分類（1 バイトずつ。書いていない字形は 0）と、分類の組ごとの、値の番号
    Indexed { values: Records<'a>, left: &'a [u8], right: &'a [u8], index: &'a [u8], columns: usize },
}

impl<'a> Pairs<'a> {
    fn read(d: &'a [u8], format: u16) -> Option<Pairs<'a>> {
        match format {
            0 => Some(Pairs::Sorted(Records::new(d, 14, usize::from(u16_at(d, 6)?), 6))),
            2 => {
                let part = |at: usize| tail(d, usize::from(u16_at(d, at)?));
                Some(Pairs::Classes { d, left: part(8)?, right: part(10)?, array: usize::from(u16_at(d, 12)?) })
            }
            3 => {
                // 字形の数が 0 の副表は使わない（HarfBuzz を動かした結果と同じ）
                let glyphs = usize::from(u16_at(d, 6).filter(|&n| n > 0)?);
                let count = |at: usize| d.get(at).map(|&n| usize::from(n));
                let (own, rows, columns) = (count(8)?, count(9)?, count(10)?);
                let values = Records::new(d, 12, own, 2);
                // 途中で切れた副表は使わない
                let (left, rest) = tail(d, own.checked_mul(2)?.checked_add(12)?)?.split_at_checked(glyphs)?;
                let (right, rest) = rest.split_at_checked(glyphs)?;
                Some(Pairs::Indexed { values, left, right, index: rest.get(..rows.checked_mul(columns)?)?, columns })
            }
            _ => None,
        }
    }

    fn pair_value(&self, budget: &Budget<'_>, a: GlyphId, b: GlyphId) -> Result<i16, Error> {
        let found = match self {
            Pairs::Sorted(pairs) => sorted_pair(budget, pairs, u32::from(a.0) << 16 | u32::from(b.0))?,
            Pairs::Classes { d, left, right, array } => {
                class_pair(left, a).zip(class_pair(right, b)).and_then(|(l, r)| {
                    // 値の並びの始めから数えて奇数の位置なら、1 つ前の値（HarfBuzz を動かした結果と同じ。AAT の `kern` の形 2 も）
                    let from = l.checked_add(r)?.checked_sub(*array)?;
                    i16_at(d, array.checked_add(from & !1)?)
                })
            }
            Pairs::Indexed { values, left, right, index, columns } => {
                let class = |d: &[u8], g: GlyphId| d.get(usize::from(g.0)).map_or(0, |&c| usize::from(c));
                let (row, column) = (class(left, a), class(right, b));
                let at = row.checked_mul(*columns).filter(|_| column < *columns).and_then(|at| at.checked_add(column));
                at.and_then(|at| index.get(at)).and_then(|&k| i16_at(values.get(k.into())?, 0))
            }
        };
        Ok(found.unwrap_or(0))
    }
}

/// 組の並びから、組 `key` の値。
fn sorted_pair(budget: &Budget<'_>, pairs: &Records<'_>, key: u32) -> Result<Option<i16>, Error> {
    let i = find_record(budget, pairs, |r| Some(key.cmp(&u32_at(r, 0)?)))?;
    Ok(i.and_then(|i| i16_at(pairs.get(i)?, 4)))
}

/// 形 2 の片側の表での、字形の値。表の範囲の外の字形と、値が 1 の字形は `None`（その組は動かさない。HarfBuzz を動かした結果と同じ）。
fn class_pair(d: &[u8], g: GlyphId) -> Option<usize> {
    let values = Records::new(d, 4, usize::from(u16_at(d, 2)?), 2);
    let value = u16_at(values.get(usize::from(g.0.checked_sub(u16_at(d, 0)?)?))?, 0)?;
    (value != 1).then_some(usize::from(value))
}

#[cfg(test)]
mod tests;
