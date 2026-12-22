//! `trak`：大きさに応じて、字の間を詰めるか広げる。値は大きさごとに書いてあり、間は線形に補う。

use super::lookup::first_where;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::bytes::{Records, i16_at, i32_at, offset16_at, tail, u16_at, u32_at};
use crate::text::buffer::{Glyph, GlyphPos};

/// 大きさが分からないとき（`font-size` が 0 か、渡されないとき）の大きさ。
const DEFAULT_SIZE: f64 = 12.0;

/// 横書きの字の間に足す量（書体の単位）。`trak` を使うのは、`STAT` も持つ書体だけ（呼び手が確かめる）。`size` は SVG に書いた
/// `font-size`。トラックは 0（ふつう）を使い、なければ、並びの中で 0 をはさむ 2 本の間を補う。
pub(crate) fn tracking(trak: &[u8], size: Option<f64>) -> i32 {
    let size = size.filter(|&s| s.is_finite() && s > 0.0).unwrap_or(DEFAULT_SIZE);
    let v = amount(trak, size).unwrap_or(0.0);
    // 値は 16 ビットの数の間を補ったものなので、i32 に入る
    (v + 0.5).floor() as i32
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

/// 字形の送りに `by` を足す。1 つの字に見える並び（字と、それに付く記号など）には 1 度だけ：`inner` の旗のある字形には足さない（並びの
/// 1 つ目には足す）。
pub(crate) fn apply(
    by: i32,
    inner: u16,
    glyphs: &[Glyph],
    pos: &mut [GlyphPos],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if by == 0 {
        return Ok(());
    }
    for (k, (g, p)) in glyphs.iter().zip(pos).enumerate() {
        budget.spend(cost::OP_STEP)?;
        if k == 0 || g.flags & inner == 0 {
            p.x_advance = p.x_advance.saturating_add(by);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
