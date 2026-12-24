//! 段 5：計画と見積もり（architecture.md §3・§3.1・§4.5・§6.1・§8・ADR-37・ADR-38）。
//!
//! - 計画（`Tree::plan`）：倍率から、節ごとに平坦化した点・破線・線の外形を作り、固定小数の辺（y の順）と、画素の外接矩形・
//!   色・塗りの規則を持つ「描く項目」にする（塗りと線で 1 つずつ。`paint-order` の順）。`Plan` は範囲に依らない
//! - 見積もり（`Tree::estimate`）：点を作らずに、節ごとの数え（分ける数の和・部分パスの数・描く座標系の制御多角形の長さ・
//!   線を作る座標系の制御多角形の長さと曲がる角の和）から閉じた式で上限を求める。曲がる角の和は、平坦化した折れ線の
//!   曲がる角の和以上（内接する折れ線の曲がる角は曲線の全曲率以下、Bézier の全曲率は制御多角形の曲がる角以下）なので、
//!   round の継ぎ目の円弧の点の和の上限になる
//! - 辺の置き場は見積もりの上限の数で最初に取り（伸ばさない）、最後に使った長さに詰めて写す（持ち続ける量は実際の量。
//!   項目の置き場は見積もりの容量のまま）。一時の置き場は要るものだけ取る。要る範囲（ADR-204）と交わらない節は見積もりも計画も飛ばす
//! - 範囲の見積もり（`Plan::estimate_region`）は、計画で持った辺ごとの上限（辺を項目の矩形の行で切った部分の、セル ≤
//!   (|Δx| + |Δy|) / 1 画素 + 4 と 行の数 × (幅 + 3) の小さい方）から求める。
//!   同じ形の式なので、全体に含まれる範囲の見積もりは `RenderEstimate.render` を超えない（FR-OUT-06）

mod fx;
pub(crate) mod glyph;
pub(crate) mod image;
mod marks;
pub(crate) mod tile;

use crate::budget::{Budget, Estimate};
use crate::cancel::Cancel;
use crate::cost;
use crate::doc::PixelSize;
use crate::error::{Error, Invalid, InvalidReason, Resource, Stage};
use crate::geom::flatten::{BOX, Flat, flatten_seg_with, pieces};
use crate::geom::hairline::{
    HAIR_ARC_PART_WORK, HAIR_CONIC_NODE, HAIR_CUBIC_SPLIT_WORK, HairCurve, HairCurves, HairEnds, hair_caps,
    hair_curve_flatten, hair_curve_huge, hair_curve_slack, hair_curves, hair_map, hair_piece_count, hair_piece_flatten,
    hair_split,
};
use crate::geom::measure::scale_ratio;
use crate::geom::stroke::{
    Cap, Dashes, Join, LoopSink, PHASE_SNAP, Pen, Poly, PolyBuf, Skip, dash_polyline, dash_seg_len, hair_cap_ext,
    hair_polyline, stroke_polyline,
};
use crate::geom::{PathRef, PathSeg, Point, Rect, Transform};
use crate::limits::RenderLimits;
use crate::math;
use crate::mem::{Frozen, MVec, Plain, SortedMap, lower_bound_try, stable_sort};
use crate::raster::hair::{HAIR_SEGMENT, HAIR_STEP, HAIR_TILE, HairGrid};
use crate::raster::{Edge, FillRule, ONE, PixelBox, push_segment};
use crate::tree::{
    CAP_ROUND, CAP_SQUARE, CRISP, EVEN_ODD, Group, HAS_FILL, HAS_STROKE, JOIN_BEVEL, JOIN_ROUND, NON_SCALING,
    OP_CLIP_BEGIN, OP_CLIP_CHILD_BEGIN, OP_CLIP_CHILD_END, OP_CLIP_END, OP_CLIP_PAINT, OP_CLIP_POP, OP_CLIP_SET,
    OP_FILTER_BEGIN, OP_FILTER_END, OP_IMAGE_BEGIN, OP_IMAGE_END, OP_MARKER, OP_MASK_BEGIN, OP_MASK_END, OP_PAINT,
    OP_POP, OP_PUSH, Op, PAINT_FIRST, PAINT_SECOND, PATH_LENGTH_ZERO, PathNode, STROKE_FIRST, Tree,
};

/// 平坦化の許容の誤差（画素。仮。ADR-89 (4) で差の例を見てから決める）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Quality {
    pub(crate) tol: f64,
}

impl Quality {
    pub(crate) const DEFAULT: Quality = Quality { tol: 0.1 };
}

/// 描く設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderOptions {
    /// 倍率（正の有限の数。描く座標系 = ユーザー単位 × 倍率。FR-OUT-03）
    pub scale: f64,
    pub limits: RenderLimits,
}

impl RenderOptions {
    /// 倍率 1・既定の上限。
    pub const DEFAULT: RenderOptions = RenderOptions { scale: 1.0, limits: RenderLimits::DEFAULT };
}

/// 計画と描く前の見積もり。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderEstimate {
    /// 計画（`Plan` が持ち続ける量を含む）
    pub plan: Estimate,
    /// 全体を 1 度描く分
    pub render: Estimate,
}

/// 描く項目（塗りか線の 1 つ）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DrawItem {
    /// 塗り（[`ITEM_PAINT`]）と clip の節（[`ITEM_CLIP_PAINT`]）は辺の範囲（始めと数）。ほかの種類は辺を持たず、mask・filter・
    /// プリミティブの番号や層の数（種類の説明）。辺の数は [`DrawItem::edge_count`] で読む
    pub(crate) edges: [u32; 2],
    /// 画素の外接矩形（要る範囲の中。x0・y0・x1・y1）
    pub(crate) bbox: [i64; 4],
    /// セルの数と、辺が行にかかる数と、副走査線の交わりの数の上限（どの範囲でも）。細い線は項目の矩形の中で回る列の数
    /// （[`crate::raster::hair::hair_steps`] の和）で、ほかは 0
    pub(crate) cells: u64,
    pub(crate) edge_rows: u64,
    pub(crate) crossings: u64,
    /// 乗算済みの色
    pub(crate) color: [u8; 4],
    /// 塗りの規則（0 非ゼロ・1 偶奇・[`RULE_HAIR`] 細い線。層の項目は混ぜ方）と反エイリアス（1 あり）
    pub(crate) rule: u8,
    pub(crate) aa: u8,
    /// 項目の種類（[`ITEM_PAINT`]・[`ITEM_PUSH`]・[`ITEM_POP`]）。層の項目は `bbox` が層の矩形、`color[3]` が不透明度
    /// （8 ビット）、`rule` が混ぜ方
    pub(crate) kind: u8,
    /// 据えた clip の下の塗り・層の合成（描く段が画素ごとに被覆を掛ける。手間を足す。ADR-131）なら 1
    pub(crate) under_clip: u8,
    /// 辺の高さ（固定小数。細い線は 1/64 画素）の最大（範囲にかかりうる辺の始めを 2 分の探索で求める。§6.1）
    pub(crate) max_dy: u32,
    /// グラデーションの塗り（[`Plan::shaders`] の番号。単色なら [`NO_SHADER`]。`color[3]` は塗りの不透明度。C3）
    pub(crate) shader: u32,
}

/// 単色の項目（[`DrawItem::shader`]）。
pub(crate) const NO_SHADER: u32 = u32::MAX;

/// 細い線の項目の塗りの規則（[`DrawItem::rule`]。辺は細い線の区間で、描く段は区間ごとに画素を重ねる。ADR-183）。
pub(crate) const RULE_HAIR: u8 = 2;

impl Plain for DrawItem {}

/// 描く項目の種類：塗る・層を積む（以後の塗りは層に描く）・層を下ろす（層を下に重ねる）。
pub(crate) const ITEM_PAINT: u8 = 0;
pub(crate) const ITEM_PUSH: u8 = 1;
pub(crate) const ITEM_POP: u8 = 2;
/// clip の被覆の層（1 画素 1 バイト）を積む（`rule` は和の型 0 か子ごとの型 1）・子 1 つの被覆の層を積む・節の被覆を足す・
/// 子の被覆を下ろして重ねる・被覆を下ろして下の層に掛ける（ADR-123）。
pub(crate) const ITEM_CLIP_BEGIN: u8 = 3;
pub(crate) const ITEM_CLIP_CHILD_BEGIN: u8 = 4;
pub(crate) const ITEM_CLIP_PAINT: u8 = 5;
pub(crate) const ITEM_CLIP_CHILD_END: u8 = 6;
pub(crate) const ITEM_CLIP_END: u8 = 7;
/// mask の中身の層（RGBA）を積む・下ろして下の層に掛ける（`edges[0]` は [`Plan::masks`] の番号）。
pub(crate) const ITEM_MASK_BEGIN: u8 = 8;
pub(crate) const ITEM_MASK_END: u8 = 9;
/// 和の型の clip の被覆を据える（下の据えた被覆と掛け合わせ、以後の描く先への書き込みに掛ける）・外す（ADR-131）。矩形は
/// 被覆の層のもの。
pub(crate) const ITEM_CLIP_SET: u8 = 10;
pub(crate) const ITEM_CLIP_POP: u8 = 11;
/// filter の層（M4 の単位 D2）：始めは中身の層を積む（`edges[0]` は [`Plan::filters`] の番号、矩形は中身の和の矩形）、終わりは
/// 中身の層を下ろしてプリミティブを求め、結果を下の層へ写す（矩形は出力の矩形。`edges[1]` は残した feImage の層の数）
pub(crate) const ITEM_FILTER_BEGIN: u8 = 12;
pub(crate) const ITEM_FILTER_END: u8 = 13;
/// 要素を指す feImage の層（M4 の単位 E1c。ADR-209 (1)）：始めは参照先の中身を描く層を積む（`edges[0]` は [`Plan::filters`]
/// の番号、`edges[1]` は filter の頭からのプリミティブの番号、矩形は層の和の矩形）、終わりは層を残したまま要る範囲を
/// filter の中身のものに戻す。層は filter の終わり（[`ITEM_FILTER_END`]）がプリミティブの区画へ写してから下ろす
pub(crate) const ITEM_IMAGE_BEGIN: u8 = 14;
pub(crate) const ITEM_IMAGE_END: u8 = 15;
pub(crate) use fx::{FB_WORK, FE_WORK, IMAGE_KEEP_WORK, filter_frame, pay_layout};

/// clip・mask の層の 1 画素のバイト数と、画素ごとの手間（`kind` は始めの項目。ADR-123）。
pub(crate) fn effect_layer(kind: u8) -> (u64, u64) {
    if kind == ITEM_MASK_BEGIN { (4, cost::MASK_PIXEL) } else { (1, cost::CLIP_PIXEL) }
}

/// 描く mask 1 つ（描く座標系の画素の中心を領域の座標系へ戻す変形と、領域。ADR-114 (7)・ADR-123）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanMask {
    pub(crate) inv: Transform,
    pub(crate) rect: Rect,
    pub(crate) alpha: u8,
    /// 戻す変形がある（なければ領域は空）
    pub(crate) ok: u8,
    pub(crate) pad: [u8; 6],
}

impl Plain for PlanMask {}

/// 群の開け閉めの知らせ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupEvent {
    Open,
    Close,
}

/// 群の不透明度の 8 ビット（四捨五入。単位 A）。
pub(crate) fn opacity8(o: f64) -> u8 {
    crate::paint::premultiply([0.0, 0.0, 0.0, o])[3]
}

/// 細い線の色の α（0〜1）：塗りの α の 8 ビットに、太さの α を 256 分の倍（床）にして掛け、8 ビット右へずらした値を
/// 255 で割ったもの（Chrome の細い線と同じ：太さ 0.5 → 127、0.3 → 75。ADR-183）。
pub(crate) fn hair_alpha(paint: f64, width: f64) -> f64 {
    let w = (width * 256.0).floor();
    let w = if w.is_nan() || w <= 0.0 {
        0
    } else if w >= 256.0 {
        256
    } else {
        w as u32
    };
    let a = u32::from(opacity8(paint)).saturating_mul(w) >> 8;
    f64::from(a) / 255.0
}

/// 層の入れ子の深さ `depth` の、開いた層の並び（1 つ `layer` バイト）の確保と、取る手間。
const fn group_scratch(depth: u64, layer: u64) -> (u64, u64) {
    if depth == 0 {
        return (0, 0);
    }
    (cost::ALLOC_STEP, depth.saturating_mul(layer))
}

/// 描く段の、層 1 つの面積に依らない手間（開いた層の並びに積む分。`render` の `OpenLayer` は [`LIVE_BYTES`] 以下）。
/// 全体の見積もり・範囲の見積もり・描く段が同じに払う。
pub(crate) const LAYER_ITEM_WORK: u64 = push_cost(LIVE_BYTES);

/// 根を層にするか（背景があり、根の要素の群の外に混ぜ方の群がある：根の svg は隔てた群で、背景は中の混ぜ方の地に
/// しない。根の要素の混ぜ方は背景を地にする。Chrome と同じ。ADR-114）。
fn root_layer(tree: &Tree) -> bool {
    tree.root_blend && crate::paint::premultiply(tree.background)[3] != 0
}

impl DrawItem {
    pub(crate) fn pixel_box(&self) -> PixelBox {
        PixelBox { x0: self.bbox[0], y0: self.bbox[1], x1: self.bbox[2], y1: self.bbox[3] }
    }

    pub(crate) fn fill_rule(&self) -> FillRule {
        if self.rule == 1 { FillRule::EvenOdd } else { FillRule::NonZero }
    }

    /// 項目の辺の数。辺を持つのは塗りと clip の節だけ：ほかの種類の `edges[1]` は番号か層の数なので 0（領域が空になった
    /// feImage の番号は `u32::MAX` で、辺の数とみると約 16 GiB の行の置き場を頼み、見積もりが通ったのに計画が断る）。
    pub(crate) fn edge_count(&self) -> u32 {
        if matches!(self.kind, ITEM_PAINT | ITEM_CLIP_PAINT) { self.edges[1] } else { 0 }
    }

    /// 細い線の項目か（ADR-183）。
    pub(crate) fn is_hair(&self) -> bool {
        self.kind == ITEM_PAINT && self.rule == RULE_HAIR
    }
}

/// 計画。何も借りない（`'static`・`Send + Sync`）。作ったときの上限を持つ。
#[derive(Debug)]
pub struct Plan {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) items: Frozen<DrawItem>,
    pub(crate) edges: Frozen<Edge>,
    /// 1 つの項目の辺の数の最大（描く段の、行にかかる辺の置き場の大きさ）
    pub(crate) max_item_edges: u64,
    pub(crate) limits: RenderLimits,
    /// 背景（乗算済み。透明なら塗らない。ADR-97 (4)）
    pub(crate) background: [u8; 4],
    /// mask（[`ITEM_MASK_BEGIN`] の `edges[0]` の番号。ADR-123）
    pub(crate) masks: Frozen<PlanMask>,
    /// グラデーションの塗りと stop（C3）
    pub(crate) shaders: Frozen<crate::paint::grad::Shader>,
    pub(crate) stops: Frozen<crate::paint::grad::PlanStop>,
    /// 描く木の項目の数（後ろは pattern のタイルの中身の項目。C4）
    pub(crate) main_items: u32,
    /// pattern のタイルと、計画が描いたタイルの窓の画素（乗算済みの RGBA8。C4）
    pub(crate) tiles: Frozen<tile::PlanTile>,
    pub(crate) tile_px: Frozen<u8>,
    /// タイルを描く順（内のタイルが先。描く段の口が計画の終わりに描く。C4）
    pub(crate) tile_order: Frozen<u32>,
    /// 画像の段と、その画素（乗算済みの RGBA8。段 0 は木の画像の写し。C7。ADR-172）
    pub(crate) levels: Frozen<image::PlanLevel>,
    pub(crate) level_px: Frozen<u8>,
    /// filter の使い・プリミティブ・入力の番号（[`ITEM_FILTER_BEGIN`] の `edges[0]`。M4 の単位 D2）と、1 つの filter の
    /// プリミティブの数の最大・filter の層の入れ子の深さの最大（描く段の置き場の大きさ）
    pub(crate) filters: Frozen<crate::filter::PlanFilter>,
    pub(crate) fprims: Frozen<crate::filter::PlanPrim>,
    pub(crate) finputs: Frozen<u32>,
    /// filter の色の段の表（M4 の単位 E1a）
    pub(crate) fcolors: Frozen<crate::filter::ColorOp>,
    /// プリミティブの f32 の表（[`crate::filter::PlanPrim::aux`] の位置から [`crate::filter::table_len`] 個。feConvolveMatrix は
    /// gain・bias・走査の順の核（M4 の単位 E2b）、照明は surfaceScale・定数・光の色・光源（E2d）、feTurbulence は写し・
    /// 周波数・格子の表（E2e））
    pub(crate) fkernels: Frozen<f32>,
    pub(crate) max_fprims: u64,
    pub(crate) filter_depth: u64,
}

/// 塗りの画素 1 つの色を求める手間（グラデーション・pattern・画像。描く段・範囲の見積もり・全体の見積もりが同じ式を払う）。
pub(crate) fn shader_cost(kind: u8, stops: u64, linear: bool) -> u64 {
    if kind == crate::tree::GRAD_IMAGE {
        image::PIXEL
    } else {
        cost::shader_pixel(kind == crate::tree::GRAD_PATTERN, stops, linear)
    }
}

/// 背景を塗る手間（`pixels` 画素。透明なら 0。描く段と範囲の見積もりの式）。
pub(crate) const fn background_work(background: [u8; 4], pixels: u64) -> u64 {
    if background[3] == 0 { 0 } else { pixels.saturating_mul(cost::PAINT_PIXEL) }
}

impl Plan {
    /// 計画が持ち続ける量。
    pub fn held_bytes(&self) -> u64 {
        self.items
            .bytes()
            .saturating_add(self.edges.bytes())
            .saturating_add(self.masks.bytes())
            .saturating_add(self.shaders.bytes())
            .saturating_add(self.stops.bytes())
            .saturating_add(self.tiles.bytes())
            .saturating_add(self.tile_px.bytes())
            .saturating_add(self.tile_order.bytes())
            .saturating_add(self.levels.bytes())
            .saturating_add(self.level_px.bytes())
            .saturating_add(self.filters.bytes())
            .saturating_add(self.fprims.bytes())
            .saturating_add(self.finputs.bytes())
            .saturating_add(self.fcolors.bytes())
            .saturating_add(self.fkernels.bytes())
    }

    /// 画素の大きさ。
    pub fn pixel_size(&self) -> PixelSize {
        PixelSize { width: self.width, height: self.height }
    }
}

/// 項目の辺 `all` のうち、画素の行の範囲 `b` にかかりうるもの（y0 の順に並んだ辺の、y0 ≥ 範囲の上 − 高さの最大 から y0 < 範囲の下 まで。2 分の探索を 2 度払う。[`crate::render::View::region_edges`]）。
/// 細い線の区間は 1/64 画素で、画素が区間の上下の 1 画素まで届くので、範囲を上下に 1 画素広げて選ぶ（ADR-183）。
pub(crate) fn region_edges_of<'e>(
    all: &'e [Edge],
    it: &DrawItem,
    b: &PixelBox,
    budget: &Budget<'_>,
) -> Result<&'e [Edge], Error> {
    let (one, pad) = if it.is_hair() { (crate::raster::hair::HAIR_ONE, 1) } else { (ONE, 0) };
    let top = b.y0.saturating_sub(pad).saturating_mul(one).saturating_sub(i64::from(it.max_dy));
    let bottom = b.y1.saturating_add(pad).saturating_mul(one);
    let start = lower_bound_try(budget, all, |e| Ok(i64::from(e.y0) < top))?;
    let end = lower_bound_try(budget, all, |e| Ok(i64::from(e.y0) < bottom))?;
    Ok(all.get(start..end.max(start)).unwrap_or(&[]))
}

/// 項目の範囲の描画の 2 分の探索の手間（[`Plan::region_edges`]。辺 `e` 本）。
pub(crate) fn region_search(e: u64) -> u64 {
    cost::search(e).saturating_mul(2)
}

/// 呼び手の誤り。
fn argument() -> Error {
    Error::Invalid(Invalid { reason: InvalidReason::Argument, position: None })
}

/// 節の数え（閉じた式の見積もりと、計画の置き場の大きさに使う）。
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    /// 平坦化の点（部分パスの始めの点を含む）・曲線（2 次・3 次・弧）の区間の数・部分パスの数・1 つの部分パスの点の最大
    points: u64,
    curves: u64,
    /// 曲線から出る平坦化の点の数と、曲線の中の曲がる角の和（滑らかな点の外側の円弧の上限）
    curve_points: u64,
    curve_turning: f64,
    /// 区間の数（移動と閉じを含む。計画が部分パスを集める歩きで区間ごとに払う分）
    segs: u64,
    subpaths: u64,
    max_sub: u64,
    /// 1 つの部分パスの、落としても破線の長さに数える短い線分の数の最大（[`Spots::skips`]）
    max_skips: u64,
    /// 描く座標系の制御多角形の長さ（線分・閉じ・曲線の制御多角形・弧は |Δθ| × 最大の半径）
    len_dev: f64,
    /// 要素の座標系（ユーザー単位）の制御多角形の長さ（pathLength の倍）
    len_user: f64,
    /// 線を作る座標系の制御多角形の長さと、曲がる角の和（部分パスごとに π を足す）
    len_stroke: f64,
    turning: f64,
    /// 見る箱（要る範囲を線の届く幅だけ広げたもの）にかかる区間の、線を作る座標系の長さ（線分は箱の中の分だけ）と、
    /// かかる区間の数（破線の部分の数の上限。ADR-30 (4)）
    len_stroke_in: f64,
    segs_in: u64,
    /// 行の帯（要る範囲の行を線の届く幅だけ広げた横の帯）にかかる区間の、描く座標系と線を作る座標系の長さと平坦化の点の
    /// 数（帯の外の辺は要る範囲の行に入らない。描く段の行とセルの数の上限）。塗りの暗黙の閉じの線分も足す
    len_dev_band: f64,
    len_stroke_band: f64,
    pts_band: u64,
    /// 行の帯の中の区間の、描く座標系の y の変化の和（線分は帯で切った部分の縦の差、2 次・3 次は制御多角形の縦の差の和、
    /// 弧は長さ）。辺の行と副走査線の交わりの上限（長さで抑えると横長の辺の多い文書で 15〜80 倍緩い。単位 2 の 9 回目の
    /// レビュー）
    dy_dev_band: f64,
    /// 見る箱にかかる弦の数（線分・閉じは 1、箱に収まる曲線は分ける数、またがる曲線は箱にかかる弦ごと。細い線の列の数の
    /// 上限。ADR-183）
    pts_in: u64,
    /// 細い線の弧を conic にする手間と conic を割る木の節の手間（計画が払う分。ADR-183・ADR-184）
    hair_work: u64,
    /// 細い線の、決まった箱で切ると丸めで形を失いうる巨大な曲線（[`hair_curve_huge`]）の弦の数。弦の長さを信じず、弦ごとに
    /// 節の箱の長い辺の列を回るとみなす（ADR-183）
    hair_huge: u64,
    /// 細い線の区間をタイルで切った辺の、1 本を超える分（弦と、長さ 0 の部分パスの横の区間ごとの
    /// [`crate::raster::hair::hair_tile_more`]。ADR-186 (1)）と、2 つ以上のタイルを選ぶ弦の見る箱の中の長さ（その弦の
    /// 主軸の列は 2 つのタイルで回りうる）
    hair_more: u64,
    hair_len_more: f64,
    /// 破線の細い線の、弦ごとに選びうるタイルの矩形の中の弦の長さの和と、弦とタイルの組の数（[`HairTally::cover`]）と、
    /// 1 つのタイルに収まる曲線の弦の数と、角でちょうど始まる部分の頭の切れ端が選ぶタイルの数（ADR-191）
    hair_cover: f64,
    hair_windows: u64,
    hair_cell_pts: u64,
    hair_stubs: u64,
    /// 細い線の計画が歩く弦（描く座標系の f32 の点）の長さの和の上限（線分は写した点の距離、曲線は制御多角形と弦ごとの
    /// f32 のずれ）。破線の部分の数を、f64 の長さでなくこれで数える（f32 の丸めは短い区間を何十倍にも延ばしうる。ADR-188 (2)）
    hair_len: f64,
    /// 描く座標系の区間の外接矩形（変形の項の大きさに比べた丸めの余白を足したもの。外接矩形 × 倍率は、項の打ち消し合う
    /// 変形で計画の点と数千画素ずれた。単位 2 の 9 回目のレビュー）。空なら x0 > x1
    ext_x0: f64,
    ext_y0: f64,
    ext_x1: f64,
    ext_y1: f64,
}

/// 変形の項の大きさに比べた丸めの余白の倍（写した座標の丸めは項の絶対値の和 × 2⁻⁵² ほど。計画は別の順の演算で写すので
/// 大きめに）。
const EXTENT_PREC: f64 = 1.0 / (1u64 << 44) as f64;

/// 細い線の弦がどれも 1 つのタイルしか選ばないとみなす、弦を囲む矩形を広げる幅（画素）：計画のタイルを選ぶ横切る軸の
/// 余白 2.1 と、端の延び 0.5 と、丸めの余白（ADR-186 (1)）。
const HAIR_CELL_SLACK: f64 = 3.0;
/// 細い線の pathLength の倍を、破線を区切る歩き（f32 の弦）の長さで決めるのは、それが f64 の長さのこの倍を超えるとき
/// （ADR-188 (3)）。見積もりは pathLength の破線の部分の数をこの倍で数える。
const HAIR_PATH_LENGTH_SLACK: f64 = 1.0 + 1.0 / 64.0;
/// 項目の区間の外接矩形（[`Counts`] の `ext_*`）を広げる幅：[`HAIR_CELL_SLACK`] と、曲線の弦の f32 のずれ
/// （[`hair_curve_slack`]。0.5 以下）。
const HAIR_ITEM_SLACK: f64 = HAIR_CELL_SLACK + 0.5;

/// 見る箱（描く座標系。計画の要る範囲を広げたもの）。破線の部分はこの箱にかかるものだけを作る（範囲に依らない）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct View {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl View {
    /// 要る範囲 `need` を `reach`（描く座標系の線の届く幅）と 2 画素の余白で広げた箱。
    fn new(need: PixelBox, reach: f64) -> View {
        let m = reach + 2.0;
        View { x0: need.x0 as f64 - m, y0: need.y0 as f64 - m, x1: need.x1 as f64 + m, y1: need.y1 as f64 + m }
    }

    /// 行の帯（横は限りなし）。
    fn band(need: PixelBox, reach: f64) -> View {
        let v = View::new(need, reach);
        View { x0: f64::NEG_INFINITY, x1: f64::INFINITY, ..v }
    }

    /// 矩形を含むか。
    fn contains(&self, r: &crate::geom::Rect) -> bool {
        r.x0 >= self.x0 && r.x1 <= self.x1 && r.y0 >= self.y0 && r.y1 <= self.y1
    }

    /// 矩形と交わるか（NaN は交わるとする：落とさない側）。
    fn meets(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
        !(x1 < self.x0 || x0 > self.x1 || y1 < self.y0 || y0 > self.y1)
    }

    /// 線分を箱で切った端（箱にかからなければ None）。外の端は箱の境の上の点にし、境に近い方の端から内挿して求める
    /// （計画の辺の切り方 `raster::push_segment` と同じ。巨大な線分の箱の中の部分を、t の丸めで失わない。ファズと単位 2 の
    /// 3 回目のレビュー）。
    fn clip(&self, a: Point, b: Point) -> Option<(Point, Point)> {
        let (p, q) = crate::raster::clip_y(a, b, self.y0, self.y1)?;
        crate::raster::clip_x(p, q, self.x0, self.x1)
    }

    /// 線分のうち箱の中の割合（0〜1。有限でなければ 1）。箱で切った部分の長さ ÷ 全体の長さ（長い方の軸の差で比べる）。
    fn inside_fraction(&self, a: Point, b: Point) -> f64 {
        if !a.finite() || !b.finite() {
            return 1.0;
        }
        if a == b {
            return if self.meets(a.x, a.y, a.x, a.y) { 1.0 } else { 0.0 };
        }
        let Some((p, q)) = self.clip(a, b) else { return 0.0 };
        let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
        if !(dx.is_finite() && dy.is_finite()) {
            return 1.0;
        }
        let f = if dx >= dy { (q.x - p.x).abs() / dx } else { (q.y - p.y).abs() / dy };
        if f.is_finite() { math::min(f, 1.0) } else { 1.0 }
    }
}

/// 線分（描く座標系の `p` → `r`）のうち、描く段の行とセルにかかる分（行の帯 `band` にかからなければ None）：描く座標系の
/// 長さと、帯の中の縦の差。見る箱 `view` の中の部分は長さで、帯の中で箱の横の外の部分は y の差だけで数える（描く段は範囲の
/// 左の外を 1 列にまとめ、右の外を落とすので、横の外の部分は行ごとに 1 セル。巨大な線分の、要る範囲の横の外の長さを
/// 数えない）。割合でなく絶対の量で返す（長い軸の差で測る割合は、x が 1e42 の線分の帯の中の部分を丸めで 0 にした。単位 1 の
/// 11 回目のレビュー）。有限でなければ全体の長さと縦の差。
fn raster_part(view: &View, band: &View, p: Point, r: Point) -> Option<(f64, f64)> {
    let l = math::hypot(r.x - p.x, r.y - p.y);
    if !(p.finite() && r.finite() && l.is_finite()) {
        return Some((l, (r.y - p.y).abs()));
    }
    let (a, b) = band.clip(p, r)?;
    let dy_band = (b.y - a.y).abs();
    let (lv, dy_view) = match view.clip(p, r) {
        Some((c, d)) => (math::hypot(d.x - c.x, d.y - c.y), (d.y - c.y).abs()),
        None => (0.0, 0.0),
    };
    let out = dy_band - dy_view;
    Some((lv + if out > 0.0 { out } else { 0.0 }, dy_band))
}

/// 曲線の区間の、描く座標系の y の変化の上限（制御多角形の y の差の和。曲線は制御多角形より y の変化が小さい）。弧と
/// ほかの区間は None。
fn curve_dy(seg: &PathSeg, t: &Transform) -> Option<f64> {
    let dy = |a: Point, b: Point| (t.apply(b).y - t.apply(a).y).abs();
    match *seg {
        PathSeg::Quad(a, b, e) => Some(dy(a, b) + dy(b, e)),
        PathSeg::Cubic(a, b, d, e) => Some(dy(a, b) + dy(b, d) + dy(d, e)),
        _ => None,
    }
}

/// 2 つの向きの間の角の大きさ（0〜π。どちらかが長さ 0 なら 0）。
fn turn_between(a: Point, b: Point) -> f64 {
    let cross = a.x * b.y - a.y * b.x;
    let dot = a.x * b.x + a.y * b.y;
    if (a.x == 0.0 && a.y == 0.0) || (b.x == 0.0 && b.y == 0.0) {
        return 0.0;
    }
    math::atan2(cross, dot).abs()
}

/// 制御多角形の曲がる角の和（線を作る座標系。部分パスごとに π と、部分パスの終わりから始めへの角も足す。弧は接線で）。
/// 見積もりの `count` と、計画が round の継ぎ目の点を抑える（[`round_join_extra`]）ときに、同じ区間を同じ順で足すので同じ値に
/// なる（丸めで乱れた折れ線でも、計画の継ぎ目の点が見積もりを超えない。単位 1 の 4 回目のレビュー）。
#[derive(Debug, Clone, Copy, Default)]
struct Turning {
    sum: f64,
    /// 曲線（2 次・3 次・弧）の中の曲がる角の和（区間のつなぎ目の角を含まない）と、曲線の区間の数
    curve: f64,
    curves: u64,
    first: Option<Point>,
    last: Option<Point>,
}

impl Turning {
    /// 部分パスを閉じる（終わりから始めへの角）。
    fn close(&mut self) {
        if let (Some(f), Some(l)) = (self.first, self.last) {
            self.sum += turn_between(l, f);
        }
        self.first = None;
        self.last = None;
    }

    /// 向き `d` の区間を足す（長さ 0 は飛ばす）。
    fn dir(&mut self, d: Point) {
        if d.x == 0.0 && d.y == 0.0 {
            return;
        }
        if let Some(l) = self.last {
            self.sum += turn_between(l, d);
        }
        if self.first.is_none() {
            self.first = Some(d);
        }
        self.last = Some(d);
    }

    /// 区間 1 つを足す（`s` は線を作る座標系への変形）。
    fn feed(&mut self, seg: &PathSeg, s: &Transform) {
        let v = |a: Point, b: Point| s.apply_vec(Point::new(b.x - a.x, b.y - a.y));
        match *seg {
            PathSeg::Move(_) => {
                self.close();
                self.sum += core::f64::consts::PI;
            }
            PathSeg::Close(a, b) => {
                let d = v(a, b);
                if let Some(l) = self.last {
                    self.sum += turn_between(l, d);
                }
                if d.x != 0.0 || d.y != 0.0 {
                    self.last = Some(d);
                }
                self.close();
            }
            PathSeg::Line(a, b) => self.dir(v(a, b)),
            PathSeg::Quad(a, b, e) => {
                self.curves = self.curves.saturating_add(1);
                self.dir(v(a, b));
                let start = self.sum;
                self.dir(v(b, e));
                self.curve += self.sum - start;
            }
            PathSeg::Cubic(a, b, d, e) => {
                self.curves = self.curves.saturating_add(1);
                self.dir(v(a, b));
                let start = self.sum;
                self.dir(v(b, d));
                self.dir(v(d, e));
                self.curve += self.sum - start;
            }
            PathSeg::ArcTo(_, arc) => {
                // 始めと終わりの接線
                let tangent = |th: f64| {
                    let [m0, m1, m2, m3] = arc.m;
                    let (sn, cs) = (math::sin(th), math::cos(th));
                    let sign = if arc.dtheta < 0.0 { -1.0 } else { 1.0 };
                    s.apply_vec(Point::new(sign * (-m0 * sn + m1 * cs), sign * (-m2 * sn + m3 * cs)))
                };
                // 弧の中の曲がる角：線を作る座標系の楕円の接線を、始め・真ん中・終わりで求めて隣どうしの角を足す（半分ずつは
                // 掃く角が π 未満なので、楕円の接線は単調に回り、これで正確。|Δθ| は円でない楕円で曲がる角より小さい。単位 1・2 の
                // レビュー）。接線が長さ 0（つぶれた楕円）なら π ⌈|Δθ| / π⌉
                let (t0, tm, t1) =
                    (tangent(arc.theta1), tangent(arc.theta1 + arc.dtheta / 2.0), tangent(arc.theta1 + arc.dtheta));
                let flat = |d: Point| !(d.x.is_finite() && d.y.is_finite()) || (d.x == 0.0 && d.y == 0.0);
                let inner = if flat(t0) || flat(tm) || flat(t1) {
                    core::f64::consts::PI * (arc.dtheta.abs() / core::f64::consts::PI).ceil()
                } else {
                    turn_between(t0, tm) + turn_between(tm, t1)
                };
                self.sum += inner;
                self.curve += inner;
                self.curves = self.curves.saturating_add(1);
                // 弧の中の曲がりは上で足したので、2 つの接線の間は数えない
                if let Some(l) = self.last {
                    self.sum += turn_between(l, t0);
                }
                if self.first.is_none() && (t0.x != 0.0 || t0.y != 0.0) {
                    self.first = Some(t0);
                }
                if t1.x != 0.0 || t1.y != 0.0 {
                    self.last = Some(t1);
                }
            }
        }
    }
}

