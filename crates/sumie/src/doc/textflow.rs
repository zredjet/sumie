//! `text` の中のたどり（FR-TX-02・08・09・14。ADR-69 (7)・ADR-223 (6)・ADR-227）：描く字の並びと、要素ごとの値・位置の指定・字の範囲を
//! 出す。文字を木に入れる段が使う（字を要素の位置の指定に割り当てるのと、書体を選んで組むのは `text`）。
//!
//! - 字になるのは `text`・`tspan`・文字の中の `a`・`textPath` の文字の節だけ。ほかの要素（`tref`・`switch`・`g`・図形・入れ子の `text`・
//!   `title` など）は部分木ごとないのと同じ。`a` の直下の `a`・`tspan` の中の `textPath`・`display: contents` の `a` も同じ（Chrome と同じ）
//! - 空白のまとめは `text` の全体で 1 度に（要素の境・注釈・描かない要素をまたぐ）。まとめる空白は空白・タブ・LF・CR で、前の字がまとめる
//!   空白なら捨てる。頭と終わりのまとめる空白も捨てる。残す空白（`white-space: pre` など）は、改行もタブもそれぞれ空白 1 つ。残す空白でも
//!   折り返す値（`pre-wrap`・`break-spaces`）なら、空白だけの文字の節はないのと同じ（Chrome と同じ）
//! - `text-transform` は文字の節ごとに写す（語の境は節と要素をまたいで見る。語の終わりの `Σ` は節の中だけで決まる）。字の数は写したあとの数
//! - `display: contents` の `tspan` は、位置・`textLength`・箱に効く値（塗り・効果・基準線のずらし）を使わず、文字の値だけが中の字に効く
//! - 位置の並び（`x`・`y`・`dx`・`dy`・`rotate`）は、書いたとおりの並びを、その要素の字の数まで持つ（字への割り当て（内側の勝ち・結合する
//!   記号の読み飛ばし）は `text` の段）

use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::refs::HIDDEN_SELF;
use crate::doc::walk::{TextStart, WalkItem};
use crate::error::{Error, Later};
use crate::mem::{MVec, Plain};
use crate::style::computed::{Axis, Base, Bufs, Computed, FX_CONTENTS, PropIds, VISIBLE, compute, resolve, upright};
use crate::style::text::{TRANSFORM_CAPITALIZE, TRANSFORM_LOWER, TRANSFORM_UPPER, WS_PRESERVE, WS_WRAP};
use crate::style::text_values::{Role, TextCx, TextIds, TextValues, text_values};
use crate::unicode::case::{CaseLang, lower, title, upper};
use crate::unicode::{Category, props};
use crate::values::svgnum::number_list_f32;
use crate::values::{Unit, Values};
use crate::xml::lex::Span;
use crate::xml::{KIND_TEXT, NONE, NS_NONE, NS_SVG, Node};

/// 数の並びの中の範囲（[`TextFlow::nums`]）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct NumRange {
    pub(crate) from: u32,
    pub(crate) to: u32,
}

impl Plain for NumRange {}

impl NumRange {
    /// 頭の `n` 個までにする（末尾の空白を落としたあとも、並びを字の数までに保つ）。
    fn cut(&mut self, n: u32) {
        self.to = self.to.min(self.from.saturating_add(n));
    }
}

/// 字 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FlowChar {
    pub(crate) c: char,
    /// 字を持つ要素（[`TextFlow::elems`] の番号）
    pub(crate) elem: u32,
    /// 文字の節の頭の字か（塗り重ねの区切りが切れる。ADR-227 (4)）
    pub(crate) first: u8,
    pub(crate) pad: [u8; 3],
}

impl Plain for FlowChar {}

