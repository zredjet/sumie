//! 字から字形（`cmap`。OpenType の「cmap」の章）。形 0・4・6・12・13 と、異体字の組の形 14。
//!
//! 引き方と、書体の持つ字の範囲（索引）は、同じ [`Subtable`] の区切りから作るので、食い違わない：
//!
//! - 区切りは、終わりの字が減らない間だけを使う（崩れた所から後ろは読まない）。区切りの受け持つ字は、前の区切りの終わりの次から。
//!   引きは「終わりが c 以上の最初の区切り」の二分探索で、同じ答えになる
//! - だから重なった区切りが何万並んでいても、範囲を作るときに 1 つの字を 2 度引かない（形 4 は 1 書体で 65,536 字まで）
//! - 字形 0 と、字形の数の外の番号は「ない」
//!
//! 副表の選び方（字を読める形のものだけ。同じ組が 2 つあれば前のもの）：Unicode の全部の字（3,10・0,6・0,4）、BMP（3,1・0,3・0,2・
//! 0,1・0,0）、記号用（3,0）、Mac Roman（1,0）の順。形 13（どの字にも同じ字形。`LastResort`）は、ほかにないときだけ使って印を付ける。
//! 記号用の副表があれば、U+0000〜00FF の字は、選んだ副表になければ U+F000 を足して記号用の副表で引く（Chrome と同じ。Wingdings など）。

use super::GlyphId;
use super::basic::{Quota, Stop};
use super::bytes::{Records, tail, u16_at, u32_at};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{Plain, lower_bound};

/// 字の種類の終わり（これを超える符号位置はない）。
const LAST_CHAR: u32 = 0x10_ffff;
/// 記号用の副表が字を置く所の始まり（U+F000〜F0FF）。
const SYMBOL_BASE: u32 = 0xf000;
/// 記号用の副表でも引く字の終わりの次。
const SYMBOL_END: u32 = 0x100;

/// Mac Roman の 128〜255 の字（Unicode の ROMAN.TXT。219 はユーロ）。
const MAC_CHARS: [u16; 128] = [
    0x00c4, 0x00c5, 0x00c7, 0x00c9, 0x00d1, 0x00d6, 0x00dc, 0x00e1, 0x00e0, 0x00e2, 0x00e4, 0x00e3, 0x00e5, 0x00e7,
    0x00e9, 0x00e8, 0x00ea, 0x00eb, 0x00ed, 0x00ec, 0x00ee, 0x00ef, 0x00f1, 0x00f3, 0x00f2, 0x00f4, 0x00f6, 0x00f5,
    0x00fa, 0x00f9, 0x00fb, 0x00fc, 0x2020, 0x00b0, 0x00a2, 0x00a3, 0x00a7, 0x2022, 0x00b6, 0x00df, 0x00ae, 0x00a9,
    0x2122, 0x00b4, 0x00a8, 0x2260, 0x00c6, 0x00d8, 0x221e, 0x00b1, 0x2264, 0x2265, 0x00a5, 0x00b5, 0x2202, 0x2211,
    0x220f, 0x03c0, 0x222b, 0x00aa, 0x00ba, 0x03a9, 0x00e6, 0x00f8, 0x00bf, 0x00a1, 0x00ac, 0x221a, 0x0192, 0x2248,
    0x2206, 0x00ab, 0x00bb, 0x2026, 0x00a0, 0x00c0, 0x00c3, 0x00d5, 0x0152, 0x0153, 0x2013, 0x2014, 0x201c, 0x201d,
    0x2018, 0x2019, 0x00f7, 0x25ca, 0x00ff, 0x0178, 0x2044, 0x20ac, 0x2039, 0x203a, 0xfb01, 0xfb02, 0x2021, 0x00b7,
    0x201a, 0x201e, 0x2030, 0x00c2, 0x00ca, 0x00c1, 0x00cb, 0x00c8, 0x00cd, 0x00ce, 0x00cf, 0x00cc, 0x00d3, 0x00d4,
    0xf8ff, 0x00d2, 0x00da, 0x00db, 0x00d9, 0x0131, 0x02c6, 0x02dc, 0x00af, 0x02d8, 0x02d9, 0x02da, 0x00b8, 0x02dd,
    0x02db, 0x02c7,
];

