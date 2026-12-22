//! feConvolveMatrix（M4 の単位 E2b。ADR-213。照らしは共有のメモの m4-unitE2-design-notes.md）：Chrome 158 の出力に合わせた
//! f32 の道。
//!
//! - 形（[`shape`]。幾何が木の数から決める）：order は 1 未満・壊れた文法なら 3 × 3、target は書かなければ ⌊order/2⌋・書いて
//!   読めなければ 0。核の数が order の積と違う・面積が [`CONV_AREA`] を超える・target が範囲の外なら透明
//! - 核（[`build`]。計画の FE が計画の表に作る）：数は f32 で読んだ値。既定の divisor は文書の順の f32 の和（0 なら 1）、
//!   gain = f32(1/divisor)。面積が [`CONV_QUANT`] 以上の核は最小〜最大の間を 8 ビットに量子化して戻す。走査の順（文書の順の
//!   逆）に並べる
//! - 1 画素（[`pixel`]）：入りの行を上から、画素を左から、成分ごとに `acc = f32(acc + f32(k·c))`（積と和を別々に丸める。
//!   積和を畳まない）。c は自分の色の空間の乗算済み 8 ビットの `f32(v·f32(1/255))`（preserveAlpha は乗算を外した
//!   `f32(f32(v·f32(1/255)) / f32(a·f32(1/255)))`）。`r = f32(f32(acc·gain) + bias)` を 0〜1（色は 0〜α）に切り、
//!   `f32(r·255)` を偶数への丸めで 8 ビットに置く
//! - 決まった色の入り（[`pixel_wide`]）：sRGB の読み手が、読む箱の全体が決まった色の箱に収まる形で決まった色（feFlood）を
//!   読むときは、Chrome と同じく、8 ビットに丸めない乗算済み f32 の色（`f32(f32(色/255)·f32(不透明度))`）に同じ式の核を
//!   当てる（丸めるかは計画の段が決める：[`PlanPrim::flat`]。決まりは `filter` の `conv_flat`。ADR-213 (2)(e)）
//! - 端（[`edge`]）：duplicate・wrap は読む位置（preserveAlpha の中心も）を端の矩形（自分の部分領域 ∩ filter の領域を
//!   内へ丸めた整数の箱：[`PlanPrim::tile`]）へ寄せる・折り返す。出る箱は外へ丸めた部分領域のままなので、端数の縁の画素も
//!   端の矩形の中の値で埋まる。端の矩形が空なら、入りをどこも透明として読む（preserveAlpha でない正の bias だけが部分領域を
//!   塗る）。none はそのまま読む
//!
//! NaN・∞ を作らない：核の絶対値の和・量子化した核の絶対値の和 × |gain|・|bias| が [`CONV_BOUND`] を超えるか、divisor が
//! 非正規数なら核を作らず、プリミティブを透明に描く（Chrome は f32 のまま求める：境の外では ∞・NaN の成り行きの絵にも
//! なる。ADR-213 (4)）。

use super::PlanPrim;
use super::color::{INV255, Px, to8};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;
use crate::raster::PixelBox;
use crate::tree::Tree;
use crate::tree::filter::{P_CONVOLVE, Prim, slot, slots};

/// 核の面積（orderX × orderY）の上限（これを超えたら透明。版に入る定数。Chrome 158 と同じ）。
pub(crate) const CONV_AREA: u32 = 256;

/// 核を 8 ビットに量子化する面積の境（これ以上。版に入る定数。Chrome 158 と同じ）。
pub(crate) const CONV_QUANT: usize = 28;

/// 核・gain・bias の大きさの上限（2¹¹⁸ ≈ 3.3 × 10³⁵。版に入る定数）：これを超えうる値は f32 の和と積があふれうるので、
/// プリミティブを透明にする。境の内では、[`build`] と [`pixel`] のどの f32 の値も有限：
/// - 核の値は絶対値の和（≤ 境）を超えず、量子化の `(k − lo)·255` は 2 · 境 · 255 < 2¹²⁷
/// - 入りの成分 c は 0〜1（preserveAlpha の乗算を外した値は、乗算済みとして正しくない入りでも 255 まで）なので、積と部分和は
///   255 · 境 < 2¹²⁶、gain を掛けた値も 255 · 境 < 2¹²⁶（量子化した核の絶対値の和 × |gain| ≤ 境）、bias（≤ 境）を足しても
///   2¹²⁷ 未満。f32 の最大はほぼ 2¹²⁸
const CONV_BOUND: f64 = 332_306_998_946_228_968_225_951_765_070_086_144.0;

