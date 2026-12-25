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
//!   部分木の中でない。変形が逆にできない（行列式が 0）要素と、幅か高さが 0 の viewBox の svg（根なら文書の全体）と、overflow で
//!   切る幅か高さが 0 以下の入れ子の svg・use の中の symbol は、部分木ごと描かない（切らないものは viewBox の変形を使わずに描く。
//!   CSS Transforms 1 §6・SVG 2 §8.2。ADR-78 (7)・ADR-169 (4)）

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::decode_string;
use crate::doc::Document;
use crate::doc::needs::known;
use crate::doc::refs::{EDGE_FILL, EDGE_STROKE, fits, not_rendered, renders_children};
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::style::computed::{
    Axis, Base, Bufs, CDecl, CPaint, Computed, FALLBACK_COLOR, FX_BLEND, FX_CLIP, FX_CONTENTS, FX_FILTER, FX_ISOLATE,
    FX_MASK, G_X, G_Y, LINK_CUT, LINK_LIVE, PAINT_CONTEXT_FILL, PAINT_CONTEXT_STROKE, PAINT_NONE, PAINT_URL, PropIds,
    compute, resolve, upright,
};
use crate::style::text_values::{Role, TextCx, TextIds, TextValues, text_values};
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
    /// 子を表示の領域で切る（入れ子の svg・use の中の symbol で、計算した `overflow-x` が hidden・scroll・clip のもの。marker は
    /// 型紙の根の箱の切り取り。ADR-89 (1)・ADR-167 (1)）
    pub(crate) clips: bool,
    /// overflow で切るかが決まらない（まとめと overflow-x の両方を書いて食い違う・inherit（marker の inherit は除く）。木を作る段が
    /// まだ描かない。ADR-167 (1)）
    pub(crate) clip_unsure: bool,
    /// 入れ子の svg・use の中の symbol の表示の領域（`ctm` の座標系の x・y・x ＋ width・y ＋ height。決まらなければ空。C6）
    pub(crate) vrect: crate::geom::Rect,
    /// 親の子に掛ける変形（型紙の中身なら型紙の座標系）と、それが解けたか（transform-box の図形が自分の変形を掛ける元。C6 の
    /// 1 回目のレビュー）
    pub(crate) parent_ctm: Transform,
    pub(crate) parent_known: bool,
    /// 最も近い use の文脈の塗り（use の中身でなければ None）
    pub(crate) context: Option<UseContext>,
    /// `display: contents` で自分の箱を作らない g・use・入れ子の svg（変形・位置・表示の領域・効果を使わずに子を描く。木を
    /// 作る段は参照の辺の効果（clip-path・mask・filter）も使わない。ADR-114 (8)）
    pub(crate) contents: bool,
    /// 指定の値の文脈（use の中身なら影の根の番号 `Shadow::roots`。文書なら NONE。`Styles::of_in`）
    #[allow(dead_code, reason = "木を作る段が参照の効果（単位 C・D）を文脈の値で読む。今は試験が見る")]
    pub(crate) shadow: u32,
    /// たどる文脈（[`MODE_MAIN`] など。要素のいる所の文脈）
    pub(crate) mode: u8,
    /// 型紙の根（参照される clipPath・mask・pattern・marker・グラデーションと、feImage の参照先をもう 1 度見る段。[`MODE_CLIP`]・
    /// [`MODE_MASK`]・[`MODE_GRADIENT`]・[`MODE_PATTERN`]・[`MODE_MARKER`]・[`MODE_IMAGE`]。ほかは 0。ADR-123・M4 の単位 C2）
    pub(crate) content_root: u8,
    /// 子へ降りる（描く要素・型紙の根・型紙への道）
    pub(crate) descends: bool,
    /// clipPath の中で、変形が逆にできないことのほかは描く子（Chrome は clip の子の和の型を決める 42 の境に数える。ADR-126）
    pub(crate) clip_counted: bool,
    /// feImage の参照先（描くもの）を文書の位置で見た：部分木のあとで型紙 [`MODE_IMAGE`] の根としてもう 1 度渡す（木を作る段が
    /// 型紙の場所を文書の順に取る。M4 の単位 C2）
    pub(crate) image_target: bool,
    /// 入れ子の svg・use の中の symbol の表示の領域の長さ（x・y・width・height。書かない width・height は 100%）のどれかが %。
    /// feImage の参照先の型紙の中の use は、属性の x・y のどれかが %（CSS の x・y は見ない。Chrome と同じ）
    /// （feImage の参照先の型紙が % の長さを持つかの印の 1 つ。Chrome は % の長さのある参照先を、表示の領域 → 部分領域の写しで
    /// 描く。M4 の単位 E1c。ADR-209 (1)(e)）
    pub(crate) rel_vp: bool,
}

/// たどる文脈（[`WalkItem::mode`]）：描く木。
pub(crate) const MODE_MAIN: u8 = 0;
/// 描かない入れ物（defs など）の中を、参照される clipPath・mask へ降りる道（何も描かない。ADR-123）。
pub(crate) const MODE_PASS: u8 = 1;
/// clipPath の中身（型紙。clipPath の変形の座標系。ADR-123）。
pub(crate) const MODE_CLIP: u8 = 2;
/// mask の中身（型紙。mask の要素の座標系）。
pub(crate) const MODE_MASK: u8 = 3;
/// グラデーションの中身（stop を集める。何も描かない。C3）。
pub(crate) const MODE_GRADIENT: u8 = 4;
/// pattern の中身（型紙。pattern の中身の座標系。C4）。
pub(crate) const MODE_PATTERN: u8 = 5;
/// marker の中身（型紙。marker の中身の座標系＝viewBox の座標。C5）。
pub(crate) const MODE_MARKER: u8 = 6;
/// feImage が参照する要素（型紙。要素の文書の親のユーザー座標系で、要素そのものから描く。祖先の変形は効かない。M4 の単位 C2）。
pub(crate) const MODE_IMAGE: u8 = 7;
/// 描かない入れ物の中を、feImage の参照先へ降りる道（Chrome の箱の規則 [`box_display_ok`]・[`box_conditions_ok`] で降りる。
/// 何も描かず、型紙の根と clipPath・mask への道を作らない：参照先のない文書と同じ。M4 の単位 C2 の 1 回目のレビュー）。
pub(crate) const MODE_IMAGE_PASS: u8 = 8;
/// 木を作るたどり方に渡す要素ごとの印（[`walk_build`]）：参照される clipPath・mask などの型紙と、feImage の参照先への道にある。
pub(crate) const WANT_PATH: u8 = 1;
/// 木を作るたどり方に渡す要素ごとの印：参照される clipPath・mask そのもの。
pub(crate) const WANT_ROOT: u8 = 2;
/// 木を作るたどり方に渡す要素ごとの印：feImage が参照する要素（文書の位置で見たあと、型紙としてもう 1 度見る。M4 の単位 C2）。
pub(crate) const WANT_IMAGE: u8 = 4;
/// 木を作るたどり方に渡す要素ごとの印：feImage の参照先への道にある（[`MODE_IMAGE_PASS`] で降りる。M4 の単位 C2）。
pub(crate) const WANT_IMAGE_PATH: u8 = 8;

/// 1 つだけを見る段（[`Frame::single`]）：use の参照先・feImage の参照先をもう 1 度見る（M4 の単位 C2）。
const SINGLE_USE: u8 = 1;
const SINGLE_IMAGE: u8 = 2;

/// 子の段の欄（[`Walker::push_frame`] に渡す）。
#[derive(Debug, Clone, Copy)]
struct ChildFrame {
    mode: u8,
    children_rendered: u8,
    ctm: Transform,
    known: bool,
    vp: Option<(f64, f64)>,
    in_text: u8,
    clips: u8,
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
    /// 1 つだけを見る段（`child` だけを見て、兄弟を見ない）：[`SINGLE_USE`] は use の参照先（`node` は use）、[`SINGLE_IMAGE`]
    /// は feImage の参照先を型紙の根としてもう 1 度見る段（`node` は参照先の文書の親。M4 の単位 C2）
    single: u8,
    /// 輪として取り除いた参照の先を描き直している中
    redraw: u8,
    /// 子のたどる文脈（[`MODE_MAIN`] など）
    mode: u8,
    /// この要素が表示の領域で切るか（入れ子の svg・use の中の symbol・marker。子の marker の overflow: inherit が受け継ぐ。C5）：
    /// 0 は切らない、1 は切る、[`CLIPS_UNSURE`] は決まらない（inherit・まとめと overflow-x の食い違い。C6 の 3 回目のレビュー）
    clips: u8,
    /// 子の指定の値の文脈（影の根の番号。文書なら NONE。ADR-114 (8)）
    shadow: u32,
}

