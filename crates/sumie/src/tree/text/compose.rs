//! `text` 1 つを組む：字のたどり（S）→ 位置の割り当て（L）→ 組版（H）→ 並べ方（L）→ 輪郭 → 外接矩形。見積もりの段と木を作る段の両方が、
//! この [`TextMaker`] を同じ順に呼ぶ。だから、払う手間と確保は 2 つの段で同じになる。
//!
//! 同じ中身の `text` は 1 度だけ組む。覚えは 2 段で、どちらの鍵も、結果を決めるものの全部を値のまま比べる。`use` の写しでも、影の木の中で
//! 当たる規則や % の基準が違えば値が変わるので、別の組になる。
//!
//! - 組んだ形の全部（[`TextMaker::blocks`]）：字・要素の形と位置の数・`direction` と `unicode-bidi`・行の向き・値の組・画面への倍率
//! - 組版の結果（[`TextMaker::shapes`]）：字と、位置の割り当てが付けた印・双方向の段と要素の境・立て方・値の組。組版は位置の数と倍率に依らない
//!   ので、倍率だけ違う `use` や、場所だけ違う同じ文（地図や図の札）では、手間の大半の組版をやり直さない

use super::values::{TextRows, ValueStore, bidi_way, fallbacks, number_words};
use super::{GlyphPiece, LinearRec, TextParts, later, outlines::OutlineTable};
use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::textflow::{FlowIds, TextFlow};
use crate::doc::walk::{TextStart, WalkItem};
use crate::error::{Error, Later};
use crate::font::OutlineKey;
use crate::font::fallback::FontSelector;
use crate::font::name::NameKind;
use crate::font::set::{FaceId, FontSet};
use crate::font::sfnt::Table;
use crate::font::var::Variations;
use crate::geom::{Point, Rect, Transform};
use crate::math;
use crate::mem::{Frozen, Interner, MVec, Memo, Plain, stable_sort};
use crate::report::{Added, MissingChar, WarningKind};
use crate::text::bidi::{BidiMark, BidiWay, settle_levels};
use crate::text::book::StyleBook;
use crate::text::input::{TextChar, WritingMode};
use crate::text::layout::{
    CharPlace, PlaceSpan, TextLayout, TextPiece, arrange_text, assign_places, main_px, text_scale, turn_of,
    usable_scale,
};
use crate::text::shape::{MainFont, Shaper, TextDocs};
use crate::text::shaped::{RunGlyph, ShapedRun, ShapedText, glyph_flags, marks};
use crate::text::{GlyphItem, LinearNo};

/// 組んだ `text` 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::tree) struct TextBlock {
    /// 部分の範囲（[`TextMaker::parts`]。始めと数）
    parts: [u32; 2],
    /// 見つからなかった字の範囲（[`TextMaker::lost`]。始めと数）
    lost: [u32; 2],
    /// `text` 全体の外接矩形（`text` の座標系。空なら箱がない）。面積のある字があればその和、なければ、最後のかけらの、面積のない箱（Chrome と
    /// 同じ）
    pub(in crate::tree) bounds: Rect,
    /// 大きさを中身で決める文書の箱（送り × 書体の高さ。ADR-58）
    pub(in crate::tree) advance_box: Rect,
    /// 画面への倍率（使えない倍率は 1。画面の単位の線の太さと破線を割る）
    pub(in crate::tree) scale: f64,
    /// 警告の印（[`warn`]）
    warn: u32,
    /// 組んで初めてわかる、まだ描かない機能（[`later::of_runs`] の番号。0 ならなし）
    later: u32,
}

impl Plain for TextBlock {}

/// 組んだ `text` の中の、同じ要素の直の字の続き（節 1 つになる）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::tree) struct BlockPart {
    /// 要素（[`TextFlow::elems`] の番号）と、頭の字（[`TextFlow::chars`] の番号）
    pub(in crate::tree) elem: u32,
    pub(in crate::tree) from: u32,
    /// 字形の項目とかけら（[`TextParts`] の範囲。始めと数。描く字形がなければ数が 0）
    pub(in crate::tree) glyphs: [u32; 2],
    pub(in crate::tree) pieces: [u32; 2],
    /// 描く字の形の外接矩形（`text` の座標系）
    pub(in crate::tree) bounds: Rect,
    /// 画面での大きさが 0 でない（1 か 0。要素の値で決まる）
    pub(in crate::tree) sized: u32,
    pad: u32,
}

impl Plain for BlockPart {}

/// 組んだ `text` の警告の印（要素ごとに 1 度ずつ報告に載せる）。
mod warn {
    pub(super) const BROKEN: u32 = 1 << 0;
    pub(super) const LIMIT: u32 = 1 << 1;
    pub(super) const SCRIPT: u32 = 1 << 2;
}

/// 印と、報告の種類。
const WARNS: [(u32, WarningKind); 3] = [
    (warn::BROKEN, WarningKind::BrokenGlyph),
    (warn::LIMIT, WarningKind::ShapingLimit),
    (warn::SCRIPT, WarningKind::UnsupportedScript),
];

/// 報告に載せる、見つからなかった字の種類の頭打ち（版に入る定数。符号位置の小さい方から残す）。
const MOST_MISSING: usize = 4096;

/// 見つからなかった字 1 つと、その数。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LostChar {
    c: char,
    count: u32,
}

impl Plain for LostChar {}

/// 覚えた組版の結果（[`TextMaker::shaped_runs`]・[`TextMaker::shaped_glyphs`] の範囲。始めと数）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KnownShape {
    runs: [u32; 2],
    glyphs: [u32; 2],
}

