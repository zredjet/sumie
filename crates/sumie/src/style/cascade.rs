//! カスケード（FR-ST-09・ADR-66 (3)・architecture.md §4.2）。要素ごとに、プロパティごとの指定の値（勝った宣言の値の
//! 字句の範囲）を決める。
//!
//! 弱い順：プレゼンテーション属性 ＜ 規則（層の順位・詳細度・規則の順・宣言の順） ＜ `style` 属性 ＜ 規則の `!important`
//! （層は逆の順。層のない規則がいちばん弱い） ＜ `style` 属性の `!important`。壊れた値の宣言は勝たない（無視して警告）。
//! 規則の宣言は、照合の前に 1 度だけ確かめる。値は計算した値を求めるとき（木を作る段）に文脈で読み直す。
//!
//! 幾何のプロパティ（x・y・width・height・r・rx・ry・cx・cy・d）のプレゼンテーション属性は、それを幾何に使う要素でだけ
//! 読む（`text` の `x` などは別の意味の属性）。SVG の名前空間の要素だけに指定の値を持つ。

use crate::budget::Budget;
use crate::cost;
use crate::css::decl::{Decl, Item, parse_declarations};
use crate::css::lex::{Lexer, decode};
use crate::css::matcher::{MatchSink, Matcher};
use crate::css::select::NONE;
use crate::css::sheet::{COND_MEDIA, COND_SUPPORTS_IMPORT, Sheet};
use crate::error::Error;
use crate::mem::{Frozen, MVec, Plain, stable_sort};
use crate::report::WarningKind;
use crate::style::cond::{Env, Tri, media, supports, supports_import};
use crate::style::props::{
    Kind, PROPS, PropertyId, SYNTHESIS_LONGHANDS, TEXT_PROPS, VARIANT_LONGHANDS, lookup, lookup_css, prop,
};
use crate::style::shadow::{Shadow, ShadowKey, ShadowRoot, UseRoot, subtree_end};
use crate::style::text;
use crate::style::text_values::TextAttrTable;
use crate::style::valid::{Ctx, Wide, font_parts, valid, wide};
use crate::xml::lex::Span;
use crate::xml::{FLAG_IN_STORE, NS_NONE, NS_SVG, Node, XmlDoc};

/// 値の置き場。
pub(crate) const SRC_INPUT: u8 = 0;
pub(crate) const SRC_STORE: u8 = 1;
pub(crate) const SRC_SHEET: u8 = 2;

/// どこから来た宣言か（`transform` の書き方が違う）。
pub(crate) const ORIGIN_ATTR: u8 = 0;
pub(crate) const ORIGIN_RULE: u8 = 1;
pub(crate) const ORIGIN_STYLE: u8 = 2;

/// 指定の値（勝った宣言）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Specified {
    pub(crate) node: u32,
    /// 値の字句の範囲（`src` の置き場の中）
    pub(crate) value: Span,
    pub(crate) prop: u16,
    pub(crate) src: u8,
    pub(crate) origin: u8,
    /// CSS の全体の言葉（0 なし、1 inherit、2 initial、3 unset。`revert-layer` の宣言は勝たないので持たない）
    pub(crate) wide: u8,
    pub(crate) pad: [u8; 3],
}

impl Plain for Specified {}

/// カスケードの結果。
#[derive(Debug)]
pub(crate) struct Styles {
    /// 節の番号の順、同じ節はプロパティの番号の順
    pub(crate) specs: Frozen<Specified>,
    /// 節ごとの `specs` の始まり（節の数 ＋ 1）
    pub(crate) index: Frozen<u32>,
    /// 警告（種類と位置）
    pub(crate) warnings: Frozen<Warn>,
    /// 値の分からない `@supports` の条件の規則の宣言が初めて効いた要素（なければ NONE。木を作る段が NotYet で断る。
    /// 分からない条件の中で層の名前を書いた文書は根の 0。影の木で効いたものも。単位 3 の 8 回目のレビュー）
    pub(crate) unsure: u32,
    /// 入れ子の svg などの大きさの印（`unsure` にはもう入れてある）
    nested: NestedSize,
    /// 飾りの線を書いた要素があるか
    pub(crate) decor: bool,
    /// use の中身の影の木の指定の値（ADR-114 (8)。文脈で照らし方の変わる規則がなければ空）
    pub(crate) shadow: Shadow,
    /// 文字だけに効くプロパティ（[`TEXT_PROPS`]）と、まとめから分けた文字の長い名前を持つか（`text` の要素のある文書）
    pub(crate) text: bool,
    /// 文字の段が読む属性の場所（`text` でなければ空）
    pub(crate) attrs: TextAttrTable,
}

impl Styles {
    pub(crate) fn bytes(&self) -> u64 {
        self.specs
            .bytes()
            .saturating_add(self.index.bytes())
            .saturating_add(self.warnings.bytes())
            .saturating_add(self.shadow.bytes())
            .saturating_add(self.attrs.bytes())
    }

    /// 影の根 `root`（NONE なら文書）の文脈の、節の指定の値（部分木の外の節は文書のもの）。
    pub(crate) fn of_in(&self, root: u32, node: u32) -> &[Specified] {
        if root == NONE {
            return self.of(node);
        }
        self.shadow.of(root, node).unwrap_or_else(|| self.of(node))
    }

    /// 節の指定の値。
    pub(crate) fn of(&self, node: u32) -> &[Specified] {
        let ix = self.index.as_slice();
        let a = ix.get(node as usize).copied().unwrap_or(0) as usize;
        let b = ix.get((node as usize).saturating_add(1)).copied().unwrap_or(0) as usize;
        self.specs.as_slice().get(a..b).unwrap_or(&[])
    }
}

/// 入れ子の svg・use・symbol に CSS で書いた幅と高さは、子の `inherit` だけが使う。値の分からない条件の規則で決まったものは、
/// どこかの要素が幅か高さを `inherit` で受けるときだけ「分からない」とする。
#[derive(Debug, Clone, Copy)]
struct NestedSize {
    /// 分からない条件の規則で決まった、入れ子の svg などの大きさの最初の要素（なければ NONE）
    unsure: u32,
    /// 幅か高さを `inherit` で受ける要素がある
    inherited: bool,
}

impl NestedSize {
    const EMPTY: NestedSize = NestedSize { unsure: NONE, inherited: false };

    /// 分からないとする要素（なければ NONE）。
    fn node(self) -> u32 {
        if self.inherited { self.unsure } else { NONE }
    }
}

/// 文書の順で先の節（NONE は「なし」）。
fn first_node(a: u32, b: u32) -> u32 {
    if a == NONE || (b != NONE && b < a) { b } else { a }
}

/// 警告。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Warn {
    pub(crate) pos: u32,
    pub(crate) kind: WarningKind,
    pub(crate) pad: u16,
}

impl Plain for Warn {}

/// 規則の宣言を前に確かめた結果。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct DeclInfo {
    prop: u16,
    wide: u8,
    ok: u8,
    /// `font` のまとめの長い名前の範囲・`background` のまとめの色の範囲（`fonts` の番号。ほかは NONE）
    font: u32,
}

/// `background-image` の画像の層の印を求めた印（`pad[0]` の上の位。下の位は画像の層の印 `valid::IMAGE_GRADIENT`・
/// `IMAGE_DATA`・`IMAGE_FUNCTION`。まとめから分けたものは値の範囲を置かない）。
pub(crate) const BG_IMAGE_FROM_SHORTHAND: u8 = 0x80;

/// 値の分からない `@supports` の条件の規則の宣言の印（`pad[1]`）。
pub(crate) const DECL_UNSURE: u8 = 1;

/// `all` の全体の言葉から置いた宣言の印（`pad[2]`）。
pub(crate) const FROM_ALL: u8 = 1;

/// 縦書きの組で決めた大きさの印（`pad[2]`）：論理の大きさを書いた要素の `block-size` の所に縦書きの幅、`inline-size` の所に
/// 縦書きの高さの勝ちを置く（[`Out::vertical_sizes`]）。
pub(crate) const VERTICAL_SIZE: u8 = 2;

/// 条件の値（`cond_ok` と規則の `active`）：偽・真・分からない（分からない規則は真とみなして照らし、宣言に印を付ける）。
const COND_FALSE: u8 = 0;
const COND_TRUE: u8 = 1;
const COND_UNKNOWN: u8 = 2;

/// CSS の箱のプロパティ（`Kind::CssBox`）の値が初期の値と同じ絵にならない印（`pad[0]`。宣言ごとに 1 度だけ求める。ADR-103）。
pub(crate) const BOX_ON: u8 = 1;

/// CSS の箱のプロパティの宣言の印（同じ絵にならなければ [`BOX_ON`]）。
/// `offset` のまとめが道（関数か url）を持つ印（`pad[0]`。宣言ごとに 1 度だけ求める：要素ごとに読み直すと、木を作る段の
/// 見積もりを超えた。単位 3 の 7 回目のレビュー）。
pub(crate) const OFFSET_PATH: u8 = 1;

