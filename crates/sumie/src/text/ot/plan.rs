//! 組む計画：文字の種類・言語の系・feature の組・可変の座標から、当てる lookup を集める（OpenType の「Script list and feature list」の
//! 章）。
//!
//! 計画は区切りの字の数にも、feature を当てる字の範囲（[`FeatureRange`]）にも依らないので、（書体・文字の種類・言語・feature の組・
//! 座標）ごとに 1 度だけ作って覚えられる。作る歩数には、区切りの持ち分と別の、版に入る頭打ち（[`MAX_PLAN_STEPS`]）を持つ：区切りの
//! 持ち分で止めると、覚えた計画の中身が、はじめに使った区切りの長さで変わる。区切りの側は、作ったときも覚えに当たったときも、同じ
//! [`Plan::steps`] を自分の持ち分から引く。
//!
//! 当てる順は（段・lookup の番号）。同じ段の中では、feature の順でなく lookup の番号の順（仕様）。

use super::table::{LangSys, LayoutTable, array16, search};
use super::{Layout, variations};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::Coord;
use crate::font::bytes::u16_at;
use crate::font::sfnt::Tag;
use crate::mem::{MVec, Plain, stable_sort};
use crate::text::steps::Steps;

/// 計画を作る歩数の頭打ち（版に入る定数）。1 歩は、言語の系の feature 1 つを見る・feature の lookup 1 つを集める・可変の条件の行か
/// 条件 1 つを見る。超えた書体は、lookup を 1 つも当てない。
pub(crate) const MAX_PLAN_STEPS: u64 = 1 << 14;

/// feature の値の、見る桁（HarfBuzz と同じく下の 8 桁。256 は切ったのと同じ。`morx` では全部の桁を見る）。
pub(crate) const VALUE_BITS: u32 = 0xff;

/// 当てたい feature 1 つ。同じ名前を 2 度求めると、値と `ranged` は後のもの、段と `keep_*` は初めのものになる：利用者の求めは、既定の組の
/// 後ろに足せばよい（HarfBuzz を動かした結果と同じ）。字の範囲だけの求めでは、`value` に、その前までの全体の値を写す（範囲の外の値になる）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FontFeature {
    pub(crate) tag: Tag,
    /// 区切りの全体での値（0 は当てない。型 3 の lookup では、何番目の字形を選ぶか。下の 8 桁だけを見る）
    pub(crate) value: u32,
    /// GSUB の段。小さい段の lookup をすべて当ててから、次の段に進む（GPOS は 1 段だけ）
    pub(crate) stage: u32,
    /// 字の範囲で、0 でない別の値にすることがあるか（あれば、値が 0 でも lookup を集める）
    pub(crate) ranged: bool,
    /// つなぐ印（ZWJ）・つながない印（ZWNJ）を、照合で飛ばさないか（`mark`・`mkmk` など。`curs` は飛ばす。いくつもの
    /// feature が指す lookup では、1 つでも飛ばさなければ飛ばさない）
    pub(crate) keep_zwj: bool,
    pub(crate) keep_zwnj: bool,
    /// 今の字形と同じまとまり（[`Glyph::cluster`](crate::text::buffer::Glyph::cluster)）の字形だけを見るか：並びも前後の文脈も、外の字形で合わなくなる
    pub(crate) within: bool,
}

impl Plain for FontFeature {}

/// 字の範囲での feature の値（[`FontFeature::ranged`] の feature だけに効く）。並びは名前・始まりの順で、同じ名前の範囲は重ならない。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FeatureRange {
    pub(crate) tag: Tag,
    /// 字の番号（[`Glyph::source`](crate::text::buffer::Glyph::source)）の始まりと、終わりの次
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) value: u32,
}

impl Plain for FeatureRange {}

/// 計画の求め。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ask<'r> {
    /// 書体の文字の種類の名前（試す順。どれもなければ `DFLT` など）
    pub(crate) scripts: &'r [Tag],
    /// 書体の言語の系の名前（試す順。どれもなければ、名前が `dflt` のもの、既定の系）
    pub(crate) langs: &'r [Tag],
    /// 当てたい feature（同じ名前が 2 度あれば、後のものの値）
    pub(crate) features: &'r [FontFeature],
    /// 正規化した可変の座標（既定の実体なら空でよい）
    pub(crate) coords: &'r [Coord],
}

