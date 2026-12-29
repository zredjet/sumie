//! 計算した値（CSS Cascade 4 §4.4・CSS Values 4・SVG 2 §13。architecture.md §4.2）。親の計算した値と要素の指定の値から、
//! 要素の計算した値を求める。木を作る段（M2）は行きがけの順に深さごとの計算した値を積み上げて使い、M1 は照合の道具
//! （`sumie-tools values`）と試験が文書の木をたどって使う（`doc::walk`）。
//!
//! - 受け継ぐプロパティは親の値から、受け継がないものは初期の値から始め、勝った宣言で上書きする。`inherit` は親の値、
//!   `initial` は初期の値、`unset` は受け継ぐなら親・ほかは初期の値
//! - 長さの文脈：`em`・`ex`・`ch`・`ic`・`cap`・`lh` は要素の文字の大きさと行の高さ（`font-size` と `line-height` 自身は親の）、
//!   `rem`・`rlh` は根の要素、`%` は最も近い表示の領域（viewBox があればその幅・高さ、なければ表示の領域の幅・高さ。
//!   `stroke-width` は対角を √2 で割ったもの）、`vw` などは文書の大きさ。解けない長さの宣言は書かなかったものとする
//! - `currentColor` は計算した値でも `currentColor` のまま受け継ぎ、使うときに要素の `color` で解く（CSS Color 4 §4.4。
//!   `color` の `currentColor` は `inherit`）
//! - 不透明度は 0〜1 に収める。`display: none` は要素ごとの印（部分木を描かないのは呼び手が決める）
//! - `transform`：属性は SVG の書き方、CSS の宣言は CSS の書き方で行列にし、`transform-origin` の点のまわりに掛ける。参照の
//!   箱は `transform-box`（初期の値は `view-box`：最も近い表示の領域の原点と幅・高さ）。`fill-box`・`stroke-box`（と、SVG の
//!   要素では同じ扱いの `content-box`・`border-box`）は外接矩形が要るので、単位の行列でない変形は「解けない」印を付ける
//!   （木を作る段で解く）

use core::cell::Cell;

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind as Tk, ident_is};
use crate::error::Error;
use crate::geom::Chain;
use crate::math;
use crate::mem::Plain;
use crate::style::cascade::{
    ORIGIN_ATTR, SRC_INPUT, SRC_SHEET, SRC_STORE, SRC_SUBST, Specified, WIDE_INHERIT, WIDE_INITIAL, WIDE_NONE,
    WIDE_UNSET,
};
use crate::style::props::{PropertyId, lookup, prop};
use crate::style::subst::ATTR_FIRST;
use crate::values::{
    self, Color, ColorValue, Extent, Fallback, Length, MathAt, Matrix4, Paint, Quantity, Transform, Unit, Values,
};
use crate::xml::lex::Span;

/// 塗りの種類。
pub(crate) const PAINT_NONE: u8 = 0;
pub(crate) const PAINT_COLOR: u8 = 1;
pub(crate) const PAINT_URL: u8 = 2;
pub(crate) const PAINT_CONTEXT_FILL: u8 = 3;
pub(crate) const PAINT_CONTEXT_STROKE: u8 = 4;

/// url の代わり（書いていない・none・色）。
pub(crate) const FALLBACK_UNSET: u8 = 0;
pub(crate) const FALLBACK_NONE: u8 = 1;
pub(crate) const FALLBACK_COLOR: u8 = 2;

/// `visibility`。
pub(crate) const VISIBLE: u8 = 0;
pub(crate) const HIDDEN: u8 = 1;
pub(crate) const COLLAPSE: u8 = 2;

/// 計算した塗り。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CPaint {
    /// 色、または url の代わりの色（`current` なら使うときに要素の `color` で解く）
    pub(crate) color: Color,
    /// url の中身の範囲（`src` の置き場の中）
    pub(crate) href: Span,
    pub(crate) kind: u8,
    pub(crate) fallback: u8,
    pub(crate) src: u8,
    pub(crate) escaped: u8,
    pub(crate) current: u8,
    pub(crate) pad: [u8; 3],
}

impl Plain for CPaint {}

impl CPaint {
    pub(crate) const NONE: CPaint = CPaint {
        color: Color::TRANSPARENT,
        href: Span { start: 0, end: 0 },
        kind: PAINT_NONE,
        fallback: FALLBACK_UNSET,
        src: 0,
        escaped: 0,
        current: 0,
        pad: [0; 3],
    };
    pub(crate) const BLACK: CPaint = CPaint { color: Color::BLACK, kind: PAINT_COLOR, ..CPaint::NONE };

    /// 色の値から（`currentColor` は印にする）。
    fn of_color(c: ColorValue) -> CPaint {
        match c {
            ColorValue::Color(c) => CPaint { color: c, kind: PAINT_COLOR, ..CPaint::NONE },
            ColorValue::CurrentColor => CPaint { color: Color::BLACK, kind: PAINT_COLOR, current: 1, ..CPaint::NONE },
        }
    }

    fn of(p: Paint, src: u8) -> CPaint {
        match p {
            Paint::None => CPaint::NONE,
            Paint::Color(c) => CPaint::of_color(c),
            Paint::ContextFill => CPaint { kind: PAINT_CONTEXT_FILL, ..CPaint::NONE },
            Paint::ContextStroke => CPaint { kind: PAINT_CONTEXT_STROKE, ..CPaint::NONE },
            Paint::Url { href, escaped, fallback } => {
                let (fb, color, current) = match fallback {
                    Fallback::Unset => (FALLBACK_UNSET, Color::TRANSPARENT, 0),
                    Fallback::None => (FALLBACK_NONE, Color::TRANSPARENT, 0),
                    Fallback::Color(ColorValue::Color(c)) => (FALLBACK_COLOR, c, 0),
                    Fallback::Color(ColorValue::CurrentColor) => (FALLBACK_COLOR, Color::BLACK, 1),
                };
                CPaint {
                    color,
                    href,
                    kind: PAINT_URL,
                    fallback: fb,
                    src,
                    escaped: u8::from(escaped),
                    current,
                    pad: [0; 3],
                }
            }
        }
    }

    /// 使う色（`currentColor` を `color` で解く）。
    pub(crate) fn used_color(&self, color: Color) -> Color {
        if self.current != 0 { color } else { self.color }
    }
}

/// 計算した値（木を作る段で深さごとに積む）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Computed {
    pub(crate) fill: CPaint,
    pub(crate) stroke: CPaint,
    pub(crate) color: Color,
    pub(crate) fill_opacity: f64,
    pub(crate) stroke_opacity: f64,
    /// ユーザー単位（% は表示の領域で解いたもの）
    pub(crate) stroke_width: f64,
    pub(crate) opacity: f64,
    pub(crate) font_size: f64,
    /// 行の高さ（px。`lh_number` なら `lh_factor` × 文字の大きさで、子は子の文字の大きさで求め直す）
    pub(crate) line_height: f64,
    pub(crate) lh_factor: f64,
    /// `stroke-width` の割合か、割合の混ざった計算（[`Computed::carried_width`]。`sw_is_pct` が 0 でないとき。計算した値は割合のまま受け継ぎ、使う要素の表示の領域で解く）
    pub(crate) sw_pct: f64,
    /// 要素の変形（`transform-origin` を含む。受け継がない）
    pub(crate) transform: Transform,
    /// `transform` の計算した値の行列（原点を掛ける前。割合の平行移動は 0 にしたもの。`transform: inherit` が受け継ぐ）
    pub(crate) transform_raw: Transform,
    /// 割合の平行移動の係数（参照の箱の幅・高さ 1 あたり：[e の幅, e の高さ, f の幅, f の高さ]。受け継いだ要素が自分の
    /// 参照の箱で解く。CSS Transforms 1・Chrome と同じ。文書の 6 回目のレビュー）
    pub(crate) raw_coef: [f64; 4],
    /// `transform-origin` の使う点（ユーザー単位。受け継がない）
    pub(crate) origin_x: f64,
    pub(crate) origin_y: f64,
    /// `transform-origin` の計算した値（[横の長さ, 横の割合, 縦の長さ, 縦の割合]。割合のまま持ち、`transform-origin:
    /// inherit` が受け継いで自分の参照の箱で解く。文書の 6 回目のレビュー）
    pub(crate) origin_spec: [f64; 4],
    pub(crate) visibility: u8,
    pub(crate) display_none: u8,
    /// 変形が解けた（0 なら外接矩形が要る：木を作る段で解く）
    pub(crate) transform_known: u8,
    pub(crate) lh_number: u8,
    pub(crate) sw_is_pct: u8,
    /// `transform-box` の参照の箱（[`TBOX_VIEW`]（初期の値）・[`TBOX_FILL`]（fill-box・content-box）・[`TBOX_STROKE`]（stroke-box・
    /// border-box）。view-box でなければ外接矩形が要る：図形は木を作る段で解く。C6）
    pub(crate) box_vb: u8,
    /// `transform` の計算した値が none でない（恒等の `scale(1)` も。受け継がない。`inherit` は親の値。グラデーションの href の
    /// 鎖が変形を受け継ぐかを決める。Chrome と同じ。ADR-145）
    pub(crate) transform_some: u8,
    /// 線と塗りの細部
    pub(crate) line: LineStyle,
    /// 幾何のプロパティ（受け継がない）
    pub(crate) geo: Geo,
    /// 効果の印（受け継がない。[`FX_CLIP`]・[`FX_ISOLATE`] など。M3 の C1 から隔てと混ぜ方は群に描き、clip・mask・filter は
    /// まだ断る）
    pub(crate) fx: u8,
    /// `mix-blend-mode` の種類（受け継がない。[`BLEND_NORMAL`] など。`props` の言葉の表の順。ADR-114）
    pub(crate) blend: u8,
    /// `transform-origin` の計算した値の長さが解けた（`transform-origin: inherit` が受け継ぐ。文書の 5 回目のレビュー）
    pub(crate) origin_known: u8,
    /// `transform_raw` の長さが解けた（割合を除く。`transform: inherit` が受け継ぐ）
    pub(crate) raw_known: u8,
    /// `transform_raw` に割合の平行移動がある（`raw_coef` を使う）
    pub(crate) raw_pct: u8,
    /// `transform_raw` が 3 次元の関数を含む（`raw3` を使う）
    pub(crate) raw_3d: u8,
    /// 個別の変形の値がある印（[`IND_TRANSLATE`]・[`IND_ROTATE`]・[`IND_SCALE`]。受け継がない。`inherit` が受け継ぐ）
    pub(crate) indiv_set: u8,
    /// 個別の変形の長さが解けた（`translate: inherit` が受け継ぐ）
    pub(crate) indiv_known: u8,
    /// 書字の向きが縦（`writing-mode` の vertical-*・sideways-*・tb・tb-rl。受け継ぐ）
    pub(crate) vertical: u8,
    /// `mask-mode` の頭の層の値（[`MASK_MODE_MATCH`]・[`MASK_MODE_ALPHA`]・[`MASK_MODE_LUMINANCE`] と印 [`MASK_MODE_UNSURE`]。
    /// 受け継がない。`inherit` は親の値。ADR-136）
    pub(crate) mask_mode: u8,
    /// `transform_raw` の 3 次元の成分（m02・m12・m30・m31・m32・m33 と 3 行目の m20・m21・m22・m23。2 次元の 6 項と合わせて
    /// 4 × 4 の全体。`transform: inherit` に 3 次元の個別の変形を重ねると 3 行目も要る。ADR-114 (8)・単位 B の 1 回目のレビュー）
    pub(crate) raw3: [f64; 10],
    /// `transform-origin` の z（長さ。受け継がない。`inherit` が受け継ぐ）
    pub(crate) origin_z: f64,
    /// 個別の変形の値：translate の x・y・z、rotate の軸 x・y・z と度、scale の x・y・z（CSS Transforms 2）
    pub(crate) indiv: [f64; 10],
    /// translate の x・y の割合（参照の箱の幅・高さに対する %。`indiv` の translate は割合を除いた長さ。使う要素の参照の
    /// 箱で解くので、`translate: inherit` の子は自分の表示の領域で解き直す。Chrome と同じ。単位 B の 3 回目のレビュー）
    pub(crate) indiv_pct: [f64; 2],
    /// `clip-path`・`mask` の url（値が url ただ 1 つのとき `PAINT_URL`。ほかは `PAINT_NONE`。受け継がない。`inherit` は親の値）。
    /// 木を作る段が要素の文脈（影の木）の値で参照先を引く（参照の辺は文脈の和。C2a の 2 回目のレビュー）
    pub(crate) clip_url: CPaint,
    pub(crate) mask_url: CPaint,
    /// `marker-start`・`marker-mid`・`marker-end` の url ただ 1 つの値（受け継ぐ。`marker` のまとめはカスケードで分ける。C5）
    pub(crate) markers: MarkerUrls,
    /// `clip-path` の url でも none でもない値の宣言の場所（CSS の基本の形。木を作る段が読む。`-webkit-clip-path` のものは
    /// 持たない：描かない。受け継がない。`inherit` は親の値。ADR-130）
    pub(crate) clip_shape: CDecl,
    /// `filter` の none でない値の宣言の場所（url と関数の並び。木を作る段が読む。受け継がない。`inherit` は親の値。M4 の単位 C）
    pub(crate) filter: CDecl,
    /// filter のプリミティブの色（flood-color・flood-opacity・lighting-color。受け継がない。M4 の単位 B）
    pub(crate) fe: FeColors,
}

/// 宣言の場所（置き場 `src` と値の範囲。`set` が 0 ならない）と、宣言した要素の文字の大きさ・行の高さ（em などは宣言した
/// 要素で解く：`inherit` は親の計算した値を受け継ぐ。Chrome と同じ。ADR-132）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CDecl {
    pub(crate) span: Span,
    pub(crate) src: u8,
    pub(crate) set: u8,
    /// 宣言の出どころ（`cascade::ORIGIN_ATTR` などの値。プレゼンテーション属性の値は単位のない長さを受ける）
    pub(crate) origin: u8,
    /// 宣言した要素が縦書きか（`vi`・`vb` の向き）
    pub(crate) vertical: u8,
    /// `inherit` で親から受け継いだ値か
    pub(crate) inherited: u8,
    /// `filter` の、use の中身が use から受け継いだ値か（それをまた受け継いだ値も。木を作るたどりが入れる）。参照の段は中身の
    /// 要素に辺を張らないので、値の参照の辺は use の側の要素だけが持つ
    pub(crate) from_use: u8,
    /// `filter` の、値の参照の辺の印（[`LINK_CUT`]・[`LINK_LIVE`]。木を作るたどりが、辺を持つ要素で 1 度だけ見て入れる）
    pub(crate) links: u8,
    pub(crate) pad: [u8; 1],
    pub(crate) font_size: f64,
    pub(crate) line_height: f64,
}

/// [`CDecl::links`]：輪として取り除いた参照の辺がある・取り除いていない参照の辺がある。
pub(crate) const LINK_CUT: u8 = 1;
pub(crate) const LINK_LIVE: u8 = 2;

impl Plain for CDecl {}

impl CDecl {
    pub(crate) const NONE: CDecl = CDecl {
        span: Span { start: 0, end: 0 },
        src: 0,
        set: 0,
        origin: 0,
        vertical: 0,
        inherited: 0,
        from_use: 0,
        links: 0,
        pad: [0; 1],
        font_size: 0.0,
        line_height: 0.0,
    };
}

/// `mask-mode`（[`Computed::mask_mode`]）：match-source（mask の要素の mask-type）・alpha・luminance。
pub(crate) const MASK_MODE_MATCH: u8 = 0;
pub(crate) const MASK_MODE_ALPHA: u8 = 1;
pub(crate) const MASK_MODE_LUMINANCE: u8 = 2;
/// [`Computed::mask_mode`] の上の位：確かめずに受けた mask のまとめから来た値（mask の要素を指す要素はまだ描かない。受け継ぐ
/// `inherit` も印を受ける。ADR-139）。
pub(crate) const MASK_MODE_UNSURE: u8 = 0x80;

/// 個別の変形の印（[`Computed::indiv_set`]）。
pub(crate) const IND_TRANSLATE: u8 = 1;
pub(crate) const IND_ROTATE: u8 = 2;
pub(crate) const IND_SCALE: u8 = 4;

/// 3 次元の成分の初期の値（2 次元の行列）。
pub(crate) const RAW3_2D: [f64; 10] = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0];

