//! 計画の段の filter の層（M4 の単位 D2。ADR-197・ADR-198）。見積もり（[`Tree::est_ops`]）と計画（[`Tree::plan_ops`]）が
//! 同じ歩きで `OP_FILTER_BEGIN`・`OP_FILTER_END` を扱う。
//!
//! - 枠（[`fx_geo`]。M4 の単位 D2b）：描く変形が軸に平行（線形の部分を f32 に丸めて b = c = 0）なら描く先の格子で求め、ほかは
//!   局所の面（ADR-198 (4)(a)）：中身を局所の画素の枠（[`DrawFrame`]）で計画し、プリミティブを局所の画素で求め、最後に
//!   双線形で描く先へ写す。FB で外の枠と箱を積んで枠を替え、FE で戻す
//! - filter の層は連鎖（M4 の単位 E1d。ADR-210）：FB の指す頭の使いと、続く区間の使い（[`crate::tree::FilterUse::segs`]）を、
//!   幾何が 1 つのプリミティブの並びにする。画素ごとの近道は、区間がみな色の関数だけの CSS の型紙の層（頭の使いの
//!   [`crate::tree::FilterUse::pixel`]。飛ばす filter を挟んで 2 つ以上の型紙に切れた続きも。[`fx_geo`]）。プリミティブと入力の
//!   数の上限（[`fx_caps`]）は層ごとの和の最大
//! - FB：filter の使いの幾何（[`crate::filter::geometry`]）と、今の要る範囲（局所の面は局所へ写したもの）から戻す後ろ向き
//!   （[`crate::filter::backward`]）で中身の要る範囲 S（源は filter の領域で切らないので、領域の外にも出うる）を求め、中身の層
//!   （群の層と同じ扱いで、和の上限は S）を積み、要る範囲を S にする
//! - FE：中身の層を下ろして中身の和の矩形 U を得て、外の要る範囲と枠を戻し、幾何と後ろ向きを求め直し、U から前向きで区域と
//!   遅れた値を、貪欲に区画を決める。出力の矩形（格子は最後の区域、局所の面はそれを描く先へ写したもの。∩ 描く先の上限）を
//!   描く先の層の和に足す
//! - 見積もりは見積もりの中身の箱（⊇ 計画の項目の箱）で同じに求めるので、区域・区画の数と大きさ・手間は計画と描く段の上限
//! - 要素を指す feImage の層（M4 の単位 E1c。ADR-209 (1)）：filter の中身のあと、FE の前に、`OP_IMAGE_BEGIN` から
//!   `OP_IMAGE_END` までの参照先の中身を、層の上限 Z（そのプリミティブの部分領域 ∩ 見える矩形 ∩ 後ろ向きの要る範囲）の層に
//!   描く。枠は filter の中身と同じ（格子か局所の面）。層は FE まで残り、FE がプリミティブの区画へ写す：層の山は中身の層 ＋
//!   残した層 ＋（描いている層の子の層か、区画）。連鎖の層では、区間の順に並ぶ feImage の層を、前に見つけた番号の次から探す
//!   （[`FxFrame`] の `cursor`。同じ型紙がくり返しても、層とプリミティブが 1 対 1 に並ぶ）

use super::{
    Area, DrawFrame, EstLayer, EstTiles, ITEM_FILTER_BEGIN, ITEM_FILTER_END, ITEM_IMAGE_BEGIN, ITEM_IMAGE_END,
    LAYER_ITEM_WORK, LEVEL_REQ_WORK, PlanCx, PlanLayer, SHADER_SPEND, SHADER_WORK, Totals, UNLIMITED, est_target,
    image, layer_item, plan_target, push_cost,
};
use crate::budget::Budget;
use crate::cost;
use crate::error::{Error, Resource, Stage};
use crate::filter::{self, PlanFilter, PlanPrim};
use crate::geom::Transform;
use crate::mem::{MVec, Plain};
use crate::raster::{Payer, PixelBox};
use crate::tree::filter::{FILTER_CSS, P_DROP_SHADOW};
use crate::tree::{Op, Tree};

/// filter の層の積み上げの 1 段（外の要る範囲と格子・外の枠・画像の 1 行の見分けの箱・頭の使い・計画の filter と FB の項目の
/// 番号・残した feImage の層の数とバイト（バイトは見積もりだけ。M4 の単位 E1c）・次の feImage の層を探し始めるプリミティブの
/// 番号（[`filter::image_zone`]。M4 の単位 E1d）・自分か外の filter に feDisplacementMap が
/// あるか（見積もりだけ。1 なら走査の幅を中身の層の幅で数える。M4 の単位 E2c））。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct FxFrame {
    prev: PixelBox,
    grid: PixelBox,
    frame: DrawFrame,
    rows: [i64; 2],
    fuse: u32,
    fi: u32,
    item: u32,
    layers: u32,
    parked: u64,
    cursor: u32,
    /// [`F_MAPS`]・[`F_FINE`]・[`F_IMAGE`]
    flags: u32,
}

impl Plain for FxFrame {}

/// 自分か外の filter に、要る範囲を広げる feDisplacementMap がある（見積もりだけが見る。M4 の単位 E2c）。
const F_MAPS: u32 = 1;
/// 最後の写しの重みを実数にする（計画だけが見る。[`filter::COPY_REAL`]）。
const F_FINE: u32 = 2;
/// 要素を指す feImage の層を開いている（計画だけが見る）。
const F_IMAGE: u32 = 4;

/// [`FxFrame`] の大きさ。
pub(super) const FX_FRAME_BYTES: u64 = size_of::<FxFrame>() as u64;

/// [`fx_geo`] の手間（変形の積・逆・列の長さ。見積もり・計画・据える clip の矩形がそれぞれ払う）。
pub(super) const FX_GEO_WORK: u64 = cost::OP_STEP * 16;

/// 局所の面の画素の数の上限（描く先の画素の数に対する倍。版に入る定数。ADR-198 (4)(a)）。
const LOCAL_AREA: f64 = 4.0;

/// filter の使いの描く枠（M4 の単位 D2b）。
#[derive(Debug, Clone, Copy)]
pub(super) enum FxGeo {
    /// 描く先の格子（D2a）：幾何は描く変形 `m`、中身は外の枠のまま。`ms` は feMorphology の半径に掛ける倍率（`m` の拡大に、外の
    /// 局所の面の比 [`DrawFrame::morph`] を掛けて f32 に丸めたもの。局所の面の中でなければ `m` の拡大のまま）
    Grid { m: Transform, ms: [f32; 2] },
    /// 局所の面：幾何は `d`（diag(sx, sy) と整数のずらし）、中身の枠は利用者 → 局所 `pre`（D'·T⁻¹）と使いの変形 `base` から
    /// 作る（[`FxGeo::inner`]）、描く先 → 局所は `inv`（R⁻¹）、局所 → 描く先は `r`（R）。`ms` は feMorphology の半径に掛ける
    /// 倍率（[`morph_local`] の f32 の値。面を縮めた軸は面の倍率を f32 に丸めたもの：半径の式が f32 で掛ける）
    Local { d: Transform, pre: Transform, base: Transform, inv: Transform, r: Transform, ms: [f32; 2] },
    /// 描かない（描く変形が逆にできないか有限でない）。中身の要る範囲は空、枠は外のまま
    Skip,
}

impl FxGeo {
    /// 幾何の変形（描かないなら None）。
    pub(super) fn m(&self) -> Option<Transform> {
        match self {
            FxGeo::Grid { m, .. } => Some(*m),
            FxGeo::Local { d, .. } => Some(*d),
            FxGeo::Skip => None,
        }
    }

    /// feMorphology の半径に掛ける倍率（軸ごと。[`filter::geometry`]）。
    pub(super) fn morph(&self) -> [f64; 2] {
        match self {
            FxGeo::Grid { ms: [x, y], .. } | FxGeo::Local { ms: [x, y], .. } => [f64::from(*x), f64::from(*y)],
            FxGeo::Skip => [0.0, 0.0],
        }
    }

    /// 局所の面が描く先より細かい（最後の写しが縮む。[`filter::squeezed`]）。
    fn squeezed(&self) -> bool {
        matches!(self, FxGeo::Local { inv, .. } if filter::squeezed(inv))
    }

    /// 中身の枠（`frame` は [`fx_geo`] に渡した外の枠。格子と描かないものは外の枠のまま）。局所の面の枠の局所 → 描く先
    /// （キャンバス）とその逆は外の枠の分と積む（non-scaling の線の外形を描く先で作る）。
    pub(super) fn frame(&self, frame: &DrawFrame) -> DrawFrame {
        match self {
            FxGeo::Local { d, pre, base, inv, r, ms } => DrawFrame {
                pre: *pre,
                post: frame.post.then(r),
                back: inv.then(&frame.back),
                base: *base,
                base_map: *d,
                scale: frame.scale,
                morph: [morph_ratio(ms[0], d.a), morph_ratio(ms[1], d.d)],
                uniform: false,
                local: true,
                ink: true,
            },
            _ => *frame,
        }
    }