/// 端のモード（[`PlanPrim::edge`]。木の言葉の順：duplicate・wrap・none）。
pub(crate) const EDGE_DUPLICATE: u8 = 0;
pub(crate) const EDGE_WRAP: u8 = 1;

/// 核を作れなかったプリミティブの [`PlanPrim::aux`]（計画の表の外：透明に描く）。
pub(crate) const CONV_VOID: u32 = u32::MAX;

/// 計画の表の 1 つの核の頭の欄の数（gain・bias。そのあとに走査の順の核が続く）。
pub(crate) const CONV_HEAD: usize = 2;

/// 絶対値（f64。NaN は来ない）。
fn abs64(v: f64) -> f64 {
    if v < 0.0 { -v } else { v }
}

/// 欄 `s` のビット。
fn bit(s: usize) -> u32 {
    u32::try_from(s).ok().and_then(|s| 1u32.checked_shl(s)).unwrap_or(0)
}

/// 木のプリミティブ `p`（feConvolveMatrix。数は `nums`）の形：orderX・orderY・targetX・targetY（透明に描くなら None）。
/// Chrome 158 と同じ決め（ADR-213 (1)）：
/// - order：読めないか、どちらかが 1 未満なら 3 × 3（読む段は f32 の積み方で読んで 0 の向きに切り捨てる）
/// - 面積が [`CONV_AREA`] を超える・核の数が面積と違う（核がない・読めない・空も）なら透明
/// - target：書かなければ ⌊order/2⌋。書いて読めなければ 0（読む段が既定の 0 のままにする）。範囲の外（負・order 以上）は透明
pub(crate) fn shape(p: &Prim, nums: &[f64]) -> Option<[u32; 4]> {
    let num = |s: usize| nums.get(s).copied().unwrap_or(0.0);
    let (mut ox, mut oy) = (num(slot::CONV_ORDER), num(slot::CONV_ORDER.saturating_add(1)));
    if p.bad & bit(slot::CONV_ORDER) != 0 || !(ox >= 1.0 && oy >= 1.0) {
        (ox, oy) = (3.0, 3.0);
    }
    // order は i32 に入る整数：積は f64 で正確に比べられる
    let area = ox * oy;
    if area > f64::from(CONV_AREA) {
        return None;
    }
    if p.bad & bit(slot::CONV_KERNEL_LEN) != 0 || num(slot::CONV_KERNEL_LEN) != area {
        return None;
    }
    let (ox, oy) = (ox as u32, oy as u32);
    let target = |s: usize, o: u32| -> Option<u32> {
        if p.set & bit(s) == 0 {
            return Some(o / 2);
        }
        let v = num(s);
        (v >= 0.0 && v < f64::from(o)).then_some(v as u32)
    };
    let tx = target(slot::CONV_TARGET, ox)?;
    let ty = target(slot::CONV_TARGET.saturating_add(1), oy)?;
    Some([ox, oy, tx, ty])
}

/// 木のプリミティブ `p` の bias（f32 で読んだ値。読めなければ既定の 0 のまま）。
pub(crate) fn bias_of(nums: &[f64]) -> f64 {
    nums.get(slot::CONV_BIAS).copied().unwrap_or(0.0)
}

/// 核 1 つ（面積 `n`）を作る手間の上限（[`build`] が払う分の和：決まった分・値ごとの確かめと量子化・表に積む分）。
pub(crate) const fn build_work(n: u64) -> u64 {
    cost::OP_STEP
        .saturating_mul(4)
        .saturating_add(n.saturating_mul(cost::CONV_BUILD))
        .saturating_add(n.saturating_add(CONV_HEAD as u64).saturating_mul(super::push_cost(4)))
}