/// [`MAC_CHARS`] を字の順に並べた、バイトの番号。
const MAC_ORDER: [u8; 128] = [
    202, 193, 162, 163, 180, 164, 172, 169, 187, 199, 194, 168, 248, 161, 177, 171, 181, 166, 225, 252, 188, 200, 192,
    203, 231, 229, 204, 128, 129, 174, 130, 233, 131, 230, 232, 237, 234, 235, 236, 132, 241, 238, 239, 205, 133, 175,
    244, 242, 243, 134, 167, 136, 135, 137, 139, 138, 140, 190, 141, 143, 142, 144, 145, 147, 146, 148, 149, 150, 152,
    151, 153, 155, 154, 214, 191, 157, 156, 158, 159, 216, 245, 206, 207, 217, 196, 246, 255, 249, 250, 251, 254, 247,
    253, 189, 185, 208, 209, 212, 213, 226, 210, 211, 227, 160, 224, 165, 201, 228, 220, 221, 218, 219, 170, 182, 198,
    184, 183, 195, 176, 186, 197, 173, 178, 179, 215, 240, 222, 223,
];

/// Mac Roman の 1 バイトの字。
pub(crate) fn mac_char(b: u8) -> u32 {
    match b.checked_sub(128).and_then(|k| MAC_CHARS.get(usize::from(k))) {
        Some(&c) => c.into(),
        None => b.into(),
    }
}

/// 字の Mac Roman のバイト（なければ `None`）。
fn mac_byte(c: u32) -> Option<u8> {
    if c < 128 {
        return u8::try_from(c).ok();
    }
    let k = lower_bound(&MAC_ORDER, |&b| mac_char(b) < c);
    MAC_ORDER.get(k).copied().filter(|&b| mac_char(b) == c)
}

/// 続いた字の並び（両端を含む。持つ字の範囲の索引）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CharRange {
    pub(crate) first: u32,
    pub(crate) last: u32,
}

impl Plain for CharRange {}

/// 続いた字と、その字形（どの字形も 0 でなく、数の内）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) first: u32,
    pub(crate) last: u32,
    /// `first` の字形
    pub(crate) glyph: u16,
    /// どの字も同じ字形か（でなければ 1 ずつ増える）
    pub(crate) same: bool,
}

/// 区切り 1 つの、字形の出し方。
#[derive(Debug, Clone, Copy)]
enum Glyphs {
    /// `first` の字形から 1 ずつ増える（形 12）
    Up(u32),
    /// 1 ずつ増え、65,536 で 0 に戻る（形 4 の差だけの区切り）
    Wrap(u16),
    /// どの字も同じ（形 13）
    Same(u32),
    /// 表の頭からの位置に、1 バイトずつ並ぶ（形 0）
    Bytes(usize),
    /// 表の頭からの位置に、2 バイトずつ並ぶ。0 でなければ差を足す（形 4・6）
    Words(usize, u16),
}

/// 続いた字の区切り 1 つ。
#[derive(Debug, Clone, Copy)]
struct Segment {
    first: u32,
    last: u32,
    glyphs: Glyphs,
}

impl Segment {
    /// 字 `c` の字形の番号（ないなら 0。数の内かは見ない）。
    fn pick(&self, d: &[u8], c: u32) -> u32 {
        let Some(k) = c.checked_sub(self.first).filter(|_| c <= self.last) else { return 0 };
        let at = |base: usize, size: usize| {
            base.saturating_add(usize::try_from(k).unwrap_or(usize::MAX).saturating_mul(size))
        };
        match self.glyphs {
            Glyphs::Up(g) => g.checked_add(k).unwrap_or(0),
            Glyphs::Wrap(g) => u32::from(g.wrapping_add((k & 0xffff) as u16)),
            Glyphs::Same(g) => g,
            Glyphs::Bytes(base) => d.get(at(base, 1)).map_or(0, |&b| b.into()),
            Glyphs::Words(base, delta) => match u16_at(d, at(base, 2)) {
                None | Some(0) => 0,
                Some(g) => g.wrapping_add(delta).into(),
            },
        }
    }
}

/// 使う副表 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Subtable {
    /// `cmap` の頭からの位置
    at: u32,
    /// 使う区切りの数（形 0・6 は 1 つの区切りとみなす。0 は字がない）
    segments: u32,
    form: u16,
    pad: u16,
}

impl Plain for Subtable {}

