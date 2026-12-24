//! CSS のプロパティでない長さの属性（`line` の `x1`、グラデーションの `r`、`markerWidth`、`textLength` など）の `var()`。
//!
//! 属性はほかの宣言と勝ち負けを争わないので、カスケードには入れない。文書を 1 度なめて `var()` のある属性を集め（[`AttrVars`]）、展開の段が、
//! 節の指定の値の後ろに、展開した値の行を足す（プロパティの番号は [`ATTR_FIRST`] から）。読む側は、属性の値より先にこの行を引く
//! （`Styles::length_attr`）。
//!
//! どれも Chrome 159 で測った：
//! - 書き方の壊れた `var()` は、直に書いた読めない値と同じ：行を足さない（読む側が属性の値を読めずに、既定の値にする）
//! - 使うときに壊れた値（相手がない・長さでない）は、既定の値でなく 0
//! - グラデーションと pattern の `href` で受け継ぐ属性は、参照する側の値で展開する：鎖の上で最初に書いてある値が `var()` なら、参照する側
//!   にもその行を足す

use super::{Budget, Declared, Error, MVec, Plain, Vars, cost, lower_bound_try, stable_sort};
use crate::style::cascade::{SRC_INPUT, SRC_STORE};
use crate::style::props::PropertyId;
use crate::xml::{FLAG_IN_STORE, KIND_ELEMENT, NONE, NS_NONE, NS_SVG, Node, XmlDoc};

/// 長さの属性の行の、プロパティの番号の始まり（[`NAMES`] の番号を足す。プロパティの表の番号より大きい）。
pub(crate) const ATTR_FIRST: PropertyId = 1 << 14;

/// `var()` の効く長さの属性。
const NAMES: [&[u8]; 19] = [
    b"x1",
    b"y1",
    b"x2",
    b"y2",
    b"cx",
    b"cy",
    b"r",
    b"fx",
    b"fy",
    b"fr",
    b"x",
    b"y",
    b"width",
    b"height",
    b"markerWidth",
    b"markerHeight",
    b"refX",
    b"refY",
    b"textLength",
];

/// グラデーションと pattern の属性の数（[`NAMES`] の初めから。`href` で受け継ぐ）。
const SERVER_NAMES: usize = 14;

/// 要素 `local` の、`var()` の効く長さの属性（[`NAMES`] の番号の範囲）。ほかの属性（stop の `offset`・`orient`・`viewBox`・`dx` など）と
/// 要素では、`var()` は読めない値。
fn effective(local: &[u8]) -> (usize, usize) {
    match local {
        b"line" | b"linearGradient" => (0, 4),
        b"radialGradient" => (4, 10),
        b"svg" | b"symbol" | b"use" | b"pattern" | b"mask" | b"filter" => (10, SERVER_NAMES),
        b"marker" => (14, 18),
        b"text" | b"tspan" | b"textPath" => (18, 19),
        // フィルタの段の部分領域
        _ if local.starts_with(b"fe") => (10, SERVER_NAMES),
        _ => (0, 0),
    }
}

/// 行の属性の名前。
pub(crate) fn attr_name(id: PropertyId) -> &'static [u8] {
    NAMES.get(usize::from(id.saturating_sub(ATTR_FIRST))).copied().unwrap_or(b"")
}

/// `var()` のある長さの属性。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AttrVar {
    pub(super) node: u32,
    /// [`ATTR_FIRST`] からの番号
    pub(super) id: u32,
    /// 宣言の番号（[`Vars`]）
    pub(super) decl: u32,
}

impl Plain for AttrVar {}

/// グラデーションか pattern の要素と、`href` の参照先（同じ種類の要素。なければ NONE）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ServerLink {
    pub(crate) node: u32,
    pub(crate) target: u32,
}

impl Plain for ServerLink {}

/// 文書の、`var()` のある長さの属性（節・番号の順）。
pub(crate) struct AttrVars<'b> {
    pub(super) rows: MVec<'b, AttrVar>,
    /// 節ごとの `rows` の始まり（節の数 ＋ 1。行がなければ空）
    index: MVec<'b, u32>,
}

/// 鎖をたどって決めた、属性ごとの最初に書いてある値：宣言の番号か [`WRITTEN`]（`var()` でない値）か NONE（どこにも書いていない）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct First {
    decl: [u32; SERVER_NAMES],
    /// `CHAIN_*`
    state: u32,
}

impl Plain for First {}

const WRITTEN: u32 = u32::MAX - 1;
const CHAIN_NEW: u32 = 0;
const CHAIN_OPEN: u32 = 1;
const CHAIN_DONE: u32 = 2;

