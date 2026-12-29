//! filter の型紙（M4 の単位 C。ADR-201）。
//!
//! 参照の辺（並びの節 → filter の要素。輪として取り除いていないもの）の先の filter の要素を、木を作る段の初めに 1 度ずつ型紙
//! （[`FilterDef`]）にし、子のプリミティブを平らな表（[`Prim`]）に置く（入力は [`FilterSet::inputs`]、数は
//! [`FilterSet::nums`] の範囲）。CSS の関数の続き（url で区切った一続き）は、使う要素の続きごとに 1 つの型紙（関数ごとに
//! 1 つのプリミティブ。sRGB）にする。値の意味（壊れた値・負の値の描き方）は描く単位が決める。ここでは書いた値を読んで
//! 置き、書いた印と壊れた印を付ける。部分領域の x・y・width・height の壊れた値だけは、ここで 0・0・100%・100% に置き換える
//! （ADR-248 (2)）。
//!
//! プリミティブの色と色の空間は、filter の要素とプリミティブが様式（style）・箱（layout）を持つかで決まる（Chrome と同じ。
//! 共有のメモの m4-unitC-design-notes.md）：
//!
//! - 様式を持つ：親の子が様式を持ち、SVG の名前空間で、display が none なら g・marker だけ・contents なら g・svg・use だけ、自分の
//!   条件が偽なら条件を照らす要素でない。子が様式を持つのは、様式を持ち、content-visibility: hidden でなく、子の様式を止める要素
//!   （desc・title・use・知らない要素・SVG でない要素・filter の外の fe… など。[`styles_kids`]）でないとき。根は様式を持つ
//! - 箱を持つ：親の子が箱を持ち、親が入れ物で、display と条件の規則は様式と同じ、選ばれない switch の子でない。子が箱を持つのは、
//!   箱を持ち content-visibility: hidden でないとき
//! - プリミティブは、filter の子が様式を持ち、自分の display が none・contents でなければ様式を持つ（箱も同じ）。様式のない
//!   feFlood・feDropShadow・feDiffuseLighting・feSpecularLighting は飛ばす（result の名前も残さない）
//! - color-interpolation-filters：箱があれば計算した値、なければ自分のプレゼンテーション属性、なければ filter の値（filter は
//!   sRGB）
//! - 長さの em は自分の文字の大きさ（様式がなければ既定の文字の大きさ）。userSpaceOnUse の % は割合と印で持ち、参照する要素の
//!   表示の領域で解く。objectBoundingBox の % は 100 で割り、ほかの長さはユーザー単位の数をそのまま割合にする

use core::cell::Cell;

use crate::budget::Budget;
use crate::cost;
use crate::doc::Document;
use crate::doc::refs::{EDGE_FILTER, EDGE_USE, HIDDEN_SELF, HIDDEN_SWITCH};
use crate::error::Error;
use crate::geom::Transform;
use crate::mem::{MVec, Plain, bytes_cmp, lower_bound_try, stable_sort_try};
use crate::style::computed::{
    Axis, Base, Computed, FE_FLOOD_CURRENT, FE_LIGHTING_CURRENT, FX_CONTENTS, FX_CV_HIDDEN, Metric, resolve,
};
use crate::tree::image::Images;
use crate::tree::pattern::align_index;
use crate::values::filter::{Amount, FilterFn};
use crate::values::{Aspect, Color, ColorValue, Length, MathAt, Unit, Values};
use crate::xml::lex::Span;
use crate::xml::{KIND_ELEMENT, NONE, NS_NONE, NS_SVG, Node};

/// 型紙の種類（[`FilterDef::kind`]）：filter の要素・CSS の関数の続き。
pub(crate) const FILTER_ELEMENT: u8 = 0;
pub(crate) const FILTER_CSS: u8 = 1;

/// 単位（[`FilterDef::units`]・[`FilterDef::prim_units`]）：userSpaceOnUse・objectBoundingBox。
pub(crate) const UNITS_USER: u8 = 0;
pub(crate) const UNITS_OBB: u8 = 1;

/// 入力（[`FilterSet::inputs`]）：SourceGraphic・SourceAlpha。ほかは型紙の中のプリミティブの番号（前のもの）。
pub(crate) const IN_SOURCE_GRAPHIC: u32 = u32::MAX;
pub(crate) const IN_SOURCE_ALPHA: u32 = u32::MAX - 1;

/// プリミティブの種類（[`Prim::kind`]）。
pub(crate) const P_BLEND: u8 = 1;
pub(crate) const P_COLOR_MATRIX: u8 = 2;
pub(crate) const P_COMPONENT_TRANSFER: u8 = 3;
pub(crate) const P_COMPOSITE: u8 = 4;
pub(crate) const P_CONVOLVE: u8 = 5;
pub(crate) const P_DIFFUSE: u8 = 6;
pub(crate) const P_DISPLACEMENT: u8 = 7;
pub(crate) const P_DROP_SHADOW: u8 = 8;
pub(crate) const P_FLOOD: u8 = 9;
pub(crate) const P_BLUR: u8 = 10;
pub(crate) const P_IMAGE: u8 = 11;
pub(crate) const P_MERGE: u8 = 12;
pub(crate) const P_MORPHOLOGY: u8 = 13;
pub(crate) const P_OFFSET: u8 = 14;
pub(crate) const P_SPECULAR: u8 = 15;
pub(crate) const P_TILE: u8 = 16;
pub(crate) const P_TURBULENCE: u8 = 17;

/// プリミティブの要素の名前と種類。
pub(crate) const PRIMS: [(&[u8], u8); 17] = [
    (b"feBlend", P_BLEND),
    (b"feColorMatrix", P_COLOR_MATRIX),
    (b"feComponentTransfer", P_COMPONENT_TRANSFER),
    (b"feComposite", P_COMPOSITE),
    (b"feConvolveMatrix", P_CONVOLVE),
    (b"feDiffuseLighting", P_DIFFUSE),
    (b"feDisplacementMap", P_DISPLACEMENT),
    (b"feDropShadow", P_DROP_SHADOW),
    (b"feFlood", P_FLOOD),
    (b"feGaussianBlur", P_BLUR),
    (b"feImage", P_IMAGE),
    (b"feMerge", P_MERGE),
    (b"feMorphology", P_MORPHOLOGY),
    (b"feOffset", P_OFFSET),
    (b"feSpecularLighting", P_SPECULAR),
    (b"feTile", P_TILE),
    (b"feTurbulence", P_TURBULENCE),
];

/// プリミティブの要素の種類（知らない名前は None）。
pub(crate) fn primitive_kind(local: &[u8]) -> Option<u8> {
    PRIMS.iter().find(|(n, _)| *n == local).map(|&(_, k)| k)
}

/// 様式がなければ飛ばすプリミティブ（色を計算した値から読む）。
fn needs_style(kind: u8) -> bool {
    matches!(kind, P_FLOOD | P_DROP_SHADOW | P_DIFFUSE | P_SPECULAR)
}

/// filter の型紙（filter の要素か、要素の CSS の関数の続き）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FilterDef {
    /// 領域の x・y・width・height（objectBoundingBox は箱に対する割合。userSpaceOnUse はユーザー単位か、`pct` のビットが立つものは
    /// 表示の領域に対する割合。CSS の型紙は使わない：領域に限りがない）
    pub(crate) region: [f64; 4],
    /// filter の要素（CSS は NONE）
    pub(crate) node: u32,
    /// プリミティブの範囲（[`FilterSet::prims`] の始めと数）
    pub(crate) prims: [u32; 2],
    /// [`UNITS_USER`]・[`UNITS_OBB`]
    pub(crate) units: u8,
    pub(crate) prim_units: u8,
    /// `region` の % のビット（x・y・width・height の順。objectBoundingBox では、f32 で解く式を選ぶだけ：[`Units::single`]）
    pub(crate) pct: u8,
    /// [`FILTER_ELEMENT`]・[`FILTER_CSS`]
    pub(crate) kind: u8,
    /// 描く先の画素ごとに求める（1）：CSS の型紙で、プリミティブがすべて色の行列（CSS の色の関数）のもの。回転・斜めの下でも
    /// 局所の面を作らず描く先の格子で求める（Chrome と同じ。ADR-207 (8)）
    pub(crate) per_pixel: u8,
    /// CSS の型紙で、どの関数も α を変えない（1。opacity() の α の行が恒等でなければ 0）
    pub(crate) keeps_alpha: u8,
    /// filter の要素の型紙で、どれかのプリミティブが SourceAlpha を読む（[`READS_ALPHA`]）・照明がある（[`HAS_LIGHT`]。M4 の
    /// 単位 E2d）の印
    pub(crate) reads: u8,
    /// 余り（0）
    pub(crate) pad: u8,
    /// 要素を指す feImage（型紙を引けたもの）の最初のプリミティブ（[`FilterSet::prims`] の番号。なければ NONE。続きは
    /// [`Prim::next_image`]。平らにする段が使いごとに、プリミティブの数でなく feImage の数だけ歩む。木を作り終えるときに
    /// つなぐ。M4 の単位 E1c）
    pub(crate) first_image: u32,
}

impl Plain for FilterDef {}

/// [`FilterDef::reads`] の印。
pub(crate) const READS_ALPHA: u8 = 1;
pub(crate) const HAS_LIGHT: u8 = 2;
/// 領域か部分領域に、割合の混ざった計算（`calc(10% + 5px)` など）があり、根の svg の表示の領域で決めた。
pub(crate) const ROOT_REGION: u8 = 4;
/// [`Prim::taint`]：値が汚れている（Filter Effects 1 の tainted filter primitives。色に currentColor を使う feFlood・feDropShadow・
/// 照明、読めた data: の URL でない feImage（要素を指すもの・参照先のないもの）と、それを読むプリミティブ）。data: の壊れた画像は
/// 汚れていない透明な絵。
pub(crate) const TAINT_SELF: u8 = 1;
/// [`Prim::taint`]：SourceGraphic・SourceAlpha を読む（前の区間の結果が汚れていれば汚れる。中身は汚れない）。
pub(crate) const TAINT_SRC: u8 = 2;
/// [`Prim::taint`]：feDisplacementMap の地図（`in2`）の [`TAINT_SELF`]・[`TAINT_SRC`] をこの桁だけ左に置いたもの。
pub(crate) const TAINT_MAP: u32 = 2;
/// [`Prim::taint`]：汚れた地図の feDisplacementMap（と、そのあとの feTile）だけを通った SourceGraphic そのもの（sRGB のものだけを
/// 通った。linearRGB だけなら 1 つ左の桁）。前の区間の結果がこの空間なら、Chrome は次の filter の中身を汚れていないとみる。
const TAINT_PASS: u8 = 16;

/// 印 `t`（[`TAINT_SELF`]・[`TAINT_SRC`]）の値が汚れているか（`src`：前の区間の結果が汚れているか）。
pub(crate) fn tainted(t: u8, src: bool) -> bool {
    t & TAINT_SELF != 0 || (src && t & TAINT_SRC != 0)
}

