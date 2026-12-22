//! feTurbulence（M4 の単位 E2e）。
//!
//! **足場**（M4 の並べて進める土台）：口と、範囲・区域・手間・表のつながりだけを通した仮の描き方。`tree::filter::drawn` が偽の
//! 間は、この種類のある文書を木を作る段が断るので、描いた絵は外に出ない。単位 E2e が Chrome の出力に合わせて置き換える。
//!
//! 口（呼ぶのは `filter::mod`）：
//!
//! - [`shape`]：幾何（木の数・単位・変形）から形を決める（入りを持たないので後ろ向きはない）
//! - [`spreads`]：前向き（部分領域の全体）
//! - [`table_len`]・[`table_work`]・[`build`]：計画の f32 の表（格子と勾配・画素 → 雑音の点の写しなど。座標系と単位は [`PrimCx`]）
//! - [`work`]・[`paint`]：手間の式と描く段。払いは式の内。点は画素の位置だけで決める（範囲の描画の一致）

use super::{PlanPrim, PrimCx, put, split_slots, table_of};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;
use crate::raster::{Payer, PixelBox};
use crate::tree::Tree;
use crate::tree::filter::Prim;

/// 計画の表の長さ（仮：画素 → 雑音の点の写しの 4 つ）。
const TABLE: usize = 4;

/// 形を決める（`cx` は座標系と単位、`nums` は木の数）。
pub(super) fn shape(_p: &Prim, _nums: &[f64], _cx: &PrimCx, q: &mut PlanPrim) {
    q.kind = super::K_TURB;
}

/// 値を持ちうる出力の箱。
pub(super) fn spreads(p: &PlanPrim) -> PixelBox {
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
    let t = [1.0 / cx.m.a, 1.0 / cx.m.d, cx.m.e, cx.m.f].map(|v| v as f32);
    if !t.iter().all(|v| v.is_finite()) {
        return Ok(false);
    }
    for v in t {
        out.push(v)?;
    }
    Ok(true)
}

/// 出る画素 1 つの手間。[`work`] と [`paint`] が同じ式を呼ぶ。
const PIXEL: u64 = cost::TURB_PIXEL + cost::FILTER_PUT;

/// 描く手間の上限（区域 `z`）。
pub(super) fn work(_p: &PlanPrim, z: PixelBox) -> u64 {
    z.height().saturating_mul(cost::OP_STEP).saturating_add(z.area().saturating_mul(PIXEL))
}

/// 区域 `z` を求めて区画に置く（表は `tables`）。仮：画素の位置だけで決まる不透明な市松。
pub(super) fn paint(
    p: &PlanPrim,
    z: PixelBox,
    (slots, sb): (&mut [u8], usize),
    tables: &[f32],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let (_, out) = split_slots(slots, p.slot, sb);
    let table = table_of(tables, p);
    let stride = (z.width() as usize).saturating_mul(4);
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), PIXEL);
        for x in z.x0..z.x1 {
            pay.step()?;
            let c = if (x ^ y) & 1 == 0 { 64 } else { 192 };
            put(out, &z, stride, x, y, if table.is_some() { [c, c, c, 255] } else { [0; 4] });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
