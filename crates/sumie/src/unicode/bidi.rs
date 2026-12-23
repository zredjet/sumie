//! 双方向の計算（UAX #9 の改訂 52。Unicode 18.0.0）：段落 1 つの字ごとの段（[`levels`]）と、1 行の見た目の順（[`visual_order`]）。
//!
//! 段落の切れ目（P1）と、CSS の `direction`・`unicode-bidi` を表す制御の字を差し込むのは呼び手。鏡の字（L4）は [`super::mirror`]、
//! 結合の記号の順（L3）は組版の受け持ち。
//!
//! 手間は字の数に比例する。どの処理も並びを前から（か後ろから）決まった回数だけなめ、遠くを見る規則（囲みの始めと終わりの対・FSI の
//! 初めの強い字・括弧の対・見た目の順の裏返し）は、積み上げか、途中の状態で持つ。1 字の中で歩くのは、閉じる括弧の相手の探し
//! （[`MAX_BRACKETS`] 歩まで）だけ。
//!
//! 規則の外で決めたこと：
//!
//! - X9 で取り除く字（埋め込み・上書きの始めと終わり、ZWJ などの BN）の段は、計算が終わったあとの、前の残る字の段（なければ次の残る字、
//!   それもなければ段落の段）。取り除く字だけのために段の切れ目ができない
//! - 上書き（LRO・RLO）の中の結合の記号は、括弧に付く記号（N0 の終わりの決まり）とみない。「W1 を当てる前の種類が NSM」を、X6 で変わった
//!   あとの種類で読む（文は、上書きの前の種類とも読める。公式の試験にこの形はない）
//! - 段落の区切り（B）は段落の終わりに 1 つだけのはずだが、途中にあっても、開いているものを全部閉じる中立の字（段は段落の段）として続ける。
//!   段落の向き（P2）はその先の字まで探し、FSI の向きはそこまでしか探さない

use super::{Bidi, mirror, props};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain};

/// 段落の向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Base {
    Ltr,
    Rtl,
    /// 囲みの外の、初めの強い字で決める（P2・P3。なければ左から右）
    Auto,
}

/// 制御の字で深くできる段の上限（BD2 の max_depth）。字の段はこれより 1 つ深くなりうる（I1・I2）。
pub(crate) const MAX_DEPTH: u8 = 125;
/// 括弧の対を探す積み上げの上限（BD16）。開く括弧がこれより深く入れ子になった並びでは、括弧の対を 1 つも使わない。
pub(crate) const MAX_BRACKETS: usize = 63;

/// 確保する型の大きさ（段の区切り・並びの中の字・見た目の順の固まり。`cost` の式に使う）。
pub(crate) const RUN_BYTES: u64 = size_of::<LevelRun>() as u64;
pub(crate) const CHAR_BYTES: u64 = size_of::<SeqChar>() as u64;
pub(crate) const GROUP_BYTES: u64 = size_of::<LevelGroup>() as u64;

/// 「ない」を表す番号。
const NONE: u32 = u32::MAX;

