//! 字のまとまりごとの書体の引き（[`FontSelector`]）：主な書体と、代わりの書体。
//!
//! 探す順は、`font-family` の並び → 字の言語の並び → いつもの代わりの並び → 集まりの順。まとまりの全部を持つ書体を探し、どこにも
//! なければ、基の字を持つ書体（記号はその書体の .notdef）、それもなければ主な書体（全部が .notdef）。
//!
//! - `font-family` の家では、CSS の照合（[`super::select`]）で選んだ 1 書体だけを見る。その書体が持たなければ、同じ家のほかの書体が
//!   持っていても、次の家へ進む（Chrome と同じ。ふつうの太さの文に、同じ家の極太の字が混ざらない）
//! - 代わりの並びと集まりの順では、その家の「まとまりを持つ書体」だけを相手に照合する
//!
//! 「まとまりを持つ」：
//!
//! - 見えない字（Default_Ignorable）・制御文字・行と段落の区切りの字は数えない（描かないので、これがないだけで書体を替えない）
//! - 字は、そのままか、正準に分解した形で持てばよい。並びの全部を合成した形（NFC）で持ってもよい（字形の列を作る側が、書体の持つ形に
//!   合わせて分解・合成する）
//! - 異体字セレクタ（U+FE00〜FE0D・U+E0100〜E01EF）の付いた字は、組を持つ書体を先に探す。なければ、ふつうの形で描く。絵文字の
//!   表示の指定（U+FE0E・U+FE0F）は見ない
//! - 私用の字のあるまとまりは、集まりの順では探さない
//! - どの字にも箱を返す書体（`LastResort`）は、`font-family` で名指ししたときだけ使う
//!
//! 覚え：1 度探した答えは、答えを決めるものだけを鍵にして残す（文字の大きさは鍵に入らない）。覚えは勘定にも入る（同じ鍵は 1 度だけ
//! 払う）ので、同じ順で聞けば、手間も答えも同じになる。答えは覚えの有無に依らない。

use core::cmp::Ordering;

use super::cmap::Variant;
use super::select::{FaceStyle, Hit, NONE, Place, Want, best, face_style};
use super::set::FontSet;
use super::spec::{CjkLang, Families, FontSpec};
use super::{FaceNo, basic::FaceRecord};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain, SortedMap, lower_bound_try, stable_sort};
use crate::unicode::norm::{MAX_DECOMPOSED, decompose_step, nfc};
use crate::unicode::{Category, props};

/// 呼び手の代わりの書体の並び（`StyleDefaults` の `fallback` と、言語ごとの 4 本）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fallbacks<'a> {
    /// いつもの並び
    pub(crate) usual: Families<'a>,
    /// 言語ごとの並び（[`CjkLang`] の順）
    pub(crate) by_language: [Families<'a>; 4],
}

/// 書体の指定 1 つを解いたもの（[`FontSelector::font`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Font {
    /// 主な書体：`font-family` の並びで最初に当たる家の書体（なければ、代わりの並び、集まりの順）
    pub(crate) main: FaceNo,
    pub(crate) want: Want,
    language: Option<CjkLang>,
    /// 解いた `font-family` の並びの番号
    list: u32,
}

/// まとまり 1 つの答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pick {
    pub(crate) face: FaceNo,
    pub(crate) missing: Missing,
}

/// 選んだ書体に、まとまりの何が足りないか（足りない字は、選んだ書体の .notdef で描き、報告に載せる）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    /// 全部ある
    Nothing,
    /// 基の字だけがある（記号のどれかがない）
    Marks,
    /// 基の字がない（書体は主な書体）
    Base,
}

/// 探す回り：何を持つ書体を探すか。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Round {
    /// まとまりの全部と、異体字の組
    Variant,
    /// まとまりの全部
    Whole,
    /// 基の字だけ
    Base,
}

impl Plain for Round {}

impl Plain for CjkLang {}

/// 並びの中の始まりと数。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    at: u32,
    n: u32,
}

impl Plain for Span {}

impl Span {
    fn new(budget: &Budget<'_>, at: usize, end: usize) -> Result<Span, Error> {
        let number = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        Ok(Span { at: number(at)?, n: number(end.saturating_sub(at))? })
    }

