//! 参照の辺・輪・展開の数・条件（architecture.md §4.3・FR-CO-05・FR-ST-05・FR-IN-08）。
//!
//! - 辺は保守的に張る（輪を見落とさない側に倒す）：要素 → 子（暗に。節の鎖）、`href`（use・feImage・グラデーション・
//!   pattern・textPath。tref は描かないので張らない：ADR-227 (8)。filter の href は Chrome がたどらないので張らない。ADR-198 (4)(g)）、受け継がない `url(#)`
//!   （clip-path・mask・filter）、受け継ぐ `url(#)`（fill・stroke・marker-start・marker-mid・marker-end。行きがけの順に
//!   最も近い祖先の指定を持ち、塗る要素と use・feImage から張る）
//! - 受け継がない参照は値ごとの並びの節（XML の節の数から後ろ）で共有する（ADR-81 (3)）。textPath の `href` は
//!   文字の辺で、輪にも展開にも入れない
//! - 輪は強連結成分（Tarjan。明示の積み上げ）で見つけ、輪のある成分の中の、文書の順に後ろ向きの参照の辺と並びの節に入る辺を
//!   取り除く（警告。1 度の歩き。取り除く辺はどれももとの図の輪の上にある。ADR-82 (2)）
//! - 展開の数：輪のない辺の上で、帰りがけの順に「展開したあとの要素の数」を飽和の足し算で求める（use・pattern・marker・
//!   clip-path・mask・filter の参照は、参照ごとに中身を数える。use の中身と marker の中の塗る要素は、塗りの参照先を
//!   その数の倍で数える。ADR-81 (1)・ADR-82 (1)）。子を描かない入れ物（defs・symbol・pattern・marker・
//!   clipPath・mask・グラデーション・filter など）の中身は、参照の辺で入ったときだけ数える（defs の中の use の鎖を、
//!   描かないのに n² に数えない）
//! - 条件（`requiredExtensions`・`systemLanguage`。`requiredFeatures` は無視する）が偽の要素と、`switch` で選ばれない子は
//!   描かない（その部分木ごと）。`switch` は条件の通る最初の子の要素を選ぶ
//! - 外の文書への参照（`#` で始まらない `href`・`url()`。`data:` を除く）は読まずに、読まなかった参照に載せる

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind, Lexer, decode_string, ident_is};
use crate::css::sheet::Sheet;
use crate::doc::ids::Ids;
use crate::error::Error;
use crate::mem::{Frozen, MVec, Memo, Plain, stable_sort, stable_sort_try};
use crate::style::cascade::{
    SRC_SHEET, SRC_STORE, Specified, Styles, WIDE_INHERIT, WIDE_INITIAL, WIDE_NONE, WIDE_UNSET,
};
use crate::style::props::lookup;
use crate::style::shadow::{Shadow, ShadowKey, Sweep, UseRoot, lang_attr, subtree_end};
use crate::style::subst::{ServerLink, UseLink};
use crate::xml::lex::{CALL_MATH, Span};
use crate::xml::{self, Attr, KIND_ELEMENT, NONE, NS_NONE, NS_SVG, NS_XLINK, Node, XmlDoc};

/// 自分の条件（`requiredExtensions`・`systemLanguage`）が偽。
pub(crate) const HIDDEN_SELF: u8 = 1;
/// 親の `switch` が選ばない（参照の辺で入れば描く。Chrome・usvg と同じ）。
pub(crate) const HIDDEN_SWITCH: u8 = 2;
/// use の中身（影の木）で親の `switch` が選ばない（影の木から消える要素を飛ばして選ぶ。Chrome と同じ。単位 B の 1 回目の
/// レビュー）。たどる段は use の中身でこちらを、文書の中では [`HIDDEN_SWITCH`] を使う。
pub(crate) const HIDDEN_SWITCH_USE: u8 = 4;

/// 辺の種類。
/// 中身を作らない `href`（グラデーション）
pub(crate) const EDGE_HREF: u8 = 0;
/// 中身を参照ごとに作る `href`（use・feImage・pattern。filter の href はたどらない：Chrome と同じ。ADR-198 (4)(g)）
pub(crate) const EDGE_USE: u8 = 9;
/// 文字の `href`（textPath の道。描き直さないので輪にも展開にも入れない。文書の 2 回目のレビュー）
pub(crate) const EDGE_TEXT: u8 = 10;
pub(crate) const EDGE_CLIP: u8 = 1;
pub(crate) const EDGE_MASK: u8 = 2;
pub(crate) const EDGE_FILTER: u8 = 3;
pub(crate) const EDGE_FILL: u8 = 4;
pub(crate) const EDGE_STROKE: u8 = 5;
pub(crate) const EDGE_MARKER_START: u8 = 6;
pub(crate) const EDGE_MARKER_MID: u8 = 7;
pub(crate) const EDGE_MARKER_END: u8 = 8;

/// 参照の辺。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Edge {
    pub(crate) target: u32,
    pub(crate) kind: u8,
    /// 輪になるので取り除いた（1。[`HELD`] は輪を取り除き終えるまでの印）
    pub(crate) removed: u8,
    pub(crate) pad: [u8; 2],
}

impl Plain for Edge {}

/// [`Edge::removed`] の印：[`restore_held`] が足した辺。足す前の図の輪を取り除き終えるまで、図に入れない。
const HELD: u8 = 2;

/// 覚え（警告か読まなかった参照）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RefNote {
    pub(crate) pos: u32,
    /// 読まなかった参照なら href の範囲（`src` の置き場の中。`escaped` なら CSS の escape を解いて報告する）
    pub(crate) href: Span,
    pub(crate) src: u8,
    pub(crate) unread: u8,
    pub(crate) escaped: u8,
    pub(crate) pad: u8,
}

impl Plain for RefNote {}

/// 参照の表。
#[derive(Debug)]
#[allow(dead_code, reason = "展開の数と辺は estimate_build・木を作る段・needs から使う")]
pub(crate) struct Refs {
    /// 節ごとの辺の始まり（節の数 ＋ 1）
    pub(crate) start: Frozen<u32>,
    pub(crate) edges: Frozen<Edge>,
    /// 節ごとの、自分の印（祖先からは受け継がない。たどる側が道に沿って受け継ぐ）：`HIDDEN_SELF`（自分の条件が偽。
    /// どの文脈でも描かない）・`HIDDEN_SWITCH`（親の switch が選ばない。参照の辺で入ったときは効かない。文書の 1 回目の
    /// レビュー）
    pub(crate) hidden: Frozen<u8>,
    /// 節ごとの、受け継がない参照（1 clip-path・2 mask・4 filter）の `inherit` の印（どれかの文脈で。木を作る段が、
    /// display: contents の use の中身が use の url の効果を受け継ぐかを見る）
    pub(crate) inherit_bits: Frozen<u8>,
    /// 根から展開したあとの要素の数（飽和する）
    pub(crate) instances: u64,
    /// 木を作る段の見積もり（ADR-93）
    pub(crate) weights: crate::doc::weights::BuildWeights,
    /// 輪の警告と、読まなかった参照（位置の順）
    pub(crate) notes: Frozen<RefNote>,
    /// 節ごとの、木を作る段が型紙にする clipPath・mask など（`walk::WANT_ROOT`）・feImage の参照先（`walk::WANT_IMAGE`）と
    /// そこへの道（`walk::WANT_PATH`）の印。展開の数えが届いた要素の参照（輪として取り除いた辺を除く）の行き先と、その祖先
    /// （ADR-123・M4 の単位 C2）
    pub(crate) wants: Frozen<u8>,
}

impl Refs {
    pub(crate) fn bytes(&self) -> u64 {
        [
            self.start.bytes(),
            self.edges.bytes(),
            self.hidden.bytes(),
            self.inherit_bits.bytes(),
            self.notes.bytes(),
            self.wants.bytes(),
        ]
        .iter()
        .fold(0u64, |a, &b| a.saturating_add(b))
    }

    /// 節 `n` の辺。
    #[allow(dead_code, reason = "木を作る段と needs から使う")]
    pub(crate) fn of(&self, n: u32) -> &[Edge] {
        let s = self.start.as_slice();
        let a = s.get(n as usize).copied().unwrap_or(0) as usize;
        let b = s.get((n as usize).saturating_add(1)).copied().unwrap_or(0) as usize;
        self.edges.as_slice().get(a..b).unwrap_or(&[])
    }
}

/// `href` で中身を参照する要素。
fn href_element(local: &[u8]) -> bool {
    matches!(local, b"use" | b"feImage" | b"linearGradient" | b"radialGradient" | b"pattern" | b"textPath")
}

/// 塗りの辺を張る要素（図形・文字。文字の中の `a` は [`IN_TEXT`] で見る。use・feImage は中身が use の文脈で受け継ぐので塗る要素とみなす）。
fn paints(local: &[u8]) -> bool {
    matches!(
        local,
        b"rect"
            | b"circle"
            | b"ellipse"
            | b"line"
            | b"polyline"
            | b"polygon"
            | b"path"
            | b"text"
            | b"tspan"
            | b"textPath"
            | b"use"
            | b"feImage"
    )
}

/// marker を付ける要素。
pub(crate) fn markable(local: &[u8]) -> bool {
    // 図形のすべて（SVG 2・resvg と同じ。Chrome は path・line・polyline・polygon だけ。ADR-87 (3)）と、中身が受け継ぐ use・feImage
    matches!(
        local,
        b"rect" | b"circle" | b"ellipse" | b"line" | b"polyline" | b"polygon" | b"path" | b"use" | b"feImage"
    )
}

/// 受け継ぐ参照のプロパティ（順は INH_KINDS と同じ）。
const INH_PROPS: [&[u8]; 5] = [b"fill", b"stroke", b"marker-start", b"marker-mid", b"marker-end"];
const INH_KINDS: [u8; 5] = [EDGE_FILL, EDGE_STROKE, EDGE_MARKER_START, EDGE_MARKER_MID, EDGE_MARKER_END];

/// 引く前の印（受け継ぐ参照の規則の値の、引いた先の覚え）。
const UNRESOLVED: u32 = u32::MAX - 1;

/// 並べて、同じ値を除く（残した数を返す）。
fn sort_dedup<T: Plain + Ord>(budget: &Budget<'_>, v: &mut MVec<'_, T>) -> Result<usize, Error> {
    stable_sort(budget, v.as_mut_slice(), |a, b| a < b)?;
    let mut keep = 0usize;
    for k in 0..v.len() {
        budget.spend(cost::OP_STEP)?;
        let Some(x) = v.get(k).copied() else { break };
        if keep > 0 && v.get(keep.saturating_sub(1)).copied() == Some(x) {
            continue;
        }
        if let Some(y) = v.get_mut(keep) {
            *y = x;
        }
        keep = keep.saturating_add(1);
    }
    v.truncate(keep);
    Ok(keep)
}

/// 受け継がない参照（clip-path・mask・filter）の並びの節（値ごとに 1 つ。節の番号は XML の節の数 ＋ 並びの番号）。
/// 要素は並びの節へ 1 本の辺を張り、並びの節が参照先へ辺を張る（`inherit` は親の並びを指し、規則の値は当たる要素で
/// 共有する。辺の数を要素の数と値の長さの和に比例させる。文書の 2 回目のレビュー）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ListRec {
    /// 並びの辺（`ledges` の中の始まりと数）
    start: u32,
    len: u32,
    /// 最初に使った要素の位置（輪の警告の位置）
    pos: u32,
    resolved: u8,
    pad: [u8; 3],
}

impl Plain for ListRec {}

/// 節ごとの、受け継がない参照の並び（clip-path・mask・filter の順。なければ NONE）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Lists {
    t: [u32; 3],
}

impl Plain for Lists {}

/// 節ごとの受け継ぐ参照（参照先の節。なければ NONE）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Inherited {
    t: [u32; 5],
    /// いる所の印（[`IN_CLIP`]・[`IN_TEXT`]。影の木では影の道の上で）
    place: u32,
}

/// clipPath の中（clipPath 自身の子孫。clip は形だけを使うので塗りと線の辺を張らない：ありもしない輪で参照を取り除かない。Chrome と
/// 同じ。ADR-149）。
const IN_CLIP: u32 = 1;
/// `text` の中（字を持つ `a` は塗りを使う。文字の外の `a` は塗らない）。
const IN_TEXT: u32 = 2;

impl Plain for Inherited {}

/// 1 つの文脈の、節の受け継ぎの状態（受け継ぐ参照の先と、受け継がない参照の並び）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct CtxState {
    inh: Inherited,
    lists: Lists,
}

impl Plain for CtxState {}

impl CtxState {
    const EMPTY: CtxState = CtxState { inh: Inherited { t: [NONE; 5], place: 0 }, lists: Lists { t: [NONE; 3] } };
}

/// 影の根 `r` の文脈の、節 `i` の親の状態（影の根そのものは影の根の子で、受け継ぐものは use の辺が持つので空）。
fn ctx_parent(shadow: &Shadow, sstate: &[CtxState], r: u32, i: u32, parent: u32) -> CtxState {
    let Some(root) = shadow.roots.as_slice().get(r as usize) else { return CtxState::EMPTY };
    if i == root.node || parent == NONE || parent < root.node || parent >= root.end {
        return CtxState::EMPTY;
    }
    let at = (root.index as usize).saturating_add(parent.saturating_sub(root.node) as usize);
    sstate.get(at).copied().unwrap_or(CtxState::EMPTY)
}

/// 影の根 `r` の文脈の、節 `i` の状態を置く。
fn ctx_set(shadow: &Shadow, sstate: &mut [CtxState], r: u32, i: u32, st: CtxState) {
    let Some(root) = shadow.roots.as_slice().get(r as usize) else { return };
    if i < root.node || i >= root.end {
        return;
    }
    let at = (root.index as usize).saturating_add(i.saturating_sub(root.node) as usize);
    if let Some(x) = sstate.get_mut(at) {
        *x = st;
    }
}

/// 指定の値を持たない節（文字の節・SVG でない要素）：影の木の文脈ごとに、親の受け継ぐ参照をそのまま渡す。
fn pass_through(
    shadow: &Shadow,
    sstate: &mut [CtxState],
    active: &[u32],
    i: u32,
    parent: u32,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    for &r in active {
        shadow.pay_context(budget)?;
        let p = ctx_parent(shadow, sstate, r, i, parent);
        ctx_set(shadow, sstate, r, i, CtxState { inh: p.inh, lists: Lists { t: [NONE; 3] } });
    }
    Ok(())
}

/// 節ごとに 1 度だけ引いた値（属性と style 属性の宣言の置き場の位置・プロパティと、引いた先か並びの番号）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SpecHit {
    start: u32,
    prop: u16,
    src: u8,
    pad: u8,
    result: u32,
}

impl Plain for SpecHit {}

impl SpecHit {
    fn of(s: &Specified, result: u32) -> SpecHit {
        SpecHit { start: s.value.start, prop: s.prop, src: s.src, pad: 0, result }
    }
}

/// 節の覚え `cache` から、宣言 `s` の引いた結果を探す（覚えごとに払う。覚えは節の宣言の数まで）。
fn find_hit(cache: &MVec<'_, SpecHit>, s: &Specified, budget: &Budget<'_>) -> Result<Option<u32>, Error> {
    for h in cache.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if h.start == s.value.start && h.prop == s.prop && h.src == s.src {
            return Ok(Some(h.result));
        }
    }
    Ok(None)
}

/// 取っておいた塗りの辺の鍵の印（[`edge_key`] の種類に足す）。
const HELD_KEY: u8 = 0x80;

/// 辺の重なりを除く鍵（参照先と種類）。
fn edge_key(e: Edge) -> u64 {
    (u64::from(e.target) << 8) | u64::from(e.kind)
}

/// 鍵を並べた表に足す（あれば偽）。2 分で探し、差し込みのずらしを払う。
fn add_edge_key(keys: &mut MVec<'_, u64>, e: Edge, budget: &Budget<'_>) -> Result<bool, Error> {
    let key = edge_key(e);
    let k = crate::mem::lower_bound_try(budget, keys.as_slice(), |&x| Ok(x < key))?;
    if keys.get(k) == Some(&key) {
        return Ok(false);
    }
    keys.insert(k, key)?;
    Ok(true)
}

/// 辺を足す（影の木の文脈 `in_shadow` なら、節の辺の鍵 `keys` にある辺は足さない。影の木の文脈の辺を重ねない）。
fn push_edge(
    edges: &mut MVec<'_, Edge>,
    keys: &mut MVec<'_, u64>,
    in_shadow: bool,
    e: Edge,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if in_shadow && !add_edge_key(keys, e, budget)? {
        return Ok(());
    }
    edges.push(e)
}

/// 読む口の共通の部分。
struct Cx<'a, 'b> {
    doc: &'a XmlDoc,
    input: &'a [u8],
    ids: &'a Ids,
    budget: &'b Budget<'b>,
    scratch: MVec<'b, u8>,
}