impl Plain for Frame {}

impl Frame {
    /// `ctm_children` が恒等から始まる段か：型紙の根・feImage の参照先をもう 1 度見る段・型紙への道の marker。
    fn starts_over(&self, d: &Document<'_>) -> bool {
        if self.single != 0 {
            return self.single == SINGLE_IMAGE;
        }
        let pass = matches!(self.mode, MODE_PASS | MODE_IMAGE_PASS);
        match d.xml.node(self.node).map(|n| n.local.of(d.input)) {
            Some(b"marker") => true,
            Some(b"clipPath" | b"mask" | b"pattern") => !pass,
            _ => false,
        }
    }
}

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

/// 描く `text` に着いたときに渡す、文字の値の始まり（[`walk_build`]）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct TextStart {
    /// `text` の値（[`TextValues::adjust_owner`] は [`TextStart::owner`] を指すときも、たどりの中の番号のまま）
    pub(crate) values: TextValues,
    /// `font-size-adjust: from-font` を祖先が書いているとき、その祖先の値
    pub(crate) owner: Option<TextValues>,
    /// `text` の中の長さの文脈
    pub(crate) base: Base,
    /// [`WalkItem::ctm`] の元の座標系（根か、いちばん内側の型紙の中身）から、文書の画素までの変形。型紙の中では、型紙を**置いた場所**の
    /// もの：文字の大きさの倍率は、使う側でなく置いた場所で決まる（Chrome と同じ）
    pub(crate) place: Transform,
}

/// 木を作るたどり方で、参照される clipPath・mask の中身（型紙）にも降りる（`wants` は要素ごとの [`WANT_PATH`]・
/// [`WANT_ROOT`]・[`WANT_IMAGE`]。ADR-123）。`images` は feImage の参照先のうち描くもの（節の昇順。[`WANT_IMAGE`] の印の
/// 節を文書の位置で見たあと、型紙 [`MODE_IMAGE`] の根としてもう 1 度渡す。M4 の単位 C2）。
///
/// 描く `text`（[`WalkItem::rendered`]）では、その値を `f` を呼ぶ前に `out` へ置く（ほかの要素では空）。祖先の値は、初めて `text` に
/// 着いたときに求めて、段が外れるまで持つ（`text` のない所では何も払わない）。
pub(crate) fn walk_build(
    d: &Document<'_>,
    wants: &[u8],
    images: &[u32],
    budget: &Budget<'_>,
    out: &core::cell::Cell<Option<TextStart>>,
    f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
) -> Result<(), Error> {
    walk_text(d, &Goals { wants, images, only: &[] }, budget, out, f)
}

/// 木を作るたどり方の、降りる先（どれも空なら、文書の木だけを全部見る）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Goals<'a> {
    /// 要素ごとの [`WANT_PATH`]・[`WANT_ROOT`]・[`WANT_IMAGE`]（空なら型紙に降りない）
    pub(crate) wants: &'a [u8],
    /// feImage の参照先のうち描くもの（節の昇順。[`walk_build`]）
    pub(crate) images: &'a [u32],
    /// 節ごとの、降りるかの印（0 の部分木を見ない。根はいつも見る。空なら全部を見る）
    pub(crate) only: &'a [u8],
}

impl Goals<'_> {
    const NONE: Goals<'static> = Goals { wants: &[], images: &[], only: &[] };

    fn skips(&self, node: u32) -> bool {
        self.only.get(node as usize) == Some(&0)
    }
}

/// [`walk_build`] の、[`Goals::only`] まで渡せるもの。
pub(crate) fn walk_text(
    d: &Document<'_>,
    goals: &Goals<'_>,
    budget: &Budget<'_>,
    out: &core::cell::Cell<Option<TextStart>>,
    f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let mut w = Walker::start_walk(d, WalkOptions { build: true }, goals, budget, f);
    let Some(w) = w.as_mut().map_err(|e| *e)? else { return Ok(()) };
    let ids = TextIds::new();
    w.text = Some(TextStack { ids: &ids, levels: MVec::new(budget), out });
    w.go_through(f)
}

/// 文字の値の 1 段。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct TextLevel {
    values: TextValues,
    /// `ctm_children` の元の座標系から文書の画素までの変形（[`TextStart::place`]）
    place: Transform,
}

impl Plain for TextLevel {}

/// 文字の値の積み上げ（`levels` の番号は [`Walker::stack`] と同じ。`text` に着くまでは空のまま）。
struct TextStack<'a, 'b> {
    ids: &'a TextIds,
    levels: MVec<'b, TextLevel>,
    out: &'a core::cell::Cell<Option<TextStart>>,
}

/// [`walk`] に、たどり方を選べるようにしたもの。
pub(crate) fn walk_with(
    d: &Document<'_>,
    opts: WalkOptions,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let mut w = Walker::start_walk(d, opts, &Goals::NONE, budget, f);
    let Some(w) = w.as_mut().map_err(|e| *e)? else { return Ok(()) };
    w.go_through(f)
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
    /// 木を作るたどり方だけ
    goals: &'a Goals<'a>,
    /// 文字の値（[`walk_build`] だけ）
    text: Option<TextStack<'a, 'b>>,
}

