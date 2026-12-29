//! 文字の計算した値（FR-TX-03・04・07・09。ADR-223・ADR-225・ADR-227）。
//!
//! 文字だけに効く値は [`Computed`] に欄を足さず、この型に分けて持つ：[`Computed`] はたどりが深さごとに積むので、欄を足すと文字のない
//! 文書まで手間と確保が増える。文字のたどり（`doc::textflow`）だけが、`text` に着いたときに祖先の分から求める。
//!
//! - 長さの決まらない値（書体の並び・feature・軸）は、宣言の場所（[`TextDecl`]）のまま持つ。読むのは組版の前（`style::text` の口）
//! - 字の間・語の間の % は割合のまま受け継ぎ、使う要素の文字の大きさで解く（[`TextValues::letter_spacing`]。B10）。Chrome は、画面での
//!   大きさに対する % をユーザー単位として使うので、画面への倍率も掛ける（`em` は掛けない）
//! - 言語は、いちばん近い `xml:lang` か `lang` の属性の番号（同じ要素に両方あれば `xml:lang`。空なら言語なし）
//! - 空白の扱いだけは要素の種類（[`Role`]）で決まりが違う：`text` は親から受け継がず、`xml:space` か `collapse` に戻る（Chrome の既定の
//!   規則。CSS の `white-space` が勝つ）。`xml:space` が効くのは `text` と `tspan` だけ

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind as Tk, ident_is};
use crate::error::Error;
use crate::math;
use crate::mem::{Frozen, MVec, Plain};
use crate::style::cascade::{Specified, WIDE_INHERIT, WIDE_INITIAL, WIDE_NONE, WIDE_REVERT, WIDE_UNSET};
use crate::style::computed::{
    Axis, Base, Bufs, Computed, FX_CONTENTS, Metric, carried_code, carried_length, numbers_of, resolve, unitless_of,
    upright,
};
use crate::style::props::{FONT_STRETCH, PROPS, PropertyId, TEXT_PROPS, lookup, prop};
use crate::style::text::{self, TRANSFORM_NONE, TRIM_NORMAL, VariantSet, WS_COLLAPSE, WS_PRESERVE, WS_WRAP};
use crate::values::{MathAt, Unit, Values};
use crate::xml::lex::Span;
use crate::xml::{KIND_ELEMENT, NONE, NS_NONE, NS_SVG, NS_XML, Node, XmlDoc};

/// 宣言の場所（置き場 `src` の中の範囲）。`set` が 0 なら初期の値。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct TextDecl {
    pub(crate) span: Span,
    pub(crate) src: u8,
    pub(crate) set: u8,
    pub(crate) pad: [u8; 2],
}

impl Plain for TextDecl {}

/// 傾きの種類（`font-style`。角度は [`TextValues::angle`]）。
pub(crate) const SLANT_NORMAL: u8 = 0;
pub(crate) const SLANT_ITALIC: u8 = 1;
pub(crate) const SLANT_OBLIQUE: u8 = 2;
/// `oblique` だけを書いたときの角度（CSS Fonts 4 §2.4）。
const OBLIQUE_ANGLE: f64 = 14.0;

/// `font-kerning`（`auto` と `normal` は別の値：境で組版の区切りが切れる。Chrome と同じ）。
pub(crate) const KERN_AUTO: u8 = 0;
pub(crate) const KERN_NORMAL: u8 = 1;
pub(crate) const KERN_NONE: u8 = 2;

/// `text-anchor`。
pub(crate) const ANCHOR_START: u8 = 0;
pub(crate) const ANCHOR_MIDDLE: u8 = 1;
pub(crate) const ANCHOR_END: u8 = 2;

/// 要素の直の字の基準線が動く印（[`TextValues::baseline`]）：`dominant-baseline`・`alignment-baseline`（書いた要素の直の字だけ）・
/// `baseline-shift`（書いた要素の中の字の全部）。
pub(crate) const BASE_DOMINANT: u8 = 1;
pub(crate) const BASE_ALIGNMENT: u8 = 2;
pub(crate) const BASE_SHIFT: u8 = 4;

/// `dominant-baseline` の計算した言葉の種類（受け継ぐのは言葉で、決まった基準線ではない）。
///
/// `auto`：`text` の決まった基準線（`text` とその外では、動かない）
const WORD_AUTO: u8 = 0;
/// `no-change`・`reset-size`：箱のある親の決まった基準線（ほかの言葉は [`LINE_ALPHABETIC`] など）
const WORD_PARENT: u8 = 8;

/// 決まった基準線の種類（0 は書いていないのと同じ）。`alphabetic`・`use-script` は、横書きでは動かない。
pub(crate) const LINE_ALPHABETIC: u8 = 1;
pub(crate) const LINE_MIDDLE: u8 = 2;
pub(crate) const LINE_CENTRAL: u8 = 3;
pub(crate) const LINE_HANGING: u8 = 4;
pub(crate) const LINE_MATHEMATICAL: u8 = 5;
pub(crate) const LINE_TOP: u8 = 6;
pub(crate) const LINE_BOTTOM: u8 = 7;

