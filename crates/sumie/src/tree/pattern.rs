//! pattern の塗り（M3 の C4。ADR-114 (3)・ADR-148）。
//!
//! pattern の要素は、参照された鎖のものを文書の位置で 1 度ずつたどって表に集め、中身を型紙（[`crate::tree::TEMPLATE_PATTERN`]。
//! 中身の座標系で 1 度だけ）に作る。使える置き場所はグラデーションと同じ（Chrome と同じ）。図形の塗りが指す pattern は、
//! たどり終えてから href の鎖をたどって解く：x・y・width・height・patternUnits・patternContentUnits・変形・viewBox・
//! preserveAspectRatio は鎖の先の値を受け継ぎ、中身は鎖で最初に要素の子（名前空間を問わない）を持つもの。属性は書いてあれば
//! 壊れた値でも書いたもの（既定の値）にし、壊れた viewBox だけは書いていないものにする。長さは鎖の頭（塗りが指した pattern）の
//! 表示の領域と文字の大きさで解く（Chrome と同じ。C4 の照らし）。

use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::walk::WalkItem;
use crate::error::Error;
use crate::geom::{Rect, Transform};
use crate::mem::{MVec, Plain, lower_bound_try};
use crate::style::computed::{Axis, Base, Metric, resolve, upright};
use crate::tree::paint::{server_base, solve_lens};
use crate::tree::{GRAD_PATTERN, PaintRec, SPREAD_PAD};
use crate::values::{Align, Aspect, Length, Unit, ViewBox};
use crate::xml::lex::Span;
use crate::xml::{KIND_ELEMENT, NONE, NS_NONE};

/// 長さ 0。
const ZERO: Length = Length { value: 0.0, unit: Unit::None, pad: [0; 7] };

/// viewBox の状態（[`PatRec::vb_state`]）：書いていない（壊れた値・負の大きさも）・使う・幅か高さが 0（pattern を使わない：
/// 代わりの色）。
const VB_UNSET: u8 = 0;
const VB_OK: u8 = 1;
const VB_ZERO: u8 = 2;

/// 集めた pattern の要素（文書の順。節の番号で引く）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct PatRec {
    /// 要素の変形（`patternTransform` か CSS の `transform`・個別の変形。`has_transform` が 0 なら書いていない）
    pub(crate) transform: Transform,
    /// x・y・width・height の書いたままの長さ（`ok` のビットが立つものだけ）
    pub(crate) lens: [Length; 4],
    /// viewBox（x・y・幅・高さ）
    pub(crate) vb: [f64; 4],
    /// 要素の表示の領域（`has_vp`）と文字の大きさ・行の高さ（鎖の頭になったとき % と em を解く基準）
    pub(crate) vp: [f64; 2],
    pub(crate) font: f64,
    pub(crate) line: f64,
    pub(crate) node: u32,
    /// href の行き先（pattern の節。なければ NONE）
    pub(crate) href: u32,
    /// 中身の型紙の番号（[`crate::tree::Tree::templates`]）
    pub(crate) template: u32,
    /// 書いた長さのビット（壊れた値も）と、読めたもののビット
    pub(crate) set: u8,
    pub(crate) ok: u8,
    /// 0 書いていない・1 userSpaceOnUse・2 objectBoundingBox（壊れた値は既定の値）
    pub(crate) units: u8,
    pub(crate) content_units: u8,
    /// [`VB_UNSET`]・[`VB_OK`]・[`VB_ZERO`]
    pub(crate) vb_state: u8,
    /// preserveAspectRatio（書いたか・合わせ方の番号・slice）
    pub(crate) par_set: u8,
    pub(crate) par_align: u8,
    pub(crate) par_slice: u8,
    pub(crate) has_transform: u8,
    /// 変形が決まらない（この変形を使う塗りはまだ描かない。ADR-146・ADR-147）
    pub(crate) tf_unsure: u8,
    /// href の辺が輪として取り除かれた（まだ描かない：グラデーションと同じ。ADR-142 (5)・ADR-148）
    pub(crate) cut: u8,
    pub(crate) has_vp: u8,
    /// 要素の子（名前空間を問わない）を持つ：鎖の中身はこれを持つ最初の pattern
    pub(crate) has_children: u8,
    /// 要素が縦書きか（鎖の頭になったとき `vi`・`vb` の向きを決める）
    pub(crate) vertical: u8,
    pub(crate) pad: [u8; 6],
}

impl Plain for PatRec {}