/// round の継ぎ目の円弧で、頂点ごとの 1 つを超えて使ってよい点の数（`turning` は [`Turning`] の和。見積もりの式と同じ）。
fn round_join_extra(pen: &Pen, turning: f64) -> u64 {
    // 頂点ごとの数は ⌈max(kk θ, θ × 8/π)⌉ ≤ (kk ＋ 8/π) θ ＋ 1（[`Pen::round_pieces`] の下限）
    let kk = (pen.half * pen.scale / (8.0 * pen.tol)).sqrt();
    up((kk + pen.pieces_per_radian()) * turning)
}

/// 滑らかな点のつなぎ目の曲がる角の上限（`same_direction` の 1 − cos θ ≤ 2⁻¹² の θ ≈ 0.0221 を丸めて上へ）。
const SMOOTH_JOIN_TURN: f64 = 0.0222;

/// 継ぎ目の円弧に使う曲がる角：round の継ぎ目はすべての頂点、ほかは滑らかな点の外側だけ（曲線の中の角と、曲線の前後の
/// つなぎ目の角の上限。ADR-101）。
fn arc_turning(pen: &Pen, t: &Turning) -> f64 {
    if pen.join == Join::Round { t.sum } else { t.curve + (t.curves as f64) * 2.0 * SMOOTH_JOIN_TURN }
}

/// 節を数える。`t` は描く座標系への変形、`stroke_space` は線を作る座標系への変形（ユーザー単位なら単位の行列）。細い線
/// （`flat` が [`Flat::Hair`]）は区間を描く座標系の曲線にして数え（[`hair_seg_count`]）、`hair` はその端を延ばす長さと
/// タイルの格子と、破線の部分のタイルの数を弦ごとに数えるか（[`HairTally::cover`]）。
#[allow(clippy::too_many_arguments, reason = "数えの箱と平坦化の仕方を分けて渡す")]
fn count(
    path: PathRef<'_>,
    t: &Transform,
    stroke_space: &Transform,
    flat: Flat,
    hair: (f64, &HairGrid, bool),
    reach: f64,
    view: &View,
    band: &View,
    stroke: bool,
    budget: &Budget<'_>,
) -> Result<Counts, Error> {
    let (hair_ext, grid, dashed) = hair;
    let sp = HairSpace { view, grid, reach, dashed, stub_ext: if dashed { hair_ext } else { 0.0 } };
    let hair = flat == Flat::Hair;
    let mut ends = HairEnds::new(hair_ext);
    let mut c = Counts::default();
    let mut sub = 0u64;
    let mut turn = Turning::default();
    // 区間ごとの手間（種類ごと。曲がる角と線を作る座標系の長さは線のときだけ求める。単位 2 の 4 回目のレビュー）
    let seg_cost = |curve: bool| {
        cost::COUNT_SEGMENT.saturating_add(if stroke { cost::COUNT_STROKE } else { 0 }).saturating_add(if curve {
            cost::COUNT_CURVE
        } else {
            0
        })
    };
    let len = |a: Point, b: Point, m: &Transform| {
        let (p, r) = (m.apply(a), m.apply(b));
        math::hypot(r.x - p.x, r.y - p.y)
    };
    let close_sub = |c: &mut Counts, sub: &mut u64| {
        c.max_sub = c.max_sub.max(*sub);
        *sub = 0;
    };
    // 塗りの暗黙の閉じ（部分パスの終わりから始めへ）の帯の中の長さ
    let mut sub_start: Option<Point> = None;
    let mut sub_end: Option<Point> = None;
    let implicit_close = |c: &mut Counts, a: Option<Point>, b: Option<Point>| {
        if let (Some(a), Some(b)) = (a, b)
            && let Some((l, dy)) = raster_part(view, band, t.apply(a), t.apply(b))
        {
            c.len_dev_band += l;
            c.dy_dev_band += dy;
        }
    };
    // 描く座標系の外接矩形と、変形の項の大きさに比べた丸めの余白
    c.ext_x0 = f64::INFINITY;
    c.ext_y0 = f64::INFINITY;
    c.ext_x1 = f64::NEG_INFINITY;
    c.ext_y1 = f64::NEG_INFINITY;
    let extent = |c: &mut Counts, seg: &PathSeg| {
        let mut u = crate::geom::Rect::EMPTY;
        crate::geom::add_bounds(&mut u, seg);
        let mut d = crate::geom::Rect::EMPTY;
        crate::geom::add_bounds(&mut d, &crate::geom::transform_seg(seg, t));
        if u.is_empty() || d.is_empty() {
            return;
        }
        let ux = math::max(u.x0.abs(), u.x1.abs());
        let uy = math::max(u.y0.abs(), u.y1.abs());
        let mx = (t.a.abs() * ux + t.c.abs() * uy + t.e.abs() + d.x0.abs() + d.x1.abs()) * EXTENT_PREC;
        let my = (t.b.abs() * ux + t.d.abs() * uy + t.f.abs() + d.y0.abs() + d.y1.abs()) * EXTENT_PREC;
        c.ext_x0 = math::min(c.ext_x0, d.x0 - mx);
        c.ext_y0 = math::min(c.ext_y0, d.y0 - my);
        c.ext_x1 = math::max(c.ext_x1, d.x1 + mx);
        c.ext_y1 = math::max(c.ext_y1, d.y1 + my);
    };
    // 短い線分を落とす歩き（計画と同じ）と、部分パスの最後の残した区間・その始めの点（落とすと動く弦を数える）
    let mut spots = Spots::new(t, stroke_space, hair);
    let mut tail: Option<(PathSeg, Point)> = None;
    // 落とした線分の分だけ動いた弦（平坦化の点の座標系）を数える
    let moved_chord = |c: &mut Counts, a: Point, b: Point| -> Result<(), Error> {
        let moved = PathSeg::Line(a, b);
        if hair {
            hair_seg_count(c, &moved, &Transform::IDENTITY, (false, false, 0.0), &sp, budget)?;
        } else {
            in_view(c, &moved, 1, t, stroke_space, view, band, flat, reach, budget)?;
        }
        Ok(())
    };
    let mut it = path.segments();
    while let Some(seg) = it.next() {
        let curve = matches!(seg, PathSeg::Quad(..) | PathSeg::Cubic(..) | PathSeg::ArcTo(..));
        budget.spend(seg_cost(curve))?;
        c.segs = c.segs.saturating_add(1);
        extent(&mut c, &seg);
        if stroke {
            turn.feed(&seg, stroke_space);
        }
        sub_end = match seg {
            PathSeg::Move(_) => sub_end,
            PathSeg::Close(_, b) => Some(b),
            ref other => Some(crate::geom::flatten::end_point(other)),
        };
        let n = match seg {
            PathSeg::Move(p) => {
                if hair {
                    // 計画と同じく部分パスの端を先に決める
                    ends.begin(it.ahead(), t, budget)?;
                    // 長さ 0 の部分パスの横の区間（部分パスごとに 2 つまで。始めの点から 0.5 画素の内）のタイル（ADR-186 (1)）
                    let q = hair_map(t, p);
                    let m = crate::raster::hair::hair_tile_more(q, q, grid, budget)?;
                    if m > 0 {
                        c.hair_more = c.hair_more.saturating_add(m.saturating_mul(2));
                        c.hair_len_more += 4.0;
                    }
                }
                implicit_close(&mut c, sub_end, sub_start);
                tail = None;
                spots.begin(p);
                sub_start = Some(p);
                sub_end = Some(p);
                close_sub(&mut c, &mut sub);
                c.subpaths = c.subpaths.saturating_add(1);
                sub = 1;
                c.points = c.points.saturating_add(1);
                continue;
            }
            PathSeg::Close(a, b) => {
                c.len_dev += len(a, b, t);
                c.len_user += len(a, b, &Transform::IDENTITY);
                c.len_stroke += len(a, b, stroke_space);
                if hair {
                    // 閉じの区間は延ばさない形で数える（端を延ばす長さ 0 の閉じた部分パスで延びる分は、部分パスごとの端の
                    // 延びの 1 画素の内。見る箱の余白は延びる分より広い）
                    hair_seg_count(&mut c, &seg, t, (false, false, 0.0), &sp, budget)?;
                } else {
                    in_view(&mut c, &seg, 1, t, stroke_space, view, band, flat, reach, budget)?;
                }
                // 計画（[`subpaths`]）が短い線分を落とすと、終わりの弦は始めの点へ、閉じの弦は残した点からに動く（見る箱の
                // 外から中へ・水平から斜めへ変わりうる）ので、動いた弦も数える（残した点が始めの点とまったく同じなら動かない）
                if stroke {
                    if spots.closes(b) && spots.walks(a, b) {
                        c.max_skips = c.max_skips.max(spots.skips);
                    }
                    let moved = match tail {
                        Some((e, start)) if spots.kept != b && spots.closes(b) => {
                            Some(chord_ends(&e, start, t, flat, reach, budget)?.last_start)
                        }
                        _ if spots.from(a) != a => Some(if hair { hair_map(t, spots.from(a)) } else { spots.from(a) }),
                        _ => None,
                    };
                    if let Some(from) = moved {
                        let to = if hair { hair_map(t, b) } else { b };
                        moved_chord(&mut c, from, to)?;
                    }
                }
                // 続く閉じ（`zzz…`）で、同じ弦を数え直さない
                tail = None;
                spots.begin(b);
                close_sub(&mut c, &mut sub);
                continue;
            }
            _ if hair => {
                let (st, en) = ends.next();
                let n = hair_seg_count(&mut c, &seg, t, (st, en, ends.ext()), &sp, budget)?;
                if curve {
                    c.curves = c.curves.saturating_add(1);
                    c.curve_points = c.curve_points.saturating_add(n);
                }
                n
            }
            PathSeg::Line(..) => 1,
            _ => {
                c.curves = c.curves.saturating_add(1);
                let n = match flat {
                    Flat::Tol(tol) => pieces(&seg, t, tol, reach),
                    Flat::Hair => 1,
                };
                c.curve_points = c.curve_points.saturating_add(n);
                n
            }
        };
        if stroke && crate::geom::seg_tangents(&seg).is_some() {
            let (a, from) = (crate::geom::flatten::start_point(&seg), spots.kept);
            let (step, kept) = spots.step(seg);
            c.max_skips = c.max_skips.max(spots.skips);
            if !matches!(step, Spot::Drop { .. }) {
                tail = Some((kept, from));
                // 前の短い線分を落とすと、この区間の始めの弦が動く
                if spots.wide && from != a {
                    let ends = chord_ends(&kept, from, t, flat, reach, budget)?;
                    moved_chord(&mut c, ends.start, ends.first_end)?;
                }
            }
        }
        c.points = c.points.saturating_add(n);
        sub = sub.saturating_add(n);
        // 見る箱にかかる長さ（線分は箱の中の割合、曲線は厳密な外接矩形が箱にかかれば全体。細い線は上で数えた）
        if !hair {
            in_view(&mut c, &seg, n, t, stroke_space, view, band, flat, reach, budget)?;
        }
        // 制御多角形の長さ（要素の座標系と線を作る座標系の長さは線のときだけ：pathLength の倍と破線の数に使う）
        let s = stroke_space;
        let id = Transform::IDENTITY;
        match seg {
            PathSeg::Line(a, b) => {
                c.len_dev += len(a, b, t);
                if stroke {
                    c.len_user += len(a, b, &id);
                    c.len_stroke += len(a, b, s);
                }
            }
            PathSeg::Quad(a, b, e) => {
                c.len_dev += len(a, b, t) + len(b, e, t);
                if stroke {
                    c.len_user += len(a, b, &id) + len(b, e, &id);
                    c.len_stroke += len(a, b, s) + len(b, e, s);
                }
            }
            PathSeg::Cubic(a, b, d, e) => {
                c.len_dev += len(a, b, t) + len(b, d, t) + len(d, e, t);
                if stroke {
                    c.len_user += len(a, b, &id) + len(b, d, &id) + len(d, e, &id);
                    c.len_stroke += len(a, b, s) + len(b, d, s) + len(d, e, s);
                }
            }
            PathSeg::ArcTo(_, arc) => {
                c.len_dev += arc.dtheta.abs() * arc.transformed(t).max_radius();
                if stroke {
                    c.len_user += arc.dtheta.abs() * arc.max_radius();
                    c.len_stroke += arc.dtheta.abs() * arc.transformed(s).max_radius();
                }
            }
            _ => {}
        }
    }
    c.turning = turn.sum;
    c.curve_turning = turn.curve;
    c.max_sub = c.max_sub.max(sub);
    implicit_close(&mut c, sub_end, sub_start);
    Ok(c)
}

/// 区間が見る箱と行の帯にかかる分を数えに足す（`n` は区間の平坦化の点の数）。線分は箱の中の割合で、曲線は厳密な外接矩形が
/// 箱の中に収まれば全体、外なら 0、またがれば平坦化した弦ごとに箱の中の割合で数える（計画は同じ弦で外形を作る。巨大な
/// 曲線の、要る範囲の外の長さを数えない。単位 2 のレビュー）。
#[allow(clippy::too_many_arguments, reason = "数えの箱を分けて渡す")]
fn in_view(
    c: &mut Counts,
    seg: &PathSeg,
    n: u64,
    t: &Transform,
    s: &Transform,
    view: &View,
    band: &View,
    flat: Flat,
    reach: f64,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let len_in = |a: Point, b: Point, m: &Transform| {
        let (p, r) = (m.apply(a), m.apply(b));
        math::hypot(r.x - p.x, r.y - p.y)
    };
    // 線分（か弦）1 本の分（`t`・`s` は点を描く座標系・線を作る座標系へ写す変形）
    let chord_in = |c: &mut Counts, a: Point, b: Point, pts: u64, t: &Transform, s: &Transform| {
        let (p, r) = (t.apply(a), t.apply(b));
        let f = view.inside_fraction(p, r);
        if f > 0.0 {
            c.len_stroke_in += f * len_in(a, b, s);
            c.segs_in = c.segs_in.saturating_add(1);
            c.pts_in = c.pts_in.saturating_add(pts);
        }
        let seen = f > 0.0;
        // 帯の中で見る箱の横の外の部分は y の差だけ（描く段の行とセル。[`raster_part`]）。線を作る座標系の長さは同じ倍で。
        // 描く座標系でちょうど水平な弦は、塗りの辺も線の縁の辺も計画が落とすので長さを数えない（横縞で描く見積もりが 40 倍
        // 緩かった。単位 2 の 9 回目のレビュー）
        if let Some((l, dy)) = raster_part(view, band, p, r) {
            if p.y != r.y {
                let ld = math::hypot(r.x - p.x, r.y - p.y);
                let ls = len_in(a, b, s);
                let k = if ld > 0.0 && (ls / ld).is_finite() { ls / ld } else { 1.0 };
                c.len_dev_band += l;
                c.len_stroke_band += if ld > 0.0 && l.is_finite() { l * k } else { ls };
            }
            c.dy_dev_band += dy;
            c.pts_band = c.pts_band.saturating_add(pts);
        }
        seen
    };
    let chord = |c: &mut Counts, a: Point, b: Point, pts: u64| chord_in(c, a, b, pts, t, s);
    match *seg {
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => {
            chord(c, a, b, n);
        }
        PathSeg::Move(_) => {}
        _ => {
            let mut r = crate::geom::Rect::EMPTY;
            crate::geom::add_bounds(&mut r, &crate::geom::transform_seg(seg, t));
            let lens = |m: &Transform| match *seg {
                PathSeg::Quad(a, b, e) => len_in(a, b, m) + len_in(b, e, m),
                PathSeg::Cubic(a, b, d, e) => len_in(a, b, m) + len_in(b, d, m) + len_in(d, e, m),
                PathSeg::ArcTo(_, arc) => arc.dtheta.abs() * arc.transformed(m).max_radius(),
                _ => 0.0,
            };
            let (mv, mb) = (view.meets(r.x0, r.y0, r.x1, r.y1), band.meets(r.x0, r.y0, r.x1, r.y1));
            let (cv, cb) = (view.contains(&r), band.contains(&r));
            if (mv && !cv) || (mb && !cb) {
                // またがる：平坦化した弦ごと（計画と同じ点）
                let mut prev = match *seg {
                    PathSeg::Quad(a, ..) | PathSeg::Cubic(a, ..) | PathSeg::ArcTo(a, _) => a,
                    _ => return Ok(()),
                };
                flatten_seg_with(seg, t, flat, reach, budget, &mut |p| {
                    chord_in(c, prev, p, 1, t, s);
                    prev = p;
                    Ok(())
                })?;
                return Ok(());
            }
            if mv {
                c.len_stroke_in += lens(s);
                c.segs_in = c.segs_in.saturating_add(1);
                c.pts_in = c.pts_in.saturating_add(n);
            }
            if mb {
                // 見る箱の外の曲線は、描く段の行とセルに y の変化だけかかる（2 次・3 次は制御多角形の y の差の和で抑え、
                // 線を作る座標系の長さも同じ割合にする。[`raster_fraction`]）
                let (ld, ls) = (lens(t), lens(s));
                let dy = curve_dy(seg, t);
                let k = match dy {
                    Some(dy) if !mv && ld > 0.0 && (dy / ld).is_finite() => math::min(dy / ld, 1.0),
                    _ => 1.0,
                };
                c.len_dev_band += k * ld;
                c.len_stroke_band += k * ls;
                c.dy_dev_band += dy.map_or(ld, |dy| math::min(dy, ld));
                c.pts_band = c.pts_band.saturating_add(n);
            }
        }
    }
    Ok(())
}

/// 細い線の数えの箱（見る箱・タイルの格子・平坦化の届く幅）。
struct HairSpace<'a> {
    view: &'a View,
    grid: &'a HairGrid,
    reach: f64,
    /// 破線の部分のタイルの数を弦ごとに数えるか（[`HairTally::cover`]）と、角でちょうど始まる部分の頭の切れ端の長さ
    /// （端が butt なら 0。[`HairTally::stubs`]）
    dashed: bool,
    stub_ext: f64,
}

/// 細い線の曲線の数え（分ける数・conic の木の節・見る箱にかかる弦の長さと数・巨大な曲線の弦・タイルで切った辺の 1 本を
/// 超える分）。
#[derive(Debug, Clone, Copy, Default)]
struct HairTally {
    n: u64,
    nodes: u64,
    len_in: f64,
    segs_in: u64,
    pts_in: u64,
    huge: u64,
    more: u64,
    len_more: f64,
    /// 弦（見る箱の外も）の長さの和の上限（[`Counts::hair_len`]）
    len_all: f64,
    /// 破線の部分のタイルの数を抑える量（ADR-191）：弦ごとの、選びうるタイルの矩形の中の弦の長さの和
    /// （[`crate::raster::hair::hair_tile_cover`]。1 つのタイルに収まる曲線は全体の長さ）と、弦（収まる曲線は曲線）と
    /// タイルの組の数と、収まる曲線の弦の数
    cover: f64,
    windows: u64,
    cell_pts: u64,
    /// 角でちょうど始まる部分の頭の切れ端（弦の始めの点から横へ端の延びの長さ。角ごとに 1 つまで。ADR-185）が選ぶタイルの
    /// 数の上限（弦ごとに、切れ端が 1 つのタイルに収まれば 1、ほかは 4。ADR-191）
    stubs: u64,
}

impl HairTally {
    /// 弦 1 本（描く座標系）の見る箱の中の分と、タイルで切った辺の 1 本を超える分（見る箱の外の弦も数える）。
    fn chord(&mut self, sp: &HairSpace<'_>, a: Point, b: Point, budget: &Budget<'_>) -> Result<(), Error> {
        let f = sp.view.inside_fraction(a, b);
        let len = f * math::hypot(b.x - a.x, b.y - a.y);
        if f > 0.0 {
            self.len_in += len;
            self.segs_in = self.segs_in.saturating_add(1);
            self.pts_in = self.pts_in.saturating_add(1);
        }
        self.tiles(sp, a, b, len, budget)
    }

    /// 弦 1 本（見る箱の中の長さ `len`）のタイルで切った辺の 1 本を超える分と、2 つ以上のタイルを選ぶ弦の長さ。
    fn tiles(&mut self, sp: &HairSpace<'_>, a: Point, b: Point, len: f64, budget: &Budget<'_>) -> Result<(), Error> {
        let m = crate::raster::hair::hair_tile_more(a, b, sp.grid, budget)?;
        if m > 0 {
            self.more = self.more.saturating_add(m);
            self.len_more += len;
        }
        if sp.dashed {
            let (l, k) = crate::raster::hair::hair_tile_cover(a, b, sp.grid, budget)?;
            self.cover += l;
            self.windows = self.windows.saturating_add(k);
            if sp.stub_ext > 0.0 {
                let one = sp.grid.one_cell([a.x, a.y, a.x + sp.stub_ext, a.y], HAIR_CELL_SLACK);
                self.stubs = self.stubs.saturating_add(if one { 1 } else { 4 });
            }
        }
        Ok(())
    }

    /// 項目ごとの大きい方（計画はどちらか一方の形で描く）。
    fn max(self, o: HairTally) -> HairTally {
        HairTally {
            n: self.n.max(o.n),
            nodes: self.nodes.max(o.nodes),
            len_in: math::max(self.len_in, o.len_in),
            segs_in: self.segs_in.max(o.segs_in),
            pts_in: self.pts_in.max(o.pts_in),
            huge: self.huge.max(o.huge),
            more: self.more.max(o.more),
            len_more: math::max(self.len_more, o.len_more),
            len_all: math::max(self.len_all, o.len_all),
            cover: math::max(self.cover, o.cover),
            windows: self.windows.max(o.windows),
            cell_pts: self.cell_pts.max(o.cell_pts),
            stubs: self.stubs.max(o.stubs),
        }
    }
}

/// 細い線の区間の数え（ADR-183・ADR-184）：区間を描く座標系の曲線にして（[`hair_curves`]）、分ける数と見る箱にかかる弦を
/// 数え、弦の数を返す。`caps` は始めと終わりの端を延ばすかと延ばす長さ（[`HairEnds`]）。端を延ばす区間は、延ばした形と
/// 延ばさない形（破線の線は部分パスの端を延ばさない）の項目ごとの大きい方で数える。見る箱に収まる曲線の長さは制御多角形
/// （conic を割った 2 次曲線の制御多角形の和は conic の制御多角形以下）と、弦ごとの f32 のずれの上限
/// （[`hair_curve_slack`]）。またがる曲線は計画と同じ弦ごと。線分は描く座標系の丸めた点で計画と同じ。conic の制御点は
/// 外接矩形にも足す（割った 2 次曲線の点は制御点の凸包の内で、巨大な弧では弧の外接矩形を超えうる）。
fn hair_seg_count(
    c: &mut Counts,
    seg: &PathSeg,
    t: &Transform,
    caps: (bool, bool, f64),
    sp: &HairSpace<'_>,
    budget: &Budget<'_>,
) -> Result<u64, Error> {
    let cs = hair_curves(seg, t, budget)?;
    if matches!(seg, PathSeg::ArcTo(..)) {
        // 計画が弧を conic にする手間と、部分パスの先読みが長さ 0 かを見る手間（弧の部分ごと）
        let parts = cs.as_slice().len() as u64;
        c.hair_work = c.hair_work.saturating_add(parts.saturating_mul(HAIR_ARC_PART_WORK).saturating_mul(2));
    }
    if matches!(seg, PathSeg::Cubic(..)) {
        // 計画が 3 次曲線を素直か見て分ける手間（ADR-185）
        c.hair_work = c.hair_work.saturating_add(HAIR_CUBIC_SPLIT_WORK);
    }
    let (st, en, ext) = caps;
    let mut tally = hair_tally(c, &cs, sp, budget)?;
    if st || en {
        let mut capped = cs;
        capped.cap(ext, st, en);
        tally = tally.max(hair_tally(c, &capped, sp, budget)?);
    }
    c.hair_work = c.hair_work.saturating_add(tally.nodes.saturating_mul(HAIR_CONIC_NODE));
    c.len_stroke_in += tally.len_in;
    c.segs_in = c.segs_in.saturating_add(tally.segs_in);
    c.pts_in = c.pts_in.saturating_add(tally.pts_in);
    c.hair_huge = c.hair_huge.saturating_add(tally.huge);
    c.hair_more = c.hair_more.saturating_add(tally.more);
    c.hair_len_more += tally.len_more;
    c.hair_len += tally.len_all;
    c.hair_cover += tally.cover;
    c.hair_windows = c.hair_windows.saturating_add(tally.windows);
    c.hair_cell_pts = c.hair_cell_pts.saturating_add(tally.cell_pts);
    c.hair_stubs = c.hair_stubs.saturating_add(tally.stubs);
    Ok(tally.n)
}

/// 区間の曲線の並びの数え（[`hair_seg_count`]）。
fn hair_tally(c: &mut Counts, cs: &HairCurves, sp: &HairSpace<'_>, budget: &Budget<'_>) -> Result<HairTally, Error> {
    let (view, reach) = (sp.view, sp.reach);
    let mut tally = HairTally::default();
    for whole in cs.as_slice() {
        for cv in hair_split(whole, reach, budget)?.as_slice() {
            let (n, nodes) = hair_piece_count(cv, reach, budget)?;
            tally.n = tally.n.saturating_add(n);
            tally.nodes = tally.nodes.saturating_add(nodes);
            if hair_curve_huge(cv) {
                tally.huge = tally.huge.saturating_add(n);
            }
            let pts = cv.pts();
            if let HairCurve::Line([a, b]) = *cv {
                tally.len_all += math::hypot(b.x - a.x, b.y - a.y);
                tally.chord(sp, a, b, budget)?;
                continue;
            }
            // 弦の長さの和は制御多角形と弦ごとの f32 のずれまで（見る箱にかからない曲線も。破線の部分の数）
            let mut poly = 0.0;
            for w in pts.iter().zip(pts.iter().skip(1)) {
                poly += math::hypot(w.1.x - w.0.x, w.1.y - w.0.y);
            }
            let slack = hair_curve_slack(cv);
            tally.len_all += poly + n as f64 * slack;
            let mut r = Rect::EMPTY;
            for &p in pts {
                r.add(p);
            }
            if let HairCurve::Conic(..) = cv
                && !r.is_empty()
            {
                let m = (math::max(math::max(r.x0.abs(), r.x1.abs()), math::max(r.y0.abs(), r.y1.abs())) + 1.0)
                    * EXTENT_PREC;
                c.ext_x0 = math::min(c.ext_x0, r.x0 - m);
                c.ext_y0 = math::min(c.ext_y0, r.y0 - m);
                c.ext_x1 = math::max(c.ext_x1, r.x1 + m);
                c.ext_y1 = math::max(c.ext_y1, r.y1 + m);
            }
            let meets = view.meets(r.x0, r.y0, r.x1, r.y1);
            if meets && !view.contains(&r) {
                let mut prev = cv.start_pt();
                hair_piece_flatten(cv, reach, budget, &mut |p| {
                    tally.chord(sp, prev, p, budget)?;
                    prev = p;
                    Ok(())
                })?;
            } else if meets {
                // 制御点の外接矩形（弦は制御点の凸包から f32 のずれまで。端の延びは 0.5 画素まで）が 1 つのタイルに収まらなければ、
                // 計画と同じ弦ごとにタイルを数える（ADR-186 (1)）
                if !sp.grid.one_cell([r.x0, r.y0, r.x1, r.y1], slack + HAIR_CELL_SLACK) {
                    let mut prev = cv.start_pt();
                    hair_piece_flatten(cv, reach, budget, &mut |p| {
                        tally.tiles(sp, prev, p, math::hypot(p.x - prev.x, p.y - prev.y) + slack, budget)?;
                        prev = p;
                        Ok(())
                    })?;
                } else if sp.dashed {
                    // 弦の区間はどれも 1 つのタイルだけを選ぶ：曲線の歩きの長さの上限を 1 つの組にし、部分が曲線の中の角を
                    // またぐ分を弦の数で足す（ADR-191）
                    tally.cover += poly + n as f64 * slack;
                    tally.windows = tally.windows.saturating_add(1);
                    tally.cell_pts = tally.cell_pts.saturating_add(n);
                    if sp.stub_ext > 0.0 {
                        tally.stubs = tally.stubs.saturating_add(n);
                    }
                }
                tally.len_in += poly + n as f64 * slack;
                tally.segs_in = tally.segs_in.saturating_add(1);
                tally.pts_in = tally.pts_in.saturating_add(n);
            }
        }
    }
    Ok(tally)
}

/// 節の見積もりの上限。
#[derive(Debug, Clone, Copy, Default)]
struct Bounds {
    /// 計画の手間・辺の数・項目の数・置き場の点の最大
    plan_work: u64,
    edges: u64,
    items: u64,
    scratch_points: u64,
    /// 破線の線の、落とした短い線分の置き場（[`crate::geom::stroke::Skip`]）の数の最大
    max_skips: u64,
    /// 描く手間（全体を 1 度）
    render_work: u64,
    /// 項目ごとの辺の数の最大
    max_item_edges: u64,
    /// 計画が要る一時の置き場（[`BUF_STROKE`] など）
    buffers: u8,
    /// 範囲の見積もり自身の手間のうち、項目ごとの分（決まった分と自分の辺の 2 分の探索）
    region_self: u64,
    /// 節の項目の画素の外接矩形の上限（要る範囲の中。描かない節は空。層の矩形の上限）
    bbox: PixelBox,
    /// 線が細い線の項目か（ADR-183）と、その画素を置く回数の上限（据えた clip の被覆とグラデーションの色は、矩形の画素で
    /// なく置く回ごとに求める。区間の重なりは同じ画素に 2 度置く）
    hair: bool,
    hair_puts: u64,
}

/// 計画の一時の置き場の印：線（まとめた点）・描く座標系で作る線（写した点）・破線（部分と最初の部分）。
const BUF_STROKE: u8 = 1;
const BUF_DEVICE: u8 = 2;
const BUF_DASH: u8 = 4;

/// 置き場の印から、点の置き場の数（部分パスの点は いつも 1 つ）。
fn buffer_count(buffers: u8) -> u64 {
    1u64.saturating_add(u64::from(buffers & BUF_STROKE != 0))
        .saturating_add(u64::from(buffers & BUF_DEVICE != 0))
        .saturating_add(2u64.saturating_mul(u64::from(buffers & BUF_DASH != 0)))
}

/// 浮動小数の上限を整数に（有限でなければ u64::MAX）。
fn up(x: f64) -> u64 {
    if x.is_nan() || x >= 1.8e19 {
        return u64::MAX;
    }
    if x <= 0.0 { 0 } else { x.ceil() as u64 }
}

/// 節の線を作る形（計画と見積もりが同じ口で決める）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct StrokeMode {
    /// 線を描く座標系で作る（non-scaling の外形と、細い線の区間）。偽ならユーザー単位で外形を作って変形で写す
    pub(crate) device: bool,
    /// 外形を作る座標系の太さの半分
    pub(crate) half: f64,
    /// 線の色の α に掛ける割合（細い線は描く座標系の太さで、[`hair_alpha`] の 8 ビットの式で掛ける。ほかは 1。ADR-183）
    pub(crate) alpha: f64,
    /// 破線の長さ 1 の、外形を作る座標系の長さ（pathLength の倍は別に掛ける。`dash_metric` があれば要素の座標系の長さで
    /// 測るので 1）
    pub(crate) dash_unit: f64,
    /// 描く座標系で作る細い線の破線を、要素の座標系の長さで区切る写し（変形の線形の部分の逆。Skia は破線を要素の座標系で
    /// 区切ってから写すので、縦横の倍率の違う変形でも Chrome・resvg と同じ。ADR-97 (2) を改める。単位 1 の 11 回目・単位 2 の
    /// 9 回目のレビュー）
    pub(crate) dash_metric: Option<[f64; 4]>,
    /// 外形を作る座標系から描く座標系への最大の倍率
    pub(crate) sigma: f64,
    /// 要素の座標系 → 外形を作る座標系（ユーザー単位で作る線は単位、描く座標系で作る線は描く変形。局所の面の中の
    /// non-scaling の太い線は描く先（キャンバス）への変形。M4 の単位 D2b）
    pub(crate) space: Transform,
    /// 外形を作る座標系 → 描く座標系（ユーザー単位で作る線は描く変形、描く座標系で作る線は単位、局所の面の中の
    /// non-scaling の太い線は描く先 → 局所）
    pub(crate) back: Transform,
    /// 細い線：外形を作らず、区間ごとに Skia と同じ塗り方で 1 画素の線を太さの α で描く（継ぎ目を作らないので、角の外側が
    /// 欠け、鋭い角に miter の先が出ない。端は部分パスの最初と最後の区間を延ばす。Chrome・resvg と同じ。Chrome が枠の描き方で
    /// 描く rect は除く。ADR-103・ADR-183・ADR-184）
    pub(crate) hair: bool,
}

