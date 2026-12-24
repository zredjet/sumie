//! 照明のある filter を掛けた要素の中身の箱（M4 の単位 E2d。ADR-215 (3)(イ)）。
//!
//! Chrome は照明の入りの枠を、中身の図形の箱の和から決める。枠の辺が 1 画素動くと縁の 1 画素の明るさが大きく変わるので、f32 の
//! 足し引きの順まで Chrome に合わせる（Chrome 159 の絵の縁の 1 画素から照らした）。箱は 2 つの和：
//!
//! - **E**：数える図形すべて（塗りも線もない図形・visibility: hidden の図形も）の丸めない箱。f32 の [左, 上, 幅, 高さ] で持ち
//!   （右は 左 ＋ 幅 の f32）、変形のある要素ごとに 1 段ずつ、角を f64 で写して f32 に丸め、幅を取り直す。filter を掛けた要素の子の
//!   座標系まで写して、外へ丸める。要素の変形は関数の並びから積み直す（[`crate::geom::Chain`]）
//! - **P**：描かれる図形（塗りか線が none でなく、visible。透明な塗りと、線のない line の塗りも）の箱を、図形の座標系で外へ丸め、続けて
//!   描く図形をまとめてから（[`ShapeRun`]）、filter を掛けた要素の子の座標系へ 1 度に写したもの。間の要素ごとには外接矩形を取り直さず、
//!   層になる群（[`LAYER`]・[`MAYBE`]）だけが、中のまとまりを自分の子の座標系の 1 つの箱にする。写したあとは丸めない
//!
//! 画素への写しと丸めは計画の段（`filter::light`）がする。

use super::{DeclKey, Out, VALL_MARKER, bounds_by, find_key, read_geometry};
use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::walk::{WalkItem, view_box_of};
use crate::error::Error;
use crate::geom::{PathRef, Rect, Transform};
use crate::mem::{MVec, Plain};
use crate::style::computed::{Base, Bufs, Computed, G_X, G_Y, PAINT_NONE, TBOX_STROKE, chained_transform};
use crate::style::props::lookup;
use crate::values::{self, ViewBox};

/// f32 の箱 [左, 上, 幅, 高さ]。
pub(super) type Box32 = [f32; 4];

/// 箱がないこと（幅と高さが負。面積 0 の箱とは分ける：[`union32`]）。
const EMPTY32: Box32 = [0.0, 0.0, -1.0, -1.0];

/// 照明のある filter を掛けた要素と、その中の開いた要素ごとの箱（開いた要素の積み上げに沿って積む）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct LitBox {
    /// 子の座標系から親の子の座標系への変形（Chrome の丸めで組んだもの。`exact` が 0 なら閉じるときに求める）
    own: Transform,
    /// まとまりを集める要素（`kind`）では、集めた P（子の座標系）。表示の領域の切り取りの群では、切り取りの矩形（外の切り取りとの
    /// 共通部分。`base` の子の座標系）
    p: Rect,
    /// E（子の座標系。[`Box32`]）
    e: [f32; 4],
    /// 開いた要素の積み上げの深さ
    depth: u32,
    exact: u32,
    /// まとまりを集めるか（[`PLAIN`]・[`BASE`]・[`LAYER`]・[`MAYBE`]）
    kind: u32,
    /// まとまりを集める、いちばん内の要素と、照明のある filter を掛けた、いちばん内の要素の、置き場の中の位置
    home: u32,
    base: u32,
    /// 描く所の番号（変形・不透明度・混ぜ方・切り抜きが変わると変わる）
    spot: u32,
    /// いちばん内の表示の領域の切り取りの群の、置き場の中の位置（`base` の中になければ [`NO_WINDOW`]）
    window: u32,
    /// 開いたときの、まとまりの列（[`Lit::runs`]）の長さ
    from: u32,
}

/// [`LitBox::window`]：切り取りの群がない。
const NO_WINDOW: u32 = u32::MAX;

/// [`LitBox::kind`]：まとまりを集めない。
const PLAIN: u32 = 0;
/// [`LitBox::kind`]：照明のある filter を掛けた要素と、箱を親へ伝えない要素。中の図形の P は外へ出ない。
const BASE: u32 = 1;
/// [`LitBox::kind`]：層になる群（1 未満の不透明度・normal でない混ぜ方・引けない mask と filter）。中のまとまりを自分の子の座標系の 1 つの箱にしてから、外へ
/// 1 つのまとまりとして渡す。
const LAYER: u32 = 2;
/// [`LitBox::kind`]：中に隔てられない混ぜ方の要素があれば層になる群（`isolation: isolate`・clip-path）。あるかは閉じるときに分かる。
const MAYBE: u32 = 3;

/// 変形・不透明度・混ぜ方・切り抜きの同じ所で続けて描く図形のまとまり（[`drawn`]）か、閉じた層の箱（[`close`]）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct ShapeRun {
    /// `b` の座標系の根までの変形
    to_root: Transform,
    /// 図形の箱の和（塗りも線もない図形だけなら空：前後のまとまりは分ける）
    b: Rect,
    /// 切り取りの矩形（`base` の子の座標系）と、あるか
    clip: Rect,
    clipped: u32,
    spot: u32,
}

