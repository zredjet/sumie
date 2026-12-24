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
//! - 幅の違う空白とハイフン（[`stand_ins`] の 16 字）は、元の字（U+0020・U+002D・U+2010）を持てばよい。その書体の空白や `-` で描く
//! - 異体字セレクタ（U+FE00〜FE0D・U+E0100〜E01EF）の付いた字は、組を持つ書体を先に探す（見るのは、まとまりの最初の 1 組）。なければ、
//!   ふつうの形で描く。絵文字の表示の指定（U+FE0E・U+FE0F）は見ない
//! - 絵の表（`sbix`）を持つ書体は、2 字以上（合成して 1 字になるものは 1 字とみる）のまとまりを持たない。字ごとには輪郭があっても、
//!   組むと絵だけの字形 1 つになり（キーキャップの「1」＋ U+20E3）、何も描けない。国旗（地域の印だけのまとまり）は持つとみる：組む側が
//!   1 字ずつ組んで、国の 2 文字で描く
//! - 私用の字のあるまとまりは、集まりの順では探さない
//! - どの字にも箱を返す書体（`LastResort`）は、`font-family` で名指ししたときだけ使う
//!
//! 覚え：1 度探した答えは、答えを決めるものだけを鍵にして残す（文字の大きさは鍵に入らない）。覚えは勘定にも入る（同じ鍵は 1 度だけ
//! 払う）ので、同じ順で聞けば、手間も答えも同じになる。答えは覚えの有無に依らない。覚えは、ずらしの要らない木（[`Interner`]）で引く
//! （並べた配列に差し込むと、字の種類の数の 2 乗になる）。

use super::cmap::Variant;
use super::select::{FaceStyle, Hit, NONE, Place, Want, best, face_style};
use super::set::FontSet;
use super::spec::{CjkLang, Families, FontSpec};
use super::{FaceNo, basic::FaceRecord};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain, stable_sort};
use crate::unicode::norm::{MAX_DECOMPOSED, decompose_step, nfc};
use crate::unicode::{Category, Props, props};

/// 呼び手の代わりの書体の並び（`StyleDefaults` の `fallback` と、言語ごとの 4 本）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fallbacks<'a> {
    /// いつもの並び
    pub(crate) usual: Families<'a>,
    /// 言語ごとの並び（[`CjkLang`] の順）
    pub(crate) by_language: [Families<'a>; 4],
}

/// 解いた `font-family` の並びの番号（[`FontSelector::family_list`]）。中身の同じ並びは同じ番号で、番号は作った [`FontSelector`] の中だけで使う。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FamilyList(u32);

impl Plain for FamilyList {}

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
    /// 代わりの書体として選んだか（可変の軸を、CSS の数でなく名前つきの段の値にする。[`super::var::Variations::locate`] にそのまま渡す）。
    /// 真になるのは、代わりの並び（言語の並び・いつもの並び）と集まりの順で見つけた、主な書体でない書体だけ。`font-family` の並びから
    /// 選んだ書体と、主な書体（代わりの並びや集まりの順から取ったときも、字が足りずに .notdef で描くときも）は偽
    pub(crate) substitute: bool,
    pub(crate) missing: Missing,
}

/// 選んだ書体に、まとまりの何が足りないか（足りない字は、選んだ書体の .notdef で描き、報告に載せる）。`cmap` を引き直して決めないこと：
/// 絵の表を持つ書体が主な書体なら、足りないまとまり（キーキャップ）でも字形は引ける。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    /// 全部ある
    Nothing,
    /// 基の字はあるが、ほかのどれか（多くは記号。つないだ絵文字の 2 つ目からの字や、字母のことも）がない
    Marks,
    /// 基の字がない（書体は主な書体。数える字の全部が .notdef）
    Base,
}

/// 探す回り：何を持つ書体を探すか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Round {
    /// まとまりの全部と、異体字の組
    Variant,
    /// まとまりの全部
    Whole,
    /// 基の字だけ
    Base,
}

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

