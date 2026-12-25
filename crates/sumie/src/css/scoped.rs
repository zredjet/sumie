//! 範囲（`@scope`。CSS Cascade 6 §3.5）のある規則の照合。範囲のない文書は [`Matcher`] をそのまま流す。
//!
//! 範囲は「根の要素の部分木から、限りの選択子に当たる要素の部分木を除いたもの」。範囲の規則だけを、範囲ごとに、根ごとに
//! 根の部分木へ流す（`:scope` は根。選択子の左側は根の外の要素も見られるので、要るときだけ根の祖先と前の兄弟を先に照らす）。
//!
//! - 範囲は番号の順（外が先）に流す。中の範囲の根は、外の範囲を流したときに当たった要素（前置きがなければ `<style>` の親）で、
//!   外の範囲が除いた部分木を受け継ぐ
//! - 当たり（要素・規則・詳細度・根からの段数）を集め、要素ごとに「根の遠い順、規則の順」の番号を付けて、範囲の外の規則の
//!   当たりと合わせて渡す（層・詳細度のあと、近い方が強い。範囲の外の規則は最も遠いとみる）
//! - `use` の写しでは、前置きのない範囲は当たらず、前置きのある範囲は写しの中の根を探し直す（Chrome と同じ）

use crate::budget::Budget;
use crate::cost;
use crate::css::matcher::{
    MatchSink, Matcher, Part, Range, Sib, Uses, Walk, after_subtree, kept_in_use_shadow, siblings, uses,
};
use crate::css::select::NONE;
use crate::css::sheet::{Region, Sheet};
use crate::error::Error;
use crate::mem::{MVec, Plain, lower_bound_try, stable_sort};
use crate::xml::lex::Span;
use crate::xml::{KIND_ELEMENT, Node, XmlDoc};

/// 規則の範囲の表で、いちばん外の範囲の根の選択子を持つ規則の印。
const STARTS: u32 = NONE - 1;

/// 除いた部分木のないこと。
const NO_CUTS: Span = Span { start: 0, end: 0 };

/// 規則の照合（範囲の外の規則と、範囲の規則）。
pub(crate) struct Scoped<'a, 'b> {
    /// 範囲の外の規則（範囲がなければすべての規則）
    outer: Matcher<'a, 'b>,
    regions: Option<Regions<'a, 'b>>,
}

impl<'a, 'b> Scoped<'a, 'b> {
    /// 索引を作る（引数は [`Matcher::new`] と同じ）。
    pub(crate) fn new(
        doc: &'a XmlDoc,
        input: &'a [u8],
        sheet: &'a Sheet,
        active: &'a [u8],
        budget: &'b Budget<'b>,
        index: bool,
    ) -> Result<Scoped<'a, 'b>, Error> {
        if sheet.regions.is_empty() {
            return Ok(Scoped { outer: Matcher::new(doc, input, sheet, active, budget, index)?, regions: None });
        }
        let regions = Regions::new(doc, input, sheet, active, budget, index)?;
        let outer = regions.matcher(NONE, None)?;
        Ok(Scoped { outer, regions: Some(regions) })
    }

    /// 範囲の中で照らす節を、印のある節だけにする。
    pub(crate) fn only(&mut self, kept: &'a [u8]) {
        self.outer.only(kept);
        if let Some(r) = &mut self.regions {
            r.starts.only(kept);
            r.kept = Some(kept);
        }
    }

    /// 照らす（`scope` は [`Matcher::run`] と同じ）。
    pub(crate) fn run(&mut self, scope: Option<(u32, u32, u32)>, sink: &mut dyn MatchSink) -> Result<(), Error> {
        let Some(regions) = &mut self.regions else { return self.outer.run(scope, sink) };
        let near = regions.run(scope)?;
        if near.is_empty() {
            return self.outer.run(scope, sink);
        }
        self.outer.run(scope, &mut Merge { sink, near: near.as_slice(), at: 0, budget: regions.budget })
    }
}

