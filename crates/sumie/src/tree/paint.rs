//! グラデーションの塗り（M3 の C3。ADR-114 (1)(2)・ADR-142）。
//!
//! グラデーションの要素と stop は、文書の位置で 1 度ずつたどって表に集める（`doc::walk` の `MODE_GRADIENT`。使える置き場所
//! だけ：Chrome と同じ）。図形の塗りが指すグラデーションは、たどり終えてから href の鎖をたどって解く（属性は鎖の先の値を
//! 受け継ぎ、線形・放射に固有の属性は同じ種類の要素からだけ。stop は鎖で最初に stop を持つもの。鎖は覚えつきで 1 度ずつ）。
//! userSpaceOnUse の % と em は、属性を書いたグラデーションの要素の表示の領域と文字の大きさで解く（Chrome と同じ）。

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::Kind as Tk;
use crate::doc::Document;
use crate::doc::walk::WalkItem;
use crate::error::Error;
use crate::geom::{Rect, Transform};
use crate::mem::{MVec, Plain, lower_bound_try, stable_sort};
use crate::style::computed::{Axis, Base, resolve};
use crate::tree::{
    GRAD_LINEAR, GRAD_RADIAL, GRAD_RADIAL_EDGE, HAS_FILL, HAS_STROKE, PaintRec, PathNode, SPREAD_PAD, SPREAD_REFLECT,
    SPREAD_REPEAT, StopRec,
};
use crate::values::Values;
use crate::xml::lex::Span;
use crate::xml::{NONE, NS_NONE};

/// 集めたグラデーションの要素（文書の順。節の番号で引く）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct GradRec {
    /// 要素の変形（`gradientTransform` か CSS の `transform`。`has_transform` が 0 なら書いていない）
    pub(crate) transform: Transform,
    /// 幾何の属性（線形 x1・y1・x2・y2、放射 cx・cy・r・fx・fy・fr）の、userSpaceOnUse と objectBoundingBox での値
    pub(crate) user: [f64; 6],
    pub(crate) obb: [f64; 6],
    /// 要素の表示の領域（userSpaceOnUse の % の既定の値の基準）
    pub(crate) vp: [f64; 2],
    pub(crate) node: u32,
    /// href の行き先（グラデーションの節。なければ NONE）
    pub(crate) href: u32,
    /// stop の範囲（[`crate::tree::Tree::stops`] の始めと数。集め終えて並べたあと）
    pub(crate) stops: [u32; 2],
    /// 書いた幾何の属性のビット
    pub(crate) set: u8,
    /// [`GRAD_LINEAR`]・[`GRAD_RADIAL`]
    pub(crate) kind: u8,
    /// 0 書いていない・1 userSpaceOnUse・2 objectBoundingBox
    pub(crate) units: u8,
    /// 0 書いていない・ほかは [`SPREAD_PAD`] ＋ 1 など
    pub(crate) spread: u8,
    pub(crate) linear_rgb: u8,
    pub(crate) has_transform: u8,
    /// href の辺が輪として取り除かれた（Chrome は鎖をたどり始めた所から同じ要素に戻るまでを使う。まだ描かない。ADR-142）
    pub(crate) cut: u8,
    pub(crate) pad: u8,
}

impl Plain for GradRec {}

/// 集めた stop（並べる前。グラデーションの番号と、文書の順）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct GStop {
    pub(crate) grad: u32,
    pub(crate) pad: u32,
    pub(crate) offset: f64,
    pub(crate) color: [f64; 4],
}

impl Plain for GStop {}

/// 木の終わりに解く塗り（節の番号・塗りか線か・指すグラデーションの節・代わりの色・節の座標の箱）。塗りの不透明度は節の
/// α（fill-opacity か stroke-opacity に、木を作る段が畳んだ opacity を掛けたもの。線の α の倍率は計画が掛ける）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pending {
    pub(crate) bbox: Rect,
    /// 代わりの色（乗算しない。不透明度を掛ける前。`has_fallback` が 0 ならない）
    pub(crate) fallback: [f64; 4],
    pub(crate) node: u32,
    pub(crate) target: u32,
    /// 0 塗り・1 線
    pub(crate) side: u8,
    pub(crate) has_fallback: u8,
    pub(crate) pad: [u8; 6],
}

impl Plain for Pending {}