    /// 中身の枠と、外の要る範囲 `need` に対するプリミティブの座標系の出力の要る範囲と、何も折り返さないタイルを決める Chrome の
    /// 境の要る範囲（局所の面は写した外接矩形のまま。[`filter::plan_back`]）。
    fn inner(&self, frame: &DrawFrame, need: PixelBox) -> (DrawFrame, PixelBox, PixelBox) {
        match self {
            FxGeo::Grid { .. } => (*frame, need, need),
            FxGeo::Local { inv, .. } => {
                (self.frame(frame), filter::local_need(need, inv), filter::local_bound(need, inv))
            }
            FxGeo::Skip => (*frame, PixelBox::EMPTY, PixelBox::EMPTY),
        }
    }

    /// 外の要る範囲 `need` に対する出力の要る範囲の、余白も丸めの残りもないもの（[`filter::OutEdge`]。`read`：中身に要る範囲）。
    fn edge(&self, need: PixelBox, read: PixelBox) -> filter::OutEdge {
        match self {
            FxGeo::Grid { .. } => filter::OutEdge { need, local: None, read },
            FxGeo::Local { inv, r, .. } => filter::OutEdge { need, local: Some([*r, *inv]), read },
            FxGeo::Skip => filter::OutEdge { need: PixelBox::EMPTY, local: None, read },
        }
    }

    /// 中の格子（局所の面は外の格子を局所へ写した外接矩形。範囲に依らない）。
    fn grid(&self, grid: PixelBox) -> PixelBox {
        match self {
            FxGeo::Local { inv, .. } => filter::map_box(grid, inv),
            _ => grid,
        }
    }

    /// 局所の面の最後の写しの重み（[`PlanFilter::copy`]）：ほとんど整数の移動の写しなら最近傍、ほかは開いたときの印 `flags`
    /// （[`F_FINE`]）のとおり。`s`：中身に要る範囲（中身の和はこの内）、`b`：外の要る範囲（根ならキャンバス）を写した箱（最後の値の
    /// 区域は、この 1 画素外までの内）、`last`：最後の値の印（どれも計画の値で、描く範囲に依らない）。中身を読まない値（`s` が空）は点が
    /// 決まる（[`filter::copies_nearest`]）。中身を読む値・端数でずれた値・feFlood のある filter の値は、点がこれらの箱のどこか
    /// （1 画素外まで）としか決まらないので、どこでも最近傍なら最近傍、点しだいなら実数の重みにする（最近傍とも 1/16 とも大きくは
    /// 違わない。[`filter::copies_nearest_in`]）。端数でずれた値は、倍率と傾きが窓の中なら、どこも窓の外でも実数の重み（層の左上に端数の
    /// ずらしの残りが入り、1/16 に切り捨てると隣の画素が混ざる）。data: の画像のある filter は、窓の中でも実数の重み。ADR-246 (8)。
    fn copy(&self, s: PixelBox, b: PixelBox, last: LastValue, flags: u32) -> u32 {
        let FxGeo::Local { d, r, .. } = self else { return filter::COPY_SIXTEENTHS };
        let near = if s.is_empty() && !last.frac && !last.flood {
            Some(filter::copies_nearest(r, crate::geom::Point { x: d.e, y: d.f }))
        } else {
            filter::copies_nearest_in(r, filter::expand(s.union(&b), 1, 1))
        };
        match near {
            Some(true) if !last.image => filter::COPY_NEAR,
            Some(false) if flags & F_FINE == 0 && !(last.frac && filter::nearly_moves(r)) => filter::COPY_SIXTEENTHS,
            _ => filter::COPY_REAL,
        }
    }

    /// 最後の写し（最後の区域 `o` と外の要る範囲 `need` から。局所の面は描く先へ写した矩形と R⁻¹。重みの選び方は、手間も
    /// 矩形も変えないので、ここでは決めない）。
    fn fin(&self, o: PixelBox, need: PixelBox) -> filter::Final {
        match self {
            FxGeo::Local { r, inv, .. } => filter::Final {
                out: filter::local_out(o, r, need),
                inv: Some(*inv),
                copy: filter::COPY_SIXTEENTHS,
                tight: filter::GEOM,
            },
            FxGeo::Grid { .. } => {
                filter::Final { out: o, inv: None, copy: filter::COPY_SIXTEENTHS, tight: filter::GEOM }
            }
            FxGeo::Skip => {
                filter::Final { out: PixelBox::EMPTY, inv: None, copy: filter::COPY_SIXTEENTHS, tight: filter::GEOM }
            }
        }
    }
}

/// 最後の写しの重みを選ぶのに見る、filter の値の印（[`FxGeo::copy`]）。
#[derive(Debug, Clone, Copy)]
struct LastValue {
    /// 最後の値が、端数の feOffset から値を通すだけの段だけを挟んだものか（[`filter::PlanPrim::vfrac`]）
    frac: bool,
    /// feFlood があるか（混ぜると、Chrome が写す層の左上が塗りつぶしの箱の角へ動く）
    flood: bool,
    /// data: の画像の feImage があるか（Chrome は画像を描く先へ直に写し、拡大した画像も、原点に置かない画像も最近傍にしない）
    image: bool,
}

/// feMorphology の倍率（f32）と面の倍率 `s` の比（[`DrawFrame::morph`]。有限の正の数でなければ 1）。
pub(super) fn morph_ratio(ms: f32, s: f64) -> f64 {
    let q = f64::from(ms) / s;
    if q.is_finite() && q > 0.0 { q } else { 1.0 }
}

/// 局所の面の feMorphology の倍率（軸ごと。ADR-212 (1)(a)）：描く変形 `m`（外の枠の画素への変形）に、外の局所の面の比
/// （[`DrawFrame::morph`]：Chrome の f32 の倍率 ÷ 面の倍率）を掛けてから [`filter::morph_scale`] で求める（外の層の倍率を掛けた、
/// 層からの相対の変形で求める。外が局所の面でなければ比は 1 で、`m` のまま）。幾何（面の向きと大きさ）は変えない。
fn morph_local(m: &Transform, frame: &DrawFrame) -> Option<[f32; 2]> {
    let [qx, qy] = frame.morph;
    filter::morph_scale(&Transform { a: m.a * qx, b: m.b * qy, c: m.c * qx, d: m.d * qy, ..*m })
}

