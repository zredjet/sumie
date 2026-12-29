//! 道に沿う文字（`textPath`。FR-TX-01・ADR-240 (3)(4)・ADR-244）。
//!
//! 道の中の字も、いったんふつうに横へ並べる（塊は道の頭で切り、横の位置は `startOffset` からの長さになる）。並べたあとで、まとまりごとに 1 つの
//! かけらにして、まとまりの真ん中を道の上の点に置き、道の向きに回す。真ん中が道の外に出るまとまりは描かない。
//!
//! 粗く決めたこと：`lengthAdjust="spacingAndGlyphs"` の伸びは位置だけに効き、字形は伸ばさない。縦書きの `text` の中のものは断る（[`super::later`]）。

use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::refs::EDGE_TEXT;
use crate::doc::textflow::{FlowElem, TextFlow};
use crate::error::Error;
use crate::geom::arclen::Arclen;
use crate::geom::{PathRef, PathWriter, Point, Transform};
use crate::math;
use crate::mem::{MVec, Plain};
use crate::style::cascade::ORIGIN_ATTR;
use crate::style::computed::{Axis, Base, Metric, PropIds, compute, resolve};
use crate::style::props::lookup;
use crate::text::input::{TextChar, TextRange};
use crate::text::layout::{CharPlace, PlacedCell, PlacedGlyph, TextLayout, TextPiece, place_bits, turn_of};
use crate::text::shaped::ShapedText;
use crate::tree::build::{DeclKey, read_geometry};
use crate::values::path::path_data_as;
use crate::values::{MathAt, Unit, Values};
use crate::xml::lex::Span;
use crate::xml::{NS_NONE, Node};

/// 道の決まった `textPath` 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct AlongPath {
    /// 中の字
    chars: TextRange,
    /// 道（[`AlongPaths`] の範囲。始めと終わり）
    verbs: [u32; 2],
    coords: [u32; 2],
    /// 道の書いてある所（鍵にする）：宣言の始めと置き場。道が決まらなければ `[u32::MAX; 2]`
    pub(super) from: [u32; 2],
    /// 道の要素の変形
    t: Transform,
    /// `startOffset`：道の長さに対する割合と、長さ（道の長さ ÷ `pathLength` を掛ける）
    part: f64,
    offset: f64,
    /// `pathLength`（負なら、書いていない）
    whole: f64,
    /// `side="right"` か（1 か 0）
    back: u32,
    pad: u32,
}

impl Plain for AlongPath {}

impl AlongPath {
    pub(super) fn key_words(&self) -> [u32; 4] {
        [self.chars.from, self.chars.to, self.from[0], self.from[1] << 1 | self.back]
    }

    pub(super) fn key_numbers(&self) -> [f64; 9] {
        let t = &self.t;
        [t.a, t.b, t.c, t.d, t.e, t.f, self.part, self.offset, self.whole]
    }

    /// 道の始めから、横の位置 0 までの長さ（決まらなければ None：`pathLength="0"` の長さ）。
    fn offset_on(&self, length: f64) -> Option<f64> {
        let own = match self.offset {
            0.0 => 0.0,
            x if self.whole < 0.0 => x,
            x => x * length / self.whole,
        };
        let s = own + self.part * length;
        s.is_finite().then_some(s)
    }
}

/// `text` 1 つの中の `textPath`（字の順）と、その道。
pub(super) struct AlongPaths<'b> {
    pub(super) rows: MVec<'b, AlongPath>,
    verbs: MVec<'b, u8>,
    coords: MVec<'b, f64>,
}