impl Plain for ShapeRun {}

impl Plain for LitBox {}

/// 宣言ごとに 1 度だけ読む、f32 で積んだパスの箱。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(super) struct DeclBox {
    b: [f32; 4],
    /// [`UNREAD`]・[`NO_BOX`]・[`BOXED`]
    state: u8,
    /// 移動と直線 1 つだけのパスか
    line: u8,
    pad: [u8; 2],
}

impl Plain for DeclBox {}

/// [`DeclBox::state`]：まだ読んでいない・箱がない・箱がある。
const UNREAD: u8 = 0;
const NO_BOX: u8 = 1;
const BOXED: u8 = 2;

/// 照明の中身の箱の置き場（照明のある filter を掛けた要素が開いている間だけ使う）。
pub(super) struct Lit<'b> {
    /// 照明のある filter を掛けた、開いた要素の数
    pub(super) need: u32,
    stack: MVec<'b, LitBox>,
    /// まだ写していないまとまり（描く順。集める要素が集めたら消す）
    runs: MVec<'b, ShapeRun>,
    decls: MVec<'b, DeclBox>,
    verbs: MVec<'b, u8>,
    coords: MVec<'b, f64>,
    /// 最後に見た図形・画像の、描かれるときに P に足す矩形（[`drawn`]）と、線を含まない箱（[`boxed_transform`]。図形で、箱が
    /// なければ `shaped` が偽。`line`：移動と直線 1 つだけのパスか）
    last: Rect,
    fill: Box32,
    shaped: bool,
    line: bool,
    /// 使った描く所の番号（[`LitBox::spot`]）の最大
    spots: u32,
}

impl<'b> Lit<'b> {
    pub(super) fn new(budget: &'b Budget<'b>) -> Lit<'b> {
        Lit {
            need: 0,
            stack: MVec::new(budget),
            runs: MVec::new(budget),
            decls: MVec::new(budget),
            verbs: MVec::new(budget),
            coords: MVec::new(budget),
            last: Rect::EMPTY,
            fill: EMPTY32,
            shaped: false,
            line: false,
            spots: 0,
        }
    }

    /// 深さ `depth` の開いた要素の置き場を積む。`split`：描く所が親と変わる（[`BASE`] と [`LAYER`] の中は、
    /// まとまりを別に集めるので、分けなくても混ざらない）。
    fn enter(&mut self, own: Transform, exact: u32, depth: u32, kind: u32, split: bool) -> Result<(), Error> {
        let at = u32::try_from(self.stack.len()).unwrap_or(u32::MAX);
        let (mut home, mut base, mut spot, mut window) =
            self.stack.last().map_or((at, at, 0, NO_WINDOW), |x| (x.home, x.base, x.spot, x.window));
        if kind != PLAIN {
            home = at;
        }
        if kind == BASE {
            (base, window) = (at, NO_WINDOW);
        }
        if split {
            spot = self.fresh();
        }
        let from = u32::try_from(self.runs.len()).unwrap_or(u32::MAX);
        self.stack.push(LitBox { own, p: Rect::EMPTY, e: EMPTY32, depth, exact, kind, home, base, spot, window, from })
    }

    /// まだ使っていない描く所の番号。
    fn fresh(&mut self) -> u32 {
        self.spots = self.spots.saturating_add(1);
        self.spots
    }

    /// 置き場 `at` の要素の、子の座標系の根までの変形。
    fn children(&self, at: u32, open: &[super::Open]) -> Option<Transform> {
        let x = self.stack.get(at as usize)?;
        open.get((x.depth as usize).checked_sub(1)?).map(|o| o.ctm_children)
    }

    /// まとまりを列に足す：いちばん内の集める要素の中の前のものと描く所が同じなら合わせ、違えば（集める要素が層かもしれない群で
    /// なければ、前のものを写してから）足す。写した箱が有限でなければ偽。
    fn append(&mut self, open: &[super::Open], run: ShapeRun, budget: &Budget<'_>) -> Result<bool, Error> {
        let Some(&LitBox { home, .. }) = self.stack.last() else { return Ok(true) };
        let Some(&LitBox { kind, from, .. }) = self.stack.get(home as usize) else { return Ok(true) };
        let mut fine = true;
        if self.runs.len() > from as usize {
            if let Some(x) = self.runs.last_mut()
                && x.spot == run.spot
            {
                x.b = union64(x.b, run.b);
                return Ok(true);
            }
            if kind != MAYBE
                && let Some(to) = self.children(home, open)
            {
                let p = self.gather(from, &to, &self.frame(home, open), budget)?;
                fine = p.is_some();
                if let (Some(p), Some(x)) = (p, self.stack.get_mut(home as usize)) {
                    x.p = union64(x.p, p);
                }
            }
        }
        self.runs.push(run)?;
        Ok(fine)
    }

    /// 置き場 `at` の要素の、切り取りを照らす座標系（照明のある filter を掛けた要素の子の座標系）の根までの変形。
    fn frame(&self, at: u32, open: &[super::Open]) -> Option<Transform> {
        self.stack.get(at as usize).and_then(|x| self.children(x.base, open))
    }

    /// 列の `from` からのまとまりを、`to`（子の座標系の根までの変形）へ 1 つずつ写した箱の和にし、列から消す。隣り合う同じ描く所の
    /// ものは先に合わせ、切り取りの矩形と面積を持って重ならないものは入れない（`base`：切り取りの矩形の座標系の根までの変形）。
    /// f64 のまま写す（画素への丸めのゆとりが写しの丸めを吸う）。写した箱が有限でなければ None（箱を決められない）。
    fn gather(
        &mut self,
        from: u32,
        to: &Transform,
        base: &Option<Transform>,
        budget: &Budget<'_>,
    ) -> Result<Option<Rect>, Error> {
        let (mut p, mut fine) = (Rect::EMPTY, true);
        let mut k = from as usize;
        while let Some(&first) = self.runs.get(k) {
            let mut b = first.b;
            k = k.saturating_add(1);
            while let Some(x) = self.runs.get(k)
                && x.spot == first.spot
            {
                budget.spend(cost::OP_STEP)?;
                b = union64(b, x.b);
                k = k.saturating_add(1);
            }
            budget.spend(cost::OP_STEP.saturating_mul(17))?;
            if !area(&b) || (first.clipped != 0 && !inside(&b, &first.to_root, &first.clip, base.as_ref())) {
                continue;
            }
            let mapped = if *to == first.to_root {
                b
            } else {
                // この要素の変形が逆にできなければ、描くものがない
                let Some(inv) = to.invert() else { continue };
                b.transformed(&inv.then(&first.to_root))
            };
            fine = fine && finite(&mapped);
            p = union64(p, mapped);
        }
        self.runs.truncate(from as usize);
        Ok(fine.then_some(p))
    }
}