/// 範囲の外の規則の当たりに、範囲の規則の当たりを合わせる。
struct Merge<'m> {
    sink: &'m mut dyn MatchSink,
    /// 要素の順
    near: &'m [Near],
    at: usize,
    budget: &'m Budget<'m>,
}

impl MatchSink for Merge<'_> {
    fn element(&mut self, node: u32) -> Result<(), Error> {
        self.sink.element(node)?;
        while let Some(x) = self.near.get(self.at).filter(|x| x.node <= node) {
            self.budget.spend(cost::OP_STEP)?;
            if x.node == node {
                self.sink.rule(x.rule, x.spec, x.near)?;
            }
            self.at = self.at.saturating_add(1);
        }
        Ok(())
    }

    fn rule(&mut self, rule: u32, spec: u32, near: u32) -> Result<(), Error> {
        self.sink.rule(rule, spec, near)
    }
}

/// 範囲の規則の当たり。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Near {
    node: u32,
    rule: u32,
    spec: u32,
    /// 集める間は根からの段数、並べたあとは強さの順の番号（1 から）
    near: u32,
}

impl Plain for Near {}

/// 範囲の 1 つの根。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Root {
    region: u32,
    node: u32,
    /// 外の範囲が除いた部分木（[`Flow::cuts`] の番号の範囲）
    cuts: Span,
    /// 同じ範囲の前の根
    prev: u32,
}

impl Plain for Root {}

/// 範囲ごとの表。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Link {
    /// 前置きのない中の範囲の並び（最後のもの）と、同じ外の範囲の 1 つ前のもの
    bare: u32,
    prev: u32,
    /// 効く規則（中の範囲の根の選択子を含む。限りは含まない）があるか
    live: u32,
    /// 中の範囲があるか
    inner: u32,
}

impl Plain for Link {}

/// 照らす木（文書か、`use` の写し）。
struct Tree<'t> {
    range: Range,
    depth: usize,
    sib: Option<&'t [Sib]>,
}

/// 流している間に集めるもの。
struct Flow<'b> {
    near: MVec<'b, Near>,
    roots: MVec<'b, Root>,
    /// 範囲ごとの最後の根
    last: MVec<'b, u32>,
    /// 範囲から除いた部分木（節の番号の範囲。根ごとに文書の順）
    cuts: MVec<'b, Span>,
}

impl Flow<'_> {
    /// 範囲の根を足す。
    fn root(&mut self, region: u32, node: u32, cuts: Span) -> Result<(), Error> {
        let Some(last) = self.last.get_mut(region as usize) else { return Ok(()) };
        let prev = core::mem::replace(last, self.roots.len() as u32);
        self.roots.push(Root { region, node, cuts, prev })
    }
}

/// 範囲の規則の照合。
struct Regions<'a, 'b> {
    doc: &'a XmlDoc,
    input: &'a [u8],
    sheet: &'a Sheet,
    active: &'a [u8],
    budget: &'b Budget<'b>,
    index: bool,
    kept: Option<&'a [u8]>,
    uses: Uses,
    /// 規則ごとのいちばん内の範囲（範囲の外なら NONE。いちばん外の範囲の根の選択子の規則は [`STARTS`]）
    of: MVec<'b, u32>,
    /// 規則ごとの、根の選択子を持つ範囲（なければ NONE）
    opens: MVec<'b, u32>,
    links: MVec<'b, Link>,
    /// いちばん外の範囲の根の選択子
    starts: Matcher<'a, 'b>,
}

/// いちばん外の範囲の根を集める。
struct Starts<'m, 'b> {
    opens: &'m [u32],
    flow: &'m mut Flow<'b>,
    cur: u32,
}

impl MatchSink for Starts<'_, '_> {
    fn element(&mut self, node: u32) -> Result<(), Error> {
        self.cur = node;
        Ok(())
    }

    fn rule(&mut self, rule: u32, _: u32, _: u32) -> Result<(), Error> {
        let region = self.opens.get(rule as usize).copied().unwrap_or(NONE);
        self.flow.root(region, self.cur, NO_CUTS)
    }
}

