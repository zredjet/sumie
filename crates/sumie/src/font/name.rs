//! 書体の名前（`name`。OpenType の「name」の章）。名前で当てるのに使うのは 3 種類（ADR-219 で承認した計画の決め）：
//!
//! - 家の名前（ID 16。1 つもない書体と、その言語の ID 16 がない名前は ID 1）
//! - 太さまで入った家の名前（同じ言語の ID 16 がある ID 1。「Avenir Next Medium」など）
//! - PostScript の名前（ID 6）
//!
//! どれも、すべての言語のものを使う。全体の名前（ID 4）では当てない。読むのは UTF-16（platform 0 と 3）・Mac Roman（platform 1 の
//! 符号化 0）・ほかの Mac の符号化のうち [`MAC_NAMES`] の 13 個。それより外の Mac の符号化・読めない名前（組の崩れたサロゲート・半端な
//! バイト）・空の名前は、ない名前とみなす。比べ方は ASCII の大文字と小文字だけを無視する：小文字にした UTF-8 で索引に置く。

use super::basic::{Quota, Stop};
use super::bytes::{Records, cut, tail, u16_at};
use super::cmap::mac_char;
use crate::error::Error;
use crate::mem::{MVec, Plain, bytes_eq};

/// 書体ごとの、索引に入れる名前の数の頭打ち（版に入る定数。ID 16 と同じ ID 1 を外す前の数。macOS の `/System/Library/Fonts` の書体の
/// 最大は 36）。
pub(crate) const MAX_FACE_NAMES: usize = 256;
/// 1 つの名前の、`name` に書かれた長さ（バイト）の頭打ち（版に入る定数。使う名前だけを見る。macOS の `/System/Library/Fonts` の最大は 74）。
pub(crate) const MAX_NAME_BYTES: usize = 1024;

/// 古い Mac の文字コードだけで書かれた、macOS の書体の名前（platform 1 の符号化・書体の中のバイト列・名前。版に入る定数）。文字コードの
/// 対応の表は持たず、バイト列がこれと同じ記録だけを読む。
pub(crate) const MAC_NAMES: [(u16, &[u8], &str); 13] = [
    (25, b"\xbb\xaa\xce\xc4\xba\xda\xcc\xe5", "华文黑体"),
    (25, b"\xbb\xaa\xce\xc4\xb7\xc2\xcb\xce", "华文仿宋"),
    (25, b"\xbb\xaa\xce\xc4\xbf\xac\xcc\xe5", "华文楷体"),
    (25, b"\xbb\xaa\xce\xc4\xcb\xce\xcc\xe5", "华文宋体"),
    (2, b"\xc4\xd7\xb6\xc2 Pro", "儷黑 Pro"),
    (2, b"\xc4\xd7\xa7\xba Pro", "儷宋 Pro"),
    (2, b"\xc4\xab\xaaG\xc4\xd7\xa4\xa4\xb6\xc2", "蘋果儷中黑"),
    (2, b"\xc4\xab\xaaG\xc4\xd7\xb2\xd3\xa7\xba", "蘋果儷細宋"),
    (3, b"\xb1\xc3\xbc\xad\xc3\xbc", "궁서체"),
    (3, b"\xc7\xca\xb1\xe2\xc3\xbc", "필기체"),
    (3, b"PC\xb8\xed\xc1\xb6", "PC명조"),
    (3, b"\xc7\xec\xb5\xe5\xb6\xf3\xc0\xceA", "헤드라인A"),
    (5, b"\xf8\xf2\xf0\xf0\xe4", "רעננה"),
];

/// 名前の種類（当てる順は F の 2 本目が決める）。
#[repr(u16)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NameKind {
    /// 家の名前
    Family,
    /// 太さまで入った家の名前
    Legacy,
    Postscript,
}

/// 索引に入れる名前 1 つ（文字は別の並び）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NameEntry {
    /// 文字の並びの中の始まりと長さ
    pub(crate) at: u32,
    pub(crate) len: u32,
    /// 集まりの中の書体の番号
    pub(crate) face: u32,
    pub(crate) kind: NameKind,
    /// 同じ家の書体をまとめる名前か（書体ごとに 1 つ。英語の家の名前、なければ最初の家の名前）
    pub(crate) main: bool,
    /// 同じ言語の ID 16 がない ID 1 か（読む間だけ使う）
    pub(crate) alone: bool,
}