impl Cx<'_, '_> {
    /// 参照の文字列（`raw` は置き場の中の生の範囲、`escaped` なら CSS の escape を解く）を引く。`#id` なら参照先の節、
    /// 外の文書なら読まなかった参照に載せる（`data:` と空は何もしない）。
    fn resolve(
        &mut self,
        buf: &[u8],
        raw: Span,
        escaped: bool,
        src: u8,
        pos: u32,
        notes: &mut MVec<'_, RefNote>,
    ) -> Result<Option<u32>, Error> {
        self.scratch.clear();
        if escaped {
            for c in decode_string(buf, raw, self.budget) {
                let (b, n) = crate::css::select::utf8_pub(c?);
                self.scratch.append_slice(b.get(..n).unwrap_or(&[]))?;
            }
        } else {
            self.scratch.append_slice(raw.of(buf))?;
        }
        let v = super::trim_ws(self.scratch.as_slice(), self.budget)?;
        if let Some(id) = v.strip_prefix(b"#") {
            return self.ids.find(self.doc, self.input, id, self.budget);
        }
        if v.is_empty() || crate::image::data_url::is_data(v, self.budget)? {
            return Ok(None);
        }
        // 外の文書：読まない（範囲は置き場の中の生のもの。報告は解いた形にする）
        notes.push(RefNote { pos, href: raw, src, unread: 1, escaped: u8::from(escaped), pad: 0 })?;
        Ok(None)
    }

    /// 指定の値の中の url（url の字句と `url("…")`）ごとに `f` を呼ぶ（字句を払いながら読む）。
    fn urls(&self, buf: &[u8], value: Span, f: &mut dyn FnMut(Span, bool) -> Result<(), Error>) -> Result<(), Error> {
        let mut lex = Lexer::over(buf, value, self.budget);
        let mut in_url_fn = false;
        loop {
            let t = lex.next()?;
            match t.kind {
                Kind::Eof => return Ok(()),
                Kind::Url => f(t.inner, t.escaped)?,
                Kind::Function => in_url_fn = ident_is(buf, t.inner, t.escaped, b"url"),
                Kind::Str if in_url_fn => {
                    f(t.inner, t.escaped)?;
                    in_url_fn = false;
                }
                Kind::Whitespace => {}
                _ => in_url_fn = false,
            }
        }
    }
}

/// 受け継がない参照の置き場（0 clip-path・1 mask・2 filter）の inherit の印。
fn slot_bit(slot: usize) -> u8 {
    match slot {
        0 => 1,
        1 => 2,
        2 => 4,
        _ => 0,
    }
}

/// 展開した値（[`Specified::expanded`]）の鍵：置き場・範囲・引く種類（同じ範囲を、どの要素のどのプロパティも指しうる。規則の値の「始まりの
/// 位置が同じなら、同じ宣言の同じプロパティ」は成り立たない）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ValueKey {
    src: u8,
    /// 受け継がない参照は 0〜2（clip-path・mask・filter）、受け継ぐ参照は [`WANT_PAINT`]・[`WANT_MARKER`]
    want: u8,
    pad: u16,
    start: u32,
    end: u32,
}

impl Plain for ValueKey {}

const WANT_PAINT: u8 = 0;
const WANT_MARKER: u8 = 1;

impl ValueKey {
    fn of(s: &Specified, want: u8) -> ValueKey {
        ValueKey { src: s.src, want, pad: 0, start: s.value.start, end: s.value.end }
    }
}

/// 当たる要素で共有する値の鍵（並べて重なりを除いたもの）。規則の値は置き場の位置、展開した値は [`ValueKey`]。番号は、規則の値の
/// 後ろに展開した値が続く。
struct SharedValues<'b> {
    /// 受け継がない参照（clip-path・mask・filter）
    plain: MVec<'b, u32>,
    plain_n: usize,
    expanded: MVec<'b, ValueKey>,
    /// 受け継ぐ参照（塗り・marker）
    inherited: MVec<'b, u32>,
    inherited_n: usize,
    inh_expanded: MVec<'b, ValueKey>,
}

impl SharedValues<'_> {
    /// 受け継がない参照（`slot` は 0 clip-path・1 mask・2 filter）の値の番号（共有しない値なら None）。
    fn plain_no(&self, s: &Specified, slot: usize, budget: &Budget<'_>) -> Result<Option<usize>, Error> {
        if s.expanded() {
            let key = ValueKey::of(s, slot as u8);
            let k = crate::mem::lower_bound_try(budget, self.expanded.as_slice(), |x| Ok(*x < key))?;
            return Ok(Some(self.plain_n.saturating_add(k)));
        }
        if s.src != SRC_SHEET {
            return Ok(None);
        }
        Ok(Some(crate::mem::lower_bound_try(budget, self.plain.as_slice(), |&k| Ok(k < s.value.start))?))
    }

    /// 受け継ぐ参照（`k` は [`INH_PROPS`] の番号）の値の番号（共有しない値なら None）。
    fn inherited_no(&self, s: &Specified, k: usize, budget: &Budget<'_>) -> Result<Option<usize>, Error> {
        if s.expanded() {
            let key = ValueKey::of(s, want_of(k));
            let k = crate::mem::lower_bound_try(budget, self.inh_expanded.as_slice(), |x| Ok(*x < key))?;
            return Ok(Some(self.inherited_n.saturating_add(k)));
        }
        if s.src != SRC_SHEET {
            return Ok(None);
        }
        Ok(Some(crate::mem::lower_bound_try(budget, self.inherited.as_slice(), |&x| Ok(x < s.value.start))?))
    }
}

/// 展開した値の並びのまとめ：`use` ごとに展開した値は、参照先が同じでも置き場の位置が違う。要素からの辺の数が `use` の数だけ増えない
/// よう（部品の要素の展開の数が、使う回数の 2 乗になる）、種類と参照先の同じ並びは、先に解いた並びの番号を使う。
struct SameLists<'b> {
    /// 展開した値（[`SharedValues::expanded`] の順）ごとの、使う並びの番号（参照先のない並びは NONE：辺を張らない）
    no: MVec<'b, u32>,
    /// 種類と参照先の並びから、先に解いた並びの番号へ
    seen: Memo<'b, u32>,
    key: MVec<'b, u32>,
}

impl<'b> SameLists<'b> {
    fn new(n: usize, budget: &'b Budget<'b>) -> Result<SameLists<'b>, Error> {
        let mut no = MVec::with_capacity(budget, n)?;
        no.resize_to(n, NONE)?;
        Ok(SameLists { no, seen: Memo::new(budget), key: MVec::new(budget) })
    }

    /// `k` 番目の展開した値の、いま解いた並び `id`（種類 `kind`・参照先の辺 `targets`）を覚える。戻すのは、先に解いた並びを
    /// 使うか（この並びの辺は要らない）。
    fn add(&mut self, k: usize, id: usize, kind: u8, targets: &[Edge], budget: &Budget<'_>) -> Result<bool, Error> {
        if targets.is_empty() {
            return Ok(false);
        }
        // 順と重なりごと比べる（`url(#a) url(#a)` は効果を 2 つ積む）
        self.key.clear();
        self.key.push(u32::from(kind))?;
        for e in targets {
            budget.spend(cost::OP_STEP)?;
            self.key.push(e.target)?;
        }
        let (no, again) = match self.seen.get(self.key.as_slice())? {
            Some(no) => (no, true),
            None => {
                let no = u32::try_from(id).unwrap_or(NONE);
                self.seen.put(no)?;
                (no, false)
            }
        };
        if let Some(x) = self.no.get_mut(k) {
            *x = no;
        }
        Ok(again)
    }
}

/// 受け継ぐ参照 `k`（[`INH_PROPS`] の番号）の引く種類。
fn want_of(k: usize) -> u8 {
    if k < 2 { WANT_PAINT } else { WANT_MARKER }
}

/// 規則の値と展開した値のうち、受け継がない参照（`plain`）のものと受け継ぐ参照（`inherited`）のものを集める。
fn shared_values<'b>(
    styles: &Styles,
    n: usize,
    plain: [Option<u16>; 3],
    inherited: &[Option<u16>; 5],
    budget: &'b Budget<'b>,
) -> Result<SharedValues<'b>, Error> {
    let mut out = SharedValues {
        plain: MVec::new(budget),
        plain_n: 0,
        expanded: MVec::new(budget),
        inherited: MVec::new(budget),
        inherited_n: 0,
        inh_expanded: MVec::new(budget),
    };
    let mut add = |sp: &Specified| -> Result<(), Error> {
        budget.spend(cost::OP_STEP)?;
        let p = Some(sp.prop);
        let expanded = sp.expanded();
        if (sp.src != SRC_SHEET && !expanded) || sp.wide != WIDE_NONE {
            return Ok(());
        }
        if let Some(k) = plain.iter().position(|&x| x == p) {
            if expanded {
                out.expanded.push(ValueKey::of(sp, k as u8))?;
            } else {
                out.plain.push(sp.value.start)?;
            }
        } else if let Some(k) = inherited.iter().position(|&x| x == p) {
            if expanded {
                out.inh_expanded.push(ValueKey::of(sp, want_of(k)))?;
            } else {
                out.inherited.push(sp.value.start)?;
            }
        }
        Ok(())
    };
    for i in 0..n {
        // 指定のない節（文字の節など）も 1 つずつ払う（文書の 3 回目のレビュー）
        budget.spend(cost::OP_STEP)?;
        for sp in styles.of(i as u32) {
            add(sp)?;
        }
    }
    // use の中身の影の木の指定の値も（ADR-114 (8)）
    for sp in styles.shadow.specs.as_slice() {
        add(sp)?;
    }
    out.plain_n = sort_dedup(budget, &mut out.plain)?;
    out.inherited_n = sort_dedup(budget, &mut out.inherited)?;
    if !out.expanded.is_empty() {
        sort_dedup(budget, &mut out.expanded)?;
    }
    if !out.inh_expanded.is_empty() {
        sort_dedup(budget, &mut out.inh_expanded)?;
    }
    Ok(out)
}

/// use の参照先（[`build`] の use の `href` の辺と同じ解き方：`href`、なければ `xlink:href`。種類の合う要素）。
fn use_target(cx: &mut Cx<'_, '_>, notes: &mut MVec<'_, RefNote>, node: &Node) -> Result<Option<u32>, Error> {
    if node.kind != KIND_ELEMENT || node.ns != NS_SVG || node.local.of(cx.input) != b"use" {
        return Ok(None);
    }
    href_target(cx, notes, node, b"use")
}

/// 要素 `local` の、`href`（なければ `xlink:href`）の参照先（種類の合う要素）。
fn href_target(
    cx: &mut Cx<'_, '_>,
    notes: &mut MVec<'_, RefNote>,
    node: &Node,
    local: &[u8],
) -> Result<Option<u32>, Error> {
    let (doc, input) = (cx.doc, cx.input);
    let Some(a) = href_attr(doc, input, node, cx.budget)? else { return Ok(None) };
    let (buf, span, src) = attr_buf(doc, input, a);
    notes.clear();
    Ok(cx
        .resolve(buf, span, false, src, node.pos, notes)?
        .filter(|&t| target_kind_ok(doc.nodes.as_slice(), input, t, href_targets(local))))
}

/// `href`、なければ `xlink:href`。
fn href_attr<'d>(doc: &'d XmlDoc, input: &[u8], node: &Node, budget: &Budget<'_>) -> Result<Option<&'d Attr>, Error> {
    Ok(match doc.find_attr(input, node, NS_NONE, b"href", budget)? {
        Some(a) => Some(a),
        None => doc.find_attr(input, node, NS_XLINK, b"href", budget)?,
    })
}

/// `var()` の展開の材料になる `href` の行き先（`var()` のある文書だけが使う。`style::subst`）。
pub(crate) struct SubstLinks<'b> {
    /// `use` と参照先（`use` の節の順）
    pub(crate) uses: MVec<'b, UseLink>,
    /// feImage の参照先（節の昇順。同じ節が重なりうる）
    pub(crate) images: MVec<'b, u32>,
    /// グラデーションと pattern の要素と、同じ種類の参照先（節の順）
    pub(crate) servers: MVec<'b, ServerLink>,
}

pub(crate) fn subst_links<'b>(
    doc: &XmlDoc,
    input: &[u8],
    ids: &Ids,
    budget: &'b Budget<'b>,
) -> Result<SubstLinks<'b>, Error> {
    let mut cx = Cx { doc, input, ids, budget, scratch: MVec::new(budget) };
    let mut notes: MVec<'_, RefNote> = MVec::new(budget);
    let mut out = SubstLinks { uses: MVec::new(budget), images: MVec::new(budget), servers: MVec::new(budget) };
    for (i, node) in doc.nodes.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if node.kind != KIND_ELEMENT || node.ns != NS_SVG {
            continue;
        }
        let local = node.local.of(input);
        match local {
            b"use" => {
                if let Some(target) = use_target(&mut cx, &mut notes, node)? {
                    out.uses.push(UseLink { node: i as u32, target, end: subtree_end(doc, target, budget)? })?;
                }
            }
            b"feImage" => {
                let Some(a) = href_attr(doc, input, node, budget)? else { continue };
                let (buf, span, src) = attr_buf(doc, input, a);
                notes.clear();
                if starts_with_hash(span.of(buf), budget)?
                    && let Some(t) = cx.resolve(buf, span, false, src, node.pos, &mut notes)?
                {
                    out.images.push(t)?;
                }
            }
            b"linearGradient" | b"radialGradient" | b"pattern" => {
                let target = href_target(&mut cx, &mut notes, node, local)?.unwrap_or(NONE);
                out.servers.push(ServerLink { node: i as u32, target })?;
            }
            _ => {}
        }
    }
    stable_sort(budget, out.images.as_mut_slice(), |a, b| a < b)?;
    Ok(out)
}

/// 言語の属性とその値の代表。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct LangCanon {
    attr: u32,
    canon: u32,
}

impl Plain for LangCanon {}

/// 同じ値の言語の属性の群（値の順に並べた並びの中の始まりと数、`:lang()` のどれかに当たるか）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct LangGroup {
    first: u32,
    len: u32,
    any: u8,
    pad: [u8; 3],
}

impl Plain for LangGroup {}

/// 言語の属性（`xml:lang` と SVG の要素の `lang`）の代表：規則の並びの `:lang()` への当たり方が同じ属性は、文書の順で最初の
/// 属性を代表にし、どれにも当たらない属性は言語なし（NONE）と同じにする（影の木の照らし方が同じ。言語の数だけ影の根を
/// 作らない。単位 B の 1・2 回目のレビュー）。属性の番号の順。属性と `:lang()` ごとに払う。
fn lang_canon<'b>(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    budget: &'b Budget<'b>,
) -> Result<MVec<'b, LangCanon>, Error> {
    let mut all: MVec<'b, u32> = MVec::new(budget);
    for n in doc.nodes.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if n.kind != KIND_ELEMENT {
            continue;
        }
        for k in n.attrs.start..n.attrs.end {
            budget.spend(cost::OP_STEP)?;
            let Some(a) = doc.attrs.as_slice().get(k as usize) else { break };
            let lang = a.local.of(input) == b"lang" && (a.ns == xml::NS_XML || (a.ns == NS_NONE && n.ns == NS_SVG));
            if lang {
                all.push(k)?;
            }
        }
    }
    let value = |k: u32| doc.attrs.as_slice().get(k as usize).map_or(&[][..], |a| doc.value(input, a));
    // 値の順（同じ値は文書の順のまま）に並べ、値ごとに 1 度だけ当たり方を求める（単位 B の 3 回目のレビュー）
    stable_sort_try(budget, all.as_mut_slice(), |x, y| {
        Ok(crate::mem::bytes_cmp(budget, value(*x), value(*y))? == core::cmp::Ordering::Less)
    })?;
    let ranges = crate::css::matcher::lang_ranges(sheet, budget)?;
    let width = ranges.len();
    // 値の群（`all` の中の始まりと数、どれかに当たるか）と、群ごとの当たり方（`width` バイトずつ）
    let mut groups: MVec<'b, LangGroup> = MVec::new(budget);
    let mut sigs: MVec<'b, u8> = MVec::new(budget);
    for (j, &k) in all.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let same = match groups.last() {
            Some(g) => {
                let head = all.get(g.first as usize).copied().unwrap_or(NONE);
                crate::mem::bytes_eq(budget, value(head), value(k))?
            }
            None => false,
        };
        if same {
            if let Some(g) = groups.last_mut() {
                g.len = g.len.saturating_add(1);
            }
            continue;
        }
        let any = crate::css::matcher::lang_signature(sheet, ranges.as_slice(), value(k), &mut sigs, budget)?;
        groups.push(LangGroup { first: j as u32, len: 1, any: u8::from(any), pad: [0; 3] })?;
    }
    let sig = |g: usize| {
        sigs.as_slice().get(g.saturating_mul(width)..g.saturating_add(1).saturating_mul(width)).unwrap_or(&[])
    };
    // 当たり方の順に群を並べ、続く同じ当たり方の群を 1 つにまとめる（代表はまとまりの中の最も小さい属性の番号。群の頭は
    // 群の中で最も小さい）
    let mut order: MVec<'b, u32> = MVec::with_capacity(budget, groups.len())?;
    for g in 0..groups.len() {
        budget.spend(cost::OP_STEP)?;
        order.push(g as u32)?;
    }
    stable_sort_try(budget, order.as_mut_slice(), |x, y| {
        Ok(crate::mem::bytes_cmp(budget, sig(*x as usize), sig(*y as usize))? == core::cmp::Ordering::Less)
    })?;
    let mut out: MVec<'b, LangCanon> = MVec::with_capacity(budget, all.len())?;
    let os = order.as_slice();
    let mut i = 0usize;
    while i < os.len() {
        // 同じ当たり方の続き [i, j)
        let mut j = i.saturating_add(1);
        let gi = os.get(i).copied().unwrap_or(0) as usize;
        while let Some(&gj) = os.get(j) {
            budget.spend(cost::OP_STEP)?;
            if !crate::mem::bytes_eq(budget, sig(gi), sig(gj as usize))? {
                break;
            }
            j = j.saturating_add(1);
        }
        let run = os.get(i..j).unwrap_or(&[]);
        let any = groups.get(gi).is_some_and(|g| g.any != 0);
        let mut canon = NONE;
        if any {
            for &g in run {
                budget.spend(cost::OP_STEP)?;
                let head = groups.get(g as usize).and_then(|x| all.get(x.first as usize)).copied().unwrap_or(NONE);
                canon = canon.min(head);
            }
        }
        for &g in run {
            let Some(x) = groups.get(g as usize).copied() else { continue };
            for k in x.first..x.first.saturating_add(x.len) {
                budget.spend(cost::OP_STEP)?;
                if let Some(&attr) = all.get(k as usize) {
                    out.push(LangCanon { attr, canon })?;
                }
            }
        }
        i = j;
    }
    stable_sort(budget, out.as_mut_slice(), |a, b| a.attr < b.attr)?;
    Ok(out)
}

