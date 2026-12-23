//! 字形から値を引く表（Lookup Table）。状態機械のクラス・`morx` の置き換え・`kerx` の行と列・`ankr` の点の位置に使う。形は 0・2・4・
//! 6・8 の 5 つを読む。形 10 は、システムの書体に例がなく、HarfBuzz も CoreText も `morx` と `ankr` では値を当てないので、値のない表と
//! みなす（HarfBuzz は `kerx` の形 2・6 でだけ当てる。状態機械のクラスの表なら、HarfBuzz は全部の字形を「表にない字形」として動かすが、
//! ここでは副表ごと飛ばす）。

use core::cmp::Ordering;

use crate::font::GlyphId;
use crate::font::bytes::{Records, cut, tail, u16_at, u32_at};

/// 値の並びの読み方。
#[derive(Debug, Clone, Copy)]
enum Form<'a> {
    /// 形 0・8：`first` 番の字形から順に並んだ値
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

/// 小さい順の `n` 個の並びを 2 分で探し、初めに当たった所で止まる。`order` は、探すものを `k` 番目と比べた順（読めなければ `None` で、
/// そこでやめる）。
///
/// 同じ鍵が 2 つある並び（Hoefler Text の `kern` に 3 組）や順の崩れた並びで、どれに当たるかは探し方で変わる。真ん中の取り方（切り捨て）と
/// 止まり方は、HarfBuzz の出力で決めた。
pub(super) fn first_hit(n: usize, order: impl Fn(usize) -> Option<Ordering>) -> Option<usize> {
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = lo.saturating_add(hi.saturating_sub(lo).saturating_sub(1) >> 1);
        match order(mid)? {
            Ordering::Less => hi = mid,
            Ordering::Equal => return Some(mid),
            Ordering::Greater => lo = mid.saturating_add(1),
        }
    }
    None
}

/// `n` 個の並びを 2 分で探す分の歩数（3 回の比べごとに 1 歩）。1 歩の手間は、並びの直接の引きに合わせてあるので、長い並びの探しは別に
/// 数える。
pub(super) fn search_steps(n: usize) -> u64 {
    u64::from(usize::BITS.saturating_sub(n.leading_zeros()).checked_div(3).unwrap_or(0))
}

/// 字形から値を引く表。値は 1 つ `size` バイト（形 8 はいつも 2 バイト）。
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
                let rows = |n| Some(Records::new(d, 12, n, Some(unit).filter(|&u| u >= least)?));
                // 終わりの印（字形が 0xFFFF の行）を数に入れた書体が多い。探す真ん中がずれるので除く
                let last = rows(n)?.get(n.saturating_sub(1));
                let word = |at| last.and_then(|r| u16_at(r, at));
                let ended = word(0) == Some(0xffff) && (kind == 6 || word(2) == Some(0xffff));
                Form::Ranges { rows: rows(n.saturating_sub(ended.into()))?, kind }
            }
            // 形 8 の値は、呼び手の言う大きさに依らず 2 バイト（仕様）
            8 => Form::Array { first: u16_at(d, 2)?, values: Records::new(d, 6, u16_at(d, 4)?.into(), 2) },
            10 => Form::Array { first: 0, values: Records::new(d, 0, 0, size) },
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
                // 行は（終わりの字形, 始めの字形）で始まる（形 6 は字形そのもの）。範囲の数は 16 ビットなので、16 回で終わる
                let row = rows.get(first_hit(rows.len(), |k| {
                    let r = rows.get(k)?;
                    let after = g.cmp(&u16_at(r, 0)?);
                    let inside = kind != 6 && after.is_lt() && g >= u16_at(r, 2)?;
                    Some(if inside { Ordering::Equal } else { after })
                })?)?;
                if kind == 6 {
                    return cut(row, 2, self.size);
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

    /// 16 ビットの値（入らなければ `None`）。
    pub(crate) fn u16(&self, g: GlyphId) -> Option<u16> {
        u16::try_from(self.u32(g)?).ok()
    }

    pub(crate) fn u32(&self, g: GlyphId) -> Option<u32> {
        let v = self.value(g)?;
        match v.len() {
            2 => u16_at(v, 0).map(u32::from),
            4 => u32_at(v, 0),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
