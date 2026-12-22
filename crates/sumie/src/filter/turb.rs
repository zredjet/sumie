//! feTurbulence（M4 の単位 E2e。ADR-216。照らしは共有のメモの m4-unitE2e-design-notes.md）：Chrome 159 の出力に合わせた f32 の道。
//! 雑音の作りは仕様（SVG 1.1 §15.24・Filter Effects §9.21）の Perlin の雑音の式のまま、数の丸めと順だけを Chrome に合わせる。
//!
//! - 形（[`shape`]。幾何が木の数から決める）：numOctaves は [`TURB_OCTAVES`] で頭打ち。負・turbulence の 0 は透明。
//!   baseFrequency は片方でも負なら両方 0（雑音は 0：turbulence は透明、fractalNoise は半透明の灰）
//! - 表（[`build`]。計画の FE が計画の表に作る）：頭（[`HEAD`]：画素 → ユーザー単位の写し・周波数・つなぎ目の格子の数）、
//!   並べ替え 256、量子化した勾配 256 × 4 成分 × 2。seed の整数から仕様の漸化式で作る
//! - つなぎ目（stitchTiles="stitch"。[`stitch`]）：タイルは自分の部分領域（ユーザー単位。filter の領域と交わる前）の幅と高さを
//!   f32 に丸めてから整数へ切り捨てたもの。どちらかが 1 未満ならつながない。格子の番号の折り返しは、タイルの置き場を見ずに
//!   格子の数だけで決める
//! - 点（[`paint`]）：画素の中心をユーザー単位に戻して 0.5 を足し、周波数を掛ける。画素の位置と表だけで決まる（範囲の描画の
//!   一致）。写しは Chrome の描く層の原点（計画の区域の左上の 1 画素手前）からの隔たりに、f32 の逆を f64 の積和で当てる
//!   （[`fused`]）。区域は、部分領域 ∩ filter の領域を画素へ外へ丸めて、あとのプリミティブが要る範囲で切った箱
//! - 1 画素（[`noise`]）：オクターブごとに 4 成分を同じ格子から求めて足す。値を 0〜1 に切り、色は切る前の α を掛けてまた切り、
//!   偶数への丸めで 8 ビットに置く
//!
//! 使う値に NaN・∞ を入れない：表の頭の数が有限でなければ表を作らず（透明）、画素の点がどれかのオクターブであふれるなら
//! （[`fits`]）、その画素を透明にする（Chrome も透明になる）。

use super::color::to8;
use super::{PlanPrim, PrimCx, put, split_slots, table_of};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;
use crate::raster::{Payer, PixelBox};
use crate::tree::Tree;
use crate::tree::filter::{Prim, slot};

/// numOctaves の頭打ち（版に入る定数。Chrome 159 と同じ：10 以上は 9 と同じ絵）。
pub(crate) const TURB_OCTAVES: u32 = 9;

/// seed の頭打ち（±(2³¹ − 128)。i32 に収まる最大の f32。版に入る定数。Chrome 159 と同じ）。
const SEED_CAP: f64 = 2_147_483_520.0;

/// 格子の大きさ（仕様の BSize）。
const LATTICE: usize = 256;

/// 計画の表の頭の数：画素 → ユーザー単位の写しの x・y の倍率、x・y のずらし（層の原点から）、層の原点の x・y、周波数の x・y、
/// つなぎ目の格子の数の x・y（つながないなら 0・0）。
const HEAD: usize = 10;

/// 勾配の表の 1 つの番号の数（4 成分の x、4 成分の y）。
const GRAD: usize = 8;

/// 並べ替えの表の始まりと、勾配の表の始まり、表の全体の長さ。
const SEL_AT: usize = HEAD;
const GRAD_AT: usize = SEL_AT + LATTICE;
const TABLE: usize = GRAD_AT + LATTICE * GRAD;

/// 仕様の乱数（Park と Miller）の法 2³¹ − 1 と掛ける数。
const RAND_M: u64 = 2_147_483_647;
const RAND_A: u64 = 16_807;