/// 求めた feature と、書体にあったか。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Wanted {
    feature: FontFeature,
    /// GSUB・GPOS の、選んだ言語の系にあったか
    found: [bool; 2],
}

impl Plain for Wanted {}

/// 当てる lookup 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Planned {
    pub(super) index: u16,
    /// どれかの feature の値が、字の範囲で変わるか
    ranged: bool,
    pub(super) keep_zwj: bool,
    pub(super) keep_zwnj: bool,
    /// 同じまとまりの字形だけを見るか（[`FontFeature::within`]）
    pub(super) within: bool,
    stage: u32,
    /// 当てる feature（[`Plan::links`] の範囲）
    from: u32,
    to: u32,
    /// 字の範囲で変わらないときの値（0 でない）
    pub(super) value: u32,
}

impl Plain for Planned {}

/// 集めている途中の 1 組（段・lookup・feature の順に並べる）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Gathered {
    stage: u32,
    index: u16,
    /// 求めた feature の番号（[`REQUIRED`] は、言語の系がいつも当てる feature）
    wanted: u32,
}

impl Plain for Gathered {}

/// 言語の系がいつも当てる feature の印（番号として最後に並ぶ）。
const REQUIRED: u32 = u32::MAX;
const ALWAYS: FontFeature = FontFeature {
    tag: Tag([0; 4]),
    value: 1,
    stage: 0,
    ranged: false,
    keep_zwj: false,
    keep_zwnj: false,
    within: false,
};

/// GSUB か GPOS か。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Gsub = 0,
    Gpos = 1,
}

impl Side {
    /// 中身をほかの所に置く lookup の型。
    pub(super) fn extension(self) -> u16 {
        match self {
            Side::Gsub => 7,
            Side::Gpos => 9,
        }
    }
}

/// 組む計画。
pub(crate) struct Plan<'b> {
    /// 求めた feature（名前の順。1 つずつ）
    wanted: MVec<'b, Wanted>,
    lookups: [MVec<'b, Planned>; 2],
    /// lookup ごとの feature の番号
    links: MVec<'b, u32>,
    /// 可変の差分を足すための、領域の重み
    pub(super) scalars: MVec<'b, i32>,
    steps: u64,
    complex: bool,
}

