//! 画像のデコーダの口と、`data:` の URL の読み（層 0。ADR-16・ADR-172・FR-IMG-01・02）。
//!
//! - 呼び手が [`ImageDecoder`] を [`Resources`] で渡す。渡さなければ、描く木に入りうる `<image>` は `Unsupported`（今の Kura と
//!   同じ。href が `#` で始まるものは壊れた画像として警告にするので除く。ADR-180）。デコーダの中の手間・確保・中止は呼び手の
//!   責め（勘定の外。FR-LIM-05）。出力の置き場はこちらで確保して数える
//! - `data:` の URL は WHATWG の URL と Fetch の data: URL の決まりで自前で読む（[`data_url`]）。外を指す href は読まない

pub(crate) mod data_url;

use crate::error::{Error, Feature, LimitError, Resource, Stage, Unsupported};
use crate::pixmap::{PixelSize, PixmapMut};

/// 画像のデコーダ（呼び手が渡す。Kura は版つきの PNG・JPEG・GIF のデコーダを持つ）。
pub trait ImageDecoder: Sync {
    /// 報告に入る識別子（版に入る。例 `png-rs-dec/1`）。同じ識別子なら、同じ入力から同じ画素を返すこと（D1）
    fn id(&self) -> &str;
    /// 画像の大きさ（`mime` は data: の URL の MIME の型の本体（小文字の `type/subtype`）、`data` は URL を解いたバイト列）。
    /// `estimate_build` と `build` が呼ぶ。幅か高さが 0 なら壊れた画像（[`ImageError::Invalid`] と同じに描かずに警告）
    fn size(&self, mime: &str, data: &[u8]) -> Result<PixelSize, ImageError>;
    /// 読む。`out` は [`ImageDecoder::size`] の大きさで、透明にしてある。RGBA8 の乗算済みで書く（r・g・b が α を超える画素は
    /// 木を作る段が α に切り詰める）
    fn decode(&self, mime: &str, data: &[u8], out: &mut PixmapMut<'_>) -> Result<(), ImageError>;
}

/// デコーダの誤り（`Unsupported`・`Limit` はそのまま移す。`Invalid` は描かずに警告。位置は `<image>` の要素）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageError {
    /// 読めない形式（[`Feature::ImageFormat`]）
    Unsupported,
    /// 壊れた画像（その画像を描かずに、報告に [`crate::WarningKind::BrokenImage`] を載せる。ADR-180）
    Invalid,
    /// デコーダの上限（[`Resource::ImageDecoder`]）
    Limit,
}

/// 木を作る段に渡す資源（M5 でフォントの集まりを足す。欄を足しても呼び手が壊れないよう、外では `NONE`・`with_images`・
/// `default` で作る）。
#[derive(Clone, Copy, Default)]
#[non_exhaustive]
pub struct Resources<'a> {
    /// 画像のデコーダ（なければ `<image>` は `Unsupported`。href が `#` で始まるものは壊れた画像の警告。ADR-16・FR-IMG-01・ADR-180）
    pub images: Option<&'a dyn ImageDecoder>,
}

impl Resources<'static> {
    /// 何も渡さない。
    pub const NONE: Resources<'static> = Resources { images: None };
}

impl<'a> Resources<'a> {
    /// 画像のデコーダを渡す。
    pub fn with_images(images: &'a dyn ImageDecoder) -> Resources<'a> {
        Resources { images: Some(images) }
    }
}

impl core::fmt::Debug for Resources<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Resources").field("images", &self.images.map(|d| d.id())).finish()
    }
}

/// デコーダの誤りを木を作る段の誤りに移す（`position` は `<image>` の要素の入力の位置）。壊れた画像は None（描かずに警告。
/// ADR-180）。
pub(crate) fn error_of(e: ImageError, position: u64, stage: Stage) -> Option<Error> {
    match e {
        ImageError::Unsupported => {
            Some(Error::Unsupported(Unsupported { feature: Feature::ImageFormat, position: Some(position) }))
        }
        ImageError::Invalid => None,
        ImageError::Limit => {
            Some(Error::Limit(LimitError { resource: Resource::ImageDecoder, needed: 0, allowed: 0, stage }))
        }
    }
}

#[cfg(test)]
mod tests;