/// 節の線の形を決める（`t` は描く座標系への変形）。描く座標系の太さが 1 画素以下の反エイリアスの線は細い線：外形を作らず、
/// 区間ごとに Skia と同じ塗り方で太さの α で描く（Chrome・resvg の細い線と同じ。ADR-183。太さの測り方は ADR-106 (1)(a)）。
/// 細い線の破線は要素の座標系の長さで区切る（ADR-107 (2)）。
pub(crate) fn stroke_mode(n: &PathNode, t: &Transform, f: &DrawFrame) -> StrokeMode {
    let scale = f.scale;
    let id = Transform::IDENTITY;
    let w = n.stroke_width;
    let aa = n.flags & CRISP == 0;
    // Chrome が Skia の枠の描き方で描く rect（角の丸みなし・miter で miterlimit ≥ √2・破線なし・non-scaling でない・軸に
    // そった変形）は、細い線でも本当の太さで描き、角を四角くする（書いた miter の継ぎ目。ADR-103・ADR-104）
    let frame = n.shape == crate::tree::SHAPE_RECT
        && n.join == crate::tree::JOIN_MITER
        && n.miter_limit >= core::f64::consts::SQRT_2
        && n.dashes[1] == 0
        && n.flags & NON_SCALING == 0
        && axis_aligned(t);
    if frame {
        return StrokeMode {
            device: false,
            half: w / 2.0,
            alpha: 1.0,
            dash_unit: 1.0,
            dash_metric: None,
            sigma: t.max_scale(),
            hair: false,
            space: id,
            back: *t,
        };
    }
    let hair = true;
    // 変形した太さの長さは Skia と同じく max(|x|, |y|) ＋ min(|x|, |y|) / 2 で測る（細い線にするかの判定と α の両方。
    // 回した細い線が 10〜14% 薄かった。ユーザーの判断。ADR-106）
    let skia_len = |x: f64, y: f64| {
        let (ax, ay) = (x.abs(), y.abs());
        math::max(ax, ay) + math::min(ax, ay) / 2.0
    };
    if n.flags & NON_SCALING != 0 {
        let wd = w * scale;
        // 局所の面の中は描く先（キャンバス）の太さを描く先 → 局所の写し `back` で写して測る（細い線の判定と α。ADR-106 の
        // 測り方。キャンバスでは両方 wd。Chrome と同じ：回した面の中の 0.6 の線の α が 0.66。D2b1 の 3 回目のレビュー）
        let dev = f.post.then(t);
        let local = f.local && dev.finite() && f.back.finite();
        let b = &f.back;
        let (l0, l1) = if local { (skia_len(b.a * wd, b.b * wd), skia_len(b.c * wd, b.d * wd)) } else { (wd, wd) };
        if aa && l0 <= 1.0 && l1 <= 1.0 {
            // 細い線は局所の画素で描く（破線は局所の画素の長さで区切る：斜め・一様でない拡大の面の中の破線の長さは向きで
            // 変わる。既知の近似）
            return StrokeMode {
                device: true,
                half: 0.5,
                alpha: (l0 + l1) / 2.0,
                dash_unit: scale,
                dash_metric: None,
                sigma: 1.0,
                hair,
                space: *t,
                back: id,
            };
        }
        // 局所の面の中は描く先（キャンバス）で外形を作って局所へ戻す（太さが描く先で一様。Chrome と同じ。D2b1 の 2 回目の
        // レビュー）
        let (space, back, sigma) = if local { (dev, f.back, f.back.max_scale()) } else { (*t, id, 1.0) };
        return StrokeMode {
            device: true,
            half: wd / 2.0,
            alpha: 1.0,
            dash_unit: scale,
            dash_metric: None,
            sigma,
            hair: false,
            space,
            back,
        };
    }
    let len0 = skia_len(t.a * w, t.b * w);
    let len1 = skia_len(t.c * w, t.d * w);
    if aa && len0 <= 1.0 && len1 <= 1.0 {
        // 破線は要素の座標系の長さで区切る（変形の線形の部分の逆で測る。逆にできなければ面積の倍の平方根：0 なら実線）
        let det = t.det();
        let inv = [t.d / det, -t.c / det, -t.b / det, t.a / det];
        let metric = (det != 0.0 && inv.iter().all(|v| v.is_finite())).then_some(inv);
        let dash_unit = if metric.is_some() { 1.0 } else { det.abs().sqrt() };
        return StrokeMode {
            device: true,
            half: 0.5,
            alpha: (len0 + len1) / 2.0,
            dash_unit,
            dash_metric: metric,
            sigma: 1.0,
            hair,
            space: *t,
            back: id,
        };
    }
    StrokeMode {
        device: false,
        half: w / 2.0,
        alpha: 1.0,
        dash_unit: 1.0,
        dash_metric: None,
        sigma: t.max_scale(),
        hair: false,
        space: id,
        back: *t,
    }
}

/// 変形が矩形を軸にそった矩形に写すか（Skia の rectStaysRect。Chromium は 90° の倍数の回転を正確な 0・±1 にするので、
/// 大きさに対して 1e-12 の内の成分は 0 とみなす）。
fn axis_aligned(t: &Transform) -> bool {
    let tiny = 1e-12 * math::max(math::max(t.a.abs(), t.b.abs()), math::max(t.c.abs(), t.d.abs()));
    (t.b.abs() <= tiny && t.c.abs() <= tiny) || (t.a.abs() <= tiny && t.d.abs() <= tiny)
}

/// 節の線のペン（太さの半分は線を作る座標系。`mode` は [`stroke_mode`]）。
fn pen_of(n: &PathNode, t: &Transform, mode: &StrokeMode, q: Quality) -> Pen {
    let cap = match n.cap {
        CAP_ROUND => Cap::Round,
        CAP_SQUARE => Cap::Square,
        _ => Cap::Butt,
    };
    let join = match n.join {
        _ if mode.hair => Join::None,
        JOIN_ROUND => Join::Round,
        JOIN_BEVEL => Join::Bevel,
        _ => Join::Miter,
    };
    Pen {
        half: mode.half,
        cap,
        join,
        miter_limit: n.miter_limit,
        scale: if mode.device { mode.sigma } else { t.max_scale() },
        tol: q.tol,
        major: mode.hair,
    }
}

/// 節を描くか（倍率を掛けた変形と、外接矩形 × 倍率が有限：有限でない点を含む節は途中まで描かずに丸ごと落とす。計画と
/// 見積もりの両方が使う。単位 2 のレビュー）。
/// 描く先の座標系：キャンバスは倍率 `scale`（節の変形と外接矩形に掛ける）、pattern のタイルは中身 → 格子の変形 `pre`
/// （`uniform` が偽。非スケーリングの線は pattern の中身にない：木を作る段が断る。C4）。
/// filter の局所の面の中身（M4 の単位 D2b）は、局所の画素への変形 `pre`（`uniform` が偽。`scale` は外の枠のもの）。局所の面は
/// `local` が真で、局所 → キャンバスの描く先の変形 `post` とその逆 `back`（入れ子は積。non-scaling の線の外形を描く先で
/// 作る）と、面を作った filter の使いの変形 `base` とその局所の写し `base_map`（節の変形が `base` とビットで同じなら
/// `base_map` をそのまま使う：D·T⁻¹·T の丸めの残りを入れない。D2b1 の 2 回目のレビュー）を持つ。ほかの枠の `post`・`back`・
/// `base`・`base_map` は単位。
/// `morph` は、中の filter の feMorphology の半径の倍率に掛ける比（軸ごと）：局所の面は、その面の Chrome の f32 の倍率
/// （[`crate::filter::morph_scale`]）÷ 面の倍率（Chrome は外の層の倍率を掛けた、層からの相対の変形で中の倍率を求める。
/// ADR-212 (1)(a)）。局所の面の中でなければ 1（marker の中身の枠は外の枠のものを受け継ぐ）。
/// `ink` は、局所の面の filter の中身か（marker の中身も。pattern のタイルの中は偽。中身の箱を集める：[`ink_box`]）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct DrawFrame {
    pub(crate) pre: Transform,
    pub(crate) post: Transform,
    pub(crate) back: Transform,
    pub(crate) base: Transform,
    pub(crate) base_map: Transform,
    pub(crate) scale: f64,
    pub(crate) morph: [f64; 2],
    pub(crate) uniform: bool,
    pub(crate) local: bool,
    pub(crate) ink: bool,
}

impl crate::mem::Plain for DrawFrame {}

impl DrawFrame {
    /// キャンバスの倍率 `s`。
    pub(crate) fn canvas(s: f64) -> DrawFrame {
        let pre = Transform { a: s, b: 0.0, c: 0.0, d: s, e: 0.0, f: 0.0 };
        DrawFrame { scale: s, uniform: true, ..DrawFrame::tile(pre) }
    }

    /// タイルの格子と marker の中身（中身 → 描く先の変形 `pre`。倍率 1）。
    pub(crate) fn tile(pre: Transform) -> DrawFrame {
        let i = Transform::IDENTITY;
        DrawFrame {
            pre,
            post: i,
            back: i,
            base: i,
            base_map: i,
            scale: 1.0,
            morph: [1.0, 1.0],
            uniform: false,
            local: false,
            ink: false,
        }
    }

    /// 節の変形（節 → 描く先）。キャンバスは倍率を掛けるだけ（値を変えない）。局所の面は、面を作った使いの変形とビットで
    /// 同じ変形をその局所の写しにし、線形の部分だけが同じ変形（面の要素の子の translate など）は線形の部分を局所の写しの
    /// もの（D'·T⁻¹·T の丸めの残りを乗せない。軸に平行のまま）、ずらしを pre で写したものにする（D2b1 の 2・3 回目の
    /// レビュー）。
    pub(crate) fn place(&self, t: &Transform) -> Transform {
        if self.uniform {
            t.scaled(self.scale)
        } else if self.local && *t == self.base {
            self.base_map
        } else if self.local && (t.a, t.b, t.c, t.d) == (self.base.a, self.base.b, self.base.c, self.base.d) {
            let m = self.pre.then(t);
            Transform { e: m.e, f: m.f, ..self.base_map }
        } else {
            self.pre.then(t)
        }
    }

    /// 細い線を切るタイルの格子（ADR-186 (1)・ADR-204）：キャンバス（[`DrawFrame::canvas`]）は Chrome のタイル、pattern の
    /// タイルと marker の中身は全体を 1 枚。区間は描く先の箱 `area` の要る範囲で切る。
    pub(crate) fn hair_grid(&self, area: Area) -> HairGrid {
        HairGrid::new(area.grid, area.need, self.uniform)
    }

    /// 描く先の座標系の外接矩形（x0・y0・x1・y1）。
    pub(crate) fn rect(&self, b: &crate::geom::Rect) -> [f64; 4] {
        if self.uniform {
            [b.x0 * self.scale, b.y0 * self.scale, b.x1 * self.scale, b.y1 * self.scale]
        } else {
            let r = b.transformed(&self.pre);
            [r.x0, r.y0, r.x1, r.y1]
        }
    }
}

/// 描く先の箱（ADR-204。M4 の単位 D1）。どちらも描く座標系の画素で、範囲に依らない。
///
/// - `grid`：細い線のタイルの格子（[`HairGrid`]）の元と、画像の歩みの左の錨（要る範囲に依らず前の値のまま）。描く木は
///   キャンバス、pattern のタイルの中身はタイルの格子の箱。画像の 1 行に収まる矩形の見分けの箱は計画の全体で 1 つ
///   （`PlanCx::image_rows`）
/// - `need`：計画の要る範囲（その層で値が要る画素）。平坦化の見る箱（[`View`]）・節と項目の画素の箱（層の矩形とディザの
///   原点の元）・節を飛ばす判定・据える clip の被覆の矩形の元・細い線の区間の切り取りとタイルの選び（格子の外へ出るとき、
///   負の側はタイル 0 を延ばし、正の側はタイルを続ける）・巨大な細い線の区間の対角をこれで決める。負の原点を持ちうる
///   （filter の層の中身。M4 の単位 D2 が替える）。幾何の決まった箱（±2²² 画素）の内（[`Area::new`] が切る。細い線の
///   タイルの符号 `TILE_CODE` と固定小数の座標がこれを前提にする）
///
/// 描く木の仕事・pattern のタイルの仕事は要る範囲 = 格子（[`Area::whole`]）で、仕事 → 並びの 1 つ → marker の歩き → 節と
/// 上から渡す。範囲を描く段の要る範囲（範囲から求めるもの。いつも計画の要る範囲の内）は描く段が持つ。作るのは
/// [`Area::new`] と [`Area::whole`] だけ（欄は plan の中だけで読む）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Area {
    grid: PixelBox,
    need: PixelBox,
}

impl Area {
    /// 格子の全体が要る箱（格子はキャンバスかタイルの箱で、幾何の決まった箱の内）。
    pub(crate) fn whole(grid: PixelBox) -> Area {
        Area::new(grid, grid)
    }

    /// 格子 `grid` と要る範囲 `need`（幾何の決まった箱 ±2²² 画素で切る。空なら格子の左上の空の箱）の箱。
    pub(crate) fn new(grid: PixelBox, need: PixelBox) -> Area {
        let edge = BOX as i64;
        let geom = PixelBox { x0: edge.saturating_neg(), y0: edge.saturating_neg(), x1: edge, y1: edge };
        let need = need.intersect(&geom);
        let need = if need.is_empty() { PixelBox { x0: grid.x0, y0: grid.y0, x1: grid.x0, y1: grid.y0 } } else { need };
        Area { grid, need }
    }

    /// 大きさ `px` のキャンバスの全体（左上は 0）。公開の道の見積もり（[`Tree::estimate_with_watch`]）と計画はどちらもこれを
    /// 描く木の描く先にする（同じ箱から同じ上限を求める）。
    pub(crate) fn canvas(px: PixelSize) -> Area {
        Area::whole(PixelBox { x0: 0, y0: 0, x1: i64::from(px.width), y1: i64::from(px.height) })
    }

    /// 格子と要る範囲の外接の上と下の行（画像の 1 行に収まる矩形の見分けで矩形を切る箱。要る範囲 ⊆ 格子なら格子の上と下）。
    fn hull_rows(&self) -> [i64; 2] {
        [self.grid.y0.min(self.need.y0), self.grid.y1.max(self.need.y1)]
    }
}

fn drawable(n: &PathNode, f: &DrawFrame) -> Option<Transform> {
    let t = f.place(&n.transform);
    let ok = t.finite() && f.rect(&n.bounds).iter().all(|v| v.is_finite());
    ok.then_some(t)
}

/// 線の外形の点の外への広がり（線を作る座標系の太さの半分の倍）。
pub(crate) fn reach_factor(pen: &Pen) -> f64 {
    let mut f: f64 = 1.0;
    if pen.join == Join::Miter && pen.miter_limit > f {
        f = pen.miter_limit;
    }
    // 四角い端は角が √2 倍まで届く。細い線の端は線の向きに延ばすだけ（round は π/8、square は 1/2 画素。ADR-184）だが、
    // 計画と見積もりの見る箱をそろえるため、round の端も √2 倍で多めに見る
    if (pen.cap == Cap::Square || (pen.major && pen.cap != Cap::Butt)) && core::f64::consts::SQRT_2 > f {
        f = core::f64::consts::SQRT_2;
    }
    f
}

/// 節 `n` の [`ink_box`] の手間。
fn ink_work(n: &PathNode) -> u64 {
    cost::OP_STEP.saturating_add(cost::BOUNDS_SEGMENT.saturating_mul(u64::from(n.verbs[1])))
}

/// 局所の面の filter の中身の箱に足す、節 1 つの箱（局所の画素。描く範囲で切らない）：節の座標のパスの外接矩形を、線があれば
/// Chrome の線の箱（太さの半分を、rect・circle・ellipse は 1 倍。ほかは角が miter なら miterlimit 倍〔直線 1 本には掛けない〕、
/// 四角い端なら √2 倍に広げたもの）まで広げ、Chrome と同じに、節の座標・filter の利用者の座標（`user` は利用者 → 局所の画素）・
/// 局所の画素のそれぞれで整数へ外へ丸める。`t` は節 → 局所の画素。画素の値でなく、縮む面の最後の写しの縁の見分けだけに使う
/// （[`crate::filter::light::last_box`]。ADR-246 (4)）。
fn ink_box(
    n: &PathNode,
    path: PathRef<'_>,
    t: &Transform,
    user: &Transform,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    budget.spend(cost::OP_STEP)?;
    let mut r = Rect::EMPTY;
    for seg in path.segments() {
        budget.spend(cost::BOUNDS_SEGMENT)?;
        // 描く区間の始めの点は区間が入れる
        if !matches!(seg, PathSeg::Move(_)) {
            crate::geom::add_bounds(&mut r, &seg);
        }
    }
    if r.is_empty() {
        return Ok(PixelBox::EMPTY);
    }
    let mut d = 0.0;
    if n.flags & HAS_STROKE != 0 && n.stroke_width > 0.0 {
        let miter = n.shape == 0 && n.join == crate::tree::JOIN_MITER && path.verbs.len() > 2;
        let mut f = if miter { math::max(n.miter_limit, 1.0) } else { 1.0 };
        if n.shape == 0 && n.cap == crate::tree::CAP_SQUARE {
            f = math::max(f, core::f64::consts::SQRT_2);
        }
        d = n.stroke_width / 2.0 * f;
    }
    // 節の座標で整数へ外へ丸め、filter の利用者の座標でも外へ丸めてから、局所の画素へ写す（丸めの許しはどれも部分領域と同じ）
    let i = Transform::IDENTITY;
    let own = crate::filter::to_px_raw([r.x0 - d, r.y0 - d, r.x1 + d, r.y1 + d], &i);
    let (kx, ky) = (user.a, user.d);
    // 節 → 利用者（`user` は軸に平行）
    let u = Transform {
        a: t.a / kx,
        b: t.b / ky,
        c: t.c / kx,
        d: t.d / ky,
        e: (t.e - user.e) / kx,
        f: (t.f - user.f) / ky,
    };
    let mut q = Rect::EMPTY;
    for (x, y) in [(own.x0, own.y0), (own.x1, own.y0), (own.x0, own.y1), (own.x1, own.y1)] {
        q.add(u.apply(Point { x: x as f64, y: y as f64 }));
    }
    let b = crate::filter::to_px_raw([q.x0, q.y0, q.x1, q.y1], &i);
    Ok(crate::filter::to_px_raw([b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64], user))
}

/// 節の、描く座標系の外接矩形の画素（線の広がりを含め、1 画素の余白）と要る範囲の交わり（見積もりと計画が節を丸ごと
/// 飛ばすかだけに使う。描く段の行と列の上限は [`extent_box`]）。
fn node_box(n: &PathNode, f: &DrawFrame, reach_dev: f64, need: PixelBox) -> PixelBox {
    let b = n.bounds;
    if b.is_empty() {
        return PixelBox { x0: 0, y0: 0, x1: 0, y1: 0 };
    }
    let [x0, y0, x1, y1] = f.rect(&b);
    pixel_box(x0, y0, x1, y1, reach_dev, need)
}

/// 描く座標系の矩形を届く幅と 1 画素の余白で広げた画素の箱と要る範囲の交わり。右の端は幾何の箱の左の縁（−[`BOX`]）より左に
/// しない：計画は、箱の左の外の辺を縁に寄せて残す（`raster::push_segment`）ので、縁にかかる要る範囲（filter の広い層）では、左の外の
/// 図形も縁の 1 列を塗る。右の外の辺を寄せる縁は、要る範囲（箱の内）の外の列で、上と下の外の辺は捨てる。
fn pixel_box(x0: f64, y0: f64, x1: f64, y1: f64, reach_dev: f64, need: PixelBox) -> PixelBox {
    let lo = |v: f64| {
        let f = (v - reach_dev).floor() - 1.0;
        if f.is_nan() { i64::MIN } else { f as i64 }
    };
    let hi = |v: f64| {
        let f = (v + reach_dev).ceil() + 1.0;
        if f.is_nan() { i64::MAX } else { f as i64 }
    };
    let right = if x1 < -BOX { -BOX } else { x1 };
    PixelBox { x0: lo(x0), y0: lo(y0), x1: hi(right), y1: hi(y1) }.intersect(&need)
}

/// 数えた区間の外接矩形（[`Counts`] の `ext_*`。計画の点と同じ変形で写し、丸めの余白を足したもの）の画素の箱（描く段の行と
/// 列の上限）。外接矩形が空（有限な点がない）なら None。
fn extent_box(c: &Counts, reach_dev: f64, need: PixelBox) -> Option<PixelBox> {
    let ok = c.ext_x0 <= c.ext_x1 && c.ext_y0 <= c.ext_y1;
    ok.then(|| pixel_box(c.ext_x0, c.ext_y0, c.ext_x1, c.ext_y1, reach_dev, need))
}

/// 1 つの要素を入れ物に足す手間の上限（伸ばさない置き場：決まった手間と写し）。
const fn push_cost(size: u64) -> u64 {
    cost::OP_STEP.saturating_add(cost::copy(size))
}

/// 辺 1 本が回るセルの数の上限の足し分（行ごとに「列の差 + 1」を回るので、全体で |Δx| + |Δy| の画素の数 + 3）。
pub(crate) const CELLS_PER_EDGE: u64 = 4;
/// 計画の決まった手間（置き場を取る 8 回分と、そのほか）。
pub(crate) const PLAN_FRAME: u64 = 9 * cost::ALLOC_STEP + 256;
/// 描く段の決まった手間の足し分（行の置き場を作る・項目を選ぶ）。
pub(crate) const RENDER_SLACK: u64 = 1024;

/// 辺 1 本を足す手間（push_segment の中の点の確かめと固定小数への変換と、置き場への写しと、項目の矩形を辺の端から求め、
/// 行とセルの上限を数える分）。
const EDGE_WORK: u64 =
    push_cost(size_of::<Edge>() as u64).saturating_add(cost::OP_STEP.saturating_mul(2)).saturating_add(cost::PLAN_EDGE);
/// 点 1 つを置き場に足す手間（折れ線の置き場は点と滑らかな点の印を並べて足す）。
const POINT_WORK: u64 = push_cost(size_of::<Point>() as u64).saturating_add(push_cost(1));
/// 道の全体が長方形 1 つかを見る歩きの、節 1 つの手間（点 2 つの写しと向きの比べ。[`lone_rect`]）。
const LONE_RECT_STEP: u64 = cost::OP_STEP.saturating_mul(2);

/// 描く段の手間の式（`cost` に置いたもの。範囲の見積もりと同じ口）。
pub(crate) use cost::{
    RASTER_EDGE_ROW_WORK as EDGE_ROW_WORK, RASTER_EDGE_START as EDGE_START_WORK, raster_row as row_work,
};

/// 描く手間の上限（項目 1 つ。行・辺の行・セル・掃く幅と塗る画素）。
fn render_work(rows: u64, width: u64, edges: u64, cells: u64, edge_rows: u64, crossings: u64) -> u64 {
    rows.saturating_mul(row_work(width))
        .saturating_add(edges.saturating_mul(EDGE_START_WORK))
        .saturating_add(edge_rows.saturating_mul(EDGE_ROW_WORK))
        .saturating_add(crossings.saturating_mul(cost::SUB_CROSS_WORK))
        .saturating_add(cells.saturating_mul(cost::RASTER_CELL))
        .saturating_add(cost::raster_spans(cells, rows, width))
}

/// 辺の行とセルの数の上限：辺の長さの和 `l` と縦の差の和 `dy`（描く座標系）からの式と、節の画素の箱（`rows` 行・`width`
/// 列）で抑えた式の小さい方（描く段は箱の行の中だけを回り、1 本の辺の 1 行のセルは幅 ＋ 3 以下。巨大な図形で要る範囲の
/// 外の長さに比べさせない。単位 1・2 のレビュー）。計画が項目ごとに数える上限（[`item_bounds`]）は、辺ごとにこの両方より
/// 小さい。辺の行は辺ごとに「縦の差 ＋ 2」、副走査線の交わりは辺ごとに「4 × 縦の差 ＋ 1」と「4 × 行の数」の小さい方（ADR-104。
/// 縦の差の和で数える。単位 2 の 9 回目のレビュー）。
fn raster_bounds(l: f64, dy: f64, e: u64, rows: u64, width: u64) -> (u64, u64, u64) {
    let dy = if dy.is_nan() { l } else { math::min(dy, l) };
    let by_len_rows = up(dy).saturating_add(e.saturating_mul(2));
    let by_box_rows = e.saturating_mul(rows.saturating_add(2));
    let edge_rows = by_len_rows.min(by_box_rows);
    let by_len_cells = up(1.5 * l).saturating_add(e.saturating_mul(CELLS_PER_EDGE));
    let by_box_cells = by_box_rows.saturating_mul(width.saturating_add(3));
    let subs = cost::SUB_ROWS as u64;
    let crossings = up(dy).saturating_mul(subs).saturating_add(e).min(edge_rows.saturating_mul(subs));
    (edge_rows, by_len_cells.min(by_box_cells), crossings)
}

/// 項目の辺 1 本の、行とセルの数の上限（辺を項目の画素の矩形 `bbox` の行で切った部分だけ：その部分の行の数と、x（矩形の
/// 列の左右 1 列の外で切る）と y の差の画素の数 ＋ 4 か、行の数 × (幅 ＋ 3) の小さい方。矩形の行にかからない辺は 0。描く段は
/// 矩形の行の中だけを回る）。
pub(crate) fn item_bounds(e: &Edge, bbox: &PixelBox) -> (u64, u64, u64) {
    let ya = i64::from(e.y0).max(bbox.y0.saturating_mul(ONE));
    let yb = i64::from(e.y1).min(bbox.y1.saturating_mul(ONE));
    if ya >= yb {
        return (0, 0, 0);
    }
    // x は矩形の列の左に 1・右に 1 を足した所で切る（描く段は範囲の左の外を 1 列にまとめ、右の外を落とす。
    // `raster::RowCells::cells_bound`。巨大な辺の、矩形の横の外の長さを数えない）
    let (lo, hi) = (bbox.x0.saturating_sub(1).saturating_mul(ONE), bbox.x1.saturating_add(1).saturating_mul(ONE));
    let clamp_x = |x: i64| x.max(lo).min(hi);
    let dx = clamp_x(crate::raster::x_at(e, yb)).saturating_sub(clamp_x(crate::raster::x_at(e, ya))).unsigned_abs();
    let dy = yb.saturating_sub(ya).unsigned_abs();
    let px = |v: u64| v.checked_div(ONE as u64).unwrap_or(0);
    let r0 = crate::raster::floor_div(ya, ONE);
    let r1 = crate::raster::floor_div(yb.saturating_sub(1), ONE).saturating_add(1);
    let rows_in = u64::try_from(r1.saturating_sub(r0)).unwrap_or(0);
    let rows = px(dy).saturating_add(2).min(rows_in);
    let cells = px(dx.saturating_add(dy))
        .saturating_add(CELLS_PER_EDGE)
        .min(rows_in.saturating_mul(bbox.width().saturating_add(3)));
    // 副走査線の交わり：縦の差の 4 倍 ＋ 1 と、行の数 × 4 の小さい方（ADR-104）
    let subs = cost::SUB_ROWS as u64;
    let crossings = px(dy.saturating_mul(subs)).saturating_add(1).min(rows.saturating_mul(subs));
    (rows, cells, crossings)
}

/// 節の見積もり（閉じた式）。
/// 節の線の外形が届く幅（描く座標系。線がなければ 0）。見積もりと計画の両方が使う。
fn reach_of(n: &PathNode, t: &Transform, mode: &StrokeMode, q: Quality) -> f64 {
    if n.flags & HAS_STROKE != 0 && n.stroke_width > 0.0 {
        let pen = pen_of(n, t, mode, q);
        pen.half * mode.sigma * reach_factor(&pen)
    } else {
        0.0
    }
}

/// 節の画素の箱（外接矩形 × 倍率 ± 届く幅）が計画の要る範囲と交わらないか（見積もりと計画の両方で丸ごと飛ばす。計画の
/// 要る範囲で決めるので範囲に依らず、画素は変わらない。描ける文書を、要る範囲の外の節の平坦化の手間で断らない。単位 2 の
/// 4 回目のレビュー・ADR-204）。
fn off_need(n: &PathNode, t: &Transform, mode: &StrokeMode, q: Quality, f: &DrawFrame, need: PixelBox) -> bool {
    node_box(n, f, reach_of(n, t, mode, q), need).is_empty()
}