/// filter の層（頭の使い `fuse`。区間はみな同じ要素のもので、変形は同じ）の描く枠（外の枠 `frame`）：描く変形 M =
/// frame.place(使い.transform) の線形の部分を f32 に丸めて b = c = 0 なら格子。区間がみな CSS の色の関数だけの型紙
/// （[`FilterDef::per_pixel`](crate::tree::filter::FilterDef)）の層（頭の使いの
/// [`FilterUse::pixel`](crate::tree::FilterUse)）も、回転・斜めの下で格子（描く先の画素ごと。ADR-207 (8)。幾何は M の
/// ずらしだけ）。ほかは局所の面：sx・sy は M の列の長さ（sx·sy > 4·|det M| なら大きい方（同じなら sx）を縮めて積を
/// 4·|det M| にする。比べるのは (sx / det)·sy と 4 で、積があふれても頭打ちが効く）、局所の画素 = diag(sx, sy) · 利用者の座標
/// − k（格子は利用者の座標の原点に揃う）。k は描く先の原点を局所へ写した点を整数に丸めたもの（範囲に依らない。描く先の近くの
/// 局所の座標を小さく保つ：利用者の座標が大きい文書でも幾何の箱（±2²² 画素）で切られない。D2b1 の 1 回目のレビュー）。det が 0
/// か、どれかが有限でないか逆にできなければ描かない。feMorphology の半径の倍率は、外の枠の比（[`DrawFrame::morph`]）を掛けた描く
/// 変形から求める（格子は対角、局所の面は [`morph_local`]。面を縮めた軸は面の倍率。ADR-212 (1)(a)）。払うのは [`FX_GEO_WORK`]。
pub(super) fn fx_geo(tree: &Tree, fuse: u32, frame: &DrawFrame, budget: &Budget<'_>) -> Result<FxGeo, Error> {
    budget.spend(FX_GEO_WORK)?;
    let Some(u) = tree.fuses.as_slice().get(fuse as usize) else { return Ok(FxGeo::Skip) };
    let m = frame.place(&u.transform);
    // CSS の色の関数だけの層（型紙 1 つか、間の url の filter を飛ばして続くもの）は、回転・斜めの下でも描く先の画素ごとに
    // 求める（Chrome と同じ。ADR-207 (8)。url の filter の連鎖の頭に畳んだものは、連鎖と同じ枠）
    if u.pixel != 0 {
        // 色の関数は幾何の拡大を使わず、領域は限りなし（ADR-198 (4)(b)）：線形の部分を単位にして渡す（90° の回転の a = d = 0
        // でも領域を空にしない。E1a の 1 回目のレビュー）。逆にできない・有限でない変形は局所の面と同じく描かない
        // 行列式があふれる（∞）大きな変形も、格子の道と同じく描く（成分が有限で逆にできればよい。2 回目のレビュー）
        let det = m.det();
        let finite = [m.a, m.b, m.c, m.d, m.e, m.f].iter().all(|v| v.is_finite());
        if !(finite && !det.is_nan() && det != 0.0) {
            return Ok(FxGeo::Skip);
        }
        let m = Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: m.e, f: m.f };
        return Ok(FxGeo::Grid { m, ms: [1.0, 1.0] });
    }
    if m.b as f32 == 0.0 && m.c as f32 == 0.0 {
        // 外の局所の面の中（変形のない子・translate だけの子）は、外の層の Chrome の倍率を受け継ぐ（比が 1 なら値はそのまま）
        let [qx, qy] = frame.morph;
        return Ok(FxGeo::Grid { m, ms: [(m.a * qx) as f32, (m.d * qy) as f32] });
    }
    let det = m.det().abs();
    let (sx, sy) = (crate::math::hypot(m.a, m.b), crate::math::hypot(m.c, m.d));
    if det.is_nan() || det <= 0.0 || !det.is_finite() || !sx.is_finite() || !sy.is_finite() {
        return Ok(FxGeo::Skip);
    }
    // sx·sy ≥ det（Hadamard）なので比は 1 以上。縮めた辺は 4 · (det / 他方)（≤ 4 · 自分なので、あふれれば下で描かない）
    // feMorphology の半径に掛ける倍率は Chrome の f32 の式で（ADR-212 (1)(a)。求まらなければ面の倍率）。縮めた軸は面の倍率のまま
    let k = morph_local(&m, frame).unwrap_or([sx as f32, sy as f32]);
    let (sx, sy, ms) = if sx / det * sy <= LOCAL_AREA {
        (sx, sy, k)
    } else if sx >= sy {
        let s = LOCAL_AREA * (det / sy);
        (s, sy, [s as f32, k[1]])
    } else {
        let s = LOCAL_AREA * (det / sx);
        (sx, s, [k[0], s as f32])
    };
    let (Some(ti), Some(mi)) = (u.transform.invert(), m.invert()) else { return Ok(FxGeo::Skip) };
    let s = Transform { a: sx, b: 0.0, c: 0.0, d: sy, e: 0.0, f: 0.0 };
    // 描く先の原点の局所の点（ずらす前）を整数に丸めて引く
    let o = s.then(&mi);
    let (kx, ky) = ((o.e + 0.5).floor(), (o.f + 0.5).floor());
    let d = Transform { e: -kx, f: -ky, ..s };
    let dinv = Transform { a: 1.0 / sx, b: 0.0, c: 0.0, d: 1.0 / sy, e: kx / sx, f: ky / sy };
    let pre = d.then(&ti);
    let (inv, r) = (d.then(&mi), m.then(&dinv));
    if !(d.finite() && dinv.finite() && pre.finite() && inv.finite() && r.finite()) {
        return Ok(FxGeo::Skip);
    }
    Ok(FxGeo::Local { d, pre, base: u.transform, inv, r, ms })
}

/// [`fx_caps`] の、型紙ごとの数の一時の表のバイト（どこかの要素が参照する filter の型紙は、描かれなくても載る）。
pub(super) fn caps_bytes(tree: &Tree) -> u64 {
    if tree.fuses.is_empty() { 0 } else { (tree.filters.len() as u64).saturating_mul(16) }
}

/// 層 1 つのプリミティブの数と入力の数の最大（filter の幾何の一時の置き場の容量）：層ごとに、区間（[`crate::tree::FilterUse`]。
/// 頭の `segs` 個）の型紙のプリミティブと入力の数の和（M4 の単位 E1d。ADR-210 (1)）。feDropShadow は計画の 3 つのプリミティブ
/// （入力は 4 つ）に広げるので、1 つにつきプリミティブ 2 つと入力 3 つを足す（M4 の単位 E1b）。前に url の filter の区間がある、
/// SourceAlpha を読む url の filter の区間は、前の結果の α を作る色の段（プリミティブ 1 つと入力 1 つ）を足す。型紙ごとの数は
/// 1 度だけ数えて一時の表（型紙 1 つに 16 バイト。[`caps_bytes`]）に置き、使いは 1 つに 1 歩で足す（手間は型紙・プリミティブ・使いの数に
/// 比例する：使いごとに型紙のプリミティブをなめない）。
pub(super) fn fx_caps<'b>(tree: &Tree, budget: &'b Budget<'b>) -> Result<[u64; 2], Error> {
    if tree.fuses.is_empty() {
        return Ok([0, 0]);
    }
    let prims = tree.prims.as_slice();
    let defs = tree.filters.as_slice();
    // 型紙ごとの、計画のプリミティブの数と入力の数（型紙の番号 × 2 と、その次）
    let mut counts: MVec<'b, u64> = MVec::with_capacity(budget, defs.len().saturating_mul(2))?;
    for d in defs {
        budget.spend(cost::OP_STEP)?;
        let start = d.prims[0] as usize;
        let (mut sum, mut drops) = (0u64, 0u64);
        let all = prims.get(start..start.saturating_add(d.prims[1] as usize)).unwrap_or(&[]);
        let mut pay = Payer::new(budget, all.len() as u64, cost::OP_STEP);
        for p in all {
            pay.step()?;
            sum = sum.saturating_add(u64::from(p.inputs[1]));
            drops = drops.saturating_add(u64::from(p.kind == P_DROP_SHADOW));
        }
        counts.push(u64::from(d.prims[1]).saturating_add(drops.saturating_mul(2)))?;
        counts.push(sum.saturating_add(drops.saturating_mul(3)))?;
    }
    let counts = counts.as_slice();
    let (mut np, mut ni) = (0u64, 0u64);
    // 今の層の和と、url の filter の区間があったか（使いは層ごとに続けて並ぶ：頭の `segs` が 0 でない）
    let (mut cp, mut ci, mut had_url) = (0u64, 0u64, false);
    let uses = tree.fuses.as_slice();
    let mut pay = Payer::new(budget, uses.len() as u64, cost::OP_STEP);
    for u in uses {
        pay.step()?;
        if u.segs != 0 {
            (cp, ci, had_url) = (0, 0, false);
        }
        let at = (u.def as usize).saturating_mul(2);
        let n = counts.get(at).copied().unwrap_or(0);
        let i = counts.get(at.saturating_add(1)).copied().unwrap_or(0);
        let url = defs.get(u.def as usize).filter(|d| d.kind != FILTER_CSS);
        let alpha = u64::from(had_url && url.is_some_and(|d| d.reads & crate::tree::filter::READS_ALPHA != 0));
        had_url |= url.is_some();
        cp = cp.saturating_add(n).saturating_add(alpha);
        ci = ci.saturating_add(i).saturating_add(alpha);
        np = np.max(cp);
        ni = ni.max(ci);
    }
    Ok([np, ni])
}

/// filter の層の一時の置き場のバイト（見積もりの幾何の置き場・要る範囲・空けた区画・積み上げと、据える clip の矩形を求める
/// 間の枠の積み上げ（仕事ごと。M4 の単位 D2b）。計画の置き場はこの内）。`has` は filter の使いがあること（プリミティブのない
/// filter だけでも、空けた区画と積み上げの置き場は取る：D2a の 1 回目のレビューの重大）。
pub(super) fn fx_scratch_bytes(caps: [u64; 2], depth: u64, has: bool) -> u64 {
    let [np, ni] = caps;
    if !has {
        return 0;
    }
    np.saturating_mul(filter::PRIM_BYTES)
        .saturating_add(ni.saturating_mul(4))
        .saturating_add(np.saturating_mul(size_of::<PixelBox>() as u64))
        .saturating_add(np.saturating_mul(2).saturating_add(2).saturating_mul(4))
        .saturating_add(depth.saturating_mul(FX_FRAME_BYTES))
        .saturating_add(depth.saturating_mul(FRAME_BYTES))
}

/// [`DrawFrame`] の大きさ（据える clip の矩形を求める間の枠の積み上げ）。
pub(super) const FRAME_BYTES: u64 = size_of::<DrawFrame>() as u64;

