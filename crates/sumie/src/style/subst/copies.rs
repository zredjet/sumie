//! `use` の中身の写し：`use` の場所のカスタムプロパティを受け継ぐので、書いてある場所と値が違えば、参照先の部分木を展開し直す。
//!
//! 照らし直しはしない（勝った宣言は、書いてある場所の表か、影の木の表のもの）。写しは影の木の表と同じ形で足すので、参照・重み・
//! 木を作る段は、文脈の 1 つとして見る。
//!
//! - 始めるのは、書いてある場所で描く `use`（[`Plan::shown`]）。`defs`・`symbol` の中の `use` は、そこへ `use` で入ったときだけ
//! - 参照先とその先に展開を待つ値がなければ、写しを作らない。書いてある場所と同じ組（[`Expander::env`]）で、中の `use` の先にも
//!   展開を待つ値がなければ、書いてある場所の表を使う
//! - 同じ参照先の直前の写しは、同じ組なら使い回す
//! - いまの道の上の参照先（輪。書いてある場所の祖先も）は写さない：そこから先は描かれない
//! - 写した要素の数は `Limits::instances` で抑える

use super::{
    ABSENT, Acc, Budget, Custom, Error, Expander, HUSH_AGAIN, MVec, Plain, Resource, ShadowRoot, Source, Table,
    WIDE_PENDING, XmlDoc, cost, stable_sort,
};
use crate::css::matcher::kept_in_use_shadow;
use crate::mem::lower_bound_try;
use crate::style::shadow::UseRoot;
use crate::xml::{NONE, NS_SVG};

/// `use` と参照先。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UseLink {
    pub(crate) node: u32,
    pub(crate) target: u32,
    /// 参照先の部分木の終わり（含まない）
    pub(crate) end: u32,
}

impl Plain for UseLink {}

/// 写しの材料。
pub(crate) struct Uses<'t> {
    /// `use` の節の順
    pub(crate) links: &'t [UseLink],
    /// 書いてある場所で描く参照先（feImage の参照先。節の昇順）
    pub(crate) images: &'t [u32],
    /// 影の木の計画の、文脈ごとの `use` の影の根（文脈・節の順。影の木を持たなければ空）
    pub(crate) base: &'t [UseRoot],
    /// 写す要素の数の上限（`Limits::instances`）
    pub(crate) limit: u64,
}

/// 展開の前に決まること。
pub(super) struct Plan<'b> {
    /// 節ごとの、書いてある場所で描くか（1。`use` で入ったときだけ描く所は 0）
    shown: MVec<'b, u8>,
    /// 節ごとの、部分木か、そこから `use` で届く先に、展開を待つ値があるか（1。`use` のない文書は空）
    hot: MVec<'b, u8>,
    /// 参照先が `hot` な `use`（節の昇順）
    hot_uses: MVec<'b, u32>,
    /// 節ごとの、書いてある場所での組の番号（自分の宣言を足したあと。写しの要らない文書は空）
    pub(super) env: MVec<'b, u32>,
    /// 写しを作りうるか
    pub(super) wanted: bool,
}

impl<'b> Plan<'b> {
    pub(super) fn new(
        source: &Source<'_>,
        raw: &Acc<'_>,
        shadow: Option<&Acc<'_>>,
        uses: &Uses<'_>,
        budget: &'b Budget<'b>,
    ) -> Result<Plan<'b>, Error> {
        let doc = source.doc;
        let shown = shown(doc, source.input, uses.images, budget)?;
        let mut plan =
            Plan { shown, hot: MVec::new(budget), hot_uses: MVec::new(budget), env: MVec::new(budget), wanted: false };
        if uses.links.is_empty() {
            return Ok(plan);
        }
        plan.hot = hot(source, raw, shadow, uses.links, budget)?;
        for l in uses.links {
            budget.spend(cost::OP_STEP)?;
            if plan.is_hot(l.target) {
                plan.hot_uses.push(l.node)?;
                plan.wanted |= plan.is_shown(l.node);
            }
        }
        if plan.wanted {
            plan.env = MVec::with_capacity(budget, doc.nodes.len())?;
        }
        Ok(plan)
    }

    pub(super) fn is_shown(&self, node: u32) -> bool {
        self.shown.get(node as usize) == Some(&1)
    }

    fn is_hot(&self, node: u32) -> bool {
        self.hot.get(node as usize) == Some(&1)
    }

    /// 節 `from..to` の中に、参照先が `hot` な `use` があるか。
    fn hot_within(&self, from: u32, to: u32, budget: &Budget<'_>) -> Result<bool, Error> {
        let k = lower_bound_try(budget, self.hot_uses.as_slice(), |&x| Ok(x < from))?;
        Ok(self.hot_uses.get(k).is_some_and(|&x| x < to))
    }
}