/// 効果の印：`clip-path` が url でも none でもない（基本の形など）・`filter` が url でも none でもない（フィルタの関数）・
/// `mask` が url でも none でもない・`mix-blend-mode` が normal でない・`isolation: isolate`。url の効果は参照の辺で見る
/// （参照先が正しいときだけ効く）。
pub(crate) const FX_CLIP: u8 = 1;
pub(crate) const FX_FILTER: u8 = 2;
pub(crate) const FX_MASK: u8 = 4;
pub(crate) const FX_BLEND: u8 = 8;

/// 混ぜ方の種類（`mix-blend-mode` の言葉の表の順。W3C Compositing 1・2）。
pub(crate) const BLEND_NORMAL: u8 = 0;
/// 分離できない混ぜ方の始まり（hue・saturation・color・luminosity は 12〜15）
pub(crate) const BLEND_HUE: u8 = 12;
/// `plus-lighter`（足して 1 で頭を打つ合成）
pub(crate) const BLEND_PLUS_LIGHTER: u8 = 16;
pub(crate) const FX_ISOLATE: u8 = 16;
/// CSS の個別の変形（`translate`・`rotate`・`scale`）か `offset-path` が none でない
pub(crate) const FX_CSS_TRANSFORM: u8 = 32;
/// `display: contents`
pub(crate) const FX_CONTENTS: u8 = 64;
/// `content-visibility: hidden`（入れ物の中身を描かない。NotYet でない）
pub(crate) const FX_CV_HIDDEN: u8 = 128;

/// 幾何のプロパティの欄（[`Geo::v`] の番号）。
pub(crate) const G_X: usize = 0;
pub(crate) const G_Y: usize = 1;
pub(crate) const G_WIDTH: usize = 2;
pub(crate) const G_HEIGHT: usize = 3;
pub(crate) const G_RX: usize = 4;
pub(crate) const G_RY: usize = 5;
pub(crate) const G_R: usize = 6;
pub(crate) const G_CX: usize = 7;
pub(crate) const G_CY: usize = 8;
const GEO_SLOTS: usize = 9;

/// 幾何のプロパティの計算した値（SVG 2 §10・ADR-66 (4)。受け継がない）。長さは px、割合は割合のまま（`pct` の印。使う
/// 要素の表示の領域で解く）、`auto` は印。`d` は宣言の場所（置き場と範囲。木を作る段が宣言ごとに 1 度だけ読む）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Geo {
    pub(crate) v: [f64; GEO_SLOTS],
    pub(crate) d: Span,
    /// 欄ごとの印（bit k が欄 k）
    pub(crate) pct: u16,
    pub(crate) auto: u16,
    /// `d` の置き場（[`DASH_NONE`] と同じ 0xFF ならなし）・`d` が属性（パスのデータ）か CSS（`path("…")`）か
    pub(crate) d_src: u8,
    pub(crate) d_attr: u8,
    /// width（1）・height（2）の勝った宣言が属性で、長さとして読めない（`auto` か壊れた値）。image はこれを 0 とみなして描かない
    /// （Chrome と同じ。ほかの要素は初期の値のまま。C7 の 1 回目のレビュー）
    pub(crate) bad_attr: u8,
    /// 割合の混ざった計算の答え（`pct` を立てない）を持つ欄の組（[`calc_group`]。`calc-size()` は 1 つ目の引数の割合だけ）
    pub(crate) calc_pct: u8,
}

impl Plain for Geo {}

/// [`Geo::calc_pct`] の印：x・y・width・height は 1、rx・ry は 2、cx・cy は 4、r は 8（要素の種類ごとに使う欄の組）。
pub(crate) const fn calc_group(k: usize) -> u8 {
    match k {
        G_X | G_Y | G_WIDTH | G_HEIGHT => 1,
        G_RX | G_RY => 2,
        G_CX | G_CY => 4,
        _ => 8,
    }
}

/// [`Geo::bad_attr`] の印。
pub(crate) const BAD_WIDTH: u8 = 1;
pub(crate) const BAD_HEIGHT: u8 = 2;

impl Geo {
    /// 初期の値（width・height・rx・ry は auto、ほかは 0、d は none）。
    pub(crate) const INITIAL: Geo = Geo {
        v: [0.0; GEO_SLOTS],
        d: Span { start: 0, end: 0 },
        pct: 0,
        auto: (1 << G_WIDTH) | (1 << G_HEIGHT) | (1 << G_RX) | (1 << G_RY),
        d_src: DASH_NONE,
        d_attr: 0,
        bad_attr: 0,
        calc_pct: 0,
    };

    fn copy_slot(&mut self, from: &Geo, k: usize) {
        if let (Some(d), Some(f)) = (self.v.get_mut(k), from.v.get(k)) {
            *d = *f;
        }
        let bit = 1u16.checked_shl(k as u32).unwrap_or(0);
        self.pct = (self.pct & !bit) | (from.pct & bit);
        self.auto = (self.auto & !bit) | (from.auto & bit);
        let bad = bad_bit(k);
        self.bad_attr = (self.bad_attr & !bad) | (from.bad_attr & bad);
        self.calc_pct |= from.calc_pct & calc_group(k);
    }

    /// 欄 `k` の使う値（割合は `basis` に対して。`auto` は None）。
    pub(crate) fn used(&self, k: usize, basis: Option<f64>) -> Option<f64> {
        let bit = 1u16.checked_shl(k as u32).unwrap_or(0);
        if self.auto & bit != 0 {
            return None;
        }
        let v = self.v.get(k).copied().unwrap_or(0.0);
        if self.pct & bit != 0 {
            return basis.map(|b| v * b / 100.0).filter(|x| x.is_finite());
        }
        Some(v)
    }
}

/// 線と塗りの細部（M2。受け継ぐ：塗りの規則・端・継ぎ目・miterlimit・破線・位相・paint-order・shape-rendering。受け継がない：
/// vector-effect）。破線の並びは宣言の場所（置き場と範囲）だけを持ち、木を作る段と計画が解く（同じ宣言を多くの要素が使っても
/// 写しが膨らまない）。破線の位相は長さのまま（使う要素の文脈で解く）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LineStyle {
    pub(crate) miter_limit: f64,
    pub(crate) dash_offset: Length,
    /// 破線の宣言の範囲（`dash_src` の置き場の中。`dash_src` が [`DASH_NONE`] なら実線）
    pub(crate) dash: Span,
    pub(crate) dash_src: u8,
    /// 破線を書いた要素が縦書きか（`vi`・`vb` の向き。inherit は書いた要素のもの）
    pub(crate) dash_vertical: u8,
    /// 0 非ゼロ・1 偶奇
    pub(crate) fill_rule: u8,
    /// 0 butt・1 round・2 square
    pub(crate) cap: u8,
    /// 0 miter・1 round・2 bevel
    pub(crate) join: u8,
    /// 線を塗りより先に描く（paint-order）
    pub(crate) stroke_first: u8,
    /// marker を描く位置（paint-order。[`MARKERS_LAST`]・[`MARKERS_FIRST`]・[`MARKERS_BETWEEN`]。C5）
    pub(crate) markers_at: u8,
    /// 反エイリアスなし（crispEdges・optimizeSpeed。ADR-91 (4)）
    pub(crate) crisp: u8,
    /// 画像を最近傍で写す（`image-rendering` が pixelated・crisp-edges。受け継ぐ。ADR-172）
    pub(crate) pixelated: u8,
    /// vector-effect: non-scaling-stroke（受け継がない）
    pub(crate) non_scaling: u8,
    /// clip-rule：0 非ゼロ・1 偶奇（受け継ぐ。ADR-123）
    pub(crate) clip_rule: u8,
    /// color-interpolation: linearRGB（受け継ぐ。mask とグラデーションが読む。ADR-114 (2)）
    pub(crate) interp_linear: u8,
    /// color-interpolation-filters: linearRGB（受け継ぐ。初期の値。`auto` と sRGB は 0。filter のプリミティブが読む。ADR-198 (1)(a)。
    /// M4 の単位 B）
    pub(crate) filters_linear: u8,
}

impl Plain for LineStyle {}

/// 実線（破線の宣言がない）。
pub(crate) const DASH_NONE: u8 = 0xFF;

/// marker の url（[`Computed::markers`]。start・mid・end の順。積み上げの枠を小さくするため `CPaint` より小さく持つ。C5）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MarkerUrls {
    /// url の中身の範囲（`src` の置き場の中。`set` が 0 なら none）
    pub(crate) href: [Span; 3],
    pub(crate) src: [u8; 3],
    pub(crate) escaped: [u8; 3],
    pub(crate) set: [u8; 3],
    pub(crate) pad: [u8; 3],
}

impl Plain for MarkerUrls {}

impl MarkerUrls {
    pub(crate) const NONE: MarkerUrls =
        MarkerUrls { href: [Span { start: 0, end: 0 }; 3], src: [0; 3], escaped: [0; 3], set: [0; 3], pad: [0; 3] };
}

/// filter のプリミティブの色（[`Computed::fe`]。受け継がない。`inherit` は親の計算した値。M4 の単位 B）。`currentColor` は
/// 計算した値でも印のまま受け継ぎ、使う要素の `color` で解く（Chrome と同じ。共有のメモの m4-unitB-design-notes.md）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FeColors {
    /// `flood-color`（初期の値は黒）
    pub(crate) flood: Color,
    /// `lighting-color`（初期の値は白）
    pub(crate) lighting: Color,
    /// `flood-opacity`（0〜1。初期の値は 1）
    pub(crate) flood_opacity: f64,
    /// currentColor の印（[`FE_FLOOD_CURRENT`]・[`FE_LIGHTING_CURRENT`]）と、α が 0 に丸まる色の印（[`FE_COLOR_CLEAR`]・
    /// [`FE_LIGHTING_CLEAR`]。M4 の単位 E2d）
    pub(crate) current: u8,
    pub(crate) pad: [u8; 7],
}

impl Plain for FeColors {}

/// [`FeColors::current`]：flood-color・lighting-color が currentColor。
pub(crate) const FE_FLOOD_CURRENT: u8 = 1;
pub(crate) const FE_LIGHTING_CURRENT: u8 = 2;
/// [`FeColors::current`]：`color`（受け継ぐ）・lighting-color の α が、Chrome が 8 ビットに置いて持つ書き方（[`clear_alpha`]）で、
/// 0 に丸まる。照明の色だけが見る（ADR-215 (1)）。
const FE_COLOR_CLEAR: u8 = 4;
const FE_LIGHTING_CLEAR: u8 = 8;
/// [`FeColors::current`]：照明のある文書（受け継ぐ。たどりが根の親に立てる）。なければ [`clear_alpha`] を見ない（照明のない文書の
/// 手間を変えない）。
pub(crate) const FE_LIT: u8 = 16;

impl FeColors {
    pub(crate) const INITIAL: FeColors = FeColors {
        flood: Color::BLACK,
        lighting: Color { r: 255.0, g: 255.0, b: 255.0, a: 1.0 },
        flood_opacity: 1.0,
        current: 0,
        pad: [0; 7],
    };

    /// 使う flood-color（currentColor を要素の `color` で解く）。
    pub(crate) fn used_flood(&self, color: Color) -> Color {
        if self.current & FE_FLOOD_CURRENT != 0 { color } else { self.flood }
    }

    /// 使う lighting-color（currentColor を要素の `color` で解く）。α が 8 ビットで 0 に丸まる書き方なら、α は 0。
    pub(crate) fn used_lighting(&self, color: Color) -> Color {
        let (c, clear) = if self.current & FE_LIGHTING_CURRENT != 0 {
            (color, FE_COLOR_CLEAR)
        } else {
            (self.lighting, FE_LIGHTING_CLEAR)
        };
        if self.current & clear != 0 { Color { a: 0.0, ..c } } else { c }
    }
}

/// marker を描く位置（[`LineStyle::markers_at`]）：塗りと線のあと・前・間。
pub(crate) const MARKERS_LAST: u8 = 0;
pub(crate) const MARKERS_FIRST: u8 = 1;
pub(crate) const MARKERS_BETWEEN: u8 = 2;

impl LineStyle {
    pub(crate) const INITIAL: LineStyle = LineStyle {
        miter_limit: 4.0,
        dash_offset: Length::new(0.0, Unit::None),
        dash: Span { start: 0, end: 0 },
        dash_src: DASH_NONE,
        dash_vertical: 0,
        fill_rule: 0,
        cap: 0,
        join: 0,
        stroke_first: 0,
        markers_at: MARKERS_LAST,
        crisp: 0,
        pixelated: 0,
        non_scaling: 0,
        clip_rule: 0,
        interp_linear: 0,
        filters_linear: 1,
    };
}

/// `transform-origin` の 50% 50%（CSS の初期の値・根の svg の既定）。
const ORIGIN_CENTER: [f64; 4] = [0.0, 50.0, 0.0, 50.0];

impl Plain for Computed {}

/// `line-height: normal` の代わりの数（フォントがない。CSS Inline 3 の多くの実装と同じ 1.2）。
const NORMAL_LINE: f64 = 1.2;

impl Computed {
    /// 受け継ぐ `stroke-width` の、割合か割合の混ざった計算（`sw_is_pct` が 0 でないとき）。
    fn carried_width(&self) -> Length {
        carried_length(self.sw_is_pct, self.sw_pct)
    }

    /// 線の太さが、割合と長さに分けられない計算（`min(10px, 5%)` など）で、書いた要素と基準の違うこの要素では解けないか。
    pub(crate) fn unfit_width(&self, base: &Base) -> bool {
        self.sw_is_pct != 0 && unfit(self.carried_width(), base)
    }

    /// 破線の位相の [`Computed::unfit_width`]。
    pub(crate) fn unfit_offset(&self, base: &Base) -> bool {
        unfit(self.line.dash_offset, base)
    }

    /// 根の要素の親に当たる初期の値（`font_size` は既定の文字の大きさ）。
    pub(crate) fn initial(font_size: f64) -> Computed {
        Computed {
            fill: CPaint::BLACK,
            stroke: CPaint::NONE,
            color: Color::BLACK,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            opacity: 1.0,
            font_size,
            // 呼び手の既定の文字の大きさが大きくても有限に（文書の 4 回目のレビュー）
            line_height: if (NORMAL_LINE * font_size).is_finite() { NORMAL_LINE * font_size } else { font_size },
            lh_factor: NORMAL_LINE,
            sw_pct: 0.0,
            transform: Transform::IDENTITY,
            transform_raw: Transform::IDENTITY,
            raw_coef: [0.0; 4],
            origin_x: 0.0,
            origin_y: 0.0,
            // 根の `transform-origin: inherit` は CSS の初期の値
            origin_spec: ORIGIN_CENTER,
            visibility: VISIBLE,
            display_none: 0,
            transform_known: 1,
            transform_some: 0,
            lh_number: 1,
            sw_is_pct: 0,
            box_vb: 1,
            line: LineStyle::INITIAL,
            geo: Geo::INITIAL,
            fx: 0,
            blend: BLEND_NORMAL,
            origin_known: 1,
            raw_known: 1,
            raw_pct: 0,
            raw_3d: 0,
            indiv_set: 0,
            indiv_known: 1,
            vertical: 0,
            mask_mode: MASK_MODE_MATCH,
            raw3: RAW3_2D,
            origin_z: 0.0,
            indiv: [0.0; 10],
            indiv_pct: [0.0; 2],
            clip_url: CPaint::NONE,
            mask_url: CPaint::NONE,
            markers: MarkerUrls::NONE,
            clip_shape: CDecl::NONE,
            filter: CDecl::NONE,
            fe: FeColors::INITIAL,
        }
    }

    /// `clip-path` が none でない（url でも形でも。参照先が引けるかに依らない）。
    pub(crate) fn clip_set(&self) -> bool {
        self.fx & FX_CLIP != 0 || self.clip_url.kind == PAINT_URL
    }

    /// `mask` が none でない（url でもほかの形でも。参照先が引けるかに依らない）。
    pub(crate) fn mask_set(&self) -> bool {
        self.fx & FX_MASK != 0 || self.mask_url.kind == PAINT_URL
    }
}