/// f32 の範囲に切って最も近い f32 に丸める。
fn near(v: f64) -> f32 {
    crate::math::clamp(v, f64::from(f32::MIN), f64::from(f32::MAX)) as f32
}

/// f32 の和と差（f64 で求めて丸める：f32 の演算と同じ値で、あふれれば f32 の端に切る）。
fn plus(a: f32, b: f32) -> f32 {
    near(f64::from(a) + f64::from(b))
}

fn minus(a: f32, b: f32) -> f32 {
    near(f64::from(a) - f64::from(b))
}

/// 箱の [左, 上, 右, 下]。
fn corners(b: &Box32) -> [f32; 4] {
    let [x, y, w, h] = *b;
    [x, y, plus(x, w), plus(y, h)]
}

/// 箱の幅と高さのうち、Chrome が 0 とみなす最大（2⁻²⁰）。
const TINY: f32 = 1.0 / 1_048_576.0;

/// 面積のある箱か（Chrome と同じく、幅か高さが [`TINY`] 以下なら面積 0）。
fn solid(b: &Box32) -> bool {
    b[2] > TINY && b[3] > TINY
}

/// 箱があるか（面積 0 でもよい。[`EMPTY32`] でない）。
fn boxed(b: &Box32) -> bool {
    b[2] >= 0.0 && b[3] >= 0.0
}

/// 面積のある矩形か（[`solid`] と同じ境）。
fn area(r: &Rect) -> bool {
    let [l, t, r, b] = [r.x0, r.y0, r.x1, r.y1].map(near);
    solid(&[l, t, minus(r, l), minus(b, t)])
}

/// 箱の和：`a` に面積がなければ `b` に替え（`b` も面積 0 でもよい：回した群で写せば面積が付く）、`a` に面積があれば面積 0 の `b` を
/// 足さない。箱のないもの（[`EMPTY32`]：描く点のない図形・中に箱のない入れ物）は何もしない（どれも Chrome 159 の絵から）。
fn union32(a: Box32, b: Box32) -> Box32 {
    if !boxed(&b) {
        return a;
    }
    if !solid(&a) {
        return b;
    }
    if !solid(&b) {
        return a;
    }
    let ([ax, ay, ar, ab], [bx, by, br, bb]) = (corners(&a), corners(&b));
    let lo = |p: f32, q: f32| if q < p { q } else { p };
    let hi = |p: f32, q: f32| if q > p { q } else { p };
    let (x, y) = (lo(ax, bx), lo(ay, by));
    let (r, b) = (hi(ar, br), hi(ab, bb));
    [x, y, cover(x, r), cover(y, b)]
}

/// 正の f32 の次の値。
fn next(w: f32) -> f32 {
    f32::from_bits(w.to_bits().saturating_add(1))
}

/// パスの外接矩形の `lo` から `hi` までの幅：f32 の差で、`lo` ＋ 幅 が `hi` とちょうど同じにならなければ次の f32 に上げる（Chrome 159 の
/// 絵から：足りているときも上げる）。
fn extent(lo: f32, hi: f32) -> f32 {
    let w = minus(hi, lo);
    if plus(lo, w) != hi { next(w) } else { w }
}

