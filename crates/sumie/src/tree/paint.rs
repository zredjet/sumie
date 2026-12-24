//! グラデーションの塗り（M3 の C3。ADR-114 (1)(2)・ADR-142・ADR-143）。
//!
//! グラデーションの要素と stop は、文書の位置で 1 度ずつたどって表に集める（`doc::walk` の `MODE_GRADIENT`。使える置き場所
//! だけ：Chrome と同じ）。図形の塗りが指すグラデーションは、たどり終えてから href の鎖をたどって解く（属性は鎖の先の値を
//! 受け継ぎ、線形・放射に固有の属性は同じ種類の要素からだけ。stop は鎖で最初に stop を持つもの。鎖は覚えつきで 1 度ずつ）。
//! 属性は書いてあれば（壊れた値でも）書いたものとし、壊れた値は既定の値にする。長さは書いたまま持ち、userSpaceOnUse の % と
//! em は、鎖の頭（塗りが指したグラデーション）の表示の領域と文字の大きさで解く（Chrome と同じ。ADR-143）。

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::Kind as Tk;
use crate::doc::Document;
use crate::doc::walk::WalkItem;
use crate::error::Error;
use crate::geom::{Rect, Transform};
use crate::mem::{MVec, Plain, lower_bound_try, stable_sort};
use crate::style::cascade::{Specified, WIDE_INHERIT, WIDE_NONE};
use crate::style::computed::{Axis, Base, Metric, attr_px, resolve, upright};
use crate::tree::{
    GRAD_LINEAR, GRAD_RADIAL, GRAD_RADIAL_EDGE, HAS_FILL, HAS_STROKE, PaintRec, PathNode, SPREAD_PAD, SPREAD_REFLECT,
    SPREAD_REPEAT, StopRec,
};
use crate::values::{Color, Length, MathAt, Unit, Values};
use crate::xml::lex::Span;
use crate::xml::{NONE, NS_NONE};

/// stop の `inherit` が受ける値の種類（[`GradRec::inh`]）：初期の値・書いた値・currentColor（stop の color で解く）・決まらない
/// （グラデーション自身も `inherit`：まだ描かない。G）。
const INH_INITIAL: u8 = 0;
const INH_VALUE: u8 = 1;
const INH_CURRENT: u8 = 2;
const INH_UNSURE: u8 = 3;

/// 集めたグラデーションの要素（文書の順。節の番号で引く）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct GradRec {
    /// 要素の変形（`gradientTransform` か CSS の `transform`・個別の変形。`has_transform` が 0 なら書いていない）
    pub(crate) transform: Transform,
    /// 幾何の属性（線形 x1・y1・x2・y2、放射 cx・cy・r・fx・fy・fr）の書いたままの長さ（`ok` のビットが立つものだけ）
    pub(crate) lens: [Length; 6],
    /// stop の `stop-color: inherit` が受ける色（`inh` の 0 番が [`INH_VALUE`] のとき）と `stop-opacity: inherit` の値
    pub(crate) inh_color: Color,
    pub(crate) inh_opacity: f64,
    /// 要素の表示の領域（`has_vp`）と文字の大きさ・行の高さ（鎖の頭になったとき % と em を解く基準）
    pub(crate) vp: [f64; 2],
    pub(crate) font: f64,
    pub(crate) line: f64,
    pub(crate) node: u32,
    /// href の行き先（グラデーションの節。なければ NONE）
    pub(crate) href: u32,
    /// stop の範囲（[`crate::tree::Tree::stops`] の始めと数。集め終えて並べたあと）
    pub(crate) stops: [u32; 2],
    /// 書いた幾何の属性のビット（壊れた値も）と、読めたもののビット
    pub(crate) set: u8,
    pub(crate) ok: u8,
    /// [`GRAD_LINEAR`]・[`GRAD_RADIAL`]
    pub(crate) kind: u8,
    /// 0 書いていない・1 userSpaceOnUse・2 objectBoundingBox（壊れた値も 2）
    pub(crate) units: u8,
    /// 0 書いていない・ほかは [`SPREAD_PAD`] ＋ 1 など（壊れた値は pad）
    pub(crate) spread: u8,
    pub(crate) linear_rgb: u8,
    pub(crate) has_transform: u8,
    /// href の辺が輪として取り除かれた（Chrome は鎖をたどり始めた所から同じ要素に戻るまでを使う。まだ描かない。ADR-142）
    pub(crate) cut: u8,
    pub(crate) has_vp: u8,
    /// stop の inherit が受ける値の種類（stop-color・stop-opacity。[`INH_INITIAL`] など）
    pub(crate) inh: [u8; 2],
    /// 直下の stop に、inherit が決まらないものがある（[`GStop::unsure`]。この stop を使う塗りはまだ描かない）
    pub(crate) stop_unsure: u8,
    /// 変形が決まらない（この変形を使う塗りはまだ描かない。ADR-145・ADR-146・ADR-147）
    pub(crate) tf_unsure: u8,
    /// 要素が縦書きか（鎖の頭になったとき `vi`・`vb` の向きを決める）
    pub(crate) vertical: u8,
    pub(crate) pad: [u8; 2],
}

impl Plain for GradRec {}

/// 集めた stop（並べる前。グラデーションの番号と、文書の順）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct GStop {
    pub(crate) grad: u32,
    /// stop の inherit が決まらない（グラデーションも inherit。使うときだけまだ描かない。ADR-143 (6)・ADR-144）
    pub(crate) unsure: u32,
    pub(crate) offset: f64,
    pub(crate) color: [f64; 4],
}

