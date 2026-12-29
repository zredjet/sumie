//! 手間の式（architecture.md §5.1・§5.2）。見積もりと実際の勘定の両方がここの関数を呼ぶ（式が食い違わない）。
//! 見積もりは「これから回る数の上限」、勘定は「実際に回った数」を同じ式に入れる。
//!
//! 係数は M0 の仮の校正（M4 Max・release。`mem::tests::calibrate`。decisions.md ADR-47）。1 単位 ≈ 1 ns を目安にし、
//! M7 で全体を校正し直す。係数を変えても画素（D1）は変わらない。見積もりは変わるが、見積もりの約束（D2）は rev ごと
//! なので版は上げない（determinism.md §1.1・§8.2）。
//!
//! 見積もりは、操作ごとの式（[`append`]・[`insert`]・[`sorted_insert`] など）を操作の数だけ足して求める（実際の勘定も
//! 操作ごとに同じ式で払う。量をまとめてから 1 度に式に入れると、切り上げの分だけ実際より小さくなる）。

/// 0 埋めの 1 単位あたりのバイト数（新しく取った領域に初めて触れる分を含む）。
pub(crate) const FILL_BYTES_PER_UNIT: u64 = 16;
/// 写し（入れ物を伸ばすときの写し・`extend_from_slice`）の 1 単位あたりのバイト数。
pub(crate) const COPY_BYTES_PER_UNIT: u64 = 16;
/// 安定な併合の並べ替えの、1 つの要素を 1 段で比べて写す手間。
pub(crate) const MERGE_STEP: u64 = 4;
/// パスのデータ・`points` の入力 1 バイトあたりに、幾何の置き場（命令 1 バイト・座標 8 バイト）へ書く量の上限（`values::path`
/// の注。最も多いのは `zh1` の繰り返しの 3 バイトで 35 バイト）。
#[allow(dead_code, reason = "木の見積もり（M2 の tree）から使う")]
pub(crate) const PATH_GEOMETRY_BYTES: u64 = 12;
/// 平坦化で点を 1 つ求める手間（曲線の式を解いて点を渡す。architecture.md §5.2 の「計画」。M2 の仮の校正：M2 の集まりで
/// 計画の時間 ÷ 見積もりが 3 ns／単位に届いたので 8 から上げた。ADR-98）。
pub(crate) const FLATTEN_POINT: u64 = 16;
/// 曲線（2 次・3 次・弧）の区間 1 つを平坦化する決まった手間（描く座標系に写して分ける数を求める：`hypot`・平方根、弧は
/// 半径の固有値。M2 の仮の校正。16 × 16 の小さなアイコンで、区間ごとの分が点の手間に比べて大きかった。ADR-98）。
pub(crate) const FLATTEN_CURVE: u64 = 64;
/// 計画が round の継ぎ目の点を抑えるために、区間 1 つの曲がる角を求める手間（向きの角の `atan2` が数個と、弧の接線の
/// `sin`・`cos`。単位 1 の 4 回目のレビュー）。
pub(crate) const TURN_SEGMENT: u64 = 128;
/// 線を作るときに区間 1 つのつなぎ目が滑らかかを決める手間（始めと終わりの接線（弧は `sin`・`cos`）と向きの比べ。ADR-99 (2)）。
pub(crate) const JOIN_TANGENT: u64 = 64;
/// 破線の部分の端の向きを、区間の両端の頂点の向きから内挿して求める手間（向きの正規化と、両端の頂点の曲線の側の外挿
/// （[`CURVE_SIDE`] の 4 回分まで）。ADR-101）。
pub(crate) const DASH_TANGENT: u64 = 160;
/// 角の点の曲線の側の向きを、2 本の弦から外挿して求める手間（向きの正規化 3 回。ADR-101 (7)(f)）。
pub(crate) const CURVE_SIDE: u64 = 32;
/// 見積もり（`Tree::estimate`）が区間 1 つを数える手間：決まった分（描く座標系の長さ・行の帯と見る箱の切り取り）・線のとき
/// の分（曲がる角の `atan2`・線を作る座標系の長さ）・曲線の分（分ける数・厳密な外接矩形・制御多角形の長さ）。前は区間ごとに
/// 4 単位だけで、時間が手間の 15〜80 倍だった（単位 2 の 4 回目のレビュー。ADR-101）。見る箱をまたぐ線分ばかりの塗りで
/// 2.1 ns／単位だったので、区間の決まった分を 32 → 40 にした（単位 2 の 5 回目のレビュー）。区間の外接矩形を要素と描く座標系で
/// 求める分（単位 2 の 9 回目のレビュー）を足して、決まった分を 64、曲線の分を 224 にした。
pub(crate) const COUNT_SEGMENT: u64 = 64;
pub(crate) const COUNT_STROKE: u64 = 32;
pub(crate) const COUNT_CURVE: u64 = 224;
/// 計画で辺を 1 本作る手間（描く座標系に写した線分を確かめ、箱で切り、固定小数にする。M2 の仮の校正。ADR-98）。
pub(crate) const PLAN_EDGE: u64 = 16;
/// 線の外形・破線の点を 1 つ作る手間。
pub(crate) const OUTLINE_POINT: u64 = 8;
/// ラスタライズ：1 行の決まった手間・行にかかる辺 1 本の手間・セル 1 つの手間・掃く画素 1 つの手間。
pub(crate) const RASTER_ROW: u64 = 8;
pub(crate) const RASTER_EDGE_ROW: u64 = 8;
pub(crate) const RASTER_CELL: u64 = 4;
/// 被覆の同じ画素の並び（span）1 つを渡す決まった手間（閉包の呼び・被覆から α・合成の頭）。横長の辺が行の全幅にかかる形で
/// span が 1 画素ずつになり、2.1〜2.4 ns／単位だった（単位 2 の 9 回目のレビュー）。
pub(crate) const RASTER_SPAN: u64 = 3;

/// 描く段の span を渡す手間の上限（`cells` セル・`rows` 行・幅 `width` の項目）：1 行の span は触れたセルの 2 倍 ＋ 1 以下
/// （被覆が変わるのは触れたセルとその右の列だけ）で、幅 ＋ 1 以下。範囲の見積もりと描く見積もりの式。
pub(crate) const fn raster_spans(cells: u64, rows: u64, width: u64) -> u64 {
    let by_cells = cells.saturating_mul(2).saturating_add(rows);
    let by_width = rows.saturating_mul(width.saturating_add(1));
    let n = if by_cells < by_width { by_cells } else { by_width };
    n.saturating_mul(RASTER_SPAN)
}
pub(crate) const RASTER_SWEEP: u64 = 1;
/// 描く段の、辺 1 本を行にかける手間（かかる辺の並びに足す（push：決まった分と 4 バイトの写し）・最後に終わったと見る）と、
/// 辺 1 本の 1 行の手間（セルを積む・終わったかを見る）。範囲の見積もりと描く段の払いの式。
pub(crate) const RASTER_EDGE_START: u64 = RASTER_EDGE_ROW + OP_STEP + OP_STEP + copy(4);
pub(crate) const RASTER_EDGE_ROW_WORK: u64 = RASTER_EDGE_ROW + OP_STEP;

/// 重なりを確かめる副走査線の数（行の中の y は (2s + 1) / (2 · SUB_ROWS) の所。ADR-103）。
pub(crate) const SUB_ROWS: usize = 4;
/// 求め直す画素の、副走査線 1 本の交わりの数の上限（超えれば面積の被覆のまま。手間を交わりの数に比例させる）。
pub(crate) const SUB_MAX_CROSS: usize = 8;

/// 副走査線の重なりの確かめ（ADR-103・ADR-104）：交わり 1 つの手間。x を求めて列の欄に入れる分（[`SUB_CROSS`]。辺を積む
/// ときに交わりの数だけ払う）、列の欄に入らない（欄ごとに 2 つを超える）交わりを並びに足す分（[`SUB_PUSH`]。足すときに
/// 払う）、掃くときに集めて差し込み（[`SUB_MAX_CROSS`] まで）・巻き数の幅と被覆を求め・欄を空にする分と、交わりのある
/// 列ごとの巻き数の足しと幅の確かめ（[`SUB_SWEEP`]。掃きながら塊ごとに払う）。見積もりは交わりの数 × [`SUB_CROSS_WORK`]
/// （交わりの数は辺ごとに「4 × 縦の差 ＋ 1」と「4 × 行の数」の小さい方）。
pub(crate) const SUB_CROSS: u64 = 8;
pub(crate) const SUB_STEP: u64 = 1;
pub(crate) const SUB_PUSH: u64 = OP_STEP + copy(16);
pub(crate) const SUB_SWEEP: u64 = (SUB_MAX_CROSS as u64 + 3 + 4 * SUB_ROWS as u64) * SUB_STEP;
pub(crate) const SUB_CROSS_WORK: u64 = SUB_CROSS + SUB_PUSH + SUB_SWEEP;