fn bound_node(
    tree: &Tree,
    n: &PathNode,
    f: &DrawFrame,
    area: Area,
    q: Quality,
    budget: &Budget<'_>,
) -> Result<Bounds, Error> {
    let mut out = Bounds::default();
    let Some(t) = drawable(n, f) else { return Ok(out) };
    let need = area.need;
    if off_need(n, &t, &stroke_mode(n, &t, f), q, f, need) {
        return Ok(out);
    }
    let path = tree.path(n);
    let has_fill = n.flags & HAS_FILL != 0;
    let has_stroke = n.flags & HAS_STROKE != 0 && n.stroke_width > 0.0;
    let mode = stroke_mode(n, &t, f);
    let stroke_space = mode.space;
    let sigma = mode.sigma;
    let pen = pen_of(n, &t, &mode, q);
    let reach_dev = if has_stroke { pen.half * sigma * reach_factor(&pen) } else { 0.0 };
    // 平坦化の点は外形の届く距離で数える（塗りの点の数以上なので、塗りの上限にも使える）
    let view = View::new(need, reach_dev);
    let band = View::band(need, reach_dev);
    // 細い線は Chrome と同じ数に分ける（ADR-183）。塗りと pathLength の長さを測る平坦化は許容の誤差で分けるので別に数える
    let hair = has_stroke && mode.hair;
    let flat = if hair { Flat::Hair } else { Flat::Tol(q.tol) };
    let grid = f.hair_grid(area);
    // 破線の細い線の部分のタイルの数を弦ごとに数える（pathLength のない破線。ADR-191）
    let dashed = hair && n.flags & PATH_LENGTH_ZERO == 0 && n.path_length <= 0.0 && !tree.dash_list(n).is_empty();
    let hp = (hair_cap_ext(&pen), &grid, dashed);
    let c = count(path, &t, &stroke_space, flat, hp, reach_dev, &view, &band, has_stroke, budget)?;
    // 計画（[`stroke_edges`]）が pathLength の倍を測る条件と同じ
    let measure = has_stroke && n.path_length > 0.0 && !tree.dash_list(n).is_empty();
    let ct = if hair && (has_fill || measure) {
        count(path, &t, &stroke_space, Flat::Tol(q.tol), (0.0, &grid, false), reach_dev, &view, &band, false, budget)?
    } else {
        c
    };
    // 描く段の行と列の上限は、計画と同じ変形で写した区間の外接矩形で（外接矩形 × 倍率は項の打ち消し合う変形で計画の点と
    // ずれる。単位 2 の 9 回目のレビュー）
    let bx = extent_box(&c, reach_dev, need).unwrap_or_else(|| node_box(n, f, reach_dev, need));
    out.bbox = bx;
    let (rows, width) = (bx.height(), bx.width());
    // 箱の境で辺が分かれうるか（x の箱の外に出る節だけ。y は切っても分かれない）。左右の外の部分はどちらも縦の辺に
    // なるので、左と右の両方へ出る節の線分は 3 本まで（ADR-105 (2)。単位 1 の 10 回目・単位 2 の 8 回目のレビュー）。写した
    // 外接矩形は丸めの余白を含み、ほかに 1 画素の余白をとる。空の外接矩形（有限でない点など）は両方へ出るとみなす
    let edge = BOX - 1.0;
    let empty = c.ext_x0.is_nan() || c.ext_x1.is_nan() || c.ext_x0 > c.ext_x1;
    let left_out = empty || c.ext_x0 - reach_dev < -edge;
    let right_out = empty || c.ext_x1 + reach_dev > edge;
    let split: u64 = 1u64.saturating_add(u64::from(left_out)).saturating_add(u64::from(right_out));
    out.scratch_points = c.max_sub.max(ct.max_sub).saturating_add(4);
    if has_stroke {
        out.buffers |= BUF_STROKE;
        if mode.device {
            out.buffers |= BUF_DEVICE;
        }
        if n.dashes[1] > 0 {
            out.buffers |= BUF_DASH;
            out.max_skips = c.max_skips;
        }
    }
    if has_fill {
        let e = ct.points.saturating_add(ct.subpaths).saturating_mul(split);
        // 描く段の行とセル：行の帯にかかる辺だけ（区間と暗黙の閉じの帯の中の長さ）
        // 続く閉じは帯の点を数えても辺を作らないので、辺の数を超えない
        let e_band = ct.pts_band.saturating_add(ct.subpaths).saturating_mul(split).min(e);
        let (edge_rows, cells, crossings) = raster_bounds(ct.len_dev_band, ct.dy_dev_band, e_band, rows, width);
        out.plan_work = out
            .plan_work
            .saturating_add(ct.points.saturating_mul(cost::FLATTEN_POINT.saturating_add(POINT_WORK)))
            .saturating_add(ct.curves.saturating_mul(cost::FLATTEN_CURVE))
            .saturating_add(ct.segs.saturating_mul(cost::OP_STEP))
            .saturating_add(e.saturating_mul(EDGE_WORK))
            .saturating_add(cost::stable_sort(e, size_of::<Edge>() as u64));
        out.edges = out.edges.saturating_add(e);
        out.items = out.items.saturating_add(1);
        out.max_item_edges = out.max_item_edges.max(e);
        out.render_work = out
            .render_work
            .saturating_add(render_work(rows, width, e, cells, edge_rows, crossings))
            .saturating_add(region_search(e));
        out.region_self = out.region_self.saturating_add(cost::OP_STEP.saturating_add(region_search(e)));
    }
    if has_stroke {
        let v = c.points;
        let s = c.subpaths;
        let r = pen.round_pieces(core::f64::consts::PI);
        let r2 = pen.round_pieces(2.0 * core::f64::consts::PI);
        let cap_pts = match pen.cap {
            Cap::Butt => 2,
            Cap::Square => 4,
            Cap::Round => r.saturating_add(1),
        };
        // round の継ぎ目と、滑らかな点の外側の円弧（ほかの継ぎ目は曲線の中と曲線の前後のつなぎ目だけ。ADR-101）
        let arc_turn = arc_turning(
            &pen,
            &Turning { sum: c.turning, curve: c.curve_turning, curves: c.curves, ..Turning::default() },
        );
        let arc_vertices =
            if pen.join == Join::Round { v } else { c.curve_points.saturating_add(c.curves.saturating_mul(2)) };
        let k_join = round_join_extra(&pen, arc_turn).saturating_add(arc_vertices);
        // 破線の数（pathLength="0" は実線）
        let dashes = if n.flags & PATH_LENGTH_ZERO != 0 { &[][..] } else { tree.dash_list(n) };
        let mut total = 0.0;
        for &d in dashes {
            budget.spend(cost::OP_STEP)?;
            match tree.dash_value(n, d) {
                Some(v) => total += v,
                None => {
                    total = 0.0;
                    break;
                }
            }
        }
        // 破線の部分の数：作る（なめる）分は道の全体の長さで、外形を作る分は見る箱にかかる長さとかかる区間の数で（箱に
        // かからない部分は作らない。ADR-30 (4)）。pathLength があれば、倍は計画が平坦化した長さで決めるので閉じた式の上限に
        // する（ユーザー単位で作る線は ⌈pathLength / 合計⌉、描く座標系で作る線は変形の最大の倍 ÷ 破線の長さ 1 の倍を掛ける。
        // 箱の効き目は数えない。単位 1・2 のレビュー）
        let half_k = (dashes.len() as u64).saturating_add(1).max(2) / 2;
        // 1 周の線の部分の数と、1 周の長さ ÷ 合計：細い線の奇数個の破線は 2 度並べた並び（合計の 2 倍）の 1 周に k 個（合計
        // ごとに ⌈k / 2⌉ 個と数えると、1 個の破線を 2 倍に数える。ADR-191）。ほかは合計ごとに ⌈k / 2⌉ 個
        let odd = hair && dashes.len() % 2 == 1;
        let (k_on, cycle) = if odd { (dashes.len() as u64, 2.0) } else { (half_k, 1.0) };
        // 見えない所を飛ばす前後の余白（合計の 16 倍）の周の数
        let margin: u64 = if odd { 8 } else { 16 };
        // pathLength のある破線は、計画（[`stroke_edges`]）と同じ測りの比で倍が変わる（ADR-262）。計画も同じ道を同じ倍率で
        // 測るので、ここで払った手間が計画の払う手間になる
        let before = budget.work();
        let coarse = if !dashes.is_empty() && n.path_length > 0.0 { length_ratio(path, &t, budget)? } else { 1.0 };
        out.plan_work = out.plan_work.saturating_add(budget.work().saturating_sub(before));
        // 描く座標系の 1 周の長さの下限と、歩きの長さの刻みを描く座標系の長さにする倍の上限（要素の座標系で区切る線は
        // 変形の最大の倍 ÷ 最小の倍）（pathLength のない破線。弦ごとのタイルの数え（ADR-191）に使う）
        let mut cycle_dev: Option<(f64, f64)> = None;
        let (dash_pieces, dash_vis) = if dashes.is_empty() || total.is_nan() || total <= 0.0 {
            (0, 0)
        } else if n.path_length > 0.0 {
            // 要素の座標系で区切る細い線は、部分の数も要素の座標系の長さで決まる
            let sig =
                if mode.device && mode.dash_metric.is_none() { mode.space.max_scale() / mode.dash_unit } else { 1.0 };
            // 細い線は計画が倍を歩きの長さで決めうるので、その分の倍を掛ける（ADR-188 (3)）
            let slack = if hair { HAIR_PATH_LENGTH_SLACK } else { 1.0 };
            let all = up(n.path_length * sig * slack / (coarse * cycle * total))
                .saturating_add(s.saturating_mul(2))
                .saturating_add(1);
            let all = all.saturating_mul(k_on);
            (all, all)
        } else {
            // 描く座標系の周期の下限（要素の座標系で区切る細い線は、変形の最小の倍 |det| ÷ 最大の倍）
            let period = match mode.dash_metric {
                Some(_) => total * (t.det().abs() / t.max_scale()),
                None => total * mode.dash_unit,
            };
            if mode.dash_metric.is_some() && (period.is_nan() || period <= 0.0) {
                // 要素の座標系で区切る線は、描く座標系の周期が丸めで 0 でも破線にする（上限なしに数えて断る）
                (u64::MAX, u64::MAX)
            } else if period.is_nan() || period <= 0.0 {
                (0, 0)
            } else {
                // 細い線は計画が歩く f32 の弦の長さで数える（f64 の長さより長くなりうる。ADR-188 (2)）
                let walk_len = if hair { math::max(c.len_stroke, c.hair_len) } else { c.len_stroke };
                let cyc = cycle * period;
                let stretch = if mode.dash_metric.is_some() { t.max_scale() / (period / total) } else { 1.0 };
                cycle_dev = Some((cyc, stretch));
                let all = up(walk_len / cyc).saturating_add(s.saturating_mul(2)).saturating_add(1);
                let vis = up(c.len_stroke_in / cyc).saturating_add(c.segs_in.saturating_mul(2)).saturating_add(1);
                // 計画は見えない所を周期ごとに飛ばすので、歩くのは見える分と、区間ごとに飛ばす前後の余白（2 周期ずつと
                // 端数。奇数個を 2 度並べた周期は合計の 2 倍なので 16 周期で覆う）だけ（ADR-30 (4)）
                let walked = vis.saturating_add(v.saturating_mul(margin));
                (all.min(walked).saturating_mul(k_on), vis.min(all).saturating_mul(k_on))
            }
        };
        // 計画が破線の並びを断って実線にしても足りるように、部分パスの数を下限にする
        let pieces_n = if dash_pieces > 0 { dash_vis.max(s) } else { s };
        if hair {
            // 細い線（ADR-183）：区間ごとに画素を置く。区間の数は、部分パスごとに点の数（閉じの区間を含む）と、長さ 0 の
            // 部分パスの横の区間。破線は部分ごとに 1 つと、部分がまたぐ角ごとに 1 つ（部分の区間は弦の上の互いに重ならない
            // 部分なので、弦と部分の組は部分の数と角の数の和まで）と、角でちょうど始まる部分の頭の長さ 0 の切れ端（端が butt
            // でなければ。角ごとに 1 つまで。ADR-185）（ADR-191。前は部分ごとに 2 つ）
            let caps = hair_cap_ext(&pen) > 0.0;
            let stubs = if caps { v.min(dash_pieces) } else { 0 };
            let e = v.saturating_add(s.saturating_mul(2)).saturating_add(dash_pieces).saturating_add(stubs);
            // 回る列：見る箱にかかる弦の長さ（描く座標系）と端の延び（部分ごとに 1 画素まで）と、見る箱にかかる区間ごとに端の
            // 列と丸めの 3。見る箱（要る範囲から 2 画素より外）にかからない区間は、要る範囲の画素を置かない。破線の見る箱に
            // かかる区間は、見える部分ごとに 1 つと、見る箱にかかる弦ごとに 1 つ（部分がまたぐ角）と、見る箱の中の角で始まる
            // 部分の切れ端（ADR-191）
            // 区間の数も超えない（続く閉じは弦に数えても区間を作らない）
            let stubs_in = if caps { c.pts_in.saturating_add(s).min(dash_vis) } else { 0 };
            let edges_in = if dash_pieces == 0 {
                c.pts_in.saturating_add(s.saturating_mul(2)).saturating_add(pieces_n)
            } else {
                c.pts_in.saturating_add(s.saturating_mul(2)).saturating_add(dash_vis).saturating_add(stubs_in)
            }
            .min(e);
            // 巨大な区間（[`hair_huge`]）は、箱で切る丸めで形を失って弦の長さと違う区間になりうるので、区間ごとに節の箱の
            // 長い辺の列と端の 3 を回るとみなす（区間の列は項目の矩形の内）。破線の部分の数は弦の長さで抑えられないので、
            // 巨大な区間のある破線の線はすべての区間で
            let huge = if c.hair_huge == 0 {
                0
            } else if dash_pieces > 0 {
                e
            } else {
                c.hair_huge.min(e)
            };
            // タイルで切る辺（ADR-186 (1)）：1 本を超える分は、実線は数えた弦と長さ 0 の部分パスの横の区間ごとの分
            // （[`Counts::hair_more`]。項目の区間がどれも 1 つのタイルに収まれば 0）。破線の部分の区間と巨大な区間は 1 本ずつ
            // 見ないので、項目の区間が 1 つのタイルに収まらなければ、破線は見る箱にかかる区間ごとの上限（区間の長さは見る
            // 箱の中の長さと端の延び）、巨大な区間は区間ごとに要る範囲の対角の長さの上限。主軸の列は、2 つ以上のタイルを
            // 選ぶ弦の分をもう 1 度（列の 2 画素は 2 つのタイルにまたがりうる）と、辺ごとの端の 3
            let one_cell = c.hair_huge == 0 && grid.one_cell([c.ext_x0, c.ext_y0, c.ext_x1, c.ext_y1], HAIR_ITEM_SLACK);
            let (more, len_more) = if dash_pieces == 0 {
                (c.hair_more, c.hair_len_more)
            } else if one_cell {
                (0, 0.0)
            } else {
                let len = c.len_stroke_in + 2.0 * edges_in as f64;
                (crate::raster::hair::hair_tile_generic(edges_in, len), len)
            };
            let diag = need.width().saturating_add(need.height()) as f64 + 4.4;
            let more = more.saturating_add(huge.saturating_mul(crate::raster::hair::hair_tile_generic(1, diag)));
            let twice = if huge > 0 { 2 } else { 1 };
            // 区間（タイルで切る前）の数と、タイルで切った辺の数
            let segs = e;
            let e = e.saturating_add(more);
            let edges_in = edges_in.saturating_add(more);
            let steps = up(c.len_stroke_in + pieces_n as f64)
                .saturating_add(up(len_more))
                .saturating_add(edges_in.saturating_mul(3))
                .saturating_add(huge.saturating_mul(rows.max(width).saturating_mul(twice).saturating_add(3)));
            // 破線の部分の辺は、弦とタイルの組ごとにも数える（ADR-191）：部分の区間は弦の上の互いに重ならない部分（端の延びと
            // 丸めは 0.6 画素の内）なので、弦の区間がタイルを選ぶなら、延ばす前の部分は弦のそのタイルの矩形の中の部分
            // （[`crate::raster::hair::hair_tile_cover`]。長さ L）にかかる。長さ L にかかる部分は (L ÷ 1 周 ＋ 2) × 1 周の部分の
            // 数まで。破線の境が f32 の長さで角に寄る分（部分パスの頭からの長さの f32 の刻み。歩きの長さの 2⁻²² 倍まで）を組
            // ごとに L に足す。1 つのタイルに収まる曲線は曲線を 1 つの組にして、曲線の中の角をまたぐ分を弦の数で足す。角で
            // 始まる部分の切れ端（長さ 0.5 画素まで）は弦の始めの点ごとに数えたタイル（[`HairTally::stubs`]）と、見える部分
            // ごとに 4 つの小さい方。回る列は辺ごとに矩形の中の長さと端の延びの 1 と端の列と丸めの 2 まで（角に寄った境は部分を
            // 刻みまで延ばす）。巨大な区間（[`hair_huge`]）のある線は数えない
            let (e, steps) = match cycle_dev {
                Some((cyc, stretch))
                    if dash_pieces > 0 && c.hair_huge == 0 && cyc.is_finite() && cyc > 0.0 && stretch.is_finite() =>
                {
                    let walk_len = math::max(c.len_stroke, c.hair_len);
                    let w = c.hair_windows;
                    let snap = walk_len * (1.0 / (1u64 << 22) as f64);
                    let cover = up((c.hair_cover + w as f64 * snap) / cyc)
                        .saturating_add(w.saturating_mul(2))
                        .saturating_mul(k_on)
                        .saturating_add(c.hair_cell_pts)
                        .saturating_add(c.hair_stubs.min(stubs_in.saturating_mul(4)));
                    // 角に寄った境は部分を歩きの長さの f32 の刻み（描く座標系では変形の倍の比を掛けたもの）まで延ばす
                    let cover_steps =
                        up(c.hair_cover + cover as f64 * snap * stretch).saturating_add(cover.saturating_mul(3));
                    (e.min(cover), steps.min(cover_steps))
                }
                _ => (e, steps),
            };
            // 列ごとに 2 画素まで置く
            let puts = steps.saturating_mul(2);
            // pathLength の長さを測る平坦化（許容の誤差で分ける：`ct`）
            let measured = u64::from(measure);
            let dash_pts = if dash_pieces > 0 { v.saturating_add(dash_pieces.saturating_mul(4)) } else { 0 };
            let dedup = v.saturating_add(dash_vis.saturating_mul(2)).saturating_add(s.saturating_mul(2));
            let dash_segs = if dash_pieces > 0 { v.saturating_add(s) } else { 0 };
            let joins = if dash_pieces > 0 { v.saturating_add(dash_pieces.saturating_mul(2)) } else { 0 };
            let phase_steps =
                s.saturating_add(dash_pieces).saturating_add(if dash_pieces > 0 { v.saturating_mul(2) } else { 0 });
            let dash_tangents =
                if dash_pieces > 0 { dash_pieces.saturating_mul(2).saturating_add(s.saturating_mul(2)) } else { 0 };
            out.plan_work = out
                .plan_work
                .saturating_add(
                    ct.points
                        .saturating_mul(measured)
                        .saturating_mul(cost::FLATTEN_POINT.saturating_add(POINT_WORK).saturating_add(cost::OP_STEP)),
                )
                .saturating_add(ct.curves.saturating_mul(measured).saturating_mul(cost::FLATTEN_CURVE))
                .saturating_add(ct.segs.saturating_mul(measured).saturating_mul(cost::OP_STEP))
                // pathLength の倍を破線の歩きの長さで測る細い線の平坦化（描く平坦化と同じ点。ADR-188 (3)）
                .saturating_add(
                    v.saturating_mul(cost::FLATTEN_POINT.saturating_add(POINT_WORK).saturating_add(cost::OP_STEP))
                        .saturating_add(c.curves.saturating_mul(cost::FLATTEN_CURVE))
                        .saturating_add(c.hair_work)
                        .saturating_add(c.segs.saturating_mul(cost::OP_STEP))
                        .saturating_mul(measured),
                )
                // 細い線の平坦化（弧を conic にする手間と conic を割る木の節）と部分パスを歩く手間（実線は区間ごとに歩きと
                // 先読みの 2 回の `OP_STEP`、破線は部分パスを集める歩きの `OP_STEP` とつなぎ目の向き。どちらも
                // `OP_STEP + JOIN_TANGENT` の内）
                .saturating_add(v.saturating_mul(cost::FLATTEN_POINT.saturating_add(POINT_WORK)))
                .saturating_add(c.curves.saturating_mul(cost::FLATTEN_CURVE))
                .saturating_add(c.hair_work)
                .saturating_add(c.segs.saturating_mul(cost::OP_STEP.saturating_add(cost::JOIN_TANGENT)))
                // 破線（外形の線と同じ式）
                .saturating_add(dash_pts.saturating_mul(cost::OUTLINE_POINT.saturating_add(POINT_WORK)))
                .saturating_add(dedup.saturating_mul(POINT_WORK.saturating_add(cost::OP_STEP)))
                .saturating_add(dash_segs.saturating_mul(cost::OP_STEP))
                .saturating_add(joins.saturating_mul(POINT_WORK.saturating_add(cost::OP_STEP)))
                .saturating_add(phase_steps.saturating_mul(cost::OP_STEP))
                .saturating_add(dash_tangents.saturating_mul(cost::DASH_TANGENT))
                .saturating_add(if c.curves > 0 {
                    dash_pieces.saturating_mul(2).saturating_mul(cost::CURVE_SIDE)
                } else {
                    0
                })
                .saturating_add(dash_pts.saturating_mul(cost::OP_STEP.saturating_mul(2)))
                // 部分ごとの端の向き、区間ごとの払いと辺の足し、選ぶタイル（辺の数以下）、項目の矩形と回る列の数、並べ替え。
                // タイルを選ばない区間（要る範囲を 1.1 画素広げた箱の外）は区間ごとの払いだけ
                .saturating_add(pieces_n.saturating_mul(cost::OP_STEP.saturating_mul(2)))
                .saturating_add(segs.saturating_sub(e).saturating_mul(cost::PLAN_EDGE.saturating_add(cost::OP_STEP)))
                .saturating_add(e.saturating_mul(
                    EDGE_WORK.saturating_add(cost::OP_STEP).saturating_add(HAIR_SEGMENT).saturating_add(HAIR_TILE),
                ))
                .saturating_add(cost::stable_sort(e, size_of::<Edge>() as u64));
            out.edges = out.edges.saturating_add(e);
            out.items = out.items.saturating_add(1);
            out.max_item_edges = out.max_item_edges.max(e);
            out.hair = true;
            out.hair_puts = puts;
            // 描く段：区間ごとの決まった手間、列ごとの手間、置く画素ごとの合成（据えた clip とグラデーションの分は呼び手が
            // 置く回ごとに足す）
            out.render_work = out
                .render_work
                .saturating_add(e.saturating_mul(HAIR_SEGMENT))
                .saturating_add(steps.saturating_mul(HAIR_STEP))
                .saturating_add(puts.saturating_mul(cost::PAINT_PIXEL))
                .saturating_add(region_search(e));
            out.region_self = out
                .region_self
                .saturating_add(cost::OP_STEP.saturating_add(region_search(e)))
                .saturating_add(e.saturating_mul(HAIR_SEGMENT));
        } else {
            // 外形の点：部分パス（か破線）ごとに輪 2 つと端 2 つと長さ 0 の円、頂点ごとに 6、round の継ぎ目の円弧
            let per_piece = 2u64.saturating_add(cap_pts.saturating_mul(2)).saturating_add(r2).saturating_add(16);
            // 曲線に接する角の外側は、向きの法線の点を 2 つ足す（曲線の端ごとに角 1 つ・2 つ。ADR-101 (7)(f)）
            let curve_corner_pts = c.curves.saturating_mul(4);
            let out_pts = pieces_n
                .saturating_mul(per_piece)
                .saturating_add(v.saturating_mul(6))
                .saturating_add(k_join)
                .saturating_add(curve_corner_pts);
            let e = out_pts.saturating_add(pieces_n.saturating_mul(2)).saturating_mul(split);
            // 外形の辺の長さの和（線を作る座標系。描く座標系へは σ を掛ける）：縁の 2 本と、頂点ごとの継ぎ目（外側は miter なら
            // 2r × miterlimit、ほかは 2r。内側で頂点を通す分 2r）、部分（か破線）ごとの端・長さ 0 の円・輪の継ぎ（2r × 12 で
            // 2 つの丸い端と円と四角い端の延びを覆う）、round の継ぎ目の円弧（r × 曲がる角の和）。外形の点ごとに数えると、頂点の
            // 多い太い線を 50 倍に見積もった（単位 2 の 3 回目のレビュー）
            let outer = if pen.join == Join::Miter && pen.miter_limit > 1.0 { pen.miter_limit } else { 1.0 };
            let per_vertex = 2.0 * pen.half * (outer + 1.0);
            let piece_len = 2.0 * pen.half * 12.0;
            // round の継ぎ目と滑らかな点の外側の円弧（ADR-101）
            let round_len = pen.half * arc_turn;
            // 描く段の行とセル：行の帯にかかる外形の辺だけ（帯の外の頂点の外形は線の届く幅の内なので帯の外）
            let out_band = pieces_n
                .saturating_mul(per_piece)
                .saturating_add(c.pts_band.saturating_mul(6))
                .saturating_add(k_join)
                .saturating_add(curve_corner_pts)
                .min(out_pts);
            let e_band = out_band.saturating_add(pieces_n.saturating_mul(2)).saturating_mul(split);
            // 曲線に接する角の、弦の法線の点と向きの法線の点の間の辺（角ごとに 2 本、長さ 2r まで）
            let curve_corner_len = (c.curves as f64) * 8.0 * pen.half;
            let l_dev = sigma
                * (2.0 * c.len_stroke_band
                    + (c.pts_band as f64) * per_vertex
                    + (pieces_n as f64) * piece_len
                    + round_len
                    + curve_corner_len);
            // 外形の辺の縦の差の和：縁の 2 本は中心の線の縦の差（区間の法線は区間の中で変わらない）と、頂点・端・円弧の分（長さで
            // 抑える。単位 2 の 9 回目のレビュー）
            let dy_dev = 2.0 * c.dy_dev_band
                + sigma
                    * ((c.pts_band as f64) * per_vertex + (pieces_n as f64) * piece_len + round_len + curve_corner_len);
            let (edge_rows, cells, crossings) = raster_bounds(l_dev, dy_dev, e_band, rows, width);
            // pathLength の長さを測る平坦化（計画と同じ条件：破線の並びがあり pathLength がある）
            let passes: u64 = if !dashes.is_empty() && n.path_length > 0.0 { 2 } else { 1 };
            // 破線の部分の点（区間の境の 2 つと、部分の中の頂点）と、まとめる写し（部分ごとに端の 2 つ）
            let dash_pts = if dash_pieces > 0 { v.saturating_add(dash_pieces.saturating_mul(4)) } else { 0 };
            let dedup = v.saturating_add(dash_vis.saturating_mul(2)).saturating_add(s.saturating_mul(2));
            // 破線の部分が見る箱にかかるかを、部分の点ごとに見る
            let cull = if dash_pieces > 0 { v.saturating_add(dash_pieces.saturating_mul(4)) } else { 0 };
            // 頂点の継ぎ目を見る回（両側）と、破線の区間ごとの払い・閉じた部分パスの最初の部分をつなぐ写し
            let vertex_calls = dedup.saturating_mul(2);
            let dash_segs = if dash_pieces > 0 { v.saturating_add(s).saturating_mul(passes) } else { 0 };
            // 道の全体が長方形 1 つかを見る歩き（[`lone_rect`]）
            let rect_segs = if dashes.is_empty() { 0 } else { c.segs };
            let joins = if dash_pieces > 0 { v.saturating_add(dash_pieces.saturating_mul(2)) } else { 0 };
            // 位相を進める手間と、区間ごとに見えない所を飛ばす手間（前と後ろで 2 度まで）
            let phase_steps =
                s.saturating_add(dash_pieces).saturating_add(if dash_pieces > 0 { v.saturating_mul(2) } else { 0 });
            // 破線の部分の端の向き（境ごとに 1 つと、部分パスごとに始めと終わり。ADR-101）
            let dash_tangents =
                if dash_pieces > 0 { dash_pieces.saturating_mul(2).saturating_add(s.saturating_mul(2)) } else { 0 };
            out.plan_work = out
                .plan_work
                .saturating_add(v.saturating_mul(passes).saturating_mul(cost::FLATTEN_POINT.saturating_add(POINT_WORK)))
                .saturating_add(c.curves.saturating_mul(passes).saturating_mul(cost::FLATTEN_CURVE))
                .saturating_add(c.segs.saturating_mul(passes).saturating_mul(cost::OP_STEP))
                .saturating_add(c.segs.saturating_mul(cost::TURN_SEGMENT))
                .saturating_add(c.segs.saturating_mul(cost::JOIN_TANGENT))
                .saturating_add(if mode.device { v.saturating_mul(POINT_WORK) } else { 0 })
                .saturating_add(dash_pts.saturating_mul(cost::OUTLINE_POINT.saturating_add(POINT_WORK)))
                .saturating_add(dedup.saturating_mul(POINT_WORK.saturating_add(cost::OP_STEP)))
                .saturating_add(vertex_calls.saturating_mul(cost::OP_STEP))
                .saturating_add(rect_segs.saturating_mul(LONE_RECT_STEP))
                .saturating_add(dash_segs.saturating_mul(cost::OP_STEP))
                .saturating_add(joins.saturating_mul(POINT_WORK.saturating_add(cost::OP_STEP)))
                .saturating_add(phase_steps.saturating_mul(cost::OP_STEP))
                .saturating_add(dash_tangents.saturating_mul(cost::DASH_TANGENT))
                // 曲線に接する角の曲線の側の向き（角ごとに前へと後ろへの 2 回 × 両側。曲線の端ごとに 4 回）と、破線の部分の頭と
                // 尻の角の向き（部分ごとに 2 回まで）
                .saturating_add(c.curves.saturating_mul(8).saturating_mul(cost::CURVE_SIDE))
                .saturating_add(if c.curves > 0 {
                    dash_pieces.saturating_mul(2).saturating_mul(cost::CURVE_SIDE)
                } else {
                    0
                })
                .saturating_add(cull.saturating_mul(cost::OP_STEP.saturating_mul(2)))
                .saturating_add(out_pts.saturating_mul(cost::OUTLINE_POINT.saturating_add(cost::OP_STEP)))
                .saturating_add(pieces_n.saturating_mul(2).saturating_mul(cost::OP_STEP))
                .saturating_add(e.saturating_mul(EDGE_WORK))
                .saturating_add(cost::stable_sort(e, size_of::<Edge>() as u64));
            out.edges = out.edges.saturating_add(e);
            out.items = out.items.saturating_add(1);
            out.max_item_edges = out.max_item_edges.max(e);
            out.render_work = out
                .render_work
                .saturating_add(render_work(rows, width, e, cells, edge_rows, crossings))
                .saturating_add(region_search(e));
            out.region_self = out.region_self.saturating_add(cost::OP_STEP.saturating_add(region_search(e)));
        }
    }
    out.plan_work = out.plan_work.saturating_add(c.subpaths.saturating_mul(cost::OP_STEP)).saturating_add(64);
    Ok(out)
}

/// 全体の見積もりの和と、置き場の大きさ。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Totals {
    plan_work: u64,
    edges: u64,
    items: u64,
    scratch_points: u64,
    /// 破線の線の、落とした短い線分の置き場（[`crate::geom::stroke::Skip`]）の数の最大
    max_skips: u64,
    render_work: u64,
    max_item_edges: u64,
    /// 節の破線の並びの数の最大
    max_dashes: u64,
    /// 見積もり自身が払った手間（計測と試験のため）
    #[allow(dead_code, reason = "試験と計測が読む")]
    pub(crate) self_work: u64,
    /// 範囲の見積もり自身の手間のうち、項目ごとの分の和
    region_self: u64,
    /// 計画が要る一時の置き場の印
    buffers: u8,
    /// 層：描く手間・置き場の山（積み上げの最大）・積み上げの深さ・層の項目の数・層に描く群の数
    layer_work: u64,
    layer_peak: u64,
    layer_depth: u64,
    layer_items: u64,
    layer_groups: u64,
    /// 据える clip の被覆の数（前もってなめる矩形の置き場。ADR-131）
    active_rects: u64,
    /// グラデーションの塗りの項目の数（C3）
    shaders: u64,
    /// pattern のタイルの数・タイルの中身の mask の数・依存の辺の数（C4）
    tiles: u64,
    tile_masks: u64,
    tile_deps: u64,
    /// 描く節の数（タイルの中身の描き直しを含む。上限の render_nodes と比べる。ADR-150）
    drawn: u64,
    /// marker の歩きの置き場の長さの山（頂点・据える clip の矩形・その入れ子の積み上げ・段。計画が仕事ごとに取る容量。C5・
    /// 入れ子の marker）
    max_verts: u64,
    mark_rects: u64,
    mark_rstack: u64,
    mark_steps: u64,
    /// 画像の段の数（見積もりの鍵の数。計画の段の表と鍵の表の容量。C7）
    levels: u64,
    /// filter の使い・プリミティブ・入力の数（計画の表の容量）・1 つの filter のプリミティブの数の最大・filter の層の入れ子の
    /// 深さの最大・中身の要る範囲の幅の最大（描く段の走査の置き場）・行の置き場の長さの最大（M4 の単位 D2）
    filters: u64,
    fprims: u64,
    finputs: u64,
    /// filter の色の段の数（計画の表の容量。M4 の単位 E1a）
    fcolors: u64,
    /// プリミティブの f32 の表の数（計画の表の容量。[`crate::filter::table_len`] の和。M4 の単位 E2b）
    fkernels: u64,
    max_fprims: u64,
    filter_depth: u64,
    scan_width: u64,
    filter_rows: u64,
    /// pattern のタイルを描く手間の和（計画の段が `render_tiles` で払う。`plan_work` の内訳：[`tile_window_cost`]）
    tile_work: u64,
    /// 型紙のプリミティブの数と入力の数の最大（filter の幾何の一時の置き場の容量）
    fx_caps: [u64; 2],
}

/// 見積もりの仕事 1 つ（表示の並びの範囲・描く先の座標系・描く先の箱・外のタイル）。
struct EstJob<'a> {
    ops: &'a [Op],
    frame: DrawFrame,
    area: Area,
    outer: Option<usize>,
    /// filter の幾何の一時の置き場の容量（[`fx::fx_caps`]）
    fx_caps: [u64; 2],
}

/// 見積もりの並びの 1 つをなめる所（描く先の座標系と箱・外のタイル・据える clip の矩形とその位置。C5）。
struct EstAt<'x> {
    frame: DrawFrame,
    area: Area,
    outer: Option<usize>,
    active: &'x [PixelBox],
    ai: usize,
    /// 要素を指す feImage の層の中（画像をタイルの中と同じ道で写す。計画の [`fx::PlanFx::in_image`] と同じ）
    in_image: bool,
}

/// marker の歩きの置き場の山（頂点・据える clip の矩形・その入れ子の積み上げ・段の伸ばす置き場と、型紙の印。C5・入れ子の
/// marker）。
fn marks_bytes(tot: &Totals, templates: u64, any: bool, fx_depth: u64) -> u64 {
    if !any {
        return 0;
    }
    let g = crate::doc::weights::grow_bytes;
    g(tot.max_verts, marks::VERTEX_BYTES)
        .saturating_add(g(tot.mark_rects, size_of::<PixelBox>() as u64))
        .saturating_add(g(tot.mark_rstack, 4))
        .saturating_add(g(tot.mark_steps, marks::MARK_STEP_BYTES))
        .saturating_add(templates)
        .saturating_add(fx_depth.saturating_mul(fx::FRAME_BYTES))
}

/// 計画が仕事ごとに取る marker の歩きの置き場の容量（見積もりの山。積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn mark_caps(tot: &Totals, b: &Budget<'_>) -> Result<[usize; 4], Error> {
    let c = |n: u64| usize::try_from(n).map_err(|_| b.too_large());
    Ok([c(tot.max_verts)?, c(tot.mark_rects)?, c(tot.mark_rstack)?, c(tot.mark_steps)?])
}

/// 見積もりの marker の歩きの見張り（計画の手間に足し、置き場の山を覚え、型紙の並びの 1 つを見積もる。入れ子の marker）。
/// `area` は今の描く先の箱（型紙の中の filter の層の中は中身の要る範囲。M4 の単位 D2b2）。
struct EstMarks<'x, 'o, 'e> {
    tree: &'x Tree,
    open: &'x mut MVec<'o, EstLayer>,
    fx: &'x mut fx::EstFx<'o>,
    q: Quality,
    budget: &'x Budget<'x>,
    tot: &'x mut Totals,
    et: &'x mut EstTiles<'e>,
    area: Area,
    outer: Option<usize>,
}

impl marks::MarkVisit for EstMarks<'_, '_, '_> {
    fn need(&self) -> PixelBox {
        self.area.need
    }

    fn charge(&mut self, work: u64) -> Result<(), Error> {
        self.budget.spend(cost::OP_STEP)?;
        self.tot.plan_work = self.tot.plan_work.saturating_add(work);
        Ok(())
    }

    fn shared(&mut self, work: u64) {
        self.tot.plan_work = self.tot.plan_work.saturating_add(work);
    }

    fn peaks(&mut self, bufs: &marks::MarkBufs<'_>, rstack_need: usize) {
        let t = &mut *self.tot;
        t.max_verts = t.max_verts.max(bufs.verts.len() as u64);
        t.mark_rects = t.mark_rects.max(bufs.rects.len() as u64);
        t.mark_rstack = t.mark_rstack.max(rstack_need as u64);
        t.mark_steps = t.mark_steps.max(bufs.steps.len() as u64);
    }

    fn op(
        &mut self,
        op: &Op,
        frame: &mut DrawFrame,
        active: &[PixelBox],
        ai: &mut usize,
        _ctx: &crate::tree::MarkerUse,
    ) -> Result<(), Error> {
        // 型紙の中の filter の層（描く木の並びと同じ歩き。M4 の単位 D2b2）
        if op.kind == OP_FILTER_BEGIN {
            (self.area, *frame) =
                self.tree.est_fx_begin(op, frame, self.area, self.fx, self.open, self.tot, self.budget)?;
            return Ok(());
        }
        if op.kind == OP_FILTER_END {
            (self.area, *frame) =
                self.tree.est_fx_end(frame, self.area, self.fx, self.open, self.tot, self.et, self.budget)?;
            return Ok(());
        }
        // 要素を指す feImage の層（M4 の単位 E1c）
        if op.kind == OP_IMAGE_BEGIN {
            self.area = self.tree.est_image_begin(op, self.area, self.fx, self.open, self.tot, self.budget)?;
            return Ok(());
        }
        if op.kind == OP_IMAGE_END {
            self.area = self.tree.est_image_end(self.area, self.fx, self.open, self.tot);
            return Ok(());
        }
        let in_image = self.fx.in_image();
        let mut st = EstAt { frame: *frame, area: self.area, outer: self.outer, active, ai: *ai, in_image };
        self.tree.est_op(op, &mut st, self.open, self.q, self.budget, self.tot, self.et)?;
        *ai = st.ai;
        Ok(())
    }
}

/// 計画の marker の歩きの見張り（払い、型紙の並びの 1 つを計画する。入れ子の marker）。`area` は今の描く先の箱（型紙の中の
/// filter の層の中は中身の要る範囲。M4 の単位 D2b2）。
struct PlanMarks<'x, 'a, 'b> {
    tree: &'x Tree,
    cx: &'x mut PlanCx<'a, 'b>,
    tile: Option<usize>,
    area: Area,
    q: Quality,
    b: &'x Budget<'x>,
}

impl marks::MarkVisit for PlanMarks<'_, '_, '_> {
    fn need(&self) -> PixelBox {
        self.area.need
    }

    fn charge(&mut self, work: u64) -> Result<(), Error> {
        self.b.spend(work)
    }

    fn shared(&mut self, _work: u64) {}

    fn peaks(&mut self, _bufs: &marks::MarkBufs<'_>, _rstack_need: usize) {}

    fn op(
        &mut self,
        op: &Op,
        frame: &mut DrawFrame,
        active: &[PixelBox],
        ai: &mut usize,
        ctx: &crate::tree::MarkerUse,
    ) -> Result<(), Error> {
        // 型紙の中の filter の層（見積もりと同じ歩き。M4 の単位 D2b2）
        if op.kind == OP_FILTER_BEGIN {
            (self.area, *frame) =
                self.tree.plan_fx_begin(self.cx, op, frame, self.area, self.tile.is_some(), self.b)?;
            return Ok(());
        }
        if op.kind == OP_FILTER_END {
            (self.area, *frame) = self.tree.plan_fx_end(self.cx, frame, self.area, self.b)?;
            return Ok(());
        }
        // 要素を指す feImage の層（M4 の単位 E1c）
        if op.kind == OP_IMAGE_BEGIN {
            self.area = self.tree.plan_image_begin(self.cx, op, self.area, self.b)?;
            return Ok(());
        }
        if op.kind == OP_IMAGE_END {
            self.area = self.tree.plan_image_end(self.cx, self.area)?;
            return Ok(());
        }
        let mut st = PlanAt { frame: *frame, area: self.area, tile: self.tile, active, ai: *ai, ctx: Some(ctx) };
        self.tree.plan_op(self.cx, &mut st, op, self.q, self.b)?;
        *ai = st.ai;
        Ok(())
    }
}

/// 見積もりのタイル（計画と同じ鍵の表）。
struct EstTiles<'b> {
    keys: SortedMap<'b, tile::TileKey, u32>,
    tiles: MVec<'b, tile::PlanTile>,
    /// 画像の段の鍵（計画と同じに引くか足す。C7）
    levels: SortedMap<'b, image::LevelKey, u32>,
}

/// 画像の塗りの項目 1 つの手間（段を選び、鍵を引くか足し、塗りを積む）。鍵の表の挿し込みは段の数ぶんずらしうるので、見積もり
/// が段の数で足す。
const LEVEL_REQ_WORK: u64 = cost::OP_STEP * 32 + cost::copy(SHADER_BYTES) + push_cost(SHADER_BYTES);

/// タイル 1 枚の仕事の見積もりのうち、窓に依る分を求めるのに覚えるもの（窓はすべての仕事を見てから決まる。C4）。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct TileEst {
    items: u64,
    max_item_edges: u64,
    layer_peak: u64,
    layer_depth: u64,
    region_self: u64,
    /// filter の層の中身の要る範囲の幅の最大・行の置き場の長さの最大（M4 の単位 D2b2）
    scan_width: u64,
    filter_rows: u64,
    /// 中身（塗りと層。filter の層の中も）を格子の全体で 1 度描く手間
    draw_work: u64,
}

impl Plain for TileEst {}

