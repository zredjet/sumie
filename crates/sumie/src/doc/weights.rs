//! 木を作る段の見積もりの重み（architecture.md §4.3 の「ここまでで `estimate_build` が返せる」。ADR-93）。
//!
//! 木を作る段の手間は、展開した要素ごとの手間の和と、宣言ごとに 1 度だけ読む分（パスのデータ・`points`・破線）の和。
//! 要素ごとの手間は要素の形（子・属性・指定の値・参照の辺の数と、値のバイト数）で決まる重みで、展開の数と同じ数え方
//! （`refs::count_instances`。輪として取り除いた辺の先も同じ）で足す。文脈に依るもの（受け継いだ url の塗り・受け継いだ
//! `d`）は文書の中の最大で数える。確保は、宣言の鍵・たどる段の積み上げ・作る節と置き場（上限の容量で取り、最後に詰めて
//! 写す）の和。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain, lower_bound_try, stable_sort};
use crate::style::cascade::{ORIGIN_ATTR, SRC_SHEET, Specified, Styles, WIDE_INHERIT, WIDE_NONE};
use crate::style::props::lookup;
use crate::style::shadow::Sweep;
use crate::style::subst::ATTR_FIRST;
use crate::values::calc::{MATH_DEPTH, MATH_FRAME_BYTES};
use crate::xml::lex::Span;
use crate::xml::{KIND_ELEMENT, KIND_TEXT, NONE, NS_NONE, NS_SVG, XmlDoc};

/// 木のパスの節（`tree::PathNode`）と、木を作る段の宣言の鍵と読んだ結果の大きさ（doc は層の下なので木の型を見ない。木の
/// 試験が同じことを確かめる）。
pub(crate) const PATH_NODE_BYTES: u64 = 272;
/// グラデーションの塗り・stop（木）と、木を作る段の一時の表（グラデーションの要素・集めた stop・解く塗り・鎖の覚え）の大きさ
/// （C3）
pub(crate) const PAINT_REC_BYTES: u64 = 136;
/// 木を作る段の画像の節の塗りの待ち（`tree::build::ImgPaint`。C7）
pub(crate) const IMG_PAINT_BYTES: u64 = PAINT_REC_BYTES + 8;
pub(crate) const STOP_REC_BYTES: u64 = 40;
pub(crate) const GRAD_REC_BYTES: u64 = 232;
pub(crate) const GSTOP_BYTES: u64 = 48;
pub(crate) const PENDING_BYTES: u64 = 104;
pub(crate) const RESOLVED_BYTES: u64 = 272;
/// pattern の要素の表と、鎖の覚えの大きさ（C4）
pub(crate) const PAT_REC_BYTES: u64 = 208;
pub(crate) const PAT_RESOLVED_BYTES: u64 = 168;
/// marker の要素と、節に付けた marker の記録の大きさ（C5。木の型の大きさと照らす試験がある）
pub(crate) const MARKER_REC_BYTES: u64 = 72;
pub(crate) const MARKER_USE_BYTES: u64 = 88;
/// 木の群（`tree::Group`）と、木を作る段の開いた要素の積み上げの 1 段（`tree::build::Open`）の大きさ
pub(crate) const GROUP_BYTES: u64 = 88;
pub(crate) const OPEN_BYTES: u64 = 248;
/// 木の型紙（`tree::Template`）と効果（`tree::Effect`）の大きさ（ADR-123）
pub(crate) const TEMPLATE_BYTES: u64 = 136;
pub(crate) const EFFECT_BYTES: u64 = 104;
/// filter の型紙（`tree::filter::FilterDef`）・プリミティブ（`tree::filter::Prim`）と、集めるたどりの様式の印
/// （`tree::filter::Look`）・積み上げの 1 段（`tree::filter::Frame`）の大きさ（M4 の単位 C。木の型の大きさと照らす試験がある）
pub(crate) const FILTER_DEF_BYTES: u64 = 56;
pub(crate) const PRIM_BYTES: u64 = 120;
pub(crate) const FILTER_LOOK_BYTES: u64 = 88;
pub(crate) const FILTER_FRAME_BYTES: u64 = 12;
/// CSS の filter の関数 1 つが積む数の上限（色の行列の長さの欄 1 と値 20。`tree::filter::push_css` が使う。ADR-207）
pub(crate) const CSS_NUMS_MAX: u64 = 21;
/// filter の宣言の値をなめて項と数の欄を数える長さの上限（長い値はバイト数から抑える。M4 の単位 C の 3 回目のレビュー）
pub(crate) const FILTER_SCAN_MAX: usize = 256;

/// 要素 1 つの filter の並びの上限（[`node_weights`] の結果。展開の数えが和をとる。M4 の単位 C）。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FilterCount {
    /// 項（url と関数）の数：効果と CSS の型紙・プリミティブ・入力の上限
    pub(crate) items: u32,
    /// CSS の関数のプリミティブの数の欄の数
    pub(crate) nums: u32,
}

impl Plain for FilterCount {}
/// 表示の並びの 1 つ（`tree::Op`）と mask（`tree::MaskInfo`）の大きさ
pub(crate) const OP_BYTES: u64 = 8;
/// filter の使い 1 つ（`tree::FilterUse`）の大きさ（M4 の単位 D2）
pub(crate) const FUSE_BYTES: u64 = 112;
pub(crate) const MASK_BYTES: u64 = 88;
/// CSS の基本の形の clip-path の表の 1 つ（`tree::shape::ShapeRec`。ADR-130）
pub(crate) const SHAPE_REC_BYTES: u64 = 328;
/// 平らにする段の仕事 1 つ（`tree::flat::Task`）の大きさ
pub(crate) const TASK_BYTES: u64 = 120;
/// 平らにする段の持ち主ごとの節と群の鎖の欄 1 つ（節か群の番号。`tree::flat::Links`。ADR-211）の大きさ
pub(crate) const LINK_BYTES: u64 = 4;
/// 照明の中身の箱の積み上げの 1 段（`tree::build::lit::LitBox`）・宣言ごとの箱（`DeclBox`）・描く図形のまとまり（`Run`）の大きさ
/// （M4 の単位 E2d）
pub(crate) const LIT_BOX_BYTES: u64 = 128;
pub(crate) const LIT_DECL_BYTES: u64 = 20;
pub(crate) const LIT_RUN_BYTES: u64 = 120;
pub(crate) const KEY_BYTES: u64 = 12;
pub(crate) const SLOT_BYTES: u64 = 20;

/// 木を作る段の見積もり（`Document::estimate_build` が返す元）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct BuildWeights {
    pub(crate) work: u64,
    pub(crate) peak_bytes: u64,
    pub(crate) result_bytes: u64,
    /// 木の節（平らにする段の写し込み）・命令・座標・破線の数の上限と、宣言の鍵の数の上限（木を作る段が容量に使う）
    pub(crate) nodes: u64,
    pub(crate) verbs: u64,
    pub(crate) coords: u64,
    pub(crate) dashes: u64,
    pub(crate) keys: u64,
    /// 重なりを除く前の鍵の数（木を作る段は、規則の並びの宣言も当たる要素ごとに積んでから並べて除く。置き場の容量と
    /// 並べ替えの上限。単位 3 の 2 回目のレビュー）
    pub(crate) raw_keys: u64,
    /// 作る群の数の上限（ADR-117）
    pub(crate) groups: u64,
    /// 型紙の数の上限（ADR-123）
    pub(crate) templates: u64,
    /// 表示の並びと mask の数の上限（ADR-123）。`masks` は clip・mask の効果の数の上限も（filter の効果は含まない）
    pub(crate) ops: u64,
    pub(crate) masks: u64,
    /// filter の使いの数の上限（filter の効果ごとに 1 つ。M4 の単位 D2）
    pub(crate) fuses: u64,
    /// CSS の基本の形の clip-path の表の上限（ADR-130）
    pub(crate) clip_shapes: u64,
    /// グラデーションの要素と stop の要素の数（C3）
    pub(crate) gradients: u64,
    pub(crate) stops: u64,
    /// pattern の要素の数（C4）
    pub(crate) patterns: u64,
    /// marker の要素の数（C5）
    pub(crate) markers: u64,
    /// filter の要素の子の照明がある（M4 の単位 E2d）：木を作る段は、あるときだけ中身の見える矩形の効果（`tree::EFFECT_VISIBLE`）を
    /// 置く（置く分は filter の効果ごとに 2 つまで見積もる）
    pub(crate) lights: bool,
    /// mix-blend-mode の宣言がある（M4 の単位 E2d）：照明の中身の箱が、isolation と clip-path の群を層になりうるものとして扱う
    pub(crate) blends: bool,
    /// filter の型紙を集める（filter の要素と filter の宣言の両方がある。なければ木を作る段は参照の辺もなめない。M4 の単位 C の
    /// 1 回目のレビュー）
    pub(crate) filter_gather: bool,
    /// 数学の関数（`calc()` など）がありうる文書か
    pub(crate) math: bool,
}

/// 文書の全体の量（展開に依らない分）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Globals {
    /// 値のバイトを読む手間の倍率（数学の関数がありうる文書は [`cost::MATH_TIMES`]、ほかは 1）
    times: u64,
    nodes: u64,
    specs: u64,
    keys: u64,
    /// 規則の並びの `d`・破線の宣言の、当たる要素ごとの数と、重なりを除いた数
    sheet_keys_raw: u64,
    sheet_keys_kept: u64,
    poly_attrs: u64,
    /// グラデーションの要素と stop の要素の数、その属性の数と値のバイト数（C3）
    gradients: u64,
    stops: u64,
    grad_attrs: u64,
    grad_attr_bytes: u64,
    /// グラデーションと pattern の要素の、いちばん長い属性（数学の関数のある文書だけ）
    max_server_attr: u64,
    /// pattern の要素の数（C4。属性の数とバイト数はグラデーションと一緒に数える）
    patterns: u64,
    /// image の要素の数（C7。あれば図形の節ごとに画像の塗りを数える）
    images: u64,
    /// marker の要素の数と、marker-start・mid・end の宣言の値の長さの最大（C5）
    markers: u64,
    max_marker: u64,
    /// 宣言ごとに 1 度だけ読む手間と、置き場に書く命令・座標・破線の上限
    decl_work: u64,
    decl_verbs: u64,
    decl_coords: u64,
    /// 照明の中身の箱のために宣言をもう 1 度読んで箱を求める手間の和と、宣言 1 つの命令・座標の最大（照明のある文書だけが使う。
    /// M4 の単位 E2d）
    lit_work: u64,
    lit_verbs: u64,
    lit_coords: u64,
    dashes: u64,
    /// 数学の関数のある、いちばん長い破線の値のバイト数
    max_math_dash: u64,
    /// CSS の `d` の値・`points` の値の最大のバイト数（escape を解いた写しと点の一時の置き場）
    max_css_d: u64,
    max_points: u64,
    /// url の塗りの値の最大のバイト数（受け継いだ url の中身の上限）と、escape があるか
    max_paint: u64,
    paint_escaped: bool,
    max_depth: u64,
    uses: u64,
    /// clipPath・mask の要素の数（型紙の表の上限）
    content_roots: u64,
    /// clip-path・mask の値の最大のバイト数（木を作る段が要素の文脈の url を引き直す手間と、並びの節の辺の数の上限。
    /// `inherit` の値は祖先の宣言なので、文書の全体の最大で数える。ADR-125）
    max_effect: u64,
    /// clip-path の値の最大のバイト数（CSS の基本の形のパスの命令・座標の上限と、読む手間。ADR-130）
    max_clip_shape: u64,
    /// url でも none でもない clip-path の宣言がある（図形ごとに線の箱を求めうる。ADR-133）
    any_shape_clip: bool,
    /// `transform-box` を書いた要素がある（view-box でない参照の箱で変形を解く図形は、木を作る段が外接矩形を求める。C6）
    any_tbox: bool,
    /// stroke-box・border-box になりうる `transform-box` の宣言がある（fill-box・content-box・view-box でない値か、全体の言葉。
    /// 木を作る段が線の箱も求める。C6 の 2 回目のレビュー）
    any_sbox: bool,
    /// `vector-effect` を書いた要素がある（照明の中身の箱が、写したパスの制御点の箱を求めうる。M4 の単位 E2d）
    any_effect: bool,
    /// 文書の要素ごとの木を作る段の重みの和（型紙への道をたどる分の上限。ADR-123）
    all_work: u64,
    /// filter の要素の数と、その子の節・孫の節の数、それらと filter の要素の属性の数と値のバイト数（型紙を集める上限。M4 の
    /// 単位 C）
    filters: u64,
    fe: u64,
    fe_kids: u64,
    fe_attrs: u64,
    fe_attr_bytes: u64,
    /// filter の要素の子の feImage の要素の数（参照先の型紙の数と、それをもう 1 度見る段の上限。M4 の単位 C2）
    fe_images: u64,
    /// filter の要素の子の照明の数（M4 の単位 E2d）
    lights: u64,
    /// mix-blend-mode の宣言がある（M4 の単位 E2d）
    any_blend: bool,
    /// filter の宣言の値の最大のバイト数（並びの長さの上限）と、filter の宣言（全体の言葉も）があるか（M4 の単位 C）
    max_filter: u64,
    any_filter: bool,
    /// 参照の辺の数（要素の辺と並びの節の辺。filter の参照の先を集める一時の置き場の上限。M4 の単位 C）
    edges: u64,
}

/// CSS の基本の形の clip のパスの命令の数の上限（値 `b` バイト：path() の文字列は escape を解いて 2 倍まで、polygon の点は
/// 値の 2 バイトに 1 つまで、ほかは角の丸みの矩形の 10 まで。ADR-130）。
const fn shape_verbs(b: u64) -> u64 {
    let v = path_verbs(b.saturating_mul(2));
    if v < 16 { 16 } else { v }
}

/// CSS の基本の形の clip のパスの座標の数の上限（弧は 10 の座標。角の丸みの矩形は 50 まで）。
const fn shape_coords(b: u64) -> u64 {
    let c = path_coords(b.saturating_mul(2)).saturating_add(b.saturating_mul(2));
    if c < 64 { 64 } else { c }
}

