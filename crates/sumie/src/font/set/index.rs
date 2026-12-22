//! 書体の索引：名前から書体、書体ごとの持つ字の範囲。集まりを作るときに 1 度だけ作り、あとは引くだけ。
//!
//! - 読むのは `cmap`・`name`・`OS/2`・`head`・`hhea`・`post`・`fvar`・`sbix` だけ。組版の表と輪郭はなめない（ADR-219 (13)(a)）
//! - 頭打ち（版に入る定数）を超えた書体は、途中まで足したものを戻して飛ばす（[`Stop::TooComplex`]）。書体ごとの頭打ちのほかに、
//!   ファイルごとの頭打ちがあり、壊れた 1 ファイルが集まり全体の手間と確保を使い切らない
//! - 1 つの TTC の中で、同じ `cmap` を指して字の持ち方が同じ書体は、範囲を 1 度だけ作って共有する

use super::super::FaceNo;
use super::super::basic::{FaceRecord, Quota, Stop};
use super::super::bytes::{Records, tail, u32_at};
use super::super::cmap::{CharRange, Cmap, Run};
use super::super::metrics::Metrics;
use super::super::name::{NameEntry, NameKind, cmp_name, read_names};
use super::super::sfnt::Table;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{Frozen, MVec, Plain, bytes_cmp, lower_bound, lower_bound_try, stable_sort_try};

/// 持つ字の範囲の数の頭打ち（版に入る定数）：書体ごとと、1 つのファイルの合計。macOS の `/System/Library/Fonts` の最大は、書体で 5,378・
/// ファイルで 10,684（あとから入る書体では、PingFang.ttc の 13,202）。
pub(crate) const MAX_FACE_RANGES: usize = 1 << 16;
pub(crate) const MAX_FILE_RANGES: usize = 1 << 19;
/// 1 つのファイルの、索引に入れる名前の数と、その文字のバイト数（UTF-8）の頭打ち（版に入る定数）。ID 16 と同じで外した ID 1 は、数には
/// 入れず、バイト数には入れる（文字は並びに残る）。macOS の
/// `/System/Library/Fonts` の最大は 57 と 2,681（PingFang.ttc は 96 個）。
pub(crate) const MAX_FILE_NAMES: usize = 1 << 12;
pub(crate) const MAX_FILE_NAME_BYTES: usize = 1 << 17;

/// 名前 1 つと、その名前の書体の並び。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NameRow {
    /// 文字の並びの中の始まりと長さ
    at: u32,
    len: u32,
    /// 書体の並びの中の始まりと数
    first: u32,
    count: u32,
    kind: NameKind,
    pad: [u8; 2],
}

impl Plain for NameRow {}

/// 字の範囲を共有できる書体の見分け（同じなら、持つ字も同じ）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Coverage {
    /// `cmap` と `sbix` の、ファイルの中の位置と長さ
    cmap: [u32; 2],
    sbix: [u32; 2],
    glyphs: u16,
    outlines: bool,
    pad: u8,
}

/// [`Coverage`] の書体で作ったもの。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    of: Coverage,
    cmap: Cmap,
    /// 範囲の並びの始まりと数
    at: u32,
    n: u32,
}

impl Plain for Coverage {}

impl Plain for Seen {}

/// 作った索引。
pub(super) struct Index {
    ranges: Frozen<CharRange>,
    text: Frozen<u8>,
    /// 種類と文字の順
    names: Frozen<NameRow>,
    members: Frozen<FaceNo>,
}

/// 索引を作る途中。
pub(super) struct Builder<'b> {
    ranges: MVec<'b, CharRange>,
    text: MVec<'b, u8>,
    entries: MVec<'b, NameEntry>,
    quota: Quota<'b>,
    /// 今のファイルの始まりの、並びの長さ（範囲・文字・名前）
    file: [usize; 3],
    seen: MVec<'b, Seen>,
}

