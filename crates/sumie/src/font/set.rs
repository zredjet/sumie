//! フォントの集まり（architecture.md §3 の「フォント」。ADR-23・ADR-34 (2)(3)）。

use super::FaceNo;
use super::basic::{Face, FaceRecord, NO_FAMILY};
use super::cmap::CharRange;
use super::name::NameKind;
use super::select::EXCEPTIONS;
use super::sfnt::{Container, MAX_COLLECTION_FACES};
use crate::budget::Budget;
use crate::cancel::Cancel;
use crate::cost;
use crate::error::{Error, Resource, Stage};
use crate::limits::FontLimits;
use crate::mem::{Frozen, FrozenShares, MVec, Plain};

mod index;

use index::{Builder, Index};

/// フォントのファイルの中身：`Arc<dyn AsRef<[u8]> + Send + Sync>`（`Arc::new(Vec<u8>)` や、mmap を包んで `AsRef<[u8]>` を
/// 付けた型の `Arc`）。共有で受け、写さない。集まりを作ったあと中身が変わらないこと：変わると値の約束（D1）が外れる
/// （範囲は読むたびに確かめるので、中身が変わっても panic はしない）。mmap したファイルを短く切ると、OS がプロセスを止めうる
/// （ライブラリでは防げない）。
pub type FontBytes = crate::mem::SharedBytes;

/// フォントの鍵（呼び手が付ける 32 バイト。報告がどのフォントを使ったかを返すのに使う。Kura はファイルの BLAKE3。ADR-23）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FontKey(pub [u8; 32]);

impl Plain for FontKey {}

/// 渡すフォント 1 つ（1 ファイル。TTC は中の書体をすべて登録する）。
pub struct FontSource {
    pub key: FontKey,
    pub data: FontBytes,
}

impl core::fmt::Debug for FontSource {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // バイト列の中身は出さない（数十 MB ある）
        f.debug_struct("FontSource").field("key", &self.key).field("len", &(*self.data).as_ref().len()).finish()
    }
}

/// 書体 1 つの名（渡したフォントの鍵と、その中の書体の番号。TTC でなければ 0）。呼び手が鍵として作って比べられるように、欄は
/// この 2 つで決めてある（`non_exhaustive` にしない）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FaceId {
    pub key: FontKey,
    pub index: u32,
}

impl Plain for FaceId {}

/// 書体を飛ばした理由（版に入らない。足してよい）。
#[non_exhaustive]
#[repr(u16)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkipReason {
    /// フォントのファイルでない（TrueType・OpenType・TTC の頭でない）
    NotAFont,
    /// 書体が 1 つもない TTC
    EmptyCollection,
    /// 書体の頭か要る表（`head`・`maxp`・`hhea`）がないか壊れている・1 em の大きさか字形の数が 0
    BrokenFace,
    /// 1 つの TTC の書体の数が頭打ち（版に入る定数。256）を超えた（この番号から後ろの書体を読まなかった）
    TooManyFaces,
    /// TTC の書体の並びが途中で切れている（この番号から後ろの書体を読めなかった）
    TruncatedCollection,
    /// 名前か、持つ字の範囲か、索引を作る手間が頭打ち（版に入る定数）を超えた（頭打ちは、macOS の書体の最大の 5 倍より上）
    TooComplex,
}

impl Plain for SkipReason {}

/// 飛ばした書体。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkippedFace {
    /// 渡したフォントの鍵
    pub key: FontKey,
    /// その中の書体の番号（ファイルごと飛ばしたら `None`）。[`SkipReason::TooManyFaces`] と [`SkipReason::TruncatedCollection`] では、
    /// この番号から後ろの全部をまとめて 1 件にする
    pub index: Option<u32>,
    pub reason: SkipReason,
}

/// 番号がないことの印（書体の番号は [`MAX_COLLECTION_FACES`] を超えない）。
const NO_INDEX: u32 = u32::MAX;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SkippedEntry {
    key: FontKey,
    index: u32,
    reason: SkipReason,
    pad: [u8; 2],
}

impl Plain for SkippedEntry {}

/// 集まりを作ったときの報告。
pub struct FontSetReport {
    skipped: Frozen<SkippedEntry>,
}