impl<'b> Plan<'b> {
    /// 書体 `layout` の計画を作る。
    pub(crate) fn new(budget: &'b Budget<'b>, layout: &Layout<'_>, ask: &Ask<'_>) -> Result<Plan<'b>, Error> {
        let mut made = Plan {
            wanted: wanted(budget, ask.features)?,
            lookups: [MVec::new(budget), MVec::new(budget)],
            links: MVec::new(budget),
            scalars: layout.gdef.region_weights(budget, ask.coords)?,
            steps: 0,
            complex: false,
        };
        let mut steps = Steps::fixed(MAX_PLAN_STEPS);
        // 手間：2 つ（中で払う）
        for side in [Side::Gsub, Side::Gpos] {
            if let Some(table) = layout.side_table(side) {
                made.gather(budget, &mut steps, side, &table, ask)?;
            }
        }
        made.steps = MAX_PLAN_STEPS.saturating_sub(steps.left());
        if steps.exhausted() {
            made.complex = true;
            // 手間：2 つ（中身は、捨てるだけの型）
            made.lookups.iter_mut().for_each(MVec::clear);
        }
        Ok(made)
    }

    fn gather(
        &mut self,
        budget: &'b Budget<'b>,
        steps: &mut Steps,
        side: Side,
        table: &LayoutTable<'_>,
        ask: &Ask<'_>,
    ) -> Result<(), Error> {
        let Some(script) = table.script(budget, ask.scripts)? else { return Ok(()) };
        let Some(lang) = LayoutTable::lang_sys(budget, script, ask.langs)? else { return Ok(()) };
        let swap = match table.variations() {
            Some(d) => variations::select(budget, steps, d, ask.coords)?,
            None => None,
        };
        let mut entries = MVec::new(budget);
        let mut add = |i: u16, stage: u32, wanted: u32, steps: &mut Steps| -> Result<(), Error> {
            let own = swap.as_ref().map_or(Ok(None), |s| s.feature(budget, i))?;
            let Some(d) = own.or_else(|| table.feature(i)) else { return Ok(()) };
            let lookups = array16(d, 2);
            for k in 0..lookups.len() {
                if !steps.take(budget, 1)? {
                    break;
                }
                let Some(index) = lookups.get(k).and_then(|r| u16_at(r, 0)) else { break };
                entries.push(Gathered { stage, index, wanted })?;
            }
            Ok(())
        };
        let LangSys { required, features } = lang;
        let stage_of = |f: &FontFeature| if side == Side::Gsub { f.stage } else { 0 };
        for k in 0..features.len() {
            if !steps.take(budget, 1)? {
                return Ok(());
            }
            let Some(i) = features.get(k).and_then(|r| u16_at(r, 0)) else { break };
            let Some(tag) = table.feature_tag(i) else { continue };
            budget.spend(cost::OP_STEP)?;
            let at = self.place_of(budget, tag)?;
            let Some(w) = self.wanted.get_mut(at).filter(|w| w.feature.tag == tag) else { continue };
            // 同じ名前が 2 度あれば、前のもの
            let Some(found) = w.found.get_mut(side as usize).filter(|f| !**f) else { continue };
            *found = true;
            let f = w.feature;
            if f.value != 0 || f.ranged {
                add(i, stage_of(&f), u32::try_from(at).unwrap_or(REQUIRED), steps)?;
            }
        }
        if let Some(i) = required {
            // いつも当てる feature の段は、同じ名前を（切らずに）求めていればその段、なければ初めの段
            let asked = table.feature_tag(i).map_or(Ok(None), |t| self.wanted_feature(budget, t))?;
            let stage = asked.map(|w| w.feature).filter(|f| f.value != 0 || f.ranged).map_or(0, |f| stage_of(&f));
            add(i, stage, REQUIRED, steps)?;
        }
        stable_sort(budget, entries.as_mut_slice(), |a, b| a < b)?;
        self.group(side, entries.as_slice())
    }

    /// 並べた組を、lookup ごとにまとめる。
    fn group(&mut self, side: Side, entries: &[Gathered]) -> Result<(), Error> {
        let Plan { wanted, lookups, links, .. } = self;
        let Some(out) = lookups.get_mut(side as usize) else { return Ok(()) };
        let mut before = None;
        let budget = links.budget();
        for &e in entries {
            budget.spend(1)?;
            if before == Some(e) {
                continue;
            }
            before = Some(e);
            // いつも当てる feature は、名前がないので決めもない
            let f = wanted.get(e.wanted as usize).map_or(ALWAYS, |w| w.feature);
            let at = u32::try_from(links.len()).unwrap_or(u32::MAX);
            links.push(e.wanted)?;
            if out.last().is_none_or(|p| (p.stage, p.index) != (e.stage, e.index)) {
                out.push(Planned {
                    index: e.index,
                    ranged: false,
                    keep_zwj: false,
                    keep_zwnj: false,
                    within: false,
                    stage: e.stage,
                    from: at,
                    to: at,
                    value: 0,
                })?;
            }
            let Some(p) = out.last_mut() else { continue };
            p.to = at.saturating_add(1);
            p.ranged |= f.ranged;
            p.keep_zwj |= f.keep_zwj;
            p.keep_zwnj |= f.keep_zwnj;
            // 位置の規則は、まとまりの外の字も見る
            p.within |= f.within && matches!(side, Side::Gsub);
            if p.value == 0 {
                p.value = f.value;
            }
        }
        Ok(())
    }

    /// 当てる lookup（当てる順）。
    pub(super) fn lookups(&self, side: Side) -> &[Planned] {
        self.lookups.get(side as usize).map_or(&[], MVec::as_slice)
    }

    /// 計画を作った歩数。区切りごとに、当てる前に持ち分から引く（作ったばかりでも、覚えに当たっても同じだけ。手間はもう払って
    /// ある）。
    pub(crate) fn steps(&self) -> u64 {
        self.steps
    }

    /// 重みを求めた、可変の領域の数（手間は、字の数にも歩数にも依らず、これと軸の数に比例する）。
    #[allow(dead_code, reason = "fuzzing::shape_ot が手間の式に入れる")]
    pub(crate) fn regions(&self) -> usize {
        self.scalars.len()
    }

    /// 頭打ちを超えたか（lookup を 1 つも当てない。H が見て、T が警告を載せる）。
    pub(crate) fn complex(&self) -> bool {
        self.complex
    }

    /// 求めた feature `tag` が、選んだ言語の系にあったか（値が 0 のものも答える）。GPOS に `kern` がなければ `kern` 表も当てる決め
    /// （ADR-42）を H が見る。
    pub(crate) fn has(&self, budget: &Budget<'_>, side: Side, tag: Tag) -> Result<bool, Error> {
        Ok(self.wanted_feature(budget, tag)?.is_some_and(|w| w.found.get(side as usize) == Some(&true)))
    }

    /// 求めた feature のうち、名前が `tag` より前でない初めのものの番号。
    fn place_of(&self, budget: &Budget<'_>, tag: Tag) -> Result<usize, Error> {
        search(budget, self.wanted.len(), |i| self.wanted.get(i).is_some_and(|w| w.feature.tag < tag))
    }

    fn wanted_feature(&self, budget: &Budget<'_>, tag: Tag) -> Result<Option<&Wanted>, Error> {
        let at = self.place_of(budget, tag)?;
        Ok(self.wanted.get(at).filter(|w| w.feature.tag == tag))
    }

    /// 字の範囲で値の変わる lookup `p` を指す feature（[`Plan::linked_value`] に渡す番号。名前の順）。範囲がなければ `None`：どの字でも
    /// `p.value`。
    pub(super) fn ranged_links(&self, p: &Planned) -> Option<&[u32]> {
        p.ranged.then(|| self.links.as_slice().get(p.from as usize..p.to as usize).unwrap_or(&[]))
    }

    /// 字 `source` での、番号 `link` の feature の値（いつも当てる feature は 1）。
    pub(super) fn linked_value(
        &self,
        budget: &Budget<'_>,
        link: u32,
        ranges: &[FeatureRange],
        source: u32,
    ) -> Result<u32, Error> {
        self.wanted.get(link as usize).map_or(Ok(1), |w| value_at(budget, &w.feature, ranges, source))
    }

    /// 求めた feature `tag`（字ごとの値は [`value_at`] で引く。名前を引くのは 1 度でよい）。
    pub(super) fn feature(&self, budget: &Budget<'_>, tag: Tag) -> Result<Option<FontFeature>, Error> {
        Ok(self.wanted_feature(budget, tag)?.map(|w| w.feature))
    }
}