/// 計算に使うプロパティの番号（表を 1 度だけ引く）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct PropIds {
    color: Option<PropertyId>,
    display: Option<PropertyId>,
    fill: Option<PropertyId>,
    fill_opacity: Option<PropertyId>,
    font_size: Option<PropertyId>,
    line_height: Option<PropertyId>,
    opacity: Option<PropertyId>,
    stroke: Option<PropertyId>,
    stroke_opacity: Option<PropertyId>,
    stroke_width: Option<PropertyId>,
    transform: Option<PropertyId>,
    transform_box: Option<PropertyId>,
    transform_origin: Option<PropertyId>,
    visibility: Option<PropertyId>,
    fill_rule: Option<PropertyId>,
    clip_rule: Option<PropertyId>,
    color_interpolation: Option<PropertyId>,
    color_interpolation_filters: Option<PropertyId>,
    flood_color: Option<PropertyId>,
    flood_opacity: Option<PropertyId>,
    lighting_color: Option<PropertyId>,
    linecap: Option<PropertyId>,
    linejoin: Option<PropertyId>,
    miterlimit: Option<PropertyId>,
    dasharray: Option<PropertyId>,
    dashoffset: Option<PropertyId>,
    paint_order: Option<PropertyId>,
    shape_rendering: Option<PropertyId>,
    image_rendering: Option<PropertyId>,
    vector_effect: Option<PropertyId>,
    geo: [Option<PropertyId>; GEO_SLOTS],
    d: Option<PropertyId>,
    clip_path: Option<PropertyId>,
    filter: Option<PropertyId>,
    /// `mask-image`・`mask-mode`（`mask`・`-webkit-mask` のまとめはカスケードで分ける。ADR-136）
    mask_image: Option<PropertyId>,
    mask_mode: Option<PropertyId>,
    /// marker-start・marker-mid・marker-end（C5）
    markers: [Option<PropertyId>; 3],
    blend: Option<PropertyId>,
    isolation: Option<PropertyId>,
    /// 接頭辞つきの効果と `-webkit-mask-box-image`（none でなければまだ描かない。ADR-101。`-webkit-filter` は M4 の単位 B から
    /// filter の別名）
    prefixed: [Option<PropertyId>; 3],
    /// CSS の個別の変形と offset-path・offset（none でなければまだ描かない）
    css_transform: [Option<PropertyId>; 5],
    content_visibility: Option<PropertyId>,
    writing_mode: Option<PropertyId>,
    /// 縦書きの幅と高さの宣言を置く名前（`block-size`・`inline-size`）
    vertical_size: [Option<PropertyId>; 2],
    origin_parts: [Option<PropertyId>; 3],
}

/// 幾何の欄のプロパティの名前（[`G_X`] などの順）。
const GEO_NAMES: [&[u8]; GEO_SLOTS] = [b"x", b"y", b"width", b"height", b"rx", b"ry", b"r", b"cx", b"cy"];

impl PropIds {
    pub(crate) fn new() -> PropIds {
        PropIds {
            color: lookup(b"color", false),
            display: lookup(b"display", false),
            fill: lookup(b"fill", false),
            fill_opacity: lookup(b"fill-opacity", false),
            font_size: lookup(b"font-size", false),
            line_height: lookup(b"line-height", false),
            opacity: lookup(b"opacity", false),
            stroke: lookup(b"stroke", false),
            stroke_opacity: lookup(b"stroke-opacity", false),
            stroke_width: lookup(b"stroke-width", false),
            transform: lookup(b"transform", false),
            transform_box: lookup(b"transform-box", false),
            transform_origin: lookup(b"transform-origin", false),
            visibility: lookup(b"visibility", false),
            fill_rule: lookup(b"fill-rule", false),
            clip_rule: lookup(b"clip-rule", false),
            color_interpolation: lookup(b"color-interpolation", false),
            color_interpolation_filters: lookup(b"color-interpolation-filters", false),
            flood_color: lookup(b"flood-color", false),
            flood_opacity: lookup(b"flood-opacity", false),
            lighting_color: lookup(b"lighting-color", false),
            linecap: lookup(b"stroke-linecap", false),
            linejoin: lookup(b"stroke-linejoin", false),
            miterlimit: lookup(b"stroke-miterlimit", false),
            dasharray: lookup(b"stroke-dasharray", false),
            dashoffset: lookup(b"stroke-dashoffset", false),
            paint_order: lookup(b"paint-order", false),
            shape_rendering: lookup(b"shape-rendering", false),
            image_rendering: lookup(b"image-rendering", false),
            vector_effect: lookup(b"vector-effect", false),
            geo: GEO_NAMES.map(|n| lookup(n, false)),
            d: lookup(b"d", false),
            clip_path: lookup(b"clip-path", false),
            filter: lookup(b"filter", false),
            mask_image: lookup(b"mask-image", false),
            mask_mode: lookup(b"mask-mode", false),
            markers: [b"marker-start".as_slice(), b"marker-mid", b"marker-end"].map(|n| lookup(n, false)),
            blend: lookup(b"mix-blend-mode", false),
            isolation: lookup(b"isolation", false),
            prefixed: [
                lookup(b"-webkit-clip-path", false),
                lookup(b"-webkit-mask-box-image", false),
                lookup(b"-webkit-mask-box-image-source", false),
            ],
            css_transform: [
                lookup(b"translate", false),
                lookup(b"rotate", false),
                lookup(b"scale", false),
                lookup(b"offset-path", false),
                lookup(b"offset", false),
            ],
            content_visibility: lookup(b"content-visibility", false),
            writing_mode: lookup(b"writing-mode", false),
            vertical_size: [b"block-size".as_slice(), b"inline-size"].map(|n| lookup(n, false)),
            origin_parts: [
                lookup(b"-webkit-transform-origin-x", false),
                lookup(b"-webkit-transform-origin-y", false),
                lookup(b"-webkit-transform-origin-z", false),
            ],
        }
    }

    /// 要素の変形を拾わないもの：文字の中の要素（`tspan` など）は変形を持たないので、値を読む手間と積み上げの枠が要らない。
    pub(crate) fn without_transforms(self) -> PropIds {
        let [_, _, _, path, offset] = self.css_transform;
        PropIds {
            transform: None,
            transform_box: None,
            transform_origin: None,
            css_transform: [None, None, None, path, offset],
            origin_parts: [None; 3],
            ..self
        }
    }
}

/// 要素の指定の値のうち、計算に使うもの（並びを 1 度だけ流して拾う。払いながら。文書の 1 回目のレビュー）。
#[derive(Debug, Clone, Copy, Default)]
struct Picked {
    color: Option<Specified>,
    display: Option<Specified>,
    fill: Option<Specified>,
    fill_opacity: Option<Specified>,
    font_size: Option<Specified>,
    line_height: Option<Specified>,
    opacity: Option<Specified>,
    stroke: Option<Specified>,
    stroke_opacity: Option<Specified>,
    stroke_width: Option<Specified>,
    transform: Option<Specified>,
    transform_box: Option<Specified>,
    transform_origin: Option<Specified>,
    visibility: Option<Specified>,
    fill_rule: Option<Specified>,
    clip_rule: Option<Specified>,
    color_interpolation: Option<Specified>,
    color_interpolation_filters: Option<Specified>,
    flood_color: Option<Specified>,
    flood_opacity: Option<Specified>,
    lighting_color: Option<Specified>,
    linecap: Option<Specified>,
    linejoin: Option<Specified>,
    miterlimit: Option<Specified>,
    dasharray: Option<Specified>,
    dashoffset: Option<Specified>,
    paint_order: Option<Specified>,
    shape_rendering: Option<Specified>,
    image_rendering: Option<Specified>,
    vector_effect: Option<Specified>,
    geo: [Option<Specified>; GEO_SLOTS],
    d: Option<Specified>,
    clip_path: Option<Specified>,
    filter: Option<Specified>,
    mask_image: Option<Specified>,
    mask_mode: Option<Specified>,
    markers: [Option<Specified>; 3],
    blend: Option<Specified>,
    isolation: Option<Specified>,
    prefixed: [Option<Specified>; 3],
    css_transform: [Option<Specified>; 5],
    content_visibility: Option<Specified>,
    writing_mode: Option<Specified>,
    /// 論理の大きさを書いた要素の、縦書きの幅と高さの宣言（物理の名前と合わせた組の勝ち。`cascade::VERTICAL_SIZE`）と、その印
    vertical_size: [Option<Specified>; 2],
    logical: bool,
    /// 直接書いた `-webkit-transform-origin-x` などの成分の宣言がある（全体の言葉も。`all` が置いたものは除く。変形の原点を
    /// 解けないとみなす）
    origin_part: bool,
}

/// `p` に書く（`Result<Picked, _>` の仮の値を [`compute`] の積み上げの枠に置かない）。
fn pick(p: &mut Picked, specs: &[Specified], ids: &PropIds, budget: &Budget<'_>) -> Result<(), Error> {
    for &sp in specs {
        budget.spend(cost::OP_STEP)?;
        // 展開した長さの属性の行は、並びの終わりにまとまっている
        if sp.prop >= ATTR_FIRST {
            break;
        }
        let id = Some(sp.prop);
        let slot = if id == ids.color {
            &mut p.color
        } else if id == ids.display {
            &mut p.display
        } else if id == ids.fill {
            &mut p.fill
        } else if id == ids.fill_opacity {
            &mut p.fill_opacity
        } else if id == ids.font_size {
            &mut p.font_size
        } else if id == ids.line_height {
            &mut p.line_height
        } else if id == ids.opacity {
            &mut p.opacity
        } else if id == ids.stroke {
            &mut p.stroke
        } else if id == ids.stroke_opacity {
            &mut p.stroke_opacity
        } else if id == ids.stroke_width {
            &mut p.stroke_width
        } else if id == ids.transform {
            &mut p.transform
        } else if id == ids.transform_box {
            &mut p.transform_box
        } else if id == ids.transform_origin {
            &mut p.transform_origin
        } else if id == ids.visibility {
            &mut p.visibility
        } else if id == ids.fill_rule {
            &mut p.fill_rule
        } else if id == ids.clip_rule {
            &mut p.clip_rule
        } else if id == ids.color_interpolation {
            &mut p.color_interpolation
        } else if id == ids.color_interpolation_filters {
            &mut p.color_interpolation_filters
        } else if id == ids.flood_color {
            &mut p.flood_color
        } else if id == ids.flood_opacity {
            &mut p.flood_opacity
        } else if id == ids.lighting_color {
            &mut p.lighting_color
        } else if id == ids.linecap {
            &mut p.linecap
        } else if id == ids.linejoin {
            &mut p.linejoin
        } else if id == ids.miterlimit {
            &mut p.miterlimit
        } else if id == ids.dasharray {
            &mut p.dasharray
        } else if id == ids.dashoffset {
            &mut p.dashoffset
        } else if id == ids.paint_order {
            &mut p.paint_order
        } else if id == ids.shape_rendering {
            &mut p.shape_rendering
        } else if id == ids.image_rendering {
            &mut p.image_rendering
        } else if id == ids.vector_effect {
            &mut p.vector_effect
        } else if id == ids.d {
            &mut p.d
        } else if id == ids.clip_path {
            &mut p.clip_path
        } else if id == ids.filter {
            &mut p.filter
        } else if id == ids.mask_image {
            &mut p.mask_image
        } else if id == ids.mask_mode {
            &mut p.mask_mode
        } else if id == ids.blend {
            &mut p.blend
        } else if id == ids.isolation {
            &mut p.isolation
        } else if let Some(k) = ids.markers.iter().position(|g| id == *g) {
            match p.markers.get_mut(k) {
                Some(x) => x,
                None => continue,
            }
        } else if let Some(k) = ids.prefixed.iter().position(|g| id == *g) {
            match p.prefixed.get_mut(k) {
                Some(x) => x,
                None => continue,
            }
        } else if id == ids.content_visibility {
            &mut p.content_visibility
        } else if id == ids.writing_mode {
            &mut p.writing_mode
        } else if ids.origin_parts.contains(&id) {
            // 直接書いた成分は、全体の言葉（inherit は親の成分・initial などは初期の値）でも値を合わせない。`all` が置いたものは
            // transform-origin と同じ言葉なので同じ値（単位 B の 4・5 回目のレビュー）
            if sp.pad[2] & crate::style::cascade::FROM_ALL == 0 {
                p.origin_part = true;
            }
            continue;
        } else if let Some(k) = ids.css_transform.iter().position(|g| id == *g) {
            match p.css_transform.get_mut(k) {
                Some(x) => x,
                None => continue,
            }
        } else if let Some(k) = ids.geo.iter().position(|g| id == *g) {
            match p.geo.get_mut(k) {
                Some(x) => x,
                None => continue,
            }
        } else {
            // CSS の箱のプロパティは描かない（警告は読む段のカスケードが出す。ADR-113 (2)）。縦書きの組の大きさだけを取っておく
            if sp.pad[2] & crate::style::cascade::VERTICAL_SIZE != 0
                && let Some(k) = ids.vertical_size.iter().position(|g| id == *g)
                && let Some(x) = p.vertical_size.get_mut(k)
            {
                p.logical = true;
                *x = Some(sp);
            }
            continue;
        };
        *slot = Some(sp);
    }
    Ok(())
}

/// 指定の値の置き場（入力・XML の置き場・CSS の置き場・`var()` を展開した文字の置き場）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bufs<'a> {
    pub(crate) input: &'a [u8],
    pub(crate) store: &'a [u8],
    pub(crate) sheet: &'a [u8],
    pub(crate) subst: &'a [u8],
}

impl<'a> Bufs<'a> {
    pub(crate) fn of(&self, src: u8) -> &'a [u8] {
        match src {
            SRC_INPUT => self.input,
            SRC_STORE => self.store,
            SRC_SHEET => self.sheet,
            SRC_SUBST => self.subst,
            // 置き場は上の 4 つだけ
            _ => &[],
        }
    }
}

/// 長さの文脈の、要素の外から来るもの。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Base {
    /// 既定の文字の大きさ（`medium`。根の要素の親の文字の大きさ）
    pub(crate) default_font: f64,
    /// 根の要素の文字の大きさと行の高さ（`rem`・`rlh`。根の要素そのものでは既定の値）
    pub(crate) root_font: f64,
    pub(crate) root_line: f64,
    /// 最も近い表示の領域の幅・高さ（% の基準。決まらなければ None）
    pub(crate) viewport: Option<(f64, f64)>,
    /// 文書の大きさ（vw などの基準。決まらなければ None）
    pub(crate) doc: Option<(f64, f64)>,
    /// 根の要素を求めるか。根の svg には UA の規則の `transform-origin: 0 0` が当たらず、既定は 50% 50%。参照の箱は
    /// `transform-box` に依らず表示の領域の箱（CSS の箱を持つ要素の border-box。Chrome と同じ。ADR-85 (1)）
    pub(crate) outermost: bool,
    /// 大きさを中身で決める文書の根の要素を求めるか。変形の原点の既定（書いていないか初期の値）は 0 0（usvg と同じ。大きさが
    /// 変形に依るので表示の領域の真ん中は決まらない。書いた % と言葉は表示の領域（書いた幅・高さ、なければ 100）で解く。
    /// ADR-101 (1)・ADR-102）
    pub(crate) content_sized: bool,
}

/// % の向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    X,
    Y,
    /// 対角を √2 で割ったもの（向きのない長さ）
    Diag,
}

impl Base {
    /// 向き `axis` の 100% の長さ（表示の領域が決まらなければ None）。
    pub(crate) fn hundred(&self, axis: Axis) -> Option<f64> {
        let (w, h) = self.viewport?;
        Some(match axis {
            Axis::X => w,
            Axis::Y => h,
            Axis::Diag => math::hypot(w, h) / core::f64::consts::SQRT_2,
        })
    }
}

/// 割合の基準で値が変わる長さの、小さな番号（0 はほかの長さ）。
pub(crate) const fn carried_code(unit: Unit) -> u8 {
    match unit {
        Unit::Percent => 1,
        Unit::Sum => 2,
        Unit::Split => 3,
        _ => 0,
    }
}

/// 書いた要素の割合の基準でしか解けない長さで、`base` の基準（対角）では解けないか。
fn unfit(l: Length, base: &Base) -> bool {
    l.unit == Unit::Split && l.on(base.hundred(Axis::Diag)).is_none()
}

/// [`carried_code`] の番号と値から、割合の基準で値が変わる長さに戻す。
pub(crate) const fn carried_length(code: u8, value: f64) -> Length {
    Length::new(
        value,
        match code {
            1 => Unit::Percent,
            2 => Unit::Sum,
            _ => Unit::Split,
        },
    )
}

/// 長さをユーザー単位に解く（`font`・`line` は文字の大きさと行の高さ）。解けなければ None。
pub(crate) fn resolve(l: Length, font: f64, line: f64, base: &Base, axis: Axis) -> Option<f64> {
    if l.relative() {
        return l.on(base.hundred(axis));
    }
    in_px(l, font, line, base).filter(|x| x.is_finite())
}

