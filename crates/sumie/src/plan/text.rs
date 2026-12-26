//! 字形の並びの節（[`crate::tree::SHAPE_GLYPHS`]）の見積もりと計画（architecture.md §6.1。M5 の単位 P）。
//!
//! - 寄せる字（[`Grid`]）は**字の型**にする：輪郭と、描く座標への線形の変形が同じ字の辺を、原点に 1 度だけ作り（[`PlanShape`]）、字ごとには
//!   型の番号とずれだけを持つ（[`PlanGlyph`]）。塗りと線は別の型。続く寄せた字の、塗りどうし・線どうしは 1 つの描く項目にまとめる
//!   （[`super::RULE_GLYPHS`]。描く段は、字 1 つずつを順に重ねる）
//! - 寄せない字（256 px を超える字・箱からはみ出す字）は、字ごとに、図形と同じふつうの項目にする
//! - 塗りと線の順は、かけら（[`crate::tree::text::GlyphPiece`]）ごとに、塗りの全部 → 線の全部（`paint-order` で逆にもなる）
//! - 文字の線は、描く太さが 1 画素以下でも、細い線の描き方（ADR-183）でなく本当の太さの外形を塗り、頂点の縦を 1/4 画素に四捨五入する
//!   （Chrome と同じ。寄せない字は図形と同じ）。合成の太字の字の線は、寄せる字なら太らせる前の輪郭に、線の太さと太字の
//!   幅の和の太さで引き、寄せない字なら、太らせる前の輪郭と、外と内へ広げた輪郭の 3 本（凸の多角形 1 つなら、外の 1 本）に、書いた太さで
//!   引く（[`GlyphShape::outline`]）
//! - 見積もりは、計画と同じ歩き（[`walk_text`]）で同じ型を作って数え、辺は捨てる。閉じた式では、字形ごと・線ごとの点の数を小さく抑えられない。
//!   見積もり自身の確保は、見積もりの段の上限が守る
//! - 型の覚えは、1 つの仕事（描く木・タイル）の間、捨てない：見た目（節の変形の線形の部分と、線の太さなど）・輪郭・線形の変形の組に、前もって
//!   番号を付け（木だけで決まる。[`Bench::prepare`]）、組ごとに覚える。計画は見積もりの歩く節の一部だけを通ることがあるが、捨てる順がないので、
//!   作る型は見積もりより増えない
//! - 見積もりの、文字の分の手間は、計画の段の上限（`plan_work`）で払う：計画と同じ仕事なので、見積もりの段の上限で払うと、計画できる文書を
//!   見積もりだけで断る（木を作る段の見積もりと同じ。ADR-263 (4)）。確保は見積もりの段の上限のまま

use super::glyph::{self, GlyphShape, Grid, RingPath};
use super::{
    Area, DrawFrame, DrawItem, EdgeSink, EstAt, EstLayer, EstTiles, HAIR_SEGMENT, HAIR_STEP, ITEM_CLIP_TEXT,
    ITEM_PAINT, NO_SHADER, PlanAt, PlanCx, PlanLayer, Quality, RULE_GLYPHS, RULE_HAIR, SHADER_WORK, Settled,
    StrokeMode, StrokeParts, TileReq, Totals, cost, drawable, est_target, fill_edges, hair_alpha, pen_of, pixel_box,
    plan_target, push_cost, push_pattern, push_shader, reach_factor, region_search, render_work, settle_edges,
    shader_cost, stroke_edges, stroke_mode,
};
use crate::budget::Budget;
use crate::error::{Error, LimitError, Resource, Stage};
use crate::geom::flatten::BOX;
use crate::geom::stroke::PolyBuf;
use crate::geom::{PathRef, Point, Rect, Transform};
use crate::math;
use crate::mem::{Frozen, Interner, MVec, Plain, lower_bound, stable_sort};
use crate::raster::{Edge, ONE, PixelBox, floor_div};
use crate::text::GlyphItem;
use crate::tree::text::{OutlineRec, PieceItem};
use crate::tree::{
    DASH_VERTICAL, HAS_FILL, HAS_STROKE, HAS_VP, OP_CLIP_PAINT, OP_PAINT, Op, PATH_LENGTH_ZERO, PathNode, TEXT_EXACT,
    Tree,
};

/// 字の型 1 つ：原点に置いた字形（塗りか線）の辺。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlanShape {
    /// 辺（[`super::Plan::edges`] の始めと数。`y0` の順）
    pub(crate) edges: [u32; 2],
    /// 辺の端の箱（固定小数。x0・y0・x1・y1）
    span: [i32; 4],
    /// どの位置に置いて、どの範囲で切っても、セルの数・辺が行にかかる数・副走査線の交わりの数の上限
    pub(super) cells: u64,
    pub(super) edge_rows: u64,
    pub(super) crossings: u64,
}

impl Plain for PlanShape {}

impl PlanShape {
    /// 辺 `edges`（番号 `start` から後ろ）の型（辺 1 本ごとに払う）。
    pub(super) fn of(edges: &[Edge], start: usize, b: &Budget<'_>) -> Result<PlanShape, Error> {
        let number = |n: usize| u32::try_from(n).map_err(|_| b.too_large());
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        let (mut cells, mut edge_rows, mut crossings) = (0u64, 0u64, 0u64);
        let px = |v: u32| u64::from(v).checked_div(ONE as u64).unwrap_or(0);
        for e in edges {
            b.spend(cost::OP_STEP.saturating_mul(2))?;
            (x0, x1) = (x0.min(e.x0).min(e.x1), x1.max(e.x0).max(e.x1));
            (y0, y1) = (y0.min(e.y0), y1.max(e.y1));
            // [`super::item_bounds`] の、辺の長さだけで決まる方の上限（置く所で変わらない）
            let (dx, dy) = (e.x1.abs_diff(e.x0), e.y1.abs_diff(e.y0));
            cells = cells.saturating_add(px(dx.saturating_add(dy))).saturating_add(super::CELLS_PER_EDGE);
            edge_rows = edge_rows.saturating_add(px(dy)).saturating_add(2);
            crossings = crossings.saturating_add(px(dy.saturating_mul(cost::SUB_ROWS as u32))).saturating_add(1);
        }
        let span = if edges.is_empty() { [0; 4] } else { [x0, y0, x1, y1] };
        Ok(PlanShape { edges: [number(start)?, number(edges.len())?], span, cells, edge_rows, crossings })
    }

    /// `g` に置いた型の画素の箱（[`super::edges_box`] と同じ）。
    pub(crate) fn placed_box(&self, g: &PlanGlyph) -> PixelBox {
        if self.edges[1] == 0 {
            return PixelBox::EMPTY;
        }
        let [x0, y0, x1, y1] = self.span.map(i64::from);
        let (x, y) = (i64::from(g.x), i64::from(g.y));
        let floor = |v: i64, by: i64| floor_div(v.saturating_add(by), ONE);
        PixelBox {
            x0: floor(x0, x),
            y0: floor(y0, y),
            x1: floor(x1, x).saturating_add(1),
            y1: floor(y1.saturating_add(ONE - 1), y),
        }
    }

    /// 辺の本当の箱（描く座標。型の原点が 0。辺がなければ空）。
    fn frame(&self) -> Rect {
        if self.edges[1] == 0 {
            return Rect::EMPTY;
        }
        let [x0, y0, x1, y1] = self.span.map(|v| f64::from(v) / ONE as f64);
        Rect { x0, y0, x1, y1 }
    }

    /// 置いた型 1 つを、画素の箱 `b` の中に描く手間の上限（[`GLYPH_DRAW`] のほか。塗る画素ごとの被覆と塗りの色は別。空の箱は 0）。
    pub(crate) fn draw_work(&self, b: &PixelBox) -> u64 {
        if b.is_empty() {
            return 0;
        }
        let n = u64::from(self.edges[1]);
        n.saturating_mul(cost::GLYPH_EDGE).saturating_add(render_work(
            b.height(),
            b.width(),
            n,
            self.cells,
            self.edge_rows,
            self.crossings,
        ))
    }
}