/// 中身の同じ並び（鍵）に、同じ番号を付ける表（番号は初めて見た順）。
///
/// 鍵を「長さ、中身」の 32 ビットの語の列とみて、2 つの鍵が初めて違うビットで分ける 2 進の木で引く。足すだけで、どこもずらさない。
/// 根から葉までの分かれ目は、番号の数とも、鍵のビットの数とも比べて小さい方までしかない。
pub(crate) struct Interner<'b, T: Plain> {
    data: MVec<'b, T>,
    spans: MVec<'b, Span>,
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
    fn side<T: Plain + Into<u32>>(&self, key: &[T]) -> usize {
        usize::from(word(key, self.word) & self.mask != 0)
    }

    fn slot<T: Plain + Into<u32>>(&mut self, key: &[T]) -> &mut u32 {
        let [zero, one] = &mut self.next;
        if word(key, self.word) & self.mask != 0 { one } else { zero }
    }
}

/// 鍵の `k` 番目の語（0 番目は長さ。終わりの後ろは 0）。
fn word<T: Plain + Into<u32>>(key: &[T], k: u32) -> u32 {
    match k.checked_sub(1) {
        None => u32::try_from(key.len()).unwrap_or(u32::MAX),
        Some(k) => usize::try_from(k).ok().and_then(|k| key.get(k)).map_or(0, |&x| x.into()),
    }
}

/// 2 つの鍵が初めて違う語とビット（塊ごとに、比べる前に払う）。
fn first_difference<T: Plain + Eq + Into<u32>>(
    budget: &Budget<'_>,
    a: &[T],
    b: &[T],
) -> Result<Option<(u32, u32)>, Error> {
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

impl<'b, T: Plain + Eq + Into<u32>> Interner<'b, T> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Interner<'b, T> {
        Interner { data: MVec::new(budget), spans: MVec::new(budget), forks: MVec::new(budget), root: LEAF }
    }

    fn fork(&self, at: u32) -> Option<&Fork> {
        usize::try_from(at).ok().and_then(|k| self.forks.get(k))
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
        self.spans.push(Span::new(budget, at, self.data.len())?)?;
        Ok((no, true))
    }
}

/// 覚え：鍵（語の並び。同じ覚えの中では同じ長さ）の答え。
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

/// 書体が持つべき字 1 つと、正準に 1 段ずつ分解した形。`heads[0]` がその字で、`heads[k + 1]` と `tails[k]` は `heads[k]` を 1 段分けた
/// もの（後ろの字がなければ [`NONE`]）。`heads[k]` を持てば、`tails` の前の `k` 個も持てばよい。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Need {
    heads: [u32; MAX_DECOMPOSED],
    tails: [u32; MAX_DECOMPOSED],
    /// 代わりに持てばよい字（[`stand_ins`]。ないなら [`NONE`]）
    like: [u32; 2],
}

impl Plain for Need {}

