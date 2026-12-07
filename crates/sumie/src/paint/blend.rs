//! 層の合成（不透明度と混ぜ方。W3C Compositing 1・2。ADR-114）。
//!
//! - 不透明度は四捨五入した 8 ビット（`op8`）。0 は何も重ねない
//! - normal で 0 < `op8` < 255 は、Chrome（`--disable-gpu`）の値から求めた 256 分の 1 の形で重ねる（ADR-121 (3)）：
//!   `sc = op8 + 1`・`p = 0xFFFF − αs·sc`・`inv = (p + (p >> 8)) >> 8` として、どの成分も `(s·sc + d·inv) >> 8`
//! - normal で `op8` = 255 は source-over（整数）。ほかの混ぜ方は、層の乗算済みの画素に [`div255`] で不透明度を掛け、
//!   地と上の乗算済みの 8 ビットから乗算しない色に戻し、W3C の式
//!   `co = αs(1 − αb)Cs + αsαb B(Cb, Cs) + (1 − αs)αb Cb`・`αo = αs + αb − αsαb` を `f64` で求めて四捨五入する（単位 A の
//!   照らしで Chrome と全画素が同じ候補。difference と exclusion は ±1）
//! - plus-lighter は乗算済みの和を 255 で頭打ちにする

use crate::math;
use crate::paint::div255;
use crate::style::computed::{BLEND_HUE, BLEND_NORMAL, BLEND_PLUS_LIGHTER};

/// 層の画素の並び `src` を、地の並び `dst`（同じ長さの RGBA8 乗算済み）に不透明度 `op8` と混ぜ方 `blend` で重ねる。
pub(crate) fn composite(dst: &mut [u8], src: &[u8], op8: u8, blend: u8) {
    let n = dst.len().min(src.len()) / 4;
    for p in 0..n {
        let at = p.saturating_mul(4);
        let (Some(d), Some(s)) = (dst.get_mut(at..at.saturating_add(4)), src.get(at..at.saturating_add(4))) else {
            break;
        };
        if op8 == 0 {
            break;
        }
        if blend == BLEND_NORMAL && op8 < 255 {
            normal_with_opacity(d, s, op8);
            continue;
        }
        let mut sp = [0u32; 4];
        for (k, v) in sp.iter_mut().enumerate() {
            let x = u32::from(s.get(k).copied().unwrap_or(0));
            *v = if op8 == 255 { x } else { div255(x.saturating_mul(u32::from(op8))) };
        }
        if sp[3] == 0 {
            continue;
        }
        let mut dp = [0u32; 4];
        for (k, v) in dp.iter_mut().enumerate() {
            *v = u32::from(d.get(k).copied().unwrap_or(0));
        }
        let out = if blend == BLEND_PLUS_LIGHTER {
            let mut o = [0u32; 4];
            for (k, v) in o.iter_mut().enumerate() {
                *v = sp.get(k).copied().unwrap_or(0).saturating_add(dp.get(k).copied().unwrap_or(0)).min(255);
            }
            o
        } else if blend == BLEND_NORMAL || dp[3] == 0 {
            over(sp, dp)
        } else {
            mix(sp, dp, blend)
        };
        for (k, v) in d.iter_mut().enumerate() {
            *v = u8::try_from(out.get(k).copied().unwrap_or(0)).unwrap_or(u8::MAX);
        }
    }
}

/// normal の層を不透明度 `op8`（1〜254）で重ねる（Chrome の値から求めた 256 分の 1 の形。ADR-121 (3)）。
fn normal_with_opacity(d: &mut [u8], s: &[u8], op8: u8) {
    let sc = u32::from(op8).saturating_add(1);
    let sa = u32::from(s.get(3).copied().unwrap_or(0));
    if sa == 0 {
        return;
    }
    let p = 0xFFFFu32.saturating_sub(sa.saturating_mul(sc));
    let inv = p.saturating_add(p >> 8) >> 8;
    for (k, v) in d.iter_mut().enumerate() {
        let sk = u32::from(s.get(k).copied().unwrap_or(0));
        let o = sk.saturating_mul(sc).saturating_add(u32::from(*v).saturating_mul(inv)) >> 8;
        *v = u8::try_from(o.min(255)).unwrap_or(u8::MAX);
    }
}

/// source-over（乗算済みの 8 ビット）。
fn over(s: [u32; 4], d: [u32; 4]) -> [u32; 4] {
    let inv = 255u32.saturating_sub(s[3]);
    let mut o = [0u32; 4];
    for (k, v) in o.iter_mut().enumerate() {
        let sk = s.get(k).copied().unwrap_or(0);
        let dk = d.get(k).copied().unwrap_or(0);
        *v = sk.saturating_add(div255(dk.saturating_mul(inv))).min(255);
    }
    o
}

/// 混ぜ方の一般の式（乗算済みの 8 ビットの地 `d` と上 `s`。どちらも α > 0）。
fn mix(s: [u32; 4], d: [u32; 4], blend: u8) -> [u32; 4] {
    let a_s = f64::from(s[3]) / 255.0;
    let a_b = f64::from(d[3]) / 255.0;
    let un = |p: [u32; 4]| -> [f64; 3] {
        let a = f64::from(p[3]);
        [f64::from(p[0]) / a, f64::from(p[1]) / a, f64::from(p[2]) / a]
    };
    let cs = un(s);
    let cb = un(d);
    let b = blend_color(blend, cb, cs);
    let ao = a_s + a_b - a_s * a_b;
    let mut o = [0u32; 4];
    for k in 0..3usize {
        let (csk, cbk, bk) = (pick(cs, k), pick(cb, k), pick(b, k));
        let co = a_s * (1.0 - a_b) * csk + a_s * a_b * bk + (1.0 - a_s) * a_b * cbk;
        if let Some(v) = o.get_mut(k) {
            *v = to8(co * 255.0);
        }
    }
    o[3] = to8(ao * 255.0);
    // 乗算済みの色は α を超えない
    let a = o[3];
    for k in 0..3usize {
        if let Some(v) = o.get_mut(k) {
            *v = (*v).min(a);
        }
    }
    o
}