/// 基準線の言葉の種類（ほかの言葉は 0）。
fn line_kind(buf: &[u8], value: Span, budget: &Budget<'_>) -> Result<u8, Error> {
    for (kind, words) in [
        (LINE_ALPHABETIC, &[&b"alphabetic"[..], b"use-script"][..]),
        (LINE_MIDDLE, &[b"middle"]),
        (LINE_CENTRAL, &[b"central"]),
        (LINE_HANGING, &[b"hanging"]),
        (LINE_MATHEMATICAL, &[b"mathematical"]),
        (LINE_TOP, &[b"text-before-edge", b"before-edge"]),
        (LINE_BOTTOM, &[b"text-after-edge", b"after-edge", b"ideographic"]),
    ] {
        if is_word(buf, value, words, budget)? {
            return Ok(kind);
        }
    }
    Ok(0)
}

/// 自分の `alignment-baseline`・`baseline-shift`（受け継がないが、`inherit` が親の言葉を見る）：`alphabetic`・ほかの動く言葉・0 でない
/// ずれ（どれもなければ `baseline`）。
const OWN_ALPHABETIC: u8 = 1;
const OWN_ALIGNMENT: u8 = 2;
const OWN_SHIFT: u8 = 4;
/// ずれが `sub`・`super`（どちらでもなければ長さ：[`TextValues::own_shift`]）
const OWN_SUB: u8 = 8;
const OWN_SUPER: u8 = 16;
const OWN_SHIFTS: u8 = OWN_SHIFT | OWN_SUB | OWN_SUPER;

/// `baseline-shift` の和の頭打ち。
const MOST_SHIFT: f64 = 1e30;

/// 文字の計算した値。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextValues {
    /// `font-family`（`style::text::families`）
    pub(crate) family: TextDecl,
    /// `font-feature-settings`（`style::text::features`）・`font-variation-settings`（`style::text::variations`）
    pub(crate) features: TextDecl,
    pub(crate) variations: TextDecl,
    /// 文字の大きさ（[`Computed::font_size`] と同じ。0 なら字を描かない）
    pub(crate) size: f64,
    /// 太さ（1〜1000）・幅（%）・`oblique` の角度（度。ほかは 0）
    pub(crate) weight: f64,
    pub(crate) stretch: f64,
    pub(crate) angle: f64,
    /// `font-size-adjust` の数（`from-font` なら 0）
    pub(crate) adjust: f64,
    /// 字の間・語の間（% か % の混ざった計算なら、文字の大きさに対するもの。[`TextValues::letter_spacing`]・[`TextValues::word_spacing`] で解く）
    letter: f64,
    word: f64,
    /// 直の字に効く `baseline-shift` の和（ユーザー単位。上が正）：長さと % の分と、`sub`・`super` を書いた要素の文字の大きさの和（`super`
    /// が正。書体の高さの半分を掛ける）
    pub(crate) shift: f64,
    pub(crate) shift_em: f64,
    /// 自分の `baseline-shift` の長さ
    own_shift: f64,
    /// `font-size-adjust: from-font` を書いた要素（値を持つ並びの中の番号。書いた要素の書体で数に直してから受け継ぐ）
    pub(crate) adjust_owner: u32,
    /// 言語を書いた属性（`XmlDoc::attrs` の番号。なければ NONE）
    lang_at: u32,
    letter_pct: u8,
    word_pct: u8,
    /// [`SLANT_NORMAL`] など
    pub(crate) slant: u8,
    /// `font-size-adjust` の計量（`style::text::ADJUST_NONE` など）と、`from-font` か
    pub(crate) adjust_metric: u8,
    pub(crate) adjust_from: u8,
    /// `font-variant-*`
    pub(crate) variant: VariantSet,
    /// `font-synthesis-*` で合成してよいか（太さ・傾き・小型の大文字）
    pub(crate) synth: [u8; 3],
    /// `font-optical-sizing: auto` か
    pub(crate) optical: u8,
    /// [`KERN_AUTO`] など
    pub(crate) kerning: u8,
    /// `style::text::TRIM_NORMAL` など
    pub(crate) trim: u8,
    /// `text-rendering`（0 `auto`・1 `optimizeSpeed`・2 `optimizeLegibility`・3 `geometricPrecision`）
    pub(crate) rendering: u8,
    /// [`ANCHOR_START`] など
    pub(crate) anchor: u8,
    /// `direction: rtl` か
    pub(crate) rtl: u8,
    /// `unicode-bidi`（0 `normal`・1 `embed`・2 `isolate`・3 `bidi-override`・4 `isolate-override`・5 `plaintext`。受け継がない）
    pub(crate) bidi: u8,
    /// 空白の扱い（[`WS_COLLAPSE`]・[`WS_PRESERVE`]・`style::text::WS_BREAKS`）と、折り返す値か（[`WS_WRAP`]）
    pub(crate) space: u8,
    pub(crate) wrap: u8,
    /// `style::text::TRANSFORM_NONE` など
    pub(crate) transform: u8,
    /// 自分と祖先の飾りの線（`style::text::LINE_UNDER` など。中の `none` では消えない）
    pub(crate) lines: u8,
    /// 自分の `text-decoration-line`（受け継がないが、`inherit` が写す。箱のない要素のものも）
    pub(crate) own_lines: u8,
    /// 直の字の基準線が動く印（[`BASE_DOMINANT`] など。箱のない要素では、箱のある親のもの。`text` の外では 0）
    pub(crate) baseline: u8,
    /// `dominant-baseline` の言葉（[`WORD_AUTO`] など）
    base_word: u8,
    /// `alignment-baseline` と `baseline-shift` の自分の言葉（[`OWN_ALPHABETIC`] など）
    base_own: u8,
    /// `dominant-baseline` の決まった基準線（[`LINE_ALPHABETIC`] など）：箱のあるいちばん近い要素（自分も）と、`text`
    base_box: u8,
    base_text: u8,
    /// 自分の `alignment-baseline`（[`LINE_ALPHABETIC`] など）
    base_align: u8,
    /// 直の字の基準線を決めるもの（[`LINE_ALPHABETIC`] など）：`text` と、要素の `dominant-baseline`（`auto` なら 0）・`alignment-baseline`
    pub(crate) base: [u8; 3],
    /// 縦書きか（[`Computed::vertical`] と同じ）
    pub(crate) vertical: u8,
    /// `text-orientation`（`style::text::ORIENT_MIXED` など）
    pub(crate) orient: u8,
    pad: [u8; 1],
}