/// 影の木の計画（ADR-114 (8)）：use の中身の影の根の鍵（参照先と、`lang` なら use の側から受け継ぐ言語の属性。鍵の順）と、
/// use ごとの、use のいる文脈（影の根の番号。文書は NONE）から引く影の根の表（文脈・use の節の順）。文書の use から始め、
/// 鍵ごとに 1 度だけ参照先の部分木の use を見て、入れ子の use の鍵を足していく（鍵の数は参照先の数 ×（言語の属性の数 ＋
/// 1）まで）。
pub(crate) fn shadow_plan<'b>(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    ids: &Ids,
    lang: bool,
    budget: &'b Budget<'b>,
) -> Result<(MVec<'b, ShadowKey>, MVec<'b, UseRoot>), Error> {
    /// 鍵で書いた use の表の行。
    #[repr(C)]
    #[derive(Debug, Clone, Copy)]
    struct Raw {
        ctx: ShadowKey,
        node: u32,
        target: ShadowKey,
    }
    impl Plain for Raw {}
    const DOC: ShadowKey = ShadowKey { node: NONE, lang: NONE };
    let nodes = doc.nodes.as_slice();
    let mut cx = Cx { doc, input, ids, budget, scratch: MVec::new(budget) };
    let mut notes: MVec<'_, RefNote> = MVec::new(budget);
    let mut keys: crate::mem::SortedVec<'_, ShadowKey> = crate::mem::SortedVec::new(budget);
    let mut work: MVec<'_, ShadowKey> = MVec::new(budget);
    let mut raw: MVec<'_, Raw> = MVec::new(budget);
    // 言語の属性は値ごとの代表にする（同じ値の言語の use は影の根を共有する。単位 B の 1 回目のレビュー）
    let canon = if lang { lang_canon(doc, input, sheet, budget)? } else { MVec::new(budget) };
    let canon_of = |a: u32| -> Result<u32, Error> {
        if a == NONE {
            return Ok(NONE);
        }
        let k = crate::mem::lower_bound_try(budget, canon.as_slice(), |x| Ok(x.attr < a))?;
        Ok(canon.get(k).filter(|x| x.attr == a).map_or(a, |x| x.canon))
    };
    // 文書の文脈の use（言語は use と祖先から）
    for (i, node) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let Some(t) = use_target(&mut cx, &mut notes, node)? else { continue };
        let l = if lang { canon_of(lang_attr(doc, input, i as u32, NONE, NONE, budget)?)? } else { NONE };
        let k = ShadowKey { node: t, lang: l };
        if keys.insert_unique(k)? {
            work.push(k)?;
        }
        raw.push(Raw { ctx: DOC, node: i as u32, target: k })?;
    }
    // 影の木の中の use（言語は use と、参照先までの祖先から。なければ影の根の言語）
    while let Some(k) = work.pop() {
        let end = subtree_end(doc, k.node, budget)?;
        for i in k.node..end {
            budget.spend(cost::OP_STEP)?;
            let Some(node) = nodes.get(i as usize) else { break };
            let Some(t) = use_target(&mut cx, &mut notes, node)? else { continue };
            let l = if lang { canon_of(lang_attr(doc, input, i, k.node, k.lang, budget)?)? } else { NONE };
            let k2 = ShadowKey { node: t, lang: l };
            if keys.insert_unique(k2)? {
                work.push(k2)?;
            }
            raw.push(Raw { ctx: k, node: i, target: k2 })?;
        }
    }
    drop((cx, notes, work, canon));
    // 鍵を番号に直す（鍵はみな表にある）
    let roots = keys.as_slice();
    let find = |k: ShadowKey| -> Result<u32, Error> {
        if k == DOC {
            return Ok(NONE);
        }
        Ok(crate::mem::lower_bound_try(budget, roots, |x| Ok(*x < k))? as u32)
    };
    let mut uses: MVec<'b, UseRoot> = MVec::with_capacity(budget, raw.len())?;
    for r in raw.as_slice() {
        budget.spend(cost::OP_STEP)?;
        uses.push(UseRoot { ctx: find(r.ctx)?, node: r.node, root: find(r.target)?, pad: 0 })?;
    }
    drop(raw);
    stable_sort(budget, uses.as_mut_slice(), |a, b| (a.ctx, a.node) < (b.ctx, b.node))?;
    let mut out: MVec<'b, ShadowKey> = MVec::with_capacity(budget, roots.len())?;
    out.append_slice(roots)?;
    Ok((out, uses))
}

/// 層の順だけが違うとき（[`crate::css::matcher::Context::Layers`]）の影の木の計画：当たる規則はどの写しでも同じなので、影の根は
/// 外側の参照先だけにし、その中の入れ子の参照先は外側の根の表を使う。根の範囲が重ならないので、照らし直す手間は文書の大きさに
/// 比例する（参照先ごとに根を持つと、入れ子の参照先で深さ × 節になる）。返すものは [`shadow_plan`] のものと、写しに残る節の印（参照先
/// から、写しで消えない要素だけをたどって届く節。照らすのはこの節だけ）。
#[allow(clippy::type_complexity, reason = "鍵・表・印の組")]
pub(crate) fn layer_plan<'b>(
    doc: &XmlDoc,
    input: &[u8],
    ids: &Ids,
    budget: &'b Budget<'b>,
) -> Result<(MVec<'b, ShadowKey>, MVec<'b, UseRoot>, MVec<'b, u8>), Error> {
    let mut cx = Cx { doc, input, ids, budget, scratch: MVec::new(budget) };
    let mut notes: MVec<'_, RefNote> = MVec::new(budget);
    // use と参照先（`root` に参照先の節を置く。use の節の順）
    let mut pairs: MVec<'_, UseRoot> = MVec::new(budget);
    let mut targets: MVec<'_, u32> = MVec::new(budget);
    for (i, node) in doc.nodes.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if let Some(t) = use_target(&mut cx, &mut notes, node)? {
            pairs.push(UseRoot { ctx: NONE, node: i as u32, root: t, pad: 0 })?;
            targets.push(t)?;
        }
    }
    stable_sort(budget, targets.as_mut_slice(), |a, b| a < b)?;
    let mut keys: MVec<'b, ShadowKey> = MVec::new(budget);
    let mut ends: MVec<'_, u32> = MVec::new(budget);
    for &t in targets.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if ends.last().is_none_or(|&e| e <= t) {
            ends.push(subtree_end(doc, t, budget)?)?;
            keys.push(ShadowKey { node: t, lang: NONE })?;
        }
    }
    // 節を含む根（なければ NONE）
    let cover = |x: u32| -> Result<u32, Error> {
        let k = crate::mem::lower_bound_try(budget, keys.as_slice(), |r| Ok(r.node <= x))?;
        let Some(k) = k.checked_sub(1) else { return Ok(NONE) };
        Ok(if ends.get(k).is_some_and(|&e| x < e) { k as u32 } else { NONE })
    };
    // 影の根の中の use（根も use も節の順なので、文脈・use の順になる）と、文書の use（文脈は NONE で、いちばん後ろ）
    let mut uses: MVec<'b, UseRoot> = MVec::with_capacity(budget, pairs.len().saturating_mul(2))?;
    for inside in [true, false] {
        for p in pairs.as_slice() {
            budget.spend(cost::OP_STEP)?;
            let ctx = if inside { cover(p.node)? } else { NONE };
            if !inside || ctx != NONE {
                uses.push(UseRoot { ctx, root: cover(p.root)?, ..*p })?;
            }
        }
    }
    let mut kept: MVec<'b, u8> = MVec::with_capacity(budget, doc.nodes.len())?;
    let mut next = 0usize;
    for (i, node) in doc.nodes.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let mut reached = kept.get(node.parent as usize).copied() == Some(1);
        while targets.get(next).is_some_and(|&t| t as usize == i) {
            budget.spend(1)?;
            reached = true;
            next = next.saturating_add(1);
        }
        kept.push(u8::from(reached && crate::css::matcher::kept_in_use_shadow(node, input)))?;
    }
    drop((cx, notes, pairs, targets, ends));
    Ok((keys, uses, kept))
}

/// 参照の表を作る。`languages` は `systemLanguage` を照らす言語の並び。
pub(crate) fn build(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    styles: &Styles,
    ids: &Ids,
    languages: &[&str],
    budget: &Budget<'_>,
) -> Result<Refs, Error> {
    let budget = budget_ref(budget);
    let nodes = doc.nodes.as_slice();
    let n = nodes.len();
    let mut cx = Cx { doc, input, ids, budget, scratch: MVec::new(budget) };
    let mut notes: MVec<'_, RefNote> = MVec::new(budget);
    let mut start: MVec<'_, u32> = MVec::with_capacity(budget, n.saturating_add(1))?;
    let mut edges: MVec<'_, Edge> = MVec::new(budget);
    let mut inh: MVec<'_, Inherited> = MVec::with_capacity(budget, n)?;
    let mut hidden: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
    // 受け継がない参照のプロパティの番号
    let clip = lookup(b"clip-path", false);
    let mask = lookup(b"mask-image", false);
    let filter = lookup(b"filter", false);
    let inh_ids: [Option<u16>; 5] = [
        lookup(INH_PROPS[0], false),
        lookup(INH_PROPS[1], false),
        lookup(INH_PROPS[2], false),
        lookup(INH_PROPS[3], false),
        lookup(INH_PROPS[4], false),
    ];
    // 規則の並びの値（置き場の位置）を集めて並べる：規則の値の並びの節の番号は、ここでの位置
    // 受け継ぐ参照（塗り・marker）の規則の値も、値ごとに 1 度だけ引く（引いた先を覚える。読まなかった参照も値ごとに 1 度。
    // 要素の数 × 値の長さに膨らまない。文書の 4 回目のレビュー）
    let shared = shared_values(styles, n, [clip, mask, filter], &inh_ids, budget)?;
    let keep = shared.plain_n.saturating_add(shared.expanded.len());
    let inh_n = shared.inherited_n.saturating_add(shared.inh_expanded.len());
    let mut inh_cache: MVec<'_, u32> = MVec::with_capacity(budget, inh_n)?;
    inh_cache.resize_to(inh_n, UNRESOLVED)?;
    let mut lists: MVec<'_, ListRec> = MVec::with_capacity(budget, keep)?;
    lists.resize_to(keep, ListRec { start: 0, len: 0, pos: 0, resolved: 0, pad: [0; 3] })?;
    let mut same_lists = SameLists::new(shared.expanded.len(), budget)?;
    let mut ledges: MVec<'_, Edge> = MVec::new(budget);
    let mut own_lists: MVec<'_, Lists> = MVec::with_capacity(budget, n)?;
    // 節ごとの、受け継がない参照の inherit の印（1 clip-path・2 mask・4 filter。展開の数が use の中身で使う）
    let mut inherit_bits: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
    inherit_bits.resize_to(n, 0)?;
    // switch の子：選んだか（親ごとに 1 つ目の通る子）
    let mut switch_chosen: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
    switch_chosen.resize_to(n, 0)?;
    let mut switch_chosen_use: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
    switch_chosen_use.resize_to(n, 0)?;
    // 影の木の文脈ごとの受け継ぎの状態（影の根ごとの部分木の節の数 ＋ 1 を `Shadow::index` と同じ位置に。ADR-114 (8)）
    let mut sweep = Sweep::new(budget);
    let mut sstate: MVec<'_, CtxState> = MVec::new(budget);
    let mut cache: MVec<'_, SpecHit> = MVec::new(budget);
    let mut edge_keys: MVec<'_, u64> = MVec::new(budget);
    let mut held: MVec<'_, HeldEdge> = MVec::new(budget);
    if !styles.shadow.is_empty() {
        sstate.resize_to(styles.shadow.index.len(), CtxState::EMPTY)?;
    }
    for (i, node) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        start.push(edges.len() as u32)?;
        let parent = node.parent;
        let parent_inh = if parent == NONE {
            Inherited { t: [NONE; 5], place: 0 }
        } else {
            inh.get(parent as usize).copied().unwrap_or(Inherited { t: [NONE; 5], place: 0 })
        };
        sweep.advance(&styles.shadow, i as u32)?;
        if node.kind != KIND_ELEMENT {
            own_lists.push(Lists { t: [NONE; 3] })?;
            inh.push(parent_inh)?;
            hidden.push(0)?;
            pass_through(&styles.shadow, sstate.as_mut_slice(), sweep.active(), i as u32, parent, budget)?;
            continue;
        }
        let pos = node.pos;
        let svg = node.ns == NS_SVG;
        let local = node.local.of(input);
        // 条件と switch（自分の印。switch の選び方は switch が描かれるかに依らない。use の中身の影の木では、影の木から消える
        // 要素を飛ばして選び直す：HIDDEN_SWITCH_USE）
        let own_false = svg && !conditions_pass(doc, input, node, languages, budget)?;
        let mut bits = if own_false { HIDDEN_SELF } else { 0 };
        // switch は SVG の名前空間の子の要素から最初の 1 つを選ぶ：条件の属性を持つ要素（描く要素・入れ物など）は条件が
        // 通れば、持たない要素（title・desc・グラデーション・知らない要素など）はそのまま選ぶ（何も描かない）。ほかの
        // 名前空間の要素は飛ばす。foreignObject は選ばない（ADR-78 (6)）。Chrome と同じ（ユーザーの判断。ADR-103）
        if parent != NONE
            && let Some(p) = nodes.get(parent as usize)
            && p.ns == NS_SVG
            && p.local.of(input) == b"switch"
            && svg
            && local != b"foreignObject"
            && !(switch_conditional(local) && own_false)
        {
            // 通る最初の子の要素だけを描く
            if switch_chosen.get(parent as usize).copied().unwrap_or(0) == 0 {
                if let Some(c) = switch_chosen.get_mut(parent as usize) {
                    *c = 1;
                }
            } else {
                bits |= HIDDEN_SWITCH;
            }
            // 影の木の選び方（消える要素は選ばない）
            if crate::css::matcher::kept_in_use_shadow(node, input) {
                if switch_chosen_use.get(parent as usize).copied().unwrap_or(0) == 0 {
                    if let Some(c) = switch_chosen_use.get_mut(parent as usize) {
                        *c = 1;
                    }
                } else {
                    bits |= HIDDEN_SWITCH_USE;
                }
            }
        }
        hidden.push(bits)?;
        if !svg {
            own_lists.push(Lists { t: [NONE; 3] })?;
            inh.push(parent_inh)?;
            pass_through(&styles.shadow, sstate.as_mut_slice(), sweep.active(), i as u32, parent, budget)?;
            continue;
        }
        // 画像の href：外を指せば読まなかった参照に載せる（image は辺を張らない：`#` の参照は描かない。data: は木を作る段が
        // 呼び手のデコーダで読む。FR-IMG-02・ADR-172）。feImage の外の画像も同じ（`#` の参照は下の href の枝が辺にする。
        // ADR-197 (1)・M4 の単位 C3）
        if local == b"image" || local == b"feImage" {
            let a = match doc.find_attr(input, node, NS_NONE, b"href", budget)? {
                Some(a) => Some(a),
                None => doc.find_attr(input, node, NS_XLINK, b"href", budget)?,
            };
            if let Some(a) = a {
                let (buf, span, src) = attr_buf(doc, input, a);
                // data: の URL は写さずに飛ばす（数 MB でも読む段で写さない）
                if !starts_with_hash(span.of(buf), budget)? && !crate::image::data_url::is_data(span.of(buf), budget)? {
                    let _ = cx.resolve(buf, span, false, src, pos, &mut notes)?;
                }
            }
        }
        // href
        if href_element(local) {
            let a = match doc.find_attr(input, node, NS_NONE, b"href", budget)? {
                Some(a) => Some(a),
                None => doc.find_attr(input, node, NS_XLINK, b"href", budget)?,
            };
            // feImage の `#` でない href は上の画像の href の枝が見る（外を指せば読まなかった参照。要るもの（呼び手の画像の
            // デコーダ）にも数える：`needs`。M4 の単位 C3）
            let a = match a {
                Some(a)
                    if local == b"feImage"
                        && !starts_with_hash(attr_buf(doc, input, a).1.of(attr_buf(doc, input, a).0), budget)? =>
                {
                    None
                }
                x => x,
            };
            if let Some(a) = a {
                let (buf, span, src) = attr_buf(doc, input, a);
                if let Some(t) = cx.resolve(buf, span, false, src, pos, &mut notes)?
                    && target_kind_ok(nodes, input, t, href_targets(local))
                {
                    let kind = if matches!(local, b"use" | b"feImage" | b"pattern") {
                        EDGE_USE
                    } else if local == b"textPath" {
                        EDGE_TEXT
                    } else {
                        EDGE_HREF
                    };
                    edges.push(Edge { target: t, kind, removed: 0, pad: [0; 2] })?;
                }
            }
        }
        // 指定の値（文書の文脈と、節を含む影の木の文脈ごと。影の木の文脈の辺は、節の辺に重ねずに足す。ADR-114 (8)）
        node_specs(
            NodeWork {
                cx: &mut cx,
                notes: &mut notes,
                inh_cache: &mut inh_cache,
                lists: &mut lists,
                same_lists: &mut same_lists,
                ledges: &mut ledges,
                edges: &mut edges,
                inherit_bits: &mut inherit_bits,
                inh: &mut inh,
                own_lists: &mut own_lists,
                sstate: &mut sstate,
                cache: &mut cache,
                edge_keys: &mut edge_keys,
                held: &mut held,
                sheet,
                styles,
                shared: &shared,
                inh_ids,
                ref_ids: [clip, mask, filter],
                n,
            },
            i,
            pos,
            local,
            parent,
            parent_inh,
            sweep.active(),
        )?;
    }
    start.push(edges.len() as u32)?;
    // 要素の辺を作るだけの入れ物は、輪の取り除きと数えの前に捨てる（確保の山を小さくする。文書の 6 回目のレビュー）
    drop((cx, inh, inh_cache, own_lists, switch_chosen, switch_chosen_use, shared, sweep, sstate, cache, edge_keys));
    drop(same_lists);
    let split = restore_held(doc, input, &mut start, &mut edges, held.as_slice(), budget)?;
    drop(held);
    let parts = Parts {
        start,
        edges,
        ledges,
        notes,
        hidden,
        inherit_bits,
        styles,
        sheet: sheet.text.as_slice(),
        ids: ids.entries.len() as u64,
        math: (sheet.calls | doc.calls) & CALL_MATH != 0,
        split,
    };
    finish(doc, input, parts, lists.as_slice(), budget)
}

