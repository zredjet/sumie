//! 段 6 の filter の層（M4 の単位 D2。ADR-197・ADR-198。設計は共有のメモの m4-unitD2-design-notes.md）。
//!
//! 計画（`plan`）が filter の使いごとに、描く座標系の画素の filter の領域（FR）とプリミティブの部分領域（SR）・整数のずらし・
//! ぼかしの箱の幅を求め（[`geometry`]）、最後のプリミティブの出力の要る範囲から入力へ戻す後ろ向き（[`backward`]）で中身の要る
//! 範囲を、中身の箱から進める前向き（[`zones`]）で区域（範囲に依らない箱）と遅れた値を決め、区画を割り当てる
//! （[`assign_slots`]）。描く段（`render`）は範囲から求めた要る範囲で後ろ向きを求め直し（[`region`]）、区域と交わる所だけを
//! 求める（[`execute`]）。
//!
//! - 範囲の一致：描く段の要る範囲は計画の要る範囲の内で、後ろ向きは要る範囲について単調。出力の画素は入力の要る範囲の画素
//!   だけから求め、その内では「計画の区域の内か」と「描く段の区域の内か」が同じ。区域の外は前向きか部分領域の外で透明なので、
//!   範囲の画素は全体の描画の切り出しと同じ
//! - 値（ADR-198 (1)・ADR-207）：結果は遅れた値（元・整数のずらし・切る矩形）。feOffset・入り 1 つの feMerge・値を失わない
//!   ぼかしは入力の元を通す。色の段（feColorMatrix・feComponentTransfer・CSS の色の関数）は色の段の連鎖（元と段の並び。Chrome
//!   と同じ f32 の道）で持ち、[`MAX_CHAIN`] 段で区画に置く。feTile は座標だけの段として同じ連鎖に入る（ADR-208 (4)）。区画を
//!   持つのはぼかし・feMorphology・入り 2 つ以上の feMerge・2 つの入り（feComposite・feBlend）・feDropShadow の影と、深さの上限の色の段と
//!   タイルの段、色の段の読み手の側で折り返すタイルのうち filter の領域からはみ出すものの 8 ビットでない入り（ADR-208
//!   (4)(c)）で、自分の色の
//!   空間の乗算済み 8 ビット。連鎖でない値は読む所（ぼかし・feMerge・最後の写し）で読み手の色の空間の乗算済み 8 ビットに
//!   1 度だけ丸め（feMerge の 2 つ目からの入りで
//!   空間を直す値は、f32 の変換の段で直して丸めない。ADR-207 (6)）、連鎖は f32 を 8 ビットに置く。feMerge は層ごとに 8 ビットに
//!   置き直す。2 つの入りと σ が素通しの境の未満の影は、Chrome と同じく入りの値で 8 ビット（lowp）と f32（highp）の道を選び、
//!   決まった色・色の段の読み手の側で折り返すタイルを通した値・透明を塗る連鎖が元の素通しの影は元の画素ごとの影を 16 段の
//!   重みで引く。空間の違う値を通すだけのプリミティブを通った値は空間を直す値として読む（ADR-208 (1)(2)）
//! - ぼかし（ADR-198 (2)）：軸ごとに 3 つの箱の整数の走る和を 1 度だけ丸める（x を先、y を後）。d < 256 は固定小数点の式、
//!   ほかは正確な割り算
//! - feMorphology（ADR-198 (4)(d)・ADR-212）：軸ごとの半径（プリミティブの座標系の画素に丸め、[`MORPH_CAP`] で頭打ち。局所の面の
//!   倍率は Chrome の f32 の式：[`morph_scale`]）の窓の、
//!   成分ごとの最小（erode）・最大（dilate）。自分の色の空間の乗算済み 8 ビットで、x を先、y を後。窓の幅ごとの塊の前からと
//!   後ろからの走る最小・最大で求めるので、手間は半径に依らない（[`morph_line`]）。両方の半径が 0・壊れた文法は入りを通す
//! - feConvolveMatrix（ADR-213。[`conv`]）：入りを自分の色の空間の乗算済み 8 ビットで中の区画に写してから、区域の画素ごとに
//!   核を f32 で当てる（Chrome 158 と同じ順と丸め）。核はプリミティブの座標系の画素にそのまま当てる（拡大・反転でも大きさと
//!   向きを変えない）。duplicate・wrap の端の矩形は、自分の部分領域 ∩ filter の領域を内へ丸めた箱（空なら入りを透明として
//!   読む）。核は計画の FE が計画の表に作る
//!
//! - feDisplacementMap（M4 の単位 E2c。ADR-214。[`disp`]）：地図の色の 2 つのチャンネルで、入りの最も近い画素を読む。地図は、
//!   丸めずに読める箱と地図を読む箱の収まり方で決めて、f32 のままか、自分の空間の乗算済み 8 ビットで読む。汚れた地図は入りを
//!   切らずに通し、届かない地図は −scale/2 の feOffset と同じ
//!
//! - 照明（feDiffuseLighting・feSpecularLighting。ADR-215。[`light`]）：入りの α を高さとする面を画素ごとに照らす。隣の 8 画素の
//!   α から法線を求め（法線の枠の外は端の画素のくり返し）、光源への向きとの内積（鏡面は冪）に光の色を掛ける。部分領域の全体に
//!   値を持つ。位置・向き・色・定数は計画の FE が計画の表に作る
//!
//! - feTurbulence（M4 の単位 E2e。[`turb`]）：入りを読まずに、画素の中心をユーザー単位に戻した点の Perlin の雑音を作る

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Transform;
use crate::geom::flatten::BOX;
use crate::mem::{MVec, Plain};
use crate::raster::{Payer, PixelBox};
use crate::tree::Tree;
use crate::tree::filter::{
    FILTER_CSS, IN_SOURCE_ALPHA, IN_SOURCE_GRAPHIC, P_BLEND, P_BLUR, P_COLOR_MATRIX, P_COMPONENT_TRANSFER, P_COMPOSITE,
    P_CONVOLVE, P_DIFFUSE, P_DISPLACEMENT, P_DROP_SHADOW, P_FLOOD, P_IMAGE, P_MERGE, P_MORPHOLOGY, P_OFFSET,
    P_SPECULAR, P_TILE, P_TURBULENCE, Prim, TAINT_MAP, UNITS_OBB, Units, filter_tainted, result_space, tainted,
};

pub(crate) mod color;
pub(crate) mod conv;
pub(crate) mod disp;
pub(crate) mod light;
pub(crate) mod turb;

pub(crate) use color::{COLOR_OP_BYTES, ColorOp};
use color::{INV255, OP_IDENTITY, Px};

/// プリミティブの描き方（[`PlanPrim::kind`]）：透明（入りのない feMerge）・決まった色（feFlood）・入力を
/// ずらして切る（feOffset・入り 1 つの feMerge・値を失わないぼかし）・3 つの箱のぼかし・入り 2 つ以上の feMerge・色の段
/// （feColorMatrix・feComponentTransfer。M4 の単位 E1a）・2 つの入りを重ねる（feComposite・feBlend）・feDropShadow の影（端数の
/// ずらしを双線形で引いて影の色を掛ける）・タイル（座標を入力の部分領域へ折り返す段。M4 の単位 E1b）・要素を指す feImage
/// （描く段が filter の中身のあとに描いた層を区画へ写す）・data: の画像の feImage（画像の段から区画へ引く。M4 の単位 E1c。
/// ADR-209）・feMorphology（窓の最小・最大。M4 の単位 E2a。ADR-212）・feConvolveMatrix（核を当てる。M4 の単位 E2b。ADR-213）・
/// feDisplacementMap（地図の色で読む位置をずらす。M4 の単位 E2c）・照明（feDiffuseLighting・feSpecularLighting。M4 の単位
/// E2d）・feTurbulence（M4 の単位 E2e）。
pub(crate) const K_EMPTY: u8 = 0;
pub(crate) const K_FLOOD: u8 = 1;
pub(crate) const K_SHIFT: u8 = 2;
pub(crate) const K_BLUR: u8 = 3;
pub(crate) const K_MERGE: u8 = 4;
pub(crate) const K_COLOR: u8 = 5;
pub(crate) const K_MIX: u8 = 6;
pub(crate) const K_SHADOW: u8 = 7;
pub(crate) const K_TILE: u8 = 8;
pub(crate) const K_ELEMENT: u8 = 9;
pub(crate) const K_RASTER: u8 = 10;
pub(crate) const K_MORPH: u8 = 11;
pub(crate) const K_CONV: u8 = 12;
pub(crate) const K_DISP: u8 = 13;
pub(crate) const K_LIGHT: u8 = 14;
pub(crate) const K_TURB: u8 = 15;

/// [`K_MORPH`] の [`PlanPrim::aux`]：dilate（窓の最大。0 は erode：窓の最小）。
pub(crate) const MORPH_DILATE: u32 = 1;

/// feMorphology の半径の頭打ち（プリミティブの座標系の画素。版に入る定数。Chrome 158 と同じ。ADR-198 (4)(d)）。
pub(crate) const MORPH_CAP: u32 = 256;

/// [`K_MIX`] の演算（[`PlanPrim::aux`]）：feComposite の operator（木の言葉の順：over・in・out・atop・xor・arithmetic・
/// lighter）と、feBlend の mode（[`MIX_BLEND`] + 木の言葉の順：normal・multiply・…・luminosity）。
#[allow(dead_code, reason = "既定の腕で読む（試験が読む）")]
const MIX_OVER: u32 = 0;
const MIX_IN: u32 = 1;
const MIX_OUT: u32 = 2;
const MIX_ATOP: u32 = 3;
const MIX_XOR: u32 = 4;
const MIX_ARITHMETIC: u32 = 5;
const MIX_LIGHTER: u32 = 6;
const MIX_BLEND: u32 = 16;

/// 遅れた値の元（[`PlanPrim::vbase`]）：透明・中身（SourceGraphic。sRGB）・中身の α（SourceAlpha）・決まった色・区画・色の段の
/// 連鎖（`vsrc` は頭の色の段。読み手が段を下へたどって元を読み、上へ f32 で当てる。M4 の単位 E1a）。
pub(crate) const V_EMPTY: u8 = 0;
pub(crate) const V_SOURCE: u8 = 1;
pub(crate) const V_ALPHA: u8 = 2;
pub(crate) const V_CONST: u8 = 3;
pub(crate) const V_SLOT: u8 = 4;
pub(crate) const V_CHAIN: u8 = 5;

/// 区画のないこと・元のプリミティブのないこと。
pub(crate) const NO_SLOT: u32 = u32::MAX;

/// [`K_MERGE`] の [`PlanPrim::aux`]：feDropShadow を広げた影と入りの重ね（入りを feMerge と同じく読み、255 倍の f32 で足して
/// 丸める。M4 の単位 E1b。ADR-208 (2)(e)）。
pub(crate) const MERGE_SHADOW: u32 = 1;

/// [`K_SHADOW`] の [`PlanPrim::aux`]：影の色を空間で直さずに、影の空間の値として使う（CSS の drop-shadow()。url の filter の
/// あとに畳んで linearRGB で描くときも、Chrome 158 は色の値を直さない。ADR-208 (3)）。
pub(crate) const SHADOW_RAW: u32 = 1;

/// σ の頭打ち（描く座標系の画素。版に入る定数。ADR-198 (2)）。
pub(crate) const MAX_SIGMA: f64 = 532.0;

/// ぼかしを素通しにする σ の境（局所の面の画素。版に入る定数）：feGaussianBlur（CSS の blur() も）と feDropShadow は、σ が
/// 両方の軸ともこれ未満ならぼかさない（Chrome 158 と同じ。ユーザーの判断。ADR-207 (22)・ADR-208 (8)）。
pub(crate) const MIN_SIGMA: f64 = 0.03;

/// 色の段の連鎖の深さの上限（版に入る定数。ADR-207 (13)）：この深さに達した色の段は値を区画に置き（自分の空間の乗算済み
/// 8 ビット）、次の段はそれを元に新しい連鎖を始める。1 画素の連鎖の手間（およそ 228 + 308 × 段の数。局所の面の写しは 4 画素）
/// を中止の間隔の内に保つ。
pub(crate) const MAX_CHAIN: u32 = 32;

/// プリミティブ `i` が区画に値を置くか（ぼかし・入り 2 つ以上の feMerge・2 つの入りを重ねるもの・影・feImage・feMorphology・
/// feConvolveMatrix・feDisplacementMap・照明・feTurbulence・深さの上限に達した色の段とタイル・入りを 8 ビットに置くタイル。何も
/// 折り返さないタイルが通す入りの区画は自分の区画でない）。見積もりでは、区画に置くかもしれない色の段とタイル（自分の連鎖の値の
/// 元が自分：[`disp::loosen`]）も。
fn producer(p: &PlanPrim, i: usize) -> bool {
    matches!(p.kind, K_BLUR | K_MERGE | K_MIX | K_SHADOW | K_ELEMENT | K_RASTER | K_MORPH | K_CONV)
        || matches!(p.kind, K_DISP | K_LIGHT | K_TURB)
        || (matches!(p.kind, K_COLOR | K_TILE) && p.vsrc == i as u32 && (p.vbase == V_SLOT || p.bsrc == i as u32))
}

/// 区画に置く色の段 `i` の、自分の連鎖の値（読み手を作るとき。区画の値はこれを 8 ビットに置いたもの）。
fn own_chain(p: &PlanPrim, i: usize) -> Val {
    (V_CHAIN, p.linear, i as u32, [0; 2], p.sub, p.vcross)
}

/// 箱の幅がこれ以上なら正確な割り算で丸める（ADR-198 (2)）。
const EXACT_FROM: u32 = 256;

/// 幾何の決まった箱（±2²² 画素。CSS の関数だけの filter の領域。ADR-198 (4)(b)）。
pub(crate) const GEOM: PixelBox = PixelBox { x0: -(BOX as i64), y0: -(BOX as i64), x1: BOX as i64, y1: BOX as i64 };

/// 計画の filter の使い 1 つ（`Plan::filters`。`ITEM_FILTER_BEGIN`・`ITEM_FILTER_END` の `edges[0]`）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanFilter {
    /// filter の領域（プリミティブの座標系の画素：格子なら描く座標系、局所の面なら局所の画素。空なら何も描かない）
    pub(crate) region: PixelBox,
    /// 出力の矩形（描く座標系の画素。格子なら最後のプリミティブの区域、局所の面なら区域を 1 画素広げて描く先へ写した外接
    /// 矩形 ∩ 外の要る範囲。どちらも ∩ 群の上限。`ITEM_FILTER_END` の矩形と同じ）
    pub(crate) out: PixelBox,
    /// 局所の面の、描く座標系 → 局所の画素の変形（R⁻¹。格子なら単位の変形）
    pub(crate) inv: Transform,
    /// プリミティブの範囲（`Plan::fprims` の始めと数）
    pub(crate) prims: [u32; 2],
    /// 区画の数
    pub(crate) slots: u32,
    /// 入力の数の和（範囲の見積もりと描く段の手間の式。入力の表を数え直さない）
    pub(crate) ninputs: u32,
    /// 局所の面（回転・斜めの下。ADR-198 (4)(a)・M4 の単位 D2b）なら 1
    pub(crate) local: u32,
    /// 局所の面の最後の写しの重み：[`COPY_SIXTEENTHS`]・[`COPY_REAL`]・[`COPY_NEAR`]。Chrome は、pattern のタイルに直に
    /// 置くもの（群・mask・clip・marker・要素を指す feImage を挟んでも）を実数の重みで、それ以外（タイルの中でも、外に filter の
    /// 中身の層があるもの）を画像と同じ 1/16 の重みで写し、ほとんど整数の移動の写しはどちらでも最近傍で写す
    pub(crate) copy: u32,
    /// 縮む面（[`squeezed`]）の、最後の値の箱（[`light::last_box`]。局所の画素）：最後の写しは、この箱の縁でも実数の重みにする。
    /// ほかは限りなし（ADR-246 (4)）
    pub(crate) tight: PixelBox,
}

impl PlanFilter {
    /// 空の filter（何も描かない）。
    pub(crate) const EMPTY: PlanFilter = PlanFilter {
        region: PixelBox::EMPTY,
        out: PixelBox::EMPTY,
        inv: Transform::IDENTITY,
        prims: [0; 2],
        slots: 0,
        ninputs: 0,
        local: 0,
        copy: COPY_SIXTEENTHS,
        tight: GEOM,
    };
}

impl Plain for PlanFilter {}

/// 局所の面の最後の写しを 1/16 の重みの双線形にする（[`PlanFilter::copy`]。値の種類によっては実数の重み：[`execute`]）。
pub(crate) const COPY_SIXTEENTHS: u32 = 0;
/// 局所の面の最後の写しを実数の重みの双線形にする（[`PlanFilter::copy`]）。
pub(crate) const COPY_REAL: u32 = 1;
/// 局所の面の最後の写しを最近傍にする（[`PlanFilter::copy`]。[`copies_nearest`]）。
pub(crate) const COPY_NEAR: u32 = 2;

/// 計画のプリミティブ 1 つ（`Plan::fprims`）。区域・遅れた値・区画は範囲に依らない。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanPrim {
    /// 部分領域（画素。∩ filter の領域）
    pub(crate) sub: PixelBox,
    /// 区域（前向き ∩ 後ろ向き ∩ 部分領域）
    pub(crate) zone: PixelBox,
    /// ぼかし・feMorphology の x の段の区域（両方の軸を求めるときだけ）。feConvolveMatrix は入りを写す区域（区域のために読む
    /// 入りの箱 ∩ 入りの区域）。feDisplacementMap は、[`zones`] の頭から自分の番までの間だけ、`in` の層の箱（[`disp::settle`]）
    pub(crate) mid: PixelBox,
    /// 遅れた値の切る矩形（この外は透明）。feDisplacementMap は、`mid` と同じ間だけ、地図の層の箱
    pub(crate) crop: PixelBox,
    /// 部分領域（ユーザー単位の x0・y0・x1・y1。filter の要素の型紙で、`user_ok` のときだけ。既定の部分領域の和に使う）
    pub(crate) user: [f64; 4],
    /// feFlood・feDropShadow の影の色（r・g・b は sRGB の 0〜255、α は 0〜1）。feComposite の arithmetic は k1〜k4（f32 で読んだ
    /// 有限の値）。data: の画像の feImage（[`K_RASTER`]）は描く矩形（プリミティブの座標系の画素の実数の x0・y0・x1・y1：置いた
    /// 画像 ∩ 部分領域 ∩ filter の領域。縁の画素は覆いを掛ける。最近傍の写しは辺を整数へ寄せたもの：[`NEAR_EDGE`]）。
    /// feConvolveMatrix は頭に bias（f32 で読んだ値。正なら透明の所も塗る）。feDisplacementMap・照明・feTurbulence は filter の
    /// 領域（[`PrimCx::region`]）。feDisplacementMap のある並びの feOffset・色の段・feTile は、
    /// 折り返す矩形と比べる箱（[`disp::carry`]）
    pub(crate) color: [f64; 4],
    /// data: の画像の feImage：置いた画像の矩形（プリミティブの座標系の画素の実数。画像の左・上・右・下の縁の位置。描く変形が
    /// 軸を返すなら左 > 右。M4 の単位 E1c）。照明・feTurbulence は数の単位（[`PrimCx::unit`]）。feDisplacementMap は、`tile` と
    /// 合わせて中身の 2 つの箱（[`disp::content`]）。feDisplacementMap のある並びの feFlood・feOffset・色の段・タイルは、丸めずに
    /// 読める箱と印（[`disp::cover`]）。区域を決めたあとの feDisplacementMap は、読む位置の丸めの原点（`in` の側の x・y、結果の側の
    /// x・y。[`disp::origin`]）
    pub(crate) place: [f64; 4],
    /// feOffset の整数のずらし（描く座標系の画素）
    pub(crate) shift: [i64; 2],
    /// 遅れた値のずらし（元からの和）
    pub(crate) vshift: [i64; 2],
    /// タイル：折り返す矩形（入力の部分領域を内へ丸めた整数の矩形。M4 の単位 E1b）。feConvolveMatrix の duplicate・wrap：
    /// 端の矩形（自分の部分領域 ∩ filter の領域を内へ丸めた整数の矩形。M4 の単位 E2b）。照明：法線の枠（[`zones`] が決める。
    /// [`light::frame`]。M4 の単位 E2d）。feOffset：値を切る矩形の重なり（[`disp::clip`]。計画だけが読む。M4 の単位 E2c）。2 つの
    /// 入りの重ね：何も捨てない入りの箱の和（[`disp::settle`] の中だけ）。feDisplacementMap は出る箱（自分の部分領域 ∩ 要る範囲）
    pub(crate) tile: PixelBox,
    /// feDropShadow の影：端数のずらし dx・dy（描く座標系の画素。[`SHIFT_CAP`] で切った有限の値）。feOffset も丸める前の
    /// ずらしを持つ（[`Back::Bound`]・[`Back::Paint`] の Chrome の境と、[`Back::Sub`] の整数のずらしとの和に使う）
    /// feDisplacementMap は読む位置の幅 E（scale を画素に直したもの。符号つき。地図の 0〜1 が −E/2〜+E/2 になる）
    pub(crate) frac: [f64; 2],
    /// 入力の範囲（入力の表の始めと数。入力は [`IN_SOURCE_GRAPHIC`]・[`IN_SOURCE_ALPHA`] か、filter の中の前のプリミティブの番号）
    pub(crate) inputs: [u32; 2],
    /// ぼかしの箱の幅（x・y。1 以下の軸は入力のまま）。feMorphology は半径、feConvolveMatrix は order（x・y。積は
    /// [`conv::CONV_AREA`] 以下）、feTurbulence は 1 つ目がオクターブの数（M4 の単位 E2e）。feDisplacementMap は読む箱の片側の届き
    /// （地図が届かず feOffset に替わっても残す：[`disp::settle`]）
    pub(crate) d: [u32; 2],
    /// ぼかしの Chrome の要る範囲の片側 ⌈3σ⌉（x・y。描く座標系の画素。計画と見積もりの後ろ向きが箱の届きと大きい方をとる。
    /// M4 の単位 E1b の 6 回目のレビュー。ADR-208 (4)(e)）。feConvolveMatrix は target（x・y。order 未満）
    pub(crate) r3: [u32; 2],
    /// 遅れた値の元のプリミティブ（区画・決まった色。ほかは [`NO_SLOT`]）
    pub(crate) vsrc: u32,
    /// 区画と、ぼかしの x の段の区画（なければ [`NO_SLOT`]）
    pub(crate) slot: u32,
    pub(crate) mid_slot: u32,
    /// 区画の最後の読み手（区画を決める間だけ）
    pub(crate) last: u32,
    /// 色の段：幾何は木のプリミティブの番号、計画の FE からは計画の `fcolors` の番号（M4 の単位 E1a）。[`K_MIX`] は演算
    /// （[`MIX_OVER`] など）、[`K_MERGE`] は feDropShadow の重ねなら [`MERGE_SHADOW`]。feImage は木のプリミティブの番号
    /// （[`K_ELEMENT`] はそのまま：`OP_IMAGE_BEGIN` の `a` と照らす。[`K_RASTER`] は計画の FE から計画の塗りの表の番号。
    /// M4 の単位 E1c）。連鎖の続く url の filter の SourceAlpha を作る色の段は、幾何の間 [`ALPHA_OP`]（M4 の単位 E1d）。
    /// feConvolveMatrix は木のプリミティブの番号で、計画の FE からは計画の `fkernels` の中の位置（核を作れなければ
    /// [`conv::CONV_VOID`]。M4 の単位 E2b）。feDisplacementMap・照明・feTurbulence も同じ（表を持たないもの（[`table_len`] が
    /// 0）は木の番号のまま。表を作れなければ [`TABLE_VOID`]）
    pub(crate) aux: u32,
    /// 色の段の連鎖の元の区画のプリミティブ（区画でなければ [`NO_SLOT`]。最後の読み手を決める）と、連鎖の段の数
    pub(crate) bsrc: u32,
    pub(crate) vdepth: u32,
    /// 幾何の間だけ：区間（連鎖の 1 つの型紙。[`crate::tree::FilterUse`]）の頭から k 番目のプリミティブが、木の k 番の
    /// プリミティブの結果の番号（filter の層の頭から）を持つ（feDropShadow は計画の 3 つのプリミティブに広げ、続く url の
    /// filter の SourceAlpha の段も足すので、木の番号と計画の番号がずれる）
    pub(crate) res: u32,
    /// 色の段の連鎖を 1 画素読む手間（元を読み、段を当てる。読み手の空間への変換と置く分は別）
    pub(crate) vcost: u64,
    /// [`K_EMPTY`] など
    pub(crate) kind: u8,
    /// color-interpolation-filters が linearRGB
    pub(crate) linear: u8,
    /// 遅れた値の元（[`V_EMPTY`] など）と、その色の空間（linearRGB なら 1）
    pub(crate) vbase: u8,
    pub(crate) vlinear: u8,
    /// `user` が空でない（1。filter の領域と重ならなければ 2）
    pub(crate) user_ok: u8,
    /// 区画を空けた（区画を決める間だけ）
    pub(crate) freed: u8,
    /// 色の段が透明を透明のまま返す（[`color::keeps_clear`]。前向きの区域を入力の区域にする）
    pub(crate) clear: u8,
    /// タイルの矩形（入力の部分領域を内へ丸めたもの）が filter の領域の画素の矩形からはみ出す（[`tile_settles`] が見る）
    pub(crate) spill: u8,
    /// タイルが何も折り返さない（Chrome の境の要る範囲が折り返す矩形の内に収まる。[`plan_back`] が決める）
    pub(crate) pass: u8,
    /// 折り返すタイルで、色を読む読み手（ぼかした入りの影の側を除く）の Chrome の境が折り返す矩形からはみ出す（入りを 8 ビットに
    /// 置くかの決め。[`tile_settles`] が見る。読み手がタイルを通した値として読むかも決める：`Reader::wtile`。[`plan_back`] が
    /// 決める）
    pub(crate) paint_wrap: u8,
    /// 遅れた値が、元の値の空間と違う空間の値を通すだけのプリミティブ（feOffset・入り 1 つの feMerge・素通しのぼかし・タイル）を
    /// 通った（Chrome はそこで空間を往復させるので、同じ空間の読み手も空間を直す値として highp で読む。[`zones`] が決める。
    /// M4 の単位 E1b の 10 回目のレビュー。ADR-208 (1)(e)）
    pub(crate) vcross: u8,
    /// data: の画像の feImage の写し方（[`SAMPLE_LINEAR`]・[`SAMPLE_CUBIC`]・[`SAMPLE_NEAR`]。M4 の単位 E1c。ADR-209 (3)(c)）。
    /// [`light::SAMPLE_PLAIN`] は、照明に届く縮めた画像を縮小の段なしの双線形で写す（M4 の単位 E2d）
    pub(crate) sample: u8,
    /// feConvolveMatrix の端のモード（[`conv::EDGE_DUPLICATE`]・[`conv::EDGE_WRAP`]・ほかは none）と preserveAlpha（1。M4 の
    /// 単位 E2b）。照明は光源の種類（[`crate::tree::filter::LIGHT_DISTANT`] など）と、鏡面（1）か拡散（0）か（M4 の単位 E2d）。
    /// feTurbulence の `keep` は fractalNoise か（1。M4 の単位 E2e）。data: の画像の feImage は、描く矩形が元の画素の途中で画像を
    /// 切るか（1。[`disp::torn`]。M4 の単位 E2c）。feDisplacementMap のある filter のタイルは、要る範囲が 1 周期に収まるか
    /// （[`disp::settle`]。`shift` は動かす量）。feDisplacementMap は x・y のチャンネル（0〜3 = R・G・B・A）。[`K_SHIFT`] の `keep` = 1 は
    /// 切らない素通し、[`K_EMPTY`]・[`K_TILE`] の `keep` = 1 は、feDisplacementMap のある並びで層の箱を持つ印（どれも M4 の単位 E2c）
    pub(crate) edge: u8,
    pub(crate) keep: u8,
    /// feConvolveMatrix が入りの決まった色を 8 ビットに丸めずに読むか（[`FLAT_ALL`]・[`FLAT_EACH`]・ほかは 8 ビットに置いて
    /// 読む。[`zones`] が決める：描く範囲に依らない。[`conv_flat`]。M4 の単位 E2b）。feDisplacementMap では 2 つ目の入り（地図）、
    /// 照明では入りのこと（[`flat_box`]）で、照明は決まった色の α を 1 つの値で読むか（[`FLAT_ALL`]。[`light::flat`]）。
    /// feDisplacementMap のある並びでは、[`zones`] の頭から自分の番までの間だけ、どの種類でも値の元の印（[`disp::settle`]）。
    /// 自分の番のあとの色の段では、入りを 8 ビットに置いてから通すか（[`disp::F_LAID`]。feDisplacementMap の地図として読むときだけ）
    pub(crate) flat: u8,
    /// 遅れた値が通った端数の feOffset の数（[`FRAC_COUNT`] の欄：0・[`FRAC_ONE`]・[`FRAC_MANY`]）と、端数でずれた箱の画素が
    /// 欠ける側（[`FRAC_X0`] など）。値を通すだけのプリミティブが受け継ぐ（[`zones`] が決める）。sumie は整数でずらすが、Chrome は
    /// 端数でずらした決まった色を、端のモードで寄せる・折り返す feConvolveMatrix と、2 つ目の端数の feOffset・タイルの前で
    /// 8 ビットに置く：[`conv_flat`] が見る（M4 の単位 E2b）。最後の段の値が 0 でなければ、局所の面の最後の写しの重みも変わる
    /// （`plan::fx` の `FxGeo::copy`。ADR-246 (8)）
    pub(crate) vfrac: u8,
}

impl Plain for PlanPrim {}

/// [`PlanPrim`] の空の値。
const PRIM_ZERO: PlanPrim = PlanPrim {
    sub: PixelBox::EMPTY,
    zone: PixelBox::EMPTY,
    mid: PixelBox::EMPTY,
    crop: PixelBox::EMPTY,
    user: [0.0; 4],
    color: [0.0; 4],
    place: [0.0; 4],
    shift: [0; 2],
    vshift: [0; 2],
    tile: PixelBox::EMPTY,
    frac: [0.0; 2],
    inputs: [0; 2],
    d: [0; 2],
    r3: [0; 2],
    vsrc: NO_SLOT,
    slot: NO_SLOT,
    mid_slot: NO_SLOT,
    last: 0,
    aux: 0,
    bsrc: NO_SLOT,
    vdepth: 0,
    res: 0,
    vcost: 0,
    kind: K_EMPTY,
    linear: 0,
    vbase: V_EMPTY,
    vlinear: 0,
    user_ok: 0,
    freed: 0,
    clear: 1,
    spill: 0,
    pass: 0,
    paint_wrap: 0,
    vcross: 0,
    sample: 0,
    edge: 0,
    keep: 0,
    flat: 0,
    vfrac: 0,
};

/// [`PlanFilter`]・[`PlanPrim`]・[`Work`] の大きさ（見積もりが数える）。
pub(crate) const FILTER_BYTES: u64 = size_of::<PlanFilter>() as u64;
pub(crate) const PRIM_BYTES: u64 = size_of::<PlanPrim>() as u64;
pub(crate) const WORK_BYTES: u64 = size_of::<Work>() as u64;

// ---------------------------------------------------------------------------------------------------------------------
// 箱

/// 空の箱を [`PixelBox::EMPTY`] にそろえる（和に空の箱の端を入れない）。
fn norm(b: PixelBox) -> PixelBox {
    if b.is_empty() { PixelBox::EMPTY } else { b }
}

