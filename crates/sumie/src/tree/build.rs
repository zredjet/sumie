//! 段 4 の口：木を作る（architecture.md §4.4・`impl Document` の `estimate_build`・`build`）。
//!
//! 文書を木を作るたどり方（`doc::walk` の `build`：use を use の文脈で展開し、描く木に入らない部分木に降りない）で行きがけの
//! 順にたどり、描く図形ごとにパスの節を 1 つ作る。
//!
//! - パスのデータ（`d` の属性と CSS の `path()`）・`points`・`stroke-dasharray` は、宣言ごとに 1 度だけ読んで置き場に書き、
//!   use で展開した節も同じ範囲を指す（写さない）。宣言の鍵は先に数えて並べておく（値の置き場と範囲。同じ規則の宣言を
//!   当てた要素は同じ鍵）
//! - 図形（rect・circle・ellipse・line）は、節ごとに長さを解いて書く（% や em は要素の文脈に依る）
//! - 層に描く群（`opacity` < 1・`mix-blend-mode`・`isolation`）は、描く節の範囲の群の表に積む（M3 の C1。ADR-118・ADR-119・
//!   ADR-120）
//! - まだ描かない機能は `Unsupported`（`Feature::NotYet`。ADR-89 (1)）：文字の書き方（textPath・縦書き・右から左など）と、塗り・
//!   clip・mask・filter・marker のうち、まだ合わせていない形（種類は [`Later`]）
//! - 文書の大きさが中身で決まるときは、描く図形の幾何の外接矩形（線の太さを含まない。`visibility: hidden` は含める）の
//!   右下（FR-OUT-01）

use crate::budget::{Budget, Estimate};
use crate::cancel::Cancel;
use crate::cost;
use crate::css::lex::{Kind as Tk, decode_string, ident_is};
use crate::doc::refs::{EDGE_CLIP, EDGE_FILTER, EDGE_MASK};
use crate::doc::walk::{
    MODE_CLIP, MODE_GRADIENT, MODE_IMAGE, MODE_IMAGE_PASS, MODE_MAIN, MODE_MARKER, MODE_MASK, MODE_PATTERN, NodePlace,
    Used, WalkItem, used_paint, walk_build,
};
use crate::doc::{Document, Size};
use crate::error::{Error, Feature, Later, LimitError, Stage, Unsupported};
use crate::geom::{self, PathRef, PathSeg, PathWriter, Point, Rect, Transform};
use crate::mem::{MVec, Plain, lower_bound, lower_bound_try, stable_sort};
use crate::style::cascade::{ORIGIN_ATTR, SRC_INPUT, SRC_STORE, WIDE_NONE, spec_of};
use crate::style::computed::{
    Axis, Base, CPaint, Computed, DASH_NONE, FX_CLIP, FX_CSS_TRANSFORM, FX_MASK, G_CX, G_CY, G_HEIGHT, G_R, G_RX, G_RY,
    G_WIDTH, G_X, G_Y, LINK_CUT, LINK_LIVE, Metric, PAINT_CONTEXT_FILL, PAINT_CONTEXT_STROKE, VISIBLE, resolve,
};
use crate::style::props::lookup;
use crate::tree::resources::Resources;
use crate::tree::text::TextParts;
use crate::tree::text::compose::{TextMaker, TextOut, with_maker};
use crate::tree::{
    CAP_BUTT, CAP_ROUND, CAP_SQUARE, CRISP, EVEN_ODD, Effect, Group, HAS_FILL, HAS_STROKE, HAS_VP, JOIN_BEVEL,
    JOIN_MITER, JOIN_ROUND, NO_PAINT, NON_SCALING, OWNER_SHAPE, PATH_LENGTH_ZERO, PaintRec, PathNode, STROKE_FIRST,
    TEMPLATE_CLIP, TEMPLATE_FILTER, TEMPLATE_MASK, TEMPLATE_SHAPE, Template, Tree,
};
use crate::values::{Color, Length, MathAt, Values, path};
use crate::xml::lex::Span;
use crate::xml::{FLAG_IN_STORE, KIND_ELEMENT, NS_NONE, NS_SVG};

mod lit;
mod text;

/// 宣言ごとに 1 度だけ読むものの種類。
const KEY_D_ATTR: u8 = 0;
const KEY_D_CSS: u8 = 1;
const KEY_POLYLINE: u8 = 2;
const KEY_POLYGON: u8 = 3;
const KEY_DASH: u8 = 4;

/// 宣言の鍵（値の置き場・範囲・種類）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tree) struct DeclKey {
    start: u32,
    end: u32,
    src: u8,
    kind: u8,
    pad: [u8; 2],
}

impl Plain for DeclKey {}

impl DeclKey {
    /// `path` の `d`（属性か、CSS の `path()`）。
    pub(in crate::tree) fn path_data(src: u8, span: Span, attr: bool) -> DeclKey {
        DeclKey::new(src, span, if attr { KEY_D_ATTR } else { KEY_D_CSS })
    }

    fn new(src: u8, span: Span, kind: u8) -> DeclKey {
        DeclKey { start: span.start, end: span.end, src, kind, pad: [0; 2] }
    }

    fn less(&self, o: &DeclKey) -> bool {
        (self.src, self.start, self.end, self.kind) < (o.src, o.start, o.end, o.kind)
    }
}

/// 鍵ごとの読んだ結果（置き場の範囲：幾何は命令と座標、破線は破線の置き場。`done` が 0 ならまだ読んでいない）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct DeclSlot {
    a: [u32; 2],
    b: [u32; 2],
    done: u8,
    /// 破線の並びに % の長さがある（feImage の参照先の型紙の印。M4 の単位 E1c）
    pct: u8,
    pad: [u8; 2],
}

impl Plain for DeclSlot {}

const SLOT_EMPTY: DeclSlot = DeclSlot { a: [0, 0], b: [0, 0], done: 0, pct: 0, pad: [0; 2] };

impl<'s> Document<'s> {
    /// 木を作る段の見積もり（architecture.md §3.1）。描く木に入りうる画像と文字の要るものを確かめ（ラスターの画像は
    /// `res.images` のデコーダがなければ `Unsupported`（`Image`）、SVG の画像は `Unsupported`（`NestedSvg`）、文字は
    /// `res.fonts` がないか空なら `Unsupported`（`TextWithoutFonts`）、まだ描かない書き方があれば `NotYet`。
    /// 使われる pattern・marker・feImage の参照先の中のものは `build` が `NotYet` にする）、展開の数を
    /// `Limits::instances` と比べる（超えれば `Limit`（`Instances`））。手間と確保は、次の和：展開した要素ごとの重み（`doc::refs` が
    /// 展開の数と同じ数え方で足したもの）、宣言ごとに 1 度だけ読む分、文字を組む分（木を作る段と同じ関数で実際に組んで数える。
    /// 手間は `Limits::build_work`、確保は `estimate_bytes` で払う）、画像を読む分（data: の URL を読み、デコーダの `size` で画素の量を求める：
    /// 見積もりの段で読む。ADR-172）。手間と確保の山を `Limits::build_work`・`build_bytes` と比べ、超えれば `Limit`（`Work`・
    /// `Memory`。段は `Build`）を返す（architecture.md §3.1 の「木を作る手間・木を作る確保」。これが通れば、同じ文書と同じ
    /// デコーダと同じフォントの集まりの `build` は `Limit` にならない（確保器の失敗と中止とデコーダの誤りを除く））。
    ///
    /// 返す手間は、`build` を呼んだときの全体：`build` は、始めにこの見積もりをもう 1 度走らせるので、その分を本体の手間に足す（文字を組む分は、
    /// 本体と同じだけある）。上限と比べるのは本体の手間だけ。
    pub fn estimate_build(&self, res: &Resources<'_>, cancel: &dyn Cancel) -> Result<Estimate, Error> {
        let mut own = crate::doc::Watch::default();
        let est = self.estimate_build_watch(res, cancel, &mut own)?;
        Ok(Estimate { work: est.work.saturating_add(own.work), ..est })
    }

    /// [`Document::estimate_build`] と同じに見積もり、木を作る本体の見積もり（`build` が中で走らせる見積もりの手間を足す前の値）を返す。見積もりの
    /// 段の勘定の見張りの値を `watch` に書く（画像の data: の URL を見積もりの段で読むので、試験とファズが確保の合計を照らす。C7）。
    pub(crate) fn estimate_build_watch(
        &self,
        res: &Resources<'_>,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<Estimate, Error> {
        let budget = Budget::new(Stage::EstimateBuild, self.limits.estimate_work, self.limits.estimate_bytes, cancel);
        // 文字は木を作る段と同じ関数で組むので、手間は木を作る段の上限で払う（読む段の見積もりと同じ考え。ADR-70）：見積もりの段の上限で
        // 払うと、作れる木を見積もりだけで断る。確保は見積もりの段の上限のまま：呼び手がメモリを予約する前に走り、手間と違って、取った
        // 確保は止めても戻せない
        let texts = Budget::new(Stage::Build, self.limits.build_work, self.limits.estimate_bytes, cancel);
        let r = self.estimate_build_in(res, &budget, &texts);
        let (tw, bw) = (crate::doc::Watch::of(&texts), crate::doc::Watch::of(&budget));
        *watch = crate::doc::Watch { work: tw.work.saturating_add(bw.work), ..tw.then(&bw) };
        r
    }

    fn estimate_build_in(
        &self,
        res: &Resources<'_>,
        budget: &Budget<'_>,
        texts: &Budget<'_>,
    ) -> Result<Estimate, Error> {
        let budget = budget_ref(budget);
        budget.spend(cost::OP_STEP)?;
        self.check_build(res)?;
        let r = self.report.bytes();
        let sum = |text: &text::TextCost, img: &crate::tree::image::ImageCost| {
            let w = &self.refs.weights;
            // 報告のデコーダの識別子（デコーダに画像を渡したときだけ）と、足す警告（壊れた画像は要素ごと。ADR-180）
            let id = match res.images {
                Some(dec) if img.used => dec.id().len() as u64,
                _ => 0,
            };
            let warns = img.warns.saturating_add(text.warns);
            let (warn_held, warn_sort) = self.report.extra_bytes(warns);
            let work = w
                .work
                .saturating_add(self.report.copy_work(warns))
                .saturating_add(BUILD_FIXED)
                .saturating_add(img.work)
                .saturating_add(text.work)
                .saturating_add(cost::copy(id).saturating_add(cost::ALLOC_STEP));
            Estimate {
                work,
                peak_bytes: w
                    .peak_bytes
                    .saturating_add(r)
                    .saturating_add(BUILD_FIXED_BYTES)
                    .saturating_add(img.peak)
                    .saturating_add(text.peak)
                    .saturating_add(id)
                    .saturating_add(warn_held)
                    .saturating_add(warn_sort),
                result_bytes: w
                    .result_bytes
                    .saturating_add(r)
                    .saturating_add(img.held)
                    .saturating_add(text.held)
                    .saturating_add(id)
                    .saturating_add(warn_held),
            }
        };
        let (mut text, mut img) = (text::TextCost::default(), crate::tree::image::ImageCost::default());
        if let Some(set) = res.fonts.filter(|_| self.needs.text) {
            // 文字のほかの分だけで上限を超える文書では、組まずに断る
            self.check_limits(sum(&text, &img))?;
            text = text::estimate(self, set, texts).map_err(|e| match e {
                // 確保の上限は見積もりの段のもの
                Error::Limit(l) if l.resource == crate::error::Resource::Memory => {
                    Error::Limit(LimitError { stage: Stage::EstimateBuild, ..l })
                }
                e => e,
            })?;
        }
        if !self.images.is_empty() {
            img = crate::tree::image::estimate(self, res.images, budget)?;
        }
        self.check_limits(sum(&text, &img))
    }

    /// 見積もりが、木を作る段の上限の内か。
    fn check_limits(&self, est: Estimate) -> Result<Estimate, Error> {
        let limits = &self.limits;
        if est.work > limits.build_work {
            return Err(Error::limit(crate::error::Resource::Work, est.work, limits.build_work, Stage::Build));
        }
        if est.peak_bytes > limits.build_bytes {
            return Err(Error::limit(crate::error::Resource::Memory, est.peak_bytes, limits.build_bytes, Stage::Build));
        }
        Ok(est)
    }

    /// 木を作る（architecture.md §3）。見積もり（上限を超えれば `Limit`）の値を上限にして作る。画像は `res.images` の
    /// デコーダで読む（ADR-172）。
    pub fn build(&self, res: &Resources<'_>, cancel: &dyn Cancel) -> Result<Tree, Error> {
        self.build_limited(res, cancel, &mut crate::doc::Watch::default())
    }

    /// [`Document::build`] と同じに（見積もりを上限にして）作り、勘定の見張りの値を `watch` に書く（試験とファズが
    /// 確保の合計と山を照らす）。
    pub(crate) fn build_limited(
        &self,
        res: &Resources<'_>,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<Tree, Error> {
        // 見積もりの段の確保（画像の data: の URL を読む。C7）も見張りの値に入れる（計画の段と同じ）
        let mut ew = crate::doc::Watch::default();
        let est = match self.estimate_build_watch(res, cancel, &mut ew) {
            Ok(e) => e,
            Err(e) => {
                *watch = ew;
                return Err(e);
            }
        };
        let budget = Budget::new(Stage::Build, est.work, est.peak_bytes, cancel);
        let r = build_tree(self, res, &budget);
        let bw = crate::doc::Watch::of(&budget);
        *watch = crate::doc::Watch {
            peak: bw.peak.max(ew.peak),
            charged: bw.charged.saturating_add(ew.charged),
            charges: bw.charges.saturating_add(ew.charges),
            max_spend: bw.max_spend.max(ew.max_spend),
            over_released: bw.over_released || ew.over_released,
            ..bw
        };
        r
    }

    /// [`Document::build`] と同じに、見積もりでなく文書の上限（[`crate::limits::Limits`]）を上限にして作り、勘定の見張りの値を
    /// `watch` に書く（試験とファズが見積もり ≥ 実際を確かめる。上限をなくすと、終わらない輪が、断られずにメモリを取り続ける）。
    pub(crate) fn build_watch(
        &self,
        res: &Resources<'_>,
        cancel: &dyn Cancel,
        watch: &mut crate::doc::Watch,
    ) -> Result<Tree, Error> {
        self.check_build(res)?;
        let budget = Budget::new(Stage::Build, self.limits.build_work, self.limits.build_bytes, cancel);
        let r = build_tree(self, res, &budget);
        *watch = crate::doc::Watch::of(&budget);
        r
    }

    /// 木を作る前に決まる断り（展開の数・画像・文字）。
    fn check_build(&self, res: &Resources<'_>) -> Result<(), Error> {
        let n = self.refs.instances;
        if n > self.limits.instances {
            return Err(Error::limit(
                crate::error::Resource::Instances,
                n,
                self.limits.instances,
                Stage::EstimateBuild,
            ));
        }
        let unsupported = |feature| Err(Error::Unsupported(Unsupported { feature, position: None }));
        if self.needs.svg_images {
            return unsupported(Feature::NestedSvg);
        }
        if self.needs.raster_images && res.images.is_none() {
            return unsupported(Feature::Image);
        }
        if self.needs.text {
            match res.fonts {
                Some(f) if !f.is_empty() => {}
                _ => return unsupported(Feature::TextWithoutFonts),
            }
        }
        Ok(())
    }
}

/// 木を作る段の決まった手間と確保（根の計算・入れ物の確保の始まりなど）。
const BUILD_FIXED: u64 = 64 * cost::ALLOC_STEP;
const BUILD_FIXED_BYTES: u64 = 4096;

/// 木を作る（`budget` は見積もりの値を上限にしたもの）。文字を組む段は深く積むので（NFR-03 の 128 KiB）、置き場を作る・先に読む・たどって
/// 入れる・閉じるを別の関数に分け、大きな値はここに 1 つだけ置いて貸す（最適化しないビルドは、値を受けて渡すたびに写しの分も枠に取る）。
/// 文字を組む道具も大きいので、たどる間だけ持つ。
pub(crate) fn build_tree(d: &Document<'_>, res: &Resources<'_>, budget: &Budget<'_>) -> Result<Tree, Error> {
    let budget = budget_ref(budget);
    // 値の分からない `@supports` の条件の宣言か、`@property` で登録した名前を使う宣言が効く要素があれば断る（Chrome の値が、条件の
    // 真偽や登録した型と初期の値で変わりうる）
    let unsure = d.styles.unsure;
    if unsure != crate::xml::NONE {
        let pos = d.xml.nodes.as_slice().get(unsure as usize).map(|n| u64::from(n.pos));
        let later = if d.styles.registered { Later::RegisteredProperty } else { Later::Supports };
        return Err(Error::Unsupported(Unsupported { feature: Feature::NotYet(later), position: pos }));
    }
    let mut out = empty_out(d, budget);
    gather_refs(d, res, &mut out, budget)?;
    let mut text = match res.fonts {
        // 文字を組む道具は、文字のある文書でだけ作る
        Some(set) if d.needs.text => with_maker(d, set, budget, &mut |maker| {
            fill_out(d, &mut out, Some(&mut *maker), budget)?;
            maker.finish()
        })?,
        _ => {
            fill_out(d, &mut out, None, budget)?;
            TextOut::none(budget)
        }
    };
    finish_tree(d, res, &mut out, &mut text, budget)
}

/// 文書をたどって、木の節・群・型紙を置き場に入れる。
#[inline(never)]
fn fill_out<'b>(
    d: &Document<'_>,
    out: &mut Out<'b>,
    mut maker: Option<&mut TextMaker<'_, '_, 'b>>,
    budget: &'b Budget<'b>,
) -> Result<(), Error> {
    let keys = collect_keys(d, budget)?;
    let mut slots: MVec<'_, DeclSlot> = MVec::with_capacity(budget, keys.len())?;
    slots.resize_to(keys.len(), SLOT_EMPTY)?;
    reserve(out, &d.refs.weights, budget)?;

    // feImage の参照先のうち描くもの（節の昇順）と、その型紙の番号（参照先を文書の位置で見たときに場所を取る：型紙の表は節の
    // 昇順のまま。M4 の単位 C2）
    let targets = core::mem::replace(&mut out.fset.targets, MVec::new(budget));
    let mut image_tmpl: MVec<'_, u32> = MVec::with_capacity(budget, targets.len())?;
    image_tmpl.resize_to(targets.len(), crate::xml::NONE)?;
    // 参照される clipPath・mask（型紙の根）と、そこへの道は文書の段が数えた（ADR-123）
    // 描く `text` に着いたときの、文字の値の始まり
    let start = core::cell::Cell::new(None);
    walk_build(d, d.refs.wants.as_slice(), targets.as_slice(), budget, &start, &mut |item| {
        let mut to = text::TextPlace { keys: keys.as_slice(), slots: &mut slots, out };
        if !add_item(d, item, &mut to, targets.as_slice(), &mut image_tmpl, budget)? {
            return Ok(());
        }
        if let Some(maker) = &mut maker
            && item.ctm_known
            && text::visit_text(d, item, &start, maker, &mut to, budget)?
        {
            return Ok(());
        }
        clip_viewport(d, item, out, budget)
    })?;
    while !out.open.is_empty() {
        budget.spend(cost::OP_STEP)?;
        close_open(d, out, budget)?;
    }
    drop((slots, keys));
    // feImage のプリミティブに参照先の型紙を引く（M4 の単位 C2）
    link_images(&mut out.fset, targets.as_slice(), image_tmpl.as_slice(), budget)?;
    if out.image_later != 0 {
        for t in out.templates.as_mut_slice() {
            budget.spend(cost::OP_STEP)?;
            if t.kind == crate::tree::TEMPLATE_IMAGE && t.later == 0 {
                t.later = out.image_later;
            }
        }
    }
    Ok(())
}

/// 木より先に読むもの：画像と filter の要素（たどる関数の積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn gather_refs<'b>(
    d: &Document<'_>,
    res: &Resources<'_>,
    out: &mut Out<'b>,
    budget: &'b Budget<'b>,
) -> Result<(), Error> {
    // 画像を読む（描く木に入りうる data: のラスターの画像。feImage のものも。同じ値は 1 度だけ。C7。ADR-172。壊れた画像は
    // 描かずに警告：ADR-180）
    out.images = crate::tree::image::decode_all(d, res.images, budget)?;
    // 参照される filter の要素を型紙にする（参照がなければ文書をたどらない。feImage は読んだ画像の番号を持つ。M4 の単位 C）
    out.fset = crate::tree::filter::gather(d, &out.images, budget)?;
    Ok(())
}

/// たどった要素 1 つを、群を開いて置き場に入れる。返すのは、中身を続けて見る描く要素か（型紙の根・型紙への道・降りない要素は、ここで済む）。
#[inline(never)]
fn add_item(
    d: &Document<'_>,
    item: &WalkItem,
    to: &mut text::TextPlace<'_, '_>,
    targets: &[u32],
    image_tmpl: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    let out = &mut *to.out;
    if item.node == 0 {
        out.root = Some(item.computed);
    }
    // switch の子の display: contents（Chrome は contents の子孫をそれぞれ switch の選び方に入れる。選ばれなかった子も
    // 見る。単位 B の 3 回目のレビュー）
    if item.computed.fx & crate::style::computed::FX_CONTENTS != 0
        && d.xml.node(item.parent).is_some_and(|p| p.ns == crate::xml::NS_SVG && p.local.of(d.input) == b"switch")
    {
        let pos = d.xml.node(item.node).map(|n| u64::from(n.pos));
        later_or_refuse(out, item, Later::DisplayContents, pos)?;
    }
    // 親でなくなった開いた要素を下ろす（群を閉じる）
    while out.open.last().is_some_and(|o| o.node != item.parent) {
        budget.spend(cost::OP_STEP)?;
        close_open(d, out, budget)?;
    }
    // feImage の参照先：文書の位置で型紙の場所を取り、もう 1 度見る段で中身を作る（M4 の単位 C2）
    if item.image_target {
        reserve_image(item, out, targets, image_tmpl, budget)?;
    }
    if item.content_root == MODE_IMAGE {
        start_image(item, out, targets, image_tmpl.as_slice(), budget)?;
    }
    // clipPath の描く子の要素を数える（visibility が visible の図形と、参照先が visible の図形の use：use 自身の visibility
    // は見ない。形が空でも）。描く子（use は use か参照先）に none でない clip-path があれば、引けるかに依らず子ごとの型
    // （Chrome と同じ。変形が逆にできない子も数えるので、降りるかを見る前に。ADR-124〜ADR-126）
    if item.mode == MODE_CLIP && item.clip_counted && item.computed.visibility == VISIBLE {
        count_clip_child(d, item, out);
    }
    // グラデーションの直下の stop を集める（C3）
    if item.mode == MODE_GRADIENT
        && d.xml.node(item.node).is_some_and(|x| x.ns == NS_SVG && x.local.of(d.input) == b"stop")
        && out.open.last().is_some_and(|o| o.node == item.parent)
    {
        crate::tree::paint::gradient_stop(d, item, out.grads.as_slice(), &mut out.gstops, budget)?;
    }
    if !item.descends {
        return Ok(false);
    }
    let owner = out.open.last().map_or(0, |o| o.owner);
    // グラデーションと pattern の要素
    if item.content_root == MODE_GRADIENT || item.content_root == MODE_PATTERN {
        return paint_server(d, item, out, owner, budget).map(|()| false);
    }
    // marker の要素：表に集めて、中身の型紙を始め、marker の要素の不透明度・clip-path・mask の群を開く（中身の座標系。
    // 箱の切り取りは平らにする段が型紙の並びを包む。C5）
    if item.content_root == MODE_MARKER {
        return marker_template(d, item, out, budget).map(|()| false);
    }
    // 型紙の根（参照される clipPath・mask）：型紙を始める（ADR-123）。feImage の参照先は型紙を始めた（上）ので、自分を描く
    if item.content_root != 0 && item.content_root != MODE_IMAGE {
        return start_template(d, item, out, budget).map(|()| false);
    }
    // 描かない入れ物の中の、型紙への道
    if !item.rendered {
        return pass_through(item, out, owner).map(|()| false);
    }
    open_group(d, item, out, budget)?;
    visit(d, item, to.keys, to.slots, out, budget)?;
    Ok(true)
}

/// 入れ子の svg・use の中の symbol の表示の領域で切る群を開く（たどる関数の積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn clip_viewport(d: &Document<'_>, item: &WalkItem, out: &mut Out<'_>, budget: &Budget<'_>) -> Result<(), Error> {
    // 入れ子の svg・use の中の symbol の表示の領域で子を切る（自分の効果の群の内側）。自分に効く clip-path（url か基本の形）か
    // mask があれば切らない（Chrome と同じ。引けない url・型紙にならない clipPath・mask は効かないので切る：参照先は木の終わりに
    // 引くので、切り取りの群はいつも開き、自分の効果が生き残れば `resolve_effects` が切り取りを外す。C6・C6 の 3 回目のレビュー）
    let own_fx = out.open.last().is_some_and(|o| {
        o.node == item.node
            && (o.fx.iter().any(|&t| t != crate::xml::NONE && t != FX_DEAD) || o.shape != crate::xml::NONE)
    });
    // 自分の filter の並びに、生きた url の filter か blur()・drop-shadow() があれば切らない（Chrome と同じ。色だけを変える
    // 関数と、飛ばす url の filter（ADR-210 (3)）だけなら切る）。blur()・drop-shadow() とただ 1 つの url は群を開くときに決まる
    // ので、切り取りを作らない（M4 の単位 C の 1 回目のレビュー）。2 つ以上の並びの url の filter が生きているかは閉じるときに
    // 決まるので、譲る切り取りを作る（生きたものがあれば閉じるときに外す。M4 の単位 E1d）
    let own_filt = out.open.last().filter(|o| o.node == item.node).map_or(0, |o| o.filt);
    let own_moves = own_filt & FILT_MOVES != 0;
    let own_may = !own_moves && own_filt & FILT_MAY_MOVE != 0;
    // 自分の clip-path・mask で表示の領域で切らない入れ子の svg・symbol の中の、効果を作る子孫（不透明度 < 1・混ぜ方・clip-path・
    // mask・表示の領域で切る入れ子の svg）：Chrome はそれを外の表示の領域で切るので、まだ描かない（G。型紙（clipPath・mask・
    // pattern・marker）の中身は使う所で描くので、型紙の根の外の svg は見ない。C6 の 1 回目のレビュー）
    refuse_unclipped(d, item, out)?;
    if item.clips {
        if !own_moves {
            open_viewport(d, item, out, own_fx || own_may, budget)?;
        }
        // 自分の効果が生き残れば切らないので、中の効果を作る子孫はまだ描かない（G。ADR-167 (2)）
        if (own_fx || own_moves || own_may)
            && let Some(o) = out.open.as_mut_slice().last_mut()
            && o.node == item.node
        {
            o.vsupp = 1;
        }
    }
    Ok(())
}

/// 空の置き場（組み立てる関数の積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn empty_out<'b>(d: &Document<'_>, budget: &'b Budget<'b>) -> Out<'b> {
    Out {
        nodes: MVec::new(budget),
        groups: MVec::new(budget),
        templates: MVec::new(budget),
        effects: MVec::new(budget),
        open: MVec::new(budget),
        verbs: MVec::new(budget),
        coords: MVec::new(budget),
        dashes: MVec::new(budget),
        scratch: MVec::new(budget),
        points: MVec::new(budget),
        bbox: Rect::EMPTY,
        root: None,
        // 根の CSS の箱（大きさの決まる文書だけ。根の clip-path・mask の座標系と objectBoundingBox の箱。ADR-126）
        root_box: d.size.known().map_or(Rect::EMPTY, |s| Rect { x0: 0.0, y0: 0.0, x1: s.width, y1: s.height }),
        root_blend: false,
        sole: [crate::xml::NONE, 0],
        bbox_need: 0,
        vbox_need: 0,
        lit: lit::Lit::new(budget),
        sbox_need: 0,
        bbox_only: crate::doc::walk::bbox_only_root(d),
        shapes: MVec::new(budget),
        grads: MVec::new(budget),
        pats: MVec::new(budget),
        gstops: MVec::new(budget),
        pending: MVec::new(budget),
        markers: MVec::new(budget),
        muses: MVec::new(budget),
        images: crate::tree::image::Images::none(budget),
        img_paints: MVec::new(budget),
        fset: crate::tree::filter::FilterSet::new(budget),
        image_later: 0,
    }
}

/// clipPath の描く子の要素を数える（[`fill_out`] のたどりから、積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn count_clip_child(d: &Document<'_>, item: &WalkItem, out: &mut Out<'_>) {
    let is_use = |node: u32| d.xml.node(node).is_some_and(|x| x.ns == NS_SVG && x.local.of(d.input) == b"use");
    let below = out.open.len().checked_sub(2).and_then(|i| out.open.get(i));
    let hit = match (out.open.last(), below) {
        (Some(p), _) if p.kind == OPEN_ROOT && p.node == item.parent => {
            if is_use(item.node) {
                None
            } else {
                Some((p.template, false))
            }
        }
        (Some(u), Some(r)) if r.kind == OPEN_ROOT && u.node == item.parent && is_use(u.node) => {
            Some((r.template, u.clip_set != 0))
        }
        _ => None,
    };
    if let Some((ti, use_clip)) = hit
        && let Some(t) = out.templates.get_mut(ti as usize)
    {
        t.children = t.children.saturating_add(1);
        // 文字のある clipPath も子ごと（空の文字でも。Chrome と同じ。M5 の単位 T）
        let text = d.xml.node(item.node).is_some_and(|x| x.local.of(d.input) == b"text");
        if use_clip || text || item.computed.clip_set() {
            t.each = 1;
        }
    }
}