    fn of<T>(self, all: &[T]) -> &[T] {
        let (Ok(at), Ok(n)) = (usize::try_from(self.at), usize::try_from(self.n)) else { return &[] };
        at.checked_add(n).and_then(|end| all.get(at..end)).unwrap_or(&[])
    }
}

/// 中身の同じ並びに、同じ番号を付ける表（番号は初めて見た順）。
struct Interner<'b, T: Plain + Ord> {
    data: MVec<'b, T>,
    spans: MVec<'b, Span>,
    /// 番号を、長さ・中身の順に並べたもの
    order: MVec<'b, u32>,
}

/// 1 度に比べる要素の数。
const COMPARE_CHUNK: usize = 1 << 12;

impl<'b, T: Plain + Ord> Interner<'b, T> {
    fn new(budget: &'b Budget<'b>) -> Interner<'b, T> {
        Interner { data: MVec::new(budget), spans: MVec::new(budget), order: MVec::new(budget) }
    }

    /// `key` の番号と、初めて見たか。
    fn number(&mut self, key: &[T]) -> Result<(u32, bool), Error> {
        let budget = self.data.budget();
        let (data, spans) = (self.data.as_slice(), self.spans.as_slice());
        let compare = |no: u32| {
            let s = usize::try_from(no).ok().and_then(|k| spans.get(k)).map_or(&[][..], |s| s.of(data));
            compare_slices(budget, s, key)
        };
        let k = lower_bound_try(budget, self.order.as_slice(), |&no| Ok(compare(no)?.is_lt()))?;
        if let Some(&no) = self.order.get(k)
            && compare(no)?.is_eq()
        {
            return Ok((no, false));
        }
        let no = u32::try_from(self.spans.len()).map_err(|_| budget.too_large())?;
        let at = self.data.len();
        self.data.append_slice(key)?;
        self.spans.push(Span::new(budget, at, self.data.len())?)?;
        self.order.insert(k, no)?;
        Ok((no, true))
    }
}

/// 長さ、中身の順に比べる（塊ごとに、比べる前に払う）。
fn compare_slices<T: Plain + Ord>(budget: &Budget<'_>, a: &[T], b: &[T]) -> Result<Ordering, Error> {
    budget.spend(1)?;
    let by_length = a.len().cmp(&b.len());
    if by_length.is_ne() {
        return Ok(by_length);
    }
    let mut k = 0usize;
    while k < a.len() {
        let end = k.saturating_add(COMPARE_CHUNK).min(a.len());
        budget.spend(end.saturating_sub(k) as u64)?;
        let o = a.get(k..end).unwrap_or(&[]).cmp(b.get(k..end).unwrap_or(&[]));
        if o.is_ne() {
            return Ok(o);
        }
        k = end;
    }
    Ok(Ordering::Equal)
}

/// 書体が持つべき字 1 つと、正準に 1 段ずつ分解した形。`heads[0]` がその字で、`heads[k + 1]` と `tails[k]` は `heads[k]` を 1 段分けた
/// もの（後ろの字がなければ [`NONE`]）。`heads[k]` を持てば、`tails` の前の `k` 個も持てばよい。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Need {
    heads: [u32; MAX_DECOMPOSED],
    tails: [u32; MAX_DECOMPOSED],
}

impl Plain for Need {}

impl Need {
    /// 手間は [`cost::UNICODE_DECOMPOSE`] を呼び手が払う。
    fn of(c: char) -> Need {
        let mut need = Need { heads: [NONE; MAX_DECOMPOSED], tails: [NONE; MAX_DECOMPOSED] };
        let mut head = Some(c);
        let mut tail = None;
        // 段の数は、字の数の上限より少ない（試験が全部の字で確かめる）。`tails` は 1 つずらして置く
        for (h, t) in need.heads.iter_mut().zip(core::iter::once(None).chain(need.tails.iter_mut().map(Some))) {
            let Some(c) = head else { break };
            *h = c.into();
            if let Some(t) = t {
                *t = tail.map_or(NONE, u32::from);
            }
            (head, tail) = match decompose_step(c) {
                Some((a, b)) => (Some(a), b),
                None => (None, None),
            };
        }
        need
    }