impl Plain for TextValues {}

impl TextValues {
    /// 初期の値（根の要素の親）。
    pub(crate) fn initial(size: f64) -> TextValues {
        TextValues {
            family: TextDecl::default(),
            features: TextDecl::default(),
            variations: TextDecl::default(),
            size,
            weight: 400.0,
            stretch: 100.0,
            angle: 0.0,
            adjust: 0.0,
            letter: 0.0,
            word: 0.0,
            shift: 0.0,
            shift_em: 0.0,
            own_shift: 0.0,
            adjust_owner: NONE,
            lang_at: NONE,
            letter_pct: 0,
            word_pct: 0,
            slant: SLANT_NORMAL,
            adjust_metric: text::ADJUST_NONE,
            adjust_from: 0,
            variant: VariantSet::default(),
            synth: [1; 3],
            optical: 1,
            kerning: KERN_AUTO,
            trim: TRIM_NORMAL,
            rendering: 0,
            anchor: ANCHOR_START,
            rtl: 0,
            bidi: 0,
            space: WS_COLLAPSE,
            wrap: WS_WRAP,
            transform: TRANSFORM_NONE,
            lines: 0,
            own_lines: 0,
            baseline: 0,
            base_word: WORD_AUTO,
            base_own: 0,
            base_box: 0,
            base_text: 0,
            base_align: 0,
            base: [0; 3],
            vertical: 0,
            orient: text::ORIENT_MIXED,
            pad: [0; 1],
        }
    }

    /// 字の間（ユーザー単位。`screen` は % の値に掛ける、画面への倍率）。
    pub(crate) fn letter_spacing(&self, screen: f64) -> f64 {
        self.spacing(self.letter, self.letter_pct, screen)
    }

    /// 語の間（ユーザー単位。`screen` は [`TextValues::letter_spacing`] と同じ）。
    pub(crate) fn word_spacing(&self, screen: f64) -> f64 {
        self.spacing(self.word, self.word_pct, screen)
    }

    fn spacing(&self, v: f64, code: u8, screen: f64) -> f64 {
        let v = if code != 0 { carried_length(code, v).on(Some(self.size * screen)).unwrap_or(0.0) } else { v };
        if v.is_finite() { v } else { 0.0 }
    }

    /// 字の間か語の間が、割合と長さに分けられない計算（`min(1px, 5%)` など）で、書いた要素と違う文字の大きさでは解けないか。
    pub(crate) fn unfit_spacing(&self, screen: f64) -> bool {
        let lost = |code: u8, v: f64| {
            let l = carried_length(code, v);
            code != 0 && l.unit == Unit::Split && l.on(Some(self.size * screen)).is_none()
        };
        lost(self.letter_pct, self.letter) || lost(self.word_pct, self.word)
    }

    /// 飾りの線と、決まった基準線（どれも Chrome と同じ）。箱のない要素（`display: contents`）では自分の線と基準線は効かず、親 `parent` の
    /// 分のまま（`dominant-baseline` の言葉だけは、中の箱のある要素が受け継いで効く）。
    fn settle(&mut self, parent: &TextValues, role: Role, boxless: bool) {
        if boxless {
            (self.lines, self.baseline) = (parent.lines, parent.baseline);
            (self.base_box, self.base_text) = (parent.base_box, parent.base_text);
            (self.base, self.shift, self.shift_em) = (parent.base, parent.shift, parent.shift_em);
            return;
        }
        // 線の形は、線をいちばん近くで書いた要素のもの
        let shape = if self.own_lines & text::LINE_KINDS != 0 { self.own_lines } else { parent.lines };
        self.lines = ((self.own_lines | parent.lines) & text::LINE_KINDS) | (shape & !text::LINE_KINDS);
        let inside = matches!(role, Role::Span | Role::Link);
        let dominant = match self.base_word {
            WORD_PARENT => parent.base_box,
            WORD_AUTO if inside => parent.base_text,
            kind => kind,
        };
        self.base_box = dominant;
        self.base_text = match role {
            Role::Outer => 0,
            Role::Text => dominant,
            Role::Span | Role::Link => parent.base_text,
        };
        self.baseline = 0;
        (self.base, self.shift, self.shift_em) = ([0; 3], 0.0, 0.0);
        if role == Role::Outer {
            return;
        }
        let own = if self.base_word == WORD_AUTO { 0 } else { dominant };
        // `text` に書いた `alignment-baseline` は効かない
        self.base = [self.base_text, own, if inside { self.base_align } else { 0 }];
        if inside {
            (self.shift, self.shift_em) = (parent.shift, parent.shift_em);
        }
        if self.base_own & OWN_SUPER != 0 {
            self.shift_em += self.size;
        } else if self.base_own & OWN_SUB != 0 {
            self.shift_em -= self.size;
        } else if self.base_own & OWN_SHIFT != 0 {
            self.shift += self.own_shift;
        }
        self.shift = math::clamp(self.shift, -MOST_SHIFT, MOST_SHIFT);
        self.shift_em = math::clamp(self.shift_em, -MOST_SHIFT, MOST_SHIFT);
        // `alignment-baseline: alphabetic` は `dominant-baseline` の言葉を打ち消すが、`auto` は打ち消さない
        if self.base_own & OWN_ALIGNMENT != 0 {
            self.baseline |= BASE_ALIGNMENT;
        } else if dominant > LINE_ALPHABETIC && (self.base_own & OWN_ALPHABETIC == 0 || self.base_word == WORD_AUTO) {
            self.baseline |= BASE_DOMINANT;
        }
        if self.base_own & OWN_SHIFT != 0 || (inside && parent.baseline & BASE_SHIFT != 0) {
            self.baseline |= BASE_SHIFT;
        }
    }