/// 線形・放射の幾何の属性の名前（[`GradRec::user`] の順）。
const LINEAR_ATTRS: [(&[u8], Axis); 4] = [(b"x1", Axis::X), (b"y1", Axis::Y), (b"x2", Axis::X), (b"y2", Axis::Y)];
const RADIAL_ATTRS: [(&[u8], Axis); 6] =
    [(b"cx", Axis::X), (b"cy", Axis::Y), (b"r", Axis::Diag), (b"fx", Axis::X), (b"fy", Axis::Y), (b"fr", Axis::Diag)];

/// グラデーションの要素を集める（`base` は要素の文脈。表は文書の順）。
#[inline(never)]
pub(crate) fn gradient_root(
    d: &Document<'_>,
    item: &WalkItem,
    base: &Base,
    grads: &mut MVec<'_, GradRec>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Some(n) = d.xml.node(item.node) else { return Ok(()) };
    let local = n.local.of(d.input);
    let kind = if local == b"radialGradient" { GRAD_RADIAL } else { GRAD_LINEAR };
    let c = &item.computed;
    let attr = |name: &[u8]| d.xml.attr(d.input, n, NS_NONE, name, budget);
    let units = match attr(b"gradientUnits")? {
        Some(b"userSpaceOnUse") => 1,
        Some(b"objectBoundingBox") => 2,
        _ => 0,
    };
    let spread = match attr(b"spreadMethod")? {
        Some(b"pad") => SPREAD_PAD.saturating_add(1),
        Some(b"reflect") => SPREAD_REFLECT.saturating_add(1),
        Some(b"repeat") => SPREAD_REPEAT.saturating_add(1),
        _ => 0,
    };
    let unit_base = Base { viewport: Some((1.0, 1.0)), ..*base };
    let names: &[(&[u8], Axis)] = if kind == GRAD_RADIAL { &RADIAL_ATTRS } else { &LINEAR_ATTRS };
    let (mut user, mut obb, mut set) = ([0.0f64; 6], [0.0f64; 6], 0u8);
    for (k, &(name, axis)) in names.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let Some(v) = attr(name)? else { continue };
        let mut vals = Values::new(v, Span::new(0, v.len()), budget);
        let Some(l) = vals.length(true)? else { continue };
        if !vals.at_end()? {
            continue;
        }
        let (Some(u), Some(o)) = (
            resolve(l, c.font_size, c.line_height, base, axis),
            resolve(l, c.font_size, c.line_height, &unit_base, axis),
        ) else {
            continue;
        };
        if let (Some(a), Some(b)) = (user.get_mut(k), obb.get_mut(k)) {
            (*a, *b) = (u, o);
            set |= 1u8.checked_shl(k as u32).unwrap_or(0);
        }
    }
    // href（行き先がグラデーションの要素で、輪として取り除いていない辺。href が xlink:href に勝つのは参照の辺の段が決める）
    let (mut href, mut cut) = (NONE, 0u8);
    for e in d.refs.of(item.node) {
        budget.spend(cost::OP_STEP)?;
        if e.kind == crate::doc::refs::EDGE_HREF
            && d.xml.node(e.target).is_some_and(|x| {
                x.ns == crate::xml::NS_SVG && matches!(x.local.of(d.input), b"linearGradient" | b"radialGradient")
            })
        {
            if e.removed == 0 {
                href = e.target;
            } else {
                cut = 1;
            }
            break;
        }
    }
    // 変形を書いたか（gradientTransform 属性か CSS の transform。none も。href の鎖で受け継ぐかを決める）
    let transform_id = crate::style::props::lookup(b"transform", false);
    let mut has_transform = 0u8;
    for s in d.styles.of(item.node) {
        budget.spend(cost::OP_STEP)?;
        if Some(s.prop) == transform_id {
            has_transform = 1;
        }
    }
    let (w, h) = base.viewport.unwrap_or((0.0, 0.0));
    grads.push(GradRec {
        transform: c.transform,
        user,
        obb,
        vp: [w, h],
        node: item.node,
        href,
        stops: [0, 0],
        set,
        kind,
        units,
        spread,
        linear_rgb: c.line.interp_linear,
        has_transform,
        cut,
        pad: 0,
    })
}

