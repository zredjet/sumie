//! sfnt の入れ物（TrueType・OpenType の 1 書体のファイルと、TTC）の頭と、表の一覧（OpenType の「Font file」の章）。
//!
//! - 表の位置と長さは信用しない。手元のバイト列の範囲で切り、はみ出した表は短くなる（中の読みは `font::bytes` の口）
//! - 表は重なってよい（読むだけなので害がない）。同じ名前の表が 2 つあれば、一覧の前のものを使う
//! - 一覧の並び（名前の順のはず）・検査和・`searchRange` などは見ない

use super::bytes::{Records, clipped, cut, offset32_at, u16_at, u32_at};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::Plain;

/// 4 バイトの名前（表・可変の軸・feature・文字の種類など）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Tag(pub(crate) [u8; 4]);

impl Plain for Tag {}

/// 1 つの TTC から読む書体の数の頭打ち（版に入る定数。超えた分は飛ばして報告に載せる。macOS のシステムの書体の最大は 24）。
pub(crate) const MAX_COLLECTION_FACES: u32 = 256;

/// 1 つの書体の表の一覧から読む表の数の頭打ち（版に入る定数。超えた分はない表とみなす。macOS のシステムの書体の最大は 28）。
/// 1 つの TTC の書体がすべて同じ大きな一覧を指しても、索引を作る手間が [`MAX_COLLECTION_FACES`] との積で止まる。
pub(crate) const MAX_TABLES: u32 = 256;

/// 使う表。並びは [`TableDir`] の欄の番号。括弧の中は読む単位（architecture.md §7.1）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Table {
    /// 1 em の大きさ・`loca` の形（この塊）、太さと傾きの旗（F）
    Head,
    Hhea,
    Hmtx,
    Maxp,
    /// 字から字形（F）
    Cmap,
    /// 書体の名前（F）
    Name,
    /// 太さ・幅・傾き（F）
    Os2,
    Post,
    Stat,
    /// 可変の軸の範囲（F・V）
    Fvar,
    /// 字の絵（絵のある字は「持たない」とみなす。F）
    Sbix,
    /// 輪郭（G）
    Glyf,
    Loca,
    Cff,
    /// OpenType の組版（O）
    Gdef,
    Gsub,
    Gpos,
    /// OpenType の形（O）と Apple の形（K）
    Kern,
    /// AAT の組版（K）
    Morx,
    Kerx,
    Ankr,
    Trak,
    Feat,
    Ltag,
    /// 可変の座標・輪郭・送り・寸法の差分（V）
    Avar,
    Gvar,
    Hvar,
    Mvar,
    /// 縦書きの送りと原点（V1）
    Vhea,
    Vmtx,
    Vorg,
}

/// 使う表の数。
const TABLES: usize = Table::Vorg as usize + 1;

/// 名前から表の番号。
fn table_of(tag: &[u8]) -> Option<Table> {
    Some(match tag {
        b"head" => Table::Head,
        b"hhea" => Table::Hhea,
        b"hmtx" => Table::Hmtx,
        b"maxp" => Table::Maxp,
        b"cmap" => Table::Cmap,
        b"name" => Table::Name,
        b"OS/2" => Table::Os2,
        b"post" => Table::Post,
        b"STAT" => Table::Stat,
        b"fvar" => Table::Fvar,
        b"sbix" => Table::Sbix,
        b"glyf" => Table::Glyf,
        b"loca" => Table::Loca,
        b"CFF " => Table::Cff,
        b"GDEF" => Table::Gdef,
        b"GSUB" => Table::Gsub,
        b"GPOS" => Table::Gpos,
        b"kern" => Table::Kern,
        b"morx" => Table::Morx,
        b"kerx" => Table::Kerx,
        b"ankr" => Table::Ankr,
        b"trak" => Table::Trak,
        b"feat" => Table::Feat,
        b"ltag" => Table::Ltag,
        b"avar" => Table::Avar,
        b"gvar" => Table::Gvar,
        b"HVAR" => Table::Hvar,
        b"MVAR" => Table::Mvar,
        b"vhea" => Table::Vhea,
        b"vmtx" => Table::Vmtx,
        b"VORG" => Table::Vorg,
        _ => return None,
    })
}

/// 書体 1 つの、使う表の範囲（ファイルの頭から。長さ 0 はない表）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TableDir {
    at: [u32; TABLES],
    len: [u32; TABLES],
}