impl<'a, 'd, 'b> Walker<'a, 'd, 'b> {
    /// 根を計算して `f` に渡し、根の段を積む（根が要素でなければ None）。
    fn start_walk(
        d: &'a Document<'d>,
        opts: WalkOptions,
        goals: &'a Goals<'a>,
        budget: &'b Budget<'b>,
        f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
    ) -> Result<Option<Walker<'a, 'd, 'b>>, Error> {
        let doc = &d.xml;
        let input = d.input;
        let nodes = doc.nodes.as_slice();
        let Some(root) = nodes.first().filter(|n| n.kind == KIND_ELEMENT) else { return Ok(None) };
        let ids = PropIds::new();
        let bufs = d.bufs();
        let known = d.size.known().map(|s| (s.width, s.height));
        // 大きさを中身で決める文書（幅・高さ・viewBox のない根）の表示の領域は、書いた幅・高さ（% は 100 に対する割合）、
        // なければ 100（usvg の既定の大きさ。% の長さを解く基準。大きさそのものは中身の外接矩形で決める。ADR-99 (1)・ADR-102）
        let size = Some(d.size.viewport());
        let (c0, base) = root_values(d, opts.build, &ids, &bufs, budget)?;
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
            clip_unsure: false,
            vrect: crate::geom::Rect::EMPTY,
            parent_ctm: Transform::IDENTITY,
            parent_known: true,
            context: None,
            contents: false,
            shadow: NONE,
            mode: MODE_MAIN,
            content_root: 0,
            descends: true,
            clip_counted: false,
            image_target: false,
            rel_vp: false,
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
            goals,
            text: None,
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
            mode: MODE_MAIN,
            clips: 0,
            shadow: NONE,
        })?;
        Ok(Some(w))
    }

    /// いちばん上の段を外す。
    fn leave(&mut self) {
        if let Some(done) = self.stack.pop() {
            if done.single == 0 {
                if let Some(x) = self.on_stack.get_mut(done.node as usize) {
                    *x = x.saturating_sub(1);
                }
            } else if done.single == SINGLE_USE {
                self.ctx.truncate(done.ctx as usize);
            }
            self.trim_text();
        }
    }

    /// 積み上げが空になるまで見る。
    #[inline(never)]
    fn go_through(&mut self, f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>) -> Result<(), Error> {
        let mut late = None;
        while self.step(f, &mut late)? {
            if let Some((item, base)) = &late {
                self.deliver(item, base, f)?;
                if item.image_target {
                    self.push_image(item.node)?;
                }
                late = None;
            }
        }
        Ok(())
    }

    /// 次の要素を 1 つ見る（積み上げが空なら偽）。木を作るときの `text` は `f` に渡さず、`late` に入れて返す：文字を組む段は深く積む
    /// ので、この大きな枠の外で渡す（NFR-03）。中には降りないので、渡したあとにここですることは残っていない。
    fn step(
        &mut self,
        f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
        late: &mut Option<(WalkItem, Base)>,
    ) -> Result<bool, Error> {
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
            self.leave();
            return Ok(true);
        }
        let Some(n) = nodes.get(next as usize) else { return Ok(true) };
        if self.goals.skips(next) {
            return Ok(true);
        }
        // 自分の条件が偽なら描かない。親の switch が選ばない印は、use の参照先として入ったときは効かない（Chrome・usvg と
        // 同じ。refs の HIDDEN_SWITCH。単位 3 のレビュー）
        let mark = d.refs.hidden.as_slice().get(next as usize).copied().unwrap_or(0);
        // use の中身（影の木）では、影の木の switch の選び方を使い、影の木から消える要素を描かない（Chrome と同じ。単位 B の
        // 1 回目のレビュー）
        use crate::doc::refs::{HIDDEN_SELF, HIDDEN_SWITCH, HIDDEN_SWITCH_USE};
        let in_use = top.ctx != NONE;
        let self_hidden = mark & HIDDEN_SELF != 0;
        // feImage の参照先をもう 1 度見る段は文書の中と同じ（選ばれない switch の子は描かない：Chrome と同じ。M4 の単位 C2）
        let use_single = top.single == SINGLE_USE;
        let image_single = top.single == SINGLE_IMAGE;
        let switch_hidden = if use_single {
            false
        } else if in_use {
            mark & HIDDEN_SWITCH_USE != 0
        } else {
            mark & HIDDEN_SWITCH != 0
        };
        let removed_in_use = in_use && !crate::css::matcher::kept_in_use_shadow(n, input);
        let here = NodePlace { root: top.shadow, node: next };
        let vp = (top.has_vp != 0).then_some((top.vp_w, top.vp_h));
        let b = Base { viewport: vp, ..self.base };
        // 大きな値は写さずに借りる（積み上げの枠を小さくする）
        let comp = self.computed_of(&top, next, &b);
        let comp = comp.as_ref().map_err(|e| *e)?;
        let local = n.local.of(input);
        let svg_ns = n.ns == NS_SVG;
        // use の参照先の symbol は表示の領域として描く（SVG 2 §5.5）
        let symbol_instance = use_single && svg_ns && local == b"symbol";
        // display: contents（CSS Display 3 §2.8・付録 B。Chrome と同じ。ADR-114 (8)）：g・use・入れ子の svg は自分の箱を
        // 作らずに子を描く（変形・use の x・y・viewBox・表示の領域と切り取り・不透明度と効果・content-visibility は使わない。
        // 受け継ぎは残り、計算した値も contents のまま：子の `display: inherit` は contents）。ほかの要素（use の中の symbol も）
        // は display: none と同じ（単位 B の 1 回目のレビュー）
        let display_contents = comp.fx & FX_CONTENTS != 0;
        let box_less = display_contents && svg_ns && matches!(local, b"g" | b"use" | b"svg");
        // 箱を作らない要素は自分の変形・不透明度・効果・offset を使わない。変えるのは木を作る段に渡す値だけで、子が受け継ぐ
        // 計算した値はそのまま（`opacity: inherit` などは contents の要素の値。Chrome と同じ。単位 B の 2 回目のレビュー）
        // （計算した値の写しを積み上げの枠に重ねて持たないよう、変えるのは渡す直前の `WalkItem` の中だけ。C5）
        let (own_transform, own_known) =
            if box_less { (Transform::IDENTITY, 1u8) } else { (comp.transform, comp.transform_known) };
        // 自分の条件（systemLanguage など）が偽でも、箱を作らない要素は子を描く（Chrome と同じ。単位 B の 3 回目のレビュー）
        let hidden = switch_hidden || (self_hidden && !box_less);
        // content-visibility: hidden は箱を作る要素でだけ中身を隠す
        let cv_hidden = comp.fx & crate::style::computed::FX_CV_HIDDEN != 0 && !box_less;
        let t = &own_transform;
        let det = t.a * t.d - t.b * t.c;
        let mut drawable = top.children_rendered != 0
            && svg_ns
            && known(local)
            && (!not_rendered(local) || symbol_instance)
            && fits(local, top.in_text != 0)
            && !hidden
            && !removed_in_use
            && comp.display_none == 0
            && (box_less || !display_contents);
        // clipPath の中身は図形・文字と、図形・文字を指す use だけ（g・display: contents の use などは使わない。Chrome と同じ。
        // ADR-126）
        if top.mode == MODE_CLIP {
            let shape =
                matches!(local, b"rect" | b"circle" | b"ellipse" | b"line" | b"polyline" | b"polygon" | b"path")
                    || local == b"text";
            drawable = drawable && (shape || (top.single == 0 && local == b"use" && !box_less));
        }
        let mut rendered = drawable && det != 0.0 && det.is_finite();
        let clip_counted = top.mode == MODE_CLIP && drawable;
        // 表示の領域で切るか（入れ子の svg・use の中の symbol。計算した overflow-x が hidden・scroll・clip なら切る。inherit と、
        // まとめと overflow-x の食い違う書き方はまだ描かない。ADR-167 (1)）。表示の領域の大きさが 0 以下のときの描き方も決める
        // marker の要素は箱で切るか（同じ規則。overflow-x の inherit は親の値：親が表示の領域で切るか。Chrome と同じ。木を作る段が
        // marker の型紙の根で読む。C5）
        let (clips, overflow_unsure) =
            if svg_ns && !box_less && (local == b"svg" || symbol_instance || local == b"marker") {
                match overflow_x(d.styles.of_in(top.shadow, next), self.overflow_ids, &self.bufs, budget)? {
                    OverflowX::Clip(c) => (c, false),
                    // 親が決まらなければ marker も決まらない（C6 の 3 回目のレビュー）
                    OverflowX::Inherit if local == b"marker" => match top.clips {
                        CLIPS_UNSURE => (false, true),
                        c => (c != 0, false),
                    },
                    OverflowX::Inherit | OverflowX::Unsure => (false, true),
                }
            } else {
                (false, false)
            };
        // 描き方が決まらない（overflow のほか、use の読めない大きさ。marker が受け継ぐのは overflow の決まらなさだけ。C6 の 5 回目の
        // レビュー）
        let mut clip_unsure = overflow_unsure;
        let mut ctm = top.ctm_children.then(&own_transform);
        let mut known_ctm = top.known != 0 && own_known != 0;
        let mut child_ctm = ctm;
        let mut child_vp = vp;
        let mut vrect = crate::geom::Rect::EMPTY;
        let mut rel_vp = false;
        // 属性の長さ（書いていない・壊れた値は 0。基準がなく解けない % は 0 にして「解けない」印を付ける）
        let mut len0 = |name: &[u8], axis: Axis| -> Result<f64, Error> {
            Ok(match attr_len(d, here, name, comp, &b, axis, budget)? {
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
            // feImage の参照先の型紙の中の use：% の長さがあるかは属性の x・y の単位で見る（Chrome は CSS の x・y の % を数えず、
            // 属性の % は CSS の x・y が上書きしても数える。置き場は上の計算した値のまま。E1c の 4 回目のレビュー。引くのは
            // 見積もりが use に数える x・y の 2 回）
            if self.opts.build && top.mode == MODE_IMAGE {
                rel_vp = use_attr_relative(d, here, comp, &b, budget)?;
            }
            ctm = ctm.then(&Transform { e: x, f: y, ..Transform::IDENTITY });
            child_ctm = ctm;
        } else if svg_ns && (local == b"svg" || symbol_instance) {
            // 入れ子の svg：x・y・width・height（既定 100%）と viewBox。use の中の symbol は use の width・height が勝つ
            let of = if use_single { self.use_place(&top) } else { None };
            let v = viewport_of(d, (n, here), of, comp, &b, &ctm, clips, budget)?;
            child_ctm = v.child_ctm;
            if v.sized {
                child_vp = v.child_vp;
            }
            vrect = v.vrect;
            rel_vp = v.rel;
            rendered = rendered && v.rendered;
            known_ctm = known_ctm && v.known;
            clip_unsure = clip_unsure || v.unsure;
        }
        // 根からの変形があふれたら（大きな変形の入れ子）、描かず、解けない印にして有限に保つ（文書の 4 回目のレビュー）
        if !ctm.finite() || !child_ctm.finite() {
            ctm = Transform::IDENTITY;
            child_ctm = Transform::IDENTITY;
            known_ctm = false;
            rendered = false;
        }
        let context = if top.ctx == NONE { None } else { self.ctx.get(top.ctx as usize).copied() };
        // 型紙（参照される clipPath・mask の中身）と、描かない入れ物の中のそこへの道。use の中身（影の木）では作らない。道は
        // Chrome が箱を作る要素だけ（display: none・偽の条件・知らない要素の中の clipPath・mask は参照がないのと同じ。ADR-123）
        let wanted = self.goals.wants.get(next as usize).copied().unwrap_or(0);
        // 親が SVG の子を置く入れ物（Chrome が子の clipPath・mask を作る要素。図形・use・グラデーション・title などの子は
        // 作らない。ADR-127）。foreignObject の中は使わない（foreignObject は対象外。Chrome は直下の svg を外側の根として
        // 作るが、既知の差。ユーザーの判断。ADR-129）
        let in_container = doc.node(top.node).is_some_and(|p| p.ns == NS_SVG && container(p.local.of(input)));
        // feImage の参照先の型紙（MODE_IMAGE）の中では型紙の根と道を作らない（文書の位置で作ったものを使う。M4 の単位 C2）
        let in_image = top.mode == MODE_IMAGE;
        // feImage の参照先への道（MODE_IMAGE_PASS）の中でも作らない（参照先のない文書と同じにする）
        let in_ipass = top.mode == MODE_IMAGE_PASS;
        let reach_base = self.opts.build
            && !in_use
            && top.single == 0
            && !in_image
            && !in_ipass
            && svg_ns
            && !removed_in_use
            && in_container;
        // グラデーションは入れ物とグラデーションの子なら使える（Chrome と同じ。C3 の照らし）
        let gradient = svg_ns && matches!(local, b"linearGradient" | b"radialGradient");
        let in_gradient_parent = in_container
            || doc
                .node(top.node)
                .is_some_and(|p| p.ns == NS_SVG && matches!(p.local.of(input), b"linearGradient" | b"radialGradient"));
        let reach = reach_base && !hidden;
        // 型紙の根は自分の条件（systemLanguage など）を見ない。display: none・contents の clipPath・mask は参照がないのと同じ
        // （Chrome と同じ。ADR-123・ADR-125）
        let content_root =
            if reach_base && !switch_hidden && comp.display_none == 0 && !display_contents && wanted & WANT_ROOT != 0 {
                match local {
                    b"clipPath" => MODE_CLIP,
                    b"mask" => MODE_MASK,
                    _ => 0,
                }
            } else {
                0
            };
        // グラデーション（文書のどれも。使える置き場所：入れ物かグラデーションの子で、自分が display: none・contents でなく、
        // switch で選ばれた枝の中。祖先は描かない入れ物の道の決まりと同じ。C3）
        let content_root = if content_root == 0
            && gradient
            && in_gradient_parent
            && self.opts.build
            && !in_use
            && top.single == 0
            && !in_image
            && !in_ipass
            && !removed_in_use
            && !switch_hidden
            && comp.display_none == 0
            && !display_contents
            && wanted & WANT_ROOT != 0
        {
            MODE_GRADIENT
        } else {
            content_root
        };
        // pattern（参照された鎖のもの。使える置き場所はグラデーションと同じ：Chrome と同じ。C4）
        let content_root = if content_root == 0
            && svg_ns
            && local == b"pattern"
            && in_gradient_parent
            && self.opts.build
            && !in_use
            && top.single == 0
            && !in_image
            && !in_ipass
            && !removed_in_use
            && !switch_hidden
            && comp.display_none == 0
            && !display_contents
            && wanted & WANT_ROOT != 0
        {
            MODE_PATTERN
        } else {
            content_root
        };
        // marker（参照されたもの。使える置き場所は clipPath・mask と同じ入れ物の子。自分の display: none・contents は見ない：
        // Chrome は描く。C5 の照らし）
        let content_root = if content_root == 0
            && reach_base
            && svg_ns
            && local == b"marker"
            && !switch_hidden
            && wanted & WANT_ROOT != 0
        {
            MODE_MARKER
        } else {
            content_root
        };
        // feImage の参照先をもう 1 度見る段の要素は、型紙 MODE_IMAGE の根（M4 の単位 C2）
        let content_root = if image_single { MODE_IMAGE } else { content_root };
        // feImage の参照先（描くもの）を文書の位置で見た：部分木のあとで型紙の根としてもう 1 度見る（use の中身・型紙 MODE_IMAGE
        // の中・もう 1 度見る段では見ない。M4 の単位 C2）
        let image_target = self.opts.build
            && top.single == 0
            && !in_use
            && !in_image
            && wanted & WANT_IMAGE != 0
            && self.is_image(next)?;
        // display: none の g は、中の clipPath・mask を使う道になる（Chrome は display: none の g にも隠れた入れ物を作る。defs・
        // 入れ子の svg・a などは作らない。ADR-126）
        let pass = content_root == 0
            && !rendered
            && reach
            && wanted & WANT_PATH != 0
            && container(local)
            && (comp.display_none == 0 || local == b"g")
            && (box_less || !display_contents);
        // feImage の参照先への道：Chrome の箱の規則で箱を持つ入れ物（filter の `looks` が参照先を決める規則と同じ。参照されない
        // display: none の marker・条件が偽の clipPath の中も降りる。型紙の根の参照の有無で参照先を描くかが変わらないように。
        // M4 の単位 C2 の 1 回目のレビュー）
        let image_pass = content_root == 0
            && !rendered
            && !pass
            && self.opts.build
            && !in_use
            && top.single == 0
            && !in_image
            && svg_ns
            && !removed_in_use
            && in_container
            && wanted & WANT_IMAGE_PATH != 0
            && container(local)
            && box_display_ok(local, comp.display_none != 0, display_contents)
            && box_conditions_ok(local, self_hidden, display_contents)
            && !switch_hidden
            && comp.fx & crate::style::computed::FX_CV_HIDDEN == 0;
        let descends = !self.opts.build || rendered || pass || image_pass || content_root != 0;
        let mut item = WalkItem {
            node: next,
            parent: top.node,
            computed: *comp,
            ctm,
            ctm_children: child_ctm,
            ctm_known: known_ctm,
            rendered,
            viewport: vp,
            clips,
            clip_unsure,
            vrect,
            parent_ctm: top.ctm_children,
            parent_known: top.known != 0,
            context,
            contents: box_less,
            shadow: top.shadow,
            mode: top.mode,
            content_root,
            descends,
            clip_counted,
            image_target,
            rel_vp,
        };
        if box_less {
            let own = &mut item.computed;
            own.transform = Transform::IDENTITY;
            own.transform_known = 1;
            own.opacity = 1.0;
            own.blend = crate::style::computed::BLEND_NORMAL;
            own.fx &=
                !(FX_CLIP | FX_MASK | FX_FILTER | FX_BLEND | FX_ISOLATE | crate::style::computed::FX_CSS_TRANSFORM);
            own.clip_url = crate::style::computed::CPaint::NONE;
            own.mask_url = crate::style::computed::CPaint::NONE;
        }
        // `text` の中には降りない：中の要素は `doc::textflow` が見て、中に置いた型紙は使えず、中の要素を指す feImage は何も描かない
        // （Chrome と同じ。M5 の単位 T）
        if self.opts.build && svg_ns && local == b"text" {
            *late = Some((item, b));
            return Ok(true);
        }
        self.deliver(&item, &b, f)?;
        // feImage の参照先：自分の部分木の段の下に、型紙の根としてもう 1 度見る段を積む（部分木を見終えてから見る。計算した値は
        // 文書の親の値を受け継ぎ、表示の領域も文書の位置のもの。変形は恒等から：祖先の変形は効かない。Chrome と同じ。M4 の単位 C2）
        if image_target {
            self.push_image(next)?;
        }
        // 木を作るたどり方は、描く木に入らない要素の部分木に降りない（型紙とそこへの道を除く）
        if !descends {
            return Ok(true);
        }
        // 型紙の根：中身は clipPath・mask の要素の座標系（clipPath の変形は objectBoundingBox の箱の外で、参照ごとに平らにする
        // 段が掛ける。Chrome と同じ）。clipPath の変形が逆にできなければ中身を描かない
        let (mode, children_rendered, child_ctm, known_ctm) = if content_root == MODE_CLIP {
            let ok = det != 0.0 && det.is_finite() && own_transform.finite();
            (MODE_CLIP, u8::from(ok), Transform::IDENTITY, own_known != 0)
        } else if content_root == MODE_MASK {
            (MODE_MASK, 1, Transform::IDENTITY, true)
        } else if content_root == MODE_GRADIENT {
            (MODE_GRADIENT, 0, Transform::IDENTITY, true)
        } else if content_root == MODE_PATTERN {
            // 中身は pattern の中身の座標系（タイルへの変形は計画が掛ける）。content-visibility: hidden の pattern は中身を描かない
            // （透明のタイル：Chrome と同じ）
            (MODE_PATTERN, u8::from(!cv_hidden), Transform::IDENTITY, true)
        } else if content_root == MODE_MARKER {
            // 中身は marker の中身の座標系（頂点ごとの変形は計画が掛ける）。content-visibility: hidden の marker は中身を描かない
            // （Chrome と同じ。C5 の照らし）
            (MODE_MARKER, u8::from(!cv_hidden), Transform::IDENTITY, true)
        } else if pass || image_pass {
            // 道の変形は、中の型紙の文字の大きさだけに効く。描かない入れ物（defs・symbol・display: none の g など）の変形は数えず、
            // marker は viewBox だけを数える（[`TextStart::place`]。Chrome と同じ）
            let counted = matches!(local, b"g" | b"a" | b"switch" | b"svg") && comp.display_none == 0;
            let ctm = match local {
                b"marker" => Transform::IDENTITY,
                _ if counted => child_ctm,
                _ => top.ctm_children,
            };
            (if pass { MODE_PASS } else { MODE_IMAGE_PASS }, 0, ctm, known_ctm)
        } else {
            (
                top.mode,
                // use の中の symbol は子を描く（SVG 2 §5.5。ほかの文脈の symbol は描く木に入らない）
                // content-visibility: hidden の入れ物は中身を描かない（Chrome と同じ）
                u8::from(rendered && (renders_children(local) || symbol_instance) && !cv_hidden),
                child_ctm,
                known_ctm,
            )
        };
        let child = ChildFrame {
            mode,
            children_rendered,
            ctm: child_ctm,
            known: known_ctm,
            vp: child_vp,
            in_text: u8::from(top.in_text != 0 || (svg_ns && local == b"text")),
            clips: if overflow_unsure { CLIPS_UNSURE } else { u8::from(clips) },
        };
        let expand = self.opts.build && rendered && svg_ns && local == b"use";
        self.push_frame(&top, next, n.first_child, comp, child, expand.then_some((context, cv_hidden)))?;
        Ok(true)
    }

    /// 親の段 `top` の下の要素 `next` の計算した値（`step` の積み上げの大きさを抑えるために分けた）。
    #[inline(never)]
    fn computed_of(&self, top: &Frame, next: u32, base: &Base) -> Result<Computed, Error> {
        // use の中身は影の木の指定の値（ADR-114 (8)）
        let specs = self.d.styles.of_in(top.shadow, next);
        self.budget.unpaid(cost::COMPUTED)?;
        let mut comp = compute(&top.computed, specs, &self.ids, &self.bufs, base, self.budget);
        if let Ok(c) = &mut comp
            && self.opts.build
            && c.filter.set != 0
        {
            filter_links(self.d, next, top.single == SINGLE_USE, &mut c.filter, self.budget)?;
        }
        comp
    }

    /// feImage の参照先 `next`（親の段はいちばん上）をもう 1 度見る段を積む（`step` の積み上げの大きさを抑えるために分けた。M4 の
    /// 単位 C2 の 1 回目のレビュー）。
    #[inline(never)]
    fn push_image(&mut self, next: u32) -> Result<(), Error> {
        let Some(top) = self.stack.last().copied() else { return Ok(()) };
        self.stack.push(Frame {
            computed: top.computed,
            ctm_children: Transform::IDENTITY,
            vp_w: top.vp_w,
            vp_h: top.vp_h,
            node: top.node,
            child: next,
            ctx: NONE,
            has_vp: top.has_vp,
            children_rendered: 1,
            known: 1,
            in_text: top.in_text,
            single: SINGLE_IMAGE,
            redraw: 0,
            mode: MODE_IMAGE,
            clips: top.clips,
            shadow: top.shadow,
        })
    }

    /// 要素を `f` に渡す（描く `text` なら文字の値を先に求める）。
    #[inline(never)]
    fn deliver(
        &mut self,
        item: &WalkItem,
        base: &Base,
        f: &mut dyn FnMut(&WalkItem) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.text_start(item, base)?;
        f(item)
    }

    /// 段が外れた祖先の文字の値を捨てる。
    fn trim_text(&mut self) {
        if let Some(t) = self.text.as_mut() {
            t.levels.truncate(self.stack.len());
        }
    }

    /// 描く `text` なら文字の値を求めて渡す（まだ求めていない祖先の分も）。
    #[inline(never)]
    fn text_start(&mut self, item: &WalkItem, base: &Base) -> Result<(), Error> {
        let Some(t) = self.text.as_mut() else { return Ok(()) };
        let budget = self.budget;
        let d = self.d;
        t.out.set(None);
        let Some(n) = d.xml.node(item.node) else { return Ok(()) };
        if !item.rendered || n.ns != NS_SVG || n.local.of(d.input) != b"text" {
            return Ok(());
        }
        let cx = TextCx { doc: &d.xml, bufs: self.bufs, ids: t.ids, base: *base };
        let initial = TextLevel { values: TextValues::initial(base.default_font), place: Transform::IDENTITY };
        for i in t.levels.len()..self.stack.len() {
            let Some(frame) = self.stack.get(i) else { break };
            // feImage の参照先を文書の位置で見る段は、もう 1 度見る段の上に積まれる。親はその 1 つ下
            let single = |k: usize| self.stack.get(k).is_some_and(|f| f.single == SINGLE_IMAGE);
            let below = i.checked_sub(1).map(|k| match k.checked_sub(1) {
                Some(under) if single(k) && frame.mode != MODE_IMAGE => under,
                _ => k,
            });
            let parent = below.and_then(|k| t.levels.get(k)).copied().unwrap_or(initial);
            let values = match d.xml.node(frame.node) {
                // 1 つだけを見る段は、すぐ下の段と同じ要素
                Some(_) if frame.single == 0 => {
                    let specs = d.styles.of_in(frame.shadow, frame.node);
                    let attrs = d.styles.attrs.of(frame.node);
                    text_values(&cx, &parent.values, specs, attrs, Role::Outer, &frame.computed, i as u32, budget)?
                }
                _ => parent.values,
            };
            let mut place = parent.place;
            if frame.starts_over(d)
                && let Some(outer) = below.and_then(|k| self.stack.get(k))
            {
                place = place.then(&outer.ctm_children).then(&marker_view(d, frame, base, budget)?);
            }
            t.levels.push(TextLevel { values, place: if place.finite() { place } else { Transform::IDENTITY } })?;
        }
        let TextLevel { values: parent, place } = t.levels.last().copied().unwrap_or(initial);
        let own = t.levels.len() as u32;
        let specs = d.styles.of_in(item.shadow, item.node);
        let attrs = d.styles.attrs.of(item.node);
        let values = text_values(&cx, &parent, specs, attrs, Role::Text, &item.computed, own, budget)?;
        let owner = if values.adjust_from != 0 && values.adjust_owner != own {
            t.levels.get(values.adjust_owner as usize).map(|l| l.values)
        } else {
            None
        };
        t.out.set(Some(TextStart { values, owner, base: *base, place }));
        Ok(())
    }

    /// `node` が feImage の参照先のうち描くものか（[`walk_build`] の `images`）。
    fn is_image(&self, node: u32) -> Result<bool, Error> {
        self.budget.spend(cost::search(self.goals.images.len() as u64))?;
        let i = crate::mem::lower_bound(self.goals.images, |&x| x < node);
        Ok(self.goals.images.get(i) == Some(&node))
    }

    /// 子の段を積む（use なら参照先の段も。`step` の積み上げの大きさを抑えるために分けた）。
    fn push_frame(
        &mut self,
        top: &Frame,
        next: u32,
        first_child: u32,
        comp: &Computed,
        child: ChildFrame,
        expand: Option<(Option<UseContext>, bool)>,
    ) -> Result<(), Error> {
        let (vp_w, vp_h, has_vp) = match child.vp {
            Some((w, h)) => (w, h, 1),
            None => (0.0, 0.0, 0),
        };
        let frame = Frame {
            computed: *comp,
            ctm_children: child.ctm,
            vp_w,
            vp_h,
            node: next,
            child: first_child,
            ctx: top.ctx,
            has_vp,
            children_rendered: child.children_rendered,
            known: u8::from(child.known),
            in_text: child.in_text,
            single: 0,
            redraw: top.redraw,
            mode: child.mode,
            clips: child.clips,
            shadow: top.shadow,
        };
        self.stack.push(frame)?;
        if let Some(x) = self.on_stack.get_mut(next as usize) {
            *x = x.saturating_add(1);
        }
        if let Some((context, cv_hidden)) = expand {
            self.expand_use(&frame, top.redraw, context, cv_hidden)?;
        }
        Ok(())
    }

    /// 参照先を見る段 `top` の use の場所（use のいる文脈は、1 つ下の、use の自分の段が持つ）。
    fn use_place(&self, top: &Frame) -> Option<NodePlace> {
        let own = self.stack.len().checked_sub(2).and_then(|k| self.stack.get(k));
        Some(NodePlace { root: own.map_or(NONE, |f| f.shadow), node: top.node })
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
        // use の中身の context-fill・context-stroke が使う塗り（use の塗りがまた文脈の塗りなら、外の use の文脈から。marker の
        // 中身の use なら文脈の塗りのまま：木を作る段が付けた要素の塗りにする。C5 の 1 回目のレビュー）
        let c = &frame.computed;
        let in_marker = frame.mode == MODE_MARKER;
        let pick = |p: CPaint| -> (CPaint, u32) {
            match (p.kind, outer) {
                (PAINT_CONTEXT_FILL, Some(o)) => (o.fill, o.fill_node),
                (PAINT_CONTEXT_STROKE, Some(o)) => (o.stroke, o.stroke_node),
                (PAINT_CONTEXT_FILL | PAINT_CONTEXT_STROKE, None) if in_marker => (p, frame.node),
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
            single: SINGLE_USE,
            redraw: redraw | u8::from(removed),
            shadow,
            ..*frame
        })?;
        Ok(())
    }
}

