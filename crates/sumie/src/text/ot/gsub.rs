//! GSUB：字形の置き換え（OpenType の「GSUB」の章）。型 1〜4 と 8 をここで当て、5・6 は [`super::context`]、7 は表の読みが開く。
//!
//! 計画の lookup を順に、1 つずつ字形の並びの頭から当てる（型 8 だけは終わりから）。置き換えた字形は、同じ lookup ではもう見ない。

use super::Layout;
use super::context::{Cx, Fixed, Leaf, Second, Seq, Stop, Target, Way, covered, settled};
use super::gdef::{BASE, COMBINING, LIGATURE, MARK, MULTIPLIED, reclassed};
use super::plan::{FeatureRange, Plan, Side};
use super::table::{Lookup, array16, sub, table_at};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, u16_at};
use crate::text::buffer::{Glyph, GlyphBuffer, Lig};
use crate::text::steps::Steps;

/// 計画の置き換えを全部当てる。歩数か字形の数の頭打ちに当たれば、今の字形のまま終わる（[`Steps::exhausted`]・
/// [`GlyphBuffer::capped`] で見分ける）。
pub(crate) fn substitute<'b>(
    budget: &'b Budget<'b>,
    steps: &mut Steps,
    layout: &Layout<'_>,
    plan: &Plan<'b>,
    ranges: &[FeatureRange],
    buffer: &mut GlyphBuffer<'b>,
) -> Result<(), Error> {
    let Some(table) = layout.side_table(Side::Gsub) else { return Ok(()) };
    let mut ligatures = 0u16;
    for &now in plan.lookups(Side::Gsub) {
        // lookup がなくても、字形が 1 つもなくても払う（計画を覚えていれば、区切りごとに回る）
        budget.spend(cost::SHAPE_STEP)?;
        let Some(lookup) = table.lookup(now.index, Side::Gsub.extension()) else { continue };
        let mut cx = Cx::new(budget, steps, (layout.gdef, table), (plan, Side::Gsub), ranges, now);
        let mut run = Run { buffer: &mut *buffer, ligatures: &mut ligatures };
        let done =
            if lookup.kind == 8 { run.backward(&mut cx, &lookup) } else { run.forward(&mut cx, now.index, &lookup) };
        settled(done)?;
        if buffer.written() > 0 {
            buffer.rewind()?;
        }
        if steps.exhausted() || buffer.capped() {
            break;
        }
    }
    Ok(())
}

/// 置き換えの相手：字形の並びと、最後に使った合字の番号。
struct Run<'r, 'b> {
    buffer: &'r mut GlyphBuffer<'b>,
    ligatures: &'r mut u16,
}

impl super::context::View for Run<'_, '_> {
    fn ahead(&self, k: usize) -> Option<&Glyph> {
        GlyphBuffer::ahead(self.buffer, k)
    }

    fn behind(&self, k: usize) -> Option<&Glyph> {
        GlyphBuffer::behind(self.buffer, k)
    }
}

impl Run<'_, '_> {
    /// lookup を頭から当てる。
    fn forward(&mut self, cx: &mut Cx<'_, '_, '_>, index: u16, lookup: &Lookup<'_>) -> Result<(), Stop> {
        // 当たらない字形は、当たる字形が来てからまとめて写す（1 つも当たらない lookup では何も写さない）。手間：`candidate` が、見る字形
        // 1 つに 1 歩から
        while let Some(k) = cx.candidate(self.buffer.glyphs(), lookup)? {
            self.buffer.keep(k)?;
            if !cx.apply(self, index, lookup)? {
                self.buffer.keep(1)?;
            }
        }
        Ok(())
    }

    /// lookup（型 8）を終わりから当てる。置き換えるのは 1 つずつで、数は変わらない。
    fn backward(&mut self, cx: &mut Cx<'_, '_, '_>, lookup: &Lookup<'_>) -> Result<(), Stop> {
        for at in (0..self.buffer.rest()).rev() {
            let view = Fixed { glyphs: self.buffer.glyphs(), at };
            let Some(&g) = view.glyphs.get(at) else { break };
            cx.take_steps(1)?;
            if cx.gdef.skips(cx.budget, lookup.props, &g)? || cx.own_value(&g)? == 0 {
                continue;
            }
            let mut with = None;
            for i in 0..lookup.len() {
                cx.take_subtable(i, lookup)?;
                let Some(d) = lookup.sub(i) else { continue };
                with = reverse(cx, &view, d, lookup, g.id)?;
                if with.is_some() {
                    break;
                }
            }
            if let (Some(id), Some(g)) = (with, self.buffer.ahead_mut(at)) {
                *g = renamed(cx, g, id)?;
            }
        }
        Ok(())
    }

