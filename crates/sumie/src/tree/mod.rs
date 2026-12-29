//! 段 4：木（architecture.md §4.4）。描くパスの節の平らな並び（描く順）と、層に描く群の表（節の範囲。入れ子は範囲の
//! 入れ子。M3 の C1：不透明度・混ぜ方・隔て。ADR-117）。幾何は命令と座標の置き場に詰め、節は範囲で指す（use で展開した節は
//! 同じ範囲を指す）。何も借りない（`'static`・`Send + Sync`）。

pub(crate) mod build;
pub(crate) mod filter;
pub(crate) mod flat;
pub(crate) mod image;
pub(crate) mod marker;
pub(crate) mod paint;
pub(crate) mod pattern;
pub(crate) mod resources;
pub(crate) mod shape;
pub(crate) mod text;

use crate::doc::{PixelSize, Size};
use crate::error::Error;
use crate::geom::{PathRef, Rect, Transform};
use crate::mem::{Frozen, Plain};
use crate::report::Report;
use crate::style::computed::{Axis, Base, resolve, upright};
use crate::values::Length;

/// 節の印。
pub(crate) const HAS_FILL: u8 = 1;
pub(crate) const HAS_STROKE: u8 = 2;
/// 塗りの規則が偶奇
pub(crate) const EVEN_ODD: u8 = 4;
/// 線を先に描く（`paint-order: stroke`）
pub(crate) const STROKE_FIRST: u8 = 8;
/// 反エイリアスなし（`shape-rendering: crispEdges`・`optimizeSpeed`。ADR-91 (4)）
pub(crate) const CRISP: u8 = 16;
/// `vector-effect: non-scaling-stroke`（ADR-91 (3)）
pub(crate) const NON_SCALING: u8 = 32;
/// 破線の % の基準（表示の領域）がある
pub(crate) const HAS_VP: u8 = 64;
/// `pathLength="0"`（倍が無限：破線は実線。ADR-95 (2)）
pub(crate) const PATH_LENGTH_ZERO: u8 = 128;

/// 余りの欄（[`PathNode::pad`]）の印：破線の長さの `vi`・`vb` を縦書きの向きで解く。
pub(crate) const DASH_VERTICAL: u32 = 1;
/// 余りの欄の印：字形の並びを、画面の大きさでなく節の座標の大きさで組んだ（`text-rendering: geometricPrecision`）。計画が字の型の変形を
/// 丸めるときの、大きさの測り方が変わる（[`crate::plan::glyph::typed`]）。
pub(crate) const TEXT_EXACT: u32 = 2;

/// 端と継ぎ目の番号（`geom::stroke` の型に写す）。
pub(crate) const CAP_BUTT: u8 = 0;
pub(crate) const CAP_ROUND: u8 = 1;
pub(crate) const CAP_SQUARE: u8 = 2;
pub(crate) const JOIN_MITER: u8 = 0;
pub(crate) const JOIN_ROUND: u8 = 1;
pub(crate) const JOIN_BEVEL: u8 = 2;

/// 節の図形の種類（[`PathNode::shape`]）：角の丸みのない rect（Chrome は miter の継ぎ目の rect の線を Skia の枠の描き方で
/// 描き、細い線でも角を四角くする。ADR-103）。ほかの基本の図形（角の丸い rect・circle・ellipse）は [`SHAPE_ROUND`]、パスは 0。
pub(crate) const SHAPE_RECT: u8 = 1;
/// 角の丸い rect・circle・ellipse（線の箱を太さの半分だけ広げる図形。[`crate::plan`] の中身の箱が見る。ADR-246 (4)）。
pub(crate) const SHAPE_ROUND: u8 = 2;
/// 節の図形の種類（[`PathNode::shape`]）：字形の並び（中身は [`Tree::glyph_run`]。塗りの規則はいつも非ゼロで、marker は付かない。
/// M5 の単位 T）。
pub(crate) const SHAPE_GLYPHS: u8 = 3;

/// 描くパスの節。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PathNode {
    /// 節の座標から根のユーザー単位（倍率 1 の描く座標系）への変形
    pub(crate) transform: Transform,
    /// 幾何の外接矩形（根のユーザー単位。線の太さを含まない。描く木の節は厳密、型紙の写しは型紙の節の矩形を変形で写した緩い
    /// 矩形）
    pub(crate) bounds: Rect,
    /// 塗りと線の色（r・g・b は 0〜255、α は 0〜1。不透明度を掛けたもの。乗算しない）
    pub(crate) fill: [f64; 4],
    pub(crate) stroke: [f64; 4],
    /// 線の太さ（節の座標。0 より大きい）・miterlimit・破線の位相・pathLength（0 ならなし。[`SHAPE_GLYPHS`] の節では、破線の長さを割る数：
    /// [`Tree::dash_value`] が割る。位相は割ってある）
    pub(crate) stroke_width: f64,
    pub(crate) miter_limit: f64,
    pub(crate) dash_offset: f64,
    pub(crate) path_length: f64,
    /// 破線の長さを解く文脈（要素の文字の大きさ・行の高さ・最も近い表示の領域。破線は宣言ごとに解かない長さで持つ）
    pub(crate) font_size: f64,
    pub(crate) line_height: f64,
    pub(crate) viewport: [f64; 2],
    /// 置き場の範囲（始めと長さ）：命令・座標・破線。[`SHAPE_GLYPHS`] の節では、`verbs` は字形の項目、`coords` はかけらの範囲
    /// （[`text::TextParts`]。パスとして読まない：[`Tree::path`] は空を返す）。項目の数は輪郭の命令の数より少ないので、字形の輪郭を
    /// たどる手間を `verbs[1]` で見積もらない
    pub(crate) verbs: [u32; 2],
    pub(crate) coords: [u32; 2],
    pub(crate) dashes: [u32; 2],
    pub(crate) flags: u8,
    pub(crate) cap: u8,
    pub(crate) join: u8,
    /// 図形の種類（[`SHAPE_RECT`]・[`SHAPE_ROUND`]・[`SHAPE_GLYPHS`] か 0）
    pub(crate) shape: u8,
    /// 描く木なら 0、型紙 k の中なら k ＋ 1（[`Tree::templates`]。ADR-123）
    pub(crate) owner: u32,
    /// 塗りと線のグラデーション（[`Tree::paints`] の番号。単色なら [`NO_PAINT`]。グラデーションなら `fill`・`stroke` の α は
    /// 塗りの不透明度で、r・g・b は使わない。C3）。marker の中身の文脈の塗りは [`CTX_FILL`]・[`CTX_STROKE`]（C5）
    pub(crate) paints: [u32; 2],
    /// 付けた marker（[`Tree::marker_uses`] の番号。なければ [`NO_MARKS`]。型紙の写しも同じ番号を持つ。C5）
    pub(crate) marks: u32,
    /// 余りの欄に置く印（[`DASH_VERTICAL`]・[`TEXT_EXACT`]。ほかは 0）
    pub(crate) pad: u32,
    /// 文脈の塗り（[`CTX_FILL`]・[`CTX_STROKE`]）の自分の fill-opacity・stroke-opacity（`fill`・`stroke` は中身の color に
    /// これを掛けたもの：付けた要素の塗りが currentColor なら中身の color で描く。C5）
    pub(crate) ctx_opacity: [f64; 2],
}