impl Plain for TableDir {}

impl TableDir {
    /// 表の中身（ない・ファイルの外なら `None`。空の表もないとみなす）。
    pub(crate) fn get<'a>(&self, file: &'a [u8], t: Table) -> Option<&'a [u8]> {
        let (&at, &len) = (self.at.get(t as usize)?, self.len.get(t as usize)?);
        let d = clipped(file, usize::try_from(at).ok()?, usize::try_from(len).ok()?);
        if d.is_empty() { None } else { Some(d) }
    }

    /// 一覧に書いてある位置と長さ（ない表は 0 と 0。同じ表を指す書体を見分けるのに使う）。
    pub(crate) fn place(&self, t: Table) -> [u32; 2] {
        [&self.at, &self.len].map(|v| v.get(t as usize).copied().unwrap_or(0))
    }
}

/// 入れ物の頭を読んだもの。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Container<'a> {
    file: &'a [u8],
    /// TTC の、書体ごとの表の一覧の位置（1 書体のファイルなら `None`）
    offsets: Option<Records<'a>>,
    /// ファイルが言う書体の数（1 書体のファイルなら 1。読むのは [`Container::faces`] 個だけ）
    pub(crate) claimed: u32,
}

/// 1 書体の sfnt の頭か（TrueType の輪郭・CFF の輪郭・Apple の `true`。`typ1` は輪郭が読めないので入れない）。
fn is_sfnt(version: &[u8]) -> bool {
    matches!(version, [0, 1, 0, 0] | b"OTTO" | b"true")
}

impl<'a> Container<'a> {
    /// ファイルの頭を読む。フォントでなければ `None`。
    pub(crate) fn read(file: &'a [u8]) -> Option<Container<'a>> {
        let magic = cut(file, 0, 4)?;
        if is_sfnt(magic) {
            return Some(Container { file, offsets: None, claimed: 1 });
        }
        // TTC の版は 1.0 と 2.0（2.0 は署名の欄が後ろに付くだけ）
        if magic != b"ttcf" || !matches!(u16_at(file, 4)?, 1 | 2) {
            return None;
        }
        let claimed = u32_at(file, 8)?;
        let count = claimed.min(MAX_COLLECTION_FACES);
        let offsets = Records::new(file, 12, usize::try_from(count).ok()?, 4);
        Some(Container { file, offsets: Some(offsets), claimed })
    }

    /// 読む書体の数（[`MAX_COLLECTION_FACES`] まで。位置の並びが途中で切れていれば、ある分だけ）。
    pub(crate) fn faces(&self) -> usize {
        self.offsets.map_or(1, |o| o.len())
    }

    /// `i` 番目の書体の表の一覧を読む（一覧の 1 行ごとに払う）。sfnt の頭でなければ `None`。
    pub(crate) fn tables(&self, budget: &Budget<'_>, i: usize) -> Result<Option<TableDir>, Error> {
        budget.spend(cost::FONT_FACE)?;
        let at = match &self.offsets {
            None => 0,
            Some(o) => match o.get(i).and_then(|r| offset32_at(r, 0)) {
                Some(at) => at,
                None => return Ok(None),
            },
        };
        let Some(head) = cut(self.file, at, 12) else { return Ok(None) };
        if !clipped(head, 0, 4).first_chunk::<4>().is_some_and(|v| is_sfnt(v)) {
            return Ok(None);
        }
        let count = u32::from(u16_at(head, 4).unwrap_or(0)).min(MAX_TABLES);
        let rows = Records::new(self.file, at.saturating_add(12), usize::try_from(count).unwrap_or(0), 16);
        let mut t = TableDir { at: [0; TABLES], len: [0; TABLES] };
        budget.spend(cost::OP_STEP.saturating_mul(rows.len() as u64))?;
        for k in 0..rows.len() {
            let Some(row) = rows.get(k) else { break };
            let Some(which) = table_of(clipped(row, 0, 4)) else { continue };
            let (Some(at), Some(len)) = (u32_at(row, 8), u32_at(row, 12)) else { continue };
            if let (Some(a), Some(l)) = (t.at.get_mut(which as usize), t.len.get_mut(which as usize))
                && *l == 0
            {
                (*a, *l) = (at, len);
            }
        }
        Ok(Some(t))
    }
}

#[cfg(test)]
mod tests;