/// タイル 1 枚の仕事の見積もり `tt` のうち、窓に依らない分を計画の手間と表に足す（タイルは計画の段が描く）。窓に依る分の元を
/// 返す（中身を描く手間も：[`Totals::tile_work`] に足す）。
fn merge_tile(tot: &mut Totals, tt: &Totals) -> TileEst {
    let items = tt.items.saturating_add(tt.layer_items);
    tot.items = tot.items.saturating_add(items);
    tot.edges = tot.edges.saturating_add(tt.edges);
    tot.shaders = tot.shaders.saturating_add(tt.shaders);
    tot.tiles = tot.tiles.saturating_add(tt.tiles);
    tot.tile_masks = tot.tile_masks.saturating_add(tt.tile_masks);
    tot.tile_deps = tot.tile_deps.saturating_add(tt.tile_deps);
    tot.drawn = tot.drawn.saturating_add(tt.drawn);
    tot.max_verts = tot.max_verts.max(tt.max_verts);
    tot.mark_rects = tot.mark_rects.max(tt.mark_rects);
    tot.mark_rstack = tot.mark_rstack.max(tt.mark_rstack);
    tot.mark_steps = tot.mark_steps.max(tt.mark_steps);
    tot.scratch_points = tot.scratch_points.max(tt.scratch_points);
    tot.max_skips = tot.max_skips.max(tt.max_skips);
    tot.max_item_edges = tot.max_item_edges.max(tt.max_item_edges);
    tot.max_dashes = tot.max_dashes.max(tt.max_dashes);
    tot.buffers |= tt.buffers;
    tot.layer_groups = tot.layer_groups.saturating_add(tt.layer_groups);
    tot.active_rects = tot.active_rects.max(tt.active_rects);
    // filter の表の容量と描く段の置き場の大きさ（タイルの中身の filter を描く手間は層の手間に入る。M4 の単位 D2b2）
    tot.filters = tot.filters.saturating_add(tt.filters);
    tot.fprims = tot.fprims.saturating_add(tt.fprims);
    tot.finputs = tot.finputs.saturating_add(tt.finputs);
    tot.fcolors = tot.fcolors.saturating_add(tt.fcolors);
    tot.fkernels = tot.fkernels.saturating_add(tt.fkernels);
    tot.max_fprims = tot.max_fprims.max(tt.max_fprims);
    tot.filter_depth = tot.filter_depth.max(tt.filter_depth);
    tot.filter_rows = tot.filter_rows.max(tt.filter_rows);
    tot.plan_work = tot
        .plan_work
        .saturating_add(tt.plan_work)
        .saturating_add(items.saturating_mul(push_cost(size_of::<DrawItem>() as u64)))
        .saturating_add(cost::OP_STEP.saturating_mul(8));
    let region_self = tt
        .region_self
        .saturating_add(tt.layer_items.saturating_mul(cost::OP_STEP))
        .saturating_add(tt.edges.saturating_mul(cost::OP_STEP))
        .saturating_add(cost::OP_STEP.saturating_mul(4));
    TileEst {
        items,
        max_item_edges: tt.max_item_edges,
        layer_peak: tt.layer_peak,
        layer_depth: tt.layer_depth,
        region_self,
        scan_width: tt.scan_width,
        filter_rows: tt.filter_rows,
        draw_work: tt.render_work.saturating_add(tt.layer_work),
    }
}

/// タイル 1 枚の窓に依る分（最後の窓で。`tot` はすべての仕事を見たあと）：窓の範囲の見積もり（計画の段の勘定で払う）・
/// 描く段の頭（行の置き場・出力を透明に・filter の層の置き場）・項目ごとの決まった手間と辺の 2 分の探索・中身を描く手間を
/// `tot.tile_work` に足し（呼び手が計画の手間に足す）、描く間の一時の山（行の置き場と層の置き場と filter の層の置き場）と窓の画素のバイト数を返す。
///
/// filter の層の置き場は計画の全体の数（1 つの filter のプリミティブの数の最大と入れ子の深さの最大）で取るので、タイルの中身に
/// filter がなくても計画に filter があれば数える。中身を描く手間は、格子の全体で 1 度描く分：窓は格子の中の 1 つの矩形で（端をまたげば
/// 全体。[`tile::window_of`]）、計画の窓は見積もりの窓の内にあるので、1 度の手間は格子の全体の分を超えない（ADR-218）。
fn tile_window_cost(tot: &mut Totals, e: &TileEst, t: &tile::PlanTile) -> (u64, u64) {
    let (ww, wh) = (u64::from(t.win[1]), u64::from(t.win[3]));
    let (fw, fb) = render_frame(ww, wh, ww.max(e.scan_width), e.max_item_edges, e.items);
    let (lw, lb) = layer_frame(e.layer_peak, e.layer_depth);
    let (xw, xb) = fx::filter_frame(e.filter_rows, tot.max_fprims, tot.filter_depth);
    let once = if tot.filters > 0 { fx::FX_REGION_ONCE } else { 0 };
    let head =
        fw.saturating_add(lw).saturating_add(xw).saturating_add(e.region_self).saturating_add(once).saturating_add(
            e.items.saturating_mul(cost::OP_STEP.saturating_mul(4).saturating_add(region_search(e.max_item_edges))),
        );
    tot.tile_work = tot.tile_work.saturating_add(head).saturating_add(e.draw_work);
    (fb.saturating_add(lb).saturating_add(xb), t.bytes())
}

/// 見積もりの開いた層（項目の和の矩形の上限と、子の層の積み上げの山）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct EstLayer {
    union: PixelBox,
    child_peak: u64,
    depth: u64,
    /// 群の層なら 0、clip・mask の層は 1 画素のバイト数（矩形は積んだときの下の層のもの）
    bpp: u8,
    /// 据えた clip の被覆の層（塗りと子の層の和は飛ばして下の描く先に、この矩形で切って足す。ADR-131）
    active: u8,
    pad: [u8; 6],
    /// 和の矩形の上限（いちばん近い clip・mask の層の矩形。なければ限りなし。ADR-124）
    limit: PixelBox,
}

impl Plain for EstLayer {}

/// 計画の開いた層（積んだ項目の番号と、中の塗りの和の矩形）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct PlanLayer {
    push: u32,
    /// 群の層なら 0、clip・mask の層なら 1（矩形は積んだときの下の層のもの）、据えた clip の被覆の層なら 2（ADR-131）
    effect: u32,
    union: PixelBox,
    /// 和の矩形の上限（いちばん近い clip・mask の層の矩形。なければ限りなし。ADR-124）
    limit: PixelBox,
    /// 局所の面の filter の中身の箱（[`ink_box`] の和。縮む面の最後の写しが縁を見分ける：[`crate::filter::light::last_box`]。局所の面の
    /// 中でなければ空のまま。ADR-246 (4)）
    ink: PixelBox,
}

impl Plain for PlanLayer {}

/// 限りのない矩形（層の和の上限の既定）。
const UNLIMITED: PixelBox = PixelBox { x0: i64::MIN, y0: i64::MIN, x1: i64::MAX, y1: i64::MAX };

/// 据える clip の被覆の矩形の元の置き場（矩形を 1 つずつ足して伸ばす並びと、入れ子の深さの積み上げ。ADR-131。
/// どちらも容量なしで始めて伸ばすので、伸ばす間は古い領域と新しい領域の両方を数える）。
fn active_bytes(n: u64, depth: u64) -> u64 {
    crate::doc::weights::grow_bytes(n, size_of::<PixelBox>() as u64)
        .saturating_add(crate::doc::weights::grow_bytes(depth, 4))
}

/// 据えた clip の被覆の層を上から飛ばした描く先の番号と、飛ばした層の矩形の交わり（描く先がなければ None。ADR-131）。
fn est_target(open: &[EstLayer]) -> (Option<usize>, PixelBox) {
    let mut clip = UNLIMITED;
    for (i, l) in open.iter().enumerate().rev() {
        if l.active != 0 {
            clip = clip.intersect(&l.union);
            continue;
        }
        return (Some(i), clip);
    }
    (None, clip)
}

/// [`est_target`] の計画の層の版。
fn plan_target(layers: &[PlanLayer]) -> (Option<usize>, PixelBox) {
    let mut clip = UNLIMITED;
    for (i, l) in layers.iter().enumerate().rev() {
        if l.effect == 2 {
            clip = clip.intersect(&l.union);
            continue;
        }
        return (Some(i), clip);
    }
    (None, clip)
}

/// 据える clip の被覆の層の矩形の元（その中の CLIP_PAINT の節の画素の箱と要る範囲 `need` の交わりの和。始めの順に並べる。
/// 見積もりと計画が同じに前もって並びをなめる。ADR-131。`need` は仕事の要る範囲で、filter の層で替えるときの前提は
/// [`marks::active_rects_into`]。ADR-204）。
fn active_rects<'b>(
    ops: &[Op],
    tree: &Tree,
    f: &DrawFrame,
    need: PixelBox,
    budget: &'b Budget<'b>,
) -> Result<MVec<'b, PixelBox>, Error> {
    let mut out: MVec<'b, PixelBox> = MVec::new(budget);
    let mut stack: MVec<'_, u32> = MVec::new(budget);
    let mut frames = fx_frames(tree, budget)?;
    marks::active_rects_into(ops, tree, f, need, (&mut out, &mut stack, &mut frames), budget)?;
    Ok(out)
}

/// 据える clip の矩形を求める間の枠の積み上げ（filter の局所の面の FB で外の枠を積む。容量は [`Tree::fx_depth`]。M4 の単位
/// D2b）。
fn fx_frames<'b>(tree: &Tree, budget: &'b Budget<'b>) -> Result<MVec<'b, DrawFrame>, Error> {
    MVec::with_capacity(budget, tree.fx_depth())
}

impl Tree {
    /// filter の層の枠の積み上げの容量：層の深さ（FB を数える）。filter の使いのない木は 0（M4 の単位 D2b）。
    pub(super) fn fx_depth(&self) -> usize {
        if self.fuses.is_empty() { 0 } else { self.group_depth as usize }
    }
}

/// 群の層の和の上限：下の層が群ならその上限、clip・mask の層ならその矩形（ADR-124）。
fn child_limit(parent: Option<(bool, PixelBox, PixelBox)>) -> PixelBox {
    match parent {
        Some((true, union, _)) => union,
        Some((false, _, limit)) => limit,
        None => UNLIMITED,
    }
}

/// 層の項目を作る。
fn layer_item(kind: u8, bbox: PixelBox, op8: u8, blend: u8) -> DrawItem {
    DrawItem {
        edges: [0, 0],
        bbox: [bbox.x0, bbox.y0, bbox.x1, bbox.y1],
        cells: 0,
        edge_rows: 0,
        crossings: 0,
        color: [0, 0, 0, op8],
        rule: blend,
        aa: 0,
        kind,
        under_clip: 0,
        max_dy: 0,
        shader: NO_SHADER,
    }
}

/// 描く段の、層の置き場の 1 段（`render` の `Live`）の大きさ。
pub(crate) const LIVE_BYTES: u64 = 80;

impl Tree {
    /// 計画と全体を 1 度描く分の見積もり（ADR-37。決定的な関数）。キャンバスの大きさ・描く節の数のほか、計画の手間と
    /// 持ち続ける量・描く手間と一時の量を `RenderLimits` の `plan_work`・`plan_bytes`・`render_work`・`temp_bytes` と比べ、
    /// 超えれば `Limit` を返す（architecture.md §3.1。これが通れば、同じ設定の `plan`・`render` は `Limit` にならない）。
    pub fn estimate(&self, opts: &RenderOptions, cancel: &dyn Cancel) -> Result<RenderEstimate, Error> {
        let (est, _, _) = self.estimate_with(opts, Quality::DEFAULT, cancel)?;
        Ok(est)
    }