/// marker を付けていない節（[`PathNode::marks`]）。
pub(crate) const NO_MARKS: u32 = u32::MAX;

/// marker の中身の文脈の塗りの印（[`PathNode::paints`]。計画が付けた要素の塗りに置き換える。C5）。
pub(crate) const CTX_FILL: u32 = u32::MAX - 4;
pub(crate) const CTX_STROKE: u32 = u32::MAX - 5;

/// marker の要素（型紙ごとに 1 つ。C5）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MarkerRec {
    /// 中身の座標系（viewBox の座標）→ 頂点の座標系（refX・refY が原点、markerUnits の倍率と向きの前）：translate(−vbt(ref)) · vbt
    pub(crate) content: Transform,
    /// orient が角度のときの角度（度。Chrome と同じに f32 に丸めた値）
    pub(crate) angle: f64,
    /// 中身の型紙（[`Tree::templates`] の番号）
    pub(crate) template: u32,
    /// marker の要素（XML の節。付ける要素の参照を引く）
    pub(crate) node: u32,
    /// [`ORIENT_ANGLE`]・[`ORIENT_AUTO`]・[`ORIENT_AUTO_REVERSE`]
    pub(crate) orient: u8,
    /// markerUnits が strokeWidth（既定）
    pub(crate) stroke_units: u8,
    /// 描く（markerWidth・markerHeight が正で viewBox が解ける）
    pub(crate) ok: u8,
    pub(crate) pad: [u8; 5],
}

impl Plain for MarkerRec {}

/// orient（[`MarkerRec::orient`]）：角度・auto・auto-start-reverse。
pub(crate) const ORIENT_ANGLE: u8 = 0;
pub(crate) const ORIENT_AUTO: u8 = 1;
pub(crate) const ORIENT_AUTO_REVERSE: u8 = 2;

/// 節に付けた marker（節ごとに 1 つ。C5）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MarkerUse {
    /// 文脈の塗りと線の色（乗算しない r・g・b は 0〜255、α は色の α。付けた要素の fill-opacity・stroke-opacity は掛けない：
    /// Chrome と同じ）
    pub(crate) ctx_fill: [f64; 4],
    pub(crate) ctx_stroke: [f64; 4],
    /// markerUnits が strokeWidth の倍率（付けた要素の stroke-width。線が none でも）
    pub(crate) stroke_width: f64,
    /// marker-start・marker-mid・marker-end（[`Tree::markers`] の番号。なければ NONE）
    pub(crate) markers: [u32; 3],
    /// 文脈の塗りと線の種類（[`CTX_NONE`]・[`CTX_COLOR`]・[`CTX_CURRENT`]・[`CTX_GRADIENT`]・[`CTX_PATTERN`]・
    /// [`CTX_OUTER_FILL`]・[`CTX_OUTER_STROKE`]）
    pub(crate) ctx_kind: [u8; 2],
    /// 描く位置（paint-order。`style::computed::MARKERS_*`）
    pub(crate) at: u8,
    pub(crate) pad: u8,
}

impl Plain for MarkerUse {}

/// 文脈の塗りの種類（[`MarkerUse::ctx_kind`]）：塗らない・色・付けた要素の currentColor（中身の color で描く）。
pub(crate) const CTX_NONE: u8 = 0;
pub(crate) const CTX_COLOR: u8 = 1;
pub(crate) const CTX_CURRENT: u8 = 2;
/// 付けた要素の塗りがグラデーション・pattern（文脈の要素の座標系と箱：まだ描かない。使われたら断る。ADR-142 (5)）
pub(crate) const CTX_GRADIENT: u8 = 3;
pub(crate) const CTX_PATTERN: u8 = 4;
/// marker の中身の付けた要素（入れ子の marker）の塗り・線が文脈の塗り：外の marker の文脈の塗り（[`CTX_OUTER_FILL`]）か線で解く
/// （計画が外の解いた記録で置き換える。Chrome と同じ。入れ子の marker の単位）
pub(crate) const CTX_OUTER_FILL: u8 = 5;
pub(crate) const CTX_OUTER_STROKE: u8 = 6;

impl Plain for PathNode {}

/// 単色の塗り（[`PathNode::paints`]）。
pub(crate) const NO_PAINT: u32 = u32::MAX;

/// 塗りの欄の「描く木から使われたら断る」の印（[`PathNode::paints`]。まだ描かない塗り：輪で取り除いた塗り・文脈の塗りの参照先・
/// linearRGB の mask の中身の参照先・href の鎖の輪・2 段の stop の受け継ぎ・決まらない変形。使われない pattern の中身（上書き
/// された鎖の元・代わりの色になる pattern）では断らない。ADR-150）。描く木と、そこから使われる pattern の型紙の表示の並びだけを
/// 木の終わりに見て断る（[`crate::error::Later`] の種類ごと）。
pub(crate) const LATER_PATTERN: u32 = u32::MAX - 1;
pub(crate) const LATER_GRADIENT: u32 = u32::MAX - 2;
pub(crate) const LATER_TRANSFORM_BOX: u32 = u32::MAX - 3;