impl Globals {
    /// 参照の辺の数（要素の辺と並びの節の辺。並びの節の辺は `node_weights` のあとに足すので呼び手が入れる。M4 の単位 C）。
    pub(crate) fn set_edges(&mut self, edges: u64) {
        self.edges = edges;
    }
}

/// 図形の要素（宣言でなく節ごとに書くもの）。
fn basic_shape(local: &[u8]) -> bool {
    matches!(local, b"rect" | b"circle" | b"ellipse" | b"line")
}

fn shape(local: &[u8]) -> bool {
    basic_shape(local) || matches!(local, b"path" | b"polyline" | b"polygon")
}

/// パスのデータ `bytes` バイトが書く命令と座標の上限（命令は 1 バイトあたり 1 つ ＋ 1 以下：`values::path` の試験
/// `work_and_verbs_per_byte`。置き場の量は 1 バイトあたり `PATH_GEOMETRY_BYTES` 以下なので、座標はその 8 分の 1。CSS の
/// `path("…")` は escape を解くと 1.5 倍まで長くなるので、呼び手が 2 倍にして渡す）。
const fn path_verbs(bytes: u64) -> u64 {
    bytes.saturating_add(1)
}

const fn path_coords(bytes: u64) -> u64 {
    cost::PATH_GEOMETRY_BYTES.saturating_mul(bytes).saturating_add(8) / 8
}

/// 属性のパスのデータが書く命令と座標の上限を、字句をなめて数える（命令の文字ごとに、続く数の個数を命令の引数の数で
/// 割ったもの ＋ 1（`Z` のあとの暗黙の移動）。数は、数字か `.` で、前が数字でないものの数で数える（`1.5` を 2 つと数え、
/// 多めになる）。弧は旗が次の数とつながりうるので 5 つで 1 つ。読むバイトを塊ずつ払う）。
pub(crate) fn path_scan(v: &[u8], budget: &Budget<'_>) -> Result<PathCount, Error> {
    // (引数の数, 命令 1 つの座標の数, 線の箱の曲線・弧の手間)
    let arity = |c: u8| -> (u64, u64, u64) {
        match c.to_ascii_lowercase_checked() {
            b'm' | b'l' => (2, 2, 0),
            b'h' | b'v' => (1, 2, 0),
            b't' => (2, 4, cost::SBOX_QUAD),
            b'q' => (4, 4, cost::SBOX_QUAD),
            b's' => (4, 6, cost::SBOX_CUBIC),
            b'c' => (6, 6, cost::SBOX_CUBIC),
            b'a' => (5, 10, cost::SBOX_ARC),
            _ => (0, 0, 0),
        }
    };
    let mut meter = crate::xml::lex::ScanMeter::new(0, v.len());
    let mut n = PathCount { verbs: 1, coords: 2, curve_work: 0 };
    let mut cur: Option<(u64, u64, u64)> = None;
    let mut nums = 0u64;
    let mut prev_digit = false;
    let flush = |cur: Option<(u64, u64, u64)>, nums: u64, n: &mut PathCount| {
        let Some((a, c, curve)) = cur else { return };
        let k = if a == 0 { 1 } else { nums.div_ceil_checked(a).max(1) };
        // 暗黙の移動（2 つの座標）を含めて
        n.verbs = n.verbs.saturating_add(k).saturating_add(1);
        n.coords = n.coords.saturating_add(k.saturating_mul(c)).saturating_add(2);
        n.curve_work = n.curve_work.saturating_add(k.saturating_mul(curve));
    };
    for (k, &b) in v.iter().enumerate() {
        meter.pay(budget, k)?;
        let digit = b.is_ascii_digit();
        if b.is_ascii_alphabetic() && b != b'e' && b != b'E' {
            flush(cur, nums, &mut n);
            cur = Some(arity(b));
            nums = 0;
        } else if (digit || b == b'.') && !prev_digit {
            nums = nums.saturating_add(1);
        }
        prev_digit = digit;
    }
    flush(cur, nums, &mut n);
    Ok(n)
}

/// パスのデータが書く命令・座標の数と、線の箱で曲線・弧の区間に払う手間（2 次曲線 [`cost::SBOX_QUAD`]・3 次曲線
/// [`cost::SBOX_CUBIC`]・弧 [`cost::SBOX_ARC`] を区間ごとに足したもの。`geom::sbox::curve_cost`）の上限（[`path_scan`]）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PathCount {
    pub(crate) verbs: u64,
    pub(crate) coords: u64,
    pub(crate) curve_work: u64,
}

/// `d` の宣言が書く命令と座標の上限（属性と、escape のない CSS の `path("…")` は字句をなめて数え（`path` の字も命令として
/// 数えるので多めになる）、escape のある CSS は解くと 1.5 倍まで長くなるのでバイト数の 2 倍から）。
fn d_bound(buf: &[u8], value: Span, css: bool, budget: &Budget<'_>) -> Result<PathCount, Error> {
    let v = value.of(buf);
    if !css || !contains(v, b'\\', budget)? {
        return path_scan(v, budget);
    }
    let eff = (value.len() as u64).saturating_mul(2);
    // 解いた命令の種類は分からないので、どれも 3 次曲線（いちばん大きい手間）として
    Ok(PathCount {
        verbs: path_verbs(eff),
        coords: path_coords(eff),
        curve_work: path_verbs(eff).saturating_mul(cost::SBOX_CUBIC),
    })
}

