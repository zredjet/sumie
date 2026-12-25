//! 縦書きの送りと原点（M6 の単位 V1）の確かめ（[`font_verticals`]）。

use super::{Check, GlyphState, OutlineOutcome, VAR_GLYPH_WORK, VarAsk, locate_ask};
use crate::budget::{Budget, CANCEL_INTERVAL};
use crate::cancel::Cancel;
use crate::cost;
use crate::error::{Error, Resource, Stage};
use crate::font::outline::{Outlines, Scratch, State};
use crate::font::sfnt::Table;
use crate::font::var::Variations;
use crate::font::vert::{VertGlyph, VertTables};
use crate::font::{CoordsNo, FaceNo, GlyphId};
use crate::geom::{Point, Rect};
use crate::mem::MVec;

/// 字形 1 つの縦の値（書体の単位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertUnits {
    /// 縦の表がない書体
    FromHeights,
    /// 送りと、`VORG` の原点の高さ
    At { advance: u16, origin: i16 },
    /// 送りと、字形の箱の上の余白
    OverInk { advance: u16, bearing: i16 },
}

/// 字形 1 つの答え（[`font_verticals`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertAnswer<'a> {
    /// ファイルの中の書体の番号・字形の番号・指定の番号（可変でない書体は 0 だけ）
    pub face: u32,
    pub glyph: u16,
    pub ask: usize,
    /// 座標（軸の順の F2DOT14。既定の実体は空）
    pub coords: &'a [i16],
    /// 壊れていて、ないものとした表
    pub broken: Option<[u8; 4]>,
    pub units: VertUnits,
    /// 点の箱の上の端（1 em の座標。描くものがなければ 0）と、輪郭を読んだ答え
    pub top: f64,
    pub state: GlyphState,
    /// 渡した大きさと高さでの、縦の送りと原点の高さ（px）
    pub placed: [f64; 2],
}