/// 「使われたら断る」の印（印にできない種類は None）。
pub(crate) fn later_mark(l: crate::error::Later) -> Option<u32> {
    use crate::error::Later;
    match l {
        Later::Pattern => Some(LATER_PATTERN),
        Later::Gradient => Some(LATER_GRADIENT),
        Later::TransformBox => Some(LATER_TRANSFORM_BOX),
        _ => None,
    }
}

/// 型紙の「使われたら断る」の種類の符号（[`Template::later`]。表にない種類は None：その場で断る）。
pub(crate) fn later_code(l: crate::error::Later) -> Option<u8> {
    LATERS.iter().position(|&x| x == l).and_then(|i| u8::try_from(i).ok()).and_then(|i| i.checked_add(1))
}

/// [`later_code`] の符号の種類（0 か表の外は None）。
pub(crate) fn code_later(c: u8) -> Option<crate::error::Later> {
    LATERS.get(usize::from(c.checked_sub(1)?)).copied()
}

/// 型紙の印にできる種類の表（符号は位置 ＋ 1。木の中だけの番号で、外には出ない）。
const LATERS: [crate::error::Later; 22] = {
    use crate::error::Later::*;
    [
        Gradient,
        Pattern,
        Opacity,
        Clip,
        Mask,
        Blend,
        Marker,
        Viewport,
        Filter,
        TransformBox,
        CssTransform,
        BackgroundImage,
        Supports,
        DisplayContents,
        WritingMode,
        Text,
        TextPath,
        TextDecoration,
        Baseline,
        VerticalText,
        Direction,
        RegisteredProperty,
    ]
};

/// 塗りの欄の印の種類（印でなければ None）。
pub(crate) fn marked_later(p: u32) -> Option<crate::error::Later> {
    use crate::error::Later;
    match p {
        LATER_PATTERN => Some(Later::Pattern),
        LATER_GRADIENT => Some(Later::Gradient),
        LATER_TRANSFORM_BOX => Some(Later::TransformBox),
        _ => None,
    }
}

/// グラデーションの塗り（節ごとの塗りか線。グラデーションの座標は objectBoundingBox の箱と gradientTransform を掛ける前の座標。
/// ADR-142）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PaintRec {
    /// グラデーションの座標から節の座標への変形（objectBoundingBox の箱 × gradientTransform。逆にできる）
    pub(crate) to_node: Transform,
    /// 線形は x1・y1・x2・y2（残りは 0）、放射は cx・cy・r・fx・fy・fr
    pub(crate) geom: [f64; 6],
    /// stop の範囲（[`Tree::stops`] の始めと数。2 つ以上）
    pub(crate) stops: [u32; 2],
    /// [`GRAD_LINEAR`]・[`GRAD_RADIAL`]・[`GRAD_RADIAL_EDGE`]
    pub(crate) kind: u8,
    /// [`SPREAD_PAD`]・[`SPREAD_REFLECT`]・[`SPREAD_REPEAT`]
    pub(crate) spread: u8,
    /// linearRGB で補間する（`color-interpolation`。ADR-114 (2)）
    pub(crate) linear_rgb: u8,
    pub(crate) pad: [u8; 5],
    /// 塗りの不透明度（fill-opacity・stroke-opacity。計画が 8 ビットにし、節の α ÷ これを畳んだ群の不透明度として実数で
    /// 掛ける。Chrome と同じ。ADR-143）
    pub(crate) opacity: f64,
    /// pattern のタイルの幅・高さ（pattern の座標。[`GRAD_PATTERN`] だけ。ほかは 0）
    pub(crate) tile: [f64; 2],
}

impl Plain for PaintRec {}

/// グラデーションの種類（[`PaintRec::kind`]）：線形・放射（2 つの円）・同じ中心で fr = r の放射（円の内が最初の stop、外が
/// 最後の stop）。
pub(crate) const GRAD_LINEAR: u8 = 0;
pub(crate) const GRAD_RADIAL: u8 = 1;
pub(crate) const GRAD_RADIAL_EDGE: u8 = 2;
/// pattern（`to_node` はタイルの座標（原点はタイルの左上）→ 節の座標、`geom` は中身 → タイルの座標の変形の 6 項、`stops[0]` は
/// 中身の型紙の番号、`tile` はタイルの幅・高さ。C4）
pub(crate) const GRAD_PATTERN: u8 = 3;
/// 画像（`to_node` は写す部分の画素の座標（原点は写す部分の左上、1 画素が 1）→ 節の座標（f32 の値）、`stops[0]` は画像の番号（[`Tree::images`]）、
/// `geom` の頭の 4 つは写す部分（画像の画素の整数の矩形 x・y・幅・高さ。slice の見える部分）、5 つ目は写す元の矩形（丸める前の
/// f32）が画像の全体でなければ 1（slice が画像を切る。要素を指す feImage の層の中の写し方を分ける：`plan::image::tile_path`）、
/// `tile` は画像の幅・高さ、`spread` は
/// [`IMAGE_SMOOTH`]・[`IMAGE_PIXELATED`]。C7。ADR-172）
pub(crate) const GRAD_IMAGE: u8 = 4;
/// 画像の写し方（[`PaintRec::spread`]）：1/16 の重みの双線形と段（mipmap）・段を使わない最近傍。
pub(crate) const IMAGE_SMOOTH: u8 = 0;
pub(crate) const IMAGE_PIXELATED: u8 = 1;
/// spreadMethod（[`PaintRec::spread`]）。
pub(crate) const SPREAD_PAD: u8 = 0;
pub(crate) const SPREAD_REFLECT: u8 = 1;
pub(crate) const SPREAD_REPEAT: u8 = 2;

