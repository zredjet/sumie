//! 縦書きの送りと原点（`vhea`・`vmtx`・`VORG`。M6 の単位 V1）。書体のバイト列から字形ごとの値を返すだけで、並べる側にはまだつないで
//! いない。
//!
//! 値の決め（版に入る）：
//! - 送り：`vmtx` の送り。表のない書体は、上の高さ ＋ 下の高さ（1 em ではない）
//! - 原点（書体の横書きの原点から上向きの高さ）：
//!   1. 縦の表のない書体は、上の高さ
//!   2. 輪郭を `glyf` から読まない書体（`CFF `）は、`VORG` に書いてある高さ（書いていない字形は、表の既定の値）
//!   3. `VORG` がなければ（`CFF ` でも）、字形の箱の上の端 ＋ `vmtx` の上の余白。描くもののない字形の上の端は 0。字形の頭に書いてある yMax と、
//!      部品の USE_MY_METRICS は見ない。箱は [`VertTables::place`] の `ink`
//! - `glyf` の書体の `VORG` は見ない（仕様の決め）。`vmtx` の使えない書体の `VORG` も見ない
//! - 縦の表のある可変の書体でも、送りと上の余白は `vmtx` の値のまま動かさない（`VVAR` も、`gvar` の縦の仮の点も読まない）。動くのは箱だけ。
//!   縦の表のない書体は、`MVAR` で動いた高さに従う（呼び手が渡す）
//!
//! どれも Chrome 159 に手作りの書体を描かせて測ったもの。`hb-shape` は、字形の頭の yMax を使い、USE_MY_METRICS と `VVAR` に従い、
//! `glyf` の書体の `VORG` を見て、`vmtx` のない書体と `VORG` のない `CFF ` の書体では、字形の箱を送りの真ん中に置く。
//!
//! 壊れた表は、書体ごとに丸ごとないものとし、印（[`VertTables::broken`]）を返す（ADR-34 (1)）：`vhea` と `vmtx` の片方だけがある・`vhea` が
//! 36 バイトに足りないか版の上の桁が 1 でない・送りと余白の組が 0 個・`vmtx` が全部の字形の分に足りない・`VORG` の版の上の桁が 1 で
//! ない・記録が言った数だけない・記録が字形の番号の順に並んでいない（重なりも）。`VORG` の違う版・乱れた順・重なりで `VORG` だけを捨てる
//! のは、Chrome と同じ。ほかの壊れは、Chrome が `@font-face` の書体を丸ごと使わず、合わせる相手の値がないので、途中で切れた `hmtx` を手元の
//! 分だけ使うのと違って、表ごと捨てる。表の一覧にあっても中身がファイルの外にある表と空の表は、もともとない表と同じ（`sfnt` の決め。
//! 印が付くのは、`vhea` と `vmtx` の片方だけになったとき）。

use super::GlyphId;
use super::basic::Face;
use super::bytes::{Records, i16_at, u16_at};
use super::sfnt::Table;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Rect;

/// `VORG` の頭と、記録 1 つの長さ。
const VORG_HEADER: usize = 8;
const VORG_ROW: usize = 4;
/// `VORG` の並びを確かめるとき、1 度に払う記録の数。
const ROWS_AT_ONCE: usize = 1 << 10;

/// 書体 1 つの縦の表（書体ごとに 1 度だけ開く。借りるだけで、確保しない）。
#[derive(Clone, Copy)]
pub(crate) struct VertTables<'a> {
    upem: u16,
    glyphs: u16,
    metrics: Option<VertMetrics<'a>>,
    origins: Option<VertOrigins<'a>>,
    broken: Option<Table>,
}

/// 字形 1 つの縦の値（書体の単位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VertGlyph {
    /// 縦の表がない：送りも原点も、書体の上と下の高さから
    FromHeights,
    /// 送りと、`VORG` の原点の高さ
    At { advance: u16, origin: i16 },
    /// 送りと、字形の箱の上の余白
    OverInk { advance: u16, bearing: i16 },
}