/// 描く段の 1 行の手間（行の決まった分・掃く・セルを 0 に戻す・塗る。項目の矩形の幅 `width`。掃く範囲と戻す範囲は左の外の
/// 1 列と右の 1 列を含みうるので 2 列多く数える）。
pub(crate) const fn raster_row(width: u64) -> u64 {
    RASTER_ROW
        .saturating_add(RASTER_SWEEP.saturating_mul(6))
        .saturating_add(width.saturating_mul(2 * RASTER_SWEEP + PAINT_PIXEL))
}

/// 塗り：画素 1 つを合成する手間。
pub(crate) const PAINT_PIXEL: u64 = 2;

/// libm の pow 1 回の手間（linearRGB と sRGB の直し。C3。G で校正する）。
pub(crate) const POW: u64 = 64;

/// グラデーションの画素 1 つの色を求める手間（座標を戻し、t と spread、stop を 2 分で引いて補間し、ディザを足して丸める。
/// linearRGB は sRGB に戻す pow 3 つ。C3。G で校正する）。
pub(crate) const fn shade_pixel(stops: u64, linear: bool) -> u64 {
    let base = search(stops).saturating_add(24);
    if linear { base.saturating_add(POW.saturating_mul(3)) } else { base }
}

/// pattern の画素 1 つの色を求める手間（座標を戻し、窓の 4 点を実数の重みで混ぜて丸める。C4。G で校正する）。
pub(crate) const PATTERN_PIXEL: u64 = 32;

/// 塗りの画素 1 つの色を求める手間（pattern か、グラデーション）。
pub(crate) const fn shader_pixel(pattern: bool, stops: u64, linear: bool) -> u64 {
    if pattern { PATTERN_PIXEL } else { shade_pixel(stops, linear) }
}

/// 層：画素 1 つを不透明度つきの source-over で重ねる手間と、混ぜ方（分離できるもの・できないもの）で重ねる手間（仮。G で
/// 校正する。ADR-117）。
pub(crate) const LAYER_PIXEL: u64 = 3;
pub(crate) const BLEND_PIXEL: u64 = 24;
pub(crate) const BLEND_NONSEP_PIXEL: u64 = 48;

/// clip の被覆の層（1 画素 1 バイト）の画素 1 つを重ねるか掛ける手間と、mask の層（RGBA）の画素 1 つを輝度か α に直して
/// 領域で切って掛ける手間（linearRGB は中身の色を直して描くので同じ。仮。G で校正する。ADR-123・ADR-125）。
pub(crate) const CLIP_PIXEL: u64 = 6;
pub(crate) const MASK_PIXEL: u64 = 32;

/// filter（M4 の単位 D2。仮。G で校正する）：プリミティブ 1 つの幾何を求める手間・区域を求める 1 歩（プリミティブか入力
/// ごと）・読み手を作る手間（決まった色は読み手の色の空間へ 2 度直す：8 ビットに丸める f64 の値と、feMerge の 2 つ目からの
/// 入りの f32 の値。ADR-207 (6)。E1a の 6 回目のレビュー）・画素 1 つを読む手間（同じ空間の 8 ビットの写し・
/// SourceAlpha・透明と、色の空間を変えるもの：乗算を外し、冪 3 つで直し、乗算して丸める）・ぼかしの 1 つの値の 3 つの箱の
/// 走る和（4 成分）・ぼかしの出る画素を丸めて置く・feMerge の入り 1 つの画素を f64 で重ねる・出る画素を丸めて置く。
pub(crate) const FILTER_PRIM: u64 = 64;
pub(crate) const FILTER_ZONE: u64 = 8;
pub(crate) const FILTER_READER: u64 = OP_STEP + 16 + 6 * POW;
pub(crate) const FILTER_COPY: u64 = 4;
pub(crate) const FILTER_CONVERT: u64 = 16 + 3 * POW;
pub(crate) const BLUR_SUM: u64 = 12;
pub(crate) const BLUR_OUT: u64 = 8;
pub(crate) const MERGE_PIXEL: u64 = 16;
pub(crate) const FILTER_PUT: u64 = 8;
/// feMorphology（M4 の単位 E2a。仮。G で校正する）：入る画素 1 つの、塊の中の走る最小（最大）の 1 歩（4 成分。前からと後ろからの
/// 2 度）・出る画素 1 つを 2 つの走る値から求めて置く。
pub(crate) const MORPH_RUN: u64 = 8;
pub(crate) const MORPH_OUT: u64 = 12;
/// feConvolveMatrix（M4 の単位 E2b。仮。G で校正する）：出る画素 1 つの、入りの画素 1 つ（端のモードで位置を写し、中の区画から
/// 読んで、4 成分を f32 で掛けて足す。preserveAlpha は乗算を外す割り算 3 つ）・出る画素 1 つを切って丸める（置く手間は別）・
/// 計画の FE が核の値 1 つを確かめて量子化する（表に積む手間は別）。M4 Max・release で入りの画素 1 つは duplicate 3.9 ns・
/// wrap 5.2 ns・preserveAlpha 4.5 ns（2000 × 2000 の 3 × 3〜9 × 9。ADR-213 (5)(d)）。
pub(crate) const CONV_TAP: u64 = 6;
pub(crate) const CONV_TAP_KEEP: u64 = 8;
pub(crate) const CONV_OUT: u64 = 16;
pub(crate) const CONV_BUILD: u64 = 16;

/// feDisplacementMap（M4 の単位 E2c。仮。G で校正する）：画素 1 つの地図の色から読む位置を求める手間（読む手間と置く手間は別）。
/// M4 Max・release で、読む手間と置く手間を合わせて 1 画素 16.5 ns（2000 × 2000 の sRGB の地図。式では 26）。
pub(crate) const DISP_PIXEL: u64 = 10;
/// 途中の色の段の入りを 8 ビットに置いて読み直す手間（1 画素・1 段。空間を直す手間は別。M4 の単位 E2c。仮）。
pub(crate) const DISP_LAY: u64 = 16;

/// 照明（M4 の単位 E2d。仮。G で校正する）：画素 1 つの法線と光を求める手間（鏡面とスポットの冪 [`POW`] と置く手間は別）・計画の
/// FE が表を求める手間（三角関数 4 つと色の直し 3 つ。表に積む手間は別）。
pub(crate) const LIGHT_PIXEL: u64 = 32;
pub(crate) const LIGHT_BUILD: u64 = OP_STEP * 4 + 7 * POW;

/// 照明のある filter の層 1 つ（プリミティブ `n` 個・入力 `ni` 個）の法線の枠を決める手間（[`FILTER_ZONE`] の歩み：読み手の印・
/// 前向き 3 度・後ろ向き 2 度が入りごとに 1 歩ずつ足し、置き場の入れ替え 6 度。M4 の単位 E2d。ADR-215 (9)）。
pub(crate) const fn light_frames(n: u64, ni: u64) -> u64 {
    FILTER_ZONE.saturating_mul(n.saturating_mul(12).saturating_add(ni.saturating_mul(6)))
}

/// 縮む局所の面の最後の値の箱（プリミティブ `n` 個・入力 `ni` 個を前向きに 2 度。ADR-246 (4)）。
pub(crate) const fn last_box(n: u64, ni: u64) -> u64 {
    FILTER_ZONE.saturating_mul(n.saturating_add(ni)).saturating_mul(2)
}

/// feTurbulence（M4 の単位 E2e）：画素 1 つの点を求めて切って丸める手間（置く手間は別）・オクターブ 1 つの 4 成分の雑音・計画の
/// FE が勾配 1 つを作る（乱数 2 つ・長さ・量子化）。M4 Max・release でオクターブ 1 つは 10〜11 ns、画素 1 つの残りは置く分も
/// 入れて 16 ns、表 1 つ（勾配 1,024 と並べ替え 256）は 8 µs（1000 × 1000。ADR-216 (6)）。
pub(crate) const TURB_PIXEL: u64 = 16;
pub(crate) const TURB_OCTAVE: u64 = 16;
pub(crate) const TURB_GRAD: u64 = 12;

/// filter の色の段（M4 の単位 E1a。仮。G で校正する）：8 ビットの乗算済みを乗算しない f32 に読む・行列か表の段 1 つを当てる
/// （段の前に乗算して外し直す分を含む。行列は libm の f32 の fma 16）・乗算して 8 ビットに置く。
pub(crate) const COLOR_LOAD: u64 = 8;
pub(crate) const COLOR_STEP: u64 = 96;
pub(crate) const COLOR_STORE: u64 = 8;
/// 局所の面の最後の写しの画素 1 つ：中心を局所へ写し、4 画素の重みを求めて f64 で混ぜる手間（4 画素を読む手間と置く手間は
/// 別。仮。G で校正する。M4 の単位 D2b）。
pub(crate) const FILTER_BILINEAR: u64 = 24;
/// 2 つの入りを重ねる画素 1 つ（feComposite・feBlend。2 つを読む手間と置く手間は別。f64 の混ぜ方の式と乗算を外す割り算を
/// 含む）と、読み手のタイルの段 1 つで座標を折り返す手間（仮。G で校正する。M4 の単位 E1b）。
pub(crate) const FILTER_MIX: u64 = 64;
pub(crate) const FILTER_TILE: u64 = 16;

