//! 段 6 の filter の層（M4 の単位 D2。ADR-197・ADR-198。設計は共有のメモの m4-unitD2-design-notes.md）。
//!
//! 計画（`plan`）が filter の使いごとに、描く座標系の画素の filter の領域（FR）とプリミティブの部分領域（SR）・整数のずらし・
//! ぼかしの箱の幅を求め（[`geometry`]）、最後のプリミティブの出力の要る範囲から入力へ戻す後ろ向き（[`backward`]）で中身の要る
//! 範囲を、中身の箱から進める前向き（[`zones`]）で区域（範囲に依らない箱）と遅れた値を決め、区画を割り当てる
//! （[`assign_slots`]）。描く段（`render`）は範囲から求めた要る範囲で後ろ向きを求め直し（[`region`]）、区域と交わる所だけを
//! 求める（[`execute`]）。
//!
//! - 範囲の一致：描く段の要る範囲は計画の要る範囲の内で、後ろ向きは要る範囲について単調。出力の画素は入力の要る範囲の画素
//!   だけから求め、その内では「計画の区域の内か」と「描く段の区域の内か」が同じ。区域の外は前向きか部分領域の外で透明なので、
//!   範囲の画素は全体の描画の切り出しと同じ
//! - 値（ADR-198 (1)）：結果は遅れた値（元・整数のずらし・切る矩形）。feOffset・入り 1 つの feMerge・値を失わないぼかしは入力の
//!   元を通す。区画を持つのはぼかしと入り 2 つ以上の feMerge で、自分の色の空間の乗算済み 8 ビット。読む所（ぼかし・feMerge・
//!   最後の写し）で、読み手の色の空間の乗算済み 8 ビットに 1 度だけ丸める
//! - ぼかし（ADR-198 (2)）：軸ごとに 3 つの箱の整数の走る和を 1 度だけ丸める（x を先、y を後）。d < 256 は固定小数点の式、
//!   ほかは正確な割り算

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Transform;
use crate::geom::flatten::BOX;
use crate::mem::{MVec, Plain};
use crate::raster::{Payer, PixelBox};
use crate::tree::filter::{
    FILTER_CSS, IN_SOURCE_ALPHA, IN_SOURCE_GRAPHIC, P_BLUR, P_FLOOD, P_MERGE, P_OFFSET, UNITS_OBB,
};
use crate::tree::{FilterUse, Tree};

/// プリミティブの描き方（[`PlanPrim::kind`]）：透明（入りのない feMerge・まだ描かないもの）・決まった色（feFlood）・入力を
/// ずらして切る（feOffset・入り 1 つの feMerge・値を失わないぼかし）・3 つの箱のぼかし・入り 2 つ以上の feMerge。
pub(crate) const K_EMPTY: u8 = 0;
pub(crate) const K_FLOOD: u8 = 1;
pub(crate) const K_SHIFT: u8 = 2;
pub(crate) const K_BLUR: u8 = 3;
pub(crate) const K_MERGE: u8 = 4;

/// 遅れた値の元（[`PlanPrim::vbase`]）：透明・中身（SourceGraphic。sRGB）・中身の α（SourceAlpha）・決まった色・区画。
pub(crate) const V_EMPTY: u8 = 0;
pub(crate) const V_SOURCE: u8 = 1;
pub(crate) const V_ALPHA: u8 = 2;
pub(crate) const V_CONST: u8 = 3;
pub(crate) const V_SLOT: u8 = 4;

/// 区画のないこと・元のプリミティブのないこと。
pub(crate) const NO_SLOT: u32 = u32::MAX;

/// σ の頭打ち（描く座標系の画素。版に入る定数。ADR-198 (2)）。
pub(crate) const MAX_SIGMA: f64 = 532.0;

/// 箱の幅がこれ以上なら正確な割り算で丸める（ADR-198 (2)）。
const EXACT_FROM: u32 = 256;

/// 幾何の決まった箱（±2²² 画素。CSS の関数だけの filter の領域。ADR-198 (4)(b)）。
const GEOM: PixelBox = PixelBox { x0: -(BOX as i64), y0: -(BOX as i64), x1: BOX as i64, y1: BOX as i64 };

/// 計画の filter の使い 1 つ（`Plan::filters`。`ITEM_FILTER_BEGIN`・`ITEM_FILTER_END` の `edges[0]`）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanFilter {
    /// filter の領域（プリミティブの座標系の画素：格子なら描く座標系、局所の面なら局所の画素。空なら何も描かない）
    pub(crate) region: PixelBox,
    /// 出力の矩形（描く座標系の画素。格子なら最後のプリミティブの区域、局所の面なら区域を 1 画素広げて描く先へ写した外接
    /// 矩形 ∩ 外の要る範囲。どちらも ∩ 群の上限。`ITEM_FILTER_END` の矩形と同じ）
    pub(crate) out: PixelBox,
    /// 局所の面の、描く座標系 → 局所の画素の変形（R⁻¹。格子なら単位の変形）
    pub(crate) inv: Transform,
    /// プリミティブの範囲（`Plan::fprims` の始めと数）
    pub(crate) prims: [u32; 2],
    /// 区画の数
    pub(crate) slots: u32,
    /// 入力の数の和（範囲の見積もりと描く段の手間の式。入力の表を数え直さない）
    pub(crate) ninputs: u32,
    /// 局所の面（回転・斜めの下。ADR-198 (4)(a)・M4 の単位 D2b）なら 1
    pub(crate) local: u32,
    pub(crate) pad: u32,
}

impl PlanFilter {
    /// 空の filter（何も描かない）。
    pub(crate) const EMPTY: PlanFilter = PlanFilter {
        region: PixelBox::EMPTY,
        out: PixelBox::EMPTY,
        inv: Transform::IDENTITY,
        prims: [0; 2],
        slots: 0,
        ninputs: 0,
        local: 0,
        pad: 0,
    };
}

impl Plain for PlanFilter {}

/// 計画のプリミティブ 1 つ（`Plan::fprims`）。区域・遅れた値・区画は範囲に依らない。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanPrim {
    /// 部分領域（画素。∩ filter の領域）
    pub(crate) sub: PixelBox,
    /// 区域（前向き ∩ 後ろ向き ∩ 部分領域）
    pub(crate) zone: PixelBox,
    /// ぼかしの x の段の区域（両方の軸を箱で求めるときだけ）
    pub(crate) mid: PixelBox,
    /// 遅れた値の切る矩形（この外は透明）
    pub(crate) crop: PixelBox,
    /// 部分領域（ユーザー単位の x0・y0・x1・y1。filter の要素の型紙で、`user_ok` のときだけ。既定の部分領域の和に使う）
    pub(crate) user: [f64; 4],
    /// feFlood の色（r・g・b は sRGB の 0〜255、α は 0〜1）
    pub(crate) color: [f64; 4],
    /// feOffset の整数のずらし（描く座標系の画素）
    pub(crate) shift: [i64; 2],
    /// 遅れた値のずらし（元からの和）
    pub(crate) vshift: [i64; 2],
    /// 入力の範囲（入力の表の始めと数。入力は [`IN_SOURCE_GRAPHIC`]・[`IN_SOURCE_ALPHA`] か、filter の中の前のプリミティブの番号）
    pub(crate) inputs: [u32; 2],
    /// ぼかしの箱の幅（x・y。1 以下の軸は入力のまま）
    pub(crate) d: [u32; 2],
    /// 遅れた値の元のプリミティブ（区画・決まった色。ほかは [`NO_SLOT`]）
    pub(crate) vsrc: u32,
    /// 区画と、ぼかしの x の段の区画（なければ [`NO_SLOT`]）
    pub(crate) slot: u32,
    pub(crate) mid_slot: u32,
    /// 区画の最後の読み手（区画を決める間だけ）
    pub(crate) last: u32,
    /// [`K_EMPTY`] など
    pub(crate) kind: u8,
    /// color-interpolation-filters が linearRGB
    pub(crate) linear: u8,
    /// 遅れた値の元（[`V_EMPTY`] など）と、その色の空間（linearRGB なら 1）
    pub(crate) vbase: u8,
    pub(crate) vlinear: u8,
    /// `user` が空でない
    pub(crate) user_ok: u8,
    /// 区画を空けた（区画を決める間だけ）
    pub(crate) freed: u8,
    pub(crate) pad: [u8; 2],
}

impl Plain for PlanPrim {}

/// [`PlanPrim`] の空の値。
const PRIM_ZERO: PlanPrim = PlanPrim {
    sub: PixelBox::EMPTY,
    zone: PixelBox::EMPTY,
    mid: PixelBox::EMPTY,
    crop: PixelBox::EMPTY,
    user: [0.0; 4],
    color: [0.0; 4],
    shift: [0; 2],
    vshift: [0; 2],
    inputs: [0; 2],
    d: [0; 2],
    vsrc: NO_SLOT,
    slot: NO_SLOT,
    mid_slot: NO_SLOT,
    last: 0,
    kind: K_EMPTY,
    linear: 0,
    vbase: V_EMPTY,
    vlinear: 0,
    user_ok: 0,
    freed: 0,
    pad: [0; 2],
};

/// [`PlanFilter`]・[`PlanPrim`]・[`Work`] の大きさ（見積もりが数える）。
pub(crate) const FILTER_BYTES: u64 = size_of::<PlanFilter>() as u64;
pub(crate) const PRIM_BYTES: u64 = size_of::<PlanPrim>() as u64;
pub(crate) const WORK_BYTES: u64 = size_of::<Work>() as u64;