/// 要素 1 つ（`text` が 0 番。行きがけの順）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlowElem {
    /// 節の番号
    pub(crate) node: u32,
    /// 親の要素（[`TextFlow::elems`] の番号。`text` は NONE）
    pub(crate) parent: u32,
    /// 文字の値（[`TextFlow::values`] の番号。親か直前に置いたものと同じ値なら、番号も同じ）
    pub(crate) values: u32,
    /// 描くのに使う計算した値（[`TextFlow::styles`] の番号。箱のない `tspan` は、箱のある親のもの）
    pub(crate) style: u32,
    /// 自分の計算した値（中の要素が受け継ぐ。箱のある要素なら `style` と同じ）。値が親か直前に置いたものと同じなら、番号も同じ
    pub(crate) own_style: u32,
    /// 自分か、箱のあるいちばん近い祖先（[`TextFlow::elems`] の番号。[`FlowElem::boxless`] でなければ自分）
    pub(crate) boxed: u32,
    /// 字の範囲（中の要素の字も）
    pub(crate) from: u32,
    pub(crate) to: u32,
    /// 位置の並び（ユーザー単位。`rotate` は度。終わりの値はその要素の残りの字にも効く）
    pub(crate) x: NumRange,
    pub(crate) y: NumRange,
    pub(crate) dx: NumRange,
    pub(crate) dy: NumRange,
    pub(crate) rotate: NumRange,
    /// `textLength`（ユーザー単位。0 なら指定なし）
    pub(crate) text_length: f64,
    /// `lengthAdjust: spacingAndGlyphs` か
    pub(crate) glyphs: u8,
    /// `display: contents` で箱を作らない `tspan` か（効果の群を作らない）
    pub(crate) boxless: u8,
    /// `textPath` か、その中か
    pub(crate) on_path: u8,
    pub(crate) pad: [u8; 1],
}

impl Plain for FlowElem {}

/// `text` 1 つのたどりの結果。
pub(crate) struct TextFlow<'b> {
    pub(crate) elems: MVec<'b, FlowElem>,
    pub(crate) values: MVec<'b, TextValues>,
    pub(crate) styles: MVec<'b, Computed>,
    pub(crate) nums: MVec<'b, f64>,
    pub(crate) chars: MVec<'b, FlowChar>,
    /// まだ描かない機能（M6）を使う最初の字の種類と、その要素の節
    pub(crate) later: Option<(Later, u32)>,
    /// 解けない長さがあった（% の基準がない）
    pub(crate) unsure: bool,
}

/// プロパティの番号の表（たどりの前に 1 度だけ作る）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct FlowIds {
    props: PropIds,
    text: TextIds,
}

impl FlowIds {
    pub(crate) fn new() -> FlowIds {
        FlowIds { props: PropIds::new(), text: TextIds::new() }
    }
}

/// たどりの段。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct FlowFrame {
    elem: u32,
    /// 次に見る子
    child: u32,
}

impl Plain for FlowFrame {}

/// 直前に出した字。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LastChar {
    /// まだ出していない
    Start,
    /// まとめる空白
    Space,
    /// ほかの字と、残す空白
    Other,
}

/// たどりの途中の状態。
struct FlowWalk<'a, 'd, 'b> {
    d: &'a Document<'d>,
    item: &'a WalkItem,
    ids: &'a FlowIds,
    bufs: Bufs<'a>,
    base: Base,
    budget: &'b Budget<'b>,
    out: TextFlow<'b>,
    last: LastChar,
    word: WordState,
}

/// 描く `text`（`item`）の中をたどる。
pub(crate) fn text_flow<'b>(
    d: &Document<'_>,
    item: &WalkItem,
    start: &TextStart,
    ids: &FlowIds,
    budget: &'b Budget<'b>,
) -> Result<TextFlow<'b>, Error> {
    let mut w = FlowWalk {
        d,
        item,
        ids,
        bufs: Bufs { input: d.input, store: d.xml.store.as_slice(), sheet: d.sheet.text.as_slice() },
        base: start.base,
        budget,
        out: TextFlow {
            elems: MVec::new(budget),
            values: MVec::new(budget),
            styles: MVec::new(budget),
            nums: MVec::new(budget),
            chars: MVec::new(budget),
            later: None,
            unsure: false,
        },
        last: LastChar::Start,
        word: WordState::Out,
    };
    // `font-size-adjust: from-font` を書いた祖先の値を、番号で指せるように先に置く
    let mut values = start.values;
    if let Some(mut owner) = start.owner {
        owner.adjust_owner = 0;
        w.out.values.push(owner)?;
        values.adjust_owner = 0;
    } else if values.adjust_from != 0 {
        values.adjust_owner = 0;
    }
    let mut stack = MVec::new(budget);
    let Some(n) = d.xml.node(item.node) else { return Ok(w.out) };
    w.out.styles.push(item.computed)?;
    w.out.values.push(values)?;
    let at = w.out.values.len().saturating_sub(1) as u32;
    let elem = w.push_elem(item.node, NONE, at, (0, 0), (false, false))?;
    stack.push(FlowFrame { elem, child: n.first_child })?;
    while let Some(top) = stack.last_mut() {
        budget.spend(cost::OP_STEP)?;
        let (elem, node) = (top.elem, top.child);
        let Some(n) = d.xml.node(node) else {
            w.leave_elem(elem)?;
            stack.pop();
            continue;
        };
        top.child = n.next_sibling;
        if n.kind == KIND_TEXT {
            w.text_node(n, elem)?;
        } else if let Some(inner) = w.enter_elem(node, n, elem)? {
            stack.push(FlowFrame { elem: inner, child: n.first_child })?;
        }
    }
    w.finish()?;
    Ok(w.out)
}