/// グラデーションの要素は、表に集めて直下の stop を集める（何も描かない。C3）。pattern の要素は、表に集めて中身の型紙を始める（C4）。
#[inline(never)]
fn paint_server(
    d: &Document<'_>,
    item: &WalkItem,
    out: &mut Out<'_>,
    owner: u32,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let base = Base {
        default_font: d.font_size,
        root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
        root_line: out.root.as_ref().map_or(item.computed.line_height, |r| r.line_height),
        viewport: item.viewport,
        doc: d.media_size,
        outermost: false,
        content_sized: false,
    };
    if item.content_root == MODE_GRADIENT {
        crate::tree::paint::gradient_root(d, item, &base, &mut out.grads, budget)?;
        return pass_through(item, out, owner);
    }
    let at = u32::try_from(out.templates.len()).map_err(|_| too_big())?;
    crate::tree::pattern::pattern_root(d, item, &base, at, &mut out.pats, budget)?;
    start_template(d, item, out, budget)
}

/// 何も描かない要素を、子へ降りるために開く。
#[inline(never)]
fn pass_through(item: &WalkItem, out: &mut Out<'_>, owner: u32) -> Result<(), Error> {
    open_apart(out, Open::new(item, crate::xml::NONE, owner, OPEN_PASS))
}

/// 木の置き場を重みの分だけ前もって確保する（組み立てる関数の積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn reserve<'b>(out: &mut Out<'b>, w: &crate::doc::weights::BuildWeights, budget: &'b Budget<'b>) -> Result<(), Error> {
    out.nodes = MVec::with_capacity(budget, cap(w.nodes)?)?;
    out.groups = MVec::with_capacity(budget, cap(w.groups)?)?;
    out.templates = MVec::with_capacity(budget, cap(w.templates)?)?;
    // clip・mask の効果の分だけを前もって確保する（filter の効果は並びの長さの上限で大きく見積もるので、積むたびに伸ばす。M4 の
    // 単位 C の 1 回目のレビュー）
    out.effects = MVec::with_capacity(budget, cap(w.masks)?)?;
    out.verbs = MVec::with_capacity(budget, cap(w.verbs)?)?;
    out.coords = MVec::with_capacity(budget, cap(w.coords)?)?;
    out.dashes = MVec::with_capacity(budget, cap(w.dashes)?)?;
    out.shapes = MVec::with_capacity(budget, cap(w.clip_shapes)?)?;
    out.grads = MVec::with_capacity(budget, cap(w.gradients)?)?;
    out.pats = MVec::with_capacity(budget, cap(w.patterns)?)?;
    out.gstops = MVec::with_capacity(budget, cap(w.stops)?)?;
    out.markers = MVec::with_capacity(budget, cap(w.markers)?)?;
    Ok(())
}

/// たどり終えた木を閉じる（効果の参照先・グラデーションの塗り・表示の並び・大きさ・背景。積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn finish_tree<'b>(
    d: &Document<'_>,
    res: &Resources<'_>,
    out: &mut Out<'b>,
    text: &mut TextOut<'b>,
    budget: &'b Budget<'b>,
) -> Result<Tree, Error> {
    // 効果の参照先を型紙に引き、引けない効果を群と型紙から外す（参照がないのと同じ。ADR-123）
    resolve_effects(&mut out.templates, &mut out.effects, &mut out.groups, budget)?;
    // グラデーションの塗りを解く（型紙の写しの前に。写しは節の塗りの番号を写す。C3）
    let base = Base {
        default_font: d.font_size,
        root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
        root_line: out.root.as_ref().map_or_else(|| initial_line(d.font_size), |r| r.line_height),
        viewport: None,
        doc: d.media_size,
        outermost: false,
        content_sized: false,
    };
    let servers = crate::tree::paint::Servers { grads: &mut out.grads, pats: out.pats.as_slice() };
    let (mut paints, stops) = crate::tree::paint::finish(
        d,
        &mut out.nodes,
        servers,
        taken(&mut out.gstops),
        taken(&mut out.pending),
        out.img_paints.len(),
        &base,
        budget,
    )?;
    // 画像の節の塗り（番号は印と重ならない。C7）
    for ip in out.img_paints.as_slice() {
        budget.spend(cost::OP_STEP)?;
        let at = u32::try_from(paints.len())
            .ok()
            .filter(|&i| i < crate::tree::LATER_TRANSFORM_BOX)
            .ok_or_else(|| budget.too_large())?;
        paints.push(ip.rec)?;
        if let Some(n) = out.nodes.get_mut(ip.node as usize) {
            n.paints[0] = at;
        }
    }
    drop(taken(&mut out.img_paints));
    drop(taken(&mut out.pats));
    drop(taken(&mut out.grads));
    drop(taken(&mut out.open));
    drop(taken(&mut out.scratch));
    drop(taken(&mut out.points));
    // 付けた marker の参照先（XML の節）を marker の番号に引く（marker の表は文書の順。型紙にしなかった marker は付けない：
    // Chrome と同じ。C5）
    resolve_marker_uses(out.muses.as_mut_slice(), out.markers.as_slice(), budget)?;
    // 大きさを中身で決める文書で根の viewBox の幅か高さが 0：外接矩形だけを使い、何も描かない（ADR-78 (7)）
    if out.bbox_only {
        out.nodes.clear();
        out.groups.clear();
        out.templates.clear();
        out.effects.clear();
        out.verbs.clear();
        out.coords.clear();
        out.dashes.clear();
        out.fset.defs.clear();
        out.fset.prims.clear();
        out.fset.inputs.clear();
        out.fset.nums.clear();
        text.parts = TextParts::EMPTY;
    }
    // 表示の並びに平らにする（型紙の写しの節は節の置き場の後ろ。ADR-123）
    let w = &d.refs.weights;
    let flat = crate::tree::flat::flatten(
        &mut out.nodes,
        out.groups.as_mut_slice(),
        out.templates.as_mut_slice(),
        out.effects.as_slice(),
        (out.fset.defs.as_slice(), out.fset.prims.as_slice()),
        paints.as_slice(),
        out.muses.as_slice(),
        out.markers.as_slice(),
        cap(w.ops)?,
        cap(w.masks)?,
        cap(w.fuses)?,
        budget,
    )?;
    // 描く木と、そこから使われる pattern・marker の型紙だけを見て、まだ描かない塗りと pattern・marker の中身の非スケーリングの
    // 線で断る（ADR-149・ADR-150・C5）
    let parts = UsedParts {
        nodes: out.nodes.as_slice(),
        templates: out.templates.as_slice(),
        paints: paints.as_slice(),
        markers: out.markers.as_slice(),
        muses: out.muses.as_slice(),
        prims: out.fset.prims.as_slice(),
    };
    refuse_used(flat.ops.as_slice(), flat.main_ops, &parts, budget)?;
    let size = match d.size.known() {
        Some(s) => s,
        None => content_size(&out.bbox),
    };
    // 背景は、根が svg なら塗る（display: none・偽の条件の根も、viewBox の幅か高さが 0・変形が逆にできないなどで中身を
    // 描かない根も。Chrome と同じ。ADR-101 (8)・ADR-102）
    let first = d.xml.nodes.as_slice().first();
    let paint_background =
        out.root.is_some() && first.is_some_and(|n| n.ns == crate::xml::NS_SVG && n.local.of(d.input) == b"svg");
    let background = if paint_background { root_background(d, out.root.as_ref(), budget)? } else { [0.0; 4] };
    let (root_font, root_line) =
        out.root.as_ref().map_or_else(|| (d.font_size, initial_line(d.font_size)), |r| (r.font_size, r.line_height));
    let report = report_of(d, res, &out.images, text, budget)?;
    Ok(Tree {
        size,
        nodes: exact(taken(&mut out.nodes))?,
        groups: exact(taken(&mut out.groups))?,
        templates: exact(taken(&mut out.templates))?,
        effects: exact(taken(&mut out.effects))?,
        ops: exact(flat.ops)?,
        main_ops: flat.main_ops,
        masks: exact(flat.masks)?,
        paints: exact(paints)?,
        stops: exact(stops)?,
        markers: exact(taken(&mut out.markers))?,
        marker_uses: exact(taken(&mut out.muses))?,
        filters: exact(taken(&mut out.fset.defs))?,
        prims: exact(taken(&mut out.fset.prims))?,
        prim_inputs: exact(taken(&mut out.fset.inputs))?,
        prim_nums: exact(taken(&mut out.fset.nums))?,
        fuses: exact(flat.fuses)?,
        images: exact(taken(&mut out.images.recs))?,
        // 画素の置き場は読む前に大きさの和で 1 度だけ取った（詰めて写さない：写すと画素が 2 倍の山になる）
        image_px: taken(&mut out.images.px).freeze(),
        text: core::mem::replace(&mut text.parts, TextParts::EMPTY),
        group_depth: flat.depth,
        verbs: exact(taken(&mut out.verbs))?,
        coords: exact(taken(&mut out.coords))?,
        dashes: exact(taken(&mut out.dashes))?,
        root_font,
        root_line,
        doc_size: d.media_size,
        background,
        root_blend: out.root_blend && !out.bbox_only,
        report,
    })
}

/// 木の報告：読む段の報告に、壊れた画像と文字の警告・使った書体・見つからなかった字・画像のデコーダを足す。
#[inline(never)]
fn report_of(
    d: &Document<'_>,
    res: &Resources<'_>,
    images: &crate::tree::image::Images<'_>,
    text: &mut TextOut<'_>,
    budget: &Budget<'_>,
) -> Result<crate::report::Report, Error> {
    let [glyph, limit, script] = text.added();
    let broken = (crate::report::WarningKind::BrokenImage, images.broken.as_slice());
    let mut report = d.report.copy_in(budget, &[broken, glyph, limit, script])?;
    let fonts = core::mem::replace(&mut text.fonts, crate::mem::Frozen::empty());
    report.set_text(fonts, core::mem::replace(&mut text.missing, crate::mem::Frozen::empty()));
    if images.used
        && let Some(dec) = res.images
    {
        report.set_decoder(dec.id(), budget)?;
    }
    Ok(report)
}

/// 根の背景（根の要素を通らなかった木は初期値で読む。初期値の `Computed` を [`finish_tree`] の積み上げの枠に置かないため分ける）。
#[inline(never)]
fn root_background(d: &Document<'_>, root: Option<&Computed>, budget: &Budget<'_>) -> Result<[f64; 4], Error> {
    match root {
        Some(r) => background_of(d, r, budget),
        None => background_of(d, &Computed::initial(d.font_size), budget),
    }
}

/// 根の要素の `background-color`（`currentColor` は根の `color`。書いていない・読めなければ透明。resvg・Chrome と同じく描く。
/// ADR-97 (4)）。
fn background_of(d: &Document<'_>, root: &Computed, budget: &Budget<'_>) -> Result<[f64; 4], Error> {
    let budget = budget_ref(budget);
    let bufs = d.bufs();
    // 画像の層（勝った background-image。まとめから分けたものは印で、長い名前は値を読む）：グラデーションと data: の画像は
    // まだ描かない（Chrome は描く。黙って違う絵にしない。ADR-101 (8)・ADR-102）
    if let Some(img) = lookup(b"background-image", false) {
        for s in d.styles.of(0) {
            budget.spend(cost::OP_STEP)?;
            if s.prop != img || s.wide != WIDE_NONE {
                continue;
            }
            // 印はカスケードが宣言ごとに 1 度だけ求めたもの（読み直さない。木を作る段の見積もりの外の手間にしない）
            let flags = s.pad[0] & !crate::style::cascade::BG_IMAGE_FROM_SHORTHAND;
            let not_yet =
                |l: Later| Err(Error::Unsupported(Unsupported { feature: Feature::NotYet(l), position: None }));
            if flags & crate::style::valid::IMAGE_GRADIENT != 0 {
                return not_yet(Later::Gradient);
            }
            if flags & (crate::style::valid::IMAGE_DATA | crate::style::valid::IMAGE_FUNCTION) != 0 {
                return not_yet(Later::BackgroundImage);
            }
        }
    }
    let Some(id) = lookup(b"background-color", false) else { return Ok([0.0; 4]) };
    for s in d.styles.of(0) {
        budget.spend(cost::OP_STEP)?;
        if s.prop != id {
            continue;
        }
        if s.wide != WIDE_NONE {
            continue;
        }
        let c = match Values::new(bufs.of(s.src), s.value, budget).color()? {
            Some(crate::values::ColorValue::Color(c)) => c,
            Some(crate::values::ColorValue::CurrentColor) => root.color,
            None => return Ok([0.0; 4]),
        };
        return Ok(with_opacity(c, 1.0));
    }
    Ok([0.0; 4])
}

/// 中身で決まる文書の大きさ（外接矩形の右下。中身がないか、右か下が 0 以下か有限でなければ 100 × 100。resvg と同じ。
/// FR-OUT-01・ADR-113 (3)）。
fn content_size(bbox: &Rect) -> Size {
    let (w, h) = (bbox.x1, bbox.y1);
    if bbox.is_empty() || !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return Size { width: 100.0, height: 100.0 };
    }
    Size { width: w, height: h }
}

/// 置き場から取り出す（残るのは空の置き場）。
fn taken<'b, T: Plain>(v: &mut MVec<'b, T>) -> MVec<'b, T> {
    let empty = MVec::new(v.budget());
    core::mem::replace(v, empty)
}

/// 上限の容量で取った置き場を、使った長さに詰めて写す（木が持ち続ける量を実際の量にする）。
fn exact<T: Plain>(v: MVec<'_, T>) -> Result<crate::mem::Frozen<T>, Error> {
    let mut e: MVec<'_, T> = MVec::with_capacity(v.budget(), v.len())?;
    e.append_slice(v.as_slice())?;
    drop(v);
    Ok(e.freeze())
}

fn cap(n: u64) -> Result<usize, Error> {
    usize::try_from(n).map_err(|_| Error::limit(crate::error::Resource::Memory, n, u64::MAX, Stage::Build))
}

/// 開いた要素の積み上げの 1 段（描く木と型紙に入る要素・型紙の根・型紙への道ごと。群を開いたなら群の番号）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Open {
    node: u32,
    group: u32,
    /// 子の節と群の持ち主（描く木 0、型紙 k は k ＋ 1）
    owner: u32,
    /// 型紙の根なら型紙の番号（ほかは NONE）
    template: u32,
    /// clip-path・mask の参照先（XML の節。なければ NONE）
    fx: [u32; 2],
    /// 部分木で作った、持ち主の同じ節の数と、その最後の節の番号（型紙の節は数えない。ADR-124）
    nodes: u32,
    last: u32,
    /// CSS の基本の形の clip-path（[`Out::shapes`] の番号。なければ NONE。ADR-130）
    shape: u32,
    /// 部分木に Chrome が層にする群がある（[`INNER_LAYER`]。α に畳んだものも。外の群は α に畳まない：Chrome は層の中の
    /// 層を畳まない。ADR-120 (1)）。pattern の中身と feImage の参照先の中身では、中の層がただ 1 つで、それを 1 度目の畳みが
    /// 消したなら [`INNER_FOLDED`]・[`INNER_GONE`]（Chrome はこの 2 つの中身をもう 1 度畳む。ADR-210 (3)(c)）
    inner: u8,
    /// 部分木（群を作った要素で止まる）に、中身の有無に依らず mix-blend-mode が normal でない要素がある（Chrome は隔ての
    /// 層を様式で決める。ADR-121 (1)）：図形・群・文字の要素のもの（[`BLEND_ANY`]）と、文字の中の要素のもの（[`BLEND_SPAN`]）
    style_blend: u8,
    /// 自分の mix-blend-mode が normal でない
    self_blend: u8,
    /// [`OPEN_PASS`]・[`OPEN_ROOT`]（外接矩形を親へ伝えない）か 0
    kind: u8,
    /// 部分木で型紙が始まった（群の範囲に型紙の節と群が入る：群を表から消さない）
    tmpl: u8,
    /// clip-path が none でない（clipPath の子の use：参照先とともに子ごとの型を決める。ADR-125）
    clip_set: u8,
    /// clip-path の形を読めた（visit が断らない。群を作らなくても。ADR-130）
    shaped: u8,
    /// 要素の `mask-mode`（mask の効果に載せる。ADR-136）
    mask_mode: u8,
    /// 自分か祖先（同じ型紙の中か、型紙の外の描く木）が、自分の clip-path・mask のために表示の領域で切らない入れ子の svg・symbol
    /// （中で効果を作る子孫はまだ描かない。開くときに親から受け継ぎ、型紙の根は 0。C6 の 1 回目のレビュー）
    vsupp: u8,
    /// 部分木に、中身の節がなくても残す群（filter の群）がある（外の群を中身のない群として消さない。M4 の単位 C）
    held: u8,
    /// filter の印（[`FILT_ON`]・[`FILT_MOVES`]・[`FILT_EMPTY`]・[`FILT_MAY_MOVE`]。M4 の単位 C の 1 回目のレビュー）と、
    /// clip-path・mask の参照を輪として切った印（[`FILT_CUT_CLIP`]・[`FILT_CUT_MASK`]）。どれもビットごとに見る
    filt: u8,
    /// feImage の参照先の型紙の印（親へ伝える。M4 の単位 E1c）：部分木に marker を付けた図形がある（[`VALL_MARKER`]。型紙を
    /// 見える矩形で切らない）・部分木の描く要素に % の長さがある（[`VALL_REL`]。型紙を表示の領域 → 部分領域の写しで描く）
    vall: u8,
    /// filter の効果の範囲（[`Out::effects`] の始めと数。数が 0 なら filter なし。M4 の単位 C）
    filters: [u32; 2],
    /// 根からの変形と、子に掛ける変形（外接矩形を親の子の座標系へ写す）
    ctm: Transform,
    ctm_children: Transform,
    /// 外接矩形（子の座標系。図形は幾何、入れ物は子の箱を写した和：Chrome と同じ。clip-path・mask の objectBoundingBox）
    bbox: Rect,
    /// 線の箱（子の座標系。図形は線の輪郭のちょうどの外接矩形、線がなければ外接矩形。入れ物は子の箱を写した和。clip-path の
    /// stroke-box。ADR-130）
    sbox: Rect,
    /// 見える矩形（子の座標系。feImage の参照先の型紙の中だけ：図形は外接矩形を線の太さの決まった分だけ広げた箱
    /// （[`visible_box`]）、入れ物は子の箱を写した和。Chrome が feImage の参照先を描く層を切る箱。M4 の単位 E1c。ADR-209 (2)）
    vbox: Rect,
}

/// [`Open::inner`]：中に Chrome が層にする群がある（外の群は畳まない）。
const INNER_LAYER: u8 = 1;
/// [`Open::inner`]（pattern の中身と feImage の参照先の中身だけ）：中の層はただ 1 つで、α に畳む filter のない群（中身は描く
/// 命令 1 つ。木を作る段が畳むものと、参照先のない・種類の違う url の clip-path・mask だけを持ち、平らにする段が畳むもの）。
/// 外の群は、効く filter の残らない不透明度 1 の filter の群（mask を書いていず、輪として切った参照も持たないもの）だけが
/// もう 1 度畳める。
const INNER_FOLDED: u8 = 2;
/// [`Open::inner`]（同じ文脈だけ）：中の層はただ 1 つで、効く filter の残らない不透明度 1 の filter の群（中身は描く命令 1 つ。
/// 平らにする段が層なしにする）。外の群は、輪として切った参照を持たない filter のない群か、効く filter の残らない不透明度 1 の
/// filter の群（mask を書いていず、輪として切った参照も持たないもの）ならもう 1 度畳める。
const INNER_GONE: u8 = 3;

/// 開いた要素の種類：型紙への道・型紙の根。
const OPEN_PASS: u8 = 1;
const OPEN_ROOT: u8 = 2;

/// [`Open::vall`] の印：marker を付けた図形がある・% の長さがある。
const VALL_MARKER: u8 = 1;
const VALL_REL: u8 = 2;
/// [`Open::vall`] の印：部分木（自分は除く）に filter か mask を掛けた要素がある（Chrome の見える矩形は filter で広がり、mask で
/// 丸めの段が増える。照明の中身の箱を決められないものにする。feImage の型紙は読まない。M4 の単位 E2d）。
const VALL_LAYER: u8 = 4;
/// [`Open::vall`] の印（外接矩形の要る所だけ。親へ伝えるかは [`pass_box`] が決める）：箱のある子がある・箱を計算し直すきっかけの子が
/// ある・箱を持たない要素（`display: contents`）・線か marker で外接矩形より広がる図形がある。
const VALL_BOXED: u8 = 8;
const VALL_TOUCHED: u8 = 16;
const VALL_THROUGH: u8 = 32;
const VALL_WIDE: u8 = 64;
/// 上の 4 つ。
const VALL_BOX: u8 = VALL_BOXED | VALL_TOUCHED | VALL_THROUGH | VALL_WIDE;

impl Open {
    fn new(item: &WalkItem, group: u32, owner: u32, kind: u8) -> Open {
        Open {
            node: item.node,
            group,
            owner,
            template: crate::xml::NONE,
            fx: [crate::xml::NONE; 2],
            nodes: 0,
            last: crate::xml::NONE,
            shape: crate::xml::NONE,
            inner: 0,
            style_blend: 0,
            self_blend: 0,
            kind,
            tmpl: 0,
            clip_set: u8::from(item.computed.clip_set()),
            shaped: 0,
            mask_mode: item.computed.mask_mode & !crate::style::computed::MASK_MODE_UNSURE,
            vsupp: 0,
            held: 0,
            filt: 0,
            vall: if item.contents { VALL_THROUGH } else { 0 },
            filters: [0; 2],
            ctm: item.ctm,
            ctm_children: item.ctm_children,
            bbox: Rect::EMPTY,
            sbox: Rect::EMPTY,
            vbox: Rect::EMPTY,
        }
    }
}

impl Plain for Open {}

/// marker の型紙の根（C5）：属性を読んで表に積み、型紙を始め、箱の切り取りの節（持ち主は番兵。反エイリアスなし）を作り、
/// marker の要素の不透明度・clip-path・mask の群を中身の座標系で開く（marker の要素の transform は使わない：Chrome と同じ）。
fn marker_template(d: &Document<'_>, item: &WalkItem, out: &mut Out<'_>, budget: &Budget<'_>) -> Result<(), Error> {
    let base = Base {
        default_font: d.font_size,
        root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
        root_line: out.root.as_ref().map_or(item.computed.line_height, |r| r.line_height),
        viewport: item.viewport,
        doc: d.media_size,
        outermost: false,
        content_sized: false,
    };
    let at = u32::try_from(out.templates.len()).map_err(|_| too_big())?;
    let (rec, clip) = crate::tree::marker::marker_root(d, item, &base, at, budget)?;
    out.markers.push(rec)?;
    start_template(d, item, out, budget)?;
    if let Some(r) = clip {
        let node = box_node(out, &r, &item.computed)?;
        if let Some(t) = out.templates.get_mut(at as usize) {
            t.clip = node;
        }
    }
    // marker の要素の filter は marker の群が持つ（群を開くときに引く。まだ描かない型紙は marker の型紙に印。M4 の単位 C）。
    // mix-blend-mode・isolation は使わない（Chrome と同じ。C5 の 1 回目のレビュー）
    // overflow で切るかが決まらない marker（C6 の 1 回目のレビュー）
    if item.clip_unsure
        && let Some(t) = out.templates.get_mut(at as usize)
        && t.later == 0
        && let Some(code) = crate::tree::later_code(Later::Viewport)
    {
        t.later = code;
    }
    let mut it = WalkItem { ctm: Transform::IDENTITY, ctm_children: Transform::IDENTITY, ..*item };
    it.computed.blend = crate::style::computed::BLEND_NORMAL;
    it.computed.fx &= !crate::style::computed::FX_ISOLATE;
    open_group(d, &it, out, budget)
}

/// 親の開いた要素から受け継ぐ [`Open::vsupp`]（C6 の 1 回目のレビュー）。
fn inherited_vsupp(out: &Out<'_>) -> u8 {
    out.open.last().map_or(0, |p| p.vsupp)
}

/// 自分の clip-path・mask で表示の領域で切らない入れ子の svg・symbol の中の、効果を作る要素か切る svg なら、まだ描かないと断る（`item` の
/// 群は開いてある。図形・群・文字とその中の要素で同じ）。
fn refuse_unclipped(d: &Document<'_>, item: &WalkItem, out: &mut Out<'_>) -> Result<(), Error> {
    let inside = out.open.last().is_some_and(|o| o.node == item.node && o.vsupp != 0);
    if !(inside && (creates_fx(out, item.node) || item.clips)) {
        return Ok(());
    }
    let t = if in_template(item.mode) { out.open.last().and_then(|o| o.owner.checked_sub(1)) } else { None };
    let pos = d.xml.node(item.node).map_or(0, |x| x.pos);
    later_in(out.templates.as_mut_slice(), t, Later::Viewport, pos)
}

/// 要素 `node` の開いた要素が、効果を作る群（不透明度 < 1・混ぜ方・効く clip-path・mask・none でない filter（引けなくても。
/// Chrome は外の表示の領域で切る。M4 の単位 C の 1 回目のレビュー））を開いたか（C6 の 1 回目のレビュー）。
fn creates_fx(out: &Out<'_>, node: u32) -> bool {
    let Some(o) = out.open.last().filter(|o| o.node == node) else { return false };
    if o.filt & FILT_ON != 0 {
        return true;
    }
    let Some(g) = out.groups.get(o.group as usize) else { return false };
    g.opacity < 1.0
        || g.blend != crate::style::computed::BLEND_NORMAL
        || o.fx.iter().any(|&t| t != crate::xml::NONE && t != FX_DEAD)
        || o.shape != crate::xml::NONE
}

/// [`Open::style_blend`] の印：図形・群・文字の要素の混ぜ方・文字の中の要素（`tspan`・`a`）の混ぜ方。Chrome は、後ろの方を
/// isolation や clip-path の群の隔てに数えない（引けない mask・filter の群は隔てる）。
const BLEND_ANY: u8 = 1;
const BLEND_SPAN: u8 = 2;

/// [`Open::filt`] の印：none でない filter の値を使う（隔てる）・並びに blur()・drop-shadow() か、ただ 1 つの引けた url がある
/// （入れ子の svg・symbol の表示の領域で切らない）・図形か画像の中身が空（filter を描かない）・2 つ以上の並びに引けた url が
/// ある（生きた url の filter があれば表示の領域で切らない：領域が解けるかは外接矩形が決まる閉じるときに分かるので、切り取りを
/// 譲る形で開く。[`EFFECT_YIELDS`]。M4 の単位 E1d。ADR-210 (3)(d)）。
const FILT_ON: u8 = 1;
const FILT_MOVES: u8 = 2;
const FILT_EMPTY: u8 = 4;
const FILT_MAY_MOVE: u8 = 8;
/// [`Open::filt`] の印（filter でなく clip-path・mask の参照の印。[`Open`] の大きさを変えないように同じ欄に置く）：clip-path・
/// mask の参照を輪として切った（[`FX_DEAD`] のうち、参照先はあるもの。Chrome は戻る参照だけを切って残りをマスクの型の clip・
/// mask として掛け、層を残すので、絵の文脈の畳みは書かなかったのと同じに数えない。sumie は参照ごと切る（ADR-123 (7)）ので、
/// 残る層の左上は要素の外接矩形：Chrome は clip の箱・mask の領域との和（層のディザの位置の既知の差。ADR-210 (4)(j)）。E1d の
/// 4・6 回目のレビュー）。
const FILT_CUT_CLIP: u8 = 16;
const FILT_CUT_MASK: u8 = 32;
/// [`Open::filt`] の印：並びのすぐ後ろに中身の見える矩形の効果（[`EFFECT_VISIBLE`]）を置いた（M4 の単位 E2d）。
const FILT_VISIBLE: u8 = 64;

/// 図形・画像の中身が Chrome の言う空（大きさ 0 以下の rect・circle・ellipse、パスのデータのない・初めの命令の壊れた path、点のない
/// polyline・polygon、href のない・空の・外を指す image）：filter の群を中身がなくても残す規則から外す（Chrome は filter ごと描か
/// ない。入れ物・line・移動だけのパス・読めない画像は描く。M4 の単位 C の 2 回目のレビュー）。
fn mark_empty(out: &mut Out<'_>, node: u32) {
    if let Some(o) = out.open.as_mut_slice().last_mut()
        && o.node == node
    {
        o.filt |= FILT_EMPTY;
    }
}

/// 表示の領域で切る群の印（[`Open::shape`]。効果は群を開くときに作った。C6）。
const SHAPE_VIEWPORT: u32 = u32::MAX - 2;

