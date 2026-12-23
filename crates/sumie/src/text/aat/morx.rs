//! `morx`：字形の置き換え。鎖ごとに、効く旗を feature から決め、旗の当たる副表を順に当てる。
//!
//! 字形の並びは、もとの字の順のまま、その場で書き換える。数を変えるのは挿入（種類 5）だけで、消した字形は [`DELETED`] の印のまま次の
//! 副表へ渡し、全部のあとで取り除く。右から左の区切りでも並びは裏返さず、副表の進む向きだけを替える。
//!
//! どの置き換えも、字形の旗を変えない（見えない字を置き換えた字形は、見えないまま。見えない字のそばに挿した字形も見えない）。

use super::feature::{Asked, chain_flags};
use super::lookup::Lookup;
use super::state::{Act, Entry, MANY, Machine, any_start, drive, index, run_machine};
use super::{COPIED, DELETED, DONT_ADVANCE, GONE, Order, SET_MARK, VERTICAL, classed, gone, next_subtable};
use crate::budget::Budget;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, cut, tail, u16_at, u32_at};
use crate::mem::MVec;
use crate::text::buffer::{Glyph, GlyphBuffer};
use crate::text::steps::Steps;

/// 終わりの字形から当てる（[`LOGICAL`] がなければ、見た目の終わり）。
const DESCENDING: u32 = 0x4000_0000;
/// 横書きにも縦書きにも効く。
const BOTH: u32 = 0x2000_0000;
/// 進む向きを、見た目の順でなく、もとの字の順で数える。
const LOGICAL: u32 = 0x1000_0000;

/// 合字：積んだ字形に動きを当てる。
const PERFORM: u16 = 0x2000;
/// 並べ替え：範囲の終わり。
const MARK_LAST: u16 = 0x2000;

/// 合字の動きの旗。
const LAST: u32 = 0x8000_0000;
const STORE: u32 = 0x4000_0000;

/// 合字の部品を積む深さ。これを超えたら、古いものから落ちる。
const DEPTH: usize = 64;

/// `morx` を当てる。`glyphs` は書体の字形の数、`asked` は求める feature の設定と言語（既定なら空）。消した字形は [`DELETED`] のまま並びに
/// 残る（[`super::finish`] で取り除く）。挿入で字形の数が増えることがある。歩数を使い切ったか、挿す字形が数の頭打ち
/// （[`GlyphBuffer::capped`]）に当たって、途中でやめたら偽。
pub(crate) fn substitute(
    morx: &[u8],
    glyphs: u16,
    asked: &Asked<'_>,
    buffer: &mut GlyphBuffer<'_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    if u16_at(morx, 0).is_none_or(|v| v == 0) {
        return Ok(true);
    }
    let many = buffer.rest() >= MANY;
    let mut old = Replaced { list: MVec::new(budget), seen: MVec::new(budget), many };
    let mut rest = tail(morx, 8).unwrap_or(&[]);
    for _ in 0..u32_at(morx, 4).unwrap_or(0) {
        // 副表のない鎖だけを並べた表でも、鎖の数だけ引く
        if !steps.take(budget, 1)? {
            return Ok(false);
        }
        // 鎖の頭は 16 バイト：既定の旗・長さ・feature の数・副表の数
        let (Some(default), Some(len)) = (u32_at(rest, 0), u32_at(rest, 4).and_then(|l| usize::try_from(l).ok()))
        else {
            break;
        };
        let (chain, next) = rest.split_at_checked(len).unwrap_or((rest, &[]));
        let (Some(features), Some(subtables)) = (u32_at(chain, 8), u32_at(chain, 12)) else { break };
        let features = usize::try_from(features).unwrap_or(usize::MAX);
        let rows = Records::new(chain, 16, features, 12);
        let Some(flags) = chain_flags(default, rows, asked, steps, budget)? else { return Ok(false) };
        let mut sub = features.checked_mul(12).and_then(|n| tail(chain, n.checked_add(16)?)).unwrap_or(&[]);
        for _ in 0..subtables {
            if !steps.take(budget, 1)? {
                return Ok(false);
            }
            // 副表の始めの、表の頭からの位置
            let start = chain.len().saturating_sub(sub.len()).saturating_add(morx.len().saturating_sub(rest.len()));
            let Some(s) = next_subtable(&mut sub, 12, false) else { break };
            let (coverage, on) = (u32_at(s, 4).unwrap_or(0), u32_at(s, 8).unwrap_or(0));
            if on & flags == 0 || coverage & (VERTICAL | BOTH) == VERTICAL {
                continue;
            }
            // 副表の中の位置は、副表の外も指せる：`morx` の終わりまで読む（HarfBuzz）。Thonburi などの合字の表は、思わぬ並びで部品の番号が
            // 大きくなると、後ろの副表の中身を値として読む
            let body = tail(morx, start.saturating_add(12)).unwrap_or(&[]);
            let order = Order { len: buffer.rest(), back: backwards(coverage, asked.rtl) };
            if !subtable(body, coverage, glyphs, Line { buffer, old: &mut old, order }, steps, budget)? {
                return Ok(false);
            }
        }
        rest = next;
    }
    Ok(true)
}

