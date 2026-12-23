//! feDisplacementMap（M4 の単位 E2c。ADR-214）：地図（`in2`）の色の 2 つのチャンネルで、`in` を読む画素をずらす。
//!
//! 値の道（Chrome 159 の出力で照らした形）。値はどれも自分の色の空間（color-interpolation-filters）で読む：
//!
//! - 地図の読み：地図を読む箱（[`read_box`]：出る箱（自分の部分領域 ∩ 要る範囲）と、`in` の層の箱を ⌈|E|/2⌉ 広げた箱との
//!   交わり）が、地図を丸めずに読める箱（[`cover`]）に収まるか、その箱の辺を両側とも覆うなら（[`smooth`]）、色の段・決まった
//!   色を f32 のまま、ほかはプリミティブの全体を乗算済みの 8 ビットに置いて読む（[`map_read`] が決めて [`PlanPrim::flat`] に置く）。
//!   途中の色の段にも、入りを 8 ビットに置いてから通すものがある（[`cover`] が決める [`F_LAID`]。地図の読みだけ）
//! - 地図のチャンネルの値 c：乗算済みの値を α で割る（[`channel`]。α が 0 なら 0、A のチャンネルは α そのもの）
//! - ずれ d = f32(f32(c − 0.5) · E)。E は軸ごとのずらしの大きさ：f32(f32(f32(scale) · f32(単位の幅)) · f32(倍率))。単位の幅は
//!   objectBoundingBox なら x も y も箱の**幅**、倍率は描く座標系のもの（反転なら負）
//! - 読む画素：⌈a⌉ − 1 − n、a = f32(f32(f32(p + o + 0.5) + d) + (n − o))（最も近い画素。位置がちょうど整数なら小さい側。
//!   [`source`]）。o は結果を置く層の原点、n は `in` を置く層の原点（[`origin`]。計画で 1 度だけ決まり、描く範囲に依らない）
//! - `in` は自分の空間の乗算済み 8 ビットで読み、`in` の部分領域の外は透明。地図の外は成分 0（ずれ −E/2：絵は +E/2 の側へ動く）。
//!   scale が 0・書かない・壊れているものも同じ道を通る（`in` を自分の空間の 8 ビットに置く）。E が f32 で有限でなければ全体が
//!   透明
//! - 汚れた地図（[`crate::tree::filter::Prim::taint`]）：`in` を部分領域でも filter の領域でも切らずにそのまま通す（[`through`]）
//! - 届かない地図（地図の層の箱が、地図を読む箱にかからない）は読まずに、`in` を −E/2 だけ動かす feOffset（[`K_SHIFT`]）に
//!   替える。中身に依らずに決まるものは幾何の段（[`layer`]）、残りは中身の箱が決まってから（[`settle`]）
//!
//! 口（呼ぶのは `filter::mod`）：幾何の段の [`shape`]（形）・[`through`]・[`layer`]、[`reads`]（後ろ向き。描く段も計画と同じ箱）・
//! [`spreads`]（前向き）、区域を決める段（[`super::zones`]）の頭の [`settle`]（層の箱・出る箱・届かない地図）と、プリミティブごとの
//! [`map_read`]（地図の読み方）・[`origin`]（層の原点）・[`cover`]（地図を丸めずに読める箱）、見積もりの [`loosen`]（feOffset に
//! 替わったときの分）、[`work`]・[`paint`]（手間の式と描く段）。計画の f32 の表は持たない。
//!
//! [`PlanPrim`] の欄の使い方：`frac`（E）・`d`（読む箱の片側の届き。feOffset に替えたあとも残す：[`still`]）・`edge`・`keep`（x・y の
//! チャンネル）・`flat`（地図の読み方：1 は f32 のまま、0 は 8 ビットに置いて）・`tile`（出る箱）・`place`（原点 n・o。幾何の段から
//! [`settle`] までは中身の外接矩形を写した箱）。どの種類でも、`zone` は幾何の段から区域を決めるまでの間は層の箱、`keep` は描けない層（箱が
//! あるか）と feTile（部分領域を塗るか）でも、`edge`・`shift` は feTile（要る範囲が 1 周期に収まるか・動かす量）でも使う。[`settle`] から
//! [`super::zones`] がそのプリミティブを通るまでの間だけ、どの種類でも `flat` は値の元の印（[`F_RAW`]・[`F_STILL`]）、`crop` は入りに
//! 要る範囲（`mid` はその途中の値）、値を通すだけの・色の段の・feTile の `place` は入りの層の箱。feDisplacementMap だけは `mid` が
//! `in` の層の箱、`crop` が地図の層の箱。[`super::zones`] が通ったあとは、値を通すだけの・色の段の・
//! 決まった色・feTile の `place` は [`Cover`]、色の段の `flat` は [`F_LAID`]、feOffset の `tile` は値を切る矩形の重なり（[`clip`]）。

use super::color::{INV255, Px};
use super::{
    BOX, Back, Env, FRAC_X0, FRAC_X1, FRAC_Y0, FRAC_Y1, GEOM, IN_SOURCE_ALPHA, IN_SOURCE_GRAPHIC, K_COLOR, K_FLOOD,
    K_SHIFT, K_TILE, Level, PlanPrim, PrimCx, Reader, Val, contains, expand, meet, moved, norm, put, read_cost,
    reader_cost, reader_walk, shift_frac, shift_whole, split_slots,
};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;
use crate::raster::{Payer, PixelBox};
use crate::tree::Tree;
use crate::tree::filter::{P_CONVOLVE, P_IMAGE, Prim, slot};

/// 届きの頭打ち（箱の座標の幅 2 · [`BOX`] より大きいので、これより遠くを読む画素はどの箱にも入らない）。
const REACH_CAP: f64 = super::SHIFT_CAP + 1.0;

/// 形を決める（`cx` は座標系と単位、`nums` は木の数）。[`PlanPrim::frac`] は軸ごとのずらしの大きさ E（f32 の値）、
/// [`PlanPrim::d`] は読む箱の片側の届き、[`PlanPrim::edge`]・[`PlanPrim::keep`] は x・y のチャンネル（0〜3 が R・G・B・A）。
pub(super) fn shape(p: &Prim, nums: &[f64], cx: &PrimCx, q: &mut PlanPrim) {
    let scale = nums.get(slot::DISP_SCALE).copied().unwrap_or(0.0) as f32 * cx.unit[2] as f32;
    let e = cx.ms.map(|m| scale * m as f32);
    if !e.iter().all(|v| v.is_finite()) {
        q.kind = super::K_EMPTY;
        return;
    }
    q.kind = super::K_DISP;
    q.frac = e.map(f64::from);
    q.d = q.frac.map(reach);
    let ch = |k: usize| p.modes.get(k).copied().unwrap_or(3).min(3);
    (q.edge, q.keep) = (ch(0), ch(1));
}

/// ずらしの大きさ E の、読む画素の片側の届き。ずれは |E|/2 以下（c は 0〜1）で、読む画素は ⌊|E|/2⌋ + 1 より遠くない（位置の
/// f32 の丸めは、原点を足した座標が 2²³ 未満なら整数の境を越えない：[`origin`] が原点を頭打ちにする）。c − 0.5 と E の積の f32 の
/// 丸めの分は、|E| の 2⁻²⁰ 倍で見る。
fn reach(e: f64) -> u32 {
    let half = e.abs() / 2.0;
    crate::math::min(half.floor() + 1.0 + (half / 1_048_576.0).floor(), REACH_CAP) as u32
}

/// 出力の箱 `b` のために読む入り `k`（0：`in`、1：`in2`）の箱。Chrome の境（[`Back::Bound`]・[`Back::Paint`]）では ⌈|E|/2⌉ ちょうど
/// （feOffset に替えたもの（[`still`]）の `frac` は −E/2）、読む範囲では届き（[`reach`]）だけ広げる。
pub(super) fn reads(p: &PlanPrim, b: PixelBox, k: usize, mode: Back) -> PixelBox {
    if k > 0 {
        return norm(b);
    }
    let far = match mode {
        Back::Sub | Back::Zone => p.d.map(i64::from),
        _ if p.kind == K_SHIFT => half_out(p.frac.map(|v| v * 2.0)),
        _ => half_out(p.frac),
    };
    expand(b, far[0], far[1])
}

/// `in` の箱 `a` から、値を持ちうる出力の箱（部分領域で切る前。地図 `_map` の外も −E/2 だけずれた `in` を読む）。
pub(super) fn spreads(p: &PlanPrim, a: PixelBox, _map: PixelBox) -> PixelBox {
    expand(a, i64::from(p.d[0]), i64::from(p.d[1]))
}

/// 汚れた地図の feDisplacementMap（Filter Effects 1 の tainted filter primitives）：`in` をそのまま通す。自分の部分領域・filter の
/// 領域でも切らない（切らない [`K_SHIFT`]。`user` は次のプリミティブの既定の部分領域に使うので残す）。
pub(super) fn through(q: &mut PlanPrim) {
    q.kind = K_SHIFT;
    q.inputs[1] = 1;
    q.sub = GEOM;
}

/// 幾何の段の入り `at`（計画の番号は連鎖の頭 `start` から）の層の箱（[`layer`]。中身は限りなし。読まれない番号は空）。
pub(super) fn box_at(prims: &[PlanPrim], start: usize, at: u32) -> PixelBox {
    match at {
        IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA => GEOM,
        _ => prims.get(start.saturating_add(at as usize)).map_or(PixelBox::EMPTY, |o| o.zone),
    }
}

/// 入り `n` の層の箱 `b` を、箱の置き場（1 つ目・2 つ目・和）に足す。
pub(super) fn note(boxes: &mut [PixelBox; 3], n: usize, b: PixelBox) {
    if let Some(o) = boxes.get_mut(n).filter(|_| n < 2) {
        *o = b;
    }
    boxes[2] = boxes[2].union(&b);
}