/// 表示の領域の切り取りの効果のうち、要素自身の効果（1 つ前の群の clip・mask）が引ければ外すもの（[`Effect::own`]。描く段は
/// 読まない。C6 の 3 回目のレビュー）。
const EFFECT_YIELDS: u8 = 2;

/// 入れ子の svg・use の中の symbol の表示の領域で子を切る群を開く：表示の領域の矩形（要素のユーザー座標系。viewBox の前）を
/// 形の clip（和の型・反エイリアスの面積の被覆）で切る（Chrome と同じ。要素自身の opacity・clip-path・mask の群の内側。C6）。
fn open_viewport(
    d: &Document<'_>,
    item: &WalkItem,
    out: &mut Out<'_>,
    yields: bool,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let r = item.vrect;
    if out.bbox_only || r.is_empty() || ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) {
        return Ok(());
    }
    let owner = out.open.last().map_or(0, |o| o.owner);
    // 自分の効果に譲る切り取りは、自分の群のすぐあとの群（`resolve_effects` が 1 つ前の群の効果を見る）。そうでなければまだ描かない
    if yields {
        let own = out.open.last().filter(|o| o.node == item.node).map(|o| o.group);
        if own.and_then(|g| g.checked_add(1)) != u32::try_from(out.groups.len()).ok() {
            let position = d.xml.node(item.node).map(|x| u64::from(x.pos));
            return later_or_refuse(out, item, Later::Viewport, position);
        }
    }
    let (v0, c0) = (out.verbs.len(), out.coords.len());
    {
        let mut w = PathWriter::new(&mut out.verbs, &mut out.coords);
        geom::rect(&mut w, r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0, 0.0, 0.0)?;
    }
    let verbs = range_of(v0, out.verbs.len())?;
    let coords = range_of(c0, out.coords.len())?;
    let at = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
    out.nodes.push(PathNode {
        transform: Transform::IDENTITY,
        bounds: r,
        fill: [0.0, 0.0, 0.0, 1.0],
        stroke: [0.0; 4],
        stroke_width: 0.0,
        miter_limit: 4.0,
        dash_offset: 0.0,
        path_length: 0.0,
        font_size: item.computed.font_size,
        line_height: item.computed.line_height,
        viewport: [0.0; 2],
        verbs,
        coords,
        dashes: [0, 0],
        flags: HAS_FILL,
        cap: CAP_BUTT,
        join: JOIN_MITER,
        shape: 0,
        owner: OWNER_SHAPE,
        paints: [NO_PAINT; 2],
        marks: crate::tree::NO_MARKS,
        pad: 0,
        ctx_opacity: [0.0; 2],
    })?;
    let e = u32::try_from(out.effects.len()).map_err(|_| too_big())?;
    out.effects.push(Effect {
        template: at,
        kind: TEMPLATE_SHAPE,
        own: if yields { EFFECT_YIELDS } else { 0 },
        mode: 0,
        single: 0,
        transform: item.ctm,
        bbox: r,
        vp: [0.0; 2],
    })?;
    let gi = u32::try_from(out.groups.len()).map_err(|_| too_big())?;
    let first = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
    out.groups.push(Group {
        first,
        end: first,
        opacity: 1.0,
        transform: item.ctm_children,
        clip: e,
        mask: crate::xml::NONE,
        blend: crate::style::computed::BLEND_NORMAL,
        isolate: 0,
        fold: 0,
        sblend: 0,
        owner,
        filters: [0; 2],
    })?;
    let mut o = Open::new(item, gi, owner, 0);
    o.shape = SHAPE_VIEWPORT;
    o.vsupp = inherited_vsupp(out);
    out.open.push(o)?;
    if out.lit.need > 0 { lit::window(out, &r, &item.ctm, yields, budget) } else { Ok(()) }
}

/// marker の箱の切り取りの節（中身の座標系の矩形。持ち主は番兵。画素の中心で切る：反エイリアスなし。ADR-114 (7)）。
fn box_node(out: &mut Out<'_>, r: &Rect, c: &Computed) -> Result<u32, Error> {
    let (v0, c0) = (out.verbs.len(), out.coords.len());
    {
        let mut w = PathWriter::new(&mut out.verbs, &mut out.coords);
        geom::rect(&mut w, r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0, 0.0, 0.0)?;
    }
    let range = |a: usize, b: usize| -> Result<[u32; 2], Error> {
        Ok([u32::try_from(a).map_err(|_| too_big())?, u32::try_from(b.saturating_sub(a)).map_err(|_| too_big())?])
    };
    let verbs = range(v0, out.verbs.len())?;
    let coords = range(c0, out.coords.len())?;
    let at = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
    out.nodes.push(PathNode {
        transform: Transform::IDENTITY,
        bounds: *r,
        fill: [0.0, 0.0, 0.0, 1.0],
        stroke: [0.0; 4],
        stroke_width: 0.0,
        miter_limit: 4.0,
        dash_offset: 0.0,
        path_length: 0.0,
        font_size: c.font_size,
        line_height: c.line_height,
        viewport: [0.0; 2],
        verbs,
        coords,
        dashes: [0, 0],
        flags: HAS_FILL | CRISP,
        cap: CAP_BUTT,
        join: JOIN_MITER,
        shape: 0,
        owner: OWNER_SHAPE,
        paints: [NO_PAINT; 2],
        marks: crate::tree::NO_MARKS,
        pad: 0,
        ctx_opacity: [0.0; 2],
    })?;
    Ok(at)
}

/// 何も描かない節（塗りも線もない。中身のない filter の群の範囲を作る。M4 の単位 D2）。
fn placeholder_node(owner: u32, transform: Transform) -> PathNode {
    PathNode {
        transform,
        bounds: Rect::EMPTY,
        fill: [0.0; 4],
        stroke: [0.0; 4],
        stroke_width: 0.0,
        miter_limit: 4.0,
        dash_offset: 0.0,
        path_length: 0.0,
        font_size: 0.0,
        line_height: 0.0,
        viewport: [0.0; 2],
        verbs: [0, 0],
        coords: [0, 0],
        dashes: [0, 0],
        flags: 0,
        cap: CAP_BUTT,
        join: JOIN_MITER,
        shape: 0,
        owner,
        paints: [NO_PAINT; 2],
        marks: crate::tree::NO_MARKS,
        pad: 0,
        ctx_opacity: [0.0; 2],
    }
}

/// 層に描く群を開く（不透明度 < 1・混ぜ方・isolation: isolate・clip-path・mask。開いた要素を積む）。marker の型紙の根も、marker の
/// 要素の不透明度・clip-path・mask をこれで開く（C5）。
fn open_group(d: &Document<'_>, item: &WalkItem, out: &mut Out<'_>, budget: &Budget<'_>) -> Result<(), Error> {
    let owner = out.open.last().map_or(0, |o| o.owner);
    // 層に描く群（不透明度 < 1・混ぜ方・isolation: isolate・clip-path・mask。何も描かない文書は作らない。clipPath の中身
    // では不透明度・混ぜ方・隔てを使わない。ADR-114・ADR-117・ADR-123）
    let c = &item.computed;
    let (mut fx, cut) = effect_targets(d, item, budget)?;
    // 確かめずに受けた mask のまとめから来た mask-mode で mask の要素を指す要素はまだ描かない（Chrome はまとめごと捨てうるので
    // mode が違いうる。mask の要素を指さなければ mask はない。ADR-139・ADR-140）
    // clipPath の中身は群の mask を使わない（mode が絵に効かない。5 回目のレビュー）
    if c.mask_mode & crate::style::computed::MASK_MODE_UNSURE != 0
        && item.mode != MODE_CLIP
        && fx[1] != crate::xml::NONE
        && fx[1] != FX_DEAD
    {
        let position = d.xml.node(item.node).map(|x| u64::from(x.pos));
        later_or_refuse(out, item, Later::Mask, position)?;
    }
    let in_clip = item.mode == MODE_CLIP;
    // CSS の基本の形の clip-path（clipPath の中身と、箱を作らない要素では使わない。読めない形は visit が断る。ADR-130）
    let shape = if !in_clip && !item.contents && c.fx & FX_CLIP != 0 {
        let bufs = d.bufs();
        let base = Base {
            default_font: d.font_size,
            root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
            root_line: out.root.as_ref().map_or(c.line_height, |r| r.line_height),
            viewport: item.viewport,
            doc: d.media_size,
            outermost: false,
            content_sized: false,
        };
        crate::tree::shape::resolve_clip_shape(&bufs, c, &base, budget)?
    } else {
        None
    };
    if shape.is_some() {
        // url の参照はない（形の値）
        fx[0] = crate::xml::NONE;
    }
    // filter（clipPath の中身と、箱を作らない要素では使わない。none でない値は、効く filter が残らなくても隔てる：Chrome と
    // 同じ。M4 の単位 C）
    let filtered = !in_clip && !item.contents && !out.bbox_only && c.filter.set != 0;
    let (filters, moves) = if filtered { open_filters(d, item, owner, out, budget)? } else { ([0; 2], 0) };
    let isolate = !in_clip && (c.fx & crate::style::computed::FX_ISOLATE != 0 || filtered);
    let opacity = if in_clip { 1.0 } else { c.opacity };
    let blend = if in_clip { crate::style::computed::BLEND_NORMAL } else { c.blend };
    let has_fx = fx[0] != crate::xml::NONE || fx[1] != crate::xml::NONE || shape.is_some() || filters[1] > 0;
    let group =
        if !out.bbox_only && (has_fx || opacity < 1.0 || blend != crate::style::computed::BLEND_NORMAL || isolate) {
            let at = u32::try_from(out.groups.len()).map_err(|_| too_big())?;
            let first = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
            out.groups.push(Group {
                first,
                end: first,
                opacity,
                transform: item.ctm_children,
                clip: crate::xml::NONE,
                mask: crate::xml::NONE,
                blend,
                isolate: u8::from(isolate),
                fold: 0,
                sblend: 0,
                owner,
                filters,
            })?;
            at
        } else {
            crate::xml::NONE
        };
    let mut o = Open::new(item, group, owner, 0);
    o.vsupp = inherited_vsupp(out);
    o.self_blend = u8::from(blend != crate::style::computed::BLEND_NORMAL);
    o.shaped = u8::from(shape.is_some());
    o.filt = if filtered { FILT_ON | moves } else { 0 };
    if group != crate::xml::NONE && has_fx {
        o.fx = fx;
        o.filt |= cut;
        o.filters = filters;
        out.bbox_need = out.bbox_need.saturating_add(1);
        // 照明の中身の箱：中の図形と画像の箱を集める（M4 の単位 E2d）
        if moves & FILT_VISIBLE != 0 {
            out.lit.need = out.lit.need.saturating_add(1);
        }
        if let Some(rec) = shape {
            o.shape = u32::try_from(out.shapes.len()).map_err(|_| too_big())?;
            out.shapes.push(rec)?;
            // 線の箱を求める（形の clip の群が開いている間だけ。ADR-133）
            out.sbox_need = out.sbox_need.saturating_add(1);
        }
    }
    out.open.push(o)?;
    if out.lit.need > 0 {
        // 続けて描く図形のまとまりが分かれる効果（isolation と引けない clip-path だけなら分かれない）と、中のまとまりを 1 つの箱に
        // する層（引けない mask と filter も。isolation と clip-path は引けなくても、中に隔てられない混ぜ方の要素があるときだけ）
        let how = lit::Shown {
            root: moves & FILT_VISIBLE != 0,
            layer: (opacity as f32) < 1.0 || o.self_blend != 0 || (!in_clip && (filtered || c.mask_set())),
            maybe: d.refs.weights.blends
                && !in_clip
                && (c.clip_set() || c.fx & crate::style::computed::FX_ISOLATE != 0),
            split: (fx[0] != crate::xml::NONE && fx[0] != FX_DEAD) || o.shape != crate::xml::NONE,
        };
        lit::open_item(d, item, out, how, budget)?;
    }
    Ok(())
}

/// 箱を親へ伝えない要素（型紙の根と素通しの入れ物）を開く。中の図形は、外の照明の中身の箱に入らない（M4 の単位 E2d）。
fn open_apart(out: &mut Out<'_>, o: Open) -> Result<(), Error> {
    out.open.push(o)?;
    if out.lit.need > 0 { lit::apart(out) } else { Ok(()) }
}

/// 箱が原点の点か。
fn at_origin(b: &Rect) -> bool {
    [b.x0, b.y0, b.x1, b.y1].iter().all(|&x| x == 0.0)
}

/// 閉じた要素 `o` に外接矩形があるか（親の箱に足すか）。親 `p` に印を付ける。
///
/// Chrome は入れ物の箱を、きっかけになる子があるときだけ計算する：描く要素（形のないものも）・変形のある入れ物・箱が原点の点でないか、
/// 線か marker で広がる入れ物。きっかけのない入れ物（原点の点だけの入れ物しかないもの）は、箱がないとみる。計算するときは、箱のある子を
/// 全部足す（foreignObject と、逆にできない変形の要素は、木に入らないのできっかけに数えない。既知の差）。
fn pass_box(d: &Document<'_>, o: &Open, p: &mut Open) -> bool {
    // 表示の領域の切り取りの群と、箱を持たない要素は、中の様子をそのまま伝える
    if o.node == p.node || o.vall & VALL_THROUGH != 0 {
        p.vall |= o.vall & (VALL_BOXED | VALL_TOUCHED | VALL_WIDE);
        return o.vall & VALL_BOXED != 0;
    }
    let drawn = d.xml.node(o.node).is_some_and(|n| {
        n.ns == NS_SVG
            && matches!(
                n.local.of(d.input),
                b"rect" | b"circle" | b"ellipse" | b"line" | b"polyline" | b"polygon" | b"path" | b"image" | b"text"
            )
    });
    let boxed = o.vall & VALL_BOXED != 0 && (drawn || o.vall & VALL_TOUCHED != 0);
    if drawn || o.ctm_children != p.ctm_children || boxed && (!at_origin(&o.bbox) || o.vall & VALL_WIDE != 0) {
        p.vall |= VALL_TOUCHED;
    }
    if boxed {
        p.vall |= VALL_BOXED | o.vall & VALL_WIDE;
    }
    boxed
}

/// 開いた要素を 1 つ下ろす。群なら閉じる：中身のない群は消し、Chrome が畳む形（根の要素でなく、混ぜ方がなく、中身が塗りか
/// 線の片方だけの 1 つの節で、群の中身の座標系から節までに変形がなく（non-scaling-stroke の線でなく）、中に Chrome が層に
/// する群がない）なら不透明度を α に掛けて消す（ADR-114 (8)・ADR-119 (3)・ADR-120・ADR-121 (2)）。部分木に様式で混ぜ方の
/// 要素がない隔てだけの群も消す（ADR-121 (1)・ADR-122 (1)）。
fn close_open(d: &Document<'_>, out: &mut Out<'_>, budget: &Budget<'_>) -> Result<(), Error> {
    let depth = u32::try_from(out.open.len()).map_err(|_| too_big())?;
    let Some(mut o) = out.open.pop() else { return Ok(()) };
    // 照明の中身の箱（M4 の単位 E2d）
    let lit_box = if out.lit.need > 0 { lit::close(out, depth, &mut o, budget)? } else { None };
    budget.spend(cost::OP_STEP)?;
    // 効果（url の clip-path・mask と CSS の基本の形と filter。ADR-130・M4 の単位 C）
    let has_filter = o.filters[1] > 0;
    // 中身がなくても残す filter の群（中身の空の図形・画像のものは残さない。2 回目のレビュー）
    let held_filter = has_filter && o.filt & FILT_EMPTY == 0;
    let has_fx =
        o.fx[0] != crate::xml::NONE || o.fx[1] != crate::xml::NONE || o.shape != crate::xml::NONE || has_filter;
    // 外接矩形の要る数は、効果の群のときだけ足したので、そのときだけ引く（型紙の根の clip-path は数えない）
    // 表示の領域の切り取りの群は外接矩形を要らない（数えていない。C6 の 1 回目のレビュー）
    if has_fx && o.kind == 0 && o.shape != SHAPE_VIEWPORT {
        out.bbox_need = out.bbox_need.saturating_sub(1);
        if o.filt & FILT_VISIBLE != 0 {
            out.lit.need = out.lit.need.saturating_sub(1);
        }
    }
    if o.shape != crate::xml::NONE && o.shape != SHAPE_VIEWPORT {
        out.sbox_need = out.sbox_need.saturating_sub(1);
    }
    // 型紙の根：型紙を閉じる（clipPath の要素自身の clip-path は型紙の被覆に掛ける。mask の要素の mask は使わない：Chrome と
    // 同じ。ADR-114 (4)）
    if o.kind == OPEN_ROOT {
        let end = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
        let own = if o.fx[0] != crate::xml::NONE {
            let at = u32::try_from(out.effects.len()).map_err(|_| too_big())?;
            out.effects.push(Effect {
                template: o.fx[0],
                kind: TEMPLATE_CLIP,
                own: 1,
                mode: 0,
                single: 0,
                transform: Transform::IDENTITY,
                bbox: Rect::EMPTY,
                vp: [0.0; 2],
            })?;
            at
        } else {
            crate::xml::NONE
        };
        if let Some(t) = out.templates.get_mut(o.template as usize) {
            t.end = end;
            // marker の型紙の clip は箱の切り取りの節（marker の要素の clip-path は中の群が持つ。C5）
            if t.kind != crate::tree::TEMPLATE_MARKER {
                t.clip = own;
            }
            // feImage の参照先の型紙：見える矩形を型紙の座標系（参照先の親のユーザー座標系）へ写して書く（根の開いた要素の子の
            // 座標系は参照先の子の座標系。空の箱は 0 の矩形：何も通さない。写した箱が有限でなければ、見える矩形で切らない。
            // M4 の単位 E1c。ADR-209 (2)）
            if t.kind == crate::tree::TEMPLATE_IMAGE {
                out.vbox_need = out.vbox_need.saturating_sub(1);
                budget.spend(cost::OP_STEP.saturating_mul(8))?;
                let v = o.vbox.transformed(&o.ctm_children);
                let finite = [v.x0, v.y0, v.x1, v.y1].iter().all(|x| x.is_finite());
                let any = !o.vbox.is_empty();
                t.region = if any && finite && !v.is_empty() { [v.x0, v.y0, v.x1, v.y1] } else { [0.0; 4] };
                t.vis_all = u8::from(o.vall & VALL_MARKER != 0 || (any && !finite));
                t.rel = u8::from(o.vall & VALL_REL != 0);
            }
        }
        // 型紙の中の filter は、外の層の中身ではない（M4 の単位 E2c）
        if o.held != 0 {
            out.sole = [crate::xml::NONE, 0];
        }
        // 外の群の範囲に型紙が入った
        if let Some(p) = out.open.last_mut() {
            p.tmpl = 1;
        }
        return Ok(());
    }
    // 部分木に（様式で）混ぜ方の要素がある。隔ての群と根の層は、中身の有無に依らずこれで決める（Chrome と同じ。ADR-122 (1)）。
    // 文字の中の要素の混ぜ方で隔てるのは、mask か filter のある群だけ（引けなくても。引けない clip-path と isolation は隔てない）
    let spans = o.style_blend & BLEND_SPAN != 0 && (o.filt & FILT_ON != 0 || o.fx[1] != crate::xml::NONE);
    let style_blend = o.style_blend & BLEND_ANY != 0 || spans;
    let mut layered = false;
    let mut chrome_layer = false;
    // 外の群へ伝える中の層の様子（層にする群のとき。絵の文脈で 1 度目の畳みが消す群は [`INNER_FOLDED`]・[`INNER_GONE`]）
    let mut inner_up = INNER_LAYER;
    // 外の群へ伝える、文字の中の要素の混ぜ方の印（層になる群で止まる）
    let mut spans_up = o.style_blend & BLEND_SPAN;
    if o.group != crate::xml::NONE {
        let gi = o.group as usize;
        // 中身の節のない filter の群：何も描かない節を 1 つ置いて範囲を持たせる（中身のない群の範囲は空で、入れ子を表せない。
        // 外の群の範囲にも入る。M4 の単位 D2）
        if held_filter
            && o.nodes == 0
            && let Some(g) = out.groups.get(gi).copied()
        {
            let at = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
            out.nodes.push(placeholder_node(g.owner, g.transform))?;
            o.nodes = 1;
            o.last = at;
        }
        let end = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
        // 表に中の群が残っている
        let inner = out.groups.len() > gi.saturating_add(1);
        let Some(g) = out.groups.get_mut(gi) else { return Ok(()) };
        g.end = end;
        let g = *g;
        let blend = g.blend != crate::style::computed::BLEND_NORMAL;
        // 持ち主の同じ節の数（群の範囲に入った型紙の節は数えない。ADR-124）
        let count = o.nodes;
        // filter の群は中身の節がなくても残す（userSpaceOnUse の領域は空の群でも描く。ADR-198 (4)(b)。中身の空の図形・画像の
        // ものは除く：Chrome は描かない）。中にそれが残る群も残す（M4 の単位 C）
        let mut keep = count > 0 || held_filter || o.held != 0;
        // 根の svg の clip-path・mask・filter は、根の CSS の箱の座標系（viewBox の前。根の変形のあと）と箱を使う（Chrome と同じ。
        // 大きさを中身で決める文書は中身の座標系と外接矩形のまま。ADR-126）
        let root_css = o.node == 0 && !out.root_box.is_empty();
        let fx_bbox = if root_css { out.root_box } else { o.bbox };
        let fx_transform = if root_css { o.ctm } else { o.ctm_children };
        // filter の効果（開くときに積んだ。根の svg の filter も根の CSS の箱、入れ子の svg は中身の座標系と箱を使う。
        // 根と入れ子の svg の feOffset・feFlood（objectBoundingBox と userSpaceOnUse の領域）・ぼかしを Chrome と照らして画素まで
        // 同じか ±1。M4 の単位 C・D2a）に箱と変形を入れ、生きた filter（平らにする段の `alive` と同じ決め：CSS の型紙と、ただ
        // 1 つの url の filter と、並びが 2 つ以上なら領域が解ける url の filter）があるかを決める（群を畳むかを決める前に：
        // E1d の 2 回目のレビュー）
        let (mut live_url, mut live_filter) = (false, false);
        for k in o.filters[0]..o.filters[0].saturating_add(o.filters[1]) {
            budget.spend(cost::OP_STEP)?;
            if let Some(e) = out.effects.get_mut(k as usize) {
                e.transform = fx_transform;
                e.bbox = fx_bbox;
                if let Some(def) = out.fset.defs.get(e.template as usize) {
                    let url = def.kind == crate::tree::filter::FILTER_ELEMENT;
                    let live = !url
                        || e.single != 0
                        || crate::tree::filter::Units::new(e.bbox, e.vp, e.mode != 0).region(def).is_some();
                    live_filter |= live;
                    live_url |= url && live;
                }
            }
        }
        // 照明の中身の箱（M4 の単位 E2d。[`lit`]）。marker・filter か mask を掛けた子・有限でない箱
        // があるか、根の CSS の箱で描く根の svg か、feImage の参照先の中（箱を丸めずに集める）なら決められない（空のまま：計画は
        // 中身の箱を見ない）
        if o.filt & FILT_VISIBLE != 0 && !root_css && out.vbox_need == 0 && o.vall & (VALL_MARKER | VALL_LAYER) == 0 {
            let at = o.filters[0].saturating_add(o.filters[1]) as usize;
            for (k, v) in lit_box.map_or([Rect::EMPTY; 2], |b| b.bounds()).into_iter().enumerate() {
                if let Some(e) = out.effects.get_mut(at.saturating_add(k)) {
                    // 中身が何も描かなければ、決められないものと分けて面積 0 の箱
                    e.bbox = if v.is_empty() { Rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 } } else { v };
                }
            }
        }
        // pattern の中身と feImage の参照先の中身：Chrome 158 は、この 2 つの中身を絵として記録するときに「層・描く命令 1 つ・
        // 層を下ろす」の並びをもう 1 度畳む（描く木と同じ 1 度目の畳みのあとに）。効く filter の残らない filter の群の層は、
        // 不透明度 1 なら 1 度目に、1 未満なら 2 度目に畳まれる（描く木では層のまま）。filter のない群だけの入れ子は今の 1 度の
        // 畳みのまま（Chrome は 2 度畳む：申し送り）。E1d の 2 回目のレビュー。ADR-210 (3)(c)
        let picture = g
            .owner
            .checked_sub(1)
            .and_then(|k| out.templates.get(k as usize))
            .is_some_and(|t| t.kind == crate::tree::TEMPLATE_PATTERN || t.kind == crate::tree::TEMPLATE_IMAGE);
        // 並びの filter がみな飛ばされる、不透明度 1 の filter の群（`dead`。表示の領域の切り取りを持たない）：層を外すだけで、
        // 描く命令の α に触れない。clip-path・mask を書かなかったのと同じもの（`dead_plain`）だけが、1 度目に外したことを外へ
        // 伝える
        // 入れ子の svg・symbol の、譲る形で開いた表示の領域の切り取り（自分の群のすぐあとの群）が残るなら、層は外れない
        // （`resolve_effects` が自分の群の畳みを止める：切り取りを挟んだ並びを Chrome は畳まない）
        let own_viewport = o.filt & FILT_MAY_MOVE != 0
            && out
                .groups
                .get(gi.saturating_add(1))
                .and_then(|v| out.effects.get(v.clip as usize))
                .is_some_and(|e| e.kind == TEMPLATE_SHAPE && e.own == EFFECT_YIELDS);
        let dead = has_filter && !live_filter && !own_viewport && g.opacity >= 1.0;
        // 効く clip-path・mask・形の切り取りを持たない（`resolve_effects` が外す引けない url だけ）。参照先のない・種類の違う
        // url の clip-path は書かなかったのと同じ。同じ url の mask は、filter のない不透明度 < 1 の群では書かなかったのと
        // 同じ（不透明度の層と 1 つになる。不透明度 1 の群は素通しにする：ADR-125。Chrome は層を作る：ADR-210 (4)(j)）が、
        // filter の群では Chrome が層をもう 1 つ作る（飛ばすだけの filter の群 2 つと同じ絵）。輪として切った参照は、Chrome が
        // 戻る参照だけを切って残りをマスクの型の clip・mask として掛け、畳めない層を残す（sumie は参照ごと切る：前からの差の
        // 根は ADR-123 (7)）。どちらも、ここでは書かなかったのと同じに数えない（E1d の 4・5・6 回目のレビュー）
        let uncut = o.filt & (FILT_CUT_CLIP | FILT_CUT_MASK) == 0;
        let plain = uncut && o.fx.iter().all(|&t| t == crate::xml::NONE || t == FX_DEAD) && o.shape == crate::xml::NONE;
        let unmasked = uncut && o.fx[1] == crate::xml::NONE;
        let dead_plain = dead && plain && unmasked;
        // 2 度目に層を外せる filter の群（和の型の clip-path はあってよい：平らにする段が見る）
        let dead_second = dead && unmasked;
        // 中に層がないか、絵の文脈で中のただ 1 つの層を 1 度目の畳みが消した（2 度目に畳める形）：2 度目は、不透明度 1 の
        // 飛ばすだけの filter の群（層を外す）と、中が外した層のときの filter のない群（α を 8 ビットで掛ける）。不透明度が
        // 1 未満の飛ばすだけの filter の群は、中に層がないときだけ 2 度目に畳まれる（そのあとは外の群を畳まない）。中が α に
        // 畳んだ群のときの filter のない群は今のまま層にする（Chrome は 8 ビットで畳む：filter に関わらない前からの差。申し送り）
        // 2 度目は clip-path つきの群も畳める：Chrome は切り取りの内側で層を畳む（切り取りは残る。和の型の clip だけ・mask
        // なしかは平らにする段が見る。E1d の 3 回目のレビュー）。1 度目に畳んだ群が clip-path つきなら、外の群は畳まない
        // （切り取りを挟んだ並びを Chrome は畳まない：外へは層がある印のまま伝える）
        let foldable = match o.inner {
            0 => true,
            INNER_GONE => picture && uncut && (!has_filter || dead_second),
            INNER_FOLDED => picture && dead_second,
            _ => false,
        };
        // 1 度目の畳みが消す群（絵の文脈で外の群へ伝える）
        let mut gone = INNER_LAYER;
        // 根の要素の不透明度は Chrome がいつも層に描く（ADR-121 (2)）。filter の群は、並びの filter がみな飛ばされて不透明度が
        // 1 のときだけ平らにする段が畳む（効く filter は中身に掛けてから不透明度を掛けるので畳まない。M4 の単位 C・E1d。
        // ADR-210 (3)）
        if keep && !blend && foldable && count == 1 && o.node != 0 {
            // 塗りか線の片方だけの節で、群の中身の座標系から節までに変形がない：不透明度を α に掛ける（Chrome が「層・描く
            // 命令 1 つ・層を下ろす」の並びだけを畳むのと同じ形。隔てはあってもよい。non-scaling-stroke の線は Chrome が線の
            // 記録の中で変形を掛け直すので畳まない。ADR-114 (8)・ADR-119 (3)・ADR-120）。clip-path・mask・filter の群は、平らに
            // する段が和の型の clip だけ・効く filter なしと分かってから畳む（ADR-124・ADR-210 (3)）。marker を付けた節は畳まない
            // （marker も群の中で描く。ADR-156 (2)）
            if let Some(n) = out.nodes.get_mut(o.last as usize) {
                let fill = n.flags & HAS_FILL != 0;
                let stroke = n.flags & HAS_STROKE != 0;
                let non_scaling = stroke && n.flags & NON_SCALING != 0;
                let marked = n.marks != crate::tree::NO_MARKS;
                // 字形の並びは、重なる字が 1 つの節に入りうるので畳まない（畳むと重なりが濃くなる）
                let glyphs = n.shape == crate::tree::SHAPE_GLYPHS;
                if fill != stroke && !non_scaling && !marked && !glyphs && n.transform == g.transform {
                    if has_fx {
                        // 絵の文脈の 2 度目の、filter のない群（clip-path つき）：α を 8 ビットで掛ける（不透明度 1 なら層で
                        // ない：何もしない）
                        let second = o.inner != 0 && !has_filter;
                        // 引けない url の mask を持つ filter の群は、Chrome が層を 2 つ作る：2 度畳む絵の文脈でだけ層が
                        // なくなり、1 度だけ畳む文脈（描く木・mask・marker・use）では層が 1 つ残る。輪で切った参照を持つ
                        // filter の群は、Chrome が畳めない層を 1 つ残す：どの文脈でも畳まない（同じ要素の不透明度も層に
                        // 残す。層の左上は要素の外接矩形のまま：Chrome は clip の箱・mask の領域との和で、和が左上へ出る形は
                        // 層のディザの位置が違う。ADR-210 (4)(j)）
                        let twice = has_filter && !unmasked;
                        if (!second || g.opacity < 1.0)
                            && (!twice || (picture && uncut))
                            && let Some(x) = out.groups.get_mut(gi)
                        {
                            x.fold = if second { crate::tree::FOLD_SECOND } else { 1 };
                        }
                        if picture && o.inner == 0 {
                            if dead_plain {
                                gone = INNER_GONE;
                            } else if !has_filter && plain && g.opacity < 1.0 {
                                // 参照先のない・種類の違う url の clip-path・mask だけの群：平らにする段が filter のない群と
                                // 同じに畳む
                                gone = INNER_FOLDED;
                            }
                        }
                    } else if o.inner != 0 {
                        // 絵の文脈の 2 度目の畳み（中の層を外したあと）：α を 8 ビットで掛ける。グラデーションの塗りは木の
                        // 終わりに解くので、平らにする段が掛ける（不透明度 1 の群は層でない：何もしない）
                        if g.opacity < 1.0
                            && let Some(x) = out.groups.get_mut(gi)
                        {
                            x.fold = crate::tree::FOLD_SECOND;
                        }
                    } else {
                        if picture && g.opacity < 1.0 {
                            gone = INNER_FOLDED;
                        }
                        // marker の中身の文脈の塗りの不透明度にも掛ける（計画が付けた要素の色に掛ける。C5 の 1 回目のレビュー）
                        if fill {
                            n.fill[3] *= g.opacity;
                            n.ctx_opacity[0] *= g.opacity;
                        } else {
                            n.stroke[3] *= g.opacity;
                            n.ctx_opacity[1] *= g.opacity;
                        }
                        keep = false;
                    }
                }
            }
        }
        // 隔てだけ（不透明度 1・混ぜ方なし）で、部分木に混ぜ方の要素がなければ層にしない（中の群が残るなら、表から消さずに
        // 隔ての印を下ろす：計画が飛ばす。途中を消すと群の数の 2 乗の手間になる）
        // 範囲に型紙が入った群は表から消さず、層にしない印にする（型紙の群を消さない。ADR-124）
        let drop_group = |out: &mut Out<'_>| {
            if o.tmpl != 0 {
                if let Some(x) = out.groups.get_mut(gi) {
                    x.opacity = 1.0;
                    x.blend = crate::style::computed::BLEND_NORMAL;
                    x.isolate = 0;
                }
            } else {
                out.groups.truncate(gi);
            }
        };
        if keep && !blend && !has_fx && g.opacity >= 1.0 && !style_blend {
            keep = false;
            if inner {
                if let Some(x) = out.groups.get_mut(gi) {
                    x.isolate = 0;
                }
            } else {
                drop_group(out);
            }
        } else if !keep {
            drop_group(out);
            // 群を残さない filter（中身の空の図形・画像）の、開くときに積んだ効果を外す（図形・画像は中に効果を積まないので
            // 表の終わりにある。3 回目のレビュー）
            let seen = if o.filt & FILT_VISIBLE != 0 { 2 } else { 0 };
            let fx_end = o.filters[0].saturating_add(o.filters[1]).saturating_add(seen) as usize;
            if has_filter && fx_end == out.effects.len() {
                out.effects.truncate(o.filters[0] as usize);
            }
        }
        // Chrome が層にする群（中身があり、不透明度 < 1・混ぜ方・様式で混ぜ方を含む隔てのどれか。α に畳んだものも：Chrome は
        // 層を出してから畳む）。外の群は、これが中にあれば α に畳まない（ADR-120 (1)・ADR-121 (1)）
        // 引けない url の効果だけの群は、層にしない（外の群は α に畳める。部分木に様式で混ぜ方があれば隔ての層。Chrome と同じ。
        // ADR-125）
        let live_fx =
            o.fx.iter().any(|&t| t != crate::xml::NONE && t != FX_DEAD) || o.shape != crate::xml::NONE || has_filter;
        // 自分の効果に譲る表示の領域の切り取りの群は、外の群（自分の群）の α への畳みを止めない（切り取りが残れば
        // `resolve_effects` が自分の群の畳みを止める。C6 の 4 回目のレビュー）
        let yields =
            out.effects.get(g.clip as usize).is_some_and(|e| e.kind == TEMPLATE_SHAPE && e.own == EFFECT_YIELDS);
        let shown = count > 0 || held_filter || o.held != 0;
        let mixes = g.opacity < 1.0 || blend || ((g.isolate != 0 || has_fx) && style_blend);
        chrome_layer = shown && !yields && (live_fx || mixes);
        // 中身がただ 1 つの filter の要素の層：filter の要る範囲を切る印を付ける（M4 の単位 E2c）
        let masked = o.fx[1] != crate::xml::NONE && o.fx[1] != FX_DEAD;
        // 文字の中の要素の混ぜ方は、clip-path だけの群では止まらない
        if shown && (has_filter || masked || mixes) {
            spans_up = 0;
        }
        if keep && has_filter {
            let seen = o.filters[0].saturating_add(o.filters[1]);
            out.sole = [if o.filt & FILT_VISIBLE != 0 { seen } else { crate::xml::NONE }, o.nodes];
        }
        if keep
            && (has_filter || o.held != 0)
            && !masked
            && (g.opacity < 1.0 || blend)
            && out.sole[1] == o.nodes
            && let Some(e) = out.effects.get_mut(out.sole[0] as usize)
        {
            e.single = 1;
        }
        layered = keep;
        inner_up = gone;
        // clip-path・mask：要素の中身の座標系（入れ子の svg・symbol は x・y と viewBox のあと。Chrome と同じ）の外接矩形と
        // 変形で効果を積む（参照先はたどり終えてから型紙に引く。ADR-124）
        if keep && o.shape != crate::xml::NONE && o.shape != SHAPE_VIEWPORT {
            shape_clip(d, out, &o, gi, budget)?;
        }
        // 効果の群：部分木の様式の混ぜ方（引けない効果の隔てと、据える clip の群かを決める。ADR-125・ADR-131）
        // 表示の領域の切り取りは隔てない（Chrome は描くたびに切り、中の混ぜ方は外の地と混ぜる。C6）
        if keep
            && has_fx
            && let Some(x) = out.groups.get_mut(gi)
        {
            x.sblend = u8::from(style_blend && o.shape != SHAPE_VIEWPORT);
        }
        if keep && has_fx {
            // clip-path・mask の効果の箱と変形（filter の効果と同じ：根の svg は根の CSS の箱。ADR-126）
            let bbox = fx_bbox;
            let transform = fx_transform;
            // 入れ子の svg・symbol の表示の領域の切り取り（自分の群のすぐあとの群。譲る形で開いた）は、生きた url の filter が
            // あれば外す（Chrome と同じ：飛ばす filter だけなら切る。M4 の単位 E1d。ADR-210 (3)(d)）
            if live_url
                && o.filt & FILT_MAY_MOVE != 0
                && let Some(v) = out.groups.get(gi.saturating_add(1)).map(|v| v.clip)
                && let Some(ce) = out.effects.get_mut(v as usize)
                && ce.kind == TEMPLATE_SHAPE
                && ce.own == EFFECT_YIELDS
            {
                ce.template = crate::xml::NONE;
            }
            for (k, kind) in [(0usize, TEMPLATE_CLIP), (1, TEMPLATE_MASK)] {
                let target = o.fx.get(k).copied().unwrap_or(crate::xml::NONE);
                if target == crate::xml::NONE {
                    continue;
                }
                let at = u32::try_from(out.effects.len()).map_err(|_| too_big())?;
                let mode = if kind == TEMPLATE_MASK { o.mask_mode } else { 0 };
                out.effects.push(Effect {
                    template: target,
                    kind,
                    own: 0,
                    mode,
                    single: 0,
                    transform,
                    bbox,
                    vp: [0.0; 2],
                })?;
                if let Some(x) = out.groups.get_mut(gi) {
                    if kind == TEMPLATE_CLIP {
                        x.clip = at;
                    } else {
                        x.mask = at;
                    }
                    x.sblend = u8::from(style_blend);
                }
            }
        }
    }
    // 根の要素：部分木の混ぜ方の要素を根の要素の群が隔てなければ、根の層が要る
    if o.node == 0 {
        out.root_blend = style_blend && !layered;
    }
    if let Some(p) = out.open.last_mut() {
        // 外接矩形を親の子の座標系へ写して足す（型紙への道は伝えない。Chrome と同じく子の箱を写した和）。feImage の参照先の
        // 型紙の中は、見える矩形も同じに写して足す（M4 の単位 E1c）
        let boxes = out.bbox_need > 0 && o.kind == 0 && pass_box(d, &o, p) && !o.bbox.is_empty();
        let visible = out.vbox_need > 0 && !o.vbox.is_empty();
        if o.kind == 0 && (boxes || visible) {
            budget.spend(cost::OP_STEP.saturating_mul(8))?;
            let to = if p.ctm_children == o.ctm_children { None } else { Some(p.ctm_children.invert()) };
            let map = |b: Rect| match to {
                None => b,
                Some(inv) => inv.map_or(Rect::EMPTY, |inv| b.transformed(&inv.then(&o.ctm_children))),
            };
            if boxes {
                // 写した箱が有限でなければ足さない（NaN・±∞ を木に入れない。その子は、描いても画面に写せない大きさ）
                // 原点の点は、平行移動のない変形で写しても原点（画面への変形を通して写すと、丸めで 0 から外れて [`pass_box`] が見誤る）
                let (from, onto) = (&o.ctm_children, &p.ctm_children);
                let stays = at_origin(&o.bbox) && from.e == onto.e && from.f == onto.f && !matches!(to, Some(None));
                let b = if stays { o.bbox } else { map(o.bbox) };
                if b.all_finite() {
                    p.bbox = p.bbox.union(&b);
                }
                // 線の箱は、写したあとに面積のある（有限の）子の箱だけを足す（Chrome と同じ。塗りの箱は面積 0 も入れる。ADR-132）
                let s = map(o.sbox);
                if s.has_area() && s.all_finite() {
                    p.sbox = p.sbox.union(&s);
                }
            }
            if visible {
                // 写した箱が有限でなければ足せないので、型紙を見える矩形で切らない（1 回目のレビュー。変形が逆にできずに空に
                // なった箱は、描くものがないので足さないだけ）
                let v = map(o.vbox);
                if v.all_finite() {
                    p.vbox = visible_union(p.vbox, v);
                } else if !matches!(to, Some(None)) {
                    p.vall |= VALL_MARKER;
                }
            }
        }
        let to = p.ctm_children;
        if o.kind == 0
            && out.lit.need > 0
            && let Some(b) = lit_box
        {
            budget.spend(cost::OP_STEP.saturating_mul(8))?;
            lit::close_into_parent(out, &b, &o.ctm_children, &to)?;
        }
    }
    if let Some(p) = out.open.last_mut() {
        // marker を付けた図形・% の長さがあることを、型紙の根まで伝える（M4 の単位 E1c）
        if o.kind == 0 {
            p.vall |= o.vall & !VALL_BOX;
            if has_filter || (o.fx[1] != crate::xml::NONE && o.fx[1] != FX_DEAD) {
                p.vall |= VALL_LAYER;
            }
        }
        // Chrome が層にする群が中にあることを、外の群まで伝える（層でない要素は中の様子をそのまま。絵の文脈では、1 度目の
        // 畳みが消したただ 1 つの層かどうかも：2 つ目からは層がある印にする）
        let inner = if chrome_layer { inner_up } else { o.inner };
        if inner != 0 {
            p.inner = if p.inner == 0 { inner } else { INNER_LAYER };
        }
        // 中身の節がなくても残す群があることを、外の群まで伝える（M4 の単位 C）
        if (held_filter && layered) || o.held != 0 {
            // mask を掛けた中身は、外の層で切らない（M4 の単位 E2c）
            if o.fx[1] != crate::xml::NONE && o.fx[1] != FX_DEAD {
                out.sole = [crate::xml::NONE, 0];
            }
            p.held = 1;
        }
        // 持ち主の同じ節の数と最後の節、型紙が入ったことを外へ伝える
        if o.nodes > 0 {
            p.nodes = p.nodes.saturating_add(o.nodes);
            p.last = o.last;
        }
        if o.tmpl != 0 {
            p.tmpl = 1;
        }
        // 様式の混ぜ方：群を作った要素は自分の混ぜ方だけを、ほかの要素は部分木の印を伝える（表示の領域の切り取りの群は隔てない
        // ので部分木の印を伝える。C6）
        let up = if o.group != crate::xml::NONE && o.shape != SHAPE_VIEWPORT {
            o.self_blend
        } else {
            o.style_blend & BLEND_ANY
        };
        p.style_blend |= up | spans_up;
    }
    Ok(())
}

