//! 上限（requirements.md §2.10・architecture.md §3）。呼び手が渡し、段に入る前に「見積もり ≤ 上限」を確かめる
//! （読む段と `FontSet::new` は、走りながら数える）。
//! 既定の値は requirements.md §2.10 の表（M7 で校正する。Kura は自分の値を渡す）。

/// 読む・木を作る段の上限。`Document` が写して持ち、`build` でも使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// 入力のバイト数
    pub input_bytes: u64,
    /// 実体を展開したあとのバイト数（入力のバイト数に、展開で増える分を足したもの）。`var()` の展開で写したバイトの合計にも、
    /// 同じ上限を別に使う
    pub expanded_bytes: u64,
    /// XML の節（要素と文字）の数
    pub nodes: u64,
    /// 入れ子の深さ
    pub depth: u32,
    /// 展開したあとの要素の数（use・marker・複製。木を作る前に見る。`var()` のために写す `use` の中身の数は、読む段でも見る）
    pub instances: u64,
    /// 見積もり自身の手間と確保（`estimate_build`。`estimate_parse` は読む段と同じ道を走らせるので、読む段の上限で払う。
    /// ADR-70。`estimate_build` のうち文字を組む分は、木を作る段と同じ関数を走らせるので、手間を `build_work` で払う。確保はこの上限）
    pub estimate_work: u64,
    pub estimate_bytes: u64,
    /// 読む段の手間と確保の山
    pub parse_work: u64,
    pub parse_bytes: u64,
    /// 木を作る段の手間と確保の山（文字を組む見積もりの手間も、この上限で別に払う。`estimate_build` の返す手間は、その両方の和）
    pub build_work: u64,
    pub build_bytes: u64,
}

impl Limits {
    /// 既定の上限（requirements.md §2.10）。
    pub const DEFAULT: Limits = Limits {
        input_bytes: 16 << 20,
        expanded_bytes: 64 << 20,
        nodes: 1 << 21,
        depth: 1024,
        instances: 1 << 21,
        estimate_work: 1 << 28,
        estimate_bytes: 256 << 20,
        parse_work: 1 << 31,
        parse_bytes: 1 << 30,
        build_work: 1 << 31,
        build_bytes: 4 << 30,
    };
}

impl Default for Limits {
    fn default() -> Limits {
        Limits::DEFAULT
    }
}

/// 計画と描く段の上限。`Plan` が写して持ち、`render`・`render_region` でも使う（requirements.md §2.10）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderLimits {
    /// キャンバスの 1 辺と画素の数
    pub canvas_side: u32,
    pub canvas_pixels: u64,
    /// 描く節の数（pattern などの描き直しを含む。文字は、字形と飾りの線 1 つずつを 1 と数える）
    pub render_nodes: u64,
    /// 見積もり自身の手間と確保（`Tree::estimate`・`Plan::estimate_region`）。`Tree::estimate` が字の型を作る手間は、計画と同じ仕事なので、
    /// `plan_work` で払う（描ける文書を見積もりだけで断らないため）。`estimate_work` に入る文字の分は、範囲の見積もりが字・細い線の区間・
    /// 辺を 1 つずつ見る手間だけ。確保は、図形と文字の分をそれぞれ `estimate_bytes` で数える（合わせて 2 倍まで）。文字の多い文書の `Tree::estimate` は、
    /// 既定の上限だと数秒かかりうる（途中で中止できる）
    pub estimate_work: u64,
    pub estimate_bytes: u64,
    /// 計画の手間（文字を見積もる手間も、この上限で別に払う。`Tree::estimate` の返す計画の手間は、計画の本体・文字の見積もり・残りの
    /// 見積もりの和なので、`plan_work` の 2 倍と `estimate_work` の和まで大きくなりうる。上限との比べは中で済んでいるので、返った値を
    /// 呼び手が比べ直さない）と、`Plan` が持ち続ける量
    pub plan_work: u64,
    pub plan_bytes: u64,
    /// 描く手間と、同時に生きる一時の確保
    pub render_work: u64,
    pub temp_bytes: u64,
}

impl RenderLimits {
    /// 既定の上限（requirements.md §2.10）。
    pub const DEFAULT: RenderLimits = RenderLimits {
        canvas_side: 32_768,
        canvas_pixels: 1 << 28,
        render_nodes: 1 << 22,
        estimate_work: 1 << 28,
        estimate_bytes: 256 << 20,
        plan_work: 1 << 32,
        plan_bytes: 1 << 30,
        render_work: 1 << 33,
        temp_bytes: 1 << 30,
    };
}

impl Default for RenderLimits {
    fn default() -> RenderLimits {
        RenderLimits::DEFAULT
    }
}

/// フォントの集まりを作る（`FontSet::new`）ときの上限（requirements.md §2.10）。超えたら集まりを作らずに `Limit` を返す
/// （版に入る頭打ちとは別：1 つの TTC の書体の数などが頭打ちを超えた分は、飛ばして報告に載せる）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontLimits {
    /// 登録する書体の数（TTC は中の書体を 1 つずつ数える。壊れて飛ばした書体は数えない）
    pub faces: u32,
    /// 手間
    pub work: u64,
    /// 索引の確保（作る途中の山も同じ上限で数える）
    pub index_bytes: u64,
    // M5：版に入る頭打ち（書体ごと・入れ物ごと・字形ごと）はここに足さず、使うモジュールに定数で置く（determinism.md §8.1）
}

impl FontLimits {
    /// 既定の上限（requirements.md §2.10）。
    pub const DEFAULT: FontLimits = FontLimits { faces: 4096, work: 1 << 30, index_bytes: 64 << 20 };
}

impl Default for FontLimits {
    fn default() -> FontLimits {
        FontLimits::DEFAULT
    }
}
