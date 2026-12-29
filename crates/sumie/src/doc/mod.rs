//! 段 3：文書（architecture.md §4.3）。読む段の全体（xml → css → style → doc）をまとめ、[`Document`] を作る。
//!
//! 読む段は 1 本の道（ADR-70）：XML を数える → XML の節を作る → `<style>` を規則の並びに読む → 条件を照らしてカスケード
//! する → 報告をまとめる。道の全体を `Limits::parse_work`・`parse_bytes` を上限にした 1 つの `Budget` で払い、段の中では
//! 「数えてから作る」（XML の節・規則の並びは数えた容量で取る）。`estimate_parse` は同じ道を同じ上限で走らせて、払った手間・
//! 確保の山・持ち続ける量を返し（見積もりは実際とぴったり同じ）、`parse` は同じ道を走らせて結果を持つ。同じ道なので、
//! `estimate_parse` と `parse` は同じ誤りを返し（D2）、`estimate_parse` が通れば `parse` も通る（確保器の失敗と中止を除く）。

pub(crate) mod fonts;
pub(crate) mod ids;
pub(crate) mod needs;
pub(crate) mod refs;
pub(crate) mod size;
pub(crate) mod textflow;
pub(crate) mod walk;
pub(crate) mod weights;

use crate::budget::{Budget, Estimate};
use crate::cancel::Cancel;
use crate::cost;
use crate::css::decl::CALL_VAR;
use crate::css::matcher::Context;
use crate::css::sheet::{Sheet, SheetBuilder};
use crate::error::{Error, Stage};
use crate::limits::Limits;
use crate::mem::{Frozen, MVec};
use crate::report::{Report, ReportBuilder};
use crate::style::ParseOptions;
use crate::style::cascade::{
    DECL_UNSURE, SRC_INPUT, SRC_STORE, Styles, UNSURE_REGISTERED, WIDE_NONE, cascade, cascade_document, cascade_shadow,
    finish_shadow, finish_styles,
};
use crate::style::computed::Bufs;
use crate::style::cond::Env;
use crate::style::shadow::{ShadowKey, UseRoot};
use crate::style::subst;
use crate::xml::{self, KIND_ELEMENT, KIND_TEXT, NS_NONE, NS_SVG, XmlDoc};
use fonts::FontDefaults;
use ids::Ids;
pub use needs::Needs;
use refs::Refs;
pub use size::{PixelSize, Size};
use size::{SizeRule, VarSides, size_rule, var_side};

/// 読んだ文書（入力を借りる。名前と値は写さない）。
pub struct Document<'s> {
    pub(crate) input: &'s [u8],
    pub(crate) xml: XmlDoc,
    pub(crate) sheet: Sheet,
    pub(crate) styles: Styles,
    pub(crate) ids: Ids,
    pub(crate) refs: Refs,
    pub(crate) needs: Needs,
    /// 描く木に入りうる data: のラスターの画像と、href が `#` で始まる画像の要素と、data: のラスターの画像の feImage（文書の順。
    /// ADR-172・ADR-180・M4 の単位 C3）
    pub(crate) images: Frozen<u32>,
    pub(crate) size: SizeRule,
    pub(crate) limits: Limits,
    /// 既定の文字の大きさ（`StyleDefaults::font_size`。計算した値の `medium` と根の要素の親の文字の大きさ）
    pub(crate) font_size: f64,
    /// 書体の既定と、総称・代わりの書体の並び（文字のない文書では空）
    pub(crate) fonts: FontDefaults,
    /// `@media` と表示の領域の単位（vw など）に使う文書の大きさ（ADR-74 (7)。既定の文字の大きさで解いたもの）
    pub(crate) media_size: Option<(f64, f64)>,
    pub(crate) report: Report,
}

impl core::fmt::Debug for Document<'_> {
    /// 大きさだけを出す（入力と節を全部出すと、大きな文書で記録が膨らむ）。
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Document")
            .field("input_bytes", &self.input.len())
            .field("nodes", &self.xml.nodes.len())
            .field("held_bytes", &self.held_bytes())
            .finish_non_exhaustive()
    }
}

impl<'s> Document<'s> {
    /// この段までの警告・読まなかった参照。
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// ユーザー単位の大きさ（FR-OUT-01）。`None` は中身の外接矩形で決まる（木を作るまで決まらない。大きさは木から読む。
    /// ADR-63 (3)）。
    pub fn size(&self) -> Option<Size> {
        self.size.known()
    }