/// 木のプリミティブ `tp`（feConvolveMatrix。[`shape`] が形を決めたもの：核の数は `n`）の核を、計画の表 `out` に足す
/// （gain・bias のあとに、走査の順（入りの行を上から、画素を左から：文書の順の逆）の核を `n` 個）。あふれうる大きさの
/// 値なら何も足さずに `false`（透明に描く）。[`build_work`] の内を払う。
pub(crate) fn build(
    tree: &Tree,
    tp: u32,
    n: usize,
    out: &mut MVec<'_, f32>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    budget.spend(cost::OP_STEP.saturating_mul(4).saturating_add((n as u64).saturating_mul(cost::CONV_BUILD)))?;
    let Some(p) = tree.prims.as_slice().get(tp as usize) else { return Ok(false) };
    let s = p.nums[0] as usize;
    let nums = tree.prim_nums.as_slice().get(s..s.saturating_add(p.nums[1] as usize)).unwrap_or(&[]);
    let first = slots(P_CONVOLVE);
    let Some(k) = nums.get(first..first.saturating_add(n)).filter(|k| !k.is_empty()) else { return Ok(false) };
    // 読む段が f32 で読んだ値（f32 で表せる有限の値）
    let bias = bias_of(nums) as f32;
    // 和があふれない大きさか（部分和の絶対値は絶対値の和を超えない）
    let mut total = 0.0f64;
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let mut sum = 0.0f32;
    for &v in k {
        let v = v as f32;
        total += abs64(f64::from(v));
        if total > CONV_BOUND {
            return Ok(false);
        }
        // 既定の divisor：文書の順の f32 の和
        sum += v;
        if v < lo {
            lo = v;
        }
        if v > hi {
            hi = v;
        }
    }
    if abs64(f64::from(bias)) > CONV_BOUND {
        return Ok(false);
    }
    // divisor：書いて読めなければ 1。0（−0 も）・書かなければ既定（和。0 なら 1）
    let written = nums.get(slot::CONV_DIVISOR).copied().unwrap_or(0.0) as f32;
    let div = if p.bad & bit(slot::CONV_DIVISOR) != 0 {
        1.0
    } else if written != 0.0 {
        written
    } else if sum != 0.0 {
        sum
    } else {
        1.0
    };
    // 1/divisor が有限か（非正規数の divisor は断る）
    if abs64(f64::from(div)) < f64::from(f32::MIN_POSITIVE) {
        return Ok(false);
    }
    let gain = 1.0f32 / div;
    let span = hi - lo;
    // 量子化した核の大きさを確かめてから表に足す（途中で断っても表を汚さない）
    let quant = |v: f32| -> f32 {
        if n < CONV_QUANT {
            return v;
        }
        // 最小〜最大の間を 8 ビットに量子化して戻す（Chrome 158 の大きな核。どの演算も f32 に 1 度ずつ丸める）
        let t = if span > 0.0 { (((v - lo) * 255.0) / span + 0.5).floor() } else { 0.0 };
        (t * INV255) * span + lo
    };
    let mut after = 0.0f64;
    for &v in k {
        after += abs64(f64::from(quant(v as f32)));
    }
    if after > CONV_BOUND || after * abs64(f64::from(gain)) > CONV_BOUND {
        return Ok(false);
    }
    out.push(gain)?;
    out.push(bias)?;
    for &v in k.iter().rev() {
        out.push(quant(v as f32))?;
    }
    Ok(true)
}

/// 0〜`hi` に切る（NaN は 0）。
fn clamp_to(x: f32, hi: f32) -> f32 {
    if x > 0.0 { if x < hi { x } else { hi } } else { 0.0 }
}

/// 端のモード `mode` で、読む位置 `v` を端の矩形の軸の範囲 `lo..hi` へ写す（duplicate は寄せる、wrap は折り返す、none は
/// そのまま。範囲が空ならそのまま）。
pub(crate) fn edge(v: i64, lo: i64, hi: i64, mode: u8) -> i64 {
    if hi <= lo {
        return v;
    }
    match mode {
        EDGE_DUPLICATE => {
            if v < lo {
                lo
            } else if v >= hi {
                hi.saturating_sub(1)
            } else {
                v
            }
        }
        EDGE_WRAP => super::wrap(v, lo, hi),
        _ => v,
    }
}

/// プリミティブ `p` が端のモードで読む位置を写すか（duplicate・wrap）。
pub(crate) fn bounded(p: &PlanPrim) -> bool {
    p.edge == EDGE_DUPLICATE || p.edge == EDGE_WRAP
}

/// 出力の箱 `b` の窓：核の届きだけ広げた箱（左 targetX・上 targetY・右 orderX − 1 − targetX・下 orderY − 1 − targetY。端の
/// モードを当てる前の読む位置の箱。空は空）。
pub(crate) fn window(p: &PlanPrim, b: PixelBox) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let [ox, oy] = p.d.map(i64::from);
    let [tx, ty] = p.r3.map(i64::from);
    super::norm(PixelBox {
        x0: b.x0.saturating_sub(tx),
        y0: b.y0.saturating_sub(ty),
        x1: b.x1.saturating_add(ox.saturating_sub(1).saturating_sub(tx)),
        y1: b.y1.saturating_add(oy.saturating_sub(1).saturating_sub(ty)),
    })
}