/// 箱の和の `lo` から `hi` までの幅：f32 の差で、`lo` ＋ 幅 が `hi` に足りなければ次の f32 に上げる（Chrome 159 の絵から。変形で写した
/// 箱は上げない）。
fn cover(lo: f32, hi: f32) -> f32 {
    let w = minus(hi, lo);
    if plus(lo, w) < hi { next(w) } else { w }
}

/// 矩形の和（面積 0 の矩形は足さない）。
fn union64(a: Rect, b: Rect) -> Rect {
    match (area(&a), area(&b)) {
        (_, false) => a,
        (false, true) => b,
        _ => a.union(&b),
    }
}

/// パスの外接矩形を [左, 上, 幅, 高さ] にする（[`extent`]。空なら None）。
fn path_box(r: &Rect) -> Option<Box32> {
    if r.is_empty() {
        return None;
    }
    let [l, t, r, b] = [r.x0, r.y0, r.x1, r.y1].map(near);
    Some([l, t, extent(l, r), extent(t, b)])
}

/// 箱を外へ丸めた矩形（面積 0 なら空）。
fn round_out(b: &Box32) -> Rect {
    if !solid(b) {
        return Rect::EMPTY;
    }
    let [l, t, r, bt] = corners(b);
    Rect { x0: f64::from(l.floor()), y0: f64::from(t.floor()), x1: f64::from(r.ceil()), y1: f64::from(bt.ceil()) }
}

/// 箱を変形で 1 段写す（[`map_flat`]。箱がなければないまま）。
fn map32(b: &Box32, t: &Transform) -> Box32 {
    if boxed(b) { map_flat(b, t) } else { EMPTY32 }
}

/// 箱を変形で写す（角を f64 で写して f32 に丸め、その外接矩形の幅を f32 で取り直す）。
fn map_flat(b: &Box32, t: &Transform) -> Box32 {
    let [x0, y0, x1, y1] = corners(b).map(f64::from);
    let v = Rect { x0, y0, x1, y1 }.transformed(t);
    let (l, u, r, d) = (near(v.x0), near(v.y0), near(v.x1), near(v.y1));
    [l, u, minus(r, l), minus(d, u)]
}

/// 線の分だけ広げる：太さの半分 × 倍（[`super::stroke_reach`]）を左上から引き、その 2 倍を幅に足す（f32）。太さが画面の単位の線
/// （non-scaling-stroke）は、根までの変形 `ctm` で写した図形の箱を広げて戻す（逆にできなければ広げない）。写した図形の箱は、rect・
/// circle・ellipse では箱を写したもの、ほかは写したパスの制御点の箱 `seen`。
fn stroke_out(b: Box32, c: &Computed, local: &[u8], line: bool, ctm: &Transform, seen: &Rect) -> Box32 {
    if c.stroke.kind == PAINT_NONE || c.stroke_width <= 0.0 {
        return b;
    }
    let half = f64::from(near(c.stroke_width)) / 2.0;
    let d = near(half * f64::from(near(super::stroke_reach(c, local, line))));
    if c.line.non_scaling == 0 {
        return widened(b, d);
    }
    match ctm.invert() {
        Some(back) => {
            let boxy = matches!(local, b"rect" | b"circle" | b"ellipse");
            let own = if boxy { None } else { path_box(seen) };
            map_flat(&widened(own.unwrap_or_else(|| map_flat(&b, ctm)), d), &back)
        }
        None => b,
    }
}

/// 四方へ `d` だけ広げた箱：左上から引き、2 倍を幅に足す（f32）。
fn widened([x, y, w, h]: Box32, d: f32) -> Box32 {
    let twice = plus(d, d);
    [minus(x, d), minus(y, d), plus(w, twice), plus(h, twice)]
}

/// 要素のまとまりの扱い（[`open_item`]）：照明のある filter を掛けた要素か・層になるか・中に混ぜ方の要素があれば層になるか・切り抜きや
/// 引けない効果で描く所が変わるか。
#[derive(Debug, Clone, Copy)]
pub(super) struct Shown {
    pub(super) root: bool,
    pub(super) layer: bool,
    pub(super) maybe: bool,
    pub(super) split: bool,
}

/// 要素を開いた（開いた要素の積み上げに積んだあとに呼ぶ）：照明のある filter を掛けた要素か、その中なら、箱の置き場を積む。
#[inline(never)]
pub(super) fn open_item(
    d: &Document<'_>,
    item: &WalkItem,
    out: &mut Out<'_>,
    how: Shown,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let depth = u32::try_from(out.open.len()).unwrap_or(u32::MAX);
    let ((own, raised), exact) = if how.root || item.contents || !item.ctm_known {
        ((Transform::IDENTITY, false), 0)
    } else {
        (own_transform(d, item, out, budget)?, 1)
    };
    let above = out.open.len().checked_sub(2).and_then(|k| out.open.get(k));
    // transform-box が view-box でない図形の変形は、あとで解く（[`boxed_transform`]）
    let moved = above.is_some_and(|o| o.ctm_children != item.ctm_children);
    let kind = match how {
        Shown { root: true, .. } => BASE,
        Shown { layer: true, .. } => LAYER,
        Shown { maybe: true, .. } => MAYBE,
        _ => PLAIN,
    };
    out.lit.enter(own, exact, depth, kind, how.split || moved || raised)
}