/// clip・mask の層 1 つ（幅 `w`・高さ `h`・1 画素 `bpp` バイト・画素ごと `per` の手間）：0 で埋める・行ごとの分・画素ごとの
/// 分。全体の見積もり・範囲の見積もり・描く段が同じ式を払う（ADR-123）。
pub(crate) const fn effect_work(w: u64, h: u64, bpp: u64, per: u64) -> u64 {
    let px = w.saturating_mul(h);
    fill(px.saturating_mul(bpp))
        .saturating_add(h.saturating_mul(OP_STEP.saturating_mul(2)))
        .saturating_add(px.saturating_mul(per))
        .saturating_add(OP_STEP.saturating_mul(4))
}

/// 混ぜ方 `blend`（`style::computed::BLEND_*`：0 normal・12〜15 分離できないもの・16 plus-lighter。cost は下の層なので
/// 数で書き、`style::computed` の試験 `blend_numbers_agree` が定数と照らす）で画素 1 つを重ねる手間。
pub(crate) const fn composite_pixel(blend: u8) -> u64 {
    if blend == 0 {
        LAYER_PIXEL
    } else if blend >= 12 && blend < 16 {
        BLEND_NONSEP_PIXEL
    } else {
        BLEND_PIXEL
    }
}

/// 層 1 つ（幅 `w`・高さ `h` の画素）の手間：0 で埋める・行ごとの決まった分・重ねる。計画の見積もり・範囲の見積もり・
/// 描く段が同じ式を払う。
pub(crate) const fn layer_work(w: u64, h: u64, blend: u8) -> u64 {
    let px = w.saturating_mul(h);
    fill(px.saturating_mul(4))
        .saturating_add(h.saturating_mul(OP_STEP.saturating_mul(2)))
        .saturating_add(px.saturating_mul(composite_pixel(blend)))
        .saturating_add(OP_STEP.saturating_mul(4))
}
/// 2 分の探索の 1 歩の手間。
pub(crate) const SEARCH_STEP: u64 = 8;
/// id の表の 2 分の探索で、表が大きいとき 1 歩に足す手間（1 歩で表・属性・入力の 3 か所を散らばって読み、表が大きいと
/// キャッシュに乗らず 1 歩が数十 ns になる。id 20 万を散らばった順に引くと 2.2 ns／単位だった。文書の 6 回目のレビュー）。
pub(crate) const ID_PROBE_LARGE: u64 = 64;
/// 足さない表の大きさ（id の数）。
pub(crate) const ID_PROBE_SMALL: u64 = 4096;

/// `n` 個の id の表を引く 1 歩に足す手間。
pub(crate) const fn id_probe(n: u64) -> u64 {
    if n > ID_PROBE_SMALL { ID_PROBE_LARGE } else { 0 }
}

/// 切り上げの割り算（`b` が 0 なら `a`）。
const fn ceil_div(a: u64, b: u64) -> u64 {
    match (a.checked_div(b), a.checked_rem(b)) {
        (Some(q), Some(r)) => q.saturating_add(if r == 0 { 0 } else { 1 }),
        _ => a,
    }
}

/// `bytes` バイトを 0（か同じ値）で埋める手間。
pub(crate) const fn fill(bytes: u64) -> u64 {
    ceil_div(bytes, FILL_BYTES_PER_UNIT)
}

/// `bytes` バイトを写す手間。
pub(crate) const fn copy(bytes: u64) -> u64 {
    ceil_div(bytes, COPY_BYTES_PER_UNIT)
}

/// ⌈log₂ n⌉（n ≤ 1 なら 0）。併合の段の数と 2 分の探索の歩数に使う。
pub(crate) const fn ceil_log2(n: u64) -> u64 {
    if n <= 1 { 0 } else { u64::BITS.saturating_sub(n.saturating_sub(1).leading_zeros()) as u64 }
}

/// 要素 1 つの計算した値を作って写す手間（たどりの見積もりには入れていない）。
pub(crate) const COMPUTED: u64 = 192;

/// 節を含む影の根 1 つを見る手間（根の範囲・指定の値の位置・親の受け継ぐ値を引く分）。
pub(crate) const CONTEXT_LOOK: u64 = 12;

/// 節 1 つが隠れるかを決める手間（要るもののたどりの見積もりには入れていない）。
pub(crate) const HIDDEN_LOOK: u64 = 24;

/// 節の `specs` 個の指定の値から、`display` と `content-visibility` を 2 分で 2 度ずつ探す手間。
pub(crate) const fn display_looks(specs: usize) -> u64 {
    ceil_log2((specs as u64).saturating_add(1)).saturating_mul(SEARCH_STEP.saturating_mul(4))
}

/// 併合の 1 段で 1 つの要素を比べて写す手間（比べる関数は O(1) で軽いとする。要素の大きさの写しを足す）。
pub(crate) const fn merge_step(size: u64) -> u64 {
    MERGE_STEP.saturating_add(copy(size))
}

/// `n` 個（1 つ `size` バイト）の安定な併合の並べ替えの手間の上限（作業の領域の確保と写し・段ごとの併合・戻しの写し）。
/// 2 個未満は何もしない。作業の領域の確保の増えは `n × size`（[`stable_sort_bytes`]）。比べる関数は O(1) で軽いこと
/// （重い比べ方をするときは、呼び手がその分を別に払う）。
pub(crate) const fn stable_sort(n: u64, size: u64) -> u64 {
    if n < 2 {
        return 0;
    }
    let bytes = n.saturating_mul(size);
    let merge = n.saturating_mul(ceil_log2(n)).saturating_mul(merge_step(size));
    // 作業の領域の確保（1 回）・作業の領域への写し（append 1 回）・段ごとの併合・戻しの写し
    ALLOC_STEP.saturating_add(OP_STEP).saturating_add(merge).saturating_add(copy(bytes)).saturating_add(copy(bytes))
}

/// 安定な併合の並べ替えの作業の領域（確保の増え）。
pub(crate) const fn stable_sort_bytes(n: u64, size: u64) -> u64 {
    if n < 2 { 0 } else { n.saturating_mul(size) }
}

/// `n` 個の並びの 2 分の探索の手間（歩数 ⌈log₂ (n + 1)⌉）。
pub(crate) const fn search(n: u64) -> u64 {
    ceil_log2(n.saturating_add(1)).saturating_mul(SEARCH_STEP).saturating_add(1)
}

/// 差し込むときに `moved` 個（1 つ `size` バイト）を後ろへずらす手間（写しと同じ式に、差し込みの 1 を足す）。
pub(crate) const fn shift(moved: u64, size: u64) -> u64 {
    copy(moved.saturating_mul(size)).saturating_add(1)
}

/// CSS の名前の escape を解きながら読む手間（`chars` 字。1 字は生のバイトで 9 まで：`\\`・16 進 6 桁・空白（`\\r\\n`）。
/// 生のバイトの 1 バイト 1 単位の上限で払う。CSS の 3 回目のレビューで、escape の多い名前の比べの払い不足を指摘された）。
pub(crate) const fn decode(chars: u64) -> u64 {
    chars.saturating_mul(9)
}

/// 入力のバイトを読む手間（XML の字句・展開。1 バイト 1 単位。architecture.md §5.2）。
pub(crate) const fn scan(bytes: u64) -> u64 {
    bytes
}

/// 読んだ数の字句 `bytes` バイトを、f32 の積み方（`values::svgnum::chrome_f32`）で読み直す手間（整数の部分は桁を数えてから下の桁へ戻るので
/// 2 度。照明の中身の箱のパスのデータと points だけが払う。M4 の単位 E2d）。
pub(crate) const fn reread32(bytes: u64) -> u64 {
    scan(bytes).saturating_mul(2)
}

/// 数の字句を f64 に読む手間（`str::parse::<f64>`。字句のバイト数に比例する。読む分の `scan` とは別に払う）。
pub(crate) const fn number(bytes: u64) -> u64 {
    bytes.saturating_mul(4).saturating_add(OP_STEP)
}

/// 1 回の確保の決まった手間（確保器を呼ぶ分。取った領域に触れる分は fill・copy で数える）。
pub(crate) const ALLOC_STEP: u64 = 64;

/// 入れ物の操作 1 回の決まった手間（容量の確かめ・勘定・std の口を呼ぶ分。push を 1 単位 ≈ 1 ns に合わせる）。
pub(crate) const OP_STEP: u64 = 4;

/// CSS の字句を 1 つ作る手間（字句の種類を決めて範囲を作る分。読むバイトの `scan` とは別に払う。短い字句の並びで 1 単位
/// ≈ 1 ns になるように。M7 で校正する）。
pub(crate) const TOKEN: u64 = 16;

