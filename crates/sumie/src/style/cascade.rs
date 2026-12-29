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
use crate::css::decl::{CALL_VAR, Decl, Item, parse_declarations};
use crate::css::lex::{Lexer, decode};
use crate::css::matcher::{MatchSink, Matcher};
use crate::css::select::NONE;
use crate::css::sheet::{COND_MEDIA, COND_SUPPORTS_IMPORT, Sheet};
use crate::error::Error;
use crate::mem::{Frozen, MVec, Plain, lower_bound, stable_sort};
use crate::report::WarningKind;
use crate::style::cond::{Env, Tri, media, supports, supports_import};
use crate::style::props::{
    Kind, PROPS, PropertyId, SYNTHESIS_LONGHANDS, TEXT_PROPS, VARIANT_LONGHANDS, lookup, lookup_css, prop,
};
use crate::style::shadow::{Shadow, ShadowKey, ShadowRoot, UseRoot, subtree_end};
use crate::style::subst::{ATTR_FIRST, Declared, Vars, attr_name};
use crate::style::text;
use crate::style::text_values::TextAttrTable;
use crate::style::valid::{Ctx, Wide, font_parts, valid, wide};
use crate::xml::lex::Span;
use crate::xml::{FLAG_IN_STORE, NS_NONE, NS_SVG, Node, XmlDoc};

/// 値の置き場。
pub(crate) const SRC_INPUT: u8 = 0;
pub(crate) const SRC_STORE: u8 = 1;
pub(crate) const SRC_SHEET: u8 = 2;
/// `var()` を展開した文字の置き場（[`Styles::expanded`]）
pub(crate) const SRC_SUBST: u8 = 3;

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

impl Specified {
    /// `var()` を展開した値か（範囲は、ほかの要素やプロパティの値と同じ所を指しうる）。
    pub(crate) fn expanded(&self) -> bool {
        self.pad[2] & EXPANDED != 0
    }
}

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
    /// `unsure` に、`@property` で登録した名前によるものがある（断る理由の名前を分ける）
    pub(crate) registered: bool,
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
    /// `var()` を展開した文字（[`SRC_SUBST`]。`var()` のない文書は空）
    pub(crate) expanded: Frozen<u8>,
    /// `var()` を展開した長さの属性の行（番号が [`ATTR_FIRST`] から）を持つか
    pub(crate) lengths: bool,
}

impl Styles {
    pub(crate) fn bytes(&self) -> u64 {
        self.specs
            .bytes()
            .saturating_add(self.index.bytes())
            .saturating_add(self.warnings.bytes())
            .saturating_add(self.shadow.bytes())
            .saturating_add(self.attrs.bytes())
            .saturating_add(self.expanded.bytes())
    }

    /// 影の根 `root`（NONE なら文書）の文脈の、節の指定の値（部分木の外の節は文書のもの）。
    pub(crate) fn of_in(&self, root: u32, node: u32) -> &[Specified] {
        if root == NONE {
            return self.of(node);
        }
        self.shadow.of(root, node).unwrap_or_else(|| self.of(node))
    }

    /// 文脈 `root` の節 `node` の、長さの属性 `name` の行（`var()` のある属性だけが持つ。使うときに壊れた値の行は `wide` が
    /// [`WIDE_UNSET`] で、0 とみる）。
    pub(crate) fn length_row(
        &self,
        root: u32,
        node: u32,
        name: &[u8],
        budget: &Budget<'_>,
    ) -> Result<Option<&Specified>, Error> {
        if !self.lengths {
            return Ok(None);
        }
        for s in self.of_in(root, node).iter().rev() {
            budget.spend(cost::OP_STEP)?;
            if s.prop < ATTR_FIRST {
                break;
            }
            if attr_name(s.prop) == name {
                return Ok(Some(s));
            }
        }
        Ok(None)
    }

    /// 文脈 `root` の節 `node` の、並びの属性 `name`（文字の `x`・`y`・`dx`・`dy`）の行（項の順。`var()` のある並びだけが持つ）。
    pub(crate) fn length_items(
        &self,
        root: u32,
        node: u32,
        name: &[u8],
        budget: &Budget<'_>,
    ) -> Result<&[Specified], Error> {
        if !self.lengths {
            return Ok(&[]);
        }
        let specs = self.of_in(root, node);
        let (mut from, mut to) = (specs.len(), specs.len());
        for (k, s) in specs.iter().enumerate().rev() {
            budget.spend(cost::OP_STEP)?;
            if s.prop < ATTR_FIRST {
                break;
            }
            if attr_name(s.prop) == name {
                from = k;
            } else if from == to {
                to = k;
                from = k;
            } else {
                break;
            }
        }
        Ok(specs.get(from..to).unwrap_or(&[]))
    }

    /// 節の指定の値。
    pub(crate) fn of(&self, node: u32) -> &[Specified] {
        let ix = self.index.as_slice();
        let a = ix.get(node as usize).copied().unwrap_or(0) as usize;
        let b = ix.get((node as usize).saturating_add(1)).copied().unwrap_or(0) as usize;
        self.specs.as_slice().get(a..b).unwrap_or(&[])
    }
}

/// 節の指定の値の並び `specs`（プロパティの番号の順）の、`id` の値。2 分で探すので、呼び手の節ごとの手間に含む。
pub(crate) fn spec_of(specs: &[Specified], id: Option<PropertyId>) -> Option<&Specified> {
    let id = id?;
    specs.get(lower_bound(specs, |s| s.prop < id)).filter(|s| s.prop == id)
}

/// 入れ子の svg・use・symbol に CSS で書いた幅と高さは、子の `inherit` だけが使う。値の分からない条件の規則で決まったものは、
/// どこかの要素が幅か高さを `inherit` で受けるときだけ「分からない」とする。
#[derive(Debug, Clone, Copy)]
pub(crate) struct NestedSize {
    /// 分からない条件の規則で決まった、入れ子の svg などの大きさの最初の要素（なければ NONE）
    unsure: u32,
    /// 幅か高さを `inherit` で受ける要素がある
    inherited: bool,
}

