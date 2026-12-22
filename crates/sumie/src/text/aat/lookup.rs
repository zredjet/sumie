//! 字形から値を引く表（Lookup Table）。状態機械のクラス・`morx` の置き換え・`kerx` の行と列・`ankr` の点の位置に使う。形は 0・2・4・
//! 6・8・10 の 6 つ。

use crate::font::GlyphId;
use crate::font::bytes::{Records, cut, tail, u16_at, u32_at};

/// 値の並びの読み方。
#[derive(Debug, Clone, Copy)]
enum Form<'a> {
    /// 形 0・8・10：`first` 番の字形から順に並んだ値
    Array { first: u16, values: Records<'a> },
    /// 形 2・4・6：字形の範囲（形 6 は 1 つの字形）の並び。小さい順
    Ranges { rows: Records<'a>, kind: u16 },
}

/// `0..n` のうち、`is` が真になる初めの番号（なければ `n`。前が偽・後ろが真の並びを 2 分で探す）。
pub(super) fn first_where(n: usize, is: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = lo.saturating_add(hi.saturating_sub(lo) >> 1);
        if is(mid) {
            hi = mid;
        } else {
            lo = mid.saturating_add(1);
        }
    }
    lo
}

/// `n` 個の並びを 2 分で探す分の歩数（3 回の比べごとに 1 歩）。1 歩の手間は、並びの直接の引きに合わせてあるので、長い並びの探しは別に
/// 数える。
pub(super) fn search_steps(n: usize) -> u64 {
    u64::from(usize::BITS.saturating_sub(n.leading_zeros()).checked_div(3).unwrap_or(0))
}

/// 字形から値を引く表。値は 1 つ `size` バイト（形 8 はいつも 2 バイト、形 10 は表に書いてある大きさ）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lookup<'a> {
    d: &'a [u8],
    size: usize,
    form: Form<'a>,
}

impl<'a> Lookup<'a> {
    /// `d` は表の頭から。`glyphs` は書体の字形の数（形 0 の並びの長さ）。知らない形なら `None`。
    pub(crate) fn new(d: &'a [u8], size: usize, glyphs: u16) -> Option<Lookup<'a>> {
        let kind = u16_at(d, 0)?;
        let form = match kind {
            0 => Form::Array { first: 0, values: Records::new(d, 2, glyphs.into(), size) },
            2 | 4 | 6 => {
                let (unit, n) = (usize::from(u16_at(d, 2)?), usize::from(u16_at(d, 4)?));
                let least = match kind {
                    2 => size.checked_add(4)?,
                    4 => 6,
                    _ => size.checked_add(2)?,
                };
                Form::Ranges { rows: Records::new(d, 12, n, Some(unit).filter(|&u| u >= least)?), kind }
            }
            // 形 8 の値は、呼び手の言う大きさに依らず 2 バイト（仕様）
            8 => Form::Array { first: u16_at(d, 2)?, values: Records::new(d, 6, u16_at(d, 4)?.into(), 2) },
            10 => {
                let size = usize::from(u16_at(d, 2)?);
                Form::Array { first: u16_at(d, 4)?, values: Records::new(d, 8, u16_at(d, 6)?.into(), size) }
            }
            _ => return None,
        };
        Some(Lookup { d, size, form })
    }

    /// 字形の値のバイト列（表にない字形は `None`）。
    fn value(&self, g: GlyphId) -> Option<&'a [u8]> {
        let g = g.0;
        match self.form {
            Form::Array { first, values } => values.get(usize::from(g.checked_sub(first)?)),
            Form::Ranges { rows, kind } => {
                // 終わりの字形が `g` 以上の、初めの範囲（形 6 は字形そのもの）。範囲の数は 16 ビットなので、16 回で終わる
                let row = rows.get(first_where(rows.len(), |k| {
                    rows.get(k).and_then(|r| u16_at(r, 0)).is_none_or(|last| last >= g)
                }))?;
                if kind == 6 {
                    return if u16_at(row, 0)? == g { cut(row, 2, self.size) } else { None };
                }
                let k = usize::from(g.checked_sub(u16_at(row, 2)?)?);
                if kind == 2 {
                    return cut(row, 4, self.size);
                }
                let values = tail(self.d, u16_at(row, 4)?.into())?;
                cut(values, k.checked_mul(self.size)?, self.size)
            }
        }
    }

    /// 値を 1 度引くときの、探す分の歩数（[`search_steps`]）。
    pub(super) fn search(&self) -> u64 {
        match self.form {
            Form::Array { .. } => 0,
            Form::Ranges { rows, .. } => search_steps(rows.len()),
        }
    }

    /// 16 ビットの値。形 10 の 1・4 バイトの値も読む（16 ビットに入らなければ `None`）。
    pub(crate) fn u16(&self, g: GlyphId) -> Option<u16> {
        u16::try_from(self.u32(g)?).ok()
    }

    pub(crate) fn u32(&self, g: GlyphId) -> Option<u32> {
        let v = self.value(g)?;
        match v.len() {
            1 => v.first().map(|&b| b.into()),
            2 => u16_at(v, 0).map(u32::from),
            4 => u32_at(v, 0),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
