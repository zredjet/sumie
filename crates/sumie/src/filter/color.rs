//! filter の色の段（M4 の単位 E1a。ADR-207。照らしは共有のメモの m4-unitE1-design-notes.md）：feColorMatrix・
//! feComponentTransfer・CSS の行列の関数の、Chrome 158 の出力に合わせた f32 の道。
//!
//! - 読む：8 ビットの乗算済み (C, A) を a = f32(A·f32(1/255))、c = f32(f32(C·f32(1/255))·f32(1/a)) の乗算しない f32 に（A = 0 は 0）
//! - 段：乗算しない f32 に当て、次の段の前に乗算 f32(c·a) して外し直す（段の間は乗算済みの f32 で渡す）。linearRGB の変換も
//!   1 つの段（libm の f64 の s2l・l2s を f32 の値に当てて f32 に丸める）
//! - 置く：乗算 f32(c·a) し、`to8`（f32(x·255) を偶数への丸めで整数に）
//! - 行列：行ごとに m4 から a・b・g・r の順に f32 の fma で積み、0〜1 に切る
//! - 転送：256 の 8 ビットの表（乗算しない値を `to8` で添字にし、表の値 · f32(1/255)）

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::Plain;
use crate::tree::Tree;
use crate::tree::filter::{
    FUNC_DISCRETE, FUNC_GAMMA, FUNC_LINEAR, FUNC_TABLE, MATRIX_HUE_ROTATE, MATRIX_LUMINANCE_TO_ALPHA, MATRIX_MATRIX,
    MATRIX_SATURATE, P_COLOR_MATRIX, P_COMPONENT_TRANSFER, Prim, slot,
};

/// 色の段の種類（[`ColorOp::kind`]）：行列・表。
pub(crate) const OP_MATRIX: u32 = 0;
pub(crate) const OP_TABLE: u32 = 1;

/// f32(1/255)（0x3b808081）。
pub(crate) const INV255: f32 = 1.0 / 255.0;

/// 恒等の行列。
const IDENTITY: [f32; 20] =
    [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// α だけを残す行列（R・G・B は 0、A はそのまま：SourceAlpha）。
const ALPHA_ONLY: [f32; 20] =
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// 色の段 1 つ（計画の `fcolors`。行列は 4 行 5 列の値、表は R・G・B・A の順に 256 ずつの 8 ビット）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ColorOp {
    pub(crate) mat: [f32; 20],
    pub(crate) table: [u8; 4 * 256],
    /// [`OP_MATRIX`]・[`OP_TABLE`]
    pub(crate) kind: u32,
}

impl Plain for ColorOp {}

/// [`ColorOp`] の大きさ（見積もりが数える）。
pub(crate) const COLOR_OP_BYTES: u64 = size_of::<ColorOp>() as u64;

/// 転送の表 1 本（256 の値を冪 1 つずつで求めて置く）を作る手間。1 本ごとに払う（中止の間隔より小さい）。
const TABLE_WORK: u64 = 256 * (cost::POW + 16);

/// [`ColorOp`] 1 つの決まった手間（行列の cos・sin と、段を写す分）。
const COLOR_OP_BASE: u64 = 4 * cost::POW + cost::copy(COLOR_OP_BYTES);

/// [`ColorOp`] 1 つを作る手間の上限（[`build_op`] が払う分の和）。
pub(crate) const COLOR_OP_WORK: u64 = COLOR_OP_BASE + 4 * TABLE_WORK;

/// 恒等の段（行列）。
pub(crate) const OP_IDENTITY: ColorOp = ColorOp { mat: IDENTITY, table: [0; 4 * 256], kind: OP_MATRIX };

/// 木のプリミティブ `p` の数（[`Tree::prim_nums`] の範囲）。
fn nums_of<'t>(tree: &'t Tree, p: &Prim) -> &'t [f64] {
    let s = p.nums[0] as usize;
    tree.prim_nums.as_slice().get(s..s.saturating_add(p.nums[1] as usize)).unwrap_or(&[])
}

/// 転送の関数のチャンネル `ch` の表の値の並び（決まった欄 24 のあとに、チャンネルの順に続く）。
fn table_values(nums: &[f64], ch: usize) -> &[f64] {
    let len = |k: usize| {
        let v = nums.get(k.saturating_mul(slot::FUNC_STRIDE).saturating_add(slot::FUNC_TABLE_LEN)).copied();
        // 長さは読む段が置いた有限の整数（壊れた並びは 0）
        v.map_or(0, |x| if x > 0.0 { x as usize } else { 0 })
    };
    let mut at = 4usize.saturating_mul(slot::FUNC_STRIDE);
    for k in 0..ch {
        at = at.saturating_add(len(k));
    }
    nums.get(at..at.saturating_add(len(ch))).unwrap_or(&[])
}

