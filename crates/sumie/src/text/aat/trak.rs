//! `trak`：大きさに応じて、字の間を詰めるか広げる。値は大きさごとに書いてあり、間は線形に補う。
//!
//! 値は端数のまま返し、[`super::super::buffer::GlyphPos`]（整数）には足さない：Chrome も丸めない（SF の 13.25 px は −14.5）。どの字形に
//! 足すかは [`super`] の「使い方」の 5。画素の単位に直すのは [`reach`] だけ：書体の単位のまま送りの和に足し、最後に 1 度だけ
//! 「大きさ ÷ upem」を掛ける（どのターゲットでも同じ順で、同じ所で丸まる）。
//!
//! 大きさやトラックの順が崩れた表では、選ぶ値が HarfBuzz と違いうる（システムの書体に例はない）。

use super::lookup::first_where;
use crate::font::bytes::{Records, i16_at, i32_at, offset16_at, tail, u16_at, u32_at};

/// 大きさが分からないとき（`font-size` が 0 か、渡されないとき）の大きさ。
const DEFAULT_SIZE: f64 = 12.0;

/// 横書きの字の間に足す量（書体の単位。端数を持つ。有限で、絶対値は 2¹⁵ を超えない）。`trak` を使うのは、`STAT` も持つ書体だけ（呼び手が確かめる）。`size` は SVG に書いた
/// `font-size`。トラックは 0（ふつう）を使い、なければ、並びの中で 0 をはさむ 2 本の間を補う。
///
/// 手間は、短い並びを数回 2 分で探す決まった分だけなので、払わない（書体と大きさごとに 1 度呼ぶ。`text::aat::work` の決まった分に入る）。
pub(crate) fn tracking(trak: &[u8], size: Option<f64>) -> f64 {
    let size = size.filter(|&s| s.is_finite() && s > 0.0).unwrap_or(DEFAULT_SIZE);
    amount(trak, size).unwrap_or(0.0)
}

/// 区切りの始めから、字形の送りの和（と、字形のずれ）が `advance`（書体の単位）、量の個数の和が `count` の所までの長さ（`size` と
/// 同じ単位）。`by` は [`tracking`] の値。個数の数え方は `text::aat` の「使い方」の 5：結んだ字形では負にもなる（元との間の消した字形の分）。
///
/// 端数を字形ごとに足し上げない：順は「個数 × 量」「＋ 送りの和」「× (大きさ ÷ upem)」で、どれも `f64` の 1 回の演算。書いた
/// `letter-spacing` などの画素の単位の間は、このあとに足す。
#[allow(dead_code, reason = "H・L が、字の位置を画素の単位に直すときに使う")]
pub(crate) fn reach(advance: i64, count: i64, by: f64, size: f64, upem: u16) -> f64 {
    (advance as f64 + count as f64 * by) * (size / f64::from(upem))
}

fn amount(trak: &[u8], size: f64) -> Option<f64> {
    if u16_at(trak, 0)? != 1 {
        return None;
    }
    let d = tail(trak, offset16_at(trak, 6)?)?;
    let (tracks, count) = (u16_at(d, 0)?, usize::from(u16_at(d, 2)?));
    let tracks = Records::new(d, 8, tracks.into(), 8);
    let sizes = Records::new(trak, usize::try_from(u32_at(d, 4)?).ok()?, count, 4);
    let at_size = |track: usize| {
        let values = Records::new(trak, u16_at(tracks.get(track)?, 6)?.into(), count, 2);
        between(sizes, size, &|k| values.get(k).and_then(|v| i16_at(v, 0)).map(f64::from))
    };
    between(tracks, 0.0, &at_size)
}

/// 16.16 の数の並び（記録の頭。小さい順）で、`x` の所の値。並びの外は端の値、間は線形に補う。
fn between(keys: Records<'_>, x: f64, value: &dyn Fn(usize) -> Option<f64>) -> Option<f64> {
    let key = |k: usize| keys.get(k).and_then(|r| i32_at(r, 0)).map(|v| f64::from(v) / 65536.0);
    let last = keys.len().checked_sub(1)?;
    let k = first_where(keys.len(), |k| key(k).is_none_or(|v| v >= x)).min(last);
    let (to, b) = (key(k)?, value(k)?);
    let Some(before) = k.checked_sub(1).filter(|_| to > x) else { return Some(b) };
    let (from, a) = (key(before)?, value(before)?);
    Some(a + (b - a) * ((x - from) / (to - from)))
}

#[cfg(test)]
mod tests;