// ---------------------------------------------------------------------------------------------------------------------
// 箱

/// 空の箱を [`PixelBox::EMPTY`] にそろえる（和に空の箱の端を入れない）。
fn norm(b: PixelBox) -> PixelBox {
    if b.is_empty() { PixelBox::EMPTY } else { b }
}

/// 交わり（空なら [`PixelBox::EMPTY`]）。
fn meet(a: PixelBox, b: PixelBox) -> PixelBox {
    norm(a.intersect(&b))
}

/// 箱を軸ごとに広げる（空はそのまま）。
fn expand(b: PixelBox, rx: i64, ry: i64) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    PixelBox {
        x0: b.x0.saturating_sub(rx),
        y0: b.y0.saturating_sub(ry),
        x1: b.x1.saturating_add(rx),
        y1: b.y1.saturating_add(ry),
    }
}

/// 箱をずらす（空はそのまま）。
fn moved(b: PixelBox, d: [i64; 2]) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let [dx, dy] = d;
    PixelBox {
        x0: b.x0.saturating_add(dx),
        y0: b.y0.saturating_add(dy),
        x1: b.x1.saturating_add(dx),
        y1: b.y1.saturating_add(dy),
    }
}

/// 箱が点を含むか。
fn holds(b: &PixelBox, x: i64, y: i64) -> bool {
    x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1
}

/// 箱の幅の 3 回の箱の片側の届き（d が奇数なら 3·⌊d/2⌋、偶数なら 3·(d/2) − 1、1 以下なら 0）。
pub(crate) fn reach(d: u32) -> i64 {
    if d <= 1 {
        return 0;
    }
    let h = i64::from(d / 2);
    if d % 2 == 1 { h.saturating_mul(3) } else { h.saturating_mul(3).saturating_sub(1) }
}

/// σ（描く座標系の画素）の箱の幅 d = ⌊σ·3·√(2π)/4 + 0.5⌋（σ は [`MAX_SIGMA`] で頭打ち。道具の `box_d` と同じ順）。
fn box_d(s: f64) -> u32 {
    let s = crate::math::min(s, MAX_SIGMA);
    let d = (s * 3.0 * (2.0 * core::f64::consts::PI).sqrt() / 4.0 + 0.5).floor();
    if d > 0.0 { d as u32 } else { 0 }
}

/// 画素の箱 `b` を変形 `m` で写した 4 隅の外接矩形を外へ丸め、幾何の決まった箱で切る（空は空。写した座標が有限でなければ
/// 幾何の箱：大きい方へ倒す。局所の面の要る範囲・格子・出力の矩形。M4 の単位 D2b）。4 隅は (x0, y0)・(x1, y0)・(x0, y1)・
/// (x1, y1) の順に写し、最小と最大はその順にとる。
pub(crate) fn map_box(b: PixelBox, m: &Transform) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let (x0, y0, x1, y1) = (b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64);
    let ps = [
        m.apply(crate::geom::Point { x: x0, y: y0 }),
        m.apply(crate::geom::Point { x: x1, y: y0 }),
        m.apply(crate::geom::Point { x: x0, y: y1 }),
        m.apply(crate::geom::Point { x: x1, y: y1 }),
    ];
    if !ps.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return GEOM;
    }
    let (mut lx, mut ly, mut hx, mut hy) = (ps[0].x, ps[0].y, ps[0].x, ps[0].y);
    for p in ps.iter().skip(1) {
        lx = crate::math::min(lx, p.x);
        ly = crate::math::min(ly, p.y);
        hx = crate::math::max(hx, p.x);
        hy = crate::math::max(hy, p.y);
    }
    let lim = |v: f64| crate::math::clamp(v, -BOX, BOX);
    norm(PixelBox {
        x0: lim(lx).floor() as i64,
        y0: lim(ly).floor() as i64,
        x1: lim(hx).ceil() as i64,
        y1: lim(hy).ceil() as i64,
    })
}

/// 局所の面の要る範囲：描く座標系の要る範囲 `n` を描く先 → 局所の変形 `inv` で写した外接矩形を 1 画素広げ、幾何の箱で切る
/// （最後の写しの双線形が読む 4 画素はみなこの内。範囲について単調。M4 の単位 D2b）。
pub(crate) fn local_need(n: PixelBox, inv: &Transform) -> PixelBox {
    meet(expand(map_box(n, inv), 1, 1), GEOM)
}

/// 局所の面の出力の矩形：最後の区域 `zone`（局所の画素）を 1 画素広げて局所 → 描く先の変形 `r` で写した外接矩形 ∩ 外の要る
/// 範囲 `need`（双線形で 0 でない値を持ちうる描く先の画素はみなこの内。M4 の単位 D2b）。余白は描く先で 0.5·σ_min(R) 画素
/// なので、R の条件数が 10¹¹ を超えるほどの斜め（頭打ちの後でも skewX(89.9999…°) の類）では丸めの誤差が余白を超え、端の
/// 薄い画素を落としうる（出力の矩形は計画が決めるので、全体と範囲で同じ。D2b1 の 2 回目のレビューの軽微）。
pub(crate) fn local_out(zone: PixelBox, r: &Transform, need: PixelBox) -> PixelBox {
    meet(map_box(expand(zone, 1, 1), r), need)
}

/// ユーザー単位の矩形 [x0, y0, x1, y1] を、軸に平行な変形 `m`（線形の部分は a・d だけ）で画素へ写して外へ丸め、幾何の決まった
/// 箱で切る。写した座標は外へ丸める前に f32 に丸める（Chrome の f32 の写しと同じく、整数の縁が変形の丸めの残り
/// （`hypot(cos, sin)` = 1 − 2⁻⁵³ の回転の列の長さ、viewBox の 10⁻¹⁵ のずらしなど）で 1 画素外へ出ない。D2b1 の 3 回目の
/// レビュー）。
fn to_px(r: [f64; 4], m: &Transform) -> PixelBox {
    let (xa, xb) = (m.a * r[0] + m.e, m.a * r[2] + m.e);
    let (ya, yb) = (m.d * r[1] + m.f, m.d * r[3] + m.f);
    let lim = |v: f64| f64::from(crate::math::clamp(v, -BOX, BOX) as f32);
    let x0 = lim(crate::math::min(xa, xb)).floor();
    let x1 = lim(crate::math::max(xa, xb)).ceil();
    let y0 = lim(crate::math::min(ya, yb)).floor();
    let y1 = lim(crate::math::max(ya, yb)).ceil();
    norm(PixelBox { x0: x0 as i64, y0: y0 as i64, x1: x1 as i64, y1: y1 as i64 })
}

/// ずらしの頭打ち（画素。版に入る定数）：幾何の決まった箱の幅 + 1。中身（SourceGraphic・SourceAlpha）も前の結果（部分領域の内）も
/// 決まった箱（±2²²）の内にあり、部分領域の内の画素をこれだけずらして読む先はみな箱の外で透明なので、絵は変わらない
/// （源を filter の領域で切らないので、領域の幅では頭打ちにしない。M4 の単位 D2）。
const SHIFT_CAP: f64 = 2.0 * BOX + 1.0;

/// 端数のずらしを [`SHIFT_CAP`] に切ってから ⌊v + 0.5⌋ の整数にする（ADR-198 (3)）。
fn round_shift(v: f64) -> i64 {
    let v = if v.is_nan() { 0.0 } else { crate::math::clamp(v, -SHIFT_CAP, SHIFT_CAP) };
    (v + 0.5).floor() as i64
}

// ---------------------------------------------------------------------------------------------------------------------
// 幾何（計画と見積もり）

