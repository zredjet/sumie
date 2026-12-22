//! フォントの集まり（architecture.md §3 の「フォント」。ADR-23・ADR-34 (2)(3)）。

use crate::budget::Budget;
use crate::cancel::Cancel;
use crate::error::{Error, Stage};
use crate::limits::FontLimits;
use crate::mem::{Frozen, FrozenShares, MVec, Plain};

/// フォントのファイルの中身：`Arc<dyn AsRef<[u8]> + Send + Sync>`（`Arc::new(Vec<u8>)` や、mmap を包んで `AsRef<[u8]>` を
/// 付けた型の `Arc`）。共有で受け、写さない。集まりを作ったあと中身が変わらないこと：変わると値の約束（D1）が外れる
/// （範囲は読むたびに確かめるので、変わっても panic はしない）。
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

/// フォントの集まり。作ったあと変わらない。何も借りない（`'static`・`Send + Sync`）ので、呼び手は 1 つを持っておいて、多くの
/// 文書で共有できる。
///
/// 並びは渡した順（代わりのフォントを集まりの順に探すので、順も値に効く。D1 の入力の組の 1 つ）。
pub struct FontSet {
    keys: Frozen<FontKey>,
    data: FrozenShares,
}

impl FontSet {
    /// 渡されたフォントを順に登録する。手間と確保を `limits` で数え、中止の印を見る。今は鍵とバイト列を持つだけで、
    /// 中の書体は読まず、書体の数の上限（`FontLimits::faces`）も見ない（M5 の単位 N の次の塊と F で読む）。
    pub fn new(sources: &[FontSource], limits: &FontLimits, cancel: &dyn Cancel) -> Result<FontSet, Error> {
        let budget = Budget::new(Stage::FontSet, limits.work, limits.index_bytes, cancel);
        let mut keys: MVec<'_, FontKey> = MVec::with_capacity(&budget, sources.len())?;
        for s in sources {
            keys.push(s.key)?;
        }
        let data = FrozenShares::of(&budget, sources, |s| &s.data)?;
        Ok(FontSet { keys: keys.freeze(), data })
    }

    /// フォントが 1 つもないか（今は渡されたファイルの数で見る。中の書体を読む塊から、登録した書体の数で見る）。
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// 集まりが持ち続ける量（渡されたバイト列そのものは含めない）。
    pub fn held_bytes(&self) -> u64 {
        self.keys.bytes().saturating_add(self.data.bytes())
    }
}

impl core::fmt::Debug for FontSet {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FontSet").field("sources", &self.data.len()).finish()
    }
}

#[cfg(test)]
mod tests;