impl Need {
    /// 手間は [`cost::UNICODE_DECOMPOSE`] を呼び手が払う。
    fn of(c: char) -> Need {
        let mut need = Need { heads: [NONE; MAX_DECOMPOSED], tails: [NONE; MAX_DECOMPOSED], like: stand_ins(c) };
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
        for &c in self.like.iter().take_while(|&&c| c != NONE) {
            if held(c)? {
                return Ok(true);
            }
        }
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

/// 書体が持たなくても、その書体のほかの字の字形で描く字と、その元の字（Chrome と同じ。版に入る定数）：幅の違う空白は U+0020、
/// ハイフンは U+002D、改行しないハイフンは U+2010 か U+002D。字形と幅を作るのは、字形の列を作る側。
fn stand_ins(c: char) -> [u32; 2] {
    match c {
        '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' => [0x20, NONE],
        '\u{2010}' => [0x2d, NONE],
        '\u{2011}' => [0x2010, 0x2d],
        _ => [NONE; 2],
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
    /// 絵の表を持つ書体に任せないか：数える字が、合成した形（NFC）でも 2 つ以上あり（同じ字でも）、地域の印だけでない
    several: bool,
    pad: u8,
}

impl Plain for ClusterRow {}

/// 書体が持つかを見る字か（見えない字・制御文字・行と段落の区切りの字は描かないので、数えない）。見えない字でも、ハングルの埋め草 4 字と
/// 速記の制御 4 字は、Chrome 159 がふつうの字と同じに描くので、数える（正規化も、この答えに従う）。
pub(crate) fn counts(c: char, p: Props) -> bool {
    let drawn = matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}' | '\u{1bca0}'..='\u{1bca3}');
    (drawn || !p.ignorable()) && !matches!(p.category(), Category::Cc | Category::Zl | Category::Zp)
}

/// 私用の字か。
fn is_private(c: char) -> bool {
    matches!(u32::from(c), 0xe000..=0xf8ff | 0xf_0000..=0xf_fffd | 0x10_0000..=0x10_fffd)
}

/// 異体字の組を見るセレクタか（絵文字の表示の指定 U+FE0E・U+FE0F は見ない）。
fn is_selector(c: char) -> bool {
    matches!(u32::from(c), 0xfe00..=0xfe0d | 0xe_0100..=0xe_01ef)
}

/// 見つかった組。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// 書体の指定（並び・求める値・言語）ごとの、主な書体
    mains: Memo<'b, FaceNo>,
    clusters: Interner<'b, char>,
    rows: MVec<'b, ClusterRow>,
    needs: MVec<'b, Need>,
    /// `font-family` の並びの答え（書体の番号。なければ [`NONE`]。`far`・`matched` も）
    own: Memo<'b, u32>,
    /// 代わりの並び（言語の並びと、いつもの並び）の答え
    near: Memo<'b, Near>,
    /// 集まりの順の答え
    far: Memo<'b, u32>,
    /// 家の中の照合の答え
    matched: Memo<'b, u32>,
    /// [`FontSelector::pick_by`] の、`font-family` の並びの答え
    turned: Memo<'b, u32>,
    /// [`FontSelector::pick_by`] の、2 つのまとまりの両方を持つ代わりの書体
    both: Memo<'b, u32>,
    /// [`FontSelector::pick_listed`] の答え
    rest: Memo<'b, u32>,
    /// [`FontSelector::listed`] の答え
    listed: Memo<'b, u32>,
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
            mains: Memo::new(budget),
            clusters: Interner::new(budget),
            rows: MVec::new(budget),
            needs: MVec::new(budget),
            own: Memo::new(budget),
            near: Memo::new(budget),
            far: Memo::new(budget),
            matched: Memo::new(budget),
            turned: Memo::new(budget),
            both: Memo::new(budget),
            rest: Memo::new(budget),
            listed: Memo::new(budget),
        }
    }

    /// 書体の指定を解く。集まりが空なら、主な書体は 0 番（ない番号。文字のある文書は、その前に断る）。呼ぶたびに名前の並びを全部読むので、同じ
    /// 並びを何度も使うなら、[`FontSelector::family_list`] の番号を覚えて [`FontSelector::font_in`] を呼ぶ。
    pub(crate) fn font(&mut self, spec: &FontSpec<'_>) -> Result<Font, Error> {
        let list = self.list(spec.families)?;
        self.resolve(list, Want::of(spec), spec.language)
    }

    /// `font-family` の並びを解く。手間は名前の長さに比例する。
    pub(crate) fn family_list(&mut self, families: Families<'_>) -> Result<FamilyList, Error> {
        self.list(families).map(FamilyList)
    }

    /// 解いた並びから、書体の指定を解く。同じ指定は 1 度だけ解き、手間は名前の長さに依らない。
    pub(crate) fn font_in(
        &mut self,
        FamilyList(list): FamilyList,
        want: Want,
        language: Option<CjkLang>,
    ) -> Result<Font, Error> {
        let [weight, stretch, lean] = want.words();
        if let Some(main) = self.mains.get(&[list, language.map_or(NONE, |l| l as u32), weight, stretch, lean])? {
            return Ok(Font { main, want, language, list });
        }
        let font = self.resolve(list, want, language)?;
        self.mains.put(font.main)?;
        Ok(font)
    }

    fn resolve(&mut self, list: u32, want: Want, language: Option<CjkLang>) -> Result<Font, Error> {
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
        // いちばん多い形：1 字だけのまとまりを、主な書体が持つ（どの字にも箱を返す書体は、名指ししたかを下で見る）
        if let [c] = cluster
            && self.set.record(font.main).is_some_and(usable)
            && self.set.has(self.budget, font.main, *c)?
        {
            return Ok(Pick { face: font.main, substitute: false, missing: Missing::Nothing });
        }
        let (no, row) = self.cluster(cluster)?;
        if row.whole.n == 0 {
            return Ok(Pick { face: font.main, substitute: false, missing: Missing::Nothing });
        }
        if row.pair[0] != NONE
            && let Some((face, substitute)) = self.search(font, no, &row, Round::Variant)?
        {
            return Ok(Pick { face, substitute, missing: Missing::Nothing });
        }
        if let Some((face, substitute)) = self.search(font, no, &row, Round::Whole)? {
            return Ok(Pick { face, substitute, missing: Missing::Nothing });
        }
        // 要る字が 1 つなら、基の字で探しても同じ
        if row.whole.n > 1
            && let Some((face, substitute)) = self.search(font, no, &row, Round::Base)?
        {
            return Ok(Pick { face, substitute, missing: Missing::Marks });
        }
        Ok(Pick { face: font.main, substitute: false, missing: Missing::Base })
    }

    /// 書体によって見る字が違うまとまりを描く書体：`turns` が偽の書体は `plain`、真の書体は `cased` を持つかで選ぶ（小型の大文字。Chrome 159 は、
    /// 並びの書体を前から 1 つずつ、その書体の描き方で試す）。`tag` は `turns` の答えを決めるもの（`tag` と書体が同じなら、答えも同じ）。
    ///
    /// 代わりの書体は、`plain` で探す。見つけた書体の `turns` が真なら、`cased` も持つときだけ、それ。なければ `cased` で探し、`turns` が真のものだけを使う。
    /// 見つけた書体がどちらも使えなければ、`plain` と `cased` の両方を持つ書体（`turns` がどちらでも描ける）を探す。
    pub(crate) fn pick_by(
        &mut self,
        font: &Font,
        [plain, cased]: [&[char]; 2],
        tag: u32,
        mut turns: impl FnMut(FaceNo) -> Result<bool, Error>,
    ) -> Result<Pick, Error> {
        if let [c] = if turns(font.main)? { cased } else { plain }
            && self.set.record(font.main).is_some_and(usable)
            && self.set.has(self.budget, font.main, *c)?
        {
            return Ok(Pick { face: font.main, substitute: false, missing: Missing::Nothing });
        }
        let rows = [self.cluster(plain)?, self.cluster(cased)?];
        for (round, missing) in
            [(Round::Variant, Missing::Nothing), (Round::Whole, Missing::Nothing), (Round::Base, Missing::Marks)]
        {
            if let Some((face, substitute)) = self.search_by(font, &rows, round, tag, &mut turns)? {
                return Ok(Pick { face, substitute, missing });
            }
        }
        Ok(Pick { face: font.main, substitute: false, missing: Missing::Base })
    }

    /// `font-family` の並びの `from` 番目から `to` 番目の前までに当たった家で選ぶ書体のうち、まとまりの全部を持つ、最初のもの（主な書体が 0 番）。
    /// 求めるまとまりは、`turns` が偽の書体では `plain`、真の書体では `cased` で、`None` の書体は見ない。`tag` は `turns` の答えを決めるもの。
    /// まとまりの前の部分を描く書体が決まったあとの、残りの部分に使う。
    pub(crate) fn pick_listed(
        &mut self,
        font: &Font,
        [plain, cased]: [&[char]; 2],
        (from, to): (u32, u32),
        tag: [u32; 2],
        mut turns: impl FnMut(FaceNo) -> Result<Option<bool>, Error>,
    ) -> Result<Option<FaceNo>, Error> {
        let [plain, cased] = [self.cluster(plain)?, self.cluster(cased)?];
        let ([weight, stretch, lean], [a, b]) = (font.want.words(), tag);
        let key = [plain.0, cased.0, font.list, font.main.0, weight, stretch, lean, a, b, from, to];
        if let Some(face) = self.rest.get(&key)? {
            return Ok((face != NONE).then_some(FaceNo(face)));
        }
        let mut found = NONE;
        for (no, k) in (0u32..to).zip(0..self.listed_count(font)) {
            self.budget.spend(cost::OP_STEP)?;
            if no < from {
                continue;
            }
            let Some(face) = self.listed_face(font, k)? else { continue };
            let Some(turned) = turns(face)? else { continue };
            if let Some(r) = self.set.record(face)
                && self.holds(face, r, if turned { &cased.1 } else { &plain.1 }, Round::Whole)?
            {
                found = face.0;
                break;
            }
        }
        self.rest.put(found)?;
        Ok((found != NONE).then_some(FaceNo(found)))
    }

    /// [`FontSelector::pick_by`] の 1 回り（書体と、[`Pick::substitute`]）。
    fn search_by(
        &mut self,
        font: &Font,
        rows: &[(u32, ClusterRow); 2],
        round: Round,
        tag: u32,
        turns: &mut impl FnMut(FaceNo) -> Result<bool, Error>,
    ) -> Result<Option<(FaceNo, bool)>, Error> {
        // 組のないまとまりに 1 回り目はなく、要る字が 1 つなら、基の字で探しても同じ
        let asks = |row: &ClusterRow| match round {
            Round::Variant => row.pair[0] != NONE,
            Round::Whole => true,
            Round::Base => row.whole.n > 1,
        };
        let [plain, cased] = rows;
        if !asks(&plain.1) && !asks(&cased.1) {
            return Ok(None);
        }
        let ([weight, stretch, lean], main) = (font.want.words(), font.main.0);
        let key = [plain.0, cased.0, round as u32, font.list, main, weight, stretch, lean, tag];
        let own = match self.turned.get(&key)? {
            Some(face) => face,
            None => {
                let mut answer = NONE;
                for k in 0..self.listed_count(font) {
                    let Some(face) = self.listed_face(font, k)? else { continue };
                    let (_, row) = if turns(face)? { cased } else { plain };
                    if asks(row)
                        && let Some(r) = self.set.record(face)
                        && self.holds(face, r, row, round)?
                    {
                        answer = face.0;
                        break;
                    }
                }
                self.turned.put(answer)?;
                answer
            }
        };
        if own != NONE {
            return Ok(Some((FaceNo(own), false)));
        }
        // 並びの後ろだけを探す（主な書体は、上で見ている）
        let list = self.list(Families { names: &[], ends: &[] })?;
        let rest = Font { main: FaceNo(NONE), list, ..*font };
        let mut refused = false;
        for (turned, (no, row)) in [(false, plain), (true, cased)] {
            if asks(row)
                && let Some((face, _)) = self.search(&rest, *no, row, round)?
            {
                refused = true;
                let fits = match (turns(face)?, self.set.record(face)) {
                    (true, Some(r)) if !turned => asks(&cased.1) && self.holds(face, r, &cased.1, round)?,
                    (turns, _) => turns == turned,
                };
                if fits {
                    // 主な書体は上で見ているので、ここでは見つからないが、`search` と同じ式にそろえる
                    return Ok(Some((face, face != font.main)));
                }
            }
        }
        // どちらの字を持つ書体もなければ、両方を持つ書体もない
        let both = refused && asks(&plain.1) && asks(&cased.1);
        let found = if both { self.search_both(font, rows, round)? } else { None };
        Ok(found.map(|face| (face, face != font.main)))
    }

    /// 2 つのまとまりの両方を持つ書体を、代わりの並び、集まりの順に探す。
    fn search_both(
        &mut self,
        font: &Font,
        [plain, cased]: &[(u32, ClusterRow); 2],
        round: Round,
    ) -> Result<Option<FaceNo>, Error> {
        let ([weight, stretch, lean], language) = (font.want.words(), font.language.map_or(NONE, |l| l as u32));
        if let Some(face) = self.both.get(&[plain.0, cased.0, round as u32, language, weight, stretch, lean])? {
            return Ok((face != NONE).then_some(FaceNo(face)));
        }
        let holds = |s: &Self, face: FaceNo, r: &FaceRecord| {
            Ok::<bool, Error>(usable(r) && s.holds(face, r, &plain.1, round)? && s.holds(face, r, &cased.1, round)?)
        };
        let mut place = None;
        'lists: for span in self.substitutes(font.language)? {
            for hit in span.of(self.hits.as_slice()) {
                let family = hit.place(self.set, &font.want);
                for (face, r) in family.faces(self.set) {
                    self.budget.spend(cost::TRY_FACE)?;
                    if holds(self, face, r)? {
                        place = Some(family);
                        break 'lists;
                    }
                }
            }
        }
        let private = if round == Round::Base { plain.1.private_base } else { plain.1.private };
        if place.is_none() && !private {
            for (k, _) in (0u32..).zip(self.set.faces()) {
                self.budget.spend(cost::TRY_FACE)?;
                if let Some(r) = self.set.record(FaceNo(k))
                    && holds(self, FaceNo(k), r)?
                {
                    place = Some(Place::family(self.set, FaceNo(k)));
                    break;
                }
            }
        }
        let face = match place {
            Some(place) => best(self.set, self.budget, place, &font.want, |face, r| holds(self, face, r))?,
            None => None,
        };
        self.both.put(face.map_or(NONE, |f| f.0))?;
        Ok(face)
    }

    /// `font-family` の並びの家の数（どれも当たらなければ、主な書体だけの並びとみるので 1）。
    fn listed_count(&self, font: &Font) -> usize {
        self.hits_of(font.list).of(self.hits.as_slice()).len().max(1)
    }

    /// `font-family` の並びの、`k` 番目に当たった家で選ぶ書体。
    fn listed_face(&mut self, font: &Font, k: usize) -> Result<Option<FaceNo>, Error> {
        self.budget.spend(cost::TRY_FACE)?;
        let hits = self.hits_of(font.list).of(self.hits.as_slice());
        if hits.is_empty() {
            return Ok(Some(font.main).filter(|&main| self.set.record(main).is_some_and(usable)));
        }
        let Some(place) = hits.get(k).map(|hit| hit.place(self.set, &font.want)) else { return Ok(None) };
        self.matching(NONE, Round::Whole, Found { place, substitute: false, pad: [0; 3] }, &font.want)
    }

    /// `font-family` の並びの書体（当たった家ごとに 1 つ。主な書体が 0 番）のうち、`test` が真の、最初のものの順。なければ `None`。`tag` は
    /// `test` の答えを決めるもの。
    pub(crate) fn listed(
        &mut self,
        font: &Font,
        tag: [u32; 2],
        mut test: impl FnMut(FaceNo) -> Result<bool, Error>,
    ) -> Result<Option<u32>, Error> {
        let ([weight, stretch, lean], [a, b]) = (font.want.words(), tag);
        if let Some(no) = self.listed.get(&[font.list, font.main.0, weight, stretch, lean, a, b])? {
            return Ok((no != NONE).then_some(no));
        }
        let mut found = None;
        for (no, k) in (0u32..).zip(0..self.listed_count(font)) {
            if let Some(face) = self.listed_face(font, k)?
                && test(face)?
            {
                found = Some(no);
                break;
            }
        }
        self.listed.put(found.unwrap_or(NONE))?;
        Ok(found)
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
        let mut seen: Interner<'b, u32> = Interner::new(budget);
        for i in 0..families.ends.len() {
            let Some(name) = families.get(i) else { continue };
            if let Some(hit) = Hit::of(self.set, budget, name)?
                && seen.number(&hit.words())?.1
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

    /// 家の中の照合（まとまり `cluster` の `round` のものを持つ書体だけが相手。主な書体を選ぶときは、まとまりを見ないので [`NONE`]）。
    fn matching(&mut self, cluster: u32, round: Round, found: Found, want: &Want) -> Result<Option<FaceNo>, Error> {
        let ([group, face], [weight, stretch, lean]) = (found.place.words(), want.words());
        let key = [cluster, round as u32, group, face, found.substitute.into(), weight, stretch, lean];
        let known = |no: u32| (no != NONE).then_some(FaceNo(no));
        if let Some(no) = self.matched.get(&key)? {
            return Ok(known(no));
        }
        let row = usize::try_from(cluster).ok().and_then(|k| self.rows.get(k)).copied();
        let face = best(self.set, self.budget, found.place, want, |no, r| {
            if found.substitute && !usable(r) {
                return Ok(false);
            }
            row.map_or(Ok(true), |row| self.holds(no, r, &row, round))
        })?;
        self.matched.put(face.map_or(NONE, |f| f.0))?;
        Ok(face)
    }

    /// `round` のものを持つ書体を、並びの順に探す（書体と、[`Pick::substitute`]）。
    fn search(
        &mut self,
        font: &Font,
        no: u32,
        row: &ClusterRow,
        round: Round,
    ) -> Result<Option<(FaceNo, bool)>, Error> {
        if let Some(face) = self.search_own(font, no, row, round)? {
            return Ok(Some((face, false)));
        }
        let found = match self.search_near(font, no, row, round)? {
            Some(found) => found,
            None => {
                // 主な書体を集まりの順から取ったとき（`font-family` と代わりの並びの主な書体は、上で見ている）
                if let Some(r) = self.set.record(font.main)
                    && usable(r)
                    && self.holds(font.main, r, row, round)?
                {
                    return Ok(Some((font.main, false)));
                }
                let private = if round == Round::Base { row.private_base } else { row.private };
                let far = if private { None } else { self.search_far(no, row, round)? };
                let Some(face) = far else { return Ok(None) };
                Found { place: Place::family(self.set, face), substitute: true, pad: [0; 3] }
            }
        };
        // 主な書体を代わりの並びから取ったときは、それがここでも見つかる
        Ok(self.matching(no, round, found, &font.want)?.map(|face| (face, face != font.main)))
    }

    /// `font-family` の並び：家ごとに、照合で選んだ 1 書体だけを見る。
    fn search_own(&mut self, font: &Font, no: u32, row: &ClusterRow, round: Round) -> Result<Option<FaceNo>, Error> {
        let [weight, stretch, lean] = font.want.words();
        if let Some(face) = self.own.get(&[no, round as u32, font.list, weight, stretch, lean])? {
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
        self.own.put(answer.map_or(NONE, |f| f.0))?;
        Ok(answer)
    }

    /// 代わりの並び。
    fn search_near(&mut self, font: &Font, no: u32, row: &ClusterRow, round: Round) -> Result<Option<Found>, Error> {
        // `asks` は、PostScript の名前の当たりをそのまま使うかを決めるもの
        let language = font.language.map_or(NONE, |l| l as u32);
        if let Some(near) = self.near.get(&[no, round as u32, language, font.want.asks()])? {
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
        self.near.put(near)?;
        Ok(answer)
    }

    /// 集まりの順。
    fn search_far(&mut self, no: u32, row: &ClusterRow, round: Round) -> Result<Option<FaceNo>, Error> {
        if let Some(face) = self.far.get(&[no, round as u32])? {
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
        self.far.put(found.map_or(NONE, |f| f.0))?;
        Ok(found)
    }

    /// 書体が `round` のものを持つか。
    fn holds(&self, no: FaceNo, r: &FaceRecord, row: &ClusterRow, round: Round) -> Result<bool, Error> {
        let budget = self.budget;
        let has = |c: char| self.set.has(budget, no, c);
        if r.metrics.pictures && row.several {
            return Ok(false);
        }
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
        // 私用の字があるか・数える字が地域の印だけか
        let (mut private, mut flag) = (false, true);
        for &c in chars {
            budget.spend(cost::UNICODE_PROPS.saturating_add(cost::OP_STEP))?;
            let p = props(c);
            if pair.is_none() && is_selector(c) {
                pair = before.map(|b: char| [b.into(), c.into()]);
            }
            before = Some(c);
            if !counts(c, p) {
                continue;
            }
            private |= is_private(c);
            flag &= matches!(c, '\u{1f1e6}'..='\u{1f1ff}');
            if base.is_none() && !p.category().is_mark() {
                base = Some(c);
            }
            counted.push(c)?;
        }
        // 記号だけなら、最初の字
        let base = base.or(counted.get(0).copied());
        budget.spend(cost::UNICODE_DECOMPOSE)?;
        // 合成した形は、元の並びから作る（数えない字をはさんだ字と記号は、合成しない）
        let mut composed: MVec<'b, char> = MVec::new(budget);
        if counted.len() > 1 {
            let mut all: MVec<'b, char> = MVec::new(budget);
            nfc(budget, chars.iter().copied(), &mut all)?;
            for &c in all.as_slice() {
                budget.spend(cost::UNICODE_PROPS)?;
                if counts(c, props(c)) {
                    composed.push(c)?;
                }
            }
        }
        let several = !flag && counted.len() > 1 && composed.len() > 1;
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
            several,
            pad: 0,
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
