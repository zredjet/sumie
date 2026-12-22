//! AAT の組版（ADR-29・ADR-36）：Apple の TrueType の表 `morx`（置き換え）・`kerx` と `ankr`・Apple の形の `kern`（位置）・`trak`
//! （字の間）。OpenType の表を持たない macOS のシステムの書体は、これで組む。表の形は Apple の TrueType Reference Manual から書く。
//! 仕様がはっきり言わない所は、harfrust・HarfBuzz（Chrome の組版）・CoreText に小さな書体を組ませた出力で決めた（ADR-232）。
//!
//! 中のモジュール：[`lookup`]（字形から値の表）・[`state`]（状態機械）・[`feature`]（求める feature の組）・[`morx`]・[`kerx`]・
//! [`kern`]・[`ankr`]・[`trak`]。
//!
//! 使い方（H）：
//! 1. 字を並べて [`morx::substitute`]。並べ替えと挿入（M6）が要れば、そう返す
//! 2. 字形ごとの送りを [`super::buffer::GlyphPos`] に書き、[`kerx::apply_kerx`] か [`kern::apply_kern`]（どちらを使うか・GPOS を使うかは
//!    H が書体から決める）。ほかの字形に結ぶ字形と、行から離れる動きは [`Links`] に貯める
//! 3. [`trak::tracking`] の値を [`trak::apply`] で足し、[`Links::settle`] で、結びを位置に直す（送りが全部決まってから）
//! 4. [`finish`] で、消した字形を取り除く。それまでは並びに残る（送りは 0 で始める）
//!
//! M5 では横書きの左から右だけを組む（縦だけの副表は飛ばす）。どの段も、歩数を使い切ったらそこでやめて偽を返す：呼び手は今の字形の
//! まま続ける（ADR-34）。

pub(crate) mod ankr;
pub(crate) mod feature;
pub(crate) mod kern;
pub(crate) mod kerx;
pub(crate) mod lookup;
pub(crate) mod morx;
pub(crate) mod state;
pub(crate) mod trak;

use super::buffer::{Glyph, GlyphBuffer, GlyphPos};
use super::steps::{STEPS_BASE, STEPS_PER_CHAR, Steps};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::u32_at;
use crate::mem::MVec;

/// 消した字形の番号。`morx` で消した字形は、位置が決まるまで並びに残し（状態機械はクラス 2 とみなす）、[`finish`] で取り除く。だから
/// `morx` で作った合字とその次の字形は、対のカーニングでは隣り合わない（Chrome で、Hoefler Text の「fly」が詰まらないのはこのため）。
pub(crate) const DELETED: GlyphId = GlyphId(0xffff);

/// 遷移の旗：次の字形へ進まない（どの種類の副表でも同じ）。
const DONT_ADVANCE: u16 = 0x4000;

/// 副表の頭の coverage の旗（`morx`・`kerx` は 32 ビット。`kern` は上の 16 ビットに直して見る）。
const VERTICAL: u32 = 0x8000_0000;
/// `kerx`・`kern`：行から離れる向き（横書きなら y）に動かす
const CROSS_STREAM: u32 = 0x4000_0000;
/// `kerx`・`kern`：可変の書体の値
const VARIATION: u32 = 0x2000_0000;

/// `chars` 字の区切りを、`features` 個の feature を求めて AAT で組む手間の上限（見積もりの式。字を字形に写す分と、送りを引く分は
/// 呼び手が足す）。歩数の持ち分が 1 つの区切りの全部の段に効くので、書体の中身に依らない。
pub(crate) const fn work(chars: u64, features: u64) -> u64 {
    let steps = chars.saturating_mul(STEPS_PER_CHAR).saturating_add(STEPS_BASE).saturating_mul(cost::SHAPE_STEP);
    let fixed = cost::ALLOC_STEP.saturating_mul(64);
    let asked = features
        .saturating_mul(cost::AAT_FEATURE.saturating_mul(2))
        .saturating_add(cost::stable_sort(features, size_of::<feature::Wanted>() as u64));
    steps.saturating_add(chars.saturating_mul(cost::AAT_GLYPH)).saturating_add(asked).saturating_add(fixed)
}

/// 長さの付いた副表を前から順に渡す。`head` は副表の頭のバイト数で、頭が切れているか、長さが頭より短ければ、そこで終わる。副表の
/// 長さが表の終わりを超えるときは、ある分だけを渡す。
fn next_subtable<'a>(d: &mut &'a [u8], head: usize) -> Option<&'a [u8]> {
    let len = usize::try_from(u32_at(d, 0)?).ok().filter(|&l| l >= head)?;
    let (sub, rest) = d.split_at_checked(len).unwrap_or((d, &[]));
    *d = rest;
    Some(sub).filter(|s| s.len() >= head)
}

