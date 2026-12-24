//! 報告（requirements.md FR-REP-03・04）：警告（種類と位置）と、読まなかった参照（href と要素の位置）と、使った画像のデコーダの
//! 識別子（デコーダに画像を 1 つでも渡したときだけ。版に入る。M3 の C7・ADR-180）と、使った書体・見つからなかった文字（どちらも版に
//! 入る。M5 の単位 T）。
//!
//! - 並びは入力の位置の順（同じ位置は足した順、位置のない警告は最後。D2。determinism.md §1.1）。段は足す順を気にしなくて
//!   よい（終わりに並べる）
//! - 文言は持たない（種類の列挙を返し、呼び手が訳す。FR-REP-04）
//! - 報告は何も借りない（`Tree` が持ち続ける。href は写して持つ）

use crate::budget::Budget;
use crate::cost;
use crate::error::{Error, Resource};
use crate::mem::{Frozen, MVec, Plain, stable_sort};

/// 警告の種類（版に入らない。足してよい。determinism.md §8）。
#[non_exhaustive]
#[repr(u16)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WarningKind {
    /// 知らない要素（子ごと描かない。FR-ST-02）
    UnknownElement,
    /// 壊れた値（その属性・宣言を無視した。FR-ST-15）
    InvalidValue,
    /// 飛ばしたアットルール（FR-ST-08）
    AtRule,
    /// 参照の輪（輪の参照を取り除いた。FR-CO-05）
    ReferenceCycle,
    /// 壊れたセレクタ・閉じない規則（規則ごと捨てた。FR-ST-07）
    InvalidSelector,
    /// 読むが当てないセレクタ（`:has()`・`:nth-child(… of S)`。それを含む選択子を当てない。FR-ST-07）
    UnsupportedSelector,
    /// 規則の中の入れ子の規則・アットルール（CSS Nesting。読まずに捨てた。ADR-66 (4)）
    NestedRule,
    /// 描かないプロパティ（CSS の箱のプロパティ：根の border・padding・margin・角の丸み・box-shadow・position など、要素の
    /// outline。文字のある文書の `text-shadow`。初期の値と同じ絵にならない値を描かずに無視した。resvg と同じ絵。ADR-113 (2)）
    IgnoredProperty,
    /// 壊れた画像（描く木に入りうる `<image>` の data: の URL が解けない・呼び手のデコーダが壊れていると言うか大きさを 0 と
    /// 言う・href が `#` で始まる。描かなかった。位置は `<image>` の要素。要素ごとに 1 つ。描く木に「入りうる」で数えるので、
    /// 大きさ 0・`visibility: hidden` など、木が描かない画像にも載りうる。ADR-180・ADR-181）
    BrokenImage,
    /// 壊れているか、字形ごとの上限を超えた字形（輪郭を空にした。ADR-34 (1)。M5：G が見分け、T が載せる）
    BrokenGlyph,
    /// 組版の上限を使い切った（それ以上当てはめずに続けた。ADR-34 (1)。M5：O・K が使い切り、H が見て T が載せる）
    ShapingLimit,
    /// 並べ替えの要る文字（インド系など）を、並べ替えずに共通の組版で描いた。カラーの絵文字を、色のない字形で描いた（ADR-14 (5)・
    /// ADR-24。M5：H が見分け、T が載せる）
    UnsupportedScript,
    // M5 のほかの種類は、足す単位がこの下に足す（終わりに足す：並びは同じ位置の警告の順に効かないが、値を変えない）
}

impl Plain for WarningKind {}

/// 警告。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Warning {
    pub kind: WarningKind,
    /// 入力のバイトの位置（わかるとき）
    pub position: Option<u64>,
}

/// 読まなかった参照（外を指す `href`・`url()` など。FR-IN-08）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnreadRef<'a> {
    /// 参照の中身（展開したあとのバイト列）
    pub href: &'a [u8],
    /// 参照を書いた要素の入力のバイトの位置
    pub position: u64,
}