impl<'b> AlongPaths<'b> {
    pub(super) fn new(budget: &'b Budget<'b>) -> AlongPaths<'b> {
        AlongPaths { rows: MVec::new(budget), verbs: MVec::new(budget), coords: MVec::new(budget) }
    }

    /// `flow` の中の `textPath` の道を読む（`root` は `text` の文脈。影の根か NONE）。
    #[inline(never)]
    pub(super) fn read_paths(
        d: &Document<'_>,
        flow: &TextFlow<'_>,
        root: u32,
        base: &Base,
        budget: &'b Budget<'b>,
    ) -> Result<Self, Error> {
        let mut out = AlongPaths::new(budget);
        let mut parents = flow.elems.as_slice().iter();
        // `textPath` は入れ子にならないので、道の外の親を持つ要素だけを見る
        while let Some(e) = parents.next() {
            budget.spend(cost::OP_STEP)?;
            let outer = flow.elems.get(e.parent as usize).is_some_and(|p| p.on_path == 0);
            if e.on_path != 0
                && outer
                && e.from < e.to
                && let Some(n) = d.xml.node(e.node)
            {
                out.read_one(d, flow, e, (n, root), base)?;
            }
        }
        Ok(out)
    }

    #[inline(never)]
    fn read_one(
        &mut self,
        d: &Document<'_>,
        flow: &TextFlow<'_>,
        e: &FlowElem,
        (n, root): (&Node, u32),
        base: &Base,
    ) -> Result<(), Error> {
        let budget = self.rows.budget();
        let mut row = AlongPath {
            chars: TextRange { from: e.from, to: e.to },
            verbs: [self.verbs.len() as u32; 2],
            coords: [self.coords.len() as u32; 2],
            from: [u32::MAX, 0],
            t: Transform::IDENTITY,
            part: 0.0,
            offset: 0.0,
            whole: -1.0,
            back: u32::from(d.xml.attr(d.input, n, NS_NONE, b"side", budget)? == Some(b"right")),
            pad: 0,
        };
        if let Some(v) = d.length_attr(root, e.node, b"startOffset", budget)? {
            let font = flow.values.get(e.values as usize).map_or(0.0, |v| v.size);
            let line = flow.styles.get(e.own_style as usize).map_or(0.0, |c| c.line_height);
            let metric = Metric { font, line, vertical: 0, base };
            // 割合は道の長さに対するもの：100% を 0 と 1 にして 2 度解き、割合と長さに分ける
            let solve = |whole: f64| -> Result<Option<f64>, Error> {
                let px = |v, unit| metric.unit_px(v, unit);
                let at = MathAt { px: &px, basis: Some(whole), numbers: true };
                let mut vals = Values::new(v, Span::new(0, v.len()), budget).with_math(at);
                let Some(l) = vals.length(true)? else { return Ok(None) };
                if !vals.at_end()? {
                    return Ok(None);
                }
                Ok(if l.unit == Unit::Percent {
                    Some(l.value * whole / 100.0)
                } else {
                    resolve(l, font, line, base, Axis::X)
                })
            };
            if let Some(near) = solve(0.0)?
                && let Some(far) = solve(1.0)?
            {
                (row.offset, row.part) = (near, far - near);
            }
        }
        if let Some(v) = d.xml.attr(d.input, n, NS_NONE, b"path", budget)? {
            path_data_as(v, &mut PathWriter::new(&mut self.verbs, &mut self.coords), false, budget)?;
            row.from = [e.node, 1];
        }
        if self.verbs.len() as u32 == row.verbs[0] {
            self.read_target(d, flow, e.node, base, &mut row)?;
        }
        row.verbs[1] = self.verbs.len() as u32;
        row.coords[1] = self.coords.len() as u32;
        self.rows.push(row)
    }

    /// `href` の `path` 要素の道・変形・`pathLength`。
    #[inline(never)]
    fn read_target(
        &mut self,
        d: &Document<'_>,
        flow: &TextFlow<'_>,
        node: u32,
        base: &Base,
        row: &mut AlongPath,
    ) -> Result<(), Error> {
        let budget = self.rows.budget();
        let Some(target) = d.refs.of(node).iter().find(|e| e.kind == EDGE_TEXT).map(|e| e.target) else {
            return Ok(());
        };
        let Some(n) = d.xml.node(target).filter(|n| n.local.of(d.input) == b"path") else { return Ok(()) };
        let specs = d.styles.of(target);
        budget.spend((specs.len() as u64).saturating_mul(cost::OP_STEP))?;
        let id = lookup(b"d", false);
        let Some(s) = specs.iter().find(|s| Some(s.prop) == id) else { return Ok(()) };
        let key = DeclKey::path_data(s.src, s.value, s.origin == ORIGIN_ATTR);
        let (mut scratch, mut points) = (MVec::new(budget), MVec::new(budget));
        read_geometry(d, &key, &mut self.verbs, &mut self.coords, &mut scratch, &mut points, false, budget)?;
        row.from = [target, 0];
        if let Some(outer) = flow.styles.get(0) {
            let bufs = d.bufs();
            row.t = compute(outer, specs, &PropIds::new(), &bufs, base, budget)?.transform;
        }
        if let Some(v) = d.xml.attr(d.input, n, NS_NONE, b"pathLength", budget)? {
            let mut vals = Values::new(v, Span::new(0, v.len()), budget);
            if let Some(x) = vals.number()?.filter(|x| *x >= 0.0 && x.is_finite())
                && vals.at_end()?
            {
                row.whole = x;
            }
        }
        Ok(())
    }

    fn measured(&self, row: &AlongPath, scale: f64, budget: &'b Budget<'b>) -> Result<Option<Arclen<'_, 'b>>, Error> {
        let part = |[from, to]: [u32; 2]| from as usize..to as usize;
        let path = PathRef {
            verbs: self.verbs.as_slice().get(part(row.verbs)).unwrap_or(&[]),
            coords: self.coords.as_slice().get(part(row.coords)).unwrap_or(&[]),
        };
        if path.is_empty() { Ok(None) } else { Arclen::new(path, &row.t, scale, budget) }
    }

    /// 割り当てた位置を直す：道の頭の字は、塊の始めにして道の始まりに（書いた `x` は道に沿うずれ。`y` は効かない）、すぐ後ろの字は道の終わりに置く。
    /// 道が決まらなければ、すぐ後ろの字の高さだけを 0 にする（Chrome と同じ）。
    #[inline(never)]
    pub(super) fn settle_ends(
        &self,
        places: &mut [CharPlace],
        chars: &mut [TextChar],
        scale: f64,
    ) -> Result<(), Error> {
        let budget = self.rows.budget();
        let mut start_chunk = |at: u32, set: u32, x: f64, y: f64| {
            if let (Some(p), Some(c)) = (places.get_mut(at as usize), chars.get_mut(at as usize)) {
                let new = set & !p.set;
                if new & place_bits::X != 0 {
                    p.x = x;
                }
                if new & place_bits::Y != 0 {
                    p.y = y;
                }
                p.set |= set | place_bits::CUT;
                c.placed = true;
            }
        };
        let mut ends: MVec<'_, PathEnd> = MVec::with_capacity(budget, self.rows.len())?;
        for row in self.rows.as_slice() {
            budget.spend(cost::OP_STEP)?;
            let table = self.measured(row, scale, budget)?;
            let mut end = None;
            if let Some(t) = &table {
                end = if row.back != 0 { t.cursor()?.spot_at(0.0)?.map(|s| s.point) } else { t.last_point() };
            }
            ends.push(PathEnd { at: end.unwrap_or(Point::new(0.0, 0.0)), known: u64::from(end.is_some()) })?;
        }
        let both = place_bits::X | place_bits::Y;
        for (i, (row, end)) in (1usize..).zip(self.rows.as_slice().iter().zip(ends.as_slice())) {
            budget.spend(cost::OP_STEP)?;
            if end.known != 0 {
                start_chunk(row.chars.from, both, 0.0, 0.0);
            }
            // すぐ後ろに次の道が続くなら、その頭が決める
            let next = self.rows.get(i).zip(ends.get(i));
            if !next.is_some_and(|(n, e)| n.chars.from == row.chars.to && e.known != 0) {
                start_chunk(row.chars.to, if end.known != 0 { both } else { place_bits::Y }, end.at.x, end.at.y);
            }
        }
        for (row, end) in self.rows.as_slice().iter().zip(ends.as_slice()) {
            let own = places.get_mut(row.chars.from as usize..row.chars.to as usize).unwrap_or(&mut []);
            budget.spend(cost::OP_STEP.saturating_add(own.len() as u64))?;
            if end.known != 0 {
                for p in own {
                    p.y = 0.0;
                }
            }
        }
        Ok(())
    }

    /// 並べた字を道に移す。
    #[inline(never)]
    pub(super) fn follow_paths(
        &self,
        flat: TextLayout<'b>,
        shaped: &ShapedText<'_>,
        scale: f64,
    ) -> Result<TextLayout<'b>, Error> {
        let budget = self.rows.budget();
        let mut b = Bend {
            shaped,
            flat: &flat,
            pieces: MVec::new(budget),
            glyphs: MVec::with_capacity(budget, flat.glyphs.len())?,
            cells: MVec::with_capacity(budget, flat.cells.len())?,
        };
        let mut pieces = flat.pieces.as_slice().iter().peekable();
        for row in self.rows.as_slice() {
            budget.spend(cost::OP_STEP)?;
            while let Some(p) = pieces.next_if(|p| p.chars.from < row.chars.from) {
                b.put_flat(p)?;
            }
            let table = self.measured(row, scale, budget)?;
            let mut line = None;
            if let Some(t) = &table {
                let length = t.path_length();
                line = row.offset_on(length).map(|start| Ok((t.cursor()?, start, length))).transpose()?;
            }
            while let Some(p) = pieces.next_if(|p| p.chars.from < row.chars.to) {
                budget.spend(cost::PLACE_TURN)?;
                let Some((cursor, start, length)) = &mut line else { continue };
                b.put_along(p, |x| {
                    let s = *start + x;
                    let back = row.back != 0;
                    let spot = cursor.spot_at(if back { *length - s } else { s })?;
                    Ok(spot.map(|s| if back { (s.point, Point::new(-s.dir.x, -s.dir.y)) } else { (s.point, s.dir) }))
                })?;
            }
        }
        for p in pieces {
            b.put_flat(p)?;
        }
        let Bend { pieces, glyphs, cells, .. } = b;
        Ok(TextLayout { runs: flat.runs, pieces, glyphs, cells, order: MVec::new(budget) })
    }
}