impl Plain for GStop {}

/// 木の終わりに解く塗り（節の番号・塗りか線か・指すグラデーションの節・代わりの色・節の座標の箱・塗りの不透明度）。節の α は
/// 塗りの不透明度に、木を作る段が畳んだ opacity を掛けたもの（線の α の倍率は計画が掛ける）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pending {
    pub(crate) bbox: Rect,
    /// 代わりの色（乗算しない。不透明度を掛ける前。`has_fallback` が 0 ならない）
    pub(crate) fallback: [f64; 4],
    /// 塗りの不透明度（fill-opacity・stroke-opacity。ADR-143）
    pub(crate) opacity: f64,
    /// objectBoundingBox の pattern のタイルと中身に使う f32 の箱（x・y・幅・高さ。Chrome と同じに形ごとに作る：rect は属性の
    /// 値、circle・ellipse は中心 − 半径と半径の 2 倍、ほかは外接矩形の点の f32 の両端の差。ADR-154）
    pub(crate) box32: [f32; 4],
    pub(crate) node: u32,
    pub(crate) target: u32,
    /// 0 塗り・1 線
    pub(crate) side: u8,
    pub(crate) has_fallback: u8,
    pub(crate) pad: [u8; 6],
}

impl Plain for Pending {}

/// 線形・放射の幾何の属性の名前（[`GradRec::lens`] の順）。
const LINEAR_ATTRS: [(&[u8], Axis); 4] = [(b"x1", Axis::X), (b"y1", Axis::Y), (b"x2", Axis::X), (b"y2", Axis::Y)];
const RADIAL_ATTRS: [(&[u8], Axis); 6] =
    [(b"cx", Axis::X), (b"cy", Axis::Y), (b"r", Axis::Diag), (b"fx", Axis::X), (b"fy", Axis::Y), (b"fr", Axis::Diag)];

/// 長さ 0。
const ZERO: Length = Length { value: 0.0, unit: Unit::None, pad: [0; 7] };

/// グラデーション・pattern の長さの属性 `name` を読む：書いていなければ外の None、書き方の壊れた値は中の None。数学の関数は、鎖の頭の
/// 文脈で計算するので、場所だけを持つ（[`solve_lens`]）。
pub(crate) fn server_length(
    d: &Document<'_>,
    node: u32,
    name: &[u8],
    budget: &Budget<'_>,
) -> Result<Option<Option<Length>>, Error> {
    let budget = budget_ref(budget);
    let Some(v) = d.length_attr(NONE, node, name, budget)? else { return Ok(None) };
    let mut vals = Values::new(v, Span::new(0, v.len()), budget).with_math(MathAt::shape(true, true));
    let math = vals.next_is_math()?;
    let l = vals.length(true)?;
    if !vals.at_end()? {
        return Ok(Some(None));
    }
    if l.is_some() && math {
        return Ok(Some(d.length_spot(node, name, budget)?.map(|(src, at)| Length::unsolved(src, at))));
    }
    Ok(Some(l))
}

/// 鎖を解いた長さ `lens` のうち、場所だけを持つ数学の関数を、鎖の頭の文脈 `m` で計算する（向きは `axes` の順）。解けなければ `ok` の
/// ビットを倒す（既定の値になる）。
pub(crate) fn solve_lens(
    d: &Document<'_>,
    lens: &mut [Length],
    ok: &mut u8,
    axes: &[(&[u8], Axis)],
    m: &Metric<'_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let bufs = d.bufs();
    for (k, (l, &(_, axis))) in lens.iter_mut().zip(axes).enumerate() {
        let Some((src, at)) = l.unsolved_at() else { continue };
        budget.spend(cost::OP_STEP)?;
        *l = match attr_px(bufs.of(src), at, m, axis, budget)?.and_then(|x| x.px) {
            Some(px) => Length::new(px, Unit::Px),
            None => {
                *ok &= !1u8.checked_shl(k as u32).unwrap_or(0);
                ZERO
            }
        };
    }
    Ok(())
}

