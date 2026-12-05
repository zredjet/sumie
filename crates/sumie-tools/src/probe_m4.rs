//! `probe --set m4`：M4 のフィルタを resvg・Chrome と照らす（m4-plan.md §7 の B 群。ADR-197）。
//!
//! 絵の試しと点の試しの枠は [`crate::probe_m3`] と同じ（[`crate::probe_m3::run_set`]）。この模様は、候補の式を道具の中で
//! 求めるためのフィルタの小さな実装（仕様の文の式から書いたもの。resvg などのコードは見ない）。画像は乗算済みの f64
//! （4 成分とも 0〜255）で持ち、8 ビットに丸める所は呼び手が決める。速さは気にしない（試しの絵は小さい）。
//!
//! `--out` が変えるのは表（README）と試しの SVG の置き場だけ。絵（`local/decide/m4/`）・絵を並べた頁・結果の jsonl・
//! `--filter` の表（`local/probe/m4-filter.md`）は、いつも `local/` の下に書く。

use std::path::Path;

use crate::probe_m3::{PixelFn, Px, SetText};

const M4_TEXT: SetText = SetText {
    key: "m4",
    intro: "# M4 の照らし（試しの SVG）\n\n`cargo run -p sumie-tools --release -- probe --set m4` が作って描いた結果（m4-plan.md §7 の B 群。\
         ADR-197）。resvg は Kura の設定の 0.48.1（画像は描かない）、Chrome はヘッドレス（`--disable-gpu`）。試しの SVG は\n\
         このリポジトリのために書いたもの（MIT OR Apache-2.0）。絵を並べた頁は `local/decide/m4-diff-examples.html`（git の外）。\n\n\
         絵の試しの差は乗算済みの RGBA8 の成分の差：最大・平均・同じ画素の割合・どの成分も ±1 の内の割合・8/255 を超える画素の割合。\
         「候補」は道具の中で求めた式（`crates/sumie-tools/src/probe_m4.rs`・`probe_m4_cases.rs`。仕様の文の式から書いた）。\
         「同じ相手の基準の絵」は、同じ相手で描いた別の書き方の SVG との差（0 なら同じ絵）。\n",
    page_title: "M4 の差の例",
    page_heading: "M4 の差の例（resvg・Chrome・候補の式）",
};

pub fn run(out: &Path, root: &Path, filter: Option<&str>) -> Result<(), String> {
    crate::probe_m3::run_set(
        &M4_TEXT,
        crate::probe_m4_cases::shots(),
        crate::probe_m4_cases::points(),
        out,
        root,
        filter,
    )
}

// ---- 画像 ----

/// 乗算済みの画像（4 成分とも 0〜255 の f64）。
#[derive(Clone)]
pub(crate) struct Im {
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) p: Vec<[f64; 4]>,
}

impl Im {
    pub(crate) fn new(w: usize, h: usize) -> Im {
        Im { w, h, p: vec![[0.0; 4]; w * h] }
    }

    /// 外は透明。
    pub(crate) fn get(&self, x: i64, y: i64) -> [f64; 4] {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return [0.0; 4];
        }
        self.p[y as usize * self.w + x as usize]
    }

    fn set(&mut self, x: usize, y: usize, v: [f64; 4]) {
        self.p[y * self.w + x] = v;
    }

    pub(crate) fn map(&self, f: impl Fn(usize, usize, [f64; 4]) -> [f64; 4]) -> Im {
        let mut o = Im::new(self.w, self.h);
        for y in 0..self.h {
            for x in 0..self.w {
                o.set(x, y, f(x, y, self.p[y * self.w + x]));
            }
        }
        o
    }
}

/// 矩形（整数の座標。端は含まない）。
pub(crate) type R = (i64, i64, i64, i64);

/// 8 ビットに丸める（色は α を超えない）。
pub(crate) fn q8(im: &Im) -> Im {
    im.map(|_, _, v| {
        let a = v[3].round().clamp(0.0, 255.0);
        let c = |c: f64| c.round().clamp(0.0, a);
        [c(v[0]), c(v[1]), c(v[2]), a]
    })
}

/// 候補の絵にする（四捨五入して 8 ビットに）。
pub(crate) fn pix(im: Im) -> PixelFn {
    let im = q8(&im);
    Box::new(move |x, y| {
        let v = im.get(i64::from(x), i64::from(y));
        [v[0] as u8, v[1] as u8, v[2] as u8, v[3] as u8]
    })
}

/// 乗算しない色（`Px`）を乗算済みの 0〜255 にする。
pub(crate) fn pmc(c: Px) -> [f64; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3] * 255.0]
}

fn over(d: [f64; 4], s: [f64; 4]) -> [f64; 4] {
    let k = 1.0 - s[3] / 255.0;
    [s[0] + d[0] * k, s[1] + d[1] * k, s[2] + d[2] * k, s[3] + d[3] * k]
}

/// 整数の座標の矩形を順に src-over で塗り、8 ビットに丸める（SourceGraphic）。
pub(crate) fn rects(w: usize, h: usize, list: &[(R, Px)]) -> Im {
    let mut im = Im::new(w, h);
    for &((x0, y0, x1, y1), c) in list {
        let c = pmc(c);
        for y in y0.max(0)..y1.min(h as i64) {
            for x in x0.max(0)..x1.min(w as i64) {
                let i = y as usize * w + x as usize;
                im.p[i] = over(im.p[i], c);
            }
        }
    }
    q8(&im)
}

/// 矩形の外を透明にする（filter の領域・部分領域）。
pub(crate) fn clip(im: &Im, r: R) -> Im {
    im.map(|x, y, v| {
        let (x, y) = (x as i64, y as i64);
        if x >= r.0 && x < r.2 && y >= r.1 && y < r.3 { v } else { [0.0; 4] }
    })
}

/// 矩形を 1 色で満たす（feFlood）。
pub(crate) fn flood(w: usize, h: usize, r: R, c: Px) -> Im {
    let c = pmc(c);
    clip(&Im::new(w, h).map(|_, _, _| c), r)
}

/// 下に上を src-over で重ねる。
pub(crate) fn over_im(below: &Im, above: &Im) -> Im {
    below.map(|x, y, d| over(d, above.p[y * above.w + x]))
}

/// α だけ（SourceAlpha）。
pub(crate) fn alpha_of(im: &Im) -> Im {
    im.map(|_, _, v| [0.0, 0.0, 0.0, v[3]])
}

// ---- 色の空間 ----