/// 寄せた字 1 つ：型の番号（[`super::Plan::shapes`]）と、型の辺のずれ（固定小数。1/4 画素の倍数）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlanGlyph {
    pub(crate) shape: u32,
    pub(super) x: i32,
    pub(super) y: i32,
}

impl Plain for PlanGlyph {}

impl PlanGlyph {
    /// 型の辺 `from` をずらして `to` に写す（塊ごとに前払いする）。写した辺の並びを返す。
    pub(crate) fn shift<'e>(&self, from: &[Edge], to: &'e mut [Edge], b: &Budget<'_>) -> Result<&'e [Edge], Error> {
        let n = from.len().min(to.len());
        let step = crate::budget::chunk_len(cost::GLYPH_EDGE);
        let (mut rest, mut out) = (from, to.get_mut(..n).unwrap_or(&mut []));
        while !out.is_empty() {
            let k = step.min(out.len());
            b.spend((k as u64).saturating_mul(cost::GLYPH_EDGE))?;
            let (Some((src, r)), Some((dst, o))) = (rest.split_at_checked(k), out.split_at_mut_checked(k)) else {
                break;
            };
            for (e, d) in src.iter().zip(dst) {
                *d = Edge {
                    x0: e.x0.saturating_add(self.x),
                    y0: e.y0.saturating_add(self.y),
                    x1: e.x1.saturating_add(self.x),
                    y1: e.y1.saturating_add(self.y),
                    dir: e.dir,
                };
            }
            (rest, out) = (r, o);
        }
        Ok(to.get(..n).unwrap_or(&[]))
    }
}

/// 描く段が、ずらした辺を置く所（辺が最大 `max_shape` 本の型）を取る手間と確保。範囲の見積もりも同じ式。
pub(crate) fn glyph_frame(max_shape: u64) -> (u64, u64) {
    if max_shape == 0 {
        return (0, 0);
    }
    let bytes = max_shape.saturating_mul(size_of::<Edge>() as u64);
    (cost::ALLOC_STEP.saturating_add(cost::OP_STEP).saturating_add(cost::fill(bytes)), bytes)
}

/// 計画が持ち続ける、文字の表の量。
pub(super) fn held_text(glyphs: u64, shapes: u64) -> u64 {
    glyphs
        .saturating_mul(size_of::<PlanGlyph>() as u64)
        .saturating_add(shapes.saturating_mul(size_of::<PlanShape>() as u64))
}

/// 組（見た目・輪郭・線形の変形）1 つの覚え。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Case {
    /// 型の箱（描く座標。字の原点が 0）
    frame: Rect,
    /// 覚えたときの代（[`Look::epoch`]。今の代と違えば、覚えは使えない）
    epoch: u32,
    /// 型の番号（まだ作っていなければ [`UNMADE`]）
    shape: u32,
    /// 寄せ方（[`grid_code`]）
    grid: u32,
    pad: u32,
}

impl Plain for Case {}

const UNMADE: u32 = u32::MAX;

/// 組 1 つの覚え（描く先が、ふつうの面・局所の面）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Cases([Case; 2]);

impl Plain for Cases {}

impl Cases {
    const NEW: Cases = Cases([Case { frame: Rect::EMPTY, epoch: 0, shape: UNMADE, grid: 0, pad: 0 }; 2]);
}

fn grid_code(g: Option<Grid>) -> u32 {
    match g {
        None => 0,
        Some(Grid::Across) => 1,
        Some(Grid::Down) => 2,
        Some(Grid::Both) => 3,
    }
}

fn grid_from(code: u32) -> Option<Grid> {
    match code {
        1 => Some(Grid::Across),
        2 => Some(Grid::Down),
        3 => Some(Grid::Both),
        _ => None,
    }
}

/// 見た目（節の変形の線形の部分と、線なら太さ・角・端・破線）1 つの、描く先（ふつうの面・局所の面）ごとの代。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Look {
    /// 代の番号（0 はまだない）と、その仕事の番号
    epoch: u32,
    job: u32,
    /// その代の、描く座標への変形の線形の部分
    linear: [f64; 4],
}

impl Plain for Look {}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Looks([Look; 2]);

impl Plain for Looks {}

/// 字形の並びの節 1 つの、塗りと線の、見た目の番号（[`NO_LOOK`] は描かない側）と、組の番号の並び（[`Bench::slots`]）の始め。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct TextSlots {
    node: u32,
    looks: [u32; 2],
    slots: [u32; 2],
}

impl Plain for TextSlots {}

const NO_LOOK: u32 = u32::MAX;

/// 数の、上と下の 32 ビット。
fn halves(v: f64) -> [u32; 2] {
    let b = v.to_bits();
    [(b >> 32) as u32, b as u32]
}

/// 節の見た目の鍵（語の並び。`dashes` は破線の並びの番号）。
fn look_key(n: &PathNode, side: usize, dashes: u32) -> ([u32; 32], usize) {
    let mut key = [0u32; 32];
    let mut at = key.iter_mut();
    let mut put = |v: [u32; 2]| {
        for x in v {
            if let Some(k) = at.next() {
                *k = x;
            }
        }
    };
    let t = &n.transform;
    for v in [t.a, t.b, t.c, t.d] {
        put(halves(v));
    }
    // 字の型の変形を丸める大きさの測り方
    put([n.pad & TEXT_EXACT, 0]);
    if side == 0 {
        return (key, 10);
    }
    put(halves(n.stroke_width));
    put(halves(n.miter_limit));
    put([u32::from(n.cap), u32::from(n.join)]);
    if n.dashes[1] == 0 {
        return (key, 16);
    }
    // 破線の長さを解く文脈は、破線があるときだけ効く
    put([dashes, n.pad & DASH_VERTICAL]);
    for v in [n.dash_offset, n.path_length, n.font_size, n.line_height, n.viewport[0], n.viewport[1]] {
        put(halves(v));
    }
    put([u32::from(n.flags & (HAS_VP | PATH_LENGTH_ZERO)), 0]);
    (key, 32)
}

/// 破線の並びに番号を付ける表：同じ中身の並びは、置き場が違っても（要素ごとに書いた属性）同じ番号。
struct DashKeys<'b> {
    /// 置き場の範囲と、その並びの番号（同じ範囲の中身は 1 度だけ読む）
    spans: Interner<'b, u32>,
    of_span: MVec<'b, u32>,
    lists: Interner<'b, u32>,
    words: MVec<'b, u32>,
}

impl<'b> DashKeys<'b> {
    fn new(b: &'b Budget<'b>) -> DashKeys<'b> {
        DashKeys { spans: Interner::new(b), of_span: MVec::new(b), lists: Interner::new(b), words: MVec::new(b) }
    }

    fn number(&mut self, tree: &Tree, n: &PathNode, b: &Budget<'_>) -> Result<u32, Error> {
        let (span, first) = self.spans.number(&n.dashes)?;
        if first {
            self.words.clear();
            for l in tree.dash_list(n) {
                b.spend(cost::OP_STEP)?;
                for w in halves(l.value) {
                    self.words.push(w)?;
                }
                self.words.push(l.unit as u32)?;
            }
            let no = self.lists.number(self.words.as_slice())?.0;
            self.of_span.push(no)?;
        }
        Ok(self.of_span.get(span as usize).copied().unwrap_or(0))
    }

    fn counted_bytes(&self) -> u64 {
        self.spans
            .counted_bytes()
            .saturating_add(self.of_span.counted_bytes())
            .saturating_add(self.lists.counted_bytes())
            .saturating_add(self.words.counted_bytes())
    }
}

/// 字の型を作る所（見積もりと計画が同じに使う）。
pub(super) struct Bench<'b> {
    /// 字形の並びの節（木の節の番号の順）
    texts: MVec<'b, TextSlots>,
    /// 見た目と字形の並びの組ごとに続く、字ごとの組の番号
    slots: MVec<'b, u32>,
    looks: MVec<'b, Looks>,
    cases: MVec<'b, Cases>,
    pub(super) shapes: MVec<'b, PlanShape>,
    /// いまの仕事の番号と、配った代の数
    job: u32,
    epochs: u32,
    /// 番号を付ける間だけ使った表の量
    numbering: u64,
    /// 線を引く輪郭（傾けて、文字の大きさを掛けたもの。命令は、合成の太字の縁を足すときだけ使う）
    verbs: MVec<'b, u8>,
    coords: MVec<'b, f64>,
    /// 型の辺を捨てるか（見積もり）と、捨てた数
    drop_edges: bool,
    dropped: u64,
    /// 型の辺の数の最大
    pub(super) max_shape: u64,
}