/// もとの字の順の、終わりの字形から当てるか。旗は見た目の順で書いてあるので、右から左では逆になる。
fn backwards(coverage: u32, rtl: bool) -> bool {
    (coverage & DESCENDING != 0) != (rtl && coverage & LOGICAL == 0)
}

/// 副表 1 つを当てる。読めない副表と知らない種類は、何もしない。歩数を使い切ったか、字形の数の頭打ちに当たったら偽。
fn subtable(
    d: &[u8],
    coverage: u32,
    glyphs: u16,
    mut line: Line<'_, '_, '_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    let machine = |more: usize| Machine::wide(d, more, glyphs);
    let part = |at: usize| usize::try_from(u32_at(d, at)?).ok().and_then(|o| tail(d, o));
    match coverage & 0xff {
        0 => {
            let Some(m) = machine(0) else { return Ok(true) };
            run_machine(&m, &mut Rearrangement { line, first: 0, last: 0 }, steps, budget)
        }
        1 => {
            let (Some(m), Some(tables)) = (machine(4), part(16)) else { return Ok(true) };
            run_machine(&m, &mut Contextual { line, tables, glyphs, mark: None }, steps, budget)
        }
        2 => {
            let (Some(m), Some(actions), Some(components), Some(ligatures)) =
                (machine(2), part(16), part(20), part(24))
            else {
                return Ok(true);
            };
            let stack = Stack { at: [0; DEPTH], top: 0, len: 0 };
            run_machine(&m, &mut Ligature { line, actions, components, ligatures, stack }, steps, budget)
        }
        4 => {
            let Some(table) = Lookup::new(d, 2, glyphs) else { return Ok(true) };
            let each = table.search().saturating_add(1);
            for at in 0..line.order.len {
                if !steps.take(budget, each)? {
                    return Ok(false);
                }
                line.replace(at, &table)?;
            }
            Ok(true)
        }
        5 => {
            let (Some(m), Some(with)) = (machine(4), part(16)) else { return Ok(true) };
            insert(&m, Insertion { line, with, now: 0, mark: 0 }, steps, budget)
        }
        _ => Ok(true),
    }
}

/// 置き換えて、並びから消えた字形（重なりなし。[`super::state::Act::replaced`]）。使うまで場所を取らない。
struct Replaced<'b> {
    list: MVec<'b, u16>,
    /// 字形の番号ごとの、もう入れた印
    seen: MVec<'b, u64>,
    /// 覚えるか：`morx` を当てる前の字形の数で決まり、挿入で増えても変わらない（HarfBuzz）
    many: bool,
}

impl Replaced<'_> {
    fn add(&mut self, g: GlyphId) -> Result<(), Error> {
        if self.seen.is_empty() {
            self.seen.resize_to(1 << 10, 0)?;
        }
        let bit = 1u64.wrapping_shl(u32::from(g.0 & 63));
        if let Some(word) = self.seen.get_mut(usize::from(g.0 >> 6)).filter(|w| **w & bit == 0) {
            *word |= bit;
            self.list.push(g.0)?;
        }
        Ok(())
    }
}

/// 副表の進む向きに数えた、字形の並び。数は変わらない（変える挿入は [`Insertion`]）。
struct Line<'r, 'b, 'o> {
    buffer: &'r mut GlyphBuffer<'b>,
    old: &'r mut Replaced<'o>,
    order: Order,
}

