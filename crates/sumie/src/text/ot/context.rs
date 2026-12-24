//! 字形の並びの照合と、文脈の lookup（GSUB の 5・6、GPOS の 7・8）の当て方。GSUB と GPOS が共有する。
//!
//! **照合**：lookup の旗で飛ばす字形（[`Gdef::skips`]）は、ないものとして並びを比べる。見えない字（ZWJ・異体字の印など）は、求める
//! 字形に合えば使い、合わなければ飛ばす。ZWNJ は、GSUB の置き換える並びの中では飛ばさない（つながない印なので、合字を止める）。
//!
//! **文脈の lookup**：合った並びの決まった場所に、ほかの lookup を順に当てる。その lookup がまた文脈の lookup でもよい。再帰せずに、
//! 途中の仕事（[`Frame`]）を明示の積み上げに置く。深さ（[`MAX_DEPTH`]）と、照合する並びの長さ（[`MAX_CONTEXT`]）に版に入る頭打ちを
//! 持つ。置き換えで字形の数が変われば、残りの場所をその分だけずらす：増えた字形は当てた場所のすぐ後ろの場所になり、減った分は後ろの
//! 場所から消える。
//!
//! 歩数：2 つ目の値の合った規則 1 つを見る・字形 1 つを比べる（飛ばすものも）・場所を 1 つ動かすごとに 1 歩。lookup の中身 1 つを開いて字形 1 つがカバレッジに
//! あるかを見るのと、合字の候補か文脈の規則 1 つの、2 つ目の値が次の字形に合うかを見るのは、軽い仕事（[`LIGHT_PER_STEP`] 個で 1 歩）：16 個ずつ
//! 先に数えるので、途中で当たっても、その 16 個の分を引く（1 字に数千の候補のある書体〔DecoType Nastaleeq Urdu〕があり、候補ごとに 2 歩を引くと、
//! ふつうの文で持ち分を使い切る）。次に来うる字形の番号は 4 つまで（[`Seconds`]）で、越えれば、どの候補も 1 つずつ比べる。ほかに、どれも 1 つごとに
//! 1 歩：
//! - 文脈の規則の記録を当てる・その記録で増えた場所（64 まで）・字の範囲で値の変わる feature を見る
//! - GSUB：型 8 で字形を見る・1 → 多で字形を書く（2 つ以上のとき）・合字にまとめた並びかまとまりをそろえた字形（多い方）・消した字の
//!   まとまりを入れた字形・記号の付いた合字を探してさかのぼる・合字の後ろの記号を付け替える
//! - GPOS：記号の付く相手を探して見る・つなぎの結びをたどるか逆にする・可変の差分の列を足す
//!
//! 大きな表の 2 分の探索は、歩数に数えず、手間だけを払う（[`super::table`]）。

use super::gdef::Gdef;
use super::plan::{FeatureRange, Plan, Planned, Side};
use super::table::{LayoutTable, Lookup, LookupProps, array16, cover_index, glyph_class, sub, table_at};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, offset16_at, tail, u16_at};
use crate::mem::{MVec, Plain};
use crate::text::buffer::{Glyph, HIDDEN, IGNORABLE, Lig, ZWJ, ZWNJ};
use crate::text::steps::{LIGHT_PER_STEP, Steps};

/// 文脈の lookup の入れ子の深さの頭打ち（版に入る定数。超えた lookup は当てない）。
pub(crate) const MAX_DEPTH: usize = 64;
/// 置き換える並び（文脈の lookup の当てる並び・合字の部分）の字形の数の頭打ち（版に入る定数。超えた規則は合わない）。
pub(crate) const MAX_CONTEXT: usize = 64;

/// 当てはめを止める理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stop {
    /// 歩数か字形の数の頭打ちに当たった（今の字形のまま、次の段へ進む）
    Spent,
    Error(Error),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Stop {
        Stop::Error(e)
    }
}

/// 頭打ちに当たって止めたものを、続けてよい終わりにする。
pub(super) fn settled(r: Result<(), Stop>) -> Result<(), Error> {
    match r {
        Ok(()) | Err(Stop::Spent) => Ok(()),
        Err(Stop::Error(e)) => Err(e),
    }
}

/// 並びを読む口。
pub(super) trait View {
    /// 今の位置から `k` 個先（0 は今の字形）
    fn ahead(&self, k: usize) -> Option<&Glyph>;
    /// 今の位置の前の、後ろから `k` 個目（0 はすぐ前）
    fn behind(&self, k: usize) -> Option<&Glyph>;
}