/// 0〜255 に切った整数（f64 の値 `x` の床。NaN は 0）。
fn floor8(x: f64) -> u8 {
    // `as` は NaN を 0 に、範囲の外を端にする
    x.floor() as u8
}

/// 転送の関数のチャンネル `ch`（種類 `mode`）の表の値 `i`（Chrome 158 で照らした式。数は f32 で読んだ値）。
fn func_entry(nums: &[f64], mode: u8, ch: usize, i: usize) -> u8 {
    let base = ch.saturating_mul(slot::FUNC_STRIDE);
    let num = |k: usize| nums.get(base.saturating_add(k)).copied().unwrap_or(0.0);
    let c = i as f64 / 255.0;
    match mode {
        FUNC_TABLE | FUNC_DISCRETE => {
            let v = table_values(nums, ch);
            let Some(&last) = v.last() else { return i as u8 };
            if mode == FUNC_DISCRETE {
                let n = v.len();
                let k = ((c * n as f64).floor() as usize).min(n.saturating_sub(1));
                return floor8(v.get(k).copied().unwrap_or(0.0) * 255.0);
            }
            let n = v.len().saturating_sub(1);
            if n == 0 || i >= 255 {
                return floor8(last * 255.0);
            }
            let ck = c * n as f64;
            let k = (ck.floor() as usize).min(n.saturating_sub(1));
            let (a, b) = (v.get(k).copied().unwrap_or(0.0), v.get(k.saturating_add(1)).copied().unwrap_or(0.0));
            floor8((a + (ck - k as f64) * (b - a)) * 255.0)
        }
        FUNC_LINEAR => {
            let (slope, intercept) = (num(0) as f32, num(1) as f32);
            let v = slope * i as f32 + intercept * 255.0;
            v.floor() as u8
        }
        FUNC_GAMMA => {
            let (amp, exp, off) = (num(2), num(3), num(4));
            floor8((amp * crate::math::pow(c, exp) + off) * 255.0)
        }
        _ => i as u8,
    }
}

/// 色の段が透明を透明のまま返すか（行列は α の行の足す項が 0 以下、表は α の表の 0 が 0。区域と値の切る矩形に使う）。
pub(crate) fn keeps_clear(tree: &Tree, p: &Prim) -> bool {
    let nums = nums_of(tree, p);
    match p.kind {
        P_COLOR_MATRIX => {
            let m = p.modes.first().copied().unwrap_or(MATRIX_MATRIX);
            // 足す項を持つのは値がちょうど 20 の matrix だけ
            if m != MATRIX_MATRIX || nums.first().copied() != Some(20.0) {
                return true;
            }
            // 数は有限（NaN を値に入れない）
            nums.get(20).copied().unwrap_or(0.0) <= 0.0
        }
        P_COMPONENT_TRANSFER => func_entry(nums, p.modes.get(3).copied().unwrap_or(0), 3, 0) == 0,
        _ => true,
    }
}

/// saturate の行列（Filter Effects 1 の式。f32 の係数と f32 の演算）。
fn saturate(s: f32) -> [f32; 20] {
    [
        0.213 + 0.787 * s,
        0.715 - 0.715 * s,
        0.072 - 0.072 * s,
        0.0,
        0.0,
        0.213 - 0.213 * s,
        0.715 + 0.285 * s,
        0.072 - 0.072 * s,
        0.0,
        0.0,
        0.213 - 0.213 * s,
        0.715 - 0.715 * s,
        0.072 + 0.928 * s,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
    ]
}

/// hueRotate の行列（角 `d` 度。r = f32(d·f32(π/180))、cos・sin は f64 で求めて f32 に。係数は f32）。
fn hue_rotate(d: f32) -> [f32; 20] {
    let r = d * (crate::math::DEG_TO_RAD as f32);
    let (c, s) = (crate::math::cos(f64::from(r)) as f32, crate::math::sin(f64::from(r)) as f32);
    [
        0.213 + c * 0.787 - s * 0.213,
        0.715 - c * 0.715 - s * 0.715,
        0.072 - c * 0.072 + s * 0.928,
        0.0,
        0.0,
        0.213 - c * 0.213 + s * 0.143,
        0.715 + c * 0.285 + s * 0.140,
        0.072 - c * 0.072 - s * 0.283,
        0.0,
        0.0,
        0.213 - c * 0.213 - s * 0.787,
        0.715 - c * 0.715 + s * 0.715,
        0.072 + c * 0.928 + s * 0.072,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
    ]
}