/// 形を決める（`nums` は木の数）：[`PlanPrim::d`] の頭にオクターブの数、[`PlanPrim::keep`] に fractalNoise か。描かないもの
/// （負のオクターブ・雑音が 0 の turbulence）は空。
pub(super) fn shape(p: &Prim, nums: &[f64], _cx: &PrimCx, q: &mut PlanPrim) {
    let fractal = p.modes.first().copied().unwrap_or(0) == 1;
    let oct = nums.get(slot::TURB_OCTAVES).copied().unwrap_or(1.0);
    let [fx, fy] = frequency(nums);
    // 周波数が 0・0 なら、どの点も格子の角（勾配との積が 0）なので雑音は 0
    let n = if fx == 0.0 && fy == 0.0 {
        0
    } else if oct >= f64::from(TURB_OCTAVES) {
        TURB_OCTAVES
    } else {
        oct as u32
    };
    if oct < 0.0 || (n == 0 && !fractal) {
        q.kind = super::K_EMPTY;
        return;
    }
    q.kind = super::K_TURB;
    q.d = [n, 0];
    q.keep = u8::from(fractal);
}

/// baseFrequency（f32 で読んだ値。書かない・読めないなら 0・0）：片方でも負なら両方 0。
fn frequency(nums: &[f64]) -> [f32; 2] {
    let v = |s: usize| nums.get(s).copied().unwrap_or(0.0) as f32;
    let (x, y) = (v(slot::PAIR), v(slot::PAIR.saturating_add(1)));
    if x >= 0.0 && y >= 0.0 { [x, y] } else { [0.0, 0.0] }
}

/// 値を持ちうる出力の箱。
pub(super) fn spreads(p: &PlanPrim) -> PixelBox {
    p.sub
}

/// 計画の f32 の表の長さ（オクターブが 0 なら、どの画素も同じ灰なので持たない）。
pub(super) fn table_len(p: &PlanPrim) -> u64 {
    if p.d[0] == 0 { 0 } else { TABLE as u64 }
}

/// [`build`] の手間の上限：頭を足す・格子の表を 0 で伸ばす・格子の表を求める。
pub(super) fn table_work(p: &PlanPrim) -> u64 {
    if p.d[0] == 0 {
        return 0;
    }
    cost::OP_STEP
        .saturating_mul(5)
        .saturating_add((HEAD as u64).saturating_mul(super::push_cost(4)))
        .saturating_add(cost::fill(((TABLE - HEAD) as u64).saturating_mul(4)))
        .saturating_add(LATTICE_WORK)
}

/// 格子の表を求める手間（勾配 256 × 4 と、並べ替えの 256 歩）。
const LATTICE_WORK: u64 = (LATTICE as u64) * (4 * cost::TURB_GRAD + cost::OP_STEP);

/// 計画の f32 の表を `out` に足す（作れなければ何も足さずに `false`）。[`table_work`] の内を払う（オクターブが 0 のものは
/// 呼ばれない）。
pub(super) fn build(
    tree: &Tree,
    p: &PlanPrim,
    cx: &PrimCx,
    out: &mut MVec<'_, f32>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    budget.spend(cost::OP_STEP.saturating_mul(4))?;
    let Some(tp) = tree.prims.as_slice().get(p.aux as usize) else { return Ok(false) };
    let s = tp.nums[0] as usize;
    let nums = tree.prim_nums.as_slice().get(s..s.saturating_add(tp.nums[1] as usize)).unwrap_or(&[]);
    // 層の原点：計画の区域（部分領域 ∩ filter の領域を、あとのプリミティブが要る範囲で切った箱）の左上の 1 画素手前（箱は ±2²²
    // の内なので f32 でちょうど）。区域は計画が決めるので、描く範囲に依らない
    let origin = |v: i64| v.saturating_sub(1) as f32;
    let (ox, oy) = (origin(p.zone.x0), origin(p.zone.y0));
    let (kx, sx) = inverse(cx.m.a, cx.m.e, ox);
    let (ky, sy) = inverse(cx.m.d, cx.m.f, oy);
    let mut f = frequency(nums);
    let mut wrap = [0.0f32; 2];
    if tp.modes.get(1).copied().unwrap_or(0) == 1
        && let Some([x0, y0, x1, y1]) = cx.sub
    {
        (f, wrap) = stitch(f, [x1 - x0, y1 - y0]);
    }
    let head: [f32; HEAD] = [kx, ky, sx, sy, ox, oy, f[0], f[1], wrap[0], wrap[1]];
    if !head.iter().all(|v| v.is_finite()) {
        return Ok(false);
    }
    for v in head {
        out.push(v)?;
    }
    let at = out.len();
    out.resize_to(at.saturating_add(TABLE - HEAD), 0.0)?;
    budget.spend(LATTICE_WORK)?;
    let seed = nums.get(slot::TURB_SEED).copied().unwrap_or(0.0);
    if let Some((sel, grad)) = out.as_mut_slice().get_mut(at..).and_then(|t| t.split_at_mut_checked(LATTICE)) {
        lattice(seed, sel, grad);
    }
    Ok(true)
}