impl Line<'_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.buffer.ahead(self.order.place(at)?).map(|g| g.id)
    }

    fn whole(&self, at: usize) -> Option<Glyph> {
        self.buffer.ahead(self.order.place(at)?).copied()
    }

    /// 並べ替えで、字形を丸ごと置く。
    fn overwrite(&mut self, at: usize, with: Glyph) {
        if let Some(g) = self.order.place(at).and_then(|k| self.buffer.ahead_mut(k)) {
            *g = with;
        }
    }

    /// 前の副表までに消えた字形の `k` 番目。
    fn replaced(&self, k: usize) -> Option<GlyphId> {
        self.old.list.get(k).copied().map(GlyphId)
    }

    fn set(&mut self, at: usize, id: GlyphId) -> Result<(), Error> {
        if let Some(g) = self.order.place(at).and_then(|k| self.buffer.ahead_mut(k)) {
            if g.id != id && self.old.many {
                self.old.add(g.id)?;
            }
            // 消した字形に番号を置いても（消した字形を部品にした合字）、消したまま（HarfBuzz）
            g.lig.part = if gone(g) { GONE } else { 0 };
            g.id = id;
        }
        Ok(())
    }

    /// 合字の部品を消す。消える前の番号を残す（[`super::classed`]）。
    fn consume(&mut self, at: usize) -> Result<(), Error> {
        if let Some(g) = self.order.place(at).and_then(|k| self.buffer.ahead_mut(k)).filter(|g| g.id != DELETED) {
            g.lig.no = classed(g).0;
        }
        self.set(at, DELETED)
    }

    /// 表に値のある字形を置き換える（消した字形は変えない。値 0 は字形 0 に置き換える：Apple の仕様は「変えない」と書くが、
    /// HarfBuzz と harfrust は置き換える）。
    fn replace(&mut self, at: usize, table: &Lookup<'_>) -> Result<(), Error> {
        match self.glyph(at).filter(|&g| g != DELETED).and_then(|g| table.u16(g)) {
            Some(to) => self.put(at, to),
            None => Ok(()),
        }
    }

    /// 表の値を入れる。値で消した字形は、どのクラスでもない（[`super::classed`]）。
    fn put(&mut self, at: usize, id: u16) -> Result<(), Error> {
        if id == DELETED.0
            && let Some(g) = self.order.place(at).and_then(|k| self.buffer.ahead_mut(k))
        {
            g.lig.no = DELETED.0;
        }
        self.set(at, GlyphId(id))
    }

    /// `a` 番目から `b` 番目までを 1 つのまとまりにする。`outer` なら、端の字形と同じまとまりの、外の字形も（合字）。並べ替えでは、
    /// 進む向きの始めの側の外は、もとのまま残る（後ろから当てる副表か、向きが文字の種類と逆の区切りで違いが出る。HarfBuzz）。見た字形
    /// 1 つが 1 歩。歩数を使い切ったら偽。
    fn merge(
        &mut self,
        (a, b): (usize, usize),
        outer: bool,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error> {
        // 進む向きの先の側の外と、始めの側の外
        let (after, before) = (outer || !self.order.back, outer || self.order.back);
        let (Some(a), Some(b)) = (self.order.place(a), self.order.place(b)) else { return Ok(true) };
        let (from, to) = (a.min(b), a.max(b));
        let cluster = |s: &Self, k: usize| s.buffer.ahead(k).map(|g| g.cluster);
        let (Some(first), Some(last)) = (cluster(self, from), cluster(self, to)) else { return Ok(true) };
        let mut low = first;
        for k in from..=to {
            if !steps.take(budget, 1)? {
                return Ok(false);
            }
            low = low.min(cluster(self, k).unwrap_or(low));
        }
        let mut k = from;
        while k <= to || (after && last != low && cluster(self, k) == Some(last)) {
            if k > to && !steps.take(budget, 1)? {
                return Ok(false);
            }
            if let Some(g) = self.buffer.ahead_mut(k) {
                g.cluster = low;
            }
            k = k.saturating_add(1);
        }
        let mut k = from;
        while let Some(prev) = k.checked_sub(1).filter(|&k| before && first != low && cluster(self, k) == Some(first)) {
            if !steps.take(budget, 1)? {
                return Ok(false);
            }
            if let Some(g) = self.buffer.ahead_mut(prev) {
                g.cluster = low;
            }
            k = prev;
        }
        Ok(true)
    }
}