/// 型紙 `d` の結果（最後のプリミティブの値。プリミティブがなければ SourceGraphic）が汚れているか（`src`：SourceGraphic が
/// 汚れているか。`space`：SourceGraphic の空間（1：linearRGB）。汚れた地図の素通しが SourceGraphic をそのまま返したなら、
/// SourceGraphic のまま（空間の変換を挟むと汚れる）。
pub(crate) fn filter_tainted(d: &FilterDef, prims: &[Prim], src: bool, space: u8) -> bool {
    let own = pass_bit(space);
    last_prim(d, prims).map_or(src, |p| if p.taint & own != 0 { src } else { tainted(p.taint, src) })
}

/// 空間 `linear` の [`TAINT_PASS`] の桁。
fn pass_bit(linear: u8) -> u8 {
    if linear != 0 { TAINT_PASS << 1 } else { TAINT_PASS }
}

/// 型紙 `d` の最後のプリミティブ。
fn last_prim<'a>(d: &FilterDef, prims: &'a [Prim]) -> Option<&'a Prim> {
    d.prims[1].checked_sub(1).and_then(|l| prims.get(d.prims[0].saturating_add(l) as usize))
}

/// filter の要素の型紙 `d` の結果の空間（最後のプリミティブの空間。feFlood と feImage は sRGB。ADR-207 (17)・ADR-248 (2)）。
pub(crate) fn result_space(d: &FilterDef, prims: &[Prim]) -> u8 {
    last_prim(d, prims).map_or(0, |p| if matches!(p.kind, P_FLOOD | P_IMAGE) { 0 } else { p.linear })
}

/// filter のプリミティブ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Prim {
    /// 部分領域の x・y・width・height（`sub_set` のビットが立つものだけ。壊れた値は、書いた 0・0・100%・100% とみる。Chrome と
    /// 同じ。単位は型紙の primitiveUnits で、`sub_pct` のビットは %：userSpaceOnUse なら表示の領域に対する割合）
    pub(crate) sub: [f64; 4],
    /// 色（flood は flood-opacity を掛けた flood-color、照明は lighting-color。r・g・b は 0〜255、α は 0〜1。currentColor は
    /// プリミティブの color で解いた）
    pub(crate) color: [f64; 4],
    /// 入力の範囲（[`FilterSet::inputs`] の始めと数）
    pub(crate) inputs: [u32; 2],
    /// 数の範囲（[`FilterSet::nums`] の始めと数。種類ごとの決まった欄のあとに並びが続く。[`slots`]）
    pub(crate) nums: [u32; 2],
    /// 数の属性の書いた印と壊れた印（欄の番号のビット）
    pub(crate) set: u32,
    pub(crate) bad: u32,
    /// feImage の参照先の要素（中身の辺を輪として取り除いていなければ。ほかは NONE）と、その型紙（`tree::Tree::templates` の
    /// 番号。木を作り終えるときに引く。描かない参照先・型紙のないものは NONE で、透明に描く。M4 の単位 C2）
    pub(crate) href: u32,
    pub(crate) image: u32,
    /// `P_*`
    pub(crate) kind: u8,
    /// color-interpolation-filters が linearRGB
    pub(crate) linear: u8,
    /// 部分領域の書いた印と % の印（x・y・width・height の順のビット）
    pub(crate) sub_set: u8,
    pub(crate) sub_pct: u8,
    /// 値が「汚れた」入りに依るか（[`TAINT_SELF`] など。feDisplacementMap が地図を使わずに `in` を通すかの決め。M4 の単位 E2c）
    pub(crate) taint: u8,
    pub(crate) pad: [u8; 2],
    /// feImage の data: のラスターの画像（`tree::image::Images::recs` の番号。href が data: のラスターの画像でない・壊れた画像・
    /// 描く木に入らない filter（どの描く要素の filter の並びにもない）の中のものは NONE で、透明に描く。display: none・条件が偽の
    /// feImage も読む：Chrome と同じ。M4 の単位 C3）
    pub(crate) raster: u32,
    /// 言葉の属性（種類ごと。[`words`]）。feComponentTransfer は R・G・B・A の転送の種類、照明は光源の種類、feImage は
    /// preserveAspectRatio の揃え方（`values::Align` の番号）と slice（1）
    pub(crate) modes: [u8; 4],
    /// 同じ型紙の次の、要素を指す feImage（型紙を引けたもの）のプリミティブ（[`FilterSet::prims`] の番号。なければ NONE。
    /// [`FilterDef::first_image`]。M4 の単位 E1c）
    pub(crate) next_image: u32,
    pub(crate) pad2: u32,
}

impl Plain for Prim {}

/// 型紙の表。頭の [`FilterSet::elements`] 個は filter の要素の型紙（節の昇順）、後ろに CSS の型紙が続く。
pub(crate) struct FilterSet<'b> {
    pub(crate) defs: MVec<'b, FilterDef>,
    pub(crate) prims: MVec<'b, Prim>,
    pub(crate) inputs: MVec<'b, u32>,
    pub(crate) nums: MVec<'b, f64>,
    pub(crate) elements: usize,
    /// feImage の参照先のうち描くもの（節の昇順。[`image_drawn`]。M4 の単位 C2）
    pub(crate) targets: MVec<'b, u32>,
    /// 根の svg の表示の領域（[`ROOT_REGION`] の割合の基準。数学の関数のない文書では求めない）
    root: (f64, f64),
}

impl<'b> FilterSet<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> FilterSet<'b> {
        FilterSet {
            defs: MVec::new(budget),
            prims: MVec::new(budget),
            inputs: MVec::new(budget),
            nums: MVec::new(budget),
            elements: 0,
            targets: MVec::new(budget),
            root: (0.0, 0.0),
        }
    }

    /// 型紙 `i` が、根の svg の表示の領域で決めた領域を持ち（[`ROOT_REGION`]）、使う要素の表示の領域がそれと違うか。
    pub(crate) fn other_viewport(&self, i: u32, viewport: Option<(f64, f64)>) -> bool {
        self.defs.get(i as usize).is_some_and(|x| x.reads & ROOT_REGION != 0) && viewport != Some(self.root)
    }

    /// filter の要素 `node` の型紙の番号（なければ None）。
    pub(crate) fn of_node(&self, node: u32, budget: &Budget<'_>) -> Result<Option<u32>, Error> {
        let defs = self.defs.as_slice().get(..self.elements).unwrap_or(&[]);
        let i = lower_bound_try(budget, defs, |d| Ok(d.node < node))?;
        Ok(defs.get(i).filter(|d| d.node == node).and_then(|_| u32::try_from(i).ok()))
    }

    /// 型紙 `i` にプリミティブがあるか（なければ中身のない filter）。
    pub(crate) fn has_prims(&self, i: u32) -> bool {
        self.defs.get(i as usize).is_some_and(|d| d.prims[1] > 0)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 数の属性

/// 数の属性の読み方。
const HOW_NUM: u8 = 0;
const HOW_NUM2: u8 = 1;
const HOW_INT: u8 = 2;
const HOW_INT2: u8 = 3;
/// 数 1 つ・数の並びを、Chrome と同じに f32 で 1 桁ずつ積んで読む（色のプリミティブの数・feConvolveMatrix の数・
/// feTurbulence の seed。`svgnum::number_f32`。ADR-207・ADR-213・ADR-216）。並びは、欄に並びの長さを置き、数は決まった欄のあとに続ける（並びの属性は
/// どれも f32 の積み方で読む）
const HOW_NUM32: u8 = 5;
const HOW_LIST32: u8 = 6;
/// 数 1〜2 個を、同じく f32 で 1 桁ずつ積んで読む（feMorphology の radius・feTurbulence の baseFrequency。
/// `svgnum::number_pair_f32`。ADR-212 (1)(a)・ADR-216 (1)(a)）
const HOW_NUM2_32: u8 = 7;

/// 数の属性 1 つ（`slot` は欄の番号で、書いた印・壊れた印のビットの番号も同じ）。
#[derive(Debug, Clone, Copy)]
struct NumSpec {
    name: &'static [u8],
    how: u8,
    slot: u8,
    def: [f64; 2],
}

const fn num(name: &'static [u8], slot: u8, d: f64) -> NumSpec {
    NumSpec { name, how: HOW_NUM, slot, def: [d, 0.0] }
}

const fn num2(name: &'static [u8], slot: u8, a: f64, b: f64) -> NumSpec {
    NumSpec { name, how: HOW_NUM2, slot, def: [a, b] }
}

const fn int(name: &'static [u8], slot: u8, d: f64) -> NumSpec {
    NumSpec { name, how: HOW_INT, slot, def: [d, 0.0] }
}

const fn int2(name: &'static [u8], slot: u8, a: f64, b: f64) -> NumSpec {
    NumSpec { name, how: HOW_INT2, slot, def: [a, b] }
}

const fn num32(name: &'static [u8], slot: u8, d: f64) -> NumSpec {
    NumSpec { name, how: HOW_NUM32, slot, def: [d, 0.0] }
}

const fn list32(name: &'static [u8], slot: u8) -> NumSpec {
    NumSpec { name, how: HOW_LIST32, slot, def: [0.0, 0.0] }
}

const fn num2_32(name: &'static [u8], slot: u8, a: f64, b: f64) -> NumSpec {
    NumSpec { name, how: HOW_NUM2_32, slot, def: [a, b] }
}

/// 欄の番号（描く単位が読む）。
#[allow(dead_code, reason = "描く段（M4 の D2・E1・E2）が読む")]
pub(crate) mod slot {
    /// feGaussianBlur・feMorphology の stdDeviation・radius（2 つ）、feOffset の dx・dy
    pub(crate) const PAIR: usize = 0;
    /// feDropShadow：dx・dy・stdDeviation（2 つ）
    pub(crate) const DROP_DX: usize = 0;
    pub(crate) const DROP_DY: usize = 1;
    pub(crate) const DROP_STD: usize = 2;
    /// feColorMatrix：values の長さ
    pub(crate) const MATRIX_LEN: usize = 0;
    /// feComponentTransfer：チャンネルごとに 6 つ（slope・intercept・amplitude・exponent・offset・tableValues の長さ）
    pub(crate) const FUNC_STRIDE: usize = 6;
    pub(crate) const FUNC_TABLE_LEN: usize = 5;
    /// feConvolveMatrix：order（2 つ）・divisor・bias・targetX・targetY・kernelMatrix の長さ
    pub(crate) const CONV_ORDER: usize = 0;
    pub(crate) const CONV_DIVISOR: usize = 2;
    pub(crate) const CONV_BIAS: usize = 3;
    pub(crate) const CONV_TARGET: usize = 4;
    pub(crate) const CONV_KERNEL_LEN: usize = 6;
    /// feDisplacementMap：scale
    pub(crate) const DISP_SCALE: usize = 0;
    /// 照明：surfaceScale・diffuseConstant か specularConstant・specularExponent と、光源の欄
    pub(crate) const LIGHT_FIRST: usize = 3;
    /// feTurbulence：baseFrequency（2 つ）・numOctaves・seed
    pub(crate) const TURB_OCTAVES: usize = 2;
    pub(crate) const TURB_SEED: usize = 3;
}

const BLUR: &[NumSpec] = &[num2(b"stdDeviation", 0, 0.0, 0.0)];
const OFFSET: &[NumSpec] = &[num(b"dx", 0, 0.0), num(b"dy", 1, 0.0)];
const DROP: &[NumSpec] = &[num(b"dx", 0, 2.0), num(b"dy", 1, 2.0), num2(b"stdDeviation", 2, 2.0, 2.0)];
const MORPH: &[NumSpec] = &[num2_32(b"radius", 0, 0.0, 0.0)];
const COMPOSITE: &[NumSpec] = &[num32(b"k1", 0, 0.0), num32(b"k2", 1, 0.0), num32(b"k3", 2, 0.0), num32(b"k4", 3, 0.0)];
const MATRIX: &[NumSpec] = &[list32(b"values", 0)];
/// feConvolveMatrix（M4 の単位 E2b。ADR-213 (1)）：divisor・bias・kernelMatrix は Chrome と同じ f32 の積み方で読む（核の量子化の
/// 境と値の丸めの境に効く）。order も f32 の積み方で読んで 0 の向きに切り捨てる（`2.9999999` は 3：`svgnum::integer_pair`）
const CONVOLVE: &[NumSpec] = &[
    int2(b"order", 0, 3.0, 3.0),
    num32(b"divisor", 2, 0.0),
    num32(b"bias", 3, 0.0),
    int(b"targetX", 4, 0.0),
    int(b"targetY", 5, 0.0),
    list32(b"kernelMatrix", 6),
];

/// feDisplacementMap（M4 の単位 E2c）
const DISPLACE: &[NumSpec] = &[num32(b"scale", 0, 0.0)];

/// feTurbulence（M4 の単位 E2e）
const TURB: &[NumSpec] = &[num2_32(b"baseFrequency", 0, 0.0, 0.0), int(b"numOctaves", 2, 1.0), num32(b"seed", 3, 0.0)];

/// 照明（M4 の単位 E2d。ADR-215 (1)）：どの数も Chrome と同じ f32 の積み方で読む（大きな角の向きに効く）
const DIFFUSE: &[NumSpec] = &[num32(b"surfaceScale", 0, 1.0), num32(b"diffuseConstant", 1, 1.0)];
const SPECULAR: &[NumSpec] =
    &[num32(b"surfaceScale", 0, 1.0), num32(b"specularConstant", 1, 1.0), num32(b"specularExponent", 2, 1.0)];
/// 光源の欄（照明のプリミティブの欄の 3 から）
const LIGHT: &[NumSpec] = &[
    num32(b"azimuth", 3, 0.0),
    num32(b"elevation", 4, 0.0),
    num32(b"x", 5, 0.0),
    num32(b"y", 6, 0.0),
    num32(b"z", 7, 0.0),
    num32(b"pointsAtX", 8, 0.0),
    num32(b"pointsAtY", 9, 0.0),
    num32(b"pointsAtZ", 10, 0.0),
    num32(b"specularExponent", 11, 1.0),
    num32(b"limitingConeAngle", 12, 0.0),
];
/// 転送の関数の欄（チャンネルの頭からの番号）
const FUNC: &[NumSpec] = &[
    num32(b"slope", 0, 1.0),
    num32(b"intercept", 1, 0.0),
    num32(b"amplitude", 2, 1.0),
    num32(b"exponent", 3, 1.0),
    num32(b"offset", 4, 0.0),
    list32(b"tableValues", 5),
];

/// 種類ごとの数の属性（要素自身のもの）。
fn num_specs(kind: u8) -> &'static [NumSpec] {
    match kind {
        P_BLUR => BLUR,
        P_OFFSET => OFFSET,
        P_DROP_SHADOW => DROP,
        P_MORPHOLOGY => MORPH,
        P_COMPOSITE => COMPOSITE,
        P_COLOR_MATRIX => MATRIX,
        P_CONVOLVE => CONVOLVE,
        P_DISPLACEMENT => DISPLACE,
        P_TURBULENCE => TURB,
        P_DIFFUSE => DIFFUSE,
        P_SPECULAR => SPECULAR,
        _ => &[],
    }
}

