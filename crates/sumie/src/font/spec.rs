//! 書体の指定（文字の 1 区切りの、書体の選び方に効く計算した値）。S の計算した値（層 2）を T が写して作り、F が書体を選ぶのに、
//! V が可変の座標を作るのに、H が区切りを分けるのに使う。

use super::sfnt::Tag;
use crate::mem::Plain;

/// 書体の名前の並び（`font-family`。前ほど先）。総称は、T が呼び手の割り当て（`GenericFamilies`）の名前に置き換えてから入れる。
/// 名前は 1 本のバイト列（UTF-8）に続けて置き、終わりの位置だけを並べる（借りた文字列の並びは `mem` の入れ物に入らない）。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "T が作り、F が名前を照らす")]
pub(crate) struct Families<'a> {
    pub(crate) names: &'a [u8],
    pub(crate) ends: &'a [u32],
}

#[allow(dead_code, reason = "T が作り、F が名前を照らす")]
impl<'a> Families<'a> {
    /// `i` 番目の名前。
    pub(crate) fn get(&self, i: usize) -> Option<&'a [u8]> {
        let end = *self.ends.get(i)?;
        let start = match i.checked_sub(1) {
            None => 0,
            Some(p) => *self.ends.get(p)?,
        };
        self.names.get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)
    }
}

/// `font-style`。
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "S の値を T が写し、F が照らし、V が軸に写す")]
pub(crate) enum Slope {
    Normal,
    Italic,
    /// 角度（度。時計回りに正）
    Oblique(f64),
}

/// `font-variation-settings` の 1 組。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "S の値を T が写し、V が軸に写す")]
pub(crate) struct AxisValue {
    pub(crate) axis: Tag,
    pub(crate) pad: [u8; 4],
    pub(crate) value: f64,
}

impl Plain for AxisValue {}

/// 書体の指定。数はすべて有限（S が確かめる）。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "T が作り、F・V・H が使う")]
pub(crate) struct FontSpec<'a> {
    pub(crate) families: Families<'a>,
    /// 太さ（1〜1000）
    pub(crate) weight: f64,
    /// 幅（%。100 がふつう）
    pub(crate) stretch: f64,
    pub(crate) slope: Slope,
    /// 文字の大きさ（ユーザー単位。`opsz` と `trak` に効く）
    pub(crate) size: f64,
    /// `font-optical-sizing: auto` か
    pub(crate) optical: bool,
    pub(crate) variations: &'a [AxisValue],
}

#[cfg(test)]
mod tests;