/// 段落 1 つ（`text`。終わりに段落の区切りがあってもよい。全体が 1 行に並ぶ）の字ごとの段を `out` に書き（前の中身は捨てる）、段落の段
/// （0 か 1）を返す。手間と確保は [`cost::bidi_levels`]。
pub(crate) fn levels(budget: &Budget<'_>, text: &[char], base: Base, out: &mut MVec<'_, u8>) -> Result<u8, Error> {
    if text.len() >= NONE as usize {
        return Err(budget.too_large());
    }
    budget.spend(cost::OP_STEP)?;
    if text.is_empty() {
        out.clear();
        return Ok(u8::from(base == Base::Rtl));
    }
    let mut class = MVec::with_capacity(budget, text.len())?;
    let (paragraph, marks) = classes(budget, text, base, &mut class)?;
    let class = class.as_slice();
    // 段が決まるまでの間、上書きされた字（X6）の印に使う
    out.clear();
    out.resize_to(text.len(), 0)?;
    // 段の区切りは、頭のほかは、制御の字か段落の区切りでしかできない（段落の区切りの後ろは、段落の区切りと同じ段落の段）
    let mut runs = MVec::with_capacity(budget, marks.saturating_add(1).min(text.len()))?;
    explicit(budget, class, paragraph, &mut runs, out.as_mut_slice())?;
    let runs = runs.as_slice();
    let mut items = MVec::with_capacity(budget, text.len())?;
    for (k, first) in runs.iter().enumerate() {
        budget.spend(cost::BIDI_RUN)?;
        if first.joined {
            continue;
        }
        // 囲みでつながった区切りを 1 本に集める（BD13）
        items.clear();
        let (mut last, mut run) = (k, *first);
        loop {
            gather(budget, text, class, run, out.as_slice(), &mut items)?;
            let next = run.next as usize;
            let Some(&r) = runs.get(next) else { break };
            // 遠くへ飛ぶ（字も段も、まだ読んでいない所を読む）
            budget.spend(cost::BIDI_JUMP)?;
            (last, run) = (next, r);
        }
        // X10：両側の段の高い方の向き。囲みの始めで終わる並びの後ろは、閉じていない囲みなので、段落の段と比べる
        let level = first.level;
        let before = k.checked_sub(1).and_then(|p| runs.get(p)).map_or(paragraph, |r| r.level);
        let after = last.checked_add(1).filter(|_| !run.isolate).and_then(|n| runs.get(n));
        let sos = direction(level.max(before));
        let eos = direction(level.max(after.map_or(paragraph, |r| r.level)));
        let items = items.as_mut_slice();
        marks_and_arabic(budget, items, sos)?;
        numbers(budget, items, sos)?;
        let paired = pairs(budget, text, items)?;
        neutrals(budget, items, (sos, eos), level, paired, out.as_mut_slice())?;
    }
    finish(budget, class, paragraph, out.as_mut_slice())?;
    Ok(paragraph)
}

/// 段の向き（奇数は右から左）。
fn is_rtl(level: u8) -> bool {
    level & 1 != 0
}

fn direction(level: u8) -> Bidi {
    if is_rtl(level) { Bidi::R } else { Bidi::L }
}

/// X9 で取り除く字か。
fn removed(b: Bidi) -> bool {
    matches!(b, Bidi::Lre | Bidi::Rle | Bidi::Lro | Bidi::Rlo | Bidi::Pdf | Bidi::Bn)
}

/// 字の双方向の種類を並べ、段落の段（P2・P3）と、段の区切りを作りうる字の数を返す。FSI は、中の初めの
/// 強い字で LRI か RLI に替える（X5c）。囲みの対（BD9）は積み上げで 1 度に見る。
fn classes(budget: &Budget<'_>, text: &[char], base: Base, class: &mut MVec<'_, Bidi>) -> Result<(u8, usize), Error> {
    // 開いている囲み：初めの強い字を待つ FSI の番号（待っていなければ `NONE`）
    let mut open: MVec<'_, u32> = MVec::new(budget);
    let (mut first, mut marks) = (None, 0usize);
    for (at, &c) in (0u32..).zip(text) {
        budget.spend(cost::BIDI_CLASS)?;
        let mut b = props(c).bidi();
        match b {
            Bidi::L | Bidi::R | Bidi::Al => match open.last_mut() {
                None => first = first.or(Some(b)),
                Some(waiting) => {
                    if b != Bidi::L
                        && let Some(x) = class.get_mut(*waiting as usize)
                    {
                        *x = Bidi::Rli;
                    }
                    *waiting = NONE;
                }
            },
            Bidi::Lri | Bidi::Rli => open.push(NONE)?,
            Bidi::Fsi => {
                open.push(at)?;
                b = Bidi::Lri;
            }
            Bidi::Pdi => {
                open.pop();
            }
            Bidi::B => open.clear(),
            _ => {}
        }
        if matches!(
            b,
            Bidi::Lre | Bidi::Lro | Bidi::Rle | Bidi::Rlo | Bidi::Pdf | Bidi::Lri | Bidi::Rli | Bidi::Pdi | Bidi::B
        ) {
            marks = marks.saturating_add(1);
        }
        class.push(b)?;
    }
    let rtl = match base {
        Base::Ltr => false,
        Base::Rtl => true,
        Base::Auto => matches!(first, Some(Bidi::R | Bidi::Al)),
    };
    Ok((u8::from(rtl), marks))
}