    /// `has` が真の字だけで書けるか。
    fn met(&self, mut has: impl FnMut(char) -> Result<bool, Error>) -> Result<bool, Error> {
        let mut held = |c: u32| char::from_u32(c).map_or(Ok(false), &mut has);
        for (&head, &tail) in self.heads.iter().zip(&self.tails) {
            if head == NONE {
                return Ok(false);
            }
            if held(head)? {
                return Ok(true);
            }
            if tail != NONE && !held(tail)? {
                return Ok(false);
            }
        }
        Ok(false)
    }
}

/// まとまり 1 つの、探すのに要るもの。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClusterRow {
    /// 要る字（別々のもの。空なら、どの書体でもよい）と、合成した形（NFC）で要る字（空なら、同じ形なので見ない）
    whole: Span,
    joined: Span,
    /// 基の字
    base: Need,
    /// 異体字の組（字とセレクタ。ないなら [`NONE`]）
    pair: [u32; 2],
    /// 私用の字があるか・基の字が私用の字か
    private: bool,
    private_base: bool,
    pad: [u8; 2],
}

impl Plain for ClusterRow {}

/// 私用の字か。
fn is_private(c: char) -> bool {
    matches!(u32::from(c), 0xe000..=0xf8ff | 0xf_0000..=0xf_fffd | 0x10_0000..=0x10_fffd)
}

/// 異体字の組を見るセレクタか（絵文字の表示の指定 U+FE0E・U+FE0F は見ない）。
fn is_selector(c: char) -> bool {
    matches!(u32::from(c), 0xfe00..=0xfe0d | 0xe_0100..=0xe_01ef)
}

/// `font-family` の並びの答えの鍵。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct OwnKey {
    cluster: u32,
    list: u32,
    want: Want,
    round: Round,
    pad: [u8; 3],
}

impl Plain for OwnKey {}

/// 代わりの並び（言語の並びと、いつもの並び）の答えの鍵。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct NearKey {
    cluster: u32,
    round: Round,
    language: u8,
    /// PostScript の名前の当たりを、そのまま使うかを決めるもの（太字・斜体・狭い・広い）
    asks: u8,
    pad: u8,
}

impl Plain for NearKey {}

/// 見つかった組。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Found {
    place: Place,
    /// `font-family` の並びでない所（代わりの並び・集まりの順）で見つけたか（どの字にも箱を返す書体を使わない）
    substitute: bool,
    pad: [u8; 3],
}

impl Plain for Found {}

/// 覚えに置く答え（`there` が偽なら、ない）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Near {
    found: Found,
    there: bool,
    pad: [u8; 3],
}

impl Plain for Near {}

/// 集まりの順の答えの鍵。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FarKey {
    cluster: u32,
    round: Round,
    pad: [u8; 3],
}

impl Plain for FarKey {}

/// 家の中の照合の鍵（主な書体を選ぶときは、まとまりを見ないので `cluster` が [`NONE`]）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MatchKey {
    cluster: u32,
    found: Found,
    want: Want,
    round: Round,
    pad: [u8; 3],
}

impl Plain for MatchKey {}

/// いつもの代わりの並びの番号（言語ごとの 4 本は、その前の 0〜3）。
const USUAL: usize = 4;