/// 種類ごとの決まった欄の数（並びはこのあとに続く）。
pub(crate) fn slots(kind: u8) -> usize {
    match kind {
        P_BLUR | P_OFFSET | P_MORPHOLOGY => 2,
        P_DROP_SHADOW | P_COMPOSITE | P_TURBULENCE => 4,
        P_COLOR_MATRIX | P_DISPLACEMENT => 1,
        P_CONVOLVE => 7,
        P_COMPONENT_TRANSFER => 24,
        P_DIFFUSE | P_SPECULAR => 13,
        _ => 0,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 言葉の属性

/// 言葉の属性 1 つ（`at` は [`Prim::modes`] の番号、`def` は既定の値の番号。大文字小文字を区別し、前後の空白を受けない）。
#[derive(Debug, Clone, Copy)]
struct Words {
    name: &'static [u8],
    words: &'static [&'static [u8]],
    at: u8,
    def: u8,
}

/// feBlend の mode（Compositing 1 の混ぜ方の言葉の順）。
const BLEND_MODES: &[&[u8]] = &[
    b"normal",
    b"multiply",
    b"screen",
    b"overlay",
    b"darken",
    b"lighten",
    b"color-dodge",
    b"color-burn",
    b"hard-light",
    b"soft-light",
    b"difference",
    b"exclusion",
    b"hue",
    b"saturation",
    b"color",
    b"luminosity",
];
/// feColorMatrix の type
pub(crate) const MATRIX_MATRIX: u8 = 0;
pub(crate) const MATRIX_SATURATE: u8 = 1;
pub(crate) const MATRIX_HUE_ROTATE: u8 = 2;
#[allow(dead_code, reason = "描く段（M4 の D2・E1・E2）が読む")]
pub(crate) const MATRIX_LUMINANCE_TO_ALPHA: u8 = 3;
const MATRIX_TYPES: &[&[u8]] = &[b"matrix", b"saturate", b"hueRotate", b"luminanceToAlpha"];
/// feComposite の operator
const OPERATORS: &[&[u8]] = &[b"over", b"in", b"out", b"atop", b"xor", b"arithmetic", b"lighter"];
/// feConvolveMatrix の edgeMode と preserveAlpha
const EDGE_MODES: &[&[u8]] = &[b"duplicate", b"wrap", b"none"];
const BOOLS: &[&[u8]] = &[b"false", b"true"];
/// feDisplacementMap のチャンネル
const CHANNELS: &[&[u8]] = &[b"R", b"G", b"B", b"A"];
/// feMorphology の operator
const MORPH_OPS: &[&[u8]] = &[b"erode", b"dilate"];
/// feTurbulence の type と stitchTiles
const TURB_TYPES: &[&[u8]] = &[b"turbulence", b"fractalNoise"];
const STITCH: &[&[u8]] = &[b"noStitch", b"stitch"];
/// 転送の関数の type
pub(crate) const FUNC_IDENTITY: u8 = 0;
pub(crate) const FUNC_TABLE: u8 = 1;
#[allow(dead_code, reason = "描く段（M4 の D2・E1・E2）が読む")]
pub(crate) const FUNC_DISCRETE: u8 = 2;
pub(crate) const FUNC_LINEAR: u8 = 3;
#[allow(dead_code, reason = "描く段（M4 の D2・E1・E2）が読む")]
pub(crate) const FUNC_GAMMA: u8 = 4;
const FUNC_TYPES: &[&[u8]] = &[b"identity", b"table", b"discrete", b"linear", b"gamma"];
/// 光源の種類（照明の [`Prim::modes`] の 0）
pub(crate) const LIGHT_NONE: u8 = 0;
pub(crate) const LIGHT_DISTANT: u8 = 1;
pub(crate) const LIGHT_POINT: u8 = 2;
pub(crate) const LIGHT_SPOT: u8 = 3;

/// 種類ごとの言葉の属性。
fn words(kind: u8) -> &'static [Words] {
    match kind {
        P_BLEND => &[Words { name: b"mode", words: BLEND_MODES, at: 0, def: 0 }],
        P_COLOR_MATRIX => &[Words { name: b"type", words: MATRIX_TYPES, at: 0, def: 0 }],
        P_COMPOSITE => &[Words { name: b"operator", words: OPERATORS, at: 0, def: 0 }],
        P_CONVOLVE => &[
            Words { name: b"edgeMode", words: EDGE_MODES, at: 0, def: 0 },
            Words { name: b"preserveAlpha", words: BOOLS, at: 1, def: 0 },
        ],
        P_DISPLACEMENT => &[
            Words { name: b"xChannelSelector", words: CHANNELS, at: 0, def: 3 },
            Words { name: b"yChannelSelector", words: CHANNELS, at: 1, def: 3 },
        ],
        P_MORPHOLOGY => &[Words { name: b"operator", words: MORPH_OPS, at: 0, def: 0 }],
        P_TURBULENCE => &[
            Words { name: b"type", words: TURB_TYPES, at: 0, def: 0 },
            Words { name: b"stitchTiles", words: STITCH, at: 1, def: 0 },
        ],
        _ => &[],
    }
}

/// 種類ごとの入力の数（feMerge は子の数。ここでは 0）。
fn input_count(kind: u8) -> usize {
    match kind {
        P_FLOOD | P_TURBULENCE | P_IMAGE | P_MERGE => 0,
        P_BLEND | P_COMPOSITE | P_DISPLACEMENT => 2,
        _ => 1,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 集める

/// 要素の様式と箱の記録（参照される filter の要素と、その子の要素。文書の順）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Look {
    /// 使う flood-color（flood-opacity を掛けた）と lighting-color
    flood: [f64; 4],
    lighting: [f64; 4],
    /// 文字の大きさと行の高さ（計算した値）
    font: f64,
    line: f64,
    node: u32,
    /// [`LOOK_STYLED`] など
    flags: u8,
    pad: [u8; 3],
}

impl Plain for Look {}

/// 様式を持つ・子が様式を持つ・箱を持つ・子が箱を持つ・計算した color-interpolation-filters が linearRGB。
const LOOK_STYLED: u8 = 1;
const LOOK_KIDS_STYLED: u8 = 2;
const LOOK_LAYOUT: u8 = 4;
const LOOK_KIDS_LAYOUT: u8 = 8;
const LOOK_LINEAR: u8 = 16;
/// 計算した flood-color・lighting-color が currentColor（[`Prim::taint`] の元）。
const LOOK_FLOOD_CURRENT: u8 = 32;
const LOOK_LIGHT_CURRENT: u8 = 64;

/// たどる段の積み上げの 1 段（要素ごとの印）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Frame {
    node: u32,
    kids_styled: u8,
    kids_layout: u8,
    in_text: u8,
    container: u8,
    filter: u8,
    pad: [u8; 3],
}

impl Plain for Frame {}

/// 結果の名前（`result` の属性の番号と、型紙の中のプリミティブの番号）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ResultName {
    attr: u32,
    prim: u32,
}

impl Plain for ResultName {}

