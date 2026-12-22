//! `morx`：字形の置き換え。鎖ごとに、効く旗を feature から決め、旗の当たる副表を順に当てる。
//!
//! 字形の並びはその場で書き換え、数を変えない：消した字形は [`DELETED`] の印のまま次の副表へ渡し、全部のあとで取り除く。並べ替え
//! （種類 0）と挿入（種類 5）は M6：ここでは何も動かさずに状態機械だけを走らせ、本当に字形が動く所があれば [`Done::Later`] を返す。
//!
//! どの置き換えも、字形の旗を変えない（見えない字を置き換えた字形は、見えないまま）。

use super::feature::{Asked, chain_flags};
use super::lookup::Lookup;
use super::state::{Act, Entry, MANY, Machine, index, run_machine};
use super::{DELETED, Order, SET_MARK, VERTICAL, next_subtable};
use crate::budget::Budget;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, tail, u16_at, u32_at};
use crate::mem::MVec;
use crate::text::buffer::GlyphBuffer;
use crate::text::steps::Steps;

/// 終わりの字形から当てる。
const DESCENDING: u32 = 0x4000_0000;
/// 横書きにも縦書きにも効く。
const BOTH: u32 = 0x2000_0000;

/// 合字：積んだ字形に動きを当てる。
const PERFORM: u16 = 0x2000;
/// 並べ替え：範囲の終わり。
const MARK_LAST: u16 = 0x2000;

/// 合字の動きの旗。
const LAST: u32 = 0x8000_0000;
const STORE: u32 = 0x4000_0000;

/// 合字の部品を積む深さ。これを超えたら、古いものから落ちる。
const DEPTH: usize = 64;

/// [`substitute`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Done {
    /// 終わりまで当てた
    All,
    /// 歩数を使い切って、途中でやめた
    Stopped,
    /// 並べ替えか挿入が要る（M6。字形の並びは途中のまま）
    Later,
}