/// CSS の基本の形の clip-path（群 `gi`）：参照の箱（根の svg は根の CSS の箱）で形のパスを書き、clip の節（持ち主は
/// [`OWNER_SHAPE`]。描く並びは飛ばす）と効果を積む（ADR-130）。
fn shape_clip(d: &Document<'_>, out: &mut Out<'_>, o: &Open, gi: usize, budget: &Budget<'_>) -> Result<(), Error> {
    let Some(rec) = out.shapes.get(o.shape as usize).copied() else { return Ok(()) };
    let root_css = o.node == 0 && !out.root_box.is_empty();
    let rbox = if root_css {
        out.root_box
    } else {
        match rec.shape.reference {
            crate::values::shape::BOX_FILL => o.bbox,
            crate::values::shape::BOX_VIEW => {
                if rec.has_vp != 0 {
                    Rect { x0: 0.0, y0: 0.0, x1: rec.vp[0], y1: rec.vp[1] }
                } else {
                    Rect::EMPTY
                }
            }
            _ if o.sbox.is_empty() => o.bbox,
            _ => o.sbox,
        }
    };
    let bufs = d.bufs();
    let base = Base {
        default_font: d.font_size,
        root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
        root_line: out.root.as_ref().map_or(rec.line_height, |r| r.line_height),
        viewport: (rec.has_vp != 0).then_some((rec.vp[0], rec.vp[1])),
        doc: d.media_size,
        outermost: false,
        content_sized: false,
    };
    let (v0, c0) = (out.verbs.len(), out.coords.len());
    let node_t = {
        let mut w = PathWriter::new(&mut out.verbs, &mut out.coords);
        crate::tree::shape::write_clip_shape(&rec, bufs.of(rec.src), rbox, &base, &mut w, budget)?
    };
    let range = |a: usize, b: usize| -> Result<[u32; 2], Error> {
        Ok([u32::try_from(a).map_err(|_| too_big())?, u32::try_from(b.saturating_sub(a)).map_err(|_| too_big())?])
    };
    let verbs = range(v0, out.verbs.len())?;
    let coords = range(c0, out.coords.len())?;
    let path = PathRef {
        verbs: out.verbs.as_slice().get(v0..).unwrap_or(&[]),
        coords: out.coords.as_slice().get(c0..).unwrap_or(&[]),
    };
    let bounds = paid_bounds(path, &node_t, false, budget)?;
    let bounds =
        if [bounds.x0, bounds.y0, bounds.x1, bounds.y1].iter().all(|v| v.is_finite()) { bounds } else { Rect::EMPTY };
    let at = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
    out.nodes.push(PathNode {
        transform: node_t,
        bounds,
        fill: [0.0, 0.0, 0.0, 1.0],
        stroke: [0.0; 4],
        stroke_width: 0.0,
        miter_limit: 4.0,
        dash_offset: 0.0,
        path_length: 0.0,
        font_size: rec.font_size,
        line_height: rec.line_height,
        viewport: rec.vp,
        verbs,
        coords,
        dashes: [0, 0],
        flags: HAS_FILL | if rec.shape.evenodd != 0 { EVEN_ODD } else { 0 },
        cap: CAP_BUTT,
        join: JOIN_MITER,
        shape: 0,
        owner: OWNER_SHAPE,
        paints: [NO_PAINT; 2],
        marks: crate::tree::NO_MARKS,
        pad: 0,
        ctx_opacity: [0.0; 2],
    })?;
    let e = u32::try_from(out.effects.len()).map_err(|_| too_big())?;
    out.effects.push(Effect {
        template: at,
        kind: TEMPLATE_SHAPE,
        own: 0,
        mode: 0,
        single: 0,
        transform: if root_css { o.ctm } else { o.ctm_children },
        bbox: rbox,
        vp: [0.0; 2],
    })?;
    if let Some(g) = out.groups.get_mut(gi) {
        g.clip = e;
    }
    Ok(())
}

/// 引けない効果の印（clip-path・mask が none でないのに、参照先がない・種類が違う・輪で切った。型紙の番号に引くときに
/// 外れ、群は効果なしで隔てる：Chrome と同じ。C2a の 2 回目のレビュー）。
pub(crate) const FX_DEAD: u32 = u32::MAX - 1;

/// 要素の clip-path と mask の参照先（XML の節。none なら NONE、none でなく引けなければ [`FX_DEAD`]）と、参照先はあるのに
/// 輪として切ったものの印（[`FILT_CUT_CLIP`]・[`FILT_CUT_MASK`]）。参照先は要素の文脈
/// （影の木）の計算した値の url で引き、その参照の辺が輪として取り除かれていないかを見る（参照の辺は文脈の和なので、辺を
/// そのまま使うと別の文脈の値が効く。C2a の 2 回目のレビュー）。display: contents で箱を作らない要素は使わない（ADR-114 (8)）。
fn effect_targets(d: &Document<'_>, item: &WalkItem, budget: &Budget<'_>) -> Result<([u32; 2], u8), Error> {
    let budget = budget_ref(budget);
    let mut out = [crate::xml::NONE; 2];
    let mut cut = 0u8;
    if item.contents {
        return Ok((out, cut));
    }
    let c = &item.computed;
    let xml_nodes = d.xml.nodes.len();
    for (k, set, url, edge, want) in [
        (0usize, c.clip_set(), &c.clip_url, EDGE_CLIP, b"clipPath".as_slice()),
        (1, c.mask_set(), &c.mask_url, EDGE_MASK, b"mask"),
    ] {
        if !set {
            continue;
        }
        let target = url_target(d, url, budget)?.filter(|&t| {
            d.xml.node(t).is_some_and(|x| x.kind == KIND_ELEMENT && x.ns == NS_SVG && x.local.of(d.input) == want)
        });
        let mut live = false;
        if let Some(t) = target {
            // 要素から行き先へ（並びの節を通して）取り除かれていない辺があるか
            for e in d.refs.of(item.node) {
                budget.spend(cost::OP_STEP)?;
                if e.kind != edge || e.removed != 0 {
                    continue;
                }
                if (e.target as usize) < xml_nodes {
                    live = e.target == t;
                } else {
                    for le in d.refs.of(e.target) {
                        budget.spend(cost::OP_STEP)?;
                        if le.target == t && le.removed == 0 {
                            live = true;
                            break;
                        }
                    }
                }
                if live {
                    break;
                }
            }
        }
        if let Some(x) = out.get_mut(k) {
            *x = match target {
                Some(t) if live => t,
                _ => FX_DEAD,
            };
        }
        if target.is_some() && !live {
            cut |= if k == 0 { FILT_CUT_CLIP } else { FILT_CUT_MASK };
        }
    }
    Ok((out, cut))
}

/// 計算した値の url（`PAINT_URL` の [`CPaint`]）の参照先の要素（文書の中の `#id` だけ。なければ None）。
fn url_target(d: &Document<'_>, p: &CPaint, budget: &Budget<'_>) -> Result<Option<u32>, Error> {
    if p.kind != crate::style::computed::PAINT_URL {
        return Ok(None);
    }
    let bufs = d.bufs();
    href_target(d, bufs.of(p.src), p.href, p.escaped != 0, budget)
}

/// url の中身（置き場 `buf` の `href`。`escaped` なら escape を解く）の参照先の要素（文書の中の `#id` だけ。なければ None）。
fn href_target(
    d: &Document<'_>,
    buf: &[u8],
    href: Span,
    escaped: bool,
    budget: &Budget<'_>,
) -> Result<Option<u32>, Error> {
    let budget = budget_ref(budget);
    let mut scratch: MVec<'_, u8> = MVec::new(budget);
    if escaped {
        for ch in decode_string(buf, href, budget) {
            let (b, n) = crate::css::select::utf8_pub(ch?);
            scratch.append_slice(b.get(..n).unwrap_or(&[]))?;
        }
    } else {
        scratch.append_slice(href.of(buf))?;
    }
    let v = crate::doc::trim_ws(scratch.as_slice(), budget)?;
    let Some(id) = v.strip_prefix(b"#") else { return Ok(None) };
    d.ids.find(&d.xml, d.input, id, budget)
}

/// 要素の filter の並びを解き、filter の効果を積む（返すのは [`Out::effects`] の始めと数と、入れ子の svg・symbol の表示の領域で
/// 切るかの印：blur()・drop-shadow() か、ただ 1 つの引けた url があれば [`FILT_MOVES`]、2 つ以上の並びに引けた url があれば
/// [`FILT_MAY_MOVE`]。M4 の単位 C・E1d）。
///
/// - 並びが url ただ 1 つ：引ければ（文書の中の SVG の filter の要素で、要素から取り除いていない参照の辺がある）その filter
///   （プリミティブがなくても：透明に描く）、引けなければ filter なし
/// - ほか：引けない url と、プリミティブのない filter を飛ばす。CSS の関数の続きは 1 つの CSS の型紙（関数ごとに 1 つの
///   プリミティブ）にする。残りがなければ filter なし
///
/// 要素の filter の参照の辺を、文書と use の影の木の一方の文脈だけの輪として取り除いたなら、pattern・marker・feImage の参照先の
/// 中身なら型紙に印を付け、ほかは断る（M7 まで）。
#[inline(never)]
fn open_filters(
    d: &Document<'_>,
    item: &WalkItem,
    owner: u32,
    out: &mut Out<'_>,
    budget: &Budget<'_>,
) -> Result<([u32; 2], u8), Error> {
    use crate::values::filter::{FilterCx, FilterFn, filter_list};
    let budget = budget_ref(budget);
    let c = &item.computed;
    let decl = c.filter;
    let bufs = d.bufs();
    let buf = bufs.of(decl.src);
    let cx = FilterCx { attr: decl.origin == ORIGIN_ATTR, viewport: true };
    // 1 度目：並びの長さと url の数（読めない値は filter なし：カスケードが確かめたので来ない）
    let mut urls = 0usize;
    let Some(len) = filter_list(buf, decl.span, cx, MathAt::shape(true, false), budget, &mut |f| {
        if matches!(f, FilterFn::Url { .. }) {
            urls = urls.saturating_add(1);
        }
        Ok(())
    })?
    else {
        return Ok(([0; 2], 0));
    };
    let single = len == 1 && urls == 1;
    // 要素の filter の参照の辺（並びの節への辺。参照の段は要素から出る辺だけを取り除く）を輪として取り除いたなら `cut`：並びの
    // url をどれも引けないものにする（関数は残す。ADR-197 (2)：M4 の filter と feImage の輪は今の参照の段の切り方に従う。Chrome
    // は filter を掛け、feImage の中で輪を切る：M7）。辺の印は、値の辺を持つ要素でたどる段が見たもの（`CDecl::links`）：use の
    // 中身が use から受け継ぐ値（`inherit`）は、中身の要素の辺には現れない（1 回目のレビュー。中身の要素の辺だけを見ると、
    // 切った use の filter を中身が掛け、平らにする段が輪を回り続ける）
    // 節の辺は文書と use の影の木の文脈の並びの和：どれも取り除いたら切る。取り除いた並びと取り除いていない並びがあれば（一方の
    // 文脈だけの輪）、今の文脈の並びが分からないので、まだ描かない印にする（使えば断る。Chrome の輪の切り方にする M7 まで。
    // レビューの 1・2 回目）。断るのは木の終わりなので、引けた url も効果には積まない（輪のまま平らにする段へ渡さない）
    let cut = decl.links & LINK_LIVE == 0;
    let mixed = decl.links & LINK_CUT != 0;
    let base = Base {
        default_font: d.font_size,
        root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
        root_line: out.root.as_ref().map_or(c.line_height, |r| r.line_height),
        viewport: item.viewport,
        doc: d.media_size,
        outermost: false,
        content_sized: false,
    };
    let metric = Metric { font: decl.font_size, line: decl.line_height, vertical: decl.vertical, base: &base };
    let px = |v, unit| metric.unit_px(v, unit);
    let math_at = MathAt { px: &px, basis: None, numbers: false };
    let first = u32::try_from(out.effects.len()).map_err(|_| too_big())?;
    let (vp_known, vp) = item.viewport.map_or((0u8, [0.0; 2]), |(w, h)| (1, [w, h]));
    let effect = |template: u32| Effect {
        template,
        kind: TEMPLATE_FILTER,
        own: 0,
        mode: vp_known,
        single: u8::from(single),
        transform: Transform::IDENTITY,
        bbox: Rect::EMPTY,
        vp,
    };
    let mut css: Option<u32> = None;
    let mut later = false;
    // blur()・drop-shadow() か、ただ 1 つの引けた url がある（入れ子の svg・symbol の表示の領域で切らない）。2 つ以上の並びの
    // 引けた url は、領域が解けなければ飛ばすので、切るかは閉じるときに決まる（ADR-210 (3)(d)）
    let mut moves = 0u8;
    // 2 度目：並びを解いて効果を積む
    filter_list(buf, decl.span, cx, math_at, budget, &mut |f| {
        if let FilterFn::Url { href, escaped } = f {
            if cut {
                return Ok(());
            }
            let target = href_target(d, buf, href, escaped, budget)?.filter(|&t| {
                d.xml
                    .node(t)
                    .is_some_and(|x| x.kind == KIND_ELEMENT && x.ns == NS_SVG && x.local.of(d.input) == b"filter")
            });
            let Some(t) = target else { return Ok(()) };
            // 型紙は参照の辺（取り除いていないもの）の先の filter の要素だけ：ほかは引けない
            let Some(i) = out.fset.of_node(t, budget)? else { return Ok(()) };
            if !single && !out.fset.has_prims(i) {
                return Ok(());
            }
            // 領域の割合の混ざった計算を根の表示の領域で決めたので、違う表示の領域の中で使えばまだ描かない
            if mixed || out.fset.other_viewport(i, item.viewport) {
                later = true;
                return Ok(());
            }
            out.effects.push(effect(i))?;
            css = None;
            moves |= if single { FILT_MOVES } else { FILT_MAY_MOVE };
            return Ok(());
        }
        if matches!(f, FilterFn::Blur(_) | FilterFn::DropShadow { .. }) {
            moves |= FILT_MOVES;
        }
        let def = match css {
            Some(x) => x,
            None => {
                let x = crate::tree::filter::start_css(&mut out.fset, budget)?;
                out.effects.push(effect(x))?;
                css = Some(x);
                x
            }
        };
        crate::tree::filter::push_css(
            &mut out.fset,
            def,
            &f,
            c.color,
            (decl.font_size, decl.line_height),
            &base,
            budget,
        )?;
        Ok(())
    })?;
    let count = u32::try_from(out.effects.len()).map_err(|_| too_big())?.saturating_sub(first);
    // 照明のある filter 1 つだけの並び：中身の見える矩形の効果を並びのすぐ後ろに置く（箱は閉じるときに入れる。M4 の単位 E2d）
    let lit = |t: u32| out.fset.defs.get(t as usize).is_some_and(|x| x.reads & crate::tree::filter::HAS_LIGHT != 0);
    if single && count == 1 && d.refs.weights.lights && out.effects.get(first as usize).is_some_and(|e| lit(e.template))
    {
        for _ in 0..2 {
            out.effects.push(Effect { own: crate::tree::EFFECT_VISIBLE, single: 0, ..effect(crate::xml::NONE) })?;
        }
        moves |= FILT_VISIBLE;
    }
    // 今の文脈の並びが分からない filter（`mixed`）を使う（pattern・marker・feImage の参照先の中身なら型紙に印）
    if later {
        let pos = d.xml.node(item.node).map_or(0, |x| x.pos);
        later_in(out.templates.as_mut_slice(), owner.checked_sub(1), Later::Filter, pos)?;
    }
    Ok(([first, count], moves))
}