/// 参照される filter の要素を型紙にする（参照の辺の先の filter の要素がなければ空。文書をたどらない）。
pub(crate) fn gather<'b>(
    d: &Document<'_>,
    images: &Images<'_>,
    budget: &'b Budget<'b>,
) -> Result<FilterSet<'b>, Error> {
    let mut set = FilterSet::new(budget);
    // filter の要素か filter の宣言のない文書は、参照の辺もなめない（見積もりと同じ条件。1 回目のレビュー）
    if !d.refs.weights.filter_gather {
        return Ok(set);
    }
    let Some(wants) = wanted(d, budget)? else { return Ok(set) };
    let (looks, root, targets) = looks(d, wants.as_slice(), budget)?;
    set.targets = targets;
    if d.refs.weights.math {
        set.root = root_viewport(d, budget)?;
    }
    let base = Base {
        default_font: d.font_size,
        root_font: root.0,
        root_line: root.1,
        viewport: None,
        doc: d.media_size,
        outermost: false,
        content_sized: false,
    };
    let mut names: MVec<'_, ResultName> = MVec::new(budget);
    let mut pend: MVec<'_, u32> = MVec::new(budget);
    for (i, &w) in wants.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if w == 0 {
            continue;
        }
        let node = u32::try_from(i).map_err(|_| budget.too_large())?;
        element_def(d, images, node, looks.as_slice(), &base, &mut set, &mut names, &mut pend, budget)?;
    }
    set.elements = set.defs.len();
    Ok(set)
}

/// 根の svg の中身の表示の領域（viewBox があればその大きさ、なければ文書の大きさ）。
fn root_viewport(d: &Document<'_>, budget: &Budget<'_>) -> Result<(f64, f64), Error> {
    let vb = match d.xml.node(0).filter(|n| n.ns == NS_SVG && n.local.of(d.input) == b"svg") {
        Some(n) => crate::doc::walk::view_box_of(&d.xml, d.input, n, budget)?,
        None => None,
    };
    Ok(vb.map_or_else(|| d.size.viewport(), |(v, _)| (v.w, v.h)))
}

/// feImage の参照先のうち描くもの（[`FilterSet::targets`] と同じもの）だけを、画像を読まずに得る（文字の見積もりが、木を作る段と同じ順に
/// たどるため）。
pub(crate) fn image_targets<'b>(d: &Document<'_>, budget: &'b Budget<'b>) -> Result<MVec<'b, u32>, Error> {
    if !d.refs.weights.filter_gather {
        return Ok(MVec::new(budget));
    }
    match wanted(d, budget)? {
        Some(wants) => Ok(looks(d, wants.as_slice(), budget)?.2),
        None => Ok(MVec::new(budget)),
    }
}

/// 参照の辺（取り除いていないもの）の先の SVG の filter の要素の印（なければ None）。
fn wanted<'b>(d: &Document<'_>, budget: &'b Budget<'b>) -> Result<Option<MVec<'b, u8>>, Error> {
    let nodes = d.xml.nodes.as_slice();
    let mut wants: Option<MVec<'b, u8>> = None;
    for e in d.refs.edges.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if e.kind != EDGE_FILTER || e.removed != 0 {
            continue;
        }
        let Some(t) = nodes.get(e.target as usize) else { continue };
        if !(t.kind == KIND_ELEMENT && t.ns == NS_SVG && t.local.of(d.input) == b"filter") {
            continue;
        }
        if wants.is_none() {
            let mut w = MVec::with_capacity(budget, nodes.len())?;
            w.resize_to(nodes.len(), 0)?;
            wants = Some(w);
        }
        if let Some(x) = wants.as_mut().and_then(|w| w.get_mut(e.target as usize)) {
            *x = 1;
        }
    }
    Ok(wants)
}

/// 子の様式を止めない要素か（`in_text` は親が文字の中、`in_filter` は親が filter の要素）。
fn styles_kids(local: &[u8], in_text: bool, in_filter: bool) -> bool {
    matches!(
        local,
        b"svg"
            | b"g"
            | b"a"
            | b"switch"
            | b"defs"
            | b"symbol"
            | b"marker"
            | b"mask"
            | b"clipPath"
            | b"pattern"
            | b"linearGradient"
            | b"radialGradient"
            | b"stop"
            | b"filter"
            | b"rect"
            | b"circle"
            | b"ellipse"
            | b"line"
            | b"polyline"
            | b"polygon"
            | b"path"
            | b"image"
            | b"text"
            | b"foreignObject"
    ) || (in_text && matches!(local, b"tspan" | b"textPath"))
        || (in_filter && primitive_kind(local).is_some())
}

/// 文書をたどり、参照される filter の要素とその子の要素の様式と箱を記録する（文書の順）。根の文字の大きさと行の高さも返す。
/// feImage の参照先のうち描くもの（[`image_drawn`]）も文書の順に返す（M4 の単位 C2）。
#[allow(clippy::type_complexity, reason = "記録と根の文字の大きさと参照先の並び")]
fn looks<'b>(
    d: &Document<'_>,
    wants: &[u8],
    budget: &'b Budget<'b>,
) -> Result<(MVec<'b, Look>, (f64, f64), MVec<'b, u32>), Error> {
    let mut out: MVec<'b, Look> = MVec::new(budget);
    let mut targets: MVec<'b, u32> = MVec::new(budget);
    let image_wants = d.refs.wants.as_slice();
    let mut stack: MVec<'_, Frame> = MVec::new(budget);
    let initial = Computed::initial(d.font_size);
    let mut root = (d.font_size, initial.line_height);
    let input = d.input;
    let hidden = d.refs.hidden.as_slice();
    crate::doc::walk::walk(d, budget, &mut |item| {
        budget.spend(cost::OP_STEP)?;
        while stack.last().is_some_and(|f| f.node != item.parent) {
            budget.spend(cost::OP_STEP)?;
            stack.pop();
        }
        let parent = stack.last().copied();
        let Some(n) = d.xml.node(item.node) else { return Ok(()) };
        let svg = n.ns == NS_SVG;
        let local = if svg { n.local.of(input) } else { &[][..] };
        let c = &item.computed;
        if item.parent == NONE {
            root = (c.font_size, c.line_height);
        }
        let none = c.display_none != 0;
        let contents = c.fx & FX_CONTENTS != 0;
        let cv = c.fx & FX_CV_HIDDEN != 0;
        // Chrome の箱の規則（feImage の参照先への道と同じ関数。M4 の単位 C2 のレビューの照らしで、display: contents の marker と、
        // 条件が偽の display: contents の g・svg・use（条件を見ない）を足した）
        let display_ok = crate::doc::walk::box_display_ok(local, none, contents);
        let mark = hidden.get(item.node as usize).copied().unwrap_or(0);
        let cond_ok = crate::doc::walk::box_conditions_ok(local, mark & HIDDEN_SELF != 0, contents);
        let (stored, layout, in_text, in_filter) = match parent {
            None => (svg, svg, false, false),
            Some(p) => (
                p.kids_styled != 0 && svg && display_ok && cond_ok,
                p.kids_layout != 0 && p.container != 0 && svg && display_ok && cond_ok && mark & HIDDEN_SWITCH == 0,
                p.in_text != 0,
                p.filter != 0,
            ),
        };
        let kids_styled = stored && !cv && styles_kids(local, in_text, in_filter);
        let kids_layout = layout && !cv;
        let is_filter = svg && local == b"filter";
        let want = |node: u32| wants.get(node as usize).copied().unwrap_or(0) != 0;
        // 参照される filter の要素（自分の display が none・contents なら様式も箱もない：g・marker でない）
        if is_filter && want(item.node) {
            let mut flags = 0u8;
            if stored {
                flags |= LOOK_STYLED;
            }
            if kids_styled {
                flags |= LOOK_KIDS_STYLED;
            }
            if layout {
                flags |= LOOK_LAYOUT;
            }
            if kids_layout {
                flags |= LOOK_KIDS_LAYOUT;
            }
            if c.line.filters_linear != 0 {
                flags |= LOOK_LINEAR;
            }
            out.push(look(c, item.node, flags))?;
        }
        // 参照される filter の要素の子（プリミティブの候補）：filter の子が様式・箱を持ち、自分の display が none・contents で
        // なければ持つ
        if let Some(p) = parent
            && p.filter != 0
            && want(p.node)
        {
            let shown = svg && !none && !contents;
            let mut flags = 0u8;
            if p.kids_styled != 0 && shown {
                flags |= LOOK_STYLED;
            }
            if p.kids_layout != 0 && shown {
                flags |= LOOK_LAYOUT;
            }
            if c.line.filters_linear != 0 {
                flags |= LOOK_LINEAR;
            }
            out.push(look(c, item.node, flags))?;
        }
        // feImage の参照先：箱を持ち、自分の display が none・contents でない描く要素なら描く（M4 の単位 C2）。文字の中の要素は描かない
        if image_wants.get(item.node as usize).is_some_and(|&w| w & crate::doc::walk::WANT_IMAGE != 0)
            && !in_text
            && image_drawn(local, layout, none, contents, item.parent)
        {
            targets.push(item.node)?;
        }
        stack.push(Frame {
            node: item.node,
            kids_styled: u8::from(kids_styled),
            kids_layout: u8::from(kids_layout),
            in_text: u8::from(in_text || (svg && local == b"text")),
            container: u8::from(svg && crate::doc::walk::container(local)),
            filter: u8::from(is_filter),
            pad: [0; 3],
        })
    })?;
    Ok((out, root, targets))
}

/// feImage の参照先を描くか（Chrome と同じ）：箱を持ち（`walk::box_display_ok`・`walk::box_conditions_ok` と入れ物の規則。
/// たどる段は同じ規則で参照先へ降りる：`walk::MODE_IMAGE_PASS`）、自分の display が none・contents でなく（display: none の g は箱を
/// 持つが描かない）、描く要素（図形・image・text・g・a・svg・use・switch。symbol・defs・clipPath・mask・pattern・marker・
/// グラデーション・filter などは描かない）。根は描かない（filter を使う要素はどれも根の子孫なので、根を指す feImage はいつも輪に
/// なる）。中身の箱の規則は描く木と同じ（型紙 `walk::MODE_IMAGE` の中で決まる）。M4 の単位 C2。
fn image_drawn(local: &[u8], layout: bool, none: bool, contents: bool, parent: u32) -> bool {
    layout
        && !none
        && !contents
        && parent != NONE
        && matches!(
            local,
            b"rect"
                | b"circle"
                | b"ellipse"
                | b"line"
                | b"polyline"
                | b"polygon"
                | b"path"
                | b"image"
                | b"text"
                | b"g"
                | b"a"
                | b"svg"
                | b"use"
                | b"switch"
        )
}

/// 計算した値から記録を作る。
fn look(c: &Computed, node: u32, flags: u8) -> Look {
    let fl = c.fe.used_flood(c.color);
    let li = c.fe.used_lighting(c.color);
    let on = |bit: u8, look: u8| if c.fe.current & bit != 0 { look } else { 0 };
    let current = on(FE_FLOOD_CURRENT, LOOK_FLOOD_CURRENT) | on(FE_LIGHTING_CURRENT, LOOK_LIGHT_CURRENT);
    Look {
        flood: [f64::from(fl.r), f64::from(fl.g), f64::from(fl.b), f64::from(fl.a) * c.fe.flood_opacity],
        lighting: [f64::from(li.r), f64::from(li.g), f64::from(li.b), f64::from(li.a)],
        font: c.font_size,
        line: c.line_height,
        node,
        flags: flags | current,
        pad: [0; 3],
    }
}