/// 鎖の頭の長さを解く文脈：userSpaceOnUse は頭の表示の領域 `vp`（`has_vp` が 0 なら決まらない）、objectBoundingBox は箱の割合
/// （Chrome と同じ。ADR-143）。
pub(crate) fn server_base(base: &Base, obb: bool, has_vp: u8, vp: [f64; 2]) -> Base {
    let viewport = if obb { Some((1.0, 1.0)) } else { (has_vp != 0).then_some((vp[0], vp[1])) };
    Base { viewport, ..*base }
}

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
    // 書いてあれば（壊れた値でも）書いたもの。壊れた値は既定の値（Chrome と同じ。ADR-143）
    let units = match attr(b"gradientUnits")? {
        Some(b"userSpaceOnUse") => 1,
        Some(_) => 2,
        None => 0,
    };
    let spread = match attr(b"spreadMethod")? {
        Some(b"reflect") => SPREAD_REFLECT.saturating_add(1),
        Some(b"repeat") => SPREAD_REPEAT.saturating_add(1),
        Some(_) => SPREAD_PAD.saturating_add(1),
        None => 0,
    };
    let names: &[(&[u8], Axis)] = if kind == GRAD_RADIAL { &RADIAL_ATTRS } else { &LINEAR_ATTRS };
    let (mut lens, mut set, mut ok) = ([ZERO; 6], 0u8, 0u8);
    for (k, &(name, _)) in names.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let Some(l) = server_length(d, item.node, name, budget)? else { continue };
        let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
        set |= bit;
        let Some(l) = l else { continue };
        if let Some(x) = lens.get_mut(k) {
            *x = l;
            ok |= bit;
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
    // 指定の値：stop の inherit が受ける stop-color・stop-opacity（1 度だけなめる）
    let ids = [crate::style::props::lookup(b"stop-color", false), crate::style::props::lookup(b"stop-opacity", false)];
    let mut found: [Option<Specified>; 2] = [None; 2];
    for s in d.styles.of(item.node) {
        budget.spend(cost::OP_STEP)?;
        if let Some(k) = ids.iter().position(|id| *id == Some(s.prop))
            && let Some(f) = found.get_mut(k)
        {
            *f = Some(*s);
        }
    }
    let [sc, so] = found;
    let (has_transform, transform, tf_unsure) = server_transform(c);
    let (inh_c, inh_color) = inherit_color(d, sc, budget)?;
    let (inh_o, inh_opacity) = inherit_opacity(d, so, budget)?;
    let (w, h) = base.viewport.unwrap_or((0.0, 0.0));
    grads.push(GradRec {
        transform,
        lens,
        inh_color,
        inh_opacity,
        vp: [w, h],
        font: c.font_size,
        line: c.line_height,
        node: item.node,
        href,
        stops: [0, 0],
        set,
        ok,
        kind,
        units,
        spread,
        linear_rgb: c.line.interp_linear,
        has_transform,
        cut,
        has_vp: u8::from(base.viewport.is_some()),
        inh: [inh_c, inh_o],
        stop_unsure: 0,
        tf_unsure: u8::from(tf_unsure),
        vertical: c.vertical,
        pad: [0; 2],
    })
}

/// 塗りの参照先（グラデーション・pattern）の要素の変形：書いたか・変形・決まらないか（グラデーションと pattern で同じ。
/// Chrome と同じ）。計算した値が none でなければ書いた変形（inherit は親の値。恒等の scale(1) も。個別の変形も。ADR-145）。
/// transform-box が view-box でなければ、参照の箱は原点にある大きさ 0 の箱（transform-origin の % と言葉、transform・translate の %
/// は 0。長さと z は残る。透視の項も 4 × 4 で掛ける。ADR-144 (1)・ADR-146）で、計算した値の部品から作り直す。決まらない変形
/// （使う塗りはまだ描かない：NotYet（TransformBox））：view-box なら計算した変形が解けない（原点・長さ・あふれ）、view-box でなければ
/// 解けない原点（直接書いた -webkit-transform-origin-x など。恒等の変形は除く）・transform の長さ（3 次元の関数と % の組も区別
/// しない）・個別の変形の % でない長さか、作り直した変形があふれる形（ADR-146・ADR-147）。
pub(crate) fn server_transform(c: &crate::style::computed::Computed) -> (u8, Transform, bool) {
    let has_transform = u8::from(c.transform_some != 0 || c.indiv_set != 0);
    let (transform, tf_unsure) = if has_transform == 0 {
        (Transform::IDENTITY, false)
    } else if c.box_vb == crate::style::computed::TBOX_VIEW {
        (c.transform, c.transform_known == 0)
    } else {
        let rebuilt = crate::style::computed::transform_at_zero_box(c);
        // 個別の変形の印は % を含まない（% は大きさ 0 の箱で 0）。解けない原点は恒等の変形なら効かない（ADR-147）
        let identity = rebuilt == Some(Transform::IDENTITY);
        let unknown = (c.origin_known == 0 && !identity) || c.raw_known == 0 || c.indiv_known == 0;
        (rebuilt.unwrap_or(Transform::IDENTITY), unknown || rebuilt.is_none())
    };
    (has_transform, transform, tf_unsure)
}

/// グラデーションの `stop-color` の指定の値から、stop の `inherit` が受ける値（全体の言葉は初期の値、`inherit` は決まらない）。
fn inherit_color(d: &Document<'_>, s: Option<Specified>, budget: &Budget<'_>) -> Result<(u8, Color), Error> {
    let Some(s) = s else { return Ok((INH_INITIAL, Color::BLACK)) };
    if s.wide == WIDE_INHERIT {
        return Ok((INH_UNSURE, Color::BLACK));
    }
    if s.wide != WIDE_NONE {
        return Ok((INH_INITIAL, Color::BLACK));
    }
    let bufs = d.bufs();
    Ok(match Values::new(bufs.of(s.src), s.value, budget).color()? {
        Some(crate::values::ColorValue::Color(c)) => (INH_VALUE, c),
        Some(crate::values::ColorValue::CurrentColor) => (INH_CURRENT, Color::BLACK),
        None => (INH_INITIAL, Color::BLACK),
    })
}

/// グラデーションの `stop-opacity` の指定の値から、stop の `inherit` が受ける値。
fn inherit_opacity(d: &Document<'_>, s: Option<Specified>, budget: &Budget<'_>) -> Result<(u8, f64), Error> {
    let Some(s) = s else { return Ok((INH_INITIAL, 1.0)) };
    if s.wide == WIDE_INHERIT {
        return Ok((INH_UNSURE, 1.0));
    }
    if s.wide != WIDE_NONE {
        return Ok((INH_INITIAL, 1.0));
    }
    Ok(match opacity_value(d, &s, budget)? {
        Some(o) => (INH_VALUE, o),
        None => (INH_INITIAL, 1.0),
    })
}