/// filter の使い `fuse` の幾何：filter の領域（画素）を返し、プリミティブを `prims` に、入力を `inputs` に足す（入力の範囲は
/// `inputs` の中の位置）。`m` は利用者の座標 → 描く座標系の画素の軸に平行な変形。領域が空なら何も足さずに空を返す。
pub(crate) fn geometry(
    tree: &Tree,
    fuse: &FilterUse,
    m: &Transform,
    prims: &mut MVec<'_, PlanPrim>,
    inputs: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    budget.spend(cost::FILTER_PRIM)?;
    let Some(def) = tree.filters.as_slice().get(fuse.def as usize).copied() else { return Ok(PixelBox::EMPTY) };
    let finite = m.a.is_finite() && m.d.is_finite() && m.e.is_finite() && m.f.is_finite();
    if !finite || m.a == 0.0 || m.d == 0.0 {
        return Ok(PixelBox::EMPTY);
    }
    // 外接矩形（objectBoundingBox。幅か高さが 0 なら使えない）と表示の領域（userSpaceOnUse の %）
    let b = fuse.bbox;
    let (bw, bh) = (b.x1 - b.x0, b.y1 - b.y0);
    let obb_ok = !b.is_empty() && bw > 0.0 && bh > 0.0 && bw.is_finite() && bh.is_finite();
    let (bx, by, bw, bh) = if obb_ok { (b.x0, b.y0, bw, bh) } else { (0.0, 0.0, 0.0, 0.0) };
    // 描く木の要素の表示の領域はいつも決まる（根は文書の大きさから、入れ子は親から）。決まらなければ % は 0 で領域が空
    let vp = if fuse.vp_known != 0 { fuse.vp } else { [0.0; 2] };
    // 単位を解く（k：x・y・width・height）
    let resolve = |units: u8, pct: u8, k: usize, v: f64| -> f64 {
        if units == UNITS_OBB {
            match k {
                0 => bx + v * bw,
                1 => by + v * bh,
                2 => v * bw,
                _ => v * bh,
            }
        } else if pct & 1u8.checked_shl(k as u32).unwrap_or(0) != 0 {
            v * vp.get(k & 1).copied().unwrap_or(0.0)
        } else {
            v
        }
    };
    let css = def.kind == FILTER_CSS;
    // filter の領域（CSS の関数だけの filter は限りなし。ADR-198 (4)(b)）
    let (fr, fr_user) = if css {
        (GEOM, [0.0; 4])
    } else {
        if def.units == UNITS_OBB && !obb_ok {
            return Ok(PixelBox::EMPTY);
        }
        let r = def.region;
        let (x, y) = (resolve(def.units, def.pct, 0, r[0]), resolve(def.units, def.pct, 1, r[1]));
        let (w, h) = (resolve(def.units, def.pct, 2, r[2]), resolve(def.units, def.pct, 3, r[3]));
        if !(w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite()) {
            return Ok(PixelBox::EMPTY);
        }
        let u = [x, y, x + w, y + h];
        (to_px(u, m), u)
    };
    if fr.is_empty() {
        return Ok(PixelBox::EMPTY);
    }
    let first = prims.len();
    let all_prims = tree.prims.as_slice();
    let all_inputs = tree.prim_inputs.as_slice();
    let all_nums = tree.prim_nums.as_slice();
    let (sx, sy) = (m.a, m.d);
    for k in 0..def.prims[1] {
        budget.spend(cost::FILTER_PRIM)?;
        let Some(p) = all_prims.get(def.prims[0].saturating_add(k) as usize).copied() else { break };
        let i0 = p.inputs[0] as usize;
        let ins = all_inputs.get(i0..i0.saturating_add(p.inputs[1] as usize)).unwrap_or(&[]);
        let n0 = p.nums[0] as usize;
        let nums = all_nums.get(n0..n0.saturating_add(p.nums[1] as usize)).unwrap_or(&[]);
        let num = |s: usize| nums.get(s).copied().unwrap_or(0.0);
        let in_at = u32::try_from(inputs.len()).map_err(|_| budget.too_large())?;
        for &j in ins {
            inputs.push(j)?;
        }
        let mut q = PRIM_ZERO;
        q.inputs = [in_at, u32::try_from(ins.len()).map_err(|_| budget.too_large())?];
        q.linear = p.linear;
        // 部分領域：既定は入力の部分領域の和。入力がない・標準の入力を読むものは filter の領域。書いた x・y・width・height だけを
        // 置き換える（ADR-198 (4)(b)）
        if css {
            q.sub = fr;
        } else {
            let std_in = ins.is_empty() || ins.iter().any(|&j| j == IN_SOURCE_GRAPHIC || j == IN_SOURCE_ALPHA);
            let (u, ok) = if std_in {
                (fr_user, true)
            } else {
                let mut acc = [0.0; 4];
                let mut any = false;
                for &j in ins {
                    budget.spend(cost::OP_STEP)?;
                    if j >= k {
                        continue;
                    }
                    let Some(o) = prims.get(first.saturating_add(j as usize)) else { continue };
                    if o.user_ok == 0 {
                        continue;
                    }
                    acc = if any {
                        [
                            crate::math::min(acc[0], o.user[0]),
                            crate::math::min(acc[1], o.user[1]),
                            crate::math::max(acc[2], o.user[2]),
                            crate::math::max(acc[3], o.user[3]),
                        ]
                    } else {
                        o.user
                    };
                    any = true;
                }
                (acc, any)
            };
            let (mut x, mut y, mut w, mut h) =
                if ok { (u[0], u[1], u[2] - u[0], u[3] - u[1]) } else { (0.0, 0.0, 0.0, 0.0) };
            for c in 0..4usize {
                let bit = 1u8.checked_shl(c as u32).unwrap_or(0);
                if p.sub_set & bit == 0 || p.sub_bad & bit != 0 {
                    continue;
                }
                let v = resolve(def.prim_units, p.sub_pct, c, p.sub.get(c).copied().unwrap_or(0.0));
                match c {
                    0 => x = v,
                    1 => y = v,
                    2 => w = v,
                    _ => h = v,
                }
            }
            if w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite() && (x + w).is_finite() && (y + h).is_finite() {
                q.user = [x, y, x + w, y + h];
                q.user_ok = 1;
                q.sub = meet(to_px(q.user, m), fr);
            }
        }
        // 数：objectBoundingBox の primitiveUnits は箱の幅・高さを掛け、描く変形の拡大を掛ける（σ は大きさ、ずらしは符号つき）
        let (ux, uy) = if def.prim_units == UNITS_OBB { (bw, bh) } else { (1.0, 1.0) };
        match p.kind {
            P_FLOOD => {
                q.kind = K_FLOOD;
                q.color = p.color;
            }
            P_OFFSET => {
                q.kind = K_SHIFT;
                q.shift = [round_shift(num(0) * ux * sx), round_shift(num(1) * uy * sy)];
            }
            P_MERGE => {
                q.kind = match ins.len() {
                    0 => K_EMPTY,
                    1 => K_SHIFT,
                    _ => K_MERGE,
                };
            }
            P_BLUR => {
                // 文法が壊れていれば入力のまま。負の軸は 0。両方 0 なら入力のまま（ADR-198 (2)）
                let sig = |v: f64, u: f64, s: f64| {
                    let v = if v > 0.0 { v * u * s.abs() } else { 0.0 };
                    if v.is_nan() { 0.0 } else { v }
                };
                let (gx, gy) = (sig(num(0), ux, sx), sig(num(1), uy, sy));
                if p.bad & 1 != 0 || !(gx > 0.0 || gy > 0.0) || ins.len() != 1 {
                    q.kind = if ins.len() == 1 { K_SHIFT } else { K_EMPTY };
                } else {
                    q.kind = K_BLUR;
                    q.d = [box_d(gx), box_d(gy)];
                }
            }
            _ => q.kind = K_EMPTY,
        }
        if q.kind == K_SHIFT && ins.len() != 1 {
            q.kind = K_EMPTY;
        }
        prims.push(q)?;
    }
    Ok(fr)
}

/// [`geometry`] の手間の上限（プリミティブ `n` 個・入力 `inputs` 個。表に足す分も）。
pub(crate) const fn geometry_work(n: u64, inputs: u64) -> u64 {
    cost::FILTER_PRIM
        .saturating_add(n.saturating_mul(cost::FILTER_PRIM.saturating_add(push_cost(PRIM_BYTES))))
        .saturating_add(inputs.saturating_mul(cost::OP_STEP.saturating_add(push_cost(4))))
}

/// `MVec::push` 1 回の手間（`mem` の式と同じ）。
const fn push_cost(size: u64) -> u64 {
    cost::OP_STEP.saturating_add(cost::copy(size))
}

// ---------------------------------------------------------------------------------------------------------------------
// 後ろ向き・前向き・区画

/// 後ろ向きの要る範囲の置き場（計画と見積もりは箱の並び、描く段は [`Work`] の並び）。
pub(crate) trait NeedArr {
    fn need(&self, i: usize) -> PixelBox;
    fn set_need(&mut self, i: usize, b: PixelBox);
}

impl NeedArr for [PixelBox] {
    fn need(&self, i: usize) -> PixelBox {
        self.get(i).copied().unwrap_or(PixelBox::EMPTY)
    }

    fn set_need(&mut self, i: usize, b: PixelBox) {
        if let Some(x) = self.get_mut(i) {
            *x = b;
        }
    }
}

impl NeedArr for [Work] {
    fn need(&self, i: usize) -> PixelBox {
        self.get(i).map_or(PixelBox::EMPTY, |w| w.need)
    }

    fn set_need(&mut self, i: usize, b: PixelBox) {
        if let Some(x) = self.get_mut(i) {
            x.need = b;
        }
    }
}

/// プリミティブ `i` の入力（入力の表の範囲）。
fn inputs_of<'a>(p: &PlanPrim, inputs: &'a [u32]) -> &'a [u32] {
    let s = p.inputs[0] as usize;
    inputs.get(s..s.saturating_add(p.inputs[1] as usize)).unwrap_or(&[])
}

/// 後ろ向き：最後のプリミティブの出力に要る範囲 `need` から、各プリミティブの出力に要る範囲を `out` に書き、中身
/// （SourceGraphic・SourceAlpha）に要る範囲の和を返す。要る範囲は部分領域（計画・見積もり。`by_zone` が偽）か区域（描く段）で
/// 切る。`out` の長さはプリミティブの数以上で、初めのプリミティブの数の箱は空で渡す（呼び手が空の箱を積んで用意する。払いは
/// 積む手間の内）。
pub(crate) fn backward<A: NeedArr + ?Sized>(
    prims: &[PlanPrim],
    inputs: &[u32],
    need: PixelBox,
    by_zone: bool,
    out: &mut A,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    let n = prims.len();
    let mut src = PixelBox::EMPTY;
    if n == 0 {
        return Ok(src);
    }
    out.set_need(n.saturating_sub(1), norm(need));
    for i in (0..n).rev() {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(p) = prims.get(i) else { continue };
        let x = meet(out.need(i), if by_zone { p.zone } else { p.sub });
        out.set_need(i, x);
        if x.is_empty() {
            continue;
        }
        let c = match p.kind {
            K_SHIFT => moved(x, [p.shift[0].saturating_neg(), p.shift[1].saturating_neg()]),
            K_MERGE => x,
            K_BLUR => expand(x, reach(p.d[0]), reach(p.d[1])),
            _ => continue,
        };
        for &j in inputs_of(p, inputs) {
            budget.spend(cost::FILTER_ZONE)?;
            if j == IN_SOURCE_GRAPHIC || j == IN_SOURCE_ALPHA {
                src = src.union(&c);
            } else if (j as usize) < i {
                let k = j as usize;
                out.set_need(k, out.need(k).union(&c));
            }
        }
    }
    Ok(src)
}