/// 節ごとの、書いてある場所で描くか。`defs`・`symbol` の中は `use` で入ったときだけ描く。その中でも、参照で使う入れ物の中と
/// feImage の参照先は、書いてある場所の値で描く。
fn shown<'b>(doc: &XmlDoc, input: &[u8], images: &[u32], budget: &'b Budget<'b>) -> Result<MVec<'b, u8>, Error> {
    let nodes = doc.nodes.as_slice();
    let mut out: MVec<'b, u8> = MVec::with_capacity(budget, nodes.len())?;
    let mut next = 0usize;
    for (i, n) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let mut on = if n.parent == NONE { 1 } else { out.get(n.parent as usize).copied().unwrap_or(1) };
        if n.ns == NS_SVG {
            on = match n.local.of(input) {
                b"defs" | b"symbol" => 0,
                b"clipPath" | b"mask" | b"pattern" | b"marker" | b"linearGradient" | b"radialGradient" | b"filter" => 1,
                _ => on,
            };
        }
        while images.get(next).is_some_and(|&x| x as usize <= i) {
            budget.spend(cost::OP_STEP)?;
            if images.get(next).is_some_and(|&x| x as usize == i) {
                on = 1;
            }
            next = next.saturating_add(1);
        }
        out.push(on)?;
    }
    Ok(out)
}

/// 節ごとの、部分木か、そこから `use` で届く先に展開を待つ値がある印。展開を待つ節から祖先へ、参照先に着けばそれを指す `use` へ
/// さかのぼる（節ごとに 1 度しか立てないので、文書の大きさに比例）。
fn hot<'b>(
    source: &Source<'_>,
    raw: &Acc<'_>,
    shadow: Option<&Acc<'_>>,
    links: &[UseLink],
    budget: &'b Budget<'b>,
) -> Result<MVec<'b, u8>, Error> {
    let nodes = source.doc.nodes.as_slice();
    let mut hot: MVec<'b, u8> = MVec::with_capacity(budget, nodes.len())?;
    hot.resize_to(nodes.len(), 0)?;
    // 参照先の順の `use`
    let mut by_target: MVec<'_, UseLink> = MVec::with_capacity(budget, links.len())?;
    by_target.append_slice(links)?;
    stable_sort(budget, by_target.as_mut_slice(), |a, b| a.target < b.target)?;
    let mut work: MVec<'_, u32> = MVec::new(budget);
    // 節 `node` とその祖先、それを指す `use` に印を付ける
    let mut raise = |node: u32| -> Result<(), Error> {
        work.push(node)?;
        while let Some(mut n) = work.pop() {
            while let Some(h) = hot.get_mut(n as usize).filter(|h| **h == 0) {
                budget.spend(cost::OP_STEP)?;
                *h = 1;
                let mut k = lower_bound_try(budget, by_target.as_slice(), |l| Ok(l.target < n))?;
                while let Some(l) = by_target.get(k).filter(|l| l.target == n) {
                    work.push(l.node)?;
                    k = k.saturating_add(1);
                }
                n = nodes.get(n as usize).map_or(NONE, |x| x.parent);
            }
        }
        Ok(())
    };
    for specs in [Some(raw), shadow].into_iter().flatten().map(|a| a.specs.as_slice()) {
        for s in specs {
            budget.spend(cost::OP_STEP)?;
            if s.wide == WIDE_PENDING {
                raise(s.node)?;
            }
        }
    }
    for a in source.attrs.rows.as_slice() {
        budget.spend(cost::OP_STEP)?;
        raise(a.node)?;
    }
    Ok(hot)
}