impl<'b> Bench<'b> {
    pub(super) fn new(b: &'b Budget<'b>) -> Bench<'b> {
        Bench {
            texts: MVec::new(b),
            slots: MVec::new(b),
            looks: MVec::new(b),
            cases: MVec::new(b),
            shapes: MVec::new(b),
            job: 0,
            epochs: 0,
            numbering: 0,
            verbs: MVec::new(b),
            coords: MVec::new(b),
            drop_edges: true,
            dropped: 0,
            max_shape: 0,
        }
    }

    /// 木の字形の並びの節の、見た目と組に番号を付ける（文字のない木では何も取らない）。`shapes` は型の表の容量（計画。見積もりは伸ばし、
    /// 辺を捨てる）。
    ///
    /// 番号は木だけで決まり、見積もりと計画で同じ（描く順や、計画だけが飛ばす字に依らない）。
    #[inline(never)]
    pub(super) fn prepare(&mut self, tree: &Tree, shapes: Option<u64>, b: &'b Budget<'b>) -> Result<(), Error> {
        self.drop_edges = shapes.is_none();
        if tree.text.glyphs.is_empty() {
            return Ok(());
        }
        if let Some(n) = shapes {
            self.shapes = MVec::with_capacity(b, usize::try_from(n).map_err(|_| b.too_large())?)?;
        }
        let number = |n: usize| u32::try_from(n).map_err(|_| b.too_large());
        let mut keys: Interner<'_, u32> = Interner::new(b);
        let mut runs: Interner<'_, u32> = Interner::new(b);
        let mut starts: MVec<'_, u32> = MVec::new(b);
        let mut pairs: Interner<'_, u32> = Interner::new(b);
        let mut dashes = DashKeys::new(b);
        for (i, n) in tree.nodes.as_slice().iter().enumerate() {
            b.spend(cost::OP_STEP)?;
            let Some(run) = tree.glyph_run(n) else { continue };
            let mut at = TextSlots { node: number(i)?, looks: [NO_LOOK; 2], slots: [0; 2] };
            for (side, (look, slots)) in at.looks.iter_mut().zip(&mut at.slots).enumerate() {
                if n.flags & if side == 0 { HAS_FILL } else { HAS_STROKE } == 0 {
                    continue;
                }
                b.spend(cost::OP_STEP.saturating_mul(4))?;
                let dash = if side == 1 && n.dashes[1] != 0 { dashes.number(tree, n, b)? } else { 0 };
                let (key, len) = look_key(n, side, dash);
                let (no, new) = keys.number(key.get(..len).unwrap_or(&[]))?;
                if new {
                    self.looks.push(Looks([Look { epoch: 0, job: 0, linear: [0.0; 4] }; 2]))?;
                }
                *look = no;
                // 同じ見た目の、同じ字形の並び（`use` の写し）は 1 度だけ
                let (r, new) = runs.number(&[no, n.verbs[0], n.verbs[1]])?;
                if new {
                    starts.push(number(self.slots.len())?)?;
                    for g in run.glyphs {
                        let (pair, new) = pairs.number(&[no, g.outline.0, g.linear.0])?;
                        if new {
                            self.cases.push(Cases::NEW)?;
                        }
                        self.slots.push(pair)?;
                    }
                }
                *slots = starts.get(r as usize).copied().unwrap_or(0);
            }
            self.texts.push(at)?;
        }
        self.numbering = [
            keys.counted_bytes(),
            runs.counted_bytes(),
            starts.counted_bytes(),
            pairs.counted_bytes(),
            dashes.counted_bytes(),
        ]
        .iter()
        .fold(0u64, |a, &b| a.saturating_add(b));
        Ok(())
    }

    /// 仕事（描く木・タイル）の始め：前の仕事の型を使わない（タイルを描く順は見積もりと計画で違いうる）。
    pub(super) fn start_job(&mut self) {
        self.job = self.job.saturating_add(1);
    }

    /// 節の見た目に入る：同じ仕事で同じ見た目の節を描いていれば、その型を使い回す。計画の歩く節は見積もりの一部なので、覚えを途中で
    /// 捨てなければ、作る型は見積もりより増えない（使った順で捨てる覚えは、途中の節が抜けるとこれが崩れる）。局所の面（filter）と marker の中は、
    /// 同じ見た目でも描く先の変形が変わりうるので、変われば代を改める。
    fn enter_look(&mut self, look: &TextLook<'_>, b: &Budget<'_>) -> Result<Entered, Error> {
        b.spend(cost::OP_STEP.saturating_mul(4).saturating_add(cost::search(self.texts.len() as u64)))?;
        let i = lower_bound(self.texts.as_slice(), |t| t.node < look.node);
        let mut out = Entered { place: usize::from(look.frame.local), epochs: [0; 2], slots: [0; 2] };
        let Some(at) = self.texts.get(i).filter(|t| t.node == look.node) else { return Ok(out) };
        let linear = [look.t.a, look.t.b, look.t.c, look.t.d];
        for ((&no, &start), (epoch, slot)) in
            at.looks.iter().zip(&at.slots).zip(out.epochs.iter_mut().zip(&mut out.slots))
        {
            let Some(l) = self.looks.get_mut(no as usize).and_then(|l| l.0.get_mut(out.place)) else { continue };
            if l.epoch == 0 || l.job != self.job || l.linear.map(f64::to_bits) != linear.map(f64::to_bits) {
                self.epochs = self.epochs.checked_add(1).ok_or_else(|| b.too_large())?;
                *l = Look { epoch: self.epochs, job: self.job, linear };
            }
            (*epoch, *slot) = (l.epoch, start as usize);
        }
        Ok(out)
    }
}

/// 入った節（[`Bench::enter_look`]）：描く先（ふつうの面が 0・局所の面が 1）と、塗りと線の、代と組の番号の並びの始め。
#[derive(Debug, Clone, Copy)]
struct Entered {
    place: usize,
    epochs: [u32; 2],
    slots: [usize; 2],
}

/// 描く字形の並びの節 1 つ（描く先の座標系への変形 `t`・描く先の枠と箱）。
struct TextLook<'t> {
    tree: &'t Tree,
    n: &'t PathNode,
    /// 木の節の番号
    node: u32,
    t: Transform,
    frame: DrawFrame,
    area: Area,
    q: Quality,
}

/// 辺の置き場と、線を引く一時の置き場。
struct Cut<'a, 'b> {
    edges: &'a mut MVec<'b, Edge>,
    poly: &'a mut PolyBuf<'b>,
    scratch: &'a mut PolyBuf<'b>,
    dashbuf: &'a mut PolyBuf<'b>,
    devbuf: &'a mut PolyBuf<'b>,
    head: &'a mut PolyBuf<'b>,
    dash_scaled: &'a mut MVec<'b, f64>,
}

/// 字形 1 つと、その輪郭（`l` は em から描く座標への線形の変形、`m` は型を作るために丸めたもの：[`glyph::typed`]）。
struct Letter<'t> {
    rec: &'t OutlineRec,
    path: PathRef<'t>,
    l: Transform,
    m: Transform,
    /// 字を組んだ大きさ（描く座標の px。[`Grid::of`]）
    em: f64,
    /// 線を引く座標（輪郭に文字の大きさを掛けたもの）の、1 em の長さ
    size: f64,
}

/// 線を引く座標での、字の線。
struct Nib {
    n: PathNode,
    /// 線を引く座標 → 描く座標
    map: Transform,
    mode: StrokeMode,
}

/// 字 1 つの塗りか線。
enum Made {
    /// 描くものがない
    Nothing,
    /// 寄せた字と、その型と、画素の箱（要る範囲の中。空でない）
    Placed(PlanGlyph, PlanShape, PixelBox),
    /// 寄せない字：辺は置き場の番号から後ろ。細い線なら、色の α に掛ける割合
    Own(usize, Option<f64>),
}