/// 割合でない長さを px に（有限とは限らない：数学の関数の途中の値にも使う）。
fn in_px(l: Length, font: f64, line: f64, base: &Base) -> Option<f64> {
    let vw = |p: f64, pick: u8| -> Option<f64> {
        let (w, h) = base.doc?;
        let r = match pick {
            0 => w,
            1 => h,
            2 => math::min(w, h),
            _ => math::max(w, h),
        };
        Some(p * r / 100.0)
    };
    let v = l.value;
    match l.unit {
        Unit::Em | Unit::Ic => Some(v * font),
        Unit::Ex | Unit::Ch => Some(v * font * 0.5),
        Unit::Cap => Some(v * font * 0.7),
        Unit::Lh => Some(v * line),
        Unit::Rlh => Some(v * base.root_line),
        Unit::Rem => Some(v * base.root_font),
        Unit::Percent | Unit::Sum | Unit::Split => None,
        Unit::Vw | Unit::Vi => vw(v, 0),
        Unit::Vh | Unit::Vb => vw(v, 1),
        Unit::Vmin => vw(v, 2),
        Unit::Vmax => vw(v, 3),
        _ => l.absolute_px(),
    }
}

/// 数学の関数の中の長さを解く、要素の文脈（文字の大きさ・行の高さ・書字の向きと、要素の外から来るもの）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Metric<'a> {
    pub(crate) font: f64,
    pub(crate) line: f64,
    pub(crate) vertical: u8,
    pub(crate) base: &'a Base,
}

impl Metric<'_> {
    pub(crate) fn unit_px(&self, v: f64, unit: Unit) -> Option<f64> {
        in_px(upright(Length::new(v, unit), self.vertical), self.font, self.line, self.base)
    }
}

/// `vi`・`vb` を、要素の書字の向き（[`Computed::vertical`]）で `vw`・`vh` に読み替える：縦書きの要素では `vi` が高さ、`vb` が幅の
/// 割合（要素自身の `writing-mode` で決まる。Chrome と同じ）。長さを解く前に通す。
pub(crate) fn upright(l: Length, vertical: u8) -> Length {
    let unit = match l.unit {
        Unit::Vi if vertical != 0 => Unit::Vh,
        Unit::Vb if vertical != 0 => Unit::Vw,
        x => x,
    };
    Length::new(l.value, unit)
}

/// 要素の計算した値を求める（`specs` は要素の指定の値。プロパティの番号の順）。
pub(crate) fn compute(
    parent: &Computed,
    specs: &[Specified],
    ids: &PropIds,
    bufs: &Bufs<'_>,
    base: &Base,
    budget: &Budget<'_>,
) -> Result<Computed, Error> {
    let budget = budget_ref(budget);
    // 受け継ぐものは親から、受け継がないものは初期の値から（[`Computed::initial`] と同じ値。積み上げの枠を小さくするため
    // 初期の値の全体は作らない）
    let mut c = Computed {
        opacity: 1.0,
        display_none: 0,
        transform: Transform::IDENTITY,
        transform_raw: Transform::IDENTITY,
        raw_coef: [0.0; 4],
        origin_x: 0.0,
        origin_y: 0.0,
        origin_spec: [0.0; 4],
        origin_known: 1,
        raw_known: 1,
        raw_pct: 0,
        transform_known: 1,
        transform_some: 0,
        box_vb: 1,
        line: LineStyle { non_scaling: 0, ..parent.line },
        geo: Geo::INITIAL,
        fx: 0,
        blend: BLEND_NORMAL,
        raw_3d: 0,
        indiv_set: 0,
        indiv_known: 1,
        raw3: RAW3_2D,
        origin_z: 0.0,
        indiv: [0.0; 10],
        indiv_pct: [0.0; 2],
        mask_mode: MASK_MODE_MATCH,
        clip_url: CPaint::NONE,
        mask_url: CPaint::NONE,
        clip_shape: CDecl::NONE,
        filter: CDecl::NONE,
        fe: FeColors::INITIAL,
        ..*parent
    };
    let mut p = Picked::default();
    pick(&mut p, specs, ids, budget)?;
    c.vertical = writing(parent, &mut p, ids, bufs, budget)?;
    let p = p;
    // 全体の言葉：Some(true) は親の値、Some(false) は初期の値、None は値を読む
    let wide = |s: &Specified| -> Option<bool> {
        let inherited = prop(s.prop).is_some_and(|p| p.inherited);
        match s.wide {
            WIDE_NONE => None,
            WIDE_INHERIT => Some(true),
            WIDE_INITIAL => Some(false),
            // revert は既定の規則のあるプロパティだけに残る（それぞれの所で扱う。ほかは unset と同じ）
            WIDE_UNSET | crate::style::cascade::WIDE_REVERT => Some(inherited),
            _ => None,
        }
    };
    // 文字の大きさと行の高さ（ほかの長さが使うので先に）
    if let Some(s) = p.font_size.as_ref() {
        budget.spend(cost::OP_STEP)?;
        c.font_size = match wide(s) {
            Some(true) => parent.font_size,
            Some(false) => base.default_font,
            None => {
                let size = font_size(s, parent, c.vertical, bufs, base, budget)?.unwrap_or(parent.font_size);
                if size > MAX_FONT_SIZE { MAX_FONT_SIZE } else { size }
            }
        };
    }
    if let Some(s) = p.line_height.as_ref() {
        budget.spend(cost::OP_STEP)?;
        match wide(s) {
            Some(true) => {
                c.lh_number = parent.lh_number;
                c.lh_factor = parent.lh_factor;
                c.line_height = parent.line_height;
            }
            Some(false) => {
                c.lh_number = 1;
                c.lh_factor = NORMAL_LINE;
            }
            None => {
                if let Some((num, v)) = line_height(s, (c.font_size, c.vertical), parent, bufs, base, budget)? {
                    c.lh_number = u8::from(num);
                    if num {
                        c.lh_factor = v;
                    } else {
                        c.line_height = v;
                    }
                }
            }
        }
    }
    if c.lh_number != 0 {
        // 数の行の高さは文字の大きさに掛ける（あふれたら親の行の高さのまま）
        let lh = c.lh_factor * c.font_size;
        if lh.is_finite() {
            c.line_height = lh;
        } else {
            c.lh_number = 0;
            c.line_height = parent.line_height;
        }
    }
    let font = c.font_size;
    let line = c.line_height;
    let metric = Metric { font, line, vertical: c.vertical, base };
    let px = |v, unit| metric.unit_px(v, unit);
    let math_at = MathAt { px: &px, basis: None, numbers: false };
    let lit = parent.fe.current & FE_LIT;
    let mut clear = parent.fe.current & FE_COLOR_CLEAR;
    if let Some(s) = p.color.as_ref() {
        budget.spend(cost::OP_STEP)?;
        c.color = match wide(s) {
            Some(true) => parent.color,
            Some(false) => {
                clear = 0;
                Color::BLACK
            }
            None => {
                let mut v = Values::new(bufs.of(s.src), s.value, budget);
                match v.color()? {
                    Some(ColorValue::Color(x)) => {
                        let gone = lit != 0 && clear_alpha(&x, v.comma_rgb, s, bufs, budget)?;
                        clear = if gone { FE_COLOR_CLEAR } else { 0 };
                        x
                    }
                    // color の currentColor は inherit
                    _ => parent.color,
                }
            }
        };
    }
    c.fe.current |= clear | lit;
    for (sp, is_fill) in [(p.fill, true), (p.stroke, false)] {
        let Some(s) = sp.as_ref() else { continue };
        budget.spend(cost::OP_STEP)?;
        let init = if is_fill { CPaint::BLACK } else { CPaint::NONE };
        let from_parent = if is_fill { parent.fill } else { parent.stroke };
        let p = match wide(s) {
            Some(true) => from_parent,
            Some(false) => init,
            None => match Values::new(bufs.of(s.src), s.value, budget).paint()? {
                Some(p) => CPaint::of(p, s.src),
                None => from_parent,
            },
        };
        if is_fill {
            c.fill = p;
        } else {
            c.stroke = p;
        }
    }
    marker_urls(&mut c.markers, &parent.markers, &p.markers, bufs, &wide, budget)?;
    for (sp, which) in [(p.fill_opacity, 0u8), (p.stroke_opacity, 1), (p.opacity, 2)] {
        let Some(s) = sp.as_ref() else { continue };
        budget.spend(cost::OP_STEP)?;
        let from_parent = match which {
            0 => parent.fill_opacity,
            1 => parent.stroke_opacity,
            _ => parent.opacity,
        };
        let v = match wide(s) {
            Some(true) => Some(from_parent),
            Some(false) => Some(1.0),
            None => opacity(s, bufs, math_at, budget)?,
        };
        let Some(v) = v else { continue };
        match which {
            0 => c.fill_opacity = v,
            1 => c.stroke_opacity = v,
            _ => c.opacity = v,
        }
    }
    fe_colors(&mut c.fe, &parent.fe, &p, bufs, math_at, &wide, budget)?;
    // stroke-width：割合は計算した値で割合のまま受け継ぎ、この要素の表示の領域で解く（文書の 1 回目のレビュー）
    let used = |l: Length| {
        let v = resolve(l, font, line, base, Axis::Diag)?;
        Some(if l.unit == Unit::Sum || l.unit == Unit::Split { math::max(v, 0.0) } else { v })
    };
    let mut from_parent = true;
    if let Some(s) = p.stroke_width.as_ref() {
        budget.spend(cost::OP_STEP)?;
        match wide(s) {
            Some(true) => {}
            Some(false) => {
                from_parent = false;
                c.stroke_width = 1.0;
                c.sw_is_pct = 0;
            }
            None => {
                let unitless = unitless_of(s);
                let math_at = MathAt { basis: base.hundred(Axis::Diag), numbers: numbers_of(s), ..math_at };
                let mut v = Values::new(bufs.of(s.src), s.value, budget).with_math(math_at);
                let l = v.carried(unitless)?;
                match l
                    .and_then(|l| if matches!(l.unit, Unit::Sum | Unit::Split) { Some(l) } else { v.not_negative(l) })
                {
                    Some(l) if l.relative() => {
                        if let Some(v) = used(l) {
                            from_parent = false;
                            c.stroke_width = v;
                            c.sw_is_pct = carried_code(l.unit);
                            c.sw_pct = l.value;
                        }
                    }
                    Some(l) => {
                        if let Some(v) = resolve(upright(l, c.vertical), font, line, base, Axis::Diag) {
                            from_parent = false;
                            c.stroke_width = v;
                            c.sw_is_pct = 0;
                        }
                    }
                    None => {}
                }
            }
        }
    }
    if from_parent && parent.sw_is_pct != 0 {
        // 受け継いだ割合をこの要素の表示の領域で解き直す（解けなければ親の使った値）
        c.stroke_width = used(parent.carried_width()).unwrap_or(parent.stroke_width);
    }
    line_style(&mut c, parent, &p, bufs, (base, math_at), &wide, budget)?;
    geometry(&mut c, parent, &p, bufs, (base, math_at), &wide, budget)?;
    effects(&mut c, parent, &p, bufs, &wide, base.outermost, budget)?;
    if let Some(s) = p.visibility.as_ref() {
        budget.spend(cost::OP_STEP)?;
        c.visibility = match wide(s) {
            Some(true) => parent.visibility,
            Some(false) => VISIBLE,
            None => {
                let buf = bufs.of(s.src);
                let t = Values::new(buf, s.value, budget).next()?;
                let is = |w: &[u8]| t.kind == Tk::Ident && ident_is(buf, t.inner, t.escaped, w);
                if is(b"hidden") {
                    HIDDEN
                } else if is(b"collapse") {
                    COLLAPSE
                } else if is(b"visible") {
                    VISIBLE
                } else {
                    parent.visibility
                }
            }
        };
    }
    if let Some(s) = p.display.as_ref() {
        budget.spend(cost::OP_STEP)?;
        c.display_none = match wide(s) {
            Some(true) => parent.display_none,
            Some(false) => 0,
            None => u8::from(Values::new(bufs.of(s.src), s.value, budget).eat_ident(b"none")?),
        };
        // display: contents は要素の箱（変形・位置・効果）を捨てて子を描く（CSS Display 3 §2.8。たどる段が g・use・入れ子の
        // svg で箱を作らず、ほかの要素は none と同じにする。ADR-114 (8)）。計算した値は contents のまま受け継ぐ（`inherit`）
        let contents = match wide(s) {
            Some(true) => parent.fx & FX_CONTENTS != 0,
            Some(false) => false,
            None => Values::new(bufs.of(s.src), s.value, budget).eat_ident(b"contents")?,
        };
        if contents {
            c.fx |= FX_CONTENTS;
        }
    }
    transform(&mut c, parent, &p, bufs, base, budget)?;
    Ok(c)
}

/// 書字の向き（受け継ぐ）を求める。論理の大きさを書いた縦書きの要素では、幅と高さの宣言を縦書きの組の勝ちに替える（幅は
/// `block-size`、高さは `inline-size` と組む。ADR-115 (4)）。
#[inline(never)]
fn writing(
    parent: &Computed,
    p: &mut Picked,
    ids: &PropIds,
    bufs: &Bufs<'_>,
    budget: &Budget<'_>,
) -> Result<u8, Error> {
    let vertical = match p.writing_mode.as_ref() {
        None => parent.vertical,
        Some(s) => {
            budget.spend(cost::OP_STEP)?;
            match s.wide {
                WIDE_NONE => vertical_mode(bufs.of(s.src), s.value, budget)?,
                WIDE_INITIAL => 0,
                _ => parent.vertical,
            }
        }
    };
    if p.logical && vertical != 0 {
        for (g, from) in [G_WIDTH, G_HEIGHT].into_iter().zip(p.vertical_size) {
            let Some(&Some(id)) = ids.geo.get(g) else { continue };
            if let Some(x) = p.geo.get_mut(g) {
                *x = from.map(|s| Specified { prop: id, pad: [0; 3], ..s });
            }
        }
    }
    Ok(vertical)
}

/// 単位のない長さを受ける宣言か（プレゼンテーション属性・SVG のプロパティ・`style` 属性の `font-size` など）。
pub(crate) fn unitless_of(s: &Specified) -> bool {
    prop(s.prop).is_some_and(|p| p.unitless_in(s.origin, s.expanded()))
}

/// 数学の関数の答えの単位のない数を、長さとして受ける宣言か（プレゼンテーション属性・SVG のプロパティ）。
pub(crate) fn numbers_of(s: &Specified) -> bool {
    s.origin == ORIGIN_ATTR || prop(s.prop).is_some_and(|p| p.unitless)
}

/// 数学の関数の答えの文字の大きさの上限（Chrome 159）。
const FONT_SIZE_COMPUTED_MAX: f64 = 10_000.0;

/// 文字の大きさの言葉の、既定の文字の大きさ（9〜16）ごとの大きさ（Chrome 159 の既定の大きさを替えて測った）。
const FONT_SIZES: [[f64; 8]; 8] = [
    [9.0, 9.0, 9.0, 9.0, 11.0, 14.0, 18.0, 27.0],
    [9.0, 9.0, 9.0, 10.0, 12.0, 15.0, 20.0, 30.0],
    [9.0, 9.0, 10.0, 11.0, 13.0, 17.0, 22.0, 33.0],
    [9.0, 9.0, 10.0, 12.0, 14.0, 18.0, 24.0, 36.0],
    [9.0, 10.0, 12.0, 13.0, 16.0, 20.0, 26.0, 39.0],
    [9.0, 10.0, 12.0, 14.0, 17.0, 21.0, 28.0, 42.0],
    [9.0, 10.0, 13.0, 15.0, 18.0, 23.0, 30.0, 45.0],
    [9.0, 10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0],
];

/// 文字の大きさの言葉の倍率（CSS Fonts 4 §2.5 の表。`medium` は既定の文字の大きさ）。既定が [`FONT_SIZES`] にないときに使う。
const FONT_SIZE_SCALE: &[(&[u8], f64)] = &[
    (b"xx-small", 3.0 / 5.0),
    (b"x-small", 3.0 / 4.0),
    (b"small", 8.0 / 9.0),
    (b"medium", 1.0),
    (b"large", 6.0 / 5.0),
    (b"x-large", 3.0 / 2.0),
    (b"xx-large", 2.0),
    (b"xxx-large", 3.0),
];

/// 書いた `font-size` の計算値の上限（px。版に入る定数。Chrome と同じ：超えた大きさはこの値になり、子は頭打ちのあとの値を受け継ぐ。変形と
/// `viewBox` の倍率は掛けない値で見る）。
const MAX_FONT_SIZE: f64 = 10_000.0;

/// `larger`・`smaller` の倍率（CSS Fonts 4 §2.5 が許す 1.2）。
const FONT_SIZE_STEP: f64 = 1.2;