/// 字 `source` での feature の値：範囲があればその値、なければ全体の値。範囲の数は文書で決まるので、引くたびに探索の手間を払う。
pub(super) fn value_at(
    budget: &Budget<'_>,
    f: &FontFeature,
    ranges: &[FeatureRange],
    source: u32,
) -> Result<u32, Error> {
    if !f.ranged {
        return Ok(f.value);
    }
    let after = search(budget, ranges.len(), |i| ranges.get(i).is_some_and(|r| (r.tag, r.start) <= (f.tag, source)))?;
    let own = after.checked_sub(1).and_then(|k| ranges.get(k));
    Ok(own.filter(|r| r.tag == f.tag && source < r.end).map_or(f.value, |r| r.value & VALUE_BITS))
}

/// 求めた feature を、名前の順に 1 つずつにする。
fn wanted<'b>(budget: &'b Budget<'b>, features: &[FontFeature]) -> Result<MVec<'b, Wanted>, Error> {
    let mut all = MVec::with_capacity(budget, features.len())?;
    // 手間：`push` が 1 つずつ
    for f in features {
        all.push(Wanted { feature: FontFeature { value: f.value & VALUE_BITS, ..*f }, found: [false; 2] })?;
    }
    stable_sort(budget, all.as_mut_slice(), |a, b| a.feature.tag < b.feature.tag)?;
    let mut out: MVec<'b, Wanted> = MVec::with_capacity(budget, all.len())?;
    for &w in all.as_slice() {
        budget.spend(1)?;
        match out.last_mut().filter(|o| o.feature.tag == w.feature.tag) {
            Some(o) => (o.feature.value, o.feature.ranged) = (w.feature.value, w.feature.ranged),
            None => out.push(w)?,
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