/// 値にバイト `c` があるか（読むバイトを塊ずつ払う）。
fn contains(v: &[u8], c: u8, budget: &Budget<'_>) -> Result<bool, Error> {
    let mut meter = crate::xml::lex::ScanMeter::new(0, v.len());
    for (k, &b) in v.iter().enumerate() {
        meter.pay(budget, k)?;
        if b == c {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 宣言の種類（塗り・`d`・`stroke-dasharray`）。
const DECL_PAINT: u8 = 0;
const DECL_D: u8 = 1;
const DECL_DASH: u8 = 2;
/// `clip-path`（CSS の基本の形になりうるかを見る）
const DECL_CLIP: u8 = 3;

/// 当たる要素で共有する宣言（規則の並びの値と、展開した値。重なりを除いて 1 度だけ数える）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SheetDecl {
    start: u32,
    end: u32,
    kind: u8,
    src: u8,
    /// CSS の値か（プレゼンテーション属性の `d` なら 0）
    css: u8,
    pad: [u8; 5],
    /// `d` の命令の数と、線の箱の曲線・弧の手間の上限
    verbs: u64,
    curve_work: u64,
}

impl Plain for SheetDecl {}

impl SheetDecl {
    /// 同じ宣言かを決める鍵。
    fn key(&self) -> (u8, u32, u32, u8) {
        (self.src, self.start, self.end, self.kind)
    }
}

/// 値を、当たる要素と文脈で共有する（宣言ごとに 1 度だけ数える）か：規則の並びの値と、`var()` を展開した値（どの置き場でも）。
/// `use` の写しのある文書では、属性と `style` 属性の値も写しの数だけ並ぶので、どの値も。
fn shared(styles: &Styles, s: &Specified) -> bool {
    s.src == SRC_SHEET || s.expanded() || styles.shadow.copied
}

/// 宣言 1 つを全体の量に足す（`d` なら命令の数と曲線・弧の数の上限を返す）。
fn decl(
    g: &mut Globals,
    max_d: &mut PathCount,
    buf: &[u8],
    value: Span,
    css: bool,
    kind: u8,
    budget: &Budget<'_>,
) -> Result<PathCount, Error> {
    let bytes = value.len() as u64;
    match kind {
        DECL_PAINT => {
            // url の塗り（受け継いだ url の中身を引く手間の上限。色の塗りは引かない。escape で書いた url の関数もあるので、
            // `\` があれば url とみなし、解く手間で数える。単位 3 のレビュー）
            let v = value.of(buf);
            let escaped = contains(v, b'\\', budget)?;
            if escaped || has_url(buf, value, budget)? {
                g.max_paint = g.max_paint.max(bytes);
                g.paint_escaped |= escaped;
            }
            Ok(PathCount::default())
        }
        DECL_CLIP => {
            if !g.any_shape_clip && shape_possible(buf, value, budget)? {
                g.any_shape_clip = true;
            }
            Ok(PathCount::default())
        }
        DECL_D => {
            let eff = if css { bytes.saturating_mul(2) } else { bytes };
            let n = d_bound(buf, value, css, budget)?;
            let (verbs, coords) = (n.verbs, n.coords);
            max_d.verbs = max_d.verbs.max(verbs);
            max_d.curve_work = max_d.curve_work.max(n.curve_work);
            if css {
                g.max_css_d = g.max_css_d.max(eff);
            }
            g.keys = g.keys.saturating_add(1);
            g.decl_work =
                g.decl_work.saturating_add(eff.saturating_mul(cost::PATH_BYTE)).saturating_add(cost::BUILD_SPEC);
            g.decl_verbs = g.decl_verbs.saturating_add(verbs);
            g.decl_coords = g.decl_coords.saturating_add(coords);
            lit_decl(g, eff, eff.saturating_mul(cost::PATH_BYTE), verbs, coords);
            Ok(n)
        }
        _ => {
            g.keys = g.keys.saturating_add(1);
            let read = bytes.saturating_mul(g.times);
            g.decl_work =
                g.decl_work.saturating_add(read.saturating_mul(cost::DECL_BYTE)).saturating_add(cost::BUILD_SPEC);
            g.dashes = g.dashes.saturating_add(bytes);
            if g.times > 1 && contains(value.of(buf), b'(', budget)? {
                g.max_math_dash = g.max_math_dash.max(bytes);
            }
            Ok(PathCount::default())
        }
    }
}

/// 照明の中身の箱のために、値 `bytes` バイトのパスのデータか points をもう 1 度読んで（読む手間は `read`）箱を求める分を足す
/// （`tree::build::lit` の宣言ごとの箱。M4 の単位 E2d）。
fn lit_decl(g: &mut Globals, bytes: u64, read: u64, verbs: u64, coords: u64) {
    g.lit_work = g
        .lit_work
        .saturating_add(read)
        .saturating_add(cost::reread32(bytes))
        .saturating_add(verbs.saturating_mul(cost::BOUNDS_SEGMENT))
        .saturating_add(cost::BUILD_SPEC);
    g.lit_verbs = g.lit_verbs.max(verbs);
    g.lit_coords = g.lit_coords.max(coords);
}

/// 照明の中身の箱のために、要素 1 つが払う手間（`tree::build::lit`。M4 の単位 E2d）：置き場を 3 つまで積み（自分・型紙の根・
/// 表示の領域の切り取りの群）、変形の指定（`moved` バイト。字句と数に、数の読み直し）を探して読み直し、表示の領域の属性（`view`：見る属性の数と
/// 値のバイト数。svg と symbol だけ）を読み直し、宣言の鍵を引き（`keys` 個）、切り取りの矩形を filter の要素へ写して外の切り取りと
/// 合わせ（16 歩）、描く図形のまとまりを 2 つまで（図形と、閉じた層）足して切り取りの矩形と照らし、集める要素へ写し（18 歩ずつ）、閉じて
/// 親に写す。
fn lit_visit(specs: u64, moved: u64, view: (u64, u64), keys: u64) -> u64 {
    specs
        .saturating_mul(cost::OP_STEP)
        .saturating_add(cost::BUILD_SPEC)
        .saturating_add(
            moved.saturating_mul(cost::BUILD_BYTE.saturating_add(cost::number(1)).saturating_add(cost::scan(1))),
        )
        .saturating_add(view.0.saturating_mul(cost::OP_STEP))
        .saturating_add(view.1.saturating_mul(cost::BUILD_BYTE))
        .saturating_add(cost::OP_STEP.saturating_add(cost::copy(LIT_BOX_BYTES)).saturating_mul(3))
        .saturating_add(cost::search(keys))
        .saturating_add(cost::OP_STEP.saturating_mul(52))
}

/// 型紙への道の要素 1 つが、照明の中身の箱の置き場に払う手間（素通しの入れ物と型紙の根。`tree::build::lit` の `apart` と `close`）。
fn lit_pass() -> u64 {
    cost::OP_STEP.saturating_add(cost::copy(LIT_BOX_BYTES)).saturating_mul(2)
}

/// 小文字にする（ASCII の文字だけ。std の Unicode の表に依らない）。
trait Lower {
    fn to_ascii_lowercase_checked(self) -> u8;
}

impl Lower for u8 {
    fn to_ascii_lowercase_checked(self) -> u8 {
        if self.is_ascii_uppercase() { self | 0x20 } else { self }
    }
}

/// 切り上げの割り算（0 で割るなら 0）。
trait DivCeil {
    fn div_ceil_checked(self, d: u64) -> u64;
}

impl DivCeil for u64 {
    fn div_ceil_checked(self, d: u64) -> u64 {
        match (self.checked_div(d), self.checked_rem(d)) {
            (Some(q), Some(r)) => q.saturating_add(u64::from(r != 0)),
            _ => 0,
        }
    }
}

/// `points` の値 `bytes` バイトが書く命令と座標の上限（数は 2 つめから区切りか符号か点が要るので (bytes + 1) / 2 個まで。
/// 点はその半分。移動と線と閉じ）。
const fn points_verbs(bytes: u64) -> u64 {
    (bytes >> 1).saturating_add(3)
}

const fn points_coords(bytes: u64) -> u64 {
    bytes.saturating_add(4)
}

/// 要素ごとに名前で引く属性（たどる段：use の x・y と、use の中の symbol が引く use の width・height、入れ子の svg と
/// symbol の x・y・width・height・viewBox・preserveAspectRatio。木を作る段：line の x1・y1・x2・y2、図形の pathLength、
/// polyline・polygon の points（値は宣言ごとに 1 度だけ読むので、引く回数だけ）。型紙の根の clipPath・mask・marker の属性は
/// 型紙を作る文書の位置で 1 度だけ読むので、参照ごとでなく要素ごとに 1 度数える（`grad_attr_bytes`。C5 の 4 回目のレビュー））。
fn looked_up(local: &[u8]) -> &'static [&'static [u8]] {
    match local {
        b"use" => &[b"x", b"y", b"width", b"height"],
        b"svg" | b"symbol" => &[b"x", b"y", b"width", b"height", b"viewBox", b"preserveAspectRatio"],
        b"line" => &[b"x1", b"y1", b"x2", b"y2", b"pathLength"],
        b"polyline" | b"polygon" => &[b"pathLength"],
        b"rect" | b"circle" | b"ellipse" | b"path" => &[b"pathLength"],
        // 画像は表示の領域の属性の生の値を見る（壊れた width・height は描かない。C7 の 1 回目のレビュー）
        b"image" => &[b"width", b"height", b"preserveAspectRatio"],
        _ => &[],
    }
}

/// 文脈 `root` の節 `node` の、展開した長さの属性の行の数と、値のバイト数（使うときに壊れた値の `0` も 1 バイトに数える）。
fn length_rows(styles: &Styles, root: u32, node: u32, budget: &Budget<'_>) -> Result<(u64, u64), Error> {
    let (mut n, mut bytes) = (0u64, 0u64);
    if styles.lengths {
        for s in styles.of_in(root, node).iter().rev().take_while(|s| s.prop >= ATTR_FIRST) {
            budget.spend(cost::OP_STEP)?;
            n = n.saturating_add(1);
            bytes = bytes.saturating_add(s.value.len() as u64).saturating_add(1);
        }
    }
    Ok((n, bytes))
}

/// 値に `url` があるか（大文字小文字を問わない。読むバイトを塊ずつ払う）。
fn has_url(buf: &[u8], span: crate::xml::lex::Span, budget: &Budget<'_>) -> Result<bool, Error> {
    let v = span.of(buf);
    let mut meter = crate::xml::lex::ScanMeter::new(0, v.len());
    for k in 0..v.len() {
        meter.pay(budget, k)?;
        if v.get(k..k.saturating_add(3)).is_some_and(|w| w.eq_ignore_ascii_case(b"url")) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `clip-path` の値が CSS の基本の形になりうるか（頭の字句が url の字句・`url(` の関数・`none` でない。注釈は字句を読む口が
/// 飛ばすので、注釈の中の字に惑わされない。読むのは頭の字句まで。3 回目のレビュー）。
fn shape_possible(buf: &[u8], value: Span, budget: &Budget<'_>) -> Result<bool, Error> {
    use crate::css::lex::{Kind, Lexer, name_of};
    let mut lx = Lexer::over(buf, value, budget);
    loop {
        let t = lx.next()?;
        return Ok(match t.kind {
            Kind::Whitespace => continue,
            Kind::Eof | Kind::Url | Kind::BadUrl => false,
            Kind::Function => !name_of(buf, t.inner, t.escaped, budget)?.is(b"url"),
            Kind::Ident => !name_of(buf, t.inner, t.escaped, budget)?.is(b"none"),
            _ => true,
        });
    }
}

/// 文書の全体の量を求める 1 度目（受け継いだ d・塗りの最大、深さ、use の数、宣言の量。規則の並びの `d`・破線の宣言は重なりを
/// 除いて 1 度ずつ）。`node_weights` の積み上げの枠を小さくするため分ける。
#[inline(never)]
fn global_pass<'b>(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &[u8],
    styles: &Styles,
    times: u64,
    budget: &'b Budget<'b>,
) -> Result<(Globals, PathCount, MVec<'b, SheetDecl>), Error> {
    let subst = styles.expanded.as_slice();
    let bufs = crate::style::computed::Bufs { input, store: doc.store.as_slice(), sheet, subst };
    let nodes = doc.nodes.as_slice();
    let n = nodes.len();
    let d_id = lookup(b"d", false);
    let dash_id = lookup(b"stroke-dasharray", false);
    let fill_id = lookup(b"fill", false);
    let stroke_id = lookup(b"stroke", false);
    let effect_ids = [lookup(b"clip-path", false), lookup(b"mask-image", false)];
    let clip_ps = lookup(b"clip-path", false);
    let tbox_id = lookup(b"transform-box", false);
    let vector_id = lookup(b"vector-effect", false);
    let marker_ids = [b"marker-start".as_slice(), b"marker-mid", b"marker-end"].map(|n| lookup(n, false));
    let filter_id = lookup(b"filter", false);
    let mut g = Globals { nodes: n as u64, times, ..Globals::default() };
    filter_counts(doc, input, styles, &mut g, budget)?;
    // 1 度目：文書の全体の量（受け継いだ d・塗りの最大、深さ、use の数、宣言の量）
    let mut depth: MVec<'_, u32> = MVec::with_capacity(budget, n)?;
    let mut max_d = PathCount::default();
    let mut sheet_decls: MVec<'_, SheetDecl> = MVec::new(budget);
    // use の中身の影の木の指定の値も、節を含む影の根ごとに数える（どの文脈の値でも足りるように。ADR-114 (8)）
    let mut sweep = Sweep::new(budget);
    for (i, node) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        sweep.advance(&styles.shadow, i as u32)?;
        let dp = if node.parent == NONE { 0 } else { depth.get(node.parent as usize).copied().unwrap_or(0) };
        let me = dp.saturating_add(1);
        depth.push(me)?;
        if node.kind != KIND_ELEMENT {
            continue;
        }
        g.max_depth = g.max_depth.max(u64::from(me));
        let svg = node.ns == NS_SVG;
        let local = node.local.of(input);
        if svg && local == b"use" {
            g.uses = g.uses.saturating_add(1);
        }
        // 画像の要素（C7）
        if svg && local == b"image" {
            g.images = g.images.saturating_add(1);
        }
        // 型紙になりうる要素（clipPath・mask・pattern。型紙は文書の位置で 1 度だけ作る。ADR-123・C4）
        if svg && matches!(local, b"clipPath" | b"mask" | b"pattern" | b"marker") {
            g.content_roots = g.content_roots.saturating_add(1);
        }
        // グラデーションの要素と stop（どれも文書の位置で 1 度ずつ集める。属性を名前で引き、値を読む。C3）と pattern の要素（C4）・
        // marker の要素（C5）。clipPath・mask の型紙の根も単位と領域の属性を文書の位置で 1 度読む（長い値を読む手間。C5 の 3 回目・
        // 4 回目のレビュー）
        let grad = svg && matches!(local, b"linearGradient" | b"radialGradient");
        let pat = svg && local == b"pattern";
        let mk = svg && local == b"marker";
        let tmpl = svg && matches!(local, b"clipPath" | b"mask");
        if grad || pat || mk || tmpl || (svg && local == b"stop") {
            if grad {
                g.gradients = g.gradients.saturating_add(1);
            } else if pat {
                g.patterns = g.patterns.saturating_add(1);
            } else if mk {
                g.markers = g.markers.saturating_add(1);
            } else if !tmpl {
                g.stops = g.stops.saturating_add(1);
            }
            g.grad_attrs = g.grad_attrs.saturating_add(node.attrs.len() as u64);
            for a in doc.attrs_of(node) {
                budget.spend(cost::OP_STEP)?;
                g.grad_attr_bytes = g.grad_attr_bytes.saturating_add(a.value.len() as u64);
                if times > 1 && (grad || pat) {
                    g.max_server_attr = g.max_server_attr.max(a.value.len() as u64);
                }
            }
            let (rows, bytes) = length_rows(styles, NONE, i as u32, budget)?;
            g.grad_attrs = g.grad_attrs.saturating_add(rows);
            g.grad_attr_bytes = g.grad_attr_bytes.saturating_add(bytes);
            if times > 1 && (grad || pat) {
                g.max_server_attr = g.max_server_attr.max(bytes);
            }
        }
        for s in contexts(styles, &sweep, i as u32, budget) {
            let s = s?;
            budget.spend(cost::OP_STEP)?;
            g.specs = g.specs.saturating_add(1);
            let p = Some(s.prop);
            if s.wide == WIDE_NONE && effect_ids.contains(&p) {
                g.max_effect = g.max_effect.max(s.value.len() as u64);
            }
            if s.wide == WIDE_NONE && p == clip_ps {
                g.max_clip_shape = g.max_clip_shape.max(s.value.len() as u64);
            }
            if p == filter_id {
                g.any_filter = true;
                if s.wide == WIDE_NONE {
                    g.max_filter = g.max_filter.max(s.value.len() as u64);
                }
            }
            if p == vector_id {
                g.any_effect = true;
            }
            if p == tbox_id {
                g.any_tbox = true;
                if !g.any_sbox {
                    g.any_sbox = stroke_box_possible(&bufs, s, budget)?;
                }
            }
            if s.wide == WIDE_NONE && marker_ids.contains(&p) {
                g.max_marker = g.max_marker.max(s.value.len() as u64);
            }
            let kind = if p == fill_id || p == stroke_id {
                DECL_PAINT
            } else if s.wide != WIDE_NONE {
                continue;
            } else if p == clip_ps {
                // 形になりうるか（1 つ見つかれば、あとは読まない。規則の並びの宣言は 1 度だけ。3 回目のレビュー）
                if g.any_shape_clip {
                    continue;
                }
                DECL_CLIP
            } else if p == d_id {
                DECL_D
            } else if p == dash_id {
                DECL_DASH
            } else {
                continue;
            };
            // 規則の並びの宣言は当たる要素で共有するので、宣言ごとに 1 度だけ数える（並べて重なりを除いてから。単位 3 の
            // レビュー）
            if shared(styles, s) {
                if kind == DECL_D || kind == DECL_DASH {
                    g.sheet_keys_raw = g.sheet_keys_raw.saturating_add(1);
                }
                sheet_decls.push(SheetDecl {
                    start: s.value.start,
                    end: s.value.end,
                    kind,
                    src: s.src,
                    css: u8::from(s.origin != ORIGIN_ATTR),
                    pad: [0; 5],
                    verbs: 0,
                    curve_work: 0,
                })?;
                continue;
            }
            decl(&mut g, &mut max_d, bufs.of(s.src), s.value, s.origin != ORIGIN_ATTR, kind, budget)?;
        }
        if svg && matches!(local, b"polyline" | b"polygon") {
            g.poly_attrs = g.poly_attrs.saturating_add(node.attrs.len() as u64);
            if let Some(v) = doc.attr(input, node, NS_NONE, b"points", budget)? {
                let bytes = v.len() as u64;
                g.keys = g.keys.saturating_add(1);
                g.max_points = g.max_points.max(bytes);
                g.decl_work =
                    g.decl_work.saturating_add(bytes.saturating_mul(cost::DECL_BYTE)).saturating_add(cost::BUILD_SPEC);
                g.decl_verbs = g.decl_verbs.saturating_add(points_verbs(bytes));
                g.decl_coords = g.decl_coords.saturating_add(points_coords(bytes));
                let read = bytes.saturating_mul(cost::DECL_BYTE);
                lit_decl(&mut g, bytes, read, points_verbs(bytes), points_coords(bytes));
            }
        }
    }
    drop(depth);
    // 規則の並びの宣言を 1 度ずつ
    stable_sort(budget, sheet_decls.as_mut_slice(), |a, b| a.key() < b.key())?;
    let mut keep = 0usize;
    for k in 0..sheet_decls.len() {
        budget.spend(cost::OP_STEP)?;
        let Some(mut x) = sheet_decls.get(k).copied() else { break };
        if keep > 0 && sheet_decls.get(keep.saturating_sub(1)).is_some_and(|y| y.key() == x.key()) {
            continue;
        }
        let n =
            decl(&mut g, &mut max_d, bufs.of(x.src), Span { start: x.start, end: x.end }, x.css != 0, x.kind, budget)?;
        (x.verbs, x.curve_work) = (n.verbs, n.curve_work);
        if x.kind == DECL_D || x.kind == DECL_DASH {
            g.sheet_keys_kept = g.sheet_keys_kept.saturating_add(1);
        }
        if let Some(y) = sheet_decls.get_mut(keep) {
            *y = x;
        }
        keep = keep.saturating_add(1);
    }
    sheet_decls.truncate(keep);
    Ok((g, max_d, sheet_decls))
}

/// [`node_weights`] の結果：要素ごとの重み・文書の全体の量・群になりうる印（群・形の clip・表示の領域の切り取り）・要素ごとの
/// filter の並びの上限（filter の宣言のない文書は空）。
pub(crate) type NodeTables<'b> = (MVec<'b, u64>, Globals, MVec<'b, u8>, MVec<'b, FilterCount>);