impl Plain for KnownShape {}

/// 上の高さに 15% を足す書体の家（Chrome が macOS でだけ足す。B13）。
const TALLER: [&[u8]; 3] = [b"Times", b"Helvetica", b"Courier"];

/// `text` を組む道具。文書に 1 つ作って（[`with_maker`]）、描く順に使い回す。誤り（中止・上限）を返したら、そのあとは使わない。
pub(in crate::tree) struct TextMaker<'r, 'a, 'b> {
    budget: &'b Budget<'b>,
    set: &'a FontSet,
    ids: FlowIds,
    values: ValueStore<'b>,
    fonts: &'r mut FontParts<'a, 'b>,
    shaper: &'r mut Shaper<'a, 'b>,
    /// [`TALLER`] の家の番号
    taller: [Option<u32>; 3],
    outlines: OutlineTable<'a, 'b>,
    linear_keys: Interner<'b, u32>,
    linears: MVec<'b, LinearRec>,
    glyphs: MVec<'b, GlyphItem>,
    pieces: MVec<'b, GlyphPiece>,
    parts: MVec<'b, BlockPart>,
    /// 鍵ごとの、組んだ結果
    blocks: Memo<'b, TextBlock>,
    /// 鍵ごとの、組版の結果
    shapes: Memo<'b, KnownShape>,
    shaped_runs: MVec<'b, ShapedRun>,
    shaped_glyphs: MVec<'b, RunGlyph>,
    key: MVec<'b, u32>,
    /// 組んだ結果ごとの、見つからなかった字
    lost: MVec<'b, LostChar>,
    /// 書体ごとの、使った印（[`FontSet::faces`] の並び）
    used: MVec<'b, bool>,
    /// 見つからなかった字の、文書の全部での数
    missing_keys: Interner<'b, u32>,
    missing: MVec<'b, MissingChar>,
    /// 警告の種類ごとの、`text` の位置（同じ要素は 1 度。`use` の写しでも足さない）
    warned: Interner<'b, u32>,
    warns: [MVec<'b, u64>; WARNS.len()],
    /// 開いた要素の、字の範囲の終わりの積み上げ（木に入れる段が借りる。[`TextMaker::lend_ends`]）
    ends: MVec<'b, u32>,
}

/// [`TextMaker::finish`] の答え。
pub(in crate::tree) struct TextOut<'b> {
    pub(in crate::tree) parts: TextParts,
    pub(in crate::tree) fonts: Frozen<FaceId>,
    pub(in crate::tree) missing: Frozen<MissingChar>,
    warns: [MVec<'b, u64>; WARNS.len()],
}

impl<'b> TextOut<'b> {
    /// 文字のない文書。
    pub(in crate::tree) fn none(budget: &'b Budget<'b>) -> TextOut<'b> {
        TextOut {
            parts: TextParts::EMPTY,
            fonts: Frozen::empty(),
            missing: Frozen::empty(),
            warns: WARNS.map(|_| MVec::new(budget)),
        }
    }

    /// 報告に足す警告。
    pub(in crate::tree) fn added(&self) -> [Added<'_>; WARNS.len()] {
        let [a, b, c] = &self.warns;
        let [x, y, z] = WARNS.map(|(_, kind)| kind);
        [(x, a.as_slice()), (y, b.as_slice()), (z, c.as_slice())]
    }

    /// 木と報告が持ち続ける量。
    pub(in crate::tree) fn held_bytes(&self) -> u64 {
        self.parts.table_bytes().saturating_add(self.fonts.bytes()).saturating_add(self.missing.bytes())
    }
}

/// 書体を選ぶ道具（組み手に渡す [`TextDocs`] の中身）。
struct FontParts<'a, 'b> {
    selector: FontSelector<'a, 'b>,
    book: StyleBook<'b>,
    variations: Variations<'b>,
}

impl<'a, 'b> FontParts<'a, 'b> {
    fn docs(&mut self) -> TextDocs<'_, 'a, 'b> {
        TextDocs { selector: &mut self.selector, book: &mut self.book, variations: &mut self.variations }
    }
}