    /// [`Tree::estimate`] と同じに見積もり、見積もりの段の勘定の見張りの値を `watch` に書く（確かめの関数が数えに入れる）。
    pub(crate) fn estimate_watch(
        &self,
        opts: &RenderOptions,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<RenderEstimate, Error> {
        let (est, _, _) = self.estimate_with_watch(opts, Quality::DEFAULT, cancel, watch)?;
        Ok(est)
    }

    /// 見積もりと、キャンバスの大きさと、置き場の大きさ。
    pub(crate) fn estimate_with(
        &self,
        opts: &RenderOptions,
        q: Quality,
        cancel: &dyn Cancel,
    ) -> Result<(RenderEstimate, PixelSize, Totals), Error> {
        self.estimate_with_watch(opts, q, cancel, &mut crate::doc::Watch::default())
    }

    /// [`Tree::estimate_with`] と同じに見積もり、見積もりの段の勘定の見張りの値を `watch` に書く（断った道でも）。
    pub(crate) fn estimate_with_watch(
        &self,
        opts: &RenderOptions,
        q: Quality,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<(RenderEstimate, PixelSize, Totals), Error> {
        let scale = opts.scale;
        if !(scale.is_finite() && scale > 0.0) {
            return Err(argument());
        }
        let px = self.pixel_size(scale)?;
        let lim = &opts.limits;
        let side = px.width.max(px.height);
        // 1 辺は決まった箱（±2²² 画素）の内（箱の外の部分は箱の縁の縦の辺にするので、それより大きなキャンバスは描けない。
        // 単位 2 のレビュー）
        let max_side = lim.canvas_side.min(BOX as u32);
        if side > max_side {
            return Err(Error::limit(Resource::CanvasSide, u64::from(side), u64::from(max_side), Stage::Estimate));
        }
        let pixels = u64::from(px.width).saturating_mul(u64::from(px.height));
        if pixels > lim.canvas_pixels {
            return Err(Error::limit(Resource::CanvasPixels, pixels, lim.canvas_pixels, Stage::Estimate));
        }
        let nodes = self.nodes.len() as u64;
        if nodes > lim.render_nodes {
            return Err(Error::limit(Resource::RenderNodes, nodes, lim.render_nodes, Stage::Estimate));
        }
        let budget = Budget::new(Stage::Estimate, lim.estimate_work, lim.estimate_bytes, cancel);
        let r = self.estimate_body(opts, q, Area::canvas(px), &budget);
        *watch = crate::doc::Watch::of(&budget);
        let (est, tot) = r?;
        Ok((est, px, tot))
    }

    /// 見積もりの本体（`budget` は見積もりの段のもの。`main` は描く木の描く先の箱：公開の道はキャンバスの全体。試験は合成した
    /// 要る範囲を渡す。ADR-204）。全体を描く段の見積もり（出力を透明にする手間・行の置き場・背景）は要る範囲の全体を描く分で、
    /// 要る範囲に含まれる範囲の見積もりはそれを超えない（FR-OUT-06）。
    fn estimate_body(
        &self,
        opts: &RenderOptions,
        q: Quality,
        main: Area,
        budget: &Budget<'_>,
    ) -> Result<(RenderEstimate, Totals), Error> {
        let scale = opts.scale;
        let lim = &opts.limits;
        let mut tot = Totals::default();
        let est_budget = budget_ref(budget);
        // 描く木の仕事と、pattern のタイルの仕事（タイルの中身の入れ子は仕事を足す。計画と同じ。C4）
        let mut et = EstTiles {
            keys: SortedMap::new(est_budget),
            tiles: MVec::new(est_budget),
            levels: SortedMap::new(est_budget),
        };
        // filter の幾何の一時の置き場の容量（層のプリミティブと入力の数の最大。M4 の単位 D2・E1d）
        let fx_caps = fx::fx_caps(self, est_budget)?;
        tot.fx_caps = fx_caps;
        let main_job = EstJob {
            ops: self.ops.as_slice().get(..self.main_ops as usize).unwrap_or(&[]),
            frame: DrawFrame::canvas(scale),
            area: main,
            outer: None,
            fx_caps,
        };
        self.est_ops(main_job, q, budget, &mut tot, &mut et)?;
        let mut tile_px = 0u64;
        let mut tile_peak = 0u64;
        let mut ests: MVec<'_, TileEst> = MVec::new(est_budget);
        let mut k = 0usize;
        while let Some(t) = et.tiles.as_slice().get(k).copied() {
            budget.spend(cost::OP_STEP)?;
            let range = self
                .templates
                .as_slice()
                .get(t.template as usize)
                .map_or(0..0, |tp| (tp.ops[0] as usize)..(tp.ops[0] as usize).saturating_add(tp.ops[1] as usize));
            let job = EstJob {
                ops: self.ops.as_slice().get(range).unwrap_or(&[]),
                frame: DrawFrame::tile(t.g),
                area: Area::whole(PixelBox { x0: 0, y0: 0, x1: i64::from(t.w), y1: i64::from(t.h) }),
                outer: Some(k),
                fx_caps,
            };
            let mut tt = Totals::default();
            self.est_ops(job, q, budget, &mut tt, &mut et)?;
            ests.push(merge_tile(&mut tot, &tt))?;
            k = k.saturating_add(1);
        }
        // 窓はすべての仕事を見てから決まる（あとの仕事の参照で全体になりうる）：最後の窓で数える
        for (e, t) in ests.as_slice().iter().zip(et.tiles.as_slice()) {
            budget.spend(cost::OP_STEP)?;
            let (peak, px) = tile_window_cost(&mut tot, e, t);
            tile_peak = tile_peak.max(peak);
            tile_px = tile_px.saturating_add(px);
        }
        tot.plan_work = tot.plan_work.saturating_add(tot.tile_work);
        drop(ests);
        let n_tiles = et.tiles.len() as u64;
        let tile_tables =
            n_tiles.saturating_mul(
                (size_of::<tile::PlanTile>() as u64).saturating_add(size_of::<(tile::TileKey, u32)>() as u64),
            );
        // 見積もりの段自身が 1 つずつ足して伸ばすタイルの表・鍵の表・窓に依る分の元の山（計画の見張りは見積もりの段の山も
        // 数える。ADR-150）
        let est_tables = if n_tiles == 0 {
            0
        } else {
            use crate::doc::weights::grow_bytes;
            grow_bytes(n_tiles, size_of::<tile::PlanTile>() as u64)
                .saturating_add(grow_bytes(n_tiles, size_of::<(tile::TileKey, u32)>() as u64))
                .saturating_add(grow_bytes(n_tiles, size_of::<TileEst>() as u64))
        };
        // 画像の段（C7）：段ごとに前もって縮める手間・一時の山・持ち続ける画素と、段の表と鍵の表（見積もりの段が 1 つずつ足して
        // 伸ばす分も）
        let (mut level_work, mut level_peak, mut level_px) = (0u64, 0u64, 0u64);
        for key in et.levels.keys() {
            budget.spend(cost::OP_STEP)?;
            let Some(img) = self.images.as_slice().get(key.image as usize) else { continue };
            let (w, p, o) = image::key_cost(img, key);
            level_work = level_work.saturating_add(w);
            level_peak = level_peak.max(p);
            level_px = level_px.saturating_add(o);
        }
        let n_levels = et.levels.len() as u64;
        tot.levels = n_levels;
        let level_tables = if n_levels == 0 {
            0
        } else {
            use crate::doc::weights::grow_bytes;
            n_levels
                .saturating_mul(
                    (size_of::<image::PlanLevel>() as u64).saturating_add(size_of::<(image::LevelKey, u32)>() as u64),
                )
                .saturating_add(grow_bytes(n_levels, size_of::<(image::LevelKey, u32)>() as u64))
        };
        if n_levels > 0 {
            tot.plan_work = tot
                .plan_work
                .saturating_add(level_work)
                .saturating_add(n_levels.saturating_mul(cost::OP_STEP.saturating_mul(4)))
                .saturating_add(cost::fill(level_px))
                .saturating_add(cost::ALLOC_STEP.saturating_mul(4));
        }
        drop(et);
        // 描く節の数（pattern のタイルの中身の描き直しを含む。見積もりのタイル ⊇ 計画のタイル。requirements.md の上限の
        // 「描く節の数」。ADR-150）
        if tot.drawn > lim.render_nodes {
            return Err(Error::limit(Resource::RenderNodes, tot.drawn, lim.render_nodes, Stage::Estimate));
        }
        // 根の層（背景と混ぜ方の群があるとき。描く木の要る範囲の全体：キャンバス）
        if root_layer(self) {
            let area = main.need.area();
            tot.layer_work = tot
                .layer_work
                .saturating_add(cost::layer_work(main.need.width(), main.need.height(), 0))
                .saturating_add(LAYER_ITEM_WORK);
            tot.layer_peak = tot.layer_peak.saturating_add(area.saturating_mul(4));
            tot.layer_depth = tot.layer_depth.saturating_add(1);
            tot.layer_items = tot.layer_items.saturating_add(2);
        }
        tot.items = tot.items.saturating_add(tot.layer_items);
        // 開いた層の並び（入れ子の深さの容量で 1 度だけ取る）。計画の見張りは見積もりの段の山（`EstLayer` の並び）も数える
        // ので、大きい方の型で数える
        let layer_size = (size_of::<PlanLayer>() as u64).max(size_of::<EstLayer>() as u64);
        let (gw, group_bytes) = group_scratch(u64::from(self.group_depth), layer_size);
        tot.plan_work = tot
            .plan_work
            .saturating_add(tot.layer_groups.saturating_mul(push_cost(size_of::<PlanLayer>() as u64)))
            .saturating_add(gw);
        let edge_bytes = tot.edges.saturating_mul(size_of::<Edge>() as u64);
        let item_bytes = tot.items.saturating_mul(size_of::<DrawItem>() as u64);
        // 計画の一時の置き場：部分パスの点・まとめた点・破線の部分の点（どれも点の最大の分。点と滑らかな点の印 1 バイト）と、
        // 辺の並べ替えの作業の領域
        // 置き場は要るものだけ取る（塗りだけなら部分パスの点だけ。単位 2 の 4 回目のレビュー）
        let scratch = tot
            .scratch_points
            .saturating_mul((size_of::<Point>() as u64).saturating_add(1))
            .saturating_mul(buffer_count(tot.buffers))
            .saturating_add(tot.max_skips.saturating_mul(size_of::<Skip>() as u64))
            .saturating_add(tot.max_dashes.saturating_mul(8));
        let sort = cost::stable_sort_bytes(tot.max_item_edges, size_of::<Edge>() as u64);
        let mask_bytes =
            (self.masks.len() as u64).saturating_add(tot.tile_masks).saturating_mul(size_of::<PlanMask>() as u64);
        tot.plan_work =
            tot.plan_work.saturating_add((self.masks.len() as u64).saturating_mul(
                cost::OP_STEP.saturating_mul(8).saturating_add(push_cost(size_of::<PlanMask>() as u64)),
            ));
        // pattern のタイル（C4）：描く順を求め（積み上げと 2 分の探索）、窓の画素の置き場を取って 0 で埋め、表を持ち続ける
        let tile_bytes = (tot.tiles).saturating_mul(size_of::<tile::PlanTile>() as u64);
        let dep_bytes = tot.tile_deps.saturating_mul(size_of::<tile::TileDep>() as u64);
        let order_bytes = tot
            .tiles
            .saturating_mul(4 + 1)
            .saturating_add(crate::doc::weights::grow_bytes(tot.tiles, size_of::<tile::TileDep>() as u64));
        if tot.tiles > 0 {
            tot.plan_work = tot
                .plan_work
                .saturating_add(tot.tiles.saturating_mul(
                    cost::OP_STEP.saturating_mul(8).saturating_add(cost::search(tot.tile_deps).saturating_mul(2)),
                ))
                .saturating_add(tot.tile_deps.saturating_mul(cost::OP_STEP.saturating_mul(2)))
                .saturating_add(crate::doc::weights::grow_work(tot.tiles, size_of::<tile::TileDep>() as u64))
                .saturating_add(cost::fill(tile_px))
                .saturating_add(cost::ALLOC_STEP.saturating_mul(4));
        }
        // グラデーション（C3）：塗りの項目ごとの塗りと、木の stop の写し（linearRGB の成分を求める）
        let shader_bytes = tot.shaders.saturating_mul(size_of::<crate::paint::grad::Shader>() as u64);
        let stop_bytes = (self.stops.len() as u64).saturating_mul(size_of::<crate::paint::grad::PlanStop>() as u64);
        tot.plan_work = tot.plan_work.saturating_add(
            (self.stops.len() as u64).saturating_mul(
                cost::OP_STEP
                    .saturating_add(cost::POW.saturating_mul(3))
                    .saturating_add(push_cost(size_of::<crate::paint::grad::PlanStop>() as u64)),
            ),
        );
        // filter の表（M4 の単位 D2・E1a）：計画が持ち続け、7 つの置き場を取る（表 4 つと一時の 3 つ）
        let fx_tables = tot
            .filters
            .saturating_mul(crate::filter::FILTER_BYTES)
            .saturating_add(tot.fprims.saturating_mul(crate::filter::PRIM_BYTES))
            .saturating_add(tot.finputs.saturating_mul(4))
            .saturating_add(tot.fcolors.saturating_mul(crate::filter::COLOR_OP_BYTES))
            .saturating_add(tot.fkernels.saturating_mul(4));
        if tot.filters > 0 {
            tot.plan_work = tot.plan_work.saturating_add(cost::ALLOC_STEP.saturating_mul(7));
        }
        // プリミティブの f32 の表（M4 の単位 E2b）：表を持つプリミティブのある計画だけが置き場を 1 つ取る
        if tot.fkernels > 0 {
            tot.plan_work = tot.plan_work.saturating_add(cost::ALLOC_STEP);
        }
        let held = edge_bytes
            .saturating_add(fx_tables)
            .saturating_add(item_bytes)
            .saturating_add(mask_bytes)
            .saturating_add(shader_bytes)
            .saturating_add(stop_bytes)
            .saturating_add(tile_bytes)
            .saturating_add(tile_px)
            .saturating_add(tot.tiles.saturating_mul(4))
            .saturating_add(level_px)
            .saturating_add(n_levels.saturating_mul(size_of::<image::PlanLevel>() as u64));
        let plan = Estimate {
            work: tot
                .plan_work
                .saturating_add(tot.items.saturating_mul(push_cost(size_of::<DrawItem>() as u64)))
                // 辺を詰めて写す
                .saturating_add(cost::ALLOC_STEP.saturating_add(cost::OP_STEP).saturating_add(cost::copy(edge_bytes)))
                .saturating_add(PLAN_FRAME),
            // 詰めて写す間は上限の容量と写しの両方が生きる
            peak_bytes: held
                .saturating_add(scratch)
                .saturating_add(sort)
                .saturating_add(edge_bytes)
                .saturating_add(group_bytes)
                .saturating_add(active_bytes(tot.active_rects, u64::from(self.group_depth)))
                // タイル（C4）：鍵の表・依存の辺・描く順の置き場と、タイルを描く間の行と層の置き場
                .saturating_add(tile_tables)
                .saturating_add(est_tables)
                // marker の歩きの置き場（見積もりの段が伸ばすものと、計画が前もって取るもの。型紙の印。C5・入れ子の marker）
                .saturating_add(marks_bytes(
                    &tot,
                    self.templates.len() as u64,
                    !self.markers.is_empty(),
                    self.fx_depth() as u64,
                ))
                .saturating_add(dep_bytes)
                .saturating_add(order_bytes)
                .saturating_add(tile_peak)
                // 画像の段（C7）：鍵の表と、前もって縮める一時の山
                .saturating_add(level_tables)
                .saturating_add(level_peak)
                // filter の層の一時の置き場（見積もりの段の幾何の置き場 ⊇ 計画の置き場。M4 の単位 D2）
                .saturating_add(fx::fx_scratch_bytes(fx_caps, u64::from(self.group_depth), !self.fuses.is_empty()))
                // その容量を数える間の、型紙ごとの表（見積もりの段）
                .saturating_add(fx::caps_bytes(self)),
            result_bytes: held,
        };
        // 描く段：出力を透明にする手間と、行の置き場（セルの cover と area）と行にかかる辺の番号（描く木の要る範囲の全体：
        // 公開の道はキャンバス）
        // 走査の置き場は filter の層の中身の要る範囲の幅も入れる（M4 の単位 D2）
        let scan_width = main.need.width().max(tot.scan_width);
        let (work, peak_bytes) =
            render_frame(main.need.width(), main.need.height(), scan_width, tot.max_item_edges, tot.items);
        let bg = background_work(crate::paint::premultiply(self.background), main.need.area());
        let (lw, lb) = layer_frame(tot.layer_peak, tot.layer_depth);
        let (xw, xb) = filter_frame(tot.filter_rows, tot.max_fprims, tot.filter_depth);
        let render = Estimate {
            work: tot
                .render_work
                .saturating_add(work)
                .saturating_add(bg)
                .saturating_add(tot.layer_work)
                .saturating_add(lw)
                .saturating_add(xw),
            peak_bytes: peak_bytes.saturating_add(lb).saturating_add(xb),
            result_bytes: 0,
        };
        // 上限と比べる（architecture.md §3.1 の「計画と描く手間」。これが通れば、同じ設定の plan・render は Limit に
        // ならない。plan_bytes は Plan が持ち続ける量）
        check(plan.work, lim.plan_work, Resource::Work, Stage::Plan)?;
        check(plan.result_bytes, lim.plan_bytes, Resource::Memory, Stage::Plan)?;
        check(render.work, lim.render_work, Resource::Work, Stage::Render)?;
        check(render.peak_bytes, lim.temp_bytes, Resource::Memory, Stage::Render)?;
        // 計画の一時の山（持ち続ける量を除く）は temp_bytes と比べる（ADR-101。ユーザーの判断）
        check(plan.peak_bytes.saturating_sub(plan.result_bytes), lim.temp_bytes, Resource::Memory, Stage::Plan)?;
        // 範囲の見積もり自身の手間の上限（どの範囲でも：項目ごとの決まった分と自分の辺の 2 分の探索、辺ごとの分）。これが
        // 通れば、タイルの範囲の見積もりも見積もりの段の上限で断らない（単位 2 の 4 回目のレビュー。項目ごとに自分の辺の数で
        // 足す：辺の最大の項目で掛けると、項目の多い文書を断った。単位 2 の 5 回目のレビュー）
        let region_self = tot
            .region_self
            .saturating_add(tot.layer_items.saturating_mul(cost::OP_STEP))
            .saturating_add(tot.edges.saturating_mul(cost::OP_STEP))
            .saturating_add(cost::OP_STEP.saturating_mul(4))
            .saturating_add(if tot.filters > 0 { fx::FX_REGION_ONCE } else { 0 });
        check(region_self, lim.estimate_work, Resource::Work, Stage::Estimate)?;
        // 返す合計の `region_self` は描く木の範囲の見積もり自身の手間の上限（試験が実際の払いと照らす）
        let tot = Totals { self_work: budget.work(), region_self, ..tot };
        Ok((RenderEstimate { plan, render }, tot))
    }

    /// 見積もりの仕事 1 つ（表示の並びの範囲を、描く先の座標系と箱で順になめて `tot` に足す。pattern のタイルを `et` に引くか
    /// 足す。描く木もタイルの中身も同じ。C4）。
    fn est_ops(
        &self,
        job: EstJob<'_>,
        q: Quality,
        budget: &Budget<'_>,
        tot: &mut Totals,
        et: &mut EstTiles<'_>,
    ) -> Result<(), Error> {
        let EstJob { ops: job_ops, frame, area, outer, fx_caps } = job;
        // 今の描く先の箱と枠（filter の層の中は中身の要る範囲。局所の面の中は局所の画素の枠。M4 の単位 D2）
        let (mut area, mut frame) = (area, frame);
        let est_budget = budget_ref(budget);
        let mut open: MVec<'_, EstLayer> = MVec::with_capacity(est_budget, self.group_depth as usize)?;
        // 据える clip の被覆の矩形の元（計画と同じに前もってなめる。ADR-131）
        let active = active_rects(job_ops, self, &frame, area.need, est_budget)?;
        let mut ai = 0usize;
        // 並びの 1 つごとの分と、marker の歩きの置き場（5 つと、filter の使いがあれば枠の積み上げ。M4 の単位 D2b）を仕事ごとに
        // 1 度取る分（型紙の印は 0 で埋める。C5・入れ子の marker）。据える clip の矩形を求める間の枠の積み上げも、filter の使いが
        // あれば仕事ごとに 1 度取る（D2b1 の 1 回目のレビュー）
        let any = !self.markers.is_empty();
        let fx_alloc = u64::from(self.fx_depth() > 0);
        tot.plan_work = tot
            .plan_work
            .saturating_add((job_ops.len() as u64).saturating_mul(cost::OP_STEP.saturating_mul(2)))
            .saturating_add(cost::ALLOC_STEP.saturating_mul(fx_alloc))
            .saturating_add(if any {
                cost::ALLOC_STEP
                    .saturating_mul(fx_alloc.saturating_add(5))
                    .saturating_add(cost::fill(self.templates.len() as u64))
                    .saturating_add(cost::OP_STEP)
            } else {
                0
            });
        tot.active_rects = active.len() as u64;
        let mut mbufs = marks::MarkBufs::new(est_budget, [0; 4], self.templates.len(), any, self.fx_depth())?;
        let mut efx = fx::EstFx::new(fx_caps, self.group_depth as usize, !self.fuses.is_empty(), est_budget)?;
        // 据える被覆ごとの、矩形の並びと入れ子の積み上げに積む分（C2b-A・C2c の 2 回目のレビュー）
        tot.plan_work = tot.plan_work.saturating_add((active.len() as u64).saturating_mul(
            push_cost(size_of::<PixelBox>() as u64).saturating_mul(2).saturating_add(cost::OP_STEP.saturating_mul(8)),
        ));
        // 表示の並びを順になめる（ADR-123）
        for op in job_ops {
            budget.spend(cost::OP_STEP)?;
            // 計画が並びの 1 つごとに払う分（描かない節も）
            tot.plan_work = tot.plan_work.saturating_add(cost::OP_STEP);
            // marker：頂点ごとの描く先で型紙の並びをなめる（入れ子の marker も。計画と同じ歩き。C5・入れ子の marker）
            if op.kind == OP_MARKER {
                let mut vis = EstMarks {
                    tree: self,
                    open: &mut open,
                    fx: &mut efx,
                    q,
                    budget,
                    tot: &mut *tot,
                    et: &mut *et,
                    area,
                    outer,
                };
                self.walk_marks(op, &frame, &mut mbufs, &mut vis, est_budget)?;
                continue;
            }
            // filter の層（計画と同じ歩き。M4 の単位 D2）
            if op.kind == OP_FILTER_BEGIN {
                (area, frame) = self.est_fx_begin(op, &frame, area, &mut efx, &mut open, tot, budget)?;
                continue;
            }
            if op.kind == OP_FILTER_END {
                (area, frame) = self.est_fx_end(&frame, area, &mut efx, &mut open, tot, et, budget)?;
                continue;
            }
            // 要素を指す feImage の層（M4 の単位 E1c）
            if op.kind == OP_IMAGE_BEGIN {
                area = self.est_image_begin(op, area, &mut efx, &mut open, tot, budget)?;
                continue;
            }
            if op.kind == OP_IMAGE_END {
                area = self.est_image_end(area, &mut efx, &mut open, tot);
                continue;
            }
            let mut at = EstAt { frame, area, outer, active: active.as_slice(), ai, in_image: efx.in_image() };
            self.est_op(op, &mut at, &mut open, q, budget, tot, et)?;
            ai = at.ai;
        }
        drop((open, active, mbufs, efx));
        Ok(())
    }

    /// 見積もりの並びの 1 つ（描く木・タイルの中身・marker の中身で同じ。C5 で [`Tree::est_ops`] から分けた）。
    #[allow(clippy::too_many_arguments, reason = "見積もりの途中の置き場をまとめて渡す")]
    fn est_op(
        &self,
        op: &Op,
        st: &mut EstAt<'_>,
        open: &mut MVec<'_, EstLayer>,
        q: Quality,
        budget: &Budget<'_>,
        tot: &mut Totals,
        et: &mut EstTiles<'_>,
    ) -> Result<(), Error> {
        let groups = self.groups.as_slice();
        let nodes = self.nodes.as_slice();
        let (frame, area, outer) = (st.frame, st.area, st.outer);
        match op.kind {
            OP_PUSH => {
                return est_layer(GroupEvent::Open, op.a, groups, open, tot);
            }
            OP_POP => {
                return est_layer(GroupEvent::Close, op.a, groups, open, tot);
            }
            OP_PAINT | OP_CLIP_PAINT => {}
            _ => {
                est_effect(op, open, tot, st.active, &mut st.ai)?;
                // 描く枠が一様でない（タイルの中身・marker の中身・filter の局所の面の中）mask は、仕事ごと・頂点ごと・使いごとに
                // 足す（C4・C5・M4 の単位 D2b）
                if op.kind == OP_MASK_BEGIN && !frame.uniform {
                    tot.tile_masks = tot.tile_masks.saturating_add(1);
                    tot.plan_work = tot.plan_work.saturating_add(
                        cost::OP_STEP.saturating_mul(8).saturating_add(push_cost(size_of::<PlanMask>() as u64)),
                    );
                }
                return Ok(());
            }
        }
        let Some(n) = nodes.get(op.a as usize) else { return Ok(()) };
        tot.drawn = tot.drawn.saturating_add(1);
        let b = bound_node(self, n, &frame, area, q, budget)?;
        let t_node = drawable(n, &frame);
        // 局所の面の中身の箱（計画が払う：[`ink_box`]）
        if frame.ink {
            tot.plan_work = tot.plan_work.saturating_add(ink_work(n));
        }
        // 描く先（据えた clip の被覆の層は飛ばし、その矩形で切る。ADR-131）
        let under = op.kind == OP_PAINT && open.last().is_some_and(|l| l.active != 0);
        let (t, clip) = est_target(open.as_slice());
        if let Some(l) = t.and_then(|i| open.as_mut_slice().get_mut(i))
            && l.bpp == 0
        {
            l.union = l.union.union(&b.bbox.intersect(&l.limit).intersect(&clip));
        }
        // 項目の画素ごとの手間の回数（塗りは矩形の画素、細い線は置く回。ADR-183）
        let px_of = |side: usize| if side == 1 && b.hair { b.hair_puts } else { b.bbox.area() };
        if under {
            // 塗りと線は別の項目（どちらも被覆を掛ける）
            let fill = if n.flags & HAS_FILL != 0 { px_of(0) } else { 0 };
            let stroke = if n.flags & HAS_STROKE != 0 { px_of(1) } else { 0 };
            tot.render_work =
                tot.render_work.saturating_add(fill.saturating_add(stroke).saturating_mul(cost::CLIP_PIXEL));
        }
        // グラデーションの塗り：項目の箱の画素ごとに色を求める（clip の被覆は塗りを使わない。C3）
        if op.kind == OP_PAINT {
            for (side, flag) in [(0usize, HAS_FILL), (1, HAS_STROKE)] {
                let Some(rec) = paint_rec(self, n, side, flag) else { continue };
                tot.shaders = tot.shaders.saturating_add(1);
                tot.plan_work = tot.plan_work.saturating_add(SHADER_WORK);
                tot.render_work = tot.render_work.saturating_add(px_of(side).saturating_mul(shader_cost(
                    rec.kind,
                    u64::from(rec.stops[1]),
                    rec.linear_rgb != 0,
                )));
                // 画像：計画と同じ鍵で段を引くか足す（C7）
                if rec.kind == crate::tree::GRAD_IMAGE
                    && let Some(t) = t_node
                    && let Some(img) = self.images.as_slice().get(rec.stops[0] as usize)
                    && let Some(src) = image::src_of(rec, img)
                {
                    let m = image::src_matrix(&t, rec);
                    let nearest = rec.spread == crate::tree::IMAGE_PIXELATED;
                    // 描かない極小の画像は段を作らない（計画と同じ）。タイルの中の 3 線形は段を 2 つ引く
                    tot.plan_work = tot.plan_work.saturating_add(LEVEL_REQ_WORK);
                    let in_tile = image::tile_path(rec, outer.is_some(), st.in_image);
                    if let Some(pick) = image::level_pick(rec.stops[0], &src, &m, nearest, in_tile) {
                        for key in pick.keys() {
                            let n_levels = et.levels.len() as u64;
                            tot.plan_work = tot
                                .plan_work
                                .saturating_add(cost::search(n_levels))
                                .saturating_add(cost::copy(
                                    n_levels.saturating_mul(size_of::<(image::LevelKey, u32)>() as u64),
                                ))
                                .saturating_add(push_cost(size_of::<image::PlanLevel>() as u64));
                            if et.levels.get(key)?.is_none() {
                                let at = u32::try_from(n_levels).map_err(|_| budget.too_large())?;
                                et.levels.insert_first(*key, at)?;
                            }
                        }
                    }
                }
                // pattern：計画と同じ鍵でタイルを引くか足す（窓は節の箱から：計画の項目の箱を含む。C4）
                if rec.kind == crate::tree::GRAD_PATTERN
                    && let Some(t) = t_node
                    && let Some(grid) = tile::grid_of(rec, &t)
                {
                    let key = tile::TileKey::of(rec.stops[0], &grid);
                    tot.plan_work =
                        tot.plan_work.saturating_add(TILE_REQ_WORK).saturating_add(cost::search(et.tiles.len() as u64));
                    if outer.is_some() {
                        tot.tile_deps = tot.tile_deps.saturating_add(1);
                        tot.plan_work = tot.plan_work.saturating_add(push_cost(size_of::<tile::TileDep>() as u64));
                    }
                    let id = tile::ref_id(outer, op.a);
                    match et.keys.get(&key)?.copied() {
                        Some(k) => {
                            if let Some(x) = et.tiles.as_mut_slice().get_mut(k as usize) {
                                tile::add_ref(x, id, &b.bbox, &grid.inv);
                            }
                        }
                        None => {
                            let k = u32::try_from(et.tiles.len()).map_err(|_| budget.too_large())?;
                            // 計画の鍵の表に挿し込む（後ろを 1 つずらす。新しいタイルだけ）
                            tot.plan_work = tot.plan_work.saturating_add(cost::copy(
                                (et.tiles.len() as u64).saturating_mul(size_of::<(tile::TileKey, u32)>() as u64),
                            ));
                            et.tiles.push(tile::new_tile(&grid, rec.stops[0], id, &b.bbox))?;
                            et.keys.insert_first(key, k)?;
                            tot.tiles = tot.tiles.saturating_add(1);
                        }
                    }
                }
            }
        }
        tot.plan_work = tot.plan_work.saturating_add(b.plan_work);
        tot.edges = tot.edges.saturating_add(b.edges);
        tot.items = tot.items.saturating_add(b.items);
        tot.scratch_points = tot.scratch_points.max(b.scratch_points);
        tot.max_skips = tot.max_skips.max(b.max_skips);
        tot.render_work = tot.render_work.saturating_add(b.render_work);
        tot.region_self = tot.region_self.saturating_add(b.region_self);
        tot.max_item_edges = tot.max_item_edges.max(b.max_item_edges);
        tot.buffers |= b.buffers;
        // 破線の並び：解いて写す・奇数個なら 2 度並べる・型を作るときになめる（2 倍の長さまで）
        let nd = u64::from(n.dashes[1]).saturating_mul(2);
        tot.max_dashes = tot.max_dashes.max(nd);
        tot.plan_work =
            tot.plan_work.saturating_add(nd.saturating_mul(cost::OP_STEP.saturating_mul(3).saturating_add(POINT_WORK)));
        Ok(())
    }

    /// 計画の仕事 1 つの表示の並びをなめて、項目と辺と塗りを置き場に足す（描く木もタイルの中身も同じ。plan_in の積み上げの枠を
    /// 小さくするため分ける。C4）。
    #[inline(never)]
    fn plan_ops(
        &self,
        cx: &mut PlanCx<'_, '_>,
        job: &mut PlanJob<'_, '_>,
        caps: [usize; 4],
        q: Quality,
        b: &Budget<'_>,
    ) -> Result<(), Error> {
        // marker の歩きの置き場（見積もりの山の容量で仕事ごとに 1 度取る。C5・入れ子の marker）
        let mut mbufs =
            marks::MarkBufs::new(budget_ref(b), caps, self.templates.len(), !self.markers.is_empty(), self.fx_depth())?;
        for op in job.ops {
            b.spend(cost::OP_STEP)?;
            // marker：頂点ごとの描く先で型紙の並びをなめる（入れ子の marker も。見積もりと同じ歩き。C5・入れ子の marker）
            if op.kind == OP_MARKER {
                let mut vis = PlanMarks { tree: self, cx: &mut *cx, tile: job.tile, area: job.area, q, b };
                self.walk_marks(op, &job.frame, &mut mbufs, &mut vis, budget_ref(b))?;
                continue;
            }
            // filter の層（見積もりと同じ歩き。M4 の単位 D2）
            if op.kind == OP_FILTER_BEGIN {
                (job.area, job.frame) = self.plan_fx_begin(cx, op, &job.frame, job.area, job.tile.is_some(), b)?;
                continue;
            }
            if op.kind == OP_FILTER_END {
                (job.area, job.frame) = self.plan_fx_end(cx, &job.frame, job.area, b)?;
                continue;
            }
            // 要素を指す feImage の層（M4 の単位 E1c）
            if op.kind == OP_IMAGE_BEGIN {
                job.area = self.plan_image_begin(cx, op, job.area, b)?;
                continue;
            }
            if op.kind == OP_IMAGE_END {
                job.area = self.plan_image_end(cx, job.area)?;
                continue;
            }
            let mut st =
                PlanAt { frame: job.frame, area: job.area, tile: job.tile, active: job.active, ai: job.ai, ctx: None };
            self.plan_op(cx, &mut st, op, q, b)?;
            job.ai = st.ai;
        }
        Ok(())
    }

    /// 計画の並びの 1 つ（描く木・タイルの中身・marker の中身で同じ。C5 で [`Tree::plan_ops`] から分けた）。
    #[inline(never)]
    fn plan_op(
        &self,
        cx: &mut PlanCx<'_, '_>,
        st: &mut PlanAt<'_, '_>,
        op: &Op,
        q: Quality,
        b: &Budget<'_>,
    ) -> Result<(), Error> {
        let groups = self.groups.as_slice();
        let nodes = self.nodes.as_slice();
        match op.kind {
            OP_PUSH => {
                return plan_layer(GroupEvent::Open, op.a, groups, &mut *cx.items, &mut *cx.layers);
            }
            OP_POP => {
                return plan_layer(GroupEvent::Close, op.a, groups, &mut *cx.items, &mut *cx.layers);
            }
            OP_PAINT | OP_CLIP_PAINT => {}
            _ => {
                plan_effect(op, &mut *cx.items, &mut *cx.layers, st.active, &mut st.ai)?;
                // 描く枠が一様でない（タイルの中身・marker の中身・filter の局所の面の中）mask は描く先の座標系の領域で（番号を
                // 付け替える。C4・C5・M4 の単位 D2b）
                if op.kind == OP_MASK_BEGIN && !st.frame.uniform {
                    let at = u32::try_from(cx.masks.len()).map_err(|_| b.too_large())?;
                    cx.masks.push(plan_mask(self.masks.as_slice().get(op.a as usize), &st.frame, b)?)?;
                    if let Some(it) = cx.items.as_mut_slice().last_mut() {
                        it.edges[0] = at;
                    }
                }
                return Ok(());
            }
        }
        let paint_kind = if op.kind == OP_CLIP_PAINT { ITEM_CLIP_PAINT } else { ITEM_PAINT };
        // 据えた clip の下の塗り（描く段が画素ごとに被覆を掛ける。ADR-131）
        let under = op.kind == OP_PAINT && cx.layers.last().is_some_and(|l| l.effect == 2);
        let Some(n) = nodes.get(op.a as usize) else { return Ok(()) };
        let Some(t) = drawable(n, &st.frame) else { return Ok(()) };
        // 局所の面の中身の箱（要る範囲の外の節も入る。見積もりと同じに払う）
        if st.frame.ink {
            let ink = ink_box(n, self.path(n), &t, &st.frame.base_map, b)?;
            let at = plan_target(cx.layers.as_slice()).0;
            if let Some(l) = at.and_then(|i| cx.layers.as_mut_slice().get_mut(i))
                && l.effect == 0
            {
                l.ink = l.ink.union(&ink);
            }
        }
        let mode = stroke_mode(n, &t, &st.frame);
        if off_need(n, &t, &mode, q, &st.frame, st.area.need) {
            return Ok(());
        }
        let order: [u8; 2] = if n.flags & STROKE_FIRST != 0 { [HAS_STROKE, HAS_FILL] } else { [HAS_FILL, HAS_STROKE] };
        // paint-order の間に marker を描く塗りは、前の部分か後の部分だけ（C5）
        let parts: &[u8] = match op.mode {
            PAINT_FIRST => order.get(..1).unwrap_or(&[]),
            PAINT_SECOND => order.get(1..).unwrap_or(&[]),
            _ => &order,
        };
        for &what in parts {
            let start = cx.edges.len();
            let side = usize::from(what == HAS_STROKE);
            // marker の中身の文脈の塗り：付けた要素の色（α は自分の不透明度を掛ける）か、currentColor なら自分の色（C5）
            let Some(base) = context_color(n, side, st.ctx) else { continue };
            // 細い線の項目（ADR-183）
            let hair = what == HAS_STROKE && mode.hair;
            let color = if what == HAS_FILL {
                base
            } else if hair {
                [base[0], base[1], base[2], hair_alpha(base[3], mode.alpha)]
            } else {
                [base[0], base[1], base[2], base[3] * mode.alpha]
            };
            if n.flags & what == 0 || color[3].is_nan() || color[3] <= 0.0 {
                continue;
            }
            if what == HAS_FILL {
                fill_edges(self.path(n), &t, q, &mut *cx.poly, &mut *cx.edges, b)?;
            } else {
                if n.stroke_width.is_nan() || n.stroke_width <= 0.0 {
                    continue;
                }
                let parts = StrokeParts {
                    poly: &mut *cx.poly,
                    scratch: &mut *cx.scratch,
                    dashbuf: &mut *cx.dashbuf,
                    devbuf: &mut *cx.devbuf,
                    head: &mut *cx.head,
                    dash_scaled: &mut *cx.dash_scaled,
                    need: st.area.need,
                    grid: st.frame.hair_grid(st.area),
                };
                stroke_edges(self, n, &t, &mode, q, parts, &mut *cx.edges, b)?;
            }
            let end = cx.edges.len();
            if end == start {
                continue;
            }
            // 項目の画素の矩形は辺の固定小数の端から（点の浮動小数から求めると、見積もりの節の箱と丸めが 1 ulp ずれて
            // 1 画素はみ出しうる。単位 2 の 3 回目のレビュー）。細い線は区間ごとの画素の届く矩形の和（ADR-183）
            let all = cx.edges.as_slice().get(start..end).unwrap_or(&[]);
            let (raw, max_dy) = if hair { crate::raster::hair::hair_edges_box(all, b)? } else { edges_box(all, b)? };
            let bbox = raw.intersect(&st.area.need);
            let slice = cx.edges.as_mut_slice().get_mut(start..end).unwrap_or(&mut []);
            stable_sort(b, slice, |x, y| x.y0 < y.y0)?;
            // 範囲の見積もりの行とセルの上限（辺ごと。項目の矩形の中の行だけ。払う）。細い線は回る列の数（ADR-183）
            let (mut cells, mut rows, mut crossings) = (0u64, 0u64, 0u64);
            for e in cx.edges.as_slice().get(start..end).unwrap_or(&[]) {
                if hair {
                    b.spend(HAIR_SEGMENT)?;
                    cells = cells.saturating_add(crate::raster::hair::hair_steps(e, &bbox));
                    continue;
                }
                b.spend(cost::OP_STEP)?;
                let (r, c, x) = item_bounds(e, &bbox);
                cells = cells.saturating_add(c);
                rows = rows.saturating_add(r);
                crossings = crossings.saturating_add(x);
            }
            let count = end.saturating_sub(start) as u64;
            *cx.max_item = (*cx.max_item).max(count);
            let aa = u8::from(n.flags & CRISP == 0);
            let rule = if hair { RULE_HAIR } else { u8::from(what == HAS_FILL && n.flags & EVEN_ODD != 0) };
            // グラデーションの塗り：描く座標からグラデーションの座標へ戻す変形（clip の被覆は塗りを使わない。C3）
            let shader = match paint_rec(self, n, side, what).filter(|_| paint_kind == ITEM_PAINT) {
                Some(rec) if rec.kind == crate::tree::GRAD_IMAGE => {
                    let lv = LevelParts { levels: &mut *cx.levels, keys: &mut *cx.level_keys };
                    // 歩みの左は項目の箱の左と格子の左の大きい方（要る範囲に依らない。ADR-204）
                    let span = image_span(self, n, &t, raw.x0.max(st.area.grid.x0), cx.image_rows);
                    let in_tile = image::tile_path(rec, st.tile.is_some(), cx.fx.in_image());
                    match push_image(self, rec, &t, color[3], (span, in_tile), lv, &mut *cx.shaders, b)? {
                        Some(at) => at,
                        None => {
                            cx.edges.truncate(start);
                            continue;
                        }
                    }
                }
                Some(rec) if rec.kind == crate::tree::GRAD_PATTERN => {
                    let req = TileReq { rec, t: &t, alpha: color[3], bbox, outer: st.tile, node: op.a };
                    match push_pattern(req, &mut *cx.tiles, &mut *cx.keys, &mut *cx.deps, &mut *cx.shaders, b)? {
                        Some(at) => at,
                        None => {
                            cx.edges.truncate(start);
                            continue;
                        }
                    }
                }
                Some(rec) => match push_shader(rec, &t, color[3], &mut *cx.shaders, b)? {
                    Some(at) => at,
                    None => {
                        // 使わない辺を残さない
                        cx.edges.truncate(start);
                        continue;
                    }
                },
                None => NO_SHADER,
            };
            // 辺の番号は u32 に入る（入らなければ上限を上げすぎた：黙って違う絵にしない。単位 2 のレビュー）
            let too_many = || Error::limit(Resource::Memory, u64::MAX, u64::from(u32::MAX), Stage::Plan);
            cx.items.push(DrawItem {
                edges: [u32::try_from(start).map_err(|_| too_many())?, u32::try_from(count).map_err(|_| too_many())?],
                bbox: [bbox.x0, bbox.y0, bbox.x1, bbox.y1],
                cells,
                edge_rows: rows,
                crossings,
                color: crate::paint::premultiply(color),
                rule,
                aa,
                kind: paint_kind,
                under_clip: u8::from(under),
                max_dy,
                shader,
            })?;
            // 開いた群の層の矩形に足す（clip・mask の層の矩形は決まっている。据えた clip の被覆の層は飛ばし、その矩形で
            // 切る。ADR-131）
            let (t, clip) = plan_target(cx.layers.as_slice());
            if let Some(l) = t.and_then(|i| cx.layers.as_mut_slice().get_mut(i))
                && l.effect == 0
            {
                l.union = l.union.union(&bbox.intersect(&l.limit).intersect(&clip));
            }
        }
        Ok(())
    }

    /// 計画の本体（`budget` は見積もりを上限にしたもの。`main` は描く木の描く先の箱で、見積もり（[`Tree::estimate_body`]）と
    /// 同じもの：公開の道はキャンバスの全体。ADR-204）。
    pub(crate) fn plan_in(
        &self,
        budget: &Budget<'_>,
        px: PixelSize,
        main: &Area,
        tot: Totals,
        opts: &RenderOptions,
        q: Quality,
    ) -> Result<Plan, Error> {
        let b = budget_ref(budget);
        let cap = |n: u64| usize::try_from(n).map_err(|_| b.too_large());
        let mut edges: MVec<'_, Edge> = MVec::with_capacity(b, cap(tot.edges)?)?;
        let mut items: MVec<'_, DrawItem> = MVec::with_capacity(b, cap(tot.items)?)?;
        // グラデーション（C3）：木の stop の写しと linearRGB の成分、項目ごとの塗り
        let stops = plan_stops(self, b)?;
        let mut shaders: MVec<'_, crate::paint::grad::Shader> = MVec::with_capacity(b, cap(tot.shaders)?)?;
        let sp = cap(tot.scratch_points)?;
        // 置き場は見積もりと同じ印で、要るものだけ取る
        let need = |bit: u8| tot.buffers & bit != 0;
        let buf = |on: bool| if on { PolyBuf::with_capacity(b, sp) } else { Ok(PolyBuf::new(b)) };
        let mut poly = PolyBuf::with_capacity(b, sp)?;
        poly.skips = MVec::with_capacity(b, cap(tot.max_skips)?)?;
        let mut scratch = buf(need(BUF_STROKE))?;
        let mut dashbuf = buf(need(BUF_DASH))?;
        let mut devbuf = buf(need(BUF_DEVICE))?;
        let mut head = buf(need(BUF_DASH))?;
        let mut dash_scaled: MVec<'_, f64> = MVec::with_capacity(b, cap(tot.max_dashes)?)?;
        let mut max_item = 0u64;
        let mut layers: MVec<'_, PlanLayer> = MVec::with_capacity(b, self.group_depth as usize)?;
        // pattern のタイル（C4）：鍵の表・タイル・依存の辺。mask は描く木の分を前もって作り、タイルの中身の分を仕事ごとに足す
        let mut tiles: MVec<'_, tile::PlanTile> = MVec::with_capacity(b, cap(tot.tiles)?)?;
        let mut keys: SortedMap<'_, tile::TileKey, u32> = SortedMap::with_capacity(b, cap(tot.tiles)?)?;
        let mut deps: MVec<'_, tile::TileDep> = MVec::with_capacity(b, cap(tot.tile_deps)?)?;
        let mut masks = plan_masks(self, opts.scale, cap(tot.tile_masks)?, b)?;
        // 画像の段と鍵（C7。容量は見積もりの鍵の数：計画の段はその内）
        let (mut levels, mut level_keys) = level_tables(b, tot.levels)?;
        // filter の表と一時の置き場（見積もりの数の容量。M4 の単位 D2）
        let mut pfx = fx::PlanFx::empty(b);
        pfx.reserve(&tot, self.group_depth as usize)?;
        let mut main_items = 0u32;
        // 仕事：0 番は描く木（キャンバス）、k 番はタイル k − 1（型紙の中身の並びを格子に）。タイルの仕事の中の pattern は新しい
        // タイルを足す（入れ子。参照の輪は木を作る段が取り除いたので、仕事は尽きる）
        {
            let mut cx = PlanCx {
                items: &mut items,
                edges: &mut edges,
                layers: &mut layers,
                shaders: &mut shaders,
                masks: &mut masks,
                tiles: &mut tiles,
                keys: &mut keys,
                deps: &mut deps,
                levels: &mut levels,
                level_keys: &mut level_keys,
                poly: &mut poly,
                scratch: &mut scratch,
                dashbuf: &mut dashbuf,
                devbuf: &mut devbuf,
                head: &mut head,
                dash_scaled: &mut dash_scaled,
                max_item: &mut max_item,
                fx: &mut pfx,
                image_rows: main.hull_rows(),
            };
            let mut job = 0usize;
            while self.plan_job(&mut cx, job, main, &tot, opts, q, b, &mut main_items)? {
                job = job.saturating_add(1);
            }
        }
        // 1 つずつ捨てる（組にすると積み上げの枠に組の写しが乗る）
        drop(poly);
        drop(scratch);
        drop(dashbuf);
        drop(devbuf);
        drop(head);
        drop(dash_scaled);
        drop(layers);
        drop(keys);
        drop(level_keys);
        // 上限の容量で取った置き場を、使った長さに詰めて写す（計画が持ち続ける量を実際の量にする。単位 2 のレビュー）
        let exact = |v: MVec<'_, Edge>| -> Result<Frozen<Edge>, Error> {
            let mut e: MVec<'_, Edge> = MVec::with_capacity(b, v.len())?;
            e.append_slice(v.as_slice())?;
            Ok(e.freeze())
        };
        let edges = exact(edges)?;
        let parts =
            PlanParts { items, edges, max_item, shaders, stops, masks, main_items, tiles, deps, levels, fx: pfx };
        self.finish_plan(parts, px, opts, b)
    }

    /// 計画の仕事 `job` 1 つ（0 番は描く木、k 番はタイル k − 1）。仕事がなければ偽（計画の本体の積み上げの枠を小さくするため
    /// 分ける。M4 の単位 D2）。
    #[inline(never)]
    #[allow(clippy::too_many_arguments, reason = "計画の途中の置き場をまとめて渡す")]
    fn plan_job(
        &self,
        cx: &mut PlanCx<'_, '_>,
        job: usize,
        main: &Area,
        tot: &Totals,
        opts: &RenderOptions,
        q: Quality,
        b: &Budget<'_>,
        main_items: &mut u32,
    ) -> Result<bool, Error> {
        b.spend(cost::OP_STEP)?;
        let ops_all = self.ops.as_slice();
        let (job_ops, frame, area, tile_i) = if job == 0 {
            (ops_all.get(..self.main_ops as usize).unwrap_or(&[]), DrawFrame::canvas(opts.scale), *main, None)
        } else {
            let Some(t) = cx.tiles.as_slice().get(job.saturating_sub(1)).copied() else { return Ok(false) };
            let range = self
                .templates
                .as_slice()
                .get(t.template as usize)
                .map_or(0..0, |tp| (tp.ops[0] as usize)..(tp.ops[0] as usize).saturating_add(tp.ops[1] as usize));
            let grid = PixelBox { x0: 0, y0: 0, x1: i64::from(t.w), y1: i64::from(t.h) };
            (ops_all.get(range).unwrap_or(&[]), DrawFrame::tile(t.g), Area::whole(grid), Some(job.saturating_sub(1)))
        };
        let root = job == 0 && root_layer(self);
        // 据える clip の被覆の矩形の元（見積もりと同じに前もってなめる。ADR-131）
        let active = active_rects(job_ops, self, &frame, area.need, budget_ref(b))?;
        let item_start = u32::try_from(cx.items.len()).map_err(|_| b.too_large())?;
        // 根の層は描く木の要る範囲の全体（キャンバス）
        if root {
            cx.items.push(layer_item(ITEM_PUSH, main.need, 255, 0))?;
        }
        cx.image_rows = main.hull_rows();
        let mut pj = PlanJob { ops: job_ops, frame, area, tile: tile_i, active: active.as_slice(), ai: 0 };
        self.plan_ops(cx, &mut pj, mark_caps(tot, b)?, q, b)?;
        if root {
            cx.items.push(layer_item(ITEM_POP, main.need, 255, 0))?;
        }
        drop(active);
        let item_end = u32::try_from(cx.items.len()).map_err(|_| b.too_large())?;
        match tile_i.and_then(|i| cx.tiles.as_mut_slice().get_mut(i)) {
            Some(t) => t.items = [item_start, item_end.saturating_sub(item_start)],
            None => *main_items = item_end,
        }
        Ok(true)
    }

    /// 計画を閉じる（mask の変形を求め、表を詰める。積み上げの枠を小さくするため分ける）。
    #[inline(never)]
    fn finish_plan(
        &self,
        parts: PlanParts<'_>,
        px: PixelSize,
        opts: &RenderOptions,
        b: &Budget<'_>,
    ) -> Result<Plan, Error> {
        let PlanParts { items, edges, max_item, shaders, stops, masks, main_items, tiles, deps, levels, fx } = parts;
        let fx = fx.finish();
        let (levels, level_px) = self.build_levels(levels, b)?;
        // タイルを描く順（内のタイルが先）と、窓の画素の置き場の位置（描く順に足す。画素は描く段の口が描く。C4）
        let mut tiles = tiles;
        let order = tile::order(tiles.len(), deps.as_slice(), b)?;
        drop(deps);
        let mut total = 0u64;
        for &k in order.as_slice() {
            b.spend(cost::OP_STEP)?;
            if let Some(t) = tiles.as_mut_slice().get_mut(k as usize) {
                t.px = total;
                total = total.saturating_add(t.bytes());
            }
        }
        Ok(Plan {
            width: px.width,
            height: px.height,
            items: items.freeze(),
            edges,
            max_item_edges: max_item,
            limits: opts.limits,
            background: crate::paint::premultiply(self.background),
            masks: masks.freeze(),
            shaders: shaders.freeze(),
            stops: stops.freeze(),
            main_items,
            tiles: tiles.freeze(),
            tile_px: MVec::new(b).freeze(),
            tile_order: order.freeze(),
            levels,
            level_px,
            filters: fx.filters,
            fprims: fx.prims,
            finputs: fx.inputs,
            fcolors: fx.colors,
            fkernels: fx.kernels,
            max_fprims: fx.max_prims,
            filter_depth: fx.depth,
        })
    }

    /// 画像の段の画素を作る（段の表の順に置き場に詰める。段 0 は木の画像の写し、ほかは前もって縮める。C7）。
    #[inline(never)]
    fn build_levels(
        &self,
        mut levels: MVec<'_, image::PlanLevel>,
        b: &Budget<'_>,
    ) -> Result<(Frozen<image::PlanLevel>, Frozen<u8>), Error> {
        let b = budget_ref(b);
        let mut total = 0u64;
        for l in levels.as_mut_slice() {
            b.spend(cost::OP_STEP)?;
            l.off = total;
            total = total.saturating_add(u64::from(l.w).saturating_mul(u64::from(l.h)).saturating_mul(4));
        }
        let mut px: MVec<'_, u8> = MVec::with_capacity(b, usize::try_from(total).map_err(|_| b.too_large())?)?;
        px.resize_to(px.capacity(), 0)?;
        let src = self.image_px.as_slice();
        for l in levels.as_slice() {
            b.spend(cost::OP_STEP)?;
            let Some(img) = self.images.as_slice().get(l.image as usize) else { continue };
            let s0 = usize::try_from(img.off).unwrap_or(usize::MAX);
            let n0 = usize::try_from(u64::from(img.w).saturating_mul(u64::from(img.h)).saturating_mul(4)).unwrap_or(0);
            let Some(s) = src.get(s0..s0.saturating_add(n0)) else { continue };
            let o0 = usize::try_from(l.off).unwrap_or(usize::MAX);
            let n = usize::try_from(u64::from(l.w).saturating_mul(u64::from(l.h)).saturating_mul(4)).unwrap_or(0);
            let Some(out) = px.as_mut_slice().get_mut(o0..o0.saturating_add(n)) else { continue };
            image::build(s, img, &l.key(), out, b)?;
        }
        Ok((levels.freeze(), px.freeze()))
    }
}

/// 計画の仕事をなめる間の置き場（[`Tree::plan_ops`]）。
struct PlanCx<'a, 'b> {
    items: &'a mut MVec<'b, DrawItem>,
    edges: &'a mut MVec<'b, Edge>,
    layers: &'a mut MVec<'b, PlanLayer>,
    shaders: &'a mut MVec<'b, crate::paint::grad::Shader>,
    masks: &'a mut MVec<'b, PlanMask>,
    tiles: &'a mut MVec<'b, tile::PlanTile>,
    keys: &'a mut SortedMap<'b, tile::TileKey, u32>,
    deps: &'a mut MVec<'b, tile::TileDep>,
    /// 画像の段と鍵（C7）
    levels: &'a mut MVec<'b, image::PlanLevel>,
    level_keys: &'a mut SortedMap<'b, image::LevelKey, u32>,
    poly: &'a mut PolyBuf<'b>,
    scratch: &'a mut PolyBuf<'b>,
    dashbuf: &'a mut PolyBuf<'b>,
    devbuf: &'a mut PolyBuf<'b>,
    head: &'a mut PolyBuf<'b>,
    dash_scaled: &'a mut MVec<'b, f64>,
    max_item: &'a mut u64,
    /// filter の表と一時の置き場（M4 の単位 D2）
    fx: &'a mut fx::PlanFx<'b>,
    /// 画像の 1 つの行に収まる矩形の見分けで矩形を切る上と下（画素。描く木の格子（キャンバス）と要る範囲の外接の上と下：
    /// 公開の道はキャンバスの上と下。範囲に依らない。pattern のタイルの仕事も同じ値：前からの形。C7・ADR-204）。M4 の単位 D2
    /// は filter の層を開くとき、その層の要る範囲との外接に広げる（filter の層だけの積み上げ）
    image_rows: [i64; 2],
}

/// 計画の並びの 1 つを描く所（描く先の座標系と箱・外のタイル・据える clip の矩形とその位置・marker の中身なら付けた記録。C5）。
struct PlanAt<'p, 'u> {
    frame: DrawFrame,
    area: Area,
    tile: Option<usize>,
    active: &'p [PixelBox],
    ai: usize,
    ctx: Option<&'u crate::tree::MarkerUse>,
}

/// 節の塗りか線（`side`）の色（乗算しない。不透明度を掛けたもの）。marker の中身の文脈の塗りは付けた要素の色に自分の不透明度を
/// 掛け、currentColor なら自分の色。文脈の塗りがない・グラデーションなどなら塗らない（None。C5）。
fn context_color(n: &PathNode, side: usize, ctx: Option<&crate::tree::MarkerUse>) -> Option<[f64; 4]> {
    use crate::tree::{CTX_COLOR, CTX_CURRENT, CTX_FILL, CTX_STROKE};
    let own = if side == 0 { n.fill } else { n.stroke };
    let p = n.paints.get(side).copied().unwrap_or(crate::tree::NO_PAINT);
    if p != CTX_FILL && p != CTX_STROKE {
        return Some(own);
    }
    let u = ctx?;
    let cs = usize::from(p == CTX_STROKE);
    match u.ctx_kind.get(cs).copied() {
        Some(CTX_COLOR) => {
            let c = if cs == 0 { u.ctx_fill } else { u.ctx_stroke };
            Some([c[0], c[1], c[2], c[3] * n.ctx_opacity.get(side).copied().unwrap_or(0.0)])
        }
        Some(CTX_CURRENT) => Some(own),
        _ => None,
    }
}

/// 計画の仕事 1 つ（表示の並びの範囲・描く先の座標系と箱・外のタイル・据える clip の矩形とその位置）。
struct PlanJob<'a, 'p> {
    ops: &'a [Op],
    frame: DrawFrame,
    /// 今の描く先の箱（filter の層の中は中身の要る範囲。M4 の単位 D2）
    area: Area,
    tile: Option<usize>,
    active: &'p [PixelBox],
    ai: usize,
}

/// 計画の終わりに渡す表（[`Tree::finish_plan`]）。
struct PlanParts<'b> {
    items: MVec<'b, DrawItem>,
    edges: Frozen<Edge>,
    max_item: u64,
    shaders: MVec<'b, crate::paint::grad::Shader>,
    stops: MVec<'b, crate::paint::grad::PlanStop>,
    masks: MVec<'b, PlanMask>,
    main_items: u32,
    tiles: MVec<'b, tile::PlanTile>,
    deps: MVec<'b, tile::TileDep>,
    levels: MVec<'b, image::PlanLevel>,
    fx: fx::PlanFx<'b>,
}