/// グラデーションの直下の stop を集める（offset は数か %。読めなければ 0。0〜1 に切る。色は stop の color で解く
/// currentColor と、stop-opacity を掛けた α）。
#[inline(never)]
pub(crate) fn gradient_stop(
    d: &Document<'_>,
    item: &WalkItem,
    grads: &[GradRec],
    gstops: &mut MVec<'_, GStop>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Some(g) = find(grads, item.parent, budget)? else { return Ok(()) };
    let Some(n) = d.xml.node(item.node) else { return Ok(()) };
    let mut offset = 0.0f64;
    if let Some(v) = d.xml.attr(d.input, n, NS_NONE, b"offset", budget)? {
        let mut vals = Values::new(v, Span::new(0, v.len()), budget);
        let t = vals.next()?;
        let x = match t.kind {
            Tk::Number if t.finite => Some(t.value),
            Tk::Percentage if t.finite => Some(t.value / 100.0),
            _ => None,
        };
        if let Some(x) = x
            && vals.at_end()?
        {
            offset = crate::math::clamp(x, 0.0, 1.0);
        }
    }
    let (col, opacity) = stop_values(d, item.node, item.parent, item.computed.color, budget)?;
    let a = f64::from(col.a) * opacity;
    gstops.push(GStop { grad: g, pad: 0, offset, color: [f64::from(col.r), f64::from(col.g), f64::from(col.b), a] })
}

/// stop の `stop-color` と `stop-opacity`（受け継がない。`inherit` は親（グラデーションの要素）の指定の値で、それも全体の言葉
/// なら初期の値。`currentColor` は stop の `color` で解く。指定の値から直に求める：stop の欄を計算した値に持たない）。
fn stop_values(
    d: &Document<'_>,
    node: u32,
    parent: u32,
    color: crate::values::Color,
    budget: &Budget<'_>,
) -> Result<(crate::values::Color, f64), Error> {
    use crate::style::cascade::{WIDE_INHERIT, WIDE_NONE};
    let bufs =
        crate::style::computed::Bufs { input: d.input, store: d.xml.store.as_slice(), sheet: d.sheet.text.as_slice() };
    let ids = [crate::style::props::lookup(b"stop-color", false), crate::style::props::lookup(b"stop-opacity", false)];
    let find = |n: u32, k: usize| -> Result<Option<crate::style::cascade::Specified>, Error> {
        let id = ids.get(k).copied().flatten();
        for s in d.styles.of(n) {
            budget.spend(cost::OP_STEP)?;
            if Some(s.prop) == id {
                return Ok(Some(*s));
            }
        }
        Ok(None)
    };
    let value = |k: usize| -> Result<Option<crate::style::cascade::Specified>, Error> {
        Ok(match find(node, k)? {
            Some(s) if s.wide == WIDE_INHERIT => find(parent, k)?.filter(|p| p.wide == WIDE_NONE),
            other => other.filter(|s| s.wide == WIDE_NONE),
        })
    };
    let mut col = crate::values::Color::BLACK;
    if let Some(s) = value(0)? {
        match Values::new(bufs.of(s.src), s.value, budget).color()? {
            Some(crate::values::ColorValue::Color(c)) => col = c,
            Some(crate::values::ColorValue::CurrentColor) => col = color,
            None => {}
        }
    }
    let mut opacity = 1.0f64;
    if let Some(s) = value(1)? {
        let t = Values::new(bufs.of(s.src), s.value, budget).next()?;
        match t.kind {
            Tk::Number if t.finite => opacity = crate::math::clamp(t.value, 0.0, 1.0),
            Tk::Percentage if t.finite => opacity = crate::math::clamp(t.value / 100.0, 0.0, 1.0),
            _ => {}
        }
    }
    Ok((col, opacity))
}

/// 節の番号 `node` のグラデーションの表の番号。
fn find(grads: &[GradRec], node: u32, budget: &Budget<'_>) -> Result<Option<u32>, Error> {
    let i = lower_bound_try(budget, grads, |g| Ok(g.node < node))?;
    Ok(grads.get(i).filter(|g| g.node == node).and_then(|_| u32::try_from(i).ok()))
}

/// 鎖で受け継いだ属性（[`resolve_paints`] の覚え）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Resolved {
    transform: Transform,
    lin_user: [f64; 4],
    lin_obb: [f64; 4],
    rad_user: [f64; 6],
    rad_obb: [f64; 6],
    stops: [u32; 2],
    lin_set: u8,
    rad_set: u8,
    units: u8,
    spread: u8,
    has_transform: u8,
    has_stops: u8,
    done: u8,
    /// 鎖に輪で取り除いた href がある（[`GradRec::cut`]）
    cut: u8,
    /// 平均の色を求めた（[`average`]。塗りが指したグラデーションごとに 1 度）
    avg_done: u8,
    avg: [f64; 4],
}