    /// 言語を書いた属性（`XmlDoc::attrs` の番号。なければ NONE）。同じ番号なら、[`TextValues::lang`] の札も同じ。
    pub(crate) fn lang_attr(&self) -> u32 {
        self.lang_at
    }

    /// 言語の札（書いていないか空なら空）。
    pub(crate) fn lang<'a>(&self, doc: &'a XmlDoc, input: &'a [u8]) -> &'a [u8] {
        attr_at(doc, input, self.lang_at).unwrap_or(b"")
    }
}

/// 要素の種類（空白の扱いと、受け継がない基準線の値の効き方が違う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// `text` の外（祖先）
    Outer,
    /// `text`
    Text,
    /// `tspan`（`display: contents` も）
    Span,
    /// 文字の中の `a`
    Link,
}

/// 値の欄（[`TextIds`] の表の中身。0 は文字の値でない）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Slot {
    None,
    Family,
    Features,
    Variations,
    Weight,
    Stretch,
    Style,
    Adjust,
    Letter,
    Word,
    Caps,
    Ligatures,
    Numeric,
    EastAsian,
    Position,
    SynthWeight,
    SynthStyle,
    SynthCaps,
    Optical,
    Kerning,
    Trim,
    Orientation,
    Rendering,
    Anchor,
    Direction,
    Bidi,
    Space,
    Wrap,
    Transform,
    Lines,
    Dominant,
    Alignment,
    Shift,
}

const SLOTS: [(&[u8], Slot); 32] = [
    (b"font-family", Slot::Family),
    (b"font-feature-settings", Slot::Features),
    (b"font-variation-settings", Slot::Variations),
    (b"font-weight", Slot::Weight),
    (b"font-stretch", Slot::Stretch),
    (b"font-style", Slot::Style),
    (b"font-size-adjust", Slot::Adjust),
    (b"letter-spacing", Slot::Letter),
    (b"word-spacing", Slot::Word),
    (b"font-variant-caps", Slot::Caps),
    (b"font-variant-ligatures", Slot::Ligatures),
    (b"font-variant-numeric", Slot::Numeric),
    (b"font-variant-east-asian", Slot::EastAsian),
    (b"font-variant-position", Slot::Position),
    (b"font-synthesis-weight", Slot::SynthWeight),
    (b"font-synthesis-style", Slot::SynthStyle),
    (b"font-synthesis-small-caps", Slot::SynthCaps),
    (b"font-optical-sizing", Slot::Optical),
    (b"font-kerning", Slot::Kerning),
    (b"text-spacing-trim", Slot::Trim),
    (b"text-orientation", Slot::Orientation),
    (b"text-rendering", Slot::Rendering),
    (b"text-anchor", Slot::Anchor),
    (b"direction", Slot::Direction),
    (b"unicode-bidi", Slot::Bidi),
    (b"white-space-collapse", Slot::Space),
    (b"text-wrap-mode", Slot::Wrap),
    (b"text-transform", Slot::Transform),
    (b"text-decoration-line", Slot::Lines),
    (b"dominant-baseline", Slot::Dominant),
    (b"alignment-baseline", Slot::Alignment),
    (b"baseline-shift", Slot::Shift),
];

/// プロパティの番号から値の欄への表（1 度だけ引いて作る）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct TextIds {
    slots: [Slot; PROPS.len().saturating_add(TEXT_PROPS.len())],
}

impl TextIds {
    pub(crate) fn new() -> TextIds {
        let mut slots = [Slot::None; PROPS.len().saturating_add(TEXT_PROPS.len())];
        for (name, slot) in SLOTS {
            if let Some(x) = lookup(name, false).and_then(|id| slots.get_mut(usize::from(id))) {
                *x = slot;
            }
        }
        TextIds { slots }
    }

    fn slot(&self, id: PropertyId) -> Slot {
        self.slots.get(usize::from(id)).copied().unwrap_or(Slot::None)
    }
}

/// 文字の段が読む属性の場所（`XmlDoc::attrs` の番号。なければ NONE）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextAttrs {
    /// 言語（同じ要素に両方あれば `xml:lang`。どの要素でも）
    lang: u32,
    /// `xml:space`（ここから先は `text`・`tspan`・`textPath` だけ）
    space: u32,
    /// `x`・`y`・`dx`・`dy`（`textPath` では効かないので NONE）
    pub(crate) places: [u32; 4],
    pub(crate) rotate: u32,
    pub(crate) length: u32,
    pub(crate) adjust: u32,
}