/// グラデーションの stop（offset は 0〜1 で前より小さくない。色は乗算しない r・g・b（0〜255）と α（0〜1。stop-opacity を
/// 掛けたもの））。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StopRec {
    pub(crate) offset: f64,
    pub(crate) color: [f64; 4],
}

impl Plain for StopRec {}

/// 層に描いて重ねる群（節の範囲 `first..end` を層に描き、不透明度と混ぜ方で下の層に重ねる。隔てた群。ADR-114）。表は
/// 範囲の始まりの順で、同じ始まりは外の群が先（入れ子は範囲の入れ子）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Group {
    pub(crate) first: u32,
    pub(crate) end: u32,
    /// 不透明度（0〜1。描く段は四捨五入して 8 ビットにする）
    pub(crate) opacity: f64,
    /// 群の中身の座標系（群の要素が子に掛ける根からの変形。svg・use の中の symbol は表示の領域の変形を含む。
    /// `WalkItem::ctm_children`）。α への畳み込みが中の節と比べる（ADR-120 (2)）
    pub(crate) transform: Transform,
    /// 掛ける clip と mask（[`Tree::effects`] の番号。なければ NONE。ADR-123）
    pub(crate) clip: u32,
    pub(crate) mask: u32,
    /// 混ぜ方（`style::computed::BLEND_NORMAL` など）
    pub(crate) blend: u8,
    /// isolation: isolate（木を作る段が、不透明度 1・混ぜ方なしで中に隔てられない混ぜ方のない群は 0 に下ろす）。
    /// 不透明度 1・混ぜ方なし・隔てなしの群は層にしない（計画が飛ばす）
    pub(crate) isolate: u8,
    /// clip・mask がなければ不透明度を α に畳める形（節 1 つ・塗りか線の片方など）。平らにする段が、和の型の clip だけなら
    /// 畳む（Chrome と同じ。ADR-124）。[`FOLD_SECOND`] は pattern の中身と feImage の参照先の中身の 2 度目の畳み（ADR-210 (3)(c)）
    pub(crate) fold: u8,
    /// 部分木に様式で混ぜ方の要素がある（clip-path・mask の群の効果が引けなければ、隔ての群にする：Chrome は none でない
    /// clip-path・mask の要素を隔てる。ADR-125）
    pub(crate) sblend: u8,
    /// 描く木なら 0、型紙 k の中なら k ＋ 1（[`Tree::templates`]）
    pub(crate) owner: u32,
    /// 掛ける filter の並び（[`Tree::effects`] の始めと数。種類は [`TEMPLATE_FILTER`]。中身に先に順に掛け、そのあと clip・mask・
    /// 不透明度。なければ数が 0。M4 の単位 C）
    pub(crate) filters: [u32; 2],
}

/// [`Group::fold`]：filter のない群の、絵の文脈（pattern の中身と feImage の参照先の中身）の 2 度目の畳み。中のただ 1 つの
/// 層（効く filter の残らない不透明度 1 の filter の群）を外したあとに、α を 8 ビットで掛ける（[`fold_alpha8`]。塗りを解いて
/// から：平らにする段）。
pub(crate) const FOLD_SECOND: u8 = 2;

impl Group {
    /// 層に描くか。
    pub(crate) fn layered(&self) -> bool {
        self.opacity < 1.0
            || self.blend != crate::style::computed::BLEND_NORMAL
            || self.isolate != 0
            || self.clip != crate::xml::NONE
            || self.mask != crate::xml::NONE
            || self.filters[1] > 0
    }
}

/// 塗りの不透明度の 8 ビット：計画がグラデーション・pattern の塗りに使う値（`plan::opacity8`。`round(255 o)` を 0〜255 に
/// 切り詰める。数でない値は 0）と同じ。木の段は塗りの段（上の層）を呼べないので、同じ式をここに置く（試験が値の等しさを見る）。
pub(crate) fn paint_alpha8(o: f64) -> u32 {
    if o.is_nan() || o <= 0.0 {
        return 0;
    }
    if o >= 1.0 {
        return 255;
    }
    // 0 < o < 1：丸めた値は 0〜255
    let v = (o * 255.0).round();
    if v >= 255.0 {
        255
    } else if v >= 1.0 {
        v as u32
    } else {
        0
    }
}

/// pattern の中身と feImage の参照先の中身の「層・描く命令 1 つ・層を下ろす」の並びの 2 度目の畳み（ADR-210 (3)(c)）：描く
/// 命令の α と層の不透明度をそれぞれ 8 ビットに丸め（単精度で 255 倍して四捨五入。半分は上へ：.7 → 179、.5 → 128、.3 → 77）、
/// 積を 255 で割って丸めた 8 ビットの値を α にする。Chrome 158 の絵から：効く filter の残らない不透明度 .7・.5・.3 の filter の
/// 群は α 179/255・128/255・77/255 の描く命令と、不透明度 .8 の群の中の α に畳んだ .6・.7 の群（と .5 の中の .5）は
/// 122/255・143/255・64/255 と、画素まで同じ（1 度目の畳みは浮動小数のまま掛ける：描く木と同じ）。返すのは 8 ビットの値
/// （0〜255）。
pub(crate) fn fold_alpha8(draw: f64, layer: f64) -> u32 {
    let q = |a: f64| -> u32 {
        // 単精度の積（.7 は 178.5 になり 179 に丸まる：Chrome の値は単精度。倍精度の積でも同じ値になる）
        let v = (a as f32) * 255.0 + 0.5;
        if v >= 255.0 {
            255
        } else if v >= 1.0 {
            // 1 以上 255 未満：切り捨ては 1〜254
            v as u32
        } else {
            0
        }
    };
    // 積は 255 × 255 まで（あふれない）。a・b／255 は半分ちょうどにならないので、127 を足して割れば四捨五入
    q(draw).saturating_mul(q(layer)).saturating_add(127) / 255
}