    /// 倍率 `scale` で描くときの画素の大きさ（f32 にしてから四捨五入・最小 1。resvg と同じ。ADR-78 (5)）。`None` は [`Document::size`] と同じ。倍率が有限で正でないか、
    /// 画素の数が u32 を超えれば `Invalid`（`Argument`）。
    pub fn pixel_size(&self, scale: f64) -> Result<Option<PixelSize>, Error> {
        match self.size.known() {
            Some(s) => Ok(Some(size::to_pixels(s, scale)?)),
            None => {
                // 倍率の誤りは大きさが決まらなくても返す
                size::to_pixels(Size { width: 1.0, height: 1.0 }, scale)?;
                Ok(None)
            }
        }
    }

    /// 描く木を作るのに要るもの（文字・画像。architecture.md §3.1）。フォントの集まりを渡していないか空なのに文字が
    /// あるか、画像のデコーダがないのにラスターの画像があるか、SVG の画像があれば、木を作る段が `Unsupported` を返す（文字の木は
    /// 作れるが、描く段がまだ `NotYet` で断る）。
    pub fn needs(&self) -> Needs {
        self.needs
    }

    /// 持ち続ける量（`Estimate::result_bytes` と同じ）。
    pub(crate) fn held_bytes(&self) -> u64 {
        [
            self.xml.bytes(),
            self.sheet.bytes(),
            self.styles.bytes(),
            self.ids.bytes(),
            self.refs.bytes(),
            self.images.bytes(),
            self.fonts.bytes(),
            self.report.bytes(),
        ]
        .iter()
        .fold(0u64, |a, &b| a.saturating_add(b))
    }
}

#[allow(dead_code, reason = "M1 の doc の単位と、木を作る段（tree）から使う")]
impl<'s> Document<'s> {
    pub(crate) fn input(&self) -> &'s [u8] {
        self.input
    }

    pub(crate) fn xml(&self) -> &XmlDoc {
        &self.xml
    }

    pub(crate) fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    pub(crate) fn styles(&self) -> &Styles {
        &self.styles
    }

    /// 文脈 `root`（影の根か NONE）の節 `node` の、長さの属性 `name` の値（書いていなければ None）。`var()` のある属性は展開した値で、
    /// 使うときに壊れた値は 0（`style::subst` の長さの属性）。
    pub(crate) fn length_attr(
        &self,
        root: u32,
        node: u32,
        name: &[u8],
        budget: &Budget<'_>,
    ) -> Result<Option<&[u8]>, Error> {
        if let Some(s) = self.styles.length_row(root, node, name, budget)? {
            return Ok(Some(if s.wide == WIDE_NONE { s.value.of(self.bufs().of(s.src)) } else { b"0" }));
        }
        match self.xml.node(node) {
            Some(n) => self.xml.attr(self.input, n, xml::NS_NONE, name, budget),
            None => Ok(None),
        }
    }

    /// [`Document::length_attr`] の値の置き場と範囲（書いていないか、使うときに壊れた値なら None）。
    pub(crate) fn length_spot(
        &self,
        node: u32,
        name: &[u8],
        budget: &Budget<'_>,
    ) -> Result<Option<(u8, xml::lex::Span)>, Error> {
        if let Some(s) = self.styles.length_row(xml::NONE, node, name, budget)? {
            return Ok((s.wide == WIDE_NONE).then_some((s.src, s.value)));
        }
        let Some(n) = self.xml.node(node) else { return Ok(None) };
        let a = self.xml.find_attr(self.input, n, xml::NS_NONE, name, budget)?;
        Ok(a.map(|a| (if a.flags & xml::FLAG_IN_STORE != 0 { SRC_STORE } else { SRC_INPUT }, a.value)))
    }

    /// 指定の値の置き場。
    pub(crate) fn bufs(&self) -> Bufs<'_> {
        value_bufs(&self.xml, self.input, &self.sheet, &self.styles)
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    pub(crate) fn ids(&self) -> &Ids {
        &self.ids
    }

    pub(crate) fn refs(&self) -> &Refs {
        &self.refs
    }
}

/// 指定の値の置き場。
pub(crate) fn value_bufs<'a>(doc: &'a XmlDoc, input: &'a [u8], sheet: &'a Sheet, styles: &'a Styles) -> Bufs<'a> {
    Bufs { input, store: doc.store.as_slice(), sheet: sheet.text.as_slice(), subst: styles.expanded.as_slice() }
}

/// 勘定の見張りの値（ファズと試験が見る。`parse_watch`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Watch {
    pub(crate) work: u64,
    pub(crate) peak: u64,
    /// 1 回の払いの最大と、返しすぎ
    pub(crate) max_spend: u64,
    pub(crate) over_released: bool,
    /// 数えた確保の合計（バイト）と回数（試験が、ヒープの確保の合計・回数と照らす）
    pub(crate) charged: u64,
    pub(crate) charges: u64,
}