/// 範囲の 1 つの要素の当たりを集める。
struct Hits<'m, 'b> {
    opens: &'m [u32],
    flow: &'m mut Flow<'b>,
    /// 限りの選択子の規則（その範囲の最初の規則なので、当たればほかの規則より先に来る）
    limit: u32,
    limited: bool,
    node: u32,
    near: u32,
}

impl MatchSink for Hits<'_, '_> {
    fn element(&mut self, _: u32) -> Result<(), Error> {
        Ok(())
    }

    fn rule(&mut self, rule: u32, spec: u32, _: u32) -> Result<(), Error> {
        self.limited |= rule == self.limit;
        if self.limited {
            return Ok(());
        }
        match self.opens.get(rule as usize) {
            // 除いた部分木は、根の部分木を流し終えてから書く
            Some(&region) if region != NONE => self.flow.root(region, self.node, NO_CUTS),
            _ => self.flow.near.push(Near { node: self.node, rule, spec, near: self.near }),
        }
    }
}

impl<'a, 'b> Regions<'a, 'b> {
    #[inline(never)]
    fn new(
        doc: &'a XmlDoc,
        input: &'a [u8],
        sheet: &'a Sheet,
        active: &'a [u8],
        budget: &'b Budget<'b>,
        index: bool,
    ) -> Result<Regions<'a, 'b>, Error> {
        let regions = sheet.regions.as_slice();
        let of = innermost(sheet, budget)?;
        let mut opens: MVec<'_, u32> = MVec::with_capacity(budget, sheet.rules.len())?;
        opens.resize_to(sheet.rules.len(), NONE)?;
        let mut links: MVec<'_, Link> = MVec::with_capacity(budget, regions.len())?;
        for (k, r) in regions.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            if let Some(x) = opens.get_mut(r.start as usize) {
                *x = k as u32;
            }
            let mut prev = NONE;
            if let Some(p) = links.get_mut(r.parent as usize) {
                p.inner = 1;
                if r.start == NONE {
                    prev = core::mem::replace(&mut p.bare, k as u32);
                }
            }
            links.push(Link { bare: NONE, prev, live: 0, inner: 0 })?;
        }
        for (i, &k) in of.as_slice().iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            let limit = regions.get(k as usize).map_or(NONE, |r| r.limit);
            if active.get(i).copied().unwrap_or(0) != 0
                && i as u32 != limit
                && let Some(l) = links.get_mut(k as usize)
            {
                l.live = 1;
            }
        }
        let uses = uses(sheet, budget)?;
        let starts = {
            let all = (0, sheet.compounds.len());
            let region = Some((of.as_slice(), STARTS, uses));
            let part = Part { active, rules: (0, sheet.rules.len()), compounds: all, region };
            Matcher::over(doc, input, sheet, &part, budget, index)?
        };
        Ok(Regions { doc, input, sheet, active, budget, index, kept: None, uses, of, opens, links, starts })
    }

    /// 範囲 `k`（NONE なら範囲の外）の規則だけを照らすもの。
    fn matcher(&self, k: u32, r: Option<&Region>) -> Result<Matcher<'a, 'b>, Error> {
        let (rules, compounds) = r.map_or((Span::new(0, self.sheet.rules.len()), Span::new(0, self.sheet.compounds.len())), |r| {
            (r.rules, r.compounds)
        });
        let part = Part {
            active: self.active,
            rules: (rules.start as usize, rules.end as usize),
            compounds: (compounds.start as usize, compounds.end as usize),
            region: Some((self.of.as_slice(), k, self.uses)),
        };
        Matcher::over(self.doc, self.input, self.sheet, &part, self.budget, self.index)
    }

    /// 木 `scope` の範囲の規則の当たりを、要素の順に、要素ごとの強さの番号を付けて返す。
    #[inline(never)]
    fn run(&mut self, scope: Option<(u32, u32, u32)>) -> Result<MVec<'b, Near>, Error> {
        let budget = self.budget;
        let regions = self.sheet.regions.as_slice();
        let mut flow = Flow {
            near: MVec::new(budget),
            roots: MVec::new(budget),
            last: MVec::with_capacity(budget, regions.len())?,
            cuts: MVec::new(budget),
        };
        flow.last.resize_to(regions.len(), NONE)?;
        if !self.starts.idle() {
            self.starts.run(scope, &mut Starts { opens: self.opens.as_slice(), flow: &mut flow, cur: NONE })?;
        }
        let range = Range::of(self.doc, scope);
        if !range.scoped {
            for (k, r) in regions.iter().enumerate() {
                budget.spend(cost::OP_STEP)?;
                if r.parent == NONE && r.start == NONE && r.owner != NONE {
                    flow.root(k as u32, r.owner, NO_CUTS)?;
                }
            }
        }
        if flow.roots.is_empty() {
            return Ok(flow.near);
        }
        let depth = range.depth(self.doc, budget)?;
        let sib = if self.uses.siblings() {
            let at = (range.lo, range.hi);
            Some(siblings(self.doc, self.input, self.uses.types(), at, range.scoped, budget)?)
        } else {
            None
        };
        let tree = Tree { range, depth, sib: sib.as_ref().map(MVec::as_slice) };
        let mut list: MVec<'_, Root> = MVec::new(budget);
        for (k, r) in regions.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            let Some(link) = self.links.get(k).copied() else { break };
            if link.live == 0 && link.bare == NONE {
                continue;
            }
            list.clear();
            let mut at = flow.last.get(k).copied().unwrap_or(NONE);
            while let Some(&x) = flow.roots.get(at as usize) {
                budget.spend(cost::OP_STEP)?;
                list.push(x)?;
                at = x.prev;
            }
            if list.is_empty() {
                continue;
            }
            // 同じ根は、除いた所のないものを先に
            stable_sort(budget, list.as_mut_slice(), |a, b| (a.node, a.cuts.len()) < (b.node, b.cuts.len()))?;
            self.region(k as u32, r, link, list.as_slice(), &tree, &mut flow)?;
        }
        rank(flow.near, budget)
    }

    /// 範囲 `k` の規則を、根 `list` ごとに流す。
    #[inline(never)]
    fn region(
        &self,
        k: u32,
        r: &Region,
        link: Link,
        list: &[Root],
        tree: &Tree<'_>,
        flow: &mut Flow<'b>,
    ) -> Result<(), Error> {
        let mut m = self.matcher(k, Some(r))?;
        let (outside, siblings) = (m.outside, m.siblings);
        let mut walk = m.walk(&tree.range, tree.depth, tree.sib)?;
        // 除いた所なしで流した根（同じ根をほかの外の範囲からもう 1 度流しても、当たりは増えない）
        let mut whole = NONE;
        for x in list {
            self.budget.spend(cost::OP_STEP)?;
            if x.node == whole {
                continue;
            }
            if x.cuts.len() == 0 {
                whole = x.node;
            }
            walk.restart(x.node)?;
            if outside {
                self.around(&mut walk, x.node, siblings, tree)?;
            }
            self.subtree(&mut walk, r, link, x, tree, flow)?;
        }
        Ok(())
    }

    /// 節 `e` を照らすか。照らさなければ、次に見る節の番号。
    fn skipped(&self, e: u32, n: &Node, tree: &Tree<'_>) -> Result<Option<usize>, Error> {
        let next = (e as usize).saturating_add(1);
        if n.kind != KIND_ELEMENT {
            return Ok(Some(next));
        }
        if let Some(kept) = self.kept {
            return Ok((kept.get(e as usize).copied() != Some(1)).then_some(next));
        }
        if tree.range.scoped && !kept_in_use_shadow(n, self.input) {
            return Ok(Some(after_subtree(self.doc, e, tree.range.hi, self.budget)?));
        }
        Ok(None)
    }

    /// 根の外の要素（祖先と、`siblings` なら祖先と根の前の兄弟）の旗を決める。
    #[inline(never)]
    fn around(&self, walk: &mut Walk<'_, '_, '_>, root: u32, siblings: bool, tree: &Tree<'_>) -> Result<(), Error> {
        let (doc, budget) = (self.doc, self.budget);
        let mut chain: MVec<'_, u32> = MVec::new(budget);
        let mut x = root;
        while x != NONE && x as usize >= tree.range.lo {
            budget.spend(cost::OP_STEP)?;
            chain.push(x)?;
            x = doc.node(x).map_or(NONE, |n| n.parent);
        }
        let mut parent = NONE;
        while let Some(x) = chain.pop() {
            budget.spend(cost::OP_STEP)?;
            if siblings && let Some(p) = doc.node(parent) {
                let mut c = p.first_child;
                while c != x
                    && let Some(n) = doc.node(c)
                {
                    budget.spend(cost::OP_STEP)?;
                    if self.skipped(c, n, tree)?.is_none() {
                        walk.enter(c, n)?;
                    }
                    c = n.next_sibling;
                }
            }
            if x != root
                && let Some(n) = doc.node(x)
            {
                walk.enter(x, n)?;
            }
            parent = x;
        }
        Ok(())
    }

    /// 根 `x` の部分木を流し、当たりと、中の範囲の根を集める。
    #[inline(never)]
    fn subtree(
        &self,
        walk: &mut Walk<'_, '_, '_>,
        r: &Region,
        link: Link,
        x: &Root,
        tree: &Tree<'_>,
        flow: &mut Flow<'b>,
    ) -> Result<(), Error> {
        let (doc, budget) = (self.doc, self.budget);
        let end = after_subtree(doc, x.node, tree.range.hi, budget)?;
        // この根の範囲から除いた部分木（外の範囲が除いたものと、限りに当たったもの）と、見つけた中の範囲の根の始まり
        let (cut0, root0) = (flow.cuts.len(), flow.roots.len());
        let mut outer = x.cuts.start;
        let mut top = 0usize;
        let mut at = x.node as usize;
        while at < end {
            budget.spend(cost::OP_STEP)?;
            let e = at as u32;
            let Some(n) = doc.node(e) else { break };
            if let Some(next) = self.skipped(e, n, tree)? {
                at = next;
                continue;
            }
            at = at.saturating_add(1);
            walk.enter(e, n)?;
            if e == x.node {
                top = walk.depth();
            }
            let given = (outer < x.cuts.end).then(|| flow.cuts.get(outer as usize).copied()).flatten();
            let mut cut = given.filter(|c| c.start == e);
            if cut.is_some() {
                outer = outer.saturating_add(1);
            } else {
                let near = walk.depth().saturating_sub(top) as u32;
                let opens = self.opens.as_slice();
                let mut hits = Hits { opens, flow, limit: r.limit, limited: false, node: e, near };
                walk.report(e, &mut hits)?;
                if hits.limited {
                    cut = Some(Span::new(e as usize, after_subtree(doc, e, end, budget)?));
                }
            }
            if let Some(c) = cut {
                at = c.end as usize;
                if link.inner != 0 {
                    flow.cuts.push(c)?;
                }
            }
        }
        if link.inner == 0 {
            return Ok(());
        }
        // 前置きのない中の範囲の根（`<style>` の親）は、この範囲の中にあるときだけ
        let mut b = if tree.range.scoped { NONE } else { link.bare };
        while let (Some(c), Some(l)) = (self.sheet.regions.as_slice().get(b as usize), self.links.get(b as usize)) {
            budget.spend(cost::OP_STEP)?;
            if (x.node as usize..end).contains(&(c.owner as usize)) && !self.is_cut(flow, cut0, c.owner)? {
                flow.root(b, c.owner, NO_CUTS)?;
            }
            b = l.prev;
        }
        // 中の範囲の根が受け継ぐ、除いた部分木
        let cuts = flow.cuts.as_slice().get(cut0..).unwrap_or(&[]);
        if cuts.is_empty() {
            return Ok(());
        }
        for y in flow.roots.as_mut_slice().get_mut(root0..).unwrap_or(&mut []) {
            budget.spend(cost::OP_STEP)?;
            let stop = after_subtree(doc, y.node, end, budget)?;
            let lo = lower_bound_try(budget, cuts, |c| Ok(c.start < y.node))?;
            let hi = lower_bound_try(budget, cuts, |c| Ok((c.start as usize) < stop))?;
            y.cuts = Span::new(cut0.saturating_add(lo), cut0.saturating_add(hi));
        }
        Ok(())
    }

    /// 節 `e` が、`cut0` から後ろの除いた部分木の中か。
    fn is_cut(&self, flow: &Flow<'_>, cut0: usize, e: u32) -> Result<bool, Error> {
        let cuts = flow.cuts.as_slice().get(cut0..).unwrap_or(&[]);
        let after = lower_bound_try(self.budget, cuts, |c| Ok(c.start <= e))?;
        Ok(after.checked_sub(1).and_then(|i| cuts.get(i)).is_some_and(|c| e < c.end))
    }
}

