//! 画像の写し（M3 の C7。ADR-114 (5)・ADR-172。Chrome の `--disable-gpu`（Skia の CPU 描画）の絵から決めた式）。
//!
//! - **段（mipmap）の選び方**：画像の画素 → 描く画素の行列の列の長さ（x は √(a² + b²)、y は √(c² + d²)。f32）× 画像の辺を
//!   描く大きさとし、0.5 を f32 で足して floor した整数に丸める（丸めた幅か高さが 0 なら描かない）。段 k の辺は ceil の半分を
//!   くり返したもの。k は「段の幅 ≥ 丸めた幅、かつ段の高さ ≥ 丸めた高さ」の最大（拡大する軸があれば 0）。`pixelated`・
//!   `crisp-edges` は段を使わない（ADR-175 (1)）
//! - **段の画素**：元の画像から段 k の大きさ (W, H) へ前もって縮める。Skia の段 j は「4ʲ × W × H ≤ w × h」の最大（縦横の
//!   倍率の相乗平均。段 k まで。辺は floor の半分、軸ごとに偶数は 2 つ・奇数は 1・2・1 の重みの和を重みの和で割って切り捨てる）
//!   を作り、大きさが (W, H) と違えば実数の重みの双線形で写して四捨五入する（偶数の辺だけなら 2 × 2 の和を 4 で割って切り捨てる
//!   のと同じ。ADR-173 (3)）。pattern のタイルの中は前もって縮めず、Skia の段 2 つを実数の重みの双線形で引いて混ぜる 3 線形
//!   （[`tile_levels`]。ADR-175 (3)・ADR-176 (1)）
//! - **写し**：段の画素から 1/16 の重みの双線形（重みを切り捨て、乗算済みの 8 ビットに掛けた和を 256 で割って切り捨てる。
//!   縁は延ばす）。軸に沿った形（反転を含む）は Skia の固定小数の歩み（[`fixed_pos`]：逆の倍率は f32、32.32 の固定小数。Chrome
//!   のラスターのタイル（[`RASTER_TILE`]）ごとに縦横の原点を移し、タイルの内の全部覆われた最初の列から [`FIXED_CHUNK`] 画素
//!   （縦に覆われきらない行は [`HLINE_CHUNK`] 画素）ごとに始めの位置を求め直し、覆われきらない列はその列から。始めの列 ＋
//!   (x − 始め) × 刻みの閉じた式なので範囲の描画と両立する。ADR-175 (2)・ADR-176 (2)）、回す・斜め・90° は行ごとに項目の箱の
//!   左から [`STEP_CHUNK`] 画素ごとに始めの位置を f32 で求めて 32.32 で歩む（逆の行列は項を f32 に丸めて f64 で求める。
//!   ADR-173 (2)）。最近傍は軸に沿った正の倍率なら同じ固定小数の歩み、ほかは回す形と同じ項目の箱の左からの歩みで、どちらも
//!   2⁻¹⁶ だけ下へ寄せる
//! - **不透明度**：乗算済みの値 × (α₈ + 1) >> 8（α₈ は畳んだ不透明度を 255 倍して四捨五入）
//!
//! 照らしは共有のメモ `m3-c7-image-scaling-probe.md` と `tests/svg/m3/img-*.svg`。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Transform;
use crate::mem::{MVec, Plain};
use crate::paint::grad::Shader;
use crate::tree::image::ImageRec;

/// 画像の写す部分（木の画像の画素の整数の矩形。slice は見える部分を外へ丸めたもの。Chrome は切り出した部分を 1 枚の画像として
/// 段を作り、縁を延ばす）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Src {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) w: u32,
    pub(crate) h: u32,
}

impl Plain for Src {}

/// 計画の段（画素は [`crate::plan::Plan::level_px`] の `off` から `w × h × 4` バイト）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlanLevel {
    pub(crate) off: u64,
    pub(crate) w: u32,
    pub(crate) h: u32,
    /// 木の画像の番号・写す部分・段・Skia の段か（pattern のタイルの中。floor の半分の段をそのまま使う）
    pub(crate) image: u32,
    pub(crate) k: u32,
    pub(crate) src: Src,
    pub(crate) skia: u32,
}

impl Plain for PlanLevel {}

impl PlanLevel {
    /// 鍵。
    pub(crate) fn key(&self) -> LevelKey {
        LevelKey { image: self.image, k: self.k, src: self.src, skia: self.skia }
    }
}

/// 段の鍵（木の画像の番号・写す部分・段）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LevelKey {
    pub(crate) image: u32,
    pub(crate) k: u32,
    pub(crate) src: Src,
    /// 1 なら Skia の段（floor の半分を k 段。pattern のタイルの中）、0 なら前もって縮める段（ceil の半分を k 段）
    pub(crate) skia: u32,
}

impl LevelKey {
    /// 段の大きさ。
    pub(crate) fn dims(&self) -> (u32, u32) {
        if self.skia != 0 {
            skia_dims(self.src.w, self.src.h, self.k)
        } else {
            level_dims(self.src.w, self.src.h, self.k)
        }
    }
}

/// Skia の段 k の大きさ（floor の半分のくり返し。1 より小さくしない）。
pub(crate) fn skia_dims(w: u32, h: u32, k: u32) -> (u32, u32) {
    let (mut w, mut h) = (w, h);
    for _ in 0..k {
        (w, h) = (floor_half(w), floor_half(h));
    }
    (w, h)
}

/// 画像の塗りの段の選び（段の鍵 1 つか 2 つと、2 つ目の重み）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct LevelPick {
    keys: [LevelKey; 2],
    /// 使う鍵の数（1 か 2）
    count: usize,
    /// 2 つ目の段の重み（pattern のタイルの中の 3 線形。鍵が 1 つなら 0）
    pub(crate) t: f64,
}

impl LevelPick {
    /// 使う段の鍵（1 つか 2 つ）。
    pub(crate) fn keys(&self) -> &[LevelKey] {
        self.keys.get(..self.count).unwrap_or(&[])
    }
}

/// 段の選び（pattern のタイルの中は Skia の段の 3 線形、ほかは前もって縮める段。`nearest` は段 0）。タイルの外で描く大きさが
/// 整数に丸めて 0 なら描かない（None。Chrome と同じ。C7 の 3 回目のレビュー）。
pub(crate) fn level_pick(image: u32, src: &Src, m: &Transform, nearest: bool, in_tile: bool) -> Option<LevelPick> {
    let one = |key: LevelKey| LevelPick { keys: [key, key], count: 1, t: 0.0 };
    if !in_tile {
        let k = select(src, m, nearest)?;
        return Some(one(LevelKey { image, k, src: *src, skia: 0 }));
    }
    if nearest {
        return Some(one(LevelKey { image, k: 0, src: *src, skia: 0 }));
    }
    let key = |k: u32| LevelKey { image, k, src: *src, skia: 1 };
    let (k, t) = tile_levels(src, m);
    Some(if t > 0.0 { LevelPick { keys: [key(k), key(k.saturating_add(1))], count: 2, t } } else { one(key(k)) })
}