impl Watch {
    /// 段を終えた Budget の勘定。
    pub(crate) fn of(budget: &Budget<'_>) -> Watch {
        let (charged, charges) = budget.charged();
        Watch {
            work: budget.work(),
            peak: budget.peak(),
            max_spend: budget.max_spend(),
            over_released: budget.over_released(),
            charged,
            charges,
        }
    }

    /// 同じ段の勘定を 2 つの Budget に分けたもの（どちらも同時に生きる。手間も山も和）。
    pub(crate) fn beside(&self, other: &Watch) -> Watch {
        Watch {
            work: self.work.saturating_add(other.work),
            peak: self.peak.saturating_add(other.peak),
            ..self.then(other)
        }
    }

    /// この段のあとに `next` の段を続けた勘定（手間は `next`、山は大きい方、確保の合計と回数は和。範囲の見積もりと描く段。
    /// M4 の単位 D2）。
    pub(crate) fn then(&self, next: &Watch) -> Watch {
        Watch {
            work: next.work,
            peak: self.peak.max(next.peak),
            max_spend: self.max_spend.max(next.max_spend),
            over_released: self.over_released || next.over_released,
            charged: self.charged.saturating_add(next.charged),
            charges: self.charges.saturating_add(next.charges),
        }
    }
}

/// 読む段の道。
fn pipeline<'s>(svg: &'s [u8], opts: &ParseOptions<'_>, budget: &Budget<'_>) -> Result<Document<'s>, Error> {
    opts.style.check()?;
    let budget = budget_ref(budget);
    let limits = &opts.limits;
    let counts = xml::count(svg, limits, budget, Stage::Parse)?;
    let doc = xml::build(svg, &counts, limits, budget, Stage::Parse)?;
    let (sheet, text) = read_sheets(&doc, svg, budget)?;
    // `@media` と vw などに使う大きさは既定の文字の大きさで解く（根の文字の大きさは `@media` に依りうる。ADR-74 (7)）
    let media_size = size_rule(&doc, svg, opts.style.font_size, [None; 2], budget)?;
    let env = Env {
        color_scheme: opts.style.color_scheme,
        size: media_size.known().map(|s| (s.width, s.height)),
        font_size: opts.style.font_size,
    };
    let Styled { styles, ids, size, media } = styled(&doc, svg, &sheet, &env, text, media_size, limits, budget)?;
    let refs = refs::build(&doc, svg, &sheet, &styles, &ids, opts.style.languages, budget)?;
    let (needs, images) = needs::needs(&doc, svg, &sheet, &styles, &refs, budget)?;
    let report = report(&doc, svg, &sheet, &styles, &refs, budget)?;
    let fonts = if needs.text { FontDefaults::copy_of(&opts.style, budget)? } else { FontDefaults::EMPTY };
    Ok(Document {
        input: svg,
        xml: doc,
        sheet,
        styles,
        ids,
        refs,
        needs,
        images,
        size,
        limits: opts.limits,
        font_size: opts.style.font_size,
        fonts,
        media_size: media,
        report,
    })
}

/// [`styled`] の結果：カスケード・id の表・文書の大きさと、`@media` と vw などに使った大きさ。
struct Styled {
    styles: Styles,
    ids: Ids,
    size: SizeRule,
    media: Option<(f64, f64)>,
}

/// カスケードと id の表と文書の大きさ（`media` は既定の文字の大きさで解いたもの）。`pipeline` の積み上げの枠を小さく保つため分ける。
#[allow(clippy::too_many_arguments, reason = "カスケードの文脈をまとめて渡す")]
#[inline(never)]
fn styled(
    doc: &XmlDoc,
    svg: &[u8],
    sheet: &Sheet,
    env: &Env,
    text: bool,
    media: SizeRule,
    limits: &Limits,
    budget: &Budget<'_>,
) -> Result<Styled, Error> {
    // 文書の大きさの em などは根の要素の文字の大きさで解く（usvg と同じ）
    let size = |styles: &Styles| -> Result<SizeRule, Error> {
        let root_font = root_font_size(doc, svg, sheet, styles, env.font_size, env.size, budget)?;
        if root_font == env.font_size { Ok(media) } else { size_rule(doc, svg, root_font, [None; 2], budget) }
    };
    // `var()` のある文書は、照らして展開した表を影の木まで 1 度に作る（use の中身は、use の場所の値に依る）
    if (sheet.calls | doc.calls) & CALL_VAR != 0 {
        let ids = Ids::build(doc, svg, budget)?;
        // 根の幅か高さが `var()` なら、大きさを先に決める
        let root = root_size(doc, svg, sheet, env, limits, budget)?;
        let media = root.as_ref().map_or(env.size, |r| r.size.known().map(|s| (s.width, s.height)));
        let env = Env { size: media, ..*env };
        let mut styles = var_styles(doc, svg, sheet, &env, text, &ids, limits, budget)?;
        let size = match root {
            Some(r) => {
                if r.unsure != 0 {
                    styles.unsure = 0;
                    styles.registered |= r.unsure & UNSURE_REGISTERED != 0;
                }
                r.size
            }
            None => size(&styles)?,
        };
        return Ok(Styled { styles, ids, size, media });
    }
    let styles = cascade(doc, svg, sheet, env, text, budget)?;
    let size = size(&styles)?;
    let ids = Ids::build(doc, svg, budget)?;
    let styles = shadow_styles(styles, doc, svg, sheet, env, &ids, budget)?;
    Ok(Styled { styles, ids, size, media: env.size })
}

