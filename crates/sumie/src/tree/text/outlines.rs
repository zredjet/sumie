//! 輪郭の表：鍵（書体・座標・合成・字形。[`OutlineKey`]）ごとに 1 度だけ読む。同じ字を何度書いても、手間も置き場も 1 度分。
//!
//! - 輪郭は 1 em の座標で、向きは書体のまま（ADR-231）。合成は掛けない（[`OutlineRec::synth`]。描く段が掛ける）
//! - 壊れた字形と、字形ごとの上限を超えた字形は、輪郭を空にして印を付ける（報告の `BrokenGlyph`。ADR-34 (1)）
//! - 命令と座標は、文字だけの置き場に続けて置く（木では [`super::TextParts::verbs`]・[`super::TextParts::coords`]）

use super::OutlineRec;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::outline::{Outlines, Scratch, State};
use crate::font::set::FontSet;
use crate::font::sfnt::Table;
use crate::font::var::Variations;
use crate::font::{FaceNo, OutlineKey, Synth};
use crate::geom::{self, PathRef, PathSeg, PathWriter, Point, Rect};
use crate::math;
use crate::mem::{Interner, MVec};
use crate::text::OutlineNo;

/// 覚える書体の数（書体の混ざった文で、頭の表を読み直さない。多ければ古いものから捨てる。答えは変わらない）。
const FACES: usize = 4;

/// 飾りの線を組み立てる部品（単位の大きさの輪郭。字形と同じに、線形の変形で伸ばして置く）。
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    /// 角が原点の、高さ 1 の四角（横の長さは高さに対する比。横に伸ばすと、縁の線まで伸びる）
    Bar,
    /// 中心が原点の、直径 1 の円
    Dot,
    /// 波の 1 周期（長さ 1）
    Wave,
}

/// 波の 1 周期の分け方と、周期に対する振れと太さの半分。
const WAVE_STEPS: u32 = 16;
const WAVE_SWING: f64 = 0.2;
const WAVE_HALF: f64 = 0.1;