/// pattern のタイルの中の段（Skia の段の 3 線形）：L = −log₂(√(倍率の積)) − 0.5（f32。倍率は逆の行列の列の長さの逆数で、縦横の
/// 相乗平均）が正なら、段 floor(L) と次の段を端数 L − floor(L) で混ぜる（段は floor の半分を 1 × 1 までくり返したもの。floor(L)
/// が最後の段ちょうどなら最後の段だけ、その先は段 0）。
/// L が 0 以下なら段 0 だけ。Chrome の絵と同じ（1 画素の市松を 0.69〜0.44 倍にした振れ幅の比が予測と ±0.006。C7 の 3 回目の
/// レビュー）。
fn tile_levels(src: &Src, m: &Transform) -> (u32, f64) {
    // 倍率は逆の行列（項を f32 に丸める）の列の長さの逆数（回す・斜めで前向きの列の長さと違う。C7 の 4 回目のレビュー）
    let Some(inv) = m.invert() else { return (0, 0.0) };
    let isx = f32r(crate::math::hypot(f32r(inv.a), f32r(inv.b)));
    let isy = f32r(crate::math::hypot(f32r(inv.c), f32r(inv.d)));
    if !(isx > 0.0 && isy > 0.0) {
        return (0, 0.0);
    }
    let scale = f32r(f32r(f32r(1.0 / isx) * f32r(1.0 / isy)).sqrt());
    if !(scale.is_finite() && scale > 0.0 && scale < 1.0) {
        return (0, 0.0);
    }
    let l = f32r(f32r(-f32r(crate::math::log2(scale))) - 0.5);
    if !(l > 0.0 && l.is_finite()) {
        return (0, 0.0);
    }
    let (mut w, mut h, mut last) = (src.w, src.h, 0u32);
    while (w > 1 || h > 1) && last < 32 {
        (w, h, last) = (floor_half(w), floor_half(h), last.saturating_add(1));
    }
    let n = l.floor();
    // 最後の段ちょうどなら最後の段だけ、その先は段を使わない（段 0。Skia と同じ。C7 の 4 回目のレビュー）
    if n > f64::from(last) {
        return (0, 0.0);
    }
    if n >= f64::from(last) {
        return (last, 0.0);
    }
    (n as u32, l - n)
}

impl Plain for LevelKey {}

/// 写し方（[`Shader::spread`]）：軸に沿った固定小数の歩みの双線形・画素ごとの双線形・軸に沿った最近傍・画素ごとの最近傍。
pub(crate) const MODE_FIXED: u8 = 0;
pub(crate) const MODE_GENERAL: u8 = 1;
pub(crate) const MODE_FIXED_NEAREST: u8 = 2;
pub(crate) const MODE_GENERAL_NEAREST: u8 = 3;
/// pattern のタイルの中の画像：段ごとに実数の重みの双線形（位置は f64）で、2 つの段を混ぜる 3 線形（四捨五入。Chrome はタイルの
/// 中身を別の道で描く：照らした形で全画素が ±1。`img-pattern`。[`Shader::inv`] は描く画素 → 写す部分の画素、`geom[0]` は 2 つ目の
/// 段の重み、`stops` は 2 つの段の番号）
pub(crate) const MODE_FLOAT: u8 = 4;
/// data: の画像の feImage の拡大：段 0 から Mitchell（B = C = 1/3）の三次を実数の重みで引く（4 × 4 点。縁は延ばす。四捨五入。
/// [`Shader::inv`] は描く画素 → 写す部分の画素。M4 の単位 E1c。ADR-209 (3)）
pub(crate) const MODE_CUBIC: u8 = 5;
/// data: の画像の feImage の、整数の移動に近い写し：最近傍（描く画素の中心を写す部分の画素へ戻して床を取る。縁は延ばす。
/// 等倍で整数の置き場なら元の画素のまま。[`Shader::inv`] は描く画素 → 写す部分の画素。ADR-209 (3)(c)）
pub(crate) const MODE_NEAR: u8 = 6;

/// 画素 1 つを写す手間（座標を戻し、4 点を 1/16 の重みで混ぜる。G で校正する）。
pub(crate) const PIXEL: u64 = 32;
/// 前もって縮める画素 1 つの手間：Skia の段（9 点まで）・実数の重みの双線形。
const MIP_PIXEL: u64 = 24;
const BILERP_PIXEL: u64 = 32;
/// 手間を払う塊の画素の数。
const CHUNK: u64 = 1024;

fn f32r(v: f64) -> f64 {
    f64::from(v as f32)
}

/// ceil の半分（1 より小さくしない）。
fn ceil_half(n: u32) -> u32 {
    n.saturating_add(1) / 2
}

/// floor の半分（1 より小さくしない）。
fn floor_half(n: u32) -> u32 {
    (n / 2).max(1)
}

/// 段 k の大きさ。
pub(crate) fn level_dims(w: u32, h: u32, k: u32) -> (u32, u32) {
    let (mut w, mut h) = (w, h);
    for _ in 0..k {
        (w, h) = (ceil_half(w), ceil_half(h));
    }
    (w, h)
}

/// 画像を pattern のタイルの中と同じ道（Skia の段の 3 線形・実数の重み。[`level_pick`]・[`shader`] の `in_tile`）で写すか：
/// pattern のタイルの中（`in_tile`）と、要素を指す feImage の層の中（`in_image`）の slice で切られない画像。Chrome 158 は、feImage の
/// 参照先の中の画像を pattern のタイルの中の同じ画像と画素まで同じに写すが、slice が画像を切る（写す元の矩形が画像の全体で
/// ない：塗りの `geom` の 5 つ目）ものだけは素の `<image>` と画素まで同じに写す（層の中の mask・marker・群の中でも。M4 の単位
/// E1c の 3 回目・4 回目のレビュー。ADR-209 (1)(f)）。計画と見積もりの両方がここを呼ぶ。
pub(crate) fn tile_path(rec: &crate::tree::PaintRec, in_tile: bool, in_image: bool) -> bool {
    in_tile || (in_image && rec.geom[4] == 0.0)
}

/// 写す部分（塗りの `geom` の頭の 4 つ。画像の外へ出ないように切り詰める。空なら None）。
pub(crate) fn src_of(rec: &crate::tree::PaintRec, img: &ImageRec) -> Option<Src> {
    let g = rec.geom;
    let cut = |v: f64, n: u32| -> u32 {
        if v.is_finite() && v > 0.0 { if v >= f64::from(n) { n } else { v as u32 } } else { 0 }
    };
    let x = cut(g[0], img.w);
    let y = cut(g[1], img.h);
    let w = cut(g[2], img.w.saturating_sub(x));
    let h = cut(g[3], img.h.saturating_sub(y));
    (w > 0 && h > 0).then_some(Src { x, y, w, h })
}