/// 影の根の鍵・use ごとの影の根・照らす節（[`refs::layer_plan`]・[`refs::shadow_plan`]。文脈で照らし方の変わる規則がなければ
/// None）。
type ShadowPlan<'b> = (MVec<'b, ShadowKey>, MVec<'b, UseRoot>, Option<MVec<'b, u8>>);

/// use の中身の影の木を照らす計画（ADR-114 (8)）。
fn shadow_plan<'b>(
    doc: &XmlDoc,
    svg: &[u8],
    sheet: &Sheet,
    ids: &Ids,
    budget: &'b Budget<'b>,
) -> Result<Option<ShadowPlan<'b>>, Error> {
    let plan = match crate::css::matcher::contextual(sheet, budget)? {
        Context::None => return Ok(None),
        Context::Layers => {
            let (keys, uses, kept) = refs::layer_plan(doc, svg, ids, budget)?;
            (keys, uses, Some(kept))
        }
        Context::Match { lang } => {
            let (keys, uses) = refs::shadow_plan(doc, svg, sheet, ids, lang, budget)?;
            (keys, uses, None)
        }
    };
    Ok(if plan.0.is_empty() { None } else { Some(plan) })
}

/// use の中身の影の木を照らして `styles` に足す（ADR-114 (8)）。
fn shadow_styles(
    styles: Styles,
    doc: &XmlDoc,
    svg: &[u8],
    sheet: &Sheet,
    env: &Env,
    ids: &Ids,
    budget: &Budget<'_>,
) -> Result<Styles, Error> {
    let budget = budget_ref(budget);
    let Some((keys, uses, kept)) = shadow_plan(doc, svg, sheet, ids, budget)? else { return Ok(styles) };
    let (k, u, kept) = (keys.as_slice(), uses.as_slice(), kept.as_ref().map(MVec::as_slice));
    crate::style::cascade::add_shadow(styles, doc, svg, sheet, env, k, u, kept, budget)
}

/// 先に決めた根の大きさ。
struct RootSize {
    size: SizeRule,
    /// 値が決まらない宣言に依るか（[`DECL_UNSURE`] の印）
    unsure: u8,
}

/// 根の幅か高さが `var()` の文書の大きさ（どちらも `var()` でなければ None）。`--w` は、まだ決まっていない大きさを 0 × 0 とみて照らした
/// 規則で決まる（`@media (min-width:1px)` の中の `--w` は効かず、`(max-width:1px)` の中は効く。Chrome 159 で測った）。
#[inline(never)]
fn root_size(
    doc: &XmlDoc,
    svg: &[u8],
    sheet: &Sheet,
    env: &Env,
    limits: &Limits,
    budget: &Budget<'_>,
) -> Result<Option<RootSize>, Error> {
    const SIDES: [&[u8]; 2] = [b"width", b"height"];
    let budget = budget_ref(budget);
    let Some(root) = doc.nodes.as_slice().first() else { return Ok(None) };
    let mut any = false;
    for name in SIDES {
        if let Some(a) = doc.find_attr(svg, root, xml::NS_NONE, name, budget)? {
            let buf = if a.flags & xml::FLAG_IN_STORE != 0 { doc.store.as_slice() } else { svg };
            any = any || subst::has_var(buf, a.value, budget)?;
        }
    }
    if !any {
        return Ok(None);
    }
    let env = Env { size: Some((0.0, 0.0)), ..*env };
    let mut vars = subst::Vars::new(budget);
    let raw = cascade_document(doc, svg, sheet, &env, false, Some(&mut vars), budget)?;
    let attrs = subst::AttrVars::read(doc, svg, &[], &mut vars, budget)?;
    let source = subst::Source {
        doc,
        input: svg,
        sheet: sheet.text.as_slice(),
        attrs: &attrs,
        text: false,
        viewport: true,
        limit: limits.expanded_bytes,
    };
    let (acc, text) = subst::expand_root(source, vars, &raw, budget)?;
    drop((raw, attrs));
    let mut styles = finish_styles(acc, subst::exact(text, budget)?, doc, svg, false, budget)?;
    styles.lengths = true;
    let font = root_font_size(doc, svg, sheet, &styles, env.font_size, env.size, budget)?;
    let bufs = value_bufs(doc, svg, sheet, &styles);
    let mut unsure = 0u8;
    let mut vars: VarSides = [None; 2];
    for (name, x) in SIDES.into_iter().zip(&mut vars) {
        let Some(s) = styles.length_row(xml::NONE, 0, name, budget)? else { continue };
        unsure |= s.pad[1] & DECL_UNSURE;
        let value = (s.wide == WIDE_NONE).then(|| s.value.of(bufs.of(s.src)));
        *x = Some(var_side(value, font, budget)?);
    }
    Ok(Some(RootSize { size: size_rule(doc, svg, font, vars, budget)?, unsure }))
}