/// 交わり（空なら [`PixelBox::EMPTY`]）。
fn meet(a: PixelBox, b: PixelBox) -> PixelBox {
    norm(a.intersect(&b))
}

/// 箱 `inner` が箱 `outer` の内に収まるか（空の `inner` は収まる）。
fn contains(outer: &PixelBox, inner: &PixelBox) -> bool {
    inner.is_empty() || (outer.x0 <= inner.x0 && outer.y0 <= inner.y0 && inner.x1 <= outer.x1 && inner.y1 <= outer.y1)
}

/// 箱を軸ごとに広げる（空はそのまま）。
pub(crate) fn expand(b: PixelBox, rx: i64, ry: i64) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    PixelBox {
        x0: b.x0.saturating_sub(rx),
        y0: b.y0.saturating_sub(ry),
        x1: b.x1.saturating_add(rx),
        y1: b.y1.saturating_add(ry),
    }
}

/// 箱をずらす（空はそのまま）。
fn moved(b: PixelBox, d: [i64; 2]) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let [dx, dy] = d;
    PixelBox {
        x0: b.x0.saturating_add(dx),
        y0: b.y0.saturating_add(dy),
        x1: b.x1.saturating_add(dx),
        y1: b.y1.saturating_add(dy),
    }
}

/// 箱が点を含むか。
fn holds(b: &PixelBox, x: i64, y: i64) -> bool {
    x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1
}

/// 箱の幅の 3 回の箱の片側の届き（d が奇数なら 3·⌊d/2⌋、偶数なら 3·(d/2) − 1、1 以下なら 0）。
pub(crate) fn reach(d: u32) -> i64 {
    if d <= 1 {
        return 0;
    }
    let h = i64::from(d / 2);
    if d % 2 == 1 { h.saturating_mul(3) } else { h.saturating_mul(3).saturating_sub(1) }
}

/// 近くの画素を並べて読むプリミティブの片側の届き（x・y。ぼかしは 3 回の箱の届き、feMorphology は半径。ほかは 0）。
fn spread(p: &PlanPrim) -> (i64, i64) {
    match p.kind {
        K_BLUR => (reach(p.d[0]), reach(p.d[1])),
        K_MORPH => (i64::from(p.d[0]), i64::from(p.d[1])),
        _ => (0, 0),
    }
}

/// 近くの画素を並べて読むプリミティブが、軸ごとに行（列）の段を持つか（ぼかしは箱の幅が 2 以上、feMorphology は半径が 1 以上。
/// 両方の軸なら x の段を中の区画に置いてから y の段）。
fn passes(p: &PlanPrim) -> (bool, bool) {
    match p.kind {
        K_BLUR => (p.d[0] > 1, p.d[1] > 1),
        K_MORPH => (p.d[0] > 0, p.d[1] > 0),
        _ => (false, false),
    }
}

/// feMorphology の半径（プリミティブの座標系の画素）：Chrome 158 と同じに f32 で求める（ADR-212 (1)(a)）。f32 で読んだ値 `v`（木は f32 で
/// 表せる f64 で持つ）に、単位 `u`（objectBoundingBox なら箱の幅・高さ、ほかは 1）、描く変形の拡大 `s` の順に f32 で掛け、0.5 を
/// 足して切り捨て、[`MORPH_CAP`] で頭打ち（負・NaN は 0。ADR-198 (4)(d)）。f64 で掛けると、積がちょうど x.5 になる書き方（`2.1` の
/// 15 倍・箱の幅 100 の `0.145` など）で丸めの向きが Chrome と食い違う（E2a の 1 回目のレビュー）。0.5 を足すのは f64 で：f32 で
/// 足すと、積が 0.5 のすぐ下の f32（0.49999997）のときだけ和が 1.0 に丸まって半径が 1 になる（Chrome は 0。2 回目のレビュー）。
/// 単位 `u` は sumie の f64 の幾何の値を f32 に丸めたもの、倍率 `s` は格子なら描く変形の拡大、局所の面なら [`morph_scale`]
/// （Chrome の f32 の幾何との違いは ADR-212 (4)(g)）。回した要素の filter の層（局所の面）の中の filter は、どちらも外の層の
/// 倍率との比を掛けて求める（計画の段：`plan::fx` の `fx_geo`）。
fn morph_radius(v: f64, u: f64, s: f64) -> u32 {
    if v > 0.0 {
        let p = (v as f32) * (u as f32) * (s.abs() as f32);
        let r = (f64::from(p) + 0.5).floor();
        if r >= f64::from(MORPH_CAP) {
            MORPH_CAP
        } else if r > 0.0 {
            r as u32
        } else {
            0
        }
    } else {
        0
    }
}

/// feMorphology の半径に掛ける倍率（軸ごと）：描く変形 `m` の線形の部分を f32 に丸めた成分から、Chrome 158 と同じ式で求める
/// （回した・斜めの群の下の半径の丸めの向きを合わせる。ユーザーの判断。ADR-212 (1)(a)。式は Chrome の出力から割り出した）。使うのは
/// f32・f64 の四則と `sqrt` だけ（IEEE 754 で決まるので D1 は保たれる。積和は畳まない：`mul_add` を使わない）。幾何（面の
/// 大きさ・区域・ほかのプリミティブの拡大）は f64 のまま：
/// - b = c = 0 なら |a|・|d|
/// - ほかは、列の長さ sx = √(a² + b²)・sy = √(c² + d²)（f32）の逆数（f32）を列に掛けた残り R、その行列式（f64）で割った逆
///   R⁻¹（f32 に丸める）と、もとの行列の積の対角（f32 の積を f32 で足す）の絶対値。列の長さのままより 1 ulp ほど揺れ、積が
///   x.5 の前後の半径で丸めの向きが変わる
///
/// 列の長さ・逆数・行列式のどれかが 0 か有限でなければ None（呼び手は面の倍率を使う。Chrome の値は測っていない）。
pub(crate) fn morph_scale(m: &Transform) -> Option<[f32; 2]> {
    let (a, b, c, d) = (m.a as f32, m.b as f32, m.c as f32, m.d as f32);
    if b == 0.0 && c == 0.0 {
        return Some([a.abs(), d.abs()]);
    }
    let (sx, sy) = ((a * a + b * b).sqrt(), (c * c + d * d).sqrt());
    let (kx, ky) = (1.0 / sx, 1.0 / sy);
    let ok = |v: f32| v.is_finite() && v > 0.0;
    if !(ok(sx) && ok(sy) && ok(kx) && ok(ky)) {
        return None;
    }
    let (ra, rb, rc, rd) = (a * kx, b * kx, c * ky, d * ky);
    // f32 どうしの積は f64 でちょうど（24 ＋ 24 ビット）。引き算で 1 度だけ丸まる
    let det = f64::from(ra) * f64::from(rd) - f64::from(rb) * f64::from(rc);
    if !det.is_finite() || det == 0.0 {
        return None;
    }
    let ia = (f64::from(rd) / det) as f32;
    let ib = (-f64::from(rb) / det) as f32;
    let ic = (-f64::from(rc) / det) as f32;
    let id = (f64::from(ra) / det) as f32;
    let (x, y) = ((ia * a + ic * b).abs(), (ib * c + id * d).abs());
    if ok(x) && ok(y) { Some([x, y]) } else { None }
}

/// σ（描く座標系の画素）の箱の幅 d = ⌊σ·3·√(2π)/4 + 0.5⌋（σ は [`MAX_SIGMA`] で頭打ち。道具の `box_d` と同じ順）。
fn box_d(s: f64) -> u32 {
    let s = crate::math::min(s, MAX_SIGMA);
    let d = (s * 3.0 * (2.0 * core::f64::consts::PI).sqrt() / 4.0 + 0.5).floor();
    if d > 0.0 { d as u32 } else { 0 }
}

/// σ（描く座標系の画素）のぼかしの Chrome の要る範囲の片側 ⌈3σ⌉（σ は [`MAX_SIGMA`] で頭打ち。素通しの境 [`MIN_SIGMA`] 未満の
/// 軸は 0。Chrome 158 で σ 0.25〜3 と、片方の軸だけ 0.01〜0.0299・0.03〜0.2 を照らした境。M4 の単位 E1b の 6 回目・7 回目の
/// レビュー）。
fn bound3(s: f64) -> u32 {
    if s < MIN_SIGMA {
        return 0;
    }
    let v = (crate::math::min(s, MAX_SIGMA) * 3.0).ceil();
    if v > 0.0 { v as u32 } else { 0 }
}

/// 画素の箱 `b` を変形 `m` で写した 4 隅の外接矩形を外へ丸め、幾何の決まった箱で切る（空は空。写した座標が有限でなければ
/// 幾何の箱：大きい方へ倒す。局所の面の要る範囲・格子・出力の矩形。M4 の単位 D2b）。4 隅は (x0, y0)・(x1, y0)・(x0, y1)・
/// (x1, y1) の順に写し、最小と最大はその順にとる。
pub(crate) fn map_box(b: PixelBox, m: &Transform) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let (x0, y0, x1, y1) = (b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64);
    let ps = [
        m.apply(crate::geom::Point { x: x0, y: y0 }),
        m.apply(crate::geom::Point { x: x1, y: y0 }),
        m.apply(crate::geom::Point { x: x0, y: y1 }),
        m.apply(crate::geom::Point { x: x1, y: y1 }),
    ];
    if !ps.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return GEOM;
    }
    let (mut lx, mut ly, mut hx, mut hy) = (ps[0].x, ps[0].y, ps[0].x, ps[0].y);
    for p in ps.iter().skip(1) {
        lx = crate::math::min(lx, p.x);
        ly = crate::math::min(ly, p.y);
        hx = crate::math::max(hx, p.x);
        hy = crate::math::max(hy, p.y);
    }
    let lim = |v: f64| crate::math::clamp(v, -BOX, BOX);
    norm(PixelBox {
        x0: lim(lx).floor() as i64,
        y0: lim(ly).floor() as i64,
        x1: lim(hx).ceil() as i64,
        y1: lim(hy).ceil() as i64,
    })
}

/// 局所の面の要る範囲：描く座標系の要る範囲 `n` を描く先 → 局所の変形 `inv` で写した外接矩形を 1 画素広げ、幾何の箱で切る
/// （最後の写しの双線形が読む 4 画素はみなこの内。範囲について単調。M4 の単位 D2b）。
pub(crate) fn local_need(n: PixelBox, inv: &Transform) -> PixelBox {
    meet(expand(map_box(n, inv), 1, 1), GEOM)
}

/// 局所の面の Chrome の境の要る範囲：描く座標系の要る範囲 `n` を `inv` で写した外接矩形（[`local_need`] の 1 画素の余白なし）を
/// 幾何の箱で切る（何も折り返さないタイルの決めだけに使う。M4 の単位 E1b の 6 回目のレビュー）。
pub(crate) fn local_bound(n: PixelBox, inv: &Transform) -> PixelBox {
    meet(map_box(n, inv), GEOM)
}

/// 局所の面の、描く座標系の要る範囲 `n` のちょうどの範囲（[`local_bound`] の、写した座標を f32 に丸めてから外へ丸めるもの：90° の回転の
/// 丸めの残りで 1 画素外へ出ない。[`disp::settle`] が地図が届くかを決める。M4 の単位 E2c）。
pub(crate) fn local_edge(n: PixelBox, inv: &Transform) -> PixelBox {
    let f = |v: f64| f64::from(v as f32);
    let (x0, y0, x1, y1) = (n.x0 as f64, n.y0 as f64, n.x1 as f64, n.y1 as f64);
    let ps = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| inv.apply(crate::geom::Point { x, y }));
    if n.is_empty() || !ps.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return local_bound(n, inv);
    }
    let mut b = PixelBox::EMPTY;
    for p in ps {
        let lim = |v: f64| crate::math::clamp(f(v), -BOX, BOX);
        let (lo, hi) = ([lim(p.x).floor(), lim(p.y).floor()], [lim(p.x).ceil(), lim(p.y).ceil()]);
        b.x0 = b.x0.min(lo[0] as i64);
        b.y0 = b.y0.min(lo[1] as i64);
        b.x1 = b.x1.max(hi[0] as i64);
        b.y1 = b.y1.max(hi[1] as i64);
    }
    norm(b)
}

/// 出力の要る範囲の、余白も丸めの残りもないもの（[`disp::settle`] が、地図が届くかを決める。M4 の単位 E2c）。
#[derive(Clone, Copy)]
pub(crate) struct OutEdge {
    /// 描く先（外の格子）の要る範囲
    pub(crate) need: PixelBox,
    /// 局所の面の、局所 → 描く先 `r` とその逆 `inv`
    pub(crate) local: Option<[Transform; 2]>,
    /// 中身に要る範囲（プリミティブの座標系。中身を描く範囲はここで切られている）
    pub(crate) read: PixelBox,
}

impl OutEdge {
    /// プリミティブの座標系の要る範囲（局所の面は [`local_edge`]）。`cut` があれば、先に描く先の層をその箱（プリミティブの座標系）を写した
    /// 外接矩形で切る：Chrome の層の箱は、描く先の軸に平行な矩形。
    pub(crate) fn within(&self, cut: Option<PixelBox>) -> PixelBox {
        match (&self.local, cut) {
            (None, None) => self.need,
            (None, Some(c)) => meet(self.need, c),
            (Some([_, inv]), None) => local_edge(self.need, inv),
            (Some([r, inv]), Some(c)) => local_edge(meet(self.need, local_edge(c, r)), inv),
        }
    }
}

/// 局所の面の出力の矩形：最後の区域 `zone`（局所の画素）を 1 画素広げて局所 → 描く先の変形 `r` で写した外接矩形 ∩ 外の要る
/// 範囲 `need`（双線形で 0 でない値を持ちうる描く先の画素はみなこの内。M4 の単位 D2b）。余白は描く先で 0.5·σ_min(R) 画素
/// なので、R の条件数が 10¹¹ を超えるほどの斜め（頭打ちの後でも skewX(89.9999…°) の類）では丸めの誤差が余白を超え、端の
/// 薄い画素を落としうる（出力の矩形は計画が決めるので、全体と範囲で同じ。D2b1 の 2 回目のレビューの軽微）。
pub(crate) fn local_out(zone: PixelBox, r: &Transform, need: PixelBox) -> PixelBox {
    meet(map_box(expand(zone, 1, 1), r), need)
}

/// ユーザー単位の矩形 [x0, y0, x1, y1] を、軸に平行な変形 `m`（線形の部分は a・d だけ）で画素へ写して外へ丸め、幾何の決まった
/// 箱で切る。写した座標は外へ丸める前に f32 に丸める（Chrome の f32 の写しと同じく、整数の縁が変形の丸めの残り
/// （`hypot(cos, sin)` = 1 − 2⁻⁵³ の回転の列の長さ、viewBox の 10⁻¹⁵ のずらしなど）で 1 画素外へ出ない。D2b1 の 3 回目の
/// レビュー）。辺が整数の外へ [`EDGE_SLACK`] 画素までしか出ていなければ、その整数に置く（桁の切れた小数の領域・部分領域。M4 の
/// 共有の直し）。
fn to_px(r: [f64; 4], m: &Transform) -> PixelBox {
    norm(to_px_raw(r, m))
}

/// 部分領域と filter の領域の重なりが、これ以下の幅か高さなら重ならないとみる（ユーザー単位。2 の −20 乗。版に入る定数。Chrome 159 の
/// 出力：9.54e-7 は空、1.07e-6 は描く）。
const OVERLAP_MIN: f32 = 1.0 / 1_048_576.0;

/// ユーザー単位の矩形 2 つ（x・y・幅・高さ）が重なるか（辺が触れるだけなら重ならない）。Chrome と同じく、右と下の辺を f32 で足して
/// 比べる：`5.9 + 47.9` と `53.8` のように、書いた数の上では触れるだけの辺が、f32 の和では重なることがある。
fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    let [a, b] = [a, b].map(|[x, y, w, h]| [x, y, x + w, y + h]);
    let gap = |hi: f32, lo: f32| hi - lo > OVERLAP_MIN;
    gap(a[2], b[0]) && gap(b[2], a[0]) && gap(a[3], b[1]) && gap(b[3], a[1])
}

/// プリミティブ `p`（既定の部分領域は `base`：ユーザー単位の x0・y0・x1・y1）の部分領域が、型紙 `def` の領域と重ならないか。
fn apart(un: &Units, def: &crate::tree::filter::FilterDef, p: &Prim, base: Option<[f64; 4]>) -> bool {
    let own = base.map_or([0.0; 4], |u| [u[0], u[1], u[2] - u[0], u[3] - u[1]]);
    let own = un.single(def.prim_units, p.sub_pct, p.sub_set, p.sub, own);
    !overlaps(own, un.single(def.units, def.pct, 15, def.region, [0.0; 4]))
}

/// 型紙の `k` 番目のプリミティブの既定の部分領域：入力 `ins`（標準の入力を読まない）の部分領域の和（SVG 1.1 §15.7.3。なければ
/// None）と、その中に filter の領域と重なるもの（1）・重ならないもの（2）があるか。`at` は filter と型紙の頭の計画の番号。
fn union_of_inputs(
    prims: &[PlanPrim],
    ins: &[u32],
    at: [usize; 2],
    k: u32,
    budget: &Budget<'_>,
) -> Result<(Option<[f64; 4]>, u8), Error> {
    let [start, first] = at;
    let (mut acc, mut meets): (Option<[f64; 4]>, u8) = (None, 0);
    for &j in ins {
        budget.spend(cost::OP_STEP)?;
        // 後ろや自分を指す番号は読まない
        let o = prims.get(first.saturating_add(j as usize)).filter(|_| j < k);
        let Some(o) = o.and_then(|o| prims.get(start.saturating_add(o.res as usize))) else { continue };
        if o.user_ok == 0 {
            continue;
        }
        meets |= if o.user_ok == 1 { 1 } else { 2 };
        acc = Some(match acc {
            None => o.user,
            Some([x0, y0, x1, y1]) => [
                crate::math::min(x0, o.user[0]),
                crate::math::min(y0, o.user[1]),
                crate::math::max(x1, o.user[2]),
                crate::math::max(y1, o.user[3]),
            ],
        });
    }
    Ok((acc, meets))
}

/// 箱を画素に直すとき、整数からこれだけまでのはみ出し（外への丸め）と不足（内への丸め）を整数とみる（画素。版に入る定数。Chrome 159
/// の出力：領域・部分領域・タイルの折り返す矩形・照明の中身の箱のどれも、.0009 は整数、.0011 は次の画素。照明の中身の箱は
/// .00095 と .00105 でも：ADR-215 (3)(イ)）。
const EDGE_SLACK: f64 = 1e-3;

/// [`to_px`] の空を直さない箱（照明の中身の箱〔M4 の単位 E2d〕と、縮む面の中身の箱）。
pub(crate) fn to_px_raw(r: [f64; 4], m: &Transform) -> PixelBox {
    let (xa, xb) = (m.a * r[0] + m.e, m.a * r[2] + m.e);
    let (ya, yb) = (m.d * r[1] + m.f, m.d * r[3] + m.f);
    let lim = |v: f64| f64::from(crate::math::clamp(v, -BOX, BOX) as f32);
    let x0 = (lim(crate::math::min(xa, xb)) + EDGE_SLACK).floor();
    let x1 = (lim(crate::math::max(xa, xb)) - EDGE_SLACK).ceil();
    let y0 = (lim(crate::math::min(ya, yb)) + EDGE_SLACK).floor();
    let y1 = (lim(crate::math::max(ya, yb)) - EDGE_SLACK).ceil();
    PixelBox { x0: x0 as i64, y0: y0 as i64, x1: x1 as i64, y1: y1 as i64 }
}

/// ユーザー単位の矩形を [`to_px`] と同じに写し、内へ丸める（feTile のタイル：Chrome は入力の部分領域を内へ丸めた整数の矩形を
/// 折り返す。M4 の単位 E1b。辺が整数に [`EDGE_SLACK`] 画素まで足りなければ、その整数に置く）。
fn to_px_in(r: [f64; 4], m: &Transform) -> PixelBox {
    let (xa, xb) = (m.a * r[0] + m.e, m.a * r[2] + m.e);
    let (ya, yb) = (m.d * r[1] + m.f, m.d * r[3] + m.f);
    let lim = |v: f64| f64::from(crate::math::clamp(v, -BOX, BOX) as f32);
    let x0 = (lim(crate::math::min(xa, xb)) - EDGE_SLACK).ceil();
    let x1 = (lim(crate::math::max(xa, xb)) + EDGE_SLACK).floor();
    let y0 = (lim(crate::math::min(ya, yb)) - EDGE_SLACK).ceil();
    let y1 = (lim(crate::math::max(ya, yb)) + EDGE_SLACK).floor();
    norm(PixelBox { x0: x0 as i64, y0: y0 as i64, x1: x1 as i64, y1: y1 as i64 })
}

/// ずらしの頭打ち（画素。版に入る定数）：幾何の決まった箱の幅 + 1。中身（SourceGraphic・SourceAlpha）も前の結果（部分領域の内）も
/// 決まった箱（±2²²）の内にあり、部分領域の内の画素をこれだけずらして読む先はみな箱の外で透明なので、絵は変わらない
/// （源を filter の領域で切らないので、領域の幅では頭打ちにしない。M4 の単位 D2）。
const SHIFT_CAP: f64 = 2.0 * BOX + 1.0;

/// 端数のずらしを [`SHIFT_CAP`] に切ってから ⌊v + 0.5⌋ の整数にする（ADR-198 (3)）。
fn round_shift(v: f64) -> i64 {
    (cap_shift(v) + 0.5).floor() as i64
}

/// 端数のずらしを [`SHIFT_CAP`] に切る（NaN は 0。feDropShadow の影は端数のまま双線形で引く。M4 の単位 E1b）。
fn cap_shift(v: f64) -> f64 {
    if v.is_nan() { 0.0 } else { crate::math::clamp(v, -SHIFT_CAP, SHIFT_CAP) }
}

/// ユーザー単位の矩形を [`to_px`] と同じに写し、辺ごとに ⌊v + 0.5⌋ に丸める（要素を指す feImage の見える矩形と、部分領域 ∩ filter
/// の領域：Chrome は参照先を描く層をこの整数の箱で反エイリアスなしに切る。M4 の単位 E1c。ADR-209 (2)）。
fn to_px_round(r: [f64; 4], m: &Transform) -> PixelBox {
    let (xa, xb) = (m.a * r[0] + m.e, m.a * r[2] + m.e);
    let (ya, yb) = (m.d * r[1] + m.f, m.d * r[3] + m.f);
    let lim = |v: f64| (f64::from(crate::math::clamp(v, -BOX, BOX) as f32) + 0.5).floor();
    let x0 = lim(crate::math::min(xa, xb));
    let x1 = lim(crate::math::max(xa, xb));
    let y0 = lim(crate::math::min(ya, yb));
    let y1 = lim(crate::math::max(ya, yb));
    norm(PixelBox { x0: x0 as i64, y0: y0 as i64, x1: x1 as i64, y1: y1 as i64 })
}

/// 層のプリミティブ `prims`（後ろ向きの要る範囲 `needs`）の `from` 番目から、木のプリミティブ `a` の要素を指す feImage を探し、
/// その層の上限（部分領域（見える矩形で切ってある）∩ 要る範囲：[`zones`] の区域の上限と同じ）と、層の頭からの番号を返す
/// （なければ空と u32::MAX：層に何も描かない）。平らにする段は feImage の層を区間の順・プリミティブの順に並べるので、呼び手は
/// 見つけた番号の次を次の `from` にする（同じ型紙を 2 度使う連鎖では、同じ木のプリミティブが区間ごとに現れる。同じ要素の
/// 区間は外接矩形と表示の領域が同じなので、層を作るかの決めも同じ。M4 の単位 E1d）。プリミティブ 1 つに 1 歩を払う（M4 の
/// 単位 E1c）。
pub(crate) fn image_zone(
    prims: &[PlanPrim],
    needs: &[PixelBox],
    a: u32,
    from: u32,
    budget: &Budget<'_>,
) -> Result<(PixelBox, u32), Error> {
    let mut pay = Payer::new(budget, prims.len() as u64, cost::OP_STEP);
    for (j, (p, need)) in prims.iter().zip(needs).enumerate().skip(from as usize) {
        pay.step()?;
        if p.kind == K_ELEMENT && p.aux == a {
            return Ok((meet(p.sub, *need), u32::try_from(j).unwrap_or(u32::MAX)));
        }
    }
    Ok((PixelBox::EMPTY, u32::MAX))
}

/// data: の画像の feImage の写し方（[`PlanPrim::sample`]。Chrome 158 の絵から決めた。M4 の単位 E1c。ADR-209 (3)(c)）：
/// - [`SAMPLE_NEAR`]：プリミティブの座標系の画素への写しが整数の移動に近い（倍率が両方の軸とも 1 との差 [`NEAR_TOL`] 未満で、
///   置いた画像の左上が整数との差 [`NEAR_TOL`] 未満）。最近傍（元の画素の写し）
/// - [`SAMPLE_CUBIC`]：そうでなく、利用者の座標での倍率（部分領域に置いた大きさ ÷ 画像の大きさ。f32）が両方の軸とも 1 を
///   超える。Mitchell の三次
/// - [`SAMPLE_LINEAR`]：ほか。段の 3 線形
pub(crate) const SAMPLE_LINEAR: u8 = 0;
pub(crate) const SAMPLE_CUBIC: u8 = 1;
pub(crate) const SAMPLE_NEAR: u8 = 2;

/// 最近傍で写す窓（版に入る定数）：data: の画像の feImage（倍率の 1 との差・置き場の整数との差がこれ未満。Chrome 158 の絵では倍率
/// 1.0009999 と 0.9990000・ずれ 0.0009995 が最近傍、1.0010000 と 0.9989999・ずれ 0.0010033 が三次。ADR-209 (3)(c)）と、局所の面の
/// 最後の写し（f32 でこれ以下。[`copies_nearest`]。ADR-246 (8)）が同じ値を使う。
pub(crate) const NEAR_TOL: f64 = 0.001;

/// 局所の面の最後の写し（局所の画素 → 描く先の変形 `r`）を最近傍にするか：Chrome は、ほとんど整数の移動の写しでは、重みを取らずに
/// 元の画素をそのまま写す（重みを切り捨てると、整数のわずか手前に落ちた点で隣の画素が 1/16 混ざる）。倍率と 1 の差・傾き・
/// 局所の点 `at` の写り先と整数の差が、どれも f32 で [`NEAR_TOL`] 以下のとき。中身を読まない値の `at` は利用者の座標の原点
/// （ADR-246。Chrome 159 の照らし）。
pub(crate) fn copies_nearest(r: &Transform, at: crate::geom::Point) -> bool {
    let q = r.apply(at);
    let whole = |v: f64| v - (v + 0.5).floor();
    nearly_moves(r) && near_zero(whole(q.x)) && near_zero(whole(q.y))
}

/// f32 で [`NEAR_TOL`] 以下か。
fn near_zero(v: f64) -> bool {
    (v as f32).abs() <= NEAR_TOL as f32
}

/// 倍率と 1 の差・傾きが、どれも [`NEAR_TOL`] 以下か。
pub(crate) fn nearly_moves(r: &Transform) -> bool {
    near_zero(r.a - 1.0) && near_zero(r.b) && near_zero(r.c) && near_zero(r.d - 1.0)
}

/// [`copies_nearest`] の点が箱 `b` の中（辺の上も）の整数の点のどれかとしか決まらないとき、どの点でも最近傍か（`Some(true)`）・
/// どの点でも最近傍でないか（`Some(false)`）・点しだいか（`None`）。中身を読む値の点は、Chrome が写す層の左上で、中身の広がり・
/// 途中の値の箱・外の切り抜きで動く。
pub(crate) fn copies_nearest_in(r: &Transform, b: PixelBox) -> Option<bool> {
    if !nearly_moves(r) {
        return Some(false);
    }
    let ([x0, x1], [y0, y1]) = ([b.x0 as f64, b.x1 as f64], [b.y0 as f64, b.y1 as f64]);
    let (mut every, mut any) = (true, true);
    // 写した先と元の差は 1 次式なので、箱の中の端は角にある
    for (kx, ky, k) in [(r.a - 1.0, r.c, r.e), (r.b, r.d - 1.0, r.f)] {
        let lo = crate::math::min(kx * x0, kx * x1) + crate::math::min(ky * y0, ky * y1) + k;
        let hi = crate::math::max(kx * x0, kx * x1) + crate::math::max(ky * y0, ky * y1) + k;
        let t = (lo + 0.5).floor();
        every &= near_zero(lo - t) && near_zero(hi - t);
        any &= (hi + NEAR_TOL).floor() >= (lo - NEAR_TOL).ceil();
    }
    if every { Some(true) } else { (!any).then_some(false) }
}

/// 最近傍で写す data: の画像の feImage の、描く矩形の辺を整数へ寄せる幅（画素。版に入る定数。Chrome 158 の絵では、辺が整数から
/// 0.031 の内なら整数の辺として描き（はみ出しの列を描かず、欠けた列を全部描く）、0.032 からは覆いどおり。ADR-209 (3)(c)）。
pub(crate) const NEAR_EDGE: f64 = 1.0 / 32.0;

/// 最近傍で写す矩形の辺を、整数から [`NEAR_EDGE`] の内なら整数へ寄せる。
fn near_edge(v: f64) -> f64 {
    let r = (v + 0.5).floor();
    if (v - r).abs() <= NEAR_EDGE { r } else { v }
}

/// data: の画像の feImage の写し方を決める（`place` は置いた画像のプリミティブの座標系の画素の矩形、`iw`・`ih` は画像の大きさ、
/// `kx`・`ky` は利用者の座標での倍率。倍率と置き場は f32 に丸めて見る：Chrome の式は f32）。
fn raster_sample(place: [f64; 4], iw: f64, ih: f64, kx: f64, ky: f64) -> u8 {
    let r32 = |v: f64| f64::from(v as f32);
    let one = |v: f64| (r32(v) - 1.0).abs() < NEAR_TOL;
    let whole = |v: f64| {
        let v = r32(v);
        (v - (v + 0.5).floor()).abs() < NEAR_TOL
    };
    if one((place[2] - place[0]) / iw) && one((place[3] - place[1]) / ih) && whole(place[0]) && whole(place[1]) {
        SAMPLE_NEAR
    } else if r32(kx) > 1.0 && r32(ky) > 1.0 {
        SAMPLE_CUBIC
    } else {
        SAMPLE_LINEAR
    }
}

/// data: の画像を置く倍率（preserveAspectRatio の揃え `align`（0 は none）と、slice か。`kx`・`ky` は箱いっぱいの倍率）。
fn fit_scale(align: u8, slice: bool, kx: f64, ky: f64) -> (f64, f64) {
    if align == 0 {
        return (kx, ky);
    }
    let k = if slice { crate::math::max(kx, ky) } else { crate::math::min(kx, ky) };
    (k, k)
}