/// 動かない並びと、今の位置（数を変えない当てはめ）。
#[derive(Clone, Copy)]
pub(super) struct Fixed<'g> {
    pub(super) glyphs: &'g [Glyph],
    pub(super) at: usize,
}

impl View for Fixed<'_> {
    fn ahead(&self, k: usize) -> Option<&Glyph> {
        self.glyphs.get(self.at.checked_add(k)?)
    }

    fn behind(&self, k: usize) -> Option<&Glyph> {
        self.glyphs.get(self.at.checked_sub(k)?.checked_sub(1)?)
    }
}

/// lookup を当てる相手（GSUB は字形の並び、GPOS は位置）。
pub(super) trait Target: View {
    /// 字形の数
    fn total(&self) -> usize;
    /// 今の位置
    fn at(&self) -> usize;
    /// 位置 `to` へ動く
    fn go(&mut self, to: usize) -> Result<(), Error>;
    /// 文脈でない中身 `d`（型 `kind`）を今の字形に当てる。`index` は今の字形のカバレッジの番号。当てたら真で、今の位置は当てた
    /// 字形の後ろに進んでいる。
    fn leaf(&mut self, cx: &mut Cx<'_, '_, '_>, leaf: Leaf<'_>) -> Result<bool, Stop>;
}

/// 当てる中身 1 つ。
#[derive(Debug, Clone, Copy)]
pub(super) struct Leaf<'a> {
    pub(super) kind: u16,
    pub(super) d: &'a [u8],
    pub(super) index: u16,
    pub(super) props: LookupProps,
}

/// 当てはめの間に共有するもの。
pub(super) struct Cx<'c, 'b, 'a> {
    pub(super) budget: &'b Budget<'b>,
    pub(super) steps: &'c mut Steps,
    pub(super) gdef: Gdef<'a>,
    pub(super) table: LayoutTable<'a>,
    pub(super) side: Side,
    pub(super) plan: &'c Plan<'b>,
    pub(super) ranges: &'c [FeatureRange],
    /// 計画のうち、今当てているもの
    pub(super) now: Planned,
    /// 合った場所（並びの頭から）。文脈の lookup の途中の仕事が、入れ子の順に積む
    pub(super) spots: MVec<'b, u32>,
    frames: MVec<'b, Frame>,
}

/// 文脈の lookup の、途中の仕事。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Frame {
    /// 規則のある lookup と、その中身の番号・当てる lookup の記録の、中身の中での位置
    lookup: u16,
    sub: u16,
    records_at: u32,
    /// 記録の数と、次に当てる記録
    records: u16,
    next: u16,
    /// 合った場所の、[`Cx::spots`] での始まり（終わりは積み上げの端）
    spots: u32,
    /// 合った並びの終わりの次の位置
    end: u32,
    /// 今当てている記録の場所の番号と、当てる前の字形の数
    spot: u32,
    before: u32,
}

impl Plain for Frame {}

/// 位置・数を 4 バイトにする（字形の数は u32 に収まる：頭打ちまでの数しか持たない）。
fn short(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// 比べる値の並びの読み方。
#[derive(Clone, Copy)]
enum Want<'a> {
    /// 字形の番号
    Glyph,
    /// 分類の定義での分類
    Class(&'a [u8]),
    /// カバレッジの位置（中身の頭から）
    Coverage(&'a [u8]),
}

/// 比べる値の並び。
#[derive(Clone, Copy)]
pub(super) struct Seq<'a> {
    values: Records<'a>,
    /// 比べない頭の数
    skip: usize,
    want: Want<'a>,
}

impl<'a> Seq<'a> {
    /// 字形の番号の並び。
    pub(super) fn glyphs(values: Records<'a>) -> Seq<'a> {
        Seq { values, skip: 0, want: Want::Glyph }
    }

    /// カバレッジ（位置は中身 `d` の頭から）の並び。
    pub(super) fn coverages(values: Records<'a>, d: &'a [u8]) -> Seq<'a> {
        Seq { values, skip: 0, want: Want::Coverage(d) }
    }

    fn len(&self) -> usize {
        self.values.len().saturating_sub(self.skip)
    }

    fn fits(&self, budget: &Budget<'_>, i: usize, id: GlyphId) -> Result<bool, Error> {
        let Some(v) = self.values.get(i.saturating_add(self.skip)).and_then(|r| u16_at(r, 0)) else { return Ok(false) };
        Ok(match self.want {
            Want::Glyph => v == id.0,
            Want::Class(d) => glyph_class(budget, d, id)? == v,
            Want::Coverage(d) => v != 0 && covered(budget, tail(d, usize::from(v)), id)?.is_some(),
        })
    }
}

/// 並びを比べる役目。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// 当てる並び：feature の値が 0 の字形には合わない
    Input,
    /// 前後の文脈
    Around,
}