/// 並べ替え（種類 0）：印を付けた範囲の、始めと終わりの 2 つまでの字形を、反対の端へ動かす。
struct Rearrangement<'r, 'b, 'o> {
    line: Line<'r, 'b, 'o>,
    /// 範囲の始めと、終わりの次
    first: usize,
    last: usize,
}

/// 動きの種類。
const VERB: u16 = 0xf;

/// これより長い範囲は、並べ替えない（HarfBuzz）。
const LONGEST: usize = 64;

/// 動きの種類ごとの、範囲の始め・終わりから反対の端へ動かす字形の数。
const MOVED: [(usize, usize); 16] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (1, 1),
    (2, 0),
    (2, 0),
    (0, 2),
    (0, 2),
    (1, 2),
    (1, 2),
    (2, 1),
    (2, 1),
    (2, 2),
    (2, 2),
    (2, 2),
    (2, 2),
];

/// 始めの 2 つ・終わりの 2 つを、動かしたあとで入れ替える動きの種類（ビットの番号が種類）。
const FIRST_SWAPPED: u16 = 1 << 5 | 1 << 11 | 1 << 13 | 1 << 15;
const LAST_SWAPPED: u16 = 1 << 7 | 1 << 9 | 1 << 14 | 1 << 15;

/// 長さ `n` の範囲を並べ替えたあとの `k` 番目に来る字形の、もとの番号。
fn moved_from(verb: u16, (left, right): (usize, usize), n: usize, k: usize) -> usize {
    let swapped = |set: u16, k: usize| if set.wrapping_shr(verb.into()) & 1 != 0 { k ^ 1 } else { k };
    if k < right {
        return n.saturating_sub(right).saturating_add(swapped(LAST_SWAPPED, k));
    }
    match k.checked_sub(n.saturating_sub(left)) {
        Some(k) => swapped(FIRST_SWAPPED, k),
        None => k.saturating_add(left).saturating_sub(right),
    }
}

impl Act for Rearrangement<'_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.line.glyph(at)
    }

    fn replaced(&self, k: usize) -> Option<GlyphId> {
        self.line.replaced(k)
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        e.flags & VERB != 0
    }

    fn act(
        &mut self,
        at: usize,
        e: &Entry<'_>,
        _: bool,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error> {
        if e.flags & SET_MARK != 0 {
            self.first = at;
        }
        if e.flags & MARK_LAST != 0 {
            self.last = self.line.order.len.min(at.saturating_add(1));
        }
        let verb = e.flags & VERB;
        let ends = MOVED.get(usize::from(verb)).copied().unwrap_or((0, 0));
        let range = self.last.saturating_sub(self.first);
        if verb == 0 || !(ends.0.saturating_add(ends.1)..=LONGEST).contains(&range) {
            return Ok(true);
        }
        // 今の字形までを 1 つのまとまりにしてから動かす。動かす範囲の字形 1 つも 1 歩
        let end = self.line.order.len.saturating_sub(1).min(at);
        if !self.line.merge((self.first, end), false, steps, budget)? || !steps.take(budget, range as u64)? {
            return Ok(false);
        }
        // 反対の端へ動かす字形（始めの 2 つまでと、終わりの 2 つまで）だけを写しておき、間は、空く側から順にずらす
        let held = |from: usize| match from.checked_sub(range.saturating_sub(ends.1)) {
            Some(k) => Some(k.saturating_add(2)),
            None => Some(from).filter(|&k| k < ends.0),
        };
        let mut old = [Glyph::new(DELETED, 0); 4];
        for from in (0..ends.0).chain(range.saturating_sub(ends.1)..range) {
            let g = self.line.whole(self.first.saturating_add(from));
            if let (Some(g), Some(slot)) = (g, held(from).and_then(|k| old.get_mut(k))) {
                *slot = g;
            }
        }
        for k in 0..range {
            let k = if ends.1 > ends.0 { range.saturating_sub(k).saturating_sub(1) } else { k };
            let from = moved_from(verb, ends, range, k);
            let g = match held(from) {
                Some(k) => old.get(k).copied(),
                None => self.line.whole(self.first.saturating_add(from)),
            };
            if let Some(g) = g {
                self.line.overwrite(self.first.saturating_add(k), g);
            }
        }
        Ok(true)
    }
}