/// 要素ごとの重み（展開した要素 1 つの手間）と、文書の全体の量を求める。`start` は要素ごとの辺の始まり（節の数 ＋ 1）、`ids` は id の
/// 数、`math` は数学の関数がありうる文書か。
pub(crate) fn node_weights<'b>(
    doc: &XmlDoc,
    input: &[u8],
    sheet: &[u8],
    styles: &Styles,
    start: &[u32],
    (ids, math): (u64, bool),
    budget: &'b Budget<'b>,
) -> Result<NodeTables<'b>, Error> {
    let subst = styles.expanded.as_slice();
    let bufs = crate::style::computed::Bufs { input, store: doc.store.as_slice(), sheet, subst };
    let nodes = doc.nodes.as_slice();
    let n = nodes.len();
    let d_id = lookup(b"d", false);
    let dash_id = lookup(b"stroke-dasharray", false);
    let fill_id = lookup(b"fill", false);
    let stroke_id = lookup(b"stroke", false);
    let filter_id = lookup(b"filter", false);
    // 1 度目：文書の全体の量
    let (mut g, max_d, sheet_decls) =
        global_pass(doc, input, sheet, styles, if math { cost::MATH_TIMES } else { 1 }, budget)?;
    // 図形が受け継ぎうる url の塗りの長さ：祖先の並び（行きがけの順なので親が先）の url の塗りの最大と、use の中身が
    // use から受け継ぐ分（どの use でも、その祖先の並びの最大以下）。文書のどこかの長い url で、すべての図形を数えない
    // （単位 3 の 2 回目のレビュー）
    let mut chain: MVec<'_, u64> = MVec::with_capacity(budget, if g.max_paint == 0 { 0 } else { n })?;
    let mut use_paint = 0u64;
    if g.max_paint > 0 {
        let mut sweep = Sweep::new(budget);
        for (i, node) in nodes.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            sweep.advance(&styles.shadow, i as u32)?;
            let mut own = if node.parent == NONE { 0 } else { chain.get(node.parent as usize).copied().unwrap_or(0) };
            if node.kind == KIND_ELEMENT {
                for s in contexts(styles, &sweep, i as u32, budget) {
                    let s = s?;
                    budget.spend(cost::OP_STEP)?;
                    let p = Some(s.prop);
                    if (p == fill_id || p == stroke_id) && s.wide == WIDE_NONE {
                        let buf = bufs.of(s.src);
                        if contains(s.value.of(buf), b'\\', budget)? || has_url(buf, s.value, budget)? {
                            own = own.max(s.value.len() as u64);
                        }
                    }
                }
                if node.ns == NS_SVG && node.local.of(input) == b"use" {
                    use_paint = use_paint.max(own);
                }
            }
            chain.push(own)?;
        }
    }
    let paint_of = |i: usize| {
        let bytes = chain.get(i).copied().unwrap_or(0).max(use_paint);
        if bytes == 0 { cost::BUILD_PAINT_COLOR } else { cost::build_paint(bytes, g.paint_escaped, ids) }
    };
    // 2 度目：要素ごとの重み
    let lookups = cost::search(g.keys).saturating_mul(2);
    let node_push = cost::OP_STEP.saturating_add(cost::copy(PATH_NODE_BYTES));
    let mut w: MVec<'_, u64> = MVec::with_capacity(budget, n)?;
    // 群になりうる節の印（opacity・mix-blend-mode・isolation の宣言がどれかの文脈にある。木を作る段の群の表の上限。ADR-117）
    let opacity_id = lookup(b"opacity", false);
    let blend_id = lookup(b"mix-blend-mode", false);
    let isolation_id = lookup(b"isolation", false);
    let clip_id = lookup(b"clip-path", false);
    let mask_id = lookup(b"mask-image", false);
    // 自分の変形の指定（属性の transform も。全体の言葉も）：transform-box の参照の箱で解くのはこれのある図形だけ（C6 の 2 回目の
    // レビュー）
    let moves = [b"transform".as_slice(), b"translate", b"rotate", b"scale"].map(|n| lookup(n, false));
    let mut groupish: MVec<'b, u8> = MVec::with_capacity(budget, n)?;
    // 要素ごとの filter の並びの上限（項の数と CSS の関数の数の欄の数。filter の宣言のある文書だけ。展開の数えが効果・CSS の
    // 型紙・プリミティブ・数の置き場の上限に足す。M4 の単位 C の 1 回目と 3 回目のレビュー）
    let mut fitems: MVec<'b, FilterCount> = MVec::with_capacity(budget, if g.any_filter { n } else { 0 })?;
    let mut sweep = Sweep::new(budget);
    // 前に求めた filter の宣言の値の上限（値の置き場・始め・終わりと、[`filter_shape`] の結果）
    let mut shape_memo: ((u8, u32, u32), (u64, u64)) = ((u8::MAX, 0, 0), (0, 0));
    for (i, node) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        sweep.advance(&styles.shadow, i as u32)?;
        if node.kind != KIND_ELEMENT {
            w.push(0)?;
            groupish.push(0)?;
            if g.any_filter {
                fitems.push(FilterCount::default())?;
            }
            continue;
        }
        let mut children = 0u64;
        let mut c = node.first_child;
        while c != NONE {
            budget.spend(cost::OP_STEP)?;
            children = children.saturating_add(1);
            c = nodes.get(c as usize).map_or(NONE, |x| x.next_sibling);
        }
        let svg = node.ns == NS_SVG;
        let local = if svg { node.local.of(input) } else { &[][..] };
        // 名前で引く属性（引く回数と、引いて読む値のバイト数）
        let looked = looked_up(local);
        let attrs = doc.attrs_of(node);
        let mut attr_bytes = 0u64;
        if !looked.is_empty() {
            for a in attrs {
                budget.spend(cost::OP_STEP)?;
                if a.ns == NS_NONE && looked.contains(&a.local.of(input)) {
                    attr_bytes = attr_bytes.saturating_add(a.value.len() as u64);
                }
            }
        }
        // 文脈（文書と、節を含む影の木）ごとに数え、いちばん大きいものを使う（ADR-114 (8)）
        let mut grp = false;
        let mut shaped = false;
        let mut filt = false;
        // filter の宣言の値の最大のバイト数（`inherit` は文書の全体の最大。ほかの全体の言葉は none）
        let mut fbytes = 0u64;
        // その項と数の欄の数の上限（宣言ごとの上限の最大）
        let mut fcount = (0u64, 0u64);
        let mut moved = false;
        // 変形の宣言の値の最大のバイト数（照明の中身の箱が読み直す。M4 の単位 E2d）
        let mut move_bytes = 0u64;
        let mut specs = 0u64;
        let mut spec_bytes = 0u64;
        // 展開した長さの属性の行と、その値のバイト数（いちばん多い文脈のもの）
        let mut rows = (0u64, 0u64);
        let mut own_d: Option<PathCount> = None;
        for root in core::iter::once(NONE).chain(sweep.active().iter().copied()) {
            if root != NONE {
                styles.shadow.pay_context(budget)?;
            }
            let (mut c_specs, mut c_bytes, mut c_d) = (0u64, 0u64, None::<PathCount>);
            let r = length_rows(styles, root, i as u32, budget)?;
            rows = (rows.0.max(r.0), rows.1.max(r.1));
            for s in styles.of_in(root, i as u32) {
                budget.spend(cost::OP_STEP)?;
                c_specs = c_specs.saturating_add(1);
                let p = Some(s.prop);
                if p == opacity_id || p == blend_id || p == isolation_id || p == clip_id || p == mask_id {
                    grp = true;
                    g.any_blend = g.any_blend || p == blend_id;
                }
                // filter の宣言（none でも全体の言葉でも。群と filter の効果を作りうる。M4 の単位 C）
                if p == filter_id {
                    grp = true;
                    filt = true;
                    let (b, c) = match s.wide {
                        WIDE_NONE => {
                            // 規則の並びの宣言は多くの要素と文脈が同じ値を指すので、前に求めた値と同じ所なら使い回す
                            // （4 回目のレビュー）
                            let key = (s.src, s.value.start, s.value.end);
                            if shape_memo.0 != key {
                                let v = bufs.of(s.src).get(s.value.start as usize..s.value.end as usize).unwrap_or(&[]);
                                shape_memo = (key, filter_shape(v, budget)?);
                            }
                            (s.value.len() as u64, shape_memo.1)
                        }
                        WIDE_INHERIT => (g.max_filter, filter_bound(g.max_filter)),
                        _ => (0, (0, 0)),
                    };
                    fbytes = fbytes.max(b);
                    fcount = (fcount.0.max(c.0), fcount.1.max(c.1));
                }
                // CSS の基本の形の clip-path になりうる（url の値も数える：安全側。ADR-130）
                if p == clip_id {
                    shaped = true;
                }
                if moves.contains(&p) {
                    moved = true;
                    move_bytes = move_bytes.max(s.value.len() as u64);
                }
                // d と stroke-dasharray は宣言ごとに 1 度だけ読む（計算した値は頭の字句を 1 つ見るだけ）
                if Some(s.prop) != d_id && Some(s.prop) != dash_id {
                    c_bytes = c_bytes.saturating_add(s.value.len() as u64);
                }
                if Some(s.prop) == d_id {
                    c_d = Some(if s.wide != WIDE_NONE {
                        max_d
                    } else if shared(styles, s) {
                        let key = (s.src, s.value.start, s.value.end, DECL_D);
                        let j = lower_bound_try(budget, sheet_decls.as_slice(), |x| Ok(x.key() < key))?;
                        sheet_decls.get(j).filter(|x| x.key() == key).map_or(max_d, |x| PathCount {
                            verbs: x.verbs,
                            coords: 0,
                            curve_work: x.curve_work,
                        })
                    } else {
                        d_bound(bufs.of(s.src), s.value, s.origin != ORIGIN_ATTR, budget)?
                    });
                }
            }
            specs = specs.max(c_specs);
            spec_bytes = spec_bytes.max(c_bytes);
            own_d = match (own_d, c_d) {
                (Some(a), Some(b)) => Some(PathCount {
                    verbs: a.verbs.max(b.verbs),
                    coords: 0,
                    curve_work: a.curve_work.max(b.curve_work),
                }),
                (a, b) => a.or(b),
            };
        }
        let a = start.get(i).copied().unwrap_or(0);
        let b = start.get(i.saturating_add(1)).copied().unwrap_or(a);
        let edges = u64::from(b.saturating_sub(a));
        // polyline・polygon は points も引く（値は宣言ごとに 1 度だけ読む）
        let content_root = svg && matches!(local, b"clipPath" | b"mask" | b"marker");
        let extra =
            u64::from(matches!(local, b"polyline" | b"polygon")).saturating_add(if content_root { 8 } else { 0 });
        let probes =
            (attrs.len() as u64).saturating_add(rows.0).saturating_mul((looked.len() as u64).saturating_add(extra));
        let attr_bytes = attr_bytes.saturating_add(rows.1);
        let attr_read = attr_bytes.saturating_mul(g.times);
        // 開いた要素の積み上げに積む分（`Open` の push）と、閉じるときの 2 つの `OP_STEP`（下ろすループと `close_open`）。
        // 群になりうる要素は群の表に積む分も（ADR-117）
        // 閉じるときに外接矩形を親へ写す分と、clip-path・mask の参照先を辺から引く分（ADR-123）
        let mut x = cost::build_node(children, probes, attr_read, specs, spec_bytes.saturating_mul(g.times), edges)
            .saturating_add(cost::OP_STEP.saturating_mul(7))
            .saturating_add(cost::copy(OPEN_BYTES))
            .saturating_add(edges.saturating_mul(cost::OP_STEP));
        if moved && g.times > 1 {
            // 変形の数学の関数：割合の係数を求めるために、値をあと 3 度読む（`style::computed` の `transform`）
            x = x.saturating_add(move_bytes.saturating_mul(cost::BUILD_BYTE.saturating_mul(g.times).saturating_mul(3)));
        }
        if grp {
            // 群の表に積む分と、clip・mask の効果を 2 つまで積む分（逆の変形で箱を写す）。clip-path・mask の url を文脈の
            // 計算した値から引き直し（escape を解いて id を引く）、要素の辺と並びの節の辺（url の数は値の 5 バイトに 1 つ
            // まで）をなめる分（ADR-125）
            let list = (g.max_effect / 5).saturating_add(1);
            x = x
                .saturating_add(cost::OP_STEP.saturating_mul(7))
                .saturating_add(cost::copy(GROUP_BYTES))
                .saturating_add(cost::copy(EFFECT_BYTES).saturating_mul(2))
                .saturating_add(cost::build_paint(g.max_effect, true, ids).saturating_mul(2))
                .saturating_add(
                    edges.saturating_mul(list.saturating_add(1)).saturating_mul(cost::OP_STEP).saturating_mul(2),
                );
        }
        // CSS の基本の形の clip-path：値を 2 度読み（要素の文脈と閉じるとき）、パスを書き、外接矩形を求め、clip の節・効果・
        // 形の表に積む（ADR-130）
        if shaped {
            x = x.saturating_add(shaped_work(g.max_clip_shape, g.times));
        }
        // filter の宣言のある要素：並びを解いて効果と CSS の関数のプリミティブを積む（M4 の単位 C）
        // （型紙への道をたどる分・集めるたどりの上限 `all_work` には入れない：どちらも filter の並びを解かない。3 回目のレビュー）
        if filt {
            // 要素の辺をなめて、輪として取り除いた参照を探す分（`doc::walk` の `filter_links`。型紙への道をたどるときも）
            x = x.saturating_add(edges.saturating_mul(cost::OP_STEP));
        }
        let fwork = if filt { filter_work(fbytes, fcount, ids, g.filters, g.times) } else { 0 };
        // 照明のある文書：中身の箱を集める（描く木をたどるときだけ。M4 の単位 E2d）
        let lwork = if g.lights > 0 {
            let view = if svg && matches!(local, b"svg" | b"symbol") { (probes, attr_read) } else { (0, 0) };
            lit_visit(specs, move_bytes.saturating_mul(g.times), view, g.keys)
        } else {
            0
        };
        // marker を付けうる要素：3 つの marker の url を計算した値から引き（escape を解いて id を引く）、要素の辺をなめ、付けた
        // marker の記録を積み、文脈の塗りに line の塗りと太さ 0 の線の塗りを解く（marker の要素のある文書だけ。C5）
        if g.markers > 0 && crate::doc::refs::markable(local) {
            x = x
                .saturating_add(
                    cost::build_paint(g.max_marker, true, ids)
                        .saturating_add(edges.saturating_mul(cost::OP_STEP))
                        .saturating_mul(3),
                )
                .saturating_add(paint_of(i).saturating_mul(2))
                .saturating_add(cost::OP_STEP.saturating_mul(16))
                .saturating_add(cost::copy(MARKER_USE_BYTES));
        }
        // 入れ子の svg・symbol の表示の領域で切る群：矩形のパスを書き、形の clip の節・効果・群・開いた要素を積む（根の svg は
        // 切らない。C6）
        if svg && matches!(local, b"svg" | b"symbol") && i != 0 {
            x = x.saturating_add(cost::OP_STEP.saturating_mul(16)).saturating_add(cost::SHAPE_WRITE).saturating_add(
                cost::copy(
                    PATH_NODE_BYTES.saturating_add(EFFECT_BYTES).saturating_add(GROUP_BYTES).saturating_add(OPEN_BYTES),
                ),
            );
        }
        // marker の要素：属性を名前で引いて読み（9 つまで）、表と箱の切り取りの節を積み、filter の辺をなめる（C5）
        if svg && local == b"marker" {
            x = x
                .saturating_add(cost::OP_STEP.saturating_mul(64))
                .saturating_add(edges.saturating_mul(cost::OP_STEP))
                .saturating_add(probes.saturating_mul(9))
                .saturating_add(cost::copy(MARKER_REC_BYTES.saturating_add(PATH_NODE_BYTES)))
                .saturating_add(cost::SHAPE_WRITE);
        }
        // 型紙の根：単位・領域・mask-type を読む（指定の値をなめる）
        if content_root {
            x = x.saturating_add(cost::OP_STEP.saturating_mul(64)).saturating_add(specs.saturating_mul(cost::OP_STEP));
        }
        // use は中身の影の根を表から引く（ADR-114 (8)）
        if local == b"use" && !styles.shadow.is_empty() {
            x = x.saturating_add(cost::search(styles.shadow.uses.len() as u64));
        }
        // 画像の要素：読んだ画像を引き（要素の数まで 2 分の探索）、表示の領域と preserveAspectRatio を求め（属性を名前で引いて
        // 読む）、矩形のパスを書き、外接矩形を求め、節と画像の塗りを積む（C7。ADR-172）
        if svg && local == b"image" {
            x = x.saturating_add(image_visit_work(n as u64, probes, attr_read, specs, node_push));
        }
        if shape(local) {
            let (segs, curve_work) = if basic_shape(local) {
                // 角の丸い rect・circle・ellipse は弧 4 つ、line は直線だけ
                (cost::SHAPE_VERBS, if local == b"line" { 0 } else { cost::SHAPE_ARCS.saturating_mul(cost::SBOX_ARC) })
            } else if local == b"path" {
                own_d.map_or((0, 0), |n| (n.verbs, n.curve_work))
            } else {
                let bytes = doc.attr(input, node, NS_NONE, b"points", budget)?.map_or(0, |v| v.len() as u64);
                (points_verbs(bytes), 0)
            };
            let write = if basic_shape(local) { cost::SHAPE_WRITE } else { 0 };
            x = x
                .saturating_add(paint_of(i).saturating_mul(2))
                // 外接矩形は描く座標系と、clip・mask の箱の図形の座標系の 2 度（ADR-123）と、グラデーションの objectBoundingBox
                // の箱（グラデーションのある文書だけ。C3）
                .saturating_add(segs.saturating_mul(cost::BOUNDS_SEGMENT).saturating_mul(2))
                .saturating_add(if g.gradients.saturating_add(g.patterns) > 0 {
                    segs.saturating_mul(cost::BOUNDS_SEGMENT)
                } else {
                    0
                })
                // 移動だけのパスの marker の節の箱（移動の点。marker の要素のある文書だけ。C5 の 1 回目のレビュー）
                .saturating_add(if g.markers > 0 { segs.saturating_mul(cost::BOUNDS_SEGMENT) } else { 0 })
                // 太さが画面の単位の線の、写したパスの制御点の箱（照明と vector-effect のある文書だけ。M4 の単位 E2d）
                .saturating_add(if g.lights > 0 && g.any_effect {
                    segs.saturating_mul(cost::BOUNDS_SEGMENT)
                } else {
                    0
                })
                // 線の箱（CSS の基本の形の clip-path のある文書だけ。曲線・弧は軸に沿う所と内側の尖りも求める。ADR-134）
                .saturating_add(if g.any_shape_clip {
                    segs.saturating_mul(cost::BOUNDS_SEGMENT).saturating_add(curve_work)
                } else {
                    0
                })
                // transform-box の参照の箱（外接矩形と、stroke-box・border-box なら線の箱。transform-box を書いた文書の、自分の変形の
                // 指定がある図形だけ。C6・C6 の 2 回目のレビュー）
                .saturating_add(if g.any_tbox && moved {
                    segs.saturating_mul(cost::BOUNDS_SEGMENT.saturating_mul(if g.any_sbox { 2 } else { 1 }))
                        .saturating_add(if g.any_sbox { curve_work } else { 0 })
                        .saturating_add(cost::OP_STEP.saturating_mul(32))
                } else {
                    0
                })
                .saturating_add(lookups)
                .saturating_add(write)
                .saturating_add(node_push);
        }
        w.push(x.saturating_add(fwork).saturating_add(lwork))?;
        g.all_work = g.all_work.saturating_add(x).saturating_add(if g.lights > 0 { lit_pass() } else { 0 });
        // 入れ子の svg・symbol は表示の領域で切る群と形の clip の節を作りうる（根の svg は切らない。C6）
        let vp_clip = svg && matches!(local, b"svg" | b"symbol") && i != 0;
        groupish.push(u8::from(grp) | (u8::from(shaped) << 1) | (u8::from(vp_clip) << 2))?;
        if g.any_filter {
            let (items, nums) = if filt { fcount } else { (0, 0) };
            fitems.push(FilterCount {
                items: u32::try_from(items).unwrap_or(u32::MAX),
                nums: u32::try_from(nums).unwrap_or(u32::MAX),
            })?;
        }
    }
    Ok((w, g, groupish, fitems))
}