impl Plain for Resolved {}

/// [`Resolved`] の大きさ（見積もりの数と照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) const RESOLVED_SIZE: usize = size_of::<Resolved>();

impl Resolved {
    const EMPTY: Resolved = Resolved {
        transform: Transform::IDENTITY,
        lin_user: [0.0; 4],
        lin_obb: [0.0; 4],
        rad_user: [0.0; 6],
        rad_obb: [0.0; 6],
        stops: [0, 0],
        lin_set: 0,
        rad_set: 0,
        units: 0,
        spread: 0,
        has_transform: 0,
        has_stops: 0,
        done: 0,
        cut: 0,
        avg_done: 0,
        avg: [0.0; 4],
    };

    /// 自分の属性（書いたもの）を、鎖の先で受け継いだ `parent` の上に重ねる。
    fn merge(g: &GradRec, parent: &Resolved) -> Resolved {
        let mut r = *parent;
        let pick = |own: &[f64; 6], set: u8, dst: &mut [f64], bits: &mut u8| {
            for (k, d) in dst.iter_mut().enumerate() {
                let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
                if set & bit != 0 {
                    *d = own.get(k).copied().unwrap_or(0.0);
                    *bits |= bit;
                }
            }
        };
        if g.kind == GRAD_LINEAR {
            pick(&g.user, g.set, &mut r.lin_user, &mut r.lin_set);
            let mut bits = r.lin_set;
            pick(&g.obb, g.set, &mut r.lin_obb, &mut bits);
        } else {
            pick(&g.user, g.set, &mut r.rad_user, &mut r.rad_set);
            let mut bits = r.rad_set;
            pick(&g.obb, g.set, &mut r.rad_obb, &mut bits);
        }
        if g.units != 0 {
            r.units = g.units;
        }
        if g.spread != 0 {
            r.spread = g.spread;
        }
        if g.has_transform != 0 {
            (r.transform, r.has_transform) = (g.transform, 1);
        }
        if g.stops[1] > 0 {
            (r.stops, r.has_stops) = (g.stops, 1);
        }
        r.done = 1;
        r.cut |= g.cut;
        (r.avg_done, r.avg) = (0, [0.0; 4]);
        r
    }
}

/// 集めた stop を並べて木の stop の表にし、塗りを解く（[`finish_stops`]・[`resolve_paints`]。木を作る段の積み上げの枠を
/// 小さくするため分ける）。
#[inline(never)]
#[allow(clippy::type_complexity, reason = "塗りと stop の表")]
pub(crate) fn finish<'b>(
    nodes: &mut MVec<'_, PathNode>,
    grads: &mut MVec<'_, GradRec>,
    mut gstops: MVec<'_, GStop>,
    pending: MVec<'_, Pending>,
    budget: &'b Budget<'b>,
) -> Result<(MVec<'b, PaintRec>, MVec<'b, StopRec>), Error> {
    let mut stops: MVec<'b, StopRec> = MVec::with_capacity(budget, gstops.len())?;
    finish_stops(grads.as_mut_slice(), &mut gstops, &mut stops, budget)?;
    drop(gstops);
    let mut paints: MVec<'b, PaintRec> = MVec::with_capacity(budget, pending.len())?;
    resolve_paints(nodes.as_mut_slice(), pending.as_slice(), grads.as_slice(), stops.as_slice(), &mut paints, budget)?;
    Ok((paints, stops))
}

