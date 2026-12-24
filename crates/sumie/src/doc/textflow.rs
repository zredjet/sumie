//! `text` の中のたどり（FR-TX-02・08・09・14。ADR-69 (7)・ADR-223 (6)・ADR-227）：描く字の並びと、要素ごとの値・位置の指定・字の範囲を
//! 出す。文字を木に入れる段が使う（字を要素の位置の指定に割り当てるのと、書体を選んで組むのは `text`）。
//!
//! - 字になるのは `text`・`tspan`・文字の中の `a`・`textPath` の文字の節だけ。ほかの要素（`tref`・`switch`・`g`・図形・入れ子の `text`・
//!   `title` など）は部分木ごとないのと同じ。`a` の直下の `a`・`tspan` の中の `textPath`・`display: contents` の `a` も同じ（Chrome と同じ）
//! - 空白のまとめは `text` の全体で 1 度に（要素の境・注釈・描かない要素をまたぐ）。まとめる空白は空白・タブ・LF・CR で、前の字がまとめる
//!   空白なら捨てる。頭と終わりのまとめる空白も捨てる。残す空白（`white-space: pre` など）は、改行もタブもそれぞれ空白 1 つ。残す空白でも
//!   折り返す値（`pre-wrap`・`break-spaces`）なら、空白だけの文字の節はないのと同じ（Chrome と同じ）
//! - `text-transform` は文字の節ごとに写す（語の境も節ごとに切り直し、節の頭だけは直前に出した字とつなぐ。語の終わりの `Σ` は節の中だけで
//!   決まる）。ギリシャ語の大文字と、オランダ語の語頭の `ij` は、前後の字も見る。字の数は写したあとの数
//! - `display: contents` の `tspan` は、位置・`textLength`・箱に効く値（塗り・効果・飾りの線・基準線）を使わず、可視と文字の値だけが中の
//!   字に効く
//! - 位置の並び（`x`・`y`・`dx`・`dy`・`rotate`）は、書いたとおりの並びを、その要素の字の数まで持つ（字への割り当て（内側の勝ち・結合する
//!   記号の読み飛ばし）は `text` の段）

use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::refs::HIDDEN_SELF;
use crate::doc::walk::{TextStart, WalkItem, filter_links};
use crate::error::{Error, Later};
use crate::mem::{MVec, Plain};
use crate::style::cascade::WIDE_NONE;
use crate::style::computed::{Axis, Base, Bufs, Computed, FX_CONTENTS, PropIds, VISIBLE, compute, resolve, upright};
use crate::style::subst::ListItems;
use crate::style::text::{
    TRANSFORM_CAPITALIZE, TRANSFORM_LOWER, TRANSFORM_MATH, TRANSFORM_UPPER, WS_COLLAPSE, WS_PRESERVE, WS_WRAP,
};
use crate::style::text_values::{Role, TextCx, TextIds, TextValues, attr_at, text_values};
use crate::unicode::case::{CaseLang, is_case_ignorable, is_cased, lower, title, upper};
use crate::unicode::greek::{Greek, is_greek};
use crate::unicode::{Category, props};
use crate::values::Values;
use crate::values::svgnum::number_list_f32;
use crate::xml::lex::Span;
use crate::xml::{KIND_TEXT, NONE, NS_SVG, Node};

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
    /// 文字の値（[`TextFlow::values`] の番号。親か直前に置いたものと同じ値なら、番号も同じ）。箱のない `tspan` でも自分の値が効くが、
    /// 飾りの線と決まった基準線だけは、箱のある親のもの（Chrome と同じ）
    pub(crate) values: u32,
    /// 塗りと線と不透明度などの計算した値（[`TextFlow::styles`] の番号。箱のない `tspan` は、箱のある親のもの。可視だけは自分の
    /// もの：[`FlowElem::visible`]）
    pub(crate) style: u32,
    /// 自分の計算した値（中の要素が受け継ぐ。箱のある要素なら `style` と同じ）。値が親か直前に置いたものと同じなら、番号も同じ
    pub(crate) own_style: u32,
    /// 自分か、箱のあるいちばん近い祖先（[`TextFlow::elems`] の番号。[`FlowElem::boxless`] でなければ自分）
    pub(crate) boxed: u32,
    /// 字の範囲（中の要素の字も）
    pub(crate) from: u32,
    pub(crate) to: u32,
    /// 位置の並び（ユーザー単位）。`from` から順に、並びにある数の字だけに効く（後ろの字は、祖先の並びにその字の分があればそれを使う）。中の
    /// 要素の並びが勝つ
    pub(crate) x: NumRange,
    pub(crate) y: NumRange,
    pub(crate) dx: NumRange,
    pub(crate) dy: NumRange,
    /// 字の向き（度）。`x` などと違い、終わりの値がその要素の残りの字にも効く
    pub(crate) rotate: NumRange,
    /// `textLength`（ユーザー単位。0 なら指定なし）
    pub(crate) text_length: f64,
    /// `lengthAdjust: spacingAndGlyphs` か
    pub(crate) glyphs: u8,
    /// `display: contents` で箱を作らない `tspan` か（効果の群を作らない）
    pub(crate) boxless: u8,
    /// `textPath` か、その中か
    pub(crate) on_path: u8,
    /// 直の字を描くか（`visibility`。箱のない `tspan` でも自分の値）
    pub(crate) visible: u8,
}

