//! 組版の区切り：`text` の全体を、書体 1 つ・文字の種類 1 つ・値の組 1 つの続きに分ける。
//!
//! 字のまとまりごとに書体を選び、次のどれかが変わる所で切る（どれも Chrome 159 と照らした）。まとまりは UAX #29 と次の 2 つだけ違う：
//! U+200C の前でも切り（[`splits`]）、大文字に写して描くまとまりは、写したあとの字で分ける（[`Itemizer::add_rest`]）。
//!
//! 区切りが切れる所：
//!
//! - 値の組の中身（[`StyleNumbers::alike`]。色のような組版に効かない値では切れない）。まとまりも、ここで必ず切れる
//! - `x`・`y` を書いた字（[`TextChar::placed`](super::input::TextChar::placed)）と、組みを切る字
//!   （[`TextChar::apart`](super::input::TextChar::apart)）の前。まとまりも切れる（国旗の 2 字も、ZWJ の絵文字の並びも）
//! - 文字の種類（[`super::script`]。全体で 1 度に決める）
//! - 選んだ書体
//! - 小型の大文字の値で、大文字にすると変わる字と変わらない字の境。ただし、その字を描く書体までに試す `font-family` の並びの書体が、どれも
//!   値の feature を持つ（[`CapsWay::Own`]）なら切れない
//!
//! 空白・改行・見えない字だからといって切れることはない（書体や文字の種類が替われば切れる）。区切りの中の字は、組む側（`text::shape`）がひと続きに
//! 組む。書体だけが替わる境では、並びの前の書体の側が、隣のまとまりも一緒に組む（[`TextItem::beside`]）。

use super::book::{StyleBook, StyleNumbers};
use super::caps::{CapsWay, CasedChar, CasedText, Treat, changes, treat};
use super::input::{CapsVariant, Posture, TextInput, TextRange, TextStyle, single};
use super::normalize::{ItemWays, MarkRule, NON_JOINER, NormChar, Normalizer, Ways, am_parts};
use super::orient::upright_marks;
use super::script::{ScriptRun, script_runs, turning_heads};
use super::shaped::marks;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::FaceNo;
use crate::font::fallback::{Font, FontSelector, Missing, Pick, counts};
use crate::font::select::FaceStyle;
use crate::font::set::FontSet;
use crate::mem::{MVec, Plain};
use crate::unicode::case::CaseLang;
use crate::unicode::cluster::Breaker;
use crate::unicode::{Break, Category, Script, props};

/// 区切り 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextItem {
    /// もとの字（[`TextInput::chars`] の範囲）
    pub(crate) chars: TextRange,
    /// まとまり（[`TextItems::clusters`] の範囲）
    pub(crate) clusters: TextRange,
    pub(crate) face: FaceNo,
    /// 初めの字の値の組の番号
    pub(crate) style: u32,
    /// [`marks`] のビット（合成・縮めた大文字・右から左・2 つの警告）
    pub(crate) marks: u32,
    pub(crate) script: Script,
    /// `font-variant-caps` の描き方。組む側は、これに従って feature を当てる（`Synthetic` なら当てない）
    pub(crate) caps: CapsWay,
    /// 大文字に写した字で組む
    pub(crate) upper: bool,
    /// 正規化のあとの字を 1 字ずつ組む（絵の表を持つ書体。合字にすると、絵だけの字形になる）
    pub(crate) single: bool,
    /// 続きの初めの区切り（前の区切りとの境が、書体だけの境でない）。U+2028・2029 を書体の字形で描くのは、ここだけ
    /// （[`Normalizer`] の決まり 6）
    pub(crate) opens: bool,
    /// 分けた字を、書体が持つ合成済みの字に合わせ直すか：この区切りから、書体だけの境で、並びで同じか後ろの書体の区切りへ広げた続きの、2 字目から
    /// 後ろに結合の記号（種類 M。異体字セレクタや U+034F も）がある。なければ、`ợ` を分けた〔o・U+031B・U+0323〕のまま組む（Chrome 159 の実測。
    /// `hb-shape` はいつも合わせ直す）
    pub(crate) joins: bool,
    /// 隣のまとまりも一緒に組む端（[`beside`] のビット）：書体だけが替わる境で、この区切りの書体が、並びの前にある。Chrome 159 は、並びの前の
    /// 書体で続きの全部を組んでから、足りないまとまりだけを後ろの書体で描き直すので、隣の字との組で変わった送りが残る（記号だけがない
    /// `To` ＋ U+0323 の `T`、U+3000 の前の `A`）。組む前の字は [`TextItems::normalize`] が足す
    pub(crate) beside: u8,
    /// 代わりの書体として選んだか（[`Pick::substitute`](crate::font::fallback::Pick::substitute)。可変の軸の値が変わる）。値の組の中身が同じなら
    /// 書体だけで決まるので、書体の境のほかに切る所は増えない
    pub(crate) substitute: bool,
}

impl Plain for TextItem {}

/// [`TextItem::beside`] のビット：区切りの前・後ろ。
pub(crate) mod beside {
    pub(crate) const BEFORE: u8 = 1 << 0;
    pub(crate) const AFTER: u8 = 1 << 1;
}

/// [`TextItems::normalize`] が足した字のうち、頭と終わりの、隣のまとまりの字の数。
#[must_use]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Beside {
    pub(crate) before: u32,
    pub(crate) after: u32,
}

impl Plain for Beside {}

/// 字のまとまり 1 つ（始まりは、前のまとまりの終わり。区切りの初めなら、区切りの始まり）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextCluster {
    /// 終わりの次の字の番号
    pub(crate) end: u32,
    /// 基の字が書体にない
    no_base: bool,
    /// 基の字はあるが、ほかの字がない
    no_marks: bool,
    pad: [u8; 2],
}

impl Plain for TextCluster {}

impl TextCluster {
    /// 書体に足りないもの。
    pub(crate) fn missing(&self) -> Missing {
        match (self.no_base, self.no_marks) {
            (true, _) => Missing::Base,
            (false, true) => Missing::Marks,
            (false, false) => Missing::Nothing,
        }
    }
}

/// 今の字の値の組と、その番号（`None` は、番号の外れた字）。
#[derive(Clone, Copy)]
struct Entered<'i> {
    no: u32,
    found: Option<(&'i TextStyle, StyleNumbers, Font)>,
}

impl Entered<'_> {
    /// 字 `c` で始まるまとまりの、縦書きで立てる印。
    fn standing_marks(&self, c: char) -> u32 {
        self.found.map_or(0, |(style, ..)| upright_marks(c, style.stance))
    }

    /// 続けて組むか。
    fn goes_on(&self, other: &Entered<'_>) -> bool {
        self.no == other.no
            || match (&self.found, &other.found) {
                (Some((x, a, _)), Some((y, b, _))) => a.alike(x, b, y),
                _ => false,
            }
    }
}

