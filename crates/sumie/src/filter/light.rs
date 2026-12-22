//! 照明（feDiffuseLighting・feSpecularLighting と光源。M4 の単位 E2d。ADR-215）。
//!
//! 入りの α を高さとする面（高さ z = surfaceScale × α）の画素ごとの法線を、隣の 8 画素の α の差から求め、光源への向きとの内積で
//! 照らす（Filter Effects 1 §9.12・§9.22。式の端の形は Chrome 159 の出力に合わせた）。
//!
//! - **法線**：どの画素にも内側の Sobel の式（係数 1/4）を当てる。隣が枠（[`frame`]：自分の部分領域 ∩ filter の領域を外へ丸めた箱を、
//!   要る範囲が入りの箱の内に収まる側だけ入りの箱の辺まで縮めたもの）の外なら端の画素をくり返す。枠の内で入りの部分領域の外は
//!   透明（高さ 0）。仕様の端の式（片側の差と別の係数）は使わない
//! - **光源への向き**：画素の中心 (x + 0.5, y + 0.5, z) から。遠い光はどの画素も同じ
//! - **拡散**：定数 × N·L × 光の色（不透明）。**鏡面**：H = L + (0, 0, 1) を正規化して 定数 × (N·H)^指数 × 光の色、α は 3 成分の最大
//!   （乗算済み）
//! - **スポット**：向き −L·S の冪を光の色に掛け、円錐の縁を [`CONE_EDGE`] の幅でぼかす
//! - **座標系**：x・y は描く変形で写し、z・pointsAtZ・surfaceScale は横と縦の倍率の平均（符号つき）を掛ける
//!
//! 画素で変わらない値は計画の段で f32 の表（[`table`]）に 1 度だけ求める。画素の計算は f64 の四則・`sqrt`・`crate::math` の `pow` と、
//! Chrome に合わせた f32 の積（高さ surfaceScale × α、最後の値 × 色 × 255）だけ。表の値にも画素の値にも NaN・∞ を作らない（長さの
//! 2 乗が 0 か f32 の最大を超える向きは 0 にし：[`unit`]、表へ入れる値と最後の値は f32 の端に切る：[`cap`]）。

use super::{
    Back, Env, GEOM, IN_SOURCE_ALPHA, IN_SOURCE_GRAPHIC, K_BLUR, K_COLOR, K_LIGHT, K_MERGE, K_MIX, K_MORPH, K_SHADOW,
    K_SHIFT, K_TILE, Level, MIX_ARITHMETIC, MIX_ATOP, MIX_IN, MIX_OUT, MORPH_DILATE, NO_SLOT, PlanPrim, PrimCx, Reader,
    Val, backward, blur_bound, contains, expand, fill_mid, inputs_of, meet, mid_work, norm, put, read_cost,
    reader_walk, shift_bound, split_slots, table_of,
};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Transform;
use crate::mem::MVec;
use crate::raster::{Payer, PixelBox};
use crate::tree::Tree;
use crate::tree::filter::{LIGHT_NONE, LIGHT_POINT, LIGHT_SPOT, P_SPECULAR, Prim, slot};

/// 計画の表の長さ：surfaceScale（画素）・定数・鏡面の指数・光の色 3・光源の位置（画素。遠い光は向き）3・スポットの向き 3・
/// 円錐の角の余弦・スポットの指数。
const TABLE: usize = 14;

/// スポットの円錐の縁をぼかす幅（余弦の差。版に入る定数。Chrome 159 の出力の傾きから）。
const CONE_EDGE: f64 = 0.016;

/// 鏡面とスポットの指数の範囲（版に入る定数。ADR-198 (5)）。
const EXP_MIN: f64 = 1.0;
const EXP_MAX: f64 = 128.0;

/// 形を決める（光源がなければ描かない：透明）。
pub(super) fn shape(p: &Prim, _nums: &[f64], _cx: &PrimCx, q: &mut PlanPrim) {
    let light = p.modes.first().copied().unwrap_or(LIGHT_NONE);
    if light == LIGHT_NONE {
        return;
    }
    q.kind = K_LIGHT;
    q.edge = light;
    q.keep = u8::from(p.kind == P_SPECULAR);
}