/// 1 つの文書の、書体の引き。集まりと代わりの並びを借り、探した答えを覚える。誤りを返したら、そのあとは使わない（覚えが途中まで
/// しかない）。
pub(crate) struct FontSelector<'a, 'b> {
    set: &'a FontSet,
    budget: &'b Budget<'b>,
    /// 言語ごとの 4 本と、いつもの並び
    fallbacks: [Families<'a>; 5],
    /// `fallbacks` を解いた並びの番号（まだなら [`NONE`]）
    resolved: [u32; 5],
    /// 集まりの順で最初の、代わりに使える書体の家（まだなら `None`）
    first: Option<Place>,
    /// 名前の並び（名前ごとに、長さの 4 バイトを前に付けてつないだもの）
    names: Interner<'b, u8>,
    /// 名前の並びの番号ごとの、当たりの範囲
    lists: MVec<'b, Span>,
    hits: MVec<'b, Hit>,
    clusters: Interner<'b, char>,
    rows: MVec<'b, ClusterRow>,
    needs: MVec<'b, Need>,
    /// 値は書体の番号（なければ [`NONE`]。`far`・`matched` も）
    own: SortedMap<'b, OwnKey, u32>,
    near: SortedMap<'b, NearKey, Near>,
    far: SortedMap<'b, FarKey, u32>,
    matched: SortedMap<'b, MatchKey, u32>,
}

impl<'a, 'b> FontSelector<'a, 'b> {
    pub(crate) fn new(budget: &'b Budget<'b>, set: &'a FontSet, fallbacks: Fallbacks<'a>) -> FontSelector<'a, 'b> {
        let [ja, hans, hant, ko] = fallbacks.by_language;
        FontSelector {
            set,
            budget,
            fallbacks: [ja, hans, hant, ko, fallbacks.usual],
            resolved: [NONE; 5],
            first: None,
            names: Interner::new(budget),
            lists: MVec::new(budget),
            hits: MVec::new(budget),
            clusters: Interner::new(budget),
            rows: MVec::new(budget),
            needs: MVec::new(budget),
            own: SortedMap::new(budget),
            near: SortedMap::new(budget),
            far: SortedMap::new(budget),
            matched: SortedMap::new(budget),
        }
    }

    /// 書体の指定を解く。集まりが空なら、主な書体は 0 番（ない番号。文字のある文書は、その前に断る）。
    pub(crate) fn font(&mut self, spec: &FontSpec<'_>) -> Result<Font, Error> {
        let (want, language) = (Want::of(spec), spec.language);
        let list = self.list(spec.families)?;
        let found = self.main_place(list, language, &want)?;
        let main = self.matching(NONE, Round::Whole, found, &want)?.unwrap_or(FaceNo(0));
        Ok(Font { main, want, language, list })
    }

    /// 書体が、指定に対してどうなるか（太さ・太字の書体か・斜体の書体か）。
    pub(crate) fn style(&self, face: FaceNo, font: &Font) -> Option<FaceStyle> {
        self.set.record(face).map(|r| face_style(&r.metrics, &font.want))
    }

    /// 字のまとまり `cluster` を描く書体。
    pub(crate) fn pick(&mut self, font: &Font, cluster: &[char]) -> Result<Pick, Error> {
        // いちばん多い形：1 字だけのまとまりを、主な書体が持つ
        if let [c] = cluster
            && self.set.has(self.budget, font.main, *c)?
        {
            return Ok(Pick { face: font.main, missing: Missing::Nothing });
        }
        let (no, row) = self.cluster(cluster)?;
        if row.whole.n == 0 {
            return Ok(Pick { face: font.main, missing: Missing::Nothing });
        }
        if row.pair[0] != NONE
            && let Some(face) = self.search(font, no, &row, Round::Variant)?
        {
            return Ok(Pick { face, missing: Missing::Nothing });
        }
        if let Some(face) = self.search(font, no, &row, Round::Whole)? {
            return Ok(Pick { face, missing: Missing::Nothing });
        }
        // 要る字が 1 つなら、基の字で探しても同じ
        if row.whole.n > 1
            && let Some(face) = self.search(font, no, &row, Round::Base)?
        {
            return Ok(Pick { face, missing: Missing::Marks });
        }
        Ok(Pick { face: font.main, missing: Missing::Base })
    }