/// preserveAspectRatio の揃え方の番号（[`crate::tree::pattern::align_index`]。0 は none）の、余りを寄せる割合（x・y）。
fn align_frac(i: u8) -> (f64, f64) {
    match i {
        1 => (0.0, 0.0),
        2 => (0.5, 0.0),
        3 => (1.0, 0.0),
        4 => (0.0, 0.5),
        6 => (1.0, 0.5),
        7 => (0.0, 1.0),
        8 => (0.5, 1.0),
        9 => (1.0, 1.0),
        _ => (0.5, 0.5),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// プリミティブの f32 の表（計画の `fkernels`）

/// プリミティブの座標系と単位（M4 の単位 E2c〜E2e）：形を決める口（[`geometry`] が呼ぶ `shape`）と、f32 の表を作る口
/// （[`build_table`]）に渡す。[`geometry`] が作り、単位と領域を [`PlanPrim::place`]・[`PlanPrim::color`] に残すので、計画の FE は
/// 区間の要素に戻らずに [`PrimCx::of`] で同じ値を作れる（なので `shape` は `place`・`color` を書き換えない）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PrimCx {
    /// 利用者の座標 → プリミティブの座標系の画素（格子なら描く座標系、局所の面なら局所の画素。線形の部分は a・d だけで、0 でない
    /// 有限の数。反転なら負）。`m` と `ms` は頭打ちしない：f32 に丸めると 0 や ∞ になりうるので、表を作る側が確かめる
    pub(crate) m: Transform,
    /// 軸ごとの倍率の大きさ（[`morph_scale`] の Chrome の f32 の値を f64 で持つ。格子は `m` の拡大なので負にもなる）
    pub(crate) ms: [f64; 2],
    /// 数の単位（primitiveUnits）の原点 x・y と大きさ x・y（ユーザー単位。objectBoundingBox なら外接矩形、ほかは 0・0・1・1）
    pub(crate) unit: [f64; 4],
    /// filter の領域（ユーザー単位の x0・y0・x1・y1）
    pub(crate) region: [f64; 4],
    /// 自分の部分領域（ユーザー単位の x0・y0・x1・y1。filter の領域で切る前。空なら None）
    pub(crate) sub: Option<[f64; 4]>,
}

/// [`PrimCx`] の単位・領域・部分領域の値の絶対値の頭打ち（2¹⁰⁰）：領域の右下は有限の数の和があふれて ∞ になりうる（`width="1e308"`
/// の objectBoundingBox）ので、差も f32 に丸めた値も有限になる大きさに切る。
const CX_CAP: f64 = 1_267_650_600_228_229_401_496_703_205_376.0;

impl PrimCx {
    /// [`geometry`] が `q` に残した値と、同じ層の変形 `m`・倍率 `ms` から作る。
    pub(crate) fn of(q: &PlanPrim, m: &Transform, ms: [f64; 2]) -> PrimCx {
        let cap = |b: [f64; 4]| b.map(|v| crate::math::clamp(v, -CX_CAP, CX_CAP));
        PrimCx { m: *m, ms, unit: cap(q.place), region: cap(q.color), sub: (q.user_ok != 0).then_some(q.user).map(cap) }
    }
}

/// 表を作れなかったプリミティブの [`PlanPrim::aux`]（表の外：透明に描く）。
pub(crate) const TABLE_VOID: u32 = conv::CONV_VOID;

/// プリミティブ `p`（幾何が決めたもの）が計画の表 `fkernels` に持つ f32 の数（持たないものは 0）。見積もりと計画が同じ式で
/// 数え、描く段がこの数だけ切り出す：表を作れたなら**ちょうど**この数を積む（[`build_table`]）。幾何が決めた形だけで決め、
/// [`PlanPrim::aux`]（計画の FE が表の中の位置に置き換える）と、[`zones`] が決める値（区域・枠・`flat`：見積もりの中身の箱は計画
/// より広いことがある）には依らない。
pub(crate) fn table_len(p: &PlanPrim) -> u64 {
    match p.kind {
        K_CONV => u64::from(p.d[0]).saturating_mul(u64::from(p.d[1])).saturating_add(conv::CONV_HEAD as u64),
        K_DISP => disp::table_len(p),
        K_LIGHT => light::table_len(p),
        K_TURB => turb::table_len(p),
        _ => 0,
    }
}

/// [`build_table`] がプリミティブ `p` に払う手間の上限。
pub(crate) fn table_work(p: &PlanPrim) -> u64 {
    match p.kind {
        K_CONV => conv::build_work(u64::from(p.d[0]).saturating_mul(u64::from(p.d[1]))),
        K_DISP => disp::table_work(p),
        K_LIGHT => light::table_work(p),
        K_TURB => turb::table_work(p),
        _ => 0,
    }
}

/// プリミティブ `p`（[`PlanPrim::aux`] は木のプリミティブの番号）の f32 の表を、計画の表 `out` の後ろにちょうど [`table_len`] 個
/// 足す（計画の FE が、区域を決めたあとに呼ぶ）。作れなければ `false`（透明に描く）。数が合わないものも `false`：短い表を読むと
/// 後ろのプリミティブの表の値が混じるので、作れなかったものと同じに扱う。[`table_work`] の内を払う。
pub(crate) fn build_table(
    tree: &Tree,
    p: &PlanPrim,
    cx: &PrimCx,
    out: &mut MVec<'_, f32>,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    let at = out.len();
    let made = match p.kind {
        K_CONV => conv::build(tree, p.aux, (p.d[0] as usize).saturating_mul(p.d[1] as usize), out, budget)?,
        K_DISP => disp::build(tree, p, cx, out, budget)?,
        K_LIGHT => light::build(tree, p, cx, out, budget)?,
        K_TURB => turb::build(tree, p, cx, out, budget)?,
        _ => false,
    };
    Ok(made && out.len().saturating_sub(at) as u64 == table_len(p))
}

/// 計画の表 `tables` の中の、プリミティブ `p` の表（作れなかったもの・足りないものは None）。
fn table_of<'t>(tables: &'t [f32], p: &PlanPrim) -> Option<&'t [f32]> {
    if p.aux == TABLE_VOID {
        return None;
    }
    let at = p.aux as usize;
    tables.get(at..at.saturating_add(usize::try_from(table_len(p)).ok()?))
}

// ---------------------------------------------------------------------------------------------------------------------
// 幾何（計画と見積もり）

/// 連鎖の続く url の filter の SourceAlpha（前の区間の結果の α）を作る色の段の番号（[`PlanPrim::aux`]。木のプリミティブの番号で
/// ない：[`color::build_op`] が α だけを残す行列にする。M4 の単位 E1d。ADR-210 (1)）。
pub(crate) const ALPHA_OP: u32 = u32::MAX;

/// filter の層（頭の使い `fuse` と、続く区間の使い：[`crate::tree::FilterUse::segs`]）の幾何：最後の url の filter の区間の領域
/// （画素。url の filter の区間がなければ限りなし）を返し、プリミティブを `prims` に、入力を `inputs` に足す（入力の範囲は
/// `inputs` の中の位置）。`m` は利用者の座標 → 描く座標系の画素の軸に平行な変形、`ms` は feMorphology の半径に掛ける倍率
/// （軸ごと。格子は `m` の拡大、局所の面は [`morph_scale`]。大きさだけを使う）。区間が 1 つだけで領域が空なら何も足さずに空を
/// 返す。
///
/// 区間は並びの順に 1 つの連鎖にする（Chrome 158 と同じ。M4 の単位 E1d。ADR-210 (1)）：
/// - url の filter の区間：領域と既定の部分領域（と feTile が標準の入りを読むときのタイル）は自分の型紙のもの（要素の外接矩形
///   から。前の区間の結果の箱ではない）。SourceGraphic は前の区間の結果（最初の区間は中身。前の区間の領域で切ってあり、
///   自分の領域では切らない）、SourceAlpha は前の区間の結果の α（[`ALPHA_OP`] の色の段を区間の頭に足す。前に url の filter の
///   区間がなければ中身の α：頭に畳んだ CSS の色の関数は α を変えないか、型紙が SourceAlpha を読まない。ADR-207 (8)）
/// - CSS の型紙の区間：前の区間の結果の続き。部分領域は限りなし（ぼかしは url の filter の領域の外へも広がる）。色の空間は、
///   いちばん近い前の url の filter の区間の結果の空間（最後のプリミティブの空間。feFlood と feImage は sRGB）で、なければ sRGB
///   （Chrome と同じ。ADR-207 (17)・ADR-248 (2)。平らにする段が飛ばした url の filter は空間を変えない：ADR-210 (3)）
pub(crate) fn geometry(
    tree: &Tree,
    fuse: u32,
    m: &Transform,
    ms: [f64; 2],
    prims: &mut MVec<'_, PlanPrim>,
    inputs: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    budget.spend(cost::FILTER_PRIM)?;
    let uses = tree.fuses.as_slice();
    let Some(head) = uses.get(fuse as usize).copied() else { return Ok(PixelBox::EMPTY) };
    let finite = m.a.is_finite() && m.d.is_finite() && m.e.is_finite() && m.f.is_finite();
    if !finite || m.a == 0.0 || m.d == 0.0 {
        return Ok(PixelBox::EMPTY);
    }
    let all_prims = tree.prims.as_slice();
    let all_inputs = tree.prim_inputs.as_slice();
    let all_nums = tree.prim_nums.as_slice();
    let start = prims.len();
    let (sx, sy) = (m.a, m.d);
    // 番号は連鎖の頭から（u32 に入る：プリミティブの数は容量の内）
    let rel = |at: usize| u32::try_from(at.saturating_sub(start)).unwrap_or(NO_SLOT);
    // 区間の数（頭でない使いを渡されたら、その 1 つだけ）。どの区間もプリミティブを 1 つ以上持つ（プリミティブのない型紙は、
    // 並びが url 1 つだけのときだけ使いになる）ので、輪の歩みはプリミティブの払いの内
    let segs = head.segs.max(1);
    let mut region = GEOM;
    // 今までの区間の結果の色の空間（1 なら linearRGB）と、url の filter の区間があったか
    let mut sp = 0u8;
    let mut had_url = false;
    // SourceGraphic が汚れた値か（[`crate::tree::filter::Prim::taint`]。頭の区間は同じ並びの前の層の結果から）
    let mut dirty = head.dirty != 0;
    for s in 0..segs {
        let Some(fu) = uses.get(fuse.saturating_add(s) as usize).copied() else { break };
        let Some(d) = tree.filters.as_slice().get(fu.def as usize).copied() else { break };
        let def = d;
        // 外接矩形（objectBoundingBox。幅か高さが 0 なら filter の領域だけは解けない）と表示の領域（userSpaceOnUse の %）で単位を解く
        let un = Units::new(fu.bbox, fu.vp, fu.vp_known != 0);
        let (bw, bh) = un.obb_size();
        let css = d.kind == FILTER_CSS;
        // filter の領域（CSS の関数だけの型紙は限りなし。ADR-198 (4)(b)）。領域が解けない url の filter：並びが url 1 つだけなら
        // 要素を描かない。2 つ以上の並びでは平らにする段が除いた（来ない。来ても飛ばす：ADR-210 (3)）
        let (fr, fr_user) = if css {
            (GEOM, [0.0; 4])
        } else {
            match un.region(&def) {
                Some(u) => (to_px(u, m), u),
                None if segs == 1 => return Ok(PixelBox::EMPTY),
                None => continue,
            }
        };
        if fr.is_empty() && segs == 1 {
            return Ok(PixelBox::EMPTY);
        }
        // 入力の読み替え：SourceGraphic は前の区間の最後のプリミティブへ。前のプリミティブの番号は、区間の頭から k 番目の計画の
        // プリミティブの `res`（木の k 番の結果の番号）で引く（feDropShadow を広げてもずれない。M4 の単位 E1b）
        let seg = prims.len();
        let src = if seg > start { rel(seg.saturating_sub(1)) } else { IN_SOURCE_GRAPHIC };
        // SourceAlpha：前に url の filter の区間があれば、前の区間の結果の α（α だけを残す色の段を足して読む。Chrome 158 の絵は、
        // 前の結果に `0 0 0 1 0` の行だけの feColorMatrix を掛けて読む形と画素まで同じ）
        let mut alpha = IN_SOURCE_ALPHA;
        if !css && had_url && def.reads & crate::tree::filter::READS_ALPHA != 0 && seg > start {
            alpha_prim(prims, inputs, (start, src), sp, budget)?;
            alpha = rel(prims.len().saturating_sub(1));
        }
        let first = prims.len();
        for k in 0..d.prims[1] {
            budget.spend(cost::FILTER_PRIM)?;
            let Some(p) = all_prims.get(d.prims[0].saturating_add(k) as usize).copied() else { break };
            let i0 = p.inputs[0] as usize;
            let ins = all_inputs.get(i0..i0.saturating_add(p.inputs[1] as usize)).unwrap_or(&[]);
            let n0 = p.nums[0] as usize;
            let nums = all_nums.get(n0..n0.saturating_add(p.nums[1] as usize)).unwrap_or(&[]);
            let num = |s: usize| nums.get(s).copied().unwrap_or(0.0);
            // 前のプリミティブ j の結果の計画の番号（filter の頭から。後ろや自分を指す番号は読まれない番号にする）
            let map = |prims: &MVec<'_, PlanPrim>, j: u32| -> u32 {
                if j >= k {
                    return NO_SLOT.saturating_sub(2);
                }
                prims.get(first.saturating_add(j as usize)).map_or(NO_SLOT.saturating_sub(2), |o| o.res)
            };
            let in_at = u32::try_from(inputs.len()).map_err(|_| budget.too_large())?;
            // 入りの層の箱（1 つ目・2 つ目・和。[`disp::layer`] が自分の箱を決める）
            let mut boxes = [PixelBox::EMPTY; 3];
            for (n, &j) in ins.iter().enumerate() {
                let at = match j {
                    IN_SOURCE_GRAPHIC => src,
                    IN_SOURCE_ALPHA => alpha,
                    _ => map(prims, j),
                };
                inputs.push(at)?;
                disp::note(&mut boxes, n, disp::box_at(prims.as_slice(), start, at));
            }
            let mut q = PRIM_ZERO;
            q.inputs = [in_at, u32::try_from(ins.len()).map_err(|_| budget.too_large())?];
            // CSS の型紙の区間の色の空間は、今までの区間の結果の空間
            let linear = if css { sp } else { p.linear };
            q.linear = linear;
            // 部分領域の x・y・幅・高さ（ユーザー単位。filter の領域で切る前。要素を指す feImage の中身の写し。M4 の単位 E1c）
            let mut sub_user = [0.0f64; 4];
            // 部分領域：既定は入力の部分領域の和。入力がない・標準の入力を読むもの・feTile は filter の領域（SVG 1.1 §15.7.3）。
            // 書いた x・y・width・height だけを置き換える（ADR-198 (4)(b)）
            if css {
                q.sub = GEOM;
            } else {
                let std_in = ins.is_empty()
                    || p.kind == P_TILE
                    || ins.iter().any(|&j| j == IN_SOURCE_GRAPHIC || j == IN_SOURCE_ALPHA);
                let (base, meets) = if std_in {
                    (Some(fr_user), 0)
                } else {
                    union_of_inputs(prims.as_slice(), ins, [start, first], k, budget)?
                };
                let [x, y, w, h] = un.sub(&def, &p, base);
                sub_user = [x, y, w, h];
                if w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite() && (x + w).is_finite() && (y + h).is_finite() {
                    q.user = [x, y, x + w, y + h];
                    // 部分領域と filter の領域がユーザー単位で交わらなければ、同じ画素に掛かっていても空（feTile のほか。M4 の共有の直し）
                    // 1 つも書かなければ、受け継いだ矩形の決めを引き継ぐ（f64 の辺から幅を引き直すと、f32 の和で 1 目盛りだけ重なる矩形が離れる）
                    let kept = p.sub_set == 0 && (meets & 1 != 0 || (meets != 0 && ins.len() == 1));
                    let off = if kept { meets & 1 == 0 } else { apart(&un, &def, &p, base) };
                    q.user_ok = if off { 2 } else { 1 };
                    q.sub = if p.kind != P_TILE && off { PixelBox::EMPTY } else { meet(to_px(q.user, m), fr) };
                }
            }
            // 数：objectBoundingBox の primitiveUnits は箱の幅・高さを掛け、描く変形の拡大を掛ける（σ は大きさ、ずらしは符号つき）
            let (ux, uy) = if d.prim_units == UNITS_OBB { (bw, bh) } else { (1.0, 1.0) };
            // σ（負の軸は 0。NaN は 0。ADR-198 (2)）
            let sig = |v: f64, u: f64, s: f64| {
                let v = if v > 0.0 { v * u * s.abs() } else { 0.0 };
                if v.is_nan() { 0.0 } else { v }
            };
            match p.kind {
                P_FLOOD => {
                    q.kind = K_FLOOD;
                    q.color = p.color;
                }
                P_OFFSET => {
                    q.kind = K_SHIFT;
                    // 積（f64）を 1 度だけ f32 に丸めてから整数へ丸める（桁の切れた小数の .49999999 は .5。値・単位・倍率を 1 つずつ
                    // f32 で掛ける feMorphology の半径とは違う。M4 の共有の直し）
                    let whole = |v: f64| round_shift(f64::from(v as f32));
                    q.shift = [whole(num(0) * ux * sx), whole(num(1) * uy * sy)];
                    // 何も折り返さないタイルを決める Chrome の境は端数のずらしのまま（[`Back::Bound`]。E1b の 7 回目のレビュー）
                    q.frac = [cap_shift(num(0) * ux * sx), cap_shift(num(1) * uy * sy)];
                }
                P_MERGE => {
                    q.kind = match ins.len() {
                        0 => K_EMPTY,
                        1 => K_SHIFT,
                        _ => K_MERGE,
                    };
                }
                P_COLOR_MATRIX | P_COMPONENT_TRANSFER if ins.len() == 1 => {
                    q.kind = K_COLOR;
                    q.clear = u8::from(color::keeps_clear(tree, &p));
                    q.aux = d.prims[0].saturating_add(k);
                }
                P_BLUR => {
                    // 文法が壊れていれば入力のまま。負の軸は 0。両方の軸とも素通しの境 [`MIN_SIGMA`] 未満（0 を含む）なら入力の
                    // まま（ADR-198 (2)・ADR-207 (22)）
                    let (gx, gy) = (sig(num(0), ux, sx), sig(num(1), uy, sy));
                    if p.bad & 1 != 0 || !(gx >= MIN_SIGMA || gy >= MIN_SIGMA) || ins.len() != 1 {
                        q.kind = if ins.len() == 1 { K_SHIFT } else { K_EMPTY };
                    } else {
                        q.kind = K_BLUR;
                        q.d = [box_d(gx), box_d(gy)];
                        q.r3 = [bound3(gx), bound3(gy)];
                    }
                }
                // feMorphology（M4 の単位 E2a。ADR-212）：半径は軸ごとに丸める。壊れた文法・両方の軸が 0 なら入力のまま、片方が 0 なら
                // その軸だけ入力のまま（壊れた文法では数が既定の 0 のままなので、`bad` の確かめは重ねた守り）。operator は erode が
                // 既定（木の言葉の順：erode・dilate）
                P_MORPHOLOGY if ins.len() == 1 => {
                    let (rx, ry) = (morph_radius(num(0), ux, ms[0]), morph_radius(num(1), uy, ms[1]));
                    if p.bad & 1 != 0 || (rx == 0 && ry == 0) {
                        q.kind = K_SHIFT;
                    } else {
                        q.kind = K_MORPH;
                        q.d = [rx, ry];
                        q.aux = if p.modes.first().copied().unwrap_or(0) == 1 { MORPH_DILATE } else { 0 };
                    }
                }
                // feConvolveMatrix（M4 の単位 E2b。ADR-213）：形（order・target）を木の数から決める（透明に描く形は空）。核は
                // プリミティブの座標系の画素にそのまま当てる（拡大・反転でも大きさと向きを変えない）。核の値は計画の FE が計画の
                // 表に作る（[`conv::build`]。ここでは読まない：手間はプリミティブ 1 つの決まった分）
                P_CONVOLVE if ins.len() == 1 => match conv::shape(&p, nums) {
                    Some([ox, oy, tx, ty]) => {
                        q.kind = K_CONV;
                        q.d = [ox, oy];
                        q.r3 = [tx, ty];
                        q.aux = d.prims[0].saturating_add(k);
                        q.edge = p.modes.first().copied().unwrap_or(0);
                        q.keep = p.modes.get(1).copied().unwrap_or(0);
                        q.color = [conv::bias_of(nums), 0.0, 0.0, 0.0];
                        // duplicate・wrap の端の矩形：部分領域 ∩ filter の領域を内へ丸める（出る箱は外へ丸めたまま）。空なら
                        // 入りをどこも透明として読む（preserveAlpha でない正の bias だけが部分領域を塗る。Chrome 158 で照らした
                        // 形。ADR-213 (3)）
                        if conv::bounded(&q) {
                            q.tile = if q.user_ok != 0 && !css {
                                meet(to_px_in(q.user, m), to_px_in(fr_user, m))
                            } else {
                                PixelBox::EMPTY
                            };
                        }
                    }
                    None => q.kind = K_EMPTY,
                },
                // 汚れた地図の feDisplacementMap は `in` をそのまま通す（M4 の単位 E2c）
                P_DISPLACEMENT if ins.len() == 2 && tainted(p.taint >> TAINT_MAP, dirty) => {
                    disp::through(&mut q);
                }
                // feDisplacementMap・照明・feTurbulence（M4 の単位 E2c・E2d・E2e）：形は各単位の `shape` が決める（[`shape_later`]）
                P_DISPLACEMENT | P_DIFFUSE | P_SPECULAR | P_TURBULENCE => {
                    q.aux = d.prims[0].saturating_add(k);
                    q.color = fr_user;
                    shape_later(&p, nums, (m, ms), (&un, d.prim_units), &mut q);
                    // E2c：中身の箱（[`disp::settle`] が、中身を置く層の箱に使う）
                    if q.kind == K_DISP {
                        let [x, y, w, h] = un.frame(UNITS_OBB);
                        let near = if w > 0.0 { to_px([x, y, x + w, y + h], m) } else { PixelBox::EMPTY };
                        let boxes = (light::content_box(tree, fuse, m), disp::alone(tree, fuse));
                        disp::content(&mut q, boxes, near);
                    }
                }
                // 2 つの入りを重ねる（M4 の単位 E1b）。arithmetic の k1〜k4 は f32 で読んだ有限の値（壊れた値は既定の 0）
                P_COMPOSITE | P_BLEND if ins.len() == 2 => {
                    q.kind = K_MIX;
                    let w = u32::from(p.modes.first().copied().unwrap_or(0));
                    q.aux = if p.kind == P_BLEND { MIX_BLEND.saturating_add(w) } else { w };
                    if p.kind == P_COMPOSITE {
                        q.color = [num(0), num(1), num(2), num(3)];
                    }
                }
                // タイル：入力の部分領域を内へ丸めた矩形を折り返す（SourceGraphic・SourceAlpha は filter の領域。M4 の単位 E1b）。
                // 矩形は filter の領域で切らない：領域の外の所は入力が透明のまま周期に入る（Chrome 158 で照らした形。ADR-208 (4)(b)）
                P_TILE if ins.len() == 1 => {
                    q.kind = K_TILE;
                    let t = match ins.first().copied() {
                        Some(IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA) => (!css).then_some(fr_user),
                        Some(j) if j < k => prims
                            .get(start.saturating_add(map(prims, j) as usize))
                            .filter(|o| o.user_ok != 0)
                            .map(|o| o.user),
                        _ => None,
                    };
                    q.tile = t.map_or(PixelBox::EMPTY, |u| to_px_in(u, m));
                    q.spill = u8::from(!contains(&fr, &q.tile));
                }
                // feDropShadow：計画の 3 つのプリミティブに広げる（入力のぼかし（限りなし。σ が両方の軸とも [`MIN_SIGMA`] 未満なら
                // 素通し）・影（限りなし）・影と入力の feMerge（feDropShadow の部分領域）。壊れた stdDeviation・dx・dy は既定の値の
                // まま。M4 の単位 E1b）
                P_DROP_SHADOW if ins.len() == 1 => {
                    let orig = inputs.get(in_at as usize).copied().unwrap_or(IN_SOURCE_GRAPHIC);
                    let (gx, gy) = (sig(num(2), ux, sx), sig(num(3), uy, sy));
                    let mut b = PRIM_ZERO;
                    b.inputs = [in_at, 1];
                    b.linear = linear;
                    b.sub = GEOM;
                    if gx >= MIN_SIGMA || gy >= MIN_SIGMA {
                        b.kind = K_BLUR;
                        b.d = [box_d(gx), box_d(gy)];
                        b.r3 = [bound3(gx), bound3(gy)];
                    } else {
                        b.kind = K_SHIFT;
                    }
                    prims.push(b)?;
                    let s_at = u32::try_from(inputs.len()).map_err(|_| budget.too_large())?;
                    inputs.push(rel(prims.len().saturating_sub(1)))?;
                    let mut s = PRIM_ZERO;
                    s.inputs = [s_at, 1];
                    s.linear = linear;
                    s.sub = GEOM;
                    s.kind = K_SHADOW;
                    s.color = p.color;
                    if d.kind == FILTER_CSS {
                        s.aux = SHADOW_RAW;
                    }
                    // CSS の drop-shadow() は要素の座標で下へ丸めてから描く変形の拡大を掛ける（Chrome 158 で照らした形）
                    let (ox, oy) =
                        if d.kind == FILTER_CSS { (num(0).floor(), num(1).floor()) } else { (num(0), num(1)) };
                    s.frac = [cap_shift(ox * ux * sx), cap_shift(oy * uy * sy)];
                    prims.push(s)?;
                    let m_at = u32::try_from(inputs.len()).map_err(|_| budget.too_large())?;
                    inputs.push(rel(prims.len().saturating_sub(1)))?;
                    inputs.push(orig)?;
                    q.inputs = [m_at, 2];
                    q.kind = K_MERGE;
                    q.aux = MERGE_SHADOW;
                }
                // 要素を指す feImage（M4 の単位 E1c。ADR-209 (1)(2)）：描く段が filter の中身のあとに参照先を描いた層を読む。
                // 区域の元は、部分領域 ∩ filter の領域（ユーザー単位の実数のまま交わりを取る）と見える矩形（型紙の座標系の矩形を
                // 中身の写しで写したもの：部分領域の原点へのずらしか、% の長さのある参照先は表示の領域 → 部分領域の写し。
                // `tree::filter::image_map`。marker を付けた図形のある型紙は切らない）を、どちらも画素へ写して辺ごとに
                // 四捨五入した箱（Chrome は参照先を描く層をこの整数の箱で反エイリアスなしに切る：ほかのプリミティブのように外へ
                // 丸めない）
                P_IMAGE
                    if !css
                        && tree
                            .templates
                            .as_slice()
                            .get(p.image as usize)
                            .is_some_and(|t| t.kind == crate::tree::TEMPLATE_IMAGE) =>
                {
                    q.kind = K_ELEMENT;
                    q.aux = d.prims[0].saturating_add(k);
                    if q.user_ok != 0 {
                        let [ux0, uy0, ux1, uy1] = q.user;
                        let c = [
                            crate::math::max(ux0, fr_user[0]),
                            crate::math::max(uy0, fr_user[1]),
                            crate::math::min(ux1, fr_user[2]),
                            crate::math::min(uy1, fr_user[3]),
                        ];
                        q.sub =
                            if c[0] < c[2] && c[1] < c[3] { meet(q.sub, to_px_round(c, m)) } else { PixelBox::EMPTY };
                    }
                    if let Some(t) = tree.templates.as_slice().get(p.image as usize) {
                        match crate::tree::filter::image_map(sub_user, t) {
                            // 写しが作れない層は平らにする段が並べない（何も描かない）
                            None => q.sub = PixelBox::EMPTY,
                            Some(im) if t.vis_all == 0 => {
                                let r = t.region;
                                let v =
                                    [im.a * r[0] + im.e, im.d * r[1] + im.f, im.a * r[2] + im.e, im.d * r[3] + im.f];
                                q.sub = meet(q.sub, to_px_round(v, m));
                            }
                            Some(_) => {}
                        }
                    }
                }
                // data: の画像の feImage（M4 の単位 E1c。ADR-209 (3)）：部分領域に preserveAspectRatio で置き、描く矩形（置いた
                // 画像 ∩ 部分領域 ∩ filter の領域。実数のまま）の縁は覆いを掛ける。区域の元は描く矩形を外へ丸めた箱
                P_IMAGE if !css && q.user_ok != 0 => {
                    if let Some(img) = tree.images.as_slice().get(p.raster as usize).filter(|i| i.w > 0 && i.h > 0) {
                        let (iw, ih) = (f64::from(img.w), f64::from(img.h));
                        let [ux0, uy0, ux1, uy1] = q.user;
                        let (w, h) = (ux1 - ux0, uy1 - uy0);
                        let align = p.modes.first().copied().unwrap_or(5);
                        let slice = p.modes.get(1).copied().unwrap_or(0) != 0;
                        let (kx, ky) = fit_scale(align, slice, w / iw, h / ih);
                        let (pw, ph) = (iw * kx, ih * ky);
                        let (fx, fy) = if align == 0 { (0.0, 0.0) } else { align_frac(align) };
                        let (px0, py0) = (ux0 + (w - pw) * fx, uy0 + (h - ph) * fy);
                        let (px1, py1) = (px0 + pw, py0 + ph);
                        let dx0 = crate::math::max(crate::math::max(px0, ux0), fr_user[0]);
                        let dy0 = crate::math::max(crate::math::max(py0, uy0), fr_user[1]);
                        let dx1 = crate::math::min(crate::math::min(px1, ux1), fr_user[2]);
                        let dy1 = crate::math::min(crate::math::min(py1, uy1), fr_user[3]);
                        let (tx, ty) = (|x: f64| m.a * x + m.e, |y: f64| m.d * y + m.f);
                        let place = [tx(px0), ty(py0), tx(px1), ty(py1)];
                        let (xa, xb, ya, yb) = (tx(dx0), tx(dx1), ty(dy0), ty(dy1));
                        let draw = [
                            crate::math::min(xa, xb),
                            crate::math::min(ya, yb),
                            crate::math::max(xa, xb),
                            crate::math::max(ya, yb),
                        ];
                        let finite = place.iter().chain(draw.iter()).all(|v| v.is_finite());
                        if finite && dx1 > dx0 && dy1 > dy0 && place[0] != place[2] && place[1] != place[3] {
                            q.kind = K_RASTER;
                            q.aux = d.prims[0].saturating_add(k);
                            q.place = place;
                            q.sample = raster_sample(place, iw, ih, kx, ky);
                            q.edge = disp::torn([(dx0, dx1, px0, px1, kx), (dy0, dy1, py0, py1, ky)]);
                            // 整数の移動に近い写しは、描く矩形の辺を整数へ寄せる（[`NEAR_EDGE`]）
                            q.color = if q.sample == SAMPLE_NEAR { draw.map(near_edge) } else { draw };
                            q.sub = meet(q.sub, to_px([dx0, dy0, dx1, dy1], m));
                        }
                    }
                }
                _ => q.kind = K_EMPTY,
            }
            // 入りを通す種類は入り 1 つだけ（2 つのものは、形を決める所が `inputs` の数を 1 にすれば 1 つ目を通せる）
            if q.kind == K_SHIFT && q.inputs[1] != 1 {
                q.kind = K_EMPTY;
            }
            disp::layer(p.kind, &mut q, &boxes);
            prims.push(q)?;
            // 木の k 番の結果の番号を、区間の頭から k 番目のプリミティブに置く（計画のプリミティブは木のものより少なくない）
            let r = rel(prims.len().saturating_sub(1));
            if let Some(o) = prims.get_mut(first.saturating_add(k as usize)) {
                o.res = r;
            }
        }
        dirty |= filter_tainted(&d, all_prims, dirty, sp);
        if !css {
            region = fr;
            had_url = true;
            sp = result_space(&d, all_prims);
        }
    }
    Ok(region)
}

/// 前の区間の結果（計画の番号 `src`。連鎖の頭 `start` から）の α だけを残す色の段を、空間 `linear` で足す（[`geometry`] の
/// 積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn alpha_prim(
    prims: &mut MVec<'_, PlanPrim>,
    inputs: &mut MVec<'_, u32>,
    (start, src): (usize, u32),
    linear: u8,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    budget.spend(cost::FILTER_PRIM)?;
    let in_at = u32::try_from(inputs.len()).map_err(|_| budget.too_large())?;
    inputs.push(src)?;
    let mut q = PRIM_ZERO;
    q.inputs = [in_at, 1];
    q.linear = linear;
    q.sub = GEOM;
    q.kind = K_COLOR;
    q.clear = 1;
    q.aux = ALPHA_OP;
    q.zone = disp::box_at(prims.as_slice(), start, src);
    prims.push(q)
}