/// 出力の箱 `b` のために読む入りの箱（1 画素の隣。枠の外は読まない）。計画の後ろ向きは枠を決める前なので自分の部分領域で切り、
/// 描く段は枠（⊆ 部分領域。区域は枠の内）で切る。
pub(super) fn reads(p: &PlanPrim, b: PixelBox, mode: Back) -> PixelBox {
    meet(expand(b, 1, 1), if matches!(mode, Back::Zone) { p.tile } else { p.sub })
}

/// 入りの箱 `_a` から、値を持ちうる出力の箱（部分領域で切る前）：入りの外の平らな面も光るので部分領域の全体。
pub(super) fn spreads(p: &PlanPrim, _a: PixelBox) -> PixelBox {
    p.sub
}

/// 法線の枠（[`PlanPrim::tile`] に置く。外は枠の端の画素のくり返し）：自分の部分領域。ただし出る箱 `z`（計画の区域）の辺が入り `j`
/// （読み手は `i` 番）の値の切る矩形の内か同じ所にある辺は、その矩形の辺までにする（辺ごとに決める）：Chrome は、入りの絵が要る
/// 範囲を覆う側ではその縁を絵の端として読み、覆わない側だけ外を透明として読む。計画の値だけで決まるので、描く範囲に依らない。
pub(super) fn frame(
    prims: &[PlanPrim],
    p: &PlanPrim,
    (j, i): (Option<u32>, usize),
    (z, _need): (PixelBox, PixelBox),
) -> PixelBox {
    // 中身の箱から決めた側（[`content_frames`]。ほかの側は決まった箱の辺）
    let own = if p.tile.is_empty() { p.sub } else { meet(p.sub, p.tile) };
    let c = norm(super::value_in(prims, j, i).4);
    if z.is_empty() || c.is_empty() {
        return own;
    }
    let lo = |s: i64, z: i64, c: i64| if z >= c { s.max(c) } else { s };
    let hi = |s: i64, z: i64, c: i64| if z <= c { s.min(c) } else { s };
    norm(PixelBox {
        x0: lo(own.x0, z.x0, c.x0),
        y0: lo(own.y0, z.y0, c.y0),
        x1: hi(own.x1, z.x1, c.x1),
        y1: hi(own.y1, z.y1, c.y1),
    })
}

