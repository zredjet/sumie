//! 文書の木をたどって、要素ごとの計算した値と根からの変形を求める（architecture.md §4.2・§4.3）。木を作る段（M2）は同じ
//! 求め方に use の展開を足して使う。M1 は照合の道具（`sumie-tools values`）と試験が使う。
//!
//! - 行きがけの順に、明示の積み上げで（深さごとの計算した値と、子に掛ける変形・表示の領域を積む）
//! - 根からの変形：根の viewBox の変形 × 祖先の変形 × 要素の変形。use は自分の変形のあとに x・y の平行移動を掛け、入れ子の
//!   svg は子に x・y の平行移動と viewBox の変形を掛ける（svg 自身の変形には含めない）。根の svg 自身の変形は viewBox の
//!   変形の外側に掛ける
//! - 表示の領域（% の基準）：根は文書の大きさ（viewBox があればその幅・高さ。大きさを中身で決める文書は書いた幅・高さ（% は
//!   100 に対する割合）、ない側は 100：ADR-102 (2)。その根の変形の原点は既定だけ 0 0：ADR-102 (2)）。入れ子の svg は `width`・`height`（既定
//!   100%。属性だけを読む）と viewBox
//! - 描く木に入るか：SVG の名前空間の知っている要素で、子を描く入れ物（svg・g・a・switch と文字の要素）の子であり、内容の
//!   モデルに合い（文字の中は文字の中身の要素と a だけ、文字の外では tspan・stop・fe… を描かない。`refs::fits`）、描かない
//!   入れ物（defs など）の中でなく、条件が偽・switch で選ばれない要素の部分木（refs の `hidden`）でなく、`display: none` の
//!   部分木の中でない。変形が逆にできない（行列式が 0）要素と、幅か高さが 0 以下の入れ子の svg と、幅か高さが 0 の viewBox
//!   の svg（根なら文書の全体）は、部分木ごと描かない（CSS Transforms 1 §6・SVG 2 §8.2。ADR-78 (7)）

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::decode_string;
use crate::doc::Document;
use crate::doc::needs::known;
use crate::doc::refs::{EDGE_FILL, EDGE_STROKE, fits, not_rendered, renders_children};
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::style::computed::{
    Axis, Base, Bufs, CPaint, Computed, FALLBACK_COLOR, FX_BLEND, FX_CLIP, FX_CONTENTS, FX_FILTER, FX_ISOLATE, FX_MASK,
    G_X, G_Y, PAINT_CONTEXT_FILL, PAINT_CONTEXT_STROKE, PAINT_NONE, PAINT_URL, PropIds, compute, resolve,
};
use crate::values::{self, Aspect, Color, Length, Transform, Unit, Values, ViewBox, view_box_transform};
use crate::xml::lex::Span;
use crate::xml::{KIND_ELEMENT, NONE, NS_NONE, NS_SVG, Node, XmlDoc};

/// たどった 1 つの要素。
#[derive(Debug, Clone, Copy)]
pub(crate) struct WalkItem {
    pub(crate) node: u32,
    /// 親の要素の節（根は NONE）
    pub(crate) parent: u32,
    pub(crate) computed: Computed,
    /// 根からの変形（自分の変形まで。use は x・y を含み、svg は表示の領域の変形を含まない）
    pub(crate) ctm: Transform,
    /// 子に掛ける変形（svg・use の中の symbol は表示の領域の変形を含む。群の中身の座標系）
    pub(crate) ctm_children: Transform,
    /// 変形が解けた（外接矩形の要る `transform-box` の変形が途中になければ真）
    pub(crate) ctm_known: bool,
    /// 描く木に入る
    pub(crate) rendered: bool,
    /// 要素の長さの % の基準（最も近い表示の領域。決まらなければ None）
    pub(crate) viewport: Option<(f64, f64)>,
    /// 子を表示の領域で切る（入れ子の svg・use の中の symbol で、`overflow` が visible・auto でないもの。M2 は描かない。
    /// ADR-89 (1)）
    pub(crate) clips: bool,
    /// 最も近い use の文脈の塗り（use の中身でなければ None）
    pub(crate) context: Option<UseContext>,
    /// `display: contents` で自分の箱を作らない g・use・入れ子の svg（変形・位置・表示の領域・効果を使わずに子を描く。木を
    /// 作る段は参照の辺の効果（clip-path・mask・filter）も使わない。ADR-114 (8)）
    pub(crate) contents: bool,
    /// 指定の値の文脈（use の中身なら影の根の番号 `Shadow::roots`。文書なら NONE。`Styles::of_in`）
    #[allow(dead_code, reason = "木を作る段が参照の効果（単位 C・D）を文脈の値で読む。今は試験が見る")]
    pub(crate) shadow: u32,
}

