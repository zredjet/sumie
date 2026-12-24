//! use の中身の影の木の指定の値（ADR-102 (3)・ADR-114 (8)）。
//!
//! use の中身は参照先の部分木を写した影の木で、文書の `<style>` の規則は影の木の中で照らす（参照先は影の根の子：`:first-child`・
//! `:only-child` に当たり、結合子は影の根を越えない。`:root` には当たらない。Chrome と同じ）。読む段は、文脈で照らし方の
//! 変わる規則（結合子か、兄弟の位置か `:root` の擬似クラスを持つもの）があるときだけ、use の参照先ごとに部分木を照らし
//! 直して持つ（[`Shadow`]）。規則の当たり方は変わらず、`@layer` の順だけが効きうるとき（写しの中では層の順を見ない）は、どの
//! 写しでも同じ値なので、外側の参照先だけを根にする（中の参照先は外側の根の表を使う）。参照先の部分木は文書の順に続く節の
//! 範囲なので、参照先ごとに範囲の節の指定の値を持つ。
//!
//! 参照の辺・展開の数・木を作る段の見積もりの重み・要るものは、文書と、節を含む影の木のどれでも（どの文脈の値でも）足りる
//! ように数える（[`Sweep`] で、文書の順に節を含む影の根を引く）。たどる段は use の中身で影の木の値を使う。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{Frozen, MVec, Plain, lower_bound_try};
use crate::style::cascade::Specified;
use crate::xml::NONE;

/// 影の根の鍵：参照先と、use の側から受け継ぐ言語の属性（`XmlDoc::attrs` の番号。なければか、規則の並びが言語を照らさ
/// なければ NONE）。`:lang()` は影の根の主の use の側から受け継ぐ（Chrome と同じ）ので、同じ参照先でも言語ごとに照らす。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ShadowKey {
    pub(crate) node: u32,
    pub(crate) lang: u32,
}

impl Plain for ShadowKey {}

/// 影の根（use の参照先と言語）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShadowRoot {
    /// 参照先の節
    pub(crate) node: u32,
    /// 部分木の終わり（節の番号。含まない）
    pub(crate) end: u32,
    /// `Shadow::index` の中の、この根の始まり（部分木の節の数 ＋ 1 を使う）
    pub(crate) index: u32,
    /// use の側から受け継ぐ言語の属性（[`ShadowKey::lang`]）
    pub(crate) lang: u32,
}

impl Plain for ShadowRoot {}

/// use ごとの、中身の影の根（`ctx` は use のいる文脈：影の根の番号か、文書なら NONE）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UseRoot {
    pub(crate) ctx: u32,
    pub(crate) node: u32,
    pub(crate) root: u32,
    pub(crate) pad: u32,
}

impl Plain for UseRoot {}

/// [`Shadow::index`] の、写しに現れない節（写しで消える要素とその中身。値は空）の印。
pub(crate) const ABSENT: u32 = 1 << 31;

/// 影の木の指定の値（参照先と言語ごと）。
#[derive(Debug)]
pub(crate) struct Shadow {
    /// 鍵（参照先の節・言語）の順（重なりなし）
    pub(crate) roots: Frozen<ShadowRoot>,
    /// 根ごと・節の番号の順、同じ節はプロパティの番号の順
    pub(crate) specs: Frozen<Specified>,
    /// 節ごとの `specs` の始まり（根ごとに部分木の節の数 ＋ 1）。写しに現れない節は [`ABSENT`] を足して持つ
    pub(crate) index: Frozen<u32>,
    /// use ごとの中身の影の根（文脈・use の節の順）
    pub(crate) uses: Frozen<UseRoot>,
    /// カスタムプロパティの値ごとの写し（`style::subst::copies`）があるか：同じ値の指定が、写しの数だけ並ぶ
    pub(crate) copied: bool,
}

impl Shadow {
    /// 影の木を持たない。
    pub(crate) fn empty(budget: &Budget<'_>) -> Shadow {
        let budget = budget_ref(budget);
        Shadow {
            roots: MVec::new(budget).freeze(),
            specs: MVec::new(budget).freeze(),
            index: MVec::new(budget).freeze(),
            uses: MVec::new(budget).freeze(),
            copied: false,
        }
    }