/// どこにある字の型も収まる箱。
const EVERYWHERE: PixelBox = PixelBox { x0: -(BOX as i64), y0: -(BOX as i64), x1: BOX as i64, y1: BOX as i64 };

/// 合成の量（16.16）の比。
fn em_ratio(v: i32) -> f64 {
    f64::from(v) / 65536.0
}

impl Letter<'_> {
    /// 輪郭を写す変形（`at` は寄せない字の原点。`None` は型）。
    fn form(&self, at: Option<Point>) -> &Transform {
        if at.is_some() { &self.l } else { &self.m }
    }

    /// 字の線（`at` は寄せない字の原点。`None` は型：いつも外形を塗る）。型の、合成の太字の線は、太字の幅だけ太い 1 本。寄せない字は、
    /// 太らせた輪郭のそれぞれに、書いた太さで引く（[`GlyphShape::outline`]）。
    fn nib(&self, look: &TextLook<'_>, at: Option<Point>) -> Nib {
        let k = self.size;
        let o = at.unwrap_or(Point::new(0.0, 0.0));
        let l = self.form(at);
        let map = Transform { a: l.a / k, b: l.b / k, c: l.c / k, d: l.d / k, e: o.x, f: o.y };
        let bold = if at.is_some() { 0.0 } else { math::max(em_ratio(self.rec.synth.bold), 0.0) * k };
        let n = PathNode { stroke_width: look.n.stroke_width + bold, ..*look.n };
        let mode = match at {
            Some(_) => stroke_mode(&n, &map, &look.frame),
            None => StrokeMode {
                device: false,
                half: n.stroke_width / 2.0,
                alpha: 1.0,
                dash_unit: 1.0,
                dash_metric: None,
                sigma: map.max_scale(),
                hair: false,
                space: Transform::IDENTITY,
                back: map,
            },
        };
        Nib { n, map, mode }
    }
}