impl<'b> Builder<'b> {
    pub(super) fn new(budget: &'b Budget<'b>) -> Builder<'b> {
        Builder {
            ranges: MVec::new(budget),
            text: MVec::new(budget),
            entries: MVec::new(budget),
            quota: Quota::new(budget),
            file: [0; 3],
            seen: MVec::new(budget),
        }
    }

    /// 次のファイルに移る。
    pub(super) fn next_file(&mut self) {
        self.quota.next_file();
        self.seen.clear();
        self.file = [self.ranges.len(), self.text.len(), self.entries.len()];
    }

    /// 書体 1 つ（集まりの `no` 番目になる）を索引に足し、`record` の欄を埋める。頭打ちを超えたら、足したものを戻して `false`。
    pub(super) fn add_face(&mut self, file: &[u8], no: u32, record: &mut FaceRecord) -> Result<bool, Error> {
        let before = (self.ranges.len(), self.text.len(), self.entries.len(), self.seen.len());
        self.quota.next_face();
        match self.read_face(file, no, record) {
            Ok(()) => Ok(true),
            Err(Stop::Error(e)) => Err(e),
            Err(Stop::TooComplex) => {
                self.ranges.truncate(before.0);
                self.text.truncate(before.1);
                self.entries.truncate(before.2);
                self.seen.truncate(before.3);
                Ok(false)
            }
        }
    }

    fn read_face(&mut self, file: &[u8], no: u32, record: &mut FaceRecord) -> Result<(), Stop> {
        let names = record.tables.get(file, Table::Name).unwrap_or(&[]);
        let style = read_names(names, no, &mut self.quota, &mut self.text, &mut self.entries)?;
        if self.entries.len().saturating_sub(self.file[2]) > MAX_FILE_NAMES
            || self.text.len().saturating_sub(self.file[1]) > MAX_FILE_NAME_BYTES
        {
            return Err(Stop::TooComplex);
        }
        record.metrics = Metrics::read(file, &record.tables, style, &mut self.quota)?;
        record.metrics.pictures = Sbix::with_strikes(file, record).is_some();
        self.chars(file, record)
    }

    /// 持つ字の範囲を作る（同じファイルに、同じ持ち方の書体があれば共有する）。
    fn chars(&mut self, file: &[u8], record: &mut FaceRecord) -> Result<(), Stop> {
        let of = Coverage {
            cmap: record.tables.place(Table::Cmap),
            sbix: record.tables.place(Table::Sbix),
            glyphs: record.glyphs,
            outlines: record.has_outlines(file),
            pad: 0,
        };
        self.quota.budget().spend(self.seen.len() as u64)?;
        let seen = match self.seen.as_slice().iter().find(|s| s.of == of) {
            Some(s) => *s,
            None => {
                let s = self.cover(file, record, of)?;
                self.seen.push(s)?;
                s
            }
        };
        record.cmap = seen.cmap;
        (record.ranges_at, record.ranges) = (seen.at, seen.n);
        Ok(())
    }

    /// `cmap` を読み、持つ字の範囲を並びに足す。
    fn cover(&mut self, file: &[u8], record: &FaceRecord, of: Coverage) -> Result<Seen, Stop> {
        let d = record.tables.get(file, Table::Cmap).unwrap_or(&[]);
        let cmap = Cmap::read(d, &mut self.quota)?;
        let base = self.ranges.len();
        if of.outlines {
            let sbix = Sbix::with_strikes(file, record);
            let room = MAX_FACE_RANGES.min(MAX_FILE_RANGES.saturating_sub(base.saturating_sub(self.file[0])));
            let mut out = Cover { ranges: &mut self.ranges, base, room };
            cmap.runs(d, record.glyphs, &mut self.quota, &mut |quota, run| match &sbix {
                Some(s) => out.without_pictures(quota, s, run),
                None => out.add(run.first, run.last),
            })?;
        }
        let place = |n: usize| u32::try_from(n).map_err(|_| self.quota.budget().too_large());
        let (at, n) = (place(base)?, place(self.ranges.len().saturating_sub(base))?);
        Ok(Seen { of, cmap, at, n })
    }

    /// 名前を並べて、索引を仕上げる。`records` の家の番号を埋める。
    pub(super) fn finish(mut self, records: &mut [FaceRecord]) -> Result<Index, Error> {
        let budget = self.quota.budget();
        let text = self.text.as_slice();
        // 種類・文字の順。同じ名前の中は書体の番号の順のまま（安定）
        stable_sort_try(budget, self.entries.as_mut_slice(), |a, b| {
            Ok(match a.kind.cmp(&b.kind) {
                core::cmp::Ordering::Equal => bytes_cmp(budget, a.text(text), b.text(text))?,
                o => o,
            } == core::cmp::Ordering::Less)
        })?;
        let mut names: MVec<'b, NameRow> = MVec::new(budget);
        let mut members: MVec<'b, FaceNo> = MVec::with_capacity(budget, self.entries.len())?;
        for (e, no) in self.entries.as_slice().iter().zip(0u32..) {
            budget.spend(cost::OP_STEP)?;
            let same = match names.last() {
                Some(r) if r.kind == e.kind => bytes_cmp(budget, r.text(text), e.text(text))?.is_eq(),
                _ => false,
            };
            if !same {
                names.push(NameRow { at: e.at, len: e.len, first: no, count: 0, kind: e.kind, pad: [0; 2] })?;
            }
            if let Some(r) = names.last_mut() {
                r.count = r.count.saturating_add(1);
            }
            members.push(FaceNo(e.face))?;
            let row = u32::try_from(names.len().saturating_sub(1)).map_err(|_| budget.too_large())?;
            if let Some(r) = usize::try_from(e.face).ok().and_then(|k| records.get_mut(k)).filter(|_| e.main) {
                r.family = row;
            }
        }
        Ok(Index {
            ranges: self.ranges.freeze(),
            text: self.text.freeze(),
            names: names.freeze(),
            members: members.freeze(),
        })
    }
}

