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
use crate::font::{FaceNo, OutlineKey};
use crate::geom::{PathRef, PathSeg, Point, Rect};
use crate::mem::{Interner, MVec};
use crate::text::OutlineNo;

/// 覚える書体の数（書体の混ざった文で、頭の表を読み直さない。多ければ古いものから捨てる。答えは変わらない）。
const FACES: usize = 4;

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