impl<'b> Bench<'b> {
    /// 節の `at` 番目の字 `g` の、塗り（`side` 0）か線（1）を作る（型があれば使い回す）。
    fn make_glyph(
        &mut self,
        (look, entered): (&TextLook<'_>, &Entered),
        side: usize,
        (at, g): (usize, &GlyphItem),
        cut: &mut Cut<'_, 'b>,
        b: &Budget<'_>,
    ) -> Result<Made, Error> {
        let (Some((rec, path)), Some([a, bb, c, d])) = (look.tree.outline(g.outline), look.tree.linear(g.linear))
        else {
            return Ok(Made::Nothing);
        };
        let t = Transform { e: 0.0, f: 0.0, ..look.t };
        let l = t.then(&Transform { a, b: bb, c, d, e: 0.0, f: 0.0 });
        let p = look.t.apply(Point::new(g.x, g.y));
        // 伸び縮み（`textLength`）は節の横だけに掛かるので、文字の大きさは縦の成分にそのまま出る
        let size = math::hypot(bb, d);
        if rec.bounds.is_empty() || !l.finite() || !p.finite() || size.is_nan() || size <= 0.0 {
            return Ok(Made::Nothing);
        }
        // 画面の大きさで組んだ字は、組んだ倍率（変形の縦横の 2 乗平均）を掛けた大きさ
        let scale = if look.n.pad & TEXT_EXACT != 0 {
            1.0
        } else {
            math::hypot(math::hypot(t.a, t.b), math::hypot(t.c, t.d)) / core::f64::consts::SQRT_2
        };
        let em = scale * size;
        let letter = Letter { rec, path, l, m: glyph::typed(&l, em), em, size };
        let start = entered.slots.get(side).copied().unwrap_or(0);
        let pair = self.slots.get(start.saturating_add(at)).map_or(usize::MAX, |&n| n as usize);
        let Some(case) = self.case_of(look, side, (pair, entered), &letter) else { return Ok(Made::Nothing) };
        let grid = grid_from(case.grid);
        let placed = grid.and_then(|k| k.place_glyph(p, &Rect::EMPTY));
        let by = placed.map_or(p, |[x, y]| Point::new(f64::from(x) / ONE as f64, f64::from(y) / ONE as f64));
        // 要る範囲にかからない字は、型も作らない
        let (f, need) = (&case.frame, look.area.need);
        if pixel_box(f.x0 + by.x, f.y0 + by.y, f.x1 + by.x, f.y1 + by.y, 0.0, need).is_empty() {
            return Ok(Made::Nothing);
        }
        let start = cut.edges.len();
        if let Some([x, y]) = placed {
            let shape = if case.shape == UNMADE {
                self.trace(look, side, &letter, None, cut, b)?;
                self.keep_shape((pair, entered.place), start, cut.edges, b)?
            } else {
                case.shape
            };
            let Some(&s) = self.shapes.get(shape as usize) else { return Ok(Made::Nothing) };
            // 寄せられるかは、作った型の本当の箱で見る（とがる角の限りが大きい線は、上の箱が広すぎる）
            if grid.is_some_and(|k| k.place_glyph(p, &s.frame()).is_some()) {
                let g = PlanGlyph { shape, x, y };
                let bbox = s.placed_box(&g).intersect(&need);
                return Ok(if bbox.is_empty() { Made::Nothing } else { Made::Placed(g, s, bbox) });
            }
        }
        let start = cut.edges.len();
        let hair = self.trace(look, side, &letter, Some(p), cut, b)?;
        Ok(if cut.edges.len() == start { Made::Nothing } else { Made::Own(start, hair) })
    }

    /// 組の覚え（今の代のものでなければ、型の箱と寄せ方を求める）。
    fn case_of(
        &mut self,
        look: &TextLook<'_>,
        side: usize,
        (pair, entered): (usize, &Entered),
        letter: &Letter<'_>,
    ) -> Option<Case> {
        let epoch = *entered.epochs.get(side)?;
        let slot = self.cases.get_mut(pair)?.0.get_mut(entered.place)?;
        if slot.epoch != epoch {
            let (l, m, bounds) = (&letter.l, &letter.m, &letter.rec.bounds);
            // 寄せるには大きすぎる輪郭の字は、型も作らない
            let grid = Grid::of(l, letter.em, letter.rec.synth)
                .filter(|k| k.place_glyph(Point::new(0.0, 0.0), &glyph::frame_of(m, bounds, 0.0)).is_some());
            // 寄せる字は型の箱。型を作ってから寄せないと決まることもあるので、寄せない字の箱も入れる
            let both = |of: &dyn Fn(&Transform) -> Rect| if grid.is_some() { of(l).union(&of(m)) } else { of(l) };
            let frame = if side == 0 {
                both(&|t| glyph::fill_frame(t, bounds, letter.rec.synth))
            } else {
                let nib = letter.nib(look, None);
                let pen = pen_of(&nib.n, &nib.map, &nib.mode, look.q);
                // 型の変形と、丸めない変形の、伸びの大きい方
                let sigma = math::max(nib.mode.sigma, l.max_scale() / letter.size);
                let far = pen.half * sigma * reach_factor(&pen);
                // 寄せない字の、合成の太字の縁に引く線
                let edge = glyph::bold_reach(letter.rec.synth) * letter.size;
                let line = look.n.stroke_width / 2.0 * reach_factor(&pen);
                // 寄せない字の細い線は、太さの半分より外の画素にも届く
                let by = math::max(math::max(far, (edge + line) * sigma), 1.0);
                let f = both(&|t| glyph::frame_of(t, bounds, 0.0));
                Rect { x0: f.x0 - by, y0: f.y0 - by, x1: f.x1 + by, y1: f.y1 + by }
            };
            *slot = Case { frame, epoch, shape: UNMADE, grid: grid_code(grid), pad: 0 };
        }
        Some(*slot)
    }

    /// 字の辺を作って置き場に足す（`at` は寄せない字の原点。`None` は型）。寄せない字の細い線なら、色の α に掛ける割合を返す。
    fn trace(
        &mut self,
        look: &TextLook<'_>,
        side: usize,
        letter: &Letter<'_>,
        at: Option<Point>,
        cut: &mut Cut<'_, 'b>,
        b: &Budget<'_>,
    ) -> Result<Option<f64>, Error> {
        let (rec, path, l) = (letter.rec, letter.path, letter.form(at));
        if side == 0 {
            if let Some(p) = at.filter(|_| rec.synth.bold <= 0) {
                // 図形と同じ道（傾きは、y 1 に対する横のずれ）
                let k = em_ratio(rec.synth.slant);
                let t = Transform { c: l.c + l.a * k, d: l.d + l.b * k, e: p.x, f: p.y, ..*l };
                fill_edges(path, &t, look.q, cut.poly, cut.edges, b)?;
                return Ok(None);
            }
            let shape = GlyphShape::new(b, path, rec.synth, l)?;
            let mut sink = EdgeSink::new(cut.edges, Transform::IDENTITY, false, b);
            shape.draw(b, at, &mut sink)?;
            sink.close_loop()?;
            return Ok(None);
        }
        if at.is_none() && look.n.dashes[1] == 0 {
            // 寄せる字の線：広げた曲線にしてから割る（Chrome と同じ順）
            let nib = letter.nib(look, None);
            let pen = pen_of(&nib.n, &nib.map, &nib.mode, look.q);
            let shape = GlyphShape::stroke(
                b,
                path,
                rec.synth,
                l,
                (nib.n.stroke_width / 2.0 / letter.size, pen.join, pen.miter_limit),
            )?;
            let mut sink = EdgeSink::new(cut.edges, Transform::IDENTITY, false, b);
            shape.draw(b, None, &mut sink)?;
            sink.close_loop()?;
            return Ok(None);
        }
        // 線を引く座標の輪郭：傾けてから、文字の大きさを掛ける
        let (k, size) = (em_ratio(rec.synth.slant), letter.size);
        self.coords.clear();
        self.verbs.clear();
        let mut verbs = path.verbs;
        if at.is_some() && rec.synth.bold > 0 {
            GlyphShape::outline(b, path, rec.synth, l, size, &mut RingPath::new(&mut self.verbs, &mut self.coords))?;
            verbs = self.verbs.as_slice();
        } else {
            let mut it = path.coords.iter();
            while let (Some(&x), Some(&y)) = (it.next(), it.next()) {
                self.coords.push((x + k * y) * size)?;
                self.coords.push(y * size)?;
            }
        }
        let nib = letter.nib(look, at);
        let parts = StrokeParts {
            poly: &mut *cut.poly,
            scratch: &mut *cut.scratch,
            dashbuf: &mut *cut.dashbuf,
            devbuf: &mut *cut.devbuf,
            head: &mut *cut.head,
            dash_scaled: &mut *cut.dash_scaled,
            need: if at.is_some() { look.area.need } else { EVERYWHERE },
            grid: look.frame.hair_grid(look.area),
            quarter: at.is_none(),
        };
        let path = PathRef { verbs, coords: self.coords.as_slice() };
        stroke_edges(look.tree, &nib.n, path, &nib.map, &nib.mode, look.q, parts, cut.edges, b)?;
        Ok(nib.mode.hair.then_some(nib.mode.alpha))
    }

    /// 置き場の番号 `start` から後ろの辺を、組 `pair` の型にする。見積もりでは、数えた辺を捨てる。
    fn keep_shape(
        &mut self,
        (pair, place): (usize, usize),
        start: usize,
        edges: &mut MVec<'_, Edge>,
        b: &Budget<'_>,
    ) -> Result<u32, Error> {
        let own = edges.as_mut_slice().get_mut(start..).unwrap_or(&mut []);
        stable_sort(b, own, |x, y| x.y0 < y.y0)?;
        let shape = PlanShape::of(own, start, b)?;
        let no = u32::try_from(self.shapes.len()).ok().filter(|&n| n != UNMADE).ok_or_else(|| b.too_large())?;
        let n = u64::from(shape.edges[1]);
        self.shapes.push(shape)?;
        self.max_shape = self.max_shape.max(n);
        if self.drop_edges {
            self.dropped = self.dropped.saturating_add(n);
            edges.truncate(start);
        }
        if let Some(c) = self.cases.get_mut(pair).and_then(|c| c.0.get_mut(place)) {
            c.shape = no;
        }
        Ok(no)
    }

    /// 確保した量。
    fn bytes(&self) -> u64 {
        [
            self.texts.counted_bytes(),
            self.slots.counted_bytes(),
            self.looks.counted_bytes(),
            self.cases.counted_bytes(),
            self.numbering,
            self.shapes.counted_bytes(),
            self.verbs.counted_bytes(),
            self.coords.counted_bytes(),
        ]
        .iter()
        .fold(0u64, |a, &b| a.saturating_add(b))
    }
}

/// 寄せた字の続き（描く項目 1 つになる）。
struct Batch {
    side: usize,
    /// 置いた字の数・型の辺の数の最大・画素の箱の和
    count: u32,
    max_edges: u32,
    bbox: PixelBox,
    /// 描く先の層の窓（[`TextOut::window`]）で 1 字ずつ切った箱の和。層の矩形はこれだけ広がる：和を取ってから切ると、続きの分かれ方
    /// （見積もりは、色が透明な側も描くとみなす）で変わり、窓の外の字どうしの間も入る
    inside: PixelBox,
}

impl Batch {
    const EMPTY: Batch = Batch { side: 0, count: 0, max_edges: 0, bbox: PixelBox::EMPTY, inside: PixelBox::EMPTY };
}

/// 歩き（[`walk_text`]）が作ったものを受け取る口（見積もりと計画）。
trait TextOut {
    /// 描く先の層の窓（層の限りと、据えた clip の交わり。箱を広げる層がなければ空）。節 1 つを歩く間は変わらない。
    fn window(&self) -> PixelBox;
    /// 寄せた字を 1 つ、続きに足す。
    fn put_placed(&mut self, side: usize, g: PlanGlyph, s: &PlanShape, bbox: &PixelBox) -> Result<(), Error>;
    /// 寄せた字の続きを項目にする。
    fn put_batch(&mut self, run: &Batch) -> Result<(), Error>;
    /// 寄せない字 1 つを項目にする（辺は `start` から後ろ。`hair` は細い線の α の割合）。
    fn put_own(
        &mut self,
        side: usize,
        start: usize,
        hair: Option<f64>,
        edges: &mut MVec<'_, Edge>,
    ) -> Result<(), Error>;
}

/// 節の字を、描く順に作って `out` に渡す（見積もりと計画が同じに通る）。`parts` は描く塗りと線（[`HAS_FILL`]・[`HAS_STROKE`]）の順。
#[inline(never)]
fn walk_text<'b>(
    look: &TextLook<'_>,
    parts: &[u8],
    bench: &mut Bench<'b>,
    cut: &mut Cut<'_, 'b>,
    out: &mut dyn TextOut,
    b: &Budget<'_>,
) -> Result<(), Error> {
    let Some(run) = look.tree.glyph_run(look.n) else { return Ok(()) };
    let entered = bench.enter_look(look, b)?;
    let mut batch = Batch::EMPTY;
    let window = out.window();
    for piece in run.pieces {
        b.spend(cost::OP_STEP)?;
        let mut first = (piece.glyphs[0] as usize).saturating_sub(look.n.verbs[0] as usize);
        for item in run.piece_items(piece) {
            let glyphs = match item {
                PieceItem::Glyphs(glyphs) => glyphs,
                // 飾りの線（M6 の単位 D）は、まだ描かない：項目の数・見積もり・描く順・群の不透明度を畳む判定（木を作る段）は、線を
                // 描く単位がここと一緒に足す
                PieceItem::Line(_) => {
                    b.spend(cost::OP_STEP)?;
                    continue;
                }
            };
            for &what in parts {
                let side = usize::from(what == HAS_STROKE);
                for (k, g) in glyphs.iter().enumerate() {
                    b.spend(cost::GLYPH_MAKE)?;
                    let made = bench.make_glyph((look, &entered), side, (first.saturating_add(k), g), cut, b)?;
                    // 続きを切る：塗りと線の変わり目と、寄せない字の前
                    let cuts = match made {
                        Made::Nothing => false,
                        Made::Placed(..) => batch.side != side,
                        Made::Own(..) => true,
                    };
                    if cuts && batch.count > 0 {
                        out.put_batch(&batch)?;
                        batch = Batch::EMPTY;
                    }
                    match made {
                        Made::Nothing => {}
                        Made::Placed(g, s, bbox) => {
                            out.put_placed(side, g, &s, &bbox)?;
                            batch.side = side;
                            batch.count = batch.count.checked_add(1).ok_or_else(|| b.too_large())?;
                            batch.max_edges = batch.max_edges.max(s.edges[1]);
                            batch.bbox = batch.bbox.union(&bbox);
                            batch.inside = batch.inside.union(&bbox.intersect(&window));
                        }
                        Made::Own(start, hair) => out.put_own(side, start, hair, cut.edges)?,
                    }
                }
            }
            first = first.saturating_add(glyphs.len());
        }
    }
    if batch.count > 0 {
        out.put_batch(&batch)?;
    }
    Ok(())
}