/// 遅れた値（元・空間・元のプリミティブ・ずらし・切る矩形）。
type Val = (u8, u8, u32, [i64; 2], PixelBox);

/// 透明の遅れた値。
const VAL_EMPTY: Val = (V_EMPTY, 0, NO_SLOT, [0; 2], PixelBox::EMPTY);

/// プリミティブ `i` の入力 `j` の遅れた値（入力がなければ透明）。SourceGraphic・SourceAlpha は filter の領域で切らない（Chrome と
/// 同じ。読み手は領域の外の中身も読む。M4 の単位 D2）。入力の番号の [`IN_SOURCE_GRAPHIC`] は [`NO_SLOT`] と同じ値なので、入力の
/// ないことは `None` で表す。
fn value_in(prims: &[PlanPrim], j: Option<u32>, i: usize) -> Val {
    match j {
        Some(IN_SOURCE_GRAPHIC) => (V_SOURCE, 0, NO_SLOT, [0; 2], GEOM),
        Some(IN_SOURCE_ALPHA) => (V_ALPHA, 0, NO_SLOT, [0; 2], GEOM),
        Some(j) => match prims.get(j as usize).filter(|_| (j as usize) < i) {
            Some(p) => (p.vbase, p.vlinear, p.vsrc, p.vshift, p.crop),
            None => VAL_EMPTY,
        },
        None => VAL_EMPTY,
    }
}

/// プリミティブ `i` 自身の遅れた値。
fn own_value(prims: &[PlanPrim], i: usize) -> Val {
    prims.get(i).map_or(VAL_EMPTY, |p| (p.vbase, p.vlinear, p.vsrc, p.vshift, p.crop))
}

/// 前向き：中身の箱 `src`（filter の領域で切らない）から、各プリミティブの区域（前向き ∩ 要る範囲 `needs` ∩ 部分領域）と、
/// ぼかしの x の段の区域と、遅れた値を決める。前向きは入力の区域から進める（入力の要る範囲の外の値は読まれない）。
pub(crate) fn zones(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    src: PixelBox,
    needs: &[PixelBox],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let src = meet(src, GEOM);
    for i in 0..prims.len() {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(p) = prims.get(i).copied() else { continue };
        let ins = inputs_of(&p, inputs);
        let zin = |j: Option<u32>| -> PixelBox {
            match j {
                Some(IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA) => src,
                Some(j) if (j as usize) < i => prims.get(j as usize).map_or(PixelBox::EMPTY, |o| o.zone),
                _ => PixelBox::EMPTY,
            }
        };
        let first = ins.first().copied();
        let (rx, ry) = (reach(p.d[0]), reach(p.d[1]));
        let f = match p.kind {
            K_FLOOD if p.color[3] > 0.0 => p.sub,
            K_SHIFT => moved(zin(first), p.shift),
            K_MERGE => {
                let mut u = PixelBox::EMPTY;
                for &j in ins {
                    budget.spend(cost::FILTER_ZONE)?;
                    u = u.union(&zin(Some(j)));
                }
                u
            }
            K_BLUR => expand(zin(first), rx, ry),
            _ => PixelBox::EMPTY,
        };
        let z = meet(meet(f, p.sub), needs.get(i).copied().unwrap_or(PixelBox::EMPTY));
        let mid = if p.kind == K_BLUR && p.d[0] > 1 && p.d[1] > 1 && !z.is_empty() {
            meet(expand(zin(first), rx, 0), expand(z, 0, ry))
        } else {
            PixelBox::EMPTY
        };
        // 遅れた値（値を失わないものは入力の元を通す。ADR-198 (1)(b)）
        let (vbase, vlinear, vsrc, vshift, crop) = match p.kind {
            K_FLOOD if p.color[3] > 0.0 => (V_CONST, 0, i as u32, [0; 2], p.sub),
            K_SHIFT => {
                let (b, l, s, sh, c) = value_in(prims, first, i);
                let c = meet(moved(c, p.shift), p.sub);
                if b == V_EMPTY || c.is_empty() {
                    VAL_EMPTY
                } else {
                    (b, l, s, [sh[0].saturating_add(p.shift[0]), sh[1].saturating_add(p.shift[1])], c)
                }
            }
            K_BLUR | K_MERGE => (V_SLOT, p.linear, i as u32, [0; 2], p.sub),
            _ => VAL_EMPTY,
        };
        if let Some(q) = prims.get_mut(i) {
            q.zone = z;
            q.mid = mid;
            q.vbase = vbase;
            q.vlinear = vlinear;
            q.vsrc = vsrc;
            q.vshift = vshift;
            q.crop = crop;
        }
    }
    Ok(())
}

/// 区画を決める（決まった順の貪欲：区画の元の最後の読み手（遅れた値を通した先も。最後の写しはすべての後）のあとで空け、空いた
/// 区画は後に空けたものから使う）。区画の数を返す。`free` は空けた区画の積み上げ（容量はプリミティブの数の 2 倍 + 2）。
pub(crate) fn assign_slots(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    free: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<u32, Error> {
    let n = prims.len();
    let n32 = u32::try_from(n).map_err(|_| budget.too_large())?;
    for (i, p) in prims.iter_mut().enumerate() {
        budget.spend(cost::FILTER_ZONE)?;
        p.slot = NO_SLOT;
        p.mid_slot = NO_SLOT;
        p.last = i as u32;
        p.freed = 0;
    }
    // 最後の読み手
    for k in 0..n {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(p) = prims.get(k).copied() else { continue };
        if !matches!(p.kind, K_BLUR | K_MERGE) {
            continue;
        }
        for &j in inputs_of(&p, inputs) {
            budget.spend(cost::FILTER_ZONE)?;
            let Some(o) = prims.get(j as usize).copied().filter(|_| (j as usize) < k) else { continue };
            if o.vbase == V_SLOT
                && let Some(s) = prims.get_mut(o.vsrc as usize)
            {
                s.last = s.last.max(k as u32);
            }
        }
    }
    if let Some(l) = prims.last().copied()
        && l.vbase == V_SLOT
        && let Some(s) = prims.get_mut(l.vsrc as usize)
    {
        s.last = n32;
    }
    free.clear();
    let mut count = 0u32;
    let mut alloc = |free: &mut MVec<'_, u32>| -> u32 {
        match free.pop() {
            Some(s) => s,
            None => {
                let s = count;
                count = count.saturating_add(1);
                s
            }
        }
    };
    for i in 0..n {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(p) = prims.get(i).copied() else { continue };
        let producer = matches!(p.kind, K_BLUR | K_MERGE);
        if producer && !p.zone.is_empty() {
            let mid = if p.mid.is_empty() { NO_SLOT } else { alloc(free) };
            let out = alloc(free);
            if mid != NO_SLOT {
                free.push(mid)?;
            }
            if let Some(q) = prims.get_mut(i) {
                q.slot = out;
                q.mid_slot = mid;
            }
        }
        // 最後の読み手が自分の入力の区画を空ける
        if producer {
            for &j in inputs_of(&p, inputs) {
                budget.spend(cost::FILTER_ZONE)?;
                let Some(o) = prims.get(j as usize).copied().filter(|_| (j as usize) < i) else { continue };
                if o.vbase != V_SLOT {
                    continue;
                }
                let s = o.vsrc as usize;
                if let Some(x) = prims.get_mut(s)
                    && x.last == i as u32
                    && x.freed == 0
                    && x.slot != NO_SLOT
                {
                    x.freed = 1;
                    let slot = x.slot;
                    free.push(slot)?;
                }
            }
        }
        // 読み手のない区画
        if let Some(x) = prims.get_mut(i)
            && producer
            && x.last == i as u32
            && x.freed == 0
            && x.slot != NO_SLOT
        {
            x.freed = 1;
            let slot = x.slot;
            free.push(slot)?;
        }
    }
    Ok(count)
}

/// 後ろ向き・前向き・区画を 1 度ずつ求める手間の上限（プリミティブ `n` 個・入力 `inputs` 個。空けた区画の積み上げに積む分も）。
pub(crate) const fn zone_work(n: u64, inputs: u64) -> u64 {
    let per = cost::FILTER_ZONE.saturating_mul(6);
    n.saturating_mul(per.saturating_add(push_cost(4).saturating_mul(2)))
        .saturating_add(inputs.saturating_mul(cost::FILTER_ZONE.saturating_mul(4)))
}

// ---------------------------------------------------------------------------------------------------------------------
// 描く段