/// 軸の画素 → ユーザー単位の写し（倍率と、層の原点 `o` からの隔たりに足すずらし）：f32 に丸めた `a`・`e` から f32 で求める
/// （有限かは呼び手が見る）。
fn inverse(a: f64, e: f64, o: f32) -> (f32, f32) {
    let k = 1.0 / a as f32;
    (k, -(e as f32 - o) * k)
}

/// つなぎ目（stitchTiles="stitch"）：周波数 `f` と、タイルの大きさ `size`（ユーザー単位）から、直した周波数と格子の数を返す。
/// 大きさは整数へ切り捨て、どちらかが 1 未満なら何もしない（格子の数 0・0）。周波数は、タイルに格子が整数個入る前後の 2 つの
/// うち比の近い方。
fn stitch(f: [f32; 2], size: [f64; 2]) -> ([f32; 2], [f32; 2]) {
    let [w, h] = size.map(|v| (v as f32).floor());
    if !(w >= 1.0 && h >= 1.0 && w.is_finite() && h.is_finite()) {
        return (f, [0.0; 2]);
    }
    let axis = |f: f32, w: f32| -> (f32, f32) {
        let mut g = f;
        if f != 0.0 {
            let (lo, hi) = ((w * f).floor() / w, (w * f).ceil() / w);
            // 前の周波数が 0 なら後ろ（0 で割らない。あふれた値は頭の確かめで透明になる）
            g = if lo > 0.0 && f / lo < hi / f { lo } else { hi };
        }
        // 格子の数：四捨五入した整数（i32 の上限で頭打ち）
        let n = w * g + 0.5;
        let n = if n < 2_147_483_648.0 { n.floor() } else { 2_147_483_648.0 };
        (g, n)
    };
    let (x, y) = (axis(f[0], w), axis(f[1], h));
    ([x.0, y.0], [x.1, y.1])
}

/// 仕様の乱数の次の値（1〜2³¹ − 2）。
fn next(s: &mut u64) -> u64 {
    *s = s.saturating_mul(RAND_A).checked_rem(RAND_M).unwrap_or(1);
    *s
}

/// 乱数の種：0 の向きに切り捨てた整数（[`SEED_CAP`] で頭打ち）を、仕様の決まりで 1〜2³¹ − 2 に入れる。
fn setup_seed(seed: f64) -> u64 {
    let s = crate::math::clamp(seed, -SEED_CAP, SEED_CAP) as i64;
    // 頭打ちのあとは |s| < 2³¹ − 2 なので、仕様の余りは値を変えない
    let s = if s <= 0 { s.saturating_neg().saturating_add(1) } else { s };
    u64::try_from(s).unwrap_or(1)
}

/// 格子の表：並べ替え `sel`（[`LATTICE`] 個）と勾配 `grad`（番号ごとに [`GRAD`] 個）を、仕様の順（成分ごとに 256 の勾配、
/// そのあとに並べ替え）の乱数で作る。
fn lattice(seed: f64, sel: &mut [f32], grad: &mut [f32]) {
    let mut s = setup_seed(seed);
    // −256〜255 の整数を 256 で割った数（f32 でちょうど）
    let part = |r: u64| (r & 511) as f32 / 256.0 - 1.0;
    for ch in 0..4usize {
        for i in 0..LATTICE {
            let (x, y) = (part(next(&mut s)), part(next(&mut s)));
            let [x, y] = unit(x, y);
            let at = i.saturating_mul(GRAD).saturating_add(ch);
            if let Some(v) = grad.get_mut(at) {
                *v = quantize(x);
            }
            if let Some(v) = grad.get_mut(at.saturating_add(4)) {
                *v = quantize(y);
            }
        }
    }
    for (i, v) in sel.iter_mut().enumerate() {
        *v = i as f32;
    }
    for i in (1..LATTICE).rev() {
        let j = (next(&mut s) & 255) as usize;
        let (a, b) = (sel.get(i).copied().unwrap_or(0.0), sel.get(j).copied().unwrap_or(0.0));
        if let Some(v) = sel.get_mut(i) {
            *v = b;
        }
        if let Some(v) = sel.get_mut(j) {
            *v = a;
        }
    }
}