/// filter の使い 1 つ（プリミティブ `n` 個・入力 `ni` 個）に計画の段が払う手間の上限（FB と FE で枠・幾何・要る範囲の
/// 置き場・後ろ向きを 2 度、FE で前向きと区画。filter の表と積み上げの push。据える clip の矩形を求める間の枠と積み上げ。
/// 項目と層の記録の push は層の項目と群の数で数える）。
pub(super) const fn plan_work(n: u64, ni: u64) -> u64 {
    let once = cost::OP_STEP
        .saturating_mul(8)
        .saturating_add(FX_GEO_WORK)
        .saturating_add(filter::geometry_work(n, ni))
        .saturating_add(n.saturating_mul(push_cost(size_of::<PixelBox>() as u64)))
        .saturating_add(filter::zone_work(n, ni));
    once.saturating_mul(2)
        .saturating_add(push_cost(filter::FILTER_BYTES))
        .saturating_add(push_cost(FX_FRAME_BYTES))
        .saturating_add(FX_GEO_WORK)
        .saturating_add(push_cost(FRAME_BYTES))
}

/// 要素を指す feImage の層 1 つ（使いのプリミティブ `n` 個・入力 `ni` 個）に計画の段が払う手間の上限（枠・幾何・要る範囲の
/// 置き場・後ろ向きを 1 度と、プリミティブを探す歩み。項目と層の記録の push は層の項目と群の数で数える。M4 の単位 E1c）。
pub(super) const fn image_plan_work(n: u64, ni: u64) -> u64 {
    cost::OP_STEP
        .saturating_mul(8)
        .saturating_add(FX_GEO_WORK)
        .saturating_add(filter::geometry_work(n, ni))
        .saturating_add(n.saturating_mul(push_cost(size_of::<PixelBox>() as u64)))
        .saturating_add(filter::zone_work(n, ni))
        .saturating_add(n.saturating_mul(cost::OP_STEP))
}

/// 描く段が FB に払う決まった手間（項目・層の記録と要る範囲の push・走査の窓）。
pub(crate) const FB_WORK: u64 =
    LAYER_ITEM_WORK.saturating_add(push_cost(size_of::<PixelBox>() as u64)).saturating_add(cost::OP_STEP * 4);

/// 範囲の見積もりと描く段が filter のある計画で 1 度払う、filter の置き場（要る範囲の積み上げとプリミティブの箱。範囲の
/// 見積もりは残した feImage の層のバイトの積み上げも）を取る手間。
pub(crate) const FX_REGION_ONCE: u64 = cost::ALLOC_STEP * 3;

/// 描く段が FE に払う決まった手間（層と要る範囲を下ろし、置き場を分ける）。
pub(crate) const FE_WORK: u64 = cost::OP_STEP * 8;

/// 描く段が FE で残した feImage の層 1 つに払う手間（数えて下ろす。M4 の単位 E1c）。
pub(crate) const IMAGE_KEEP_WORK: u64 = cost::OP_STEP * 2;

/// 描く段の filter の層の一時の置き場（行の置き場 2 本・プリミティブの箱・色の段の並び・要る範囲の積み上げと、範囲の見積もりが
/// 並べて持つ残した層のバイトの積み上げ）の手間と確保。範囲の見積もりと全体の見積もりが同じ式。
pub(crate) fn filter_frame(row_len: u64, max_prims: u64, depth: u64) -> (u64, u64) {
    if row_len == 0 && max_prims == 0 && depth == 0 {
        return (0, 0);
    }
    let rows = row_len.saturating_mul(2).saturating_mul(8);
    let work = cost::fill(rows).saturating_add(cost::ALLOC_STEP.saturating_mul(4)).saturating_add(cost::OP_STEP);
    let bytes = rows
        .saturating_add(max_prims.saturating_mul(filter::WORK_BYTES))
        .saturating_add(max_prims.saturating_mul(filter::LEVEL_BYTES))
        .saturating_add(depth.saturating_mul(size_of::<PixelBox>() as u64))
        .saturating_add(depth.saturating_mul(size_of::<u64>() as u64));
    (work, bytes)
}

/// 範囲の見積もりと描く段が FE で [`filter::layout`]・[`filter::work_of`] の前に払う手間（歩み `n` 個：`layout` はプリミティブ
/// 1 つに 1 歩、`work_of` はプリミティブ 1 つと feMerge の入力 1 つに 1 歩）。
pub(crate) fn pay_layout(budget: &Budget<'_>, n: u64) -> Result<(), Error> {
    let mut pay = Payer::new(budget, n, filter::LAYOUT_STEP);
    pay.steps(n)
}

/// 見積もりの filter の置き場（幾何の一時の置き場・要る範囲・空けた区画・積み上げ）。
pub(super) struct EstFx<'b> {
    prims: MVec<'b, PlanPrim>,
    inputs: MVec<'b, u32>,
    needs: MVec<'b, PixelBox>,
    free: MVec<'b, u32>,
    stack: MVec<'b, FxFrame>,
    /// 開いている feImage の層の数（入れ子の鎖に沿って。描く段の要る範囲の積み上げは filter の層とこれの和。M4 の単位 E1c）
    images_open: u64,
}

impl<'b> EstFx<'b> {
    /// 要素を指す feImage の層の中か（層の中の画像は pattern のタイルの中と同じ道で写す：[`PlanFx::in_image`]）。
    pub(super) fn in_image(&self) -> bool {
        self.images_open > 0
    }

    /// 容量 `caps`（[`fx_caps`]）と積み上げの深さ `depth` の置き場（filter の使いがなければ（`has` が偽）取らない）。
    pub(super) fn new(caps: [u64; 2], depth: usize, has: bool, b: &'b Budget<'b>) -> Result<EstFx<'b>, Error> {
        let [np, ni] = caps;
        if !has {
            return Ok(EstFx {
                prims: MVec::new(b),
                inputs: MVec::new(b),
                needs: MVec::new(b),
                free: MVec::new(b),
                stack: MVec::new(b),
                images_open: 0,
            });
        }
        let c = |n: u64| usize::try_from(n).map_err(|_| b.too_large());
        Ok(EstFx {
            prims: MVec::with_capacity(b, c(np)?)?,
            inputs: MVec::with_capacity(b, c(ni)?)?,
            needs: MVec::with_capacity(b, c(np)?)?,
            free: MVec::with_capacity(b, c(np.saturating_mul(2).saturating_add(2))?)?,
            stack: MVec::with_capacity(b, depth)?,
            images_open: 0,
        })
    }
}

/// filter の層（頭の使い `fuse`）の幾何（描く枠 `geo` のプリミティブの座標系への変形。描かないなら何も足さない）を `prims`・`inputs` の後ろに足し、
/// Chrome の境の要る範囲 `bound` で何も折り返さないタイルを決め、出力の要る範囲 `need`（プリミティブの座標系）から戻す
/// 後ろ向きを `needs` に書く（[`filter::plan_back`]）。filter の領域と、中身の要る範囲（領域で
/// 切らない。領域が空ならプリミティブを足さないので空）を返す。
#[allow(clippy::too_many_arguments, reason = "見積もりと計画の置き場を分けて渡す")]
fn source(
    tree: &Tree,
    fuse: u32,
    geo: &FxGeo,
    need: PixelBox,
    bound: PixelBox,
    prims: &mut MVec<'_, PlanPrim>,
    inputs: &mut MVec<'_, u32>,
    needs: &mut MVec<'_, PixelBox>,
    budget: &Budget<'_>,
) -> Result<(PixelBox, PixelBox, usize), Error> {
    budget.spend(cost::OP_STEP)?;
    let Some(m) = geo.m().filter(|_| (fuse as usize) < tree.fuses.len()) else {
        needs.clear();
        return Ok((PixelBox::EMPTY, PixelBox::EMPTY, prims.len()));
    };
    let at = prims.len();
    let fr = filter::geometry(tree, fuse, &m, geo.morph(), prims, inputs, budget)?;
    let n = prims.len().saturating_sub(at);
    needs.clear();
    for _ in 0..n {
        needs.push(PixelBox::EMPTY)?;
    }
    let ps = prims.as_mut_slice().get_mut(at..).unwrap_or(&mut []);
    let src = filter::plan_back(ps, inputs.as_slice(), need, bound, needs.as_mut_slice(), budget)?;
    // 照明の法線の枠を縮める側を決める（M4 の単位 E2d）
    filter::light::frames((tree, fuse, &m), ps, inputs.as_slice(), bound, needs.as_mut_slice(), budget)?;
    Ok((fr, if src.is_empty() { PixelBox::EMPTY } else { src }, at))
}