/// [`TextMaker`] を作って `f` に渡す。覚えが大きいので、段ごとに別の関数の枠に置く。
#[inline(never)]
pub(in crate::tree) fn with_maker<'a, 'b, R>(
    d: &'a Document<'_>,
    set: &'a FontSet,
    budget: &'b Budget<'b>,
    f: &mut dyn FnMut(&mut TextMaker<'_, 'a, 'b>) -> Result<R, Error>,
) -> Result<R, Error> {
    let mut fonts = font_parts(d, set, budget);
    with_shaper(set, budget, &mut fonts, f)
}

#[inline(never)]
fn font_parts<'a, 'b>(d: &'a Document<'_>, set: &'a FontSet, budget: &'b Budget<'b>) -> FontParts<'a, 'b> {
    FontParts {
        selector: FontSelector::new(budget, set, fallbacks(&d.fonts)),
        book: StyleBook::new(budget),
        variations: Variations::new(budget),
    }
}

#[inline(never)]
fn with_shaper<'a, 'b, R>(
    set: &'a FontSet,
    budget: &'b Budget<'b>,
    fonts: &mut FontParts<'a, 'b>,
    f: &mut dyn FnMut(&mut TextMaker<'_, 'a, 'b>) -> Result<R, Error>,
) -> Result<R, Error> {
    let mut shaper = Shaper::new(budget, set);
    with_tables(set, budget, fonts, &mut shaper, f)
}

#[inline(never)]
fn with_tables<'a, 'b, R>(
    set: &'a FontSet,
    budget: &'b Budget<'b>,
    fonts: &mut FontParts<'a, 'b>,
    shaper: &mut Shaper<'a, 'b>,
    f: &mut dyn FnMut(&mut TextMaker<'_, 'a, 'b>) -> Result<R, Error>,
) -> Result<R, Error> {
    let mut taller = [None; 3];
    for (slot, name) in taller.iter_mut().zip(TALLER) {
        *slot = set.find(budget, NameKind::Family, name)?;
    }
    let mut used = MVec::new(budget);
    used.resize_to(set.faces().len(), false)?;
    let mut maker = empty_maker(set, budget, fonts, shaper, taller, used);
    f(&mut maker)
}

/// 覚えも表も空の道具（組み立てを別の関数の枠に置く）。
#[inline(never)]
fn empty_maker<'t, 'a, 'b>(
    set: &'a FontSet,
    budget: &'b Budget<'b>,
    fonts: &'t mut FontParts<'a, 'b>,
    shaper: &'t mut Shaper<'a, 'b>,
    taller: [Option<u32>; 3],
    used: MVec<'b, bool>,
) -> TextMaker<'t, 'a, 'b> {
    TextMaker {
        budget,
        set,
        ids: FlowIds::new(),
        values: ValueStore::new(budget),
        fonts,
        shaper,
        taller,
        outlines: OutlineTable::new(budget, set),
        linear_keys: Interner::new(budget),
        linears: MVec::new(budget),
        glyphs: MVec::new(budget),
        pieces: MVec::new(budget),
        parts: MVec::new(budget),
        blocks: Memo::new(budget),
        shapes: Memo::new(budget),
        shaped_runs: MVec::new(budget),
        shaped_glyphs: MVec::new(budget),
        key: MVec::new(budget),
        lost: MVec::new(budget),
        used,
        missing_keys: Interner::new(budget),
        missing: MVec::new(budget),
        warned: Interner::new(budget),
        warns: WARNS.map(|_| MVec::new(budget)),
        ends: MVec::new(budget),
    }
}

/// 組んだ `text`：字のたどりの結果（写しごとの値）と、組んだ形（写しで分け合う）。
pub(in crate::tree) struct Composed<'r, 'b> {
    pub(in crate::tree) flow: &'r TextFlow<'b>,
    pub(in crate::tree) block: TextBlock,
    /// まだ描かない機能と、使う要素の節
    pub(in crate::tree) later: Option<(Later, u32)>,
}

/// 字の語に足す印（字は 21 ビット）。
const TOP_BIT: u32 = 1 << 31;

const EMPTY_BLOCK: TextBlock = TextBlock {
    parts: [0; 2],
    lost: [0; 2],
    bounds: Rect::EMPTY,
    advance_box: Rect::EMPTY,
    scale: 1.0,
    warn: 0,
    later: 0,
};

impl<'b> TextMaker<'_, '_, 'b> {
    /// 字のたどりが読むプロパティの番号。
    pub(in crate::tree) fn ids(&self) -> &FlowIds {
        &self.ids
    }

    /// 描く `text`（`item`。字のたどりの結果は `flow`）を組む。
    #[inline(never)]
    pub(in crate::tree) fn compose_text<'r>(
        &mut self,
        d: &Document<'_>,
        item: &WalkItem,
        start: &TextStart,
        flow: &'r TextFlow<'b>,
    ) -> Result<Composed<'r, 'b>, Error> {
        let budget = self.budget;
        let later = later::of_flow(flow, budget)?;
        if later.is_some() || flow.chars.is_empty() {
            return Ok(Composed { flow, block: EMPTY_BLOCK, later });
        }
        // `text` の座標系から文書の画素まで（根の viewBox を含み、書き出しの倍率を含まない）
        let ctm = start.place.then(&item.ctm);
        let scale = text_scale([ctm.a, ctm.b, ctm.c, ctm.d]);
        let mut rows = self.values.copy_text(d, flow, scale);
        let rows = rows.as_mut().map_err(|e| *e)?;
        self.write_key(flow, rows, scale)?;
        let block = match self.blocks.get(self.key.as_slice())? {
            Some(known) => known,
            None => {
                let block = self.build_block(flow, rows, scale)?;
                self.blocks.put(block)?;
                block
            }
        };
        self.note_block(d, item.node, &block)?;
        if self.ends.capacity() < flow.elems.len() {
            self.ends = MVec::with_capacity(budget, flow.elems.len())?;
        }
        Ok(Composed { flow, block, later: later::of_code(block.later).map(|l| (l, item.node)) })
    }

    /// 要素の数だけの容量のある、空の積み上げを貸す（使い終わったら [`TextMaker::take_back`] で返す。見積もりの段でも同じ確保になるよう、
    /// 組む所で取っておく）。
    pub(in crate::tree) fn lend_ends(&mut self) -> MVec<'b, u32> {
        core::mem::replace(&mut self.ends, MVec::new(self.budget))
    }

    pub(in crate::tree) fn take_back(&mut self, mut ends: MVec<'b, u32>) {
        ends.clear();
        self.ends = ends;
    }

    /// 組んだ結果の、見つからなかった字と警告を、文書の分に足す。
    fn note_block(&mut self, d: &Document<'_>, node: u32, block: &TextBlock) -> Result<(), Error> {
        let budget = self.budget;
        for l in super::part(self.lost.as_slice(), block.lost) {
            budget.spend(cost::OP_STEP)?;
            let count = u64::from(l.count);
            let (no, new) = self.missing_keys.number(&[u32::from(l.c)])?;
            if new {
                self.missing.push(MissingChar::new(l.c, count))?;
            } else if let Some(m) = self.missing.get_mut(no as usize) {
                m.count = m.count.saturating_add(count);
            }
        }
        for ((bit, _), at) in WARNS.iter().zip(&mut self.warns) {
            if block.warn & bit != 0 && self.warned.number(&[node, *bit])?.1 {
                at.push(d.xml.node(node).map_or(0, |n| u64::from(n.pos)))?;
            }
        }
        Ok(())
    }

    /// 組んだ `text` の部分（描く順）。
    pub(in crate::tree) fn parts_of(&self, block: &TextBlock) -> &[BlockPart] {
        super::part(self.parts.as_slice(), block.parts)
    }

    /// 木の表と報告の中身にする（道具の表は空になる）。
    #[inline(never)]
    pub(in crate::tree) fn finish(&mut self) -> Result<TextOut<'b>, Error> {
        let budget = self.budget;
        let parts = TextParts {
            glyphs: fitted(&mut self.glyphs)?,
            pieces: fitted(&mut self.pieces)?,
            lines: Frozen::empty(),
            outlines: fitted(&mut self.outlines.rows)?,
            linears: fitted(&mut self.linears)?,
            verbs: fitted(&mut self.outlines.verbs)?,
            coords: fitted(&mut self.outlines.coords)?,
        };
        budget.spend(cost::OP_STEP)?;
        stable_sort(budget, self.missing.as_mut_slice(), |x, y| x.c < y.c)?;
        self.missing.truncate(MOST_MISSING);
        let mut count = 0usize;
        for &used in self.used.as_slice() {
            budget.spend(cost::OP_STEP)?;
            count = count.saturating_add(usize::from(used));
        }
        let mut fonts = MVec::with_capacity(budget, count)?;
        for (face, &used) in self.set.faces().iter().zip(self.used.as_slice()) {
            budget.spend(cost::OP_STEP)?;
            if used {
                fonts.push(*face)?;
            }
        }
        let warns = core::mem::replace(&mut self.warns, WARNS.map(|_| MVec::new(budget)));
        Ok(TextOut { parts, fonts: fonts.freeze(), missing: fitted(&mut self.missing)?, warns })
    }

    /// 組んだ形を決めるものの全部を、語の並びにする（数を先に書くので、違うものが同じ並びになることはない）。
    fn write_key(&mut self, flow: &TextFlow<'_>, rows: &TextRows<'_>, scale: f64) -> Result<(), Error> {
        let counts = [flow.chars.len(), rows.styles().len(), rows.spans.len(), flow.nums.len()].map(|n| self.index(n));
        let [chars, styles, spans, nums] = counts;
        let key = &mut self.key;
        key.clear();
        key.append_slice(&[chars?, styles?, spans?, nums?])?;
        key.append_slice(&number_words(scale))?;
        key.append_slice(rows.style_nos.as_slice())?;
        // 要素は、替わる所だけ（続きの字の数の和が字の数なので、終わりがわかる）
        let (mut elem, mut same) = (u32::MAX, 0u32);
        for c in flow.chars.as_slice() {
            if c.elem != elem && same != 0 {
                key.append_slice(&[elem, same])?;
                same = 0;
            }
            (elem, same) = (c.elem, same.saturating_add(1));
            key.push(u32::from(c.c) | if c.first != 0 { TOP_BIT } else { 0 })?;
        }
        key.append_slice(&[elem, same])?;
        for (s, e) in rows.spans.as_slice().iter().zip(flow.elems.as_slice()) {
            for r in [s.chars, s.x, s.y, s.dx, s.dy, s.rotate] {
                key.append_slice(&[r.from, r.to])?;
            }
            key.append_slice(&number_words(s.length))?;
            key.append_slice(&[span_word(s, bidi_way(flow, e), rows.mode), e.values])?;
        }
        // 数は、上の語の `unicode-bidi` でわかる
        for s in rows.bidi.as_slice() {
            key.push(s.parent)?;
        }
        for &x in flow.nums.as_slice() {
            key.append_slice(&number_words(x))?;
        }
        Ok(())
    }

    /// 組版の結果を決めるもの（字・印・値の組）の全部を、語の並びにする。
    #[inline(never)]
    fn write_shape_key(&mut self, rows: &TextRows<'_>) -> Result<(), Error> {
        // 字の数は 2³¹ に届かない（[`settle_levels`] が断る）
        let directed = if rows.directed { TOP_BIT } else { 0 };
        let counts = [self.index(rows.chars.len())? | directed, self.index(rows.styles().len())?];
        let key = &mut self.key;
        key.clear();
        key.append_slice(&counts)?;
        key.append_slice(rows.style_nos.as_slice())?;
        let (mut style, mut same) = (u32::MAX, 0u32);
        for c in rows.chars.as_slice() {
            if c.style != style && same != 0 {
                key.append_slice(&[style, same])?;
                same = 0;
            }
            (style, same) = (c.style, same.saturating_add(1));
            key.push(char_word(c))?;
        }
        key.append_slice(&[style, same])
    }

    /// 字を組む（同じ字と値の組は、文書で 1 度だけ）。
    #[inline(never)]
    fn shape_once(&mut self, rows: &TextRows<'_>) -> Result<ShapedText<'b>, Error> {
        self.write_shape_key(rows)?;
        if let Some(known) = self.shapes.get(self.key.as_slice())? {
            return self.known_shape(known);
        }
        let out = self.shaper.shape_text(&mut self.fonts.docs(), &self.values.input(rows))?;
        self.keep_shape(&out)?;
        Ok(out)
    }

    /// 覚えた組版の結果の写し。
    #[inline(never)]
    fn known_shape(&self, known: KnownShape) -> Result<ShapedText<'b>, Error> {
        let runs = super::part(self.shaped_runs.as_slice(), known.runs);
        let glyphs = super::part(self.shaped_glyphs.as_slice(), known.glyphs);
        let mut out = ShapedText {
            runs: MVec::with_capacity(self.budget, runs.len())?,
            glyphs: MVec::with_capacity(self.budget, glyphs.len())?,
        };
        out.runs.append_slice(runs)?;
        out.glyphs.append_slice(glyphs)?;
        Ok(out)
    }

    /// 組版の結果を、いまの鍵で覚える。
    #[inline(never)]
    fn keep_shape(&mut self, out: &ShapedText<'_>) -> Result<(), Error> {
        let known = KnownShape {
            runs: [self.index(self.shaped_runs.len())?, self.index(out.runs.len())?],
            glyphs: [self.index(self.shaped_glyphs.len())?, self.index(out.glyphs.len())?],
        };
        self.shaped_runs.append_slice(out.runs.as_slice())?;
        self.shaped_glyphs.append_slice(out.glyphs.as_slice())?;
        self.shapes.put(known)
    }

    /// 祖先が書いた `font-size-adjust: from-font` を、書いた要素の書体の計量の数に直す。
    fn settle_adjust(&mut self, rows: &mut TextRows<'_>) -> Result<(), Error> {
        let mut i = 0usize;
        while let Some(b) = rows.borrowed(i) {
            self.budget.spend(cost::OP_STEP)?;
            i = i.saturating_add(1);
            let aspect = {
                let input = self.values.input(rows);
                let Some(style) = input.style(b.owner) else { continue };
                self.shaper.main_font(&mut self.fonts.docs(), &input, style)?.aspect
            };
            rows.set_adjust(b.style, aspect);
        }
        Ok(())
    }

    #[inline(never)]
    fn build_block(&mut self, flow: &TextFlow<'_>, rows: &mut TextRows<'b>, scale: f64) -> Result<TextBlock, Error> {
        let budget = self.budget;
        self.settle_adjust(rows)?;
        let places = settle_places(budget, flow, rows, scale)?;
        let isolates = settle_bidi(budget, flow, rows)?;
        let shaped = self.shape_once(rows)?;
        self.join_block(flow, rows, &shaped, (places.as_slice(), isolates.as_slice()), scale)
    }

    /// 組んだ字を並べて、表に入れる。
    #[inline(never)]
    fn join_block(
        &mut self,
        flow: &TextFlow<'_>,
        rows: &TextRows<'_>,
        shaped: &ShapedText<'_>,
        (places, isolates): (&[CharPlace], &[BidiMark]),
        scale: f64,
    ) -> Result<TextBlock, Error> {
        let budget = self.budget;
        let mut found = 0u32;
        for run in shaped.runs.as_slice() {
            budget.spend(cost::OP_STEP)?;
            found |= run.marks;
        }
        // 断る `text` は、使った書体も見つからない字も載せない
        if let Some(later) = later::of_runs(found) {
            return Ok(TextBlock { later, ..EMPTY_BLOCK });
        }
        for run in shaped.runs.as_slice() {
            budget.spend(cost::OP_STEP)?;
            if let Some(u) = self.used.get_mut(run.face.0 as usize) {
                *u = true;
            }
        }
        let input = self.values.input(rows);
        let layout = arrange_text(budget, &input, shaped, &rows.place(flow, scale), places, isolates)?;
        let lost = self.lost_chars(shaped, rows)?;
        let from = self.index(self.parts.len())?;
        let mut block = TextBlock { lost, scale: usable_scale(scale), ..EMPTY_BLOCK };
        if found & (marks::WARN_COMPLEX | marks::WARN_EMOJI) != 0 {
            block.warn |= warn::SCRIPT;
        }
        if found & marks::CAPPED != 0 {
            block.warn |= warn::LIMIT;
        }
        self.place_pieces(flow, rows, (shaped, &layout), scale, &mut block)?;
        block.parts = [from, self.index(self.parts.len())?.saturating_sub(from)];
        Ok(block)
    }

    fn index(&self, n: usize) -> Result<u32, Error> {
        u32::try_from(n).map_err(|_| self.budget.too_large())
    }

    /// かけらごとに、字形の項目を並べて、箱を足す。
    #[inline(never)]
    fn place_pieces(
        &mut self,
        flow: &TextFlow<'_>,
        rows: &TextRows<'_>,
        (shaped, layout): (&ShapedText<'_>, &TextLayout<'_>),
        scale: f64,
        block: &mut TextBlock,
    ) -> Result<(), Error> {
        let budget = self.budget;
        let mut part: Option<BlockPart> = None;
        let mut flat = Rect::EMPTY;
        for piece in layout.pieces.as_slice() {
            budget.spend(cost::TEXT_PIECE)?;
            let Some(head) = flow.chars.get(piece.chars.from as usize) else { continue };
            if part.is_none_or(|p| p.elem != head.elem) {
                self.close_part(part.take())?;
                let (glyphs, pieces) = (self.index(self.glyphs.len())?, self.index(self.pieces.len())?);
                let (elem, from) = (head.elem, piece.chars.from);
                let bounds = Rect::EMPTY;
                let (glyphs, pieces) = ([glyphs, 0], [pieces, 0]);
                part = Some(BlockPart { elem, from, glyphs, pieces, bounds, sized: 0, pad: 0 });
            }
            let turn = turn_of(piece.rotate);
            let style = flow.elems.get(head.elem as usize).map_or(0, |e| e.values);
            let tall = self.piece_height(rows, style, scale)?;
            if let Some(p) = &mut part {
                p.sized = u32::from(tall.is_some());
            }
            let tall = tall.unwrap_or((0.0, 0.0));
            let (shape, drawn) = self.add_glyphs(piece, turn, (shaped, layout), &mut block.warn)?;
            let own = reference_box(piece, turn, tall, &shape);
            if own.has_area() {
                block.bounds = block.bounds.union(&own);
            } else {
                flat = own;
            }
            self.add_cells(piece, turn, (shaped, layout), &mut block.advance_box)?;
            if let Some(p) = &mut part {
                p.bounds = p.bounds.union(&drawn);
            }
        }
        if block.bounds.is_empty() {
            block.bounds = flat;
        }
        self.close_part(part)
    }

    /// 続きを閉じて、部分に足す（描く字形がなくても足す：群の順は、字形のない部分でも決まる）。
    fn close_part(&mut self, part: Option<BlockPart>) -> Result<(), Error> {
        let Some(mut p) = part else { return Ok(()) };
        p.glyphs[1] = self.index(self.glyphs.len())?.saturating_sub(p.glyphs[0]);
        p.pieces[1] = self.index(self.pieces.len())?.saturating_sub(p.pieces[0]);
        self.parts.push(p)
    }

    /// かけらの箱の高さ（基準線から上と下。ユーザー単位）：要素の値の主な書体の高さに、画面での大きさを掛けて別々に四捨五入し、画面への
    /// 倍率で割る（B13）。代わりの書体で描く字や、縮めた大文字でも変わらない。画面での大きさが 0 なら None。
    fn piece_height(&mut self, rows: &TextRows<'_>, style: u32, scale: f64) -> Result<Option<(f64, f64)>, Error> {
        let input = self.values.input(rows);
        let Some(style) = input.style(style) else { return Ok(None) };
        let MainFont { face, coords, scale: adjust, .. } =
            self.shaper.main_font(&mut self.fonts.docs(), &input, style)?;
        let Some(face_data) = self.set.face(face) else { return Ok(None) };
        let heights = self.fonts.variations.heights(face_data, coords);
        let (px, s) = main_px(style, adjust, scale);
        let upem = f64::from(face_data.record().upem);
        if !(px > 0.0 && upem > 0.0) {
            return Ok(None);
        }
        let round = |v: f64| (v + 0.5).floor();
        // TrueType の書体の高さは、先に 1 em の 16.16 の固定小数に丸める。CFF の書体は丸めない（Chrome と同じ。大きさを掛けてちょうど .5 に
        // なる所の向きが決まる）
        let fixed = face_data.table(Table::Glyf).is_some();
        let em = |v: i32| if fixed { round(f64::from(v) * 65536.0 / upem) / 65536.0 } else { f64::from(v) / upem };
        let tall = |v: i32| round(em(v) * px);
        let (mut up, down) = (tall(heights.ascent), tall(heights.descent));
        if self.set.family_no(face).is_some_and(|f| self.taller.contains(&Some(f))) {
            up += round((up + down) * 0.15);
        }
        Ok(Some((up / s, down / s)))
    }

    /// 送りの箱（まとまりごとの送り × その書体の高さ。丸めない）を足す。
    fn add_cells(
        &mut self,
        piece: &TextPiece,
        turn: (f64, f64),
        (shaped, layout): (&ShapedText<'_>, &TextLayout<'_>),
        out: &mut Rect,
    ) -> Result<(), Error> {
        let (mut seen, mut tall) = (u32::MAX, (0.0, 0.0));
        for cell in piece.cells.of(layout.cells.as_slice()) {
            self.budget.spend(cost::TEXT_CELL)?;
            if cell.run != seen {
                seen = cell.run;
                let run = shaped.runs.get(cell.run as usize).zip(layout.runs.get(cell.run as usize));
                tall = run
                    .and_then(|(run, look)| {
                        let face = self.set.face(run.face)?;
                        let heights = self.fonts.variations.heights(face, run.coords);
                        let em = look.size / f64::from(face.record().upem);
                        Some((f64::from(heights.ascent) * em, f64::from(heights.descent) * em))
                    })
                    .unwrap_or((0.0, 0.0));
            }
            add_box(out, piece, turn, &advance(cell.from, cell.to, tall));
        }
        Ok(())
    }

    /// かけらの字形を項目にして、字の形の箱（かけらの中の u・v）と、描きうる所の箱（`text` の座標系）を返す。描きうる所は、描く変形そのもので
    /// 写す：かけらの原点が巨大でも、丸めで字の幅が消えない。
    fn add_glyphs(
        &mut self,
        piece: &TextPiece,
        turn: (f64, f64),
        (shaped, layout): (&ShapedText<'_>, &TextLayout<'_>),
        warned: &mut u32,
    ) -> Result<(Rect, Rect), Error> {
        let budget = self.budget;
        let from = self.index(self.glyphs.len())?;
        let (mut bounds, mut drawn) = (Rect::EMPTY, Rect::EMPTY);
        let mut linear: Option<(u32, LinearNo, [f64; 4])> = None;
        for placed in piece.glyphs.of(layout.glyphs.as_slice()) {
            budget.spend(cost::TEXT_GLYPH)?;
            let (Some(glyph), Some(run), Some(look)) = (
                shaped.glyphs.get(placed.glyph as usize),
                shaped.runs.get(placed.run as usize),
                layout.runs.get(placed.run as usize),
            ) else {
                continue;
            };
            if glyph.flags & glyph_flags::BLANK != 0 || look.size <= 0.0 {
                continue;
            }
            let key = OutlineKey { face: run.face, coords: run.coords, synth: look.synth, glyph: glyph.id };
            let outline = self.outlines.outline_no(&key, &mut self.fonts.variations)?;
            if self.outlines.is_broken(outline) {
                *warned |= warn::BROKEN;
            }
            let Some(rec) = self.outlines.row(outline).copied().filter(|r| r.verbs[1] != 0) else { continue };
            let (no, [a, b, c, d]) = match linear {
                Some((run, no, m)) if run == placed.run => (no, m),
                _ => {
                    let m = piece.linear(look.size);
                    let no = self.linear_no(m)?;
                    linear = Some((placed.run, no, m));
                    (no, m)
                }
            };
            bounds = bounds.union(&shape_box(piece, turn, (placed.x, placed.y), look.size, &swollen(&rec, 1.0)));
            let to = Transform { a, b, c, d, e: placed.x, f: placed.y };
            drawn = drawn.union(&swollen(&rec, BOLD_MITER).transformed(&to));
            self.glyphs.push(GlyphItem { outline, linear: no, x: placed.x, y: placed.y })?;
        }
        let n = self.index(self.glyphs.len())?.saturating_sub(from);
        if n != 0 {
            self.pieces.push(GlyphPiece { glyphs: [from, n], lines: [0; 2] })?;
        }
        Ok((bounds, drawn))
    }

    fn linear_no(&mut self, m: [f64; 4]) -> Result<LinearNo, Error> {
        let [a, b, c, d] = m.map(number_words);
        let (no, new) = self.linear_keys.number(&[a[0], a[1], b[0], b[1], c[0], c[1], d[0], d[1]])?;
        if new {
            self.linears.push(LinearRec(m))?;
        }
        Ok(LinearNo(no))
    }

    /// 書体が見つからなかった字を、続きの同じ字ごとにまとめる（前に組んだ `text` の行には足さない）。
    fn lost_chars(&mut self, shaped: &ShapedText<'_>, rows: &TextRows<'_>) -> Result<[u32; 2], Error> {
        let from = self.lost.len();
        for g in shaped.glyphs.as_slice() {
            self.budget.spend(cost::OP_STEP)?;
            if g.flags & glyph_flags::MISSING == 0 {
                continue;
            }
            let Some(c) = rows.chars.get(g.source as usize).map(|c| c.c) else { continue };
            let own = self.lost.len() > from;
            match self.lost.last_mut() {
                Some(last) if own && last.c == c => last.count = last.count.saturating_add(1),
                _ => self.lost.push(LostChar { c, count: 1 })?,
            }
        }
        let start = self.index(from)?;
        Ok([start, self.index(self.lost.len())?.saturating_sub(start)])
    }
}