/// [`PatRec`] の大きさ（見積もりの数と照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) const PAT_REC_SIZE: usize = size_of::<PatRec>();

/// x・y・width・height の名前と向き（[`PatRec::lens`] の順）。
const ATTRS: [(&[u8], Axis); 4] = [(b"x", Axis::X), (b"y", Axis::Y), (b"width", Axis::X), (b"height", Axis::Y)];

/// 合わせ方の番号（[`PatRec::par_align`]）と [`Align`] の行き来。
const ALIGNS: [Align; 10] = [
    Align::None,
    Align::XMinYMin,
    Align::XMidYMin,
    Align::XMaxYMin,
    Align::XMinYMid,
    Align::XMidYMid,
    Align::XMaxYMid,
    Align::XMinYMax,
    Align::XMidYMax,
    Align::XMaxYMax,
];

pub(crate) fn align_index(a: Align) -> u8 {
    ALIGNS.iter().position(|x| *x == a).and_then(|i| u8::try_from(i).ok()).unwrap_or(5)
}

/// pattern の要素を集める（`base` は要素の文脈。`template` は中身の型紙の番号。表は文書の順）。
#[inline(never)]
pub(crate) fn pattern_root(
    d: &Document<'_>,
    item: &WalkItem,
    base: &Base,
    template: u32,
    pats: &mut MVec<'_, PatRec>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Some(n) = d.xml.node(item.node) else { return Ok(()) };
    let c = &item.computed;
    let attr = |name: &[u8]| d.xml.attr(d.input, n, NS_NONE, name, budget);
    // 書いてあれば（壊れた値でも）書いたもの。壊れた値は既定の値（Chrome と同じ）
    let units = |v: Option<&[u8]>, default_obb: bool| match v {
        Some(b"userSpaceOnUse") => 1u8,
        Some(b"objectBoundingBox") => 2,
        Some(_) => {
            if default_obb {
                2
            } else {
                1
            }
        }
        None => 0,
    };
    let pu = units(attr(b"patternUnits")?, true);
    let cu = units(attr(b"patternContentUnits")?, false);
    let (mut lens, mut set, mut ok) = ([ZERO; 4], 0u8, 0u8);
    for (k, &(name, _)) in ATTRS.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let Some(l) = crate::tree::paint::server_length(d, item.node, name, budget)? else { continue };
        let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
        set |= bit;
        let Some(l) = l else { continue };
        if let Some(x) = lens.get_mut(k) {
            *x = l;
            ok |= bit;
        }
    }
    // viewBox：壊れた値と負の大きさは書いていない（鎖の先を使う）、幅か高さが 0 は pattern を使わない（Chrome と同じ）
    let (mut vb, mut vb_state) = ([0.0f64; 4], VB_UNSET);
    if let Some(v) = attr(b"viewBox")?
        && let Some(b) = crate::values::view_box(v, Span::new(0, v.len()), budget)?
    {
        vb = [b.x, b.y, b.w, b.h];
        vb_state = if b.w > 0.0 && b.h > 0.0 { VB_OK } else { VB_ZERO };
    }
    let (mut par_set, mut par_align, mut par_slice) = (0u8, 5u8, 0u8);
    if let Some(v) = attr(b"preserveAspectRatio")?
        && let Some(a) = crate::values::aspect(v, Span::new(0, v.len()), budget)?
    {
        (par_set, par_align, par_slice) = (1, align_index(a.align), u8::from(a.slice));
    }
    // href（行き先が pattern の要素で、輪として取り除いていない辺。href が xlink:href に勝つのは参照の辺の段が決める）
    let (mut href, mut cut) = (NONE, 0u8);
    for e in d.refs.of(item.node) {
        budget.spend(cost::OP_STEP)?;
        // pattern の href は中身を受け継ぐので EDGE_USE の辺（参照の辺の段）
        if e.kind == crate::doc::refs::EDGE_USE
            && d.xml.node(e.target).is_some_and(|x| x.ns == crate::xml::NS_SVG && x.local.of(d.input) == b"pattern")
        {
            if e.removed == 0 {
                href = e.target;
            } else {
                cut = 1;
            }
            break;
        }
    }
    // 要素の子（文字だけは数えない。名前空間を問わず desc・知らない要素も子。Chrome と同じ）
    let mut has_children = 0u8;
    let mut ch = n.first_child;
    while let Some(x) = d.xml.node(ch) {
        budget.spend(cost::OP_STEP)?;
        if x.kind == KIND_ELEMENT {
            has_children = 1;
            break;
        }
        ch = x.next_sibling;
    }
    let (has_transform, transform, tf_unsure) = crate::tree::paint::server_transform(c);
    // transform-box が view-box でなければ、Chrome は pattern の中身の子の外接矩形を参照の箱にする（グラデーションの大きさ 0 の
    // 箱と違う）：箱に依る変形（線形の部分か % の平行移動のあるもの）はまだ描かない（G。ADR-149）
    let lin_id = transform.a == 1.0 && transform.b == 0.0 && transform.c == 0.0 && transform.d == 1.0;
    let box_free = lin_id && c.raw_pct == 0 && c.indiv_pct == [0.0, 0.0];
    let tf_unsure = tf_unsure || (c.box_vb != crate::style::computed::TBOX_VIEW && has_transform != 0 && !box_free);
    let (w, h) = base.viewport.unwrap_or((0.0, 0.0));
    pats.push(PatRec {
        transform,
        lens,
        vb,
        vp: [w, h],
        font: c.font_size,
        line: c.line_height,
        node: item.node,
        href,
        template,
        set,
        ok,
        units: pu,
        content_units: cu,
        vb_state,
        par_set,
        par_align,
        par_slice,
        has_transform,
        tf_unsure: u8::from(tf_unsure),
        cut,
        has_vp: u8::from(base.viewport.is_some()),
        has_children,
        vertical: c.vertical,
        pad: [0; 6],
    })
}