impl FontSetReport {
    /// 飛ばした書体（渡した順、その中では書体の番号の順）。後ろをまとめた 1 件があるので、件数は書体の数と限らない
    /// （[`SkippedFace::index`]）。
    pub fn skipped(&self) -> impl ExactSizeIterator<Item = SkippedFace> + '_ {
        self.skipped.as_slice().iter().map(|s| SkippedFace {
            key: s.key,
            index: if s.index == NO_INDEX { None } else { Some(s.index) },
            reason: s.reason,
        })
    }
}

impl core::fmt::Debug for FontSetReport {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FontSetReport").field("skipped", &self.skipped.len()).finish()
    }
}

/// フォントの集まり。作ったあと変わらない。何も借りない（`'static`・`Send + Sync`）ので、呼び手は 1 つを持っておいて、多くの
/// 文書で共有できる。
///
/// 並びは渡した順（代わりのフォントを集まりの順に探すので、順も値に効く。D1 の入力の組の 1 つ）。
pub struct FontSet {
    data: FrozenShares,
    faces: Frozen<FaceId>,
    /// `faces` と同じ並び
    records: Frozen<FaceRecord>,
    index: Index,
    report: FontSetReport,
}

impl FontSet {
    /// 渡されたフォントを順に登録する。手間と確保を `limits` で数え、中止の印を見る。
    ///
    /// 壊れたフォント・壊れた書体は飛ばして報告に載せ、集まりは断らない。断る（`Limit`）のは、登録する書体の数・手間・索引の
    /// 確保が `limits` を超えるとき。
    pub fn new(sources: &[FontSource], limits: &FontLimits, cancel: &dyn Cancel) -> Result<FontSet, Error> {
        let budget = Budget::new(Stage::FontSet, limits.work, limits.index_bytes, cancel);
        FontSet::register(&budget, sources, limits.faces)
    }

