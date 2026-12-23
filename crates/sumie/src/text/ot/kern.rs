//! OpenType の形の `kern` 表（版 0）：字形の組の間を詰める。Apple の形（版 1.0）は AAT の組版（K）が読む。
//!
//! 副表は形 0（組の表）と形 2（分類の表）だけ。横書きの副表を順に当てて足し、縦書きのものは当てない。「最小の値」「上書き」の旗は
//! 見ずに足す（HarfBuzz と同じ）。
//! 詰める量は 2 つに分け、前の字形の送りと、後ろの字形の送り・ずれに足す（HarfBuzz と同じ）。

use super::Layout;
use super::gdef::SKIP_MARKS;
use super::plan::{FeatureRange, Plan};
use super::table::pay_search;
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
/// 並びと交わる向きの副表が字形を動かしたら、`chain` を呼んで（1 度だけ）、まだ結びのない字形をすぐ前の字形に連ねる：ずれが、次の
/// 字形にも残る。動かしたら真。GPOS の記号やつなぎの結びは残す（この重なりは、HarfBuzz と harfrust でも値が違う。手元の 1,331 書体に
/// 交わる向きの副表はない）。
pub(super) fn apply(
    budget: &Budget<'_>,
    steps: &mut Steps,
    layout: &Layout<'_>,
    (plan, ranges): (&Plan<'_>, &[FeatureRange]),
    glyphs: &[Glyph],
    pos: &mut [GlyphPos],
    mut chain: impl FnMut() -> Result<(), Error>,
) -> Result<bool, Error> {
    let Some(d) = layout.kern else { return Ok(false) };
    let mut moved = false;
    for (coverage, sub) in subtables(d).take(MAX_SUBTABLES) {
        if !steps.take(budget, 1)? {
            break;
        }
        if coverage & HORIZONTAL == 0 {
            continue;
        }
        let cross = coverage & CROSS_STREAM != 0;
        if let Some(pairs) = Pairs::read(sub, coverage >> 8)
            && run_subtable(budget, steps, layout, &pairs, cross, (plan, ranges), glyphs, pos)?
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
    (plan, ranges): (&Plan<'_>, &[FeatureRange]),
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
        let on = plan.feature_value(KERN, ranges, g.source) != 0;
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
    /// 形 2：左右の字形の分類の値（位置の形で書いてある）の和が、値の位置
    Classes { d: &'a [u8], left: &'a [u8], right: &'a [u8], array: usize },
}

impl<'a> Pairs<'a> {
    fn read(d: &'a [u8], format: u16) -> Option<Pairs<'a>> {
        match format {
            0 => Some(Pairs::Sorted(Records::new(d, 14, usize::from(u16_at(d, 6)?), 6))),
            2 => {
                let part = |at: usize| tail(d, usize::from(u16_at(d, at)?));
                Some(Pairs::Classes { d, left: part(8)?, right: part(10)?, array: usize::from(u16_at(d, 12)?) })
            }
            _ => None,
        }
    }

    fn pair_value(&self, budget: &Budget<'_>, a: GlyphId, b: GlyphId) -> Result<i16, Error> {
        let found = match self {
            Pairs::Sorted(pairs) => {
                pay_search(budget, pairs.len())?;
                sorted_pair(pairs, u32::from(a.0) << 16 | u32::from(b.0))
            }
            Pairs::Classes { d, left, right, array } => {
                let at = class(left, a).zip(class(right, b)).map(|(l, r)| l.saturating_add(r));
                at.filter(|at| at >= array).and_then(|at| i16_at(d, at))
            }
        };
        Ok(found.unwrap_or(0))
    }
}

/// 組の並びから、組 `key` の値（同じ組が 2 つあれば、どれか 1 つに決まる）。
fn sorted_pair(pairs: &Records<'_>, key: u32) -> Option<i16> {
    let (mut lo, mut hi) = (0usize, pairs.len());
    while lo < hi {
        let mid = lo.midpoint(hi);
        if u32_at(pairs.get(mid)?, 0)? < key {
            lo = mid.saturating_add(1);
        } else {
            hi = mid;
        }
    }
    let r = pairs.get(lo).filter(|r| u32_at(r, 0) == Some(key))?;
    i16_at(r, 4)
}

/// 形 2 の分類の表での、字形の値（表の範囲の外なら `None`）。
fn class(d: &[u8], g: GlyphId) -> Option<usize> {
    let values = Records::new(d, 4, usize::from(u16_at(d, 2)?), 2);
    u16_at(values.get(usize::from(g.0.checked_sub(u16_at(d, 0)?)?))?, 0).map(usize::from)
}

#[cfg(test)]
mod tests;