/// `stop-opacity` の値（数か %。0〜1 に切る）。
fn opacity_value(d: &Document<'_>, s: &Specified, budget: &Budget<'_>) -> Result<Option<f64>, Error> {
    let bufs = d.bufs();
    let v = Values::new(bufs.of(s.src), s.value, budget_ref(budget)).with_math(MathAt::fixed()).ratio()?;
    Ok(v.map(|x| crate::math::clamp(x, 0.0, 1.0)))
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
        // CSS の注釈（`/`）は SVG の数の書き方にない（CSS の字句は注釈を黙って飛ばすので、先にバイトで見る。Chrome と同じ）
        let range = Span::new(0, v.len());
        if !crate::values::has_byte(v, range, b'/', budget)? {
            let mut vals = Values::new(v, range, budget);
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
    }
    let Some(rec) = grads.get(g as usize) else { return Ok(()) };
    let (col, opacity, unsure) = stop_values(d, item.node, rec, item.computed.color, budget)?;
    let a = f64::from(col.a) * opacity;
    gstops.push(GStop {
        grad: g,
        unsure: u32::from(unsure),
        offset,
        color: [f64::from(col.r), f64::from(col.g), f64::from(col.b), a],
    })
}

/// stop の `stop-color` と `stop-opacity`（受け継がない。`inherit` は親（グラデーションの要素）の値（[`GradRec::inh`]）で、
/// それも `inherit` なら決まらない印（使う塗りがまだ描かない。G）。`currentColor` は stop の `color` で解く。指定の値から直に
/// 求める：stop の欄を計算した値に持たない）。
fn stop_values(
    d: &Document<'_>,
    node: u32,
    grad: &GradRec,
    color: Color,
    budget: &Budget<'_>,
) -> Result<(Color, f64, bool), Error> {
    let bufs = d.bufs();
    let ids = [crate::style::props::lookup(b"stop-color", false), crate::style::props::lookup(b"stop-opacity", false)];
    let mut found: [Option<Specified>; 2] = [None; 2];
    for s in d.styles.of(node) {
        budget.spend(cost::OP_STEP)?;
        if let Some(k) = ids.iter().position(|id| *id == Some(s.prop))
            && let Some(f) = found.get_mut(k)
        {
            *f = Some(*s);
        }
    }
    let mut unsure = false;
    let [sc, so] = found;
    let mut col = Color::BLACK;
    match sc {
        Some(s) if s.wide == WIDE_INHERIT => match grad.inh[0] {
            INH_VALUE => col = grad.inh_color,
            INH_CURRENT => col = color,
            INH_UNSURE => unsure = true,
            _ => {}
        },
        Some(s) if s.wide == WIDE_NONE => match Values::new(bufs.of(s.src), s.value, budget).color()? {
            Some(crate::values::ColorValue::Color(c)) => col = c,
            Some(crate::values::ColorValue::CurrentColor) => col = color,
            None => {}
        },
        _ => {}
    }
    let mut opacity = 1.0f64;
    match so {
        Some(s) if s.wide == WIDE_INHERIT => match grad.inh[1] {
            INH_VALUE => opacity = grad.inh_opacity,
            INH_UNSURE => unsure = true,
            _ => {}
        },
        Some(s) if s.wide == WIDE_NONE => {
            if let Some(o) = opacity_value(d, &s, budget)? {
                opacity = o;
            }
        }
        _ => {}
    }
    Ok((col, opacity, unsure))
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
    /// 線形・放射の書いた長さ（解かずに持つ。鎖の頭の文脈で解く）
    lin: [Length; 4],
    rad: [Length; 6],
    stops: [u32; 2],
    /// stop を持つグラデーションの番号（平均の色の覚えの置き場）
    owner: u32,
    lin_set: u8,
    lin_ok: u8,
    rad_set: u8,
    rad_ok: u8,
    units: u8,
    spread: u8,
    has_transform: u8,
    has_stops: u8,
    done: u8,
    /// 鎖に輪で取り除いた href がある（[`GradRec::cut`]）
    cut: u8,
    /// 平均の色を求めた（[`average`]。stop を持つグラデーションの置き場に、1 度だけ）
    avg_done: u8,
    /// 使う stop に inherit の決まらないものがある（[`GradRec::stop_unsure`]）
    unsure: u8,
    /// 使う変形が決まらない（[`GradRec::tf_unsure`]）
    tf_unsure: u8,
    pad: [u8; 3],
    avg: [f64; 4],
}

impl Plain for Resolved {}

/// [`Resolved`] の大きさ（見積もりの数と照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) const RESOLVED_SIZE: usize = size_of::<Resolved>();

impl Resolved {
    const EMPTY: Resolved = Resolved {
        transform: Transform::IDENTITY,
        lin: [ZERO; 4],
        rad: [ZERO; 6],
        stops: [0, 0],
        owner: 0,
        lin_set: 0,
        lin_ok: 0,
        rad_set: 0,
        rad_ok: 0,
        units: 0,
        spread: 0,
        has_transform: 0,
        has_stops: 0,
        done: 0,
        cut: 0,
        avg_done: 0,
        unsure: 0,
        tf_unsure: 0,
        pad: [0; 3],
        avg: [0.0; 4],
    };