/// 根の計算した値と、子の値を解く基準（[`Walker::start_walk`] の積み上げの大きさを抑えるために分けた）。
#[inline(never)]
fn root_values(
    d: &Document<'_>,
    build: bool,
    ids: &PropIds,
    bufs: &Bufs<'_>,
    budget: &Budget<'_>,
) -> Result<(Computed, Base), Error> {
    let mut initial = Computed::initial(d.font_size);
    // 照明のある文書だけ、光の色の α の書き方を見る（M4 の単位 E2d）
    if d.refs.weights.lights {
        initial.fe.current |= crate::style::computed::FE_LIT;
    }
    let mut base = Base {
        default_font: d.font_size,
        root_font: d.font_size,
        root_line: initial.line_height,
        viewport: Some(d.size.viewport()),
        // vw などは `@media` と同じ文書の大きさ（既定の文字の大きさで解いたもの。ADR-74 (7)）
        doc: d.media_size,
        outermost: true,
        content_sized: false,
    };
    budget.spend(cost::OP_STEP)?;
    // 中身で大きさを決める文書の根の変形の原点の既定は 0 0（usvg と同じ。書いた % は表示の領域で解く。ADR-101 (1)・ADR-102）
    let root_base = Base { content_sized: d.size.known().is_none(), ..base };
    let mut c0 = compute(&initial, d.styles.of(0), ids, bufs, &root_base, budget)?;
    // 根の `display: contents` は block になる（CSS Display 3 §2.5。Chrome も根の箱を作る）。受け継ぐ子にも渡さない
    c0.fx &= !crate::style::computed::FX_CONTENTS;
    if build && c0.filter.set != 0 {
        filter_links(d, 0, false, &mut c0.filter, budget)?;
    }
    base.root_font = c0.font_size;
    base.root_line = c0.line_height;
    base.outermost = false;
    Ok((c0, base))
}