/// 書体が、`font-variant-caps` の値 `caps` のための feature のどれを持つかの問い（[`CapsWay`] の表）。見るのは、次の 2 つ（Chrome 159）：
///
/// - `GSUB` の、文字の種類 `script` の既定の LangSys（言語の LangSys は、`xml:lang` があっても見ない）。`morx` で組む書体でも見る
/// - `GSUB` に値の feature のない、AAT の書体の `feat`：種類 37 の値 1 か、種類 3 の値 3 があれば、`smcp` を持つとみる（文字の種類は問わない。Baskerville・Didot・
///   Hoefler Text・Big Caslon・Apple Chancery）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CapsQuery {
    pub(crate) face: FaceNo,
    pub(crate) script: Script,
    pub(crate) caps: CapsVariant,
}

/// 書体を選ばずに 1 つの区切りにする字（[`TextItems::whole_text`]）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct WholeItem {
    pub(crate) chars: TextRange,
    pub(crate) face: FaceNo,
    pub(crate) script: Script,
    /// 向きが右から左
    pub(crate) rtl: bool,
}

/// `text` 1 つ分の区切り。
pub(crate) struct TextItems<'b> {
    pub(crate) items: MVec<'b, TextItem>,
    pub(crate) clusters: MVec<'b, TextCluster>,
    /// 大文字に写した全体（写す値の組がなければ `None`）
    cased: Option<CasedText<'b>>,
}