/// 規則ごとのいちばん内の範囲（[`Regions::of`]）。範囲は始まりの順で、入れ子は規則の番号の範囲の入れ子なので、規則と範囲を
/// 1 度ずつ流す。
fn innermost<'b>(sheet: &Sheet, budget: &'b Budget<'b>) -> Result<MVec<'b, u32>, Error> {
    let regions = sheet.regions.as_slice();
    let mut of: MVec<'_, u32> = MVec::with_capacity(budget, sheet.rules.len())?;
    let (mut cur, mut next) = (NONE, 0usize);
    for i in 0..sheet.rules.len() as u32 {
        budget.spend(cost::OP_STEP)?;
        while regions.get(next).is_some_and(|r| r.rules.start <= i) {
            budget.spend(cost::OP_STEP)?;
            cur = next as u32;
            next = next.saturating_add(1);
            // 規則のない範囲（と、もう終わった範囲）を閉じる
            while let Some(r) = regions.get(cur as usize).filter(|r| r.rules.end <= i) {
                budget.spend(cost::OP_STEP)?;
                cur = r.parent;
            }
        }
        while let Some(r) = regions.get(cur as usize).filter(|r| r.rules.end <= i) {
            budget.spend(cost::OP_STEP)?;
            cur = r.parent;
        }
        of.push(cur)?;
    }
    for r in regions {
        budget.spend(cost::OP_STEP)?;
        if r.parent == NONE
            && let Some(x) = of.get_mut(r.start as usize)
        {
            *x = STARTS;
        }
    }
    Ok(of)
}