/// 同じ段の続く区切り（BD7。取り除く字は数えないが、範囲の中には残っている）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct LevelRun {
    /// 字の番号の範囲
    start: u32,
    end: u32,
    /// 終わりの囲みの始めと対の PDI で始まる区切り（なければ [`NONE`]。いつも後ろの区切り）
    next: u32,
    level: u8,
    /// 前の区切りの `next` になっている
    joined: bool,
    /// 終わりの残る字が、囲みの始めか
    isolate: bool,
}

impl Plain for LevelRun {}

/// 積み上げの 1 段（X1 の directional status）。
#[derive(Clone, Copy)]
struct Status {
    level: u8,
    /// 中の字の種類を段の向きに上書きする（向きはいつも段の偶奇と同じ：LRO は偶数、RLO は奇数の段を積む）
    forced: bool,
    /// 囲みなら、始めの字のある区切りの番号
    isolate: Option<u32>,
}

/// X1〜X8 の状態。
struct Explicit {
    /// 段落の段の上に積んだもの。段は必ず 1 以上ずつ深くなるので、[`MAX_DEPTH`] 個を超えない
    stack: [Status; MAX_DEPTH as usize],
    depth: usize,
    paragraph: Status,
    /// 深さの上限を超えた囲みと埋め込みの数、積み上げの中の囲みの数
    lost_isolates: u32,
    lost_embeddings: u32,
    isolates: u32,
}

impl Explicit {
    fn new(paragraph: u8) -> Explicit {
        let paragraph = Status { level: paragraph, forced: false, isolate: None };
        let stack = [paragraph; MAX_DEPTH as usize];
        Explicit { stack, depth: 0, paragraph, lost_isolates: 0, lost_embeddings: 0, isolates: 0 }
    }

    fn top(&self) -> Status {
        self.depth.checked_sub(1).and_then(|k| self.stack.get(k)).copied().unwrap_or(self.paragraph)
    }

    /// 1 つ深い、向きの合う段を積む。上限を超えるか、超えたものの中なら積まずに偽。
    fn push(&mut self, rtl: bool, forced: bool, isolate: Option<u32>) -> bool {
        let level = self.top().level.saturating_add(1);
        let level = if is_rtl(level) == rtl { level } else { level.saturating_add(1) };
        if level > MAX_DEPTH || self.lost_isolates != 0 || self.lost_embeddings != 0 {
            return false;
        }
        let Some(slot) = self.stack.get_mut(self.depth) else { return false };
        *slot = Status { level, forced, isolate };
        self.depth = self.depth.saturating_add(1);
        true
    }

    /// 埋め込みと上書きの始め（X2〜X5）。
    fn embed(&mut self, rtl: bool, forced: bool) {
        if !self.push(rtl, forced, None) && self.lost_isolates == 0 {
            self.lost_embeddings = self.lost_embeddings.saturating_add(1);
        }
    }

    /// その終わり（X7）。
    fn end_embedding(&mut self) {
        if self.lost_isolates != 0 {
            return;
        }
        if self.lost_embeddings != 0 {
            self.lost_embeddings = self.lost_embeddings.saturating_sub(1);
        } else if self.top().isolate.is_none() {
            self.depth = self.depth.saturating_sub(1);
        }
    }

    /// 囲みの始め（X5a・X5b。始めの字の段は、積む前の段）。`run` は始めの字のある区切り。
    fn isolate(&mut self, rtl: bool, run: u32) {
        if self.push(rtl, false, Some(run)) {
            self.isolates = self.isolates.saturating_add(1);
        } else {
            self.lost_isolates = self.lost_isolates.saturating_add(1);
        }
    }

    /// その終わり（X6a）。積んだ囲みを閉じたら、始めの字のある区切りの番号。
    fn end_isolate(&mut self) -> Option<u32> {
        if self.lost_isolates != 0 {
            self.lost_isolates = self.lost_isolates.saturating_sub(1);
            return None;
        }
        self.isolates = self.isolates.checked_sub(1)?;
        self.lost_embeddings = 0;
        // 中で閉じていない埋め込みごと降ろす。降ろす数の和は、積んだ数を超えない
        while let Some(k) = self.depth.checked_sub(1) {
            let closed = self.top().isolate;
            self.depth = k;
            if closed.is_some() {
                return closed;
            }
        }
        None
    }

    /// 開いているものを全部閉じる（X8）。
    fn end_paragraph(&mut self) {
        (self.depth, self.lost_isolates, self.lost_embeddings, self.isolates) = (0, 0, 0, 0);
    }
}