/// 幾何の決まったプリミティブ `q`（木の種類 `kind`）の層の箱（この外は値を持たない。色が透明かは見ない）を、[`super::zones`] が
/// 区域を書くまでの間だけ [`PlanPrim::zone`] に置く。`boxes` は入りの箱（[`note`]）。
///
/// 地図の層の箱が、自分の部分領域と `in` の層の箱を ⌈|E|/2⌉ だけ広げた箱との交わりにかからない feDisplacementMap は、`in` を
/// −E/2 だけ動かす feOffset にする（Chrome 159 の出力と画素まで同じ：端数の丸め・色の空間・部分領域も feOffset と同じ。地図が
/// 透明なだけなら逆の +E/2 の側へ動くので、向きが違う）。中身（SourceGraphic）の箱は描くまで決まらないので、限りなしとみる。
#[inline(never)]
pub(super) fn layer(kind: u8, q: &mut PlanPrim, boxes: &[PixelBox; 3]) {
    let [a, b, _] = *boxes;
    let far = half_out(q.frac);
    if q.kind == super::K_DISP && meet(b, meet(q.sub, expand(a, far[0], far[1]))).is_empty() {
        still(q);
    }
    // 核の壊れた feConvolveMatrix・壊れた画像と参照先のない feImage は、箱のある透明な層
    q.keep = if q.kind == super::K_EMPTY { u8::from(matches!(kind, P_CONVOLVE | P_IMAGE)) } else { q.keep };
    q.keep = if q.kind == K_TILE { fills(q, a) } else { q.keep };
    // feConvolveMatrix は、入りの箱が空でも箱を持つことがある（[`speck`]）
    q.zone = if q.kind == super::K_CONV { q.sub } else { span(q, boxes) };
    // 替えた feOffset に、中身の箱（[`content`]）は要らない
    if q.kind == K_SHIFT {
        (q.place, q.tile, q.clear) = ([0.0; 4], PixelBox::EMPTY, 0);
    }
}

/// feTile `q` が部分領域を塗る（入りの層の箱 `a` がタイルにかかる）か（[`span`] が読む [`PlanPrim::keep`]）。
fn fills(q: &PlanPrim, a: PixelBox) -> u8 {
    u8::from(!meet(a, q.tile).is_empty())
}

/// 色も形もなく透明な層か（決まった色の透明・描けない層。[`settle`]）。
fn clear(q: &PlanPrim) -> bool {
    q.kind == super::K_EMPTY || (q.kind == K_FLOOD && q.color[3] <= 0.0)
}

/// 層の箱 `b` を `d` だけ動かした箱（端数は外へ丸める。整数とみるずらし（[`shift_whole`]）は整数だけ）。
fn slid(b: PixelBox, d: [f64; 2]) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let lo = |v: i64, d: f64| {
        if shift_whole(d) { v.saturating_add(super::round_shift(d)) } else { (v as f64 + d).floor() as i64 }
    };
    let hi = |v: i64, d: f64| {
        if shift_whole(d) { v.saturating_add(super::round_shift(d)) } else { (v as f64 + d).ceil() as i64 }
    };
    PixelBox { x0: lo(b.x0, d[0]), y0: lo(b.y0, d[1]), x1: hi(b.x1, d[0]), y1: hi(b.y1, d[1]) }
}

/// feConvolveMatrix `q` が、偏り（bias）で入りのない所も塗るか（負の偏りで透明のままでも、箱は部分領域の全体）。
fn biased(q: &PlanPrim) -> bool {
    q.color[0] != 0.0 && q.keep == 0
}

/// 入りの箱（入りに要る範囲で切ったもの）が空の feConvolveMatrix `q` の層の箱：原点（中身を置く層の左上 `at` の 1 つ外の
/// 点）を核で広げた箱。
fn speck(q: &PlanPrim, at: PixelBox) -> PixelBox {
    let axis = |v: i64, n: u32, t: u32| {
        let (p, t) = (v.saturating_sub(1), i64::from(t));
        (p.saturating_sub(i64::from(n).saturating_sub(1).saturating_sub(t)), p.saturating_add(t))
    };
    let ((x0, x1), (y0, y1)) = (axis(at.x0, q.d[0], q.r3[0]), axis(at.y0, q.d[1], q.r3[1]));
    meet(q.sub, PixelBox { x0, y0, x1, y1 })
}

/// 両方の入りの和を箱にする feBlend・feComposite か。
fn joins(q: &PlanPrim) -> bool {
    q.kind == super::K_MIX
        && match q.aux {
            super::MIX_IN | super::MIX_OUT | super::MIX_ATOP => false,
            super::MIX_ARITHMETIC => q.color[3] != 0.0 || (q.color[1] != 0.0 && q.color[2] != 0.0),
            _ => true,
        }
}

/// 入りの層の箱 `boxes`（[`note`]）からの、幾何の決まったプリミティブ `q` の層の箱（この外は値を持たない。色が透明かは見ない）。
fn span(q: &PlanPrim, boxes: &[PixelBox; 3]) -> PixelBox {
    let [a, b, all] = *boxes;
    let r = q.d.map(i64::from);
    let f = match q.kind {
        K_FLOOD | super::K_ELEMENT | super::K_RASTER | super::K_LIGHT | super::K_TURB => q.sub,
        super::K_EMPTY if q.keep != 0 => q.sub,
        K_SHIFT | super::K_SHADOW => slid(a, q.frac),
        K_COLOR if q.clear != 0 => a,
        K_COLOR => q.sub,
        // 影だけがある重ね（feDropShadow の入りの箱が空）は部分領域の全体
        super::K_MERGE if q.aux == super::MERGE_SHADOW && !a.is_empty() && b.is_empty() => q.sub,
        super::K_MERGE => all,
        super::K_MIX => match q.aux {
            super::MIX_IN => meet(a, b),
            super::MIX_OUT => a,
            super::MIX_ATOP => b,
            super::MIX_ARITHMETIC => {
                let [k1, k2, k3, k4] = q.color.map(|v| v != 0.0);
                match (k2, k3) {
                    _ if k4 => q.sub,
                    (true, true) => all,
                    (true, false) => a,
                    (false, true) => b,
                    _ if k1 => meet(a, b),
                    _ => PixelBox::EMPTY,
                }
            }
            _ => all,
        },
        super::K_BLUR => expand(a, super::blur_bound(q, 0), super::blur_bound(q, 1)),
        super::K_MORPH if q.aux == super::MORPH_DILATE => expand(a, r[0], r[1]),
        super::K_MORPH => expand(a, r[0].saturating_neg(), r[1].saturating_neg()),
        super::K_CONV if biased(q) => q.sub,
        super::K_CONV => super::conv::spreads(q, a),
        super::K_DISP => {
            let far = half_out(q.frac);
            expand(a, far[0], far[1])
        }
        // 要る範囲が 1 周期に収まる折り返しは、入りを動かすだけ（[`wants`]）
        K_TILE if q.edge == 2 => moved(a, q.shift),
        K_TILE if q.keep != 0 => q.sub,
        _ => PixelBox::EMPTY,
    };
    meet(f, q.sub)
}

/// data: の画像を、描く矩形（置いた画像 ∩ 部分領域 ∩ filter の領域）が元の画素の途中で切るか（1）：軸ごとの、描く矩形の両端・置いた
/// 画像の両端・1 画素の大きさ（どれもユーザー単位）から、切る辺の位置を元の画素で数え、整数でない辺があるか。Chrome 159 の出力で
/// 照らした形（計算の順も f32 の丸めも。ADR-214 (2)(e)）。
pub(super) fn torn(axes: [(f64, f64, f64, f64, f64); 2]) -> u8 {
    let cut = |(d0, d1, p0, p1, k): (f64, f64, f64, f64, f64)| {
        let off = |e: f64| {
            let at = (e as f32 - p0 as f32) / k as f32;
            at != at.floor()
        };
        (d0 > p0 && off(d0)) || (d1 < p1 && off(d1))
    };
    u8::from(axes.into_iter().any(cut))
}

/// 地図として 8 ビットに置かずに（丸めずに）読める箱と、箱の外まで読むときの決めと値の素性の印（下の 18）。
pub(super) type Cover = (PixelBox, u32);

/// どこまで読んでも丸めない箱（箱の座標より大きい）。
const ALL: PixelBox = PixelBox { x0: -(1 << 40), y0: -(1 << 40), x1: 1 << 40, y1: 1 << 40 };
/// [`Cover`] の印：地図を読む箱が、この箱に収まらなくても、箱の左右の辺を両方覆えば（[`WIDE_Y`] もあれば上下の辺も）丸めずに読む。
const WIDE_X: u32 = 1;
/// [`Cover`] の印：上下の辺を両方覆えば（[`WIDE_X`] もあれば左右の辺も）丸めずに読む。
const WIDE_Y: u32 = 2;
/// [`Cover`] の印：色の段を通っていない 8 ビットの値（丸めても変わらない）。
const RAW: u32 = 4;
/// [`Cover`] の印：等倍に置いた data: の画像を、端数でないずらしを通さずに読む。
const IMAGE: u32 = 8;
/// [`Cover`] の印：拡大・縮小・反転して置いた data: の画像（色の段を通していない）。
const BENT: u32 = 16;
/// [`Cover`] の印：もう動かせない値（端数でずらした値や、拡大・縮小・反転して置いた画像を、色の段に通したもの。端数の feOffset と
/// 折り返すタイルに通すと、8 ビットに置く）。
const SLID: u32 = 32;
/// [`Cover`] の印：要る範囲に入りの層の箱の外がある（色の段の値を折り返すタイルに通すと、8 ビットに置く）。
const HOLE: u32 = 64;
/// [`Cover`] の印（4 つ）：箱のある値を端数でずらした縁（正のずらしなら始めの辺、負なら終わりの辺）が、部分領域に切られずに
/// 残る。色の段を通せば消える。
const RIM_X0: u32 = 128;
const RIM_Y0: u32 = 256;
const RIM_X1: u32 = 512;
const RIM_Y1: u32 = 1024;
/// [`Cover`] の印：端数でずらした 8 ビットの値（色の段を通していない）。
const SLED: u32 = 2048;
/// [`Cover`] の印：箱のある値を端数でずらしたものが、部分領域に少しも切られていない（空間の変換を通せば、縁の軸を覆っても丸めない）。
const KEPT: u32 = 4096;
/// [`Cover`] の印：途中で 8 ビットに置いた値（丸めて読む。色の段を通せば、置いた値から始め直す）。
const DONE: u32 = 8192;
/// [`Cover`] の印：箱のある値を端数でずらしたもの（切る矩形の内で箱の外まで読む色の段は、8 ビットに置いてから通す）。
const OPEN: u32 = 32768;
/// [`Cover`] の印：端数でずらした箱の縁（[`RIMS`]）のどれかが、部分領域に切られて消えた。
const TORN: u32 = 16384;
/// [`Cover`] の印：反転して置いた data: の画像（[`BENT`] と合わせて付く。透明を塗る色の段に通すと、要る範囲が画像の箱に
/// 収まらなければ、また動かせる）。
const MIRRORED: u32 = 131_072;
/// [`Cover`] の印：折り返したタイルの値（[`HOLE`] は折り返しが付けたもの。値を通すだけのタイルが、自分の要る範囲で決め直さない）。
const TURNED: u32 = 262_144;
/// 縁の印の全体。
const RIMS: u32 = RIM_X0 | RIM_Y0 | RIM_X1 | RIM_Y1;