/// 道の終わりの点（`known` が 0 なら、道が決まらない）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct PathEnd {
    at: Point,
    known: u64,
}

impl Plain for PathEnd {}

/// 並べ直しの途中。
struct Bend<'x, 'b> {
    shaped: &'x ShapedText<'x>,
    flat: &'x TextLayout<'b>,
    pieces: MVec<'b, TextPiece>,
    glyphs: MVec<'b, PlacedGlyph>,
    cells: MVec<'b, PlacedCell>,
}

impl Bend<'_, '_> {
    /// かけらをそのまま写す。
    fn put_flat(&mut self, p: &TextPiece) -> Result<(), Error> {
        let budget = self.pieces.budget();
        budget.spend(cost::PLACE_TURN)?;
        let piece = self.pieces.len() as u32;
        let (glyphs, cells) = (self.glyphs.len() as u32, self.cells.len() as u32);
        for g in p.glyphs.of(self.flat.glyphs.as_slice()) {
            budget.spend(cost::PLACE_GLYPH)?;
            self.glyphs.push(PlacedGlyph { piece, ..*g })?;
        }
        for c in p.cells.of(self.flat.cells.as_slice()) {
            budget.spend(cost::PLACE_CELL)?;
            self.cells.push(PlacedCell { piece, ..*c })?;
        }
        self.pieces.push(TextPiece {
            glyphs: TextRange { from: glyphs, to: self.glyphs.len() as u32 },
            cells: TextRange { from: cells, to: self.cells.len() as u32 },
            ..*p
        })
    }