/// 位置の割り当て（字に印を書くので、字だけを取り出して渡す）。
#[inline(never)]
fn settle_places<'b>(
    budget: &'b Budget<'b>,
    flow: &TextFlow<'_>,
    rows: &mut TextRows<'b>,
    scale: f64,
) -> Result<MVec<'b, CharPlace>, Error> {
    let mut chars = core::mem::replace(&mut rows.chars, MVec::new(budget));
    let places = assign_places(budget, &rows.place(flow, scale), rows.styles(), chars.as_mut_slice());
    rows.chars = chars;
    places
}

/// 双方向の段と、`unicode-bidi` の境（位置の割り当てのあと。塊の切れ目が要る）。
#[inline(never)]
fn settle_bidi<'b>(
    budget: &'b Budget<'b>,
    flow: &TextFlow<'_>,
    rows: &mut TextRows<'b>,
) -> Result<MVec<'b, BidiMark>, Error> {
    let mut chars = core::mem::replace(&mut rows.chars, MVec::new(budget));
    let input = rows.bidi_input(flow);
    let directed = input.directed();
    let marks = settle_levels(budget, &input, chars.as_mut_slice());
    (rows.chars, rows.directed) = (chars, directed);
    marks
}

/// 使った長さに詰めて写し、元を捨てる（木が持ち続ける量を、実際の量にする）。
fn fitted<T: Plain>(from: &mut MVec<'_, T>) -> Result<Frozen<T>, Error> {
    let empty = MVec::new(from.budget());
    let v = core::mem::replace(from, empty);
    let mut out: MVec<'_, T> = MVec::with_capacity(v.budget(), v.len())?;
    out.append_slice(v.as_slice())?;
    Ok(out.freeze())
}

