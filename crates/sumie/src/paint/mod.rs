//! 段 6 の一部：塗り（architecture.md §6.3）。画素は RGBA8 の乗算済み。合成は整数で、255 で割る丸めは [`div255`] の 1 つ。
//! 単色の source-over と、細い線の単色の画素の合成（256 分の 1 の形。[`blend_span_hair`]。ADR-185 (4)）と、層の合成（不透明度と
//! 混ぜ方。[`blend`]）。

pub(crate) mod blend;
pub(crate) mod grad;

/// `x / 255` の四捨五入（`x ≤ 255 · 255`。`(x + 128 + ((x + 128) >> 8)) >> 8` はこの範囲で正しく丸める）。
pub(crate) fn div255(x: u32) -> u32 {
    let y = x.saturating_add(128);
    y.saturating_add(y >> 8) >> 8
}

/// 1/16 の重みの双線形（左上の画素 (x0, y0) と重み sx・sy（0〜15）。`read` は画素の 4 成分（0〜255）を返し、重み 0 の画素は
/// 読まない）。重みの積の和は 256 なので、足してから 8 ビット切り捨てる（0〜255）。
pub(crate) fn mix16(read: impl Fn(i64, i64) -> [u32; 4], x0: i64, y0: i64, sx: u32, sy: u32) -> [u32; 4] {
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
        for (c, v) in acc.iter_mut().zip(read(x0.saturating_add(dx), y0.saturating_add(dy))) {
            *c = c.saturating_add(v.saturating_mul(wt));
        }
    }
    acc.map(|c| c.wrapping_shr(8))
}

/// 単色（r・g・b は 0〜255、α は 0〜1。乗算しない）を乗算済みの 8 ビットにする（α は `round(255 α)`、色は
/// `round(c · α)`。どれも 0〜255 に切り詰める。色の成分は α 以下になる）。
pub(crate) fn premultiply(c: [f64; 4]) -> [u8; 4] {
    let clamp = |v: f64, hi: f64| {
        if v.is_nan() || v <= 0.0 {
            0.0
        } else if v >= hi {
            hi
        } else {
            v
        }
    };
    let a = clamp(c[3], 1.0);
    let ch = |v: f64| clamp((clamp(v, 255.0) * a).round(), 255.0) as u8;
    [ch(c[0]), ch(c[1]), ch(c[2]), clamp((a * 255.0).round(), 255.0) as u8]
}

/// 乗算済みの色 `src` を被覆 `cov`（0〜255）で、画素の並び `dst`（RGBA8 乗算済みが `len` 個続くもの）に source-over で重ねる。
pub(crate) fn blend_span(dst: &mut [u8], src: [u8; 4], cov: u8) {
    let c = u32::from(cov);
    let s = src.map(|v| div255(u32::from(v).saturating_mul(c)));
    if s[3] == 0 {
        return;
    }
    let inv = 255u32.saturating_sub(s[3]);
    for (i, d) in dst.iter_mut().enumerate() {
        let sk = s.get(i & 3).copied().unwrap_or(0);
        let v = sk.saturating_add(div255(u32::from(*d).saturating_mul(inv)));
        *d = u8::try_from(v).unwrap_or(u8::MAX);
    }
}

/// 細い線の単色の画素（ADR-185）。Chrome の細い線の 1 画素ずつの合成を画素から求めた式で、色によって 2 つに分かれる：
/// - 不透明で黒でない色（`src_a = 255` で `src ≠ (0, 0, 0, 255)`）：被覆を `X = cov + ⌊cov / 128⌋`（0〜256）にして、
///   どの成分も `d' = ⌊(src_k × X + d_k × (256 − X)) / 256⌋` で寄せる（`X = 256` で `src`、`X = 0` で `d`）
/// - そのほか（不透明の黒と、半透明の色）：`s_k = ⌊src_k × (cov + 1) / 256⌋` に掛け、`d' = s + ⌊d × (256 − s_a) / 256⌋`
///   で重ねる（255 を超えない：`s_k ≤ s_a` で、`d ≤ 255` なら `⌊255 × (256 − s_a) / 256⌋ = 255 − s_a`）
///
/// どちらも乗算済みのまま（色 ≤ α）を保つ。
pub(crate) fn blend_span_hair(dst: &mut [u8], src: [u8; 4], cov: u8) {
    if cov == 0 {
        return;
    }
    if src[3] == u8::MAX && src != [0, 0, 0, u8::MAX] {
        let x = u32::from(cov).saturating_add(u32::from(cov >> 7));
        let inv = 256u32.saturating_sub(x);
        for (i, d) in dst.iter_mut().enumerate() {
            let sk = u32::from(src.get(i & 3).copied().unwrap_or(0));
            let v = sk.saturating_mul(x).saturating_add(u32::from(*d).saturating_mul(inv)) >> 8;
            *d = u8::try_from(v).unwrap_or(u8::MAX);
        }
        return;
    }
    let c = u32::from(cov).saturating_add(1);
    let s = src.map(|v| u32::from(v).saturating_mul(c) >> 8);
    if s[3] == 0 {
        return;
    }
    let inv = 256u32.saturating_sub(s[3]);
    for (i, d) in dst.iter_mut().enumerate() {
        let sk = s.get(i & 3).copied().unwrap_or(0);
        let v = sk.saturating_add(u32::from(*d).saturating_mul(inv) >> 8);
        *d = u8::try_from(v).unwrap_or(u8::MAX);
    }
}

#[cfg(test)]
mod tests;