    /// 名前の並びを解いた番号（同じ並びは 1 度だけ解く）。同じ当たりは 1 度だけ残す。
    fn list(&mut self, families: Families<'_>) -> Result<u32, Error> {
        let budget = self.budget;
        let mut key: MVec<'b, u8> = MVec::new(budget);
        for i in 0..families.ends.len() {
            budget.spend(cost::OP_STEP)?;
            let name = families.get(i).unwrap_or(&[]);
            let len = u32::try_from(name.len()).map_err(|_| budget.too_large())?;
            key.append_slice(&len.to_le_bytes())?;
            key.append_slice(name)?;
        }
        let (no, new) = self.names.number(key.as_slice())?;
        if !new {
            return Ok(no);
        }
        let at = self.hits.len();
        let mut seen: SortedMap<'b, Hit, u8> = SortedMap::new(budget);
        for i in 0..families.ends.len() {
            let Some(name) = families.get(i) else { continue };
            if let Some(hit) = Hit::of(self.set, budget, name)?
                && seen.insert_first(hit, 0)?
            {
                self.hits.push(hit)?;
            }
        }
        self.lists.push(Span::new(budget, at, self.hits.len())?)?;
        Ok(no)
    }

    /// 並びの番号の、当たり。
    fn hits_of(&self, list: u32) -> Span {
        let none = Span { at: 0, n: 0 };
        usize::try_from(list).ok().and_then(|k| self.lists.get(k)).copied().unwrap_or(none)
    }

    /// 代わりの並び（言語の並び、いつもの並びの順）の、当たり。
    fn substitutes(&mut self, language: Option<CjkLang>) -> Result<[Span; 2], Error> {
        let mut out = [Span { at: 0, n: 0 }; 2];
        let which = [language.map(|l| l as usize), Some(USUAL)];
        for (slot, k) in out.iter_mut().zip(which) {
            let Some(k) = k else { continue };
            let Some((&families, &known)) = self.fallbacks.get(k).zip(self.resolved.get(k)) else { continue };
            let no = if known == NONE { self.list(families)? } else { known };
            if let Some(r) = self.resolved.get_mut(k) {
                *r = no;
            }
            *slot = self.hits_of(no);
        }
        Ok(out)
    }

    /// 主な書体を選ぶ組：`font-family` の並びの最初の当たり。なければ、代わりに使える書体のある、代わりの並びの最初の当たり。それも
    /// なければ、集まりの順で最初の、代わりに使える書体の家。
    fn main_place(&mut self, list: u32, language: Option<CjkLang>, want: &Want) -> Result<Found, Error> {
        if let Some(hit) = self.hits_of(list).of(self.hits.as_slice()).first() {
            return Ok(Found { place: hit.place(self.set, want), substitute: false, pad: [0; 3] });
        }
        for span in self.substitutes(language)? {
            for hit in span.of(self.hits.as_slice()) {
                let place = hit.place(self.set, want);
                for (_, r) in place.faces(self.set) {
                    self.budget.spend(cost::TRY_FACE)?;
                    if usable(r) {
                        return Ok(Found { place, substitute: true, pad: [0; 3] });
                    }
                }
            }
        }
        let place = match self.first {
            Some(place) => place,
            None => {
                let mut place = Place::NONE;
                for (k, _) in (0u32..).zip(self.set.faces()) {
                    self.budget.spend(cost::TRY_FACE)?;
                    if self.set.record(FaceNo(k)).is_some_and(usable) {
                        place = Place::family(self.set, FaceNo(k));
                        break;
                    }
                }
                self.first = Some(place);
                place
            }
        };
        Ok(Found { place, substitute: true, pad: [0; 3] })
    }

    /// 家の中の照合（まとまりを見るときは、`round` のものを持つ書体だけが相手）。
    fn matching(&mut self, cluster: u32, round: Round, found: Found, want: &Want) -> Result<Option<FaceNo>, Error> {
        let key = MatchKey { cluster, found, want: *want, round, pad: [0; 3] };
        let known = |no: u32| (no != NONE).then_some(FaceNo(no));
        if let Some(&no) = self.matched.get(&key)? {
            return Ok(known(no));
        }
        let row = usize::try_from(cluster).ok().and_then(|k| self.rows.get(k)).copied();
        let face = best(self.set, self.budget, found.place, want, |no, r| {
            if found.substitute && !usable(r) {
                return Ok(false);
            }
            row.map_or(Ok(true), |row| self.holds(no, r, &row, round))
        })?;
        self.matched.insert_first(key, face.map_or(NONE, |f| f.0))?;
        Ok(face)
    }