impl Tree {
    /// 見積もりの FB：中身の要る範囲 S を求め、中身の層（上限 S）を積む。中の箱と枠を返す。
    #[allow(clippy::too_many_arguments, reason = "見積もりの途中の置き場をまとめて渡す")]
    pub(super) fn est_fx_begin(
        &self,
        op: &Op,
        frame: &DrawFrame,
        area: Area,
        fx: &mut EstFx<'_>,
        open: &mut MVec<'_, EstLayer>,
        tot: &mut Totals,
        budget: &Budget<'_>,
    ) -> Result<(Area, DrawFrame), Error> {
        fx.prims.clear();
        fx.inputs.clear();
        let geo = fx_geo(self, op.a, frame, budget)?;
        let (inner, need, bound) = geo.inner(frame, area.need);
        let (_, s, _) = source(self, op.a, &geo, need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, budget)?;
        let mut flags = fx.stack.as_slice().last().map_or(0, |f| f.flags);
        for p in fx.prims.as_slice() {
            budget.spend(cost::OP_STEP)?;
            if filter::disp::spreading(p) {
                flags |= F_MAPS;
            }
        }
        fx.stack.push(FxFrame {
            prev: area.need,
            grid: area.grid,
            frame: *frame,
            rows: [0; 2],
            fuse: op.a,
            fi: 0,
            item: 0,
            layers: 0,
            parked: 0,
            cursor: 0,
            flags,
        })?;
        let depth = open.last().map_or(0, |l| l.depth).saturating_add(1);
        open.push(EstLayer { union: PixelBox::EMPTY, child_peak: 0, depth, bpp: 0, active: 0, pad: [0; 6], limit: s })?;
        tot.layer_groups = tot.layer_groups.saturating_add(1);
        tot.layer_items = tot.layer_items.saturating_add(2);
        tot.layer_depth = tot.layer_depth.max(depth);
        tot.filter_depth = tot.filter_depth.max((fx.stack.len() as u64).saturating_add(fx.images_open));
        Ok((Area::new(geo.grid(area.grid), s), inner))
    }

    /// 見積もりの要素を指す feImage の層の始め（M4 の単位 E1c）：積み上げの頭の filter の使いの幾何と後ろ向きを求め直し、木の
    /// プリミティブ `op.a` の層の上限 Z を求め、層（上限 Z）を積む。中の箱（要る範囲は Z。枠は filter の中身のまま）を返す。
    pub(super) fn est_image_begin(
        &self,
        op: &Op,
        area: Area,
        fx: &mut EstFx<'_>,
        open: &mut MVec<'_, EstLayer>,
        tot: &mut Totals,
        budget: &Budget<'_>,
    ) -> Result<Area, Error> {
        let Some(f) = fx.stack.last().copied() else { return Ok(Area::new(area.grid, PixelBox::EMPTY)) };
        fx.prims.clear();
        fx.inputs.clear();
        let geo = fx_geo(self, f.fuse, &f.frame, budget)?;
        let (_, need, bound) = geo.inner(&f.frame, f.prev);
        source(self, f.fuse, &geo, need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, budget)?;
        let (n, ni) = (fx.prims.len() as u64, fx.inputs.len() as u64);
        let (z, j) = filter::image_zone(fx.prims.as_slice(), fx.needs.as_slice(), op.a, f.cursor, budget)?;
        // 次の層は見つけたプリミティブの次から探す（計画と同じ）
        if let Some(top) = fx.stack.as_mut_slice().last_mut().filter(|_| j != u32::MAX) {
            top.cursor = j.saturating_add(1);
        }
        // 層の深さ：filter の中身の層の上に、残した層とこの層
        let depth = open.last().map_or(0, |l| l.depth).saturating_add(u64::from(f.layers)).saturating_add(1);
        open.push(EstLayer { union: PixelBox::EMPTY, child_peak: 0, depth, bpp: 0, active: 0, pad: [0; 6], limit: z })?;
        fx.images_open = fx.images_open.saturating_add(1);
        tot.layer_groups = tot.layer_groups.saturating_add(1);
        tot.layer_items = tot.layer_items.saturating_add(2);
        tot.layer_depth = tot.layer_depth.max(depth);
        tot.filter_depth = tot.filter_depth.max((fx.stack.len() as u64).saturating_add(fx.images_open));
        // 走査の幅：feDisplacementMap のある filter の中（自分か外）なら、層の和の幅を終わりで数える（M4 の単位 E2c）
        if f.flags & F_MAPS == 0 {
            tot.scan_width = tot.scan_width.max(z.width());
        }
        // 描く段：要る範囲を求め直し、層を積む（透明にする分は層の和が決まる終わりで足す）
        let region = filter::region_work(n, ni);
        tot.layer_work = tot.layer_work.saturating_add(FB_WORK).saturating_add(region);
        // 範囲の見積もり自身の手間（要る範囲を求め直し、層の要る範囲を積む）
        tot.region_self = tot
            .region_self
            .saturating_add(region)
            .saturating_add(push_cost(size_of::<PixelBox>() as u64))
            .saturating_add(cost::OP_STEP.saturating_mul(4));
        tot.plan_work = tot.plan_work.saturating_add(image_plan_work(n, ni));
        // 照明の法線の枠（M4 の単位 E2d）
        tot.plan_work = tot.plan_work.saturating_add(filter::light::frames_work(fx.prims.as_slice(), ni));
        Ok(Area::new(area.grid, z))
    }

    /// 見積もりの要素を指す feImage の層の終わり：層を下ろし（描く段は filter の終わりまで残す）、層の和の大きさを filter の
    /// 残した層に足し、山（残した層 ＋ この層 ＋ 中の子の層）を filter の中身の層の子の山に足す。filter の中身の箱（要る範囲は
    /// 中身の要る範囲）を返す。
    pub(super) fn est_image_end(
        &self,
        area: Area,
        fx: &mut EstFx<'_>,
        open: &mut MVec<'_, EstLayer>,
        tot: &mut Totals,
    ) -> Area {
        let Some(l) = open.pop() else { return area };
        fx.images_open = fx.images_open.saturating_sub(1);
        let bytes = l.union.area().saturating_mul(4);
        tot.scan_width = tot.scan_width.max(l.union.width());
        // 描く段が層を透明にする分
        tot.layer_work = tot.layer_work.saturating_add(cost::fill(bytes));
        let before = fx.stack.as_slice().last().map_or(0, |f| f.parked);
        if let Some(f) = fx.stack.as_mut_slice().last_mut() {
            f.parked = before.saturating_add(bytes);
            f.layers = f.layers.saturating_add(1);
        }
        let peak = before.saturating_add(bytes).saturating_add(l.child_peak);
        let s = match open.as_mut_slice().last_mut() {
            Some(c) => {
                c.child_peak = c.child_peak.max(peak);
                c.limit
            }
            None => PixelBox::EMPTY,
        };
        Area::new(area.grid, s)
    }