/// フォントの鍵（呼び手が付ける 32 バイト。報告がどのフォントを使ったかを返すのに使う。Kura はファイルの BLAKE3。ADR-23）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FontKey(pub [u8; 32]);

impl Plain for FontKey {}

/// 書体 1 つの名（渡したフォントの鍵と、その中の書体の番号。TTC でなければ 0）。呼び手が鍵として作って比べられるように、欄は
/// この 2 つで決めてある（`non_exhaustive` にしない）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FaceId {
    pub key: FontKey,
    pub index: u32,
}

impl Plain for FaceId {}

/// 渡したどの書体にもなかった文字 1 つと、その数。
#[non_exhaustive]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingChar {
    pub c: char,
    pad: u32,
    /// 描く木に入りうる文字の中での数（`use` の写しの数だけ数える。型紙（clipPath・mask・pattern など）の中は、使う数に依らず 1 度）
    pub count: u64,
}

impl Plain for MissingChar {}

impl MissingChar {
    pub(crate) fn new(c: char, count: u64) -> MissingChar {
        MissingChar { c, pad: 0, count }
    }
}

/// 足す警告（種類ごとの、要素の位置の並び）。
pub(crate) type Added<'a> = (WarningKind, &'a [u64]);

/// 位置がないことの印。
const NO_POSITION: u64 = u64::MAX;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct WarningEntry {
    position: u64,
    kind: WarningKind,
    pad: [u8; 6],
}

impl Plain for WarningEntry {}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct UnreadEntry {
    position: u64,
    /// `store` の中の範囲
    start: u32,
    end: u32,
}

impl Plain for UnreadEntry {}

/// 段までの報告。
#[derive(Debug)]
pub struct Report {
    warnings: Frozen<WarningEntry>,
    unread: Frozen<UnreadEntry>,
    store: Frozen<u8>,
    /// 使った画像のデコーダの識別子（UTF-8。なければ空）
    decoder: Frozen<u8>,
    fonts: Frozen<FaceId>,
    missing: Frozen<MissingChar>,
}