/// 宣言ごとに 1 度だけ求める印：CSS の箱のプロパティ（同じ絵にならなければ [`BOX_ON`]）と、`offset` の道（[`OFFSET_PATH`]）。
fn box_flag(id: PropertyId, text: &[u8], value: Span, budget: &Budget<'_>) -> Result<Option<u8>, Error> {
    match prop(id) {
        Some(p) if p.name == b"offset" => {
            let cx = crate::style::valid::Ctx { attr: false, unitless: false, viewport: true };
            let path = crate::style::valid::offset_form(text, value, cx, budget)?.unwrap_or(true);
            Ok(Some(if path { OFFSET_PATH } else { 0 }))
        }
        Some(p) => match p.kind {
            crate::style::props::Kind::CssBox(rule) => {
                // 確かめは済んでいる（壊れた値は候補にならない）。同じ絵にならなければ BOX_ON
                let cx = crate::style::valid::Ctx { attr: false, unitless: false, viewport: true };
                let same = crate::style::valid::css_box(rule, text, value, cx, budget)?.is_some_and(|b| b.plain());
                Ok(Some(if same { 0 } else { BOX_ON }))
            }
            _ => Ok(None),
        },
        None => Ok(None),
    }
}

/// `font` のまとめを長い名前に分けた範囲（宣言ごとに 1 度だけ求める）。順は FONT_LONGHANDS の初めの 7 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct FontRec {
    spans: [Span; 7],
    /// 書いた長い名前のビット
    present: u8,
    pad: [u8; 3],
}

impl Plain for FontRec {}

impl FontRec {
    /// `background` のまとめの最後の層の色の範囲（`spans[0]`。色があれば `present` の 1）と画像の層の印（`pad[0]`。
    /// `valid::IMAGE_GRADIENT`・`IMAGE_DATA`。ADR-99 (4)・ADR-101・ADR-102）。
    fn background(b: crate::style::valid::Background) -> FontRec {
        let mut r = FontRec::default();
        if let Some(c) = b.color {
            r.spans[0] = c;
            r.present = 1;
        }
        r.pad[0] = b.image;
        r
    }

    /// `mask`・`-webkit-mask` のまとめの頭の層の画像（`spans[0]`。書けば `present` の 1）と mode（`spans[1]`。`present` の 2）、
    /// 層が 2 つ以上の印（`pad[0]` の [`MASK_LAYERS`]。ADR-136）。
    fn mask(m: crate::style::valid::MaskParts) -> FontRec {
        let mut r = FontRec::default();
        if let Some(sp) = m.image {
            r.spans[0] = sp;
            r.present |= 1;
        }
        if let Some(sp) = m.mode {
            r.spans[1] = sp;
            r.present |= 2;
        }
        if m.layers > 1 || m.math {
            r.pad[0] = MASK_LAYERS;
        }
        if m.unsure || m.math {
            r.pad[0] |= MASK_UNSURE;
        }
        r
    }

    /// `font-variant`・`font-synthesis` のまとめの長い名前ごとのバイト（`spans` の頭の 2 つに詰める）。
    fn bytes(b: [u8; 5]) -> FontRec {
        let mut r = FontRec::default();
        let [a, b, c, d, e] = b;
        r.spans[0] = Span { start: u32::from_le_bytes([a, b, c, d]), end: u32::from(e) };
        r
    }

    /// [`FontRec::bytes`] で詰めた `k` 番目のバイト。
    fn byte(&self, k: usize) -> u8 {
        let [a, b, c, d] = self.spans[0].start.to_le_bytes();
        [a, b, c, d, self.spans[0].end as u8].get(k).copied().unwrap_or(0)
    }

    /// 長い名前の `background-image` の画像の層の印・文字の値のバイト（`pad[0]`）。
    fn image(flags: u8) -> FontRec {
        let mut r = FontRec::default();
        r.pad[0] = flags;
        r
    }

    fn of(p: &crate::style::valid::FontParts) -> FontRec {
        let parts = [p.style, p.variant, p.weight, p.stretch, p.size, p.line_height, p.family];
        let mut r = FontRec::default();
        for (k, x) in parts.iter().enumerate() {
            if let (Some(sp), Some(slot)) = (x, r.spans.get_mut(k)) {
                *slot = *sp;
                r.present |= 1u8.checked_shl(k as u32).unwrap_or(0);
            }
        }
        r
    }
}

/// mask のまとめの層が 2 つ以上か、位置・大きさに数学の関数がある（[`FontRec::mask`]。分けた `mask-image` は宣言の値の全体を
/// 持つ：まだ描かない。ADR-137）。
const MASK_LAYERS: u8 = 1;

/// mask のまとめを確かめずに受けた（引数を確かめない画像の関数（グラデーション・image-set・light-dark() など）か、位置と大きさの
/// 数学の関数がある。Chrome は捨てうる）。分けた `mask-mode` に [`MASK_MODE_UNSURE`] を置き、勝てば mask の要素を指す要素は
/// まだ描かない（ADR-139・ADR-140）。
const MASK_UNSURE: u8 = 2;

/// 分けた `mask-mode` の `pad[0]` の印：確かめずに受けたまとめから来た（[`MASK_UNSURE`]）。
pub(crate) const MASK_MODE_UNSURE: u8 = 1;

/// `font` が決める長い名前（初めの 7 つは FontRec の順。残りは `font` が初期の値にするもの）。
/// 文字のない文書では `font-variant` をまとめのまま持ち、文字のある文書では [`VARIANT_LONGHANDS`] に分ける。
const FONT_LONGHANDS: [&[u8]; 11] = [
    b"font-style",
    b"font-variant",
    b"font-weight",
    b"font-stretch",
    b"font-size",
    b"line-height",
    b"font-family",
    b"font-size-adjust",
    b"font-kerning",
    b"font-feature-settings",
    b"font-variation-settings",
];

/// 文字の値の、宣言ごとに 1 度だけ読むバイト（1 バイトの値は `pad[0]`、`font-variant`・`font-synthesis` のまとめは長い名前の順）。
fn text_rec(id: PropertyId, s: &[u8], value: Span, cx: Ctx, budget: &Budget<'_>) -> Result<Option<FontRec>, Error> {
    Ok(match prop(id).map(|p| p.kind) {
        Some(Kind::Byte(rule)) => text::byte(rule, s, value, cx, budget)?.map(FontRec::image),
        Some(Kind::FontVariant) => text::font_variant(s, value, budget)?.map(|v| FontRec::bytes(v.bytes())),
        Some(Kind::FontSynthesis) => {
            text::font_synthesis(s, value, budget)?.map(|[a, b, c]| FontRec::bytes([a, b, c, 0, 0]))
        }
        _ => None,
    })
}

impl Plain for DeclInfo {}

/// 勝ち負けを決める鍵（大きい方が勝つ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
struct Key {
    tier: u8,
    layer: u32,
    spec: u32,
    order: u32,
    idx: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Slot {
    set: u8,
    pad: [u8; 3],
    key_tier: u32,
    key_layer: u32,
    key_spec: u32,
    key_order: u32,
    key_idx: u32,
    spec: Specified,
}

impl Plain for Slot {}

impl Slot {
    fn key(&self) -> Key {
        Key {
            tier: self.key_tier as u8,
            layer: self.key_layer,
            spec: self.key_spec,
            order: self.key_order,
            idx: self.key_idx,
        }
    }
}

/// `Specified::wide` の値。
pub(crate) const WIDE_NONE: u8 = 0;
pub(crate) const WIDE_INHERIT: u8 = 1;
pub(crate) const WIDE_INITIAL: u8 = 2;
pub(crate) const WIDE_UNSET: u8 = 3;
/// `revert-layer`（候補にしない。弱い宣言に戻す）
const WIDE_REVERT_LAYER: u8 = 4;
/// `revert`（SVG の既定の規則に戻す。既定の規則のあるプロパティ（[`UA_RULED`]）だけに残し、ほかは `unset` にして置く。
/// 使う側は「書いていない」と同じに扱う。ADR-116 (1)）
pub(crate) const WIDE_REVERT: u8 = 5;

/// SVG の既定の規則（Chrome の svg.css）が値を決めるプロパティ：根でない要素の `transform-origin: 0 0`、入れ子の svg・
/// symbol などの `overflow: hidden`、
/// `text` の `white-space: nowrap`（使う側（`style::text`）が見る。M5 の単位 S）。
const UA_RULED: [&[u8]; 6] =
    [b"transform-origin", b"overflow", b"overflow-x", b"overflow-y", b"white-space-collapse", b"text-wrap-mode"];

const fn wide_code(w: Option<Wide>) -> u8 {
    match w {
        None => WIDE_NONE,
        Some(Wide::Inherit) => WIDE_INHERIT,
        Some(Wide::Initial) => WIDE_INITIAL,
        Some(Wide::Unset) => WIDE_UNSET,
        Some(Wide::Revert) => WIDE_REVERT,
        Some(Wide::RevertLayer) => WIDE_REVERT_LAYER,
    }
}

/// アニメーションの要素（`fill` 属性は時の扱いで、塗りではない）。
fn animation(local: &[u8]) -> bool {
    matches!(local, b"animate" | b"animateMotion" | b"animateTransform" | b"animateColor" | b"set" | b"discard")
}

/// 幾何のプロパティのプレゼンテーション属性を、この要素で読むか（`outer` は外側の svg か）。use・symbol・入れ子の svg の
/// width・height は XML の属性で、CSS のプロパティにしない（SVG 2 の geometry・Chrome と同じ。木を作る段が属性として読む。
/// Chrome は `use` の写しの symbol だけ、その属性か use の属性を計算した値にも持つ：子の `inherit` が受けないのは既知の差）。
fn geometry_ok(local: &[u8], name: &[u8], outer: bool) -> bool {
    match name {
        b"x" | b"y" => matches!(local, b"rect" | b"image" | b"foreignObject" | b"svg" | b"use" | b"symbol"),
        b"width" | b"height" => matches!(local, b"rect" | b"image" | b"foreignObject") || (outer && local == b"svg"),
        b"r" => local == b"circle",
        b"cx" | b"cy" => matches!(local, b"circle" | b"ellipse"),
        b"rx" | b"ry" => matches!(local, b"rect" | b"ellipse"),
        b"d" => local == b"path",
        _ => true,
    }
}

/// カスケードの準備（条件・規則ごとに当てるか・層の順位・宣言の確かめ）。文書の全体と影の木で同じものを使う。
struct Prep<'b> {
    /// 規則ごとの条件の値（`COND_*`）
    active: MVec<'b, u8>,
    /// まとめた層ごとの順位
    ranks: MVec<'b, u32>,
    /// 文字だけに効く値も持つか（[`Styles::text`]）
    text: bool,
    /// 分からない条件の中で層の名前を書いた文書は 0（根）。ほかは NONE
    unsure: u32,
    viewport: bool,
    warns: MVec<'b, Warn>,
    infos: MVec<'b, DeclInfo>,
    fonts: MVec<'b, FontRec>,
}