    /// かけらをまとまりに分けて、`spot`（横の位置 → 点と向き）の上に置く。
    fn put_along(
        &mut self,
        p: &TextPiece,
        mut find_spot: impl FnMut(f64) -> Result<Option<(Point, Point)>, Error>,
    ) -> Result<(), Error> {
        let budget = self.pieces.budget();
        let cells = p.cells.of(self.flat.cells.as_slice());
        let mut glyphs = p.glyphs.of(self.flat.glyphs.as_slice());
        let backward = cells.first().zip(cells.last()).is_some_and(|(a, b)| a.from > b.from);
        let stretch = if p.stretch > 0.0 { p.stretch } else { 1.0 };
        let (cos, sin) = turn_of(p.rotate);
        let cluster = |g: &PlacedGlyph| self.shaped.glyphs.get(g.glyph as usize).map_or(0, |g| g.cluster);
        for (k, c) in (1usize..).zip(cells) {
            budget.spend(cost::PLACE_CELL.saturating_add(cost::PLACE_TURN))?;
            // このまとまりの字形（かけらの中は左から右なので、右から左なら終わりから取る）
            let mut n = 0usize;
            while n < glyphs.len() {
                budget.spend(cost::OP_STEP)?;
                let i = if backward { glyphs.len().saturating_sub(n).saturating_sub(1) } else { n };
                if k < cells.len() && glyphs.get(i).is_some_and(|g| cluster(g) >= c.chars.to) {
                    break;
                }
                n = n.saturating_add(1);
            }
            let cut = if backward { glyphs.len().saturating_sub(n) } else { n };
            let (left, right) = (glyphs.get(..cut).unwrap_or(&[]), glyphs.get(cut..).unwrap_or(&[]));
            let (own, rest) = if backward { (right, left) } else { (left, right) };
            glyphs = rest;
            let Some((at, dir)) = find_spot(p.x + stretch * (c.from + c.to) / 2.0)? else { continue };
            let half = stretch * (c.to - c.from) / 2.0;
            let piece = TextPiece {
                chars: c.chars,
                glyphs: TextRange {
                    from: self.glyphs.len() as u32,
                    to: (self.glyphs.len() as u32).saturating_add(own.len() as u32),
                },
                cells: TextRange { from: self.cells.len() as u32, to: (self.cells.len() as u32).saturating_add(1) },
                x: at.x - dir.x * half - dir.y * p.y,
                y: at.y - dir.y * half + dir.x * p.y,
                rotate: math::atan2(dir.y, dir.x) * math::RAD_TO_DEG + p.rotate,
                stretch: 1.0,
                width: c.to - c.from,
                ..*p
            };
            let turn = turn_of(piece.rotate);
            let no = self.pieces.len() as u32;
            for g in own {
                budget.spend(cost::PLACE_GLYPH)?;
                let (x, y) = ((g.x - p.x) / stretch, g.y - p.y);
                let (u, v) = (x * cos + y * sin, y * cos - x * sin);
                let (x, y) = piece.point(turn, u - c.from, v);
                self.glyphs.push(PlacedGlyph { x, y, piece: no, ..*g })?;
            }
            self.cells.push(PlacedCell { piece: no, from: 0.0, to: c.to - c.from, ..*c })?;
            self.pieces.push(piece)?;
        }
        Ok(())
    }
}