/// 箱を親へ伝えない要素を開いた：中の図形の P を外の要素に足さない置き場を積む。
pub(super) fn apart(out: &mut Out<'_>) -> Result<(), Error> {
    let at = depth(out);
    out.lit.enter(Transform::IDENTITY, 0, at, BASE, false)
}

/// 表示の領域の切り取りの群を開いた（`r`：切り取りの矩形、`ctm`：その座標系の根までの変形）：矩形を、照明のある filter を掛けた要素の
/// 子の座標系へ写しておく。`yields`：要素自身の clip-path・mask・
/// filter に譲る切り取り（Chrome は表示の領域で切らないので、矩形を持たない。外の切り取りはそのまま効く。参照先が型紙にならず
/// 切り取りが残る形は木の終わりまで分からないので、消えるまとまりも数える：ADR-215 (8)(q)）。
pub(super) fn window(
    out: &mut Out<'_>,
    r: &Rect,
    ctm: &Transform,
    yields: bool,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let at = depth(out);
    out.lit.enter(Transform::IDENTITY, 0, at, PLAIN, true)?;
    if yields {
        return Ok(());
    }
    budget.spend(cost::OP_STEP.saturating_mul(16))?;
    let Some(here) = out.lit.stack.len().checked_sub(1) else { return Ok(()) };
    let Some(&LitBox { base, window: outer, .. }) = out.lit.stack.get(here) else { return Ok(()) };
    // 写せなければ、描くものがない（切り取りがないとみる）
    let Some(inv) = out.lit.children(base, out.open.as_slice()).and_then(|t| t.invert()) else { return Ok(()) };
    let mut clip = r.transformed(&inv.then(ctm));
    if !finite(&clip) {
        return Ok(());
    }
    if let Some(o) = out.lit.stack.get(outer as usize) {
        clip = common(&clip, &o.p);
    }
    if let Some(x) = out.lit.stack.get_mut(here) {
        (x.p, x.window) = (clip, u32::try_from(here).unwrap_or(NO_WINDOW));
    }
    Ok(())
}

/// 辺がどれも有限か。
fn finite(r: &Rect) -> bool {
    [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite())
}

/// 矩形の共通部分（なければ辺が逆になり、面積がない）。
fn common(a: &Rect, b: &Rect) -> Rect {
    let (lo, hi) = (crate::math::max, crate::math::min);
    Rect { x0: lo(a.x0, b.x0), y0: lo(a.y0, b.y0), x1: hi(a.x1, b.x1), y1: hi(a.y1, b.y1) }
}

/// まとまりの箱 `b`（根までの変形 `own`）と切り取りの矩形が、面積を持って重なるか：Chrome と同じく、どちらも照明のある filter を掛けた
/// 要素の子の座標系（根までの変形 `base`）の外接矩形で照らす（回した窓でも、窓の座標系では比べない）。写せなければ重なるとみる。
fn inside(b: &Rect, own: &Transform, clip: &Rect, base: Option<&Transform>) -> bool {
    let Some(inv) = base.and_then(|t| t.invert()) else { return true };
    let b = b.transformed(&inv.then(own));
    !finite(&b) || area(&common(&b, clip))
}

/// 積み直していない変形：拡大と移動だけなら数を f32 に丸め、ほかは f64 のまま。
fn rounded(t: &Transform) -> Transform {
    if t.b != 0.0 || t.c != 0.0 {
        return *t;
    }
    let r = |v: f64| f64::from(near(v));
    Transform { a: r(t.a), b: 0.0, c: 0.0, d: r(t.d), e: r(t.e), f: r(t.f) }
}

/// 要素の変形（子の座標系から親の子の座標系へ）を Chrome の丸めで求める：要素の変形は関数の並びを積み直し（積み直せない
/// 書き方は計算した行列を丸める）、use の x・y（f32）と入れ子の svg・symbol の置き方は f64 で後ろに掛ける。2 つめは、何もしない変形でも
/// 奥行きの書き方の関数があるか（[`crate::geom::Chain::raise`]）。
fn own_transform(
    d: &Document<'_>,
    item: &WalkItem,
    out: &Out<'_>,
    budget: &Budget<'_>,
) -> Result<(Transform, bool), Error> {
    let c = &item.computed;
    let chain = chained(d, item, out.root.as_ref(), item.viewport, (c.origin_x, c.origin_y), budget)?;
    let raised = chain.is_some_and(|x| x.1);
    let own =
        if c.transform == Transform::IDENTITY { c.transform } else { chain.map_or(rounded(&c.transform), |x| x.0) };
    let place = if item.ctm != item.ctm_children {
        viewport_place(d, item, budget)?
    } else if item.ctm != item.parent_ctm.then(&c.transform) {
        // use の x・y（`ctm` に入っている）
        let (w, h) = (item.viewport.map(|v| v.0), item.viewport.map(|v| v.1));
        let (x, y) = (c.geo.used(G_X, w).unwrap_or(0.0), c.geo.used(G_Y, h).unwrap_or(0.0));
        Transform { e: f64::from(near(x)), f: f64::from(near(y)), ..Transform::IDENTITY }
    } else {
        Transform::IDENTITY
    };
    Ok((own.then(&place), raised))
}

