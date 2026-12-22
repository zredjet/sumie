//! feDisplacementMap（M4 の単位 E2c）。
//!
//! **足場**（M4 の並べて進める土台）：口と、範囲・区域・手間のつながりだけを通した仮の描き方。`tree::filter::drawn` が偽の
//! 間は、この種類のある文書を木を作る段が断るので、描いた絵は外に出ない。単位 E2c が Chrome の出力に合わせて置き換える。
//!
//! 口（呼ぶのは `filter::mod`）：
//!
//! - [`shape`]：幾何（木の数・単位・変形）から形を決める。[`PlanPrim::frac`] はずらしの大きさ（プリミティブの座標系の画素。符号
//!   つき）、[`PlanPrim::d`] は読む箱の片側の届き。1 つ目の入りをそのまま返す形なら、種類を `K_SHIFT` にし、`inputs` の数を 1 に
//!   する（`shift`・`frac` は 0 のまま）。2 つのままでは描かない
//! - [`PlanPrim::flat`] は地図（`in2`）を丸めずに読むか（0 でなくても `in` の中の区画は持つ）
//! - [`reads`]：後ろ向き（入りごと：0 は `in`、1 は地図の `in2`）。描く段（[`Back::Zone`]）は計画（[`Back::Sub`]）の内でなければ
//!   ならない
//! - [`spreads`]：前向き（値を持ちうる出力の箱）
//! - [`table_len`]・[`table_work`]・[`build`]：計画の f32 の表（今は持たない）
//! - [`work`]・[`paint`]：手間の式と描く段。払いは式の内

use super::{
    Back, Env, Level, NO_SLOT, PlanPrim, PrimCx, Reader, Val, cap_shift, expand, fill_mid, layer_at, mid_work, norm,
    put, read_cost, reader_cost, reader_walk, split_slots,
};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;
use crate::raster::{Payer, PixelBox};
use crate::tree::Tree;
use crate::tree::filter::{Prim, slot};

/// 形を決める（`cx` は座標系と単位、`nums` は木の数）。仮：scale × 単位 × 倍率を軸ごとのずらしの大きさにする。
pub(super) fn shape(p: &Prim, nums: &[f64], cx: &PrimCx, q: &mut PlanPrim) {
    // 壊れた数は既定の値（0）のまま
    let _ = p.bad;
    let scale = nums.get(slot::DISP_SCALE).copied().unwrap_or(0.0);
    q.kind = super::K_DISP;
    q.frac = [cap_shift(scale * cx.unit[2] * cx.ms[0]), cap_shift(scale * cx.unit[3] * cx.ms[1])];
    // 地図の値は 0〜1 なのでずらしは大きさの半分まで。丸めの 1 画素を足す（頭打ちは [`super::SHIFT_CAP`] の半分 ＋ 1）
    q.d = q.frac.map(|v| ((v.abs() / 2.0).ceil() + 1.0) as u32);
}

/// 出力の箱 `b` のために読む入り `k`（0：`in`、1：`in2`）の箱。
pub(super) fn reads(p: &PlanPrim, b: PixelBox, k: usize, _mode: Back) -> PixelBox {
    if k == 0 { expand(b, i64::from(p.d[0]), i64::from(p.d[1])) } else { norm(b) }
}

/// `in` の箱 `a`・`in2` の箱 `_map` から、値を持ちうる出力の箱（部分領域で切る前）。
pub(super) fn spreads(p: &PlanPrim, a: PixelBox, _map: PixelBox) -> PixelBox {
    expand(a, i64::from(p.d[0]), i64::from(p.d[1]))
}

/// 計画の f32 の表の長さの上限（今は持たない）。
pub(super) fn table_len(_p: &PlanPrim) -> u64 {
    0
}

/// [`build`] の手間の上限。
pub(super) fn table_work(_p: &PlanPrim) -> u64 {
    0
}

/// 計画の f32 の表を `out` に足す（作れなければ何も足さずに `false`）。
pub(super) fn build(
    _tree: &Tree,
    _p: &PlanPrim,
    _cx: &PrimCx,
    _out: &mut MVec<'_, f32>,
    _budget: &Budget<'_>,
) -> Result<bool, Error> {
    Ok(false)
}

/// 出る画素 1 つの手間（地図を読む手間 `map`）。[`work`] と [`paint`] が同じ式を呼ぶ。
fn pixel_work(map: u64) -> u64 {
    map.saturating_add(cost::DISP_PIXEL).saturating_add(cost::FILTER_COPY).saturating_add(cost::FILTER_PUT)
}

/// 描く手間の上限（入りの値 `vs`：`in` と `in2`。区域 `z`・中の区域 `m`）。
pub(super) fn work(prims: &[PlanPrim], p: &PlanPrim, vs: (Val, Val), (z, m): (PixelBox, PixelBox)) -> u64 {
    mid_work(prims, vs.0, p.linear, m)
        .saturating_add(reader_cost(prims, vs.1))
        .saturating_add(z.height().saturating_mul(cost::OP_STEP))
        .saturating_add(z.area().saturating_mul(pixel_work(read_cost(prims, vs.1, p.linear))))
}

/// 区域 `z` を求めて区画に置く（`in` は中の区画 `m` に写してから読む。行の置き場 `_rows` は今は使わない：使うなら要る長さを
/// `layout` の腕で数える）。仮：地図の R・G で読む位置を最も近い画素へずらす。
#[allow(clippy::too_many_arguments, reason = "描く段の置き場をまとめて渡す")]
pub(super) fn paint(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    (first, second): (Val, Val),
    (z, m): (PixelBox, PixelBox),
    (slots, sb): (&mut [u8], usize),
    _rows: &mut [u64],
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let m = fill_mid(env, p, first, m, (&mut *slots, sb), lv, budget)?;
    let (view, out) = split_slots(slots, p.slot, sb);
    let mid = if p.mid_slot == NO_SLOT { &[][..] } else { view.slot(p.mid_slot) };
    budget.spend(reader_walk(env.prims, second))?;
    let rd = Reader::new(env, second, p.linear, &view, lv)?;
    let per = pixel_work(rd.cost());
    let stride = (z.width() as usize).saturating_mul(4);
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), per);
        for x in z.x0..z.x1 {
            pay.step()?;
            let c = rd.q8(x, y);
            let off = |v: u8, s: f64| ((f64::from(v) / 255.0 - 0.5) * s + 0.5).floor() as i64;
            let (dx, dy) = (off(c[0], p.frac[0]), off(c[1], p.frac[1]));
            put(out, &z, stride, x, y, layer_at(mid, &m, x.saturating_add(dx), y.saturating_add(dy)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