impl Plain for NameKind {}

impl Plain for NameEntry {}

impl NameEntry {
    pub(crate) fn text<'a>(&self, all: &'a [u8]) -> &'a [u8] {
        let (Ok(at), Ok(len)) = (usize::try_from(self.at), usize::try_from(self.len)) else { return &[] };
        cut(all, at, len).unwrap_or(&[])
    }
}

/// 様式の名前（英語の ID 17 の最初。なければ英語の ID 2 の最初）から読んだもの。言葉は macOS の書体の太字・斜体の印と合うもの。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Style {
    /// `Bold`・`Black`・`Heavy` を含むか（`Semibold` も）
    pub(crate) bold: bool,
    /// `Italic`・`Oblique`・`Inclined` を含むか
    pub(crate) sloped: bool,
    /// 名前の全部が `Regular` か `Italic` か
    pub(crate) plain: bool,
}

impl Style {
    /// 小文字にした名前を 1 度だけなめて読む。
    fn read(name: &[u8]) -> Style {
        let mut style = Style { plain: matches!(name, b"regular" | b"italic"), ..Style::default() };
        for i in 0..name.len() {
            let rest = tail(name, i).unwrap_or(&[]);
            match rest.first() {
                Some(b'b') => style.bold = style.bold || rest.starts_with(b"bold") || rest.starts_with(b"black"),
                Some(b'h') => style.bold = style.bold || rest.starts_with(b"heavy"),
                Some(b'i') => {
                    style.sloped = style.sloped || rest.starts_with(b"italic") || rest.starts_with(b"inclined");
                }
                Some(b'o') => style.sloped = style.sloped || rest.starts_with(b"oblique"),
                _ => {}
            }
        }
        style
    }
}

/// 名前の記録 1 つの、使う所。
struct Row<'a> {
    platform: u16,
    language: u16,
    id: u16,
    raw: &'a [u8],
    /// [`MAC_NAMES`] の名前
    fixed: Option<&'static str>,
}

impl Row<'_> {
    /// 英語の名前か（Windows の 0x0409、Mac の 0、言語のない Unicode）。
    fn english(&self) -> bool {
        matches!((self.platform, self.language), (3, 0x0409) | (1 | 0, 0))
    }
}

/// `i` 番目の記録（文字が表の外なら `None`）。
fn name_row<'a>(d: &'a [u8], list: &Records<'a>, i: usize) -> Option<Row<'a>> {
    let r = list.get(i)?;
    let number = |at| u16_at(r, at);
    let (platform, encoding) = (number(0)?, number(2)?);
    if !matches!((platform, encoding), (0 | 3, _) | (1, 0 | 2 | 3 | 5 | 25)) {
        return None;
    }
    let storage = tail(d, usize::from(u16_at(d, 4)?))?;
    let raw = cut(storage, usize::from(number(10)?), usize::from(number(8)?))?;
    let mut fixed = None;
    if platform == 1 && encoding != 0 {
        fixed = Some(MAC_NAMES.iter().find(|n| n.0 == encoding && n.1 == raw)?.2);
    }
    Some(Row { platform, language: number(4)?, id: number(6)?, raw, fixed })
}