/// プリミティブ `p` が出力の箱 `b`（部分領域の内）のために読む入りの箱：左 targetX・上 targetY・右 orderX − 1 − targetX・
/// 下 orderY − 1 − targetY に広げ、duplicate は軸ごとに端の矩形（[`PlanPrim::tile`]）へ寄せ（矩形の外だけを読む軸は端の
/// 1 列）、wrap は軸ごとに、はみ出せば端の矩形の全体（空は空。端の矩形が空の duplicate・wrap も空）。
pub(crate) fn reads(p: &PlanPrim, b: PixelBox) -> PixelBox {
    if b.is_empty() || (bounded(p) && p.tile.is_empty()) {
        return PixelBox::EMPTY;
    }
    let [ox, oy] = p.d.map(i64::from);
    let [tx, ty] = p.r3.map(i64::from);
    let e = p.tile;
    let axis = |a0: i64, a1: i64, o: i64, t: i64, lo: i64, hi: i64| -> (i64, i64) {
        let (s, f) = (a0.saturating_sub(t), a1.saturating_add(o.saturating_sub(1).saturating_sub(t)));
        match p.edge {
            EDGE_DUPLICATE => {
                (edge(s, lo, hi, EDGE_DUPLICATE), edge(f.saturating_sub(1), lo, hi, EDGE_DUPLICATE).saturating_add(1))
            }
            EDGE_WRAP if s < lo || f > hi => (lo, hi),
            _ => (s, f),
        }
    };
    let (x0, x1) = axis(b.x0, b.x1, ox, tx, e.x0, e.x1);
    let (y0, y1) = axis(b.y0, b.y1, oy, ty, e.y0, e.y1);
    super::norm(PixelBox { x0, y0, x1, y1 })
}

/// 入りの箱 `b` を核の届きの逆だけ広げた箱（左 orderX − 1 − targetX・上 orderY − 1 − targetY・右 targetX・下 targetY。端の
/// モードを当てない。空は空）。
pub(crate) fn fans(p: &PlanPrim, b: PixelBox) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let [ox, oy] = p.d.map(i64::from);
    let [tx, ty] = p.r3.map(i64::from);
    PixelBox {
        x0: b.x0.saturating_sub(ox.saturating_sub(1).saturating_sub(tx)),
        y0: b.y0.saturating_sub(oy.saturating_sub(1).saturating_sub(ty)),
        x1: b.x1.saturating_add(tx),
        y1: b.y1.saturating_add(ty),
    }
}

/// プリミティブ `p` の入りの箱 `b` から、値を持ちうる出力の画素の箱（[`reads`] の逆。部分領域で切る前）：左 orderX − 1 −
/// targetX・上 orderY − 1 − targetY・右 targetX・下 targetY に広げる。duplicate・wrap は端の矩形（[`PlanPrim::tile`]）の内の
/// 入りだけが読まれる（端の矩形が空なら空：入りをどこも透明として読む）：duplicate は、入りが端の矩形の縁の列・行に
/// かかる側を部分領域のその側の端まで広げ（その縁より外の位置を読む画素は、みな縁の列・行へ寄せて読む）、wrap は部分領域の
/// 全体（空は空）。
pub(crate) fn spreads(p: &PlanPrim, b: PixelBox) -> PixelBox {
    let b = if bounded(p) { super::meet(b, p.tile) } else { b };
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    if p.edge == EDGE_WRAP {
        return p.sub;
    }
    let mut out = fans(p, b);
    if p.edge == EDGE_DUPLICATE {
        let e = p.tile;
        if b.x0 <= e.x0 {
            out.x0 = out.x0.min(p.sub.x0);
        }
        if b.x1 >= e.x1 {
            out.x1 = out.x1.max(p.sub.x1);
        }
        if b.y0 <= e.y0 {
            out.y0 = out.y0.min(p.sub.y0);
        }
        if b.y1 >= e.y1 {
            out.y1 = out.y1.max(p.sub.y1);
        }
    }
    out
}