impl<'b> TextItems<'b> {
    /// 区切る。`caps_way` は、書体が `font-variant-caps` の値をどう描くか（[`CapsQuery`]）。小型の大文字の値の字のまとまりごとに呼ぶので、
    /// 答えは呼び手が覚える。
    ///
    /// 手間は、書体を選ぶ分を除いて、字の数に比例する。書体の名前や言語の札の長さには依らない（`book` が文書で 1 度だけ読む）。書体を選ぶ
    /// 手間は、違うまとまり × 違う指定（並び・太さ・幅・傾き・言語）ごとに 1 度で、多くてもその並びの中で当たった家と、集まりの書体の数に
    /// 比例する（2 度目からは [`FontSelector`] の覚え）。覚えの確保も増える：違う指定ごと・違う指定 ×
    /// 当たった家ごと・違う指定 × 違うまとまりごとの、3 つの分の和（測った目安は architecture.md §7.2）。
    pub(crate) fn new(
        budget: &'b Budget<'b>,
        input: &TextInput<'_>,
        set: &FontSet,
        selector: &mut FontSelector<'_, '_>,
        book: &mut StyleBook<'_>,
        caps_way: impl FnMut(CapsQuery) -> Result<CapsWay, Error>,
    ) -> Result<TextItems<'b>, Error> {
        let mut scripts: MVec<'b, ScriptRun> = MVec::new(budget);
        script_runs(budget, input.chars, |c| c.c, (|c| c.placed, input.directed), &mut scripts)?;
        let out =
            TextItems { items: MVec::new(budget), clusters: MVec::new(budget), cased: CasedText::new(budget, input)? };
        let now = Entered { no: 0, found: None };
        let (buffer, cased, rows) = (MVec::new(budget), MVec::new(budget), MVec::new(budget));
        let last = LastCluster { chars: TextRange::default(), changes: None, place: NO_PLACE };
        let other = [MVec::new(budget), MVec::new(budget)];
        let mut work =
            Itemizer { budget, input, set, selector, book, caps_way, now, buffer, cased, other, last, rows, out };
        let mut breaker = Breaker::new();
        // 文字の種類の並びの番号と、次の並びが始まる字
        let mut run = 0usize;
        let edge = |run: usize| scripts.get(run).and_then(|r| usize::try_from(r.end).ok()).unwrap_or(usize::MAX);
        let kind_of = |run: usize| scripts.get(run).map_or(Script::COMMON, |r| r.script);
        // 今のまとまりの始まり
        let mut start = ClusterStart { at: 0, cut: true };
        // 今のまとまりの、縦書きで立てる印
        let mut standing = 0u32;
        let mut before = None;
        for (i, c) in input.chars.iter().enumerate() {
            budget.spend(cost::ITEM_CHAR)?;
            let entered = if i > 0 && work.now.no == c.style { work.now } else { work.enter(c.style)? };
            let fresh = c.begins(before.replace(c)) || i > 0 && !work.now.goes_on(&entered);
            if fresh {
                breaker = Breaker::new();
            }
            // 種類の境がまとまりの途中に来たら（国旗の 2 字の組が、値の組か [`TextChar::begins`] の境でずれたとき）、次のまとまりの頭で切る
            let splits = splits(&mut breaker, c.c);
            let next_script = splits && i >= edge(run);
            let stands = if splits { entered.standing_marks(c.c) } else { standing };
            if splits && i > 0 {
                let cut = fresh || next_script || stands != standing;
                work.add_cluster(start, i, (!cut).then_some(c.c), kind_of(run))?;
                start = ClusterStart { at: i, cut };
            }
            // 種類の境はまとまりの頭にあり、ずれるのは国旗の組だけなので、1 度に進むのは 1 つか 2 つ
            while splits && i >= edge(run) {
                run = run.saturating_add(1);
            }
            standing = stands;
            work.now = entered;
        }
        if !input.chars.is_empty() {
            work.add_cluster(start, input.chars.len(), None, kind_of(run))?;
        }
        find_joins(budget, work.out.items.as_mut_slice(), work.rows.as_slice())?;
        Ok(work.out)
    }

    /// 書体を選ばずに、`whole` の字を 1 つの区切りにする（組み手だけを照らす口が使う）。
    pub(crate) fn whole_text(
        budget: &'b Budget<'b>,
        input: &TextInput<'_>,
        set: &FontSet,
        WholeItem { chars, face, script, rtl: _ }: WholeItem,
    ) -> Result<TextItems<'b>, Error> {
        let mut out = TextItems { items: MVec::new(budget), clusters: MVec::new(budget), cased: None };
        let number = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let found = if COMPLEX.contains(&script) { marks::WARN_COMPLEX } else { 0 };
        let mut breaker = Breaker::new();
        let mut no_marks = false;
        for (i, c) in (chars.from..).zip(chars.of(input.chars)) {
            budget.spend(cost::ITEM_CHAR)?;
            let p = props(c.c);
            if breaker.next(p) && i > chars.from {
                let missing = core::mem::take(&mut no_marks);
                out.clusters.push(TextCluster { end: i, no_base: false, no_marks: missing, pad: [0; 2] })?;
            }
            no_marks |= counts(c.c, p) && !set.has(budget, face, c.c)?;
        }
        out.clusters.push(TextCluster { end: chars.to, no_base: false, no_marks, pad: [0; 2] })?;
        out.items.push(TextItem {
            chars,
            clusters: TextRange { from: 0, to: number(out.clusters.len())? },
            face,
            style: 0,
            marks: found,
            script,
            caps: CapsWay::Own,
            upper: false,
            single: false,
            opens: true,
            joins: true,
            beside: 0,
            substitute: false,
        })?;
        Ok(out)
    }

    /// 区切り `item` の字を、書体に合わせて正規化し、`out` の後ろに足す（書体は [`Normalizer::use_item`] でここが替える）。`ways` は、その
    /// 書体の組み方。
    ///
    /// [`TextItem::beside`] の端には、隣のまとまりの字も、この書体の字形で足す（持たない字は「ない字」の字形）。返す数がその字の
    /// 数。組む側は全部をひと続きに組んでから、隣のまとまりの字形（番号が `item.chars` の外）だけを捨てる。
    ///
    /// `turned` なら、字の並びを裏返して足す（[`turns`](super::script::turns)。[`TextItems::put_turned`]）。
    pub(crate) fn normalize(
        &self,
        input: &TextInput<'_>,
        item: &TextItem,
        (ways, turned): (Ways, bool),
        normalizer: &mut Normalizer<'_, 'b>,
        out: &mut MVec<'_, NormChar>,
    ) -> Result<Beside, Error> {
        let (hangul, thai) = (item.script == Script::HANG, item.script.tag() == *b"Thai");
        let (opens, joins, marks) = (item.opens, item.joins, MarkRule::of(item.script, ways.plain_script));
        let hebrew_forms = marks == MarkRule::Hebrew && !ways.attaches;
        let own = ItemWays { hangul, thai, opens, joins, marks, hebrew_forms };
        normalizer.use_item(item.face, ways, own);
        let all = self.clusters.as_slice();
        let end = |k: Option<u32>| {
            let k = k.and_then(|k| usize::try_from(k).ok());
            k.and_then(|k| all.get(k)).map(|c| c.end)
        };
        let mut found = Beside::default();
        let mut plain = MVec::new(self.clusters.budget());
        // 1 字ずつ組む書体では、隣の字は関わらない
        let on = |side: u8| item.beside & side != 0 && !item.single;
        // 隣のまとまりの端
        let head =
            if on(beside::BEFORE) { end(item.clusters.from.checked_sub(2)).unwrap_or(0) } else { item.chars.from };
        let tail = if on(beside::AFTER) { end(Some(item.clusters.to)).unwrap_or(item.chars.to) } else { item.chars.to };
        if turned {
            let letters = self.letters(input, item, TextRange { from: head, to: tail }, &mut plain)?;
            return self.put_turned(item, letters, normalizer, out);
        }
        if on(beside::BEFORE) {
            let range = TextRange { from: head, to: item.chars.from };
            found.before = normalizer.put_neighbor(self.letters(input, item, range, &mut plain)?, out)?;
        }
        let (mut from, base) = (item.chars.from, out.len());
        for cluster in item.clusters.of(all) {
            let range = TextRange { from, to: cluster.end };
            from = cluster.end;
            let before = out.last().filter(|_| out.len() > base).map(|n| n.cluster);
            let chars = self.letters(input, item, range, &mut plain)?;
            normalizer.put_cluster(chars, cluster.missing(), before, out)?;
        }
        if on(beside::AFTER) {
            let range = TextRange { from: item.chars.to, to: tail };
            found.after = normalizer.put_neighbor(self.letters(input, item, range, &mut plain)?, out)?;
        }
        Ok(found)
    }

    /// 組む字 `letters`（隣のまとまりの字も）を、裏返した並びで足す（`hb-shape` 15.2.0 の実測。正規化より前に裏返すので、分けて書いたハングルは
    /// 合わさらない）。
    ///
    /// 前の字から離さない字の続き（[`Followers`](super::script::Followers)）を単位に、後ろの単位から足す。単位の全部が、初めの字の番号の 1 つの
    /// まとまりになる。裏返して隣に来た単位と合わさるのは、並びの頭の結合の記号（`U+0301 a` は、番号 0 の `á`）と、音節になるハングル（終声 ＋ 音節の
    /// 字）と「ำ」だけで、一緒に足す（[`touches`]）。番号は、合わさった字のいちばん小さいもの。
    fn put_turned(
        &self,
        item: &TextItem,
        letters: &[CasedChar],
        normalizer: &mut Normalizer<'_, 'b>,
        out: &mut MVec<'_, NormChar>,
    ) -> Result<Beside, Error> {
        let budget = self.clusters.budget();
        let mut heads: MVec<'_, u32> = MVec::new(budget);
        turning_heads(budget, letters, |t| t.c, &mut heads)?;
        let all = item.clusters.of(self.clusters.as_slice());
        // 単位の頭の字のあるまとまり
        let start = |at: usize| at.checked_sub(1).and_then(|k| all.get(k)).map_or(item.chars.from, |c| c.end);
        let mut at = all.len().saturating_sub(1);
        let mut found = Beside::default();
        // まだ足していない単位と、その足りないもの
        let mut held: (MVec<'_, CasedChar>, Missing) = (MVec::new(budget), Missing::Nothing);
        let mut end = letters.len();
        for &head in heads.as_slice().iter().rev() {
            budget.spend(cost::OP_STEP)?;
            let head = usize::try_from(head).unwrap_or(0);
            let unit = letters.get(head..end).unwrap_or(&[]);
            end = head;
            let Some(first) = unit.first() else { continue };
            let own = first.source >= item.chars.from && first.source < item.chars.to;
            while at > 0 && start(at) > first.source {
                budget.spend(cost::OP_STEP)?;
                at = at.saturating_sub(1);
            }
            let missing = all.get(at).map_or(Missing::Nothing, TextCluster::missing);
            let whole = own && (held.1, missing) == (Missing::Nothing, Missing::Nothing);
            if !(whole && held.0.last().is_some_and(|before| touches(before.c, first.c))) {
                put_held(normalizer, &mut held.0, held.1, out)?;
            }
            if own {
                held.0.append_slice(unit)?;
                held.1 = missing;
                continue;
            }
            let count = normalizer.put_neighbor(unit, out)?;
            let side = if first.source < item.chars.from { &mut found.after } else { &mut found.before };
            *side = side.saturating_add(count);
        }
        put_held(normalizer, &mut held.0, held.1, out)?;
        Ok(found)
    }

    /// 組む字の並び（大文字に写す区切りなら、写した字）。
    pub(super) fn letters<'x>(
        &'x self,
        input: &TextInput<'_>,
        item: &TextItem,
        range: TextRange,
        plain: &'x mut MVec<'b, CasedChar>,
    ) -> Result<&'x [CasedChar], Error> {
        self.clusters.budget().spend(cost::OP_STEP)?;
        if let Some(cased) = self.cased.as_ref().filter(|_| item.upper) {
            return Ok(cased.within(range));
        }
        plain.clear();
        for (source, c) in (range.from..).zip(range.of(input.chars)) {
            plain.push(CasedChar { c: c.c, source })?;
        }
        Ok(plain.as_slice())
    }
}