impl<'b> FlowWalk<'_, '_, 'b> {
    fn push_elem(
        &mut self,
        node: u32,
        parent: u32,
        values: u32,
        (style, own_style): (u32, u32),
        (boxless, on_path): (bool, bool),
    ) -> Result<u32, Error> {
        let id = self.out.elems.len() as u32;
        let from = self.out.chars.len() as u32;
        let above = self.out.elems.get(parent as usize).map_or(id, |e| e.boxed);
        let none = NumRange::default();
        self.out.elems.push(FlowElem {
            node,
            parent,
            values,
            style,
            own_style,
            boxed: if boxless { above } else { id },
            from,
            to: from,
            x: none,
            y: none,
            dx: none,
            dy: none,
            rotate: none,
            text_length: 0.0,
            glyphs: 0,
            boxless: u8::from(boxless),
            on_path: u8::from(on_path),
            pad: [0; 1],
        })?;
        Ok(id)
    }

    /// 要素が `a` か。
    fn is_link(&self, elem: u32) -> bool {
        let n = self.out.elems.get(elem as usize).and_then(|e| self.d.xml.node(e.node));
        n.is_some_and(|n| n.local.of(self.d.input) == b"a")
    }

    /// 要素の、箱のあるいちばん近い要素（自分も）。
    fn boxed(&self, elem: u32) -> u32 {
        self.out.elems.get(elem as usize).map_or(NONE, |e| e.boxed)
    }

    /// 子の要素に入る（字にならない要素なら None）。
    fn enter_elem(&mut self, node: u32, n: &Node, parent: u32) -> Result<Option<u32>, Error> {
        let d = self.d;
        let budget = self.budget;
        let local = n.local.of(d.input);
        let Some(up) = self.out.elems.get(parent as usize).copied() else { return Ok(None) };
        // `a` の中の `a` は描かない。見るのは箱のある祖先（`display: contents` の `tspan` は飛ばす）。`textPath` は、`text` の子か、箱の上で
        // `text` のすぐ下の `a` の子だけ（どちらも Chrome と同じ）
        let role = match local {
            _ if n.ns != NS_SVG => return Ok(None),
            b"tspan" => Role::Span,
            b"textPath" if parent == 0 || (self.is_link(parent) && self.boxed(up.parent) == 0) => Role::Span,
            b"a" if !self.is_link(up.boxed) => Role::Link,
            _ => return Ok(None),
        };
        let in_use = self.item.context.is_some();
        if in_use && !crate::css::matcher::kept_in_use_shadow(n, d.input) {
            return Ok(None);
        }
        let specs = d.styles.of_in(self.item.shadow, node);
        let Some(outer) = self.out.styles.get(up.own_style as usize) else { return Ok(None) };
        let c = compute(outer, specs, &self.ids.props, &self.bufs, &self.base, budget)?;
        let contents = c.fx & FX_CONTENTS != 0;
        let hidden = d.refs.hidden.as_slice().get(node as usize).copied().unwrap_or(0) & HIDDEN_SELF != 0;
        // `display: contents` は `tspan` だけが中の字を残し、自分の条件も見ない（Chrome と同じ）
        if c.display_none != 0 || (contents && local != b"tspan") || (hidden && !contents) {
            return Ok(None);
        }
        let own = self.out.values.len() as u32;
        let Some(before) = self.out.values.get(up.values as usize).copied() else { return Ok(None) };
        let cx = TextCx { doc: &d.xml, bufs: self.bufs, ids: &self.ids.text, base: self.base };
        let mut values = text_values(&cx, &before, specs, n, node, role, &c, own, budget)?;
        let own_style = shared(&mut self.out.styles, up.own_style, c, budget)?;
        let style = if contents {
            values.unshift(&before);
            up.style
        } else {
            own_style
        };
        let on_path = up.on_path != 0 || local == b"textPath";
        let values = shared(&mut self.out.values, up.values, values, budget)?;
        self.push_elem(node, parent, values, (style, own_style), (contents, on_path)).map(Some)
    }