/// `var()` のある文書のカスケード：宣言を照らして（`var()` のある宣言は展開を待つ印で置く）、文書の順に展開する。影の木の表も
/// 同じたどりの中で、参照先の書いてある場所の値から展開する。
#[allow(clippy::too_many_arguments, reason = "カスケードの文脈をまとめて渡す")]
#[inline(never)]
fn var_styles(
    doc: &XmlDoc,
    svg: &[u8],
    sheet: &Sheet,
    env: &Env,
    text: bool,
    ids: &Ids,
    limits: &Limits,
    budget: &Budget<'_>,
) -> Result<Styles, Error> {
    let budget = budget_ref(budget);
    let mut vars = subst::Vars::new(budget);
    let mut raw = cascade_document(doc, svg, sheet, env, text, Some(&mut vars), budget)?;
    let plan = shadow_plan(doc, svg, sheet, ids, budget)?;
    let shadow = match &plan {
        Some((keys, _, kept)) => {
            let kept = kept.as_ref().map(MVec::as_slice);
            Some(cascade_shadow(
                doc,
                svg,
                sheet,
                env,
                keys.as_slice(),
                kept,
                text,
                raw.nested,
                Some(&mut vars),
                budget,
            )?)
        }
        None => None,
    };
    let links = refs::subst_links(doc, svg, ids, budget)?;
    let attrs = subst::AttrVars::read(doc, svg, links.servers.as_slice(), &mut vars, budget)?;
    let source = subst::Source {
        doc,
        input: svg,
        sheet: sheet.text.as_slice(),
        attrs: &attrs,
        text,
        viewport: env.size.is_some(),
        limit: limits.expanded_bytes,
    };
    let table = shadow.as_ref().map(|(roots, raw)| subst::ShadowTable {
        roots: roots.as_slice(),
        raw,
        // `@layer` の順だけのための影の木では、外の親の箱は文書の照合で済んでいるとみる（`Scope::Merged`）
        outer: if plan.as_ref().is_some_and(|p| p.2.is_some()) { 0 } else { u8::MAX },
    });
    let uses = subst::Uses {
        links: links.uses.as_slice(),
        images: links.images.as_slice(),
        base: plan.as_ref().map_or(&[][..], |p| p.1.as_slice()),
        limit: limits.instances,
    };
    let out = subst::expand(source, vars, &mut raw, table, &uses, budget)?;
    let lengths = !attrs.is_empty();
    drop((raw, shadow, plan, links, attrs));
    let subst = subst::exact(out.text, budget)?;
    let mut styles = finish_styles(out.doc, subst, doc, svg, text, budget)?;
    styles.lengths = lengths;
    if out.roots.is_empty() {
        return Ok(styles);
    }
    finish_shadow(styles, out.roots, out.shadow, out.uses.as_slice(), out.copied, budget)
}

/// 根の要素の文字の大きさ（px）。計算した値と同じ求め方（`style::computed::compute`。言葉・em・%・rem は既定の文字の大きさ、
/// vw などは `@media` と同じ文書の大きさで解く。文書の 1 回目のレビュー）。
fn root_font_size(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    styles: &Styles,
    default: f64,
    media: Option<(f64, f64)>,
    budget: &Budget<'_>,
) -> Result<f64, Error> {
    use crate::style::computed::{Base, Computed, PropIds, compute};
    let initial = Computed::initial(default);
    let base = Base {
        default_font: default,
        root_font: default,
        root_line: initial.line_height,
        viewport: media,
        doc: media,
        outermost: true,
        content_sized: false,
    };
    let bufs = value_bufs(doc, input, sheet, styles);
    let c = compute(&initial, styles.of(0), &PropIds::new(), &bufs, &base, budget)?;
    Ok(c.font_size)
}