/// [`Cover`] を [`PlanPrim::place`] に置く形（印を 8 つずつ、左・上・右の辺に 256 分の 1 にして足す。箱の座標は整数で 2⁴⁰ 以下なので
/// f64 でちょうど）。
fn packed((b, on): Cover) -> [f64; 4] {
    let mut v = corners(b);
    for (e, m) in v.iter_mut().zip([on & 255, (on >> 8) & 255, (on >> 16) & 255]) {
        *e += f64::from(m) / 256.0;
    }
    v
}

/// [`packed`] の逆。
fn unpacked(v: [f64; 4]) -> Cover {
    let at = v.map(f64::floor);
    let on = |k: usize| v.get(k).zip(at.get(k)).map_or(0, |(e, a)| ((e - a) * 256.0) as u32);
    (boxed(at), on(0) | (on(1) << 8) | (on(2) << 16))
}

/// 箱 `b` を読む地図の値を、丸めずに読むか：[`Cover`] の箱に収まるか、印のある軸の辺を両方とも覆う。
fn smooth((k, wide): Cover, b: &PixelBox) -> bool {
    let x = wide & WIDE_X == 0 || (b.x0 <= k.x0 && b.x1 >= k.x1);
    let y = wide & WIDE_Y == 0 || (b.y0 <= k.y0 && b.y1 >= k.y1);
    wide & DONE == 0 && (contains(&k, b) || (wide & WIDE != 0 && x && y))
}

/// プリミティブ `i` の入り `j` の値を地図として 8 ビットに置かずに読める箱（[`cover`]。中身・区画の値はどこまでも）。
pub(super) fn cover_in(prims: &[PlanPrim], j: Option<u32>, i: usize) -> Cover {
    let Some(q) = j.filter(|&j| (j as usize) < i).and_then(|j| prims.get(j as usize)) else {
        return (ALL, RAW);
    };
    match q.kind {
        K_FLOOD | K_SHIFT | K_COLOR | K_TILE => unpacked(q.place),
        // 元の画素の途中で切れた画像は、Chrome が先に 8 ビットに描いて置く
        super::K_RASTER if q.edge != 0 => (ALL, RAW),
        super::K_RASTER if q.place[0] > q.place[2] || q.place[1] > q.place[3] => (q.sub, WIDE | BENT | MIRRORED),
        super::K_RASTER if q.sample != super::SAMPLE_NEAR => (q.sub, WIDE | BENT),
        super::K_RASTER => (ALL, RAW | IMAGE),
        _ => (ALL, RAW),
    }
}

/// 値の元（[`source_of`]。[`settle`] から [`super::zones`] が進むまでの間だけ [`PlanPrim::flat`] に置く）：画像の区画をそのまま読む
/// （色の段・ずらしを通しても。タイルは折り返すと置き直す）。
const F_RAW: u8 = 2;
/// 自分か上流に feDisplacementMap がある（[`wants`] が重ねの要る範囲を切るか。[`Turn::Boxes`] の回だけが置く）。
const F_MOVED: u8 = 16;
/// 下流の feDisplacementMap の `in` に届く（同じく。[`wants`] が後ろから置く）。
const F_INTO: u8 = 32;
/// [`settle`] の間の印：届かない地図の feDisplacementMap を替えた feOffset。
const F_STILL: u8 = 128;
/// [`PlanPrim::flat`]：入りを 8 ビットに置いてから通す色の段（地図として読むときだけ。[`super::Reader::run`]）。
pub(super) const F_LAID: u8 = 4;
/// 置く空間が linearRGB の印（[`F_LAID`] と合わせて読む。[`laid_space`]）。
pub(super) const F_LAID_LINEAR: u8 = 8;

/// 中身の箱 `src` が決まったところで、層の箱を進め直して、feDisplacementMap ごとに出る箱と、地図が届くかを決める
/// （[`super::zones`] の頭。`out` は filter の出力の要る範囲（余白なし）。`wide` は見積もり：届かなくても替えない）。原点を決める層の箱
/// （[`origin`] が左上だけを読む）・中身を置く層の箱（[`cover`] が読む）・feDisplacementMap があるかを返す。なければ何もしない。
/// Chrome 159 の出力で照らした形：
///
/// - 中身を置く層の箱は、描かれる図形だけの箱（透明な図形・clip-path で切れた分も。塗りも線もない図形・visibility: hidden の図形は
///   除く）と、図形すべての箱を filter の終わりまで前向きに進めた箱の和（透明な層は数えない。feConvolveMatrix は部分領域の全体に
///   広がる）。2 つの箱は木の段が集める（[`content`]。照明の枠と同じ箱。M4 の単位 E2d）
/// - 要る範囲は、filter の要素が層（不透明度・混ぜ方）の中のただ 1 つの中身なら（[`alone`]）、図形すべての箱を filter の終わりまで
///   前向きに進めた箱で切る（Chrome の層はその箱までしか描かない。mask は切らない）
/// - 出る箱（[`PlanPrim::tile`]）は、自分の部分領域 ∩ 要る範囲。結果をほかの feDisplacementMap が地図に読むなら（間に何を挟んでも）、
///   その地図を読む箱から戻した範囲（[`wants`]）まで狭まる
/// - 重ね（feMerge・feBlend・feComposite）の入りのうち、層の箱が読み手の要る範囲（地図なら [`read_box`]、`in` なら出る箱を
///   ⌈|E|/2⌉ 広げた箱を、連鎖の後ろへ戻したもの）にかからないものは捨てる：左右に離れた 2 つの部品（影と、影のもと）を重ねた地図は、
///   間だけを読む feDisplacementMap には届かない。片方だけが中身そのもの（SourceGraphic）の重ね（[`joins`]）は、中身の層が
///   空でなく（次の項）、どちらの入りも捨てられ、その箱（前の重ねでも何も捨てずに進めたもの）の和が読み手の要る範囲にかかれば、
///   部分領域の全体（中身と部品の間だけを読むとき）
/// - 片方の入りの箱の外を捨てる重ね（in・out・atop・片側だけの arithmetic）のうち、上流に feDisplacementMap のあるものと、下流の
///   feDisplacementMap の `in` に届くものは、要る範囲を自分の出力の箱で切ってから戻す（[`wants`]）：変位の結果を狭く切り抜くと、
///   その外だけにかかる地図は届かない。地図だけに届く重ねは切らない
/// - 中身の層は、filter の中で中身か決まった色（feFlood）を読む範囲のどれかが、中身を置く層の箱にかかれば空でない（[`wants`]）。
///   空でなければ、中身そのものの地図（SourceGraphic。値を通すだけの feOffset も挟まない。折り返さない feTile は挟んでもよい：
///   [`own_map`]）は、どこを読んでも届く
/// - feTile は、要る範囲が 1 周期に収まれば入りの箱を周期の倍数だけ動かす。入りには、収まるときも折り返す矩形の全体を求める（続けて
///   読む feTile には、filter の領域で切る前の矩形）。値を丸めるかの決め（[`cover`]）では、収まれば動かした範囲だけを求める
/// - 地図の層の箱が [`read_box`] にかからなければ、`in` を −E/2 だけ動かす feOffset にする（[`layer`] で決まらなかった分）
/// - 透明な層（[`clear`]）は、部分領域を中身を置く層の箱で切った箱を持つ（かからなければ、重ね・ぼかし・feTile を通してもないのと
///   同じ）。地図に読んでも `in` に読んでも同じ
/// - feConvolveMatrix は、偏り（bias）が 0 でなければ（preserveAlpha なら除く）部分領域の全体。入りの箱が要る範囲にかからなければ、
///   原点（中身を置く層の左上の 1 つ外の点）を核で広げた箱だけが残る（[`speck`]）。端のモードが wrap で折り返すなら（[`wraps`]）、
///   入りの箱が端の矩形にかかれば部分領域の全体
/// - 原点を決める層の箱は、中身を置く層の箱と、filter の中で中身と決まった色（feFlood）を読む範囲の和との交わり。どちらも読まない
///   filter では左上が 1（原点 0）
///
/// 前向きを 3 回（[`forward`]：中身を置く層の箱・`in` の層の箱・届くか）、後ろ向きを 1 回（[`wants`]）まわす。払いは、あるかを見る
/// 1 回と合わせて、プリミティブごとに 12 回・入りごとに 4 回まで（[`super::settle_work`]）。
#[inline(never)]
pub(super) fn settle(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    edge: super::OutEdge,
    (src, wide): (PixelBox, bool),
    budget: &Budget<'_>,
) -> Result<(PixelBox, PixelBox, bool), Error> {
    let (mut maps, mut one) = (false, false);
    let (mut geom, mut drawn) = (PixelBox::EMPTY, ALL);
    for p in prims.iter() {
        budget.spend(cost::FILTER_ZONE)?;
        if p.kind == super::K_DISP {
            (maps, one) = (true, p.clear != 0);
            (geom, drawn) = (boxed(p.place), p.tile);
        }
    }
    if !maps {
        return Ok((src, src, false));
    }
    let out = edge.within(None);
    // 数える図形の箱と、描かれる図形の箱
    let (all, drawn) = if drawn == ALL {
        let b = snug(src, geom);
        (b, beyond(PixelBox { x1: src.x1.min(b.x1), ..src }, geom, meet(edge.read, out)))
    } else {
        (geom, drawn)
    };
    let ends = forward(prims, inputs, (all, all, false), Turn::Base, budget)?;
    let base = drawn.union(&ends);
    let out = if one { edge.within(Some(ends)) } else { out };
    forward(prims, inputs, (base, base, false), Turn::Boxes, budget)?;
    let (low, seen) = wants(prims, inputs, (out, base), budget)?;
    let at = if low.is_empty() {
        PixelBox { x0: 1, y0: 1, x1: 1, y1: 1 }
    } else {
        PixelBox { x0: base.x0.max(low.x0), y0: base.y0.max(low.y0), x1: base.x1.min(low.x1), y1: base.y1.min(low.y1) }
    };
    forward(prims, inputs, (base, at, seen), if wide { Turn::Wide } else { Turn::Settle }, budget)?;
    Ok((at, base, true))
}