impl Subtable {
    const NONE: Subtable = Subtable { at: 0, segments: 0, form: 0, pad: 0 };

    /// `at` にある副表を読む。区切りを頭から見て、終わりの字が減る所で止める（1 つにつき 1 歩）。
    fn read(d: &[u8], at: u32, form: u16, quota: &mut Quota<'_>) -> Result<Subtable, Stop> {
        let mut t = Subtable { at, segments: 0, form, pad: 0 };
        let claimed = t.claimed(d);
        let mut end = 0u32;
        while t.segments < claimed {
            let k = quota.chunk(claimed.saturating_sub(t.segments))?;
            for _ in 0..k {
                match t.end(d, t.segments) {
                    Some(e) if e >= end => end = e,
                    _ => return Ok(t),
                }
                t.segments = t.segments.saturating_add(1);
            }
        }
        Ok(t)
    }

    fn at(&self) -> usize {
        usize::try_from(self.at).unwrap_or(usize::MAX)
    }

    /// 形 4 の、副表が言う区切りの数（並びの位置を決める）。
    fn words(&self, d: &[u8]) -> usize {
        usize::from(u16_at(d, self.at().saturating_add(6)).unwrap_or(0) / 2)
    }

    /// 手元に全部がある区切りの数。
    fn claimed(&self, d: &[u8]) -> u32 {
        let at = self.at();
        let n = match self.form {
            0 => 1,
            6 => usize::from(u16_at(d, at.saturating_add(8)).unwrap_or(0) != 0),
            4 => {
                let n = self.words(d);
                // いちばん後ろの並び（idRangeOffset）に全部がある分
                Records::new(d, at.saturating_add(16).saturating_add(n.saturating_mul(6)), n, 2).len()
            }
            12 | 13 => {
                let n = u32_at(d, at.saturating_add(12)).unwrap_or(0);
                Records::new(d, at.saturating_add(16), usize::try_from(n).unwrap_or(usize::MAX), 12).len()
            }
            _ => 0,
        };
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// `k` 番目の区切りの終わりの字。
    fn end(&self, d: &[u8], k: u32) -> Option<u32> {
        let (at, k) = (self.at(), usize::try_from(k).ok()?);
        match self.form {
            4 => u16_at(d, at.checked_add(14)?.checked_add(k.checked_mul(2)?)?).map(u32::from),
            12 | 13 => u32_at(d, at.checked_add(20)?.checked_add(k.checked_mul(12)?)?),
            _ => self.segment(d, 0).map(|s| s.last),
        }
    }

    /// `k` 番目の区切り。
    fn segment(&self, d: &[u8], k: u32) -> Option<Segment> {
        let (at, k) = (self.at(), usize::try_from(k).ok()?);
        Some(match self.form {
            0 => Segment { first: 0, last: 255, glyphs: Glyphs::Bytes(at.checked_add(6)?) },
            6 => {
                let first = u32::from(u16_at(d, at.checked_add(6)?)?);
                let count = u32::from(u16_at(d, at.checked_add(8)?)?);
                // 16 ビットの字の形なので、U+FFFF で切る
                let last = first.checked_add(count.checked_sub(1)?)?.min(0xffff);
                Segment { first, last, glyphs: Glyphs::Words(at.checked_add(10)?, 0) }
            }
            4 => {
                let (n, two) = (self.words(d), k.checked_mul(2)?);
                let column = |c: usize| at.checked_add(n.checked_mul(c)?)?.checked_add(two);
                let last = u16_at(d, column(0)?.checked_add(14)?)?;
                let first = u16_at(d, column(2)?.checked_add(16)?)?;
                let delta = u16_at(d, column(4)?.checked_add(16)?)?;
                let place = column(6)?.checked_add(16)?;
                let glyphs = match u16_at(d, place)? {
                    0 => Glyphs::Wrap(first.wrapping_add(delta)),
                    // 位置は、この位置の欄そのものから数える
                    o => Glyphs::Words(place.checked_add(usize::from(o))?, delta),
                };
                Segment { first: first.into(), last: last.into(), glyphs }
            }
            12 | 13 => {
                let row = tail(d, at.checked_add(16)?.checked_add(k.checked_mul(12)?)?)?;
                let g = u32_at(row, 8)?;
                let glyphs = if self.form == 12 { Glyphs::Up(g) } else { Glyphs::Same(g) };
                Segment { first: u32_at(row, 0)?, last: u32_at(row, 4)?, glyphs }
            }
            _ => return None,
        })
    }

    /// 字 `c` の字形の番号（ないなら 0。数の内かは見ない）：終わりが `c` 以上の最初の区切りで引く。
    fn search(&self, d: &[u8], c: u32) -> u32 {
        let (mut lo, mut hi) = (0u32, self.segments);
        while lo < hi {
            let mid = lo.midpoint(hi);
            if self.end(d, mid).is_some_and(|e| e < c) { lo = mid.saturating_add(1) } else { hi = mid }
        }
        if lo >= self.segments {
            return 0;
        }
        self.segment(d, lo).map_or(0, |s| s.pick(d, c))
    }

    /// 1 つの字を引く手間。
    fn probe(&self) -> u64 {
        cost::search(self.segments.into())
    }
}

/// 使う副表の字の読み方。
const UNICODE: u16 = 0;
const MAC_ROMAN: u16 = 1;

/// 異体字の組の引きの答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "F の 2 本目と H が使う")]
pub(crate) enum Variant {
    /// この組を持たない
    None,
    /// ふつうの字形と同じ（異体字セレクタのないときの字形を使う）
    Default,
    Glyph(GlyphId),
}

/// 書体 1 つの、使う副表（表の中身は写さない）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cmap {
    main: Subtable,
    /// 記号用の副表（3,0）
    symbol: Subtable,
    /// 異体字の組（形 14）の位置（0 はない）
    variants: u32,
    /// 主な副表の字の読み方
    reading: u16,
    /// 形 13 だけの書体か（どの字にも同じ箱を返す `LastResort`。代わりの書体には使わない）
    pub(crate) last_resort: bool,
    pad: u8,
}

