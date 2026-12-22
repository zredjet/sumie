//! `ankr`：字形ごとの、結ぶ所の点の並び（`kerx` の形 4 が番号で指す）。

use super::lookup::Lookup;
use crate::font::GlyphId;
use crate::font::bytes::{i16_at, tail, u32_at};

#[derive(Debug, Clone, Copy)]
pub(super) struct Anchors<'a> {
    at: Lookup<'a>,
    data: &'a [u8],
}

impl<'a> Anchors<'a> {
    pub(super) fn new(d: &'a [u8], glyphs: u16) -> Option<Anchors<'a>> {
        let part = |k: usize| usize::try_from(u32_at(d, k)?).ok().and_then(|o| tail(d, o));
        Some(Anchors { at: Lookup::new(part(4)?, 2, glyphs)?, data: part(8)? })
    }

    /// 字形 1 つの点を引くときの、探す分の歩数。
    pub(super) fn point_search(&self) -> u64 {
        self.at.search()
    }

    /// 字形の `k` 番目の点（書体の単位）。
    pub(super) fn point(&self, g: GlyphId, k: usize) -> Option<[i16; 2]> {
        let points = tail(self.data, self.at.u16(g)?.into())?;
        if k >= usize::try_from(u32_at(points, 0)?).ok()? {
            return None;
        }
        let at = k.checked_mul(4)?.checked_add(4)?;
        Some([i16_at(points, at)?, i16_at(points, at.checked_add(2)?)?])
    }
}