/// 型紙の種類（[`Template::kind`]・[`Effect::kind`]）。
pub(crate) const TEMPLATE_CLIP: u8 = 1;
pub(crate) const TEMPLATE_MASK: u8 = 2;
/// CSS の基本の形の clip-path（[`Effect::template`] は clip の節の番号。ADR-130）
pub(crate) const TEMPLATE_SHAPE: u8 = 3;
/// pattern の中身（中身の座標系で 1 度だけ作り、計画がタイルの格子に描く。C4）
pub(crate) const TEMPLATE_PATTERN: u8 = 4;
/// marker の中身（中身の座標系で 1 度だけ作り、計画が頂点ごとの変形で描く。`clip` は箱の切り取りの節の番号か NONE。C5）
pub(crate) const TEMPLATE_MARKER: u8 = 5;
/// filter（[`Effect::template`] は [`Tree::filters`] の番号。M4 の単位 C）
pub(crate) const TEMPLATE_FILTER: u8 = 6;
/// feImage が参照する要素（参照先の文書の親のユーザー座標系で、参照先そのものから 1 度だけ作る。祖先の変形は効かない。
/// filter の描く単位がプリミティブの部分領域に描く：`filter::Prim::image`。M4 の単位 C2）
pub(crate) const TEMPLATE_IMAGE: u8 = 7;

/// CSS の基本の形の clip の節の持ち主（描く並び・型紙の並びのどれにも入らない。効果が節の番号で描く。ADR-130）
pub(crate) const OWNER_SHAPE: u32 = u32::MAX;

/// 型紙（参照される clipPath・mask・pattern・marker の中身と feImage の参照先。1 度だけ作り、参照ごとに変形を掛けて描く。節と群は
/// 描く木と同じ置き場で、`owner` がこの型紙の番号 ＋ 1。ほかの型紙の節・群が範囲の間に入りうる。表は `node` の昇順（feImage の
/// 参照先は文書の位置で場所を取る）。ADR-123・M4 の単位 C2）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Template {
    /// clipPath・mask・pattern・marker の要素と feImage の参照先（XML の節）
    pub(crate) node: u32,
    /// 節の範囲
    pub(crate) first: u32,
    pub(crate) end: u32,
    /// clipPath の要素自身の clip-path（[`Tree::effects`] の番号。なければ NONE）
    pub(crate) clip: u32,
    /// clipPath の描く子の要素の数（visibility が visible の図形と、参照先が visible の図形の use。形が空でも数える。42 の境：
    /// Chrome と同じ。ADR-124・ADR-125）
    pub(crate) children: u32,
    /// [`TEMPLATE_CLIP`]・[`TEMPLATE_MASK`]・[`TEMPLATE_PATTERN`]・[`TEMPLATE_MARKER`]・[`TEMPLATE_IMAGE`]
    pub(crate) kind: u8,
    /// 中身の単位が objectBoundingBox（clipPathUnits・maskContentUnits）
    pub(crate) units_obb: u8,
    /// mask の領域の単位が objectBoundingBox（maskUnits。既定）
    pub(crate) region_obb: u8,
    /// mask-type: alpha
    pub(crate) alpha: u8,
    /// clipPath を子ごとの型で描く：描く子（use はその参照先も）に none でない clip-path があるか `text` がある、または自身の clip-path が none
    /// でなく clipPath に引けない（引けた先が子ごとの型かは平らにする段が鎖に沿って見る。Chrome と同じ。ADR-125）
    pub(crate) each: u8,
    /// pattern の中身の、まだ描かない要素の最初の種類（[`later_code`]。0 はない。使われたら木の終わりに断る。ADR-151）
    pub(crate) later: u8,
    /// marker の中身が文脈の塗り（1）・文脈の線（2）を使う（C5）
    pub(crate) ctx: u8,
    /// feImage の参照先の型紙で、見える矩形（`region`）で切らない（1。中身に marker を付けた図形がある：Chrome は marker も
    /// 見える矩形に入れるが、sumie は marker の箱を木の段で求めないので切らずに描く。箱が有限でないとき（線の太さ × 倍や
    /// 変形であふれる）も切らない。M4 の単位 E1c。ADR-209 (2)）
    pub(crate) vis_all: u8,
    /// feImage の参照先の型紙で、描く中身に % の長さがある（1。[`Template::view`]。M4 の単位 E1c。ADR-209 (1)(e)）
    pub(crate) rel: u8,
    pub(crate) pad: [u8; 3],
    /// mask の領域（x・y・幅・高さ。objectBoundingBox なら箱に対する割合、そうでなければユーザー単位）。feImage の参照先の
    /// 型紙（[`TEMPLATE_IMAGE`]）は見える矩形（x0・y0・x1・y1。型紙の座標系。Chrome が参照先を描く層を切る箱：図形の外接矩形を
    /// 線の太さの決まった分だけ広げ、変形で写した和。空なら 0 の矩形（面積 0 の箱は何も通さない）。M4 の単位 E1c。
    /// ADR-209 (2)）
    pub(crate) region: [f64; 4],
    /// clipPath の変形（要素のユーザー座標系で、objectBoundingBox の箱の変形の外に掛ける。mask は恒等）
    pub(crate) transform: Transform,
    /// pattern の中身の表示の並びの範囲（[`Tree::ops`] の始めと数。描く木の並びのあと。ほかの型紙は 0。C4）
    pub(crate) ops: [u32; 2],
    /// feImage の参照先の型紙：参照先の最も近い表示の領域の幅と高さ（% の長さの基準。決まらないか、幅か高さが 0（大きさ 0
    /// 以下の入れ子の svg の中）なら 0 0）。`rel` が 1 なら、
    /// filter の描く単位は中身を「この矩形（原点 0 0）→ プリミティブの部分領域」の写しで描く（Chrome 158 と同じ：軸ごとの
    /// 拡大と部分領域の原点へのずらし。`rel` が 0 ならずらしだけ。`tree::filter::image_map`。M4 の単位 E1c。ADR-209 (1)(e)）。
    /// ほかの型紙は 0
    pub(crate) view: [f64; 2],
}

impl Plain for Template {}

