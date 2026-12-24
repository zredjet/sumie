//! 番号を付ける表（[`Interner`]）と、それで引く覚え（[`Memo`]）。書体の選び・可変の座標・組版の値・輪郭の鍵など、「同じ中身に同じ番号」の
//! 要る所が分け合う。

use super::{MVec, Plain};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;

/// 並びの中の始まりと数。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KeySpan {
    at: u32,
    n: u32,
}

impl Plain for KeySpan {}

impl KeySpan {
    fn new(budget: &Budget<'_>, at: usize, end: usize) -> Result<KeySpan, Error> {
        let number = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        Ok(KeySpan { at: number(at)?, n: number(end.saturating_sub(at))? })
    }

    fn of<T>(self, all: &[T]) -> &[T] {
        let (Ok(at), Ok(n)) = (usize::try_from(self.at), usize::try_from(self.n)) else { return &[] };
        at.checked_add(n).and_then(|end| all.get(at..end)).unwrap_or(&[])
    }
}

/// 中身の同じ並び（鍵）に、同じ番号を付ける表（番号は初めて見た順）。
///
/// 鍵を「長さ、中身」の 32 ビットの語の列とみて、2 つの鍵が初めて違うビットで分ける 2 進の木で引く。足すだけで、どこもずらさない。
/// 根から葉までの分かれ目は、番号の数とも、鍵のビットの数とも比べて小さい方までしかない。
pub(crate) struct Interner<'b, T: Plain> {
    data: MVec<'b, T>,
    spans: MVec<'b, KeySpan>,
    forks: MVec<'b, Fork>,
    /// 根（鍵が 1 つもなければ使わない）
    root: u32,
}

/// 木の分かれ目：`word` 番目の語の `mask` のビット（1 つだけ）が 0 か 1 かで、`next` のどちらかへ進む。根から葉へ、後ろの語・下の
/// ビットに進むだけ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fork {
    word: u32,
    mask: u32,
    /// 進む先（[`LEAF`] の立つものは鍵の番号、ほかは分かれ目の番号）
    next: [u32; 2],
}

impl Plain for Fork {}

/// 葉（鍵の番号）の印。
const LEAF: u32 = 1 << 31;
/// 1 度に比べる要素の数。
const COMPARE_CHUNK: usize = 1 << 12;

impl Fork {
    /// 鍵 `key` が進む側。
    fn side<T: Plain>(&self, key: &[T]) -> usize
    where
        u32: From<T>,
    {
        usize::from(word(key, self.word) & self.mask != 0)
    }

    fn slot<T: Plain>(&mut self, key: &[T]) -> &mut u32
    where
        u32: From<T>,
    {
        let [zero, one] = &mut self.next;
        if word(key, self.word) & self.mask != 0 { one } else { zero }
    }
}

/// 鍵の `k` 番目の語（0 番目は長さ。終わりの後ろは 0）。
fn word<T: Plain>(key: &[T], k: u32) -> u32
where
    u32: From<T>,
{
    match k.checked_sub(1) {
        None => u32::try_from(key.len()).unwrap_or(u32::MAX),
        Some(k) => usize::try_from(k).ok().and_then(|k| key.get(k)).map_or(0, |&x| u32::from(x)),
    }
}