/// 節ごとの、文字を持つ要素（`text`・`tspan`・`textPath` と、その中の `a`）が木に作りうる節の数の上限：直下の文字の節の数 ＋ 1
/// （m5-plan.md §3.4。書体の替わり・`rotate` では節を分けない）。飾りの線のある文書（`decor`）では、字の前と後ろの線の節の分も数える。ほかの節は 0。
pub(crate) fn text_parts<'b>(
    doc: &XmlDoc,
    input: &[u8],
    decor: bool,
    budget: &'b Budget<'b>,
) -> Result<MVec<'b, u32>, Error> {
    let nodes = doc.nodes.as_slice();
    let mut parts: MVec<'b, u32> = MVec::with_capacity(budget, nodes.len())?;
    for node in nodes {
        budget.spend(cost::OP_STEP)?;
        let up = parts.get(node.parent as usize).copied().unwrap_or(0);
        let holds = node.kind == KIND_ELEMENT && node.ns == NS_SVG && {
            let local = node.local.of(input);
            local == b"text" || (up != 0 && matches!(local, b"tspan" | b"textPath" | b"a"))
        };
        if node.kind == KIND_TEXT
            && let Some(x) = parts.get_mut(node.parent as usize).filter(|x| **x != 0)
        {
            *x = x.saturating_add(if decor { 3 } else { 1 });
        }
        parts.push(u32::from(holds))?;
    }
    Ok(parts)
}

/// filter の要素と、その子・孫の節（文字の節も：型紙を集める段がなめる）の数と、それらの属性の数と値のバイト数を数える
/// （M4 の単位 C。`node_weights` の積み上げの枠を小さくするため分ける）。
#[inline(never)]
fn filter_counts(
    doc: &XmlDoc,
    input: &[u8],
    styles: &Styles,
    g: &mut Globals,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    let nodes = doc.nodes.as_slice();
    let is_filter = |i: u32| {
        nodes
            .get(i as usize)
            .is_some_and(|x| x.kind == KIND_ELEMENT && x.ns == NS_SVG && x.local.of(input) == b"filter")
    };
    for (i, node) in nodes.iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let grand = nodes.get(node.parent as usize).map_or(NONE, |p| p.parent);
        let fe_self = is_filter(i as u32);
        let fe_child = is_filter(node.parent);
        let fe_grand = is_filter(grand);
        if fe_self {
            g.filters = g.filters.saturating_add(1);
        }
        if fe_child {
            g.fe = g.fe.saturating_add(1);
            if node.kind == KIND_ELEMENT && node.ns == NS_SVG && node.local.of(input) == b"feImage" {
                g.fe_images = g.fe_images.saturating_add(1);
            }
            if node.kind == KIND_ELEMENT
                && node.ns == NS_SVG
                && matches!(node.local.of(input), b"feDiffuseLighting" | b"feSpecularLighting" | b"feDisplacementMap")
            {
                g.lights = g.lights.saturating_add(1);
            }
        }
        if fe_grand {
            g.fe_kids = g.fe_kids.saturating_add(1);
        }
        if fe_self || fe_child || fe_grand {
            g.fe_attrs = g.fe_attrs.saturating_add(node.attrs.len() as u64);
            for a in doc.attrs_of(node) {
                budget.spend(cost::OP_STEP)?;
                g.fe_attr_bytes = g.fe_attr_bytes.saturating_add(a.value.len() as u64);
            }
            let (rows, bytes) = length_rows(styles, NONE, i as u32, budget)?;
            g.fe_attrs = g.fe_attrs.saturating_add(rows);
            g.fe_attr_bytes = g.fe_attr_bytes.saturating_add(bytes);
        }
    }
    Ok(())
}

/// filter の並びの長さ（url と関数の数）の上限（値 `b` バイト。どの項も 5 バイト以上）。
const fn filter_items(b: u64) -> u64 {
    (b / 4).saturating_add(1)
}

/// 値 `b` バイトの filter の宣言の、項の数と CSS の関数の数の欄の数の上限（なめない値）。項はどれも 5 バイト以上（`url()`・
/// `blur()`。値の終わりの閉じない関数は 1 バイト短いが、`+ 1` で足りる）。数の欄は、いちばん多い 21（[`CSS_NUMS_MAX`]）の
/// 関数のうち最も短い sepia() が 7 バイトなので、k 個で 7k − 1 バイト（最後を閉じない）以上：`(b / 7 + 1) × 21` が上限。
const fn filter_bound(b: u64) -> (u64, u64) {
    (filter_items(b), (b / 7).saturating_add(1).saturating_mul(CSS_NUMS_MAX))
}

/// CSS の filter の関数の名前ごとの数の欄の数（`tree::filter::push_css` が積む数。ASCII の大文字小文字を問わない。filter の
/// 関数でない名前（url・色の関数など）は 0。試験が実際の数と照らす）。
pub(crate) fn css_fn_nums(name: &[u8]) -> u64 {
    let is = |n: &[u8]| name.eq_ignore_ascii_case(n);
    if is(b"blur") || is(b"hue-rotate") || is(b"saturate") {
        2
    } else if is(b"drop-shadow") {
        4
    } else if is(b"grayscale")
        || is(b"sepia")
        || is(b"brightness")
        || is(b"contrast")
        || is(b"invert")
        || is(b"opacity")
    {
        CSS_NUMS_MAX
    } else {
        0
    }
}

/// filter の宣言の値 `v` 1 つの、項の数と CSS の関数の数の欄の数の上限（M4 の単位 C の 3 回目のレビュー）。
///
/// 項（url と関数）はどれも名前のすぐあとの `(` を持つ（字句の `(` は escape にできない）ので、`(` の数が項の数の上限。数の
/// 欄は `(` の前の名前が filter の関数ならその数、ほかの名前は 0。escape（`\`）を含む値は名前を読めないので数の欄を、
/// [`FILTER_SCAN_MAX`] より長い値はなめずに両方を、バイト数から抑える（[`filter_bound`]）。
pub(crate) fn filter_shape(v: &[u8], budget: &Budget<'_>) -> Result<(u64, u64), Error> {
    let bound = filter_bound(v.len() as u64);
    if v.len() > FILTER_SCAN_MAX {
        return Ok(bound);
    }
    // 前へのなめと、名前を後ろへなめる分（名前は前の `(` で止まるので、合わせて値の長さの 2 倍まで。バイトを読む手間）
    budget.spend(cost::scan((v.len() as u64).saturating_mul(2)).saturating_add(cost::OP_STEP))?;
    let (mut items, mut nums) = (0u64, 0u64);
    for (k, &c) in v.iter().enumerate() {
        if c != b'(' {
            continue;
        }
        items = items.saturating_add(1);
        // 名前は前の名前の字（ASCII の英数字・`-`・`_`・ASCII でないバイト）の続き（`(` で止まるので、なめるのは値の長さまで）
        let head = v.get(..k).unwrap_or(&[]);
        let from = head
            .iter()
            .rposition(|&x| !(x.is_ascii_alphanumeric() || x == b'-' || x == b'_' || x >= 0x80))
            .map_or(0, |p| p.saturating_add(1));
        nums = nums.saturating_add(css_fn_nums(head.get(from..).unwrap_or(&[])));
    }
    if v.contains(&b'\\') {
        nums = bound.1;
    }
    Ok((items.min(bound.0), nums.min(bound.1)))
}

/// filter の宣言のある要素 1 つの手間（`tree::build::open_filters`：並びを 2 度読み、url ごとに id を引いて型紙の表を 2 分の
/// 探索で引き、CSS の関数ごとにプリミティブを積み、効果を積み、閉じるときに箱と変形を入れる。`b` はその要素の filter の宣言の
/// 値の最大のバイト数、`count` は項と CSS の関数の数の欄の数の上限（[`filter_shape`]）、`filters` は filter の要素の数。要素の辺を
/// なめる分は、たどる段の `filter_links` が払うので要素の重みに入れる。M4 の単位 C）。
#[inline(never)]
fn filter_work(b: u64, count: (u64, u64), ids: u64, filters: u64, times: u64) -> u64 {
    let (items, nums) = count;
    let fx = EFFECT_BYTES.saturating_add(FILTER_DEF_BYTES).saturating_add(PRIM_BYTES).saturating_add(4);
    b.saturating_mul(cost::DECL_BYTE.saturating_mul(times))
        .saturating_add(items.saturating_mul(cost::OP_STEP))
        .saturating_mul(2)
        .saturating_add(cost::ALLOC_STEP.saturating_mul(2))
        // url ごとに escape を解いて id を引く（url の中身のバイトの和は値のバイト数まで：決まった分を url ごとに、バイトに比例する
        // 分を値の全体で。写しの切り上げの分も url ごとに）
        .saturating_add(cost::build_paint(b, true, ids))
        .saturating_add(
            items.saturating_mul(
                cost::build_paint(0, true, ids)
                    .saturating_add(cost::ceil_log2(ids.saturating_add(1)).saturating_add(2))
                    .saturating_add(cost::search(filters))
                    .saturating_add(cost::OP_STEP.saturating_mul(24))
                    .saturating_add(cost::copy(fx)),
            ),
        )
        // CSS の関数の数を積む（関数ごとに 8 回までに分けて写す切り上げの分も）
        .saturating_add(cost::copy(nums.saturating_mul(8)))
        .saturating_add(items.saturating_mul(8))
}