/// 写す部分の画素 → 描く画素（`t` は節の座標 → 描く画素、塗りの `to_node` は写す部分の画素 → 節の座標）。描く変形の項を f32 に
/// 丸めて掛ける：軸に沿う倍率と移動どうしは項ごとに f32 で、ほかは 2 つの積の和を f64 で求めて f32 に丸め、移動は丸めてから
/// 足す（Chrome（Skia）の行列の掛け方と同じ。1/16 の重みの境目まで合わせる。C7 の 1 回目のレビュー）。
pub(crate) fn src_matrix(t: &Transform, rec: &crate::tree::PaintRec) -> Transform {
    let c = Transform { a: f32r(t.a), b: f32r(t.b), c: f32r(t.c), d: f32r(t.d), e: f32r(t.e), f: f32r(t.f) };
    let m = &rec.to_node;
    if c.b == 0.0 && c.c == 0.0 && m.b == 0.0 && m.c == 0.0 {
        return Transform {
            a: f32r(c.a * m.a),
            b: 0.0,
            c: 0.0,
            d: f32r(c.d * m.d),
            e: f32r(f32r(c.a * m.e) + c.e),
            f: f32r(f32r(c.d * m.f) + c.f),
        };
    }
    Transform {
        a: f32r(c.a * m.a + c.c * m.b),
        b: f32r(c.b * m.a + c.d * m.b),
        c: f32r(c.a * m.c + c.c * m.d),
        d: f32r(c.b * m.c + c.d * m.d),
        e: f32r(f32r(c.a * m.e + c.c * m.f) + c.e),
        f: f32r(f32r(c.b * m.e + c.d * m.f) + c.f),
    }
}

/// 段の番号（`m` は写す部分の画素 → 描く画素。`nearest` なら 0）。描く大きさ（列の長さ × 写す部分の辺。f32）を、0.5 を f32 で
/// 足して floor した整数に丸めて段の大きさと比べる（Chrome と同じ。丸めて 0 なら描かない：None。最近傍も同じ。C7 の 3 回目の
/// レビュー）。
pub(crate) fn select(src: &Src, m: &Transform, nearest: bool) -> Option<u32> {
    let sx = f32r(crate::math::hypot(m.a, m.b));
    let sy = f32r(crate::math::hypot(m.c, m.d));
    let dw = f32r(f64::from(src.w) * sx);
    let dh = f32r(f64::from(src.h) * sy);
    if !(dw.is_finite() && dh.is_finite()) {
        return Some(0);
    }
    let tw = f32r(dw + 0.5).floor();
    let th = f32r(dh + 0.5).floor();
    if !(tw >= 1.0 && th >= 1.0) {
        return None;
    }
    if nearest {
        return Some(0);
    }
    let (mut w, mut h, mut k) = (src.w, src.h, 0u32);
    while (w > 1 || h > 1) && k < 32 {
        let (nw, nh) = (ceil_half(w), ceil_half(h));
        if f64::from(nw) >= tw && f64::from(nh) >= th {
            (w, h, k) = (nw, nh, k.saturating_add(1));
        } else {
            break;
        }
    }
    Some(k)
}

/// Skia の段の数（4ʲ × 段の幅 × 段の高さ ≤ 元の幅 × 元の高さ の最大の j：縦横の倍率の相乗平均。段 k までで止める。ADR-173 (3)）。
fn skia_levels(w0: u32, h0: u32, w: u32, h: u32, k: u32) -> u32 {
    // 4ʲ × 段の幅 × 段の高さ ≤ 元の幅 × 元の高さ の最大（縦横の倍率の相乗平均。片方の軸が 1 に張り付く細い画像でも Chrome と同じ）
    let (big, small) = (u128::from(w0).saturating_mul(u128::from(h0)), u128::from(w).saturating_mul(u128::from(h)));
    let mut j = 0u32;
    while j < k {
        let n = j.saturating_add(1);
        let need = small.checked_shl(n.saturating_mul(2)).unwrap_or(u128::MAX);
        if need <= big {
            j = n;
        } else {
            break;
        }
    }
    j
}

/// 鍵の段を作る手間・一時の置き場の山・持ち続ける画素のバイト数（段 0 は写す部分の写し。部分が画像の全体でなければ、段 1 から
/// 先は部分を一時の置き場へ写してから作る。前もって縮める段は Skia の段の鎖のあと実数の双線形、Skia の段は鎖だけ）。
pub(crate) fn key_cost(rec: &ImageRec, key: &LevelKey) -> (u64, u64, u64) {
    let src = &key.src;
    let (w, h) = key.dims();
    let out = u64::from(w).saturating_mul(u64::from(h)).saturating_mul(4);
    let sub = u64::from(src.w).saturating_mul(u64::from(src.h)).saturating_mul(4);
    // 写す部分の写しは行ごとに払う（段 0 と、全体でない部分の段 1 から先）
    let rows = u64::from(src.h).saturating_mul(cost::OP_STEP);
    let copy = cost::copy(out).saturating_add(cost::OP_STEP.saturating_mul(2)).saturating_add(rows);
    if key.k == 0 {
        return (copy, 0, out);
    }
    let whole = src.x == 0 && src.y == 0 && src.w == rec.w && src.h == rec.h;
    let j = if key.skia != 0 { key.k } else { skia_levels(src.w, src.h, w, h, key.k) };
    let mut work = cost::OP_STEP.saturating_mul(6);
    let mut peak = 0u64;
    let mut prev = 0u64;
    if !whole {
        work = work
            .saturating_add(cost::copy(sub))
            .saturating_add(cost::fill(sub))
            .saturating_add(cost::ALLOC_STEP.saturating_mul(2))
            .saturating_add(rows);
        peak = sub;
        prev = sub;
    }
    let (mut cw, mut ch) = (src.w, src.h);
    for _ in 0..j {
        (cw, ch) = (floor_half(cw), floor_half(ch));
        let px = u64::from(cw).saturating_mul(u64::from(ch));
        work = work
            .saturating_add(px.saturating_mul(MIP_PIXEL))
            .saturating_add(cost::fill(px.saturating_mul(4)))
            .saturating_add(cost::ALLOC_STEP.saturating_mul(2));
        let bytes = px.saturating_mul(4);
        peak = peak.max(prev.saturating_add(bytes));
        prev = bytes;
    }
    // 最後に段の大きさへ写す（双線形）か写す
    let px = u64::from(w).saturating_mul(u64::from(h));
    work = work.saturating_add(px.saturating_mul(BILERP_PIXEL)).saturating_add(cost::copy(out)).saturating_add(copy);
    (work, peak, out)
}