/// `morx` を当てる。`glyphs` は書体の字形の数、`asked` は求める feature の設定と言語（既定なら空）。消した字形は [`DELETED`] のまま並びに
/// 残る（[`super::finish`] で取り除く）。
pub(crate) fn substitute(
    morx: &[u8],
    glyphs: u16,
    asked: &Asked<'_>,
    buffer: &mut GlyphBuffer<'_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<Done, Error> {
    if u16_at(morx, 0).is_none_or(|v| v == 0) {
        return Ok(Done::All);
    }
    let mut old = Replaced { list: MVec::new(budget), seen: MVec::new(budget) };
    let mut rest = tail(morx, 8).unwrap_or(&[]);
    for _ in 0..u32_at(morx, 4).unwrap_or(0) {
        // 副表のない鎖だけを並べた表でも、鎖の数だけ引く
        if !steps.take(budget, 1)? {
            return Ok(Done::Stopped);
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
        let Some(flags) = chain_flags(default, rows, asked, steps, budget)? else { return Ok(Done::Stopped) };
        let mut sub = features.checked_mul(12).and_then(|n| tail(chain, n.checked_add(16)?)).unwrap_or(&[]);
        for _ in 0..subtables {
            if !steps.take(budget, 1)? {
                return Ok(Done::Stopped);
            }
            // 副表の始めの、表の頭からの位置
            let start = chain.len().saturating_sub(sub.len()).saturating_add(morx.len().saturating_sub(rest.len()));
            let Some(s) = next_subtable(&mut sub, 12, false) else { break };
            let (coverage, on) = (u32_at(s, 4).unwrap_or(0), u32_at(s, 8).unwrap_or(0));
            if on & flags == 0 || coverage & (VERTICAL | BOTH) == VERTICAL {
                continue;
            }
            // 状態機械の位置は、副表の外も指せる：`morx` の終わりまで読む（HarfBuzz）。Thonburi などの合字の表は、思わぬ並びで部品の番号が
            // 大きくなると、後ろの副表の中身を値として読む。じかに並ぶ値（種類 4 の形 0・8）は、副表の終わりまで
            let near = matches!(u16_at(s, 12), Some(0 | 8)) && coverage & 0xff == 4;
            let body = if near { tail(s, 12) } else { tail(morx, start.saturating_add(12)) }.unwrap_or(&[]);
            let done = subtable(body, coverage, glyphs, buffer, &mut old, steps, budget)?;
            if done != Done::All {
                return Ok(done);
            }
        }
        rest = next;
    }
    Ok(Done::All)
}

/// 副表 1 つを当てる。読めない副表と知らない種類は、何もしない。
fn subtable(
    d: &[u8],
    coverage: u32,
    glyphs: u16,
    buffer: &mut GlyphBuffer<'_>,
    old: &mut Replaced<'_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<Done, Error> {
    let machine = |more: usize| Machine::wide(d, more, glyphs);
    let part = |at: usize| usize::try_from(u32_at(d, at)?).ok().and_then(|o| tail(d, o));
    let order = Order { len: buffer.rest(), back: coverage & DESCENDING != 0 };
    let mut line = Line { buffer, old, order };
    let whole = match coverage & 0xff {
        0 => {
            let Some(m) = machine(0) else { return Ok(Done::All) };
            let mut a = Rearrangement { line, first: 0, last: 0, later: false };
            let whole = run_machine(&m, &mut a, steps, budget)?;
            if a.later {
                return Ok(Done::Later);
            }
            whole
        }
        1 => {
            let (Some(m), Some(tables)) = (machine(4), part(16)) else { return Ok(Done::All) };
            run_machine(&m, &mut Contextual { line, tables, glyphs, mark: None }, steps, budget)?
        }
        2 => {
            let (Some(m), Some(actions), Some(components), Some(ligatures)) =
                (machine(2), part(16), part(20), part(24))
            else {
                return Ok(Done::All);
            };
            let stack = Stack { at: [0; DEPTH], top: 0, len: 0 };
            run_machine(&m, &mut Ligature { line, actions, components, ligatures, stack }, steps, budget)?
        }
        4 => {
            let Some(table) = Lookup::new(d, 2, glyphs) else { return Ok(Done::All) };
            let each = table.search().saturating_add(1);
            for at in 0..line.order.len {
                if !steps.take(budget, each)? {
                    return Ok(Done::Stopped);
                }
                line.replace(at, &table)?;
            }
            true
        }
        5 => {
            let Some(m) = machine(4) else { return Ok(Done::All) };
            let mut a = Insertion { line, later: false };
            let whole = run_machine(&m, &mut a, steps, budget)?;
            if a.later {
                return Ok(Done::Later);
            }
            whole
        }
        _ => true,
    };
    Ok(if whole { Done::All } else { Done::Stopped })
}

/// 置き換えて、並びから消えた字形（重なりなし。[`super::state::Act::replaced`]）。使うまで場所を取らない。
struct Replaced<'b> {
    list: MVec<'b, u16>,
    /// 字形の番号ごとの、もう入れた印
    seen: MVec<'b, u64>,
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

/// 副表の進む向きに数えた、字形の並び。置き換えても数は変わらない。
struct Line<'r, 'b, 'o> {
    buffer: &'r mut GlyphBuffer<'b>,
    old: &'r mut Replaced<'o>,
    order: Order,
}