    /// 見積もりの FE：中身の層を下ろし、見積もりの中身の和で区域と区画を求め、計画と描く段の手間と山を足す。外の箱と枠を
    /// 返す（積み上げが空なら今のまま）。
    #[allow(clippy::too_many_arguments, reason = "見積もりの途中の置き場をまとめて渡す")]
    pub(super) fn est_fx_end(
        &self,
        frame: &DrawFrame,
        area: Area,
        fx: &mut EstFx<'_>,
        open: &mut MVec<'_, EstLayer>,
        tot: &mut Totals,
        et: &mut EstTiles<'_>,
        budget: &Budget<'_>,
    ) -> Result<(Area, DrawFrame), Error> {
        let Some(f) = fx.stack.pop() else { return Ok((area, *frame)) };
        let outer = Area::new(f.grid, f.prev);
        let Some(l) = open.pop() else { return Ok((outer, f.frame)) };
        let u = l.union;
        fx.prims.clear();
        fx.inputs.clear();
        let geo = fx_geo(self, f.fuse, &f.frame, budget)?;
        let (_, need, bound) = geo.inner(&f.frame, f.prev);
        let (_, s, _) = source(self, f.fuse, &geo, need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, budget)?;
        let n = fx.prims.len() as u64;
        let ni = fx.inputs.len() as u64;
        filter::zones_est(
            fx.prims.as_mut_slice(),
            fx.inputs.as_slice(),
            (u, geo.edge(f.prev, s)),
            fx.needs.as_slice(),
            budget,
        )?;
        let slots = filter::assign_slots(fx.prims.as_mut_slice(), fx.inputs.as_slice(), &mut fx.free, budget)?;
        let prims = fx.prims.as_slice();
        let inputs = fx.inputs.as_slice();
        // `layout` と `work_of` の歩みに、色の段を数える歩み（下の `nc`）をプリミティブ 1 つに 1 歩足す（E1a の 1 回目のレビュー）
        pay_layout(budget, n.saturating_mul(3).saturating_add(ni))?;
        let (slot_bytes, row_len) = filter::layout(prims, prims);
        let o = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
        // 最後の写し（局所の面は描く先へ写した矩形 ∩ 外の要る範囲。M4 の単位 D2b）
        let fin = geo.fin(o, f.prev);
        // 描く段：FB（要る範囲・中身の層を透明に）と FE（要る範囲を求め直し、置き場を分け、求めて写す）
        let region = filter::region_work(n, ni);
        let fx_work = FB_WORK
            .saturating_add(region)
            .saturating_add(cost::fill(u.area().saturating_mul(4)))
            .saturating_add(FE_WORK)
            .saturating_add(u64::from(f.layers).saturating_mul(IMAGE_KEEP_WORK))
            .saturating_add(region)
            .saturating_add(n.saturating_mul(filter::LAYOUT_STEP))
            .saturating_add(filter::work_of(prims, inputs, prims, &fin));
        tot.layer_work = tot.layer_work.saturating_add(fx_work);
        // 範囲の見積もり自身の手間（FB と FE で要る範囲を求め、FB で中身の要る範囲を積み、FE で置き場の大きさと手間を数える。
        // 置き場を取る分は filter のある描く木で 1 度：[`FX_REGION_ONCE`]）
        tot.region_self = tot
            .region_self
            .saturating_add(region.saturating_mul(2))
            .saturating_add(push_cost(size_of::<PixelBox>() as u64))
            .saturating_add(n.saturating_mul(3).saturating_add(ni).saturating_mul(filter::LAYOUT_STEP))
            .saturating_add(cost::OP_STEP.saturating_mul(4));
        // 計画の段の手間と表
        let maps = prims.iter().any(|p| p.kind == filter::K_DISP);
        tot.plan_work = tot.plan_work.saturating_add(plan_work(n, ni)).saturating_add(filter::settle_work(maps, n, ni));
        // 照明の法線の枠（FB と FE で 2 度。M4 の単位 E2d）
        let frames = filter::light::frames_work(prims, ni).saturating_mul(2);
        tot.plan_work = tot.plan_work.saturating_add(frames);
        // 縮む面の最後の値の箱（ADR-246 (4)）
        if geo.squeezed() {
            tot.plan_work = tot.plan_work.saturating_add(cost::last_box(n, ni));
        }
        // 色の段の表（計画の FE が作る。M4 の単位 E1a）
        let nc = prims.iter().filter(|p| p.kind == filter::K_COLOR).count() as u64;
        tot.fcolors = tot.fcolors.saturating_add(nc);
        // 描く段の走査の幅は中身の要る範囲の幅。feDisplacementMap は大きな scale で要る範囲がいくらでも広くなるので、中身の層
        // （要る範囲 ∩ 中身の和。描く段が走査するのはこの幅まで）の幅で数える。外の filter の feDisplacementMap も、
        // 中の要る範囲を広げる（M4 の単位 E2c）
        tot.scan_width = tot.scan_width.max(if f.flags & F_MAPS != 0 { u.width() } else { s.width() });
        tot.plan_work = tot
            .plan_work
            .saturating_add(n.saturating_mul(cost::OP_STEP))
            .saturating_add(nc.saturating_mul(color_op_work()));
        // data: の画像の feImage：計画と同じ鍵で画像の段を引くか足し、塗りを 1 つ積む（M4 の単位 E1c）
        for p in prims {
            // プリミティブの f32 の表（feConvolveMatrix の核など。計画の FE が作る：[`filter::build_table`]。M4 の単位 E2b）
            let len = filter::table_len(p);
            if len > 0 {
                budget.spend(cost::OP_STEP)?;
                tot.fkernels = tot.fkernels.saturating_add(len);
                tot.plan_work = tot.plan_work.saturating_add(filter::table_work(p));
                continue;
            }
            if p.kind != filter::K_RASTER {
                continue;
            }
            budget.spend(cost::OP_STEP)?;
            tot.shaders = tot.shaders.saturating_add(1);
            tot.plan_work = tot.plan_work.saturating_add(SHADER_WORK).saturating_add(LEVEL_REQ_WORK);
            let Some((raster, src, m)) = raster_of(self, p) else { continue };
            for key in image::raster_pick(raster, &src, &m, p.sample).keys() {
                let n_levels = et.levels.len() as u64;
                tot.plan_work = tot
                    .plan_work
                    .saturating_add(cost::search(n_levels))
                    .saturating_add(cost::copy(n_levels.saturating_mul(size_of::<(image::LevelKey, u32)>() as u64)))
                    .saturating_add(push_cost(size_of::<image::PlanLevel>() as u64));
                if et.levels.get(key)?.is_none() {
                    let at = u32::try_from(n_levels).map_err(|_| budget.too_large())?;
                    et.levels.insert_first(*key, at)?;
                }
            }
        }
        tot.filters = tot.filters.saturating_add(1);
        tot.fprims = tot.fprims.saturating_add(n);
        tot.finputs = tot.finputs.saturating_add(ni);
        tot.max_fprims = tot.max_fprims.max(n);
        tot.filter_rows = tot.filter_rows.max(row_len);
        // 層の山：中身の層と、中の子の層（feImage の層を描く間の山を含む）か、残した feImage の層 ＋ 区画の大きい方
        let peak = u
            .area()
            .saturating_mul(4)
            .saturating_add(l.child_peak.max(f.parked.saturating_add(slot_bytes.saturating_mul(u64::from(slots)))));
        match open.last_mut() {
            Some(p) => p.child_peak = p.child_peak.max(peak),
            None => tot.layer_peak = tot.layer_peak.max(peak),
        }
        // 出力は描く先の層の和へ（群の層なら。上限と据えた矩形で切る）
        let (t, clip) = est_target(open.as_slice());
        if let Some(p) = t.and_then(|i| open.as_mut_slice().get_mut(i))
            && p.bpp == 0
        {
            p.union = p.union.union(&fin.out.intersect(&p.limit).intersect(&clip));
        }
        Ok((outer, f.frame))
    }
}

/// 計画の filter の置き場（filter の表・プリミティブ・入力は計画が持ち続ける。要る範囲・空けた区画・積み上げは一時）。
pub(super) struct PlanFx<'b> {
    pub(super) filters: MVec<'b, PlanFilter>,
    pub(super) prims: MVec<'b, PlanPrim>,
    pub(super) inputs: MVec<'b, u32>,
    /// 色の段の表（M4 の単位 E1a）
    pub(super) colors: MVec<'b, filter::ColorOp>,
    /// プリミティブの f32 の表（[`filter::build_table`]。feConvolveMatrix は gain・bias・走査の順の核。M4 の単位 E2b）
    pub(super) kernels: MVec<'b, f32>,
    needs: MVec<'b, PixelBox>,
    free: MVec<'b, u32>,
    stack: MVec<'b, FxFrame>,
    /// 1 つの filter のプリミティブの数の最大と、入れ子の深さの最大（描く段の置き場。深さは filter の層と開いている feImage
    /// の層の和）
    pub(super) max_prims: u64,
    pub(super) depth: u64,
    /// 開いている feImage の層の数（M4 の単位 E1c）
    images_open: u64,
}

impl<'b> PlanFx<'b> {
    /// 要素を指す feImage の層の中か。Chrome 158 は参照先の中の `<image>` を、pattern のタイルの中の画像と同じ道（段の 3 線形・
    /// 実数の重み）で写す（素の `<image>` の 1/16 の重みの双線形と違う。16 × 16 の雑音の画像の 0.2〜3 倍・端数の置き場・
    /// pixelated で、タイルの中の同じ画像と画素まで同じ。M4 の単位 E1c の 3 回目のレビュー。ADR-209 (1)(f)）。
    pub(super) fn in_image(&self) -> bool {
        self.images_open > 0
    }

    /// いま開いている所で始まる filter の、局所の面の最後の写しを実数の重みにするか（[`filter::COPY_REAL`]）。いちばん内側の
    /// ものが pattern のタイルなら（`tile`：タイルの仕事か）真、filter の中身の層なら偽。要素を指す feImage の層の中は、その
    /// filter の外と同じ。
    fn fine(&self, tile: bool) -> bool {
        self.stack.as_slice().last().map_or(tile, |f| f.flags & F_IMAGE != 0 && f.flags & F_FINE != 0)
    }