/// 節の、描く塗りと線の順（`paint-order`）。描かない側（色がないか、太さのない線）は除く。文字に marker は付かないので、塗りと線の間で
/// 分けて描く命令（[`crate::tree::PAINT_FIRST`] など）は来ない。
fn sides(n: &PathNode, shown: [bool; 2]) -> ([u8; 2], usize) {
    let order = if n.flags & crate::tree::STROKE_FIRST != 0 { [HAS_STROKE, HAS_FILL] } else { [HAS_FILL, HAS_STROKE] };
    let (mut out, mut k) = ([0u8; 2], 0usize);
    for what in order {
        let [fill, stroke] = shown;
        let on = if what == HAS_FILL { fill } else { stroke && n.stroke_width > 0.0 };
        if on && n.flags & what != 0 {
            if let Some(o) = out.get_mut(k) {
                *o = what;
            }
            k = k.saturating_add(1);
        }
    }
    (out, k)
}

/// 見積もりの、文字の置き場（計画は、どれも見積もりの数の容量で取る）。
pub(super) struct EstText<'b> {
    bench: Bench<'b>,
    edges: MVec<'b, Edge>,
    /// 部分パスの点・まとめた点・破線の部分・描く座標系の点・最初の部分
    bufs: [PolyBuf<'b>; 5],
    dash_scaled: MVec<'b, f64>,
    glyphs: u64,
    /// 文字の分を払う所（計画の段の手間の上限と、見積もりの段の確保の上限）
    b: &'b Budget<'b>,
}

impl<'b> EstText<'b> {
    /// 置き場を作り、組に番号を付ける手間（計画も同じに払う）を `tot` に足す。
    pub(super) fn new(tree: &Tree, tot: &mut Totals, b: &'b Budget<'b>) -> Result<EstText<'b>, Error> {
        let start = b.work();
        let mut bench = Bench::new(b);
        bench.prepare(tree, None, b).map_err(as_estimate)?;
        tot.plan_work = tot.plan_work.saturating_add(b.work().saturating_sub(start));
        Ok(EstText {
            bench,
            edges: MVec::new(b),
            bufs: [PolyBuf::new(b), PolyBuf::new(b), PolyBuf::new(b), PolyBuf::new(b), PolyBuf::new(b)],
            dash_scaled: MVec::new(b),
            glyphs: 0,
            b,
        })
    }

    pub(super) fn start_job(&mut self) {
        self.bench.start_job();
    }

    /// 計画の置き場の大きさを `tot` に足す（すべての仕事のあとに 1 度）。
    pub(super) fn close_text(self, tot: &mut Totals) {
        let shapes = self.bench.shapes.len() as u64;
        (tot.glyphs, tot.shapes, tot.max_shape) = (self.glyphs, shapes, self.bench.max_shape);
        tot.edges = tot.edges.saturating_add(self.bench.dropped);
        let [poly, scratch, dash, device, head] = self.bufs.each_ref().map(|p| p.pts.capacity() as u64);
        for (bit, n) in [
            (0, poly),
            (super::BUF_STROKE, scratch),
            (super::BUF_DEVICE, device),
            (super::BUF_DASH, dash),
            (super::BUF_DASH, head),
        ] {
            if n > 0 {
                tot.scratch_points = tot.scratch_points.max(n);
                tot.buffers |= bit;
            }
        }
        tot.max_dashes = tot.max_dashes.max(self.dash_scaled.capacity() as u64);
        if self.bench.texts.is_empty() {
            return;
        }
        // 計画が見積もりと別に取る置き場（型・置いた字・線を引く座標など）の分
        tot.plan_work = tot.plan_work.saturating_add(cost::ALLOC_STEP.saturating_mul(4));
        // 伸ばす置き場の山（伸ばす間は、古い領域も生きる）。計画の番号の表も同じ
        let point = (size_of::<Point>() as u64).saturating_add(1);
        let points = poly.saturating_add(scratch).saturating_add(dash).saturating_add(device).saturating_add(head);
        tot.text_bytes = self
            .bench
            .bytes()
            .saturating_add(self.edges.counted_bytes())
            .saturating_add(self.dash_scaled.counted_bytes())
            .saturating_add(points.saturating_mul(point))
            .saturating_mul(2);
    }
}

/// 見積もりの、文字の分の誤り：確保の上限は、見積もりの段のもの。
fn as_estimate(e: Error) -> Error {
    match e {
        Error::Limit(l) if l.resource == Resource::Memory => Error::Limit(LimitError { stage: Stage::Estimate, ..l }),
        e => e,
    }
}

/// 塗り 1 つ（側ごと。寄せない字の細い線は α が違えば別）を、続けて使う間。
#[derive(Clone, Copy, PartialEq)]
struct Tint {
    side: usize,
    alpha: u64,
}

/// 見積もりの受け取る口。
struct EstOut<'x, 'e> {
    look: &'x TextLook<'x>,
    tot: &'x mut Totals,
    tiles: super::EstPatterns<'x, 'e>,
    open: &'x mut [EstLayer],
    /// 描く先の層の番号と窓（[`TextOut::window`]）
    into: (Option<usize>, PixelBox),
    /// 塗りの節か（clip の被覆は塗りの色を使わない）と、据えた clip の下か
    paint: bool,
    under: bool,
    outer: Option<usize>,
    node: u32,
    tint: Option<Tint>,
    glyphs: &'x mut u64,
    b: &'x Budget<'x>,
}

impl EstOut<'_, '_> {
    /// 塗る画素 1 つごとの、被覆と塗りの色の手間。
    fn per_pixel(&self, side: usize) -> u64 {
        let shade = self.side_paint(side).map_or(0, |r| shader_cost(r.kind, u64::from(r.stops[1]), r.linear_rgb != 0));
        shade.saturating_add(if self.under { cost::CLIP_PIXEL } else { 0 })
    }

    fn side_paint(&self, side: usize) -> Option<&crate::tree::PaintRec> {
        let what = if side == 0 { HAS_FILL } else { HAS_STROKE };
        super::paint_rec(self.look.tree, self.look.n, side, what).filter(|_| self.paint)
    }

    /// 項目 1 つ（箱 `bbox` と、窓で切った箱 `inside`・辺の数の最大 `edges`・描く手間 `work`）。
    fn text_item(
        &mut self,
        (side, alpha): (usize, f64),
        (bbox, inside): (&PixelBox, &PixelBox),
        edges: u64,
        work: u64,
    ) -> Result<(), Error> {
        self.b.spend(cost::OP_STEP.saturating_mul(4))?;
        if let Some(l) = self.into.0.and_then(|i| self.open.get_mut(i)) {
            l.union = l.union.union(inside);
        }
        let tint = Tint { side, alpha: alpha.to_bits() };
        if let Some(rec) =
            super::paint_rec(self.look.tree, self.look.n, side, if side == 0 { HAS_FILL } else { HAS_STROKE })
                .filter(|_| self.paint)
        {
            let new = self.tint != Some(tint);
            if new {
                self.tot.shaders = self.tot.shaders.saturating_add(1);
                self.tot.plan_work = self.tot.plan_work.saturating_add(SHADER_WORK);
            }
            if rec.kind == crate::tree::GRAD_PATTERN {
                self.tiles.refer(self.tot, rec, &self.look.t, bbox, (self.outer, self.node), self.b)?;
            }
        }
        self.tint = Some(tint);
        let t = &mut *self.tot;
        t.items = t.items.saturating_add(1);
        t.max_item_edges = t.max_item_edges.max(edges);
        t.render_work = t.render_work.saturating_add(work).saturating_add(region_search(edges));
        t.region_self = t.region_self.saturating_add(cost::OP_STEP).saturating_add(region_search(edges));
        Ok(())
    }
}

