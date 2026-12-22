//! 正準の分解と合成（UAX #15 の NFD・NFC。互換の分解はしない）と、結合の記号の並べ替え。
//!
//! 使い道は、書体にない合成済みの字を分解して探すこと（F）と、組む前の正規化（H）。H は字ごとに書体を見て分けたり戻したりするので、
//! 1 段の口（[`decompose_step`]・[`compose`]・[`canonical_order`]）を使う。文字列の全体の口（[`nfd`]・[`nfc`]）は同じ部品で作る。

use super::{find_packed, props, tables, unpack};
use crate::budget::{Budget, chunk_len};
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain, stable_sort};

// ハングルの音節は表でなく計算で分ける（Unicode の本文 §3.12 の決まった数）
const S_BASE: u32 = 0xac00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
/// 終わりの子音の 1 つ前（終わりの子音なしを 0 と数えるため）
const T_BASE: u32 = 0x11a7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
/// 音節の数（19 × 21 × 28）
const S_COUNT: u32 = 11172;

/// 正準の分解の長さの上限（ハングルは 3。`gen-unicode` が確かめる）。
pub(crate) const MAX_DECOMPOSED: usize = 4;

/// `c` の正準の分解を 1 段だけ：1 字か 2 字（分解がなければ `None`）。ハングルの LVT は（LV・T）、LV は（L・V）。2 つ目の字は、
/// それより分解しない（`gen-unicode` が確かめる）。手間は [`cost::UNICODE_DECOMPOSE`] を呼び手が払う。
pub(crate) fn decompose_step(c: char) -> Option<(char, Option<char>)> {
    let code = u32::from(c);
    if let Some(s) = code.checked_sub(S_BASE).filter(|&s| s < S_COUNT) {
        let t = s % T_COUNT;
        let (a, b) = if t != 0 {
            (code.saturating_sub(t), T_BASE.saturating_add(t))
        } else {
            let lv = s / T_COUNT;
            (L_BASE.saturating_add(lv / V_COUNT), V_BASE.saturating_add(lv % V_COUNT))
        };
        return Some((char::from_u32(a)?, Some(char::from_u32(b)?)));
    }
    if !props(c).decomposes() {
        return None;
    }
    let row = find_packed(&tables::DECOMPOSE, code.into(), 42)?;
    Some((unpack(row, 1)?, unpack(row, 0)))
}

/// 字 1 つの正準の分解（変わらなくなるまで。分解がなければその字だけ）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Decomposed {
    /// 後ろに詰めて置く
    chars: [char; MAX_DECOMPOSED],
    from: usize,
}

impl Decomposed {
    pub(crate) fn as_slice(&self) -> &[char] {
        self.chars.get(self.from..).unwrap_or(&[])
    }
}

/// `c` の正準の分解の全部（手間は [`cost::UNICODE_DECOMPOSE`] を呼び手が払う）。
pub(crate) fn decompose(c: char) -> Decomposed {
    let mut out = Decomposed { chars: ['\0'; MAX_DECOMPOSED], from: MAX_DECOMPOSED };
    let mut put = |c: char| {
        if let Some(at) = out.from.checked_sub(1)
            && let Some(slot) = out.chars.get_mut(at)
        {
            *slot = c;
            out.from = at;
        }
    };
    // 分解するのは 1 つ目の字だけなので、2 つ目を後ろから置いていく。長さの上限の回数で必ず終わる
    let mut first = c;
    for _ in 0..MAX_DECOMPOSED {
        match decompose_step(first) {
            None => break,
            Some((a, b)) => {
                if let Some(b) = b {
                    put(b);
                }
                first = a;
            }
        }
    }
    put(first);
    out
}

/// `a` と、それに続く `b` を合成した字（正準の合成。合成の除外の字は返さない）。手間は [`cost::UNICODE_COMPOSE`] を呼び手が払う。
pub(crate) fn compose(a: char, b: char) -> Option<char> {
    let (x, y) = (u32::from(a), u32::from(b));
    if let (Some(l), Some(v)) = (x.checked_sub(L_BASE), y.checked_sub(V_BASE))
        && l < L_COUNT
        && v < V_COUNT
    {
        let lv = l.saturating_mul(V_COUNT).saturating_add(v);
        return char::from_u32(S_BASE.saturating_add(lv.saturating_mul(T_COUNT)));
    }
    if let (Some(s), Some(t)) = (x.checked_sub(S_BASE), y.checked_sub(T_BASE))
        && s < S_COUNT
        && s % T_COUNT == 0
        && (1..T_COUNT).contains(&t)
    {
        return char::from_u32(x.saturating_add(t));
    }
    let key = (u64::from(x) << 21) | u64::from(y);
    unpack(find_packed(&tables::COMPOSE, key, 21)?, 0)
}

/// これより長い結合の記号の並びは、差し込みでなく併合で並べる（差し込みは 2 乗になる）。
pub(crate) const SHORT_RUN: usize = 8;

