//! 木の中の文字：「字形の並び」の節の中身（architecture.md §4.4）。描く段はフォントを知らず、ここの表だけを読む。
//!
//! - 節は [`PathNode`] をそのまま使う（[`SHAPE_GLYPHS`]。塗り・線・変形・破線・型紙の写し・群の範囲は図形の節と同じ道を通る）。
//!   `verbs`・`coords` の 2 つの範囲だけは読み替える：字形の項目（[`TextParts::glyphs`]）と、かけら（[`TextParts::pieces`]）の範囲
//! - かけらは、塗りと線を重ねる順の区切り：1 つのかけらの字の塗りの全部 → 線の全部 → 次のかけら。節のかけらは、節の字形の項目を
//!   順にすき間なく覆う（線の項目も、かけらの順に続けて並ぶ）
//! - 字形の項目は、輪郭（1 em の座標。縦は上向き）の番号・線形の変形の番号・原点。輪郭の命令と座標は、図形とは別の置き場に置く
//!   （[`TextParts::verbs`]・[`TextParts::coords`]。見積もりの段で同じ表を作って数えるので、図形の量に依らせない）
//! - 飾りの線（M6）は節にせず、かけらの中の線の項目（[`TextLine`]）にする。M5 では 0 個

use super::{PathNode, SHAPE_GLYPHS, Tree};
use crate::font::Synth;
use crate::geom::{PathRef, Rect};
use crate::mem::{Frozen, Plain};
use crate::text::{GlyphItem, LinearNo, OutlineNo};

pub(super) mod compose;
mod outlines;
mod plain;
mod values;

/// 輪郭の表の 1 つ（[`OutlineNo`] が指す。鍵は `font::OutlineKey`）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "木を作る段が作り、P が読む")]
pub(crate) struct OutlineRec {
    /// 命令と座標の範囲（[`TextParts::verbs`]・[`TextParts::coords`]。1 em の座標。縦は上向き。壊れた字形は空）
    pub(crate) verbs: [u32; 2],
    pub(crate) coords: [u32; 2],
    /// 傾けたあとの輪郭の外接矩形（同じ座標。傾けた字は制御点まで含む。太らせる幅は含まない。空の輪郭は [`Rect::EMPTY`]）
    pub(crate) bounds: Rect,
    /// 合成の量。輪郭には掛けていない：描く段が、傾けてから太らせる
    pub(crate) synth: Synth,
}

impl Plain for OutlineRec {}

/// 線形の変形 [a, b, c, d]（[`LinearNo`] が指す）：1 em の座標（縦は上向き）→ 節の座標（縦は下向き）。文字の大きさ・`rotate`・
/// `textLength` の伸び縮みまで入っている。原点は字形の項目にある。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "木を作る段が作り、P が読む")]
pub(crate) struct LinearRec(pub(crate) [f64; 4]);

impl Plain for LinearRec {}

/// かけら 1 つ（範囲は始めと数）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "木を作る段が作り、P が読む")]
pub(crate) struct GlyphPiece {
    /// 字形の項目（[`TextParts::glyphs`]）
    pub(crate) glyphs: [u32; 2],
    /// 線の項目（[`TextParts::lines`]。描く順＝ [`TextLine::before`] の昇順）
    pub(crate) lines: [u32; 2],
}

impl Plain for GlyphPiece {}

/// 飾りの線の項目（M6 の単位 D が作る。M5 では置き場だけ）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "M6 の単位 D が作る")]
pub(crate) struct TextLine {
    /// 見た目（塗り・線・幅など）の番号（表は M6 の単位 D が足す）
    pub(crate) look: u32,
    /// この番号の字形の項目の前に描く（[`TextParts::glyphs`] の番号。かけらの字形の終わりなら、字のあと）
    pub(crate) before: u32,
    /// 形（[`TextParts::verbs`]・[`TextParts::coords`] の範囲。節の座標）
    pub(crate) verbs: [u32; 2],
    pub(crate) coords: [u32; 2],
}

impl Plain for TextLine {}

/// 木の中の文字の表。文字のない木では、どれも空（確保しない）。
#[derive(Debug)]
pub(crate) struct TextParts {
    /// 字形の項目（節ごと・かけらごとに続けて。`use` で展開した節は、組んだ結果が同じなら同じ範囲を指す）
    pub(crate) glyphs: Frozen<GlyphItem>,
    pub(crate) pieces: Frozen<GlyphPiece>,
    pub(crate) lines: Frozen<TextLine>,
    pub(crate) outlines: Frozen<OutlineRec>,
    pub(crate) linears: Frozen<LinearRec>,
    /// 輪郭の命令と座標
    pub(crate) verbs: Frozen<u8>,
    pub(crate) coords: Frozen<f64>,
}

impl TextParts {
    /// 文字のない木。
    pub(crate) const EMPTY: TextParts = TextParts {
        glyphs: Frozen::empty(),
        pieces: Frozen::empty(),
        lines: Frozen::empty(),
        outlines: Frozen::empty(),
        linears: Frozen::empty(),
        verbs: Frozen::empty(),
        coords: Frozen::empty(),
    };

    /// 持ち続ける量（[`Tree::held_bytes`] に入る）。
    pub(super) fn table_bytes(&self) -> u64 {
        [
            self.glyphs.bytes(),
            self.pieces.bytes(),
            self.lines.bytes(),
            self.outlines.bytes(),
            self.linears.bytes(),
            self.verbs.bytes(),
            self.coords.bytes(),
        ]
        .iter()
        .fold(0u64, |a, &b| a.saturating_add(b))
    }