/// 要素 1 つの、組んだ形の鍵の語：`textLength` の配り方・`text-anchor`・空白の残し方と、印の 1 バイト（`direction` 0 ビット・`unicode-bidi`
/// 1〜3・行の向き 5〜7）。組んだ形を変える値は、渡す値そのものを鍵に入れる：値の組の番号（[`FlowElem::values`]）は `text` ごとに 0 から振るので、
/// `direction` などが違っても同じになる。
///
/// [`FlowElem::values`]: crate::doc::textflow::FlowElem::values
fn span_word(s: &PlaceSpan, way: BidiWay, mode: WritingMode) -> u32 {
    let lines = u8::from(s.rtl) | (way as u8) << 1 | (mode as u8) << 5;
    packed([s.fit as u8, s.anchor as u8, s.keeps as u8, lines])
}

/// 字 1 つの、組版の結果の鍵の語：字 0〜20 ビット・段 21〜27・要素の境 28〜29・[`TextChar::apart`] 30・[`TextChar::placed`] 31。
fn char_word(c: &TextChar) -> u32 {
    let marks = if c.placed { TOP_BIT } else { 0 } | if c.apart { TOP_BIT >> 1 } else { 0 };
    u32::from(c.c) | u32::from(c.level) << 21 | (c.seam as u32) << 28 | marks
}