/// 節の番号 `node` の pattern の表の番号。
pub(crate) fn find(pats: &[PatRec], node: u32, budget: &Budget<'_>) -> Result<Option<u32>, Error> {
    let i = lower_bound_try(budget, pats, |g| Ok(g.node < node))?;
    Ok(pats.get(i).filter(|g| g.node == node).and_then(|_| u32::try_from(i).ok()))
}

/// 鎖で受け継いだ属性（[`resolve`] の覚え）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct PatResolved {
    transform: Transform,
    lens: [Length; 4],
    vb: [f64; 4],
    /// 中身の型紙（鎖で最初に要素の子を持つ pattern のもの。なければ NONE）
    template: u32,
    set: u8,
    ok: u8,
    units: u8,
    content_units: u8,
    vb_state: u8,
    par_set: u8,
    par_align: u8,
    par_slice: u8,
    has_transform: u8,
    tf_unsure: u8,
    cut: u8,
    done: u8,
    has_children: u8,
    pad: [u8; 7],
}

impl Plain for PatResolved {}

/// [`PatResolved`] の大きさ（見積もりの数と照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) const PAT_RESOLVED_SIZE: usize = size_of::<PatResolved>();

impl PatResolved {
    /// 鎖に輪で取り除いた href がある。
    pub(crate) fn cut(&self) -> bool {
        self.cut != 0
    }

    pub(crate) const EMPTY: PatResolved = PatResolved {
        transform: Transform::IDENTITY,
        lens: [ZERO; 4],
        vb: [0.0; 4],
        template: NONE,
        set: 0,
        ok: 0,
        units: 0,
        content_units: 0,
        vb_state: VB_UNSET,
        par_set: 0,
        par_align: 5,
        par_slice: 0,
        has_transform: 0,
        tf_unsure: 0,
        cut: 0,
        done: 0,
        has_children: 0,
        pad: [0; 7],
    };

    /// 自分の属性（書いたもの）を、鎖の先で受け継いだ `parent` の上に重ねる。
    fn merge(g: &PatRec, parent: &PatResolved) -> PatResolved {
        let mut r = *parent;
        for (k, d) in r.lens.iter_mut().enumerate() {
            let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
            if g.set & bit != 0 {
                *d = g.lens.get(k).copied().unwrap_or(ZERO);
                r.set |= bit;
                r.ok = (r.ok & !bit) | (g.ok & bit);
            }
        }
        if g.units != 0 {
            r.units = g.units;
        }
        if g.content_units != 0 {
            r.content_units = g.content_units;
        }
        if g.vb_state != VB_UNSET {
            (r.vb, r.vb_state) = (g.vb, g.vb_state);
        }
        if g.par_set != 0 {
            (r.par_set, r.par_align, r.par_slice) = (1, g.par_align, g.par_slice);
        }
        if g.has_transform != 0 {
            (r.transform, r.has_transform, r.tf_unsure) = (g.transform, 1, g.tf_unsure);
        }
        if g.has_children != 0 {
            (r.template, r.has_children) = (g.template, 1);
        }
        r.done = DONE;
        r.cut |= g.cut;
        r
    }
}