/// 木のプリミティブ `tp`（feColorMatrix・feComponentTransfer）の色の段を作る。[`COLOR_OP_WORK`] を払う。`tp` が
/// [`super::ALPHA_OP`] なら、α だけを残す行列（連鎖の続く url の filter の SourceAlpha：前の区間の結果の α。M4 の単位 E1d）。
pub(crate) fn build_op(tree: &Tree, tp: u32, budget: &Budget<'_>) -> Result<ColorOp, Error> {
    budget.spend(COLOR_OP_BASE)?;
    if tp == super::ALPHA_OP {
        let mut op = OP_IDENTITY;
        op.mat = ALPHA_ONLY;
        return Ok(op);
    }
    let Some(p) = tree.prims.as_slice().get(tp as usize).copied() else { return Ok(OP_IDENTITY) };
    let nums = nums_of(tree, &p);
    let mut op = OP_IDENTITY;
    match p.kind {
        P_COLOR_MATRIX => {
            let len = nums.first().copied().unwrap_or(0.0);
            let vals = nums.get(1..).unwrap_or(&[]);
            let one = || vals.first().copied().filter(|_| len == 1.0).map(|x| x as f32);
            op.mat = match p.modes.first().copied().unwrap_or(MATRIX_MATRIX) {
                MATRIX_MATRIX if len == 20.0 => {
                    let mut m = IDENTITY;
                    for (o, &v) in m.iter_mut().zip(vals) {
                        // 読む段が f32 で読んだ値（f32 で表せる）
                        *o = v as f32;
                    }
                    m
                }
                MATRIX_SATURATE => one().map_or(IDENTITY, saturate),
                MATRIX_HUE_ROTATE => one().map_or(IDENTITY, hue_rotate),
                MATRIX_LUMINANCE_TO_ALPHA => [
                    0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.2125, 0.7154, 0.0721,
                    0.0, 0.0,
                ],
                _ => IDENTITY,
            };
        }
        P_COMPONENT_TRANSFER => {
            op.kind = OP_TABLE;
            for ch in 0..4usize {
                budget.spend(TABLE_WORK)?;
                let mode = p.modes.get(ch).copied().unwrap_or(0);
                let at = ch.saturating_mul(256);
                for (i, o) in op.table.get_mut(at..at.saturating_add(256)).unwrap_or(&mut []).iter_mut().enumerate() {
                    *o = func_entry(nums, mode, ch, i);
                }
            }
        }
        _ => {}
    }
    Ok(op)
}

/// 乗算しない f32 の色（r・g・b・α）。
pub(crate) type Px = [f32; 4];

/// f32 の 0〜1 を 8 ビットに：f32(x·255) を偶数への丸めで整数に（範囲の外は端、NaN は 0）。
pub(crate) fn to8(x: f32) -> u8 {
    (x * 255.0).round_ties_even() as u8
}

/// highp の feBlend の α：上の α `sa`・下の α `da`（f32）から、演算 `m` ごとの f32 の式で求める（積和は [`crate::math::fma32`]
/// で 1 度だけ丸める。ADR-207 (14) の呼び手で、色の行列のほかはここだけ）。multiply は fma(sa, da, fma(sa, 1 − da,
/// da·(1 − sa)))、screen は fma(−sa, da, sa + da)、分離できない 4 つは fma(−sa, da, da) + sa、ほかは fma(da, 1 − sa, sa)
/// （上か下が透明でも同じ式。Chrome 158 で 16 の演算・不透明度 0.3・0.55・0.7 の決まった色と 0〜255 の α の両方の順で照らした
/// 形。M4 の単位 E1b の 12 回目のレビュー。ADR-208 (1)(c)）。
pub(crate) fn blend_alpha_hi(m: u32, sa: f32, da: f32) -> f32 {
    match m {
        1 => crate::math::fma32(sa, da, crate::math::fma32(sa, 1.0 - da, da * (1.0 - sa))),
        2 => crate::math::fma32(-sa, da, sa + da),
        12..=15 => crate::math::fma32(-sa, da, da) + sa,
        _ => crate::math::fma32(da, 1.0 - sa, sa),
    }
}