/// 文脈の置き換え（種類 1）。
struct Contextual<'r, 'b, 'o, 'a> {
    line: Line<'r, 'b, 'o>,
    /// 置き換えの表の位置の並び（32 ビット。並びの頭から）
    tables: &'a [u8],
    glyphs: u16,
    mark: Option<usize>,
}

impl Contextual<'_, '_, '_, '_> {
    fn replace(
        &mut self,
        at: usize,
        table: Option<usize>,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error> {
        let Some(k) = table else { return Ok(true) };
        let table = k.checked_mul(4).and_then(|k| usize::try_from(u32_at(self.tables, k)?).ok());
        let table = table.and_then(|o| Lookup::new(tail(self.tables, o)?, 2, self.glyphs));
        if !steps.take(budget, table.map_or(0, |t| t.search()).saturating_add(1))? {
            return Ok(false);
        }
        if let Some(table) = table {
            self.line.replace(at, &table)?;
        }
        Ok(true)
    }
}

impl Act for Contextual<'_, '_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.line.glyph(at)
    }

    fn replaced(&self, k: usize) -> Option<GlyphId> {
        self.line.replaced(k)
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        index(e, 0).is_some() || index(e, 1).is_some()
    }

    fn act(
        &mut self,
        at: usize,
        e: &Entry<'_>,
        end: bool,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error> {
        // 文の終わりでは、印を置いてあるときだけ動く（今の字形は最後の字形）。印を置いていなければ、印は 1 つ目の字形
        if !end || self.mark.is_some() {
            let current = if end { at.saturating_sub(1) } else { at };
            if !self.replace(self.mark.unwrap_or(0), index(e, 0), steps, budget)?
                || !self.replace(current, index(e, 1), steps, budget)?
            {
                return Ok(false);
            }
        }
        if e.flags & SET_MARK != 0 {
            self.mark = Some(at);
        }
        Ok(true)
    }
}

/// 合字の部品の積み上げ。
struct Stack {
    at: [usize; DEPTH],
    /// 次に積む所
    top: usize,
    len: usize,
}

impl Stack {
    /// 上から `k` 番目（0 が最後に積んだもの）。
    fn peek(&self, k: usize) -> Option<usize> {
        if k >= self.len {
            return None;
        }
        let i = self.top.checked_add(DEPTH)?.checked_sub(k)?.checked_sub(1)?;
        self.at.get(i.checked_rem(DEPTH)?).copied()
    }

    fn push(&mut self, at: usize) {
        if let Some(slot) = self.at.get_mut(self.top) {
            *slot = at;
        }
        self.top = self.top.saturating_add(1).checked_rem(DEPTH).unwrap_or(0);
        self.len = self.len.saturating_add(1).min(DEPTH);
    }

    /// 上から `n` 個を下ろす（`n` は積んである数まで）。
    fn drop_top(&mut self, n: usize) {
        self.top = self.top.saturating_add(DEPTH).saturating_sub(n).checked_rem(DEPTH).unwrap_or(0);
        self.len = self.len.saturating_sub(n);
    }
}

/// 合字（種類 2）。
struct Ligature<'r, 'b, 'o, 'a> {
    line: Line<'r, 'b, 'o>,
    actions: &'a [u8],
    components: &'a [u8],
    ligatures: &'a [u8],
    stack: Stack,
}