/// 群に掛ける clip・mask・filter の参照 1 つ（ADR-123）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Effect {
    /// 参照先の型紙（[`Tree::templates`] の番号。引けなければ NONE）。filter は [`Tree::filters`] の番号
    pub(crate) template: u32,
    /// [`TEMPLATE_CLIP`]・[`TEMPLATE_MASK`]・[`TEMPLATE_SHAPE`]・[`TEMPLATE_FILTER`]
    pub(crate) kind: u8,
    /// 1 は clipPath の要素自身の clip-path（参照する要素の座標系と箱を使う）。2 は入れ子の svg・symbol の表示の領域の切り取りで、
    /// 要素自身の clip-path・mask が引ければ木を作る段が外すもの（描く段は読まない。ADR-169 (1)）
    pub(crate) own: u8,
    /// mask の効果の、参照する要素の `mask-mode`（`style::computed::MASK_MODE_*`。match-source なら mask の要素の mask-type。
    /// ADR-136）。filter の効果では、参照する要素の表示の領域が分かれば 1（`vp`）
    pub(crate) mode: u8,
    /// filter の効果：要素の filter の並びが url 1 つだけ（1）。並びに 2 つ以上あれば、領域が空の url の filter は飛ばす（Chrome と
    /// 同じ：url 1 つだけなら要素を描かない。平らにする段が見る。M4 の単位 E1d。ADR-210 (3)）。ほかの効果は 0
    pub(crate) single: u8,
    /// 要素のユーザー座標系（描く木なら根まで、型紙の中ならその型紙の座標系まで）
    pub(crate) transform: Transform,
    /// 要素の外接矩形（ユーザー座標系。objectBoundingBox の箱）
    pub(crate) bbox: Rect,
    /// filter の効果の、参照する要素の表示の領域の幅と高さ（userSpaceOnUse の % の基準。分からなければ 0。ほかの効果は 0）
    pub(crate) vp: [f64; 2],
}

impl Plain for Effect {}

/// [`Effect::own`]：filter の並びのすぐ後ろに 2 つ続けて置く、中身の見える矩形（`bbox`。1 つめは数える箱の全体、2 つめはそのうち
/// 描かれる図形だけ。要素の子の座標系で、並びの filter の効果の `bbox` と同じ座標系。何も描かない中身は面積 0 の箱、決められなければ
/// [`Rect::EMPTY`]）を持つ効果（種類は [`TEMPLATE_FILTER`]、型紙は NONE）。並びが url の filter 1 つだけで、その filter に照明か
/// feDisplacementMap があるときだけ置く（M4 の単位 E2d・E2c）。1 つめの [`Effect::single`] は、filter の要素が、層にする群（不透明度・
/// 混ぜ方。自分も）のただ 1 つの中身なら 1（mask を掛けた群は除く。feDisplacementMap の要る範囲を切る。M4 の単位 E2c）。
pub(crate) const EFFECT_VISIBLE: u8 = 3;

/// 表示の並びの 1 つ（計画と描く段が順になめる。ADR-123）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Op {
    /// [`OP_PAINT`] など
    pub(crate) kind: u8,
    /// [`OP_CLIP_BEGIN`] の和の型（[`CLIP_SUM`]）か子ごとの型（[`CLIP_EACH`]）
    pub(crate) mode: u8,
    pub(crate) pad: [u8; 2],
    /// 節・群・mask の番号
    pub(crate) a: u32,
}

impl Plain for Op {}

/// 節 `a` を塗る（今の層に）。
pub(crate) const OP_PAINT: u8 = 0;
/// 群 `a` の層を積む・下ろして重ねる。
pub(crate) const OP_PUSH: u8 = 1;
pub(crate) const OP_POP: u8 = 2;
/// clip の被覆の層（8 ビット）を積む。
pub(crate) const OP_CLIP_BEGIN: u8 = 3;
/// 子ごとの型で、子 1 つの被覆の層を積む。
pub(crate) const OP_CLIP_CHILD_BEGIN: u8 = 4;
/// 節 `a` の被覆を今の被覆の層に足す（255 で頭打ち）。
pub(crate) const OP_CLIP_PAINT: u8 = 5;
/// 子 1 つの被覆を下ろし、下の被覆と 1 − (1 − a)(1 − b) で重ねる。
pub(crate) const OP_CLIP_CHILD_END: u8 = 6;
/// clip の被覆を下ろし、下の層（RGBA か被覆）に掛ける。
pub(crate) const OP_CLIP_END: u8 = 7;
/// mask `a` の中身の層（RGBA）を積む・下ろして輝度か α に直し、領域で切って下の層に掛ける。
pub(crate) const OP_MASK_BEGIN: u8 = 8;
pub(crate) const OP_MASK_END: u8 = 9;
/// 和の型の clip の被覆を据える（下ろさずに残し、描く先への書き込み（塗りと子の層の合成）ごとに掛ける。層の要らない群の
/// clip：Chrome は描くたびに掛ける。ADR-131）・外す。
pub(crate) const OP_CLIP_SET: u8 = 10;
pub(crate) const OP_CLIP_POP: u8 = 11;
/// 節 `a` の marker を描く（節の [`PathNode::marks`] の記録の marker ごとに、頂点ごとの変形で型紙の並びをなめる。C5）。
pub(crate) const OP_MARKER: u8 = 12;
/// filter の層を積む（`a` は [`Tree::fuses`] の番号。以後の中身は filter の中身の層に描く）・下ろして filter を当て、結果を下の層に
/// 写す（いちばん近い開いた始めと対になる。`a` は中身のあとに並べた要素を指す feImage の層の数：[`OP_IMAGE_BEGIN`]）。群の
/// [`OP_PUSH`] のあと、並びの後ろの filter から積み、中身のあと前の filter から下ろす（M4 の単位 D2・E1c）。
pub(crate) const OP_FILTER_BEGIN: u8 = 13;
pub(crate) const OP_FILTER_END: u8 = 14;
/// 要素を指す feImage の中身の層を積む（`a` は [`Tree::prims`] の番号：参照先の型紙を持つ feImage）・中身を描き終える（層は
/// filter の終わりまで残し、filter がプリミティブの値として読む）。filter の中身のあと、[`OP_FILTER_END`] の前に、型紙の
/// プリミティブの順に並べる。間は参照先の型紙の節の写し（`<use>` と同じに、filter を使う要素の座標系を部分領域の原点へずらして
/// 描く。M4 の単位 E1c。ADR-209）。
pub(crate) const OP_IMAGE_BEGIN: u8 = 15;
pub(crate) const OP_IMAGE_END: u8 = 16;
/// [`OP_PAINT`] の `mode`：paint-order の前の部分だけ・後の部分だけ（間に marker を描く。0 は両方。C5）。
pub(crate) const PAINT_FIRST: u8 = 1;
pub(crate) const PAINT_SECOND: u8 = 2;
/// 据える clip の被覆の層の始め（[`OP_CLIP_BEGIN`] の `a`。ほかは 0）。
pub(crate) const CLIP_BEGIN_SET: u32 = 1;

