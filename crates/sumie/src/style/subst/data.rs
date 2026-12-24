//! 展開の段の、`attr()` と `env()` の値：見ている要素の属性を引き、型に合わせる（[`super::typed`]）。
//!
//! 同じ範囲の値は 1 度だけ読む・書く（[`DataMemo`]）：長い属性や長い代わりの値を、宣言や写しの数だけ読み直さない。

use super::typed::{
    self, AttrType, ENV_NONE, ENV_ONE, ENV_ZERO, Fit, TYPE_ANY, TYPE_NUMBER, TYPE_STRING, TYPE_SYNTAX, TYPE_UNIT,
};
use super::{
    Budget, CallValue, DATA, Declared, Error, Expander, Frame, HAS_URL, IS_AGAIN, IS_DONE, IS_LOOPED, IS_NEW, Joined,
    Kind, Lexer, Local, MVec, Memo, NONE, NS_NONE, Plain, PropertyId, SRC_INPUT, SRC_SHEET, SRC_STORE, SRC_SUBST, Span,
    VarPart, VarRef, VarVal, cost, lower_bound_try, prop, props,
};
use crate::mem::{bytes_cmp, bytes_eq, stable_sort_try};
use crate::xml::{Attr, FLAG_IN_STORE};

/// 属性がこれより多い節は、名前の順の並びで引く。
const FEW: usize = 16;

/// `attr()` の値の覚え。
pub(super) struct DataMemo<'b> {
    /// 鍵は、覚えの種類（`NOTE_*`）と、読んだ範囲
    notes: Memo<'b, Note>,
    /// 属性の多い節の、属性の番号（名前の順）
    order: MVec<'b, u32>,
}

impl<'b> DataMemo<'b> {
    pub(super) fn new(budget: &'b Budget<'b>) -> DataMemo<'b> {
        DataMemo { notes: Memo::new(budget), order: MVec::new(budget) }
    }
}

/// 覚えの種類：型 `type(…)` に合わせた値、数か単位を付けた数、`url()` があるか、頭の `url()` を読み飛ばした残り、属性の多い節の
/// [`DataMemo::order`] の範囲。
const NOTE_TYPED: u32 = 0;
const NOTE_NUMBER: u32 = 1;
const NOTE_URL: u32 = 2;
const NOTE_REST: u32 = 3;
const NOTE_SHELF: u32 = 4;

/// 覚えた答え。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Note {
    span: Span,
    joints: u32,
    src: u8,
    /// 答えがあるか（`url()` があるか）
    set: u8,
    pad: [u8; 2],
}

impl Plain for Note {}

impl Note {
    fn made(src: u8, span: Option<Span>) -> Note {
        let set = u8::from(span.is_some());
        Note { span: span.unwrap_or(Span { start: 0, end: 0 }), joints: 0, src, set, pad: [0; 2] }
    }
}

impl<'a, 'b> Expander<'a, 'b> {
    /// `env()` の値。
    pub(super) fn environment(&mut self, r: &VarRef) -> Result<CallValue, Error> {
        if r.name == ENV_NONE {
            return Ok(CallValue::Missing);
        }
        if self.zero.end == 0 {
            self.room(4)?;
            let start = self.text.len() as u32;
            self.text.append_slice(b"0px1")?;
            self.zero = Span { start, end: start.saturating_add(3) };
        }
        let z = self.zero;
        let span = if r.name == ENV_ONE { Span { start: z.end, end: z.end.saturating_add(1) } } else { z };
        Ok(CallValue::Value(VarVal { span, src: SRC_SUBST, set: 1, ..VarVal::NONE }))
    }

