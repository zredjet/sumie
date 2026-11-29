//! `data:` の URL の読み（WHATWG の URL Standard と Fetch Standard の data: URL processor。ADR-172）。
//!
//! 1. 値の頭と尻の C0 の制御文字と空白を除き、頭が `data:`（大文字小文字を問わない）でなければ data: の URL でない
//! 2. 残りから ASCII のタブと改行（U+0009・000A・000D）をすべて除く（URL の読みと同じ）。最初の `#` からあとは断片で捨てる
//! 3. 最初の `,` の前が MIME の型（頭と尻の ASCII の空白を除く）、あとが本体。`,` がなければ壊れた URL
//! 4. 本体の `%` と 16 進の 2 桁をバイトに戻す（2 桁が続かない `%` はそのまま）
//! 5. MIME の型が `;`・空白・`base64`（大文字小文字を問わない）で終われば、本体を寛容な base64 で解く（ASCII の空白を除き、
//!    長さが 4 の倍数なら尻の `=` を 2 つまで除く。残りの長さを 4 で割った余りが 1 か、ほかの字があれば壊れた URL）。
//!    MIME の型からその部分を除く
//! 6. MIME の型が `;` で始まれば頭に `text/plain` を足し、型の本体（`type/subtype`。HTTP の token の字だけ。小文字にする）を
//!    読む。読めなければ `text/plain`
//!
//! 入力は信用しない。どの枝も 1 バイト以上進み、読むバイトの手間を塊ごとに前払いする。出力は本体の長さで 1 度だけ確保する。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;

/// 読んだ data: の URL。
pub(crate) struct DataUrl<'b> {
    /// MIME の型の本体（`type/subtype`。小文字の ASCII）
    pub(crate) mime: MVec<'b, u8>,
    /// 本体のバイト列
    pub(crate) body: MVec<'b, u8>,
}

/// 読んだ結果。
pub(crate) enum Parsed<'b> {
    /// data: の URL でない（外を指す参照）
    NotData,
    /// 壊れた data: の URL（`,` がない・base64 が解けない）
    Bad,
    Data(DataUrl<'b>),
}

/// 1 バイトを読む手間（URL の走査・% の戻し・base64）。
pub(crate) const BYTE_WORK: u64 = 2;

/// 手間を前払いする塊のバイト数（1 回の払いが `CANCEL_INTERVAL` よりずっと小さい）。
const CHUNK: usize = 4096;

/// `n` バイトを読む手間を塊ごとに払う。
fn pay(budget: &Budget<'_>, n: usize) -> Result<(), Error> {
    let mut left = n;
    while left > 0 {
        let k = left.min(CHUNK);
        budget.spend((k as u64).saturating_mul(BYTE_WORK))?;
        left = left.saturating_sub(k);
    }
    Ok(())
}

/// `m` の中で `f` が真になる最初の位置（頭から塊ごとに、払ってから走査する）。
fn find(m: &[u8], budget: &Budget<'_>, f: impl Fn(u8) -> bool) -> Result<Option<usize>, Error> {
    let mut k = 0usize;
    while k < m.len() {
        let e = k.saturating_add(CHUNK).min(m.len());
        pay(budget, e.saturating_sub(k))?;
        if let Some(j) = m.get(k..e).unwrap_or(&[]).iter().position(|&c| f(c)) {
            return Ok(Some(k.saturating_add(j)));
        }
        k = e;
    }
    Ok(None)
}

/// `m` の中で `f` が真になる最後の位置（尻から塊ごとに、払ってから走査する）。
fn rfind(m: &[u8], budget: &Budget<'_>, f: impl Fn(u8) -> bool) -> Result<Option<usize>, Error> {
    let mut e = m.len();
    while e > 0 {
        let b = e.saturating_sub(CHUNK);
        pay(budget, e.saturating_sub(b))?;
        if let Some(j) = m.get(b..e).unwrap_or(&[]).iter().rposition(|&c| f(c)) {
            return Ok(Some(b.saturating_add(j)));
        }
        e = b;
    }
    Ok(None)
}

/// 値の頭と尻の C0 の制御文字と空白を除いたもの（読むバイトを塊ごとに払う。頭から探して尻は残りの中だけ）。
fn trim_c0<'a>(v: &'a [u8], budget: &Budget<'_>) -> Result<&'a [u8], Error> {
    let start = find(v, budget, |c| c > 0x20)?.unwrap_or(v.len());
    let rest = v.get(start..).unwrap_or(&[]);
    let end = rfind(rest, budget, |c| c > 0x20)?.map_or(0, |j| j.saturating_add(1));
    Ok(rest.get(..end).unwrap_or(&[]))
}