/// 描く段のプリミティブ 1 つの箱（範囲から求めた要る範囲・区域・ぼかしの x の段の区域）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Work {
    pub(crate) need: PixelBox,
    pub(crate) zone: PixelBox,
    pub(crate) mid: PixelBox,
}

impl Plain for Work {}

/// 範囲の要る範囲：filter の外の今の要る範囲 `outer` から、プリミティブごとの要る範囲と区域を `work` に求め（計画の区域との
/// 交わり。範囲について単調）、中身に要る範囲（filter の領域で切らない）を返す。`work` の容量はプリミティブの数以上。局所の
/// 面は、出力の矩形との交わりを局所の画素へ写す（[`local_need`]）。
pub(crate) fn region(
    f: &PlanFilter,
    prims: &[PlanPrim],
    inputs: &[u32],
    outer: PixelBox,
    work: &mut MVec<'_, Work>,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    work.clear();
    for _ in prims {
        work.push(Work { need: PixelBox::EMPTY, zone: PixelBox::EMPTY, mid: PixelBox::EMPTY })?;
    }
    let need = meet(outer, f.out);
    let need = if f.local != 0 {
        budget.spend(LOCAL_MAP)?;
        local_need(need, &f.inv)
    } else {
        need
    };
    let src = backward(prims, inputs, need, true, work.as_mut_slice(), budget)?;
    for (p, w) in prims.iter().zip(work.as_mut_slice()) {
        budget.spend(cost::FILTER_ZONE)?;
        w.zone = meet(p.zone, w.need);
        w.mid = if p.mid.is_empty() { PixelBox::EMPTY } else { meet(p.mid, expand(w.zone, 0, reach(p.d[1]))) };
    }
    Ok(norm(src))
}

/// 局所の面の要る範囲を写す手間（[`local_need`]）。
const LOCAL_MAP: u64 = cost::OP_STEP * 4;

/// [`region`] の手間の上限（プリミティブ `n` 個・入力 `inputs` 個。局所の面の写しを含む）。
pub(crate) const fn region_work(n: u64, inputs: u64) -> u64 {
    n.saturating_mul(push_cost(WORK_BYTES).saturating_add(cost::FILTER_ZONE.saturating_mul(2)))
        .saturating_add(inputs.saturating_mul(cost::FILTER_ZONE))
        .saturating_add(cost::OP_STEP)
        .saturating_add(LOCAL_MAP)
}

/// プリミティブごとの区域とぼかしの x の段の区域の置き場（描く段は [`Work`] の並び、見積もりは計画のプリミティブそのもの）。
pub(crate) trait ZoneArr {
    fn zm(&self, i: usize) -> (PixelBox, PixelBox);
}

impl ZoneArr for [Work] {
    fn zm(&self, i: usize) -> (PixelBox, PixelBox) {
        self.get(i).map_or((PixelBox::EMPTY, PixelBox::EMPTY), |w| (w.zone, w.mid))
    }
}

impl ZoneArr for [PlanPrim] {
    fn zm(&self, i: usize) -> (PixelBox, PixelBox) {
        self.get(i).map_or((PixelBox::EMPTY, PixelBox::EMPTY), |p| (p.zone, p.mid))
    }
}

/// [`layout`]・[`work_of`] がプリミティブ 1 つごとに呼び手に払わせる手間（見積もりと描く段が [`crate::raster::Payer`] で払う）。
pub(crate) const LAYOUT_STEP: u64 = cost::FILTER_ZONE;

/// 区画の大きさ（バイト。区画を持つ区域の面積の最大 × 4）と、行の置き場 1 本の u64 の数（4 成分 × ぼかしの入る行と列の長さと
/// feMerge の区域の幅の最大）。プリミティブ 1 つに [`LAYOUT_STEP`] の手間（呼び手が払う）。
pub(crate) fn layout<Z: ZoneArr + ?Sized>(prims: &[PlanPrim], work: &Z) -> (u64, u64) {
    let (mut px, mut len) = (0u64, 0u64);
    for (i, p) in prims.iter().enumerate() {
        let (zone, mid) = work.zm(i);
        let w = Work { need: PixelBox::EMPTY, zone, mid };
        if p.slot != NO_SLOT {
            px = px.max(w.zone.area());
        }
        if p.mid_slot != NO_SLOT {
            px = px.max(w.mid.area());
        }
        if w.zone.is_empty() {
            continue;
        }
        let (rx, ry) = (reach(p.d[0]).unsigned_abs(), reach(p.d[1]).unsigned_abs());
        match p.kind {
            K_BLUR => {
                if p.d[0] > 1 {
                    let row = if p.d[1] > 1 { w.mid.width() } else { w.zone.width() };
                    len = len.max(row.saturating_add(rx.saturating_mul(2)));
                }
                if p.d[1] > 1 {
                    len = len.max(w.zone.height().saturating_add(ry.saturating_mul(2)));
                }
            }
            K_MERGE => len = len.max(w.zone.width()),
            _ => {}
        }
    }
    (px.saturating_mul(4), len.saturating_mul(4))
}

/// 値を読み手の色の空間 `linear` で 1 画素読む手間（同じ空間の 8 ビット・α・透明・決まった色は写すだけ）。
fn read_cost(vbase: u8, vlinear: u8, linear: u8) -> u64 {
    match vbase {
        V_SOURCE | V_SLOT if vlinear != linear => cost::FILTER_CONVERT,
        _ => cost::FILTER_COPY,
    }
}

/// 局所の面の最後の写しの画素 1 つの手間（置く手間は別）：置いた空間 `vlinear` のまま 4 画素を読んで混ぜ、linearRGB なら
/// sRGB へ 1 度戻す（[`bilinear`]）。
fn local_copy_cost(vlinear: u8) -> u64 {
    let conv = if vlinear != 0 { cost::FILTER_CONVERT } else { 0 };
    cost::FILTER_COPY.saturating_mul(4).saturating_add(cost::FILTER_BILINEAR).saturating_add(conv)
}

/// 入力 `j` を読み手の色の空間 `linear` で 1 画素読む手間。
fn input_cost(prims: &[PlanPrim], j: Option<u32>, i: usize, linear: u8) -> u64 {
    let (b, l, ..) = value_in(prims, j, i);
    read_cost(b, l, linear)
}

/// 1 本の行（列）のぼかしの手間：決まった分・入る `n_in` 個を読む（1 つ `rc`）・3 つの箱の走る和・出る `n_out` 個を丸めて置く。
const fn blur_line_work(n_in: u64, n_out: u64, rc: u64) -> u64 {
    cost::OP_STEP
        .saturating_add(n_in.saturating_mul(rc.saturating_add(cost::BLUR_SUM)))
        .saturating_add(n_out.saturating_mul(cost::BLUR_OUT))
}

/// 最後の写し：描く座標系の矩形（下の層の矩形と交わる所に写す）と、局所の面なら描く先 → 局所の変形（双線形で引く）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Final {
    pub(crate) out: PixelBox,
    pub(crate) inv: Option<Transform>,
}

/// filter `f` の最後の写し（格子なら最後のプリミティブの区域 `work`、局所の面なら出力の矩形 ∩ 外の要る範囲 `outer`）。
pub(crate) fn final_of<Z: ZoneArr + ?Sized>(f: &PlanFilter, n: usize, work: &Z, outer: PixelBox) -> Final {
    if f.local != 0 {
        return Final { out: meet(f.out, outer), inv: Some(f.inv) };
    }
    let out = n.checked_sub(1).map_or(PixelBox::EMPTY, |l| work.zm(l).0);
    Final { out, inv: None }
}

/// プリミティブを求めて最後の値を下の層へ写す手間（範囲の見積もりと全体の見積もりが同じ式を払う。描く段はこの内で払う）。
/// `fin` は最後の写し（矩形は下の層の矩形と交わる前のもの）。
pub(crate) fn work_of<Z: ZoneArr + ?Sized>(prims: &[PlanPrim], inputs: &[u32], work: &Z, fin: &Final) -> u64 {
    let mut total = 0u64;
    for (i, p) in prims.iter().enumerate() {
        total = total.saturating_add(cost::OP_STEP);
        let (zone, mid) = work.zm(i);
        let w = Work { need: PixelBox::EMPTY, zone, mid };
        let z = w.zone;
        if z.is_empty() {
            continue;
        }
        let ins = inputs_of(p, inputs);
        match p.kind {
            K_BLUR => {
                let rc = input_cost(prims, ins.first().copied(), i, p.linear);
                let (rx, ry) = (reach(p.d[0]).unsigned_abs(), reach(p.d[1]).unsigned_abs());
                let (ax, ay) = (p.d[0] > 1, p.d[1] > 1);
                total = total.saturating_add(cost::FILTER_READER);
                if ax && ay {
                    let m = w.mid;
                    total = total
                        .saturating_add(m.height().saturating_mul(blur_line_work(
                            m.width().saturating_add(rx.saturating_mul(2)),
                            m.width(),
                            rc,
                        )))
                        .saturating_add(cost::FILTER_READER)
                        .saturating_add(z.width().saturating_mul(blur_line_work(
                            z.height().saturating_add(ry.saturating_mul(2)),
                            z.height(),
                            cost::FILTER_COPY,
                        )));
                } else if ax {
                    total = total.saturating_add(z.height().saturating_mul(blur_line_work(
                        z.width().saturating_add(rx.saturating_mul(2)),
                        z.width(),
                        rc,
                    )));
                } else if ay {
                    total = total.saturating_add(z.width().saturating_mul(blur_line_work(
                        z.height().saturating_add(ry.saturating_mul(2)),
                        z.height(),
                        rc,
                    )));
                } else {
                    total = total
                        .saturating_add(z.height().saturating_mul(cost::OP_STEP))
                        .saturating_add(z.area().saturating_mul(rc.saturating_add(cost::FILTER_PUT)));
                }
            }
            K_MERGE => {
                // 行ごとに入力ごとの読み手を作り、画素ごとに読んで重ね、丸めて置く
                let mut per = cost::FILTER_PUT;
                for &j in ins {
                    per = per.saturating_add(input_cost(prims, Some(j), i, p.linear)).saturating_add(cost::MERGE_PIXEL);
                }
                let row = cost::OP_STEP.saturating_add(
                    (ins.len() as u64).saturating_mul(cost::FILTER_READER.saturating_add(cost::OP_STEP)),
                );
                total =
                    total.saturating_add(z.height().saturating_mul(row)).saturating_add(z.area().saturating_mul(per));
            }
            _ => {}
        }
    }
    // 最後の写し（sRGB に戻して 1 度だけ丸める。局所の面は 4 画素を読んで双線形で混ぜる）
    let out = fin.out;
    if let Some(l) = prims.last()
        && !out.is_empty()
    {
        let per = match fin.inv {
            Some(_) => local_copy_cost(l.vlinear),
            None => read_cost(l.vbase, l.vlinear, 0),
        };
        total = total
            .saturating_add(cost::FILTER_READER)
            .saturating_add(out.height().saturating_mul(cost::OP_STEP))
            .saturating_add(out.area().saturating_mul(per.saturating_add(cost::FILTER_PUT)));
    }
    total
}