impl Plain for Cmap {}

/// 副表の選びの順（小さいほど先）。使わない組は `None`。
fn rank(platform: u16, encoding: u16) -> Option<u8> {
    Some(match (platform, encoding) {
        (3, 10) => 0,
        (0, 6) => 1,
        (0, 4) => 2,
        (3, 1) => 3,
        (0, 3) => 4,
        (0, 2) => 5,
        (0, 1) => 6,
        (0, 0) => 7,
        (3, 0) => 8,
        (1, 0) => 9,
        _ => return None,
    })
}

/// 形 13 の副表を、ほかのどれより後ろにするための順の足し。
const LAST: u8 = 16;

impl Cmap {
    pub(crate) const NONE: Cmap = Cmap {
        main: Subtable::NONE,
        symbol: Subtable::NONE,
        variants: 0,
        reading: UNICODE,
        last_resort: false,
        pad: 0,
    };

    /// 使う副表を選んで、区切りを確かめる（`d` は `cmap` の表）。
    pub(crate) fn read(d: &[u8], quota: &mut Quota<'_>) -> Result<Cmap, Stop> {
        let list = Records::new(d, 4, usize::from(u16_at(d, 2).unwrap_or(0)), 8);
        let mut best: Option<(u8, u32, u16)> = None;
        let mut symbol: Option<(u32, u16)> = None;
        let mut out = Cmap::NONE;
        for i in 0..list.len() {
            quota.take(1)?;
            let Some(row) = list.get(i) else { break };
            let (Some(platform), Some(encoding), Some(at)) = (u16_at(row, 0), u16_at(row, 2), u32_at(row, 4)) else {
                break;
            };
            let Some(form) = usize::try_from(at).ok().filter(|&a| a != 0).and_then(|a| u16_at(d, a)) else { continue };
            if (platform, encoding, form) == (0, 5, 14) && out.variants == 0 {
                out.variants = at;
            }
            let readable = matches!(form, 0 | 4 | 6 | 12);
            if (platform, encoding) == (3, 0) && readable && symbol.is_none() {
                symbol = Some((at, form));
            }
            let Some(r) = rank(platform, encoding) else { continue };
            let r = match form {
                13 => r.saturating_add(LAST),
                _ if readable => r,
                _ => continue,
            };
            if best.is_none_or(|b| r < b.0) {
                best = Some((r, at, form));
            }
        }
        let Some((r, at, form)) = best else { return Ok(out) };
        out.main = Subtable::read(d, at, form, quota)?;
        out.last_resort = form == 13;
        out.reading = if r % LAST == 9 { MAC_ROMAN } else { UNICODE };
        if let Some((at, form)) = symbol {
            out.symbol = Subtable::read(d, at, form, quota)?;
        }
        Ok(out)
    }