impl<'a> VertTables<'a> {
    /// 書体の縦の表を確かめる。
    pub(crate) fn open(budget: &Budget<'_>, face: Face<'a>) -> Result<VertTables<'a>, Error> {
        budget.spend(cost::OP_STEP)?;
        let record = face.record();
        let none = VertTables { upem: record.upem, glyphs: record.glyphs, metrics: None, origins: None, broken: None };
        let (vhea, vmtx) = (face.table(Table::Vhea), face.table(Table::Vmtx));
        if vhea.is_none() && vmtx.is_none() {
            return Ok(none);
        }
        let Some(long) = vhea.and_then(long_of) else { return Ok(VertTables { broken: Some(Table::Vhea), ..none }) };
        let Some(metrics) = vmtx.and_then(|d| VertMetrics::new(d, long, record.glyphs)) else {
            return Ok(VertTables { broken: Some(Table::Vmtx), ..none });
        };
        let found = VertTables { metrics: Some(metrics), ..none };
        // 輪郭を `glyf` から読む書体（`Outlines::open` と同じ見分け方）
        let quadratic = face.table(Table::Glyf).is_some() && face.table(Table::Loca).is_some();
        let Some(vorg) = face.table(Table::Vorg).filter(|_| !quadratic) else { return Ok(found) };
        let origins = VertOrigins::read(budget, vorg)?;
        Ok(VertTables { origins, broken: origins.is_none().then_some(Table::Vorg), ..found })
    }

    /// 壊れていて、ないものとした表。
    pub(crate) fn broken(&self) -> Option<Table> {
        self.broken
    }

    /// 字形 `g` の縦の値（番号が字形の数の外なら `None`。使う側は、横の送りと同じに 0 とする）。覚えない。
    pub(crate) fn glyph(&self, budget: &Budget<'_>, g: GlyphId) -> Result<Option<VertGlyph>, Error> {
        let rows = self.origins.map_or(0, |o| o.rows.len());
        budget.spend(cost::vert_glyph(rows as u64))?;
        if g.0 >= self.glyphs {
            return Ok(None);
        }
        let Some(m) = self.metrics else { return Ok(Some(VertGlyph::FromHeights)) };
        let advance = m.advance(g);
        Ok(Some(match self.origins {
            Some(o) => VertGlyph::At { advance, origin: o.origin(g) },
            None => VertGlyph::OverInk { advance, bearing: m.bearing(g) },
        }))
    }

    /// 縦の送り（下向きに正）と、横書きの原点から測った縦の原点の高さ（上向きに正）。`size`・`heights` と同じ単位で、丸めない。
    ///
    /// 答えが有限なのは、渡す数が有限で、`size` が組版の範囲（`text::layout` の `bounded`）にあるとき。
    ///
    /// - `size`：その区切りを描く 1 em の大きさ（`RunLook::size`）
    /// - `heights`：**その字を描く書体**の上の高さと下の高さ（下の高さは下向きに正）。`Variations::heights` を `RunLook::px` に掛けて別々に
    ///   四捨五入し、`RunLook::scale` で割ったもので、Times・Helvetica・Courier の家の 15% の上乗せも入れる（architecture.md §4.4 の箱の高さと
    ///   同じ丸め方。箱そのものは、主な書体と縮めない大きさなので違う）
    /// - `ink`：部品を重ね、可変の差分を足し、書体にない斜体と太字（合成）も入れた点の箱（1 em の座標。曲線の操作点も入れ、点が 1 つだけの
    ///   輪郭は入れない：`text::shape` の `Boxes::trace_box`）。`Outlines::draw` が返す、曲線の外接矩形ではない。[`VertGlyph::OverInk`] でだけ使う
    pub(crate) fn place(&self, v: VertGlyph, size: f64, heights: (f64, f64), ink: &Rect) -> (f64, f64) {
        let px = |units: f64| units * size / f64::from(self.upem);
        match v {
            VertGlyph::FromHeights => (heights.0 + heights.1, heights.0),
            VertGlyph::At { advance, origin } => (px(advance.into()), px(origin.into())),
            VertGlyph::OverInk { advance, bearing } => {
                let top = if ink.is_empty() { 0.0 } else { ink.y1 };
                (px(advance.into()), top * size + px(bearing.into()))
            }
        }
    }
}