    /// `attr()` の値。
    pub(super) fn attribute(&mut self, f: &mut Frame, r: &VarRef) -> Result<CallValue, Error> {
        // 自分の値の中で自分を引けば、型を問わず輪。同じ属性の代わりの値の中で引くのも同じ
        if r.how & IS_AGAIN != 0 {
            return Ok(CallValue::Cycle);
        }
        if self.local_of.get(r.name as usize).is_some_and(|&x| x.checked_sub(1) == Some(f.local)) {
            f.broken |= IS_LOOPED;
            return Ok(CallValue::Cycle);
        }
        let ty = self.vars.type_of(r);
        let Some(a) = self.seek_attr(r.name)? else {
            // 型も代わりの値もなければ、空の文字列
            if ty.is_none() && !r.has_fallback() {
                return Ok(CallValue::Value(self.string_of_attr(SRC_INPUT, Span { start: 0, end: 0 })?));
            }
            return Ok(CallValue::Missing);
        };
        let src = if a.flags & FLAG_IN_STORE != 0 { SRC_STORE } else { SRC_INPUT };
        let Some(ty) = ty.filter(|t| t.kind != TYPE_STRING) else {
            return Ok(CallValue::Value(self.string_of_attr(src, a.value)?));
        };
        match ty.kind {
            TYPE_NUMBER | TYPE_UNIT => self.with_unit(src, a.value, ty, f.src),
            TYPE_ANY | TYPE_SYNTAX => {
                self.enlist(r.name, src, &a)?;
                match self.local(f, r.name) {
                    Some(CallValue::Value(v)) => {
                        let v = self.fitted(v, ty, f.src)?;
                        Ok(v.map_or(CallValue::Missing, CallValue::Value))
                    }
                    Some(CallValue::Missing) if self.is_looped(r.name) => Ok(CallValue::Looped),
                    Some(other) => Ok(other),
                    None => Ok(CallValue::Missing),
                }
            }
            _ => Ok(CallValue::Missing),
        }
    }

    /// `attr()` の引く属性 `name`（番号）。
    fn seek_attr(&mut self, name: u32) -> Result<Option<Attr>, Error> {
        let sizes = match self.vars.names.key(name).get(1..) {
            Some(b"width" | b"height") => self.sizes,
            _ => NONE,
        };
        for node in [sizes, self.node] {
            if let Some(a) = self.attr_of_node(node, name)? {
                return Ok(Some(a));
            }
        }
        Ok(None)
    }

    /// 節 `node` の属性 `name`（番号）。属性の多い節は、名前の順の並びを 1 度だけ作って引く。
    fn attr_of_node(&mut self, node: u32, name: u32) -> Result<Option<Attr>, Error> {
        let (doc, input, budget) = (self.source.doc, self.source.input, self.budget);
        let attrs = doc.node(node).map_or(&[][..], |n| doc.attrs_of(n));
        let is_plain = |a: &&Attr| a.ns == NS_NONE;
        if attrs.len() <= FEW {
            let name = self.vars.names.key(name).get(1..).unwrap_or(&[]);
            for a in attrs.iter().filter(is_plain) {
                if bytes_eq(budget, a.local.of(input), name)? {
                    return Ok(Some(*a));
                }
            }
            return Ok(None);
        }
        let name_at = |k: u32| attrs.get(k as usize).map_or(&[][..], |a| a.local.of(input));
        let m = &mut self.data_memo;
        let at = match m.notes.get(&[NOTE_SHELF, node])? {
            Some(x) => x.span,
            None => {
                let mut order: MVec<'_, u32> = MVec::with_capacity(budget, attrs.len())?;
                for (k, a) in attrs.iter().enumerate() {
                    budget.spend(cost::OP_STEP)?;
                    if is_plain(&a) {
                        order.push(k as u32)?;
                    }
                }
                stable_sort_try(budget, order.as_mut_slice(), |&a, &b| {
                    Ok(bytes_cmp(budget, name_at(a), name_at(b))?.is_lt())
                })?;
                let start = m.order.len() as u32;
                m.order.append_slice(order.as_slice())?;
                let at = Span { start, end: m.order.len() as u32 };
                m.notes.put(Note::made(SRC_INPUT, Some(at)))?;
                at
            }
        };
        let order = m.order.as_slice().get(at.start as usize..at.end as usize).unwrap_or(&[]);
        let name = self.vars.names.key(name).get(1..).unwrap_or(&[]);
        let k = lower_bound_try(budget, order, |&k| Ok(bytes_cmp(budget, name_at(k), name)?.is_lt()))?;
        let Some(&k) = order.get(k) else { return Ok(None) };
        Ok(attrs.get(k as usize).filter(|_| name_at(k) == name).copied())
    }