/// 乗算済み 8 ビットを乗算しない f32 に読む。
pub(crate) fn load8(s: [u8; 4]) -> Px {
    let a = f32::from(s[3]) * INV255;
    if s[3] == 0 {
        return [0.0; 4];
    }
    let r = 1.0 / a;
    [f32::from(s[0]) * INV255 * r, f32::from(s[1]) * INV255 * r, f32::from(s[2]) * INV255 * r, a]
}

/// 乗算する（乗算済みの f32）。
pub(crate) fn premul(c: Px) -> Px {
    let a = c[3];
    [c[0] * a, c[1] * a, c[2] * a, a]
}

/// 乗算を外す（α が 0 なら 0。1/α が有限でない非正規数の α は色を 0 にする：Chrome と同じで、∞・NaN を値に入れない）。
fn unpremul(p: Px) -> Px {
    let a = p[3];
    if a == 0.0 {
        return [0.0; 4];
    }
    let r = 1.0 / a;
    if !r.is_finite() {
        return [0.0, 0.0, 0.0, a];
    }
    [p[0] * r, p[1] * r, p[2] * r, a]
}

/// 段の間：乗算して外し直す。
pub(crate) fn round_trip(c: Px) -> Px {
    unpremul(premul(c))
}

/// 乗算済み f32 `p` の色の空間を `k`（[`convert`]）で直す：乗算を外して直し、乗算し直す（局所の面の混ぜたあとの写し）。
pub(crate) fn convert_premul(p: Px, k: u8) -> Px {
    premul(convert(unpremul(p), k))
}

/// 混ぜた乗算済み（0〜255 の f64）を乗算しない f32 に読む（局所の面の写しで、混ぜてから段を当てる元。8 ビットの整数なら
/// [`load8`] と同じ値。ADR-207 (7)）。
pub(crate) fn load_mixed(acc: [f64; 4]) -> Px {
    let p = acc.map(|v| v as f32 * INV255);
    if p[3].is_nan() || p[3] <= 0.0 {
        return [0.0; 4];
    }
    unpremul(p)
}

/// 乗算済み f32 を 8 ビットに置く（α を先に丸め、色は α で頭打ち）。
pub(crate) fn store8(p: Px) -> [u8; 4] {
    let a = to8(p[3]);
    [to8(p[0]).min(a), to8(p[1]).min(a), to8(p[2]).min(a), a]
}

/// 0〜1 に切る（NaN は 0）。
fn clamp01(x: f32) -> f32 {
    if x > 0.0 { if x < 1.0 { x } else { 1.0 } } else { 0.0 }
}

/// 色の段を当てる。
pub(crate) fn apply(op: &ColorOp, c: Px) -> Px {
    if op.kind == OP_TABLE {
        let mut o = [0.0f32; 4];
        for (ch, (o, &x)) in o.iter_mut().zip(&c).enumerate() {
            let at = ch.saturating_mul(256).saturating_add(usize::from(to8(x)));
            *o = f32::from(op.table.get(at).copied().unwrap_or(0)) * INV255;
        }
        return o;
    }
    let m = &op.mat;
    let row = |k: usize| {
        let at = k.saturating_mul(5);
        let g = |j: usize| m.get(at.saturating_add(j)).copied().unwrap_or(0.0);
        let mut acc = g(4);
        acc = crate::math::fma32(c[3], g(3), acc);
        acc = crate::math::fma32(c[2], g(2), acc);
        acc = crate::math::fma32(c[1], g(1), acc);
        acc = crate::math::fma32(c[0], g(0), acc);
        clamp01(acc)
    };
    [row(0), row(1), row(2), row(3)]
}

/// 色の空間の変換の段（1：sRGB → linear、2：linear → sRGB。libm の f64 で求めて f32 に）。
pub(crate) fn convert(c: Px, k: u8) -> Px {
    let f = |x: f32| f64::from(x);
    let g = |u: f64| u as f32;
    match k {
        1 => [g(super::s2l(f(c[0]))), g(super::s2l(f(c[1]))), g(super::s2l(f(c[2]))), c[3]],
        2 => [g(super::l2s(f(c[0]))), g(super::l2s(f(c[1]))), g(super::l2s(f(c[2]))), c[3]],
        _ => c,
    }
}

#[cfg(test)]
mod tests;