impl<'b> AttrVars<'b> {
    /// 文書の属性から集める。`servers` は節の順。
    pub(crate) fn read(
        doc: &XmlDoc,
        input: &[u8],
        servers: &[ServerLink],
        vars: &mut Vars<'b>,
        budget: &'b Budget<'b>,
    ) -> Result<AttrVars<'b>, Error> {
        let nodes = doc.nodes.as_slice();
        let mut out = AttrVars { rows: MVec::new(budget), index: MVec::new(budget) };
        for (i, n) in nodes.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            if n.kind != KIND_ELEMENT || n.ns != NS_SVG {
                continue;
            }
            let range = effective(n.local.of(input));
            if range.1 == 0 {
                continue;
            }
            for a in doc.attrs_of(n) {
                budget.spend(cost::OP_STEP)?;
                let Some(k) = attr_number(range, a.ns, a.local.of(input)) else { continue };
                let id = ATTR_FIRST.saturating_add(k as u16);
                let src = if a.flags & FLAG_IN_STORE != 0 { SRC_STORE } else { SRC_INPUT };
                let buf = if src == SRC_STORE { doc.store.as_slice() } else { input };
                // `!important` は、プロパティでない属性では書き方の誤り
                if let Declared::Decl { no, important: false } = vars.attribute(buf, src, a.value, id, a.pos)? {
                    out.rows.push(AttrVar { node: i as u32, id: u32::from(id), decl: no })?;
                }
            }
        }
        if out.rows.is_empty() {
            return Ok(out);
        }
        out.inherit(doc, input, servers, budget)?;
        stable_sort(budget, out.rows.as_mut_slice(), |a, b| (a.node, a.id) < (b.node, b.id))?;
        out.index = MVec::with_capacity(budget, nodes.len().saturating_add(1))?;
        let mut at = 0usize;
        for i in 0..=nodes.len() {
            budget.spend(cost::OP_STEP)?;
            while out.rows.get(at).is_some_and(|r| (r.node as usize) < i) {
                budget.spend(cost::OP_STEP)?;
                at = at.saturating_add(1);
            }
            out.index.push(at as u32)?;
        }
        Ok(out)
    }

    /// `var()` のある長さの属性がないか。
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// 節 `node` の行。
    pub(super) fn of(&self, node: u32) -> &[AttrVar] {
        let a = self.index.get(node as usize).copied().unwrap_or(0) as usize;
        let b = self.index.get((node as usize).saturating_add(1)).copied().unwrap_or(0) as usize;
        self.rows.as_slice().get(a..b).unwrap_or(&[])
    }

    /// `href` の鎖で受け継ぐ `var()` の行を、参照する側に足す。参照先の答えを使い回すので、鎖の長さの和でなく要素の数に比例。輪に
    /// なった鎖は、輪に着いた所で止める（輪のある鎖を使えば、木を作る段が断る）。
    fn inherit(
        &mut self,
        doc: &XmlDoc,
        input: &[u8],
        servers: &[ServerLink],
        budget: &'b Budget<'b>,
    ) -> Result<(), Error> {
        let own = self.rows.len();
        let none = First { decl: [NONE; SERVER_NAMES], state: CHAIN_NEW };
        let mut table: MVec<'_, First> = MVec::with_capacity(budget, servers.len())?;
        table.resize_to(servers.len(), none)?;
        let mut path: MVec<'_, u32> = MVec::new(budget);
        for s in 0..servers.len() {
            let mut from = none;
            let mut next = Some(s);
            while let Some(k) = next.take() {
                budget.spend(cost::OP_STEP)?;
                let (Some(t), Some(link)) = (table.get_mut(k), servers.get(k)) else { break };
                match t.state {
                    CHAIN_NEW => t.state = CHAIN_OPEN,
                    CHAIN_OPEN => break,
                    _ => {
                        from = *t;
                        break;
                    }
                }
                path.push(k as u32)?;
                let j = lower_bound_try(budget, servers, |x| Ok(x.node < link.target))?;
                next = servers.get(j).filter(|x| x.node == link.target).map(|_| j);
            }
            while let Some(k) = path.pop() {
                let Some(node) = servers.get(k as usize).map(|l| l.node) else { continue };
                let Some(n) = doc.node(node) else { continue };
                let range = effective(n.local.of(input));
                let mut me = self.written(doc, input, n, (node, own), range, budget)?;
                for (j, (d, up)) in me.decl.iter_mut().zip(from.decl).enumerate() {
                    budget.spend(cost::OP_STEP)?;
                    if *d != NONE {
                        continue;
                    }
                    *d = up;
                    if up < WRITTEN && range.0 <= j && j < range.1 {
                        let id = u32::from(ATTR_FIRST).saturating_add(j as u32);
                        self.rows.push(AttrVar { node, id, decl: up })?;
                    }
                }
                if let Some(t) = table.get_mut(k as usize) {
                    *t = me;
                }
                from = me;
            }
        }
        Ok(())
    }

    /// 要素 `n` に書いてある値（`own` は、文書から集めた行の数）。
    fn written(
        &self,
        doc: &XmlDoc,
        input: &[u8],
        n: &Node,
        (node, own): (u32, usize),
        range: (usize, usize),
        budget: &Budget<'_>,
    ) -> Result<First, Error> {
        let mut out = First { decl: [NONE; SERVER_NAMES], state: CHAIN_DONE };
        for a in doc.attrs_of(n) {
            budget.spend(cost::OP_STEP)?;
            if let Some(x) = attr_number(range, a.ns, a.local.of(input)).and_then(|k| out.decl.get_mut(k)) {
                *x = WRITTEN;
            }
        }
        let rows = self.rows.as_slice().get(..own).unwrap_or(&[]);
        let from = lower_bound_try(budget, rows, |r| Ok(r.node < node))?;
        for r in rows.iter().skip(from).take_while(|r| r.node == node) {
            budget.spend(cost::OP_STEP)?;
            let k = r.id.saturating_sub(u32::from(ATTR_FIRST)) as usize;
            if let Some(x) = out.decl.get_mut(k) {
                *x = r.decl;
            }
        }
        Ok(out)
    }
}

/// 名前空間 `ns` の属性 `local` の、[`NAMES`] の `range` の中の番号。
fn attr_number(range: (usize, usize), ns: u8, local: &[u8]) -> Option<usize> {
    if ns != NS_NONE {
        return None;
    }
    let k = NAMES.get(range.0..range.1)?.iter().position(|x| *x == local)?;
    Some(range.0.saturating_add(k))
}