/// 当てる並びの 2 つ目になりうる字形の番号（[`Cx::followers`]）：合わなければ飛ばす見えない字のものと、その次の字形のもの。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Seconds {
    /// 別々の番号（分類で比べる規則では、分類の番号）
    ids: [Option<u16>; 4],
    /// 置き切れないほど種類がある（どの候補も比べる）
    all: bool,
}

impl Seconds {
    /// 2 つ目の値が `value` の候補は、当たりうるか。
    pub(super) fn allows(&self, value: u16) -> bool {
        // 手間：4 つまで
        self.all || self.ids.contains(&Some(value))
    }

    fn add_second(&mut self, value: u16) {
        // 手間：4 つまで
        for slot in &mut self.ids {
            if *slot.get_or_insert(value) == value {
                return;
            }
        }
        self.all = true;
    }
}

/// 探す向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    Ahead,
    Behind,
}

impl<'c, 'b, 'a> Cx<'c, 'b, 'a> {
    pub(super) fn new(
        budget: &'b Budget<'b>,
        steps: &'c mut Steps,
        (gdef, table): (Gdef<'a>, LayoutTable<'a>),
        (whole, side): (&'c Plan<'b>, Side),
        ranges: &'c [FeatureRange],
        now: Planned,
    ) -> Cx<'c, 'b, 'a> {
        let (spots, stack) = (MVec::new(budget), MVec::new(budget));
        Cx { budget, steps, gdef, table, side, plan: whole, ranges, now, spots, frames: stack }
    }

    /// `n` 歩を引く。
    pub(super) fn take_steps(&mut self, n: u64) -> Result<(), Stop> {
        if self.steps.take(self.budget, n)? { Ok(()) } else { Err(Stop::Spent) }
    }

    /// 並びを順に見るループの、`i` 番目の頭：`len` 個のうち、`i` 番目から先の 1 歩分の、軽い仕事の歩を引く。
    pub(super) fn take_batch(&mut self, i: usize, len: usize) -> Result<(), Stop> {
        let batch = LIGHT_PER_STEP as usize;
        if i.checked_rem(batch) == Some(0) { self.take_light(batch.min(len.saturating_sub(i))) } else { Ok(()) }
    }

    /// lookup の中身 `n` 個のカバレッジを見る歩を引く。
    fn take_light(&mut self, n: usize) -> Result<(), Stop> {
        if self.steps.take_light(self.budget, n as u64)? { Ok(()) } else { Err(Stop::Spent) }
    }

    /// lookup の中身を順に見るループの頭：`i` 番目から先の、1 歩分の中身の歩を引く。
    pub(super) fn take_subtable(&mut self, i: usize, lookup: &Lookup<'_>) -> Result<(), Stop> {
        self.take_batch(i, lookup.len())
    }

    /// 今の lookup の、字形 `g` での値（0 なら当てない）。いくつもの feature が指していれば、名前の順で初めの 0 でないもの。
    pub(super) fn own_value(&mut self, g: &Glyph) -> Result<u32, Stop> {
        let plan = self.plan;
        let Some(links) = plan.ranged_links(&self.now) else { return Ok(self.now.value) };
        for &k in links {
            self.take_steps(1)?;
            let value = plan.linked_value(self.budget, k, self.ranges, g.source)?;
            if value != 0 {
                return Ok(value);
            }
        }
        Ok(0)
    }

    /// 合わなければ飛ばしてよい、見えない字か。ZWJ は、feature が飛ばすと決めるか文脈なら飛ばす。ZWNJ とほかの字に効く字は、GPOS なら
    /// 飛ばし、GSUB では ZWNJ を文脈でだけ飛ばす。
    fn may_pass(&self, role: Role, g: &Glyph) -> bool {
        let (around, gpos) = (role == Role::Around, self.side == Side::Gpos);
        g.flags & IGNORABLE != 0
            && (g.flags & ZWJ == 0 || around || !self.now.keep_zwj)
            && (g.flags & ZWNJ == 0 || gpos || around && !self.now.keep_zwnj)
            && (g.flags & HIDDEN == 0 || gpos)
    }

    /// 今の lookup が同じまとまりの中だけを見るのに、`g` が今の字形のまとまりの外か。
    fn leaves<V: View>(&self, v: &V, g: &Glyph) -> bool {
        self.now.within && v.ahead(0).is_some_and(|own| own.cluster != g.cluster)
    }

    /// `from` 個目から `way` の向きに、飛ばすものを除いて次の字形を探す。`fits` に合えばその番号、合わない字形に当たるか並びが尽きれば
    /// `None`。
    pub(super) fn next_fit<V: View>(
        &mut self,
        v: &V,
        way: Way,
        from: usize,
        (props, role): (LookupProps, Role),
        fits: impl Fn(&Glyph) -> Result<bool, Error>,
    ) -> Result<Option<usize>, Stop> {
        let mut k = from;
        loop {
            let g = match way {
                Way::Ahead => v.ahead(k),
                Way::Behind => v.behind(k),
            };
            let Some(g) = g else { return Ok(None) };
            self.take_steps(1)?;
            if self.leaves(v, g) {
                return Ok(None);
            }
            if !self.gdef.skips(self.budget, props, g)? {
                if fits(g)? && (role == Role::Around || self.own_value(g)? != 0) {
                    return Ok(Some(k));
                }
                if !self.may_pass(role, g) {
                    return Ok(None);
                }
            }
            k = k.saturating_add(1);
        }
    }

    /// 今の字形の次に来うる字形：`props` で飛ばさない初めの字形までの、合わなければ飛ばす見えない字と、その字形（合字の候補と文脈の規則は、
    /// 2 つ目の値がこの中になければ当たらない）。語のあとの U+200F などで候補の全部を比べると、候補の多い書体では短い文でも歩を使い切る。
    pub(super) fn followers<V: View>(&mut self, v: &V, props: LookupProps) -> Result<Seconds, Stop> {
        let (mut k, mut out) = (1usize, Seconds::default());
        while let Some(g) = v.ahead(k) {
            self.take_steps(1)?;
            if self.leaves(v, g) {
                break;
            }
            if !self.gdef.skips(self.budget, props, g)? {
                out.add_second(g.id.0);
                if out.all || !self.may_pass(Role::Input, g) {
                    break;
                }
            }
            k = k.saturating_add(1);
        }
        Ok(out)
    }

    /// 今の字形の次（`way` が後ろ向きなら前）の、`props` でも見えない字としても飛ばさない字形の番号。
    pub(super) fn neighbor<V: View>(&mut self, v: &V, way: Way, props: LookupProps) -> Result<Option<usize>, Stop> {
        let from = usize::from(way == Way::Ahead);
        let keep_zwj = self.now.keep_zwj;
        self.next_fit(v, way, from, (props, Role::Input), |g| {
            Ok(g.flags & IGNORABLE == 0 || keep_zwj && g.flags & ZWJ != 0)
        })
    }

    /// 文脈の並び `seq` を、`from` 個目から `way` の向きに比べる。合えば、最後に合った字形の次の番号。
    pub(super) fn around<V: View>(
        &mut self,
        v: &V,
        way: Way,
        from: usize,
        props: LookupProps,
        seq: Seq<'_>,
    ) -> Result<Option<usize>, Stop> {
        let (mut k, budget) = (from, self.budget);
        // 手間：`next_fit` が、見る字形 1 つに 1 歩ずつ（並びが尽きていれば、そこで終わる）
        for i in 0..seq.len() {
            let Some(at) = self.next_fit(v, way, k, (props, Role::Around), |g| seq.fits(budget, i, g.id))? else {
                return Ok(None);
            };
            k = at.saturating_add(1);
        }
        Ok(Some(k))
    }

    /// 今の字形に続く並び `seq` を比べる（今の字形はもう合っている）。合えば、合った場所（今の字形から）を [`Cx::spots`] に積み、最後に
    /// 合った字形の次の番号を返す。合わなければ、積んだものは残さない。
    pub(super) fn match_input<V: View>(
        &mut self,
        v: &V,
        at: usize,
        props: LookupProps,
        seq: Seq<'_>,
    ) -> Result<Option<usize>, Stop> {
        let (base, budget) = (self.spots.len(), self.budget);
        let count = seq.len();
        let Some(first) = v.ahead(0).map(|g| g.lig) else { return Ok(None) };
        if count >= MAX_CONTEXT {
            return Ok(None);
        }
        self.spots.push(short(at))?;
        // 今の字形が合字の部分に付いた記号で、その合字をこの lookup が飛ばすか（要るときに 1 度だけ見る）
        let mut passes = None;
        let mut k = 1usize;
        // 手間：`next_fit` が、見る字形 1 つに 1 歩ずつ（並びが尽きていれば、そこで終わる）
        for i in 0..count {
            let found = self.next_fit(v, Way::Ahead, k, (props, Role::Input), |g| seq.fits(budget, i, g.id))?;
            let Some((next, lig)) = found.and_then(|n| Some((n, v.ahead(n)?.lig))) else {
                self.spots.truncate(base);
                return Ok(None);
            };
            if !same_part(first, lig) {
                let known = match passes {
                    Some(p) => p,
                    None => first.no != 0 && first.part != 0 && self.passes_ligature(v, first.no, props)?,
                };
                passes = Some(known);
                if !known {
                    self.spots.truncate(base);
                    return Ok(None);
                }
            }
            self.spots.push(short(at.saturating_add(next)))?;
            k = next.saturating_add(1);
        }
        Ok(Some(k))
    }

    /// すぐ前に続く合字 `no` の仲間をさかのぼり、合字そのものがあって、この lookup がそれを飛ばすか。置き換えだけの決めで、位置では
    /// いつも偽（harfrust と本家の HarfBuzz の動きに合わせる）。
    fn passes_ligature<V: View>(&mut self, v: &V, no: u16, props: LookupProps) -> Result<bool, Stop> {
        if self.side == Side::Gpos {
            return Ok(false);
        }
        let mut k = 0usize;
        while let Some(g) = v.behind(k).filter(|g| g.lig.no == no) {
            self.take_steps(1)?;
            if g.lig.part == 0 {
                return Ok(self.gdef.skips(self.budget, props, g)?);
            }
            k = k.saturating_add(1);
        }
        Ok(false)
    }

    /// `glyphs` のうち、`lookup` が当たりうる（飛ばさず、値が 0 でなく、どれかの中身の 1 つ目のカバレッジにある）初めの字形の番号。
    /// 字形 1 つに、見た中身の数（16 個ずつの切り上げ）だけ軽い仕事を数える。
    pub(super) fn candidate(&mut self, glyphs: &[Glyph], lookup: &Lookup<'_>) -> Result<Option<usize>, Stop> {
        let (_, chained) = self.contexts();
        let (context, budget) = (self.is_context(lookup.kind), self.budget);
        for (k, g) in glyphs.iter().enumerate() {
            if lookup.len() == 0 || self.gdef.skips(budget, lookup.props, g)? {
                self.take_light(1)?;
                continue;
            }
            let first = |i| {
                let d = lookup.sub(i)?;
                if context { first_coverage(d, lookup.kind == chained) } else { sub(d, 2) }
            };
            let mut found = false;
            for i in 0..lookup.len() {
                self.take_subtable(i, lookup)?;
                if covered(budget, first(i), g.id)?.is_some() {
                    found = true;
                    break;
                }
            }
            if found && self.own_value(g)? != 0 {
                return Ok(Some(k));
            }
        }
        Ok(None)
    }

    /// 文脈の lookup の型（前後の文脈のないもの・あるもの）。
    fn contexts(&self) -> (u16, u16) {
        match self.side {
            Side::Gsub => (5, 6),
            Side::Gpos => (7, 8),
        }
    }

    fn is_context(&self, kind: u16) -> bool {
        let (plain, chained) = self.contexts();
        kind == plain || kind == chained
    }

    /// lookup `index` を今の字形に当てる（文脈の lookup なら、合った場所の lookup も全部）。当てたら真。
    pub(super) fn apply<T: Target>(&mut self, t: &mut T, index: u16, lookup: &Lookup<'_>) -> Result<bool, Stop> {
        self.spots.clear();
        self.frames.clear();
        let done = self.attempt(t, index, lookup)?;
        while let Some(&f) = self.frames.last() {
            if f.next >= f.records {
                self.walk_to(t, f.end as usize)?;
                self.spots.truncate(f.spots as usize);
                self.frames.pop();
                self.settle(t.total())?;
                continue;
            }
            self.take_steps(1)?;
            if let Some(top) = self.frames.last_mut() {
                top.next = f.next.saturating_add(1);
                top.before = short(t.total());
            }
            let Some((spot, index)) = self.next_record(&f) else { continue };
            let place = (f.spots as usize).checked_add(usize::from(spot)).and_then(|k| self.spots.get(k));
            let Some(&to) = place.filter(|&&to| (to as usize) < t.total()) else { continue };
            if let Some(top) = self.frames.last_mut() {
                top.spot = u32::from(spot);
            }
            let Some(lookup) = self.table.lookup(index, self.side.extension()) else { continue };
            self.walk_to(t, to as usize)?;
            let depth = self.frames.len();
            if self.attempt(t, index, &lookup)? && self.frames.len() == depth {
                self.settle(t.total())?;
            }
        }
        Ok(done)
    }

    /// 位置 `to` へ動く（動いた数だけ歩を引く）。
    fn walk_to<T: Target>(&mut self, t: &mut T, to: usize) -> Result<(), Stop> {
        self.take_steps(t.at().abs_diff(to) as u64)?;
        Ok(t.go(to)?)
    }

    /// 途中の仕事 `f` の次の記録（場所の番号と lookup の番号）。
    fn next_record(&self, f: &Frame) -> Option<(u16, u16)> {
        let d = self.table.lookup(f.lookup, self.side.extension())?.sub(usize::from(f.sub))?;
        let r = Records::new(d, f.records_at as usize, usize::from(f.records), 4).get(usize::from(f.next))?;
        Some((u16_at(r, 0)?, u16_at(r, 2)?))
    }

    /// 今の字形に lookup の中身を順に当て、初めに合ったものを使う。文脈の中身が合えば、途中の仕事を積んで真。
    fn attempt<T: Target>(&mut self, t: &mut T, index: u16, lookup: &Lookup<'_>) -> Result<bool, Stop> {
        let Some(id) = t.ahead(0).map(|g| g.id) else { return Ok(false) };
        let (_, chained) = self.contexts();
        let context = self.is_context(lookup.kind);
        let props = lookup.props;
        for i in 0..lookup.len() {
            self.take_subtable(i, lookup)?;
            let Some(d) = lookup.sub(i) else { continue };
            if context {
                let spots = self.spots.len();
                let Some(rule) = self.find_rule(t, d, lookup.kind == chained, props)? else { continue };
                if self.frames.len() >= MAX_DEPTH {
                    self.spots.truncate(spots);
                    return Ok(false);
                }
                self.frames.push(Frame {
                    lookup: index,
                    sub: u16::try_from(i).unwrap_or(u16::MAX),
                    records_at: short(rule.records_at),
                    records: rule.records,
                    next: 0,
                    spots: short(spots),
                    end: short(t.at().saturating_add(rule.end)),
                    spot: 0,
                    before: 0,
                })?;
                return Ok(true);
            }
            let Some(index) = covered(self.budget, sub(d, 2), id)? else { continue };
            if t.leaf(self, Leaf { kind: lookup.kind, d, index, props })? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 途中の仕事（積み上げの端のもの）の今の記録を当てたあとの字形の数 `total` から、残りの場所と並びの終わりをずらす。
    fn settle(&mut self, total: usize) -> Result<(), Stop> {
        if let Some(f) = self.frames.last() {
            // 増えた場所の 1 つごとに 1 歩（入れ子の外の仕事にも、増えた分が重なる）
            self.take_steps(u64::from(short(total).saturating_sub(f.before)).min(MAX_CONTEXT as u64))?;
        }
        let Cx { frames, spots, .. } = self;
        let Some(f) = frames.last_mut() else { return Ok(()) };
        let from = (f.spots as usize).saturating_add(f.spot as usize).saturating_add(1);
        let Some(&at) = from.checked_sub(1).and_then(|k| spots.get(k)) else { return Ok(()) };
        let (before, now) = (f.before, short(total));
        if before == now {
            return Ok(());
        }
        // 後ろの場所をずらす分（多くて [`MAX_CONTEXT`] 個）
        self.budget.spend(cost::OP_STEP.saturating_add(spots.len().saturating_sub(from) as u64))?;
        if let Some(lost) = before.checked_sub(now) {
            // 並びの終わりは、当てた場所より前には来ない
            let lost = lost.min(f.end.saturating_sub(at));
            f.end = f.end.saturating_sub(lost);
            let gone = (lost as usize).min(spots.len().saturating_sub(from));
            // 手間：上で払った
            for k in from..spots.len().saturating_sub(gone) {
                let later = spots.get(k.saturating_add(gone)).map_or(0, |s| s.saturating_sub(lost));
                if let Some(s) = spots.get_mut(k) {
                    *s = later;
                }
            }
            spots.truncate(spots.len().saturating_sub(gone));
            return Ok(());
        }
        let grown = now.saturating_sub(before);
        f.end = f.end.saturating_add(grown);
        let room = MAX_CONTEXT.saturating_sub(spots.len().saturating_sub(f.spots as usize));
        if grown as usize > room {
            // 場所が頭打ちを超える：残りの記録は当てない
            f.next = f.records;
            return Ok(());
        }
        // 手間：上で払った
        for k in from..spots.len() {
            if let Some(s) = spots.get_mut(k) {
                *s = s.saturating_add(grown);
            }
        }
        // 手間：`insert` が 1 つずつ
        for k in (1..=grown).rev() {
            spots.insert(from, at.saturating_add(k))?;
        }
        Ok(())
    }

    /// 文脈の中身 `d` の規則のうち、今の字形から合う初めのもの。合えば、合った場所を [`Cx::spots`] に積む。
    fn find_rule<T: Target>(
        &mut self,
        t: &T,
        d: &[u8],
        chained: bool,
        props: LookupProps,
    ) -> Result<Option<RuleHit>, Stop> {
        let Some(id) = t.ahead(0).map(|g| g.id) else { return Ok(None) };
        let format = u16_at(d, 0);
        if format == Some(3) {
            let Some(parts) = Parts::read(d, 2, chained, true) else { return Ok(None) };
            if covered(self.budget, first_coverage(d, chained), id)?.is_none() {
                return Ok(None);
            }
            return self.fits(t, &parts, [Want::Coverage(d); 3], props);
        }
        let class = |at: usize| sub(d, at).unwrap_or(&[]);
        let Some(index) = covered(self.budget, sub(d, 2), id)? else { return Ok(None) };
        let (wants, sets_at, index) = match (format, chained) {
            (Some(1), _) => ([Want::Glyph; 3], 4, index),
            (Some(2), false) => ([Want::Class(class(4)); 3], 6, glyph_class(self.budget, class(4), id)?),
            (Some(2), true) => {
                let wants = [Want::Class(class(4)), Want::Class(class(6)), Want::Class(class(8))];
                (wants, 10, glyph_class(self.budget, class(6), id)?)
            }
            _ => return Ok(None),
        };
        let Some(set) = table_at(d, sets_at, usize::from(index)) else { return Ok(None) };
        let all = array16(set, 0).len();
        // 次に来うる字形の、規則と比べる値（要るときに 1 度だけ見る）
        let mut second = None;
        for i in 0..all {
            self.take_batch(i, all)?;
            let Some(rule) = table_at(set, 0, i) else { continue };
            // 規則は中身の終わりまで続く切り出しなので、長さの差が中身の頭からの位置
            let at = d.len().saturating_sub(rule.len());
            if let Some(want) = Parts::second_value(d, at, chained) {
                let next = match second {
                    Some(next) => next,
                    None => {
                        let ids = self.followers(t, props)?;
                        match wants {
                            [_, Want::Class(c), _] => {
                                let mut classes = Seconds { all: ids.all, ..Seconds::default() };
                                // 手間：4 つまで
                                for id in ids.ids {
                                    let Some(id) = id else { break };
                                    classes.add_second(glyph_class(self.budget, c, GlyphId(id))?);
                                }
                                classes
                            }
                            _ => ids,
                        }
                    }
                };
                second = Some(next);
                if !next.allows(want) {
                    continue;
                }
            }
            self.take_steps(1)?;
            let Some(parts) = Parts::read(d, at, chained, false) else { continue };
            if let Some(rule) = self.fits(t, &parts, wants, props)? {
                return Ok(Some(rule));
            }
        }
        Ok(None)
    }

    /// 規則 `parts` が今の字形から合うか（比べるのは、当てる並び・前・後ろの順）。
    fn fits<T: Target>(
        &mut self,
        t: &T,
        parts: &Parts<'_>,
        [back, input, ahead]: [Want<'_>; 3],
        props: LookupProps,
    ) -> Result<Option<RuleHit>, Stop> {
        let base = self.spots.len();
        // 今の字形はもう合っているので、2 つ目から
        let seq = Seq { values: parts.input, skip: parts.input_skip, want: input };
        let Some(end) = self.match_input(t, t.at(), props, seq)? else { return Ok(None) };
        let (back, ahead) =
            (Seq { values: parts.back, skip: 0, want: back }, Seq { values: parts.ahead, skip: 0, want: ahead });
        if self.around(t, Way::Behind, 0, props, back)?.is_none()
            || self.around(t, Way::Ahead, end, props, ahead)?.is_none()
        {
            self.spots.truncate(base);
            return Ok(None);
        }
        Ok(Some(RuleHit { records_at: parts.records_at, records: parts.records, end }))
    }
}

/// カバレッジ `c`（なければ、どの字形も入らない）の中の、字形の番号。
pub(super) fn covered(budget: &Budget<'_>, c: Option<&[u8]>, id: GlyphId) -> Result<Option<u16>, Error> {
    c.map_or(Ok(None), |c| cover_index(budget, c, id))
}

/// 文脈の中身の、今の字形のカバレッジ。
fn first_coverage(d: &[u8], chained: bool) -> Option<&[u8]> {
    if u16_at(d, 0)? != 3 {
        return sub(d, 2);
    }
    let parts = Parts::read(d, 2, chained, true)?;
    tail(d, offset16_at(parts.input.get(0)?, 0)?)
}

/// 合った規則：当てる lookup の記録の位置（中身の頭から）と数・合った並びの、最後の字形の次の番号（今の字形から）。
struct RuleHit {
    records_at: usize,
    records: u16,
    end: usize,
}

/// 規則 1 つの、値の並びと記録の位置。
struct Parts<'a> {
    /// 前の文脈（今の字形に近い順）・当てる並び・後ろの文脈
    back: Records<'a>,
    input: Records<'a>,
    /// `input` のうち、もう合っている頭の数（形 3 は今の字形の分も書くので 1）
    input_skip: usize,
    ahead: Records<'a>,
    records_at: usize,
    records: u16,
}

impl<'a> Parts<'a> {
    /// 中身 `d` の `at` から読む規則の、当てる並びの 2 つ目の値（1 つ目は今の字形なので書いていない）。並びが 1 つか、途中で切れていれば `None`。
    fn second_value(d: &[u8], at: usize, chained: bool) -> Option<u16> {
        // 前の文脈（数と、2 バイトずつの値）か、記録の数を飛ばす
        let (count, values) = if chained {
            let input = usize::from(u16_at(d, at)?).saturating_mul(2).saturating_add(at).saturating_add(2);
            (input, input.saturating_add(2))
        } else {
            (at, at.saturating_add(4))
        };
        if u16_at(d, count)? > 1 { u16_at(d, values) } else { None }
    }

    /// 中身 `d` の `at` から読む。`whole` なら、当てる並びに今の字形の分も書いてある（形 3）。並びが途中で切れていれば `None`。
    fn read(d: &'a [u8], at: usize, chained: bool, whole: bool) -> Option<Parts<'a>> {
        let list = |at: usize, count: usize| {
            let r = Records::new(d, at, count, 2);
            (r.len() == count).then(|| (r, at.saturating_add(count.saturating_mul(2))))
        };
        let number = |at: usize| u16_at(d, at).map(usize::from);
        let after = |at: usize| at.saturating_add(2);
        // 当てる並びの数には、いつも今の字形が入る
        let written = |count: usize| if whole { Some(count) } else { count.checked_sub(1) };
        let input_skip = usize::from(whole);
        if !chained {
            let records = u16_at(d, after(at))?;
            let (input, records_at) = list(at.saturating_add(4), written(number(at)?)?)?;
            let none = Records::new(&[], 0, 0, 2);
            return Some(Parts { back: none, input, input_skip, ahead: none, records_at, records });
        }
        let (back, at) = list(after(at), number(at)?)?;
        let (input, at) = list(after(at), written(number(at)?)?)?;
        let (ahead, at) = list(after(at), number(at)?)?;
        Some(Parts { back, input, input_skip, ahead, records_at: after(at), records: u16_at(d, at)? })
    }
}

/// 合字の同じ部分に付くもの（またはどちらも付かないもの）どうしか。前の lookup で作った合字の、違う部分に付いた記号はまとめない：
/// 今の字形が合字の部分に付くなら、続く字形も同じ合字の同じ部分に付くものだけ。付かないなら、続く字形も付かないか、今の字形
/// そのものに付くものだけ。
fn same_part(first: Lig, g: Lig) -> bool {
    if first.no != 0 && first.part != 0 {
        (first.no, first.part) == (g.no, g.part)
    } else {
        g.no == 0 || g.part == 0 || g.no == first.no
    }
}

#[cfg(test)]
mod tests;