/// 制御の字から段を決め、同じ段の区切りに分けて、囲みの始めと終わりをつなぐ（X1〜X8・BD13）。上書きされる字は `forced` を 1 にする。
fn explicit(
    budget: &Budget<'_>,
    class: &[Bidi],
    paragraph: u8,
    runs: &mut MVec<'_, LevelRun>,
    forced: &mut [u8],
) -> Result<(), Error> {
    let mut state = Explicit::new(paragraph);
    for ((at, &b), forced) in (0u32..).zip(class).zip(forced) {
        budget.spend(cost::BIDI_EXPLICIT)?;
        let mut from = None;
        match b {
            Bidi::Rle | Bidi::Lre => state.embed(b == Bidi::Rle, false),
            Bidi::Rlo | Bidi::Lro => state.embed(b == Bidi::Rlo, true),
            Bidi::Pdf => state.end_embedding(),
            Bidi::Pdi => from = state.end_isolate(),
            Bidi::B => state.end_paragraph(),
            _ => {}
        }
        if removed(b) {
            continue;
        }
        let top = state.top();
        *forced = u8::from(top.forced);
        let isolate = matches!(b, Bidi::Lri | Bidi::Rli);
        let end = at.saturating_add(1);
        match runs.last_mut() {
            Some(r) if r.level == top.level => (r.end, r.isolate) = (end, isolate),
            _ => runs.push(LevelRun { start: at, end, next: NONE, level: top.level, joined: false, isolate })?,
        }
        let here = u32::try_from(runs.len().saturating_sub(1)).unwrap_or(NONE);
        // 中に残る字があれば、始めと終わりは別の区切りになっている
        if let Some(from) = from.filter(|&f| f != here) {
            if let Some(r) = runs.get_mut(from as usize) {
                r.next = here;
            }
            if let Some(r) = runs.last_mut() {
                r.joined = true;
            }
        }
        if isolate {
            state.isolate(b == Bidi::Rli, here);
        }
    }
    Ok(())
}

/// 並び（isolating run sequence）の中の字。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SeqChar {
    /// 字の番号
    at: u32,
    /// 開く括弧なら、対の閉じる括弧の並びの中の番号（なければ [`NONE`]）
    pair: u32,
    /// いまの種類
    class: Bidi,
    mark: SeqMark,
    /// 対の括弧の中にある強い字（[`strong_bit`] の和）
    inside: u8,
}

impl Plain for SeqChar {}

/// 並びの中の字の、種類が変わったあとでも要る印。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeqMark {
    None,
    /// W1 の前に NSM だった字
    Nsm,
    Open,
    Close,
}

impl Plain for SeqMark {}

/// 区切り 1 つの残る字を、並びの後ろに足す。上書きされた字の種類は段の向き（X6）で、括弧でも結合の記号でもない（BD14・BD15）。
fn gather(
    budget: &Budget<'_>,
    text: &[char],
    class: &[Bidi],
    run: LevelRun,
    forced: &[u8],
    items: &mut MVec<'_, SeqChar>,
) -> Result<(), Error> {
    for at in run.start..run.end {
        budget.spend(cost::BIDI_GATHER)?;
        let i = at as usize;
        let (Some(&b), Some(&c), Some(&forced)) = (class.get(i), text.get(i), forced.get(i)) else { break };
        if removed(b) {
            continue;
        }
        let (class, mark) = if forced != 0 {
            (direction(run.level), SeqMark::None)
        } else {
            let mark = match b {
                Bidi::Nsm => SeqMark::Nsm,
                Bidi::On => match props(c).bracket() {
                    Some(true) => SeqMark::Open,
                    Some(false) => SeqMark::Close,
                    None => SeqMark::None,
                },
                _ => SeqMark::None,
            };
            (b, mark)
        };
        items.push(SeqChar { at, pair: NONE, class, mark, inside: 0 })?;
    }
    Ok(())
}