/// 写したバイトの累計で手間を払う写し（塊を払ってから写す：払いと写しが交互で、中止の印を写しの途中でも読む。合計は
/// `cost::copy(写した全体)` とぴったり同じ。C7 の 2 回目のレビュー）。
struct CopyMeter {
    done: u64,
}

impl CopyMeter {
    /// 1 回に払って写すバイト数（1 回の払いが中止の間隔に届かない）。
    const PIECE: usize = 1 << 18;

    fn new() -> CopyMeter {
        CopyMeter { done: 0 }
    }

    /// `s` を `d` に写す（短い方の長さ）。
    fn copy(&mut self, d: &mut [u8], s: &[u8], budget: &Budget<'_>) -> Result<(), Error> {
        let n = d.len().min(s.len());
        let mut k = 0usize;
        while k < n {
            let e = k.saturating_add(Self::PIECE).min(n);
            let next = self.done.saturating_add(e.saturating_sub(k) as u64);
            budget.spend(cost::copy(next).saturating_sub(cost::copy(self.done)))?;
            self.done = next;
            if let (Some(dd), Some(ss)) = (d.get_mut(k..e), s.get(k..e)) {
                for (x, &v) in dd.iter_mut().zip(ss.iter()) {
                    *x = v;
                }
            }
            k = e;
        }
        Ok(())
    }
}

/// 写す部分の画素を `out` に写す（行ごと）。
fn copy_src(img: &[u8], rec: &ImageRec, src: &Src, out: &mut [u8], budget: &Budget<'_>) -> Result<(), Error> {
    let row = (src.w as usize).saturating_mul(4);
    let mut meter = CopyMeter::new();
    for y in 0..src.h {
        budget.spend(cost::OP_STEP)?;
        let at = (u64::from(src.y.saturating_add(y)).saturating_mul(u64::from(rec.w)).saturating_add(u64::from(src.x)))
            .saturating_mul(4);
        let at = usize::try_from(at).unwrap_or(usize::MAX);
        let o = (y as usize).saturating_mul(row);
        let (Some(s), Some(d)) = (img.get(at..at.saturating_add(row)), out.get_mut(o..o.saturating_add(row))) else {
            continue;
        };
        meter.copy(d, s, budget)?;
    }
    Ok(())
}

/// 鍵の段の画素を `out`（段の大きさ × 4 バイト）に書く（`img` は木の画像の画素）。
pub(crate) fn build(
    img: &[u8],
    rec: &ImageRec,
    key: &LevelKey,
    out: &mut [u8],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    budget.spend(cost::OP_STEP)?;
    let (src, k) = (&key.src, key.k);
    let (w, h) = key.dims();
    if k == 0 {
        return copy_src(img, rec, src, out, budget);
    }
    budget.spend(cost::OP_STEP.saturating_mul(5))?;
    let whole = src.x == 0 && src.y == 0 && src.w == rec.w && src.h == rec.h;
    // 部分を 1 枚の画像として段を作る（全体ならそのまま）
    let mut cur: Option<(MVec<'_, u8>, u32, u32)> = None;
    if !whole {
        let n = usize::try_from(u64::from(src.w).saturating_mul(u64::from(src.h)).saturating_mul(4))
            .map_err(|_| budget.too_large())?;
        let mut part: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
        part.resize_to(n, 0)?;
        copy_src(img, rec, src, part.as_mut_slice(), budget)?;
        cur = Some((part, src.w, src.h));
    }
    let j = if key.skia != 0 { k } else { skia_levels(src.w, src.h, w, h, k) };
    for _ in 0..j {
        let (pw, ph) = cur.as_ref().map_or((rec.w, rec.h), |c| (c.1, c.2));
        let (nw, nh) = (floor_half(pw), floor_half(ph));
        let n = usize::try_from(u64::from(nw).saturating_mul(u64::from(nh)).saturating_mul(4))
            .map_err(|_| budget.too_large())?;
        let mut next: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
        next.resize_to(n, 0)?;
        {
            let prev = cur.as_ref().map_or(img, |c| c.0.as_slice());
            half(prev, pw, ph, next.as_mut_slice(), budget)?;
        }
        cur = Some((next, nw, nh));
    }
    let (sw, sh) = cur.as_ref().map_or((rec.w, rec.h), |c| (c.1, c.2));
    let s = cur.as_ref().map_or(img, |c| c.0.as_slice());
    if (sw, sh) == (w, h) {
        CopyMeter::new().copy(out, s, budget)?;
    } else {
        bilerp(s, sw, sh, out, w, h, budget)?;
    }
    Ok(())
}

/// 軸ごとの重み（偶数の辺は 2 つ、奇数の辺は 1・2・1、辺 1 は 1 つ）：始めの位置と重みの並び。
fn taps(n: u32, i: u32) -> (u32, [u32; 3], u32) {
    if n <= 1 {
        (0, [1, 0, 0], 1)
    } else if n.is_multiple_of(2) {
        (i.saturating_mul(2), [1, 1, 0], 2)
    } else {
        (i.saturating_mul(2), [1, 2, 1], 4)
    }
}

/// 画素 (x, y) の 4 バイト（縁は延ばす）。
fn texel(s: &[u8], w: u32, h: u32, x: i64, y: i64) -> [u32; 4] {
    let cx = x.max(0).min(i64::from(w).saturating_sub(1));
    let cy = y.max(0).min(i64::from(h).saturating_sub(1));
    let i = usize::try_from(cy.saturating_mul(i64::from(w)).saturating_add(cx).saturating_mul(4)).unwrap_or(0);
    match s.get(i..i.saturating_add(4)) {
        Some(p) => [
            u32::from(p.first().copied().unwrap_or(0)),
            u32::from(p.get(1).copied().unwrap_or(0)),
            { u32::from(p.get(2).copied().unwrap_or(0)) },
            u32::from(p.get(3).copied().unwrap_or(0)),
        ],
        None => [0; 4],
    }
}

/// Skia の段 1 つ（floor の半分。軸ごとの重みの和を重みの和で割って切り捨てる）。
fn half(src: &[u8], w: u32, h: u32, out: &mut [u8], budget: &Budget<'_>) -> Result<(), Error> {
    let (nw, nh) = (floor_half(w), floor_half(h));
    let total = u64::from(nw).saturating_mul(u64::from(nh));
    let mut done = 0u64;
    for y in 0..nh {
        let (y0, wy, sy) = taps(h, y);
        for x in 0..nw {
            if done.is_multiple_of(CHUNK) {
                let left = total.saturating_sub(done).min(CHUNK);
                budget.spend(left.saturating_mul(MIP_PIXEL))?;
            }
            done = done.saturating_add(1);
            let (x0, wx, sx) = taps(w, x);
            let mut acc = [0u32; 4];
            for (dy, &a) in wy.iter().enumerate() {
                if a == 0 {
                    continue;
                }
                for (dx, &b) in wx.iter().enumerate() {
                    if b == 0 {
                        continue;
                    }
                    let p = texel(
                        src,
                        w,
                        h,
                        i64::from(x0).saturating_add(dx as i64),
                        i64::from(y0).saturating_add(dy as i64),
                    );
                    for (c, v) in acc.iter_mut().zip(p) {
                        *c = c.saturating_add(v.saturating_mul(a.saturating_mul(b)));
                    }
                }
            }
            let tot = sx.saturating_mul(sy).max(1);
            let at = usize::try_from(u64::from(y).saturating_mul(u64::from(nw)).saturating_add(u64::from(x)))
                .unwrap_or(usize::MAX)
                .saturating_mul(4);
            if let Some(o) = out.get_mut(at..at.saturating_add(4)) {
                for (d, c) in o.iter_mut().zip(acc) {
                    *d = u8::try_from(c.checked_div(tot).unwrap_or(0)).unwrap_or(u8::MAX);
                }
            }
        }
    }
    Ok(())
}

/// 実数の重みの双線形で `w × h` を `nw × nh` に写す（位置は (X + 0.5) × w / nw − 0.5、縁は延ばす、四捨五入）。
fn bilerp(src: &[u8], w: u32, h: u32, out: &mut [u8], nw: u32, nh: u32, budget: &Budget<'_>) -> Result<(), Error> {
    let (kx, ky) = (f64::from(w) / f64::from(nw), f64::from(h) / f64::from(nh));
    let total = u64::from(nw).saturating_mul(u64::from(nh));
    let mut done = 0u64;
    for y in 0..nh {
        let v = (f64::from(y) + 0.5) * ky - 0.5;
        let fy0 = v.floor();
        let fy = v - fy0;
        let y0 = fy0 as i64;
        for x in 0..nw {
            if done.is_multiple_of(CHUNK) {
                let left = total.saturating_sub(done).min(CHUNK);
                budget.spend(left.saturating_mul(BILERP_PIXEL))?;
            }
            done = done.saturating_add(1);
            let u = (f64::from(x) + 0.5) * kx - 0.5;
            let fx0 = u.floor();
            let fx = u - fx0;
            let x0 = fx0 as i64;
            let mut acc = [0.0f64; 4];
            for (dx, dy, wt) in
                [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)]
            {
                let p = texel(src, w, h, x0.saturating_add(dx), y0.saturating_add(dy));
                for (c, val) in acc.iter_mut().zip(p) {
                    *c += f64::from(val) * wt;
                }
            }
            let at = usize::try_from(u64::from(y).saturating_mul(u64::from(nw)).saturating_add(u64::from(x)))
                .unwrap_or(usize::MAX)
                .saturating_mul(4);
            if let Some(o) = out.get_mut(at..at.saturating_add(4)) {
                let a = crate::math::clamp((acc[3] + 0.5).floor(), 0.0, 255.0);
                for (i, d) in o.iter_mut().enumerate() {
                    let c = crate::math::clamp((acc.get(i).copied().unwrap_or(0.0) + 0.5).floor(), 0.0, 255.0);
                    let c = if i < 3 { crate::math::min(c, a) } else { c };
                    *d = c as u8;
                }
            }
        }
    }
    Ok(())
}