impl NameRow {
    fn text<'a>(&self, all: &'a [u8]) -> &'a [u8] {
        let (Ok(at), Ok(len)) = (usize::try_from(self.at), usize::try_from(self.len)) else { return &[] };
        super::super::bytes::cut(all, at, len).unwrap_or(&[])
    }
}

/// 持つ字の範囲を足していくもの。
struct Cover<'r, 'b> {
    ranges: &'r mut MVec<'b, CharRange>,
    /// この書体の始まり
    base: usize,
    /// この書体が足せる範囲の数
    room: usize,
}

/// 字にならない符号位置（サロゲート）の前と後ろ。
const BEFORE_SURROGATES: u32 = 0xd7ff;
const AFTER_SURROGATES: u32 = 0xe000;

impl Cover<'_, '_> {
    /// `first`〜`last` の字を足す（小さい順に、重ならずに渡される）。サロゲートは除く。
    fn add(&mut self, first: u32, last: u32) -> Result<(), Stop> {
        self.push(first, last.min(BEFORE_SURROGATES))?;
        self.push(first.max(AFTER_SURROGATES), last)
    }

    fn push(&mut self, first: u32, last: u32) -> Result<(), Stop> {
        // 空の範囲（除いた残りがない）
        if last < first {
            return Ok(());
        }
        let held = self.ranges.len().saturating_sub(self.base);
        if held > 0
            && let Some(r) = self.ranges.last_mut()
            && r.last.saturating_add(1) == first
        {
            r.last = last;
            return Ok(());
        }
        if held >= self.room {
            return Err(Stop::TooComplex);
        }
        Ok(self.ranges.push(CharRange { first, last })?)
    }

    /// 字形に絵がある字を除いて足す（1 字ずつ見るので、組を見る歩とは別に、1 字に 1 歩を払う）。
    fn without_pictures(&mut self, quota: &mut Quota<'_>, sbix: &Sbix<'_>, run: Run) -> Result<(), Stop> {
        if run.same {
            return if sbix.has(quota, run.glyph)? { Ok(()) } else { self.add(run.first, run.last) };
        }
        for (c, g) in (run.first..=run.last).zip(run.glyph..) {
            quota.take(1)?;
            if !sbix.has(quota, g)? {
                self.add(c, c)?;
            }
        }
        Ok(())
    }
}

/// 字の絵の表（`sbix`）。絵のある字は、輪郭があっても「持たない」とみなす（FR-FO-07。絵そのものは読まない）。
pub(super) struct Sbix<'a> {
    d: &'a [u8],
    glyphs: u16,
    /// 絵の組（大きさごと）の位置
    strikes: Records<'a>,
}