/// feDisplacementMap・照明・feTurbulence の形を決める（[`geometry`] の積み上げの枠を小さくするため分ける。木の番号・filter の
/// 領域・部分領域は `q` に入れて渡し、数の単位（`un` の [`Units::frame`]）はここで `q` に入れる）。入りの数が合わなければ
/// 描かない。
#[inline(never)]
fn shape_later(p: &Prim, nums: &[f64], (m, ms): (&Transform, [f64; 2]), (un, units): (&Units, u8), q: &mut PlanPrim) {
    q.place = un.frame(units);
    let cx = PrimCx::of(q, m, ms);
    match (p.kind, q.inputs[1]) {
        // E2c：feDisplacementMap
        (P_DISPLACEMENT, 2) => {
            disp::shape(p, nums, &cx, q);
        }
        // E2d：照明
        (P_DIFFUSE | P_SPECULAR, 1) => light::shape(p, nums, &cx, q),
        // E2e：feTurbulence
        (P_TURBULENCE, _) => turb::shape(p, nums, &cx, q),
        _ => q.kind = K_EMPTY,
    }
}

/// [`geometry`] の手間の上限（プリミティブ `n` 個・入力 `inputs` 個。表に足す分も）。
pub(crate) const fn geometry_work(n: u64, inputs: u64) -> u64 {
    cost::FILTER_PRIM
        .saturating_add(n.saturating_mul(cost::FILTER_PRIM.saturating_add(push_cost(PRIM_BYTES))))
        .saturating_add(inputs.saturating_mul(cost::OP_STEP.saturating_add(push_cost(4))))
}

/// `MVec::push` 1 回の手間（`mem` の式と同じ）。
const fn push_cost(size: u64) -> u64 {
    cost::OP_STEP.saturating_add(cost::copy(size))
}

// ---------------------------------------------------------------------------------------------------------------------
// 後ろ向き・前向き・区画

/// 後ろ向きの要る範囲の置き場（計画と見積もりは箱の並び、描く段は [`Work`] の並び）。
pub(crate) trait NeedArr {
    fn need(&self, i: usize) -> PixelBox;
    fn set_need(&mut self, i: usize, b: PixelBox);
}

impl NeedArr for [PixelBox] {
    fn need(&self, i: usize) -> PixelBox {
        self.get(i).copied().unwrap_or(PixelBox::EMPTY)
    }

    fn set_need(&mut self, i: usize, b: PixelBox) {
        if let Some(x) = self.get_mut(i) {
            *x = b;
        }
    }
}

impl NeedArr for [Work] {
    fn need(&self, i: usize) -> PixelBox {
        self.get(i).map_or(PixelBox::EMPTY, |w| w.need)
    }

    fn set_need(&mut self, i: usize, b: PixelBox) {
        if let Some(x) = self.get_mut(i) {
            x.need = b;
        }
    }
}

/// プリミティブ `i` の入力（入力の表の範囲）。
fn inputs_of<'a>(p: &PlanPrim, inputs: &'a [u32]) -> &'a [u32] {
    let s = p.inputs[0] as usize;
    inputs.get(s..s.saturating_add(p.inputs[1] as usize)).unwrap_or(&[])
}

/// 後ろ向きの切り方と届き（M4 の単位 E1b の 6 回目のレビュー。ADR-208 (4)(e)）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Back {
    /// 計画・見積もりの読む範囲：部分領域で切る。ぼかしは箱の届きと ⌈3σ⌉ の大きい方、feOffset は整数のずらしと端数のずらしを
    /// 外へ丸めたものの和（何も折り返さないタイルの決めを、入れ子の filter の中身の要る範囲でも Chrome の境より狭くしない）、
    /// 影は双線形の標本に 1 画素の余白
    Sub,
    /// 描く段：区域で切る。ぼかしは箱の届き（計画の要る範囲の内）
    Zone,
    /// 何も折り返さないタイルの決め（Chrome の境）：部分領域で切る。ぼかしは [`Back::Sub`] と同じ、feOffset と影は端数を含めた
    /// ずらしを外へ丸めるだけ（余白なし）
    Bound,
    /// 折り返すタイルが入りを 8 ビットに置くかの決め（Chrome の境）：[`Back::Bound`] と同じで、ぼかした入りの影（入りをぼかす
    /// feDropShadow の影の側）には要る範囲を渡さない（タイルと影の間に α を作り直す色の段がなければ、影は入りの α だけを読み、
    /// 置いても置かなくても α は同じ。その段があるときの差は ADR-208 (6)(m)。影の側だけが折り返すなら、Chrome は影の側を
    /// 折り返し、重ねる入りの側は置かない値を読む：色を読む読み手には恒等なので、[`Reader`] は入りの値のまま読む。E1b の
    /// 7 回目〜9 回目のレビュー）
    Paint,
    /// 照明の法線の枠の決め（[`light::frames`]。Chrome の境）：[`Back::Bound`] と同じで、タイルは要る範囲によらず折り返す矩形の
    /// 全体を読む。呼び手が部分領域の欄に値の箱を置いて、それで切る（M4 の単位 E2d）
    Frame,
}

/// 後ろ向き：最後のプリミティブの出力に要る範囲 `need` から、各プリミティブの出力に要る範囲を `out` に書き、中身
/// （SourceGraphic・SourceAlpha）に要る範囲の和を返す。切り方と届きは `mode`。何も折り返さないタイル（[`PlanPrim::pass`]）は
/// 要る範囲をそのまま入りへ渡す（[`Back::Bound`]・[`Back::Paint`] は `pass` を読まずに折り返す形で戻す。収まるタイルでは
/// 同じ箱）。`out` の長さはプリミティブの数以上で、初めのプリミティブの数の箱は空で渡す（呼び手が空の箱を積んで用意する。払いは
/// 積む手間の内）。
pub(crate) fn backward<A: NeedArr + ?Sized>(
    prims: &[PlanPrim],
    inputs: &[u32],
    need: PixelBox,
    mode: Back,
    out: &mut A,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    let n = prims.len();
    let mut src = PixelBox::EMPTY;
    if n == 0 {
        return Ok(src);
    }
    out.set_need(n.saturating_sub(1), norm(need));
    for i in (0..n).rev() {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(p) = prims.get(i) else { continue };
        let x = meet(out.need(i), if mode == Back::Zone { p.zone } else { p.sub });
        let chrome = matches!(mode, Back::Bound | Back::Paint | Back::Frame);
        out.set_need(i, x);
        if x.is_empty() {
            continue;
        }
        // feDisplacementMap だけは入りごとに読む箱が違う（1 つ目の `in` はずらしの分だけ広く、2 つ目の `in2` は地図）
        let second = if p.kind == K_DISP { disp::reads(p, x, 1, mode) } else { PixelBox::EMPTY };
        let c = match p.kind {
            K_SHIFT if mode == Back::Zone => moved(x, [p.shift[0].saturating_neg(), p.shift[1].saturating_neg()]),
            // E2c：地図の届かない feDisplacementMap を替えたもの（[`disp::layer`]）は、元の届きで読む
            K_SHIFT if p.d != [0; 2] => disp::reads(p, x, 0, mode),
            K_SHIFT if chrome => shift_bound(x, p.frac),
            K_SHIFT => {
                moved(x, [p.shift[0].saturating_neg(), p.shift[1].saturating_neg()]).union(&shift_bound(x, p.frac))
            }
            K_MERGE | K_COLOR | K_MIX => x,
            K_BLUR if mode == Back::Zone => expand(x, reach(p.d[0]), reach(p.d[1])),
            K_BLUR => expand(x, blur_bound(p, 0), blur_bound(p, 1)),
            K_MORPH => expand(x, i64::from(p.d[0]), i64::from(p.d[1])),
            // 照明の枠の要る範囲は、折り返す核なら（大きさに依らず）端の矩形の全体（Chrome 159 の絵から。E2d）
            K_CONV if mode == Back::Frame && p.edge == conv::EDGE_WRAP => p.tile,
            K_CONV => conv::reads(p, x),
            // E2c：feDisplacementMap の 1 つ目の入り（2 つ目は `second`）
            K_DISP => disp::reads(p, x, 0, mode),
            // E2d：照明
            K_LIGHT => light::reads(p, x, mode),
            // 入りを持たない
            K_TURB => continue,
            K_SHADOW if mode == Back::Paint && reads_blur(prims, p, inputs, i) => continue,
            K_SHADOW if chrome => shift_bound(x, p.frac),
            K_SHADOW => taps_of(x, p.frac),
            K_TILE if p.pass != 0 && !chrome => x,
            K_TILE if mode == Back::Frame => p.tile,
            K_TILE => tile_need(x, &p.tile),
            _ => continue,
        };
        for (n, &j) in inputs_of(p, inputs).iter().enumerate() {
            budget.spend(cost::FILTER_ZONE)?;
            let c = if p.kind == K_DISP && n > 0 { second } else { c };
            if j == IN_SOURCE_GRAPHIC || j == IN_SOURCE_ALPHA {
                src = src.union(&c);
            } else if (j as usize) < i {
                let k = j as usize;
                out.set_need(k, out.need(k).union(&c));
            }
        }
    }
    Ok(src)
}

/// 計画と見積もりの後ろ向きと、タイルの決め（[`PlanPrim::pass`]・[`PlanPrim::paint_wrap`]）。Chrome の境の要る範囲 `bound`
/// （最後のプリミティブの出力。局所の面は描く先から写した外接矩形のまま）を [`Back::Bound`] で戻し、部分領域との交わりが
/// 折り返す矩形の内に収まるタイルを何も折り返さないとする。次に [`Back::Paint`] で戻し、色を読む読み手の境が折り返す矩形から
/// はみ出すタイルだけを、入りを 8 ビットに置きうる（読み手がタイルを通した値として読む）とする。そのあと読む範囲の要る範囲 `need` を [`Back::Sub`] で戻して `needs`
/// に書き、中身に要る範囲を返す。`needs` の長さはプリミティブの数で、箱は空で渡す。何も折り返さないかの決めは Chrome と同じく
/// 置くかより先（M4 の単位 E1b の 3 回目〜9 回目のレビュー。ADR-208 (4)(c)(e)）。
pub(crate) fn plan_back(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    need: PixelBox,
    bound: PixelBox,
    needs: &mut [PixelBox],
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    backward(prims, inputs, bound, Back::Bound, &mut *needs, budget)?;
    for (p, x) in prims.iter_mut().zip(needs.iter_mut()) {
        budget.spend(cost::FILTER_ZONE)?;
        p.pass = u8::from(p.kind == K_TILE && !p.tile.is_empty() && contains(&p.tile, x));
        *x = PixelBox::EMPTY;
    }
    backward(prims, inputs, bound, Back::Paint, &mut *needs, budget)?;
    for (p, x) in prims.iter_mut().zip(needs.iter_mut()) {
        budget.spend(cost::FILTER_ZONE)?;
        p.paint_wrap = u8::from(p.kind == K_TILE && !contains(&p.tile, x));
        *x = PixelBox::EMPTY;
    }
    backward(prims, inputs, need, Back::Sub, needs, budget)
}

/// 影 `p`（プリミティブ `i`）の入りがぼかし（入りをぼかす feDropShadow の入りのぼかし）か。
fn reads_blur(prims: &[PlanPrim], p: &PlanPrim, inputs: &[u32], i: usize) -> bool {
    inputs_of(p, inputs)
        .first()
        .is_some_and(|&j| (j as usize) < i && prims.get(j as usize).is_some_and(|b| b.kind == K_BLUR))
}

/// ぼかし `p` の軸 `a` の計画と見積もりの届き（箱の届きと Chrome の ⌈3σ⌉ の大きい方）。
fn blur_bound(p: &PlanPrim, a: usize) -> i64 {
    let r = p.d.get(a).map_or(0, |&d| reach(d));
    r.max(p.r3.get(a).map_or(0, |&v| i64::from(v)))
}

/// 端数のずらし `frac` の影・feOffset が出力の箱 `b` のために読む範囲の Chrome の境（ずらした矩形を外へ丸めるだけ。
/// [`taps_of`] の余白はない。空は空）。
fn shift_bound(b: PixelBox, frac: [f64; 2]) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let lo = |v: i64, d: f64| (v as f64 - d).floor() as i64;
    let hi = |v: i64, d: f64| (v as f64 - d).ceil() as i64;
    norm(PixelBox { x0: lo(b.x0, frac[0]), y0: lo(b.y0, frac[1]), x1: hi(b.x1, frac[0]), y1: hi(b.y1, frac[1]) })
}

/// 端数のずらし `frac` の双線形の影が出力の箱 `b` のために読む画素の箱（画素 x の標本は ⌊x − dx⌋ と その次。1 画素広げて
/// 丸めの残りを見込む。空は空。M4 の単位 E1b）。
fn taps_of(b: PixelBox, frac: [f64; 2]) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let lo = |v: i64, d: f64| ((v as f64 - d).floor() as i64).saturating_sub(1);
    let hi = |v: i64, d: f64| ((v as f64 - d).floor() as i64).saturating_add(2);
    norm(PixelBox { x0: lo(b.x0, frac[0]), y0: lo(b.y0, frac[1]), x1: hi(b.x1, frac[0]), y1: hi(b.y1, frac[1]) })
}

/// 端数のずらし `frac` の双線形の影が、入力の箱 `b` から値を持ちうる出力の画素の箱（[`taps_of`] の逆。1 画素広げる）。
fn reach_of(b: PixelBox, frac: [f64; 2]) -> PixelBox {
    if b.is_empty() {
        return PixelBox::EMPTY;
    }
    let lo = |v: i64, d: f64| ((v as f64 + d).floor() as i64).saturating_sub(1);
    let hi = |v: i64, d: f64| ((v as f64 + d).ceil() as i64).saturating_add(1);
    norm(PixelBox { x0: lo(b.x0, frac[0]), y0: lo(b.y0, frac[1]), x1: hi(b.x1, frac[0]), y1: hi(b.y1, frac[1]) })
}

/// 位置 `v` をタイルの区間 [lo, hi) へ折り返す（区間が空なら `v` のまま）。
fn wrap(v: i64, lo: i64, hi: i64) -> i64 {
    let w = hi.saturating_sub(lo);
    if w <= 0 {
        return v;
    }
    lo.saturating_add(v.saturating_sub(lo).checked_rem_euclid(w).unwrap_or(0))
}

/// タイル `t` が出力の箱 `b` のために読む入力の箱（軸ごとに、要る範囲が周期以上にまたがるか折り返すときはタイルの全体、ほかは
/// 写した区間。ADR-198 (4)(n)）。
fn tile_need(b: PixelBox, t: &PixelBox) -> PixelBox {
    if b.is_empty() || t.is_empty() {
        return PixelBox::EMPTY;
    }
    let axis = |a0: i64, a1: i64, lo: i64, hi: i64| -> (i64, i64) {
        let len = a1.saturating_sub(a0);
        if len >= hi.saturating_sub(lo) {
            return (lo, hi);
        }
        let s = wrap(a0, lo, hi);
        let e = s.saturating_add(len);
        if e <= hi { (s, e) } else { (lo, hi) }
    };
    let (x0, x1) = axis(b.x0, b.x1, t.x0, t.x1);
    let (y0, y1) = axis(b.y0, b.y1, t.y0, t.y1);
    norm(PixelBox { x0, y0, x1, y1 })
}

/// 遅れた値（元・空間・元のプリミティブ・ずらし・切る矩形・空間の違う値を通すだけのプリミティブを通ったか（[`PlanPrim::vcross`]））。
type Val = (u8, u8, u32, [i64; 2], PixelBox, u8);

/// 透明の遅れた値。
const VAL_EMPTY: Val = (V_EMPTY, 0, NO_SLOT, [0; 2], PixelBox::EMPTY, 0);

/// プリミティブ `i` の入力 `j` の遅れた値（入力がなければ透明）。SourceGraphic・SourceAlpha は filter の領域で切らない（Chrome と
/// 同じ。読み手は領域の外の中身も読む。M4 の単位 D2）。入力の番号の [`IN_SOURCE_GRAPHIC`] は [`NO_SLOT`] と同じ値なので、入力の
/// ないことは `None` で表す。
fn value_in(prims: &[PlanPrim], j: Option<u32>, i: usize) -> Val {
    match j {
        Some(IN_SOURCE_GRAPHIC) => (V_SOURCE, 0, NO_SLOT, [0; 2], GEOM, 0),
        Some(IN_SOURCE_ALPHA) => (V_ALPHA, 0, NO_SLOT, [0; 2], GEOM, 0),
        Some(j) => match prims.get(j as usize).filter(|_| (j as usize) < i) {
            Some(p) => (p.vbase, p.vlinear, p.vsrc, p.vshift, p.crop, p.vcross),
            None => VAL_EMPTY,
        },
        None => VAL_EMPTY,
    }
}

/// プリミティブ `i` 自身の遅れた値。
fn own_value(prims: &[PlanPrim], i: usize) -> Val {
    prims.get(i).map_or(VAL_EMPTY, |p| (p.vbase, p.vlinear, p.vsrc, p.vshift, p.crop, p.vcross))
}

/// 色の空間の変換の番号（0：なし・1：sRGB → linear・2：linear → sRGB）。
fn conv_code(from: u8, to: u8) -> u8 {
    if from == to {
        0
    } else if to != 0 {
        1
    } else {
        2
    }
}

/// 値 `v` の色の空間（透明・SourceAlpha は色を持たないので None）。
fn space_of(prims: &[PlanPrim], v: Val) -> Option<u8> {
    match v.0 {
        V_SOURCE | V_CONST => Some(0),
        V_SLOT => Some(v.1),
        V_CHAIN => prims.get(v.2 as usize).map(|h| h.linear),
        _ => None,
    }
}

/// 折り返すタイル `p`（何も折り返さないタイル（[`plan_back`] が決める）は [`zones`] が先に通す）が入りの値 `v` を自分の空間の乗算済み
/// 8 ビットに置いてから折り返すか：タイルの矩形が filter の領域の画素の矩形からはみ出し（[`PlanPrim::spill`]）、色を読む読み手の
/// Chrome の境が折り返す矩形からはみ出し（[`PlanPrim::paint_wrap`]。ぼかした入りの影の側だけが折り返すなら置かない）、入りが
/// 8 ビットのままでない値（色の段・タイルの連鎖・決まった色・自分の空間へ直す値）のとき。収まるタイルはどの値も置かずに折り返す。
/// Chrome 158 で照らした形（M4 の単位 E1b の 2 回目・4 回目・5 回目・8 回目のレビュー。ADR-208 (4)(c)）。
fn tile_settles(prims: &[PlanPrim], p: &PlanPrim, v: Val) -> bool {
    p.spill != 0
        && p.paint_wrap != 0
        && (matches!(v.0, V_CHAIN | V_CONST) || space_of(prims, v).is_some_and(|l| l != p.linear))
}

/// 連鎖の元を 8 ビットから乗算しない f32 に読む手間。
const CHAIN_BASE: u64 = cost::FILTER_COPY + cost::COLOR_LOAD;

/// 色の段（空間 `linear`）かタイル（`tile`）の連鎖を 1 画素読む手間・段の数・元の区画のプリミティブ（入力の値 `v` から）。
fn chain_cost(prims: &[PlanPrim], v: Val, linear: u8, tile: bool) -> (u64, u32, u32) {
    let (cost_in, depth_in, bsrc) = match v.0 {
        V_CHAIN => prims.get(v.2 as usize).map_or((CHAIN_BASE, 0, NO_SLOT), |h| (h.vcost, h.vdepth, h.bsrc)),
        V_SLOT => (CHAIN_BASE, 0, v.2),
        _ => (CHAIN_BASE, 0, NO_SLOT),
    };
    let conv = if space_of(prims, v).is_some_and(|l| l != linear) { cost::FILTER_CONVERT } else { 0 };
    // 段 1 つ：色の段は当てる分、タイルは折り返す分と、空間を直す分（タイルが入りを自分の空間へ直すのは区画に置くときだけ）
    let step = if tile { cost::FILTER_TILE } else { cost::COLOR_STEP }.saturating_add(conv);
    let c = cost_in.saturating_add(step).saturating_add(cost::OP_STEP);
    (c, depth_in.saturating_add(1), bsrc)
}

/// [`PlanPrim::flat`]：読む箱の全体が決まった色（区域のどの画素も同じ値：1 度求めて塗る）。
pub(crate) const FLAT_ALL: u8 = 1;
/// [`PlanPrim::flat`]：1 × 1 の核が画素ごとに決まった色か透明を読む。
pub(crate) const FLAT_EACH: u8 = 2;

/// [`PlanPrim::vfrac`]：通った端数の feOffset の数（1 つ・2 つ以上か 8 ビットに置かれた）と、その数の欄。
const FRAC_ONE: u8 = 1;
const FRAC_MANY: u8 = 2;
const FRAC_COUNT: u8 = 3;
/// [`PlanPrim::vfrac`]：端数でずれた箱の、画素が欠ける側（左・右・上・下。sumie は最も近い整数でずらすので、端数が正なら
/// 始めの側、負なら終わりの側の 1 画素が Chrome では埋まらない）。
const FRAC_X0: u8 = 4;
const FRAC_X1: u8 = 8;
const FRAC_Y0: u8 = 16;
const FRAC_Y1: u8 = 32;
/// Chrome がずらしを整数とみる幅（f32 の 0.001。版に入る定数。ADR-213 (2)(e)(vi)）：[`shift_whole`]。
const FRAC_WHOLE: f32 = 0.001;

/// ずらし `v`（描く座標系の画素）が整数のずらしか：f32 に丸めた値の、最も近い整数からの差が [`FRAC_WHOLE`] 以下（差は f32 の値
/// どうしの引き算なので f64 でちょうど求まる）。`2.9999999`（f32 で 3.0）・`4.001`（f32 で 4.0009999…）は整数、`8.001`（f32 で
/// 8.0010004…）・`0.002` は端数。Chrome は、読み手の側の箱の縁から 1 を引いた座標に f32 のずらしを足して f32 に丸めた値で
/// 同じ比べをするとみられ（どの縁かは Chrome の版で違う）、境は縁の座標の大きさで動く（差が 0.001 のごく近くのずらしは
/// Chrome と決めが違いうる：ADR-213 (4)(j)）。ここの式は縁を 0 としたもの（縁は読み手ごとに違い、ずらす側では決まらない）。
fn shift_whole(v: f64) -> bool {
    let v = f64::from(v as f32);
    let d = v - (v + 0.5).floor();
    let w = f64::from(FRAC_WHOLE);
    d <= w && d >= -w
}

/// 値を通すだけのずらし `p`（入りの値の [`PlanPrim::vfrac`] が `fin`。入りの値の切る矩形を整数でずらした箱が `m`）を通った値の
/// [`PlanPrim::vfrac`]：整数のずらし（[`shift_whole`]：整数に近いものも）は受け継ぐ。端数のずらしは 1 つ目なら欠ける
/// 側を覚え、2 つ目なら [`FRAC_MANY`]。自分の部分領域がずらした箱の内で切る側は、欠ける画素ごと切るので、欠ける側から外す。
fn shift_frac(p: &PlanPrim, fin: u8, m: PixelBox) -> u8 {
    // 欠ける側は、sumie が実際にずらす整数（[`round_shift`]）からの端数の符号で決める
    let side = |v: f64, s: i64, lo: u8, hi: u8| -> u8 {
        let d = v - s as f64;
        if shift_whole(v) {
            0
        } else if d > 0.0 {
            lo
        } else if d < 0.0 {
            hi
        } else {
            0
        }
    };
    let sides = side(p.frac[0], p.shift[0], FRAC_X0, FRAC_X1) | side(p.frac[1], p.shift[1], FRAC_Y0, FRAC_Y1);
    let f = if sides == 0 {
        fin
    } else if fin & FRAC_COUNT != 0 {
        FRAC_MANY
    } else {
        FRAC_ONE | sides
    };
    if f & FRAC_COUNT != FRAC_ONE {
        return f & FRAC_COUNT;
    }
    let keep = |on: bool, m: u8| if on { m } else { 0 };
    f & (FRAC_COUNT
        | keep(p.sub.x0 <= m.x0, FRAC_X0)
        | keep(p.sub.x1 >= m.x1, FRAC_X1)
        | keep(p.sub.y0 <= m.y0, FRAC_Y0)
        | keep(p.sub.y1 >= m.y1, FRAC_Y1))
}

/// プリミティブ `i` の入力 `j` の値の [`PlanPrim::vfrac`]（中身・入力なしは 0）。
fn frac_in(prims: &[PlanPrim], j: Option<u32>, i: usize) -> u8 {
    match j {
        Some(j) if (j as usize) < i => prims.get(j as usize).map_or(0, |o| o.vfrac),
        _ => 0,
    }
}

/// 入りの値 `v`（[`PlanPrim::vfrac`] が `fr`）が、8 ビットに丸めずに読める決まった色か：そうなら、値が決まった色のままの箱
/// （端数でずれた値は、画素が欠ける側の 1 画素を除く：[`shift_frac`]）と、決まった色で埋まった 1 段のタイルかを返す。読み手
/// （feConvolveMatrix：[`conv_flat`]。feDisplacementMap・照明）が、読む箱・出る箱との比べと、自分の空間・自分だけが通す段を足して
/// 決める。通すものと通さないものの一覧は [`conv_flat`] の前提。
fn flat_box(prims: &[PlanPrim], inputs: &[u32], v: Val, fr: u8) -> Option<(PixelBox, bool)> {
    if v.5 != 0 || fr & FRAC_COUNT >= FRAC_MANY {
        return None;
    }
    let tiled = match v.0 {
        V_CONST => false,
        V_CHAIN => {
            let h = v.2 as usize;
            let t = prims.get(h).filter(|t| t.kind == K_TILE)?;
            let j = inputs_of(t, inputs).first().copied();
            let w = value_in(prims, j, h);
            if w.0 != V_CONST || w.5 != 0 || frac_in(prims, j, h) != 0 || t.tile.is_empty() || !contains(&w.4, &t.tile)
            {
                return None;
            }
            true
        }
        _ => return None,
    };
    let cut = |m: u8| i64::from(fr & m != 0);
    let full = norm(PixelBox {
        x0: v.4.x0.saturating_add(cut(FRAC_X0)),
        y0: v.4.y0.saturating_add(cut(FRAC_Y0)),
        x1: v.4.x1.saturating_sub(cut(FRAC_X1)),
        y1: v.4.y1.saturating_sub(cut(FRAC_Y1)),
    });
    Some((full, tiled))
}

/// feConvolveMatrix `p`（区域 `z`・入りの区域 `zi`・要る範囲 `need`）が、入りの値 `v`（[`PlanPrim::vfrac`] が `fr`）を決まった色のまま 8 ビットに
/// 丸めずに読むか（[`PlanPrim::flat`]。Chrome 158 の出力で照らした形。M4 の単位 E2b。ADR-213 (2)(e)）。
///
/// - 前提：自分の空間が sRGB で、入りの値が決まった色（feFlood。値を通すだけの feOffset・入り 1 つの feMerge・何も折り返さない
///   タイルを通したものも）か、決まった色で埋まった 1 段のタイル（タイルの矩形が入りの決まった色の箱に収まり、入りが端数の
///   feOffset を通っていない）で、空間の違う値を通すだけのプリミティブ（[`PlanPrim::vcross`]）も、2 つの端数の feOffset も、
///   端数の feOffset のあとの何も折り返さないタイルも通っていない。ほか（色の段の連鎖・2 段からのタイル・穴のあるタイル・
///   linearRGB の読み手）は 8 ビットに置いて読む
/// - 出る箱：duplicate・wrap の 1 × 1 でない核と、preserveAlpha でない 0 でない bias は要る範囲 ∩ 部分領域の全体、ほかは
///   入りの区域を核の届きだけ広げた箱 ∩ 部分領域 ∩ 要る範囲（none の区域。none の preserveAlpha は、区域は入りの区域のまま
///   だが、決めは同じく広げた箱でする）
/// - タイルか 1 つの端数の feOffset を通した値を duplicate・wrap が読むなら、出る箱の窓（[`conv::window`]）が端の矩形に収まる
///   （どの位置も寄せない・折り返さない）ときだけ丸めない。端数の feOffset を通した値を読む wrap は、端の矩形の全体が
///   決まった色の箱に収まることも要る
/// - 1 × 1 の核で、preserveAlpha か bias が 0 なら、読む箱に依らず丸めない（[`FLAT_EACH`]：決まった色の箱の内は丸めない値、
///   外は透明。端数の feOffset 越しでは Chrome と決めが違う形がある：ADR-213 (4)(l)）
/// - ほかは、読む箱（[`conv::reads`]）の全体が決まった色の箱に収まるときだけ丸めない（[`FLAT_ALL`]）
/// - 決まった色の箱は値の切る矩形。端数でずれた箱は、画素が欠ける側の 1 画素を除く（[`shift_frac`]）
/// - 端の矩形が空の duplicate・wrap は入りをどこも透明として読む（丸めるかに依らない）
fn conv_flat(
    prims: &[PlanPrim],
    inputs: &[u32],
    p: &PlanPrim,
    (v, fr): (Val, u8),
    (z, zi): (PixelBox, PixelBox),
    need: PixelBox,
) -> u8 {
    if p.linear != 0 || (conv::bounded(p) && p.tile.is_empty()) {
        return 0;
    }
    let Some((full, tiled)) = flat_box(prims, inputs, v, fr) else { return 0 };
    let count = fr & FRAC_COUNT;
    let one = p.d == [1, 1];
    // bias は f32 で読んだ値（[`conv::bias_of`]）
    let plain = p.keep != 0 || p.color[0] == 0.0;
    let d = if (conv::bounded(p) && !one) || !plain {
        meet(p.sub, need)
    } else if p.keep != 0 && !one {
        // none の preserveAlpha：値の区域は入りの区域（α は入りのまま）だが、Chrome は preserveAlpha でない none と同じ箱で決める
        meet(meet(conv::spreads(p, zi), p.sub), need)
    } else {
        z
    };
    if conv::bounded(p)
        && (tiled || count != 0)
        && (!contains(&p.tile, &conv::window(p, d))
            || (count != 0 && p.edge == conv::EDGE_WRAP && !contains(&full, &p.tile)))
    {
        return 0;
    }
    if one && plain {
        return FLAT_EACH;
    }
    let reads = conv::reads(p, d);
    if !reads.is_empty() && contains(&full, &reads) { FLAT_ALL } else { 0 }
}

/// 値 `v` の元の区画のプリミティブ（区画か、区画を元に持つ連鎖）。
fn slot_src(prims: &[PlanPrim], v: Val) -> Option<usize> {
    match v.0 {
        V_SLOT => Some(v.2 as usize),
        V_CHAIN => prims.get(v.2 as usize).map(|h| h.bsrc).filter(|&s| s != NO_SLOT).map(|s| s as usize),
        _ => None,
    }
}

/// 前向き：中身の箱 `src`（filter の領域で切らない）から、各プリミティブの区域（前向き ∩ 要る範囲 `needs` ∩ 部分領域）と、
/// ぼかしの x の段の区域と、遅れた値を決める。前向きは入力の区域から進める（入力の要る範囲の外の値は読まれない）。`out` は filter の
/// 出力の要る範囲（余白も丸めの残りもない。[`disp::settle`] だけが読む。M4 の単位 E2c）。
pub(crate) fn zones(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    (src, out): (PixelBox, OutEdge),
    needs: &[PixelBox],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    zones_in(prims, inputs, (src, out, false), needs, budget)
}