/// clipPath の中で張らなかった塗りの辺。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct HeldEdge {
    node: u32,
    edge: Edge,
}

impl Plain for HeldEdge {}

/// clipPath の中で張らなかった塗りの辺のうち、中を絵として描きうるもの（いちばん内側の clipPath までの間に、use・feImage の参照先か、
/// 絵として描く入れ物（pattern・mask・marker）がある節のもの）を、節の辺の終わりに [`HELD`] の印で足す。足したら真：足した辺を通る輪の
/// 取り除きと展開の数えは、節を絵と形の 2 つの見方に分ける（[`Views`]）。
fn restore_held(
    doc: &XmlDoc,
    input: &[u8],
    start: &mut MVec<'_, u32>,
    edges: &mut MVec<'_, Edge>,
    held: &[HeldEdge],
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    if held.is_empty() {
        return Ok(false);
    }
    let budget = budget_ref(budget);
    let nodes = doc.nodes.as_slice();
    // 絵として描きうる部分木の中か（clipPath から中は、その中で始まるものだけ）
    let mut drawn: MVec<'_, u8> = MVec::with_capacity(budget, nodes.len())?;
    drawn.resize_to(nodes.len(), 0)?;
    for e in edges.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if e.kind == EDGE_USE
            && let Some(x) = drawn.get_mut(e.target as usize)
        {
            *x = 1;
        }
    }
    for (i, n) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let local = if n.ns == NS_SVG { n.local.of(input) } else { &[][..] };
        let up = drawn.get(n.parent as usize).copied().unwrap_or(0);
        if let Some(x) = drawn.get_mut(i) {
            *x = match local {
                b"clipPath" => 0,
                b"pattern" | b"mask" | b"marker" => 1,
                _ => *x | up,
            };
        }
    }
    let is_drawn = |h: &HeldEdge| drawn.get(h.node as usize).copied() == Some(1);
    let mut any = false;
    for h in held {
        budget.spend(cost::OP_STEP)?;
        any |= is_drawn(h);
    }
    if !any {
        return Ok(false);
    }
    let mut new_start: MVec<'_, u32> = MVec::with_capacity(budget, start.len())?;
    let mut new_edges: MVec<'_, Edge> = MVec::with_capacity(budget, edges.len().saturating_add(held.len()))?;
    let mut keys: MVec<'_, u64> = MVec::new(budget);
    let mut k = 0usize;
    for i in 0..nodes.len() {
        budget.spend(cost::OP_STEP)?;
        new_start.push(new_edges.len() as u32)?;
        let a = start.get(i).copied().unwrap_or(0) as usize;
        let b = start.get(i.saturating_add(1)).copied().unwrap_or(0) as usize;
        let own = edges.as_slice().get(a..b).unwrap_or(&[]);
        new_edges.append_slice(own)?;
        let first = k;
        while let Some(h) = held.get(k).filter(|h| h.node as usize == i) {
            budget.spend(cost::OP_STEP)?;
            if is_drawn(h) {
                if k == first {
                    // 影の木の文脈で張ってあれば重ねない
                    keys.clear();
                    for e in own {
                        add_edge_key(&mut keys, *e, budget)?;
                    }
                }
                push_edge(&mut new_edges, &mut keys, true, Edge { removed: HELD, ..h.edge }, budget)?;
            }
            k = k.saturating_add(1);
        }
    }
    new_start.push(new_edges.len() as u32)?;
    start.clear();
    start.append_slice(new_start.as_slice())?;
    edges.clear();
    edges.append_slice(new_edges.as_slice())?;
    Ok(true)
}

/// 節ごとの指定の値の処理が使う状態（`build` のスタックの枠を小さく保つ。文脈ごとに同じ処理を流す）。
struct NodeWork<'s, 'a, 'b> {
    cx: &'s mut Cx<'a, 'b>,
    notes: &'s mut MVec<'b, RefNote>,
    inh_cache: &'s mut MVec<'b, u32>,
    lists: &'s mut MVec<'b, ListRec>,
    same_lists: &'s mut SameLists<'b>,
    ledges: &'s mut MVec<'b, Edge>,
    edges: &'s mut MVec<'b, Edge>,
    inherit_bits: &'s mut MVec<'b, u8>,
    inh: &'s mut MVec<'b, Inherited>,
    own_lists: &'s mut MVec<'b, Lists>,
    sstate: &'s mut MVec<'b, CtxState>,
    /// 節ごとの覚え（引いた値と辺の鍵。節ごとに空にする）
    cache: &'s mut MVec<'b, SpecHit>,
    edge_keys: &'s mut MVec<'b, u64>,
    held: &'s mut MVec<'b, HeldEdge>,
    sheet: &'a Sheet,
    styles: &'a Styles,
    shared: &'s SharedValues<'b>,
    inh_ids: [Option<u16>; 5],
    /// clip-path・mask・filter
    ref_ids: [Option<u16>; 3],
    /// XML の節の数（並びの節の番号の始まり）
    n: usize,
}

/// SVG の要素 `i` の指定の値から、受け継ぐ参照の先と受け継がない参照の並びを決めて辺を張る（文書の文脈と、節を含む影の木
/// の文脈 `active` ごと。ADR-114 (8)）。
#[allow(clippy::too_many_arguments, reason = "節の文脈をまとめて渡す")]
fn node_specs(
    w: NodeWork<'_, '_, '_>,
    i: usize,
    pos: u32,
    local: &[u8],
    parent: u32,
    parent_inh: Inherited,
    active: &[u32],
) -> Result<(), Error> {
    let NodeWork {
        cx,
        notes,
        inh_cache,
        lists,
        same_lists,
        ledges,
        edges,
        inherit_bits,
        inh,
        own_lists,
        sstate,
        cache,
        edge_keys,
        held,
        sheet,
        styles,
        shared: values,
        inh_ids,
        ref_ids: [clip, mask, filter],
        n,
    } = w;
    let (doc, input, budget) = (cx.doc, cx.input, cx.budget);
    let nodes = doc.nodes.as_slice();
    let bufs = crate::doc::value_bufs(doc, input, sheet, styles);
    let gradient_el =
        nodes.get(i).is_some_and(|x| x.ns == NS_SVG) && matches!(local, b"linearGradient" | b"radialGradient");
    let doc_specs = styles.of(i as u32);
    let doc_parent_inh = parent_inh;
    let doc_parent_lists = if parent == NONE {
        Lists { t: [NONE; 3] }
    } else {
        own_lists.get(parent as usize).copied().unwrap_or(Lists { t: [NONE; 3] })
    };
    let node_edges = edges.len();
    let nctx = active.len().saturating_add(1);
    // 影の木の文脈があれば、属性と style 属性の値は節ごとに 1 度だけ引き（どの文脈でも同じ並びの節・同じ先。読まなかった
    // 参照を重ねない）、辺は並べた鍵で重なりを除く（単位 B の 1 回目のレビュー）
    let shared = nctx > 1;
    cache.clear();
    edge_keys.clear();
    for c in 0..nctx {
        let root = if c == 0 { NONE } else { active.get(c.saturating_sub(1)).copied().unwrap_or(NONE) };
        let in_shadow = root != NONE;
        if in_shadow {
            styles.shadow.pay_context(budget)?;
        }
        if c == 1 {
            // 文書の文脈で張った辺を鍵にする
            for e in edges.as_slice().get(node_edges..).unwrap_or(&[]) {
                add_edge_key(edge_keys, *e, budget)?;
            }
        }
        // 写しに現れない節は、その文脈の辺を持たない（中の参照先は、受け継ぐもののない影の根の子として始まる）
        if in_shadow && styles.shadow.absent(root, i as u32) {
            continue;
        }
        let (specs, parent_inh, parent_lists) = if in_shadow {
            let p = ctx_parent(&styles.shadow, sstate.as_slice(), root, i as u32, parent);
            (styles.of_in(root, i as u32), p.inh, p.lists)
        } else {
            (doc_specs, doc_parent_inh, doc_parent_lists)
        };
        let mut own = parent_inh;
        if local == b"clipPath" {
            own.place |= IN_CLIP;
        } else if local == b"text" {
            own.place |= IN_TEXT;
        }
        // clipPath の中かは、文脈に依らず文書の位置で決める（影の木の文脈の根は、受け継ぐものを持たずに始まる）
        own.place |= doc_parent_inh.place & IN_CLIP;
        let mut mine = Lists { t: [NONE; 3] };
        for s in specs {
            budget.spend(cost::OP_STEP)?;
            let buf = bufs.of(s.src);
            // 節ごとに 1 度だけ引く値（属性と style 属性。規則の値と展開した値は値ごとに覚えている）
            let once = shared && s.src != SRC_SHEET && !s.expanded() && s.wide == WIDE_NONE;
            let cached = if once { find_hit(cache, s, budget)? } else { None };
            if let Some(k) = inh_ids.iter().position(|&x| x == Some(s.prop)) {
                // 受け継ぐ参照：inherit・unset は親のまま、initial は なし、値なら最初の url を引く
                let target = match s.wide {
                    WIDE_INHERIT | WIDE_UNSET => continue,
                    WIDE_INITIAL => NONE,
                    _ if cached.is_some() => cached.unwrap_or(NONE),
                    _ => {
                        let want: &[&[u8]] = if k < 2 { PAINT_SERVERS } else { &[b"marker"] };
                        let slot = values.inherited_no(s, k, budget)?;
                        match slot.and_then(|j| inh_cache.get(j).copied()).filter(|&t| t != UNRESOLVED) {
                            Some(t) => t,
                            None => {
                                let mut found: Option<(Span, bool)> = None;
                                cx.urls(buf, s.value, &mut |sp, esc| {
                                    if found.is_none() {
                                        found = Some((sp, esc));
                                    }
                                    Ok(())
                                })?;
                                let t = match found {
                                    Some((sp, esc)) => cx
                                        .resolve(buf, sp, esc, s.src, pos, notes)?
                                        .filter(|&t| target_kind_ok(nodes, input, t, want))
                                        .unwrap_or(NONE),
                                    None => NONE,
                                };
                                if let Some(x) = slot.and_then(|j| inh_cache.get_mut(j)) {
                                    *x = t;
                                }
                                t
                            }
                        }
                    }
                };
                if once && cached.is_none() {
                    cache.push(SpecHit::of(s, target))?;
                }
                if let Some(x) = own.t.get_mut(k) {
                    *x = target;
                }
                continue;
            }
            // グラデーションの要素の clip-path・mask・filter は使わない（グラデーションは描かない：Chrome と同じ）。辺を張らない
            // （ありもしない輪で塗りの辺を取り除かない。ADR-145）
            if gradient_el && (Some(s.prop) == clip || Some(s.prop) == mask || Some(s.prop) == filter) {
                continue;
            }
            let kind = if Some(s.prop) == clip {
                EDGE_CLIP
            } else if Some(s.prop) == mask {
                EDGE_MASK
            } else if Some(s.prop) == filter {
                EDGE_FILTER
            } else {
                continue;
            };
            let slot = match kind {
                EDGE_CLIP => 0usize,
                EDGE_MASK => 1,
                _ => 2,
            };
            if s.wide == WIDE_INHERIT
                && let Some(b) = inherit_bits.get_mut(i)
            {
                *b |= slot_bit(slot);
            }
            let list = match s.wide {
                // 受け継がない参照の `inherit` は親の計算した値：親の並びを指す（輪を見落とさず、展開を数え漏らさない）
                WIDE_INHERIT => parent_lists.t.get(slot).copied().unwrap_or(NONE),
                WIDE_NONE if cached.is_some() => cached.unwrap_or(NONE),
                WIDE_NONE => {
                    // 規則の値と展開した値は当たる要素で共有する。属性と style 属性の値は要素ごと
                    let id = match values.plain_no(s, slot, budget)? {
                        Some(id) => id,
                        None => {
                            lists.push(ListRec { start: 0, len: 0, pos: 0, resolved: 0, pad: [0; 3] })?;
                            lists.len().saturating_sub(1)
                        }
                    };
                    if lists.get(id).is_some_and(|l| l.resolved == 0) {
                        let at = ledges.len();
                        let mut found: MVec<'_, Span> = MVec::new(budget);
                        let mut escaped: MVec<'_, u8> = MVec::new(budget);
                        cx.urls(buf, s.value, &mut |sp, esc| {
                            found.push(sp)?;
                            escaped.push(u8::from(esc))
                        })?;
                        let want: &[&[u8]] = match kind {
                            EDGE_CLIP => &[b"clipPath"],
                            EDGE_MASK => &[b"mask"],
                            _ => &[b"filter"],
                        };
                        for (k, &sp) in found.as_slice().iter().enumerate() {
                            budget.spend(cost::OP_STEP)?;
                            let esc = escaped.get(k).copied().unwrap_or(0) != 0;
                            if let Some(t) = cx.resolve(buf, sp, esc, s.src, pos, notes)?
                                && target_kind_ok(nodes, input, t, want)
                            {
                                ledges.push(Edge { target: t, kind, removed: 0, pad: [0; 2] })?;
                            }
                        }
                        if s.expanded() {
                            let targets = ledges.as_slice().get(at..).unwrap_or(&[]);
                            if same_lists.add(id.saturating_sub(values.plain_n), id, kind, targets, budget)? {
                                ledges.truncate(at);
                            }
                        }
                        if let Some(l) = lists.get_mut(id) {
                            *l = ListRec {
                                start: at as u32,
                                len: ledges.len().saturating_sub(at) as u32,
                                pos,
                                resolved: 1,
                                pad: [0; 3],
                            };
                        }
                    }
                    if s.expanded() {
                        same_lists.no.get(id.saturating_sub(values.plain_n)).copied().unwrap_or(NONE)
                    } else {
                        u32::try_from(id).unwrap_or(NONE)
                    }
                }
                _ => NONE,
            };
            if once && cached.is_none() {
                cache.push(SpecHit::of(s, list))?;
            }
            if let Some(x) = mine.t.get_mut(slot) {
                *x = list;
            }
            if list != NONE {
                let target = u32::try_from(n).unwrap_or(NONE).saturating_add(list);
                push_edge(edges, edge_keys, in_shadow, Edge { target, kind, removed: 0, pad: [0; 2] }, budget)?;
            }
        }
        if in_shadow {
            ctx_set(&styles.shadow, sstate.as_mut_slice(), root, i as u32, CtxState { inh: own, lists: mine });
        } else {
            own_lists.push(mine)?;
            inh.push(own)?;
        }
        // 受け継いだ参照の辺（塗る要素・marker を付ける要素）。marker の辺を塗りの辺より先に張る（marker の中の
        // context-fill・context-stroke が要素の塗りを使うので、展開の数で塗りの倍率を決めるときに marker を数え終えている。
        // 文書の 3 回目のレビュー）
        if paints(local) || (local == b"a" && own.place & IN_TEXT != 0) {
            for k in [2usize, 3, 4, 0, 1] {
                let marker = k >= 2;
                if marker && !markable(local) {
                    continue;
                }
                let (Some(&t), Some(&kind)) = (own.t.get(k), INH_KINDS.get(k)) else { continue };
                if t == NONE {
                    continue;
                }
                let e = Edge { target: t, kind, removed: 0, pad: [0; 2] };
                // clipPath の中の塗りと線は使わない（形だけ）。中を絵として描くときのために取っておく（[`restore_held`]）
                if !marker && own.place & IN_CLIP != 0 {
                    if !in_shadow || add_edge_key(edge_keys, Edge { kind: kind | HELD_KEY, ..e }, budget)? {
                        held.push(HeldEdge { node: i as u32, edge: e })?;
                    }
                    continue;
                }
                push_edge(edges, edge_keys, in_shadow, e, budget)?;
            }
        }
    }
    Ok(())
}