    /// 文字の節 1 つ。
    fn text_node(&mut self, n: &Node, elem: u32) -> Result<(), Error> {
        let d = self.d;
        let budget = self.budget;
        let Some(at) = self.out.elems.get(elem as usize).map(|e| e.values) else { return Ok(()) };
        let Some(v) = self.out.values.get(at as usize).copied() else { return Ok(()) };
        let keep = v.space == WS_PRESERVE;
        let lang = if v.transform == 0 { CaseLang::Root } else { CaseLang::of(v.lang(&d.xml, d.input, budget)?) };
        let text = d.xml.text(d.input, n);
        if keep
            && v.wrap == WS_WRAP
            && self.skip_while(text, 0, |b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))? == text.len()
        {
            return Ok(());
        }
        let (mut at, mut first) = (0usize, true);
        // 語の終わりの `Σ` を決める、前の字
        let mut cased = false;
        while let Some((c, next)) = char_at(text, at) {
            budget.spend(cost::TEXT_CHAR)?;
            at = next;
            if matches!(c, ' ' | '\t' | '\n' | '\r') {
                cased = false;
                self.word = WordState::Out;
                if keep || self.last == LastChar::Other {
                    self.emit(' ', elem, &mut first)?;
                    self.last = if keep { LastChar::Other } else { LastChar::Space };
                }
                continue;
            }
            self.last = LastChar::Other;
            let head = self.word.advance(c);
            match v.transform {
                TRANSFORM_UPPER => {
                    budget.spend(cost::UNICODE_UPPER)?;
                    for &x in upper(c, lang).as_slice() {
                        self.emit(x, elem, &mut first)?;
                    }
                }
                TRANSFORM_CAPITALIZE if head => {
                    budget.spend(cost::UNICODE_CASE)?;
                    for &x in title(c, lang).as_slice() {
                        self.emit(x, elem, &mut first)?;
                    }
                }
                TRANSFORM_LOWER => {
                    budget.spend(cost::UNICODE_CASE)?;
                    let after = char_at(text, at);
                    if c == 'Σ' && cased && !cased_after(text, at, budget)? {
                        self.emit('ς', elem, &mut first)?;
                    } else if c == 'I'
                        && lang == CaseLang::Turkic
                        && let Some(('\u{307}', next)) = after
                    {
                        // トルコ語の `I` と上の点は、点のある i
                        at = next;
                        self.emit('i', elem, &mut first)?;
                    } else {
                        for &x in lower(c, lang).as_slice() {
                            self.emit(x, elem, &mut first)?;
                        }
                    }
                    if !case_ignorable(c) {
                        cased = is_cased(c);
                    }
                }
                _ => self.emit(c, elem, &mut first)?,
            }
        }
        Ok(())
    }

    fn emit(&mut self, c: char, elem: u32, first: &mut bool) -> Result<(), Error> {
        self.out.chars.push(FlowChar { c, elem, first: u8::from(*first), pad: [0; 3] })?;
        *first = false;
        Ok(())
    }

    /// 要素を出る：字の範囲を閉じて、位置の並びを読む。
    fn leave_elem(&mut self, elem: u32) -> Result<(), Error> {
        let d = self.d;
        let to = self.out.chars.len() as u32;
        let Some(mut e) = self.out.elems.get(elem as usize).copied() else { return Ok(()) };
        e.to = to;
        let n = d.xml.node(e.node).filter(|n| n.local.of(d.input) != b"a");
        if let Some(n) = n
            && e.boxless == 0
            && e.from < to
        {
            let max = to.saturating_sub(e.from);
            let Some(size) = self.out.values.get(e.values as usize).map(|v| v.size) else { return Ok(()) };
            let own = self.out.styles.get(e.own_style as usize);
            let (line, vertical) = own.map_or((0.0, 0), |c| (c.line_height, c.vertical));
            let unit = LengthCx { size, line, max, vertical };
            e.x = self.lengths(n, b"x", Axis::X, unit)?;
            e.y = self.lengths(n, b"y", Axis::Y, unit)?;
            e.dx = self.lengths(n, b"dx", Axis::X, unit)?;
            e.dy = self.lengths(n, b"dy", Axis::Y, unit)?;
            e.rotate = self.rotations(n, max)?;
            if let Some(v) = d.xml.attr(d.input, n, NS_NONE, b"textLength", self.budget)?
                && let Some(l) = self.one_length(v, Span::new(0, v.len()), Axis::X, unit)?
                && l > 0.0
            {
                e.text_length = l;
                let adjust = d.xml.attr(d.input, n, NS_NONE, b"lengthAdjust", self.budget)?;
                e.glyphs = u8::from(adjust == Some(b"spacingAndGlyphs"));
            }
        }
        if let Some(x) = self.out.elems.get_mut(elem as usize) {
            *x = e;
        }
        Ok(())
    }

    /// 長さ 1 つ（`range` は `s` の中。長さとして読めなければ None）。
    fn one_length(&mut self, s: &[u8], range: Span, axis: Axis, unit: LengthCx) -> Result<Option<f64>, Error> {
        let mut v = Values::new(s, range, self.budget);
        let Some(l) = v.length(true)? else { return Ok(None) };
        if !v.at_end()? {
            return Ok(None);
        }
        let out = resolve(upright(l, unit.vertical), unit.size, unit.line, &self.base, axis);
        if out.is_none() && (l.unit == Unit::Percent || l.unit.viewport()) {
            self.out.unsure = true;
        }
        Ok(out)
    }

    /// 長さの並び（`x`・`y`・`dx`・`dy`。Chrome と同じ読み方）：空白か `,` までを 1 つの値として読み、後ろの「空白* `,`? 空白*」を飛ばす。
    /// 値が空ならそこで終わる（頭の空白・`,,`）。長さとして読めない値が 1 つでもあれば、並びの全体を捨てる。
    fn lengths(&mut self, n: &Node, name: &[u8], axis: Axis, unit: LengthCx) -> Result<NumRange, Error> {
        let d = self.d;
        let Some(s) = d.xml.attr(d.input, n, NS_NONE, name, self.budget)? else { return Ok(NumRange::default()) };
        let from = self.out.nums.len();
        let mut at = 0usize;
        while at < s.len() {
            let end = self.skip_while(s, at, |b| !is_space(b) && b != b',')?;
            if end == at {
                break;
            }
            let Some(x) = self.one_length(s, Span::new(at, end), axis, unit)? else {
                self.out.nums.truncate(from);
                return Ok(NumRange::default());
            };
            if (self.out.nums.len().saturating_sub(from) as u64) < u64::from(unit.max) {
                self.out.nums.push(x)?;
            }
            at = self.skip_while(s, end, is_space)?;
            if s.get(at) == Some(&b',') {
                at = self.skip_while(s, at.saturating_add(1), is_space)?;
            }
        }
        Ok(NumRange { from: from as u32, to: self.out.nums.len() as u32 })
    }

    /// `f` の続くバイトの終わり。
    fn skip_while(&self, s: &[u8], mut at: usize, f: impl Fn(u8) -> bool) -> Result<usize, Error> {
        while s.get(at).is_some_and(|&b| f(b)) {
            self.budget.spend(cost::OP_STEP)?;
            at = at.saturating_add(1);
        }
        Ok(at)
    }

    /// `rotate`（数の並び。壊れた値が 1 つでもあれば全体を捨てる）。
    fn rotations(&mut self, n: &Node, max: u32) -> Result<NumRange, Error> {
        let d = self.d;
        let Some(s) = d.xml.attr(d.input, n, NS_NONE, b"rotate", self.budget)? else { return Ok(NumRange::default()) };
        let from = self.out.nums.len();
        let nums = &mut self.out.nums;
        let ok = number_list_f32(s, Span::new(0, s.len()), self.budget, &mut |x| {
            if (nums.len().saturating_sub(from) as u64) < u64::from(max) {
                nums.push(x)?;
            }
            Ok(())
        })?;
        if ok.is_none() {
            self.out.nums.truncate(from);
            return Ok(NumRange::default());
        }
        Ok(NumRange { from: from as u32, to: self.out.nums.len() as u32 })
    }

    /// 終わりのまとめる空白を捨てて、まだ描かない機能の印を見る。
    fn finish(&mut self) -> Result<(), Error> {
        let budget = self.budget;
        if self.last == LastChar::Space {
            self.out.chars.pop();
            let len = self.out.chars.len() as u32;
            for e in self.out.elems.as_mut_slice() {
                budget.spend(cost::OP_STEP)?;
                // 整数の小さい方
                e.from = e.from.min(len);
                e.to = e.to.min(len);
                let n = e.to.saturating_sub(e.from);
                for r in [&mut e.x, &mut e.y, &mut e.dx, &mut e.dy, &mut e.rotate] {
                    r.cut(n);
                }
                if n == 0 {
                    (e.text_length, e.glyphs) = (0.0, 0);
                }
            }
        }
        let mut seen = NONE;
        for c in self.out.chars.as_slice() {
            budget.spend(cost::OP_STEP)?;
            if c.elem == seen {
                continue;
            }
            seen = c.elem;
            let Some(e) = self.out.elems.get(seen as usize) else { continue };
            let Some(v) = self.out.values.get(e.values as usize) else { continue };
            let visible = self.out.styles.get(e.style as usize).is_some_and(|c| c.visibility == VISIBLE);
            if let Some(l) = later_of(v, e.on_path != 0, visible) {
                self.out.later = Some((l, e.node));
                break;
            }
        }
        Ok(())
    }
}