/// 鎖をたどって `gi` の属性を解く（覚えがあればそこまで。明示の積み上げ）。
pub(crate) fn resolve_chain(
    gi: u32,
    pats: &[PatRec],
    res: &mut [PatResolved],
    chain: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if res.get(gi as usize).is_some_and(|r| r.done != 0) {
        return Ok(());
    }
    chain.clear();
    let mut cur = gi;
    // href だけの輪（自分の子を持つ pattern の href は参照の辺の段が輪として取り除かない。ADR-150）：鎖に積んだ pattern に印を
    // 付け、行き先に印があれば輪。鎖の全体を輪で切ったものにする（まだ描かない。G）。積んだ pattern は解き終えるので、どの
    // pattern も通して 1 度だけ積む（手間は pattern の数に比例する。C4 の 3 回目のレビュー）
    let mut looped = false;
    loop {
        budget.spend(cost::OP_STEP)?;
        chain.push(cur)?;
        if let Some(r) = res.get_mut(cur as usize) {
            r.done = ON_CHAIN;
        }
        let Some(g) = pats.get(cur as usize) else { break };
        let Some(next) = (if g.href == NONE { None } else { find(pats, g.href, budget)? }) else { break };
        match res.get(next as usize).map(|r| r.done) {
            Some(ON_CHAIN) => {
                looped = true;
                break;
            }
            Some(DONE) => {
                chain.push(next)?;
                break;
            }
            _ => {}
        }
        // 念のため（印があるので届かない）
        if chain.len() > pats.len() {
            looped = true;
            break;
        }
        cur = next;
    }
    let ch = chain.as_slice();
    let mut k = ch.len();
    while let Some(j) = k.checked_sub(1) {
        k = j;
        budget.spend(cost::OP_STEP)?;
        let Some(&idx) = ch.get(j) else { continue };
        if res.get(idx as usize).is_some_and(|r| r.done == DONE) {
            continue;
        }
        let parent =
            ch.get(j.saturating_add(1)).and_then(|&p| res.get(p as usize)).copied().unwrap_or(PatResolved::EMPTY);
        let parent = if parent.done == DONE { parent } else { PatResolved::EMPTY };
        let merged = match pats.get(idx as usize) {
            Some(g) => {
                let mut m = PatResolved::merge(g, &parent);
                m.cut |= u8::from(looped);
                m
            }
            None => PatResolved { done: DONE, cut: 1, ..PatResolved::EMPTY },
        };
        if let Some(r) = res.get_mut(idx as usize) {
            *r = merged;
        }
    }
    Ok(())
}

/// [`PatResolved::done`]：解き終えた・鎖に積んだ（解く途中）。
const DONE: u8 = 1;
const ON_CHAIN: u8 = 2;

/// 鎖を重ねた長さのうち、場所だけを持つ数学の関数を、鎖の頭 `g` の文脈で計算する（2 度目からは残っていない）。
pub(crate) fn solve(
    d: &Document<'_>,
    g: &PatRec,
    r: &mut PatResolved,
    base: &Base,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let base = server_base(base, r.units != 1, g.has_vp, g.vp);
    let m = Metric { font: g.font, line: g.line, vertical: g.vertical, base: &base };
    solve_lens(d, &mut r.lens, &mut r.ok, &ATTRS, &m, budget)
}

/// 解いた pattern の塗り。
pub(crate) enum PatUse {
    /// 塗らない（中身の変形が逆にできない：objectBoundingBox の中身と空の箱など）
    None,
    /// 代わりの色（なければ塗らない）
    Fallback,
    /// まだ描かない（使われたら断る。ADR-150）
    Later(crate::error::Later),
    Paint(PaintRec),
}