// ---------------------------------------------------------------------------------------------------------------------
// 求める

/// 描く段の置き場：中身の層（乗算済みの sRGB の RGBA8。矩形 `src_b`）・区画（`slot_bytes` ずつ）・行の置き場（2 本）。
pub(crate) struct Bufs<'a> {
    pub(crate) src: &'a [u8],
    pub(crate) src_b: PixelBox,
    pub(crate) slots: &'a mut [u8],
    pub(crate) slot_bytes: usize,
    pub(crate) rows: &'a mut [u64],
}

/// 最後の写しの描く先（下の層。まだ透明）：画素・1 行のバイト・左上の画素・矩形。
pub(crate) struct Target<'a> {
    pub(crate) data: &'a mut [u8],
    pub(crate) stride: usize,
    pub(crate) b: PixelBox,
}

/// 読む区画（書く区画 `skip` を除いて分けたもの）。
struct SlotView<'a> {
    lo: &'a [u8],
    hi: &'a [u8],
    skip: u32,
    sb: usize,
}

impl<'a> SlotView<'a> {
    fn slot(&self, s: u32) -> &'a [u8] {
        let sb = self.sb;
        if s < self.skip {
            let at = (s as usize).saturating_mul(sb);
            self.lo.get(at..at.saturating_add(sb)).unwrap_or(&[])
        } else if s > self.skip && s != NO_SLOT {
            let at = (s.saturating_sub(self.skip).saturating_sub(1) as usize).saturating_mul(sb);
            self.hi.get(at..at.saturating_add(sb)).unwrap_or(&[])
        } else {
            &[]
        }
    }
}

/// 区画 `s` を書く口に分ける（読む区画と、書く区画）。
fn split_slots(slots: &mut [u8], s: u32, sb: usize) -> (SlotView<'_>, &mut [u8]) {
    if s == NO_SLOT {
        return (SlotView { lo: slots, hi: &[], skip: NO_SLOT, sb }, &mut []);
    }
    let at = (s as usize).saturating_mul(sb);
    let (lo, rest) = slots.split_at_mut_checked(at.min(slots.len())).unwrap_or((&mut [], &mut []));
    let (mid, hi) = rest.split_at_mut_checked(sb.min(rest.len())).unwrap_or((&mut [], &mut []));
    (SlotView { lo, hi, skip: s, sb }, mid)
}

/// sRGB → linearRGB（0〜1）。
fn s2l(u: f64) -> f64 {
    if u <= 0.04045 { u / 12.92 } else { crate::math::pow((u + 0.055) / 1.055, 2.4) }
}

/// linearRGB → sRGB（0〜1）。
fn l2s(u: f64) -> f64 {
    if u <= 0.003_130_8 { u * 12.92 } else { 1.055 * crate::math::pow(u, 1.0 / 2.4) - 0.055 }
}

/// 色の空間の直し（0：なし・1：sRGB → linear・2：linear → sRGB）。
fn convert(u: f64, k: u8) -> f64 {
    match k {
        1 => s2l(u),
        2 => l2s(u),
        _ => u,
    }
}

/// f64 の 0〜255 を 0〜`hi` の整数に丸める（四捨五入）。
fn round8(v: f64, hi: u8) -> u8 {
    // NaN は 0（`math::clamp` は NaN を上の端にする。D2b1 の 1 回目のレビュー）
    if v.is_nan() {
        return 0;
    }
    crate::math::clamp(v.round(), 0.0, f64::from(hi)) as u8
}

/// 遅れた値を読み手の色の空間で読む口。
struct Reader<'a> {
    base: u8,
    conv: u8,
    shift: [i64; 2],
    crop: PixelBox,
    /// 置いた画素（中身の層か区画）とその矩形
    buf: &'a [u8],
    rect: PixelBox,
    /// 決まった色の読み手の空間の乗算済み（8 ビットと f64）
    c8: [u8; 4],
    cf: [f64; 4],
}

impl<'a> Reader<'a> {
    /// 遅れた値 `v`（[`value_in`] か [`own_value`]）を、読み手の空間 `linear` で読む口。
    fn new(
        prims: &[PlanPrim],
        work: &[Work],
        v: Val,
        linear: u8,
        src: (&'a [u8], PixelBox),
        slots: &SlotView<'a>,
    ) -> Reader<'a> {
        let (base, vlin, vsrc, shift, crop) = v;
        let conv = if vlin == linear {
            0
        } else if linear != 0 {
            1
        } else {
            2
        };
        let mut r = Reader {
            base,
            conv: if base == V_SOURCE || base == V_SLOT { conv } else { 0 },
            shift,
            crop,
            buf: &[],
            rect: PixelBox::EMPTY,
            c8: [0; 4],
            cf: [0.0; 4],
        };
        match base {
            V_SOURCE | V_ALPHA => {
                r.buf = src.0;
                r.rect = src.1;
            }
            V_SLOT => {
                if let (Some(p), Some(w)) = (prims.get(vsrc as usize), work.get(vsrc as usize)) {
                    r.buf = slots.slot(p.slot);
                    r.rect = w.zone;
                }
            }
            V_CONST => {
                // 決まった色（sRGB の 0〜255 と α）を読み手の空間の乗算済みにする（同じ空間なら c·α。feFlood は値を失わない）
                let c = prims.get(vsrc as usize).map_or([0.0; 4], |p| p.color);
                let a = crate::math::clamp(c[3], 0.0, 1.0);
                let a255 = a * 255.0;
                let a8 = round8(a255, 255);
                for k in 0..3usize {
                    let v = c.get(k).copied().unwrap_or(0.0);
                    let f = if linear != 0 { s2l(v / 255.0) * a * 255.0 } else { v * a };
                    if let (Some(x), Some(y)) = (r.cf.get_mut(k), r.c8.get_mut(k)) {
                        *x = f;
                        *y = round8(f, a8);
                    }
                }
                r.cf[3] = a255;
                r.c8[3] = a8;
            }
            _ => {}
        }
        r
    }

    /// 1 画素の 1 読みの手間（[`read_cost`] と同じ）。
    fn cost(&self) -> u64 {
        if self.conv != 0 { cost::FILTER_CONVERT } else { cost::FILTER_COPY }
    }

    /// 置いた画素（乗算済み 8 ビット。元の空間）。切る矩形・置いた矩形の外は透明。
    fn stored(&self, x: i64, y: i64) -> [u8; 4] {
        if !holds(&self.crop, x, y) {
            return [0; 4];
        }
        let (qx, qy) = (x.saturating_sub(self.shift[0]), y.saturating_sub(self.shift[1]));
        if !holds(&self.rect, qx, qy) {
            return [0; 4];
        }
        let w = self.rect.width() as usize;
        let at = (qy.saturating_sub(self.rect.y0) as usize)
            .saturating_mul(w)
            .saturating_add(qx.saturating_sub(self.rect.x0) as usize)
            .saturating_mul(4);
        let mut v = [0u8; 4];
        if let Some(s) = self.buf.get(at..at.saturating_add(4)) {
            for (o, x) in v.iter_mut().zip(s) {
                *o = *x;
            }
        }
        v
    }