impl<'a> Sbix<'a> {
    /// 書体の絵の表（大きさの組が 1 つもなければ、絵のある字もないので、ないのと同じ）。
    fn with_strikes(file: &'a [u8], record: &FaceRecord) -> Option<Sbix<'a>> {
        let read = record.tables.get(file, Table::Sbix).map(|d| Sbix::read(d, record.glyphs));
        read.filter(|s| s.strikes.len() > 0)
    }

    pub(super) fn read(d: &'a [u8], glyphs: u16) -> Sbix<'a> {
        let n = u32_at(d, 4).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        Sbix { d, glyphs, strikes: Records::new(d, 8, n, 4) }
    }

    /// 字形 `g` に、どれかの大きさの絵があるか（組 1 つを見るのが 1 歩）。
    pub(super) fn has(&self, quota: &mut Quota<'_>, g: u16) -> Result<bool, Stop> {
        if g >= self.glyphs {
            return Ok(false);
        }
        for i in 0..self.strikes.len() {
            quota.take(1)?;
            let strike = self.strikes.get(i).and_then(|r| u32_at(r, 0)).and_then(|o| usize::try_from(o).ok());
            let Some(strike) = strike.and_then(|o| tail(self.d, o)) else { continue };
            // 組の頭（4 バイト）の後ろに、字形ごとの絵の始まりが並ぶ。次の始まりとの差が絵の長さ
            let at = usize::from(g).saturating_mul(4).saturating_add(4);
            if let (Some(from), Some(to)) = (u32_at(strike, at), u32_at(strike, at.saturating_add(4)))
                && from < to
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Index {
    pub(super) fn bytes(&self) -> u64 {
        self.ranges
            .bytes()
            .saturating_add(self.text.bytes())
            .saturating_add(self.names.bytes())
            .saturating_add(self.members.bytes())
    }

    /// 書体の持つ字の範囲（小さい順・重ならない・隣り合わない）。
    pub(super) fn ranges(&self, r: &FaceRecord) -> &[CharRange] {
        let (Ok(at), Ok(n)) = (usize::try_from(r.ranges_at), usize::try_from(r.ranges)) else { return &[] };
        at.checked_add(n).and_then(|end| self.ranges.as_slice().get(at..end)).unwrap_or(&[])
    }

    /// 書体が字 `c` を持つか。
    pub(super) fn has(&self, budget: &Budget<'_>, r: &FaceRecord, c: u32) -> Result<bool, Error> {
        budget.spend(cost::search(r.ranges.into()))?;
        let ranges = self.ranges(r);
        let k = lower_bound(ranges, |r| r.last < c);
        Ok(ranges.get(k).is_some_and(|r| r.first <= c))
    }

    /// 名前の全部（種類・小文字の名前・書体の並び）。
    pub(super) fn names(&self) -> impl Iterator<Item = (NameKind, &[u8], &[FaceNo])> {
        self.names.as_slice().iter().map(|r| (r.kind, r.text(self.text.as_slice()), self.faces_of(Some(r))))
    }

    /// 名前の行の書体の並び。
    fn faces_of(&self, row: Option<&NameRow>) -> &[FaceNo] {
        let place = |r: &NameRow| Some((usize::try_from(r.first).ok()?, usize::try_from(r.count).ok()?));
        let Some((at, n)) = row.and_then(place) else { return &[] };
        at.checked_add(n).and_then(|end| self.members.as_slice().get(at..end)).unwrap_or(&[])
    }

    /// 組の番号（名前の行の番号）から、その書体の並び。
    pub(super) fn group(&self, no: u32) -> &[FaceNo] {
        self.faces_of(usize::try_from(no).ok().and_then(|k| self.names.as_slice().get(k)))
    }

    /// 名前が `name` の組の番号（ASCII の大文字と小文字は同じとみなす）。
    pub(super) fn find(&self, budget: &Budget<'_>, kind: NameKind, name: &[u8]) -> Result<Option<u32>, Error> {
        let text = self.text.as_slice();
        let names = self.names.as_slice();
        // 比べるのは、短い方の終わりまで
        let compare = |r: &NameRow| {
            budget.spend((name.len() as u64).min(r.len.into()).saturating_add(1))?;
            Ok::<_, Error>(kind.cmp(&r.kind).then_with(|| cmp_name(name, r.text(text))))
        };
        let k = lower_bound_try(budget, names, |r| Ok(compare(r)?.is_gt()))?;
        match names.get(k) {
            Some(r) if compare(r)?.is_eq() => Ok(u32::try_from(k).ok()),
            _ => Ok(None),
        }
    }

    /// 名前が `name` の書体（渡した順。ASCII の大文字と小文字は同じとみなす）。
    pub(super) fn named(&self, budget: &Budget<'_>, kind: NameKind, name: &[u8]) -> Result<&[FaceNo], Error> {
        Ok(self.find(budget, kind, name)?.map_or(&[], |no| self.group(no)))
    }

    /// 書体と同じ家の書体（自分を含む。渡した順。家の名前がなければ空）。
    pub(super) fn family(&self, r: &FaceRecord) -> &[FaceNo] {
        // 家の名前がない印（`NO_FAMILY`）は、どの組の番号とも重ならない
        self.group(r.family)
    }
}