    /// `round` のものを持つ書体を、並びの順に探す。
    fn search(&mut self, font: &Font, no: u32, row: &ClusterRow, round: Round) -> Result<Option<FaceNo>, Error> {
        if let Some(face) = self.search_own(font, no, row, round)? {
            return Ok(Some(face));
        }
        let found = match self.search_near(font, no, row, round)? {
            Some(found) => found,
            None => {
                // 主な書体を集まりの順から取ったとき（`font-family` と代わりの並びの主な書体は、上で見ている）
                if let Some(r) = self.set.record(font.main)
                    && self.holds(font.main, r, row, round)?
                {
                    return Ok(Some(font.main));
                }
                let private = if round == Round::Base { row.private_base } else { row.private };
                let far = if private { None } else { self.search_far(no, row, round)? };
                let Some(face) = far else { return Ok(None) };
                Found { place: Place::family(self.set, face), substitute: true, pad: [0; 3] }
            }
        };
        self.matching(no, round, found, &font.want)
    }

    /// `font-family` の並び：家ごとに、照合で選んだ 1 書体だけを見る。
    fn search_own(&mut self, font: &Font, no: u32, row: &ClusterRow, round: Round) -> Result<Option<FaceNo>, Error> {
        let key = OwnKey { cluster: no, list: font.list, want: font.want, round, pad: [0; 3] };
        if let Some(&face) = self.own.get(&key)? {
            return Ok((face != NONE).then_some(FaceNo(face)));
        }
        let mut answer = None;
        let span = self.hits_of(font.list);
        for k in 0..span.of(self.hits.as_slice()).len() {
            let Some(hit) = span.of(self.hits.as_slice()).get(k).copied() else { break };
            let found = Found { place: hit.place(self.set, &font.want), substitute: false, pad: [0; 3] };
            let Some(face) = self.matching(NONE, Round::Whole, found, &font.want)? else { continue };
            self.budget.spend(cost::TRY_FACE)?;
            if let Some(r) = self.set.record(face)
                && self.holds(face, r, row, round)?
            {
                answer = Some(face);
                break;
            }
        }
        self.own.insert_first(key, answer.map_or(NONE, |f| f.0))?;
        Ok(answer)
    }

    /// 代わりの並び。
    fn search_near(&mut self, font: &Font, no: u32, row: &ClusterRow, round: Round) -> Result<Option<Found>, Error> {
        let key = NearKey {
            cluster: no,
            round,
            language: font.language.map_or(u8::MAX, |l| l as u8),
            asks: font.want.asks(),
            pad: 0,
        };
        if let Some(near) = self.near.get(&key)? {
            return Ok(near.there.then_some(near.found));
        }
        let mut answer = None;
        'lists: for span in self.substitutes(font.language)? {
            for hit in span.of(self.hits.as_slice()) {
                let place = hit.place(self.set, &font.want);
                for (face, r) in place.faces(self.set) {
                    self.budget.spend(cost::TRY_FACE)?;
                    if usable(r) && self.holds(face, r, row, round)? {
                        answer = Some(Found { place, substitute: true, pad: [0; 3] });
                        break 'lists;
                    }
                }
            }
        }
        let none = Found { place: Place::NONE, substitute: false, pad: [0; 3] };
        let near = Near { found: answer.unwrap_or(none), there: answer.is_some(), pad: [0; 3] };
        self.near.insert_first(key, near)?;
        Ok(answer)
    }

    /// 集まりの順。
    fn search_far(&mut self, no: u32, row: &ClusterRow, round: Round) -> Result<Option<FaceNo>, Error> {
        let key = FarKey { cluster: no, round, pad: [0; 3] };
        if let Some(&face) = self.far.get(&key)? {
            return Ok((face != NONE).then_some(FaceNo(face)));
        }
        let mut found = None;
        for (k, _) in (0u32..).zip(self.set.faces()) {
            self.budget.spend(cost::TRY_FACE)?;
            let face = FaceNo(k);
            if let Some(r) = self.set.record(face)
                && usable(r)
                && self.holds(face, r, row, round)?
            {
                found = Some(face);
                break;
            }
        }
        self.far.insert_first(key, found.map_or(NONE, |f| f.0))?;
        Ok(found)
    }

