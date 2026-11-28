//! 試験の小さな画像のデコーダ（M3 の C7。ADR-172）：無圧縮（stored）の deflate だけを読む PNG。
//!
//! 8 ビットの RGBA（色の型 6）・RGB（2）・灰（0）・灰と α（4）、インターレースなし、行のフィルタ 0〜4。zlib の圧縮のない塊
//! （BTYPE = 00）だけを読む（`zlib.compress(raw, 0)` が書く形）。ほかの形は `None`。Chrome も同じ PNG を読むので、同じ SVG を
//! sumie の試験（ゴールデン）と Chrome の照らしの両方に使える。乗算は `(c × a + 127) / 255`（Chrome の絵と同じ）。
//!
//! 信用しない入力として読む（ファズが呼ぶ）。落ちない・あふれない。

/// 識別子（報告と版に入る）。
pub const ID: &str = "sumie-testkit/png-stored/1";

/// 1 つの画像の画素の数の上限（試験の画像は小さい）。
const MAX_PIXELS: u64 = 1 << 22;

struct Header {
    w: u32,
    h: u32,
    channels: usize,
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// チャンクを順に返す（型と中身）。
fn chunks(d: &[u8]) -> Option<Vec<([u8; 4], &[u8])>> {
    if d.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 8usize;
    while i < d.len() {
        let len = be32(d, i)? as usize;
        let t = d.get(i.checked_add(4)?..i.checked_add(8)?)?;
        let body = d.get(i.checked_add(8)?..i.checked_add(8)?.checked_add(len)?)?;
        out.push(([t[0], t[1], t[2], t[3]], body));
        i = i.checked_add(12)?.checked_add(len)?;
        if t == b"IEND" {
            break;
        }
    }
    Some(out)
}

fn header(cs: &[([u8; 4], &[u8])]) -> Option<Header> {
    let (t, b) = cs.first()?;
    if t != b"IHDR" || b.len() != 13 {
        return None;
    }
    let (w, h) = (be32(b, 0)?, be32(b, 4)?);
    let (depth, color, comp, filter, inter) = (b[8], b[9], b[10], b[11], b[12]);
    let channels = match color {
        0 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    if depth != 8 || comp != 0 || filter != 0 || inter != 0 || w == 0 || h == 0 {
        return None;
    }
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    Some(Header { w, h, channels })
}

/// zlib の stored の塊だけを解く。
fn inflate_stored(z: &[u8]) -> Option<Vec<u8>> {
    let (cmf, flg) = (*z.first()?, *z.get(1)?);
    if cmf & 0x0F != 8 || (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 || flg & 0x20 != 0 {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 2usize;
    loop {
        let head = *z.get(i)?;
        let (last, kind) = (head & 1, (head >> 1) & 3);
        if kind != 0 {
            return None;
        }
        let len = u16::from_le_bytes([*z.get(i + 1)?, *z.get(i + 2)?]);
        let nlen = u16::from_le_bytes([*z.get(i + 3)?, *z.get(i + 4)?]);
        if len != !nlen {
            return None;
        }
        let start = i.checked_add(5)?;
        out.extend_from_slice(z.get(start..start.checked_add(usize::from(len))?)?);
        i = start + usize::from(len);
        if last == 1 {
            return Some(out);
        }
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// 大きさ（読めなければ None）。
pub fn size(data: &[u8]) -> Option<(u32, u32)> {
    let cs = chunks(data)?;
    let h = header(&cs)?;
    Some((h.w, h.h))
}

/// 乗算済みの RGBA8 で `out`（行のバイト数 `stride`、大きさは [`size`] と同じ）に書く（読めなければ None）。
pub fn decode(data: &[u8], out: &mut [u8], stride: usize) -> Option<()> {
    let cs = chunks(data)?;
    let hd = header(&cs)?;
    let mut z = Vec::new();
    for (t, b) in &cs {
        if t == b"IDAT" {
            z.extend_from_slice(b);
        }
    }
    let raw = inflate_stored(&z)?;
    let bpp = hd.channels;
    let row = (hd.w as usize).checked_mul(bpp)?;
    let mut prev = vec![0u8; row];
    let mut cur = vec![0u8; row];
    for y in 0..hd.h as usize {
        let at = y.checked_mul(row.checked_add(1)?)?;
        let f = *raw.get(at)?;
        let line = raw.get(at + 1..at + 1 + row)?;
        for x in 0..row {
            let a = if x >= bpp { cur[x - bpp] } else { 0 };
            let b = prev[x];
            let c = if x >= bpp { prev[x - bpp] } else { 0 };
            let v = line[x];
            cur[x] = match f {
                0 => v,
                1 => v.wrapping_add(a),
                2 => v.wrapping_add(b),
                3 => v.wrapping_add(((u16::from(a) + u16::from(b)) / 2) as u8),
                4 => v.wrapping_add(paeth(a, b, c)),
                _ => return None,
            };
        }
        let dst = out.get_mut(y.checked_mul(stride)?..y.checked_mul(stride)?.checked_add((hd.w as usize) * 4)?)?;
        for x in 0..hd.w as usize {
            let s = &cur[x * bpp..x * bpp + bpp];
            let (r, g, b, a) = match bpp {
                1 => (s[0], s[0], s[0], 255),
                2 => (s[0], s[0], s[0], s[1]),
                3 => (s[0], s[1], s[2], 255),
                _ => (s[0], s[1], s[2], s[3]),
            };
            let pm = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
            dst[x * 4] = pm(r);
            dst[x * 4 + 1] = pm(g);
            dst[x * 4 + 2] = pm(b);
            dst[x * 4 + 3] = a;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    Some(())
}

/// 無圧縮の PNG を書く（試験の画像を作る。`px` は乗算しない RGBA8 の行の並び）。
pub fn encode(w: u32, h: u32, px: &[[u8; 4]]) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..h as usize {
        raw.push(0);
        for x in 0..w as usize {
            raw.extend_from_slice(&px[y * w as usize + x]);
        }
    }
    // zlib の stored の塊（65535 バイトずつ）
    let mut z = vec![0x78, 0x01];
    let mut k = 0usize;
    loop {
        let n = (raw.len() - k).min(65535);
        let last = k + n == raw.len();
        z.push(u8::from(last));
        z.extend_from_slice(&(n as u16).to_le_bytes());
        z.extend_from_slice(&(!(n as u16)).to_le_bytes());
        z.extend_from_slice(&raw[k..k + n]);
        k += n;
        if last {
            break;
        }
    }
    let adler = {
        let (mut a, mut b) = (1u32, 0u32);
        for &c in &raw {
            a = (a + u32::from(c)) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    };
    z.extend_from_slice(&adler.to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let chunk = |out: &mut Vec<u8>, t: &[u8; 4], body: &[u8]| {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(t);
        out.extend_from_slice(body);
        out.extend_from_slice(&crc32(t, body).to_be_bytes());
    };
    let mut ih = Vec::new();
    ih.extend_from_slice(&w.to_be_bytes());
    ih.extend_from_slice(&h.to_be_bytes());
    ih.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ih);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn crc32(t: &[u8], body: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in t.iter().chain(body) {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// base64 で書く（data: の URL を作る）。
pub fn base64(d: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in d.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        s.push(A[(n >> 18) as usize & 63] as char);
        s.push(A[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    s
}

/// 無圧縮の PNG の data: の URL。
pub fn data_url(w: u32, h: u32, px: &[[u8; 4]]) -> String {
    format!("data:image/png;base64,{}", base64(&encode(w, h, px)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let px: Vec<[u8; 4]> = (0..12).map(|i| [i * 20, 255 - i * 20, 7, if i % 3 == 0 { 255 } else { 128 }]).collect();
        let png = encode(4, 3, &px);
        assert_eq!(size(&png), Some((4, 3)));
        let mut out = vec![0u8; 4 * 3 * 4];
        decode(&png, &mut out, 16).unwrap();
        for (i, p) in px.iter().enumerate() {
            let pm = |c: u8| ((u32::from(c) * u32::from(p[3]) + 127) / 255) as u8;
            assert_eq!(&out[i * 4..i * 4 + 4], &[pm(p[0]), pm(p[1]), pm(p[2]), p[3]]);
        }
        // 壊れた形は None
        assert_eq!(size(&png[..20]), None);
        assert!(decode(&png[..png.len() - 20], &mut out, 16).is_none());
    }
}
