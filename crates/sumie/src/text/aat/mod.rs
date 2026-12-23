//! AAT の組版（ADR-29・ADR-36）：Apple の TrueType の表 `morx`（置き換え）・`kerx` と `ankr`・Apple の形の `kern`（位置）・`trak`
//! （字の間）。OpenType の表を持たない macOS のシステムの書体は、これで組む。表の形は Apple の TrueType Reference Manual から書く。
//! 仕様がはっきり言わない所は、harfrust・HarfBuzz（Chrome の組版）・CoreText に小さな書体を組ませた出力で決めた（architecture.md §7.2 の K）。
//!
//! 中のモジュール：[`lookup`]（字形から値の表）・[`state`]（状態機械）・[`feature`]（求める feature の組）・[`morx`]・[`kerx`]・
//! [`kern`]・[`ankr`]・[`trak`]。
//!
//! 使い方（H）。どれも HarfBuzz の出力で決めた：
//! 1. 字を並べて [`morx::substitute`]。並べ替えと挿入（M6）が要れば、そう返す。区切りの切り方で結果が変わる書体がある
//!    （[`state`] の「動き出す字形がなければ飛ばす」）ので、Chrome と同じ所で区切る
//! 2. 書体の GDEF に字形のクラスがあれば、**置き換えたあとの字形**（[`classed`]）のクラスで、結合の記号の旗（[`Placing::skip`]）を
//!    付け直す。なければ、字の性質で付けた旗のまま（見えない字の旗は、どちらでも残す）
//! 3. 位置（どの表を当てるかは、architecture.md §7.1 の「方式の選び方」の 2 段）：
//!    - GPOS を当てない書体の `kerx`・`kern`：消した字形を並びに残したまま（送りは 0 で始める）、字形ごとの送りを
//!      [`super::buffer::GlyphPos`] に書き、[`kerx::apply_kerx`] か [`kern::apply_kern`]。ほかの字形に結ぶ字形と、行から離れる動きは
//!      [`Links`] に貯め、[`Links::settle`] で位置に直し、[`finish`] で消した字形を取り除く。`kern` が **OpenType の形でも**（当てるのは
//!      単位 O の口）、消した字形を残したまま当てる：Helvetica Neue の「ff!」、Athelas の「fl,」の間は詰まらない
//!    - GPOS を当てる書体：**先に** [`finish`] で消した字形を取り除き（位置は空の並びを渡す）、GPOS を当てる。GPOS に
//!      `kern` の feature がなくて `kerx` か Apple の `kern` に戻るとき（2 段目）も、取り除いたあとに当てる。このとき HarfBuzz が当てるのは
//!      行に沿う対の副表（形 0・2・3・6）だけで、形 1・4 と、行から離れる副表は当てない（それだけを当てる口は、まだない。システムの書体で
//!      2 段目に当たるのは `.HiraKakuInterface-W8` だけ）
//! 4. 見えない字（[`super::buffer::invisible`]。Default_Ignorable の全部ではない）は、字形も描かない。`morx` が別の字形に置き換えたあとでも
//!    同じ（旗で決める）で、書体に輪郭があっても描かない（Helvetica の U+00AD はハイフンの字形）。カーニングのあと、**結びを位置に直す前**
//!    に、その送りと横のずれを 0 にする（縦のずれは残す）：結ばれた字形が元まで戻る分に、その送りとずれは入らない。消した字形は、結びを
//!    直すときはまだ並びにある。結合の記号の送りを 0 にするかと、その順（GPOS と `trak` の前か、見えない字と同じ所か）と、0 にする分だけ左へずらすかは、文字の
//!    種類と書体の持つ表で違う（H が決める）。GPOS を当てずに `kerx` を当てる書体では 0 にしない。`kerx` を持っていても
//!    GPOS を当てる書体（ヒラギノ角ゴシック W8）では、hb-shape は 0 にする。ただし `font-kerning: none` のとき、Chrome 159 は残す（hb-shape と
//!    食い違う。H が Chrome と照らして決める）
//! 5. `trak` と `STAT` を持つ書体では、[`trak::tracking`] の量（端数のまま）を字形の送りに足す。**足さないのは、次の字から来た字形**
//!    （並びの 1 つ目の字形には、それでも足す）：
//!    - 一般の分類が Mn・Mc・Me の字（結合の記号）
//!    - ZWJ と、ZWJ のすぐ後ろの絵文字（Extended_Pictographic。© も入り、# や数字は入らない）、国旗の組の 2 つ目、肌の色
//!      （U+1F3FB〜1F3FF）、半角の濁点と半濁点（U+FF9E・FF9F）
//!
//!    まとまり（`cluster`）や、UAX #29 の書記素では決まらない：1 つの字からできた 2 つの字形には両方に足し、子音のつながり（ગ્લ）の
//!    2 つ目の子音・ハングルの字母・U+0E33 にも足す。並べ替えで前に出た母音の記号には、並びの頭でなければ足さない
//!
//!    送りとずれを、（書体の単位の整数, 量の個数）の組で持つと、HarfBuzz と同じになる：
//!    - 送りの個数は、量を足す字形で 1、ほかは 0。量を足したあとで送りを 0 にする字形（見えない字と、4 の所で 0 にする記号）は、個数も
//!      0（左へずらすなら、その個数もずれに移す）
//!    - 結びを位置に直すとき、ずれの個数は「結びの元（[`Links::settle`] が返す。GPOS の記号でも同じ）より前の個数の和 − 自分より前の
//!      個数の和」。結ばれていなければ 0。この和には、消した字形の 1 も入る
//!    - 字形の位置は [`trak::reach`]（それより前の送りの和 ＋ 自分のずれ, それより前の送りの個数の和 ＋ 自分のずれの個数）。こちらの和は、
//!      消した字形を取り除いた並びで数える。書いた `letter-spacing` は、そのあとに画素の単位で足す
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