/// 値を置いて番号を返す。親のもの（`up`）か最後に置いたものと同じなら、その番号を使い回す（書き方の同じ `tspan` が並んでも、要素ごとに
/// 持たない）。
fn shared<T: Plain + PartialEq>(all: &mut MVec<'_, T>, up: u32, x: T, budget: &Budget<'_>) -> Result<u32, Error> {
    budget.spend(cost::TEXT_SHARE)?;
    let len = all.len() as u32;
    let last = len.saturating_sub(1);
    for at in [up, last] {
        if all.get(at as usize) == Some(&x) {
            return Ok(at);
        }
    }
    all.push(x)?;
    Ok(len)
}

/// 長さを解く文脈（文字の大きさ・行の高さと、持つ数の上限）。
#[derive(Debug, Clone, Copy)]
struct LengthCx {
    size: f64,
    line: f64,
    max: u32,
    /// 縦書きか（`vi`・`vb` の向き）
    vertical: u8,
}

/// 字の要素の、まだ描かない機能（M6）。飾りと基準線は見える字だけに効く。`unicode-bidi` だけでは順が変わらない（右から左の字は組版の段が
/// 印を付ける）。
fn later_of(v: &TextValues, on_path: bool, visible: bool) -> Option<Later> {
    if on_path {
        Some(Later::TextPath)
    } else if v.vertical != 0 {
        Some(Later::VerticalText)
    } else if v.rtl != 0 {
        Some(Later::Direction)
    } else if visible && v.baseline != 0 {
        Some(Later::Baseline)
    } else if visible && v.lines != 0 {
        Some(Later::TextDecoration)
    } else {
        None
    }
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// `s` の `at` の字と、次の字の位置（XML の段が UTF-8 と確かめたバイト）。
fn char_at(s: &[u8], at: usize) -> Option<(char, usize)> {
    let b = u32::from(*s.get(at)?);
    let (len, mut code) = match b {
        0..=0x7f => (1usize, b),
        0x80..=0xdf => (2, b & 0x1f),
        0xe0..=0xef => (3, b & 0x0f),
        _ => (4, b & 0x07),
    };
    let end = at.saturating_add(len);
    for &x in s.get(at.saturating_add(1)..end)? {
        code = (code << 6) | u32::from(x & 0x3f);
    }
    Some((char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER), end))
}