/// 要素の変形の関数を Chrome の丸めで積む（`size`：参照の箱の幅と高さ、`origin`：変形の原点。積めない書き方は None）。
fn chained(
    d: &Document<'_>,
    item: &WalkItem,
    root: Option<&Computed>,
    size: Option<(f64, f64)>,
    origin: (f64, f64),
    budget: &Budget<'_>,
) -> Result<Option<(Transform, bool)>, Error> {
    let c = &item.computed;
    let id = lookup(b"transform", false);
    let mut spec = None;
    for s in d.styles.of_in(item.shadow, item.node) {
        budget.spend(cost::OP_STEP)?;
        if Some(s.prop) == id {
            spec = Some(s);
        }
    }
    let bufs = Bufs { input: d.input, store: d.xml.store.as_slice(), sheet: d.sheet.text.as_slice() };
    let base = Base {
        default_font: d.font_size,
        root_font: root.map_or(d.font_size, |r| r.font_size),
        root_line: root.map_or(c.line_height, |r| r.line_height),
        viewport: size,
        doc: d.media_size,
        outermost: false,
        content_sized: false,
    };
    chained_transform(c, spec, &bufs, &base, origin, budget)
}

/// transform-box が view-box でない図形（最後に見たもの。深さ `at` の開いた要素）の変形を、参照の箱から積んで置き場に入れる。`used` は
/// 木の解いた参照の箱（線のある stroke-box：rect と円は線を含まない箱を太さの半分だけ広げ、ほかは `used` を f32 にする）。
#[inline(never)]
#[allow(clippy::too_many_arguments, reason = "置き場と図形の値を分けて渡す")]
pub(super) fn boxed_transform(
    d: &Document<'_>,
    item: &WalkItem,
    root: Option<&Computed>,
    lit: &mut Lit<'_>,
    at: u32,
    local: &[u8],
    used: Rect,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let c = &item.computed;
    let fill = lit.fill;
    let mut b = fill;
    if c.box_vb == TBOX_STROKE && c.stroke.kind != PAINT_NONE && c.stroke_width > 0.0 {
        b = if matches!(local, b"rect" | b"circle" | b"ellipse") {
            widened(fill, near(f64::from(near(c.stroke_width)) / 2.0))
        } else {
            path_box(&used).unwrap_or(fill)
        };
    }
    let [x, y, w, h] = b.map(f64::from);
    let [ax, px, ay, py] = c.origin_spec;
    let origin = (x + ax + px * w / 100.0, y + ay + py * h / 100.0);
    let own = chained(d, item, root, Some((w, h)), origin, budget)?;
    let spot = lit.fresh();
    if let Some(top) = lit.stack.last_mut()
        && top.depth == at
    {
        // 2 次元の恒等の変形なら、描く所は変わらない
        if own != Some((Transform::IDENTITY, false)) {
            top.spot = spot;
        }
        if let Some((own, _)) = own {
            (top.own, top.exact) = (own, 1);
        }
    }
    Ok(())
}

/// 入れ子の svg・symbol の表示の領域の置き方（x・y の移動と viewBox の変形）を、f32 の数から f64 で組む（Chrome 159 の絵から）。
fn viewport_place(d: &Document<'_>, item: &WalkItem, budget: &Budget<'_>) -> Result<Transform, Error> {
    let r = item.vrect;
    if !r.is_empty()
        && let Some(n) = d.xml.node(item.node)
        && let Some((vb, aspect)) = view_box_of(&d.xml, d.input, n, budget)?
    {
        let f = |v: f64| f64::from(near(v));
        let vb = ViewBox { x: f(vb.x), y: f(vb.y), w: f(vb.w), h: f(vb.h) };
        if let Some(t) = values::view_box_transform(&vb, aspect, f(r.x1 - r.x0), f(r.y1 - r.y0)) {
            return Ok(Transform { e: f(r.x0), f: f(r.y0), ..Transform::IDENTITY }.then(&t));
        }
    }
    Ok(item.ctm.invert().map_or(Transform::IDENTITY, |inv| rounded(&inv.then(&item.ctm_children))))
}

/// 深さ `depth` の開いた要素の箱 E に足す。
fn add(lit: &mut Lit<'_>, depth: u32, e: Box32) -> Result<(), Error> {
    if !lit.stack.last().is_some_and(|x| x.depth == depth) {
        // [`open_item`]・[`apart`]・[`window`] を通らずに開いたもの
        lit.enter(Transform::IDENTITY, 0, depth, PLAIN, false)?;
    }
    if let Some(x) = lit.stack.last_mut() {
        x.e = union32(x.e, e);
    }
    Ok(())
}