/// 中身（SourceGraphic・SourceAlpha）を照らす照明の法線の枠のうち、中身の箱の縁で決まる側を [`PlanPrim::tile`] に置く
/// （[`frame`] が読む。決まらない側は決まった箱の辺。どの側も決まらなければ空のまま）。
///
/// Chrome は中身の絵を「中身の箱 C ∪ 最後の出力の箱」の大きさで持つ。最後の出力の箱が C の内に収まる側では絵が C の縁で終わり、
/// 照明の要る範囲（後ろの段の要る範囲を、段ごとに値の箱で狭めながら戻したもの）もその側で入りの箱の内なら、入りの箱の縁の画素を
/// くり返して読む（ほかの側は縁の外の透明を読む）。C は木の段が集めた見える矩形（[`crate::tree::FilterUse::vis`]。feImage の
/// 参照先と同じ数え方：ADR-209 (2)(b)）を外へ丸めた箱。値の箱（[`bounds`]）は広い側へ見積もる：広ければ「収まらない」になり、
/// 中身の箱を見ないときと同じに描く。照明のあとに feTile があれば決めない（Chrome のタイルは入りの全体を読む）。
///
/// `needs` は長さ `prims` の空の箱で受け取り、空に戻して返す（置き場を借りるだけ）。計画の値（`bound`：Chrome の境の要る範囲）だけで
/// 決まるので、描く範囲に依らない。
pub(crate) fn content_frames(
    (tree, fuse, m): (&Tree, u32, &Transform),
    prims: &mut [PlanPrim],
    inputs: &[u32],
    bound: PixelBox,
    needs: &mut [PixelBox],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Some(c) = content_box(tree, fuse, m) else { return Ok(()) };
    // 前向き：値の箱（`needs` を借りる）。後ろ向きが段ごとに値の箱で狭めるよう、部分領域の欄に値の箱を置き、部分領域は区域の欄
    // （[`super::zones`] がこのあと決める）に取っておく。照明は入りの箱を `tile` に置いておく
    let (mut lit, mut tiled) = (false, false);
    for i in 0..prims.len() {
        let Some(p) = prims.get(i).copied() else { continue };
        let ins = inputs_of(&p, inputs);
        budget.spend(cost::FILTER_ZONE.saturating_mul((ins.len() as u64).saturating_add(1)))?;
        let of = |k: usize| match ins.get(k) {
            Some(&(IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA)) => c,
            Some(&j) if (j as usize) < i => needs.get(j as usize).copied().unwrap_or(PixelBox::EMPTY),
            _ => PixelBox::EMPTY,
        };
        let b = meet(bounds(&p, ins.len(), of), p.sub);
        let first = of(0);
        if let Some(x) = needs.get_mut(i) {
            *x = b;
        }
        tiled |= lit && p.kind == K_TILE;
        lit |= p.kind == K_LIGHT;
        if let Some(q) = prims.get_mut(i) {
            q.zone = p.sub;
            q.sub = b;
            if p.kind == K_LIGHT {
                q.tile = first;
            }
        }
    }
    let last = needs.last().copied().unwrap_or(PixelBox::EMPTY);
    // 最後の出力の箱が中身の箱の内に収まる側
    let live = [last.x0 >= c.x0, last.y0 >= c.y0, last.x1 <= c.x1, last.y1 <= c.y1].map(|v| v && !tiled);
    for x in needs.iter_mut() {
        budget.spend(cost::FILTER_ZONE)?;
        *x = PixelBox::EMPTY;
    }
    backward(prims, inputs, meet(bound, last), Back::Bound, &mut *needs, budget)?;
    for (p, x) in prims.iter_mut().zip(needs.iter_mut()) {
        budget.spend(cost::FILTER_ZONE)?;
        p.sub = p.zone;
        p.zone = PixelBox::EMPTY;
        if p.kind == K_LIGHT {
            let (b, d) = (p.tile, *x);
            let on = |k: usize, inside: bool| inside && live.get(k).copied().unwrap_or(false);
            let any = !b.is_empty() && !d.is_empty();
            p.tile = PixelBox {
                x0: if any && on(0, d.x0 >= b.x0) { b.x0 } else { GEOM.x0 },
                y0: if any && on(1, d.y0 >= b.y0) { b.y0 } else { GEOM.y0 },
                x1: if any && on(2, d.x1 <= b.x1) { b.x1 } else { GEOM.x1 },
                y1: if any && on(3, d.y1 <= b.y1) { b.y1 } else { GEOM.y1 },
            };
        }
        *x = PixelBox::EMPTY;
    }
    Ok(())
}

/// プリミティブ `p`（入りは `n` 個。`of` は k 番目の入りの値の箱）の値の箱（部分領域で切る前）：Chrome が段ごとに求める、透明で
/// ない画素のありうる箱。中身の箱の縁を決めるためだけに使う（区域は [`super::zones`]）。照らしていない種類は部分領域の全体。
fn bounds(p: &PlanPrim, n: usize, of: impl Fn(usize) -> PixelBox) -> PixelBox {
    let back = [-p.frac[0], -p.frac[1]];
    match p.kind {
        K_SHIFT | K_SHADOW => shift_bound(of(0), back),
        K_COLOR if p.clear != 0 => of(0),
        K_MERGE => (0..n).fold(PixelBox::EMPTY, |u, k| u.union(&of(k))),
        K_MIX => {
            let (a, b) = (of(0), of(1));
            match p.aux {
                MIX_IN => meet(a, b),
                MIX_OUT => a,
                MIX_ATOP => b,
                MIX_ARITHMETIC => {
                    let [k1, k2, k3, k4] = p.color;
                    if k4 != 0.0 {
                        return p.sub;
                    }
                    let pick = |on: bool, b: PixelBox| if on { b } else { PixelBox::EMPTY };
                    pick(k1 != 0.0, meet(a, b)).union(&pick(k2 != 0.0, a)).union(&pick(k3 != 0.0, b))
                }
                // over・xor・lighter と feBlend
                _ => a.union(&b),
            }
        }
        K_BLUR => expand(of(0), blur_bound(p, 0), blur_bound(p, 1)),
        K_MORPH if p.aux == MORPH_DILATE => expand(of(0), i64::from(p.d[0]), i64::from(p.d[1])),
        K_MORPH => of(0),
        _ => p.sub,
    }
}