impl NestedSize {
    pub(crate) const EMPTY: NestedSize = NestedSize { unsure: NONE, inherited: false };

    /// 分からないとする要素（なければ NONE）。
    fn node(self) -> u32 {
        if self.inherited { self.unsure } else { NONE }
    }
}

/// 文書の順で先の節（NONE は「なし」）。
pub(crate) fn first_node(a: u32, b: u32) -> u32 {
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
    /// プロパティの番号（知らない名前は [`PROP_NONE`]、カスタムプロパティは [`PROP_CUSTOM`]）
    prop: u16,
    wide: u8,
    /// [`DECL_BAD`]・[`DECL_OK`]・[`DECL_VAR`]
    ok: u8,
    /// `font` のまとめの長い名前の範囲・`background` のまとめの色の範囲（`fonts` の番号。ほかは NONE）。[`DECL_VAR`] なら
    /// [`Vars`] の宣言の番号
    font: u32,
}

/// [`DeclInfo::prop`]：知らない名前。
const PROP_NONE: u16 = u16::MAX;
/// [`DeclInfo::prop`]：カスタムプロパティ（`--x`。`var()` のある文書だけ）。
const PROP_CUSTOM: u16 = u16::MAX - 1;

/// [`DeclInfo::ok`]：壊れた値・確かめた値・`var()` を展開してから確かめる値（とカスタムプロパティ）。
const DECL_BAD: u8 = 0;
const DECL_OK: u8 = 1;
const DECL_VAR: u8 = 2;

/// `background-image` の画像の層の印を求めた印（`pad[0]` の上の位。下の位は画像の層の印 `valid::IMAGE_GRADIENT`・
/// `IMAGE_DATA`・`IMAGE_FUNCTION`。まとめから分けたものは値の範囲を置かない）。
pub(crate) const BG_IMAGE_FROM_SHORTHAND: u8 = 0x80;

/// 値が決まらない宣言の印（`pad[1]`）：値の分からない `@supports` の条件の規則の宣言・`@property` で登録した名前を `var()` で使う
/// 宣言。勝てば、その文書を描かない。
pub(crate) const UNSURE_SUPPORTS: u8 = 1;
pub(crate) const UNSURE_REGISTERED: u8 = 2;
/// 上の印のどれか。
pub(crate) const DECL_UNSURE: u8 = UNSURE_SUPPORTS | UNSURE_REGISTERED;

/// `all` の全体の言葉から置いた宣言の印（`pad[2]`）。
pub(crate) const FROM_ALL: u8 = 1;

/// 縦書きの組で決めた大きさの印（`pad[2]`）：論理の大きさを書いた要素の `block-size` の所に縦書きの幅、`inline-size` の所に
/// 縦書きの高さの勝ちを置く（[`Board::vertical_sizes`]）。
pub(crate) const VERTICAL_SIZE: u8 = 2;