/// 要素の辺まで作った表（`finish` に渡す）。
struct Parts<'b> {
    start: MVec<'b, u32>,
    edges: MVec<'b, Edge>,
    ledges: MVec<'b, Edge>,
    notes: MVec<'b, RefNote>,
    hidden: MVec<'b, u8>,
    inherit_bits: MVec<'b, u8>,
    /// 木を作る段の見積もりの重みを求める材料（カスケードの結果・規則の並びの字・id の数）
    styles: &'b Styles,
    sheet: &'b [u8],
    ids: u64,
    /// 値に数学の関数がありうるか（[`crate::xml::lex::CALL_MATH`]。`var()` を展開した値の分も、展開する前の値の印で足りる）
    math: bool,
    /// clipPath の中の塗りの辺を足したか（[`restore_held`]）
    split: bool,
}

/// 並びの節の辺を足し、輪を取り除き、展開の数を求めて表を閉じる（`build` の残り。`build` のスタックの枠を小さく保つ）。
fn finish(doc: &XmlDoc, input: &[u8], parts: Parts<'_>, lists: &[ListRec], budget: &Budget<'_>) -> Result<Refs, Error> {
    let Parts { mut start, mut edges, ledges, mut notes, hidden, inherit_bits, styles, sheet, ids, math, split } =
        parts;
    // 要素ごとの木を作る段の重み（並びの節の辺を足す前の、要素の辺の数で）
    let (weights, mut globals, groupish, fitems) =
        crate::doc::weights::node_weights(doc, input, sheet, styles, start.as_slice(), (ids, math), budget)?;
    // 文字の節（字を持つ要素ごとの、木に作りうる節の数。文字のない文書では空で、払いも確保もない）
    let texts = if styles.text {
        crate::doc::weights::text_parts(doc, input, styles.decor, budget)?
    } else {
        MVec::new(budget)
    };
    // 参照の辺の数（要素の辺と並びの節の辺。M4 の単位 C）
    globals.set_edges(u64::from(start.last().copied().unwrap_or(0)).saturating_add(ledges.len() as u64));
    // 並びの節の辺（並びの番号の順）
    let mut list_pos: MVec<'_, u32> = MVec::with_capacity(budget, lists.len())?;
    for l in lists {
        budget.spend(cost::OP_STEP)?;
        let a = l.start as usize;
        let b = a.saturating_add(l.len as usize);
        edges.append_slice(ledges.as_slice().get(a..b).unwrap_or(&[]))?;
        start.push(edges.len() as u32)?;
        list_pos.push(l.pos)?;
    }
    // 輪を取り除き、展開の数を求める
    let start = start.freeze();
    let total = start.len().saturating_sub(1);
    let views = Views::new(doc, input, total, split);
    if split {
        // 塗りの辺を足した文書は、足す前の図の輪を、足さない文書と同じに（見方を分けずに）取り除いてから、足した辺を通る輪だけを
        // 2 つの見方で取り除く（輪の切り方が、足した辺のために変わらない）
        let whole = Views::new(doc, input, total, false);
        remove_cycles(doc, input, start.as_slice(), &mut edges, None, list_pos.as_slice(), whole, budget)?;
        for e in edges.as_mut_slice() {
            budget.spend(cost::OP_STEP)?;
            if e.removed == HELD {
                e.removed = 0;
            }
        }
    }
    remove_cycles(doc, input, start.as_slice(), &mut edges, Some(&mut notes), list_pos.as_slice(), views, budget)?;
    let (root, wants) = count_instances(
        doc,
        input,
        start.as_slice(),
        edges.as_slice(),
        inherit_bits.as_slice(),
        weights.as_slice(),
        groupish.as_slice(),
        fitems.as_slice(),
        texts.as_slice(),
        views,
        budget_ref(budget),
    )?;
    drop((weights, groupish, fitems, texts));
    let instances = root.instances;
    // 覚えは位置の順（足した順は節の順なので、位置の順になっている）
    let mut exact_notes: MVec<'_, RefNote> = MVec::with_capacity(budget, notes.len())?;
    exact_notes.append_slice(notes.as_slice())?;
    let mut exact_edges: MVec<'_, Edge> = MVec::with_capacity(budget, edges.len())?;
    exact_edges.append_slice(edges.as_slice())?;
    // 報告の量は文書の段の終わりに決まるので、木を作る段の見積もりは報告を除いて閉じ、`estimate_build` が足す
    let weights = crate::doc::weights::close_weights(&globals, &root, 0);
    Ok(Refs {
        start,
        edges: exact_edges.freeze(),
        hidden: hidden.freeze(),
        inherit_bits: inherit_bits.freeze(),
        instances,
        weights,
        notes: exact_notes.freeze(),
        wants: wants.freeze(),
    })
}

/// 属性の値の置き場・範囲・置き場の種類。
fn attr_buf<'a>(doc: &'a XmlDoc, input: &'a [u8], a: &xml::Attr) -> (&'a [u8], Span, u8) {
    if a.flags & xml::FLAG_IN_STORE != 0 {
        (doc.store.as_slice(), a.value, SRC_STORE)
    } else {
        (input, a.value, crate::style::cascade::SRC_INPUT)
    }
}

/// `switch` の子で条件の属性を照らす要素（Chrome で確かめた：描く要素・入れ物・defs・symbol・mask・pattern・文字の中の
/// 要素・動き。clipPath と discard は照らさない）。ほかの SVG の要素は条件を照らさずに選ぶ（ADR-103・ADR-104）。
pub(crate) fn switch_conditional(local: &[u8]) -> bool {
    matches!(
        local,
        b"a" | b"g"
            | b"svg"
            | b"use"
            | b"image"
            | b"text"
            | b"switch"
            | b"rect"
            | b"circle"
            | b"ellipse"
            | b"line"
            | b"polyline"
            | b"polygon"
            | b"path"
            | b"defs"
            | b"symbol"
            | b"mask"
            | b"pattern"
            | b"tspan"
            | b"textPath"
            | b"animate"
            | b"animateMotion"
            | b"animateTransform"
            | b"set"
    )
}