/// 使い `fuse` の中身の箱（画素）。木の段が箱を持たせていないか（中身を直に読む照明がない・箱を決められない）、空なら None。
fn content_box(tree: &Tree, fuse: u32, m: &Transform) -> Option<PixelBox> {
    let u = tree.fuses.as_slice().get(fuse as usize)?;
    let b = tree.effects.as_slice().get(u.vis as usize)?.bbox;
    if b.is_empty() {
        return None;
    }
    let c = super::to_px([b.x0, b.y0, b.x1, b.y1], m);
    (!c.is_empty()).then_some(c)
}

/// [`content_frames`] が使い `fuse` の層（プリミティブ `n` 個・入力 `ni` 個）に払う手間の上限（箱のない使いは 0）。
pub(crate) fn content_work(tree: &Tree, fuse: u32, n: u64, ni: u64) -> u64 {
    let has = tree.fuses.as_slice().get(fuse as usize).is_some_and(|u| u.vis != crate::xml::NONE);
    if !has {
        return 0;
    }
    cost::FILTER_ZONE.saturating_mul(n.saturating_mul(4).saturating_add(ni.saturating_mul(2)))
}

/// 照明 `p`（区域 `z`。枠は決まっている）が入りの値 `v`（[`PlanPrim::vfrac`] が `fr`）の決まった色の α を 1 つの値で読むか：
/// 区域の画素とその隣（枠の内）がどれも決まった色の箱に収まるとき（法線はどこも真上）。α は sRGB の照明なら丸めず、linearRGB の
/// 照明は 8 ビット（ちょうど半分は偶数）に丸めて読む（[`paint`]）。
pub(super) fn flat(prims: &[PlanPrim], inputs: &[u32], p: &PlanPrim, (v, fr): (Val, u8), z: PixelBox) -> u8 {
    if z.is_empty() {
        return 0;
    }
    let near = meet(expand(z, 1, 1), p.tile);
    super::flat_box(prims, inputs, v, fr).map_or(0, |(b, _)| if contains(&b, &near) { super::FLAT_ALL } else { 0 })
}

/// 計画の f32 の表の長さの上限。
pub(super) fn table_len(_p: &PlanPrim) -> u64 {
    TABLE as u64
}

/// [`build`] の手間の上限。
pub(super) fn table_work(_p: &PlanPrim) -> u64 {
    cost::LIGHT_BUILD.saturating_add((TABLE as u64).saturating_mul(super::push_cost(4)))
}

/// 計画の f32 の表を `out` に足す（作れなければ何も足さずに `false`：透明に描く）。
pub(super) fn build(
    tree: &Tree,
    p: &PlanPrim,
    cx: &PrimCx,
    out: &mut MVec<'_, f32>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    budget.spend(cost::LIGHT_BUILD)?;
    let Some(t) = tree.prims.as_slice().get(p.aux as usize) else { return Ok(false) };
    let s = t.nums[0] as usize;
    let nums = tree.prim_nums.as_slice().get(s..s.saturating_add(t.nums[1] as usize)).unwrap_or(&[]);
    let color = [t.color[0], t.color[1], t.color[2]];
    let Some(v) = table(p, nums, color, cx) else { return Ok(false) };
    for x in v {
        out.push(x)?;
    }
    Ok(true)
}