/// 画素の歩みの列（[`shader`]）：項目の箱の左（回す形は [`STEP_CHUNK`] 画素ごとに求め直す）、軸に沿う形の全部覆われた列と行の
/// 範囲（[`fixed_pos`]）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct StepSpan {
    pub(crate) left: i64,
    pub(crate) full: [i64; 2],
    /// 全部覆われた最初の行と、その次の覆われきらない行（縦に覆われきらない行は [`HLINE_CHUNK`] 画素ごとに求め直す）
    pub(crate) rows: [i64; 2],
}

/// 回す・斜め・90° と最近傍の反転の固定小数の歩みを求め直す画素の数（Chrome の絵と同じ。C7 の 1 回目のレビュー）。
pub(crate) const STEP_CHUNK: i64 = 128;

/// 軸に沿う固定小数の歩みを求め直す画素の数（Skia の画像の写しの 1 回の数：(512 − 4) ÷ 2 ÷ 2。C7 の 3 回目のレビュー）。
const FIXED_CHUNK: i64 = 127;

/// 縦に覆われきらない行（上と下の縁の行）の歩みを求め直す画素の数（Skia は縁の行の覆いを 100 画素ずつ描く。C7 の 4 回目の
/// レビュー）。
const HLINE_CHUNK: i64 = 100;

/// Chrome のラスターのタイルの幅（256 の両側の縁 1 を除いた 254。タイル i（1 から）は i × 254 の列から描き、i × 254 ＋ 1 の
/// 列からの画素を出す。軸に沿う歩みはタイルごとに原点を移して求め直す。C7 の 3 回目のレビュー）。
const RASTER_TILE: i64 = 254;

/// 画像の塗りの項目（`m` は写す部分の画素 → 描く画素。`level` は段の大きさ（タイルの中の 3 線形は 2 つ目の段の重み）。
/// `opacity` は畳んだ不透明度。段の表の番号は呼び手が `stops` に入れる。逆にできなければ None）。
#[allow(clippy::too_many_arguments, reason = "段・写し方・歩みの列")]
pub(crate) fn shader(
    m: &Transform,
    src: &Src,
    level: (u32, u32, f64),
    nearest: bool,
    in_tile: bool,
    span: StepSpan,
    opacity: f64,
) -> Option<Shader> {
    let (lw, lh, t) = level;
    // 段の画素 → 描く画素（段は元の全体に引き伸ばす）
    let ml = m.then(&Transform {
        a: f64::from(src.w) / f64::from(lw),
        b: 0.0,
        c: 0.0,
        d: f64::from(src.h) / f64::from(lh),
        e: 0.0,
        f: 0.0,
    });
    // 軸に沿う形（反転を含む）は固定小数の歩み。最近傍は正の倍率だけ
    let axis = ml.b == 0.0 && ml.c == 0.0 && ml.a != 0.0 && ml.d != 0.0;
    let axis_pos = axis && ml.a > 0.0 && ml.d > 0.0;
    let mut inv32 = invert32(&ml)?;
    // 軸に沿う歩みの項目は逆の行列を使わず、`inv.a`・`inv.b` に全部覆われた行の範囲を入れる
    let rows = Transform { a: span.rows[0] as f64, b: span.rows[1] as f64, c: 0.0, d: 0.0, e: 0.0, f: 0.0 };
    let (mode, geom) = if in_tile && !nearest {
        // 段ごとの位置は写す部分の画素から段の比で求める（2 つの段を同じ位置で引く）
        inv32 = m.invert()?;
        (MODE_FLOAT, [t, 0.0, 0.0, 0.0, 0.0, 0.0])
    } else if (axis_pos && nearest) || (axis && !nearest) {
        // 逆の移動は描くときにラスターのタイルの原点から求める（`geom[1]`・`geom[3]` は移動）
        let ix = f32r(1.0 / f32r(ml.a));
        let iy = f32r(1.0 / f32r(ml.d));
        inv32 = rows;
        let mode = if nearest { MODE_FIXED_NEAREST } else { MODE_FIXED };
        (mode, [ix, f32r(ml.e), iy, f32r(ml.f), span.full[0] as f64, span.full[1] as f64])
    } else if nearest {
        (MODE_GENERAL_NEAREST, [span.left as f64, 0.0, 0.0, 0.0, 0.0, 0.0])
    } else {
        (MODE_GENERAL, [span.left as f64, 0.0, 0.0, 0.0, 0.0, 0.0])
    };
    if !geom.iter().all(|v| v.is_finite()) || !inv32.finite() {
        return None;
    }
    let op = crate::math::clamp(opacity, 0.0, 1.0);
    Some(Shader {
        inv: inv32,
        geom,
        stops: [0, 0],
        kind: crate::tree::GRAD_IMAGE,
        spread: mode,
        linear_rgb: 0,
        alpha8: crate::plan::opacity8(op),
        pad: [0; 4],
        opacity: op,
    })
}