/// 範囲ごとに足していく結果。
struct Acc<'b> {
    specs: MVec<'b, Specified>,
    index: MVec<'b, u32>,
    warns: MVec<'b, Warn>,
    unsure: u32,
    nested: NestedSize,
    /// 飾りの線を書いた要素があるか
    pub(crate) decor: bool,
}

/// カスケードする範囲の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// 文書
    Doc,
    /// `use` の写し（参照先ごと）
    Use,
    /// `use` の写し（外側の参照先が中の参照先を兼ねる。[`crate::css::matcher::Context::Layers`]）
    Merged,
}

/// カスケードする。`env` は条件を照らす環境（明暗と文書の大きさ）、`text` は文字（`text` の要素）のある文書か。
pub(crate) fn cascade(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    env: &Env,
    text: bool,
    budget: &Budget<'_>,
) -> Result<Styles, Error> {
    let budget = budget_ref(budget);
    let mut prep = prepare(sheet, env, text, budget)?;
    let nodes = doc.nodes.len();
    let mut matcher = Matcher::new(doc, input, sheet, prep.active.as_slice(), budget, true)?;
    let acc = Acc {
        specs: MVec::new(budget),
        index: MVec::with_capacity(budget, nodes.saturating_add(1))?,
        warns: core::mem::replace(&mut prep.warns, MVec::new(budget)),
        unsure: prep.unsure,
        nested: NestedSize::EMPTY,
        decor: false,
    };
    let out = cascade_scope(&prep, doc, input, sheet, &mut matcher, None, acc, Scope::Doc, budget)?;
    drop(matcher);
    // 指定の値をぴったりの容量に写す（伸ばしながら集めたので）
    let mut exact: MVec<'_, Specified> = MVec::with_capacity(budget, out.specs.len())?;
    exact.append_slice(out.specs.as_slice())?;
    let mut w: MVec<'_, Warn> = MVec::with_capacity(budget, out.warns.len())?;
    w.append_slice(out.warns.as_slice())?;
    let attrs = if text { TextAttrTable::read(doc, input, budget)? } else { TextAttrTable::empty(budget) };
    Ok(Styles {
        specs: exact.freeze(),
        index: out.index.freeze(),
        warnings: w.freeze(),
        unsure: first_node(out.unsure, out.nested.node()),
        nested: out.nested,
        decor: out.decor,
        shadow: Shadow::empty(budget),
        text,
        attrs,
    })
}

/// 影の根の鍵 `keys`（参照先と言語。鍵の順）ごとに、参照先の部分木を影の木として照らし直して `styles` に足す（`uses` は
/// use ごとの中身の影の根の表。`kept` があれば、外側の参照先の根が中の参照先を兼ね、印のある節だけを照らす。警告は文書の
/// 照合で出したものだけ。ADR-114 (8)）。
#[allow(clippy::too_many_arguments, reason = "カスケードの文脈をまとめて渡す")]
pub(crate) fn add_shadow(
    styles: Styles,
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    env: &Env,
    keys: &[ShadowKey],
    uses: &[UseRoot],
    kept: Option<&[u8]>,
    budget: &Budget<'_>,
) -> Result<Styles, Error> {
    let budget = budget_ref(budget);
    let prep = prepare(sheet, env, styles.text, budget)?;
    let mut matcher = Matcher::new(doc, input, sheet, prep.active.as_slice(), budget, true)?;
    let kind = if let Some(kept) = kept {
        matcher.only(kept);
        Scope::Merged
    } else {
        Scope::Use
    };
    let mut roots: MVec<'_, ShadowRoot> = MVec::with_capacity(budget, keys.len())?;
    let mut acc = Acc {
        specs: MVec::new(budget),
        index: MVec::new(budget),
        warns: MVec::new(budget),
        unsure: NONE,
        nested: styles.nested,
        decor: styles.decor,
    };
    for k in keys {
        budget.spend(cost::OP_STEP)?;
        let end = subtree_end(doc, k.node, budget)?;
        let at = acc.index.len() as u32;
        acc = cascade_scope(&prep, doc, input, sheet, &mut matcher, Some((k.node, end, k.lang)), acc, kind, budget)?;
        roots.push(ShadowRoot { node: k.node, end, index: at, lang: k.lang })?;
    }
    drop(matcher);
    drop(prep);
    let (nested, decor) = (acc.nested, acc.decor);
    let unsure = first_node(first_node(styles.unsure, acc.unsure), nested.node());
    // 影の木だけで効く箱のプロパティの警告を、文書の警告に重ねずに足す（文書の箱の警告は要素の順＝位置の順。単位 B の
    // 1 回目のレビュー）
    let warnings = merge_box_warnings(&styles.warnings, &mut acc.warns, budget)?;
    let mut exact: MVec<'_, Specified> = MVec::with_capacity(budget, acc.specs.len())?;
    exact.append_slice(acc.specs.as_slice())?;
    let mut index: MVec<'_, u32> = MVec::with_capacity(budget, acc.index.len())?;
    index.append_slice(acc.index.as_slice())?;
    drop(acc);
    let mut table: MVec<'_, UseRoot> = MVec::with_capacity(budget, uses.len())?;
    table.append_slice(uses)?;
    let shadow = Shadow { roots: roots.freeze(), specs: exact.freeze(), index: index.freeze(), uses: table.freeze() };
    Ok(Styles { unsure, nested, decor, shadow, warnings, ..styles })
}

/// 文書の警告 `doc` に、影の木の箱のプロパティの警告 `extra` のうち、文書にない位置のものを位置の順に 1 度ずつ足す。
fn merge_box_warnings(
    doc: &Frozen<Warn>,
    extra: &mut MVec<'_, Warn>,
    budget: &Budget<'_>,
) -> Result<Frozen<Warn>, Error> {
    let budget = budget_ref(budget);
    stable_sort(budget, extra.as_mut_slice(), |a, b| a.pos < b.pos)?;
    let mut have: MVec<'_, u32> = MVec::new(budget);
    for w in doc.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if w.kind == WarningKind::IgnoredProperty {
            have.push(w.pos)?;
        }
    }
    stable_sort(budget, have.as_mut_slice(), |a, b| a < b)?;
    let mut out: MVec<'_, Warn> = MVec::new(budget);
    out.append_slice(doc.as_slice())?;
    let mut last = None;
    for w in extra.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if last == Some(w.pos) {
            continue;
        }
        last = Some(w.pos);
        let k = crate::mem::lower_bound_try(budget, have.as_slice(), |&x| Ok(x < w.pos))?;
        if have.get(k) == Some(&w.pos) {
            continue;
        }
        out.push(*w)?;
    }
    let mut exact: MVec<'_, Warn> = MVec::with_capacity(budget, out.len())?;
    exact.append_slice(out.as_slice())?;
    Ok(exact.freeze())
}