/// f64 の値を f32 の範囲に切って丸める（あふれる大きさは f32 の最大：[`unit`] が向きを 0 にする大きさ）。
fn cap(v: f64) -> f32 {
    let m = f64::from(f32::MAX);
    crate::math::clamp(v, -m, m) as f32
}

/// 角 `deg`（度。f32 で読んだ値）のラジアン（Chrome と同じく f32 に丸める：大きな角で効く）。
fn radians(deg: f64) -> f64 {
    f64::from((deg * (core::f64::consts::PI / 180.0)) as f32)
}

/// 計画の表を求める（`nums` は木の数（どれも f32 で読んだ有限の値）、`color` は sRGB の 0〜255 の光の色）。スポットの pointsAt と
/// 位置の差（利用者の単位）が f32 をあふれるなら None（Chrome は透明）。
fn table(p: &PlanPrim, nums: &[f64], color: [f64; 3], cx: &PrimCx) -> Option<[f32; TABLE]> {
    let num = |i: usize| nums.get(i).copied().unwrap_or(0.0);
    let at = |i: usize| num(slot::LIGHT_FIRST.saturating_add(i));
    let (a, d) = (cx.m.a, cx.m.d);
    // 高さ（surfaceScale・z）の倍率：横と縦の平均。符号つき（|a| = |d| の片方の軸だけの反転は 0 で平らな面、両方の反転は裏返し）
    // （先に半分にする：有限の a・d からあふれない）
    let up = a / 2.0 + d / 2.0;
    let [bx, by, bw, bh] = cx.unit;
    // objectBoundingBox の z の単位は箱の対角線 / √2（surfaceScale は箱では変えない）
    let uz = ((bw * bw + bh * bh) / 2.0).sqrt();
    let ss = num(0) * up;
    // 色：自分の空間の 8 ビット（linearRGB は線形の 8 ビットに丸めてから使う）。高さがあふれる面は、拡散とスポットなら光らない
    // （Chrome と同じ。ほかの鏡面は下の `over`）
    let fits = |v: f64| v <= f64::from(f32::MAX) && v >= f64::from(f32::MIN);
    let lit = if fits(ss) { 1.0f32 } else { 0.0 };
    let tone = |c: f64| {
        let c = crate::math::clamp(c, 0.0, 255.0);
        let v = if p.linear != 0 { super::s2l(c / 255.0) * 255.0 } else { c };
        f32::from(super::round8(v, 255)) * super::INV255
    };
    let col = color.map(|c| tone(c) * lit);
    let clamp_exp = |e: f64| crate::math::clamp(e, EXP_MIN, EXP_MAX) as f32;
    // 光源の位置（利用者の単位と画素）。遠い光は向き
    let place = |k: usize| [bx + at(k) * bw, by + at(k.saturating_add(1)) * bh, at(k.saturating_add(2)) * uz];
    let map = |v: [f64; 3]| [a * v[0] + cx.m.e, d * v[1] + cx.m.f, up * v[2]];
    let l;
    let mut s = [0.0f64; 3];
    let (mut cone, mut fall) = (0.0f64, EXP_MIN as f32);
    if matches!(p.edge, LIGHT_POINT | LIGHT_SPOT) {
        let from = place(2);
        l = map(from);
        if p.edge == LIGHT_SPOT {
            let to = place(5);
            let m = f64::from(f32::MAX);
            for (t, f) in to.iter().zip(from) {
                let v = t - f;
                if v > m || v < -m {
                    return None;
                }
            }
            let q = map(to);
            s = unit([q[0] - l[0], q[1] - l[1], q[2] - l[2]]).unwrap_or([0.0; 3]);
            fall = clamp_exp(at(8));
            // 角が 0（書かない・壊れた値も）と 90 度からは、真横までの円錐（縁のぼかしは同じ）
            let deg = if at(9) < 0.0 { -at(9) } else { at(9) };
            cone = if deg == 0.0 || deg >= 90.0 { 0.0 } else { crate::math::cos(radians(deg)) };
        }
    } else {
        let (az, el) = (radians(at(0)), radians(at(1)));
        let c = crate::math::cos(el);
        let v = [crate::math::cos(az) * c * a, crate::math::sin(az) * c * d, crate::math::sin(el) * up];
        l = unit(v).unwrap_or([0.0; 3]);
    }
    // スポットでない鏡面で、高さか点光源の位置が f32 をあふれる：Chrome はどの画素も、光が面の真下から当たる画素（[`Lamp::pixel`]
    // の `blind`）と同じ色。平らな面を真上から f32 の最大の定数で照らす表にして、同じ色を出す（正でない定数の黒が先）
    let over = !(fits(ss) && l.iter().all(|&v| fits(v)));
    if over && p.keep != 0 && p.edge != LIGHT_SPOT && num(1) > 0.0 {
        let c = color.map(tone);
        let c = if c.iter().all(|&c| c > 0.0) { 1.0 } else { 0.0 };
        return Some([0.0, f32::MAX, 1.0, c, c, c, 0.0, 0.0, f32::MAX, 0.0, 0.0, 0.0, 0.0, EXP_MIN as f32]);
    }
    let (sx, sy, sz) = (s[0] as f32, s[1] as f32, s[2] as f32);
    Some([
        cap(ss),
        // 負の diffuseConstant は 0（鏡面の正でない定数は不透明な黒：[`Lamp::pixel`]）
        if p.keep == 0 && num(1) < 0.0 { 0.0 } else { cap(num(1)) },
        if p.keep != 0 { clamp_exp(num(2)) } else { 1.0 },
        col[0],
        col[1],
        col[2],
        cap(l[0]),
        cap(l[1]),
        cap(l[2]),
        sx,
        sy,
        sz,
        cone as f32,
        fall,
    ])
}