/// GDEF のクラスを引く字形。合字の部品として消えた字形は、消える前の字形のクラスのまま（HarfBuzz）：記号が合字に入ったあとも、対の
/// カーニングは、その抜けがらを飛ばす。置き換えで消した字形は、どのクラスでもない（表にない番号を返す）。消える前の番号は、AAT の組版では
/// 使わない `Glyph::lig` に置く。
pub(crate) fn classed(g: &Glyph) -> GlyphId {
    if g.id == DELETED { GlyphId(g.lig.no) } else { g.id }
}

/// 遷移の旗：次の字形へ進まない（どの種類の副表でも同じ）。
const DONT_ADVANCE: u16 = 0x4000;
/// 遷移の旗：今の字形に印を付ける（文脈・挿入・`kerx` の形 4）か、積む（合字・カーニング）か、範囲の始めにする（並べ替え）。
const SET_MARK: u16 = 0x8000;

/// 副表の頭の coverage の旗（`morx`・`kerx` は 32 ビット。`kern` は上の 16 ビットに直して見る）。
const VERTICAL: u32 = 0x8000_0000;
/// `kerx`・`kern`：行から離れる向き（横書きなら y）に動かす
const CROSS_STREAM: u32 = 0x4000_0000;

/// `chars` 字の区切りを、`features` 個の feature を求めて AAT で組む手間の上限（見積もりの式。歩数の持ち分と並べ替える型の大きさに
/// 依るので、`cost` でなくここに置く：係数は `cost` の「O・K」。字を字形に写す分と、送りを引く分は
/// 呼び手が足す）。歩数の持ち分が 1 つの区切りの全部の段に効くので、書体の中身に依らない。
///
/// `chars` は、並べた字形の数で、歩数の持ち分（[`Steps::new`]）に渡すのと同じ数：書体にない合成済みの字を分けて並べるなら、分けたあとの数。
///
/// 確保の式は持たない：文字の見積もりは、木を作る前に実際に組んで数える（M5 の計画）ので、要るのは止まることの保証だけ。山は、置き換わった
/// 字形の番号（65,536 個で頭打ち。約 200 KiB まで）と、字形の数に比例する並びと、求める feature の数に比例する並びの和。
pub(crate) const fn work(chars: u64, features: u64) -> u64 {
    let share = chars.saturating_mul(STEPS_PER_CHAR).saturating_add(STEPS_BASE);
    let steps = share.saturating_mul(cost::SHAPE_STEP);
    let fixed = cost::ALLOC_STEP.saturating_mul(64);
    let rows = if features == 0 { 0 } else { cost::OP_STEP.saturating_mul(feature::FEAT_ROWS as u64) };
    let asked = features
        .saturating_mul(cost::AAT_FEATURE.saturating_mul(2))
        .saturating_add(cost::stable_sort(features, size_of::<feature::Wanted>() as u64))
        .saturating_add(rows);
    // 置き換わった字形を覚える分：歩数 1 つで増えるのは 1 つまで。数は書体の字形の番号の数で頭打ちなので、短い並びほど重い
    let old = if chars < state::MANY as u64 { 0 } else { cost::aat_replaced(share) };
    steps
        .saturating_add(chars.saturating_mul(cost::AAT_GLYPH))
        .saturating_add(asked)
        .saturating_add(old)
        .saturating_add(fixed)
}