/// カスケードの準備をする。
fn prepare<'b>(sheet: &Sheet, env: &Env, has_text: bool, budget: &'b Budget<'b>) -> Result<Prep<'b>, Error> {
    let text = sheet.text.as_slice();
    // 条件を照らす（外の条件まで含めて真か。外の条件は中の条件より前にあるので、順に 1 度ずつ）
    let nconds = sheet.conds.len();
    let mut cond_ok: MVec<'_, u8> = MVec::with_capacity(budget, nconds)?;
    for c in sheet.conds.as_slice() {
        budget.spend(cost::OP_STEP)?;
        let outer = if c.parent == NONE { COND_TRUE } else { cond_ok.get(c.parent as usize).copied().unwrap_or(0) };
        let own = if outer == COND_FALSE {
            Tri::False
        } else {
            match c.kind {
                COND_MEDIA => {
                    if media(text, c.text, env, budget)? {
                        Tri::True
                    } else {
                        Tri::False
                    }
                }
                COND_SUPPORTS_IMPORT => supports_import(text, c.text, sheet.ns_table(c), budget)?,
                _ => supports(text, c.text, sheet.ns_table(c), budget)?,
            }
        };
        let v = match own {
            Tri::False => COND_FALSE,
            Tri::Unknown => COND_UNKNOWN,
            Tri::True => outer,
        };
        cond_ok.push(v)?;
    }
    // 規則ごとに当てるか（分からない条件の規則も照らす）
    let mut active: MVec<'_, u8> = MVec::with_capacity(budget, sheet.rules.len())?;
    for r in sheet.rules.as_slice() {
        budget.spend(cost::OP_STEP)?;
        let v = if r.cond == NONE { COND_TRUE } else { cond_ok.get(r.cond as usize).copied().unwrap_or(0) };
        active.push(v)?;
    }
    // 層の順位（真の条件の所で名前を書いた順）。分からない条件の中で層の名前を書けば、層の順が条件で変わりうるので、文書
    // ごと断る印を付ける
    let ranks = sheet.layer_ranks(cond_ok.as_slice(), budget)?;
    let mut unsure = NONE;
    for l in sheet.layers.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if l.cond != NONE && cond_ok.get(l.cond as usize).copied() == Some(COND_UNKNOWN) {
            unsure = 0;
            break;
        }
    }
    // 表示の領域の単位（vw など）は文書の大きさが決まるときだけ読める
    let viewport = env.size.is_some();
    // 規則の宣言を 1 度だけ確かめる（宣言は規則の順に続いて並ぶ。規則の外の宣言はない）
    let mut warns: MVec<'_, Warn> = MVec::new(budget);
    let mut infos: MVec<'_, DeclInfo> = MVec::with_capacity(budget, sheet.decls.len())?;
    infos.resize_to(sheet.decls.len(), DeclInfo { prop: u16::MAX, wide: 0, ok: 0, font: NONE })?;
    let mut fonts: MVec<'_, FontRec> = MVec::new(budget);
    let font_id = lookup(b"font", false);
    let background_id = lookup(b"background", false);
    let background_image_id = lookup(b"background-image", false);
    let short = Shorthands::new();
    for (ri, r) in sheet.rules.as_slice().iter().enumerate() {
        // 当たらない規則（条件が偽）の宣言は確かめない（警告も出さない）
        if active.get(ri).copied().unwrap_or(0) == 0 {
            budget.spend(cost::OP_STEP)?;
            continue;
        }
        for k in r.decls.start..r.decls.end {
            budget.spend(cost::OP_STEP)?;
            let Some(d) = sheet.decls.as_slice().get(k as usize) else { continue };
            let mut info = check_decl(text, d, ORIGIN_RULE, viewport, budget)?;
            if info.prop != u16::MAX && info.ok == 0 {
                warns.push(Warn { pos: r.pos, kind: WarningKind::InvalidValue, pad: 0 })?;
            }
            // `font` のまとめは長い名前の範囲を、`background` のまとめは色の範囲を、宣言ごとに 1 度だけ求める（当たった要素
            // ごとに求め直すと、要素の数 × 値の長さの手間になる。単位 3 の 3 回目のレビュー）
            if Some(info.prop) == font_id && info.ok != 0 && info.wide == WIDE_NONE {
                let cx = Ctx { attr: false, unitless: false, viewport };
                if let Some(p) = font_parts(text, d.value, cx, budget)? {
                    info.font = fonts.len() as u32;
                    fonts.push(FontRec::of(&p))?;
                }
            }
            if Some(info.prop) == background_id
                && info.ok != 0
                && info.wide == WIDE_NONE
                && let Some(c) = crate::style::valid::background_color(text, d.value, budget)?
            {
                info.font = fonts.len() as u32;
                fonts.push(FontRec::background(c))?;
            }
            // mask のまとめの画像と mode も宣言ごとに 1 度だけ
            if info.ok != 0
                && info.wide == WIDE_NONE
                && let Some(rec) = short.mask_rec(info.prop, text, d.value, false, budget)?
            {
                info.font = fonts.len() as u32;
                fonts.push(rec)?;
            }
            // 長い名前の `background-image` の画像の層の印も宣言ごとに 1 度だけ求める（木を作る段で読み直さない：読み直すと
            // 木を作る段の見積もりに入らない。単位 3 の 5 回目のレビュー）
            if Some(info.prop) == background_image_id
                && info.ok != 0
                && info.wide == WIDE_NONE
                && let Some(flags) = crate::style::valid::image_list(text, d.value, false, budget)?
            {
                info.font = fonts.len() as u32;
                fonts.push(FontRec::image(flags))?;
            }
            // CSS の箱のプロパティの印も宣言ごとに 1 度だけ
            if info.ok != 0
                && info.wide == WIDE_NONE
                && let Some(flag) = box_flag(info.prop, text, d.value, budget)?
            {
                info.font = fonts.len() as u32;
                fonts.push(FontRec::image(flag))?;
            }
            // 文字の値のバイトも宣言ごとに 1 度だけ（文字のある文書だけ）
            if has_text && info.ok != 0 && info.wide == WIDE_NONE {
                let cx = Ctx { attr: false, unitless: prop(info.prop).is_some_and(|p| p.unitless), viewport };
                if let Some(rec) = text_rec(info.prop, text, d.value, cx, budget)? {
                    info.font = fonts.len() as u32;
                    fonts.push(rec)?;
                }
            }
            if let Some(x) = infos.get_mut(k as usize) {
                *x = info;
            }
        }
    }
    Ok(Prep { active, ranks, text: has_text, unsure, viewport, warns, infos, fonts })
}

/// 範囲（`scope`。[`Matcher::run`] と同じ）の指定の値を決めて `acc` に足す（`index` には範囲の節の数 ＋ 1 の始まりを
/// 足す。`kind` は文書か `use` の写しか：[`Scope`]）。
#[allow(clippy::too_many_arguments, reason = "カスケードの文脈をまとめて渡す")]
fn cascade_scope<'b>(
    prep: &Prep<'b>,
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    matcher: &mut Matcher<'_, 'b>,
    scope: Option<(u32, u32, u32)>,
    acc: Acc<'b>,
    kind: Scope,
    budget: &'b Budget<'b>,
) -> Result<Acc<'b>, Error> {
    let (lo, hi) = scope.map_or((0, doc.nodes.len() as u32), |(r, e, _)| (r, e));
    let idx_base = acc.index.len();
    // 文字だけに効くプロパティの場所は、文字のある文書だけが持つ
    let slots = if prep.text { PROPS.len().saturating_add(TEXT_PROPS.len()) } else { PROPS.len() };
    let mut out = Out {
        short: Shorthands::new(),
        text: prep.text,
        doc,
        input,
        sheet,
        infos: prep.infos.as_slice(),
        fonts: prep.fonts.as_slice(),
        ranks: prep.ranks.as_slice(),
        active: prep.active.as_slice(),
        rule_unsure: false,
        unsure: acc.unsure,
        nested: acc.nested,
        decor: acc.decor,
        viewport: prep.viewport,
        budget,
        slots: MVec::with_capacity(budget, slots)?,
        touched: MVec::with_capacity(budget, slots)?,
        cur: NONE,
        specs: acc.specs,
        index: acc.index,
        warns: acc.warns,
        base: lo,
        idx_base,
        kind,
        box_bits: MVec::with_capacity(budget, hi.saturating_sub(lo) as usize)?,
        physical: [Slot::empty(); 2],
        logical: false,
    };
    out.box_bits.resize_to(hi.saturating_sub(lo) as usize, 0)?;
    out.slots.resize_to(slots, Slot::empty())?;
    matcher.run(scope, &mut out)?;
    out.finish_element()?;
    // 残りの節の始まり（終わりの印を含めて範囲の節の数 ＋ 1）
    let n = out.specs.len() as u32;
    let last = idx_base.saturating_add(hi.saturating_sub(lo) as usize);
    let skipped = out.skipped();
    while out.index.len() <= last {
        budget.spend(cost::OP_STEP)?;
        let end = out.index.len() == last;
        out.index.push(if end { n } else { n | skipped })?;
    }
    let Out { specs, index, warns, unsure, nested, decor, .. } = out;
    Ok(Acc { specs, index, warns, unsure, nested, decor })
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// 宣言の名前（escape を解く）でプロパティを引く。
pub(crate) fn decl_prop(text: &[u8], d: &Decl, budget: &Budget<'_>) -> Result<Option<PropertyId>, Error> {
    budget.spend(cost::LOOKUP)?;
    if d.name_escaped == 0 {
        return Ok(lookup_css(d.name.of(text)));
    }
    // 名前は NAME_MAX バイトの内の ASCII（表のどの名前もそう）
    let mut buf = [0u8; crate::style::props::NAME_MAX];
    let mut n = 0usize;
    for c in decode(text, d.name) {
        let Some(b) = u8::try_from(c).ok().filter(u8::is_ascii) else { return Ok(None) };
        let Some(x) = buf.get_mut(n) else { return Ok(None) };
        *x = b;
        n = n.saturating_add(1);
    }
    Ok(lookup_css(buf.get(..n).unwrap_or(&[])))
}