/// clip の子の和の型（子の被覆を足して 255 で頭打ち：形の和）と、子ごとの型（1 − (1 − a)(1 − b)。ADR-114 (6)）。
pub(crate) const CLIP_SUM: u8 = 0;
pub(crate) const CLIP_EACH: u8 = 1;

/// 描く mask 1 つ（領域と変換）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MaskInfo {
    /// 領域の座標系から根のユーザー単位への変形
    pub(crate) transform: Transform,
    /// 領域（画素の中心で切る。ADR-114 (7)）
    pub(crate) rect: Rect,
    /// mask-type: alpha（linearRGB は中身の色を直して描く。輝度は直さない。ADR-125）
    pub(crate) alpha: u8,
    pub(crate) pad: [u8; 7],
}

impl Plain for MaskInfo {}

/// filter の使いの区間 1 つ（群の filter の並びの 1 つを、表示の並びの 1 か所で使うもの。型紙の写しなら写しの変形を掛けた。M4 の
/// 単位 D2）。並びは Chrome と同じく 1 つの連鎖・1 つの層で求める（M4 の単位 E1d。ADR-210）：平らにする段が、連鎖の区間（url の
/// filter と、畳む CSS の型紙）を並びの順に続けて置き、[`OP_FILTER_BEGIN`] は頭の区間を指す。頭の区間が区間の数を持つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FilterUse {
    /// 要素のユーザー座標系から、並びの座標系（描く木は根のユーザー単位、pattern・marker の中身は型紙の座標系）への変形
    pub(crate) transform: Transform,
    /// 要素の外接矩形（ユーザー座標系。objectBoundingBox の箱）
    pub(crate) bbox: Rect,
    /// 参照する要素の表示の領域の幅と高さ（userSpaceOnUse の % の基準）
    pub(crate) vp: [f64; 2],
    /// この区間の filter の型紙（[`Tree::filters`] の番号。filter の要素の型紙か CSS の型紙）
    pub(crate) def: u32,
    /// 連鎖の頭の区間：連鎖の区間の数（自分を含む。続く区間はこのすぐ後ろに並ぶ）。続きの区間は 0。区間の並び方：
    /// - CSS の型紙だけ（1 つか、間の url の filter を飛ばして続く 2 つ以上。ADR-210 (3)）：CSS の関数だけの層
    /// - 頭に畳む CSS の色の関数の型紙（並びの中で前に生きた url の filter がなく、後ろの生きた url の filter まで色の関数だけが
    ///   続くもの。この url の filter の SourceGraphic の上の色の段になる。Chrome と同じく、連鎖の最後の値が色の段の連鎖なら
    ///   局所の面を写したあとに、ぼかし・merge などで連鎖が切れればその前に当たる。ADR-207 (8)）、続けて url の filter と、
    ///   そのあとの CSS の型紙（前の区間の結果の続きにする。その結果の色の空間で 8 ビットに置かずに当たる。ADR-207 (17)）と
    ///   url の filter（前の区間の結果を SourceGraphic に、その α を SourceAlpha にする。ADR-210 (1)）
    pub(crate) segs: u32,
    /// 表示の領域が分かる（1）
    pub(crate) vp_known: u8,
    /// 連鎖の頭の区間：層の区間がみな色の関数だけの CSS の型紙（1。回転・斜めの下でも描く先の画素ごとに求める。ADR-207 (8)）。
    /// 続きの区間は 0
    pub(crate) pixel: u8,
    /// この区間が読む SourceGraphic が汚れた値（同じ並びの前の型紙の結果。`filter::Prim::taint`）なら 1（M4 の単位 E2c）
    pub(crate) dirty: u8,
    pub(crate) pad: u8,
    /// 中身の箱（見える矩形。[`EFFECT_VISIBLE`] の 2 つの効果の 1 つめ）の [`Tree::effects`] の番号。照明も feDisplacementMap もない使いは
    /// NONE（M4 の単位 E2d）
    pub(crate) vis: u32,
}

impl Plain for FilterUse {}

impl Plain for Group {}