fn font_size(
    s: &Specified,
    parent: &Computed,
    vertical: u8,
    bufs: &Bufs<'_>,
    base: &Base,
    budget: &Budget<'_>,
) -> Result<Option<f64>, Error> {
    let buf = bufs.of(s.src);
    let mut v = Values::new(buf, s.value, budget_ref(budget));
    let t = v.peek()?;
    if t.kind == Tk::Ident {
        let is = |w: &[u8]| ident_is(buf, t.inner, t.escaped, w);
        if is(b"larger") {
            return Ok(Some(parent.font_size * FONT_SIZE_STEP).filter(|x| x.is_finite()));
        }
        if is(b"smaller") {
            return Ok(Some(parent.font_size / FONT_SIZE_STEP).filter(|x| x.is_finite()));
        }
        // math は数式の外では親の大きさ
        if is(b"math") {
            return Ok(Some(parent.font_size));
        }
        // `-webkit-xxx-large` は `xxx-large` の別名（Chrome と同じ）
        let word = |w: &[u8]| is(w) || (w == b"xxx-large" && is(b"-webkit-xxx-large"));
        let Some(at) = FONT_SIZE_SCALE.iter().position(|(w, _)| word(w)) else { return Ok(None) };
        // 表の行は、`medium`（4 つ目）が既定の大きさのもの
        let row = FONT_SIZES.iter().find(|r| r[3] == base.default_font);
        let size = match row {
            Some(r) => r.get(at).copied(),
            None => FONT_SIZE_SCALE.get(at).map(|&(_, k)| k * base.default_font),
        };
        return Ok(size.filter(|x| x.is_finite()));
    }
    let unitless = unitless_of(s);
    // em・% などは親の文字の大きさと行の高さに対して
    let metric = Metric { font: parent.font_size, line: parent.line_height, vertical, base };
    let px = |v, unit| metric.unit_px(v, unit);
    let mut v = v.with_math(MathAt { px: &px, basis: Some(parent.font_size), numbers: numbers_of(s) });
    let Some(l) = v.length(unitless)?.and_then(|l| v.not_negative(l)) else { return Ok(None) };
    let out = match l.unit {
        Unit::Percent => Some(l.value * parent.font_size / 100.0),
        _ => resolve(upright(l, vertical), parent.font_size, parent.line_height, base, Axis::Diag),
    };
    // 有限でない大きさは書かなかったものとする（NaN・±∞ を値に入れない。文書の 3 回目のレビュー）。計算の答えの大きさは
    // 10,000 まで（Chrome と同じ）
    let out = out.map(|x| if v.is_computed() { math::min(x, FONT_SIZE_COMPUTED_MAX) } else { x });
    Ok(out.filter(|&x| x >= 0.0 && x.is_finite()))
}

/// `line-height`：（数か, 値）。数は子が受け継いで子の文字の大きさに掛ける。
fn line_height(
    s: &Specified,
    (font, vertical): (f64, u8),
    parent: &Computed,
    bufs: &Bufs<'_>,
    base: &Base,
    budget: &Budget<'_>,
) -> Result<Option<(bool, f64)>, Error> {
    // lh は親の行の高さ
    let metric = Metric { font, line: parent.line_height, vertical, base };
    let px = |v, unit| metric.unit_px(v, unit);
    let math_at = MathAt { px: &px, basis: Some(font), numbers: false };
    let mut v = Values::new(bufs.of(s.src), s.value, budget_ref(budget)).with_math(math_at);
    if v.eat_ident(b"normal")? {
        return Ok(Some((true, NORMAL_LINE)));
    }
    let l = match v.quantity()? {
        Some(Quantity::Number(n)) => return Ok(v.at_least(n, 0.0).map(|n| (true, n))),
        Some(Quantity::Length(l)) => l,
        _ => return Ok(None),
    };
    let Some(l) = v.not_negative(l) else { return Ok(None) };
    let out = match l.unit {
        Unit::Percent => Some(l.value * font / 100.0).filter(|x| x.is_finite()),
        // lh は親の行の高さ
        Unit::Lh => Some(l.value * parent.line_height).filter(|x| x.is_finite()),
        _ => resolve(upright(l, vertical), font, parent.line_height, base, Axis::Diag),
    };
    Ok(out.filter(|&x| x >= 0.0).map(|x| (false, x)))
}

/// 線と塗りの細部（[`LineStyle`]）を求める。
fn line_style(
    c: &mut Computed,
    parent: &Computed,
    p: &Picked,
    bufs: &Bufs<'_>,
    (base, math_at): (&Base, MathAt<'_>),
    wide: &dyn Fn(&Specified) -> Option<bool>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let init = LineStyle::INITIAL;
    let pl = parent.line;
    // 言葉の並びから番号（知らない言葉・壊れた値は None で親の値）
    let keyword = |s: &Specified, words: &[&[u8]]| -> Result<Option<u8>, Error> {
        let buf = bufs.of(s.src);
        let mut v = Values::new(buf, s.value, budget);
        let t = v.next()?;
        if t.kind != Tk::Ident || !v.at_end()? {
            return Ok(None);
        }
        Ok(words.iter().position(|w| ident_is(buf, t.inner, t.escaped, w)).and_then(|i| u8::try_from(i).ok()))
    };
    let mut kw = |sp: Option<Specified>,
                  words: &[&[u8]],
                  get: fn(&LineStyle) -> u8,
                  set: fn(&mut LineStyle, u8)|
     -> Result<(), Error> {
        let Some(s) = sp else { return Ok(()) };
        budget.spend(cost::OP_STEP)?;
        let v = match wide(&s) {
            Some(true) => get(&pl),
            Some(false) => get(&init),
            None => keyword(&s, words)?.unwrap_or(get(&pl)),
        };
        set(&mut c.line, v);
        Ok(())
    };
    kw(p.fill_rule, &[b"nonzero", b"evenodd"], |l| l.fill_rule, |l, v| l.fill_rule = v)?;
    kw(p.clip_rule, &[b"nonzero", b"evenodd"], |l| l.clip_rule, |l, v| l.clip_rule = v)?;
    kw(
        p.color_interpolation,
        &[b"auto", b"srgb", b"linearrgb"],
        |l| if l.interp_linear != 0 { 2 } else { 0 },
        |l, v| l.interp_linear = u8::from(v == 2),
    )?;
    kw(
        p.color_interpolation_filters,
        &[b"auto", b"srgb", b"linearrgb"],
        |l| if l.filters_linear != 0 { 2 } else { 0 },
        |l, v| l.filters_linear = u8::from(v == 2),
    )?;
    kw(p.linecap, &[b"butt", b"round", b"square"], |l| l.cap, |l, v| l.cap = v)?;
    kw(p.linejoin, &[b"miter", b"round", b"bevel"], |l| l.join, |l, v| l.join = v)?;
    // shape-rendering：crispEdges と optimizeSpeed は反エイリアスなし（ADR-91 (4)）
    kw(
        p.shape_rendering,
        &[b"auto", b"geometricPrecision", b"crispEdges", b"optimizeSpeed"],
        |l| l.crisp,
        |l, v| l.crisp = u8::from(v >= 2),
    )?;
    // image-rendering：pixelated と crisp-edges は最近傍（optimizeSpeed などは読む段で捨てた壊れた値。ADR-107・ADR-172）
    kw(
        p.image_rendering,
        &[b"auto", b"crisp-edges", b"pixelated", b"-webkit-optimize-contrast"],
        |l| l.pixelated,
        |l, v| l.pixelated = u8::from(v == 1 || v == 2),
    )?;
    if let Some(s) = p.vector_effect.as_ref() {
        budget.spend(cost::OP_STEP)?;
        c.line.non_scaling = match wide(s) {
            Some(true) => pl.non_scaling,
            Some(false) => 0,
            None => u8::from(keyword(s, &[b"none", b"non-scaling-stroke"])? == Some(1)),
        };
    }
    if let Some(s) = p.miterlimit.as_ref() {
        budget.spend(cost::OP_STEP)?;
        c.line.miter_limit = match wide(s) {
            Some(true) => pl.miter_limit,
            Some(false) => init.miter_limit,
            None => {
                let mut v = Values::new(bufs.of(s.src), s.value, budget).with_math(math_at);
                v.number()?.and_then(|n| v.at_least(n, 0.0)).unwrap_or(pl.miter_limit)
            }
        };
    }
    if let Some(s) = p.dasharray.as_ref() {
        budget.spend(cost::OP_STEP)?;
        match wide(s) {
            Some(true) => {
                c.line.dash = pl.dash;
                c.line.dash_src = pl.dash_src;
                c.line.dash_vertical = pl.dash_vertical;
            }
            Some(false) => c.line.dash_src = DASH_NONE,
            None => {
                // 値は読まずに宣言の場所だけを持つ（`none` も。木を作る段が宣言ごとに 1 度だけ読み、none と読めない値は
                // 実線にする。展開した要素ごとに字句を読まない：単位 3 のレビュー）
                c.line.dash = s.value;
                c.line.dash_src = s.src;
                c.line.dash_vertical = c.vertical;
            }
        }
    }
    if let Some(s) = p.dashoffset.as_ref() {
        budget.spend(cost::OP_STEP)?;
        c.line.dash_offset = match wide(s) {
            Some(true) => pl.dash_offset,
            Some(false) => init.dash_offset,
            None => {
                let unitless = unitless_of(s);
                let math_at = MathAt { basis: base.hundred(Axis::Diag), numbers: numbers_of(s), ..math_at };
                Values::new(bufs.of(s.src), s.value, budget)
                    .with_math(math_at)
                    .carried(unitless)?
                    .map_or(pl.dash_offset, |l| upright(l, c.vertical))
            }
        };
    }
    if let Some(s) = p.paint_order.as_ref() {
        budget.spend(cost::OP_STEP)?;
        (c.line.stroke_first, c.line.markers_at) = match wide(s) {
            Some(true) => (pl.stroke_first, pl.markers_at),
            Some(false) => (0, MARKERS_LAST),
            None => paint_order(s, bufs, budget)?.unwrap_or((pl.stroke_first, pl.markers_at)),
        };
    }
    Ok(())
}

/// `paint-order` の値の、線が塗りより先かと marker の位置（`normal` は塗り・線・marker。書いていない言葉は塗り・線・marker の順で
/// 後ろに足す。壊れた値は None）。
fn paint_order(s: &Specified, bufs: &Bufs<'_>, budget: &Budget<'_>) -> Result<Option<(u8, u8)>, Error> {
    let budget = budget_ref(budget);
    let buf = bufs.of(s.src);
    let mut v = Values::new(buf, s.value, budget);
    // 書いた順の言葉（0 塗り・1 線・2 marker）
    let mut order = [u8::MAX; 3];
    let mut n = 0usize;
    while !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        let t = v.next()?;
        if t.kind != Tk::Ident {
            return Ok(None);
        }
        let is = |w: &[u8]| ident_is(buf, t.inner, t.escaped, w);
        let word = if is(b"normal") {
            return Ok(Some((0, MARKERS_LAST)));
        } else if is(b"fill") {
            0u8
        } else if is(b"stroke") {
            1
        } else if is(b"markers") {
            2
        } else {
            return Ok(None);
        };
        // 同じ言葉の 2 度目は壊れた値（Chrome と同じ。C5 の照らし）
        if order.contains(&word) {
            return Ok(None);
        }
        if let Some(x) = order.get_mut(n) {
            *x = word;
        }
        n = n.saturating_add(1);
    }
    if n == 0 {
        return Ok(None);
    }
    // 書いていない言葉を塗り・線・marker の順で後ろに足す
    for w in 0u8..3 {
        if !order.contains(&w)
            && let Some(x) = order.iter_mut().find(|x| **x == u8::MAX)
        {
            *x = w;
        }
    }
    let pos = |w: u8| order.iter().position(|&x| x == w).unwrap_or(0);
    let stroke_first = u8::from(pos(1) < pos(0));
    let markers_at = match pos(2) {
        0 => MARKERS_FIRST,
        1 => MARKERS_BETWEEN,
        _ => MARKERS_LAST,
    };
    Ok(Some((stroke_first, markers_at)))
}

/// marker の url（受け継ぐ。inherit は親の値、initial は none。url ただ 1 つの値だけを使う。積み上げの枠を小さくするため分ける。C5）。
#[inline(never)]
fn marker_urls(
    out: &mut MarkerUrls,
    parent: &MarkerUrls,
    specs: &[Option<Specified>; 3],
    bufs: &Bufs<'_>,
    wide: &dyn Fn(&Specified) -> Option<bool>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    for (k, sp) in specs.iter().enumerate() {
        let Some(s) = sp.as_ref() else { continue };
        budget.spend(cost::OP_STEP)?;
        let url = match wide(s) {
            Some(true) => parent.set.get(k).copied().filter(|&x| x != 0).map(|_| {
                (
                    parent.href.get(k).copied().unwrap_or(Span { start: 0, end: 0 }),
                    parent.src.get(k).copied().unwrap_or(0),
                    parent.escaped.get(k).copied().unwrap_or(0),
                )
            }),
            Some(false) => None,
            None => {
                let buf = bufs.of(s.src);
                let mut v = Values::new(buf, s.value, budget);
                match v.paint()? {
                    Some(Paint::Url { href, escaped, fallback: Fallback::Unset }) if v.at_end()? => {
                        Some((href, s.src, u8::from(escaped)))
                    }
                    _ => None,
                }
            }
        };
        let (href, src, escaped, set) = match url {
            Some((h, s, e)) => (h, s, e, 1),
            None => (Span { start: 0, end: 0 }, 0, 0, 0),
        };
        if let Some(x) = out.href.get_mut(k) {
            *x = href;
        }
        if let Some(x) = out.src.get_mut(k) {
            *x = src;
        }
        if let Some(x) = out.escaped.get_mut(k) {
            *x = escaped;
        }
        if let Some(x) = out.set.get_mut(k) {
            *x = set;
        }
    }
    Ok(())
}

/// [`Geo::bad_attr`] の欄 `k` の印（width・height のほかは 0）。
fn bad_bit(k: usize) -> u8 {
    match k {
        G_WIDTH => BAD_WIDTH,
        G_HEIGHT => BAD_HEIGHT,
        _ => 0,
    }
}

/// 長さの属性の値を解いたもの（[`attr_px`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AttrPx {
    /// ユーザー単位（割合の基準か表示の領域が決まらず、解けなければ None）
    pub(crate) px: Option<f64>,
    /// 割合か、割合だけの計算か（[`Values::is_percentage`]）
    pub(crate) relative: bool,
    /// 解けない理由が、表示の領域の単位（vw など）か
    pub(crate) viewport: bool,
}

/// 長さの属性の値 `s` の `range` を、要素の文脈 `m` と向き `axis` で解く（単位のない数も、数になる数学の関数も受ける。書き方の
/// 壊れた値は None）。
pub(crate) fn attr_px(
    s: &[u8],
    range: Span,
    m: &Metric<'_>,
    axis: Axis,
    budget: &Budget<'_>,
) -> Result<Option<AttrPx>, Error> {
    let budget = budget_ref(budget);
    let px = |v, unit| m.unit_px(v, unit);
    let basis = m.base.hundred(axis);
    let mut v = Values::new(s, range, budget).with_math(MathAt { px: &px, basis, numbers: true });
    let math = v.next_is_math()?;
    if let Some(l) = v.length(true)? {
        let relative = l.unit == Unit::Percent || v.is_percentage();
        return Ok(v.at_end()?.then(|| {
            let l = upright(l, m.vertical);
            AttrPx { px: resolve(l, m.font, m.line, m.base, axis), relative, viewport: l.unit.viewport() }
        }));
    }
    if !math || (basis.is_some() && m.base.doc.is_some()) {
        return Ok(None);
    }
    // 大きさを中身で決める文書：書き方が壊れているのか、割合・vw の基準が決まらないだけかを分ける
    let seen = Cell::new(false);
    let any = |v: f64, unit: Unit| {
        seen.set(seen.get() || unit.viewport());
        Some(v)
    };
    let mut v = Values::new(s, range, budget).with_math(MathAt { px: &any, basis: Some(100.0), numbers: true });
    let ok = v.length(true)?.is_some() && v.at_end()?;
    Ok(ok.then(|| AttrPx { px: None, relative: v.is_percentage(), viewport: seen.get() }))
}

/// 属性の値が SVG の長さとして読めるか（単位のない数・単位つき・%。負でもよい：負は捨てて初期の値。`auto` などの言葉と壊れた
/// 値は読めない）。
fn attr_length_ok(buf: &[u8], value: Span, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let mut v = Values::new(buf, value, budget).with_math(MathAt::shape(true, true));
    Ok(v.length(true)?.is_some() && v.at_end()?)
}