/// 見積もりの [`zones`]（`src` は計画の中身の箱を含む広い箱）：地図の届かない feDisplacementMap も feOffset に替えずに残し、替わった
/// ときの読み手の手間を遅れた値に重ねる（[`disp::loosen`]。M4 の単位 E2c）。区画・手間を数えるだけに使う（描けない）。
pub(crate) fn zones_est(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    (src, out): (PixelBox, OutEdge),
    needs: &[PixelBox],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    zones_in(prims, inputs, (src, out, true), needs, budget)?;
    disp::loosen(prims, inputs, budget)
}

/// [`zones`] と [`zones_est`]（`wide`）の中身。
fn zones_in(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    (src, out, wide): (PixelBox, OutEdge, bool),
    needs: &[PixelBox],
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let src = meet(src, GEOM);
    // E2c：feDisplacementMap の出る箱と、地図が届くか（届かなければ feOffset にする）と、中身を置く層の箱
    let (at, base, maps) = disp::settle(prims, inputs, out, (src, wide), budget)?;
    for i in 0..prims.len() {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(mut p) = prims.get(i).copied() else { continue };
        let ins = inputs_of(&p, inputs);
        let zin = |j: Option<u32>| -> PixelBox {
            match j {
                Some(IN_SOURCE_GRAPHIC | IN_SOURCE_ALPHA) => src,
                Some(j) if (j as usize) < i => prims.get(j as usize).map_or(PixelBox::EMPTY, |o| o.zone),
                _ => PixelBox::EMPTY,
            }
        };
        let first = ins.first().copied();
        // 何も折り返さないタイル（[`plan_back`] が Chrome の境の要る範囲で決めた。描く範囲に依らない）は、Chrome と同じく、入りを
        // 8 ビットに置くかより先に見て、タイルでない値として入りを通す（区域は入りの区域。M4 の単位 E1b の 3 回目〜6 回目の
        // レビュー。ADR-208 (4)(e)）
        let need = needs.get(i).copied().unwrap_or(PixelBox::EMPTY);
        let still = disp::stilled(&p);
        let pass = p.kind == K_TILE && p.pass != 0;
        let (rx, ry) = spread(&p);
        let f = match p.kind {
            K_FLOOD if p.color[3] > 0.0 => p.sub,
            // feImage：部分領域（見える矩形・描く矩形で切ってある）の全体（中身の箱に依らない。M4 の単位 E1c）
            K_ELEMENT | K_RASTER => p.sub,
            K_SHIFT => moved(zin(first), p.shift),
            // 色の段：透明を透明のまま返すなら入力の区域、ほかは部分領域の全体（M4 の単位 E1a）
            K_COLOR if p.clear != 0 => zin(first),
            K_COLOR => p.sub,
            // arithmetic の k4 > 0 は透明の所も塗る（M4 の単位 E1b）
            K_MIX if p.aux == MIX_ARITHMETIC && p.color[3] > 0.0 => p.sub,
            K_MERGE | K_MIX => {
                let mut u = PixelBox::EMPTY;
                for &j in ins {
                    budget.spend(cost::FILTER_ZONE)?;
                    u = u.union(&zin(Some(j)));
                }
                u
            }
            K_BLUR => expand(zin(first), rx, ry),
            // feMorphology：dilate は窓の分だけ広がる。erode は広がらない（窓が入りの区域の外にかかる所は透明になる）
            K_MORPH if p.aux == MORPH_DILATE => expand(zin(first), rx, ry),
            K_MORPH => zin(first),
            // feConvolveMatrix：preserveAlpha は α がその画素の位置の入りのまま（none は入りの区域。duplicate・wrap は端の矩形へ
            // 寄せた・折り返した先の α なので、核の届きの箱の内：[`conv::spreads`]）。preserveAlpha でない正の bias は透明の所も
            // 塗る（部分領域の全体。負の bias は透明の所を透明のまま返す）。ほかは核の届きだけ広がる
            K_CONV if p.keep != 0 && !conv::bounded(&p) => zin(first),
            K_CONV if p.color[0] > 0.0 && p.keep == 0 => p.sub,
            K_CONV => conv::spreads(&p, zin(first)),
            // E2c：feDisplacementMap
            K_DISP => disp::spreads(&p, zin(first), zin(ins.get(1).copied())),
            // E2d：照明
            K_LIGHT => light::spreads(&p, zin(first)),
            // E2e：feTurbulence
            K_TURB => turb::spreads(&p),
            // 影の色の α が 8 ビットで 0 なら透明
            K_SHADOW if shadow_a8(p.color) == 0 => PixelBox::EMPTY,
            K_SHADOW => reach_of(zin(first), p.frac),
            // タイル：入力の区域がタイルと交われば部分領域の全体（何も折り返さないタイルは入力の区域）
            K_TILE if pass => zin(first),
            K_TILE if meet(zin(first), p.tile).is_empty() => PixelBox::EMPTY,
            K_TILE => p.sub,
            _ => PixelBox::EMPTY,
        };
        let z = meet(meet(f, p.sub), need);
        // E2d：照明の法線の枠（[`PlanPrim::tile`]）。縮める側は前向きの前に決めてある（[`light::frames`]）
        if p.kind == K_LIGHT {
            p.tile = light::frame(&p);
        }
        // 端数の feOffset を通った値か（値を通すだけのプリミティブが受け継ぐ：[`PlanPrim::vfrac`]。何も折り返さないタイルは、
        // Chrome と同じく、端数でずれた値を 8 ビットに置く値として通す）
        let fin = frac_in(prims, first, i);
        let vfrac = match p.kind {
            K_SHIFT => shift_frac(&p, fin, moved(value_in(prims, first, i).4, p.shift)),
            K_TILE if pass && fin != 0 => FRAC_MANY,
            _ => 0,
        };
        let mut flat = match p.kind {
            K_CONV => conv_flat(prims, inputs, &p, (value_in(prims, first, i), fin), (z, zin(first)), need),
            // E2c：feDisplacementMap が地図の遅れた値（決まった色・色の段）を丸めずに読むか
            K_DISP => disp::map_read(prims, &p, (ins.get(1).copied(), i)),
            // E2d：照明が決まった色を丸めずに読むか
            K_LIGHT => light::flat(prims, inputs, &p, (value_in(prims, first, i), fin), z),
            _ => 0,
        };
        let mid = if flat != 0 {
            // 決まった色を丸めずに読む：入りを写さない（中の区画を持たない。feDisplacementMap はもともと持たない）
            PixelBox::EMPTY
        } else if let Some(b) = mid_reads(&p, z) {
            // 入りを写す所：区域のために読む入りの箱のうち、入りの値のありうる所
            meet(b, zin(first))
        } else if passes(&p) == (true, true) && !z.is_empty() {
            // x の段の値のありうる所（行は入りの区域の行。列は `z` の列：`z` は入りの区域を広げた内にあるので、erode を分けなくても同じ）
            // ∩ y の段が読む所
            meet(expand(zin(first), rx, 0), expand(z, 0, ry))
        } else {
            PixelBox::EMPTY
        };
        // 遅れた値（値を失わないものは入力の元を通す。ADR-198 (1)(b)）。値を通すだけのもの（ずらし・タイル・色の段の連鎖）は、
        // 入りの値の空間が自分の空間と違えば通った印を立てて受け継ぐ（ADR-208 (1)(e)）
        let cross = |v: Val| u8::from(v.5 != 0 || space_of(prims, v).is_some_and(|l| l != p.linear));
        let (vbase, vlinear, vsrc, vshift, crop, vcross) = match p.kind {
            K_FLOOD if p.color[3] > 0.0 => (V_CONST, 0, i as u32, [0; 2], p.sub, 0),
            K_SHIFT => {
                let v = value_in(prims, first, i);
                let (b, l, s, sh, c, _) = v;
                let c = meet(moved(c, p.shift), p.sub);
                if b == V_EMPTY || c.is_empty() || (still && z.is_empty()) {
                    VAL_EMPTY
                } else {
                    (b, l, s, [sh[0].saturating_add(p.shift[0]), sh[1].saturating_add(p.shift[1])], c, cross(v))
                }
            }
            K_BLUR | K_MERGE | K_MIX | K_SHADOW | K_MORPH | K_CONV => (V_SLOT, p.linear, i as u32, [0; 2], p.sub, 0),
            // E2c：feDisplacementMap
            K_DISP => (V_SLOT, p.linear, i as u32, [0; 2], p.sub, 0),
            // E2d：照明
            K_LIGHT => (V_SLOT, p.linear, i as u32, [0; 2], p.sub, 0),
            // E2e：feTurbulence
            K_TURB => (V_SLOT, p.linear, i as u32, [0; 2], p.sub, 0),
            // feImage：sRGB の乗算済み 8 ビットの区画（中身と同じく、読み手が自分の空間へ直す。プリミティブの
            // color-interpolation-filters は効かない：Chrome 158 と同じ。M4 の単位 E1c。ADR-209 (1)）
            K_ELEMENT | K_RASTER => (V_SLOT, 0, i as u32, [0; 2], p.sub, 0),
            // タイル：座標だけの段として連鎖に入る（空間を直さないので、値の空間は入りの値の空間：局所の面の最後の写しが混ぜる
            // 空間。5 回目のレビューの直しで見つけた）。タイルの矩形が filter の領域からはみ出し、入りが 8 ビットのままでない値
            // なら、Chrome と同じく入りを自分の空間の 8 ビットに置いてから折り返す（折り返した値を区画に置くのと画素で同じ。
            // 深さの上限でも置く。M4 の単位 E1b。ADR-208 (4)(c)）。何も折り返さないタイルは入りを通す（ADR-208 (4)(e)）
            K_TILE => {
                let v = value_in(prims, first, i);
                if v.0 == V_EMPTY || p.tile.is_empty() {
                    VAL_EMPTY
                } else if pass {
                    let c = meet(v.4, p.sub);
                    if c.is_empty() { VAL_EMPTY } else { (v.0, v.1, v.2, v.3, c, cross(v)) }
                } else if tile_settles(prims, &p, v) || chain_cost(prims, v, p.linear, true).1 >= MAX_CHAIN {
                    (V_SLOT, p.linear, i as u32, [0; 2], p.sub, 0)
                } else {
                    (V_CHAIN, v.1, i as u32, [0; 2], p.sub, cross(v))
                }
            }
            K_COLOR => {
                if p.clear != 0 && value_in(prims, first, i).0 == V_EMPTY {
                    VAL_EMPTY
                } else if chain_cost(prims, value_in(prims, first, i), p.linear, false).1 >= MAX_CHAIN {
                    // 深さの上限：値を区画に置き、次の段から新しい連鎖（ADR-207 (13)）
                    (V_SLOT, p.linear, i as u32, [0; 2], p.sub, 0)
                } else {
                    (V_CHAIN, p.linear, i as u32, [0; 2], p.sub, cross(value_in(prims, first, i)))
                }
            }
            _ => VAL_EMPTY,
        };
        let (mut vcost, vdepth, bsrc) = if matches!(p.kind, K_COLOR | K_TILE) {
            chain_cost(prims, value_in(prims, first, i), p.linear, p.kind == K_TILE)
        } else {
            (0, 0, NO_SLOT)
        };
        // E2c：遅れた値を feDisplacementMap の地図として 8 ビットに置かずに読める箱
        if maps && matches!(p.kind, K_FLOOD | K_SHIFT | K_COLOR | K_TILE) {
            let c = disp::cover_in(prims, first, i);
            let base = disp::base_in(prims, &p, (first, i), base);
            let from = (disp::sub_in(prims, first, i), disp::clip_in(prims, first, i), base);
            if matches!(p.kind, K_SHIFT | K_COLOR | K_TILE) {
                p.color = disp::carry(&p, base);
            }
            if p.kind == K_SHIFT {
                p.tile = disp::clip(&p, from.1);
            }
            let (place, laid) = disp::cover(&p, c, disp::space_in(prims, first, i) != p.linear, from);
            // 見積もりでは、置き直すかもしれない段をすべて置き直すとみる
            let laid = if wide && disp::may_lay(prims, &p, (first, i)) { disp::F_LAID } else { laid };
            (p.place, flat) = (place, laid | disp::laid_space(prims, first, i));
            vcost = vcost.saturating_add(disp::laid_cost(flat, space_of(prims, value_in(prims, first, i)), p.linear));
        }
        if p.kind == K_DISP {
            p.place = disp::origin(prims, &p, (first, i), at);
        }
        if let Some(q) = prims.get_mut(i) {
            q.zone = z;
            q.place = p.place;
            q.tile = p.tile;
            q.color = p.color;
            q.mid = mid;
            q.flat = flat;
            q.vfrac = vfrac;
            q.vbase = vbase;
            q.vlinear = vlinear;
            q.vsrc = vsrc;
            q.vshift = vshift;
            q.crop = crop;
            q.vcross = vcross;
            q.vcost = vcost;
            q.vdepth = vdepth;
            q.bsrc = bsrc;
        }
    }
    Ok(())
}

/// 区画を決める（決まった順の貪欲：区画の元の最後の読み手（遅れた値を通した先も。最後の写しはすべての後）のあとで空け、空いた
/// 区画は後に空けたものから使う）。区画の数を返す。`free` は空けた区画の積み上げ（容量はプリミティブの数の 2 倍 + 2）。
pub(crate) fn assign_slots(
    prims: &mut [PlanPrim],
    inputs: &[u32],
    free: &mut MVec<'_, u32>,
    budget: &Budget<'_>,
) -> Result<u32, Error> {
    let n = prims.len();
    let n32 = u32::try_from(n).map_err(|_| budget.too_large())?;
    for (i, p) in prims.iter_mut().enumerate() {
        budget.spend(cost::FILTER_ZONE)?;
        p.slot = NO_SLOT;
        p.mid_slot = NO_SLOT;
        p.last = i as u32;
        p.freed = 0;
    }
    // 最後の読み手
    for k in 0..n {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(p) = prims.get(k).copied() else { continue };
        if !producer(&p, k) {
            continue;
        }
        for &j in inputs_of(&p, inputs) {
            budget.spend(cost::FILTER_ZONE)?;
            if (j as usize) >= k {
                continue;
            }
            if let Some(s) = slot_src(prims, value_in(prims, Some(j), k))
                && let Some(s) = prims.get_mut(s)
            {
                s.last = s.last.max(k as u32);
            }
        }
    }
    if let Some(l) = n.checked_sub(1)
        && let Some(s) = slot_src(prims, own_value(prims, l))
        && let Some(s) = prims.get_mut(s)
    {
        s.last = n32;
    }
    free.clear();
    let mut count = 0u32;
    let mut alloc = |free: &mut MVec<'_, u32>| -> u32 {
        match free.pop() {
            Some(s) => s,
            None => {
                let s = count;
                count = count.saturating_add(1);
                s
            }
        }
    };
    for i in 0..n {
        budget.spend(cost::FILTER_ZONE)?;
        let Some(p) = prims.get(i).copied() else { continue };
        let producer = producer(&p, i);
        if producer && !p.zone.is_empty() {
            let mid = if p.mid.is_empty() { NO_SLOT } else { alloc(free) };
            let out = alloc(free);
            if mid != NO_SLOT {
                free.push(mid)?;
            }
            if let Some(q) = prims.get_mut(i) {
                q.slot = out;
                q.mid_slot = mid;
            }
        }
        // 最後の読み手が自分の入力の区画を空ける
        if producer {
            for &j in inputs_of(&p, inputs) {
                budget.spend(cost::FILTER_ZONE)?;
                if (j as usize) >= i {
                    continue;
                }
                let Some(s) = slot_src(prims, value_in(prims, Some(j), i)) else { continue };
                if let Some(x) = prims.get_mut(s)
                    && x.last == i as u32
                    && x.freed == 0
                    && x.slot != NO_SLOT
                {
                    x.freed = 1;
                    let slot = x.slot;
                    free.push(slot)?;
                }
            }
        }
        // 読み手のない区画
        if let Some(x) = prims.get_mut(i)
            && producer
            && x.last == i as u32
            && x.freed == 0
            && x.slot != NO_SLOT
        {
            x.freed = 1;
            let slot = x.slot;
            free.push(slot)?;
        }
    }
    Ok(count)
}

/// 後ろ向き（[`plan_back`] の 3 度と 2 つの決め）・前向き・区画を 1 度ずつ求める手間の上限（プリミティブ `n` 個・入力 `inputs`
/// 個。空けた区画の積み上げに積む分も）。
pub(crate) const fn zone_work(n: u64, inputs: u64) -> u64 {
    let per = cost::FILTER_ZONE.saturating_mul(10);
    n.saturating_mul(per.saturating_add(push_cost(4).saturating_mul(2)))
        .saturating_add(inputs.saturating_mul(cost::FILTER_ZONE.saturating_mul(6)))
}

/// feDisplacementMap のある並び（`maps`）で、[`zones`] の頭にまわす層の箱（[`disp::settle`]：プリミティブごとに 12 回・入りごとに
/// 4 回）の手間の上限。計画の手間は filter の使いごとに [`zone_work`] を 2 度数えるが、2 度目（FB）は後ろ向きだけなので、その余り
/// （2 度ぶん（プリミティブごとに 20 回・入りごとに 12 回）のうち使うのは 14 回・9 回）を引いた残りだけを足す（M4 の単位 E2c）。
pub(crate) const fn settle_work(maps: bool, n: u64, inputs: u64) -> u64 {
    if maps { cost::FILTER_ZONE.saturating_mul(n.saturating_mul(6).saturating_add(inputs)) } else { 0 }
}

// ---------------------------------------------------------------------------------------------------------------------
// 描く段

/// 描く段のプリミティブ 1 つの箱（範囲から求めた要る範囲・区域・ぼかしの x の段の区域）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Work {
    pub(crate) need: PixelBox,
    pub(crate) zone: PixelBox,
    pub(crate) mid: PixelBox,
}

impl Plain for Work {}

/// 範囲の要る範囲：filter の外の今の要る範囲 `outer` から、プリミティブごとの要る範囲と区域を `work` に求め（計画の区域との
/// 交わり。範囲について単調）、中身に要る範囲（filter の領域で切らない）を返す。`work` の容量はプリミティブの数以上。局所の
/// 面は、出力の矩形との交わりを局所の画素へ写す（[`local_need`]）。
pub(crate) fn region(
    f: &PlanFilter,
    prims: &[PlanPrim],
    inputs: &[u32],
    outer: PixelBox,
    work: &mut MVec<'_, Work>,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    work.clear();
    for _ in prims {
        work.push(Work { need: PixelBox::EMPTY, zone: PixelBox::EMPTY, mid: PixelBox::EMPTY })?;
    }
    let need = meet(outer, f.out);
    let need = if f.local != 0 {
        budget.spend(LOCAL_MAP)?;
        local_need(need, &f.inv)
    } else {
        need
    };
    let src = backward(prims, inputs, need, Back::Zone, work.as_mut_slice(), budget)?;
    for (p, w) in prims.iter().zip(work.as_mut_slice()) {
        budget.spend(cost::FILTER_ZONE)?;
        w.zone = meet(p.zone, w.need);
        w.mid = if p.mid.is_empty() { PixelBox::EMPTY } else { meet(p.mid, mid_need(p, w.zone)) };
    }
    Ok(norm(src))
}

/// 1 つ目の入りを自分の色の空間の乗算済み 8 ビットで中の区画へ写してから読む（[`fill_mid`]）プリミティブ `p` が、区域 `zone` の
/// ために読む入りの箱（写さない種類は None）。
fn mid_reads(p: &PlanPrim, zone: PixelBox) -> Option<PixelBox> {
    match p.kind {
        K_CONV => Some(conv::reads(p, zone)),
        K_LIGHT => Some(light::reads(p, zone, Back::Zone)),
        _ => None,
    }
}

/// プリミティブ `p` が区域 `zone` のために中の区画から読む箱（ぼかし・feMorphology は y の段の届き、入りを写すものは読む入りの
/// 箱：[`mid_reads`]）。計画の中の区域（[`PlanPrim::mid`]）との交わりが描く段の中の区域。
fn mid_need(p: &PlanPrim, zone: PixelBox) -> PixelBox {
    mid_reads(p, zone).unwrap_or_else(|| expand(zone, 0, spread(p).1))
}

/// 局所の面の要る範囲を写す手間（[`local_need`]）。
const LOCAL_MAP: u64 = cost::OP_STEP * 4;

/// [`region`] の手間の上限（プリミティブ `n` 個・入力 `inputs` 個。局所の面の写しを含む）。
pub(crate) const fn region_work(n: u64, inputs: u64) -> u64 {
    n.saturating_mul(push_cost(WORK_BYTES).saturating_add(cost::FILTER_ZONE.saturating_mul(2)))
        .saturating_add(inputs.saturating_mul(cost::FILTER_ZONE))
        .saturating_add(cost::OP_STEP)
        .saturating_add(LOCAL_MAP)
}

/// プリミティブごとの区域とぼかしの x の段の区域の置き場（描く段は [`Work`] の並び、見積もりは計画のプリミティブそのもの）。
pub(crate) trait ZoneArr {
    fn zm(&self, i: usize) -> (PixelBox, PixelBox);
}

impl ZoneArr for [Work] {
    fn zm(&self, i: usize) -> (PixelBox, PixelBox) {
        self.get(i).map_or((PixelBox::EMPTY, PixelBox::EMPTY), |w| (w.zone, w.mid))
    }
}

impl ZoneArr for [PlanPrim] {
    fn zm(&self, i: usize) -> (PixelBox, PixelBox) {
        self.get(i).map_or((PixelBox::EMPTY, PixelBox::EMPTY), |p| (p.zone, p.mid))
    }
}

/// [`layout`]・[`work_of`] がプリミティブ 1 つごとに呼び手に払わせる手間（見積もりと描く段が [`crate::raster::Payer`] で払う）。
pub(crate) const LAYOUT_STEP: u64 = cost::FILTER_ZONE;

/// 区画の大きさ（バイト。区画を持つ区域の面積の最大 × 4）と、行の置き場 1 本の u64 の数（4 成分 × ぼかし・feMorphology の
/// 入る行と列の長さと feMerge の区域の幅の最大）。プリミティブ 1 つに [`LAYOUT_STEP`] の手間（呼び手が払う）。
pub(crate) fn layout<Z: ZoneArr + ?Sized>(prims: &[PlanPrim], work: &Z) -> (u64, u64) {
    let (mut px, mut len) = (0u64, 0u64);
    for (i, p) in prims.iter().enumerate() {
        let (zone, mid) = work.zm(i);
        let w = Work { need: PixelBox::EMPTY, zone, mid };
        if p.slot != NO_SLOT {
            px = px.max(w.zone.area());
        }
        if p.mid_slot != NO_SLOT {
            px = px.max(w.mid.area());
        }
        if w.zone.is_empty() {
            continue;
        }
        let (rx, ry) = spread(p);
        let (rx, ry) = (rx.unsigned_abs(), ry.unsigned_abs());
        let (ax, ay) = passes(p);
        match p.kind {
            K_BLUR | K_MORPH => {
                if ax {
                    let row = if ay { w.mid.width() } else { w.zone.width() };
                    len = len.max(row.saturating_add(rx.saturating_mul(2)));
                }
                if ay {
                    len = len.max(w.zone.height().saturating_add(ry.saturating_mul(2)));
                }
            }
            K_MERGE | K_MIX => len = len.max(w.zone.width()),
            // E2c：feDisplacementMap（1 行の読む画素の位置）
            K_DISP => len = len.max(w.zone.width().saturating_add(1) / 2),
            // E2d：照明（行の置き場を使わない）
            K_LIGHT => {}
            // E2e：feTurbulence（行の置き場を使わない）
            K_TURB => {}
            _ => {}
        }
    }
    (px.saturating_mul(4), len.saturating_mul(4))
}

/// 値 `v` を読み手の色の空間 `linear` で 1 画素読む手間（同じ空間の 8 ビット・α・透明・決まった色は写すだけ。色の段の連鎖は
/// 元を読み段を当てて、読み手の空間へ直して置く）。
fn read_cost(prims: &[PlanPrim], v: Val, linear: u8) -> u64 {
    match v.0 {
        V_CHAIN => prims.get(v.2 as usize).map_or(cost::FILTER_COPY, |h| {
            let conv = if h.linear != linear { cost::FILTER_CONVERT } else { 0 };
            h.vcost.saturating_add(conv).saturating_add(cost::COLOR_STORE)
        }),
        V_SOURCE | V_SLOT if v.1 != linear => cost::FILTER_CONVERT,
        _ => cost::FILTER_COPY,
    }
}

/// 読み手 1 つの段の並びの 1 段を作る手間のうち、下へたどる分（並びに積む分は `MVec::push` が払う）。
const LEVEL_WALK: u64 = cost::OP_STEP * 2;

/// 値 `v` の色の段の連鎖の深さ（連鎖でなければ 0）。
fn chain_depth(prims: &[PlanPrim], v: Val) -> u64 {
    match v.0 {
        V_CHAIN => prims.get(v.2 as usize).map_or(0, |h| u64::from(h.vdepth)),
        _ => 0,
    }
}

/// 値 `v` の読み手を作る手間（決まった色は読み手の空間へ 1 度直す。色の段の連鎖は段の並びを作る）。見積もりの式。
fn reader_cost(prims: &[PlanPrim], v: Val) -> u64 {
    reader_walk(prims, v).saturating_add(chain_depth(prims, v).saturating_mul(push_cost(LEVEL_BYTES)))
}

/// [`reader_cost`] のうち、段の並びに積む分（`MVec::push` が自分で払う）を除いた分。描く段はこれを払ってから [`Reader::new`]
/// を呼ぶ。
fn reader_walk(prims: &[PlanPrim], v: Val) -> u64 {
    cost::FILTER_READER.saturating_add(chain_depth(prims, v).saturating_mul(LEVEL_WALK))
}

/// 局所の面の最後の写しの画素 1 つの手間（置く手間は別）：置いた空間 `vlinear` のまま 4 画素を読んで（1 つ `per`）混ぜ、
/// linearRGB なら sRGB へ 1 度戻す（[`bilinear`]）。
fn local_copy_cost(per: u64, vlinear: u8) -> u64 {
    let conv = if vlinear != 0 { cost::FILTER_CONVERT } else { 0 };
    per.saturating_mul(4).saturating_add(cost::FILTER_BILINEAR).saturating_add(conv)
}

/// 入力 `j` を読み手の色の空間 `linear` で 1 画素読む手間。
fn input_cost(prims: &[PlanPrim], j: Option<u32>, i: usize, linear: u8) -> u64 {
    read_cost(prims, value_in(prims, j, i), linear)
}

/// 入りの値 `v` を空間 `linear` の乗算済み 8 ビットで中の区域 `m` へ写す手間（[`fill_mid`] の払いの上限：読み手 1 つ・行ごとの
/// 分・画素ごとに読んで置く分）。
fn mid_work(prims: &[PlanPrim], v: Val, linear: u8, m: PixelBox) -> u64 {
    reader_cost(prims, v)
        .saturating_add(m.height().saturating_mul(cost::OP_STEP))
        .saturating_add(m.area().saturating_mul(read_cost(prims, v, linear).saturating_add(cost::FILTER_PUT)))
}

/// 1 本の行（列）のぼかしの手間：決まった分・入る `n_in` 個を読む（1 つ `rc`）・3 つの箱の走る和・出る `n_out` 個を丸めて置く。
const fn blur_line_work(n_in: u64, n_out: u64, rc: u64) -> u64 {
    cost::OP_STEP
        .saturating_add(n_in.saturating_mul(rc.saturating_add(cost::BLUR_SUM)))
        .saturating_add(n_out.saturating_mul(cost::BLUR_OUT))
}

/// 1 本の行（列）の feMorphology の手間：決まった分・入る `n_in` 個を読む（1 つ `rc`）・前からと後ろからの走る最小（最大）・
/// 出る `n_out` 個を求めて置く。半径に依らない。
const fn morph_line_work(n_in: u64, n_out: u64, rc: u64) -> u64 {
    cost::OP_STEP
        .saturating_add(n_in.saturating_mul(rc.saturating_add(cost::MORPH_RUN.saturating_mul(2))))
        .saturating_add(n_out.saturating_mul(cost::MORPH_OUT))
}

/// プリミティブ `p`（ぼかしか feMorphology）の 1 本の行（列）の手間。
const fn line_work(p: &PlanPrim, n_in: u64, n_out: u64, rc: u64) -> u64 {
    if p.kind == K_MORPH { morph_line_work(n_in, n_out, rc) } else { blur_line_work(n_in, n_out, rc) }
}

/// 最後の写し：描く座標系の矩形（下の層の矩形と交わる所に写す）と、局所の面なら描く先 → 局所の変形（双線形か最近傍で引く）、
/// [`PlanFilter::copy`]。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Final {
    pub(crate) out: PixelBox,
    pub(crate) inv: Option<Transform>,
    pub(crate) copy: u32,
    pub(crate) tight: PixelBox,
}

/// filter `f` の最後の写し（格子なら最後のプリミティブの区域 `work`、局所の面なら出力の矩形 ∩ 外の要る範囲 `outer`）。
pub(crate) fn final_of<Z: ZoneArr + ?Sized>(f: &PlanFilter, n: usize, work: &Z, outer: PixelBox) -> Final {
    if f.local != 0 {
        return Final { out: meet(f.out, outer), inv: Some(f.inv), copy: f.copy, tight: f.tight };
    }
    let out = n.checked_sub(1).map_or(PixelBox::EMPTY, |l| work.zm(l).0);
    Final { out, inv: None, copy: COPY_SIXTEENTHS, tight: GEOM }
}