/// 中身の 2 つの箱を [`settle`] へ渡す：木の段が集めた、数える図形の全体の箱と、描かれる図形だけの箱（[`super::light::content_box`]）。
/// 決められない中身では、外接矩形 `near` だけを渡す（描かれる図形の箱は [`ALL`]：[`snug`] が描く範囲から決める）。`one`：層の中の
/// ただ 1 つの中身（[`alone`]）。
pub(super) fn content(q: &mut PlanPrim, (boxes, one): (Option<[PixelBox; 2]>, bool), near: PixelBox) {
    let [all, drawn] = boxes.unwrap_or([near, ALL]);
    (q.place, q.tile, q.clear) = (corners(all), drawn, u8::from(one));
}

/// 使い `fuse` の filter の要素が、Chrome の層にする群（不透明度・混ぜ方。自分も）のただ 1 つの中身か（木の段が決める：
/// [`crate::tree::EFFECT_VISIBLE`]）。
pub(super) fn alone(tree: &crate::tree::Tree, fuse: u32) -> bool {
    let vis = tree.fuses.as_slice().get(fuse as usize).map(|u| u.vis);
    vis.and_then(|v| tree.effects.as_slice().get(v as usize)).is_some_and(|e| e.single != 0)
}

/// 木の段が箱を決められない中身の箱：描く範囲 `src` と、中身の外接矩形 `geom`（空のこともある）の和。描く範囲は右の辺が整数でも
/// 1 画素広いので、右のはみ出しが左より 1 画素多ければ、その 1 画素を除く。
fn snug(src: PixelBox, geom: PixelBox) -> PixelBox {
    let mut b = src.union(&geom);
    if !src.is_empty()
        && !geom.is_empty()
        && b.x1.saturating_sub(geom.x1) == geom.x0.saturating_sub(b.x0).saturating_add(1)
    {
        b.x1 = b.x1.saturating_sub(1);
    }
    b
}

/// 木の段が箱を決められない中身の、描かれる図形の箱：描く範囲 `src` を、要る範囲 `read`（中身に要る範囲 ∩ 出力の要る範囲）の外へ出る辺だけ、
/// 外接矩形 `geom` まで広げる（描く範囲は要る範囲の近くで切られているので、外にある中身はこの箱でしか分からない。あとの feTile が狭ければ、
/// 中身に要る範囲は出力の要る範囲より狭い）。
fn beyond(src: PixelBox, geom: PixelBox, read: PixelBox) -> PixelBox {
    let past = [geom.x0 < read.x0, geom.y0 < read.y0, geom.x1 > read.x1, geom.y1 > read.y1];
    if geom.is_empty() || past == [false; 4] {
        return src;
    }
    if src.is_empty() {
        return geom;
    }
    let all = src.union(&geom);
    let [l, t, r, b] = past;
    PixelBox {
        x0: if l { all.x0 } else { src.x0 },
        y0: if t { all.y0 } else { src.y0 },
        x1: if r { all.x1 } else { src.x1 },
        y1: if b { all.y1 } else { src.y1 },
    }
}

/// [`settle`] の前向きの回。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// 中身を置く層の箱のため
    Base,
    /// `in` の層の箱と、結果の読まれ方のため（[`wants`] が読む）
    Boxes,
    /// 要る範囲にかからない重ねの入りを捨てて、届くかを決める
    Settle,
    /// [`Turn::Settle`] と同じだが、届かなくても feOffset に替えない（見積もり）
    Wide,
}

/// 層の箱を前向きに 1 回進めて [`PlanPrim::zone`] に置き、最後のプリミティブの箱を返す（中身の層の箱は `base`、原点を決める箱は
/// `at`）。feDisplacementMap は、`in` の箱を `mid`、地図の箱を `crop` にも置く。払いはプリミティブと入りごとに 1 回。
#[inline(never)]
fn forward(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    (base, at, seen): (PixelBox, PixelBox, bool),
    turn: Turn,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    let ends = matches!(turn, Turn::Settle | Turn::Wide);
    let mut last = PixelBox::EMPTY;
    for i in 0..prims.len() {
        let Some(mut p) = prims.get(i).copied() else { continue };
        if turn == Turn::Base {
            mix_through(&mut p);
        }
        // 入りごとに払う（入りの多い feMerge の分を 1 度に払うと、中止を見る間隔を超える）
        budget.spend(cost::FILTER_ZONE)?;
        let many = ends && matches!(p.kind, super::K_MIX | super::K_MERGE);
        let (mut b, mut from) = ([PixelBox::EMPTY; 3], 0u8);
        let (mut plain, mut whole) = (0u8, PixelBox::EMPTY);
        let mut moved = p.kind == super::K_DISP || was_disp(&p);
        for (n, &j) in super::inputs_of(&p, inputs).iter().enumerate() {
            budget.spend(cost::FILTER_ZONE)?;
            let (o, f) = match j {
                IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA => (base, 0),
                _ => match prims.get(j as usize).filter(|_| (j as usize) < i) {
                    Some(o) if o.kind == super::K_DISP => (o.zone, 0),
                    Some(o) => (o.zone, o.flat & F_RAW),
                    None => (PixelBox::EMPTY, 0),
                },
            };
            whole = whole.union(&o);
            // 重ねの入りは、要る範囲（[`wants`] が置いた）にかからなければ捨てる
            note(&mut b, n, if many && meet(o, p.crop).is_empty() { PixelBox::EMPTY } else { o });
            plain = plain.saturating_add(u8::from(j == IN_SOURCE_GRAPHIC));
            moved = moved || prims.get(j as usize).is_some_and(|o| (j as usize) < i && o.flat & F_MOVED != 0);
            if n == 0 {
                from = f;
            }
        }
        // 何も捨てない回の、入りの箱の和（和を箱にしない重ねは出力の箱：[`wants`] が要る範囲を切る）
        if turn == Turn::Boxes && p.kind == super::K_MIX {
            p.tile = if joins(&p) { whole } else { span(&p, &b) };
        }
        // 地図を丸めずに読める箱の元（[`cover`]）
        if matches!(p.kind, K_SHIFT | K_COLOR | K_TILE) {
            p.place = corners(b[0]);
        }
        p.flat = source_of(&p, from);
        if turn == Turn::Boxes && moved {
            p.flat |= F_MOVED;
        }
        if p.kind == K_TILE {
            p.keep = fills(&p, b[0]);
        }
        if p.kind == super::K_DISP {
            (p.mid, p.crop) = (b[0], b[1]);
            let own = super::inputs_of(&p, inputs).get(1).is_some_and(|&j| own_map(prims, inputs, j));
            let near = (own && seen) || !meet(p.crop, read_box(&p)).is_empty();
            if turn == Turn::Settle && !near {
                still(&mut p);
                p.flat = F_STILL | from;
                p.place = corners(b[0]);
            }
        }
        p.zone = if clear(&p) {
            // 透明な層の箱は、中身を置く層の箱で切る（中身を置く層の箱を決める回では空）。箱のない層は空
            if turn == Turn::Base { PixelBox::EMPTY } else { meet(span(&p, &b), base) }
        } else if many && seen && plain == 1 && joins(&p) && b[2].is_empty() && !meet(p.tile, p.crop).is_empty() {
            // 片方だけが中身そのものの重ねは、要る範囲がどちらの入りの箱にもかからず、間にあるとき、部分領域の全体
            p.sub
        } else if (turn == Turn::Base && p.kind == super::K_CONV)
            || (ends && wraps(&p) && !meet(b[0], p.tile).is_empty())
        {
            p.sub
        } else if ends && p.kind == super::K_CONV && !biased(&p) && meet(b[0], p.crop).is_empty() {
            speck(&p, at)
        } else if p.pass != 0 && of_source(&p, inputs) {
            b[0]
        } else if turn == Turn::Base && was_disp(&p) {
            // 幾何の段で feOffset に替わったものも、替える前の届きで進める
            let far = half_out(p.frac.map(|v| v * 2.0));
            meet(p.sub, expand(b[0], far[0], far[1]))
        } else {
            span(&p, &b)
        };
        last = p.zone;
        if let Some(o) = prims.get_mut(i) {
            *o = p;
        }
    }
    Ok(last)
}

/// 片方の入りをそのまま返す arithmetic（k2 か k3 だけが 1、ほかが 0。Chrome 159 の出力では、係数ごとに 1/4096 までの違いは同じと
/// みる）を、その入りを通すだけの feOffset（ずらし 0）にする：8 ビットに置かずに次のプリミティブへ渡る。feDisplacementMap のない
/// filter では替えない（ADR-208 の値のまま）。
fn mix_through(q: &mut PlanPrim) {
    let is = |k: [f64; 4]| q.color.iter().zip(k).all(|(v, k)| (v - k).abs() <= 1.0 / 4096.0);
    if q.kind != super::K_MIX || q.aux != super::MIX_ARITHMETIC {
        return;
    }
    if is([0.0, 0.0, 1.0, 0.0]) {
        q.inputs[0] = q.inputs[0].saturating_add(1);
    } else if !is([0.0, 1.0, 0.0, 0.0]) {
        return;
    }
    (q.kind, q.aux, q.color) = (K_SHIFT, 0, [0.0; 4]);
    q.inputs[1] = 1;
}