/// 参照先ごとの、直前の写し。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Last {
    /// 写しの始まりの組の番号と、影の根（なければ NONE）
    env: u32,
    root: u32,
    /// 書いてある場所の表のままで使ったか（溜めた警告を出した）
    used: u32,
}

impl Plain for Last {}

/// 中の `use` を見ている写し。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Dive {
    /// 写しの影の根と、もとの表（影の根か、文書の表なら NONE）
    root: u32,
    base: u32,
    /// [`Making::last`] の番号
    key: u32,
    next: u32,
    end: u32,
    /// 次の `use`（[`Uses::links`] の番号）
    link: u32,
    /// 入ったときの、見ている要素の数
    depth: u32,
    /// 入ったときの [`Making::skipped`]
    skipped: u32,
}

impl Plain for Dive {}

/// 展開を待つ表のまとまり（文書と、影の木の計画のもの）。
#[derive(Clone, Copy)]
pub(super) struct Tables<'t> {
    pub(super) doc: Table<'t>,
    /// 影の木の計画の表と、その根（なければ空）
    pub(super) content: Option<Table<'t>>,
    pub(super) bases: &'t [ShadowRoot],
    pub(super) uses: &'t Uses<'t>,
}

/// 写しを作る途中。
struct Making<'t, 'b> {
    plan: &'t Plan<'b>,
    t: Tables<'t>,
    outer: u8,
    /// 影の根（`bases` の後ろに写し）
    roots: MVec<'b, ShadowRoot>,
    /// `use` ごとの影の根（`Uses::base` の後ろに足す）
    rows: MVec<'b, UseRoot>,
    /// 影の根の番号か、`bases` の数 ＋ 参照先の節ごと
    last: MVec<'b, Last>,
    dives: MVec<'b, Dive>,
    /// 写した要素の数
    count: u64,
    /// 輪として写さなかった回数
    skipped: u32,
}

impl<'t> Tables<'t> {
    /// もとの表 `base` の、節 `k` の行（表と、行の番号）。
    fn row(&self, base: u32, k: u32) -> (Table<'t>, usize) {
        match (self.bases.get(base as usize), &self.content) {
            (Some(r), Some(t)) => (*t, (r.index as usize).saturating_add(k.saturating_sub(r.node) as usize)),
            _ => (self.doc, k as usize),
        }
    }

    /// 文脈 `ctx`（もとの表）の `use` `node` の、もとの表での影の根。
    fn base_of(&self, ctx: u32, node: u32, budget: &Budget<'_>) -> Result<u32, Error> {
        if self.uses.base.is_empty() {
            return Ok(NONE);
        }
        let k = self.base_at(ctx, node, budget)?;
        Ok(self.uses.base.get(k).filter(|u| (u.ctx, u.node) == (ctx, node)).map_or(NONE, |u| u.root))
    }

    fn base_at(&self, ctx: u32, node: u32, budget: &Budget<'_>) -> Result<usize, Error> {
        lower_bound_try(budget, self.uses.base, |u| Ok((u.ctx, u.node) < (ctx, node)))
    }

    /// 節 `from` からあとの最初の `use`（[`Uses::links`] の番号）。
    fn link_from(&self, from: u32, budget: &Budget<'_>) -> Result<usize, Error> {
        lower_bound_try(budget, self.uses.links, |l| Ok(l.node < from))
    }