/// feImage の参照先を文書の位置で見たとき、型紙の場所を取る（型紙の表を節の昇順に保つ。中身はもう 1 度見る段で作る。M4 の
/// 単位 C2）。
fn reserve_image(
    item: &WalkItem,
    out: &mut Out<'_>,
    targets: &[u32],
    image_tmpl: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let i = lower_bound_try(budget, targets, |&x| Ok(x < item.node))?;
    let Some(slot) = image_tmpl.get_mut(i).filter(|_| targets.get(i) == Some(&item.node)) else { return Ok(()) };
    let at = u32::try_from(out.templates.len()).map_err(|_| too_big())?;
    *slot = at;
    let first = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
    out.templates.push(Template {
        node: item.node,
        first,
        end: first,
        clip: crate::xml::NONE,
        children: 0,
        kind: crate::tree::TEMPLATE_IMAGE,
        units_obb: 0,
        region_obb: 0,
        alpha: 0,
        each: 0,
        later: 0,
        ctx: 0,
        vis_all: 0,
        rel: 0,
        pad: [0; 3],
        ops: [0, 0],
        region: [0.0; 4],
        transform: Transform::IDENTITY,
        view: [0.0; 2],
    })
}

/// feImage の参照先をもう 1 度見る段：取った型紙の場所に中身を作り始める（参照先そのものを型紙の中で描く。型紙の座標系は参照先の
/// 文書の親のユーザー座標系。M4 の単位 C2）。
fn start_image(
    item: &WalkItem,
    out: &mut Out<'_>,
    targets: &[u32],
    image_tmpl: &[u32],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let i = lower_bound_try(budget, targets, |&x| Ok(x < item.node))?;
    // 文書の位置の訪ね（`reserve_image`）と同じ表を引くので必ずある（なければ参照先を描く木に描かないよう断る。1 回目のレビュー）
    let Some(&at) = image_tmpl.get(i).filter(|_| targets.get(i) == Some(&item.node)) else { return Err(too_big()) };
    let first = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
    let Some(t) = out.templates.get_mut(at as usize) else { return Err(too_big()) };
    t.first = first;
    t.end = first;
    // 参照先の最も近い表示の領域（% の長さの基準。有限で正のときだけ：中身に % の長さがあれば、filter の描く単位がこの矩形を
    // 部分領域へ写して描く。M4 の単位 E1c。ADR-209 (1)(e)）
    t.view = match item.viewport {
        Some((w, h)) if w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite() => [w, h],
        _ => [0.0; 2],
    };
    // 型紙の根の開いた要素（節は参照先：中身のあとの兄弟で下ろす）
    let mut o = Open::new(item, crate::xml::NONE, at.saturating_add(1), OPEN_ROOT);
    o.template = at;
    // 根が開いている間、中の図形と画像の見える矩形を集める（根を下ろすときに型紙に書く。M4 の単位 E1c）
    out.vbox_need = out.vbox_need.saturating_add(1);
    open_apart(out, o)
}

/// feImage のプリミティブに参照先の型紙の番号を引く（描かない参照先・型紙のないものは NONE で透明。M4 の単位 C2）。
fn link_images(
    fset: &mut crate::tree::filter::FilterSet<'_>,
    targets: &[u32],
    image_tmpl: &[u32],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    for p in fset.prims.as_mut_slice() {
        budget.spend(cost::OP_STEP)?;
        if p.href == crate::xml::NONE {
            continue;
        }
        let i = lower_bound_try(budget, targets, |&x| Ok(x < p.href))?;
        p.image = match image_tmpl.get(i) {
            Some(&t) if targets.get(i) == Some(&p.href) => t,
            _ => crate::xml::NONE,
        };
    }
    if targets.is_empty() {
        return Ok(());
    }
    // 型紙ごとに、要素を指す feImage（型紙を引けたもの）を後ろからつなぐ（平らにする段が使いごとに feImage の数だけ歩む。
    // M4 の単位 E1c）
    let prims = fset.prims.as_mut_slice();
    for d in fset.defs.as_mut_slice() {
        budget.spend(cost::OP_STEP)?;
        let mut next = crate::xml::NONE;
        for k in (0..d.prims[1]).rev() {
            budget.spend(cost::OP_STEP)?;
            let at = d.prims[0].saturating_add(k);
            let Some(p) = prims.get_mut(at as usize) else { continue };
            if p.kind == crate::tree::filter::P_IMAGE && p.image != crate::xml::NONE {
                p.next_image = next;
                next = at;
            }
        }
        d.first_image = next;
    }
    Ok(())
}

/// 型紙を始める（clipPath・mask の要素。単位・mask の領域・mask-type を読む。linearRGB は中身の要素ごとに色を直す。ADR-123・
/// ADR-125）。
fn start_template(d: &Document<'_>, item: &WalkItem, out: &mut Out<'_>, budget: &Budget<'_>) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let doc = &d.xml;
    let input = d.input;
    let Some(n) = doc.node(item.node) else { return Ok(()) };
    let kind = match item.content_root {
        MODE_CLIP => TEMPLATE_CLIP,
        MODE_PATTERN => crate::tree::TEMPLATE_PATTERN,
        MODE_MARKER => crate::tree::TEMPLATE_MARKER,
        _ => TEMPLATE_MASK,
    };
    let units = |name: &[u8], default_obb: bool| -> Result<bool, Error> {
        // 前後の空白は許さない（壊れた値で既定。Chrome と同じ。走査もしない。C5 の 3 回目のレビュー）
        Ok(match doc.attr(input, n, NS_NONE, name, budget)? {
            Some(b"objectBoundingBox") => true,
            Some(b"userSpaceOnUse") => false,
            _ => default_obb,
        })
    };
    let (units_obb, region_obb) = if kind == TEMPLATE_CLIP {
        (units(b"clipPathUnits", false)?, false)
    } else if kind == TEMPLATE_MASK {
        (units(b"maskContentUnits", false)?, units(b"maskUnits", true)?)
    } else {
        // pattern の単位は pattern の表（tree::pattern）が読む
        (false, false)
    };
    let mut region = [0.0f64; 4];
    if kind == TEMPLATE_MASK {
        let c = &item.computed;
        // objectBoundingBox の領域は箱に対する割合（% は 1 に対して）、userSpaceOnUse は mask のいる所の表示の領域で解く
        let base = Base {
            default_font: d.font_size,
            root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
            root_line: out.root.as_ref().map_or(c.line_height, |r| r.line_height),
            viewport: if region_obb { Some((1.0, 1.0)) } else { item.viewport },
            doc: d.media_size,
            outermost: false,
            content_sized: false,
        };
        let defaults = [
            (b"x".as_slice(), Axis::X, -0.1),
            (b"y", Axis::Y, -0.1),
            (b"width", Axis::X, 1.2),
            (b"height", Axis::Y, 1.2),
        ];
        for (slot, (name, axis, frac)) in region.iter_mut().zip(defaults) {
            let fallback = match base.viewport {
                Some((w, h)) => frac * if axis == Axis::X { w } else { h },
                None => 0.0,
            };
            *slot = match crate::doc::walk::attr_len(d, NodePlace::doc(item.node), name, c, &base, axis, budget)? {
                Some(Some(v)) => v,
                _ => fallback,
            };
        }
    }
    let alpha = kind == TEMPLATE_MASK && mask_type_alpha(d, item.node, budget)?;
    let at = u32::try_from(out.templates.len()).map_err(|_| too_big())?;
    out.templates.push(Template {
        node: item.node,
        first: u32::try_from(out.nodes.len()).map_err(|_| too_big())?,
        end: 0,
        clip: crate::xml::NONE,
        children: 0,
        kind,
        units_obb: u8::from(units_obb),
        region_obb: u8::from(region_obb),
        alpha: u8::from(alpha),
        each: 0,
        later: 0,
        ctx: 0,
        vis_all: 0,
        rel: 0,
        pad: [0; 3],
        ops: [0, 0],
        region,
        transform: if kind == TEMPLATE_CLIP && item.computed.transform.finite() {
            item.computed.transform
        } else {
            Transform::IDENTITY
        },
        view: [0.0; 2],
    })?;
    // clipPath 自身の CSS の形の clip-path はまだ描かない（C2b。黙って子ごとの型にしない）
    if kind == TEMPLATE_CLIP && item.computed.fx & FX_CLIP != 0 {
        return Err(Error::Unsupported(Unsupported {
            feature: Feature::NotYet(Later::Clip),
            position: Some(u64::from(n.pos)),
        }));
    }
    let mut o = Open::new(item, crate::xml::NONE, at.saturating_add(1), OPEN_ROOT);
    o.template = at;
    // clipPath の要素自身の clip-path（mask の要素の mask は使わない）
    if kind == TEMPLATE_CLIP {
        o.fx[0] = effect_targets(d, item, budget)?.0[0];
    }
    open_apart(out, o)
}

/// mask の要素の `mask-type` が alpha か（受け継がない。指定の値の言葉）。
fn mask_type_alpha(d: &Document<'_>, node: u32, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let Some(id) = lookup(b"mask-type", false) else { return Ok(false) };
    let bufs = d.bufs();
    for sp in d.styles.of(node) {
        budget.spend(cost::OP_STEP)?;
        if sp.prop != id || sp.wide != WIDE_NONE {
            continue;
        }
        return Values::new(bufs.of(sp.src), sp.value, budget).eat_ident(b"alpha");
    }
    Ok(false)
}

/// 効果の参照先（XML の節）を型紙の番号に引く（型紙は文書の順に作るので節の昇順）。引けない効果（参照先が型紙にならない
/// 所にある・種類が違う）は群と型紙から外す（参照がないのと同じ：Chrome と同じ。群が効果のためだけなら層にしない）。
fn resolve_effects(
    templates: &mut MVec<'_, Template>,
    effects: &mut MVec<'_, Effect>,
    groups: &mut MVec<'_, Group>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let ts = templates.as_slice();
    for e in effects.as_mut_slice() {
        budget.spend(cost::search(ts.len() as u64))?;
        // 形の clip の効果は節の番号を、filter の効果は filter の型紙の番号を持つ（型紙に引かない。ADR-130・M4 の単位 C）
        if e.kind == TEMPLATE_SHAPE || e.kind == TEMPLATE_FILTER {
            continue;
        }
        let at = lower_bound(ts, |t| t.node < e.template);
        e.template = match ts.get(at) {
            Some(t) if t.node == e.template && t.kind == e.kind => at as u32,
            _ => crate::xml::NONE,
        };
    }
    // 入れ子の svg・symbol の表示の領域の切り取りは、要素自身の clip-path・mask が引ければ外す（Chrome と同じ。C6 の 3 回目の
    // レビュー）
    // 切り取りが残れば、中に Chrome が層にする群があるので自分の群は α に畳まない（C6 の 4 回目のレビュー）
    for i in 0..groups.len() {
        budget.spend(cost::OP_STEP)?;
        let Some(g) = groups.get(i).copied() else { break };
        let yields = effects.get(g.clip as usize).is_some_and(|e| e.kind == TEMPLATE_SHAPE && e.own == EFFECT_YIELDS);
        let Some(j) = i.checked_sub(1).filter(|_| yields) else { continue };
        let es = effects.as_slice();
        let live = |x: u32| es.get(x as usize).is_some_and(|e| e.template != crate::xml::NONE);
        let own = groups.get(j).is_some_and(|o| live(o.clip) || live(o.mask));
        if own {
            if let Some(e) = effects.get_mut(g.clip as usize) {
                e.template = crate::xml::NONE;
            }
        } else if let Some(o) = groups.get_mut(j) {
            o.fold = 0;
        }
    }
    let es = effects.as_slice();
    let dead = |i: u32| i != crate::xml::NONE && es.get(i as usize).is_none_or(|e| e.template == crate::xml::NONE);
    // 引けない効果の群は、部分木に様式で混ぜ方があれば隔ての群にする（Chrome は none でない clip-path・mask の要素を隔てる。
    // 不透明度はそのまま。ADR-125）
    for g in groups.as_mut_slice() {
        budget.spend(cost::OP_STEP)?;
        let mut lost = false;
        if dead(g.clip) {
            g.clip = crate::xml::NONE;
            lost = true;
        }
        if dead(g.mask) {
            g.mask = crate::xml::NONE;
            lost = true;
        }
        if lost && g.sblend != 0 {
            g.isolate = 1;
        }
    }
    // clipPath 自身の clip-path が引けなければ子ごとの型（Chrome と同じ。ADR-125）。marker の型紙の clip は箱の切り取りの節
    // （効果でない。C5）
    for t in templates.as_mut_slice() {
        budget.spend(cost::OP_STEP)?;
        if t.kind != crate::tree::TEMPLATE_MARKER && dead(t.clip) {
            t.clip = crate::xml::NONE;
            t.each = 1;
        }
    }
    Ok(())
}

/// 作る途中の置き場。
struct Out<'b> {
    nodes: MVec<'b, PathNode>,
    groups: MVec<'b, Group>,
    /// 型紙と、群に掛ける clip・mask（効果の参照先はたどり終えるまで XML の節。ADR-123）
    templates: MVec<'b, Template>,
    effects: MVec<'b, Effect>,
    open: MVec<'b, Open>,
    verbs: MVec<'b, u8>,
    coords: MVec<'b, f64>,
    dashes: MVec<'b, Length>,
    /// CSS の `path("…")` の escape を解いた中身
    scratch: MVec<'b, u8>,
    /// `points` の点
    points: MVec<'b, Point>,
    /// 描く図形の外接矩形（根のユーザー単位）
    bbox: Rect,
    /// 根の要素の計算した値（破線の rem・rlh）
    root: Option<Computed>,
    /// CSS の基本の形の clip-path（要素ごと。閉じるときにパスを書く。ADR-130）
    shapes: MVec<'b, crate::tree::shape::ShapeRec>,
    /// 根の svg の CSS の箱（viewBox の前の座標系。大きさを中身で決める文書は空）
    root_box: Rect,
    /// 根の要素の群の外に、層に隔てられない混ぜ方の群がある（[`Tree::root_blend`]）
    root_blend: bool,
    /// 最後に閉じた filter の要素：中身の見える矩形の効果の番号（なければ NONE）と、中の節の数。層を閉じるとき、層の中の節の数が同じなら、
    /// ただ 1 つの中身（残る filter の要素はどれも節を 1 つ以上持つ。M4 の単位 E2c）
    sole: [u32; 2],
    /// 外接矩形の要る開いた要素の数（clip-path・mask の群。0 なら図形の外接矩形を求めない）
    bbox_need: u32,
    /// 線の箱の要る開いた要素の数（CSS の基本の形の clip-path の群。0 なら線の箱を求めない。ADR-133）
    sbox_need: u32,
    /// 見える矩形の要る開いた要素の数（feImage の参照先の型紙の根。0 なら見える矩形を求めない。M4 の単位 E1c）
    vbox_need: u32,
    /// 照明のある filter を掛けた要素（[`FILT_VISIBLE`]）の中身の箱の置き場（M4 の単位 E2d）
    lit: lit::Lit<'b>,
    /// 大きさを中身で決める文書で根の viewBox の幅か高さが 0（外接矩形だけを集め、何も描かない。ADR-78 (7)）
    bbox_only: bool,
    /// グラデーションの要素と stop と、木の終わりに解く塗り（C3）
    grads: MVec<'b, crate::tree::paint::GradRec>,
    /// pattern の要素（C4）
    pats: MVec<'b, crate::tree::pattern::PatRec>,
    gstops: MVec<'b, crate::tree::paint::GStop>,
    pending: MVec<'b, crate::tree::paint::Pending>,
    /// marker の要素（文書の順）と、節に付けた marker（参照先は XML の節。木の終わりに marker の番号に引く。C5）
    markers: MVec<'b, crate::tree::MarkerRec>,
    muses: MVec<'b, crate::tree::MarkerUse>,
    /// 読んだ画像と、画像の節の塗り（木の終わりに塗りの表へ足す。C7）
    images: crate::tree::image::Images<'b>,
    img_paints: MVec<'b, ImgPaint>,
    /// filter の型紙（filter の要素のものは木を作る段の初めに集め、CSS の関数のものは群を開くときに足す。M4 の単位 C）
    fset: crate::tree::filter::FilterSet<'b>,
    /// feImage の参照先への道（描かない入れ物の中）で見つけた、まだ描かない種類（[`crate::tree::later_code`]。0 はない）：
    /// 参照先の型紙のどれにも印を付ける（M4 の単位 C2 の 1 回目のレビュー）
    image_later: u8,
}

/// 画像の節の塗り（節の番号と塗り。C7）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ImgPaint {
    rec: PaintRec,
    node: u32,
    pad: u32,
}

impl Plain for ImgPaint {}

/// 宣言ごとに 1 度だけ読むものの鍵を数えて並べる（重なりを除く）。
fn collect_keys<'b>(d: &Document<'_>, budget: &'b Budget<'b>) -> Result<MVec<'b, DeclKey>, Error> {
    let doc = &d.xml;
    let input = d.input;
    let d_id = lookup(b"d", false);
    let dash_id = lookup(b"stroke-dasharray", false);
    let mut keys: MVec<'_, DeclKey> = MVec::with_capacity(budget, cap(d.refs.weights.raw_keys)?)?;
    for (i, n) in doc.nodes.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if n.kind != KIND_ELEMENT {
            continue;
        }
        for s in d.styles.of(i as u32) {
            budget.spend(cost::OP_STEP)?;
            if s.wide != WIDE_NONE {
                continue;
            }
            let p = Some(s.prop);
            if p == d_id {
                let kind = if s.origin == ORIGIN_ATTR { KEY_D_ATTR } else { KEY_D_CSS };
                keys.push(DeclKey::new(s.src, s.value, kind))?;
            } else if p == dash_id {
                keys.push(DeclKey::new(s.src, s.value, KEY_DASH))?;
            }
        }
        if n.ns == NS_SVG {
            let local = n.local.of(input);
            let kind = match local {
                b"polyline" => KEY_POLYLINE,
                b"polygon" => KEY_POLYGON,
                _ => continue,
            };
            if let Some(a) = doc.find_attr(input, n, NS_NONE, b"points", budget)? {
                let src = if a.flags & FLAG_IN_STORE != 0 { SRC_STORE } else { SRC_INPUT };
                keys.push(DeclKey::new(src, a.value, kind))?;
            }
        }
    }
    // use の中身の影の木の指定の値も（ADR-114 (8)。重みは影の木の宣言も数えている）
    for s in d.styles.shadow.specs.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if s.wide != WIDE_NONE {
            continue;
        }
        let p = Some(s.prop);
        if p == d_id {
            let kind = if s.origin == ORIGIN_ATTR { KEY_D_ATTR } else { KEY_D_CSS };
            keys.push(DeclKey::new(s.src, s.value, kind))?;
        } else if p == dash_id {
            keys.push(DeclKey::new(s.src, s.value, KEY_DASH))?;
        }
    }
    stable_sort(budget, keys.as_mut_slice(), |a, b| a.less(b))?;
    let mut keep = 0usize;
    for k in 0..keys.len() {
        budget.spend(cost::OP_STEP)?;
        let Some(x) = keys.get(k).copied() else { break };
        if keep > 0 && keys.get(keep.saturating_sub(1)).copied() == Some(x) {
            continue;
        }
        if let Some(y) = keys.get_mut(keep) {
            *y = x;
        }
        keep = keep.saturating_add(1);
    }
    keys.truncate(keep);
    Ok(keys)
}

/// 鍵の番号（ない鍵は None：数えた鍵の外の宣言。起こらない）。
fn find_key(keys: &[DeclKey], k: &DeclKey, budget: &Budget<'_>) -> Result<Option<usize>, Error> {
    let i = lower_bound_try(budget, keys, |x| Ok(x.less(k)))?;
    Ok(keys.get(i).filter(|x| *x == k).map(|_| i))
}

fn range_of(start: usize, end: usize) -> Result<[u32; 2], Error> {
    let s = u32::try_from(start).map_err(|_| too_big())?;
    let n = u32::try_from(end.saturating_sub(start)).map_err(|_| too_big())?;
    Ok([s, n])
}

fn too_big() -> Error {
    Error::limit(crate::error::Resource::Memory, u64::MAX, u64::from(u32::MAX), Stage::Build)
}

/// line の要素の幾何（端の点の属性）を置き場に書き、端の点の f32 の箱を返す（照明の中身の箱。M4 の単位 E2d）。[`visit`] の積み上げの
/// 枠を小さくするため分ける。
#[inline(never)]
fn line_shape(
    d: &Document<'_>,
    at: NodePlace,
    c: &Computed,
    base: &Base,
    out: &mut Out<'_>,
    budget: &Budget<'_>,
) -> Result<Option<[f32; 4]>, Error> {
    // 読めた長さが % か（feImage の参照先の型紙の印。[`visit`] の注）
    let mut pct = false;
    let mut get = |name: &[u8], axis: Axis| -> Result<f64, Error> {
        let (v, p) = attr_length(d, at, name, c, base, axis, budget)?;
        pct = pct || p;
        Ok(v.unwrap_or(0.0))
    };
    let p1 = Point::new(get(b"x1", Axis::X)?, get(b"y1", Axis::Y)?);
    let p2 = Point::new(get(b"x2", Axis::X)?, get(b"y2", Axis::Y)?);
    if pct
        && out.vbox_need > 0
        && let Some(o) = out.open.as_mut_slice().last_mut()
    {
        o.vall |= VALL_REL;
    }
    budget.spend(cost::OP_STEP)?;
    let mut pw = PathWriter::new(&mut out.verbs, &mut out.coords);
    geom::line(&mut pw, p1, p2)?;
    Ok(lit::line_box(p1, p2))
}