/// プリミティブを求めて最後の値を下の層へ写す手間（範囲の見積もりと全体の見積もりが同じ式を払う。描く段はこの内で払う）。
/// `fin` は最後の写し（矩形は下の層の矩形と交わる前のもの）。
pub(crate) fn work_of<Z: ZoneArr + ?Sized>(prims: &[PlanPrim], inputs: &[u32], work: &Z, fin: &Final) -> u64 {
    let mut total = 0u64;
    for (i, p) in prims.iter().enumerate() {
        total = total.saturating_add(cost::OP_STEP);
        // 要素を指す feImage：残した層の並びを 1 つ進める分（区域が空でも。層はプリミティブの順に並ぶ）
        if p.kind == K_ELEMENT {
            total = total.saturating_add(cost::OP_STEP);
        }
        let (zone, mid) = work.zm(i);
        let w = Work { need: PixelBox::EMPTY, zone, mid };
        let z = w.zone;
        if z.is_empty() {
            continue;
        }
        let ins = inputs_of(p, inputs);
        match p.kind {
            // 要素を指す feImage：残した層を区画へ写す（M4 の単位 E1c）
            K_ELEMENT => {
                total = total
                    .saturating_add(z.height().saturating_mul(cost::OP_STEP))
                    .saturating_add(z.area().saturating_mul(cost::FILTER_COPY.saturating_add(cost::FILTER_PUT)));
            }
            // data: の画像の feImage：画素ごとに覆いを求め、画像の段から引いて置く
            K_RASTER => {
                total = total
                    .saturating_add(cost::OP_STEP.saturating_mul(4))
                    .saturating_add(z.height().saturating_mul(cost::OP_STEP))
                    .saturating_add(z.area().saturating_mul(RASTER_PIXEL.saturating_add(cost::FILTER_PUT)));
            }
            K_BLUR | K_MORPH => {
                let rc = input_cost(prims, ins.first().copied(), i, p.linear);
                let (rx, ry) = spread(p);
                let (rx, ry) = (rx.unsigned_abs(), ry.unsigned_abs());
                let (ax, ay) = passes(p);
                total = total.saturating_add(reader_cost(prims, value_in(prims, ins.first().copied(), i)));
                if ax && ay {
                    let m = w.mid;
                    total = total
                        .saturating_add(m.height().saturating_mul(line_work(
                            p,
                            m.width().saturating_add(rx.saturating_mul(2)),
                            m.width(),
                            rc,
                        )))
                        .saturating_add(cost::FILTER_READER)
                        .saturating_add(z.width().saturating_mul(line_work(
                            p,
                            z.height().saturating_add(ry.saturating_mul(2)),
                            z.height(),
                            cost::FILTER_COPY,
                        )));
                } else if ax {
                    total = total.saturating_add(z.height().saturating_mul(line_work(
                        p,
                        z.width().saturating_add(rx.saturating_mul(2)),
                        z.width(),
                        rc,
                    )));
                } else if ay {
                    total = total.saturating_add(z.width().saturating_mul(line_work(
                        p,
                        z.height().saturating_add(ry.saturating_mul(2)),
                        z.height(),
                        rc,
                    )));
                } else {
                    total = total
                        .saturating_add(z.height().saturating_mul(cost::OP_STEP))
                        .saturating_add(z.area().saturating_mul(rc.saturating_add(cost::FILTER_PUT)));
                }
            }
            K_MERGE => {
                // 行ごとに入力ごとの読み手を作り、画素ごとに読んで重ね、層ごとに丸めて置く
                let mut per = cost::FILTER_PUT;
                let mut row = cost::OP_STEP;
                for &j in ins {
                    per = per.saturating_add(input_cost(prims, Some(j), i, p.linear)).saturating_add(cost::MERGE_PIXEL);
                    row = row
                        .saturating_add(reader_cost(prims, value_in(prims, Some(j), i)))
                        .saturating_add(cost::OP_STEP);
                }
                total =
                    total.saturating_add(z.height().saturating_mul(row)).saturating_add(z.area().saturating_mul(per));
            }
            // 2 つの入りを重ねる：道を決める読み手 2 つ（1 度）・行ごとに読み手 2 つ・画素ごとに 2 つを読んで重ねて置く
            K_MIX => {
                let v1 = value_in(prims, ins.first().copied(), i);
                let v2 = value_in(prims, ins.get(1).copied(), i);
                let readers = reader_cost(prims, v1).saturating_add(reader_cost(prims, v2));
                let row = cost::OP_STEP.saturating_mul(3).saturating_add(readers);
                let per = read_cost(prims, v1, p.linear)
                    .saturating_add(read_cost(prims, v2, p.linear))
                    .saturating_add(cost::FILTER_MIX)
                    .saturating_add(cost::FILTER_PUT);
                total = total
                    .saturating_add(readers)
                    .saturating_add(z.height().saturating_mul(row))
                    .saturating_add(z.area().saturating_mul(per));
            }
            // feConvolveMatrix が決まった色を丸めずに読む（[`PlanPrim::flat`]）：読み手 1 つ。読む箱の全体が決まった色なら
            // 1 画素を求めて区域に置き、1 × 1 の核は画素ごとに 1 つ読んで核を当てて置く
            K_CONV if p.flat != 0 => {
                let v = value_in(prims, ins.first().copied(), i);
                let n = u64::from(p.d[0]).saturating_mul(u64::from(p.d[1]));
                let one = read_cost(prims, v, p.linear).saturating_add(conv::pixel_work(n, p.keep != 0));
                let (first, per) = if p.flat == FLAT_ALL { (one, cost::FILTER_PUT) } else { (0, one) };
                total = total
                    .saturating_add(reader_cost(prims, v))
                    .saturating_add(first)
                    .saturating_add(z.height().saturating_mul(cost::OP_STEP))
                    .saturating_add(z.area().saturating_mul(per));
            }
            // feConvolveMatrix：入りを中の区画に写し（読み手 1 つ）、区域の画素ごとに核を当てて置く（[`conv::pixel_work`]）
            K_CONV => {
                let v = value_in(prims, ins.first().copied(), i);
                let n = u64::from(p.d[0]).saturating_mul(u64::from(p.d[1]));
                total = total
                    .saturating_add(mid_work(prims, v, p.linear, w.mid))
                    .saturating_add(z.height().saturating_mul(cost::OP_STEP))
                    .saturating_add(z.area().saturating_mul(conv::pixel_work(n, p.keep != 0)));
            }
            // feDisplacementMap（M4 の単位 E2c）
            K_DISP => {
                let vs = (value_in(prims, ins.first().copied(), i), value_in(prims, ins.get(1).copied(), i));
                total = total.saturating_add(disp::work(prims, p, vs, z));
            }
            // 照明（M4 の単位 E2d）
            K_LIGHT => {
                let v = value_in(prims, ins.first().copied(), i);
                total = total.saturating_add(light::work(prims, p, v, (z, w.mid)));
            }
            // feTurbulence（M4 の単位 E2e）
            K_TURB => total = total.saturating_add(turb::work(p, z)),
            // 影：読み手 1 つと影の色・画素ごとに 4 画素を読んで混ぜて置く（[`shadow_per`]）
            K_SHADOW => {
                let v = value_in(prims, ins.first().copied(), i);
                let per = shadow_per(read_cost(prims, v, p.linear));
                total = total
                    .saturating_add(reader_cost(prims, v))
                    .saturating_add(cost::FILTER_CONVERT)
                    .saturating_add(z.height().saturating_mul(cost::OP_STEP))
                    .saturating_add(z.area().saturating_mul(per));
            }
            // 深さの上限の色の段・タイル：自分の連鎖を読んで区画に置く（ADR-207 (13)）
            K_COLOR | K_TILE if producer(p, i) => {
                let v = own_chain(p, i);
                total = total
                    .saturating_add(reader_cost(prims, v))
                    .saturating_add(z.height().saturating_mul(cost::OP_STEP))
                    .saturating_add(
                        z.area().saturating_mul(read_cost(prims, v, p.linear).saturating_add(cost::FILTER_PUT)),
                    );
            }
            _ => {}
        }
    }
    // 最後の写し（sRGB に戻して 1 度だけ丸める。局所の面は 4 画素を読んで双線形で混ぜる）
    let out = fin.out;
    if let Some(last) = prims.len().checked_sub(1)
        && !out.is_empty()
    {
        let v = own_value(prims, last);
        let per = match fin.inv {
            Some(_) => local_copy_cost(read_cost(prims, v, v.1), v.1),
            None => read_cost(prims, v, 0),
        };
        total = total
            .saturating_add(reader_cost(prims, v))
            .saturating_add(out.height().saturating_mul(cost::OP_STEP))
            .saturating_add(out.area().saturating_mul(per.saturating_add(cost::FILTER_PUT)));
    }
    total
}

// ---------------------------------------------------------------------------------------------------------------------
// 求める

/// 描く段の置き場：中身の層（乗算済みの sRGB の RGBA8。矩形 `src_b`）・区画（`slot_bytes` ずつ）・行の置き場（2 本）・要素を
/// 指す feImage の残した層（`layers` の並びと画素 `layer_px`。M4 の単位 E1c）。
pub(crate) struct Bufs<'a> {
    pub(crate) src: &'a [u8],
    pub(crate) src_b: PixelBox,
    pub(crate) slots: &'a mut [u8],
    pub(crate) slot_bytes: usize,
    pub(crate) rows: &'a mut [u64],
    pub(crate) layers: &'a dyn LayerArr,
    pub(crate) layer_px: &'a [u8],
}

/// 要素を指す feImage の残した層の並び（描く段の開いた層のうち、この filter の中身の層の上のもの。プリミティブの順）。
pub(crate) trait LayerArr {
    /// `k` 番目の層の、プリミティブの番号（filter の頭から）・矩形・[`Bufs::layer_px`] の中の位置と長さ（なければ None）。
    fn layer(&self, k: usize) -> Option<(u32, PixelBox, usize, usize)>;
}

/// 残した層のない並び。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) struct NoLayers;

impl LayerArr for NoLayers {
    fn layer(&self, _k: usize) -> Option<(u32, PixelBox, usize, usize)> {
        None
    }
}

/// data: の画像の feImage の画素を引く口（描く段が計画の塗りと画像の段から引く。このモジュールは計画の表を知らない：
/// architecture.md §2。M4 の単位 E1c）。
pub(crate) trait Rasters {
    /// 塗り `shader`（[`PlanPrim::aux`]。計画の塗りの表の番号）の、描く画素 (x, y) の色（乗算済み。なければ None）。
    fn sample(&self, shader: u32, x: i64, y: i64) -> Option<[u8; 4]>;
}

/// 画像のない口。
#[allow(dead_code, reason = "試験が読む")]
pub(crate) struct NoRasters;

impl Rasters for NoRasters {
    fn sample(&self, _shader: u32, _x: i64, _y: i64) -> Option<[u8; 4]> {
        None
    }
}

/// data: の画像の feImage の 1 画素の手間（座標を戻し、三次なら 16 点・3 線形なら 2 つの段の 4 点ずつを実数の重みで混ぜ、
/// 覆いを掛ける。画像の塗りの 1 画素（`plan::image::PIXEL`）の 4 倍：計画の試験が照らす。G で校正する）。
pub(crate) const RASTER_PIXEL: u64 = 128;

/// 画素 `i`（[i, i + 1]）と区間 [lo, hi] の重なりの長さ（覆いの 1 軸の分）。
fn cover(i: i64, lo: f64, hi: f64) -> f64 {
    let (a, b) = (i as f64, i as f64 + 1.0);
    let v = crate::math::min(b, hi) - crate::math::max(a, lo);
    if v > 0.0 { crate::math::min(v, 1.0) } else { 0.0 }
}

/// 乗算済み 8 ビットの画素に覆い `cov`（0〜1）を掛けて四捨五入する（1 ならそのまま）。
fn cover_px(c: [u8; 4], cov: f64) -> [u8; 4] {
    if cov >= 1.0 {
        return c;
    }
    let q = |v: u8| crate::math::clamp((f64::from(v) * cov + 0.5).floor(), 0.0, 255.0) as u8;
    [q(c[0]), q(c[1]), q(c[2]), q(c[3])]
}

/// 層の画素 (x, y)（矩形 `b` の外・足りない所は透明）。
fn layer_at(buf: &[u8], b: &PixelBox, x: i64, y: i64) -> [u8; 4] {
    if !holds(b, x, y) {
        return [0; 4];
    }
    let w = usize::try_from(b.width()).unwrap_or(0);
    let at = usize::try_from(y.saturating_sub(b.y0))
        .unwrap_or(0)
        .saturating_mul(w)
        .saturating_add(usize::try_from(x.saturating_sub(b.x0)).unwrap_or(0))
        .saturating_mul(4);
    match buf.get(at..at.saturating_add(4)) {
        Some(&[r, g, bl, a]) => [r, g, bl, a],
        _ => [0; 4],
    }
}

/// 最後の写しの描く先（下の層。まだ透明）：画素・1 行のバイト・左上の画素・矩形。
pub(crate) struct Target<'a> {
    pub(crate) data: &'a mut [u8],
    pub(crate) stride: usize,
    pub(crate) b: PixelBox,
}

/// 読む区画（書く区画 `skip` を除いて分けたもの）。
struct SlotView<'a> {
    lo: &'a [u8],
    hi: &'a [u8],
    skip: u32,
    sb: usize,
}

impl<'a> SlotView<'a> {
    fn slot(&self, s: u32) -> &'a [u8] {
        let sb = self.sb;
        if s < self.skip {
            let at = (s as usize).saturating_mul(sb);
            self.lo.get(at..at.saturating_add(sb)).unwrap_or(&[])
        } else if s > self.skip && s != NO_SLOT {
            let at = (s.saturating_sub(self.skip).saturating_sub(1) as usize).saturating_mul(sb);
            self.hi.get(at..at.saturating_add(sb)).unwrap_or(&[])
        } else {
            &[]
        }
    }
}

/// 区画 `s` を書く口に分ける（読む区画と、書く区画）。
fn split_slots(slots: &mut [u8], s: u32, sb: usize) -> (SlotView<'_>, &mut [u8]) {
    if s == NO_SLOT {
        return (SlotView { lo: slots, hi: &[], skip: NO_SLOT, sb }, &mut []);
    }
    let at = (s as usize).saturating_mul(sb);
    let (lo, rest) = slots.split_at_mut_checked(at.min(slots.len())).unwrap_or((&mut [], &mut []));
    let (mid, hi) = rest.split_at_mut_checked(sb.min(rest.len())).unwrap_or((&mut [], &mut []));
    (SlotView { lo, hi, skip: s, sb }, mid)
}

/// sRGB → linearRGB（0〜1）。
fn s2l(u: f64) -> f64 {
    if u <= 0.04045 { u / 12.92 } else { crate::math::pow((u + 0.055) / 1.055, 2.4) }
}

/// linearRGB → sRGB（0〜1）。
fn l2s(u: f64) -> f64 {
    if u <= 0.003_130_8 { u * 12.92 } else { 1.055 * crate::math::pow(u, 1.0 / 2.4) - 0.055 }
}

/// 色の空間の直し（0：なし・1：sRGB → linear・2：linear → sRGB）。
fn convert(u: f64, k: u8) -> f64 {
    match k {
        1 => s2l(u),
        2 => l2s(u),
        _ => u,
    }
}

/// f64 の 0〜255 を 0〜`hi` の整数に丸める（四捨五入）。
fn round8(v: f64, hi: u8) -> u8 {
    // NaN は 0（`math::clamp` は NaN を上の端にする。D2b1 の 1 回目のレビュー）
    if v.is_nan() {
        return 0;
    }
    crate::math::clamp(v.round(), 0.0, f64::from(hi)) as u8
}

/// feDropShadow の影の色の丸めない形：自分の空間の乗算済み f32 の色（色は f32(r)·f32(1/255)、linearRGB なら f32 の変換の段で
/// 直し、f32(A)·f32(1/255) を掛ける）と、8 ビットの α A = ⌊f32(α)·255 + 0.5⌋（積は f32。CSS の色の f32 の α 0.7 も 179）。
/// Chrome 158 で照らした形。M4 の単位 E1b）。`c` は r・g・b が sRGB の 0〜255、α が 0〜1。
fn shadow_paint(c: [f64; 4], linear: u8) -> ([f32; 3], u8) {
    let a8 = shadow_a8(c);
    let af = f32::from(a8) * INV255;
    let px = [0usize, 1, 2].map(|k| (crate::math::clamp(c.get(k).copied().unwrap_or(0.0), 0.0, 255.0) as f32) * INV255);
    let u = color::convert([px[0], px[1], px[2], 1.0], if linear != 0 { 1 } else { 0 });
    ([u[0] * af, u[1] * af, u[2] * af], a8)
}

/// feDropShadow の影の色の 8 ビットの α A = ⌊f32(α)·255 + 0.5⌋（積は f32）。
fn shadow_a8(c: [f64; 4]) -> u8 {
    round8(f64::from((c[3] as f32) * 255.0), 255)
}

/// 影の色を直す空間（[`SHADOW_RAW`] なら直さない）。
fn paint_space(p: &PlanPrim) -> u8 {
    if p.aux == SHADOW_RAW { 0 } else { p.linear }
}

/// feDropShadow の影の色の 8 ビットの形（[`shadow_paint`] の色を `to8`）：入りが 8 ビットのまま読める値の影に掛ける。
fn shadow_color(c: [f64; 4], linear: u8) -> [u8; 4] {
    let (u, a8) = shadow_paint(c, linear);
    [color::to8(u[0]), color::to8(u[1]), color::to8(u[2]), a8]
}

/// 読み手の色の段の並びの 1 段（上から下へ。M4 の単位 E1a）：段の値の切る矩形（上の座標）・上の座標から段の座標へのずらし・
/// 色の段（計画の `fcolors` の番号。タイルは [`NO_OP`]）・段のあとに上の空間へ直す変換（[`conv_code`]）・タイルの折り返す
/// 矩形（ずらしたあとの座標をこの矩形へ折り返す。タイルでなければ空。M4 の単位 E1b）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Level {
    pub(crate) crop: PixelBox,
    pub(crate) shift: [i64; 2],
    pub(crate) tile: PixelBox,
    pub(crate) op: u32,
    pub(crate) conv: u32,
}

/// [`Level::conv`] に足す印：上の段が、段の値を 8 ビットに置いてから読む（feDisplacementMap の地図として読むときだけ。[`disp::F_LAID`]。
/// M4 の単位 E2c）。置く前と置いたあとの変換の番号（[`conv_code`]）が [`LAID_PRE`]・[`LAID_POST`] の位置に入る。
const LAID: u32 = 256;
const LAID_PRE: u32 = 9;
const LAID_POST: u32 = 11;

/// 空間 `from` の値を、色の段の印 `flat` のとおりに 8 ビットに置いて、空間 `to` で読む印（置かなければ 0）。
fn laid_code(from: u8, flat: u8, to: u8) -> u32 {
    if flat & disp::F_LAID == 0 {
        return 0;
    }
    let at = u8::from(flat & disp::F_LAID_LINEAR != 0);
    LAID | (u32::from(conv_code(from, at)) << LAID_PRE) | (u32::from(conv_code(at, to)) << LAID_POST)
}

/// 乗算しない値を [`laid_code`] の印 `code` のとおりに、置く空間の乗算済み 8 ビットに置いて読み直す。
fn placed(c: Px, code: u32) -> Px {
    let conv = |c: Px, at: u32| match at & 3 {
        0 => c,
        v => color::convert(c, v as u8),
    };
    conv(color::load8(color::store8(color::premul(conv(c, code >> LAID_PRE)))), code >> LAID_POST)
}

/// 色の段のない段（タイル）の [`Level::op`]。
const NO_OP: u32 = u32::MAX;

impl Plain for Level {}

/// [`Level`] の大きさ（描く段の置き場）。
pub(crate) const LEVEL_BYTES: u64 = size_of::<Level>() as u64;

/// 段の切る矩形で見た位置（外になった段の番号・元を読む位置。[`Reader::locate`]）。
type Spot = (usize, i64, i64);

/// 遅れた値を読み手の色の空間で読む口。色の段の連鎖は、段の並び `levels`（上から下）と元（`base` など）を持つ。
struct Reader<'a> {
    base: u8,
    /// 元から読み手の空間への変換（連鎖なら元からいちばん下の段の空間への変換の段）
    conv: u8,
    shift: [i64; 2],
    crop: PixelBox,
    /// 置いた画素（中身の層か区画）とその矩形
    buf: &'a [u8],
    rect: PixelBox,
    /// 決まった色の読み手の空間の乗算済み 8 ビット（連鎖でない値）と、連鎖の元の乗算しない f32（sRGB）
    c8: [u8; 4],
    cu: Px,
    /// 決まった色を読み手の空間へ直すか（1）と、f32 の変換の段で直した乗算済み f32（feMerge の 2 つ目からの入りで丸めずに読む。
    /// 読み手を作るときに 1 度だけ求める）
    cconv: u8,
    cf: Px,
    levels: &'a [Level],
    colors: &'a [ColorOp],
    /// 段の並びに色の段がある（なければタイルだけの並び：連鎖でない値を折り返した位置で読む。M4 の単位 E1b）
    ops: bool,
    /// 連鎖の段がすべて透明を透明のまま返す（局所の面の写しで、区域の外の画素を透明の元として混ぜてから段を当てられる）
    keeps: bool,
    /// 1 画素の手間（[`read_cost`]）
    cost: u64,
    /// 元がタイルの区画（入りを 8 ビットに置いて折り返した値。2 つの入りと影は highp で読む。M4 の単位 E1b）
    tiled: bool,
    /// 段の並びに、色の段の読み手の側で折り返すタイル（[`PlanPrim::paint_wrap`]）がある（2 つの入りと影は highp で読む。
    /// 折り返さないタイルの段は座標の恒等で、Chrome と同じく入りの値のまま読む。M4 の単位 E1b の 9 回目のレビュー）
    wtile: bool,
    /// 値が空間の違う値を通すだけのプリミティブを通った（[`PlanPrim::vcross`]。空間を直す値として highp で読む）
    cross: bool,
    /// feDisplacementMap の地図として読む（[`disp::F_LAID`] の色の段の入りを 8 ビットに置く。M4 の単位 E2c）
    map: bool,
    /// いちばん下の色の段が、元を 8 ビットに置いてから読む印（[`laid_code`]。`map` のときだけ）
    laid: u32,
}

/// 読み手の置き場（区画と中身の層・色の段の表）。
#[derive(Clone, Copy)]
struct Env<'s, 'a> {
    prims: &'s [PlanPrim],
    inputs: &'s [u32],
    work: &'s [Work],
    src: (&'a [u8], PixelBox),
    colors: &'a [ColorOp],
}

impl<'a> Reader<'a> {
    /// 連鎖でない遅れた値 `v` の元を、読み手の空間 `linear` で読む口（決まった色は読み手の空間の乗算済み 8 ビットに 1 度直す）。
    fn plain(env: &Env<'_, 'a>, v: Val, linear: u8, slots: &SlotView<'a>) -> Reader<'a> {
        let (base, vlin, vsrc, shift, crop, vcross) = v;
        let mut r = Reader {
            base,
            conv: if base == V_SOURCE || base == V_SLOT { conv_code(vlin, linear) } else { 0 },
            shift,
            crop,
            buf: &[],
            rect: PixelBox::EMPTY,
            c8: [0; 4],
            cu: [0.0; 4],
            cconv: if base == V_CONST { conv_code(0, linear) } else { 0 },
            cf: [0.0; 4],
            levels: &[],
            colors: env.colors,
            ops: false,
            keeps: true,
            cost: read_cost(env.prims, v, linear),
            tiled: base == V_SLOT && env.prims.get(vsrc as usize).is_some_and(|p| p.kind == K_TILE),
            wtile: false,
            cross: vcross != 0,
            map: false,
            laid: 0,
        };
        match base {
            V_SOURCE | V_ALPHA => {
                r.buf = env.src.0;
                r.rect = env.src.1;
            }
            V_SLOT => {
                if let (Some(p), Some(w)) = (env.prims.get(vsrc as usize), env.work.get(vsrc as usize)) {
                    r.buf = slots.slot(p.slot);
                    r.rect = w.zone;
                }
            }
            V_CONST => {
                // 決まった色（sRGB の 0〜255 と α）を読み手の空間の乗算済みにする（同じ空間なら c·α。feFlood は値を失わない）
                let c = env.prims.get(vsrc as usize).map_or([0.0; 4], |p| p.color);
                let a = crate::math::clamp(c[3], 0.0, 1.0);
                let a8 = round8(a * 255.0, 255);
                for k in 0..3usize {
                    let v = c.get(k).copied().unwrap_or(0.0);
                    let f = if linear != 0 { s2l(v / 255.0) * a * 255.0 } else { v * a };
                    if let (Some(y), Some(u)) = (r.c8.get_mut(k), r.cu.get_mut(k)) {
                        *y = round8(f, a8);
                        // 連鎖の元：乗算しない f32（Chrome の f32 の道。ADR-207）
                        *u = (crate::math::clamp(v, 0.0, 255.0) / 255.0) as f32;
                    }
                }
                r.c8[3] = a8;
                r.cu[3] = a as f32;
                r.cf = color::premul(color::convert(r.cu, r.cconv));
            }
            _ => {}
        }
        r
    }

    /// 遅れた値 `v`（[`value_in`] か [`own_value`]）を、読み手の空間 `linear` で読む口。色の段の連鎖は段の並びを `lv` に作る
    /// （容量は連鎖の段の数以上。手間は呼び手が [`reader_walk`] で払い、並びに積む分は `MVec::push` が払う。合わせて
    /// [`reader_cost`]）。
    fn new(
        env: &Env<'_, 'a>,
        v: Val,
        linear: u8,
        slots: &SlotView<'a>,
        lv: &'a mut MVec<'_, Level>,
    ) -> Result<Reader<'a>, Error> {
        if v.0 != V_CHAIN {
            return Ok(Reader::plain(env, v, linear, slots));
        }
        lv.clear();
        let (mut h, mut sh, mut cr, mut above) = (v.2 as usize, v.3, v.4, linear);
        let mut base = VAL_EMPTY;
        let (mut keeps, mut ops, mut wtile, mut lay) = (true, false, false, 0u8);
        for _ in 0..env.prims.len() {
            let Some(p) = env.prims.get(h) else { break };
            if p.kind == K_TILE {
                // タイル：座標だけの段（空間を直さない）
                lv.push(Level { crop: cr, shift: sh, tile: p.tile, op: NO_OP, conv: 0 })?;
                wtile |= p.paint_wrap != 0;
            } else {
                let conv = u32::from(conv_code(p.linear, above)) | laid_code(p.linear, lay, above);
                lay = p.flat;
                lv.push(Level { crop: cr, shift: sh, tile: PixelBox::EMPTY, op: p.aux, conv })?;
                keeps &= p.clear != 0;
                ops = true;
                above = p.linear;
            }
            let w = value_in(env.prims, inputs_of(p, env.inputs).first().copied(), h);
            if w.0 == V_CHAIN && (w.2 as usize) < h {
                (h, sh, cr) = (w.2 as usize, w.3, w.4);
                continue;
            }
            base = w;
            break;
        }
        let mut r = Reader::plain(env, base, above, slots);
        // 元からいちばん下の段の空間への変換は f32 の段（色を持たない透明・SourceAlpha は直さない）
        r.conv = space_of(env.prims, base).map_or(0, |l| conv_code(l, above));
        r.levels = lv.as_slice();
        r.ops = ops;
        r.keeps = keeps;
        r.wtile = wtile;
        r.laid = laid_code(space_of(env.prims, base).unwrap_or(above), lay, above);
        r.cross = v.5 != 0;
        r.cost = read_cost(env.prims, v, linear);
        Ok(r)
    }

    /// 1 画素の 1 読みの手間（[`read_cost`] と同じ）。
    fn cost(&self) -> u64 {
        self.cost
    }

    /// 置いた画素（乗算済み 8 ビット。元の空間）。切る矩形・置いた矩形の外は透明。
    fn stored(&self, x: i64, y: i64) -> [u8; 4] {
        if !holds(&self.crop, x, y) {
            return [0; 4];
        }
        let (qx, qy) = (x.saturating_sub(self.shift[0]), y.saturating_sub(self.shift[1]));
        if !holds(&self.rect, qx, qy) {
            return [0; 4];
        }
        let w = self.rect.width() as usize;
        let at = (qy.saturating_sub(self.rect.y0) as usize)
            .saturating_mul(w)
            .saturating_add(qx.saturating_sub(self.rect.x0) as usize)
            .saturating_mul(4);
        let mut v = [0u8; 4];
        if let Some(s) = self.buf.get(at..at.saturating_add(4)) {
            for (o, x) in v.iter_mut().zip(s) {
                *o = *x;
            }
        }
        v
    }

    /// 連鎖でない値の、読み手の空間の乗算済み 8 ビット（1 度だけ丸める。ADR-198 (1)(c)）。
    fn plain_q8(&self, x: i64, y: i64) -> [u8; 4] {
        match self.base {
            V_CONST => {
                if holds(&self.crop, x, y) {
                    self.c8
                } else {
                    [0; 4]
                }
            }
            V_ALPHA => {
                let s = self.stored(x, y);
                [0, 0, 0, s[3]]
            }
            V_SOURCE | V_SLOT => {
                let s = self.stored(x, y);
                let a = s[3];
                if self.conv == 0 || a == 0 {
                    return [s[0].min(a), s[1].min(a), s[2].min(a), a];
                }
                let al = f64::from(a) / 255.0;
                let mut o = [0u8, 0, 0, a];
                for k in 0..3usize {
                    let c = f64::from(s.get(k).copied().unwrap_or(0));
                    let u = crate::math::min(c * 255.0 / f64::from(a), 255.0) / 255.0;
                    if let Some(x) = o.get_mut(k) {
                        *x = round8(convert(u, self.conv) * al * 255.0, a);
                    }
                }
                o
            }
            _ => [0; 4],
        }
    }

    /// 連鎖の元の乗算しない f32（元の座標 (x, y)）。
    fn base_px(&self, x: i64, y: i64) -> Px {
        match self.base {
            V_SOURCE | V_SLOT => color::load8(self.stored(x, y)),
            V_ALPHA => color::load8([0, 0, 0, self.stored(x, y)[3]]),
            V_CONST if holds(&self.crop, x, y) => self.cu,
            _ => [0.0; 4],
        }
    }

    /// 色の段の連鎖の段の切る矩形を上から見る：外になった段の番号（その段の値は透明。すべての内なら段の数）と、元を読む位置。
    fn locate(&self, x: i64, y: i64) -> Spot {
        let (mut px, mut py) = (x, y);
        for (k, l) in self.levels.iter().enumerate() {
            if !holds(&l.crop, px, py) {
                return (k, px, py);
            }
            px = px.saturating_sub(l.shift[0]);
            py = py.saturating_sub(l.shift[1]);
            if !l.tile.is_empty() {
                px = wrap(px, l.tile.x0, l.tile.x1);
                py = wrap(py, l.tile.y0, l.tile.y1);
            }
        }
        (self.levels.len(), px, py)
    }

    /// 色の段のない並び（タイルだけ）の、元を読む位置（段の切る矩形の外なら None：透明）。
    fn spot(&self, x: i64, y: i64) -> Option<(i64, i64)> {
        if self.levels.is_empty() {
            return Some((x, y));
        }
        let (stop, px, py) = self.locate(x, y);
        (stop == self.levels.len()).then_some((px, py))
    }

    /// 乗算しない f32 の元 `c`（`stop` が段の数のときだけ使う。ほかは透明）に、段 `stop` より上の段を下から当てた乗算しない
    /// f32。段の間は乗算して外し直す。
    fn run(&self, c: Px, stop: usize) -> Px {
        let mut c = if stop == self.levels.len() { c } else { [0.0; 4] };
        let mut fresh = true;
        if stop == self.levels.len() {
            if self.map && self.laid != 0 {
                c = placed(c, self.laid);
                fresh = self.laid >> LAID_POST == 0;
            } else if self.conv != 0 {
                c = color::convert(c, self.conv);
                fresh = false;
            }
        }
        for l in self.levels.iter().take(stop).rev() {
            // タイルは座標だけ（値を変えない）
            if l.op == NO_OP {
                continue;
            }
            if !fresh {
                c = color::round_trip(c);
            }
            c = color::apply(self.colors.get(l.op as usize).unwrap_or(&OP_IDENTITY), c);
            fresh = false;
            if self.map && l.conv & LAID != 0 {
                c = placed(color::round_trip(c), l.conv);
                fresh = l.conv >> LAID_POST == 0;
            } else if l.conv & 3 != 0 {
                c = color::convert(color::round_trip(c), (l.conv & 3) as u8);
            }
        }
        c
    }

    /// 色の段の連鎖の、読み手の空間の乗算済み f32（0〜1。ADR-207）：上から段の切る矩形を見て、外なら（その段の値は透明）
    /// その上の段から透明に当て、すべての内なら元を読んで下から当てる。段の間は乗算して外し直す。
    fn chain(&self, x: i64, y: i64) -> Px {
        self.chain_at(self.locate(x, y))
    }

    /// [`Reader::chain`] の、[`Reader::locate`] で見た位置からの値。
    fn chain_at(&self, (stop, px, py): Spot) -> Px {
        let base = if stop == self.levels.len() { self.base_px(px, py) } else { [0.0; 4] };
        color::premul(self.run(base, stop))
    }

    /// 元の乗算済み（0〜255 の f64）と、決まった色の切る矩形の内か（局所の面の写しで混ぜる元）。
    fn base_mix(&self, x: i64, y: i64) -> ([f64; 4], bool) {
        match self.base {
            V_SOURCE | V_SLOT => (self.stored(x, y).map(f64::from), true),
            V_ALPHA => ([0.0, 0.0, 0.0, f64::from(self.stored(x, y)[3])], true),
            V_CONST if holds(&self.crop, x, y) => (color::premul(self.cu).map(|v| f64::from(v) * 255.0), true),
            V_CONST => ([0.0; 4], false),
            _ => ([0.0; 4], true),
        }
    }