/// 長さ 1 の向き。長さの 2 乗が（f32 で）0 か、f32 の最大を超えるなら None。
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let q = dot(v, v);
    if !(q > UNIT_MIN && q <= f64::from(f32::MAX)) {
        return None;
    }
    let k = 1.0 / q.sqrt();
    Some(v.map(|c| c * k))
}

/// f32 で 0 に丸まる最大の値（最小の非正規数の半分）。
const UNIT_MIN: f64 = f32::from_bits(1) as f64 / 2.0;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// 計画の表を読んだ、画素で変わらない値。
struct Lamp {
    spec: bool,
    light: u8,
    /// surfaceScale（画素。f32：高さの積も f32 に丸める）
    ss: f32,
    k: f64,
    exp: f64,
    col: [f32; 3],
    l: [f64; 3],
    s: [f64; 3],
    cone: f64,
    fall: f64,
}

impl Lamp {
    fn new(p: &PlanPrim, t: &[f32]) -> Option<Lamp> {
        let &[ss, k, exp, r, g, b, lx, ly, lz, sx, sy, sz, cone, fall] = t else { return None };
        let v = f64::from;
        Some(Lamp {
            spec: p.keep != 0,
            light: p.edge,
            ss,
            k: v(k),
            exp: v(exp),
            col: [r, g, b],
            l: [v(lx), v(ly), v(lz)],
            s: [v(sx), v(sy), v(sz)],
            cone: v(cone),
            fall: v(fall),
        })
    }