/// 参照される filter の要素を型紙にする手間と確保の山（`tree::filter::gather`：参照の辺をなめて印を付け、文書を 1 度たどって
/// 様式と箱を記録し、filter の要素ごとに属性・子・孫を読み、結果の名前を並べて入力を解く。filter の要素と filter の宣言の
/// ある文書だけ。M4 の単位 C）。
#[inline(never)]
fn gather_weights(g: &Globals) -> (u64, u64) {
    if g.filters == 0 || !g.any_filter {
        return (0, 0);
    }
    let (def, prim, look, fr) = (FILTER_DEF_BYTES, PRIM_BYTES, FILTER_LOOK_BYTES, FILTER_FRAME_BYTES);
    // 型紙の表（filter の要素のもの）の伸ばしは CSS の関数のものと合わせて `close_weights` が数える
    let walk_frame = crate::doc::walk::FRAME_BYTES as u64;
    let ctx = crate::doc::walk::CONTEXT_BYTES as u64;
    let looks = g.filters.saturating_add(g.fe);
    let frames = g.max_depth.saturating_add(1);
    let inputs = g.fe.saturating_mul(2).saturating_add(g.fe_kids);
    // 名前の並べ替えの比べ（段ごとに、比べるバイトは出す名前の長さまで）と、入力ごとの 2 分の探索の比べ
    let passes = cost::ceil_log2(g.fe.saturating_add(1));
    let name_bytes = cost::copy(g.fe_attr_bytes).saturating_add(g.fe.saturating_mul(2));
    let steps = passes.saturating_add(3);
    let work = g
        .edges
        .saturating_mul(cost::OP_STEP)
        .saturating_add(cost::fill(g.nodes))
        // 文書を 1 度たどる（要素ごとの重みの和の内）と、要素ごとの印の積み上げと記録
        .saturating_add(g.all_work)
        .saturating_add(g.nodes.saturating_mul(cost::OP_STEP.saturating_mul(4).saturating_add(cost::copy(fr))))
        .saturating_add(grow_work(frames, walk_frame))
        .saturating_add(grow_work(2, ctx))
        .saturating_add(grow_work(frames, fr))
        .saturating_add(grow_work(looks, look))
        // filter の要素ごと：記録を引き、属性と子をなめ、型紙を積む
        .saturating_add(g.filters.saturating_mul(
            cost::OP_STEP.saturating_mul(16).saturating_add(cost::search(looks)).saturating_add(cost::copy(def)),
        ))
        // 子ごと：記録を引き、決まった欄を置き（24 まで）、既定の値と言葉を置き、子と孫をなめ（光源・転送の関数の既定）、
        // プリミティブと入力と名前を積む
        .saturating_add(
            g.fe.saturating_mul(
                cost::OP_STEP
                    .saturating_mul(64)
                    .saturating_add(cost::search(looks))
                    .saturating_add(cost::fill(24 * 8))
                    .saturating_add(cost::copy(prim.saturating_add(24 * 8).saturating_add(8))),
            ),
        )
        .saturating_add(g.fe_kids.saturating_mul(cost::OP_STEP.saturating_mul(4)))
        // 属性ごとに名前を比べ、値を読み（数と長さ。並びの数を積む）
        .saturating_add(g.fe_attrs.saturating_mul(cost::OP_STEP.saturating_mul(4)))
        .saturating_add(g.fe_attr_bytes.saturating_mul(
            cost::DECL_BYTE.saturating_mul(g.times).saturating_add(cost::OP_STEP).saturating_add(cost::copy(8)),
        ))
        // 結果の名前を並べ、入力を解く
        .saturating_add(cost::stable_sort(g.fe, 8))
        .saturating_add(passes.saturating_mul(name_bytes))
        .saturating_add(inputs.saturating_mul(cost::OP_STEP.saturating_mul(3).saturating_add(cost::copy(4))))
        .saturating_add(steps.saturating_mul(cost::copy(g.fe_attr_bytes).saturating_add(inputs)))
        .saturating_add(grow_work(g.fe, 8))
        .saturating_add(grow_work(inputs, 4))
        // feImage の参照先のうち描くもの（要素ごとに印を見て、描くものを積む。M4 の単位 C2）
        .saturating_add(g.nodes.saturating_mul(cost::OP_STEP))
        .saturating_add(grow_work(g.fe_images, 4))
        // feImage ごとに読んだ画像の表を引く（表は画像の要素と filter の直下の feImage の数まで。M4 の単位 C3）
        .saturating_add(g.fe_images.saturating_mul(cost::search(g.images.saturating_add(g.fe_images))))
        .saturating_add(cost::ALLOC_STEP.saturating_mul(16));
    let peak = g
        .nodes
        .saturating_add(grow_bytes(g.fe_images, 4))
        .saturating_add(grow_bytes(frames, walk_frame))
        .saturating_add(grow_bytes(2, ctx))
        .saturating_add(grow_bytes(frames, fr))
        .saturating_add(grow_bytes(looks, look))
        .saturating_add(grow_bytes(g.fe, 8))
        .saturating_add(cost::stable_sort_bytes(g.fe, 8))
        .saturating_add(grow_bytes(inputs, 4));
    (work, peak)
}

/// filter の要素の型紙の数の置き場の上限（子ごとに決まった欄 24 まで、並びの数は値の 2 バイトに 1 つ ＋ 属性ごとに 1 つ。
/// M4 の単位 C）。
const fn filter_nums(g: &Globals) -> u64 {
    g.fe.saturating_mul(24).saturating_add(g.fe_attr_bytes / 2).saturating_add(g.fe_attrs)
}

/// グラデーションと pattern の長さの数学の関数の手間：関数のある属性の場所をもう 1 度引き、塗りの鎖を先に解いて、鎖の頭ごとに 6 つ
/// までの長さを計算する（`tree::paint` の `solve_lens`）。
fn server_math(g: &Globals, servers: u64, pendings: u64) -> u64 {
    if g.times <= 1 {
        return 0;
    }
    let one = g.max_server_attr.saturating_mul(cost::DECL_BYTE.saturating_mul(g.times));
    servers
        .saturating_mul(one.saturating_add(cost::OP_STEP.saturating_mul(4)).saturating_mul(6))
        .saturating_add(g.grad_attrs.saturating_mul(cost::OP_STEP.saturating_mul(6)))
        .saturating_add(
            pendings.saturating_mul(
                cost::OP_STEP
                    .saturating_mul(4)
                    .saturating_add(cost::search(g.gradients))
                    .saturating_add(cost::search(g.patterns)),
            ),
        )
}

/// CSS の基本の形の clip-path の要素 1 つの手間（値を 2 度読み、パスを書き、外接矩形を求め、節・効果・形の表に積む。`b` は値の
/// バイト数の最大。積み上げの枠を小さくするため分ける。ADR-130）。
#[inline(never)]
fn shaped_work(b: u64, times: u64) -> u64 {
    let sv = shape_verbs(b);
    // 数学の関数は、形を読むとき・点の長さを確かめるとき・参照の箱が決まって読み直すときの、どれでも計算し直す（位置の長さは 1 度に
    // 2 回まで）
    let math = if times > 1 { b.saturating_mul(cost::BUILD_BYTE.saturating_mul(times).saturating_mul(6)) } else { 0 };
    cost::OP_STEP
        .saturating_mul(b.saturating_add(16))
        .saturating_mul(4)
        .saturating_add(math)
        .saturating_add(sv.saturating_mul(cost::OP_STEP.saturating_add(cost::BOUNDS_SEGMENT)))
        .saturating_add(cost::copy(sv.saturating_add(shape_coords(b).saturating_mul(8))))
        .saturating_add(cost::copy(PATH_NODE_BYTES.saturating_add(EFFECT_BYTES).saturating_add(SHAPE_REC_BYTES)))
        .saturating_add(cost::OP_STEP.saturating_mul(16))
}

/// 画像の要素 1 つを木にする手間（`n` は節の数：読んだ画像を引く 2 分の探索の上限。積み上げの枠を小さくするため分ける。C7）。
#[inline(never)]
fn image_visit_work(n: u64, probes: u64, attr_bytes: u64, specs: u64, node_push: u64) -> u64 {
    cost::OP_STEP
        .saturating_mul(48)
        .saturating_add(cost::search(n))
        // 属性を名前で引き（preserveAspectRatio・width・height）、値を長さとして読み、要素の宣言をなめる
        .saturating_add(probes.saturating_mul(4))
        .saturating_add(attr_bytes.saturating_mul(cost::DECL_BYTE))
        .saturating_add(specs.saturating_mul(cost::OP_STEP.saturating_mul(2)))
        .saturating_add(cost::SHAPE_WRITE)
        .saturating_add(cost::SHAPE_VERBS.saturating_mul(cost::BOUNDS_SEGMENT).saturating_mul(2))
        .saturating_add(cost::copy(IMG_PAINT_BYTES))
        .saturating_add(node_push)
}

/// `transform-box` の宣言 `s` が stroke-box・border-box になりうるか（fill-box・content-box・view-box でない値か全体の言葉。C6 の
/// 2 回目のレビュー）。
#[inline(never)]
fn stroke_box_possible(
    bufs: &crate::style::computed::Bufs<'_>,
    s: &Specified,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    if s.wide != WIDE_NONE {
        return Ok(true);
    }
    let budget = budget_ref(budget);
    let mut v = crate::values::Values::new(bufs.of(s.src), s.value, budget);
    let plain =
        (v.eat_ident(b"fill-box")? || v.eat_ident(b"content-box")? || v.eat_ident(b"view-box")?) && v.at_end()?;
    Ok(!plain)
}

/// 借りの長さを揃える（`Values` は `&'b Budget<'b>` を受ける）。
fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// 節 `i` の指定の値を、文書と、節を含む影の木（`sweep` が `i` にいる）のすべての文脈について並べる（文脈ごとに払う）。
fn contexts<'s>(
    styles: &'s Styles,
    sweep: &'s Sweep<'_>,
    i: u32,
    budget: &'s Budget<'_>,
) -> impl Iterator<Item = Result<&'s Specified, Error>> + 's {
    let copies = sweep.active().iter().flat_map(move |&r| {
        let paid = styles.shadow.pay_context(budget);
        paid.err().map(Err).into_iter().chain(styles.of_in(r, i).iter().map(Ok))
    });
    styles.of(i).iter().map(Ok).chain(copies)
}

/// 根から展開したあとの和（`refs::count_instances` の根の数え）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Expanded {
    pub(crate) instances: u64,
    pub(crate) work: u64,
    /// 図形の節の数の上限（塗る要素の数）と、節ごとに書く図形の数
    pub(crate) shapes: u64,
    pub(crate) basic: u64,
    /// 平らにする段が足す節の写しのうち、`shapes` に入らないもの（pattern と marker の型紙ごとの中身の 1 組と、型紙の中の描かない
    /// 節の、型紙そのものの分。木の節の置き場だけに効く。ADR-247 (3)）
    pub(crate) copies: u64,
    /// たどる段の積み上げの深さの上限（use の中身は use の段と参照先の段で 2 つ深くなる）
    pub(crate) depth: u64,
    /// 群になりうる要素の数（木の群の表の上限。ADR-117）
    pub(crate) groups: u64,
    /// CSS の基本の形の clip-path になりうる要素の数（clip の節と形の表の上限。ADR-130）
    pub(crate) clip_shapes: u64,
    /// filter の並びの項の数の上限の、展開したあとの要素ごとの和（filter の効果と CSS の関数の型紙・プリミティブ・入力の上限。
    /// M4 の単位 C）
    pub(crate) filtered: u64,
    /// CSS の関数のプリミティブの数の欄の数の上限の、展開したあとの要素ごとの和（数の置き場の上限。3 回目のレビュー）
    pub(crate) filter_nums: u64,
    /// feImage の要素の数の、展開したあとの和（filter の使いごとの feImage の層の数の上限。M4 の単位 E1c）
    pub(crate) image_layers: u64,
}

/// 置き場を伸ばす手間の上限（`n` 個まで 1 つずつ足す。伸ばすたびの確保と写し）。
pub(crate) const fn grow_work(n: u64, size: u64) -> u64 {
    let steps = cost::ceil_log2(n.saturating_add(1)).saturating_add(1);
    n.saturating_mul(cost::OP_STEP.saturating_add(cost::copy(size)))
        .saturating_add(steps.saturating_mul(cost::ALLOC_STEP))
        .saturating_add(cost::copy(n.saturating_mul(size)).saturating_mul(2))
}

/// 平らにする段の入れ子の marker の鎖の深さを求める積み上げの 1 段（`tree::flat::ChainStep`）の大きさ。
pub(crate) const CHAIN_STEP_BYTES: u64 = 16;

/// 入れ子の marker の文脈の辺（`tree::build::CtxEdge`）の大きさ。
pub(crate) const CTX_EDGE_BYTES: u64 = 12;

/// 1 つずつ足して `n` 個まで伸ばす置き場の確保の山（倍々で伸ばすので、伸ばす途中は古い領域と新しい領域が生きる）。
pub(crate) const fn grow_bytes(n: u64, size: u64) -> u64 {
    n.saturating_add(4).saturating_mul(size).saturating_mul(3)
}