impl TextOut for EstOut<'_, '_> {
    fn window(&self) -> PixelBox {
        self.into.1
    }

    fn put_placed(&mut self, side: usize, _: PlanGlyph, s: &PlanShape, bbox: &PixelBox) -> Result<(), Error> {
        *self.glyphs = self.glyphs.saturating_add(1);
        let work = cost::GLYPH_DRAW
            .saturating_add(s.draw_work(bbox))
            .saturating_add(bbox.area().saturating_mul(self.per_pixel(side)));
        let t = &mut *self.tot;
        t.render_work = t.render_work.saturating_add(work);
        t.region_self = t.region_self.saturating_add(cost::GLYPH_DRAW);
        t.plan_work = t.plan_work.saturating_add(push_cost(size_of::<PlanGlyph>() as u64));
        Ok(())
    }

    fn put_batch(&mut self, run: &Batch) -> Result<(), Error> {
        self.text_item((run.side, 1.0), (&run.bbox, &run.inside), u64::from(run.max_edges), 0)
    }

    fn put_own(
        &mut self,
        side: usize,
        start: usize,
        hair: Option<f64>,
        edges: &mut MVec<'_, Edge>,
    ) -> Result<(), Error> {
        let s = settle_edges(edges, start, hair.is_some(), self.look.area.need, self.b)?;
        edges.truncate(start);
        self.tot.edges = self.tot.edges.saturating_add(s.count);
        let per = self.per_pixel(side);
        let work = if hair.is_some() {
            self.tot.region_self = self.tot.region_self.saturating_add(s.count.saturating_mul(HAIR_SEGMENT));
            s.count
                .saturating_mul(HAIR_SEGMENT)
                .saturating_add(s.cells.saturating_mul(HAIR_STEP))
                .saturating_add(s.cells.saturating_mul(2).saturating_mul(cost::PAINT_PIXEL.saturating_add(per)))
        } else {
            render_work(s.bbox.height(), s.bbox.width(), s.count, s.cells, s.rows, s.crossings)
                .saturating_add(s.bbox.area().saturating_mul(per))
        };
        self.text_item((side, hair.unwrap_or(1.0)), (&s.bbox, &s.bbox.intersect(&self.into.1)), s.count, work)
    }
}

/// 計画の受け取る口。
struct PlanOut<'x, 'b> {
    look: &'x TextLook<'x>,
    glyphs: &'x mut MVec<'b, PlanGlyph>,
    items: &'x mut MVec<'b, DrawItem>,
    layers: &'x mut [PlanLayer],
    /// 描く先の層の番号と窓（[`TextOut::window`]）
    into: (Option<usize>, PixelBox),
    shaders: &'x mut MVec<'b, crate::paint::grad::Shader>,
    tiles: &'x mut MVec<'b, super::tile::PlanTile>,
    keys: &'x mut crate::mem::SortedMap<'b, super::tile::TileKey, u32>,
    deps: &'x mut MVec<'b, super::tile::TileDep>,
    max_item: &'x mut u64,
    /// 項目の種類（[`ITEM_PAINT`]・[`ITEM_CLIP_TEXT`]）と、据えた clip の下か
    kind: u8,
    under: bool,
    outer: Option<usize>,
    node: u32,
    /// 塗りと線の色（乗算しない）
    colors: [[f64; 4]; 2],
    /// 続けて使う塗りと、その番号（描けない塗りなら None）
    tint: Option<(Tint, Option<u32>)>,
    /// 続きの、置いた字の始め
    first: usize,
    b: &'x Budget<'x>,
}

impl PlanOut<'_, '_> {
    /// 項目 `it`（箱を窓で切ったものが `inside`）に色と塗りを入れて積む。描けない塗りなら偽（積まない）。
    fn text_item(&mut self, side: usize, hair: Option<f64>, inside: &PixelBox, it: DrawItem) -> Result<bool, Error> {
        self.b.spend(cost::OP_STEP.saturating_mul(4))?;
        let b = self.b;
        let bbox = it.pixel_box();
        let base = self.colors.get(side).copied().unwrap_or([0.0; 4]);
        let [r, g, bl, a] = base;
        let color = [r, g, bl, hair.map_or(a, |k| hair_alpha(a, k))];
        let what = if side == 0 { HAS_FILL } else { HAS_STROKE };
        let rec = super::paint_rec(self.look.tree, self.look.n, side, what).filter(|_| self.kind == ITEM_PAINT);
        let tint = Tint { side, alpha: hair.unwrap_or(1.0).to_bits() };
        let shader = match rec {
            None => NO_SHADER,
            Some(rec) => {
                let known = self.tint.filter(|(t, _)| *t == tint).map(|(_, at)| at);
                let pattern = rec.kind == crate::tree::GRAD_PATTERN;
                let at = match known {
                    // 同じ pattern の続き：タイルの窓だけを広げる
                    Some(Some(at)) if pattern => {
                        let own = self.shaders.get(at as usize).map(|s| (s.stops[0], s.inv));
                        if let Some((k, inv)) = own
                            && let Some(t) = self.tiles.get_mut(k as usize)
                        {
                            super::tile::add_ref(t, super::tile::ref_id(self.outer, self.node), &bbox, &inv);
                        }
                        Some(at)
                    }
                    Some(at) => at,
                    None if pattern => {
                        let t = &self.look.t;
                        let req = TileReq { rec, t, alpha: color[3], bbox, outer: self.outer, node: self.node };
                        push_pattern(req, self.tiles, self.keys, self.deps, self.shaders, b)?
                    }
                    None => push_shader(rec, &self.look.t, color[3], self.shaders, b)?,
                };
                self.tint = Some((tint, at));
                match at {
                    Some(at) => at,
                    None => return Ok(false),
                }
            }
        };
        self.items.push(DrawItem {
            color: crate::paint::premultiply(color),
            kind: self.kind,
            under_clip: u8::from(self.under),
            shader,
            ..it
        })?;
        *self.max_item = (*self.max_item).max(u64::from(it.edge_count()));
        if let Some(l) = self.into.0.and_then(|i| self.layers.get_mut(i)) {
            l.union = l.union.union(inside);
        }
        Ok(true)
    }
}

/// 字の項目の決まった欄（文字の塗りはいつも非ゼロ・反エイリアス）。
fn blank(edges: [u32; 2], bbox: &PixelBox, rule: u8) -> DrawItem {
    DrawItem {
        edges,
        bbox: [bbox.x0, bbox.y0, bbox.x1, bbox.y1],
        cells: 0,
        edge_rows: 0,
        crossings: 0,
        color: [0; 4],
        rule,
        aa: 1,
        kind: ITEM_PAINT,
        under_clip: 0,
        max_dy: 0,
        shader: NO_SHADER,
    }
}

impl TextOut for PlanOut<'_, '_> {
    fn window(&self) -> PixelBox {
        self.into.1
    }

    fn put_placed(&mut self, _: usize, g: PlanGlyph, _: &PlanShape, _: &PixelBox) -> Result<(), Error> {
        self.glyphs.push(g)
    }

    fn put_batch(&mut self, run: &Batch) -> Result<(), Error> {
        let start = u32::try_from(self.first).map_err(|_| self.b.too_large())?;
        let it = blank([start, run.count], &run.bbox, RULE_GLYPHS);
        let it = DrawItem { edge_rows: u64::from(run.max_edges), ..it };
        if !self.text_item(run.side, None, &run.inside, it)? {
            self.glyphs.truncate(self.first);
        }
        self.first = self.glyphs.len();
        Ok(())
    }

