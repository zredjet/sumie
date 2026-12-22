//! 字のまとまりの区切り（UAX #29 の拡張書記素クラスタ。18.0.0 の規則 GB1〜GB999）。
//!
//! 区切りは前の字だけで決まるので、前から 1 度なめる。遠くまで戻って見る規則（GB9c・GB11・GB12・GB13）は、途中の状態で持つ
//! （結合の記号や国旗の字が長く続いても 2 乗にならない）。

use super::{Break, Cluster, Conjunct, Props, props};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;

/// 絵文字のつなぎ（GB11：絵文字 Extend* ZWJ × 絵文字）の途中。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Emoji {
    No,
    /// 絵文字 Extend* を見た
    Seen,
    /// その後ろの ZWJ を見た
    Joined,
}

/// 前から 1 字ずつ見て、その字の前で区切るかを答える。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Breaker {
    /// 前の字（文の頭では `None`）
    prev: Option<Break>,
    /// 前に続く国旗の字（Regional_Indicator）の数が奇数か（GB12・GB13）
    odd_flags: bool,
    emoji: Emoji,
    /// `InCB=Linker` `InCB=Extend`* を見たか（GB9c。18.0.0 から、前に子音がなくてもつなぐ）
    linked: bool,
}

impl Breaker {
    pub(crate) fn new() -> Breaker {
        Breaker { prev: None, odd_flags: false, emoji: Emoji::No, linked: false }
    }

    /// 次の字の属性を渡す。その字の前で区切るなら真（文の頭はいつも真）。
    pub(crate) fn next(&mut self, p: Props) -> bool {
        let b = p.grapheme_break();
        let split = match self.prev {
            None => true, // GB1
            Some(prev) => self.splits(prev, b, p),
        };
        self.odd_flags = b == Break::RegionalIndicator && !self.odd_flags;
        self.emoji = match (self.emoji, b) {
            _ if p.pictographic() => Emoji::Seen,
            (Emoji::Seen, Break::Extend) => Emoji::Seen,
            (Emoji::Seen, Break::Zwj) => Emoji::Joined,
            _ => Emoji::No,
        };
        self.linked = match p.conjunct() {
            Conjunct::Linker => true,
            Conjunct::Extend => self.linked,
            Conjunct::None | Conjunct::Consonant => false,
        };
        self.prev = Some(b);
        split
    }

    /// `prev` と、属性 `p`（区切りの属性は `b`）の字の間で区切るか。規則を番号の順に見る。
    fn splits(&self, prev: Break, b: Break, p: Props) -> bool {
        match (prev, b) {
            (Break::Cr, Break::Lf) => false,                                                 // GB3
            (Break::Control | Break::Cr | Break::Lf, _) => true,                             // GB4
            (_, Break::Control | Break::Cr | Break::Lf) => true,                             // GB5
            (Break::L, Break::L | Break::V | Break::Lv | Break::Lvt) => false,               // GB6
            (Break::Lv | Break::V, Break::V | Break::T) => false,                            // GB7
            (Break::Lvt | Break::T, Break::T) => false,                                      // GB8
            (_, Break::Extend | Break::Zwj) => false,                                        // GB9
            (_, Break::SpacingMark) => false,                                                // GB9a
            (Break::Prepend, _) => false,                                                    // GB9b
            _ if self.linked && p.conjunct() == Conjunct::Consonant => false,                // GB9c
            _ if self.emoji == Emoji::Joined && p.pictographic() => false,                   // GB11
            (Break::RegionalIndicator, Break::RegionalIndicator) if self.odd_flags => false, // GB12・GB13
            _ => true,                                                                       // GB999
        }
    }
}

/// `chars` をまとまりに区切り、`out` の後ろに足す（番号は `chars` の頭から）。手間は 1 字ごとに、属性を
/// 引く前に払う（[`cost::unicode_clusters`]。`chars` が字を作る手間は呼び手が払う）。
pub(crate) fn clusters(
    budget: &Budget<'_>,
    chars: impl Iterator<Item = char>,
    out: &mut MVec<'_, Cluster>,
) -> Result<(), Error> {
    let mut breaker = Breaker::new();
    let (mut start, mut at) = (0u32, 0u32);
    for c in chars {
        budget.spend(cost::UNICODE_CLUSTER)?;
        if breaker.next(props(c)) && at > start {
            out.push(Cluster { start, end: at })?;
            start = at;
        }
        at = at.checked_add(1).ok_or_else(|| budget.too_large())?;
    }
    if at > start {
        out.push(Cluster { start, end: at })?;
    }
    Ok(())
}