/// 描く木に入る要素を 1 つ見る（図形ならパスの節を作る）。
fn visit(
    d: &Document<'_>,
    item: &WalkItem,
    keys: &[DeclKey],
    slots: &mut MVec<'_, DeclSlot>,
    out: &mut Out<'_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let doc = &d.xml;
    let input = d.input;
    let Some(n) = doc.node(item.node) else { return Ok(()) };
    let c = &item.computed;
    // まだ描かない要素：pattern・marker の中身なら型紙に最初の種類の印を付けて描かずに続ける（使われたら木の終わりに断る。
    // 使われない中身では断らない：Chrome は描く。ADR-151・C5 の 1 回目のレビュー）。ほかはここで断る
    let pattern_t = if in_template(item.mode) { out.open.last().and_then(|o| o.owner.checked_sub(1)) } else { None };
    let mut not_yet = |l: Later| later_in(out.templates.as_mut_slice(), pattern_t, l, n.pos);
    // まだ描かない効果（ADR-89 (1)）。不透明度・混ぜ方・隔ては群にした（C1。ADR-117）
    // clip-path の形は群が描く（読めた形だけ。clipPath の中身は描かない。ADR-130）
    if c.fx & FX_CLIP != 0
        && !out.open.last().is_some_and(|o| o.node == item.node && o.shaped != 0)
        && !(item.mode == MODE_CLIP && c.visibility != VISIBLE && n.local.of(input) != b"use")
    {
        return not_yet(Later::Clip);
    }
    if c.fx & FX_MASK != 0 {
        return not_yet(Later::Mask);
    }
    if c.fx & FX_CSS_TRANSFORM != 0 {
        return not_yet(Later::CssTransform);
    }
    // CSS の箱のプロパティ（根の箱・outline）は描かずに警告する（読む段のカスケードが警告を出す。ADR-113 (2)）。rect の論理の
    // 大きさは width・height と同じ組でカスケードした（ADR-113 (1)）
    // 受け継がない参照（clip-path・mask・filter）の辺は値の並びの節へ張る：並びの節に参照先への辺があれば効く
    let xml_nodes = doc.nodes.len();
    let effective = |t: u32| (t as usize) < xml_nodes || !d.refs.of(t).is_empty();
    // use の中身の参照先と、display: contents の use の効く url の効果（1 clip-path・2 mask・4 filter。辺の並びに依らずに、
    // 辺を見終えてから決める）
    let mut use_target = crate::xml::NONE;
    let mut contents_fx = 0u8;
    for e in d.refs.of(item.node) {
        budget.spend(cost::OP_STEP)?;
        if e.kind == crate::doc::refs::EDGE_USE {
            use_target = e.target;
        }
        // display: contents で箱を作らない要素は、clip-path・mask・filter を使わない（ADR-114 (8)）。ただし use の url の
        // 効果は、中身が `inherit` で受け継ぎうる（参照の辺は文書の親から引くので中身に届かない）ので断る（単位 B の 3 回目の
        // レビュー。中身の inherit は単位 D で use から引く）
        if item.contents && matches!(e.kind, EDGE_CLIP | EDGE_MASK | EDGE_FILTER) {
            if n.ns == NS_SVG && n.local.of(input) == b"use" && effective(e.target) {
                contents_fx |= match e.kind {
                    EDGE_CLIP => 1,
                    EDGE_MASK => 2,
                    _ => 4,
                };
            }
            continue;
        }
        // marker は描く（C5。計算した値の url で引く）。filter は群を開くときに引いた（M4 の単位 C）
    }
    // display: contents の use の url の効果は、参照先（影の根の子）が `inherit` で受け継ぐときだけ効く（受け継がなければ
    // 効かない。中身の inherit は単位 D で use から引く。単位 B の 3〜5 回目のレビュー）
    if contents_fx != 0 {
        let bits = d.refs.inherit_bits.as_slice().get(use_target as usize).copied().unwrap_or(0) & contents_fx;
        if bits & 1 != 0 {
            return not_yet(Later::Clip);
        }
        if bits & 2 != 0 {
            return not_yet(Later::Mask);
        }
        if bits & 4 != 0 {
            return not_yet(Later::Filter);
        }
    }
    // 変形が解けない（外接矩形の要る transform-box・表示の領域の決まらない %）：黙って違う所に描かない（単位 3 のレビュー）。
    // transform-box が view-box でない図形は、あとで自分の外接矩形か線の箱で解く（入れ物は子孫の箱が要るのでまだ描かない。C6）
    let boxed_shape = n.ns == NS_SVG
        && matches!(n.local.of(input), b"rect" | b"circle" | b"ellipse" | b"line" | b"polyline" | b"polygon" | b"path")
        && c.box_vb != crate::style::computed::TBOX_VIEW;
    if !item.ctm_known && !boxed_shape {
        return not_yet(Later::TransformBox);
    }
    // overflow で切るかが決まらない入れ子の svg・symbol（C6 の 1 回目のレビュー）
    if item.clip_unsure {
        return not_yet(Later::Viewport);
    }
    if n.ns != NS_SVG {
        return Ok(());
    }
    let local = n.local.of(input);
    // feImage の参照先の型紙の中の % の長さの印（[`mark_relative`]）。先に読んだ破線の並びは下で使い回す
    let dash_read = mark_relative(d, item, local, keys, slots, out, budget)?;
    // 画像（C7。ADR-172）
    if local == b"image" {
        return visit_image(d, item, out, budget);
    }
    let base = Base {
        default_font: d.font_size,
        root_font: out.root.as_ref().map_or(d.font_size, |r| r.font_size),
        root_line: out.root.as_ref().map_or(c.line_height, |r| r.line_height),
        viewport: item.viewport,
        doc: d.media_size,
        outermost: false,
        content_sized: false,
    };
    let vp = item.viewport;
    let basis = |axis: Axis| -> Option<f64> {
        let (w, h) = vp?;
        Some(match axis {
            Axis::X => w,
            Axis::Y => h,
            Axis::Diag => crate::math::hypot(w, h) / core::f64::consts::SQRT_2,
        })
    };
    let g = &c.geo;
    let v0 = |k: usize, axis: Axis| g.used(k, basis(axis)).unwrap_or(0.0);
    let start_v = out.verbs.len();
    let start_c = out.coords.len();
    // 幾何：宣言ごとに読むもの（パスのデータと points）は置き場の範囲、図形は節ごとに書く
    let mut shared: Option<Ranges> = None;
    let mut decl: Option<DeclKey> = None;
    // line の端の点の f32 の箱（照明の中身の箱。M4 の単位 E2d）
    let mut line32: Option<[f32; 4]> = None;
    let mut shape = 0u8;
    // objectBoundingBox の pattern の f32 の箱（rect・circle・ellipse は形の値から。ほかは外接矩形から。ADR-154）
    let mut obb32: Option<[f32; 4]> = None;
    match local {
        b"path" => {
            if g.d_src == DASH_NONE {
                mark_empty(out, item.node);
                return Ok(());
            }
            let kind = if g.d_attr != 0 { KEY_D_ATTR } else { KEY_D_CSS };
            let key = DeclKey::new(g.d_src, g.d, kind);
            decl = Some(key);
            shared = geometry_slot(d, keys, slots, out, &key, budget)?;
        }
        b"polyline" | b"polygon" => {
            let Some(a) = doc.find_attr(input, n, NS_NONE, b"points", budget)? else {
                mark_empty(out, item.node);
                return Ok(());
            };
            let src = if a.flags & FLAG_IN_STORE != 0 { SRC_STORE } else { SRC_INPUT };
            let kind = if local == b"polygon" { KEY_POLYGON } else { KEY_POLYLINE };
            let key = DeclKey::new(src, a.value, kind);
            decl = Some(key);
            shared = geometry_slot(d, keys, slots, out, &key, budget)?;
        }
        b"rect" => {
            let (x, y) = (v0(G_X, Axis::X), v0(G_Y, Axis::Y));
            let (w, h) = (v0(G_WIDTH, Axis::X), v0(G_HEIGHT, Axis::Y));
            obb32 = Some([f32x(x), f32x(y), f32x(w), f32x(h)]);
            let rx = g.used(G_RX, basis(Axis::X));
            let ry = g.used(G_RY, basis(Axis::Y));
            // auto は他方の値、両方 auto なら 0。幅・高さの半分に切り詰める（SVG 2 §10.2）
            let (rx, ry) = match (rx, ry) {
                (None, None) => (0.0, 0.0),
                (Some(a), None) => (a, a),
                (None, Some(b)) => (b, b),
                (Some(a), Some(b)) => (a, b),
            };
            let rx = crate::math::min(rx, w / 2.0);
            let ry = crate::math::min(ry, h / 2.0);
            // Chrome が枠の描き方で描くのは rx と ry の両方が 0 の rect だけ（片方だけ 0 は角の丸みなしでもパスで描く。
            // 単位 1 の 8 回目・単位 3 の 6 回目のレビュー）
            shape = if rx <= 0.0 && ry <= 0.0 { crate::tree::SHAPE_RECT } else { crate::tree::SHAPE_ROUND };
            budget.spend(cost::OP_STEP)?;
            let mut pw = PathWriter::new(&mut out.verbs, &mut out.coords);
            geom::rect(&mut pw, x, y, w, h, rx, ry)?;
        }
        b"circle" => {
            let (cx, cy) = (v0(G_CX, Axis::X), v0(G_CY, Axis::Y));
            let r = v0(G_R, Axis::Diag);
            obb32 = Some(round_box(cx, cy, r, r));
            shape = crate::tree::SHAPE_ROUND;
            budget.spend(cost::OP_STEP)?;
            let mut pw = PathWriter::new(&mut out.verbs, &mut out.coords);
            geom::ellipse(&mut pw, cx, cy, r, r)?;
        }
        b"ellipse" => {
            let (cx, cy) = (v0(G_CX, Axis::X), v0(G_CY, Axis::Y));
            let rx = g.used(G_RX, basis(Axis::X));
            let ry = g.used(G_RY, basis(Axis::Y));
            let (rx, ry) = match (rx, ry) {
                (None, None) => (0.0, 0.0),
                (Some(a), None) => (a, a),
                (None, Some(b)) => (b, b),
                (Some(a), Some(b)) => (a, b),
            };
            obb32 = Some(round_box(cx, cy, rx, ry));
            shape = crate::tree::SHAPE_ROUND;
            budget.spend(cost::OP_STEP)?;
            let mut pw = PathWriter::new(&mut out.verbs, &mut out.coords);
            geom::ellipse(&mut pw, cx, cy, rx, ry)?;
        }
        b"line" => line32 = line_shape(d, NodePlace { root: item.shadow, node: item.node }, c, &base, out, budget)?,
        _ => return Ok(()),
    }
    let (verbs, coords) = match shared {
        Some(r) => r,
        None => (range_of(start_v, out.verbs.len())?, range_of(start_c, out.coords.len())?),
    };
    if verbs[1] == 0 {
        mark_empty(out, item.node);
        return Ok(());
    }
    if out.lit.need > 0 {
        lit::shape(d, keys, out, local, decl.as_ref(), obb32.or(line32), budget)?;
    }
    let need = [out.bbox_need, out.sbox_need, out.vbox_need];
    let path = PathRef {
        verbs: out
            .verbs
            .as_slice()
            .get(verbs[0] as usize..(verbs[0] as usize).saturating_add(verbs[1] as usize))
            .unwrap_or(&[]),
        coords: out
            .coords
            .as_slice()
            .get(coords[0] as usize..(coords[0] as usize).saturating_add(coords[1] as usize))
            .unwrap_or(&[]),
    };
    let geo = shape_geometry(
        d,
        path,
        item,
        local,
        out.root.as_ref(),
        &mut out.open,
        &mut out.groups,
        &mut out.lit,
        need,
        budget,
    )?;
    let Some((ctm, bounds, only_moves)) = geo else {
        return later_in(out.templates.as_mut_slice(), pattern_t, Later::TransformBox, n.pos);
    };
    if bounds.is_empty() || ![bounds.x0, bounds.y0, bounds.x1, bounds.y1].iter().all(|v| v.is_finite()) {
        // 移動だけのパスの線は何も描かないが、照明の中身の箱では描かれる図形に数える（Chrome と同じ。M4 の単位 E2d）
        let moved = out.lit.need > 0 && bounds.is_empty() && c.visibility == VISIBLE && !out.bbox_only;
        if moved && item.mode != MODE_CLIP && c.stroke_width > 0.0 {
            let paints = !matches!(paint(d, item, c.stroke, false, budget)?, Painted::None);
            lit::drawn(&mut out.lit, out.open.as_mut_slice(), &ctm, paints, budget)?;
        }
        return Ok(());
    }
    // 中身で決める文書の大きさは描く木の図形だけ（型紙の中身は入れない。移動だけのパスは入れない）
    if item.mode == MODE_MAIN && !only_moves {
        out.bbox = out.bbox.union(&bounds);
    }
    if c.visibility != VISIBLE || out.bbox_only {
        return Ok(());
    }
    // 塗りと線（use の中身の context-fill・context-stroke は use の塗り）
    // 塗らない line の塗りと、太さ 0 の線の塗りは解かない（グラデーションを指していても NotYet にしない。Chrome は描く。
    // 単位 3 の 3 回目のレビュー）
    // clipPath の中身は形だけ（塗り・線・不透明度を見ない。clip-rule で塗る。ADR-123）
    let in_clip = item.mode == MODE_CLIP;
    let mut fill = if local == b"line" {
        Painted::None
    } else if in_clip {
        Painted::Color(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })
    } else {
        paint(d, item, c.fill, true, budget)?
    };
    let mut stroke =
        if c.stroke_width > 0.0 && !in_clip { paint(d, item, c.stroke, false, budget)? } else { Painted::None };
    // marker（付ける図形の marker-start・mid・end。clipPath・marker の中身では付けない。visibility: hidden の要素は上で返した：
    // Chrome は描かない）と、marker の中身の文脈の塗り（付けた要素の色だけ。fill-opacity・stroke-opacity は掛けない。C5）
    let (mark_targets, mark_ctx) = marker_targets(d, item, local, in_clip, &fill, &stroke, budget)?;
    let marked = mark_ctx.is_some();
    // marker は線を描かなくても線の太さを使う
    if marked && !in_clip && c.unfit_width(&base) {
        return later_in(out.templates.as_mut_slice(), pattern_t, Later::TransformBox, n.pos);
    }
    // feImage の参照先の型紙の中の marker を付けた図形：型紙を見える矩形で切らない（Chrome は marker も見える矩形に入れる。
    // M4 の単位 E1c）
    if marked
        && (out.vbox_need > 0 || out.lit.need > 0)
        && let Some(o) = out.open.as_mut_slice().last_mut()
    {
        o.vall |= VALL_MARKER;
    }
    // marker は、図形の箱を広げる（[`pass_box`]）：命令が、終わりの marker は 1 つ、始めは 2 つ、中間は 3 つからあるとき（命令の数だけで
    // 見る。隠れた図形のもの・中身のないもの・線の太さ 0 で大きさ 0 になるものは見分けない。既知の差）
    if mark_targets.iter().zip([2, 3, 1]).any(|(&t, least)| t != crate::xml::NONE && verbs[1] >= least)
        && let Some(o) = out.open.as_mut_slice().last_mut()
    {
        o.vall |= VALL_WIDE;
    }
    if only_moves && !marked {
        return Ok(());
    }
    // 移動だけのパスは塗りも線も描かない（文脈の塗りは上で取った）
    if only_moves {
        fill = Painted::None;
        stroke = Painted::None;
    }
    let NodePaints { fill, stroke, marks: later, ctx_opacity, ctx_bits, grads } = node_paints(d, item, fill, stroke)?;
    // line の塗りは描かないが、照明の中身の箱では描かれる図形に数える（Chrome と同じ。塗りを解く手間は、見積もりの塗りの分の余り：
    // 上で解いていない。M4 の単位 E2d）
    if out.lit.need > 0 {
        let flat = local == b"line" && !in_clip && !matches!(paint(d, item, c.fill, true, budget)?, Painted::None);
        let paints = fill.is_some() || stroke.is_some() || flat;
        lit::drawn(&mut out.lit, out.open.as_mut_slice(), &ctm, paints, budget)?;
    }
    // marker だけの節（塗りも線もない）も作る（頂点を求める）
    if fill.is_none() && stroke.is_none() && !marked {
        return Ok(());
    }
    // グラデーションの objectBoundingBox の箱（節の座標の外接矩形）
    let grad_bbox = if grads.iter().any(Option::is_some) {
        paid_bounds(path, &Transform::IDENTITY, true, budget)?
    } else {
        Rect::EMPTY
    };
    let mut flags = line_flags(item, fill.is_some(), stroke.is_some());
    let (dashes, dash_offset) =
        if stroke.is_some() { used_dash(d, item, keys, slots, out, &base, dash_read, budget)? } else { ([0, 0], 0.0) };
    // pathLength（負か読めなければ無いもの。0 は倍が無限で破線が実線になる：SVG 2・Chrome。ADR-95 (2)）
    let path_length = match doc.attr(input, n, NS_NONE, b"pathLength", budget)? {
        Some(v) => {
            let mut vals = Values::new(v, Span::new(0, v.len()), budget);
            match vals.number()? {
                Some(x) if x >= 0.0 && x.is_finite() && vals.at_end()? => x,
                _ => -1.0,
            }
        }
        None => -1.0,
    };
    if path_length == 0.0 {
        flags |= PATH_LENGTH_ZERO;
    }
    let path_length = if path_length > 0.0 { path_length } else { 0.0 };
    // グラデーションの塗り：節の座標の箱（objectBoundingBox）と、木の終わりに解く印
    if grads.iter().any(Option::is_some) {
        let bbox = grad_bbox;
        let box32 = obb32.unwrap_or_else(|| {
            let (x0, y0) = (f32x(bbox.x0), f32x(bbox.y0));
            [x0, y0, f32x(bbox.x1) - x0, f32x(bbox.y1) - y0]
        });
        pend_paints(out, &grads, bbox, box32)?;
    }
    let (w, h) = vp.unwrap_or((0.0, 0.0));
    out.nodes.push(PathNode {
        transform: ctm,
        bounds,
        fill: fill.unwrap_or([0.0; 4]),
        stroke: stroke.unwrap_or([0.0; 4]),
        stroke_width: c.stroke_width,
        miter_limit: c.line.miter_limit,
        dash_offset,
        path_length,
        font_size: c.font_size,
        line_height: c.line_height,
        viewport: [w, h],
        verbs,
        coords,
        dashes,
        flags,
        cap: cap_of(c.line.cap),
        join: join_of(c.line.join),
        shape,
        owner: out.open.last().map_or(0, |o| o.owner),
        paints: later,
        marks: crate::tree::NO_MARKS,
        pad: if c.line.dash_vertical != 0 { crate::tree::DASH_VERTICAL } else { 0 },
        ctx_opacity,
    })?;
    attach_marks(out, ctx_bits, mark_targets, mark_ctx.as_ref(), c)?;
    // 群の節の数（持ち主の同じ節だけ。ADR-124）
    let at = u32::try_from(out.nodes.len().saturating_sub(1)).map_err(|_| too_big())?;
    if let Some(o) = out.open.last_mut() {
        o.nodes = o.nodes.saturating_add(1);
        o.last = at;
    }
    Ok(())
}

/// 節の塗りと線（[`node_paints`]）。
struct NodePaints {
    /// 色（α は塗りの不透明度を掛けたもの。グラデーションなどは α だけ）。描かなければ None
    fill: Option<[f64; 4]>,
    stroke: Option<[f64; 4]>,
    /// まだ描かない塗り・文脈の塗りの印（[`PathNode::paints`]）
    marks: [u32; 2],
    ctx_opacity: [f64; 2],
    /// 使った文脈の塗り（型紙に付ける印。[`attach_marks`]）
    ctx_bits: u8,
    /// 木の終わりに解く塗り（参照先・代わりの色・不透明度。[`pend_paints`]）
    grads: PaintRefs,
}

/// 塗りと線の、木の終わりに解く参照先（節・代わりの色・不透明度）。
type PaintRefs = [Option<(u32, Option<Color>, f64)>; 2];

/// 使う塗りと線を、節に書く色と印にする（塗らない line の塗りと太さ 0 の線は、None で渡す）。
fn node_paints(d: &Document<'_>, item: &WalkItem, fill: Painted, stroke: Painted) -> Result<NodePaints, Error> {
    let c = &item.computed;
    let in_clip = item.mode == MODE_CLIP;
    // marker の中身の文脈の塗りの印（型紙に使う印を、節を積むときに付ける）
    let mut ctx_paint = [NO_PAINT; 2];
    let mut ctx_bits = 0u8;
    let mut ctx_mark = |cs: u8| {
        ctx_bits |= 1u8.checked_shl(u32::from(cs)).unwrap_or(0);
        if cs == 0 { crate::tree::CTX_FILL } else { crate::tree::CTX_STROKE }
    };
    // mask の中身は、color-interpolation が linearRGB の要素の色を 8 ビットの linearRGB に直してから描く（要素ごとの計算した
    // 値。mask の要素の値は受け継ぎで効く。Chrome と同じ。C2a の 2 回目のレビュー）
    let linear = item.mode == MODE_MASK && c.line.interp_linear != 0;
    let tone = |col: Color| if linear { col.to_linear() } else { col };
    // グラデーションの塗りは木の終わりに解く（節の α は塗りの不透明度。linearRGB の mask の中身はまだ描かない。C3）
    let mut grads: [Option<(u32, Option<Color>, f64)>; 2] = [None, None];
    // まだ描かない塗りは、使われたら断る印にする（描く木から使われる節だけを木の終わりに見る。ADR-150）
    let mut later = [NO_PAINT; 2];
    let fill = match fill {
        Painted::NotYet(l) => {
            later[0] = later_or(l)?;
            Some([0.0, 0.0, 0.0, c.fill_opacity])
        }
        Painted::Gradient(t, _) if linear => {
            later[0] = later_or(server_later(d, t))?;
            Some([0.0, 0.0, 0.0, c.fill_opacity])
        }
        Painted::Gradient(t, fb) => {
            grads[0] = Some((t, fb, c.fill_opacity));
            Some([0.0, 0.0, 0.0, c.fill_opacity])
        }
        Painted::Color(col) => Some(with_opacity(tone(col), if in_clip { 1.0 } else { c.fill_opacity })),
        Painted::Context(cs) => {
            ctx_paint[0] = ctx_mark(cs);
            Some(with_opacity(c.color, c.fill_opacity))
        }
        Painted::None => None,
    };
    let stroke = match stroke {
        Painted::NotYet(l) if c.stroke_width > 0.0 => {
            later[1] = later_or(l)?;
            Some([0.0, 0.0, 0.0, c.stroke_opacity])
        }
        Painted::Gradient(t, _) if linear && c.stroke_width > 0.0 => {
            later[1] = later_or(server_later(d, t))?;
            Some([0.0, 0.0, 0.0, c.stroke_opacity])
        }
        Painted::Gradient(t, fb) if c.stroke_width > 0.0 => {
            grads[1] = Some((t, fb, c.stroke_opacity));
            Some([0.0, 0.0, 0.0, c.stroke_opacity])
        }
        Painted::Color(col) if c.stroke_width > 0.0 => Some(with_opacity(tone(col), c.stroke_opacity)),
        Painted::Context(cs) if c.stroke_width > 0.0 => {
            ctx_paint[1] = ctx_mark(cs);
            Some(with_opacity(c.color, c.stroke_opacity))
        }
        _ => None,
    };
    for (p, cp) in later.iter_mut().zip(ctx_paint) {
        if cp != NO_PAINT {
            *p = cp;
        }
    }
    let ctx_opacity = [
        if ctx_paint[0] != NO_PAINT { c.fill_opacity } else { 0.0 },
        if ctx_paint[1] != NO_PAINT { c.stroke_opacity } else { 0.0 },
    ];
    Ok(NodePaints { fill, stroke, marks: later, ctx_opacity, ctx_bits, grads })
}

/// 節の印（塗りと線があるか・塗りの規則・描く順・縁・線の太さの座標系・表示の領域）。
fn line_flags(item: &WalkItem, fill: bool, stroke: bool) -> u8 {
    let l = &item.computed.line;
    let mut flags = 0u8;
    if fill {
        flags |= HAS_FILL;
    }
    if stroke {
        flags |= HAS_STROKE;
    }
    if (if item.mode == MODE_CLIP { l.clip_rule } else { l.fill_rule }) == 1 {
        flags |= EVEN_ODD;
    }
    if l.stroke_first != 0 {
        flags |= STROKE_FIRST;
    }
    if l.crisp != 0 {
        flags |= CRISP;
    }
    // pattern の中身の非スケーリングの線は、使われる型紙だけを木の終わりに見て断る（ADR-149・ADR-150）
    if l.non_scaling != 0 {
        flags |= NON_SCALING;
    }
    if item.viewport.is_some() {
        flags |= HAS_VP;
    }
    flags
}

/// 線の破線の並び（先に読んでいれば `read`）と位相。位相は要素の文脈で解く。線の太さか、破線の位相が、書いた要素と基準の違うこの
/// 要素では解けない計算なら断る（使われるか分からない型紙の中では、型紙に印を付ける）。
#[inline(never)]
#[allow(clippy::too_many_arguments, reason = "宣言の鍵と置き場を分けて渡す")]
fn used_dash(
    d: &Document<'_>,
    item: &WalkItem,
    keys: &[DeclKey],
    slots: &mut MVec<'_, DeclSlot>,
    out: &mut Out<'_>,
    base: &Base,
    read: Option<[u32; 2]>,
    budget: &Budget<'_>,
) -> Result<([u32; 2], f64), Error> {
    let c = &item.computed;
    let l = &c.line;
    let unfit_line = |out: &mut Out<'_>, lost: bool| -> Result<(), Error> {
        if !lost {
            return Ok(());
        }
        let template = if in_template(item.mode) { out.open.last().and_then(|o| o.owner.checked_sub(1)) } else { None };
        let pos = d.xml.node(item.node).map_or(0, |n| n.pos);
        later_in(out.templates.as_mut_slice(), template, Later::TransformBox, pos)
    };
    unfit_line(out, c.unfit_width(base))?;
    if l.dash_src == DASH_NONE {
        return Ok(([0, 0], 0.0));
    }
    let dashes = match read {
        Some(r) => r,
        None => dash_slot(d, keys, slots, out, &DeclKey::new(l.dash_src, l.dash, KEY_DASH), budget)?.0,
    };
    let dashes = if dashes == DASH_MATH { element_dashes(d, c, base, out, budget)? } else { dashes };
    unfit_line(out, dashes[1] != 0 && c.unfit_offset(base))?;
    Ok((dashes, resolve(l.dash_offset, c.font_size, c.line_height, base, Axis::Diag).unwrap_or(0.0)))
}

/// [`dash_slot`] の答え：数学の関数があるので、要素の文脈で計算して、要素ごとに並べる（[`element_dashes`]）。
const DASH_MATH: [u32; 2] = [u32::MAX, 0];

/// 数学の関数のある破線の並びを、線を描く要素の文脈で px にして置き場に足す（解けない長さがあれば実線）。
#[inline(never)]
fn element_dashes(
    d: &Document<'_>,
    c: &Computed,
    base: &Base,
    out: &mut Out<'_>,
    budget: &Budget<'_>,
) -> Result<[u32; 2], Error> {
    let l = &c.line;
    let metric = Metric { font: c.font_size, line: c.line_height, vertical: l.dash_vertical, base };
    let unit_px = |v, unit| metric.unit_px(v, unit);
    let math_at = MathAt { px: &unit_px, basis: base.hundred(Axis::Diag), numbers: true };
    let bufs = d.bufs();
    let mut v = Values::new(bufs.of(l.dash_src), l.dash, budget_ref(budget)).with_math(math_at);
    let start = out.dashes.len();
    while !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        let Some(x) = v.length(true)?.and_then(|x| v.not_negative(x)).and_then(|x| v.settled(x)) else {
            out.dashes.truncate(start);
            break;
        };
        out.dashes.push(Length::new(x, crate::values::Unit::Px))?;
        if v.peek()?.kind == Tk::Comma {
            v.next()?;
        }
    }
    range_of(start, out.dashes.len())
}

/// 次に積む節の、木の終わりに解く塗り（グラデーション・pattern）を覚える。`bbox`・`box32` は objectBoundingBox の箱（節の座標）。
fn pend_paints(out: &mut Out<'_>, grads: &PaintRefs, bbox: Rect, box32: [f32; 4]) -> Result<(), Error> {
    let node = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
    for (side, g) in grads.iter().enumerate() {
        let Some((target, fb, opacity)) = *g else { continue };
        out.pending.push(crate::tree::paint::Pending {
            bbox,
            fallback: fb.map_or([0.0; 4], |col| with_opacity(col, 1.0)),
            opacity,
            box32,
            node,
            target,
            side: u8::from(side == 1),
            has_fallback: u8::from(fb.is_some()),
            pad: [0; 6],
        })?;
    }
    Ok(())
}

fn cap_of(cap: u8) -> u8 {
    match cap {
        1 => CAP_ROUND,
        2 => CAP_SQUARE,
        _ => CAP_BUTT,
    }
}

fn join_of(join: u8) -> u8 {
    match join {
        1 => JOIN_ROUND,
        2 => JOIN_BEVEL,
        _ => JOIN_MITER,
    }
}

/// 画像の要素の節（C7。ADR-172）：表示の領域（x・y・width・height。auto は画像の大きさ、片方だけなら画像の縦横の比）に
/// preserveAspectRatio で画像を合わせ、表示の領域との交わりの矩形を画像の塗りで塗る節を 1 つ作る（slice は表示の領域で切る。
/// overflow は効かない：Chrome と同じ）。外接矩形は表示の領域（clip-path・mask の objectBoundingBox）。clipPath の中の画像と、
/// 読んでいない画像（外を指す・href がない）と壊れた画像（`#` の href を含む。報告の警告は木を作る段の初めに積んだ。ADR-180・
/// ADR-181）は描かない。
#[inline(never)]
fn visit_image(d: &Document<'_>, item: &WalkItem, out: &mut Out<'_>, budget: &Budget<'_>) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let c = &item.computed;
    if item.mode == MODE_CLIP {
        return Ok(());
    }
    // href のない・空の・外を指す画像は中身が空（壊れた画像と `#` の href は空でない。Chrome と同じ）
    if !out.images.listed(item.node) {
        mark_empty(out, item.node);
    }
    let read = out.images.of(item.node).and_then(|ri| out.images.recs.get(ri as usize).copied().map(|r| (ri, r)));
    budget.spend(cost::OP_STEP.saturating_mul(16))?;
    let vp = item.viewport;
    let basis = |axis: Axis| -> Option<f64> {
        let (w, h) = vp?;
        Some(if axis == Axis::X { w } else { h })
    };
    let g = &c.geo;
    // 属性の width・height が長さとして読めない（`auto`・壊れた値）なら描かない（Chrome と同じ。CSS の auto は画像の大きさ）。
    // 壊れた属性はカスケードの前に捨てたので、CSS の宣言がなければ属性の生の値を見る
    if g.bad_attr != 0 || bad_size_attr(d, item.node, budget)? {
        return Ok(());
    }
    let x = g.used(G_X, basis(Axis::X)).unwrap_or(0.0);
    let y = g.used(G_Y, basis(Axis::Y)).unwrap_or(0.0);
    let (uw, uh) = (g.used(G_WIDTH, basis(Axis::X)), g.used(G_HEIGHT, basis(Axis::Y)));
    let shown = |w: f64, h: f64| w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite();
    // 読まない画像（外を指す・href のない）と壊れた画像（`#` の href を含む。ADR-180）は描かないが、表示の領域を群の外接矩形に
    // 入れる（Chrome と同じ）：width と height があればその大きさ、`decode` で壊れていると言われた画像は auto を画像の大きさに
    // して（ADR-181 (1)）。ほかの auto は画像の大きさが分からないので入れない（C7 の 2 回目のレビュー）
    let Some((ri, rec)) = read else {
        let size = match out.images.broken_size(item.node) {
            Some((iw, ih)) => Some(used_image_size(uw, uh, f64::from(iw), f64::from(ih))),
            None => uw.zip(uh),
        };
        if let Some((w, h)) = size
            && shown(w, h)
        {
            image_bbox(out, Rect { x0: x, y0: y, x1: x + w, y1: y + h });
            if out.lit.need > 0 {
                lit::image(out, [x, y, w, h])?;
            }
        }
        return Ok(());
    };
    let (iw, ih) = (f64::from(rec.w), f64::from(rec.h));
    let (w, h) = used_image_size(uw, uh, iw, ih);
    if !shown(w, h) {
        return Ok(());
    }
    let n = d.xml.node(item.node);
    let aspect = match n {
        Some(n) => match d.xml.attr(d.input, n, NS_NONE, b"preserveAspectRatio", budget)? {
            Some(a) => {
                crate::values::aspect(a, Span::new(0, a.len()), budget)?.unwrap_or(crate::values::Aspect::DEFAULT)
            }
            None => crate::values::Aspect::DEFAULT,
        },
        None => crate::values::Aspect::DEFAULT,
    };
    // 画像の矩形と写す元の矩形を f32 で合わせる（meet は描く矩形を縮め、slice は元の矩形を縮める。Chrome と同じに f32 で求めて
    // 1/16 の重みの境目まで合わせる。C7 の 1 回目のレビュー）
    let Some((dst, src_rect)) = image_rects([x, y, w, h], [iw, ih], aspect) else { return Ok(()) };
    let view = Rect { x0: x, y0: y, x1: x + w, y1: y + h };
    // 描く矩形（slice・none は表示の領域、meet は縮めた矩形。右と下は f32 の左 ＋ 幅）
    let r = Rect {
        x0: f64::from(dst[0]),
        y0: f64::from(dst[1]),
        x1: f64::from(dst[0] + dst[2]),
        y1: f64::from(dst[1] + dst[3]),
    };
    image_bbox(out, view);
    if out.lit.need > 0 {
        lit::image(out, [x, y, w, h])?;
    }
    if !(r.x1 > r.x0 && r.y1 > r.y0) {
        return Ok(());
    }
    let start_v = out.verbs.len();
    let start_c = out.coords.len();
    {
        let mut pw = PathWriter::new(&mut out.verbs, &mut out.coords);
        geom::rect(&mut pw, r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0, 0.0, 0.0)?;
    }
    let (verbs, coords) = (range_of(start_v, out.verbs.len())?, range_of(start_c, out.coords.len())?);
    let path = PathRef {
        verbs: out.verbs.as_slice().get(start_v..).unwrap_or(&[]),
        coords: out.coords.as_slice().get(start_c..).unwrap_or(&[]),
    };
    let ctm = item.ctm;
    let (bounds, _) = node_bounds(path, item, &ctm, b"rect", false, budget)?;
    if bounds.is_empty() || ![bounds.x0, bounds.y0, bounds.x1, bounds.y1].iter().all(|v| v.is_finite()) {
        return Ok(());
    }
    if item.mode == MODE_MAIN {
        out.bbox = out.bbox.union(&bounds);
    }
    if c.visibility != VISIBLE || out.bbox_only {
        return Ok(());
    }
    // 写す部分：元の矩形を外へ丸めた整数の矩形（slice の見える部分。Chrome はこれを 1 枚の画像として写す）
    let lo = |a: f32, n: f64| crate::math::clamp(f64::from(a).floor(), 0.0, n);
    let hi = |a: f32, n: f64| crate::math::clamp(f64::from(a).ceil(), 0.0, n);
    let (x0, y0) = (lo(src_rect[0], iw), lo(src_rect[1], ih));
    let (x1, y1) = (hi(src_rect[0] + src_rect[2], iw), hi(src_rect[1] + src_rect[3], ih));
    let src = [x0, y0, x1 - x0, y1 - y0];
    // 写す部分の画素 → 節の座標の行列（f32。Chrome と同じ順）
    // Skia と同じに、元の画像の座標の矩形から描く矩形への行列を作ってから、写す部分の左上へ移す（移動 ＋ f32(倍率 × 左)。
    // C7 の 6 回目のレビュー）
    let (sx, tx) = rect_to_rect(src_rect[0], src_rect[2], dst[0], dst[2]);
    let (sy, ty) = rect_to_rect(src_rect[1], src_rect[3], dst[1], dst[3]);
    let (tx, ty) = (tx + sx * x0 as f32, ty + sy * y0 as f32);
    let to_node = Transform { a: f64::from(sx), b: 0.0, c: 0.0, d: f64::from(sy), e: f64::from(tx), f: f64::from(ty) };
    if !to_node.finite() || !(to_node.a > 0.0 && to_node.d > 0.0) {
        return Ok(());
    }
    if !(src[2] > 0.0 && src[3] > 0.0) {
        return Ok(());
    }
    // 写す元の矩形（f32）が画像の全体でない（slice が画像を切る）印：要素を指す feImage の層の中で写し方を分ける（Chrome 158 は
    // 切られる画像を素の画像の道で、切られない画像を pattern のタイルの中と同じ道で写す。ADR-209 (1)(f)）
    if out.lit.need > 0 {
        lit::drawn(&mut out.lit, out.open.as_mut_slice(), &ctm, true, budget)?;
    }
    let whole = [0.0f32, 0.0, iw as f32, ih as f32];
    let cropped = if src_rect == whole { 0.0 } else { 1.0 };
    let node = u32::try_from(out.nodes.len()).map_err(|_| too_big())?;
    out.img_paints.push(ImgPaint {
        rec: PaintRec {
            to_node,
            geom: [src[0], src[1], src[2], src[3], cropped, 0.0],
            stops: [ri, 0],
            kind: crate::tree::GRAD_IMAGE,
            spread: if c.line.pixelated != 0 { crate::tree::IMAGE_PIXELATED } else { crate::tree::IMAGE_SMOOTH },
            linear_rgb: 0,
            pad: [0; 5],
            opacity: 1.0,
            tile: [iw, ih],
        },
        node,
        pad: 0,
    })?;
    out.nodes.push(PathNode {
        transform: ctm,
        bounds,
        fill: [0.0, 0.0, 0.0, 1.0],
        stroke: [0.0; 4],
        stroke_width: 0.0,
        miter_limit: 4.0,
        dash_offset: 0.0,
        path_length: 0.0,
        font_size: c.font_size,
        line_height: c.line_height,
        viewport: [0.0; 2],
        verbs,
        coords,
        dashes: [0, 0],
        flags: HAS_FILL,
        cap: CAP_BUTT,
        join: JOIN_MITER,
        shape: crate::tree::SHAPE_RECT,
        owner: out.open.last().map_or(0, |o| o.owner),
        paints: [NO_PAINT; 2],
        marks: crate::tree::NO_MARKS,
        pad: 0,
        ctx_opacity: [0.0; 2],
    })?;
    if let Some(o) = out.open.last_mut() {
        o.nodes = o.nodes.saturating_add(1);
        o.last = node;
    }
    Ok(())
}