/// 見積もりを閉じる（`report` は文書の報告の量。木の報告はその写し）。
pub(crate) fn close_weights(g: &Globals, e: &Expanded, report_bytes: u64) -> BuildWeights {
    let node_size = PATH_NODE_BYTES;
    let frame = crate::doc::walk::FRAME_BYTES as u64;
    let ctx = crate::doc::walk::CONTEXT_BYTES as u64;
    // CSS の基本の形の clip の節は要素ごとに 1 つと、平らにする段の写し（ADR-130）
    let clip_shapes = e.clip_shapes;
    // marker の要素ごとの箱の切り取りの節（C5）と、中身の節のない filter の群の描かない節（filter の宣言のある要素ごとに 1 つ
    // まで。M4 の単位 D2）
    let shapes =
        e.shapes.saturating_add(clip_shapes.saturating_mul(2)).saturating_add(g.markers).saturating_add(e.filtered);
    let verbs = g
        .decl_verbs
        .saturating_add(e.basic.saturating_mul(cost::SHAPE_VERBS))
        .saturating_add(clip_shapes.saturating_mul(shape_verbs(g.max_clip_shape)))
        .saturating_add(g.markers.saturating_mul(cost::SHAPE_VERBS));
    let coords = g
        .decl_coords
        .saturating_add(e.basic.saturating_mul(cost::SHAPE_COORDS))
        .saturating_add(clip_shapes.saturating_mul(shape_coords(g.max_clip_shape)))
        .saturating_add(g.markers.saturating_mul(cost::SHAPE_COORDS));
    // 数学の関数のある破線は、線を描く節ごとに計算して並べる（値は 2 バイトに 1 つまで）
    let solved_dashes = if g.max_math_dash == 0 { 0 } else { shapes };
    let dashes = g.dashes.saturating_add(solved_dashes.saturating_mul((g.max_math_dash / 2).saturating_add(1)));
    let length_size = size_of::<crate::values::Length>() as u64;
    // marker の要素の群（不透明度・clip-path・mask）と、節に付けた marker の記録（節ごとに 1 つまで。C5）
    let groups = e.groups.saturating_add(g.markers);
    let marked = if g.markers == 0 { 0 } else { shapes };
    let effects = groups.saturating_mul(2);
    // filter（M4 の単位 C）：filter の宣言のある要素ごとにその並びの長さまでの効果と、CSS の関数の型紙・プリミティブ（関数ごとに
    // 1 つ。展開したあとの和）。参照される filter の要素の型紙（要素・子・孫から）
    let filter_fx = e.filtered;
    // 中身の見える矩形の効果（照明のある文書だけ。filter の並びごとに 2 つ。M4 の単位 E2d）
    let lit_fx = if g.lights > 0 { filter_fx.saturating_mul(2) } else { 0 };
    let all_effects = effects.saturating_add(filter_fx).saturating_add(lit_fx);
    let gathered = g.filters > 0 && g.any_filter;
    let (gather_work, gather_peak) = gather_weights(g);
    let f_defs = filter_fx.saturating_add(if gathered { g.filters } else { 0 });
    let f_prims = filter_fx.saturating_add(if gathered { g.fe } else { 0 });
    let f_inputs =
        filter_fx.saturating_add(if gathered { g.fe.saturating_mul(2).saturating_add(g.fe_kids) } else { 0 });
    let f_nums = e.filter_nums.saturating_add(if gathered { filter_nums(g) } else { 0 });
    let (def_size, prim_size) = (FILTER_DEF_BYTES, PRIM_BYTES);
    let f_bytes = f_defs
        .saturating_mul(def_size)
        .saturating_add(f_prims.saturating_mul(prim_size))
        .saturating_add(f_inputs.saturating_mul(4))
        .saturating_add(f_nums.saturating_mul(8));
    // 型紙：clipPath・mask・pattern・marker の要素と、feImage の参照先（feImage の要素ごとに 1 つまで。M4 の単位 C2）
    let templates = g.content_roots.saturating_add(g.fe_images);
    // グラデーションの塗り（C3）：解く塗りは節ごとに塗りと線の 2 つまで（グラデーションのない文書は 0）。木に塗りと stop を持つ
    let servers = g.gradients.saturating_add(g.patterns);
    let pendings = if servers == 0 { 0 } else { shapes.saturating_mul(2) };
    let grad_out = pendings.saturating_mul(PAINT_REC_BYTES).saturating_add(g.stops.saturating_mul(STOP_REC_BYTES));
    // 画像の節の塗り（C7）：画像の要素のある文書は節ごとに 1 つまで（塗りの表と、木の終わりまでの待ちの並び）
    let img_paints = if g.images == 0 { 0 } else { shapes };
    // 表示の並び：節ごとに塗るか clip の子の 3 つ、群ごとに積む・下ろす、効果ごとに始めと終わり（ADR-123）。marker の型紙の
    // 箱の切り取りの 4 つ（C5）。節の marker と、間に描く marker で分ける塗りは節ごとの 3 つの内
    // filter の効果ごとに層を積む・下ろすの 2 つと、使い 1 つまで（上限。M4 の単位 D2）：E1d からは、層は連鎖ごと（続く区間は
    // 同じ層）なので積む・下ろすは効果の数以下、使いは生きた効果ごとに 1 つ（ADR-210 (5)(a)）。filter の使いごとの feImage の
    // 層の始めと終わりの 2 つ（M4 の単位 E1c）
    let image_layers = e.image_layers;
    let ops = shapes
        .saturating_mul(3)
        .saturating_add(groups.saturating_mul(2))
        .saturating_add(effects.saturating_mul(2))
        .saturating_add(g.markers.saturating_mul(4))
        .saturating_add(filter_fx.saturating_mul(2))
        .saturating_add(image_layers.saturating_mul(2));
    let fuses = filter_fx;
    // 木の節の置き場の上限：図形の節と、平らにする段が足す写しの残り
    let tree_nodes = shapes.saturating_add(e.copies);
    let out_bytes = tree_nodes
        .saturating_mul(node_size)
        .saturating_add(groups.saturating_mul(GROUP_BYTES))
        .saturating_add(all_effects.saturating_mul(EFFECT_BYTES))
        .saturating_add(templates.saturating_mul(TEMPLATE_BYTES))
        .saturating_add(f_bytes)
        .saturating_add(ops.saturating_mul(OP_BYTES))
        .saturating_add(fuses.saturating_mul(FUSE_BYTES))
        .saturating_add(effects.saturating_mul(MASK_BYTES))
        .saturating_add(clip_shapes.saturating_mul(SHAPE_REC_BYTES))
        .saturating_add(grad_out)
        .saturating_add(img_paints.saturating_mul(PAINT_REC_BYTES))
        .saturating_add(g.markers.saturating_mul(MARKER_REC_BYTES))
        .saturating_add(marked.saturating_mul(MARKER_USE_BYTES))
        .saturating_add(verbs)
        .saturating_add(coords.saturating_mul(8))
        .saturating_add(dashes.saturating_mul(length_size));
    // たどる段の積み上げ：型紙の根の文書の深さと、その中身の展開の深さの和まで（use の文脈の積み上げはその内。ADR-124）
    // feImage の参照先をもう 1 度見る段は、参照先の祖先ごとに 1 つまで積み上げに残る（M4 の単位 C2）
    let image_frames = if g.fe_images > 0 { g.max_depth } else { 0 };
    let frames = e.depth.saturating_add(g.max_depth).saturating_add(image_frames).saturating_add(1);
    // 平らにする段の仕事の積み上げ（入れ子の段・型紙の入れ子ごとに 8 つまで：節の並びの続き・層を下ろす・mask・clip・filter
    // の層を下ろす続き・feImage の層の続き・その終わりの印と、中身の節の並び。M4 の単位 E1c）
    let tasks = frames.saturating_add(templates).saturating_mul(8);
    // 平らにする段の鎖の持ち主の数（描く木と型紙。ADR-211）
    let owners = templates.saturating_add(1);
    // 開いた要素の積み上げ：段ごとに 1 つと、表示の領域の切り取りの群（群の内）と、marker の型紙の根の上の marker の群（型紙の内）
    // （C6 の 2 回目のレビュー）
    let opens = frames.saturating_add(groups).saturating_add(templates);
    // 照明の中身の箱の、まだ写していないまとまり：集める要素ごとに 1 つまで。混ぜ方のある文書では、層になるかが閉じるまで分からない
    // 群が、中の図形と閉じた層の分を溜める（M4 の単位 E2d）
    let lit_runs = opens.saturating_add(if g.any_blend { shapes.saturating_add(groups) } else { 0 });
    let ctxs = e.depth.saturating_add(1);
    let key_size = KEY_BYTES;
    let slot_size = SLOT_BYTES;
    let keys = g.keys;
    // 集めて並べるのは重なりを除く前の鍵（規則の並びの宣言は当たる要素ごと）
    let raw = keys.saturating_sub(g.sheet_keys_kept).saturating_add(g.sheet_keys_raw);
    let work = e
        .work
        .saturating_add(g.decl_work)
        // 鍵を集める・並べる・重なりを除く
        .saturating_add(g.nodes.saturating_add(g.specs).saturating_add(g.poly_attrs).saturating_mul(cost::OP_STEP))
        .saturating_add(raw.saturating_mul(cost::OP_STEP.saturating_add(cost::copy(key_size))))
        .saturating_add(cost::stable_sort(raw, key_size))
        .saturating_add(raw.saturating_mul(cost::OP_STEP))
        .saturating_add(cost::fill(keys.saturating_mul(slot_size)))
        // 積み上げにある数の表・たどる段と use の文脈の積み上げ・一時の置き場
        .saturating_add(cost::fill(g.nodes.saturating_mul(4)))
        .saturating_add(grow_work(frames, frame))
        .saturating_add(grow_work(opens, OPEN_BYTES))
        .saturating_add(grow_work(ctxs, ctx))
        .saturating_add(grow_work(g.max_css_d, 1))
        .saturating_add(grow_work(g.max_points, 16))
        // 描かない入れ物の中を型紙への道に沿ってたどる分（道の入れ物の子を 1 度ずつ見る：文書の要素ごとの重みの和の内）と、
        // 効果の参照先を型紙に引く（ADR-123）。群は 2 度なめる（表示の領域の切り取りを外すかと、引けない効果。ADR-170 (3)）
        .saturating_add(g.all_work)
        .saturating_add(all_effects.saturating_mul(cost::search(templates)))
        // filter の型紙を集め、型紙の表と効果の表を伸ばす（効果の表は clip・mask の分だけを前もって確保する。M4 の単位 C）
        .saturating_add(gather_work)
        .saturating_add(grow_work(f_defs, def_size))
        .saturating_add(grow_work(f_prims, prim_size))
        .saturating_add(grow_work(f_inputs, 4))
        .saturating_add(grow_work(f_nums, 8))
        .saturating_add(if filter_fx == 0 { 0 } else { grow_work(all_effects, EFFECT_BYTES) })
        .saturating_add(groups.saturating_mul(2).saturating_add(templates).saturating_mul(cost::OP_STEP))
        // 表示の並びに平らにする：節と群をなめ、並びを書き、型紙の写しの節を足し、仕事と開いた群を積む（ADR-123）
        .saturating_add(shapes.saturating_add(groups).saturating_mul(cost::OP_STEP.saturating_mul(4)))
        .saturating_add(ops.saturating_mul(cost::OP_STEP.saturating_mul(3).saturating_add(cost::copy(OP_BYTES))))
        .saturating_add(shapes.saturating_mul(cost::OP_STEP.saturating_add(cost::copy(node_size))))
        .saturating_add(effects.saturating_mul(cost::search(groups).saturating_add(cost::OP_STEP.saturating_mul(8))))
        // filter の並びの歩き（上限。効果ごとに 4 歩まで：層を積む歩きと下ろす歩きが 1 歩ずつ、使いを後ろからなめる 1 歩、畳みの
        // 確かめと下ろす仕事の取り出しで 1 歩。下ろす仕事は群ごとに 1 つ。M4 の単位 E1d。ADR-210 (5)(a)）と、使いごとの
        // feImage の層（続きと終わりの印と中身の並びを積む。群の表を引く分は、節の並びを鎖の頭から始めるようにしてからは
        // 払わない：上限に残す。M4 の単位 E1c・ADR-211）
        .saturating_add(filter_fx.saturating_mul(cost::OP_STEP.saturating_mul(4)))
        .saturating_add(
            image_layers.saturating_mul(cost::search(groups).saturating_add(cost::OP_STEP.saturating_mul(8))),
        )
        .saturating_add(grow_work(tasks, TASK_BYTES))
        .saturating_add(grow_work(frames, 4))
        // 持ち主ごとの節と群の鎖（平らにする段が節と群を後ろから 1 度ずつなめて作る：節ごとの次の節、群ごとの次の群と群の
        // 始まり以後の最初の節、持ち主ごとの節と群の頭。5 つの表を取って埋める。節の並びはこの鎖でたどるので、参照ごとの
        // 手間は持ち主の同じ節と群の数だけ：上の節・群・表示の並び・効果ごとの手間の内。ADR-211）
        .saturating_add(shapes.saturating_add(groups).saturating_mul(cost::OP_STEP))
        .saturating_add(cost::fill(shapes.saturating_mul(LINK_BYTES)))
        .saturating_add(cost::fill(groups.saturating_mul(LINK_BYTES)).saturating_mul(2))
        .saturating_add(cost::fill(owners.saturating_mul(LINK_BYTES)).saturating_mul(2))
        .saturating_add(cost::ALLOC_STEP.saturating_add(cost::OP_STEP).saturating_mul(5))
        .saturating_add(cost::fill(templates.saturating_mul(4)))
        // clip の型紙ごとの型：型紙ごとに 4 つの手順と、鎖の一時の置き場（ADR-125）
        .saturating_add(templates.saturating_mul(cost::OP_STEP.saturating_mul(4).saturating_add(cost::copy(4))))
        .saturating_add(cost::fill(templates))
        .saturating_add(grow_work(templates, 4))
        // グラデーション（C3）：要素と stop の属性を名前で引いて読み（12 の名前まで）、表に積み、stop を並べて畳み、塗りを鎖で
        // 解く（鎖の覚えはグラデーションごとに 1 度。平均の色は stop を持つグラデーションごとに 1 度）
        .saturating_add(g.grad_attrs.saturating_mul(cost::OP_STEP.saturating_mul(12)))
        .saturating_add(g.grad_attr_bytes.saturating_mul(cost::DECL_BYTE.saturating_mul(g.times)))
        .saturating_add(if servers == 0 { 0 } else { g.specs.saturating_mul(cost::OP_STEP) })
        .saturating_add(
            g.gradients.saturating_mul(
                cost::OP_STEP
                    .saturating_mul(24)
                    .saturating_add(cost::copy(GRAD_REC_BYTES))
                    .saturating_add(cost::search(g.gradients)),
            ),
        )
        .saturating_add(
            g.stops.saturating_mul(
                cost::OP_STEP
                    .saturating_mul(12)
                    .saturating_add(cost::copy(GSTOP_BYTES.saturating_add(STOP_REC_BYTES)))
                    .saturating_add(cost::search(g.gradients))
                    // 退化の平均の色（stop を持つグラデーションごとに 1 度）
                    .saturating_add(cost::OP_STEP.saturating_mul(2)),
            ),
        )
        .saturating_add(cost::stable_sort(g.stops, GSTOP_BYTES))
        .saturating_add(
            pendings.saturating_mul(
                cost::OP_STEP
                    .saturating_mul(16)
                    .saturating_add(cost::search(g.gradients))
                    .saturating_add(cost::copy(PENDING_BYTES.saturating_add(PAINT_REC_BYTES))),
            ),
        )
        .saturating_add(
            g.gradients.saturating_mul(
                cost::OP_STEP
                    .saturating_mul(8)
                    .saturating_add(cost::search(g.gradients))
                    .saturating_add(cost::copy(RESOLVED_BYTES)),
            ),
        )
        .saturating_add(cost::fill(g.gradients.saturating_mul(RESOLVED_BYTES)))
        .saturating_add(grow_work(g.gradients, 4))
        .saturating_add(server_math(g, servers, pendings))
        .saturating_add(
            solved_dashes.saturating_mul(
                g.max_math_dash
                    .saturating_mul(cost::DECL_BYTE.saturating_mul(g.times))
                    .saturating_add(cost::OP_STEP.saturating_mul(2)),
            ),
        )
        // pattern（C4）：要素を表に積み（属性を名前で引いて読み、子をなめる）、鎖を覚えつきで解く
        .saturating_add(
            g.patterns.saturating_mul(
                cost::OP_STEP
                    .saturating_mul(40)
                    .saturating_add(cost::copy(PAT_REC_BYTES.saturating_add(PAT_RESOLVED_BYTES)))
                    .saturating_add(cost::search(g.patterns).saturating_mul(2)),
            ),
        )
        .saturating_add(cost::fill(g.patterns.saturating_mul(PAT_RESOLVED_BYTES)))
        // 要素の子があるかを見る（節はどれもただ 1 つの親の子なので、なめる子は節の数まで）
        .saturating_add(if g.patterns > 0 { g.nodes.saturating_mul(cost::OP_STEP) } else { 0 })
        .saturating_add(pendings.saturating_mul(cost::search(g.patterns)))
        .saturating_add(grow_work(g.patterns, 4))
        .saturating_add(grow_work(pendings, PENDING_BYTES))
        // 描く木と使われる pattern・marker の型紙の並びを 1 度ずつなめて、使われたら断る印を見る（型紙の印と積み上げ。
        // marker は付けた記録を引いて文脈の塗りを見る。ADR-150・C5）
        .saturating_add(ops.saturating_mul(cost::OP_STEP.saturating_mul(2)))
        .saturating_add(marked.saturating_mul(cost::OP_STEP.saturating_mul(12)))
        // 付けた marker の参照先を marker の番号に引く（C5）
        .saturating_add(marked.saturating_mul(cost::search(g.markers).saturating_add(cost::OP_STEP).saturating_mul(3)))
        .saturating_add(grow_work(marked, MARKER_USE_BYTES))
        .saturating_add(templates.saturating_mul(cost::OP_STEP.saturating_mul(4)))
        .saturating_add(cost::fill(templates.saturating_mul(5)))
        .saturating_add(cost::ALLOC_STEP.saturating_mul(2))
        // 入れ子の marker の鎖に沿った層の深さ（型紙の並びを 1 度ずつなめ、OP_MARKER ごとに 3 つの marker を引く。型紙ごとの
        // 状態と深さ・積み上げ。入れ子の marker の単位）
        .saturating_add(if g.markers > 0 {
            ops.saturating_mul(cost::OP_STEP.saturating_mul(3))
                .saturating_add(marked.saturating_mul(cost::OP_STEP.saturating_mul(8)))
                .saturating_add(templates.saturating_mul(cost::OP_STEP.saturating_mul(8)))
                .saturating_add(cost::fill(templates.saturating_mul(5)))
                .saturating_add(cost::ALLOC_STEP.saturating_mul(3))
                .saturating_add(grow_work(templates, CHAIN_STEP_BYTES))
                // 使われたら断る前に、型紙ごとの使う文脈の側を中の marker から外へ伝える（辺は OP_MARKER ごとに 3 つまで、中の
                // 型紙ごとに数えて置く。型紙は 3 度まで積み直し、辺は 1 つの中の型紙につき 3 度までなめる。入れ子の marker の
                // 1 回目・2 回目のレビュー）
                .saturating_add(templates.saturating_mul(
                    cost::OP_STEP.saturating_mul(8).saturating_add(cost::copy(9)).saturating_add(cost::fill(4)),
                ))
                .saturating_add(ops.saturating_mul(cost::OP_STEP))
                .saturating_add(marked.saturating_mul(3).saturating_mul(
                    cost::OP_STEP.saturating_mul(7).saturating_add(cost::copy(CTX_EDGE_BYTES).saturating_mul(3)),
                ))
                .saturating_add(grow_work(marked.saturating_mul(3), CTX_EDGE_BYTES))
                .saturating_add(cost::fill(marked.saturating_mul(3).saturating_mul(CTX_EDGE_BYTES)))
                .saturating_add(grow_work(templates.saturating_mul(3), 4))
                .saturating_add(cost::ALLOC_STEP.saturating_mul(6))
        } else {
            0
        })
        // 画像の節の塗りを待ちの並びに積み、木の終わりに塗りの表へ写す（C7）
        .saturating_add(img_paints.saturating_mul(
            cost::OP_STEP.saturating_mul(3).saturating_add(cost::copy(IMG_PAINT_BYTES.saturating_add(PAINT_REC_BYTES))),
        ))
        .saturating_add(if img_paints == 0 { 0 } else { grow_work(img_paints, IMG_PAINT_BYTES) })
        // feImage の参照先（M4 の単位 C2）：文書の位置で印を引いて、もう 1 度見る段を積み（計算した値の写し）、型紙の場所を
        // 取って中身を始める（参照先の表を 3 度引く）。プリミティブに型紙を引き、型紙の表をなめる
        .saturating_add(
            g.fe_images.saturating_mul(
                cost::OP_STEP
                    .saturating_mul(4)
                    .saturating_add(
                        cost::copy(frame)
                            .saturating_add(cost::copy(TEMPLATE_BYTES).saturating_add(cost::copy(OPEN_BYTES))),
                    )
                    .saturating_add(cost::search(g.fe_images).saturating_mul(3)),
            ),
        )
        .saturating_add(if g.fe_images == 0 {
            0
        } else {
            cost::fill(g.fe_images.saturating_mul(4))
                .saturating_add(f_prims.saturating_mul(cost::OP_STEP.saturating_add(cost::search(g.fe_images))))
                // 型紙ごとに、要素を指す feImage をつなぐ（型紙とプリミティブを 1 度ずつなめる。M4 の単位 E1c）
                .saturating_add(f_defs.saturating_add(f_prims).saturating_mul(cost::OP_STEP))
                // 参照先への道のまだ描かない種類を型紙に付ける（1 回目のレビュー）
                .saturating_add(templates.saturating_mul(cost::OP_STEP))
        })
        // 照明の中身の箱：宣言ごとの箱の表を埋め、宣言をもう 1 度読む（M4 の単位 E2d）
        .saturating_add(if g.lights > 0 {
            g.lit_work
                .saturating_add(cost::fill(keys.saturating_mul(LIT_DECL_BYTES)))
                .saturating_add(cost::ALLOC_STEP.saturating_add(cost::OP_STEP))
                .saturating_add(grow_work(opens, LIT_BOX_BYTES))
                .saturating_add(grow_work(lit_runs, LIT_RUN_BYTES))
                .saturating_add(grow_work(g.lit_verbs, 1))
                .saturating_add(grow_work(g.lit_coords, 8))
        } else {
            0
        })
        // 置き場を詰めて写す
        .saturating_add(cost::copy(out_bytes))
        .saturating_add(cost::ALLOC_STEP.saturating_mul(32))
        .saturating_add(cost::copy(report_bytes));
    let peak = raw
        .saturating_mul(key_size)
        .saturating_add(cost::stable_sort_bytes(raw, key_size))
        .saturating_add(keys.saturating_mul(slot_size))
        .saturating_add(g.nodes.saturating_mul(4))
        .saturating_add(grow_bytes(frames, frame))
        .saturating_add(grow_bytes(opens, OPEN_BYTES))
        .saturating_add(grow_bytes(tasks, TASK_BYTES))
        .saturating_add(grow_bytes(frames, 4))
        // 持ち主ごとの節と群の鎖（節ごとに 1 つ、群ごとに 2 つ、持ち主ごとに 2 つ。ADR-211）
        .saturating_add(
            shapes
                .saturating_add(groups.saturating_mul(2))
                .saturating_add(owners.saturating_mul(2))
                .saturating_mul(LINK_BYTES),
        )
        .saturating_add(templates.saturating_mul(5))
        .saturating_add(grow_bytes(templates, 4))
        // feImage の参照先の表とその型紙の番号（M4 の単位 C2）
        .saturating_add(g.fe_images.saturating_mul(8))
        .saturating_add(grow_bytes(ctxs, ctx))
        .saturating_add(grow_bytes(g.max_css_d, 1))
        .saturating_add(grow_bytes(g.max_points, 16))
        .saturating_add(grow_bytes(g.max_paint.saturating_mul(2), 1))
        .saturating_add(grow_bytes(g.max_effect.saturating_mul(2), 1))
        .saturating_add(grow_bytes(g.max_clip_shape.saturating_mul(2), 1))
        .saturating_add(out_bytes.saturating_mul(2))
        // filter の型紙を集める一時の置き場・型紙の表と効果の表の伸ばし・url の escape を解いた写し（M4 の単位 C）
        .saturating_add(gather_peak)
        // 数学の関数の入れ子の積み上げ（値を読む間だけ。1 度に 1 つ）
        .saturating_add(if g.times > 1 { grow_bytes(MATH_DEPTH as u64, MATH_FRAME_BYTES) } else { 0 })
        .saturating_add(if f_bytes == 0 {
            0
        } else {
            grow_bytes(f_defs, def_size)
                .saturating_add(grow_bytes(f_prims, prim_size))
                .saturating_add(grow_bytes(f_inputs, 4))
                .saturating_add(grow_bytes(f_nums, 8))
        })
        .saturating_add(if filter_fx == 0 { 0 } else { grow_bytes(all_effects, EFFECT_BYTES) })
        .saturating_add(if g.any_filter { grow_bytes(g.max_filter.saturating_mul(2), 1) } else { 0 })
        // 照明の中身の箱の積み上げ・宣言ごとの箱・パスを読む一時の置き場（M4 の単位 E2d）
        .saturating_add(if g.lights > 0 {
            grow_bytes(opens, LIT_BOX_BYTES)
                .saturating_add(grow_bytes(lit_runs, LIT_RUN_BYTES))
                .saturating_add(keys.saturating_mul(LIT_DECL_BYTES))
                .saturating_add(grow_bytes(g.lit_verbs, 1))
                .saturating_add(grow_bytes(g.lit_coords, 8))
        } else {
            0
        })
        // グラデーションの一時の表（C3）
        .saturating_add(g.gradients.saturating_mul(GRAD_REC_BYTES.saturating_add(RESOLVED_BYTES)))
        .saturating_add(g.stops.saturating_mul(GSTOP_BYTES))
        .saturating_add(cost::stable_sort_bytes(g.stops, GSTOP_BYTES))
        .saturating_add(grow_bytes(pendings, PENDING_BYTES))
        .saturating_add(if img_paints == 0 { 0 } else { grow_bytes(img_paints, IMG_PAINT_BYTES) })
        .saturating_add(grow_bytes(g.gradients, 4))
        .saturating_add(g.patterns.saturating_mul(PAT_REC_BYTES.saturating_add(PAT_RESOLVED_BYTES)))
        .saturating_add(grow_bytes(g.patterns, 4))
        .saturating_add(templates.saturating_mul(5))
        .saturating_add(grow_bytes(marked, MARKER_USE_BYTES))
        .saturating_add(grow_bytes(g.max_marker.saturating_mul(2), 1))
        // 入れ子の marker の鎖の深さ（型紙ごとの状態と深さ・積み上げ）
        .saturating_add(if g.markers > 0 {
            templates
                .saturating_mul(6)
                .saturating_add(grow_bytes(templates, CHAIN_STEP_BYTES))
                .saturating_add(grow_bytes(marked.saturating_mul(3), CTX_EDGE_BYTES))
                .saturating_add(marked.saturating_mul(3).saturating_mul(CTX_EDGE_BYTES))
                .saturating_add(templates.saturating_add(1).saturating_mul(8))
                .saturating_add(grow_bytes(templates.saturating_mul(3), 4))
        } else {
            0
        })
        .saturating_add(report_bytes);
    BuildWeights {
        work,
        peak_bytes: peak,
        result_bytes: out_bytes.saturating_add(report_bytes),
        nodes: tree_nodes,
        verbs,
        coords,
        dashes,
        keys,
        raw_keys: raw,
        groups,
        templates,
        ops,
        masks: effects,
        fuses,
        clip_shapes: e.clip_shapes,
        gradients: g.gradients,
        stops: g.stops,
        patterns: g.patterns,
        markers: g.markers,
        lights: g.lights > 0,
        blends: g.any_blend,
        filter_gather: gathered,
        math: g.times > 1,
    }
}

#[allow(dead_code, reason = "Plain の確かめ")]
const fn _plain<T: Plain>() {}