/// `s` の頭が `data:` か（タブと改行を除いて。大文字小文字を問わない。URL の読みと同じ）。合えば `:` の次の位置。除くバイトが
/// 長く続いても塊ごとに払ってから走査する（C7 の 2 回目のレビュー）。
fn data_scheme(s: &[u8], budget: &Budget<'_>) -> Result<Option<usize>, Error> {
    let mut k = 0usize;
    let mut at = 0usize;
    while at < s.len() {
        let e = at.saturating_add(CHUNK).min(s.len());
        pay(budget, e.saturating_sub(at))?;
        for (j, &c) in s.get(at..e).unwrap_or(&[]).iter().enumerate() {
            if dropped(c) {
                continue;
            }
            let Some(want) = b"data:".get(k) else { return Ok(None) };
            if !c.eq_ignore_ascii_case(want) {
                return Ok(None);
            }
            k = k.saturating_add(1);
            if k == 5 {
                return Ok(Some(at.saturating_add(j).saturating_add(1)));
            }
        }
        at = e;
    }
    Ok(None)
}

/// 値が data: の URL か（頭と尻の C0 の制御文字と空白を除き、タブと改行を除いて `data:` で始まる。大文字小文字を問わない）。
pub(crate) fn is_data(v: &[u8], budget: &Budget<'_>) -> Result<bool, Error> {
    Ok(data_scheme(trim_c0(v, budget)?, budget)?.is_some())
}

/// data: の URL の MIME の型の本体が `image/svg+xml` か（本体は解かず、確保しない。`Document::needs` が入れ子の SVG を数える）。
/// [`parse`] の MIME の型の読み（頭と尻の空白・base64 の印・型と副型）と同じ答えを、MIME の型を頭から 1 度なめて決める：
/// 頭の ASCII の空白を飛ばし、`image/svg+xml`（大文字小文字を問わない）と合い、そのあとが空白と `;` か、空白（FF を含む）
/// だけなら真（FF のあとに `;` が来れば副型が token でないので偽）。走査は塊ごとに払ってから行う（C7 の 2 回目のレビュー）。
pub(crate) fn mime_is_svg(v: &[u8], budget: &Budget<'_>) -> Result<bool, Error> {
    const WANT: &[u8] = b"image/svg+xml";
    /// 頭の空白・型の本体と比べる・本体のあとの空白・FF のあとの尻の空白
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum St {
        Lead,
        Match(usize),
        After,
        Tail,
    }
    let budget = budget_ref(budget);
    let s = trim_c0(v, budget)?;
    let Some(at) = data_scheme(s, budget)? else { return Ok(false) };
    let rest = s.get(at..).unwrap_or(&[]);
    let mut st = St::Lead;
    // 決まった答え（`;` を見て真。`,` がなければ偽なので `,` か `#` まで走査を続ける）
    let mut decided = false;
    let mut k = 0usize;
    while k < rest.len() {
        let e = k.saturating_add(CHUNK).min(rest.len());
        pay(budget, e.saturating_sub(k))?;
        for &c in rest.get(k..e).unwrap_or(&[]) {
            if c == b'#' {
                return Ok(false);
            }
            if c == b',' {
                return Ok(decided || matches!(st, St::After | St::Tail));
            }
            if decided || dropped(c) {
                continue;
            }
            st = match st {
                St::Lead if ascii_ws(c) => St::Lead,
                St::Lead | St::Match(_) => {
                    let i = if let St::Match(i) = st { i } else { 0 };
                    if WANT.get(i).is_none_or(|w| !c.eq_ignore_ascii_case(w)) {
                        return Ok(false);
                    }
                    let i = i.saturating_add(1);
                    if i == WANT.len() { St::After } else { St::Match(i) }
                }
                St::After if c == b' ' => St::After,
                St::After if c == b';' => {
                    decided = true;
                    St::After
                }
                St::After | St::Tail if c == b' ' || c == 0x0C => St::Tail,
                St::After | St::Tail => return Ok(false),
            };
        }
        k = e;
    }
    Ok(false)
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// URL の読みが除くバイト（ASCII のタブと改行）。
fn dropped(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | b'\r')
}

/// ASCII の空白（Infra の ASCII whitespace）。
fn ascii_ws(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

/// 16 進の 1 桁。
fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => c.checked_sub(b'0'),
        b'a'..=b'f' => c.checked_sub(b'a').and_then(|x| x.checked_add(10)),
        b'A'..=b'F' => c.checked_sub(b'A').and_then(|x| x.checked_add(10)),
        _ => None,
    }
}

