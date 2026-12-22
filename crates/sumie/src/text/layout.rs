//! 字の位置（SVG 2 の「文字の位置を決める手順」と、Chrome の実測）。木も計算した値も知らない：T が S の値を写して渡す。
//!
//! 順は「S の節のたどり → **割り当て**（[`assign_places`]）→ 組版（H）→ **並べ方**（[`arrange_text`]）」。割り当ては書体を知らず、並べ方は
//! 組んだ結果の数だけを使う。組んだ結果は、拡大の倍率にも字の位置にも依らない（例外は `TextChar::placed` 1 つで、割り当てが立てる）。
//!
//! 言葉：
//! - **かけら**（[`Piece`]）：位置と回転を 1 度に受ける、続きの字。塗りと線を重ねる順の区切りでもある（P が、かけらごとに塗りの全部 →
//!   線の全部の順で描く）
//! - **まとまり**（[`PlacedCell`]）：分けられない 1 つ（結合の記号の付いた字・合字）。H の `RunGlyph::cluster` が同じ字形
//! - **並び**：`x` か `y` を書いた字から、次のそういう字まで。`text-anchor` はこの単位で寄せる

use super::input::TextRange;
use crate::font::Synth;
use crate::mem::{MVec, Plain};

/// `text-anchor`。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) enum ChunkAnchor {
    Start,
    Middle,
    End,
}

impl Plain for ChunkAnchor {}

/// `lengthAdjust`。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) enum LengthFit {
    /// `spacing`：字の間を広げる
    Spacing,
    /// `spacingAndGlyphs`：字形も横に伸ばす
    SpacingAndGlyphs,
}

impl Plain for LengthFit {}

/// 要素 1 つ（`text`・`tspan`・`a` など）の、位置の指定。[`PlaceInput::spans`] に行きがけの順で並ぶ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) struct PlaceSpan {
    /// 要素の中の字（`TextInput::chars` の範囲。子孫の字を含む）
    pub(crate) chars: TextRange,
    /// `x`・`y`・`dx`・`dy` の並び（[`PlaceInput::numbers`] の範囲。ユーザー単位に解いた数。書いていなければ空）
    pub(crate) x: TextRange,
    pub(crate) y: TextRange,
    pub(crate) dx: TextRange,
    pub(crate) dy: TextRange,
    /// `rotate` の並び（同じく。度）
    pub(crate) rotate: TextRange,
    /// `textLength`（ユーザー単位。0 以下は、書いていないのと同じ）
    pub(crate) length: f64,
    pub(crate) fit: LengthFit,
    /// `text-anchor` の計算した値
    pub(crate) anchor: ChunkAnchor,
    pub(crate) pad: [u8; 6],
}

impl Plain for PlaceSpan {}

/// `text` 要素 1 つ分の、位置の指定。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) struct PlaceInput<'a> {
    /// 要素（行きがけの順。1 つ目は `text` 自身）
    pub(crate) spans: &'a [PlaceSpan],
    /// 並びの置き場
    pub(crate) numbers: &'a [f64],
    /// 文字の節の始めの字（増える順。同じ番号が続いてもよい）
    pub(crate) nodes: &'a [u32],
    /// 画面への倍率（[`text_scale`]）。書き出しの倍率は含めない
    pub(crate) scale: f64,
}

/// 区切り（`ShapedRun`）1 つの、描く大きさと合成の量。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct RunLook {
    /// 1 em の大きさ（ユーザー単位。切り捨て・縮めた大文字の倍率まで掛けたもの）
    pub(crate) size: f64,
    pub(crate) synth: Synth,
}

impl Plain for RunLook {}

/// かけら 1 つ。中の点 (u, v)（u は字の進む向き、v は下向き。原点はかけらの頭のベースライン）は、
/// `(x + stretch × (u cos θ − v sin θ), y + u sin θ + v cos θ)` に置く（回してから横に伸ばす。Chrome と同じ）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct Piece {
    /// 字（`TextInput::chars` の範囲）
    pub(crate) chars: TextRange,
    /// 字形（[`TextLayout::glyphs`] の範囲）
    pub(crate) glyphs: TextRange,
    /// まとまり（[`TextLayout::cells`] の範囲）
    pub(crate) cells: TextRange,
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// 回転（度）
    pub(crate) rotate: f64,
    /// 横の伸び（`textLength`。ふつうは 1）
    pub(crate) stretch: f64,
}

impl Plain for Piece {}

/// 字形 1 つの原点。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct PlacedGlyph {
    /// 原点（ユーザー単位）
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// 字形（`ShapedText::glyphs` の番号）
    pub(crate) glyph: u32,
    /// 区切り（`ShapedText::runs` と [`TextLayout::runs`] の番号）
    pub(crate) run: u32,
    /// かけら（[`TextLayout::pieces`] の番号）
    pub(crate) piece: u32,
    pub(crate) pad: u32,
}

impl Plain for PlacedGlyph {}

/// まとまり 1 つの、送りの箱の左右（かけらの中の u。字の間・語の間を含み、横の伸びを含まない。負の間で `to < from` になりうる）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct PlacedCell {
    pub(crate) chars: TextRange,
    pub(crate) run: u32,
    pub(crate) piece: u32,
    pub(crate) from: f64,
    pub(crate) to: f64,
}

impl Plain for PlacedCell {}

/// `text` 要素 1 つ分の並べた結果。
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct TextLayout<'b> {
    /// `ShapedText::runs` と同じ並び
    pub(crate) runs: MVec<'b, RunLook>,
    /// 字の順
    pub(crate) pieces: MVec<'b, Piece>,
    pub(crate) glyphs: MVec<'b, PlacedGlyph>,
    pub(crate) cells: MVec<'b, PlacedCell>,
}