/// 長さ 1 にした勾配（長さの逆数は f64 で求め、掛けてから f32 に丸める。長さ 0 は 0 のまま）。
fn unit(x: f32, y: f32) -> [f32; 2] {
    let (x, y) = (f64::from(x), f64::from(y));
    let l = x * x + y * y;
    if l > 0.0 {
        let n = 1.0 / l.sqrt();
        [(x * n) as f32, (y * n) as f32]
    } else {
        [0.0; 2]
    }
}

/// 勾配の成分（−1〜1）を 16 ビットに量子化して戻す（Chrome の勾配の表。0 もちょうど 0 には戻らない）。
fn quantize(v: f32) -> f32 {
    let k = ((v + 1.0) * 32_767.5 + 0.5).floor();
    (f64::from(k) / 32_767.5 - 1.0) as f32
}

/// f32 の x·y + z を f64 で求めて f32 に丸める（積は f64 でちょうど。Chrome の 1 度だけ丸める積和と違いうるのは、f64 の和の
/// 丸めが f32 の丸めの境に乗るときだけで、照らした形には出ない。f32 で積を丸めると、照らした 129 組のうち 11 組で外れ、最大 3
/// の画素が出る）。`math::fma32` は色の段だけのもの（ADR-207 (14)）なので使わない。
fn fused(x: f32, y: f32, z: f32) -> f32 {
    (f64::from(x) * f64::from(y) + f64::from(z)) as f32
}

/// 計画の表を分けたもの。
struct Table<'t> {
    k: [f32; 2],
    s: [f32; 2],
    o: [f32; 2],
    f: [f32; 2],
    wrap: [f32; 2],
    sel: &'t [f32],
    grad: &'t [f32],
}