/// 集めた stop を並べて木の stop の表にする（グラデーションごとに文書の順。offset は前より小さければ前の値にし、同じ
/// offset の並びは端の 2 つに畳む。ADR-113 (10)）。
pub(crate) fn finish_stops(
    grads: &mut [GradRec],
    gstops: &mut MVec<'_, GStop>,
    stops: &mut MVec<'_, StopRec>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    stable_sort(budget, gstops.as_mut_slice(), |a, b| a.grad < b.grad)?;
    let all = gstops.as_slice();
    let mut i = 0usize;
    while let Some(first) = all.get(i) {
        let g = first.grad;
        let start = u32::try_from(stops.len()).map_err(|_| budget.too_large())?;
        let mut last = 0.0f64;
        while let Some(s) = all.get(i).filter(|s| s.grad == g) {
            budget.spend(cost::OP_STEP)?;
            let o = if s.offset < last { last } else { s.offset };
            last = o;
            // 同じ offset の 3 つ目からは、並びの真ん中を最後の値で置き換える（端の 2 つだけを残す）
            let n = stops.len();
            let k = usize::try_from(start).unwrap_or(n);
            let len = n.saturating_sub(k);
            let same_run = len >= 2
                && stops.as_slice().get(n.saturating_sub(1)).is_some_and(|p| p.offset == o)
                && stops.as_slice().get(n.saturating_sub(2)).is_some_and(|p| p.offset == o);
            let rec = StopRec { offset: o, color: s.color };
            if same_run {
                if let Some(p) = stops.as_mut_slice().get_mut(n.saturating_sub(1)) {
                    *p = rec;
                }
            } else {
                stops.push(rec)?;
            }
            i = i.saturating_add(1);
        }
        let count = u32::try_from(stops.len()).map_err(|_| budget.too_large())?.saturating_sub(start);
        if let Some(r) = grads.get_mut(g as usize) {
            r.stops = [start, count];
        }
    }
    Ok(())
}

/// 図形の塗りが指すグラデーションを解いて、塗りの表（[`PaintRec`]）にする（使えないグラデーションは代わりの色か塗らない、
/// stop のないものは塗らない、退化した形は単色。ADR-114 (1)）。
pub(crate) fn resolve_paints(
    nodes: &mut [PathNode],
    pending: &[Pending],
    grads: &[GradRec],
    stops: &[StopRec],
    paints: &mut MVec<'_, PaintRec>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let mut res: MVec<'_, Resolved> = MVec::with_capacity(budget, grads.len())?;
    res.resize_to(grads.len(), Resolved::EMPTY)?;
    let mut chain: MVec<'_, u32> = MVec::new(budget);
    for p in pending {
        budget.spend(cost::OP_STEP)?;
        let Some(node) = nodes.get_mut(p.node as usize) else { continue };
        let side = usize::from(p.side);
        let flag = if p.side == 0 { HAS_FILL } else { HAS_STROKE };
        let paint = match find(grads, p.target, budget)? {
            Some(gi) => {
                resolve_chain(gi, grads, res.as_mut_slice(), &mut chain, budget)?;
                // href の鎖の輪はまだ描かない（黙って違う絵にしない。G。ADR-142）
                if res.as_slice().get(gi as usize).is_some_and(|r| r.cut != 0) {
                    return Err(Error::Unsupported(crate::error::Unsupported {
                        feature: crate::error::Feature::NotYet(crate::error::Later::Gradient),
                        position: None,
                    }));
                }
                match (grads.get(gi as usize), res.as_mut_slice().get_mut(gi as usize)) {
                    (Some(g), Some(r)) => paint_of(g, r, p, stops, budget)?,
                    _ => Use::None,
                }
            }
            // 使えない置き場所のグラデーション（グラデーション自身が display: none など）は参照先がないのと同じ
            None => Use::Fallback,
        };
        let dst = if p.side == 0 { &mut node.fill } else { &mut node.stroke };
        let opacity = dst[3];
        let with = |c: [f64; 4]| [c[0], c[1], c[2], c[3] * opacity];
        let color = match paint {
            Use::Fallback if p.has_fallback != 0 => Some(with(p.fallback)),
            Use::Fallback | Use::None => None,
            Use::Solid(c) => Some(with(c)),
            Use::Paint(rec) => {
                let at = u32::try_from(paints.len()).map_err(|_| budget.too_large())?;
                paints.push(rec)?;
                if let Some(x) = node.paints.get_mut(side) {
                    *x = at;
                }
                Some([0.0, 0.0, 0.0, opacity])
            }
        };
        match color {
            Some(c) => *dst = c,
            None => {
                *dst = [0.0; 4];
                node.flags &= !flag;
            }
        }
    }
    Ok(())
}

/// 解いた塗り。
enum Use {
    /// 塗らない（stop がない・逆にできない変形で代わりの色もない）
    None,
    /// 代わりの色（なければ塗らない）
    Fallback,
    /// 単色（退化した形。乗算しない色。不透明度を掛ける前）
    Solid([f64; 4]),
    Paint(PaintRec),
}