    /// 読み手の空間の乗算済み 8 ビット（1 度だけ丸める。ADR-198 (1)(c)）。
    fn q8(&self, x: i64, y: i64) -> [u8; 4] {
        match self.base {
            V_CONST => {
                if holds(&self.crop, x, y) {
                    self.c8
                } else {
                    [0; 4]
                }
            }
            V_ALPHA => {
                let s = self.stored(x, y);
                [0, 0, 0, s[3]]
            }
            V_SOURCE | V_SLOT => {
                let s = self.stored(x, y);
                let a = s[3];
                if self.conv == 0 || a == 0 {
                    return [s[0].min(a), s[1].min(a), s[2].min(a), a];
                }
                let al = f64::from(a) / 255.0;
                let mut o = [0u8, 0, 0, a];
                for k in 0..3usize {
                    let c = f64::from(s.get(k).copied().unwrap_or(0));
                    let u = crate::math::min(c * 255.0 / f64::from(a), 255.0) / 255.0;
                    if let Some(x) = o.get_mut(k) {
                        *x = round8(convert(u, self.conv) * al * 255.0, a);
                    }
                }
                o
            }
            _ => [0; 4],
        }
    }

    /// 読み手の空間の乗算済み f64（0〜255。feMerge の 2 つ目からの入力。ADR-198 (1)(c)）。
    fn pf(&self, x: i64, y: i64) -> [f64; 4] {
        match self.base {
            V_CONST => {
                if holds(&self.crop, x, y) {
                    self.cf
                } else {
                    [0.0; 4]
                }
            }
            V_ALPHA => {
                let s = self.stored(x, y);
                [0.0, 0.0, 0.0, f64::from(s[3]) / 255.0 * 255.0]
            }
            V_SOURCE | V_SLOT => {
                let s = self.stored(x, y);
                let a = s[3];
                if a == 0 {
                    return [0.0; 4];
                }
                let al = f64::from(a) / 255.0;
                let mut o = [0.0, 0.0, 0.0, al * 255.0];
                for k in 0..3usize {
                    let c = f64::from(s.get(k).copied().unwrap_or(0));
                    let u = crate::math::min(c * 255.0 / f64::from(a), 255.0) / 255.0;
                    if let Some(x) = o.get_mut(k) {
                        *x = convert(u, self.conv) * al * 255.0;
                    }
                }
                o
            }
            _ => [0.0; 4],
        }
    }
}

/// 1 画素を乗算済みの RGBA8 の置き場（矩形 `b`）に書く。
fn put(data: &mut [u8], b: &PixelBox, stride: usize, x: i64, y: i64, v: [u8; 4]) {
    if !holds(b, x, y) {
        return;
    }
    let at = (y.saturating_sub(b.y0) as usize)
        .saturating_mul(stride)
        .saturating_add((x.saturating_sub(b.x0) as usize).saturating_mul(4));
    if let Some(d) = data.get_mut(at..at.saturating_add(4)) {
        for (o, s) in d.iter_mut().zip(v) {
            *o = s;
        }
    }
}

/// 3 つの箱の整数の和 `t`（幅の積 `prod`・箱の幅 `d`）を 1 度だけ丸める（ADR-198 (2)）。
fn box_round(t: u64, prod: u64, d: u32) -> u64 {
    if d < EXACT_FROM {
        let mul = (1u64 << 33).checked_div(prod).unwrap_or(0).saturating_add(1) / 2;
        t.saturating_mul(mul).saturating_add(1u64 << 31).checked_shr(32).unwrap_or(0)
    } else {
        t.saturating_mul(2).saturating_add(prod).checked_div(prod.saturating_mul(2)).unwrap_or(0)
    }
}

/// 1 本の行（列）のぼかし：位置 `from..to` の出る画素を、`read(位置)` で読む入る画素から 3 つの箱の走る和で求めて `out(位置, 値)`
/// に渡す。行の置き場は 2 本（`rows` の前半と後半）。払いは [`blur_line_work`] の内。
#[allow(clippy::too_many_arguments, reason = "読む口・書く口・行の置き場を分けて渡す")]
fn blur_line(
    read: &dyn Fn(i64) -> [u8; 4],
    from: i64,
    to: i64,
    d: u32,
    rc: u64,
    rows: &mut [u64],
    out: &mut dyn FnMut(i64, [u8; 4]),
    budget: &Budget<'_>,
) -> Result<(), Error> {
    budget.spend(cost::OP_STEP)?;
    let r = reach(d);
    let n_out = usize::try_from(to.saturating_sub(from)).unwrap_or(0);
    let n_in = n_out.saturating_add(usize::try_from(r.saturating_mul(2)).unwrap_or(0));
    let half = rows.len() / 2;
    if n_out == 0 {
        return Ok(());
    }
    if n_in.saturating_mul(4) > half {
        // 行の置き場は範囲の見積もりが同じ式で数えた（足りなければ数え違い：黙って違う絵にしない）
        return Err(budget.too_large());
    }
    let (a, b) = rows.split_at_mut_checked(half).unwrap_or((&mut [], &mut []));
    let left = from.saturating_sub(r);
    // 払い：読むのは 1 つ `rc`、3 回の和は窓を作る分も含めて 1 歩 `BLUR_SUM / 3`（各回の歩みは入る数 + 1 以下で、3 回の和は
    // 入る数の 3 倍以下。どの塊も払ってから回る：D2a の 2 回目のレビューの中）
    let mut pay = Payer::new(budget, n_in as u64, rc);
    for k in 0..n_in {
        pay.step()?;
        let v = read(left.saturating_add(k as i64));
        let at = k.saturating_mul(4);
        if let Some(s) = a.get_mut(at..at.saturating_add(4)) {
            for (o, c) in s.iter_mut().zip(v) {
                *o = u64::from(c);
            }
        }
    }
    let widths: [u32; 3] = if d % 2 == 1 { [d, d, d] } else { [d, d, d.saturating_add(1)] };
    let mut prod = 1u64;
    let mut n = n_in;
    let (mut cur, mut nxt) = (a, b);
    for &w in &widths {
        prod = prod.saturating_mul(u64::from(w));
        let w = w as usize;
        let m = n.saturating_sub(w.saturating_sub(1));
        let mut pay = Payer::new(budget, w.saturating_add(m) as u64, cost::BLUR_SUM / 3);
        let mut acc = [0u64; 4];
        for k in 0..w {
            pay.step()?;
            for (c, s) in acc.iter_mut().enumerate() {
                *s = s.saturating_add(cur.get(k.saturating_mul(4).saturating_add(c)).copied().unwrap_or(0));
            }
        }
        for j in 0..m {
            pay.step()?;
            if j > 0 {
                for (c, s) in acc.iter_mut().enumerate() {
                    let add = cur.get(j.saturating_add(w).saturating_sub(1).saturating_mul(4).saturating_add(c));
                    let sub = cur.get(j.saturating_sub(1).saturating_mul(4).saturating_add(c));
                    *s = s.saturating_add(add.copied().unwrap_or(0)).saturating_sub(sub.copied().unwrap_or(0));
                }
            }
            let at = j.saturating_mul(4);
            if let Some(o) = nxt.get_mut(at..at.saturating_add(4)) {
                for (x, s) in o.iter_mut().zip(acc) {
                    *x = s;
                }
            }
        }
        n = m;
        core::mem::swap(&mut cur, &mut nxt);
    }
    // 丸めて渡す（3 回の後の和は `cur`）
    let mut pay = Payer::new(budget, n_out as u64, cost::BLUR_OUT);
    for j in 0..n_out.min(n) {
        pay.step()?;
        let at = j.saturating_mul(4);
        let mut v = [0u8; 4];
        for (c, o) in v.iter_mut().enumerate() {
            let t = cur.get(at.saturating_add(c)).copied().unwrap_or(0);
            *o = u8::try_from(box_round(t, prod, d).min(255)).unwrap_or(u8::MAX);
        }
        let a = v[3];
        for c in v.iter_mut().take(3) {
            *c = (*c).min(a);
        }
        out(from.saturating_add(j as i64), v);
    }
    Ok(())
}