impl<'t> Table<'t> {
    fn of(t: &'t [f32]) -> Option<Table<'t>> {
        let (head, rest) = t.split_first_chunk::<HEAD>()?;
        let [kx, ky, sx, sy, ox, oy, fx, fy, wx, wy] = *head;
        let (sel, grad) = rest.split_at_checked(LATTICE).unwrap_or((&[], &[]));
        Some(Table { k: [kx, ky], s: [sx, sy], o: [ox, oy], f: [fx, fy], wrap: [wx, wy], sel, grad })
    }

    /// 軸 `i` の画素 `v` の点（あふれれば有限でない）。
    fn point(&self, i: usize, v: i64) -> f32 {
        let at = |a: &[f32; 2]| a.get(i).copied().unwrap_or(0.0);
        (fused((v as f32 + 0.5) - at(&self.o), at(&self.k), at(&self.s)) + 0.5) * at(&self.f)
    }

    /// 並べ替えの表を引く（番号は f32 の和のまま来て、整数に直してから 256 で折り返す）。
    fn pick(&self, v: f32) -> f32 {
        self.sel.get((v as i32 & 255) as usize).copied().unwrap_or(0.0)
    }

    /// 番号 `i` の 4 成分の勾配と、格子の角からの隔たり (x, y) の積。
    fn dots(&self, i: f32, x: f32, y: f32) -> [f32; 4] {
        let at = (i as usize).saturating_mul(GRAD);
        let Some(&[x0, x1, x2, x3, y0, y1, y2, y3]) = self.grad.get(at..).and_then(<[f32]>::first_chunk::<GRAD>) else {
            return [0.0; 4];
        };
        [fused(x, x0, y * y0), fused(x, x1, y * y1), fused(x, x2, y * y2), fused(x, x3, y * y3)]
    }
}

/// 4 成分の線形補間 a + t·(b − a)（[`fused`]）。
fn lerp(t: f32, a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let ([a0, a1, a2, a3], [b0, b1, b2, b3]) = (a, b);
    [fused(t, b0 - a0, a0), fused(t, b1 - a1, a1), fused(t, b2 - a2, a2), fused(t, b3 - a3, a3)]
}

/// 点 `v`（1 つ目のオクターブ。`oct` 個のオクターブのどれでも有限）の 4 成分の和。`fractal` なら符号つき、ほかは絶対値を足す。
fn noise(t: &Table<'_>, v: [f32; 2], oct: u32, fractal: bool) -> [f32; 4] {
    let ([mut x, mut y], [mut wx, mut wy]) = (v, t.wrap);
    let tiled = wx > 0.0 || wy > 0.0;
    let mut ratio = 1.0f32;
    let mut sum = [0.0f32; 4];
    for _ in 0..oct {
        let (fx, fy) = (x.floor(), y.floor());
        let (rx0, ry0) = (x - fx, y - fy);
        let (rx1, ry1) = (rx0 - 1.0, ry0 - 1.0);
        let (mut bx0, mut bx1, mut by0, mut by1) = (fx, fx + 1.0, fy, fy + 1.0);
        if tiled {
            // 格子の番号がタイルの格子の数に届いたら、1 度だけ引く
            let fold = |b: f32, w: f32| if b >= w { b - w } else { b };
            (bx0, bx1) = (fold(bx0, wx), fold(bx1, wx));
            (by0, by1) = (fold(by0, wy), fold(by1, wy));
            (wx, wy) = (wx * 2.0, wy * 2.0);
        }
        let (i, j) = (t.pick(bx0), t.pick(bx1));
        let (sx, sy) = (rx0 * rx0 * (3.0 - 2.0 * rx0), ry0 * ry0 * (3.0 - 2.0 * ry0));
        let a = lerp(sx, t.dots(t.pick(i + by0), rx0, ry0), t.dots(t.pick(j + by0), rx1, ry0));
        let b = lerp(sx, t.dots(t.pick(i + by1), rx0, ry1), t.dots(t.pick(j + by1), rx1, ry1));
        for (s, n) in sum.iter_mut().zip(lerp(sy, a, b)) {
            *s += if fractal { n } else { n.abs() } * ratio;
        }
        x *= 2.0;
        y *= 2.0;
        ratio *= 0.5;
    }
    if fractal { sum.map(|s| s * 0.5 + 0.5) } else { sum }
}

/// 点が最後のオクターブ（2^(oct − 1) 倍）でも有限か。そこで有限なら、前のオクターブの点も格子の番号も有限。
fn fits(v: f32, oct: u32) -> bool {
    (v * 1u32.checked_shl(oct.saturating_sub(1)).unwrap_or(1) as f32).is_finite()
}

/// 0〜1 に切る（NaN は 0）。
fn unit_clamp(v: f32) -> f32 {
    if v > 0.0 { if v < 1.0 { v } else { 1.0 } } else { 0.0 }
}

/// 出る画素 1 つの手間（オクターブの数 `oct`）。[`work`] と [`paint`] が同じ式を呼ぶ。
fn pixel_work(oct: u32) -> u64 {
    u64::from(oct).saturating_mul(cost::TURB_OCTAVE).saturating_add(cost::TURB_PIXEL).saturating_add(cost::FILTER_PUT)
}

/// 描く手間の上限（区域 `z`）：行ごとの分と、画素ごとの分。
pub(super) fn work(p: &PlanPrim, z: PixelBox) -> u64 {
    z.height()
        .saturating_mul(cost::OP_STEP)
        .saturating_add(z.area().saturating_mul(pixel_work(p.d[0])))
        .saturating_add(cost::OP_STEP)
}

/// 区域 `z` を求めて区画に置く（表は `tables`。作れなければ透明）。値は画素の位置と表だけで決まる。
pub(super) fn paint(
    p: &PlanPrim,
    z: PixelBox,
    (slots, sb): (&mut [u8], usize),
    tables: &[f32],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    budget.spend(cost::OP_STEP)?;
    let (_, out) = split_slots(slots, p.slot, sb);
    let (oct, fractal) = (p.d[0], p.keep != 0);
    let table = if oct == 0 { None } else { table_of(tables, p).and_then(Table::of) };
    // 表のない画素の色：オクターブが 0（fractalNoise だけ）なら雑音 0 の灰、表を作れなかったものは透明
    let flat = if oct == 0 { color([0.5; 4]) } else { [0; 4] };
    let stride = (z.width() as usize).saturating_mul(4);
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), pixel_work(oct));
        let v = table.as_ref().map(|t| t.point(1, y)).filter(|&v| fits(v, oct));
        for x in z.x0..z.x1 {
            pay.step()?;
            let c = match (&table, v) {
                (Some(t), Some(v)) => {
                    let u = t.point(0, x);
                    if fits(u, oct) { color(noise(t, [u, v], oct, fractal)) } else { [0; 4] }
                }
                _ => flat,
            };
            put(out, &z, stride, x, y, c);
        }
    }
    Ok(())
}

/// 4 成分の値を乗算済みの 8 ビットに置く：色は 0〜1 に切り、切る前の α を掛けてまた切る。
fn color(v: [f32; 4]) -> [u8; 4] {
    let [r, g, b, a] = v;
    let c = |v: f32| to8(unit_clamp(unit_clamp(v) * a));
    [c(r), c(g), c(b), to8(unit_clamp(a))]
}

#[cfg(test)]
mod tests;