    fn write(&mut self, cx: &mut Cx<'_, '_, '_>, id: GlyphId) -> Result<bool, Stop> {
        if let Some(g) = self.buffer.ahead_mut(0) {
            *g = renamed(cx, g, id)?;
        }
        self.buffer.keep(1)?;
        Ok(true)
    }

    /// 1 → 多。数が 0 なら消す。1 つなら 1 → 1 と同じ。
    fn multiple(&mut self, cx: &mut Cx<'_, '_, '_>, with: Records<'_>) -> Result<bool, Stop> {
        let Some(&g) = self.buffer.ahead(0) else { return Ok(false) };
        let id = |k: usize| GlyphId(with.get(k).and_then(|r| u16_at(r, 0)).unwrap_or(0));
        match with.len() {
            0 => {
                self.delete(cx, g.cluster)?;
                return Ok(true);
            }
            1 => return self.write(cx, id(0)),
            n => cx.take_steps(n as u64)?,
        }
        let guess = if g.flags & LIGATURE != 0 { BASE } else { 0 };
        let make = |k: usize| {
            // 合字の部分に付いた記号なら、その結びを残す
            let part = u8::try_from(k).unwrap_or(u8::MAX);
            let lig = if g.lig.no == 0 { Lig { no: 0, part, parts: 0 } } else { g.lig };
            let flags = reclassed(cx.budget, &cx.gdef, g.flags | MULTIPLIED, id(k), guess)?;
            Ok(Glyph { id: id(k), flags, lig, ..g })
        };
        if self.buffer.expand(with.len(), make)? { Ok(true) } else { Err(Stop::Spent) }
    }

    /// 今の字形を消す。その字のまとまりが、ほかの字形に残らなければ、前（なければ後ろ）のまとまりに入れる。
    fn delete(&mut self, cx: &mut Cx<'_, '_, '_>, cluster: u32) -> Result<(), Stop> {
        let (before, after) = (self.buffer.behind(0).map(|g| g.cluster), self.buffer.ahead(1).map(|g| g.cluster));
        if before != Some(cluster) && after != Some(cluster) {
            match before {
                Some(b) => {
                    let mut k = 0usize;
                    while let Some(g) = self.buffer.behind_mut(k).filter(|g| cluster < b && g.cluster == b) {
                        g.cluster = cluster;
                        cx.take_steps(1)?;
                        k = k.saturating_add(1);
                    }
                }
                None => {
                    let seen = self.buffer.merge(2)?;
                    cx.take_steps(seen)?;
                }
            }
        }
        self.buffer.replace(1, &[])?;
        Ok(())
    }