pub(crate) fn s2l(v: f64) -> f64 {
    let c = v / 255.0;
    255.0 * if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub(crate) fn l2s(v: f64) -> f64 {
    let c = v / 255.0;
    255.0 * if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// 色の空間を変える：乗算しない色に戻して `f` を当て、乗算し直す。`round` なら 8 ビットに丸める（8 ビットの表で写すのと同じ）。
pub(crate) fn convert(im: &Im, f: fn(f64) -> f64, round: bool) -> Im {
    im.map(|_, _, v| {
        if v[3] <= 0.0 {
            return [0.0; 4];
        }
        let a = v[3];
        let g = |c: f64| {
            let u = (c * 255.0 / a).clamp(0.0, 255.0);
            let u = if round { f(u).round() } else { f(u) };
            let p = u * a / 255.0;
            if round { p.round() } else { p }
        };
        [g(v[0]), g(v[1]), g(v[2]), a]
    })
}

/// 色の空間を変える（Chrome の照らしで合った形）：乗算しない色に浮動小数のまま `f` を当て、乗算し直して 8 ビットに丸める。
pub(crate) fn convert_float(im: &Im, f: fn(f64) -> f64) -> Im {
    im.map(|_, _, v| {
        if v[3] <= 0.0 {
            return [0.0; 4];
        }
        let a = v[3];
        let g = |c: f64| (f((c * 255.0 / a).clamp(0.0, 255.0)) * a / 255.0).round();
        [g(v[0]), g(v[1]), g(v[2]), a]
    })
}

/// 転送の表のバイト（Chrome の照らしで合った形：値 × 255 を切り捨てる）。
fn tf_byte(f: &Tf, c: f64) -> f64 {
    (tf(f, c) * 255.0 + 1e-9).floor()
}

/// feComponentTransfer を 8 ビットの表で（乗算しない色を四捨五入した添字で引き、乗算し直して丸める）。`lin` なら
/// 添字は sRGB の値を浮動小数で linear にしてから四捨五入し、表の出力を浮動小数で sRGB に戻す（色の変換と転送を
/// 続けて当てる形）。α の表は α に当てる。
pub(crate) fn transfer8(im: &Im, f: &[Tf; 4], lin: bool) -> Im {
    im.map(|_, _, v| {
        if v[3] <= 0.0 {
            // 透明の画素：乗算しない色は 0（添字 0）
            let a = tf_byte(&f[3], 0.0);
            let c = |k: usize| {
                let t = tf_byte(&f[k], 0.0);
                (if lin { l2s(t) } else { t } * a / 255.0).round()
            };
            return [c(0), c(1), c(2), a];
        }
        let a = v[3];
        let a2 = tf_byte(&f[3], a / 255.0);
        let c = |k: usize| {
            let u = (v[k] * 255.0 / a).clamp(0.0, 255.0);
            let idx = if lin { s2l(u).round() } else { u.round() };
            let t = tf_byte(&f[k], idx / 255.0);
            (if lin { l2s(t) } else { t } * a2 / 255.0).round()
        };
        [c(0), c(1), c(2), a2]
    })
}

/// 色の行列を linearRGB で（乗算しない色を浮動小数で linear にして行列を当て、浮動小数で sRGB に戻して乗算し直す。
/// 間で 8 ビットに丸めない）。
pub(crate) fn color_matrix_lin(im: &Im, m: &[f64; 20]) -> Im {
    im.map(|_, _, v| {
        let a = v[3] / 255.0;
        let u =
            if a > 0.0 { [s2l(v[0] / a) / 255.0, s2l(v[1] / a) / 255.0, s2l(v[2] / a) / 255.0, a] } else { [0.0; 4] };
        let mut o = [0.0; 4];
        for r in 0..4 {
            let row = &m[r * 5..r * 5 + 5];
            o[r] = (row[0] * u[0] + row[1] * u[1] + row[2] * u[2] + row[3] * u[3] + row[4]).clamp(0.0, 1.0);
        }
        let c = |k: usize| (l2s(o[k] * 255.0) * o[3]).round();
        [c(0), c(1), c(2), (o[3] * 255.0).round()]
    })
}

// ---- linearRGB の連鎖（量子化の点を見分ける） ----

/// 連鎖のプリミティブ。
#[derive(Clone)]
pub(crate) enum ChainOp {
    /// feColorMatrix（matrix）
    Mat([f64; 20]),
    /// feComponentTransfer（r・g・b・a）
    Tf(Box<[Tf; 4]>),
    /// feGaussianBlur（x・y 同じ σ。Chrome の固定小数点の形）
    Blur(f64),
    /// feOffset dx=0 dy=0
    Off0,
    /// feMerge（前の結果を 2 度重ねる）
    MergeSelf,
}

/// 連鎖の量子化のモデル。
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ChainModel {
    /// プリミティブごとに結果を sRGB の 8 ビットへ戻す（linearRGB のものは入りで linear にし、出で sRGB に戻す）
    PerPrimitive,
    /// 結果は自分の色の空間のまま置く。色だけを変えるもの（行列・転送・空間の変換・整数のずらし）は浮動小数のまま
    /// 次に画素を読むプリミティブ（ぼかし・merge）まで重ね、そこで乗算済みの 8 ビットに置く。`q_blend` なら merge の
    /// 入力をすべて先に 8 ビットに置き、さもなくば 2 つ目からは浮動小数のまま重ねて 1 度だけ丸める
    Delayed { q_blend: bool },
    /// 結果は自分の色の空間のまま、どのプリミティブの結果も乗算済みの 8 ビットに置く（空間の変換は浮動小数で次と重ねる）
    Each8,
}

/// 乗算しない 0〜1 の色と α（浮動小数の状態）。
type St = Vec<[f64; 4]>;

fn unpm(im: &Im) -> St {
    im.p.iter()
        .map(|v| {
            if v[3] <= 0.0 {
                return [0.0; 4];
            }
            let u = |c: f64| (c * 255.0 / v[3]).clamp(0.0, 255.0) / 255.0;
            [u(v[0]), u(v[1]), u(v[2]), v[3] / 255.0]
        })
        .collect()
}

fn st_space(st: &St, from_lin: bool, to_lin: bool) -> St {
    if from_lin == to_lin {
        return st.clone();
    }
    let f = if to_lin { s2l } else { l2s };
    st.iter().map(|v| [f(v[0] * 255.0) / 255.0, f(v[1] * 255.0) / 255.0, f(v[2] * 255.0) / 255.0, v[3]]).collect()
}

/// 乗算して 8 ビットに置く（α は浮動小数のまま掛ける）。
fn st_quant(st: &St, w: usize, h: usize) -> Im {
    let mut im = Im::new(w, h);
    for (o, v) in im.p.iter_mut().zip(st) {
        let a = (v[3] * 255.0).round().clamp(0.0, 255.0);
        let c = |c: f64| (c * v[3] * 255.0).round().clamp(0.0, a);
        *o = [c(v[0]), c(v[1]), c(v[2]), a];
    }
    im
}

fn st_premul(st: &St, w: usize, h: usize) -> Im {
    let mut im = Im::new(w, h);
    for (o, v) in im.p.iter_mut().zip(st) {
        *o = [v[0] * v[3] * 255.0, v[1] * v[3] * 255.0, v[2] * v[3] * 255.0, v[3] * 255.0];
    }
    im
}

fn st_mat(st: &St, m: &[f64; 20]) -> St {
    st.iter()
        .map(|u| {
            let mut o = [0.0; 4];
            for r in 0..4 {
                let row = &m[r * 5..r * 5 + 5];
                o[r] = (row[0] * u[0] + row[1] * u[1] + row[2] * u[2] + row[3] * u[3] + row[4]).clamp(0.0, 1.0);
            }
            o
        })
        .collect()
}

fn st_tf(st: &St, f: &[Tf; 4]) -> St {
    st.iter()
        .map(|u| {
            let t = |k: usize| tf_byte(&f[k], (u[k] * 255.0).round() / 255.0) / 255.0;
            [t(0), t(1), t(2), t(3)]
        })
        .collect()
}

/// 連鎖 `steps`（プリミティブと linearRGB か）を sRGB の 8 ビットの `src` に当てる。
pub(crate) fn chain(src: &Im, steps: &[(ChainOp, bool)], model: ChainModel) -> Im {
    let (w, h) = (src.w, src.h);
    match model {
        ChainModel::PerPrimitive => {
            let mut cur = q8(src);
            for (op, lin) in steps {
                let lin = *lin;
                cur = match op {
                    ChainOp::Mat(m) => {
                        if lin {
                            color_matrix_lin(&cur, m)
                        } else {
                            q8(&color_matrix(&cur, m))
                        }
                    }
                    ChainOp::Tf(f) => transfer8(&cur, f, lin),
                    ChainOp::Blur(s) => {
                        if lin {
                            convert_float(&box3_fixed(&convert_float(&cur, s2l), *s, *s), l2s)
                        } else {
                            box3_fixed(&cur, *s, *s)
                        }
                    }
                    ChainOp::Off0 => cur,
                    ChainOp::MergeSelf => {
                        if lin {
                            let l = convert_float(&cur, s2l);
                            convert_float(&q8(&over_im(&l, &l)), l2s)
                        } else {
                            q8(&over_im(&cur, &cur))
                        }
                    }
                };
            }
            cur
        }
        ChainModel::Each8 => {
            let (mut cur, mut sp) = (q8(src), false);
            for (op, lin) in steps {
                let lin = *lin;
                let into = |cur: &Im, sp: bool| -> Im {
                    if sp == lin { cur.clone() } else { convert_float(cur, if lin { s2l } else { l2s }) }
                };
                cur = match op {
                    ChainOp::Mat(m) => st_quant(&st_mat(&st_space(&unpm(&cur), sp, lin), m), w, h),
                    ChainOp::Tf(f) => st_quant(&st_tf(&st_space(&unpm(&cur), sp, lin), f), w, h),
                    ChainOp::Blur(s) => box3_fixed(&into(&cur, sp), *s, *s),
                    ChainOp::Off0 => {
                        continue;
                    }
                    ChainOp::MergeSelf => {
                        let l = into(&cur, sp);
                        q8(&over_im(&l, &l))
                    }
                };
                sp = lin;
            }
            if sp { convert_float(&cur, l2s) } else { cur }
        }
        ChainModel::Delayed { q_blend } => {
            let (mut st, mut sp) = (unpm(&q8(src)), false);
            for (op, lin) in steps {
                let lin = *lin;
                if matches!(op, ChainOp::Off0) {
                    continue;
                }
                st = st_space(&st, sp, lin);
                sp = lin;
                st = match op {
                    ChainOp::Mat(m) => st_mat(&st, m),
                    ChainOp::Tf(f) => st_tf(&st, f),
                    ChainOp::Blur(s) => unpm(&box3_fixed(&st_quant(&st, w, h), *s, *s)),
                    ChainOp::Off0 => st,
                    ChainOp::MergeSelf => {
                        let q = st_quant(&st, w, h);
                        let top = if q_blend { q.clone() } else { st_premul(&st, w, h) };
                        unpm(&q8(&over_im(&q, &top)))
                    }
                };
            }
            st_quant(&st_space(&st, sp, false), w, h)
        }
    }
}

// ---- ぼかし ----

/// 箱の幅（Filter Effects 1 の式）：d = ⌊s · 3 · √(2π) / 4 + 0.5⌋。
pub(crate) fn box_d(s: f64) -> usize {
    (s * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5).floor().max(0.0) as usize
}

/// 1 つの軸の箱：出る画素 x は入る画素 [x − lo, x − lo + d) の平均。
fn box_pass(im: &Im, d: usize, lo: i64, horiz: bool, round: bool) -> Im {
    if d <= 1 {
        return im.clone();
    }
    im.map(|x, y, _| {
        let mut acc = [0.0; 4];
        for k in 0..d as i64 {
            let v = if horiz { im.get(x as i64 - lo + k, y as i64) } else { im.get(x as i64, y as i64 - lo + k) };
            for c in 0..4 {
                acc[c] += v[c];
            }
        }
        acc.map(|a| {
            let m = a / d as f64;
            if round { m.round() } else { m }
        })
    })
}

/// 仕様の 3 回の箱（d が偶数なら、左に寄せた d・右に寄せた d・真ん中の d + 1）。
fn box3_axis(im: &Im, s: f64, horiz: bool, round: bool) -> Im {
    let d = box_d(s);
    if d == 0 {
        return im.clone();
    }
    if d % 2 == 1 {
        let h = (d / 2) as i64;
        let a = box_pass(im, d, h, horiz, round);
        let b = box_pass(&a, d, h, horiz, round);
        box_pass(&b, d, h, horiz, round)
    } else {
        let h = (d / 2) as i64;
        let a = box_pass(im, d, h, horiz, round);
        let b = box_pass(&a, d, h - 1, horiz, round);
        box_pass(&b, d + 1, h, horiz, round)
    }
}

/// 仕様の 3 回の箱のぼかし（x のあと y）。`round` なら箱ごとに丸める。
pub(crate) fn box3(im: &Im, sx: f64, sy: f64, round: bool) -> Im {
    let a = box3_axis(im, sx, true, round);
    box3_axis(&a, sy, false, round)
}

/// 1 つの軸の 3 回の箱を整数の和で求め、和を 1 度だけ固定小数点（係数 = ⌊(2³³ / D + 1) / 2⌋、D は 3 つの幅の積）で
/// 割って丸める（Chrome の照らしで合った形）。
/// 3 つの箱の整数の和を 1 度だけ丸める。d < `exact_from` は固定小数点の式（Chrome と同じ）、ほかは正確な割り算
/// （四捨五入）。固定小数点の式は d ≥ 256 で精度が落ち、全面を覆っても 255 にならない・256 になる d がある。
fn box3_axis_fixed(im: &Im, s: f64, horiz: bool, exact_from: usize) -> Im {
    let d = box_d(s);
    if d <= 1 {
        return im.clone();
    }
    let h = (d / 2) as i64;
    let list: [(usize, i64); 3] = if d % 2 == 1 { [(d, h), (d, h), (d, h)] } else { [(d, h), (d, h - 1), (d + 1, h)] };
    let mut cur = im.clone();
    let mut prod: u128 = 1;
    for (w, lo) in list {
        cur = cur.map(|x, y, _| {
            let mut acc = [0.0; 4];
            for k in 0..w as i64 {
                let v = if horiz { cur.get(x as i64 - lo + k, y as i64) } else { cur.get(x as i64, y as i64 - lo + k) };
                for c in 0..4 {
                    acc[c] += v[c];
                }
            }
            acc
        });
        prod *= w as u128;
    }
    if d >= exact_from {
        return cur.map(|_, _, v| v.map(|t| ((2 * t as u128 + prod) / (2 * prod)) as f64));
    }
    let mul = ((1u128 << 33) / prod).div_ceil(2);
    cur.map(|_, _, v| v.map(|t| ((t as u128 * mul + (1u128 << 31)) >> 32) as f64))
}

/// Chrome の照らしで合ったぼかし：軸ごとに 3 回の箱を整数で求めて 1 度だけ丸める（x のあと y）。
pub(crate) fn box3_fixed(im: &Im, sx: f64, sy: f64) -> Im {
    let a = box3_axis_fixed(&q8(im), sx, true, usize::MAX);
    box3_axis_fixed(&a, sy, false, usize::MAX)
}

/// 決めた形（ADR-198 (2)）：d < 256 は固定小数点の式、d ≥ 256 は正確な割り算。σ は 532 で頭打ち。
pub(crate) fn box3_decided(im: &Im, sx: f64, sy: f64) -> Im {
    box3_capped(im, sx, sy, 532.0)
}

/// d < 256 は固定小数点の式、d ≥ 256 は正確な割り算。σ は `cap` で頭打ち。
pub(crate) fn box3_capped(im: &Im, sx: f64, sy: f64, cap: f64) -> Im {
    let a = box3_axis_fixed(&q8(im), sx.min(cap), true, 256);
    box3_axis_fixed(&a, sy.min(cap), false, 256)
}

/// ガウスの核（半径 ⌈3σ⌉、和で割る）のぼかし。
pub(crate) fn gauss(im: &Im, sx: f64, sy: f64) -> Im {
    let pass = |im: &Im, s: f64, horiz: bool| -> Im {
        if s <= 0.0 {
            return im.clone();
        }
        let r = (3.0 * s).ceil() as i64;
        let w: Vec<f64> = (-r..=r).map(|i| (-(i * i) as f64 / (2.0 * s * s)).exp()).collect();
        let sum: f64 = w.iter().sum();
        im.map(|x, y, _| {
            let mut acc = [0.0; 4];
            for (k, wk) in (-r..=r).zip(&w) {
                let v = if horiz { im.get(x as i64 + k, y as i64) } else { im.get(x as i64, y as i64 + k) };
                for c in 0..4 {
                    acc[c] += v[c] * wk / sum;
                }
            }
            acc
        })
    };
    let a = pass(im, sx, true);
    pass(&a, sy, false)
}

// ---- 画素ごと ----

/// 整数のずらし。
pub(crate) fn offset(im: &Im, dx: i64, dy: i64) -> Im {
    im.map(|x, y, _| im.get(x as i64 - dx, y as i64 - dy))
}

/// 端数のずらしを双線形で（入る画素の中心を出る画素の中心へ）。
pub(crate) fn offset_bilinear(im: &Im, dx: f64, dy: f64) -> Im {
    im.map(|x, y, _| {
        let sx = x as f64 - dx;
        let sy = y as f64 - dy;
        let (x0, y0) = (sx.floor(), sy.floor());
        let (fx, fy) = (sx - x0, sy - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let a = im.get(x0, y0);
        let b = im.get(x0 + 1, y0);
        let c = im.get(x0, y0 + 1);
        let d = im.get(x0 + 1, y0 + 1);
        let mut o = [0.0; 4];
        for k in 0..4 {
            o[k] = (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy;
        }
        o
    })
}

/// 色の行列（乗算しない 0〜1 の色に当て、0〜1 に切ってから乗算し直す）。
pub(crate) fn color_matrix(im: &Im, m: &[f64; 20]) -> Im {
    im.map(|_, _, v| {
        let a = v[3] / 255.0;
        let u = if a > 0.0 { [v[0] / 255.0 / a, v[1] / 255.0 / a, v[2] / 255.0 / a, a] } else { [0.0; 4] };
        let mut o = [0.0; 4];
        for r in 0..4 {
            let row = &m[r * 5..r * 5 + 5];
            o[r] = (row[0] * u[0] + row[1] * u[1] + row[2] * u[2] + row[3] * u[3] + row[4]).clamp(0.0, 1.0);
        }
        [o[0] * o[3] * 255.0, o[1] * o[3] * 255.0, o[2] * o[3] * 255.0, o[3] * 255.0]
    })
}

/// saturate の行列。
pub(crate) fn saturate_m(s: f64) -> [f64; 20] {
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

/// hueRotate の行列（度）。
pub(crate) fn hue_m(deg: f64) -> [f64; 20] {
    let (s, c) = deg.to_radians().sin_cos();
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

/// 転送の関数（乗算しない 0〜1 の成分に当てる）。
#[derive(Clone)]
pub(crate) enum Tf {
    Id,
    Table(Vec<f64>),
    Discrete(Vec<f64>),
    Linear(f64, f64),
    Gamma(f64, f64, f64),
}

fn tf(f: &Tf, c: f64) -> f64 {
    let v = match f {
        Tf::Id => c,
        Tf::Table(t) => {
            let n = t.len() - 1;
            if n == 0 {
                t[0]
            } else {
                let k = ((c * n as f64).floor() as usize).min(n - 1);
                t[k] + (c * n as f64 - k as f64) * (t[k + 1] - t[k])
            }
        }
        Tf::Discrete(t) => {
            let n = t.len();
            t[((c * n as f64).floor() as usize).min(n - 1)]
        }
        Tf::Linear(s, i) => s * c + i,
        Tf::Gamma(a, e, o) => a * c.powf(*e) + o,
    };
    v.clamp(0.0, 1.0)
}

/// feComponentTransfer（r・g・b・a の順）。
pub(crate) fn transfer(im: &Im, f: &[Tf; 4]) -> Im {
    im.map(|_, _, v| {
        let a = v[3] / 255.0;
        let u = if a > 0.0 { [v[0] / 255.0 / a, v[1] / 255.0 / a, v[2] / 255.0 / a, a] } else { [0.0; 4] };
        let o = [tf(&f[0], u[0]), tf(&f[1], u[1]), tf(&f[2], u[2]), tf(&f[3], u[3])];
        [o[0] * o[3] * 255.0, o[1] * o[3] * 255.0, o[2] * o[3] * 255.0, o[3] * 255.0]
    })
}

/// feComposite の arithmetic（乗算済みの 0〜1。0〜1 に切り、色は α を超えない）。
pub(crate) fn arithmetic(a: &Im, b: &Im, k: [f64; 4]) -> Im {
    a.map(|x, y, i1| {
        let i2 = b.p[y * b.w + x];
        let mut o = [0.0; 4];
        for c in 0..4 {
            let (p, q) = (i1[c] / 255.0, i2[c] / 255.0);
            o[c] = (k[0] * p * q + k[1] * p + k[2] * q + k[3]).clamp(0.0, 1.0);
        }
        let al = o[3];
        [o[0].min(al) * 255.0, o[1].min(al) * 255.0, o[2].min(al) * 255.0, al * 255.0]
    })
}

// ---- 近くの画素 ----

/// morphology（窓 (2rx + 1) × (2ry + 1)）。`outside_transparent` なら端の外を透明として窓に入れ、さもなくば窓を切る。
pub(crate) fn morph(im: &Im, rx: i64, ry: i64, dilate: bool, bounds: R, outside_transparent: bool) -> Im {
    im.map(|x, y, _| {
        let mut o: [f64; 4] = if dilate { [0.0; 4] } else { [255.0; 4] };
        let mut any = false;
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                let (sx, sy) = (x as i64 + dx, y as i64 + dy);
                let inside = sx >= bounds.0 && sx < bounds.2 && sy >= bounds.1 && sy < bounds.3;
                if !inside && !outside_transparent {
                    continue;
                }
                let v = if inside { im.get(sx, sy) } else { [0.0; 4] };
                any = true;
                for c in 0..4 {
                    o[c] = if dilate { o[c].max(v[c]) } else { o[c].min(v[c]) };
                }
            }
        }
        if any { o } else { [0.0; 4] }
    })
}

#[derive(Clone, Copy)]
pub(crate) enum Edge {
    None,
    Dup,
    Wrap,
}

/// 端の扱いで読む（`r` は端の矩形）。
fn read_edge(im: &Im, x: i64, y: i64, r: R, e: Edge) -> [f64; 4] {
    let inside = x >= r.0 && x < r.2 && y >= r.1 && y < r.3;
    if inside {
        return im.get(x, y);
    }
    match e {
        Edge::None => [0.0; 4],
        Edge::Dup => im.get(x.clamp(r.0, r.2 - 1), y.clamp(r.1, r.3 - 1)),
        Edge::Wrap => {
            let (w, h) = (r.2 - r.0, r.3 - r.1);
            im.get(r.0 + (x - r.0).rem_euclid(w), r.1 + (y - r.1).rem_euclid(h))
        }
    }
}

/// feConvolveMatrix の式（核は仕様どおり裏返して当てる）。`bias_alpha` なら bias に α を掛ける（Filter Effects 1）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn convolve(
    im: &Im,
    order: (usize, usize),
    k: &[f64],
    divisor: f64,
    bias: f64,
    target: (i64, i64),
    edge: (R, Edge),
    preserve_alpha: bool,
    bias_alpha: bool,
) -> Im {
    let (ox, oy) = order;
    im.map(|x, y, v0| {
        let mut acc = [0.0; 4];
        for i in 0..oy {
            for j in 0..ox {
                let s = read_edge(im, x as i64 - target.0 + j as i64, y as i64 - target.1 + i as i64, edge.0, edge.1);
                let s = if preserve_alpha && s[3] > 0.0 {
                    [s[0] * 255.0 / s[3], s[1] * 255.0 / s[3], s[2] * 255.0 / s[3], s[3]]
                } else {
                    s
                };
                let kk = k[ox * oy - (i * ox + j) - 1];
                for c in 0..4 {
                    acc[c] += s[c] / 255.0 * kk;
                }
            }
        }
        let a0 = v0[3] / 255.0;
        let b = |c: usize| if bias_alpha && !preserve_alpha { bias * if c == 3 { 1.0 } else { a0 } } else { bias };
        let mut o = [0.0; 4];
        for c in 0..4 {
            o[c] = (acc[c] / divisor + b(c)).clamp(0.0, 1.0);
        }
        if preserve_alpha {
            [o[0] * a0 * 255.0, o[1] * a0 * 255.0, o[2] * a0 * 255.0, v0[3]]
        } else {
            let a = o[3];
            [o[0].min(a) * 255.0, o[1].min(a) * 255.0, o[2].min(a) * 255.0, a * 255.0]
        }
    })
}

/// feDisplacementMap（地図は乗算しない 0〜1 の色。`round` なら読む位置を四捨五入、さもなくば切り捨て）。
pub(crate) fn displace(im: &Im, map: &Im, scale: f64, xc: usize, yc: usize, round: bool) -> Im {
    im.map(|x, y, _| {
        let m = map.p[y * map.w + x];
        let un = |c: usize| if m[3] > 0.0 { m[c] / m[3] } else { 0.0 };
        let sx = x as f64 + 0.5 + scale * (un(xc) - 0.5);
        let sy = y as f64 + 0.5 + scale * (un(yc) - 0.5);
        let (fx, fy) = if round { ((sx - 0.5).round(), (sy - 0.5).round()) } else { (sx.floor(), sy.floor()) };
        im.get(fx as i64, fy as i64)
    })
}

// ---- 局所の面（Chrome の照らしで合った形） ----

/// 変形 `m`（a, b, c, d, e, f：x' = a x + c y + e、y' = b x + d y + f）の下で、局所の面（軸ごとの拡大 `scale`、
/// 格子はユーザーの原点に揃える）の画素 (i, j) を `local` で求め、描く先の画素の中心を局所へ写して双線形で標本する。
/// 決めた形の拡大は列の長さ（[`local_scale`]）。
pub(crate) fn local_surface(
    w: usize,
    h: usize,
    m: [f64; 6],
    scale: (f64, f64),
    local: &dyn Fn(i64, i64) -> [f64; 4],
) -> Im {
    let [a, b, c, d, e, f] = m;
    let (sx, sy) = scale;
    let det = a * d - b * c;
    let cache = std::sync::Mutex::new(std::collections::BTreeMap::<(i64, i64), [f64; 4]>::new());
    let get = |i: i64, j: i64| -> [f64; 4] {
        let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
        *g.entry((i, j)).or_insert_with(|| local(i, j))
    };
    q8(&Im::new(w, h).map(|x, y, _| {
        let (px, py) = (x as f64 + 0.5 - e, y as f64 + 0.5 - f);
        let ux = (d * px - c * py) / det;
        let uy = (-b * px + a * py) / det;
        let (u, v) = (ux * sx - 0.5, uy * sy - 0.5);
        let (i, j) = (u.floor(), v.floor());
        let (fu, fv) = (u - i, v - j);
        let (i, j) = (i as i64, j as i64);
        let (p00, p10, p01, p11) = (get(i, j), get(i + 1, j), get(i, j + 1), get(i + 1, j + 1));
        let mut o = [0.0; 4];
        for k in 0..4 {
            o[k] = (p00[k] * (1.0 - fu) + p10[k] * fu) * (1.0 - fv) + (p01[k] * (1.0 - fu) + p11[k] * fu) * fv;
        }
        o
    }))
}

/// 局所の面の拡大（列の長さ）。
pub(crate) fn local_scale(m: [f64; 6]) -> (f64, f64) {
    ((m[0] * m[0] + m[1] * m[1]).sqrt(), (m[2] * m[2] + m[3] * m[3]).sqrt())
}

// ---- 照明 ----

#[derive(Clone, Copy)]
pub(crate) enum Light {
    Distant {
        az: f64,
        el: f64,
    },
    Point {
        x: f64,
        y: f64,
        z: f64,
    },
    /// `aa` は円錐の縁をなめらかにする cos の幅（0 なら切る）
    Spot {
        x: f64,
        y: f64,
        z: f64,
        px: f64,
        py: f64,
        pz: f64,
        exp: f64,
        cone: Option<f64>,
        aa: f64,
    },
}

/// 仕様の Sobel の法線（端は仕様の表の核。`r` は端の矩形）。
fn normal(a: &Im, x: i64, y: i64, r: R, ss: f64) -> [f64; 3] {
    let i = |dx: i64, dy: i64| a.get(x + dx, y + dy)[3] / 255.0;
    let (l, t, rt, b) = (x == r.0, y == r.1, x == r.2 - 1, y == r.3 - 1);
    // (FACTORx, Kx, FACTORy, Ky)：核は [行][列]、行は y −1..1、列は x −1..1
    type K = [[f64; 3]; 3];
    let pick: (f64, K, f64, K) = match (t, b, l, rt) {
        (true, _, true, _) => (
            2.0 / 3.0,
            [[0.0, 0.0, 0.0], [0.0, -2.0, 2.0], [0.0, -1.0, 1.0]],
            2.0 / 3.0,
            [[0.0, 0.0, 0.0], [0.0, -2.0, -1.0], [0.0, 2.0, 1.0]],
        ),
        (true, _, _, true) => (
            2.0 / 3.0,
            [[0.0, 0.0, 0.0], [-2.0, 2.0, 0.0], [-1.0, 1.0, 0.0]],
            2.0 / 3.0,
            [[0.0, 0.0, 0.0], [-1.0, -2.0, 0.0], [1.0, 2.0, 0.0]],
        ),
        (true, _, _, _) => (
            1.0 / 3.0,
            [[0.0, 0.0, 0.0], [-2.0, 0.0, 2.0], [-1.0, 0.0, 1.0]],
            1.0 / 2.0,
            [[0.0, 0.0, 0.0], [-1.0, -2.0, -1.0], [1.0, 2.0, 1.0]],
        ),
        (_, true, true, _) => (
            2.0 / 3.0,
            [[0.0, -1.0, 1.0], [0.0, -2.0, 2.0], [0.0, 0.0, 0.0]],
            2.0 / 3.0,
            [[0.0, -2.0, -1.0], [0.0, 2.0, 1.0], [0.0, 0.0, 0.0]],
        ),
        (_, true, _, true) => (
            2.0 / 3.0,
            [[-1.0, 1.0, 0.0], [-2.0, 2.0, 0.0], [0.0, 0.0, 0.0]],
            2.0 / 3.0,
            [[-1.0, -2.0, 0.0], [1.0, 2.0, 0.0], [0.0, 0.0, 0.0]],
        ),
        (_, true, _, _) => (
            1.0 / 3.0,
            [[-1.0, 0.0, 1.0], [-2.0, 0.0, 2.0], [0.0, 0.0, 0.0]],
            1.0 / 2.0,
            [[-1.0, -2.0, -1.0], [1.0, 2.0, 1.0], [0.0, 0.0, 0.0]],
        ),
        (_, _, true, _) => (
            1.0 / 2.0,
            [[0.0, -1.0, 1.0], [0.0, -2.0, 2.0], [0.0, -1.0, 1.0]],
            1.0 / 3.0,
            [[0.0, -2.0, -1.0], [0.0, 0.0, 0.0], [0.0, 2.0, 1.0]],
        ),
        (_, _, _, true) => (
            1.0 / 2.0,
            [[-1.0, 1.0, 0.0], [-2.0, 2.0, 0.0], [-1.0, 1.0, 0.0]],
            1.0 / 3.0,
            [[-1.0, -2.0, 0.0], [0.0, 0.0, 0.0], [1.0, 2.0, 0.0]],
        ),
        _ => (
            1.0 / 4.0,
            [[-1.0, 0.0, 1.0], [-2.0, 0.0, 2.0], [-1.0, 0.0, 1.0]],
            1.0 / 4.0,
            [[-1.0, -2.0, -1.0], [0.0, 0.0, 0.0], [1.0, 2.0, 1.0]],
        ),
    };
    let (fx, kx, fy, ky) = pick;
    let mut sx = 0.0;
    let mut sy = 0.0;
    for (row, dy) in (-1..=1).enumerate() {
        for (col, dx) in (-1..=1).enumerate() {
            let v = i(dx, dy);
            sx += kx[row][col] * v;
            sy += ky[row][col] * v;
        }
    }
    let n = [-ss * fx * sx, -ss * fy * sy, 1.0];
    let len = (n[0] * n[0] + n[1] * n[1] + 1.0).sqrt();
    [n[0] / len, n[1] / len, n[2] / len]
}

/// 照明（`specular` が None なら diffuse（kd）、Some((ks, exp)) なら specular）。色は 0〜1 の光の色（乗算しない）。
/// 光源の座標は画素の座標（画素の中心を x + 0.5 とするかは `center`）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn lighting(
    src: &Im,
    r: R,
    ss: f64,
    kd: f64,
    specular: Option<(f64, f64)>,
    light: Light,
    color: [f64; 3],
    center: bool,
) -> Im {
    let mut o = Im::new(src.w, src.h);
    let off = if center { 0.5 } else { 0.0 };
    for y in r.1.max(0)..r.3.min(src.h as i64) {
        for x in r.0.max(0)..r.2.min(src.w as i64) {
            let n = normal(src, x, y, r, ss);
            let z = ss * src.get(x, y)[3] / 255.0;
            let (lv, lc) = match light {
                Light::Distant { az, el } => {
                    let (az, el) = (az.to_radians(), el.to_radians());
                    ([az.cos() * el.cos(), az.sin() * el.cos(), el.sin()], color)
                }
                Light::Point { x: lx, y: ly, z: lz } => {
                    let v = [lx - (x as f64 + off), ly - (y as f64 + off), lz - z];
                    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    ([v[0] / l, v[1] / l, v[2] / l], color)
                }
                Light::Spot { x: lx, y: ly, z: lz, px, py, pz, exp, cone, aa } => {
                    let v = [lx - (x as f64 + off), ly - (y as f64 + off), lz - z];
                    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    let lv = [v[0] / l, v[1] / l, v[2] / l];
                    let s = [px - lx, py - ly, pz - lz];
                    let sl = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
                    let s = [s[0] / sl, s[1] / sl, s[2] / sl];
                    let mls = -(lv[0] * s[0] + lv[1] * s[1] + lv[2] * s[2]);
                    let edge = match cone {
                        Some(c) => {
                            let co = c.to_radians().cos();
                            if mls < co {
                                0.0
                            } else if aa > 0.0 && mls < co + aa {
                                (mls - co) / aa
                            } else {
                                1.0
                            }
                        }
                        None => 1.0,
                    };
                    let f = if mls > 0.0 { mls.powf(exp) * edge } else { 0.0 };
                    (lv, [color[0] * f, color[1] * f, color[2] * f])
                }
            };
            let px = match specular {
                None => {
                    let d = (n[0] * lv[0] + n[1] * lv[1] + n[2] * lv[2]).max(0.0);
                    let c = |k: usize| (kd * d * lc[k]).clamp(0.0, 1.0) * 255.0;
                    [c(0), c(1), c(2), 255.0]
                }
                Some((ks, e)) => {
                    let h = [lv[0], lv[1], lv[2] + 1.0];
                    let hl = (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt();
                    let nh = if hl > 0.0 { ((n[0] * h[0] + n[1] * h[1] + n[2] * h[2]) / hl).max(0.0) } else { 0.0 };
                    let f = ks * nh.powf(e);
                    let c = |k: usize| (f * lc[k]).clamp(0.0, 1.0);
                    let (r, g, b) = (c(0), c(1), c(2));
                    let a = r.max(g).max(b);
                    [r * 255.0, g * 255.0, b * 255.0, a * 255.0]
                }
            };
            o.set(x as usize, y as usize, px);
        }
    }
    o
}

// ---- feTurbulence（Filter Effects 1 の参照の実装の式と順） ----

const B_SIZE: usize = 0x100;
const BM: i64 = 0xff;
const PERLIN_N: f64 = 4096.0;
const RAND_M: i64 = 2_147_483_647;
const RAND_A: i64 = 16807;
const RAND_Q: i64 = 127_773;
const RAND_R: i64 = 2836;

fn setup_seed(mut s: i64) -> i64 {
    if s <= 0 {
        s = -(s % (RAND_M - 1)) + 1;
    }
    if s > RAND_M - 1 {
        s = RAND_M - 1;
    }
    s
}

fn random(s: i64) -> i64 {
    let mut s = RAND_A * (s % RAND_Q) - RAND_R * (s / RAND_Q);
    if s <= 0 {
        s += RAND_M;
    }
    s
}

pub(crate) struct Lattice {
    sel: Vec<usize>,
    grad: [Vec<[f64; 2]>; 4],
}

pub(crate) fn lattice(seed: i64) -> Lattice {
    let n = B_SIZE + B_SIZE + 2;
    let mut sel = vec![0usize; n];
    let mut grad: [Vec<[f64; 2]>; 4] = [vec![[0.0; 2]; n], vec![[0.0; 2]; n], vec![[0.0; 2]; n], vec![[0.0; 2]; n]];
    let mut s = setup_seed(seed);
    for g in grad.iter_mut() {
        for i in 0..B_SIZE {
            sel[i] = i;
            for c in g[i].iter_mut() {
                s = random(s);
                *c = ((s % (2 * B_SIZE as i64)) - B_SIZE as i64) as f64 / B_SIZE as f64;
            }
            // 仕様の参照の実装は長さで割るだけで、長さ 0 なら 0 / 0 になる。Chrome と最大 1 の差の (0, 0) にする（ADR-198）
            let l = (g[i][0] * g[i][0] + g[i][1] * g[i][1]).sqrt();
            if l > 0.0 {
                g[i][0] /= l;
                g[i][1] /= l;
            }
        }
    }
    let mut i = B_SIZE;
    while {
        i -= 1;
        i > 0
    } {
        let k = sel[i];
        s = random(s);
        let j = (s % B_SIZE as i64) as usize;
        sel[i] = sel[j];
        sel[j] = k;
    }
    for i in 0..B_SIZE + 2 {
        sel[B_SIZE + i] = sel[i];
        for g in grad.iter_mut() {
            g[B_SIZE + i] = g[i];
        }
    }
    Lattice { sel, grad }
}

struct Stitch {
    /// 仕様の参照の実装の文字どおり（格子の番号を先に 0〜255 に畳むので、つなぎ目の比べが効かない）か、
    /// 比べてから畳むか（Chrome の照らしで合った形）
    literal: bool,
    width: i64,
    height: i64,
    wrap_x: i64,
    wrap_y: i64,
}

fn s_curve(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

fn noise2(lt: &Lattice, ch: usize, v: [f64; 2], st: Option<&Stitch>) -> f64 {
    let premask = st.is_none_or(|s| s.literal);
    let fold = |b: i64| if premask { b & BM } else { b };
    let t = v[0] + PERLIN_N;
    let mut bx0 = fold(t as i64);
    let mut bx1 = fold(bx0 + 1);
    let rx0 = t - (t as i64) as f64;
    let rx1 = rx0 - 1.0;
    let t = v[1] + PERLIN_N;
    let mut by0 = fold(t as i64);
    let mut by1 = fold(by0 + 1);
    let ry0 = t - (t as i64) as f64;
    let ry1 = ry0 - 1.0;
    if let Some(s) = st {
        if bx0 >= s.wrap_x {
            bx0 -= s.width;
        }
        if bx1 >= s.wrap_x {
            bx1 -= s.width;
        }
        if by0 >= s.wrap_y {
            by0 -= s.height;
        }
        if by1 >= s.wrap_y {
            by1 -= s.height;
        }
    }
    bx0 &= BM;
    bx1 &= BM;
    by0 &= BM;
    by1 &= BM;
    let i = lt.sel[bx0 as usize];
    let j = lt.sel[bx1 as usize];
    let b00 = lt.sel[i + by0 as usize];
    let b10 = lt.sel[j + by0 as usize];
    let b01 = lt.sel[i + by1 as usize];
    let b11 = lt.sel[j + by1 as usize];
    let sx = s_curve(rx0);
    let sy = s_curve(ry0);
    let g = &lt.grad[ch];
    let u = rx0 * g[b00][0] + ry0 * g[b00][1];
    let v2 = rx1 * g[b10][0] + ry0 * g[b10][1];
    let a = lerp(sx, u, v2);
    let u = rx0 * g[b01][0] + ry1 * g[b01][1];
    let v2 = rx1 * g[b11][0] + ry1 * g[b11][1];
    let b = lerp(sx, u, v2);
    lerp(sy, a, b)
}

/// 1 点の turbulence（参照の実装の `turbulence`）。`stitch` は (x, y, w, h)。`literal` は [`Stitch::literal`]。
#[allow(clippy::too_many_arguments)]
pub(crate) fn turb_at(
    lt: &Lattice,
    ch: usize,
    p: [f64; 2],
    mut fx: f64,
    mut fy: f64,
    octaves: u32,
    fractal: bool,
    stitch: Option<(f64, f64, f64, f64)>,
    literal: bool,
) -> f64 {
    let mut st = None;
    if let Some((tx, ty, tw, th)) = stitch {
        if fx != 0.0 {
            let lo = (tw * fx).floor() / tw;
            let hi = (tw * fx).ceil() / tw;
            fx = if fx / lo < hi / fx { lo } else { hi };
        }
        if fy != 0.0 {
            let lo = (th * fy).floor() / th;
            let hi = (th * fy).ceil() / th;
            fy = if fy / lo < hi / fy { lo } else { hi };
        }
        let width = (tw * fx + 0.5) as i64;
        let height = (th * fy + 0.5) as i64;
        st = Some(Stitch {
            literal,
            width,
            height,
            wrap_x: (tx * fx + PERLIN_N + width as f64) as i64,
            wrap_y: (ty * fy + PERLIN_N + height as f64) as i64,
        });
    }
    let mut sum = 0.0;
    let mut v = [p[0] * fx, p[1] * fy];
    let mut ratio = 1.0;
    for _ in 0..octaves {
        let n = noise2(lt, ch, v, st.as_ref());
        sum += if fractal { n / ratio } else { n.abs() / ratio };
        v = [v[0] * 2.0, v[1] * 2.0];
        ratio *= 2.0;
        if let Some(s) = st.as_mut() {
            s.width *= 2;
            s.wrap_x = 2 * s.wrap_x - PERLIN_N as i64;
            s.height *= 2;
            s.wrap_y = 2 * s.wrap_y - PERLIN_N as i64;
        }
    }
    sum
}

/// feTurbulence の絵（乗算済み）。点は画素の座標 + `off` を `scale` で割ったユーザー単位。
#[allow(clippy::too_many_arguments)]
pub(crate) fn turbulence(
    w: usize,
    h: usize,
    fx: f64,
    fy: f64,
    octaves: u32,
    seed: i64,
    fractal: bool,
    stitch: Option<(f64, f64, f64, f64)>,
    off: f64,
    scale: f64,
) -> Im {
    turbulence_with(w, h, fx, fy, octaves, seed, fractal, stitch, true, &|x, y| [(x + off) / scale, (y + off) / scale])
}

/// feTurbulence の絵（乗算済み）。画素 (x, y) の標本の点（ユーザー単位）を `at` で決める。つなぎ目は比べてから
/// 畳む（Chrome の照らしで合った形）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn turbulence_at(
    w: usize,
    h: usize,
    fx: f64,
    fy: f64,
    octaves: u32,
    seed: i64,
    fractal: bool,
    stitch: Option<(f64, f64, f64, f64)>,
    at: &dyn Fn(f64, f64) -> [f64; 2],
) -> Im {
    turbulence_with(w, h, fx, fy, octaves, seed, fractal, stitch, false, at)
}

#[allow(clippy::too_many_arguments)]
fn turbulence_with(
    w: usize,
    h: usize,
    fx: f64,
    fy: f64,
    octaves: u32,
    seed: i64,
    fractal: bool,
    stitch: Option<(f64, f64, f64, f64)>,
    literal: bool,
    at: &dyn Fn(f64, f64) -> [f64; 2],
) -> Im {
    let lt = lattice(seed);
    Im::new(w, h).map(|x, y, _| {
        let p = at(x as f64, y as f64);
        let mut c = [0.0; 4];
        for (ch, cv) in c.iter_mut().enumerate() {
            let s = turb_at(&lt, ch, p, fx, fy, octaves, fractal, stitch, literal);
            let v = if fractal { (s * 255.0 + 255.0) / 2.0 } else { s * 255.0 };
            *cv = v.clamp(0.0, 255.0);
        }
        let a = c[3] / 255.0;
        [c[0] * a, c[1] * a, c[2] * a, c[3]]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_width_follows_the_formula() {
        assert_eq!(box_d(1.0), 2);
        assert_eq!(box_d(2.0), 4);
        assert_eq!(box_d(3.0), 6);
        assert_eq!(box_d(0.2), 0);
    }

    #[test]
    fn box_blur_keeps_the_sum_inside() {
        let im = rects(40, 1, &[((15, 0, 25, 1), [0.0, 0.0, 0.0, 1.0])]);
        let b = box3_axis(&im, 2.0, true, false);
        let s: f64 = b.p.iter().map(|v| v[3]).sum();
        assert!((s - 2550.0).abs() < 1e-6);
    }

    #[test]
    fn srgb_round_trip_is_identity_in_f64() {
        for v in 0..=255 {
            let v = f64::from(v);
            assert!((l2s(s2l(v)) - v).abs() < 1e-9);
        }
    }

    #[test]
    fn random_follows_park_miller() {
        // 16807¹ · 1 mod (2³¹ − 1)
        assert_eq!(random(1), 16807);
        assert_eq!(random(16807), 282_475_249);
    }

    #[test]
    fn turbulence_is_in_range() {
        let lt = lattice(0);
        for i in 0..50 {
            let s = turb_at(&lt, 0, [f64::from(i) * 0.37, 3.1], 0.05, 0.05, 4, true, None, true);
            assert!(s.abs() <= 2.0);
        }
    }
}