/// 画像の width・height の属性が長さとして読めず、要素にその CSS の宣言がない（属性の値は捨てられて初期の値の auto になった：
/// Chrome は描かない。C7 の 1 回目のレビュー）。
#[inline(never)]
fn bad_size_attr(d: &Document<'_>, node: u32, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let Some(n) = d.xml.node(node) else { return Ok(false) };
    for name in [b"width".as_slice(), b"height"] {
        let Some(v) = d.xml.attr(d.input, n, NS_NONE, name, budget)? else { continue };
        let mut vals = Values::new(v, Span::new(0, v.len()), budget).with_math(MathAt::shape(true, true));
        let ok = vals.length(true)?.is_some() && vals.at_end()?;
        if ok {
            continue;
        }
        let id = lookup(name, false);
        if spec_of(d.styles.of(node), id).is_none() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 画像の width・height（None は auto）を画像の大きさ `iw` × `ih` で決める（両方 auto は画像の大きさ、片方だけなら縦横の比。
/// Chrome と同じ）。
fn used_image_size(w: Option<f64>, h: Option<f64>, iw: f64, ih: f64) -> (f64, f64) {
    match (w, h) {
        (None, None) => (iw, ih),
        (Some(w), None) => (w, w * ih / iw),
        (None, Some(h)) => (h * iw / ih, h),
        (Some(w), Some(h)) => (w, h),
    }
}

/// 画像の表示の領域を、開いた群の clip-path・mask の objectBoundingBox の箱と、feImage の参照先の型紙の見える矩形に入れる
/// （hidden も入る。値が有限のときだけ）。
fn image_bbox(out: &mut Out<'_>, view: Rect) {
    let (boxes, visible) = (out.bbox_need > 0, out.vbox_need > 0);
    if (boxes || visible)
        && let Some(o) = out.open.as_mut_slice().last_mut()
        && [view.x0, view.y0, view.x1, view.y1].iter().all(|v| v.is_finite())
    {
        if boxes {
            o.bbox = o.bbox.union(&view);
            o.vall |= VALL_BOXED;
            o.sbox = o.sbox.union(&view);
        }
        // feImage の参照先の型紙の中の画像は、表示の領域が見える矩形（Chrome と同じ。M4 の単位 E1c）
        if visible {
            o.vbox = visible_union(o.vbox, view);
        }
    }
}

/// 画像の描く矩形と写す元の矩形（x・y・幅・高さ。f32）を preserveAspectRatio で合わせる（`view` は表示の領域、`img` は画像の
/// 大きさ）。meet は描く矩形の縦か横を縦横の比で縮めて寄せ、slice は元の矩形を縮めて寄せる（none はそのまま）。縦横の比は
/// f32 の高さ ÷ 幅 1 つ（縦は掛け、横は割る）で、寄せる位置は左 ＋ 幅 ÷ 2 − 新しい幅 ÷ 2 の順に f32 で求める（Chrome の絵と 1/16 の重みの境目まで
/// 同じ。C7 の 1 回目のレビュー）。値が有限でなければ None。
#[allow(clippy::type_complexity, reason = "2 つの矩形")]
fn image_rects(view: [f64; 4], img: [f64; 2], aspect: crate::values::Aspect) -> Option<([f32; 4], [f32; 4])> {
    use crate::values::Align;
    let [dx, dy, dw, dh] = view.map(|v| v as f32);
    let [sw, sh] = img.map(|v| v as f32);
    let mut dst = [dx, dy, dw, dh];
    let mut src = [0.0f32, 0.0, sw, sh];
    let (xpart, ypart) = match aspect.align {
        Align::None => (3u8, 3u8),
        Align::XMinYMin => (0, 0),
        Align::XMidYMin => (1, 0),
        Align::XMaxYMin => (2, 0),
        Align::XMinYMid => (0, 1),
        Align::XMidYMid => (1, 1),
        Align::XMaxYMid => (2, 1),
        Align::XMinYMax => (0, 2),
        Align::XMidYMax => (1, 2),
        Align::XMaxYMax => (2, 2),
    };
    // 寄せる位置（左 ＋ 幅 ÷ 2 − 新しい幅 ÷ 2、左 ＋ 幅 − 新しい幅）
    let place = |at: f32, len: f32, new: f32, part: u8| match part {
        1 => (at + len / 2.0) - new / 2.0,
        2 => (at + len) - new,
        _ => at,
    };
    if xpart != 3 {
        // 高さ ÷ 幅の比 1 つで、縦は掛け、横は割る（逆の比を掛けると 1 ulp ずれて 1/16 の境目で列がずれる：Chrome の絵と照らした）
        let w2h = sh / sw;
        if !aspect.slice {
            if dh > dw * w2h {
                let nh = dw * w2h;
                dst[1] = place(dy, dh, nh, ypart);
                dst[3] = nh;
            }
            if dw > dh / w2h {
                let nw = dh / w2h;
                dst[0] = place(dx, dw, nw, xpart);
                dst[2] = nw;
            }
        } else {
            if dh < dw * w2h {
                let k = sw / dw;
                let nh = dh * k;
                src[1] = place(0.0, sh, nh, ypart);
                src[3] = nh;
            }
            if dw < dh / w2h {
                let k = sh / dh;
                let nw = dw * k;
                src[0] = place(0.0, sw, nw, xpart);
                src[2] = nw;
            }
        }
    }
    (dst.iter().chain(src.iter()).all(|v| v.is_finite())
        && dst[2] > 0.0
        && dst[3] > 0.0
        && src[2] > 0.0
        && src[3] > 0.0)
        .then_some((dst, src))
}

/// 元の区間（左 `s0`・幅 `sw`）を描く区間（左 `d0`・幅 `dw`）に写す 1 軸の倍率と移動（区間の幅は f32 の右 − 左。倍率は
/// 描く幅 ÷ 元の幅、移動は 描く左 − 元の左 × 倍率。f32）。
fn rect_to_rect(s0: f32, sw: f32, d0: f32, dw: f32) -> (f32, f32) {
    let swid = (s0 + sw) - s0;
    let dwid = (d0 + dw) - d0;
    let k = dwid / swid;
    (k, d0 - s0 * k)
}

/// 積んだ節に、marker の中身の文脈の塗りの型紙の印と、付けた marker の記録を付ける（参照先は XML の節。木の終わりに marker の
/// 番号に引く。積み上げの枠を小さくするため分ける。C5）。
#[inline(never)]
fn attach_marks(
    out: &mut Out<'_>,
    ctx_bits: u8,
    targets: [u32; 3],
    ctx: Option<&[(u8, [f64; 4]); 2]>,
    c: &Computed,
) -> Result<(), Error> {
    if ctx_bits != 0
        && let Some(t) =
            out.open.last().and_then(|o| o.owner.checked_sub(1)).and_then(|t| out.templates.get_mut(t as usize))
    {
        t.ctx |= ctx_bits;
    }
    let Some(&[(kf, cf), (ks, cs)]) = ctx else { return Ok(()) };
    let mu = u32::try_from(out.muses.len()).map_err(|_| too_big())?;
    out.muses.push(crate::tree::MarkerUse {
        ctx_fill: cf,
        ctx_stroke: cs,
        stroke_width: c.stroke_width,
        markers: targets,
        ctx_kind: [kf, ks],
        at: c.line.markers_at,
        pad: 0,
    })?;
    if let Some(n) = out.nodes.as_mut_slice().last_mut() {
        n.marks = mu;
    }
    Ok(())
}

/// 初期の値の行の高さ（積み上げの枠に計算した値の写しを作らない）。
#[inline(never)]
fn initial_line(font_size: f64) -> f64 {
    Computed::initial(font_size).line_height
}

/// 付けた marker の参照先（XML の節）を marker の番号に引く（marker の表は文書の順。C5）。
#[inline(never)]
fn resolve_marker_uses(
    muses: &mut [crate::tree::MarkerUse],
    markers: &[crate::tree::MarkerRec],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    for u in muses {
        for m in u.markers.iter_mut() {
            budget.spend(cost::search(markers.len() as u64).saturating_add(cost::OP_STEP))?;
            let t = *m;
            let k = crate::mem::lower_bound(markers, |r| r.node < t);
            *m = match markers.get(k) {
                Some(r) if t != crate::xml::NONE && r.node == t => u32::try_from(k).unwrap_or(crate::xml::NONE),
                _ => crate::xml::NONE,
            };
        }
    }
    Ok(())
}

/// [`refuse_used`] が見る木の表。
struct UsedParts<'a> {
    nodes: &'a [PathNode],
    templates: &'a [crate::tree::Template],
    paints: &'a [crate::tree::PaintRec],
    markers: &'a [crate::tree::MarkerRec],
    muses: &'a [crate::tree::MarkerUse],
    /// filter のプリミティブ（要素を指す feImage の層の型紙を引く。M4 の単位 E1c）
    prims: &'a [crate::tree::filter::Prim],
}

/// 描く木の表示の並び（`ops[..main_ops]`）と、そこから塗りでたどれる pattern の型紙・marker でたどれる marker の型紙の表示の
/// 並びだけを 1 度ずつ見て断る（明示の積み上げ）：塗りの欄の「使われたら断る」の印、型紙の中身のまだ描かない要素の印
/// （ADR-151）、marker の文脈の塗りの参照先（C5）と、pattern・marker の中身から描く節（中身の mask・clip の型紙の写しも）の
/// 非スケーリングの線（タイルの格子と描く先のどちらの倍率か：Chrome は中身の座標系に対して描く。G）。使われない中身（上書きされた
/// 鎖の元・代わりの色になる pattern・輪で取り除いた塗りしか持たない元）では断らない（Chrome は描く。ADR-150）。
#[inline(never)]
fn refuse_used(
    ops: &[crate::tree::Op],
    main_ops: u32,
    parts: &UsedParts<'_>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let UsedParts { nodes, templates, paints, markers, muses, prims } = *parts;
    let refuse = |l: Later| Err(Error::Unsupported(Unsupported { feature: Feature::NotYet(l), position: None }));
    // 型紙ごとの使う文脈の側（中の marker が外の文脈で使う側も。入れ子の marker の 1 回目のレビュー）
    let eff = effective_ctx(ops, parts, budget)?;
    let mut used: MVec<'_, u8> = MVec::with_capacity(budget, templates.len())?;
    used.resize_to(templates.len(), 0)?;
    // 型紙は 1 度だけ積むので、容量は型紙の数で足りる
    let mut stack: MVec<'_, u32> = MVec::with_capacity(budget, templates.len())?;
    let mut range = (0usize, main_ops as usize);
    // 今なめている並びの型紙の種類（描く木は 0）
    let mut kind = 0u8;
    // 型紙を使う印を付けて積む（まだ描かない要素の印があれば断る。ADR-151）
    let take = |t: u32, used: &mut MVec<'_, u8>, stack: &mut MVec<'_, u32>| -> Result<(), Error> {
        if let Some(u) = used.as_mut_slice().get_mut(t as usize)
            && *u == 0
        {
            if let Some(l) = templates.get(t as usize).and_then(|x| crate::tree::code_later(x.later)) {
                return refuse(l);
            }
            *u = 1;
            stack.push(t)?;
        }
        Ok(())
    };
    loop {
        for op in ops.get(range.0..range.1).unwrap_or(&[]) {
            budget.spend(cost::OP_STEP)?;
            // marker：付けた記録の marker の型紙を使い、文脈の塗りの参照先（グラデーション・pattern）を中身が使えば断る（C5）
            if op.kind == crate::tree::OP_MARKER {
                let Some(n) = nodes.get(op.a as usize) else { continue };
                let Some(u) = muses.get(n.marks as usize) else { continue };
                for &m in &u.markers {
                    let Some(r) = markers.get(m as usize) else { continue };
                    // 型紙（pattern・marker の中身）の non-scaling-stroke の付けた要素の strokeWidth の倍率はまだ求めない：Chrome は
                    // marker・pattern の要素の置き場所の CTM（defs と display: none の要素の transform を除く祖先の変形）· 中身の変形
                    // · 節の変形で割る（G。入れ子の marker の 3 回目のレビュー）
                    if kind != 0
                        && n.flags & NON_SCALING != 0
                        && r.ok != 0
                        && r.stroke_units != 0
                        && u.stroke_width > 0.0
                    {
                        return refuse(Later::Marker);
                    }
                    // 描かない marker（表示の領域が空・strokeWidth の倍率が 0。stroke-width は有限で負でない）は使わない（C5 の
                    // 1 回目のレビュー）
                    if r.ok == 0 || (r.stroke_units != 0 && u.stroke_width <= 0.0) {
                        continue;
                    }
                    let ctx = eff.get(r.template as usize).copied().unwrap_or(0);
                    for (side, k) in u.ctx_kind.iter().enumerate() {
                        if ctx & 1u8.checked_shl(side as u32).unwrap_or(0) != 0 {
                            match *k {
                                crate::tree::CTX_GRADIENT => return refuse(Later::Gradient),
                                crate::tree::CTX_PATTERN => return refuse(Later::Pattern),
                                _ => {}
                            }
                        }
                    }
                    take(r.template, &mut used, &mut stack)?;
                }
                continue;
            }
            // 要素を指す feImage の層：参照先の型紙の中身にまだ描かない要素があれば断る（中身の節は並びに続く：塗りは下の
            // OP_PAINT で見る。M4 の単位 E1c）
            if op.kind == crate::tree::OP_IMAGE_BEGIN {
                if let Some(l) = prims
                    .get(op.a as usize)
                    .and_then(|p| templates.get(p.image as usize))
                    .and_then(|x| crate::tree::code_later(x.later))
                {
                    return refuse(l);
                }
                continue;
            }
            if op.kind != crate::tree::OP_PAINT {
                continue;
            }
            let Some(n) = nodes.get(op.a as usize) else { continue };
            if kind != 0 && n.flags & NON_SCALING != 0 && n.flags & HAS_STROKE != 0 && n.stroke_width > 0.0 {
                return refuse(if kind == crate::tree::TEMPLATE_MARKER { Later::Marker } else { Later::Pattern });
            }
            for (side, flag) in [(0usize, HAS_FILL), (1, HAS_STROKE)] {
                let Some(p) = n.paints.get(side).copied().filter(|_| n.flags & flag != 0) else { continue };
                if let Some(l) = crate::tree::marked_later(p) {
                    return refuse(l);
                }
                if let Some(rec) = paints.get(p as usize)
                    && rec.kind == crate::tree::GRAD_PATTERN
                {
                    take(rec.stops[0], &mut used, &mut stack)?;
                }
            }
        }
        let Some(t) = stack.pop() else { break };
        let Some(tp) = templates.get(t as usize) else { continue };
        let start = tp.ops[0] as usize;
        range = (start, start.saturating_add(tp.ops[1] as usize));
        kind = tp.kind;
    }
    Ok(())
}

/// 節の外接矩形（描く座標系）と、移動だけのパスか。描く区間のないパス（移動だけ）は塗りも線もないが、marker は描く（Chrome と
/// 同じ。外接矩形は移動の点。積み上げの枠を小さくするため分ける。C5 の 1 回目のレビュー）。
#[inline(never)]
fn node_bounds(
    path: PathRef<'_>,
    item: &WalkItem,
    ctm: &Transform,
    local: &[u8],
    any_marker: bool,
    budget: &Budget<'_>,
) -> Result<(Rect, bool), Error> {
    let bounds = paid_bounds(path, ctm, false, budget)?;
    let only_moves = bounds.is_empty()
        && any_marker
        && crate::doc::refs::markable(local)
        && item.computed.markers.set.iter().any(|&x| x != 0)
        && !path.is_empty();
    if only_moves {
        return Ok((move_bounds(path, ctm, budget)?, true));
    }
    Ok((bounds, false))
}

/// 見える矩形の和（Chrome の矩形の和と同じ。Chrome 158 の絵から決めた。ADR-209 (2)(b)）：幅か高さが 0 以下の矩形は「空」で、
/// 空の側を捨てて他方をそのまま返す（どちらも空なら新しい方）。線のない横線・縦線・点の箱は、面積のある箱と合わせると
/// 消え、それだけなら残る（回した群で写すと面積が付いて、外の群の和に入る）。`b` は有限か [`Rect::EMPTY`]。
fn visible_union(acc: Rect, b: Rect) -> Rect {
    let flat = |r: &Rect| !(r.x1 > r.x0 && r.y1 > r.y0);
    if b.is_empty() {
        acc
    } else if flat(&acc) {
        b
    } else if flat(&b) {
        acc
    } else {
        acc.union(&b)
    }
}

/// Chrome が feImage の参照先を描く層を切る「見える矩形」の、図形 1 つの分（図形の座標系。Chrome 158 の絵から決めた式。M4 の
/// 単位 E1c。ADR-209 (2)）：外接矩形 `b`（塗りも線もない図形・visibility: hidden の図形も入る）を、線があれば（種類が none で
/// なく太さが正。stroke-opacity・破線は見ない）太さの半分 h の決まった倍だけ四方へ広げる。倍は rect・circle・ellipse が 1、
/// 移動と直線 1 つだけのパス（`line_like`。line・2 点の polyline も。[`local_bounds`]）は四角い端なら √2・ほかは 1、ほかの
/// パス（path・polyline・polygon）は max(角が miter なら miterlimit、四角い端なら √2、1)。線の輪郭のちょうどの箱
/// （[`crate::geom::sbox`]）より緩い。和のとり方は [`visible_union`]。
fn visible_box(b: Rect, c: &Computed, local: &[u8], line_like: bool) -> Rect {
    if b.is_empty() || c.stroke.kind == crate::style::computed::PAINT_NONE || c.stroke_width <= 0.0 {
        return b;
    }
    let d = c.stroke_width / 2.0 * stroke_reach(c, local, line_like);
    Rect { x0: b.x0 - d, y0: b.y0 - d, x1: b.x1 + d, y1: b.y1 + d }
}

/// 見える矩形を線の太さの半分の何倍だけ広げるか（[`visible_box`]）。
fn stroke_reach(c: &Computed, local: &[u8], line_like: bool) -> f64 {
    let l = &c.line;
    let square = if l.cap == 2 { core::f64::consts::SQRT_2 } else { 1.0 };
    if matches!(local, b"rect" | b"circle" | b"ellipse") {
        1.0
    } else if line_like {
        square
    } else {
        let miter = if l.join == 0 { l.miter_limit } else { 1.0 };
        crate::math::max(crate::math::max(miter, square), 1.0)
    }
}

/// 図形の外接矩形を開いた要素に足し（clip-path・mask の objectBoundingBox と線の箱）、transform-box が view-box でなければ参照の箱で
/// 変形を解き（C6）、描く座標系の外接矩形を求める（`need` は外接矩形と線の箱を求める群の数。積み上げの枠を小さくするため分ける）。
/// transform-box が解けなければ None。
#[inline(never)]
#[allow(clippy::too_many_arguments, reason = "置き場の欄を分けて渡す（パスが命令と座標の置き場を借りている）")]
fn shape_geometry(
    d: &Document<'_>,
    path: PathRef<'_>,
    item: &WalkItem,
    local: &[u8],
    root: Option<&Computed>,
    open: &mut MVec<'_, Open>,
    groups: &mut MVec<'_, Group>,
    lit: &mut lit::Lit<'_>,
    need: [u32; 3],
    budget: &Budget<'_>,
) -> Result<Option<(Transform, Rect, bool)>, Error> {
    let c = &item.computed;
    // clip-path・mask の objectBoundingBox の箱：図形の座標の外接矩形（hidden も入る。末尾の移動の点は、描く区間がないか曲線の
    // あるパスで入れる：Chrome と同じ。描く区間がなく何も描かないパスも。ADR-123・ADR-126・ADR-127）。feImage の参照先の型紙の
    // 中は、同じ外接矩形から見える矩形も求める（`need[2]`。M4 の単位 E1c）
    if need[0] > 0 || need[2] > 0 {
        let (local_b, line_like) = local_bounds(path, &Transform::IDENTITY, true, budget)?;
        if need[2] > 0
            && let Some(o) = open.as_mut_slice().last_mut()
        {
            // 有限でない箱（線の太さ × 倍があふれる）は足せないので、型紙を見える矩形で切らない（1 回目のレビュー）
            let v = visible_box(local_b, c, local, line_like);
            if [v.x0, v.y0, v.x1, v.y1].iter().all(|x| x.is_finite()) {
                o.vbox = visible_union(o.vbox, v);
            } else if !v.is_empty() {
                o.vall |= VALL_MARKER;
            }
        }
        // 線の箱：線があれば（塗りの種類に依らず。太さ 0 は線がない）線の輪郭のちょうどの外接矩形（破線は見ない。Chrome と同じ。
        // ADR-130）
        let mut sbox = local_b;
        if need[0] > 0 && need[1] > 0 && c.stroke.kind != crate::style::computed::PAINT_NONE && c.stroke_width > 0.0 {
            let l = &c.line;
            let pen = crate::geom::sbox::Pen {
                half: c.stroke_width / 2.0,
                cap: l.cap,
                join: l.join,
                miter_limit: l.miter_limit,
            };
            crate::geom::sbox::add_stroke_bounds(&mut sbox, path, &pen, budget)?;
        }
        if need[0] > 0
            && let Some(o) = open.as_mut_slice().last_mut()
            && [local_b.x0, local_b.y0, local_b.x1, local_b.y1].iter().all(|v| v.is_finite())
        {
            o.bbox = o.bbox.union(&local_b);
            o.vall |= VALL_BOXED;
            if c.stroke.kind != crate::style::computed::PAINT_NONE && c.stroke_width > 0.0 {
                o.vall |= VALL_WIDE;
            }
            if [sbox.x0, sbox.y0, sbox.x1, sbox.y1].iter().all(|v| v.is_finite()) {
                o.sbox = o.sbox.union(&sbox);
            }
        }
    }
    // transform-box が view-box でない図形の変形：外接矩形（fill-box）か線の箱（stroke-box）で解く（Chrome と同じ。C6）
    let ctm = if item.ctm_known {
        item.ctm
    } else {
        let Some((t, used)) = box_ctm(path, item, open, groups, budget)? else { return Ok(None) };
        if lit.need > 0 {
            let at = u32::try_from(open.len()).unwrap_or(u32::MAX);
            lit::boxed_transform(d, item, root, lit, at, local, used, budget)?;
        }
        t
    };
    let (bounds, only_moves) = node_bounds(path, item, &ctm, local, d.refs.weights.markers > 0, budget)?;
    if lit.need > 0 {
        let at = u32::try_from(open.len()).unwrap_or(u32::MAX);
        // 太さが画面の単位の線は、写したパスの制御点の箱を広げる
        let seen = if c.line.non_scaling != 0 { crate::geom::box32::hull(path, &ctm, budget)? } else { Rect::EMPTY };
        lit::count_shape(lit, at, item, local, &ctm, seen)?;
    }
    Ok(Some((ctm, bounds, only_moves)))
}

/// 使う所で描く型紙（pattern・marker・feImage の参照先）の中身か（まだ描かない要素は型紙に印を付ける。M4 の単位 C2）。
fn in_template(mode: u8) -> bool {
    matches!(mode, MODE_PATTERN | MODE_MARKER | MODE_IMAGE)
}

/// まだ描かない要素：pattern・marker・feImage の参照先の中身（`pattern_t` はその型紙）なら型紙に最初の種類の印を付けて描かずに
/// 続け（使われたら木の終わりに断る。ADR-151。feImage の参照先の型紙は、使う filter を描く単位が見る：M4 の単位 C2）、ほかは
/// ここで断る（`pos` は要素の位置）。
#[inline(never)]
fn later_in(templates: &mut [Template], pattern_t: Option<u32>, l: Later, pos: u32) -> Result<(), Error> {
    if let Some(t) = pattern_t.and_then(|t| templates.get_mut(t as usize))
        && matches!(t.kind, crate::tree::TEMPLATE_PATTERN | crate::tree::TEMPLATE_MARKER | crate::tree::TEMPLATE_IMAGE)
        && let Some(code) = crate::tree::later_code(l)
    {
        if t.later == 0 {
            t.later = code;
        }
        return Ok(());
    }
    Err(Error::Unsupported(Unsupported { feature: Feature::NotYet(l), position: Some(u64::from(pos)) }))
}

/// まだ描かない要素（`later_in` を通さない所）：feImage の参照先の型紙の中（もう 1 度見る段）なら型紙に印を付けて続け、参照先への
/// 道（描かない入れ物の中）なら参照先の型紙のどれにも印を付けて続け（`Out::image_later`）、ほかはここで断る（使われない filter
/// の feImage の型紙で、描けていた文書を断らない。M4 の単位 C2 の 1 回目のレビュー）。
#[inline(never)]
fn later_or_refuse(out: &mut Out<'_>, item: &WalkItem, l: Later, position: Option<u64>) -> Result<(), Error> {
    if let Some(code) = crate::tree::later_code(l) {
        if item.mode == MODE_IMAGE {
            let t = out.open.last().and_then(|o| o.owner.checked_sub(1));
            if let Some(t) = t.and_then(|t| out.templates.get_mut(t as usize))
                && t.kind == crate::tree::TEMPLATE_IMAGE
            {
                if t.later == 0 {
                    t.later = code;
                }
                return Ok(());
            }
        }
        if item.mode == MODE_IMAGE_PASS {
            if out.image_later == 0 {
                out.image_later = code;
            }
            return Ok(());
        }
    }
    Err(Error::Unsupported(Unsupported { feature: Feature::NotYet(l), position }))
}

/// transform-box が view-box でない図形の根からの変形：参照の箱（fill-box はパスの外接矩形、stroke-box は線の輪郭の外接矩形。
/// 線がなければ外接矩形）で計算した値の変形を解き、親の子の座標系に掛ける。自分の開いた要素と群の変形も直す（clip-path・mask と
/// 外接矩形を写す座標系）。親の開いた要素が並びにない・解けないなら None（C6）。
#[inline(never)]
fn box_ctm(
    path: PathRef<'_>,
    item: &WalkItem,
    open: &mut MVec<'_, Open>,
    groups: &mut MVec<'_, Group>,
    budget: &Budget<'_>,
) -> Result<Option<(Transform, Rect)>, Error> {
    let c = &item.computed;
    // 親の子の変形が解けていなければ解けない（clipPath 自身の transform-box など。型紙の中身の親の変形は型紙の座標系。C6 の
    // 1 回目のレビュー）
    if !item.parent_known {
        return Ok(None);
    }
    let parent = item.parent_ctm;
    let stroked = c.stroke.kind != crate::style::computed::PAINT_NONE && c.stroke_width > 0.0;
    // non-scaling-stroke の線の stroke-box は描く座標系の太さ：まだ解かない（C6 の 1 回目のレビュー）
    if c.box_vb == crate::style::computed::TBOX_STROKE && stroked && c.line.non_scaling != 0 {
        return Ok(None);
    }
    let mut b = paid_bounds(path, &Transform::IDENTITY, true, budget)?;
    if c.box_vb == crate::style::computed::TBOX_STROKE && stroked {
        let l = &c.line;
        let pen =
            crate::geom::sbox::Pen { half: c.stroke_width / 2.0, cap: l.cap, join: l.join, miter_limit: l.miter_limit };
        crate::geom::sbox::add_stroke_bounds(&mut b, path, &pen, budget)?;
    }
    if b.is_empty() {
        return Ok(None);
    }
    let Some(t) = crate::style::computed::transform_in_box(c, b) else { return Ok(None) };
    let ctm = parent.then(&t);
    if !ctm.finite() {
        return Ok(None);
    }
    if let Some(o) = open.as_mut_slice().last_mut()
        && o.node == item.node
    {
        o.ctm = ctm;
        o.ctm_children = ctm;
        if let Some(g) = groups.as_mut_slice().get_mut(o.group as usize) {
            g.transform = ctm;
        }
    }
    Ok(Some((ctm, b)))
}

/// 移動の点の外接矩形（描く区間のないパスの marker の節の箱。C5 の 1 回目のレビュー）。
fn move_bounds(path: PathRef<'_>, t: &Transform, budget: &Budget<'_>) -> Result<Rect, Error> {
    let mut r = Rect::EMPTY;
    for seg in path.segments() {
        budget.spend(cost::BOUNDS_SEGMENT)?;
        if let PathSeg::Move(p) = seg {
            r.add(t.apply(p));
        }
    }
    Ok(r)
}

/// 入れ子の marker の文脈の辺（中の marker の型紙・それを付けた節のいる外の型紙・中の側 0 と 1 が使う外の側。2 は使わない）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct CtxEdge {
    child: u32,
    parent: u32,
    map: [u8; 2],
    pad: [u8; 2],
}