    /// 今の要素の属性 `a` の値を解く表に入れる（もうあれば何もしない）。
    fn enlist(&mut self, name: u32, src: u8, a: &Attr) -> Result<(), Error> {
        if self.local_of.get(name as usize).is_some_and(|&x| x != 0) {
            return Ok(());
        }
        let buf = self.attr_text(src);
        let decl = self.vars.data(buf, src, a.value, name, a.pos)?;
        // 属性の値の中で初めて見た名前
        let names = self.vars.names.len();
        if self.vals.len() < names {
            self.vals.resize_to(names, VarVal::NONE)?;
            self.local_of.resize_to(names, 0u32)?;
        }
        let (at, state) = match decl {
            Declared::Decl { no, .. } => (no, IS_NEW),
            _ => (NONE, IS_DONE),
        };
        self.locals.push(Local { name, at, end: DATA, order: 0, low: 0, state, val: VarVal::NONE })?;
        self.data = self.data.saturating_add(1);
        if let Some(x) = self.local_of.get_mut(name as usize) {
            *x = self.locals.len() as u32;
        }
        Ok(())
    }

    /// 今の要素の属性 `name`（番号）の値が、輪で壊れたか。
    fn is_looped(&self, name: u32) -> bool {
        let no = self.local_of.get(name as usize).and_then(|x| x.checked_sub(1));
        no.and_then(|j| self.locals.get(j as usize)).is_some_and(|l| l.val.marks & IS_LOOPED != 0)
    }

    /// 展開した属性の値 `v` を、型 `ty`（置き場 `from` の中）の値にする（合わなければ None）。
    fn fitted(&mut self, v: VarVal, ty: AttrType, from: u8) -> Result<Option<VarVal>, Error> {
        let key = [NOTE_TYPED, u32::from(v.src), v.span.start, v.span.end, u32::from(from), ty.at.start, ty.at.end];
        let x = match self.data_memo.notes.get(&key)? {
            Some(x) => x,
            None => {
                let budget = self.budget;
                let mut x = Note { joints: v.joints, ..Note::made(v.src, Some(v.span)) };
                let mut swap = core::mem::replace(&mut self.swap, MVec::new(budget));
                let (s, forms) = (self.bytes(v.src), self.bytes(from));
                let fit = if ty.kind == TYPE_ANY {
                    Fit::Yes
                } else {
                    typed::fits_type(forms, ty.at, s, v.span, self.source.viewport, &mut swap, budget)?
                };
                self.swap = swap;
                match fit {
                    Fit::Yes => {}
                    Fit::No => x.set = 0,
                    Fit::ZeroLength => {
                        if let CallValue::Value(z) = self.environment(&VarRef { name: ENV_ZERO, ..VarRef::NONE })? {
                            (x.span, x.src, x.joints) = (z.span, z.src, 0);
                        }
                    }
                }
                self.data_memo.notes.put(x)?;
                x
            }
        };
        let marks = v.marks | if self.url_within(v.src, v.span)? { HAS_URL } else { 0 };
        Ok((x.set != 0).then_some(VarVal { span: x.span, joints: x.joints, src: x.src, marks, ..v }))
    }