/// `var()` を展開して決めた値の印（`pad[2]`）：範囲は置き場のどこでも指し、1 つの範囲を違うプロパティが分け合う。
pub(crate) const EXPANDED: u8 = 4;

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
            let cx = crate::style::valid::Ctx { attr: false, unitless: false, numbers: false, viewport: true };
            let path = crate::style::valid::offset_form(text, value, cx, budget)?.unwrap_or(true);
            Ok(Some(if path { OFFSET_PATH } else { 0 }))
        }
        Some(p) => match p.kind {
            crate::style::props::Kind::CssBox(rule) => {
                // 確かめは済んでいる（壊れた値は候補にならない）。同じ絵にならなければ BOX_ON
                let cx = crate::style::valid::Ctx { attr: false, unitless: false, numbers: false, viewport: true };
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
pub(crate) struct FontRec {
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

impl Key {
    /// 候補の層（弱い順）：プレゼンテーション属性 0、規則は層の順位 ＋ 1（層のない規則がいちばん上）、`style` 属性はその上。
    /// ふつうの宣言と `!important` の宣言で同じ。`revert-layer` は自分の層と上の層を外す（CSS Cascade 5 §7.3.5）。
    fn level(&self) -> u32 {
        let rule = |rank: u32| if rank == u32::MAX { u32::MAX - 1 } else { rank.saturating_add(1) };
        match self.tier {
            TIER_RULE => rule(self.layer),
            TIER_RULE_IMPORTANT => rule(u32::MAX.saturating_sub(self.layer)),
            TIER_STYLE | TIER_STYLE_IMPORTANT => u32::MAX,
            _ => 0,
        }
    }
}

/// [`Key::tier`]。属性の `!important` は `var()` のある値でだけ読み、ほかのどの宣言にも勝つ（Chrome と同じ）。
const TIER_ATTR: u8 = 0;
const TIER_RULE: u8 = 1;
const TIER_STYLE: u8 = 2;
const TIER_RULE_IMPORTANT: u8 = 3;
const TIER_STYLE_IMPORTANT: u8 = 4;
const TIER_ATTR_IMPORTANT: u8 = 5;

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
pub(crate) const WIDE_REVERT_LAYER: u8 = 4;
/// `revert`（SVG の既定の規則に戻す。既定の規則のあるプロパティ（[`UA_RULED`]）だけに残し、ほかは `unset` にして置く。
/// 使う側は「書いていない」と同じに扱う。ADR-116 (1)）
pub(crate) const WIDE_REVERT: u8 = 5;

/// `var()` の展開を待つ宣言（`value.start` は [`Vars`] の宣言の番号）。展開の段（[`crate::style::subst`]）が外に出さない。
pub(crate) const WIDE_PENDING: u8 = 6;

/// SVG の既定の規則（Chrome の svg.css）が値を決めるプロパティ：根でない要素の `transform-origin: 0 0`、入れ子の svg・
/// symbol などの `overflow: hidden`、
/// `text` の `white-space: nowrap`（使う側（`style::text`）が見る。M5 の単位 S）。
const UA_RULED: [&[u8]; 6] =
    [b"transform-origin", b"overflow", b"overflow-x", b"overflow-y", b"white-space-collapse", b"text-wrap-mode"];

pub(crate) const fn wide_code(w: Option<Wide>) -> u8 {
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

/// 長さの幾何のプロパティ。
const GEOMETRY: [&[u8]; 9] = [b"x", b"y", b"width", b"height", b"rx", b"ry", b"cx", b"cy", b"r"];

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

/// 範囲ごとに足していく結果。`var()` のある文書のカスケードでは展開を待つ表（[`WIDE_PENDING`] の値。勝った宣言のすぐ後ろに、
/// 展開した値で勝てなくなったときに戻る候補を、強い順に置く）で、展開の段（[`crate::style::subst`]）が解いた表を作る。
pub(crate) struct Acc<'b> {
    pub(crate) specs: MVec<'b, Specified>,
    /// `specs` ごとの層（[`Key::level`]。展開を待つ表だけ）
    pub(crate) levels: MVec<'b, u32>,
    pub(crate) index: MVec<'b, u32>,
    pub(crate) warns: MVec<'b, Warn>,
    pub(crate) unsure: u32,
    /// `unsure` に、`@property` で登録した名前によるものがある
    pub(crate) registered: bool,
    pub(crate) nested: NestedSize,
    /// 飾りの線を書いた要素があるか
    pub(crate) decor: bool,
    /// 要素で勝ったカスタムプロパティ（節・名前の番号の順。同じ名前の後ろは戻る候補）と、節ごとの始まり（`index` と同じ形）
    pub(crate) customs: MVec<'b, Custom>,
    pub(crate) custom_index: MVec<'b, u32>,
}

impl<'b> Acc<'b> {
    pub(crate) fn new(unsure: u32, nested: NestedSize, budget: &'b Budget<'b>) -> Acc<'b> {
        Acc {
            specs: MVec::new(budget),
            levels: MVec::new(budget),
            index: MVec::new(budget),
            warns: MVec::new(budget),
            unsure,
            registered: false,
            nested,
            decor: false,
            customs: MVec::new(budget),
            custom_index: MVec::new(budget),
        }
    }
}

/// 要素で勝ったカスタムプロパティの宣言（`var()` のある文書だけ）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Custom {
    /// 名前の番号（[`Vars`]）
    pub(crate) name: u32,
    /// 宣言の番号（[`Vars`]）
    pub(crate) decl: u32,
    /// 値の分からない条件の規則から来たか
    pub(crate) unsure: u32,
}

impl Plain for Custom {}

/// 1 つの要素の候補（`var()` のある文書だけ。カスタムプロパティの勝ちと、展開した値で勝てなくなったときに戻る先を選ぶ）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Cand {
    /// プロパティの番号か、[`CUSTOM_ID`] を足した名前の番号
    id: u32,
    /// 層（[`Key::level`]）
    level: u32,
    slot: Slot,
}

impl Plain for Cand {}

/// [`Cand::id`]：カスタムプロパティの印。
const CUSTOM_ID: u32 = 1 << 31;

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
    let acc = cascade_document(doc, input, sheet, env, text, None, budget)?;
    finish_styles(acc, MVec::new(budget).freeze(), doc, input, text, budget)
}

/// 文書の場所のカスケード。`vars` があれば（`var()` のある文書）、展開を待つ表を返す。
pub(crate) fn cascade_document<'b>(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    env: &Env,
    text: bool,
    mut vars: Option<&mut Vars<'b>>,
    budget: &'b Budget<'b>,
) -> Result<Acc<'b>, Error> {
    let mut prep = prepare(sheet, env, text, vars.as_deref_mut(), budget)?;
    let nodes = doc.nodes.len();
    let mut matcher = Matcher::new(doc, input, sheet, prep.active.as_slice(), budget, true)?;
    let mut acc = Acc::new(prep.unsure, NestedSize::EMPTY, budget);
    acc.index = MVec::with_capacity(budget, nodes.saturating_add(1))?;
    acc.warns = core::mem::replace(&mut prep.warns, MVec::new(budget));
    cascade_scope(&prep, doc, input, sheet, &mut matcher, None, acc, Scope::Doc, vars, budget)
}

/// 解いた表 `out` を結果にする。
pub(crate) fn finish_styles(
    out: Acc<'_>,
    expanded: Frozen<u8>,
    doc: &XmlDoc,
    input: &[u8],
    text: bool,
    budget: &Budget<'_>,
) -> Result<Styles, Error> {
    let budget = budget_ref(budget);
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
        registered: out.registered,
        nested: out.nested,
        decor: out.decor,
        shadow: Shadow::empty(budget),
        text,
        attrs,
        expanded,
        lengths: false,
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
    let (roots, acc) = cascade_shadow(doc, input, sheet, env, keys, kept, styles.text, styles.nested, None, budget)?;
    finish_shadow(styles, roots, acc, uses, false, budget)
}

/// 影の根の鍵ごとの部分木のカスケード（[`add_shadow`]）。`vars` があれば、展開を待つ表を返す。
#[allow(clippy::too_many_arguments, reason = "カスケードの文脈をまとめて渡す")]
pub(crate) fn cascade_shadow<'b>(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &Sheet,
    env: &Env,
    keys: &[ShadowKey],
    kept: Option<&[u8]>,
    text: bool,
    nested: NestedSize,
    mut vars: Option<&mut Vars<'b>>,
    budget: &'b Budget<'b>,
) -> Result<(MVec<'b, ShadowRoot>, Acc<'b>), Error> {
    let prep = prepare(sheet, env, text, vars.as_deref_mut(), budget)?;
    let mut matcher = Matcher::new(doc, input, sheet, prep.active.as_slice(), budget, true)?;
    let kind = if let Some(kept) = kept {
        matcher.only(kept);
        Scope::Merged
    } else {
        Scope::Use
    };
    let mut roots: MVec<'_, ShadowRoot> = MVec::with_capacity(budget, keys.len())?;
    let mut acc = Acc::new(NONE, nested, budget);
    for k in keys {
        budget.spend(cost::OP_STEP)?;
        let end = subtree_end(doc, k.node, budget)?;
        let at = acc.index.len() as u32;
        let scope = Some((k.node, end, k.lang));
        let vars = vars.as_deref_mut();
        acc = cascade_scope(&prep, doc, input, sheet, &mut matcher, scope, acc, kind, vars, budget)?;
        roots.push(ShadowRoot { node: k.node, end, index: at, lang: k.lang })?;
    }
    Ok((roots, acc))
}