/// 木を作る段（M2 の仮の係数。ADR-93）：展開した要素 1 つの決まった手間（たどる段の積み上げ・計算した値の始まり・効果の
/// 確かめ・節を作る分）。
pub(crate) const BUILD_NODE: u64 = 256;
/// 指定の値 1 つの決まった手間（選ぶ・全体の言葉を見る・字句の始まりと終わり）と、値・属性の 1 バイトの手間（1 バイトが
/// 1 字句でも足りる：字句 16・数 8・読み 1）。
pub(crate) const BUILD_SPEC: u64 = 64;
pub(crate) const BUILD_BYTE: u64 = 24;
/// 数学の関数（`calc()` など）がありうる文書で、値の 1 バイトの手間に掛ける数（いちばん重い形は `rem(9e99%,9%)` の 70.2 ＜ 3 × 24。
/// `values::calc` の試験 `work_fits_the_byte_weight`）。
pub(crate) const MATH_TIMES: u64 = 3;
/// 図形の塗り 1 つを解く決まった手間（url の中身の写し・空白の除き・id の表を引く始まり・確かめ）と、文書に url の塗りが
/// なければ（色か none だけ）の手間。
pub(crate) const BUILD_PAINT: u64 = 4 * ALLOC_STEP;
pub(crate) const BUILD_PAINT_COLOR: u64 = 2 * OP_STEP;
/// 図形（rect・circle・ellipse・line）の節ごとに書く命令と座標の上限（角の丸い rect：移動・線 4・弧 4・閉じ）。
pub(crate) const SHAPE_VERBS: u64 = 10;
pub(crate) const SHAPE_COORDS: u64 = 50;
/// そのうちの弧の数の上限（角の丸い rect・circle・ellipse の 4 つ。line は 0）。
pub(crate) const SHAPE_ARCS: u64 = 4;
/// 図形を置き場に書く手間の上限（`append` の式で、角の丸い rect：移動 10・線 4 × 10・弧 4 × 14・閉じ 9 ＝ 115。命令 1 つは
/// 決まった分 2 つと 1 バイトと座標の写し）。
pub(crate) const SHAPE_WRITE: u64 = 120;
/// 外接矩形の区間 1 つの手間（写して、曲線は導関数の根を求める）。
pub(crate) const BOUNDS_SEGMENT: u64 = 16;
/// 線の箱の曲線・弧の区間 1 つで、軸に沿う所と内側の輪郭の尖りを求める手間（`geom::sbox`。2 次曲線と弧は閉じた式、3 次
/// 曲線は Bernstein の形を分ける。ADR-134）。M4 Max・release で測った区間 1 つの時間（線の箱のない同じ文書との差）は、尖り
/// 2 つの 2 次曲線 128 ns、軸に沿う所 4 つと尖り 4 つの弧 392 ns、区間 63・根 6 の 3 次曲線 1.57 µs（区間の上限 96・根 8 まで
/// 延ばして約 2.3 µs）。見積もりの重みは曲線の種類ごとの数に掛ける（`doc::weights::PathCount::curve_work`）。
pub(crate) const SBOX_QUAD: u64 = 192;
pub(crate) const SBOX_ARC: u64 = 512;
pub(crate) const SBOX_CUBIC: u64 = 2560;
/// パスのデータ・`points`・破線の宣言の 1 バイトを読む手間の上限（字句・数・置き場に書く分。パスのデータは敵対的な形で
/// 1 バイトあたり 14.4 単位だった：`values::path` の試験 `work_and_verbs_per_byte`）。
pub(crate) const DECL_BYTE: u64 = 32;
/// パスのデータの 1 バイトを読む手間の上限（敵対的な形で 14.4。`values::path` の試験）。
pub(crate) const PATH_BYTE: u64 = 16;

/// 木を作る段の、展開した要素 1 つの手間（要素の形だけで決まる分。文脈に依る塗りと外接矩形は呼び手が足す）。
/// `children` は子の節の数（文字も）、`probes` は名前で属性を引くときに見る属性の数（引く回数 × 属性の数）、`attr_bytes` は
/// 引いて読む属性の値のバイト数、`specs`・`spec_bytes` は指定の値の数とバイト数、`edges` は参照の辺の数。
pub(crate) const fn build_node(
    children: u64,
    probes: u64,
    attr_bytes: u64,
    specs: u64,
    spec_bytes: u64,
    edges: u64,
) -> u64 {
    BUILD_NODE
        .saturating_add(OP_STEP.saturating_mul(children.saturating_add(2)))
        .saturating_add(specs.saturating_mul(BUILD_SPEC.saturating_add(2 * OP_STEP)))
        .saturating_add(spec_bytes.saturating_mul(BUILD_BYTE))
        .saturating_add(probes.saturating_mul(OP_STEP))
        .saturating_add(attr_bytes.saturating_mul(BUILD_BYTE))
        .saturating_add(edges.saturating_mul(4 * OP_STEP))
}

/// 図形の塗り 1 つを解く手間の上限（`href` は url の値のバイト数の上限、`escaped` は escape があるか、`ids` は id の表の
/// 大きさ）。1 バイトの手間は、escape を解くなら 16（解く 9・写し・空白の除き）、ほかは 4（写し・空白の除き・比べ）。
/// 解いた url は 1.5 倍まで長くなる。
pub(crate) const fn build_paint(href: u64, escaped: bool, ids: u64) -> u64 {
    let per = if escaped { 16 } else { 4 };
    let decoded = href.saturating_add(href / 2);
    let steps = ceil_log2(ids.saturating_add(1)).saturating_add(1);
    let step = SEARCH_STEP.saturating_add(id_probe(ids)).saturating_add(2 * OP_STEP).saturating_add(copy(decoded));
    BUILD_PAINT.saturating_add(href.saturating_mul(per)).saturating_add(steps.saturating_mul(step))
}

/// プロパティの表を名前で引く手間（名前を小文字にして写し、表を二分探索する。表は 100 の内なので 7 回ほど比べる）。
pub(crate) const LOOKUP: u64 = 32;

/// フォント（M5。仮。R で校正する）：書体 1 つの頭と基本の表を読む決まった手間（表の一覧の 1 行は [`OP_STEP`]）・可変の領域の軸
/// 1 つの重み（割り算と掛け算）・差分 1 つを読んで掛けて足す・組版の 1 歩（`text::steps`）。
pub(crate) const FONT_FACE: u64 = 64;
pub(crate) const VAR_AXIS: u64 = 8;
pub(crate) const VAR_DELTA: u64 = 4;
#[allow(dead_code, reason = "text::steps（O・K）が払う")]
pub(crate) const SHAPE_STEP: u64 = 8;
/// 組版の軽い仕事 1 個（lookup の中身 1 つを開いて、字形がカバレッジにあるかを見る）。
#[allow(dead_code, reason = "text::steps（O）が払う")]
pub(crate) const SHAPE_LIGHT: u64 = 4;

// M5 の単位ごとの式と係数（使う単位が、自分の見出しの下に足す）

// U：字の区切り・分解と合成
/// 字 1 つの属性を引く・まとまりの区切りを決める・正準に分解し切る（4 字まで。2 分の探索を含む）・2 字を合成する・大文字にする・
/// 並べ替えの前に結合のクラスを見る手間（仮。R で校正する）。属性・分解・合成・大文字を 1 字ずつ引く口は払わないので、呼び手が
/// これで払う。
pub(crate) const UNICODE_PROPS: u64 = 4;
pub(crate) const UNICODE_CLUSTER: u64 = 12;
pub(crate) const UNICODE_DECOMPOSE: u64 = 96;
pub(crate) const UNICODE_COMPOSE: u64 = 32;
pub(crate) const UNICODE_UPPER: u64 = 24;
pub(crate) const UNICODE_ORDER: u64 = 8;

/// `n` 字をまとまりに区切る手間と確保の上限（空の並びに積むとき。どの字の前でも区切るのが最悪）。
pub(crate) const fn unicode_clusters(n: u64) -> (u64, u64) {
    let (work, bytes) = pushes(n, 8);
    (work.saturating_add(n.saturating_mul(UNICODE_CLUSTER)), bytes)
}

/// `n` 個（1 つ `size` バイト）を正準の順に並べる手間と確保の上限。並べ替えは、クラスが 0 でない字の続く並びごと。併合で並べる
/// 並びは [`crate::unicode::norm::SHORT_RUN`] より長いので、数は多くて n ÷ 9。並びごとの手間の和は、全部を 1 本とみた並べ替えの手間に、
/// 並び 1 つごとの決まった分（作業の領域を取る手間）をその数だけ足したものを超えない。
pub(crate) const fn unicode_order(n: u64, size: u64) -> (u64, u64) {
    const LONG: u64 = crate::unicode::norm::SHORT_RUN as u64 + 1;
    let fixed = (n / LONG).saturating_mul(ALLOC_STEP.saturating_add(OP_STEP).saturating_add(2));
    let work = n.saturating_mul(UNICODE_ORDER).saturating_add(stable_sort(n, size)).saturating_add(fixed);
    (work, stable_sort_bytes(n, size))
}

/// `n` 字の NFD・NFC を空の並びに作る手間と確保の上限（1 字は 4 字まで増える。途中の並び 1 本と出る並び 1 本はどちらも
/// 1 つ 4 バイト）。
pub(crate) const fn unicode_normalize(n: u64) -> (u64, u64) {
    let m = n.saturating_mul(crate::unicode::norm::MAX_DECOMPOSED as u64);
    let (push_work, push_bytes) = pushes(m, 4);
    let (order_work, order_bytes) = unicode_order(m, 4);
    let work = n
        .saturating_mul(UNICODE_DECOMPOSE)
        .saturating_add(m.saturating_mul(UNICODE_COMPOSE))
        .saturating_add(push_work.saturating_mul(2))
        .saturating_add(order_work);
    (work, push_bytes.saturating_mul(2).saturating_add(order_bytes))
}