impl Plain for FlowElem {}

/// `text` 1 つのたどりの結果。
pub(crate) struct TextFlow<'b> {
    pub(crate) elems: MVec<'b, FlowElem>,
    pub(crate) values: MVec<'b, TextValues>,
    pub(crate) styles: MVec<'b, Computed>,
    pub(crate) nums: MVec<'b, f64>,
    pub(crate) chars: MVec<'b, FlowChar>,
    /// まだ描かない機能（M6）の種類と、使う要素の節：段落（`text`）の向きと、行の中に作った右から左の部分を先に見て、なければ最初に使う字
    /// のもの
    pub(crate) later: Option<(Later, u32)>,
    /// 解けない長さがあった（大きさの決まらない文書の、`vw` など表示の領域の単位。% は既定の領域で解ける）。その値は書いていないとみてある。木を作る段が、変形の
    /// 解けない要素（`WalkItem::ctm_known`）と同じに断る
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
        FlowIds { props: PropIds::new().without_transforms(), text: TextIds::new() }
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
    /// 同じ箱の中で、直前の子が空白で終わる文字の節か（箱のない `tspan` の境と、描かない子は飛ばして見る）
    tail: bool,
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
        bufs: d.bufs(),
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
        tail: false,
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
        let visible = self.out.styles.get(own_style as usize).is_some_and(|c| c.visibility == VISIBLE);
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
            visible: u8::from(visible),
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
        budget.spend(cost::TEXT_ELEM)?;
        let specs = d.styles.of_in(self.item.shadow, node);
        let Some(outer) = self.out.styles.get(up.own_style as usize) else { return Ok(None) };
        let mut c = compute(outer, specs, &self.ids.props, &self.bufs, &self.base, budget)?;
        if c.filter.set != 0 {
            // たどる段は `text` の中に降りないので、輪として取り除いた参照の印はここで入れる（`text` の中の要素は use の直の中身でない）
            filter_links(d, node, false, &mut c.filter, budget)?;
        }
        let contents = c.fx & FX_CONTENTS != 0;
        let hidden = d.refs.hidden.as_slice().get(node as usize).copied().unwrap_or(0) & HIDDEN_SELF != 0;
        // `display: contents` は `tspan` だけが中の字を残し、自分の条件も見ない（Chrome と同じ）
        if c.display_none != 0 || (contents && local != b"tspan") || (hidden && !contents) {
            return Ok(None);
        }
        let own = self.out.values.len() as u32;
        let Some(before) = self.out.values.get(up.values as usize).copied() else { return Ok(None) };
        let cx = TextCx { doc: &d.xml, bufs: self.bufs, ids: &self.ids.text, base: self.base };
        let values = text_values(&cx, &before, specs, d.styles.attrs.of(node), role, &c, own, budget)?;
        let own_style = shared(&mut self.out.styles, up.own_style, c, budget)?;
        let style = if contents { up.style } else { own_style };
        let on_path = up.on_path != 0 || local == b"textPath";
        let values = shared(&mut self.out.values, up.values, values, budget)?;
        self.tail &= contents;
        self.push_elem(node, parent, values, (style, own_style), (contents, on_path)).map(Some)
    }

    /// 文字の節 1 つ。
    fn text_node(&mut self, n: &Node, elem: u32) -> Result<(), Error> {
        let d = self.d;
        let budget = self.budget;
        let Some(at) = self.out.elems.get(elem as usize).map(|e| e.values) else { return Ok(()) };
        let Some(v) = self.out.values.get(at as usize).copied() else { return Ok(()) };
        let keep = v.space == WS_PRESERVE;
        let tag = if v.transform == 0 { &[][..] } else { v.lang(&d.xml, d.input) };
        let lang = CaseLang::of(tag);
        let mut greek = if v.transform == TRANSFORM_UPPER && is_greek(tag) { Some(Greek::new(true)) } else { None };
        let dutch = v.transform == TRANSFORM_CAPITALIZE && is_dutch(tag);
        let text = d.xml.text(d.input, n);
        // 空白だけの節は、残す値では折り返すとき、まとめる値では空白で終わる文字の節のすぐ後ろのとき、ないのと同じ（Chrome と同じ。
        // 後の方は、残す空白の後ろに箱のない `tspan` の空白が続くときだけ見える）
        let drops = if keep { v.wrap == WS_WRAP } else { v.space == WS_COLLAPSE && self.tail };
        if (drops || text.is_empty())
            && self.skip_while(text, 0, |b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))? == text.len()
        {
            return Ok(());
        }
        self.tail = matches!(text.last(), Some(b' ' | b'\t' | b'\n' | b'\r'));
        let (mut at, mut first) = (0usize, true);
        self.word = WordState::after(self.out.chars.as_slice().last().map(|x| x.c));
        // 語の終わりの `Σ` を決める、前の字と、点のある i にした `I` の点を待っているか
        let (mut cased, mut dotted) = (false, false);
        // オランダ語の語頭の `ij` で、`j` も大文字にするのを待っているか
        let mut long_j = false;
        while let Some((c, next)) = char_at(text, at) {
            budget.spend(cost::TEXT_CHAR)?;
            at = next;
            let in_greek = match &mut greek {
                Some(walk) => Some(walk.feed(budget, c, false, CharsFrom { text, at })?),
                None => None,
            };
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
                TRANSFORM_UPPER if let Some(out) = in_greek => {
                    for &x in out.as_slice() {
                        self.emit(x, elem, &mut first)?;
                    }
                }
                TRANSFORM_UPPER => {
                    budget.spend(cost::UNICODE_UPPER)?;
                    for &x in upper(c, lang).as_slice() {
                        self.emit(x, elem, &mut first)?;
                    }
                }
                // 斜体の字に替えるのは、文字の節がその 1 字だけのとき（空白があっても替えない。Chrome と同じ）
                TRANSFORM_MATH if text.len() == c.len_utf8() => {
                    self.emit(math_italic(c), elem, &mut first)?;
                }
                TRANSFORM_CAPITALIZE if head => {
                    budget.spend(cost::UNICODE_CASE)?;
                    let big = title(c, lang);
                    long_j = dutch && dutch_ij(big.as_slice(), text, at, budget)?;
                    for &x in big.as_slice() {
                        self.emit(x, elem, &mut first)?;
                    }
                }
                TRANSFORM_CAPITALIZE if long_j && c == 'j' => {
                    long_j = false;
                    self.emit('J', elem, &mut first)?;
                }
                TRANSFORM_LOWER => {
                    budget.spend(cost::UNICODE_CASE)?;
                    if c == 'Σ' && cased && !cased_after(text, at, budget)? {
                        self.emit('ς', elem, &mut first)?;
                    } else if c == 'I' && lang == CaseLang::Turkic && dot_after(text, at, budget)? {
                        // トルコ語の `I` と上の点は、点のある i（間の記号は残る）
                        dotted = true;
                        self.emit('i', elem, &mut first)?;
                    } else if c == '\u{307}' && dotted {
                        dotted = false;
                    } else {
                        for &x in lower(c, lang).as_slice() {
                            self.emit(x, elem, &mut first)?;
                        }
                    }
                    if !is_case_ignorable(c) {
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
        self.tail &= e.boxless != 0;
        // `a` の並びと、`textPath` の位置の並びは効かない（[`TextAttrTable`] が持たない。Chrome と同じ）
        if e.boxless == 0 && e.from < to {
            let attrs = d.styles.attrs.of(e.node);
            let max = to.saturating_sub(e.from);
            let Some(size) = self.out.values.get(e.values as usize).map(|v| v.size) else { return Ok(()) };
            let own = self.out.styles.get(e.own_style as usize);
            let (line, vertical) = own.map_or((0.0, 0), |c| (c.line_height, c.vertical));
            let unit = LengthCx { size, line, max, vertical };
            let [x, y, dx, dy] = attrs.places;
            e.x = self.lengths(e.node, (x, b"x"), Axis::X, unit)?;
            e.y = self.lengths(e.node, (y, b"y"), Axis::Y, unit)?;
            e.dx = self.lengths(e.node, (dx, b"dx"), Axis::X, unit)?;
            e.dy = self.lengths(e.node, (dy, b"dy"), Axis::Y, unit)?;
            e.rotate = self.rotations(attrs.rotate, max)?;
            let length = if d.styles.lengths {
                d.length_attr(self.item.shadow, e.node, b"textLength", self.budget)?
            } else {
                attr_at(&d.xml, d.input, attrs.length)
            };
            if let Some(v) = length
                && let Some(l) = self.one_length(v, Span::new(0, v.len()), Axis::X, unit)?
                && l > 0.0
            {
                e.text_length = l;
                e.glyphs = u8::from(attr_at(&d.xml, d.input, attrs.adjust) == Some(b"spacingAndGlyphs"));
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
        if out.is_none() && l.unit.viewport() {
            self.out.unsure = true;
        }
        Ok(out)
    }

    /// 要素 `node` の長さの並び（`x`・`y`・`dx`・`dy`。`attr` は属性の番号と名前。項の分け方は [`ListItems`]）。長さとして読めない項が
    /// 1 つでもあれば、並びの全体を捨てる。`var()` のある並びは展開した項を読み、使うときに壊れた項は 0。
    fn lengths(&mut self, node: u32, attr: (u32, &[u8]), axis: Axis, unit: LengthCx) -> Result<NumRange, Error> {
        let d = self.d;
        let Some(s) = attr_at(&d.xml, d.input, attr.0) else { return Ok(NumRange::default()) };
        let from = self.out.nums.len();
        let mut good = true;
        let items = d.styles.length_items(self.item.shadow, node, attr.1, self.budget)?;
        if items.is_empty() {
            for item in ListItems::new(s, self.budget) {
                let (a, b) = item?;
                let x = self.one_length(s, Span::new(a, b), axis, unit)?;
                good = self.push_length(from, x, unit.max)?;
                if !good {
                    break;
                }
            }
        }
        let bufs = d.bufs();
        for r in items {
            self.budget.spend(cost::OP_STEP)?;
            let x = match r.wide {
                WIDE_NONE => self.one_length(bufs.of(r.src), r.value, axis, unit)?,
                _ => Some(0.0),
            };
            good = self.push_length(from, x, unit.max)?;
            if !good {
                break;
            }
        }
        if !good {
            self.out.nums.truncate(from);
            return Ok(NumRange::default());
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

    /// `from` から始まる並びに 1 つ足す（字の数 `max` まで）。読めない項なら偽。
    fn push_length(&mut self, from: usize, x: Option<f64>, max: u32) -> Result<bool, Error> {
        let Some(x) = x else { return Ok(false) };
        if (self.out.nums.len().saturating_sub(from) as u64) < u64::from(max) {
            self.out.nums.push(x)?;
        }
        Ok(true)
    }

    /// `rotate`（数の並び。壊れた値が 1 つでもあれば全体を捨てる）。
    fn rotations(&mut self, attr: u32, max: u32) -> Result<NumRange, Error> {
        let d = self.d;
        let Some(s) = attr_at(&d.xml, d.input, attr) else { return Ok(NumRange::default()) };
        let mut left = s.len();
        while left > 0 {
            let now = left.min(4096);
            self.budget.spend((now as u64).saturating_mul(cost::ROTATE_BYTE))?;
            left = left.saturating_sub(now);
        }
        let from = self.out.nums.len();
        let (nums, budget) = (&mut self.out.nums, self.budget);
        let ok = number_list_f32(s, Span::new(0, s.len()), budget, &mut |x| {
            budget.spend(cost::ROTATE_NUMBER)?;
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
        // 段落と、行の中に作った右から左の部分は、字の要素の向きに依らず、中の字の全部の並びを変える
        for (i, e) in self.out.elems.as_slice().iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            let Some(v) = self.out.values.get(e.values as usize).filter(|_| e.from < e.to) else { continue };
            let what = if i == 0 && v.vertical != 0 {
                Later::VerticalText
            } else if v.rtl != 0 && (i == 0 || (v.bidi != 0 && e.boxless == 0)) {
                Later::Direction
            } else {
                continue;
            };
            self.out.later = Some((what, e.node));
            return Ok(());
        }
        // 字ごとの機能
        let mut seen = NONE;
        for c in self.out.chars.as_slice() {
            budget.spend(cost::OP_STEP)?;
            if c.elem == seen {
                continue;
            }
            seen = c.elem;
            let Some(e) = self.out.elems.get(seen as usize) else { continue };
            let Some(v) = self.out.values.get(e.values as usize) else { continue };
            if let Some(l) = later_of(v, e.on_path != 0, e.visible != 0) {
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

/// 字の要素の、まだ描かない機能（M6）。飾りと基準線は、見える字だけに効く。`unicode-bidi` だけでは順が変わらない（右から左の字は組版の段が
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

/// UTF-8 の並びの、`at` からの字。
struct CharsFrom<'a> {
    text: &'a [u8],
    at: usize,
}

impl Iterator for CharsFrom<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        let (c, end) = char_at(self.text, self.at)?;
        self.at = end;
        Some(c)
    }
}

/// 言語の札がオランダ語か（`nl`。大文字と小文字、`-` と `_` は区別しない。`nld`・`dut` は当たらない）。
fn is_dutch(lang: &[u8]) -> bool {
    matches!(lang, [b'n' | b'N', b'l' | b'L'] | [b'n' | b'N', b'l' | b'L', b'-' | b'_', ..])
}

/// オランダ語の語頭の `ij` か：語頭の字を大文字にした `big` が I で、`at` からの続きが、ちょうど `j` か。アクセント（鋭）は、両方の字にあるか、どちらにも
/// ないか。`j` の後ろに、ほかの記号が付いていれば違う（Chrome 159 の実測）。
fn dutch_ij(big: &[char], text: &[u8], at: usize, budget: &Budget<'_>) -> Result<bool, Error> {
    const ACUTE: char = '\u{301}';
    if !matches!(big, ['I' | 'Í']) {
        return Ok(false);
    }
    budget.spend(cost::TEXT_CHAR.saturating_mul(4))?;
    let mut rest = CharsFrom { text, at };
    let mut c = rest.next();
    let mut accent = big == ['Í'];
    if !accent && c == Some(ACUTE) {
        accent = true;
        c = rest.next();
    }
    if c != Some('j') {
        return Ok(false);
    }
    c = rest.next();
    if accent {
        if c != Some(ACUTE) {
            return Ok(false);
        }
        c = rest.next();
    }
    Ok(!c.is_some_and(|c| props(c).category().is_mark()))
}

/// 数式の斜体の字（`text-transform: math-auto`。MathML Core の italic の対応。ないものはそのまま）。
fn math_italic(c: char) -> char {
    let at = |base: u32, from: char| u32::from(c).wrapping_sub(u32::from(from)).wrapping_add(base);
    let x = match c {
        // 斜体の h は、数式の字の並びでは欠番で、プランク定数の字を使う
        'h' => 0x210e,
        'A'..='Z' => at(0x1d434, 'A'),
        'a'..='z' => at(0x1d44e, 'a'),
        'ı' => 0x1d6a4,
        'ȷ' => 0x1d6a5,
        'Α'..='Ρ' | 'Σ'..='Ω' => at(0x1d6e2, 'Α'),
        'ϴ' => 0x1d6f3,
        '∇' => 0x1d6fb,
        'α'..='ω' => at(0x1d6fc, 'α'),
        '∂' => 0x1d715,
        'ϵ' => 0x1d716,
        'ϑ' => 0x1d717,
        'ϰ' => 0x1d718,
        'ϕ' => 0x1d719,
        'ϱ' => 0x1d71a,
        'ϖ' => 0x1d71b,
        _ => return c,
    };
    char::from_u32(x).unwrap_or(c)
}

/// 語の境（`text-transform: capitalize`）の状態。Chrome の動きに合わせた、UAX #29 の語の区切りの一部：文字と数字と `_` の続きが 1 つの語で、
/// 語の中の `'`・`’`・`·` などは語を切らず、`.`・`:`・`-` は切る。漢字・かな・ハングルの音節は語を切る（大文字のない字なので、後ろの字だけに
/// 効く）。文字の節の頭では、直前に出した字だけを見て置き直す（[`WordState::after`]）。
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
    /// 文字の節の頭の状態：直前に出した字 `c` が文字なら語の続き、ほか（数字・記号・結合の記号・なし）なら語の外。
    fn after(c: Option<char>) -> WordState {
        let Some(c) = c else { return WordState::Out };
        // BMP の外の字：文字のほかに数の文字と囲んだ英字もつながり、漢字・かなとアーホム文字は切れる（U+16FE3 だけはつながる）
        let wide = u32::from(c) >= 0x1_0000;
        let cut = wide && (matches!(c, '\u{11700}'..='\u{11746}') || (breaks_words(c) && c != '\u{16fe3}'));
        match props(c).category() {
            _ if cut => WordState::Out,
            // 漢字・かなは、節の中では語を切るが、節の境ではつながる
            Category::Lu | Category::Ll | Category::Lt | Category::Lm | Category::Lo => WordState::Letter,
            Category::Nl if wide => WordState::Letter,
            _ if wide && letter_symbol(c) => WordState::Letter,
            _ => WordState::Out,
        }
    }

    /// 字 `c` に進む。`c` が語の最初の文字なら真（大文字にする字）。
    fn advance(&mut self, c: char) -> bool {
        use WordState::*;
        // 語に入るが、頭の字にはならない字（後ろの字が頭になる）
        let joined = match *self {
            Letter | Digit | Middle => Letter,
            Out | Head => Head,
        };
        let (next, head) = match props(c).category() {
            // 結合する記号と見えない字は、前の字に付く（ZWSP と、漢字の読みの記号だけは語を切る）
            Category::Mn | Category::Mc | Category::Me | Category::Cf
                if !matches!(c, '\u{200b}' | '\u{16ff0}'..='\u{16ff1}') =>
            {
                return false;
            }
            _ if extends_words(c) => return false,
            _ if breaks_words(c) => (Out, false),
            Category::Nd => (Digit, false),
            Category::Pc => match *self {
                Letter | Digit => (Digit, false),
                _ => (Head, false),
            },
            // 桁の区切りの記号と、狭い切れない空白
            _ if matches!(c, '\u{66b}' | '\u{202f}') => match *self {
                Letter | Digit => (Digit, false),
                _ => (Head, false),
            },
            Category::Lm if !cased_modifier(c) => (joined, false),
            // 語の中の約物（アルメニア語のアクセントと疑問符・ヘブライ語のゲレシュなど）
            _ if matches!(c, '\u{55a}'..='\u{55c}' | '\u{55e}' | '\u{58a}' | '\u{5f3}') => (joined, false),
            Category::Lu | Category::Ll | Category::Lt | Category::Lm | Category::Lo | Category::Nl => {
                (Letter, matches!(*self, Out | Head))
            }
            _ if letter_symbol(c) => (Letter, matches!(*self, Out | Head)),
            _ => match (*self, c) {
                (
                    Letter,
                    '\'' | '\u{b7}' | '\u{387}' | '\u{55f}' | '\u{5f4}' | '\u{2018}' | '\u{2019}' | '\u{2024}'
                    | '\u{2027}' | '\u{fe13}' | '\u{fe52}' | '\u{ff07}',
                ) => (Middle, false),
                _ => (Out, false),
            },
        };
        *self = next;
        head
    }
}

/// 語の区切りで、隣の文字とつながらない文字（漢字・かな・ハングルの音節・西夏文字など。ハングルの字母と注音はつながる）。
fn breaks_words(c: char) -> bool {
    matches!(
        c,
        '\u{2e80}'..='\u{303b}'
            | '\u{303d}'..='\u{3104}'
            | '\u{3130}'
            | '\u{318f}'..='\u{319f}'
            | '\u{31c0}'..='\u{31ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff66}'..='\u{ff9d}'
            | '\u{16fe3}'
            | '\u{16ff0}'..='\u{1b2ff}'
            | '\u{20000}'..='\u{3ffff}'
    )
}

/// 結合の記号のほかに、前の字に付く字（半角の濁点・肌の色・タイ・タムの約物など）。
fn extends_words(c: char) -> bool {
    matches!(
        c,
        '\u{1aa0}'..='\u{1aa6}'
            | '\u{1aa8}'..='\u{1aad}'
            | '\u{aade}'..='\u{aadf}'
            | '\u{ff9e}'..='\u{ff9f}'
            | '\u{1f3fb}'..='\u{1f3ff}'
    )
}

/// 文字と同じに働く記号（声調の記号・囲んだ英字・ビルマ文字の記号など）。
fn letter_symbol(c: char) -> bool {
    matches!(
        c,
        '\u{b8}'
            | '\u{2c2}'..='\u{2c5}'
            | '\u{2d2}'..='\u{2d7}'
            | '\u{2de}'..='\u{2df}'
            | '\u{2e5}'..='\u{2eb}'
            | '\u{2ed}'
            | '\u{2ef}'..='\u{2ff}'
            | '\u{109e}'..='\u{109f}'
            | '\u{19da}'..='\u{19df}'
            | 'Ⓐ'..='ⓩ'
            | '\u{a708}'..='\u{a716}'
            | '\u{a720}'..='\u{a721}'
            | '\u{a789}'..='\u{a78a}'
            | '\u{aa77}'..='\u{aa79}'
            | '\u{ab5b}'
            | '\u{1173a}'..='\u{1173b}'
            | '\u{1173f}'
            | '\u{1f130}'..='\u{1f149}'
            | '\u{1f150}'..='\u{1f169}'
            | '\u{1f170}'..='\u{1f189}'
    )
}

/// 大文字か小文字とみる修飾の字（Unicode の Cased の Lm。ほかの修飾の字は、語の頭では飛ばす）。
fn cased_modifier(c: char) -> bool {
    matches!(
        c,
        '\u{2b0}'..='\u{2b8}'
            | '\u{2c0}'..='\u{2c1}'
            | '\u{2e0}'..='\u{2e4}'
            | '\u{37a}'
            | '\u{10fc}'
            | '\u{1d2c}'..='\u{1d6a}'
            | '\u{1d78}'
            | '\u{1d9b}'..='\u{1dbf}'
            | '\u{2071}'
            | '\u{207f}'
            | '\u{2090}'..='\u{209c}'
            | '\u{2c7c}'..='\u{2c7d}'
            | '\u{a69c}'..='\u{a69d}'
            | '\u{a770}'
            | '\u{a7f1}'..='\u{a7f4}'
            | '\u{a7f8}'..='\u{a7f9}'
            | '\u{ab5c}'..='\u{ab5f}'
            | '\u{ab69}'
            | '\u{10780}'
            | '\u{10783}'..='\u{10785}'
            | '\u{10787}'..='\u{107b0}'
            | '\u{107b2}'..='\u{107ba}'
            | '\u{1e030}'..='\u{1e06d}'
    )
}

/// `at` から、`I` に付く上の点（U+0307）があるか。間には、`I` の上に付かない記号（結合の級が 0 と 230 のほか）だけがあってよい。次の
/// `I` で止まるので、節の全体で 1 度ずつしか見ない。
fn dot_after(s: &[u8], mut at: usize, budget: &Budget<'_>) -> Result<bool, Error> {
    while let Some((c, next)) = char_at(s, at) {
        budget.spend(cost::TEXT_CHAR)?;
        if c == '\u{307}' {
            return Ok(true);
        }
        if matches!(props(c).ccc(), 0 | 230) {
            return Ok(false);
        }
        at = next;
    }
    Ok(false)
}

/// `at` から、飛ばす字のあとの字に大文字小文字の区別があるか（次の区別のある字で止まるので、節の全体で 1 度ずつしか見ない）。
fn cased_after(s: &[u8], mut at: usize, budget: &Budget<'_>) -> Result<bool, Error> {
    while let Some((c, next)) = char_at(s, at) {
        budget.spend(cost::TEXT_CHAR)?;
        if !is_case_ignorable(c) {
            return Ok(is_cased(c));
        }
        at = next;
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