/// base64 の 1 字の値。
fn b64(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => c.checked_sub(b'A'),
        b'a'..=b'z' => c.checked_sub(b'a').and_then(|x| x.checked_add(26)),
        b'0'..=b'9' => c.checked_sub(b'0').and_then(|x| x.checked_add(52)),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// ASCII の大文字を小文字に（確保しない）。
fn lower(c: u8) -> u8 {
    if c.is_ascii_uppercase() { c | 0x20 } else { c }
}

/// HTTP の token の字（MIME の型と副型）。
fn token(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c)
}

/// 本体のバイトの流れ（タブと改行を除き、`%` と 16 進の 2 桁を戻す）。手間は読む位置で塊ごとに前払いする。
struct Stream<'a, 'b> {
    s: &'a [u8],
    i: usize,
    /// 払った位置（ここまでの手間は払ってある）
    paid: usize,
    budget: &'b Budget<'b>,
}

impl<'a, 'b> Stream<'a, 'b> {
    fn new(s: &'a [u8], budget: &'b Budget<'b>) -> Stream<'a, 'b> {
        Stream { s, i: 0, paid: 0, budget }
    }

    /// 位置 `to` までの手間を払う（塊ごと）。
    fn pay(&mut self, to: usize) -> Result<(), Error> {
        while self.paid < to.min(self.s.len()) {
            let k = CHUNK.min(self.s.len().saturating_sub(self.paid));
            self.budget.spend((k as u64).saturating_mul(BYTE_WORK))?;
            self.paid = self.paid.saturating_add(k);
        }
        Ok(())
    }

    /// 除くバイトを飛ばした次の位置の生のバイト。
    fn raw(&mut self) -> Result<Option<u8>, Error> {
        loop {
            self.pay(self.i.saturating_add(1))?;
            let Some(&c) = self.s.get(self.i) else { return Ok(None) };
            self.i = self.i.saturating_add(1);
            if !dropped(c) {
                return Ok(Some(c));
            }
        }
    }

    /// 次のバイト（% の 2 桁を戻す）。
    fn next(&mut self) -> Result<Option<u8>, Error> {
        let Some(c) = self.raw()? else { return Ok(None) };
        if c != b'%' {
            return Ok(Some(c));
        }
        // 2 桁が続くか（続かなければ `%` をそのまま返し、あとの字は次に読む）
        let save = self.i;
        let hi = self.raw()?.and_then(hex);
        let lo = if hi.is_some() { self.raw()?.and_then(hex) } else { None };
        match (hi, lo) {
            (Some(h), Some(l)) => Ok(Some(h.wrapping_shl(4) | l)),
            _ => {
                self.i = save;
                Ok(Some(b'%'))
            }
        }
    }
}

/// data: の URL を読む（`v` は href の属性の値）。手間は [`work_bound`]、確保の山は [`bytes_bound`] 以下。
pub(crate) fn parse<'b>(v: &[u8], budget: &'b Budget<'b>) -> Result<Parsed<'b>, Error> {
    let s = trim_c0(v, budget)?;
    let Some(at) = data_scheme(s, budget)? else { return Ok(Parsed::NotData) };
    budget.spend(cost::OP_STEP)?;
    let rest = s.get(at..).unwrap_or(&[]);
    // 断片（最初の `#`）を捨て、最初の `,` を探す（タブと改行は除くので、その前後を問わない）
    let mut end = rest.len();
    let mut comma = None;
    let mut k = 0usize;
    'scan: while k < rest.len() {
        let e = k.saturating_add(CHUNK).min(rest.len());
        budget.spend((e.saturating_sub(k) as u64).saturating_mul(BYTE_WORK))?;
        for (j, &c) in rest.get(k..e).unwrap_or(&[]).iter().enumerate() {
            if c == b'#' {
                end = k.saturating_add(j);
                break 'scan;
            }
            if c == b',' && comma.is_none() {
                comma = Some(k.saturating_add(j));
            }
        }
        k = e;
    }
    let Some(comma) = comma.filter(|&c| c < end) else { return Ok(Parsed::Bad) };
    let head = rest.get(..comma).unwrap_or(&[]);
    let body = rest.get(comma.saturating_add(1)..end).unwrap_or(&[]);
    // MIME の型（タブと改行を除いて写す。頭と尻の ASCII の空白を除く）
    let mut mime_raw: MVec<'b, u8> = MVec::with_capacity(budget, head.len())?;
    mime_raw.resize_to(head.len(), 0)?;
    let mut w = 0usize;
    let mut k = 0usize;
    while k < head.len() {
        let e = k.saturating_add(CHUNK).min(head.len());
        budget.spend((e.saturating_sub(k) as u64).saturating_mul(BYTE_WORK))?;
        for &c in head.get(k..e).unwrap_or(&[]) {
            if !dropped(c)
                && let Some(x) = mime_raw.get_mut(w)
            {
                *x = c;
                w = w.saturating_add(1);
            }
        }
        k = e;
    }
    mime_raw.truncate(w);
    let m = mime_raw.as_slice();
    // MIME の型の走査（頭と尻の空白・base64 の言葉・型と副型の読み。合わせて [`MIME_SCANS`] 回の内。どれも塊ごとに払って
    // から走査する：C7 の 2 回目のレビュー）
    let m_start = find(m, budget, |c| !ascii_ws(c))?.unwrap_or(m.len());
    let m_end = rfind(m, budget, |c| !ascii_ws(c))?.map_or(m_start, |i| i.saturating_add(1));
    let mut mime = m.get(m_start..m_end).unwrap_or(&[]);
    // `;`・空白・`base64` で終わるか（終われば MIME の型からその部分を除く）
    let mut base64 = false;
    if let Some(i) = mime.len().checked_sub(6)
        && mime.get(i..).is_some_and(|t| t.eq_ignore_ascii_case(b"base64"))
    {
        let before = mime.get(..i).unwrap_or(&[]);
        let kept = rfind(before, budget, |c| c != b' ')?.map_or(0, |j| j.saturating_add(1));
        if kept > 0 && before.get(kept.saturating_sub(1)) == Some(&b';') {
            mime = before.get(..kept.saturating_sub(1)).unwrap_or(&[]);
            base64 = true;
        }
    }
    let essence = essence_of(mime, budget)?;
    drop(mime_raw);
    let out = if base64 { decode_base64(body, budget)? } else { decode_plain(body, budget)? };
    Ok(match out {
        Some(body) => Parsed::Data(DataUrl { mime: essence, body }),
        None => Parsed::Bad,
    })
}