    /// 合字：合った場所（`cx.spots` の `base` から）の字形を `id` 1 つにまとめる。`end` は、最後に合った字形の次の番号。
    ///
    /// 間に飛ばした結合の記号は残し、合字のどの部分に付くかを書き直す：部分の番号は、その前にまとめた字形の部分の数（合字をさらに
    /// まとめたなら 1 より多い。1 → 多で増えた 2 つ目からの字形は、2 番目からにまとめるときは 0）に、もとの字形の中での部分を
    /// 足したもの。まとめた最後の字形に付いていた、後ろに続く記号も同じ。
    fn ligate(&mut self, cx: &mut Cx<'_, '_, '_>, base: usize, end: usize, id: GlyphId) -> Result<bool, Stop> {
        let start = self.buffer.written();
        // 作るのが合字か：基本の字形に記号だけが続く並びや、記号だけの並びは、合字とみなさない
        let mut parts = 0u32;
        let (mut only_marks, mut first_kind) = (true, 0u16);
        // 手間：下の `merge` の歩（場所の数は `end` より多くない）
        for k in base..cx.spots.len() {
            let at = cx.spots.get(k).map_or(0, |&s| s as usize).saturating_sub(start);
            let Some(g) = self.buffer.ahead(at) else { return Ok(false) };
            parts = parts.saturating_add(if k == base { parts_of(g) } else { later_parts(g) });
            if k == base {
                first_kind = g.flags;
            } else if g.flags & MARK == 0 {
                only_marks = false;
            }
        }
        let marks = only_marks && first_kind & MARK != 0;
        let ligature = !(only_marks && first_kind & (MARK | BASE) != 0);
        let seen = self.buffer.merge(end)?;
        // `end` 個は必ず見る
        cx.take_steps(seen)?;

        let no = if ligature {
            *self.ligatures = self.ligatures.checked_add(1).unwrap_or(1);
            *self.ligatures
        } else {
            0
        };
        let Some(&first) = self.buffer.ahead(0) else { return Ok(false) };
        let (gone, guess) = if ligature { (MULTIPLIED | COMBINING, LIGATURE) } else { (MULTIPLIED, 0) };
        let flags = reclassed(cx.budget, &cx.gdef, first.flags & !gone, id, guess)?;
        let lig = if ligature { Lig { no, part: 0, parts: clamp(parts) } } else { first.lig };
        // 最後にまとめた字形の合字の番号と部分の数、その前までの部分の数
        let (mut last, mut own, mut before) = (first.lig.no, parts_of(&first), 0u32);
        if let Some(g) = self.buffer.ahead_mut(0) {
            *g = Glyph { id, flags, lig, ..first };
        }
        self.buffer.keep(1)?;
        // 手間：上の `merge` の歩と、`keep`・`replace` が 1 つずつ
        for k in base.saturating_add(1)..cx.spots.len() {
            let to = cx.spots.get(k).map_or(0, |&s| s as usize);
            // 前にまとめて消した字形の数だけ、書いた位置は前にずれている
            let gone = k.saturating_sub(base).saturating_sub(1);
            // 手間：同じ
            while self.buffer.written().saturating_add(gone) < to {
                if ligature && let Some(g) = self.buffer.ahead_mut(0) {
                    g.lig = moved(g.lig, no, before, own);
                }
                self.buffer.keep(1)?;
            }
            before = before.saturating_add(own);
            let Some(g) = self.buffer.ahead(0) else { return Ok(true) };
            (last, own) = (g.lig.no, later_parts(g));
            self.buffer.replace(1, &[])?;
        }
        if !marks && last != 0 {
            let mut k = 0usize;
            while let Some(g) = self.buffer.ahead_mut(k).filter(|g| g.lig.no == last && g.lig.part != 0) {
                g.lig = moved(g.lig, no, before, own);
                cx.take_steps(1)?;
                k = k.saturating_add(1);
            }
        }
        Ok(true)
    }
}

/// 字形の部分の数（合字でなければ 1）。
fn parts_of(g: &Glyph) -> u32 {
    if g.flags & LIGATURE != 0 && g.lig.parts != 0 { u32::from(g.lig.parts) } else { 1 }
}

/// 合字の 2 番目からにまとめる字形の部分の数：1 → 多で増えた 2 つ目からの字形は、前の字形の続きとみて数えない（HarfBuzz を
/// 動かした結果と同じ）。
fn later_parts(g: &Glyph) -> u32 {
    if g.flags & MULTIPLIED != 0 && g.lig.part != 0 { 0 } else { parts_of(g) }
}

fn clamp(n: u32) -> u8 {
    u8::try_from(n).unwrap_or(u8::MAX)
}

/// 記号の結び `lig` を、合字 `no` の中の部分に書き直す。`own` は付いていた字形の部分の数、`before` はその前までの部分の数。もとの結びが
/// なければ、付いていた字形の最後の部分に付いていたとみなす。
fn moved(lig: Lig, no: u16, before: u32, own: u32) -> Lig {
    let part = if lig.part == 0 { own } else { u32::from(lig.part).min(own) };
    Lig { no, part: clamp(before.saturating_add(part)), parts: 0 }
}

/// 番号だけを `id` に替えた字形（分類の旗を付け直し、見えない字の旗を外す）。
fn renamed(cx: &Cx<'_, '_, '_>, g: &Glyph, id: GlyphId) -> Result<Glyph, Error> {
    Ok(Glyph { id, flags: reclassed(cx.budget, &cx.gdef, g.flags, id, 0)?, ..*g })
}

impl Target for Run<'_, '_> {
    fn total(&self) -> usize {
        self.buffer.written().saturating_add(self.buffer.rest())
    }

    fn at(&self) -> usize {
        self.buffer.written()
    }