/// 要素 `node` の none でない filter の値（`decl`）に、参照の辺の印を入れる：自分の値と、辺を持つ親から受け継いだ値は、要素の
/// 辺（参照の段が、文書と use の影の木の文脈ごとに、値の並びへ張ったもの）をなめる。use の中身（`content`）が use から
/// 受け継いだ値と、それをまた受け継いだ値は、中身の要素が辺を持たないので、use の側で見た印のまま（輪として切った use の filter
/// を、`inherit` の中身が掛けない）。
#[inline(never)]
pub(super) fn filter_links(
    d: &Document<'_>,
    node: u32,
    content: bool,
    decl: &mut CDecl,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if decl.inherited != 0 && (content || decl.from_use != 0) {
        decl.from_use = 1;
        return Ok(());
    }
    decl.links = 0;
    for e in d.refs.of(node) {
        budget.spend(cost::OP_STEP)?;
        if e.kind == crate::doc::refs::EDGE_FILTER {
            decl.links |= if e.removed != 0 { LINK_CUT } else { LINK_LIVE };
        }
    }
    Ok(())
}

/// marker の幅か高さ（`markerWidth`・`markerHeight`。書いていないか、解けない % なら 3）。
pub(crate) fn marker_side(
    d: &Document<'_>,
    node: u32,
    name: &[u8],
    (c, base): (&Computed, &Base),
    axis: Axis,
    budget: &Budget<'_>,
) -> Result<f64, Error> {
    Ok(attr_len(d, NodePlace::doc(node), name, c, base, axis, budget)?.flatten().unwrap_or(3.0))
}

