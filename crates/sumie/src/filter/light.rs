//! 照明（feDiffuseLighting・feSpecularLighting と光源。M4 の単位 E2d）。
//!
//! **足場**（M4 の並べて進める土台）：口と、範囲・区域・手間・表のつながりだけを通した仮の描き方。`tree::filter::drawn` が偽の
//! 間は、この種類のある文書を木を作る段が断るので、描いた絵は外に出ない。単位 E2d が Chrome の出力に合わせて置き換える。
//!
//! 口（呼ぶのは `filter::mod`）：
//!
//! - [`shape`]：幾何（木の数・単位・変形）から形を決める
//! - [`reads`]：後ろ向き（法線は隣の画素を読む）。描く段（[`Back::Zone`]）は計画（[`Back::Sub`]）の内でなければならない
//! - [`spreads`]：前向き（値を持ちうる出力の箱）
//! - [`frame`]：法線の枠（計画の `zones` が決める）
//! - [`table_len`]・[`table_work`]・[`build`]：計画の f32 の表（光源の位置・色など。画素で変わらない値を計画の段で 1 度だけ求める。
//!   座標系と単位は [`PrimCx`]）
//! - [`work`]・[`paint`]：手間の式と描く段。払いは式の内

use super::{
    Back, Env, Level, NO_SLOT, PlanPrim, PrimCx, Val, expand, fill_mid, layer_at, mid_work, put, split_slots, table_of,
};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;
use crate::raster::{Payer, PixelBox};
use crate::tree::Tree;
use crate::tree::filter::Prim;

/// 計画の表の長さ（仮：[`PrimCx::ms`]・[`PrimCx::unit`]）。
const TABLE: usize = 6;

/// 形を決める（`cx` は座標系と単位、`nums` は木の数）。
pub(super) fn shape(_p: &Prim, _nums: &[f64], _cx: &PrimCx, q: &mut PlanPrim) {
    q.kind = super::K_LIGHT;
}

/// 出力の箱 `b` のために読む入りの箱（1 画素の隣）。
pub(super) fn reads(_p: &PlanPrim, b: PixelBox, _mode: Back) -> PixelBox {
    expand(b, 1, 1)
}

/// 入りの箱 `_a` から、値を持ちうる出力の箱（部分領域で切る前）：入りの外の平らな面も光るので部分領域の全体。
pub(super) fn spreads(p: &PlanPrim, _a: PixelBox) -> PixelBox {
    p.sub
}

/// 法線の枠（[`PlanPrim::tile`] に置く。外は枠の端の画素のくり返し）を、入り `_j`（読み手は `_i` 番）と、出る箱（区域 `_z`・
/// 要る範囲 `_need`：計画の段の値で、描く範囲に依らない）から決める（計画の `zones` が 1 度だけ呼ぶ）。仮：自分の部分領域。
/// [`reads`] は、計画（[`Back::Sub`]。枠を決める前）では [`PlanPrim::sub`]、描く段では枠を使える（枠 ⊆ `sub`）。
pub(super) fn frame(
    _prims: &[PlanPrim],
    p: &PlanPrim,
    (_j, _i): (Option<u32>, usize),
    (_z, _need): (PixelBox, PixelBox),
) -> PixelBox {
    p.sub
}

/// 計画の f32 の表の長さの上限。
pub(super) fn table_len(_p: &PlanPrim) -> u64 {
    TABLE as u64
}

/// [`build`] の手間の上限。
pub(super) fn table_work(_p: &PlanPrim) -> u64 {
    cost::OP_STEP.saturating_add((TABLE as u64).saturating_mul(super::push_cost(4)))
}

/// 計画の f32 の表を `out` に足す（作れなければ何も足さずに `false`）。
pub(super) fn build(
    _tree: &Tree,
    _p: &PlanPrim,
    cx: &PrimCx,
    out: &mut MVec<'_, f32>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    budget.spend(cost::OP_STEP)?;
    let all = || cx.ms.iter().chain(cx.unit.iter()).map(|&v| v as f32);
    if !all().all(f32::is_finite) {
        return Ok(false);
    }
    for v in all() {
        out.push(v)?;
    }
    Ok(true)
}

/// 出る画素 1 つの手間。[`work`] と [`paint`] が同じ式を呼ぶ。
const PIXEL: u64 = cost::LIGHT_PIXEL + cost::FILTER_PUT;

/// 描く手間の上限（入りの値 `v`。区域 `z`・中の区域 `m`）。
pub(super) fn work(prims: &[PlanPrim], p: &PlanPrim, v: Val, (z, m): (PixelBox, PixelBox)) -> u64 {
    mid_work(prims, v, p.linear, m)
        .saturating_add(z.height().saturating_mul(cost::OP_STEP))
        .saturating_add(z.area().saturating_mul(PIXEL))
}

/// 区域 `z` を求めて区画に置く（入りは中の区画 `m` に写してから読む。表は `tables`）。仮：左右の α の差の大きさの不透明な灰色。
#[allow(clippy::too_many_arguments, reason = "描く段の置き場をまとめて渡す")]
pub(super) fn paint(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    first: Val,
    (z, m): (PixelBox, PixelBox),
    (slots, sb): (&mut [u8], usize),
    tables: &[f32],
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let m = fill_mid(env, p, first, m, (&mut *slots, sb), lv, budget)?;
    let (view, out) = split_slots(slots, p.slot, sb);
    let mid = if p.mid_slot == NO_SLOT { &[][..] } else { view.slot(p.mid_slot) };
    let table = table_of(tables, p);
    let stride = (z.width() as usize).saturating_mul(4);
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), PIXEL);
        for x in z.x0..z.x1 {
            pay.step()?;
            let v = if table.is_some() {
                let a = |x: i64| layer_at(mid, &m, x, y)[3];
                let d = a(x.saturating_add(1)).abs_diff(a(x.saturating_sub(1)));
                [d, d, d, 255]
            } else {
                [0; 4]
            };
            put(out, &z, stride, x, y, v);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