    fn path(&self, verbs: [u32; 2], coords: [u32; 2]) -> PathRef<'_> {
        PathRef { verbs: part(self.verbs.as_slice(), verbs), coords: part(self.coords.as_slice(), coords) }
    }

    /// 中身が同じか（[`Frozen`] は比べを持たない）。
    pub(crate) fn same_tables(&self, o: &TextParts) -> bool {
        self.glyphs.as_slice() == o.glyphs.as_slice()
            && self.pieces.as_slice() == o.pieces.as_slice()
            && self.lines.as_slice() == o.lines.as_slice()
            && self.outlines.as_slice() == o.outlines.as_slice()
            && self.linears.as_slice() == o.linears.as_slice()
            && self.verbs.as_slice() == o.verbs.as_slice()
            && self.coords.as_slice() == o.coords.as_slice()
    }
}

/// 「字形の並び」の節 1 つの中身（[`Tree::glyph_run`]）。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "P が読む")]
pub(crate) struct GlyphRun<'t> {
    parts: &'t TextParts,
    /// 字形の項目の全部（描く順。輪郭の型を集める・数えるときに使う）
    pub(crate) glyphs: &'t [GlyphItem],
    /// かけら（描く順）
    pub(crate) pieces: &'t [GlyphPiece],
}

#[allow(dead_code, reason = "P が読む")]
impl<'t> GlyphRun<'t> {
    /// 線の項目の数（かけらの線の範囲は続いている）。
    pub(crate) fn line_count(&self) -> u64 {
        let (Some(a), Some(z)) = (self.pieces.first(), self.pieces.last()) else { return 0 };
        u64::from(z.lines[0]).saturating_add(u64::from(z.lines[1])).saturating_sub(u64::from(a.lines[0]))
    }

    /// かけら 1 つの項目を、描く順に。
    pub(crate) fn piece_items(&self, p: &GlyphPiece) -> PieceItems<'t> {
        PieceItems {
            glyphs: part(self.parts.glyphs.as_slice(), p.glyphs),
            first: p.glyphs[0],
            lines: part(self.parts.lines.as_slice(), p.lines),
        }
    }
}

/// かけらの中の、描くもの 1 つ。
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "P が読む")]
pub(crate) enum PieceItem<'t> {
    /// 続きの字形（空にはならない）：塗りの全部 → 線の全部の順に描く（`paint-order` で逆にもなる）
    Glyphs(&'t [GlyphItem]),
    /// 飾りの線 1 本（M5 では出ない）
    Line(&'t TextLine),
}

/// [`GlyphRun::piece_items`] の歩き。
#[derive(Debug)]
#[allow(dead_code, reason = "P が読む")]
pub(crate) struct PieceItems<'t> {
    /// まだ返していない字形と、その頭の番号
    glyphs: &'t [GlyphItem],
    first: u32,
    lines: &'t [TextLine],
}

impl<'t> Iterator for PieceItems<'t> {
    type Item = PieceItem<'t>;

    fn next(&mut self) -> Option<PieceItem<'t>> {
        let next = self.lines.first();
        // 次の線までの字形の数（線がなければ残りの全部。番号がかけらの外の線は、かけらの端に置く）
        let run = match next {
            Some(l) => usize::try_from(l.before.saturating_sub(self.first)).unwrap_or(usize::MAX),
            None => usize::MAX,
        };
        if let Some((now, rest)) = self.glyphs.split_at_checked(run.min(self.glyphs.len()))
            && !now.is_empty()
        {
            self.glyphs = rest;
            self.first = self.first.saturating_add(u32::try_from(now.len()).unwrap_or(u32::MAX));
            return Some(PieceItem::Glyphs(now));
        }
        self.lines = self.lines.get(1..).unwrap_or(&[]);
        next.map(PieceItem::Line)
    }
}

/// 並びの範囲（始めと数。外なら空）。
fn part<T>(all: &[T], r: [u32; 2]) -> &[T] {
    let start = r[0] as usize;
    all.get(start..start.saturating_add(r[1] as usize)).unwrap_or(&[])
}

#[allow(dead_code, reason = "P が読む")]
impl Tree {
    /// 節が「字形の並び」なら、その中身（図形の節は None）。
    pub(crate) fn glyph_run(&self, n: &PathNode) -> Option<GlyphRun<'_>> {
        (n.shape == SHAPE_GLYPHS).then(|| GlyphRun {
            parts: &self.text,
            glyphs: part(self.text.glyphs.as_slice(), n.verbs),
            pieces: part(self.text.pieces.as_slice(), n.coords),
        })
    }

    /// 節 1 つを、描く節の数（`RenderLimits::render_nodes`）で数える量：図形は 1、字形の並びは字形と線の項目の数（空でも 1）。`use` の
    /// 写しは項目を分け合うので、節の数だけでは描く量がわからない。
    pub(crate) fn drawn_count(&self, n: &PathNode) -> u64 {
        self.glyph_run(n).map_or(1, |r| (r.glyphs.len() as u64).saturating_add(r.line_count()).max(1))
    }

    /// 輪郭（表の外なら None）。
    pub(crate) fn outline(&self, no: OutlineNo) -> Option<(&OutlineRec, PathRef<'_>)> {
        let rec = self.text.outlines.as_slice().get(no.0 as usize)?;
        Some((rec, self.text.path(rec.verbs, rec.coords)))
    }

    /// 線形の変形（表の外なら None）。
    pub(crate) fn linear(&self, no: LinearNo) -> Option<[f64; 4]> {
        self.text.linears.as_slice().get(no.0 as usize).map(|l| l.0)
    }

    /// 飾りの線の形。
    pub(crate) fn line_path(&self, l: &TextLine) -> PathRef<'_> {
        self.text.path(l.verbs, l.coords)
    }
}

#[cfg(test)]
mod tests;