    fn go(&mut self, to: usize) -> Result<(), Error> {
        let at = self.buffer.written();
        match to.checked_sub(at) {
            Some(0) => Ok(()),
            Some(n) => self.buffer.keep(n),
            None => self.buffer.back(at.saturating_sub(to)),
        }
    }

    fn leaf(&mut self, cx: &mut Cx<'_, '_, '_>, Leaf { kind, d, index, props }: Leaf<'_>) -> Result<bool, Stop> {
        let Some(&g) = self.buffer.ahead(0) else { return Ok(false) };
        let format = u16_at(d, 0);
        let index = usize::from(index);
        match (kind, format) {
            (1, Some(1)) => {
                let Some(delta) = u16_at(d, 4) else { return Ok(false) };
                self.write(cx, GlyphId(g.id.0.wrapping_add(delta)))
            }
            (1, Some(2)) => match array16(d, 4).get(index).and_then(|r| u16_at(r, 0)) {
                Some(id) => self.write(cx, GlyphId(id)),
                None => Ok(false),
            },
            (2, Some(1)) => match table_at(d, 4, index) {
                Some(sequence) => self.multiple(cx, array16(sequence, 0)),
                None => Ok(false),
            },
            (3, Some(1)) => {
                // 値は、今当てている計画の lookup の feature のもの（1 から数える）
                let value = usize::try_from(cx.own_value(&g)?).unwrap_or(usize::MAX);
                let with = table_at(d, 4, index).zip(value.checked_sub(1)).and_then(|(set, k)| array16(set, 0).get(k));
                match with.and_then(|r| u16_at(r, 0)) {
                    Some(id) => self.write(cx, GlyphId(id)),
                    None => Ok(false),
                }
            }
            (4, Some(1)) => {
                let Some(set) = table_at(d, 4, index) else { return Ok(false) };
                let all = array16(set, 0).len();
                // 2 つ目の部分になりうる字形（要るときに 1 度だけ見る）
                let mut second = None;
                for i in 0..all {
                    cx.take_batch(i, all)?;
                    let Some(rule) = table_at(set, 0, i) else { continue };
                    let (Some(id), Some(count)) = (u16_at(rule, 0), u16_at(rule, 2)) else { continue };
                    let Some(rest) = usize::from(count).checked_sub(1) else { continue };
                    if rest == 0 {
                        return self.write(cx, GlyphId(id));
                    }
                    let values = Records::new(rule, 4, rest, 2);
                    if values.len() != rest {
                        continue;
                    }
                    let next = match second {
                        Some(next) => next,
                        None => cx.follower(self, props)?,
                    };
                    second = Some(next);
                    if next != Second::Any && u16_at(rule, 4).map(|v| Second::Only(GlyphId(v))) != Some(next) {
                        continue;
                    }
                    cx.take_steps(1)?;
                    let (base, at) = (cx.spots.len(), self.buffer.written());
                    if let Some(end) = cx.match_input(self, at, props, Seq::glyphs(values))? {
                        let done = self.ligate(cx, base, end, GlyphId(id));
                        cx.spots.truncate(base);
                        return done;
                    }
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }
}

/// 型 8 の中身 `d` を今の字形に当てる：前後の文脈が合えば、置き換える字形。
fn reverse(
    cx: &mut Cx<'_, '_, '_>,
    v: &Fixed<'_>,
    d: &[u8],
    lookup: &Lookup<'_>,
    id: GlyphId,
) -> Result<Option<GlyphId>, Stop> {
    if u16_at(d, 0) != Some(1) {
        return Ok(None);
    }
    let Some(index) = covered(cx.budget, sub(d, 2), id)? else { return Ok(None) };
    let whole = |at: usize| {
        let list = array16(d, at);
        (Some(list.len()) == u16_at(d, at).map(usize::from))
            .then(|| (list, list.len().saturating_mul(2).saturating_add(at).saturating_add(2)))
    };
    let Some((back, at)) = whole(4) else { return Ok(None) };
    let Some((ahead, at)) = whole(at) else { return Ok(None) };
    let Some(with) = array16(d, at).get(usize::from(index)).and_then(|r| u16_at(r, 0)) else { return Ok(None) };
    let props = lookup.props;
    if cx.around(v, Way::Behind, 0, props, Seq::coverages(back, d))?.is_none()
        || cx.around(v, Way::Ahead, 1, props, Seq::coverages(ahead, d))?.is_none()
    {
        return Ok(None);
    }
    Ok(Some(GlyphId(with)))
}

#[cfg(test)]
mod tests;