/// たどり方。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct WalkOptions {
    /// 木を作る段のたどり方：use の参照先を use の文脈で展開し（参照先が積み上げにあれば輪：展開しない。輪として取り除いた
    /// 参照の先は 1 段だけ描き直し、その中でまた取り除いた参照に当たったら展開しない。ADR-86 (1)）、描く木に入らない要素の
    /// 部分木に降りない（要素そのものは渡す）
    pub(crate) build: bool,
}

/// use の文脈の塗り（use の中身の `context-fill`・`context-stroke` は use の塗りを使う。SVG 2 §13.3）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UseContext {
    /// 塗り（currentColor は使う側の要素の color で解く。Chrome と同じ。ADR-102）
    pub(crate) fill: CPaint,
    pub(crate) stroke: CPaint,
    /// それぞれの url の取り除いた辺を見る節（塗りを書いた use）
    pub(crate) fill_node: u32,
    pub(crate) stroke_node: u32,
}

impl Plain for UseContext {}

/// 積み上げの段。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Frame {
    computed: Computed,
    /// 子に掛ける変形
    ctm_children: Transform,
    /// 子の表示の領域
    vp_w: f64,
    vp_h: f64,
    node: u32,
    /// 次に見る子
    child: u32,
    /// 子の use の文脈（`Walker::ctx` の番号。なければ NONE）。use の参照先の段では自分が足した番号
    ctx: u32,
    has_vp: u8,
    /// 子が描く木に入りうる
    children_rendered: u8,
    known: u8,
    /// 子が文字の中（text の部分木）
    in_text: u8,
    /// use の参照先を 1 つだけ見る段（`child` だけを見て、兄弟を見ない。`node` は use）
    single: u8,
    /// 輪として取り除いた参照の先を描き直している中
    redraw: u8,
    pad: [u8; 2],
    /// 子の指定の値の文脈（影の根の番号。文書なら NONE。ADR-114 (8)）
    shadow: u32,
}

impl Plain for Frame {}

/// たどる段の積み上げの 1 段と use の文脈の大きさ（木を作る段の見積もり）。
pub(crate) const FRAME_BYTES: usize = size_of::<Frame>();
pub(crate) const CONTEXT_BYTES: usize = size_of::<UseContext>();

/// 文書を行きがけの順にたどり、要素ごとに `f` を呼ぶ（描く木に入らない要素も、計算した値を求めて渡す。use は展開しない）。
pub(crate) fn walk(
    d: &Document<'_>,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
) -> Result<(), Error> {
    walk_with(d, WalkOptions::default(), budget, f)
}

/// [`walk`] に、たどり方を選べるようにしたもの。
pub(crate) fn walk_with(
    d: &Document<'_>,
    opts: WalkOptions,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let Some(mut w) = Walker::start(d, opts, budget, f)? else { return Ok(()) };
    while w.step(f)? {}
    Ok(())
}

/// たどる途中の状態。
struct Walker<'a, 'd, 'b> {
    d: &'a Document<'d>,
    opts: WalkOptions,
    budget: &'b Budget<'b>,
    ids: PropIds,
    bufs: Bufs<'a>,
    base: Base,
    stack: MVec<'b, Frame>,
    /// 要素ごとの、積み上げにある数（use の輪を見つける。木を作るたどり方だけ）
    on_stack: MVec<'b, u32>,
    /// use の文脈の積み上げ
    ctx: MVec<'b, UseContext>,
    overflow_ids: [Option<crate::style::props::PropertyId>; 3],
}