/// フォントのファイル 1 つの、書体ごと・指定（`asks`。可変でない書体は 1 度だけ）ごとに、`glyphs` の範囲の字形の縦の送りと原点を求めて
/// `out` に渡す（対象 `font_vert`）。`size` は文字の大きさ、`heights` は書体の上と下の高さ（px）。`face` を書けば、ファイルの中のその番号の
/// 書体だけ。
///
/// 確かめること：2 度開いても同じ・字形の数の外だけが答えなし・開く手間と 1 つを引く手間が `cost` の式の内・送りと原点が有限・勘定。
pub fn font_verticals(
    source: &crate::FontSource,
    face: Option<u32>,
    asks: &[VarAsk<'_>],
    glyphs: core::ops::Range<u32>,
    (size, heights): (f64, [f64; 2]),
    cancel: &dyn Cancel,
    out: &mut dyn FnMut(&VertAnswer<'_>),
) -> OutlineOutcome {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, cancel);
    let mut r = OutlineOutcome {
        check: Check::Ok,
        faces: 0,
        glyphs: 0,
        broken: 0,
        complex: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    match run(&budget, source, (face, asks, glyphs), (size, heights), &mut r, out) {
        Ok(c) => r.check = c,
        Err(Error::Cancelled) => r.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => r.check = Check::Violation("上限がないのに、縦の表の読みが誤りを返した"),
    }
    if r.check == Check::Ok {
        if budget.over_released() {
            r.check = Check::Violation("縦の表の読みで、数えた量より多く返した");
        } else if budget.max_spend() >= CANCEL_INTERVAL {
            r.check = Check::Violation("縦の表の読みの 1 回の払いが中止の間隔以上");
        }
    }
    let (total, count) = budget.charged();
    OutlineOutcome { counted_peak: budget.peak(), charged_total: total, charges: count, work: budget.work(), ..r }
}

/// 表の名前（壊れていると言いうるもの）。
fn name_of(t: Table) -> [u8; 4] {
    match t {
        Table::Vhea => *b"vhea",
        Table::Vmtx => *b"vmtx",
        Table::Vorg => *b"VORG",
        _ => *b"????",
    }
}

fn run(
    budget: &Budget<'_>,
    source: &crate::FontSource,
    (only, asks, range): (Option<u32>, &[VarAsk<'_>], core::ops::Range<u32>),
    (size, heights): (f64, [f64; 2]),
    r: &mut OutlineOutcome,
    out: &mut dyn FnMut(&VertAnswer<'_>),
) -> Result<Check, Error> {
    let set = crate::FontSet::register(budget, core::slice::from_ref(source), u32::MAX)?;
    let mut vars = Variations::new(budget);
    let mut scratch = Scratch::new(budget);
    let (mut verbs, mut points) = (MVec::new(budget), MVec::new(budget));
    let mut coords = MVec::new(budget);
    for no in 0..u32::try_from(set.faces().len()).unwrap_or(0) {
        let no = FaceNo(no);
        let Some(face) = set.face(no) else { return Ok(Check::Violation("登録した書体が読めない")) };
        let index = face.record().index;
        if only.is_some_and(|k| k != index) {
            continue;
        }
        r.faces = r.faces.saturating_add(1);
        let start = budget.work();
        let vertical = VertTables::open(budget, face)?;
        // 記録の数は、表の長さから 1 つ 4 バイトまで
        let most = face.table(Table::Vorg).map_or(0, |d| d.len() / 4).min(1 << 16) as u64;
        if budget.work().saturating_sub(start) > cost::vert_rows(most).saturating_add(cost::OP_STEP) {
            return Ok(Check::Violation("縦の表を開く手間が、VORG の記録の数の分を超えた"));
        }
        let again = VertTables::open(budget, face)?;
        let outlines = Outlines::open(budget, face)?;
        let glyphs = u32::from(face.record().glyphs);
        let asks = if face.fvar().is_some() { asks } else { asks.get(..1).unwrap_or(&[]) };
        for (k, ask) in asks.iter().enumerate() {
            let at = if face.fvar().is_some() { locate_ask(budget, &mut vars, no, face, ask)? } else { CoordsNo(0) };
            coords.clear();
            for c in vars.coords(at) {
                coords.push(c.0)?;
            }
            // 字形の番号の外も 1 つ読む
            for g in range.start..range.end.min(glyphs.saturating_add(1)) {
                let Ok(id) = u16::try_from(g).map(GlyphId) else { break };
                let start = budget.work();
                let found = vertical.glyph(budget, id)?;
                if budget.work().saturating_sub(start) > cost::vert_glyph(most) {
                    return Ok(Check::Violation("縦の値を 1 つ引く手間が、式の値を超えた"));
                }
                if found.is_some() != (g < glyphs) || again.glyph(budget, id)? != found {
                    return Ok(Check::Violation("縦の値の有無が字形の数と違うか、2 度目に開いた表の値が違う"));
                }
                let Some(v) = found else { continue };
                verbs.clear();
                points.clear();
                let start = budget.work();
                let mut ink = Rect::EMPTY;
                let mut state = State::Broken;
                if let Some(o) = &outlines {
                    let mut vary = vars.deltas(face, at);
                    state = o.draw(budget, &mut scratch, id, &mut vary, &mut verbs, &mut points)?.state;
                    let mut rest = points.as_slice();
                    while let [x, y, tail @ ..] = rest {
                        budget.spend(cost::GLYPH_POINT)?;
                        ink.add(Point::new(*x, *y));
                        rest = tail;
                    }
                }
                if budget.work().saturating_sub(start) > VAR_GLYPH_WORK {
                    return Ok(Check::Violation("字形 1 つの箱を読む手間が上限を超えた"));
                }
                let [up, down] = heights;
                let (advance, origin) = vertical.place(v, size, (up, down), &ink);
                if !(advance.is_finite() && origin.is_finite()) {
                    return Ok(Check::Violation("縦の送りか原点が有限でない"));
                }
                r.glyphs = r.glyphs.saturating_add(1);
                let state = match state {
                    State::Read => GlyphState::Read,
                    State::Broken => {
                        r.broken = r.broken.saturating_add(1);
                        GlyphState::Broken
                    }
                    State::TooComplex => {
                        r.complex = r.complex.saturating_add(1);
                        GlyphState::TooComplex
                    }
                };
                out(&VertAnswer {
                    face: index,
                    glyph: id.0,
                    ask: k,
                    coords: coords.as_slice(),
                    broken: vertical.broken().map(name_of),
                    units: match v {
                        VertGlyph::FromHeights => VertUnits::FromHeights,
                        VertGlyph::At { advance, origin } => VertUnits::At { advance, origin },
                        VertGlyph::OverInk { advance, bearing } => VertUnits::OverInk { advance, bearing },
                    },
                    top: if ink.is_empty() { 0.0 } else { ink.y1 },
                    state,
                    placed: [advance, origin],
                });
            }
        }
    }
    Ok(Check::Ok)
}