/// 出る画素 1 つの手間（核の面積 `n`。preserveAlpha は入りの画素ごとに割り算 3 つ）：入りの画素ごとの分と、切って丸めて
/// 置く分。見積もり（`work_of`）と描く段の払いが同じ式を呼ぶ。
pub(crate) const fn pixel_work(n: u64, keep: bool) -> u64 {
    let tap = if keep { cost::CONV_TAP_KEEP } else { cost::CONV_TAP };
    n.saturating_mul(tap).saturating_add(cost::CONV_OUT).saturating_add(cost::FILTER_PUT)
}

/// 核 `k`（[`build`] の表の 1 つ分：gain・bias・走査の順の核）を、窓の中の位置 (j, i)（0 ≤ j < orderX・0 ≤ i < orderY。`ox` は
/// orderX）の入りの画素 `read(j, i)`（自分の色の空間の乗算済み f32。端のモードを当てたあと）に当てた、切る前の値
/// （f32(f32(和·gain) + bias)。和は入りの行を上から・画素を左から）。`keep`（preserveAlpha）は色だけを、乗算を外して足す
/// （透明の画素は足さない）。
fn sum(k: &[f32], ox: usize, keep: bool, read: impl Fn(usize, usize) -> Px) -> Px {
    let (gain, bias) = (k.first().copied().unwrap_or(0.0), k.get(1).copied().unwrap_or(0.0));
    let taps = k.get(CONV_HEAD..).unwrap_or(&[]);
    let mut acc = [0.0f32; 4];
    let (mut i, mut j) = (0usize, 0usize);
    for &w in taps {
        let p = read(j, i);
        if keep {
            if p[3] != 0.0 {
                acc[0] += w * (p[0] / p[3]);
                acc[1] += w * (p[1] / p[3]);
                acc[2] += w * (p[2] / p[3]);
            }
        } else {
            acc[0] += w * p[0];
            acc[1] += w * p[1];
            acc[2] += w * p[2];
            acc[3] += w * p[3];
        }
        j = j.saturating_add(1);
        if j >= ox {
            j = 0;
            i = i.saturating_add(1);
        }
    }
    acc.map(|v| v * gain + bias)
}

/// 出る画素 1 つ：核 `k` を、窓の中の位置 (j, i) の入りの画素 `read(j, i)`（自分の色の空間の乗算済み 8 ビット。端のモードを
/// 当てたあと）に当てる（[`sum`]）。`keep`（preserveAlpha）なら `center`（その画素自身の位置の入り。これも端のモードを
/// 当てたあと）の α を保つ。
pub(crate) fn pixel(
    k: &[f32],
    ox: usize,
    keep: bool,
    center: [u8; 4],
    read: impl Fn(usize, usize) -> [u8; 4],
) -> [u8; 4] {
    let r = sum(k, ox, keep, |j, i| read(j, i).map(|v| f32::from(v) * INV255));
    if keep {
        let af = f32::from(center[3]) * INV255;
        [to8(clamp_to(r[0], 1.0) * af), to8(clamp_to(r[1], 1.0) * af), to8(clamp_to(r[2], 1.0) * af), center[3]]
    } else {
        let a = clamp_to(r[3], 1.0);
        [to8(clamp_to(r[0], a)), to8(clamp_to(r[1], a)), to8(clamp_to(r[2], a)), to8(a)]
    }
}

/// [`pixel`] の、入りを 8 ビットに丸めずに読む形（決まった色を読むとき：[`PlanPrim::flat`]）：入りの画素 `read(j, i)` と
/// `center` は自分の色の空間の乗算済み f32（決まった色の箱の外は透明）。Chrome 158 と同じく、決まった色の f32 のまま核を
/// 当てて、最後に 1 度だけ 8 ビットに丸める（preserveAlpha の α は `center` の α を丸めた値）。
pub(crate) fn pixel_wide(k: &[f32], ox: usize, keep: bool, center: Px, read: impl Fn(usize, usize) -> Px) -> [u8; 4] {
    let r = sum(k, ox, keep, read);
    if keep {
        let af = center[3];
        [to8(clamp_to(r[0], 1.0) * af), to8(clamp_to(r[1], 1.0) * af), to8(clamp_to(r[2], 1.0) * af), to8(af)]
    } else {
        let a = clamp_to(r[3], 1.0);
        [to8(clamp_to(r[0], a)), to8(clamp_to(r[1], a)), to8(clamp_to(r[2], a)), to8(a)]
    }
}

#[cfg(test)]
mod tests;