/// 出どころ `origin`（規則か `style` 属性）の宣言の名前と値を確かめる（知らない名前は prop が u16::MAX）。
fn check_decl(text: &[u8], d: &Decl, origin: u8, viewport: bool, budget: &Budget<'_>) -> Result<DeclInfo, Error> {
    let Some(id) = decl_prop(text, d, budget)? else {
        return Ok(DeclInfo { prop: u16::MAX, wide: 0, ok: 0, font: NONE });
    };
    let w = wide(text, d.value, budget)?;
    let ok = match (w, prop(id)) {
        (Some(_), _) => true,
        (None, Some(p)) => {
            let cx = Ctx { attr: false, unitless: p.unitless_in(origin), viewport };
            valid(p.kind, text, d.value, cx, budget)?
        }
        (None, None) => false,
    };
    Ok(DeclInfo { prop: id, wide: wide_code(w), ok: u8::from(ok), font: NONE })
}

impl Slot {
    /// 決まった候補の場所。
    fn of(key: Key, spec: Specified) -> Slot {
        Slot {
            set: 1,
            pad: [0; 3],
            key_tier: u32::from(key.tier),
            key_layer: key.layer,
            key_spec: key.spec,
            key_order: key.order,
            key_idx: key.idx,
            spec,
        }
    }

    const fn empty() -> Slot {
        Slot {
            set: 0,
            pad: [0; 3],
            key_tier: 0,
            key_layer: 0,
            key_spec: 0,
            key_order: 0,
            key_idx: 0,
            spec: Specified {
                node: 0,
                value: Span { start: 0, end: 0 },
                prop: 0,
                src: 0,
                origin: 0,
                wide: 0,
                pad: [0; 3],
            },
        }
    }
}

/// まとめのプロパティの長い名前の番号（表を 1 度だけ引く。CSS の 4 回目のレビュー）。
#[derive(Debug, Clone, Copy)]
struct Shorthands {
    font: Option<PropertyId>,
    font_longhands: [Option<PropertyId>; 11],
    markers: [Option<PropertyId>; 3],
    background: Option<PropertyId>,
    background_color: Option<PropertyId>,
    background_image: Option<PropertyId>,
    /// `mask`・`-webkit-mask` と、分けた長い名前
    mask: Option<PropertyId>,
    webkit_mask: Option<PropertyId>,
    mask_image: Option<PropertyId>,
    mask_mode: Option<PropertyId>,
    /// `font-variant`・`font-synthesis` の長い名前と、`font` が戻す `font-optical-sizing`、`white-space`・`text-decoration` の
    /// 効く部分の名前（文字のある文書だけが使う）
    variants: [Option<PropertyId>; 5],
    synthesis: [Option<PropertyId>; 3],
    optical: Option<PropertyId>,
    collapse: Option<PropertyId>,
    wrap: Option<PropertyId>,
    decoration: Option<PropertyId>,
    /// `width`・`height` と、縦書きで幅・高さになる論理の名前（`block-size`・`inline-size` と `-webkit-` の別名の順）
    sizes: [Option<PropertyId>; 2],
    crossed: [[Option<PropertyId>; 2]; 2],
    writing_mode: Option<PropertyId>,
}

impl Shorthands {
    fn new() -> Shorthands {
        Shorthands {
            font: lookup(b"font", false),
            font_longhands: FONT_LONGHANDS.map(|n| lookup(n, false)),
            markers: [b"marker-start".as_slice(), b"marker-mid", b"marker-end"].map(|n| lookup(n, false)),
            background: lookup(b"background", false),
            background_color: lookup(b"background-color", false),
            background_image: lookup(b"background-image", false),
            mask: lookup(b"mask", false),
            webkit_mask: lookup(b"-webkit-mask", false),
            mask_image: lookup(b"mask-image", false),
            mask_mode: lookup(b"mask-mode", false),
            variants: VARIANT_LONGHANDS.map(|n| lookup(n, false)),
            synthesis: SYNTHESIS_LONGHANDS.map(|n| lookup(n, false)),
            optical: lookup(b"font-optical-sizing", false),
            collapse: lookup(b"white-space-collapse", false),
            wrap: lookup(b"text-wrap-mode", false),
            decoration: lookup(b"text-decoration-line", false),
            sizes: [b"width".as_slice(), b"height"].map(|n| lookup(n, false)),
            crossed: [
                [b"block-size".as_slice(), b"-webkit-logical-height"],
                [b"inline-size", b"-webkit-logical-width"],
            ]
            .map(|x| x.map(|n| lookup(n, false))),
            writing_mode: lookup(b"writing-mode", false),
        }
    }

    /// 幅か高さ（縦書きの組の論理の名前も）。
    fn is_size(&self, id: PropertyId) -> bool {
        self.sizes.iter().chain(self.crossed.iter().flatten()).any(|&x| x == Some(id))
    }

    /// まとめの `mask`・`-webkit-mask` の頭の層の画像と mode（宣言ごとに 1 度だけ求める。`-webkit-mask` は箱の言葉が違う。
    /// `attr`（プレゼンテーション属性）なら単位のない数も受ける）。
    fn mask_rec(
        &self,
        id: PropertyId,
        s: &[u8],
        value: Span,
        attr: bool,
        budget: &Budget<'_>,
    ) -> Result<Option<FontRec>, Error> {
        if Some(id) != self.mask && Some(id) != self.webkit_mask {
            return Ok(None);
        }
        Ok(crate::style::valid::mask_parts(s, value, Some(id) == self.webkit_mask, attr, budget)?.map(FontRec::mask))
    }
}

struct Out<'a, 'b> {
    /// まとめのプロパティの長い名前の番号
    short: Shorthands,
    /// 文字だけに効く値も持つか（[`Styles::text`]）
    text: bool,
    doc: &'a XmlDoc,
    input: &'a [u8],
    sheet: &'a Sheet,
    infos: &'a [DeclInfo],
    /// `font` の宣言の長い名前の範囲
    fonts: &'a [FontRec],
    /// まとめた層ごとの順位
    ranks: &'a [u32],
    /// 規則ごとの条件の値（`COND_*`）
    active: &'a [u8],
    /// 今の候補が値の分からない条件の規則から来たか（置くときに [`DECL_UNSURE`] を付ける）
    rule_unsure: bool,
    /// 値の分からない条件の宣言が初めて効いた要素（[`Styles::unsure`]）
    unsure: u32,
    /// 入れ子の svg などの大きさの印
    nested: NestedSize,
    /// 飾りの線を書いた要素があるか
    pub(crate) decor: bool,
    /// 表示の領域の単位を読めるか
    viewport: bool,
    budget: &'b Budget<'b>,
    slots: MVec<'b, Slot>,
    /// この要素で候補を置いたプロパティ（書き出すときに並べる）
    touched: MVec<'b, u16>,
    /// 決めている要素（なければ NONE）
    cur: u32,
    specs: MVec<'b, Specified>,
    index: MVec<'b, u32>,
    warns: MVec<'b, Warn>,
    /// 範囲の頭の節（`index` は `idx_base` から、この節からの位置で書く）
    base: u32,
    idx_base: usize,
    /// 範囲の種類。`use` の写しでは、壊れた値の警告を出さず（属性の値は文書の照合で確かめた。箱のプロパティの警告は出す）、
    /// `@layer` の順を見ない
    kind: Scope,
    /// 範囲の節ごとの、CSS の箱のプロパティの効く印（`props::BOX_ROOT` など。`inherit` が親の印を受け継ぐ）
    box_bits: MVec<'b, u8>,
    /// この要素の、物理の名前だけで決めた幅と高さの勝ち（縦書きの組はこれと論理の名前から決める）
    physical: [Slot; 2],
    /// この要素に、大きさの組に入る論理の名前の宣言がある
    logical: bool,
}

impl Out<'_, '_> {
    fn warn_invalid(&mut self, w: Warn) -> Result<(), Error> {
        if self.kind != Scope::Doc {
            return Ok(());
        }
        self.warns.push(w)
    }

    fn node(&self) -> Option<&Node> {
        self.doc.node(self.cur)
    }