/// 裏返して `before` の後ろに来た単位の頭の字 `c` が、前の単位と合わさりうるか：並びの頭だった結合の記号・音節の続きのハングル・輪が前の字に付く
/// 「ำ」と U+0EB3。
fn touches(before: char, c: char) -> bool {
    if am_parts(c).is_some() {
        return true;
    }
    let c = props(c);
    let follows = match props(before).grapheme_break() {
        Break::L => matches!(c.grapheme_break(), Break::V),
        Break::V | Break::Lv => matches!(c.grapheme_break(), Break::T),
        _ => false,
    };
    follows || c.category().is_mark()
}

/// 溜めた単位 `held` を `out` に足して、空にする。番号は、裏返した並びでは上がらないので、記号の並べ替えで上がった所を下げる。まとまりは
/// 分けられないので、下げた字と同じまとまりだった前の字（基の字など）も下げる。
fn put_held(
    normalizer: &mut Normalizer<'_, '_>,
    held: &mut MVec<'_, CasedChar>,
    missing: Missing,
    out: &mut MVec<'_, NormChar>,
) -> Result<(), Error> {
    let budget = held.budget();
    let base = out.len();
    normalizer.put_cluster(held.as_slice(), missing, None, out)?;
    let own = out.as_mut_slice().get_mut(base..).unwrap_or(&mut []);
    let (mut least, mut whole, mut mixed) = (u32::MAX, true, false);
    for n in own.iter() {
        budget.spend(1)?;
        mixed |= n.cluster > least;
        least = least.min(n.cluster);
        whole &= am_parts(n.c).is_none();
    }
    if mixed {
        lower_mixed(budget, own)?;
    }
    // 「ำ」を分けたら、前の字も同じまとまりになる
    let mut parted = false;
    for t in held.as_slice() {
        budget.spend(1)?;
        parted |= am_parts(t.c).is_some();
    }
    held.clear();
    if parted && whole {
        for n in out.as_mut_slice().get_mut(base..).unwrap_or(&mut []) {
            budget.spend(1)?;
            n.cluster = least;
        }
    }
    Ok(())
}

/// 番号の上がった所のある並びを、下がり続ける並びに直す。前のどの字の番号も、後ろのどの字の番号より大きい所だけがまとまりの境で、境の間は、
/// その中のいちばん小さい番号になる。
fn lower_mixed(budget: &Budget<'_>, own: &mut [NormChar]) -> Result<(), Error> {
    // 字ごとの、そこまでのいちばん小さい番号
    let mut lows: MVec<'_, u32> = MVec::with_capacity(budget, own.len())?;
    let mut least = u32::MAX;
    for n in own.iter() {
        least = least.min(n.cluster);
        // 手間：`push` が 1 つずつ
        lows.push(least)?;
    }
    // 後ろから：見た中のいちばん大きい番号と、いまのまとまりの番号
    let (mut most, mut now) = (None::<u32>, 0u32);
    for (n, &low) in own.iter_mut().zip(lows.as_slice()).rev() {
        budget.spend(1)?;
        if most.is_none_or(|m| low > m) {
            now = low;
        }
        most = Some(most.map_or(n.cluster, |m| m.max(n.cluster)));
        n.cluster = now;
    }
    Ok(())
}

/// 字 `c` の前で、書体を選ぶまとまりを切るか。U+200C は、前の字と別に書体を選ぶ（Chrome 159。後ろの記号は U+200C に付く）。
fn splits(breaker: &mut Breaker, c: char) -> bool {
    breaker.next(props(c)) || c == NON_JOINER
}

/// まとまりの始まり。
#[derive(Clone, Copy)]
struct ClusterStart {
    /// 初めの字の番号
    at: usize,
    /// 前の字と、書体が同じでも続けて組まない（値の組・文字の種類の境と、`placed`・`apart` の字）
    cut: bool,
}

/// 結合の記号（種類 M）の数と、頭の字が結合の記号か。
#[derive(Clone, Copy, Default)]
struct MarkCount {
    marks: u32,
    head: bool,
}

impl MarkCount {
    fn note_mark(&mut self, first: bool, category: Category) {
        if category.is_mark() {
            self.marks = self.marks.saturating_add(1);
            self.head |= first;
        }
    }
}

/// 写した字 `c` が、もとは結合の記号で、記号でなくなったか（Unicode 18.0.0 では、`Ι` になる U+0345 だけ）。その前でまとまりが切れる。
fn unmarks(input: &TextInput<'_>, c: &CasedChar) -> bool {
    let plain = usize::try_from(c.source).ok().and_then(|k| input.chars.get(k));
    plain.is_some_and(|p| p.c != c.c && props(p.c).category().is_mark()) && !props(c.c).category().is_mark()
}

/// [`Itemizer::pick_rest`] の問い：どの書体も、描き方に合う字で見る。
fn any_way(way: CapsWay) -> Option<bool> {
    Some(way == CapsWay::Synthetic)
}

/// [`Itemizer::pick_rest`] の問い：大文字に写す書体だけを見る。
fn only_synthetic(way: CapsWay) -> Option<bool> {
    (way == CapsWay::Synthetic).then_some(true)
}

/// まとまりを、写したあとの字で分けた 1 つ。
#[derive(Clone, Copy)]
struct Part {
    chars: TextRange,
    joining: MarkCount,
    cased_joining: MarkCount,
}

/// 書体を選んだまとまり。
#[derive(Clone, Copy)]
struct Chosen {
    chars: TextRange,
    pick: Pick,
    way: CapsWay,
    how: Treat,
    /// [`LastCluster::changes`]
    turns: Option<bool>,
    script: Script,
    /// [`TextItem::marks`]
    found: u32,
    joining: MarkCount,
    /// [`ClusterStart::cut`]
    cut: bool,
}

/// 最後に足したまとまり。
#[derive(Clone, Copy)]
struct LastCluster {
    chars: TextRange,
    /// 大文字にすると変わる字か（それで切れない値なら `None`）
    changes: Option<bool>,
    /// 描く書体の順（[`ItemRow::place`]。どの書体も持たないまとまりなら、いちばん後ろ）
    place: u32,
}

/// `font-family` の並びにない書体の [`ItemRow::place`]。
const NO_PLACE: u32 = u32::MAX;

/// 区切り 1 つの、作る途中だけ要るもの。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ItemRow {
    /// 書体が、`font-family` の並びの何番目か（主な書体が 0。並びにない書体は、どれもいちばん後ろの [`NO_PLACE`]）
    place: u32,
    /// 結合の記号（種類 M）の数
    marks: u32,
    /// 頭の字が結合の記号（1 か 0）
    head: u32,
}

impl Plain for ItemRow {}

/// 広げた続きが、まだ終わらない区切り（[`find_joins`]）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct OpenItem {
    no: u32,
    place: u32,
    /// 広げた続きの頭の字までの、記号の数
    before: u32,
}

impl Plain for OpenItem {}