/// 語の境（`text-transform: capitalize`）の状態。Chrome の動きに合わせた、UAX #29 の語の区切りの一部：文字と数字と `_` の続きが 1 つの語で、
/// 語の中の `'`・`’`・`·` などは語を切らず、`.`・`:`・`-` は切る。漢字・かな・ハングルは語を切る（大文字のない字なので、後ろの字だけに
/// 効く）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WordState {
    /// 語の外
    Out,
    /// 語の中だが、まだ文字も数字もない（頭の `_`・`ʼ`）
    Head,
    /// 語の中で、終わりが文字
    Letter,
    /// 語の中で、終わりが数字か `_`
    Digit,
    /// 文字の後ろの `'` など（次が文字なら語の続き）
    Middle,
}

impl WordState {
    /// 字 `c` に進む。`c` が語の最初の文字なら真（大文字にする字）。
    fn advance(&mut self, c: char) -> bool {
        use WordState::*;
        let p = props(c);
        let (next, head) = match p.category() {
            // 結合する記号と見えない字は、前の字に付く（ZWSP だけは語を切る）
            Category::Mn | Category::Mc | Category::Me | Category::Cf if c != '\u{200b}' => return false,
            Category::Nd => (Digit, false),
            Category::Pc => match *self {
                Letter | Digit => (Digit, false),
                _ => (Head, false),
            },
            // 後ろの字に付けて書く修飾の記号は、語の頭では飛ばす
            Category::Lm | Category::Sk if matches!(c, '\u{2b9}'..='\u{2df}') => match *self {
                Letter | Digit | Middle => (Letter, false),
                _ => (Head, false),
            },
            _ if breaks_words(c) => (Out, false),
            Category::Lu | Category::Ll | Category::Lt | Category::Lm | Category::Lo | Category::Nl => {
                (Letter, matches!(*self, Out | Head))
            }
            // 丸や四角で囲んだ英字
            Category::So if matches!(c, 'Ⓐ'..='ⓩ' | '\u{1f130}'..='\u{1f149}' | '\u{1f150}'..='\u{1f169}' | '\u{1f170}'..='\u{1f189}') => {
                (Letter, matches!(*self, Out | Head))
            }
            _ => match (*self, c) {
                (
                    Letter,
                    '\'' | '\u{b7}' | '\u{387}' | '\u{55f}' | '\u{5f4}' | '\u{2018}' | '\u{2019}' | '\u{2024}'
                    | '\u{2027}' | '\u{ff07}',
                ) => (Middle, false),
                _ => (Out, false),
            },
        };
        *self = next;
        head
    }
}