    /// 候補を置く（強ければ入れ替える）。まとめのプロパティ（`all`・`marker`・`font`・`background`）は長い名前に分ける。
    /// `revert-layer` は候補にしない（弱い宣言に戻す）。
    fn offer(&mut self, prop: PropertyId, key: Key, spec: Specified, font: Option<FontRec>) -> Result<(), Error> {
        self.budget.spend(cost::OP_STEP)?;
        if spec.wide == WIDE_REVERT_LAYER {
            return Ok(());
        }
        // `all`（全体の言葉だけを受ける）は、direction・unicode-bidi と長い名前に分けるまとめを除くどの名前にも同じ言葉を
        // 置く（Chrome と同じ。分けるまとめの長い名前はそれぞれの名前で置く。分けずに持つまとめ（`offset`・`mask`・
        // `overflow` など）はそのまま置く。ユーザーの判断。単位 3 の 5 回目のレビュー）
        if PROPS.get(usize::from(prop)).is_some_and(|p| p.name == b"all") {
            let extra: &[crate::style::props::Prop] = if self.text { TEXT_PROPS } else { &[] };
            for (i, p) in PROPS.iter().chain(extra).enumerate() {
                self.budget.spend(cost::OP_STEP)?;
                // 文字のある文書では、分けるまとめに文字の 5 つが入る
                if self.text
                    && matches!(
                        p.name,
                        b"font-variant" | b"font-synthesis" | b"white-space" | b"text-decoration" | b"text-wrap"
                    )
                {
                    continue;
                }
                if matches!(
                    p.name,
                    b"all"
                        | b"direction"
                        | b"unicode-bidi"
                        | b"font"
                        | b"background"
                        | b"marker"
                        | b"mask"
                        | b"-webkit-mask"
                ) {
                    continue;
                }
                let Ok(id) = PropertyId::try_from(i) else { continue };
                // CSS の箱のプロパティは全体の言葉をそのまま置く（`all` の分けた言葉は論理の大きさでも幅の属性に勝たない。
                // Chrome と同じ）
                if matches!(p.kind, crate::style::props::Kind::CssBox(_)) {
                    self.put(id, key, Specified { prop: id, ..spec })?;
                } else {
                    // `all` が置いた印（`-webkit-transform-origin-x` などは transform-origin と同じ言葉なので値を変えない）
                    let [a, b, _] = spec.pad;
                    self.offer_one(id, key, Specified { prop: id, pad: [a, b, FROM_ALL], ..spec }, None)?;
                }
            }
            return Ok(());
        }
        self.offer_one(prop, key, spec, font)
    }

    /// `all` のほかの名前の候補を置く（`offer` の続き）。
    fn offer_one(&mut self, prop: PropertyId, key: Key, spec: Specified, font: Option<FontRec>) -> Result<(), Error> {
        let name = crate::style::props::prop(prop).map_or(&[][..], |p| p.name);
        // writing-mode の接頭辞つきの名前は writing-mode の欄に置く（値は自分の言葉の表で確かめた。単位 B の 4 回目の
        // レビュー）
        if matches!(name, b"-webkit-writing-mode" | b"-epub-writing-mode")
            && let Some(id) = self.short.writing_mode
        {
            return self.put(id, key, Specified { prop: id, ..spec });
        }
        if name == b"marker" {
            for id in self.short.markers.into_iter().flatten() {
                self.put(id, key, Specified { prop: id, ..spec })?;
            }
            return Ok(());
        }
        if name == b"font" {
            return self.offer_font(key, spec, font);
        }
        if name == b"background" {
            return self.offer_background(key, spec, font);
        }
        if name == b"mask" || name == b"-webkit-mask" {
            return self.offer_mask(key, spec, font);
        }
        if self.text && self.offer_text(prop, name, key, spec, font)? {
            return Ok(());
        }
        // 論理の大きさ（inline-size・block-size と -webkit- の名前）は width・height と同じ組でカスケードする（論理と物理の組。
        // 横書き。Chrome と同じ。ADR-113 (1)・ADR-114 (8)）。rect・image・foreignObject だけでなく、どの要素にも写す
        // （子の `width: inherit`・`inline-size: inherit` が受け継ぐ。単位 B の 3・4 回目のレビュー）。入れ子の svg・use・symbol
        // も同じ（自分の大きさは属性だけで決まり、木を作る段は計算した値を見ない）。縦書きの組（幅は block-size、高さは
        // inline-size）は要素の終わりに決める
        let [width, height] = self.short.sizes;
        let phys = match name {
            b"inline-size" | b"-webkit-logical-width" => width,
            b"block-size" | b"-webkit-logical-height" => height,
            _ => None,
        };
        if let Some(id) = phys
            && let Some(n) = self.node()
            && n.ns == NS_SVG
        {
            self.logical = true;
            self.put(id, key, Specified { prop: id, pad: [0; 3], ..spec })?;
        }
        // CSS の箱のプロパティ：同じ絵にならない印を置く（求めていなければ同じ絵にならないとみなす。値は読み直さない）。
        // rect の論理の大きさは全体の言葉（initial・unset・revert・inherit）でも幅・高さの属性に勝つので印を置く（Chrome と
        // 同じ。単位 3 の 6 回目のレビュー）
        if let Some(crate::style::props::Kind::CssBox(box_rule)) = PROPS.get(usize::from(prop)).map(|p| p.kind) {
            let flag = if spec.wide == WIDE_NONE {
                font.map_or(BOX_ON, |r| r.pad[0])
            } else if box_rule == crate::style::props::BoxRule::Logical {
                BOX_ON
            } else {
                0
            };
            return self.put(prop, key, Specified { pad: [flag, 0, 0], ..spec });
        }
        // `offset`：道の印を置く（求めていなければ道があるとみなす。値は読み直さない）
        if name == b"offset" && spec.wide == WIDE_NONE {
            let flag = font.map_or(OFFSET_PATH, |r| r.pad[0]);
            return self.put(prop, key, Specified { pad: [flag, 0, 0], ..spec });
        }
        // 長い名前の `background-image`：画像の層の印を置く（まとめから分けたものと同じ形。値は読み直さない）
        if name == b"background-image" && spec.wide == WIDE_NONE {
            let flags = font.map_or(0, |r| r.pad[0]);
            return self.put(prop, key, Specified { pad: [BG_IMAGE_FROM_SHORTHAND | flags, 0, 0], ..spec });
        }
        if let Some(k) = self.short.sizes.iter().position(|&x| x == Some(prop)) {
            // 横書きの組で論理の名前に負けても、物理の名前だけの勝ちは別に持つ（縦書きの組が使う）
            let unsure = if self.rule_unsure { DECL_UNSURE } else { 0 };
            if let Some(s) = self.physical.get_mut(k)
                && (s.set == 0 || key >= s.key())
            {
                *s = Slot::of(key, Specified { pad: [0, unsure, 0], ..spec });
            }
        }
        self.put(prop, key, spec)
    }

    /// 文字の値のうち、まとめと 1 バイトに読むものの候補を置く（文字のある文書だけ）。置いたら true。
    ///
    /// `white-space` は `white-space-collapse` と `text-wrap-mode` に分け、`text-wrap` は `text-wrap-mode` の欄だけに、`text-decoration` は
    /// 線の種類（`text-decoration-line`）の欄だけに置く。
    fn offer_text(
        &mut self,
        prop: PropertyId,
        name: &[u8],
        key: Key,
        spec: Specified,
        rec: Option<FontRec>,
    ) -> Result<bool, Error> {
        let at = |id: PropertyId, b: u8| Specified { prop: id, pad: [b, 0, 0], ..spec };
        let (longhands, n) = match name {
            b"font-variant" => (self.short.variants, 5),
            b"font-synthesis" => {
                let [a, b, c] = self.short.synthesis;
                ([a, b, c, None, None], 3)
            }
            _ => {
                let kind = crate::style::props::prop(prop).map(|p| p.kind);
                if !matches!(kind, Some(Kind::Byte(_))) {
                    return Ok(false);
                }
                if name == b"white-space" {
                    let b = rec.map_or(0, |r| r.pad[0]);
                    let halves =
                        [(self.short.collapse, text::WS_PRESERVE | text::WS_BREAKS), (self.short.wrap, text::WS_WRAP)];
                    for (id, mask) in halves {
                        if let Some(id) = id {
                            self.put(id, key, at(id, b & mask))?;
                        }
                    }
                    return Ok(true);
                }
                let id = match name {
                    b"text-wrap" => self.short.wrap,
                    b"text-decoration" => self.short.decoration,
                    _ => Some(prop),
                };
                if let Some(id) = id {
                    self.put(id, key, at(id, rec.map_or(0, |r| r.pad[0])))?;
                }
                return Ok(true);
            }
        };
        for (k, id) in longhands.into_iter().take(n).enumerate() {
            self.budget.spend(cost::OP_STEP)?;
            if let Some(id) = id {
                self.put(id, key, at(id, rec.map_or(0, |r| r.byte(k))))?;
            }
        }
        Ok(true)
    }

    /// `font` を長い名前に分ける（書いていない長い名前と、`font` が初期の値にするほかの長い名前は `initial`）。長い名前の
    /// 範囲は宣言ごとに 1 度だけ求めたもの（`font`）。全体の言葉（`font: inherit` など）は、長い名前もみな同じ言葉。
    fn offer_font(&mut self, key: Key, spec: Specified, font: Option<FontRec>) -> Result<(), Error> {
        let rec = if spec.wide == WIDE_NONE {
            match font {
                Some(r) => Some(r),
                None => return Ok(()),
            }
        } else {
            None
        };
        // 文字のある文書では、小型の大文字を長い名前に置き、`font` が戻すほかの長い名前も初期の値にする
        if self.text {
            let small = rec.is_some_and(|r| r.present & 2 != 0);
            for (k, id) in self.short.variants.into_iter().chain([self.short.optical]).enumerate() {
                self.budget.spend(cost::OP_STEP)?;
                let Some(id) = id else { continue };
                let s = if rec.is_none() {
                    Specified { prop: id, ..spec }
                } else if small && k == 0 {
                    Specified { prop: id, pad: [text::CAPS_SMALL, 0, 0], ..spec }
                } else {
                    Specified { prop: id, value: Span::default(), wide: WIDE_INITIAL, ..spec }
                };
                self.put(id, key, s)?;
            }
        }
        for (k, id) in self.short.font_longhands.into_iter().enumerate() {
            self.budget.spend(cost::OP_STEP)?;
            if self.text && k == 1 {
                continue;
            }
            let Some(id) = id else { continue };
            let s = match rec {
                None => Specified { prop: id, ..spec },
                Some(r) => {
                    match r.spans.get(k).filter(|_| k < 7 && r.present & 1u8.checked_shl(k as u32).unwrap_or(0) != 0) {
                        Some(&range) => Specified { prop: id, value: range, wide: WIDE_NONE, ..spec },
                        None => Specified { prop: id, value: Span::default(), wide: WIDE_INITIAL, ..spec },
                    }
                }
            };
            self.put(id, key, s)?;
        }
        Ok(())
    }