    /// 局所の面の最後の写しの連鎖の値：4 画素（`at`。区域の外は `None`）の元を重み `w` で混ぜてから、段をすべて当てた乗算済み
    /// f32（Chrome は色の段を写したあとに描く先の画素ごとに当てる。ADR-207 (7)）。重み 0 の画素は見ない。区域の外の画素は
    /// 元を透明として混ぜ、連鎖が透明を塗るなら、段を当てた値に区域の内の重みの和を掛ける（区域の縁：Chrome に近い形）。区域の
    /// 内で段の切る矩形の外の画素があり、連鎖が透明を塗るなら `None`（呼び手は画素ごとに段を当ててから混ぜる）。決まった色の
    /// 元が重みのある画素でみな切る矩形の内なら、混ぜずにその色（格子の道と同じ値）。
    fn mixed(&self, at: &[Option<Spot>; 4], w: &[f64; 4]) -> Option<Px> {
        let n = self.levels.len();
        let mut acc = [0.0f64; 4];
        let mut all = true;
        let (mut inner, mut cut) = (0.0f64, false);
        for (l, &wk) in at.iter().zip(w) {
            if wk == 0.0 {
                continue;
            }
            match *l {
                Some((stop, px, py)) if stop == n => {
                    let (s, inside) = self.base_mix(px, py);
                    all &= inside;
                    inner += wk;
                    for (o, v) in acc.iter_mut().zip(s) {
                        *o += wk * v;
                    }
                }
                Some(_) if !self.keeps => return None,
                Some(_) => all = false,
                None => {
                    all = false;
                    cut = true;
                }
            }
        }
        let c = if self.base == V_CONST && all { self.cu } else { color::load_mixed(acc) };
        let p = color::premul(self.run(c, n));
        if cut && !self.keeps {
            let m = inner as f32;
            return Some(p.map(|v| v * m));
        }
        Some(p)
    }

    /// 読み手の空間の乗算済み 8 ビット（連鎖でない値は 1 度だけ丸める：ADR-198 (1)(c)。連鎖は f32 を `to8`。タイルだけの並びは
    /// 折り返した位置の連鎖でない値）。
    fn q8(&self, x: i64, y: i64) -> [u8; 4] {
        if !self.ops {
            return self.spot(x, y).map_or([0; 4], |(x, y)| self.plain_q8(x, y));
        }
        color::store8(self.chain(x, y))
    }

    /// 読み手の空間の乗算済み f32（0〜1。feMerge の 2 つ目からの入力：連鎖でない値は、同じ空間なら 8 ビットを
    /// f32(q8·f32(1/255))、空間を直すなら Chrome と同じく元を f32 に読んで（決まった色は乗算しない f32）f32 の変換の段を当てて
    /// 乗算し、8 ビットに丸めない。連鎖は丸めない f32。ADR-207 (6)。E1a の 5 回目のレビュー）。
    fn pf(&self, x: i64, y: i64) -> Px {
        // 色の段の読み手の側で折り返すタイルと、空間の違う値を通すだけのプリミティブを通した値は、Chrome と同じく決まった色も
        // 丸めない（highp。M4 の単位 E1b の 1 回目・9 回目・10 回目のレビュー。ADR-208 (1)(e)）
        self.pf_at(x, y, self.wtile || self.cross)
    }

    /// [`Reader::pf`] の、決まった色の読み方を選ぶもの（`wide` なら同じ空間でも丸めない f32：2 つの入りを重ねる Chrome の
    /// highp の道。M4 の単位 E1b）。
    fn pf_at(&self, x: i64, y: i64, wide: bool) -> Px {
        if self.ops {
            return self.chain(x, y);
        }
        let Some((x, y)) = self.spot(x, y) else { return [0.0; 4] };
        match self.base {
            V_SOURCE | V_SLOT if self.conv != 0 => color::premul(color::convert(self.base_px(x, y), self.conv)),
            V_CONST if self.cconv != 0 || wide => {
                if holds(&self.crop, x, y) {
                    self.cf
                } else {
                    [0.0; 4]
                }
            }
            _ => self.plain_q8(x, y).map(|v| f32::from(v) * INV255),
        }
    }

    /// Chrome が 2 つの入りを重ねるときに highp（f32）の道を選ばせる値か：色の段の連鎖・色の段の読み手の側で折り返すタイルを
    /// 通した値・SourceAlpha（Chrome では色の行列）・空間を直す値（空間の違う値を通すだけのプリミティブを通った値を含む。
    /// ADR-208 (1)(e)）（M4 の単位 E1b。タイルは 1 回目・9 回目、通った値は 10 回目のレビュー）。
    fn wide(&self) -> bool {
        self.ops || self.tiled || self.wtile || self.cross || self.base == V_ALPHA || self.conv != 0 || self.cconv != 0
    }
}

/// [`K_MERGE`] を描く（プリミティブ `i` の入り `ins` を区域 `z` に重ねて区画に置く）。
#[allow(clippy::too_many_arguments, reason = "描く段の置き場をまとめて渡す")]
fn merge_prim(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    (ins, i): (&[u32], usize),
    z: PixelBox,
    (slots, sb): (&mut [u8], usize),
    rows: &mut [u64],
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let (view, out) = split_slots(slots, p.slot, sb);
    let stride = (z.width() as usize).saturating_mul(4);
    let width = z.width() as usize;
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        // 1 つ目を 8 ビットに置き、2 つ目からは乗算済みの f32 を 8 ビットの重ねに src-over して層ごとに 8 ビットに
        // 置き直す（f32(s + f32(d·f32(1 − s_a)))。ADR-207）
        for (n, &j) in ins.iter().enumerate() {
            let v = value_in(env.prims, Some(j), i);
            budget.spend(reader_walk(env.prims, v).saturating_add(cost::OP_STEP))?;
            let rd = Reader::new(env, v, p.linear, &view, lv)?;
            let mut pay = Payer::new(budget, width as u64, rd.cost().saturating_add(cost::MERGE_PIXEL));
            for (k, x) in (z.x0..z.x1).enumerate() {
                pay.step()?;
                let at = k.saturating_mul(4);
                let Some(acc) = rows.get_mut(at..at.saturating_add(4)) else { continue };
                if n == 0 {
                    for (o, c) in acc.iter_mut().zip(rd.q8(x, y)) {
                        *o = u64::from(c);
                    }
                } else {
                    // feDropShadow の重ねは入りを feMerge と同じく読み、255 倍の f32 で f32(f32(s·255) + f32(D·f32(1 − s_a))) と
                    // 足して丸める（D は影の 8 ビット。.5 ちょうどの所の丸めが feMerge と違う。Chrome 158 で照らした形。M4 の
                    // 単位 E1b の 3 回目のレビュー）
                    let s = rd.pf(x, y);
                    let keep = 1.0 - s[3];
                    for (o, c) in acc.iter_mut().zip(s) {
                        let d = f32::from(u8::try_from(*o).unwrap_or(u8::MAX));
                        *o = u64::from(if p.aux == MERGE_SHADOW {
                            (c * 255.0 + d * keep).round_ties_even() as u8
                        } else {
                            color::to8(c + d * INV255 * keep)
                        });
                    }
                }
            }
        }
        let mut pay = Payer::new(budget, width as u64, cost::FILTER_PUT);
        for (k, x) in (z.x0..z.x1).enumerate() {
            pay.step()?;
            let at = k.saturating_mul(4);
            let Some(acc) = rows.get(at..at.saturating_add(4)) else { continue };
            let f = |c: usize| u8::try_from(acc.get(c).copied().unwrap_or(0)).unwrap_or(u8::MAX);
            let a = f(3);
            put(out, &z, stride, x, y, [f(0).min(a), f(1).min(a), f(2).min(a), a]);
        }
    }
    Ok(())
}

/// [`K_MIX`] を描く（2 つの入り `first`（in）・`second`（in2）を区域 `z` に重ねて区画に置く。M4 の単位 E1b）。
#[allow(clippy::too_many_arguments, reason = "描く段の置き場をまとめて渡す")]
fn mix_prim(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    (first, second): (Val, Val),
    z: PixelBox,
    (slots, sb): (&mut [u8], usize),
    rows: &mut [u64],
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    // 2 つの入りを重ねる（M4 の単位 E1b）：Chrome の道（8 ビットの lowp か f32 の highp）を演算と 2 つの入りの読み方で
    // 決め、行ごとに in2 を行の置き場に読んでから in を読んで重ねる（読み手の段の並びは 1 つ）
    let (view, out) = split_slots(slots, p.slot, sb);
    let mut hp = mix_highp(p.aux);
    for v in [first, second] {
        budget.spend(reader_walk(env.prims, v))?;
        hp |= Reader::new(env, v, p.linear, &view, lv)?.wide();
    }
    let stride = (z.width() as usize).saturating_mul(4);
    let width = z.width();
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        budget.spend(reader_walk(env.prims, second).saturating_add(cost::OP_STEP))?;
        let rd = Reader::new(env, second, p.linear, &view, lv)?;
        let mut pay = Payer::new(budget, width, rd.cost());
        for (k, x) in (z.x0..z.x1).enumerate() {
            pay.step()?;
            let at = k.saturating_mul(4);
            let Some(acc) = rows.get_mut(at..at.saturating_add(4)) else { continue };
            for (o, c) in acc.iter_mut().zip(mix_read(&rd, x, y, hp)) {
                *o = u64::from(c);
            }
        }
        budget.spend(reader_walk(env.prims, first).saturating_add(cost::OP_STEP))?;
        let rd = Reader::new(env, first, p.linear, &view, lv)?;
        let per = rd.cost().saturating_add(cost::FILTER_MIX).saturating_add(cost::FILTER_PUT);
        let mut pay = Payer::new(budget, width, per);
        for (k, x) in (z.x0..z.x1).enumerate() {
            pay.step()?;
            let at = k.saturating_mul(4);
            let Some(acc) = rows.get(at..at.saturating_add(4)) else { continue };
            let mut d = [0u32; 4];
            for (o, c) in d.iter_mut().zip(acc) {
                *o = u32::try_from(*c).unwrap_or(0);
            }
            let s = mix_read(&rd, x, y, hp);
            put(out, &z, stride, x, y, mix_px(p.aux, &p.color, s, d, hp));
        }
    }
    Ok(())
}

/// [`K_SHADOW`] を描く（入り `first` の α から影を区域 `z` に置く。M4 の単位 E1b）。
fn shadow_prim(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    first: Val,
    z: PixelBox,
    (slots, sb): (&mut [u8], usize),
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    // feDropShadow の影（M4 の単位 E1b）：ぼかした入りの α を端数のずらしで双線形に引き、影の色を掛けて置く。Chrome と
    // 同じく、入りが 8 ビットのまま読める値（ぼかしの結果・sRGB の SourceGraphic など）なら α を 8 ビットに丸めて 8 ビットの
    // 色を掛け（lowp）、色の段の連鎖・色の段の読み手の側で折り返すタイルを通した値・SourceAlpha・空間を直す値（空間の違う値を
    // 通すだけのプリミティブを通った値を含む。σ が素通しの境の未満の影の入り）なら丸めない
    // α に丸めない色を掛ける（highp。2 つの入りを重ねるものと同じ見分け）
    let (view, out) = split_slots(slots, p.slot, sb);
    budget.spend(reader_walk(env.prims, first).saturating_add(cost::FILTER_CONVERT))?;
    let rd = Reader::new(env, first, p.linear, &view, lv)?;
    let hp = rd.wide();
    let paint = if hp {
        let (u, a8) = shadow_paint(p.color, paint_space(p));
        [u[0], u[1], u[2], f32::from(a8) * INV255]
    } else {
        shadow_color(p.color, paint_space(p)).map(|v| f32::from(v) * INV255)
    };
    let stride = (z.width() as usize).saturating_mul(4);
    let per = shadow_per(rd.cost());
    // 決まった色が元の値（ずらし・色の段の連鎖を通したものも）・色の段の読み手の側で折り返すタイルを通した値・透明を塗る色の段の連鎖は、元の
    // 画素ごとの影を 16 段の重みで引く（[`shadow_flat`]。Chrome 158 で照らした形）
    let flat = rd.base == V_CONST || !rd.keeps || rd.tiled || rd.wtile;
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), per);
        for x in z.x0..z.x1 {
            pay.step()?;
            let v = if flat {
                shadow_flat(&rd, p.frac, x, y, hp, paint)
            } else {
                let s = shadow_alpha(&rd, p.frac, x, y, hp);
                paint.map(|f| color::to8(s * f))
            };
            put(out, &z, stride, x, y, v);
        }
    }
    Ok(())
}

/// 入り `v` を、プリミティブ `p` の空間の乗算済み 8 ビットで中の区画（区域 `m`）に写し、写した箱を返す（描く段は
/// `split_slots(slots, p.slot, sb)` の読む側の `slot(p.mid_slot)` と、この箱を [`layer_at`] に渡して読む）。中の区画のない
/// プリミティブ（入りの値のありうる所を読まない）は空の箱：入りをどこも透明として読む。払いは [`mid_work`] の内。
fn fill_mid(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    v: Val,
    m: PixelBox,
    slots: (&mut [u8], usize),
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<PixelBox, Error> {
    if p.mid_slot == NO_SLOT || m.is_empty() {
        return Ok(PixelBox::EMPTY);
    }
    fill_slot(env, p, v, (p.mid_slot, m), slots, lv, budget)?;
    Ok(m)
}

/// 値 `v` を、`p` の色の空間の乗算済み 8 ビットで、番号 `s` の区画の箱 `b` に置く（読み手を開く手間と、行ごと・画素ごとの
/// 払い。見積もりの側は [`work_of`] の [`K_COLOR`]・[`K_TILE`] の腕と [`mid_work`]）。
fn fill_slot(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    v: Val,
    (s, b): (u32, PixelBox),
    (slots, sb): (&mut [u8], usize),
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let (view, out) = split_slots(slots, s, sb);
    budget.spend(reader_walk(env.prims, v))?;
    let rd = Reader::new(env, v, p.linear, &view, lv)?;
    let stride = (b.width() as usize).saturating_mul(4);
    for y in b.y0..b.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, b.width(), rd.cost().saturating_add(cost::FILTER_PUT));
        for x in b.x0..b.x1 {
            pay.step()?;
            put(out, &b, stride, x, y, rd.q8(x, y));
        }
    }
    Ok(())
}

/// [`K_CONV`] を描く（入り `first` を中の区域 `m` に写してから、区域 `z` の画素ごとに核を当てて区画に置く。M4 の単位 E2b。
/// ADR-213）。核は計画の表 `kernels` の [`PlanPrim::aux`] から（gain・bias・走査の順の核）。作れなかった核
/// （[`conv::CONV_VOID`]）は透明を置く。払いは [`work_of`] の内。
#[allow(clippy::too_many_arguments, reason = "描く段の置き場をまとめて渡す")]
fn conv_prim(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    first: Val,
    (z, m): (PixelBox, PixelBox),
    (slots, sb): (&mut [u8], usize),
    kernels: &[f32],
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if p.flat != 0 {
        return conv_flat_prim(env, p, first, z, (slots, sb), kernels, lv, budget);
    }
    // 核は中の区画の値に当てる（Chrome 158 と同じ。入りの画素ごとに読み手を通さない）
    let m = fill_mid(env, p, first, m, (&mut *slots, sb), lv, budget)?;
    let (view, out) = split_slots(slots, p.slot, sb);
    let mid = view.slot(p.mid_slot);
    let (ox, oy) = (p.d[0] as usize, p.d[1] as usize);
    let n = ox.saturating_mul(oy);
    let at = p.aux as usize;
    let k = if p.aux == conv::CONV_VOID {
        None
    } else {
        kernels.get(at..at.saturating_add(n).saturating_add(conv::CONV_HEAD))
    };
    let (tx, ty) = (i64::from(p.r3[0]), i64::from(p.r3[1]));
    // 端の矩形（duplicate・wrap だけが見る）
    let e = p.tile;
    let stride = (z.width() as usize).saturating_mul(4);
    let per = if k.is_some() { conv::pixel_work(n as u64, p.keep != 0) } else { cost::FILTER_PUT };
    // preserveAlpha の中心：その画素の位置の入り（端のモードを通す：端の矩形の外の縁の画素は、寄せた・折り返した先の α）
    let center =
        |x: i64, y: i64| layer_at(mid, &m, conv::edge(x, e.x0, e.x1, p.edge), conv::edge(y, e.y0, e.y1, p.edge));
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), per);
        for x in z.x0..z.x1 {
            pay.step()?;
            let v = match k {
                Some(k) => conv::pixel(k, ox, p.keep != 0, center(x, y), |j, i| {
                    let qx = conv::edge(x.saturating_sub(tx).saturating_add(j as i64), e.x0, e.x1, p.edge);
                    let qy = conv::edge(y.saturating_sub(ty).saturating_add(i as i64), e.y0, e.y1, p.edge);
                    layer_at(mid, &m, qx, qy)
                }),
                None => [0; 4],
            };
            put(out, &z, stride, x, y, v);
        }
    }
    Ok(())
}

/// [`conv_prim`] の、入りの決まった色を 8 ビットに丸めずに読む形（[`PlanPrim::flat`]。中の区画を持たない。Chrome 158 と
/// 同じく、決まった色の乗算済み f32 のまま核を当てて、最後に 1 度だけ丸める：[`conv::pixel_wide`]）。[`FLAT_ALL`] は読む箱の
/// 全体が決まった色なので、区域のどの画素も同じ値（1 画素を求めて置く）。[`FLAT_EACH`] は 1 × 1 の核が画素ごとに、端の
/// モードを当てた位置の入り（決まった色か透明）を読む。作れなかった核は透明を置く。払いは [`work_of`] の内。
#[allow(clippy::too_many_arguments, reason = "描く段の置き場をまとめて渡す")]
fn conv_flat_prim(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    first: Val,
    z: PixelBox,
    (slots, sb): (&mut [u8], usize),
    kernels: &[f32],
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    if z.is_empty() {
        return Ok(());
    }
    let (view, out) = split_slots(slots, p.slot, sb);
    budget.spend(reader_walk(env.prims, first))?;
    let rd = Reader::new(env, first, p.linear, &view, lv)?;
    let (ox, oy) = (p.d[0] as usize, p.d[1] as usize);
    let n = ox.saturating_mul(oy);
    let at = p.aux as usize;
    let k = if p.aux == conv::CONV_VOID {
        None
    } else {
        kernels.get(at..at.saturating_add(n).saturating_add(conv::CONV_HEAD))
    };
    let keep = p.keep != 0;
    let one = rd.cost().saturating_add(conv::pixel_work(n as u64, keep));
    let e = p.tile;
    let stride = (z.width() as usize).saturating_mul(4);
    // 読む箱の全体が決まった色：箱の角の 1 画素を読む（どの位置も同じ値）
    let all = if p.flat == FLAT_ALL {
        budget.spend(one)?;
        let b = conv::reads(p, z);
        let c = rd.pf_at(b.x0, b.y0, true);
        Some(k.map_or([0; 4], |k| conv::pixel_wide(k, ox, keep, c, |_, _| c)))
    } else {
        None
    };
    let per = match (all, k) {
        (None, Some(_)) => one,
        _ => cost::FILTER_PUT,
    };
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), per);
        for x in z.x0..z.x1 {
            pay.step()?;
            let v = match (all, k) {
                (Some(v), _) => v,
                (None, Some(k)) => {
                    let c = rd.pf_at(conv::edge(x, e.x0, e.x1, p.edge), conv::edge(y, e.y0, e.y1, p.edge), true);
                    conv::pixel_wide(k, ox, keep, c, |_, _| c)
                }
                (None, None) => [0; 4],
            };
            put(out, &z, stride, x, y, v);
        }
    }
    Ok(())
}

/// feDisplacementMap・照明・feTurbulence（プリミティブ `i`・入り `ins`）を描く（[`execute`] の積み上げの枠を小さくするため分ける）。
#[allow(clippy::too_many_arguments, reason = "描く段の置き場をまとめて渡す")]
#[inline(never)]
fn later_prim(
    env: &Env<'_, '_>,
    p: &PlanPrim,
    (ins, i): (&[u32], usize),
    zm: (PixelBox, PixelBox),
    slots: (&mut [u8], usize),
    (rows, tables): (&mut [u64], &[f32]),
    lv: &mut MVec<'_, Level>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let v = |n: usize| value_in(env.prims, ins.get(n).copied(), i);
    match p.kind {
        // E2c：feDisplacementMap
        K_DISP => disp::paint(env, p, (v(0), v(1)), zm.0, slots, rows, lv, budget),
        // E2d：照明
        K_LIGHT => light::paint(env, p, v(0), zm, slots, tables, lv, budget),
        // E2e：feTurbulence
        _ => turb::paint(p, zm.0, slots, tables, budget),
    }
}

/// 影の画素 1 つの手間（1 読みの手間 `read`）：4 画素を読んで影の色を掛け（決まった色が元の値は元の画素ごとに掛ける：
/// [`shadow_flat`]）、重みを求めて混ぜて置く。見積もり（`work_of`）と描く段の払いが同じ式を呼ぶ。
fn shadow_per(read: u64) -> u64 {
    read.saturating_add(cost::FILTER_PUT)
        .saturating_mul(4)
        .saturating_add(cost::FILTER_BILINEAR)
        .saturating_add(cost::FILTER_PUT)
}

/// Chrome が 2 つの入りを f32（highp）で重ねる演算か：arithmetic と、feBlend の color-dodge・color-burn・soft-light・hue・
/// saturation・color・luminosity（Chrome 158 で照らした形。M4 の単位 E1b）。
fn mix_highp(op: u32) -> bool {
    op == MIX_ARITHMETIC || matches!(op.checked_sub(MIX_BLEND), Some(6 | 7 | 9 | 12..=15))
}

/// 2 つの入りの 1 画素：lowp は読み手の空間の乗算済み 8 ビット（決まった色も 8 ビット）、highp は乗算済み f32 のビット
/// （決まった色は丸めない）。
fn mix_read(rd: &Reader<'_>, x: i64, y: i64, hp: bool) -> [u32; 4] {
    if hp { rd.pf_at(x, y, true).map(f32::to_bits) } else { rd.q8(x, y).map(u32::from) }
}

/// 8 ビットの値を 255 で割った最も近い整数（lowp の difference・exclusion。255 は奇数なので .5 ちょうどはない）。
fn div255r(x: u32) -> u32 {
    x.saturating_add(127) / 255
}

/// 2 つの入り（上 `s` が in、下 `d` が in2。[`mix_read`] の形）を演算 `op`（[`PlanPrim::aux`]）で重ねて 8 ビットに置く
/// （Chrome 158 で照らした形。M4 の単位 E1b）。lowp の difference・exclusion は整数の式、ほかは乗算済み f32 から：feComposite
/// は f32 の演算（arithmetic は f64 で k1·S·D + k2·S + k3·D + k4 をこの順に求めて 0〜1 に切る）を `to8`、feBlend は M3 の
/// W3C の式（f64）を四捨五入（highp の α は [`color::blend_alpha_hi`]）。色は α で頭打ち。
fn mix_px(op: u32, k: &[f64; 4], s: [u32; 4], d: [u32; 4], hp: bool) -> [u8; 4] {
    let mode = op.checked_sub(MIX_BLEND);
    if !hp && matches!(mode, Some(10 | 11)) {
        let (sa, da) = (s[3], d[3]);
        let a = sa.saturating_add(da).saturating_sub(div255r(sa.saturating_mul(da)));
        let mut o = [0u8; 4];
        for (c, o) in o.iter_mut().enumerate().take(3) {
            let (sv, dv) = (s.get(c).copied().unwrap_or(0), d.get(c).copied().unwrap_or(0));
            let cut = if mode == Some(10) {
                div255r(sv.saturating_mul(da).min(dv.saturating_mul(sa)))
            } else {
                div255r(sv.saturating_mul(dv))
            };
            let v = sv.saturating_add(dv).saturating_sub(cut.saturating_mul(2));
            *o = u8::try_from(v.min(a).min(255)).unwrap_or(u8::MAX);
        }
        o[3] = u8::try_from(a.min(255)).unwrap_or(u8::MAX);
        return o;
    }
    let f = |v: [u32; 4]| -> Px { if hp { v.map(f32::from_bits) } else { v.map(|q| (q as f32) * INV255) } };
    let (s, d) = (f(s), f(d));
    if let Some(m) = mode {
        return blend_px(m, s, d, hp);
    }
    let (sa, da) = (s[3], d[3]);
    let mut o = [0.0f32; 4];
    for (o, (&sv, &dv)) in o.iter_mut().zip(s.iter().zip(&d)) {
        *o = match op {
            MIX_IN => sv * da,
            MIX_OUT => sv * (1.0 - da),
            MIX_ATOP => sv * da + dv * (1.0 - sa),
            MIX_XOR => sv * (1.0 - da) + dv * (1.0 - sa),
            MIX_ARITHMETIC => {
                let (sv, dv) = (f64::from(sv), f64::from(dv));
                crate::math::clamp(k[0] * sv * dv + k[1] * sv + k[2] * dv + k[3], 0.0, 1.0) as f32
            }
            MIX_LIGHTER => {
                let v = sv + dv;
                if v < 1.0 { v } else { 1.0 }
            }
            // over（[`MIX_OVER`]。木はほかの値を作らない）
            _ => sv + dv * (1.0 - sa),
        };
    }
    color::store8(o)
}

/// feBlend の mode `m`（0 normal・1〜11 分離できるもの・12〜15 分離できないもの）で、乗算済み f32 の上 `s` と下 `d` を M3 の
/// W3C の式（f64）で重ねて四捨五入する（上が透明なら下のまま。normal か下が透明なら source-over。色は α で頭打ち）。highp
/// （`hp`）の α は [`color::blend_alpha_hi`] を `to8`（偶数へ丸める）。
fn blend_px(m: u32, s: Px, d: Px, hp: bool) -> [u8; 4] {
    let (a_s, a_b) = (f64::from(s[3]), f64::from(d[3]));
    let mut o = [0.0f64; 4];
    if a_s == 0.0 {
        o = d.map(f64::from);
    } else if m == 0 || a_b == 0.0 {
        for (o, (&sv, &dv)) in o.iter_mut().zip(s.iter().zip(&d)) {
            *o = f64::from(sv) + f64::from(dv) * (1.0 - a_s);
        }
    } else {
        let cs = [0usize, 1, 2].map(|k| f64::from(s.get(k).copied().unwrap_or(0.0)) / a_s);
        let cb = [0usize, 1, 2].map(|k| f64::from(d.get(k).copied().unwrap_or(0.0)) / a_b);
        let b = crate::paint::blend::blend_color(u8::try_from(m).unwrap_or(0), cb, cs);
        for (k, o) in o.iter_mut().enumerate().take(3) {
            let (csk, cbk, bk) = (cs.get(k).copied(), cb.get(k).copied(), b.get(k).copied());
            let (csk, cbk, bk) = (csk.unwrap_or(0.0), cbk.unwrap_or(0.0), bk.unwrap_or(0.0));
            *o = a_s * (1.0 - a_b) * csk + a_s * a_b * bk + (1.0 - a_s) * a_b * cbk;
        }
        o[3] = a_s + a_b - a_s * a_b;
    }
    let a = if hp { color::to8(color::blend_alpha_hi(m, s[3], d[3])) } else { round8(o[3] * 255.0, 255) };
    [round8(o[0] * 255.0, a), round8(o[1] * 255.0, a), round8(o[2] * 255.0, a), a]
}

/// feDropShadow の影の α（0〜1 の f32）：入りの α を標本の点 (x − dx, y − dy) で双線形に引く（端数は f32、重みは f32 の積
/// (1−fx)(1−fy)・fx(1−fy)・(1−fx)fy・fx·fy、和は f64 で決めた順に足す。Chrome 158 で照らした形。M4 の単位 E1b）。lowp
/// （`hp` が偽）は 8 ビットの α を足して偶数へ丸めた 8 ビット · f32(1/255)、highp は丸めない f32 の α を足して f32 に。重み 0 の
/// 画素は読まない。
fn shadow_alpha(rd: &Reader<'_>, frac: [f64; 2], x: i64, y: i64, hp: bool) -> f32 {
    let (u, v) = (x as f64 - frac[0], y as f64 - frac[1]);
    let (fu, fv) = (u.floor(), v.floor());
    let (fx, fy) = ((u - fu) as f32, (v - fv) as f32);
    let (i0, j0) = (fu as i64, fv as i64);
    let (i1, j1) = (i0.saturating_add(1), j0.saturating_add(1));
    let (gx, gy) = (1.0 - fx, 1.0 - fy);
    let taps = [(gx * gy, i0, j0), (fx * gy, i1, j0), (gx * fy, i0, j1), (fx * fy, i1, j1)];
    let mut acc = 0.0f64;
    for (w, i, j) in taps {
        if w != 0.0 {
            let a = if hp { f64::from(rd.pf_at(i, j, true)[3]) } else { f64::from(rd.q8(i, j)[3]) };
            acc += f64::from(w) * a;
        }
    }
    if hp {
        crate::math::clamp(acc, 0.0, 1.0) as f32
    } else {
        f32::from(crate::math::clamp(acc.round_ties_even(), 0.0, 255.0) as u8) * INV255
    }
}

/// 決まった色が元の値（[`V_CONST`]。ずらし・タイル・色の段の連鎖を通したものも）の影の 1 画素（Chrome 158 で照らした形。
/// M4 の単位 E1b の 3 回目のレビュー。ADR-208 (2)(g)）：元の画素ごとの影（重み 1 の [`shadow_alpha`] の α に影の色 `paint` を
/// 掛けて `to8` した乗算済み 8 ビット。lowp と highp の見分けは同じ）を、標本の点 (x − dx, y − dy) の端数を 16 段に切り捨てた
/// 重み sx・sy（(16 − sx)(16 − sy)・sx(16 − sy)・(16 − sx)sy・sx·sy。和は 256）で整数で足し、256 で割って切り捨てる。重み 0 の
/// 画素は読まない。
fn shadow_flat(rd: &Reader<'_>, frac: [f64; 2], x: i64, y: i64, hp: bool, paint: [f32; 4]) -> [u8; 4] {
    let (u, v) = (x as f64 - frac[0], y as f64 - frac[1]);
    let (fu, fv) = (u.floor(), v.floor());
    let (sx, sy) = (sixteenths(u - fu), sixteenths(v - fv));
    let (i0, j0) = (fu as i64, fv as i64);
    let (i1, j1) = (i0.saturating_add(1), j0.saturating_add(1));
    let (gx, gy) = (16u32.saturating_sub(sx), 16u32.saturating_sub(sy));
    let taps = [
        (gx.saturating_mul(gy), i0, j0),
        (sx.saturating_mul(gy), i1, j0),
        (gx.saturating_mul(sy), i0, j1),
        (sx.saturating_mul(sy), i1, j1),
    ];
    let mut acc = [0u32; 4];
    for (w, i, j) in taps {
        if w != 0 {
            let a = if hp {
                crate::math::clamp(f64::from(rd.pf_at(i, j, true)[3]), 0.0, 1.0) as f32
            } else {
                f32::from(rd.q8(i, j)[3]) * INV255
            };
            for (o, f) in acc.iter_mut().zip(paint) {
                *o = o.saturating_add(w.saturating_mul(u32::from(color::to8(a * f))));
            }
        }
    }
    acc.map(|s| u8::try_from(s >> 8).unwrap_or(u8::MAX))
}