/// 解いた影の木の表 `acc` を `styles` に足す（`copied` は `use` の写しを含むか）。
pub(crate) fn finish_shadow(
    styles: Styles,
    roots: MVec<'_, ShadowRoot>,
    mut acc: Acc<'_>,
    uses: &[UseRoot],
    copied: bool,
    budget: &Budget<'_>,
) -> Result<Styles, Error> {
    let budget = budget_ref(budget);
    let nested = acc.nested;
    let registered = styles.registered || acc.registered;
    let decor = styles.decor || acc.decor;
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
    let shadow =
        Shadow { roots: roots.freeze(), specs: exact.freeze(), index: index.freeze(), uses: table.freeze(), copied };
    Ok(Styles { unsure, registered, nested, decor, shadow, warnings, ..styles })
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
fn prepare<'b>(
    sheet: &Sheet,
    env: &Env,
    has_text: bool,
    mut vars: Option<&mut Vars<'b>>,
    budget: &'b Budget<'b>,
) -> Result<Prep<'b>, Error> {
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
    if let Some(v) = vars.as_deref_mut() {
        for r in sheet.registered.as_slice() {
            budget.spend(cost::OP_STEP)?;
            // 分からない条件の中の登録も、効くとみて断る側に倒す
            if r.cond == NONE || cond_ok.get(r.cond as usize).is_some_and(|&c| c != COND_FALSE) {
                v.register(text, r.name, r.escaped != 0)?;
            }
        }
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
    infos.resize_to(sheet.decls.len(), DeclInfo { prop: PROP_NONE, wide: 0, ok: DECL_BAD, font: NONE })?;
    let mut fonts: MVec<'_, FontRec> = MVec::new(budget);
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
            let mut info = match vars.as_deref_mut() {
                Some(v) => declare(v, text, SRC_SHEET, d, ORIGIN_RULE, r.pos, viewport, budget)?,
                None => check_decl(text, d, ORIGIN_RULE, viewport, budget)?,
            };
            if info.prop != PROP_NONE && info.ok == DECL_BAD {
                warns.push(Warn { pos: r.pos, kind: WarningKind::InvalidValue, pad: 0 })?;
            }
            // まとめの長い名前の範囲・画像の層の印・箱の印・文字の値のバイトを、宣言ごとに 1 度だけ求める（当たった要素ごとに
            // 求め直すと、要素の数 × 値の長さの手間になる。木を作る段で読み直さないので、木を作る段の見積もりにも入らない。
            // 単位 3 の 3・5 回目のレビュー）
            if info.ok == DECL_OK
                && info.wide == WIDE_NONE
                && let Some(rec) = decl_rec(&short, has_text, viewport, info.prop, text, d.value, budget)?
            {
                info.font = fonts.len() as u32;
                fonts.push(rec)?;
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
    vars: Option<&mut Vars<'b>>,
    budget: &'b Budget<'b>,
) -> Result<Acc<'b>, Error> {
    let (lo, hi) = scope.map_or((0, doc.nodes.len() as u32), |(r, e, _)| (r, e));
    let idx_base = acc.index.len();
    let mut out = Out {
        board: Board::new(prep.text, vars.is_some(), budget)?,
        doc,
        input,
        sheet,
        infos: prep.infos.as_slice(),
        fonts: prep.fonts.as_slice(),
        ranks: prep.ranks.as_slice(),
        active: prep.active.as_slice(),
        viewport: prep.viewport,
        vars,
        budget,
        cur: NONE,
        acc,
        base: lo,
        idx_base,
        kind,
        box_bits: MVec::with_capacity(budget, hi.saturating_sub(lo) as usize)?,
    };
    out.box_bits.resize_to(hi.saturating_sub(lo) as usize, 0)?;
    matcher.run(scope, &mut out)?;
    out.finish_element()?;
    // 残りの節の始まり（終わりの印を含めて範囲の節の数 ＋ 1）
    let last = idx_base.saturating_add(hi.saturating_sub(lo) as usize);
    let skipped = out.skipped();
    out.fill_index(last, skipped)?;
    out.acc.decor |= out.board.decor;
    Ok(out.acc)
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
        return Ok(DeclInfo { prop: PROP_NONE, wide: 0, ok: DECL_BAD, font: NONE });
    };
    let w = wide(text, d.value, budget)?;
    let ok = match (w, prop(id)) {
        (Some(_), _) => true,
        (None, Some(p)) => {
            let cx = Ctx { attr: false, unitless: p.unitless_in(origin, false), numbers: p.unitless, viewport };
            valid(p.kind, text, d.value, cx, budget)?
        }
        (None, None) => false,
    };
    Ok(DeclInfo { prop: id, wide: wide_code(w), ok: u8::from(ok), font: NONE })
}