/// 節 `node` の記録。
fn find_look(looks: &[Look], node: u32, budget: &Budget<'_>) -> Result<Option<Look>, Error> {
    let i = lower_bound_try(budget, looks, |l| Ok(l.node < node))?;
    Ok(looks.get(i).filter(|l| l.node == node).copied())
}

/// 様式がないときの文字の大きさと行の高さ（既定の文字の大きさ）。
fn default_font(d: &Document<'_>) -> (f64, f64) {
    (d.font_size, Computed::initial(d.font_size).line_height)
}

/// 単位の属性（ちょうどの言葉だけ。ほかは既定）。
fn units_of(v: &[u8], default: u8) -> u8 {
    match v {
        b"userSpaceOnUse" => UNITS_USER,
        b"objectBoundingBox" => UNITS_OBB,
        _ => default,
    }
}

/// color-interpolation-filters のプレゼンテーション属性（auto・sRGB は偽、linearRGB は真。大文字小文字を問わず前後の空白を
/// 除く。`inherit`・壊れた値は None）。
fn ci_attr(v: &[u8], budget: &Budget<'_>) -> Result<Option<bool>, Error> {
    let mut vals = Values::new(v, Span::new(0, v.len()), budget_ref(budget));
    let t = vals.next()?;
    if t.kind != crate::css::lex::Kind::Ident || !vals.at_end()? {
        return Ok(None);
    }
    let is = |w: &[u8]| crate::css::lex::ident_is(v, t.inner, t.escaped, w);
    Ok(if is(b"auto") || is(b"srgb") {
        Some(false)
    } else if is(b"linearrgb") {
        Some(true)
    } else {
        None
    })
}

/// 領域・部分領域の長さを読む文脈：文字の大きさと行の高さ・長さの単位の文脈・割合と長さの混ざった計算の基準（objectBoundingBox なら
/// 箱の 1、userSpaceOnUse なら根の svg の表示の領域）・その基準を使った印。
struct RegionCx<'a> {
    font: (f64, f64),
    base: &'a Base,
    units: u8,
    root: (f64, f64),
    rooted: &'a Cell<bool>,
}

/// 領域・部分領域の長さ（壊れた値は None）と、% で書いたかの印。% は 100 で割った割合、ほかはユーザー単位の数。
fn region_len(v: &[u8], cx: &RegionCx<'_>, axis: Axis, budget: &Budget<'_>) -> Result<Option<(f64, bool)>, Error> {
    let obb = cx.units == UNITS_OBB;
    let base = Base { viewport: Some(if obb { (1.0, 1.0) } else { cx.root }), ..*cx.base };
    let m = Metric { font: cx.font.0, line: cx.font.1, vertical: 0, base: &base };
    let unit_px = |v, unit| m.unit_px(v, unit);
    let math_at = MathAt { px: &unit_px, basis: base.hundred(axis), numbers: true };
    let mut vals = Values::new(v, Span::new(0, v.len()), budget_ref(budget)).with_math(math_at);
    let Some(l) = vals.length(true)? else { return Ok(None) };
    if !vals.at_end()? {
        return Ok(None);
    }
    if l.unit == Unit::Percent {
        return Ok(Some((l.value / 100.0, true)));
    }
    if vals.is_relative() && !obb {
        cx.rooted.set(true);
    }
    Ok(resolve(l, cx.font.0, cx.font.1, cx.base, axis).map(|x| (x, false)))
}

/// x・y・width・height の名前と向き。
const REGION: [(&[u8], Axis); 4] = [(b"x", Axis::X), (b"y", Axis::Y), (b"width", Axis::X), (b"height", Axis::Y)];

/// filter の要素 `node` の型紙を作る。
#[allow(clippy::too_many_arguments, reason = "集める途中の置き場をまとめて渡す")]
fn element_def(
    d: &Document<'_>,
    images: &Images<'_>,
    node: u32,
    looks: &[Look],
    base: &Base,
    set: &mut FilterSet<'_>,
    names: &mut MVec<'_, ResultName>,
    pend: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Some(n) = d.xml.node(node) else { return Ok(()) };
    let input = d.input;
    let me = find_look(looks, node, budget)?;
    let flags = me.map_or(0, |l| l.flags);
    let font = match me {
        Some(l) if flags & LOOK_STYLED != 0 => (l.font, l.line),
        _ => default_font(d),
    };
    // 属性（filterUnits・primitiveUnits・領域・color-interpolation-filters）
    let (mut units, mut prim_units) = (UNITS_OBB, UNITS_USER);
    let mut lens: [Option<&[u8]>; 4] = [None; 4];
    let mut ci: Option<bool> = None;
    for a in d.xml.attrs_of(n) {
        budget.spend(cost::OP_STEP)?;
        if a.ns != NS_NONE {
            continue;
        }
        let v = d.xml.value(input, a);
        match a.local.of(input) {
            b"filterUnits" => units = units_of(v, UNITS_OBB),
            b"primitiveUnits" => prim_units = units_of(v, UNITS_USER),
            b"color-interpolation-filters" => ci = ci_attr(v, budget)?,
            name => {
                if let Some(k) = REGION.iter().position(|(r, _)| *r == name)
                    && let Some(x) = lens.get_mut(k)
                {
                    *x = Some(v);
                }
            }
        }
    }
    if d.styles.lengths {
        // `var()` を展開した値
        for (x, (name, _)) in lens.iter_mut().zip(REGION) {
            if x.is_some() {
                *x = d.length_attr(NONE, node, name, budget)?;
            }
        }
    }
    let rooted = Cell::new(false);
    let region_cx = RegionCx { font, base, units, root: set.root, rooted: &rooted };
    // 領域（既定は -10%・-10%・120%・120%。壊れた値は既定）
    let mut region = [-0.1, -0.1, 1.2, 1.2];
    let mut pct = 0b1111u8;
    for (k, &(_, axis)) in REGION.iter().enumerate() {
        let Some(v) = lens.get(k).copied().flatten() else { continue };
        let Some((x, is_pct)) = region_len(v, &region_cx, axis, budget)? else { continue };
        let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
        if let Some(r) = region.get_mut(k) {
            *r = x;
        }
        if is_pct {
            pct |= bit;
        } else {
            pct &= !bit;
        }
    }
    // 色の空間（箱があれば計算した値、なければ属性、なければ sRGB）
    let linear = if flags & LOOK_LAYOUT != 0 { flags & LOOK_LINEAR != 0 } else { ci.unwrap_or(false) };
    let first = u32::try_from(set.prims.len()).map_err(|_| budget.too_large())?;
    let input_first = set.inputs.len();
    names.clear();
    pend.clear();
    let cx = PrimCx {
        d,
        images,
        filter_linear: linear,
        kids_styled: flags & LOOK_KIDS_STYLED != 0,
        kids_layout: flags & LOOK_KIDS_LAYOUT != 0,
        region: RegionCx { units: prim_units, ..region_cx },
    };
    let mut ch = n.first_child;
    while let Some(c) = d.xml.node(ch) {
        budget.spend(cost::OP_STEP)?;
        let child = ch;
        ch = c.next_sibling;
        if c.kind != KIND_ELEMENT || c.ns != NS_SVG {
            continue;
        }
        let Some(kind) = primitive_kind(c.local.of(input)) else { continue };
        let k = u32::try_from(set.prims.len()).map_err(|_| budget.too_large())?.saturating_sub(first);
        let look = find_look(looks, child, budget)?;
        prim(&cx, c, child, kind, k, look, set, names, pend, budget)?;
    }
    let count = u32::try_from(set.prims.len()).map_err(|_| budget.too_large())?.saturating_sub(first);
    let reads = resolve_inputs(d, first, count, input_first, set, names, pend, budget)?;
    set.defs.push(FilterDef {
        region,
        node,
        prims: [first, count],
        units,
        prim_units,
        pct,
        kind: FILTER_ELEMENT,
        per_pixel: 0,
        keeps_alpha: 0,
        reads: if rooted.get() { reads | ROOT_REGION } else { reads },
        pad: 0,
        first_image: NONE,
    })
}

/// プリミティブを読む文脈。
struct PrimCx<'a, 'd, 'i> {
    d: &'a Document<'d>,
    /// 読んだ画像の表（feImage の data: のラスターの画像。M4 の単位 C3）
    images: &'a Images<'i>,
    filter_linear: bool,
    kids_styled: bool,
    kids_layout: bool,
    /// 部分領域を読む文脈（文字の大きさはプリミティブごとに替える）
    region: RegionCx<'a>,
}

