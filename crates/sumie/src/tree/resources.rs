//! 木を作る段に渡す資源：フォントの集まりと画像のデコーダ（architecture.md §3。画像の口だけを持っていた層 0 の `image` から
//! 移した：`font`（層 3）の型を持つため）。

use crate::font::set::FontSet;
use crate::image::ImageDecoder;

/// 木を作る段に渡す資源（欄を足しても呼び手が壊れないよう、外では `NONE`・`with_images`・`with_fonts`・`default` で作り、
/// もう片方を `and_images`・`and_fonts` で継ぎ足す）。
#[derive(Clone, Copy, Default)]
#[non_exhaustive]
pub struct Resources<'a> {
    /// フォントの集まり（文字のある文書で、ないか空なら `Unsupported`（[`crate::Feature::TextWithoutFonts`]）。あれば木を作れるが、
    /// `Tree::estimate`・`plan`・`render` は、字形を描けるようになるまで（M5 の単位 P）`NotYet`）
    pub fonts: Option<&'a FontSet>,
    /// 画像のデコーダ（なければ `<image>` は `Unsupported`。href が `#` で始まるものは壊れた画像の警告。ADR-16・FR-IMG-01・ADR-180）
    pub images: Option<&'a dyn ImageDecoder>,
}

impl Resources<'static> {
    /// 何も渡さない。
    pub const NONE: Resources<'static> = Resources { fonts: None, images: None };
}

impl<'a> Resources<'a> {
    /// 画像のデコーダだけを渡す。
    pub fn with_images(images: &'a dyn ImageDecoder) -> Resources<'a> {
        Resources { fonts: None, images: Some(images) }
    }

    /// フォントの集まりだけを渡す。
    pub fn with_fonts(fonts: &'a FontSet) -> Resources<'a> {
        Resources { fonts: Some(fonts), images: None }
    }

    /// 画像のデコーダを継ぎ足す（前のものは置き換える）。
    #[must_use]
    pub fn and_images(self, images: &'a dyn ImageDecoder) -> Resources<'a> {
        Resources { images: Some(images), ..self }
    }

    /// フォントの集まりを継ぎ足す（前のものは置き換える）。
    #[must_use]
    pub fn and_fonts(self, fonts: &'a FontSet) -> Resources<'a> {
        Resources { fonts: Some(fonts), ..self }
    }
}

impl core::fmt::Debug for Resources<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Resources").field("fonts", &self.fonts).field("images", &self.images.map(|d| d.id())).finish()
    }
}

#[cfg(test)]
mod tests;