/// 空の入れ物に `n` 個（1 つ `size` バイト）を 1 つずつ積む手間と、確保の山の上限（倍々に伸ばす：伸ばす回数・写しの和・伸ばす
/// ときに同時に生きる新旧の領域）。
const fn pushes(n: u64, size: u64) -> (u64, u64) {
    if n == 0 {
        return (0, 0);
    }
    let grows = ceil_log2(n).saturating_add(1);
    let cap = if n < 2 { 4 } else { n.saturating_mul(2) };
    let each = OP_STEP.saturating_add(copy(size));
    let work = n
        .saturating_mul(each)
        .saturating_add(grows.saturating_mul(ALLOC_STEP.saturating_add(1)))
        .saturating_add(copy(cap.saturating_mul(size)));
    (work, cap.saturating_mul(size).saturating_mul(3) / 2)
}

// F：索引を作る・書体を選ぶ
/// 書体の索引を作る 1 歩（`cmap` の区切り 1 つ・1 つずつ引く字 1 つ・名前の記録 1 つ・名前の 1 文字を読む。`font::basic::Quota`）。
pub(crate) const INDEX_STEP: u64 = 8;
/// 言語の札（`font::spec::cjk_lang`）の 1 バイトと、部分を見分ける決まった分。
pub(crate) const LANG_BYTE: u64 = 2;
pub(crate) const LANG_TAG: u64 = 64;
/// 書体 1 つの順位を決める（家の中の照合）・書体 1 つを代わりの相手に見る決まった分（字を持つかは [`search`] を別に払う）。
pub(crate) const MATCH_FACE: u64 = 24;
pub(crate) const TRY_FACE: u64 = 4;

// G：輪郭を読む

/// 字形 1 つ（部品も）を引いて頭を読む決まった手間。
pub(crate) const GLYPH: u64 = 64;
/// 点 1 つを 1 度なめる手間（旗・横・縦・変形・曲線・箱のそれぞれ）と、部品 1 つの記録を読む手間。
pub(crate) const GLYPH_POINT: u64 = 4;
/// Type 2 の命令の並びと DICT の、命令か数 1 つの手間。`charset` の 1 行を見る手間も同じ。
pub(crate) const CFF_STEP: u64 = 8;
/// DICT の長い実数 1 つを数にする手間（桁の多い数は、std の読みの遅い道に入る）。
pub(crate) const CFF_LONG_REAL: u64 = 1 << 14;

// O・K：組版（1 歩は上の SHAPE_STEP）
/// OpenType の表の 2 分の探索で、16 個を超えた分の桁ごとに足す手間（仮。R で校正する）。
const OT_PROBE: u64 = 6;

/// `n` 個の並びの中の 2 分の探索の手間（書体の表の記録と、求めや字の範囲の並び）。小さな並びでも、件数の桁（見る記録のおよその数）だけ払う（軽い仕事 1 個の中で探索を
/// 3 度することがあり、払わないと 1 単位の重さが何倍も違う）。大きな並びでは、見る所がどれもメモリの別々の所にあり、軽い仕事 1 個の何十倍も
/// かかるので、桁ごとに [`OT_PROBE`] を足す。歩数には数えない（値に効かない）。
#[allow(dead_code, reason = "text::ot が払う")]
pub(crate) const fn ot_search(n: u64) -> u64 {
    let digits = ceil_log2(n);
    digits.saturating_add(digits.saturating_sub(4).saturating_mul(OT_PROBE))
}

/// [`ot_shape`] の数えるもの。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "fuzzing::shape_ot が照らす")]
pub(crate) struct OtWork {
    /// 字の数と、置き換えたあとの字形の数
    pub(crate) chars: u64,
    pub(crate) glyphs: u64,
    /// 求めた feature と、字の範囲の数
    pub(crate) features: u64,
    pub(crate) ranges: u64,
    /// 求めた文字の種類と言語の名前の数と、座標の数
    pub(crate) names: u64,
    pub(crate) coords: u64,
    /// 計画を作った歩数と、可変の領域の数 × 軸の数
    pub(crate) plan: u64,
    pub(crate) axes: u64,
    /// 計画の分を除いて引いた歩数と、軽い仕事の、1 歩あたりの数
    pub(crate) steps: u64,
    pub(crate) lights: u64,
}

/// OpenType の表で区切り 1 つを組む手間（計画を作る分と、書体から字形と送りを引く分を含む）の上。計画の 1 歩は、集めた lookup の
/// 並べ替えと、当てるときに lookup を順に回す分を含めて約 109。軽い仕事 1 個には、いちばん大きな表の探索が 3 度まで付く。求めの並びの 1 個ごとの
/// 分は、`fuzzing::ot_run` が写す手間（8）を含む。名前は GSUB と GPOS で 1 度ずつ探す。
/// 見積もりは文字を実際に組むので使わない：手間が歩数と字形の数に比例することを、変異の試験とファズで確かめる。
#[allow(dead_code, reason = "fuzzing::shape_ot が照らす")]
pub(crate) const fn ot_shape(w: &OtWork) -> u64 {
    let search = ot_search(1 << 16);
    let light = SHAPE_LIGHT.saturating_add(search.saturating_mul(3));
    let step = light.saturating_mul(w.lights).saturating_add(80).saturating_add(ot_search(w.ranges));
    let glyph = search.saturating_mul(4).saturating_add(64);
    let feature = ceil_log2(w.features).saturating_mul(8).saturating_add(32);
    w.plan
        .saturating_mul(ot_search(w.features).saturating_add(128))
        .saturating_add(w.features.saturating_mul(feature))
        .saturating_add(w.names.saturating_mul(search.saturating_add(8).saturating_mul(2)))
        .saturating_add(w.ranges.saturating_add(w.coords).saturating_mul(8))
        .saturating_add(w.axes.saturating_mul(VAR_AXIS.saturating_add(16)))
        .saturating_add(w.steps.saturating_mul(step))
        .saturating_add(w.chars.saturating_add(w.glyphs).saturating_mul(glyph))
        .saturating_add(1 << 14)
}

/// 求める feature 1 つを、名前の表と書体の `feat` で引いて Apple の設定に写す手間。
pub(crate) const AAT_FEATURE: u64 = 64;
/// AAT の組版の、歩数で数えない仕事の、字形 1 つあたりの手間の上限（見えない字の送りを 0 にする・結びの並びと、それを位置に直す
/// 3 度のなめと結びの元の番号・`trak` の量の個数を数えて足す・消した字形を除いた写し）。測った傾きは、いちばん重い組み合わせで約 75。
pub(crate) const AAT_GLYPH: u64 = 24 * OP_STEP;
/// `morx` で置き換わった字形の番号を、重なりなしで `most` 個まで覚える手間（2 バイトの番号の並びと、65,536 個の番号の印）。
pub(crate) const fn aat_replaced(most: u64) -> u64 {
    pushes(if most < 1 << 16 { most } else { 1 << 16 }, 2).0.saturating_add(resize(0, 0, 1 << 10, 8).0)
}

// V：可変の座標・gvar（軸 1 つは上の VAR_AXIS、差分と点の番号 1 つは VAR_DELTA、ほかの 1 歩は OP_STEP）

// V1：縦書きの送りと原点

/// `VORG` の並びが番号の順かを確かめる手間（記録 1 つで 2 バイトを読んで比べる）。
pub(crate) const fn vert_rows(rows: u64) -> u64 {
    rows.saturating_mul(2)
}
/// 字形 1 つの縦の送りと原点を引く手間（`rows` は `VORG` の記録の数。ない書体は 0）。
pub(crate) const fn vert_glyph(rows: u64) -> u64 {
    OP_STEP.saturating_add(search(rows))
}

// H：字の並びを作る・方式の選び

