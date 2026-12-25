//! 段 3 の前半：フォントの読み取り（architecture.md §7.1）。呼び手が渡したバイト列（信用しない入力）から、書体の名前・寸法・
//! 文字から字形・輪郭・可変の座標までを読む。組版の表（GSUB・`morx` など）は範囲を渡すだけで、中は `text` が読む。
//!
//! - ライブラリはファイルを開かず、フォントを探さない（FR-FO-01）。バイト列は `Arc` で共有して持ち、写さない
//! - 番号・位置・数は、すべて [`bytes`] の口で範囲を確かめて読む
//! - 字形の番号・輪郭の番号・木の節の番号は別々の型にする（取り違えを組むときに止める）
//!
//! 中のモジュール：[`bytes`]（読みの口）・[`sfnt`]（表の一覧・TTC）・[`basic`]（基本の表と、書体を読む口）・[`varstore`]（可変の差分の
//! 置き場）・[`set`]（集まり）・[`spec`]（書体の指定）・[`cmap`]（字から字形）・[`name`]（名前）・[`metrics`]（太さ・幅・傾き・高さと、
//! 可変の軸）・[`select`]（書体の選び方）・[`fallback`]（字のまとまりごとの代わりの書体）・[`outline`]（字形の輪郭。[`glyf`]・[`cff`]）・
//! [`var`]（可変の座標・送り・高さ。軸の値は [`axes`]、点の差分は [`gvar`]）。

pub(crate) mod axes;
pub(crate) mod basic;
pub(crate) mod bytes;
pub(crate) mod cff;
pub(crate) mod cmap;
pub(crate) mod fallback;
pub(crate) mod glyf;
pub(crate) mod gvar;
pub(crate) mod metrics;
pub(crate) mod name;
pub(crate) mod outline;
pub(crate) mod select;
pub(crate) mod set;
pub(crate) mod sfnt;
pub(crate) mod spec;
pub(crate) mod var;
pub(crate) mod varstore;
pub(crate) mod vert;

use crate::mem::Plain;

/// 字形の番号（書体の中のグリフ）。0 は .notdef。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct GlyphId(pub(crate) u16);

impl Plain for GlyphId {}

/// 集まりの中の書体の番号（登録した順。[`set::FontSet`] の書体の並びの添字）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FaceNo(pub(crate) u32);

impl Plain for FaceNo {}

/// 正規化した可変の座標の 1 軸（F2DOT14。−1〜1）。V が CSS の値と `avar` から作り、[`varstore`]・G・O が読む。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Coord(pub(crate) i16);

impl Plain for Coord {}

/// 座標の組の番号（0 は既定の実体）。V が、書体ごとに同じ座標の組へ同じ番号を付ける。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(dead_code, reason = "V が付け、T が輪郭の鍵に使う")]
pub(crate) struct CoordsNo(pub(crate) u32);

impl Plain for CoordsNo {}

/// 合成の量（書体に太字・斜体がないとき。L が決め、T が輪郭の鍵に持ち、P が描く外形に掛ける）。どちらも 16.16 の整数で、0 は合成なし。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(dead_code, reason = "L が決め、P が掛ける")]
pub(crate) struct Synth {
    /// 傾き（縦 1 に対する横のずれ）
    pub(crate) slant: i32,
    /// 太らせる幅（1 em に対する比）
    pub(crate) bold: i32,
}

impl Plain for Synth {}

/// 輪郭の鍵。同じ鍵の輪郭は 1 度だけ読む（T）。輪郭は 1 em を 1 とする座標で持つので、文字の大きさは鍵に入らない
/// （`opsz` のように大きさで変わる分は座標の組に入る）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(dead_code, reason = "T が輪郭の表の鍵に使う")]
pub(crate) struct OutlineKey {
    pub(crate) face: FaceNo,
    pub(crate) coords: CoordsNo,
    pub(crate) synth: Synth,
    pub(crate) glyph: GlyphId,
}

impl Plain for OutlineKey {}