    /// `mask`・`-webkit-mask` を `mask-image` と `mask-mode` に分ける（書いていなければ `initial`。層が 2 つ以上なら `mask-image`
    /// は値の全体：まだ描かない。全体の言葉はそのまま。ほかの長い名前（位置・大きさ・繰り返し・箱・合成）は層 1 つなら効かない
    /// ので置かない。範囲は宣言ごとに 1 度だけ求めたもの（`rec`）。Chrome と同じ。ADR-136）。
    fn offer_mask(&mut self, key: Key, spec: Specified, rec: Option<FontRec>) -> Result<(), Error> {
        let (Some(image_id), Some(mode_id)) = (self.short.mask_image, self.short.mask_mode) else {
            return Ok(());
        };
        if spec.wide != WIDE_NONE {
            self.put(image_id, key, Specified { prop: image_id, ..spec })?;
            return self.put(mode_id, key, Specified { prop: mode_id, ..spec });
        }
        let Some(r) = rec else { return Ok(()) };
        let unset = |id: PropertyId| Specified { prop: id, value: Span::default(), wide: WIDE_INITIAL, ..spec };
        let image = if r.pad[0] & MASK_LAYERS != 0 {
            Specified { prop: image_id, ..spec }
        } else if r.present & 1 != 0 {
            Specified { prop: image_id, value: r.spans[0], ..spec }
        } else {
            unset(image_id)
        };
        self.put(image_id, key, image)?;
        let mode =
            if r.present & 2 != 0 { Specified { prop: mode_id, value: r.spans[1], ..spec } } else { unset(mode_id) };
        // 確かめずに受けたまとめの mode は、後の mask-image が勝っても残る：印を置く（ADR-139）
        let mode = if r.pad[0] & MASK_UNSURE != 0 {
            let [_, b, c] = mode.pad;
            Specified { pad: [MASK_MODE_UNSURE, b, c], ..mode }
        } else {
            mode
        };
        self.put(mode_id, key, mode)
    }

    /// `background` を `background-color` と `background-image` に分ける（色は最後の層の色の範囲。色がなければ `initial`。
    /// 画像は値の範囲を置かず、画像の層の印を `pad[0]` に `BG_IMAGE_FROM_SHORTHAND` と合わせて置く。全体の言葉はそのまま。
    /// ほかの長い名前は描かないので置かない。範囲と印は宣言ごとに 1 度だけ求めたもの（`rec`）。ADR-99 (4)・ADR-102）。
    fn offer_background(&mut self, key: Key, spec: Specified, rec: Option<FontRec>) -> Result<(), Error> {
        let (Some(color_id), Some(image_id)) = (self.short.background_color, self.short.background_image) else {
            return Ok(());
        };
        if spec.wide != WIDE_NONE {
            self.put(color_id, key, Specified { prop: color_id, ..spec })?;
            return self.put(image_id, key, Specified { prop: image_id, ..spec });
        }
        let Some(r) = rec else { return Ok(()) };
        let color = if r.present & 1 != 0 {
            Specified { prop: color_id, value: r.spans[0], ..spec }
        } else {
            Specified { prop: color_id, value: Span::default(), wide: WIDE_INITIAL, ..spec }
        };
        self.put(color_id, key, color)?;
        // 画像の層の印（グラデーション・data: の画像は木を作る段で NotYet。単位 3 の 4 回目のレビュー：印を色の宣言に
        // 乗せると、後ろの background-color や長い名前の background-image で消えた）
        self.put(
            image_id,
            key,
            Specified {
                prop: image_id,
                value: Span::default(),
                pad: [BG_IMAGE_FROM_SHORTHAND | r.pad[0], 0, 0],
                ..spec
            },
        )
    }

    fn put(&mut self, prop: PropertyId, key: Key, spec: Specified) -> Result<(), Error> {
        // `revert` は既定の規則のないプロパティでは `unset` と同じ（ADR-116 (1)）
        let spec = if spec.wide == WIDE_REVERT
            && !crate::style::props::prop(prop).is_some_and(|p| UA_RULED.contains(&p.name))
        {
            Specified { wide: WIDE_UNSET, ..spec }
        } else {
            spec
        };
        self.decor |= self.short.decoration == Some(prop);
        let Some(s) = self.slots.get_mut(usize::from(prop)) else { return Ok(()) };
        if s.set != 0 && key < s.key() {
            return Ok(());
        }
        let first = s.set == 0;
        let spec = if self.rule_unsure {
            let [a, b, c] = spec.pad;
            Specified { pad: [a, b | DECL_UNSURE, c], ..spec }
        } else {
            spec
        };
        *s = Slot::of(key, spec);
        if first {
            self.touched.push(prop)?;
        }
        Ok(())
    }

    /// 論理の大きさを書いた要素の、縦書きの幅と高さの勝ちを決め、`block-size`・`inline-size` の所に置く（計算した値が縦書きの
    /// 要素で使う。物理の名前と論理の名前は 1 つの組でカスケードする。CSS Logical 1 §4・Chrome と同じ。ADR-115 (4)）。
    #[inline(never)]
    fn vertical_sizes(&mut self) -> Result<(), Error> {
        self.logical = false;
        for (k, names) in self.short.crossed.into_iter().enumerate() {
            let mut best = self.physical.get(k).copied().filter(|s| s.set != 0);
            for id in names.into_iter().flatten() {
                let Some(s) = self.slots.get(usize::from(id)).copied().filter(|s| s.set != 0) else { continue };
                if best.is_none_or(|b| s.key() >= b.key()) {
                    best = Some(s);
                }
            }
            let (Some(b), Some(id)) = (best, names.into_iter().flatten().next()) else { continue };
            let Some(s) = self.slots.get_mut(usize::from(id)) else { continue };
            let first = s.set == 0;
            let [on, unsure, _] = b.spec.pad;
            *s = Slot::of(b.key(), Specified { prop: id, pad: [on, unsure, VERTICAL_SIZE], ..b.spec });
            if first {
                self.touched.push(id)?;
            }
        }
        Ok(())
    }

    /// 照らさなかった節の、始まりの印（写しの照らしだけ）。
    fn skipped(&self) -> u32 {
        if matches!(self.kind, Scope::Doc) { 0 } else { crate::style::shadow::ABSENT }
    }

    /// 要素の決めた指定の値を書き出し、次の要素のために空にする。プレゼンテーション属性と style 属性をここで足す。
    fn finish_element(&mut self) -> Result<(), Error> {
        if self.cur == NONE {
            return Ok(());
        }
        let e = self.cur;
        let Some(&n) = self.node() else { return Ok(()) };
        if n.ns == NS_SVG {
            self.attributes(e, &n)?;
        }
        // 節の始まりを書く（飛ばした文字の節を含めて、この要素まで）
        let start = self.specs.len() as u32;
        let at = self.idx_base.saturating_add(e.saturating_sub(self.base) as usize);
        while self.index.len() <= at {
            self.budget.spend(cost::OP_STEP)?;
            let mark = if self.index.len() < at { self.skipped() } else { 0 };
            self.index.push(start | mark)?;
        }
        if self.logical {
            self.vertical_sizes()?;
        }
        self.physical = [Slot::empty(); 2];
        // 候補を置いたプロパティだけを、番号の順に書き出す
        stable_sort(self.budget, self.touched.as_mut_slice(), |a, b| a < b)?;
        // CSS の箱のプロパティの効く印（`inherit` は親の印。範囲の外の親は影の根の主の use で、分からないので効くとみなす。外側の
        // 参照先が兼ねるときは、写しのない文書と同じに、文書の照合で済んでいるとみる）
        let parent_bits = match n.parent {
            NONE => 0,
            p if p >= self.base => self.box_bits.get(p.saturating_sub(self.base) as usize).copied().unwrap_or(0),
            _ if self.kind == Scope::Use => u8::MAX,
            _ => 0,
        };
        let mut bits = 0u8;
        let mut shadow = false;
        // 幅と高さが属性だけで決まる要素
        let nested = match n.local.of(self.input) {
            b"use" | b"symbol" => true,
            b"svg" => n.parent != NONE,
            _ => false,
        };
        for k in 0..self.touched.len() {
            self.budget.spend(cost::OP_STEP)?;
            let Some(&id) = self.touched.get(k) else { continue };
            let Some(s) = self.slots.get_mut(usize::from(id)) else { continue };
            s.set = 0;
            let spec = Specified { node: e, ..s.spec };
            if n.ns == NS_SVG {
                if spec.pad[1] & DECL_UNSURE != 0 {
                    if self.short.is_size(id) && nested {
                        self.nested.unsure = first_node(self.nested.unsure, e);
                    } else {
                        self.unsure = first_node(self.unsure, e);
                    }
                }
                self.nested.inherited |= spec.wide == WIDE_INHERIT && self.short.is_size(id);
                // CSS の箱のプロパティで初期の値と同じ絵にならない値（と、それを `inherit` で受け継ぐもの）の印
                if let Some(crate::style::props::Kind::CssBox(rule)) = prop(spec.prop).map(|p| p.kind) {
                    let scope = rule.scope();
                    if spec.wide == WIDE_NONE && spec.pad[0] & BOX_ON != 0 {
                        bits |= scope;
                    } else if spec.wide == WIDE_INHERIT {
                        bits |= scope & parent_bits;
                    }
                }
                // 文字の影（描かない。宣言した要素で 1 度だけ警告する）
                shadow |= spec.pad[0] != 0
                    && spec.wide == WIDE_NONE
                    && prop(spec.prop)
                        .is_some_and(|p| p.kind == crate::style::props::Kind::Byte(text::ByteRule::Shadow));
                self.specs.push(spec)?;
            }
        }
        self.touched.clear();
        if let Some(x) = self.box_bits.get_mut(e.saturating_sub(self.base) as usize) {
            *x = bits;
        }
        // 描かずに警告する（根の箱は根でだけ効き、outline はどの要素にも効く。要素ごとに 1 度。ADR-113 (2)）
        let applies = bits & crate::style::props::BOX_OUTLINE != 0
            || (bits & crate::style::props::BOX_ROOT != 0 && n.parent == NONE)
            || shadow;
        if n.ns == NS_SVG && applies {
            self.warns.push(Warn { pos: n.pos, kind: WarningKind::IgnoredProperty, pad: 0 })?;
        }
        self.cur = NONE;
        Ok(())
    }

