//! GSUB・GPOS・GDEF が共有する表の形（OpenType の「Common Table Formats」の章）：カバレッジ・分類の定義・文字の種類と言語の一覧・
//! feature の一覧・lookup の一覧。
//!
//! 2 分の探索は [`search`]（求めや字の範囲の並び）と [`find_record`]（書体の表の記録）だけに書き、見る前に、並びの大きさに応じた手間
//! （`cost::ot_search`）を払う。ほかは読むだけで払わない（呼び手の 1 歩に入る）。
//! 並びの順が崩れた表でも、探索は止まる（見つからないか、どれか 1 つに決まる）。壊れた所は「ない」。

use core::cmp::Ordering;

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, offset16_at, offset32_at, tail, u16_at};
use crate::font::sfnt::Tag;

/// 並べた `n` 個のうち、`before(i)`（求めるものが `i` 番目より後ろか）が偽になる最初の番号（なければ `n`）。見る前に、数に応じた手間を
/// 払う（`cost::ot_search`）。`text::ot` の 2 分の探索は、すべてここか [`find_record`] を通る（ほかに書くと、
/// `tests/mutate_shape_ot.rs` の `loops_pay_or_say_why` が落ちる）。
pub(super) fn search(budget: &Budget<'_>, n: usize, before: impl Fn(usize) -> bool) -> Result<usize, Error> {
    budget.spend(cost::ot_search(n as u64))?;
    let (mut lo, mut hi) = (0usize, n);
    // 手間：上で、件数の桁に応じて払った（回るのは、桁の数か、それより 1 つ多いだけ）
    while lo < hi {
        let mid = lo.midpoint(hi);
        if before(mid) {
            lo = mid.saturating_add(1);
        } else {
            hi = mid;
        }
    }
    Ok(lo)
}

/// 書体の表の記録の並びから、求めるものの番号。`place` は、求めるものが、この記録より前か・ここか・後ろか。[`search`] と同じ手間を先に
/// 払う。
///
/// 両端を含む範囲の真ん中（(始めの番号 ＋ 終わりの番号) ÷ 2 の切り捨て）を見て、当たった所で止まる：同じ鍵が 2 つある並びで、どれに
/// 当たるかがこれで決まる（`hb-shape` 15.2.0 と同じ。Perpetua Titling MT の `kern` の組、PT Sans のカバレッジなどにある）。
pub(super) fn find_record(
    budget: &Budget<'_>,
    records: &Records<'_>,
    place: impl Fn(&[u8]) -> Option<Ordering>,
) -> Result<Option<usize>, Error> {
    budget.spend(cost::ot_search(records.len() as u64))?;
    let (mut lo, mut hi) = (0usize, records.len());
    // 手間：上で、件数の桁に応じて払った（回るのは、桁の数か、それより 1 つ多いだけ）
    while let Some(last) = hi.checked_sub(1).filter(|&last| lo <= last) {
        let mid = lo.midpoint(last);
        match records.get(mid).and_then(&place) {
            Some(Ordering::Equal) => return Ok(Some(mid)),
            Some(Ordering::Greater) => lo = mid.saturating_add(1),
            _ => hi = mid,
        }
    }
    Ok(None)
}

/// 頭の 2 バイトの数の順に並ぶ記録から、`key` の記録。
pub(super) fn find16<'a>(budget: &Budget<'_>, records: &Records<'a>, key: u16) -> Result<Option<&'a [u8]>, Error> {
    let i = find_record(budget, records, |r| Some(key.cmp(&u16_at(r, 0)?)))?;
    Ok(i.and_then(|i| records.get(i)))
}

/// 始まり・終わり・値（2 バイトずつ）の範囲の並びから、`g` の入る範囲の始まりと値。
fn find_range(budget: &Budget<'_>, d: &[u8], g: u16) -> Result<Option<(u16, u16)>, Error> {
    let ranges = Records::new(d, 4, u16_at(d, 2).map_or(0, usize::from), 6);
    let i = find_record(budget, &ranges, |r| {
        let (start, end) = u16_at(r, 0).zip(u16_at(r, 2))?;
        Some(match () {
            () if g < start => Ordering::Less,
            () if g > end => Ordering::Greater,
            () => Ordering::Equal,
        })
    })?;
    Ok(i.and_then(|i| ranges.get(i)).and_then(|r| u16_at(r, 0).zip(u16_at(r, 4))))
}

/// カバレッジの表 `d` の中の、字形の番号（なければ `None`）。
pub(super) fn cover_index(budget: &Budget<'_>, d: &[u8], g: GlyphId) -> Result<Option<u16>, Error> {
    Ok(match u16_at(d, 0) {
        Some(1) => {
            let glyphs = Records::new(d, 4, u16_at(d, 2).map_or(0, usize::from), 2);
            find_record(budget, &glyphs, |r| Some(g.0.cmp(&u16_at(r, 0)?)))?.and_then(|i| u16::try_from(i).ok())
        }
        Some(2) => find_range(budget, d, g.0)?.and_then(|(start, index)| index.checked_add(g.0.saturating_sub(start))),
        _ => None,
    })
}