/// 書体 `face` の名前を読み、`text` と `entries` に足す（`d` は `name` の表）。同じ種類の同じ名前は 1 つにする。
pub(crate) fn read_names<'b>(
    d: &[u8],
    face: u32,
    quota: &mut Quota<'b>,
    text: &mut MVec<'b, u8>,
    entries: &mut MVec<'b, NameEntry>,
) -> Result<Style, Stop> {
    let list = Records::new(d, 6, usize::from(u16_at(d, 2).unwrap_or(0)), 12);
    let base = entries.len();
    // 英語の ID 17 と ID 2 の、最初のもの
    let mut styles: [Option<Style>; 2] = [None; 2];
    let mut has_family = false;
    // 英語の名前がもう出た種類（家の名前・太さまで入った家の名前）
    let mut english = [false; 2];
    // 今いる言語の記録の並びの終わりと、その中に ID 16 があるか
    let mut run = (0usize, false);
    for i in 0..list.len() {
        quota.take(1)?;
        if i >= run.0 {
            run = language_run(&list, i, quota)?;
        }
        let Some(r) = name_row(d, &list, i) else { continue };
        let kind = match r.id {
            16 => NameKind::Family,
            1 => NameKind::Legacy,
            6 => NameKind::Postscript,
            17 | 2 => {
                if let Some(held) = styles.get_mut(usize::from(r.id == 2)).filter(|s| s.is_none() && r.english()) {
                    let at = text.len();
                    if put_name(&r, quota, text)? {
                        *held = Some(Style::read(tail(text.as_slice(), at).unwrap_or(&[])));
                    }
                    text.truncate(at);
                }
                continue;
            }
            _ => continue,
        };
        let at = text.len();
        if !put_name(&r, quota, text)? {
            text.truncate(at);
            continue;
        }
        // 英語の、種類ごとに最初のものを、まとめる名前の候補にする
        let mut main = r.english();
        if let Some(seen) = english.get_mut(usize::from(kind as u16)) {
            main = main && !*seen;
            *seen = *seen || main;
        }
        let new = tail(text.as_slice(), at).unwrap_or(&[]);
        let alone = kind == NameKind::Legacy && !run.1;
        if let Some(k) = known(base, kind, new, text.as_slice(), entries, quota)? {
            text.truncate(at);
            if let Some(e) = entries.get_mut(k) {
                (e.main, e.alone) = (e.main || main, e.alone || alone);
            }
            continue;
        }
        if entries.len().saturating_sub(base) >= MAX_FACE_NAMES {
            return Err(Stop::TooComplex);
        }
        has_family = has_family || kind == NameKind::Family;
        let place = |n: usize| u32::try_from(n).map_err(|_| quota.budget().too_large());
        let len = text.len().saturating_sub(at);
        entries.push(NameEntry { at: place(at)?, len: place(len)?, face, kind, main, alone })?;
    }
    settle(base, has_family, text.as_slice(), entries, quota)?;
    let [new, old] = styles;
    Ok(new.or(old).unwrap_or_default())
}

/// `i` 番目から続く、同じ言語（platform・符号化・言語）の記録の終わりと、その中に ID 16 があるか。記録は、この順（と ID の順）に並ぶ
/// 決まり。守らない表では、続きの中だけで決める。
fn language_run(list: &Records<'_>, i: usize, quota: &mut Quota<'_>) -> Result<(usize, bool), Stop> {
    let language = |k: usize| list.get(k).and_then(|r| r.get(..6));
    let (mut end, mut found) = (i, false);
    while end < list.len() && language(end) == language(i) {
        quota.take(1)?;
        found = found || list.get(end).and_then(|r| u16_at(r, 6)) == Some(16);
        end = end.saturating_add(1);
    }
    Ok((end, found))
}

/// `new` と同じ、この書体（`base` から後ろ）の種類 `kind` の名前の位置。比べる 1 組も歩に数える（同じ名前を何万回も指す表で、手間が
/// 記録の数 × 名前の数に増えない）。
fn known(
    base: usize,
    kind: NameKind,
    new: &[u8],
    text: &[u8],
    entries: &MVec<'_, NameEntry>,
    quota: &mut Quota<'_>,
) -> Result<Option<usize>, Stop> {
    for (e, k) in entries.as_slice().get(base..).unwrap_or(&[]).iter().zip(base..) {
        // 同じ長さのものだけ、中身を比べる（64 バイトにつき 1 歩を足す）
        let same = e.kind == kind && usize::try_from(e.len) == Ok(new.len());
        quota.take(if same { u32::try_from(new.len() / 64).unwrap_or(u32::MAX).saturating_add(1) } else { 1 })?;
        if same && bytes_eq(quota.budget(), new, e.text(text))? {
            return Ok(Some(k));
        }
    }
    Ok(None)
}