/// 今の開いた要素の深さ。
fn depth(out: &Out<'_>) -> u32 {
    u32::try_from(out.open.len()).unwrap_or(u32::MAX)
}

/// 図形の線を含まない箱を [`Lit::fill`] に置く。`key` は宣言ごとに読む幾何（パスのデータ・points）、なければ `b` が箱（rect・
/// circle・ellipse・line）。
#[inline(never)]
pub(super) fn shape(
    d: &Document<'_>,
    keys: &[DeclKey],
    out: &mut Out<'_>,
    local: &[u8],
    key: Option<&DeclKey>,
    b: Option<Box32>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let (b, line) = match key {
        Some(k) => decl_box(d, keys, k, out, budget)?,
        // 幅か高さが 0（とみなす大きさ）の rect は、線があっても数えない（circle・ellipse は、半径が正なら線の分を数える）
        None => (b.filter(|b| local != b"rect" || solid(b)), local == b"line"),
    };
    // f64 の大きい値を f32 に丸めた ±∞ は、f32 の端に切る
    let b = b.map(|b| b.map(|v| near(f64::from(v))));
    let lit = &mut out.lit;
    (lit.last, lit.fill, lit.shaped, lit.line) = (Rect::EMPTY, b.unwrap_or([0.0; 4]), b.is_some(), line);
    Ok(())
}

/// 最後に見た図形（[`shape`]）を、線の分だけ広げて E に足す（`at`：今の開いた要素の深さ、`ctm`：根までの変形、`seen`：写したパスの制御点の箱）。
#[inline(never)]
pub(super) fn count_shape(
    lit: &mut Lit<'_>,
    at: u32,
    item: &WalkItem,
    local: &[u8],
    ctm: &Transform,
    seen: Rect,
) -> Result<(), Error> {
    if !lit.shaped {
        return Ok(());
    }
    let b = stroke_out(lit.fill, &item.computed, local, lit.line, ctm, &seen);
    lit.last = round_out(&b);
    add(lit, at, b)
}

/// 画像の表示の領域（左・上・幅・高さ）を E に足す（[`shape`] と同じ）。
pub(super) fn image(out: &mut Out<'_>, view: [f64; 4]) -> Result<(), Error> {
    let b = view.map(near);
    let at = depth(out);
    (out.lit.last, out.lit.fill) = (round_out(&b), b);
    add(&mut out.lit, at, b)
}

/// 文字の続き 1 つを足す。E には `text` 全体の外接矩形 `whole` を `text` の線の分だけ広げた箱を、描く箱（[`Lit::last`]）には続きの字の
/// 形の箱 `ink` をその要素の線の分だけ広げた箱を使う（どちらも太さの全部。縁の 1 画素の明るさが Chrome と同じ）。
pub(super) fn lit_text(out: &mut Out<'_>, whole: (&Rect, f64), ink: (&Rect, f64)) -> Result<(), Error> {
    let grown = |(r, line): (&Rect, f64)| path_box(r).map(|b| if line > 0.0 { widened(b, near(line)) } else { b });
    out.lit.last = grown(ink).map_or(Rect::EMPTY, |b| round_out(&b));
    let (Some(b), Some(fill)) = (grown(whole), path_box(whole.0)) else { return Ok(()) };
    let at = depth(out);
    out.lit.fill = fill;
    add(&mut out.lit, at, b)
}

/// 線の端の点の箱（line の要素）。
pub(super) fn line_box(p1: crate::geom::Point, p2: crate::geom::Point) -> Option<Box32> {
    let mut r = Rect::EMPTY;
    r.add(p1);
    r.add(p2);
    path_box(&r)
}

/// 見える図形・画像を描く所に来た（`paints`：塗りか線を描く）。描くなら、その箱（[`Lit::last`]）を P に足す。
///
/// Chrome は、変形・不透明度・混ぜ方・切り抜きの同じ所で続けて描く図形をひとまとめにし、その箱の和を、照明のある filter を掛けた
/// いちばん内の要素（か、間の層になる群）の子の座標系へ 1 度に写す（ほかの間の要素では外接矩形を取り直さない）。塗りも線もない図形も、
/// まとまりは分ける（面積 0 の図形は分けない）。入れ子の svg などの切り取りの矩形と面積を持って重ならないまとまりは入れない（重なれば、
/// 切らずに入れる）（どれも Chrome 159 の絵から。共有のメモの m4-e2d-tools/box4/u2.py・x52.py）。`ctm` は図形の根までの変形。
#[inline(never)]
pub(super) fn drawn(
    lit: &mut Lit<'_>,
    open: &mut [super::Open],
    ctm: &Transform,
    paints: bool,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    budget.spend(cost::OP_STEP)?;
    if !area(&lit.last) {
        return Ok(());
    }
    let b = if paints { lit.last } else { Rect::EMPTY };
    let Some(&LitBox { spot, window, .. }) = lit.stack.last() else { return Ok(()) };
    let clip = lit.stack.get(window as usize).map(|x| x.p);
    let (clip, clipped) = (clip.unwrap_or(Rect::EMPTY), u32::from(clip.is_some()));
    let fine = lit.append(open, ShapeRun { to_root: *ctm, b, clip, clipped, spot }, budget)?;
    if !fine && let Some(o) = open.last_mut() {
        o.vall |= VALL_MARKER;
    }
    Ok(())
}