/// プリミティブの要素 `n`（型紙の中の番号 `k`）を読んで積む（様式がなくて色の要るものは飛ばす）。
#[allow(clippy::too_many_arguments, reason = "集める途中の置き場をまとめて渡す")]
fn prim(
    cx: &PrimCx<'_, '_, '_>,
    n: &Node,
    node: u32,
    kind: u8,
    k: u32,
    look: Option<Look>,
    set: &mut FilterSet<'_>,
    names: &mut MVec<'_, ResultName>,
    pend: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let d = cx.d;
    let input = d.input;
    let flags = look.map_or(0, |l| l.flags);
    let styled = cx.kids_styled && flags & LOOK_STYLED != 0;
    let layout = cx.kids_layout && flags & LOOK_LAYOUT != 0;
    if needs_style(kind) && !styled {
        return Ok(());
    }
    let font = match look {
        Some(l) if styled => (l.font, l.line),
        _ => default_font(d),
    };
    let region_cx = RegionCx { font, ..cx.region };
    let nums_first = set.nums.len();
    let fixed = slots(kind);
    set.nums.resize_to(nums_first.saturating_add(fixed), 0.0)?;
    let specs = num_specs(kind);
    for s in specs {
        budget.spend(cost::OP_STEP)?;
        put_default(set.nums.as_mut_slice(), nums_first, s);
    }
    let mut p = Prim {
        sub: [0.0; 4],
        color: [0.0; 4],
        inputs: [u32::try_from(set.inputs.len()).map_err(|_| budget.too_large())?, 0],
        nums: [u32::try_from(nums_first).map_err(|_| budget.too_large())?, 0],
        set: 0,
        bad: 0,
        href: NONE,
        image: NONE,
        kind,
        linear: 0,
        sub_set: 0,
        sub_pct: 0,
        taint: 0,
        pad: [0; 2],
        raster: NONE,
        modes: [0; 4],
        next_image: NONE,
        pad2: 0,
    };
    for w in words(kind) {
        if let Some(m) = p.modes.get_mut(usize::from(w.at)) {
            *m = w.def;
        }
    }
    if kind == P_IMAGE
        && let Some(m) = p.modes.get_mut(0)
    {
        *m = align_index(Aspect::DEFAULT.align);
    }
    let (mut in1, mut in2, mut result) = (NONE, NONE, NONE);
    let mut ci: Option<bool> = None;
    let attrs = d.xml.attrs_of(n);
    let attr_base = n.attrs.start;
    for (j, a) in attrs.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        if a.ns != NS_NONE {
            continue;
        }
        let idx = attr_base.saturating_add(u32::try_from(j).unwrap_or(0));
        let v = d.xml.value(input, a);
        let name = a.local.of(input);
        match name {
            b"in" => in1 = idx,
            b"in2" => in2 = idx,
            b"result" => result = idx,
            b"color-interpolation-filters" => ci = ci_attr(v, budget)?,
            // feImage の preserveAspectRatio（`<image>` と同じ読み方。読めない値は既定の xMidYMid meet：Chrome と同じ。
            // M4 の単位 C3）
            b"preserveAspectRatio" if kind == P_IMAGE => {
                if let Some(a) = crate::values::aspect(v, Span::new(0, v.len()), budget)? {
                    p.modes = [align_index(a.align), u8::from(a.slice), 0, 0];
                }
            }
            _ => {
                if let Some(k) = REGION.iter().position(|(r, _)| *r == name) {
                    let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
                    p.sub_set |= bit;
                    let axis = REGION.get(k).map_or(Axis::X, |r| r.1);
                    let v = if d.styles.lengths { d.length_attr(NONE, node, name, budget)?.unwrap_or(v) } else { v };
                    let (x, is_pct) =
                        region_len(v, &region_cx, axis, budget)?.unwrap_or((if k < 2 { 0.0 } else { 1.0 }, true));
                    if let Some(s) = p.sub.get_mut(k) {
                        *s = x;
                    }
                    if is_pct {
                        p.sub_pct |= bit;
                    }
                } else if let Some(s) = specs.iter().find(|s| s.name == name) {
                    read_num(set, nums_first, s, v, &mut p, budget)?;
                } else if let Some(w) = words(kind).iter().find(|w| w.name == name)
                    && let Some(i) = w.words.iter().position(|x| *x == v)
                    && let Some(m) = p.modes.get_mut(usize::from(w.at))
                {
                    *m = u8::try_from(i).unwrap_or(w.def);
                }
            }
        }
    }
    // feImage の参照先：中身の辺（use と同じ。参照の段は初めに張る）の行き先。輪として取り除いた辺なら参照先なし（透明。
    // ADR-197 (2)：M4 の filter と feImage の輪は今の参照の段の切り方。M4 の単位 C2）
    // feImage の data: のラスターの画像（木を作る段の初めに読んだもの。壊れた画像と、一覧に入らない href は NONE で透明。
    // ADR-197 (1)・M4 の単位 C3）
    if kind == P_IMAGE {
        budget.spend(cost::search(cx.images.count() as u64))?;
        let (raster, same_origin) = cx.images.of_filter(node);
        p.raster = raster;
        p.taint = if same_origin { 0 } else { TAINT_SELF };
        for e in d.refs.of(node) {
            budget.spend(cost::OP_STEP)?;
            if e.kind == EDGE_USE {
                if e.removed == 0 {
                    p.href = e.target;
                }
                break;
            }
        }
    }
    // 子（転送の関数・合わせる入力・光源）
    match kind {
        P_COMPONENT_TRANSFER => funcs(d, n, set, nums_first, &mut p, budget)?,
        P_DIFFUSE | P_SPECULAR => light(d, n, set, nums_first, &mut p, budget)?,
        _ => {}
    }
    // 入力（名前は型紙を読み終えてから解く）
    let mut inputs = 0usize;
    if kind == P_MERGE {
        let mut ch = n.first_child;
        while let Some(c) = d.xml.node(ch) {
            budget.spend(cost::OP_STEP)?;
            ch = c.next_sibling;
            if c.kind != KIND_ELEMENT || c.ns != NS_SVG || c.local.of(input) != b"feMergeNode" {
                continue;
            }
            let mut at = NONE;
            let base = c.attrs.start;
            for (j, a) in d.xml.attrs_of(c).iter().enumerate() {
                budget.spend(cost::OP_STEP)?;
                if a.ns == NS_NONE && a.local.of(input) == b"in" {
                    at = base.saturating_add(u32::try_from(j).unwrap_or(0));
                }
            }
            pend.push(at)?;
            set.inputs.push(0)?;
            inputs = inputs.saturating_add(1);
        }
    } else {
        for (i, at) in [in1, in2].into_iter().enumerate() {
            if i < input_count(kind) {
                pend.push(at)?;
                set.inputs.push(0)?;
                inputs = inputs.saturating_add(1);
            }
        }
    }
    p.inputs[1] = u32::try_from(inputs).map_err(|_| budget.too_large())?;
    p.nums[1] = u32::try_from(set.nums.len().saturating_sub(nums_first)).map_err(|_| budget.too_large())?;
    // 色の空間（箱があれば計算した値、なければ属性、なければ filter の値）
    let linear = if layout { flags & LOOK_LINEAR != 0 } else { ci.unwrap_or(cx.filter_linear) };
    p.linear = u8::from(linear);
    if let Some(l) = look {
        match kind {
            P_FLOOD | P_DROP_SHADOW => p.color = l.flood,
            P_DIFFUSE | P_SPECULAR => p.color = l.lighting,
            _ => {}
        }
    }
    // 自分だけで汚れるもの（feImage は画像を引いたときに決めた。入りから受け継ぐ分は [`resolve_inputs`] が足す）
    let current = match kind {
        P_FLOOD | P_DROP_SHADOW => flags & LOOK_FLOOD_CURRENT != 0,
        P_DIFFUSE | P_SPECULAR => flags & LOOK_LIGHT_CURRENT != 0,
        _ => false,
    };
    if current {
        p.taint = TAINT_SELF;
    }
    if result != NONE {
        names.push(ResultName { attr: result, prim: k })?;
    }
    set.prims.push(p)
}

/// 欄に既定の値を置く。
fn put_default(nums: &mut [f64], first: usize, s: &NumSpec) {
    let at = first.saturating_add(usize::from(s.slot));
    let width = if matches!(s.how, HOW_NUM2 | HOW_INT2 | HOW_NUM2_32) { 2 } else { 1 };
    for (i, &v) in s.def.iter().take(width).enumerate() {
        if s.how == HOW_LIST32 {
            break;
        }
        if let Some(x) = nums.get_mut(at.saturating_add(i)) {
            *x = v;
        }
    }
}

/// 数の属性 1 つを読む（並びは決まった欄のあとに足し、欄に長さを置く。壊れた値は既定の値のまま壊れた印）。
fn read_num(
    set: &mut FilterSet<'_>,
    first: usize,
    s: &NumSpec,
    v: &[u8],
    p: &mut Prim,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    use crate::values::svgnum;
    let bit = 1u32.checked_shl(u32::from(s.slot)).unwrap_or(0);
    p.set |= bit;
    let at = first.saturating_add(usize::from(s.slot));
    let range = Span::new(0, v.len());
    let got: Option<[f64; 2]> = match s.how {
        HOW_NUM => svgnum::number(v, range, budget)?.map(|x| [x, 0.0]),
        HOW_NUM32 => svgnum::number_f32(v, range, budget)?.map(|x| [x, 0.0]),
        HOW_NUM2 => svgnum::number_pair(v, range, budget)?.map(|(a, b)| [a, b]),
        HOW_NUM2_32 => svgnum::number_pair_f32(v, range, budget)?.map(|(a, b)| [a, b]),
        HOW_INT => svgnum::integer(v, range, budget)?.map(|x| [f64::from(x), 0.0]),
        HOW_INT2 => svgnum::integer_pair(v, range, budget)?.map(|(a, b)| [f64::from(a), f64::from(b)]),
        _ => {
            // 並び：決まった欄のあとに足す（種類ごとに並びの属性は 1 つ。転送の関数の表はチャンネルの順）
            let start = set.nums.len();
            let nums = &mut set.nums;
            let n = svgnum::number_list_f32(v, range, budget, &mut |x| nums.push(x))?;
            match n {
                Some(n) => {
                    if let Some(x) = set.nums.get_mut(at) {
                        *x = n as f64;
                    }
                }
                None => {
                    set.nums.truncate(start);
                    p.bad |= bit;
                }
            }
            return Ok(());
        }
    };
    match got {
        Some(vals) => {
            let width = if matches!(s.how, HOW_NUM2 | HOW_INT2 | HOW_NUM2_32) { 2 } else { 1 };
            for (i, &x) in vals.iter().take(width).enumerate() {
                if let Some(y) = set.nums.get_mut(at.saturating_add(i)) {
                    *y = x;
                }
            }
        }
        None => p.bad |= bit,
    }
    Ok(())
}

/// feComponentTransfer の子（直下の SVG の feFuncR・G・B・A の、それぞれ最後のもの。display を見ない）。
fn funcs(
    d: &Document<'_>,
    n: &Node,
    set: &mut FilterSet<'_>,
    first: usize,
    p: &mut Prim,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let input = d.input;
    let mut last = [NONE; 4];
    let mut ch = n.first_child;
    while let Some(c) = d.xml.node(ch) {
        budget.spend(cost::OP_STEP)?;
        let at = ch;
        ch = c.next_sibling;
        if c.kind != KIND_ELEMENT || c.ns != NS_SVG {
            continue;
        }
        let k = match c.local.of(input) {
            b"feFuncR" => 0usize,
            b"feFuncG" => 1,
            b"feFuncB" => 2,
            b"feFuncA" => 3,
            _ => continue,
        };
        if let Some(x) = last.get_mut(k) {
            *x = at;
        }
    }
    for (k, &f) in last.iter().enumerate() {
        let base = k.saturating_mul(slot::FUNC_STRIDE);
        // 関数のないチャンネルも既定の値を置く（identity）
        for s in FUNC {
            budget.spend(cost::OP_STEP)?;
            put_default(set.nums.as_mut_slice(), first.saturating_add(base), s);
        }
        let Some(c) = d.xml.node(f) else { continue };
        for a in d.xml.attrs_of(c) {
            budget.spend(cost::OP_STEP)?;
            if a.ns != NS_NONE {
                continue;
            }
            let v = d.xml.value(input, a);
            let name = a.local.of(input);
            if name == b"type" {
                if let Some(i) = FUNC_TYPES.iter().position(|x| *x == v)
                    && let Some(m) = p.modes.get_mut(k)
                {
                    *m = u8::try_from(i).unwrap_or(FUNC_IDENTITY);
                }
            } else if let Some(s) = FUNC.iter().find(|s| s.name == name) {
                let shifted = NumSpec { slot: s.slot.saturating_add(u8::try_from(base).unwrap_or(0)), ..*s };
                read_num(set, first, &shifted, v, p, budget)?;
            }
        }
    }
    Ok(())
}