impl<'a, 'd, 'b> Walker<'a, 'd, 'b> {
    /// 根を計算して `f` に渡し、根の段を積む（根が要素でなければ None）。
    fn start(
        d: &'a Document<'d>,
        opts: WalkOptions,
        budget: &'b Budget<'b>,
        f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
    ) -> Result<Option<Walker<'a, 'd, 'b>>, Error> {
        let doc = &d.xml;
        let input = d.input;
        let nodes = doc.nodes.as_slice();
        let Some(root) = nodes.first().filter(|n| n.kind == KIND_ELEMENT) else { return Ok(None) };
        let ids = PropIds::new();
        let bufs = Bufs { input, store: doc.store.as_slice(), sheet: d.sheet.text.as_slice() };
        let known = d.size.known().map(|s| (s.width, s.height));
        // 大きさを中身で決める文書（幅・高さ・viewBox のない根）の表示の領域は、書いた幅・高さ（% は 100 に対する割合）、
        // なければ 100（usvg の既定の大きさ。% の長さを解く基準。大きさそのものは中身の外接矩形で決める。ADR-99 (1)・ADR-102）
        let size = Some(d.size.viewport());
        let initial = Computed::initial(d.font_size);
        let mut base = Base {
            default_font: d.font_size,
            root_font: d.font_size,
            root_line: initial.line_height,
            viewport: size,
            // vw などは `@media` と同じ文書の大きさ（既定の文字の大きさで解いたもの。ADR-74 (7)）
            doc: d.media_size,
            outermost: true,
            content_sized: false,
        };
        budget.spend(cost::OP_STEP)?;
        // 中身で大きさを決める文書の根の変形の原点の既定は 0 0（usvg と同じ。書いた % は表示の領域で解く。ADR-101 (1)・ADR-102）
        let root_base = Base { content_sized: known.is_none(), ..base };
        let mut c0 = compute(&initial, d.styles.of(0), &ids, &bufs, &root_base, budget)?;
        // 根の `display: contents` は block になる（CSS Display 3 §2.5。Chrome も根の箱を作る）。受け継ぐ子にも渡さない
        c0.fx &= !crate::style::computed::FX_CONTENTS;
        base.root_font = c0.font_size;
        base.root_line = c0.line_height;
        base.outermost = false;
        // 根の viewBox の変形と、子の表示の領域
        // 幅か高さが 0 の viewBox の根は描かない（大きさは viewBox がないものとして決める。ADR-78 (7)）
        let mut root_drawn = true;
        // 大きさが決まる文書だけが viewBox の変形を持つ（中身で決める文書の表示の領域は書いた幅・高さか 100 で、変形はない。
        // ADR-102 (2)）
        // 根の viewBox は根が SVG の svg のときだけ読む（ほかの根は何も描かない。見積もりは SVG の svg の viewBox だけを数える：
        // 根が SVG でない文書の長い viewBox でファズが見つけた）
        let is_svg_root = root.ns == NS_SVG && root.local.of(input) == b"svg";
        let root_vb = if is_svg_root { view_box_of(doc, input, root, budget)? } else { None };
        let (root_ctm, root_vp) = match (known, root_vb) {
            (Some((w, h)), Some((vb, aspect))) => match view_box_transform(&vb, aspect, w, h) {
                Some(t) => (t, Some((vb.w, vb.h))),
                None => {
                    root_drawn = false;
                    (Transform::IDENTITY, size)
                }
            },
            // 大きさを中身で決める文書の幅か高さが 0 の viewBox：大きさは viewBox がないものとして中身の外接矩形で決め、何も
            // 描かない（ADR-78 (7)）。たどりは描く木を作る段が外接矩形だけを集めるために続ける（`bbox_only_root`）
            _ => (Transform::IDENTITY, size),
        };
        // 根の `display: none` と偽の条件（requiredExtensions・systemLanguage など）は描くことを止めない（Chrome は根の箱を
        // 必ず作り、背景も中身も描く。ADR-102。子の display と条件は今のまま効く）
        let root_ok = root.ns == NS_SVG && root.local.of(input) == b"svg" && root_drawn;
        // 根の svg の変形は viewBox の変形の外側に掛ける（usvg・Chrome と同じ。文書の 1 回目のレビュー）。原点の既定は表示の
        // 領域の真ん中（Chrome と同じ。usvg は原点。ADR-85 (1)）
        let root_own = c0.transform;
        let root_known = c0.transform_known != 0;
        let root_child = root_own.then(&root_ctm);
        let root_ok = root_ok && root_child.finite() && {
            let det = root_own.a * root_own.d - root_own.b * root_own.c;
            det != 0.0 && det.is_finite()
        };
        let root_child = if root_child.finite() { root_child } else { Transform::IDENTITY };
        f(&WalkItem {
            node: 0,
            parent: NONE,
            computed: c0,
            ctm: root_own,
            ctm_children: root_child,
            ctm_known: root_known,
            rendered: root_ok,
            viewport: size,
            clips: false,
            context: None,
            contents: false,
            shadow: NONE,
        })?;
        let mut w = Walker {
            d,
            opts,
            budget,
            ids,
            bufs,
            base,
            stack: MVec::new(budget),
            on_stack: MVec::new(budget),
            ctx: MVec::new(budget),
            overflow_ids: [b"overflow".as_slice(), b"overflow-x", b"overflow-y"]
                .map(|n| crate::style::props::lookup(n, false)),
        };
        if opts.build {
            if !root_ok {
                return Ok(None);
            }
            w.on_stack.resize_to(nodes.len(), 0)?;
            if let Some(x) = w.on_stack.get_mut(0) {
                *x = 1;
            }
        }
        let (vp_w, vp_h, has_vp) = match root_vp {
            Some((w, h)) => (w, h, 1),
            None => (0.0, 0.0, 0),
        };
        w.stack.push(Frame {
            computed: c0,
            ctm_children: root_child,
            vp_w,
            vp_h,
            node: 0,
            child: root.first_child,
            ctx: NONE,
            has_vp,
            children_rendered: u8::from(root_ok && c0.fx & crate::style::computed::FX_CV_HIDDEN == 0),
            known: u8::from(root_known),
            in_text: 0,
            single: 0,
            redraw: 0,
            pad: [0; 2],
            shadow: NONE,
        })?;
        Ok(Some(w))
    }

    /// 次の要素を 1 つ見る（積み上げが空なら偽）。
    fn step(&mut self, f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>) -> Result<bool, Error> {
        let budget = self.budget;
        let d = self.d;
        let doc = &d.xml;
        let input = d.input;
        let nodes = doc.nodes.as_slice();
        let Some(top) = self.stack.last().copied() else { return Ok(false) };
        budget.spend(cost::OP_STEP)?;
        // 次の要素の子（use の参照先の段は参照先だけ）
        let mut c = top.child;
        let mut next = NONE;
        if top.single != 0 {
            next = c;
            c = NONE;
        } else {
            while c != NONE {
                budget.spend(cost::OP_STEP)?;
                let Some(x) = nodes.get(c as usize) else { break };
                let after = x.next_sibling;
                if x.kind == KIND_ELEMENT {
                    next = c;
                    c = after;
                    break;
                }
                c = after;
            }
        }
        if let Some(t) = self.stack.last_mut() {
            t.child = c;
        }
        if next == NONE {
            if let Some(done) = self.stack.pop() {
                if done.single == 0 {
                    if let Some(x) = self.on_stack.get_mut(done.node as usize) {
                        *x = x.saturating_sub(1);
                    }
                } else {
                    self.ctx.truncate(done.ctx as usize);
                }
            }
            return Ok(true);
        }
        let Some(n) = nodes.get(next as usize) else { return Ok(true) };
        // 自分の条件が偽なら描かない。親の switch が選ばない印は、use の参照先として入ったときは効かない（Chrome・usvg と
        // 同じ。refs の HIDDEN_SWITCH。単位 3 のレビュー）
        let mark = d.refs.hidden.as_slice().get(next as usize).copied().unwrap_or(0);
        // use の中身（影の木）では、影の木の switch の選び方を使い、影の木から消える要素を描かない（Chrome と同じ。単位 B の
        // 1 回目のレビュー）
        use crate::doc::refs::{HIDDEN_SELF, HIDDEN_SWITCH, HIDDEN_SWITCH_USE};
        let in_use = top.ctx != NONE;
        let self_hidden = mark & HIDDEN_SELF != 0;
        let switch_hidden = if top.single != 0 {
            false
        } else if in_use {
            mark & HIDDEN_SWITCH_USE != 0
        } else {
            mark & HIDDEN_SWITCH != 0
        };
        let removed_in_use = in_use && !crate::css::matcher::kept_in_use_shadow(n, input);
        let vp = (top.has_vp != 0).then_some((top.vp_w, top.vp_h));
        let b = Base { viewport: vp, ..self.base };
        // use の中身は影の木の指定の値（ADR-114 (8)）
        let specs = d.styles.of_in(top.shadow, next);
        let comp = compute(&top.computed, specs, &self.ids, &self.bufs, &b, budget)?;
        let local = n.local.of(input);
        let svg_ns = n.ns == NS_SVG;
        // use の参照先の symbol は表示の領域として描く（SVG 2 §5.5）
        let symbol_instance = top.single != 0 && svg_ns && local == b"symbol";
        // display: contents（CSS Display 3 §2.8・付録 B。Chrome と同じ。ADR-114 (8)）：g・use・入れ子の svg は自分の箱を
        // 作らずに子を描く（変形・use の x・y・viewBox・表示の領域と切り取り・不透明度と効果・content-visibility は使わない。
        // 受け継ぎは残り、計算した値も contents のまま：子の `display: inherit` は contents）。ほかの要素（use の中の symbol も）
        // は display: none と同じ（単位 B の 1 回目のレビュー）
        let display_contents = comp.fx & FX_CONTENTS != 0;
        let box_less = display_contents && svg_ns && matches!(local, b"g" | b"use" | b"svg");
        // 箱を作らない要素は自分の変形・不透明度・効果・offset を使わない。変えるのは木を作る段に渡す値だけで、子が受け継ぐ
        // 計算した値はそのまま（`opacity: inherit` などは contents の要素の値。Chrome と同じ。単位 B の 2 回目のレビュー）
        let mut own = comp;
        if box_less {
            own.transform = Transform::IDENTITY;
            own.transform_known = 1;
            own.opacity = 1.0;
            own.blend = crate::style::computed::BLEND_NORMAL;
            own.fx &=
                !(FX_CLIP | FX_MASK | FX_FILTER | FX_BLEND | FX_ISOLATE | crate::style::computed::FX_CSS_TRANSFORM);
        }
        // 自分の条件（systemLanguage など）が偽でも、箱を作らない要素は子を描く（Chrome と同じ。単位 B の 3 回目のレビュー）
        let hidden = switch_hidden || (self_hidden && !box_less);
        // content-visibility: hidden は箱を作る要素でだけ中身を隠す
        let cv_hidden = comp.fx & crate::style::computed::FX_CV_HIDDEN != 0 && !box_less;
        let t = &own.transform;
        let det = t.a * t.d - t.b * t.c;
        let mut rendered = top.children_rendered != 0
            && svg_ns
            && known(local)
            && (!not_rendered(local) || symbol_instance)
            && fits(local, top.in_text != 0)
            && !hidden
            && !removed_in_use
            && comp.display_none == 0
            && (box_less || !display_contents)
            && det != 0.0
            && det.is_finite();
        let mut ctm = top.ctm_children.then(&own.transform);
        let mut known_ctm = top.known != 0 && own.transform_known != 0;
        let mut child_ctm = ctm;
        let mut child_vp = vp;
        // 属性の長さ（書いていない・壊れた値は 0。基準がなく解けない % は 0 にして「解けない」印を付ける）
        let mut len0 = |name: &[u8], axis: Axis| -> Result<f64, Error> {
            Ok(match attr_len(doc, input, n, name, &comp, &b, axis, budget)? {
                Some(Some(v)) => v,
                Some(None) => {
                    known_ctm = false;
                    0.0
                }
                None => 0.0,
            })
        };
        if box_less {
            // 箱を作らない：子は親の変形と表示の領域のまま
        } else if svg_ns && local == b"use" {
            // 木を作るたどり方は x・y を CSS のプロパティ（計算した値）として読む（ADR-84 (6)。M1 の照合の道具は属性だけ）
            let (x, y) = if self.opts.build {
                let gx = comp.geo.used(G_X, vp.map(|(w, _)| w));
                let gy = comp.geo.used(G_Y, vp.map(|(_, h)| h));
                // 基準のない % は 0 にして「解けない」印を付ける
                if gx.is_none() || gy.is_none() {
                    known_ctm = false;
                }
                (gx.unwrap_or(0.0), gy.unwrap_or(0.0))
            } else {
                (len0(b"x", Axis::X)?, len0(b"y", Axis::Y)?)
            };
            ctm = ctm.then(&Transform { e: x, f: y, ..Transform::IDENTITY });
            child_ctm = ctm;
        } else if svg_ns && (local == b"svg" || symbol_instance) {
            // 入れ子の svg：x・y・width・height（既定 100%）と viewBox。use の中の symbol は use の width・height が勝つ
            let x = len0(b"x", Axis::X)?;
            let y = len0(b"y", Axis::Y)?;
            let full =
                |axis: Axis| resolve(Length::new(100.0, Unit::Percent), comp.font_size, comp.line_height, &b, axis);
            // use の参照先の svg と symbol は use の width・height が勝つ（SVG 2 §5.6）
            let use_node = if top.single != 0 { nodes.get(top.node as usize) } else { None };
            let size_of = |name: &[u8], axis: Axis| -> Result<Option<f64>, Error> {
                if let Some(u) = use_node
                    && let Some(v) = attr_len(doc, input, u, name, &comp, &b, axis, budget)?
                {
                    return Ok(v);
                }
                Ok(match attr_len(doc, input, n, name, &comp, &b, axis, budget)? {
                    Some(v) => v,
                    None => full(axis),
                })
            };
            let w = size_of(b"width", Axis::X)?;
            let h = size_of(b"height", Axis::Y)?;
            let to = ctm.then(&Transform { e: x, f: y, ..Transform::IDENTITY });
            match (w, h) {
                (Some(w), Some(h)) if w > 0.0 && h > 0.0 => match view_box_of(doc, input, n, budget)? {
                    Some((vb, aspect)) => match view_box_transform(&vb, aspect, w, h) {
                        Some(t) => {
                            child_ctm = to.then(&t);
                            child_vp = Some((vb.w, vb.h));
                        }
                        None => rendered = false,
                    },
                    None => {
                        child_ctm = to;
                        child_vp = Some((w, h));
                    }
                },
                (Some(_), Some(_)) => rendered = false,
                // 表示の領域が決まらない（% の基準がない）
                _ => {
                    child_ctm = to;
                    child_vp = None;
                    known_ctm = false;
                }
            }
        }
        // 根からの変形があふれたら（大きな変形の入れ子）、描かず、解けない印にして有限に保つ（文書の 4 回目のレビュー）
        if !ctm.finite() || !child_ctm.finite() {
            ctm = Transform::IDENTITY;
            child_ctm = Transform::IDENTITY;
            known_ctm = false;
            rendered = false;
        }
        // 表示の領域で切るか（入れ子の svg・use の中の symbol。overflow が visible・auto なら切らない）
        let clips = svg_ns
            && !box_less
            && (local == b"svg" || symbol_instance)
            && !overflow_visible(specs, self.overflow_ids, &self.bufs, budget)?;
        let context = if top.ctx == NONE { None } else { self.ctx.get(top.ctx as usize).copied() };
        f(&WalkItem {
            node: next,
            parent: top.node,
            computed: own,
            ctm,
            ctm_children: child_ctm,
            ctm_known: known_ctm,
            rendered,
            viewport: vp,
            clips,
            context,
            contents: box_less,
            shadow: top.shadow,
        })?;
        // 木を作るたどり方は、描く木に入らない要素の部分木に降りない
        if self.opts.build && !rendered {
            return Ok(true);
        }
        let (vp_w, vp_h, has_vp) = match child_vp {
            Some((w, h)) => (w, h, 1),
            None => (0.0, 0.0, 0),
        };
        let frame = Frame {
            computed: comp,
            ctm_children: child_ctm,
            vp_w,
            vp_h,
            node: next,
            child: n.first_child,
            ctx: top.ctx,
            has_vp,
            // use の中の symbol は子を描く（SVG 2 §5.5。ほかの文脈の symbol は描く木に入らない）
            // content-visibility: hidden の入れ物は中身を描かない（Chrome と同じ）
            children_rendered: u8::from(rendered && (renders_children(local) || symbol_instance) && !cv_hidden),
            known: u8::from(known_ctm),
            in_text: u8::from(top.in_text != 0 || (svg_ns && local == b"text")),
            single: 0,
            redraw: top.redraw,
            pad: [0; 2],
            shadow: top.shadow,
        };
        self.stack.push(frame)?;
        if let Some(x) = self.on_stack.get_mut(next as usize) {
            *x = x.saturating_add(1);
        }
        if self.opts.build && svg_ns && local == b"use" {
            self.expand_use(&frame, top.redraw, context, cv_hidden)?;
        }
        Ok(true)
    }

    /// use の参照先を use の文脈で展開する段を積む（参照先が積み上げにあれば輪：積まない。取り除いた参照は、描き直しの
    /// 中でなければ 1 段だけ描き直す）。
    fn expand_use(
        &mut self,
        frame: &Frame,
        redraw: u8,
        outer: Option<UseContext>,
        cv_hidden: bool,
    ) -> Result<(), Error> {
        let budget = self.budget;
        let nodes = self.d.xml.nodes.as_slice();
        let mut edge = None;
        for e in self.d.refs.of(frame.node) {
            budget.spend(cost::OP_STEP)?;
            if e.kind == crate::doc::refs::EDGE_USE {
                edge = Some(*e);
                break;
            }
        }
        let Some(e) = edge else { return Ok(()) };
        let removed = e.removed != 0;
        if !nodes.get(e.target as usize).is_some_and(|x| x.kind == KIND_ELEMENT)
            || self.on_stack.get(e.target as usize).copied() != Some(0)
            || (removed && redraw != 0)
        {
            return Ok(());
        }
        // use の中身の context-fill・context-stroke が使う塗り（use の塗りがまた文脈の塗りなら、外の use の文脈から）
        let c = &frame.computed;
        let pick = |p: CPaint| -> (CPaint, u32) {
            match (p.kind, outer) {
                (PAINT_CONTEXT_FILL, Some(o)) => (o.fill, o.fill_node),
                (PAINT_CONTEXT_STROKE, Some(o)) => (o.stroke, o.stroke_node),
                (PAINT_CONTEXT_FILL | PAINT_CONTEXT_STROKE, None) => (CPaint::NONE, frame.node),
                _ => (p, frame.node),
            }
        };
        let (fill, fill_node) = pick(c.fill);
        let (stroke, stroke_node) = pick(c.stroke);
        let at = self.ctx.len();
        self.ctx.push(UseContext { fill, stroke, fill_node, stroke_node })?;
        // 参照先の部分木は影の木の指定の値で（use のいる文脈から引く。照らし直していなければ文書のもの）
        let shadow = self.d.styles.shadow.use_root(frame.shadow, frame.node, budget)?;
        self.stack.push(Frame {
            child: e.target,
            ctx: at as u32,
            children_rendered: u8::from(!cv_hidden),
            single: 1,
            redraw: redraw | u8::from(removed),
            shadow,
            ..*frame
        })?;
        Ok(())
    }
}

