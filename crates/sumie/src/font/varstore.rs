//! 可変の差分の置き場（OpenType の Item Variation Store）。`GDEF`（O）・`HVAR`・`MVAR`（V）が同じ形を持つ。
//!
//! - 座標は正規化した F2DOT14（[`Coord`]）、領域の重みと差分は 16.16 の整数で計算する（どのターゲットでも同じ）。
//!   重みは軸ごとに、割り算と積で 1 度ずつ四捨五入する。差分を書体の単位の整数にする丸めは [`round_delta`] の 1 か所
//! - 領域の重みは座標だけで決まるので、座標ごとに 1 度だけ求めて（[`VarStore::scalars`]）使い回す
//! - 壊れた所は差分 0（表の外を指す番号・数の嘘・NULL の位置）。軸か領域の数が頭打ちを超えた置き場は、ないものとして扱う。列の
//!   数が領域の頭打ちを超えた差分の表は、差分 0

use super::Coord;
use super::bytes::{Records, i8_at, i16_at, i32_at, offset32_at, tail, u16_at, u32_at};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;

/// 軸の数と、領域の数（差分の表 1 つの列の数も同じ）の頭打ち（版に入る定数。macOS のシステムの書体の最大は 4 軸・74 領域、Roboto Flex は 13 軸・84 領域）。
pub(crate) const MAX_AXES: usize = 64;
pub(crate) const MAX_REGIONS: usize = 2048;

/// 16.16 の 1。
const ONE: i64 = 1 << 16;

/// 差分の置き場。
#[derive(Debug, Clone, Copy)]
pub(crate) struct VarStore<'a> {
    d: &'a [u8],
    axes: usize,
    /// 領域の並び（1 つは軸ごとに始まり・頂点・終わりの F2DOT14）
    regions: Records<'a>,
    /// 差分の表の位置の並び
    data: Records<'a>,
}

impl<'a> VarStore<'a> {
    /// 置き場の頭（`d` は置き場の頭から、入っている表の終わりまで）。形が 1 でない・頭打ちを超える・頭が短いなら `None`。
    pub(crate) fn read(d: &'a [u8]) -> Option<VarStore<'a>> {
        if u16_at(d, 0)? != 1 {
            return None;
        }
        let list = tail(d, offset32_at(d, 2)?)?;
        let (axes, count) = (usize::from(u16_at(list, 0)?), usize::from(u16_at(list, 2)?));
        if axes > MAX_AXES || count > MAX_REGIONS {
            return None;
        }
        let regions = Records::new(list, 4, count, axes.saturating_mul(6));
        let data = Records::new(d, 8, usize::from(u16_at(d, 6)?), 4);
        Some(VarStore { d, axes, regions, data })
    }

    /// 座標 `coords`（軸の順。足りない軸は既定の 0）での、領域ごとの重み（16.16。0〜1）。
    pub(crate) fn scalars<'b>(&self, budget: &'b Budget<'b>, coords: &[Coord]) -> Result<MVec<'b, i32>, Error> {
        let mut out = MVec::with_capacity(budget, self.regions.len())?;
        for i in 0..self.regions.len() {
            budget.spend(cost::VAR_AXIS.saturating_mul(self.axes as u64))?;
            let region = self.regions.get(i).unwrap_or(&[]);
            let mut s = ONE;
            for a in 0..self.axes {
                let at = a.saturating_mul(6);
                let edge = |k: usize| i16_at(region, at.saturating_add(k)).unwrap_or(0);
                let c = coords.get(a).map_or(0, |c| c.0);
                s = times(s, axis_scalar(c, edge(0), edge(2), edge(4)));
            }
            out.push(i32::try_from(s).unwrap_or(0))?;
        }
        Ok(out)
    }

    /// 番号（`outer` は差分の表、`inner` はその行）の差分（16.16）。`scalars` は [`VarStore::scalars`] の答え。
    pub(crate) fn delta(&self, budget: &Budget<'_>, outer: u16, inner: u16, scalars: &[i32]) -> Result<i64, Error> {
        budget.spend(cost::OP_STEP)?;
        let Some(item) = self.data.get(usize::from(outer)).and_then(|r| tail(self.d, offset32_at(r, 0)?)) else {
            return Ok(0);
        };
        let (Some(rows), Some(words), Some(n)) = (u16_at(item, 0), u16_at(item, 2), u16_at(item, 4)) else {
            return Ok(0);
        };
        // 上の 1 ビットが立てば 4 バイトと 2 バイト、立たなければ 2 バイトと 1 バイト
        let (long, words, n) = (words & 0x8000 != 0, usize::from(words & 0x7fff), usize::from(n));
        if words > n || n > MAX_REGIONS {
            return Ok(0);
        }
        let (big, small) = if long { (4usize, 2usize) } else { (2, 1) };
        let size = words.saturating_mul(big).saturating_add(n.saturating_sub(words).saturating_mul(small));
        let regions = Records::new(item, 6, n, 2);
        let table = Records::new(item, n.saturating_mul(2).saturating_add(6), usize::from(rows), size);
        let Some(row) = table.get(usize::from(inner)) else { return Ok(0) };
        budget.spend(cost::VAR_DELTA.saturating_mul(n as u64))?;
        let mut sum = 0i64;
        for k in 0..n {
            let at = if k < words {
                k.saturating_mul(big)
            } else {
                words.saturating_mul(big).saturating_add(k.saturating_sub(words).saturating_mul(small))
            };
            let v = match (long, k < words) {
                (true, true) => i32_at(row, at),
                (true, false) | (false, true) => i16_at(row, at).map(i32::from),
                (false, false) => i8_at(row, at).map(i32::from),
            };
            let region = regions.get(k).and_then(|r| u16_at(r, 0)).map_or(usize::MAX, usize::from);
            let s = scalars.get(region).copied().unwrap_or(0);
            sum = sum.saturating_add(i64::from(v.unwrap_or(0)).saturating_mul(i64::from(s)));
        }
        Ok(sum)
    }
}

/// 差分の番号の写し（`DeltaSetIndexMap`。`HVAR` の、字形から差分の番号へ）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct IndexMap<'a> {
    entries: Records<'a>,
    /// 1 つの項の、下の桁（行の番号）のビット数
    inner: u32,
}