impl Ligature<'_, '_, '_, '_> {
    /// 積んだ字形に、`first` 番目からの動きを上から順に当てる。動きごとに 1 歩。部品の値を足していき、置く印のある動きで、和の番号の
    /// 合字を今の字形に置いて、それまでの部品を消す（和は戻さない）。合字は積み上げに残る。
    fn perform(&mut self, first: usize, steps: &mut Steps, budget: &Budget<'_>) -> Result<bool, Error> {
        let (mut sum, mut taken) = (0usize, 0usize);
        for k in 0usize.. {
            if !steps.take(budget, 1)? {
                return Ok(false);
            }
            // 積んだ字形が足りなければ、積み上げを空にしてやめる
            let Some(at) = self.stack.peek(taken) else {
                self.stack.len = 0;
                break;
            };
            let Some(action) = first.checked_add(k).and_then(|k| u32_at(self.actions, k.checked_mul(4)?)) else {
                break;
            };
            // 下の 30 ビットは、符号つきの数
            let offset = (action << 2).cast_signed() >> 2;
            let part = self.line.glyph(at).and_then(|g| {
                let k = i32::from(g.0).checked_add(offset)?;
                u16_at(self.components, usize::try_from(k).ok()?.checked_mul(2)?)
            });
            let Some(part) = part else { break };
            sum = sum.saturating_add(part.into());
            if action & (LAST | STORE) != 0 {
                let Some(id) = sum.checked_mul(2).and_then(|k| u16_at(self.ligatures, k)) else { break };
                let top = self.stack.peek(0).unwrap_or(at);
                for k in 0..taken {
                    if let Some(at) = self.stack.peek(k) {
                        self.line.consume(at)?;
                    }
                }
                self.line.put(at, id)?;
                self.stack.drop_top(taken);
                taken = 0;
                if !self.line.merge((at, top), true, steps, budget)? {
                    return Ok(false);
                }
            }
            taken = taken.saturating_add(1);
            if action & LAST != 0 {
                break;
            }
        }
        Ok(true)
    }
}

impl Act for Ligature<'_, '_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.line.glyph(at)
    }

    fn replaced(&self, k: usize) -> Option<GlyphId> {
        self.line.replaced(k)
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        e.flags & PERFORM != 0
    }

    fn act(
        &mut self,
        at: usize,
        e: &Entry<'_>,
        end: bool,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error> {
        // 文の終わりでは動かない（HarfBuzz・harfrust。CoreText は動く）
        if end {
            return Ok(true);
        }
        // 同じ字形に留まって 2 度積んでも、1 つと数える
        if e.flags & SET_MARK != 0 && self.stack.peek(0) != Some(at) {
            self.stack.push(at);
        }
        match u16_at(e.more, 0) {
            Some(first) if e.flags & PERFORM != 0 => self.perform(first.into(), steps, budget),
            _ => Ok(true),
        }
    }
}

/// 挿入の旗：今の字形・印の字形の前に挿す（なければ後ろ）。
const BEFORE: u16 = 0x800;
const MARK_BEFORE: u16 = 0x400;
/// 挿す数（下の 10 ビット：今の字形のそばと、印の字形のそば。どちらも 31 まで）。
const INSERTED: u16 = 0x1f;
const INSERTED_SHIFT: u32 = 5;
const MOST: usize = 31;

/// 挿入の副表 1 つの決まった歩数：書く側と、戻るときの置き場の確保の分。
const INSERT_STEPS: usize = 64;

/// 挿入（種類 5）を当てる。字形の数が変わるので、動き出す字形があれば、進む向きにそろえた並びを読む側から書く側へ移しながら動かす。
/// 並びの全部を写すので、字形 1 つが 1 歩と、[`INSERT_STEPS`]。歩数を引くだけで、手間は並びの口が、写した分だけ払う（[`Insertion::put`] も）。
fn insert(
    m: &Machine<'_>,
    mut a: Insertion<'_, '_, '_, '_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    match any_start(m, &a, steps, budget)? {
        None => return Ok(false),
        Some(false) => return Ok(true),
        Some(true) if !steps.take_remembered(a.line.order.len.saturating_add(INSERT_STEPS) as u64) => return Ok(false),
        Some(true) => {}
    }
    let back = core::mem::replace(&mut a.line.order.back, false);
    if back {
        a.line.buffer.reverse()?;
    }
    let whole = drive(m, &mut a, steps, budget)?;
    a.line.buffer.rewind()?;
    if back {
        a.line.buffer.reverse()?;
    }
    Ok(whole)
}

/// 挿入の途中。字形の番号は、挿した字形も数える（書いた分の後ろに、まだ読んでいない分が続く 1 本の並びの番号）。
struct Insertion<'r, 'b, 'o, 'a> {
    line: Line<'r, 'b, 'o>,
    /// 挿す字形の番号の並び
    with: &'a [u8],
    /// 今の字形（[`Act::now`]）
    now: usize,
    mark: usize,
}