/// 要素の `overflow` が visible か auto か（受け継がない。書いていなければ偽：UA の規則で入れ子の svg と symbol は hidden）。
/// `specs` は要素の指定の値（文脈のもの）。
fn overflow_visible(
    specs: &[crate::style::cascade::Specified],
    ids: [Option<crate::style::props::PropertyId>; 3],
    bufs: &Bufs<'_>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    // 書いた宣言の値が見えるか（書いていなければ None）。initial・unset は初期の値 visible（受け継がない）。inherit は切ると
    // みなす（M2 は描かない側に倒す）。言葉はどれも visible か auto なら見える
    let read = |id: Option<crate::style::props::PropertyId>| -> Result<Option<bool>, Error> {
        for s in specs {
            budget.spend(cost::OP_STEP)?;
            if Some(s.prop) != id {
                continue;
            }
            match s.wide {
                crate::style::cascade::WIDE_NONE => {}
                crate::style::cascade::WIDE_INHERIT => return Ok(Some(false)),
                // revert は既定の規則（入れ子の svg・symbol は hidden）：書いていないときと同じ（ADR-116 (1)）
                crate::style::cascade::WIDE_REVERT => return Ok(None),
                _ => return Ok(Some(true)),
            }
            let mut v = Values::new(bufs.of(s.src), s.value, budget);
            let mut any = false;
            while !v.at_end()? {
                budget.spend(cost::OP_STEP)?;
                // overlay は auto と同じ（Chrome と同じ。単位 3 の 6 回目のレビュー）
                if !(v.eat_ident(b"visible")? || v.eat_ident(b"auto")? || v.eat_ident(b"overlay")?) {
                    return Ok(Some(false));
                }
                any = true;
            }
            return Ok(Some(any));
        }
        Ok(None)
    };
    let [all, x, y] = ids;
    let (all, x, y) = (read(all)?, read(x)?, read(y)?);
    // どれかが見えない値なら切る側（まとめと長い名前の勝ち負けは節ごとの勝った宣言に残らないので、`overflow: hidden` の
    // あとの `overflow-x: visible` のような書き方も切る側にして NotYet に倒す。単位 3 の 5 回目のレビュー）。書いていない
    // 軸は既定の hidden
    if all == Some(false) || x == Some(false) || y == Some(false) {
        return Ok(false);
    }
    Ok(all == Some(true) || (x == Some(true) && y == Some(true)))
}