/// 区切りごとの [`TextItem::joins`] を決める。続きは並びの後ろの書体へだけ広がるので、前にある書体の区切りか、切れた境に当たるまで開いておく
/// （積み上げは、並びの前のものが下）。手間は区切りの数に比例する。
fn find_joins(budget: &Budget<'_>, items: &mut [TextItem], rows: &[ItemRow]) -> Result<(), Error> {
    let set_joins = |items: &mut [TextItem], open: OpenItem, seen: u32| {
        if let Some(item) = usize::try_from(open.no).ok().and_then(|k| items.get_mut(k)) {
            item.joins = seen > open.before;
        }
    };
    let mut open: MVec<'_, OpenItem> = MVec::new(budget);
    // ここまでの記号の数
    let mut seen = 0u32;
    for (k, (no, row)) in (0u32..).zip(rows).enumerate() {
        budget.spend(cost::OP_STEP)?;
        let opens = items.get(k).is_none_or(|item| item.opens);
        let mut before = seen.saturating_add(row.head);
        while let Some(&top) = open.last()
            && (opens || top.place >= row.place)
        {
            budget.spend(cost::OP_STEP)?;
            if !opens {
                before = top.before;
                if top.place == row.place {
                    break;
                }
            }
            set_joins(items, top, seen);
            open.pop();
        }
        open.push(OpenItem { no, place: row.place, before })?;
        seen = seen.saturating_add(row.marks);
    }
    for &top in open.as_slice() {
        budget.spend(cost::OP_STEP)?;
        set_joins(items, top, seen);
    }
    Ok(())
}

/// 書体と合わせて [`way_of`] の答えを決めるもの。
fn caps_kind(script: Script, style: &TextStyle) -> u32 {
    u32::from(script.number()) << 8 | style.caps as u32
}

/// 書体 `face` が、値の組 `style` の `font-variant-caps` をどう描くか。
fn way_of(
    caps_way: &mut impl FnMut(CapsQuery) -> Result<CapsWay, Error>,
    face: FaceNo,
    script: Script,
    style: &TextStyle,
) -> Result<CapsWay, Error> {
    let way = match style.caps {
        CapsVariant::Normal | CapsVariant::TitlingCaps => CapsWay::Own,
        caps => caps_way(CapsQuery { face, script, caps })?,
    };
    // `smcp` で代える `unicase` は、小文字に写す表がないので合成する（既知の差）
    let lower = way == CapsWay::Borrowed && style.caps == CapsVariant::Unicase && style.synth_caps;
    Ok(if lower { CapsWay::Synthetic } else { way })
}