/// 前後の空白（XML と CSS の空白）を除く。読むバイトを塊ずつ払う（長い空白の値で中止を読む間が伸びない。文書の 1・5 回目の
/// レビュー）。
pub(crate) fn trim_ws<'a>(s: &'a [u8], budget: &Budget<'_>) -> Result<&'a [u8], Error> {
    let ws = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0C);
    let mut meter = crate::xml::lex::ScanMeter::new(0, s.len());
    let mut a = s.len();
    for (k, &c) in s.iter().enumerate() {
        meter.pay(budget, k)?;
        if !ws(c) {
            a = k;
            break;
        }
    }
    let mut b = a;
    let mut back = crate::xml::lex::ScanMeter::new(0, s.len().saturating_sub(a));
    for (k, &c) in s.iter().enumerate().skip(a).rev() {
        back.pay(budget, s.len().saturating_sub(k).saturating_sub(1))?;
        if !ws(c) {
            b = k.saturating_add(1);
            break;
        }
    }
    Ok(s.get(a..b).unwrap_or(&[]))
}

/// `s` の頭から、最初の `stop` の前まで（なければ全体）。読むバイトを塊ずつ払う。
pub(crate) fn head_until<'a>(s: &'a [u8], stop: u8, budget: &Budget<'_>) -> Result<&'a [u8], Error> {
    let mut meter = crate::xml::lex::ScanMeter::new(0, s.len());
    for (k, &c) in s.iter().enumerate() {
        meter.pay(budget, k)?;
        if c == stop {
            return Ok(s.get(..k).unwrap_or(&[]));
        }
    }
    Ok(s)
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// 文書の `<style>`（SVG の名前空間・`type` がないか空か `text/css`）を文書の順に規則の並びに読む。中身は子の文字と
/// CDATA をつないだもの。数えてから、数えた容量で読む。同じ走査で、文字（SVG の `text` の要素）のある文書かも見る。
fn read_sheets(doc: &XmlDoc, input: &[u8], budget: &Budget<'_>) -> Result<(Sheet, bool), Error> {
    let budget = budget_ref(budget);
    let mut scratch: MVec<'_, u8> = MVec::new(budget);
    let text;
    let counts = {
        let mut b = SheetBuilder::new(budget);
        text = each_style(doc, input, budget, &mut scratch, &mut |css, media, pos| b.add(css, media, pos))?;
        b.counts()
    };
    let mut b = SheetBuilder::with_counts(budget, &counts)?;
    each_style(doc, input, budget, &mut scratch, &mut |css, media, pos| b.add(css, media, pos))?;
    Ok((b.finish()?, text))
}

/// `<style>` を受ける口（中身・media 属性・位置）。
type StyleFn<'f> = &'f mut dyn FnMut(&[u8], Option<&[u8]>, u32) -> Result<(), Error>;

/// `<style>` ごとに（中身・media 属性・位置）を渡す。返すのは、SVG の `text` の要素があるか。
fn each_style(
    doc: &XmlDoc,
    input: &[u8],
    budget: &Budget<'_>,
    scratch: &mut MVec<'_, u8>,
    f: StyleFn<'_>,
) -> Result<bool, Error> {
    let nodes = doc.nodes.as_slice();
    let mut text = false;
    for n in nodes {
        budget.spend(cost::OP_STEP)?;
        text |= n.kind == KIND_ELEMENT && n.ns == NS_SVG && n.local.of(input) == b"text";
        if n.kind != KIND_ELEMENT || n.ns != NS_SVG || n.local.of(input) != b"style" {
            continue;
        }
        // `type` は空か `text/css`（大文字小文字を問わない。前後の空白は捨てない。Chrome と同じ）
        if let Some(t) = doc.attr(input, n, NS_NONE, b"type", budget)?
            && !(t.is_empty() || t.eq_ignore_ascii_case(b"text/css"))
        {
            continue;
        }
        scratch.clear();
        let mut c = n.first_child;
        while c != xml::NONE {
            budget.spend(cost::OP_STEP)?;
            let Some(k) = doc.node(c) else { break };
            if k.kind == KIND_TEXT {
                scratch.append_slice(doc.text(input, k))?;
            }
            c = k.next_sibling;
        }
        let media = doc.attr(input, n, NS_NONE, b"media", budget)?;
        f(scratch.as_slice(), media, n.pos)?;
    }
    Ok(text)
}

/// 規則の並びの覚え・カスケードの警告・参照の覚え（輪と読まなかった参照）を報告にする（数えた容量で）。
fn report(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    styles: &Styles,
    refs: &Refs,
    budget: &Budget<'_>,
) -> Result<Report, Error> {
    let budget = budget_ref(budget);
    let notes = sheet.notes.as_slice();
    let ref_notes = refs.notes.as_slice();
    let bufs = value_bufs(doc, input, sheet, styles);
    // 数える（覚えごとに払う）
    let mut unread = 0usize;
    let mut href_bytes = 0usize;
    let mut warns = styles.warnings.len();
    for n in notes {
        budget.spend(cost::OP_STEP)?;
        if n.unread != 0 {
            unread = unread.saturating_add(1);
            href_bytes = href_bytes.saturating_add(n.href.len());
        } else {
            warns = warns.saturating_add(1);
        }
    }
    for n in ref_notes {
        budget.spend(cost::OP_STEP)?;
        if n.unread != 0 {
            unread = unread.saturating_add(1);
            // escape を解いて載せるものは、解いた長さで数える（`\0` は U+FFFD の 3 バイトになり、生より長い。文書の 3 回目の
            // レビュー）
            let len = if n.escaped != 0 {
                let buf = bufs.of(n.src);
                let mut k = 0usize;
                for c in crate::css::lex::decode_string(buf, n.href, budget) {
                    k = k.saturating_add(crate::css::select::utf8_pub(c?).1);
                }
                k
            } else {
                n.href.len()
            };
            href_bytes = href_bytes.saturating_add(len);
        } else {
            warns = warns.saturating_add(1);
        }
    }
    let mut unknown = 0usize;
    unknown_elements(doc, input, budget, &mut |_| {
        unknown = unknown.saturating_add(1);
        Ok(())
    })?;
    let warns = warns.saturating_add(unknown);
    let mut r = ReportBuilder::with_capacity(budget, warns, unread, href_bytes)?;
    // 規則の並びの読まなかった参照の href は escape を解いて名前の置き場にある
    let names = sheet.names.as_slice();
    for n in notes {
        budget.spend(cost::OP_STEP)?;
        if n.unread != 0 {
            r.unread(n.href.of(names), u64::from(n.pos))?;
        } else {
            r.warn(n.kind, Some(u64::from(n.pos)))?;
        }
    }
    let mut scratch: MVec<'_, u8> = MVec::new(budget);
    for n in ref_notes {
        budget.spend(cost::OP_STEP)?;
        if n.unread != 0 {
            let buf = bufs.of(n.src);
            if n.escaped != 0 {
                // CSS の url の escape を解いた形で報告する（`@import` と同じ。文書の 1 回目のレビュー）
                scratch.clear();
                for c in crate::css::lex::decode_string(buf, n.href, budget) {
                    let (b, k) = crate::css::select::utf8_pub(c?);
                    scratch.append_slice(b.get(..k).unwrap_or(&[]))?;
                }
                r.unread(scratch.as_slice(), u64::from(n.pos))?;
                continue;
            }
            r.unread(n.href.of(buf), u64::from(n.pos))?;
        } else {
            r.warn(crate::report::WarningKind::ReferenceCycle, Some(u64::from(n.pos)))?;
        }
    }
    for w in styles.warnings.as_slice() {
        budget.spend(cost::OP_STEP)?;
        r.warn(w.kind, Some(u64::from(w.pos)))?;
    }
    unknown_elements(doc, input, budget, &mut |pos| {
        r.warn(crate::report::WarningKind::UnknownElement, Some(u64::from(pos)))
    })?;
    r.finish()
}

/// SVG 1.1・SVG 2 の要素の名前（大文字小文字を区別する）。
fn svg_element(local: &[u8]) -> bool {
    matches!(
        local,
        b"a" | b"altGlyph"
            | b"altGlyphDef"
            | b"altGlyphItem"
            | b"animate"
            | b"animateColor"
            | b"animateMotion"
            | b"animateTransform"
            | b"circle"
            | b"clipPath"
            | b"color-profile"
            | b"cursor"
            | b"defs"
            | b"desc"
            | b"discard"
            | b"ellipse"
            | b"feBlend"
            | b"feColorMatrix"
            | b"feComponentTransfer"
            | b"feComposite"
            | b"feConvolveMatrix"
            | b"feDiffuseLighting"
            | b"feDisplacementMap"
            | b"feDistantLight"
            | b"feDropShadow"
            | b"feFlood"
            | b"feFuncA"
            | b"feFuncB"
            | b"feFuncG"
            | b"feFuncR"
            | b"feGaussianBlur"
            | b"feImage"
            | b"feMerge"
            | b"feMergeNode"
            | b"feMorphology"
            | b"feOffset"
            | b"fePointLight"
            | b"feSpecularLighting"
            | b"feSpotLight"
            | b"feTile"
            | b"feTurbulence"
            | b"filter"
            | b"font"
            | b"font-face"
            | b"font-face-format"
            | b"font-face-name"
            | b"font-face-src"
            | b"font-face-uri"
            | b"foreignObject"
            | b"g"
            | b"glyph"
            | b"glyphRef"
            | b"hkern"
            | b"image"
            | b"line"
            | b"linearGradient"
            | b"marker"
            | b"mask"
            | b"metadata"
            | b"missing-glyph"
            | b"mpath"
            | b"path"
            | b"pattern"
            | b"polygon"
            | b"polyline"
            | b"radialGradient"
            | b"rect"
            | b"script"
            | b"set"
            | b"stop"
            | b"style"
            | b"svg"
            | b"switch"
            | b"symbol"
            | b"text"
            | b"textPath"
            | b"title"
            | b"tref"
            | b"tspan"
            | b"use"
            | b"view"
            | b"vkern"
    )
}

/// 知らない要素と `foreignObject` の位置を文書の順に渡す（FR-ST-02・ADR-113 (4)）：SVG の名前空間で SVG 1.1・2 の要素の
/// 表にない要素と `foreignObject` を要素ごとに 1 度。その子は見ない。ほかの名前空間の要素は渡さず、その子も見ない（作図
/// ソフトの要素の中）。親をたどって戻るので積み上げは要らない。
fn unknown_elements(
    doc: &XmlDoc,
    input: &[u8],
    budget: &Budget<'_>,
    f: &mut dyn FnMut(u32) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut cur = if doc.nodes.is_empty() { xml::NONE } else { 0 };
    while cur != xml::NONE {
        budget.spend(cost::OP_STEP)?;
        let Some(n) = doc.node(cur) else { break };
        let mut descend = n.kind == KIND_ELEMENT;
        if n.kind == KIND_ELEMENT {
            if n.ns != NS_SVG {
                descend = false;
            } else {
                let local = n.local.of(input);
                if local == b"foreignObject" || !svg_element(local) {
                    f(n.pos)?;
                    descend = false;
                }
            }
        }
        // 次の節：子（降りるなら）か、自分か祖先の次の兄弟
        if descend && n.first_child != xml::NONE {
            cur = n.first_child;
            continue;
        }
        let mut at = cur;
        cur = xml::NONE;
        while at != xml::NONE {
            budget.spend(cost::OP_STEP)?;
            let Some(k) = doc.node(at) else { break };
            if k.next_sibling != xml::NONE {
                cur = k.next_sibling;
                break;
            }
            at = k.parent;
        }
    }
    Ok(())
}

/// 読む段の見積もり（architecture.md §3）。読む段の道を `parse` と同じ上限で走らせ、払った手間・確保の山・持ち続ける量を
/// 返す（ADR-70）。
pub(crate) fn estimate_parse(svg: &[u8], opts: &ParseOptions<'_>, cancel: &dyn Cancel) -> Result<Estimate, Error> {
    let budget = Budget::new(Stage::Parse, opts.limits.parse_work, opts.limits.parse_bytes, cancel);
    let doc = pipeline(svg, opts, &budget)?;
    Ok(Estimate { work: budget.work(), peak_bytes: budget.peak(), result_bytes: doc.held_bytes() })
}

/// 読む（architecture.md §3）。
pub(crate) fn parse<'s>(svg: &'s [u8], opts: &ParseOptions<'_>, cancel: &dyn Cancel) -> Result<Document<'s>, Error> {
    parse_watch(svg, opts, cancel, &mut Watch::default())
}

/// [`parse`] と同じで、勘定の見張りの値を `watch` に書く。
pub(crate) fn parse_watch<'s>(
    svg: &'s [u8],
    opts: &ParseOptions<'_>,
    cancel: &dyn Cancel,
    watch: &mut Watch,
) -> Result<Document<'s>, Error> {
    let budget = Budget::new(Stage::Parse, opts.limits.parse_work, opts.limits.parse_bytes, cancel);
    let r = pipeline(svg, opts, &budget);
    *watch = Watch::of(&budget);
    r
}

#[cfg(test)]
mod tests;