impl Plain for TextAttrs {}

impl TextAttrs {
    const NONE: TextAttrs =
        TextAttrs { lang: NONE, space: NONE, places: [NONE; 4], rotate: NONE, length: NONE, adjust: NONE };

    /// 要素の属性から集める（見た属性ごとに払う）。
    fn from_attrs(doc: &XmlDoc, input: &[u8], n: &Node, budget: &Budget<'_>) -> Result<TextAttrs, Error> {
        let mut out = TextAttrs::NONE;
        let local = n.local.of(input);
        let path = local == b"textPath";
        let holds = path || matches!(local, b"text" | b"tspan");
        let mut lang = NS_NONE;
        for (i, a) in (n.attrs.start..).zip(doc.attrs_of(n)) {
            budget.spend(cost::OP_STEP)?;
            let [x, y, dx, dy] = &mut out.places;
            let to = match (a.ns, a.local.of(input)) {
                (NS_XML | NS_NONE, b"lang") => {
                    if a.ns != NS_XML && lang == NS_XML {
                        continue;
                    }
                    lang = a.ns;
                    &mut out.lang
                }
                _ if !holds => continue,
                (NS_XML, b"space") => &mut out.space,
                (NS_NONE, b"textLength") => &mut out.length,
                (NS_NONE, b"lengthAdjust") => &mut out.adjust,
                _ if path => continue,
                (NS_NONE, b"x") => x,
                (NS_NONE, b"y") => y,
                (NS_NONE, b"dx") => dx,
                (NS_NONE, b"dy") => dy,
                (NS_NONE, b"rotate") => &mut out.rotate,
                _ => continue,
            };
            *to = i;
        }
        Ok(out)
    }
}

/// 節ごとの [`TextAttrs`]（文字のある文書だけが持つ）。`use` の写しの数だけ祖先と文字の要素の値を求め直すので、属性は文書で 1 度だけ
/// なめておく。
#[derive(Debug)]
pub(crate) struct TextAttrTable {
    /// 節ごとの `rows` の番号（なければ NONE）
    at: Frozen<u32>,
    rows: Frozen<TextAttrs>,
}

impl TextAttrTable {
    pub(crate) fn empty(budget: &Budget<'_>) -> TextAttrTable {
        TextAttrTable { at: MVec::new(budget_ref(budget)).freeze(), rows: MVec::new(budget_ref(budget)).freeze() }
    }

    pub(crate) fn read(doc: &XmlDoc, input: &[u8], budget: &Budget<'_>) -> Result<TextAttrTable, Error> {
        let budget = budget_ref(budget);
        let mut at = MVec::with_capacity(budget, doc.nodes.len())?;
        let mut rows = MVec::new(budget);
        for n in doc.nodes.as_slice() {
            budget.spend(cost::OP_STEP)?;
            let row = if n.kind == KIND_ELEMENT && n.ns == NS_SVG {
                TextAttrs::from_attrs(doc, input, n, budget)?
            } else {
                TextAttrs::NONE
            };
            if row == TextAttrs::NONE {
                at.push(NONE)?;
            } else {
                at.push(rows.len() as u32)?;
                rows.push(row)?;
            }
        }
        // ぴったりの容量に写す
        let mut exact = MVec::with_capacity(budget, rows.len())?;
        exact.append_slice(rows.as_slice())?;
        Ok(TextAttrTable { at: at.freeze(), rows: exact.freeze() })
    }

    pub(crate) fn of(&self, node: u32) -> TextAttrs {
        let row = self.at.as_slice().get(node as usize).copied().unwrap_or(NONE);
        self.rows.as_slice().get(row as usize).copied().unwrap_or(TextAttrs::NONE)
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.at.bytes().saturating_add(self.rows.bytes())
    }
}

/// 番号の属性の値。
pub(crate) fn attr_at<'a>(doc: &'a XmlDoc, input: &'a [u8], at: u32) -> Option<&'a [u8]> {
    doc.attrs.as_slice().get(at as usize).map(|a| doc.value(input, a))
}

/// 計算に要る、要素の外のもの。
#[derive(Clone, Copy)]
pub(crate) struct TextCx<'a> {
    pub(crate) doc: &'a XmlDoc,
    pub(crate) bufs: Bufs<'a>,
    pub(crate) ids: &'a TextIds,
    pub(crate) base: Base,
}