/// 宣言 `key` のパスを Chrome の f32 の積み方で読んだ箱と、移動と直線 1 つだけのパスか（2 度目からは覚えを返す）。
fn decl_box(
    d: &Document<'_>,
    keys: &[DeclKey],
    key: &DeclKey,
    out: &mut Out<'_>,
    budget: &Budget<'_>,
) -> Result<(Option<Box32>, bool), Error> {
    let Some(i) = find_key(keys, key, budget)? else { return Ok((None, false)) };
    if out.lit.decls.is_empty() {
        out.lit.decls.resize_to(keys.len(), DeclBox { b: EMPTY32, state: UNREAD, line: 0, pad: [0; 2] })?;
    }
    if let Some(x) = out.lit.decls.get(i)
        && x.state != UNREAD
    {
        return Ok(((x.state == BOXED).then_some(x.b), x.line != 0));
    }
    let lit = &mut out.lit;
    lit.verbs.clear();
    lit.coords.clear();
    read_geometry(d, key, &mut lit.verbs, &mut lit.coords, &mut out.scratch, &mut out.points, true, budget)?;
    let path = PathRef { verbs: lit.verbs.as_slice(), coords: lit.coords.as_slice() };
    let (r, line) = bounds_by(path, None, true, budget)?;
    let b = path_box(&r);
    if let Some(x) = lit.decls.get_mut(i) {
        let state = if b.is_some() { BOXED } else { NO_BOX };
        *x = DeclBox { b: b.unwrap_or(EMPTY32), state, line: u8::from(line), pad: [0; 2] };
    }
    Ok((b, line))
}

/// 深さ `depth` の開いた要素 `o` を閉じる：箱を下ろす（置き場を積んでいなければ None）。まとまりを集める要素なら、列の自分の分を集め、
/// 層なら 1 つのまとまりとして外へ渡す（中に描く所がなければ、外の前後のまとまりも分けない）。
pub(super) fn close(
    out: &mut Out<'_>,
    depth: u32,
    o: &mut super::Open,
    budget: &Budget<'_>,
) -> Result<Option<LitBox>, Error> {
    if !out.lit.stack.last().is_some_and(|x| x.depth == depth) {
        return Ok(None);
    }
    let lit = &mut out.lit;
    let frame = lit.stack.last().and_then(|x| lit.children(x.base, out.open.as_slice()));
    let Some(mut b) = lit.stack.pop() else { return Ok(None) };
    // 層かもしれない群は、部分木に隔てられない混ぜ方の要素があるときだけ層になる
    if b.kind == PLAIN || (b.kind == MAYBE && o.style_blend & super::BLEND_ANY == 0) {
        return Ok(Some(b));
    }
    let some = lit.runs.len() > b.from as usize;
    let to = o.ctm_children;
    let mut fine = match lit.gather(b.from, &to, &(if b.kind == BASE { Some(to) } else { frame }), budget)? {
        Some(p) => {
            b.p = union64(b.p, p);
            true
        }
        None => false,
    };
    if b.kind != BASE && (some || !b.p.is_empty()) {
        let spot = lit.fresh();
        let run = ShapeRun { to_root: to, b: b.p, clip: Rect::EMPTY, clipped: 0, spot };
        fine = lit.append(out.open.as_slice(), run, budget)? && fine;
    }
    if !fine {
        o.vall |= VALL_MARKER;
    }
    Ok(Some(b))
}

impl LitBox {
    /// 中身の箱（子の座標系）：E を外へ丸めたものと P の和（どちらも空なら空）と、P。
    pub(super) fn bounds(&self) -> [Rect; 2] {
        [union64(round_out(&self.e), self.p), self.p]
    }
}

/// 閉じた要素の箱 `b` を、親（今の開いた要素）の子の座標系へ写して足す（`from`・`to` は要素と親の子に掛ける変形。P は [`drawn`] が
/// 直に足した）。
#[inline(never)]
pub(super) fn close_into_parent(out: &mut Out<'_>, b: &LitBox, from: &Transform, to: &Transform) -> Result<(), Error> {
    let at = depth(out);
    if from == to {
        return add(&mut out.lit, at, b.e);
    }
    // 親の変形が逆にできなければ、描くものがない
    let Some(rel) = to.invert().map(|inv| inv.then(from)) else { return Ok(()) };
    let own = if b.exact != 0 { b.own } else { rounded(&rel) };
    add(&mut out.lit, at, map32(&b.e, &own))
}

/// [`LitBox`]・[`DeclBox`]・[`ShapeRun`] の大きさ（木を作る段の重みと照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(super) const fn sizes() -> [u64; 3] {
    [size_of::<LitBox>() as u64, size_of::<DeclBox>() as u64, size_of::<ShapeRun>() as u64]
}
