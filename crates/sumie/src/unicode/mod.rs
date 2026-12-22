//! Unicode の表と、それで決まる区切り（architecture.md §7.2）。表は `sumie-tools` の `gen-unicode` が作る（M5 の単位 U が足す）。
//! 今あるのは、単位が共有する型だけ。

use crate::mem::Plain;

/// 字のまとまり（UAX #29 の拡張書記素クラスタ）：文の中の字（符号位置）の番号の範囲（`start` から `end` の前
/// まで）。まとまりの間で書体を替えず（F）、位置と `letter-spacing` もまとまりごとに割り当てる（L）。U が区切り、F・H・L が使う。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "U が区切り、F・H・L が使う")]
pub(crate) struct Cluster {
    pub(crate) start: u32,
    pub(crate) end: u32,
}

impl Plain for Cluster {}
