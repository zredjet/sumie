//! 画素の置き場の型（層 0。描く段の出力と、呼び手の画像のデコーダの出力が同じ型を使う。ADR-16・ADR-172）。

use crate::error::{Error, Invalid, InvalidReason};

/// 画素の大きさ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

/// 画素の並び（RGBA8 の乗算済み。行のバイト数 `stride` ≥ 幅 × 4）。描く段の出力は描く前に全体を透明にする（FR-OUT-04）。
/// 画像のデコーダの出力は、木を作る段が透明にした置き場を渡す（[`crate::ImageDecoder::decode`]）。
#[derive(Debug)]
pub struct PixmapMut<'a> {
    pub(crate) data: &'a mut [u8],
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) stride: usize,
}

impl<'a> PixmapMut<'a> {
    /// 画素の並びを包む（大きさと行のバイト数が合わなければ `Invalid`（呼び手の誤り））。
    pub fn new(data: &'a mut [u8], width: u32, height: u32, stride: usize) -> Result<PixmapMut<'a>, Error> {
        let row = (width as usize).checked_mul(4).ok_or_else(argument)?;
        let need = stride.checked_mul(height as usize).ok_or_else(argument)?;
        if width == 0 || height == 0 || stride < row || data.len() < need {
            return Err(argument());
        }
        Ok(PixmapMut { data, width, height, stride })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// 行のバイト数。
    pub fn stride(&self) -> usize {
        self.stride
    }

    /// 行 `y` の画素（幅 × 4 バイト。範囲の外は None）。デコーダが書く口。
    pub fn row_mut(&mut self, y: u32) -> Option<&mut [u8]> {
        if y >= self.height {
            return None;
        }
        let start = (y as usize).checked_mul(self.stride)?;
        let len = (self.width as usize).checked_mul(4)?;
        self.data.get_mut(start..start.checked_add(len)?)
    }
}

/// 呼び手の誤り。
pub(crate) fn argument() -> Error {
    Error::Invalid(Invalid { reason: InvalidReason::Argument, position: None })
}