impl Insertion<'_, '_, '_, '_> {
    /// `at` 番目の字形の前か後ろに、表の `first` 番目からの `n` 個を挿す。挿した数を返す：表が足りなければ 0、歩数か字形の数の頭打ちに
    /// 当たれば `None`。挿す字形 1 つと、書いた所（前に挿した所。初めは並びの頭）から `at` までの字形 1 つが、それぞれ 1 歩。
    fn put(
        &mut self,
        at: usize,
        before: bool,
        (first, n): (Option<usize>, usize),
        steps: &mut Steps,
    ) -> Result<Option<usize>, Error> {
        let Some(row) = first.and_then(|k| cut(self.with, k.checked_mul(2)?, n.checked_mul(2)?)) else {
            return Ok(Some(0));
        };
        if n == 0 {
            return Ok(Some(0));
        }
        let buffer = &mut *self.line.buffer;
        let far = buffer.written().abs_diff(at);
        if !steps.take_remembered(far.saturating_add(n) as u64) {
            return Ok(None);
        }
        let mut with = [GlyphId(0); MOST];
        for (k, slot) in with.iter_mut().enumerate().take(n) {
            *slot = GlyphId(u16_at(row, k.saturating_mul(2)).unwrap_or(0));
        }
        let end = buffer.written();
        match end.checked_sub(at) {
            Some(back) => buffer.back(back)?,
            None => buffer.keep(far)?,
        }
        // 終わりのあとに挿すときは、最後の字形のそば
        let Some(like) = buffer.ahead(0).or_else(|| buffer.behind(0)).copied() else { return Ok(Some(0)) };
        if !before {
            buffer.keep(1)?;
        }
        if !buffer.add_new(with.get(..n).unwrap_or(&[]), like)? {
            return Ok(None);
        }
        // 「消した」印と、GDEF のクラスは、そばの字形から、挿した字形の並びに沿って伝わる（前に挿すなら、終わりはそばの字形）。クラスは、
        // 0xFFFF でない字形を挿すたびに、その字形のものになる
        let (mut lost, mut class) = (gone(&like), classed(&like));
        for k in (0..n).rev() {
            let Some(g) = buffer.behind_mut(k) else { break };
            if g.id == DELETED {
                (lost, g.lig.no) = (true, class.0);
            } else {
                class = g.id;
            }
            g.lig.part = if lost { GONE } else { 0 };
        }
        if let Some(g) = buffer.ahead_mut(0).filter(|_| before) {
            g.lig.no = class.0;
            g.lig.part = if lost { GONE | COPIED } else { COPIED };
        }
        Ok(Some(n))
    }
}

impl Act for Insertion<'_, '_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        let written = self.line.buffer.written();
        if self.line.order.back {
            return self.line.glyph(at);
        }
        match written.checked_sub(at) {
            Some(back @ 1..) => self.line.buffer.behind(back.saturating_sub(1)),
            _ => self.line.buffer.ahead(at.saturating_sub(written)),
        }
        .map(|g| g.id)
    }

    fn replaced(&self, k: usize) -> Option<GlyphId> {
        self.line.replaced(k)
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        e.flags & (INSERTED << INSERTED_SHIFT | INSERTED) != 0 && (index(e, 0).is_some() || index(e, 1).is_some())
    }

    fn act(&mut self, at: usize, e: &Entry<'_>, _: bool, steps: &mut Steps, _: &Budget<'_>) -> Result<bool, Error> {
        let count = |flags: u16| usize::from(flags & INSERTED);
        // 印の字形のそばに挿すと、今の字形は、挿した分だけ後ろへずれる
        let marked = (index(e, 1), count(e.flags));
        let Some(n) = self.put(self.mark, e.flags & MARK_BEFORE != 0, marked, steps)? else {
            return Ok(false);
        };
        // 印は、挿す前の番号のまま付ける（ずれた分だけ、今の字形より前に付く。HarfBuzz）
        if e.flags & SET_MARK != 0 {
            self.mark = at;
        }
        let at = at.saturating_add(n);
        let here = (index(e, 0), count(e.flags >> INSERTED_SHIFT));
        let Some(n) = self.put(at, e.flags & BEFORE != 0, here, steps)? else { return Ok(false) };
        // 留まるなら、挿す前に今の字形があった所から（前に挿していれば、挿した字形から）続ける
        self.now = if e.flags & DONT_ADVANCE != 0 { at } else { at.saturating_add(n) };
        Ok(true)
    }

    fn now(&self, _: usize) -> usize {
        self.now
    }
}

#[cfg(test)]
mod tests;