/// 後ろから 1 回：filter の出力の要る範囲 `need` を Chrome の境（余白なし。feDisplacementMap は ⌈|E|/2⌉ ちょうど。計画の読む範囲は段
/// ごとに広いので、段を重ねると届くかの決めが食い違う）で戻し、feDisplacementMap の出る箱（[`PlanPrim::tile`]）と、プリミティブごとの
/// 入りに要る範囲（[`PlanPrim::crop`]。feDisplacementMap は、地図には [`read_box`]、`in` には出る箱を ⌈|E|/2⌉ だけ広げた箱）を置く。
/// 出る箱も、読み手の要る範囲（地図を読む箱で狭めたもの）に狭める。値を通すだけの・色の段の・feTile の `crop` は [`cover`] が読む
/// 値に要る範囲、ほかは層の箱に要る範囲（feTile の求め方だけが違う）。feTile には、要る範囲が 1 周期に収まるか（[`PlanPrim::edge`]：
/// 1 は値に、2 は層の箱にも）と動かす量も置く。中身と決まった色を読む範囲の、和と、どれかが中身を置く層の箱 `base` にかかるかを
/// 返す（[`settle`]）。払いはプリミティブごとに 8 回・入りごとに 1 回まで。
#[inline(never)]
fn wants(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    (need, base): (PixelBox, PixelBox),
    budget: &Budget<'_>,
) -> Result<(PixelBox, bool), Error> {
    // 読み手の要る範囲の和の置き場（`zone`：出る箱の全体に要る範囲、`crop`：地図を読む箱で狭めた範囲、`mid`：そのうち値に要る範囲。
    // feDisplacementMap の `mid` は `in` の層の箱なので置かない）
    let end = prims.len().saturating_sub(1);
    for (i, p) in prims.iter_mut().enumerate() {
        budget.spend(cost::FILTER_ZONE)?;
        p.zone = if i == end { need } else { PixelBox::EMPTY };
        p.crop = p.zone;
        if p.kind != super::K_DISP {
            p.mid = p.zone;
        }
    }
    let (mut low, mut seen) = (PixelBox::EMPTY, false);
    for i in (0..prims.len()).rev() {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(mut p) = prims.get(i).copied() else { continue };
        // 片方の入りの箱の外を捨てる重ね（in・out・atop・片側だけの arithmetic）のうち、上流に feDisplacementMap のあるものと、下流の
        // feDisplacementMap の `in` に届くものは、要る範囲を出力の箱で切ってから戻す（Chrome 159 の絵から決めた。地図だけに届く重ねは
        // 切らない：feConvolveMatrix の箱の決めが逆になる）
        if p.kind == super::K_MIX && p.flat & (F_MOVED | F_INTO) != 0 && !joins(&p) {
            (p.crop, p.zone, p.mid) = (meet(p.crop, p.tile), meet(p.zone, p.tile), meet(p.mid, p.tile));
        }
        // 入りに要る範囲（1 つ目・2 つ目からあと）：狭めた範囲から・出る箱の全体から・値に要る範囲から
        let (c, all, near) = if p.kind == super::K_DISP {
            let far = half_out(p.frac);
            let out = meet(p.sub, p.zone);
            p.tile = meet(out, p.crop);
            let wide = |b: PixelBox| expand(b, far[0], far[1]);
            let c = [wide(p.tile), read_box(&p)];
            (c, [wide(out), out], c)
        } else {
            let [mut c, mut all, mut near] =
                [need_behind(&p, p.crop, budget)?, need_behind(&p, p.zone, budget)?, need_behind(&p, p.mid, budget)?];
            if p.kind == K_TILE {
                let (turn, some) = (one_turn(&p.tile, p.crop), one_turn(&p.tile, meet(p.sub, p.mid)));
                (p.edge, p.shift) = (turn.0.saturating_add(some.0), some.1);
                // 層の箱は、折り返す矩形の全体を求める。値は、折り返すときだけ
                (c, all) = (entire(&p.tile, c), entire(&p.tile, all));
                if some.0 == 0 {
                    near = entire(&p.tile, near);
                }
            }
            ([c; 2], [all; 2], [near; 2])
        };
        for (n, &j) in super::inputs_of(&p, inputs).iter().enumerate() {
            budget.spend(cost::FILTER_ZONE)?;
            let pick = |v: [PixelBox; 2]| if n == 0 { v[0] } else { v[1] };
            let into = if p.kind == super::K_DISP { n == 0 } else { p.flat & F_INTO != 0 };
            if matches!(j, IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA) {
                low = low.union(&pick(all));
                seen = seen || !meet(pick(all), base).is_empty();
            } else if let Some(o) = prims.get_mut(j as usize).filter(|_| (j as usize) < i) {
                // 続けて読む feTile だけは、領域で切る前の部分領域の全体を求める
                let far = pick(c);
                o.crop = o.crop.union(&if p.kind == K_TILE { far } else { meet(far, o.sub) });
                o.zone = o.zone.union(&pick(all));
                o.flat |= if into { F_INTO } else { 0 };
                if o.kind != super::K_DISP {
                    o.mid = o.mid.union(&pick(near));
                }
            }
        }
        if p.kind == K_FLOOD {
            let b = meet(p.sub, p.zone);
            low = low.union(&b);
            seen = seen || !meet(b, base).is_empty();
        }
        // [`cover`] は値に要る範囲、重ねは層の箱に要る範囲を読む
        if p.kind == super::K_CONV {
            // wrap が折り返す前に読む範囲（[`wraps`] が読む）
            p.mid = super::conv::window(&p, meet(p.sub, p.crop));
        }
        p.crop = if matches!(p.kind, K_SHIFT | K_TILE) { near[0] } else { c[0] };
        if let Some(o) = prims.get_mut(i) {
            *o = p;
        }
    }
    Ok((low, seen))
}

/// 折り返す矩形 `t` のタイルの、要る範囲 `out` が 1 周期に収まるか（1）と、入りを動かす量（周期の倍数）。
fn one_turn(t: &PixelBox, out: PixelBox) -> (u8, [i64; 2]) {
    let s = [super::wrap(out.x0, t.x0, t.x1), super::wrap(out.y0, t.y0, t.y1)];
    let by = [out.x0.saturating_sub(s[0]), out.y0.saturating_sub(s[1])];
    let fits = !out.is_empty() && !t.is_empty() && contains(&moved(*t, by), &out);
    if fits { (1, by) } else { (0, [0; 2]) }
}

/// プリミティブ `p`（feDisplacementMap のほか）の出力の箱 `need` のために入りに要る範囲（Chrome の境。払いは 2 回）。
fn need_behind(p: &PlanPrim, need: PixelBox, budget: &Budget<'_>) -> Result<PixelBox, Error> {
    let mut q = *p;
    q.inputs = [0, 1];
    let mut one = [PixelBox::EMPTY];
    super::backward(core::slice::from_ref(&q), &[IN_SOURCE_GRAPHIC], need, Back::Bound, one.as_mut_slice(), budget)
}

/// プリミティブ `q` の値が画像の区画をそのまま読むか（1 つ目の入りの印は `from`）。feDisplacementMap は `in` の印を残す（[`origin`] が
/// 読む。読み手には渡さない）。
fn source_of(q: &PlanPrim, from: u8) -> u8 {
    match q.kind {
        super::K_RASTER => F_RAW,
        K_SHIFT | K_COLOR | super::K_DISP => from,
        _ => 0,
    }
}

/// 届かない地図の feDisplacementMap `q` を、`in` を −E/2 だけ動かす feOffset にする。読む箱の片側の届き（[`PlanPrim::d`]）は
/// 残す（[`super::backward`]：Chrome は、地図が届くかを決める前の届きで `in` を求める）。
fn still(q: &mut PlanPrim) {
    let half = q.frac.map(|v| -v / 2.0);
    q.kind = K_SHIFT;
    q.inputs[1] = 1;
    q.shift = half.map(super::round_shift);
    q.frac = half.map(super::cap_shift);
    (q.edge, q.keep, q.aux) = (0, 0, 0);
}

/// 要る範囲が scale だけ広がるもの（走査の幅を中身の層の幅で数える：`plan/fx.rs` の見積もり）：feDisplacementMap と、地図が届かず
/// 始めから feOffset に替わったもの（[`still`] が残した届きで分かる。ほかの feOffset の届きは 0）。
pub(crate) fn spreading(p: &PlanPrim) -> bool {
    p.kind == super::K_DISP || was_disp(p)
}

/// 地図が届かず、幾何の段で feOffset に替わった feDisplacementMap か（[`still`] が残した届きで分かる）。
fn was_disp(p: &PlanPrim) -> bool {
    p.kind == K_SHIFT && p.d != [0; 2]
}

/// [`settle`] が地図の届かない feDisplacementMap を替えた feOffset か（[`super::zones`] が進む前に見る）。区域が空なら値も透明に
/// する：[`loosen`] の数え方では、区域の空の feDisplacementMap は `in` の区画を生かさない。
pub(super) fn stilled(p: &PlanPrim) -> bool {
    p.kind == K_SHIFT && p.flat & F_STILL != 0
}

/// [`PlanPrim::vlinear`]：区画の値の空間が sRGB か linearRGB か決まらない（見積もりだけ。どちらの空間の読み手も空間を直す手間を
/// 払うとみる）。
const LINEAR_ANY: u8 = 2;