/// 書体の名前をすべて読んだあとの直し：まとめる名前を 1 つに決める。ID 16 がなければ ID 1 をすべて家の名前にし、あれば、同じ言語に
/// ID 16 のない ID 1 だけを家の名前にする。家の名前と同じ ID 1 は外す。
fn settle(
    base: usize,
    has_family: bool,
    text: &[u8],
    entries: &mut MVec<'_, NameEntry>,
    quota: &mut Quota<'_>,
) -> Result<(), Stop> {
    // まとめる名前：英語の家の名前の最初、なければ家の名前の最初（ID 16 があれば、ID 1 からは選ばない）
    let from = if has_family { NameKind::Family } else { NameKind::Legacy };
    let own = entries.as_mut_slice().get_mut(base..).unwrap_or(&mut []);
    let english = own.iter().position(|e| e.kind == from && e.main);
    let main = english.or_else(|| own.iter().position(|e| e.kind == from));
    for (i, e) in own.iter_mut().enumerate() {
        e.main = Some(i) == main;
    }
    let mut keep = base;
    for i in base..entries.len() {
        let Some(mut e) = entries.get(i).copied() else { break };
        if e.kind == NameKind::Legacy {
            if has_family && known(base, NameKind::Family, e.text(text), text, entries, quota)?.is_some() {
                continue;
            }
            if !has_family || e.alone {
                e.kind = NameKind::Family;
            }
        }
        e.alone = false;
        if let Some(to) = entries.get_mut(keep) {
            *to = e;
        }
        keep = keep.saturating_add(1);
    }
    entries.truncate(keep);
    Ok(())
}

/// 名前を小文字にした UTF-8 で `out` に足す（2 バイトにつき 1 歩）。読めないか空なら `false`（足した分は呼び手が戻す）。
fn put_name(r: &Row<'_>, quota: &mut Quota<'_>, out: &mut MVec<'_, u8>) -> Result<bool, Stop> {
    if r.raw.len() > MAX_NAME_BYTES {
        return Err(Stop::TooComplex);
    }
    quota.take(u32::try_from(r.raw.len() / 2).unwrap_or(u32::MAX))?;
    if r.raw.is_empty() {
        return Ok(false);
    }
    if let Some(name) = r.fixed {
        for &b in name.as_bytes() {
            out.push(lower(b))?;
        }
        return Ok(true);
    }
    if r.platform == 1 {
        for &b in r.raw {
            put(out, mac_char(b))?;
        }
        return Ok(true);
    }
    // 組になる前の、上のサロゲート
    let mut high: Option<u32> = None;
    let units = Records::new(r.raw, 0, r.raw.len() / 2, 2);
    for i in 0..units.len() {
        let u = u32::from(units.get(i).and_then(|u| u16_at(u, 0)).unwrap_or(0));
        match (high.take(), u) {
            (None, 0xd800..=0xdbff) => high = Some(u),
            (None, 0xdc00..=0xdfff) => return Ok(false),
            (None, _) => put(out, u)?,
            (Some(h), 0xdc00..=0xdfff) => {
                let c = (h & 0x3ff) << 10 | u & 0x3ff;
                put(out, c.saturating_add(0x1_0000))?;
            }
            (Some(_), _) => return Ok(false),
        }
    }
    Ok(high.is_none() && r.raw.len().is_multiple_of(2))
}

/// 字を UTF-8 で足す（ASCII の大文字は小文字に）。
fn put(out: &mut MVec<'_, u8>, c: u32) -> Result<(), Error> {
    let low = |bits: u32| (bits & 0x3f | 0x80) as u8;
    match c {
        0..=0x7f => out.push(lower(c as u8)),
        0x80..=0x7ff => out.append_slice(&[(c >> 6 | 0xc0) as u8, low(c)]),
        0x800..=0xffff => out.append_slice(&[(c >> 12 | 0xe0) as u8, low(c >> 6), low(c)]),
        _ => out.append_slice(&[(c >> 18 | 0xf0) as u8, low(c >> 12), low(c >> 6), low(c)]),
    }
}

/// ASCII の大文字を小文字に。
pub(super) fn lower(b: u8) -> u8 {
    if b.is_ascii_uppercase() { b | 0x20 } else { b }
}

/// 名前の比べ：`name`（呼び手の書いたまま）を小文字にしながら、索引の名前（小文字）と比べる。
pub(crate) fn cmp_name(name: &[u8], held: &[u8]) -> core::cmp::Ordering {
    name.iter().map(|&b| lower(b)).cmp(held.iter().copied())
}

#[cfg(test)]
mod tests;