/// 結合の記号を前の字に合わせ（W1）、アラビア文字の後ろの数字を AN に（W2）、AL を R に（W3）する。
fn marks_and_arabic(budget: &Budget<'_>, items: &mut [SeqChar], sos: Bidi) -> Result<(), Error> {
    // 前の字（W1 のあと、W2 の前）の種類と、いちばん近い強い字
    let (mut prev, mut strong) = (sos, sos);
    for x in items {
        budget.spend(cost::BIDI_STEP)?;
        let c = match (x.class, prev) {
            (Bidi::Nsm, Bidi::Lri | Bidi::Rli | Bidi::Pdi) => Bidi::On,
            (Bidi::Nsm, _) => prev,
            (c, _) => c,
        };
        prev = c;
        if matches!(c, Bidi::L | Bidi::R | Bidi::Al) {
            strong = c;
        }
        x.class = match c {
            Bidi::Al => Bidi::R,
            Bidi::En if strong == Bidi::Al => Bidi::An,
            _ => c,
        };
    }
    Ok(())
}

/// 数字の間と前後の記号を数字か中立に（W4〜W6）、左から右の字の後ろの数字を L に（W7）する。
fn numbers(budget: &Budget<'_>, items: &mut [SeqChar], sos: Bidi) -> Result<(), Error> {
    // 前の字の種類（W4 のあと、W5 と W7 の前）と、いちばん近い強い字
    let (mut prev, mut strong) = (sos, sos);
    let mut i = 0usize;
    while let Some(x) = items.get(i) {
        budget.spend(cost::BIDI_STEP)?;
        let was = x.class;
        let mut end = i.saturating_add(1);
        let mut next = items.get(end).map(|x| x.class);
        let c = match was {
            Bidi::L | Bidi::R => {
                strong = was;
                was
            }
            Bidi::Es | Bidi::Cs => match (was, prev, next) {
                (_, Bidi::En, Some(Bidi::En)) => Bidi::En,
                (Bidi::Cs, Bidi::An, Some(Bidi::An)) => Bidi::An,
                _ => Bidi::On,
            },
            Bidi::Et => {
                // 続く ET をまとめて決める
                while next == Some(Bidi::Et) {
                    budget.spend(cost::BIDI_STEP)?;
                    end = end.saturating_add(1);
                    next = items.get(end).map(|x| x.class);
                }
                if prev == Bidi::En || next == Some(Bidi::En) { Bidi::En } else { Bidi::On }
            }
            _ => was,
        };
        prev = if was == Bidi::Et { was } else { c };
        let c = if c == Bidi::En && strong == Bidi::L { Bidi::L } else { c };
        for x in items.get_mut(i..end).unwrap_or(&mut []) {
            budget.spend(cost::BIDI_STEP)?;
            x.class = c;
        }
        i = end;
    }
    Ok(())
}

/// 括弧の規則と中立の字の規則での向き（EN と AN は R とみる）。中立の字は `None`。
fn strength(c: Bidi) -> Option<Bidi> {
    match c {
        Bidi::L => Some(Bidi::L),
        Bidi::R | Bidi::En | Bidi::An => Some(Bidi::R),
        _ => None,
    }
}

/// [`SeqChar::inside`] の印。
fn strong_bit(c: Bidi) -> u8 {
    match strength(c) {
        None => 0,
        Some(Bidi::L) => 1,
        Some(_) => 2,
    }
}

/// 閉じる括弧の、正準に同じもの（U+232A と U+3009 だけ。`gen-unicode` が確かめる）を 1 つにする。
fn same_bracket(c: char) -> char {
    if c == '\u{232a}' { '\u{3009}' } else { c }
}

/// 閉じるのを待つ開く括弧。
#[derive(Clone, Copy)]
struct Waiting {
    /// 閉じる括弧
    close: char,
    /// 並びの中の番号
    at: usize,
    /// 後ろにある強い字
    inside: u8,
}