/// 見積もりの前向きのあとに 1 回（払いはプリミティブごとに 1 回）：feDisplacementMap が計画では feOffset に替わって（中身の箱が
/// 狭ければ地図が届かないことがある）、読み手が `in` の遅れた値をじかに読む分を、読む手間・連鎖の深さ・区画に足す。feDisplacementMap
/// 自身の手間と区画は残すので、替わっても替わらなくても見積もりは計画以上になる。
///
/// - `in` が区画の値なら連鎖の深さは変わらない。空間が自分と違えば、どちらの空間の読み手も直すとみる（[`LINEAR_ANY`]）
/// - `in` が連鎖の値なら、自分を連鎖の頭とみて、`in` の連鎖の手間と深さを持つ（元の区画は自分の区画。空間は同じく、`in` のものと
///   違えばどちらの読み手も直すとみる）
/// - それを読む色の段とタイルは手間と深さを数え直す。計画では、値が透明になって（ずらした `in` が部分領域の外へ出る）連鎖の
///   始まりが後ろへずれることもあるので、深さは上限に達しても戻さない。計画で値を区画に置くかもしれないもの（深さの上限・入りを
///   8 ビットに置くタイル）は、区画に置く分（区画の元を自分にする：[`super::producer`]）と、置かずに連鎖で読む分の両方を数え、
///   空間も決まらないとみる
pub(super) fn loosen(prims: &mut [PlanPrim], inputs: &[u32], budget: &Budget<'_>) -> Result<(), Error> {
    use super::{CHAIN_BASE, MAX_CHAIN, V_ALPHA, V_CHAIN, V_CONST, V_EMPTY, V_SLOT, V_SOURCE};
    // 連鎖 1 本の手間の上限（深さの上限まで、どの段も空間を直すとき）
    const STEP: u64 = if cost::FILTER_TILE > cost::COLOR_STEP { cost::FILTER_TILE } else { cost::COLOR_STEP };
    const FULL: u64 =
        CHAIN_BASE + MAX_CHAIN as u64 * (STEP + 3 * cost::FILTER_CONVERT + cost::DISP_LAY + cost::OP_STEP);
    for i in 0..prims.len() {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(mut p) = prims.get(i).copied() else { continue };
        let first = super::inputs_of(&p, inputs).first().copied();
        let v = super::value_in(prims, first, i);
        // 自分の値が透明（feDisplacementMap は区域が空。計画の区域はその内なので、替わった feOffset の値も透明）か、元に
        // feDisplacementMap がなければ変わらない
        let root = super::slot_src(prims, v).and_then(|s| prims.get(s));
        let loose = root.is_some_and(|o| o.kind == super::K_DISP || o.vbase == V_CHAIN);
        let disp = p.kind == super::K_DISP;
        if p.vbase == V_EMPTY || (disp && p.zone.is_empty()) || (!disp && !loose) {
            continue;
        }
        let me = i as u32;
        // 自分の空間で区画に置くか、入りの空間のまま読ませるかが決まらない値の空間
        let either = if v.1 == p.linear { v.1 } else { LINEAR_ANY };
        match p.kind {
            super::K_DISP => match v.0 {
                V_CHAIN => {
                    let Some(h) = prims.get(v.2 as usize) else { continue };
                    let conv = if h.linear != p.linear { cost::FILTER_CONVERT } else { 0 };
                    (p.vbase, p.vlinear, p.vsrc) = (V_CHAIN, either, me);
                    (p.vcost, p.vdepth, p.bsrc) = (h.vcost.saturating_add(conv), h.vdepth, me);
                }
                V_CONST => p.vlinear = LINEAR_ANY,
                V_SOURCE | V_ALPHA | V_SLOT => p.vlinear = either,
                _ => {}
            },
            _ if p.kind == K_SHIFT || (p.kind == K_TILE && p.pass != 0) => {
                (p.vbase, p.vlinear, p.vsrc) = (v.0, v.1, v.2);
            }
            K_COLOR | K_TILE => {
                let tile = p.kind == K_TILE;
                let (c, d, b) = super::chain_cost(prims, v, p.linear, tile);
                let c = if tile { c } else { c.saturating_add(laid_cost(p.flat, super::space_of(prims, v), p.linear)) };
                let own = d >= MAX_CHAIN || (tile && super::tile_settles(prims, &p, v));
                (p.vbase, p.vsrc) = (V_CHAIN, me);
                p.vlinear = match (tile, own) {
                    (false, _) => p.linear,
                    (true, false) => v.1,
                    (true, true) => either,
                };
                (p.vcost, p.vdepth) = (c.min(FULL), d.min(MAX_CHAIN));
                p.bsrc = if own { me } else { b };
                // 区域の空の段は区画を持たないが、計画で連鎖のままなら元の区画を先の読み手まで生かすので、1 画素の区画を数える
                if own && p.zone.is_empty() && i.saturating_add(1) < prims.len() {
                    p.zone = PixelBox { x0: 0, y0: 0, x1: 1, y1: 1 };
                }
            }
            _ => continue,
        }
        if let Some(o) = prims.get_mut(i) {
            *o = p;
        }
    }
    Ok(())
}

/// 箱 `b` の左・上・右・下を [`PlanPrim::place`] に置く形。
pub(super) fn corners(b: PixelBox) -> [f64; 4] {
    [b.x0, b.y0, b.x1, b.y1].map(|v| v as f64)
}

/// [`PlanPrim::place`] に置いた箱（[`corners`]）。
fn boxed(v: [f64; 4]) -> PixelBox {
    let [x0, y0, x1, y1] = v.map(|v| v as i64);
    PixelBox { x0, y0, x1, y1 }
}

/// feConvolveMatrix の wrap が折り返すか（[`wants`] のあと）：読む範囲が端の矩形に収まらない。
fn wraps(p: &PlanPrim) -> bool {
    p.kind == super::K_CONV && p.edge == super::conv::EDGE_WRAP && !contains(&p.tile, &p.mid)
}

/// 入り `j` の地図が中身そのものか：SourceGraphic か、それをじかに読む折り返さない feTile（Chrome は、同じ空間の中身を読むこの
/// feTile を切らない。ADR-208 (6)(p)）。要る範囲が空なら、折り返すものがない。
fn own_map(prims: &[PlanPrim], inputs: &[u32], j: u32) -> bool {
    let tile = |q: &PlanPrim| (q.edge == 2 || q.crop.is_empty()) && of_source(q, inputs);
    j == IN_SOURCE_GRAPHIC || prims.get(j as usize).is_some_and(tile)
}

/// 同じ空間（sRGB）の中身をじかに読む feTile か。
fn of_source(q: &PlanPrim, inputs: &[u32]) -> bool {
    q.kind == K_TILE && q.linear == 0 && super::inputs_of(q, inputs).first() == Some(&IN_SOURCE_GRAPHIC)
}

/// 空でない要る範囲 `need` を、折り返す矩形 `tile` の全体にする。
fn entire(tile: &PixelBox, need: PixelBox) -> PixelBox {
    if need.is_empty() { need } else { *tile }
}

/// feDisplacementMap `p` が地図を読む箱（[`settle`] の決め）：出る箱と、`in` の層の箱を ⌈|E|/2⌉ だけ広げた箱との交わり。
fn read_box(p: &PlanPrim) -> PixelBox {
    let far = half_out(p.frac);
    meet(p.tile, expand(p.mid, far[0], far[1]))
}

/// プリミティブ `i` の feDisplacementMap `p` が、番号 `map` の地図をどう読むか（[`PlanPrim::flat`]）：地図を読む箱（[`read_box`]）
/// の値を丸めずに読めれば（[`smooth`]）丸めずに（1）、ほかは 8 ビットに置いて（0）読む。
pub(super) fn map_read(prims: &[PlanPrim], p: &PlanPrim, (map, i): (Option<u32>, usize)) -> u8 {
    let (c, b) = (cover_in(prims, map, i), read_box(p));
    let cross = space_in(prims, map, i) != p.linear;
    let image = map.and_then(|j| prims.get(j as usize)).is_some_and(|q| q.kind == super::K_RASTER);
    // 画像をじかに、空間を変えて読むなら、どこまで読んでも丸めない（引き伸ばした画像でも）
    u8::from((cross && image) || smooth(if cross { tint(c) } else { c }, &b))
}