/// 段の要素が marker なら、viewBox の変形（使わない・解けないときと、ほかの要素では恒等）。
#[inline(never)]
fn marker_view(d: &Document<'_>, frame: &Frame, base: &Base, budget: &Budget<'_>) -> Result<Transform, Error> {
    let Some(n) = d.xml.node(frame.node).filter(|n| frame.single == 0 && n.local.of(d.input) == b"marker") else {
        return Ok(Transform::IDENTITY);
    };
    let base = Base { viewport: (frame.has_vp != 0).then_some((frame.vp_w, frame.vp_h)), ..*base };
    let cx = (&frame.computed, &base);
    let w = marker_side(d, frame.node, b"markerWidth", cx, Axis::X, budget)?;
    let h = marker_side(d, frame.node, b"markerHeight", cx, Axis::Y, budget)?;
    if !(w > 0.0 && h > 0.0) {
        return Ok(Transform::IDENTITY);
    }
    let view = view_box_of(&d.xml, d.input, n, budget)?;
    Ok(view.and_then(|(vb, aspect)| view_box_transform(&vb, aspect, w, h)).unwrap_or(Transform::IDENTITY))
}

/// 入れ子の svg・use の中の symbol の表示の領域（[`viewport_of`]）。
struct ViewportOf {
    /// 子に掛ける変形（表示の領域の変形まで。決まらなければ x・y の平行移動まで）
    child_ctm: Transform,
    /// 子の % の基準（`sized` のときだけ使う）
    child_vp: Option<(f64, f64)>,
    sized: bool,
    /// 表示の領域の矩形（`ctm` の座標系。決まらなければ空。C6）
    vrect: crate::geom::Rect,
    rendered: bool,
    known: bool,
    /// 描き方が決まらない（切らない形か自分の clip-path・mask のある形の、use の読めない width・height。木を作る段がまだ描かない。
    /// C6 の 3 回目のレビュー）
    unsure: bool,
    /// x・y・width・height のどれかが %（書かない width・height は 100%。[`WalkItem::rel_vp`]）
    rel: bool,
}

