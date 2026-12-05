//! `probe --set m3`：M3 の塗り・合成・marker・画像・細い線・CSS の細部を resvg・Chrome と照らす（roadmap M3 の依頼文
//! 「グラデーションの補間と pattern の標本の取り方は、resvg と Chrome との差を見せてから決める」。ADR-113 (9)）。
//!
//! 2 種類の試しを持つ：
//! - 絵の試し（[`Shot`]）：resvg・Chrome で描き、2 つの差と、候補の式（[`Model`]。道具の中で画素ごとに求めたもの）との差を
//!   測る。同じ相手で描いた基準の SVG との差（clip の縁など）と、決めた点の値も並べる
//! - 点の試し（[`crate::probe::Probe`]）：決めた点の色で「効く・効かない」を見る（M1・M2 と同じ）
//!
//! 結果は `tests/svg/m3-probe/README.md`（表）・`local/decide/m3-diff-examples.html`（絵を並べた頁。絵を中に持つ）・
//! `local/probe/result-m3.jsonl` に書く。試しの SVG はこのリポジトリのために書いたもの（MIT OR Apache-2.0）。

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Mutex;

use sumie_testkit::jsonl::Line;

use crate::image::{Rgba, write_png};
use crate::oracle::{Chrome, Fonts, Resvg};
use crate::probe::judge;

/// 乗算しない色（r・g・b は 0〜255、α は 0〜1）。
pub(crate) type Px = [f64; 4];

/// 画素ごとの候補の値（乗算済みの RGBA8）。
pub(crate) type PixelFn = Box<dyn Fn(u32, u32) -> [u8; 4] + Send + Sync>;

/// 候補の式。
pub(crate) struct Model {
    pub(crate) name: &'static str,
    pub(crate) f: PixelFn,
}

/// 絵の試し。
pub(crate) struct Shot {
    pub(crate) group: &'static str,
    pub(crate) name: &'static str,
    pub(crate) what: &'static str,
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) body: String,
    pub(crate) models: Vec<Model>,
    /// 同じ相手で描いて比べる基準の SVG（同じ大きさ）
    pub(crate) reference: Option<String>,
    /// 値を並べる点（名前・x・y）
    pub(crate) samples: Vec<(&'static str, u32, u32)>,
    /// 行がみな同じはず（横のグラデーション）。行で揺れる列を数える（ディザの見分け）
    pub(crate) rows_equal: bool,
}

impl Shot {
    pub(crate) fn new(group: &'static str, name: &'static str, what: &'static str, w: u32, h: u32, body: &str) -> Shot {
        Shot {
            group,
            name,
            what,
            w,
            h,
            body: doc(w, h, body),
            models: Vec::new(),
            reference: None,
            samples: Vec::new(),
            rows_equal: false,
        }
    }

    pub(crate) fn model(mut self, name: &'static str, f: PixelFn) -> Shot {
        self.models.push(Model { name, f });
        self
    }

    pub(crate) fn reference(mut self, body: &str) -> Shot {
        self.reference = Some(doc(self.w, self.h, body));
        self
    }

    pub(crate) fn sample(mut self, name: &'static str, x: u32, y: u32) -> Shot {
        self.samples.push((name, x, y));
        self
    }

    pub(crate) fn rows(mut self) -> Shot {
        self.rows_equal = true;
        self
    }
}

pub(crate) fn doc(w: u32, h: u32, body: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{w}\" height=\"{h}\">\n{body}\n</svg>\n"
    )
}

// ---- 候補の式を作る道具 ----