/// 値を通すだけの・色の段の・決まった色のプリミティブ `p` の値を、feDisplacementMap が地図として 8 ビットに置かずに読める箱
/// （[`PlanPrim::place`] に置く形（[`packed`]））と、色の段が入りを 8 ビットに置いてから通すか（[`F_LAID`]）。`c` は入りの箱、`cross` は
/// 入りの色の空間が違うか、`from`・`clip` は入りの部分領域と切る矩形の重なり（[`clip_in`]）、`base` は折り返す矩形と比べる箱
/// （[`base_in`]）。[`PlanPrim::place`] は入りの層の箱、[`PlanPrim::crop`] は入りに要る範囲（[`settle`] が置いた）。Chrome 159 の出力で
/// 照らした形（ADR-214 (2)）：
///
/// - 8 ビットの値（中身・区画）は限りなし（[`ALL`]）。色の段（透明を透明のまま返すもの）と整数の feOffset は受け継ぐ。等倍でない画像は
///   画像の箱に収まるか、4 辺をすべて覆えば丸めない。元の画素の途中で切れた画像（[`torn`]）は中身と同じ
/// - 決まった色と、透明を塗る色の段は、自分の部分領域が箱になる
/// - 端数の feOffset：8 ビットのままの値は何度でも、色の段を通った限りなしの値は 1 度だけ、入りの層の箱を動かして外へ丸めた箱に
///   なり、端数の軸の辺を両方とも覆っても丸めずに読む（等倍の画像をずらして色の段に通した値だけは、4 辺とも覆う）。箱のある値は、
///   画素が欠ける側の 1 画素を除いた箱になり、縁の印（[`RIMS`]）が付く。もう動かせない値（[`SLID`]）は 8 ビットに置いてから動かす
/// - 色の段は、次のどれかなら入りを 8 ビットに置いてから通す：入りが途中で 8 ビットに置いた値（[`DONE`]。空間を変えて読む段でも）、
///   透明を塗る色の段で要る範囲が入りの箱に収まらない、端数でずらした箱のある値で、要る範囲（切る矩形の内だけ）がその箱に収まらない
///   （[`OPEN`]）。置いたあとは丸めずに読める：置いたタイルと中身なら限りなし、ずらした値なら、端数でずらした 8 ビットの画像と同じ箱
/// - 何も折り返さない feTile と、要る範囲が 1 周期に収まる feTile は、入りを周期の倍数だけ動かして通す。縁の印が残れば 8 ビットに
///   置く。層としては折り返すのに値だけが 1 周期に収まるなら、8 ビットのままの値でなければ折り返したものとして読む
/// - 折り返す feTile：8 ビットのままの値はそのまま。色の段の値は、もう動かせない印も穴の印（[`HOLE`]：要る範囲に入りの層の箱の外の
///   所がある）もなく、箱が折り返す矩形（入りの部分領域で切る）を覆い、折り返す矩形が `base`（値の元の
///   層の箱を、ずらした分だけ動かしたもの。決まった色は中身を置く層の箱）に収まるときだけ自分の部分領域になり、ほかは 8 ビットに
///   置く
/// - 部分領域が箱を切れば、切れた軸は覆っても丸めずに読まない（切った箱に収まるときだけ）
///
/// 端数でずらした値の縁の 1 画素（Chrome は覆う割合の半端な α で置く。sumie の feOffset は画素へ寄せるので縁を持たない）と、空間を
/// 変えるだけの読み手が置く分は、合わせない（既知の差。ADR-214 (6)）。
pub(super) fn cover(
    p: &PlanPrim,
    c: Cover,
    cross: bool,
    (from, clip, base): (PixelBox, PixelBox, PixelBox),
) -> ([f64; 4], u8) {
    // 空間の変換は、入りに色の段を通すのと同じ
    let (b, on) = if cross { tint(c) } else { c };
    let free = b == ALL;
    let image = c.1 & IMAGE != 0;
    let raw = on & RAW != 0;
    // 自分の部分領域で切る：切れれば、覆うときの決めを外す。端数でずらした縁（箱のすぐ外の 1 画素）も切れば、縁の印を外す
    let cut = |b: PixelBox, on: u32| {
        let gone = |cut: bool, m: u32| if cut { m } else { 0 };
        let lost = on
            & (gone(p.sub.x0 >= b.x0, RIM_X0)
                | gone(p.sub.y0 >= b.y0, RIM_Y0)
                | gone(p.sub.x1 <= b.x1, RIM_X1)
                | gone(p.sub.y1 <= b.y1, RIM_Y1));
        let on = (on & !lost) | if lost != 0 { TORN } else { 0 };
        let on = if contains(&p.sub, &expand(b, 1, 1)) { on } else { on & !KEPT };
        if b == ALL {
            return (b, on);
        }
        // 覆う軸が切れれば、収まるときだけ（ほかの軸で切れても、覆う軸の決めは変わらない）
        let x = on & WIDE_X != 0 && (p.sub.x0 > b.x0 || p.sub.x1 < b.x1);
        let y = on & WIDE_Y != 0 && (p.sub.y0 > b.y0 || p.sub.y1 < b.y1);
        (meet(b, p.sub), if x || y { on & !WIDE } else { on })
    };
    // 要る範囲（入りの側）に、入りの層の箱の外の所がある
    let hole = if contains(&boxed(p.place), &p.crop) { 0 } else { HOLE };
    // 縁の残る値（変換の前の印で見る）
    let open = c.1 & OPEN != 0;
    // 引き伸ばした画像は、どこまで読んでも置き直さない（もう 8 ビット）
    let fits = on & (BENT | MIRRORED) == BENT || smooth((b, on & WIDE), &p.crop);
    // 部分領域に切られた外は、縁とみない
    let open = open && !contains(&b, &meet(p.crop, clip));
    let laid = p.kind == K_COLOR && (c.1 & DONE != 0 || (p.clear == 0 && !fits) || open);
    // 折り返したタイルの値。折り返す矩形の、入りの部分領域（filter の領域で切ったもの）の外の所は見ない
    let rect = meet(p.tile, from);
    let turned = match on {
        _ if raw => RAW | (on & DONE),
        0 if (free || contains(&b, &rect)) && contains(&base, &rect) => HOLE | on,
        _ => RAW | DONE,
    };
    let out = match p.kind {
        K_FLOOD => (p.sub, 0),
        // 透明を塗る色の段と、縁の残る値の色の段：要る範囲が箱に収まらなければ、8 ビットに置いてから通す
        K_COLOR if p.clear == 0 && fits => (p.sub, (tint((b, on)).1 & (SLID | HOLE)) | hole),
        K_COLOR if p.clear == 0 => (p.sub, hole),
        K_COLOR if open => {
            // 置いた値は、端数でずらした 8 ビットの画像と同じ（箱は縁の画素まで。入りの部分領域に切られていない軸は、覆えば丸めない）
            let (x, y) = (c.1 & (RIM_X0 | RIM_X1) != 0, c.1 & (RIM_Y0 | RIM_Y1) != 0);
            let e = expand(b, i64::from(x || !y), i64::from(y || !x));
            let torn = c.1 & TORN != 0
                || (x && (clip.x0 > e.x0 || clip.x1 < e.x1))
                || (y && (clip.y0 > e.y0 || clip.y1 < e.y1));
            let wide = if x { WIDE_X } else { 0 } | if y { WIDE_Y } else { 0 };
            let (b, on) = cut(meet(e, clip), SLID | if torn { 0 } else { wide });
            (b, on | hole)
        }
        K_COLOR => {
            let (b, on) = tint((b, on));
            let (b, on) = cut(b, on);
            (b, on | hole)
        }
        K_SHIFT => {
            let whole = p.frac.map(shift_whole);
            let to = if free { b } else { moved(b, p.shift) };
            if whole == [true; 2] {
                let on = if free { on & !IMAGE } else { on };
                cut(to, on | hole)
            } else if free || raw || on & BENT != 0 {
                let axis = |k: usize, m: u32| if whole.get(k) == Some(&true) { 0 } else { m };
                let wide = if image && !raw { WIDE } else { axis(0, WIDE_X) | axis(1, WIDE_Y) };
                let on = if raw || on & BENT != 0 { RAW | SLED | (on & (IMAGE | DONE)) } else { SLID };
                cut(slid(boxed(p.place), p.frac), on | wide)
            } else if on & !(HOLE | TURNED) != 0 {
                // もう動かせない値は、8 ビットに置いてから動かす
                let axis = |k: usize, m: u32| if whole.get(k) == Some(&true) { 0 } else { m };
                cut(slid(boxed(p.place), p.frac), RAW | SLED | DONE | axis(0, WIDE_X) | axis(1, WIDE_Y))
            } else {
                // 画素が欠ける側の 1 画素を除く
                let f = shift_frac(p, 0, to);
                let off = |m: u8| i64::from(f & m != 0);
                let rim = |v: f64, lo: u32, hi: u32| match shift_whole(v) {
                    true => 0,
                    false if v > 0.0 => lo,
                    false => hi,
                };
                let rims = rim(p.frac[0], RIM_X0, RIM_X1) | rim(p.frac[1], RIM_Y0, RIM_Y1);
                let b = PixelBox {
                    x0: to.x0.saturating_add(off(FRAC_X0)),
                    y0: to.y0.saturating_add(off(FRAC_Y0)),
                    x1: to.x1.saturating_sub(off(FRAC_X1)),
                    y1: to.y1.saturating_sub(off(FRAC_Y1)),
                };
                cut(b, SLID | rims | KEPT | OPEN)
            }
        }
        // 折り返さないタイル（要る範囲が 1 周期に収まるものも）は、入りを周期の倍数だけ動かして通す（箱のある値を端数でずらした縁が
        // 残れば、8 ビットに置く）
        _ if (p.pass != 0 || p.edge != 0) && on & RIMS != 0 => (p.sub, RAW | DONE),
        // 値だけが 1 周期に収まる折り返すタイルは、8 ビットのままの値でなければ折り返したもの
        _ if p.pass == 0 && p.edge == 1 && !raw => (p.sub, turned),
        _ if p.pass != 0 || p.edge != 0 => {
            let done = if p.edge == 1 && !raw && turned & DONE != 0 { RAW | DONE } else { 0 };
            // 前の段の穴は残さない（次に折り返すタイルが `base` と比べる）。折り返しが付けたものは残す
            let on = if on & TURNED == 0 { on & !HOLE } else { on };
            cut(if free { b } else { moved(b, p.shift) }, on | hole | done)
        }
        _ => (p.sub, turned | TURNED),
    };
    (packed(out), if laid { F_LAID } else { 0 })
}

/// [`Cover`] の値を、8 ビットに置かずに色の段（透明を透明のまま返すもの。空間の変換も）に通したもの。
fn tint((b, on): Cover) -> Cover {
    let axis = |m: u32, w: u32| if on & KEPT != 0 && on & m != 0 { w } else { 0 };
    let wide = axis(RIM_X0 | RIM_X1, WIDE_X) | axis(RIM_Y0 | RIM_Y1, WIDE_Y);
    let wide = if on & IMAGE != 0 && on & WIDE != 0 { WIDE } else { on & WIDE | wide };
    let bent = if on & (BENT | SLED) != 0 { SLID } else { 0 };
    // 折り返した 8 ビットの値
    let turned = if on & (RAW | SLED) == RAW && b != ALL { HOLE } else { 0 };
    (b, wide | (on & (SLID | HOLE)) | bent | turned)
}

/// 覆えば丸めずに読む印（両方の軸）。
const WIDE: u32 = WIDE_X | WIDE_Y;

/// プリミティブ `i` の入り `j` の部分領域（中身は限りなし）。
pub(super) fn sub_in(prims: &[PlanPrim], j: Option<u32>, i: usize) -> PixelBox {
    j.filter(|&j| (j as usize) < i).and_then(|j| prims.get(j as usize)).map_or(GEOM, |q| q.sub)
}

/// プリミティブ `i` の入り `j` の値を切る矩形の重なり：整数の feOffset は、入りを切った矩形を動かしたもの ∩ 部分領域（[`clip`] が
/// [`PlanPrim::tile`] に置く）。ほかは部分領域（中身は限りなし）。
pub(super) fn clip_in(prims: &[PlanPrim], j: Option<u32>, i: usize) -> PixelBox {
    match j.filter(|&j| (j as usize) < i).and_then(|j| prims.get(j as usize)) {
        Some(q) if q.kind == K_SHIFT => q.tile,
        Some(q) => q.sub,
        None => GEOM,
    }
}

/// feOffset `p` の値を切る矩形の重なり（`from` は入りの [`clip_in`]。端数でずらせば自分の部分領域から始め直す）。
pub(super) fn clip(p: &PlanPrim, from: PixelBox) -> PixelBox {
    if whole(p) { meet(moved(from, p.shift), p.sub) } else { p.sub }
}

/// プリミティブ `i` の入り `j` の値の色の空間（linearRGB なら 1。中身と画像は sRGB）。
pub(super) fn space_in(prims: &[PlanPrim], j: Option<u32>, i: usize) -> u8 {
    match j.filter(|&j| (j as usize) < i).and_then(|j| prims.get(j as usize)) {
        Some(q) if !matches!(q.kind, super::K_ELEMENT | super::K_RASTER) => q.linear,
        _ => 0,
    }
}

/// 見積もり：色の段 `p`（番号 `i`）が、計画で入り `j` を 8 ビットに置いて読むかもしれないか（[`cover`]）。区画の値と中身をじかに
/// 読む段は置かない。
pub(super) fn may_lay(prims: &[PlanPrim], p: &PlanPrim, (j, i): (Option<u32>, usize)) -> bool {
    let q = j.filter(|&j| (j as usize) < i).and_then(|j| prims.get(j as usize));
    p.kind == K_COLOR
        && q.is_some_and(|q| matches!(q.kind, K_FLOOD | K_SHIFT | K_COLOR | K_TILE | super::K_RASTER | super::K_DISP))
}

/// 色の段が入りを 8 ビットに置いて読み直す手間（`flat`：[`F_LAID`] の印。置かなければ 0）：空間 `from` の値を置く空間へ直し、自分の
/// 空間 `to` へ直す分から、連鎖の手間（`chain_cost`）が数えた、じかに直す分を除く。
pub(super) fn laid_cost(flat: u8, from: Option<u8>, to: u8) -> u64 {
    if flat & F_LAID == 0 {
        return 0;
    }
    let at = u8::from(flat & F_LAID_LINEAR != 0);
    let from = from.unwrap_or(at);
    let turns = u64::from(from != at).saturating_add(u64::from(at != to)).saturating_sub(u64::from(from != to));
    cost::DISP_LAY.saturating_add(turns.saturating_mul(cost::FILTER_CONVERT))
}

/// feOffset `p` のずらしが 2 軸とも整数か。
fn whole(p: &PlanPrim) -> bool {
    p.frac.map(shift_whole) == [true; 2]
}