/// 分類の定義 `d` での、字形の分類（書いていない字形と、壊れた表は 0）。
pub(super) fn glyph_class(budget: &Budget<'_>, d: &[u8], g: GlyphId) -> Result<u16, Error> {
    let found = match u16_at(d, 0) {
        // 形 1 は、番号で直に引く
        Some(1) => u16_at(d, 2).and_then(|first| {
            let values = Records::new(d, 6, usize::from(u16_at(d, 4)?), 2);
            u16_at(values.get(usize::from(g.0.checked_sub(first)?))?, 0)
        }),
        Some(2) => find_range(budget, d, g.0)?.map(|r| r.1),
        _ => None,
    };
    Ok(found.unwrap_or(0))
}

/// `d` の `at` に書いてある位置（`Offset16`）から後ろ。
pub(super) fn sub(d: &[u8], at: usize) -> Option<&[u8]> {
    tail(d, offset16_at(d, at)?)
}

/// `d` の `at` に書いてある位置（`Offset32`）から後ろ。
pub(super) fn sub32(d: &[u8], at: usize) -> Option<&[u8]> {
    pointed32(d, d, at)
}

/// 記録 `r` の `at` に書いてある、`d` の頭からの位置（`Offset32`）から後ろ。
pub(super) fn pointed32<'a>(d: &'a [u8], r: &[u8], at: usize) -> Option<&'a [u8]> {
    tail(d, offset32_at(r, at)?)
}

/// `d` の `at` に数、その後ろに数だけ並ぶ 2 バイトの値。
pub(super) fn array16(d: &[u8], at: usize) -> Records<'_> {
    Records::new(d, at.saturating_add(2), u16_at(d, at).map_or(0, usize::from), 2)
}

/// `d` の `at` に数、その後ろに数だけ並ぶ `Offset16` の `i` 番目が指す所から後ろ。
pub(super) fn table_at(d: &[u8], at: usize, i: usize) -> Option<&[u8]> {
    tail(d, offset16_at(array16(d, at).get(i)?, 0)?)
}

/// 組版の表（GSUB か GPOS）。
#[derive(Debug, Clone, Copy)]
pub(super) struct LayoutTable<'a> {
    d: &'a [u8],
    scripts: &'a [u8],
    features: &'a [u8],
    lookups: &'a [u8],
}

/// 文字の種類の中の、言語の系 1 つ（要る feature と、feature の番号の並び）。
#[derive(Debug, Clone, Copy)]
pub(super) struct LangSys<'a> {
    pub(super) required: Option<u16>,
    pub(super) features: Records<'a>,
}

/// 書体に名前の挙がった文字の種類がないときに試す名前。`DFLT` のほかに、小文字で書いた古い書体と、`latn` にだけ書いた書体がある。
const FALLBACK_SCRIPTS: [Tag; 3] = [Tag(*b"DFLT"), Tag(*b"dflt"), Tag(*b"latn")];

impl<'a> LayoutTable<'a> {
    /// 表の頭。大きい方の版が 1 でない・頭が短いなら `None`。
    pub(super) fn read(d: &'a [u8]) -> Option<LayoutTable<'a>> {
        if u16_at(d, 0)? != 1 {
            return None;
        }
        let part = |at| sub(d, at).unwrap_or(&[]);
        Some(LayoutTable { d, scripts: part(4), features: part(6), lookups: part(8) })
    }

    /// 可変の条件で feature を差し替える表（版 1.1 から）。
    pub(super) fn variations(&self) -> Option<&'a [u8]> {
        if u16_at(self.d, 2)? == 0 { None } else { sub32(self.d, 10) }
    }

    /// 文字の種類の表：`tags` の順に探し、どれもなければ [`FALLBACK_SCRIPTS`]。
    pub(super) fn script(&self, budget: &Budget<'_>, tags: &[Tag]) -> Result<Option<&'a [u8]>, Error> {
        match first_tagged(budget, self.scripts, 0, tags)? {
            Some(d) => Ok(Some(d)),
            None => first_tagged(budget, self.scripts, 0, &FALLBACK_SCRIPTS),
        }
    }

    /// [`LayoutTable::script`] が選ぶ文字の種類の名前。
    pub(super) fn chosen(&self, budget: &Budget<'_>, tags: &[Tag]) -> Result<Option<Tag>, Error> {
        // 手間：名前は多くて 6 つ。探す手間は `first_tagged` が払う
        for tag in tags.iter().chain(&FALLBACK_SCRIPTS) {
            if first_tagged(budget, self.scripts, 0, core::slice::from_ref(tag))?.is_some() {
                return Ok(Some(*tag));
            }
        }
        Ok(None)
    }

    /// 文字の種類 `script` の中の言語の系：`tags` の順に探し、どれもなければ、名前が `dflt` の系、それもなければ既定の系（HarfBuzz と
    /// 同じ）。
    pub(super) fn lang_sys(budget: &Budget<'_>, script: &'a [u8], tags: &[Tag]) -> Result<Option<LangSys<'a>>, Error> {
        let own = match first_tagged(budget, script, 2, tags)? {
            Some(d) => Some(d),
            None => first_tagged(budget, script, 2, &[Tag(*b"dflt")])?,
        };
        Ok(own.or_else(|| sub(script, 0)).map(|d| {
            let required = u16_at(d, 2).filter(|&r| r != u16::MAX);
            LangSys { required, features: array16(d, 4) }
        }))
    }