    /// 字 `c` の字形（`glyphs` は字形の数）。なければ `None`。
    fn lookup(&self, d: &[u8], glyphs: u16, c: u32) -> Option<GlyphId> {
        let real = |g: u32| u16::try_from(g).ok().filter(|&g| g != 0 && g < glyphs).map(GlyphId);
        let code = if self.reading == MAC_ROMAN { mac_byte(c).map(u32::from) } else { Some(c) };
        let main = code.and_then(|c| real(self.main.search(d, c)));
        if main.is_some() || c >= SYMBOL_END || self.symbol.segments == 0 {
            return main;
        }
        real(self.symbol.search(d, SYMBOL_BASE.saturating_add(c)))
    }

    /// 1 つの字を引く手間。
    fn lookup_work(&self) -> u64 {
        self.main.probe().saturating_add(self.symbol.probe()).saturating_add(cost::SEARCH_STEP)
    }

    /// 字 `c` の字形（`d` は `cmap` の表、`glyphs` は字形の数）。なければ `None`。
    pub(crate) fn glyph_of(
        &self,
        budget: &Budget<'_>,
        d: &[u8],
        glyphs: u16,
        c: char,
    ) -> Result<Option<GlyphId>, Error> {
        budget.spend(self.lookup_work())?;
        Ok(self.lookup(d, glyphs, c.into()))
    }

    /// 持つ字を小さい順に渡す（同じ字は 1 度だけ。[`Cmap::glyph_of`] が字形を返す字と同じ。U+10FFFF で切る。サロゲートは
    /// 渡しうるので、受ける側で除く）。区切り 1 つと、1 つずつ引く字 1 つを 1 歩と数える。
    pub(crate) fn runs(
        &self,
        d: &[u8],
        glyphs: u16,
        quota: &mut Quota<'_>,
        put: &mut impl FnMut(&mut Quota<'_>, Run) -> Result<(), Stop>,
    ) -> Result<(), Stop> {
        // 1 つずつ引く字
        let single = |quota: &mut Quota<'_>, c: u32| {
            quota.take(1)?;
            quota.budget().spend(self.lookup_work())?;
            let g = self.lookup(d, glyphs, c);
            Ok::<_, Stop>(g.map(|g| Run { first: c, last: c, glyph: g.0, same: false }))
        };
        if self.reading == MAC_ROMAN {
            for b in (0..128).chain(MAC_ORDER) {
                if let Some(r) = single(quota, mac_char(b))? {
                    put(quota, r)?;
                }
            }
            return Ok(());
        }
        // 次に受け持つ字
        let mut floor = 0u32;
        if self.symbol.segments != 0 {
            for c in 0..SYMBOL_END {
                if let Some(r) = single(quota, c)? {
                    put(quota, r)?;
                }
            }
            floor = SYMBOL_END;
        }
        for k in 0..self.main.segments {
            quota.take(1)?;
            let Some(s) = self.main.segment(d, k) else { break };
            let (first, last) = (s.first.max(floor), s.last.min(LAST_CHAR));
            floor = floor.max(s.last.saturating_add(1));
            if first <= last {
                s.spread(d, glyphs, (first, last), quota, put)?;
            }
        }
        Ok(())
    }

    /// 異体字の組の表があるか（なければ [`Cmap::variant_of`] はいつも `None`）。
    pub(crate) fn has_variants(&self) -> bool {
        self.variants != 0
    }