/// 鎖をたどって `gi` の属性を解く（覚えがあればそこまで。明示の積み上げ）。
fn resolve_chain(
    gi: u32,
    grads: &[GradRec],
    res: &mut [Resolved],
    chain: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if res.get(gi as usize).is_some_and(|r| r.done != 0) {
        return Ok(());
    }
    chain.clear();
    let mut cur = gi;
    loop {
        budget.spend(cost::OP_STEP)?;
        chain.push(cur)?;
        let Some(g) = grads.get(cur as usize) else { break };
        let Some(next) = (if g.href == NONE { None } else { find(grads, g.href, budget)? }) else { break };
        // 輪（参照の辺の段が取り除くが、念のため鎖の長さで止める）と、覚えのある所
        if chain.len() > grads.len() || res.get(next as usize).is_some_and(|r| r.done != 0) {
            if res.get(next as usize).is_some_and(|r| r.done != 0) {
                chain.push(next)?;
            }
            break;
        }
        cur = next;
    }
    // 鎖の先から重ねる
    let ch = chain.as_slice();
    let mut k = ch.len();
    while let Some(j) = k.checked_sub(1) {
        k = j;
        budget.spend(cost::OP_STEP)?;
        let Some(&idx) = ch.get(j) else { continue };
        if res.get(idx as usize).is_some_and(|r| r.done != 0) {
            continue;
        }
        let parent = ch.get(j.saturating_add(1)).and_then(|&p| res.get(p as usize)).copied().unwrap_or(Resolved::EMPTY);
        let parent = if parent.done != 0 { parent } else { Resolved::EMPTY };
        let Some(g) = grads.get(idx as usize) else { continue };
        let merged = Resolved::merge(g, &parent);
        if let Some(r) = res.get_mut(idx as usize) {
            *r = merged;
        }
    }
    Ok(())
}

/// 解いた属性から塗りを作る（`g` は塗りが指したグラデーション：種類・既定の値の基準・補間の空間）。
fn paint_of(g: &GradRec, r: &mut Resolved, p: &Pending, stops: &[StopRec], budget: &Budget<'_>) -> Result<Use, Error> {
    if r.has_stops == 0 || r.stops[1] == 0 {
        return Ok(Use::None);
    }
    let range = (r.stops[0] as usize)..(r.stops[0] as usize).saturating_add(r.stops[1] as usize);
    let st = stops.get(range).unwrap_or(&[]);
    let obb = r.units != 1;
    let (w, h) = (g.vp[0], g.vp[1]);
    let pick = |vals: &[f64], set: u8, k: usize, default: f64| -> f64 {
        if set & 1u8.checked_shl(k as u32).unwrap_or(0) != 0 {
            vals.get(k).copied().unwrap_or(default)
        } else {
            default
        }
    };
    let spread = r.spread.saturating_sub(1).min(SPREAD_REPEAT);
    // 1 つの stop は単色
    let solid = Use::Solid;
    let (kind, geom) = if g.kind == GRAD_LINEAR {
        let (vals, set) = if obb { (&r.lin_obb, r.lin_set) } else { (&r.lin_user, r.lin_set) };
        let def = if obb { [0.0, 0.0, 1.0, 0.0] } else { [0.0, 0.0, w, 0.0] };
        let v: [f64; 4] = core::array::from_fn(|k| pick(vals, set, k, def.get(k).copied().unwrap_or(0.0)));
        (GRAD_LINEAR, [v[0], v[1], v[2], v[3], 0.0, 0.0])
    } else {
        let (vals, set) = if obb { (&r.rad_obb, r.rad_set) } else { (&r.rad_user, r.rad_set) };
        let diag = ((w * w + h * h) / 2.0).sqrt();
        let (cx, cy, rr) = if obb { (0.5, 0.5, 0.5) } else { (w / 2.0, h / 2.0, diag / 2.0) };
        let cx = pick(vals, set, 0, cx);
        let cy = pick(vals, set, 1, cy);
        let rr = pick(vals, set, 2, rr);
        let fx = pick(vals, set, 3, cx);
        let fy = pick(vals, set, 4, cy);
        let fr = pick(vals, set, 5, 0.0);
        // 負の半径は 0（Chrome と同じ）
        let rr = if rr > 0.0 { rr } else { 0.0 };
        let fr = if fr > 0.0 { fr } else { 0.0 };
        (GRAD_RADIAL, [cx, cy, rr, fx, fy, fr])
    };
    if !geom.iter().all(|v| v.is_finite()) {
        return Ok(Use::None);
    }
    // 変形（逆にできなければ代わりの色）と、objectBoundingBox の箱（幅か高さが 0 なら代わりの色）
    let gt = if r.has_transform != 0 { r.transform } else { Transform::IDENTITY };
    if gt.invert().is_none() {
        return Ok(Use::Fallback);
    }
    let to_node = if obb {
        let b = p.bbox;
        let (bw, bh) = (b.x1 - b.x0, b.y1 - b.y0);
        if !(bw > 0.0 && bh > 0.0 && bw.is_finite() && bh.is_finite()) {
            return Ok(Use::Fallback);
        }
        Transform { a: bw, b: 0.0, c: 0.0, d: bh, e: b.x0, f: b.y0 }.then(&gt)
    } else {
        gt
    };
    if to_node.invert().is_none() {
        return Ok(Use::Fallback);
    }
    if st.len() == 1 {
        return Ok(st.first().map_or(Use::None, |s| solid(s.color)));
    }
    // 退化した形：pad は最後の stop、repeat・reflect は stop の平均の色（ADR-114 (1)）
    let degenerate = if kind == GRAD_LINEAR { geom[0] == geom[2] && geom[1] == geom[3] } else { geom[2] == 0.0 };
    if degenerate {
        let c = if spread == SPREAD_PAD {
            st.last().map_or([0.0; 4], |s| s.color)
        } else {
            if r.avg_done == 0 {
                budget.spend(
                    (st.len() as u64).saturating_mul(cost::OP_STEP.saturating_add(cost::POW.saturating_mul(4))),
                )?;
                (r.avg, r.avg_done) = (average(st, g.linear_rgb != 0), 1);
            }
            r.avg
        };
        return Ok(solid(c));
    }
    // 同じ中心で fr = r は円の内が最初・外が最後の stop
    let kind = if kind == GRAD_RADIAL && geom[3] == geom[0] && geom[4] == geom[1] && geom[5] == geom[2] {
        GRAD_RADIAL_EDGE
    } else {
        kind
    };
    Ok(Use::Paint(PaintRec { to_node, geom, stops: r.stops, kind, spread, linear_rgb: g.linear_rgb, pad: [0; 5] }))
}