/// 乗算しない色を乗算済みの f64（色は 0〜255、α は 0〜1）にする。
pub(crate) fn pm(c: Px) -> [f64; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

/// 乗算済みの f64 を 8 ビットにする（四捨五入）。
pub(crate) fn round_pm(p: [f64; 4]) -> [u8; 4] {
    let q = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    [q(p[0]), q(p[1]), q(p[2]), q(p[3] * 255.0)]
}

/// 乗算済みの f64 を 8 ビットにする（切り捨て）。
pub(crate) fn floor_pm(p: [f64; 4]) -> [u8; 4] {
    let q = |v: f64| (v + 1e-9).floor().clamp(0.0, 255.0) as u8;
    [q(p[0]), q(p[1]), q(p[2]), q(p[3] * 255.0)]
}

/// 理想の絵（点ごとの乗算しない色）を画素ごとに `n × n` の標本の平均で求める（面積の被覆の近似）。
pub(crate) fn ss(n: u32, scene: impl Fn(f64, f64) -> Px + Send + Sync + 'static) -> PixelFn {
    Box::new(move |x, y| {
        let mut acc = [0.0; 4];
        for j in 0..n {
            for i in 0..n {
                let px = f64::from(x) + (f64::from(i) + 0.5) / f64::from(n);
                let py = f64::from(y) + (f64::from(j) + 0.5) / f64::from(n);
                let c = pm(scene(px, py));
                for k in 0..4 {
                    acc[k] += c[k];
                }
            }
        }
        let d = f64::from(n * n);
        round_pm(acc.map(|v| v / d))
    })
}

pub(crate) const TRANSPARENT: Px = [0.0, 0.0, 0.0, 0.0];

/// `#rrggbb` と α から色。
pub(crate) fn hex(s: &str, a: f64) -> Px {
    let v = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0);
    [f64::from((v >> 16) & 255), f64::from((v >> 8) & 255), f64::from(v & 255), a]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spread {
    Pad,
    Reflect,
    Repeat,
}

pub(crate) fn spread(t: f64, s: Spread) -> f64 {
    match s {
        Spread::Pad => t.clamp(0.0, 1.0),
        Spread::Repeat => t - t.floor(),
        Spread::Reflect => {
            let u = t.rem_euclid(2.0);
            if u > 1.0 { 2.0 - u } else { u }
        }
    }
}

/// stop を SVG の決まりで直す（offset を 0〜1 に切り詰め、前の offset より小さければ前の値にする）。
pub(crate) fn stops(raw: &[(f64, Px)]) -> Vec<(f64, Px)> {
    let mut out: Vec<(f64, Px)> = Vec::new();
    let mut last = 0.0f64;
    for &(o, c) in raw {
        let o = o.clamp(0.0, 1.0).max(last);
        last = o;
        out.push((o, c));
    }
    out
}

/// t の色（乗算済みの f64）。`premul` なら乗算済みの色で補間する。
pub(crate) fn grad_color(st: &[(f64, Px)], t: f64, premul: bool) -> [f64; 4] {
    let Some(first) = st.first() else { return [0.0; 4] };
    if t <= first.0 {
        return pm(first.1);
    }
    for k in 1..st.len() {
        if st[k].0 > t {
            let (o0, c0) = st[k - 1];
            let (o1, c1) = st[k];
            let f = (t - o0) / (o1 - o0);
            return if premul {
                let (a, b) = (pm(c0), pm(c1));
                [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * f)
            } else {
                pm([0, 1, 2, 3].map(|i| c0[i] + (c1[i] - c0[i]) * f))
            };
        }
    }
    st.last().map(|s| pm(s.1)).unwrap_or([0.0; 4])
}

/// グラデーションの候補。`t_of` は描く座標の点から t（塗らない所は None）。`levels` があれば t をその段の表に丸める。
pub(crate) fn grad_model(
    st: Vec<(f64, Px)>,
    sp: Spread,
    premul: bool,
    levels: Option<f64>,
    floor: bool,
    t_of: impl Fn(f64, f64) -> Option<f64> + Send + Sync + 'static,
) -> PixelFn {
    Box::new(move |x, y| {
        let Some(t) = t_of(f64::from(x) + 0.5, f64::from(y) + 0.5) else { return [0; 4] };
        let mut t = spread(t, sp);
        if let Some(n) = levels {
            t = (t * (n - 1.0)).round() / (n - 1.0);
        }
        let c = grad_color(&st, t, premul);
        if floor { floor_pm(c) } else { round_pm(c) }
    })
}

/// 8 × 8 の順序ディザの量（色の 0〜255 の単位。−63/128〜63/128）。x と x ^ y の下 3 ビットを互い違いに並べた 6 ビットの
/// 番号 M から (2M − 63)/128（単位 A の 1 回目のレビューが Chrome の絵から当てはめた形）。
pub(crate) fn dither(x: u32, y: u32) -> f64 {
    let (a, b) = (x, x ^ y);
    let m = ((b & 1) << 5) | ((a & 1) << 4) | ((b & 2) << 2) | ((a & 2) << 1) | ((b & 4) >> 1) | ((a & 4) >> 2);
    (f64::from(m) * 2.0 - 63.0) / 128.0
}

/// ディザを足すグラデーションの候補（乗算済みの r・g・b にディザを足し、[0, α] に切り詰めて四捨五入）。
pub(crate) fn grad_model_dither(
    st: Vec<(f64, Px)>,
    sp: Spread,
    t_of: impl Fn(f64, f64) -> Option<f64> + Send + Sync + 'static,
) -> PixelFn {
    Box::new(move |x, y| {
        let Some(t) = t_of(f64::from(x) + 0.5, f64::from(y) + 0.5) else { return [0; 4] };
        let c = grad_color(&st, spread(t, sp), false);
        let a = (c[3] * 255.0).round().clamp(0.0, 255.0);
        let d = dither(x, y);
        let q = |v: f64| (v + d).round().clamp(0.0, a) as u8;
        [q(c[0]), q(c[1]), q(c[2]), a as u8]
    })
}

/// linearRGB で補間するグラデーションの候補（stop の色を linearRGB に直して補間し、sRGB に戻す。α はそのまま）。
pub(crate) fn grad_model_linear(
    st: Vec<(f64, Px)>,
    t_of: impl Fn(f64, f64) -> Option<f64> + Send + Sync + 'static,
) -> PixelFn {
    let to_lin = |v: f64| {
        let v = v / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let to_srgb = |v: f64| {
        let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        v * 255.0
    };
    let lin: Vec<(f64, Px)> = st.iter().map(|&(o, c)| (o, [to_lin(c[0]), to_lin(c[1]), to_lin(c[2]), c[3]])).collect();
    Box::new(move |x, y| {
        let Some(t) = t_of(f64::from(x) + 0.5, f64::from(y) + 0.5) else { return [0; 4] };
        let p = grad_color(&lin, spread(t, Spread::Pad), false);
        let a = p[3];
        if a <= 0.0 {
            return [0; 4];
        }
        let c = [to_srgb(p[0] / a), to_srgb(p[1] / a), to_srgb(p[2] / a), a];
        round_pm(pm(c))
    })
}

/// 2 つの円のグラデーション（焦点の円 `f`・`fr` から終わりの円 `c`・`r` へ）の t。半径が負でない解の大きい方。解がなければ None。
pub(crate) fn conical(p: (f64, f64), f: (f64, f64), fr: f64, c: (f64, f64), r: f64) -> Option<f64> {
    let (cdx, cdy) = (c.0 - f.0, c.1 - f.1);
    let (pdx, pdy) = (p.0 - f.0, p.1 - f.1);
    let dr = r - fr;
    let a = cdx * cdx + cdy * cdy - dr * dr;
    let b = pdx * cdx + pdy * cdy + fr * dr;
    let cc = pdx * pdx + pdy * pdy - fr * fr;
    let ok = |t: f64| fr + t * dr >= 0.0;
    if a.abs() < 1e-12 {
        if b.abs() < 1e-12 {
            return None;
        }
        let t = cc / (2.0 * b);
        return ok(t).then_some(t);
    }
    let disc = b * b - a * cc;
    if disc < 0.0 {
        return None;
    }
    let s = disc.sqrt();
    let (t1, t2) = ((b + s) / a, (b - s) / a);
    let (hi, lo) = if t1 > t2 { (t1, t2) } else { (t2, t1) };
    if ok(hi) {
        Some(hi)
    } else if ok(lo) {
        Some(lo)
    } else {
        None
    }
}

/// 乗算済みの f64 の画素の格子（画像・タイル）。
pub(crate) struct Texels {
    pub(crate) w: u32,
    pub(crate) h: u32,
    pub(crate) px: Vec<[f64; 4]>,
}

impl Texels {
    /// 理想の絵を `w × h` の格子に `n × n` の標本で写す（`scene` はタイルの座標で、`scale` 画素が 1 単位）。
    pub(crate) fn raster(w: u32, h: u32, scale: f64, n: u32, scene: impl Fn(f64, f64) -> Px) -> Texels {
        Texels::raster_xy(w, h, scale, scale, n, scene)
    }

    /// 横と縦で倍率の違う [`Texels::raster`]（`sx`・`sy` 画素が 1 単位）。
    pub(crate) fn raster_xy(w: u32, h: u32, sx: f64, sy: f64, n: u32, scene: impl Fn(f64, f64) -> Px) -> Texels {
        let scale = (sx, sy);
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0.0; 4];
                for j in 0..n {
                    for i in 0..n {
                        let qx = (f64::from(x) + (f64::from(i) + 0.5) / f64::from(n)) / scale.0;
                        let qy = (f64::from(y) + (f64::from(j) + 0.5) / f64::from(n)) / scale.1;
                        let c = pm(scene(qx, qy));
                        for k in 0..4 {
                            acc[k] += c[k];
                        }
                    }
                }
                let d = f64::from(n * n);
                // 8 ビットに丸めてから持つ（描いたタイル・読んだ画像と同じ）
                let q = round_pm(acc.map(|v| v / d));
                px.push([f64::from(q[0]), f64::from(q[1]), f64::from(q[2]), f64::from(q[3]) / 255.0]);
            }
        }
        Texels { w, h, px }
    }

    /// 乗算しない 8 ビットの画素から（画像の試し）。
    pub(crate) fn from_straight(w: u32, h: u32, straight: &[[u8; 4]]) -> Texels {
        let px = straight
            .iter()
            .map(|p| {
                let a = f64::from(p[3]) / 255.0;
                let q = crate::image::premultiply;
                [f64::from(q(p[0], p[3])), f64::from(q(p[1], p[3])), f64::from(q(p[2], p[3])), a]
            })
            .collect();
        Texels { w, h, px }
    }

    pub(crate) fn at(&self, x: i64, y: i64, wrap: bool) -> [f64; 4] {
        let (w, h) = (i64::from(self.w), i64::from(self.h));
        let (x, y) = if wrap { (x.rem_euclid(w), y.rem_euclid(h)) } else { (x.clamp(0, w - 1), y.clamp(0, h - 1)) };
        self.px[(y * w + x) as usize]
    }

    /// 格子の座標（画素の左上が整数）の点の値。
    pub(crate) fn sample(&self, u: f64, v: f64, mode: Filter, wrap: bool) -> [f64; 4] {
        match mode {
            Filter::Nearest => self.at(u.floor() as i64, v.floor() as i64, wrap),
            Filter::Bilinear => {
                let (u, v) = (u - 0.5, v - 0.5);
                let (x0, y0) = (u.floor(), v.floor());
                let (fx, fy) = (u - x0, v - y0);
                let (x0, y0) = (x0 as i64, y0 as i64);
                let mut out = [0.0; 4];
                for (dx, dy, wgt) in
                    [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)]
                {
                    let p = self.at(x0 + dx, y0 + dy, wrap);
                    for k in 0..4 {
                        out[k] += p[k] * wgt;
                    }
                }
                out
            }
            Filter::Bilinear16 => {
                let (u, v) = (u - 0.5, v - 0.5);
                let (x0, y0) = (u.floor(), v.floor());
                let fx = ((u - x0) * 16.0).floor();
                let fy = ((v - y0) * 16.0).floor();
                let (x0, y0) = (x0 as i64, y0 as i64);
                let mut out = [0.0; 4];
                for (dx, dy, wgt) in [
                    (0, 0, (16.0 - fx) * (16.0 - fy)),
                    (1, 0, fx * (16.0 - fy)),
                    (0, 1, (16.0 - fx) * fy),
                    (1, 1, fx * fy),
                ] {
                    let p = self.at(x0 + dx, y0 + dy, wrap);
                    for k in 0..3 {
                        out[k] += p[k] * wgt;
                    }
                    out[3] += (p[3] * 255.0).round() * wgt;
                }
                // 8 ビットの整数の和を 256 で割って切り捨てる（α も 8 ビットで）
                [
                    (out[0] / 256.0).floor(),
                    (out[1] / 256.0).floor(),
                    (out[2] / 256.0).floor(),
                    (out[3] / 256.0).floor() / 255.0,
                ]
            }
            Filter::Bicubic(b, c) => {
                let (u, v) = (u - 0.5, v - 0.5);
                let (x0, y0) = (u.floor(), v.floor());
                let (fx, fy) = (u - x0, v - y0);
                let (x0, y0) = (x0 as i64, y0 as i64);
                let mut out = [0.0; 4];
                for j in -1..=2i64 {
                    let wy = cubic(f64::from(j as i32) - fy, b, c);
                    for i in -1..=2i64 {
                        let wx = cubic(f64::from(i as i32) - fx, b, c);
                        let p = self.at(x0 + i, y0 + j, wrap);
                        for k in 0..4 {
                            out[k] += p[k] * wx * wy;
                        }
                    }
                }
                // 乗算済みの色が α を超えないように切り詰める
                out[3] = out[3].clamp(0.0, 1.0);
                for k in 0..3 {
                    out[k] = out[k].clamp(0.0, out[3] * 255.0);
                }
                out
            }
        }
    }

    /// 1/16 の重みの双線形を、Skia の CPU 描画と同じ固定小数の歩みで求める（2 回目のレビューが当てはめた形）：逆の倍率を
    /// f32 で持ち、y は行ごとに (y + 0.5) × 逆の倍率を 32.32 に、x は始めの列 `start` の (start + 0.5) × 逆の倍率から 32.32 の
    /// 刻みを足していく（列 x では 始め ＋ (x − start) × 刻み。閉じた式なので範囲に依らない）。刻みの上の 4 ビットが重み。
    pub(crate) fn sample_fixed(&self, x: i64, y: i64, inv: (f32, f32), start: i64) -> [f64; 4] {
        const ONE: f64 = 4294967296.0;
        let fy = ((((y as f32) + 0.5) * inv.1) as f64 * ONE) as i64 - (1i64 << 31);
        let dx = (f64::from(inv.0) * ONE) as i64;
        let fx0 = ((((start as f32) + 0.5) * inv.0) as f64 * ONE) as i64 - (1i64 << 31);
        let fx = fx0 + (x - start) * dx;
        let (x0, y0) = (fx >> 32, fy >> 32);
        let (sx, sy) = (((fx >> 28) & 0xF) as f64, ((fy >> 28) & 0xF) as f64);
        let mut out = [0.0; 4];
        for (dx, dy, w) in
            [(0, 0, (16.0 - sx) * (16.0 - sy)), (1, 0, sx * (16.0 - sy)), (0, 1, (16.0 - sx) * sy), (1, 1, sx * sy)]
        {
            let p = self.at(x0 + dx, y0 + dy, false);
            for k in 0..3 {
                out[k] += p[k] * w;
            }
            out[3] += (p[3] * 255.0).round() * w;
        }
        [(out[0] / 256.0).floor(), (out[1] / 256.0).floor(), (out[2] / 256.0).floor(), (out[3] / 256.0).floor() / 255.0]
    }

    /// 2 × 2 の平均で半分の大きさにする（8 ビットの和を 4 で割って切り捨てる。mipmap の 1 段。Chrome の絵と同じ：単位 A の
    /// 1 回目のレビュー）。
    pub(crate) fn half(&self) -> Texels {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..i64::from(h) {
            for x in 0..i64::from(w) {
                let mut acc = [0.0; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let p = self.at(2 * x + dx, 2 * y + dy, false);
                    for k in 0..3 {
                        acc[k] += p[k];
                    }
                    acc[3] += p[3] * 255.0;
                }
                px.push([
                    (acc[0] / 4.0).floor(),
                    (acc[1] / 4.0).floor(),
                    (acc[2] / 4.0).floor(),
                    (acc[3].round() / 4.0).floor() / 255.0,
                ]);
            }
        }
        Texels { w, h, px }
    }

    /// 縮めるときの面積の平均（描く画素が格子の `sx × sy` の矩形を覆う）。
    pub(crate) fn area(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> [f64; 4] {
        let mut out = [0.0; 4];
        let mut tot = 0.0;
        let (ys, ye) = (y0.floor() as i64, y1.ceil() as i64);
        let (xs, xe) = (x0.floor() as i64, x1.ceil() as i64);
        for y in ys..ye {
            let hy = (y1.min((y + 1) as f64) - y0.max(y as f64)).max(0.0);
            for x in xs..xe {
                let wx = (x1.min((x + 1) as f64) - x0.max(x as f64)).max(0.0);
                let p = self.at(x, y, false);
                for k in 0..4 {
                    out[k] += p[k] * wx * hy;
                }
                tot += wx * hy;
            }
        }
        out.map(|v| v / tot)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Filter {
    Nearest,
    Bilinear,
    /// 重みを 1/16 刻みに切り捨て、8 ビットの整数で混ぜて切り捨てる双線形
    Bilinear16,
    /// Mitchell–Netravali の (B, C)
    Bicubic(f64, f64),
}

fn cubic(x: f64, b: f64, c: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        ((12.0 - 9.0 * b - 6.0 * c) * x * x * x + (-18.0 + 12.0 * b + 6.0 * c) * x * x + (6.0 - 2.0 * b)) / 6.0
    } else if x < 2.0 {
        ((-b - 6.0 * c) * x * x * x + (6.0 * b + 30.0 * c) * x * x + (-12.0 * b - 48.0 * c) * x + (8.0 * b + 24.0 * c))
            / 6.0
    } else {
        0.0
    }
}

/// 細い線の候補（区間ごとに主軸の 1 列ごとに副軸の位置を求めて隣の 2 画素に被覆を分け、端は列にかかる長さで薄め、
/// `alpha` と色で src-over に重ねる）。区間ごとに 1 度ずつ重ねるので、重なりと継ぎ目は 2 度塗る。
pub(crate) fn hairline(w: u32, h: u32, segs: Vec<((f64, f64), (f64, f64))>, color: Px, alpha: f64) -> PixelFn {
    let n = (w * h) as usize;
    let mut acc = vec![[0.0f64; 4]; n];
    let src = pm([color[0], color[1], color[2], color[3] * alpha]);
    for ((x0, y0), (x1, y1)) in segs {
        let mut cov = vec![0.0f64; n];
        let (dx, dy) = (x1 - x0, y1 - y0);
        let xmajor = dx.abs() >= dy.abs();
        // 主軸を a、副軸を b として、a の小さい側から
        let (a0, b0, a1, b1) = if xmajor { (x0, y0, x1, y1) } else { (y0, x0, y1, x1) };
        let (a0, b0, a1, b1) = if a0 <= a1 { (a0, b0, a1, b1) } else { (a1, b1, a0, b0) };
        let slope = if (a1 - a0).abs() > 1e-12 { (b1 - b0) / (a1 - a0) } else { 0.0 };
        let mut col = a0.floor() as i64;
        while (col as f64) < a1 {
            let lo = a0.max(col as f64);
            let hi = a1.min((col + 1) as f64);
            let len = (hi - lo).max(0.0);
            let mid = (lo + hi) * 0.5;
            let b = b0 + (mid - a0) * slope - 0.5;
            let r = b.floor();
            let f = b - r;
            for (row, wgt) in [(r as i64, 1.0 - f), (r as i64 + 1, f)] {
                let (x, y) = if xmajor { (col, row) } else { (row, col) };
                if x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h {
                    cov[(y as u32 * w + x as u32) as usize] += wgt * len;
                }
            }
            col += 1;
        }
        for (i, c) in cov.iter().enumerate() {
            let c = c.min(1.0);
            if c <= 0.0 {
                continue;
            }
            let a = &mut acc[i];
            let inv = 1.0 - src[3] * c;
            for k in 0..3 {
                a[k] = src[k] * c + a[k] * inv;
            }
            a[3] = src[3] * c + a[3] * inv;
        }
    }
    Box::new(move |x, y| round_pm(acc[(y * w + x) as usize]))
}

// ---- 比べる ----

#[derive(Clone, Copy)]
struct Stats {
    max: u8,
    mean: f64,
    exact: f64,
    le1: f64,
    gt8: f64,
    /// 塗った画素（どちらかの α > 0）の数と、その中で同じ画素の割合（透明な地を数に入れない）
    painted: usize,
    painted_exact: f64,
}

fn stats(a: &Rgba, b: &Rgba) -> Option<Stats> {
    if a.w != b.w || a.h != b.h {
        return None;
    }
    let n = (a.w * a.h) as usize;
    let (mut max, mut sum, mut exact, mut le1, mut gt8) = (0u8, 0u64, 0usize, 0usize, 0usize);
    let (mut painted, mut painted_exact) = (0usize, 0usize);
    for i in 0..n {
        if a.px[i * 4 + 3] > 0 || b.px[i * 4 + 3] > 0 {
            painted += 1;
            painted_exact += usize::from(a.px[i * 4..i * 4 + 4] == b.px[i * 4..i * 4 + 4]);
        }
        let mut m = 0u8;
        for k in 0..4 {
            let d = a.px[i * 4 + k].abs_diff(b.px[i * 4 + k]);
            sum += u64::from(d);
            m = m.max(d);
        }
        max = max.max(m);
        exact += usize::from(m == 0);
        le1 += usize::from(m <= 1);
        gt8 += usize::from(m > 8);
    }
    let nf = n as f64;
    Some(Stats {
        max,
        mean: sum as f64 / (nf * 4.0),
        exact: exact as f64 * 100.0 / nf,
        le1: le1 as f64 * 100.0 / nf,
        gt8: gt8 as f64 * 100.0 / nf,
        painted,
        painted_exact: if painted == 0 { 100.0 } else { painted_exact as f64 * 100.0 / painted as f64 },
    })
}

fn fmt_stats(s: Option<Stats>) -> String {
    match s {
        None => "大きさが違う".into(),
        Some(s) if s.max == 0 => "同じ".into(),
        Some(s) => {
            format!(
                "最大 {}・平均 {:.2}・同じ {:.1}%・±1 {:.1}%・8 超 {:.2}%・塗った {} 画素で同じ {:.1}%",
                s.max, s.mean, s.exact, s.le1, s.gt8, s.painted, s.painted_exact
            )
        }
    }
}

/// 行で揺れる列の数（行 0 と違う画素を持つ列）。
fn row_variation(img: &Rgba) -> u32 {
    let w = img.w as usize;
    let mut cols = 0;
    for x in 0..w {
        let first = &img.px[x * 4..x * 4 + 4];
        if (1..img.h as usize).any(|y| &img.px[(y * w + x) * 4..(y * w + x) * 4 + 4] != first) {
            cols += 1;
        }
    }
    cols
}

fn model_image(m: &Model, w: u32, h: u32) -> Rgba {
    let mut img = Rgba::transparent(w, h);
    for y in 0..h {
        for x in 0..w {
            let v = (m.f)(x, y);
            let i = ((y * w + x) * 4) as usize;
            img.px[i..i + 4].copy_from_slice(&v);
        }
    }
    img
}

fn px_at(img: &Rgba, x: u32, y: u32) -> String {
    if x >= img.w || y >= img.h {
        return "—".into();
    }
    let i = ((y * img.w + x) * 4) as usize;
    let p = &img.px[i..i + 4];
    format!("({},{},{},{})", p[0], p[1], p[2], p[3])
}

/// 1 つの絵の試しの結果。
struct Done {
    resvg: Result<Rgba, String>,
    chrome: Result<Rgba, String>,
    resvg_ref: Option<Result<Rgba, String>>,
    chrome_ref: Option<Result<Rgba, String>>,
    models: Vec<Rgba>,
}

fn draw(
    resvg: &Resvg,
    chrome: Option<&Chrome>,
    body: &str,
    file: &Path,
    w: u32,
    h: u32,
    work: &Path,
) -> (Result<Rgba, String>, Result<Rgba, String>) {
    let r = resvg.render(body.as_bytes(), 1.0).map(|o| o.img);
    let c = match chrome {
        Some(ch) => ch.render(file, w, h, (w as f32, h as f32), work).map(|(img, _)| img),
        None => Err("Chrome がない".into()),
    };
    (r, c)
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// 乗算しない RGBA8 の画素を PNG の data: の URL にする（画像の試し）。
pub(crate) fn png_data_url(w: u32, h: u32, straight: &[[u8; 4]]) -> String {
    let mut bytes = Vec::new();
    {
        let mut e = png::Encoder::new(&mut bytes, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let flat: Vec<u8> = straight.iter().flatten().copied().collect();
        if let Ok(mut wr) = e.write_header() {
            let _ = wr.write_image_data(&flat);
        }
    }
    format!("data:image/png;base64,{}", b64(&bytes))
}

/// 絵を見る頁の 1 枚（拡大して並べる）。
fn img_tag(path: &Path, label: &str, w: u32, h: u32) -> String {
    let data = std::fs::read(path).map(|b| b64(&b)).unwrap_or_default();
    let scale = (256 / w.max(h)).clamp(1, 16);
    format!(
        "<figure><img src=\"data:image/png;base64,{data}\" width=\"{}\" height=\"{}\"><figcaption>{label}</figcaption></figure>",
        w * scale,
        h * scale
    )
}

/// 照らしの組の名前と文書の頭（m3・m4 で共有する）。
pub(crate) struct SetText {
    /// 組の名前（`m3`・`m4`）。絵・頁・結果の置き場の名前に使う
    pub(crate) key: &'static str,
    /// README.md の頭（見出しと説明。Chrome の版の前まで）
    pub(crate) intro: &'static str,
    /// 頁の題と見出し
    pub(crate) page_title: &'static str,
    pub(crate) page_heading: &'static str,
}

const M3_TEXT: SetText = SetText {
    key: "m3",
    intro: "# M3 の照らし（試しの SVG）\n\n`cargo run -p sumie-tools --release -- probe --set m3` が作って描いた結果（roadmap M3 の依頼文。\
         ADR-113 (9)）。resvg は Kura の設定の 0.48.1（画像は描かない）、Chrome はヘッドレス（`--disable-gpu`）。試しの SVG は\n\
         このリポジトリのために書いたもの（MIT OR Apache-2.0）。絵を並べた頁は `local/decide/m3-diff-examples.html`（git の外）。\n\n\
         絵の試しの差は乗算済みの RGBA8 の成分の差：最大・平均・同じ画素の割合・どの成分も ±1 の内の割合・8/255 を超える画素の割合。\
         「候補」は道具の中で画素ごとに求めた式（`crates/sumie-tools/src/probe_m3.rs`・`probe_m3_cases.rs`・`probe_m3_more.rs`）。\n",
    page_title: "M3 の差の例",
    page_heading: "M3 の差の例（resvg・Chrome・候補の式）",
};

/// `filter` があれば名前にそれを含む試しだけを描き、表は `local/probe/m3-filter.md` に書く（README と頁は書き換えない）。
pub fn run(out: &Path, root: &Path, filter: Option<&str>) -> Result<(), String> {
    run_set(&M3_TEXT, crate::probe_m3_cases::shots(), crate::probe_m3_cases::points(), out, root, filter)
}

/// 絵の試しと点の試しを描いて、表・頁・結果を書く。
pub(crate) fn run_set(
    text: &SetText,
    shots: Vec<Shot>,
    points: Vec<crate::probe::Probe>,
    out: &Path,
    root: &Path,
    filter: Option<&str>,
) -> Result<(), String> {
    let key = text.key;
    let keep = |name: &str| filter.is_none_or(|f| name.contains(f));
    let shots: Vec<Shot> = shots.into_iter().filter(|s| keep(s.name)).collect();
    let points: Vec<_> = points.into_iter().filter(|p| keep(p.name)).collect();
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let imgdir = root.join(format!("local/decide/{key}"));
    std::fs::create_dir_all(&imgdir).map_err(|e| e.to_string())?;
    let work = root.join(format!("local/probe/work-{key}-{}", std::process::id()));
    let chrome = Chrome::find().ok();
    let version = chrome.as_ref().map(|c| c.version.clone()).unwrap_or_else(|| "（Chrome がない）".into());

    // 絵の試しを並べて描く（Chrome は 1 枚ずつ起動するので 8 並び）
    for s in &shots {
        std::fs::write(out.join(format!("{}.svg", s.name)), &s.body).map_err(|e| e.to_string())?;
    }
    let results: Mutex<Vec<Option<Done>>> = Mutex::new((0..shots.len()).map(|_| None).collect());
    let next = Mutex::new(0usize);
    std::thread::scope(|sc| {
        for _ in 0..8 {
            sc.spawn(|| {
                let resvg = Resvg::new(&Fonts::None);
                loop {
                    let i = {
                        let mut n = next.lock().unwrap_or_else(|e| e.into_inner());
                        let i = *n;
                        *n += 1;
                        i
                    };
                    let Some(s) = shots.get(i) else { break };
                    let file = out.join(format!("{}.svg", s.name));
                    let (r, c) = draw(&resvg, chrome.as_ref(), &s.body, &file, s.w, s.h, &work.join(s.name));
                    let (rr, cr) = match &s.reference {
                        Some(body) => {
                            let rf = work.join(format!("{}.ref.svg", s.name));
                            let _ = std::fs::create_dir_all(&work);
                            let _ = std::fs::write(&rf, body);
                            let (a, b) = draw(
                                &resvg,
                                chrome.as_ref(),
                                body,
                                &rf,
                                s.w,
                                s.h,
                                &work.join(format!("{}-ref", s.name)),
                            );
                            (Some(a), Some(b))
                        }
                        None => (None, None),
                    };
                    let models = s.models.iter().map(|m| model_image(m, s.w, s.h)).collect();
                    let d = Done { resvg: r, chrome: c, resvg_ref: rr, chrome_ref: cr, models };
                    let mut v = results.lock().unwrap_or_else(|e| e.into_inner());
                    v[i] = Some(d);
                    eprintln!("{}", s.name);
                }
            });
        }
    });
    let results = results.into_inner().unwrap_or_else(|e| e.into_inner());

    let mut md = String::from(text.intro);
    let _ = writeln!(md, "\nChrome：{version}\n");
    let mut html =
        format!("<!doctype html><html lang=\"ja\"><head><meta charset=\"utf-8\"><title>{}</title>", text.page_title);
    html.push_str(
        "<style>\
         body{font:14px/1.5 system-ui,sans-serif;margin:16px;background:#fff;color:#111}\
         section{border-top:1px solid #ccc;padding:8px 0}figure{display:inline-block;margin:4px 8px 4px 0;vertical-align:top}\
         img{image-rendering:pixelated;background:repeating-conic-gradient(#ddd 0 25%,#fff 0 50%) 0 0/16px 16px;border:1px solid #999}\
         figcaption{font-size:12px;max-width:260px}table{border-collapse:collapse}td,th{border:1px solid #ccc;padding:2px 6px;font-size:12px}\
         </style></head><body>",
    );
    let _ = write!(html, "<h1>{}</h1>", text.page_heading);
    let _ = write!(html, "<p>Chrome：{version}。差は乗算済みの RGBA8。</p>");
    let mut lines = String::new();
    let mut group = "";
    let mut need_head = false;
    const SHOT_HEAD: &str =
        "| 試し | 何を見るか | resvg と Chrome | 候補との差（resvg ／ Chrome） |\n|---|---|---|---|\n";
    for (s, d) in shots.iter().zip(results.iter()) {
        let Some(d) = d else { continue };
        if s.group != group {
            group = s.group;
            let _ = write!(md, "\n## {group}（絵）\n\n");
            let _ = write!(html, "<h2>{group}</h2>");
            need_head = true;
        }
        if need_head {
            md.push_str(SHOT_HEAD);
            need_head = false;
        }
        let save = |img: &Rgba, tag: &str| {
            // 候補の名前の「/」は道の区切りになるので換える（1 回目のレビュー：絵が黙って書けなかった）
            let tag = tag.replace(['/', '\\'], "-");
            let p = imgdir.join(format!("{}-{tag}.png", s.name));
            let _ = write_png(&p, img);
            p
        };
        let rc = match (&d.resvg, &d.chrome) {
            (Ok(a), Ok(b)) => fmt_stats(stats(a, b)),
            (Err(e), _) => format!("resvg：{e}"),
            (_, Err(e)) => format!("Chrome：{e}"),
        };
        let mut cand = Vec::new();
        for (m, img) in s.models.iter().zip(&d.models) {
            let r = d.resvg.as_ref().ok().map(|a| fmt_stats(stats(a, img))).unwrap_or_else(|| "—".into());
            let c = d.chrome.as_ref().ok().map(|a| fmt_stats(stats(a, img))).unwrap_or_else(|| "—".into());
            cand.push(format!("**{}**：{r} ／ {c}", m.name));
        }
        if let (Some(rr), Some(cr)) = (&d.resvg_ref, &d.chrome_ref) {
            let r = match (&d.resvg, rr) {
                (Ok(a), Ok(b)) => fmt_stats(stats(a, b)),
                _ => "—".into(),
            };
            let c = match (&d.chrome, cr) {
                (Ok(a), Ok(b)) => fmt_stats(stats(a, b)),
                _ => "—".into(),
            };
            cand.push(format!("**同じ相手の基準の絵**：{r} ／ {c}"));
        }
        if s.rows_equal {
            let r = d.resvg.as_ref().map(|i| row_variation(i).to_string()).unwrap_or_else(|_| "—".into());
            let c = d.chrome.as_ref().map(|i| row_variation(i).to_string()).unwrap_or_else(|_| "—".into());
            cand.push(format!("**行で揺れる列**：{r} ／ {c}"));
        }
        let _ = writeln!(
            md,
            "| `{}` | {} | {} | {} |",
            s.name,
            s.what.replace('|', "\\|"),
            rc,
            if cand.is_empty() { "—".into() } else { cand.join("<br>") }
        );
        // 頁
        let _ = write!(html, "<section><h3>{}</h3><p>{}</p><p>resvg と Chrome：{rc}</p>", s.name, s.what);
        if !cand.is_empty() {
            let _ = write!(html, "<p>{}</p>", cand.join("<br>").replace("**", ""));
        }
        let mut figs = String::new();
        if let Ok(i) = &d.resvg {
            figs += &img_tag(&save(i, "resvg"), "resvg", s.w, s.h);
        }
        if let Ok(i) = &d.chrome {
            figs += &img_tag(&save(i, "chrome"), "Chrome", s.w, s.h);
        }
        for (m, img) in s.models.iter().zip(&d.models) {
            figs += &img_tag(&save(img, m.name), &format!("候補：{}", m.name), s.w, s.h);
        }
        if let Some(Ok(i)) = &d.resvg_ref {
            figs += &img_tag(&save(i, "resvg-ref"), "resvg の基準の絵", s.w, s.h);
        }
        if let Some(Ok(i)) = &d.chrome_ref {
            figs += &img_tag(&save(i, "chrome-ref"), "Chrome の基準の絵", s.w, s.h);
        }
        let _ = write!(html, "{figs}");
        if !s.samples.is_empty() {
            let mut head = String::from("| 点 | resvg | Chrome |");
            let mut sep = String::from("|---|---|---|");
            let _ = write!(html, "<table><tr><th>点</th><th>resvg</th><th>Chrome</th>");
            for m in &s.models {
                let _ = write!(head, " {} |", m.name);
                sep.push_str("---|");
                let _ = write!(html, "<th>{}</th>", m.name);
            }
            let _ = write!(html, "</tr>");
            let _ = write!(md, "\n`{}` の点の値（乗算済みの RGBA）：\n\n{head}\n{sep}\n", s.name);
            for (pn, x, y) in &s.samples {
                let r = d.resvg.as_ref().map(|i| px_at(i, *x, *y)).unwrap_or_else(|_| "—".into());
                let c = d.chrome.as_ref().map(|i| px_at(i, *x, *y)).unwrap_or_else(|_| "—".into());
                let mut row = format!("| {pn}（{x},{y}） | {r} | {c} |");
                let _ = write!(html, "<tr><td>{pn}（{x},{y}）</td><td>{r}</td><td>{c}</td>");
                for img in &d.models {
                    let v = px_at(img, *x, *y);
                    let _ = write!(row, " {v} |");
                    let _ = write!(html, "<td>{v}</td>");
                }
                let _ = writeln!(md, "{row}");
                let _ = write!(html, "</tr>");
            }
            let _ = write!(html, "</table>");
            md.push('\n');
            // 点の値の表のあとは、次の試しの前に表の頭を立て直す
            need_head = true;
        }
        let _ = write!(html, "</section>");
        let mut l = Line::new().str("group", s.group).str("name", s.name).str("resvg_chrome", rc.as_str());
        for (m, img) in s.models.iter().zip(&d.models) {
            let c = d.chrome.as_ref().ok().and_then(|a| stats(a, img)).map(|s| s.mean).unwrap_or(-1.0);
            l = l.str(&format!("model:{}", m.name), format!("{c:.3}"));
        }
        lines.push_str(&l.to_json());
        lines.push('\n');
    }

    // 点の試し
    let mut group = "";
    for p in &points {
        let file = out.join(format!("{}.svg", p.name));
        std::fs::write(&file, &p.body).map_err(|e| e.to_string())?;
    }
    let judged: Mutex<Vec<Option<(String, String)>>> = Mutex::new((0..points.len()).map(|_| None).collect());
    let next = Mutex::new(0usize);
    std::thread::scope(|sc| {
        for _ in 0..8 {
            sc.spawn(|| {
                let resvg = Resvg::new(&Fonts::None);
                loop {
                    let i = {
                        let mut n = next.lock().unwrap_or_else(|e| e.into_inner());
                        let i = *n;
                        *n += 1;
                        i
                    };
                    let Some(p) = points.get(i) else { break };
                    let file = out.join(format!("{}.svg", p.name));
                    let (r, c) = draw(&resvg, chrome.as_ref(), &p.body, &file, 100, 100, &work.join(p.name));
                    let r = match r {
                        Ok(img) => judge(&img, p),
                        Err(e) => format!("誤り（{e}）"),
                    };
                    let c = match c {
                        Ok(img) => judge(&img, p),
                        Err(e) => format!("誤り（{e}）"),
                    };
                    let mut v = judged.lock().unwrap_or_else(|e| e.into_inner());
                    v[i] = Some((r, c));
                }
            });
        }
    });
    let judged = judged.into_inner().unwrap_or_else(|e| e.into_inner());
    let _ =
        write!(html, "<h2>点の試し</h2><table><tr><th>試し</th><th>何を見るか</th><th>resvg</th><th>Chrome</th></tr>");
    for (p, j) in points.iter().zip(judged) {
        let Some((r, c)) = j else { continue };
        if p.group != group {
            group = p.group;
            let _ = write!(md, "\n## {group}（点）\n\n| 試し | 何を見るか | resvg | Chrome |\n|---|---|---|---|\n");
        }
        let mark = if r == c { "" } else { "（違う）" };
        let _ = writeln!(md, "| `{}` | {} | {r} | {c}{mark} |", p.name, p.what.replace('|', "\\|"));
        let _ = write!(html, "<tr><td>{}</td><td>{}</td><td>{r}</td><td>{c}{mark}</td></tr>", p.name, p.what);
        let l =
            Line::new().str("group", p.group).str("name", p.name).str("resvg", r.as_str()).str("chrome", c.as_str());
        lines.push_str(&l.to_json());
        lines.push('\n');
    }
    let _ = write!(html, "</table></body></html>");
    let _ = std::fs::remove_dir_all(&work);
    if filter.is_some() {
        let part = root.join(format!("local/probe/{key}-filter.md"));
        std::fs::write(&part, md).map_err(|e| e.to_string())?;
        println!("{} を書いた（絞り込み）", part.display());
        return Ok(());
    }
    std::fs::write(out.join("README.md"), md).map_err(|e| e.to_string())?;
    let page = root.join(format!("local/decide/{key}-diff-examples.html"));
    std::fs::write(&page, html).map_err(|e| e.to_string())?;
    let res = root.join(format!("local/probe/result-{key}.jsonl"));
    std::fs::create_dir_all(res.parent().ok_or("親がない")?).map_err(|e| e.to_string())?;
    std::fs::write(&res, lines).map_err(|e| e.to_string())?;
    println!("{}・{}・{} を書いた", out.join("README.md").display(), page.display(), res.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conical_matches_simple_radial() {
        // 焦点が中心で fr = 0 なら距離 ÷ 半径
        let t = conical((80.0, 50.0), (50.0, 50.0), 0.0, (50.0, 50.0), 40.0).unwrap();
        assert!((t - 0.75).abs() < 1e-12);
        // fr = 10 なら (d − 10) ÷ 30
        let t = conical((80.0, 50.0), (50.0, 50.0), 10.0, (50.0, 50.0), 40.0).unwrap();
        assert!((t - 20.0 / 30.0).abs() < 1e-12);
    }

    #[test]
    fn spread_modes() {
        assert_eq!(spread(1.25, Spread::Repeat), 0.25);
        assert_eq!(spread(1.25, Spread::Reflect), 0.75);
        assert_eq!(spread(-0.25, Spread::Reflect), 0.25);
        assert_eq!(spread(1.25, Spread::Pad), 1.0);
    }

    #[test]
    fn b64_matches_known() {
        assert_eq!(b64(b"Man"), "TWFu");
        assert_eq!(b64(b"Ma"), "TWE=");
        assert_eq!(b64(b"M"), "TQ==");
    }

    #[test]
    fn shots_and_points_have_unique_names_and_parse() {
        let mut names: Vec<&str> = crate::probe_m3_cases::shots().iter().map(|s| s.name).collect();
        names.extend(crate::probe_m3_cases::points().iter().map(|p| p.name));
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(n, names.len(), "試しの名前が重なる");
        for s in crate::probe_m3_cases::shots() {
            let opt = resvg::usvg::roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
            assert!(resvg::usvg::roxmltree::Document::parse_with_options(&s.body, opt).is_ok(), "{}", s.name);
        }
        for p in crate::probe_m3_cases::points() {
            let opt = resvg::usvg::roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
            assert!(resvg::usvg::roxmltree::Document::parse_with_options(&p.body, opt).is_ok(), "{}", p.name);
        }
    }
}