/// 括弧の対（BD16）を見つけ、開く括弧に相手の番号と、中の強い字の印を付ける。入れ子が [`MAX_BRACKETS`] を超えたら偽（対を 1 つも
/// 使わない）。
fn pairs(budget: &Budget<'_>, text: &[char], items: &mut [SeqChar]) -> Result<bool, Error> {
    let mut stack = [Waiting { close: '\0', at: 0, inside: 0 }; MAX_BRACKETS];
    let mut depth = 0usize;
    for i in 0..items.len() {
        budget.spend(cost::BIDI_STEP)?;
        let Some(&x) = items.get(i) else { break };
        let c = text.get(x.at as usize).copied().unwrap_or('\0');
        match x.mark {
            SeqMark::Open => {
                budget.spend(cost::UNICODE_MIRROR)?;
                let Some(slot) = stack.get_mut(depth) else { return Ok(false) };
                *slot = Waiting { close: same_bracket(mirror(c).unwrap_or(c)), at: i, inside: 0 };
                depth = depth.saturating_add(1);
            }
            SeqMark::Close => {
                budget.spend(depth as u64)?;
                let c = same_bracket(c);
                let waiting = stack.get(..depth).unwrap_or(&[]);
                let Some(k) = waiting.iter().rposition(|w| w.close == c) else { continue };
                // 間の開く括弧は対を持たない。中の強い字は、外の括弧の中でもある
                let inside = waiting.get(k..).unwrap_or(&[]).iter().fold(0, |b, w| b | w.inside);
                if let Some(open) = waiting.get(k).and_then(|w| items.get_mut(w.at)) {
                    open.pair = u32::try_from(i).unwrap_or(NONE);
                    open.inside = inside;
                }
                depth = k;
                if let Some(outer) = k.checked_sub(1).and_then(|k| stack.get_mut(k)) {
                    outer.inside |= inside;
                }
            }
            SeqMark::None | SeqMark::Nsm => {
                if let Some(top) = depth.checked_sub(1).and_then(|k| stack.get_mut(k)) {
                    top.inside |= strong_bit(x.class);
                }
            }
        }
    }
    Ok(true)
}

/// 括弧の向き（N0。`paired` のときだけ）と中立の字の向き（N1・N2）を決めて、字ごとの段（I1・I2）を `out` に書く。
///
/// N0 は開く括弧の順に見るので、対の向きを決めるときには、前の括弧の向きは決まっている。中立の字は、次の強い字が来たときに決める。
fn neutrals(
    budget: &Budget<'_>,
    items: &mut [SeqChar],
    (sos, eos): (Bidi, Bidi),
    level: u8,
    paired: bool,
    out: &mut [u8],
) -> Result<(), Error> {
    let own = direction(level);
    // いちばん近い強い字の向き・まだ決めていない中立の字の始め・直前が N0 で決まった括弧ならその向き
    let (mut before, mut waiting, mut bracket) = (sos, 0usize, None);
    for i in 0..=items.len() {
        budget.spend(cost::BIDI_STEP)?;
        let class = match items.get(i).copied() {
            None => eos,
            Some(x) => {
                let mut c = x.class;
                if x.mark == SeqMark::Open && paired && x.inside != 0 {
                    // 中に段の向きの強い字があればその向き、反対の向きだけなら前の強い字の向き
                    c = if x.inside & strong_bit(own) != 0 { own } else { before };
                    if let Some(close) = items.get_mut(x.pair as usize) {
                        close.class = c;
                    }
                }
                bracket = match x.mark {
                    SeqMark::Open | SeqMark::Close => strength(c),
                    SeqMark::Nsm => bracket,
                    SeqMark::None => None,
                };
                // 決まった括弧に付く結合の記号も同じ向き
                if x.mark == SeqMark::Nsm { bracket.unwrap_or(c) } else { c }
            }
        };
        let Some(side) = strength(class) else { continue };
        // N1・N2
        let between = if side == before { side } else { own };
        // 中立の字はいくらでも続きうるので、書く分もここで払う（見て回る分とまとめて先に払うと、書き終えるまで中止の印を読まない）
        let end = i.saturating_add(1);
        for (k, x) in (waiting..).zip(items.get(waiting..end.min(items.len())).unwrap_or(&[])) {
            budget.spend(cost::BIDI_STEP)?;
            let class = if k == i { class } else { between };
            if let Some(out) = out.get_mut(x.at as usize) {
                *out = level.saturating_add(raise(level, class));
            }
        }
        (before, waiting) = (side, end);
    }
    Ok(())
}

/// 決まった種類で段をいくつ上げるか（I1・I2）。
fn raise(level: u8, class: Bidi) -> u8 {
    match (is_rtl(level), class) {
        (false, Bidi::L) | (true, Bidi::R) => 0,
        (false, Bidi::En | Bidi::An) => 2,
        _ => 1,
    }
}