/// 解いた属性から pattern の塗りを作る（`g` は塗りが指した pattern（鎖の頭）：長さを解く文脈。`bbox` は節の座標の箱（空の箱の
/// 判定）、`box32` は objectBoundingBox のタイルと中身の倍率に使う形ごとの f32 の箱（x・y・幅・高さ。ADR-154）、`opacity` は塗りの
/// 不透明度）。Chrome と同じ順に、中身がない・タイルの幅か高さが 0 以下・viewBox の幅か高さが 0・決まらない
/// 変形・逆にできない変形は代わりの色、中身の変形が逆にできなければ塗らない。
pub(crate) fn paint_of(
    g: &PatRec,
    r: &PatResolved,
    bbox: Rect,
    box32: [f32; 4],
    opacity: f64,
    base: &Base,
) -> Result<PatUse, Error> {
    if r.has_children == 0 || r.template == NONE {
        return Ok(PatUse::Fallback);
    }
    let obb = r.units != 1;
    let base = server_base(base, obb, g.has_vp, g.vp);
    let len = |k: usize| -> f64 {
        let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
        if r.set & bit == 0 || r.ok & bit == 0 {
            return 0.0;
        }
        let axis = ATTRS.get(k).map_or(Axis::X, |a| a.1);
        resolve(upright(r.lens.get(k).copied().unwrap_or(ZERO), g.vertical), g.font, g.line, &base, axis).unwrap_or(0.0)
    };
    let (x, y, w, h) = (len(0), len(1), len(2), len(3));
    // objectBoundingBox の箱が空かは Chrome と同じく f32 に丸めた点で見る（ADR-144 (5)・ADR-149）
    let f32r = |v: f64| f64::from(v as f32);
    if obb && !(f32r(bbox.x1) - f32r(bbox.x0) > 0.0 && f32r(bbox.y1) - f32r(bbox.y0) > 0.0) {
        return Ok(PatUse::Fallback);
    }
    // objectBoundingBox のタイルは箱の割合（箱の幅か高さが 0 ならタイルも 0）。Chrome と同じに、形ごとの f32 の箱と f32 に丸めた
    // 割合で f32 で求める（0.3 × 100 は f32 で 30.000002：格子の辺が f64 の 30 と違う。rect は属性の幅そのもの、道の形は点の
    // 両端の差。ADR-153・ADR-154）
    let [bx, by, bw32, bh32] = box32;
    let (x, y, w, h) = if obb {
        let f = |v: f64| v as f32;
        (f64::from(bx + f(x) * bw32), f64::from(by + f(y) * bh32), f64::from(f(w) * bw32), f64::from(f(h) * bh32))
    } else {
        (x, y, w, h)
    };
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite() && x.is_finite() && y.is_finite()) {
        return Ok(PatUse::Fallback);
    }
    if r.vb_state == VB_ZERO {
        return Ok(PatUse::Fallback);
    }
    if r.has_transform != 0 && r.tf_unsure != 0 {
        return Ok(PatUse::Later(crate::error::Later::TransformBox));
    }
    let gt = if r.has_transform != 0 { r.transform } else { Transform::IDENTITY };
    if gt.invert().is_none() {
        return Ok(PatUse::Fallback);
    }
    // タイルの座標（原点はタイルの左上）→ 節の座標
    let to_node = gt.then(&Transform { e: x, f: y, ..Transform::IDENTITY });
    if !to_node.finite() || to_node.invert().is_none() {
        return Ok(PatUse::Fallback);
    }
    // 中身 → タイルの座標：viewBox があれば viewBox をタイルに合わせ（patternContentUnits は使わない）、なければ
    // objectBoundingBox の中身は箱の幅・高さの倍率（箱の x・y は足さない：Chrome と同じ）
    let content = if r.vb_state == VB_OK {
        let vb = ViewBox { x: r.vb[0], y: r.vb[1], w: r.vb[2], h: r.vb[3] };
        let aspect = if r.par_set != 0 {
            Aspect {
                align: ALIGNS.get(usize::from(r.par_align)).copied().unwrap_or(Align::XMidYMid),
                slice: r.par_slice != 0,
            }
        } else {
            Aspect::DEFAULT
        };
        match crate::values::view_box_transform(&vb, aspect, w, h) {
            Some(t) => t,
            None => return Ok(PatUse::Fallback),
        }
    } else if r.content_units == 2 {
        // 中身の倍率もタイルと同じ f32 の箱（Chrome と同じ。ADR-154）
        Transform { a: f64::from(bw32), b: 0.0, c: 0.0, d: f64::from(bh32), e: 0.0, f: 0.0 }
    } else {
        Transform::IDENTITY
    };
    if !content.finite() || content.invert().is_none() {
        return Ok(PatUse::None);
    }
    Ok(PatUse::Paint(PaintRec {
        to_node,
        geom: [content.a, content.b, content.c, content.d, content.e, content.f],
        stops: [r.template, 0],
        kind: GRAD_PATTERN,
        spread: SPREAD_PAD,
        linear_rgb: 0,
        pad: [0; 5],
        opacity,
        tile: [w, h],
    }))
}

#[cfg(test)]
mod tests;