/// 端数 `t`（0 以上 1 未満の f64）を f32 にして 16 段に切り捨てた重み ⌊16·f32(t)⌋（f32 で 1 に丸まれば 16）。
fn sixteenths(t: f64) -> u32 {
    let q = ((t as f32) * 16.0).floor();
    if q >= 16.0 {
        16
    } else if q > 0.0 {
        q as u32
    } else {
        0
    }
}

/// 1 画素を乗算済みの RGBA8 の置き場（矩形 `b`）に書く。
fn put(data: &mut [u8], b: &PixelBox, stride: usize, x: i64, y: i64, v: [u8; 4]) {
    if !holds(b, x, y) {
        return;
    }
    let at = (y.saturating_sub(b.y0) as usize)
        .saturating_mul(stride)
        .saturating_add((x.saturating_sub(b.x0) as usize).saturating_mul(4));
    if let Some(d) = data.get_mut(at..at.saturating_add(4)) {
        for (o, s) in d.iter_mut().zip(v) {
            *o = s;
        }
    }
}

/// 3 つの箱の整数の和 `t`（幅の積 `prod`・箱の幅 `d`）を 1 度だけ丸める（ADR-198 (2)）。
fn box_round(t: u64, prod: u64, d: u32) -> u64 {
    if d < EXACT_FROM {
        let mul = (1u64 << 33).checked_div(prod).unwrap_or(0).saturating_add(1) / 2;
        t.saturating_mul(mul).saturating_add(1u64 << 31).checked_shr(32).unwrap_or(0)
    } else {
        t.saturating_mul(2).saturating_add(prod).checked_div(prod.saturating_mul(2)).unwrap_or(0)
    }
}

/// 1 本の行（列）のぼかし：位置 `from..to` の出る画素を、`read(位置)` で読む入る画素から 3 つの箱の走る和で求めて `out(位置, 値)`
/// に渡す。行の置き場は 2 本（`rows` の前半と後半）。払いは [`blur_line_work`] の内。
#[allow(clippy::too_many_arguments, reason = "読む口・書く口・行の置き場を分けて渡す")]
fn blur_line(
    read: &dyn Fn(i64) -> [u8; 4],
    from: i64,
    to: i64,
    d: u32,
    rc: u64,
    rows: &mut [u64],
    out: &mut dyn FnMut(i64, [u8; 4]),
    budget: &Budget<'_>,
) -> Result<(), Error> {
    budget.spend(cost::OP_STEP)?;
    let r = reach(d);
    let n_out = usize::try_from(to.saturating_sub(from)).unwrap_or(0);
    let n_in = n_out.saturating_add(usize::try_from(r.saturating_mul(2)).unwrap_or(0));
    let half = rows.len() / 2;
    if n_out == 0 {
        return Ok(());
    }
    if n_in.saturating_mul(4) > half {
        // 行の置き場は範囲の見積もりが同じ式で数えた（足りなければ数え違い：黙って違う絵にしない）
        return Err(budget.too_large());
    }
    let (a, b) = rows.split_at_mut_checked(half).unwrap_or((&mut [], &mut []));
    let left = from.saturating_sub(r);
    // 払い：読むのは 1 つ `rc`、3 回の和は窓を作る分も含めて 1 歩 `BLUR_SUM / 3`（各回の歩みは入る数 + 1 以下で、3 回の和は
    // 入る数の 3 倍以下。どの塊も払ってから回る：D2a の 2 回目のレビューの中）
    let mut pay = Payer::new(budget, n_in as u64, rc);
    for k in 0..n_in {
        pay.step()?;
        let v = read(left.saturating_add(k as i64));
        let at = k.saturating_mul(4);
        if let Some(s) = a.get_mut(at..at.saturating_add(4)) {
            for (o, c) in s.iter_mut().zip(v) {
                *o = u64::from(c);
            }
        }
    }
    let widths: [u32; 3] = if d % 2 == 1 { [d, d, d] } else { [d, d, d.saturating_add(1)] };
    let mut prod = 1u64;
    let mut n = n_in;
    let (mut cur, mut nxt) = (a, b);
    for &w in &widths {
        prod = prod.saturating_mul(u64::from(w));
        let w = w as usize;
        let m = n.saturating_sub(w.saturating_sub(1));
        let mut pay = Payer::new(budget, w.saturating_add(m) as u64, cost::BLUR_SUM / 3);
        let mut acc = [0u64; 4];
        for k in 0..w {
            pay.step()?;
            for (c, s) in acc.iter_mut().enumerate() {
                *s = s.saturating_add(cur.get(k.saturating_mul(4).saturating_add(c)).copied().unwrap_or(0));
            }
        }
        for j in 0..m {
            pay.step()?;
            if j > 0 {
                for (c, s) in acc.iter_mut().enumerate() {
                    let add = cur.get(j.saturating_add(w).saturating_sub(1).saturating_mul(4).saturating_add(c));
                    let sub = cur.get(j.saturating_sub(1).saturating_mul(4).saturating_add(c));
                    *s = s.saturating_add(add.copied().unwrap_or(0)).saturating_sub(sub.copied().unwrap_or(0));
                }
            }
            let at = j.saturating_mul(4);
            if let Some(o) = nxt.get_mut(at..at.saturating_add(4)) {
                for (x, s) in o.iter_mut().zip(acc) {
                    *x = s;
                }
            }
        }
        n = m;
        core::mem::swap(&mut cur, &mut nxt);
    }
    // 丸めて渡す（3 回の後の和は `cur`）
    let mut pay = Payer::new(budget, n_out as u64, cost::BLUR_OUT);
    for j in 0..n_out.min(n) {
        pay.step()?;
        let at = j.saturating_mul(4);
        let mut v = [0u8; 4];
        for (c, o) in v.iter_mut().enumerate() {
            let t = cur.get(at.saturating_add(c)).copied().unwrap_or(0);
            *o = u8::try_from(box_round(t, prod, d).min(255)).unwrap_or(u8::MAX);
        }
        let a = v[3];
        for c in v.iter_mut().take(3) {
            *c = (*c).min(a);
        }
        out(from.saturating_add(j as i64), v);
    }
    Ok(())
}

/// 1 本の行（列）の feMorphology：位置 `from..to` の出る画素を、`read(位置)` で読む入る画素（`from − r`〜`to + r`）の窓
/// 2r + 1 の成分ごとの最小（erode）か最大（`dilate`）で求めて `out(位置, 値)` に渡す。窓の幅 w ごとの塊で、前からの走る値
/// （`rows` の後半）と後ろからの走る値（前半に上書き）を作り、出る画素 j は「後ろからの j」と「前からの j + w − 1」を
/// 合わせる（窓 [j, j + w − 1] は塊の境をたかだか 1 つまたぐ）。手間は半径に依らない。払いは [`morph_line_work`] の内。
/// 値は窓の中の入る画素だけで決まる（塊の切り方・範囲に依らない）。
#[allow(clippy::too_many_arguments, reason = "読む口・書く口・行の置き場を分けて渡す")]
fn morph_line(
    read: &dyn Fn(i64) -> [u8; 4],
    from: i64,
    to: i64,
    (r, dilate): (u32, bool),
    rc: u64,
    rows: &mut [u64],
    out: &mut dyn FnMut(i64, [u8; 4]),
    budget: &Budget<'_>,
) -> Result<(), Error> {
    budget.spend(cost::OP_STEP)?;
    let r = r as usize;
    let w = r.saturating_mul(2).saturating_add(1);
    let n_out = usize::try_from(to.saturating_sub(from)).unwrap_or(0);
    let n_in = n_out.saturating_add(r.saturating_mul(2));
    let half = rows.len() / 2;
    if n_out == 0 {
        return Ok(());
    }
    if n_in.saturating_mul(4) > half {
        // 行の置き場は範囲の見積もりが同じ式で数えた（足りなければ数え違い：黙って違う絵にしない）
        return Err(budget.too_large());
    }
    let (a, b) = rows.split_at_mut_checked(half).unwrap_or((&mut [], &mut []));
    let left = from.saturating_sub(r as i64);
    let pick = |x: u64, y: u64| if dilate { x.max(y) } else { x.min(y) };
    let at4 = |s: &[u64], k: usize| -> [u64; 4] {
        let at = k.saturating_mul(4);
        let mut v = [0u64; 4];
        if let Some(x) = s.get(at..at.saturating_add(4)) {
            for (o, c) in v.iter_mut().zip(x) {
                *o = *c;
            }
        }
        v
    };
    let set4 = |s: &mut [u64], k: usize, v: [u64; 4]| {
        let at = k.saturating_mul(4);
        if let Some(x) = s.get_mut(at..at.saturating_add(4)) {
            for (o, c) in x.iter_mut().zip(v) {
                *o = c;
            }
        }
    };
    // 読みながら、塊の頭からの走る値を後半に置く
    let mut pay = Payer::new(budget, n_in as u64, rc.saturating_add(cost::MORPH_RUN));
    let mut run = [0u64; 4];
    let mut k_in = 0usize;
    for k in 0..n_in {
        pay.step()?;
        let v = read(left.saturating_add(k as i64)).map(u64::from);
        set4(a, k, v);
        if k_in == 0 {
            run = v;
        } else {
            for (o, c) in run.iter_mut().zip(v) {
                *o = pick(*o, c);
            }
        }
        set4(b, k, run);
        k_in = k_in.saturating_add(1);
        if k_in == w {
            k_in = 0;
        }
    }
    // 塊の尻からの走る値を前半に上書きする（最後の塊は入る画素の終わりから）
    let mut pay = Payer::new(budget, n_in as u64, cost::MORPH_RUN);
    let mut k_in = n_in.checked_rem(w).unwrap_or(0);
    for k in (0..n_in).rev() {
        pay.step()?;
        let v = at4(a, k);
        // k が塊の尻（k mod w = w − 1）か入る画素の終わりなら、走る値を始め直す
        if k_in == 0 || k.saturating_add(1) == n_in {
            run = v;
        } else {
            for (o, c) in run.iter_mut().zip(v) {
                *o = pick(*o, c);
            }
            set4(a, k, run);
        }
        k_in = if k_in == 0 { w.saturating_sub(1) } else { k_in.saturating_sub(1) };
    }
    let mut pay = Payer::new(budget, n_out as u64, cost::MORPH_OUT);
    for j in 0..n_out {
        pay.step()?;
        let (h, g) = (at4(a, j), at4(b, j.saturating_add(w).saturating_sub(1)));
        let mut v = [0u8; 4];
        for ((o, x), y) in v.iter_mut().zip(h).zip(g) {
            *o = u8::try_from(pick(x, y).min(255)).unwrap_or(u8::MAX);
        }
        out(from.saturating_add(j as i64), v);
    }
    Ok(())
}

/// プリミティブ `p`（ぼかしか feMorphology）の軸 `axis` の 1 本の行（列）を求める（[`blur_line`]・[`morph_line`]）。
#[allow(clippy::too_many_arguments, reason = "読む口・書く口・行の置き場を分けて渡す")]
fn near_line(
    p: &PlanPrim,
    axis: usize,
    read: &dyn Fn(i64) -> [u8; 4],
    (from, to): (i64, i64),
    rc: u64,
    rows: &mut [u64],
    out: &mut dyn FnMut(i64, [u8; 4]),
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let d = p.d.get(axis).copied().unwrap_or(0);
    if p.kind == K_MORPH {
        morph_line(read, from, to, (d, p.aux == MORPH_DILATE), rc, rows, out, budget)
    } else {
        blur_line(read, from, to, d, rc, rows, out, budget)
    }
}

/// 残した層 `buf`（矩形 `lb`。sRGB の乗算済み 8 ビット）を区画 `out`（区域 `z`）へ写す（層の外は透明。[`execute`] の積み上げの
/// 枠を小さくするため分ける）。
#[inline(never)]
fn put_layer(out: &mut [u8], z: &PixelBox, (buf, lb): (&[u8], &PixelBox), budget: &Budget<'_>) -> Result<(), Error> {
    let stride = (z.width() as usize).saturating_mul(4);
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, z.width(), cost::FILTER_COPY.saturating_add(cost::FILTER_PUT));
        for x in z.x0..z.x1 {
            pay.step()?;
            put(out, z, stride, x, y, layer_at(buf, lb, x, y));
        }
    }
    Ok(())
}

/// data: の画像のプリミティブ `p` を区画 `out`（区域 `z`）に置く：描く矩形（`p.color`）との覆いを掛けて、画像の段から引く。
#[inline(never)]
fn put_raster(
    out: &mut [u8],
    z: &PixelBox,
    p: &PlanPrim,
    images: &dyn Rasters,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let stride = (z.width() as usize).saturating_mul(4);
    let r = p.color;
    for y in z.y0..z.y1 {
        budget.spend(cost::OP_STEP)?;
        let cy = cover(y, r[1], r[3]);
        let mut pay = Payer::new(budget, z.width(), RASTER_PIXEL.saturating_add(cost::FILTER_PUT));
        for x in z.x0..z.x1 {
            pay.step()?;
            let cov = cover(x, r[0], r[2]) * cy;
            let v = if cov > 0.0 { images.sample(p.aux, x, y).map_or([0; 4], |c| cover_px(c, cov)) } else { [0; 4] };
            put(out, z, stride, x, y, v);
        }
    }
    Ok(())
}

/// プリミティブを順に求め（区域 `work` の内だけ）、最後の値を sRGB に戻して下の層 `t` に写す（`t` の矩形 ∩ 最後の写しの
/// 矩形 `fin`）。色の段は計画の表 `colors`、プリミティブの f32 の表（feConvolveMatrix の核など：[`build_table`]）は計画の表
/// `kernels`、段の並びは `lv`（容量はプリミティブの数以上）。払いは [`work_of`] の内。
#[allow(clippy::too_many_arguments, reason = "計画の表・置き場・描く先を分けて渡す")]
pub(crate) fn execute(
    prims: &[PlanPrim],
    inputs: &[u32],
    work: &[Work],
    (colors, kernels, images): (&[ColorOp], &[f32], &dyn Rasters),
    bufs: Bufs<'_>,
    lv: &mut MVec<'_, Level>,
    (t, fin): (Target<'_>, Final),
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let Bufs { src, src_b, slots, slot_bytes: sb, rows, layers, layer_px } = bufs;
    let env = Env { prims, inputs, work, src: (src, src_b), colors };
    // 要素を指す feImage の残した層の読みかけの位置（層はプリミティブの順）
    let mut li = 0usize;
    for (i, (p, w)) in prims.iter().zip(work).enumerate() {
        budget.spend(cost::OP_STEP)?;
        let z = w.zone;
        if p.kind == K_ELEMENT {
            // このプリミティブより前の層を飛ばす（区域が空で読まなかった層。合わせてプリミティブ 1 つに 1 歩の内）
            budget.spend(cost::OP_STEP)?;
            while layers.layer(li).is_some_and(|l| (l.0 as usize) < i) {
                li = li.saturating_add(1);
            }
        }
        if z.is_empty() || !producer(p, i) {
            continue;
        }
        if p.kind == K_ELEMENT {
            // 残した層（sRGB の乗算済み 8 ビット）を区画へ写す。層がなければ透明（M4 の単位 E1c）
            let (_, out) = split_slots(slots, p.slot, sb);
            let (lb, buf) = match layers.layer(li).filter(|l| l.0 as usize == i) {
                Some((_, b, off, len)) => (b, layer_px.get(off..off.saturating_add(len)).unwrap_or(&[])),
                None => (PixelBox::EMPTY, &[][..]),
            };
            put_layer(out, &z, (buf, &lb), budget)?;
            continue;
        }
        if p.kind == K_RASTER {
            // data: の画像：描く矩形との覆いを掛けて、画像の段から引く（M4 の単位 E1c。ADR-209 (3)）
            budget.spend(cost::OP_STEP.saturating_mul(4))?;
            let (_, out) = split_slots(slots, p.slot, sb);
            put_raster(out, &z, p, images, budget)?;
            continue;
        }
        if matches!(p.kind, K_COLOR | K_TILE) {
            // 深さの上限の色の段・タイル：自分の連鎖を 8 ビットに置く（ADR-207 (13)）
            fill_slot(&env, p, own_chain(p, i), (p.slot, z), (&mut *slots, sb), lv, budget)?;
            continue;
        }
        let ins = inputs_of(p, inputs);
        let first = value_in(prims, ins.first().copied(), i);
        if p.kind == K_MIX {
            let second = value_in(prims, ins.get(1).copied(), i);
            mix_prim(&env, p, (first, second), z, (&mut *slots, sb), rows, lv, budget)?;
            continue;
        }
        if p.kind == K_SHADOW {
            shadow_prim(&env, p, first, z, (&mut *slots, sb), lv, budget)?;
            continue;
        }
        if p.kind == K_CONV {
            conv_prim(&env, p, first, (z, w.mid), (&mut *slots, sb), kernels, lv, budget)?;
            continue;
        }
        if matches!(p.kind, K_DISP | K_LIGHT | K_TURB) {
            later_prim(&env, p, (ins, i), (z, w.mid), (&mut *slots, sb), (&mut *rows, kernels), lv, budget)?;
            continue;
        }
        if p.kind == K_MERGE {
            merge_prim(&env, p, (ins, i), z, (&mut *slots, sb), rows, lv, budget)?;
            continue;
        }
        // ぼかし（ADR-198 (2)）・feMorphology（ADR-212）：x を先、y を後。片方の軸だけなら中の段はない
        let (ax, ay) = passes(p);
        if ax && ay {
            let m = w.mid;
            {
                let (view, out) = split_slots(slots, p.mid_slot, sb);
                budget.spend(reader_walk(prims, first))?;
                let rd = Reader::new(&env, first, p.linear, &view, lv)?;
                let stride = (m.width() as usize).saturating_mul(4);
                for y in m.y0..m.y1 {
                    let read = |x: i64| rd.q8(x, y);
                    let mut o = |x: i64, v: [u8; 4]| put(out, &m, stride, x, y, v);
                    near_line(p, 0, &read, (m.x0, m.x1), rd.cost(), rows, &mut o, budget)?;
                }
            }
            let (view, out) = split_slots(slots, p.slot, sb);
            budget.spend(cost::FILTER_READER)?;
            let mid = view.slot(p.mid_slot);
            let mid_rd = Reader {
                base: V_SLOT,
                conv: 0,
                shift: [0; 2],
                crop: m,
                buf: mid,
                rect: m,
                c8: [0; 4],
                cu: [0.0; 4],
                cconv: 0,
                cf: [0.0; 4],
                levels: &[],
                colors,
                ops: false,
                keeps: true,
                cost: cost::FILTER_COPY,
                tiled: false,
                wtile: false,
                cross: false,
                map: false,
                laid: 0,
            };
            let stride = (z.width() as usize).saturating_mul(4);
            for x in z.x0..z.x1 {
                let read = |y: i64| mid_rd.q8(x, y);
                let mut o = |y: i64, v: [u8; 4]| put(out, &z, stride, x, y, v);
                near_line(p, 1, &read, (z.y0, z.y1), cost::FILTER_COPY, rows, &mut o, budget)?;
            }
            continue;
        }
        let (view, out) = split_slots(slots, p.slot, sb);
        budget.spend(reader_walk(prims, first))?;
        let rd = Reader::new(&env, first, p.linear, &view, lv)?;
        let stride = (z.width() as usize).saturating_mul(4);
        if ax {
            for y in z.y0..z.y1 {
                let read = |x: i64| rd.q8(x, y);
                let mut o = |x: i64, v: [u8; 4]| put(out, &z, stride, x, y, v);
                near_line(p, 0, &read, (z.x0, z.x1), rd.cost(), rows, &mut o, budget)?;
            }
        } else if ay {
            for x in z.x0..z.x1 {
                let read = |y: i64| rd.q8(x, y);
                let mut o = |y: i64, v: [u8; 4]| put(out, &z, stride, x, y, v);
                near_line(p, 1, &read, (z.y0, z.y1), rd.cost(), rows, &mut o, budget)?;
            }
        } else {
            // σ > 0 で両方の箱が 1 以下：入力を 8 ビットに読むだけ（ADR-198 (1)(c)）
            for y in z.y0..z.y1 {
                budget.spend(cost::OP_STEP)?;
                let mut pay = Payer::new(budget, z.width(), rd.cost().saturating_add(cost::FILTER_PUT));
                for x in z.x0..z.x1 {
                    pay.step()?;
                    put(out, &z, stride, x, y, rd.q8(x, y));
                }
            }
        }
    }
    // 最後の写し（sRGB の乗算済み 8 ビットに 1 度だけ丸める。下の層はまだ透明。ADR-198 (1)(d)）
    let Some(last) = prims.len().checked_sub(1) else { return Ok(()) };
    let out = meet(fin.out, t.b);
    if out.is_empty() {
        return Ok(());
    }
    let (view, _) = split_slots(slots, NO_SLOT, sb);
    // 局所の面は最後の値を置いた空間のまま読む（混ぜてから sRGB に戻す）、格子と最近傍の写しは sRGB で読む
    let v = own_value(prims, last);
    let vlin = v.1;
    budget.spend(reader_walk(prims, v))?;
    let near = fin.copy == COPY_NEAR;
    let rd = Reader::new(&env, v, if fin.inv.is_some() && !near { vlin } else { 0 }, &view, lv)?;
    let Some(inv) = fin.inv else {
        for y in out.y0..out.y1 {
            budget.spend(cost::OP_STEP)?;
            let mut pay = Payer::new(budget, out.width(), rd.cost().saturating_add(cost::FILTER_PUT));
            for x in out.x0..out.x1 {
                pay.step()?;
                put(t.data, &t.b, t.stride, x, y, rd.q8(x, y));
            }
        }
        return Ok(());
    };
    // 局所の面：最後の区域の外は透明として 4 画素を読み、双線形で混ぜる（M4 の単位 D2b。ADR-198 (4)(a)）
    let zone = work.get(last).map_or(PixelBox::EMPTY, |w| w.zone);
    // 最近傍の写し（1 画素を読んで sRGB に戻す）も、見積もりと同じ双線形の手間で払う（4 画素の読みと 1 度の変換の内）
    let per = local_copy_cost(read_cost(prims, v, vlin), vlin).saturating_add(cost::FILTER_PUT);
    // 1/16 の重みは、sRGB に置いた画素（SourceGraphic か区画。タイルなら折り返す元）をそのまま写すときだけ（空間の違う値を通した
    // もの・色の段〔深さの上限で区画に置いたものも〕・α だけのもの・決まった色・linearRGB の値と、data: の画像の feImage は、
    // どこでも実数の重み）。要素を指す feImage だけで終わるなら実数の重み（Chrome は要素を描く先へ直に描く。実数の重みのほうが近い）
    let head = prims.get(v.2 as usize).filter(|_| v.0 == V_CHAIN);
    let src = head.map_or(v.2, |h| h.bsrc);
    let kind = if rd.base == V_SLOT { prims.get(src as usize).map_or(K_EMPTY, |p| p.kind) } else { K_EMPTY };
    let lone = prims.get(last).is_some_and(|p| p.kind == K_ELEMENT);
    let stored = matches!(rd.base, V_SOURCE | V_SLOT) && !matches!(kind, K_RASTER | K_COLOR) && !lone;
    let how = if near {
        Mix::Near
    } else if fin.copy == COPY_SIXTEENTHS && vlin == 0 && !rd.ops && !rd.cross && stored {
        // ぼかし・タイルと、値のまま通した要素の feImage の縁は、どの変形でも矩形の被覆で切られる。縮む面では、部分領域だけで
        // なく最後の値の箱の縁も（ADR-246 (4)）
        let cut = head.is_some() || matches!(kind, K_BLUR | K_TILE | K_ELEMENT) || squeezed(&inv);
        let sub = prims.get(last).map_or(PixelBox::EMPTY, |p| p.sub);
        // 値のまま通す段（feOffset・入り 1 つの feMerge）を挟んでも、絵の縁は値を作った段（ぼかし・タイル・要素の feImage）の部分領域に
        // ある：その矩形を、通したずらしだけ動かす
        let made = head.or_else(|| prims.get(src as usize).filter(|_| rd.base == V_SLOT));
        let made = made.filter(|p| matches!(p.kind, K_ELEMENT | K_BLUR | K_TILE)).map_or(GEOM, |p| moved(p.sub, v.3));
        Mix::Coarse(if cut { meet(made, meet(sub, fin.tight)) } else { GEOM })
    } else {
        Mix::Fine(vlin != 0)
    };
    for y in out.y0..out.y1 {
        budget.spend(cost::OP_STEP)?;
        let mut pay = Payer::new(budget, out.width(), per);
        for x in out.x0..out.x1 {
            pay.step()?;
            put(t.data, &t.b, t.stride, x, y, bilinear(&rd, how, &zone, &inv, x, y));
        }
    }
    Ok(())
}

/// 局所の面が描く先でいちばん縮む向きの倍率がこの逆数（0.8）を下回るとき、Chrome は最後の写しの縁を、部分領域の矩形を塗る被覆で切る
/// （斜めなら 21.1002° から。Chrome 159 の照らし。[`Mix::Coarse`]。版に入る定数）。
const SQUEEZED: f64 = 1.25;

/// 局所の面（描く先 → 局所の画素が `inv`）が、描く先で [`SQUEEZED`] を超えて縮むか。
pub(crate) fn squeezed(inv: &Transform) -> bool {
    inv.max_scale() > SQUEEZED
}

/// 局所の面の最後の写しの重み：画像の写しと同じ 1/16 の重みの整数の双線形（重みも和も切り捨て。[`crate::paint::mix16`]。
/// 4 画素のどれかが中身の矩形（最後の部分領域。縮む面では、それと最後の値の箱 [`PlanFilter::tight`] の交わり。どちらも計画の値で、描く
/// 範囲に依らない）の外なら実数の重み：Chrome が縁を、双線形でなく矩形を塗る被覆で切る所。最大の差は実数の重みのほうが小さい）か、
/// 実数の重み（中身は、値を置いた空間が linearRGB か）。ほとんど整数の移動の写しは最近傍（[`copies_nearest`]）。
#[derive(Clone, Copy)]
enum Mix {
    Coarse(PixelBox),
    Fine(bool),
    Near,
}

/// 局所の面の最後の写しの画素 (x, y)：中心を `inv` で局所へ写した点 q の 4 画素（[⌊q − 0.5⌋, ⌊q − 0.5⌋ + 1]。区域 `zone` の外は
/// 透明）の、最後の値を置いた空間の乗算済み 8 ビットを、`how` の重みで混ぜる。実数の重みは (1−fx)(1−fy)・fx(1−fy)・
/// (1−fx)fy・fx·fy で、f64 のまま決めた順に足す。linearRGB なら乗算を外して sRGB に戻し、混ぜた α を掛ける。1 度だけ丸める
/// （α を先に丸め、色は α で頭打ち）。混ぜる空間は Chrome と同じ（区画に置いた値は置いた空間で混ぜてから戻す：linearRGB の
/// feMerge の白と黒の縁が Chrome と同じ。SourceGraphic・feFlood を通した値は sRGB のまま混ぜる。D2b1 の 3 回目のレビュー）。
/// 値は画素の位置と局所の値だけで決まる（範囲の一致）。
fn bilinear(rd: &Reader<'_>, how: Mix, zone: &PixelBox, inv: &Transform, x: i64, y: i64) -> [u8; 4] {
    let q = inv.apply(crate::geom::Point { x: x as f64 + 0.5, y: y as f64 + 0.5 });
    // 1/16 の重みは切り捨てるので、写した点を f32 に丸めてから取る：直角の回しで整数の 1e-14 手前に落ちた点が 15/16 になって、隣の
    // 画素が 1/16 混ざることがない（Chrome も f32 で写す）
    let q = match how {
        Mix::Coarse(_) | Mix::Near => crate::geom::Point { x: f64::from(q.x as f32), y: f64::from(q.y as f32) },
        Mix::Fine(_) => q,
    };
    // 写した点が（f32 に丸めたあとも）有限でなければ 4 画素はどの区域よりも外（透明。極端な斜め：D2b1 の 1 回目のレビュー）
    if !(q.x.is_finite() && q.y.is_finite()) {
        return [0; 4];
    }
    // 最近傍：写した点の入る画素（双線形の 4 画素の 1 つ）を、格子の道と同じに sRGB で読む
    if let Mix::Near = how {
        let (i, j) = (q.x.floor() as i64, q.y.floor() as i64);
        return if holds(zone, i, j) { rd.q8(i, j) } else { [0; 4] };
    }
    let (u, v) = (q.x - 0.5, q.y - 0.5);
    let (fu, fv) = (u.floor(), v.floor());
    let (fx, fy) = (u - fu, v - fv);
    let (i0, j0) = (fu as i64, fv as i64);
    // 4 画素は置いた空間の乗算済み 8 ビット（feFlood の決まった色も丸めた値：丸めない値だと α × 255 が x.5 ちょうどの所で
    // 重みの和の ulp の揺れが平らな所に ±1 の斑を出す。格子の道と同じ値。D2b1 の 4 回目のレビュー）
    let read = |i: i64, j: i64| if holds(zone, i, j) { rd.q8(i, j) } else { [0; 4] };
    let (i1, j1) = (i0.saturating_add(1), j0.saturating_add(1));
    let lin = match how {
        Mix::Fine(lin) => lin,
        Mix::Near => false,
        Mix::Coarse(b) if !(holds(&b, i0, j0) && holds(&b, i1, j1)) => false,
        Mix::Coarse(_) => {
            let k = |f: f64| (f * 16.0) as u32;
            let p = crate::paint::mix16(|i, j| read(i, j).map(u32::from), i0, j0, k(fx), k(fy));
            return p.map(|v| u8::try_from(v).unwrap_or(u8::MAX));
        }
    };
    let w = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
    if rd.ops {
        // 色の段の連鎖：4 画素の元を混ぜてから段を当てる。透明を塗る連鎖で区域の縁にかかれば、4 画素それぞれに段を当てた頭の
        // 空間の乗算済み f32 を f64 で混ぜる。linearRGB なら f32 の段で sRGB に戻して 1 度だけ丸める（単位の写しは格子の道と
        // 同じ値。ADR-207 (7)）
        let at = [(i0, j0), (i1, j0), (i0, j1), (i1, j1)].map(|(i, j)| holds(zone, i, j).then(|| rd.locate(i, j)));
        let p = rd.mixed(&at, &w).unwrap_or_else(|| {
            let mut acc = [0.0f64; 4];
            for (wk, l) in w.iter().zip(at) {
                let p = l.map_or([0.0; 4], |l| rd.chain_at(l));
                for (o, c) in acc.iter_mut().zip(p) {
                    *o += wk * f64::from(c);
                }
            }
            acc.map(|v| v as f32)
        });
        return color::store8(if lin { color::convert_premul(p, 2) } else { p });
    }
    let read = |i: i64, j: i64| read(i, j).map(f64::from);
    let taps = [(w[0], read(i0, j0)), (w[1], read(i1, j0)), (w[2], read(i0, j1)), (w[3], read(i1, j1))];
    let mut acc = [0.0f64; 4];
    for (w, p) in taps {
        for (o, c) in acc.iter_mut().zip(p) {
            *o += w * c;
        }
    }
    let a = round8(acc[3], 255);
    if !lin {
        return [round8(acc[0], a), round8(acc[1], a), round8(acc[2], a), a];
    }
    if a == 0 || acc[3].is_nan() || acc[3] <= 0.0 {
        return [0; 4];
    }
    let mut o = [0u8, 0, 0, a];
    for (k, x) in o.iter_mut().take(3).enumerate() {
        let u = crate::math::min(acc.get(k).copied().unwrap_or(0.0) / acc[3], 1.0);
        *x = round8(l2s(u) * acc[3], a);
    }
    o
}

#[cfg(test)]
mod tests;