/// 描く木の mask（描く座標系の画素の中心を領域の座標系へ戻す変形。ADR-123）。タイルの中身の mask の分（`extra`）の容量も取る。
#[inline(never)]
fn plan_masks<'b>(tree: &Tree, scale: f64, extra: usize, b: &'b Budget<'b>) -> Result<MVec<'b, PlanMask>, Error> {
    let mut masks: MVec<'b, PlanMask> = MVec::with_capacity(b, tree.masks.len().saturating_add(extra))?;
    let frame = DrawFrame::canvas(scale);
    for m in tree.masks.as_slice() {
        masks.push(plan_mask(Some(m), &frame, b)?)?;
    }
    Ok(masks)
}

/// mask 1 つ（`f` の描く先の座標系で。引けなければ使わない印）。
#[inline(never)]
fn plan_mask(m: Option<&crate::tree::MaskInfo>, f: &DrawFrame, b: &Budget<'_>) -> Result<PlanMask, Error> {
    b.spend(cost::OP_STEP.saturating_mul(8))?;
    let Some(m) = m else {
        return Ok(PlanMask { inv: Transform::IDENTITY, rect: crate::geom::Rect::EMPTY, alpha: 0, ok: 0, pad: [0; 6] });
    };
    let inv = f.place(&m.transform).invert();
    Ok(PlanMask {
        inv: inv.unwrap_or(Transform::IDENTITY),
        rect: m.rect,
        alpha: m.alpha,
        ok: u8::from(inv.is_some()),
        pad: [0; 6],
    })
}

/// pattern の塗りの項目 1 つ（節の塗り・描く変形・節の α・項目の画素の箱・外のタイル）。
struct TileReq<'a> {
    rec: &'a crate::tree::PaintRec,
    t: &'a Transform,
    alpha: f64,
    bbox: PixelBox,
    outer: Option<usize>,
    node: u32,
}

/// pattern の塗りのタイルを引くか足し（窓と参照の数と依存の辺を記す）、塗りを表に積む（描けない形は None：項目を作らない）。
#[inline(never)]
fn push_pattern(
    req: TileReq<'_>,
    tiles: &mut MVec<'_, tile::PlanTile>,
    keys: &mut SortedMap<'_, tile::TileKey, u32>,
    deps: &mut MVec<'_, tile::TileDep>,
    shaders: &mut MVec<'_, crate::paint::grad::Shader>,
    b: &Budget<'_>,
) -> Result<Option<u32>, Error> {
    b.spend(TILE_REQ_WORK)?;
    let Some(grid) = tile::grid_of(req.rec, req.t) else { return Ok(None) };
    let key = tile::TileKey::of(req.rec.stops[0], &grid);
    let id = tile::ref_id(req.outer, req.node);
    let k = match keys.get(&key)?.copied() {
        Some(k) => {
            if let Some(t) = tiles.as_mut_slice().get_mut(k as usize) {
                tile::add_ref(t, id, &req.bbox, &grid.inv);
            }
            k
        }
        None => {
            let k = u32::try_from(tiles.len()).map_err(|_| b.too_large())?;
            tiles.push(tile::new_tile(&grid, req.rec.stops[0], id, &req.bbox))?;
            keys.insert_first(key, k)?;
            k
        }
    };
    if let Some(o) = req.outer {
        deps.push(tile::TileDep { outer: u32::try_from(o).map_err(|_| b.too_large())?, inner: k })?;
    }
    let fo = crate::math::clamp(req.rec.opacity, 0.0, 1.0);
    let opacity = if fo > 0.0 { crate::math::clamp(req.alpha / fo, 0.0, 1.0) } else { 0.0 };
    let at = u32::try_from(shaders.len()).map_err(|_| b.too_large())?;
    shaders.push(crate::paint::grad::Shader {
        inv: grid.inv,
        geom: [0.0; 6],
        stops: [k, 0],
        kind: crate::tree::GRAD_PATTERN,
        spread: 0,
        linear_rgb: 0,
        alpha8: opacity8(fo),
        pad: [0; 4],
        opacity,
    })?;
    Ok(Some(at))
}

/// pattern の塗りの項目 1 つの手間（格子を求めて鍵を引くか足し、依存の辺と塗りを積む）。鍵の表の挿し込みはタイルの数ぶん
/// ずらしうるので、見積もりがタイルの数で足す。
const TILE_REQ_WORK: u64 = cost::OP_STEP * 24 + cost::copy(SHADER_BYTES) + push_cost(SHADER_BYTES);

/// 画像の段の表と鍵の表（容量 `n`。計画の積み上げの枠を小さくするため分ける。C7）。
#[inline(never)]
#[allow(clippy::type_complexity, reason = "段の表と鍵の表")]
fn level_tables<'b>(
    b: &'b Budget<'b>,
    n: u64,
) -> Result<(MVec<'b, image::PlanLevel>, SortedMap<'b, image::LevelKey, u32>), Error> {
    let n = usize::try_from(n).map_err(|_| b.too_large())?;
    Ok((MVec::with_capacity(b, n)?, SortedMap::with_capacity(b, n)?))
}

/// 画像の節の歩みの列（項目の箱の左と、描く画素に写した矩形の全部覆われた列と行の範囲。範囲に依らない。C7）。軸に沿う形は
/// Chrome（Skia）と同じに、矩形の角を f32 で写し（`f32(f32(倍率 × x) ＋ 移動)`）、16.16 を経て 24.8 に丸めた縁から、全部覆われた
/// 列と行を決める（左と上は切り上げ、右と下は切り捨て。整数から 1/512 未満の縁は整数の縁。C7 の 5 回目のレビュー）。
fn image_span(tree: &Tree, n: &PathNode, t: &Transform, left: i64, clip_rows: [i64; 2]) -> image::StepSpan {
    let p = tree.path(n);
    let f32r = |v: f64| f64::from(v as f32);
    // 軸に沿うかは描く変形の項を f32 に丸めて決める（`image::src_matrix` と同じ。`image::shader` は写しの行列の項で決めるので、
    // 下へあふれる極小の項では違いうる）
    let axis = f32r(t.b) == 0.0 && f32r(t.c) == 0.0;
    let (mut x0, mut x1) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut it = p.coords.iter();
    while let (Some(&x), Some(&y)) = (it.next(), it.next()) {
        let q = if axis {
            Point::new(f32r(f32r(f32r(t.a) * f32r(x)) + f32r(t.e)), f32r(f32r(f32r(t.d) * f32r(y)) + f32r(t.f)))
        } else {
            t.apply(Point::new(x, y))
        };
        x0 = crate::math::min(x0, q.x);
        x1 = crate::math::max(x1, q.x);
        y0 = crate::math::min(y0, q.y);
        y1 = crate::math::max(y1, q.y);
    }
    // 24.8 の固定小数の縁（16.16 は 0 に向けて切り、0x80 を足して 8 ビット右へ。Skia は先に矩形をラスターのタイルの clip と
    // 交わらせるので飽和しない：i32 に飽和させず、キャンバスの辺の上限より十分外の ±2³¹ に切ってから i64 で求める。C7 の
    // 6 回目のレビュー）
    let dot8 = |v: f64| -> i64 {
        let fx = (crate::math::clamp(v, -2_147_483_648.0, 2_147_483_648.0) * 65536.0).trunc() as i64;
        fx.saturating_add(0x80).wrapping_shr(8)
    };
    let span = |a: f64, b: f64| -> Option<[i64; 2]> {
        (a.is_finite() && b.is_finite())
            .then(|| [dot8(a).saturating_add(0xFF).wrapping_shr(8), dot8(b).wrapping_shr(8)])
    };
    let full = span(x0, x1).unwrap_or([left, left]);
    // 上と下が 1 つの行に収まる矩形（24.8 で上の行 = (下 − 1) の行。高さがちょうど 1 で上が整数の形を含む）は、Skia は縁の行と
    // 同じに描く（全部覆われた行はない）。Skia は先に矩形を clip と交わらせるので、`clip_rows`（描く木の格子と要る範囲の
    // 外接の上と下：公開の道はキャンバス）で切ってから見分ける（範囲に依らない箱。要る範囲 ⊆ 格子なら格子の上と下で、前の
    // 値のまま。C7 の 7 回目のレビュー・ADR-204）
    let (top, bottom) = (clip_rows[0].saturating_mul(256), clip_rows[1].saturating_mul(256));
    let rows = match (y0.is_finite() && y1.is_finite())
        .then(|| (dot8(y0).max(top).min(bottom), dot8(y1).max(top).min(bottom)))
    {
        Some((t8, b8)) if t8.wrapping_shr(8) == b8.saturating_sub(1).wrapping_shr(8) => [0, 0],
        Some(_) => span(y0, y1).unwrap_or([0, 0]),
        None => [0, 0],
    };
    image::StepSpan { left, full, rows }
}

/// 画像の段の表と鍵（[`push_image`]）。
struct LevelParts<'a, 'b> {
    levels: &'a mut MVec<'b, image::PlanLevel>,
    keys: &'a mut SortedMap<'b, image::LevelKey, u32>,
}

/// 画像の塗りの項目（段を選んで引くか足し、塗りを積む。`t` は節の座標 → 描く画素、`alpha` は節の α（畳んだ不透明度）、
/// `at` は歩みの列（[`image::StepSpan`]）と pattern のタイルの中か。描くものがなければ None。C7）。
#[allow(clippy::too_many_arguments, reason = "段の表と塗りの表")]
fn push_image(
    tree: &Tree,
    rec: &crate::tree::PaintRec,
    t: &Transform,
    alpha: f64,
    at: (image::StepSpan, bool),
    lv: LevelParts<'_, '_>,
    shaders: &mut MVec<'_, crate::paint::grad::Shader>,
    b: &Budget<'_>,
) -> Result<Option<u32>, Error> {
    b.spend(LEVEL_REQ_WORK)?;
    let Some(img) = tree.images.as_slice().get(rec.stops[0] as usize) else { return Ok(None) };
    let Some(src) = image::src_of(rec, img) else { return Ok(None) };
    let m = image::src_matrix(t, rec);
    if !m.finite() {
        return Ok(None);
    }
    let nearest = rec.spread == crate::tree::IMAGE_PIXELATED;
    // 描く大きさが丸めて 0 なら描かない（Chrome と同じ。C7 の 3 回目のレビュー）
    let Some(pick) = image::level_pick(rec.stops[0], &src, &m, nearest, at.1) else { return Ok(None) };
    let Some(first) = pick.keys().first().copied() else { return Ok(None) };
    let (w, h) = first.dims();
    let fo = crate::math::clamp(rec.opacity, 0.0, 1.0);
    let opacity = if fo > 0.0 { crate::math::clamp(alpha / fo, 0.0, 1.0) } else { 0.0 };
    // 項目を先に作り（逆にできなければ段を作らない）、段の表の番号はあとで入れる（3 線形は 2 つ。1 つなら同じ番号）
    let Some(mut sh) = image::shader(&m, &src, (w, h, pick.t), nearest, at.1, at.0, opacity) else { return Ok(None) };
    for (j, key) in pick.keys().iter().enumerate() {
        let li = match lv.keys.get(key)?.copied() {
            Some(i) => i,
            None => {
                let i = u32::try_from(lv.levels.len()).map_err(|_| b.too_large())?;
                let (kw, kh) = key.dims();
                lv.levels.push(image::PlanLevel {
                    off: 0,
                    w: kw,
                    h: kh,
                    image: rec.stops[0],
                    k: key.k,
                    src,
                    skia: key.skia,
                })?;
                lv.keys.insert_first(*key, i)?;
                i
            }
        };
        if j == 0 {
            sh.stops = [li, li];
        } else if let Some(x) = sh.stops.get_mut(1) {
            *x = li;
        }
    }
    let at = u32::try_from(shaders.len()).map_err(|_| b.too_large())?;
    shaders.push(sh)?;
    Ok(Some(at))
}

/// 節の塗りか線のグラデーション（塗るときだけ。単色なら None）。
fn paint_rec<'a>(tree: &'a Tree, n: &PathNode, side: usize, flag: u8) -> Option<&'a crate::tree::PaintRec> {
    if n.flags & flag == 0 {
        return None;
    }
    let i = n.paints.get(side).copied().filter(|&i| i != crate::tree::NO_PAINT)?;
    tree.paints.as_slice().get(i as usize)
}

/// 木の stop を計画に写す（linearRGB の成分を求める。計画の積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn plan_stops<'b>(tree: &Tree, b: &'b Budget<'b>) -> Result<MVec<'b, crate::paint::grad::PlanStop>, Error> {
    let mut stops: MVec<'b, crate::paint::grad::PlanStop> = MVec::with_capacity(b, tree.stops.len())?;
    for s in tree.stops.as_slice() {
        b.spend(cost::OP_STEP.saturating_add(cost::POW.saturating_mul(3)))?;
        let lin = |v: f64| crate::tree::paint::to_linear(v);
        stops.push(crate::paint::grad::PlanStop {
            offset: s.offset,
            color: s.color,
            lin: [lin(s.color[0]), lin(s.color[1]), lin(s.color[2])],
        })?;
    }
    Ok(stops)
}

/// 描く変形 `t`（節 → キャンバス）の項目のグラデーションを表に積む（描く座標からグラデーションの座標へ戻す変形。逆にでき
/// なければ None：項目を作らない）。`alpha` は節の α（塗りの不透明度 × 畳んだ群の不透明度 × 細い線の倍率）。塗りの不透明度を
/// 8 ビットにし、残りを実数の倍率にする（Chrome と同じ。ADR-143）。
#[inline(never)]
fn push_shader(
    rec: &crate::tree::PaintRec,
    t: &Transform,
    alpha: f64,
    shaders: &mut MVec<'_, crate::paint::grad::Shader>,
    b: &Budget<'_>,
) -> Result<Option<u32>, Error> {
    b.spend(SHADER_WORK)?;
    let Some(inv) = t.then(&rec.to_node).invert() else { return Ok(None) };
    let fo = crate::math::clamp(rec.opacity, 0.0, 1.0);
    let opacity = if fo > 0.0 { crate::math::clamp(alpha / fo, 0.0, 1.0) } else { 0.0 };
    let at = u32::try_from(shaders.len()).map_err(|_| b.too_large())?;
    shaders.push(crate::paint::grad::Shader {
        inv,
        geom: rec.geom,
        stops: rec.stops,
        kind: rec.kind,
        spread: rec.spread,
        linear_rgb: rec.linear_rgb,
        alpha8: opacity8(fo),
        pad: [0; 4],
        opacity,
    })?;
    Ok(Some(at))
}

/// グラデーションの塗りの項目を作る手間（変形を掛けて逆にし、表に積む。積む口の払いを含む）。
const SHADER_WORK: u64 = cost::OP_STEP * 8 + cost::copy(SHADER_BYTES) + push_cost(SHADER_BYTES);

/// [`crate::paint::grad::Shader`] の大きさ。
pub(crate) const SHADER_BYTES: u64 = size_of::<crate::paint::grad::Shader>() as u64;

/// 見積もりの群の開け閉め：閉じるときに、和の矩形の面積の層の手間と、積み上げの山（自分 ＋ 子の山の最大）を足す。
fn est_layer(
    ev: GroupEvent,
    gi: u32,
    groups: &[Group],
    open: &mut MVec<'_, EstLayer>,
    tot: &mut Totals,
) -> Result<(), Error> {
    match ev {
        GroupEvent::Open => {
            let depth = open.last().map_or(0, |l| l.depth).saturating_add(1);
            let limit = child_limit(open.last().map(|p| (p.bpp != 0, p.union, p.limit)));
            open.push(EstLayer {
                union: PixelBox::EMPTY,
                child_peak: 0,
                depth,
                bpp: 0,
                active: 0,
                pad: [0; 6],
                limit,
            })?;
            tot.layer_groups = tot.layer_groups.saturating_add(1);
            tot.layer_items = tot.layer_items.saturating_add(2);
            tot.layer_depth = tot.layer_depth.max(depth);
        }
        GroupEvent::Close => {
            let Some(l) = open.pop() else { return Ok(()) };
            let blend = groups.get(gi as usize).map_or(0, |g| g.blend);
            tot.layer_work = tot.layer_work.saturating_add(LAYER_ITEM_WORK);
            if !l.union.is_empty() {
                tot.layer_work =
                    tot.layer_work.saturating_add(cost::layer_work(l.union.width(), l.union.height(), blend));
            }
            let peak = l.union.area().saturating_mul(4).saturating_add(l.child_peak);
            // 据えた clip の下なら合成に被覆を掛ける手間（ADR-131）
            if open.last().is_some_and(|p| p.active != 0) {
                tot.layer_work = tot.layer_work.saturating_add(l.union.area().saturating_mul(cost::CLIP_PIXEL));
            }
            match open.last_mut() {
                Some(p) => p.child_peak = p.child_peak.max(peak),
                None => tot.layer_peak = tot.layer_peak.max(peak),
            }
            // 和は据えた被覆の層を飛ばした描く先へ（群の層なら。据えた矩形で切る）
            let (t, clip) = est_target(open.as_slice());
            if let Some(p) = t.and_then(|i| open.as_mut_slice().get_mut(i))
                && p.bpp == 0
            {
                p.union = p.union.union(&l.union.intersect(&clip));
            }
        }
    }
    Ok(())
}

/// 見積もりの clip・mask の層の始めと終わり：始めに下の層の矩形の層を積んで手間を足し、終わりに積み上げの山を足す
/// （ADR-123）。
fn est_effect(
    op: &Op,
    open: &mut MVec<'_, EstLayer>,
    tot: &mut Totals,
    active: &[PixelBox],
    ai: &mut usize,
) -> Result<(), Error> {
    // 据える：被覆の層を残し、下の据えた被覆と掛け合わせる手間を足す（ADR-131）
    if op.kind == OP_CLIP_SET {
        // 据える項目（始め・据える・外すの 3 つ。始めの 2 つに 1 つ足す）
        tot.layer_items = tot.layer_items.saturating_add(1);
        if let Some(l) = open.last_mut() {
            l.active = 1;
            // 描く段の範囲の見積もりと同じ式（決まった分・行ごと・画素ごと）
            tot.layer_work = tot.layer_work.saturating_add(cost::OP_STEP.saturating_mul(4)).saturating_add(
                l.union
                    .height()
                    .saturating_mul(cost::OP_STEP)
                    .saturating_add(l.union.area().saturating_mul(cost::CLIP_PIXEL)),
            );
        }
        return Ok(());
    }
    let begin = match op.kind {
        OP_CLIP_BEGIN => ITEM_CLIP_BEGIN,
        OP_CLIP_CHILD_BEGIN => ITEM_CLIP_CHILD_BEGIN,
        OP_MASK_BEGIN => ITEM_MASK_BEGIN,
        _ => 0,
    };
    if begin != 0 {
        let rect = if op.kind == OP_CLIP_BEGIN && op.a == crate::tree::CLIP_BEGIN_SET {
            // 据える被覆：中の節の箱の和 ∩ 描く先の上限 ∩ 下に据えた被覆の矩形
            let pre = active.get(*ai).copied().unwrap_or(PixelBox::EMPTY);
            *ai = ai.saturating_add(1);
            let (t, clip) = est_target(open.as_slice());
            let bound = t
                .and_then(|i| open.as_slice().get(i))
                .map_or(UNLIMITED, |l| if l.bpp == 0 { l.limit } else { l.union });
            pre.intersect(&bound).intersect(&clip)
        } else {
            open.last().map_or(PixelBox::EMPTY, |l| l.union)
        };
        let depth = open.last().map_or(0, |l| l.depth).saturating_add(1);
        let (bpp, per) = effect_layer(begin);
        tot.layer_work = tot.layer_work.saturating_add(LAYER_ITEM_WORK).saturating_add(cost::effect_work(
            rect.width(),
            rect.height(),
            bpp,
            per,
        ));
        tot.layer_groups = tot.layer_groups.saturating_add(1);
        tot.layer_items = tot.layer_items.saturating_add(2);
        tot.layer_depth = tot.layer_depth.max(depth);
        open.push(EstLayer { union: rect, child_peak: 0, depth, bpp: bpp as u8, active: 0, pad: [0; 6], limit: rect })?;
        return Ok(());
    }
    if !matches!(op.kind, OP_CLIP_CHILD_END | OP_CLIP_END | OP_MASK_END | OP_CLIP_POP) {
        return Ok(());
    }
    let Some(l) = open.pop() else { return Ok(()) };
    let peak = l.union.area().saturating_mul(u64::from(l.bpp)).saturating_add(l.child_peak);
    match open.last_mut() {
        Some(p) => p.child_peak = p.child_peak.max(peak),
        None => tot.layer_peak = tot.layer_peak.max(peak),
    }
    Ok(())
}

/// 計画の clip・mask の層の始めと終わりの項目（矩形は積んだときの下の層の和の矩形。ADR-123）。
fn plan_effect(
    op: &Op,
    items: &mut MVec<'_, DrawItem>,
    layers: &mut MVec<'_, PlanLayer>,
    active: &[PixelBox],
    ai: &mut usize,
) -> Result<(), Error> {
    let too_many = || Error::limit(Resource::Memory, u64::MAX, u64::from(u32::MAX), Stage::Plan);
    // 据える・外す（ADR-131）
    if op.kind == OP_CLIP_SET {
        if let Some(l) = layers.last_mut() {
            l.effect = 2;
            return items.push(layer_item(ITEM_CLIP_SET, l.union, 255, op.mode));
        }
        return Ok(());
    }
    if op.kind == OP_CLIP_POP {
        let Some(l) = layers.pop() else { return Ok(()) };
        return items.push(layer_item(ITEM_CLIP_POP, l.union, 255, op.mode));
    }
    let (begin, end) = match op.kind {
        OP_CLIP_BEGIN => (ITEM_CLIP_BEGIN, 0),
        OP_CLIP_CHILD_BEGIN => (ITEM_CLIP_CHILD_BEGIN, 0),
        OP_MASK_BEGIN => (ITEM_MASK_BEGIN, 0),
        OP_CLIP_CHILD_END => (0, ITEM_CLIP_CHILD_END),
        OP_CLIP_END => (0, ITEM_CLIP_END),
        OP_MASK_END => (0, ITEM_MASK_END),
        _ => return Ok(()),
    };
    if begin != 0 {
        let rect = if op.kind == OP_CLIP_BEGIN && op.a == crate::tree::CLIP_BEGIN_SET {
            // 据える被覆：中の節の箱の和 ∩ 描く先の上限 ∩ 下に据えた被覆の矩形（見積もりと同じ）
            let pre = active.get(*ai).copied().unwrap_or(PixelBox::EMPTY);
            *ai = ai.saturating_add(1);
            let (t, clip) = plan_target(layers.as_slice());
            let bound = t
                .and_then(|i| layers.as_slice().get(i))
                .map_or(UNLIMITED, |l| if l.effect == 0 { l.limit } else { l.union });
            pre.intersect(&bound).intersect(&clip)
        } else {
            layers.last().map_or(PixelBox::EMPTY, |l| l.union)
        };
        let push = u32::try_from(items.len()).map_err(|_| too_many())?;
        let mut it = layer_item(begin, rect, 255, op.mode);
        it.edges = [op.a, 0];
        items.push(it)?;
        layers.push(PlanLayer { push, effect: 1, union: rect, limit: rect, ink: PixelBox::EMPTY })?;
        return Ok(());
    }
    let Some(l) = layers.pop() else { return Ok(()) };
    let mut it = layer_item(end, l.union, 255, op.mode);
    it.edges = [op.a, 0];
    items.push(it)
}

/// 計画の群の開け閉め：開くときに層を積む項目を足し（矩形はあとで書く）、閉じるときに中の塗りの和の矩形を書いて層を
/// 下ろす項目を足す。
fn plan_layer(
    ev: GroupEvent,
    gi: u32,
    groups: &[Group],
    items: &mut MVec<'_, DrawItem>,
    layers: &mut MVec<'_, PlanLayer>,
) -> Result<(), Error> {
    let Some(g) = groups.get(gi as usize) else { return Ok(()) };
    let op8 = opacity8(g.opacity);
    match ev {
        GroupEvent::Open => {
            let push = u32::try_from(items.len())
                .map_err(|_| Error::limit(Resource::Memory, u64::MAX, u64::from(u32::MAX), Stage::Plan))?;
            items.push(layer_item(ITEM_PUSH, PixelBox::EMPTY, op8, g.blend))?;
            let limit = child_limit(layers.last().map(|p| (p.effect != 0, p.union, p.limit)));
            layers.push(PlanLayer { push, effect: 0, union: PixelBox::EMPTY, limit, ink: PixelBox::EMPTY })?;
        }
        GroupEvent::Close => {
            let Some(l) = layers.pop() else { return Ok(()) };
            if let Some(it) = items.get_mut(l.push as usize) {
                it.bbox = [l.union.x0, l.union.y0, l.union.x1, l.union.y1];
            }
            let mut pop = layer_item(ITEM_POP, l.union, op8, g.blend);
            // 据えた clip の下の合成（描く段が被覆を掛ける。ADR-131）
            pop.under_clip = u8::from(layers.last().is_some_and(|p| p.effect == 2));
            items.push(pop)?;
            let (t, clip) = plan_target(layers.as_slice());
            if let Some(p) = t.and_then(|i| layers.as_mut_slice().get_mut(i))
                && p.effect == 0
            {
                p.union = p.union.union(&l.union.intersect(&clip));
                p.ink = p.ink.union(&l.ink);
            }
        }
    }
    Ok(())
}

/// 描く段の、層の置き場の手間と確保（積み上げの山の置き場を 1 度だけ取って 0 で埋めるのと、開いた層の並び）。範囲の
/// 見積もりも同じ式。
pub(crate) fn layer_frame(peak: u64, depth: u64) -> (u64, u64) {
    if peak == 0 && depth == 0 {
        return (0, 0);
    }
    let work = cost::fill(peak).saturating_add(cost::ALLOC_STEP.saturating_mul(2)).saturating_add(cost::OP_STEP);
    (work, peak.saturating_add(depth.saturating_mul(LIVE_BYTES)))
}

/// 描く段の、項目に依らない手間と確保（出力（幅 `width`・高さ `height`）を行ごとに透明にする・行の置き場（セルの cover と
/// area。幅 `scan`：範囲の幅と filter の層の中身の要る範囲の幅の最大。M4 の単位 D2）・行にかかる辺の番号・項目を選ぶ）。
/// 範囲の見積もりも同じ式。
pub(crate) fn render_frame(width: u64, height: u64, scan: u64, max_item_edges: u64, items: u64) -> (u64, u64) {
    let clear = height.saturating_mul(cost::fill(width.saturating_mul(4)).saturating_add(cost::OP_STEP));
    let width = scan.max(width);
    // 行の置き場：セル（cover と area）と、副走査線の列の欄・印・つながりの頭（ADR-103・ADR-104）
    let row_bytes = width.saturating_add(1).saturating_mul(16);
    let sub_bytes = width.saturating_add(1).saturating_mul(crate::raster::SUB_COLUMN_BYTES);
    // 行にかかる辺の番号と、欄に入らない副走査線の交わりの並び
    let crosses = crate::raster::sub_cross_capacity(width, max_item_edges);
    let edge_bytes =
        max_item_edges.saturating_mul(4).saturating_add(crosses.saturating_mul(crate::raster::SUB_CROSS_BYTES));
    let work = clear
        .saturating_add(cost::fill(row_bytes.saturating_add(sub_bytes)))
        .saturating_add(items.saturating_mul(cost::OP_STEP))
        .saturating_add(RENDER_SLACK);
    (work, row_bytes.saturating_add(sub_bytes).saturating_add(edge_bytes))
}

/// 見積もりが上限の内か。
fn check(needed: u64, allowed: u64, resource: Resource, stage: Stage) -> Result<(), Error> {
    if needed > allowed { Err(Error::limit(resource, needed, allowed, stage)) } else { Ok(()) }
}

/// 辺の固定小数の端から求める画素の矩形（セルを積む列は x の端の床、行は y の端の床から天井まで。辺 1 本ごとに払う）。
/// 点は節の外接矩形 × 倍率 ± 届く幅から 1/256 画素と丸めの差しかずれないので、見積もりの節の箱（1 画素の余白）の内。
/// あわせて辺の高さの最大（固定小数）も返す。
fn edges_box(edges: &[Edge], budget: &Budget<'_>) -> Result<(PixelBox, u32), Error> {
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    let mut dy = 0i64;
    for e in edges {
        budget.spend(cost::OP_STEP)?;
        x0 = x0.min(i64::from(e.x0.min(e.x1)));
        x1 = x1.max(i64::from(e.x0.max(e.x1)));
        y0 = y0.min(i64::from(e.y0));
        y1 = y1.max(i64::from(e.y1));
        dy = dy.max(i64::from(e.y1).saturating_sub(i64::from(e.y0)));
    }
    if x0 > x1 {
        return Ok((PixelBox { x0: 0, y0: 0, x1: 0, y1: 0 }, 0));
    }
    let floor = |v: i64| crate::raster::floor_div(v, ONE);
    let ceil = |v: i64| floor(v.saturating_add(ONE - 1));
    // 辺は ±2³⁰ の固定小数の内なので、高さは u32 に入る
    let max_dy = u32::try_from(dy).unwrap_or(u32::MAX);
    Ok((PixelBox { x0: floor(x0), y0: floor(y0), x1: floor(x1).saturating_add(1), y1: ceil(y1) }, max_dy))
}

/// 部分パスの点と閉じたかを受け取る口。
pub(crate) type SubpathFn<'a> = dyn FnMut(Poly<'_>, bool) -> Result<(), Error> + 'a;

/// 線の区間を折れ線に残すか（[`Spots::step`]）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// 残す
    Keep,
    /// 残す。部分パスの始めの点から見分けられるほど離れた最初の区間なので、前の短い線分は落とす
    First,
    /// 見分けられないほど短い線分なので落とす（破線の長さに数えるか）
    Drop { walks: bool },
    /// 見分けられないほど短い線分だが、まだ離れた区間がないので、いまは残す（あとで [`Spot::First`] が来れば落とす）
    Near { walks: bool },
}

/// 線の部分パスの、見分けられないほど短い線分（[`Spots::same`]）を落とす歩き。計画（[`subpaths`]）と見積もり（[`count`]）が
/// 同じ順で呼ぶ。Chrome と同じく、直前に残した点からの差で見て、全体がごく小さい部分パスでは落とさない（ADR-262）。
struct Spots<'t> {
    /// 線を作る座標系への変形と、その座標系の長さに掛ける描く倍率
    js: &'t Transform,
    scale: f64,
    /// 直前に残した点（`wide` でなければ始めの点）
    kept: Point,
    /// 始めの点から見分けられるほど離れた区間か、曲線があったか
    wide: bool,
    /// 細い線か（f32 の座標で同じ点になる線分だけを落とす）
    hair: bool,
    /// 部分パスの中で、短いが破線の長さには数える線分（[`Spots::walks`]）の数
    skips: u64,
}

/// 見分けられないほど短い線分の、x と y の差の上限（描く画素）。
const NEAR: f64 = 1.0 / 16384.0;