impl Line<'_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.buffer.ahead(self.order.place(at)?).map(|g| g.id)
    }

    /// 前の副表までに消えた字形の `k` 番目。
    fn replaced(&self, k: usize) -> Option<GlyphId> {
        self.old.list.get(k).copied().map(GlyphId)
    }

    fn set(&mut self, at: usize, id: GlyphId) -> Result<(), Error> {
        if let Some(g) = self.order.place(at).and_then(|k| self.buffer.ahead_mut(k)).filter(|g| g.id != id) {
            if self.order.len >= MANY {
                self.old.add(g.id)?;
            }
            g.id = id;
        }
        Ok(())
    }

    /// 合字の部品を消す。消える前の番号を残す（[`super::classed`]）。
    fn consume(&mut self, at: usize) -> Result<(), Error> {
        if let Some(g) = self.order.place(at).and_then(|k| self.buffer.ahead_mut(k)).filter(|g| g.id != DELETED) {
            g.lig.no = g.id.0;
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
    /// 進む向きの始めの側の外は、もとのまま残る（後ろから当てる副表だけで違いが出る。HarfBuzz）。見た字形 1 つが 1 歩。歩数を使い切ったら偽。
    fn merge(
        &mut self,
        (a, b): (usize, usize),
        outer: bool,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error> {
        let outer = outer || !self.order.back;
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
        while k <= to || (outer && last != low && cluster(self, k) == Some(last)) {
            if k > to && !steps.take(budget, 1)? {
                return Ok(false);
            }
            if let Some(g) = self.buffer.ahead_mut(k) {
                g.cluster = low;
            }
            k = k.saturating_add(1);
        }
        // M5 の左から右では、まとまりはいつも小さい順なので、`first` が `low` と違うことはない（M6 の並べ替えのあとで通る）
        let mut k = from;
        while let Some(before) = k.checked_sub(1).filter(|&k| outer && first != low && cluster(self, k) == Some(first))
        {
            if !steps.take(budget, 1)? {
                return Ok(false);
            }
            if let Some(g) = self.buffer.ahead_mut(before) {
                g.cluster = low;
            }
            k = before;
        }
        Ok(true)
    }
}

/// 並べ替え（種類 0）。動かさずに、動く所があるかだけを見る。
struct Rearrangement<'r, 'b, 'o> {
    line: Line<'r, 'b, 'o>,
    /// 範囲の始めと、終わりの次
    first: usize,
    last: usize,
    later: bool,
}

/// 並べ替えの種類。
const VERB: u16 = 0xf;

/// これより長い範囲は、並べ替えない（HarfBuzz）。
const LONGEST: usize = 64;

/// 並べ替えの種類ごとの、範囲の両端で動かす字形の数。
const MOVED: [usize; 16] = [0, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4];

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
        let moved = MOVED.get(usize::from(verb)).copied().unwrap_or(0);
        let range = self.last.saturating_sub(self.first);
        if moved == 0 || !(moved..=LONGEST).contains(&range) {
            return Ok(true);
        }
        // 動かす字形しかない範囲を、そのままの順で反対の端へ送る動きは、まとまりを 1 つにするだけ
        if matches!((verb, range), (1 | 2, 1) | (4 | 6, 2)) {
            let end = self.line.order.len.saturating_sub(1).min(at);
            return self.line.merge((self.first, end), false, steps, budget);
        }
        self.later = true;
        Ok(false)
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

/// 挿入の、挿す数（今の字形のそばと、印の字形のそば）。
const INSERTED: u16 = 0x3ff;

/// 挿入（種類 5）。動かさずに、挿す所があるかだけを見る。
struct Insertion<'r, 'b, 'o> {
    line: Line<'r, 'b, 'o>,
    later: bool,
}

impl Act for Insertion<'_, '_, '_> {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.line.glyph(at)
    }

    fn replaced(&self, k: usize) -> Option<GlyphId> {
        self.line.replaced(k)
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        e.flags & INSERTED != 0 && (index(e, 0).is_some() || index(e, 1).is_some())
    }

    fn act(&mut self, _: usize, e: &Entry<'_>, _: bool, _: &mut Steps, _: &Budget<'_>) -> Result<bool, Error> {
        // 下の 10 ビットは、今の字形のそばに挿す数と、印の字形のそばに挿す数
        self.later = (e.flags & 0x3e0 != 0 && index(e, 0).is_some()) || (e.flags & 0x1f != 0 && index(e, 1).is_some());
        Ok(!self.later)
    }
}

#[cfg(test)]
mod tests;