/// feTile（プリミティブ `i` の `p`、入りは `j`）の折り返す矩形が収まるかを比べる箱（[`cover`]）：決まった色なら中身を置く層の箱
/// `base`、値を通すだけの段のあとならその段が運んだ箱（[`carry`]）、ほか（中身・画像・区画の値）なら入りの層の箱。
pub(super) fn base_in(prims: &[PlanPrim], p: &PlanPrim, (j, i): (Option<u32>, usize), base: PixelBox) -> PixelBox {
    match j.filter(|&j| (j as usize) < i).and_then(|j| prims.get(j as usize)) {
        Some(q) if q.kind == K_FLOOD => base,
        Some(q) if matches!(q.kind, K_SHIFT | K_COLOR | K_TILE) && !boxed(q.color).is_empty() => boxed(q.color),
        _ => boxed(p.place),
    }
}

/// 値を通すだけの段 `p`（色の段・整数の feOffset・折り返さない feTile）のあとの、比べる箱（[`base_in`]）：入りの箱 `b` を、ずらした
/// 分だけ動かす（段が塗る・切るのは見ない）。[`PlanPrim::color`]（この 3 つの段が使わない欄）に置く。ほかの段は空。
pub(super) fn carry(p: &PlanPrim, b: PixelBox) -> [f64; 4] {
    corners(match p.kind {
        K_COLOR => b,
        K_SHIFT if whole(p) => moved(b, p.shift),
        K_TILE if p.pass != 0 || p.edge != 0 => moved(b, p.shift),
        _ => PixelBox::EMPTY,
    })
}

/// 色の段 `i` が、入り `j` を 8 ビットに置くときの空間（[`F_LAID_LINEAR`]）：入りのプリミティブの空間。決まった色（feFlood）をじかに
/// 読むなら sRGB。
pub(super) fn laid_space(prims: &[PlanPrim], j: Option<u32>, i: usize) -> u8 {
    let flood = j.and_then(|j| prims.get(j as usize)).is_some_and(|q| q.kind == K_FLOOD);
    if flood || space_in(prims, j, i) == 0 { 0 } else { F_LAID_LINEAR }
}

/// 計画の f32 の表の長さ（持たない）。
pub(super) fn table_len(_p: &PlanPrim) -> u64 {
    0
}

/// [`build`] の手間の上限。
pub(super) fn table_work(_p: &PlanPrim) -> u64 {
    0
}

/// 計画の f32 の表を `out` に足す（持たない）。
pub(super) fn build(
    _tree: &Tree,
    _p: &PlanPrim,
    _cx: &PrimCx,
    _out: &mut MVec<'_, f32>,
    _budget: &Budget<'_>,
) -> Result<bool, Error> {
    Ok(false)
}

/// 地図の 1 画素（乗算済みの f32）のチャンネル `k` の、乗算を外した値。1 で頭打ち（丸めずに読む値の割り算の誤差で、ずらしが
/// 届き（[`reach`]）の外へ出ないように）。
fn channel(c: Px, k: u8) -> f32 {
    let a = c[3];
    let v = if k >= 3 {
        a
    } else if a > 0.0 {
        c.get(usize::from(k)).copied().unwrap_or(0.0) / a
    } else {
        0.0
    };
    if v < 1.0 { v } else { 1.0 }
}

/// 位置 `p` の出る画素が読む画素（チャンネルの値 `c`・ずらしの大きさ `e`・`in` を置く層の原点 `near` と結果を置く層の原点 `over`
/// （[`origin`]））：⌈a⌉ − 1 − near、a = f32(f32(f32(p + over + 0.5) + d) + (near − over))、d = f32(f32(c − 0.5) · E)。原点を
/// 足してから f32 に丸めるので、位置がちょうど整数になる所（奇数の scale と 8 ビットの地図）の丸めの向きが Chrome と同じになる。
/// 原点は計画で 1 度だけ決まるので、どの範囲を描いても同じ値になる。
fn source(p: i64, c: f32, e: f32, (near, over): (i64, i64)) -> i64 {
    let at = (p.saturating_add(over) as f32 + 0.5) + (c - 0.5) * e;
    let at = at + near.saturating_sub(over) as f32;
    (at.ceil() as i64).saturating_sub(1).saturating_sub(near)
}

/// プリミティブ `i` の feDisplacementMap `p` の原点 [n.x, n.y, o.x, o.y]（軸ごとに位置へ足す整数。[`source`] は原点からの位置を f32 で
/// 求める。Chrome 159 の出力から逆に求めた形）。Chrome は `in` を置く層と、結果を置く層の 2 つの座標で位置を求めるので、f32 の丸めの
/// 粗い方（原点の大きい方）が効く：
///
/// - o（結果の側）：filter に 1 つ。[`settle`] が返した層の箱 `layer` の左上の 1 画素外（1 − 左上）
/// - n（`in` の側）：`in` の層の箱と、出る箱を ⌈|E|/2⌉ だけ広げた箱の交わりの、左上の 1 画素外。画像の区画をそのまま読むなら、`in`
///   の層の箱の左上。`in` が中身をずらしただけの値なら、層はずらす前の中身のまま：`layer` と、`in` に要る箱をずらす前へ戻した箱の
///   交わりの左上（要る箱が `layer` の全体なら、その 1 画素外）から、ずらした分を引く
///
/// 原点は [`BOX`]（2²²）で頭打ち（位置と原点の和を 2²³ 未満にして、f32 の丸めが [`reach`] の外へ出ないようにする。変わりうるのは、
/// 層の左上が箱の座標の下の端にある形の丸めの向きだけ）。
pub(super) fn origin(prims: &[PlanPrim], p: &PlanPrim, (first, i): (Option<u32>, usize), layer: PixelBox) -> [f64; 4] {
    let v = super::value_in(prims, first, i);
    let far = half_out(p.frac);
    // 中身をずらしただけの `in`：中身を置く層のうち `in` に要る箱。層の全体なら、層の外側の 1 画素が付く
    let lazy = matches!(v.0, super::V_SOURCE | super::V_ALPHA);
    let part = moved(meet(expand(p.tile, far[0], far[1]), v.4), [v.3[0].saturating_neg(), v.3[1].saturating_neg()]);
    let rim = i64::from(contains(&part, &layer));
    let near = |a: i64, out: i64, far: i64, (at, part, shift): (i64, i64, i64)| {
        if lazy {
            rim.saturating_sub(at.max(part)).saturating_sub(shift)
        } else if p.flat & F_RAW != 0 {
            a.saturating_neg()
        } else {
            1i64.saturating_sub(a.max(out.saturating_sub(far)))
        }
    };
    let cap = |v: i64| v.min(BOX as i64) as f64;
    [
        cap(near(p.mid.x0, p.tile.x0, far[0], (layer.x0, part.x0, v.3[0]))),
        cap(near(p.mid.y0, p.tile.y0, far[1], (layer.y0, part.y0, v.3[1]))),
        cap(1i64.saturating_sub(layer.x0)),
        cap(1i64.saturating_sub(layer.y0)),
    ]
}

/// ずらしの大きさ E の半分を外へ丸めた画素の数（軸ごと）。
fn half_out(e: [f64; 2]) -> [i64; 2] {
    e.map(|v| (v.abs() / 2.0).ceil() as i64)
}

/// 画素ごとに地図を読む手間（1 読み `map`）と、`in` を読んで置く手間（1 読み `first`）。[`work`] と [`paint`] が同じ式を呼ぶ。
fn pixel_work(map: u64, first: u64) -> (u64, u64) {
    (map.saturating_add(cost::DISP_PIXEL), first.saturating_add(cost::FILTER_PUT))
}

/// 描く手間の上限（入りの値 `vs`：`in` と `in2`。区域 `z`）：行ごとに 2 つの読み手を作り、画素ごとに地図と `in` を 1 つずつ読む。
pub(super) fn work(prims: &[PlanPrim], p: &PlanPrim, vs: (Val, Val), z: PixelBox) -> u64 {
    let (a, b) = pixel_work(read_cost(prims, vs.1, p.linear), read_cost(prims, vs.0, p.linear));
    let row = reader_cost(prims, vs.0).saturating_add(reader_cost(prims, vs.1)).saturating_add(cost::OP_STEP * 2);
    z.height().saturating_mul(row).saturating_add(z.area().saturating_mul(a.saturating_add(b)))
}

/// 区域 `z` を求めて区画に置く：行ごとに、地図 `second` から読む画素の位置を行の置き場 `rows` に求めてから、`in`（`first`）の
/// その画素を自分の空間の 8 ビットで読む（読み手の段の並び `lv` は 1 つ）。
#[allow(clippy::too_many_arguments, reason = "描く段の置き場をまとめて渡す")]
pub(super) fn paint(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    (first, second): (Val, Val),
    z: PixelBox,
    (slots, sb): (&mut [u8], usize),
    rows: &mut [u64],
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let (view, out) = split_slots(slots, p.slot, sb);
    let e = p.frac.map(|v| v as f32);
    let k0 = p.place.map(|v| v as i64);
    let stride = (z.width() as usize).saturating_mul(4);
    for y in z.y0..z.y1 {
        budget.spend(reader_walk(env.prims, second).saturating_add(cost::OP_STEP))?;
        let rd = Reader { map: true, ..Reader::new(env, second, p.linear, &view, lv)? };
        let mut pay = Payer::new(budget, z.width(), pixel_work(rd.cost(), 0).0);
        for (k, x) in (z.x0..z.x1).enumerate() {
            pay.step()?;
            let at = k.saturating_mul(2);
            let Some(at) = rows.get_mut(at..at.saturating_add(2)) else { continue };
            let c = if p.flat != 0 { rd.pf_at(x, y, true) } else { rd.q8(x, y).map(|v| f32::from(v) * INV255) };
            let to = [
                source(x, channel(c, p.edge), e[0], (k0[0], k0[2])),
                source(y, channel(c, p.keep), e[1], (k0[1], k0[3])),
            ];
            for (o, v) in at.iter_mut().zip(to) {
                *o = v as u64;
            }
        }
        budget.spend(reader_walk(env.prims, first).saturating_add(cost::OP_STEP))?;
        let rd = Reader::new(env, first, p.linear, &view, lv)?;
        let mut pay = Payer::new(budget, z.width(), pixel_work(0, rd.cost()).1);
        for (k, x) in (z.x0..z.x1).enumerate() {
            pay.step()?;
            let q = |n: usize| rows.get(k.saturating_mul(2).saturating_add(n)).copied().unwrap_or(0) as i64;
            put(out, &z, stride, x, y, rd.q8(q(0), q(1)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