/// 要素の文字の計算した値を求める。`parent` は親の値、`specs` は要素の指定の値、`c` は要素の計算した値（文字の大きさ・行の高さ・
/// 書字の向き）、`own` はこの要素の値を置く番号（[`TextValues::adjust_owner`]）。
#[allow(clippy::too_many_arguments, reason = "要素の文脈をまとめて渡す")]
pub(crate) fn text_values(
    cx: &TextCx<'_>,
    parent: &TextValues,
    specs: &[Specified],
    attrs: TextAttrs,
    role: Role,
    c: &Computed,
    own: u32,
    budget: &Budget<'_>,
) -> Result<TextValues, Error> {
    let budget = budget_ref(budget);
    budget.spend(cost::TEXT_VALUES)?;
    let init = TextValues::initial(cx.base.default_font);
    // 受け継がないものは初期の値から
    let mut v = TextValues {
        size: c.font_size,
        vertical: c.vertical,
        bidi: 0,
        base_own: 0,
        base_align: 0,
        own_shift: 0.0,
        own_lines: 0,
        ..*parent
    };
    let (mut space, mut wrap) = (None, None);
    for s in specs {
        budget.spend(cost::OP_STEP)?;
        let slot = cx.ids.slot(s.prop);
        if slot == Slot::None {
            continue;
        }
        if slot == Slot::Space {
            space = Some(*s);
            continue;
        }
        if slot == Slot::Wrap {
            wrap = Some(*s);
            continue;
        }
        let inherited = prop(s.prop).is_some_and(|p| p.inherited);
        // 全体の言葉は、値を写す相手（親か初期の値）
        let from = match s.wide {
            WIDE_INHERIT => Some(parent),
            WIDE_UNSET | WIDE_REVERT if inherited => Some(parent),
            WIDE_INITIAL | WIDE_UNSET | WIDE_REVERT => Some(&init),
            WIDE_NONE => None,
            _ => continue,
        };
        match from {
            Some(from) => copy_slot(&mut v, slot, from),
            None => read_slot(&mut v, slot, s, cx, parent, c, own, budget)?,
        }
    }
    v.settle(parent, role, c.fx & FX_CONTENTS != 0);
    // 言語
    if attrs.lang != NONE {
        v.lang_at = attrs.lang;
    }
    (v.space, v.wrap) = ws_pair(cx, parent, space, wrap, attrs, role);
    Ok(v)
}

/// 空白を残すか（`white-space-collapse`）と、折り返す値か（`text-wrap-mode`）。
fn ws_pair(
    cx: &TextCx<'_>,
    parent: &TextValues,
    space: Option<Specified>,
    wrap: Option<Specified>,
    attrs: TextAttrs,
    role: Role,
) -> (u8, u8) {
    // 宣言の値（`text` には受け継ぎより強い既定の規則（`collapse nowrap`）がある）
    let declared = |s: Specified, initial: u8, ruled: u8, parent: u8| match s.wide {
        WIDE_NONE => s.pad[0],
        WIDE_INITIAL => initial,
        WIDE_REVERT if role == Role::Text => ruled,
        _ => parent,
    };
    let attr = match role {
        Role::Text | Role::Span => attr_at(cx.doc, cx.bufs.input, attrs.space),
        Role::Outer | Role::Link => None,
    };
    let unset = match (attr, role) {
        (Some(b"preserve"), _) => (WS_PRESERVE, 0),
        (Some(_), _) | (None, Role::Text) => (WS_COLLAPSE, 0),
        (None, _) => (parent.space, parent.wrap),
    };
    (
        space.map_or(unset.0, |s| declared(s, WS_COLLAPSE, WS_COLLAPSE, parent.space)),
        wrap.map_or(unset.1, |s| declared(s, WS_WRAP, 0, parent.wrap)),
    )
}

/// 欄の値を `from` から写す。
fn copy_slot(v: &mut TextValues, slot: Slot, from: &TextValues) {
    match slot {
        Slot::None | Slot::Space | Slot::Wrap => {}
        Slot::Family => v.family = from.family,
        Slot::Features => v.features = from.features,
        Slot::Variations => v.variations = from.variations,
        Slot::Weight => v.weight = from.weight,
        Slot::Stretch => v.stretch = from.stretch,
        Slot::Style => {
            v.slant = from.slant;
            v.angle = from.angle;
        }
        Slot::Adjust => {
            v.adjust = from.adjust;
            v.adjust_metric = from.adjust_metric;
            v.adjust_from = from.adjust_from;
            v.adjust_owner = from.adjust_owner;
        }
        Slot::Letter => {
            v.letter = from.letter;
            v.letter_pct = from.letter_pct;
        }
        Slot::Word => {
            v.word = from.word;
            v.word_pct = from.word_pct;
        }
        Slot::Caps => v.variant.caps = from.variant.caps,
        Slot::Ligatures => v.variant.ligatures = from.variant.ligatures,
        Slot::Numeric => v.variant.numeric = from.variant.numeric,
        Slot::EastAsian => v.variant.east_asian = from.variant.east_asian,
        Slot::Position => v.variant.position = from.variant.position,
        Slot::SynthWeight => v.synth[0] = from.synth[0],
        Slot::SynthStyle => v.synth[1] = from.synth[1],
        Slot::SynthCaps => v.synth[2] = from.synth[2],
        Slot::Optical => v.optical = from.optical,
        Slot::Kerning => v.kerning = from.kerning,
        Slot::Trim => v.trim = from.trim,
        Slot::Orientation => v.orient = from.orient,
        Slot::Rendering => v.rendering = from.rendering,
        Slot::Anchor => v.anchor = from.anchor,
        Slot::Direction => v.rtl = from.rtl,
        Slot::Bidi => v.bidi = from.bidi,
        Slot::Transform => v.transform = from.transform,
        // 祖先の線は要素の値に依らず足す（[`TextValues::settle`]）
        Slot::Lines => v.own_lines = from.own_lines,
        Slot::Dominant => v.base_word = from.base_word,
        Slot::Alignment => {
            v.base_own = (v.base_own & OWN_SHIFTS) | (from.base_own & !OWN_SHIFTS);
            v.base_align = from.base_align;
        }
        Slot::Shift => {
            v.base_own = (v.base_own & !OWN_SHIFTS) | (from.base_own & OWN_SHIFTS);
            v.own_shift = from.own_shift;
        }
    }
}