fn packed(b: [u8; 4]) -> u32 {
    u32::from_le_bytes(b)
}

/// かけらの中の送りの箱：u は `from` から `to`、v は基準線の `up` 上から `down` 下（幅か高さがなければ空）。
fn advance(from: f64, to: f64, (up, down): (f64, f64)) -> Rect {
    if to > from && up + down > 0.0 { Rect { x0: from, y0: -up, x1: to, y1: down } } else { Rect::EMPTY }
}

/// かけらの基準の箱（`text` の座標系）：送りの箱と字の形を足した箱を、横に伸ばしてから回す（Chrome の getBBox と同じ。描く字は回してから
/// 伸ばす）。幅のないかけら（見えない字だけのもの）と大きさ 0 の字のものは、回して幅と高さが出なければ、面積のない箱になる。
fn reference_box(piece: &TextPiece, turn: (f64, f64), (up, down): (f64, f64), shape: &Rect) -> Rect {
    let line = Rect { x0: 0.0, y0: -up, x1: math::max(piece.width, 0.0), y1: down };
    let sized = |r: &Rect| r.x1 > r.x0 && r.y1 > r.y0;
    let own = match (sized(&line), shape.is_empty()) {
        (true, _) => line.union(shape),
        (false, false) => *shape,
        (false, true) => line,
    };
    let own = Rect { x0: own.x0 * piece.stretch, x1: own.x1 * piece.stretch, ..own };
    let mut out = Rect::EMPTY;
    let own_size = TextPiece { stretch: 1.0, ..*piece };
    add_box(&mut out, &TextPiece { x: 0.0, y: 0.0, ..own_size }, turn, &own);
    // 直角に回した幅 0 の箱に、計算の誤差の幅を持たせない（置く前に比べるので、原点から遠い小さい字の箱は残る）
    let (w, h) = (out.x1 - out.x0, out.y1 - out.y0);
    if w <= h * THINNEST {
        out.x1 = out.x0;
    }
    if h <= w * THINNEST {
        out.y1 = out.y0;
    }
    let at = |x, y| own_size.point((1.0, 0.0), x, y);
    let ((x0, y0), (x1, y1)) = (at(out.x0, out.y0), at(out.x1, out.y1));
    Rect { x0, y0, x1, y1 }
}