fn pick(c: [f64; 3], k: usize) -> f64 {
    c.get(k).copied().unwrap_or(0.0)
}

/// 四捨五入して 0〜255 に切り詰める。
fn to8(v: f64) -> u32 {
    let r = math::clamp(v, 0.0, 255.0).round();
    if r.is_nan() { 0 } else { r as u32 }
}

/// 混ぜ方の関数 B(Cb, Cs)（乗算しない色。0〜1）。
pub(crate) fn blend_color(blend: u8, cb: [f64; 3], cs: [f64; 3]) -> [f64; 3] {
    if blend >= BLEND_HUE {
        return nonseparable(blend, cb, cs);
    }
    let mut o = [0.0f64; 3];
    for (k, v) in o.iter_mut().enumerate() {
        *v = separable(blend, pick(cb, k), pick(cs, k));
    }
    o
}

/// 分離できる混ぜ方（表の順：1 multiply・2 screen・3 overlay・4 darken・5 lighten・6 color-dodge・7 color-burn・
/// 8 hard-light・9 soft-light・10 difference・11 exclusion）。
fn separable(blend: u8, b: f64, s: f64) -> f64 {
    match blend {
        1 => b * s,
        2 => b + s - b * s,
        3 => hard_light(s, b),
        4 => math::min(b, s),
        5 => math::max(b, s),
        6 => {
            if b == 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                math::min(1.0, b / (1.0 - s))
            }
        }
        7 => {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                1.0 - math::min(1.0, (1.0 - b) / s)
            }
        }
        8 => hard_light(b, s),
        9 => {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let dd = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (dd - b)
            }
        }
        10 => {
            let d = b - s;
            if d < 0.0 { -d } else { d }
        }
        11 => b + s - 2.0 * b * s,
        _ => s,
    }
}

fn hard_light(b: f64, s: f64) -> f64 {
    if s <= 0.5 {
        b * 2.0 * s
    } else {
        let t = 2.0 * s - 1.0;
        b + t - b * t
    }
}

fn lum(c: [f64; 3]) -> f64 {
    0.3 * pick(c, 0) + 0.59 * pick(c, 1) + 0.11 * pick(c, 2)
}

fn clip_color(c: [f64; 3]) -> [f64; 3] {
    let l = lum(c);
    let n = math::min(math::min(pick(c, 0), pick(c, 1)), pick(c, 2));
    let x = math::max(math::max(pick(c, 0), pick(c, 1)), pick(c, 2));
    let mut c = c;
    if n < 0.0 {
        let den = l - n;
        c = c.map(|v| if den > 0.0 { l + (v - l) * l / den } else { l });
    }
    if x > 1.0 {
        let den = x - l;
        c = c.map(|v| if den > 0.0 { l + (v - l) * (1.0 - l) / den } else { l });
    }
    c
}

fn set_lum(c: [f64; 3], l: f64) -> [f64; 3] {
    let d = l - lum(c);
    clip_color(c.map(|v| v + d))
}

fn sat(c: [f64; 3]) -> f64 {
    math::max(math::max(pick(c, 0), pick(c, 1)), pick(c, 2)) - math::min(math::min(pick(c, 0), pick(c, 1)), pick(c, 2))
}

/// SetSat（W3C Compositing 1 §10.2）。成分を小さい順に並べる（同じ値は番号の順）。
fn set_sat(c: [f64; 3], s: f64) -> [f64; 3] {
    let (c0, c1, c2) = (pick(c, 0), pick(c, 1), pick(c, 2));
    // 小・中・大の番号（比べるのは 3 つだけなので決まった手順で）
    let (mut mn, mut md, mut mx) = (0usize, 1usize, 2usize);
    let val = |i: usize| match i {
        0 => c0,
        1 => c1,
        _ => c2,
    };
    if val(md) < val(mn) {
        core::mem::swap(&mut mn, &mut md);
    }
    if val(mx) < val(md) {
        core::mem::swap(&mut md, &mut mx);
    }
    if val(md) < val(mn) {
        core::mem::swap(&mut mn, &mut md);
    }
    let mut o = [0.0f64; 3];
    if val(mx) > val(mn) {
        if let Some(v) = o.get_mut(md) {
            *v = (val(md) - val(mn)) * s / (val(mx) - val(mn));
        }
        if let Some(v) = o.get_mut(mx) {
            *v = s;
        }
    }
    o
}

/// 分離できない混ぜ方（12 hue・13 saturation・14 color・15 luminosity）。
fn nonseparable(blend: u8, cb: [f64; 3], cs: [f64; 3]) -> [f64; 3] {
    match blend.saturating_sub(BLEND_HUE) {
        0 => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        1 => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        2 => set_lum(cs, lum(cb)),
        _ => set_lum(cb, lum(cs)),
    }
}

#[cfg(test)]
mod tests;