impl<'a> IndexMap<'a> {
    /// 写しの頭。形が 0 でも 1 でもないか、項が 1 つもなければ `None`。
    pub(crate) fn read(d: &'a [u8]) -> Option<IndexMap<'a>> {
        let (form, entry) = (*d.first()?, *d.get(1)?);
        let (count, at) = match form {
            0 => (usize::from(u16_at(d, 2)?), 4),
            1 => (usize::try_from(u32_at(d, 2)?).ok()?, 6),
            _ => return None,
        };
        let size = usize::from(entry >> 4 & 3).saturating_add(1);
        let entries = Records::new(d, at, count, size);
        (entries.len() > 0).then_some(IndexMap { entries, inner: u32::from(entry & 15).saturating_add(1) })
    }

    /// `k` 番目の差分の番号（差分の表と、その行）。写しの外の番号は、最後の項（仕様）。
    pub(crate) fn get(&self, k: usize) -> Option<(u16, u16)> {
        let last = self.entries.len().checked_sub(1)?;
        let v = self.entries.get(k.min(last))?.iter().fold(0u32, |v, &b| v << 8 | u32::from(b));
        let (outer, inner) = (
            v.checked_shr(self.inner).unwrap_or(0),
            v & 0xffff_ffff_u32.wrapping_shr(32u32.saturating_sub(self.inner)),
        );
        // 16 ビットに入らない差分の表の番号は、ない表
        Some((u16::try_from(outer).unwrap_or(u16::MAX), u16::try_from(inner).unwrap_or(u16::MAX)))
    }
}

/// 16.16 の積（四捨五入）。
pub(super) fn times(a: i64, b: i64) -> i64 {
    a.saturating_mul(b).saturating_add(ONE / 2) >> 16
}

/// 1 つの軸の重み（16.16）。座標が頂点で 1、始まりと終わりで 0 の三角。始まり ≤ 頂点 ≤ 終わりでない・0 をまたぐ・頂点が
/// 0 の軸は、重みに効かない（1。仕様の決め）。
pub(super) fn axis_scalar(c: i16, start: i16, peak: i16, end: i16) -> i64 {
    let (c, start, peak, end) = (i64::from(c), i64::from(start), i64::from(peak), i64::from(end));
    if start > peak || peak > end || (start < 0 && end > 0) || peak == 0 || c == peak {
        return ONE;
    }
    if c <= start || c >= end {
        return 0;
    }
    let (num, den) = if c < peak {
        (c.saturating_sub(start), peak.saturating_sub(start))
    } else {
        (end.saturating_sub(c), end.saturating_sub(peak))
    };
    // 四捨五入（どちらも正で、num < den）
    num.saturating_mul(ONE).saturating_add(den / 2).checked_div(den).unwrap_or(0)
}

/// 差分（16.16）を書体の単位の整数に丸める（半分は大きい方へ）。差分の丸めはここだけ。
pub(crate) fn round_delta(d: i64) -> i32 {
    let r = d.saturating_add(ONE / 2) >> 16;
    i32::try_from(r).unwrap_or(if r < 0 { i32::MIN } else { i32::MAX })
}

#[cfg(test)]
mod tests;