/// 2 つの鍵が初めて違う語とビット（塊ごとに、比べる前に払う）。
fn first_difference<T: Plain + Eq>(budget: &Budget<'_>, a: &[T], b: &[T]) -> Result<Option<(u32, u32)>, Error>
where
    u32: From<T>,
{
    budget.spend(1)?;
    let bit = |k: u32| (k, LEAF.checked_shr((word(a, k) ^ word(b, k)).leading_zeros()).unwrap_or(0));
    if a.len() != b.len() {
        return Ok(Some(bit(0)));
    }
    let mut k = 0usize;
    while k < a.len() {
        let end = k.saturating_add(COMPARE_CHUNK).min(a.len());
        budget.spend(end.saturating_sub(k) as u64)?;
        let (x, y) = (a.get(k..end).unwrap_or(&[]), b.get(k..end).unwrap_or(&[]));
        if x != y {
            let same = x.iter().zip(y).take_while(|(x, y)| x == y).count();
            let at = u32::try_from(k.saturating_add(same)).ok().and_then(|k| k.checked_add(1));
            return Ok(Some(bit(at.ok_or_else(|| budget.too_large())?)));
        }
        k = end;
    }
    Ok(None)
}

impl<'b, T: Plain + Eq> Interner<'b, T>
where
    u32: From<T>,
{
    pub(crate) fn new(budget: &'b Budget<'b>) -> Interner<'b, T> {
        Interner { data: MVec::new(budget), spans: MVec::new(budget), forks: MVec::new(budget), root: LEAF }
    }

    /// 番号を付けた鍵の数。
    pub(crate) fn len(&self) -> usize {
        self.spans.len()
    }

    fn fork(&self, at: u32) -> Option<&Fork> {
        usize::try_from(at).ok().and_then(|k| self.forks.get(k))
    }

    /// 番号 `no` の鍵。
    pub(crate) fn key(&self, no: u32) -> &[T] {
        let span = usize::try_from(no).ok().and_then(|k| self.spans.get(k));
        span.map_or(&[][..], |s| s.of(self.data.as_slice()))
    }

    /// `key` の番号と、初めて見たか。
    pub(crate) fn number(&mut self, key: &[T]) -> Result<(u32, bool), Error> {
        let budget = self.data.budget();
        let no = u32::try_from(self.spans.len()).ok().filter(|&n| n < LEAF).ok_or_else(|| budget.too_large())?;
        if no != 0 {
            // 同じ鍵があるなら、進んだ先の葉がそれ
            let mut at = self.root;
            while let Some(f) = self.fork(at) {
                budget.spend(cost::SEARCH_STEP)?;
                at = f.next.get(f.side(key)).copied().unwrap_or(LEAF);
            }
            let near = at ^ LEAF;
            let span = usize::try_from(near).ok().and_then(|k| self.spans.get(k));
            let known = span.map_or(&[][..], |s| s.of(self.data.as_slice()));
            let Some((word_no, mask)) = first_difference(budget, known, key)? else {
                return Ok((near, false));
            };
            // 葉までの道の、違うビットより手前の分かれ目の次に、新しい分かれ目を挟む
            let (mut at, mut before) = (self.root, None);
            while let Some(f) = self.fork(at)
                && (f.word < word_no || f.word == word_no && f.mask > mask)
            {
                budget.spend(cost::SEARCH_STEP)?;
                before = Some(at);
                at = f.next.get(f.side(key)).copied().unwrap_or(LEAF);
            }
            let new = u32::try_from(self.forks.len()).map_err(|_| budget.too_large())?;
            let mut fork = Fork { word: word_no, mask, next: [at; 2] };
            *fork.slot(key) = no | LEAF;
            self.forks.push(fork)?;
            match before.and_then(|b| usize::try_from(b).ok()).and_then(|b| self.forks.get_mut(b)) {
                Some(f) => *f.slot(key) = new,
                None => self.root = new,
            }
        }
        let at = self.data.len();
        self.data.append_slice(key)?;
        self.spans.push(KeySpan::new(budget, at, self.data.len())?)?;
        Ok((no, true))
    }
}

/// 覚え：鍵（語の並び。長さは鍵ごとに違ってよい）の答え。
pub(crate) struct Memo<'b, V: Plain> {
    keys: Interner<'b, u32>,
    /// 鍵の番号ごとの答え
    values: MVec<'b, V>,
}

impl<'b, V: Plain> Memo<'b, V> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Memo<'b, V> {
        Memo { keys: Interner::new(budget), values: MVec::new(budget) }
    }

    /// 覚えた答え。なければ鍵だけを足すので、答えを出したら、次に引く前に [`Memo::put`] で入れる。
    pub(crate) fn get(&mut self, key: &[u32]) -> Result<Option<V>, Error> {
        let (no, new) = self.keys.number(key)?;
        Ok(if new { None } else { usize::try_from(no).ok().and_then(|k| self.values.get(k)).copied() })
    }

    pub(crate) fn put(&mut self, value: V) -> Result<(), Error> {
        self.values.push(value)
    }
}

#[cfg(test)]
mod tests;
