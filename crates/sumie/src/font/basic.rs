//! 書体 1 つの基本の表（`head`・`maxp`・`hhea`・`hmtx`）と、読むときの口 [`Face`]。
//!
//! 要る表は `head`・`maxp`・`hhea`。なければ、または upem か字形の数が 0 なら、壊れた書体として飛ばす（upem で割るので、0 は
//! NaN・∞ を作る）。upem の仕様の範囲（16〜16384）の外の値はそのまま使う（0 でなければ計算は崩れない）。

use super::GlyphId;
use super::bytes::{i16_at, u16_at};
use super::sfnt::{Table, TableDir};
use crate::mem::Plain;

/// 集まりに登録した書体 1 つ（作るときに読んで確かめたもの。名前・太さなどの索引は単位 F が足す）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FaceRecord {
    pub(crate) tables: TableDir,
    /// 渡されたファイルの番号と、その中の書体の番号
    pub(crate) source: u32,
    pub(crate) index: u32,
    /// 1 em の大きさ（書体の単位。0 でない）
    pub(crate) upem: u16,
    /// 字形の数（0 でない）
    pub(crate) glyphs: u16,
    /// `hmtx` の、送りと左の余白の組の数（`hhea` の言う数）
    pub(crate) long_metrics: u16,
    /// `loca` の 1 つの大きさ（0 は 2 バイト、ほかは 4 バイト。G が読む）
    pub(crate) loca_format: i16,
}

impl Plain for FaceRecord {}

impl FaceRecord {
    /// 基本の表を読む。要る表がないか、短いか、upem か字形の数が 0 なら `None`。
    pub(crate) fn read(file: &[u8], tables: TableDir, source: u32, index: u32) -> Option<FaceRecord> {
        let head = tables.get(file, Table::Head)?;
        let upem = u16_at(head, 18).filter(|&u| u != 0)?;
        let loca_format = i16_at(head, 50)?;
        let glyphs = u16_at(tables.get(file, Table::Maxp)?, 4).filter(|&n| n != 0)?;
        let long_metrics = u16_at(tables.get(file, Table::Hhea)?, 34)?;
        Some(FaceRecord { tables, source, index, upem, glyphs, long_metrics, loca_format })
    }
}

/// 書体 1 つを読む口（借りるだけ。表の中身は読むたびに範囲を確かめる）。
#[derive(Clone, Copy)]
pub(crate) struct Face<'a> {
    file: &'a [u8],
    record: &'a FaceRecord,
}

impl<'a> Face<'a> {
    pub(crate) fn new(file: &'a [u8], record: &'a FaceRecord) -> Face<'a> {
        Face { file, record }
    }

    /// 表の中身（ない・空なら `None`）。
    pub(crate) fn table(&self, t: Table) -> Option<&'a [u8]> {
        self.record.tables.get(self.file, t)
    }

    pub(crate) fn record(&self) -> &'a FaceRecord {
        self.record
    }

    /// `hmtx` の、送りと左の余白の組の数（`hhea` の言う数。字形の数まで）。余白だけの並びは、この組の後ろから始まる。
    fn long_metrics(&self) -> u16 {
        self.record.long_metrics.min(self.record.glyphs)
    }

    /// 横書きの送り（書体の単位。可変の差分は入らない）。組より後ろの字形は、最後の組の送りを使う（仕様）。表が途中で切れて
    /// いれば、手元にある最後の組。字形の番号が数の外か、組が 1 つもなければ `None`（送りの決めは使う側）。
    pub(crate) fn advance(&self, g: GlyphId) -> Option<u16> {
        let hmtx = self.table(Table::Hmtx)?;
        if g.0 >= self.record.glyphs {
            return None;
        }
        let have = u16::try_from(hmtx.len() / 4).unwrap_or(u16::MAX);
        let k = g.0.min(self.long_metrics().min(have).checked_sub(1)?);
        u16_at(hmtx, usize::from(k).saturating_mul(4))
    }

    /// 左の余白（書体の単位）。組より後ろの字形は、組の後ろの 2 バイトの並びから読む。手元になければ `None`。
    pub(crate) fn left_bearing(&self, g: GlyphId) -> Option<i16> {
        let hmtx = self.table(Table::Hmtx)?;
        if g.0 >= self.record.glyphs {
            return None;
        }
        let (long, g) = (usize::from(self.long_metrics()), usize::from(g.0));
        let at = match g.checked_sub(long) {
            None => g.saturating_mul(4).saturating_add(2),
            Some(k) => long.saturating_mul(4).saturating_add(k.saturating_mul(2)),
        };
        i16_at(hmtx, at)
    }
}

#[cfg(test)]
mod tests;