    /// `i` 番目の feature の名前。
    pub(super) fn feature_tag(&self, i: u16) -> Option<Tag> {
        self.feature_record(i)?.first_chunk().map(|t| Tag(*t))
    }

    fn feature_record(&self, i: u16) -> Option<&'a [u8]> {
        Records::new(self.features, 2, usize::from(u16_at(self.features, 0)?), 6).get(usize::from(i))
    }

    /// `i` 番目の feature の表。
    pub(super) fn feature(&self, i: u16) -> Option<&'a [u8]> {
        tail(self.features, offset16_at(self.feature_record(i)?, 4)?)
    }

    /// `i` 番目の lookup。`extension` は、中身をほかの所に置く型の番号（GSUB は 7、GPOS は 9）。
    pub(super) fn lookup(&self, i: u16, extension: u16) -> Option<Lookup<'a>> {
        let at = offset16_at(array16(self.lookups, 0).get(usize::from(i))?, 0)?;
        let d = tail(self.lookups, at)?;
        let (kind, flag) = (u16_at(d, 0)?, u16_at(d, 2)?);
        let subs = array16(d, 4);
        let filter = if flag & USE_FILTER == 0 {
            None
        } else {
            let count = usize::from(u16_at(d, 4)?);
            Some(u16_at(d, count.saturating_mul(2).saturating_add(6)).unwrap_or(u16::MAX))
        };
        let mut lookup = Lookup { d, kind, extended: kind == extension, subs, props: LookupProps { flag, filter } };
        if lookup.extended {
            // 型は 1 つ目の中身のもの（1 つの lookup の中身は、どれも同じ型という仕様）
            lookup.kind = u16_at(tail(d, offset16_at(subs.get(0)?, 0)?)?, 2)?;
        }
        Some(lookup)
    }
}

/// 名前（4 バイト）と `Offset16` の記録の並び（`at` に数）から、`tags` の順に探し、初めに見つかったものの指す所。位置は `d` の頭から。指す所が
/// 0 か表の外なら空：名前があればそこで決まり、次の名前には進まない（HarfBuzz と同じ）。
fn first_tagged<'a>(budget: &Budget<'_>, d: &'a [u8], at: usize, tags: &[Tag]) -> Result<Option<&'a [u8]>, Error> {
    let records = Records::new(d, at.saturating_add(2), u16_at(d, at).map_or(0, usize::from), 6);
    for tag in tags {
        budget.spend(cost::OP_STEP)?;
        let i = find_record(budget, &records, |r| Some(tag.0.cmp(r.first_chunk::<4>()?)))?;
        if let Some(r) = i.and_then(|i| records.get(i)) {
            return Ok(Some(offset16_at(r, 4).and_then(|to| tail(d, to)).unwrap_or(&[])));
        }
    }
    Ok(None)
}

/// lookup の旗（OpenType の LookupFlag）。
pub(super) const RIGHT_TO_LEFT: u16 = 1;
pub(super) const IGNORE_MARKS: u16 = 8;
const USE_FILTER: u16 = 0x10;

/// lookup が飛ばす字形を決める値。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LookupProps {
    pub(super) flag: u16,
    /// 結合の記号の組の番号（旗が立つときだけ。組にない結合の記号を飛ばす）
    pub(super) filter: Option<u16>,
}

/// lookup 1 つ。
#[derive(Debug, Clone, Copy)]
pub(super) struct Lookup<'a> {
    d: &'a [u8],
    /// 中身の型（ほかの所に置く型なら、置いた先の型）
    pub(super) kind: u16,
    extended: bool,
    subs: Records<'a>,
    pub(super) props: LookupProps,
}

impl<'a> Lookup<'a> {
    /// 中身（subtable）の数。
    pub(super) fn len(&self) -> usize {
        self.subs.len()
    }

    /// `i` 番目の中身。型が違う・壊れているなら `None`。
    pub(super) fn sub(&self, i: usize) -> Option<&'a [u8]> {
        let d = tail(self.d, offset16_at(self.subs.get(i)?, 0)?)?;
        if !self.extended {
            return Some(d);
        }
        if u16_at(d, 0)? != 1 || u16_at(d, 2)? != self.kind {
            return None;
        }
        sub32(d, 4)
    }
}

#[cfg(test)]
mod tests;