/// 条件の属性（`requiredExtensions`・`systemLanguage`）が通るか（FR-ST-05。`requiredFeatures` は無視する）。
fn conditions_pass(
    doc: &XmlDoc,
    input: &[u8],
    n: &Node,
    languages: &[&str],
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    // 知っている拡張は XHTML と MathML の名前空間だけ（Chrome と同じ。ユーザーの判断。ADR-104）。空白で区切った並びの
    // どれもそのどちらなら真、空と知らない拡張は偽
    if let Some(v) = doc.attr(input, n, NS_NONE, b"requiredExtensions", budget)? {
        const KNOWN: &[&[u8]] = &[b"http://www.w3.org/1999/xhtml", b"http://www.w3.org/1998/Math/MathML"];
        let mut meter = crate::xml::lex::ScanMeter::new(0, v.len());
        let (mut any, mut a) = (false, 0usize);
        for i in 0..=v.len() {
            meter.pay(budget, i)?;
            if v.get(i).is_some_and(|c| !c.is_ascii_whitespace()) {
                continue;
            }
            let word = v.get(a..i).unwrap_or(&[]);
            a = i.saturating_add(1);
            if word.is_empty() {
                continue;
            }
            budget.spend(cost::OP_STEP)?;
            if !KNOWN.contains(&word) {
                return Ok(false);
            }
            any = true;
        }
        if !any {
            return Ok(false);
        }
    }
    let Some(v) = doc.attr(input, n, NS_NONE, b"systemLanguage", budget)? else { return Ok(true) };
    // `,` で区切った言語のどれかが、呼び手の言語のどれかと頭の部分（`-` の前）で同じ（大文字小文字を問わない）
    let mut meter = crate::xml::lex::ScanMeter::new(0, v.len());
    let mut a = 0usize;
    for i in 0..=v.len() {
        meter.pay(budget, i)?;
        if v.get(i).is_some_and(|&c| c != b',') {
            continue;
        }
        let tag = super::trim_ws(v.get(a..i).unwrap_or(&[]), budget)?;
        a = i.saturating_add(1);
        let head = super::head_until(tag, b'-', budget)?;
        if head.is_empty() {
            continue;
        }
        for l in languages {
            budget.spend(cost::OP_STEP)?;
            let lh = super::head_until(l.as_bytes(), b'-', budget)?;
            if crate::mem::bytes_eq_ignore_case(budget, head, lh)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// 参照の図の節の見方。clipPath の中の図形は、clipPath から入れば切り抜きの形（塗りと線を使わない）、use などから入れば絵として
/// 描くので、同じ節を分けて歩く（分けないと、pattern の中身を、その pattern で塗った図形の形で切るだけの文書が輪に見える）。
///
/// 図の節の番号は、絵が節の番号、形が節の番号 ＋ `total`。分けるのは、clipPath の中の塗りの辺を足した文書だけ
/// （[`restore_held`]。ほかの文書の手間は変わらない）。
#[derive(Clone, Copy)]
struct Views<'a> {
    nodes: &'a [Node],
    input: &'a [u8],
    /// 節（XML の節と並びの節）の数
    total: u32,
    split: bool,
}

impl<'a> Views<'a> {
    fn new(doc: &'a XmlDoc, input: &'a [u8], total: usize, split: bool) -> Views<'a> {
        Views { nodes: doc.nodes.as_slice(), input, total: total as u32, split }
    }

    /// 図の節の数。
    fn len(self) -> usize {
        (self.total as usize).saturating_mul(if self.split { 2 } else { 1 })
    }

    fn is_shape(self, s: u32) -> bool {
        self.split && s >= self.total
    }

    /// 図の節 `s` の、文書の節。
    fn doc_node(self, s: u32) -> u32 {
        if self.is_shape(s) { s.saturating_sub(self.total) } else { s }
    }

    /// 節 `t` の形の見方（分けない文書では、絵と同じ）。
    fn as_shape(self, t: u32) -> u32 {
        if self.split { t.saturating_add(self.total) } else { t }
    }

    /// 図の節 `s` から、子 `c` へ。
    fn child(self, s: u32, c: u32) -> u32 {
        let clip =
            || self.nodes.get(s as usize).is_some_and(|x| x.ns == NS_SVG && x.local.of(self.input) == b"clipPath");
        if self.split && (self.is_shape(s) || clip()) { self.as_shape(c) } else { c }
    }

    /// 図の節 `s` から、辺 `e` の先へ。形では、塗りと線をたどらず、use の中身へは形のまま、ほかの参照先へは絵として入る。形の
    /// marker・mask・filter も切り抜きには効かないが、Chrome は輪とみることがある（marker はいつも、mask と filter は書いた順に
    /// よる）ので、たどる（輪なら切って警告するか、断る。たどらないと、違う絵を黙って描く）。
    fn follow(self, s: u32, e: &Edge) -> Option<u32> {
        if !self.is_shape(s) {
            return Some(e.target);
        }
        match e.kind {
            EDGE_FILL | EDGE_STROKE => None,
            EDGE_USE => Some(self.as_shape(e.target)),
            _ => Some(e.target),
        }
    }
}

/// 強連結成分を求める歩きの表（Tarjan）。
struct Tarjan<'a, 'b> {
    index: &'a mut MVec<'b, u32>,
    low: &'a mut MVec<'b, u32>,
    on: &'a mut MVec<'b, u8>,
    sstack: &'a mut MVec<'b, u32>,
    next: &'a mut u32,
}

impl Tarjan<'_, '_> {
    /// 節 `v` に入る（番号を振り、積み上げに積む）。
    fn enter(&mut self, v: u32, call: &mut MVec<'_, SccFrame>, child: u32, edge: u32) -> Result<(), Error> {
        let i = *self.next;
        if let Some(x) = self.index.get_mut(v as usize) {
            *x = i;
        }
        if let Some(x) = self.low.get_mut(v as usize) {
            *x = i;
        }
        *self.next = i.saturating_add(1);
        if let Some(x) = self.on.get_mut(v as usize) {
            *x = 1;
        }
        self.sstack.push(v)?;
        call.push(SccFrame { node: v, child, edge, pad: 0 })
    }
}

/// 強連結成分を求める歩きの段。
#[repr(C)]
#[derive(Clone, Copy)]
struct SccFrame {
    node: u32,
    /// 次に見る子（なければ NONE）
    child: u32,
    /// 次に見る辺の位置（`start` の中の位置）
    edge: u32,
    pad: u32,
}

impl Plain for SccFrame {}

/// 輪を取り除く（取り除いた辺に印を付け、輪の警告を足す）。1 度の歩きで済み、手間は節と辺の数に比例する（文書の 3 回目の
/// レビュー：取り残しの歩きは輪の数だけ歩き直す形と、輪でない辺を取り除く形があった）。
///
/// - 図は、子の辺（要素の子）と参照の辺（文字の辺を除く）。節は XML の節と並びの節（`list_pos` の数。XML の節の数から後ろ）
/// - 強連結成分（Tarjan。明示の積み上げ）を求め、輪のある成分（2 つ以上の節か、自分への辺）の中で、文書の順に後ろ向きの
///   参照の辺（行き先の番号 ≦ 元の番号）と、並びの節に入る辺を取り除く。子の辺はいつも前向き（節の番号は行きがけの順）、
///   並びの節は成分の中から入れなくなるので、残りに輪はない（節の見方を分けても、番号は節の番号で比べるので同じ。[`Views`]）
/// - 取り除く辺はどれも、もとの図の輪の上にある（輪の参照だけを除く。FR-CO-05）。どの辺を除くかは文書の順で決まり、少ない
///   数を選ぶとは限らない（M2 の木を作る段が use の文脈で確かめる。ADR-78 (8)）
/// - 並びの節から出る辺は取り除かない（並びは要素で共有するので、輪の上の要素の、並びに入る辺を取り除く）
/// - もう取り除いた辺と [`HELD`] の辺は図に入れない。警告は `notes` があるときだけ、もう取り除いた辺の分も含めて足す
#[allow(clippy::too_many_arguments, reason = "参照の表の部分をまとめて渡す")]
fn remove_cycles(
    doc: &XmlDoc,
    input: &[u8],
    start: &[u32],
    edges: &mut MVec<'_, Edge>,
    mut notes: Option<&mut MVec<'_, RefNote>>,
    list_pos: &[u32],
    views: Views<'_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let nodes = doc.nodes.as_slice();
    let n = nodes.len();
    let total = start.len().saturating_sub(1);
    if n == 0 {
        return Ok(());
    }
    // グラデーションの子は描かない（stop と入れ子のグラデーションを集めるだけ）ので、子の辺を張らない（グラデーションの子が
    // グラデーションを指しても輪でない。Chrome と同じに描く。ADR-144）
    let first_child = |s: u32| {
        nodes.get(views.doc_node(s) as usize).map_or(NONE, |x| {
            if x.kind == KIND_ELEMENT
                && x.ns == NS_SVG
                && matches!(x.local.of(input), b"linearGradient" | b"radialGradient")
            {
                NONE
            } else {
                x.first_child
            }
        })
    };
    let edge_start = |i: u32| start.get(i as usize).copied().unwrap_or(0);
    let first_edge = |s: u32| edge_start(views.doc_node(s));
    let mut index: MVec<'_, u32> = MVec::with_capacity(budget, views.len())?;
    index.resize_to(views.len(), NONE)?;
    let mut low: MVec<'_, u32> = MVec::with_capacity(budget, views.len())?;
    low.resize_to(views.len(), 0)?;
    let mut on: MVec<'_, u8> = MVec::with_capacity(budget, views.len())?;
    on.resize_to(views.len(), 0)?;
    let mut comp: MVec<'_, u32> = MVec::with_capacity(budget, views.len())?;
    comp.resize_to(views.len(), NONE)?;
    let mut sizes: MVec<'_, u32> = MVec::new(budget);
    let mut sstack: MVec<'_, u32> = MVec::new(budget);
    let mut call: MVec<'_, SccFrame> = MVec::new(budget);
    let mut next_index = 0u32;
    for root in 0..total {
        budget.spend(cost::OP_STEP)?;
        let root = root as u32;
        if index.get(root as usize).copied() != Some(NONE) {
            continue;
        }
        let mut t =
            Tarjan { index: &mut index, low: &mut low, on: &mut on, sstack: &mut sstack, next: &mut next_index };
        t.enter(root, &mut call, first_child(root), first_edge(root))?;
        while let Some(top) = call.last().copied() {
            budget.spend(cost::OP_STEP)?;
            // 次の行き先：子（要素だけ）、次に参照の辺（飛ばす子と辺も 1 つずつ払う）
            let mut frame = top;
            let mut next = NONE;
            while frame.child != NONE {
                budget.spend(cost::OP_STEP)?;
                let c = frame.child;
                frame.child = nodes.get(c as usize).map_or(NONE, |x| x.next_sibling);
                if nodes.get(c as usize).is_some_and(|x| x.kind == KIND_ELEMENT) {
                    next = views.child(top.node, c);
                    break;
                }
            }
            if next == NONE {
                let node = views.doc_node(top.node);
                let end = edge_start(node.saturating_add(1));
                while frame.edge < end {
                    budget.spend(cost::OP_STEP)?;
                    let k = frame.edge;
                    frame.edge = frame.edge.saturating_add(1);
                    if let Some(e) = edges.get(k as usize)
                        && e.removed == 0
                        && e.kind != EDGE_TEXT
                        && !attrs_only(nodes, input, node as usize, e, budget)?
                        && let Some(t) = views.follow(top.node, e)
                    {
                        next = t;
                        break;
                    }
                }
            }
            if let Some(x) = call.last_mut() {
                *x = frame;
            }
            if next != NONE {
                match index.get(next as usize).copied() {
                    Some(NONE) => {
                        let mut t = Tarjan {
                            index: &mut index,
                            low: &mut low,
                            on: &mut on,
                            sstack: &mut sstack,
                            next: &mut next_index,
                        };
                        t.enter(next, &mut call, first_child(next), first_edge(next))?;
                    }
                    Some(ix) if on.get(next as usize).copied() == Some(1) => {
                        if let Some(l) = low.get_mut(top.node as usize) {
                            *l = (*l).min(ix);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            // 見終えた：根なら成分を取り出し、親の low を下げる
            call.pop();
            let v = top.node;
            let (lv, iv) = (low.get(v as usize).copied().unwrap_or(0), index.get(v as usize).copied().unwrap_or(0));
            if lv == iv {
                let id = sizes.len() as u32;
                let mut size = 0u32;
                while let Some(w) = sstack.pop() {
                    budget.spend(cost::OP_STEP)?;
                    if let Some(x) = on.get_mut(w as usize) {
                        *x = 0;
                    }
                    if let Some(x) = comp.get_mut(w as usize) {
                        *x = id;
                    }
                    size = size.saturating_add(1);
                    if w == v {
                        break;
                    }
                }
                sizes.push(size)?;
            }
            if let Some(p) = call.last() {
                let pn = p.node as usize;
                if let Some(l) = low.get_mut(pn) {
                    *l = (*l).min(lv);
                }
            }
        }
    }
    // 図の節 `s` から辺 `e` が、輪のある成分の中の辺か（形の見方は、入らなかった節に成分がない）
    let in_cycle = |s: u32, e: &Edge| {
        let c = comp.get(s as usize).copied().unwrap_or(NONE);
        c != NONE
            && views.follow(s, e).is_some_and(|t| {
                comp.get(t as usize).copied() == Some(c) && (t == s || sizes.get(c as usize).copied().unwrap_or(0) > 1)
            })
    };
    // 輪のある成分の中の、後ろ向きの参照の辺と並びの節に入る辺を取り除く（元の節の順に。警告は位置の順になる）
    for src in 0..total {
        budget.spend(cost::OP_STEP)?;
        let a = edge_start(src as u32) as usize;
        let b = edge_start((src as u32).saturating_add(1)) as usize;
        for k in a..b {
            budget.spend(cost::OP_STEP)?;
            let Some(e) = edges.get(k).copied() else { continue };
            if e.removed == HELD || e.kind == EDGE_TEXT {
                continue;
            }
            if e.removed == 0 {
                // どちらかの見方で輪の上にあるか
                let mut cyclic = in_cycle(src as u32, &e);
                if views.split {
                    budget.spend(cost::OP_STEP)?;
                    cyclic |= in_cycle(views.as_shape(src as u32), &e);
                }
                let t = e.target as usize;
                if !cyclic || attrs_only(nodes, input, src, &e, budget)? || src >= n || !(t >= n || t <= src) {
                    continue;
                }
                if let Some(x) = edges.get_mut(k) {
                    x.removed = 1;
                }
            }
            let Some(notes) = notes.as_deref_mut() else { continue };
            let pos =
                nodes.get(src).map_or_else(|| list_pos.get(src.saturating_sub(n)).copied().unwrap_or(0), |x| x.pos);
            notes.push(RefNote { pos, href: Span::default(), src: 0, unread: 0, escaped: 0, pad: 0 })?;
        }
    }
    Ok(())
}

/// 節 `src` の辺 `e` が、属性だけを受け継ぐ pattern の href か：自分の要素の子を持つ pattern の href は、先の中身を使わないので、
/// 描くときの輪を作らない（上書きした鎖の元の中身が自分を指しても輪でない。Chrome と同じに描く。href だけの輪は鎖を解く段が
/// 見る。ADR-150）。
fn attrs_only(nodes: &[Node], input: &[u8], src: usize, e: &Edge, budget: &Budget<'_>) -> Result<bool, Error> {
    if e.kind != EDGE_USE {
        return Ok(false);
    }
    let Some(x) = nodes.get(src) else { return Ok(false) };
    if !(x.kind == KIND_ELEMENT && x.ns == NS_SVG && x.local.of(input) == b"pattern") {
        return Ok(false);
    }
    let mut ch = x.first_child;
    while let Some(c) = nodes.get(ch as usize) {
        budget.spend(cost::OP_STEP)?;
        if c.kind == KIND_ELEMENT {
            return Ok(true);
        }
        ch = c.next_sibling;
    }
    Ok(false)
}

/// 数えた量（展開したあとの要素の数・その中の塗る要素の数・marker を付ける要素の数）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tally {
    count: u64,
    /// 部分木の中の塗る要素の数（use の中身なら use の塗りを受け継ぎうる要素。marker の中の塗る要素も倍で入る）
    paints: u64,
    marks: u64,
    /// この節の塗り・線を使う要素の数（自分・use の中身の塗る要素・marker の中の塗る要素。子は自分の辺で数えるので入れない。
    /// 塗りの辺の倍率。文書の 5 回目のレビュー）
    users: u64,
    /// 部分木の marker を付ける要素の、自分の文書の文脈の塗り・線の参照先の数の和（use から受け継いだ marker の中の
    /// `context-fill`・`context-stroke` はその要素の塗りを使うので、use の marker の辺はこの数の倍で数える。文書の 5 回目の
    /// レビュー）
    mpaint: u64,
    /// 受け継がない参照（clip-path・mask・filter の順）を `inherit` の鎖で節の親から受け取る、部分木の要素の数（use の中身
    /// では use の値を受け取る。文書の 4 回目のレビュー）
    inh: [u64; 3],
    /// 木を作る段の手間の重みの和と、節ごとに書く図形（rect・circle・ellipse・line）の数（ADR-93）
    work: u64,
    basic: u64,
    /// 展開した部分木の深さ（子と use の中身で深くなる。木を作る段のたどる積み上げの上限）
    depth: u64,
    /// 群になりうる要素の数（`count` と同じに数える）
    groups: u64,
    /// CSS の基本の形の clip-path になりうる要素の数（`groups` と同じに数える。ADR-130）
    shaped: u64,
    /// filter の並びの項の数の上限の、要素ごとの和（`groups` と同じに数える。filter の効果と CSS の型紙・プリミティブ・入力の
    /// 上限。M4 の単位 C）
    filtered: u64,
    /// CSS の関数のプリミティブの数の欄の数の上限の、要素ごとの和（`filtered` と同じに数える。数の置き場の上限。3 回目の
    /// レビュー）
    fnums: u64,
    /// feImage の要素の数（`filtered` と同じに数える：filter を使う要素ごとに倍で入る。平らにする段が filter の使いごとに
    /// 並べる feImage の層の上限。M4 の単位 E1c）
    images: u64,
}

impl Tally {
    const ZERO: Tally = Tally {
        count: 0,
        paints: 0,
        marks: 0,
        users: 0,
        mpaint: 0,
        inh: [0; 3],
        work: 0,
        basic: 0,
        depth: 0,
        groups: 0,
        shaped: 0,
        filtered: 0,
        fnums: 0,
        images: 0,
    };
}

impl Plain for Tally {}

/// 数え終えていない印（数は `CAP` で止めるので重ならない。文書の 2 回目のレビュー）。
const NOT_YET: u64 = u64::MAX;
const CAP: u64 = u64::MAX - 1;

fn cap_add(a: u64, b: u64) -> u64 {
    a.saturating_add(b).min(CAP)
}

fn cap_mul(a: u64, b: u64) -> u64 {
    a.saturating_mul(b).min(CAP)
}

/// 展開の数の積み上げの段。
#[repr(C)]
#[derive(Clone, Copy)]
struct CountFrame {
    node: u32,
    child: u32,
    edge: u32,
    /// use・feImage の中身（中身を作る href の行き先。なければ NONE）
    content: u32,
    /// 親へ足すときの倍率と、つなぎ（`add` の注）。`mult2` は塗りの辺の `mpaint` の倍率と、marker の辺の `mpaint` の数
    mult: u64,
    mult2: u64,
    link: u8,
    /// `content` を 1 度目の数から読む（use の中身の辺が輪として取り除いた辺）
    content_prev: u8,
    pad: [u8; 6],
}

impl Plain for CountFrame {}

/// 展開したあとの要素の数（輪のない辺の上で、帰りがけの順に飽和の足し算。中身を作る参照は参照ごとに中身を数える）。
///
/// use・feImage の中身は use から塗りと marker を受け継ぐので、use の受け継いだ塗りの参照先は「中身の塗る要素の数」、
/// marker は「中身の marker を付ける要素の数」の倍で数える（中身の要素ごとに参照先の中身を作る。文書の 2 回目の
/// レビュー）。数は `CAP` で止める。並びの節（XML の節の数から後ろ）は自分を数えず、参照先の和。
///
/// 輪として取り除いた辺の先は、M2 が 1 段だけ描き直す（その中で取り除いた辺にまた当たったら描かない）ので、2 度数える：
/// 1 度目は取り除いた辺を飛ばし、2 度目は取り除いた辺の先を 1 度目の数で足す（ADR-86 (1)）。
#[allow(clippy::too_many_arguments, reason = "数えの材料をまとめて渡す")]
fn count_instances<'b>(
    doc: &XmlDoc,
    input: &[u8],
    start: &[u32],
    edges: &[Edge],
    inherit_bits: &[u8],
    weights: &[u64],
    groupish: &[u8],
    fitems: &[crate::doc::weights::FilterCount],
    texts: &[u32],
    views: Views<'_>,
    budget: &'b Budget<'b>,
) -> Result<(crate::doc::weights::Expanded, MVec<'b, u8>), Error> {
    let budget = budget_ref(budget);
    let nodes = doc.nodes.as_slice();
    let n = nodes.len();
    let first =
        count_pass(doc, input, start, edges, inherit_bits, weights, groupish, fitems, texts, None, views, budget)?;
    // 2 度目に要るのは取り除いた辺の行き先の 1 度目の数だけ（1 度目の表を先に捨てて確保の山を小さくする）
    let mut targets: MVec<'_, u32> = MVec::new(budget);
    for e in edges {
        budget.spend(cost::OP_STEP)?;
        if e.removed != 0 {
            targets.push(e.target)?;
            if views.split && e.kind == EDGE_USE {
                targets.push(views.as_shape(e.target))?;
            }
        }
    }
    let kept = sort_dedup(budget, &mut targets)?;
    let mut tallies: MVec<'_, Tally> = MVec::with_capacity(budget, kept)?;
    for &t in targets.as_slice() {
        budget.spend(cost::OP_STEP)?;
        tallies
            .push(first.as_slice().get(t as usize).copied().filter(|x| x.count != NOT_YET).unwrap_or(Tally::ZERO))?;
    }
    drop(first);
    // 本当の輪を見分ける表：中身を作る参照の辺（取り除いたものも）が入ってくる節と、部分木の終わり
    let mut is_in: MVec<'_, u8> = MVec::with_capacity(budget, n)?;
    is_in.resize_to(n, 0)?;
    for e in edges {
        budget.spend(cost::OP_STEP)?;
        if instancing(e, nodes, input)
            && let Some(x) = is_in.get_mut(e.target as usize)
        {
            *x = 1;
        }
    }
    let mut end: MVec<'_, u32> = MVec::with_capacity(budget, n)?;
    let mut entered: MVec<'_, u32> = MVec::with_capacity(budget, n)?;
    for (i, x) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        end.push(i as u32)?;
        let own = is_in.get(i).copied().unwrap_or(0) != 0;
        let up = if x.parent == NONE { NONE } else { entered.get(x.parent as usize).copied().unwrap_or(NONE) };
        entered.push(if own { i as u32 } else { up })?;
    }
    // 子は親より後ろ（行きがけの順）なので、後ろから親へ終わりを伝える
    for i in (0..n).rev() {
        budget.spend(cost::OP_STEP)?;
        let p = nodes.get(i).map_or(NONE, |x| x.parent);
        let e = end.get(i).copied().unwrap_or(0);
        if let Some(x) = end.get_mut(p as usize) {
            *x = (*x).max(e);
        }
    }
    let prev = Prev {
        targets: targets.as_slice(),
        tallies: tallies.as_slice(),
        end: end.as_slice(),
        entered: entered.as_slice(),
        start,
        edges,
        n,
    };
    let second = count_pass(
        doc,
        input,
        start,
        edges,
        inherit_bits,
        weights,
        groupish,
        fitems,
        texts,
        Some(&prev),
        views,
        budget,
    )?;
    let root = second.as_slice().first().copied().unwrap_or(Tally::ZERO);
    // 型紙にする clipPath・mask とそこへの道：数えが届いた要素の clip-path・mask の参照の行き先（ADR-123）
    let mut wants: MVec<'b, u8> = MVec::with_capacity(budget, n)?;
    wants.resize_to(n, 0)?;
    let counted = |s: u32| second.as_slice().get(s as usize).is_some_and(|t| t.count != NOT_YET);
    // 絵として届いたか・どちらかの見方で届いたか（塗りの参照先は、絵として届いた要素のものだけ）
    let drawn = |i: usize| counted(i as u32);
    let reached = |i: usize| drawn(i) || (views.split && counted(views.as_shape(i as u32)));
    // 型紙そのものの節（型紙ごとに 1 度。中の参照の写しを含む数えでも、型紙の数だけ足すので指数にならない）
    let mut template_paints = 0u64;
    // 平らにする段が足す節の写しのうち、上の数に入らないもの：pattern と marker の型紙は、使われれば付ける数に依らず中身の並びを
    // 1 度作る（中身の節の写しが 1 組）。型紙の中の中身のない filter の群に置く描かない節は、参照ごとの写しだけが展開した数に入り、
    // 型紙そのものの分が入らない（M5 の単位 S が見つけた不足。ADR-247 (3)）
    let mut copies = 0u64;
    let tally_of = |t: u32| second.as_slice().get(t as usize).copied().filter(|x| x.count != NOT_YET);
    let tally_paints = |t: u32| tally_of(t).map_or(0, |x| x.paints);
    let blanks = |t: u32| tally_of(t).map_or(0, |x| x.filtered);
    let copied = |t: u32| tally_of(t).map_or(0, |x| cap_add(x.paints, x.filtered));
    for i in 0..n {
        budget.spend(cost::OP_STEP)?;
        if !reached(i) {
            continue;
        }
        let a = start.get(i).copied().unwrap_or(0) as usize;
        let b = start.get(i.saturating_add(1)).copied().unwrap_or(0) as usize;
        for e in edges.get(a..b).unwrap_or(&[]) {
            budget.spend(cost::OP_STEP)?;
            if !matches!(e.kind, EDGE_CLIP | EDGE_MASK) || e.removed != 0 {
                continue;
            }
            if (e.target as usize) < n {
                if mark_want(nodes, &mut wants, e.target, budget)? {
                    template_paints = cap_add(template_paints, tally_paints(e.target));
                    copies = cap_add(copies, blanks(e.target));
                }
                continue;
            }
            let la = start.get(e.target as usize).copied().unwrap_or(0) as usize;
            let lb = start.get((e.target as usize).saturating_add(1)).copied().unwrap_or(0) as usize;
            for f in edges.get(la..lb).unwrap_or(&[]) {
                budget.spend(cost::OP_STEP)?;
                if f.removed == 0 && mark_want(nodes, &mut wants, f.target, budget)? {
                    template_paints = cap_add(template_paints, tally_paints(f.target));
                    copies = cap_add(copies, blanks(f.target));
                }
            }
        }
    }
    // pattern：数えが絵として届いた要素の塗り・線の参照先の pattern と、その href の鎖（輪として取り除いていない辺）に型紙の印を
    // 付ける（中身は型紙として 1 度だけ作る。型紙の節を重みに足す。C4）
    let is_pattern =
        |t: u32| nodes.get(t as usize).is_some_and(|x| x.ns == crate::xml::NS_SVG && x.local.of(input) == b"pattern");
    for i in 0..n {
        budget.spend(cost::OP_STEP)?;
        if !drawn(i) {
            continue;
        }
        let a = start.get(i).copied().unwrap_or(0) as usize;
        let b = start.get(i.saturating_add(1)).copied().unwrap_or(0) as usize;
        for e in edges.get(a..b).unwrap_or(&[]) {
            budget.spend(cost::OP_STEP)?;
            if !matches!(e.kind, EDGE_FILL | EDGE_STROKE) || e.removed != 0 || !is_pattern(e.target) {
                continue;
            }
            // 鎖をたどる（印を新しく付けた間だけ。付いていれば先も付いている）
            let mut cur = e.target;
            while mark_want(nodes, &mut wants, cur, budget)? {
                template_paints = cap_add(template_paints, tally_paints(cur));
                copies = cap_add(copies, copied(cur));
                let ca = start.get(cur as usize).copied().unwrap_or(0) as usize;
                let cb = start.get((cur as usize).saturating_add(1)).copied().unwrap_or(0) as usize;
                let mut next = None;
                for f in edges.get(ca..cb).unwrap_or(&[]) {
                    budget.spend(cost::OP_STEP)?;
                    // pattern の href は中身を受け継ぐので EDGE_USE の辺（use と同じ）
                    if f.kind == EDGE_USE && f.removed == 0 && is_pattern(f.target) {
                        next = Some(f.target);
                        break;
                    }
                }
                match next {
                    Some(t) => cur = t,
                    None => break,
                }
            }
        }
    }
    // marker：数えが届いた要素の marker-start・marker-mid・marker-end の参照先の marker に型紙の印を付ける（中身は型紙として
    // 1 度だけ作る。中身の数えは付ける要素ごとに倍で入っている。C5）
    let is_marker =
        |t: u32| nodes.get(t as usize).is_some_and(|x| x.ns == crate::xml::NS_SVG && x.local.of(input) == b"marker");
    for i in 0..n {
        budget.spend(cost::OP_STEP)?;
        if !reached(i) {
            continue;
        }
        let a = start.get(i).copied().unwrap_or(0) as usize;
        let b = start.get(i.saturating_add(1)).copied().unwrap_or(0) as usize;
        for e in edges.get(a..b).unwrap_or(&[]) {
            budget.spend(cost::OP_STEP)?;
            if matches!(e.kind, EDGE_MARKER_START | EDGE_MARKER_MID | EDGE_MARKER_END)
                && e.removed == 0
                && is_marker(e.target)
                && mark_want(nodes, &mut wants, e.target, budget)?
            {
                template_paints = cap_add(template_paints, tally_paints(e.target));
                copies = cap_add(copies, copied(e.target));
            }
        }
    }
    // feImage の参照先：数えが届いた、filter の要素の直下の feImage の中身の辺（輪として取り除いていないもの）の行き先に印を
    // 付け、祖先に道の印を付ける（中身は行き先の文書の位置の値で 1 度だけ型紙にする。中身の数えは filter を使う要素ごとに倍で
    // 入っている。型紙の節を重みに足す。M4 の単位 C2）
    let fe_image = |i: usize| {
        nodes.get(i).is_some_and(|x| {
            x.kind == KIND_ELEMENT
                && x.ns == NS_SVG
                && x.local.of(input) == b"feImage"
                && nodes
                    .get(x.parent as usize)
                    .is_some_and(|p| p.kind == KIND_ELEMENT && p.ns == NS_SVG && p.local.of(input) == b"filter")
        })
    };
    for i in 0..n {
        budget.spend(cost::OP_STEP)?;
        if !reached(i) || !fe_image(i) {
            continue;
        }
        let a = start.get(i).copied().unwrap_or(0) as usize;
        let b = start.get(i.saturating_add(1)).copied().unwrap_or(0) as usize;
        for e in edges.get(a..b).unwrap_or(&[]) {
            budget.spend(cost::OP_STEP)?;
            if e.kind == EDGE_USE
                && e.removed == 0
                && (e.target as usize) < n
                && mark_bit(
                    nodes,
                    &mut wants,
                    e.target,
                    crate::doc::walk::WANT_IMAGE,
                    crate::doc::walk::WANT_IMAGE_PATH,
                    budget,
                )?
            {
                template_paints = cap_add(template_paints, tally_paints(e.target));
                copies = cap_add(copies, blanks(e.target));
            }
        }
    }
    // グラデーションの要素：どれも文書の位置で 1 度ずつたどり、stop と計算した値を集める（参照の辺に依らない。href の鎖の
    // 先もそろう。C3）
    for (i, x) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if x.kind == crate::xml::KIND_ELEMENT
            && x.ns == crate::xml::NS_SVG
            && matches!(x.local.of(input), b"linearGradient" | b"radialGradient")
        {
            mark_want(nodes, &mut wants, i as u32, budget)?;
        }
    }
    drop(second);
    let expanded = crate::doc::weights::Expanded {
        instances: root.count,
        work: root.work,
        shapes: cap_add(root.paints, template_paints),
        copies,
        groups: root.groups,
        clip_shapes: root.shaped,
        filtered: root.filtered,
        filter_nums: root.fnums,
        image_layers: root.images,
        basic: root.basic,
        depth: root.depth,
    };
    Ok((expanded, wants))
}

/// 型紙の根 `t` に印を付け、親をたどって道の印を付ける（同じ祖先は 1 度だけ）。新しく付けたら真。
fn mark_want(nodes: &[Node], w: &mut MVec<'_, u8>, t: u32, budget: &Budget<'_>) -> Result<bool, Error> {
    mark_bit(nodes, w, t, crate::doc::walk::WANT_ROOT, crate::doc::walk::WANT_PATH, budget)
}

/// `t` に印 `bit`（`walk::WANT_ROOT`・`walk::WANT_IMAGE`）を付け、親をたどって道の印 `path`（`walk::WANT_PATH`・
/// `walk::WANT_IMAGE_PATH`。feImage の参照先への道は Chrome の箱の規則で降りるので分ける）を付ける（同じ祖先は 1 度だけ）。
/// 新しく付けたら真。
fn mark_bit(
    nodes: &[Node],
    w: &mut MVec<'_, u8>,
    t: u32,
    bit: u8,
    path: u8,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    let Some(x) = w.as_mut_slice().get_mut(t as usize) else { return Ok(false) };
    if *x & bit != 0 {
        return Ok(false);
    }
    *x |= bit;
    let mut p = nodes.get(t as usize).map_or(NONE, |x| x.parent);
    while p != NONE {
        budget.spend(cost::OP_STEP)?;
        let Some(x) = w.as_mut_slice().get_mut(p as usize) else { break };
        if *x & path != 0 {
            break;
        }
        *x |= path;
        p = nodes.get(p as usize).map_or(NONE, |x| x.parent);
    }
    Ok(true)
}

/// 2 度目の数えに渡す、取り除いた辺の行き先（図の節。[`Views`]）の 1 度目の数と、本当の輪を見分ける表。
struct Prev<'a> {
    /// 取り除いた辺の行き先（並べて重なりを除いたもの）と、その 1 度目の数
    targets: &'a [u32],
    tallies: &'a [Tally],
    /// 節ごとの、部分木の終わり（行きがけの順で最後の子孫の番号）
    end: &'a [u32],
    /// 節ごとの、自分か最も近い祖先のうち、中身を作る参照の辺が入ってくる節（なければ NONE）
    entered: &'a [u32],
    start: &'a [u32],
    edges: &'a [Edge],
    /// XML の節の数（ここから後ろは並びの節）
    n: usize,
}