    fn put_own(
        &mut self,
        side: usize,
        start: usize,
        hair: Option<f64>,
        edges: &mut MVec<'_, Edge>,
    ) -> Result<(), Error> {
        let s = settle_edges(edges, start, hair.is_some(), self.look.area.need, self.b)?;
        let number = |n: u64| u32::try_from(n).map_err(|_| self.b.too_large());
        let it = blank([number(start as u64)?, number(s.count)?], &s.bbox, if hair.is_some() { RULE_HAIR } else { 0 });
        let Settled { cells, rows, crossings, max_dy, .. } = s;
        let it = DrawItem { cells, edge_rows: rows, crossings, max_dy, ..it };
        if !self.text_item(side, hair, &s.bbox.intersect(&self.into.1), it)? {
            edges.truncate(start);
        }
        Ok(())
    }
}

impl Tree {
    /// 字形の並びの節 1 つの見積もり（計画の [`Tree::plan_text`] と同じ歩き）。
    #[inline(never)]
    #[allow(clippy::too_many_arguments, reason = "見積もりの途中の置き場をまとめて渡す")]
    pub(super) fn est_text(
        &self,
        op: &Op,
        n: &PathNode,
        st: &EstAt<'_>,
        open: &mut MVec<'_, EstLayer>,
        q: Quality,
        tot: &mut Totals,
        et: &mut EstTiles<'_>,
    ) -> Result<(), Error> {
        let b = et.text.b;
        let start = b.work();
        let Some(t) = drawable(n, &st.frame) else { return Ok(()) };
        if st.frame.ink {
            tot.plan_work = tot.plan_work.saturating_add(super::ink_work(n));
        }
        let look = TextLook { tree: self, n, node: op.a, t, frame: st.frame, area: st.area, q };
        let (order, count) = sides(n, [true; 2]);
        let (text, tiles) = et.split();
        let EstText { bench, edges, bufs: [poly, scratch, dashbuf, devbuf, head], dash_scaled, glyphs, .. } = text;
        let mut cut = Cut { edges, poly, scratch, dashbuf, devbuf, head, dash_scaled };
        let mut out = EstOut {
            look: &look,
            tot: &mut *tot,
            tiles,
            under: op.kind == OP_PAINT && open.last().is_some_and(|l| l.active != 0),
            into: {
                let (at, clip) = est_target(open.as_slice());
                let l = at.and_then(|i| open.as_slice().get(i)).filter(|l| l.bpp == 0);
                (at.filter(|_| l.is_some()), l.map_or(PixelBox::EMPTY, |l| l.limit.intersect(&clip)))
            },
            open: open.as_mut_slice(),
            paint: op.kind == OP_PAINT,
            outer: st.outer,
            node: op.a,
            tint: None,
            glyphs,
            b,
        };
        walk_text(&look, order.get(..count).unwrap_or(&[]), bench, &mut cut, &mut out, b).map_err(as_estimate)?;
        // 計画は、見積もりの歩きが払った手間の内で同じ型と項目を作る
        tot.plan_work = tot.plan_work.saturating_add(b.work().saturating_sub(start));
        Ok(())
    }

    /// 字形の並びの節 1 つの計画。`colors` は塗りと線の色（塗らない側は `None`）。
    #[inline(never)]
    pub(super) fn plan_text(
        &self,
        cx: &mut PlanCx<'_, '_>,
        st: &PlanAt<'_, '_>,
        op: &Op,
        n: &PathNode,
        q: Quality,
        b: &Budget<'_>,
    ) -> Result<(), Error> {
        let Some(t) = drawable(n, &st.frame) else { return Ok(()) };
        if st.frame.ink {
            super::add_ink(cx.layers, self.text_ink(n, &t, &st.frame.base_map, b)?);
        }
        let colors = [0usize, 1].map(|side| super::context_color(n, side, st.ctx));
        let (order, count) = sides(n, colors.map(|c| c.is_some_and(|c| c[3] > 0.0)));
        let look = TextLook { tree: self, n, node: op.a, t, frame: st.frame, area: st.area, q };
        let mut cut = Cut {
            edges: &mut *cx.edges,
            poly: &mut *cx.poly,
            scratch: &mut *cx.scratch,
            dashbuf: &mut *cx.dashbuf,
            devbuf: &mut *cx.devbuf,
            head: &mut *cx.head,
            dash_scaled: &mut *cx.dash_scaled,
        };
        let first = cx.glyphs.len();
        let mut out = PlanOut {
            look: &look,
            glyphs: &mut *cx.glyphs,
            items: &mut *cx.items,
            under: op.kind == OP_PAINT && cx.layers.last().is_some_and(|l| l.effect == 2),
            into: {
                let (at, clip) = plan_target(cx.layers.as_slice());
                let l = at.and_then(|i| cx.layers.as_slice().get(i)).filter(|l| l.effect == 0);
                (at.filter(|_| l.is_some()), l.map_or(PixelBox::EMPTY, |l| l.limit.intersect(&clip)))
            },
            layers: cx.layers.as_mut_slice(),
            shaders: &mut *cx.shaders,
            tiles: &mut *cx.tiles,
            keys: &mut *cx.keys,
            deps: &mut *cx.deps,
            max_item: &mut *cx.max_item,
            kind: if op.kind == OP_CLIP_PAINT { ITEM_CLIP_TEXT } else { ITEM_PAINT },
            outer: st.tile,
            node: op.a,
            colors: colors.map(|c| c.unwrap_or([0.0; 4])),
            tint: None,
            first,
            b: super::budget_ref(b),
        };
        walk_text(&look, order.get(..count).unwrap_or(&[]), &mut *cx.text, &mut cut, &mut out, b)
    }
}

impl Tree {
    /// 字形の並びの節の、局所の面の中身の箱（[`super::ink_box`]。手間は [`super::ink_work`] の内：字ごとに輪郭の箱を写す）。
    pub(super) fn text_ink(
        &self,
        n: &PathNode,
        t: &Transform,
        user: &Transform,
        b: &Budget<'_>,
    ) -> Result<PixelBox, Error> {
        b.spend(cost::OP_STEP)?;
        let mut r = Rect::EMPTY;
        for g in self.glyph_run(n).map_or(&[][..], |run| run.glyphs) {
            b.spend(cost::BOUNDS_SEGMENT)?;
            if let (Some((rec, _)), Some([a, bb, c, d])) = (self.outline(g.outline), self.linear(g.linear))
                && !rec.bounds.is_empty()
            {
                let (own, by) = (rec.bounds, math::max(em_ratio(rec.synth.bold), 0.0) / 2.0);
                let own = Rect { x0: own.x0 - by, y0: own.y0 - by, x1: own.x1 + by, y1: own.y1 + by };
                let own = own.transformed(&Transform { a, b: bb, c, d, e: g.x, f: g.y });
                r.add(Point::new(own.x0, own.y0));
                r.add(Point::new(own.x1, own.y1));
            }
        }
        // 角の見込み（線のとがり）は図形の節だけ
        Ok(super::ink_of(n, r, false, t, user))
    }
}

/// 計画が持ち続ける、文字の表。
#[derive(Debug)]
pub(crate) struct TextTables {
    pub(crate) glyphs: Frozen<PlanGlyph>,
    pub(crate) shapes: Frozen<PlanShape>,
    pub(crate) max_shape: u64,
}

impl PartialEq for TextTables {
    fn eq(&self, o: &TextTables) -> bool {
        self.glyphs.as_slice() == o.glyphs.as_slice()
            && self.shapes.as_slice() == o.shapes.as_slice()
            && self.max_shape == o.max_shape
    }
}

impl TextTables {
    pub(super) fn of(glyphs: MVec<'_, PlanGlyph>, bench: Bench<'_>) -> TextTables {
        TextTables { glyphs: glyphs.freeze(), max_shape: bench.max_shape, shapes: bench.shapes.freeze() }
    }

    /// 持ち続ける量。
    pub(super) fn bytes(&self) -> u64 {
        self.glyphs.bytes().saturating_add(self.shapes.bytes())
    }
}