/// 値の組に入る 1 回：長さの決まった欄と番号を、前の組と比べる（番号を引く手間は別に払う）。
pub(crate) const STYLE_ALIKE: u64 = 64;
/// 文字の種類の区切りの、字 1 つ（属性を引く・まとまりの区切り・集まりを重ねる）・使う種類がいくつかある字 1 つ（種類をなめる）・
/// 閉じ括弧 1 つ（積んだ開き括弧をなめる）・並び 1 つの種類を選ぶ（順の表をなめる）。
pub(crate) const SCRIPT_CHAR: u64 = 32;
pub(crate) const SCRIPT_SET: u64 = 24;
pub(crate) const SCRIPT_CLOSE: u64 = 64;
pub(crate) const SCRIPT_PICK: u64 = 80;
/// 言語の札の部分 1 つ（知っている部分の表と照らす。バイトを読む手間は [`LANG_BYTE`]）。
pub(crate) const LANG_PART: u64 = 48;
/// 約物の分類と、詰めるかを決める字 1 つ。
pub(crate) const PUNCT: u64 = 16;
/// 約物を詰めるかを決めるために読む、`font-feature-settings` の 1 組（9 つの名前と比べる）。
pub(crate) const WIDTH_FEATURE: u64 = 12;
/// 組む前の正規化の、字 1 つを 1 度なめる手間（属性を引く。分解と合成・字形を引く手間は別に払う）。
pub(crate) const NORM_CHAR: u64 = 12;
/// 区切りを作る字 1 つ（まとまりの区切り・大文字にすると変わるか。属性を引く [`UNICODE_PROPS`] は、まとまりごとのループが払う）と、
/// 区切り 1 つ（書体の太さと傾きを見る）。
pub(crate) const ITEM_CHAR: u64 = UNICODE_CLUSTER + UNICODE_UPPER;
pub(crate) const ITEM: u64 = 32;
/// 組む区切りの字か字形 1 つを、1 度なめる手間（属性を引き、旗を付けるか、出力に写す）。
pub(crate) const SHAPE_CHAR: u64 = 2 * UNICODE_PROPS;
/// ギリシャ語の大文字への写しの、字 1 つ（分解・属性・写しと合成）。
pub(crate) const GREEK_UPPER: u64 = UNICODE_DECOMPOSE + UNICODE_COMPOSE + 2 * UNICODE_UPPER + 4 * UNICODE_PROPS;

// L：位置

/// 要素 1 つの並びを引く・要素を開く・閉じる（仮。R で校正する）。
pub(crate) const PLACE_SPAN: u64 = 32;
pub(crate) const PLACE_OPEN: u64 = 12;
pub(crate) const PLACE_CLOSE: u64 = 4;
/// 並びの数 1 つを字に書く・文字の節の境 1 つを見る・字 1 つの割り当て（属性を引く分を含む）。
pub(crate) const PLACE_NUMBER: u64 = 4;
pub(crate) const PLACE_NODE: u64 = 4;
pub(crate) const PLACE_CHAR: u64 = 24 + UNICODE_PROPS;
/// 組んだ区切り 1 つの大きさを決める・まとまりの字 1 つ・字形 1 つを 1 度なめる・かけら 1 つを始めて閉じる・かけら 1 つを最後の位置に
/// 置く（`sin`・`cos` を含む）。
pub(crate) const PLACE_RUN: u64 = 64;
pub(crate) const PLACE_CELL: u64 = 24;
pub(crate) const PLACE_GLYPH: u64 = 16;
pub(crate) const PLACE_PIECE: u64 = 64;
pub(crate) const PLACE_TURN: u64 = 96;
/// かけら 1 つか要素 1 つを 1 度見る（`textLength`・寄せ）。
pub(crate) const LENGTH_STEP: u64 = 8;

/// 字の位置を割り当てる（`text::layout::assign_places`）手間と確保の上限：`chars` 字・`spans` 要素・並びの数の合計 `numbers`・文字の
/// 節 `nodes`。`place`・`open` は、字 1 つと開いている要素 1 つの置き場の大きさ（`text::layout::places_bound` が渡す）。
pub(crate) const fn text_places(
    chars: u64,
    spans: u64,
    numbers: u64,
    nodes: u64,
    (place, open): (u64, u64),
) -> (u64, u64) {
    let (work, bytes) = resize(0, 0, chars, place);
    let (open_work, open_bytes) = pushes(spans, open);
    let work = work
        .saturating_add(open_work)
        .saturating_add(spans.saturating_mul(PLACE_SPAN + PLACE_OPEN + PLACE_CLOSE))
        .saturating_add(numbers.saturating_mul(PLACE_NUMBER))
        .saturating_add(nodes.saturating_mul(PLACE_NODE))
        .saturating_add(chars.saturating_mul(PLACE_CHAR));
    (work, bytes.saturating_add(open_bytes))
}

/// 並べる仕事（`text::layout::arrange_text`）の大きさ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArrangeSize {
    pub(crate) chars: u64,
    pub(crate) glyphs: u64,
    pub(crate) runs: u64,
    pub(crate) spans: u64,
    /// `textLength` の効く（正の）要素の数と、そのうち `spacingAndGlyphs` の要素の数（入れ子の段の上限。[`text_arrange`] には、段の上限で切って渡す）
    pub(crate) fitted: u64,
    pub(crate) levels: u64,
    /// 双方向の、いちばん大きい段（0 なら、左から右だけ）と、差し込んだ囲みの字の数
    pub(crate) depth: u64,
    pub(crate) isolates: u64,
}

/// 並べる手間と確保の上限（かけらとまとまりは、多くて字の数）。`sizes` は、区切り・かけら・字形・まとまりの出力と、途中のかけら・`textLength` の
/// 要素・その部分・並べ直す項目の 1 つの大きさ（`text::layout::arrange_bound` が渡す）。
pub(crate) const fn text_arrange(n: ArrangeSize, sizes: [u64; 8]) -> (u64, u64) {
    let [run, piece, glyph, cell, work, fitted, part, keyed] = sizes;
    let exact = n.runs.saturating_mul(run).saturating_add(n.glyphs.saturating_mul(glyph));
    let (pieces_work, pieces_bytes) = pushes(n.chars, piece);
    let (cells_work, cells_bytes) = pushes(n.chars, cell);
    let (works_work, works_bytes) = pushes(n.chars, work);
    let (fitted_work, fitted_bytes) = pushes(n.fitted, fitted);
    // `textLength` の要素の部分：左から右だけなら、1 つ目のかけらと残りの 2 つ。双方向では、要素の始めと終わりをまたぐ段の固まりの数だけ割れる
    let parts = n.fitted.saturating_mul(if n.depth == 0 { 2 } else { n.depth.saturating_mul(2).saturating_add(3) });
    let (parts_work, parts_bytes) = pushes(parts, part);
    // かけらは、始めに・解くのに・配るのに 1 度ずつ。部分は、作るのに・解くのに 1 度と、配るのに 2 度。`spacingAndGlyphs` の段ごとに、
    // どちらも 2 度ずつ足す
    let settle = n
        .spans
        .saturating_add(n.fitted)
        .saturating_add(n.chars.saturating_mul(3))
        .saturating_add(parts.saturating_mul(4))
        .saturating_add(n.chars.saturating_add(parts).saturating_mul(n.levels.saturating_mul(2)));
    let per_run = (PLACE_RUN + OP_STEP).saturating_add(copy(run));
    let per_glyph = (2 * PLACE_GLYPH + OP_STEP).saturating_add(copy(glyph));
    let (turn_work, turn_bytes) = text_turn(n, parts, keyed);
    let spent = (2 * ALLOC_STEP)
        .saturating_add(n.runs.saturating_mul(per_run))
        .saturating_add(n.glyphs.saturating_mul(per_glyph))
        // 寄せは、かけらを 3 度見る
        .saturating_add(n.chars.saturating_mul(PLACE_CELL + PLACE_PIECE + PLACE_TURN + 3 * LENGTH_STEP))
        .saturating_add(settle.saturating_mul(LENGTH_STEP))
        .saturating_add(pieces_work)
        .saturating_add(cells_work)
        .saturating_add(works_work)
        .saturating_add(fitted_work)
        .saturating_add(parts_work)
        .saturating_add(turn_work);
    let bytes = exact
        .saturating_add(pieces_bytes)
        .saturating_add(cells_bytes)
        .saturating_add(works_bytes)
        .saturating_add(fitted_bytes)
        .saturating_add(parts_bytes)
        .saturating_add(turn_bytes);
    (spent, bytes)
}

/// [`text_arrange`] のうち、双方向の文だけの分：右から左のかけらの裏返し・見た目の順・`textLength` の項目（かけらと `parts`）の並べ直し。
const fn text_turn(n: ArrangeSize, parts: u64, keyed: u64) -> (u64, u64) {
    if n.depth == 0 {
        return (0, 0);
    }
    let glyphs = n.glyphs.saturating_mul(PLACE_GLYPH + 2 * OP_STEP + LENGTH_STEP);
    let ordered = n.chars.saturating_add(n.isolates);
    let (order_work, order_bytes) = bidi_order(ordered);
    let (levels_work, levels_bytes) = pushes(ordered, 1);
    let (from_work, from_bytes) = pushes(ordered, 4);
    let (out_work, out_bytes) = pushes(n.chars, 4);
    let work = glyphs
        .saturating_add(n.chars.saturating_mul(LENGTH_STEP + OP_STEP))
        .saturating_add(ordered.saturating_mul(2 * LENGTH_STEP))
        .saturating_add(order_work)
        .saturating_add(levels_work)
        .saturating_add(from_work)
        .saturating_add(out_work);
    let bytes = order_bytes.saturating_add(levels_bytes).saturating_add(from_bytes).saturating_add(out_bytes);
    if n.fitted == 0 {
        return (work, bytes);
    }
    let items = n.chars.saturating_add(parts);
    let (keyed_work, keyed_bytes) = pushes(items, keyed);
    let work = work
        .saturating_add(items.saturating_mul(2 * LENGTH_STEP))
        .saturating_add(keyed_work)
        .saturating_add(stable_sort(items, keyed))
        // 要素ごとの、並べ替えの決まった分
        .saturating_add(n.fitted.saturating_mul(ALLOC_STEP + 2 * OP_STEP + 2));
    (work, bytes.saturating_add(keyed_bytes).saturating_add(stable_sort_bytes(items, keyed)))
}