    /// もとの表 `ctx` の `use` `node` の、幅と高さを受け取る参照先（入れ子の `svg` か `symbol`）と、そこで勝ったカスタムプロパティ。
    pub(super) fn sized(
        &self,
        source: &Source<'_>,
        ctx: u32,
        node: u32,
        budget: &Budget<'_>,
    ) -> Result<Option<(u32, &'t [Custom])>, Error> {
        let k = self.link_from(node, budget)?;
        let Some(target) = self.uses.links.get(k).filter(|l| l.node == node).map(|l| l.target) else {
            return Ok(None);
        };
        if !source.doc.node(target).is_some_and(|n| matches!(n.local.of(source.input), b"svg" | b"symbol")) {
            return Ok(None);
        }
        let (table, at) = self.row(self.base_of(ctx, node, budget)?, target);
        Ok(Some((target, table.customs(at))))
    }
}

impl<'b> Expander<'_, 'b> {
    /// 書いてある場所で描く `use` から、中身の写しを作って `out` に足す。返すのは影の根と、文脈ごとの `use` の影の根。
    pub(super) fn copies(
        &mut self,
        plan: &Plan<'b>,
        t: Tables<'_>,
        outer: u8,
        out: &mut Acc<'b>,
    ) -> Result<(MVec<'b, ShadowRoot>, MVec<'b, UseRoot>), Error> {
        let budget = self.budget;
        let (uses, bases) = (t.uses, t.bases);
        let mut roots = MVec::with_capacity(budget, bases.len())?;
        roots.append_slice(bases)?;
        let mut rows = MVec::with_capacity(budget, uses.base.len())?;
        rows.append_slice(uses.base)?;
        self.leave(NONE, 0)?;
        if !plan.wanted {
            return Ok((roots, rows));
        }
        let nodes = self.source.doc.nodes.as_slice();
        self.busy.resize_to(nodes.len(), 0)?;
        let keys = bases.len().saturating_add(nodes.len());
        let mut last = MVec::with_capacity(budget, keys)?;
        last.resize_to(keys, Last { env: 0, root: NONE, used: 0 })?;
        let mut m = Making { plan, t, outer, roots, rows, last, dives: MVec::new(budget), count: 0, skipped: 0 };
        let mut links = uses.links.iter().copied().peekable();
        for (i, n) in nodes.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            self.leave(n.parent, 0)?;
            let i = i as u32;
            // 書いてある場所の値は、もう 1 度解くだけ（警告は、文書の表を解いたときのまま）
            self.quiet = Some(HUSH_AGAIN);
            self.enter(i, t.doc.customs(i as usize), Some(i.saturating_add(1)))?;
            let Some(l) = links.next_if(|l| l.node == i) else { continue };
            if !plan.is_shown(i) {
                continue;
            }
            self.quiet = None;
            let base = t.base_of(NONE, i, budget)?;
            let (root, new) = self.content(&mut m, l, base, out)?;
            if root != base {
                let row = UseRoot { ctx: NONE, node: i, root, pad: 0 };
                let at = if base == NONE { usize::MAX } else { t.base_at(NONE, i, budget)? };
                match m.rows.get_mut(at) {
                    Some(r) => *r = row,
                    None => m.rows.push(row)?,
                }
            }
            if new {
                self.start(&mut m, l, root, base)?;
                self.descend(&mut m, out)?;
            }
        }
        let Making { roots, rows, .. } = m;
        sorted(roots, rows, bases.len(), budget)
    }

    /// `use` の中身の影の根（もとの表のままなら `base`）と、いま作った写しか。
    fn content(
        &mut self,
        m: &mut Making<'_, 'b>,
        l: UseLink,
        base: u32,
        out: &mut Acc<'b>,
    ) -> Result<(u32, bool), Error> {
        let budget = self.budget;
        budget.spend(cost::OP_STEP)?;
        if !m.plan.is_hot(l.target) {
            // 展開を待つ値のない中身：写さず、描かない所で使わなかった長すぎる値の警告も溜めたまま（出さない）
            return Ok((base, false));
        }
        if self.busy.get(l.target as usize).is_some_and(|&x| x > 0) {
            m.skipped = m.skipped.saturating_add(1);
            return Ok((base, false));
        }
        // もとの表が、どの組から展開したものか（外側の参照先の表を使う中の参照先では、比べずに写す）
        let own = m.t.bases.get(base as usize).is_none_or(|r| r.node == l.target);
        let parent = self.source.doc.node(l.target).map_or(NONE, |n| n.parent);
        let home = match own {
            true if parent == NONE => 0,
            true => m.plan.env.get(parent as usize).copied().unwrap_or(NONE),
            false => NONE,
        };
        let key = if own && base != NONE { base as usize } else { m.t.bases.len().saturating_add(l.target as usize) };
        if self.env == home && !m.plan.hot_within(l.target, l.end, budget)? {
            if let Some(x) = m.last.get_mut(key).filter(|x| x.used == 0) {
                x.used = 1;
                let from = m.t.row(base, l.target).1;
                let to = m.t.row(base, l.end).1;
                self.unhush(usize::from(base != NONE), from as u32, to as u32)?;
            }
            return Ok((base, false));
        }
        if let Some(x) = m.last.get(key).filter(|x| x.root != NONE && x.env == self.env) {
            return Ok((x.root, false));
        }
        let root = m.roots.len() as u32;
        self.copy_content(m, l, base, out)?;
        if let Some(x) = m.last.get_mut(key) {
            *x = Last { env: self.env, root, ..*x };
        }
        Ok((root, true))
    }

    /// 参照先の部分木を、今の値で展開して `out` に足す。
    fn copy_content(&mut self, m: &mut Making<'_, 'b>, l: UseLink, base: u32, out: &mut Acc<'b>) -> Result<(), Error> {
        let doc = self.source.doc;
        let index = out.index.len();
        let lang = m.t.bases.get(base as usize).map_or(NONE, |r| r.lang);
        m.roots.push(ShadowRoot { node: l.target, end: l.end, index: index as u32, lang })?;
        let depth = self.elems.len();
        self.ctx = base;
        for k in l.target..l.end {
            self.budget.spend(cost::OP_STEP)?;
            let Some(n) = doc.node(k) else { break };
            let (table, at) = m.t.row(base, k);
            let up = index.saturating_add(n.parent.saturating_sub(l.target) as usize);
            let gone = (k != l.target && out.index.get(up).is_some_and(|x| x & ABSENT != 0))
                || table.range(at).2 != 0
                || !kept_in_use_shadow(n, self.source.input);
            if gone {
                out.index.push(out.specs.len() as u32 | ABSENT)?;
                continue;
            }
            m.count = m.count.saturating_add(1);
            if m.count > m.t.uses.limit {
                return Err(Error::limit(Resource::Instances, m.count, m.t.uses.limit, self.budget.stage()));
            }
            self.leave(n.parent, depth)?;
            let outer = if self.elems.len() > depth { 0 } else { m.outer };
            self.element(k, n, table, at, outer, None, out)?;
        }
        out.index.push(out.specs.len() as u32)?;
        self.leave(NONE, depth)
    }

    /// いま作った写し `root` の中の `use` を見始める（見る `use` がなければ何もしない）。
    fn start(&mut self, m: &mut Making<'_, 'b>, l: UseLink, root: u32, base: u32) -> Result<(), Error> {
        let budget = self.budget;
        let link = m.t.link_from(l.target, budget)?;
        let any = m.t.uses.links.get(link).is_some_and(|x| x.node < l.end);
        // もとの表に影の根があれば、展開を待つ値のない先でも、写しの文脈の行が要る
        if !any || (m.t.uses.base.is_empty() && !m.plan.hot_within(l.target, l.end, budget)?) {
            return Ok(());
        }
        let own = m.t.bases.get(base as usize).is_some_and(|r| r.node == l.target);
        let key = if own { base } else { (m.t.bases.len() as u32).saturating_add(l.target) };
        let depth = self.elems.len() as u32;
        m.dives.push(Dive { root, base, key, next: l.target, end: l.end, link: link as u32, depth, skipped: m.skipped })
    }

    /// 写しの中の `use` の中身を、深い方から作る（積み上げは [`Making::dives`]）。
    fn descend(&mut self, m: &mut Making<'_, 'b>, out: &mut Acc<'b>) -> Result<(), Error> {
        let doc = self.source.doc;
        let budget = self.budget;
        while let Some(&w) = m.dives.last() {
            budget.spend(cost::OP_STEP)?;
            let k = w.next;
            let next = m.t.uses.links.get(w.link as usize).copied().filter(|l| l.node < w.end);
            let (Some(l), Some(n)) = (next, doc.node(k)) else {
                m.dives.pop();
                self.leave(NONE, w.depth as usize)?;
                // 輪として飛ばした先のある写しは、ほかの道では使い回さない（その道では輪でないことがある）
                if m.skipped != w.skipped
                    && let Some(x) = m.last.get_mut(w.key as usize).filter(|x| x.root == w.root)
                {
                    x.root = NONE;
                }
                continue;
            };
            let link = if l.node == k { w.link.saturating_add(1) } else { w.link };
            if let Some(x) = m.dives.last_mut() {
                *x = Dive { next: k.saturating_add(1), link, ..w };
            }
            let gone = m.roots.get(w.root as usize).is_none_or(|r| {
                let at = (r.index as usize).saturating_add(k.saturating_sub(r.node) as usize);
                out.index.get(at).is_none_or(|x| x & ABSENT != 0)
            });
            if gone {
                continue;
            }
            self.leave(n.parent, w.depth as usize)?;
            let (table, at) = m.t.row(w.base, k);
            self.enter(k, table.customs(at), None)?;
            if l.node != k {
                continue;
            }
            let base = m.t.base_of(w.base, k, budget)?;
            let (root, new) = self.content(m, l, base, out)?;
            if root != NONE {
                m.rows.push(UseRoot { ctx: w.root, node: k, root, pad: 0 })?;
            }
            if new {
                self.start(m, l, root, base)?;
            }
        }
        Ok(())
    }
}