/// プリミティブを順に求め（区域 `work` の内だけ）、最後の値を sRGB に戻して下の層 `t` に写す（`t` の矩形 ∩ 最後の写しの
/// 矩形 `fin`）。払いは [`work_of`] の内。
pub(crate) fn execute(
    prims: &[PlanPrim],
    inputs: &[u32],
    work: &[Work],
    bufs: Bufs<'_>,
    (t, fin): (Target<'_>, Final),
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Bufs { src, src_b, slots, slot_bytes: sb, rows } = bufs;
    let srcv = (src, src_b);
    for (i, (p, w)) in prims.iter().zip(work).enumerate() {
        budget.spend(cost::OP_STEP)?;
        let z = w.zone;
        if z.is_empty() || !matches!(p.kind, K_BLUR | K_MERGE) {
            continue;
        }
        let ins = inputs_of(p, inputs);
        let first = value_in(prims, ins.first().copied(), i);
        if p.kind == K_MERGE {
            let (view, out) = split_slots(slots, p.slot, sb);
            let stride = (z.width() as usize).saturating_mul(4);
            let width = z.width() as usize;
            for y in z.y0..z.y1 {
                budget.spend(cost::OP_STEP)?;
                // 1 つ目は 8 ビットに置き、2 つ目からは f64 で重ねる（ADR-198 (1)(c)）
                for (n, &j) in ins.iter().enumerate() {
                    budget.spend(cost::FILTER_READER.saturating_add(cost::OP_STEP))?;
                    let rd = Reader::new(prims, work, value_in(prims, Some(j), i), p.linear, srcv, &view);
                    let mut pay = Payer::new(budget, width as u64, rd.cost().saturating_add(cost::MERGE_PIXEL));
                    for (k, x) in (z.x0..z.x1).enumerate() {
                        pay.step()?;
                        let at = k.saturating_mul(4);
                        let Some(acc) = rows.get_mut(at..at.saturating_add(4)) else { continue };
                        if n == 0 {
                            let v = rd.q8(x, y);
                            for (o, c) in acc.iter_mut().zip(v) {
                                *o = f64::from(c).to_bits();
                            }
                        } else {
                            let s = rd.pf(x, y);
                            let keep = 1.0 - s[3] / 255.0;
                            for (o, c) in acc.iter_mut().zip(s) {
                                *o = (c + f64::from_bits(*o) * keep).to_bits();
                            }
                        }
                    }
                }
                let mut pay = Payer::new(budget, width as u64, cost::FILTER_PUT);
                for (k, x) in (z.x0..z.x1).enumerate() {
                    pay.step()?;
                    let at = k.saturating_mul(4);
                    let Some(acc) = rows.get(at..at.saturating_add(4)) else { continue };
                    let f = |c: usize| f64::from_bits(acc.get(c).copied().unwrap_or(0));
                    let a = round8(f(3), 255);
                    let v = [round8(f(0), a), round8(f(1), a), round8(f(2), a), a];
                    put(out, &z, stride, x, y, v);
                }
            }
            continue;
        }
        // ぼかし（ADR-198 (2)）：x を先、y を後。片方の軸だけなら中の段はない
        let (ax, ay) = (p.d[0] > 1, p.d[1] > 1);
        if ax && ay {
            let m = w.mid;
            {
                let (view, out) = split_slots(slots, p.mid_slot, sb);
                let rd = Reader::new(prims, work, first, p.linear, srcv, &view);
                budget.spend(cost::FILTER_READER)?;
                let stride = (m.width() as usize).saturating_mul(4);
                for y in m.y0..m.y1 {
                    let read = |x: i64| rd.q8(x, y);
                    let mut o = |x: i64, v: [u8; 4]| put(out, &m, stride, x, y, v);
                    blur_line(&read, m.x0, m.x1, p.d[0], rd.cost(), rows, &mut o, budget)?;
                }
            }
            let (view, out) = split_slots(slots, p.slot, sb);
            budget.spend(cost::FILTER_READER)?;
            let mid = view.slot(p.mid_slot);
            let mid_rd =
                Reader { base: V_SLOT, conv: 0, shift: [0; 2], crop: m, buf: mid, rect: m, c8: [0; 4], cf: [0.0; 4] };
            let stride = (z.width() as usize).saturating_mul(4);
            for x in z.x0..z.x1 {
                let read = |y: i64| mid_rd.q8(x, y);
                let mut o = |y: i64, v: [u8; 4]| put(out, &z, stride, x, y, v);
                blur_line(&read, z.y0, z.y1, p.d[1], cost::FILTER_COPY, rows, &mut o, budget)?;
            }
            continue;
        }
        let (view, out) = split_slots(slots, p.slot, sb);
        let rd = Reader::new(prims, work, first, p.linear, srcv, &view);
        budget.spend(cost::FILTER_READER)?;
        let stride = (z.width() as usize).saturating_mul(4);
        if ax {
            for y in z.y0..z.y1 {
                let read = |x: i64| rd.q8(x, y);
                let mut o = |x: i64, v: [u8; 4]| put(out, &z, stride, x, y, v);
                blur_line(&read, z.x0, z.x1, p.d[0], rd.cost(), rows, &mut o, budget)?;
            }
        } else if ay {
            for x in z.x0..z.x1 {
                let read = |y: i64| rd.q8(x, y);
                let mut o = |y: i64, v: [u8; 4]| put(out, &z, stride, x, y, v);
                blur_line(&read, z.y0, z.y1, p.d[1], rd.cost(), rows, &mut o, budget)?;
            }
        } else {
            // σ > 0 で両方の箱が 1 以下：入力を 8 ビットに読むだけ（ADR-198 (1)(c)）
            for y in z.y0..z.y1 {
                budget.spend(cost::OP_STEP)?;
                let mut pay = Payer::new(budget, z.width(), rd.cost().saturating_add(cost::FILTER_PUT));
                for x in z.x0..z.x1 {
                    pay.step()?;
                    put(out, &z, stride, x, y, rd.q8(x, y));
                }
            }
        }
    }
    // 最後の写し（sRGB の乗算済み 8 ビットに 1 度だけ丸める。下の層はまだ透明。ADR-198 (1)(d)）
    let Some(last) = prims.len().checked_sub(1) else { return Ok(()) };
    let out = meet(fin.out, t.b);
    if out.is_empty() {
        return Ok(());
    }
    let (view, _) = split_slots(slots, NO_SLOT, sb);
    // 局所の面は最後の値を置いた空間のまま読む（混ぜてから sRGB に戻す）、格子は sRGB で読む
    let v = own_value(prims, last);
    let vlin = v.1;
    let rd = Reader::new(prims, work, v, if fin.inv.is_some() { vlin } else { 0 }, srcv, &view);
    budget.spend(cost::FILTER_READER)?;
    let Some(inv) = fin.inv else {
        for y in out.y0..out.y1 {
            budget.spend(cost::OP_STEP)?;
            let mut pay = Payer::new(budget, out.width(), rd.cost().saturating_add(cost::FILTER_PUT));
            for x in out.x0..out.x1 {
                pay.step()?;
                put(t.data, &t.b, t.stride, x, y, rd.q8(x, y));
            }
        }
        return Ok(());
    };
    // 局所の面：最後の区域の外は透明として 4 画素を読み、双線形で混ぜる（M4 の単位 D2b。ADR-198 (4)(a)）
    let zone = work.get(last).map_or(PixelBox::EMPTY, |w| w.zone);
    let per = local_copy_cost(vlin).saturating_add(cost::FILTER_PUT);
    for y in out.y0..out.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, out.width(), per);
        for x in out.x0..out.x1 {
            pay.step()?;
            put(t.data, &t.b, t.stride, x, y, bilinear(&rd, vlin != 0, &zone, &inv, x, y));
        }
    }
    Ok(())
}

/// 局所の面の最後の写しの画素 (x, y)：中心を `inv` で局所へ写した点 q の 4 画素（[⌊q − 0.5⌋, ⌊q − 0.5⌋ + 1]。区域 `zone` の外は
/// 透明）の、最後の値を置いた空間（`rd` の空間。`lin` なら linearRGB）の乗算済み 8 ビットを、重み (1−fx)(1−fy)・fx(1−fy)・
/// (1−fx)fy・fx·fy で f64 のまま決めた順に足す。linearRGB なら乗算を外して sRGB に戻し、混ぜた α を掛ける。1 度だけ丸める
/// （α を先に丸め、色は α で頭打ち）。混ぜる空間は Chrome と同じ（区画に置いた値は置いた空間で混ぜてから戻す：linearRGB の
/// feMerge の白と黒の縁が Chrome と同じ。SourceGraphic・feFlood を通した値は sRGB のまま混ぜる。D2b1 の 3 回目のレビュー）。
/// 値は画素の位置と局所の値だけで決まる（範囲の一致）。
fn bilinear(rd: &Reader<'_>, lin: bool, zone: &PixelBox, inv: &Transform, x: i64, y: i64) -> [u8; 4] {
    let q = inv.apply(crate::geom::Point { x: x as f64 + 0.5, y: y as f64 + 0.5 });
    // 写した点が有限でなければ 4 画素はどの区域よりも外（透明。極端な斜め：D2b1 の 1 回目のレビュー）
    if !(q.x.is_finite() && q.y.is_finite()) {
        return [0; 4];
    }
    let (u, v) = (q.x - 0.5, q.y - 0.5);
    let (fu, fv) = (u.floor(), v.floor());
    let (fx, fy) = (u - fu, v - fv);
    let (i0, j0) = (fu as i64, fv as i64);
    let (i1, j1) = (i0.saturating_add(1), j0.saturating_add(1));
    // 4 画素は置いた空間の乗算済み 8 ビット（feFlood の決まった色も丸めた値：丸めない値だと α × 255 が x.5 ちょうどの所で
    // 重みの和の ulp の揺れが平らな所に ±1 の斑を出す。格子の道と同じ値。D2b1 の 4 回目のレビュー）
    let read = |i: i64, j: i64| {
        if holds(zone, i, j) { rd.q8(i, j).map(f64::from) } else { [0.0; 4] }
    };
    let taps = [
        ((1.0 - fx) * (1.0 - fy), read(i0, j0)),
        (fx * (1.0 - fy), read(i1, j0)),
        ((1.0 - fx) * fy, read(i0, j1)),
        (fx * fy, read(i1, j1)),
    ];
    let mut acc = [0.0f64; 4];
    for (w, p) in taps {
        for (o, c) in acc.iter_mut().zip(p) {
            *o += w * c;
        }
    }
    let a = round8(acc[3], 255);
    if !lin {
        return [round8(acc[0], a), round8(acc[1], a), round8(acc[2], a), a];
    }
    if a == 0 || acc[3].is_nan() || acc[3] <= 0.0 {
        return [0; 4];
    }
    let mut o = [0u8, 0, 0, a];
    for (k, x) in o.iter_mut().take(3).enumerate() {
        let u = crate::math::min(acc.get(k).copied().unwrap_or(0.0) / acc[3], 1.0);
        *x = round8(l2s(u) * acc[3], a);
    }
    o
}

#[cfg(test)]
mod tests;