impl Plain for CtxEdge {}

/// [`CtxEdge`] の大きさ（木を作る段の重みと照らす試験のため）。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) const fn ctx_edge_size() -> u64 {
    size_of::<CtxEdge>() as u64
}

/// 型紙ごとの、使う文脈の塗りの側の印：自分の節の文脈の塗りの印（`Template::ctx`）に、中の marker が使う側のうち付けた要素の
/// 塗り・線が外の文脈（`CTX_OUTER_*`）であるものの外の側を足す（中の marker が使わない側・描かない中の marker（表示の領域が空・
/// strokeWidth の倍率が 0）からは伝えない：ADR-151。輪があっても決まるまで伝える。印は型紙ごとに 2 つなので、型紙を積み直すのは
/// 3 度まで。辺は中の型紙ごとに数えて置く。marker のない木は何もしない。入れ子の marker の 1 回目・2 回目のレビュー）。
#[inline(never)]
fn effective_ctx<'b>(
    ops: &[crate::tree::Op],
    parts: &UsedParts<'_>,
    budget: &'b Budget<'b>,
) -> Result<MVec<'b, u8>, Error> {
    use crate::tree::{CTX_OUTER_FILL, CTX_OUTER_STROKE, OP_MARKER, TEMPLATE_MARKER};
    let UsedParts { nodes, templates, markers, muses, .. } = *parts;
    if markers.is_empty() {
        return Ok(MVec::new(budget));
    }
    let n = templates.len();
    let mut eff: MVec<'b, u8> = MVec::with_capacity(budget, n)?;
    for t in templates {
        budget.spend(cost::OP_STEP)?;
        eff.push(t.ctx)?;
    }
    let side = |k: u8| match k {
        CTX_OUTER_FILL => 0u8,
        CTX_OUTER_STROKE => 1,
        _ => 2,
    };
    // 辺（中の型紙 → 外の型紙）を集め、中の型紙ごとの数を数える
    let mut edges: MVec<'_, CtxEdge> = MVec::new(budget);
    let mut start: MVec<'_, u32> = MVec::with_capacity(budget, n.saturating_add(1))?;
    start.resize_to(n.saturating_add(1), 0)?;
    for (ti, t) in templates.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if t.kind != TEMPLATE_MARKER {
            continue;
        }
        let first = t.ops[0] as usize;
        for op in ops.get(first..first.saturating_add(t.ops[1] as usize)).unwrap_or(&[]) {
            budget.spend(cost::OP_STEP)?;
            if op.kind != OP_MARKER {
                continue;
            }
            let Some(u) = nodes.get(op.a as usize).and_then(|n| muses.get(n.marks as usize)) else { continue };
            let map = [side(u.ctx_kind[0]), side(u.ctx_kind[1])];
            if map == [2, 2] {
                continue;
            }
            for &m in &u.markers {
                budget.spend(cost::OP_STEP)?;
                let Some(r) =
                    markers.get(m as usize).filter(|r| r.ok != 0 && !(r.stroke_units != 0 && u.stroke_width <= 0.0))
                else {
                    continue;
                };
                let parent = u32::try_from(ti).unwrap_or(crate::xml::NONE);
                edges.push(CtxEdge { child: r.template, parent, map, pad: [0; 2] })?;
                if let Some(c) = start.as_mut_slice().get_mut((r.template as usize).saturating_add(1)) {
                    *c = c.saturating_add(1);
                }
            }
        }
    }
    // 中の型紙ごとの始めの位置（数えて置く：並べ替えの log の手間を避ける）
    for k in 1..start.len() {
        budget.spend(cost::OP_STEP)?;
        let prev = start.get(k.saturating_sub(1)).copied().unwrap_or(0);
        if let Some(x) = start.as_mut_slice().get_mut(k) {
            *x = x.saturating_add(prev);
        }
    }
    let mut next: MVec<'_, u32> = MVec::with_capacity(budget, n)?;
    next.append_slice(start.as_slice().get(..n).unwrap_or(&[]))?;
    let mut placed: MVec<'_, CtxEdge> = MVec::with_capacity(budget, edges.len())?;
    placed.resize_to(edges.len(), CtxEdge { child: 0, parent: 0, map: [2, 2], pad: [0; 2] })?;
    for e in edges.as_slice() {
        budget.spend(cost::OP_STEP)?;
        let Some(k) = next.as_mut_slice().get_mut(e.child as usize) else { continue };
        if let Some(x) = placed.as_mut_slice().get_mut(*k as usize) {
            *x = *e;
        }
        *k = k.saturating_add(1);
    }
    drop((edges, next));
    // 印の増えた型紙から、外の型紙へ伝える
    let mut work: MVec<'_, u32> = MVec::new(budget);
    for (t, &e) in eff.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if e != 0 {
            work.push(u32::try_from(t).unwrap_or(crate::xml::NONE))?;
        }
    }
    while let Some(c) = work.pop() {
        budget.spend(cost::OP_STEP)?;
        let bits = eff.get(c as usize).copied().unwrap_or(0);
        let lo = start.get(c as usize).copied().unwrap_or(0) as usize;
        let hi = start.get((c as usize).saturating_add(1)).copied().unwrap_or(0) as usize;
        for e in placed.as_slice().get(lo..hi).unwrap_or(&[]) {
            budget.spend(cost::OP_STEP)?;
            let mut add = 0u8;
            for (k, &x) in e.map.iter().enumerate() {
                if bits & 1u8.checked_shl(k as u32).unwrap_or(0) != 0 && x < 2 {
                    add |= 1u8.checked_shl(u32::from(x)).unwrap_or(0);
                }
            }
            if let Some(p) = eff.as_mut_slice().get_mut(e.parent as usize)
                && *p & add != add
            {
                *p |= add;
                work.push(e.parent)?;
            }
        }
    }
    drop((start, placed, work));
    Ok(eff)
}

/// 外接矩形（区間ごとに払う）。
fn paid_bounds(path: PathRef<'_>, t: &Transform, obb: bool, budget: &Budget<'_>) -> Result<Rect, Error> {
    Ok(local_bounds(path, t, obb, budget)?.0)
}

/// [`paid_bounds`] と、パスが「移動と直線 1 つだけ」か（line の要素・2 点の polyline・`M … L …` の path。頭に続く移動は最後の
/// 1 つだけが効き、直線のあとに何か（末尾の移動も）があれば違う：Chrome の見える矩形の倍の見分け。ADR-209 (2)(b)。同じなめで
/// 見るので、手間は増えない）。
fn local_bounds(path: PathRef<'_>, t: &Transform, obb: bool, budget: &Budget<'_>) -> Result<(Rect, bool), Error> {
    bounds_by(path, Some(t), obb, budget)
}

/// [`local_bounds`] の中身。`t` が None なら、f32 で読んだパスの箱を Chrome の f32 の演算で求める（[`geom::box32`]。照明の中身の
/// 箱。M4 の単位 E2d）：閉じる区間だけのパスには末尾の移動も入れる。
fn bounds_by(path: PathRef<'_>, t: Option<&Transform>, obb: bool, budget: &Budget<'_>) -> Result<(Rect, bool), Error> {
    // 移動の点は、続く移動に置き換わるものを入れない（描く区間の始めの点は区間が入れる）。末尾の移動は、中身で決める文書の
    // 大きさでは描く区間があれば入れ（resvg と同じ。FR-OUT-01。単位 3 の 2 回目のレビュー）、objectBoundingBox（`obb`）
    // では描く区間がないか曲線（2 次・3 次・弧）があれば入れる（Chrome の外接矩形と同じ。ADR-126・ADR-127）
    let mut r = Rect::EMPTY;
    let mut pending: Option<Point> = None;
    let mut drawn = false;
    let mut curved = false;
    // 0 移動だけ・1 移動のあとに直線 1 つ・2 ほか
    let mut shape = 0u8;
    for seg in path.segments() {
        budget.spend(cost::BOUNDS_SEGMENT)?;
        match seg {
            PathSeg::Move(p) => {
                if shape == 1 {
                    shape = 2;
                }
                pending = Some(t.map_or(p, |t| t.apply(p)));
                continue;
            }
            PathSeg::Quad(..) | PathSeg::Cubic(..) | PathSeg::ArcTo(..) => {
                curved = true;
                shape = 2;
            }
            PathSeg::Line(..) => shape = if shape == 0 && pending.is_some() { 1 } else { 2 },
            PathSeg::Close(..) => shape = 2,
        }
        pending = None;
        match t {
            Some(t) => {
                drawn = true;
                geom::add_bounds(&mut r, &geom::transform_seg(&seg, t));
            }
            None => {
                drawn = drawn || !matches!(seg, PathSeg::Close(..));
                geom::box32::cover(&mut r, &seg);
            }
        }
    }
    let tail = if obb { !drawn || curved } else { drawn };
    if let (true, Some(p)) = (tail, pending) {
        r.add(p);
    }
    Ok((r, shape == 1))
}

/// 使う塗り。
enum Painted {
    None,
    Color(Color),
    /// 塗りの参照先（グラデーションか pattern。指す節と代わりの色。木の終わりに解く。C3・C4）
    Gradient(u32, Option<Color>),
    NotYet(Later),
    /// marker の中身の文脈の塗り（0 付けた要素の塗り・1 線。計画が置き換える。C5）
    Context(u8),
}

/// 要素の塗り（use の中身の context-fill・context-stroke は use の塗りで。ほかの文脈の塗りは none）。
#[inline(never)]
fn paint(d: &Document<'_>, item: &WalkItem, p: CPaint, is_fill: bool, budget: &Budget<'_>) -> Result<Painted, Error> {
    let c = &item.computed;
    // 文脈の塗りは、使う側の種類（use の fill か stroke か）で解く（輪で切った塗りの辺を正しく見る。単位 3 の 3 回目の
    // レビュー）。use の塗りの currentColor は、描く要素（中身）の color で解く（Chrome と同じ。ADR-102）
    let context = matches!(p.kind, PAINT_CONTEXT_FILL | PAINT_CONTEXT_STROKE);
    let (p, node, side) = match (p.kind, item.context) {
        (PAINT_CONTEXT_FILL, Some(x)) => (x.fill, x.fill_node, true),
        (PAINT_CONTEXT_STROKE, Some(x)) => (x.stroke, x.stroke_node, false),
        // marker の中身の文脈の塗りは付けた要素の塗り（型紙は marker ごとに 1 つなので、計画が置き換える。C5）
        (PAINT_CONTEXT_FILL, None) if item.mode == MODE_MARKER => return Ok(Painted::Context(0)),
        (PAINT_CONTEXT_STROKE, None) if item.mode == MODE_MARKER => return Ok(Painted::Context(1)),
        (PAINT_CONTEXT_FILL | PAINT_CONTEXT_STROKE, None) => return Ok(Painted::None),
        _ => (p, item.node, is_fill),
    };
    Ok(match used_paint(d, node, &p, side, c.color, budget)? {
        // marker の中身の use の塗りが文脈の塗りなら、付けた要素の塗り（Chrome と同じ。C5 の 1 回目のレビュー）
        Used::ContextFill if item.mode == MODE_MARKER => Painted::Context(0),
        Used::ContextStroke if item.mode == MODE_MARKER => Painted::Context(1),
        Used::None | Used::ContextFill | Used::ContextStroke => Painted::None,
        Used::Color(col) => Painted::Color(col),
        Used::Server(t) => {
            let pattern = d.xml.node(t).is_some_and(|x| x.local.of(d.input) == b"pattern");
            if context {
                // 文脈の塗りのグラデーション・pattern は文脈の要素の座標系と箱（Chrome）：まだ描かない（G。ADR-142）
                Painted::NotYet(if pattern { Later::Pattern } else { Later::Gradient })
            } else {
                let fb = (p.fallback == crate::style::computed::FALLBACK_COLOR).then(|| p.used_color(c.color));
                Painted::Gradient(t, fb)
            }
        }
        // 輪で取り除いた塗り：参照先の種類の名で断る
        Used::Cut(t) => {
            if d.xml.node(t).is_some_and(|x| x.local.of(d.input) == b"pattern") {
                Painted::NotYet(Later::Pattern)
            } else {
                Painted::NotYet(Later::Gradient)
            }
        }
    })
}

/// 付ける図形の marker の参照先（XML の節）と、付けた要素の文脈の塗り（marker がなければ None。積み上げの枠を小さくするため
/// 分ける。C5）。
#[inline(never)]
#[allow(clippy::type_complexity, reason = "参照先と文脈の塗りの組")]
fn marker_targets(
    d: &Document<'_>,
    item: &WalkItem,
    local: &[u8],
    in_clip: bool,
    fill: &Painted,
    stroke: &Painted,
    budget: &Budget<'_>,
) -> Result<([u32; 3], Option<[(u8, [f64; 4]); 2]>), Error> {
    let c = &item.computed;
    let mut mark_targets = [crate::xml::NONE; 3];
    // marker の要素のない文書では url を引かない（木を作る段の見積もりは marker の要素のある文書でだけ数える。C5 の 2 回目の
    // レビュー）。marker の中身の図形にも付ける（入れ子の marker：Chrome と同じ。輪は参照の段が切り、use の中身が受け継ぐ輪は計画の歩きが同じ型紙へ二度降りずに止める。ADR-162）
    if d.refs.weights.markers > 0 && crate::doc::refs::markable(local) && !in_clip {
        for (k, x) in mark_targets.iter_mut().enumerate() {
            *x = crate::doc::walk::used_marker(d, item.node, &c.markers, k, budget)?;
        }
    }
    let marked = mark_targets.iter().any(|&t| t != crate::xml::NONE);
    let mark_ctx = if marked {
        // line の塗りと太さ 0 の線は描かないが、文脈の塗りには使う（C5 の 1 回目のレビュー）
        let line_fill = if local == b"line" { paint(d, item, c.fill, true, budget)? } else { Painted::None };
        let zero_stroke = if c.stroke_width > 0.0 { Painted::None } else { paint(d, item, c.stroke, false, budget)? };
        let stroke = if c.stroke_width > 0.0 { stroke } else { &zero_stroke };
        let eff = |cp: CPaint| match (cp.kind, item.context) {
            (PAINT_CONTEXT_FILL, Some(x)) => x.fill,
            (PAINT_CONTEXT_STROKE, Some(x)) => x.stroke,
            _ => cp,
        };
        let f = if local == b"line" { &line_fill } else { fill };
        Some([context_of(d, f, &eff(c.fill)), context_of(d, stroke, &eff(c.stroke))])
    } else {
        None
    };
    Ok((mark_targets, mark_ctx))
}

/// marker の中身の文脈の塗りの種類と色（付けた要素の塗り `p` と、その計算した値 `cp`。C5）。
fn context_of(d: &Document<'_>, p: &Painted, cp: &CPaint) -> (u8, [f64; 4]) {
    use crate::tree::{CTX_COLOR, CTX_CURRENT, CTX_GRADIENT, CTX_NONE, CTX_PATTERN};
    match p {
        Painted::Color(_) if cp.current != 0 => (CTX_CURRENT, [0.0; 4]),
        Painted::Color(col) => (CTX_COLOR, with_opacity(*col, 1.0)),
        Painted::Gradient(t, _) => {
            (if server_later(d, *t) == Later::Pattern { CTX_PATTERN } else { CTX_GRADIENT }, [0.0; 4])
        }
        Painted::NotYet(Later::Pattern) => (CTX_PATTERN, [0.0; 4]),
        Painted::NotYet(_) => (CTX_GRADIENT, [0.0; 4]),
        // marker の中身の付けた要素の文脈の塗り：外の marker の文脈で解く（入れ子の marker）
        Painted::Context(0) => (crate::tree::CTX_OUTER_FILL, [0.0; 4]),
        Painted::Context(_) => (crate::tree::CTX_OUTER_STROKE, [0.0; 4]),
        Painted::None => (CTX_NONE, [0.0; 4]),
    }
}

/// f32 に丸める（Chrome の objectBoundingBox の箱。ADR-154）。
fn f32x(v: f64) -> f32 {
    v as f32
}

/// circle・ellipse の objectBoundingBox の f32 の箱（中心 − 半径と半径の 2 倍を f32 で。Chrome と同じ。ADR-154）。
fn round_box(cx: f64, cy: f64, rx: f64, ry: f64) -> [f32; 4] {
    let (rx, ry) = (f32x(rx), f32x(ry));
    [f32x(cx) - rx, f32x(cy) - ry, rx * 2.0, ry * 2.0]
}

/// 「使われたら断る」の印（印にできない種類はここで断る。ADR-150）。
fn later_or(l: Later) -> Result<u32, Error> {
    crate::tree::later_mark(l).ok_or(Error::Unsupported(Unsupported { feature: Feature::NotYet(l), position: None }))
}

/// 塗りの参照先の種類の「まだ描かない」の印（pattern か、グラデーション）。
fn server_later(d: &Document<'_>, t: u32) -> Later {
    if d.xml.node(t).is_some_and(|x| x.local.of(d.input) == b"pattern") { Later::Pattern } else { Later::Gradient }
}

/// 色に不透明度を掛けた節の色（r・g・b は 0〜255、α は 0〜1）。
fn with_opacity(c: Color, opacity: f64) -> [f64; 4] {
    [f64::from(c.r), f64::from(c.g), f64::from(c.b), f64::from(c.a) * opacity]
}

/// 属性の長さ（単位のない数も受ける。書いていない・壊れた値・解けない長さは None）と、読めた長さの単位が % か。
fn attr_length(
    d: &Document<'_>,
    at: NodePlace,
    name: &[u8],
    c: &Computed,
    base: &Base,
    axis: Axis,
    budget: &Budget<'_>,
) -> Result<(Option<f64>, bool), Error> {
    let Some(v) = d.length_attr(at.root, at.node, name, budget)? else { return Ok((None, false)) };
    let metric = Metric { font: c.font_size, line: c.line_height, vertical: c.vertical, base };
    let x = crate::style::computed::attr_px(v, Span::new(0, v.len()), &metric, axis, budget)?;
    Ok(x.map_or((None, false), |x| (x.px, x.relative)))
}

/// 置き場の範囲（命令と座標）。
type Ranges = ([u32; 2], [u32; 2]);

/// 宣言ごとの幾何（パスのデータ・points）を読む（2 度目からは置き場の範囲を返す）。空なら None でなく長さ 0 の範囲。
fn geometry_slot(
    d: &Document<'_>,
    keys: &[DeclKey],
    slots: &mut MVec<'_, DeclSlot>,
    out: &mut Out<'_>,
    key: &DeclKey,
    budget: &Budget<'_>,
) -> Result<Option<Ranges>, Error> {
    let Some(i) = find_key(keys, key, budget)? else { return Ok(Some(([0, 0], [0, 0]))) };
    if let Some(s) = slots.get(i)
        && s.done != 0
    {
        return Ok(Some((s.a, s.b)));
    }
    let (v0, c0) = (out.verbs.len(), out.coords.len());
    read_geometry(d, key, &mut out.verbs, &mut out.coords, &mut out.scratch, &mut out.points, false, budget)?;
    let r = (range_of(v0, out.verbs.len())?, range_of(c0, out.coords.len())?);
    if let Some(s) = slots.get_mut(i) {
        *s = DeclSlot { a: r.0, b: r.1, done: 1, pct: 0, pad: [0; 2] };
    }
    Ok(Some(r))
}

/// 宣言 `key` の幾何を読んで `verbs`・`coords` に足す（`f32` なら数を Chrome の積み方で読み、点を足すたびに f32 に丸める：照明の
/// 中身の箱だけ。M4 の単位 E2d）。`scratch`・`points` は一時の置き場。
#[allow(clippy::too_many_arguments, reason = "置き場の欄を分けて渡す")]
pub(in crate::tree) fn read_geometry<'b>(
    d: &Document<'_>,
    key: &DeclKey,
    verbs: &mut MVec<'b, u8>,
    coords: &mut MVec<'b, f64>,
    scratch: &mut MVec<'_, u8>,
    points: &mut MVec<'_, Point>,
    f32: bool,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let bufs = d.bufs();
    let buf = bufs.of(key.src);
    let span = Span::new(key.start as usize, key.end as usize);
    match key.kind {
        KEY_D_ATTR => {
            let mut pw = PathWriter::new(verbs, coords);
            path::path_data_as(span.of(buf), &mut pw, f32, budget)?;
        }
        KEY_D_CSS => {
            // path("…") の文字列の escape を解いてから読む
            let mut v = Values::new(buf, span, budget_ref(budget));
            let f = v.next()?;
            let s = v.next()?;
            if f.kind == Tk::Function && ident_is(buf, f.inner, f.escaped, b"path") && s.kind == Tk::Str {
                scratch.clear();
                if s.escaped {
                    for ch in decode_string(buf, s.inner, budget) {
                        let (b, k) = crate::css::select::utf8_pub(ch?);
                        scratch.append_slice(b.get(..k).unwrap_or(&[]))?;
                    }
                } else {
                    scratch.append_slice(s.inner.of(buf))?;
                }
                let text = scratch.as_slice();
                let mut pw = PathWriter::new(verbs, coords);
                path::path_data_as(text, &mut pw, f32, budget)?;
            }
        }
        _ => {
            points.clear();
            if path::points_as(span.of(buf), points, f32, budget)? {
                let mut pw = PathWriter::new(verbs, coords);
                let pts = points.as_slice();
                // 点が 1 つの polyline は移動だけ（描かないが marker の頂点になる）、polygon は移動と閉じる区間（長さ 0 の閉じた
                // 部分パス：線の端を描く）。Chrome と同じ（C5 の 1 回目のレビュー）
                if !pts.is_empty() {
                    for (k, &p) in pts.iter().enumerate() {
                        budget.spend(cost::OP_STEP)?;
                        if k == 0 {
                            pw.move_to(p)?;
                        } else {
                            pw.line_to(p)?;
                        }
                    }
                    if key.kind == KEY_POLYGON {
                        pw.close()?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// feImage の参照先の型紙の中の % の長さ（M4 の単位 E1c。ADR-209 (1)(e)）：Chrome 158 は、参照先の描く要素（箱を作る要素。
/// visibility: hidden・大きさ 0 の図形も）のどれかに % の長さがあると、参照先を「表示の領域 → 部分領域」の写しで描く。数える
/// のは要素の種類ごとの幾何（rect の x・y・width・height・rx・ry、circle の cx・cy・r、ellipse の cx・cy・rx・ry、image の x・y・
/// width・height：計算した値の単位。use の x・y と、入れ子の svg・use の中の symbol の x・y・width・height：属性の単位（たどる段の
/// `rel_vp`。use の CSS の x・y の % は数えず、属性の % は CSS が上書きしても数える）。line の x1・y1・x2・y2：[`visit`] が読む
/// とき）と、図形の計算した stroke-width・stroke-dasharray・stroke-dashoffset（受け継いだものも。線がなくても）。描く木に入る
/// `text` は、% を書いていなくても、空でも、隠れていても数える（Chrome 159 の実測。M5 の単位 T）。
/// 見つけたら、開いている群（型紙の根まで上がる）に印を付ける。
///
/// 戻りは、印のために先に読んだ破線の並び（読んだときだけ。[`visit`] は線を作るときにこれを使い、鍵を 2 度引かない：見積もりは
/// 図形ごとに鍵の引きを 2 回まで数える。破線の並びは宣言ごとに 1 度だけ読むので、線のない図形で読んでも見積もりの内）。
/// 型紙の中でなければ何もしない。[`visit`] のスタックの枠を増やさないよう別の関数にする。
#[inline(never)]
fn mark_relative(
    d: &Document<'_>,
    item: &WalkItem,
    local: &[u8],
    keys: &[DeclKey],
    slots: &mut MVec<'_, DeclSlot>,
    out: &mut Out<'_>,
    budget: &Budget<'_>,
) -> Result<Option<[u32; 2]>, Error> {
    if out.vbox_need == 0 {
        return Ok(None);
    }
    let c = &item.computed;
    let pct = c.geo.pct;
    let any = |ks: &[usize]| {
        ks.iter().any(|&k| {
            pct & 1u16.checked_shl(k as u32).unwrap_or(0) != 0
                || c.geo.calc_pct & crate::style::computed::calc_group(k) != 0
        })
    };
    let mut rel = item.rel_vp
        || match local {
            b"rect" => any(&[G_X, G_Y, G_WIDTH, G_HEIGHT, G_RX, G_RY]),
            b"circle" => any(&[G_CX, G_CY, G_R]),
            b"ellipse" => any(&[G_CX, G_CY, G_RX, G_RY]),
            b"image" => any(&[G_X, G_Y, G_WIDTH, G_HEIGHT]),
            b"text" => true,
            _ => false,
        };
    let mut dash_read = None;
    if matches!(local, b"rect" | b"circle" | b"ellipse" | b"line" | b"polyline" | b"polygon" | b"path") {
        let l = &c.line;
        rel = rel || c.sw_is_pct != 0 || l.dash_offset.relative();
        // 破線の並びは宣言ごとに 1 度だけ読む（線のない図形でも：% があるかは読んだ結果の覚えから）
        if !rel && l.dash_src != DASH_NONE {
            let (r, p) = dash_slot(d, keys, slots, out, &DeclKey::new(l.dash_src, l.dash, KEY_DASH), budget)?;
            dash_read = Some(r);
            rel = p;
        }
    }
    if rel && let Some(o) = out.open.as_mut_slice().last_mut() {
        o.vall |= VALL_REL;
    }
    Ok(dash_read)
}

/// 宣言ごとの破線の並び（解かない長さ。負の長さを含むか読めなければ長さ 0 の範囲：実線）。
fn dash_slot(
    d: &Document<'_>,
    keys: &[DeclKey],
    slots: &mut MVec<'_, DeclSlot>,
    out: &mut Out<'_>,
    key: &DeclKey,
    budget: &Budget<'_>,
) -> Result<([u32; 2], bool), Error> {
    let Some(i) = find_key(keys, key, budget)? else { return Ok(([0, 0], false)) };
    if let Some(s) = slots.get(i)
        && s.done != 0
    {
        return Ok((s.a, s.pct != 0));
    }
    let bufs = d.bufs();
    let buf = bufs.of(key.src);
    let start = out.dashes.len();
    let math_at = MathAt::shape(d.media_size.is_some(), true);
    let mut v =
        Values::new(buf, Span::new(key.start as usize, key.end as usize), budget_ref(budget)).with_math(math_at);
    let mut ok = !v.eat_ident(b"none")?;
    let (mut pct, mut math) = (false, false);
    while ok && !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        match v.length(true)?.and_then(|l| v.not_negative(l)) {
            Some(l) if l.value.is_finite() => {
                pct = pct || l.unit == crate::values::Unit::Percent || v.is_relative();
                math = math || v.is_computed();
                if !math {
                    out.dashes.push(l)?;
                }
            }
            _ => ok = false,
        }
        if v.peek()?.kind == Tk::Comma {
            v.next()?;
        }
    }
    if !ok || math {
        out.dashes.truncate(start);
    }
    pct = pct && ok;
    let r = if ok && math { DASH_MATH } else { range_of(start, out.dashes.len())? };
    if let Some(s) = slots.get_mut(i) {
        *s = DeclSlot { a: r, b: [0, 0], done: 1, pct: u8::from(pct), pad: [0; 2] };
    }
    Ok((r, pct))
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