/// 長さ `len` バイトの値を [`parse`] で読む手間の上限（頭と尻の空白・走査・MIME の写しとその走査・本体の 2 度の読み・埋め・
/// 確保）。
pub(crate) const fn work_bound(len: u64) -> u64 {
    len.saturating_mul(BYTE_WORK.saturating_mul((MIME_SCANS as u64).saturating_add(6)))
        .saturating_add(cost::fill(len).saturating_mul(2))
        .saturating_add(cost::ALLOC_STEP.saturating_mul(4))
        .saturating_add(cost::OP_STEP.saturating_mul(8))
        .saturating_add(ESSENCE_MAX.saturating_mul(BYTE_WORK))
}

/// MIME の型を走査する回数の上限（[`parse`]：頭と尻の空白 2・base64 の印 1・型と副型 7）。
const MIME_SCANS: usize = 10;

/// [`parse`] の確保の山の上限（MIME の写しと型の本体と出力。本体の出力は値の長さ以下）。
pub(crate) const fn bytes_bound(len: u64) -> u64 {
    len.saturating_mul(2).saturating_add(ESSENCE_MAX)
}

/// 型の本体の長さの上限の足し（`text/plain` か MIME の写しの部分 ＋ 1）。
pub(crate) const ESSENCE_MAX: u64 = 16;

/// MIME の型の本体（`;` で始まれば `text/plain` を頭に足す。読めなければ `text/plain`）。
fn essence_of<'b>(mime: &[u8], budget: &'b Budget<'b>) -> Result<MVec<'b, u8>, Error> {
    budget.spend(cost::OP_STEP)?;
    const PLAIN: (&[u8], &[u8]) = (b"text", b"plain");
    let (t, st) = if mime.first() == Some(&b';') { PLAIN } else { parse_essence(mime, budget)?.unwrap_or(PLAIN) };
    let n = t.len().saturating_add(st.len()).saturating_add(1);
    let mut out: MVec<'b, u8> = MVec::with_capacity(budget, n)?;
    out.resize_to(n, b'/')?;
    pay(budget, n)?;
    for (x, &c) in out.as_mut_slice().iter_mut().zip(t.iter()) {
        *x = lower(c);
    }
    for (x, &c) in out.as_mut_slice().iter_mut().skip(t.len().saturating_add(1)).zip(st.iter()) {
        *x = lower(c);
    }
    Ok(out)
}

/// MIME の型の型と副型。
type Essence<'a> = (&'a [u8], &'a [u8]);