/// 長さの付いた副表を前から順に渡す。`head` は副表の頭のバイト数で、頭が切れているか、長さが頭より短ければ、そこで終わる。副表の
/// 長さが表の終わりを超えるときは、ある分だけを渡す。`last`（`kerx`・`kern` の、並びの終わりの副表）なら、書いてある長さで切らず、表の
/// 終わりまでを渡す（HarfBuzz）。
fn next_subtable<'a>(d: &mut &'a [u8], head: usize, last: bool) -> Option<&'a [u8]> {
    let whole = *d;
    let len = usize::try_from(u32_at(whole, 0)?).ok().filter(|&l| l >= head)?;
    let (sub, rest) = whole.split_at_checked(len).unwrap_or((whole, &[]));
    *d = rest;
    Some(if last { whole } else { sub }).filter(|s| s.len() >= head)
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

    /// 結びを位置に直す。結んだ字形の横のずれは、相手のずれに、相手の始めまで戻る分を足したものになる（縦のずれは、結んだときに
    /// 相手のずれを足してある：[`kerx`]）。行から離れる動きの引き継ぎは、縦のずれだけに足す。相手が、また別の字形に結ばれて
    /// いれば、そちらを先に直す（輪になっていれば、初めに着いた字形を、まだ結びのないものとみなして始める）。
    ///
    /// 返すのは、字形ごとの、結びの元の字形（たどった先の、結びのない字形）の番号。結ばれていなければ自分で、結びが 1 つもなければ空の
    /// 並び（使い方の 5）。
    pub(crate) fn settle(mut self, pos: &mut [GlyphPos]) -> Result<MVec<'b, u32>, Error> {
        if self.to.is_empty() {
            return Ok(self.to);
        }
        let budget = self.to.budget();
        // 字形の始めの、行の頭からの距離
        let mut starts: MVec<'_, i64> = MVec::with_capacity(budget, pos.len())?;
        let mut roots: MVec<'b, u32> = MVec::with_capacity(budget, pos.len())?;
        let mut x = 0i64;
        for (k, p) in (0..).zip(pos.iter()) {
            budget.spend(cost::OP_STEP)?;
            starts.push(x)?;
            roots.push(k)?;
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
                    p.y_offset = p.y_offset.saturating_add(if cross { base.y_offset } else { 0 });
                }
                let root = roots.get(from).copied().filter(|_| !cross);
                if let (Some(root), Some(slot)) = (root, roots.get_mut(at)) {
                    *slot = root;
                }
            }
        }
        Ok(roots)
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
    /// 対のカーニングで、右の字形を探すときに飛ばす字形の旗。HarfBuzz が飛ばすのは、GDEF に字形のクラスがなければ、一般の分類が Mn の字
    /// （Mc・Me は飛ばさない）と、見えない字（[`super::buffer::invisible`]）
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
///
/// GPOS のある書体では、位置を決める前に、空の `pos` で呼ぶ（使い方の 3）。
pub(crate) fn finish(buffer: &mut GlyphBuffer<'_>, pos: &mut MVec<'_, GlyphPos>) -> Result<(), Error> {
    // 残す字形の数と、並びの頭で消した字形の数
    let (mut to, mut head) = (0usize, 0usize);
    for (k, g) in buffer.glyphs().iter().enumerate() {
        pos.budget().spend(cost::OP_STEP)?;
        if g.id == DELETED {
            head = if to == 0 { head.saturating_add(1) } else { head };
            continue;
        }
        let p = pos.get(k).copied().unwrap_or_default();
        if let Some(slot) = pos.get_mut(to) {
            *slot = p;
        }
        to = to.saturating_add(1);
    }
    if to == buffer.rest() {
        return Ok(());
    }
    pos.truncate(to);
    // 残す初めの字形のまとまりの全部を、並びの頭のまとまりに移す。消すたびに移すと 2 乗になる
    if head > 0
        && let (Some(first), Some(next)) = (buffer.ahead(0).map(|g| g.cluster), buffer.ahead(head).map(|g| g.cluster))
    {
        let mut k = head;
        while let Some(g) = buffer.ahead_mut(k).filter(|g| g.cluster == next) {
            pos.budget().spend(cost::OP_STEP)?;
            g.cluster = first.min(next);
            k = k.saturating_add(1);
        }
    }
    while buffer.rest() > 0 {
        let mut live = 0usize;
        while buffer.ahead(live).is_some_and(|g| g.id != DELETED) {
            pos.budget().spend(1)?;
            live = live.saturating_add(1);
        }
        buffer.keep(live)?;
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
