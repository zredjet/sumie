//! 可変の条件で feature の表を差し替える（OpenType の FeatureVariations）。正規化した座標が条件の組に合う最初の行の、差し替えの表を
//! 使う。知らない形の条件は、合わないとみなす。

use super::table::{pointed32, search};
use crate::budget::Budget;
use crate::error::Error;
use crate::font::Coord;
use crate::font::bytes::{Records, i16_at, u16_at, u32_at};
use crate::text::steps::Steps;

/// 座標に合う差し替えの表。行 1 つ・条件 1 つを見るのは 1 歩ずつ。歩数が尽きても `None`（呼び手が `Steps` で見分ける）。
pub(super) fn select<'a>(
    budget: &Budget<'_>,
    steps: &mut Steps,
    d: &'a [u8],
    coords: &[Coord],
) -> Result<Option<Substitution<'a>>, Error> {
    if u16_at(d, 0) != Some(1) {
        return Ok(None);
    }
    let count = u32_at(d, 4).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    let rows = Records::new(d, 8, count, 8);
    for i in 0..rows.len() {
        let Some(row) = rows.get(i) else { break };
        if !steps.take(budget, 1)? {
            return Ok(None);
        }
        // 条件の組の位置が 0（ない）なら、いつも合う
        let fits = match u32_at(row, 0) {
            Some(0) => true,
            _ => match pointed32(d, row, 0) {
                Some(set) => conditions_met(budget, steps, set, coords)?,
                None => false,
            },
        };
        if fits {
            return Ok(pointed32(d, row, 4).and_then(Substitution::read));
        }
    }
    Ok(None)
}

/// 条件の組 `set` の条件が、座標ですべて成り立つか（条件がなければ成り立つ。途中で切れた組は成り立たない）。
fn conditions_met(budget: &Budget<'_>, steps: &mut Steps, set: &[u8], coords: &[Coord]) -> Result<bool, Error> {
    let Some(count) = u16_at(set, 0).map(usize::from) else { return Ok(false) };
    let conditions = Records::new(set, 2, count, 4);
    for k in 0..conditions.len() {
        if !steps.take(budget, 1)? {
            return Ok(false);
        }
        let Some(c) = conditions.get(k).and_then(|r| pointed32(set, r, 0)) else { return Ok(false) };
        let (Some(1), Some(axis), Some(min), Some(max)) = (u16_at(c, 0), u16_at(c, 2), i16_at(c, 4), i16_at(c, 6))
        else {
            return Ok(false);
        };
        let at = coords.get(usize::from(axis)).map_or(0, |c| c.0);
        if at < min || max < at {
            return Ok(false);
        }
    }
    Ok(conditions.len() == count)
}

/// 差し替えの表（feature の番号の順に、差し替える先の表の位置）。
#[derive(Debug, Clone, Copy)]
pub(super) struct Substitution<'a> {
    d: &'a [u8],
    rows: Records<'a>,
}

impl<'a> Substitution<'a> {
    fn read(d: &'a [u8]) -> Option<Substitution<'a>> {
        if u16_at(d, 0)? != 1 {
            return None;
        }
        Some(Substitution { d, rows: Records::new(d, 6, usize::from(u16_at(d, 4)?), 6) })
    }

    /// `i` 番目の feature の、差し替えた表（差し替えなければ `None`）。同じ番号が 2 つあれば、初めのもの（`hb-shape` 15.2.0 と同じ）。
    pub(super) fn feature(&self, budget: &Budget<'_>, i: u16) -> Result<Option<&'a [u8]>, Error> {
        let number = |k| self.rows.get(k).and_then(|r| u16_at(r, 0));
        let k = search(budget, self.rows.len(), |k| number(k).is_some_and(|v| v < i))?;
        Ok(self.rows.get(k).filter(|_| number(k) == Some(i)).and_then(|r| pointed32(self.d, r, 2)))
    }
}

#[cfg(test)]
mod tests;