/// 結合の記号を正準の順に並べる：結合のクラス `ccc` が 0 でないものが続く並びごとに、クラスの小さい順に安定に並べ替える
/// （0 の字は動かさない）。手間は [`cost::unicode_order`] の内で、塊ごとに払う。`ccc` は 1 個につき 8 回まで（併合では段の数の 2 倍ほど）呼び、その分は
/// 払わない：覚えてある値を読むだけにする（表を引かない）。`T` は字と番号ほどの小さい型にする。
pub(crate) fn canonical_order<T: Plain>(budget: &Budget<'_>, s: &mut [T], ccc: impl Fn(&T) -> u8) -> Result<(), Error> {
    let chunk = chunk_len(cost::UNICODE_ORDER);
    let mut at = 0usize;
    // 今の並びの始まりと、並べ替えが要るか
    let (mut start, mut unsorted, mut last) = (0usize, false, 0u8);
    while at < s.len() {
        let to = at.saturating_add(chunk).min(s.len());
        budget.spend(cost::UNICODE_ORDER.saturating_mul(to.saturating_sub(at) as u64))?;
        while at < to {
            let k = s.get(at).map_or(0, &ccc);
            if k == 0 {
                if unsorted {
                    order_run(budget, s.get_mut(start..at).unwrap_or(&mut []), &ccc)?;
                }
                (start, unsorted) = (at.saturating_add(1), false);
            } else {
                unsorted |= k < last;
            }
            last = k;
            at = at.saturating_add(1);
        }
    }
    if unsorted {
        order_run(budget, s.get_mut(start..).unwrap_or(&mut []), &ccc)?;
    }
    Ok(())
}

/// クラスが 0 でない並び 1 つを並べる。
fn order_run<T: Plain>(budget: &Budget<'_>, run: &mut [T], ccc: &impl Fn(&T) -> u8) -> Result<(), Error> {
    if run.len() > SHORT_RUN {
        return stable_sort(budget, run, |a, b| ccc(a) < ccc(b));
    }
    for i in 1..run.len() {
        let mut j = i;
        while let Some(h) = j.checked_sub(1)
            && let Some([a, b]) = run.get_mut(h..=j)
            && ccc(b) < ccc(a)
        {
            core::mem::swap(a, b);
            j = h;
        }
    }
    Ok(())
}

/// 分解の途中の字：符号位置（下の 21 ビット）と結合のクラス（上の 8 ビット）。並べ替えと合成でクラスを引き直さない。
const CLASS_SHIFT: u32 = 24;

fn classed(c: char) -> u32 {
    (u32::from(props(c).ccc()) << CLASS_SHIFT) | u32::from(c)
}

fn class_of(x: u32) -> u8 {
    x.to_be_bytes()[0]
}

fn char_of(x: u32) -> char {
    char::from_u32(x & 0x1f_ffff).unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// 正準の分解と並べ替えまでを、クラスつきの字で。
fn decomposed<'b>(budget: &'b Budget<'b>, chars: impl Iterator<Item = char>) -> Result<MVec<'b, u32>, Error> {
    let mut v = MVec::new(budget);
    for c in chars {
        budget.spend(cost::UNICODE_DECOMPOSE)?;
        for &d in decompose(c).as_slice() {
            v.push(classed(d))?;
        }
    }
    canonical_order(budget, v.as_mut_slice(), |&x| class_of(x))?;
    Ok(v)
}

/// `chars` の NFD を、`out` の後ろに足す（`out` に前からある字とは並べ替えない）。手間と確保は [`cost::unicode_normalize`] の内
/// （`chars` が字を作る手間は呼び手が払う）。
pub(crate) fn nfd<'b>(
    budget: &'b Budget<'b>,
    chars: impl Iterator<Item = char>,
    out: &mut MVec<'b, char>,
) -> Result<(), Error> {
    let v = decomposed(budget, chars)?;
    for &x in v.as_slice() {
        out.push(char_of(x))?;
    }
    Ok(())
}

/// `chars` の NFC を、`out` の後ろに足す（`out` に前からある字とは合成しない）。手間と確保は [`cost::unicode_normalize`] の内
/// （`chars` が字を作る手間は呼び手が払う）。
pub(crate) fn nfc<'b>(
    budget: &'b Budget<'b>,
    chars: impl Iterator<Item = char>,
    out: &mut MVec<'b, char>,
) -> Result<(), Error> {
    let v = decomposed(budget, chars)?;
    // 最後の、クラスが 0 の字の位置（合成の相手）と、最後に置いた字のクラス
    let (mut starter, mut last) = (None, 0u8);
    for &x in v.as_slice() {
        budget.spend(cost::UNICODE_COMPOSE)?;
        let (c, class) = (char_of(x), class_of(x));
        if let Some(at) = starter
            && let Some(&s) = out.get(at)
        {
            // 間に字がないか、間の字のクラスがどれも 0 でなく小さい（並べたあとなので、最後の字だけを見ればよい）
            let open = out.len() == at.saturating_add(1) || last < class;
            if open
                && let Some(joined) = compose(s, c)
                && let Some(slot) = out.get_mut(at)
            {
                *slot = joined;
                continue;
            }
        }
        if class == 0 {
            starter = Some(out.len());
        }
        last = class;
        out.push(c)?;
    }
    Ok(())
}