/// 欄の値を宣言から読む（形はカスケードが確かめてある。読めなければ親か初期の値のまま）。
#[allow(clippy::too_many_arguments, reason = "要素の文脈をまとめて渡す")]
fn read_slot(
    v: &mut TextValues,
    slot: Slot,
    s: &Specified,
    cx: &TextCx<'_>,
    parent: &TextValues,
    c: &Computed,
    own: u32,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let buf = cx.bufs.of(s.src);
    let decl = TextDecl { span: s.value, src: s.src, set: 1, pad: [0; 2] };
    let byte = s.pad[0];
    let flag = |on: bool, bit: u8| if on { bit } else { 0 };
    let metric = Metric { font: c.font_size, line: c.line_height, vertical: c.vertical, base: &cx.base };
    let px = |v, unit| metric.unit_px(v, unit);
    let math_at = MathAt { px: &px, basis: None, numbers: numbers_of(s) };
    match slot {
        Slot::None | Slot::Space | Slot::Wrap => {}
        Slot::Family => v.family = decl,
        Slot::Features => v.features = decl,
        Slot::Variations => v.variations = decl,
        Slot::Weight => v.weight = weight(buf, s.value, parent.weight, math_at, budget)?,
        Slot::Stretch => v.stretch = stretch(buf, s.value, math_at, budget)?.unwrap_or(parent.stretch),
        Slot::Style => (v.slant, v.angle) = slant(buf, s.value, math_at, budget)?,
        Slot::Adjust => {
            if let Some(a) = text::size_adjust(buf, s.value, math_at, budget)? {
                v.adjust_metric = a.metric;
                v.adjust = a.value.unwrap_or(0.0);
                v.adjust_from = u8::from(a.metric != text::ADJUST_NONE && a.value.is_none());
                v.adjust_owner = if v.adjust_from != 0 { own } else { NONE };
            }
        }
        Slot::Letter => {
            if let Some((x, pct)) = spacing(s, buf, c, (&cx.base, math_at), budget)? {
                (v.letter, v.letter_pct) = (x, pct);
            }
        }
        Slot::Word => {
            if let Some((x, pct)) = spacing(s, buf, c, (&cx.base, math_at), budget)? {
                (v.word, v.word_pct) = (x, pct);
            }
        }
        Slot::Caps => v.variant.caps = byte,
        Slot::Ligatures => v.variant.ligatures = byte,
        Slot::Numeric => v.variant.numeric = byte,
        Slot::EastAsian => v.variant.east_asian = byte,
        Slot::Position => v.variant.position = byte,
        Slot::SynthWeight => v.synth[0] = byte,
        Slot::SynthStyle => v.synth[1] = byte,
        Slot::SynthCaps => v.synth[2] = byte,
        Slot::Optical => v.optical = byte,
        Slot::Trim => v.trim = byte,
        Slot::Orientation => v.orient = byte,
        Slot::Transform => v.transform = byte,
        Slot::Lines => v.own_lines = byte,
        Slot::Kerning => v.kerning = word_of(buf, s.value, &[b"auto", b"normal", b"none"], budget)?,
        Slot::Rendering => {
            const WORDS: &[&[u8]] = &[b"auto", b"optimizespeed", b"optimizelegibility", b"geometricprecision"];
            v.rendering = word_of(buf, s.value, WORDS, budget)?;
        }
        Slot::Anchor => v.anchor = word_of(buf, s.value, &[b"start", b"middle", b"end"], budget)?,
        Slot::Direction => v.rtl = word_of(buf, s.value, &[b"ltr", b"rtl"], budget)?,
        Slot::Bidi => {
            const WORDS: &[&[u8]] =
                &[b"normal", b"embed", b"isolate", b"bidi-override", b"isolate-override", b"plaintext"];
            let mut x = Values::new(buf, s.value, budget);
            v.bidi = if x.eat_ident(b"-webkit-isolate")? {
                2
            } else if x.eat_ident(b"-webkit-isolate-override")? {
                4
            } else if x.eat_ident(b"-webkit-plaintext")? {
                5
            } else {
                word_of(buf, s.value, WORDS, budget)?
            };
        }
        Slot::Dominant => {
            v.base_word = if is_word(buf, s.value, &[b"auto"], budget)? {
                WORD_AUTO
            } else if is_word(buf, s.value, &[b"no-change", b"reset-size"], budget)? {
                WORD_PARENT
            } else {
                line_kind(buf, s.value, budget)?
            };
        }
        Slot::Alignment => {
            let own = if is_word(buf, s.value, &[b"alphabetic"], budget)? {
                OWN_ALPHABETIC
            } else {
                flag(!is_word(buf, s.value, &[b"auto", b"baseline"], budget)?, OWN_ALIGNMENT)
            };
            v.base_own = (v.base_own & OWN_SHIFTS) | own;
            v.base_align = line_kind(buf, s.value, budget)?;
        }
        Slot::Shift => {
            // % は文字の大きさに対して
            let math_at = MathAt { basis: Some(c.font_size), ..math_at };
            let mut x = Values::new(buf, s.value, budget).with_math(math_at);
            let own = if x.eat_ident(b"baseline")? {
                0
            } else if x.eat_ident(b"sub")? {
                OWN_SHIFT | OWN_SUB
            } else if x.eat_ident(b"super")? {
                OWN_SHIFT | OWN_SUPER
            } else if let Some(l) = x.length(true)? {
                v.own_shift = if l.unit == Unit::Percent {
                    l.value / 100.0 * c.font_size
                } else {
                    resolve(l, c.font_size, c.line_height, &cx.base, Axis::X).unwrap_or(0.0)
                };
                flag(l.value != 0.0, OWN_SHIFT)
            } else {
                0
            };
            v.base_own = (v.base_own & !OWN_SHIFTS) | own;
        }
    }
    Ok(())
}