/// 区切りを作る途中。
struct Itemizer<'i, 'x, 'f, 's, 'k, 'b, F> {
    budget: &'b Budget<'b>,
    input: &'x TextInput<'i>,
    set: &'x FontSet,
    selector: &'x mut FontSelector<'f, 's>,
    book: &'x mut StyleBook<'k>,
    caps_way: F,
    /// 足していないまとまりの値の組
    now: Entered<'i>,
    /// まとまりの字と、大文字に写した字
    buffer: MVec<'b, char>,
    cased: MVec<'b, char>,
    /// 次のまとまりの、同じもの（[`Itemizer::next_place`]）
    other: [MVec<'b, char>; 2],
    last: LastCluster,
    /// 区切りごとの行
    rows: MVec<'b, ItemRow>,
    out: TextItems<'b>,
}

impl<'i, F: FnMut(CapsQuery) -> Result<CapsWay, Error>> Itemizer<'i, '_, '_, '_, '_, '_, F> {
    /// 値の組に入る。
    fn enter(&mut self, no: u32) -> Result<Entered<'i>, Error> {
        self.budget.spend(cost::STYLE_ALIKE)?;
        let Some(style) = self.input.style(no) else { return Ok(Entered { no, found: None }) };
        let numbers = self.book.numbers(self.input, self.selector, style)?;
        let font = numbers.font(self.input, self.selector, style)?;
        Ok(Entered { no, found: Some((style, numbers, font)) })
    }

    /// まとまり `start.at..to` の書体を選び、前の区切りに続けるか、新しい区切りにする。`next` は、続けて組みうる次の字。
    fn add_cluster(&mut self, start: ClusterStart, to: usize, next: Option<char>, script: Script) -> Result<(), Error> {
        let budget = self.budget;
        budget.spend(cost::ITEM)?;
        let input = self.input;
        let chars = input.chars.get(start.at..to).unwrap_or(&[]);
        // 番号の外れた字（入力の誤り）は、区切りに入れない
        let Some((first, (style, _, font))) = chars.first().zip(self.now.found) else { return Ok(()) };
        self.buffer.clear();
        let mut found = if COMPLEX.contains(&script) { marks::WARN_COMPLEX } else { 0 };
        if CURSIVE.contains(&script) {
            found |= marks::CURSIVE;
        }
        found |= self.now.standing_marks(first.c);
        let mut joining = MarkCount::default();
        // 結合の記号でない、初めの字（中止を見ずになめるループを作らないよう、この 1 回りで見つける）
        let mut base = None;
        // 描く字があるか
        let mut seen = false;
        for (k, c) in chars.iter().enumerate() {
            budget.spend(cost::UNICODE_PROPS)?;
            let p = props(c.c);
            joining.note_mark(k == 0, p.category());
            if p.ccc() == 0 {
                base = base.or(Some(c.c));
            }
            seen |= counts(c.c, p);
            let next = k.checked_add(1).and_then(|k| chars.get(k)).map(|n| n.c);
            if in_color(c.c, p.pictographic(), next) {
                found |= marks::WARN_EMOJI;
            }
            self.buffer.push(c.c)?;
        }
        let number = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let range = TextRange { from: number(start.at)?, to: number(to)? };
        // 結合の記号は基の字の扱いに従う。続けて組む並びの頭の記号は、後ろの初めの、記号でない字に従い、なければ、そのままの大きさ
        let lead = if start.cut { base.or(next) } else { Some(first.c) };
        // 大文字にすると変わるかで描き方が分かれる値なら、変わる字か
        let turning = style.synth_caps && !matches!(style.caps, CapsVariant::Normal | CapsVariant::TitlingCaps);
        let lead = lead.filter(|_| turning);
        // まとまりが必ず切れる字（U+200B など）の後ろの記号は、その字の扱いに従う
        let follows = !start.cut && joining.head;
        let turns = lead.map(|lead| !follows && changes(lead, CaseLang::of(input.lang(style))));
        // 合成する書体なら、大文字に写して描くまとまりの字（写したあとの字で分けるなら、その 1 つ目まで）
        self.cased.clear();
        let mut cased_joining = MarkCount::default();
        let cased = self.out.cased.as_ref().filter(|_| turns == Some(true) && treat(style.caps, true).upper);
        // 写しても変わらないまとまりか（長いことがあるので、払いながら 1 字ずつ比べる）
        let mut same = true;
        let mut rest = None;
        for (k, c) in cased.map_or(&[][..], |cased| cased.within(range)).iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            if (c.source > range.from || k == 0 && start.cut) && unmarks(input, c) {
                (rest, same) = (Some(c.source), false);
                break;
            }
            cased_joining.note_mark(k == 0, props(c.c).category());
            same &= self.buffer.get(k) == Some(&c.c);
            self.cased.push(c.c)?;
        }
        // 前に字のない並びの頭の記号は、初めからその分け方で選ぶ
        if rest == Some(range.from) {
            return self.add_rest(range, next, script, found, true);
        }
        // 数だけが違うことは、いまの写しではない（ギリシャ語で落ちるアクセントは、いつも変わる母音と同じまとまりにある）
        same &= self.cased.len() == self.buffer.len();
        let selector = &mut *self.selector;
        let kind = caps_kind(script, style);
        let pick = if !seen {
            // 見えない字だけのまとまりは、空白の字形を持つ最初の書体で描く。並びのどの書体にもなければ、前の字の書体を続ける（どちらも Chrome 159）
            let space = selector.pick(&font, &[' '])?;
            let before = self.out.items.last().filter(|_| !start.cut).map(|item| (item.face, item.substitute));
            let (face, substitute) = match space {
                Pick { missing: Missing::Nothing, substitute: false, face } => (face, false),
                _ => before.unwrap_or((font.main, false)),
            };
            Pick { face, substitute, missing: Missing::Nothing }
        } else if cased.is_none() || same {
            selector.pick(&font, self.buffer.as_slice())?
        } else {
            self.pick_part(&font, script)?.0
        };
        let (mut pick, mut way) = (pick, way_of(&mut self.caps_way, pick.face, script, style)?);
        // まとまりの全部を、写さずに描く書体を選んでも、その前に `Ι` を描く書体があれば、残りだけで選び直す
        if let Some(from) = rest.filter(|_| way != CapsWay::Synthetic) {
            let place = self.place_of(&font, pick)?;
            self.fill(TextRange { from, to: range.to })?;
            if self.pick_rest(&font, (0, place), [kind, 0], script, only_synthetic)?.is_some() {
                joining = self.fill(range)?.joining;
                (pick, way) = self.pick_part(&font, script)?;
            } else {
                rest = None;
            }
        }
        let how = Treat::of(way, style.caps, turns);
        self.add_chosen(Chosen {
            chars: TextRange { from: range.from, to: rest.unwrap_or(range.to) },
            pick,
            way,
            how,
            turns,
            script,
            found,
            joining: if how.upper { cased_joining } else { joining },
            cut: start.cut,
        })?;
        match rest {
            Some(from) => self.add_rest(TextRange { from, to: range.to }, next, script, found, false),
            None => Ok(()),
        }
    }

    /// 大文字に写して描くまとまりの、写すと記号でなくなる字（下付きのイオタ U+0345）から後ろ。Chrome 159 は、写したあとの字でまとまりを分けるので、
    /// 〔Ι と後ろの記号〕ごとに書体を選び、字の間も入れる（`ᾳ` を分けて書いた `α` U+0345 の small-caps は〔Α〕〔Ι〕。1 字の `ᾳ` は〔ΑΙ〕のまま）。
    ///
    /// Chrome は、並びの書体を前から 1 つずつ試し、足りないまとまりの続きだけを次の書体で組み直す。そのとき、続きの頭の記号を写すかは、続きの中の
    /// 初めの、記号でない字で決め直す。`Ι` が足りないとき：
    ///
    /// - 前の字もまだ足りなければ、`Ι` のまま、次の書体で探す
    /// - 前の字を描く書体が決まっていれば、次のまとまりに従う。それも足りない、大文字にすると変わる字なら、`Ι` のまま
    /// - どちらでもなければ、写さず縮めない U+0345 を、残りの書体、並びの頭からの順に探す（`Avenir, Times` の `λόγῳ` の終わり）
    ///
    /// `cut` は、前に続けて組む字がないか。そのときの初めの書体は、並びの初めの、記号でない字に従って、`Ι` か写さない字を求める。
    fn add_rest(
        &mut self,
        rest: TextRange,
        next: Option<char>,
        script: Script,
        found: u32,
        mut cut: bool,
    ) -> Result<(), Error> {
        let Some((style, _, font)) = self.now.found else { return Ok(()) };
        let kind = caps_kind(script, style);
        // 前の字を描く書体の順（なければ、初めの書体）
        let before = if cut { 0 } else { self.last.place };
        // 前の字があれば、それを描く書体までは、大文字に写す書体だけを見る（写さない書体は、まとまりの全部を持たない）
        let alone = cut;
        // `Ι` のまま探す、いちばん後ろの順（まだ見ていなければ `None`）
        let mut limit = None;
        let mut from = rest.from;
        while from < rest.to {
            let part = self.fill(TextRange { from, to: rest.to })?;
            from = part.chars.to;
            let step = if alone { 1 } else { 0 };
            let test = if alone { any_way } else { only_synthetic };
            let first = self.pick_rest(&font, (0, before.saturating_add(1)), [kind, step], script, test)?;
            let limit = match (first, limit) {
                (Some(_), _) => before,
                (None, Some(limit)) => limit,
                (None, None) => {
                    let place = self.next_place(rest.to, next, script)?;
                    *limit.insert(place.map_or(before, |place| if place > before { place } else { before }))
                }
            };
            let after = |place: u32| place.saturating_add(1);
            let mut turns = true;
            let mut pick = first;
            if pick.is_none() && limit > before {
                pick = self.pick_rest(&font, (after(before), after(limit)), [kind, 1], script, any_way)?;
            }
            if pick.is_none() && limit != NO_PLACE {
                turns = false;
                pick = self.pick_rest(&font, (after(limit), NO_PLACE), [kind, 2], script, |_| Some(false))?;
            }
            let pick = match pick {
                Some(face) => Pick { face, substitute: false, missing: Missing::Nothing },
                None if turns => self.pick_part(&font, script)?.0,
                None => self.selector.pick(&font, self.buffer.as_slice())?,
            };
            let way = way_of(&mut self.caps_way, pick.face, script, style)?;
            // 写さずに描く U+0345 は、全部を縮める値でも縮めない
            let how = if turns { Treat::of(way, style.caps, Some(true)) } else { Treat { upper: false, small: false } };
            let joining = if how.upper { part.cased_joining } else { part.joining };
            self.add_chosen(Chosen {
                chars: part.chars,
                pick,
                way,
                how,
                turns: Some(turns),
                script,
                found,
                joining,
                cut,
            })?;
            cut = false;
        }
        Ok(())
    }

    /// `rest` の頭から、写したあとの字で分けた 1 つ分の、もとの字と写した字を置く。
    fn fill(&mut self, rest: TextRange) -> Result<Part, Error> {
        let (budget, input) = (self.budget, self.input);
        let mut part = Part { chars: rest, joining: MarkCount::default(), cased_joining: MarkCount::default() };
        self.buffer.clear();
        self.cased.clear();
        for (k, c) in self.out.cased.as_ref().map_or(&[][..], |all| all.within(rest)).iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            // 頭の字では止めない（1 つ分は必ず進む）
            if c.source > rest.from && unmarks(input, c) {
                part.chars.to = c.source;
                break;
            }
            part.cased_joining.note_mark(k == 0, props(c.c).category());
            self.cased.push(c.c)?;
        }
        for (k, c) in part.chars.of(input.chars).iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            part.joining.note_mark(k == 0, props(c.c).category());
            self.buffer.push(c.c)?;
        }
        Ok(part)
    }

    /// 置いた字（もとの字と写した字）を描く書体と、その描き方。
    fn pick_part(&mut self, font: &Font, script: Script) -> Result<(Pick, CapsWay), Error> {
        let Some((style, _, _)) = self.now.found else {
            return Ok((Pick { face: font.main, substitute: false, missing: Missing::Base }, CapsWay::Own));
        };
        let (caps_way, clusters) = (&mut self.caps_way, [self.buffer.as_slice(), self.cased.as_slice()]);
        let pick = self.selector.pick_by(font, clusters, caps_kind(script, style), |face| {
            Ok(way_of(caps_way, face, script, style)? == CapsWay::Synthetic)
        })?;
        Ok((pick, way_of(caps_way, pick.face, script, style)?))
    }

    /// 並びの `places` 番目の書体のうち、[`Itemizer::add_rest`] の今の字を持つ、最初のもの。`cased` は、書体の描き方から、大文字に写した字を求めるか
    /// （`None` なら見ない）で、`tag` は、その決めと文字の種類・値を表す。
    fn pick_rest(
        &mut self,
        font: &Font,
        places: (u32, u32),
        [kind, step]: [u32; 2],
        script: Script,
        cased: impl Fn(CapsWay) -> Option<bool>,
    ) -> Result<Option<FaceNo>, Error> {
        let Some((style, _, _)) = self.now.found else { return Ok(None) };
        let (caps_way, clusters) = (&mut self.caps_way, [self.buffer.as_slice(), self.cased.as_slice()]);
        self.selector
            .pick_listed(font, clusters, places, [kind, step], |face| Ok(cased(way_of(caps_way, face, script, style)?)))
    }

    /// `at` から始まる次のまとまりが、大文字にすると変わる字で始まるなら、それを描く書体の順。`next` は、続けて組みうるその初めの字。
    fn next_place(&mut self, at: u32, next: Option<char>, script: Script) -> Result<Option<u32>, Error> {
        let budget = self.budget;
        let input = self.input;
        let Some((style, _, font)) = self.now.found else { return Ok(None) };
        if !next.is_some_and(|next| changes(next, CaseLang::of(input.lang(style)))) {
            return Ok(None);
        }
        let now = self.now;
        let mut breaker = Breaker::new();
        let mut to = at;
        let all = TextRange { from: at, to: u32::try_from(input.chars.len()).unwrap_or(at) };
        self.other.iter_mut().for_each(MVec::clear);
        let mut before = None;
        for c in all.of(input.chars) {
            budget.spend(cost::ITEM_CHAR)?;
            let fresh = c.begins(before.replace(c)) || c.style != now.no && !now.goes_on(&self.enter(c.style)?);
            if (splits(&mut breaker, c.c) || fresh) && to > at {
                break;
            }
            self.other[0].push(c.c)?;
            to = to.saturating_add(1);
        }
        let [plain, cased] = &mut self.other;
        let all = self.out.cased.as_ref().map_or(&[][..], |all| all.within(TextRange { from: at, to }));
        for c in all {
            budget.spend(cost::OP_STEP)?;
            if c.source > at && unmarks(input, c) {
                break;
            }
            cased.push(c.c)?;
        }
        let kind = caps_kind(script, style);
        let (caps_way, selector) = (&mut self.caps_way, &mut *self.selector);
        let pick = selector.pick_by(&font, [plain.as_slice(), cased.as_slice()], kind, |face| {
            Ok(way_of(caps_way, face, script, style)? == CapsWay::Synthetic)
        })?;
        self.place_of(&font, pick).map(Some)
    }

    /// 選んだ書体が、`font-family` の並びの何番目か（[`ItemRow::place`]。どの書体も持たないまとまりなら [`NO_PLACE`]）。
    fn place_of(&mut self, font: &Font, pick: Pick) -> Result<u32, Error> {
        if pick.missing == Missing::Base {
            return Ok(NO_PLACE);
        }
        let place = self.selector.listed(font, [pick.face.0, NO_PLACE], |face| Ok(face == pick.face))?;
        Ok(place.unwrap_or(NO_PLACE))
    }

    /// 書体を選んだまとまりを、前の区切りに続けるか、新しい区切りにする。
    fn add_chosen(&mut self, new: Chosen) -> Result<(), Error> {
        let budget = self.budget;
        let Chosen { chars: range, pick, way, how, turns, script, mut found, joining, cut } = new;
        let Some((style, _, font)) = self.now.found else { return Ok(()) };
        let first = usize::try_from(range.from).ok().and_then(|k| self.input.chars.get(k)).map_or(0, |c| c.style);
        let number = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        if how.small {
            found |= marks::SMALL;
        }
        let mut row = ItemRow { place: NO_PLACE, marks: joining.marks, head: joining.head.into() };
        let at = number(self.out.clusters.len())?;
        let end = at.checked_add(1).ok_or_else(|| budget.too_large())?;
        self.out.clusters.push(TextCluster {
            end: range.to,
            no_base: pick.missing == Missing::Base,
            no_marks: pick.missing == Missing::Marks,
            pad: [0; 2],
        })?;
        let near = self.out.items.last().copied().zip(self.rows.last().copied()).filter(|_| !cut);
        let same = near.filter(|(item, _)| item.face == pick.face);
        row.place = match same {
            Some((_, before)) => before.place,
            None => {
                let place = self.selector.listed(&font, [pick.face.0, NO_PLACE], |face| Ok(face == pick.face))?;
                place.unwrap_or(NO_PLACE)
            }
        };
        let place = if pick.missing == Missing::Base { NO_PLACE } else { row.place };
        let last = core::mem::replace(&mut self.last, LastCluster { chars: range, changes: turns, place });
        let (mut sides, mut opens) = (0, true);
        if let Some((item, before)) = near {
            // 大文字にすると変わる字と変わらない字の境：先に決まった書体までに試した書体のどれかが、値の feature を持たなければ切れる。
            // 続けて組む 2 つのまとまりは、値の組も文字の種類も同じなので、変わるかも書体も同じなら、縮めるかのほかは描き方も同じ
            let cut = if last.changes.zip(turns).is_some_and(|(before, now)| before != now) {
                let known = place.min(last.place);
                let cut = self.selector.listed(&font, [NO_PLACE, caps_kind(script, style)], |face| {
                    Ok(way_of(&mut self.caps_way, face, script, style)? != CapsWay::Own)
                })?;
                cut.is_some_and(|cut| cut <= known)
                    || known == NO_PLACE && (way != CapsWay::Own || item.caps != CapsWay::Own)
            } else {
                // 縮めない U+0345（[`Itemizer::add_rest`]）と、同じ書体で縮める字の境
                same.is_some() && (item.marks & marks::SMALL != 0) != how.small
            };
            if !cut {
                if same.is_some()
                    && let (Some(item), Some(all)) = (self.out.items.last_mut(), self.rows.last_mut())
                {
                    (item.chars.to, item.clusters.to) = (range.to, end);
                    item.marks |= found;
                    all.marks = all.marks.saturating_add(row.marks);
                    return Ok(());
                }
                // 並びの前の書体の側が、隣も組む
                let after = if before.place != row.place {
                    Some(before.place < row.place)
                } else if self.holds_all(pick.face, last.chars, item.upper)? {
                    Some(true)
                } else if self.holds_all(item.face, range, how.upper)? {
                    Some(false)
                } else {
                    None
                };
                if after == Some(false) {
                    sides = beside::BEFORE;
                }
                if let Some(item) = self.out.items.last_mut().filter(|_| after == Some(true)) {
                    item.beside |= beside::AFTER;
                }
                opens = false;
            }
        }
        found |= synth_marks(self.selector.style(pick.face, &font), style);
        self.out.items.push(TextItem {
            chars: range,
            clusters: TextRange { from: at, to: end },
            face: pick.face,
            style: first,
            marks: found,
            script,
            caps: way,
            upper: how.upper,
            single: self.set.record(pick.face).is_some_and(|r| r.metrics.pictures),
            opens,
            joins: false,
            beside: sides,
            substitute: pick.substitute,
        })?;
        self.rows.push(row)
    }

    /// 書体 `face` が、まとまり `cluster` の組む字（`upper` なら、大文字に写した字）を全部持つか。どちらも `font-family` の並びにない 2 つの書体の
    /// 前後を見る：隣のまとまりを描く書体がこのまとまりの字も持つなら、このまとまりを描く書体のほうが前にある（後ろなら、隣の書体が描いている）。
    /// どちらも相手の字を持たなければ、分からない。
    fn holds_all(&self, face: FaceNo, cluster: TextRange, upper: bool) -> Result<bool, Error> {
        let held = |c: char| -> Result<bool, Error> {
            self.budget.spend(cost::OP_STEP)?;
            Ok(!counts(c, props(c)) || self.set.has(self.budget, face, c)?)
        };
        if let Some(cased) = self.out.cased.as_ref().filter(|_| upper) {
            for c in cased.within(cluster) {
                if !held(c.c)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        for c in cluster.of(self.input.chars) {
            if !held(c.c)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// 書体 `face` に、値の組 `style` の太字と斜体を合成するか（[`marks::EMBOLDEN`]・[`marks::SLANT`]）。
pub(super) fn synth_marks(face: Option<FaceStyle>, style: &TextStyle) -> u32 {
    let Some(face) = face else { return 0 };
    // 続けて組むかと同じく、f32 に丸めて比べる
    let bold = style.synth_weight && f64::from(single(style.weight)) > BOLD_ABOVE && !face.bold && !face.reached;
    let leans = match style.posture {
        Posture::Normal => false,
        Posture::Italic => true,
        Posture::Oblique => single(style.angle) != 0.0,
    };
    let slant = style.synth_style && leans && !face.sloped && !face.slants;
    (if bold { marks::EMBOLDEN } else { 0 }) | if slant { marks::SLANT } else { 0 }
}

/// 太字を合成しはじめる太さ（これを超える太さを求めたとき。Chrome と同じ）。
const BOLD_ABOVE: f64 = 500.0;

/// 字の並べ替えか、字の並びに応じた形の替えが要る文字の種類（v1 では並べ替えずに描いて警告する。ADR-14 (5)）。`hb-shape` 15.2.0 が、左から
/// 右の文で字を並べ替えたもの 36 と、子音の結びの形だけが要るテルグ文字・カンナダ文字と、U+10A3F の結びの並べ替えが要るカローシュティー文字。
#[rustfmt::skip]
pub(crate) static COMPLEX: [Script; 39] = Script::all_named(&[
    *b"Deva", *b"Beng", *b"Guru", *b"Gujr", *b"Orya", *b"Taml", *b"Telu", *b"Knda", *b"Mlym", *b"Sinh", *b"Tibt", *b"Mymr", *b"Khmr",
    *b"Bugi", *b"Bali", *b"Sund", *b"Lepc", *b"Cham", *b"Lana", *b"Java", *b"Mtei", *b"Kthi", *b"Cakm", *b"Shrd", *b"Takr", *b"Gran",
    *b"Sidd", *b"Sind", *b"Tirh", *b"Ahom", *b"Marc", *b"Newa", *b"Dogr", *b"Maka", *b"Nand", *b"Diak", *b"Kawi", *b"Tutg",
    *b"Khar",
]);

/// 字がつながる文字の種類（[`marks::CURSIVE`]。Chrome 159 で、173 種類に字の間を入れて読んだ）。
pub(crate) static CURSIVE: [Script; 7] =
    Script::all_named(&[*b"Arab", *b"Syrc", *b"Mong", *b"Phag", *b"Nkoo", *b"Mand", *b"Rohg"]);

/// 色の絵で描かれるはずの字か（警告だけに使う）：国旗の字、U+1F000 から先の絵文字、U+FE0F の付いた字、はじめから絵で描く決まりの、
/// それより前の字（emoji-data.txt 18.0.0 の Emoji_Presentation）。U+FE0E の付いた字は、白黒の字。
pub(crate) fn in_color(c: char, pictographic: bool, next: Option<char>) -> bool {
    match next {
        Some('\u{fe0e}') => return false,
        Some('\u{fe0f}') => return pictographic || matches!(c, '0'..='9' | '#' | '*'),
        _ => {}
    }
    matches!(c, '\u{1f1e6}'..='\u{1f1ff}')
        || (pictographic
            && (c >= '\u{1f000}'
                || matches!(
                    c,
                    '\u{231a}' | '\u{231b}' | '\u{23e9}'..='\u{23ec}' | '\u{23f0}' | '\u{23f3}'
                        | '\u{25fd}' | '\u{25fe}' | '\u{2614}' | '\u{2615}' | '\u{2648}'..='\u{2653}'
                        | '\u{267f}' | '\u{2693}' | '\u{26a1}' | '\u{26aa}' | '\u{26ab}' | '\u{26bd}'
                        | '\u{26be}' | '\u{26c4}' | '\u{26c5}' | '\u{26ce}' | '\u{26d4}' | '\u{26ea}'
                        | '\u{26f2}' | '\u{26f3}' | '\u{26f5}' | '\u{26fa}' | '\u{26fd}' | '\u{2705}'
                        | '\u{270a}' | '\u{270b}' | '\u{2728}' | '\u{274c}' | '\u{274e}'
                        | '\u{2753}'..='\u{2755}' | '\u{2757}' | '\u{2795}'..='\u{2797}' | '\u{27b0}'
                        | '\u{27bf}' | '\u{2b1b}' | '\u{2b1c}' | '\u{2b50}' | '\u{2b55}'
                )))
}

#[cfg(test)]
mod tests;