impl Prev<'_> {
    fn tally(&self, t: u32, budget: &Budget<'_>) -> Result<Tally, Error> {
        let j = crate::mem::lower_bound_try(budget, self.targets, |&x| Ok(x < t))?;
        Ok(match (self.targets.get(j), self.tallies.get(j)) {
            (Some(&x), Some(&y)) if x == t => y,
            _ => Tally::ZERO,
        })
    }

    /// 要素 `x` から要素 `t` への取り除いた辺が本当の輪か：`t` が `x` 自身か祖先で、その間（`t` を除き `x` を含む）に
    /// 参照の辺で入る節がない。このとき `x` はいつも `t` の中身として作られ、M2 は `t` を描いている途中なので描かない
    /// （文書の 6 回目のレビュー）。
    fn true_cycle_element(&self, x: u32, t: u32) -> bool {
        if x as usize >= self.n || t as usize >= self.n {
            return false;
        }
        let end = self.end.get(t as usize).copied().unwrap_or(0);
        if t > x || x > end {
            return false;
        }
        let a = self.entered.get(x as usize).copied().unwrap_or(NONE);
        a == NONE || a <= t
    }

    /// 取り除いた辺 `x` → `t` が本当の輪か（`t` が並びの節なら、行き先のすべてが本当の輪のとき）。
    fn true_cycle(&self, x: u32, t: u32, budget: &Budget<'_>) -> Result<bool, Error> {
        if (t as usize) < self.n {
            return Ok(self.true_cycle_element(x, t));
        }
        let a = self.start.get(t as usize).copied().unwrap_or(0);
        let b = self.start.get((t as usize).saturating_add(1)).copied().unwrap_or(0);
        for k in a..b {
            budget.spend(cost::OP_STEP)?;
            let Some(e) = self.edges.get(k as usize) else { continue };
            if !self.true_cycle_element(x, e.target) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// 展開の数を 1 度数え、節ごとの数を返す（`prev` は 1 度目の数。あれば取り除いた辺の先をそれで足す）。
#[allow(clippy::too_many_arguments, reason = "参照の表の部分をまとめて渡す")]
fn count_pass<'b>(
    doc: &XmlDoc,
    input: &[u8],
    start: &[u32],
    edges: &[Edge],
    inherit_bits: &[u8],
    weights: &[u64],
    groupish: &[u8],
    fitems: &[crate::doc::weights::FilterCount],
    texts: &[u32],
    prev: Option<&Prev<'_>>,
    views: Views<'_>,
    budget: &'b Budget<'b>,
) -> Result<MVec<'b, Tally>, Error> {
    let nodes = doc.nodes.as_slice();
    let n = nodes.len();
    let total = views.len();
    if n == 0 {
        return Ok(MVec::new(budget));
    }
    let mut done: MVec<'_, Tally> = MVec::with_capacity(budget, total)?;
    done.resize_to(total, Tally { count: NOT_YET, ..Tally::ZERO })?;
    let mut on_stack: MVec<'_, u8> = MVec::with_capacity(budget, total)?;
    on_stack.resize_to(total, 0)?;
    let mut stack: MVec<'_, CountFrame> = MVec::new(budget);
    let mut acc: MVec<'_, Tally> = MVec::new(budget);
    // 引数は図の節（[`Views`]）
    let first_child = |s: u32| nodes.get(views.doc_node(s) as usize).map_or(NONE, |x| x.first_child);
    let edge_start = |i: u32| start.get(i as usize).copied().unwrap_or(0);
    let first_edge = |s: u32| edge_start(views.doc_node(s));
    let local_of = |s: u32| nodes.get(views.doc_node(s) as usize).filter(|x| x.ns == NS_SVG).map(|x| x.local.of(input));
    let is_use = |s: u32| local_of(s).is_some_and(|l| matches!(l, b"use" | b"feImage"));
    // 節を数え始めるときの自分の分
    let bits = |s: u32| inherit_bits.get(views.doc_node(s) as usize).copied().unwrap_or(0);
    let weight = |i: u32| weights.get(i as usize).copied().unwrap_or(0);
    let own = |s: u32| -> Tally {
        let i = views.doc_node(s);
        match nodes.get(i as usize) {
            None => Tally::ZERO,
            Some(_) => {
                let l = local_of(i).unwrap_or(&[]);
                // 画像の要素も節を 1 つ作る（矩形のパス。C7）
                let shape = u64::from((paints(l) && !matches!(l, b"use" | b"feImage")) || l == b"image");
                // 文字の中の要素は、文字の節ごとに 1 つ（塗りを使う）と、自分の 1 つ
                let parts = texts.get(i as usize).copied().map_or(0, u64::from);
                let mark = markable(l) && !matches!(l, b"use" | b"feImage");
                let b = bits(i);
                Tally {
                    count: 1,
                    paints: shape.max(parts),
                    marks: u64::from(mark),
                    users: shape.max(parts.saturating_sub(1)),
                    mpaint: 0,
                    inh: [u64::from(b & 1 != 0), u64::from(b & 2 != 0), u64::from(b & 4 != 0)],
                    work: weight(i),
                    basic: u64::from(matches!(l, b"rect" | b"circle" | b"ellipse" | b"line" | b"image")),
                    depth: 1,
                    // 群は自分の群と表示の領域の切り取りの群（入れ子の svg・symbol。C6）、形の clip も同じ
                    groups: u64::from(groupish.get(i as usize).copied().unwrap_or(0) & 3 != 0)
                        .saturating_add(u64::from(groupish.get(i as usize).copied().unwrap_or(0) & 4 != 0)),
                    shaped: u64::from(groupish.get(i as usize).copied().unwrap_or(0) & 2 != 0)
                        .saturating_add(u64::from(groupish.get(i as usize).copied().unwrap_or(0) & 4 != 0)),
                    filtered: u64::from(fitems.get(i as usize).map_or(0, |f| f.items)),
                    fnums: u64::from(fitems.get(i as usize).map_or(0, |f| f.nums)),
                    images: u64::from(l == b"feImage"),
                }
            }
        }
    };
    // つなぎ：
    // - 0 子・1 use の中身：数・塗る要素・marker を付ける要素・`mpaint` を足す。use の中身の塗る要素は use の塗りを使う
    //   （`users`）。`inherit` の数は、親（`pb` は親の inherit の印）が inherit のときだけ上へ伝わる
    // - 2 ほかの中身を作る参照：数だけを倍で
    // - 3 marker：数を倍で足し、marker の中の塗る要素の 2 倍（fill と stroke の両方）を「この要素の塗りを使う要素」に倍で
    //   足す（context-fill・context-stroke）。use から付く marker の中の塗る要素は、中身の marker を付ける要素の自分の塗りも
    //   使う（`mult2` は中身の `mpaint`）
    // - 4 塗り・線：数を `users` の倍で足し、`mpaint` に参照先の数を `mult2` の倍で足す
    // - 3 と 4 の数・群・形の clip・手間・図形は、倍率が 0（塗る中身のない use の塗り・marker を付ける要素のない use の
    //   marker）でも 1 倍は足す（数えが届いた要素の参照先は型紙の印が付き、木を作る段が中身を 1 度作る。M3 の長いファズ。
    //   ADR-194 (1)）
    let add_counts = |a: &mut Tally, t: Tally, link: u8, mult: u64, mult2: u64, pb: u8| match link {
        0 | 1 => {
            a.count = cap_add(a.count, t.count);
            a.groups = cap_add(a.groups, t.groups);
            a.shaped = cap_add(a.shaped, t.shaped);
            a.filtered = cap_add(a.filtered, t.filtered);
            a.fnums = cap_add(a.fnums, t.fnums);
            a.images = cap_add(a.images, t.images);
            a.work = cap_add(a.work, t.work);
            a.basic = cap_add(a.basic, t.basic);
            a.paints = cap_add(a.paints, t.paints);
            a.marks = cap_add(a.marks, t.marks);
            a.mpaint = cap_add(a.mpaint, t.mpaint);
            if link == 1 {
                a.users = cap_add(a.users, t.paints);
            }
            for (k, x) in a.inh.iter_mut().enumerate() {
                if pb & slot_bit(k) != 0 {
                    *x = cap_add(*x, t.inh.get(k).copied().unwrap_or(0));
                }
            }
        }
        3 => {
            // marker の中の塗る要素は fill と stroke の両方で文脈の塗りを使える（`fill: context-fill;
            // stroke: context-fill`）ので 2 倍
            let ctx = cap_mul(t.paints, 2);
            let built = mult.max(1);
            a.count = cap_add(a.count, cap_mul(t.count, built));
            a.groups = cap_add(a.groups, cap_mul(t.groups, built));
            a.shaped = cap_add(a.shaped, cap_mul(t.shaped, built));
            a.filtered = cap_add(a.filtered, cap_mul(t.filtered, built));
            a.fnums = cap_add(a.fnums, cap_mul(t.fnums, built));
            a.images = cap_add(a.images, cap_mul(t.images, built));
            a.work = cap_add(a.work, cap_mul(t.work, built));
            a.basic = cap_add(a.basic, cap_mul(t.basic, built));
            a.count = cap_add(a.count, cap_mul(ctx, mult2));
            a.paints = cap_add(a.paints, cap_mul(ctx, mult));
            a.users = cap_add(a.users, cap_mul(ctx, mult));
        }
        4 => {
            let built = mult.max(1);
            a.count = cap_add(a.count, cap_mul(t.count, built));
            a.groups = cap_add(a.groups, cap_mul(t.groups, built));
            a.shaped = cap_add(a.shaped, cap_mul(t.shaped, built));
            a.filtered = cap_add(a.filtered, cap_mul(t.filtered, built));
            a.fnums = cap_add(a.fnums, cap_mul(t.fnums, built));
            a.images = cap_add(a.images, cap_mul(t.images, built));
            a.work = cap_add(a.work, cap_mul(t.work, built));
            a.basic = cap_add(a.basic, cap_mul(t.basic, built));
            a.mpaint = cap_add(a.mpaint, cap_mul(t.count, mult2));
        }
        _ => {
            a.count = cap_add(a.count, cap_mul(t.count, mult));
            a.groups = cap_add(a.groups, cap_mul(t.groups, mult));
            a.shaped = cap_add(a.shaped, cap_mul(t.shaped, mult));
            a.filtered = cap_add(a.filtered, cap_mul(t.filtered, mult));
            a.fnums = cap_add(a.fnums, cap_mul(t.fnums, mult));
            a.images = cap_add(a.images, cap_mul(t.images, mult));
            a.work = cap_add(a.work, cap_mul(t.work, mult));
            a.basic = cap_add(a.basic, cap_mul(t.basic, mult));
            // clip・mask の中身の節の参照ごとの写し（木を作る段が平らにして足す。型紙そのものは型紙ごとに 1 度だけ、根の印を
            // 付けるときに足す。ADR-123・ADR-124）
            a.paints = cap_add(a.paints, cap_mul(t.paints, mult));
        }
    };
    let add = |a: &mut Tally, t: Tally, link: u8, mult: u64, mult2: u64, pb: u8| {
        // 深さ：子は 1 つ、use の中身は use の段と参照先の段で 2 つ深い
        let deeper = t.depth.saturating_add(if link == 1 { 2 } else { 1 });
        a.depth = a.depth.max(deeper);
        add_counts(a, t, link, mult, mult2, pb);
    };
    // 数え始める節：根と、1 度目は輪として取り除いた辺の行き先（2 度目に足す 1 度目の数が要る。行き先は根から取り除いて
    // いない辺で届かないことがある）
    let mut s0: u32 = 0;
    let mut scan = 0usize;
    // 属性だけを受け継ぐ href の先の pattern（2 度目だけ）：輪を切る段はこの辺を輪とみないので、降りると開いている途中の節に
    // 戻り、先の数が欠けたまま決まる。中身は使い手の数に依らず型紙として 1 度だけ作るので、根のあとに 1 組ずつ数えて足す
    // （ADR-247 (6)）
    let mut later: MVec<'_, u32> = MVec::new(budget);
    let mut apart = Tally::ZERO;
    loop {
        let fresh = done.get(s0 as usize).is_some_and(|t| t.count == NOT_YET);
        if fresh {
            stack.push(CountFrame {
                node: s0,
                child: first_child(s0),
                edge: first_edge(s0),
                content: NONE,
                mult: 1,
                mult2: 0,
                link: 0,
                content_prev: 0,
                pad: [0; 6],
            })?;
            acc.push(own(s0))?;
            if let Some(x) = on_stack.get_mut(s0 as usize) {
                *x = 1;
            }
            while let Some(top) = stack.last().copied() {
                budget.spend(cost::OP_STEP)?;
                // 次の行き先：（節, つなぎ, 倍率, 2 つめの倍率）
                let mut next: Option<(u32, u8, u64, u64)> = None;
                let mut frame = top;
                while frame.child != NONE {
                    budget.spend(cost::OP_STEP)?;
                    let c = frame.child;
                    let Some(x) = nodes.get(c as usize) else { break };
                    frame.child = x.next_sibling;
                    if x.kind != KIND_ELEMENT {
                        continue;
                    }
                    // 子を描かない入れ物（defs・symbol・pattern など）は、子の辺では自分の 1 つだけを数え、中身は参照の辺で
                    // 入ったときに数える（木を作る段も参照されたものだけを展開する）
                    if x.ns == NS_SVG && not_rendered(x.local.of(input)) {
                        if let Some(a) = acc.last_mut() {
                            a.count = cap_add(a.count, 1);
                            // 木を作る段は入れ物そのものを計算する（子には降りない）
                            a.work = cap_add(a.work, weight(c));
                        }
                        continue;
                    }
                    next = Some((views.child(top.node, c), 0, 1, 0));
                    break;
                }
                if next.is_none() {
                    let node = views.doc_node(top.node);
                    let end = edge_start(node.saturating_add(1));
                    while frame.edge < end {
                        budget.spend(cost::OP_STEP)?;
                        let k = frame.edge;
                        frame.edge = frame.edge.saturating_add(1);
                        let Some(e) = edges.get(k as usize) else { continue };
                        if !instancing(e, nodes, input) {
                            continue;
                        }
                        let Some(target) = views.follow(top.node, e) else { continue };
                        if attrs_only(nodes, input, node as usize, e, budget)? {
                            if prev.is_some() && e.removed == 0 {
                                later.push(target)?;
                            }
                            continue;
                        }
                        let from_use = is_use(top.node);
                        // 輪として取り除いた辺：1 度目は飛ばす。2 度目は、本当の輪でなければ先の 1 度目の数を足す（行き先へは
                        // 入らない。本当の輪は M2 も描かない。ADR-87 (1)）。取り除いた clip-path・mask・marker の参照は、木を
                        // 作る段が使わない（中身を写さない・付けない。ADR-123 (1)・`walk::used_marker`）ので、2 度目も足さない
                        // （足すと見積もりが 1 万倍を超えてふくらみ、見積もりの数で前もって確保する。ADR-195 (1)・ADR-196 (1)）。
                        // 取り除いた塗りの参照は、木を作る段が `NotYet` で断るが、ADR-86 (1) の 1 段の描き直しの数えを残す
                        // （参照の輪の切り方を Chrome と同じにするときに決める。ADR-196 (1)）
                        let removed = e.removed != 0;
                        let prev_t = match prev {
                            _ if !removed => None,
                            None => continue,
                            Some(_)
                                if matches!(
                                    e.kind,
                                    EDGE_CLIP | EDGE_MASK | EDGE_MARKER_START | EDGE_MARKER_MID | EDGE_MARKER_END
                                ) =>
                            {
                                continue;
                            }
                            Some(p) if p.true_cycle(node, e.target, budget)? => {
                                if e.kind == EDGE_USE && from_use {
                                    frame.content = NONE;
                                    frame.content_prev = 0;
                                }
                                continue;
                            }
                            Some(p) => Some(p.tally(target, budget)?),
                        };
                        if e.kind == EDGE_USE && from_use {
                            frame.content = target;
                            frame.content_prev = u8::from(removed);
                            if let Some(t) = prev_t {
                                if let Some(a) = acc.last_mut() {
                                    add(a, t, 1, 1, 0, bits(top.node));
                                }
                                continue;
                            }
                            next = Some((target, 1, 1, 0));
                            break;
                        }
                        // 塗りの参照先は「この要素の塗りを使う要素」の数の倍（自分・use の中身の塗る要素・marker の中の塗る要素。
                        // 辺は use の中身、marker、塗りの順に張るので、ここまでに数え終えている）。use の marker は中身の marker を
                        // 付ける要素の数の倍
                        let content = if frame.content_prev != 0 {
                            match prev {
                                Some(p) => Some(p.tally(frame.content, budget)?),
                                None => None,
                            }
                        } else {
                            done.get(frame.content as usize).copied().filter(|t| t.count != NOT_YET)
                        };
                        let users = acc.last().map_or(1, |a| a.users);
                        let marks_here = if from_use {
                            content.map_or(0, |t| t.marks)
                        } else {
                            u64::from(local_of(top.node).is_some_and(markable))
                        };
                        let (link, mult, mult2) = match e.kind {
                            EDGE_FILL | EDGE_STROKE => (4, users, marks_here),
                            EDGE_MARKER_START | EDGE_MARKER_MID | EDGE_MARKER_END => {
                                (3, marks_here, if from_use { content.map_or(0, |t| t.mpaint) } else { 0 })
                            }
                            // use の受け継がない参照は、中身の中で inherit の鎖で use の値を受け取る要素の分も実体になる
                            EDGE_CLIP | EDGE_MASK | EDGE_FILTER if from_use => {
                                let k = match e.kind {
                                    EDGE_CLIP => 0usize,
                                    EDGE_MASK => 1,
                                    _ => 2,
                                };
                                (2, cap_add(1, content.map_or(0, |t| t.inh.get(k).copied().unwrap_or(0))), 0)
                            }
                            _ => (2, 1, 0),
                        };
                        if let Some(t) = prev_t {
                            if let Some(a) = acc.last_mut() {
                                add(a, t, link, mult, mult2, bits(top.node));
                            }
                            continue;
                        }
                        next = Some((target, link, mult, mult2));
                        break;
                    }
                }
                if let Some(x) = stack.last_mut() {
                    *x = frame;
                }
                match next {
                    Some((t, link, mult, mult2)) => {
                        let d = done.get(t as usize).copied().unwrap_or(Tally::ZERO);
                        if d.count != NOT_YET {
                            if let Some(a) = acc.last_mut() {
                                add(a, d, link, mult, mult2, bits(top.node));
                            }
                        } else if on_stack.get(t as usize).copied() == Some(0) {
                            if let Some(x) = on_stack.get_mut(t as usize) {
                                *x = 1;
                            }
                            stack.push(CountFrame {
                                node: t,
                                child: first_child(t),
                                edge: first_edge(t),
                                content: NONE,
                                mult,
                                mult2,
                                link,
                                content_prev: 0,
                                pad: [0; 6],
                            })?;
                            acc.push(own(t))?;
                        }
                    }
                    None => {
                        stack.pop();
                        let mine = acc.pop().unwrap_or(Tally::ZERO);
                        if let Some(c) = done.get_mut(top.node as usize) {
                            *c = mine;
                        }
                        if let Some(x) = on_stack.get_mut(top.node as usize) {
                            *x = 0;
                        }
                        if let Some(a) = acc.last_mut() {
                            add(a, mine, top.link, top.mult, top.mult2, stack.last().map_or(0, |f| bits(f.node)));
                        }
                    }
                }
            }
        }
        if prev.is_some() {
            if fresh && s0 != 0 {
                add(&mut apart, done.get(s0 as usize).copied().unwrap_or(Tally::ZERO), 4, 1, 0, 0);
            }
            match later.pop() {
                Some(t) => s0 = t,
                None => break,
            }
            continue;
        }
        let mut found = None;
        // 見方を分けた文書では、辺ごとに 2 度（絵と形）見る
        while let Some(e) = edges.get(if views.split { scan >> 1 } else { scan }) {
            budget.spend(cost::OP_STEP)?;
            let as_shape = views.split && scan & 1 == 1;
            scan = scan.saturating_add(1);
            if e.removed != 0 && (!as_shape || e.kind == EDGE_USE) {
                found = Some(if as_shape { views.as_shape(e.target) } else { e.target });
                break;
            }
        }
        match found {
            Some(t) => s0 = t,
            None => break,
        }
    }
    if let Some(root) = done.get_mut(0) {
        add(root, apart, 4, 1, 0, 0);
    }
    Ok(done)
}