/// 結びのない字形。
const NONE: u32 = u32::MAX;
/// 前の字形の、行から離れる動きを引き継ぐ。
const PREVIOUS: u32 = u32::MAX - 1;

/// ほかの字形の位置に乗る字形。相手の番号か、[`PREVIOUS`]。使うまで場所を取らない。
pub(crate) struct Links<'b> {
    to: MVec<'b, u32>,
    /// 行から離れる動きの副表を、もう見たか
    cross: bool,
}

impl<'b> Links<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Links<'b> {
        Links { to: MVec::new(budget), cross: false }
    }

    /// 行から離れる動きの初めの副表で、全部の字形を前の字形につなぐ（前に付けた結びは外れる）。
    fn cross_stream(&mut self, n: usize) -> Result<(), Error> {
        if !self.cross {
            self.cross = true;
            self.to.clear();
            self.to.resize_to(n, PREVIOUS)?;
        }
        Ok(())
    }

    fn set(&mut self, n: usize, at: usize, to: u32) -> Result<(), Error> {
        if self.to.is_empty() {
            self.to.resize_to(n, NONE)?;
        }
        if let Some(l) = self.to.get_mut(at) {
            *l = to;
        }
        Ok(())
    }

    fn linked(&self, at: usize) -> bool {
        self.to.get(at).is_some_and(|&l| l != NONE)
    }

    /// 結びを位置に直す。結んだ字形のずれは、相手のずれに、相手の始めまで戻る分を足したものになる。相手が、また別の字形に結ばれて
    /// いれば、そちらを先に直す（輪になっていれば、初めに着いた字形を、まだ結びのないものとみなして始める）。
    pub(crate) fn settle(mut self, pos: &mut [GlyphPos]) -> Result<(), Error> {
        if self.to.is_empty() {
            return Ok(());
        }
        let budget = self.to.budget();
        // 字形の始めの、行の頭からの距離
        let mut starts: MVec<'_, i64> = MVec::with_capacity(budget, pos.len())?;
        let mut x = 0i64;
        for p in pos.iter() {
            budget.spend(cost::OP_STEP)?;
            starts.push(x)?;
            x = x.saturating_add(p.x_advance.into());
        }
        let mut path: MVec<'_, u32> = MVec::new(budget);
        for i in 0..pos.len() {
            // 結びの先へ、結びのない字形までたどる。通った結びは外すので、合わせて字形の数だけで終わる
            let mut at = u32::try_from(i).unwrap_or(NONE);
            loop {
                budget.spend(cost::OP_STEP)?;
                let Some(l) = usize::try_from(at).ok().and_then(|k| self.to.get_mut(k)) else { break };
                let to = core::mem::replace(l, NONE);
                let next = if to == PREVIOUS { at.checked_sub(1) } else { Some(to).filter(|&t| t != NONE) };
                let Some(next) = next else { break };
                path.push(if to == PREVIOUS { PREVIOUS } else { next })?;
                path.push(at)?;
                at = next;
            }
            while let (Some(at), Some(to)) = (path.pop(), path.pop()) {
                budget.spend(cost::OP_STEP)?;
                let cross = to == PREVIOUS;
                let from = if cross { at.saturating_sub(1) } else { to };
                let (Ok(at), Ok(from)) = (usize::try_from(at), usize::try_from(from)) else { continue };
                let Some(&base) = pos.get(from) else { continue };
                let back = match (starts.get(from), starts.get(at)) {
                    (Some(a), Some(b)) if !cross => a.saturating_sub(*b).saturating_add(base.x_offset.into()),
                    _ => 0,
                };
                if let Some(p) = pos.get_mut(at) {
                    p.x_offset = to_i32(back.saturating_add(p.x_offset.into()));
                    p.y_offset = p.y_offset.saturating_add(base.y_offset);
                }
            }
        }
        Ok(())
    }
}

fn to_i32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

/// 位置を付けている途中の、1 つの区切り。
pub(crate) struct Placing<'r, 'b> {
    pub(crate) glyphs: &'r [Glyph],
    /// 字形と同じ数。字形の送りを入れて渡す
    pub(crate) pos: &'r mut [GlyphPos],
    pub(crate) links: Links<'b>,
    /// カーニングを効かせるか（`font-kerning: none` なら偽。`kerx` の形 4 の結びと、行から離れる形 1 は、いつも効く）
    pub(crate) kern: bool,
    /// 対のカーニングで、右の字形を探すときに飛ばす字形の旗（結合の記号と、見えない字）
    pub(crate) skip: u16,
    /// 書体の字形の数
    pub(crate) count: u16,
}