pub(super) struct OutlineTable<'a, 'b> {
    budget: &'b Budget<'b>,
    set: &'a FontSet,
    keys: Interner<'b, u32>,
    pub(super) rows: MVec<'b, OutlineRec>,
    /// 輪郭ごとの、壊れているか上限を超えた印
    broken: MVec<'b, bool>,
    pub(super) verbs: MVec<'b, u8>,
    pub(super) coords: MVec<'b, f64>,
    scratch: Scratch<'b>,
    /// 近ごろ使った書体の輪郭の表（輪郭のない書体は中が None）と、次に入れ替える番号
    faces: [Option<(FaceNo, Option<Outlines<'a>>)>; FACES],
    next: usize,
}

impl<'a, 'b> OutlineTable<'a, 'b> {
    pub(super) fn new(budget: &'b Budget<'b>, set: &'a FontSet) -> OutlineTable<'a, 'b> {
        OutlineTable {
            budget,
            set,
            keys: Interner::new(budget),
            rows: MVec::new(budget),
            broken: MVec::new(budget),
            verbs: MVec::new(budget),
            coords: MVec::new(budget),
            scratch: Scratch::new(budget),
            faces: [None; FACES],
            next: 0,
        }
    }

    /// 鍵の輪郭の番号（初めて見た鍵なら読む）。
    pub(super) fn outline_no(&mut self, key: &OutlineKey, variations: &mut Variations<'b>) -> Result<OutlineNo, Error> {
        let words = [
            key.face.0,
            key.coords.0,
            key.synth.slant.cast_unsigned(),
            key.synth.bold.cast_unsigned(),
            u32::from(key.glyph.0),
        ];
        let (no, new) = self.keys.number(&words)?;
        if new {
            self.read_outline(key, variations)?;
        }
        Ok(OutlineNo(no))
    }

    pub(super) fn row(&self, no: OutlineNo) -> Option<&OutlineRec> {
        self.rows.get(no.0 as usize)
    }

    /// 壊れているか、字形ごとの上限を超えた字形か。
    pub(super) fn is_broken(&self, no: OutlineNo) -> bool {
        self.broken.get(no.0 as usize).copied().unwrap_or(false)
    }

    /// 飾りの線の部品の輪郭（同じ形は文書で 1 度だけ作る）。`long` は四角の横の長さ（ほかの部品は 1）。
    pub(super) fn mark_no(&mut self, mark: Mark, long: f64) -> Result<OutlineNo, Error> {
        // 書体の番号に u32 の上の端は来ない
        let (no, new) = self.keys.number(&[
            u32::MAX,
            mark as u32,
            long.to_bits() as u32,
            long.to_bits().wrapping_shr(32) as u32,
            0,
        ])?;
        if new {
            self.draw_mark(mark, long)?;
        }
        Ok(OutlineNo(no))
    }

    #[inline(never)]
    fn draw_mark(&mut self, mark: Mark, long: f64) -> Result<(), Error> {
        let budget = self.budget;
        budget.spend(cost::GLYPH_POINT.saturating_mul(64))?;
        let place = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let (v0, c0) = (self.verbs.len(), self.coords.len());
        let mut w = PathWriter::new(&mut self.verbs, &mut self.coords);
        let bounds = match mark {
            Mark::Bar => {
                geom::rect(&mut w, 0.0, 0.0, long, 1.0, 0.0, 0.0)?;
                Rect { x0: 0.0, y0: 0.0, x1: long, y1: 1.0 }
            }
            Mark::Dot => {
                // 4 つの 3 次曲線の円（直径 1）
                const K: f64 = 0.276_142_374_915_397_1;
                let p = Point::new;
                w.move_to(p(0.5, 0.0))?;
                w.cubic_to(p(0.5, K), p(K, 0.5), p(0.0, 0.5))?;
                w.cubic_to(p(-K, 0.5), p(-0.5, K), p(-0.5, 0.0))?;
                w.cubic_to(p(-0.5, -K), p(-K, -0.5), p(0.0, -0.5))?;
                w.cubic_to(p(K, -0.5), p(0.5, -K), p(0.5, 0.0))?;
                w.close()?;
                Rect { x0: -0.5, y0: -0.5, x1: 0.5, y1: 0.5 }
            }
            Mark::Wave => {
                let at = |k: u32, side: f64| {
                    let x = f64::from(k) / f64::from(WAVE_STEPS);
                    Point::new(x, WAVE_SWING * math::sin(core::f64::consts::TAU * x) + side * WAVE_HALF)
                };
                w.move_to(at(0, 1.0))?;
                for k in 1..=WAVE_STEPS {
                    w.line_to(at(k, 1.0))?;
                }
                for k in (0..=WAVE_STEPS).rev() {
                    w.line_to(at(k, -1.0))?;
                }
                w.close()?;
                let y = WAVE_SWING + WAVE_HALF;
                Rect { x0: 0.0, y0: -y, x1: 1.0, y1: y }
            }
        };
        self.rows.push(OutlineRec {
            verbs: [place(v0)?, place(self.verbs.len().saturating_sub(v0))?],
            coords: [place(c0)?, place(self.coords.len().saturating_sub(c0))?],
            bounds,
            synth: Synth { slant: 0, bold: 0 },
        })?;
        self.broken.push(false)
    }

    fn read_outline(&mut self, key: &OutlineKey, variations: &mut Variations<'b>) -> Result<(), Error> {
        let budget = self.budget;
        let place = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let (v0, c0) = (self.verbs.len(), self.coords.len());
        let mut bounds = Rect::EMPTY;
        // 頭の読めない輪郭の表の書体の字形は、どれも壊れている（輪郭の表のない書体の字形は、空なだけ）
        let face = self.set.face(key.face);
        let mut broken = face.is_some_and(|f| [Table::Glyf, Table::Cff].iter().any(|&t| f.table(t).is_some()));
        if let Some(outlines) = self.outlines(key.face)?
            && let Some(face) = face
        {
            let mut deltas = variations.deltas(face, key.coords);
            let (verbs, coords) = (&mut self.verbs, &mut self.coords);
            let drawn = outlines.draw(budget, &mut self.scratch, key.glyph, &mut deltas, verbs, coords)?;
            broken = drawn.state != State::Read;
            let path = PathRef {
                verbs: self.verbs.as_slice().get(v0..).unwrap_or(&[]),
                coords: self.coords.as_slice().get(c0..).unwrap_or(&[]),
            };
            bounds = control_box(budget, path, f64::from(key.synth.slant) / 65536.0)?;
        }
        self.rows.push(OutlineRec {
            verbs: [place(v0)?, place(self.verbs.len().saturating_sub(v0))?],
            coords: [place(c0)?, place(self.coords.len().saturating_sub(c0))?],
            bounds,
            synth: key.synth,
        })?;
        self.broken.push(broken)
    }

    /// 書体の輪郭の表の頭（覚えになければ読む）。
    fn outlines(&mut self, no: FaceNo) -> Result<Option<Outlines<'a>>, Error> {
        self.budget.spend(cost::OP_STEP)?;
        if let Some((_, known)) = self.faces.iter().flatten().find(|(n, _)| *n == no) {
            return Ok(*known);
        }
        let outlines = match self.set.face(no) {
            Some(face) => Outlines::open(self.budget, face)?,
            None => None,
        };
        if let Some(slot) = self.faces.get_mut(self.next) {
            *slot = Some((no, outlines));
        }
        self.next = self.next.checked_add(1).filter(|&n| n < FACES).unwrap_or(0);
        Ok(outlines)
    }
}

/// 横に `slant` × 高さだけずらした輪郭の、制御点まで含めた外接矩形（字形の輪郭は直線と曲線だけ）。Chrome の getBBox と同じ：曲線の端に
/// 点のない輪郭（斜体の書体など）では、線の端までの箱より少し広い。
fn control_box(budget: &Budget<'_>, path: PathRef<'_>, slant: f64) -> Result<Rect, Error> {
    let mut out = Rect::EMPTY;
    for seg in path.segments() {
        budget.spend(cost::GLYPH_POINT)?;
        let points: &[Point] = match &seg {
            PathSeg::Move(p) => &[*p],
            PathSeg::Line(_, b) | PathSeg::Close(_, b) => &[*b],
            PathSeg::Quad(_, b, c) => &[*b, *c],
            PathSeg::Cubic(_, b, c, d) => &[*b, *c, *d],
            PathSeg::ArcTo(..) => &[],
        };
        for p in points {
            out.add(Point::new(p.x + slant * p.y, p.y));
        }
    }
    Ok(out)
}