    /// 字 `c` と異体字セレクタ `selector` の組（`d` は `cmap` の表、`glyphs` は字形の数）。
    #[allow(dead_code, reason = "F の 2 本目と H が使う")]
    pub(crate) fn variant_of(
        &self,
        budget: &Budget<'_>,
        d: &[u8],
        glyphs: u16,
        c: char,
        selector: char,
    ) -> Result<Variant, Error> {
        if self.variants == 0 {
            return Ok(Variant::None);
        }
        let Some(t) = usize::try_from(self.variants).ok().and_then(|at| tail(d, at)) else { return Ok(Variant::None) };
        let count = |at: usize| u32_at(t, at).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        let (c, selector) = (u32::from(c), u32::from(selector));
        let Some(row) =
            last_from(budget, Records::new(t, 10, count(6), 11), selector)?.filter(|r| u24(r) == Some(selector))
        else {
            return Ok(Variant::None);
        };
        let place = |at: usize| u32_at(row, at).filter(|&o| o != 0).and_then(|o| usize::try_from(o).ok());
        if let Some(at) = place(3)
            && let Some(r) = last_from(budget, Records::new(t, at.saturating_add(4), count(at), 4), c)?
            && let (Some(first), Some(&more)) = (u24(r), r.get(3))
            && c <= first.saturating_add(more.into())
        {
            return Ok(Variant::Default);
        }
        if let Some(at) = place(7)
            && let Some(r) = last_from(budget, Records::new(t, at.saturating_add(4), count(at), 5), c)?
            && u24(r) == Some(c)
            && let Some(g) = u16_at(r, 3).filter(|&g| g != 0 && g < glyphs)
        {
            return Ok(Variant::Glyph(GlyphId(g)));
        }
        Ok(Variant::None)
    }
}

/// 頭の 3 バイトの数の順に並ぶ記録の中で、`key` 以下の最後のもの。
fn last_from<'a>(budget: &Budget<'_>, list: Records<'a>, key: u32) -> Result<Option<&'a [u8]>, Error> {
    budget.spend(cost::search(list.len() as u64))?;
    let (mut lo, mut hi) = (0usize, list.len());
    while lo < hi {
        let mid = lo.midpoint(hi);
        if list.get(mid).and_then(u24).is_some_and(|x| x <= key) { lo = mid.saturating_add(1) } else { hi = mid }
    }
    Ok(lo.checked_sub(1).and_then(|k| list.get(k)))
}

/// 頭の 3 バイトの数。
fn u24(d: &[u8]) -> Option<u32> {
    match d {
        &[a, b, c, ..] => Some(u32::from_be_bytes([0, a, b, c])),
        _ => None,
    }
}

impl Segment {
    /// 区切りの中の `first`〜`last` の字のうち、字形のあるものを小さい順に渡す。
    fn spread(
        &self,
        d: &[u8],
        glyphs: u16,
        (first, last): (u32, u32),
        quota: &mut Quota<'_>,
        put: &mut impl FnMut(&mut Quota<'_>, Run) -> Result<(), Stop>,
    ) -> Result<(), Stop> {
        let skip = first.saturating_sub(self.first);
        // 字形 `g` から 1 ずつ増える `a`〜`b` の字のうち、字形が 1〜(数 − 1) のもの
        let up = |a: u32, b: u32, g: u32| {
            let (a, g) = if g == 0 { (a.saturating_add(1), 1) } else { (a, g) };
            let room = u32::from(glyphs).saturating_sub(1).checked_sub(g)?;
            let glyph = u16::try_from(g).ok()?;
            let b = b.min(a.saturating_add(room));
            if a <= b { Some(Run { first: a, last: b, glyph, same: false }) } else { None }
        };
        let whole = match self.glyphs {
            Glyphs::Up(g) => [g.checked_add(skip).and_then(|g| up(first, last, g)), None],
            Glyphs::Wrap(g) => {
                let g = u32::from(g.wrapping_add((skip & 0xffff) as u16));
                // 65,536 で折り返す字
                let turn = first.saturating_add(0x1_0000_u32.saturating_sub(g));
                let before = up(first, last.min(turn.saturating_sub(1)), g);
                [before, if turn <= last { up(turn, last, 0) } else { None }]
            }
            Glyphs::Same(g) => {
                let g = u16::try_from(g).ok().filter(|&g| g != 0 && g < glyphs);
                [g.map(|glyph| Run { first, last, glyph, same: true }), None]
            }
            Glyphs::Bytes(_) | Glyphs::Words(..) => {
                let mut c = first;
                while c <= last {
                    let k = quota.chunk(last.saturating_sub(c).saturating_add(1))?;
                    for _ in 0..k {
                        let g = u16::try_from(self.pick(d, c)).unwrap_or(0);
                        if g != 0 && g < glyphs {
                            put(quota, Run { first: c, last: c, glyph: g, same: false })?;
                        }
                        c = c.saturating_add(1);
                    }
                }
                return Ok(());
            }
        };
        for run in whole.into_iter().flatten() {
            put(quota, run)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