impl Report {
    /// 警告（位置の順）。
    pub fn warnings(&self) -> impl ExactSizeIterator<Item = Warning> + '_ {
        self.warnings.as_slice().iter().map(|w| Warning {
            kind: w.kind,
            position: if w.position == NO_POSITION { None } else { Some(w.position) },
        })
    }

    /// 読まなかった参照（位置の順）。
    pub fn unread_refs(&self) -> impl ExactSizeIterator<Item = UnreadRef<'_>> + '_ {
        let store = self.store.as_slice();
        self.unread.as_slice().iter().map(move |u| UnreadRef {
            href: store.get(u.start as usize..u.end as usize).unwrap_or(&[]),
            position: u.position,
        })
    }

    /// 文字を組むのに使った書体（登録した順（[`crate::FontSet::faces`]）。版に入る）。描く木に入りうる文字で数えるので、
    /// `visibility: hidden` の文字の書体も入る。字形を 1 つも借りず、箱の高さだけに使った書体（`font-family` の 1 つ目など）は入らない。
    pub fn fonts(&self) -> &[FaceId] {
        self.fonts.as_slice()
    }

    /// 渡したどの書体にもなかった文字（符号位置の順。版に入る）。種類が 4,096 を超えたら、符号位置の小さい方から 4,096 種類だけを
    /// 載せる。
    pub fn missing_chars(&self) -> &[MissingChar] {
        self.missing.as_slice()
    }

    /// 使った画像のデコーダの識別子（デコーダに画像を 1 つでも渡したときだけ：壊れていると言われても。版に入る。
    /// determinism.md §8.1・ADR-180 (4)）。
    pub fn image_decoder(&self) -> Option<&str> {
        let s = self.decoder.as_slice();
        if s.is_empty() { None } else { core::str::from_utf8(s).ok() }
    }

    /// 持ち続ける量。
    pub(crate) fn bytes(&self) -> u64 {
        self.warnings
            .bytes()
            .saturating_add(self.unread.bytes())
            .saturating_add(self.store.bytes())
            .saturating_add(self.decoder.bytes())
            .saturating_add(self.fonts.bytes())
            .saturating_add(self.missing.bytes())
    }

    /// 使った画像のデコーダの識別子を書く（木を作る段。`budget` で取る）。
    pub(crate) fn set_decoder(&mut self, id: &str, budget: &Budget<'_>) -> Result<(), Error> {
        let budget = budget_ref(budget);
        let mut v: MVec<'_, u8> = MVec::with_capacity(budget, id.len())?;
        v.append_slice(id.as_bytes())?;
        self.decoder = v.freeze();
        Ok(())
    }

    /// 使った書体と、見つからなかった文字を入れる（木を作る段。並べ終わったもの）。
    pub(crate) fn set_text(&mut self, fonts: Frozen<FaceId>, missing: Frozen<MissingChar>) {
        (self.fonts, self.missing) = (fonts, missing);
    }

    /// 写し（次の段の報告の始まり。`budget` で取る。手間は [`Report::copy_work`]）。`extra` の警告を足し、警告を位置の順に並べ直す
    /// （同じ位置は写した警告が先で、足した警告は `extra` の順）。書体と文字は写さない（読む段の報告にはない）。
    pub(crate) fn copy_in(&self, budget: &Budget<'_>, extra: &[Added<'_>]) -> Result<Report, Error> {
        let budget = budget_ref(budget);
        let added = extra.iter().fold(0usize, |n, (_, at)| n.saturating_add(at.len()));
        let warnings = self.warnings.len().saturating_add(added);
        let mut r = ReportBuilder::with_capacity(budget, warnings, self.unread.len(), self.store.len())?;
        r.warnings.append_slice(self.warnings.as_slice())?;
        // 1 つずつ足す（push が 1 つずつ払う）
        for &(kind, at) in extra {
            for &position in at {
                r.warnings.push(WarningEntry { position, kind, pad: [0; 6] })?;
            }
        }
        if added != 0 {
            stable_sort(budget, r.warnings.as_mut_slice(), |x, y| x.position < y.position)?;
        }
        r.unread.append_slice(self.unread.as_slice())?;
        r.store.append_slice(self.store.as_slice())?;
        let mut decoder: MVec<'_, u8> = MVec::with_capacity(budget, self.decoder.len())?;
        decoder.append_slice(self.decoder.as_slice())?;
        Ok(Report {
            warnings: r.warnings.freeze(),
            unread: r.unread.freeze(),
            store: r.store.freeze(),
            decoder: decoder.freeze(),
            fonts: Frozen::empty(),
            missing: Frozen::empty(),
        })
    }

    /// [`Report::copy_in`] の手間の上限（足す警告が `extra` 個まで。確保 4 回と写しと、足せば並べ直し）。
    pub(crate) fn copy_work(&self, extra: u64) -> u64 {
        let size = size_of::<WarningEntry>() as u64;
        let n = (self.warnings.len() as u64).saturating_add(extra);
        let w = cost::append(0, n, self.warnings.len() as u64, size).0;
        let u = cost::append(0, self.unread.len() as u64, self.unread.len() as u64, size_of::<UnreadEntry>() as u64).0;
        let s = cost::append(0, self.store.len() as u64, self.store.len() as u64, 1).0;
        let d = cost::append(0, self.decoder.len() as u64, self.decoder.len() as u64, 1).0;
        let add = if extra == 0 {
            0
        } else {
            extra
                .saturating_mul(cost::OP_STEP.saturating_add(cost::copy(size)))
                .saturating_add(cost::stable_sort(n, size))
        };
        cost::ALLOC_STEP
            .saturating_mul(4)
            .saturating_add(w)
            .saturating_add(u)
            .saturating_add(s)
            .saturating_add(d)
            .saturating_add(add)
    }

    /// [`Report::copy_in`] で足す警告 `extra` 個の持ち続ける量と、並べ直しの作業の領域（確保の山の増え）。
    pub(crate) fn extra_bytes(&self, extra: u64) -> (u64, u64) {
        let size = size_of::<WarningEntry>() as u64;
        let n = (self.warnings.len() as u64).saturating_add(extra);
        let sort = if extra == 0 { 0 } else { cost::stable_sort_bytes(n, size) };
        (extra.saturating_mul(size), sort)
    }
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// 報告を作る口。段の中で足し、終わりに [`ReportBuilder::finish`] で位置の順に並べて `Report` にする。容量は段が数えた
/// 量で最初に取る（伸ばさない）。
pub(crate) struct ReportBuilder<'b> {
    budget: &'b Budget<'b>,
    warnings: MVec<'b, WarningEntry>,
    unread: MVec<'b, UnreadEntry>,
    store: MVec<'b, u8>,
}

