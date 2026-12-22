//! フォントのバイト列（信用しない入力）を、範囲を確かめて読む口（architecture.md §7.1）。
//!
//! 数はすべて大きい桁が先（big endian）。範囲の外は `None` を返し、位置の計算があふれても `None`。表や並びは「あると言った
//! 長さ」でなく、手元のバイト列の範囲で切ったものを渡す（[`clipped`]・[`Records::new`]）。読むだけで払わない：回る数は呼び手が
//! 払う。

/// `at` から `len` バイト（範囲の外なら `None`）。
pub(crate) fn cut(d: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    d.get(at..at.checked_add(len)?)
}

/// `at` から後ろの全部（`at` が長さを超えれば `None`）。
pub(crate) fn tail(d: &[u8], at: usize) -> Option<&[u8]> {
    d.get(at..)
}

/// `at` から `len` バイトのうち、手元にある分（`at` が外なら空）。
pub(crate) fn clipped(d: &[u8], at: usize, len: usize) -> &[u8] {
    let d = tail(d, at).unwrap_or(&[]);
    d.get(..len).unwrap_or(d)
}

/// `at` から決まった長さのバイト。
fn array<const N: usize>(d: &[u8], at: usize) -> Option<[u8; N]> {
    cut(d, at, N)?.try_into().ok()
}

pub(crate) fn i8_at(d: &[u8], at: usize) -> Option<i8> {
    array(d, at).map(i8::from_be_bytes)
}

pub(crate) fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    array(d, at).map(u16::from_be_bytes)
}

pub(crate) fn i16_at(d: &[u8], at: usize) -> Option<i16> {
    array(d, at).map(i16::from_be_bytes)
}

pub(crate) fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    array(d, at).map(u32::from_be_bytes)
}

pub(crate) fn i32_at(d: &[u8], at: usize) -> Option<i32> {
    array(d, at).map(i32::from_be_bytes)
}

/// `at` に書いてある 16 ビットの位置（`Offset16`）。0 は「ない」（NULL。OpenType のデータ型の決め）なので `None`。
pub(crate) fn offset16_at(d: &[u8], at: usize) -> Option<usize> {
    u16_at(d, at).filter(|&o| o != 0).map(usize::from)
}

/// `at` に書いてある 32 ビットの位置（`Offset32`）。0 は「ない」（NULL）なので `None`。0 が頭を指す表（`loca` など。仕様が
/// NULL と言わないもの）は [`u32_at`] で読む。
pub(crate) fn offset32_at(d: &[u8], at: usize) -> Option<usize> {
    u32_at(d, at).filter(|&o| o != 0).and_then(|o| usize::try_from(o).ok())
}

/// 同じ大きさの記録の並び。手元に全部がある記録だけを数える（数の嘘と途中で切れた並びは、短い並びになる）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Records<'a> {
    /// 記録の大きさの倍数の長さ
    d: &'a [u8],
    size: usize,
    len: usize,
}

impl<'a> Records<'a> {
    /// `at` から、1 つ `size` バイトの記録が `count` 個あると言う並び（`size` が 0 なら空）。
    pub(crate) fn new(d: &'a [u8], at: usize, count: usize, size: usize) -> Records<'a> {
        let have = clipped(d, at, count.saturating_mul(size));
        let len = have.len().checked_div(size).unwrap_or(0);
        Records { d: clipped(have, 0, len.saturating_mul(size)), size, len }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// `i` 番目の記録（ちょうど `size` バイト）。
    pub(crate) fn get(&self, i: usize) -> Option<&'a [u8]> {
        cut(self.d, i.checked_mul(self.size)?, self.size).filter(|r| !r.is_empty())
    }
}

#[cfg(test)]
mod tests;