/// 言葉の表 `words` の中の番号（なければ 0：初期の値）。
fn word_of(buf: &[u8], value: Span, words: &[&[u8]], budget: &Budget<'_>) -> Result<u8, Error> {
    let t = Values::new(buf, value, budget_ref(budget)).next()?;
    let at = words.iter().position(|w| t.kind == Tk::Ident && ident_is(buf, t.inner, t.escaped, w));
    Ok(at.and_then(|i| u8::try_from(i).ok()).unwrap_or(0))
}

/// 値が `words` のどれかの言葉か。
fn is_word(buf: &[u8], value: Span, words: &[&[u8]], budget: &Budget<'_>) -> Result<bool, Error> {
    let t = Values::new(buf, value, budget_ref(budget)).next()?;
    Ok(t.kind == Tk::Ident && words.iter().any(|w| ident_is(buf, t.inner, t.escaped, w)))
}

/// `font-weight`（`bolder`・`lighter` は CSS Fonts 4 §2.2.1 の表）。
fn weight(buf: &[u8], value: Span, parent: f64, math_at: MathAt<'_>, budget: &Budget<'_>) -> Result<f64, Error> {
    let mut v = Values::new(buf, value, budget_ref(budget)).with_math(math_at);
    let t = v.peek()?;
    let is = |w: &[u8]| t.kind == Tk::Ident && ident_is(buf, t.inner, t.escaped, w);
    Ok(if let Some(x) = v.weight_number()? {
        x
    } else if is(b"normal") {
        400.0
    } else if is(b"bold") {
        700.0
    } else if is(b"bolder") {
        match parent {
            p if p < 350.0 => 400.0,
            p if p < 550.0 => 700.0,
            p if p < 900.0 => 900.0,
            p => p,
        }
    } else if is(b"lighter") {
        match parent {
            p if p < 100.0 => p,
            p if p < 550.0 => 100.0,
            p if p < 750.0 => 400.0,
            _ => 700.0,
        }
    } else {
        parent
    })
}

/// `font-stretch`（CSS Fonts 4 §2.3 の表。[`FONT_STRETCH`] の言葉の順）。
fn stretch(buf: &[u8], value: Span, math_at: MathAt<'_>, budget: &Budget<'_>) -> Result<Option<f64>, Error> {
    const WIDTHS: [f64; 9] = [100.0, 50.0, 62.5, 75.0, 87.5, 112.5, 125.0, 150.0, 200.0];
    let mut v = Values::new(buf, value, budget_ref(budget)).with_math(math_at);
    let t = v.peek()?;
    Ok(match t.kind {
        Tk::Percentage | Tk::Function => v.percent()?.and_then(|p| v.at_least(p, 0.0)),
        Tk::Ident => {
            let at = FONT_STRETCH.iter().position(|w| ident_is(buf, t.inner, t.escaped, w));
            at.and_then(|i| WIDTHS.get(i).copied())
        }
        _ => None,
    })
}

/// `font-style`：種類と角度（`oblique 0deg` は `normal` と同じ。Chrome と同じ）。
fn slant(buf: &[u8], value: Span, math_at: MathAt<'_>, budget: &Budget<'_>) -> Result<(u8, f64), Error> {
    let mut v = Values::new(buf, value, budget_ref(budget)).with_math(math_at);
    if v.eat_ident(b"italic")? {
        return Ok((SLANT_ITALIC, 0.0));
    }
    if !v.eat_ident(b"oblique")? {
        return Ok((SLANT_NORMAL, 0.0));
    }
    let angle = if v.at_end()? { OBLIQUE_ANGLE } else { v.oblique()?.unwrap_or(OBLIQUE_ANGLE) };
    Ok(if angle == 0.0 { (SLANT_NORMAL, 0.0) } else { (SLANT_OBLIQUE, angle) })
}

/// `letter-spacing`・`word-spacing`：値と、% か % の混ざった計算か（[`carried_code`]。解けなければ None：親の値のまま）。
fn spacing(
    s: &Specified,
    buf: &[u8],
    c: &Computed,
    (base, math_at): (&Base, MathAt<'_>),
    budget: &Budget<'_>,
) -> Result<Option<(f64, u8)>, Error> {
    // % は文字の大きさに対して
    let math_at = MathAt { basis: Some(c.font_size), ..math_at };
    let mut v = Values::new(buf, s.value, budget_ref(budget)).with_math(math_at);
    if v.eat_ident(b"normal")? {
        return Ok(Some((0.0, 0)));
    }
    let Some(l) = v.carried(unitless_of(s))? else { return Ok(None) };
    Ok(match carried_code(l.unit) {
        code if code != 0 => Some((l.value, code)),
        _ => resolve(upright(l, c.vertical), c.font_size, c.line_height, base, Axis::Diag).map(|x| (x, 0)),
    })
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}