/// 値の前の空白を除いた頭が `#` か（読むバイトを塊ずつ払う）。
fn starts_with_hash(v: &[u8], budget: &Budget<'_>) -> Result<bool, Error> {
    let mut meter = crate::xml::lex::ScanMeter::new(0, v.len());
    for (k, &c) in v.iter().enumerate() {
        meter.pay(budget, k)?;
        if !matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0C) {
            return Ok(c == b'#');
        }
    }
    Ok(false)
}

/// 塗りの参照先になる要素。
const PAINT_SERVERS: &[&[u8]] = &[b"linearGradient", b"radialGradient", b"pattern"];
const GRADIENTS: &[&[u8]] = &[b"linearGradient", b"radialGradient"];

/// 要素 `local` の `href` が指せる要素（空ならどれでも）。グラデーションはグラデーション、pattern は pattern から属性と中身を
/// 受け継ぐ（SVG 2 §14.2・§14.3）。filter の href（FE 1 §5）は Chrome がたどらないので辺にしない（ADR-198 (4)(g)）。
fn href_targets(local: &[u8]) -> &'static [&'static [u8]] {
    match local {
        b"linearGradient" | b"radialGradient" => GRADIENTS,
        b"pattern" => &[b"pattern"],
        _ => &[],
    }
}

/// 参照先 `t` が使える種類の要素か（`want` が空ならどれでも）。種類の合わない参照は辺にしない（使わない参照で輪を作らない。
/// 文書の 1 回目のレビュー。ADR-78 (8)）。
fn target_kind_ok(nodes: &[Node], input: &[u8], t: u32, want: &[&[u8]]) -> bool {
    want.is_empty()
        || nodes.get(t as usize).is_some_and(|x| x.ns == NS_SVG && want.iter().any(|w| x.local.of(input) == *w))
}

/// 子を描く入れ物か（図形・use・image の子は描かない。文字の要素の子は文字の中身）。
pub(crate) fn renders_children(local: &[u8]) -> bool {
    matches!(local, b"svg" | b"g" | b"a" | b"switch" | b"text" | b"tspan" | b"textPath")
}

/// 要素が親の文脈で描かれうるか（SVG 2 の内容のモデルの近いもの）：文字の中（`in_text`）では文字の中身の要素（tspan・
/// textPath・tref）と `a` だけ、文字の外では文字の中身の要素と `stop`・フィルタの要素（fe…）を描かない（文書の 1 回目の
/// レビュー。Chrome・usvg と同じ）。
pub(crate) fn fits(local: &[u8], in_text: bool) -> bool {
    let text_content = matches!(local, b"tspan" | b"textPath" | b"tref");
    if in_text { text_content || local == b"a" } else { !text_content && local != b"stop" && !local.starts_with(b"fe") }
}

/// 子を描かない入れ物（参照の辺で入ったときだけ中をたどる）。
pub(crate) fn not_rendered(local: &[u8]) -> bool {
    matches!(
        local,
        b"defs"
            | b"symbol"
            | b"clipPath"
            | b"mask"
            | b"pattern"
            | b"marker"
            | b"linearGradient"
            | b"radialGradient"
            | b"filter"
            | b"title"
            | b"desc"
            | b"metadata"
            | b"style"
            | b"script"
            | b"foreignObject"
    )
}

/// 参照ごとに中身を作る辺か（中身を作らない href と、グラデーションへの塗り（stop だけで、描く要素を作らない）は数えない）。
fn instancing(e: &Edge, nodes: &[Node], input: &[u8]) -> bool {
    match e.kind {
        EDGE_HREF | EDGE_TEXT => false,
        EDGE_FILL | EDGE_STROKE => !nodes
            .get(e.target as usize)
            .is_some_and(|t| matches!(t.local.of(input), b"linearGradient" | b"radialGradient")),
        _ => true,
    }
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