/// 影の根を節の順に並べ（[`crate::style::shadow::Sweep`] の前提）、`use` の表の番号を振り直して並べる。`bases` より後ろに足した根が
/// なければそのまま。
fn sorted<'b>(
    roots: MVec<'b, ShadowRoot>,
    mut rows: MVec<'b, UseRoot>,
    bases: usize,
    budget: &'b Budget<'b>,
) -> Result<(MVec<'b, ShadowRoot>, MVec<'b, UseRoot>), Error> {
    if roots.len() == bases {
        return Ok((roots, rows));
    }
    let mut order: MVec<'_, u32> = MVec::with_capacity(budget, roots.len())?;
    for k in 0..roots.len() {
        budget.spend(cost::OP_STEP)?;
        order.push(k as u32)?;
    }
    let node = |k: u32| roots.get(k as usize).map_or(NONE, |r| r.node);
    stable_sort(budget, order.as_mut_slice(), |&a, &b| node(a) < node(b))?;
    let mut out: MVec<'b, ShadowRoot> = MVec::with_capacity(budget, roots.len())?;
    let mut to: MVec<'_, u32> = MVec::with_capacity(budget, roots.len())?;
    to.resize_to(roots.len(), 0)?;
    for (k, &old) in order.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if let Some(&r) = roots.get(old as usize) {
            out.push(r)?;
        }
        if let Some(x) = to.get_mut(old as usize) {
            *x = k as u32;
        }
    }
    let map = |r: u32| to.get(r as usize).copied().unwrap_or(NONE);
    for r in rows.as_mut_slice() {
        budget.spend(cost::OP_STEP)?;
        *r = UseRoot { ctx: map(r.ctx), root: map(r.root), ..*r };
    }
    stable_sort(budget, rows.as_mut_slice(), |a, b| (a.ctx, a.node) < (b.ctx, b.node))?;
    Ok((out, rows))
}