/// 幾何のプロパティ（[`Geo`]）を求める。壊れた値・負の大きさと半径・解けない長さの宣言は初期の値（受け継がないので
/// 書かなかったのと同じ。SVG 2 §10.2・ADR-90 (3)）。
fn geometry(
    c: &mut Computed,
    parent: &Computed,
    p: &Picked,
    bufs: &Bufs<'_>,
    (base, math_at): (&Base, MathAt<'_>),
    wide: &dyn Fn(&Specified) -> Option<bool>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    let (font, line) = (c.font_size, c.line_height);
    for (k, sp) in p.geo.iter().enumerate() {
        let Some(s) = sp.as_ref() else { continue };
        budget.spend(cost::OP_STEP)?;
        match wide(s) {
            Some(true) => c.geo.copy_slot(&parent.geo, k),
            Some(false) => {}
            None => {
                let buf = bufs.of(s.src);
                let bit = 1u16.checked_shl(k as u32).unwrap_or(0);
                // 属性の width・height が長さとして読めなければ印を付ける（image は描かない。勝った宣言ごとに付け直す）
                let attr_size = s.origin == ORIGIN_ATTR && matches!(k, G_WIDTH | G_HEIGHT);
                c.geo.bad_attr &= !bad_bit(k);
                if attr_size && !attr_length_ok(buf, s.value, budget)? {
                    c.geo.bad_attr |= bad_bit(k);
                }
                let can_auto = matches!(k, G_WIDTH | G_HEIGHT | G_RX | G_RY);
                let axis = match k {
                    G_X | G_CX | G_WIDTH | G_RX => Axis::X,
                    G_R => Axis::Diag,
                    _ => Axis::Y,
                };
                let math_at = MathAt { basis: base.hundred(axis), numbers: numbers_of(s), ..math_at };
                let mut v = Values::new(buf, s.value, budget).with_math(math_at);
                let sizing = matches!(k, G_WIDTH | G_HEIGHT) && s.origin != ORIGIN_ATTR;
                if sizing && let Some((x, rel)) = crate::style::valid::calc_size(&mut v)? {
                    if v.at_end()? {
                        if let Some(d) = c.geo.v.get_mut(k) {
                            *d = math::max(x, 0.0);
                        }
                        c.geo.auto &= !bit;
                        c.geo.pct &= !bit;
                        c.geo.calc_pct |= if rel { calc_group(k) } else { 0 };
                    }
                    continue;
                }
                let mut auto = can_auto && v.eat_ident(b"auto")?;
                if !auto && sizing {
                    budget.spend(cost::OP_STEP)?;
                    auto = crate::style::valid::size_function(&mut v)?;
                }
                for w in crate::style::props::SIZE_KEYWORDS {
                    if auto || !sizing {
                        break;
                    }
                    budget.spend(cost::OP_STEP)?;
                    auto = v.eat_ident(w)?;
                }
                if auto {
                    if v.at_end()? {
                        c.geo.auto |= bit;
                    }
                    continue;
                }
                let unitless = unitless_of(s);
                let non_neg = matches!(k, G_WIDTH | G_HEIGHT | G_RX | G_RY | G_R);
                let l = v.length(unitless)?;
                let Some(l) = l.and_then(|l| if non_neg { v.not_negative(l) } else { Some(l) }) else { continue };
                if !v.at_end()? {
                    continue;
                }
                let val = if l.unit == Unit::Percent {
                    Some((l.value, true))
                } else {
                    resolve(upright(l, c.vertical), font, line, base, Axis::X).map(|x| (x, false))
                };
                let Some((x, is_pct)) = val else { continue };
                if let Some(d) = c.geo.v.get_mut(k) {
                    *d = x;
                }
                c.geo.auto &= !bit;
                if is_pct {
                    c.geo.pct |= bit;
                } else {
                    c.geo.pct &= !bit;
                    c.geo.calc_pct |= if v.is_relative() { calc_group(k) } else { 0 };
                }
            }
        }
    }
    if let Some(s) = p.d.as_ref() {
        budget.spend(cost::OP_STEP)?;
        match wide(s) {
            Some(true) => {
                c.geo.d = parent.geo.d;
                c.geo.d_src = parent.geo.d_src;
                c.geo.d_attr = parent.geo.d_attr;
            }
            Some(false) => c.geo.d_src = DASH_NONE,
            None => {
                // 値は読まずに宣言の場所だけを持つ（CSS の `none` は木を作る段が path() でないとして何も描かない）
                c.geo.d = s.value;
                c.geo.d_src = s.src;
                c.geo.d_attr = u8::from(s.origin == ORIGIN_ATTR);
            }
        }
    }
    Ok(())
}

/// 効果の印（[`FX_CLIP`]・[`FX_ISOLATE`] など）を求める。
#[allow(clippy::too_many_arguments, reason = "根かを足した")]
fn effects(
    c: &mut Computed,
    parent: &Computed,
    p: &Picked,
    bufs: &Bufs<'_>,
    wide: &dyn Fn(&Specified) -> Option<bool>,
    root: bool,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    // 値が none だけか
    let none_only = |s: &Specified| -> Result<bool, Error> {
        let buf = bufs.of(s.src);
        let mut v = Values::new(buf, s.value, budget);
        let t = v.next()?;
        Ok(t.kind == Tk::Ident && ident_is(buf, t.inner, t.escaped, b"none") && v.at_end()?)
    };
    // 値が none（か normal・auto）でも url だけでもないか
    let other = |s: &Specified, keep: &[u8]| -> Result<bool, Error> {
        let buf = bufs.of(s.src);
        let mut v = Values::new(buf, s.value, budget);
        let t = v.next()?;
        if t.kind == Tk::Ident && ident_is(buf, t.inner, t.escaped, keep) && v.at_end()? {
            return Ok(false);
        }
        if t.kind == Tk::Url && v.at_end()? {
            return Ok(false);
        }
        if t.kind == Tk::Function && ident_is(buf, t.inner, t.escaped, b"url") {
            let a = v.next()?;
            let b = v.next()?;
            if a.kind == Tk::Str && b.kind == Tk::RParen && v.at_end()? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    for (sp, bit, keep) in [
        (p.clip_path, FX_CLIP, b"none".as_slice()),
        (p.filter, FX_FILTER, b"none"),
        (p.mask_image, FX_MASK, b"none"),
        (p.blend, FX_BLEND, b"normal"),
        (p.isolation, FX_ISOLATE, b"auto"),
    ] {
        let Some(s) = sp.as_ref() else { continue };
        budget.spend(cost::OP_STEP)?;
        let on = match wide(s) {
            Some(true) => parent.fx & bit != 0,
            Some(false) => false,
            // 根の mask は CSS の箱の mask（url が mask の要素を指さなければ、Chrome は何も描かない）。none でなければ
            // まだ描かない（CSS の洗い出し。ADR-103）
            None if root && bit == FX_MASK => !none_only(s)?,
            None => other(s, keep)?,
        };
        if on {
            c.fx |= bit;
        }
        // clip-path の形の値の宣言の場所（受け継ぐなら親の場所）
        if bit == FX_CLIP {
            c.clip_shape = match wide(s) {
                Some(true) => parent.clip_shape,
                Some(false) => CDecl::NONE,
                None if on => CDecl {
                    span: s.value,
                    src: s.src,
                    set: 1,
                    origin: 0,
                    vertical: c.vertical,
                    inherited: 0,
                    from_use: 0,
                    links: 0,
                    pad: [0; 1],
                    font_size: c.font_size,
                    line_height: c.line_height,
                },
                None => CDecl::NONE,
            };
        }
        // filter の none でない値の宣言の場所（url だけの値も。受け継ぐなら親の場所。M4 の単位 C）
        if bit == FX_FILTER {
            c.filter = match wide(s) {
                Some(true) => CDecl { inherited: 1, ..parent.filter },
                Some(false) => CDecl::NONE,
                None if none_only(s)? => CDecl::NONE,
                None => CDecl {
                    span: s.value,
                    src: s.src,
                    set: 1,
                    origin: s.origin,
                    vertical: c.vertical,
                    inherited: 0,
                    from_use: 0,
                    links: 0,
                    pad: [0; 1],
                    font_size: c.font_size,
                    line_height: c.line_height,
                },
            };
        }
    }
    // clip-path・mask の url ただ 1 つの値（受け継がない。inherit は親の値。根の mask は CSS の箱の mask なので持たない）
    for (sp, is_clip) in [(p.clip_path, true), (p.mask_image, false)] {
        let Some(s) = sp.as_ref() else { continue };
        let url = match wide(s) {
            Some(true) => {
                if is_clip {
                    parent.clip_url
                } else {
                    parent.mask_url
                }
            }
            Some(false) => CPaint::NONE,
            None if root && !is_clip => CPaint::NONE,
            None => {
                let buf = bufs.of(s.src);
                let mut v = Values::new(buf, s.value, budget);
                match v.paint()? {
                    // mask の画像の url で data: のもの（と、escape のあるもの）は文書の中の mask の要素でない画像：まだ描かない
                    // （NotYet。M7。黙って mask なしにしない。C2b-B の 1 回目のレビュー。ADR-137）
                    Some(Paint::Url { href, escaped, .. })
                        if !is_clip && (escaped || crate::style::valid::starts_data(href.of(buf), budget)?) =>
                    {
                        c.fx |= FX_MASK;
                        CPaint::NONE
                    }
                    Some(Paint::Url { href, escaped, fallback: Fallback::Unset }) if v.at_end()? => {
                        CPaint::of(Paint::Url { href, escaped, fallback: Fallback::Unset }, s.src)
                    }
                    _ => CPaint::NONE,
                }
            }
        };
        if is_clip {
            c.clip_url = url;
        } else {
            c.mask_url = url;
        }
    }
    // mask-mode の頭の層の値（受け継がない。inherit は親の値。ADR-136）。確かめずに受けた mask のまとめから来た値（Chrome は
    // まとめごと捨てうる）は印を持ち、mask の要素を指す要素は木を作る段がまだ描かない（ADR-139・ADR-140）
    if let Some(s) = p.mask_mode.as_ref() {
        budget.spend(cost::OP_STEP)?;
        let unsure = if s.pad[0] & crate::style::cascade::MASK_MODE_UNSURE != 0 { MASK_MODE_UNSURE } else { 0 };
        c.mask_mode = match wide(s) {
            Some(true) => parent.mask_mode,
            Some(false) => MASK_MODE_MATCH | unsure,
            None => {
                let buf = bufs.of(s.src);
                let t = Values::new(buf, s.value, budget).next()?;
                let mode = if t.kind == Tk::Ident && ident_is(buf, t.inner, t.escaped, b"alpha") {
                    MASK_MODE_ALPHA
                } else if t.kind == Tk::Ident && ident_is(buf, t.inner, t.escaped, b"luminance") {
                    MASK_MODE_LUMINANCE
                } else {
                    MASK_MODE_MATCH
                };
                mode | unsure
            }
        };
    }
    // 混ぜ方の種類（受け継がない。inherit は親の値）
    if let Some(s) = p.blend.as_ref() {
        c.blend = match wide(s) {
            Some(true) => parent.blend,
            Some(false) => BLEND_NORMAL,
            None => blend_mode(bufs.of(s.src), s.value, budget)?,
        };
    }
    for (k, sp) in p.prefixed.iter().enumerate() {
        let Some(s) = sp.as_ref() else { continue };
        // `-webkit-clip-path` を書いた要素は（none でも）clip-path とカスケードの勝ち負けが分からないので、形を描かない（clip-path
        // の形は NotYet。Chrome は同じプロパティの別名にする。ADR-130）
        if k == 0 {
            c.clip_shape = CDecl::NONE;
            // url の clip-path も、勝ち負けが分からないので描かない（clip-path が none でなければ断る。C2b-A・C2c の 1 回目の
            // レビュー）
            if c.clip_url.kind == PAINT_URL {
                c.clip_url = CPaint::NONE;
                c.fx |= FX_CLIP;
            }
        }
        // `-webkit-mask-box-image` は根でだけ効く（Chrome と同じ。根でない要素では描くものを変えない。単位 B の 3 回目の
        // レビュー）
        if k >= 1 && !root {
            continue;
        }
        budget.spend(cost::OP_STEP)?;
        let bit = if k == 0 { FX_CLIP } else { FX_MASK };
        let on = match wide(s) {
            Some(true) => parent.fx & bit != 0,
            Some(false) => false,
            None => !none_only(s)?,
        };
        if on {
            c.fx |= bit;
        }
    }
    // content-visibility: hidden は入れ物の中身を描かない（受け継がない。Chrome と同じ。単位 3 の 5 回目のレビュー）
    if let Some(s) = p.content_visibility.as_ref() {
        budget.spend(cost::OP_STEP)?;
        let hidden = match wide(s) {
            Some(true) => parent.fx & FX_CV_HIDDEN != 0,
            Some(false) => false,
            None => Values::new(bufs.of(s.src), s.value, budget).eat_ident(b"hidden")?,
        };
        if hidden {
            c.fx |= FX_CV_HIDDEN;
        }
    }
    // offset-path・offset：none でなければ（offset は道があれば）まだ描かない（黙って変形なしで描かない。単位 3 の 4 回目の
    // レビュー。描くのは M7。ADR-113 (1)）。個別の変形（translate・rotate・scale。0〜2 番）は `transform` で掛ける
    for (k, sp) in p.css_transform.iter().enumerate().skip(3) {
        let Some(sp) = sp.as_ref() else { continue };
        budget.spend(cost::OP_STEP)?;
        let on = match wide(sp) {
            Some(true) => parent.fx & FX_CSS_TRANSFORM != 0,
            Some(false) => false,
            // offset は道の印（カスケードが宣言ごとに 1 度だけ求めたもの。値は読み直さない）
            None if k == 4 => sp.pad[0] & crate::style::cascade::OFFSET_PATH != 0,
            None => !none_only(sp)?,
        };
        if on {
            c.fx |= FX_CSS_TRANSFORM;
        }
    }
    Ok(())
}

/// 色 `c`（宣言 `s` の値。`comma`：昔の書き方の rgb()）の、0 でない α が、Chrome では 8 ビットの 0 になるか。Chrome 159 が α を
/// 8 ビットに置いて持つのは、昔の書き方の rgb()・rgba() と、属性に決まった形（[`plain_color`]）で書いた色だけで、ほかは小数の
/// まま持つ（出力から。共有のメモの m4-e2d-tools/w1.py・w3.py。M4 の単位 E2d）。
#[inline(never)]
fn clear_alpha(c: &Color, comma: bool, s: &Specified, bufs: &Bufs<'_>, budget: &Budget<'_>) -> Result<bool, Error> {
    // 決まった形の α は、小数を 7 桁で切ってから丸める（.0019607 は 0、.0019608 は 1/255）
    if !(c.a > 0.0 && c.a < 0.001_960_8) {
        return Ok(false);
    }
    if comma && c.a * 255.0 < 0.5 {
        return Ok(true);
    }
    let v = s.value.of(bufs.of(s.src));
    Ok(s.origin == ORIGIN_ATTR && plain_color(v, budget)?)
}

/// 決まった形の rgb()・hsl() か：関数の名前は小文字、`)` で終わり（すぐ前に空白がない）、数は数字と `.` と `-` だけ（指数・`+`・注釈・
/// `none` なし）で、成分は空白かコンマで分け、色の成分（hsl() の色相は除く）は `.` か `-.` で始めず、α は割合でない（`%` の数は、
/// rgb() なら 0 か 3、hsl() なら 2）。
fn plain_color(v: &[u8], budget: &Budget<'_>) -> Result<bool, Error> {
    let names: [&[u8]; 4] = [b"rgb(", b"rgba(", b"hsl(", b"hsla("];
    let hsl = v.starts_with(b"hsl");
    let Some(v) = names.iter().find_map(|&w| v.strip_prefix(w)).and_then(|v| v.strip_suffix(b")")) else {
        return Ok(false);
    };
    if v.last().is_some_and(u8::is_ascii_whitespace) {
        return Ok(false);
    }
    let gap = |b: u8| b.is_ascii_whitespace() || b == b',' || b == b'/';
    let mut meter = crate::xml::lex::ScanMeter::new(0, v.len());
    let (mut percents, mut parts, mut before) = (0u32, 0u32, b' ');
    for (k, &b) in v.iter().enumerate() {
        meter.pay(budget, k)?;
        let start = gap(before) && !gap(b);
        parts = parts.saturating_add(u32::from(start));
        let next = v.get(k.saturating_add(1)).copied().unwrap_or(b' ');
        let bare = start && parts <= 3 && !(hsl && parts == 1);
        let bad = match b {
            b'+' | b'*' | b'\\' => true,
            // 角の単位 turn の n だけはよい
            b'n' | b'N' => !matches!(before, b'r' | b'R'),
            b'e' | b'E' => before.is_ascii_digit() || before == b'.',
            b'-' => !start || (bare && next == b'.'),
            b'.' => bare,
            // α は割合でない
            b'%' => !gap(next) || parts > 3,
            _ => false,
        };
        if bad {
            return Ok(false);
        }
        percents = percents.saturating_add(u32::from(b == b'%'));
        before = b;
    }
    Ok(if hsl { percents == 2 } else { percents == 0 || percents == 3 })
}

/// filter のプリミティブの色（flood-color・lighting-color・flood-opacity。受け継がない：`inherit` は親の計算した値、全体の言葉の
/// ほかは初期の値。currentColor は印のまま。壊れた値はカスケードが捨てた。M4 の単位 B）。[`compute`] の積み上げの枠を
/// 小さくするため、中に入れない。
#[inline(never)]
fn fe_colors(
    fe: &mut FeColors,
    parent: &FeColors,
    p: &Picked,
    bufs: &Bufs<'_>,
    math_at: MathAt<'_>,
    wide: &dyn Fn(&Specified) -> Option<bool>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    for (sp, bit) in [(p.flood_color, FE_FLOOD_CURRENT), (p.lighting_color, FE_LIGHTING_CURRENT)] {
        let Some(s) = sp.as_ref() else { continue };
        budget.spend(cost::OP_STEP)?;
        let (color, current) = match wide(s) {
            Some(true) => {
                if bit == FE_FLOOD_CURRENT {
                    (parent.flood, parent.current & bit)
                } else {
                    (parent.lighting, parent.current & (bit | FE_LIGHTING_CLEAR))
                }
            }
            Some(false) => continue,
            None => {
                let mut v = Values::new(bufs.of(s.src), s.value, budget);
                match v.color()? {
                    Some(ColorValue::Color(x)) => {
                        let clear = bit == FE_LIGHTING_CURRENT
                            && parent.current & FE_LIT != 0
                            && clear_alpha(&x, v.comma_rgb, s, bufs, budget)?;
                        (x, if clear { FE_LIGHTING_CLEAR } else { 0 })
                    }
                    Some(ColorValue::CurrentColor) => (Color::BLACK, bit),
                    None => continue,
                }
            }
        };
        if bit == FE_FLOOD_CURRENT {
            fe.flood = color;
        } else {
            fe.lighting = color;
        }
        fe.current = (fe.current & !bit) | current;
    }
    if let Some(s) = p.flood_opacity.as_ref() {
        budget.spend(cost::OP_STEP)?;
        let v = match wide(s) {
            Some(true) => Some(parent.flood_opacity),
            Some(false) => None,
            None => opacity(s, bufs, math_at, budget)?,
        };
        if let Some(v) = v {
            fe.flood_opacity = v;
        }
    }
    Ok(())
}

/// 数か割合を 0〜1 に収める。
fn opacity(s: &Specified, bufs: &Bufs<'_>, math_at: MathAt<'_>, budget: &Budget<'_>) -> Result<Option<f64>, Error> {
    let v = Values::new(bufs.of(s.src), s.value, budget_ref(budget)).with_math(math_at).ratio()?;
    Ok(v.map(|v| math::clamp(v, 0.0, 1.0)))
}

/// 変形の平行移動の割合の係数：割合を 0・幅 1・高さ 1 で解いた行列の差から求める（割合が 0 の行列・係数・ほかの長さが解けたか。
/// 有限でなければ None）。
#[inline(never)]
fn percent_slopes(
    s: &[u8],
    range: Span,
    viewport: bool,
    at: &dyn Fn(Length, bool) -> Option<f64>,
    budget: &Budget<'_>,
) -> Result<Option<(Transform, [f64; 4], bool)>, Error> {
    let eval = |wx: f64, hy: f64| {
        let r = |l: Length, horizontal: bool| {
            if l.unit == Unit::Percent {
                return Some(l.value * if horizontal { wx } else { hy } / 100.0);
            }
            at(l, horizontal)
        };
        Ok(values::transform_css(s, range, viewport, &r, budget)?.map(|x| (x.t.m.flatten(), x.resolved)))
    };
    let (Some((m0, ok)), Some((mx, _)), Some((my, _))) = (eval(0.0, 0.0)?, eval(1.0, 0.0)?, eval(0.0, 1.0)?) else {
        return Ok(None);
    };
    let coef = [mx.e - m0.e, my.e - m0.e, mx.f - m0.f, my.f - m0.f];
    Ok((m0.finite() && coef.iter().all(|x| x.is_finite())).then_some((m0, coef, ok)))
}

/// `transform`・`transform-origin`・`transform-box` から要素の変形を求める。`transform: inherit` は親の計算した値（原点を
/// 掛ける前の行列と割合の平行移動の係数）を、`transform-origin: inherit` は親の計算した値（長さと割合）を受け継ぎ、割合は
/// この要素の参照の箱で解いてこの要素の原点を掛ける（ADR-87 (2)）。`transform-box: inherit` は親の箱（文書の 1 回目の
/// レビュー）。
fn transform(
    c: &mut Computed,
    parent: &Computed,
    p: &Picked,
    bufs: &Bufs<'_>,
    base: &Base,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let budget = budget_ref(budget);
    // 参照の箱（view-box のときだけここで解ける。ほかは図形なら木を作る段が外接矩形で解く。受け継がない）
    if let Some(b) = p.transform_box.as_ref() {
        budget.spend(cost::OP_STEP)?;
        c.box_vb = match b.wide {
            WIDE_INHERIT => parent.box_vb,
            WIDE_NONE => {
                let buf = bufs.of(b.src);
                let t = Values::new(buf, b.value, budget).next()?;
                let is = |w: &[u8]| t.kind == Tk::Ident && ident_is(buf, t.inner, t.escaped, w);
                if is(b"view-box") {
                    TBOX_VIEW
                } else if is(b"stroke-box") || is(b"border-box") {
                    TBOX_STROKE
                } else {
                    TBOX_FILL
                }
            }
            _ => TBOX_VIEW,
        };
    }
    let view_box = c.box_vb == TBOX_VIEW || base.outermost;
    let (font, vertical) = (c.font_size, c.vertical);
    let line = c.line_height;
    let metric = Metric { font, line, vertical, base };
    let unit_px = |v, unit| metric.unit_px(v, unit);
    let math_at = MathAt { px: &unit_px, basis: None, numbers: false };
    // 長さと割合を解く（割合は参照の箱が view-box のときだけ）
    let at = |l: Length, horizontal: bool| {
        if l.unit == Unit::Percent && !view_box {
            return None;
        }
        resolve(upright(l, vertical), font, line, base, if horizontal { Axis::X } else { Axis::Y })
    };
    // 変形の原点の計算した値（長さと割合。受け継がない。inherit は親の計算した値で、割合はこの要素の参照の箱で解く。
    // CSS Transforms 1・Chrome と同じ。文書の 6 回目のレビュー）。既定は UA の規則の 0 0、根の svg は 50% 50%（ADR-85 (1)）
    let initial_origin = if base.content_sized { [0.0; 4] } else { ORIGIN_CENTER };
    let mut og = if base.outermost { initial_origin } else { [0.0; 4] };
    // 長さと割合に分けられない式：ほかの参照の箱（inherit・transform-box）では使えないので、この要素で使う分だけ決まる
    let (mut og_known, mut og_whole) = (true, false);
    if let Some(o) = p.transform_origin.as_ref() {
        budget.spend(cost::OP_STEP)?;
        match o.wide {
            // 根の inherit は初期の値（ADR-87 (2)。中身で大きさを決める文書の根は 0 0。単位 3 の 5 回目のレビュー）
            WIDE_INHERIT if base.outermost => og = initial_origin,
            WIDE_INHERIT => {
                og = parent.origin_spec;
                og_known = parent.origin_known != 0;
                c.origin_z = parent.origin_z;
            }
            // revert は既定の規則（根でない要素の 0 0、根は初期の値）：書いていないときと同じ（ADR-116 (1)）
            crate::style::cascade::WIDE_REVERT => {}
            WIDE_NONE => match origin(o, bufs, (font, line, vertical), base, &at, budget)? {
                Some((v, z, whole)) => {
                    og = v;
                    c.origin_z = z;
                    og_whole = whole;
                }
                None => {
                    og = [0.0; 4];
                    og_known = false;
                }
            },
            // initial・unset は CSS の初期の値 50% 50%（SVG の要素の 0 0 は UA の規則の値で、initial はそれを上書きする。
            // Chrome と同じ。文書の 4 回目のレビュー）。大きさを中身で決める文書の根は 0 0（usvg と同じ）
            _ => og = initial_origin,
        }
    }
    // `-webkit-transform-origin-x` などの成分は値を合わせないので、書いてあれば原点を解けないとみなす（変形があれば断る。
    // M7 の CSS の互換。単位 B の 3 回目のレビュー）
    if p.origin_part {
        og_known = false;
    }
    c.origin_spec = og;
    c.origin_known = u8::from(og_known && !og_whole);
    // 使う点（割合は参照の箱で解く。view-box は最も近い表示の領域。解けなければ (0, 0) で、変形があれば「解けない」印）
    let (ox, oy, origin_known) = match place(og, base.viewport) {
        Some((x, y)) => (x, y, og_known),
        None => (0.0, 0.0, false),
    };
    c.origin_x = ox;
    c.origin_y = oy;
    // 個別の変形（translate・rotate・scale。CSS Transforms 2。transform の前に、translate → rotate → scale の順に掛ける。
    // inherit は親の値。ADR-113 (1)）
    let (mut ind_known, mut ind_whole) = (true, false);
    for k in 0..3usize {
        let Some(sp) = p.css_transform.get(k).and_then(|x| x.as_ref()) else { continue };
        budget.spend(cost::OP_STEP)?;
        let (bit, lo, hi) = match k {
            0 => (IND_TRANSLATE, 0usize, 3usize),
            1 => (IND_ROTATE, 3, 7),
            _ => (IND_SCALE, 7, 10),
        };
        let copy = |c: &mut Computed, from: &[f64]| {
            for (d, v) in c.indiv.iter_mut().skip(lo).take(hi.saturating_sub(lo)).zip(from) {
                *d = *v;
            }
        };
        match sp.wide {
            WIDE_INHERIT => {
                if parent.indiv_set & bit != 0 {
                    c.indiv_set |= bit;
                    copy(c, parent.indiv.get(lo..hi).unwrap_or(&[]));
                    if k == 0 {
                        c.indiv_pct = parent.indiv_pct;
                        if parent.indiv_known == 0 {
                            ind_known = false;
                        }
                    }
                }
            }
            WIDE_NONE => {
                let buf = bufs.of(sp.src);
                match k {
                    0 => {
                        // 割合は長さから外して持つ（使うときにこの要素の参照の箱で解く）
                        if let Some(Some(t)) = values::translate_prop(buf, sp.value, base.doc.is_some(), &at, budget)? {
                            c.indiv_set |= bit;
                            copy(c, &t.by);
                            c.indiv_pct = t.pct;
                            ind_known &= t.resolved;
                            ind_whole = t.whole;
                        }
                    }
                    1 => {
                        if let Some(Some(r)) = values::rotate_prop(buf, sp.value, math_at, budget)? {
                            c.indiv_set |= bit;
                            copy(c, &r);
                        }
                    }
                    _ => {
                        if let Some(Some(v)) = values::scale_prop(buf, sp.value, math_at, budget)? {
                            c.indiv_set |= bit;
                            copy(c, &v);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    c.indiv_known = u8::from(ind_known && !ind_whole);
    // 個別の変形の行列（translate × rotate × scale）
    let mut indiv = values::CssTransform::IDENTITY;
    let part = |lo: usize, hi: usize| -> [f64; 4] {
        let mut a = [0.0; 4];
        for (d, v) in a.iter_mut().zip(c.indiv.get(lo..hi).unwrap_or(&[])) {
            *d = *v;
        }
        a
    };
    let mul = |x: values::CssTransform, y: values::CssTransform| values::CssTransform {
        m: x.m.then(&y.m),
        is_3d: x.is_3d || y.is_3d,
    };
    if c.indiv_set & IND_TRANSLATE != 0 {
        let [mut x, mut y, z, _] = part(0, 3);
        // 割合はこの要素の参照の箱で解く（view-box でなければ、または表示の領域が決まらなければ解けない）
        let [px, py] = c.indiv_pct;
        if px != 0.0 || py != 0.0 {
            match base.viewport.filter(|_| view_box) {
                Some((w, h)) => {
                    x += px * w / 100.0;
                    y += py * h / 100.0;
                }
                None => ind_known = false,
            }
        }
        indiv = mul(indiv, values::translate_matrix([x, y, z]));
    }
    if c.indiv_set & IND_ROTATE != 0 {
        indiv = mul(indiv, values::rotate_matrix(part(3, 7)));
    }
    if c.indiv_set & IND_SCALE != 0 {
        let [x, y, z, _] = part(7, 10);
        indiv = mul(indiv, values::scale_matrix([x, y, z]));
    }
    // transform の計算した値：原点を掛ける前の行列と、割合の平行移動の係数
    let mut raw = (Transform::IDENTITY, [0.0; 4], true, false);
    let mut raw3 = (RAW3_2D, false);
    // 計算した値が none でないか（none・空の属性・初期の値は none。inherit は親の値）
    c.transform_some = match p.transform.as_ref() {
        None => 0,
        Some(s) => match s.wide {
            WIDE_INHERIT => parent.transform_some,
            WIDE_NONE => u8::from(!values::transform_none(bufs.of(s.src), s.value, s.origin == ORIGIN_ATTR, budget)?),
            _ => 0,
        },
    };
    let (m, mut known) = match p.transform.as_ref() {
        None => (values::CssTransform::IDENTITY, true),
        Some(s) => {
            budget.spend(cost::OP_STEP)?;
            match s.wide {
                WIDE_INHERIT => {
                    raw = (parent.transform_raw, parent.raw_coef, parent.raw_known != 0, parent.raw_pct != 0);
                    raw3 = (parent.raw3, parent.raw_3d != 0);
                    let (rm, coef, rk, pct) = raw;
                    let (t2, k) = match base.viewport {
                        _ if !pct => (rm, rk),
                        Some((w, h)) if view_box => {
                            let e = rm.e + coef[0] * w + coef[1] * h;
                            let f = rm.f + coef[2] * w + coef[3] * h;
                            (Transform { e, f, ..rm }, rk)
                        }
                        _ => (rm, false),
                    };
                    (unflatten(&t2, raw3.0, raw3.1), k)
                }
                WIDE_INITIAL | WIDE_UNSET => (values::CssTransform::IDENTITY, true),
                _ if s.origin == ORIGIN_ATTR => {
                    let m = values::transform_attr(bufs.of(s.src), s.value, budget)?.unwrap_or(Transform::IDENTITY);
                    raw.0 = m;
                    (values::CssTransform { m: Matrix4::from_2d(&m), is_3d: false }, true)
                }
                _ => {
                    let read = values::transform_css(bufs.of(s.src), s.value, base.doc.is_some(), &at, budget)?;
                    let (m, ok, saw_pct, whole) = match read {
                        Some(r) => (r.t, r.resolved, r.pct, r.whole),
                        None => (values::CssTransform::IDENTITY, true, false, false),
                    };
                    // 3 次元の関数の % は係数を持たないので、受け継ぐ子は解けないとみなす（子は自分の参照の箱で解き直す。単位 B の
                    // 2 回目のレビュー）。長さと割合に分けられない式も同じ
                    raw = (m.m.flatten(), [0.0; 4], ok && !whole && !(saw_pct && m.is_3d), false);
                    raw3 = (rest3(&m.m), m.is_3d);
                    // 割合の係数は 2 次元の行列のときだけ（3 次元の関数と割合を inherit で受け継ぐ子は解けない：上）
                    if saw_pct && !m.is_3d && !whole {
                        let (s, range) = (bufs.of(s.src), s.value);
                        raw = match percent_slopes(s, range, base.doc.is_some(), &at, budget)? {
                            Some((m0, coef, ok0)) => (m0, coef, ok0, true),
                            None => (Transform::IDENTITY, [0.0; 4], false, false),
                        };
                    }
                    (m, ok)
                }
            }
        }
    };
    let reset = |c: &mut Computed| {
        c.transform = Transform::IDENTITY;
        c.transform_raw = Transform::IDENTITY;
        c.raw_coef = [0.0; 4];
        c.raw_known = 0;
        c.raw_pct = 0;
        c.raw_3d = 0;
        c.raw3 = RAW3_2D;
        c.transform_known = 0;
    };
    if !m.m.finite() || !indiv.m.finite() {
        reset(c);
        return Ok(());
    }
    c.transform_raw = raw.0;
    c.raw_coef = raw.1;
    c.raw_known = u8::from(raw.2);
    c.raw_pct = u8::from(raw.3);
    c.raw3 = raw3.0;
    c.raw_3d = u8::from(raw3.1);
    if !ind_known {
        known = false;
    }
    let total = values::CssTransform { m: indiv.m.then(&m.m), is_3d: indiv.is_3d || m.is_3d };
    if total.m == Matrix4::IDENTITY {
        c.transform = Transform::IDENTITY;
        c.transform_known = u8::from(known);
        return Ok(());
    }
    if !view_box {
        known = false;
    }
    // 変形の原点
    if !origin_known {
        known = false;
    }
    let t = if total.is_3d {
        // 3 次元：原点の移動まで含めた 4 × 4 から 2 次元の 6 項を取る（Chrome と同じ。ADR-114 (8)）
        total.m.about(ox, oy, c.origin_z).flatten()
    } else {
        let to = Transform { e: ox, f: oy, ..Transform::IDENTITY };
        let back = Transform { e: -ox, f: -oy, ..Transform::IDENTITY };
        to.then(&total.m.flatten()).then(&back)
    };
    c.transform = if t.finite() { t } else { Transform::IDENTITY };
    c.transform_known = u8::from(known && t.finite());
    Ok(())
}

/// 要素の変形を Chrome の丸めで積む（[`crate::geom::Chain`]。照明の中身の箱の縁を画素まで合わせる。M4 の単位 E2d）：原点・translate・
/// rotate・scale・`transform`（`spec`：勝った宣言。なければ none）の順。参照の箱の幅と高さは `base.viewport`、変形の原点は `origin`。
/// `inherit` の `transform`・有限でない行列は None（呼び手が計算した行列を使う）。
pub(crate) fn chained_transform(
    c: &Computed,
    spec: Option<&Specified>,
    bufs: &Bufs<'_>,
    base: &Base,
    origin: (f64, f64),
    budget: &Budget<'_>,
) -> Result<Option<(Transform, bool)>, Error> {
    let budget = budget_ref(budget);
    let near = |v: f64| f64::from(v as f32);
    let mut chain = Chain::new(origin.0, origin.1, c.origin_z);
    let [tx, ty, tz, rx, ry, rz, ra, sx, sy, sz] = c.indiv;
    // 奥行きの成分（拡大の z は 1 でなければ）。2 次元の変形は変わらない
    let deep = (c.indiv_set & IND_TRANSLATE != 0 && tz != 0.0)
        || (c.indiv_set & IND_ROTATE != 0 && (rx != 0.0 || ry != 0.0))
        || (c.indiv_set & IND_SCALE != 0 && sz != 1.0);
    if deep {
        chain.raise();
    }
    if c.indiv_set & IND_TRANSLATE != 0 {
        let [px, py] = c.indiv_pct;
        let (w, h) = base.viewport.unwrap_or((0.0, 0.0));
        chain.translate(near(tx + px * w / 100.0), near(ty + py * h / 100.0), near(tz));
    }
    if c.indiv_set & IND_ROTATE != 0 {
        values::turn_chain(&mut chain, [rx, ry, rz], ra);
    }
    if c.indiv_set & IND_SCALE != 0 {
        chain.scale(near(sx), near(sy), near(sz));
    }
    match spec {
        None => {}
        Some(s) if s.wide == WIDE_INHERIT => return Ok(None),
        Some(s) if s.wide != WIDE_NONE => {}
        Some(s) if s.origin == ORIGIN_ATTR => {
            values::transform_attr_chain(bufs.of(s.src), s.value, &mut chain, budget)?;
        }
        Some(s) => {
            let res = |l: Length, horizontal: bool| {
                resolve(
                    upright(l, c.vertical),
                    c.font_size,
                    c.line_height,
                    base,
                    if horizontal { Axis::X } else { Axis::Y },
                )
            };
            let viewport = base.doc.is_some();
            values::transform_css_as(bufs.of(s.src), s.value, viewport, &res, Some(&mut chain), budget)?;
        }
    }
    let raised = chain.raised();
    Ok(chain.finish().map(|t| (t, raised)))
}

/// `mix-blend-mode` の言葉の並び（番号が [`BLEND_NORMAL`] などと `paint::blend` の式の番号。`props` の言葉の表と同じ順。
/// 試験が照らす）。
pub(crate) const BLEND_MODES: [&[u8]; 17] = [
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
    b"plus-lighter",
];

/// `mix-blend-mode` の言葉の番号（表の順。読めなければ normal：形は読む段が確かめた）。
fn blend_mode(buf: &[u8], value: Span, budget: &Budget<'_>) -> Result<u8, Error> {
    let mut v = Values::new(buf, value, budget);
    for (k, w) in BLEND_MODES.iter().enumerate() {
        if v.eat_ident(w)? {
            return Ok(k as u8);
        }
    }
    Ok(BLEND_NORMAL)
}

/// 縦書きの種類（[`Computed::vertical`]。横書きは 0）：vertical-*・sideways-rl・sideways-lr。
pub(crate) const VERTICAL: u8 = 1;
pub(crate) const SIDE_DOWN: u8 = 2;
pub(crate) const SIDE_UP: u8 = 3;

/// `writing-mode` の値の、縦書きの種類（SVG 1.1 の tb・tb-rl は vertical-rl と同じ）。
fn vertical_mode(buf: &[u8], value: Span, budget: &Budget<'_>) -> Result<u8, Error> {
    let mut v = Values::new(buf, value, budget);
    for (w, kind) in [
        (&b"vertical-rl"[..], VERTICAL),
        (b"vertical-lr", VERTICAL),
        (b"sideways-rl", SIDE_DOWN),
        (b"sideways-lr", SIDE_UP),
        (b"tb-rl", VERTICAL),
        (b"tb", VERTICAL),
    ] {
        if v.eat_ident(w)? {
            return Ok(kind);
        }
    }
    Ok(0)
}

/// `transform-box` の参照の箱の種類（[`Computed::box_vb`]）：fill-box と content-box（SVG の要素は fill-box）・view-box・stroke-box と
/// border-box（SVG の要素は stroke-box）。
pub(crate) const TBOX_FILL: u8 = 0;
pub(crate) const TBOX_VIEW: u8 = 1;
pub(crate) const TBOX_STROKE: u8 = 2;

/// 参照の箱 `b`（要素のユーザー座標系の外接矩形か線の箱）で、計算した値から要素の変形を作る（transform-box が view-box でない
/// 図形。transform-origin の長さと割合は箱の左上から、transform と translate の割合は箱の幅と高さで解く。CSS Transforms 1・
/// Chrome と同じ。C6）。長さが解けていない・有限でなければ None。
pub(crate) fn transform_in_box(c: &Computed, b: crate::geom::Rect) -> Option<Transform> {
    if c.raw_known == 0 || c.origin_known == 0 || c.indiv_known == 0 {
        return None;
    }
    let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
    if !(w.is_finite() && h.is_finite() && b.x0.is_finite() && b.y0.is_finite()) {
        return None;
    }
    let part = |lo: usize, hi: usize| -> [f64; 4] {
        let mut a = [0.0; 4];
        for (d, v) in a.iter_mut().zip(c.indiv.get(lo..hi).unwrap_or(&[])) {
            *d = *v;
        }
        a
    };
    let mul = |x: values::CssTransform, y: values::CssTransform| values::CssTransform {
        m: x.m.then(&y.m),
        is_3d: x.is_3d || y.is_3d,
    };
    let mut total = values::CssTransform::IDENTITY;
    if c.indiv_set & IND_TRANSLATE != 0 {
        let [x, y, z, _] = part(0, 3);
        let [px, py] = c.indiv_pct;
        total = mul(total, values::translate_matrix([x + px * w / 100.0, y + py * h / 100.0, z]));
    }
    if c.indiv_set & IND_ROTATE != 0 {
        total = mul(total, values::rotate_matrix(part(3, 7)));
    }
    if c.indiv_set & IND_SCALE != 0 {
        let [x, y, z, _] = part(7, 10);
        total = mul(total, values::scale_matrix([x, y, z]));
    }
    let mut raw = c.transform_raw;
    if c.raw_pct != 0 {
        raw.e += c.raw_coef[0] * w + c.raw_coef[1] * h;
        raw.f += c.raw_coef[2] * w + c.raw_coef[3] * h;
    }
    let total = mul(total, unflatten(&raw, c.raw3, c.raw_3d != 0));
    let [ax, px, ay, py] = c.origin_spec;
    let comp = |a: f64, p: f64, r: f64| if p == 0.0 { a } else { a + p * r / 100.0 };
    let (ox, oy, oz) = (b.x0 + comp(ax, px, w), b.y0 + comp(ay, py, h), c.origin_z);
    let t = if total.is_3d {
        total.m.about(ox, oy, oz).flatten()
    } else {
        let to = Transform { e: ox, f: oy, ..Transform::IDENTITY };
        let back = Transform { e: -ox, f: -oy, ..Transform::IDENTITY };
        to.then(&total.m.flatten()).then(&back)
    };
    t.finite().then_some(t)
}

/// 参照の箱を原点にある大きさ 0 の箱として、計算した値から要素の変形を作り直す（view-box でない参照の箱のグラデーション：
/// `transform-origin` の % と言葉は 0、長さと z は残る。`transform`・`translate` の % も 0。Chrome と同じ。ADR-146）。透視の項も
/// 4 × 4 のまま原点のまわりに掛ける。有限でなければ None。
pub(crate) fn transform_at_zero_box(c: &Computed) -> Option<Transform> {
    let part = |lo: usize, hi: usize| -> [f64; 4] {
        let mut a = [0.0; 4];
        for (d, v) in a.iter_mut().zip(c.indiv.get(lo..hi).unwrap_or(&[])) {
            *d = *v;
        }
        a
    };
    let mul = |x: values::CssTransform, y: values::CssTransform| values::CssTransform {
        m: x.m.then(&y.m),
        is_3d: x.is_3d || y.is_3d,
    };
    // 個別の変形（translate の % は除いた長さ：大きさ 0 の箱で 0）
    let mut total = values::CssTransform::IDENTITY;
    if c.indiv_set & IND_TRANSLATE != 0 {
        let [x, y, z, _] = part(0, 3);
        total = mul(total, values::translate_matrix([x, y, z]));
    }
    if c.indiv_set & IND_ROTATE != 0 {
        total = mul(total, values::rotate_matrix(part(3, 7)));
    }
    if c.indiv_set & IND_SCALE != 0 {
        let [x, y, z, _] = part(7, 10);
        total = mul(total, values::scale_matrix([x, y, z]));
    }
    // transform の計算した値（% の平行移動は 0 にした行列と 3 次元の成分）
    let total = mul(total, unflatten(&c.transform_raw, c.raw3, c.raw_3d != 0));
    let (ox, oy, oz) = (c.origin_spec[0], c.origin_spec[2], c.origin_z);
    let t = if total.is_3d {
        total.m.about(ox, oy, oz).flatten()
    } else {
        let to = Transform { e: ox, f: oy, ..Transform::IDENTITY };
        let back = Transform { e: -ox, f: -oy, ..Transform::IDENTITY };
        to.then(&total.m.flatten()).then(&back)
    };
    t.finite().then_some(t)
}

/// 4 × 4 の行列の、2 次元の 6 項の外の成分（m02・m12・m30・m31・m32・m33・m20・m21・m22・m23）。
fn rest3(m: &Matrix4) -> [f64; 10] {
    [
        m.at(0, 2),
        m.at(1, 2),
        m.at(3, 0),
        m.at(3, 1),
        m.at(3, 2),
        m.at(3, 3),
        m.at(2, 0),
        m.at(2, 1),
        m.at(2, 2),
        m.at(2, 3),
    ]
}

/// 2 次元の 6 項と [`rest3`] から 4 × 4 の行列を作り直す。
fn unflatten(t: &Transform, r: [f64; 10], is_3d: bool) -> values::CssTransform {
    if !is_3d {
        return values::CssTransform { m: Matrix4::from_2d(t), is_3d: false };
    }
    let [m02, m12, m30, m31, m32, m33, m20, m21, m22, m23] = r;
    values::CssTransform {
        m: Matrix4 { m: [[t.a, t.c, m02, t.e], [t.b, t.d, m12, t.f], [m20, m21, m22, m23], [m30, m31, m32, m33]] },
        is_3d: true,
    }
}

/// 原点の計算した値を参照の箱（幅・高さ）で解く（割合のない成分は箱が要らない）。有限でなければ None。
fn place(o: [f64; 4], viewport: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let [ax, px, ay, py] = o;
    let comp = |a: f64, p: f64, r: Option<f64>| -> Option<f64> {
        if p == 0.0 {
            return Some(a);
        }
        let v = p * r? / 100.0;
        Some(if a == 0.0 { v } else { a + v })
    };
    let x = comp(ax, px, viewport.map(|v| v.0))?;
    let y = comp(ay, py, viewport.map(|v| v.1))?;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

/// `transform-origin` の計算した値（[横の長さ, 横の割合, 縦の長さ, 縦の割合]。割合は参照の箱で解く）と z（3 つめの長さ。
/// 3 次元の変形だけが使う。ADR-114 (8)）と、長さと割合に分けられない式（この要素の基準で解いた px にする）があったか。`at` は長さか
/// 割合を解く口。形が壊れているか長さが解けなければ None。
fn origin(
    s: &Specified,
    bufs: &Bufs<'_>,
    (font, line, vertical): (f64, f64, u8),
    base: &Base,
    at: &dyn Fn(Length, bool) -> Option<f64>,
    budget: &Budget<'_>,
) -> Result<Option<([f64; 4], f64, bool)>, Error> {
    let metric = Metric { font, line, vertical, base };
    let px = |v, unit| metric.unit_px(v, unit);
    let math_at = MathAt { px: &px, basis: None, numbers: numbers_of(s) };
    let mut v = Values::new(bufs.of(s.src), s.value, budget_ref(budget)).with_math(math_at);
    let pct = |p: f64| Extent::One(Length::new(p, Unit::Percent));
    let unitless = s.origin == ORIGIN_ATTR;
    // 項：（向き：0 横の言葉・1 縦の言葉・2 center か長さ, 長さ）
    let mut items = [(2u8, pct(50.0)); 2];
    let mut n = 0usize;
    let mut z = 0.0;
    while n < 3 && !v.at_end()? {
        budget.spend(cost::OP_STEP)?;
        // 3 つめは z の長さ（割合と言葉は書けない。確かめは valid が済ませている）
        if n == 2 {
            v.percents_of(None);
            match v.length(unitless)? {
                Some(l) if l.unit != Unit::Percent => match at(l, true) {
                    Some(x) => z = x,
                    None => return Ok(None),
                },
                _ => return Ok(None),
            }
            n = n.saturating_add(1);
            continue;
        }
        let item = if v.eat_ident(b"left")? {
            (0, pct(0.0))
        } else if v.eat_ident(b"right")? {
            (0, pct(100.0))
        } else if v.eat_ident(b"top")? {
            (1, pct(0.0))
        } else if v.eat_ident(b"bottom")? {
            (1, pct(100.0))
        } else if v.eat_ident(b"center")? {
            (2, pct(50.0))
        } else {
            // 長さは 1 つ目が横、2 つ目が縦
            if v.next_is_math()? {
                v.percents_of(at(Length::new(100.0, Unit::Percent), n == 0));
            }
            match v.len_or_sum(unitless)? {
                Some(l) => (2, l),
                None => return Ok(None),
            }
        };
        if let Some(x) = items.get_mut(n) {
            *x = item;
        }
        n = n.saturating_add(1);
    }
    let [a, b] = items;
    let (x, y) = match n {
        0 => return Ok(None),
        // 1 つなら、もう片方は center
        1 if a.0 == 1 => (pct(50.0), a.1),
        1 => (a.1, pct(50.0)),
        // 縦の言葉が先か、横の言葉が後なら入れ替える
        _ if a.0 == 1 || b.0 == 0 => (b.1, a.1),
        _ => (a.1, b.1),
    };
    let split = |l: Extent, horizontal: bool| -> Option<(f64, f64)> {
        match l {
            Extent::One(l) if l.unit == Unit::Percent => Some((0.0, l.value)),
            Extent::One(l) => at(l, horizontal).map(|a| (a, 0.0)),
            Extent::Sum(a, p) => Some((a, p)),
            Extent::Whole(a) => a.map(|a| (a, 0.0)),
        }
    };
    let whole = [x, y].iter().any(|l| matches!(l, Extent::Whole(_)));
    Ok(split(x, true).zip(split(y, false)).map(|((ax, px), (ay, py))| ([ax, px, ay, py], z, whole)))
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