/// 確かめた宣言（全体の言葉でないもの）の、宣言ごとに 1 度だけ求めるもの：まとめの長い名前の範囲・画像の層の印・箱の印・文字の
/// 値のバイト（なければ None）。
pub(crate) fn decl_rec(
    short: &Shorthands,
    has_text: bool,
    viewport: bool,
    id: PropertyId,
    s: &[u8],
    value: Span,
    budget: &Budget<'_>,
) -> Result<Option<FontRec>, Error> {
    if short.font == Some(id) {
        let cx = Ctx { attr: false, unitless: false, numbers: false, viewport };
        return Ok(font_parts(s, value, cx, budget)?.map(|p| FontRec::of(&p)));
    }
    if short.background == Some(id) {
        return Ok(crate::style::valid::background_color(s, value, budget)?.map(FontRec::background));
    }
    if short.background_image == Some(id) {
        return Ok(crate::style::valid::image_list(s, value, false, budget)?.map(FontRec::image));
    }
    if short.mask == Some(id) || short.webkit_mask == Some(id) {
        return short.mask_rec(id, s, value, false, budget);
    }
    if let Some(flag) = box_flag(id, s, value, budget)? {
        return Ok(Some(FontRec::image(flag)));
    }
    if !has_text {
        return Ok(None);
    }
    let unitless = prop(id).is_some_and(|p| p.unitless);
    let cx = Ctx { attr: false, unitless, numbers: unitless, viewport };
    text_rec(id, s, value, cx, budget)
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
pub(crate) struct Shorthands {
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

/// 1 つの要素の候補の欄（プロパティごとの、いまいちばん強い候補）。まとめを長い名前に分けて置く。カスケードと、`var()` を
/// 展開したあとの分け直し（[`crate::style::subst`]）が使う。
pub(crate) struct Board<'b> {
    /// まとめのプロパティの長い名前の番号
    short: Shorthands,
    /// 文字だけに効く値も持つか（[`Styles::text`]）
    text: bool,
    /// 今の候補が値の分からない条件の規則から来たか（置くときに [`DECL_UNSURE`] を付ける）
    rule_unsure: bool,
    /// 決めている要素が SVG の名前空間の要素か
    svg: bool,
    budget: &'b Budget<'b>,
    slots: MVec<'b, Slot>,
    /// この要素で候補を置いたプロパティ（書き出すときに並べる）
    touched: MVec<'b, u16>,
    /// この要素の、物理の名前だけで決めた幅と高さの勝ち（縦書きの組はこれと論理の名前から決める）
    physical: [Slot; 2],
    /// この要素に、大きさの組に入る論理の名前の宣言がある
    logical: bool,
    /// 負けた候補も `cands` に覚えるか
    keep: bool,
    /// この要素の候補の全部（`keep` のときだけ）
    cands: MVec<'b, Cand>,
    /// 飾りの線の候補を置いたことがあるか
    decor: bool,
}

struct Out<'a, 'b> {
    /// 決めている要素の候補の欄
    board: Board<'b>,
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
    /// 表示の領域の単位を読めるか
    viewport: bool,
    /// `var()` のある宣言とカスタムプロパティの表（`var()` のある文書だけ）
    vars: Option<&'a mut Vars<'b>>,
    budget: &'b Budget<'b>,
    /// 決めている要素（なければ NONE）
    cur: u32,
    /// 足していく結果
    acc: Acc<'b>,
    /// 範囲の頭の節（`index` は `idx_base` から、この節からの位置で書く）
    base: u32,
    idx_base: usize,
    /// 範囲の種類。`use` の写しでは、壊れた値の警告を出さず（属性の値は文書の照合で確かめた。箱のプロパティの警告は出す）、
    /// `@layer` の順を見ない
    kind: Scope,
    /// 範囲の節ごとの、CSS の箱のプロパティの効く印（`props::BOX_ROOT` など。`inherit` が親の印を受け継ぐ）
    box_bits: MVec<'b, u8>,
}

impl<'b> Board<'b> {
    /// `text` は文字だけに効く値も持つか、`keep` は負けた候補も覚えるか（`var()` のある文書のカスケード）。
    pub(crate) fn new(text: bool, keep: bool, budget: &'b Budget<'b>) -> Result<Board<'b>, Error> {
        // 文字だけに効くプロパティの場所は、文字のある文書だけが持つ
        let n = if text { PROPS.len().saturating_add(TEXT_PROPS.len()) } else { PROPS.len() };
        let mut b = Board {
            short: Shorthands::new(),
            text,
            rule_unsure: false,
            svg: false,
            budget,
            slots: MVec::with_capacity(budget, n)?,
            touched: MVec::with_capacity(budget, n)?,
            physical: [Slot::empty(); 2],
            logical: false,
            keep,
            cands: MVec::new(budget),
            decor: false,
        };
        b.slots.resize_to(n, Slot::empty())?;
        Ok(b)
    }

    /// 欄を空にする（分け直しのたび）。
    pub(crate) fn clear(&mut self) -> Result<(), Error> {
        for k in 0..self.touched.len() {
            self.budget.spend(cost::OP_STEP)?;
            if let Some(&id) = self.touched.get(k)
                && let Some(s) = self.slots.get_mut(usize::from(id))
            {
                s.set = 0;
            }
        }
        self.touched.clear();
        self.physical = [Slot::empty(); 2];
        self.logical = false;
        self.svg = true;
        Ok(())
    }

    /// 1 つの宣言 `spec`（展開したもの。`rec` は宣言ごとに求めたもの）を、空の欄に分けて置く。
    pub(crate) fn split(&mut self, spec: Specified, rec: Option<FontRec>) -> Result<(), Error> {
        self.clear()?;
        self.offer(spec.prop, Key::default(), spec, rec)
    }

    /// 置いた値（なければ None）。
    pub(crate) fn placed(&self, prop: PropertyId) -> Option<Specified> {
        self.slots.get(usize::from(prop)).filter(|s| s.set != 0).map(|s| s.spec)
    }

    pub(crate) fn shorthands(&self) -> &Shorthands {
        &self.short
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
            && self.svg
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
            let unsure = if self.rule_unsure { UNSURE_SUPPORTS } else { 0 };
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
        let weaker = s.set != 0 && key < s.key();
        if weaker && !self.keep {
            return Ok(());
        }
        let first = s.set == 0;
        let spec = if self.rule_unsure {
            let [a, b, c] = spec.pad;
            Specified { pad: [a, b | UNSURE_SUPPORTS, c], ..spec }
        } else {
            spec
        };
        if self.keep {
            self.cands.push(Cand { id: u32::from(prop), level: key.level(), slot: Slot::of(key, spec) })?;
            if weaker {
                return Ok(());
            }
        }
        *s = Slot::of(key, spec);
        if first {
            self.touched.push(prop)?;
        }
        Ok(())
    }

    /// カスタムプロパティ `name` の候補を覚える（勝ちは要素の終わりに選ぶ）。
    fn offer_custom(&mut self, name: u32, key: Key, spec: Specified) -> Result<(), Error> {
        let [a, b, c] = spec.pad;
        let unsure = if self.rule_unsure { UNSURE_SUPPORTS } else { 0 };
        let spec = Specified { pad: [a, b | unsure, c], ..spec };
        self.cands.push(Cand { id: CUSTOM_ID | name, level: key.level(), slot: Slot::of(key, spec) })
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
}

impl Out<'_, '_> {
    fn warn_invalid(&mut self, w: Warn) -> Result<(), Error> {
        if self.kind != Scope::Doc {
            return Ok(());
        }
        self.acc.warns.push(w)
    }

    fn node(&self) -> Option<&Node> {
        self.doc.node(self.cur)
    }

    /// 照らさなかった節の、始まりの印（写しの照らしだけ）。
    fn skipped(&self) -> u32 {
        if matches!(self.kind, Scope::Doc) { 0 } else { crate::style::shadow::ABSENT }
    }

    /// `index` を `last` まで書く（`last` より手前の、書いていない節には `skipped` の印を付ける）。
    fn fill_index(&mut self, last: usize, skipped: u32) -> Result<(), Error> {
        let start = self.acc.specs.len() as u32;
        while self.acc.index.len() <= last {
            self.budget.spend(cost::OP_STEP)?;
            let mark = if self.acc.index.len() < last { skipped } else { 0 };
            self.acc.index.push(start | mark)?;
        }
        if self.vars.is_some() {
            let start = self.acc.customs.len() as u32;
            while self.acc.custom_index.len() <= last {
                self.budget.spend(cost::OP_STEP)?;
                self.acc.custom_index.push(start)?;
            }
        }
        Ok(())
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
        let at = self.idx_base.saturating_add(e.saturating_sub(self.base) as usize);
        self.fill_index(at, self.skipped())?;
        if self.board.logical {
            self.board.vertical_sizes()?;
        }
        self.board.physical = [Slot::empty(); 2];
        // 候補を置いたプロパティだけを、番号の順に書き出す
        stable_sort(self.budget, self.board.touched.as_mut_slice(), |a, b| a < b)?;
        if self.vars.is_some() {
            if n.ns == NS_SVG {
                self.finish_pending(e)?;
            }
            self.board.cands.clear();
            self.board.clear()?;
            self.cur = NONE;
            return Ok(());
        }
        // 範囲の外の親は影の根の主の use で、分からないので効くとみなす。外側の参照先が兼ねるときは、写しのない文書と同じに、
        // 文書の照合で済んでいるとみる
        let parent_bits = match n.parent {
            NONE => 0,
            p if p >= self.base => self.box_bits.get(p.saturating_sub(self.base) as usize).copied().unwrap_or(0),
            _ if self.kind == Scope::Use => u8::MAX,
            _ => 0,
        };
        let mut marks = Marks::new(e, &n, self.input, parent_bits);
        for k in 0..self.board.touched.len() {
            self.budget.spend(cost::OP_STEP)?;
            let Some(&id) = self.board.touched.get(k) else { continue };
            let Some(s) = self.board.slots.get_mut(usize::from(id)) else { continue };
            s.set = 0;
            let spec = Specified { node: e, ..s.spec };
            if n.ns == NS_SVG {
                marks.add(&self.board.short, &spec, &mut self.acc.unsure, &mut self.acc.nested);
                self.acc.specs.push(spec)?;
            }
        }
        self.board.touched.clear();
        if let Some(x) = self.box_bits.get_mut(e.saturating_sub(self.base) as usize) {
            *x = marks.bits;
        }
        if let Some(w) = marks.warning(&n) {
            self.acc.warns.push(w)?;
        }
        self.cur = NONE;
        Ok(())
    }

    /// `var()` のある文書の要素：勝った値をそのまま書き（展開は後の段）、展開を待つ値の後ろに、戻る先になりうる候補を強い順に
    /// 置く。カスタムプロパティの勝ちもここで選ぶ。
    fn finish_pending(&mut self, e: u32) -> Result<(), Error> {
        let budget = self.budget;
        let Some(vars) = self.vars.as_deref() else { return Ok(()) };
        let Board { slots, touched, cands, .. } = &mut self.board;
        stable_sort(budget, cands.as_mut_slice(), |a, b| (a.id, a.slot.key()) < (b.id, b.slot.key()))?;
        let cands = cands.as_slice();
        // `at` から後ろの、`id` の候補の範囲の終わり
        let run_end = |at: usize, id: u32| -> Result<usize, Error> {
            let mut k = at;
            while cands.get(k).is_some_and(|c| c.id == id) {
                budget.spend(cost::OP_STEP)?;
                k = k.saturating_add(1);
            }
            Ok(k)
        };
        let mut at = 0usize;
        for &id in touched.as_slice() {
            budget.spend(cost::OP_STEP)?;
            let Some(s) = slots.get(usize::from(id)) else { continue };
            self.acc.specs.push(Specified { node: e, ..s.spec })?;
            self.acc.levels.push(s.key().level())?;
            let end = run_end(at, u32::from(id))?;
            let group = cands.get(at..end).unwrap_or(&[]);
            at = end;
            // 縦書きの組で決めた大きさは、戻る候補を持たない（勝てなければ書いていないのと同じ）
            if s.spec.wide != WIDE_PENDING || s.spec.pad[2] & VERTICAL_SIZE != 0 {
                continue;
            }
            // 戻る先は、sumie が読まない値なら次に弱い候補、`revert-layer` なら下の層でいちばん強い候補。展開を待たない候補で、
            // それまでのどの `revert-layer` から見ても下の層のものに着けば、その先には戻らない
            let mut floor = may_revert(vars, &s.spec).then(|| s.key().level());
            for c in group.iter().rev().skip(1) {
                budget.spend(cost::OP_STEP)?;
                self.acc.specs.push(Specified { node: e, ..c.slot.spec })?;
                self.acc.levels.push(c.level)?;
                if c.slot.spec.wide == WIDE_PENDING {
                    if may_revert(vars, &c.slot.spec) {
                        floor = Some(floor.map_or(c.level, |f| f.min(c.level)));
                    }
                } else if floor.is_none_or(|f| c.level < f) {
                    break;
                }
            }
        }
        // カスタムプロパティ：名前ごとに、いちばん強い候補と、それが `revert-layer` になりうるときに戻る候補
        while let Some(&first) = cands.get(at) {
            let end = run_end(at, first.id)?;
            let group = cands.get(at..end).unwrap_or(&[]);
            at = end.max(at.saturating_add(1));
            let mut level = None;
            for c in group.iter().rev() {
                budget.spend(cost::OP_STEP)?;
                if level.is_some_and(|l| c.level >= l) {
                    continue;
                }
                self.acc.customs.push(Custom {
                    name: c.id & !CUSTOM_ID,
                    decl: c.slot.spec.value.start,
                    unsure: u32::from(c.slot.spec.pad[1] & DECL_UNSURE),
                })?;
                if !may_revert(vars, &c.slot.spec) {
                    break;
                }
                level = Some(c.level);
            }
        }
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
            // `var()` のある属性の値（SVG の書き方の `transform` と `d` のほか）は、展開してから確かめる
            if name != b"transform"
                && name != b"d"
                && let Some(vars) = self.vars.as_deref_mut()
            {
                match vars.attribute(buf, src, a.value, id, a.pos)? {
                    Declared::Plain => {}
                    // 幾何の属性は、終わりの `!important` を受けない（Chrome と同じ。ほかの属性では効く）
                    Declared::Decl { important: true, .. } if GEOMETRY.contains(&name) => {
                        self.warn_invalid(Warn { pos: a.pos, kind: WarningKind::InvalidValue, pad: 0 })?;
                        continue;
                    }
                    Declared::Bad => {
                        self.warn_invalid(Warn { pos: a.pos, kind: WarningKind::InvalidValue, pad: 0 })?;
                        continue;
                    }
                    Declared::Decl { no, important } => {
                        let tier = if important { TIER_ATTR_IMPORTANT } else { TIER_ATTR };
                        if outer && matches!(name, b"width" | b"height") {
                            vars.root_side(no);
                        }
                        let key = Key { tier, idx: k as u32, ..Key::default() };
                        self.board.offer(id, key, pending(e, id, src, ORIGIN_ATTR, no), None)?;
                        continue;
                    }
                }
            }
            let w = wide(buf, a.value, self.budget)?;
            let cx = Ctx { attr: true, unitless: true, numbers: true, viewport: self.viewport };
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
            let rec = if w.is_none() { self.board.short.mask_rec(id, buf, a.value, true, self.budget)? } else { None };
            // 文字の値のバイト（属性で読むのは `font-variant` と `text-decoration`）
            let rec = if self.board.text && w.is_none() && rec.is_none() {
                text_rec(id, buf, a.value, cx, self.budget)?
            } else {
                rec
            };
            self.board.offer(id, Key { tier: TIER_ATTR, idx: k as u32, ..Key::default() }, spec, rec)?;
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
            let info = match self.vars.as_deref_mut() {
                Some(v) => declare(v, buf, src, d, ORIGIN_STYLE, n.pos, self.viewport, budget)?,
                None => check_decl(buf, d, ORIGIN_STYLE, self.viewport, budget)?,
            };
            if info.prop == PROP_NONE {
                continue;
            }
            if info.ok == DECL_BAD {
                self.warn_invalid(Warn { pos: n.pos, kind: WarningKind::InvalidValue, pad: 0 })?;
                continue;
            }
            let tier = if d.important != 0 { TIER_STYLE_IMPORTANT } else { TIER_STYLE };
            let key = Key { tier, idx: k as u32, ..Key::default() };
            if info.ok == DECL_VAR {
                self.offer_var(key, &info, src, ORIGIN_STYLE)?;
                continue;
            }
            let spec = Specified {
                node: e,
                value: d.value,
                prop: info.prop,
                src,
                origin: ORIGIN_STYLE,
                wide: info.wide,
                pad: [0; 3],
            };
            // まとめの長い名前の範囲などを、ここで（宣言ごとに 1 度）求める
            let font = if info.wide == WIDE_NONE {
                decl_rec(&self.board.short, self.board.text, self.viewport, info.prop, buf, d.value, budget)?
            } else {
                None
            };
            self.board.offer(info.prop, key, spec, font)?;
        }
        Ok(())
    }

    /// `var()` のある宣言（`info.font` は [`Vars`] の番号）かカスタムプロパティを候補にする。
    fn offer_var(&mut self, key: Key, info: &DeclInfo, src: u8, origin: u8) -> Result<(), Error> {
        let no = info.font;
        if info.prop == PROP_CUSTOM {
            let name = self.vars.as_deref().map_or(NONE, |v| v.name(no));
            return self.board.offer_custom(name, key, pending(self.cur, info.prop, src, origin, no));
        }
        self.board.offer(info.prop, key, pending(self.cur, info.prop, src, origin, no), None)
    }
}