/// MIME の型の型と副型（WHATWG MIME Sniffing の「MIME の型を読む」。HTTP の空白を除き、型は `/` まで、副型は `;` まで（尻の
/// HTTP の空白を除く）。どちらも空でない token の字だけ）。走査は 7 回で、どれも塊ごとに払ってから行う。
fn parse_essence<'a>(m: &'a [u8], budget: &Budget<'_>) -> Result<Option<Essence<'a>>, Error> {
    let http_ws = |c: u8| matches!(c, b'\t' | b'\n' | b'\r' | b' ');
    let Some(start) = find(m, budget, |c| !http_ws(c))? else { return Ok(None) };
    let Some(last) = rfind(m, budget, |c| !http_ws(c))? else { return Ok(None) };
    let m = m.get(start..last.saturating_add(1)).unwrap_or(&[]);
    let Some(slash) = find(m, budget, |c| c == b'/')? else { return Ok(None) };
    let t = m.get(..slash).unwrap_or(&[]);
    let after = m.get(slash.saturating_add(1)..).unwrap_or(&[]);
    let semi = find(after, budget, |c| c == b';')?.unwrap_or(after.len());
    let st = after.get(..semi).unwrap_or(&[]);
    let st_end = rfind(st, budget, |c| !http_ws(c))?.map_or(0, |i| i.saturating_add(1));
    let st = st.get(..st_end).unwrap_or(&[]);
    if t.is_empty() || st.is_empty() {
        return Ok(None);
    }
    if find(t, budget, |c| !token(c))?.is_some() || find(st, budget, |c| !token(c))?.is_some() {
        return Ok(None);
    }
    Ok(Some((t, st)))
}

/// % を戻した本体（base64 でない）。出力は本体の長さで取り、書いた分に切り詰める。
fn decode_plain<'b>(body: &[u8], budget: &'b Budget<'b>) -> Result<Option<MVec<'b, u8>>, Error> {
    let mut out: MVec<'b, u8> = MVec::with_capacity(budget, body.len())?;
    out.resize_to(body.len(), 0)?;
    let mut st = Stream::new(body, budget);
    let mut w = 0usize;
    while let Some(c) = st.next()? {
        if let Some(x) = out.get_mut(w) {
            *x = c;
            w = w.saturating_add(1);
        }
    }
    out.truncate(w);
    Ok(Some(out))
}

/// 寛容な base64 で解いた本体（解けなければ None）。1 度目に字を数えて確かめ、2 度目に解く。
fn decode_base64<'b>(body: &[u8], budget: &'b Budget<'b>) -> Result<Option<MVec<'b, u8>>, Error> {
    // 1 度目：空白でない字の数・尻の `=` の数・ほかの字（`=` のあとの字を含む）があるか
    let mut st = Stream::new(body, budget);
    let (mut n, mut eq_run, mut bad) = (0u64, 0u64, false);
    while let Some(c) = st.next()? {
        if ascii_ws(c) {
            continue;
        }
        n = n.saturating_add(1);
        if c == b'=' {
            eq_run = eq_run.saturating_add(1);
        } else {
            if eq_run > 0 || b64(c).is_none() {
                bad = true;
            }
            eq_run = 0;
        }
    }
    if bad {
        return Ok(None);
    }
    // 長さが 4 の倍数なら尻の `=` を 2 つまで除く。残りに `=` があれば壊れている
    let symbols = if n % 4 == 0 && (eq_run == 1 || eq_run == 2) {
        n.saturating_sub(eq_run)
    } else if eq_run == 0 {
        n
    } else {
        return Ok(None);
    };
    if symbols % 4 == 1 {
        return Ok(None);
    }
    let tail = match symbols % 4 {
        2 => 1,
        3 => 2,
        _ => 0,
    };
    let len = usize::try_from((symbols / 4).saturating_mul(3).saturating_add(tail)).map_err(|_| budget.too_large())?;
    let mut out: MVec<'b, u8> = MVec::with_capacity(budget, len)?;
    out.resize_to(len, 0)?;
    // 2 度目：解く（余りの字のビットは捨てる）
    let mut st = Stream::new(body, budget);
    let (mut acc, mut bits, mut taken, mut w) = (0u32, 0u32, 0u64, 0usize);
    while taken < symbols {
        let Some(c) = st.next()? else { break };
        let Some(v) = b64(c) else { continue };
        taken = taken.saturating_add(1);
        acc = (acc.wrapping_shl(6) | u32::from(v)) & 0x00FF_FFFF;
        bits = bits.saturating_add(6);
        if bits >= 8 {
            bits = bits.saturating_sub(8);
            if let Some(x) = out.get_mut(w) {
                *x = u8::try_from(acc.wrapping_shr(bits) & 0xFF).unwrap_or(0);
                w = w.saturating_add(1);
            }
        }
    }
    Ok(Some(out))
}