/// 当たりを要素の順に並べ、要素ごとに弱い順の番号を付ける。同じ要素と規則は、詳細度のいちばん高いもののうちの近いもの。
fn rank<'b>(mut near: MVec<'b, Near>, budget: &'b Budget<'b>) -> Result<MVec<'b, Near>, Error> {
    stable_sort(budget, near.as_mut_slice(), |a, b| {
        (a.node, a.rule, core::cmp::Reverse(a.spec), a.near) < (b.node, b.rule, core::cmp::Reverse(b.spec), b.near)
    })?;
    let mut n = 0usize;
    for i in 0..near.len() {
        budget.spend(cost::OP_STEP)?;
        let Some(&x) = near.get(i) else { break };
        let same = n.checked_sub(1).and_then(|p| near.get(p)).is_some_and(|p| (p.node, p.rule) == (x.node, x.rule));
        if !same {
            if let Some(y) = near.get_mut(n) {
                *y = x;
            }
            n = n.saturating_add(1);
        }
    }
    near.truncate(n);
    stable_sort(budget, near.as_mut_slice(), |a, b| {
        (a.node, core::cmp::Reverse(a.near), a.rule) < (b.node, core::cmp::Reverse(b.near), b.rule)
    })?;
    let (mut node, mut no) = (NONE, 0u32);
    for x in near.as_mut_slice() {
        budget.spend(cost::OP_STEP)?;
        no = if x.node == node { no.saturating_add(1) } else { 1 };
        node = x.node;
        x.near = no;
    }
    Ok(near)
}