    /// 属性の字 `at` を書いた CSS の文字列（同じ範囲は 1 度だけ書く）。
    fn string_of_attr(&mut self, src: u8, at: Span) -> Result<VarVal, Error> {
        let val = |span: Span| VarVal { span, src: SRC_SUBST, set: 1, ..VarVal::NONE };
        if let Some(j) = self.joined.get(&[u32::from(src), at.start, at.end, 0])? {
            return Ok(val(j.span));
        }
        let s = self.attr_text(src);
        let escape = |b: u8| -> &'static [u8] {
            match b {
                b'"' => b"\\\"",
                b'\\' => b"\\\\",
                b'\n' => b"\\a ",
                b'\r' => b"\\d ",
                0x0c => b"\\c ",
                _ => b"",
            }
        };
        let mut n = 2u64;
        for &b in at.of(s) {
            self.budget.spend(cost::OP_STEP)?;
            n = n.saturating_add(escape(b).len().max(1) as u64);
        }
        self.room(n)?;
        let start = self.text.len() as u32;
        self.text.push(b'"')?;
        let mut from = at.start;
        for (k, &b) in at.of(s).iter().enumerate() {
            self.budget.spend(cost::OP_STEP)?;
            let e = escape(b);
            if !e.is_empty() {
                let to = at.start.saturating_add(k as u32);
                self.text.append_slice(Span { start: from, end: to }.of(s))?;
                self.text.append_slice(e)?;
                from = to.saturating_add(1);
            }
        }
        self.text.append_slice(Span { start: from, end: at.end }.of(s))?;
        self.text.push(b'"')?;
        let span = Span { start, end: self.text.len() as u32 };
        self.joined.put(Joined { span, joints: 0 })?;
        Ok(val(span))
    }

    /// 属性の初めの字句の数に、単位 `ty`（置き場 `from` の中）を付けた値。
    fn with_unit(&mut self, src: u8, at: Span, ty: AttrType, from: u8) -> Result<CallValue, Error> {
        let unit = if ty.kind == TYPE_NUMBER { Span { start: 0, end: 0 } } else { ty.at };
        let key = [NOTE_NUMBER, u32::from(src), at.start, at.end, u32::from(from), unit.start, unit.end];
        let x = match self.data_memo.notes.get(&key)? {
            Some(x) => x,
            None => {
                let s = self.attr_text(src);
                let t = Lexer::over(s, at, self.budget).next()?;
                let x = match (t.kind, ty.kind) {
                    (Kind::Number, TYPE_NUMBER) => Note::made(src, Some(t.span)),
                    (Kind::Number, _) => Note::made(SRC_SUBST, Some(self.joined_unit(t.span.of(s), unit, from)?)),
                    _ => Note::made(src, None),
                };
                self.data_memo.notes.put(x)?;
                x
            }
        };
        let val = VarVal { span: x.span, src: x.src, set: 1, ..VarVal::NONE };
        Ok(if x.set == 0 { CallValue::Missing } else { CallValue::Value(val) })
    }

    /// 数の字 `number` と単位 `unit`（置き場 `from` の中）をつないで書いた所。
    fn joined_unit(&mut self, number: &[u8], unit: Span, from: u8) -> Result<Span, Error> {
        self.room((number.len() as u64).saturating_add(u64::from(unit.end.saturating_sub(unit.start))))?;
        let start = self.text.len() as u32;
        self.text.append_slice(number)?;
        match from {
            SRC_SUBST => self.text.append_range(unit.start as usize, unit.end as usize)?,
            SRC_SHEET => self.text.append_slice(unit.of(self.source.sheet))?,
            _ => {
                let s = self.attr_text(from);
                self.text.append_slice(unit.of(s))?;
            }
        }
        Ok(Span { start, end: self.text.len() as u32 })
    }

    /// 属性の値の置き場。
    fn attr_text(&self, src: u8) -> &'a [u8] {
        if src == SRC_STORE { self.source.doc.store.as_slice() } else { self.source.input }
    }

    /// 値の範囲に `url()` があるか（範囲ごとに 1 度だけ読む）。
    fn url_within(&mut self, src: u8, at: Span) -> Result<bool, Error> {
        if let Some(x) = self.data_memo.notes.get(&[NOTE_URL, u32::from(src), at.start, at.end])? {
            return Ok(x.set != 0);
        }
        let x = typed::calls_url(self.bytes(src), at, self.budget)?;
        self.data_memo.notes.put(Note::made(src, x.then_some(at)))?;
        Ok(x)
    }

    /// `attr()` から来た `url()` のある値 `v` の、使える所：塗り・`filter`・`clip-path` は、値の頭の `url()` だけを読み飛ばす（Chrome と
    /// 同じ。塗りの残りは色だけ）。
    pub(super) fn without_url(&mut self, v: VarVal, id: PropertyId) -> Result<VarVal, Error> {
        let paint = match prop(id).map(|p| p.kind) {
            Some(props::Kind::Paint) => true,
            Some(props::Kind::Filter | props::Kind::ClipPath) => false,
            _ => return Ok(v),
        };
        let key = [NOTE_REST, u32::from(v.src), v.span.start, v.span.end, u32::from(paint)];
        let rest = match self.data_memo.notes.get(&key)? {
            Some(x) => x,
            None => {
                let budget = self.budget;
                let mut swap = core::mem::replace(&mut self.swap, MVec::new(budget));
                let rest = typed::after_url(self.bytes(v.src), v.span, paint, self.source.viewport, &mut swap, budget)?;
                self.swap = swap;
                let rest = Note::made(v.src, rest);
                self.data_memo.notes.put(rest)?;
                rest
            }
        };
        Ok(if rest.set != 0 { VarVal { span: rest.span, marks: 0, ..v } } else { v })
    }

    /// 断片を足す（`attr()` の代わりの値の中なら、`url()` を見る）。
    pub(super) fn push_part(&mut self, f: &Frame, mut p: VarPart) -> Result<(), Error> {
        if f.within & HAS_URL != 0 && self.url_within(p.src, p.span)? {
            p.marks = HAS_URL;
        }
        self.parts.push(p)
    }
}