    pub(crate) fn bytes(&self) -> u64 {
        [self.roots.bytes(), self.specs.bytes(), self.index.bytes(), self.uses.bytes()]
            .iter()
            .fold(0u64, |a, &b| a.saturating_add(b))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// 文脈 `ctx`（影の根の番号か、文書なら NONE）にいる use `node` の中身の影の根（なければ NONE。2 分で探して払う：
    /// 木を作る段の見積もりは use ごとに `cost::search(uses の数)` を数える）。
    pub(crate) fn use_root(&self, ctx: u32, node: u32, budget: &Budget<'_>) -> Result<u32, Error> {
        let uses = self.uses.as_slice();
        if uses.is_empty() {
            return Ok(NONE);
        }
        let k = lower_bound_try(budget, uses, |u| Ok((u.ctx, u.node) < (ctx, node)))?;
        Ok(match uses.get(k) {
            Some(u) if u.ctx == ctx && u.node == node => u.root,
            _ => NONE,
        })
    }

    /// 影の根 `root` の中の節 `node` の指定の値（`node` が部分木の外か、`root` が NONE なら None）。
    pub(crate) fn of(&self, root: u32, node: u32) -> Option<&[Specified]> {
        let at = self.at(root, node)?;
        let ix = self.index.as_slice();
        let a = (*ix.get(at)? & !ABSENT) as usize;
        let b = (*ix.get(at.saturating_add(1))? & !ABSENT) as usize;
        self.specs.as_slice().get(a..b)
    }

    /// 節 `node` が影の根 `root` の写しに現れないか（値の空は「書いていない」でなく「ない」：参照の辺も隠れる印も、この文脈では
    /// 見ない）。
    pub(crate) fn absent(&self, root: u32, node: u32) -> bool {
        self.at(root, node).and_then(|at| self.index.as_slice().get(at)).is_some_and(|x| x & ABSENT != 0)
    }

    /// 節を含む影の根 1 つを見る手間を払う（回る前に呼ぶ）。払うのは写しのある文書だけで、ほかの文書の見積もりには入れて
    /// いない。1 つの節を含む根は深さの上限（1,024）まであるので、払わない分だけ中止の印を早く見る。
    pub(crate) fn pay_context(&self, budget: &Budget<'_>) -> Result<(), Error> {
        let paid = if self.copied { cost::OP_STEP } else { 0 };
        budget.spend(paid)?;
        budget.unpaid(cost::CONTEXT_LOOK.saturating_sub(paid))
    }

    /// 影の根 `root` の中の節 `node` の、`index` の中の位置。
    fn at(&self, root: u32, node: u32) -> Option<usize> {
        let r = self.roots.as_slice().get(root as usize)?;
        if node < r.node || node >= r.end {
            return None;
        }
        Some((r.index as usize).saturating_add(node.saturating_sub(r.node) as usize))
    }
}

/// 文書の順に節を見ながら、その節を含む影の根（参照先が祖先か自分のもの。外から内の順）を引く。
pub(crate) struct Sweep<'b> {
    active: MVec<'b, u32>,
    /// 次に入る影の根
    next: usize,
}

impl<'b> Sweep<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Sweep<'b> {
        Sweep { active: MVec::new(budget), next: 0 }
    }

    /// 節 `i` に進む（節は文書の順に、飛ばさずに渡す）。出た根と入った根ごとに払う。[`Sweep::active`] を回る輪は、根ごとに
    /// [`Shadow::pay_context`] で払う。
    pub(crate) fn advance(&mut self, shadow: &Shadow, i: u32) -> Result<(), Error> {
        let roots = shadow.roots.as_slice();
        let budget = self.active.budget();
        while let Some(&k) = self.active.last() {
            if roots.get(k as usize).is_some_and(|r| r.end > i) {
                break;
            }
            budget.spend(cost::OP_STEP)?;
            self.active.pop();
        }
        while let Some(r) = roots.get(self.next) {
            if r.node > i {
                break;
            }
            budget.spend(cost::OP_STEP)?;
            if r.node == i {
                self.active.push(self.next as u32)?;
            }
            self.next = self.next.saturating_add(1);
        }
        Ok(())
    }

    /// 今の節を含む影の根（外から内の順）。
    pub(crate) fn active(&self) -> &[u32] {
        self.active.as_slice()
    }
}

/// 参照先 `t` の部分木の終わり（文書の順で部分木のあとの最初の節。なければ節の数）。祖先の段ごとに払う。
pub(crate) fn subtree_end(doc: &crate::xml::XmlDoc, t: u32, budget: &Budget<'_>) -> Result<u32, Error> {
    let mut x = t;
    while x != NONE {
        budget.spend(cost::OP_STEP)?;
        let Some(n) = doc.node(x) else { break };
        if n.next_sibling != NONE {
            return Ok(n.next_sibling);
        }
        x = n.parent;
    }
    Ok(doc.nodes.len() as u32)
}

/// 節 `start` から祖先へ `stop`（含む。NONE なら根まで）までで最初に書いた言語の属性（要素ごとに `xml:lang`、なければ
/// SVG の要素の名前空間のない `lang`。照合の言語と同じ決め方）。なければ `fallback`。祖先と属性ごとに払う。
pub(crate) fn lang_attr(
    doc: &crate::xml::XmlDoc,
    input: &[u8],
    start: u32,
    stop: u32,
    fallback: u32,
    budget: &Budget<'_>,
) -> Result<u32, Error> {
    let mut x = start;
    while x != NONE {
        budget.spend(cost::OP_STEP)?;
        let Some(n) = doc.node(x) else { break };
        let mut plain = NONE;
        for k in n.attrs.start..n.attrs.end {
            budget.spend(cost::OP_STEP)?;
            let Some(a) = doc.attrs.as_slice().get(k as usize) else { break };
            match (a.ns, a.local.of(input)) {
                (crate::xml::NS_XML, b"lang") => return Ok(k),
                (crate::xml::NS_NONE, b"lang") if plain == NONE && n.ns == crate::xml::NS_SVG => plain = k,
                _ => {}
            }
        }
        if plain != NONE {
            return Ok(plain);
        }
        if x == stop {
            break;
        }
        x = n.parent;
    }
    Ok(fallback)
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}