/// 木。
#[derive(Debug)]
pub struct Tree {
    pub(crate) size: Size,
    pub(crate) nodes: Frozen<PathNode>,
    /// 層に描く群（範囲の始まりの順）
    pub(crate) groups: Frozen<Group>,
    /// 型紙と、群に掛ける clip・mask（ADR-123）
    pub(crate) templates: Frozen<Template>,
    pub(crate) effects: Frozen<Effect>,
    /// 表示の並びと mask（計画と描く段が順になめる。ADR-123）。描く木の並びは頭の `main_ops` 個で、後ろに pattern の中身の
    /// 並びが型紙ごとに続く（[`Template::ops`]。C4）
    pub(crate) ops: Frozen<Op>,
    pub(crate) main_ops: u32,
    pub(crate) masks: Frozen<MaskInfo>,
    /// グラデーションの塗りと stop（C3）
    pub(crate) paints: Frozen<PaintRec>,
    pub(crate) stops: Frozen<StopRec>,
    /// marker の要素と、節に付けた marker（C5）
    pub(crate) markers: Frozen<MarkerRec>,
    pub(crate) marker_uses: Frozen<MarkerUse>,
    /// filter の型紙（頭は filter の要素のもの（節の昇順）、後ろに CSS の関数のもの）・プリミティブ・入力の番号・数の置き場
    /// （M4 の単位 C）
    pub(crate) filters: Frozen<filter::FilterDef>,
    pub(crate) prims: Frozen<filter::Prim>,
    pub(crate) prim_inputs: Frozen<u32>,
    pub(crate) prim_nums: Frozen<f64>,
    /// filter の使い（[`OP_FILTER_BEGIN`] の `a`。M4 の単位 D2）
    pub(crate) fuses: Frozen<FilterUse>,
    /// 画像と、その画素（RGBA8 の乗算済み。C7。ADR-172）
    pub(crate) images: Frozen<image::ImageRec>,
    pub(crate) image_px: Frozen<u8>,
    /// 字形の並びの節の中身と、輪郭・線形の変形の表（M5 の単位 T）
    pub(crate) text: text::TextParts,
    /// 群の入れ子の深さの上限（同時に開く群の数。見積もりと計画の群のカーソルと開いた層の並びの容量）
    pub(crate) group_depth: u32,
    pub(crate) verbs: Frozen<u8>,
    pub(crate) coords: Frozen<f64>,
    /// 破線の並び（宣言ごとに 1 度、解かない長さで。use で展開した節は同じ範囲を指す）
    pub(crate) dashes: Frozen<Length>,
    /// 破線の長さを解く文書の文脈（根の文字の大きさと行の高さ・vw などの基準の文書の大きさ）
    pub(crate) root_font: f64,
    pub(crate) root_line: f64,
    pub(crate) doc_size: Option<(f64, f64)>,
    /// 根の svg の背景の色（r・g・b は 0〜255、α は 0〜1。乗算しない。なければ透明。ADR-97 (4)）
    pub(crate) background: [f64; 4],
    /// 根の要素の群の外で（群を作った要素に隔てられずに）、様式で混ぜ方の要素がある（中身の有無に依らない。ADR-122 (1)）。
    /// 根の svg は隔てた群なので、背景があれば根の層に描いてから重ねる（根の要素の群があればそれが隔てる。根の要素の混ぜ方は
    /// 背景を地にする。Chrome と同じ）
    pub(crate) root_blend: bool,
    pub(crate) report: Report,
}

impl Tree {
    /// ユーザー単位の大きさ（中身で決まる文書は中身の外接矩形の右下。FR-OUT-01）。
    pub fn size(&self) -> Size {
        self.size
    }

    /// 倍率 `scale` の画素の大きさ（FR-OUT-01・ADR-78 (5)）。
    pub fn pixel_size(&self, scale: f64) -> Result<PixelSize, Error> {
        crate::doc::size::to_pixels(self.size, scale)
    }

    /// この段までの報告：使った書体・見つからなかった文字・使った画像のデコーダ・警告・読まなかった参照。
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// 木が持ち続ける量。
    pub fn held_bytes(&self) -> u64 {
        [
            self.nodes.bytes(),
            self.groups.bytes(),
            self.templates.bytes(),
            self.effects.bytes(),
            self.ops.bytes(),
            self.masks.bytes(),
            self.paints.bytes(),
            self.stops.bytes(),
            self.markers.bytes(),
            self.marker_uses.bytes(),
            self.filters.bytes(),
            self.prims.bytes(),
            self.prim_inputs.bytes(),
            self.prim_nums.bytes(),
            self.fuses.bytes(),
            self.images.bytes(),
            self.image_px.bytes(),
            self.text.table_bytes(),
            self.verbs.bytes(),
            self.coords.bytes(),
            self.dashes.bytes(),
            self.report.bytes(),
        ]
        .iter()
        .fold(0u64, |a, &b| a.saturating_add(b))
    }

    /// 節のパス（字形の並びの節は空：[`Tree::glyph_run`] で読む）。
    pub(crate) fn path(&self, n: &PathNode) -> PathRef<'_> {
        if n.shape == SHAPE_GLYPHS {
            return PathRef { verbs: &[], coords: &[] };
        }
        let range = |r: [u32; 2]| (r[0] as usize)..(r[0] as usize).saturating_add(r[1] as usize);
        PathRef {
            verbs: self.verbs.as_slice().get(range(n.verbs)).unwrap_or(&[]),
            coords: self.coords.as_slice().get(range(n.coords)).unwrap_or(&[]),
        }
    }

    /// 節の破線の並び（解かない長さ。なければ空）。
    pub(crate) fn dash_list(&self, n: &PathNode) -> &[Length] {
        let start = n.dashes[0] as usize;
        self.dashes.as_slice().get(start..start.saturating_add(n.dashes[1] as usize)).unwrap_or(&[])
    }

    /// 破線の長さを節の文脈で解く（節の座標のユーザー単位。% は表示の領域の対角を √2 で割ったものに対して。解けなければ
    /// None：呼び手は破線を実線にする）。
    pub(crate) fn dash_value(&self, n: &PathNode, l: Length) -> Option<f64> {
        let base = Base {
            default_font: self.root_font,
            root_font: self.root_font,
            root_line: self.root_line,
            viewport: (n.flags & HAS_VP != 0).then_some((n.viewport[0], n.viewport[1])),
            doc: self.doc_size,
            outermost: false,
            content_sized: false,
        };
        let v =
            resolve(upright(l, u8::from(n.pad & DASH_VERTICAL != 0)), n.font_size, n.line_height, &base, Axis::Diag)?;
        Some(if n.shape == SHAPE_GLYPHS && n.path_length > 0.0 { per_unit(v, n.path_length) } else { v })
    }
}

/// 長さを正の倍率で割る（あふれれば f64 の端に切る）。
pub(crate) fn per_unit(v: f64, unit: f64) -> f64 {
    crate::math::clamp(v / unit, f64::MIN, f64::MAX)
}
