//! 書体 1 つの基本の表（`head`・`maxp`・`hhea`・`hmtx`）と、読むときの口 [`Face`]、索引を作る歩数の残り [`Quota`]。
//!
//! 要る表は `head`・`maxp`・`hhea`。なければ、または upem か字形の数が 0 なら、壊れた書体として飛ばす（upem で割るので、0 は
//! NaN・∞ を作る）。upem の仕様の範囲（16〜16384）の外の値はそのまま使う（0 でなければ計算は崩れない）。

use super::GlyphId;
use super::bytes::{i16_at, u16_at};
use super::cmap::{Cmap, Variant};
use super::metrics::{Fvar, Metrics};
use super::sfnt::{Table, TableDir};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::Plain;

/// 索引を作る歩数の頭打ち（版に入る定数）：書体ごとと、1 つのファイルの書体の合計。1 歩は、`cmap` の区切り 1 つ・1 つずつ引く字
/// 1 つ・名前の記録 1 つ・名前の 1 文字・`sbix` の絵の組 1 つを見ること。超えた書体は飛ばして報告に載せる（壊れた 1 書体が、集まり
/// 全体の手間を使い切らない）。macOS のシステムの書体の最大は、書体で 47,151 歩・ファイルで 93,033 歩。
pub(crate) const MAX_FACE_STEPS: u32 = 1 << 18;
pub(crate) const MAX_FILE_STEPS: u32 = 1 << 20;

/// 索引に入れるのをやめる理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// 書体かファイルの頭打ちを超えた（その書体を飛ばす）
    TooComplex,
    /// 呼び手の上限・中止・確保の失敗（集まりを断る）
    Error(Error),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Stop {
        Stop::Error(e)
    }
}

/// 索引を作る歩数の残り。歩ごとに手間を前払いする。
pub(crate) struct Quota<'b> {
    budget: &'b Budget<'b>,
    face: u32,
    file: u32,
}

/// 1 度に払う歩の数。
const STEP_CHUNK: u32 = 1 << 12;

impl<'b> Quota<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Quota<'b> {
        Quota { budget, face: MAX_FACE_STEPS, file: MAX_FILE_STEPS }
    }

    /// 次のファイルに移る。
    pub(crate) fn next_file(&mut self) {
        self.file = MAX_FILE_STEPS;
    }

    /// 次の書体に移る。
    pub(crate) fn next_face(&mut self) {
        self.face = MAX_FACE_STEPS;
    }

    pub(crate) fn budget(&self) -> &'b Budget<'b> {
        self.budget
    }

    /// `n` 歩（[`STEP_CHUNK`] まで。それより多い分は [`Quota::chunk`] で分ける）を払う。
    pub(crate) fn take(&mut self, n: u32) -> Result<(), Stop> {
        let (Some(face), Some(file)) = (self.face.checked_sub(n), self.file.checked_sub(n)) else {
            return Err(Stop::TooComplex);
        };
        self.budget.spend(u64::from(n).saturating_mul(cost::INDEX_STEP))?;
        (self.face, self.file) = (face, file);
        Ok(())
    }

    /// 残り `left` 歩のうち、1 度に払える分を払って、その数を返す（`left` が 0 でなければ 1 以上）。
    pub(crate) fn chunk(&mut self, left: u32) -> Result<u32, Stop> {
        let n = left.min(STEP_CHUNK);
        self.take(n)?;
        Ok(n)
    }
}

/// 集まりに登録した書体 1 つ（作るときに読んで確かめたもの）。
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
    /// 使う `cmap` の副表
    pub(crate) cmap: Cmap,
    /// 太さ・幅・傾き・高さと、可変の軸の範囲
    pub(crate) metrics: Metrics,
    /// 持つ字の範囲（集まりの並びの始まりと数）と、字の種類の数。引く口は `FontSet::has`
    pub(crate) ranges_at: u32,
    pub(crate) ranges: u32,
    pub(crate) chars: u32,
    /// 家の名前の番号（集まりの名前の並びの添字。名前がなければ [`NO_FAMILY`]）
    pub(crate) family: u32,
}

/// 家の名前がない印（名前の数は、頭打ちとファイルの数から、ここに届かない）。
pub(crate) const NO_FAMILY: u32 = u32::MAX;

impl Plain for FaceRecord {}

impl FaceRecord {
    /// 基本の表を読む。要る表がないか、短いか、upem か字形の数が 0 なら `None`。
    pub(crate) fn read(file: &[u8], tables: TableDir, source: u32, index: u32) -> Option<FaceRecord> {
        let head = tables.get(file, Table::Head)?;
        let upem = u16_at(head, 18).filter(|&u| u != 0)?;
        let loca_format = i16_at(head, 50)?;
        let glyphs = u16_at(tables.get(file, Table::Maxp)?, 4).filter(|&n| n != 0)?;
        let long_metrics = u16_at(tables.get(file, Table::Hhea)?, 34)?;
        Some(FaceRecord {
            tables,
            source,
            index,
            upem,
            glyphs,
            long_metrics,
            loca_format,
            cmap: Cmap::NONE,
            metrics: Metrics::NONE,
            ranges_at: 0,
            ranges: 0,
            chars: 0,
            family: NO_FAMILY,
        })
    }

    /// 輪郭の表があるか（`glyf` と `loca`、または `CFF`）。ない書体（`CFF2` だけ・絵だけ）は、どの字も持たないとみなす。
    pub(crate) fn has_outlines(&self, file: &[u8]) -> bool {
        let there = |t| self.tables.get(file, t).is_some();
        there(Table::Glyf) && there(Table::Loca) || there(Table::Cff)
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

    /// 字 `c` の字形（`cmap` のまま。絵だけの字・輪郭のない書体を除くのは `FontSet::has`）。なければ `None`。
    #[allow(dead_code, reason = "H が字を字形に写す")]
    pub(crate) fn glyph(&self, budget: &Budget<'_>, c: char) -> Result<Option<GlyphId>, Error> {
        let Some(d) = self.table(Table::Cmap) else { return Ok(None) };
        self.record.cmap.glyph_of(budget, d, self.record.glyphs, c)
    }

    /// 字 `c` と異体字セレクタの組。
    #[allow(dead_code, reason = "F の 2 本目と H が使う")]
    pub(crate) fn variant(&self, budget: &Budget<'_>, c: char, selector: char) -> Result<Variant, Error> {
        let Some(d) = self.table(Table::Cmap) else { return Ok(Variant::None) };
        self.record.cmap.variant_of(budget, d, self.record.glyphs, c, selector)
    }

    /// 可変の軸と、名前つきの実体（可変の書体でなければ `None`）。
    #[allow(dead_code, reason = "V が座標を作る")]
    pub(crate) fn fvar(&self) -> Option<Fvar<'a>> {
        Fvar::read(self.table(Table::Fvar)?)
    }
}

#[cfg(test)]
mod tests;