/// stop の色の平均（0〜1 の積分。区間は端の色の真ん中。`linear` なら linearRGB で平均して sRGB に戻す）。
fn average(st: &[StopRec], linear: bool) -> [f64; 4] {
    let conv = |c: [f64; 4]| -> [f64; 4] {
        if linear { [to_linear(c[0]), to_linear(c[1]), to_linear(c[2]), c[3]] } else { c }
    };
    let (Some(first), Some(last)) = (st.first(), st.last()) else { return [0.0; 4] };
    let mut acc = [0.0f64; 4];
    let mut add = |c: [f64; 4], w: f64| {
        for (a, v) in acc.iter_mut().zip(c) {
            *a += v * w;
        }
    };
    add(conv(first.color), first.offset);
    for k in 1..st.len() {
        let (Some(a), Some(b)) = (st.get(k.saturating_sub(1)), st.get(k)) else { continue };
        let w = b.offset - a.offset;
        let (ca, cb) = (conv(a.color), conv(b.color));
        let mut mid = [0.0f64; 4];
        for ((m, x), y) in mid.iter_mut().zip(ca).zip(cb) {
            *m = (x + y) / 2.0;
        }
        add(mid, w);
    }
    add(conv(last.color), 1.0 - last.offset);
    if linear { [to_srgb(acc[0]), to_srgb(acc[1]), to_srgb(acc[2]), acc[3]] } else { acc }
}

/// sRGB の 0〜255 の成分を linearRGB の 0〜1 に。
pub(crate) fn to_linear(v: f64) -> f64 {
    let v = v / 255.0;
    if v <= 0.04045 { v / 12.92 } else { crate::math::pow((v + 0.055) / 1.055, 2.4) }
}

/// linearRGB の 0〜1 を sRGB の 0〜255 の成分に。
pub(crate) fn to_srgb(v: f64) -> f64 {
    let s = if v <= 0.0031308 { v * 12.92 } else { 1.055 * crate::math::pow(v, 1.0 / 2.4) - 0.055 };
    s * 255.0
}

#[cfg(test)]
mod tests;