    /// 空の置き場（取らない）。
    pub(super) fn empty(b: &'b Budget<'b>) -> PlanFx<'b> {
        PlanFx {
            filters: MVec::new(b),
            prims: MVec::new(b),
            inputs: MVec::new(b),
            colors: MVec::new(b),
            kernels: MVec::new(b),
            needs: MVec::new(b),
            free: MVec::new(b),
            stack: MVec::new(b),
            max_prims: 0,
            depth: 0,
            images_open: 0,
        }
    }

    /// 見積もりの数（`tot`）の容量を取る（filter がなければ取らない。計画の本体の積み上げの枠を小さくするため分ける）。
    #[inline(never)]
    pub(super) fn reserve(&mut self, tot: &Totals, depth: usize) -> Result<(), Error> {
        if tot.filters == 0 {
            return Ok(());
        }
        let b = self.filters.budget();
        let c = |n: u64| usize::try_from(n).map_err(|_| b.too_large());
        let np = tot.fx_caps[0];
        self.filters = MVec::with_capacity(b, c(tot.filters)?)?;
        self.prims = MVec::with_capacity(b, c(tot.fprims)?)?;
        self.inputs = MVec::with_capacity(b, c(tot.finputs)?)?;
        self.colors = MVec::with_capacity(b, c(tot.fcolors)?)?;
        // f32 の表は、表を持つプリミティブ（feConvolveMatrix など）のある計画だけが取る
        if tot.fkernels > 0 {
            self.kernels = MVec::with_capacity(b, c(tot.fkernels)?)?;
        }
        self.needs = MVec::with_capacity(b, c(np)?)?;
        self.free = MVec::with_capacity(b, c(np.saturating_mul(2).saturating_add(2))?)?;
        self.stack = MVec::with_capacity(b, depth)?;
        Ok(())
    }
}

/// 番号が u32 に入らない（上限を上げすぎた）。
fn too_many() -> Error {
    Error::limit(Resource::Memory, u64::MAX, u64::from(u32::MAX), Stage::Plan)
}

impl Tree {
    /// 計画の FB：中身の要る範囲 S を求め（幾何は表の後ろに一時に置いて捨てる）、filter の表に場所を取り、FB の項目と中身の
    /// 層（上限 S）を積む。中の箱と枠を返す。`tile` は pattern のタイルの仕事か。
    pub(super) fn plan_fx_begin(
        &self,
        cx: &mut PlanCx<'_, '_>,
        op: &Op,
        frame: &DrawFrame,
        area: Area,
        tile: bool,
        b: &Budget<'_>,
    ) -> Result<(Area, DrawFrame), Error> {
        let fx = &mut *cx.fx;
        let flags = if fx.fine(tile) { F_FINE } else { 0 };
        let (pl, il) = (fx.prims.len(), fx.inputs.len());
        let geo = fx_geo(self, op.a, frame, b)?;
        let (inner, need, bound) = geo.inner(frame, area.need);
        let (_, s, _) = source(self, op.a, &geo, need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, b)?;
        fx.prims.truncate(pl);
        fx.inputs.truncate(il);
        let fi = u32::try_from(fx.filters.len()).map_err(|_| too_many())?;
        fx.filters.push(PlanFilter::EMPTY)?;
        let item = u32::try_from(cx.items.len()).map_err(|_| too_many())?;
        let mut it = layer_item(ITEM_FILTER_BEGIN, PixelBox::EMPTY, 255, 0);
        it.edges = [fi, 0];
        cx.items.push(it)?;
        cx.layers.push(PlanLayer { push: item, effect: 0, union: PixelBox::EMPTY, limit: s, ink: PixelBox::EMPTY })?;
        fx.stack.push(FxFrame {
            prev: area.need,
            grid: area.grid,
            frame: *frame,
            rows: cx.image_rows,
            fuse: op.a,
            fi,
            item,
            layers: 0,
            parked: 0,
            cursor: 0,
            flags,
        })?;
        fx.depth = fx.depth.max((fx.stack.len() as u64).saturating_add(fx.images_open));
        let a = Area::new(geo.grid(area.grid), s);
        // 画像の 1 行の見分けの行：格子の面は層の要る範囲との外接に広げ、局所の面は中の格子と要る範囲の外接（局所の座標。
        // 描く先の行と混ぜない。D2b1 の 1 回目のレビュー）
        if matches!(geo, FxGeo::Local { .. }) {
            cx.image_rows = a.hull_rows();
        } else if !s.is_empty() {
            cx.image_rows = [cx.image_rows[0].min(s.y0), cx.image_rows[1].max(s.y1)];
        }
        Ok((a, inner))
    }

    /// 計画の要素を指す feImage の層の始め（M4 の単位 E1c）：積み上げの頭の filter の使いの幾何と後ろ向きを求め直し（表の
    /// 後ろに一時に置いて捨てる）、木のプリミティブ `op.a` の層の上限 Z と使いの頭からの番号を求め、層の項目と層（上限 Z）を
    /// 積む。中の箱（要る範囲は Z）を返す。
    pub(super) fn plan_image_begin(
        &self,
        cx: &mut PlanCx<'_, '_>,
        op: &Op,
        area: Area,
        b: &Budget<'_>,
    ) -> Result<Area, Error> {
        let fx = &mut *cx.fx;
        let Some(f) = fx.stack.last().copied() else { return Ok(Area::new(area.grid, PixelBox::EMPTY)) };
        let (pl, il) = (fx.prims.len(), fx.inputs.len());
        let geo = fx_geo(self, f.fuse, &f.frame, b)?;
        let (_, need, bound) = geo.inner(&f.frame, f.prev);
        let (_, _, at) = source(self, f.fuse, &geo, need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, b)?;
        let ps = fx.prims.as_slice().get(at..).unwrap_or(&[]);
        let (z, j) = filter::image_zone(ps, fx.needs.as_slice(), op.a, f.cursor, b)?;
        fx.prims.truncate(pl);
        fx.inputs.truncate(il);
        // 次の層は見つけたプリミティブの次から探す（平らにする段は層を区間の順・プリミティブの順に並べる。M4 の単位 E1d）
        if let Some(top) = fx.stack.as_mut_slice().last_mut().filter(|_| j != u32::MAX) {
            top.cursor = j.saturating_add(1);
        }
        if let Some(top) = fx.stack.as_mut_slice().last_mut() {
            top.flags |= F_IMAGE;
        }
        let item = u32::try_from(cx.items.len()).map_err(|_| too_many())?;
        let mut it = layer_item(ITEM_IMAGE_BEGIN, PixelBox::EMPTY, 255, 0);
        it.edges = [f.fi, j];
        cx.items.push(it)?;
        cx.layers.push(PlanLayer { push: item, effect: 0, union: PixelBox::EMPTY, limit: z, ink: PixelBox::EMPTY })?;
        fx.images_open = fx.images_open.saturating_add(1);
        fx.depth = fx.depth.max((fx.stack.len() as u64).saturating_add(fx.images_open));
        let a = Area::new(area.grid, z);
        // 画像の 1 行の見分けの行：filter の層の始めと同じに、外の行から層の要る範囲との外接に広げる（局所の面は中の格子と
        // 要る範囲の外接）
        if matches!(geo, FxGeo::Local { .. }) {
            cx.image_rows = a.hull_rows();
        } else if !z.is_empty() {
            cx.image_rows = [f.rows[0].min(z.y0), f.rows[1].max(z.y1)];
        }
        Ok(a)
    }

    /// 計画の要素を指す feImage の層の終わり：層を下ろして項目の箱を層の和にし、終わりの項目を足す（描く段は層を filter の
    /// 終わりまで残す）。filter の中身の箱（要る範囲は中身の要る範囲）を返す。
    pub(super) fn plan_image_end(&self, cx: &mut PlanCx<'_, '_>, area: Area) -> Result<Area, Error> {
        let Some(l) = cx.layers.pop() else { return Ok(area) };
        let u = l.union;
        if let Some(it) = cx.items.get_mut(l.push as usize) {
            it.bbox = [u.x0, u.y0, u.x1, u.y1];
        }
        cx.items.push(layer_item(ITEM_IMAGE_END, PixelBox::EMPTY, 255, 0))?;
        let fx = &mut *cx.fx;
        fx.images_open = fx.images_open.saturating_sub(1);
        if let Some(f) = fx.stack.as_mut_slice().last_mut() {
            f.layers = f.layers.saturating_add(1);
            f.flags &= !F_IMAGE;
        }
        let s = cx.layers.last().map_or(PixelBox::EMPTY, |c| c.limit);
        Ok(Area::new(area.grid, s))
    }