/// 行列の項を f32 に丸め、行列式とその逆数を f64 で求めて逆にし、項を f32 に丸める（Chrome の絵と同じ：斜めの形で全画素が
/// 同じ。倍率と移動だけなら軸ごとの逆数。逆にできなければ None）。
fn invert32(m: &Transform) -> Option<Transform> {
    let (a, b, c, d, e, f) = (f32r(m.a), f32r(m.b), f32r(m.c), f32r(m.d), f32r(m.e), f32r(m.f));
    // 倍率と移動だけ（反転を含む）は軸ごとに f32 の逆数と移動（Chrome の絵と同じ：上下の反転の内側の全画素。C7 の 3 回目の
    // レビュー）
    if b == 0.0 && c == 0.0 {
        if a == 0.0 || d == 0.0 {
            return None;
        }
        let (ia, id) = (f32r(1.0 / a), f32r(1.0 / d));
        let t = Transform { a: ia, b: 0.0, c: 0.0, d: id, e: f32r(-e * ia), f: f32r(-f * id) };
        return t.finite().then_some(t);
    }
    let det = a * d - b * c;
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let k = 1.0 / det;
    let t = Transform {
        a: f32r(d * k),
        b: f32r(-b * k),
        c: f32r(-c * k),
        d: f32r(a * k),
        e: f32r((c * f - d * e) * k),
        f: f32r((b * e - a * f) * k),
    };
    t.finite().then_some(t)
}

/// 32.32 の固定小数（0 に向けて切る。Skia と同じ）。
fn fixed(v: f64) -> i64 {
    (v * 4294967296.0) as i64
}