    /// 画素 (x, y) の乗算済み 8 ビット。`g` は隣の α の Sobel の和（x・y。α 1 を 1 とする）、`a` はその画素の α（0〜1）。
    fn pixel(&self, x: i64, y: i64, g: [f64; 2], a: f32) -> [u8; 4] {
        // specularConstant が正でなければ、Chrome と同じく不透明な黒
        if self.spec && self.k <= 0.0 {
            return [0, 0, 0, 255];
        }
        let h = f64::from(self.ss) * -0.25;
        let n = unit([h * g[0], h * g[1], 1.0]).unwrap_or([0.0; 3]);
        // 点光源と面の点が重なる画素と、光が面の真下から当たる画素（H の長さ 0）の鏡面は、Chrome と同じく、光の色の 3 成分が
        // どれも 0 でなければ白、ほかは透明
        let blind = || if self.col.iter().all(|&c| c > 0.0) { [255; 4] } else { [0; 4] };
        let mut fall = 1.0;
        let l = if matches!(self.light, LIGHT_POINT | LIGHT_SPOT) {
            let v = [self.l[0] - (x as f64 + 0.5), self.l[1] - (y as f64 + 0.5), self.l[2] - f64::from(self.ss * a)];
            let l = unit(v).unwrap_or([0.0; 3]);
            if self.light == LIGHT_SPOT {
                let c = -dot(l, self.s);
                if c <= 0.0 {
                    fall = 0.0;
                } else {
                    let edge = crate::math::clamp((c - self.cone) / CONE_EDGE, 0.0, 1.0);
                    fall = if edge > 0.0 { crate::math::pow(c, self.fall) * edge } else { 0.0 };
                }
            } else if self.spec && dot(v, v) <= UNIT_MIN {
                return blind();
            }
            l
        } else {
            self.l
        };
        let v = if fall <= 0.0 {
            0.0
        } else if self.spec {
            let Some(hv) = unit([l[0], l[1], l[2] + 1.0]) else { return blind() };
            let nh = dot(n, hv);
            if nh > 0.0 { self.k * crate::math::pow(nh, self.exp) * fall } else { 0.0 }
        } else {
            self.k * dot(n, l) * fall
        };
        let v = cap(v);
        let c = self.col.map(|c| {
            let c = v * c;
            let c = if c > 1.0 {
                1.0
            } else if c > 0.0 {
                c
            } else {
                0.0
            };
            (c * 255.0).round_ties_even() as u8
        });
        [c[0], c[1], c[2], if self.spec { c[0].max(c[1]).max(c[2]) } else { 255 }]
    }
}

/// 中の区画（入りの α）を枠の内で読む口。枠の内の画素を照らすときは枠の外の隣を縁の画素で読み、枠の外の画素（後ろの段が隠す）を
/// 照らすときは、枠の外をどこも 0 で読む：写した箱（描く範囲に依る）に縁の画素が入っていなくても、値が範囲に依らない。
struct Heights<'a> {
    mid: &'a [u8],
    m: PixelBox,
    frame: PixelBox,
}

impl Heights<'_> {
    /// 行 `y` を照らすために読む 3 つの行の画素の並び（枠と写した箱の外なら空）。
    fn rows(&self, y: i64) -> [&[u8]; 3] {
        let on = y >= self.frame.y0 && y < self.frame.y1;
        [y.saturating_sub(1), y, y.saturating_add(1)]
            .map(|v| self.row(if on { hold(v, self.frame.y0, self.frame.y1) } else { v }))
    }

    /// 行 `y` の画素の並び（写した箱の外なら空）。
    fn row(&self, y: i64) -> &[u8] {
        if y < self.m.y0 || y >= self.m.y1 {
            return &[];
        }
        let w = usize::try_from(self.m.width()).unwrap_or(0).saturating_mul(4);
        let at = usize::try_from(y.saturating_sub(self.m.y0)).unwrap_or(0).saturating_mul(w);
        self.mid.get(at..at.saturating_add(w)).unwrap_or(&[])
    }

    /// 3 つの行の、列 `x`（列が枠の内の画素を照らすとき：`on` は枠の内へ寄せる。写した箱の外は 0）の α。
    fn column(&self, rows: &[&[u8]; 3], x: i64, on: bool) -> [i32; 3] {
        let x = if on { hold(x, self.frame.x0, self.frame.x1) } else { x };
        let at = usize::try_from(x.saturating_sub(self.m.x0))
            .ok()
            .filter(|_| x < self.m.x1)
            .map(|c| c.saturating_mul(4).saturating_add(3));
        rows.map(|r| at.and_then(|i| r.get(i)).map_or(0, |&a| i32::from(a)))
    }
}

/// 位置 `v` を `lo` 以上 `hi` 未満へ寄せる。
fn hold(v: i64, lo: i64, hi: i64) -> i64 {
    v.min(hi.saturating_sub(1)).max(lo)
}