/// 属性の長さ（単位のない数も受ける）をユーザー単位に解く。書いていない・`auto`・壊れた値は None、基準がなく解けない
/// （表示の領域のない % など）なら `Some(None)`。
#[allow(clippy::too_many_arguments, reason = "長さの文脈をまとめて渡す")]
fn attr_len(
    doc: &XmlDoc,
    input: &[u8],
    n: &Node,
    name: &[u8],
    c: &Computed,
    base: &Base,
    axis: Axis,
    budget: &Budget<'_>,
) -> Result<Option<Option<f64>>, Error> {
    let budget = budget_ref(budget);
    let Some(v) = doc.attr(input, n, NS_NONE, name, budget)? else { return Ok(None) };
    let mut vals = Values::new(v, Span::new(0, v.len()), budget);
    let Some(l) = vals.length(true)? else { return Ok(None) };
    if !vals.at_end()? {
        return Ok(None);
    }
    Ok(Some(resolve(l, c.font_size, c.line_height, base, axis)))
}

/// 大きさを中身で決める文書で、根の viewBox の幅か高さが 0 か（大きさは viewBox がないものとして中身の外接矩形で決め、
/// 何も描かない。ADR-78 (7)。描く木を作る段は外接矩形だけを集める）。
/// 読む段が大きさの規則と一緒に求めたもの（木を作る段で viewBox を読み直さない。読み直す手間は木を作る段の見積もりに
/// 入らない：根が SVG でない文書の長い viewBox でファズが見つけた）。
pub(crate) fn bbox_only_root(d: &Document<'_>) -> bool {
    d.size.zero_view_box()
}