/// 欄と段落の区切りと、その前か文の終わりに続く空白と囲みの字を段落の段に戻し（L1。種類はもとのもの）、取り除いた字の段を決める。
fn finish(budget: &Budget<'_>, class: &[Bidi], paragraph: u8, out: &mut [u8]) -> Result<(), Error> {
    // 後ろの残る字の段（終わりには、初めの残る字の段になる）
    let (mut reset, mut near) = (true, paragraph);
    for (&b, level) in class.iter().zip(&mut *out).rev() {
        budget.spend(cost::BIDI_STEP)?;
        if removed(b) {
            continue;
        }
        reset = match b {
            Bidi::B | Bidi::S => true,
            Bidi::Ws | Bidi::Lri | Bidi::Rli | Bidi::Pdi => reset,
            _ => false,
        };
        if reset {
            *level = paragraph;
        }
        near = *level;
    }
    for (&b, level) in class.iter().zip(out) {
        budget.spend(cost::BIDI_STEP)?;
        if removed(b) {
            *level = near;
        } else {
            near = *level;
        }
    }
    Ok(())
}

/// 段の決まった、見た目の順でつながった字。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct LevelGroup {
    first: u32,
    last: u32,
    level: u8,
}

impl Plain for LevelGroup {}

/// 1 行の段の並びから、見た目の順（左から並べる番号）を `out` に書く（L2。前の中身は捨てる）。字の並びでなくても、字のまとまりや字形の
/// 並びの段でもよい。手間と確保は [`cost::bidi_order`]。
///
/// 囲みの始めと終わりの字は、並びに入れたまま渡し、順ができてから落とす：先に落とすと、隣り合う 2 つの囲みの中身が 1 つの並びにつながって、
/// 順が入れ替わる。X9 で取り除く字は、先に落としても順は変わらない。
///
/// 段ごとに裏返す代わりに、積み上げで 1 度だけなめる：ある段以上の続く固まりは、その段の字と、それより深い固まりが、偶数の段なら左から、
/// 奇数の段なら右から並んだもの。積み上げには、まだ続くかもしれない固まりを、浅い段から順に置く。
pub(crate) fn visual_order(budget: &Budget<'_>, levels: &[u8], out: &mut MVec<'_, u32>) -> Result<(), Error> {
    if levels.len() >= NONE as usize {
        return Err(budget.too_large());
    }
    budget.spend(cost::OP_STEP)?;
    // 使い回す `out` の伸びも見積もりに収まるように、ほかより先に取る
    out.clear();
    out.resize_to(levels.len(), NONE)?;
    // 見た目の順で次の番号
    let mut next: MVec<'_, u32> = MVec::new(budget);
    next.resize_to(levels.len(), NONE)?;
    let next = next.as_mut_slice();
    let mut open: MVec<'_, LevelGroup> = MVec::new(budget);
    for (at, &level) in (0u32..).zip(levels) {
        budget.spend(cost::BIDI_ORDER)?;
        // 深い固まりは、ここで続きがなくなる：1 つ浅い固まりにつなぐか、浅い固まりがなければ、この段の固まりの始めになる
        while let Some(deep) = open.last().copied().filter(|g| g.level > level) {
            open.pop();
            match open.last_mut() {
                Some(g) if g.level >= level => *g = join(next, *g, deep),
                _ => open.push(LevelGroup { level, ..deep })?,
            }
        }
        let own = LevelGroup { first: at, last: at, level };
        match open.last_mut() {
            Some(g) if g.level == level => *g = join(next, *g, own),
            _ => open.push(own)?,
        }
    }
    while let Some(deep) = open.pop() {
        budget.spend(cost::BIDI_ORDER)?;
        match open.last_mut() {
            Some(g) => *g = join(next, *g, deep),
            None => {
                let mut at = deep.first;
                for slot in out.as_mut_slice() {
                    budget.spend(cost::BIDI_STEP)?;
                    *slot = at;
                    at = next.get(at as usize).copied().unwrap_or(NONE);
                }
            }
        }
    }
    Ok(())
}

/// 固まり `g` に、後ろに続く `x` を足す：`g` の段が偶数なら右に、奇数なら左に。
fn join(next: &mut [u32], g: LevelGroup, x: LevelGroup) -> LevelGroup {
    let (left, right) = if is_rtl(g.level) { (x, g) } else { (g, x) };
    if let Some(n) = next.get_mut(left.last as usize) {
        *n = right.first;
    }
    LevelGroup { first: left.first, last: right.last, level: g.level }
}
