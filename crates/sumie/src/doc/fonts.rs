//! 読みの設定の書体の名前（[`StyleDefaults`] の並び）。設定は読む段で借りるだけなので、文字を木に入れる段が使う分を [`Document`](super::Document)
//! が写して持つ。文字のない文書では写さない（空のまま。確保も手間もない）。
//!
//! 並びは、書体の段の入力と同じ形（名前を続けたバイト列と、並びの頭から数えた終わりの位置）で持つ。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{Frozen, MVec};
use crate::style::StyleDefaults;

/// 並びの種類（[`FontDefaults::list`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum FontList {
    /// 書体の既定（名前は 1 つ。`font-family` を書いていない字）
    Usual,
    /// 総称の書体の割り当て（FR-FO-04）
    Serif,
    SansSerif,
    Cursive,
    Fantasy,
    Monospace,
    SystemUi,
    Math,
    /// 代わりの書体（FR-FO-05）：いつもの並びと、言語ごとの並び
    Fallback,
    FallbackJa,
    FallbackZhHans,
    FallbackZhHant,
    FallbackKo,
}

/// 並びの数。
const LISTS: usize = 13;

/// 書体の名前の並びの全部。
#[derive(Debug)]
pub(crate) struct FontDefaults {
    names: Frozen<u8>,
    /// 名前の終わり（並びごとに、並びの頭から数える）
    ends: Frozen<u32>,
    /// 並びごとの、`names` と `ends` の終わり（始めは、前の並びの終わり。2 つで 1 組）
    lists: Frozen<u32>,
}

impl FontDefaults {
    /// 写していない（文字のない文書）。
    pub(crate) const EMPTY: FontDefaults =
        FontDefaults { names: Frozen::empty(), ends: Frozen::empty(), lists: Frozen::empty() };

    /// 設定から写す（手間は、名前の数とバイト数に比例する）。
    pub(crate) fn copy_of(style: &StyleDefaults<'_>, budget: &Budget<'_>) -> Result<FontDefaults, Error> {
        copy_lists(style, super::budget_ref(budget))
    }

    /// 並び 1 本：名前を続けたもの（UTF-8）と、名前の終わり（並びの頭から数える）。
    pub(crate) fn list(&self, which: FontList) -> (&[u8], &[u32]) {
        let at = |k: usize| self.lists.as_slice().get(k).copied().unwrap_or(0) as usize;
        let k = (which as usize).saturating_mul(2);
        // 頭の並びの始めは 0
        let from = |k: usize| k.checked_sub(2).map_or(0, at);
        let next = k.saturating_add(1);
        let (names, ends) = (from(k)..at(k), from(next)..at(next));
        (self.names.as_slice().get(names).unwrap_or(&[]), self.ends.as_slice().get(ends).unwrap_or(&[]))
    }

    /// 持ち続ける量。
    pub(crate) fn bytes(&self) -> u64 {
        self.names.bytes().saturating_add(self.ends.bytes()).saturating_add(self.lists.bytes())
    }
}

fn copy_lists<'b>(style: &StyleDefaults<'_>, budget: &'b Budget<'b>) -> Result<FontDefaults, Error> {
    let g = &style.generic;
    let usual = [style.font_family];
    // 順は [`FontList`]
    let all: [&[&str]; LISTS] = [
        &usual,
        g.serif,
        g.sans_serif,
        g.cursive,
        g.fantasy,
        g.monospace,
        g.system_ui,
        g.math,
        style.fallback,
        style.fallback_ja,
        style.fallback_zh_hans,
        style.fallback_zh_hant,
        style.fallback_ko,
    ];
    let place = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
    // 数えてから取る（持ち続ける量に、伸ばした分の余りを残さない）
    let (mut bytes, mut count) = (0usize, 0usize);
    for name in all.iter().flat_map(|l| l.iter()) {
        budget.spend(cost::OP_STEP)?;
        bytes = bytes.saturating_add(name.len());
        count = count.saturating_add(1);
    }
    let mut names: MVec<'b, u8> = MVec::with_capacity(budget, bytes)?;
    let mut ends: MVec<'b, u32> = MVec::with_capacity(budget, count)?;
    let mut lists: MVec<'b, u32> = MVec::with_capacity(budget, LISTS.saturating_mul(2))?;
    for list in &all {
        let from = names.len();
        for name in *list {
            budget.spend(cost::OP_STEP)?;
            names.append_slice(name.as_bytes())?;
            ends.push(place(names.len().saturating_sub(from))?)?;
        }
        lists.append_slice(&[place(names.len())?, place(ends.len())?])?;
    }
    Ok(FontDefaults { names: names.freeze(), ends: ends.freeze(), lists: lists.freeze() })
}

#[cfg(test)]
mod tests;