/// 描く画素 (x, y) の画像の色（乗算済み。段の画素から）。
pub(crate) fn shade(sh: &Shader, levels: &[PlanLevel], px: &[u8], x: i64, y: i64) -> Option<[u8; 4]> {
    let l = levels.get(sh.stops[0] as usize)?;
    let start = usize::try_from(l.off).ok()?;
    let len = usize::try_from(u64::from(l.w).checked_mul(u64::from(l.h))?.checked_mul(4)?).ok()?;
    let s = px.get(start..start.checked_add(len)?)?;
    let (w, h) = (l.w, l.h);
    let g = sh.geom;
    let p = match sh.spread {
        MODE_FIXED => {
            let half = 1i64 << 31;
            let (fx, fy) = fixed_pos(sh, x, y);
            let (fx, fy) = (fx.saturating_sub(half), fy.saturating_sub(half));
            bilinear16(s, w, h, fx.wrapping_shr(32), fy.wrapping_shr(32), (fx.wrapping_shr(28) & 15) as u32, {
                (fy.wrapping_shr(28) & 15) as u32
            })
        }
        MODE_FIXED_NEAREST => {
            let (fx, fy) = fixed_pos(sh, x, y);
            let bias = 1i64 << 16;
            texel(s, w, h, fx.saturating_sub(bias).wrapping_shr(32), fy.saturating_sub(bias).wrapping_shr(32))
        }
        MODE_CUBIC => {
            let t = &sh.inv;
            let (px_, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let u = t.a * px_ + t.c * py + t.e;
            let v = t.b * px_ + t.d * py + t.f;
            if !(u.is_finite() && v.is_finite()) {
                return None;
            }
            round_premul(cubic_float(s, w, h, u - 0.5, v - 0.5))
        }
        MODE_NEAR => {
            let t = &sh.inv;
            let (px_, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let u = t.a * px_ + t.c * py + t.e;
            let v = t.b * px_ + t.d * py + t.f;
            if !(u.is_finite() && v.is_finite()) {
                return None;
            }
            texel(s, w, h, u.floor() as i64, v.floor() as i64)
        }
        MODE_FLOAT => {
            let t = &sh.inv;
            let (px_, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let u = t.a * px_ + t.c * py + t.e;
            let v = t.b * px_ + t.d * py + t.f;
            if !(u.is_finite() && v.is_finite()) {
                return None;
            }
            let lo = level_float(s, l, u, v);
            let wt = g[0];
            let acc = if wt > 0.0 {
                let l2 = levels.get(sh.stops[1] as usize)?;
                let start2 = usize::try_from(l2.off).ok()?;
                let len2 = usize::try_from(u64::from(l2.w).checked_mul(u64::from(l2.h))?.checked_mul(4)?).ok()?;
                let hi = level_float(px.get(start2..start2.checked_add(len2)?)?, l2, u, v);
                let mut acc = [0.0f64; 4];
                for ((c, a), b) in acc.iter_mut().zip(lo).zip(hi) {
                    *c = a * (1.0 - wt) + b * wt;
                }
                acc
            } else {
                lo
            };
            round_premul(acc)
        }
        mode => {
            // 行ごとに、項目の箱の左から STEP_CHUNK 画素ごとの始めの位置を f32 で求め、32.32 の固定小数で歩む（回す・斜め・90° と
            // 最近傍の反転。Skia と同じ歩み。C7 の 1 回目のレビュー）
            let t = &sh.inv;
            let st = chunk_start(x, g[0] as i64, i64::MAX);
            let (px, py) = (f32r(st as f64 + 0.5), f32r(y as f64 + 0.5));
            let u = f32r(f32r(t.a * px) + f32r(f32r(t.c * py) + t.e));
            let v = f32r(f32r(t.b * px) + f32r(f32r(t.d * py) + t.f));
            if !(u.is_finite() && v.is_finite()) {
                return None;
            }
            let k = x.saturating_sub(st);
            let fx = fixed(u).saturating_add(k.saturating_mul(fixed(t.a)));
            let fy = fixed(v).saturating_add(k.saturating_mul(fixed(t.b)));
            if mode == MODE_GENERAL_NEAREST {
                // 最近傍は 1/65536 だけ下へ寄せる（Skia と同じ。境目にちょうど乗る位置で前の画素を取る）
                let bias = 1i64 << 16;
                texel(s, w, h, fx.saturating_sub(bias).wrapping_shr(32), fy.saturating_sub(bias).wrapping_shr(32))
            } else {
                let half = 1i64 << 31;
                let (fx, fy) = (fx.saturating_sub(half), fy.saturating_sub(half));
                let (wx, wy) = ((fx.wrapping_shr(28) & 15) as u32, (fy.wrapping_shr(28) & 15) as u32);
                bilinear16(s, w, h, fx.wrapping_shr(32), fy.wrapping_shr(32), wx, wy)
            }
        }
    };
    // 畳んだ不透明度（(α₈ + 1) を掛けて 8 ビット右へ）
    let k = u32::from(sh.alpha8).saturating_add(1);
    let q = |c: u32| u8::try_from(c.saturating_mul(k).wrapping_shr(8)).unwrap_or(u8::MAX);
    Some([q(p[0]), q(p[1]), q(p[2]), q(p[3])])
}

/// 実数の重みの双線形（`u`・`v` は画素の中心を 0 にした位置。四捨五入）。
fn bilinear_float(s: &[u8], w: u32, h: u32, u: f64, v: f64) -> [f64; 4] {
    let (u0, v0) = (u.floor(), v.floor());
    let (fx, fy) = (u - u0, v - v0);
    let (x0, y0) = (u0 as i64, v0 as i64);
    let mut acc = [0.0f64; 4];
    for (dx, dy, wt) in
        [(0i64, 0i64, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)]
    {
        let p = texel(s, w, h, x0.saturating_add(dx), y0.saturating_add(dy));
        for (c, val) in acc.iter_mut().zip(p) {
            *c += f64::from(val) * wt;
        }
    }
    acc
}

/// Mitchell（B = C = 1/3）の重み（|x| < 1 は (7|x|³ − 12|x|² + 16/3) / 6、1 ≤ |x| < 2 は (−7/3·|x|³ + 12|x|² − 20|x| + 32/3) / 6、
/// ほかは 0）。
fn mitchell(x: f64) -> f64 {
    let x = if x < 0.0 { -x } else { x };
    if x < 1.0 {
        (7.0 * x * x * x - 12.0 * x * x + 16.0 / 3.0) / 6.0
    } else if x < 2.0 {
        (-7.0 / 3.0 * x * x * x + 12.0 * x * x - 20.0 * x + 32.0 / 3.0) / 6.0
    } else {
        0.0
    }
}

/// 三次（Mitchell）で引く（`u`・`v` は画素の中心を 0 にした位置。⌊v⌋ − 1 から 4 行・⌊u⌋ − 1 から 4 列を、行の順・列の順に
/// 重みを掛けて足す。縁は延ばす。有限でない位置は透明）。
fn cubic_float(s: &[u8], w: u32, h: u32, u: f64, v: f64) -> [f64; 4] {
    let mut acc = [0.0f64; 4];
    if !(u.is_finite() && v.is_finite()) {
        return acc;
    }
    let (u0, v0) = (u.floor(), v.floor());
    let (x0, y0) = (u0 as i64, v0 as i64);
    for dy in -1i64..3 {
        let wy = mitchell(v - (v0 + dy as f64));
        for dx in -1i64..3 {
            let wt = mitchell(u - (u0 + dx as f64)) * wy;
            let p = texel(s, w, h, x0.saturating_add(dx), y0.saturating_add(dy));
            for (c, val) in acc.iter_mut().zip(p) {
                *c += f64::from(val) * wt;
            }
        }
    }
    acc
}

/// data: の画像の feImage の写す部分と変形（M4 の単位 E1c。ADR-209 (3)）：置いた画像の矩形 `place`（描く画素の実数。画像の
/// 左・上・右・下の縁）と描く矩形 `draw`（x0・y0・x1・y1）から、写す部分（描く矩形を画像の画素へ戻して外へ丸めた矩形 ∩ 画像。
/// 戻した位置は f32 に丸めてから外へ丸める：画素の境にちょうど乗る縁が丸めの残りで 1 画素外へ出ない。Chrome はこの部分を
/// 1 枚の画像として縁を延ばす）と、写す部分の画素 → 描く画素の変形を返す。空・有限でなければ None。
pub(crate) fn raster_src(img: &ImageRec, place: [f64; 4], draw: [f64; 4]) -> Option<(Src, Transform)> {
    let (iw, ih) = (f64::from(img.w), f64::from(img.h));
    let (sx, sy) = ((place[2] - place[0]) / iw, (place[3] - place[1]) / ih);
    if !(sx.is_finite() && sy.is_finite() && sx != 0.0 && sy != 0.0) {
        return None;
    }
    let span = |a: f64, b: f64, o: f64, k: f64, n: f64| -> Option<(f64, f64)> {
        let (p, q) = (f32r((a - o) / k), f32r((b - o) / k));
        let (lo, hi) = (crate::math::min(p, q), crate::math::max(p, q));
        if !(lo.is_finite() && hi.is_finite()) {
            return None;
        }
        let (lo, hi) = (crate::math::clamp(lo.floor(), 0.0, n), crate::math::clamp(hi.ceil(), 0.0, n));
        (hi > lo).then_some((lo, hi))
    };
    let (x0, x1) = span(draw[0], draw[2], place[0], sx, iw)?;
    let (y0, y1) = span(draw[1], draw[3], place[1], sy, ih)?;
    let src = Src { x: x0 as u32, y: y0 as u32, w: (x1 - x0) as u32, h: (y1 - y0) as u32 };
    let m = Transform { a: sx, b: 0.0, c: 0.0, d: sy, e: place[0] + sx * x0, f: place[1] + sy * y0 };
    m.finite().then_some((src, m))
}

/// data: の画像の feImage の段の選び：三次と最近傍は段 0（写す部分の写し）、ほかは pattern のタイルの中と同じ Skia の段の
/// 3 線形（[`tile_levels`]。`m` は写す部分の画素 → 描く画素。`sample` は [`crate::filter::PlanPrim::sample`]）。
pub(crate) fn raster_pick(image: u32, src: &Src, m: &Transform, sample: u8) -> LevelPick {
    let one = |key: LevelKey| LevelPick { keys: [key, key], count: 1, t: 0.0 };
    if sample != crate::filter::SAMPLE_LINEAR {
        return one(LevelKey { image, k: 0, src: *src, skia: 0 });
    }
    let key = |k: u32| LevelKey { image, k, src: *src, skia: 1 };
    let (k, t) = tile_levels(src, m);
    if t > 0.0 { LevelPick { keys: [key(k), key(k.saturating_add(1))], count: 2, t } } else { one(key(k)) }
}

/// data: の画像の feImage の塗り（`m` は写す部分の画素 → 描く画素、`t` は 2 つ目の段の重み。段の表の番号は呼び手が `stops` に
/// 入れる。`sample` は [`crate::filter::PlanPrim::sample`]。逆にできなければ None）。
pub(crate) fn raster_shader(m: &Transform, t: f64, sample: u8) -> Option<Shader> {
    let inv = m.invert()?;
    if !(inv.finite() && t.is_finite()) {
        return None;
    }
    Some(Shader {
        inv,
        geom: [t, 0.0, 0.0, 0.0, 0.0, 0.0],
        stops: [0, 0],
        kind: crate::tree::GRAD_IMAGE,
        spread: match sample {
            crate::filter::SAMPLE_CUBIC => MODE_CUBIC,
            crate::filter::SAMPLE_NEAR => MODE_NEAR,
            _ => MODE_FLOAT,
        },
        linear_rgb: 0,
        alpha8: 255,
        pad: [0; 4],
        opacity: 1.0,
    })
}

/// 段 `l` の画素 `s` を、写す部分の画素の位置 (u, v) で実数の重みの双線形で引く（段の位置は段の比を掛けて 0.5 を引く）。
fn level_float(s: &[u8], l: &PlanLevel, u: f64, v: f64) -> [f64; 4] {
    let kx = f64::from(l.w) / f64::from(l.src.w.max(1));
    let ky = f64::from(l.h) / f64::from(l.src.h.max(1));
    bilinear_float(s, l.w, l.h, u * kx - 0.5, v * ky - 0.5)
}

/// 乗算済みの実数の色を四捨五入して 8 ビットにする（r・g・b は α を超えない）。
fn round_premul(acc: [f64; 4]) -> [u32; 4] {
    let a = crate::math::clamp((acc[3] + 0.5).floor(), 0.0, 255.0);
    let q = |c: f64| crate::math::min(crate::math::clamp((c + 0.5).floor(), 0.0, 255.0), a) as u32;
    [q(acc[0]), q(acc[1]), q(acc[2]), a as u32]
}

/// 軸に沿う歩みの画素 (x, y) の位置（32.32 の固定小数。画素の中心）。ラスターのタイルごとに行列の原点を移し（逆の移動 =
/// −f32(移動 − 原点) × 逆の倍率）、横は全部覆われた列をタイルの内の最初の列から [`FIXED_CHUNK`] 画素ごと（縦に覆われきらない行は
/// [`HLINE_CHUNK`] 画素ごと）に f32 で始めの位置を求めて歩み、覆われきらない列はその列から。縦は行ごとに f32 で求める（Chrome と
/// 同じ。C7 の 3 回目・4 回目のレビュー）。
fn fixed_pos(sh: &Shader, x: i64, y: i64) -> (i64, i64) {
    let g = sh.geom;
    let (tile_x, tile_y) = (raster_tile(x), raster_tile(y));
    let ty = f32r(-f32r(g[3] - tile_y as f64) * g[2]);
    let fy = fixed(f32r(f32r((y.saturating_sub(tile_y) as f64 + 0.5) * g[2]) + ty));
    let full_row = y >= sh.inv.a as i64 && y < sh.inv.b as i64;
    let chunk = if full_row { FIXED_CHUNK } else { HLINE_CHUNK };
    let st = fixed_start(x, g[4] as i64, g[5] as i64, tile_x, chunk);
    let tx = f32r(-f32r(g[1] - tile_x as f64) * g[0]);
    let fx0 = fixed(f32r(f32r((st.saturating_sub(tile_x) as f64 + 0.5) * g[0]) + tx));
    (fx0.saturating_add(x.saturating_sub(st).saturating_mul(fixed(g[0]))), fy)
}

/// 列 `x` を描くラスターのタイルの原点の列（[`RASTER_TILE`]：0〜254 は 0、255〜508 は 254、…）。
fn raster_tile(x: i64) -> i64 {
    if x <= RASTER_TILE {
        return 0;
    }
    x.saturating_sub(1).checked_div(RASTER_TILE).unwrap_or(0).saturating_mul(RASTER_TILE)
}

/// 軸に沿う歩みの列 `x` の始め：`first`〜`end`（全部覆われた連なり）の内は、タイルの原点 `tile` と `first` の右の方から
/// `chunk` 画素ごと、外はその列。塊は床の割り算で数え、始めはいつも `x` 以下（タイル 0 は負の列も受けるので、要る範囲が
/// キャンバスの左の外へ出ると `x` < 原点になる。`x` ≥ 原点では 0 への切り捨てと同じ値。ADR-204）。
fn fixed_start(x: i64, first: i64, end: i64, tile: i64, chunk: i64) -> i64 {
    if x < first || x >= end {
        return x;
    }
    let lo = first.max(tile);
    let k = x.saturating_sub(lo).checked_div_euclid(chunk).unwrap_or(0);
    lo.saturating_add(k.saturating_mul(chunk))
}

/// 列 `x` の歩みの始め：`first`〜`end`（全部覆われた連なり）の内は `first` から [`STEP_CHUNK`] 画素ごと、外はその列。
fn chunk_start(x: i64, first: i64, end: i64) -> i64 {
    if x < first || x >= end {
        return x;
    }
    let k = x.saturating_sub(first).checked_div(STEP_CHUNK).unwrap_or(0);
    first.saturating_add(k.saturating_mul(STEP_CHUNK))
}

/// 1/16 の重みの双線形（左上の画素 (x0, y0) と重み sx・sy（0〜15））。
fn bilinear16(s: &[u8], w: u32, h: u32, x0: i64, y0: i64, sx: u32, sy: u32) -> [u32; 4] {
    let mut acc = [0u32; 4];
    let (rx, ry) = (16u32.saturating_sub(sx), 16u32.saturating_sub(sy));
    for (dx, dy, wt) in [
        (0i64, 0i64, rx.saturating_mul(ry)),
        (1, 0, sx.saturating_mul(ry)),
        (0, 1, rx.saturating_mul(sy)),
        (1, 1, sx.saturating_mul(sy)),
    ] {
        if wt == 0 {
            continue;
        }
        let p = texel(s, w, h, x0.saturating_add(dx), y0.saturating_add(dy));
        for (c, v) in acc.iter_mut().zip(p) {
            *c = c.saturating_add(v.saturating_mul(wt));
        }
    }
    acc.map(|c| c.wrapping_shr(8))
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}
