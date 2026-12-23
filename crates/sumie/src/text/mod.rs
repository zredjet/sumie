//! 段 3 の後半：文字の組版（architecture.md §7.2）。字の並びと書体から、字形の並びと位置を作る。木を知らない（木に入れるのは
//! `tree`）。
//!
//! 中のモジュール：[`input`]（組版の入力）・[`shaped`]（L に渡す出力）・[`buffer`]（字形の並び）・[`steps`]（歩数の数え方）。組む前の段は
//! [`item`]（区切り）が、[`book`]（値の組の中身の番号）・[`script`]（文字の種類）・[`caps`]（大文字の写し）・[`normalize`]（正規化。[`space`] の代わりの空白を使う）を
//! 順に呼ぶ。[`lang`]（言語から書体の札）・[`trim`]（約物の詰めの印）は、組む側が使う。M5 の単位 O（`ot/`）・K（`aat/`）・
//! H の後半（`shape`）・L（`layout`・`synth`）が足す。
//!
//! 数の決まり（architecture.md §7.2）：字形の送りとずれは書体の単位の i32。画面の px にして足すのは L（`text::layout`）。

pub(crate) mod aat;
#[allow(dead_code, reason = "組版の本体（H の後半）が使う")]
pub(crate) mod book;
pub(crate) mod buffer;
#[allow(dead_code, reason = "組版の本体（H の後半）が使う")]
pub(crate) mod caps;
pub(crate) mod input;
#[allow(dead_code, reason = "組版の本体（H の後半）が使う")]
pub(crate) mod item;
#[allow(dead_code, reason = "組版の本体（H の後半）が使う")]
pub(crate) mod lang;
pub(crate) mod layout;
#[allow(dead_code, reason = "組版の本体（H の後半）が使う")]
pub(crate) mod normalize;
pub(crate) mod ot;
#[allow(dead_code, reason = "組版の本体（H の後半）が使う")]
pub(crate) mod script;
#[allow(dead_code, reason = "T が使う")]
pub(crate) mod shape;
pub(crate) mod shaped;
#[allow(dead_code, reason = "組版の本体（H の後半）が使う")]
pub(crate) mod space;
pub(crate) mod steps;
pub(crate) mod synth;
#[allow(dead_code, reason = "組版の本体（H の後半）が使う")]
pub(crate) mod trim;

use crate::mem::Plain;

/// 輪郭の番号（輪郭の表の添字。表の鍵は `font::OutlineKey`。T が付ける）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(dead_code, reason = "T が付け、P が読む")]
pub(crate) struct OutlineNo(pub(crate) u32);

impl Plain for OutlineNo {}

/// 線形の変形（2 × 2）の番号。文字の大きさ・`rotate`・`textLength` の伸び縮み・縮めた大文字は、字ごとに線形の変形が違いうるので、
/// 変形は別の表で共有する（輪郭は 1 em の座標なので、書体の upem は入らない）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(dead_code, reason = "T が付け、P が読む")]
pub(crate) struct LinearNo(pub(crate) u32);

impl Plain for LinearNo {}

/// 字形の項目：木の「字形の並び」の節に入る 1 つ。輪郭（1 em の座標）に線形の変形を掛け、原点（節のユーザー単位）に置く。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L の位置から T が作り、P が描く")]
pub(crate) struct GlyphItem {
    pub(crate) outline: OutlineNo,
    pub(crate) linear: LinearNo,
    pub(crate) x: f64,
    pub(crate) y: f64,
}

impl Plain for GlyphItem {}

#[cfg(test)]
mod tests;