/// 左・中・右の列の α（各 3 行。0〜255）の Sobel の和（x・y。α 1 を 1 とする）。
fn slope(l: [i32; 3], c: [i32; 3], r: [i32; 3]) -> [f64; 2] {
    let v = |a: i32| f64::from(a);
    let gx = (v(r[0]) + 2.0 * v(r[1]) + v(r[2])) - (v(l[0]) + 2.0 * v(l[1]) + v(l[2]));
    let gy = (v(l[2]) + 2.0 * v(c[2]) + v(r[2])) - (v(l[0]) + 2.0 * v(c[0]) + v(r[0]));
    [gx / 255.0, gy / 255.0]
}

/// 出る画素 1 つの手間（鏡面とスポットは冪を 1 つずつ足す）。[`work`] と [`paint`] が同じ式を呼ぶ。
fn pixel_work(p: &PlanPrim) -> u64 {
    let pows = u64::from(p.keep != 0).saturating_add(u64::from(p.edge == LIGHT_SPOT));
    cost::LIGHT_PIXEL.saturating_add(pows.saturating_mul(cost::POW)).saturating_add(cost::FILTER_PUT)
}

/// 描く手間の上限（入りの値 `v`。区域 `z`・中の区域 `m`）。決まった色を丸めずに読む形は、写す代わりに 1 画素を読む。
pub(super) fn work(prims: &[PlanPrim], p: &PlanPrim, v: Val, (z, m): (PixelBox, PixelBox)) -> u64 {
    mid_work(prims, v, p.linear, m)
        .saturating_add(if p.flat != 0 { read_cost(prims, v, p.linear) } else { 0 })
        .saturating_add(z.height().saturating_mul(cost::OP_STEP))
        .saturating_add(z.area().saturating_mul(pixel_work(p)))
}

/// 区域 `z` を求めて区画に置く（入りは中の区画 `m` に写してから読む。表は `tables`。作れなかった表は透明）。決まった色の α を
/// 丸めずに読む形（[`flat`]）は、1 画素だけ読む。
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
    if z.is_empty() {
        return Ok(());
    }
    // 決まった色の α（Chrome と同じく、色の空間を直す linearRGB の照明は 8 ビットに置いた値）
    let whole = if p.flat != 0 {
        let (view, _) = split_slots(slots, p.slot, sb);
        budget.spend(reader_walk(env.prims, first))?;
        let rd = Reader::new(env, first, p.linear, &view, lv)?;
        budget.spend(rd.cost())?;
        let a = rd.pf_at(z.x0, z.y0, true)[3];
        Some(if p.linear != 0 { f32::from(super::color::to8(a)) * super::INV255 } else { a })
    } else {
        None
    };
    let m = fill_mid(env, p, first, m, (&mut *slots, sb), lv, budget)?;
    let (view, out) = split_slots(slots, p.slot, sb);
    let mid = if p.mid_slot == NO_SLOT { &[][..] } else { view.slot(p.mid_slot) };
    let lamp = table_of(tables, p).and_then(|t| Lamp::new(p, t));
    let hs = Heights { mid, m, frame: p.tile };
    let stride = (z.width() as usize).saturating_mul(4);
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), pixel_work(p));
        let rows = hs.rows(y);
        let (mut l, mut c) = ([0; 3], [0; 3]);
        for x in z.x0..z.x1 {
            pay.step()?;
            let on = x >= hs.frame.x0 && x < hs.frame.x1;
            // 行の頭と、枠の内と外の境で読み直す
            if x == z.x0 || x == hs.frame.x0 || x == hs.frame.x1 {
                (l, c) = (hs.column(&rows, x.saturating_sub(1), on), hs.column(&rows, x, on));
            }
            let r = hs.column(&rows, x.saturating_add(1), on);
            let v = match (&lamp, whole) {
                (Some(k), Some(a)) => k.pixel(x, y, [0.0; 2], a),
                (Some(k), None) => k.pixel(x, y, slope(l, c, r), (f64::from(c[1]) / 255.0) as f32),
                (None, _) => [0; 4],
            };
            put(out, &z, stride, x, y, v);
            (l, c) = (c, r);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