/// `var()` の展開を待つ宣言（`no` は [`Vars`] の番号）の指定の値。
fn pending(node: u32, prop: PropertyId, src: u8, origin: u8, no: u32) -> Specified {
    Specified { node, value: Span { start: no, end: no }, prop, src, origin, wide: WIDE_PENDING, pad: [0; 3] }
}

/// `var()` のある文書の宣言の確かめ：カスタムプロパティと `var()` のある宣言は [`Vars`] の表に入れ（[`DECL_VAR`]）、ほかは
/// [`check_decl`] と同じ。`pos` は警告の位置。
#[allow(clippy::too_many_arguments, reason = "宣言の文脈をまとめて渡す")]
fn declare(
    vars: &mut Vars<'_>,
    text: &[u8],
    src: u8,
    d: &Decl,
    origin: u8,
    pos: u32,
    viewport: bool,
    budget: &Budget<'_>,
) -> Result<DeclInfo, Error> {
    let (prop, found) = if let Some(name) = vars.custom_name(text, d.name, d.name_escaped != 0)? {
        (PROP_CUSTOM, vars.custom(text, src, d.value, name, pos)?)
    } else {
        if d.calls & CALL_VAR == 0 {
            return check_decl(text, d, origin, viewport, budget);
        }
        let Some(id) = decl_prop(text, d, budget)? else {
            return Ok(DeclInfo { prop: PROP_NONE, wide: 0, ok: DECL_BAD, font: NONE });
        };
        (id, vars.property(text, src, d.value, id, pos)?)
    };
    Ok(match found {
        Declared::Decl { no, .. } => DeclInfo { prop, wide: WIDE_PENDING, ok: DECL_VAR, font: no },
        _ => DeclInfo { prop, wide: 0, ok: DECL_BAD, font: NONE },
    })
}