impl Placing<'_, '_> {
    fn id(&self, at: usize) -> Option<GlyphId> {
        self.glyphs.get(at).map(|g| g.id)
    }

    /// 対のカーニング：今の字形と、飛ばす字形を除いた次の字形の対ごとに `value` を引き、半分ずつ分ける（今の字形の送りを変え、次の
    /// 字形は送りとずれを変える）。行から離れる動きなら、次の字形のずれに置く。見る字形 1 つが 1 歩で、値の表を探す `search` 歩が対ごとに
    /// 付く。歩数を使い切ったら偽。
    fn pairs(
        &mut self,
        cross: bool,
        search: u64,
        steps: &mut Steps,
        budget: &Budget<'_>,
        value: &dyn Fn(GlyphId, GlyphId) -> Option<i32>,
    ) -> Result<bool, Error> {
        let mut from = 0usize;
        while let Some(a) = self.id(from) {
            let mut to = from;
            let b = loop {
                if !steps.take(budget, 1)? {
                    return Ok(false);
                }
                to = to.saturating_add(1);
                let Some(g) = self.glyphs.get(to) else { return Ok(true) };
                if g.flags & self.skip == 0 {
                    break g.id;
                }
            };
            if !steps.take(budget, search)? {
                return Ok(false);
            }
            let v = value(a, b).unwrap_or(0);
            if v != 0 {
                self.split(from, to, v, cross);
            }
            from = to;
        }
        Ok(true)
    }

    fn split(&mut self, from: usize, to: usize, v: i32, cross: bool) {
        let first = v >> 1;
        let second = v.saturating_sub(first);
        if !cross && let Some(p) = self.pos.get_mut(from) {
            p.x_advance = p.x_advance.saturating_add(first);
        }
        if let Some(p) = self.pos.get_mut(to) {
            if cross {
                p.y_offset = v;
            } else {
                p.x_advance = p.x_advance.saturating_add(second);
                p.x_offset = p.x_offset.saturating_add(second);
            }
        }
    }

    /// 状態機械のカーニングの値 1 つ：字形の前を空ける。行から離れる動きなら、そこから後ろの全部を動かす（−32768 は行に戻す印）。
    fn shift(&mut self, at: usize, v: i16, cross: bool) -> Result<(), Error> {
        let Some(p) = self.pos.get_mut(at) else { return Ok(()) };
        if !cross {
            p.x_advance = p.x_advance.saturating_add(v.into());
            p.x_offset = p.x_offset.saturating_add(v.into());
        } else if v == i16::MIN {
            p.y_offset = 0;
            self.links.set(self.glyphs.len(), at, NONE)?;
        } else if self.links.linked(at) {
            p.y_offset = p.y_offset.saturating_add(v.into());
        }
        Ok(())
    }
}

/// 消した字形を、位置といっしょに取り除く（[`Links::settle`] のあと）。まとまりが消えて字の置き場がなくならないよう、並びの頭で
/// 消した字形のまとまりは次の字形に移す（途中のものは、前の字形のまとまりに入る）。
pub(crate) fn finish(buffer: &mut GlyphBuffer<'_>, pos: &mut MVec<'_, GlyphPos>) -> Result<(), Error> {
    let mut to = 0usize;
    for (k, g) in buffer.glyphs().iter().enumerate() {
        pos.budget().spend(cost::OP_STEP)?;
        if g.id == DELETED {
            continue;
        }
        let p = pos.get(k).copied().unwrap_or_default();
        if let Some(slot) = pos.get_mut(to) {
            *slot = p;
        }
        to = to.saturating_add(1);
    }
    if to == pos.len() {
        return Ok(());
    }
    pos.truncate(to);
    loop {
        let glyphs = buffer.glyphs();
        let live = glyphs.iter().take_while(|g| g.id != DELETED).count();
        let Some(gone) = glyphs.get(live).map(|g| g.cluster) else { break };
        buffer.keep(live)?;
        if buffer.written() == 0
            && let Some(next) = buffer.ahead(1).map(|g| g.cluster)
        {
            let mut k = 1usize;
            while let Some(g) = buffer.ahead_mut(k).filter(|g| g.cluster == next) {
                g.cluster = gone.min(next);
                k = k.saturating_add(1);
            }
        }
        buffer.replace(1, &[])?;
    }
    buffer.rewind()
}

/// 進む向きに数えた番号と、並びの番号（終わりから当てる副表は、逆に数える）。
#[derive(Debug, Clone, Copy)]
struct Order {
    len: usize,
    back: bool,
}

impl Order {
    fn place(self, at: usize) -> Option<usize> {
        let from_end = self.len.checked_sub(at)?.checked_sub(1)?;
        Some(if self.back { from_end } else { at })
    }
}

#[cfg(test)]
mod tests;