/// 箱の短い辺が、長い辺のこの割合までなら、幅のない箱を回した計算の誤差とみる（2⁻⁴⁰）。
const THINNEST: f64 = 1.0 / 1_099_511_627_776.0;

/// 合成の太字の線の角（miter）の限り（ADR-227 (1)）：角は、線の幅の半分のこの倍まで出る。
const BOLD_MITER: f64 = 4.0;

/// 字の形の箱（1 em の座標。縦は上向き）を、合成の太字の線の幅の半分の `grow` 倍だけ広げる。
fn swollen(rec: &super::OutlineRec, grow: f64) -> Rect {
    let (b, by) = (rec.bounds, f64::from(rec.synth.bold) / 65536.0 / 2.0 * grow);
    if b.is_empty() { b } else { Rect { x0: b.x0 - by, y0: b.y0 - by, x1: b.x1 + by, y1: b.y1 + by } }
}

/// 原点が `at`（ユーザー単位）の字形の、字の形の箱 `b`（[`swollen`]）をかけらの中の u・v で返す。
fn shape_box(piece: &TextPiece, (cos, sin): (f64, f64), at: (f64, f64), size: f64, b: &Rect) -> Rect {
    if b.is_empty() {
        return Rect::EMPTY;
    }
    // 伸びが 0 なら、どの u も同じ所に来る
    let along = if piece.stretch == 0.0 { 0.0 } else { (at.0 - piece.x) / piece.stretch };
    let down = at.1 - piece.y;
    let (u, v) = (along * cos + down * sin, down * cos - along * sin);
    Rect { x0: u + size * b.x0, y0: v - size * b.y1, x1: u + size * b.x1, y1: v - size * b.y0 }
}

/// かけらの中の箱を、回して伸ばして、`text` の座標系の外接矩形に足す（空なら足さない）。
fn add_box(out: &mut Rect, piece: &TextPiece, turn: (f64, f64), b: &Rect) {
    if b.is_empty() {
        return;
    }
    for (u, v) in [(b.x0, b.y0), (b.x1, b.y0), (b.x0, b.y1), (b.x1, b.y1)] {
        let (x, y) = piece.point(turn, u, v);
        out.add(Point { x, y });
    }
}

#[cfg(test)]
mod tests;