/// 照明の光源（直下の SVG の光源の初めのもの。なければ [`LIGHT_NONE`]）。
fn light(
    d: &Document<'_>,
    n: &Node,
    set: &mut FilterSet<'_>,
    first: usize,
    p: &mut Prim,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let input = d.input;
    for s in LIGHT {
        budget.spend(cost::OP_STEP)?;
        put_default(set.nums.as_mut_slice(), first, s);
    }
    let mut ch = n.first_child;
    while let Some(c) = d.xml.node(ch) {
        budget.spend(cost::OP_STEP)?;
        ch = c.next_sibling;
        if c.kind != KIND_ELEMENT || c.ns != NS_SVG {
            continue;
        }
        let kind = match c.local.of(input) {
            b"feDistantLight" => LIGHT_DISTANT,
            b"fePointLight" => LIGHT_POINT,
            b"feSpotLight" => LIGHT_SPOT,
            _ => continue,
        };
        if let Some(m) = p.modes.get_mut(0) {
            *m = kind;
        }
        for a in d.xml.attrs_of(c) {
            budget.spend(cost::OP_STEP)?;
            if a.ns != NS_NONE {
                continue;
            }
            let name = a.local.of(input);
            if let Some(s) = LIGHT.iter().find(|s| s.name == name) {
                read_num(set, first, s, d.xml.value(input, a), p, budget)?;
            }
        }
        break;
    }
    Ok(())
}