impl<'t> Spots<'t> {
    /// `t` は描く座標系への変形。描く倍率は変形の列の長さの大きい方（線を描く座標系で作るなら 1）。
    fn new(t: &Transform, js: &'t Transform, hair: bool) -> Spots<'t> {
        let scale = if *js == Transform::IDENTITY { t.column_scale() } else { 1.0 };
        Spots { js, scale, kept: Point::new(0.0, 0.0), wide: false, hair, skips: 0 }
    }

    /// 残した点と `p` を同じ点とみなすか：線を作る座標系で x と y の差が、どちらも 1/16384 ÷ 描く倍率 以下か、f32 の座標で
    /// 同じとき（f64 では違う点でも、Chrome は点を f32 で持つので同じ点になる。値が変わるのを承知で比べる）。相対の命令で
    /// 始めの点に戻る形は、足し算の丸めで 1e-15 ほどの閉じの線分が残り、その向きが始めの角の継ぎ目と端に出ていた（境は
    /// Chrome 159 の出力から。ADR-262）。細い線は、写した点が同じかだけで見る（Chrome は細い線の外形を作らない）。
    fn same(&self, p: Point) -> bool {
        let (a, k) = (self.kept, self.scale);
        let d = self.js.apply_vec(Point::new(p.x - a.x, p.y - a.y));
        (!self.hair && d.x.abs() * k <= NEAR && d.y.abs() * k <= NEAR) || self.same32(a, p)
    }

    /// `a` と `b` が、線を作る座標系の f32 の座標で同じ点か（細い線は、折れ線に置く点と同じ写しで見る。別の丸めで見ると、
    /// 置いた点は同じなのに、短い線分の向きだけが端に残る）。
    fn same32(&self, a: Point, b: Point) -> bool {
        if self.hair {
            return hair_map(self.js, a) == hair_map(self.js, b);
        }
        let (u, v) = (self.js.apply(a), self.js.apply(b));
        u.x as f32 == v.x as f32 && u.y as f32 == v.y as f32
    }

    /// 落とす線分 `a` → `b` を、破線の長さには数えるか（[`crate::geom::stroke::Skip`]。f32 で同じ点なら Chrome でも長さ 0）。
    /// 数えるなら数を足す。
    fn walks(&mut self, a: Point, b: Point) -> bool {
        let walks = !self.hair && !self.same32(a, b);
        self.skips = self.skips.saturating_add(u64::from(walks));
        walks
    }

    fn begin(&mut self, p: Point) {
        (self.kept, self.wide, self.skips) = (p, false, 0);
    }

    /// 長さのある区間を 1 つ進める。線分は、残した点から引き直した区間を返す。
    fn step(&mut self, seg: PathSeg) -> (Spot, PathSeg) {
        let end = crate::geom::flatten::end_point(&seg);
        let line = matches!(seg, PathSeg::Line(..));
        if line && self.same(end) {
            let walks = self.walks(crate::geom::flatten::start_point(&seg), end);
            return (if self.wide { Spot::Drop { walks } } else { Spot::Near { walks } }, seg);
        }
        let step = if self.wide { Spot::Keep } else { Spot::First };
        let seg = if line { PathSeg::Line(self.kept, end) } else { seg };
        (self.kept, self.wide) = (end, true);
        (step, seg)
    }

    /// 閉じの線分の始めの点（道の今の点が `a`）。
    fn from(&self, a: Point) -> Point {
        if self.wide { self.kept } else { a }
    }

    /// `b` への閉じの線分を落とすか。
    fn closes(&self, b: Point) -> bool {
        self.wide && self.same(b)
    }
}

/// 区間を平坦化した弦の、始めの弦の両端と、終わりの弦の始めの点（[`flatten_seg_with`] の点と同じ座標系。細い線は描く
/// 座標系）。
struct ChordEnds {
    start: Point,
    first_end: Point,
    last_start: Point,
}

/// `start` から始めた区間の [`ChordEnds`]。
fn chord_ends(
    seg: &PathSeg,
    start: Point,
    t: &Transform,
    flat: Flat,
    reach: f64,
    budget: &Budget<'_>,
) -> Result<ChordEnds, Error> {
    let start = if flat == Flat::Hair { hair_map(t, start) } else { start };
    let (mut first_end, mut from, mut end) = (None, start, start);
    flatten_seg_with(seg, t, flat, reach, budget, &mut |p| {
        first_end = first_end.or(Some(p));
        (from, end) = (end, p);
        Ok(())
    })?;
    Ok(ChordEnds { start, first_end: first_end.unwrap_or(start), last_start: from })
}

/// 部分パスごとに平坦化した点（ユーザー単位）を `poly` に集め、`f(点, 閉じたか)` を呼ぶ。`join_space` があれば点に滑らかさの
/// 印を付け、区間のつなぎ目の接線をその座標系（線を作る座標系：non-scaling と細い線は描く座標系）で比べる（単位 2 の 5 回目の
/// レビュー：ユーザー単位で比べると、縦横の倍率の違う変形で描く座標系の角を滑らかとみなし、曲がる角の見積もりも超えた）。
#[allow(clippy::too_many_arguments, reason = "平坦化の条件と置き場を分けて渡す")]
pub(crate) fn subpaths(
    path: PathRef<'_>,
    t: &Transform,
    flat: Flat,
    reach: f64,
    poly: &mut PolyBuf<'_>,
    join_space: Option<&Transform>,
    budget: &Budget<'_>,
    f: &mut SubpathFn<'_>,
) -> Result<(), Error> {
    let smooth = join_space.is_some();
    let js = join_space.copied().unwrap_or(Transform::IDENTITY);
    poly.clear();
    let mut open = false;
    // 曲線の内側の点は滑らかな点、区間のつなぎ目は角。ただし曲線の前か後ろのつなぎ目で接線が続くものは滑らかな点
    // （ADR-99 (2)・ADR-101）。前の区間の終わりの接線と曲線か、部分パスの最初の区間の始めの接線と曲線か
    let mut last: Option<(Point, bool)> = None;
    let mut first: Option<(Point, bool)> = None;
    // 始めと終わりの区間（閉じた部分パスを、始めの点で始まり終わる開いた線にするときの端の向きに使う）
    let (mut head, mut tail): (Option<PathSeg>, Option<PathSeg>) = (None, None);
    // 描く区間があったか（長さ 0 の区間だけの部分パスは、点を重ねて長さ 0 の線として渡す）
    let mut drew = false;
    let mut spots = Spots::new(t, &js, flat == Flat::Hair);
    // 部分パスを渡す（線のときは、長さ 0 の区間だけの部分パスを長さ 0 の線にする）
    // 離れた区間がなければ短い線分は残してあるので、落とした線分はない
    let emit =
        |poly: &mut PolyBuf<'_>, closed: bool, drew: bool, wide: bool, f: &mut SubpathFn<'_>| -> Result<(), Error> {
            poly.wide = wide;
            if !wide {
                poly.skips.clear();
            }
            if smooth
                && drew
                && poly.len() == 1
                && let Some(&p) = poly.pts.last()
            {
                poly.push(p, false)?;
            }
            f(poly.view(), closed)
        };
    for seg in path.segments() {
        // 区間ごとに払う（続く閉じ（`ZZZ…`）も。単位 2 の 3 回目のレビュー）
        budget.spend(cost::OP_STEP)?;
        match seg {
            PathSeg::Move(p) => {
                if open {
                    emit(poly, false, drew, spots.wide, f)?;
                }
                poly.clear();
                // 細い線の点は描く座標系（[`flatten_seg_with`] と同じ）
                poly.push(if flat == Flat::Hair { hair_map(t, p) } else { p }, false)?;
                open = true;
                last = None;
                first = None;
                (head, tail) = (None, None);
                drew = false;
                spots.begin(p);
            }
            PathSeg::Close(a, b) => {
                if open && smooth {
                    // 閉じの線分（長さがあれば）と、始めの点のつなぎ目（区間ごとにつなぎ目の向きを求める手間を払う）
                    budget.spend(cost::JOIN_TANGENT)?;
                    let near = spots.closes(b);
                    if near && spots.walks(a, b) {
                        poly.push_skip(js.apply(a), js.apply(b), poly.len().saturating_sub(1))?;
                    }
                    let a = spots.from(a);
                    let closing = if near { None } else { crate::geom::seg_tangents(&PathSeg::Close(a, b)) }
                        .map(|(a, b)| (js.apply_vec(a), js.apply_vec(b)));
                    let start_from = match closing {
                        Some((v, _)) => {
                            if let Some((lt, lc)) = last
                                && lc
                                && crate::geom::same_direction(lt, v)
                            {
                                poly.set_last_smooth(true);
                            }
                            Some((v, false))
                        }
                        None if near || a == b => last,
                        None => None,
                    };
                    if let (Some((lt, lc)), Some((ft, fc))) = (start_from, first)
                        && (lc || fc)
                        && crate::geom::same_direction(lt, ft)
                    {
                        poly.set_first_smooth(true);
                    }
                    // 開いた線にするときの両端の向き：曲線は本当の接線（弦 1 本になる小さな曲線の弦の向きを使わない）、線とみなす
                    // ほど平らな曲線は弦。閉じの線分があれば、終わりはその向き
                    let tip = |s: Option<PathSeg>, d: Option<(Point, bool)>| {
                        let s = s?;
                        crate::geom::line_like(&s, &js).or(d.map(|(d, _)| d))
                    };
                    poly.start_dir = tip(head, first);
                    poly.end_dir = closing.map(|(v, _)| v).or_else(|| tip(tail, start_from));
                    // 終わりの点が始めの点と同じ（か、見分けられないほど近い）なら除く（輪の始めの点の印を残す。破線の閉じの
                    // つなぎで角に戻らない）
                    if near || (poly.len() > 1 && poly.pts.last() == poly.pts.as_slice().first()) {
                        poly.pop();
                    }
                }
                if open {
                    emit(poly, true, drew, spots.wide, f)?;
                }
                poly.clear();
                open = false;
            }
            _ if !smooth => {
                flatten_seg_with(&seg, t, flat, reach, budget, &mut |p| poly.push(p, false))?;
            }
            _ => {
                budget.spend(cost::JOIN_TANGENT)?;
                drew = true;
                let curve = !matches!(seg, PathSeg::Line(..));
                // 長さ 0 の区間（接線がない）は点を足さない（前後のつなぎ目の滑らかさを角に戻さない。ADR-101）
                if crate::geom::seg_tangents(&seg).is_none() {
                    continue;
                }
                let (step, seg) = spots.step(seg);
                // 落とす短い線分は、破線の長さのために残した点（離れた区間がまだなければ始めの点）に添える
                let last_kept = poly.len().saturating_sub(1);
                let at = match step {
                    Spot::Drop { walks: true } => Some(last_kept),
                    Spot::Near { walks: true } => Some(0),
                    _ => None,
                };
                if let Some(at) = at {
                    let (a, b) = (crate::geom::flatten::start_point(&seg), crate::geom::flatten::end_point(&seg));
                    poly.push_skip(js.apply(a), js.apply(b), at)?;
                }
                match step {
                    Spot::Drop { .. } => continue,
                    Spot::Near { .. } => {}
                    Spot::First => {
                        // 前の、見分けられないほど短い線分は落とす
                        poly.truncate(1);
                        (first, last, head) = (None, None, None);
                    }
                    Spot::Keep => {}
                }
                let Some((st, et)) = crate::geom::seg_tangents(&seg).map(|(a, b)| (js.apply_vec(a), js.apply_vec(b)))
                else {
                    continue;
                };
                if let Some((lt, lc)) = last
                    && (lc || curve)
                    && crate::geom::same_direction(lt, st)
                {
                    poly.set_last_smooth(true);
                }
                flatten_seg_with(&seg, t, flat, reach, budget, &mut |p| poly.push(p, curve))?;
                poly.set_last_smooth(false);
                if first.is_none() {
                    first = Some((st, curve));
                    head = Some(seg);
                }
                last = Some((et, curve));
                tail = Some(seg);
            }
        }
    }
    if open {
        emit(poly, false, drew, spots.wide, f)?;
    }
    Ok(())
}

/// 塗りの辺（部分パスはどれも閉じて塗る）。
fn fill_edges(
    path: PathRef<'_>,
    t: &Transform,
    q: Quality,
    poly: &mut PolyBuf<'_>,
    edges: &mut MVec<'_, Edge>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    subpaths(path, t, Flat::Tol(q.tol), 0.0, poly, None, budget, &mut |line, _| {
        let pts = line.pts;
        let Some(&first) = pts.first() else { return Ok(()) };
        let mut prev = t.apply(first);
        for &p in pts.iter().skip(1) {
            let d = t.apply(p);
            budget.spend(cost::PLAN_EDGE)?;
            push_segment(prev, d, edges)?;
            prev = d;
        }
        budget.spend(cost::PLAN_EDGE)?;
        push_segment(prev, t.apply(first), edges)
    })
}

/// 線の一時の置き場（部分パスの点・まとめた点・破線の部分の点・non-scaling の描く座標系の点・掛けた破線の並び）。
struct StrokeParts<'a, 'b> {
    poly: &'a mut PolyBuf<'b>,
    scratch: &'a mut PolyBuf<'b>,
    dashbuf: &'a mut PolyBuf<'b>,
    devbuf: &'a mut PolyBuf<'b>,
    head: &'a mut PolyBuf<'b>,
    dash_scaled: &'a mut MVec<'b, f64>,
    /// 計画の要る範囲（破線の部分を落とす見る箱の元）
    need: PixelBox,
    /// 細い線を切るタイルの格子
    grid: HairGrid,
}

/// 外形の輪を描く座標系の辺にする口。
struct EdgeSink<'e, 'b> {
    edges: &'e mut MVec<'b, Edge>,
    /// 外形の座標から描く座標系へ
    t: Transform,
    first: Option<Point>,
    prev: Option<Point>,
    budget: &'e Budget<'e>,
}

impl EdgeSink<'_, '_> {
    fn close_loop(&mut self) -> Result<(), Error> {
        if let (Some(a), Some(f)) = (self.prev, self.first) {
            self.budget.spend(cost::OP_STEP)?;
            push_segment(a, f, self.edges)?;
        }
        self.first = None;
        self.prev = None;
        Ok(())
    }
}

impl LoopSink for EdgeSink<'_, '_> {
    fn begin(&mut self) -> Result<(), Error> {
        self.close_loop()
    }

    fn point(&mut self, p: Point) -> Result<(), Error> {
        let d = self.t.apply(p);
        match self.prev {
            Some(a) => {
                self.budget.spend(cost::PLAN_EDGE)?;
                push_segment(a, d, self.edges)?;
            }
            None => self.first = Some(d),
        }
        self.prev = Some(d);
        Ok(())
    }
}

/// `pathLength` の倍に掛ける、倍率 1 の測りと描く倍率（変形の列の長さの大きい方）の測りの比（ADR-262）。計画と見積もりの両方が
/// 呼ぶ（払う手間も同じ）。
fn length_ratio(path: PathRef<'_>, t: &Transform, budget: &Budget<'_>) -> Result<f64, Error> {
    scale_ratio(path, t.column_scale(), budget)
}

/// 線の辺（破線・外形）。
#[allow(clippy::too_many_arguments, reason = "計画の置き場を分けて渡す")]
fn stroke_edges(
    tree: &Tree,
    n: &PathNode,
    t: &Transform,
    mode: &StrokeMode,
    q: Quality,
    parts: StrokeParts<'_, '_>,
    edges: &mut MVec<'_, Edge>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let device = mode.device;
    let pen = pen_of(n, t, mode, q);
    // 外形を作る座標系：ふつうはユーザー単位（描く座標系へは t）、non-scaling と細い線は描く座標系（そのまま）。局所の面の中の
    // non-scaling の太い線は描く先（キャンバス）で作り、局所へ戻す（[`StrokeMode::back`]）
    let to_dev = mode.back;
    let reach = pen.half * mode.sigma * reach_factor(&pen);
    let path = tree.path(n);
    let dashes_src = tree.dash_list(n);
    // pathLength の倍（要素の座標系（ユーザー単位）の道の長さの和 / pathLength。non-scaling はその長さを画面の座標系の長さと
    // して描くので倍率を掛ける。Chrome と同じ：`tests/svg/m2-probe/` の nonscaling-pathlength。ADR-95 (1)）
    let mut factor = 1.0;
    if n.path_length > 0.0 && !dashes_src.is_empty() {
        let mut total = 0.0;
        subpaths(path, t, Flat::Tol(q.tol), reach, parts.poly, None, budget, &mut |line, closed| {
            let pts = line.pts;
            let m = |p: Point| p;
            let mut a = match pts.first() {
                Some(&p) => m(p),
                None => return Ok(()),
            };
            for &p in pts.iter().skip(1) {
                budget.spend(cost::OP_STEP)?;
                let b = m(p);
                total += math::hypot(b.x - a.x, b.y - a.y);
                a = b;
            }
            if closed && let Some(&p) = pts.first() {
                let b = m(p);
                total += math::hypot(b.x - a.x, b.y - a.y);
            }
            Ok(())
        })?;
        // 細い線は破線を区切る歩きが描く座標系の f32 の弦を測る。その長さ（変形の最大の倍で要素の座標系に直したもの）が
        // f64 の長さを [`HAIR_PATH_LENGTH_SLACK`] を超えて上回れば、その長さで倍を決める（f32 の丸めが短い区間を延ばしても、
        // 部分の数が pathLength ÷ 破線の合計の決まった倍を超えない。ADR-188 (3)）。f32 の丸めのほか、描く座標系の半径が
        // 3 画素ほどより小さな弧（円・角を丸めた rect）でも倍が変わる：細い線は 120° までの conic を 2 次曲線として分けるので
        // 弧より外へ膨らみ（半径 1 で約 14% 長い）、`Flat::Tol` の弦は弧より短い。そこで倍を歩きの長さで決めると Chrome に
        // 近づく（試しの 12 のうち 11。ADR-189 (1)）
        if mode.hair && mode.device {
            let (metric, ms) = (mode.dash_metric, t.max_scale());
            let mut walk = 0.0;
            subpaths(path, t, Flat::Hair, reach, parts.poly, None, budget, &mut |line, closed| {
                let pts = line.pts;
                let walk_len = |a: Point, b: Point| match metric {
                    Some(_) => dash_seg_len(metric, a, b),
                    None => dash_seg_len(None, a, b) / ms,
                };
                for (a, b) in pts.iter().zip(pts.iter().skip(1)) {
                    budget.spend(cost::OP_STEP)?;
                    walk += walk_len(*a, *b);
                }
                if closed && let (Some(&a), Some(&b)) = (pts.last(), pts.first()) {
                    walk += walk_len(a, b);
                }
                Ok(())
            })?;
            if walk > total * HAIR_PATH_LENGTH_SLACK {
                total = walk;
            }
        }
        // 倍は、倍率 1 の粗い測りの長さで決まる（破線は描く倍率の測りの長さに沿って置く。Chrome と同じ。ADR-262）
        factor = total * length_ratio(path, t, budget)? / n.path_length;
    }
    let dash_scale = factor * mode.dash_unit;
    let StrokeParts { poly, scratch, dashbuf, devbuf, head, dash_scaled, need, grid } = parts;
    dash_scaled.clear();
    // pathLength="0" は倍が無限：正の長さはみな無限になり、実線（SVG 2 §10.2・Chrome と同じ。ADR-95 (2)）
    let dashes_src = if n.flags & PATH_LENGTH_ZERO != 0 { &[][..] } else { dashes_src };
    for &d in dashes_src {
        budget.spend(cost::OP_STEP)?;
        match tree.dash_value(n, d) {
            Some(v) => dash_scaled.push(v * dash_scale)?,
            // 解けない長さがあれば実線（破線の宣言が効かない）
            None => {
                dash_scaled.clear();
                break;
            }
        }
    }
    // 奇数個は 2 度並べる（SVG 2 §13.5.6・ADR-91 (4)）
    let k = dash_scaled.len();
    if k % 2 == 1 {
        for i in 0..k {
            budget.spend(cost::OP_STEP)?;
            let v = dash_scaled.get(i).copied().unwrap_or(0.0);
            dash_scaled.push(v)?;
        }
    }
    let snap = if n.path_length > 0.0 { PHASE_SNAP } else { 0.0 };
    let dashes = match Dashes::new(dash_scaled.as_slice(), n.dash_offset * dash_scale, snap, budget)? {
        Some(d) => Some(d.with_metric(mode.dash_metric).with_lone(is_lone_line(path, budget)?)),
        None => None,
    };
    // 破線の部分は見る箱にかかるものだけを作る（ADR-30 (4)。見積もりと同じ箱）
    let cull = Cull { to_dev, view: View::new(need, reach) };
    if mode.hair {
        let hp = HairParts { pen: &pen, dashes: dashes.as_ref(), cull: &cull, grid, reach };
        return hair_edges(path, t, hp, [poly, scratch, dashbuf, head], edges, budget);
    }
    let mut sink = EdgeSink { edges, t: to_dev, first: None, prev: None, budget: budget_ref(budget) };
    // 閉じた部分パスの全体が 1 本の破線に入るときの始めの角（[`joins_whole_dash`]）
    poly.keep_skips = dashes.is_some();
    let rect = if dashes.is_some() { lone_rect(path, &mode.space, budget)? } else { LoneRect::No };
    let near = NEAR / Spots::new(t, &mode.space, false).scale;
    let dashes = dashes.map(|d| d.with_near(near).with_rect(rect != LoneRect::No));
    let whole_open = dashes.is_some() && !joins_whole_dash(rect, &pen);
    // round の継ぎ目の点の残り：制御多角形の曲がる角の和から、見積もりと同じ式で（区間ごとに払う）
    // （滑らかな点の外側は継ぎ目の形に依らず円弧なので、どの継ぎ目でも求める。ADR-101）
    let stroke_space = mode.space;
    let mut turn = Turning::default();
    for seg in path.segments() {
        budget.spend(cost::TURN_SEGMENT)?;
        turn.feed(&seg, &stroke_space);
    }
    let mut round_left = round_join_extra(&pen, arc_turning(&pen, &turn));
    let round_left = &mut round_left;
    subpaths(path, t, Flat::Tol(q.tol), reach, poly, Some(&stroke_space), budget, &mut |line, closed| {
        if device {
            // non-scaling と細い線は外形を作る座標系の点にしてから線を作る（印はそのまま）
            devbuf.clear();
            for (i, &p) in line.pts.iter().enumerate() {
                devbuf.push_flag(stroke_space.apply(p), line.flag_at(i))?;
            }
            // 端の向きは、線を作る座標系で求めてある
            (devbuf.start_dir, devbuf.end_dir) = (line.start_dir, line.end_dir);
            stroke_one(
                Poly { skips: line.skips, wide: line.wide, ..devbuf.view() },
                closed,
                whole_open,
                &pen,
                dashes.as_ref(),
                &cull,
                [&mut *dashbuf, &mut *head, &mut *scratch],
                &mut *round_left,
                &mut sink,
                budget,
            )
        } else {
            stroke_one(
                line,
                closed,
                whole_open,
                &pen,
                dashes.as_ref(),
                &cull,
                [&mut *dashbuf, &mut *head, &mut *scratch],
                &mut *round_left,
                &mut sink,
                budget,
            )
        }
    })?;
    sink.close_loop()
}

/// 道の全体が線 1 本だけか（line・2 点の polyline・`M x y h0`。頭に続く移動はよい。曲線・閉じ・末尾の移動・2 本目があれば
/// 違う）。長さ 0 かは見ない：細い線は描く座標系の f32 の点を歩くので、要素の座標系では違う 2 点が同じ点になりうる
/// （[`dash_polyline`] が歩く点で見る）。見る箱に依らず道だけで決める。手間は、頭に続く移動と、あと 2 つまでの節：移動だけの
/// 部分パスは破線の歩きが払わないので、その点と部分パスの分の見積もり（1 つにつき `OP_STEP` 2 つ）の内に収まる。
fn is_lone_line(path: PathRef<'_>, budget: &Budget<'_>) -> Result<bool, Error> {
    let mut it = path.segments();
    while let Some(seg) = it.next() {
        budget.spend(cost::OP_STEP)?;
        match seg {
            PathSeg::Move(_) => {}
            PathSeg::Line(..) => return Ok(it.next().is_none()),
            _ => return Ok(false),
        }
    }
    Ok(false)
}

/// 閉じた部分パスの全体が 1 本の破線に入るとき、始めの角をつなぐか（つながなければ、始めの点で始まり終わる開いた線）。
/// つなぐのは、道の全体が軸に沿う長方形 1 つだけのとき（[`LoneRect::Only`]）。そのとき Chrome の絵は、つないだ線と、両端に端の
/// ある開いた線を重ねたもの：butt の端は何も足さず、直角の miter はどの端も覆うので、つないだ線と同じになる。ほかの
/// 継ぎ目は、丸い端と四角い端が覆うので、開いた線と同じになる（どれも Chrome 159 の出力から）。
fn joins_whole_dash(rect: LoneRect, pen: &Pen) -> bool {
    // 直角の miter の比は √2（継ぎ目を作るときと同じ式）
    let miter = pen.join == Join::Miter && pen.miter_limit >= 1.0 && pen.miter_limit * pen.miter_limit >= 2.0;
    rect == LoneRect::Only && (pen.cap == Cap::Butt || miter)
}

/// 道が、軸に沿う長方形 1 つか（[`lone_rect`]）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LoneRect {
    No,
    /// 線は長方形 1 つだけだが、閉じたあとに移動か、始めの点での長さ 0 の閉じない線が残る（`zM5 5`・`zm0 0`・`zh0`）
    Trailed,
    /// 長方形 1 つだけ（閉じのあとの、始めの点での長さ 0 の閉じた部分パス（`zz`・`zm0 0z`・`zh0z`）はよい）
    Only,
}

/// 道が、軸に沿う長方形を 1 周して閉じた部分パス 1 つか（頭に続く移動はよい）。線を作る座標系（`space` で写した点）の f32 の
/// 座標で見る。始めの点は辺の途中でもよく、辺の途中に点があってもよいが、戻る辺・曲線・ほかの部分パスがあれば違う（どれも
/// Chrome 159 の出力から）。見る箱に依らず道だけで決める。違うと分かった所で止まり、節ごとに [`LONE_RECT_STEP`] を払う。
fn lone_rect(path: PathRef<'_>, space: &Transform, budget: &Budget<'_>) -> Result<LoneRect, Error> {
    let at = |p: Point| {
        let p = space.apply(p);
        (p.x as f32, p.y as f32)
    };
    // 今の辺の向き（右・下・左・上を 0〜3）・曲がる向き（1 か 3）・辺の数（始めの点が辺の途中なら 5）
    let (mut dir, mut turn): (Option<u8>, Option<u8>) = (None, None);
    let mut sides = 0u8;
    let (mut drew, mut closed) = (false, false);
    // 閉じたあとの移動（まだ閉じていないもの）が、始めの点へのものか
    let mut moved: Option<bool> = None;
    let mut start = (0.0f32, 0.0f32);
    for seg in path.segments() {
        budget.spend(LONE_RECT_STEP)?;
        let (a, b) = match seg {
            PathSeg::Move(p) if !drew => {
                start = at(p);
                continue;
            }
            PathSeg::Move(p) if closed => {
                moved = Some(at(p) == start);
                continue;
            }
            PathSeg::Close(..) if closed && moved != Some(false) => {
                moved = None;
                continue;
            }
            // 閉じたあとの、始めの点での長さ 0 の線（閉じれば何も足さない。閉じずに終われば `moved` が残って違う）
            PathSeg::Line(a, b) if closed && moved != Some(false) && at(a) == start && at(b) == start => {
                moved = Some(true);
                continue;
            }
            PathSeg::Line(a, b) if !closed => (a, b),
            PathSeg::Close(a, b) if !closed => {
                closed = true;
                (a, b)
            }
            _ => return Ok(LoneRect::No),
        };
        drew = true;
        let ((ax, ay), (bx, by)) = (at(a), at(b));
        let d = match (ax == bx, ay == by) {
            (true, true) => continue,
            (false, true) => {
                if bx > ax {
                    0u8
                } else {
                    2
                }
            }
            (true, false) => {
                if by > ay {
                    1
                } else {
                    3
                }
            }
            (false, false) => return Ok(LoneRect::No),
        };
        match dir.map(|p| d.wrapping_sub(p) & 3) {
            Some(0) => {}
            Some(t) => {
                // 戻る辺・逆に曲がる角・2 周目
                if t == 2 || turn.is_some_and(|u| u != t) || sides >= 5 {
                    return Ok(LoneRect::No);
                }
                turn = Some(t);
                sides = sides.saturating_add(1);
            }
            None => sides = 1,
        }
        dir = Some(d);
    }
    Ok(match moved {
        _ if !closed || sides < 4 => LoneRect::No,
        Some(_) => LoneRect::Trailed,
        None => LoneRect::Only,
    })
}

/// 細い線の区間を作る条件（ペン・破線・破線の部分を落とす箱・タイルの格子・平坦化の届く幅）。
struct HairParts<'a, 'd> {
    pen: &'a Pen,
    dashes: Option<&'a Dashes<'d>>,
    cull: &'a Cull,
    grid: HairGrid,
    reach: f64,
}

/// 細い線の区間（ADR-183・ADR-184）：実線は [`hair_solid`] で区間を Chrome と同じ数に分け、破線は部分パスを描く座標系の
/// 点にし（[`Flat::Hair`]。部分パスの端は延ばさない）、見る箱にかかる部分ごとに、折れ線を区間に分けて
/// （[`crate::geom::stroke::hair_polyline`]）辺の置き場に足す。閉じた部分パスの最初と最後の部分はつなぎ、全体が線なら
/// 始めの点で始まり終わる開いた線にする（Chrome と同じ）。区間は画素が届きうるタイルごとに切って足し（ADR-186 (1)。
/// [`crate::raster::hair::hair_tile_edges`]）、画素がタイルの中身と要る範囲にかからない区間は足さない（範囲に依らない）。
/// 区間ごとに `cost::PLAN_EDGE` を、選んだタイルごとに [`HAIR_TILE`] を払う。
fn hair_edges(
    path: PathRef<'_>,
    t: &Transform,
    hp: HairParts<'_, '_>,
    bufs: [&mut PolyBuf<'_>; 4],
    edges: &mut MVec<'_, Edge>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let [poly, scratch, dashbuf, head] = bufs;
    let HairParts { pen, dashes, cull, grid, reach } = hp;
    let mut push = |a: Point, b: Point| -> Result<(), Error> {
        budget.spend(cost::PLAN_EDGE)?;
        crate::raster::hair::hair_tile_edges(a, b, &grid, budget, &mut |e| edges.push(e))
    };
    let Some(d) = dashes else { return hair_solid(path, t, hair_cap_ext(pen), reach, budget, &mut push) };
    // 部分パスの点は描く座標系（[`Flat::Hair`]）
    subpaths(path, t, Flat::Hair, reach, poly, Some(t), budget, &mut |line, closed| {
        dash_polyline(
            line,
            closed,
            true,
            d,
            dashbuf,
            head,
            budget,
            Some(&|a, b| cull.range(a, b)),
            &mut |piece, piece_closed| {
                if !cull.visible(piece.pts, piece_closed, budget)? {
                    return Ok(());
                }
                hair_polyline(piece, pen, scratch, budget, &mut push)
            },
        )
    })
}

/// 細い線の実線の区間（ADR-183・ADR-184）：部分パスの頭で先を読んで端を決め（[`HairEnds`]）、区間を描く座標系の曲線にし
/// （[`hair_curves`]）、最初の区間の始めと最後の区間の終わりを `ext` だけ延ばしてから分けて、弦を `push` に渡す。閉じた
/// 部分パスは閉じの区間（今の点から始めの点へ。端を延ばした部分パスは延ばした点どうし）を足し、描く区間のない閉じた部分
/// パス（`M p Z`）は閉じの区間の両端を延ばす。続く閉じは何もしない。区間ごとに `cost::OP_STEP` を、曲線の区間は
/// `cost::FLATTEN_CURVE` を払う。
fn hair_solid(
    path: PathRef<'_>,
    t: &Transform,
    ext: f64,
    reach: f64,
    budget: &Budget<'_>,
    push: &mut dyn FnMut(Point, Point) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut ends = HairEnds::new(ext);
    let mut it = path.segments();
    // 部分パスの始めの点と今の点（描く座標系。端を延ばしたら延ばした点）
    let (mut first, mut cur) = (Point::new(0.0, 0.0), Point::new(0.0, 0.0));
    let mut open = false;
    while let Some(seg) = it.next() {
        budget.spend(cost::OP_STEP)?;
        match seg {
            PathSeg::Move(p) => {
                ends.begin(it.ahead(), t, budget)?;
                first = hair_map(t, p);
                cur = first;
                open = true;
            }
            PathSeg::Close(..) => {
                if !open {
                    continue;
                }
                open = false;
                let mut line = HairCurve::Line([cur, first]);
                if ends.bare_close() {
                    hair_caps(&mut line, ext, true, true);
                }
                push(line.start_pt(), line.end_pt())?;
                cur = first;
            }
            _ => {
                let (st, en) = ends.next();
                if !matches!(seg, PathSeg::Line(..)) {
                    budget.spend(cost::FLATTEN_CURVE)?;
                }
                let mut cs = hair_curves(&seg, t, budget)?;
                if st || en {
                    budget.spend(cost::OP_STEP.saturating_mul(2))?;
                    cs.cap(ext, st, en);
                }
                for (i, c) in cs.as_slice().iter().enumerate() {
                    if i == 0 && st {
                        first = c.start_pt();
                    }
                    let mut prev = c.start_pt();
                    hair_curve_flatten(c, reach, budget, &mut |p| {
                        push(prev, p)?;
                        prev = p;
                        Ok(())
                    })?;
                    cur = prev;
                }
            }
        }
    }
    Ok(())
}

/// 破線の部分を落とすかを決める箱（線を作る座標系から描く座標系への変形と、見る箱）。
struct Cull {
    to_dev: Transform,
    view: View,
}

impl Cull {
    /// 部分の折れ線のどれかの区間が見る箱にかかるか（点ごとに払う）。見積もりの数え（[`in_view`]）と同じく、区間そのものが
    /// 箱と交わるかで見る（外接矩形で見ると、箱の角の外を斜めに通る区間を作ってしまい、見積もりを超える。単位 1・2 の
    /// レビュー）。箱にかからない区間の外形は、要る範囲から 2 画素より外にある。
    fn visible(&self, piece: &[Point], closed: bool, budget: &Budget<'_>) -> Result<bool, Error> {
        let n = piece.len();
        let count = if closed { n } else { n.saturating_sub(1) };
        if n == 1 {
            budget.spend(cost::OP_STEP)?;
            let p = self.to_dev.apply(piece.first().copied().unwrap_or(Point::new(0.0, 0.0)));
            return Ok(self.view.meets(p.x, p.y, p.x, p.y));
        }
        for k in 0..count {
            budget.spend(cost::OP_STEP.saturating_mul(2))?;
            let next = k.saturating_add(1);
            let (Some(&a), Some(&b)) = (piece.get(k), piece.get(if next >= n { 0 } else { next })) else { continue };
            let (a, b) = (self.to_dev.apply(a), self.to_dev.apply(b));
            if self.view.inside_fraction(a, b) > 0.0 || (a == b && self.view.meets(a.x, a.y, a.x, a.y)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Cull {
    /// 線を作る座標系の区間 a → b のうち見る箱にかかる所（区間の割合。かからなければ None）。見積もりと同じ切り方
    /// （[`View::clip`]）。有限でなければ全体。
    fn range(&self, a: Point, b: Point) -> Option<(f64, f64)> {
        let (p, q) = (self.to_dev.apply(a), self.to_dev.apply(b));
        if !p.finite() || !q.finite() {
            return Some((0.0, 1.0));
        }
        if p == q {
            return if self.view.meets(p.x, p.y, p.x, p.y) { Some((0.0, 1.0)) } else { None };
        }
        let (c0, c1) = self.view.clip(p, q)?;
        let (dx, dy) = (q.x - p.x, q.y - p.y);
        let frac = |c: Point| if dx.abs() >= dy.abs() { (c.x - p.x) / dx } else { (c.y - p.y) / dy };
        let (u0, u1) = (frac(c0), frac(c1));
        if !(u0.is_finite() && u1.is_finite()) {
            return Some((0.0, 1.0));
        }
        let (lo, hi) = if u0 <= u1 { (u0, u1) } else { (u1, u0) };
        Some((math::max(lo, 0.0), math::min(hi, 1.0)))
    }
}

/// 1 本の部分パスの線（破線があれば部分ごと。見る箱にかからない部分は作らない）。`whole_open` は、閉じた部分パスの全体が
/// 1 本の破線に入るとき、始めの角をつながないか（[`joins_whole_dash`]）。`bufs` は破線の部分・最初の部分・まとめた
/// 点の置き場。
#[allow(clippy::too_many_arguments, reason = "置き場を分けて渡す")]
fn stroke_one(
    line: Poly<'_>,
    closed: bool,
    whole_open: bool,
    pen: &Pen,
    dashes: Option<&Dashes<'_>>,
    cull: &Cull,
    bufs: [&mut PolyBuf<'_>; 3],
    round_left: &mut u64,
    sink: &mut EdgeSink<'_, '_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let [dashbuf, head, scratch] = bufs;
    match dashes {
        None => stroke_polyline(line, closed, pen, scratch, budget, round_left, sink),
        Some(d) => dash_polyline(
            line,
            closed,
            whole_open,
            d,
            dashbuf,
            head,
            budget,
            Some(&|a, b| cull.range(a, b)),
            &mut |piece, piece_closed| {
                if !cull.visible(piece.pts, piece_closed, budget)? {
                    return Ok(());
                }
                stroke_polyline(piece, piece_closed, pen, scratch, budget, &mut *round_left, sink)
            },
        ),
    }
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