// S：文字の値と節のたどり
/// 字 1 つを小文字か語頭の大文字にする手間（大文字を引いてから違うものを引く。[`UNICODE_UPPER`] と同じ数え方）。
pub(crate) const UNICODE_CASE: u64 = 40;
/// 要素 1 つの文字の計算した値の、宣言の数に依らない分（親の値の写しと、言語・空白の決まり）。
pub(crate) const TEXT_VALUES: u64 = 64;
/// `text` の中の要素 1 つの、計算した値（`style::computed::compute`）の宣言の数に依らない分（描かない要素でも払う）。
pub(crate) const TEXT_ELEM: u64 = 160;
/// `rotate` の並びの、走査が払う分（1 バイト 1）に足す手間：1 バイトごと（数を確かめてから Chrome の積み方で読み直す）と、数 1 つごと。
/// 長い数の並びは 1 バイト 2.5〜2.9 ns、2 バイトの数の並びは 1 つ 13〜15 ns。`use` の写しごとに読む。
pub(crate) const ROTATE_BYTE: u64 = 2;
pub(crate) const ROTATE_NUMBER: u64 = 12;
/// 文字の節の字 1 つを読む手間（符号の解き・空白のまとめ・語の境の状態）。
pub(crate) const TEXT_CHAR: u64 = 16;
/// 計算した値を、親のものと最後に置いたものの 2 つと比べて使い回す手間。
pub(crate) const TEXT_SHARE: u64 = 48;

// T：文字を木に入れる

/// 組んだ `text` の、かけら 1 つ（節を分けて、箱の高さを引いて足す）・まとまりの箱 1 つ・字形の項目 1 つ（箱を足す。輪郭を引く手間は別に
/// 払う）。
pub(crate) const TEXT_PIECE: u64 = 64;
pub(crate) const TEXT_CELL: u64 = 32;
pub(crate) const TEXT_GLYPH: u64 = 48;
/// 同じ要素の直の字の続き 1 つを節にする（塗りと破線を解く手間は別に払う）。
pub(crate) const TEXT_PART: u64 = 256;

// P：字の型（平坦化）と置く手間

/// 合成の太字の塗る側を決めるための、区間 1 つの面積（`plan::glyph`）。
pub(crate) const GLYPH_AREA: u64 = 32;
/// 合成の太字の、曲線の 1 部分を広げる手間（分けた部分の制御点・向き・広げた制御点）。
pub(crate) const GLYPH_WIDEN: u64 = 128;
/// 木の字形の項目 1 つを見て、型を引き、置く所を決める手間（見積もりと計画。型を作る・置いた字を積む手間は別）。
pub(crate) const GLYPH_MAKE: u64 = 24 * OP_STEP;
/// 置いた字 1 つの、描く箱を求める手間（描く段と範囲の見積もり）。
pub(crate) const GLYPH_DRAW: u64 = 8 * OP_STEP;
/// 型の辺 1 本をずらして写す手間。
pub(crate) const GLYPH_EDGE: u64 = 4;

// M6 の単位ごとの式と係数（使う単位が、自分の見出しの下に足す）

// B：双方向の段と見た目の順
/// 右から左の鏡の字を引く手間（字の属性と 2 分の探索。仮。R で校正する）。1 字ずつ引く口は払わないので、呼び手がこれで払う。
pub(crate) const UNICODE_MIRROR: u64 = 24;
/// 双方向の計算の、1 字の手間（仮。R で校正する）：種類を引いて囲みの対を見る・制御の字から段を決める・同じ段の区切り 1 つを見る・囲みで
/// つながった並びに集める・規則 1 つを見るか、決まったものを書く（括弧 1 つと比べる手間は 1）・見た目の順につなぐ。
pub(crate) const BIDI_CLASS: u64 = 8;
pub(crate) const BIDI_EXPLICIT: u64 = 8;
pub(crate) const BIDI_RUN: u64 = 8;
pub(crate) const BIDI_GATHER: u64 = 8;
pub(crate) const BIDI_STEP: u64 = 4;
pub(crate) const BIDI_ORDER: u64 = 8;
/// 段を決める並びに字か制御の字を 1 つ足す・要素 1 つを開け閉めする・段を 1 つ戻す手間（`text::bidi`。仮。R で校正する）。
pub(crate) const BIDI_WEAVE: u64 = 8;
/// 囲みでつながった次の区切りへ飛ぶ手間（字・種類・段・区切りの、離れた所を読む）。
pub(crate) const BIDI_JUMP: u64 = 64;

/// `n` 字の段落の段を決める手間と確保の上限（[`crate::unicode::bidi::levels`]。空の並びに書くとき）。最悪は、どの字も別の段の区切りに
/// なる並び（囲みの始めと終わり）と、開く括弧が [`crate::unicode::bidi::MAX_BRACKETS`] 個開いたまま、合わない閉じる括弧が続く並び。
pub(crate) const fn bidi_levels(n: u64) -> (u64, u64) {
    if n == 0 {
        return (OP_STEP, 0);
    }
    use crate::unicode::bidi::{CHAR_BYTES, MAX_BRACKETS, RUN_BYTES};
    let brackets = MAX_BRACKETS as u64;
    let bracket = if UNICODE_MIRROR > brackets { UNICODE_MIRROR } else { brackets };
    // 規則：結合の記号とアラビア文字・数字（見る・書く）・括弧・中立の字（見る・書く。並びの終わりも 1 字に数え、並びは字の数まで）と、
    // 終わりの 1 度
    let each = BIDI_CLASS + BIDI_EXPLICIT + BIDI_RUN + BIDI_GATHER + 8 * BIDI_STEP + 3 * OP_STEP;
    // 飛ぶのは、囲みの始めと終わりの 2 字に 1 度まで
    let each = each + BIDI_JUMP / 2;
    let each = each
        .saturating_add(bracket)
        .saturating_add(copy(1))
        .saturating_add(copy(RUN_BYTES))
        .saturating_add(copy(CHAR_BYTES));
    let (open_work, _) = pushes(n, 4);
    let work = n
        .saturating_mul(each)
        .saturating_add(open_work)
        .saturating_add(fill(n))
        .saturating_add(4 * ALLOC_STEP + 2 * OP_STEP);
    // 種類・段・段の区切り・並び。開いている囲み（1 字 4 バイトを倍々に）は、種類のほかを取る前に返す
    let bytes = n.saturating_mul(1 + RUN_BYTES + CHAR_BYTES).saturating_add(grow_cap(0, n));
    (work, bytes)
}

/// `n` 個の段から見た目の順を作る手間と確保の上限（[`crate::unicode::bidi::visual_order`]。書く並びを使い回しても同じ）。積み上げは、段が必ず
/// 増えていくので 256 個まで。
pub(crate) const fn bidi_order(n: u64) -> (u64, u64) {
    if n == 0 {
        return (OP_STEP, 0);
    }
    use crate::unicode::bidi::GROUP_BYTES;
    let (_, open) = pushes(if n < 256 { n } else { 256 }, GROUP_BYTES);
    let each = (2 * BIDI_ORDER + BIDI_STEP + 2 * OP_STEP).saturating_add(copy(GROUP_BYTES).saturating_mul(2));
    let work = n
        .saturating_mul(each)
        .saturating_add(fill(n.saturating_mul(4)).saturating_mul(2))
        .saturating_add(copy(512 * GROUP_BYTES))
        .saturating_add(12 * ALLOC_STEP + 3 * OP_STEP);
    (work, grow_cap(0, n).saturating_mul(8).saturating_add(open))
}

// M：AAT の並べ替え・挿入・右から左

// X1：弧長と、道の上の置き方
/// 弧長の表の区間 1 つの決まった手間（区間を読んで写し、大きさを確かめ、線なら長さを測る）・曲線の区間を分ける数を決める手間・曲線の点 1 つの
/// 手間（曲線の式か、弧の `sin`・`cos` と、弦の長さの `hypot`）・長さ 1 つを引く決まった手間（曲線の点と向き。端の極限の向きを探す分を含む）。
pub(crate) const ARCLEN_SEGMENT: u64 = 32;
pub(crate) const ARCLEN_CURVE: u64 = 64;
pub(crate) const ARCLEN_POINT: u64 = 24;
pub(crate) const ARCLEN_QUERY: u64 = 64;

/// 小さい方（`Ord::min` は定数の関数で呼べない）。
const fn at_most(n: u64, limit: u64) -> u64 {
    if n < limit { n } else { limit }
}

/// 弧長の表の 1 行の大きさ（バイト）。
pub(crate) const ARCLEN_ROW: u64 = 16;