/// 型紙のプリミティブの入力の名前を解く（`SourceGraphic`・`SourceAlpha` を先に、次に前で最も近い result、なければ前の
/// プリミティブ（初めなら SourceGraphic））。[`FilterDef::reads`] の印を返す。
#[allow(clippy::too_many_arguments, reason = "集める途中の置き場をまとめて渡す")]
fn resolve_inputs(
    d: &Document<'_>,
    first: u32,
    count: u32,
    input_first: usize,
    set: &mut FilterSet<'_>,
    names: &mut MVec<'_, ResultName>,
    pend: &MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<u8, Error> {
    let attrs = d.xml.attrs.as_slice();
    let mut reads = 0u8;
    let value = |i: u32| attrs.get(i as usize).map_or(&[][..], |a| d.xml.value(d.input, a));
    // 名前の順（同じ名前はプリミティブの順：並べ替えは安定）
    stable_sort_try(budget, names.as_mut_slice(), |a, b| {
        Ok(bytes_cmp(budget, value(a.attr), value(b.attr))? == core::cmp::Ordering::Less)
    })?;
    let ns = names.as_slice();
    for k in 0..count {
        budget.spend(cost::OP_STEP)?;
        let Some(p) = set.prims.get(first.saturating_add(k) as usize).copied() else { break };
        let default = if k == 0 { IN_SOURCE_GRAPHIC } else { k.saturating_sub(1) };
        if matches!(p.kind, P_DIFFUSE | P_SPECULAR | P_DISPLACEMENT) {
            reads |= HAS_LIGHT;
        }
        let mut taint = p.taint;
        let mut pass = 0u8;
        for j in 0..p.inputs[1] {
            budget.spend(cost::OP_STEP)?;
            let slot_at = p.inputs[0].saturating_add(j) as usize;
            let Some(&at) = pend.get(slot_at.saturating_sub(input_first)) else { continue };
            let resolved = if at == NONE {
                default
            } else {
                let v = value(at);
                if v == b"SourceGraphic" {
                    IN_SOURCE_GRAPHIC
                } else if v == b"SourceAlpha" {
                    IN_SOURCE_ALPHA
                } else if v.is_empty() {
                    default
                } else {
                    // (名前, 番号) < (v, k) の数：その 1 つ前が同じ名前なら、前で最も近いもの
                    let i = lower_bound_try(budget, ns, |x| {
                        Ok(match bytes_cmp(budget, value(x.attr), v)? {
                            core::cmp::Ordering::Less => true,
                            core::cmp::Ordering::Equal => x.prim < k,
                            core::cmp::Ordering::Greater => false,
                        })
                    })?;
                    match i.checked_sub(1).and_then(|i| ns.get(i)) {
                        Some(x) if x.prim < k && crate::mem::bytes_eq(budget, value(x.attr), v)? => x.prim,
                        _ => default,
                    }
                }
            };
            if resolved == IN_SOURCE_ALPHA {
                reads |= READS_ALPHA;
            }
            if let Some(x) = set.inputs.get_mut(slot_at) {
                *x = resolved;
            }
            let bits = match resolved {
                IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA => TAINT_SRC,
                at => {
                    set.prims.get(first.saturating_add(at) as usize).map_or(0, |o| o.taint & (TAINT_SELF | TAINT_SRC))
                }
            };
            taint |= bits;
            if p.kind == P_DISPLACEMENT && j == 1 {
                taint |= bits.checked_shl(TAINT_MAP).unwrap_or(0);
                // 地図が中身に依らずに汚れていなければ、値を通すだけにはならない
                if bits & TAINT_SELF == 0 {
                    pass = 0;
                }
            }
            if j == 0 && matches!(p.kind, P_DISPLACEMENT | P_TILE) {
                pass = pass_bit(p.linear)
                    & match resolved {
                        IN_SOURCE_GRAPHIC if p.kind == P_DISPLACEMENT => u8::MAX,
                        IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA => 0,
                        at => set.prims.get(first.saturating_add(at) as usize).map_or(0, |o| o.taint),
                    };
            }
        }
        taint |= pass;
        if let Some(q) = set.prims.get_mut(first.saturating_add(k) as usize) {
            q.taint = taint;
        }
    }
    Ok(reads)
}

// ---------------------------------------------------------------------------------------------------------------------
// CSS の関数

/// CSS の関数の長さの上限（Chrome の計算した値と同じく ±2²⁵ px で切る。値を有限に保つ）。
const CSS_LEN_MAX: f64 = 33_554_432.0;

/// CSS の関数の型紙を始める（関数は [`push_css`] で足す）。返すのは型紙の番号。
pub(crate) fn start_css(set: &mut FilterSet<'_>, budget: &Budget<'_>) -> Result<u32, Error> {
    let at = u32::try_from(set.defs.len()).map_err(|_| budget.too_large())?;
    let first = u32::try_from(set.prims.len()).map_err(|_| budget.too_large())?;
    set.defs.push(FilterDef {
        region: [0.0; 4],
        node: NONE,
        prims: [first, 0],
        units: UNITS_USER,
        prim_units: UNITS_USER,
        pct: 0,
        kind: FILTER_CSS,
        per_pixel: 1,
        keeps_alpha: 1,
        reads: 0,
        pad: 0,
        first_image: NONE,
    })?;
    Ok(at)
}

/// CSS の関数 `f`（url でないもの）を型紙 `def` の最後のプリミティブにする（Filter Effects 1 §13 の SVG の式）。色の空間は
/// ここでは決めない（[`Prim::linear`] は 0）：並びの頭は sRGB、url の filter のあとはその結果の空間で、幾何
/// （`crate::filter::geometry`）が使いの外接矩形で飛ばす url の filter を除いてから決める（Chrome と同じ。ADR-207 (17)・
/// ADR-210 (3)）。長さは宣言した要素の文字の大きさ `font` で解き、drop-shadow の currentColor は使う要素の `color` で解く。
pub(crate) fn push_css(
    set: &mut FilterSet<'_>,
    def: u32,
    f: &FilterFn,
    color: Color,
    font: (f64, f64),
    base: &Base,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    budget.spend(cost::OP_STEP)?;
    let Some(dd) = set.defs.get(def as usize).copied() else { return Ok(()) };
    let k = dd.prims[1];
    // 値は読む段で有限と確かめたので、解けないのは f64 のあふれだけ：符号の側の端にする（2 回目のレビュー）
    let len = |l: Length| {
        let edge = if l.value < 0.0 { -CSS_LEN_MAX } else { CSS_LEN_MAX };
        let x = resolve(l, font.0, font.1, base, Axis::Diag).unwrap_or(edge);
        crate::math::clamp(x, -CSS_LEN_MAX, CSS_LEN_MAX)
    };
    let nums_first = set.nums.len();
    // currentColor の drop-shadow()（色を書かないものも）は汚れた値（[`Prim::taint`]）
    let mut taint = 0u8;
    let (kind, modes, color) = match *f {
        FilterFn::Url { .. } => return Ok(()),
        FilterFn::Blur(l) => {
            let s = len(l);
            set.nums.append_slice(&[s, s])?;
            (P_BLUR, [0u8; 4], [0.0; 4])
        }
        FilterFn::HueRotate(deg) => {
            set.nums.append_slice(&[1.0, f64::from(css_f32(deg))])?;
            (P_COLOR_MATRIX, [MATRIX_HUE_ROTATE, 0, 0, 0], [0.0; 4])
        }
        FilterFn::DropShadow { color: c, dx, dy, std } => {
            let s = len(std);
            set.nums.append_slice(&[len(dx), len(dy), s, s])?;
            let c = match c {
                Some(ColorValue::Color(c)) => c,
                _ => {
                    taint = TAINT_SELF;
                    color
                }
            };
            (P_DROP_SHADOW, [0u8; 4], [f64::from(c.r), f64::from(c.g), f64::from(c.b), f64::from(c.a)])
        }
        FilterFn::Amount(a, x) => {
            if a == Amount::Saturate {
                set.nums.append_slice(&[1.0, f64::from(css_f32(x))])?;
                (P_COLOR_MATRIX, [MATRIX_SATURATE, 0, 0, 0], [0.0; 4])
            } else {
                let m = css_matrix(a, css_f32(x));
                set.nums.push(20.0)?;
                set.nums.append_slice(&m.map(f64::from))?;
                // α の行が恒等でなければ（opacity()）、url の filter の連鎖の頭に畳めるのは SourceAlpha を読まない型紙だけ
                if m.get(15..20) != Some(&[0.0, 0.0, 0.0, 1.0, 0.0][..])
                    && let Some(d) = set.defs.get_mut(def as usize)
                {
                    d.keeps_alpha = 0;
                }
                (P_COLOR_MATRIX, [MATRIX_MATRIX, 0, 0, 0], [0.0; 4])
            }
        }
    };
    let count = set.nums.len().saturating_sub(nums_first);
    let input_at = u32::try_from(set.inputs.len()).map_err(|_| budget.too_large())?;
    set.inputs.push(if k == 0 { IN_SOURCE_GRAPHIC } else { k.saturating_sub(1) })?;
    taint |= match k.checked_sub(1) {
        None => TAINT_SRC,
        Some(j) => set.prims.get(dd.prims[0].saturating_add(j) as usize).map_or(0, |o| o.taint),
    };
    // 書いた印は決まった欄すべて
    let fixed = slots(kind);
    let set_bits = if fixed == 0 { 0 } else { u32::MAX.checked_shr(32u32.saturating_sub(fixed as u32)).unwrap_or(0) };
    set.prims.push(Prim {
        sub: [0.0; 4],
        color,
        inputs: [input_at, 1],
        nums: [
            u32::try_from(nums_first).map_err(|_| budget.too_large())?,
            u32::try_from(count).map_err(|_| budget.too_large())?,
        ],
        set: set_bits,
        bad: 0,
        href: NONE,
        image: NONE,
        kind,
        linear: 0,
        sub_set: 0,
        sub_pct: 0,
        taint,
        pad: [0; 2],
        raster: NONE,
        modes,
        next_image: NONE,
        pad2: 0,
    })?;
    if let Some(x) = set.defs.get_mut(def as usize) {
        x.prims[1] = k.saturating_add(1);
        // blur()・drop-shadow() が 1 つでもあれば局所の面で求める
        if kind != P_COLOR_MATRIX {
            x.per_pixel = 0;
        }
    }
    Ok(())
}

/// CSS の関数の数（f64）を f32 に（最も近い値。f32 の外は端で切る：色の行列の係数を有限に保つ。Chrome は CSS の数を f32 に
/// して行列を作る。ADR-207）。
fn css_f32(x: f64) -> f32 {
    let m = f64::from(f32::MAX);
    crate::math::clamp(x, -m, m) as f32
}

/// CSS の関数（saturate と hue-rotate を除く）の色の行列（Filter Effects 1 §13 の式を、Chrome と同じに f32 の係数と f32 の
/// 演算で。Chrome 158 の出力で照らした。ADR-207）。grayscale・sepia・invert・opacity の量は読む段で 1 に頭打ち。
fn css_matrix(a: Amount, x: f32) -> [f32; 20] {
    match a {
        Amount::Brightness => {
            [x, 0.0, 0.0, 0.0, 0.0, 0.0, x, 0.0, 0.0, 0.0, 0.0, 0.0, x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        }
        Amount::Contrast => {
            let o = 0.5 - 0.5 * x;
            [x, 0.0, 0.0, 0.0, o, 0.0, x, 0.0, 0.0, o, 0.0, 0.0, x, 0.0, o, 0.0, 0.0, 0.0, 1.0, 0.0]
        }
        Amount::Invert => {
            let m = 1.0 - 2.0 * x;
            [m, 0.0, 0.0, 0.0, x, 0.0, m, 0.0, 0.0, x, 0.0, 0.0, m, 0.0, x, 0.0, 0.0, 0.0, 1.0, 0.0]
        }
        Amount::Opacity => {
            [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, x, 0.0]
        }
        Amount::Grayscale => {
            let t = 1.0 - x;
            [
                0.2126 + 0.7874 * t,
                0.7152 - 0.7152 * t,
                0.0722 - 0.0722 * t,
                0.0,
                0.0,
                0.2126 - 0.2126 * t,
                0.7152 + 0.2848 * t,
                0.0722 - 0.0722 * t,
                0.0,
                0.0,
                0.2126 - 0.2126 * t,
                0.7152 - 0.7152 * t,
                0.0722 + 0.9278 * t,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ]
        }
        Amount::Sepia => {
            let t = 1.0 - x;
            [
                0.393 + 0.607 * t,
                0.769 - 0.769 * t,
                0.189 - 0.189 * t,
                0.0,
                0.0,
                0.349 - 0.349 * t,
                0.686 + 0.314 * t,
                0.168 - 0.168 * t,
                0.0,
                0.0,
                0.272 - 0.272 * t,
                0.534 - 0.534 * t,
                0.131 + 0.869 * t,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
            ]
        }
        // 呼び手が分ける（値 1 つの saturate の行列）
        Amount::Saturate => {
            [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        }
    }
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// filter の使いの単位の解き方：objectBoundingBox の箱（幅か高さが 0 なら filter の領域は解けないが、位置と 0 でない側の大きさは
/// 使う）と、userSpaceOnUse の % の表示の領域。
/// 幾何（`crate::filter::geometry`）と、平らにする段が要素を指す feImage の中身を写す所（[`image_map`]・[`image_sub`]）が同じ式を使う
/// （木の段に置く：平らにする段は描く段の filter のモジュールを使えない。architecture.md §2）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Units {
    bx: f64,
    by: f64,
    bw: f64,
    bh: f64,
    vp: [f64; 2],
    obb_ok: bool,
}

impl Units {
    /// 外接矩形 `bbox` と表示の領域 `vp`（描く木の要素の表示の領域はいつも決まる：根は文書の大きさから、入れ子は親から。
    /// 決まらなければ % は 0 で領域が空）。
    pub(crate) fn new(bbox: crate::geom::Rect, vp: [f64; 2], vp_known: bool) -> Units {
        let (bw, bh) = (bbox.x1 - bbox.x0, bbox.y1 - bbox.y0);
        // 幅か高さが 0 の箱（横線・縦線・点）も、位置と 0 でない側の大きさは使う（Chrome と同じ）。領域だけは、どちらかが 0 なら解けない
        let known = bw >= 0.0 && bh >= 0.0 && bw.is_finite() && bh.is_finite();
        let obb_ok = known && bw > 0.0 && bh > 0.0;
        let (bx, by, bw, bh) = if known { (bbox.x0, bbox.y0, bw, bh) } else { (0.0, 0.0, 0.0, 0.0) };
        Units { bx, by, bw, bh, vp: if vp_known { vp } else { [0.0; 2] }, obb_ok }
    }

    /// objectBoundingBox の箱の幅と高さ（使えなければ 0）。
    pub(crate) fn obb_size(&self) -> (f64, f64) {
        (self.bw, self.bh)
    }

    /// 数の単位（`units` は [`FilterDef::prim_units`]）の原点 x・y と大きさ x・y（ユーザー単位。objectBoundingBox なら外接矩形
    /// （使えなければ 0）、userSpaceOnUse なら 0・0・1・1）。
    pub(crate) fn frame(&self, units: u8) -> [f64; 4] {
        if units == UNITS_OBB { [self.bx, self.by, self.bw, self.bh] } else { [0.0, 0.0, 1.0, 1.0] }
    }

    /// 単位を解く（k：x・y・width・height）。
    fn resolve(&self, units: u8, pct: u8, k: usize, v: f64) -> f64 {
        if units == UNITS_OBB {
            match k {
                0 => self.bx + v * self.bw,
                1 => self.by + v * self.bh,
                2 => v * self.bw,
                _ => v * self.bh,
            }
        } else if pct & 1u8.checked_shl(k as u32).unwrap_or(0) != 0 {
            v * self.vp.get(k & 1).copied().unwrap_or(0.0)
        } else {
            v
        }
    }

    /// x・y・幅・高さを f32 だけで解く（交わりを比べるときだけに使う。Chrome 159 の出力に合わせた式：箱の辺 + 値 × 箱の幅を、1 段ごとに
    /// f32 に丸めて計算する。% は、書いた数のまま幅を掛けてから 100 で割る）。`set` のビットが立っていない値は `base` のもの。
    pub(crate) fn single(&self, units: u8, pct: u8, set: u8, v: [f64; 4], base: [f64; 4]) -> [f32; 4] {
        let mut r = base.map(|b| b as f32);
        for (k, (o, v)) in r.iter_mut().zip(v).enumerate() {
            let bit = 1u8.checked_shl(k as u32).unwrap_or(0);
            if set & bit == 0 {
                continue;
            }
            let obb = units == UNITS_OBB;
            let size = if obb { [self.bw, self.bh] } else { self.vp };
            let size = size.get(k & 1).copied().unwrap_or(0.0) as f32;
            let len = if pct & bit != 0 {
                (v * 100.0) as f32 * size / 100.0
            } else if obb {
                v as f32 * size
            } else {
                v as f32
            };
            *o = match k {
                0 if obb => self.bx as f32 + len,
                1 if obb => self.by as f32 + len,
                _ => len,
            };
        }
        r
    }

    /// filter の要素の型紙 `def` の領域（ユーザー単位の x0・y0・x1・y1。空か解けなければ None）。
    pub(crate) fn region(&self, def: &FilterDef) -> Option<[f64; 4]> {
        // 平らな箱と使えない箱は、下の大きさの確かめでも None になる（大きさが 0 か、0 を掛けたもの）。読む人のために先に分ける
        if def.units == UNITS_OBB && !self.obb_ok {
            return None;
        }
        let r = def.region;
        let (x, y) = (self.resolve(def.units, def.pct, 0, r[0]), self.resolve(def.units, def.pct, 1, r[1]));
        let (w, h) = (self.resolve(def.units, def.pct, 2, r[2]), self.resolve(def.units, def.pct, 3, r[3]));
        (w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite()).then_some([x, y, x + w, y + h])
    }

    /// プリミティブ `p` の部分領域の x・y・幅・高さ：既定 `base`（ユーザー単位の x0・y0・x1・y1。なければ 0）の、書いた
    /// x・y・width・height だけを置き換える（ADR-198 (4)(b)）。
    pub(crate) fn sub(&self, def: &FilterDef, p: &Prim, base: Option<[f64; 4]>) -> [f64; 4] {
        let mut r = base.map_or([0.0; 4], |u| [u[0], u[1], u[2] - u[0], u[3] - u[1]]);
        for (c, o) in r.iter_mut().enumerate() {
            let bit = 1u8.checked_shl(c as u32).unwrap_or(0);
            if p.sub_set & bit == 0 {
                continue;
            }
            *o = self.resolve(def.prim_units, p.sub_pct, c, p.sub.get(c).copied().unwrap_or(0.0));
        }
        r
    }
}

/// 要素を指す feImage の中身の写し（参照先の型紙 `t` の座標系 → filter を使う要素の座標系。`sub` はプリミティブの部分領域の
/// x・y・幅・高さ：ユーザー単位で、filter の領域で切る前のもの。Chrome 158 と同じ。M4 の単位 E1c。ADR-209 (1)(b)(e)）：
/// - 中身に % の長さがなければ（`t.rel` が 0）、部分領域の原点へのずらし（拡大はしない）
/// - % の長さがあれば、参照先の表示の領域の矩形（原点 0 0・大きさ `t.view`）を部分領域へ写す（軸ごとに 幅 ÷ 表示の領域の幅・
///   高さ ÷ 表示の領域の高さ の拡大と、原点へのずらし。preserveAspectRatio は効かない）。表示の領域が決まらなければずらしだけ
///
/// 原点が有限でないか、写しの拡大が正の有限の数でなければ None（その層は何も描かない）。
pub(crate) fn image_map(sub: [f64; 4], t: &crate::tree::Template) -> Option<Transform> {
    let [x, y, w, h] = sub;
    if !(x.is_finite() && y.is_finite()) {
        return None;
    }
    let [vw, vh] = t.view;
    if t.rel == 0 || !(vw > 0.0 && vh > 0.0) {
        return Some(Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: x, f: y });
    }
    let (sx, sy) = (w / vw, h / vh);
    (sx > 0.0 && sy > 0.0 && sx.is_finite() && sy.is_finite()).then_some(Transform {
        a: sx,
        b: 0.0,
        c: 0.0,
        d: sy,
        e: x,
        f: y,
    })
}

/// 要素を指す feImage `p`（型紙 `def` の中。入力がないので既定の部分領域は filter の領域）の部分領域の x・y・幅・高さ（ユーザー
/// 単位。書かなければ filter の領域、x だけ書けば y・幅・高さは領域のもの。領域の外の値もそのまま：filter の領域で切らない）。
/// 領域が空なら None（その使いは何も描かない）。平らにする段が [`image_map`] に渡す（幾何は自分で解いた部分領域を渡す）。
pub(crate) fn image_sub(def: &FilterDef, p: &Prim, un: &Units) -> Option<[f64; 4]> {
    let fr = un.region(def)?;
    Some(un.sub(def, p, Some(fr)))
}

#[cfg(test)]
mod tests;