/// 入れ子の svg・use の中の symbol の表示の領域：x・y・width・height（既定 100%）と viewBox。use の参照先は use の width・height が
/// 勝つ（SVG 2 §5.6）。幅か高さが 0 の viewBox なら描かない（負の幅・高さや読めない viewBox は viewBox なしと同じ）。大きさが
/// 0 以下なら、切る（`clips`）か幅か高さが 0 の viewBox があれば描かず、ほかは viewBox の変形を使わずに描く。描かないときも、
/// 中の型紙と feImage の参照先の % の基準（`child_vp`）は Chrome と同じに決める：幅と高さが正の viewBox があればその大きさ、
/// なければ 0 以上にした width・height（E1c の 4 回目のレビュー）。切って自分の clip-path・mask がある形も切らない形と同じに
/// 描き、幅 0 の表示の領域を返す（木を作る段が全部を切るか、自分の効果が引ければ外す）。% の基準がなければ解けない印
/// （積み上げの枠を小さくするため分ける。C6）。
#[inline(never)]
#[allow(clippy::too_many_arguments, reason = "要素の文脈をまとめて渡す")]
fn viewport_of(
    d: &Document<'_>,
    (n, here): (&Node, NodePlace),
    of: Option<NodePlace>,
    comp: &Computed,
    b: &Base,
    ctm: &Transform,
    clips: bool,
    budget: &Budget<'_>,
) -> Result<ViewportOf, Error> {
    let (doc, input) = (&d.xml, d.input);
    let mut known = true;
    // % の長さがあるか（読めた長さの単位。書かない width・height は 100%）
    let rel = core::cell::Cell::new(false);
    let mut len0 = |name: &[u8], axis: Axis| -> Result<f64, Error> {
        Ok(match attr_len_pct(d, here, name, comp, b, axis, budget)? {
            Some((v, pct)) => {
                rel.set(rel.get() || pct);
                match v {
                    Some(v) => v,
                    None => {
                        known = false;
                        0.0
                    }
                }
            }
            None => 0.0,
        })
    };
    let x = len0(b"x", Axis::X)?;
    let y = len0(b"y", Axis::Y)?;
    let full = |axis: Axis| resolve(Length::new(100.0, Unit::Percent), comp.font_size, comp.line_height, b, axis);
    // 大きさと、use に書いて長さとして読めない値か（auto・壊れた値・空・あふれる数。Chrome は use の SVG の長さで写すので参照先の
    // 大きさに落とさない：切るなら何も描かず、切らない形は値で描き方が違う。C6 の 3 回目のレビュー）
    let size_of = |name: &[u8], axis: Axis| -> Result<(Option<f64>, bool), Error> {
        if let Some(u) = of {
            // 書いていないか読めないかを 1 度の引きで分ける（use の属性を引くのは x・y・width・height の 4 回まで：見積もり）
            match attr_len_read(d, u, name, comp, b, axis, budget)? {
                AttrLen::Len(v, pct) => {
                    rel.set(rel.get() || pct);
                    return Ok((v, false));
                }
                AttrLen::Bad => return Ok((Some(0.0), true)),
                AttrLen::Missing => {}
            }
        }
        Ok(match attr_len_pct(d, here, name, comp, b, axis, budget)? {
            Some((v, pct)) => {
                rel.set(rel.get() || pct);
                (v, false)
            }
            None => {
                rel.set(true);
                (full(axis), false)
            }
        })
    };
    let (w, bad_w) = size_of(b"width", Axis::X)?;
    let (h, bad_h) = size_of(b"height", Axis::Y)?;
    let to = ctm.then(&Transform { e: x, f: y, ..Transform::IDENTITY });
    let mut v = ViewportOf {
        child_ctm: *ctm,
        child_vp: None,
        sized: false,
        vrect: crate::geom::Rect::EMPTY,
        rendered: true,
        known,
        unsure: false,
        rel: rel.get(),
    };
    match (w, h) {
        // 表示の領域の矩形があふれれば描かない（Chrome と同じ。C6 の 1 回目のレビュー）
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 && !((x + w).is_finite() && (y + h).is_finite()) => {
            v.rendered = false;
        }
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => {
            v.vrect = crate::geom::Rect { x0: x, y0: y, x1: x + w, y1: y + h };
            match view_box_of(doc, input, n, budget)? {
                Some((vb, aspect)) => match view_box_transform(&vb, aspect, w, h) {
                    Some(t) => {
                        v.child_ctm = to.then(&t);
                        v.child_vp = Some((vb.w, vb.h));
                        v.sized = true;
                    }
                    // 描かない。中の型紙（clipPath・mask・pattern・marker）と feImage の参照先の % の基準は、幅か高さが 0 の
                    // viewBox を使わず width・height（Chrome と同じ。E1c の 4 回目のレビュー）
                    None => {
                        v.rendered = false;
                        v.child_vp = Some(if vb.w > 0.0 && vb.h > 0.0 { (vb.w, vb.h) } else { (w, h) });
                        v.sized = true;
                    }
                },
                None => {
                    v.child_ctm = to;
                    v.child_vp = Some((w, h));
                    v.sized = true;
                }
            }
        }
        // 大きさが 0 以下：切るなら描かない。切らない（決まらないものは木を作る段が断る）なら viewBox の変形を使わずに x・y だけ
        // 動かして中身を描く。% の基準は正しい viewBox があればその大きさ、なければ 0 以上にした width・height（Chrome と同じ。
        // marker の ADR-165 (1) と同じ形。C6 の 3 回目のレビュー）
        (Some(w), Some(h)) => {
            // 切って自分の clip-path・mask がある形：自分の効果が効けば Chrome は切らずに切らない形と同じに描くので、同じ変形で子を
            // 描き、幅 0 の表示の領域（全部を切る）を渡す。木を作る段は自分の効果が引ければ切り取りを外す（C6 の 5 回目のレビュー）。
            // none でない filter も同じ：Chrome はフィルタを描き、引けた url か blur()・drop-shadow() なら子を切らずに描く（木を作る
            // 段が切り取りを作らない）。色だけの関数・引けない url なら全部を切る（M4 の単位 C の 2 回目のレビュー）
            let own = clips && (comp.clip_set() || comp.mask_set() || comp.filter.set != 0);
            // % の基準（0 以上にした width・height。正しい viewBox があればその大きさ）
            let floor = (if w > 0.0 { w } else { 0.0 }, if h > 0.0 { h } else { 0.0 });
            if clips && !own {
                // 描かない。中の型紙（clipPath・mask・pattern・marker）と feImage の参照先の % の基準は、切らない形と同じ（Chrome と
                // 同じ：親の表示の領域ではない。E1c の 4 回目のレビュー）
                v.rendered = false;
                if !(bad_w || bad_h) {
                    v.child_vp = Some(match view_box_of(doc, input, n, budget)? {
                        Some((vb, _)) if vb.w > 0.0 && vb.h > 0.0 => (vb.w, vb.h),
                        _ => floor,
                    });
                    v.sized = true;
                }
            } else if bad_w || bad_h {
                v.unsure = true;
            } else {
                if own {
                    v.vrect = crate::geom::Rect { x0: x, y0: y, x1: x, y1: y };
                }
                v.child_ctm = to;
                match view_box_of(doc, input, n, budget)? {
                    Some((vb, _)) if vb.w > 0.0 && vb.h > 0.0 => v.child_vp = Some((vb.w, vb.h)),
                    // 幅か高さが 0 の viewBox：描かない。中の型紙の % の基準は 0 以上にした width・height
                    Some(_) => {
                        v.rendered = false;
                        v.child_vp = Some(floor);
                    }
                    None => v.child_vp = Some(floor),
                }
                v.sized = true;
            }
        }
        // 表示の領域が決まらない（% の基準がない）
        _ => {
            v.child_ctm = to;
            v.sized = true;
            v.child_vp = None;
            v.known = false;
        }
    }
    Ok(v)
}

/// [`Frame::clips`] の「決まらない」（C6 の 3 回目のレビュー）。
const CLIPS_UNSURE: u8 = 2;

/// 計算した overflow-x から決まる切り取り（[`overflow_x`]。C6 の 1・2 回目のレビュー）。
#[derive(Clone, Copy)]
enum OverflowX {
    /// 切るか（hidden・scroll・clip なら真）
    Clip(bool),
    /// 計算した値が親の値（まとめか overflow-x の inherit で、もう一方が書いていないか inherit）
    Inherit,
    /// まとめと overflow-x の両方を書いて食い違う（勝ち負けが節の勝った宣言に残らない）
    Unsure,
}

/// 要素が overflow で切るか（Chrome と同じに計算した overflow-x だけを見る：hidden・scroll・clip なら切り、visible・auto・overlay は
/// 切らない。overflow-y は見ない（visible は他の軸に合わせて auto になるだけ））。overflow-x はまとめの最初の言葉か長い名前の値で、
/// どちらも書いていなければ UA の規則の hidden。initial・unset は visible、revert は UA の規則の hidden を書いたのと同じ（ADR-116 (1)。
/// 書いていないのと同じにすると、もう一方の書き方が順に依らず勝つ）。`specs` は要素の指定の値（C6 の 1・2 回目のレビュー）。
fn overflow_x(
    specs: &[crate::style::cascade::Specified],
    ids: [Option<crate::style::props::PropertyId>; 3],
    bufs: &Bufs<'_>,
    budget: &Budget<'_>,
) -> Result<OverflowX, Error> {
    let budget = budget_ref(budget);
    // 書いた宣言の x の値が切るか（書いていなければ None、inherit は Some(None)）
    let read = |id: Option<crate::style::props::PropertyId>| -> Result<Option<Option<bool>>, Error> {
        for s in specs {
            budget.spend(cost::OP_STEP)?;
            if Some(s.prop) != id {
                continue;
            }
            match s.wide {
                crate::style::cascade::WIDE_NONE => {}
                crate::style::cascade::WIDE_INHERIT => return Ok(Some(None)),
                // revert は既定の規則（入れ子の svg・symbol・marker は hidden）
                crate::style::cascade::WIDE_REVERT => return Ok(Some(Some(true))),
                _ => return Ok(Some(Some(false))),
            }
            let mut v = Values::new(bufs.of(s.src), s.value, budget);
            // overlay は auto と同じ（Chrome と同じ。単位 3 の 6 回目のレビュー）
            let visible = v.eat_ident(b"visible")? || v.eat_ident(b"auto")? || v.eat_ident(b"overlay")?;
            return Ok(Some(Some(!visible)));
        }
        Ok(None)
    };
    let of = |v: Option<bool>| v.map_or(OverflowX::Inherit, OverflowX::Clip);
    let [all, x, _] = ids;
    Ok(match (read(all)?, read(x)?) {
        (Some(a), Some(b)) if a == b => of(a),
        (Some(_), Some(_)) => OverflowX::Unsure,
        (Some(v), None) | (None, Some(v)) => of(v),
        (None, None) => OverflowX::Clip(true),
    })
}