/// 展開したら `revert-layer` になりうる宣言か（値の自分の字に `revert-layer` がある。カスタムプロパティの値が `revert-layer` に
/// なることはないので、ほかの宣言の字からは来ない）。
fn may_revert(vars: &Vars<'_>, spec: &Specified) -> bool {
    spec.wide == WIDE_PENDING && vars.reverts(spec.value.start)
}

/// 要素の決めた値から求める印：値の分からない条件・CSS の箱・文字の影。カスケードの終わりと、`var()` の展開のあとが使う。
pub(crate) struct Marks {
    node: u32,
    /// 幅と高さが属性だけで決まる要素か
    nested: bool,
    /// 親の [`Marks::bits`]（`inherit` が受け継ぐ）
    parent: u8,
    /// CSS の箱のプロパティの効く印（`props::BOX_ROOT` など）
    pub(crate) bits: u8,
    shadow: bool,
}

impl Marks {
    pub(crate) fn new(node: u32, n: &Node, input: &[u8], parent: u8) -> Marks {
        let nested = match n.local.of(input) {
            b"use" | b"symbol" => true,
            b"svg" => n.parent != NONE,
            _ => false,
        };
        Marks { node, nested, parent, bits: 0, shadow: false }
    }

    /// 決めた値 `spec` を見る。
    pub(crate) fn add(&mut self, short: &Shorthands, spec: &Specified, unsure: &mut u32, nested: &mut NestedSize) {
        if spec.pad[1] & DECL_UNSURE != 0 {
            if short.is_size(spec.prop) && self.nested {
                nested.unsure = first_node(nested.unsure, self.node);
            } else {
                *unsure = first_node(*unsure, self.node);
            }
        }
        nested.inherited |= spec.wide == WIDE_INHERIT && short.is_size(spec.prop);
        let kind = prop(spec.prop).map(|p| p.kind);
        // CSS の箱のプロパティで初期の値と同じ絵にならない値（と、それを `inherit` で受け継ぐもの）の印
        if let Some(Kind::CssBox(rule)) = kind {
            let scope = rule.scope();
            if spec.wide == WIDE_NONE && spec.pad[0] & BOX_ON != 0 {
                self.bits |= scope;
            } else if spec.wide == WIDE_INHERIT {
                self.bits |= scope & self.parent;
            }
        }
        // 文字の影（描かない。宣言した要素で 1 度だけ警告する）
        self.shadow |= spec.pad[0] != 0 && spec.wide == WIDE_NONE && kind == Some(Kind::Byte(text::ByteRule::Shadow));
    }