/// 語の区切りで、隣の文字とつながらない文字（漢字・かな・ハングル）。
fn breaks_words(c: char) -> bool {
    matches!(
        c,
        '\u{1100}'..='\u{11ff}'
            | '\u{2e80}'..='\u{31ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{a960}'..='\u{a97f}'
            | '\u{ac00}'..='\u{d7ff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff66}'..='\u{ffdc}'
            | '\u{1b000}'..='\u{1b16f}'
            | '\u{20000}'..='\u{3ffff}'
    )
}

/// 大文字か小文字の区別のある字か（Unicode の Cased。修飾の字の一部は数えない）。
fn is_cased(c: char) -> bool {
    matches!(props(c).category(), Category::Lu | Category::Ll | Category::Lt)
}

/// 大文字小文字の文脈で飛ばす字か（Unicode の Case_Ignorable）。
fn case_ignorable(c: char) -> bool {
    matches!(props(c).category(), Category::Mn | Category::Me | Category::Cf | Category::Lm | Category::Sk)
        || matches!(
            c,
            '\'' | '.'
                | ':'
                | '\u{b7}'
                | '\u{387}'
                | '\u{55f}'
                | '\u{5f4}'
                | '\u{2018}'
                | '\u{2019}'
                | '\u{2024}'
                | '\u{2027}'
                | '\u{fe13}'
                | '\u{fe52}'
                | '\u{fe55}'
                | '\u{ff07}'
                | '\u{ff0e}'
                | '\u{ff1a}'
        )
}

/// `at` から、飛ばす字のあとの字に大文字小文字の区別があるか（次の区別のある字で止まるので、節の全体で 1 度ずつしか見ない）。
fn cased_after(s: &[u8], mut at: usize, budget: &Budget<'_>) -> Result<bool, Error> {
    while let Some((c, next)) = char_at(s, at) {
        budget.spend(cost::TEXT_CHAR)?;
        if !case_ignorable(c) {
            return Ok(is_cased(c));
        }
        at = next;
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