    /// 計画の FE：中身の層を下ろし、幾何と後ろ向きを求め直して表に残し、中身の和から区域と遅れた値と区画を求め、FE の項目を
    /// 足し、出力の矩形を描く先の層の和に足す。外の箱と枠を返す。
    pub(super) fn plan_fx_end(
        &self,
        cx: &mut PlanCx<'_, '_>,
        frame: &DrawFrame,
        area: Area,
        b: &Budget<'_>,
    ) -> Result<(Area, DrawFrame), Error> {
        let fx = &mut *cx.fx;
        let Some(f) = fx.stack.pop() else { return Ok((area, *frame)) };
        cx.image_rows = f.rows;
        let outer = Area::new(f.grid, f.prev);
        let Some(l) = cx.layers.pop() else { return Ok((outer, f.frame)) };
        let u = l.union;
        let il = fx.inputs.len();
        let geo = fx_geo(self, f.fuse, &f.frame, b)?;
        let (_, need, bound) = geo.inner(&f.frame, f.prev);
        let (fr, s, at) = source(self, f.fuse, &geo, need, bound, &mut fx.prims, &mut fx.inputs, &mut fx.needs, b)?;
        let n = fx.prims.len().saturating_sub(at);
        let ninputs = u32::try_from(fx.inputs.len().saturating_sub(il)).map_err(|_| too_many())?;
        let prims = fx.prims.as_mut_slice().get_mut(at..).unwrap_or(&mut []);
        // 縮む面：最後の値の箱（区域の欄を借りるので、区域より前に）
        let tight =
            if geo.squeezed() { filter::light::last_box(prims, fx.inputs.as_slice(), l.ink, b)? } else { filter::GEOM };
        filter::zones(prims, fx.inputs.as_slice(), (u, geo.edge(f.prev, s)), fx.needs.as_slice(), b)?;
        let slots = filter::assign_slots(prims, fx.inputs.as_slice(), &mut fx.free, b)?;
        // 色の段の表を作り、プリミティブの番号を表の番号に置き換える（M4 の単位 E1a）
        let mut last = LastValue { frac: prims.last().is_some_and(|p| p.vfrac != 0), flood: false, image: false };
        for p in prims.iter_mut() {
            b.spend(cost::OP_STEP)?;
            // 最後の値に届かない段（区域が空）は数えない
            last.flood |= p.kind == filter::K_FLOOD && !p.zone.is_empty();
            last.image |= p.kind == filter::K_RASTER && !p.zone.is_empty();
            // data: の画像の feImage：画像の段を引くか足し、塗りを積んで、プリミティブの番号を塗りの番号に置き換える（描けない
            // ものは番号を表の外にして透明。M4 の単位 E1c）
            if p.kind == filter::K_RASTER {
                b.spend(cost::OP_STEP)?;
                let lv = super::LevelParts { levels: &mut *cx.levels, keys: &mut *cx.level_keys };
                p.aux = push_raster(self, p, lv, &mut *cx.shaders, b)?.unwrap_or(u32::MAX);
                continue;
            }
            // f32 の表を持つもの（feConvolveMatrix の核など）：表を作り、プリミティブの番号を表の中の位置に置き換える（作れない
            // もの（あふれうる値の核など）は透明に描く。M4 の単位 E2b）
            if filter::table_len(p) > 0 {
                let at = u32::try_from(fx.kernels.len()).map_err(|_| too_many())?;
                let cx = filter::PrimCx::of(p, &geo.m().unwrap_or(Transform::IDENTITY), geo.morph());
                let made = filter::build_table(self, p, &cx, &mut fx.kernels, b)?;
                p.aux = if made { at } else { filter::TABLE_VOID };
                continue;
            }
            if p.kind == filter::K_COLOR {
                p.aux = push_color(self, p.aux, &mut fx.colors, b)?;
            }
        }
        let o = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
        let fin = geo.fin(o, f.prev);
        let copy = geo.copy(s, bound, last, f.flags);
        // 出力の矩形は描く先の上限と据えた矩形で切る（群の層なら上限、clip・mask の層ならその矩形）
        let (t, clip) = plan_target(cx.layers.as_slice());
        let bound = t
            .and_then(|i| cx.layers.as_slice().get(i))
            .map_or(UNLIMITED, |p| if p.effect == 0 { p.limit } else { p.union });
        let out = fin.out.intersect(&bound).intersect(&clip);
        let out = if out.is_empty() { PixelBox::EMPTY } else { out };
        let start = u32::try_from(at).map_err(|_| too_many())?;
        let count = u32::try_from(n).map_err(|_| too_many())?;
        if let Some(x) = fx.filters.get_mut(f.fi as usize) {
            *x = PlanFilter {
                region: fr,
                out,
                inv: fin.inv.unwrap_or(Transform::IDENTITY),
                prims: [start, count],
                slots,
                ninputs,
                local: u32::from(fin.inv.is_some()),
                copy,
                tight,
            };
        }
        fx.max_prims = fx.max_prims.max(n as u64);
        if let Some(it) = cx.items.get_mut(f.item as usize) {
            it.bbox = [u.x0, u.y0, u.x1, u.y1];
        }
        // 終わりの項目は残した feImage の層の数を持つ（範囲の見積もりが層の深さを戻す。M4 の単位 E1c）
        let mut it = layer_item(ITEM_FILTER_END, out, 255, 0);
        it.edges = [f.fi, f.layers];
        cx.items.push(it)?;
        if let Some(p) = t.and_then(|i| cx.layers.as_mut_slice().get_mut(i))
            && p.effect == 0
        {
            p.union = p.union.union(&out);
            // 外の局所の面の中身の箱には、出力と、中の中身（出力に出なくても）が入る
            if f.frame.ink {
                let ink = if let FxGeo::Local { r, .. } = &geo { filter::map_box(l.ink, r) } else { l.ink };
                p.ink = p.ink.union(&out).union(&ink);
            }
        }
        Ok((outer, f.frame))
    }
}

/// 木のプリミティブ `at` の色の段の表を作って `colors` に足し、その番号を返す（[`Tree::plan_fx_end`] の枠を小さく保つため分ける）。
fn push_color(
    tree: &Tree,
    at: u32,
    colors: &mut MVec<'_, filter::color::ColorOp>,
    b: &Budget<'_>,
) -> Result<u32, Error> {
    let op = filter::color::build_op(tree, at, b)?;
    let n = u32::try_from(colors.len()).map_err(|_| too_many())?;
    colors.push(op)?;
    Ok(n)
}

/// data: の画像の feImage のプリミティブ `p`（`aux` は木のプリミティブの番号）の、木の画像の番号・写す部分・写す部分の画素 →
/// プリミティブの座標系の画素（描けなければ None）。見積もりと計画が同じに求める。
fn raster_of(tree: &Tree, p: &PlanPrim) -> Option<(u32, image::Src, Transform)> {
    let raster = tree.prims.as_slice().get(p.aux as usize)?.raster;
    let img = tree.images.as_slice().get(raster as usize)?;
    let (src, m) = image::raster_src(img, p.place, p.color)?;
    Some((raster, src, m))
}

/// data: の画像の feImage の塗り（段を引くか足し、塗りを積む。描けなければ None。[`super::push_image`] と同じ型。払うのは
/// [`LEVEL_REQ_WORK`] と [`SHADER_WORK`]）。
fn push_raster(
    tree: &Tree,
    p: &PlanPrim,
    lv: super::LevelParts<'_, '_>,
    shaders: &mut MVec<'_, crate::paint::grad::Shader>,
    b: &Budget<'_>,
) -> Result<Option<u32>, Error> {
    b.spend(LEVEL_REQ_WORK)?;
    let Some((raster, src, m)) = raster_of(tree, p) else { return Ok(None) };
    let pick = image::raster_pick(raster, &src, &m, p.sample);
    let Some(mut sh) = image::raster_shader(&m, pick.t, p.sample) else { return Ok(None) };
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
                    image: raster,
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
    b.spend(SHADER_SPEND)?;
    let at = u32::try_from(shaders.len()).map_err(|_| b.too_large())?;
    shaders.push(sh)?;
    Ok(Some(at))
}

impl<'b> PlanFx<'b> {
    /// 計画が持ち続ける表（filter・プリミティブ・入力）と、描く段の置き場の大きさ（プリミティブの数の最大・入れ子の深さの
    /// 最大）。一時の置き場は捨てる。
    pub(super) fn finish(self) -> FxTables {
        let PlanFx { filters, prims, inputs, colors, kernels, needs, free, stack, max_prims, depth, .. } = self;
        drop(needs);
        drop(free);
        drop(stack);
        FxTables {
            filters: filters.freeze(),
            prims: prims.freeze(),
            inputs: inputs.freeze(),
            colors: colors.freeze(),
            kernels: kernels.freeze(),
            max_prims,
            depth,
        }
    }
}

/// 色の段 1 つを計画の FE で作る手間（作る・表に積む。プリミティブごとの 1 歩は別。M4 の単位 E1a）。
pub(super) const fn color_op_work() -> u64 {
    filter::color::COLOR_OP_WORK.saturating_add(push_cost(filter::COLOR_OP_BYTES))
}

/// 計画が持ち続ける filter の表（[`PlanFx::finish`]）。
pub(super) struct FxTables {
    pub(super) filters: crate::mem::Frozen<PlanFilter>,
    pub(super) prims: crate::mem::Frozen<PlanPrim>,
    pub(super) inputs: crate::mem::Frozen<u32>,
    pub(super) colors: crate::mem::Frozen<filter::ColorOp>,
    pub(super) kernels: crate::mem::Frozen<f32>,
    pub(super) max_prims: u64,
    pub(super) depth: u64,
}