    /// 書体が `round` のものを持つか。
    fn holds(&self, no: FaceNo, r: &FaceRecord, row: &ClusterRow, round: Round) -> Result<bool, Error> {
        let budget = self.budget;
        let has = |c: char| self.set.has(budget, no, c);
        if round == Round::Base {
            return row.base.met(has);
        }
        if round == Round::Variant {
            let [c, selector] = row.pair.map(char::from_u32);
            let (Some(c), Some(selector), Some(face)) = (c, selector, self.set.face(no)) else { return Ok(false) };
            if !r.cmap.has_variants() || face.variant(budget, c, selector)? == Variant::None {
                return Ok(false);
            }
        }
        let all = |span: Span| {
            for need in span.of(self.needs.as_slice()) {
                if !need.met(has)? {
                    return Ok::<bool, Error>(false);
                }
            }
            Ok(true)
        };
        Ok(all(row.whole)? || row.joined.n != 0 && all(row.joined)?)
    }

    /// まとまりの番号と、探すのに要るもの（同じまとまりは 1 度だけ調べる）。
    fn cluster(&mut self, chars: &[char]) -> Result<(u32, ClusterRow), Error> {
        let (no, new) = self.clusters.number(chars)?;
        if !new && let Some(&row) = usize::try_from(no).ok().and_then(|k| self.rows.get(k)) {
            return Ok((no, row));
        }
        let budget = self.budget;
        let mut counted: MVec<'b, char> = MVec::new(budget);
        let (mut base, mut pair, mut before) = (None, None, None);
        let mut private = false;
        for &c in chars {
            budget.spend(cost::UNICODE_PROPS.saturating_add(cost::OP_STEP))?;
            let p = props(c);
            if pair.is_none() && is_selector(c) {
                pair = before.map(|b: char| [b.into(), c.into()]);
            }
            before = Some(c);
            if p.ignorable() || matches!(p.category(), Category::Cc | Category::Zl | Category::Zp) {
                continue;
            }
            private |= is_private(c);
            if base.is_none() && !p.category().is_mark() {
                base = Some(c);
            }
            counted.push(c)?;
        }
        // 記号だけなら、最初の字
        let base = base.or(counted.get(0).copied());
        budget.spend(cost::UNICODE_DECOMPOSE)?;
        // 合成した形は、並べ替える前の並びから作る
        let mut composed: MVec<'b, char> = MVec::new(budget);
        if counted.len() > 1 {
            nfc(budget, counted.as_slice().iter().copied(), &mut composed)?;
        }
        let whole = self.distinct(&mut counted)?;
        let end = self.needs.len();
        let mut joined = self.distinct(&mut composed)?;
        if whole.of(self.needs.as_slice()) == joined.of(self.needs.as_slice()) {
            joined.n = 0;
            self.needs.truncate(end);
        }
        let row = ClusterRow {
            whole,
            joined,
            base: Need::of(base.unwrap_or('\0')),
            pair: pair.unwrap_or([NONE; 2]),
            private,
            private_base: base.is_some_and(is_private),
            pad: [0; 2],
        };
        self.rows.push(row)?;
        Ok((no, row))
    }

    /// `chars` の別々の字を、要る字として並びに足す（`chars` は並べ替える）。
    fn distinct(&mut self, chars: &mut MVec<'b, char>) -> Result<Span, Error> {
        let budget = self.budget;
        stable_sort(budget, chars.as_mut_slice(), |a, b| a < b)?;
        let at = self.needs.len();
        let mut last = None;
        for &c in chars.as_slice() {
            budget.spend(cost::OP_STEP)?;
            if last == Some(c) {
                continue;
            }
            last = Some(c);
            budget.spend(cost::UNICODE_DECOMPOSE)?;
            self.needs.push(Need::of(c))?;
        }
        Span::new(budget, at, self.needs.len())
    }
}

/// 代わりに使える書体か（字を 1 つも持たない書体と、どの字にも箱を返す書体は使わない）。
fn usable(r: &FaceRecord) -> bool {
    r.ranges != 0 && !r.cmap.last_resort
}

#[cfg(test)]
mod tests;