/// 要素の `viewBox`（負の幅・高さの壊れたものは None。幅か高さが 0 のものは返し、呼び手が描かない）と
/// `preserveAspectRatio`。
fn view_box_of(doc: &XmlDoc, input: &[u8], n: &Node, budget: &Budget<'_>) -> Result<Option<(ViewBox, Aspect)>, Error> {
    let budget = budget_ref(budget);
    let Some(v) = doc.attr(input, n, NS_NONE, b"viewBox", budget)? else { return Ok(None) };
    let Some(vb) = values::view_box(v, Span::new(0, v.len()), budget)? else {
        return Ok(None);
    };
    let aspect = match doc.attr(input, n, NS_NONE, b"preserveAspectRatio", budget)? {
        Some(a) => values::aspect(a, Span::new(0, a.len()), budget)?.unwrap_or(Aspect::DEFAULT),
        None => Aspect::DEFAULT,
    };
    Ok(Some((vb, aspect)))
}

/// 使う塗り。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Used {
    None,
    Color(Color),
    /// 塗りの参照先（グラデーションか pattern の要素）
    Server(u32),
    /// 参照の輪で取り除いた塗り
    Cut,
    ContextFill,
    ContextStroke,
}

/// 要素 `node` の塗り `p`（`fill` なら `is_fill`）を、参照先と代わりで解く（`color` は要素の `color`）。url の参照先が
/// グラデーション・pattern でないか見つからなければ代わり（書いていなければ none。SVG 2 §13.2）。
pub(crate) fn used_paint(
    d: &Document<'_>,
    node: u32,
    p: &CPaint,
    is_fill: bool,
    color: Color,
    budget: &Budget<'_>,
) -> Result<Used, Error> {
    let budget = budget_ref(budget);
    let fallback = |p: &CPaint| {
        if p.fallback == FALLBACK_COLOR { Used::Color(p.used_color(color)) } else { Used::None }
    };
    match p.kind {
        PAINT_NONE => return Ok(Used::None),
        PAINT_CONTEXT_FILL => return Ok(Used::ContextFill),
        PAINT_CONTEXT_STROKE => return Ok(Used::ContextStroke),
        PAINT_URL => {}
        _ => return Ok(Used::Color(p.used_color(color))),
    }
    let doc = &d.xml;
    let bufs = Bufs { input: d.input, store: doc.store.as_slice(), sheet: d.sheet.text.as_slice() };
    let buf = bufs.of(p.src);
    let mut scratch: MVec<'_, u8> = MVec::new(budget);
    if p.escaped != 0 {
        for c in decode_string(buf, p.href, budget) {
            let (b, n) = crate::css::select::utf8_pub(c?);
            scratch.append_slice(b.get(..n).unwrap_or(&[]))?;
        }
    } else {
        scratch.append_slice(p.href.of(buf))?;
    }
    let v = super::trim_ws(scratch.as_slice(), budget)?;
    let Some(id) = v.strip_prefix(b"#") else { return Ok(fallback(p)) };
    let Some(t) = d.ids.find(doc, d.input, id, budget)? else { return Ok(fallback(p)) };
    let server = doc.node(t).is_some_and(|x| {
        x.ns == NS_SVG && matches!(x.local.of(d.input), b"linearGradient" | b"radialGradient" | b"pattern")
    });
    if !server {
        return Ok(fallback(p));
    }
    let kind = if is_fill { EDGE_FILL } else { EDGE_STROKE };
    let mut cut = false;
    for e in d.refs.of(node) {
        budget.spend(cost::OP_STEP)?;
        if e.kind == kind && e.target == t && e.removed != 0 {
            cut = true;
            break;
        }
    }
    Ok(if cut { Used::Cut } else { Used::Server(t) })
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