    /// 自分の属性（書いたもの）を、鎖の先で受け継いだ `parent` の上に重ねる（`idx` は `g` の表の番号）。
    fn merge(g: &GradRec, idx: u32, parent: &Resolved) -> Resolved {
        let mut r = *parent;
        let pick = |dst: &mut [Length], set: &mut u8, ok: &mut u8| {
            for (k, d) in dst.iter_mut().enumerate() {
                let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
                if g.set & bit != 0 {
                    *d = g.lens.get(k).copied().unwrap_or(ZERO);
                    *set |= bit;
                    *ok = (*ok & !bit) | (g.ok & bit);
                }
            }
        };
        if g.kind == GRAD_LINEAR {
            pick(&mut r.lin, &mut r.lin_set, &mut r.lin_ok);
        } else {
            pick(&mut r.rad, &mut r.rad_set, &mut r.rad_ok);
        }
        if g.units != 0 {
            r.units = g.units;
        }
        if g.spread != 0 {
            r.spread = g.spread;
        }
        if g.has_transform != 0 {
            (r.transform, r.has_transform, r.tf_unsure) = (g.transform, 1, g.tf_unsure);
        }
        if g.stops[1] > 0 {
            (r.stops, r.has_stops, r.owner, r.unsure) = (g.stops, 1, idx, g.stop_unsure);
        }
        r.done = 1;
        r.cut |= g.cut;
        (r.avg_done, r.avg) = (0, [0.0; 4]);
        r
    }
}

/// 集めた stop を並べて木の stop の表にし、塗りを解く（[`finish_stops`]・[`resolve_paints`]。木を作る段の積み上げの枠を
/// 小さくするため分ける）。`base` は文書の長さの基準（表示の領域は鎖の頭のもので置き換える）。塗りの表は画像の節の塗り `extra` 個
/// の容量も取る。
#[inline(never)]
#[allow(clippy::type_complexity, reason = "塗りと stop の表")]
#[allow(clippy::too_many_arguments, reason = "木を作る段の一時の表をまとめて受け取る")]
pub(crate) fn finish<'b>(
    d: &Document<'_>,
    nodes: &mut MVec<'_, PathNode>,
    servers: Servers<'_, '_>,
    mut gstops: MVec<'_, GStop>,
    pending: MVec<'_, Pending>,
    extra: usize,
    base: &Base,
    budget: &'b Budget<'b>,
) -> Result<(MVec<'b, PaintRec>, MVec<'b, StopRec>), Error> {
    let Servers { grads, pats } = servers;
    let mut stops: MVec<'b, StopRec> = MVec::with_capacity(budget, gstops.len())?;
    finish_stops(grads.as_mut_slice(), &mut gstops, &mut stops, budget)?;
    drop(gstops);
    // 塗りの表（画像の節の塗り `extra` 個を呼び手があとに足す。C7）
    let mut paints: MVec<'b, PaintRec> = MVec::with_capacity(budget, pending.len().saturating_add(extra))?;
    let parts = Parts { grads: grads.as_slice(), pats, stops: stops.as_slice(), base };
    resolve_paints(d, nodes.as_mut_slice(), pending.as_slice(), &parts, &mut paints, budget)?;
    Ok((paints, stops))
}

/// 集めた塗りの参照先の表（グラデーションと pattern）。
pub(crate) struct Servers<'a, 'g> {
    pub(crate) grads: &'a mut MVec<'g, GradRec>,
    pub(crate) pats: &'a [crate::tree::pattern::PatRec],
}

/// 塗りを解くのに読む表。
pub(crate) struct Parts<'a> {
    pub(crate) grads: &'a [GradRec],
    pub(crate) pats: &'a [crate::tree::pattern::PatRec],
    pub(crate) stops: &'a [StopRec],
    pub(crate) base: &'a Base,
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
        let mut unsure = 0u8;
        while let Some(s) = all.get(i).filter(|s| s.grad == g) {
            budget.spend(cost::OP_STEP)?;
            if s.unsure != 0 {
                unsure = 1;
            }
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
            r.stop_unsure = unsure;
        }
    }
    Ok(())
}