/// 属性の長さ（単位のない数も受ける）をユーザー単位に解く。書いていない・`auto`・壊れた値は None、基準がなく解けない
/// （表示の領域のない % など）なら `Some(None)`。
#[allow(clippy::too_many_arguments, reason = "長さの文脈をまとめて渡す")]
pub(crate) fn attr_len(
    d: &Document<'_>,
    at: NodePlace,
    name: &[u8],
    c: &Computed,
    base: &Base,
    axis: Axis,
    budget: &Budget<'_>,
) -> Result<Option<Option<f64>>, Error> {
    Ok(attr_len_pct(d, at, name, c, base, axis, budget)?.map(|(v, _)| v))
}

/// [`attr_len`] と、読めた長さの単位が % か（feImage の参照先の型紙が % の長さを持つかを見る。M4 の単位 E1c）。
#[allow(clippy::too_many_arguments, reason = "長さの文脈をまとめて渡す")]
pub(crate) fn attr_len_pct(
    d: &Document<'_>,
    at: NodePlace,
    name: &[u8],
    c: &Computed,
    base: &Base,
    axis: Axis,
    budget: &Budget<'_>,
) -> Result<Option<(Option<f64>, bool)>, Error> {
    Ok(match attr_len_read(d, at, name, c, base, axis, budget)? {
        AttrLen::Len(v, pct) => Some((v, pct)),
        AttrLen::Missing | AttrLen::Bad => None,
    })
}

/// use の属性の x・y のどれかが % の長さか（feImage の参照先の型紙の中の use。[`WalkItem::rel_vp`]）。[`Walker::step`] の
/// スタックの枠を増やさないよう別の関数にする。
#[inline(never)]
fn use_attr_relative(
    d: &Document<'_>,
    at: NodePlace,
    c: &Computed,
    base: &Base,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    for (name, axis) in [(&b"x"[..], Axis::X), (&b"y"[..], Axis::Y)] {
        if matches!(attr_len_read(d, at, name, c, base, axis, budget)?, AttrLen::Len(_, true)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 属性を読む場所：文脈（影の根か NONE）と節。
#[derive(Debug, Clone, Copy)]
pub(crate) struct NodePlace {
    pub(crate) root: u32,
    pub(crate) node: u32,
}

impl NodePlace {
    /// 書いてある場所。
    pub(crate) fn doc(node: u32) -> NodePlace {
        NodePlace { root: NONE, node }
    }
}

/// 属性の長さの読み（[`attr_len_read`]）。
pub(crate) enum AttrLen {
    /// 書いていない
    Missing,
    /// 書いてあるが長さとして読めない（`auto`・壊れた値・空）
    Bad,
    /// 読めた：解いた値（基準がなく解けなければ None）と、単位が % か
    Len(Option<f64>, bool),
}

/// 属性の長さを 1 度だけ引いて読む（書いていないか、読めないかを分ける）。
#[allow(clippy::too_many_arguments, reason = "長さの文脈をまとめて渡す")]
pub(crate) fn attr_len_read(
    d: &Document<'_>,
    at: NodePlace,
    name: &[u8],
    c: &Computed,
    base: &Base,
    axis: Axis,
    budget: &Budget<'_>,
) -> Result<AttrLen, Error> {
    let budget = budget_ref(budget);
    let Some(v) = d.length_attr(at.root, at.node, name, budget)? else { return Ok(AttrLen::Missing) };
    let mut vals = Values::new(v, Span::new(0, v.len()), budget);
    let Some(l) = vals.length(true)? else { return Ok(AttrLen::Bad) };
    if !vals.at_end()? {
        return Ok(AttrLen::Bad);
    }
    let l = upright(l, c.vertical);
    Ok(AttrLen::Len(resolve(l, c.font_size, c.line_height, base, axis), l.unit == Unit::Percent))
}

/// 大きさを中身で決める文書で、根の viewBox の幅か高さが 0 か（大きさは viewBox がないものとして中身の外接矩形で決め、
/// 何も描かない。ADR-78 (7)。描く木を作る段は外接矩形だけを集める）。
/// 読む段が大きさの規則と一緒に求めたもの（木を作る段で viewBox を読み直さない。読み直す手間は木を作る段の見積もりに
/// 入らない：根が SVG でない文書の長い viewBox でファズが見つけた）。
pub(crate) fn bbox_only_root(d: &Document<'_>) -> bool {
    d.size.zero_view_box()
}

/// SVG の子を置く入れ物（型紙への道になり、子の clipPath・mask を型紙にする要素。Chrome と同じ。ADR-127）。
pub(crate) fn container(local: &[u8]) -> bool {
    matches!(
        local,
        b"svg" | b"g" | b"a" | b"switch" | b"defs" | b"symbol" | b"marker" | b"mask" | b"clipPath" | b"pattern"
    )
}

/// Chrome の箱の規則の display（親が子に箱を持たせるとき、要素が様式と箱を持つか。M4 の単位 C1・C2 の照らし）：display: none
/// なら g・marker だけ、contents なら g・svg・use・marker だけ（marker は display を見ない）。
pub(crate) fn box_display_ok(local: &[u8], none: bool, contents: bool) -> bool {
    if none {
        matches!(local, b"g" | b"marker")
    } else if contents {
        matches!(local, b"g" | b"svg" | b"use" | b"marker")
    } else {
        true
    }
}

/// Chrome の箱の規則の条件（systemLanguage など。`own_false` は自分の条件が偽、`contents` は display: contents）：条件を照らす
/// 要素（switch の選び方の要素（mask・pattern・defs・symbol を含む）と foreignObject）は、条件が偽なら様式と箱を持たない。
/// clipPath・marker などと、箱を作らない display: contents の g・svg・use は条件を見ない（描く木と同じ。M4 の単位 C1・C2 の照らし）。
pub(crate) fn box_conditions_ok(local: &[u8], own_false: bool, contents: bool) -> bool {
    !own_false
        || (contents && matches!(local, b"g" | b"svg" | b"use"))
        || !(crate::doc::refs::switch_conditional(local) || local == b"foreignObject")
}

/// 要素の `viewBox`（負の幅・高さの壊れたものは None。幅か高さが 0 のものは返し、呼び手が描かない）と
/// `preserveAspectRatio`。
pub(crate) fn view_box_of(
    doc: &XmlDoc,
    input: &[u8],
    n: &Node,
    budget: &Budget<'_>,
) -> Result<Option<(ViewBox, Aspect)>, Error> {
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
    /// 参照の輪で取り除いた塗り（参照先のグラデーションか pattern の要素）
    Cut(u32),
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
    let bufs = d.bufs();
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
    Ok(if cut { Used::Cut(t) } else { Used::Server(t) })
}

/// 要素 `node` の marker（`k` は 0 start・1 mid・2 end）の参照先の marker の要素（XML の節。none・壊れた url・marker でない
/// 行き先・参照の輪で取り除いた辺は NONE。C5）。
pub(crate) fn used_marker(
    d: &Document<'_>,
    node: u32,
    urls: &crate::style::computed::MarkerUrls,
    k: usize,
    budget: &Budget<'_>,
) -> Result<u32, Error> {
    let budget = budget_ref(budget);
    if urls.set.get(k).copied() != Some(1) {
        return Ok(NONE);
    }
    let href = urls.href.get(k).copied().unwrap_or(Span::new(0, 0));
    let doc = &d.xml;
    let bufs = d.bufs();
    let buf = bufs.of(urls.src.get(k).copied().unwrap_or(0));
    let mut scratch: MVec<'_, u8> = MVec::new(budget);
    if urls.escaped.get(k).copied() == Some(1) {
        for c in decode_string(buf, href, budget) {
            let (b, n) = crate::css::select::utf8_pub(c?);
            scratch.append_slice(b.get(..n).unwrap_or(&[]))?;
        }
    } else {
        scratch.append_slice(href.of(buf))?;
    }
    let v = super::trim_ws(scratch.as_slice(), budget)?;
    let Some(id) = v.strip_prefix(b"#") else { return Ok(NONE) };
    let Some(t) = d.ids.find(doc, d.input, id, budget)? else { return Ok(NONE) };
    if !doc.node(t).is_some_and(|x| x.ns == NS_SVG && x.local.of(d.input) == b"marker") {
        return Ok(NONE);
    }
    let kind = match k {
        0 => crate::doc::refs::EDGE_MARKER_START,
        1 => crate::doc::refs::EDGE_MARKER_MID,
        _ => crate::doc::refs::EDGE_MARKER_END,
    };
    for e in d.refs.of(node) {
        budget.spend(cost::OP_STEP)?;
        if e.kind == kind && e.target == t && e.removed != 0 {
            return Ok(NONE);
        }
    }
    Ok(t)
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