    /// [`FontSet::new`] の中身（ファズと試験が勘定を照らす）。`most` は登録する書体の数の上限。
    pub(crate) fn register<'b>(budget: &'b Budget<'b>, sources: &[FontSource], most: u32) -> Result<FontSet, Error> {
        let data = FrozenShares::of(budget, sources, |s| &s.data)?;
        let mut faces: MVec<'b, FaceId> = MVec::new(budget);
        let mut records: MVec<'b, FaceRecord> = MVec::new(budget);
        let mut skipped: MVec<'b, SkippedEntry> = MVec::new(budget);
        let mut index = Builder::new(budget);
        let entry = |key, index, reason| SkippedEntry { key, index, reason, pad: [0; 2] };
        for (n, s) in sources.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            let file = data.get(n).unwrap_or(&[]);
            let source = u32::try_from(n).map_err(|_| budget.too_large())?;
            let Some(c) = Container::read(file) else {
                skipped.push(entry(s.key, NO_INDEX, SkipReason::NotAFont))?;
                continue;
            };
            if c.claimed == 0 {
                skipped.push(entry(s.key, NO_INDEX, SkipReason::EmptyCollection))?;
            }
            index.next_file();
            for (i, face) in (0..c.faces()).zip(0u32..) {
                let tables = c.tables(budget, i)?;
                let Some(mut record) = tables.and_then(|t| FaceRecord::read(file, t, source, face)) else {
                    skipped.push(entry(s.key, face, SkipReason::BrokenFace))?;
                    continue;
                };
                let no = u32::try_from(faces.len()).map_err(|_| budget.too_large())?;
                if !index.add_face(file, no, &mut record)? {
                    skipped.push(entry(s.key, face, SkipReason::TooComplex))?;
                    continue;
                }
                let count = (faces.len() as u64).saturating_add(1);
                if count > u64::from(most) {
                    return Err(Error::limit(Resource::Faces, count, u64::from(most), budget.stage()));
                }
                faces.push(FaceId { key: s.key, index: face })?;
                records.push(record)?;
            }
            // 言った数より前で終えたら、そこから後ろをまとめて 1 件
            let read = u32::try_from(c.faces()).unwrap_or(u32::MAX);
            if read < c.claimed {
                let many = read == MAX_COLLECTION_FACES;
                let reason = if many { SkipReason::TooManyFaces } else { SkipReason::TruncatedCollection };
                skipped.push(entry(s.key, read, reason))?;
            }
        }
        let index = index.finish(records.as_mut_slice())?;
        // 太字・斜体の印が macOS と食い違う書体に、例外の印を付ける
        for (name, exception) in EXCEPTIONS {
            for no in index.named(budget, NameKind::Postscript, name)? {
                budget.spend(cost::OP_STEP)?;
                if let Some(r) = usize::try_from(no.0).ok().and_then(|k| records.get_mut(k)) {
                    r.metrics.exception = exception;
                }
            }
        }
        let report = FontSetReport { skipped: skipped.freeze() };
        Ok(FontSet { data, faces: faces.freeze(), records: records.freeze(), index, report })
    }

    /// 登録した書体の並び（渡した順。TTC は中の番号の順）。文字のある文書の値はこの並びの全体に依る（代わりのフォントを順に
    /// 探す）ので、呼び手はこれから集まりのダイジェストを作れる。
    pub fn faces(&self) -> &[FaceId] {
        self.faces.as_slice()
    }

    /// 作ったときの報告（飛ばした書体）。
    pub fn report(&self) -> &FontSetReport {
        &self.report
    }

    /// 登録した書体が 1 つもないか（渡したフォントがすべて壊れていても真。文字のある文書は `TextWithoutFonts` で断る）。
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// 集まりが持ち続ける量（渡されたバイト列そのものは含めない）。
    pub fn held_bytes(&self) -> u64 {
        self.data
            .bytes()
            .saturating_add(self.faces.bytes())
            .saturating_add(self.records.bytes())
            .saturating_add(self.index.bytes())
            .saturating_add(self.report.skipped.bytes())
    }

    /// `no` 番目の書体を読む口。
    pub(crate) fn face(&self, no: FaceNo) -> Option<Face<'_>> {
        let record = self.record(no)?;
        Some(Face::new(self.data.get(usize::try_from(record.source).ok()?)?, record))
    }

    /// 名前が `name` の書体の組の番号。ASCII の大文字と小文字は同じとみなす。
    pub(crate) fn find(&self, budget: &Budget<'_>, kind: NameKind, name: &[u8]) -> Result<Option<u32>, Error> {
        self.index.find(budget, kind, name)
    }

    /// 組の書体（渡した順）。番号は [`FontSet::find`] か [`FontSet::family_no`] のもの（ほかは空）。
    pub(crate) fn group(&self, no: u32) -> &[FaceNo] {
        self.index.group(no)
    }

    /// `no` 番目の書体の家の組の番号（家の名前がなければ `None`）。
    pub(crate) fn family_no(&self, no: FaceNo) -> Option<u32> {
        self.record(no).map(|r| r.family).filter(|&f| f != NO_FAMILY)
    }

    /// 名前が `name` の書体（渡した順）。ASCII の大文字と小文字は同じとみなす。
    pub(crate) fn named(&self, budget: &Budget<'_>, kind: NameKind, name: &[u8]) -> Result<&[FaceNo], Error> {
        self.index.named(budget, kind, name)
    }

    /// `no` 番目の書体と同じ家の書体（自分を含む。渡した順）。家の名前のない書体は空。
    pub(crate) fn family(&self, no: FaceNo) -> &[FaceNo] {
        self.record(no).map_or(&[], |r| self.index.family(r))
    }

    /// `no` 番目の書体が字 `c` を持つか：字形があり（`Face::glyph`）、書体に輪郭の表があり、字形に絵（`sbix`）がない。どの字にも箱を
    /// 返す書体（`FaceRecord::cmap` の `last_resort`）を代わりに使わないのは、選ぶ側の決め。
    pub(crate) fn has(&self, budget: &Budget<'_>, no: FaceNo, c: char) -> Result<bool, Error> {
        match self.record(no) {
            Some(r) => self.index.has(budget, r, c.into()),
            None => Ok(false),
        }
    }

    /// `no` 番目の書体の持つ字の範囲（小さい順・重ならない・隣り合わない）。
    pub(crate) fn ranges(&self, no: FaceNo) -> &[CharRange] {
        self.record(no).map_or(&[], |r| self.index.ranges(r))
    }

    /// 索引の名前の全部（種類・小文字の名前・書体の並び。種類と名前の順。試験と道具が照らす）。
    pub(crate) fn names(&self) -> impl Iterator<Item = (NameKind, &[u8], &[FaceNo])> {
        self.index.names()
    }

    /// `no` 番目の書体の、読んで確かめたもの。
    pub(crate) fn record(&self, no: FaceNo) -> Option<&FaceRecord> {
        self.records.as_slice().get(usize::try_from(no.0).ok()?)
    }
}

impl core::fmt::Debug for FontSet {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FontSet")
            .field("sources", &self.data.len())
            .field("faces", &self.faces.len())
            .field("report", &self.report)
            .finish()
    }
}

#[cfg(test)]
mod tests;