/// 図形の塗りが指すグラデーションを解いて、塗りの表（[`PaintRec`]）にする（使えないグラデーションは代わりの色か塗らない、
/// stop のないものは塗らない、退化した形は単色。ADR-114 (1)・ADR-143）。
pub(crate) fn resolve_paints(
    d: &Document<'_>,
    nodes: &mut [PathNode],
    pending: &[Pending],
    parts: &Parts<'_>,
    paints: &mut MVec<'_, PaintRec>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let grads = parts.grads;
    let mut res: MVec<'_, Resolved> = MVec::with_capacity(budget, grads.len())?;
    res.resize_to(grads.len(), Resolved::EMPTY)?;
    let pats = parts.pats;
    let mut pres: MVec<'_, crate::tree::pattern::PatResolved> = MVec::with_capacity(budget, pats.len())?;
    pres.resize_to(pats.len(), crate::tree::pattern::PatResolved::EMPTY)?;
    let mut chain: MVec<'_, u32> = MVec::new(budget);
    // 長さに数学の関数がありうる文書：場所だけを持つ長さを鎖の頭ごとに計算して置き換えるので、先にどの鎖も重ねておく
    let math = d.refs.weights.math;
    if math {
        for p in pending {
            budget.spend(cost::OP_STEP)?;
            if let Some(gi) = find(grads, p.target, budget)? {
                resolve_chain(gi, grads, res.as_mut_slice(), &mut chain, budget)?;
            } else if let Some(pi) = crate::tree::pattern::find(pats, p.target, budget)? {
                crate::tree::pattern::resolve_chain(pi, pats, pres.as_mut_slice(), &mut chain, budget)?;
            }
        }
    }
    for p in pending {
        budget.spend(cost::OP_STEP)?;
        let Some(node) = nodes.get_mut(p.node as usize) else { continue };
        let side = usize::from(p.side);
        let flag = if p.side == 0 { HAS_FILL } else { HAS_STROKE };
        let paint = match find(grads, p.target, budget)? {
            Some(gi) => {
                resolve_chain(gi, grads, res.as_mut_slice(), &mut chain, budget)?;
                // href の鎖の輪はまだ描かない（黙って違う絵にしない。使われたら断る。G。ADR-142・ADR-150）
                if res.as_slice().get(gi as usize).is_some_and(|r| r.cut != 0) {
                    Use::Later(crate::error::Later::Gradient)
                } else {
                    if math {
                        solve_gradient(d, grads, res.as_mut_slice(), gi, parts.base, budget)?;
                    }
                    match grads.get(gi as usize) {
                        Some(g) => paint_of(g, gi, res.as_mut_slice(), p, parts, budget)?,
                        None => Use::None,
                    }
                }
            }
            None => match crate::tree::pattern::find(pats, p.target, budget)? {
                // pattern（C4）
                Some(pi) => {
                    use crate::tree::pattern::{PatUse, paint_of as pattern_paint, resolve_chain as pattern_chain};
                    pattern_chain(pi, pats, pres.as_mut_slice(), &mut chain, budget)?;
                    if math && let (Some(g), Some(r)) = (pats.get(pi as usize), pres.get_mut(pi as usize)) {
                        crate::tree::pattern::solve(d, g, r, parts.base, budget)?;
                    }
                    let r =
                        pres.as_slice().get(pi as usize).copied().unwrap_or(crate::tree::pattern::PatResolved::EMPTY);
                    // href の鎖の輪はまだ描かない（グラデーションと同じ。使われたら断る。G）
                    if r.cut() {
                        Use::Later(crate::error::Later::Pattern)
                    } else {
                        match pats.get(pi as usize) {
                            Some(g) => match pattern_paint(g, &r, p.bbox, p.box32, p.opacity, parts.base)? {
                                PatUse::None => Use::None,
                                PatUse::Fallback => Use::Fallback,
                                PatUse::Later(l) => Use::Later(l),
                                PatUse::Paint(rec) => Use::Paint(rec),
                            },
                            None => Use::None,
                        }
                    }
                }
                // 使えない置き場所のグラデーション・pattern（自身が display: none など）は参照先がないのと同じ
                None => Use::Fallback,
            },
        };
        let dst = if p.side == 0 { &mut node.fill } else { &mut node.stroke };
        let opacity = dst[3];
        let with = |c: [f64; 4]| [c[0], c[1], c[2], c[3] * opacity];
        let color = match paint {
            Use::Fallback if p.has_fallback != 0 => Some(with(p.fallback)),
            Use::Fallback | Use::None => None,
            Use::Solid(c) => Some(with(c)),
            // 使われたら断る印（描く木から使われる節だけを木の終わりに見る。ADR-150）
            Use::Later(l) => {
                let mark = crate::tree::later_mark(l).ok_or(Error::Unsupported(crate::error::Unsupported {
                    feature: crate::error::Feature::NotYet(l),
                    position: None,
                }))?;
                if let Some(x) = node.paints.get_mut(side) {
                    *x = mark;
                }
                Some([0.0, 0.0, 0.0, opacity])
            }
            Use::Paint(rec) => {
                // 番号は印と重ならない
                let at = u32::try_from(paints.len())
                    .ok()
                    .filter(|&i| i < crate::tree::LATER_TRANSFORM_BOX)
                    .ok_or_else(|| budget.too_large())?;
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

/// 鎖を重ねたグラデーション `gi` の長さのうち、場所だけを持つ数学の関数を計算する（2 度目からは残っていない）。
#[inline(never)]
fn solve_gradient(
    d: &Document<'_>,
    grads: &[GradRec],
    res: &mut [Resolved],
    gi: u32,
    base: &Base,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let (Some(g), Some(r)) = (grads.get(gi as usize), res.get_mut(gi as usize)) else { return Ok(()) };
    let base = server_base(base, r.units != 1, g.has_vp, g.vp);
    let m = Metric { font: g.font, line: g.line, vertical: g.vertical, base: &base };
    if g.kind == GRAD_LINEAR {
        solve_lens(d, &mut r.lin, &mut r.lin_ok, &LINEAR_ATTRS, &m, budget)
    } else {
        solve_lens(d, &mut r.rad, &mut r.rad_ok, &RADIAL_ATTRS, &m, budget)
    }
}

/// 解いた塗り。
enum Use {
    /// 塗らない（stop がない・中心が違って半径がともに 0 などの描くもののない形）
    None,
    /// 代わりの色（なければ塗らない）
    Fallback,
    /// 単色（退化した形。乗算しない色。不透明度を掛ける前）
    Solid([f64; 4]),
    /// まだ描かない（使われたら断る。ADR-150）
    Later(crate::error::Later),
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
        let merged = Resolved::merge(g, idx, &parent);
        if let Some(r) = res.get_mut(idx as usize) {
            *r = merged;
        }
    }
    Ok(())
}

/// 退化とみなす長さ（グラデーションの座標。Chrome は座標を f32 で持ち、これ以下の長さ・半径・差を退化にする。ADR-143）。
const DEGENERATE: f64 = 1.0 / 32768.0;

/// Chrome と同じく f32 に丸めた値（退化の判定だけに使う）。
fn f32r(v: f64) -> f64 {
    f64::from(v as f32)
}

/// 解いた属性から塗りを作る（`g` は塗りが指したグラデーション（鎖の頭）：種類・長さを解く文脈・補間の空間。`gi` はその番号）。
fn paint_of(
    g: &GradRec,
    gi: u32,
    res: &mut [Resolved],
    p: &Pending,
    parts: &Parts<'_>,
    budget: &Budget<'_>,
) -> Result<Use, Error> {
    let Some(r) = res.get(gi as usize).copied() else { return Ok(Use::None) };
    let range = (r.stops[0] as usize)..(r.stops[0] as usize).saturating_add(r.stops[1] as usize);
    let st = parts.stops.get(range).unwrap_or(&[]);
    let obb = r.units != 1;
    let (w, h) = (g.vp[0], g.vp[1]);
    // 長さは鎖の頭の文脈で解く：userSpaceOnUse は頭の表示の領域、objectBoundingBox は箱の割合（Chrome と同じ。ADR-143）
    let base = server_base(parts.base, obb, g.has_vp, g.vp);
    let pct = |v: f64, axis: Axis| -> f64 {
        let (bw, bh) = if obb { (1.0, 1.0) } else { (w, h) };
        let len = match axis {
            Axis::X => bw,
            Axis::Y => bh,
            Axis::Diag => ((bw * bw + bh * bh) / 2.0).sqrt(),
        };
        v * len / 100.0
    };
    // 書いて読めた長さ（読めない・解けない長さは `default`）。書いていなければ None
    let length = |lens: &[Length], set: u8, ok: u8, k: usize, axis: Axis, default: f64| -> Option<f64> {
        let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
        if set & bit == 0 {
            return None;
        }
        if ok & bit == 0 {
            return Some(default);
        }
        let l = lens.get(k).copied().unwrap_or(ZERO);
        Some(resolve(upright(l, g.vertical), g.font, g.line, &base, axis).unwrap_or(default))
    };
    let spread = r.spread.saturating_sub(1).min(SPREAD_REPEAT);
    let (kind, geom) = if g.kind == GRAD_LINEAR {
        let (l, set, ok) = (&r.lin, r.lin_set, r.lin_ok);
        let x1 = length(l, set, ok, 0, Axis::X, 0.0).unwrap_or(0.0);
        let y1 = length(l, set, ok, 1, Axis::Y, 0.0).unwrap_or(0.0);
        let x2d = pct(100.0, Axis::X);
        let x2 = length(l, set, ok, 2, Axis::X, x2d).unwrap_or(x2d);
        let y2 = length(l, set, ok, 3, Axis::Y, 0.0).unwrap_or(0.0);
        (GRAD_LINEAR, [x1, y1, x2, y2, 0.0, 0.0])
    } else {
        let (l, set, ok) = (&r.rad, r.rad_set, r.rad_ok);
        let (dcx, dcy, dr) = (pct(50.0, Axis::X), pct(50.0, Axis::Y), pct(50.0, Axis::Diag));
        let cx = length(l, set, ok, 0, Axis::X, dcx).unwrap_or(dcx);
        let cy = length(l, set, ok, 1, Axis::Y, dcy).unwrap_or(dcy);
        let rr = length(l, set, ok, 2, Axis::Diag, dr).unwrap_or(dr);
        // fx・fy は書いていなければ cx・cy、書いて壊れていれば既定の 50%（Chrome と同じ。ADR-143）
        let fx = length(l, set, ok, 3, Axis::X, dcx).unwrap_or(cx);
        let fy = length(l, set, ok, 4, Axis::Y, dcy).unwrap_or(cy);
        let fr = length(l, set, ok, 5, Axis::Diag, 0.0).unwrap_or(0.0);
        // 負の半径は 0（Chrome と同じ）
        let rr = if rr > 0.0 { rr } else { 0.0 };
        let fr = if fr > 0.0 { fr } else { 0.0 };
        (GRAD_RADIAL, [cx, cy, rr, fx, fy, fr])
    };
    if !geom.iter().all(|v| v.is_finite()) {
        return Ok(Use::None);
    }
    // objectBoundingBox の空の箱は変形に依らず代わりの色（空かどうかは Chrome と同じく f32 に丸めた点で見る：浮動小数の雑音ほどの
    // 高さの箱は 0。ADR-144）。決まらない変形はそのあとで断る（ADR-146）
    let b = p.bbox;
    let (bw, bh) = (b.x1 - b.x0, b.y1 - b.y0);
    if obb {
        let (w32, h32) = (f32r(b.x1) - f32r(b.x0), f32r(b.y1) - f32r(b.y0));
        if !(bw > 0.0 && bh > 0.0 && bw.is_finite() && bh.is_finite() && w32 > 0.0 && h32 > 0.0) {
            return Ok(Use::Fallback);
        }
    }
    if r.has_transform != 0 && r.tf_unsure != 0 {
        return Ok(Use::Later(crate::error::Later::TransformBox));
    }
    let gt = if r.has_transform != 0 { r.transform } else { Transform::IDENTITY };
    if gt.invert().is_none() {
        return Ok(Use::Fallback);
    }
    let to_node = if obb { Transform { a: bw, b: 0.0, c: 0.0, d: bh, e: b.x0, f: b.y0 }.then(&gt) } else { gt };
    if to_node.invert().is_none() {
        return Ok(Use::Fallback);
    }
    // stop がなければ塗らない（代わりの色も使わない。逆にできない変形と空の箱の代わりの色が先。Chrome と同じ。ADR-144）。
    // stop が 1 つでもグラデーションとして描く（放射の円錐の外は塗らず、ディザも掛ける。ADR-144）
    if r.has_stops == 0 || r.stops[1] == 0 {
        return Ok(Use::None);
    }
    if r.unsure != 0 {
        return Ok(Use::Later(crate::error::Later::Gradient));
    }
    // 退化した形の判定（Chrome と同じ。ADR-143）：線形は長さ、放射は中心の間の長さと半径の差で決める
    let (kind, geom) = match shape_of(kind, geom, spread) {
        Form::Degenerate => {
            // pad は最後の stop、repeat・reflect は stop の平均の色（いつも sRGB。Chrome と同じ）
            let c = if spread == SPREAD_PAD {
                st.last().map_or([0.0; 4], |s| s.color)
            } else {
                let o = r.owner as usize;
                match res.get(o) {
                    Some(m) if m.avg_done != 0 => m.avg,
                    _ => {
                        let avg = average(st, budget)?;
                        if let Some(m) = res.get_mut(o) {
                            (m.avg, m.avg_done) = (avg, 1);
                        }
                        avg
                    }
                }
            };
            return Ok(Use::Solid(c));
        }
        Form::Draw(kind, geom) => (kind, geom),
    };
    Ok(Use::Paint(PaintRec {
        to_node,
        geom,
        stops: r.stops,
        kind,
        spread,
        linear_rgb: g.linear_rgb,
        pad: [0; 5],
        opacity: p.opacity,
        tile: [0.0; 2],
    }))
}

/// 退化の判定の結果。
enum Form {
    /// 単色（pad は最後の stop、ほかは平均）
    Degenerate,
    /// 描く種類と幾何
    Draw(u8, [f64; 6]),
}

/// 線形・放射の退化の判定（Chrome と同じ。グラデーションの座標で f32 に丸めた値で、[`DEGENERATE`] 以下を 0 とみなす）：
/// - 線形：長さが 0 なら退化
/// - 放射：中心が同じで半径が同じなら、pad で半径が正なら円の内が最初・外が最後の stop、ほかは退化。中心が同じで焦点の半径が
///   0 なら中心から半径 r の円（r も 0 なら退化）。中心が同じなら中心をそろえる。中心が違えば 2 つの円のまま（半径がともに 0
///   なら塗る所がない）
fn shape_of(kind: u8, geom: [f64; 6], spread: u8) -> Form {
    let [x0, y0, x1, y1, a4, a5] = geom;
    if kind == GRAD_LINEAR {
        let (dx, dy) = (f32r(x1) - f32r(x0), f32r(y1) - f32r(y0));
        return if (dx * dx + dy * dy).sqrt() <= DEGENERATE { Form::Degenerate } else { Form::Draw(kind, geom) };
    }
    let (cx, cy, r, fx, fy, fr) = (x0, y0, x1, y1, a4, a5);
    let (dx, dy) = (f32r(cx) - f32r(fx), f32r(cy) - f32r(fy));
    if (dx * dx + dy * dy).sqrt() > DEGENERATE {
        return Form::Draw(GRAD_RADIAL, geom);
    }
    if (f32r(r) - f32r(fr)).abs() <= DEGENERATE {
        return if spread == SPREAD_PAD && r > 0.0 {
            Form::Draw(GRAD_RADIAL_EDGE, [cx, cy, r, cx, cy, r])
        } else {
            Form::Degenerate
        };
    }
    if f32r(fr) <= DEGENERATE {
        return if f32r(r) <= DEGENERATE {
            Form::Degenerate
        } else {
            Form::Draw(GRAD_RADIAL, [cx, cy, r, cx, cy, 0.0])
        };
    }
    Form::Draw(GRAD_RADIAL, [cx, cy, r, cx, cy, fr])
}

/// stop の色の平均（0〜1 の積分。区間は端の色の真ん中。いつも sRGB の乗算しない色で平均する：Chrome と同じ。stop ごとに払う）。
fn average(st: &[StopRec], budget: &Budget<'_>) -> Result<[f64; 4], Error> {
    let (Some(first), Some(last)) = (st.first(), st.last()) else { return Ok([0.0; 4]) };
    let mut acc = [0.0f64; 4];
    let mut add = |c: [f64; 4], w: f64| {
        for (a, v) in acc.iter_mut().zip(c) {
            *a += v * w;
        }
    };
    add(first.color, first.offset);
    for k in 1..st.len() {
        budget.spend(cost::OP_STEP)?;
        let (Some(a), Some(b)) = (st.get(k.saturating_sub(1)), st.get(k)) else { continue };
        let w = b.offset - a.offset;
        let mut mid = [0.0f64; 4];
        for ((m, x), y) in mid.iter_mut().zip(a.color).zip(b.color) {
            *m = (x + y) / 2.0;
        }
        add(mid, w);
    }
    add(last.color, 1.0 - last.offset);
    Ok(acc)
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

/// 共有の参照の寿命を短くする（`Budget` は中に `&dyn` を持ち、寿命について不変）。
fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