/// 命令 `verbs` 個（そのうち曲線が `curves` 個、曲線を分ける数の和が `pieces` 以下）の道の、弧長の表を作る手間と確保の上限
/// （[`crate::geom::arclen::Arclen::new`]）。
pub(crate) const fn arclen_table(verbs: u64, curves: u64, pieces: u64) -> (u64, u64) {
    let row = ARCLEN_SEGMENT.saturating_add(OP_STEP).saturating_add(copy(ARCLEN_ROW));
    let work = ALLOC_STEP
        .saturating_add(verbs.saturating_mul(row))
        .saturating_add(curves.saturating_mul(ARCLEN_CURVE))
        .saturating_add(pieces.saturating_mul(ARCLEN_POINT));
    (work, verbs.saturating_mul(ARCLEN_ROW))
}

/// 弧長の表（`rows` 行。そのうち曲線が `curves` 個で、曲線を分ける数の和が `pieces`、1 行を分ける数の最大が `most`）から、`queries` 個の長さを
/// 昇順か降順に引く手間と確保の上限（[`crate::geom::arclen::LenCursor`]）。行・分ける数・問いは、多めに渡すほど答えも大きい
/// （曲線の数は、増やすと線の数が減るので、正確に渡す）。
pub(crate) const fn arclen_queries(queries: u64, rows: u64, curves: u64, pieces: u64, most: u64) -> (u64, u64) {
    let per_query = ARCLEN_QUERY.saturating_add(search(most));
    // 同じ区間に入り直さないので、入るのは行の数か問いの数まで。曲線・線・分ける数も、入る数の分だけ
    let opens = at_most(rows, queries);
    let open = search(rows).saturating_add(ARCLEN_SEGMENT);
    let lines = at_most(rows.saturating_sub(curves), opens);
    let curves = at_most(curves, opens);
    let pieces = at_most(pieces, opens.saturating_mul(most));
    // 弦の和は、線の区間も 1 つ持つ
    let sums = pieces.saturating_add(lines);
    let work = ALLOC_STEP
        .saturating_add(queries.saturating_mul(per_query))
        .saturating_add(opens.saturating_mul(open))
        .saturating_add(curves.saturating_mul(ARCLEN_CURVE))
        .saturating_add(pieces.saturating_mul(ARCLEN_POINT))
        .saturating_add(sums.saturating_mul(OP_STEP.saturating_add(copy(8))));
    (work, most.saturating_mul(8))
}

// J：接続の形・記号の順・OpenType の右から左
/// つなぎの形を決めるために見る字 1 つ（属性を引く分を含む）。
pub(crate) const JOIN_CHAR: u64 = UNICODE_PROPS + 4;

// Y：向きの区切りと見た目の順の並べ

// D：装飾の線と基準線
/// 途切れの墨を探す：輪郭の命令 1 つ（写して、帯の上下の端と横切る所を式で解く）・3 次曲線の余分（縦の極を解く）・3 次曲線と帯の端の交わり 1 つ
/// （2 分探索。`INK_STEPS` 回で、1 回は曲線の値 1 つを順に求める分の 9 ns ほど）。
pub(crate) const INK_SEGMENT: u64 = 48;
pub(crate) const INK_CUBIC: u64 = 64;
pub(crate) const INK_ROOT: u64 = 10 * INK_STEPS as u64;
/// 3 次曲線と帯の端の交わりを探す 2 分探索の回数（t の幅は 2⁻³²。値に入る定数）。
pub(crate) const INK_STEPS: u32 = 32;
/// 切れ目 1 つを見る（範囲を比べる）。
pub(crate) const KEEP_CUT: u64 = 2;
/// 途切れない文字かを引く（`text::decor::noskip` の 139 の範囲）。
#[allow(dead_code, reason = "D をつなぐ単位が払う")]
pub(crate) const UNCUT_CHAR: u64 = search(139);

/// 命令 `verbs` 個（そのうち 3 次曲線が `cubics` 個）の輪郭から墨の端を探す手間の上限（`text::decor::ink`）。3 次曲線は縦に単調な 3 つの
/// 区間に分かれ、区間ごとに、帯の上と下の端を 1 度ずつ横切りうる。
pub(crate) const fn decor_ink(verbs: u64, cubics: u64) -> u64 {
    verbs.saturating_mul(INK_SEGMENT).saturating_add(cubics.saturating_mul(INK_CUBIC.saturating_add(6 * INK_ROOT)))
}

/// 線の矩形から切れ目 `cuts` 個（そのうち、後の線に残る外の線の切れ目の行が、違うもので `row_sets` 組）を抜く手間と確保の上限
/// （`text::decor::keep_rects`。書く並びを使い回しても同じ。`cut`・`rect` は、切れ目と矩形のバイト数）。
pub(crate) const fn decor_keep(cuts: u64, row_sets: u64, cut: u64, rect: u64) -> (u64, u64) {
    // 行の組は、外の線の上下の端で分かれる
    let strips = row_sets.saturating_mul(2).saturating_add(1);
    let edges = cuts.saturating_mul(2).saturating_add(2);
    let (rect_work, rect_bytes) = pushes(strips.saturating_mul(cuts.saturating_add(1)), rect);
    let work = (2 * ALLOC_STEP)
        .saturating_add(cuts.saturating_mul((KEEP_CUT + OP_STEP).saturating_add(copy(cut))))
        .saturating_add(edges.saturating_mul((KEEP_CUT + OP_STEP).saturating_add(copy(8))))
        .saturating_add(stable_sort(cuts, cut))
        .saturating_add(stable_sort(edges, 8))
        .saturating_add(strips.saturating_mul(cuts).saturating_mul(KEEP_CUT))
        .saturating_add(rect_work);
    let bytes = cuts
        .saturating_mul(cut)
        .saturating_add(edges.saturating_mul(8))
        .saturating_add(stable_sort_bytes(cuts, cut))
        .saturating_add(stable_sort_bytes(edges, 8))
        .saturating_add(rect_bytes);
    (work, bytes)
}

// X2：`textPath` をつなぐ

// V1：縦の書体と組版

// V2：縦の並べと描く

/// 伸ばしたあとの容量（`cap` で `need` 個が入らないとき。倍々・最小 4）。入れ物と見積もりの両方がこれを使う。
pub(crate) const fn grow_cap(cap: u64, need: u64) -> u64 {
    let doubled = cap.saturating_mul(2);
    let c = if need > doubled { need } else { doubled };
    if c < 4 { 4 } else { c }
}

/// 長さ `len`・容量 `cap` の入れ物に `n` 個（1 つ `size` バイト）を足す手間と、そのときの確保の増え（伸ばすなら、
/// 新しい領域の分。古い領域は写したあとに返す）。`MVec::append_slice`・`push`（n = 1）の式。
pub(crate) const fn append(len: u64, cap: u64, n: u64, size: u64) -> (u64, u64) {
    let need = len.saturating_add(n);
    let (grow_work, grow_bytes) = if need > cap {
        let c = grow_cap(cap, need);
        (ALLOC_STEP.saturating_add(copy(len.saturating_mul(size))), c.saturating_mul(size))
    } else {
        (0, 0)
    };
    (OP_STEP.saturating_add(grow_work).saturating_add(copy(n.saturating_mul(size))), grow_bytes)
}

/// 長さ `len`・容量 `cap` の入れ物の `at` の位置に 1 つ差し込む手間と確保の増え（`MVec::insert` の式）。
/// 後ろに足す分（[`append`] の n = 1）と、ずらす分。
pub(crate) const fn insert(len: u64, cap: u64, at: u64, size: u64) -> (u64, u64) {
    let (w, b) = append(len, cap, 1, size);
    let at = if at > len { len } else { at };
    (w.saturating_add(shift(len.saturating_sub(at), size)), b)
}

/// 長さ `len`・容量 `cap` の並べた入れ物に 1 つ入れる手間の上限と確保の増え（`SortedVec::insert` の式。探す分と、
/// いちばん前に差し込む最悪の分）。
pub(crate) const fn sorted_insert(len: u64, cap: u64, size: u64) -> (u64, u64) {
    let (w, b) = insert(len, cap, 0, size);
    (w.saturating_add(search(len)), b)
}

/// 鍵と値の表（`SortedMap::insert_first`・`insert_or_replace`）に 1 つ入れる手間の上限と確保の増え。
pub(crate) const fn map_insert(len: u64, cap: u64, key_size: u64, value_size: u64) -> (u64, u64) {
    let (wk, bk) = insert(len, cap, 0, key_size);
    let (wv, bv) = insert(len, cap, 0, value_size);
    (search(len).saturating_add(wk).saturating_add(wv), bk.saturating_add(bv))
}

/// 長さ `len`・容量 `cap` の入れ物を、新しい長さ `n` まで同じ値で埋めて伸ばす手間と確保の増え（`MVec::resize_to` の式。
/// `n ≤ len` なら切り詰めるだけで手間なし）。
pub(crate) const fn resize(len: u64, cap: u64, n: u64, size: u64) -> (u64, u64) {
    if n <= len {
        return (0, 0);
    }
    let (grow_work, grow_bytes) = if n > cap {
        let c = grow_cap(cap, n);
        (ALLOC_STEP.saturating_add(copy(len.saturating_mul(size))), c.saturating_mul(size))
    } else {
        (0, 0)
    };
    (OP_STEP.saturating_add(grow_work).saturating_add(fill(n.saturating_sub(len).saturating_mul(size))), grow_bytes)
}

#[cfg(test)]
mod tests;