/// `vhea` に書いてある、送りと余白の組の数（使えない表と 0 個は `None`）。
fn long_of(vhea: &[u8]) -> Option<u16> {
    // 組の数は表の終わりの 2 バイトなので、読めれば 36 バイトある
    u16_at(vhea, 34).filter(|&n| u16_at(vhea, 0) == Some(1) && n != 0)
}

/// `vmtx`：送りと上の余白の組が `long` 個のあとに、余白だけが残りの字形の分だけ並ぶ。長さは確かめてある。
#[derive(Clone, Copy)]
struct VertMetrics<'a> {
    d: &'a [u8],
    /// 組の数（1 以上、字形の数まで）
    long: u16,
}

impl<'a> VertMetrics<'a> {
    fn new(d: &'a [u8], long: u16, glyphs: u16) -> Option<VertMetrics<'a>> {
        let long = long.min(glyphs);
        let rest = usize::from(glyphs.saturating_sub(long));
        let need = usize::from(long).saturating_mul(4).saturating_add(rest.saturating_mul(2));
        (d.len() >= need).then_some(VertMetrics { d, long })
    }

    /// 送り。組より後ろの字形は、最後の組の送り（仕様）。
    fn advance(&self, g: GlyphId) -> u16 {
        let k = g.0.min(self.long.saturating_sub(1));
        u16_at(self.d, usize::from(k).saturating_mul(4)).unwrap_or(0)
    }

    fn bearing(&self, g: GlyphId) -> i16 {
        let (long, g) = (usize::from(self.long), usize::from(g.0));
        let at = match g.checked_sub(long) {
            None => g.saturating_mul(4).saturating_add(2),
            Some(k) => long.saturating_mul(4).saturating_add(k.saturating_mul(2)),
        };
        i16_at(self.d, at).unwrap_or(0)
    }
}

/// `VORG`：既定の原点の高さと、違う字形の（番号, 高さ）の並び。並びは番号の順で、重ならないことを確かめてある。
#[derive(Clone, Copy)]
struct VertOrigins<'a> {
    default: i16,
    rows: Records<'a>,
}

impl<'a> VertOrigins<'a> {
    fn read(budget: &Budget<'_>, d: &'a [u8]) -> Result<Option<VertOrigins<'a>>, Error> {
        let (Some(1), Some(default), Some(count)) = (u16_at(d, 0), i16_at(d, 4), u16_at(d, 6)) else {
            return Ok(None);
        };
        let rows = Records::new(d, VORG_HEADER, count.into(), VORG_ROW);
        if rows.len() != usize::from(count) {
            return Ok(None);
        }
        let mut before: Option<u16> = None;
        let mut paid = 0usize;
        for k in 0..rows.len() {
            if k == paid {
                let n = rows.len().saturating_sub(k).min(ROWS_AT_ONCE);
                budget.spend(cost::vert_rows(n as u64))?;
                paid = paid.saturating_add(n);
            }
            let g = glyph_of(rows, k);
            if before.is_some_and(|b| b >= g) {
                return Ok(None);
            }
            before = Some(g);
        }
        Ok(Some(VertOrigins { default, rows }))
    }

    fn origin(&self, g: GlyphId) -> i16 {
        let (mut lo, mut hi) = (0usize, self.rows.len());
        while lo < hi {
            let mid = lo.saturating_add(hi.saturating_sub(lo) / 2);
            if glyph_of(self.rows, mid) < g.0 {
                lo = mid.saturating_add(1);
            } else {
                hi = mid;
            }
        }
        let own = self.rows.get(lo).filter(|r| u16_at(r, 0) == Some(g.0));
        own.and_then(|r| i16_at(r, 2)).unwrap_or(self.default)
    }
}

/// `VORG` の `k` 番目の記録の字形の番号。
fn glyph_of(rows: Records<'_>, k: usize) -> u16 {
    rows.get(k).and_then(|r| u16_at(r, 0)).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests;
