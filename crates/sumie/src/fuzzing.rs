//! ファズの対象と変異の試験の入り口（`#[doc(hidden)]`。公開の API ではなく、Kura は使わない）。
//!
//! 入力のバイト列で決めた操作で中の部品を動かし、不変の条件を確かめる。条件が崩れたら [`Check::Violation`] を返す
//! （ライブラリは panic しないので、ファズの対象と試験の側が落とす）。上限・中止で止まるのは正しい振る舞い。
//!
//! 操作ごとに、払った手間と確保の山を `cost` の式（見積もり）と照らす（見積もり ≥ 実際）。

use crate::budget::{Budget, CANCEL_INTERVAL};
use crate::cancel::{Always, Cancel, Never};
use crate::cost;
use crate::error::{Error, Resource, Stage};
use crate::math;
use crate::mem::{Frozen, MVec, Plain, SortedMap, SortedVec, lower_bound, stable_sort};

/// 確かめた結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// 条件を満たした
    Ok,
    /// 条件が崩れた（何が）
    Violation(&'static str),
}

/// [`mem_ops`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemOutcome {
    pub check: Check,
    /// 数えた確保の山（試験で、ヒープの実際の山と比べる）
    pub counted_peak: u64,
    /// 数えた確保の合計と回数（試験で、ヒープの確保の合計・回数と比べる）
    pub charged_total: u64,
    pub charges: u64,
    /// 払った手間
    pub work: u64,
    /// 上限で止まったか
    pub limited: bool,
    /// 中止で止まったか
    pub cancelled: bool,
}

/// 並べ替えの安定さを確かめる組（鍵と元の位置）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Keyed {
    key: u32,
    idx: u32,
}

impl Plain for Keyed {}

/// バイト列を (操作, 引数) の組として読む。
struct Ops<'a> {
    data: &'a [u8],
    at: usize,
}

impl Ops<'_> {
    fn next(&mut self) -> Option<(u8, u8)> {
        let op = *self.data.get(self.at)?;
        let arg = self.data.get(self.at.saturating_add(1)).copied().unwrap_or(0);
        self.at = self.at.saturating_add(2);
        Some((op, arg))
    }
}

/// 1 つの操作の前の勘定（払った手間・数えた量・山）。操作のあとに見積もり（手間・確保の増え）と照らす。
struct Before {
    work: u64,
    bytes: u64,
    peak: u64,
}

impl Before {
    fn of(b: &Budget<'_>) -> Before {
        Before { work: b.work(), bytes: b.bytes(), peak: b.peak() }
    }

    /// 払った手間 ≤ 見積もりの手間、山 ≤ max(前の山, 前の量 + 見積もりの増え)。
    fn within(&self, b: &Budget<'_>, est: (u64, u64)) -> bool {
        let spent = b.work().saturating_sub(self.work);
        let peak_bound = self.peak.max(self.bytes.saturating_add(est.1));
        spent <= est.0 && b.peak() <= peak_bound
    }
}

/// mem の入れ物（`MVec`・`SortedVec`・`SortedMap`・`stable_sort`）を動かす。最初の 2 バイトで手間と確保の上限を決める
/// （手間の上限のバイトの上の位が 1 なら、中止の印を立てたまま回して、中止の道を通す）。
pub fn mem_ops(data: &[u8]) -> MemOutcome {
    if data.first().is_some_and(|b| b & 0x80 != 0) { mem_ops_with(data, &Always) } else { mem_ops_with(data, &Never) }
}

/// [`mem_ops`] を、渡した中止の印で回す。
pub fn mem_ops_with(data: &[u8], cancel: &dyn Cancel) -> MemOutcome {
    let b0 = data.first().copied().unwrap_or(0) & 0x7f;
    let b1 = data.get(1).copied().unwrap_or(0);
    let work_limit = 1u64.checked_shl(u32::from(b0 % 24).saturating_add(4)).unwrap_or(u64::MAX);
    let bytes_limit = 1u64.checked_shl(u32::from(b1 % 20).saturating_add(6)).unwrap_or(u64::MAX);
    let budget = Budget::new(Stage::Build, work_limit, bytes_limit, cancel);
    let r = run_mem_ops(&budget, data.get(2..).unwrap_or(&[]), bytes_limit);
    let (check, limited, cancelled) = match r {
        Ok(c) => (c, false, false),
        Err(Error::Limit(l)) => {
            // 断るのは上限を超えるとき（Work・Memory）か、確保器が断ったとき（Allocator。環境に依る）だけ
            let ok = (l.needed > l.allowed && matches!(l.resource, Resource::Work | Resource::Memory))
                || l.resource == Resource::Allocator;
            (if ok { Check::Ok } else { Check::Violation("Limit の needed が allowed を超えていない") }, true, false)
        }
        Err(Error::Cancelled) => (Check::Ok, false, true),
        Err(_) => (Check::Violation("Limit・Cancelled でない誤り"), true, false),
    };
    // すべて捨てたら、数えた量は 0 に戻る（Drop で返し忘れがない・二重に返さない）
    let check = if check != Check::Ok {
        check
    } else if budget.over_released() {
        Check::Violation("数えた量より多く返した（二重に返した）")
    } else if budget.bytes() != 0 {
        Check::Violation("捨てたあとも数えた量が残る")
    } else if budget.max_spend() >= CANCEL_INTERVAL {
        Check::Violation("1 回の spend が CANCEL_INTERVAL 以上（中止の速さの約束が崩れる）")
    } else {
        check
    };
    let (charged_total, charges) = budget.charged();
    MemOutcome { check, counted_peak: budget.peak(), charged_total, charges, work: budget.work(), limited, cancelled }
}

fn run_mem_ops(budget: &Budget<'_>, data: &[u8], bytes_limit: u64) -> Result<Check, Error> {
    // 先頭のバイトで、まとめて取るか空から伸ばすかを選ぶ
    let pre = usize::from(data.first().copied().unwrap_or(0) % 8);
    let mut v: MVec<'_, u32> = MVec::new(budget);
    let mut sv: SortedVec<'_, u16> =
        if pre % 2 == 0 { SortedVec::new(budget) } else { SortedVec::with_capacity(budget, pre)? };
    let mut m: SortedMap<'_, u16, u32> =
        if pre < 4 { SortedMap::new(budget) } else { SortedMap::with_capacity(budget, pre)? };
    let mut ops = Ops { data, at: 0 };
    let mut serial = 0u32;
    let s4 = size_of::<u32>() as u64;
    let s2 = size_of::<u16>() as u64;
    while let Some((op, arg)) = ops.next() {
        serial = serial.wrapping_add(1);
        let before = Before::of(budget);
        let (len, cap) = (v.len() as u64, v.capacity() as u64);
        let est = match op % 12 {
            0 => {
                v.push(u32::from(arg))?;
                cost::append(len, cap, 1, s4)
            }
            1 => {
                let src = [u32::from(arg); 16];
                let k = usize::from(arg % 17);
                v.append_slice(src.get(..k).unwrap_or(&[]))?;
                cost::append(len, cap, k as u64, s4)
            }
            2 => {
                // 上の位が立っていれば 2 の冪（塊の境目を越える大きさまで。上限は bytes_limit が抑える）
                let n = if arg & 0x80 != 0 {
                    1usize.checked_shl(u32::from(arg % 22)).unwrap_or(0)
                } else {
                    usize::from(arg).saturating_mul(4)
                };
                v.resize_to(n, 7)?;
                cost::resize(len, cap, n as u64, s4)
            }
            3 => {
                let last = v.last().copied();
                if v.pop() != last {
                    return Ok(Check::Violation("MVec::pop が last と違う"));
                }
                (0, 0)
            }
            4 => {
                if arg < 8 {
                    v.clear();
                } else {
                    v.truncate(usize::from(arg));
                }
                (0, 0)
            }
            5 => {
                let x = u16::from(arg).saturating_mul(3) % 50;
                let est = cost::sorted_insert(sv.len() as u64, sv.capacity() as u64, s2);
                let at = sv.insert(x)?;
                if sv.as_slice().get(at) != Some(&x) {
                    return Ok(Check::Violation("SortedVec::insert の位置が違う"));
                }
                est
            }
            6 => {
                let k = u16::from(arg % 32);
                let est = cost::map_insert(m.len() as u64, m.capacity() as u64, s2, s4);
                let first = m.get(&k)?.copied();
                let before = Before::of(budget);
                let inserted = m.insert_first(k, serial)?;
                if !before.within(budget, est) {
                    return Ok(Check::Violation("SortedMap::insert_first が見積もりを超えた"));
                }
                if inserted == first.is_some() {
                    return Ok(Check::Violation("insert_first の真偽が違う"));
                }
                if m.get(&k)?.copied() != Some(first.unwrap_or(serial)) {
                    return Ok(Check::Violation("insert_first が先の値を残さない"));
                }
                (u64::MAX, u64::MAX)
            }
            7 => {
                if let Some(c) = sort_check(budget, &v, arg)? {
                    return Ok(c);
                }
                (u64::MAX, u64::MAX)
            }
            8 => {
                // 書き換え
                let i = usize::from(arg).checked_rem(v.len()).unwrap_or(0);
                if let Some(x) = v.get_mut(i) {
                    *x = x.wrapping_add(1);
                }
                (0, 0)
            }
            9 => {
                // 探す（lower_bound は最初の等しい位置）
                let x = u16::from(arg).saturating_mul(3) % 50;
                let found = sv.find(&x)?;
                // 線形の走査（最初の等しい位置）と、lower_bound（最初の x 以上の位置）と照らす
                let want = sv.as_slice().iter().position(|y| *y == x);
                let lb = lower_bound(sv.as_slice(), |y| *y < x);
                let first_ge = sv.as_slice().iter().position(|y| *y >= x).unwrap_or(sv.len());
                if found != want || lb != first_ge {
                    return Ok(Check::Violation("SortedVec::find・lower_bound が最初の位置でない"));
                }
                let est = cost::sorted_insert(sv.len() as u64, sv.capacity() as u64, s2);
                let before = Before::of(budget);
                if sv.insert_unique(x)? == found.is_some() {
                    return Ok(Check::Violation("insert_unique の真偽が違う"));
                }
                if !before.within(budget, est) {
                    return Ok(Check::Violation("insert_unique が見積もりを超えた"));
                }
                (u64::MAX, u64::MAX)
            }
            10 => {
                let k = u16::from(arg % 32);
                let had = m.get(&k)?.is_some();
                let est = cost::map_insert(m.len() as u64, m.capacity() as u64, s2, s4);
                let before = Before::of(budget);
                if m.insert_or_replace(k, serial)? != had || !before.within(budget, est) {
                    return Ok(Check::Violation("insert_or_replace が置き換えないか、見積もりを超えた"));
                }
                if m.get(&k)?.copied() != Some(serial) {
                    return Ok(Check::Violation("insert_or_replace のあとの値が違う"));
                }
                (u64::MAX, u64::MAX)
            }
            _ => {
                let at = usize::from(arg).checked_rem(v.len().saturating_add(1)).unwrap_or(0);
                v.insert(at, u32::from(arg))?;
                if v.get(at) != Some(&u32::from(arg)) {
                    return Ok(Check::Violation("MVec::insert の位置が違う"));
                }
                cost::insert(len, cap, at as u64, s4)
            }
        };
        if !before.within(budget, est) {
            return Ok(Check::Violation("操作の手間か確保の山が cost の式（見積もり）を超えた"));
        }
        // 不変の条件
        if budget.bytes() > bytes_limit {
            return Ok(Check::Violation("数えた量が上限を超えた"));
        }
        if v.len() > v.capacity() || v.counted_bytes() > budget.bytes() || v.is_empty() != v.last().is_none() {
            return Ok(Check::Violation("MVec の容量・数えた量が合わない"));
        }
        if !sorted_by(sv.as_slice(), |a, b| a <= b) {
            return Ok(Check::Violation("SortedVec が並んでいない"));
        }
        if sv.is_empty() != sv.as_slice().is_empty()
            || sv.len() != sv.as_slice().len()
            || m.is_empty() != m.keys().is_empty()
            || m.len() != m.keys().len()
        {
            return Ok(Check::Violation("is_empty と len が合わない"));
        }
        if !sorted_by(m.keys(), |a, b| a < b) || m.keys().len() != m.values().len() {
            return Ok(Check::Violation("SortedMap の鍵が狭義に並んでいない"));
        }
    }
    // 凍らせたものは Budget から切り離される（数えた量は持ち続ける量として Frozen に移る）
    let held = v.counted_bytes();
    let len = v.len();
    let frozen = v.freeze();
    if frozen.bytes() != held
        || frozen.len() != len
        || frozen.is_empty() != (len == 0)
        || frozen.as_slice().len() != len
    {
        return Ok(Check::Violation("Frozen の量が数えた量と違う"));
    }
    let empty: Frozen<u8> = Frozen::empty();
    if !empty.is_empty() || empty.bytes() != 0 {
        return Ok(Check::Violation("Frozen::empty が空でない"));
    }
    // 凍らせた分は段の勘定に残るので、ここで返して「すべて捨てたら 0」を確かめる
    budget.release(held);
    drop(frozen);
    Ok(Check::Ok)
}

fn sorted_by<T>(s: &[T], ok: impl Fn(&T, &T) -> bool) -> bool {
    s.iter().zip(s.iter().skip(1)).all(|(a, b)| ok(a, b))
}

/// `v` の値を鍵（下の数ビットを落とす）で安定に並べ、並びと安定さと、手間 ≤ 見積もりを確かめる。
fn sort_check(budget: &Budget<'_>, v: &MVec<'_, u32>, shift: u8) -> Result<Option<Check>, Error> {
    let n = v.len() as u64;
    let size = size_of::<Keyed>() as u64;
    // 組を作る：まとめて取る 1 回の確保と、n 回の push（伸ばさない）
    let build = Before::of(budget);
    let mut keyed: MVec<'_, Keyed> = MVec::with_capacity(v.budget(), v.len())?;
    for (i, x) in v.as_slice().iter().enumerate() {
        keyed.push(Keyed {
            key: x.checked_shr(u32::from(shift % 8)).unwrap_or(0),
            idx: u32::try_from(i).unwrap_or(u32::MAX),
        })?;
    }
    let alloc = if n > 0 { cost::ALLOC_STEP } else { 0 };
    let build_est = (alloc.saturating_add(n.saturating_mul(cost::append(0, 1, 1, size).0)), n.saturating_mul(size));
    if !build.within(budget, build_est) {
        return Ok(Some(Check::Violation("組を作る手間か確保が見積もりを超えた")));
    }
    let before = Before::of(budget);
    stable_sort(budget, keyed.as_mut_slice(), |a, b| a.key < b.key)?;
    // 作業の領域の確保（1 回）と、写し・併合の手間
    let est = (cost::stable_sort(n, size), cost::stable_sort_bytes(n, size));
    if !before.within(budget, est) {
        return Ok(Some(Check::Violation("stable_sort の手間か確保が見積もりを超えた")));
    }
    let ok = sorted_by(keyed.as_slice(), |a, b| a.key < b.key || (a.key == b.key && a.idx < b.idx));
    Ok(if ok { None } else { Some(Check::Violation("stable_sort が並ばないか、安定でない")) })
}

/// math の max・min・clamp・powi の性質を、入力のバイト列から作った `f64` で確かめる（超越関数は panic しないことだけ。
/// 値はダイジェストで照らす）。
pub fn math_ops(data: &[u8]) -> Check {
    let mut at = 0usize;
    let mut next = || -> Option<f64> {
        let b = data.get(at..at.saturating_add(8))?;
        at = at.saturating_add(8);
        let mut a = [0u8; 8];
        for (d, s) in a.iter_mut().zip(b) {
            *d = *s;
        }
        Some(f64::from_bits(u64::from_le_bytes(a)))
    };
    while let (Some(a), Some(b), Some(c)) = (next(), next(), next()) {
        let mx = math::max(a, b);
        let mn = math::min(a, b);
        if !a.is_nan() && !b.is_nan() {
            if mx < a || mx < b || mn > a || mn > b {
                return Check::Violation("max・min が順を守らない");
            }
            if (mx.to_bits() != a.to_bits() && mx.to_bits() != b.to_bits())
                || (mn.to_bits() != a.to_bits() && mn.to_bits() != b.to_bits())
            {
                return Check::Violation("max・min がどちらでもない");
            }
            // ±0：max は +0 を、min は -0 を選ぶ
            if a == 0.0 && b == 0.0 && (a.is_sign_positive() || b.is_sign_positive()) && mx.is_sign_negative() {
                return Check::Violation("max(±0) が +0 でない");
            }
            if a == 0.0 && b == 0.0 && (a.is_sign_negative() || b.is_sign_negative()) && mn.is_sign_positive() {
                return Check::Violation("min(±0) が -0 でない");
            }
        } else {
            // NaN は捨てる（片方が NaN ならもう片方）
            let want = if a.is_nan() { b } else { a };
            if (!want.is_nan() && (mx.to_bits() != want.to_bits() || mn.to_bits() != want.to_bits()))
                || (want.is_nan() && (!mx.is_nan() || !mn.is_nan()))
            {
                return Check::Violation("max・min が NaN を捨てない");
            }
        }
        let (lo, hi) = (math::min(b, c), math::max(b, c));
        let cl = math::clamp(a, lo, hi);
        if !a.is_nan() && !lo.is_nan() && !hi.is_nan() && (cl < lo || cl > hi) {
            return Check::Violation("clamp が範囲の外");
        }
        let n = i32::from(c.to_bits() as i8);
        let p = math::powi(a, n);
        if n == 0 && p != 1.0 {
            return Check::Violation("powi(x, 0) が 1 でない");
        }
        // 小さな冪は掛ける順の決まった式と同じビット（x^2 = x·x、x^3 = x·(x·x)、負は逆数）
        let small = match n {
            1 => Some(a),
            2 => Some(a * a),
            3 => Some(a * (a * a)),
            -1 => Some(1.0 / a),
            -2 => Some(1.0 / (a * a)),
            _ => None,
        };
        if let Some(want) = small
            && !(want.is_nan() && p.is_nan())
            && want.to_bits() != p.to_bits()
        {
            return Check::Violation("powi の小さな冪が決めた掛ける順と違う");
        }
        // 超越関数は panic しないこと（値はダイジェストで照らす）。呼び出しを消されないように black_box で包む
        std::hint::black_box((math::sin(a), math::atan2(a, b), math::pow(a, b), math::hypot(a, b), math::ln(a)));
        std::hint::black_box((math::cbrt(a), math::cos(b), math::tan(b), math::asin(b), math::acos(b)));
        std::hint::black_box((math::atan(b), math::exp(b), math::exp2(b), math::log2(c), math::log10(c)));
        std::hint::black_box((math::sinh(c), math::cosh(c), math::tanh(c), math::DEG_TO_RAD, math::RAD_TO_DEG));
    }
    Check::Ok
}

/// [`xml_parse`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlOutcome {
    pub check: Check,
    /// 読めたか（誤りなら None）
    pub nodes: Option<u64>,
    /// 誤り（読めなかったとき）
    pub error: Option<Error>,
    /// 数える段と作る段の手間・確保の山（作る段は数える段の見積もり以下のはず）
    pub count_work: u64,
    pub count_peak: u64,
    pub build_work: u64,
    pub build_estimate: u64,
    pub build_peak: u64,
    pub build_peak_estimate: u64,
}

/// XML の段（数える段と作る段）を通し、作る段が見積もり（数える段の結果）を超えないこと・節の鎖が正しいことを確かめる。
pub fn xml_parse(data: &[u8]) -> XmlOutcome {
    xml_parse_with(data, &crate::limits::Limits::DEFAULT)
}

/// [`xml_parse`] の上限を変えたもの（試験で深さ・節の数の上限を広げる）。
pub fn xml_parse_with(data: &[u8], limits: &crate::limits::Limits) -> XmlOutcome {
    xml_parse_cancel(data, limits, &Never)
}

/// [`xml_parse_with`] に中止の印を渡すもの（中止の試験。両方の段で同じ印を見る）。
pub fn xml_parse_cancel(data: &[u8], limits: &crate::limits::Limits, cancel: &dyn Cancel) -> XmlOutcome {
    let mut out = XmlOutcome {
        check: Check::Ok,
        nodes: None,
        error: None,
        count_work: 0,
        count_peak: 0,
        build_work: 0,
        build_estimate: 0,
        build_peak: 0,
        build_peak_estimate: 0,
    };
    // 数える段は読む段の上限で払う（読む段の道の頭。ADR-70）
    let est_budget = Budget::new(Stage::Parse, limits.parse_work, limits.parse_bytes, cancel);
    let counts = match crate::xml::count(data, limits, &est_budget, Stage::Parse) {
        Ok(c) => c,
        Err(e) => {
            out.error = Some(e);
            out.count_work = est_budget.work();
            out.count_peak = est_budget.peak();
            // 誤りで止まった道でも、1 回の払いが中止を見る間隔を超えない
            if est_budget.over_released() || est_budget.max_spend() >= CANCEL_INTERVAL {
                out.check = Check::Violation("数える段の勘定が崩れた（誤りの道）");
            }
            return out;
        }
    };
    out.count_work = est_budget.work();
    out.count_peak = est_budget.peak();
    if est_budget.over_released() || est_budget.max_spend() >= CANCEL_INTERVAL {
        out.check = Check::Violation("数える段の勘定が崩れた");
        return out;
    }
    let (work, peak) = (counts.build_work(), counts.build_peak());
    out.build_estimate = work;
    out.build_peak_estimate = peak;
    let budget = Budget::new(Stage::Parse, work, peak, cancel);
    let doc = match crate::xml::build(data, &counts, limits, &budget, Stage::Parse) {
        Ok(d) => d,
        Err(Error::Cancelled) => {
            out.error = Some(Error::Cancelled);
            out.build_work = budget.work();
            if budget.over_released() || budget.max_spend() >= CANCEL_INTERVAL {
                out.check = Check::Violation("作る段の勘定が崩れた（中止の道）");
            }
            return out;
        }
        Err(e) => {
            out.error = Some(e);
            // 数える段が通ったのに作る段が上限で止まるのは見積もりの不具合
            if matches!(e, Error::Limit(l) if l.resource == Resource::Work || l.resource == Resource::Memory) {
                out.check = Check::Violation("作る段が数える段の見積もりを超えた");
            } else {
                out.check = Check::Violation("数える段が通ったのに作る段が誤りになった");
            }
            return out;
        }
    };
    out.build_work = budget.work();
    out.build_peak = budget.peak();
    out.nodes = Some(doc.nodes.len() as u64);
    if doc.nodes.len() as u64 != counts.nodes
        || doc.attrs.len() as u64 != counts.attrs
        || doc.store.len() as u64 != counts.store
    {
        out.check = Check::Violation("作った量が数えた量と違う");
        return out;
    }
    if budget.over_released() || budget.max_spend() >= CANCEL_INTERVAL {
        out.check = Check::Violation("作る段の勘定が崩れた");
        return out;
    }
    // 節の鎖：子の親は自分、兄弟の親は同じ、番号は行きがけの順（子と兄弟は自分より後ろ）
    let nodes = doc.nodes.as_slice();
    for (i, n) in nodes.iter().enumerate() {
        let i = i as u32;
        for (next, want_parent) in [(n.first_child, i), (n.next_sibling, n.parent)] {
            if next == crate::xml::NONE {
                continue;
            }
            match nodes.get(next as usize) {
                Some(c) if next > i && c.parent == want_parent => {}
                _ => {
                    out.check = Check::Violation("節の鎖が崩れた");
                    return out;
                }
            }
        }
        if n.kind == crate::xml::KIND_ELEMENT && doc.attrs_of(n).len() != n.attrs.len() {
            out.check = Check::Violation("属性の範囲が外れた");
            return out;
        }
    }
    out
}

/// [`xml_tree`] が知らせる節。名前空間は種類の名前（`svg`・`xlink`・`xml`・空・`other`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeItem<'a> {
    /// 要素（深さは根の要素が 0）
    Element { depth: u32, ns: &'static str, local: &'a [u8] },
    /// 直前の要素の属性（名前空間の宣言は知らせない）
    Attr { ns: &'static str, local: &'a [u8], value: &'a [u8] },
    /// 文字（親の深さ）
    Text { depth: u32, text: &'a [u8] },
}

fn ns_name(ns: u8) -> &'static str {
    match ns {
        crate::xml::NS_NONE => "",
        crate::xml::NS_SVG => "svg",
        crate::xml::NS_XLINK => "xlink",
        crate::xml::NS_XML => "xml",
        crate::xml::NS_XMLNS => "xmlns",
        _ => "other",
    }
}

/// 入力を読み（[`xml_parse`] と同じ上限）、木を行きがけの順に `f` に知らせる（照らしの道具が roxmltree の木と比べる）。
/// 読めなければ偽。
pub fn xml_tree(data: &[u8], f: &mut dyn FnMut(TreeItem<'_>)) -> bool {
    let limits = crate::limits::Limits::DEFAULT;
    let budget = Budget::new(Stage::Parse, limits.parse_work, limits.parse_bytes, &Never);
    let Ok(counts) = crate::xml::count(data, &limits, &budget, Stage::Parse) else { return false };
    let Ok(doc) = crate::xml::build(data, &counts, &limits, &budget, Stage::Parse) else { return false };
    let nodes = doc.nodes.as_slice();
    // 深さ（親は子より前）
    let budget2 = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let mut depth: MVec<'_, u32> = MVec::new(&budget2);
    for n in nodes {
        let d = if n.parent == crate::xml::NONE {
            0
        } else {
            depth.get(n.parent as usize).copied().unwrap_or(0).saturating_add(1)
        };
        if depth.push(d).is_err() {
            return false;
        }
    }
    for (i, n) in nodes.iter().enumerate() {
        let d = depth.get(i).copied().unwrap_or(0);
        if n.kind == crate::xml::KIND_ELEMENT {
            // 名前空間のない根の svg の文書で SVG にした要素は、XML の名前空間としてはなし（ADR-78 (2)）
            let ns = if n.flags & crate::xml::FLAG_IMPLIED_SVG != 0 { crate::xml::NS_NONE } else { n.ns };
            f(TreeItem::Element { depth: d, ns: ns_name(ns), local: n.local.of(data) });
            for a in doc.attrs_of(n) {
                if a.ns == crate::xml::NS_XMLNS {
                    continue;
                }
                f(TreeItem::Attr { ns: ns_name(a.ns), local: a.local.of(data), value: doc.value(data, a) });
            }
        } else {
            f(TreeItem::Text { depth: d.saturating_sub(1), text: doc.text(data, n) });
        }
    }
    true
}

/// DTD の内部のサブセットを `data` にして、実体を本文と属性から参照する文書を [`xml_parse`] に通す（ファズの `dtd` の対象）。
pub fn dtd_parse(data: &[u8]) -> XmlOutcome {
    // 先頭の 1 バイトで、参照する実体の名前を選ぶ（英小文字ならそのまま、ほかは a〜p に写す）
    let first = data.first().copied().unwrap_or(b'a');
    let name = if first.is_ascii_lowercase() {
        first
    } else {
        b"abcdefghijklmnop".get(usize::from(first % 16)).copied().unwrap_or(b'a')
    };
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let mut doc: MVec<'_, u8> = MVec::new(&budget);
    let parts: [&[u8]; 3] =
        [b"<!DOCTYPE svg [", data.get(1..).unwrap_or(&[]), b"]><svg xmlns=\"http://www.w3.org/2000/svg\" a=\"&"];
    for p in parts {
        if doc.append_slice(p).is_err() {
            return xml_parse(&[]);
        }
    }
    let tail = [name, b';', b'"', b'>', b'&', name, b';', b'<', b'/', b's', b'v', b'g', b'>'];
    if doc.append_slice(&tail).is_err() {
        return xml_parse(&[]);
    }
    xml_parse(doc.as_slice())
}

/// 入力を CSS として、決まった文書の `<style>` に入れて読む段の全体に通す（ファズの `css` の対象。確かめることは
/// [`document_parse`] と同じ）。文書には、型・id・class・言語・名前空間・リンク・空の要素・深い入れ子を置く。
/// あわせて、入力を規則の並びに読んで文書に照らし、鍵の索引を使う照合と使わない照合が同じ（要素, 規則, 詳細度）の並びを
/// 返すことを確かめる（ADR-75 (1)。CSS の 3 回目のレビュー）。
pub fn css_parse(data: &[u8]) -> DocOutcome {
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let mut doc: MVec<'_, u8> = MVec::new(&budget);
    for p in [CSS_HEAD, data, CSS_TAIL] {
        if doc.append_slice(p).is_err() {
            return document_parse(&[]);
        }
    }
    let mut out = document_parse(doc.as_slice());
    if out.check == Check::Ok && !index_matches_unindexed(doc.as_slice(), data) {
        out.check = Check::Violation("鍵の索引の照合が、索引を使わない照合と違う");
    }
    out
}

/// 照合の知らせの並びの要約（数と、順に混ぜた 64 ビット）。
struct MatchDigest {
    n: u64,
    h: u64,
}

impl MatchDigest {
    fn mix(&mut self, v: u64) {
        self.n = self.n.wrapping_add(1);
        self.h = (self.h ^ v).wrapping_mul(0x0000_0100_0000_01B3).rotate_left(17);
    }
}

impl crate::css::matcher::MatchSink for MatchDigest {
    fn element(&mut self, node: u32) -> Result<(), Error> {
        self.mix(u64::from(node) | (1 << 40));
        Ok(())
    }

    fn rule(&mut self, rule: u32, spec: u32) -> Result<(), Error> {
        self.mix(u64::from(rule) | (u64::from(spec) << 32));
        Ok(())
    }
}

/// 文書 `svg` に CSS `css` を、索引を使う照合と使わない照合で当て、同じ並びか（読めない・誤りなら真）。
fn index_matches_unindexed(svg: &[u8], css: &[u8]) -> bool {
    use crate::css::matcher::{match_rules, match_rules_unindexed};
    let budget = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let limits = crate::limits::Limits::DEFAULT;
    let Ok(counts) = crate::xml::count(svg, &limits, &budget, Stage::Parse) else { return true };
    let Ok(doc) = crate::xml::build(svg, &counts, &limits, &budget, Stage::Parse) else { return true };
    let mut sb = crate::css::sheet::SheetBuilder::new(&budget);
    if sb.add(css, None, 0).is_err() {
        return true;
    }
    let Ok(sheet) = sb.finish() else { return true };
    let mut active: MVec<'_, u8> = MVec::new(&budget);
    if active.resize_to(sheet.rules.len(), 1).is_err() {
        return true;
    }
    let mut a = MatchDigest { n: 0, h: 0 };
    let mut b = MatchDigest { n: 0, h: 0 };
    let ra = match_rules(&doc, svg, &sheet, active.as_slice(), &budget, &mut a);
    let rb = match_rules_unindexed(&doc, svg, &sheet, active.as_slice(), &budget, &mut b);
    match (ra, rb) {
        (Ok(()), Ok(())) => a.n == b.n && a.h == b.h,
        _ => true,
    }
}

/// [`css_parse`] の文書の頭（CSS の前）。
pub const CSS_HEAD: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:x=\"urn:x\" xmlns:xl=\"http://www.w3.org/1999/xlink\" width=\"120\" height=\"80\" xml:lang=\"en-US\"><style><![CDATA[";
/// [`css_parse`] の文書の終わり（CSS のあと）。
pub const CSS_TAIL: &[u8] = b"]]></style><g id=\"g\" class=\"a b\" fill=\"red\"><rect id=\"r\" class=\"c\" width=\"5\" height=\"5\" style=\"stroke: blue\"/><x:q id=\"q\"/><circle r=\"1\" lang=\"fr\"/><g><g><path d=\"M0 0\"/></g></g><a xl:href=\"#r\"><text>t<tspan class=\"a\">u</tspan></text></a><g/></g></svg>";

/// 値の読みの口（style の値の確かめ・文字だけに効く値の読み（`style::text`）・values の読み・`@media`・`@supports`・`filter` の url と関数の並び・filter のプリミティブの
/// 数の属性（`values::svgnum`））を通す（ファズの `values` の対象）。頭の 1 バイトで
/// プロパティ（下の 7 ビット。0x7F なら次の 1 バイトを足して 127 番より後ろも選ぶ）と、属性か（上の 1 ビット）を選び、残りを
/// 値の字句にする（正しい UTF-8 でなければ何もしない）。
/// 1 回の払いが中止の間隔を超えないこと・同じ入力で同じ結果になること・手間が字句の長さにおおよそ比例することを確かめる。
pub fn values_parse(data: &[u8]) -> Check {
    use crate::style::cond::{Env, media, supports};
    use crate::style::props::{PROPS, TEXT_PROPS, prop};
    use crate::style::valid::{Ctx, font_parts, valid, wide};
    let Some((&head, text)) = data.split_first() else { return Check::Ok };
    let (index, text) = match (head & 0x7F, text.split_first()) {
        (0x7F, Some((&more, rest))) => (0x7Fusize.saturating_add(usize::from(more)), rest),
        (low, _) => (usize::from(low), text),
    };
    if core::str::from_utf8(text).is_err() {
        return Check::Ok;
    }
    let range = crate::xml::lex::Span::new(0, text.len());
    let index = index.checked_rem(PROPS.len().saturating_add(TEXT_PROPS.len())).unwrap_or(0);
    let Some(p) = u16::try_from(index).ok().and_then(prop) else { return Check::Ok };
    let attr = head & 0x80 != 0;
    // f32 の口で |x| > 3.4e38 に読めた数があるか（f32 の積みは、正しく丸めると f32 の外にあふれる数を f32::MAX に読むことがある：
    // f64 の口が壊れた値とするのはそのときだけ。tests/mutate.rs と同じ。E1a の 1 回目のレビュー）
    let big = |x: f64| x.abs() > 3.4e38;
    let run = |viewport: bool| -> Result<([bool; 21], u32), Error> {
        let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
        let cx = Ctx { attr, unitless: attr || p.unitless, numbers: attr || p.unitless, viewport };
        let env = Env {
            color_scheme: crate::style::ColorScheme::Light,
            size: viewport.then_some((100.0, 50.0)),
            font_size: 12.0,
        };
        let out = [
            wide(text, range, &b)?.is_some(),
            valid(p.kind, text, range, cx, &b)?,
            values_at(text, range, &b).paint()?.is_some(),
            values_at(text, range, &b).length(attr)?.is_some(),
            crate::values::transform_attr(text, range, &b)?.is_some(),
            crate::values::transform_css_valid(text, range, viewport, &b)?,
            crate::values::view_box(text, range, &b)?.is_some(),
            crate::values::aspect(text, range, &b)?.is_some(),
            font_parts(text, range, cx, &b)?.is_some(),
            media(text, range, &env, &b)?,
            supports(text, range, crate::css::select::NsTable::EMPTY, &b)? == crate::style::cond::Tri::True,
            values_at(text, range, &b).color()?.is_some(),
            crate::values::filter::filter_list(
                text,
                range,
                crate::values::filter::FilterCx { attr, viewport },
                crate::values::MathAt::shape(viewport, false),
                &b,
                &mut |_| Ok(()),
            )?
            .is_some(),
            crate::values::svgnum::number(text, range, &b)?.is_some(),
            crate::values::svgnum::number_pair(text, range, &b)?.is_some(),
            crate::values::svgnum::integer(text, range, &b)?.is_some(),
            crate::values::svgnum::integer_pair(text, range, &b)?.is_some(),
            crate::values::svgnum::number_list(text, range, &b, &mut |_| Ok(()))?.is_some(),
            crate::values::svgnum::number_f32(text, range, &b)?.is_some(),
            crate::values::svgnum::number_list_f32(text, range, &b, &mut |_| Ok(()))?.is_some(),
            crate::values::svgnum::number_f32(text, range, &b)?.is_some_and(big) || {
                let mut any = false;
                crate::values::svgnum::number_list_f32(text, range, &b, &mut |x| {
                    any |= big(x);
                    Ok(())
                })?;
                any
            },
        ];
        // 書体の名前の並び（確かめていない値でも落ちず、同じ数になる）
        let mut parts = 0u32;
        crate::style::text::families(text, range, &b, &mut |_| {
            parts = parts.saturating_add(1);
            Ok(())
        })?;
        if b.max_spend() >= CANCEL_INTERVAL || b.over_released() {
            return Err(Error::Cancelled);
        }
        // 手間は字句の長さにおおよそ比例する（2 乗に伸びない）
        let bound = (text.len() as u64).saturating_add(16).saturating_mul(4096);
        if b.work() > bound {
            return Err(Error::Cancelled);
        }
        Ok((out, parts))
    };
    for viewport in [false, true] {
        match (run(viewport), run(viewport)) {
            // 色のプリミティブの f32 の積み（ADR-207 (1)）は f64 の読みより厳しいだけ：f32 で読めれば f64 でも読める（f32::MAX に
            // 読んだ |x| > 3.4e38 の数を除く）
            (Ok((a, _)), Ok((b, _))) if a == b && !a[20] && ((a[18] && !a[13]) || (a[19] && !a[17])) => {
                return Check::Violation("f32 で読めた数が f64 で読めない");
            }
            (Ok(a), Ok(b)) if a == b => {}
            (Err(Error::Cancelled), _) | (_, Err(Error::Cancelled)) => {
                return Check::Violation("値の読みの勘定が崩れたか、手間が長さに比例しない");
            }
            _ => return Check::Violation("同じ入力で値の読みの結果が違う"),
        }
    }
    Check::Ok
}

/// 数学の関数 1 つ（`text` の全体）を計算する（1em ＝ 10px、ほかの相対の単位は 1px）。答えは長さなら 0・px・割合、数なら 1・値・0、角度
/// なら 2・度・0、割合なら 3・値・0。4 は組で書けない式。読めなければ None（`percents` は 0 書けない・1 割合という型・2 長さ・3 長さで
/// 基準は 200px）。
pub fn calc_value(text: &[u8], percents: u8) -> Option<(u8, f64, f64)> {
    use crate::values::calc::{Percents, Read, SPLIT, Scene};
    use crate::values::{Length, Unit};
    let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let mut v = values_at(text, crate::xml::lex::Span { start: 0, end: text.len() as u32 }, &b);
    let px = |value: f64, unit: Unit| {
        Some(Length::new(value, unit).absolute_px().unwrap_or(if unit == Unit::Em { value * 10.0 } else { value }))
    };
    let percents = match percents {
        0 => Percents::No,
        1 => Percents::Own,
        2 => Percents::Of(None),
        _ => Percents::Of(Some(200.0)),
    };
    let Read::Value(n) = v.math(&Scene { percents, px: &px, size: None }).ok()? else { return None };
    if !v.at_end().ok()? {
        return None;
    }
    if n.flags & SPLIT != 0 && percents == Percents::Of(None) {
        // 型は合っているか
        let typed = n.as_px().is_some() || n.as_number().is_some() || n.as_angle().is_some();
        return typed.then_some((4, 0.0, 0.0));
    }
    // 基準があれば数にした値
    let length = match percents {
        Percents::Of(None) => n.as_length().map(|(a, b)| (0, a, b)),
        Percents::Own => n.as_percent().map(|x| (3, x, 0.0)),
        _ => n.as_px().map(|x| (0, x, 0.0)),
    };
    let (x, y) = (n.as_number().map(|x| (1, x, 0.0)), n.as_angle().map(|x| (2, x, 0.0)));
    x.or(y).or(length)
}

/// 値の字句を読む口（[`values_parse`] が使う）。
fn values_at<'a>(text: &'a [u8], range: crate::xml::lex::Span, b: &'a Budget<'_>) -> crate::values::Values<'a, 'a> {
    let b: &'a Budget<'a> = b;
    crate::values::Values::new(text, range, b)
}

/// [`document_parse`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocOutcome {
    pub check: Check,
    /// 見積もり（誤りなら None）
    pub estimate: Option<crate::budget::Estimate>,
    /// 誤り（読めなかったとき）
    pub error: Option<Error>,
    /// 読む段の確保の山（ヒープの山と照らす）
    pub peak: u64,
}

/// 読む段の全体（公開の `estimate_parse` と `parse`）を通し、次を確かめる（ファズの `document` の対象）：
///
/// - 2 つの誤りが同じ（D2）・見積もりが通れば読める・手間・山・持ち続ける量が見積もりと同じ（ADR-70）
/// - 1 回の払いが中止の間隔を超えず、返しすぎない
/// - 上限を見積もりのちょうどにすれば読め、1 少なくすれば `estimate_parse` と `parse` が同じ `Limit` を返す
/// - 読めた文書の計算した値のたどり（`doc::walk`）が誤りを返さず、払いが崩れない（確保は `peak` に入れる）
pub fn document_parse(data: &[u8]) -> DocOutcome {
    document_parse_cancel(data, &Never)
}

/// [`document_parse`] に中止の印を渡すもの（中止の試験）。上限のきわの確かめは中止の印なしで行う。
pub fn document_parse_cancel(data: &[u8], cancel: &dyn Cancel) -> DocOutcome {
    use crate::doc::{Watch, estimate_parse, parse, parse_watch};
    let opts = crate::style::ParseOptions::DEFAULT;
    let est = estimate_parse(data, &opts, cancel);
    let mut watch = Watch::default();
    let doc = parse_watch(data, &opts, cancel, &mut watch);
    let mut out =
        DocOutcome { check: Check::Ok, estimate: est.ok(), error: doc.as_ref().err().copied(), peak: watch.peak };
    if watch.over_released || watch.max_spend >= CANCEL_INTERVAL {
        out.check = Check::Violation("読む段の勘定が崩れた");
        return out;
    }
    let e = match (est, doc) {
        (Ok(e), Ok(d)) => {
            if d.held_bytes() != e.result_bytes {
                out.check = Check::Violation("持ち続ける量が見積もりと違う");
                return out;
            }
            // 見積もりは parse と同じ道の実際（ADR-70）
            if watch.work != e.work || watch.peak != e.peak_bytes {
                out.check = Check::Violation("parse の手間か山が見積もりと違う");
                return out;
            }
            // 計算した値のたどり（木を作る段の前の部分。払いを確かめ、確保をヒープの山と照らす山に入れる）
            let wb = Budget::new(Stage::Build, u64::MAX, u64::MAX, cancel);
            // 計算した値は有限（NaN・±∞ を値に入れない。文書の 4 回目のレビュー）
            let finite = core::cell::Cell::new(true);
            let paint = |v: &crate::doc::walk::WalkItem| -> Result<(), Error> {
                use crate::doc::walk::used_paint;
                used_paint(&d, v.node, &v.computed.fill, true, v.computed.color, &wb)?;
                used_paint(&d, v.node, &v.computed.stroke, false, v.computed.color, &wb)?;
                let c = &v.computed;
                let t = [c.transform, c.transform_raw, v.ctm];
                let ok = [c.font_size, c.line_height, c.stroke_width, c.opacity, c.origin_x, c.origin_y]
                    .iter()
                    .chain(c.raw_coef.iter())
                    .chain(c.origin_spec.iter())
                    .all(|x| x.is_finite())
                    && t.iter().all(|m| [m.a, m.b, m.c, m.d, m.e, m.f].iter().all(|x| x.is_finite()));
                if !ok {
                    finite.set(false);
                }
                Ok(())
            };
            match crate::doc::walk::walk(&d, &wb, &mut |v| paint(v)) {
                Ok(()) | Err(Error::Cancelled) => {}
                Err(_) => {
                    out.check = Check::Violation("計算した値のたどりが誤りを返した");
                    return out;
                }
            }
            if wb.over_released() || wb.max_spend() >= CANCEL_INTERVAL {
                out.check = Check::Violation("計算した値のたどりの勘定が崩れた");
                return out;
            }
            if !finite.get() {
                out.check = Check::Violation("計算した値に NaN か ±∞ が入った");
                return out;
            }
            out.peak = out.peak.max(d.held_bytes().saturating_add(wb.peak()));
            // 木の見積もり（展開の数・要るもの）は、同じ文書なら同じで、断るなら上限か未対応（文書の 5 回目のレビュー）
            let b1 = d.estimate_build(&fuzz_resources(), cancel);
            let needs = d.needs();
            match &b1 {
                Ok(_) | Err(Error::Cancelled | Error::Unsupported(_)) => {}
                Err(Error::Limit(l)) if l.resource == Resource::Instances => {}
                // デコーダの `size` の上限（見積もりの段で決まる。ADR-172 (2)。M3 の単位 G で生成器が画像を出すようになって
                // 見つかった）
                Err(Error::Limit(l)) if l.resource == Resource::ImageDecoder && l.stage == Stage::EstimateBuild => {}
                // 木を作る段の手間・確保の見積もりが上限を超えた（`estimate_build` は木を作る段の前から断る。読む段の上限の内の
                // 文書でも、参照の重なりで超えうる。M3 の長いファズの render_gen が見つけた。ADR-194 (2)）
                Err(Error::Limit(l))
                    if matches!(l.resource, Resource::Work | Resource::Memory)
                        && l.stage == Stage::Build
                        && l.needed > l.allowed => {}
                Err(_) => {
                    out.check = Check::Violation("木の見積もりが思わぬ誤りを返した");
                    return out;
                }
            }
            if !matches!(b1, Err(Error::Cancelled))
                && (d.estimate_build(&fuzz_resources(), &Never) != b1 || d.needs() != needs)
            {
                out.check = Check::Violation("木の見積もりか要るものが呼ぶたびに違う");
                return out;
            }
            // 文字のたどり（この対象は書体を渡さず、木を作る段は `TextWithoutFonts` で断るので、ここで通す）
            if d.styles.text && !matches!(b1, Err(Error::Limit(_) | Error::Cancelled)) {
                match check_flows(&d, cancel) {
                    Ok(peak) => out.peak = out.peak.max(d.held_bytes().saturating_add(peak)),
                    Err(what) => {
                        out.check = Check::Violation(what);
                        return out;
                    }
                }
            }
            e
        }
        (_, Err(Error::Cancelled)) | (Err(Error::Cancelled), _) => return out,
        (Ok(_), Err(Error::Limit(l))) if l.resource == Resource::Work || l.resource == Resource::Memory => {
            out.check = Check::Violation("読む段の本体が見積もりを超えた");
            return out;
        }
        (Ok(_), Err(_)) => {
            out.check = Check::Violation("見積もりが通ったのに読めない");
            return out;
        }
        (Err(a), Err(b)) => {
            if a != b {
                out.check = Check::Violation("estimate_parse と parse の誤りが違う");
            }
            // 上限より小さな量の Limit（Memory）は、数えた容量の数え違い（文書の 3 回目のレビュー）
            if let Error::Limit(l) = a
                && l.resource == Resource::Memory
                && l.allowed < opts.limits.parse_bytes
            {
                out.check = Check::Violation("数えた容量が足りず、上限より小さな量で断った");
            }
            return out;
        }
        (Err(_), Ok(_)) => {
            out.check = Check::Violation("見積もりが断ったのに読めた");
            return out;
        }
    };
    // 上限のきわ：ちょうどなら読め、1 少なければ同じ Limit
    let mut exact = opts;
    exact.limits.parse_work = e.work;
    exact.limits.parse_bytes = e.peak_bytes;
    if parse(data, &exact, &Never).is_err() {
        out.check = Check::Violation("上限を見積もりのちょうどにすると読めない");
        return out;
    }
    for less in [0u8, 1] {
        let mut o = exact;
        if less == 0 {
            o.limits.parse_work = e.work.saturating_sub(1);
        } else {
            o.limits.parse_bytes = e.peak_bytes.saturating_sub(1);
        }
        let a = estimate_parse(data, &o, &Never);
        let b = parse(data, &o, &Never).map(|_| ());
        let same = matches!((&a, &b), (Err(x), Err(y)) if x == y && matches!(x, Error::Limit(_)));
        // 見積もりが 0 なら 1 少なくできない
        let zero = if less == 0 { e.work == 0 } else { e.peak_bytes == 0 };
        if !same && !zero {
            out.check = Check::Violation("上限を見積もりより 1 少なくしても、同じ Limit にならない");
            return out;
        }
    }
    out
}

/// 計算した値の照合（`sumie-tools values`。ADR-63 (5)）に渡す 1 つの要素。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComputedItem<'a> {
    /// 節の番号と、親の要素の節の番号
    pub node: u32,
    pub parent: Option<u32>,
    /// 局所名と、SVG の名前空間か
    pub local: &'a [u8],
    pub svg: bool,
    /// `id` 属性の値
    pub id: Option<&'a [u8]>,
    /// 描く木に入る
    pub rendered: bool,
    /// 根からの変形 `[a, b, c, d, e, f]`（解けなければ `ctm_known` が偽）
    pub ctm: [f64; 6],
    pub ctm_known: bool,
    pub opacity: f64,
    pub fill: UsedPaint<'a>,
    pub fill_opacity: f64,
    pub stroke: UsedPaint<'a>,
    pub stroke_opacity: f64,
    pub stroke_width: f64,
    /// `visibility` が `visible`
    pub visible: bool,
}

/// 使う塗り（[`ComputedItem`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UsedPaint<'a> {
    None,
    /// sRGB の r・g・b（0〜255）と α（0〜1）
    Color([f32; 4]),
    /// 塗りの参照先の局所名と id
    Server {
        local: &'a [u8],
        id: &'a [u8],
    },
    /// 参照の輪で取り除いた
    Cut,
    ContextFill,
    ContextStroke,
}

/// 文書の要素を行きがけの順にたどり、計算した値を `f` に渡す（`doc::walk`）。
pub fn computed_values(d: &crate::Document<'_>, f: &mut dyn FnMut(&ComputedItem<'_>)) -> Result<(), Error> {
    use crate::doc::walk::{Used, used_paint, walk};
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let doc = d.xml();
    let input = d.input();
    let attr_id = |n: u32| -> Result<Option<&[u8]>, Error> {
        match doc.node(n) {
            Some(x) => doc.attr(input, x, crate::xml::NS_NONE, b"id", &budget),
            None => Ok(None),
        }
    };
    walk(d, &budget, &mut |v| {
        let Some(n) = doc.node(v.node) else { return Ok(()) };
        let c = &v.computed;
        let conv = |u: Used| -> Result<UsedPaint<'_>, Error> {
            Ok(match u {
                Used::None => UsedPaint::None,
                Used::Color(x) => UsedPaint::Color([x.r, x.g, x.b, x.a]),
                Used::Server(t) => UsedPaint::Server {
                    local: doc.node(t).map_or(&[][..], |x| x.local.of(input)),
                    id: attr_id(t)?.unwrap_or(&[]),
                },
                Used::Cut(_) => UsedPaint::Cut,
                // 描く木の要素（walk は use・marker の中身を展開しない）には文脈の要素がないので none（FR-PT-01。文書の
                // 6 回目のレビュー）。描かない要素（marker の中など）は文脈の印のまま
                Used::ContextFill | Used::ContextStroke if v.rendered => UsedPaint::None,
                Used::ContextFill => UsedPaint::ContextFill,
                Used::ContextStroke => UsedPaint::ContextStroke,
            })
        };
        let fill = conv(used_paint(d, v.node, &c.fill, true, c.color, &budget)?)?;
        let stroke = conv(used_paint(d, v.node, &c.stroke, false, c.color, &budget)?)?;
        let t = v.ctm;
        f(&ComputedItem {
            node: v.node,
            parent: (v.parent != crate::xml::NONE).then_some(v.parent),
            local: n.local.of(input),
            svg: n.ns == crate::xml::NS_SVG,
            id: attr_id(v.node)?,
            rendered: v.rendered,
            ctm: [t.a, t.b, t.c, t.d, t.e, t.f],
            ctm_known: v.ctm_known,
            opacity: c.opacity,
            fill,
            fill_opacity: c.fill_opacity,
            stroke,
            stroke_opacity: c.stroke_opacity,
            stroke_width: c.stroke_width,
            visible: c.visibility == crate::style::computed::VISIBLE,
        });
        Ok(())
    })
}

/// パスのデータと `points` の読みと平坦化を通す（ファズの `path` の対象）。頭の 1 バイトで、読む口（下の 1 ビット：0 は
/// パスのデータ、1 は `points`）と変形（次の 2 ビット）を選び、残りを値にする。確かめること：
/// - 置き場に書く量は入力の 1 バイトあたり `cost::PATH_GEOMETRY_BYTES` 以下で、命令と座標の数と線の箱の曲線・弧の手間は
///   読む段の数え（`doc::weights::path_scan`）以下（`estimate_build` の上限）
/// - 1 回の払いが中止の間隔を超えない・同じ入力で同じ結果
/// - 平坦化で渡した点の数は区間ごとの分ける数の和（見積もりと同じ式）で、点は区間の厳密な外接矩形の中
pub fn path_ops(data: &[u8]) -> Check {
    use crate::geom::flatten::{flatten_seg, pieces};
    use crate::geom::{PathRef, PathSeg, PathWriter, Point, Rect, Transform, add_bounds};
    let Some((&head, text)) = data.split_first() else { return Check::Ok };
    let t = match (head >> 1) & 3 {
        0 => Transform::IDENTITY,
        1 => Transform::IDENTITY.scaled(7.5),
        2 => Transform { a: 0.6, b: 0.8, c: -0.8, d: 0.6, e: 3.0, f: -2.0 },
        _ => Transform { a: 1e-3, b: 0.0, c: 2.0, d: 1e3, e: 0.0, f: 0.0 },
    };
    let run = || -> Result<(u64, u64, u64, bool, bool), Error> {
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let mut verbs: MVec<'_, u8> = MVec::new(&b);
        let mut coords: MVec<'_, f64> = MVec::new(&b);
        let ok = if head & 1 == 0 {
            let mut w = PathWriter::new(&mut verbs, &mut coords);
            matches!(crate::values::path::path_data(text, &mut w, &b)?, crate::values::path::Parsed::Complete)
        } else {
            let mut pts: MVec<'_, Point> = MVec::new(&b);
            let ok = crate::values::path::points(text, &mut pts, &b)?;
            let mut w = PathWriter::new(&mut verbs, &mut coords);
            for (i, &p) in pts.as_slice().iter().enumerate() {
                if i == 0 { w.move_to(p)? } else { w.line_to(p)? }
            }
            ok
        };
        let bytes = (verbs.len() as u64).saturating_add((coords.len() as u64).saturating_mul(8));
        let limit = cost::PATH_GEOMETRY_BYTES.saturating_mul(text.len() as u64).saturating_add(64);
        // 書いた命令と座標と、線の箱の曲線・弧の手間は、読む段の数え（`doc::weights::path_scan`。木を作る段の見積もりと
        // 置き場の容量）以下
        let n = crate::doc::weights::path_scan(text, &b)?;
        let curve_work = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() }
            .segments()
            .fold(0u64, |a, s| a.saturating_add(crate::geom::sbox::curve_cost(&s)));
        let over = head & 1 == 0
            && (verbs.len() as u64 > n.verbs || coords.len() as u64 > n.coords || curve_work > n.curve_work);
        if head & 1 == 0 && (bytes > limit || over) {
            return Err(Error::Limit(crate::error::LimitError {
                resource: Resource::Memory,
                needed: bytes,
                allowed: limit,
                stage: Stage::Build,
            }));
        }
        // 平坦化（点の数が大きすぎるものは数えるだけ）
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let mut total = 0u64;
        for seg in path.segments() {
            if matches!(seg, PathSeg::Move(_) | PathSeg::Close(..)) {
                continue;
            }
            total = total.saturating_add(pieces(&seg, &t, 0.1, 0.0));
        }
        let mut emitted = 0u64;
        let mut inside = true;
        // 弧の始めの点と終わりの点は、書いた点に半径に対して近い（端点の形から中心の形への変換。単位の 1 回目のレビュー）
        for seg in path.segments() {
            if let PathSeg::ArcTo(from, a) = seg {
                let r = a.max_radius();
                let (p0, p1) = (a.at(a.theta1), a.at(a.theta1 + a.dtheta));
                let near = |p: Point, q: Point| {
                    let d = math::hypot(p.x - q.x, p.y - q.y);
                    !(d.is_finite() && r.is_finite()) || d <= 1e-6 * (r + from.x.abs() + from.y.abs() + 1.0)
                };
                inside &= near(p0, from) && near(p1, a.end);
            }
        }
        if total <= 200_000 {
            for seg in path.segments() {
                let mut r = Rect::EMPTY;
                add_bounds(&mut r, &seg);
                let pad = |v: f64| 1e-9 * (1.0 + v.abs());
                flatten_seg(&seg, &t, 0.1, 0.0, &b, &mut |p| {
                    emitted = emitted.saturating_add(1);
                    if p.finite() && !r.is_empty() {
                        let ok = p.x >= r.x0 - pad(r.x0)
                            && p.x <= r.x1 + pad(r.x1)
                            && p.y >= r.y0 - pad(r.y0)
                            && p.y <= r.y1 + pad(r.y1);
                        inside &= ok;
                    }
                    Ok(())
                })?;
            }
            if emitted != total {
                return Err(Error::Cancelled);
            }
        }
        if b.max_spend() >= CANCEL_INTERVAL || b.over_released() {
            return Err(Error::Cancelled);
        }
        Ok((bytes, total, emitted, ok, inside))
    };
    match (run(), run()) {
        (Ok(a), Ok(b)) if a == b => {
            if a.4 {
                Check::Ok
            } else {
                Check::Violation("平坦化した点が区間の外接矩形の外")
            }
        }
        (Err(Error::Limit(_)), _) => Check::Violation("置き場に書く量が入力の 12 倍を超えた"),
        (Err(Error::Cancelled), _) => Check::Violation("平坦化の点の数が分ける数の和と違うか、勘定が崩れた"),
        _ => Check::Violation("同じ入力で結果が違う"),
    }
}

/// 線の外形と破線を通す（ファズの `stroke` の対象）。頭の 4 バイトで端・継ぎ目・太さ・miterlimit・破線を選び、残りを
/// パスのデータとして読む。確かめること：1 回の払いが中止の間隔を超えない・同じ入力で同じ結果・点ごとに払う（手間 ≥ 点の数）・
/// 外形の点が有限（入力が有限なら）。手間の上限は 2²⁴（速く回すため。超えれば `Limit` で、両方の回で同じなら良い）。
/// 部分パスは計画と同じ口（`plan::subpaths`。滑らかな点とつなぎ目の判定）で集め、許しと届く幅も計画と同じ（0.1 と、太さの
/// 半分 × 外への広がり）。
pub fn stroke_ops(data: &[u8]) -> Check {
    use crate::geom::stroke::{Cap, Dashes, Join, LoopSink, Pen, PolyBuf, dash_polyline, stroke_polyline};
    use crate::geom::{PathRef, PathWriter, Point, Transform};
    let Some((head, text)) = data.split_first_chunk::<4>() else { return Check::Ok };
    let cap = match head[0] % 3 {
        0 => Cap::Butt,
        1 => Cap::Round,
        _ => Cap::Square,
    };
    // 継ぎ目なし（外形の作り方の 1 つ。細い線は外形を作らずに区間ごとに描く：ADR-183）も選ぶ（単位 2 の 8 回目のレビュー）
    let join = match (head[0] / 3) % 4 {
        0 => Join::Miter,
        1 => Join::Round,
        2 => Join::Bevel,
        _ => Join::None,
    };
    let half = [0.5, 3.0, 40.0, 1e6, 1e-6, 1e300].get(usize::from(head[1] % 6)).copied().unwrap_or(1.0);
    let limit = [4.0, 0.5, 1.0, 50.0].get(usize::from(head[1] / 6 % 4)).copied().unwrap_or(4.0);
    let dash_sets: [&[f64]; 5] = [&[], &[5.0, 3.0], &[0.0, 7.0], &[1.0, 1e30], &[0.01, 0.02, 3.0, 0.5]];
    let dash = dash_sets.get(usize::from(head[2] % 5)).copied().unwrap_or(&[]);
    let offset = f64::from(head[3]) - 100.0;
    struct Count {
        loops: u64,
        points: u64,
        finite: bool,
    }
    impl LoopSink for Count {
        fn begin(&mut self) -> Result<(), Error> {
            self.loops = self.loops.saturating_add(1);
            Ok(())
        }
        fn point(&mut self, p: Point) -> Result<(), Error> {
            self.points = self.points.saturating_add(1);
            self.finite &= p.finite();
            Ok(())
        }
    }
    let run = || -> Result<(u64, u64, bool, u64), Error> {
        let b = Budget::new(Stage::Plan, 1 << 24, 1 << 28, &Never);
        let mut verbs: MVec<'_, u8> = MVec::new(&b);
        let mut coords: MVec<'_, f64> = MVec::new(&b);
        {
            let mut w = PathWriter::new(&mut verbs, &mut coords);
            crate::values::path::path_data(text, &mut w, &b)?;
        }
        // 計画と同じ許し（ADR-97 (1)）と、計画と同じ部分パスの集め方（滑らかな点の印とつなぎ目の判定を含む）
        let pen = Pen { half, cap, join, miter_limit: limit, scale: 1.0, tol: 0.1, major: false };
        let dashes = Dashes::new(dash, offset, &b)?;
        let mut poly = PolyBuf::new(&b);
        let mut scratch = PolyBuf::new(&b);
        let mut buf = PolyBuf::new(&b);
        let mut hd = PolyBuf::new(&b);
        let mut sink = Count { loops: 0, points: 0, finite: true };
        let mut input_points = 0u64;
        let mut all_finite = true;
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        // round の継ぎ目の点は抑えない（節の見積もりの式は計画が持つ）
        let mut round = u64::MAX;
        let q = crate::plan::Quality::DEFAULT;
        // 平坦化の届く幅も計画と同じ（太さの半分 × 外への広がり）
        let reach = half * crate::plan::reach_factor(&pen);
        crate::plan::subpaths(
            path,
            &Transform::IDENTITY,
            crate::geom::flatten::Flat::Tol(q.tol),
            reach,
            &mut poly,
            Some(&Transform::IDENTITY),
            &b,
            &mut |line, closed| {
                input_points = input_points.saturating_add(line.pts.len() as u64);
                all_finite &= line.pts.iter().all(|p| p.finite());
                match &dashes {
                    None => stroke_polyline(line, closed, &pen, &mut scratch, &b, &mut round, &mut sink),
                    Some(d) => dash_polyline(line, closed, false, d, &mut buf, &mut hd, &b, None, &mut |piece, pc| {
                        stroke_polyline(piece, pc, &pen, &mut scratch, &b, &mut round, &mut sink)
                    }),
                }
            },
        )?;
        if b.max_spend() >= CANCEL_INTERVAL || b.over_released() {
            return Err(Error::Cancelled);
        }
        if b.work() < input_points.saturating_mul(cost::OP_STEP) {
            return Err(Error::Cancelled);
        }
        let finite_ok = !all_finite || half >= 1e300 || sink.finite;
        Ok((sink.loops, sink.points, finite_ok, b.work()))
    };
    match (run(), run()) {
        (Ok(a), Ok(b)) if a == b => {
            if a.2 {
                Check::Ok
            } else {
                Check::Violation("有限な入力の外形に有限でない点がある")
            }
        }
        (Err(Error::Limit(_)), Err(Error::Limit(_))) => Check::Ok,
        (Err(Error::Cancelled), _) | (_, Err(Error::Cancelled)) => {
            Check::Violation("線の勘定が崩れたか、点ごとに払っていない")
        }
        _ => Check::Violation("同じ入力で線の結果が違う"),
    }
}

/// [`build_ops`]・[`render_ops`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageOutcome {
    pub check: Check,
    /// 数えた確保の山（試験で、ヒープの実際の山と比べる。生きている段の結果と、いま走る段の実際の山の和の最大）
    pub counted_peak: u64,
    /// 数えた確保の合計（バイト）と回数（試験で、ヒープの確保の合計・回数と比べる。山でない時点の数え漏れを見つける。
    /// ファズの作り直しの 2 回目のレビュー）
    pub counted_total: u64,
    pub counted_count: u64,
    /// 確かめの終わりまで届いたか（読めない・断った入力と、[`render_ops`] で描く項目のない文書は偽。試験が届いた件数の
    /// 下限を確かめる）
    pub reached: bool,
    /// 描く段の届き具合：背景のほかの画素を描いたか・幅の正の線の節があるか・そのうち破線のものがあるか
    /// （[`render_ops`] だけが立てる。試験が届いた件数の下限を確かめる。ADR-100 (3) (e)）
    pub drew: bool,
    pub stroked: bool,
    pub dashed: bool,
}

/// 生きている段の結果の量・数えた山・数えた確保の合計と回数。
#[derive(Default)]
struct Live {
    live: u64,
    peak: u64,
    total: u64,
    count: u64,
}

impl Live {
    /// 段の山 `stage_peak` を走らせ、結果 `held` を生かしたままにする。
    fn run(&mut self, stage_peak: u64, held: u64) {
        self.peak = self.peak.max(self.live.saturating_add(stage_peak));
        self.live = self.live.saturating_add(held);
    }

    /// 見張った段の実際の山を走らせ（確保の合計と回数も足す）、結果 `held` を生かしたままにする。
    fn stage(&mut self, w: &crate::doc::Watch, held: u64) {
        self.run(w.peak, held);
        self.total = self.total.saturating_add(w.charged);
        self.count = self.count.saturating_add(w.charges);
    }

    /// 結果（`extra` は段の外の置き場（出力など）の Budget の、数えた確保の合計と回数）。
    fn outcome(&self, check: Check, reached: bool, extra: (u64, u64)) -> StageOutcome {
        StageOutcome {
            check,
            counted_peak: self.peak,
            counted_total: self.total.saturating_add(extra.0),
            counted_count: self.count.saturating_add(extra.1),
            reached,
            drew: false,
            stroked: false,
            dashed: false,
        }
    }
}

/// f32 の表がビットまで同じか（計画のプリミティブの f32 の表：feConvolveMatrix の核など。NaN を持たない値。ADR-213 (7)(d)）。
fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// 段の勘定が崩れたか（1 回の払いが中止の間隔以上か、返しすぎ）。
fn broken(w: &crate::doc::Watch) -> bool {
    w.max_spend >= CANCEL_INTERVAL || w.over_released
}

/// data: の URL の読み（ファズの `data_url` の対象。M3 の C7。ADR-172）。確かめること：勘定が崩れない（1 回の払いが中止の
/// 間隔を超えない・返しすぎない・確保をすべて返す）、手間と確保の山が値の長さの式以下、同じ入力で同じ結果、data: の URL かの
/// 判定（`is_data`）と読みの結果が合う、MIME の型が SVG かの判定（`mime_is_svg`）と読んだ型の本体が合う、MIME の型の本体が
/// 小文字の `type/subtype`、本体が値より長くならない。
pub fn data_url_ops(data: &[u8]) -> Check {
    use crate::image::data_url::{Parsed, bytes_bound, is_data, mime_is_svg, parse, work_bound};
    fn tie<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
        b
    }
    let once = |b: &Budget<'_>| -> Result<(u8, u64, u64, [u64; 2]), Error> {
        let r = parse(data, tie(b))?;
        Ok(match r {
            Parsed::NotData => (0, 0, 0, [0; 2]),
            Parsed::Bad => (1, 0, 0, [0; 2]),
            Parsed::Data(u) => {
                let m = u.mime.as_slice();
                let ok_mime = m.iter().filter(|&&c| c == b'/').count() == 1
                    && m.iter().all(|&c| !c.is_ascii_uppercase() && c > 0x20 && c < 0x7F);
                let h = m
                    .iter()
                    .chain(u.body.as_slice())
                    .fold(0xcbf2_9ce4_8422_2325u64, |h, &c| (h ^ u64::from(c)).wrapping_mul(0x0000_0100_0000_01b3));
                (
                    if ok_mime { 2 } else { 3 },
                    u.body.len() as u64,
                    m.len() as u64,
                    [h, u64::from(m == b"image/svg+xml")],
                )
            }
        })
    };
    let b1 = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let r1 = once(&b1);
    let b2 = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let r2 = once(&b2);
    let (Ok(a), Ok(b)) = (r1, r2) else { return Check::Violation("data: の URL の読みが誤りを返した") };
    if a != b || b1.work() != b2.work() || b1.peak() != b2.peak() {
        return Check::Violation("同じ入力で data: の URL の読みが違う");
    }
    if b1.max_spend() >= CANCEL_INTERVAL || b1.over_released() || b1.bytes() != 0 {
        return Check::Violation("data: の URL の読みの勘定が崩れた");
    }
    let len = data.len() as u64;
    let bound = work_bound(len);
    if b1.work() > bound || b1.peak() > bytes_bound(len) {
        return Check::Violation("data: の URL の読みの手間か確保が値の長さの式を超えた");
    }
    let b3 = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let Ok(data_like) = is_data(data, tie(&b3)) else {
        return Check::Violation("data: の URL かの判定が誤りを返した");
    };
    if (a.0 == 0) == data_like {
        return Check::Violation("data: の URL かの判定と読みが合わない");
    }
    if a.0 == 3 {
        return Check::Violation("MIME の型の本体が小文字の type/subtype でない");
    }
    let b4 = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let Ok(svg_like) = mime_is_svg(data, tie(&b4)) else {
        return Check::Violation("MIME の型が SVG かの判定が誤りを返した");
    };
    if b4.max_spend() >= CANCEL_INTERVAL || b4.over_released() || b4.bytes() != 0 {
        return Check::Violation("MIME の型が SVG かの判定の勘定が崩れた");
    }
    // 壊れた URL（base64 が解けない）は型の本体を返さないので比べない
    if (a.0 == 0 && svg_like) || (a.0 == 2 && svg_like != (a.3[1] == 1)) {
        return Check::Violation("MIME の型が SVG かの判定と読みが合わない");
    }
    if a.1 > len {
        return Check::Violation("data: の URL の本体が値より長い");
    }
    Check::Ok
}

/// 2 つの木が同じか（節・命令・座標・破線の並びと報告）。
fn same_tree(a: &crate::tree::Tree, b: &crate::tree::Tree) -> bool {
    a.nodes.as_slice() == b.nodes.as_slice()
        && a.groups.as_slice() == b.groups.as_slice()
        && a.templates.as_slice() == b.templates.as_slice()
        && a.effects.as_slice() == b.effects.as_slice()
        && a.ops.as_slice() == b.ops.as_slice()
        && a.masks.as_slice() == b.masks.as_slice()
        && a.paints.as_slice() == b.paints.as_slice()
        && a.stops.as_slice() == b.stops.as_slice()
        && a.verbs.as_slice() == b.verbs.as_slice()
        && a.coords.as_slice() == b.coords.as_slice()
        && a.dashes.as_slice() == b.dashes.as_slice()
        && a.images.as_slice() == b.images.as_slice()
        && a.image_px.as_slice() == b.image_px.as_slice()
        && a.text.same_tables(&b.text)
        && a.markers.as_slice() == b.markers.as_slice()
        && a.marker_uses.as_slice() == b.marker_uses.as_slice()
        && a.filters.as_slice() == b.filters.as_slice()
        && a.prims.as_slice() == b.prims.as_slice()
        && a.prim_inputs.as_slice() == b.prim_inputs.as_slice()
        && a.prim_nums.as_slice() == b.prim_nums.as_slice()
        && a.report.warnings().eq(b.report.warnings())
        && a.report.unread_refs().eq(b.report.unread_refs())
        && a.report.image_decoder() == b.report.image_decoder()
        && a.report.fonts() == b.report.fonts()
        && a.report.missing_chars() == b.report.missing_chars()
}

/// ファズと変異の画像のデコーダ（M3 の C7。ADR-172）：MIME の型 `image/x-sumie-fuzz` だけを読む（ほかは `Unsupported`）。
/// 本体の頭の 3 バイトが幅・高さ（1〜24。道 6 は 300〜555 × 256〜511 の大きな画像：塊ごとの払いを通す）と誤りの道（1 は `size`
/// が `Invalid`、2 は `decode` が書きかけてから `Invalid`、3 は `Limit`、4 は r・g・b が α を超える画素を書く、5 は `decode` が
/// `Unsupported`、7 は `size` が幅 0、8 は `decode` が `Limit`）、残りを RGBA8 の乗算済みとしてくり返し書く。
pub struct FuzzDecoder;

/// ファズの画像のデコーダの識別子。
pub const FUZZ_DECODER_ID: &str = "sumie-fuzz/1";

impl crate::ImageDecoder for FuzzDecoder {
    fn id(&self) -> &str {
        FUZZ_DECODER_ID
    }

    fn size(&self, mime: &str, data: &[u8]) -> Result<crate::PixelSize, crate::ImageError> {
        if mime != "image/x-sumie-fuzz" {
            return Err(crate::ImageError::Unsupported);
        }
        let (Some(&w), Some(&h), Some(&mode)) = (data.first(), data.get(1), data.get(2)) else {
            return Err(crate::ImageError::Invalid);
        };
        match mode {
            1 => Err(crate::ImageError::Invalid),
            3 => Err(crate::ImageError::Limit),
            7 => Ok(crate::PixelSize { width: 0, height: u32::from(h % 24).saturating_add(1) }),
            6 => Ok(crate::PixelSize {
                width: u32::from(w).saturating_add(300),
                height: u32::from(h).saturating_add(256),
            }),
            _ => Ok(crate::PixelSize {
                width: u32::from(w % 24).saturating_add(1),
                height: u32::from(h % 24).saturating_add(1),
            }),
        }
    }

    fn decode(&self, _mime: &str, data: &[u8], out: &mut crate::PixmapMut<'_>) -> Result<(), crate::ImageError> {
        let mode = data.get(2).copied().unwrap_or(0);
        match mode {
            2 => {
                // 書きかけの画素は描かれない（壊れた画像。ADR-180）
                if let Some(row) = out.row_mut(0) {
                    row.fill(255);
                }
                return Err(crate::ImageError::Invalid);
            }
            5 => return Err(crate::ImageError::Unsupported),
            8 => return Err(crate::ImageError::Limit),
            _ => {}
        }
        let body = data.get(3..).unwrap_or(&[]);
        let mut k = 0usize;
        for y in 0..out.height() {
            let Some(row) = out.row_mut(y) else { break };
            for px in row.iter_mut() {
                *px = body.get(k.checked_rem(body.len().max(1)).unwrap_or(0)).copied().unwrap_or(128);
                k = k.saturating_add(1);
            }
            // 乗算済みに整える（4 なら整えない：木を作る段が切り詰める）
            if mode != 4 {
                let mut i = 0usize;
                while let Some(p) = row.get_mut(i..i.saturating_add(4)) {
                    let a = p.get(3).copied().unwrap_or(0);
                    for c in p.iter_mut().take(3) {
                        if *c > a {
                            *c = a;
                        }
                    }
                    i = i.saturating_add(4);
                }
            }
        }
        Ok(())
    }
}

/// ファズの資源（[`FuzzDecoder`]）。
pub fn fuzz_resources() -> crate::Resources<'static> {
    crate::Resources::with_images(&FuzzDecoder)
}

/// ファズと変異で使う、木を作る段の上限（時間切れを避ける。見積もりが上限を超えれば作らずに同じ断りを確かめる）。
/// 見積もりの段の手間は、既定と同じく計画と描く段の上限より小さくする（ファズの作り直しの 1 回目のレビュー）。
pub(crate) const FUZZ_LIMITS: crate::limits::Limits =
    crate::limits::Limits { build_work: 1 << 24, estimate_work: 1 << 21, ..crate::limits::Limits::DEFAULT };

/// 見積もりが断ったら `build` も同じ誤りで断るか（D2）。
#[inline(never)]
fn build_refuses(d: &crate::doc::Document<'_>, res: &crate::Resources<'_>, e: &Error, m: &mut Live) -> Check {
    let mut w = crate::doc::Watch::default();
    let r = d.build_limited(res, &Never, &mut w);
    m.stage(&w, 0);
    match r {
        Err(x) if &x == e => Check::Ok,
        _ => Check::Violation("見積もりが断ったのに build が同じに断らない"),
    }
}

/// 木を作る段を通す（ファズの `tree` の対象）。入力を SVG として読み、読めたら `estimate_build` を呼ぶ。確かめること：
/// 読む段の勘定が崩れない。見積もりが断れば `build` も同じ誤りで断る（D2・architecture.md §3.1）。見積もりが通れば、
/// 見張りつきの `build` を 2 度呼び、見積もり ≥ 実際（手間・確保の山・持ち続ける量）・1 回の払いが中止の間隔を超えない・
/// 返しすぎない・同じ断り（Unsupported・Invalid）か木を返す・同じ入力で同じ結果（木の置き場と報告の全部）・見積もりの
/// 上限で作っても同じ。数えた山と確保の合計・回数は段ごとの実際の値で足す。
pub fn build_ops(data: &[u8]) -> StageOutcome {
    build_ops_with(data, &fuzz_resources())
}

/// [`build_ops`] の、画像のデコーダを渡せるもの（試験が testkit のデコーダを渡す）。
pub fn build_ops_with(data: &[u8], res: &crate::Resources<'_>) -> StageOutcome {
    let opts = crate::style::ParseOptions { limits: FUZZ_LIMITS, ..crate::style::ParseOptions::DEFAULT };
    build_ops_read(data, res, &opts)
}

/// [`build_ops_with`] の、読みの設定（上限と、代わりの書体の並びなど）も渡せるもの。
fn build_ops_read(data: &[u8], res: &crate::Resources<'_>, opts: &crate::style::ParseOptions<'_>) -> StageOutcome {
    use crate::doc::{Watch, parse_watch};
    let mut pw = Watch::default();
    let parsed = parse_watch(data, opts, &Never, &mut pw);
    let mut m = Live::default();
    m.stage(&pw, 0);
    let out = |c: Check, m: &Live, reached: bool| m.outcome(c, reached, (0, 0));
    if broken(&pw) {
        return out(Check::Violation("読む段の勘定が崩れた"), &m, false);
    }
    let Ok(d) = parsed else { return out(Check::Ok, &m, false) };
    m.live = d.held_bytes();
    let mut ew = Watch::default();
    let estimated = d.estimate_build_watch(res, &Never, &mut ew);
    m.stage(&ew, 0);
    if broken(&ew) {
        return out(Check::Violation("木を作る段の見積もりの勘定が崩れた"), &m, false);
    }
    let est = match estimated {
        Ok(e) => e,
        Err(e) => {
            let c = build_refuses(&d, res, &e, &mut m);
            return out(c, &m, false);
        }
    };
    let run = |m: &mut Live| {
        let mut w = Watch::default();
        let t = d.build_watch(res, &Never, &mut w);
        m.stage(&w, t.as_ref().map_or(0, |t| t.held_bytes()));
        (t, w)
    };
    let (a, wa) = run(&mut m);
    let (b, wb) = run(&mut m);
    if wa != wb {
        return out(Check::Violation("同じ入力で木を作る段の勘定が違う"), &m, false);
    }
    if broken(&wa) {
        return out(Check::Violation("木を作る段の勘定が崩れた"), &m, false);
    }
    match (&a, &b) {
        (Ok(t), Ok(u)) => {
            if !same_tree(t, u) {
                return out(Check::Violation("同じ入力で木が違う"), &m, false);
            }
            if !letters_are_sound(t) {
                return out(Check::Violation("文字の節の値か番号が壊れている"), &m, false);
            }
            if wa.work > est.work || wa.peak > est.peak_bytes || t.held_bytes() > est.result_bytes {
                return out(Check::Violation("木を作る段の見積もりが実際を下回る"), &m, false);
            }
            // 見積もりを上限にして作っても同じ（実際の山で数える）
            let mut w = Watch::default();
            let v = d.build_limited(res, &Never, &mut w);
            m.stage(&w, 0);
            match v {
                Ok(v) if same_tree(&v, t) => out(Check::Ok, &m, true),
                _ => out(Check::Violation("見積もりの上限で作ると違う"), &m, false),
            }
        }
        (Err(x), Err(y)) => {
            if x != y {
                return out(Check::Violation("同じ入力で断りが違う"), &m, false);
            }
            match x {
                // デコーダの `decode` の上限（木を作る段）は見積もりの約束の外（デコーダの誤り。ADR-172 (2)。`size` の上限は見積もりの段で
                // 決まるので、木を作る段で出れば崩れ）
                Error::Unsupported(_)
                | Error::Invalid(_)
                | Error::Limit(crate::error::LimitError {
                    resource: crate::error::Resource::ImageDecoder,
                    stage: crate::error::Stage::Build,
                    ..
                }) => {
                    // 断った道でも、断るまでの手間・山 ≤ 見積もりで、見積もりを上限にして作っても同じに断る（まだ描かない塗りの
                    // 断りは木を作り終えてから。ADR-150。C4 の 3 回目のレビュー）
                    if wa.work > est.work || wa.peak > est.peak_bytes {
                        return out(Check::Violation("木を作る段の見積もりが断るまでの実際を下回る"), &m, false);
                    }
                    let mut w = Watch::default();
                    let v = d.build_limited(res, &Never, &mut w);
                    m.stage(&w, 0);
                    match v {
                        Err(z) if &z == x => out(Check::Ok, &m, false),
                        _ => out(Check::Violation("見積もりの上限で作ると断りが違う"), &m, false),
                    }
                }
                _ => out(Check::Violation("見積もりが通ったのに上限か中止で断った"), &m, false),
            }
        }
        _ => out(Check::Violation("同じ入力で結果が違う"), &m, false),
    }
}

/// ファズと変異で使う、計画と描く段の上限（時間切れを避ける）。
/// 見積もりの段の手間も下げる（`Tree::estimate` を 1 回の確かめで 3 度呼ぶので、既定の 2²⁸ では遅い入力で時間切れになる。
/// 単位 4 の 2 回目のレビュー。既定と同じく計画と描く段の上限より小さくする：ファズの作り直しの 1 回目のレビュー）。
pub(crate) const FUZZ_RENDER_LIMITS: crate::limits::RenderLimits = crate::limits::RenderLimits {
    plan_work: 1 << 23,
    // 描く段は副走査線の重なりの確かめ（ADR-103）の分を見込んで 2²⁴
    render_work: 1 << 24,
    estimate_work: FUZZ_LIMITS.estimate_work,
    ..crate::limits::RenderLimits::DEFAULT
};

/// 描く段の倍率（頭のバイトの下の 3 ビット）。2 の冪でない倍率も入れる（見積もりと計画の丸めのずれを出す。ファズの
/// 作り直しの 2 回目のレビュー）。
const FUZZ_SCALES: [f64; 8] = [1.0, 0.5, 2.0, 0.25, 0.3, 0.7, 1.1, 2.5];

/// 全体を描くキャンバスの画素の数の上限（速さのため。超えるものは見積もり・計画・範囲の描画までを確かめる）。
const FUZZ_FULL_PIXELS: u64 = 256 * 256;

/// [`render_ops`] の読む段と木を作る段（積み上げの枠を小さくするため分ける。`Err(None)` は確かめの終わりまで行かない Ok、
/// `Err(Some(違反))` は違反。C5）。
#[inline(never)]
fn render_ops_tree(
    svg: &[u8],
    res: &crate::Resources<'_>,
    opts: &crate::style::ParseOptions<'_>,
    m: &mut Live,
) -> Result<crate::tree::Tree, Option<&'static str>> {
    use crate::doc::{Watch, parse_watch};
    let mut pw = Watch::default();
    let parsed = parse_watch(svg, opts, &Never, &mut pw);
    m.stage(&pw, 0);
    if broken(&pw) {
        return Err(Some("読む段の勘定が崩れた"));
    }
    let Ok(d) = parsed else { return Err(None) };
    m.live = d.held_bytes();
    // 木を作る段：見積もりが断れば build も同じ誤りで断る。通れば build は上限か中止で断らず、手間・山・持ち続ける量
    // ≤ 見積もり（ファズの作り直しの 1 回目のレビュー）
    let mut ew = Watch::default();
    let estimated = d.estimate_build_watch(res, &Never, &mut ew);
    m.stage(&ew, 0);
    if broken(&ew) {
        return Err(Some("木を作る段の見積もりの勘定が崩れた"));
    }
    let be = match estimated {
        Ok(e) => e,
        Err(e) => {
            let mut w = Watch::default();
            let r = d.build_limited(res, &Never, &mut w);
            m.stage(&w, 0);
            return match r {
                Err(x) if x == e => Err(None),
                _ => Err(Some("木を作る段の見積もりが断ったのに build が同じに断らない")),
            };
        }
    };
    let mut bw = Watch::default();
    let built = d.build_watch(res, &Never, &mut bw);
    m.stage(&bw, 0);
    // 断った道でも勘定を見る（ファズの作り直しの 2 回目のレビュー）
    if broken(&bw) {
        return Err(Some("木を作る段の勘定が崩れた"));
    }
    let tree = match built {
        Ok(t) => t,
        // デコーダの `decode` の上限（木を作る段）は見積もりの約束の外（デコーダの誤り。ADR-172 (2)。`size` の上限は見積もりの段で
        // 決まるので、木を作る段で出れば崩れ）
        Err(
            Error::Unsupported(_)
            | Error::Invalid(_)
            | Error::Limit(crate::error::LimitError {
                resource: crate::error::Resource::ImageDecoder,
                stage: crate::error::Stage::Build,
                ..
            }),
        ) => {
            // 断った道でも、断るまでの手間・山 ≤ 見積もり（ADR-150。C4 の 3 回目のレビュー）
            if bw.work > be.work || bw.peak > be.peak_bytes {
                return Err(Some("木を作る段の見積もりが断るまでの実際を下回る"));
            }
            return Err(None);
        }
        Err(_) => return Err(Some("木を作る段の見積もりが通ったのに build が上限か中止で断った")),
    };
    if bw.work > be.work || bw.peak > be.peak_bytes || tree.held_bytes() > be.result_bytes {
        return Err(Some("木を作る段の見積もりが実際を下回る"));
    }
    // 文書はここで捨てる：あとの段の生きている量に入れない（C5 の 1 回目のレビュー）
    drop(d);
    m.live = 0;
    Ok(tree)
}

/// 描く段までを通す（ファズの `render` の対象）。頭の 4 バイトで倍率と範囲を選び、残りを SVG として読む。確かめること：
/// - 読む段の勘定が崩れない。木を作る段：見積もりが断れば `build` も同じ誤りで断る。通れば `build` が上限か中止で断らない
/// - 見積もりが断れば計画も同じ誤りで断る（D2・architecture.md §3.1）。通れば計画と描画が上限で断らない（形の約束。ADR-37）
/// - 段ごと（木・計画・描く）に、手間・確保の山・持ち続ける量 ≤ 見積もり、1 回の払いが中止の間隔を超えない、返しすぎない。
///   描く段は `estimate_region` を Budget の上限にして描く（ADR-100 (3) (a)）。数えた山と確保の合計・回数は段ごとの実際の
///   値で足す
/// - 計画を 2 度作っても計画（項目・辺・背景）と勘定が同じ・範囲の見積もりが全体の描く見積もりを超えない・範囲の描画が
///   全体の同じ矩形とビット単位で同じ（ADR-13）・同じ入力で同じ画素
///
/// 倍率は頭の 1 バイト目の下の 3 ビット、範囲は 2〜4 バイト目（1 バイト目の 8 の位が立てば範囲を右下の角まで広げる）。
/// 大きなキャンバス（256 × 256 を超えるもの）は全体を描かず、見積もり・計画と、128 × 128 までの範囲を 7 画素ずつ広げた範囲の
/// 中の同じ矩形と照らす。
pub fn render_ops(data: &[u8]) -> StageOutcome {
    render_ops_with(data, &fuzz_resources())
}

/// [`render_ops`] の、画像のデコーダを渡せるもの（試験が testkit のデコーダを渡す）。
pub fn render_ops_with(data: &[u8], res: &crate::Resources<'_>) -> StageOutcome {
    render_ops_limited(data, res, &FUZZ_LIMITS, &FUZZ_RENDER_LIMITS)
}

/// [`render_ops_with`] の、上限を渡せるもの（Kura の爆弾の試験が既定の上限で通す。M3 の単位 G）。
pub fn render_ops_limited(
    data: &[u8],
    res: &crate::Resources<'_>,
    limits: &crate::limits::Limits,
    render_limits: &crate::limits::RenderLimits,
) -> StageOutcome {
    let opts = crate::style::ParseOptions { limits: *limits, ..crate::style::ParseOptions::DEFAULT };
    render_ops_read(data, res, &opts, render_limits)
}

/// 文字のある文書を、描く段まで通す（ファズの `text_render` の対象。M5 の単位 P）。確かめは [`render_ops`] と同じ。
pub fn text_render_ops(
    data: &[u8],
    res: &crate::Resources<'_>,
    style: &crate::style::StyleDefaults<'_>,
) -> StageOutcome {
    let opts = crate::style::ParseOptions { limits: FUZZ_LIMITS, style: *style };
    render_ops_read(data, res, &opts, &FUZZ_RENDER_LIMITS)
}

/// [`render_ops_limited`] の、読む段の設定をまるごと渡せるもの。
pub fn render_ops_read(
    data: &[u8],
    res: &crate::Resources<'_>,
    opts: &crate::style::ParseOptions<'_>,
    render_limits: &crate::limits::RenderLimits,
) -> StageOutcome {
    use crate::doc::Watch;
    use crate::plan::{Quality, RenderOptions};
    use crate::render::PixelRect;
    use crate::tree::HAS_STROKE;
    // 出力の置き場の Budget（数えた確保の合計に入れる）
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let mut m = Live::default();
    let none = |m: &Live, b: &Budget<'_>| m.outcome(Check::Ok, false, b.charged());
    let bad = |what: &'static str, m: &Live, b: &Budget<'_>| m.outcome(Check::Violation(what), false, b.charged());
    let Some((head, svg)) = data.split_first_chunk::<4>() else { return none(&m, &b) };
    let scale = FUZZ_SCALES.get(usize::from(head[0] & 7)).copied().unwrap_or(1.0);
    let tree = match render_ops_tree(svg, res, opts, &mut m) {
        Ok(t) => t,
        Err(None) => return none(&m, &b),
        Err(Some(what)) => return bad(what, &m, &b),
    };
    m.live = m.live.saturating_add(tree.held_bytes());
    let lines = || tree.nodes.as_slice().iter().filter(|n| n.flags & HAS_STROKE != 0 && n.stroke_width > 0.0);
    let stroked = lines().next().is_some();
    let dashed = lines().any(|n| n.dashes[1] > 0);
    let ropts = RenderOptions { scale, limits: *render_limits };
    let Ok(px) = tree.pixel_size(scale) else { return none(&m, &b) };
    let big = u64::from(px.width).saturating_mul(u64::from(px.height)) > FUZZ_FULL_PIXELS;
    let mut ew = Watch::default();
    let estimated = tree.estimate_with_watch(&ropts, Quality::DEFAULT, &Never, &mut ew);
    m.stage(&ew, 0);
    // `most` は、どの範囲でも、範囲の見積もり自身の手間がこれ以下になる値
    let (est, most) = match estimated {
        Ok((e, _, tot)) => (e, tot.region_self),
        Err(e) => {
            let mut w = Watch::default();
            let r = tree.plan_watch(&ropts, Quality::DEFAULT, &Never, &mut w);
            m.stage(&w, 0);
            return match r {
                Err(x) if x == e => none(&m, &b),
                _ => bad("見積もりが断ったのに計画が同じに断らない", &m, &b),
            };
        }
    };
    // 計画（実際の山で数える。1 回の払い・返しすぎ・手間 ≤ 見積もりも見る）
    let mut plw = Watch::default();
    let planned = tree.plan_watch(&ropts, Quality::DEFAULT, &Never, &mut plw);
    m.stage(&plw, 0);
    let Ok(plan) = planned else {
        return bad("見積もりが通ったのに計画を断った", &m, &b);
    };
    m.live = m.live.saturating_add(plan.held_bytes());
    if broken(&plw) {
        return bad("計画の段の勘定が崩れた", &m, &b);
    }
    if plw.work > est.plan.work || plw.peak > est.plan.peak_bytes || plan.held_bytes() > est.plan.result_bytes {
        return bad("計画の見積もりが実際を下回る", &m, &b);
    }
    let mut plw2 = Watch::default();
    let again = tree.plan_watch(&ropts, Quality::DEFAULT, &Never, &mut plw2);
    m.stage(&plw2, 0);
    match again {
        Ok(p)
            if p.items.as_slice() == plan.items.as_slice()
                && p.edges.as_slice() == plan.edges.as_slice()
                && p.text == plan.text
                && p.masks.as_slice() == plan.masks.as_slice()
                && p.shaders.as_slice() == plan.shaders.as_slice()
                && p.stops.as_slice() == plan.stops.as_slice()
                && p.tiles.as_slice() == plan.tiles.as_slice()
                && p.tile_px.as_slice() == plan.tile_px.as_slice()
                && p.tile_order.as_slice() == plan.tile_order.as_slice()
                && p.levels.as_slice() == plan.levels.as_slice()
                && p.level_px.as_slice() == plan.level_px.as_slice()
                && p.filters.as_slice() == plan.filters.as_slice()
                && p.fprims.as_slice() == plan.fprims.as_slice()
                && p.finputs.as_slice() == plan.finputs.as_slice()
                && same_bits(p.fkernels.as_slice(), plan.fkernels.as_slice())
                && (p.max_fprims, p.filter_depth) == (plan.max_fprims, plan.filter_depth)
                && p.main_items == plan.main_items
                && p.background == plan.background
                && (p.width, p.height, p.max_item_edges) == (plan.width, plan.height, plan.max_item_edges)
                && plw2 == plw => {}
        _ => return bad("同じ入力で計画が違う", &m, &b),
    }
    // 塗る項目まで届いたか（層の項目だけでは数えない）
    let reached = plan.items.as_slice().iter().any(|it| it.kind == crate::plan::ITEM_PAINT);
    let (w, h) = (plan.width, plan.height);
    let full_rect = PixelRect { x: 0, y: 0, width: w, height: h };
    // 範囲の見積もりは描く前に照らす（描く段の断りと理由を分ける）
    let full_est = match region_est(&plan, full_rect, most, &mut m) {
        Ok((_, true)) => return bad("範囲の見積もりの勘定が崩れたか、全体の見積もりの数えた手間を超えた", &m, &b),
        Ok((e, false)) if e.work <= est.render.work && e.peak_bytes <= est.render.peak_bytes => e,
        Ok(_) => return bad("全体の範囲の見積もりが描く見積もりを超える", &m, &b),
        Err(_) => return bad("全体の範囲の見積もりが断った（見積もりが通ったのに）", &m, &b),
    };
    // 範囲：頭の 2〜4 バイト目から（1 バイト目の 8 の位が立てば右下の角まで）。大きなキャンバスは位置をキャンバスの全体に
    // 散らし、大きさを 128 × 128 までにする（全体を描かない代わりに、少し広い範囲と照らす）
    let place = |v: u8, n: u32| -> u32 {
        if big {
            u32::try_from(u64::from(v).saturating_mul(u64::from(n)) >> 8).unwrap_or(0)
        } else {
            u32::from(v).checked_rem(n).unwrap_or(0)
        }
    };
    let (x, y) = (place(head[1], w), place(head[2], h));
    let (room_w, room_h) = (w.saturating_sub(x), h.saturating_sub(y));
    let (rw, rh) = if head[0] & 8 != 0 {
        (room_w, room_h)
    } else {
        (
            u32::from(head[3] & 15).checked_rem(room_w).unwrap_or(0).saturating_add(1),
            u32::from(head[3] >> 4).checked_rem(room_h).unwrap_or(0).saturating_add(1),
        )
    };
    let cap = if big { 128 } else { u32::MAX };
    let rect = PixelRect { x, y, width: rw.min(room_w).min(cap), height: rh.min(room_h).min(cap) };
    let region = match region_est(&plan, rect, most, &mut m) {
        Ok((_, true)) => return bad("範囲の見積もりの勘定が崩れたか、全体の見積もりの数えた手間を超えた", &m, &b),
        Ok((e, false)) if e.work <= est.render.work && e.peak_bytes <= est.render.peak_bytes => e,
        Ok(_) => return bad("範囲の見積もりが全体の描く見積もりを超える", &m, &b),
        Err(_) => return bad("範囲の見積もりが断った（全体の見積もりが通ったのに）", &m, &b),
    };
    let part_bytes = u64::from(rect.width).saturating_mul(u64::from(rect.height)).saturating_mul(4);
    let part = match draw_rect(&plan, rect, &b, &region, &mut m, part_bytes) {
        Ok(p) => p,
        Err(what) => return bad(what, &m, &b),
    };
    let ps = part.as_slice();
    if big {
        // 大きなキャンバス：全体は描かず、範囲を 7 画素ずつ広げた範囲の中の同じ矩形と照らす（範囲の描画が範囲に依らない。
        // 単位 4 の 3 回目のレビュー）
        let (ox, oy) = (rect.x.saturating_sub(7), rect.y.saturating_sub(7));
        let wide = PixelRect {
            x: ox,
            y: oy,
            width: rect.x.saturating_add(rect.width).saturating_add(7).min(w).saturating_sub(ox),
            height: rect.y.saturating_add(rect.height).saturating_add(7).min(h).saturating_sub(oy),
        };
        let wide_est = match region_est(&plan, wide, most, &mut m) {
            Ok((_, true)) => return bad("範囲の見積もりの勘定が崩れたか、全体の見積もりの数えた手間を超えた", &m, &b),
            Ok((e, false)) if e.work <= est.render.work && e.peak_bytes <= est.render.peak_bytes => e,
            Ok(_) => return bad("範囲の見積もりが全体の描く見積もりを超える", &m, &b),
            Err(_) => return bad("範囲の見積もりが断った（全体の見積もりが通ったのに）", &m, &b),
        };
        let wide_bytes = u64::from(wide.width).saturating_mul(u64::from(wide.height)).saturating_mul(4);
        let around = match draw_rect(&plan, wide, &b, &wide_est, &mut m, wide_bytes) {
            Ok(p) => p,
            Err(what) => return bad(what, &m, &b),
        };
        let (ws, n) = (around.as_slice(), (rect.width as usize).saturating_mul(4));
        let (dx, dy) = (rect.x.saturating_sub(ox) as usize, rect.y.saturating_sub(oy) as usize);
        for yy in 0..rect.height as usize {
            let a = dy.saturating_add(yy).saturating_mul(wide.width as usize).saturating_add(dx).saturating_mul(4);
            let o = yy.saturating_mul(n);
            if ws.get(a..a.saturating_add(n)) != ps.get(o..o.saturating_add(n)) {
                return bad("範囲の描画が広げた範囲の中の同じ矩形と違う", &m, &b);
            }
        }
        let drew = paints_beyond(ps, plan.background);
        return StageOutcome { drew, stroked, dashed, ..m.outcome(Check::Ok, reached, b.charged()) };
    }
    let full_bytes = u64::from(w).saturating_mul(u64::from(h)).saturating_mul(4);
    let full = match draw_rect(&plan, full_rect, &b, &full_est, &mut m, full_bytes) {
        Ok(f) => f,
        Err(what) => return bad(what, &m, &b),
    };
    let fs = full.as_slice();
    let drew = paints_beyond(fs, plan.background);
    let n = (rect.width as usize).saturating_mul(4);
    for yy in 0..rect.height as usize {
        let a = (rect.y as usize)
            .saturating_add(yy)
            .saturating_mul(w as usize)
            .saturating_add(rect.x as usize)
            .saturating_mul(4);
        let o = yy.saturating_mul(n);
        if fs.get(a..a.saturating_add(n)) != ps.get(o..o.saturating_add(n)) {
            return bad("範囲の描画が全体と違う", &m, &b);
        }
    }
    match draw_rect(&plan, full_rect, &b, &full_est, &mut m, 0) {
        Ok(again) if again.as_slice() == fs => {
            StageOutcome { drew, stroked, dashed, ..m.outcome(Check::Ok, reached, b.charged()) }
        }
        Ok(_) => bad("同じ入力で画素が違う", &m, &b),
        Err(what) => bad(what, &m, &b),
    }
}

/// 2 つの文書の絵が 1 画素も違わない（`var()` のある文書と、値を直に書いた文書。`sumie_testkit::var_gen`。M7 の単位 V）。小さな
/// 文書なので、どちらも断らずに描けるはず。
pub fn same_pixels(a: &[u8], b: &[u8]) -> Check {
    let (budget, res) = (Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never), fuzz_resources());
    let mut m = Live::default();
    let opts = crate::style::ParseOptions { limits: FUZZ_LIMITS, ..crate::style::ParseOptions::DEFAULT };
    let mut draw = |svg: &[u8]| {
        let tree = render_ops_tree(svg, &res, &opts, &mut m).map_err(|e| e.unwrap_or("断った"))?;
        let opts = crate::plan::RenderOptions { scale: 1.0, limits: FUZZ_RENDER_LIMITS };
        let plan = tree.plan(&opts, &Never).map_err(|_| "計画を断った")?;
        let rect = crate::render::PixelRect { x: 0, y: 0, width: plan.width, height: plan.height };
        let (est, _) = region_est(&plan, rect, u64::MAX, &mut m).map_err(|_| "範囲の見積もりが断った")?;
        draw_rect(&plan, rect, &budget, &est, &mut m, 0)
    };
    match (draw(a), draw(b)) {
        (Ok(x), Ok(y)) if x.as_slice() == y.as_slice() => Check::Ok,
        (Ok(_), Ok(_)) => Check::Violation("値を直に書いた文書と画素が違う"),
        (Err(e), _) | (_, Err(e)) => Check::Violation(e),
    }
}

/// 計画の範囲 `rect` の見積もり。見積もりの段の実際の山と確保の合計・回数を `m` に足し（filter の層の置き場。M4 の単位 D2）、
/// 勘定が崩れたか（1 回の払い・返しすぎ・範囲の見積もり自身の手間が、全体の見積もりの数えた分 `most` を超える）を添える。
fn region_est(
    plan: &crate::plan::Plan,
    rect: crate::render::PixelRect,
    most: u64,
    m: &mut Live,
) -> Result<(crate::budget::Estimate, bool), Error> {
    let mut w = crate::doc::Watch::default();
    let r = plan.estimate_region_watch(rect, &Never, &mut w);
    m.stage(&w, 0);
    r.map(|e| (e, broken(&w) || w.work > most))
}

/// 背景（乗算済みの 1 画素）のほかの画素があるか。
fn paints_beyond(px: &[u8], background: [u8; 4]) -> bool {
    px.iter().zip(background.iter().cycle()).any(|(p, b)| p != b)
}

/// 計画の範囲 `rect` を描いた画素。描く段は `estimate_region` の値（`est`）を Budget の上限にして描くので、見積もりが
/// 実際を下回れば `Limit` が返る（ADR-100 (3) (a)）。出力の置き場（`b` から取る）と描く段の実際の山を `m` に足し
/// （描く段の確保の合計と回数も）、出力の `keep` バイトを生かしたままにする。1 回の払い・返しすぎ・手間と山 ≤ 見積もりも
/// 見る。違反なら理由を返す。
fn draw_rect<'b>(
    plan: &crate::plan::Plan,
    rect: crate::render::PixelRect,
    b: &'b Budget<'b>,
    est: &crate::budget::Estimate,
    m: &mut Live,
    keep: u64,
) -> Result<MVec<'b, u8>, &'static str> {
    let n = (rect.width as usize).saturating_mul(rect.height as usize).saturating_mul(4);
    let mut buf: MVec<'_, u8> = MVec::with_capacity(b, n).map_err(|_| "出力の置き場を取れない")?;
    buf.resize_to(n, 0).map_err(|_| "出力の置き場を取れない")?;
    let stride = (rect.width as usize).saturating_mul(4);
    let mut out = crate::pixmap::PixmapMut::new(buf.as_mut_slice(), rect.width, rect.height, stride)
        .map_err(|_| "出力の形が違う")?;
    let mut w = crate::doc::Watch::default();
    let r = plan.render_region_watch(rect, &mut out, &Never, &mut w);
    m.run((n as u64).saturating_add(w.peak), keep);
    m.total = m.total.saturating_add(w.charged);
    m.count = m.count.saturating_add(w.charges);
    match r {
        Ok(()) => {}
        Err(Error::Limit(_)) => return Err("描く段が範囲の見積もりの上限を超えた（見積もり < 実際）"),
        Err(_) => return Err("範囲の見積もりが通ったのに描けない"),
    }
    if broken(&w) {
        return Err("描く段の勘定が崩れた");
    }
    if w.work > est.work || w.peak > est.peak_bytes {
        return Err("描く段の見積もりが実際を下回る");
    }
    Ok(buf)
}

/// [`font_sfnt`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontOutcome {
    pub check: Check,
    /// 登録した書体の数と、飛ばしたものの数
    pub faces: usize,
    pub skipped: usize,
    /// 読めた可変の差分の置き場の数
    pub stores: usize,
    /// 数えた確保の山・合計・回数（同じ入力で作った 2 つ目の集まりの分を含む。試験で、ヒープの実際と比べる）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    /// 払った手間（1 つ目の集まりと、表の読み）
    pub work: u64,
    /// 中止で止まったか
    pub cancelled: bool,
}

/// フォントのファイル 1 つを集まりにして、登録した書体の基本の表と可変の差分の置き場を読む（M5 の単位 N の対象
/// `font_sfnt`）。確かめること：同じ入力で同じ集まり・勘定が崩れない・手間が書体の数の式の内・持ち続ける量が数えた量と
/// 同じ・表の範囲と基本の数と送りと左の余白と可変の差分が、別の書き方で読み直した値（`naive_num` から後ろ）と同じ。
pub fn font_sfnt(source: &crate::FontSource) -> FontOutcome {
    font_sfnt_with(source, &Never)
}

/// [`font_sfnt`] を、渡した中止の印で回す。
pub fn font_sfnt_with(source: &crate::FontSource, cancel: &dyn Cancel) -> FontOutcome {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, cancel);
    let again = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let mut out = FontOutcome {
        check: Check::Ok,
        faces: 0,
        skipped: 0,
        stores: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    match run_font_sfnt(&budget, &again, source, &mut out) {
        Ok(c) => out.check = c,
        Err(Error::Cancelled) => out.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => out.check = Check::Violation("上限がないのに、フォントの読みが誤りを返した"),
    }
    if out.check == Check::Ok {
        if budget.over_released() || again.over_released() {
            out.check = Check::Violation("フォントの読みで、数えた量より多く返した");
        } else if budget.max_spend() >= CANCEL_INTERVAL {
            out.check = Check::Violation("フォントの読みの 1 回の払いが中止の間隔以上");
        }
    }
    let ((total, count), (total2, count2)) = (budget.charged(), again.charged());
    FontOutcome {
        counted_peak: budget.peak().saturating_add(again.peak()),
        charged_total: total.saturating_add(total2),
        charges: count.saturating_add(count2),
        work: budget.work(),
        ..out
    }
}

fn run_font_sfnt<'b>(
    budget: &'b Budget<'b>,
    again: &'b Budget<'b>,
    source: &crate::FontSource,
    out: &mut FontOutcome,
) -> Result<Check, Error> {
    use crate::font::set::{FaceId, FontSet};
    use crate::font::sfnt::{MAX_COLLECTION_FACES, Table};
    use crate::font::varstore::VarStore;
    use crate::font::{Coord, FaceNo, GlyphId};

    let sources = core::slice::from_ref(source);
    let set = FontSet::register(budget, sources, u32::MAX)?;
    if budget.bytes() != set.held_bytes() {
        return Ok(Check::Violation("集まりの持ち続ける量が、数えた量と違う"));
    }
    out.faces = set.faces().len();
    out.skipped = set.report().skipped().len();
    let work = budget.work();
    let other = FontSet::register(again, sources, u32::MAX)?;
    if set.faces() != other.faces() || !set.report().skipped().eq(other.report().skipped()) || again.work() != work {
        return Ok(Check::Violation("同じフォントで、集まりが違う"));
    }
    // 手間の上限：書体ごとに、頭の決まった分と、表の一覧と、並びに足す分（伸ばす写しを含む）。索引を作る分はファイルごと（F）
    let tried = (out.faces as u64).saturating_add(out.skipped as u64);
    if tried > u64::from(MAX_COLLECTION_FACES).saturating_add(1)
        || work > font_faces_work(tried).saturating_add(FONT_FILE_WORK)
    {
        return Ok(Check::Violation("集まりを作る手間が、書体の数の式を超えた"));
    }
    let file = (*source.data).as_ref();
    // 座標は入力の終わりのバイトから作る
    let mut coords = [Coord(0); 4];
    for (k, c) in coords.iter_mut().enumerate() {
        let at = file.len().saturating_sub(8).saturating_add(k.saturating_mul(2));
        *c = Coord(crate::font::bytes::i16_at(file, at).unwrap_or(0) >> 1);
    }
    for (id, no) in set.faces().iter().zip(0u32..) {
        let Some(face) = set.face(FaceNo(no)) else { return Ok(Check::Violation("登録した書体が読めない")) };
        let r = face.record();
        if *id != (FaceId { key: source.key, index: r.index }) || r.source != 0 {
            return Ok(Check::Violation("書体の番号が合わない"));
        }
        if r.upem == 0 || r.glyphs == 0 {
            return Ok(Check::Violation("upem か字形の数が 0 の書体を登録した"));
        }
        for (which, tag) in FONT_TABLES {
            let want = naive_table(file, r.index, tag)
                .and_then(|(lo, hi)| file.get(usize::try_from(lo).ok()?..usize::try_from(hi).ok()?));
            if face.table(which) != want {
                return Ok(Check::Violation("表の範囲が、読み直したものと違う"));
            }
        }
        let number = |tag: &[u8; 4], at: u64, n: u64| {
            let (lo, hi) = naive_table(file, r.index, tag)?;
            naive_num(file, hi, lo.saturating_add(at), n)
        };
        let basics = (number(b"head", 18, 2), number(b"maxp", 4, 2), number(b"hhea", 34, 2));
        if basics != (Some(r.upem.into()), Some(r.glyphs.into()), Some(r.long_metrics.into()))
            || number(b"head", 50, 2).map(|v| naive_signed(v, 2)) != Some(r.loca_format.into())
        {
            return Ok(Check::Violation("基本の数が、読み直したものと違う"));
        }
        let near = r.long_metrics;
        for g in [0, 1, near.saturating_sub(1), near, near.saturating_add(1), r.glyphs.saturating_sub(1), r.glyphs] {
            let (a, l) = (face.advance(GlyphId(g)), face.left_bearing(GlyphId(g)));
            if (a.map(u64::from), l.map(i64::from)) != naive_metrics(file, r.index, g.into()) {
                return Ok(Check::Violation("送りか左の余白が、読み直したものと違う"));
            }
        }
        let store_at = |t: Table, at: usize, wide: bool| {
            let d = face.table(t)?;
            let o =
                if wide { crate::font::bytes::offset32_at(d, at)? } else { crate::font::bytes::offset16_at(d, at)? };
            VarStore::read(crate::font::bytes::tail(d, o)?)
        };
        for (tag, at, size, store) in [
            (b"HVAR", 4, 4, store_at(Table::Hvar, 4, true)),
            (b"MVAR", 10, 2, store_at(Table::Mvar, 10, false)),
            (b"GDEF", 14, 4, store_at(Table::Gdef, 14, true)),
        ] {
            let naive = naive_store(file, r.index, tag, at, size);
            if store.is_some() != naive.is_some() {
                return Ok(Check::Violation("差分の置き場があるかどうかが、読み直したものと違う"));
            }
            let (Some(store), Some(naive)) = (store, naive) else { continue };
            out.stores = out.stores.saturating_add(1);
            let s = store.scalars(budget, &coords)?;
            if s.as_slice().iter().any(|&x| !(0..=1 << 16).contains(&x)) {
                return Ok(Check::Violation("可変の領域の重みが 0〜1 でない"));
            }
            // 既定の座標では、どの領域も効くか効かないかのどちらか（効くのは、どの軸も重みに効かない領域だけ）
            let flat = store.scalars(budget, &[])?;
            if flat.as_slice().iter().any(|&x| x != 0 && x != 1 << 16) {
                return Ok(Check::Violation("既定の座標で、領域の重みが途中の値になった"));
            }
            for (outer, inner) in [(0, 0), (0, 1), (1, 0), (0, 0xffff), (0xffff, 0xffff)] {
                for (scalars, coords) in [(&s, &coords[..]), (&flat, &[][..])] {
                    let d = store.delta(budget, outer, inner, scalars.as_slice())?;
                    if d != naive_delta(file, naive, coords, outer.into(), inner.into()).unwrap_or(0) {
                        return Ok(Check::Violation("可変の差分が、読み直したものと違う"));
                    }
                    // 半分は大きい方へ：丸めた値との差は −1/2 より大きく 1/2 以下（i32 の外は端に寄せる）
                    let off =
                        i64::from(crate::font::varstore::round_delta(d)).saturating_mul(1 << 16).saturating_sub(d);
                    if d.unsigned_abs() < 1 << 46 && !(-(1 << 15) + 1..=1 << 15).contains(&off) {
                        return Ok(Check::Violation("差分の丸めが、いちばん近い整数でない"));
                    }
                }
            }
        }
    }
    Ok(Check::Ok)
}

/// 使う表と、その名前。
const FONT_TABLES: [(crate::font::sfnt::Table, &[u8; 4]); 28] = {
    use crate::font::sfnt::Table as T;
    [
        (T::Head, b"head"),
        (T::Hhea, b"hhea"),
        (T::Hmtx, b"hmtx"),
        (T::Maxp, b"maxp"),
        (T::Cmap, b"cmap"),
        (T::Name, b"name"),
        (T::Os2, b"OS/2"),
        (T::Post, b"post"),
        (T::Stat, b"STAT"),
        (T::Fvar, b"fvar"),
        (T::Sbix, b"sbix"),
        (T::Glyf, b"glyf"),
        (T::Loca, b"loca"),
        (T::Cff, b"CFF "),
        (T::Gdef, b"GDEF"),
        (T::Gsub, b"GSUB"),
        (T::Gpos, b"GPOS"),
        (T::Kern, b"kern"),
        (T::Morx, b"morx"),
        (T::Kerx, b"kerx"),
        (T::Ankr, b"ankr"),
        (T::Trak, b"trak"),
        (T::Feat, b"feat"),
        (T::Ltag, b"ltag"),
        (T::Avar, b"avar"),
        (T::Gvar, b"gvar"),
        (T::Hvar, b"HVAR"),
        (T::Mvar, b"MVAR"),
    ]
};

/// ファイルの頭から `at` にある `n` バイトの数（`hi` は読んでよい終わり）。ここから [`naive_delta`] までは、[`font_sfnt`] が
/// 照らす相手：本体の読みの口（`font::bytes`・`font::sfnt`・`font::varstore`）を使わず、ファイルの頭からの位置だけで読み直す。
fn naive_num(file: &[u8], hi: u64, at: u64, n: u64) -> Option<u64> {
    if at.checked_add(n)? > hi.min(file.len() as u64) {
        return None;
    }
    let mut v = 0u64;
    for k in 0..n {
        let b = *file.get(usize::try_from(at.saturating_add(k)).ok()?)?;
        v = v.saturating_mul(256).saturating_add(b.into());
    }
    Some(v)
}

/// `n` バイトの数を、2 の補数の正負の数として読む。
fn naive_signed(v: u64, n: u64) -> i64 {
    let full = match n {
        1 => 1u64 << 8,
        2 => 1 << 16,
        _ => 1 << 32,
    };
    let v = v.cast_signed();
    if v.saturating_mul(2) >= full.cast_signed() { v.saturating_sub(full.cast_signed()) } else { v }
}

/// `index` 番目の書体の表の始まりと終わり（ファイルの終わりで切る。ない・空・外なら `None`）。
fn naive_table(file: &[u8], index: u32, tag: &[u8; 4]) -> Option<(u64, u64)> {
    let size = file.len() as u64;
    let base = if naive_num(file, size, 0, 4)? == u64::from(u32::from_be_bytes(*b"ttcf")) {
        naive_num(file, size, u64::from(index).saturating_mul(4).saturating_add(12), 4)?
    } else {
        0
    };
    let count = naive_num(file, size, base.saturating_add(4), 2)?;
    for i in 0..count.min(crate::font::sfnt::MAX_TABLES.into()) {
        let row = base.saturating_add(12).saturating_add(i.saturating_mul(16));
        // 途中で切れた行は読まない
        let len = naive_num(file, size, row.saturating_add(12), 4)?;
        if len != 0 && naive_num(file, size, row, 4)? == u64::from(u32::from_be_bytes(*tag)) {
            let at = naive_num(file, size, row.saturating_add(8), 4)?;
            return if at < size { Some((at, at.saturating_add(len).min(size))) } else { None };
        }
    }
    None
}

/// 字形 `g` の送りと左の余白。
fn naive_metrics(file: &[u8], index: u32, g: u64) -> (Option<u64>, Option<i64>) {
    let number = |tag: &[u8; 4], at: u64| {
        let (lo, hi) = naive_table(file, index, tag)?;
        naive_num(file, hi, lo.saturating_add(at), 2)
    };
    let (Some(glyphs), Some(long)) = (number(b"maxp", 4), number(b"hhea", 34)) else { return (None, None) };
    let Some((lo, hi)) = naive_table(file, index, b"hmtx") else { return (None, None) };
    if g >= glyphs {
        return (None, None);
    }
    let long = long.min(glyphs);
    // 送り：自分の組、なければ手元にある最後の組
    let last = long.min(hi.saturating_sub(lo) / 4).checked_sub(1);
    let advance = last.and_then(|last| number(b"hmtx", g.min(last).saturating_mul(4)));
    // 余白：組の後ろの半分か、組の並びの後ろ
    let at = if g < long {
        g.saturating_mul(4).saturating_add(2)
    } else {
        long.saturating_mul(4).saturating_add(g.saturating_sub(long).saturating_mul(2))
    };
    (advance, number(b"hmtx", at).map(|v| naive_signed(v, 2)))
}

/// 表 `tag` の `at` の位置（`size` バイト）が指す差分の置き場の始まりと終わり。読めない置き場なら `None`。
fn naive_store(file: &[u8], index: u32, tag: &[u8; 4], at: u64, size: u64) -> Option<(u64, u64)> {
    use crate::font::varstore::{MAX_AXES, MAX_REGIONS};
    let (table, hi) = naive_table(file, index, tag)?;
    let offset = naive_num(file, hi, table.saturating_add(at), size).filter(|&o| o != 0)?;
    let lo = table.saturating_add(offset);
    let number = |at: u64, n: u64| naive_num(file, hi, lo.saturating_add(at), n);
    let list = number(2, 4).filter(|&o| o != 0)?;
    let (axes, regions) = (number(list, 2)?, number(list.saturating_add(2), 2)?);
    let ok = number(0, 2)? == 1 && number(6, 2).is_some() && axes <= MAX_AXES as u64 && regions <= MAX_REGIONS as u64;
    ok.then_some((lo, hi))
}

/// 置き場の領域 `region` の重み（16.16）。
fn naive_weight(file: &[u8], (lo, hi): (u64, u64), coords: &[crate::font::Coord], region: u64) -> Option<i64> {
    let number = |at: u64, n: u64| naive_num(file, hi, lo.saturating_add(at), n);
    let list = number(2, 4)?;
    let axes = number(list, 2)?;
    if axes == 0 || region >= number(list.saturating_add(2), 2)? {
        return None;
    }
    let first = list.saturating_add(4).saturating_add(region.saturating_mul(axes).saturating_mul(6));
    let mut weight = 1i64 << 16;
    for a in 0..axes {
        let at = |k: u64| first.saturating_add(a.saturating_mul(6)).saturating_add(k);
        let edge = |k: u64| number(at(k), 2).map(|v| naive_signed(v, 2));
        let (start, peak, end) = (edge(0)?, edge(2)?, edge(4)?);
        let c = usize::try_from(a).ok().and_then(|a| coords.get(a)).map_or(0, |c| i64::from(c.0));
        // OpenType の「領域の重みの求め方」の順のまま
        let (num, den) = if start > peak || peak > end || (start < 0 && end > 0 && peak != 0) || peak == 0 {
            (1, 1)
        } else if c < start || c > end {
            (0, 1)
        } else if c == peak {
            (1, 1)
        } else if c < peak {
            (c.saturating_sub(start), peak.saturating_sub(start))
        } else {
            (end.saturating_sub(c), end.saturating_sub(peak))
        };
        // どちらの四捨五入も ⌊(2x + 1) ÷ 2⌋ の形で
        let f = num.saturating_mul(1 << 17).saturating_add(den).checked_div(den.saturating_mul(2))?;
        weight = weight.saturating_mul(f).saturating_mul(2).saturating_add(1 << 16) / (1 << 17);
    }
    Some(weight)
}

/// 差分の表 `outer` の行 `inner` の差分（16.16）。壊れていれば `None`（差分 0）。
fn naive_delta(file: &[u8], store: (u64, u64), coords: &[crate::font::Coord], outer: u64, inner: u64) -> Option<i64> {
    let (lo, hi) = store;
    let number = |at: u64, n: u64| naive_num(file, hi, lo.saturating_add(at), n);
    if outer >= number(6, 2)? {
        return None;
    }
    let item = number(outer.saturating_mul(4).saturating_add(8), 4).filter(|&o| o != 0)?;
    let (rows, words, columns) =
        (number(item, 2)?, number(item.saturating_add(2), 2)?, number(item.saturating_add(4), 2)?);
    let (wide, narrow) = if words >= 0x8000 { (4, 2) } else { (2, 1) };
    let words = words % 0x8000;
    if inner >= rows || words > columns || columns > crate::font::varstore::MAX_REGIONS as u64 {
        return None;
    }
    let width = |k: u64| if k < words { wide } else { narrow };
    let mut row = 0u64;
    for k in 0..columns {
        row = row.saturating_add(width(k));
    }
    let mut at =
        item.saturating_add(6).saturating_add(columns.saturating_mul(2)).saturating_add(inner.saturating_mul(row));
    // 途中で切れた行は、行ごとないとみなす
    if lo.saturating_add(at).saturating_add(row) > hi {
        return None;
    }
    let mut sum = 0i64;
    for k in 0..columns {
        let v = naive_signed(number(at, width(k))?, width(k));
        at = at.saturating_add(width(k));
        let region = number(item.saturating_add(6).saturating_add(k.saturating_mul(2)), 2)?;
        sum = sum.saturating_add(v.saturating_mul(naive_weight(file, store, coords, region).unwrap_or(0)));
    }
    Some(sum)
}

/// 組版の方式（[`ShapeInput::method`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeMethod {
    /// 書体と文字の種類から選ぶ（単位 H）
    Auto,
    /// OpenType の表だけ（単位 O の照らし）
    OpenType,
    /// AAT の表だけ（単位 K の照らし）
    Aat,
}

/// [`shape_run`] の入力（`sumie-tools` の `shape-diff` が渡す）。
#[derive(Debug, Clone, Copy)]
pub struct ShapeInput<'a> {
    pub text: &'a str,
    /// BCP 47（空なら指定なし）
    pub lang: &'a str,
    /// feature の名前と値（既定の組への上書き）
    pub features: &'a [([u8; 4], u32)],
    /// 可変の軸の名前と値
    pub variations: &'a [([u8; 4], f32)],
    /// `trak` に使う大きさ
    pub point_size: Option<f32>,
    pub method: ShapeMethod,
    /// 右から左に組むか。`None` なら、文字の種類の本来の向き（`hb-shape` と同じ）。方式を選ぶ [`ShapeMethod::Auto`] だけが見る（ほかの方式は左から右）
    pub rtl: Option<bool>,
    /// 文字の種類の名前（`None` なら、種類の決まった初めの字のもの）と、前後の字（つなぎの形が見る）。[`ShapeMethod::Auto`] だけが見る
    pub script: Option<[u8; 4]>,
    pub before: &'a str,
    pub after: &'a str,
}

/// 組んだ字形 1 つ（書体の単位）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapedGlyph {
    pub glyph: u32,
    /// まとまりの始めの字（符号位置の番号）
    pub cluster: u32,
    pub advance: [i32; 2],
    pub offset: [i32; 2],
}

impl Plain for ShapedGlyph {}

/// 1 つの書体（集まりの `face` 番目）で 1 つの区切りを組み、字形を順に渡す（`shape-diff` が harfrust や `hb-shape` の結果と照らす口）。その方式が
/// まだ組めない・組版の頭打ちに当たった・確かめに反したなら `false`（中身は、方式ごとに単位 O・K・H が足す）。
pub fn shape_run(
    fonts: &crate::FontSet,
    face: usize,
    input: &ShapeInput<'_>,
    out: &mut dyn FnMut(ShapedGlyph),
) -> Result<bool, Error> {
    match input.method {
        // O
        ShapeMethod::OpenType => {
            let seen = ot_shape_run(fonts, face, input, out);
            Ok(seen.check == Check::Ok && !(seen.complex || seen.exhausted || seen.capped || seen.limited))
        }
        // K
        ShapeMethod::Aat => {
            let ShapeInput { text, lang, features, point_size, .. } = *input;
            let point_size = point_size.map(f64::from);
            let input = AatInput { text, features, lang, classes: &[], point_size, rtl: false, turned: false };
            // AAT の表のない書体は、字ごとの字形と送りのまま
            Ok(aat_shape(fonts, face, &input, &Never, out).check == Check::Ok)
        }
        // H
        ShapeMethod::Auto => item::shape_auto(fonts, face, input, out),
    }
}

// ---- M6 の単位ごとの口（使う単位が、自分の見出しの下に足す。ほかの M6 の単位は、M5 の対象の口に足す）----

// B：双方向の段と見た目の順

/// [`bidi_ops`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BidiOutcome {
    pub check: Check,
    /// 数えた確保の山・合計・回数（試験で、ヒープの実際の値と比べる）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    pub work: u64,
    pub limited: bool,
    pub cancelled: bool,
    /// 字（段だけのときは段）の数・いちばん深い段・見た目の順で場所の変わった数・逐語の書き方と照らしたか
    pub chars: usize,
    pub deepest: u8,
    pub moved: usize,
    pub compared: bool,
}

/// 頭の 1 バイトの旗：手間の上限を 2 バイト目で小さくする・残りを文字列でなく [`BIDI_PICKS`] の番号の並びとして読む・残りを段の並びと
/// して読む（見た目の順だけを試す）。下の 2 ビットは段落の向き（0：左から右・1：右から左・ほかは初めの強い字）。
const BIDI_LIMIT: u8 = 0x80;
const BIDI_PICK: u8 = 0x40;
const BIDI_LEVELS: u8 = 0x20;

/// 双方向の規則に当たりやすい字（番号で選ぶ）。
static BIDI_PICKS: [char; 64] = [
    // 強い字：L・R・AL（多めに）
    'a', 'b', '漢', '\u{200e}', '\u{5d0}', '\u{5d1}', '\u{200f}', '\u{627}', '\u{628}', '\u{61c}',
    // 数字と、数字の間・前後の記号
    '1', '2', '\u{6f1}', '\u{661}', '\u{662}', '\u{66b}', '+', '-', ',', '.', ':', '/', '%', '$', '#',
    // 結合の記号・何もしない制御の字
    '\u{301}', '\u{5b0}', '\u{64b}', '\u{200d}', '\u{200b}', '\u{ad}', // 空白・区切り・中立の字
    ' ', ' ', '\u{3000}', '\t', '\n', '\u{2029}', '!', '&', '\u{fffc}',
    // 向きを変える制御の字（囲みは多めに）
    '\u{202a}', '\u{202b}', '\u{202d}', '\u{202e}', '\u{202c}', '\u{202c}', '\u{2066}', '\u{2067}', '\u{2068}',
    '\u{2069}', '\u{2069}',
    // 括弧（正準に同じ組・対でない組・鏡になるが括弧でない字を含む）
    '(', ')', '(', ')', '[', ']', '{', '}', '\u{2329}', '\u{232a}', '\u{3008}', '\u{3009}', '<',
];

/// 双方向の段と見た目の順（`unicode::bidi`）。頭の 2 バイトは旗と手間の上限、残りは UTF-8（壊れた所は U+FFFD）か、決まった字の番号の
/// 並びか、段の並び。確かめること：段と順が、UAX #9 の規則を 1 つずつその場で探しながら当てる書き方と同じ・順が並べ替えになっている・
/// 段が上限を超えない・手間と確保が `cost` の式の内・1 回の払い・返しすぎ。
pub fn bidi_ops(data: &[u8]) -> BidiOutcome {
    bidi_ops_with(data, &Never)
}

/// [`bidi_ops`] を、渡した中止の印で回す。
pub fn bidi_ops_with(data: &[u8], cancel: &dyn Cancel) -> BidiOutcome {
    let flags = data.first().copied().unwrap_or(0);
    let limit = if flags & BIDI_LIMIT != 0 {
        1u64.checked_shl(u32::from(data.get(1).copied().unwrap_or(0) % 24)).unwrap_or(u64::MAX)
    } else {
        1 << 40
    };
    let budget = Budget::new(Stage::Build, limit, 1 << 40, cancel);
    let mut out = BidiOutcome {
        check: Check::Ok,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        limited: false,
        cancelled: false,
        chars: 0,
        deepest: 0,
        moved: 0,
        compared: false,
    };
    let r = run_bidi_ops(&budget, data.get(2..).unwrap_or(&[]), flags, &mut out);
    out.check = match r {
        Ok(Check::Violation(v)) => Check::Violation(v),
        Err(Error::Limit(_)) if limit == 1 << 40 => Check::Violation("広い上限で断った"),
        _ if budget.over_released() || budget.bytes() != 0 => Check::Violation("数えた確保を返し違えた"),
        _ if budget.max_spend() >= CANCEL_INTERVAL => Check::Violation("1 回の払いが中止の間隔を超えた"),
        Err(Error::Limit(_)) => {
            out.limited = true;
            Check::Ok
        }
        Err(Error::Cancelled) => {
            out.cancelled = true;
            Check::Ok
        }
        Err(_) => Check::Violation("Limit・Cancelled でない誤り"),
        Ok(c) => c,
    };
    (out.charged_total, out.charges) = budget.charged();
    (out.counted_peak, out.work) = (budget.peak(), budget.work());
    out
}

fn run_bidi_ops<'b>(budget: &'b Budget<'b>, data: &[u8], flags: u8, out: &mut BidiOutcome) -> Result<Check, Error> {
    use crate::unicode::bidi::{Base, MAX_DEPTH, levels, visual_order};
    let mut found: MVec<'_, u8> = MVec::new(budget);
    if flags & BIDI_LEVELS != 0 {
        found.append_slice(data)?;
    } else {
        let mut text: MVec<'_, char> = MVec::new(budget);
        if flags & BIDI_PICK != 0 {
            for &b in data {
                text.push(BIDI_PICKS.get(usize::from(b % 64)).copied().unwrap_or('a'))?;
            }
        } else {
            for chunk in data.utf8_chunks() {
                for c in chunk.valid().chars() {
                    text.push(c)?;
                }
                if !chunk.invalid().is_empty() {
                    text.push(char::REPLACEMENT_CHARACTER)?;
                }
            }
        }
        let text = text.as_slice();
        let base = match flags & 3 {
            0 => Base::Ltr,
            1 => Base::Rtl,
            _ => Base::Auto,
        };
        let before = Before::of(budget);
        let paragraph = levels(budget, text, base, &mut found)?;
        if !before.within(budget, cost::bidi_levels(text.len() as u64)) {
            return Ok(Check::Violation("段を決める手間か確保が見積もりを超えた"));
        }
        if found.len() != text.len() || paragraph > 1 || found.as_slice().iter().any(|&l| l > MAX_DEPTH + 1) {
            return Ok(Check::Violation("段の数か、段の深さ"));
        }
        if text.len() <= 192 {
            out.compared = true;
            let (naive_paragraph, naive) = naive_bidi(budget, text, base)?;
            if naive_paragraph != paragraph || naive.as_slice() != found.as_slice() {
                return Ok(Check::Violation("段が、規則を逐語に当てる書き方と違う"));
            }
        }
    }
    let found = found.as_slice();
    out.chars = found.len();
    out.deepest = found.iter().copied().max().unwrap_or(0);

    let mut order = MVec::new(budget);
    let before = Before::of(budget);
    visual_order(budget, found, &mut order)?;
    if !before.within(budget, cost::bidi_order(found.len() as u64)) {
        return Ok(Check::Violation("見た目の順の手間か確保が見積もりを超えた"));
    }
    let mut seen: MVec<'_, bool> = MVec::new(budget);
    seen.resize_to(found.len(), false)?;
    for (k, &at) in order.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        match seen.get_mut(at as usize) {
            Some(x) if !*x => *x = true,
            _ => return Ok(Check::Violation("見た目の順に、同じ番号が 2 度出るか、範囲の外の番号がある")),
        }
        out.moved = out.moved.saturating_add(usize::from(k != at as usize));
    }
    if order.len() != found.len() {
        return Ok(Check::Violation("見た目の順の数"));
    }
    if found.len() <= 512 && naive_order(budget, found)?.as_slice() != order.as_slice() {
        return Ok(Check::Violation("見た目の順が、段ごとに裏返す書き方と違う"));
    }
    Ok(Check::Ok)
}

/// [`decor_ops`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecorOutcome {
    pub check: Check,
    /// 数えた確保の山・合計・回数（試験で、ヒープの実際の値と比べる）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    pub work: u64,
    pub limited: bool,
    pub cancelled: bool,
    /// 引いた線・墨のあった字・切れ目・残った矩形の数
    pub lines: usize,
    pub inks: usize,
    pub cuts: usize,
    pub rects: usize,
}

/// 入力のバイトから数と選びを読む（尽きたら 0）。
struct DecorBytes<'a> {
    data: &'a [u8],
}

impl DecorBytes<'_> {
    fn byte(&mut self) -> u8 {
        let Some((&b, rest)) = self.data.split_first() else { return 0 };
        self.data = rest;
        b
    }

    /// 数 1 つ：頭の 1 バイトで、小さな整数・1/2・1/64・1/1000 の端数のある数・そのままの 8 バイト・狙った値を選ぶ。
    fn number(&mut self) -> f64 {
        const PICKS: [f64; 16] = [
            0.0,
            -0.0,
            0.5,
            -0.5,
            1e-320,
            1e-9,
            f64::MAX,
            f64::MIN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            7.922_816_251_426_434e28,
            4_503_599_627_370_496.5,
            1e17,
            -1e17,
            0.015_625,
        ];
        let tag = self.byte();
        let small = |v: &mut Self| f64::from(i16::from_le_bytes([v.byte(), v.byte()]));
        match tag % 16 {
            0..=4 => f64::from(self.byte()),
            5 => f64::from(self.byte()) - 128.0,
            6 | 7 => f64::from(self.byte()) / 2.0,
            8..=10 => small(self) / 64.0,
            11..=13 => small(self) / 1000.0,
            14 => {
                let mut raw = [0u8; 8];
                for b in &mut raw {
                    *b = self.byte();
                }
                f64::from_bits(u64::from_le_bytes(raw))
            }
            _ => PICKS.get(usize::from(tag >> 4)).copied().unwrap_or(0.0),
        }
    }

    fn baseline(&mut self) -> crate::text::baseline::Baseline {
        use crate::text::baseline::Baseline as B;
        match self.byte() % 7 {
            0 => B::Alphabetic,
            1 => B::Middle,
            2 => B::Central,
            3 => B::Hanging,
            4 => B::Mathematical,
            5 => B::Top,
            _ => B::Bottom,
        }
    }

    fn maybe_baseline(&mut self) -> Option<crate::text::baseline::Baseline> {
        (self.byte() % 2 == 1).then(|| self.baseline())
    }
}

/// 頭の 1 バイトの旗：手間の上限を 2 バイト目で小さくする。
const DECOR_LIMIT: u8 = 0x80;

/// 飾りの線と基準線（`text::decor`・`text::baseline`）。頭の 2 バイトは旗と手間の上限で、残りから、書体の高さ・基準線のずれ・線 4 本まで・字
/// （輪郭）12 個までを作る。確かめること：どの答えも有限・点と棒と波の数が長さに見合う・墨の範囲が、輪郭の上を細かく歩いて帯の中にある点を
/// 全部含む・残した矩形が、切れ目を 1 点ずつ見た答えと同じ・手間と確保が `cost` の式の内・1 回の払い・返しすぎ。
pub fn decor_ops(data: &[u8]) -> DecorOutcome {
    decor_ops_with(data, &Never)
}

/// [`decor_ops`] を、渡した中止の印で回す。
pub fn decor_ops_with(data: &[u8], cancel: &dyn Cancel) -> DecorOutcome {
    let flags = data.first().copied().unwrap_or(0);
    let limit = if flags & DECOR_LIMIT != 0 {
        1u64.checked_shl(u32::from(data.get(1).copied().unwrap_or(0) % 24)).unwrap_or(u64::MAX)
    } else {
        1 << 40
    };
    let budget = Budget::new(Stage::Build, limit, 1 << 40, cancel);
    let mut out = DecorOutcome {
        check: Check::Ok,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        limited: false,
        cancelled: false,
        lines: 0,
        inks: 0,
        cuts: 0,
        rects: 0,
    };
    let r = run_decor_ops(&budget, data.get(2..).unwrap_or(&[]), &mut out);
    out.check = match r {
        Ok(Check::Violation(v)) => Check::Violation(v),
        Err(Error::Limit(_)) if limit == 1 << 40 => Check::Violation("広い上限で断った"),
        _ if budget.over_released() || budget.bytes() != 0 => Check::Violation("数えた確保を返し違えた"),
        _ if budget.max_spend() >= CANCEL_INTERVAL => Check::Violation("1 回の払いが中止の間隔を超えた"),
        Err(Error::Limit(_)) => {
            out.limited = true;
            Check::Ok
        }
        Err(Error::Cancelled) => {
            out.cancelled = true;
            Check::Ok
        }
        Err(_) => Check::Violation("Limit・Cancelled でない誤り"),
        Ok(c) => c,
    };
    (out.charged_total, out.charges) = budget.charged();
    (out.counted_peak, out.work) = (budget.peak(), budget.work());
    out
}

/// 字 1 つ：輪郭の範囲（命令と座標の、始めと終わり）と、3 次曲線の数・頭からの送り・大きさ。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct DecorGlyph {
    verbs_from: u64,
    verbs_to: u64,
    coords_from: u64,
    coords_to: u64,
    cubics: u64,
    at: f64,
    scale: f64,
}

impl Plain for DecorGlyph {}

fn run_decor_ops<'b>(budget: &'b Budget<'b>, data: &[u8], out: &mut DecorOutcome) -> Result<Check, Error> {
    use crate::geom::{PathRef, PathWriter, Point, Transform};
    use crate::text::baseline::{Baseline, Extents, Placing, Shift, Shifts, bounded, screen_px, x_height};
    use crate::text::decor::{
        Axis, Gap, InkCut, LineKind, LineRule, LineShape, LineStyle, Run, Thickness, WaveSnap, above, from_font, ink,
        ink_cost, keep_cost, keep_rects, line, line_weight, noskip::uncut,
    };
    let mut d = DecorBytes { data };
    // 書体の高さと、字の基準線
    let (size, zoom) = (d.number(), d.number());
    let px = screen_px(size, zoom);
    // 書いた大きさ（`font-size-adjust` の調整の前）は、別の数にする
    let written = screen_px(size / 2.0, zoom);
    let x = x_height((d.byte().is_multiple_of(2)).then(|| d.number()), d.number(), d.number(), 1.0, px);
    let e = Extents::new(d.number(), d.number(), x, px);
    let mut shifts = Shifts::NONE;
    for _ in 0..d.byte() % 4 {
        shifts = shifts.with(e.shift_of(match d.byte() % 4 {
            0 => Shift::Sub,
            1 => Shift::Super,
            2 => Shift::Length { len: d.number(), scale: zoom },
            _ => Shift::Percent { percent: d.number(), px: written, scale: zoom },
        }));
    }
    let own = d.maybe_baseline();
    let (text, align, across) = (d.baseline(), d.maybe_baseline(), !d.byte().is_multiple_of(2));
    // 縦書きは、既定が `central` で、丸めない
    let usual = if across { Baseline::Central } else { Baseline::Alphabetic };
    let placing = Placing { text, own, align, usual, shifts, snapped: !across };
    let placed = placing.settle(&e);
    let y = placed.line_y(d.number());
    if ![px, x, placed.at, placed.nudge, y, placed.line_x(y)].iter().all(|v| v.is_finite()) {
        return Ok(Check::Violation("基準線の答えが有限でない"));
    }
    let (x, len, lead) = (d.number(), d.number(), d.number());
    let (dx, dy, bits) = (d.number(), d.number(), d.byte());
    let run = Run {
        x,
        y,
        len,
        lead,
        across: Axis { by: dx, back: bits & 64 != 0 },
        down: Axis { by: dy, back: bits & 128 != 0 },
        snap: match bits % 3 {
            0 => WaveSnap::Both,
            1 => WaveSnap::Row,
            _ => WaveSnap::Off,
        },
    };
    let stretch = if d.byte().is_multiple_of(4) { d.number() } else { 1.0 };
    let snapped = !d.byte().is_multiple_of(4);
    let tag = [d.byte() % 128, d.byte() % 128];
    let side = above(budget, if tag == [0, 0] { &[] } else { &tag })?;
    let _ = uncut(char::from_u32(u32::from_le_bytes([d.byte(), d.byte(), d.byte() % 4, 0])).unwrap_or(' '));
    // 線は、字より先に読む（字は入力の終わりまで）
    let mut lines: [Option<(LineStyle, crate::text::decor::Line)>; 4] = [None; 4];
    let wanted = usize::from(d.byte() % 4).saturating_add(1);
    for slot in lines.iter_mut().take(wanted) {
        let kind = match d.byte() % 5 {
            0 | 1 => LineKind::Under,
            2 | 3 => LineKind::Over,
            _ => LineKind::Through,
        };
        let style = match d.byte() % 5 {
            0 => LineStyle::Solid,
            1 => LineStyle::Double,
            2 => LineStyle::Dotted,
            3 => LineStyle::Dashed,
            _ => LineStyle::Wavy,
        };
        let thickness = match d.byte() % 5 {
            0 => Thickness::Auto,
            1 => {
                let written = i16::from_le_bytes([d.byte(), d.byte()]);
                Thickness::FromFont(from_font((written != 1).then_some(written), 1000, d.number(), px))
            }
            2 => Thickness::FromFont(d.number()),
            3 => Thickness::Length(d.number()),
            _ => Thickness::Percent(d.number()),
        };
        let rule = LineRule::of(own, usual, side);
        *slot = line(kind, style, line_weight(thickness, written), rule, &e).map(|l| (style, l));
        out.lines = out.lines.saturating_add(usize::from(slot.is_some()));
    }
    // 字：先に全部を読む
    let (mut verbs, mut coords) = (MVec::new(budget), MVec::new(budget));
    let mut glyphs: MVec<'_, DecorGlyph> = MVec::new(budget);
    while !d.data.is_empty() && glyphs.len() < 12 {
        let start = (verbs.len() as u64, coords.len() as u64);
        let (at, scale) = (d.number(), d.number());
        let mut cubics = 0u64;
        let mut w = PathWriter::new(&mut verbs, &mut coords);
        w.move_to(Point::new(d.number(), d.number()))?;
        for _ in 0..d.byte() % 16 {
            budget.spend(cost::OP_STEP)?;
            let p = Point::new(d.number(), d.number());
            match d.byte() % 3 {
                0 => w.line_to(p)?,
                1 => w.quad_to(Point::new(d.number(), d.number()), p)?,
                _ => {
                    cubics = cubics.saturating_add(1);
                    w.cubic_to(Point::new(d.number(), d.number()), Point::new(d.number(), d.number()), p)?;
                }
            }
        }
        // 書体の字の輪郭は、いつも閉じている
        w.close()?;
        let (verbs_from, coords_from) = start;
        let (verbs_to, coords_to) = (verbs.len() as u64, coords.len() as u64);
        glyphs.push(DecorGlyph { verbs_from, verbs_to, coords_from, coords_to, cubics, at, scale })?;
    }
    // 線を外から順に：前の線の切れ目は、後の線にも残る（使う側は同じ種類の線だけに渡す。ここでは、行の組を増やすために全部渡す）
    let mut carried: MVec<'_, InkCut> = MVec::new(budget);
    let mut cuts: MVec<'_, InkCut> = MVec::new(budget);
    let mut gaps: MVec<'_, DecorGap> = MVec::new(budget);
    let mut left = MVec::new(budget);
    for (n, (style, line)) in (0u64..).zip(lines.iter().flatten()) {
        let shape = line.form(&run);
        let mut area = shape.clip_area();
        if shape != LineShape::Empty {
            if ![area.x0, area.y0, area.x1, area.y1].iter().all(|v| v.is_finite())
                || area.x0 > area.x1
                || area.y0 > area.y1
            {
                return Ok(Check::Violation("線の範囲が壊れている"));
            }
            // 点は 2 px に 1 つ、波は 7 px に 1 つまで
            let least = if *style == LineStyle::Wavy { 7.0 } else { 2.0 };
            if shape.count() as f64 > math::max(run.len, 0.0) / least * 1.001 + 4.0 {
                return Ok(Check::Violation("点・棒・波の数が、長さに見合わない"));
            }
            if !sound_shape(&shape, *style) {
                return Ok(Check::Violation("点・棒・波の端が壊れている"));
            }
            // 切れ目は横に伸ばした後の座標なので、範囲も線の頭のまわりに伸ばす
            let [a, b] = [area.x0, area.x1].map(|v| bounded(run.x + (v - run.x) * stretch));
            (area.x0, area.x1) = (math::min(a, b), math::max(a, b));
        }
        cuts.clear();
        for c in carried.as_slice() {
            budget.spend(cost::OP_STEP)?;
            cuts.push(*c)?;
        }
        gaps.clear();
        if let Some(band) = line.band(y) {
            for g in glyphs.as_slice() {
                let path = PathRef {
                    verbs: verbs.as_slice().get(g.verbs_from as usize..g.verbs_to as usize).unwrap_or(&[]),
                    coords: coords.as_slice().get(g.coords_from as usize..g.coords_to as usize).unwrap_or(&[]),
                };
                let t = Transform { a: g.scale * stretch, b: 0.0, c: 0.0, d: -g.scale, e: 0.0, f: 0.0 };
                let before = Before::of(budget);
                // 合成の太字の分。負は 0 とみる
                let grow = if across { math::max(g.scale / 64.0, 0.0) } else { 0.0 };
                let found = ink(path, &t, band, grow, budget)?;
                if !before.within(budget, (ink_cost(path.verbs.len() as u64, g.cubics), 0)) {
                    return Ok(Check::Violation("墨の手間が見積もりを超えた"));
                }
                if !ink_holds(budget, path, &t, (band.lo, band.hi), found.map(|i| (i.left, i.right)), grow)? {
                    return Ok(Check::Violation("墨の範囲が、輪郭の上の点を含まない"));
                }
                let Some(found) = found else { continue };
                out.inks = out.inks.saturating_add(1);
                if let Some(Gap { from, to }) = line.gap(found, run.x, g.at, stretch, snapped.then_some(run.across)) {
                    if !(from.is_finite() && to.is_finite() && from < to) {
                        return Ok(Check::Violation("切れ目が壊れている"));
                    }
                    gaps.push(DecorGap { from, to })?;
                    cuts.push(InkCut::new(Gap { from, to }, None))?;
                }
            }
        }
        let before = Before::of(budget);
        let mut fresh = MVec::new(budget);
        keep_rects(area, cuts.as_slice(), &mut fresh, budget)?;
        if !before.within(budget, keep_cost(cuts.len() as u64, n)) {
            return Ok(Check::Violation("線を残す手間か確保が見積もりを超えた"));
        }
        if !keep_holds(budget, &area, cuts.as_slice(), fresh.as_slice())? {
            return Ok(Check::Violation("残した矩形が、切れ目を 1 点ずつ見た答えと違う"));
        }
        // 前の中身のある入れ物に書いても同じ
        let before = Before::of(budget);
        keep_rects(area, cuts.as_slice(), &mut left, budget)?;
        if !before.within(budget, keep_cost(cuts.len() as u64, n)) {
            return Ok(Check::Violation("使い回す入れ物で、手間か確保が見積もりを超えた"));
        }
        if left.as_slice() != fresh.as_slice() {
            return Ok(Check::Violation("入れ物の前の中身で、残した矩形が変わった"));
        }
        out.cuts = out.cuts.saturating_add(cuts.len());
        out.rects = out.rects.saturating_add(fresh.len());
        let rows = line.rows(y, run.down);
        for g in gaps.as_slice() {
            carried.push(InkCut::new(Gap { from: g.from, to: g.to }, Some(rows)))?;
        }
    }
    Ok(Check::Ok)
}

/// 切れ目（`text::decor::Gap` は入れ物に入らない）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct DecorGap {
    from: f64,
    to: f64,
}

impl Plain for DecorGap {}

/// 点・棒・波の、始めと終わりの 1 つが有限で、線の端の内にあるか。破線の終わりの棒は線の端で終わり、波は線の端から端までを覆うか（桁の大きな位置では
/// 見ない）。
fn sound_shape(shape: &crate::text::decor::LineShape, style: crate::text::decor::LineStyle) -> bool {
    use crate::text::decor::{LineShape, LineStyle};
    let last = shape.count().saturating_sub(1);
    let plain = |from: f64, to: f64| from.abs() < 1e6 && to.abs() < 1e6;
    match shape {
        LineShape::Empty => true,
        LineShape::Bars(b) => b.from <= b.to && b.t > 0.0 && b.second.is_none_or(f64::is_finite),
        LineShape::Dashes(d) => {
            d.count > 0
                && d.t > 0.0
                && [0, last].iter().all(|&k| {
                    let (from, to) = d.dash(k);
                    from.is_finite() && to.is_finite() && d.from <= from && from <= to && to <= d.to
                })
                && (!plain(d.from, d.to)
                    || d.from == d.dash(0).0
                        && match style {
                            // 四角い点の終わりは、間でもよい
                            LineStyle::Dotted if !d.round => d.to - d.dash(last).1 <= d.on + 1e-6,
                            _ => d.to - d.dash(last).1 <= 1e-6,
                        })
        }
        LineShape::Wave(w) => {
            w.t > 0.0
                && w.amp > 0.0
                && [0, last].iter().all(|&k| w.cubic(k).iter().all(|p| p.x.is_finite() && p.y.is_finite()))
                && (!plain(w.from, w.to) || {
                    let ([head, ..], [.., tail]) = (w.cubic(0), w.cubic(last));
                    head.x <= w.from + 1e-6 && w.from < head.x + 2.0 * w.half + w.t + 1e-6 && w.to <= tail.x + 1e-6
                })
        }
    }
}

/// 輪郭を 16 歩ずつ歩いて見る：帯の中（端から少し内）にある線の端の点と、帯の上下の端をまたぐ 1 歩が、どれも `found` の範囲に掛かり、`found` は
/// 輪郭の左右の端を出ない。`found` がなければ、どれも同じ x に掛かる（幅がない）。帯の中の曲線のふくらみは、墨の端に数えない（Chrome と同じ）ので見ない。桁の大きな数は照らさない。
fn ink_holds(
    budget: &Budget<'_>,
    path: crate::geom::PathRef<'_>,
    t: &crate::geom::Transform,
    band: (f64, f64),
    found: Option<(f64, f64)>,
    grow: f64,
) -> Result<bool, Error> {
    use crate::geom::{PathSeg, Point, cubic_at, quad_at};
    if found.is_some_and(|(left, right)| !(left.is_finite() && right.is_finite() && left < right)) {
        return Ok(false);
    }
    let coarse = |v: f64| !(v * t.a).is_finite() || !(v * t.d).is_finite() || (v * t.a).abs() + (v * t.d).abs() > 1e6;
    if path.coords.iter().any(|&v| coarse(v)) {
        return Ok(true);
    }
    // 帯を広げ、左右を縮めて、広げない形にそろえる
    let (band, found) = ((band.0 - grow, band.1 + grow), found.map(|(left, right)| (left + grow, right - grow)));
    let slack = 1e-4;
    let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
    // `found` がないときの、当たった所の全部に共通の範囲
    let mut common = (f64::NEG_INFINITY, f64::INFINITY);
    let mut holds = |lo: f64, hi: f64| match found {
        Some((left, right)) => left <= hi && right >= lo,
        None => {
            common = (math::max(common.0, lo), math::min(common.1, hi));
            common.0 <= common.1
        }
    };
    for seg in path.segments() {
        budget.spend(cost::OP_STEP.saturating_mul(17))?;
        let (points, used) = match seg {
            PathSeg::Move(_) | PathSeg::ArcTo(..) => continue,
            PathSeg::Line(a, b) | PathSeg::Close(a, b) => ([a, b, b, b], 2),
            PathSeg::Quad(a, b, c) => ([a, b, c, c], 3),
            PathSeg::Cubic(a, b, c, d) => ([a, b, c, d], 4),
        };
        let [a, b, c, end] = points.map(|p| t.apply(p));
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in [a, b, c, end] {
            (lo, hi) = (math::min(lo, p.x), math::max(hi, p.x));
        }
        (least, most) = (math::min(least, lo), math::max(most, hi));
        // 帯の縁にちょうど触れる点は、線の始めにあるときだけ数える決めなので、照らさない
        let touches = |p: Point| (p.y - band.0).abs() <= slack || (p.y - band.1).abs() <= slack;
        if [a, b, c, end].into_iter().any(touches) {
            continue;
        }
        // 1 歩の間の曲がりの分
        let sag = if used == 2 { slack } else { (hi - lo) / 32.0 + slack };
        let mut before: Option<Point> = None;
        for k in 0..=16u32 {
            let u = f64::from(k) / 16.0;
            let p = match used {
                2 => Point::new(a.x + (b.x - a.x) * u, a.y + (b.y - a.y) * u),
                3 => quad_at(a, b, c, u),
                _ => cubic_at(a, b, c, end, u),
            };
            let ends = used == 2 || k == 0 || k == 16;
            if ends && p.y > band.0 + slack && p.y < band.1 - slack && !holds(p.x - slack, p.x + slack) {
                return Ok(false);
            }
            if let Some(q) = before {
                for y in [band.0, band.1] {
                    let across = (q.y < y - slack && p.y > y + slack) || (q.y > y + slack && p.y < y - slack);
                    let (lo, hi) = (math::min(p.x, q.x) - sag, math::max(p.x, q.x) + sag);
                    if across && !holds(lo, hi) {
                        return Ok(false);
                    }
                }
            }
            before = Some(p);
        }
    }
    Ok(found.is_none_or(|(left, right)| left >= least - slack && right <= most + slack))
}

/// 残した矩形が、切れ目と範囲の端で分けた升の 1 つずつで、「どの切れ目にも入らない升だけを、ちょうど 1 つの矩形が覆う」か。
fn keep_holds(
    budget: &Budget<'_>,
    area: &crate::geom::Rect,
    cuts: &[crate::text::decor::InkCut],
    left: &[crate::geom::Rect],
) -> Result<bool, Error> {
    let mut xs: MVec<'_, f64> = MVec::new(budget);
    let mut ys: MVec<'_, f64> = MVec::new(budget);
    for r in cuts.iter().map(|c| c.rect()).chain([*area]) {
        budget.spend(cost::OP_STEP)?;
        for v in [r.x0, r.x1].into_iter().filter(|&v| v >= area.x0 && v <= area.x1) {
            xs.push(v)?;
        }
        for v in [r.y0, r.y1].into_iter().filter(|&v| v >= area.y0 && v <= area.y1) {
            ys.push(v)?;
        }
    }
    stable_sort(budget, xs.as_mut_slice(), |a, b| a.total_cmp(b).is_lt())?;
    stable_sort(budget, ys.as_mut_slice(), |a, b| a.total_cmp(b).is_lt())?;
    let covers =
        |r: &crate::geom::Rect, x: (f64, f64), y: (f64, f64)| r.x0 <= x.0 && r.x1 >= x.1 && r.y0 <= y.0 && r.y1 >= y.1;
    let within_area = |r: &crate::geom::Rect| r.x0 >= area.x0 && r.x1 <= area.x1 && r.y0 >= area.y0 && r.y1 <= area.y1;
    if !left.iter().all(|r| within_area(r) && r.has_area()) || (!area.has_area() && !left.is_empty()) {
        return Ok(false);
    }
    for (&y0, &y1) in ys.as_slice().iter().zip(ys.as_slice().iter().skip(1)) {
        for (&x0, &x1) in xs.as_slice().iter().zip(xs.as_slice().iter().skip(1)) {
            budget.spend(cost::OP_STEP)?;
            if y0 >= y1 || x0 >= x1 {
                continue;
            }
            let (mut cut, mut kept) = (false, 0u32);
            for c in cuts {
                budget.spend(1)?;
                cut |= covers(&c.rect(), (x0, x1), (y0, y1));
            }
            for r in left {
                budget.spend(1)?;
                kept = kept.saturating_add(u32::from(covers(r, (x0, x1), (y0, y1))));
            }
            if kept != u32::from(!cut) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

use crate::unicode::Bidi;

/// 規則を逐語に当てる書き方で、X9 で取り除いた字の段。
const NAIVE_REMOVED: u8 = u8::MAX;

/// 囲みの始めか（BD8）。
fn naive_initiator(b: Bidi) -> bool {
    use Bidi as B;
    matches!(b, B::Lri | B::Rli | B::Fsi)
}

/// BD9：囲みの始め `i` と対の PDI の番号を、後ろへ数えながら探す。
fn naive_matching_pdi(budget: &Budget<'_>, types: &[Bidi], i: usize) -> Result<Option<usize>, Error> {
    use Bidi as B;
    let mut open = 1u32;
    for (k, &b) in types.iter().enumerate().skip(i.saturating_add(1)) {
        budget.spend(1)?;
        match b {
            B::B => break,
            B::Lri | B::Rli | B::Fsi => open = open.saturating_add(1),
            B::Pdi => {
                open = open.saturating_sub(1);
                if open == 0 {
                    return Ok(Some(k));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}

/// P2・P3：`from` から `to` の前までの、囲みの外の初めの強い字が右から左か。`stop` なら段落の区切りで止まる（FSI の中）。
fn naive_first_strong(budget: &Budget<'_>, types: &[Bidi], from: usize, to: usize, stop: bool) -> Result<bool, Error> {
    use Bidi as B;
    let mut i = from;
    while i < to {
        budget.spend(1)?;
        let Some(&b) = types.get(i) else { break };
        match b {
            B::L => return Ok(false),
            B::R | B::Al => return Ok(true),
            B::B if stop => return Ok(false),
            B::Lri | B::Rli | B::Fsi => {
                // 対の PDI まで（なければ段落の終わりまで）飛ばす
                let next = types.iter().skip(i).position(|&b| b == B::B).and_then(|k| k.checked_add(i));
                match naive_matching_pdi(budget, types, i)?.or(next) {
                    Some(k) => i = k,
                    None => break,
                }
                continue;
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    Ok(false)
}

/// 積み上げの 1 段（X1）：段・上書きの向き（しなければ ON）・囲みか。
#[repr(C)]
#[derive(Clone, Copy)]
struct NaiveStatus {
    level: u8,
    forced: Bidi,
    isolate: bool,
}

impl crate::mem::Plain for NaiveStatus {}

/// 閉じるのを待つ開く括弧（BD16）。
#[repr(C)]
#[derive(Clone, Copy)]
struct NaiveOpen {
    close: char,
    at: u32,
}

impl crate::mem::Plain for NaiveOpen {}

/// 括弧の対（並びの中の番号）。
#[repr(C)]
#[derive(Clone, Copy)]
struct NaivePair {
    open: u32,
    close: u32,
}

impl crate::mem::Plain for NaivePair {}

/// UAX #9 の P2〜L1 を、規則 1 つにつき 1 度ずつ、その場で前後を探しながら当てる（`unicode::bidi::levels` を照らす相手）。段落の途中の
/// 段落の区切りと、取り除いた字の段は、`unicode::bidi` の頭に書いた決めのとおり。
fn naive_bidi<'b>(
    budget: &'b Budget<'b>,
    text: &[char],
    base: crate::unicode::bidi::Base,
) -> Result<(u8, MVec<'b, u8>), Error> {
    use crate::unicode::{bidi::Base, props};
    use Bidi as B;
    let mut original: MVec<'b, B> = MVec::new(budget);
    for &c in text {
        budget.spend(cost::UNICODE_PROPS)?;
        original.push(props(c).bidi())?;
    }
    let original = original.as_slice();
    let paragraph = match base {
        Base::Ltr => 0,
        Base::Rtl => 1,
        Base::Auto => u8::from(naive_first_strong(budget, original, 0, original.len(), false)?),
    };

    // X1〜X8
    let mut types: MVec<'b, B> = MVec::new(budget);
    types.append_slice(original)?;
    let mut level: MVec<'b, u8> = MVec::new(budget);
    level.resize_to(text.len(), NAIVE_REMOVED)?;
    let ground = NaiveStatus { level: paragraph, forced: B::On, isolate: false };
    let mut stack: MVec<'b, NaiveStatus> = MVec::new(budget);
    stack.push(ground)?;
    let (mut overflow_isolates, mut overflow_embeddings, mut valid_isolates) = (0u32, 0u32, 0u32);
    for (i, &b) in original.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let last = stack.last().copied().unwrap_or(ground);
        let least = |odd: bool| {
            let next = last.level.saturating_add(1);
            if (next % 2 == 1) == odd { next } else { next.saturating_add(1) }
        };
        let rtl = match b {
            B::Fsi => {
                let end = naive_matching_pdi(budget, original, i)?.unwrap_or(original.len());
                naive_first_strong(budget, original, i.saturating_add(1), end, true)?
            }
            _ => matches!(b, B::Rle | B::Rlo | B::Rli),
        };
        let new = least(rtl);
        let valid = new <= 125 && overflow_isolates == 0 && overflow_embeddings == 0;
        match b {
            // X2〜X5
            B::Rle | B::Lre | B::Rlo | B::Lro => {
                let forced = match b {
                    B::Rlo => B::R,
                    B::Lro => B::L,
                    _ => B::On,
                };
                if valid {
                    stack.push(NaiveStatus { level: new, forced, isolate: false })?;
                } else if overflow_isolates == 0 {
                    overflow_embeddings = overflow_embeddings.saturating_add(1);
                }
                continue;
            }
            // X7
            B::Pdf => {
                if overflow_isolates > 0 {
                } else if overflow_embeddings > 0 {
                    overflow_embeddings = overflow_embeddings.saturating_sub(1);
                } else if !last.isolate && stack.len() >= 2 {
                    stack.pop();
                }
                continue;
            }
            B::Bn => continue,
            // X6a
            B::Pdi => {
                if overflow_isolates > 0 {
                    overflow_isolates = overflow_isolates.saturating_sub(1);
                } else if valid_isolates > 0 {
                    overflow_embeddings = 0;
                    while stack.last().is_some_and(|s| !s.isolate) {
                        stack.pop();
                    }
                    stack.pop();
                    valid_isolates = valid_isolates.saturating_sub(1);
                }
            }
            // X8
            B::B => {
                stack.clear();
                stack.push(ground)?;
                (overflow_isolates, overflow_embeddings, valid_isolates) = (0, 0, 0);
            }
            _ => {}
        }
        // X5a〜X6a
        let last = stack.last().copied().unwrap_or(ground);
        if let (Some(l), Some(t)) = (level.get_mut(i), types.get_mut(i)) {
            *l = last.level;
            if last.forced != B::On {
                *t = last.forced;
            }
        }
        if naive_initiator(b) {
            if valid {
                valid_isolates = valid_isolates.saturating_add(1);
                stack.push(NaiveStatus { level: new, forced: B::On, isolate: true })?;
            } else {
                overflow_isolates = overflow_isolates.saturating_add(1);
            }
        }
    }

    // BD13：字ごとに、並びの番号（対の始めのある PDI は始めと同じ並び、ほかは、前の残る字と段が同じなら同じ並び）
    let mut sequence: MVec<'b, u32> = MVec::new(budget);
    sequence.resize_to(text.len(), u32::MAX)?;
    let mut count = 0u32;
    let mut previous: Option<usize> = None;
    for (i, &b) in original.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let Some(&l) = level.get(i).filter(|&&l| l != NAIVE_REMOVED) else { continue };
        let mut from = previous.filter(|&p| level.get(p) == Some(&l));
        if b == B::Pdi {
            for j in 0..i {
                if original.get(j).is_some_and(|&b| naive_initiator(b))
                    && naive_matching_pdi(budget, original, j)? == Some(i)
                {
                    from = Some(j);
                }
            }
        }
        let id = match from.and_then(|p| sequence.get(p)) {
            Some(&id) => id,
            None => {
                count = count.saturating_add(1);
                count.saturating_sub(1)
            }
        };
        if let Some(s) = sequence.get_mut(i) {
            *s = id;
        }
        previous = Some(i);
    }

    let explicit = {
        let mut v: MVec<'b, u8> = MVec::new(budget);
        v.append_slice(level.as_slice())?;
        v
    };
    let kept = |i: &usize| explicit.get(*i).copied().filter(|&l| l != NAIVE_REMOVED);
    for id in 0..count {
        let mut at: MVec<'b, u32> = MVec::new(budget);
        for (i, &s) in (0u32..).zip(sequence.as_slice()) {
            budget.spend(1)?;
            if s == id {
                at.push(i)?;
            }
        }
        let (Some(&first), Some(&last)) = (at.as_slice().first(), at.last()) else { continue };
        let (first, last) = (first as usize, last as usize);
        let own = kept(&first).unwrap_or(paragraph);
        // X10
        budget.spend(text.len() as u64)?;
        let before = (0..first).rev().find_map(|i| kept(&i)).unwrap_or(paragraph);
        let open = original.get(last).is_some_and(|&b| naive_initiator(b))
            && naive_matching_pdi(budget, original, last)?.is_none();
        let after = (last.saturating_add(1)..text.len()).find_map(|i| kept(&i)).filter(|_| !open);
        let side = |l: u8| if own.max(l) % 2 == 0 { B::L } else { B::R };
        let ends = (side(before), side(after.unwrap_or(paragraph)));
        naive_sequence(budget, text, at.as_slice(), types.as_mut_slice(), own, ends)?;
        // I1・I2
        for &i in at.as_slice() {
            budget.spend(cost::OP_STEP)?;
            if let (Some(l), Some(&t)) = (level.get_mut(i as usize), types.get(i as usize)) {
                *l = own.saturating_add(match (own % 2, t) {
                    (0, B::R) => 1,
                    (0, B::An | B::En) => 2,
                    (1, B::L | B::An | B::En) => 1,
                    _ => 0,
                });
            }
        }
    }

    // L1：空白と囲みの字は、後ろを見て、区切りか行の終わりまで同じ種類だけなら
    for (i, &b) in original.iter().enumerate() {
        let blank = |b: B| matches!(b, B::Ws | B::Lri | B::Rli | B::Fsi | B::Pdi);
        let reset = matches!(b, B::S | B::B)
            || (blank(b) && {
                budget.spend(text.len() as u64)?;
                let mut rest = original
                    .iter()
                    .skip(i)
                    .filter(|&&b| !blank(b) && !matches!(b, B::Lre | B::Rle | B::Lro | B::Rlo | B::Pdf | B::Bn));
                rest.next().is_none_or(|&b| matches!(b, B::S | B::B))
            });
        if reset && let Some(l) = level.get_mut(i) {
            *l = paragraph;
        }
    }
    // 取り除いた字：次の残る字、なければ段落の段
    let mut all: MVec<'b, u8> = MVec::new(budget);
    for i in 0..text.len() {
        budget.spend(text.len() as u64)?;
        let shown = |i: usize| level.get(i).copied().filter(|&l| l != NAIVE_REMOVED);
        let near = (i..text.len()).find_map(shown);
        all.push(near.unwrap_or(paragraph))?;
    }
    Ok((paragraph, all))
}

/// 並び 1 つ（`at` は字の番号）に W1〜W7・N0〜N2 を当てて、`types` を書き換える。
fn naive_sequence(
    budget: &Budget<'_>,
    text: &[char],
    at: &[u32],
    types: &mut [Bidi],
    own: u8,
    (sos, eos): (Bidi, Bidi),
) -> Result<(), Error> {
    use crate::unicode::{mirror, props};
    use Bidi as B;
    let n = at.len();
    let get = |types: &[B], k: usize| at.get(k).and_then(|&i| types.get(i as usize)).copied();
    let put = |types: &mut [B], k: usize, b: B| {
        if let Some(t) = at.get(k).and_then(|&i| types.get_mut(i as usize)) {
            *t = b;
        }
    };
    // `k` より前で、`want` に当たる初めの種類（なければ sos）
    let back = |types: &[B], k: usize, want: fn(B) -> bool| {
        budget.spend(k as u64)?;
        Ok::<B, Error>((0..k).rev().filter_map(|j| get(types, j)).find(|&b| want(b)).unwrap_or(sos))
    };
    let mut marks: MVec<'_, bool> = MVec::new(budget);
    for k in 0..n {
        marks.push(get(types, k) == Some(B::Nsm))?;
    }
    // W1
    for k in 0..n {
        budget.spend(cost::OP_STEP)?;
        if get(types, k) == Some(B::Nsm) {
            let prev = k.checked_sub(1).and_then(|p| get(types, p)).unwrap_or(sos);
            put(types, k, if naive_initiator(prev) || prev == B::Pdi { B::On } else { prev });
        }
    }
    // W2
    for k in 0..n {
        if get(types, k) == Some(B::En) && back(types, k, |b| matches!(b, B::L | B::R | B::Al))? == B::Al {
            put(types, k, B::An);
        }
    }
    // W3
    for k in 0..n {
        if get(types, k) == Some(B::Al) {
            put(types, k, B::R);
        }
    }
    // W4
    for k in 1..n {
        budget.spend(cost::OP_STEP)?;
        let (a, c) = (get(types, k.saturating_sub(1)), get(types, k.saturating_add(1)));
        match get(types, k) {
            Some(B::Es) if a == Some(B::En) && c == a => put(types, k, B::En),
            Some(B::Cs) if matches!(a, Some(B::En | B::An)) && c == a => put(types, k, a.unwrap_or(B::On)),
            _ => {}
        }
    }
    // W5：数字の後ろを前から、数字の前を後ろから
    for k in 1..n {
        budget.spend(cost::OP_STEP)?;
        if get(types, k) == Some(B::Et) && get(types, k.saturating_sub(1)) == Some(B::En) {
            put(types, k, B::En);
        }
    }
    for k in (0..n).rev() {
        budget.spend(cost::OP_STEP)?;
        if get(types, k) == Some(B::Et) && get(types, k.saturating_add(1)) == Some(B::En) {
            put(types, k, B::En);
        }
    }
    // W6
    for k in 0..n {
        budget.spend(cost::OP_STEP)?;
        if matches!(get(types, k), Some(B::Es | B::Et | B::Cs)) {
            put(types, k, B::On);
        }
    }
    // W7
    for k in 0..n {
        if get(types, k) == Some(B::En) && back(types, k, |b| matches!(b, B::L | B::R))? == B::L {
            put(types, k, B::L);
        }
    }

    // BD16
    let folded = |c: char| match c {
        '\u{2329}' => '\u{3008}',
        '\u{232a}' => '\u{3009}',
        c => c,
    };
    let mut stack: MVec<'_, NaiveOpen> = MVec::new(budget);
    let mut pairs: MVec<'_, NaivePair> = MVec::new(budget);
    for (k, &i) in (0u32..).zip(at) {
        budget.spend(cost::OP_STEP)?;
        let Some(&c) = text.get(i as usize).filter(|_| types.get(i as usize) == Some(&B::On)) else { continue };
        match props(c).bracket() {
            Some(true) if stack.len() == 63 => {
                pairs.clear();
                break;
            }
            Some(true) => stack.push(NaiveOpen { close: folded(mirror(c).unwrap_or(c)), at: k })?,
            Some(false) => {
                for depth in (0..stack.len()).rev() {
                    budget.spend(1)?;
                    if let Some(open) = stack.get(depth).filter(|s| s.close == folded(c)).map(|s| s.at) {
                        pairs.push(NaivePair { open, close: k })?;
                        stack.truncate(depth);
                        break;
                    }
                }
            }
            None => {}
        }
    }
    crate::mem::stable_sort(budget, pairs.as_mut_slice(), |a, b| a.open < b.open)?;
    // N0
    let direction = if own & 1 == 0 { B::L } else { B::R };
    let strong = |b: B| match b {
        B::En | B::An => B::R,
        b => b,
    };
    for &NaivePair { open, close } in pairs.as_slice() {
        let (open, close) = (open as usize, close as usize);
        budget.spend(n as u64)?;
        let has = |want: B| (open.saturating_add(1)..close).any(|k| get(types, k).map(strong) == Some(want));
        let set = if has(direction) {
            direction
        } else if has(B::L) || has(B::R) {
            strong(back(types, open, |b| matches!(b, B::L | B::R | B::En | B::An))?)
        } else {
            continue;
        };
        for k in [open, close] {
            put(types, k, set);
            let mut k = k.saturating_add(1);
            while marks.get(k) == Some(&true) {
                budget.spend(1)?;
                put(types, k, set);
                k = k.saturating_add(1);
            }
        }
    }
    // N1・N2
    let neutral = |b: Option<B>| matches!(b, Some(B::B | B::S | B::Ws | B::On | B::Lri | B::Rli | B::Fsi | B::Pdi));
    let mut k = 0usize;
    while k < n {
        budget.spend(cost::OP_STEP)?;
        let mut end = k;
        while neutral(get(types, end)) {
            budget.spend(1)?;
            end = end.saturating_add(1);
        }
        let before = k.checked_sub(1).and_then(|p| get(types, p)).map_or(sos, strong);
        let after = get(types, end).map_or(eos, strong);
        for j in k..end {
            put(types, j, if before == after { before } else { direction });
        }
        k = end.saturating_add(1);
    }
    Ok(())
}

/// L2 を逐語に：いちばん深い段から、いちばん浅い奇数の段まで、その段以上の続く並びを裏返す（`unicode::bidi::visual_order` を照らす相手）。
fn naive_order<'b>(budget: &'b Budget<'b>, levels: &[u8]) -> Result<MVec<'b, u32>, Error> {
    let mut order: MVec<'b, u32> = MVec::new(budget);
    for (i, _) in (0u32..).zip(levels) {
        order.push(i)?;
    }
    let deepest = levels.iter().copied().max().unwrap_or(0);
    let Some(lowest) = levels.iter().copied().filter(|l| l % 2 == 1).min() else { return Ok(order) };
    for level in (lowest..=deepest).rev() {
        budget.spend(levels.len() as u64)?;
        let deep = |at: &u32| levels.get(*at as usize).is_some_and(|&l| l >= level);
        for part in order.as_mut_slice().split_mut(|at| !deep(at)) {
            part.reverse();
        }
    }
    Ok(order)
}

/// 段落の向き（[`bidi_levels`] の引数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BidiBase {
    Ltr,
    Rtl,
    Auto,
}

/// `text`（段落 1 つ）の段落の段を返し、字ごとの段を順に渡す（`gen-unicode --check` が双方向の公式の試験と照らす）。
pub fn bidi_levels(text: &[char], base: BidiBase, out: &mut dyn FnMut(u8)) -> Result<u8, Error> {
    use crate::unicode::bidi::{Base, levels};
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let base = match base {
        BidiBase::Ltr => Base::Ltr,
        BidiBase::Rtl => Base::Rtl,
        BidiBase::Auto => Base::Auto,
    };
    let mut found = MVec::new(&budget);
    let paragraph = levels(&budget, text, base, &mut found)?;
    found.as_slice().iter().for_each(|&l| out(l));
    Ok(paragraph)
}

/// 段の並びの見た目の順を、左から渡す。
pub fn bidi_order(levels: &[u8], out: &mut dyn FnMut(u32)) -> Result<(), Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut order = MVec::new(&budget);
    crate::unicode::bidi::visual_order(&budget, levels, &mut order)?;
    order.as_slice().iter().for_each(|&i| out(i));
    Ok(())
}

// X1：弧長と、道の上の置き方

// V1：縦の書体の表

// ---- M5 の単位ごとの口（使う単位が、自分の見出しの下に足す）----

// U：字の区切り・分解と合成

/// [`unicode_ops`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnicodeOutcome {
    pub check: Check,
    /// 数えた確保の山・合計・回数（試験で、ヒープの実際の値と比べる）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    pub work: u64,
    pub limited: bool,
    pub cancelled: bool,
    /// 字の数・まとまりの数・NFD で増えた字の数・NFC で NFD から減った字の数
    pub chars: usize,
    pub clusters: usize,
    pub split: usize,
    pub joined: usize,
}

/// 頭の 1 バイトの旗：手間の上限を 2 バイト目で小さくする・残りを文字列でなく [`UNICODE_PICKS`] の番号の並びとして読む・大文字を
/// トルコ語で写す。
const UNICODE_LIMIT: u8 = 0x80;
const UNICODE_PICK: u8 = 0x40;
const UNICODE_TURKIC: u8 = 0x20;

/// 区切り・分解と合成の規則に当たりやすい字（番号で選ぶ）。
static UNICODE_PICKS: [char; 64] = [
    '\r',
    '\n',
    '\t',
    'a',
    'e',
    'i',
    '1',
    ' ',
    // ハングル：L・V・T・T（終わりの子音なしの番号）・LV・LVT
    '\u{1100}',
    '\u{1161}',
    '\u{11a8}',
    '\u{11a7}',
    '\u{ac00}',
    '\u{ac01}',
    '\u{d7a3}',
    '\u{1175}',
    // 結合の記号（クラス 230・230・230・220・202・216・1・240・7・8・9・10）
    '\u{300}',
    '\u{301}',
    '\u{308}',
    '\u{323}',
    '\u{327}',
    '\u{31b}',
    '\u{334}',
    '\u{345}',
    '\u{93c}',
    '\u{3099}',
    '\u{94d}',
    '\u{5b0}',
    // クラス 0 の結合の記号・分解する記号
    '\u{34f}',
    '\u{344}',
    '\u{f73}',
    '\u{f71}',
    // インド系：子音・子音・つながりの記号・後ろの母音・前の母音
    '\u{915}',
    '\u{937}',
    '\u{9cd}',
    '\u{995}',
    '\u{93e}',
    '\u{903}',
    '\u{9c7}',
    '\u{9be}',
    // 前に付く字・国旗・絵文字・肌の色・つなぎ
    '\u{600}',
    '\u{110bd}',
    '\u{1f1e6}',
    '\u{1f1ff}',
    '\u{1f468}',
    '\u{2764}',
    '\u{1f3fd}',
    '\u{200d}',
    '\u{fe0f}',
    '\u{200c}',
    '\u{e0020}',
    // 分解と合成：合成済み・1 字への分解・合成の除外・2 つ目もクラス 0
    '\u{e9}',
    '\u{1ed9}',
    '\u{212b}',
    '\u{958}',
    '\u{1d15e}',
    '\u{16d67}',
    '\u{16d63}',
    '\u{113c2}',
    '\u{1611e}',
    '\u{304b}',
    // 大文字
    '\u{df}',
    '\u{1f80}',
    '\u{ffff}',
];

/// 字のまとまりの区切り（`unicode::cluster`）・正準の分解と合成（`unicode::norm`）・大文字への写し（`unicode::case`）。頭の 2 バイトは
/// 旗と手間の上限、残りは UTF-8（壊れた所は U+FFFD）か、決まった字の番号の並び。確かめること：区切りがすき間なく全部を覆い、規則を
/// 1 つずつ後ろへ見る書き方と同じ・NFD と NFC が、逐語の書き方と同じで、くり返しても変わらず、互いに移り合う・手間と確保が `cost`
/// の式の内・1 回の払い・返しすぎ・大文字がそれ以上変わらない。
pub fn unicode_ops(data: &[u8]) -> UnicodeOutcome {
    unicode_ops_with(data, &Never)
}

/// [`unicode_ops`] を、渡した中止の印で回す。
pub fn unicode_ops_with(data: &[u8], cancel: &dyn Cancel) -> UnicodeOutcome {
    let flags = data.first().copied().unwrap_or(0);
    let limit = if flags & UNICODE_LIMIT != 0 {
        1u64.checked_shl(u32::from(data.get(1).copied().unwrap_or(0) % 24)).unwrap_or(u64::MAX)
    } else {
        1 << 40
    };
    let budget = Budget::new(Stage::Build, limit, 1 << 40, cancel);
    let mut out = UnicodeOutcome {
        check: Check::Ok,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        limited: false,
        cancelled: false,
        chars: 0,
        clusters: 0,
        split: 0,
        joined: 0,
    };
    let r = run_unicode_ops(&budget, data.get(2..).unwrap_or(&[]), flags, &mut out);
    out.check = match r {
        Ok(Check::Violation(v)) => Check::Violation(v),
        Err(Error::Limit(_)) if limit == 1 << 40 => Check::Violation("広い上限で断った"),
        _ if budget.over_released() || budget.bytes() != 0 => Check::Violation("数えた確保を返し違えた"),
        _ if budget.max_spend() >= CANCEL_INTERVAL => Check::Violation("1 回の払いが中止の間隔を超えた"),
        Err(Error::Limit(_)) => {
            out.limited = true;
            Check::Ok
        }
        Err(Error::Cancelled) => {
            out.cancelled = true;
            Check::Ok
        }
        Err(_) => Check::Violation("Limit・Cancelled でない誤り"),
        Ok(c) => c,
    };
    (out.charged_total, out.charges) = budget.charged();
    (out.counted_peak, out.work) = (budget.peak(), budget.work());
    out
}

fn run_unicode_ops<'b>(
    budget: &'b Budget<'b>,
    data: &[u8],
    flags: u8,
    out: &mut UnicodeOutcome,
) -> Result<Check, Error> {
    use crate::unicode::cluster::clusters;
    use crate::unicode::norm::{compose, decompose_step, nfc, nfd};
    use crate::unicode::{case, props};
    let mut text: MVec<'_, char> = MVec::new(budget);
    if flags & UNICODE_PICK != 0 {
        for &b in data {
            text.push(UNICODE_PICKS.get(usize::from(b % 64)).copied().unwrap_or('a'))?;
        }
    } else {
        for chunk in data.utf8_chunks() {
            for c in chunk.valid().chars() {
                text.push(c)?;
            }
            if !chunk.invalid().is_empty() {
                text.push(char::REPLACEMENT_CHARACTER)?;
            }
        }
    }
    let text = text.as_slice();
    let n = text.len() as u64;
    out.chars = text.len();

    let before = Before::of(budget);
    let mut found = MVec::new(budget);
    clusters(budget, text.iter().copied(), &mut found)?;
    if !before.within(budget, cost::unicode_clusters(n)) {
        return Ok(Check::Violation("区切る手間か確保が見積もりを超えた"));
    }
    out.clusters = found.len();
    let mut at = 0u32;
    for c in found.as_slice() {
        if c.start != at || c.end <= c.start {
            return Ok(Check::Violation("まとまりが空か、すき間か重なりがある"));
        }
        at = c.end;
    }
    if u64::from(at) != n {
        return Ok(Check::Violation("まとまりが終わりまで届かない"));
    }
    if text.len() <= 512 {
        let mut starts = found.as_slice().iter().map(|c| c.start as usize).peekable();
        for i in 0..text.len() {
            budget.spend(cost::OP_STEP)?;
            if starts.next_if_eq(&i).is_some() != naive_break(text, i) {
                return Ok(Check::Violation("区切りが、規則を後ろへ見る書き方と違う"));
            }
        }
    }

    let mut forms = [MVec::new(budget), MVec::new(budget)];
    let [d, c] = &mut forms;
    for (form, compose) in [(&mut *d, false), (&mut *c, true)] {
        let before = Before::of(budget);
        if compose {
            nfc(budget, text.iter().copied(), form)?
        } else {
            nfd(budget, text.iter().copied(), form)?
        }
        if !before.within(budget, cost::unicode_normalize(n)) {
            return Ok(Check::Violation("正規化の手間か確保が見積もりを超えた"));
        }
    }
    out.split = d.len().saturating_sub(text.len());
    out.joined = d.len().saturating_sub(c.len());
    if text.len() <= 256 {
        let naive = naive_nfd(budget, text)?;
        if naive.as_slice() != d.as_slice() {
            return Ok(Check::Violation("NFD が、逐語の書き方と違う"));
        }
        if naive_compose(budget, naive)?.as_slice() != c.as_slice() {
            return Ok(Check::Violation("NFC が、逐語の書き方と違う"));
        }
    }
    for from in [&*d, &*c] {
        let mut again = MVec::new(budget);
        nfd(budget, from.as_slice().iter().copied(), &mut again)?;
        if again.as_slice() != d.as_slice() {
            return Ok(Check::Violation("NFD をくり返すか、NFC から作ると変わる"));
        }
        again.clear();
        nfc(budget, from.as_slice().iter().copied(), &mut again)?;
        if again.as_slice() != c.as_slice() {
            return Ok(Check::Violation("NFC をくり返すか、NFD から作ると変わる"));
        }
    }

    let lang = if flags & UNICODE_TURKIC != 0 { case::CaseLang::of(b"tr") } else { case::CaseLang::of(data) };
    for &c in text {
        budget
            .spend(cost::UNICODE_PROPS + cost::UNICODE_DECOMPOSE + cost::UNICODE_COMPOSE + 5 * cost::UNICODE_UPPER)?;
        if let Some((a, Some(b))) = decompose_step(c)
            && compose(a, b).is_some_and(|x| x != c)
        {
            return Ok(Check::Violation("分解した 2 字が、ほかの字に合成される"));
        }
        let upper = case::upper(c, lang);
        if upper.as_slice().is_empty() || upper.as_slice().iter().any(|&u| case::upper(u, lang).changed(u)) {
            return Ok(Check::Violation("大文字がないか、大文字がさらに変わる"));
        }
        if props(c).scripts().next().is_none() {
            return Ok(Check::Violation("文字の種類がない"));
        }
    }
    Ok(Check::Ok)
}

/// `text` の `i` 番目の字の前で区切るか：UAX #29 の規則を、状態を持たずに、その場で後ろへ戻って見る（`unicode::cluster` を照らす相手）。
fn naive_break(text: &[char], i: usize) -> bool {
    use crate::unicode::{Break as B, Conjunct, Props, props};
    // `i` から `k` 字前の字
    let back = |k: usize| i.checked_sub(k).and_then(|j| text.get(j)).map(|&c| props(c));
    // `k` 字前から後ろへ、`skip` の字を飛ばした先の字
    let past = |mut k: usize, skip: fn(Props) -> bool| {
        while back(k).is_some_and(skip) {
            k = k.saturating_add(1);
        }
        back(k)
    };
    let (Some(p), Some(&next)) = (back(1), text.get(i)) else { return true };
    let next = props(next);
    let control = |b: B| matches!(b, B::Cr | B::Lf | B::Control);
    let (a, b) = (p.grapheme_break(), next.grapheme_break());
    if a == B::Cr && b == B::Lf {
        return false;
    }
    if control(a) || control(b) {
        return true;
    }
    let hangul = (a == B::L && matches!(b, B::L | B::V | B::Lv | B::Lvt))
        || (matches!(a, B::Lv | B::V) && matches!(b, B::V | B::T))
        || (matches!(a, B::Lvt | B::T) && b == B::T);
    if hangul || matches!(b, B::Extend | B::Zwj | B::SpacingMark) || a == B::Prepend {
        return false;
    }
    if next.conjunct() == Conjunct::Consonant
        && past(1, |p| p.conjunct() == Conjunct::Extend).is_some_and(|p| p.conjunct() == Conjunct::Linker)
    {
        return false;
    }
    if next.pictographic()
        && a == B::Zwj
        && past(2, |p| p.grapheme_break() == B::Extend).is_some_and(Props::pictographic)
    {
        return false;
    }
    let mut flags = 0usize;
    while back(flags.saturating_add(1)).is_some_and(|p| p.grapheme_break() == B::RegionalIndicator) {
        flags = flags.saturating_add(1);
    }
    !(b == B::RegionalIndicator && flags % 2 == 1)
}

/// NFD を逐語に：分解できる字がなくなるまで全体を 1 段ずつ分解し、隣り合う逆順の記号をなくなるまで入れ替える（UAX #15 と
/// Unicode の本文 §3.11 の並べ替え。`unicode::norm` を照らす相手）。
fn naive_nfd<'b>(budget: &'b Budget<'b>, text: &[char]) -> Result<MVec<'b, char>, Error> {
    use crate::unicode::{norm::decompose_step, props};
    let mut v = MVec::new(budget);
    v.append_slice(text)?;
    loop {
        let mut next = MVec::new(budget);
        let mut changed = false;
        for &c in v.as_slice() {
            budget.spend(cost::UNICODE_DECOMPOSE)?;
            match decompose_step(c) {
                None => next.push(c)?,
                Some((a, b)) => {
                    changed = true;
                    next.push(a)?;
                    if let Some(b) = b {
                        next.push(b)?;
                    }
                }
            }
        }
        v = next;
        if !changed {
            break;
        }
    }
    loop {
        let mut swapped = false;
        for i in 1..v.len() {
            budget.spend(cost::OP_STEP)?;
            if let Some([a, b]) = v.as_mut_slice().get_mut(i.saturating_sub(1)..=i)
                && props(*b).ccc() != 0
                && props(*b).ccc() < props(*a).ccc()
            {
                core::mem::swap(a, b);
                swapped = true;
            }
        }
        if !swapped {
            return Ok(v);
        }
    }
}

/// 合成を逐語に（Unicode の本文 §3.11 の D117）：前の字から順に、いちばん近い前のクラス 0 の字との間をその都度なめて、遮るものが
/// なく、合成した字があれば置き換える。
fn naive_compose<'b>(budget: &'b Budget<'b>, v: MVec<'b, char>) -> Result<MVec<'b, char>, Error> {
    use crate::unicode::{norm::compose, props};
    let mut out: MVec<'b, char> = MVec::new(budget);
    for &c in v.as_slice() {
        let class = props(c).ccc();
        let mut at = out.len();
        let mut blocked = false;
        let mut joined = false;
        while let Some(k) = at.checked_sub(1) {
            budget.spend(cost::OP_STEP)?;
            let Some(slot) = out.get_mut(k) else { break };
            let between = props(*slot).ccc();
            if between == 0 {
                if !blocked && let Some(x) = compose(*slot, c) {
                    *slot = x;
                    joined = true;
                }
                break;
            }
            blocked |= between >= class;
            at = k;
        }
        if !joined {
            out.push(c)?;
        }
    }
    Ok(out)
}

/// 字 1 つの属性の全部を、決まった順のバイトで渡す（`gen-unicode --check` が元のデータと照らす。並びは `unicode::describe`）。
pub fn unicode_describe(c: char, out: &mut dyn FnMut(&[u8])) {
    crate::unicode::describe(c, out);
}

/// `text` をまとまりに区切り、範囲（字の番号）を順に渡す（`gen-unicode --check` が GraphemeBreakTest と照らす）。
pub fn unicode_clusters(text: &[char], out: &mut dyn FnMut(u32, u32)) -> Result<(), Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut found = MVec::new(&budget);
    crate::unicode::cluster::clusters(&budget, text.iter().copied(), &mut found)?;
    for c in found.as_slice() {
        out(c.start, c.end);
    }
    Ok(())
}

/// `text` の NFC（`compose` が偽なら NFD）を順に渡す（`gen-unicode --check` が NormalizationTest と照らす）。
pub fn unicode_normalize(text: &[char], compose: bool, out: &mut dyn FnMut(char)) -> Result<(), Error> {
    use crate::unicode::norm::{nfc, nfd};
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut v = MVec::new(&budget);
    let chars = text.iter().copied();
    if compose {
        nfc(&budget, chars, &mut v)?
    } else {
        nfd(&budget, chars, &mut v)?
    }
    for &c in v.as_slice() {
        out(c);
    }
    Ok(())
}

// F：cmap・name・書体の選び方

/// 集まりの書体 1 つの、索引に入れた値（`sumie-tools` の `check-fonts` が、ほかの読み手の答えと照らす口）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceInfo {
    /// 渡されたファイルの番号と、その中の書体の番号
    pub source: u32,
    pub index: u32,
    pub upem: u16,
    pub glyphs: u16,
    /// 太さ（10〜1000）・幅（0.1%）・`post` の角度（16.16）
    pub weight: u16,
    pub stretch: u16,
    pub angle: i32,
    /// 太字の印（旗か様式の名前）・傾きの印・様式の名前が `Regular` か `Italic` か
    pub bold: bool,
    pub sloped: bool,
    pub plain: bool,
    /// 上と下の高さ（下は下向きに正）・x の高さ・大文字の高さ（0 は書いていない）
    pub ascent: i32,
    pub descent: i32,
    pub x_height: i16,
    pub cap_height: i16,
    /// 持つ字の範囲の数
    pub ranges: u32,
    /// どの字にも同じ字形を返す書体か（`cmap` の形 13 だけ）
    pub last_resort: bool,
    /// 可変の軸の数（可変でなければ 0）と、名前つきの実体の数
    pub axes: u16,
    pub instances: usize,
    /// 索引に置いた、登録済みの軸（`wght`・`wdth`・`slnt`・`ital`）の最小・既定・最大（16.16。ない軸は `None`）
    pub registered: [Option<[i32; 3]>; 4],
    /// `STAT` があるか
    pub stat: bool,
    /// 同じ家の書体の数（家の名前がなければ 0）
    pub family: usize,
}

/// 集まりの `face` 番目の書体の値（なければ `None`）。
pub fn font_face_info(set: &crate::FontSet, face: usize) -> Option<FaceInfo> {
    use crate::font::metrics::RegisteredAxis;
    let no = crate::font::FaceNo(u32::try_from(face).ok()?);
    let f = set.face(no)?;
    let (r, m) = (f.record(), f.record().metrics);
    let axis = |a| m.axis(a).map(|r| [r.min, r.default, r.max]);
    Some(FaceInfo {
        source: r.source,
        index: r.index,
        upem: r.upem,
        glyphs: r.glyphs,
        weight: m.weight,
        stretch: m.stretch,
        angle: m.angle,
        bold: m.bold,
        sloped: m.sloped,
        plain: m.plain,
        ascent: m.ascent,
        descent: m.descent,
        x_height: m.x_height,
        cap_height: m.cap_height,
        ranges: r.ranges,
        last_resort: r.cmap.last_resort,
        axes: m.axis_count,
        instances: f.fvar().map_or(0, |v| v.instances()),
        registered: [
            axis(RegisteredAxis::Weight),
            axis(RegisteredAxis::Width),
            axis(RegisteredAxis::Slant),
            axis(RegisteredAxis::Italic),
        ],
        stat: f.table(crate::font::sfnt::Table::Stat).is_some(),
        family: set.family(no).len(),
    })
}

/// 索引の名前を、種類（0 は家・1 は太さまで入った家・2 は PostScript）・小文字の名前・書体の番号で、1 組ずつ順に渡す。
pub fn font_names(set: &crate::FontSet, out: &mut dyn FnMut(u16, &[u8], u32)) {
    for (kind, name, faces) in set.names() {
        for f in faces {
            out(kind as u16, name, f.0);
        }
    }
}

/// 名前（種類は [`font_names`] と同じ番号）の書体の番号を、順に渡す。
pub fn font_named(set: &crate::FontSet, kind: u16, name: &[u8], out: &mut dyn FnMut(u32)) {
    use crate::font::name::NameKind;
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let kinds = [NameKind::Family, NameKind::Legacy, NameKind::Postscript];
    let Some(kind) = kinds.into_iter().find(|&k| k as u16 == kind) else { return };
    for f in set.named(&budget, kind, name).unwrap_or(&[]) {
        out(f.0);
    }
}

/// 書体と同じ家の書体の番号を、順に渡す（自分を含む）。
pub fn font_family(set: &crate::FontSet, face: usize, out: &mut dyn FnMut(u32)) {
    for f in set.family(crate::font::FaceNo(u32::try_from(face).unwrap_or(u32::MAX))) {
        out(f.0);
    }
}

/// 書体が字を持つか（索引を引く）。
pub fn font_has(set: &crate::FontSet, face: usize, c: char) -> bool {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let no = crate::font::FaceNo(u32::try_from(face).unwrap_or(u32::MAX));
    set.has(&budget, no, c).unwrap_or(false)
}

/// 書体の持つ字の範囲を、小さい順に渡す。
pub fn font_ranges(set: &crate::FontSet, face: usize, out: &mut dyn FnMut(u32, u32)) {
    let no = crate::font::FaceNo(u32::try_from(face).unwrap_or(u32::MAX));
    for r in set.ranges(no) {
        out(r.first, r.last);
    }
}

/// 書体の `cmap` が返す字形（索引を通さない）。
pub fn font_glyph(set: &crate::FontSet, face: usize, c: char) -> Option<u16> {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let f = set.face(crate::font::FaceNo(u32::try_from(face).ok()?))?;
    f.glyph(&budget, c).ok()?.map(|g| g.0)
}

/// 書体の異体字の組：持たなければ `None`、ふつうの字形と同じなら `Some(0)`。
pub fn font_variant(set: &crate::FontSet, face: usize, c: char, selector: char) -> Option<u16> {
    use crate::font::cmap::Variant;
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let f = set.face(crate::font::FaceNo(u32::try_from(face).ok()?))?;
    match f.variant(&budget, c, selector).ok()? {
        Variant::None => None,
        Variant::Default => Some(0),
        Variant::Glyph(g) => Some(g.0),
    }
}

/// 書体の可変の軸を、名前・最小・既定・最大（16.16）で順に渡す。
pub fn font_axes(set: &crate::FontSet, face: usize, out: &mut dyn FnMut([u8; 4], [i32; 3])) {
    let no = crate::font::FaceNo(u32::try_from(face).unwrap_or(u32::MAX));
    let Some(fvar) = set.face(no).and_then(|f| f.fvar()) else { return };
    for a in (0..fvar.axes()).filter_map(|i| fvar.axis(i)) {
        out(a.tag.0, [a.range.min, a.range.default, a.range.max]);
    }
}

/// 集まりを作り、払った手間と、数えた確保の山を返す（`check-fonts` の測り）。
pub fn font_set_cost(sources: &[crate::FontSource]) -> Result<(crate::FontSet, u64, u64), Error> {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let set = crate::FontSet::register(&budget, sources, u32::MAX)?;
    Ok((set, budget.work(), budget.peak()))
}

/// [`font_set`]・[`font_cmap`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontIndexOutcome {
    pub check: Check,
    /// 登録した書体の数と、飛ばしたものの数
    pub faces: usize,
    pub skipped: usize,
    /// 頭打ちを超えて飛ばした書体の数
    pub complex: usize,
    /// 照らした名前の数（[`font_set`]）と、引いて照らした字の数（[`font_cmap`]）
    pub names: usize,
    pub chars: usize,
    /// 数えた確保の山・合計・回数（照らしのために作った分を含む。試験で、ヒープの実際と比べる）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    /// 払った手間（1 つ目の集まりを作った分だけ）
    pub work: u64,
    /// 中止で止まったか
    pub cancelled: bool,
}

/// 1 つのファイルの書体の索引を作る手間の上限（表の一覧などの、書体ごとの分を除く）。歩数の頭打ち（`font::basic::MAX_FILE_STEPS`
/// 歩）に、1 歩で書く分（範囲・文字）と、名前の並べ替えを足したもの。
pub const FONT_FILE_WORK: u64 = 1 << 27;

/// フォントのファイルの並びを集まりにして、名前・寸法・持つ字の範囲を、別の書き方で読み直した値と照らす（M5 の単位 F の対象
/// `font_set`）。ほかに確かめること：どのファイルも、1 つだけ渡したときと同じ索引になる・手間が上限の内・持ち続ける量が数えた量と
/// 同じ。
pub fn font_set(sources: &[crate::FontSource]) -> FontIndexOutcome {
    font_set_with(sources, &Never)
}

/// [`font_set`] を、渡した中止の印で回す。
pub fn font_set_with(sources: &[crate::FontSource], cancel: &dyn Cancel) -> FontIndexOutcome {
    font_index(sources, cancel, run_font_set)
}

/// フォントのファイル 1 つを集まりにして、字を引いた答えと、書体が字を持つかを、別の書き方で読み直した値と照らす（M5 の単位 F の
/// 対象 `font_cmap`）。引く字は、持つ字の範囲と `cmap` の区切りの端のまわりと、決まった字。
pub fn font_cmap(source: &crate::FontSource) -> FontIndexOutcome {
    font_index(core::slice::from_ref(source), &Never, run_font_cmap)
}

type RunIndex = for<'b> fn(
    &'b Budget<'b>,
    &'b Budget<'b>,
    &[crate::FontSource],
    &crate::FontSet,
    &mut FontIndexOutcome,
) -> Result<Check, Error>;

fn font_index(sources: &[crate::FontSource], cancel: &dyn Cancel, run: RunIndex) -> FontIndexOutcome {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, cancel);
    let again = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let mut out = FontIndexOutcome {
        check: Check::Ok,
        faces: 0,
        skipped: 0,
        complex: 0,
        names: 0,
        chars: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    let built = crate::FontSet::register(&budget, sources, u32::MAX);
    out.work = budget.work();
    let result = built.and_then(|set| {
        out.faces = set.faces().len();
        out.skipped = set.report().skipped().len();
        out.complex = set.report().skipped().filter(|s| s.reason == crate::SkipReason::TooComplex).count();
        // 書体ごとの、頭の決まった分と、表の一覧と、並びに足す分（font_sfnt と同じ式）
        let tried = (out.faces as u64).saturating_add(out.skipped as u64);
        if budget.bytes() != set.held_bytes() {
            return Ok(Check::Violation("集まりの持ち続ける量が、数えた量と違う"));
        }
        let files = (sources.len() as u64).saturating_mul(FONT_FILE_WORK.saturating_add(512));
        if out.work > font_faces_work(tried).saturating_add(files) {
            return Ok(Check::Violation("集まりを作る手間が、ファイル 1 つの上限を超えた"));
        }
        run(&budget, &again, sources, &set, &mut out)
    });
    match result {
        Ok(c) => out.check = c,
        Err(Error::Cancelled) => out.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => out.check = Check::Violation("上限がないのに、フォントの索引が誤りを返した"),
    }
    if out.check == Check::Ok {
        if budget.over_released() || again.over_released() {
            out.check = Check::Violation("フォントの索引で、数えた量より多く返した");
        } else if budget.max_spend().max(again.max_spend()) >= CANCEL_INTERVAL {
            out.check = Check::Violation("フォントの索引の 1 回の払いが中止の間隔以上");
        }
    }
    let ((total, count), (total2, count2)) = (budget.charged(), again.charged());
    FontIndexOutcome {
        counted_peak: budget.peak().saturating_add(again.peak()),
        charged_total: total.saturating_add(total2),
        charges: count.saturating_add(count2),
        ..out
    }
}

/// 書体 `tried` 個の、頭と表の一覧を読んで並びに足す手間の上限。
fn font_faces_work(tried: u64) -> u64 {
    let lines = u64::from(crate::font::sfnt::MAX_TABLES).saturating_mul(cost::OP_STEP);
    tried.saturating_mul(cost::FONT_FACE.saturating_add(lines).saturating_add(512)).saturating_add(512)
}

fn run_font_set<'b>(
    budget: &'b Budget<'b>,
    again: &'b Budget<'b>,
    sources: &[crate::FontSource],
    set: &crate::FontSet,
    out: &mut FontIndexOutcome,
) -> Result<Check, Error> {
    use crate::font::FaceNo;
    use crate::font::name::NameKind;
    let number = |k: usize| FaceNo(u32::try_from(k).unwrap_or(u32::MAX));
    // ファイル 1 つずつの集まりを並べたものと同じ
    let (mut faces, mut skipped) = (0usize, set.report().skipped());
    for (source, no) in sources.iter().zip(0u32..) {
        let one = crate::FontSet::register(again, core::slice::from_ref(source), u32::MAX)?;
        for m in 0..one.faces().len() {
            let k = faces;
            faces = faces.saturating_add(1);
            let (Some(a), Some(b)) = (one.face(number(m)), set.face(number(k))) else {
                return Ok(Check::Violation("ファイルを並べたら、書体の数が違う"));
            };
            let (a, b) = (a.record(), b.record());
            if (a.tables, a.index, a.cmap, a.metrics) != (b.tables, b.index, b.cmap, b.metrics)
                || one.ranges(number(m)) != set.ranges(number(k))
                || b.source != no
            {
                return Ok(Check::Violation("ファイルを並べたら、書体の索引が変わった"));
            }
        }
        for x in one.report().skipped() {
            if skipped.next() != Some(x) {
                return Ok(Check::Violation("ファイルを並べたら、飛ばした書体が変わった"));
            }
        }
    }
    if faces != set.faces().len() || skipped.next().is_some() {
        return Ok(Check::Violation("ファイルを並べたら、書体の数が違う"));
    }
    for k in 0..faces {
        let Some(face) = set.face(number(k)) else { return Ok(Check::Violation("登録した書体が読めない")) };
        let r = face.record();
        let file = usize::try_from(r.source).ok().and_then(|n| sources.get(n)).map_or(&[][..], |s| (*s.data).as_ref());
        if let Some(what) = naive_metrics_differ(file, r, naive_style(file, r.index, again)?) {
            return Ok(Check::Violation(what));
        }
        // 範囲は小さい順・重ならない・隣り合わない・字だけ
        let mut last: Option<u32> = None;
        for x in set.ranges(number(k)) {
            let after = last.is_none_or(|l| x.first > l.saturating_add(1));
            if !after || x.first > x.last || char::from_u32(x.first).is_none() || char::from_u32(x.last).is_none() {
                return Ok(Check::Violation("持つ字の範囲の並びが崩れた"));
            }
            if x.first < 0xd800 && x.last > 0xdfff {
                return Ok(Check::Violation("持つ字の範囲に、サロゲートが入った"));
            }
            last = Some(x.last);
        }
        // 書体の名前の 1 つずつが、索引にある
        let mut name: MVec<'_, u8> = MVec::new(again);
        let mut has_family = false;
        for i in 0..naive_name_count(file, r.index) {
            has_family = has_family || naive_name(file, r.index, i, &mut name)? == Some(16);
        }
        // まとめる家の名前：英語の家の名前の最初、なければ家の名前の最初
        let mut main: Option<(u64, bool)> = None;
        for i in 0..naive_name_count(file, r.index) {
            let id = naive_name(file, r.index, i, &mut name)?;
            if id == Some(if has_family { 16 } else { 1 }) {
                let english = naive_english(file, r.index, i);
                main = main.filter(|m| m.1 || !english).or(Some((i, english)));
            }
        }
        name.clear();
        if let Some((i, _)) = main {
            naive_name(file, r.index, i, &mut name)?;
        }
        let row = usize::try_from(r.family).ok().and_then(|n| set.names().nth(n));
        if row.map(|(kind, name, _)| (kind, name)) != main.map(|_| (NameKind::Family, name.as_slice())) {
            return Ok(Check::Violation("まとめる家の名前が、読み直したものと違う"));
        }
        // 今の言語の並びに ID 16 があるか（並びの頭で 1 度だけ見る）
        let mut typographic = false;
        for i in 0..naive_name_count(file, r.index) {
            let language = |i: u64| naive_language(file, r.index, i);
            if i.checked_sub(1).is_none_or(|before| language(before) != language(i)) {
                typographic = naive_typographic(file, r.index, i);
            }
            let kind = match naive_name(file, r.index, i, &mut name)? {
                Some(16) => NameKind::Family,
                Some(1) if !has_family => NameKind::Family,
                // 家の名前と同じなら、家の名前だけに入る。同じ言語に ID 16 のないものは、家の名前になる
                Some(1) => {
                    let family = set.named(budget, NameKind::Family, name.as_slice())?.contains(&number(k));
                    if !typographic && !family {
                        return Ok(Check::Violation("ID 16 のない言語の ID 1 が、家の名前にない"));
                    }
                    if family {
                        continue;
                    }
                    NameKind::Legacy
                }
                Some(6) => NameKind::Postscript,
                _ => continue,
            };
            out.names = out.names.saturating_add(1);
            if !set.named(budget, kind, name.as_slice())?.contains(&number(k)) {
                return Ok(Check::Violation("書体の名前が、索引にない"));
            }
            if kind == NameKind::Family && !set.family(number(k)).contains(&number(k)) {
                return Ok(Check::Violation("同じ家の書体の並びに、自分がない"));
            }
        }
    }
    naive_names_back(sources, again, set)
}

/// 索引の名前の並びの形と、名前ごとの書体が本当にその名前を持つか。
fn naive_names_back(sources: &[crate::FontSource], again: &Budget<'_>, set: &crate::FontSet) -> Result<Check, Error> {
    use crate::font::name::NameKind;
    let mut before: Option<(NameKind, &[u8])> = None;
    // 名前の数 × 記録の数が大きすぎる入力は、並びの形だけを見る
    let mut left = 1u64 << 18;
    let mut held: MVec<'_, u8> = MVec::new(again);
    for (kind, name, faces) in set.names() {
        if before.is_some_and(|b| b >= (kind, name)) || name.is_empty() || name.iter().any(u8::is_ascii_uppercase) {
            return Ok(Check::Violation("索引の名前の並びが崩れた"));
        }
        if core::str::from_utf8(name).is_err() || faces.is_empty() {
            return Ok(Check::Violation("索引の名前が UTF-8 でないか、書体がない"));
        }
        if !faces.iter().zip(faces.iter().skip(1)).all(|(a, b)| a < b) {
            return Ok(Check::Violation("同じ名前の書体が、渡した順でない"));
        }
        before = Some((kind, name));
        for &no in faces {
            let Some((index, from)) = set.face(no).map(|f| (f.record().index, f.record().source)) else {
                return Ok(Check::Violation("索引の名前の書体がない"));
            };
            let file = usize::try_from(from).ok().and_then(|n| sources.get(n)).map_or(&[][..], |s| (*s.data).as_ref());
            let count = naive_name_count(file, index);
            left = left.saturating_sub(count.saturating_add(1));
            if left == 0 {
                return Ok(Check::Ok);
            }
            let mut found = false;
            for i in 0..count {
                let id = naive_name(file, index, i, &mut held)?;
                let fits = match kind {
                    NameKind::Family => matches!(id, Some(16 | 1)),
                    NameKind::Legacy => id == Some(1),
                    NameKind::Postscript => id == Some(6),
                };
                found = found || fits && held.as_slice() == name;
            }
            if !found {
                return Ok(Check::Violation("索引の名前が、書体の表にない"));
            }
        }
    }
    Ok(Check::Ok)
}

/// `name` の記録の数。
fn naive_name_count(file: &[u8], index: u32) -> u64 {
    let Some((lo, hi)) = naive_table(file, index, b"name") else { return 0 };
    let claimed = naive_num(file, hi, lo.saturating_add(2), 2).unwrap_or(0);
    claimed.min(hi.saturating_sub(lo.saturating_add(6)) / 12)
}

/// 英語の様式の名前（ID 17 の最初、なければ ID 2 の最初）が、太字・傾きの言葉を含むかと、`Regular` か `Italic` そのものか。
fn naive_style(file: &[u8], index: u32, budget: &Budget<'_>) -> Result<[bool; 3], Error> {
    let mut name: MVec<'_, u8> = MVec::new(budget);
    for id in [17, 2] {
        for i in 0..naive_name_count(file, index) {
            if naive_name(file, index, i, &mut name)? != Some(id) || !naive_english(file, index, i) {
                continue;
            }
            let text = core::str::from_utf8(name.as_slice()).unwrap_or("");
            let any = |words: &[&str]| words.iter().any(|w| text.contains(w));
            let (bold, sloped) = (any(&["bold", "black", "heavy"]), any(&["italic", "oblique", "inclined"]));
            return Ok([bold, sloped, text == "regular" || text == "italic"]);
        }
    }
    Ok([false; 3])
}

/// `name` の `i` 番目の記録が英語か。
fn naive_english(file: &[u8], index: u32, i: u64) -> bool {
    let Some((lo, hi)) = naive_table(file, index, b"name") else { return false };
    let row = lo.saturating_add(6).saturating_add(i.saturating_mul(12));
    let n = |k: u64| naive_num(file, hi, row.saturating_add(k), 2);
    matches!((n(0), n(4)), (Some(3), Some(0x409)) | (Some(0 | 1), Some(0)))
}

/// `name` の `i` 番目の記録の言語（platform・符号化・言語をつないだ数）。
fn naive_language(file: &[u8], index: u32, i: u64) -> Option<u64> {
    let (lo, hi) = naive_table(file, index, b"name")?;
    naive_num(file, hi, lo.saturating_add(6).saturating_add(i.saturating_mul(12)), 6)
}

/// `name` の `i` 番目の記録から続く、同じ言語の記録の中に、ID 16 があるか（文字が読めなくてもよい）。
fn naive_typographic(file: &[u8], index: u32, i: u64) -> bool {
    let Some((lo, hi)) = naive_table(file, index, b"name") else { return false };
    let id = |k: u64| naive_num(file, hi, lo.saturating_add(12).saturating_add(k.saturating_mul(12)), 2);
    let own = naive_language(file, index, i);
    (i..naive_name_count(file, index)).take_while(|&k| naive_language(file, index, k) == own).any(|k| id(k) == Some(16))
}

/// `name` の `i` 番目の記録の文字を、小文字の UTF-8 で `out` に書く。使わない ID か読めない名前なら `None`。
fn naive_name(file: &[u8], index: u32, i: u64, out: &mut MVec<'_, u8>) -> Result<Option<u64>, Error> {
    out.clear();
    let Some((lo, hi)) = naive_table(file, index, b"name") else { return Ok(None) };
    let row = lo.saturating_add(6).saturating_add(i.saturating_mul(12));
    let n = |k: u64| naive_num(file, hi, row.saturating_add(k.saturating_mul(2)), 2).unwrap_or(u64::MAX);
    let (platform, id, len) = (n(0), n(3), n(4));
    if !matches!(id, 1 | 2 | 6 | 16 | 17) || !matches!(platform, 0 | 1 | 3) {
        return Ok(None);
    }
    let Some(store) = naive_num(file, hi, lo.saturating_add(4), 2) else { return Ok(None) };
    let at = lo.saturating_add(store).saturating_add(n(5));
    if len == 0 || at.saturating_add(len) > hi {
        return Ok(None);
    }
    let byte = |k: u64| naive_num(file, hi, at.saturating_add(k), 1).unwrap_or(0) as u32;
    let mut put = |c: char| -> Result<(), Error> {
        let c = if c.is_ascii_uppercase() { char::from_u32(u32::from(c).saturating_add(32)).unwrap_or(c) } else { c };
        let (bytes, len) = crate::css::select::utf8_pub(c.into());
        out.append_slice(bytes.get(..len).unwrap_or(&[]))
    };
    if platform == 1 && n(1) != 0 {
        // 古い Mac の文字コードは、表にある名前だけ
        let same = |raw: &[u8]| raw.len() as u64 == len && (0..).zip(raw).all(|(k, &b)| byte(k) == u32::from(b));
        for (encoding, raw, name) in crate::font::name::MAC_NAMES {
            if u64::from(encoding) == n(1) && same(raw) {
                for c in name.chars() {
                    put(c)?;
                }
                return Ok(Some(id));
            }
        }
        return Ok(None);
    }
    if platform == 1 {
        for k in 0..len {
            put(char::from_u32(crate::font::cmap::mac_char(byte(k) as u8)).unwrap_or('?'))?;
        }
        return Ok(Some(id));
    }
    let units = (0..len / 2).map(|k| {
        byte(k.saturating_mul(2)).saturating_mul(256).saturating_add(byte(k.saturating_mul(2).saturating_add(1))) as u16
    });
    for c in char::decode_utf16(units) {
        let Ok(c) = c else { return Ok(None) };
        put(c)?;
    }
    Ok(if len.is_multiple_of(2) { Some(id) } else { None })
}

/// 寸法を読み直した値と照らす（違うものがあれば、その説明）。
fn naive_metrics_differ(file: &[u8], r: &crate::font::basic::FaceRecord, style: [bool; 3]) -> Option<&'static str> {
    use crate::font::metrics::RegisteredAxis as A;
    let read = |tag: &[u8; 4], at: u64, n: u64| {
        let (lo, hi) = naive_table(file, r.index, tag)?;
        naive_num(file, hi, lo.saturating_add(at), n)
    };
    let signed = |tag: &[u8; 4], at: u64, n: u64| naive_signed(read(tag, at, n).unwrap_or(0), n);
    let m = r.metrics;
    let hhea = (signed(b"hhea", 4, 2), signed(b"hhea", 6, 2));
    let typo = (signed(b"OS/2", 68, 2), signed(b"OS/2", 70, 2));
    let win = (read(b"OS/2", 74, 2).unwrap_or(0).cast_signed(), read(b"OS/2", 76, 2).unwrap_or(0).cast_signed());
    let (up, down) = match (hhea.0 > 0, typo.0 > 0, win.0 > 0) {
        (true, _, _) => hhea,
        (_, true, _) => typo,
        (_, _, true) => win,
        _ => (0, 0),
    };
    if (i64::from(m.ascent), i64::from(m.descent)) != (up, down.saturating_abs()) {
        return Some("上と下の高さが、読み直したものと違う");
    }
    let small = |at| if read(b"OS/2", 0, 2).unwrap_or(0) >= 2 { signed(b"OS/2", at, 2).max(0) } else { 0 };
    if (i64::from(m.x_height), i64::from(m.cap_height)) != (small(86), small(88)) {
        return Some("x の高さか大文字の高さが、読み直したものと違う");
    }
    let class = read(b"OS/2", 6, 2).unwrap_or(5);
    let wide = [1000, 500, 625, 750, 875, 1000, 1125, 1250, 1500, 2000];
    if usize::try_from(class).ok().and_then(|c| wide.get(c)).unwrap_or(&1000) != &m.stretch {
        return Some("幅が、読み直したものと違う");
    }
    let flags = (read(b"head", 44, 2).unwrap_or(0), read(b"OS/2", 62, 2).unwrap_or(0));
    let unwritten = if flags.0 & 1 != 0 { 700 } else { 400 };
    let weight = read(b"OS/2", 4, 2).map_or(unwritten, |w| if (10..=1000).contains(&w) { w } else { 400 });
    if weight != u64::from(m.weight) {
        return Some("太さが、読み直したものと違う");
    }
    let [bold, sloped, plain] = style;
    let bold = bold || flags.0 & 1 != 0 || flags.1 & 32 != 0;
    let sloped = sloped || flags.0 & 2 != 0 || flags.1 & 0x201 != 0;
    if [bold, sloped, plain] != [m.bold, m.sloped, m.plain] {
        return Some("太字・傾き・ふつうの名前の印が、読み直したものと違う");
    }
    if i64::from(m.angle) != signed(b"post", 4, 4) {
        return Some("傾きの角度が、読み直したものと違う");
    }
    // 可変の軸
    let (start, count, size) = (read(b"fvar", 4, 2), read(b"fvar", 8, 2), read(b"fvar", 10, 2));
    let (start, count, size) = (start.unwrap_or(0), count.unwrap_or(0), size.unwrap_or(0));
    let end = start.saturating_add(count.saturating_mul(size));
    let there = naive_table(file, r.index, b"fvar").is_some_and(|(lo, hi)| lo.saturating_add(end) <= hi);
    let variable = there
        && read(b"fvar", 0, 2) == Some(1)
        && (1..=64).contains(&count)
        && size >= 20
        && read(b"fvar", 14, 2).is_some();
    if u64::from(m.axis_count) != if variable { count } else { 0 } {
        return Some("可変の軸の数が、読み直したものと違う");
    }
    for (a, tag) in [(A::Weight, b"wght"), (A::Width, b"wdth"), (A::Slant, b"slnt"), (A::Italic, b"ital")] {
        let found = (0..u64::from(m.axis_count))
            .map(|k| start.saturating_add(k.saturating_mul(size)))
            .find(|&at| read(b"fvar", at, 4) == Some(u32::from_be_bytes(*tag).into()))
            .map(|at| [4, 8, 12].map(|k| signed(b"fvar", at.saturating_add(k), 4)));
        let want = found.map(
            |[min, default, max]| {
                if min > default || default > max { [default; 3] } else { [min, default, max] }
            },
        );
        if m.axis(a).map(|x| [x.min, x.default, x.max].map(i64::from)) != want {
            return Some("登録済みの軸の範囲が、読み直したものと違う");
        }
    }
    None
}

/// 読み直しで使う `cmap` の副表：ファイルの中の始まり・`cmap` の終わり・形。
type NaiveSub = (u64, u64, u64);

/// `cmap` の副表を、組と形で探す（同じ組なら前のもの）。
fn naive_sub(file: &[u8], index: u32, want: (u64, u64), forms: &[u64]) -> Option<NaiveSub> {
    let (lo, hi) = naive_table(file, index, b"cmap")?;
    for k in 0..naive_num(file, hi, lo.saturating_add(2), 2)? {
        let row = lo.saturating_add(4).saturating_add(k.saturating_mul(8));
        let at = naive_num(file, hi, row.saturating_add(4), 4)?;
        let pair = (naive_num(file, hi, row, 2)?, naive_num(file, hi, row.saturating_add(2), 2)?);
        if pair != want || at == 0 {
            continue;
        }
        let at = lo.saturating_add(at);
        if let Some(form) = naive_num(file, hi, at, 2).filter(|f| forms.contains(f)) {
            return Some((at, hi, form));
        }
    }
    None
}

/// 副表の `k` 番目の区切りの（始め, 終わり, 残りの数 2 つ）。手元に全部がなければ `None`。
fn naive_segment(file: &[u8], (at, hi, form): NaiveSub, k: u64) -> Option<(u64, u64, u64, u64)> {
    let n = |k: u64, size: u64| naive_num(file, hi, at.saturating_add(k), size);
    match form {
        0 if k == 0 => Some((0, 255, 0, 0)),
        6 if k == 0 => {
            let (first, count) = (n(6, 2)?, n(8, 2)?);
            if count == 0 {
                None
            } else {
                Some((first, first.saturating_add(count).saturating_sub(1).min(0xffff), 0, 0))
            }
        }
        4 => {
            let all = n(6, 2)? / 2;
            if k >= all {
                return None;
            }
            let column = |c: u64, extra: u64| {
                n(
                    14u64
                        .saturating_add(extra)
                        .saturating_add(c.saturating_mul(all))
                        .saturating_add(k.saturating_mul(2)),
                    2,
                )
            };
            Some((column(2, 2)?, column(0, 0)?, column(4, 2)?, column(6, 2)?))
        }
        12 | 13 => {
            let row = 16u64.saturating_add(k.saturating_mul(12));
            if k >= n(12, 4)? {
                return None;
            }
            Some((n(row, 4)?, n(row.saturating_add(4), 4)?, n(row.saturating_add(8), 4)?, 0))
        }
        _ => None,
    }
}

/// 副表の字 `c` の字形（頭から順に、終わりが `c` 以上の最初の区切り。終わりの字が減ったら、そこから後ろは読まない）。
fn naive_pick(file: &[u8], sub: NaiveSub, c: u64) -> u64 {
    let (at, hi, form) = sub;
    let n = |k: u64, size: u64| naive_num(file, hi, at.saturating_add(k), size).unwrap_or(0);
    let (mut k, mut before) = (0u64, 0u64);
    while let Some((first, last, a, b)) = naive_segment(file, sub, k) {
        if last < before {
            return 0;
        }
        before = last;
        if c > last {
            k = k.saturating_add(1);
            continue;
        }
        let Some(i) = c.checked_sub(first) else { return 0 };
        return match form {
            0 => n(i.saturating_add(6), 1),
            6 => n(i.saturating_mul(2).saturating_add(10), 2),
            4 if b == 0 => c.saturating_add(a) % 0x1_0000,
            4 => {
                let place = 16u64.saturating_add((n(6, 2) / 2).saturating_mul(6)).saturating_add(k.saturating_mul(2));
                match n(place.saturating_add(b).saturating_add(i.saturating_mul(2)), 2) {
                    0 => 0,
                    g => g.saturating_add(a) % 0x1_0000,
                }
            }
            12 => a.saturating_add(i),
            _ => a,
        };
    }
    0
}

/// 書体の `cmap` の使う副表（主な副表・Mac Roman か・形 13 か・記号用の副表）。
fn naive_cmap(file: &[u8], index: u32) -> Option<(NaiveSub, bool, bool, Option<NaiveSub>)> {
    const ORDER: [(u64, u64); 10] = [(3, 10), (0, 6), (0, 4), (3, 1), (0, 3), (0, 2), (0, 1), (0, 0), (3, 0), (1, 0)];
    let symbol = naive_sub(file, index, (3, 0), &[0, 4, 6, 12]);
    for (forms, last) in [(&[0u64, 4, 6, 12][..], false), (&[13][..], true)] {
        for pair in ORDER {
            if let Some(sub) = naive_sub(file, index, pair, forms) {
                return Some((sub, pair == (1, 0), last, symbol));
            }
        }
    }
    None
}

/// 字形に絵（`sbix`）があるか。
fn naive_picture(file: &[u8], index: u32, g: u64) -> bool {
    let Some((lo, hi)) = naive_table(file, index, b"sbix") else { return false };
    let n = |at: u64| naive_num(file, hi, at, 4);
    for k in 0..n(lo.saturating_add(4)).unwrap_or(0) {
        let Some(o) = n(lo.saturating_add(8).saturating_add(k.saturating_mul(4))) else { return false };
        let at = lo.saturating_add(o).saturating_add(4).saturating_add(g.saturating_mul(4));
        if let (Some(a), Some(b)) = (n(at), n(at.saturating_add(4)))
            && a < b
        {
            return true;
        }
    }
    false
}

/// 照らす書体の数と、書体ごとに読み直しで見る区切りの数（字の数 × 区切りの数）の上限。
const CMAP_FACES: usize = 4;
const CMAP_PROBES: u64 = 1 << 19;

fn run_font_cmap<'b>(
    budget: &'b Budget<'b>,
    again: &'b Budget<'b>,
    sources: &[crate::FontSource],
    set: &crate::FontSet,
    out: &mut FontIndexOutcome,
) -> Result<Check, Error> {
    use crate::font::FaceNo;
    let file = sources.first().map_or(&[][..], |s| (*s.data).as_ref());
    for no in (0u32..).map(FaceNo).take(set.faces().len().min(CMAP_FACES)) {
        let Some(face) = set.face(no) else { return Ok(Check::Violation("登録した書体が読めない")) };
        let r = face.record();
        let naive = naive_cmap(file, r.index);
        if r.cmap.last_resort != naive.is_some_and(|n| n.2) {
            return Ok(Check::Violation("形 13 だけの書体かどうかが、読み直したものと違う"));
        }
        let outlines = [b"glyf", b"loca"].iter().all(|t| naive_table(file, r.index, t).is_some())
            || naive_table(file, r.index, b"CFF ").is_some();
        // 引く字：決まった字と、持つ字の範囲の端と、区切りの端のまわり
        let mut probe: MVec<'_, u32> = MVec::new(again);
        probe
            .append_slice(&[0, 0x20, 0x41, 0x7f, 0xa0, 0xff, 0x100, 0x2022, 0x20ac, 0xd7ff, 0xe000, 0xf020, 0xf041])?;
        probe.append_slice(&[0xf0ff, 0xfffe, 0xffff, 0x1_0000, 0x1_f600, 0x10_ffff])?;
        let mut segments = 0u64;
        let around = |x: u32| [x.saturating_sub(1), x, x.saturating_add(1)];
        let ranges = set.ranges(no);
        for x in ranges.iter().take(24).chain(ranges.iter().rev().take(8)) {
            probe.append_slice(&around(x.first))?;
            probe.append_slice(&around(x.last))?;
        }
        for (sub, symbol) in naive.iter().flat_map(|n| [(Some(n.0), false), (n.3, true)]) {
            let Some(sub) = sub else { continue };
            let mut k = 0u64;
            while let Some((first, last, ..)) = naive_segment(file, sub, k).filter(|_| segments < 1 << 17) {
                if k < 24 {
                    for x in [first, last].map(|x| u32::try_from(x).unwrap_or(u32::MAX)) {
                        probe.append_slice(&around(if symbol { x.saturating_sub(0xf000) } else { x }))?;
                    }
                }
                (k, segments) = (k.saturating_add(1), segments.saturating_add(1));
            }
        }
        let most = CMAP_PROBES.checked_div(segments.max(1)).unwrap_or(0).max(8);
        for c in
            probe.as_slice().iter().take(usize::try_from(most).unwrap_or(usize::MAX)).filter_map(|&c| char::from_u32(c))
        {
            let code = u64::from(u32::from(c));
            let real = |g: u64| if g != 0 && g < u64::from(r.glyphs) { Some(g) } else { None };
            let want = naive.and_then(|(sub, mac, _, symbol)| {
                let main = if mac {
                    let byte = (0..=255u8).find(|&b| u64::from(crate::font::cmap::mac_char(b)) == code);
                    byte.map_or(0, |b| naive_pick(file, sub, b.into()))
                } else {
                    naive_pick(file, sub, code)
                };
                let low = symbol.filter(|_| code < 256);
                real(main).or_else(|| real(naive_pick(file, low?, code.saturating_add(0xf000))))
            });
            out.chars = out.chars.saturating_add(1);
            if face.glyph(budget, c)?.map(|g| u64::from(g.0)) != want {
                return Ok(Check::Violation("字の字形が、読み直したものと違う"));
            }
            let held = outlines && want.is_some_and(|g| !naive_picture(file, r.index, g));
            if set.has(budget, no, c)? != held {
                return Ok(Check::Violation("書体が字を持つかが、読み直したものと違う"));
            }
        }
        if let Some(what) = naive_variants_differ(file, budget, &face, probe.as_slice())? {
            return Ok(Check::Violation(what));
        }
    }
    Ok(Check::Ok)
}

/// 異体字の組を、頭から順に探した答えと照らす（組の並びが字の順に並んでいるものだけ。崩れていれば、引いて落ちないことだけ）。
fn naive_variants_differ(
    file: &[u8],
    budget: &Budget<'_>,
    face: &crate::font::basic::Face<'_>,
    probe: &[u32],
) -> Result<Option<&'static str>, Error> {
    use crate::font::GlyphId;
    use crate::font::cmap::Variant;
    let r = face.record();
    let table = naive_sub(file, r.index, (0, 5), &[14]);
    let selectors = [0xfe00, 0xfe0f, 0xe0100, 0xe01ef].map(char::from_u32);
    let Some((at, hi, _)) = table else {
        for s in selectors.into_iter().flatten() {
            if face.variant(budget, 'A', s)? != Variant::None {
                return Ok(Some("形 14 がないのに、異体字の組がある"));
            }
        }
        return Ok(None);
    };
    let n = |k: u64, size: u64| naive_num(file, hi, at.saturating_add(k), size);
    // `size` バイトの記録の並びから、字 `c`（範囲なら `c` を含むもの）の記録の位置を探す。字の順でなければ `Err`
    let find = |list: u64, first: u64, size: u64, c: u64, spread: bool| -> Result<Option<u64>, ()> {
        let count = n(list, 4).unwrap_or(0);
        let (mut found, mut before) = (None, None);
        for k in 0..count {
            let row = first.saturating_add(k.saturating_mul(size));
            // 途中で切れた記録は読まない
            if n(row.saturating_add(size).saturating_sub(1), 1).is_none() {
                break;
            }
            let x = n(row, 3).unwrap_or(0);
            if before.is_some_and(|b| x <= b) || k > 4096 {
                return Err(());
            }
            let more = if spread { n(row.saturating_add(3), 1).unwrap_or(0) } else { 0 };
            before = Some(x.saturating_add(more));
            if x <= c && c <= x.saturating_add(more) {
                found = Some(row);
            }
        }
        Ok(found)
    };
    let first = n(10, 3).and_then(|s| char::from_u32(u32::try_from(s).ok()?));
    for s in selectors.into_iter().chain([first]).flatten() {
        // どちらの並びも、頭の方の字を足して引く
        for c in
            probe.iter().copied().take(64).chain((0..8).map(|k| 0x4e00u32.saturating_add(k))).filter_map(char::from_u32)
        {
            let got = face.variant(budget, c, s)?;
            let want = (|| {
                let Some(row) = find(6, 10, 11, u32::from(s).into(), false)? else { return Ok(Variant::None) };
                let place = |k: u64| n(row.saturating_add(k), 4).filter(|&o| o != 0);
                let c = u64::from(u32::from(c));
                // どちらの並びも順になっているか（見つかったあとでも確かめる）
                let plain = place(3).map_or(Ok(None), |o| find(o, o.saturating_add(4), 4, c, true))?;
                let own = place(7).map_or(Ok(None), |o| find(o, o.saturating_add(4), 5, c, false))?;
                let glyph = own.and_then(|row| n(row.saturating_add(3), 2)).and_then(|g| u16::try_from(g).ok());
                Ok::<_, ()>(match (plain, glyph.filter(|&g| g != 0 && g < r.glyphs)) {
                    (Some(_), _) => Variant::Default,
                    (None, Some(g)) => Variant::Glyph(GlyphId(g)),
                    (None, None) => Variant::None,
                })
            })();
            if want.is_ok_and(|w| w != got) {
                return Ok(Some("異体字の組が、読み直したものと違う"));
            }
        }
    }
    Ok(None)
}

/// 書体の選び方の問い 1 つ（[`font_select`]・[`font_picks`]）。
#[derive(Debug, Clone, Copy)]
pub struct FontQuery<'a> {
    /// `font-family` の名前と、引用符つきか（引用符のない名前は、総称を置き換え、空白を 1 つにまとめる）
    pub families: &'a [(&'a str, bool)],
    /// 太さ（1〜1000）と幅（%）
    pub weight: f64,
    pub stretch: f64,
    pub slope: FontSlope,
    /// 字の言語（`xml:lang` の値。なければ空）
    pub language: &'a str,
    pub text: &'a [char],
}

/// 求める傾き。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FontSlope {
    Normal,
    Italic,
    Oblique(f64),
}

/// 字のまとまり 1 つの答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontPick {
    /// 文字の並びの中の始まりと終わり
    pub start: u32,
    pub end: u32,
    /// 主な書体と、選んだ書体
    pub main: u32,
    pub face: u32,
    /// 代わりの書体として選んだか
    pub substitute: bool,
    /// 足りないもの（0 はない・1 は記号・2 は基の字）
    pub missing: u8,
    /// 選んだ書体の太さ（16.16）・求めた太さに軸が届いたか・太字の書体か・斜体の書体か・傾きの軸を持つか・軸で傾くか
    pub weight: i32,
    pub reached: bool,
    pub bold: bool,
    pub sloped: bool,
    pub slant_axis: bool,
    pub slants: bool,
}

/// [`FontPick`] を並びに置く形。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PickRow {
    place: [u32; 2],
    main: u32,
    face: u32,
    weight: i32,
    /// 下の 2 ビットが足りないもの、その上に印 6 つ（最後が、代わりの書体）
    flags: u32,
}

impl Plain for PickRow {}

/// 並び 1 本の名前を組む。
fn query_families<'b>(
    budget: &'b Budget<'b>,
    names: &[(&str, bool)],
    generics: &crate::GenericFamilies<'_>,
) -> Result<crate::font::select::FamilyNames<'b>, Error> {
    use crate::font::select::{FamilyNames, Generic, generic};
    let mut out = FamilyNames::new(budget);
    for &(name, quoted) in names {
        let words = || name.as_bytes().split(u8::is_ascii_whitespace).filter(|w| !w.is_empty());
        let single = if quoted { name.as_bytes() } else { name.as_bytes().trim_ascii() };
        match generic(single, quoted) {
            Some(g) => {
                let list = match g {
                    Generic::Serif => generics.serif,
                    Generic::SansSerif => generics.sans_serif,
                    Generic::Cursive => generics.cursive,
                    Generic::Fantasy => generics.fantasy,
                    Generic::Monospace => generics.monospace,
                    Generic::SystemUi => generics.system_ui,
                    Generic::Math => generics.math,
                };
                out.add_all(FamilyNames::of(budget, list)?.families())?;
            }
            None if quoted => out.add(single)?,
            None => out.add_words(words())?,
        }
    }
    Ok(out)
}

/// 問いを順に、1 つの覚えで（`fresh` なら、まとまり 1 つごとに新しい覚えで）解き、答えを `rows` に並べる。`fresh` では、並びが空の
/// 言語も落とす（空の並びの言語は、言語がないのと同じ答えになるはず）。
fn run_queries<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    queries: &[FontQuery<'_>],
    fresh: bool,
    rows: &mut MVec<'b, PickRow>,
) -> Result<(), Error> {
    use crate::font::fallback::{Fallbacks, FontSelector};
    use crate::font::select::FamilyNames;
    use crate::font::spec::{FontSpec, Slope, cjk_lang};
    let lists = [style.fallback_ja, style.fallback_zh_hans, style.fallback_zh_hant, style.fallback_ko];
    let usual = FamilyNames::of(budget, style.fallback)?;
    let [ja, hans, hant, ko] = lists.map(|l| FamilyNames::of(budget, l));
    let (ja, hans, hant, ko) = (ja?, hans?, hant?, ko?);
    let by_language = [ja.families(), hans.families(), hant.families(), ko.families()];
    let make = || FontSelector::new(budget, set, Fallbacks { usual: usual.families(), by_language });
    let mut selector = make();
    for q in queries {
        let families = query_families(budget, q.families, &style.generic)?;
        let mut language = cjk_lang(budget, q.language.as_bytes())?;
        if fresh {
            language = language.filter(|&l| lists.get(l as usize).is_some_and(|l| !l.is_empty()));
        }
        let spec = FontSpec {
            families: families.families(),
            weight: q.weight,
            stretch: q.stretch,
            slope: match q.slope {
                FontSlope::Normal => Slope::Normal,
                FontSlope::Italic => Slope::Italic,
                FontSlope::Oblique(a) => Slope::Oblique(a),
            },
            size: 16.0,
            optical: true,
            variations: &[],
            language,
        };
        let mut clusters = MVec::new(budget);
        crate::unicode::cluster::clusters(budget, q.text.iter().copied(), &mut clusters)?;
        for c in clusters.as_slice() {
            if fresh {
                selector = make();
            }
            let font = selector.font(&spec)?;
            let at = usize::try_from(c.start).ok().zip(usize::try_from(c.end).ok());
            let chars = at.and_then(|(a, b)| q.text.get(a..b)).unwrap_or(&[]);
            let pick = selector.pick(&font, chars)?;
            let Some(s) = selector.style(pick.face, &font) else { continue };
            let flags = [s.reached, s.bold, s.sloped, s.slant_axis, s.slants, pick.substitute];
            let flags = flags.iter().rev().fold(0u32, |v, &f| (v << 1) | u32::from(f));
            rows.push(PickRow {
                place: [c.start, c.end],
                main: font.main.0,
                face: pick.face.0,
                weight: s.weight,
                flags: (flags << 2) | pick.missing as u32,
            })?;
        }
    }
    Ok(())
}

/// 問いを順に解き、答えを `out` に渡す（問いの番号と、まとまり 1 つの答え）。払った手間と、数えた確保の山を返す（`sumie-tools` の
/// `font-pick` が、Chrome と resvg の使った書体と照らす）。
pub fn font_picks(
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    queries: &[FontQuery<'_>],
    out: &mut dyn FnMut(usize, FontPick),
) -> Result<(u64, u64), Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut rows = MVec::new(&budget);
    run_queries(&budget, set, style, queries, false, &mut rows)?;
    // 問いの境は、文字の始まりに戻った所（空の文字の問いは答えがない）
    let mut left = queries.iter().enumerate().filter(|(_, q)| !q.text.is_empty());
    let mut now = 0usize;
    for r in rows.as_slice() {
        if r.place[0] == 0 {
            now = left.next().map_or(now, |(k, _)| k);
        }
        let [reached, bold, sloped, slant_axis, slants, substitute] =
            [4, 8, 16, 32, 64, 128].map(|bit| r.flags & bit != 0);
        out(
            now,
            FontPick {
                start: r.place[0],
                end: r.place[1],
                main: r.main,
                face: r.face,
                substitute,
                missing: (r.flags & 3) as u8,
                weight: r.weight,
                reached,
                bold,
                sloped,
                slant_axis,
                slants,
            },
        );
    }
    Ok((budget.work(), budget.peak()))
}

/// [`font_select`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontSelectOutcome {
    pub check: Check,
    pub faces: usize,
    /// 照らしたまとまりの数と、そのうち主な書体でない書体を選んだもの・記号の足りないもの・基の字のないもの
    pub picks: usize,
    pub substituted: usize,
    pub no_marks: usize,
    pub no_base: usize,
    /// 数えた確保の山・合計・回数（照らしのために作った分を含む）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    /// 払った手間（1 つの覚えで解いた分だけ）
    pub work: u64,
    /// 中止で止まったか
    pub cancelled: bool,
}

/// 書体の選び方の問いを解き、確かめる（M5 の単位 F の対象 `font_select`）：1 つの覚えで解いた答えが、まとまりごとに覚えを捨てて
/// 解いた答えと、CSS の照合を書いてあるとおりに段ごとに絞る別の書き方の答えと同じ・代わりの並びが空の言語は、言語がないのと同じ・勘定が
/// 崩れない。
pub fn font_select(
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    queries: &[FontQuery<'_>],
) -> FontSelectOutcome {
    font_select_with(set, style, queries, &Never)
}

/// [`font_select`] を、渡した中止の印で回す。
pub fn font_select_with(
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    queries: &[FontQuery<'_>],
    cancel: &dyn Cancel,
) -> FontSelectOutcome {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, cancel);
    let again = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = FontSelectOutcome {
        check: Check::Ok,
        faces: set.faces().len(),
        picks: 0,
        substituted: 0,
        no_marks: 0,
        no_base: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    match run_font_select(&budget, &again, set, style, queries, &mut out) {
        Ok(c) => out.check = c,
        Err(Error::Cancelled) => out.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => out.check = Check::Violation("上限がないのに、書体の選び方が誤りを返した"),
    }
    if out.check == Check::Ok {
        if budget.over_released() || again.over_released() || budget.bytes() != 0 || again.bytes() != 0 {
            out.check = Check::Violation("書体の選び方で、数えた量と返した量が違う");
        } else if budget.max_spend().max(again.max_spend()) >= CANCEL_INTERVAL {
            out.check = Check::Violation("書体の選び方の 1 回の払いが中止の間隔以上");
        }
    }
    let ((total, count), (total2, count2)) = (budget.charged(), again.charged());
    FontSelectOutcome {
        counted_peak: budget.peak().saturating_add(again.peak()),
        charged_total: total.saturating_add(total2),
        charges: count.saturating_add(count2),
        work: budget.work(),
        ..out
    }
}

fn run_font_select<'b>(
    budget: &'b Budget<'b>,
    again: &'b Budget<'b>,
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    queries: &[FontQuery<'_>],
    out: &mut FontSelectOutcome,
) -> Result<Check, Error> {
    let mut rows = MVec::new(budget);
    run_queries(budget, set, style, queries, false, &mut rows)?;
    let mut fresh = MVec::new(again);
    run_queries(again, set, style, queries, true, &mut fresh)?;
    if rows.as_slice() != fresh.as_slice() {
        return Ok(Check::Violation("覚えの有無で、選んだ書体が変わった"));
    }
    out.picks = rows.len();
    for r in rows.as_slice() {
        out.substituted = out.substituted.saturating_add(usize::from(r.face != r.main));
        out.no_marks = out.no_marks.saturating_add(usize::from(r.flags & 3 == 1));
        out.no_base = out.no_base.saturating_add(usize::from(r.flags & 3 == 2));
    }
    let mut rows = rows.as_slice().iter();
    for q in queries {
        let mut clusters = MVec::new(again);
        crate::unicode::cluster::clusters(again, q.text.iter().copied(), &mut clusters)?;
        if set.is_empty() {
            continue;
        }
        let naive = NaiveFonts::new(again, set, style, q)?;
        for c in clusters.as_slice() {
            let at = usize::try_from(c.start).ok().zip(usize::try_from(c.end).ok());
            let chars = at.and_then(|(a, b)| q.text.get(a..b)).unwrap_or(&[]);
            let (face, substitute, missing) = naive.pick(chars)?;
            let Some(r) = rows.next() else {
                return Ok(Check::Violation("答えの数が、まとまりの数と違う"));
            };
            if r.main != naive.main {
                return Ok(Check::Violation("主な書体が、書いてあるとおりに絞った答えと違う"));
            }
            if (r.face, r.flags & 3) != (face, missing) {
                return Ok(Check::Violation("選んだ書体が、書いてあるとおりに絞った答えと違う"));
            }
            if (r.flags & 128 != 0) != substitute {
                return Ok(Check::Violation("代わりの書体かの印が、書いてあるとおりに探した答えと違う"));
            }
        }
    }
    Ok(if rows.next().is_some() {
        Check::Violation("答えの数が、まとまりの数と違う")
    } else {
        Check::Ok
    })
}

/// 書体の選び方の、覚えも索引の 2 分の探索も使わない別の書き方。
struct NaiveFonts<'a, 'b> {
    budget: &'b Budget<'b>,
    set: &'a crate::FontSet,
    weight: f64,
    stretch: f64,
    /// 傾きの向き（右が 1、左が -1、立体が 0）と、`italic` か
    lean: i8,
    italic: bool,
    /// 探す組：書体の番号の並びと、`font-family` の組の数・代わりの並びの組の終わり
    faces: MVec<'b, u32>,
    ends: MVec<'b, u32>,
    own: usize,
    main: u32,
    /// 代わりに使える書体が 1 つもなく、主な書体が形だけのもの（何も持たないとみる）
    nothing: bool,
}

impl<'a, 'b> NaiveFonts<'a, 'b> {
    fn new(
        budget: &'b Budget<'b>,
        set: &'a crate::FontSet,
        style: &crate::StyleDefaults<'_>,
        q: &FontQuery<'_>,
    ) -> Result<NaiveFonts<'a, 'b>, Error> {
        let lean = match q.slope {
            FontSlope::Normal => 0,
            FontSlope::Italic => 1,
            FontSlope::Oblique(a) => i8::from(a > 0.0).saturating_sub(i8::from(a < 0.0)),
        };
        let italic = matches!(q.slope, FontSlope::Italic);
        let families = query_families(budget, q.families, &style.generic)?;
        let language = crate::font::spec::cjk_lang(budget, q.language.as_bytes())?;
        NaiveFonts::asked_for(budget, set, style, &families.families(), (q.weight, q.stretch, lean, italic), language)
    }

    fn asked_for(
        budget: &'b Budget<'b>,
        set: &'a crate::FontSet,
        style: &crate::StyleDefaults<'_>,
        families: &crate::font::spec::Families<'_>,
        asked: (f64, f64, i8, bool),
        language: Option<crate::font::spec::CjkLang>,
    ) -> Result<NaiveFonts<'a, 'b>, Error> {
        use crate::font::spec::CjkLang;
        let mut n = NaiveFonts {
            budget,
            set,
            weight: asked.0,
            stretch: asked.1,
            lean: asked.2,
            italic: asked.3,
            faces: MVec::new(budget),
            ends: MVec::new(budget),
            own: 0,
            main: 0,
            nothing: false,
        };
        for i in 0..families.ends.len() {
            n.add_name(families.get(i).unwrap_or(&[]), false)?;
        }
        n.own = n.ends.len();
        let by_language: &[&str] = match language {
            Some(CjkLang::Japanese) => style.fallback_ja,
            Some(CjkLang::Simplified) => style.fallback_zh_hans,
            Some(CjkLang::Traditional) => style.fallback_zh_hant,
            Some(CjkLang::Korean) => style.fallback_ko,
            None => &[],
        };
        for name in by_language.iter().chain(style.fallback) {
            n.add_name(name.as_bytes(), true)?;
        }
        // 主な書体：最初の組から。どの組も空なら、集まりの順で最初の、使える書体の家から
        for k in 0..n.ends.len() {
            if let Some(f) = n.choose(n.group(k), |_| true)? {
                n.main = f;
                return Ok(n);
            }
        }
        for k in 0..n.count() {
            if n.usable(k) {
                n.main = n.choose_in_family(k, |_| true)?.unwrap_or(k);
                return Ok(n);
            }
        }
        n.nothing = true;
        Ok(n)
    }

    fn count(&self) -> u32 {
        u32::try_from(self.set.faces().len()).unwrap_or(0)
    }

    fn metrics(&self, k: u32) -> crate::font::metrics::Metrics {
        self.set.record(crate::font::FaceNo(k)).map_or(crate::font::metrics::Metrics::NONE, |r| r.metrics)
    }

    fn usable(&self, k: u32) -> bool {
        let r = self.set.record(crate::font::FaceNo(k));
        r.is_some_and(|r| !r.cmap.last_resort) && !self.set.ranges(crate::font::FaceNo(k)).is_empty()
    }

    /// 名前 `name` の書体の組を足す（代わりの並びでは、使える書体だけ）。
    fn add_name(&mut self, name: &[u8], substitute: bool) -> Result<(), Error> {
        use crate::font::metrics::Exception;
        use crate::font::name::NameKind;
        let set = self.set;
        let find = |kind| set.names().find(|n| n.0 == kind && n.1.eq_ignore_ascii_case(name)).map(|n| n.2);
        let mut faces = find(NameKind::Family).or(find(NameKind::Legacy)).unwrap_or(&[]);
        if faces.is_empty() {
            let Some(named) = find(NameKind::Postscript).and_then(|f| f.get(..1)) else { return Ok(()) };
            let m = self.metrics(named.first().map_or(0, |f| f.0));
            // 名前が指すのは既定の実体なので、軸は見ない
            let bold = match m.exception {
                Exception::Bold => true,
                Exception::NotBold => false,
                Exception::NotSloped | Exception::None => m.bold || m.weight >= 600,
            };
            let enough = (self.weight < 600.0 || bold)
                && (self.lean == 0 || m.sloped && m.exception != Exception::NotSloped)
                && !(self.stretch < 100.0 && m.stretch >= 1000)
                && !(self.stretch > 100.0 && m.stretch <= 1000);
            let family = named.first().map_or(&[][..], |&f| set.family(f));
            faces = if enough || family.is_empty() { named } else { family };
        }
        for f in faces {
            if !substitute || self.usable(f.0) {
                self.faces.push(f.0)?;
            }
        }
        self.ends.push(u32::try_from(self.faces.len()).unwrap_or(u32::MAX))
    }

    fn group(&self, k: usize) -> &[u32] {
        let at = |k: usize| self.ends.get(k).and_then(|&e| usize::try_from(e).ok()).unwrap_or(0);
        self.faces.as_slice().get(k.checked_sub(1).map_or(0, at)..at(k)).unwrap_or(&[])
    }

    /// 太字の書体か・求めた向きの斜体の書体か（軸で傾くものも）・傾きの印だけで斜体か。
    fn style(&self, m: &crate::font::metrics::Metrics) -> (bool, bool, bool) {
        use crate::font::metrics::{Exception, RegisteredAxis as A};
        let (light, heavy) = self.weights(m);
        let weight = if self.weight < light {
            light
        } else if self.weight > heavy {
            heavy
        } else {
            self.weight
        };
        let bold = match m.exception {
            Exception::Bold => true,
            Exception::NotBold => false,
            _ => weight >= 600.0 || m.bold,
        };
        let sloped = m.sloped && m.exception != Exception::NotSloped;
        let axis = match self.lean {
            // `ital` の軸は、1 に届くものを、`italic` だけが使う
            1 => {
                m.axis(A::Slant).is_some_and(|r| r.min < 0)
                    || self.italic && m.axis(A::Italic).is_some_and(|r| r.max >= 1 << 16)
            }
            -1 => m.axis(A::Slant).is_some_and(|r| r.max > 0),
            _ => false,
        };
        (bold, sloped || axis, sloped)
    }

    /// 太さの範囲。目盛りの違う軸は、300・400・700・900（狭い・広いときは 700 がない）の段から、CSS Fonts の照合の順で選んだもの。
    fn weights(&self, m: &crate::font::metrics::Metrics) -> (f64, f64) {
        let w = match m.axis(crate::font::metrics::RegisteredAxis::Weight) {
            None => f64::from(m.weight),
            Some(r) if r.min >= 65536 && r.max <= 1000 << 16 => {
                return (f64::from(r.min) / 65536.0, f64::from(r.max) / 65536.0);
            }
            Some(_) if self.weight < 400.0 => 300.0,
            Some(_) if self.weight <= 500.0 => 400.0,
            Some(_) if self.weight <= 700.0 && self.stretch == 100.0 => 700.0,
            Some(_) => 900.0,
        };
        (w, w)
    }

    /// CSS Fonts の照合：幅、傾き、太さの順に、書いてあるとおりに絞る。
    fn choose(&self, group: &[u32], holds: impl Fn(u32) -> bool) -> Result<Option<u32>, Error> {
        let mut left: MVec<'b, u32> = MVec::new(self.budget);
        for &f in group {
            if holds(f) {
                left.push(f)?;
            }
        }
        // 求めた値を含むもの → `down` なら小さい側のいちばん大きいもの、偽なら大きい側のいちばん小さいもの（`most` まで）
        let near = |left: &MVec<'b, u32>, range: &dyn Fn(u32) -> (f64, f64), want: f64, order: &[(bool, f64)]| {
            let all = || left.as_slice().iter().map(|&f| range(f));
            if all().any(|r| r.0 <= want && want <= r.1) {
                return (want, want);
            }
            for &(down, most) in order {
                let mut found: Option<f64> = None;
                for r in all() {
                    if down && r.1 < want && found.is_none_or(|x| r.1 > x) {
                        found = Some(r.1);
                    }
                    if !down && r.0 > want && r.0 <= most && found.is_none_or(|x| r.0 < x) {
                        found = Some(r.0);
                    }
                }
                if let Some(x) = found {
                    return (x, x);
                }
            }
            (want, want)
        };
        let keep = |left: &mut MVec<'b, u32>, test: &dyn Fn(u32) -> bool| -> Result<(), Error> {
            let mut kept: MVec<'b, u32> = MVec::new(self.budget);
            for &f in left.as_slice() {
                if test(f) {
                    kept.push(f)?;
                }
            }
            if !kept.is_empty() {
                *left = kept;
            }
            Ok(())
        };
        let inside = |r: (f64, f64), x: f64| r.0 <= x && x <= r.1;
        // 幅（%）は、軸があっても書いてある段だけ
        let widths = |f: u32| {
            let w = f64::from(self.metrics(f).stretch) / 10.0;
            (w, w)
        };
        let weights = |f: u32| self.weights(&self.metrics(f));
        let any = f64::INFINITY;
        let order = if self.stretch <= 100.0 { [(true, any), (false, any)] } else { [(false, any), (true, any)] };
        let (x, _) = near(&left, &widths, self.stretch, &order);
        keep(&mut left, &|f| inside(widths(f), x))?;
        keep(&mut left, &|f| {
            let s = self.style(&self.metrics(f));
            if self.lean == 0 { !s.2 } else { s.1 }
        })?;
        let w = self.weight;
        let order: &[(bool, f64)] = if w < 400.0 {
            &[(true, any), (false, any)]
        } else if w > 500.0 {
            &[(false, any), (true, any)]
        } else {
            &[(false, 500.0), (true, any), (false, any)]
        };
        let (x, _) = near(&left, &weights, w, order);
        keep(&mut left, &|f| inside(weights(f), x))?;
        keep(&mut left, &|f| !self.style(&self.metrics(f)).0)?;
        keep(&mut left, &|f| self.metrics(f).plain)?;
        Ok(left.get(0).copied())
    }

    fn choose_in_family(&self, k: u32, holds: impl Fn(u32) -> bool) -> Result<Option<u32>, Error> {
        let mut faces: MVec<'b, u32> = MVec::new(self.budget);
        for f in self.set.family(crate::font::FaceNo(k)) {
            if self.usable(f.0) {
                faces.push(f.0)?;
            }
        }
        if faces.is_empty() {
            faces.push(k)?;
        }
        self.choose(faces.as_slice(), holds)
    }

    /// 書体が字 `c` を、そのままか、分けた形で持つか。
    fn held(&self, f: u32, c: char) -> bool {
        let ranges = self.set.ranges(crate::font::FaceNo(f));
        let has = |c: char| ranges.iter().any(|r| r.first <= c.into() && u32::from(c) <= r.last);
        // 元の字の字形で描ける空白とハイフン
        let space =
            c == '\u{a0}' || (0x2000..0x200b).contains(&u32::from(c)) || matches!(u32::from(c), 0x202f | 0x205f);
        let hyphen = c == '\u{2010}' || c == '\u{2011}';
        if (space && has(' ')) || (hyphen && (has('-') || has('\u{2010}'))) {
            return true;
        }
        let (mut c, mut tails) = (c, true);
        for _ in 0..8 {
            if has(c) {
                return tails;
            }
            let Some((a, b)) = crate::unicode::norm::decompose_step(c) else { return false };
            tails = tails && b.is_none_or(has);
            c = a;
        }
        false
    }

    /// まとまりの書体と、代わりの書体か、足りないもの（0 はない・1 は記号・2 は基の字）。
    fn pick(&self, cluster: &[char]) -> Result<(u32, bool, u32), Error> {
        self.pick_by([cluster, cluster], &|_| false)
    }

    /// `turns` が真の書体は 2 つ目の字を、ほかは 1 つ目の字を持つかで選ぶ。
    fn pick_by(&self, clusters: [&[char]; 2], turns: &dyn Fn(u32) -> bool) -> Result<(u32, bool, u32), Error> {
        let [plain, cased] =
            [NaiveCluster::new(self.budget, clusters[0])?, NaiveCluster::new(self.budget, clusters[1])?];
        if plain.chars.is_empty() && cased.chars.is_empty() {
            return Ok((self.main, false, 0));
        }
        if self.nothing {
            return Ok((self.main, false, 2));
        }
        let own = self.own_faces()?;
        // 1 回り目は異体字の組、2 回り目は全部の字、3 回り目は基の字だけ
        for round in 0..3u8 {
            for &f in own.as_slice() {
                if self.meets(f, if turns(f) { &cased } else { &plain }, round) {
                    return Ok((f, false, u32::from(round == 2)));
                }
            }
            for (turned, c) in [(false, &plain), (true, &cased)] {
                let holds = |f: u32| self.meets(f, c, round);
                if let Some(f) = self.search(if round == 2 { c.private.1 } else { c.private.0 }, holds)?
                    && (turns(f) == turned || (!turned && self.meets(f, &cased, round)))
                {
                    return Ok((f, f != self.main, u32::from(round == 2)));
                }
            }
            // 書体の描き方に依らない：両方の字を持つもの
            let holds = |f: u32| self.meets(f, &plain, round) && self.meets(f, &cased, round);
            if let Some(f) = self.search(if round == 2 { plain.private.1 } else { plain.private.0 }, holds)? {
                return Ok((f, f != self.main, u32::from(round == 2)));
            }
        }
        Ok((self.main, false, 2))
    }

    /// 書体が、`round` 回り目の問いに合うか。
    fn meets(&self, f: u32, c: &NaiveCluster<'_>, round: u8) -> bool {
        let all = |chars: &MVec<'_, char>| chars.as_slice().iter().all(|&c| self.held(f, c));
        let fit = c.single || !self.metrics(f).pictures;
        let whole = fit && (all(&c.chars) || all(&c.joined));
        let at = usize::try_from(f).unwrap_or(usize::MAX);
        match round {
            0 => whole && c.pair.is_some_and(|(c, s)| font_variant(self.set, at, c, s).is_some()),
            1 => whole,
            // 字が 1 種類なら、基の字だけを探すことはしない
            _ => fit && !c.one && c.base.is_some_and(|b| self.held(f, b)),
        }
    }

    /// `font-family` の並びの後ろで `holds` が真の書体を、代わりの並び・集まりの順に探す。
    fn search(&self, private: bool, holds: impl Fn(u32) -> bool) -> Result<Option<u32>, Error> {
        for k in self.own..self.ends.len() {
            if let Some(f) = self.choose(self.group(k), &holds)? {
                return Ok(Some(f));
            }
        }
        if private {
            return Ok(None);
        }
        for k in 0..self.count() {
            if self.usable(k) && holds(k) {
                return self.choose_in_family(k, &holds);
            }
        }
        Ok(None)
    }

    /// `font-family` の家ごとに、照合で選んだ 1 書体。どの家も当たらなければ、主な書体だけ。
    fn own_faces(&self) -> Result<MVec<'b, u32>, Error> {
        let mut out: MVec<'b, u32> = MVec::new(self.budget);
        for k in 0..self.own {
            if let Some(f) = self.choose(self.group(k), |_| true)? {
                out.push(f)?;
            }
        }
        if out.is_empty() && !self.nothing {
            out.push(self.main)?;
        }
        Ok(out)
    }
}

/// 書体が持つかを見る字か。ハングルの埋め草と速記の制御は、見えない字の印を持つが、ふつうの字と同じ。
fn naive_seen(c: char) -> bool {
    use crate::unicode::{Category as C, props};
    let filler = [0x115f, 0x1160, 0x3164, 0xffa0, 0x1bca0, 0x1bca1, 0x1bca2, 0x1bca3].contains(&u32::from(c));
    (filler || !props(c).ignorable()) && !matches!(props(c).category(), C::Cc | C::Zl | C::Zp)
}

/// まとまりの、書体に問う字。
struct NaiveCluster<'b> {
    chars: MVec<'b, char>,
    /// 合成したもの
    joined: MVec<'b, char>,
    base: Option<char>,
    /// 同じ字だけ
    one: bool,
    /// 絵の表を持つ書体にも任せる：1 字だけ（合成して 1 字になるものも）のまとまりと、国旗
    single: bool,
    /// 異体字の組：最初の、前に字のあるセレクタ
    pair: Option<(char, char)>,
    /// 私用領域の字があるか・基の字が私用領域の字か
    private: (bool, bool),
}

impl<'b> NaiveCluster<'b> {
    fn new(budget: &'b Budget<'b>, cluster: &[char]) -> Result<NaiveCluster<'b>, Error> {
        use crate::unicode::props;
        let only_seen = |from: &[char]| -> Result<MVec<'b, char>, Error> {
            let mut out: MVec<'b, char> = MVec::new(budget);
            for &c in from.iter().filter(|c| naive_seen(**c)) {
                out.push(c)?;
            }
            Ok(out)
        };
        let mut joined: MVec<'b, char> = MVec::new(budget);
        crate::unicode::norm::nfc(budget, cluster.iter().copied(), &mut joined)?;
        let (own, joined) = (only_seen(cluster)?, only_seen(joined.as_slice())?);
        let first = own.get(0).copied();
        let base = own.as_slice().iter().copied().find(|&c| !props(c).category().is_mark()).or(first);
        let private = |c: char| matches!(u32::from(c), 0xe000..=0xf8ff | 0xf_0000..=0xf_fffd | 0x10_0000..=0x10_fffd);
        let flag = own.as_slice().iter().all(|&c| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c));
        let pair = cluster.iter().zip(cluster.iter().skip(1)).find(|(_, s)| {
            let s = u32::from(**s);
            (0xfe00..=0xfe0d).contains(&s) || (0xe_0100..=0xe_01ef).contains(&s)
        });
        Ok(NaiveCluster {
            base,
            one: own.as_slice().iter().all(|&c| Some(c) == first),
            single: flag || own.len() == 1 || joined.len() == 1,
            pair: pair.map(|(&c, &s)| (c, s)),
            private: (own.as_slice().iter().copied().any(private), base.is_some_and(private)),
            chars: own,
            joined,
        })
    }
}

// G：glyf・CFF

/// 字形の輪郭を読んだ答え（[`font_outlines`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphState {
    Read,
    /// 壊れている（輪郭は空）
    Broken,
    /// 字形ごとの上限を超えた（輪郭は空）
    TooComplex,
}

/// 読んだ 1 つの字形の輪郭（1 em の座標。y は上が正）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphOutline<'a> {
    /// ファイルの中の書体の番号と、字形の番号
    pub face: u32,
    pub glyph: u16,
    pub state: GlyphState,
    /// 命令（移動 0・線 1・2 次 2・3 次 3・閉じる 5）と座標
    pub verbs: &'a [u8],
    pub coords: &'a [f64],
    /// 外接矩形（xMin・yMin・xMax・yMax。描くものがなければ `None`）
    pub bounds: Option<[f64; 4]>,
    /// この字形に払った手間
    pub work: u64,
}

/// [`font_outlines`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutlineOutcome {
    pub check: Check,
    /// 輪郭の表が読めた書体の数・読んだ字形の数・そのうち壊れていた数と上限を超えた数
    pub faces: usize,
    pub glyphs: usize,
    pub broken: usize,
    pub complex: usize,
    /// 数えた確保の山・合計・回数
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    /// 払った手間（照らしの 2 度目の読みを含む）
    pub work: u64,
    /// 中止で止まったか
    pub cancelled: bool,
}

/// 1 つの字形の輪郭を読む手間の上限（点・部品・命令の頭打ちから。どんな入力でも超えない）。
pub const GLYPH_WORK: u64 = 1 << 25;

/// フォントのファイル 1 つの、書体ごとの `glyphs` の範囲の字形の輪郭を読んで `out` に渡す（M5 の単位 G の対象 `font_glyf`・
/// `font_cff`）。`face` を書けば、ファイルの中のその番号の書体だけ。確かめること：1 つの字形の手間が
/// [`GLYPH_WORK`] の内・輪郭がいつも移動で始まり閉じて終わる・座標が有限・箱が輪郭の点を囲む・読めなかった字形が何も残さない・
/// 別の作業の置き場で、差分を足す口から点と原点を同じだけ動かして読んでも、同じ輪郭になる。
pub fn font_outlines(
    source: &crate::FontSource,
    face: Option<u32>,
    glyphs: core::ops::Range<u32>,
    cancel: &dyn Cancel,
    out: &mut dyn FnMut(&GlyphOutline<'_>),
) -> OutlineOutcome {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, cancel);
    let mut r = OutlineOutcome {
        check: Check::Ok,
        faces: 0,
        glyphs: 0,
        broken: 0,
        complex: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    match run_font_outlines(&budget, source, (face, glyphs), &mut r, out) {
        Ok(c) => r.check = c,
        Err(Error::Cancelled) => r.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => r.check = Check::Violation("上限がないのに、輪郭の読みが誤りを返した"),
    }
    if r.check == Check::Ok {
        if budget.over_released() {
            r.check = Check::Violation("輪郭の読みで、数えた量より多く返した");
        } else if budget.max_spend() >= CANCEL_INTERVAL {
            r.check = Check::Violation("輪郭の読みの 1 回の払いが中止の間隔以上");
        }
    }
    let (total, count) = budget.charged();
    OutlineOutcome { counted_peak: budget.peak(), charged_total: total, charges: count, work: budget.work(), ..r }
}

/// 差分を足す口の照らし：どの単純な字形も、点と原点を同じだけ横に動かす（輪郭は変わらないはず）。
#[derive(Default)]
struct Slid {
    /// 1 つ目に来た字形の番号
    first: Option<u16>,
    /// 点の数が、輪郭ごとの数の和 ＋ 仮の点 4 つでなかったか
    odd: bool,
}

impl crate::font::outline::Vary for Slid {
    fn vary(
        &mut self,
        _: &Budget<'_>,
        g: crate::font::GlyphId,
        points: &mut [crate::geom::Point],
        contours: &[u32],
    ) -> Result<crate::font::outline::State, Error> {
        use crate::font::outline::State::Read;
        self.first = self.first.or(Some(g.0));
        if contours.is_empty() {
            // 複合の字形（部品が 1 つ以上）か、空の字形
            self.odd |= points.len() < 4;
            return Ok(Read);
        }
        let own = contours.iter().fold(4u64, |n, &c| n.saturating_add(c.into()));
        self.odd |= points.len() as u64 != own;
        for p in points {
            p.x += 7.0;
        }
        Ok(Read)
    }
}

fn run_font_outlines(
    budget: &Budget<'_>,
    source: &crate::FontSource,
    (only, range): (Option<u32>, core::ops::Range<u32>),
    r: &mut OutlineOutcome,
    out: &mut dyn FnMut(&GlyphOutline<'_>),
) -> Result<Check, Error> {
    use crate::font::outline::{Fixed, Outlines, Scratch, State};
    use crate::font::{FaceNo, GlyphId};

    let set = crate::FontSet::register(budget, core::slice::from_ref(source), u32::MAX)?;
    let mut scratch = Scratch::new(budget);
    let mut again = Scratch::new(budget);
    // 前に書いてある輪郭（読みが触らないことを照らす）
    let (mut verbs, mut coords) = (MVec::new(budget), MVec::new(budget));
    verbs.push(9)?;
    coords.push(9.0)?;
    let (mut verbs2, mut coords2) = (MVec::new(budget), MVec::new(budget));
    for no in 0..u32::try_from(set.faces().len()).unwrap_or(0) {
        let Some(face) = set.face(FaceNo(no)) else { return Ok(Check::Violation("登録した書体が読めない")) };
        let index = face.record().index;
        if only.is_some_and(|k| k != index) {
            continue;
        }
        let Some(outlines) = Outlines::open(budget, face)? else { continue };
        r.faces = r.faces.saturating_add(1);
        let glyphs = u32::from(face.record().glyphs);
        // 字形の番号の外も 1 つ読む
        for g in range.start..range.end.min(glyphs.saturating_add(1)) {
            let Ok(g) = u16::try_from(g) else { break };
            let id = GlyphId(g);
            verbs.truncate(1);
            coords.truncate(1);
            verbs2.clear();
            coords2.clear();
            let start = budget.work();
            let first = outlines.draw(budget, &mut scratch, id, &mut Fixed, &mut verbs, &mut coords)?;
            let middle = budget.work();
            let mut slid = Slid::default();
            let second = outlines.draw(budget, &mut again, id, &mut slid, &mut verbs2, &mut coords2)?;
            let work = middle.saturating_sub(start);
            if work > GLYPH_WORK {
                return Ok(Check::Violation("1 つの字形の手間が上限を超えた"));
            }
            let (&[9, ref v @ ..], &[_, ref c @ ..]) = (verbs.as_slice(), coords.as_slice()) else {
                return Ok(Check::Violation("前に書いてある輪郭が消えた"));
            };
            if coords.get(0) != Some(&9.0) {
                return Ok(Check::Violation("前に書いてある座標が変わった"));
            }
            // 作業の置き場が別でも、点と原点を同じだけ動かしても同じ
            if second != first || verbs2.as_slice() != v || coords2.as_slice() != c {
                return Ok(Check::Violation("2 度目に読んだ輪郭が違う"));
            }
            if let Outlines::Glyf(_) = outlines
                && (slid.odd || (first.state == State::Read && slid.first != Some(g)))
            {
                return Ok(Check::Violation("差分を足す口に渡す点の数か、字形の順が違う"));
            }
            if first.state != State::Read && !(v.is_empty() && c.is_empty() && first.bounds.is_empty()) {
                return Ok(Check::Violation("読めなかった字形が、輪郭を残した"));
            }
            if let Some(what) = outline_shape(v, c, &first.bounds) {
                return Ok(Check::Violation(what));
            }
            r.glyphs = r.glyphs.saturating_add(1);
            let state = match first.state {
                State::Read => GlyphState::Read,
                State::Broken => {
                    r.broken = r.broken.saturating_add(1);
                    GlyphState::Broken
                }
                State::TooComplex => {
                    r.complex = r.complex.saturating_add(1);
                    GlyphState::TooComplex
                }
            };
            let b = first.bounds;
            let bounds = (!b.is_empty()).then_some([b.x0, b.y0, b.x1, b.y1]);
            out(&GlyphOutline { face: index, glyph: g, state, verbs: v, coords: c, bounds, work });
        }
    }
    Ok(Check::Ok)
}

/// 輪郭の形の誤り：移動で始まり、線か曲線が続き、閉じて終わる。座標は有限で、線と曲線の端は箱の中。
fn outline_shape(verbs: &[u8], coords: &[f64], bounds: &crate::geom::Rect) -> Option<&'static str> {
    use crate::geom::{CLOSE, CUBIC, LINE, MOVE, QUAD, coords_of};
    let mut before = CLOSE;
    let mut at = 0usize;
    for &v in verbs {
        let fits = match v {
            MOVE => before == CLOSE,
            LINE | QUAD | CUBIC => before != CLOSE,
            CLOSE => before != CLOSE && before != MOVE,
            _ => false,
        };
        if !fits {
            return Some("輪郭の命令の順が違う");
        }
        before = v;
        at = at.saturating_add(coords_of(v));
        if v == CLOSE {
            continue;
        }
        let (Some(&y), Some(&x)) =
            (at.checked_sub(1).and_then(|k| coords.get(k)), at.checked_sub(2).and_then(|k| coords.get(k)))
        else {
            return Some("輪郭の座標が足りない");
        };
        if !(bounds.x0 <= x && x <= bounds.x1 && bounds.y0 <= y && y <= bounds.y1) {
            return Some("輪郭の点が箱の外");
        }
    }
    if before != CLOSE || at != coords.len() {
        return Some("輪郭が閉じていないか、座標が余った");
    }
    if coords.iter().any(|v| !v.is_finite()) {
        return Some("輪郭の座標が有限でない");
    }
    None
}

// S：文字の値と節のたどり

/// `text` の中のたどりの出すもの（[`text_flows`]。照らしの道具と試験が読む）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlowPart<'a> {
    /// 描く `text` の始まり（節の番号）
    Text {
        node: u32,
    },
    /// 要素（0 番が `text`。行きがけの順）。並びはユーザー単位と度
    Elem {
        parent: Option<u32>,
        local: &'a [u8],
        from: u32,
        to: u32,
        x: &'a [f64],
        y: &'a [f64],
        dx: &'a [f64],
        dy: &'a [f64],
        rotate: &'a [f64],
        text_length: f64,
        glyphs: bool,
        boxless: bool,
        /// 箱のあるいちばん近い要素（自分も）
        boxed: u32,
        visible: bool,
    },
    /// 直前の要素の文字の値（名前と数）と、宣言のままの値・言語
    Value {
        name: &'static str,
        value: f64,
    },
    Raw {
        name: &'static str,
        value: &'a [u8],
    },
    /// 字（要素の番号と、文字の節の頭か）
    Char {
        c: char,
        elem: u32,
        first: bool,
    },
    /// まだ描かない機能（段落と右から左の部分のもの。なければ最初に使う字のもの）
    Later {
        what: crate::error::Later,
        node: u32,
    },
    /// 解けない長さがあった
    Unsure,
}

/// 描く木の `text` を文書の順にたどり（use は展開する）、中の要素・値・字を `f` に渡す。
pub fn text_flows(d: &crate::Document<'_>, f: &mut dyn FnMut(FlowPart<'_>)) -> Result<(), Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    flow_parts(d, &budget, &core::cell::Cell::new(false), f)
}

/// [`text_flows`] の手間と確保の山（計測用）。
pub fn text_flows_cost(d: &crate::Document<'_>) -> Result<(u64, u64), Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    flow_parts(d, &budget, &core::cell::Cell::new(false), &mut |_| {})?;
    Ok((budget.work(), budget.peak()))
}

/// 要素の範囲が重ならずに並び、字の持ち主がその字を範囲に含むいちばん内側の要素で、持ち主の変わる字が文字の節の頭か（要素も字も
/// 1 度ずつたどる。同じ持ち主の字に余分に付いた頭の印は、節の境が分からないので見ない：単体の試験が見る）。
fn owners_hold(t: &crate::doc::textflow::TextFlow<'_>) -> bool {
    let (elems, chars) = (t.elems.as_slice(), t.chars.as_slice());
    // 直前の要素から親へ上がり、同じ親の前の兄弟を見つける。兄弟の終わりより前から始まらない
    for (i, e) in elems.iter().enumerate().skip(1) {
        let mut at = (i as u32).saturating_sub(1);
        while at != e.parent {
            let Some(x) = elems.get(at as usize) else { return false };
            if x.to > e.from {
                return false;
            }
            at = x.parent;
        }
    }
    let (mut cur, mut next, mut last) = (0usize, 0usize, None);
    for (i, c) in chars.iter().enumerate() {
        while elems.get(next).is_some_and(|e| e.from as usize <= i) {
            cur = next;
            next = next.saturating_add(1);
        }
        while let Some(e) = elems.get(cur).filter(|e| e.to as usize <= i) {
            cur = e.parent as usize;
        }
        if c.elem as usize != cur || (last != Some(c.elem) && c.first == 0) {
            return false;
        }
        last = Some(c.elem);
    }
    true
}

/// たどりの結果の番号と範囲が合っているか：親は前の番号で、中の範囲は親の範囲の中・値と並びの番号が表の中・箱のある祖先が箱を
/// 持つ・`text` の範囲が字の全部・持ち主が合う（[`owners_hold`]）。
fn flow_holds(t: &crate::doc::textflow::TextFlow<'_>) -> bool {
    let (elems, chars) = (t.elems.as_slice(), t.chars.as_slice());
    let (values, styles, nums) = (t.values.len() as u32, t.styles.len() as u32, t.nums.len() as u32);
    let whole = elems
        .first()
        .is_some_and(|e| e.parent == crate::xml::NONE && e.boxless == 0 && (e.from, e.to) == (0, chars.len() as u32));
    whole
        && elems.iter().enumerate().all(|(i, e)| {
            let up = elems.get(e.parent as usize);
            let owned = |v: &crate::style::text_values::TextValues| v.adjust_from == 0 || v.adjust_owner < values;
            (i == 0 || ((e.parent as usize) < i && up.is_some_and(|u| u.from <= e.from && e.to <= u.to)))
                && e.from <= e.to
                && t.values.get(e.values as usize).is_some_and(owned)
                && e.style < styles
                && e.own_style < styles
                && up.is_none_or(|u| u.on_path <= e.on_path)
                && Some(e.boxed) == if e.boxless == 0 { Some(i as u32) } else { up.map(|u| u.boxed) }
                && (e.boxless == 0 || up.is_some_and(|u| u.style == e.style))
                && (e.boxless != 0 || e.style == e.own_style)
                && [e.x, e.y, e.dx, e.dy, e.rotate].iter().all(|r| {
                    r.from <= r.to && r.to <= nums && r.to.saturating_sub(r.from) <= e.to.saturating_sub(e.from)
                })
        })
        && owners_hold(t)
}

/// 番号か範囲の崩れがあれば `bad` に印を付ける。
fn flow_parts(
    d: &crate::Document<'_>,
    budget: &Budget<'_>,
    bad: &core::cell::Cell<bool>,
    f: &mut dyn FnMut(FlowPart<'_>),
) -> Result<(), Error> {
    use crate::doc::textflow::{FlowIds, NumRange, text_flow};
    let ids = FlowIds::new();
    let start = core::cell::Cell::new(None);
    let bufs = d.bufs();
    crate::doc::walk::walk_build(d, d.refs.wants.as_slice(), &[], budget, &start, &mut |item| {
        let Some(s) = start.take() else { return Ok(()) };
        let t = text_flow(d, item, &s, &ids, budget)?;
        bad.set(bad.get() || !flow_holds(&t));
        f(FlowPart::Text { node: item.node });
        for e in t.elems.as_slice() {
            let of = |r: NumRange| t.nums.as_slice().get(r.from as usize..r.to as usize).unwrap_or(&[]);
            f(FlowPart::Elem {
                parent: (e.parent != crate::xml::NONE).then_some(e.parent),
                local: d.xml.node(e.node).map_or(&[], |n| n.local.of(d.input)),
                from: e.from,
                to: e.to,
                x: of(e.x),
                y: of(e.y),
                dx: of(e.dx),
                dy: of(e.dy),
                rotate: of(e.rotate),
                text_length: e.text_length,
                glyphs: e.glyphs != 0,
                boxless: e.boxless != 0,
                boxed: e.boxed,
                visible: e.visible != 0,
            });
            let Some(v) = t.values.get(e.values as usize) else { continue };
            for (name, value) in [
                ("font-size", v.size),
                ("font-weight", v.weight),
                ("font-stretch", v.stretch),
                ("slant", f64::from(v.slant)),
                ("angle", v.angle),
                ("adjust", v.adjust),
                ("adjust-metric", f64::from(v.adjust_metric)),
                ("adjust-from", f64::from(v.adjust_from)),
                ("adjust-owner", f64::from(v.adjust_owner)),
                ("letter-spacing", v.letter_spacing(1.0)),
                ("word-spacing", v.word_spacing(1.0)),
                ("caps", f64::from(v.variant.caps)),
                ("ligatures", f64::from(v.variant.ligatures)),
                ("numeric", f64::from(v.variant.numeric)),
                ("east-asian", f64::from(v.variant.east_asian)),
                ("position", f64::from(v.variant.position)),
                ("synth-weight", f64::from(v.synth[0])),
                ("synth-style", f64::from(v.synth[1])),
                ("synth-caps", f64::from(v.synth[2])),
                ("optical", f64::from(v.optical)),
                ("kerning", f64::from(v.kerning)),
                ("trim", f64::from(v.trim)),
                ("rendering", f64::from(v.rendering)),
                ("anchor", f64::from(v.anchor)),
                ("rtl", f64::from(v.rtl)),
                ("bidi", f64::from(v.bidi)),
                ("space", f64::from(v.space)),
                ("wrap", f64::from(v.wrap)),
                ("transform", f64::from(v.transform)),
                ("lines", f64::from(v.lines)),
                ("baseline", f64::from(v.baseline)),
                ("vertical", f64::from(v.vertical)),
                ("on-path", f64::from(e.on_path)),
                ("style", f64::from(e.style)),
                ("own-style", f64::from(e.own_style)),
            ] {
                f(FlowPart::Value { name, value });
            }
            for (name, x) in [("family", v.family), ("features", v.features), ("variations", v.variations)] {
                if x.set != 0 {
                    f(FlowPart::Raw { name, value: x.span.of(bufs.of(x.src)) });
                }
            }
            f(FlowPart::Raw { name: "lang", value: v.lang(&d.xml, d.input) });
        }
        for c in t.chars.as_slice() {
            f(FlowPart::Char { c: c.c, elem: c.elem, first: c.first != 0 });
        }
        if let Some((what, node)) = crate::tree::text::later::of_flow(&t, budget)? {
            f(FlowPart::Later { what, node });
        }
        if t.unsure {
            f(FlowPart::Unsure);
        }
        Ok(())
    })
}

/// 文字のたどりの勘定と形を確かめる（[`document_parse`] が、木の見積もりの通った文書で呼ぶ）：払いが中止の間隔を超えない・値が
/// 有限・番号と範囲が合う（[`flow_holds`]）・同じ文書なら同じ手間と確保で、出すものも同じ。
fn check_flows(d: &crate::Document<'_>, cancel: &dyn Cancel) -> Result<u64, &'static str> {
    // 展開の数は見積もりが抑えるが、`text` の写しごとに中をたどるので、ファズが長くならないよう手間を抑える
    const WORK: u64 = 1 << 26;
    let run = |bad: &core::cell::Cell<bool>| {
        let budget = Budget::new(Stage::Build, WORK, u64::MAX, cancel);
        // 出したものの要約（FNV-1a を 8 バイトずつ）
        let mut sum = 0xcbf2_9ce4_8422_2325u64;
        let mut add = |v: u64| sum = (sum ^ v).wrapping_mul(0x0100_0000_01b3).rotate_left(29);
        let r = flow_parts(d, &budget, bad, &mut |p| match p {
            FlowPart::Text { node } => add(u64::from(node)),
            FlowPart::Elem {
                parent,
                local,
                from,
                to,
                x,
                y,
                dx,
                dy,
                rotate,
                text_length,
                glyphs,
                boxless,
                boxed,
                visible,
            } => {
                let lists = [x, y, dx, dy, rotate];
                let ok = lists.iter().all(|l| l.iter().all(|v| v.is_finite())) && text_length.is_finite();
                bad.set(bad.get() || !ok);
                for l in lists {
                    add(l.len() as u64);
                    l.iter().for_each(|v| add(v.to_bits()));
                }
                local.iter().for_each(|&b| add(u64::from(b)));
                for v in [parent.unwrap_or(u32::MAX), from, to, boxed] {
                    add(u64::from(v));
                }
                add(text_length.to_bits());
                add(u64::from(glyphs) | u64::from(boxless) << 1 | u64::from(visible) << 2);
            }
            FlowPart::Value { value, .. } => {
                bad.set(bad.get() || !value.is_finite());
                add(value.to_bits());
            }
            FlowPart::Raw { name, value } => {
                add(name.len() as u64);
                add(value.len() as u64);
                value.iter().for_each(|&b| add(u64::from(b)));
            }
            FlowPart::Char { c, elem, first } => add(u64::from(c) << 33 | u64::from(elem) << 1 | u64::from(first)),
            FlowPart::Later { what, node } => add(u64::from(node) << 8 | u64::from(what as u8)),
            FlowPart::Unsure => add(u64::MAX),
        });
        let broken = budget.over_released() || budget.max_spend() >= CANCEL_INTERVAL;
        (r, budget.work(), budget.peak(), broken, sum)
    };
    let bad = core::cell::Cell::new(false);
    let a = run(&bad);
    if bad.get() {
        return Err("文字のたどりの範囲か数が崩れた");
    }
    if a.3 {
        return Err("文字のたどりの勘定が崩れた");
    }
    match a.0 {
        Ok(()) => {}
        Err(Error::Cancelled) => return Ok(a.2),
        Err(Error::Limit(l)) if l.resource == Resource::Work => return Ok(a.2),
        Err(_) => return Err("文字のたどりが誤りを返した"),
    }
    let b = run(&bad);
    if !matches!(b.0, Err(Error::Cancelled)) && (b.1, b.2, b.4) != (a.1, a.2, a.4) {
        return Err("文字のたどりの手間か確保か出すものが、呼ぶたびに違う");
    }
    Ok(a.2)
}

// O：GSUB・GPOS

/// [`ot_shape`] の求め（組み方は H の決める所なので、そのまま渡す）。
#[derive(Debug, Clone, Copy)]
pub struct OtInput<'a> {
    pub text: &'a str,
    /// 書体の文字の種類と言語の系の名前（試す順）
    pub scripts: &'a [[u8; 4]],
    pub langs: &'a [[u8; 4]],
    /// feature の名前・値・段・字の範囲で値が変わるか
    pub features: &'a [([u8; 4], u32, u32, bool)],
    /// 字の範囲での値：名前・始まり・終わりの次・値（名前・始まりの順。重ならない）
    pub ranges: &'a [([u8; 4], u32, u32, u32)],
    /// 正規化した可変の座標（F2DOT14）
    pub coords: &'a [i16],
    /// 結合の記号を、組む前に前の字のまとまりに入れるか（でなければ、1 字ずつ別のまとまり）
    pub join_marks: bool,
    /// 見えない字の送りを 0 にして、字形も返さないか（でなければ、ふつうの字形と同じに残す）
    pub hide: bool,
    /// 右から左に組むか（字形は、見える順に返す）
    pub rtl: bool,
}

/// [`ot_shape`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OtOutcome {
    pub check: Check,
    /// 数えた確保の山・合計・回数（試験で、ヒープの実際の値と比べる）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    pub work: u64,
    pub limited: bool,
    pub cancelled: bool,
    /// 字の数・置き換えたあとの字形の数
    pub chars: usize,
    pub glyphs: usize,
    /// 求めた feature と、字の範囲の数
    pub features: usize,
    pub ranges: usize,
    /// 求めた文字の種類と言語の名前の数と、座標の数
    pub names: usize,
    pub coords: usize,
    /// 計画を作った歩数と、使った歩数（計画の分を含む）
    pub plan_steps: u64,
    pub steps: u64,
    /// 重みを求めた可変の領域の数
    pub regions: usize,
    /// 頭打ち：計画・歩数・字形の数
    pub complex: bool,
    pub exhausted: bool,
    pub capped: bool,
    /// 字形の並び（番号・まとまり・送り・ずれ）のダイジェスト（FNV-1a）
    pub digest: u64,
}

const OT_NOTHING: OtOutcome = OtOutcome {
    check: Check::Ok,
    counted_peak: 0,
    charged_total: 0,
    charges: 0,
    work: 0,
    limited: false,
    cancelled: false,
    chars: 0,
    glyphs: 0,
    features: 0,
    ranges: 0,
    names: 0,
    coords: 0,
    plan_steps: 0,
    steps: 0,
    regions: 0,
    complex: false,
    exhausted: false,
    capped: false,
    digest: 0xcbf2_9ce4_8422_2325,
};

/// 書体（集まりの `face` 番目）で、OpenType の表だけで組む。書体がなければ、何も組まない。
pub fn ot_shape(
    fonts: &crate::FontSet,
    face: usize,
    input: &OtInput<'_>,
    cancel: &dyn Cancel,
    out: &mut dyn FnMut(ShapedGlyph),
) -> OtOutcome {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, cancel);
    let mut seen = OT_NOTHING;
    let no = crate::font::FaceNo(u32::try_from(face).unwrap_or(u32::MAX));
    let done = fonts.face(no).map_or(Ok(()), |f| ot_run(&budget, &f, input, &mut seen, out));
    match done {
        Ok(()) => {}
        Err(Error::Cancelled) => seen.cancelled = true,
        Err(_) => seen.limited = true,
    }
    if budget.bytes() != 0 {
        seen.check = Check::Violation("組み終えたあとに、数えた確保が残った");
    } else if budget.over_released() {
        seen.check = Check::Violation("数えた確保を返しすぎた");
    } else if budget.max_spend() >= CANCEL_INTERVAL {
        seen.check = Check::Violation("1 回の払いが、中止を見る間隔に届いた");
    }
    seen.work = budget.work();
    seen.counted_peak = budget.peak();
    (seen.charged_total, seen.charges) = budget.charged();
    seen
}

/// 組み終えた `seen` の、手間の上（`cost::ot_shape`）。
pub fn ot_shape_most(seen: &OtOutcome) -> u64 {
    cost::ot_shape(&cost::OtWork {
        chars: seen.chars as u64,
        glyphs: seen.glyphs as u64,
        features: seen.features as u64,
        ranges: seen.ranges as u64,
        names: seen.names as u64,
        coords: seen.coords as u64,
        plan: seen.plan_steps,
        axes: seen.regions.saturating_mul(crate::font::varstore::MAX_AXES) as u64,
        steps: seen.steps.saturating_sub(seen.plan_steps),
        lights: crate::text::steps::LIGHT_PER_STEP,
    })
}

/// [`shape_ot`] の `tail` のバイトの数。
pub const OT_TAIL: usize = 20;

/// 集まりの 1 つ目の書体で、`tail` の決める字の並び（320 字まで）と feature・字の範囲・座標を、OpenType の表だけで組む（ファズと変異の
/// 試験）。向きも `tail` で決まる。確かめること：字形の数と歩数が頭打ちの内、手間が歩数と字の数の式の内、まとまりの番号が小さい順（右から左なら
/// 大きい順）で字の数の内、計画が頭打ちを超えたら字形の数が変わらない。
pub fn shape_ot(fonts: &crate::FontSet, tail: &[u8; OT_TAIL], cancel: &dyn Cancel) -> OtOutcome {
    use crate::text::steps::{Steps, glyph_limit};

    // 試験用の書体（`sumie_testkit::font_gen::ot::random`）が持つ字と、持たない字
    const TEXT: [&str; 16] = [
        "a", "b", "c", "d", "e", "f", "\u{301}", "\u{323}", "\u{200d}", "\u{200c}", "\u{34f}", "\u{fe0f}", "\u{20dd}",
        "\u{903}", "\u{3164}", "漢",
    ];
    let [chars @ .., length, times, on, value, start, end, a, b, c, d] = *tail;
    let chars: &[u8; 10] = &chars;
    let mut text = [0u8; 960];
    let mut used = 0usize;
    for _ in 0..=times % 32 {
        for &k in chars.iter().take(usize::from(length % 10).saturating_add(1)) {
            let one = TEXT.get(usize::from(k % 16)).unwrap_or(&"").as_bytes();
            for (to, &from) in text.iter_mut().skip(used).zip(one) {
                *to = from;
            }
            used = used.saturating_add(one.len());
        }
    }
    let bit = |k: u32| on.checked_shr(k).unwrap_or(0) & 1 != 0;
    let (hide, rtl) = (value & 4 != 0, value & 8 != 0);
    let set = |t: &[u8; 4], stage: u32| (*t, 1u32, stage, false);
    let coord = |a, b| i16::from_be_bytes([a, b]).checked_div(2).unwrap_or(0);
    let (start, end) = (u32::from(start.min(end)), u32::from(start.max(end)));
    let input = OtInput {
        text: core::str::from_utf8(text.get(..used).unwrap_or(&[])).unwrap_or(""),
        scripts: &[*b"latn"],
        langs: if bit(6) { &[*b"DEU "] } else { &[] },
        features: &[
            set(b"ccmp", 0),
            set(b"curs", 1),
            set(b"dist", 1),
            (*b"kern", u32::from(bit(0)), 1, bit(1)),
            (*b"liga", u32::from(bit(2)), 1, bit(3)),
            set(b"mark", 1),
            set(b"mkmk", 1),
            set(b"rvrn", 0),
            (*b"ss01", u32::from(value % 4), 1, bit(4)),
            (*b"ss02", u32::from(bit(5)), 2, false),
        ],
        ranges: &[(*b"kern", start, end, 1), (*b"liga", start, end, 1), (*b"ss01", start, end, 2)],
        coords: &[coord(a, b), coord(c, d)],
        join_marks: bit(7),
        hide,
        rtl,
    };
    let (mut count, mut last, mut most, mut ordered) = (0usize, None, 0u32, true);
    let mut seen = ot_shape(fonts, 0, &input, cancel, &mut |g| {
        let before = last.replace(g.cluster).unwrap_or(g.cluster);
        ordered &= if rtl { before >= g.cluster } else { before <= g.cluster };
        most = if most < g.cluster { g.cluster } else { most };
        count = count.saturating_add(1);
    });
    if seen.check != Check::Ok || seen.cancelled || seen.limited {
        return seen;
    }
    let n = seen.chars as u64;
    let what = if count > seen.glyphs || !hide && count != seen.glyphs || seen.glyphs > glyph_limit(n) {
        "字形の数が頭打ちを超えた"
    } else if seen.steps > Steps::new(n).left() || seen.plan_steps > seen.steps && !seen.exhausted {
        "歩数が持ち分を超えた"
    } else if seen.work > ot_shape_most(&seen) {
        "手間が式を超えた"
    } else if !ordered || count > 0 && u64::from(most) >= n {
        "まとまりの番号が崩れた"
    } else if seen.complex && seen.glyphs != seen.chars {
        "頭打ちを超えた計画が、字形の数を変えた"
    } else {
        return seen;
    };
    seen.check = Check::Violation(what);
    seen
}

fn ot_run<'b>(
    budget: &'b Budget<'b>,
    face: &crate::font::basic::Face<'_>,
    input: &OtInput<'_>,
    seen: &mut OtOutcome,
    out: &mut dyn FnMut(ShapedGlyph),
) -> Result<(), Error> {
    use crate::font::sfnt::Tag;
    use crate::font::{Coord, GlyphId};
    use crate::text::buffer::{Glyph, GlyphBuffer, GlyphPos, HIDDEN, IGNORABLE, ZWJ, ZWNJ, invisible, reversed};
    use crate::text::ot::gpos::{MarkWidths, Placing};
    use crate::text::ot::plan::{Ask, FeatureRange, FontFeature, Plan, Side};
    use crate::text::ot::{Layout, gdef::Combining, gsub};
    use crate::text::steps::{Steps, glyph_limit};
    use crate::unicode::{Category, props};

    let layout = Layout::for_face(face, budget)?;
    let mut scripts = MVec::new(budget);
    let mut langs = MVec::new(budget);
    let mut features = MVec::new(budget);
    let mut ranges = MVec::new(budget);
    let mut coords = MVec::new(budget);
    for &t in input.scripts {
        scripts.push(Tag(t))?;
    }
    for &t in input.langs {
        langs.push(Tag(t))?;
    }
    for &(tag, value, stage, ranged) in input.features {
        // `mark`・`mkmk` は、つなぐ印を飛ばさない（`curs` は飛ばす。ほかの feature の決めは H）
        let keep = matches!(&tag, b"mark" | b"mkmk");
        features.push(FontFeature {
            tag: Tag(tag),
            value,
            stage,
            ranged,
            keep_zwj: keep,
            keep_zwnj: keep,
            within: false,
        })?;
    }
    for &(tag, start, end, value) in input.ranges {
        ranges.push(FeatureRange { tag: Tag(tag), start, end, value })?;
    }
    for &c in input.coords {
        coords.push(Coord(c))?;
    }
    let ask = Ask {
        scripts: scripts.as_slice(),
        langs: langs.as_slice(),
        features: features.as_slice(),
        coords: coords.as_slice(),
    };
    (seen.features, seen.ranges) = (ask.features.len(), ranges.len());
    (seen.names, seen.coords) = (ask.scripts.len().saturating_add(ask.langs.len()), ask.coords.len());
    let plan = Plan::new(budget, &layout, &ask)?;
    seen.plan_steps = plan.steps();
    seen.complex = plan.complex();
    seen.regions = plan.regions();

    let chars = input.text.chars().count();
    seen.chars = chars;
    let mut steps = Steps::new(chars as u64);
    let whole = steps.left();
    steps.take_remembered(plan.steps());
    let mut buffer = GlyphBuffer::new(budget, glyph_limit(chars as u64));
    let mut head = 0u32;
    // 前の字の結合のクラス・異体字セレクタの組のすぐ後ろか・次の字
    let (mut before, mut paired, mut rest) = (0u8, false, input.text.chars().skip(1));
    for (i, c) in input.text.chars().enumerate() {
        budget.spend(cost::UNICODE_PROPS)?;
        let own = props(c);
        let next = rest.next();
        let at = u32::try_from(i).unwrap_or(u32::MAX);
        let mut g = Glyph::new(face.glyph(budget, c)?.unwrap_or(GlyphId(0)), at);
        if input.join_marks && matches!(own.category(), Category::Mn | Category::Mc | Category::Me) {
            g.cluster = head;
        }
        head = g.cluster;
        if invisible(c) {
            // 記号の並べ替えを止めている CGJ。組む本体では、文字の種類ごとに直したクラスで正規化が決める（`norm_flags::HOLDS`）。ここは正規化を
            // 通らず、Unicode のクラスのまま比べる：`ot-diff` の字（ラテン文字とターナ文字）に、クラスを直す字はない
            let after = if c == '\u{34f}' { next.map_or(0, |n| props(n).ccc()) } else { 0 };
            let stops = after != 0 && before > after;
            g.flags = IGNORABLE
                | match c {
                    '\u{200c}' => ZWNJ,
                    '\u{200d}' => ZWJ,
                    '\u{34f}' if stops => HIDDEN,
                    '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{e0020}'..='\u{e007f}' => HIDDEN,
                    _ => 0,
                };
        }
        before = own.ccc();
        // 異体字セレクタは、前の字と組になれば（書体の組の字形は見ていない）、記号ではない
        let selector = matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
        let pairs = selector && !paired && i > 0;
        paired = selector && (paired || pairs);
        layout.classify(budget, &mut g, if pairs { Combining::No } else { Combining::of(own.category()) })?;
        buffer.push(g)?;
    }
    gsub::substitute(budget, &mut steps, &layout, &plan, ranges.as_slice(), &mut buffer)?;
    seen.capped = buffer.capped();
    seen.glyphs = buffer.rest();
    let mut pos: MVec<'b, GlyphPos> = MVec::with_capacity(budget, seen.glyphs)?;
    for g in buffer.glyphs() {
        budget.spend(cost::OP_STEP)?;
        let advance = face.advance(g.id).unwrap_or(0);
        pos.push(GlyphPos { x_advance: i32::from(advance), ..GlyphPos::default() })?;
    }
    let mut placing = Placing::new(budget, buffer.glyphs(), pos.as_mut_slice(), input.rtl)?;
    placing.place(budget, &mut steps, &layout, &plan, ranges.as_slice())?;
    if input.rtl {
        // 右から左は、ここで見える順にする（`text::ot::gpos` の頭の注）
        let mut links = placing.pause();
        links.reverse(budget)?;
        buffer.reverse()?;
        reversed(pos.as_mut_slice(), budget)?;
        placing = Placing::resume(budget, buffer.glyphs(), pos.as_mut_slice(), true, links);
    }
    // GPOS に `kern` がなければ `kern` 表も当てる（ADR-42）
    if !plan.has(budget, Side::Gpos, Tag(*b"kern"))? {
        placing.kern(budget, &mut steps, &layout, &plan, ranges.as_slice(), true)?;
    }
    placing.drop_mark_advances(
        budget,
        MarkWidths { by_class: true, by_char: true },
        !layout.places_marks(true, true),
    )?;
    if input.hide {
        placing.drop_hidden(budget)?;
    }
    placing.finish(budget)?;
    seen.exhausted = steps.exhausted();
    seen.steps = whole.saturating_sub(steps.left());
    for (g, p) in buffer.glyphs().iter().zip(pos.as_slice()) {
        budget.spend(cost::OP_STEP)?;
        if input.hide && g.flags & IGNORABLE != 0 {
            continue;
        }
        let (advance, offset) = ([p.x_advance, p.y_advance], [p.x_offset, p.y_offset]);
        let numbers = [u32::from(g.id.0), g.cluster].map(u32::to_be_bytes);
        for b in numbers.iter().chain(&advance.map(i32::to_be_bytes)).chain(&offset.map(i32::to_be_bytes)).flatten() {
            seen.digest = (seen.digest ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
        out(ShapedGlyph { glyph: u32::from(g.id.0), cluster: g.cluster, advance, offset });
    }
    Ok(())
}

/// [`shape_run`] の OpenType の枝。文字の種類と言語の写し・既定の feature は、H の組版ができるまでの仮のもの（照らしの入力の字だけ）。
/// ハングルの `calt` は、照らしの相手の harfrust に合わせて切る（本家の HarfBuzz 15.2.0 と Chrome 159 は切らない。H は切らない）。
fn ot_shape_run(
    fonts: &crate::FontSet,
    face: usize,
    input: &ShapeInput<'_>,
    out: &mut dyn FnMut(ShapedGlyph),
) -> OtOutcome {
    use crate::unicode::{Script, props};
    let mut scripts = input.text.chars().map(|c| props(c).script());
    let own = scripts.find(|s| ![Script::COMMON, Script::INHERITED, Script::UNKNOWN].contains(s));
    let script = own.map(|s| match &s.tag() {
        b"Hira" | b"Kana" => *b"kana",
        b"Laoo" => *b"lao ",
        b"Yiii" => *b"yi  ",
        [a, rest @ ..] => {
            let [b, c, d] = *rest;
            [a | 0x20, b, c, d]
        }
    });
    let lang: &[[u8; 4]] = match input.lang {
        "en" => &[*b"ENG "],
        "de" => &[*b"DEU "],
        "tr" => &[*b"TRK "],
        "ro" => &[*b"ROM "],
        "vi" => &[*b"VIT "],
        "el" => &[*b"ELL "],
        "ru" => &[*b"RUS "],
        "sr" => &[*b"SRB "],
        "ja" => &[*b"JAN "],
        "zh-Hans" => &[*b"ZHS "],
        "ko" => &[*b"KOR "],
        _ => &[],
    };
    let hangul = script == Some(*b"hang");
    const DEFAULT: [&[u8; 4]; 17] = [
        b"abvm", b"blwm", b"calt", b"ccmp", b"clig", b"curs", b"dist", b"kern", b"liga", b"locl", b"ltra", b"ltrm",
        b"mark", b"mkmk", b"rclt", b"rlig", b"rvrn",
    ];
    let mut features = [([0; 4], 0, 0, false); 32];
    let on = DEFAULT.iter().map(|&&t| (t, u32::from(!(hangul && t == *b"calt")), u32::from(t != *b"rvrn"), false));
    let asked = input.features.iter().map(|&(t, v)| (t, v, 1, false));
    let mut n = 0usize;
    for (slot, f) in features.iter_mut().zip(on.chain(asked)) {
        *slot = f;
        n = n.saturating_add(1);
    }
    let ask = OtInput {
        text: input.text,
        scripts: script.as_slice(),
        langs: lang,
        features: features.get(..n).unwrap_or(&[]),
        ranges: &[],
        coords: &[],
        join_marks: true,
        hide: true,
        rtl: false,
    };
    ot_shape(fonts, face, &ask, &Never, out)
}

// K：morx・kerx

/// [`aat_shape`] の入力。
#[derive(Debug, Clone, Copy, Default)]
pub struct AatInput<'a> {
    pub text: &'a str,
    pub features: &'a [([u8; 4], u32)],
    /// 文の言語の札（空なら指定なし）
    pub lang: &'a str,
    /// 書体の GDEF の字形のクラス（字形の番号の順。GDEF に分類の表がなければ空）。3 が記号
    pub classes: &'a [u8],
    /// `trak` に使う大きさ
    pub point_size: Option<f64>,
    /// 右から左に組むか
    pub rtl: bool,
    /// 区切りの向きが、`rtl`（文字の種類の本来の向き）と逆か：字の並びを裏返して組む（`text::aat` の「使い方」の 0）
    pub turned: bool,
}

/// [`aat_shape`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AatOutcome {
    pub check: Check,
    /// 組んだか（書体が読めなかったか、AAT の表が 1 つもなければ偽）
    pub shaped: bool,
    /// 歩数か字形の数の頭打ちに当たって、途中でやめたか
    pub stopped: bool,
    /// 挿入で、字形の数の頭打ちに当たったか
    pub capped: bool,
    /// 使った歩数（置き換えと位置）と、組んだ字形の数
    pub steps: u64,
    pub glyphs: usize,
    /// 数えた確保の山・合計・回数
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    /// 手間（字を字形に写す分を含まない）
    pub work: u64,
    /// 中止で止まったか
    pub cancelled: bool,
}

/// 結合の記号（対のカーニングが飛ばす）と、前の字に続く字（`trak` の量を足さない）の旗。H が決めるまでの、照らしの中だけの番地。
const AAT_MARK: u16 = 0x40;
const AAT_INNER: u16 = 0x4000;

/// 組む前の仕事（正規化・並べ替え・記号と見えない字の扱い・向き。単位 H）が何もかからない字か：[`aat_shape`] を、書体の全部の字を見る組版と
/// 照らせる字。
pub fn aat_plain(c: char) -> bool {
    // 向きを持たない数字と記号だけの並びも、右から左の文字の種類の区画の字なら、照らす相手は右から左とみなす
    c == ' ' || !crate::unicode::props(c).rtl() && !aat_rtl_block(c) && aat_alone(c)
}

/// [`aat_plain`] と同じく、組む前の仕事がかからない、右から左の字か（向きで字形が替わる括弧などは除く）。
pub fn aat_rtl(c: char) -> bool {
    use crate::unicode::{Category, props};
    let p = props(c);
    let letter = matches!(p.category(), Category::Lo | Category::Lu | Category::Ll | Category::Lm);
    p.rtl() && letter && aat_alone(c)
}

/// 右から左の文字の種類の区画の字か。
fn aat_rtl_block(c: char) -> bool {
    matches!(u32::from(c), 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x10800..=0x10fff | 0x1e800..=0x1efff)
}

/// 前後の字と関わらず、分解もしない、見える字か。
fn aat_alone(c: char) -> bool {
    use crate::unicode::{Break, Category, norm::decompose_step, props};
    let p = props(c);
    let odd =
        matches!(p.category(), Category::Cf | Category::Zs | Category::Zl | Category::Zp | Category::Co | Category::Cn);
    // 前後の字と 1 つに見えうる字（記号・国旗・肌の色・ハングル）と、分解する字
    let joined = p.category().is_mark() || p.ignorable() || p.grapheme_break() != Break::Other;
    !(odd || joined || decompose_step(c).is_some())
}

/// 前の字に付く記号（見えない字でないもの）か。`rtl` なら右から左の文字の種類の、でなければ左から右の。分解・合成・並べ替えのかからない
/// 並びかは、照らす側が [`unicode_normalize`] で確かめる。
pub fn aat_mark(c: char, rtl: bool) -> bool {
    let p = crate::unicode::props(c);
    p.category().is_mark() && !p.ignorable() && aat_rtl_block(c) == rtl && (rtl || !p.rtl())
}

/// 幅のない見えない字と、それと間違えやすい、幅を残す字か（Default_Ignorable の全部）。
pub fn aat_hidden(c: char) -> bool {
    crate::unicode::props(c).ignorable()
}

/// 字（L の分類）でなく、前後の字と関わらない字か、国旗の字：本来が右から左の文字の種類の、字のない区切りを作る字。
pub fn aat_bare(c: char) -> bool {
    use crate::unicode::{Break, props};
    let p = props(c);
    !letter(p.category()) && (c == ' ' || aat_alone(c) || p.grapheme_break() == Break::RegionalIndicator)
}

fn letter(c: crate::unicode::Category) -> bool {
    use crate::unicode::Category;
    matches!(c, Category::Lu | Category::Ll | Category::Lt | Category::Lm | Category::Lo)
}

/// 本来が右から左の文字の種類の、左から右に組む区切り `text` を、裏返して右から左に組むか（`text::aat` の「使い方」の 0）：十進の数字か国旗の字が
/// あって、字（L の分類）がなければ、裏返さず、左から右のまま組む。
pub fn aat_turns(text: &str) -> bool {
    use crate::unicode::{Break, Category, props};
    let number = |c: char| props(c).category() == Category::Nd || props(c).grapheme_break() == Break::RegionalIndicator;
    text.chars().any(|c| letter(props(c).category())) || !text.chars().any(number)
}

/// 前の字に続く字か：`trak` の量を足さず、裏返すときに前の字と離さない（`text::aat` の「使い方」の 0・5）。`before` は 1 つ前の字、`flag` は
/// 国旗の組の 1 つ目を見たか。
fn aat_inner(before: Option<char>, flag: &mut bool, c: char) -> bool {
    use crate::unicode::{Break, props};
    let p = props(c);
    let second = std::mem::replace(flag, p.grapheme_break() == Break::RegionalIndicator && !*flag);
    p.category().is_mark()
        || matches!(c, '\u{200d}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{ff9e}' | '\u{ff9f}' | '\u{e0020}'..='\u{e007f}')
        || before == Some('\u{200d}') && p.pictographic()
        || second && p.grapheme_break() == Break::RegionalIndicator
}

/// 1 つの書体（集まりの `face` 番目）の AAT の表だけで、1 つの区切りを組む（単位 K・M の照らしと変異の試験の口）。字形は、左から順に渡す（右から
/// 左でも）。確かめること：字形の数が頭打ちの内・消した字形が残らない・まとまりが順に並び、入力の字を指す・手間が見積もりの式の内。
pub fn aat_shape(
    fonts: &crate::FontSet,
    face: usize,
    input: &AatInput<'_>,
    cancel: &dyn Cancel,
    out: &mut dyn FnMut(ShapedGlyph),
) -> AatOutcome {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, cancel);
    let mut r = AatOutcome {
        check: Check::Ok,
        shaped: false,
        stopped: false,
        capped: false,
        steps: 0,
        glyphs: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    let mut run = || -> Result<Check, Error> {
        let face = u32::try_from(face).ok().and_then(|no| fonts.face(crate::font::FaceNo(no)));
        let Some(face) = face else { return Ok(Check::Ok) };
        run_aat(&budget, face, input, &mut r, out)
    };
    match run() {
        Ok(c) => r.check = c,
        Err(Error::Cancelled) => r.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => r.check = Check::Violation("上限がないのに、AAT の組版が誤りを返した"),
    }
    if r.check == Check::Ok {
        if budget.over_released() {
            r.check = Check::Violation("AAT の組版で、数えた量より多く返した");
        } else if budget.max_spend() >= CANCEL_INTERVAL {
            r.check = Check::Violation("AAT の組版の 1 回の払いが中止の間隔以上");
        }
    }
    let (total, count) = budget.charged();
    AatOutcome { counted_peak: budget.peak(), charged_total: total, charges: count, ..r }
}

/// 書体（集まりの `face` 番目）の `trak` が、`size` の大きさで字形に足す量（書体の単位。端数のまま）。`trak` か `STAT` がなければ `None`。
pub fn aat_tracking(fonts: &crate::FontSet, face: usize, size: Option<f64>) -> Option<f64> {
    use crate::font::sfnt::Table;
    let face = fonts.face(crate::font::FaceNo(u32::try_from(face).ok()?))?;
    face.table(Table::Stat)?;
    Some(crate::text::aat::trak::tracking(face.table(Table::Trak)?, size))
}

/// 払った手間が、見積もりの式の内か。
fn aat_within(work: u64, chars: u64, glyphs: u64, input: &AatInput<'_>) -> Check {
    if work > crate::text::aat::work(chars, glyphs, input.features.len() as u64) {
        return Check::Violation("AAT の組版の手間が見積もりを超えた");
    }
    Check::Ok
}

fn run_aat(
    budget: &Budget<'_>,
    face: crate::font::basic::Face<'_>,
    input: &AatInput<'_>,
    r: &mut AatOutcome,
    out: &mut dyn FnMut(ShapedGlyph),
) -> Result<Check, Error> {
    use crate::font::GlyphId;
    use crate::font::sfnt::Table;
    use crate::text::aat::{Links, Placing, classed, feature, finish, gone, kern, kerx, morx, trak};
    use crate::text::buffer::{Glyph, GlyphBuffer, GlyphPos, IGNORABLE, Lig, invisible};
    use crate::text::steps::{Steps, glyph_limit};

    let count = input.text.chars().count();
    let chars = u64::try_from(count).unwrap_or(u64::MAX);
    let mut buffer = GlyphBuffer::new(budget, glyph_limit(chars));
    let (mut before, mut flag) = (None, false);
    // 前の字に続く字の印（いちばん上のビット）の付いた字
    let mut text: MVec<'_, u32> = MVec::with_capacity(budget, count)?;
    for c in input.text.chars() {
        budget.spend(cost::UNICODE_PROPS)?;
        text.push(u32::from(c) | if aat_inner(before, &mut flag, c) { 1 << 31 } else { 0 })?;
        before = Some(c);
    }
    let mut put = |k: usize, cluster: usize| -> Result<(), Error> {
        let packed = text.get(k).copied().unwrap_or(0);
        let c = char::from_u32(packed & !(1 << 31)).unwrap_or('\0');
        let mut flags = if invisible(c) { IGNORABLE } else { 0 };
        flags |= if crate::unicode::props(c).category() == crate::unicode::Category::Mn { AAT_MARK } else { 0 };
        flags |= if packed >> 31 != 0 { AAT_INNER } else { 0 };
        let id = face.glyph(budget, c)?.unwrap_or(GlyphId(0));
        let no = |k: usize| u32::try_from(k).unwrap_or(u32::MAX);
        buffer.push(Glyph { flags, cluster: no(cluster), ..Glyph::new(id, no(k)) })
    };
    // 「使い方」の 0：続く字を離さずに、終わりから並べる
    let mut end = if input.turned { count } else { 0 };
    while end > 0 {
        let inner = |k: &usize| text.get(*k).is_some_and(|c| c >> 31 != 0);
        let from = (0..end).rev().find(|k| !inner(k)).unwrap_or(0);
        (from..end).try_for_each(|k| put(k, from))?;
        end = from;
    }
    (0..if input.turned { 0 } else { count }).try_for_each(|k| put(k, k))?;
    let start = budget.work();
    let mut steps = Steps::new(chars);
    let whole = steps.left();
    let glyphs = face.record().glyphs;
    if let Some(d) = face.table(Table::Morx) {
        r.shaped = true;
        let wanted = feature::wanted(budget, input.features.iter().copied(), face.table(Table::Feat))?;
        let asked = feature::Asked {
            wanted: wanted.as_slice(),
            lang: input.lang.as_bytes(),
            ltag: face.table(Table::Ltag),
            rtl: input.rtl,
        };
        r.stopped = !morx::substitute(d, glyphs, &asked, &mut buffer, &mut steps, budget)?;
        r.capped = buffer.capped();
    }
    // 対のカーニングが飛ばす記号は、GDEF に分類の表があれば、置き換えたあとの字形で決める
    for k in 0..if input.classes.is_empty() { 0 } else { buffer.rest() } {
        budget.spend(cost::OP_STEP)?;
        if let Some(g) = buffer.ahead_mut(k) {
            let mark = input.classes.get(usize::from(classed(g).0)) == Some(&3);
            g.flags = g.flags & !AAT_MARK | if mark { AAT_MARK } else { 0 };
        }
    }
    let shaped = buffer.rest();
    if shaped < count || shaped > glyph_limit(chars) {
        return Ok(Check::Violation("AAT の置き換えで、字形の数が減ったか、頭打ちを超えた"));
    }
    // 「使い方」の 3：GPOS を当てる書体なら、消した字形を先に取り除く。位置は、見た目の順の並びで決める
    if face.table(Table::Gpos).is_some() && face.table(Table::Kerx).is_none() {
        finish(&mut buffer, &mut MVec::new(budget))?;
    }
    if input.rtl {
        buffer.reverse()?;
    }
    let line = buffer.glyphs();
    let mut pos: MVec<'_, GlyphPos> = MVec::with_capacity(budget, line.len())?;
    for g in line {
        budget.spend(cost::OP_STEP)?;
        pos.push(GlyphPos { x_advance: face.advance(g.id).unwrap_or(0).into(), ..GlyphPos::default() })?;
    }
    let mut placing = Placing {
        glyphs: line,
        pos: pos.as_mut_slice(),
        links: Links::new(budget),
        kern: input.features.iter().rev().find(|f| &f.0 == b"kern").is_none_or(|f| f.1 != 0),
        pairs_only: false,
        skip: IGNORABLE | AAT_MARK,
        count: glyphs,
    };
    let kern = face.table(Table::Kern).filter(|d| kern::is_apple(d));
    let placed = if let Some(d) = face.table(Table::Kerx) {
        r.shaped = true;
        kerx::apply_kerx(d, face.table(Table::Ankr), &mut placing, &mut steps, budget)?
    } else if let Some(d) = kern {
        r.shaped = true;
        kern::apply_kern(d, &mut placing, &mut steps, budget)?
    } else {
        true
    };
    r.stopped |= !placed;
    let links = placing.links;
    // `text::aat` の「使い方」の 4：見えない字の送りと横のずれは、結びを直す前に 0 にする（記号の送りは H が決めるので、ここでは残す）
    for (g, p) in line.iter().zip(pos.as_mut_slice()) {
        budget.spend(cost::OP_STEP)?;
        if g.flags & IGNORABLE != 0 {
            (p.x_advance, p.x_offset) = (0, 0);
        }
    }
    if let (Some(d), Some(_)) = (face.table(Table::Trak), face.table(Table::Stat)) {
        r.shaped = true;
        // 「使い方」の 5 のとおり、量の個数を数えて足す（照らす相手は書体の単位で組ませた hb-shape なので、量を整数に丸める）
        let by = (trak::tracking(d, input.point_size) + 0.5).floor() as i32;
        let mut before: MVec<'_, i32> = MVec::with_capacity(budget, line.len())?;
        let mut count = 0i32;
        for (k, g) in line.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            before.push(count)?;
            let first = if input.rtl { line.len().saturating_sub(1) } else { 0 };
            let takes = (k == first || g.flags & AAT_INNER == 0) && g.flags & IGNORABLE == 0;
            count = count.saturating_add(takes.into());
        }
        let roots = links.settle(pos.as_mut_slice())?;
        for (k, p) in pos.as_mut_slice().iter_mut().enumerate() {
            budget.spend(cost::OP_STEP)?;
            let at = |k: usize| before.get(k).copied().unwrap_or(count);
            let own = at(k.saturating_add(1)).saturating_sub(at(k));
            let root = roots.get(k).and_then(|&r| usize::try_from(r).ok()).unwrap_or(k);
            p.x_advance = p.x_advance.saturating_add(by.saturating_mul(own));
            p.x_offset = p.x_offset.saturating_add(by.saturating_mul(at(root).saturating_sub(at(k))));
        }
    } else {
        links.settle(pos.as_mut_slice())?;
    }
    finish(&mut buffer, &mut pos)?;
    let line = buffer.glyphs();
    if line.len() != pos.len() || line.iter().any(|g| gone(g) || g.lig != Lig::default()) {
        return Ok(Check::Violation("消した字形か、その印が残ったか、位置の数が字形の数と違う"));
    }
    // もとの字の順の、始めの字形と終わりの字形
    let falling = input.rtl != input.turned;
    let ends = if falling { [line.last(), line.first()] } else { [line.first(), line.last()] };
    if line
        .iter()
        .zip(line.iter().skip(1))
        .any(|(a, b)| if falling { a.cluster < b.cluster } else { a.cluster > b.cluster })
        || ends[1].is_some_and(|g| u64::from(g.cluster) >= chars)
        || ends[0].is_some_and(|g| g.cluster != 0)
    {
        return Ok(Check::Violation("AAT の置き換えで、まとまりの順が崩れたか、入力の外を指した"));
    }
    r.work = budget.work().saturating_sub(start);
    r.steps = whole.saturating_sub(steps.left());
    r.glyphs = line.len();
    let within = aat_within(r.work, chars, shaped as u64, input);
    if within != Check::Ok {
        return Ok(within);
    }
    // 見えない字の字形は描かない。hb-shape は空白の字形に替えて出すので、それに揃える（空白のない書体では、そのまま残す）
    let blank = face.glyph(budget, ' ')?.filter(|g| g.0 != 0);
    for (g, p) in line.iter().zip(pos.as_slice()) {
        let id = blank.filter(|_| g.flags & IGNORABLE != 0).unwrap_or(g.id);
        out(ShapedGlyph {
            glyph: id.0.into(),
            cluster: g.cluster,
            advance: [p.x_advance, p.y_advance],
            offset: [p.x_offset, p.y_offset],
        });
    }
    Ok(Check::Ok)
}

// V：avar・gvar

/// 書体の指定（[`font_variations`] に渡す）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VarAsk<'a> {
    pub weight: f64,
    /// 幅（%）
    pub stretch: f64,
    /// 傾き：0 は normal、1 は italic、2 は oblique（角度つき）
    pub style: (u8, f64),
    pub size: f64,
    pub optical: bool,
    /// 代わりの書体として選んだ書体か
    pub substitute: bool,
    /// `font-variation-settings`
    pub settings: &'a [([u8; 4], f64)],
}

/// 可変の書体の、指定 1 つでの字形 1 つ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VarGlyph<'a> {
    /// 指定の番号（渡した並びの中）
    pub ask: usize,
    /// 座標（軸の順の F2DOT14。既定の実体は空）
    pub coords: &'a [i16],
    /// 高さ：上・下（下向きに正）・x の高さ・大文字の高さ。既定の実体のものと、この座標のもの
    pub default_heights: [i32; 4],
    pub heights: [i32; 4],
    /// 横書きの送り（書体の単位）と、それを求めるのに払った手間
    pub advance: Option<i32>,
    pub advance_work: u64,
    /// 輪郭（輪郭の表のない書体では、壊れた字形と同じ空）
    pub outline: GlyphOutline<'a>,
}

/// 可変の書体の、1 つの字形の輪郭か送りを読む手間の上限（[`GLYPH_WORK`] に、組と差分の頭打ちの分を足したもの。どんな入力でも
/// 超えない）。
pub const VAR_GLYPH_WORK: u64 = 1 << 26;

/// フォントのファイル 1 つの、書体ごと・指定（`asks`）ごとに、座標・高さと、`glyphs` の範囲の字形の送りと輪郭を求めて `out` に渡す
/// （M5 の単位 V の対象 `font_var`）。`face` を書けば、ファイルの中のその番号の書体だけ。確かめること：座標の番号は（書体, 座標）が
/// 同じときだけ同じで、既定の実体だけが 0・指定を逆の順に読んだ別の置き場でも、座標・高さ・送り・輪郭が同じ・既定の実体の輪郭は差分の口を
/// 通さないものと同じ・1 つの字形の手間が [`VAR_GLYPH_WORK`] の内・輪郭の形・勘定。
pub fn font_variations(
    source: &crate::FontSource,
    face: Option<u32>,
    asks: &[VarAsk<'_>],
    glyphs: core::ops::Range<u32>,
    cancel: &dyn Cancel,
    out: &mut dyn FnMut(&VarGlyph<'_>),
) -> OutlineOutcome {
    let budget = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, cancel);
    let mut r = OutlineOutcome {
        check: Check::Ok,
        faces: 0,
        glyphs: 0,
        broken: 0,
        complex: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    match run_font_variations(&budget, source, (face, asks, glyphs), &mut r, out) {
        Ok(c) => r.check = c,
        Err(Error::Cancelled) => r.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => r.check = Check::Violation("上限がないのに、可変の書体の読みが誤りを返した"),
    }
    if r.check == Check::Ok {
        if budget.over_released() {
            r.check = Check::Violation("可変の書体の読みで、数えた量より多く返した");
        } else if budget.max_spend() >= CANCEL_INTERVAL {
            r.check = Check::Violation("可変の書体の読みの 1 回の払いが中止の間隔以上");
        }
    }
    let (total, count) = budget.charged();
    OutlineOutcome { counted_peak: budget.peak(), charged_total: total, charges: count, work: budget.work(), ..r }
}

/// 指定 1 つを読む：座標の番号。
fn locate_ask<'b>(
    budget: &'b Budget<'b>,
    vars: &mut crate::font::var::Variations<'b>,
    no: crate::font::FaceNo,
    face: crate::font::basic::Face<'_>,
    ask: &VarAsk<'_>,
) -> Result<crate::font::CoordsNo, Error> {
    use crate::font::spec::{AxisValue, Families, FontSpec, Slope};
    let mut variations = MVec::new(budget);
    for &(tag, value) in ask.settings {
        variations.push(AxisValue { axis: crate::font::sfnt::Tag(tag), pad: [0; 4], value })?;
    }
    let spec = FontSpec {
        families: Families { names: &[], ends: &[] },
        weight: ask.weight,
        stretch: ask.stretch,
        slope: match ask.style {
            (0, _) => Slope::Normal,
            (1, _) => Slope::Italic,
            (_, a) => Slope::Oblique(a),
        },
        size: ask.size,
        optical: ask.optical,
        variations: variations.as_slice(),
        language: None,
    };
    vars.locate(no, face, &spec, ask.substitute)
}

/// 高さの 4 つの数。
fn four(h: crate::font::var::FaceHeights) -> [i32; 4] {
    [h.ascent, h.descent, h.x_height, h.cap_height]
}

fn run_font_variations(
    budget: &Budget<'_>,
    source: &crate::FontSource,
    (only, asks, range): (Option<u32>, &[VarAsk<'_>], core::ops::Range<u32>),
    r: &mut OutlineOutcome,
    out: &mut dyn FnMut(&VarGlyph<'_>),
) -> Result<Check, Error> {
    use crate::font::outline::{Fixed, Outlines, Scratch, State};
    use crate::font::var::Variations;
    use crate::font::{CoordsNo, FaceNo, GlyphId};

    let set = crate::FontSet::register(budget, core::slice::from_ref(source), u32::MAX)?;
    let mut vars = Variations::new(budget);
    let mut others = Variations::new(budget);
    let (mut scratch, mut again) = (Scratch::new(budget), Scratch::new(budget));
    let (mut verbs, mut points) = (MVec::new(budget), MVec::new(budget));
    let (mut verbs2, mut points2) = (MVec::new(budget), MVec::new(budget));
    let mut coords = MVec::new(budget);
    // ここまでに出た（書体, 座標の番号）
    let mut seen: MVec<'_, FaceNo> = MVec::new(budget);
    for no in 0..u32::try_from(set.faces().len()).unwrap_or(0) {
        let no = FaceNo(no);
        let Some(face) = set.face(no) else { return Ok(Check::Violation("登録した書体が読めない")) };
        let index = face.record().index;
        if face.fvar().is_none() || only.is_some_and(|k| k != index) {
            continue;
        }
        r.faces = r.faces.saturating_add(1);
        let outlines = Outlines::open(budget, face)?;
        let default_heights = four(vars.heights(face, CoordsNo(0)));
        // 別の置き場は、指定を逆の順に読む
        for ask in asks.iter().rev() {
            locate_ask(budget, &mut others, no, face, ask)?;
        }
        for (k, ask) in asks.iter().enumerate() {
            let at = locate_ask(budget, &mut vars, no, face, ask)?;
            let other = locate_ask(budget, &mut others, no, face, ask)?;
            if (at.0 == 0) != (other.0 == 0)
                || vars.coords(at) != others.coords(other)
                || vars.heights(face, at) != others.heights(face, other)
                || (at.0 == 0) != vars.coords(at).iter().all(|c| c.0 == 0)
            {
                return Ok(Check::Violation("座標か高さが、読む順で変わった"));
            }
            // 番号は 1 から順に付き、書体と座標が同じときだけ同じ
            if let Some(new) = usize::try_from(at.0).ok().and_then(|n| n.checked_sub(1)) {
                if new > seen.len() {
                    return Ok(Check::Violation("座標の番号が飛んだ"));
                }
                if new == seen.len() {
                    let mut known = (1..at.0).map(CoordsNo).zip(seen.as_slice());
                    if known.any(|(n, &f)| f == no && vars.coords(n) == vars.coords(at)) {
                        return Ok(Check::Violation("同じ座標に 2 つの番号が付いた"));
                    }
                    seen.push(no)?;
                } else if seen.get(new) != Some(&no) {
                    return Ok(Check::Violation("別の書体の座標と同じ番号になった"));
                }
            }
            coords.clear();
            for c in vars.coords(at) {
                coords.push(c.0)?;
            }
            let heights = four(vars.heights(face, at));
            let glyphs = u32::from(face.record().glyphs);
            for g in range.start..range.end.min(glyphs.saturating_add(1)) {
                let Ok(g) = u16::try_from(g) else { break };
                let id = GlyphId(g);
                let start = budget.work();
                let advance = vars.glyph_advance(face, at, id)?;
                let advance_work = budget.work().saturating_sub(start);
                verbs.clear();
                points.clear();
                verbs2.clear();
                points2.clear();
                let nothing = crate::font::outline::Drawn { bounds: crate::geom::Rect::EMPTY, state: State::Broken };
                let (mut first, mut second) = (nothing, nothing);
                let start = budget.work();
                if let Some(o) = outlines {
                    first = o.draw(budget, &mut scratch, id, &mut vars.deltas(face, at), &mut verbs, &mut points)?;
                }
                let work = budget.work().saturating_sub(start);
                if let Some(o) = outlines {
                    second = if at.0 == 0 {
                        o.draw(budget, &mut again, id, &mut Fixed, &mut verbs2, &mut points2)?
                    } else {
                        o.draw(budget, &mut again, id, &mut others.deltas(face, other), &mut verbs2, &mut points2)?
                    };
                }
                if work.max(advance_work) > VAR_GLYPH_WORK {
                    return Ok(Check::Violation("可変の字形 1 つの手間が上限を超えた"));
                }
                if second != first
                    || verbs.as_slice() != verbs2.as_slice()
                    || points.as_slice() != points2.as_slice()
                    || others.glyph_advance(face, other, id)? != advance
                {
                    return Ok(Check::Violation("2 度目に読んだ可変の字形が違う"));
                }
                if first.state != State::Read && !(verbs.is_empty() && points.is_empty() && first.bounds.is_empty()) {
                    return Ok(Check::Violation("読めなかった可変の字形が、輪郭を残した"));
                }
                if let Some(what) = outline_shape(verbs.as_slice(), points.as_slice(), &first.bounds) {
                    return Ok(Check::Violation(what));
                }
                r.glyphs = r.glyphs.saturating_add(1);
                let state = match first.state {
                    State::Read => GlyphState::Read,
                    State::Broken => {
                        r.broken = r.broken.saturating_add(1);
                        GlyphState::Broken
                    }
                    State::TooComplex => {
                        r.complex = r.complex.saturating_add(1);
                        GlyphState::TooComplex
                    }
                };
                let b = first.bounds;
                let bounds = (!b.is_empty()).then_some([b.x0, b.y0, b.x1, b.y1]);
                let (v, c) = (verbs.as_slice(), points.as_slice());
                let outline = GlyphOutline { face: index, glyph: g, state, verbs: v, coords: c, bounds, work };
                let coords = coords.as_slice();
                out(&VarGlyph { ask: k, coords, default_heights, heights, advance, advance_work, outline });
            }
        }
    }
    Ok(Check::Ok)
}

// V1：縦書きの送りと原点

mod vert;
pub use vert::{VertAnswer, VertUnits, font_verticals};

// H：組版の全体（`shape_run` の中身も）

mod cells;
mod item;
mod shape;
pub use cells::{
    CellsDone, InkGlyph, TextCase, TextCell, TextElement, lay_texts, lay_texts_with, text_cells, text_ink,
};
pub use item::{ItemGlyph, ItemOutcome, ItemPart, ItemSpan, ItemValues, shape_items, shape_items_with, text_items};
pub use shape::{
    JoinedText, ShapeOutcome, SpanGlyph, SpanRun, shape_joined, shape_joined_with, shape_spans, shape_texts,
    shape_texts_with,
};

// L：位置

use crate::text::layout::{ChunkAnchor, KeptSpaces};

/// [`text_layout_ops`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextLayoutOutcome {
    pub check: Check,
    /// 数えた確保の山・合計・回数（試験で、ヒープの実際の値と比べる）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    pub work: u64,
    pub limited: bool,
    pub cancelled: bool,
    /// 字・要素・かけらの数と、素朴な求め方と照らしたか・そのうち `textLength` の効いたもの
    pub chars: usize,
    pub spans: usize,
    pub pieces: usize,
    pub compared: bool,
    pub fitted: bool,
    /// 素朴な求め方と照らした文に、頭の空白のすぐ後ろで切れる所（[`splits_after_indent`]）があったか
    pub indented: bool,
    /// 同じく、かけらの見た目の順が、字の順と違ったか
    pub turned: bool,
    /// 割り当てと並べた結果の、すべての数のビットのダイジェスト（FNV-1a）
    pub digest: u64,
}

impl TextLayoutOutcome {
    const NONE: TextLayoutOutcome = TextLayoutOutcome {
        check: Check::Ok,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        limited: false,
        cancelled: false,
        chars: 0,
        spans: 0,
        pieces: 0,
        compared: false,
        fitted: false,
        indented: false,
        turned: false,
        digest: 0,
    };
}

/// 頭の 1 バイトの旗：手間の上限を 2 バイト目で小さくする・端の数（とても大きい数・NaN など）を混ぜる・字の数を 64 倍にする・要素を
/// 深い入れ子にする・範囲を壊す（端の数の旗がないとき）。残りの下のビットは倍率の番号。
const PLACE_LIMIT: u8 = 0x80;
const PLACE_WILD: u8 = 0x40;
const PLACE_LONG: u8 = 0x20;
const PLACE_DEEP: u8 = 0x10;
const PLACE_BROKEN: u8 = 0x08;

const PLACE_CHARS: [char; 16] = [
    'a',
    'b',
    'c',
    ' ',
    'd',
    '\u{a0}',
    '\u{301}',
    'e',
    '\u{200b}',
    '\u{fffc}',
    '\u{200c}',
    '\u{ff9e}',
    '\u{200d}',
    '\u{e0001}',
    '漢',
    'h',
];
const PLACE_ADVANCES: [i32; 16] =
    [500, 250, 1000, 333, 652, 0, -200, 670, 1, 88, 2048, 501, 499, 777, i32::MAX, i32::MIN];
const PLACE_NUMBERS: [f64; 32] = [
    0.0,
    10.0,
    -5.0,
    3.5,
    100.0,
    -40.0,
    7.25,
    84.865,
    1.8933912,
    1.0,
    286.69,
    90.0,
    -90.0,
    45.0,
    12.0,
    20.0,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::MAX,
    f64::MIN,
    f64::MIN_POSITIVE,
    1e30,
    -1e30,
    1e-30,
    1e15,
    -0.0,
    1e300,
    -1e300,
    5e-324,
    65536.0,
    -1e9,
];
const PLACE_SCALES: [f64; 16] =
    [1.0, 2.0, 0.5, 1.5, 3.7, 16.0, 0.21, 1.7, f64::NAN, 0.0, f64::INFINITY, 1e-30, 1e30, -2.0, 1e-10, 1e10];

/// バイト列から数を順に読む（終わりの後ろは 0）。
struct PlaceBytes<'a> {
    data: core::slice::Iter<'a, u8>,
    wild: bool,
}

impl PlaceBytes<'_> {
    fn byte(&mut self) -> u8 {
        self.data.next().copied().unwrap_or(0)
    }

    /// 数（端の数は、旗があるときだけ）。
    fn number(&mut self) -> f64 {
        let b = usize::from(self.byte());
        let i = if self.wild && b >= 0xe0 { b & 0x1f } else { b & 0xf };
        PLACE_NUMBERS.get(i).copied().unwrap_or(0.0)
    }

    /// 0〜3 個か、まれに 9 個の数の並び。
    fn list(&mut self, on: bool, out: &mut MVec<'_, f64>) -> Result<crate::text::input::TextRange, Error> {
        let from = u32::try_from(out.len()).unwrap_or(u32::MAX);
        if on {
            let b = self.byte() & 0xf;
            for _ in 0..if b == 0xf { 9 } else { (b & 3).saturating_add(1) } {
                out.push(self.number())?;
            }
        }
        Ok(crate::text::input::TextRange { from, to: u32::try_from(out.len()).unwrap_or(u32::MAX) })
    }
}

/// 文字の位置（`text::layout`。M5 の単位 L）：割り当てと並べ方を、バイト列から作った字・要素・組み結果で動かす。確かめること：数が
/// 有限で大きすぎない・まとまりが字の全部を、かけらが字形とまとまりの全部をすき間なく覆う・手間と確保が `cost` の式の内・1 回の払い・返しすぎ、
/// 小さい入力では、段 × 字の素朴な求め方と同じ。
pub fn text_layout_ops(data: &[u8]) -> TextLayoutOutcome {
    text_layout_ops_with(data, &Never)
}

/// [`text_layout_ops`] を、渡した中止の印で回す。
pub fn text_layout_ops_with(data: &[u8], cancel: &dyn Cancel) -> TextLayoutOutcome {
    let flags = data.first().copied().unwrap_or(0);
    let limit = if flags & PLACE_LIMIT != 0 {
        1u64.checked_shl(u32::from(data.get(1).copied().unwrap_or(0) % 20).saturating_add(4)).unwrap_or(u64::MAX)
    } else if place_broken(flags) {
        // 区切りが重なれば、見積もりを超えうる
        1 << 24
    } else {
        1 << 40
    };
    let budget = Budget::new(Stage::Build, limit, 1 << 40, cancel);
    let mut out = TextLayoutOutcome::NONE;
    // 手間の上限に使わなければ、2 バイト目は頭の空白の形
    let indent = if flags & PLACE_LIMIT == 0 { data.get(1).copied().unwrap_or(0) } else { 0 };
    let r = run_text_layout(&budget, data.get(2..).unwrap_or(&[]), flags, indent, &mut out);
    settle_layout(&budget, r, limit == 1 << 40, &mut out);
    out
}

/// 終わりの勘定を確かめて、答えに入れる。`open` は、断るはずのない広い上限か。
fn settle_layout(budget: &Budget<'_>, r: Result<Check, Error>, open: bool, out: &mut TextLayoutOutcome) {
    out.check = match r {
        Ok(Check::Violation(v)) => Check::Violation(v),
        // 本物のメモリ不足は、断ってよい
        Err(Error::Limit(l)) if open && l.resource != Resource::Allocator => Check::Violation("広い上限で断った"),
        _ if budget.over_released() || budget.bytes() != 0 => Check::Violation("数えた確保を返し違えた"),
        _ if budget.max_spend() >= CANCEL_INTERVAL => Check::Violation("1 回の払いが中止の間隔を超えた"),
        Err(Error::Limit(_)) => {
            out.limited = true;
            Check::Ok
        }
        Err(Error::Cancelled) => {
            out.cancelled = true;
            Check::Ok
        }
        Err(_) => Check::Violation("Limit・Cancelled でない誤り"),
        Ok(c) => c,
    };
    (out.charged_total, out.charges) = budget.charged();
    (out.counted_peak, out.work) = (budget.peak(), budget.work());
}

/// 前提を破った入力（範囲の重なり・すき間・逆順、短い割り当て）にするか。
fn place_broken(flags: u8) -> bool {
    flags & (PLACE_WILD | PLACE_BROKEN) == PLACE_BROKEN
}

/// 範囲を、`k` で決まる形に壊す（半分はそのまま）。
fn stray(r: &mut crate::text::input::TextRange, k: u8) {
    match k & 0xf {
        0 => (r.from, r.to) = (r.to, r.from),
        1 => r.to = u32::MAX,
        2 => r.from = 0,
        3 => r.from = r.from.saturating_add(3),
        4 => r.to = r.from,
        5 => r.to = r.to.saturating_add(5),
        6 => (r.from, r.to) = (u32::MAX, u32::MAX),
        7 => r.from = r.from.saturating_sub(4),
        _ => {}
    }
}

/// 素の値の組（位置に効くものだけを変える）。
const PLACE_STYLE: crate::text::input::TextStyle = {
    use crate::text::input as t;
    let none = t::TextRange { from: 0, to: 0 };
    t::TextStyle {
        names: none,
        name_ends: none,
        lang: none,
        axes: none,
        features: none,
        weight: 400.0,
        stretch: 100.0,
        angle: 0.0,
        size: 16.0,
        letter_spacing: 0.0,
        word_spacing: 0.0,
        adjust: 0.0,
        variants: 0,
        posture: t::Posture::Normal,
        kerning: t::Kerning::Auto,
        caps: t::CapsVariant::Normal,
        rendering: t::TextRendering::Auto,
        trim: t::SpacingTrim::Normal,
        adjust_metric: t::AdjustMetric::None,
        adjust_from_font: false,
        optical: true,
        synth_weight: true,
        synth_style: true,
        synth_caps: true,
        stance: t::Stance::Flat,
    }
};

/// 双方向の段（`marked` なら差し込んだ囲みの字も。どちらも `more` から）。前の字に付く字の段は、前の字と同じ。UAX #9 の作る並びでなくてもよい。
fn put_levels<'b>(
    budget: &'b Budget<'b>,
    chars: &mut [crate::text::input::TextChar],
    marked: bool,
    more: &[u8],
) -> Result<MVec<'b, crate::text::bidi::BidiMark>, Error> {
    let mut isolates = MVec::new(budget);
    let mut level = more.first().copied().unwrap_or(0) & 1;
    let mut more = more.iter().rev().cycle();
    for (i, c) in (0u32..).zip(chars.iter_mut()) {
        let k = more.next().copied().unwrap_or(0);
        if k & 3 == 0 && !extends(c.c) {
            level = [0, 1, 1, 2, 1, 3, 2, 0, 4, 1, 5, 2, 3, 1, 6, 7].get(usize::from(k >> 4)).copied().unwrap_or(0);
            for n in 0..if marked { k >> 2 & 3 } else { 0 } {
                let level = level.saturating_sub(n);
                isolates.push(crate::text::bidi::BidiMark { at: i, level, pad: [0; 3] })?;
            }
        }
        c.level = level;
    }
    Ok(isolates)
}

/// 右から左の区切りの字形を、見た目の順（左から）にする。`trak` の回数は、左から数え直す（前からのずれは残す）。
fn turn_run(run: &crate::text::shaped::ShapedRun, glyphs: &mut [crate::text::shaped::RunGlyph]) {
    use crate::text::shaped::glyph_flags;
    let glyphs = glyphs.get_mut(run.glyphs.from as usize..run.glyphs.to as usize).unwrap_or(&mut []);
    let counts = |glyphs: &mut [crate::text::shaped::RunGlyph], add: bool| {
        let mut count = 0u32;
        for g in glyphs {
            g.tracks = if add { g.tracks.wrapping_add(count) } else { g.tracks.wrapping_sub(count) };
            count = count.saturating_add(u32::from(g.flags & glyph_flags::TRACKED != 0));
            if add && g.tracks > 1 << 31 {
                g.tracks = 0;
            }
        }
    };
    counts(glyphs, false);
    glyphs.reverse();
    counts(glyphs, true);
}

/// `indent` は、文の頭に置く空白の数（下の 2 ビット）・それを含む要素の空白の残し方（次のビット）・双方向の段を付けるか・囲みの字を差し込むか
/// （その次の 2 ビット）。
fn run_text_layout<'b>(
    budget: &'b Budget<'b>,
    data: &[u8],
    flags: u8,
    indent: u8,
    out: &mut TextLayoutOutcome,
) -> Result<Check, Error> {
    use crate::font::{CoordsNo, FaceNo, GlyphId};
    use crate::text::buffer::GlyphPos;
    use crate::text::input::{TextChar, TextInput, TextRange, TextRendering, WritingMode};
    use crate::text::layout::{
        LengthFit, PlaceInput, PlaceSpan, arrange_bound, arrange_text, assign_places, places_bound,
    };
    use crate::text::shaped::{RunGlyph, RunStance, ShapedRun, ShapedText, glyph_flags, marks};
    let no = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let broken = place_broken(flags);
    let wild = broken || flags & PLACE_WILD != 0;
    let mut b = PlaceBytes { data: data.iter(), wild };
    let scale = PLACE_SCALES.get(usize::from(flags & if wild && !broken { 0xf } else { 0x7 })).copied().unwrap_or(1.0);

    // 値の組：大きさ・字の間・語の間・`geometricPrecision`（1 つの文でまざってもよい）
    let mut styles = MVec::new(budget);
    let kinds = b.byte();
    for k in 0..4u32 {
        let on = |bit: u32| u32::from(kinds).checked_shr(bit.saturating_add(k)).unwrap_or(0) & 1 != 0;
        let mut s = PLACE_STYLE;
        s.size = if on(0) { b.number() } else { [16.0, 10.0, 24.5, 0.0].get(k as usize).copied().unwrap_or(0.0) };
        if on(4) {
            (s.letter_spacing, s.word_spacing) = (b.number(), b.number());
        }
        // 0xf0 なら全部。ほかは、大きさも間も書いた、奇数の番号の組だけ
        let precise = kinds == 0xf0 || (on(0) && on(4) && k & 1 == 1);
        s.rendering = if precise { TextRendering::GeometricPrecision } else { TextRendering::Auto };
        styles.push(s)?;
    }
    // 要素：行きがけの順に、必ず入れ子になるように。文字の節の境は、要素の始めと終わり
    let mut chars = MVec::new(budget);
    let count = usize::from(b.byte()).saturating_mul(if flags & PLACE_LONG != 0 { 64 } else { 1 });
    let end = no(count);
    let mut numbers = MVec::new(budget);
    let mut spans: MVec<'_, PlaceSpan> = MVec::new(budget);
    let mut nodes = MVec::new(budget);
    let mut open: MVec<'_, u32> = MVec::new(budget);
    let mut at = 0u32;
    let mut stretched = 0u64;
    let mut fitted = 0u64;
    let deep = flags & PLACE_DEEP != 0;
    let directed = indent & 8 != 0;
    for _ in 0..usize::from(b.byte()).saturating_mul(if deep { 4 } else { 1 }) {
        let shape = b.byte();
        if !deep {
            for _ in 0..shape & 3 {
                if let Some(to) = open.pop() {
                    at = at.max(to);
                    nodes.push(at)?;
                }
            }
        }
        while open.last().is_some_and(|&to| to < at) {
            open.pop();
        }
        let outer = open.last().copied().unwrap_or(end);
        at = at.saturating_add(u32::from(shape >> 2 & if deep { 0 } else { 7 })).min(outer);
        let long = b.byte();
        let to = if long >= 0xc0 { outer } else { at.saturating_add(u32::from(long & 0x3f)).min(outer) };
        let what = b.byte();
        let length = if what & 0x20 != 0 { b.number() } else { 0.0 };
        let fit = if what & 0x40 != 0 { LengthFit::SpacingAndGlyphs } else { LengthFit::Spacing };
        if length > 0.0 {
            fitted = fitted.saturating_add(1);
            stretched = stretched.saturating_add(u64::from(what & 0x40 != 0));
        }
        spans.push(PlaceSpan {
            chars: TextRange { from: at, to },
            x: b.list(what & 1 != 0, &mut numbers)?,
            y: b.list(what & 2 != 0, &mut numbers)?,
            dx: b.list(what & 4 != 0, &mut numbers)?,
            dy: b.list(what & 8 != 0, &mut numbers)?,
            rotate: b.list(what & 16 != 0, &mut numbers)?,
            length,
            fit,
            anchor: match shape >> 5 & 3 {
                0 | 1 => ChunkAnchor::Start,
                2 => ChunkAnchor::Middle,
                _ => ChunkAnchor::End,
            },
            keeps: match shape >> 5 {
                0..4 => KeptSpaces::None,
                4 => KeptSpaces::Pre,
                _ => KeptSpaces::Wrap,
            },
            rtl: directed && what & 0x80 != 0,
            pad: [0; 4],
        })?;
        open.push(to)?;
        nodes.push(at)?;
    }
    let mut kinds: MVec<'_, u8> = MVec::new(budget);
    let tail = b.data.as_slice();
    // 値の組は、区切りの境を書いた字で替わる
    let mut style = 0;
    for i in 0..count {
        // 足りなければ、残りの頭へ戻る
        let k = i.checked_rem(tail.len()).and_then(|i| tail.get(i)).copied().unwrap_or(0);
        kinds.push(k)?;
        let c = PLACE_CHARS.get(usize::from(k & 0xf)).copied().unwrap_or('a');
        let c = if i < usize::from(indent & 3) { ' ' } else { c };
        style = if i == 0 || k >> 4 == 15 { u32::from(k & 3) } else { style };
        chars.push(TextChar::new(c, style))?;
    }
    if indent & 3 != 0 {
        for s in spans.as_mut_slice().iter_mut().filter(|s| s.chars.from <= u32::from(indent & 3)) {
            s.keeps = if indent & 4 == 0 { KeptSpaces::Wrap } else { KeptSpaces::Pre };
        }
    }
    if broken {
        for (s, &k) in spans.as_mut_slice().iter_mut().zip(tail.iter().rev().cycle()) {
            stray(&mut s.chars, k >> 4);
            stray(if k & 1 == 0 { &mut s.x } else { &mut s.rotate }, k);
        }
        for (n, &k) in nodes.as_mut_slice().iter_mut().zip(tail.iter().cycle()) {
            *n = if k & 7 == 0 { u32::from(k) } else { *n };
        }
    }

    let (starts, mode) = (nodes.as_slice(), WritingMode::Horizontal);
    let place = PlaceInput { spans: spans.as_slice(), numbers: numbers.as_slice(), nodes: starts, scale, mode };
    let before = Before::of(budget);
    let places = assign_places(budget, &place, styles.as_slice(), chars.as_mut_slice())?;
    // 破った範囲は、並びの外も、ほかと重なる所も指せる
    let listed = spans.as_slice().iter().flat_map(|s| [s.x, s.y, s.dx, s.dy]);
    let listed = listed.fold(0u64, |n, l| n.saturating_add(l.of(numbers.as_slice()).len() as u64));
    let est = places_bound(count as u64, spans.len() as u64, listed, nodes.len() as u64);
    if !before.within(budget, est) {
        return Ok(Check::Violation("割り当ての手間か確保が見積もりを超えた"));
    }

    let isolates =
        if directed { put_levels(budget, chars.as_mut_slice(), indent & 16 != 0, tail)? } else { MVec::new(budget) };

    // 組み結果：区切りの境・合字（前の字に入る）・2 つと 5 つの字形・字形のない字（区切りの頭も）を混ぜる。`placed`・`apart` の字と、段の偶奇の
    // 変わり目は、必ず区切りの頭
    let mut shaped = ShapedText { runs: MVec::new(budget), glyphs: MVec::new(budget) };
    // 区切りの頭から、`trak` を足した字形の数
    let mut tracks = 0u32;
    let mut backward = false;
    for (i, (c, &k)) in chars.as_slice().iter().zip(kinds.as_slice()).enumerate() {
        let i = no(i);
        let turns = c.backward() != backward;
        backward = c.backward();
        let glyphs = no(shaped.glyphs.len());
        let kind = k >> 4;
        if i == 0 || kind == 15 || c.placed || c.apart || turns {
            shaped.runs.push(ShapedRun {
                chars: TextRange { from: i, to: i },
                glyphs: TextRange { from: glyphs, to: glyphs },
                face: FaceNo(0),
                coords: CoordsNo(0),
                style: c.style,
                marks: match k >> 2 & 3 {
                    0 => 0,
                    1 => marks::EMBOLDEN | marks::SLANT,
                    2 => marks::SMALL,
                    _ => marks::CURSIVE,
                },
                em: if wild && k & 3 == 3 { 0 } else { 1000 },
                stance: RunStance::Flat,
                pad: [0; 3],
                // 縮めた大文字か、書体の大きさの調整
                scale: match k & 0x3c {
                    0x8 | 0x18 | 0x28 | 0x38 => 0.7,
                    0x30 | 0x34 => 1.37,
                    _ => 1.0,
                },
                track: if k & 1 == 0 { 0.0 } else { -12.25 },
            })?;
            tracks = 0;
        }
        let Some(run) = shaped.runs.last_mut() else { continue };
        let joined = matches!(kind, 10 | 11) || (matches!(c.c, '\u{301}' | '\u{ff9e}') && kind < 8);
        let wide = usize::from(kind & 7) | usize::from(wild && k & 1 == 1) << 3;
        let wide = PLACE_ADVANCES.get(wide).copied().unwrap_or(0);
        let shifts: &[(i32, i32)] = match (kind, wild) {
            (12, _) => &[(0, 0), (30, -20)],
            (13, false) => &[(0, 0), (-700, 0), (0, 900), (1, 1), (0, 0)],
            (13, true) => &[(i32::MAX, i32::MIN), (i32::MIN, i32::MAX), (0, 0)],
            _ => &[(0, 0)],
        };
        // でたらめな書体だけ：区切りの外や、前の字に戻るまとまりの番号
        let cluster = match k & 3 {
            1 if wild && kind == 14 => i.saturating_add(7),
            2 if wild && kind == 14 => 0,
            _ => i,
        };
        // 前の字のまとまりに入る記号の字形（ほかは、字形のない字）
        let before = shaped.glyphs.as_slice().get(run.glyphs.from as usize..).and_then(|g| g.last());
        let mark = before.filter(|_| kind == 10 && run.chars.from != i).map(|g| g.cluster);
        for &(x_offset, y_offset) in shifts {
            if joined && mark.is_none() && (kind == 11 || run.chars.from != i) {
                break;
            }
            // 見えない字には足さない。前のまとまりに入っても、足す字がある（子音のつながりの 2 つ目など）。付いた記号は、相手が前の字ならその分だけ
            // 戻り、先の字なら進む
            let own = u32::from((mark.is_none() || k & 2 != 0) && !crate::text::buffer::invisible(c.c));
            let count = match (mark, k & 0xd) {
                (Some(_), 0xd) => tracks.saturating_add(1),
                (Some(_), 1 | 5 | 9) => tracks.saturating_sub(1),
                _ => tracks,
            };
            tracks = tracks.saturating_add(own);
            let cluster = mark.unwrap_or(cluster);
            shaped.glyphs.push(RunGlyph {
                id: GlyphId(1),
                flags: if own == 0 { 0 } else { glyph_flags::TRACKED },
                cluster,
                source: i,
                pos: GlyphPos { x_advance: wide, y_advance: 7, x_offset, y_offset },
                tracks: if wild && kind == 9 { u32::MAX.wrapping_mul(k.into()) } else { count },
            })?;
        }
        run.chars.to = i.saturating_add(1);
        run.glyphs.to = no(shaped.glyphs.len());
    }

    for run in shaped.runs.as_slice() {
        if chars.get(run.chars.from as usize).is_some_and(|c| c.backward()) {
            turn_run(run, shaped.glyphs.as_mut_slice());
        }
    }

    let mut places = places.as_slice();
    if broken {
        for (r, &k) in shaped.runs.as_mut_slice().iter_mut().zip(tail.iter().skip(1).cycle()) {
            stray(&mut r.chars, k >> 4);
            stray(&mut r.glyphs, k);
            r.style = r.style.saturating_add(u32::from(k & 1));
        }
        let missing = usize::from(kinds.last().copied().unwrap_or(0) & 7);
        places = places.get(..places.len().saturating_sub(missing)).unwrap_or(&[]);
    }
    let input = TextInput {
        chars: chars.as_slice(),
        styles: styles.as_slice(),
        names: &[],
        name_ends: &[],
        langs: &[],
        axes: &[],
        features: &[],
        directed: false,
    };
    let before = Before::of(budget);
    let laid = arrange_text(budget, &input, &shaped, &place, places, isolates.as_slice())?;
    out.digest = layout_digest(chars.as_slice(), places, &laid);
    if broken {
        // 前提を破った入力では、覆い方は約束しない
        out.pieces = laid.pieces.len();
        return Ok(check_numbers(&laid).map_or(Check::Ok, Check::Violation));
    }
    let size = cost::ArrangeSize {
        chars: count as u64,
        glyphs: shaped.glyphs.len() as u64,
        runs: shaped.runs.len() as u64,
        spans: spans.len() as u64,
        fitted,
        levels: stretched,
        depth: chars.as_slice().iter().map(|c| u64::from(c.level)).max().unwrap_or(0),
        isolates: isolates.len() as u64,
    };
    if !before.within(budget, arrange_bound(size)) {
        return Ok(Check::Violation("並べる手間か確保が見積もりを超えた"));
    }
    let asked = Asked { input: &input, shaped: &shaped, place: &place, isolates: isolates.as_slice() };
    verify_layout(budget, &asked, &laid, (!wild, fitted > 0, stretched), out)
}

/// 並べ方に渡したもの。
struct Asked<'a, 'b> {
    input: &'a crate::text::input::TextInput<'a>,
    shaped: &'a crate::text::shaped::ShapedText<'b>,
    place: &'a crate::text::layout::PlaceInput<'a>,
    isolates: &'a [crate::text::bidi::BidiMark],
}

/// 並べた結果の、いつでも成り立つことと、段 × 字の素朴な求め方（`few` で、小さい入力のときだけ）との比べ。`few`・解いた `textLength` があるか・伸ばす
/// 要素の数。
fn verify_layout<'b>(
    budget: &'b Budget<'b>,
    asked: &Asked<'_, '_>,
    laid: &crate::text::layout::TextLayout<'_>,
    (few, fitted, stretched): (bool, bool, u64),
    out: &mut TextLayoutOutcome,
) -> Result<Check, Error> {
    use crate::text::input::TextRendering;
    let (input, place) = (asked.input, asked.place);
    let (chars, scale) = (input.chars, place.scale);
    (out.chars, out.spans, out.pieces) = (chars.len(), place.spans.len(), laid.pieces.len());
    if let Some(v) = check_layout(budget, laid, chars, asked.shaped)? {
        return Ok(Check::Violation(v));
    }
    let deep = place.spans.len() > 96 || stretched > u64::from(crate::text::layout::STRETCH_LEVELS);
    if !few || chars.len() > 512 || deep {
        return Ok(Check::Ok);
    }
    // 組みを切る印：直の親（字を含む終わりの要素）が替わる、文字の節の頭と、U+200C
    let owner = |i: u32| place.spans.iter().rposition(|s| s.chars.from <= i && i < s.chars.to);
    for (i, c) in (0u32..).zip(chars) {
        let inner = i > 0 && place.nodes.contains(&i) && owner(i) != owner(i.saturating_sub(1));
        let auto =
            input.style(c.style).is_some_and(|s| s.rendering != TextRendering::GeometricPrecision && s.size != 0.0);
        let split = splits_at_joiner(input, place, i);
        if c.apart != (inner && auto && scale != 1.0 || split) {
            return Ok(Check::Violation("組みを切る印が、素朴な求め方と違う"));
        }
    }
    let Some(naive) = naive_layout(budget, asked)? else { return Ok(Check::Ok) };
    (out.compared, out.fitted, out.turned) = (true, fitted, !laid.order.as_slice().is_sorted());
    out.indented = (0u32..).zip(chars).take(4).any(|(i, _)| splits_after_indent(input, place, i));
    // 素朴な側が NaN を返しても、合ったことにしない
    let apart = |a: f64, b: f64, most: f64| (a - b).is_nan() || math::max(a - b, b - a) > most;
    let mut sizes = laid.runs.as_slice().iter().zip(naive.sizes.as_slice());
    if naive.sizes.len() != laid.runs.len() || sizes.any(|(r, &n)| apart(r.size, n, 1e-9)) {
        return Ok(Check::Violation("区切りの大きさが、素朴な求め方と違う"));
    }
    if naive.points.len() != laid.glyphs.len() {
        return Ok(Check::Violation("字形の数が、素朴な求め方と違う"));
    }
    if naive.pieces.len() != laid.pieces.len() || naive.cells.len() != laid.cells.len() {
        return Ok(Check::Violation("かけらかまとまりの数が、素朴な求め方と違う"));
    }
    let far = |a: f64, b: f64| naive.reach.is_nan() || apart(a, b, 1e-5 + naive.reach * 2e-13);
    // かけらの中の長さは、寄せにも `textLength` にも動かされない：送りの丸め方（1/65,536 px）が違えば分かるように、細かく見る
    let off = |a: f64, b: f64| apart(a, b, 1e-9 * (1.0 + math::max(b, -b)));
    for (p, n) in laid.pieces.as_slice().iter().zip(naive.pieces.as_slice()) {
        if (p.chars.from, p.chars.to) != (n.from, n.to) {
            return Ok(Check::Violation("かけらの字が、素朴な求め方と違う"));
        }
        if p.rotate != n.rotate {
            return Ok(Check::Violation("回転が、素朴な求め方と違う"));
        }
        if far(p.x, n.x) || far(p.y, n.y) || far(p.stretch, n.stretch) {
            return Ok(Check::Violation("かけらの位置か伸びが、素朴な求め方と違う"));
        }
        if far(p.width * p.stretch, n.width) {
            return Ok(Check::Violation("かけらの幅が、素朴な求め方と違う"));
        }
        let cells = laid.cells.as_slice().get(p.cells.from as usize..p.cells.to as usize).unwrap_or(&[]);
        // 終わりのまとまりは、右から左では左の端
        let end = |c: &crate::text::layout::PlacedCell| if n.level & 1 == 0 { c.to } else { n.length - c.from };
        if cells.last().is_none_or(|c| far(end(c), n.length)) {
            return Ok(Check::Violation("かけらの長さが、素朴な求め方と違う"));
        }
        let turn = n.rotate * math::DEG_TO_RAD;
        let (cos, sin) = (math::cos(turn), math::sin(turn));
        for g in p.glyphs.of(laid.glyphs.as_slice()) {
            let Some(q) = naive.points.get(g.glyph as usize).filter(|q| q.piece == g.piece) else {
                return Ok(Check::Violation("字形のかけらが、素朴な求め方と違う"));
            };
            let x = n.x + n.stretch * (q.u * cos - q.v * sin);
            if far(g.x, x) || far(g.y, n.y + q.u * sin + q.v * cos) {
                return Ok(Check::Violation("字形の位置が、素朴な求め方と違う"));
            }
        }
    }
    for (c, n) in laid.cells.as_slice().iter().zip(naive.cells.as_slice()) {
        if (c.chars.from, c.chars.to) != (n.from, n.to) || off(c.from, n.start) || off(c.to, n.end) {
            return Ok(Check::Violation("まとまりの字か送りが、素朴な求め方と違う"));
        }
    }
    let order = laid.order.as_slice();
    let same = if order.is_empty() { naive.order.as_slice().is_sorted() } else { order == naive.order.as_slice() };
    Ok(if same { Check::Ok } else { Check::Violation("見た目の順が、素朴な求め方と違う") })
}

/// 並べた結果の数が、どんな入力でも有限で、±2⁹⁶ の内にある。
fn check_numbers(laid: &crate::text::layout::TextLayout<'_>) -> Option<&'static str> {
    let near = |v: &f64| math::max(*v, -*v) <= (1u128 << 96) as f64;
    let sizes = |r: &crate::text::layout::RunLook| near(&r.size) && r.size >= 0.0 && near(&r.px) && r.px >= 0.0;
    if !laid.runs.as_slice().iter().all(|r| sizes(r) && r.scale.is_finite() && r.scale > 0.0) {
        return Some("大きさか倍率が、有限でないか、大きすぎるか、負");
    }
    let mut pieces = laid.pieces.as_slice().iter();
    if !pieces.all(|p| [p.x, p.y, p.rotate, p.stretch, p.width].iter().chain(&p.linear(1.0)).all(near)) {
        return Some("かけらの数が、有限でないか、大きすぎる");
    }
    if !laid.cells.as_slice().iter().all(|c| near(&c.from) && near(&c.to)) {
        return Some("まとまりの数が、有限でないか、大きすぎる");
    }
    if !laid.glyphs.as_slice().iter().all(|g| near(&g.x) && near(&g.y)) {
        return Some("字形の位置が、有限でないか、大きすぎる");
    }
    None
}

/// 並べた結果の、いつでも成り立つこと。
fn check_layout<'b>(
    budget: &'b Budget<'b>,
    laid: &crate::text::layout::TextLayout<'_>,
    chars: &[crate::text::input::TextChar],
    shaped: &crate::text::shaped::ShapedText<'_>,
) -> Result<Option<&'static str>, Error> {
    if laid.runs.len() != shaped.runs.len() || laid.glyphs.len() != shaped.glyphs.len() {
        return Ok(Some("区切りか字形の数が、組み結果と違う"));
    }
    if let Some(v) = check_numbers(laid) {
        return Ok(Some(v));
    }
    let (mut at, mut glyph, mut cell) = (0u32, 0u32, 0u32);
    for p in laid.pieces.as_slice() {
        if p.chars.from != at
            || p.chars.to <= at
            || p.glyphs.from != glyph
            || p.cells.from != cell
            || p.cells.to <= cell
        {
            return Ok(Some("かけらにすき間か重なりがある"));
        }
        if p.chars.of(chars).iter().any(|c| Some(c.level) != chars.get(p.chars.from as usize).map(|c| c.level)) {
            return Ok(Some("かけらの途中で段が替わる"));
        }
        (at, glyph, cell) = (p.chars.to, p.glyphs.to, p.cells.to);
    }
    if at as usize != chars.len() || glyph as usize != laid.glyphs.len() || cell as usize != laid.cells.len() {
        return Ok(Some("かけらが終わりまで届かない"));
    }
    let mut at = 0u32;
    for c in laid.cells.as_slice() {
        if c.chars.from != at || c.chars.to <= at {
            return Ok(Some("まとまりにすき間か重なりがある"));
        }
        at = c.chars.to;
        let inside =
            laid.pieces.get(c.piece as usize).is_some_and(|p| p.chars.from <= c.chars.from && at <= p.chars.to);
        let run = shaped.runs.get(c.run as usize).map(|r| r.chars);
        if !inside || run.is_none_or(|r| c.chars.from < r.from || r.to < at) {
            return Ok(Some("まとまりが、かけらか区切りの外"));
        }
    }
    // 字形はどれも 1 度ずつ。かけらの中では、区切りごとに続いて並び、区切りは段の向きの順
    let mut seen: MVec<'b, bool> = MVec::new(budget);
    seen.resize_to(laid.glyphs.len(), false)?;
    let mut before: Option<&crate::text::layout::PlacedGlyph> = None;
    for g in laid.glyphs.as_slice() {
        let owned = shaped.runs.get(g.run as usize).is_some_and(|r| (r.glyphs.from..r.glyphs.to).contains(&g.glyph));
        let backward = laid.pieces.get(g.piece as usize).and_then(|p| chars.get(p.chars.from as usize));
        let backward = backward.is_some_and(|c| c.backward());
        let follows = before.filter(|b| b.piece == g.piece).is_none_or(|b| {
            let next = b.glyph.checked_add(1) == Some(g.glyph);
            if b.run == g.run { next } else { (b.run < g.run) != backward }
        });
        before = Some(g);
        match seen.get_mut(g.glyph as usize) {
            Some(seen) if owned && follows && !*seen => *seen = true,
            _ => return Ok(Some("字形の順か、区切りの番号が違う")),
        }
    }
    let strayed = laid.pieces.as_slice().iter().zip(0u32..).any(|(p, no)| {
        let glyphs = p.glyphs.of(laid.glyphs.as_slice()).iter().any(|g| g.piece != no);
        let cells = p.cells.of(laid.cells.as_slice()).iter().any(|c| c.piece != no);
        glyphs || cells
    });
    if strayed {
        return Ok(Some("字形かまとまりの、かけらの番号が違う"));
    }
    let order = laid.order.as_slice();
    let turned = chars.iter().any(|c| c.level != 0);
    if order.len() != if turned { laid.pieces.len() } else { 0 } {
        return Ok(Some("見た目の順の数が、かけらの数と違う"));
    }
    Ok(None)
}

/// 素朴な求め方のかけら。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NaivePiece {
    from: u32,
    to: u32,
    x: f64,
    /// 2 字目より後ろの字の、幅のない点の端から端（2 字以上のとき）
    rest: f64,
    rest_end: f64,
    y: f64,
    /// 長さ（画面の px と、ユーザー単位）
    on_screen: f64,
    length: f64,
    width: f64,
    stretch: f64,
    rotate: f64,
    dx: f64,
    dy: f64,
    own_x: f64,
    own_y: f64,
    has_x: bool,
    has_y: bool,
    many: bool,
    anchor: ChunkAnchor,
    /// 頭の字の要素が右から左か・段
    rtl: bool,
    level: u8,
    pad: [u8; 2],
    /// 字の順に積んだ長さ
    pen: f64,
}

impl Plain for NaivePiece {}

impl NaivePiece {
    fn slide(&mut self, by: f64) {
        self.x += by;
        self.rest += by;
        self.rest_end += by;
    }
}

/// 素朴な求め方のまとまり：字の範囲と、かけらの中の送りの始めと終わり。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NaiveCell {
    from: u32,
    to: u32,
    start: f64,
    end: f64,
    /// 送りの長さと、かけらと区切りの番号・字形のまとまりの番号の範囲（終わりは含まない。残りなら空）
    wide: f64,
    piece: u32,
    run: u32,
    keys: [u32; 2],
}

impl Plain for NaiveCell {}

/// 素朴な求め方の字形の原点（かけらの中。回す前・伸ばす前）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NaivePoint {
    u: f64,
    v: f64,
    piece: u32,
    pad: u32,
}

impl Plain for NaivePoint {}

/// 素朴な求め方の答え。
struct NaiveLayout<'b> {
    /// 区切りごとの大きさ
    sizes: MVec<'b, f64>,
    pieces: MVec<'b, NaivePiece>,
    cells: MVec<'b, NaiveCell>,
    /// 組んだ字形の順
    points: MVec<'b, NaivePoint>,
    /// 見た目の順のかけら
    order: MVec<'b, u32>,
    /// 途中の位置の、いちばん遠いもの（丸めの誤差はこれに比例する）
    reach: f64,
}

/// 解いた `textLength` の要素（要素の番号と字の範囲）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NaiveSolved {
    no: u32,
    from: u32,
    to: u32,
}

impl Plain for NaiveSolved {}

/// 端から端（空なら (0, 0)）：左は始めの最小、右は終わりの最大。
fn naive_ends<'p>(pieces: impl Iterator<Item = &'p NaivePiece>) -> (f64, f64) {
    let mut ends: Option<(f64, f64)> = None;
    for p in pieces {
        let rest = p.many.then_some((p.rest, p.rest_end));
        for (from, to) in [Some((p.x, p.x + p.width)), rest].into_iter().flatten() {
            ends = Some(ends.map_or((from, to), |(a, b)| (math::min(a, from), math::max(b, to))));
        }
    }
    ends.unwrap_or((0.0, 0.0))
}

/// 割り当てと並べた結果の、すべての数のビットの FNV-1a。
fn layout_digest(
    chars: &[crate::text::input::TextChar],
    places: &[crate::text::layout::CharPlace],
    laid: &crate::text::layout::TextLayout<'_>,
) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |words: &[u64]| {
        for b in words.iter().flat_map(|w| w.to_le_bytes()) {
            h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
    };
    let pair = |a: u32, b: u32| u64::from(a) << 32 | u64::from(b);
    for c in chars {
        eat(&[pair(u32::from(c.placed), u32::from(c.apart))]);
    }
    for p in places {
        eat(&[p.x, p.y, p.dx, p.dy, p.rotate].map(f64::to_bits));
        eat(&[pair(p.set, p.anchor as u32)]);
    }
    for r in laid.runs.as_slice() {
        eat(&[r.size, r.scale, r.px].map(f64::to_bits));
        eat(&[pair(r.synth.slant as u32, r.synth.bold as u32)]);
    }
    for p in laid.pieces.as_slice() {
        eat(&[pair(p.chars.from, p.chars.to), pair(p.glyphs.from, p.glyphs.to), pair(p.cells.from, p.cells.to)]);
        eat(&[p.x, p.y, p.rotate, p.stretch, p.width].map(f64::to_bits));
    }
    for &no in laid.order.as_slice() {
        eat(&[no.into()]);
    }
    for g in laid.glyphs.as_slice() {
        eat(&[g.x.to_bits(), g.y.to_bits(), pair(g.glyph, g.run), u64::from(g.piece)]);
    }
    for c in laid.cells.as_slice() {
        eat(&[pair(c.chars.from, c.chars.to), pair(c.run, c.piece), c.from.to_bits(), c.to.to_bits()]);
    }
    h
}

/// かけらの幅（画面の px）：単精度に丸めて、1/64 px の上へ。2²⁵ px から上は、そのまま。
fn rounded_up(px: f64) -> f64 {
    let single = f64::from(px as f32);
    let small = single > -33_554_432.0 && single < 33_554_432.0;
    if small { (single * 64.0).ceil() / 64.0 } else { px }
}

/// 字の間を足さない字：U+FFFC と、BMP の見えない字（Default_Ignorable）。
fn unspaced(c: char) -> bool {
    c == '\u{fffc}' || (u32::from(c) <= 0xffff && crate::unicode::props(c).ignorable())
}

/// 前の字に付く字か（Grapheme_Extend。書記素の区切りの Extend から、肌の色を除いたもの）。
fn extends(c: char) -> bool {
    let props = crate::unicode::props(c);
    props.grapheme_break() == crate::unicode::Break::Extend && props.category() != crate::unicode::Category::Sk
}

/// 組みが切れる U+200C か：文字の節の頭のものと、空白を残す要素に直に入り、同じ節のそれより前に、位置を書いた字（節の頭と、U+200C とその記号の
/// すぐ後ろの字を除く）がないもの。
fn splits_at_joiner(
    input: &crate::text::input::TextInput<'_>,
    place: &crate::text::layout::PlaceInput<'_>,
    i: u32,
) -> bool {
    let at = |i: u32| input.chars.get(i as usize).map_or('a', |c| c.c);
    let joiner = |i: u32| at(i) == '\u{200c}';
    if i == 0 || !joiner(i) {
        return false;
    }
    let start = place.nodes.iter().rfind(|&&n| n <= i).copied().unwrap_or(0);
    let held = (start.saturating_add(1)..i).any(|j| {
        let before = (start..j).rev().find(|&k| joiner(k) || k == 0 || !extends(at(k)));
        place_written(input, place, j) && !before.is_some_and(joiner)
    });
    let owner = place.spans.iter().rfind(|s| s.chars.from <= i && i < s.chars.to);
    start == i || (!held && owner.is_some_and(|s| s.keeps != KeptSpaces::None))
}

/// 文の頭の空白のすぐ後ろで、文字の節の頭と同じに、かけらが切れる字か：始めの節で、それより前が空白だけのもの。頭のほかに位置を書いた字が
/// あれば、切れない。
fn splits_after_indent(
    input: &crate::text::input::TextInput<'_>,
    place: &crate::text::layout::PlaceInput<'_>,
    i: u32,
) -> bool {
    let space = |i: u32| input.chars.get(i as usize).is_some_and(|c| c.c == ' ');
    let count = u32::try_from(input.chars.len()).unwrap_or(u32::MAX);
    let first = !place.nodes.iter().any(|&n| 0 < n && n <= i);
    let owner = place.spans.iter().rfind(|s| s.chars.from <= i && i < s.chars.to);
    i > 0
        && first
        && !space(i)
        && (0..i).all(space)
        && owner.is_some_and(|s| s.keeps == KeptSpaces::Wrap)
        && !(1..count).any(|j| place_written(input, place, j))
}

/// 字 `i` が、`x` か `y` を受けるか（前の字に付く字は受けない）。
fn place_written(
    input: &crate::text::input::TextInput<'_>,
    place: &crate::text::layout::PlaceInput<'_>,
    i: u32,
) -> bool {
    let mut around = place.spans.iter().filter(|s| s.chars.from <= i && i < s.chars.to);
    let long = |l: crate::text::input::TextRange| l.to.saturating_sub(l.from);
    let own = input.chars.get(i as usize).is_some_and(|c| !extends(c.c));
    own && around.any(|s| i.saturating_sub(s.chars.from) < long(s.x).max(long(s.y)))
}

/// 文字の位置の、段 × 字の素朴な求め方（字ごとに要素を全部見て、`textLength` は要素ごとに字を全部動かす）。桁が落ちて比べられない
/// （`textLength` が 1 万倍を超えて伸ばすか、とても短い長さを伸ばす）ときは `None`。字形の前の `trak` の回数（`RunGlyph::tracks`）と倍率は本体と同じ値を
/// 読むので、その間違いはここでは分からない（組版の側のゴールデンと試験、`limits_are_fixed` が見る）。
fn naive_layout<'b>(budget: &'b Budget<'b>, asked: &Asked<'_, '_>) -> Result<Option<NaiveLayout<'b>>, Error> {
    let Asked { input, shaped, place, isolates } = *asked;
    use crate::text::input::{TextRange, TextRendering};
    use crate::text::layout::{LengthFit, PlaceSpan};
    use crate::text::shaped::{glyph_flags, marks};
    let count = u32::try_from(input.chars.len()).unwrap_or(u32::MAX);
    let around = |i: u32| place.spans.iter().rev().filter(move |s| s.chars.from <= i && i < s.chars.to);
    let written = |i: u32, list: fn(&PlaceSpan) -> TextRange| {
        around(i).find_map(|s| list(s).of(place.numbers).get(i.saturating_sub(s.chars.from) as usize).copied())
    };
    let turned = |i: u32| {
        let s = around(i).find(|s| s.rotate.from < s.rotate.to)?;
        let v = s.rotate.of(place.numbers);
        v.get(i.saturating_sub(s.chars.from) as usize).or(v.last()).copied()
    };
    let spaced = |i: u32| around(i).any(|s| s.length > 0.0 && s.fit == LengthFit::Spacing);
    // 文字の節の頭と、同じに扱う所
    let node =
        |i: u32| place.nodes.contains(&i) || splits_at_joiner(input, place, i) || splits_after_indent(input, place, i);
    let mark = |i: u32| {
        let c = input.chars.get(i as usize).map_or('a', |c| c.c);
        // Grapheme_Extend（肌の色の 5 字を除いた Extend）
        i > 0
            && crate::unicode::props(c).grapheme_break() == crate::unicode::Break::Extend
            && !('\u{1f3fb}'..='\u{1f3ff}').contains(&c)
    };
    let placed = |i: u32| !mark(i) && (written(i, |s| s.x).is_some() || written(i, |s| s.y).is_some());
    // 字に書いたずれと、すぐ前の記号に書いたずれ（記号は受けない）
    let shift = |i: u32, list: fn(&PlaceSpan) -> TextRange| {
        let own = if mark(i) { None } else { written(i, list) };
        let before = (0..i).rev().take_while(|&j| !mark(i) && mark(j)).filter_map(|j| written(j, list));
        before.chain(own).fold(None, |sum: Option<f64>, v| Some(sum.unwrap_or(0.0) + v))
    };
    let moved = |i: u32| shift(i, |s| s.dx).is_some() || shift(i, |s| s.dy).is_some();
    let level = |i: u32| input.chars.get(i as usize).map_or(0, |c| c.level);
    let turns = |i: u32| i > 0 && level(i) != level(i.saturating_sub(1));
    let cut = |i: u32| {
        let own = placed(i) || turned(i).is_some() || moved(i);
        i == 0 || turns(i) || node(i) || spaced(i) || spaced(i.saturating_sub(1)) || (own && !mark(i))
    };

    // 画面の px の単精度から、16.16 の 0 の側へ
    let fixed = |v: f64| (f64::from(v as f32) * 65536.0).trunc() / 65536.0;

    let mut sizes = MVec::new(budget);
    let mut pieces: MVec<'b, NaivePiece> = MVec::new(budget);
    let mut cells: MVec<'b, NaiveCell> = MVec::new(budget);
    let mut points: MVec<'b, NaivePoint> = MVec::new(budget);
    let glyphs = shaped.glyphs.as_slice();
    points.resize_to(glyphs.len(), NaivePoint { u: 0.0, v: 0.0, piece: u32::MAX, pad: 0 })?;
    // まとまりごとに
    let (mut pen, mut piece_scale) = (0.0, 1.0);
    // 前のまとまりの途中の字から来るずれ
    let (mut late_x, mut late_y, mut late) = (0.0, 0.0, false);
    let (mut sunk_x, mut sunk_y) = (0.0, 0.0);
    // 前のまとまりが、節の頭から始まる残り（字形は前の部分にある）
    let mut after_tail = false;
    for (run_no, run) in (0u32..).zip(shaped.runs.as_slice()) {
        let Some(style) = input.style(run.style) else { continue };
        let s = if style.rendering == TextRendering::GeometricPrecision { 1.0 } else { place.scale };
        let size = math::max(style.size, 0.0);
        let px = if run.marks & marks::SMALL != 0 {
            (f64::from(size as f32 * s as f32 * run.scale as f32) + 0.5).floor()
        } else {
            f64::from(size as f32 * s as f32 * run.scale as f32 * 100.0_f32).floor() / 100.0
        };
        sizes.push(px / s)?;
        let mine = || run.glyphs.of(glyphs).iter();
        let mut from = run.chars.from;
        // いまのまとまりの終わり（節の頭で切る前）
        let mut whole = from;
        while from < run.chars.to {
            let tail = from < whole;
            let to = mine().map(|g| g.cluster).filter(|&c| c > from).min().unwrap_or(run.chars.to);
            // 区切りの頭の、字形のない字は、次のまとまりに入る
            let to = if from == run.chars.from && !mine().any(|g| g.cluster == from) {
                mine().map(|g| g.cluster).filter(|&c| c > to).min().unwrap_or(run.chars.to)
            } else {
                to
            };
            // 節の頭からは、字形のない残り（字形は、切る前のまとまりの頭に置く）
            whole = if tail { whole } else { to };
            let to = (from.saturating_add(1)..whole).find(|&i| node(i) || turns(i)).unwrap_or(whole);
            budget.spend(cost::OP_STEP)?;
            if after_tail && !node(from) && !placed(from) && !turns(from) {
                // 吸い込まれた字のずれは、後ろの字だけを動かす（`x`・`y` を書いた字で消える）
                sunk_x += shift(from, |s| s.dx).unwrap_or(0.0) + late_x;
                sunk_y += shift(from, |s| s.dy).unwrap_or(0.0) + late_y;
                late |= moved(from);
                (late_x, late_y) = (0.0, 0.0);
            } else if pieces.is_empty() || cut(from) || late {
                if let Some(p) = pieces.last_mut() {
                    p.width = rounded_up(p.on_screen) / piece_scale;
                    pen += p.width;
                }
                piece_scale = s;
                let head = |v: Option<f64>| if mark(from) { None } else { v };
                let x = head(written(from, |s| s.x));
                let y = head(written(from, |s| s.y));
                pieces.push(NaivePiece {
                    from,
                    to,
                    x: pen,
                    rest: pen,
                    rest_end: pen,
                    y: 0.0,
                    on_screen: 0.0,
                    length: 0.0,
                    width: 0.0,
                    stretch: 1.0,
                    rotate: head(turned(from)).unwrap_or(0.0),
                    dx: shift(from, |s| s.dx).unwrap_or(0.0) + if x.is_some() { 0.0 } else { late_x + sunk_x },
                    dy: shift(from, |s| s.dy).unwrap_or(0.0) + if y.is_some() { 0.0 } else { late_y + sunk_y },
                    own_x: x.unwrap_or(0.0),
                    own_y: y.unwrap_or(0.0),
                    has_x: x.is_some(),
                    has_y: y.is_some(),
                    many: false,
                    anchor: around(from).next().map_or(ChunkAnchor::Start, |s| s.anchor),
                    rtl: around(from).next().is_some_and(|s| s.rtl),
                    level: level(from),
                    pad: [0; 2],
                    pen,
                })?;
                (late_x, late_y, late) = (0.0, 0.0, false);
                (sunk_x, sunk_y) = (0.0, 0.0);
            }
            for i in from..to {
                let Some(p) = pieces.last_mut() else { break };
                if i > from {
                    late_x += shift(i, |s| s.dx).unwrap_or(0.0);
                }
                // かけらの 2 字目より後ろの点
                let at = pen + sunk_x + late_x;
                if i > p.from {
                    (p.rest, p.rest_end) =
                        if p.many { (math::min(p.rest, at), math::max(p.rest_end, at)) } else { (at, at) };
                    p.many = true;
                }
                if i == from {
                    continue;
                }
                late_y += shift(i, |s| s.dy).unwrap_or(0.0);
                late |= moved(i);
            }
            after_tail = tail;
            if let Some(p) = pieces.last_mut() {
                let own = || mine().filter(|g| !tail && from <= g.cluster && g.cluster < whole);
                let unit = px / s / f64::from(run.em);
                let mut gone = 0.0;
                for g in own() {
                    // 1 em が 256 px を超えると、1 em に対する比を先に f32 に丸める
                    let (units, em) = (f64::from(g.pos.x_advance), f64::from(run.em));
                    let of_px = f64::from(px as f32);
                    gone += fixed(if px > 256.0 { f64::from((units / em) as f32) * of_px } else { of_px / em * units });
                }
                // 足した字形の数だけ
                let added = own().filter(|g| g.flags & glyph_flags::TRACKED != 0).count() as u32;
                gone += f64::from(added) * run.track * unit * s;
                let c = input.chars.get(from as usize).map_or('a', |c| c.c);
                // 大きさ 0 の字の間は、倍率を掛けない
                let grow = if style.size == 0.0 { 1.0 } else { f64::from(s as f32) };
                let space = |v: f64| fixed(f64::from(v as f32) * grow);
                if tail {
                    // 字の間は、まとまりに 1 度だけ（前の部分で足した）
                } else if matches!(c, ' ' | '\u{a0}') {
                    gone += space(style.letter_spacing) + space(style.word_spacing);
                } else if run.marks & marks::CURSIVE == 0 && !unspaced(c) {
                    gone += space(style.letter_spacing);
                }
                p.length += gone / s;
                // 倍率のまざるかけらは、かけらの頭の倍率の px で足す
                p.on_screen += if s == piece_scale { gone } else { gone / s * piece_scale };
                p.to = to;
                let keys = if tail { [0; 2] } else { [from, whole] };
                let piece = u32::try_from(pieces.len()).unwrap_or(u32::MAX).saturating_sub(1);
                cells.push(NaiveCell { from, to, start: 0.0, end: 0.0, wide: gone / s, piece, run: run_no, keys })?;
            }
            from = to;
        }
    }
    if let Some(p) = pieces.last_mut() {
        p.width = rounded_up(p.on_screen) / piece_scale;
    }
    // かけらの中：左から右に。右から左のかけらでは、字の順の終わりのまとまりから
    for (no, p) in (0u32..).zip(pieces.as_slice()) {
        let mut at = 0.0;
        let count = cells.as_slice().iter().filter(|c| c.piece == no).count();
        for k in 0..count {
            let k = if p.level & 1 == 0 { k } else { count.saturating_sub(k).saturating_sub(1) };
            let Some(c) = cells.as_mut_slice().iter_mut().filter(|c| c.piece == no).nth(k) else { break };
            budget.spend(cost::OP_STEP)?;
            (c.start, c.end) = (at, at + c.wide);
            at = c.end;
            let Some((run, look)) = shaped.runs.get(c.run as usize).zip(sizes.get(c.run as usize)) else { continue };
            let (unit, em) = (*look / f64::from(run.em), f64::from(run.em));
            let own = |g: &crate::text::shaped::RunGlyph| (c.keys[0]..c.keys[1]).contains(&g.cluster);
            let mine = || run.glyphs.of(glyphs).iter().enumerate();
            let (mut gone, mut first) = (0.0, None);
            // 区切りの左の端から、いまの字形の前までに `trak` を足した数
            let mut tracks = 0u32;
            for (i, g) in mine() {
                if own(g) {
                    let before = *first.get_or_insert(tracks);
                    let track = (f64::from(g.tracks) - f64::from(before)) * run.track * unit;
                    let x = c.start + gone + track + f64::from(g.pos.x_offset) * unit;
                    if let Some(q) = points.get_mut((run.glyphs.from as usize).saturating_add(i)) {
                        *q = NaivePoint { u: x, v: -f64::from(g.pos.y_offset) * unit, piece: no, pad: 0 };
                    }
                    let style = input.style(run.style);
                    let whole = style.is_some_and(|s| s.rendering == TextRendering::GeometricPrecision);
                    let s = if whole { 1.0 } else { place.scale };
                    let (units, of_px) = (f64::from(g.pos.x_advance), f64::from((*look * s) as f32));
                    let big = *look * s > 256.0;
                    gone += fixed(if big { f64::from((units / em) as f32) * of_px } else { of_px / em * units }) / s;
                }
                tracks = tracks.saturating_add(u32::from(g.flags & glyph_flags::TRACKED != 0));
            }
        }
    }
    // 見た目の順（UAX #9 の L2 のとおり、深い段から順に裏返す）
    // 上の 32 ビットが段、下がかけらの番号（囲みの字は `u32::MAX`）
    let mut line: MVec<'_, u64> = MVec::new(budget);
    let word = |level: u8, no: u32| u64::from(level) << 32 | u64::from(no);
    let mut marks = isolates.iter().peekable();
    for (no, p) in (0u32..).zip(pieces.as_slice()) {
        while let Some(m) = marks.next_if(|m| m.at <= p.from) {
            line.push(word(m.level, u32::MAX))?;
        }
        line.push(word(p.level, no))?;
    }
    for k in (1..=line.as_slice().iter().map(|l| l >> 32).max().unwrap_or(0)).rev() {
        let odd = line.as_slice().iter().any(|l| l >> 32 <= k && l >> 32 & 1 != 0);
        for deep in line.as_mut_slice().chunk_by_mut(|a, b| (*a >> 32 >= k) == (*b >> 32 >= k)) {
            budget.spend(cost::OP_STEP)?;
            if odd && deep.first().is_some_and(|l| l >> 32 >= k) {
                deep.reverse();
            }
        }
    }
    let mut order: MVec<'b, u32> = MVec::new(budget);
    let mut pen = 0.0;
    for no in line.as_slice().iter().map(|&l| l as u32).filter(|&no| no != u32::MAX) {
        order.push(no)?;
        if let Some(p) = pieces.get_mut(no as usize) {
            p.slide(pen - p.pen);
            pen += p.width;
        }
    }
    let (mut dx, mut dy) = (0.0, 0.0);
    for p in pieces.as_mut_slice() {
        dx = if p.has_x { p.dx } else { dx + p.dx };
        dy += p.dy;
        p.slide(dx);
        p.y = dy;
    }

    // `textLength`：終わりの早い順（同じなら内側から）
    let mut solved: MVec<'_, NaiveSolved> = MVec::new(budget);
    let mut reach = 0.0;
    for end in 0..=count {
        for (no, span) in place.spans.iter().enumerate().rev() {
            budget.spend(cost::OP_STEP)?;
            let (from, to) = (span.chars.from, span.chars.to);
            if to != end || span.length <= 0.0 || !pieces.as_slice().iter().any(|p| from <= p.from && p.from < to) {
                continue;
            }
            let no = u32::try_from(no).unwrap_or(u32::MAX);
            // 直に中にある、解いた要素（行きがけの順で最も前 ＝ いちばん外側）
            let inner = |i: u32| {
                solved.as_slice().iter().filter(|q| q.no > no && q.from <= i && i < q.to).min_by_key(|q| q.no).copied()
            };
            let (a, b) = naive_ends(pieces.as_slice().iter().filter(|p| from <= p.from && p.from < to));
            let after = if span.fit == LengthFit::SpacingAndGlyphs {
                if b - a <= 0.0 {
                    continue;
                }
                let k = span.length / (b - a);
                // 端の位置に比べて小さい長さは、本体が 0 とみなすかもしれない
                let far = math::max(a, -a) + math::max(b, -b);
                if k > 1e4 || b - a < far * 1e-8 {
                    return Ok(None);
                }
                for p in pieces.as_mut_slice().iter_mut().filter(|p| from <= p.from && p.from < to) {
                    (p.x, p.rest, p.rest_end) = (a + (p.x - a) * k, a + (p.rest - a) * k, a + (p.rest_end - a) * k);
                    if inner(p.from).is_none() {
                        (p.stretch, p.width) = (k, p.width * k);
                    }
                }
                span.length - (b - a)
            } else {
                let starts = |p: &NaivePiece| {
                    inner(p.from).is_none_or(|q| {
                        // 内側の要素の 1 つ目のかけら
                        !pieces.as_slice().iter().any(|o| q.from <= o.from && o.from < p.from)
                    })
                };
                let mut heads: MVec<'_, bool> = MVec::new(budget);
                for p in pieces.as_slice() {
                    heads.push(from <= p.from && p.from < to && starts(p))?;
                }
                let items = heads.as_slice().iter().filter(|&&h| h).count() as f64;
                let gap = if items > 1.0 { (span.length - (b - a)) / (items - 1.0) } else { 0.0 };
                let mut before = 0.0;
                for &no in order.as_slice() {
                    let h = heads.get(no as usize).is_some_and(|&h| h);
                    let Some(p) = pieces.get_mut(no as usize) else { continue };
                    if from <= p.from && p.from < to {
                        if h {
                            before += 1.0;
                        }
                        p.x += gap * if h { before - 1.0 } else { before };
                        p.rest += gap * before;
                        p.rest_end += gap * before;
                    }
                }
                gap * items
            };
            solved.push(NaiveSolved { no, from, to })?;
            for p in pieces.as_slice() {
                reach = math::max(reach, math::max(p.x, -p.x));
            }
            for p in pieces.as_mut_slice().iter_mut().filter(|p| p.from >= to).take_while(|p| !p.has_x && !p.has_y) {
                p.slide(after);
            }
        }
    }

    // 書いた x・y
    let (mut by, mut y, mut first) = (0.0, 0.0, true);
    for p in pieces.as_mut_slice() {
        if first || p.has_x {
            by = p.own_x + p.dx - p.x;
        }
        y = if first || p.has_y { p.own_y + p.dy } else { y + p.dy };
        p.slide(by);
        p.y = y;
        first = false;
    }
    // 寄せ
    let mut from = 0usize;
    while let Some(head) = pieces.get(from).copied() {
        let tail = pieces.as_slice().get(from.saturating_add(1)..).unwrap_or(&[]);
        let more = tail.iter().take_while(|p| !p.has_x && !p.has_y).count();
        let to = from.saturating_add(more).saturating_add(1);
        let (a, b) = naive_ends(pieces.as_slice().get(from..to).unwrap_or(&[]).iter());
        let by = head.x
            - match head.anchor {
                ChunkAnchor::Middle => (a + b) / 2.0,
                ChunkAnchor::Start if !head.rtl => a,
                ChunkAnchor::End if head.rtl => a,
                _ => b,
            };
        for p in pieces.as_mut_slice().get_mut(from..to).into_iter().flatten() {
            p.slide(by);
        }
        from = to;
    }
    Ok(Some(NaiveLayout { sizes, pieces, cells, points, order, reach }))
}

// P：字の型

/// [`glyph_shape`] の求め。
#[derive(Debug, Clone, Copy)]
pub struct GlyphShapeInput {
    /// 集まりの中の書体の番号と、字形の番号
    pub face: usize,
    pub glyph: u16,
    /// 合成の斜体の傾きと、合成の太字の幅（1 em に対する比。16.16）
    pub slant: i32,
    pub bold: i32,
    /// em（y は上が正）から描く座標（y は下が正）への線形の変形 `[a, b, c, d]`（文字の大きさを含む）と、字の原点
    pub linear: [f64; 4],
    pub origin: [f64; 2],
}

/// [`glyph_shape`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphShapeOutcome {
    pub check: Check,
    /// 寄せた字の、型のずれ（1/256 画素の固定小数。1/4 画素の倍数）。寄せない字は `None`（何も渡さない）
    pub place: Option<[i32; 2]>,
    /// 輪の数・輪の点の数・型を描く手間（受け取る口の手間を除く）
    pub loops: u64,
    pub points: u64,
    pub work: u64,
}

/// 字形 1 つの型を作り、置いた位置の輪を `out` に渡す（輪の始まりは `None`）。点が型の箱の内にあることを確かめる。
pub fn glyph_shape(
    set: &crate::FontSet,
    input: &GlyphShapeInput,
    out: &mut dyn FnMut(Option<[f64; 2]>),
) -> Result<GlyphShapeOutcome, Error> {
    use crate::font::outline::{Fixed, Outlines, Scratch};
    use crate::font::{FaceNo, GlyphId, Synth};
    use crate::geom::{PathRef, Point, Rect, Transform};
    use crate::plan::glyph::{GlyphShape, Grid, fill_frame};
    let mut r = GlyphShapeOutcome { check: Check::Ok, place: None, loops: 0, points: 0, work: 0 };
    let budget = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let Some(face) = u32::try_from(input.face).ok().and_then(|f| set.face(FaceNo(f))) else { return Ok(r) };
    let Some(outlines) = Outlines::open(&budget, face)? else { return Ok(r) };
    let (mut verbs, mut coords) = (MVec::new(&budget), MVec::new(&budget));
    let mut scratch = Scratch::new(&budget);
    let drawn = outlines.draw(&budget, &mut scratch, GlyphId(input.glyph), &mut Fixed, &mut verbs, &mut coords)?;
    let [a, b, c, d] = input.linear;
    let l = Transform { a, b, c, d, e: 0.0, f: 0.0 };
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let synth = Synth { slant: input.slant, bold: input.bold };
    let shape = GlyphShape::new(&budget, path, synth, &l)?;
    // 傾けたあとの外接矩形を含む箱（傾けない箱の角を傾けたもの）
    let lean = Transform { c: f64::from(input.slant) / 65536.0, ..Transform::IDENTITY };
    let bounds = if drawn.bounds.is_empty() { Rect::EMPTY } else { drawn.bounds.transformed(&lean) };
    let frame = fill_frame(&l, &bounds, synth);
    let [x, y] = input.origin;
    let em = crate::math::hypot(crate::math::hypot(a, b), crate::math::hypot(c, d)) / core::f64::consts::SQRT_2;
    let Some(place) = Grid::of(&l, em, synth).and_then(|g| g.place_glyph(Point::new(x, y), &frame)) else {
        return Ok(r);
    };
    r.place = Some(place);

    struct Out<'a> {
        out: &'a mut dyn FnMut(Option<[f64; 2]>),
        by: [f64; 2],
        frame: Rect,
        loops: u64,
        points: u64,
        inside: bool,
    }
    impl crate::geom::stroke::LoopSink for Out<'_> {
        fn begin(&mut self) -> Result<(), Error> {
            self.loops = self.loops.saturating_add(1);
            (self.out)(None);
            Ok(())
        }
        fn point(&mut self, p: Point) -> Result<(), Error> {
            self.points = self.points.saturating_add(1);
            let (f, [x, y]) = (self.frame, self.by);
            self.inside &= f.x0 <= p.x && p.x <= f.x1 && f.y0 <= p.y && p.y <= f.y1;
            (self.out)(Some([p.x + x, p.y + y]));
            Ok(())
        }
    }
    let by = place.map(|v| f64::from(v) / crate::raster::ONE as f64);
    let mut sink = Out { out, by, frame, loops: 0, points: 0, inside: true };
    let start = budget.work();
    shape.draw(&budget, None, &mut sink)?;
    (r.loops, r.points, r.work) = (sink.loops, sink.points, budget.work().saturating_sub(start));
    if !sink.inside {
        r.check = Check::Violation("型の点が、型の箱の外にある");
    }
    Ok(r)
}

/// 描く `text` 1 つの箱（照合の道具が Chrome の getBBox と照らす。M5 の単位 T）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextBox {
    /// 要素の位置（入力のバイト）
    pub position: u64,
    /// `use` で写した木の中
    pub copy: bool,
    /// 型紙（clipPath・mask・pattern・marker・feImage の参照先）の中
    pub template: bool,
    /// 全体の外接矩形（`text` の座標系の左・上・右・下。箱がなければ None）
    pub bounds: Option<[f64; 4]>,
    /// 送りの箱（大きさを中身で決める文書だけが使う）
    pub advance: Option<[f64; 4]>,
}

/// 描く木に入りうる `text` を木を作る段と同じ順に組んで、箱を `f` に渡す。
pub fn text_boxes(d: &crate::Document<'_>, set: &crate::FontSet, f: &mut dyn FnMut(TextBox)) -> Result<(), Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    d.each_text_box(set, &budget, &mut |item, boxes| {
        let [bounds, advance] = boxes.map(|r| (!r.is_empty()).then_some([r.x0, r.y0, r.x1, r.y1]));
        let position = d.xml.node(item.node).map_or(0, |n| u64::from(n.pos));
        let template = item.mode != crate::doc::walk::MODE_MAIN;
        f(TextBox { position, copy: item.context.is_some(), template, bounds, advance });
    })
}

/// 文字のある文書を、木を作る段まで通す（ファズの `text` の対象。M5 の単位 T）。[`build_ops`] の確かめに、`text` の箱の値が有限で向きが正しい
/// ことを足す。描く段は [`text_render_ops`]。
pub fn text_ops(data: &[u8], res: &crate::Resources<'_>, style: &crate::style::StyleDefaults<'_>) -> StageOutcome {
    text_ops_limited(data, res, &crate::style::ParseOptions { limits: FUZZ_LIMITS, style: *style })
}

/// 空か、辺がどれも有限の箱か。
fn sound_box(r: &crate::geom::Rect) -> bool {
    r.is_empty() || [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite())
}

/// 文字の表の値がどれも有限で、番号と範囲が表の中を指すか。
fn letter_tables_hold(t: &crate::Tree) -> bool {
    let x = &t.text;
    let within = |r: [u32; 2], len: usize| u64::from(r[0]).saturating_add(u64::from(r[1])) <= len as u64;
    x.linears.as_slice().iter().all(|l| l.0.iter().all(|v| v.is_finite()))
        && x.coords.as_slice().iter().all(|v| v.is_finite())
        && x.outlines
            .as_slice()
            .iter()
            .all(|o| sound_box(&o.bounds) && within(o.verbs, x.verbs.len()) && within(o.coords, x.coords.len()))
        && x.glyphs.as_slice().iter().all(|g| {
            g.x.is_finite() && g.y.is_finite() && t.outline(g.outline).is_some() && t.linear(g.linear).is_some()
        })
}

/// 文字の節 1 つ：線の値と箱が有限で、かけらが字形の範囲をすき間なく分け、箱が描く輪郭の点を覆うか（合成の太字の分と線は見ない。型紙の
/// 写しの変形は掛け合わせたものなので、値の大きさの 2⁻⁴⁰ までの丸めの差は許す）。
fn letters_hold(t: &crate::Tree, n: &crate::tree::PathNode) -> bool {
    use crate::geom::{Point, Transform};
    let own = [n.stroke_width, n.dash_offset, n.path_length, n.font_size, n.line_height];
    let mut dashes = t.dash_list(n).iter().filter_map(|&l| t.dash_value(n, l));
    let Some(run) = t.glyph_run(n) else { return false };
    let whole = run.glyphs.len() as u64 == u64::from(n.verbs[1]) && run.pieces.len() as u64 == u64::from(n.coords[1]);
    let mut at = Some(n.verbs[0]);
    for p in run.pieces {
        at = at.filter(|&a| a == p.glyphs[0] && p.glyphs[1] != 0).and_then(|a| a.checked_add(p.glyphs[1]));
    }
    let covered = run.glyphs.iter().all(|g| {
        let (Some((rec, path)), Some([a, b, c, d])) = (t.outline(g.outline), t.linear(g.linear)) else { return false };
        let to = Transform { a, b, c, d, e: g.x, f: g.y };
        let slant = f64::from(rec.synth.slant) / 65536.0;
        let mut left = path.coords;
        core::iter::from_fn(|| match left {
            &[x, y, ref rest @ ..] => {
                left = rest;
                Some((x, y))
            }
            _ => None,
        })
        .all(|(x, y)| {
            let q = to.apply(Point { x: x + slant * y, y });
            let (m, p, b) = (&n.transform, n.transform.apply(q), &n.bounds);
            let slack = |a: f64, c: f64, e: f64| ((a * q.x).abs() + (c * q.y).abs() + e.abs()) / (1u64 << 40) as f64;
            let (dx, dy) = (slack(m.a, m.c, m.e), slack(m.b, m.d, m.f));
            let inside = p.x >= b.x0 - dx && p.x <= b.x1 + dx && p.y >= b.y0 - dy && p.y <= b.y1 + dy;
            inside || !(p.x.is_finite() && p.y.is_finite())
        })
    });
    own.iter().all(|v| v.is_finite())
        && n.transform.finite()
        && !n.bounds.is_empty()
        && sound_box(&n.bounds)
        && dashes.all(|v| v.is_finite())
        && whole
        && at == n.verbs[0].checked_add(n.verbs[1])
        && covered
}

/// 文字のある木の値が有限で、番号が表の中を指すか（文字のない木は見ない）。
fn letters_are_sound(t: &crate::Tree) -> bool {
    let mut letters = t.nodes.as_slice().iter().filter(|n| n.shape == crate::tree::SHAPE_GLYPHS).peekable();
    if letters.peek().is_none() {
        return true;
    }
    letters.all(|n| letters_hold(t, n))
        && letter_tables_hold(t)
        && t.groups.as_slice().iter().all(|g| g.transform.finite() && g.opacity.is_finite())
        && t.effects.as_slice().iter().all(|e| e.transform.finite() && sound_box(&e.bbox))
        && t.paints.as_slice().iter().all(|p| p.to_node.finite() && p.opacity.is_finite())
        && t.templates.as_slice().iter().all(|x| x.transform.finite() && x.region.iter().all(|v| v.is_finite()))
}

/// [`text_ops`] の、上限も渡せるもの（爆弾の試験が既定の上限で回す）。
pub fn text_ops_limited(
    data: &[u8],
    res: &crate::Resources<'_>,
    opts: &crate::style::ParseOptions<'_>,
) -> StageOutcome {
    let mut out = build_ops_read(data, res, opts);
    if out.check != Check::Ok || !out.reached {
        return out;
    }
    let mut good = true;
    let mut pw = crate::doc::Watch::default();
    if let (Ok(d), Some(set)) = (crate::doc::parse_watch(data, opts, &Never, &mut pw), res.fonts) {
        let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let ends = d.each_text_box(set, &budget, &mut |_, boxes| {
            for r in boxes.iter().filter(|r| !r.is_empty()) {
                good &= [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) && r.x0 <= r.x1 && r.y0 <= r.y1;
            }
        });
        let w = crate::doc::Watch::of(&budget);
        good &= ends.is_ok() && !broken(&w);
        for (used, held) in [(&pw, 0), (&w, d.held_bytes())] {
            out.counted_peak = out.counted_peak.max(held.saturating_add(used.peak));
            out.counted_total = out.counted_total.saturating_add(used.charged);
            out.counted_count = out.counted_count.saturating_add(used.charges);
        }
    }
    if !good {
        out.check = Check::Violation("text の箱の値が壊れている");
    }
    out
}