#[allow(dead_code, reason = "M1 の css・style・doc から警告と読まなかった参照を足す")]
impl<'b> ReportBuilder<'b> {
    /// 警告 `warnings` 個・読まなかった参照 `unread` 個・その href のバイト数 `store` の容量で作る。
    pub(crate) fn with_capacity(
        budget: &'b Budget<'b>,
        warnings: usize,
        unread: usize,
        store: usize,
    ) -> Result<Self, Error> {
        Ok(ReportBuilder {
            budget,
            warnings: MVec::with_capacity(budget, warnings)?,
            unread: MVec::with_capacity(budget, unread)?,
            store: MVec::with_capacity(budget, store)?,
        })
    }

    pub(crate) fn warn(&mut self, kind: WarningKind, position: Option<u64>) -> Result<(), Error> {
        full(self.budget, self.warnings.len(), self.warnings.capacity(), 1, size_of::<WarningEntry>())?;
        self.warnings.push(WarningEntry { position: position.unwrap_or(NO_POSITION), kind, pad: [0; 6] })
    }

    pub(crate) fn unread(&mut self, href: &[u8], position: u64) -> Result<(), Error> {
        full(self.budget, self.unread.len(), self.unread.capacity(), 1, size_of::<UnreadEntry>())?;
        full(self.budget, self.store.len(), self.store.capacity(), href.len(), 1)?;
        let start = self.store.len();
        self.store.append_slice(href)?;
        let end = self.store.len();
        let to_u32 = |x: usize| u32::try_from(x).map_err(|_| self.budget.too_large());
        self.unread.push(UnreadEntry { position, start: to_u32(start)?, end: to_u32(end)? })
    }

    /// 位置の順に並べて（同じ位置は足した順）報告にする。
    pub(crate) fn finish(mut self) -> Result<Report, Error> {
        stable_sort(self.budget, self.warnings.as_mut_slice(), |x, y| x.position < y.position)?;
        stable_sort(self.budget, self.unread.as_mut_slice(), |x, y| x.position < y.position)?;
        Ok(Report {
            warnings: self.warnings.freeze(),
            unread: self.unread.freeze(),
            store: self.store.freeze(),
            decoder: MVec::new(self.budget).freeze(),
            fonts: Frozen::empty(),
            missing: Frozen::empty(),
        })
    }
}

/// 数えた容量を超えて足そうとしたら誤り（見積もりの不具合。伸ばさない）。
fn full(budget: &Budget<'_>, len: usize, cap: usize, n: usize, size: usize) -> Result<(), Error> {
    if len.saturating_add(n) > cap {
        let need = (len.saturating_add(n) as u64).saturating_mul(size as u64);
        return Err(Error::limit(Resource::Memory, need, (cap as u64).saturating_mul(size as u64), budget.stage()));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