    /// 描かずに警告するもの（根の箱は根でだけ効き、outline はどの要素にも効く。要素ごとに 1 度。ADR-113 (2)）。
    pub(crate) fn warning(&self, n: &Node) -> Option<Warn> {
        let applies = self.bits & crate::style::props::BOX_OUTLINE != 0
            || (self.bits & crate::style::props::BOX_ROOT != 0 && n.parent == NONE)
            || self.shadow;
        (n.ns == NS_SVG && applies).then_some(Warn { pos: n.pos, kind: WarningKind::IgnoredProperty, pad: 0 })
    }
}

impl MatchSink for Out<'_, '_> {
    fn element(&mut self, node: u32) -> Result<(), Error> {
        self.finish_element()?;
        self.cur = node;
        self.board.svg = self.node().is_some_and(|n| n.ns == NS_SVG);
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
            if info.prop == PROP_NONE || info.ok == DECL_BAD {
                continue;
            }
            let important = d.important != 0;
            let key = Key {
                tier: if important { TIER_RULE_IMPORTANT } else { TIER_RULE },
                layer: if important { u32::MAX.saturating_sub(rank) } else { rank },
                spec,
                order: r.order,
                idx: k,
            };
            self.board.rule_unsure = self.active.get(rule as usize).copied() == Some(COND_UNKNOWN);
            if info.ok == DECL_VAR {
                let r = self.offer_var(key, &info, SRC_SHEET, ORIGIN_RULE);
                self.board.rule_unsure = false;
                r?;
                continue;
            }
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
            let r = self.board.offer(info.prop, key, s, font);
            self.board.rule_unsure = false;
            r?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