    /// プレゼンテーション属性と style 属性を候補にする。
    fn attributes(&mut self, e: u32, n: &Node) -> Result<(), Error> {
        let doc = self.doc;
        let input = self.input;
        let local = n.local.of(input);
        for (k, a) in doc.attrs_of(n).iter().enumerate() {
            // 名前でプロパティを引く手間も払う
            self.budget.spend(cost::LOOKUP)?;
            if a.ns != NS_NONE {
                continue;
            }
            let name = a.local.of(input);
            let src = if a.flags & FLAG_IN_STORE != 0 { SRC_STORE } else { SRC_INPUT };
            let buf = if src == SRC_STORE { doc.store.as_slice() } else { input };
            if name == b"style" {
                self.style_attribute(e, n, buf, a.value, src)?;
                continue;
            }
            // transform 属性は transform プロパティのプレゼンテーション属性（SVG の書き方）。グラデーションでは gradientTransform、
            // pattern では patternTransform 属性がそれで、transform 属性は読まない（SVG 2 §14.2.2・§14.3.4。Chrome と同じ。C3・C4）
            let gradient = n.ns == NS_SVG && matches!(local, b"linearGradient" | b"radialGradient");
            let pattern = n.ns == NS_SVG && local == b"pattern";
            let server_transform =
                (gradient && name == b"gradientTransform") || (pattern && name == b"patternTransform");
            let id = match name {
                b"transform" if gradient || pattern => None,
                _ if server_transform => lookup(b"transform", false),
                b"transform" => lookup(b"transform", false),
                _ => lookup(name, false),
            };
            let Some(id) = id else { continue };
            let Some(p) = prop(id) else { continue };
            let outer = n.parent == NONE;
            let name: &[u8] = if server_transform { b"transform" } else { name };
            if !(p.attr || name == b"transform")
                || !geometry_ok(local, name, outer)
                || (name == b"fill" && animation(local))
            {
                continue;
            }
            let w = wide(buf, a.value, self.budget)?;
            let cx = Ctx { attr: true, unitless: true, viewport: self.viewport };
            if w.is_none() && !valid(p.kind, buf, a.value, cx, self.budget)? {
                self.warn_invalid(Warn { pos: a.pos, kind: WarningKind::InvalidValue, pad: 0 })?;
                continue;
            }
            let spec = Specified {
                node: e,
                value: a.value,
                prop: id,
                src,
                origin: ORIGIN_ATTR,
                wide: wide_code(w),
                pad: [0; 3],
            };
            // 属性の mask はまとめの文法（頭の層の画像と mode を分ける）
            let rec = if w.is_none() { self.short.mask_rec(id, buf, a.value, true, self.budget)? } else { None };
            // 文字の値のバイト（属性で読むのは `font-variant` と `text-decoration`）
            let rec = if self.text && w.is_none() && rec.is_none() {
                text_rec(id, buf, a.value, cx, self.budget)?
            } else {
                rec
            };
            self.offer(id, Key { tier: 0, idx: k as u32, ..Key::default() }, spec, rec)?;
        }
        Ok(())
    }

    fn style_attribute(&mut self, e: u32, n: &Node, buf: &[u8], value: Span, src: u8) -> Result<(), Error> {
        let budget = self.budget;
        let mut lex = Lexer::over(buf, value, budget);
        let mut list: MVec<'_, Decl> = MVec::new(budget);
        parse_declarations(&mut lex, buf, false, budget, &mut |it| match it {
            Item::Decl(d) => list.push(d),
            Item::Nested => Ok(()),
        })?;
        for (k, d) in list.as_slice().iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            let info = check_decl(buf, d, ORIGIN_STYLE, self.viewport, budget)?;
            if info.prop == u16::MAX {
                continue;
            }
            if info.ok == 0 {
                self.warn_invalid(Warn { pos: n.pos, kind: WarningKind::InvalidValue, pad: 0 })?;
                continue;
            }
            let tier = if d.important != 0 { 4 } else { 2 };
            let spec = Specified {
                node: e,
                value: d.value,
                prop: info.prop,
                src,
                origin: ORIGIN_STYLE,
                wide: info.wide,
                pad: [0; 3],
            };
            // `style` 属性の `font` は長い名前の範囲を、`background` は色の範囲を、ここで（宣言ごとに 1 度）求める
            let font = if self.short.font == Some(info.prop) && info.wide == WIDE_NONE {
                let cx = Ctx { attr: false, unitless: false, viewport: self.viewport };
                font_parts(buf, d.value, cx, budget)?.map(|p| FontRec::of(&p))
            } else if self.short.background == Some(info.prop) && info.wide == WIDE_NONE {
                crate::style::valid::background_color(buf, d.value, budget)?.map(FontRec::background)
            } else if self.short.background_image == Some(info.prop) && info.wide == WIDE_NONE {
                crate::style::valid::image_list(buf, d.value, false, budget)?.map(FontRec::image)
            } else if info.wide == WIDE_NONE
                && (Some(info.prop) == self.short.mask || Some(info.prop) == self.short.webkit_mask)
            {
                self.short.mask_rec(info.prop, buf, d.value, false, budget)?
            } else if info.wide == WIDE_NONE {
                match box_flag(info.prop, buf, d.value, budget)? {
                    Some(flag) => Some(FontRec::image(flag)),
                    None if self.text => {
                        let unitless = prop(info.prop).is_some_and(|p| p.unitless);
                        let cx = Ctx { attr: false, unitless, viewport: self.viewport };
                        text_rec(info.prop, buf, d.value, cx, budget)?
                    }
                    None => None,
                }
            } else {
                None
            };
            self.offer(info.prop, Key { tier, idx: k as u32, ..Key::default() }, spec, font)?;
        }
        Ok(())
    }
}

impl MatchSink for Out<'_, '_> {
    fn element(&mut self, node: u32) -> Result<(), Error> {
        self.finish_element()?;
        self.cur = node;
        Ok(())
    }

    fn rule(&mut self, rule: u32, spec: u32) -> Result<(), Error> {
        let sheet = self.sheet;
        let Some(r) = sheet.rules.as_slice().get(rule as usize) else { return Ok(()) };
        // 層のない規則は最も強い。`use` の写しの中では層を見ず、詳細度と順だけで決める（Chrome と同じ）
        let rank = if self.kind != Scope::Doc || r.layer == NONE {
            u32::MAX
        } else {
            let canon = sheet.layers.as_slice().get(r.layer as usize).map_or(NONE, |l| l.canon);
            self.ranks.get(canon as usize).copied().unwrap_or(0)
        };
        for k in r.decls.start..r.decls.end {
            self.budget.spend(cost::OP_STEP)?;
            let Some(info) = self.infos.get(k as usize).copied() else { continue };
            let Some(d) = sheet.decls.as_slice().get(k as usize) else { continue };
            if info.prop == u16::MAX || info.ok == 0 {
                continue;
            }
            let important = d.important != 0;
            let key = Key {
                tier: if important { 3 } else { 1 },
                layer: if important { u32::MAX.saturating_sub(rank) } else { rank },
                spec,
                order: r.order,
                idx: k,
            };
            let s = Specified {
                node: self.cur,
                value: d.value,
                prop: info.prop,
                src: SRC_SHEET,
                origin: ORIGIN_RULE,
                wide: info.wide,
                pad: [0; 3],
            };
            let font = self.fonts.get(info.font as usize).copied();
            self.rule_unsure = self.active.get(rule as usize).copied() == Some(COND_UNKNOWN);
            let r = self.offer(info.prop, key, s, font);
            self.rule_unsure = false;
            r?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
