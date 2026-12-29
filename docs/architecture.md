# 設計

段の分け方・型・公開の口。要件は `requirements.md`、値の規則は `determinism.md`。
ここに書いた方式は承認済み（ADR-26 ほか）。AAT は ADR-29・ADR-36・ADR-42、レビューで直した所は ADR-30〜44、M0 の詰めは ADR-45〜。変えるときは
`decisions.md` に追記してから変える。

この文書の言葉：**節**は XML と木の節（node）。文書の区切りは「§」で書く。**文字**は符号位置、**字形**はフォントの
グリフ。**パス**は path の幾何（塗りの部分パス＝subpath）。**組版の方式**は OpenType の方式と AAT の方式。

---

## 1. リポジトリの形

```text
Cargo.toml                    # workspace（resolver 3）。[workspace.lints]（`lints.workspace = true` で受け継ぐのは crates/sumie だけ）、profile
rust-toolchain.toml           # 1.99.0 に固定（Kura と同じ）
crates/sumie/                 # ライブラリ。本番の依存は libm だけ。publish = false
  clippy.toml                 # 厳しい規則（disallowed-methods・disallowed-types・disallowed-macros）。ライブラリだけにかかる
  src/
  tests/                      # 結合テスト（rules.rs・golden.rs・region.rs・stack.rs・limits.rs・alloc.rs …）
  goldens/                    # render-v<N>.jsonl・shape-v<N>.jsonl（凍結した版は追記だけ）・estimate.jsonl（D2）
crates/sumie-testkit/         # 試験の共通の道具（自前の ChaCha8・種つきの変異・照合の集まりの読み込み・確保を数える確保器の包み・
                              # 小さな書体の組み立て器 font_gen・文字の爆弾と計測の入力 text_bombs）。dev だけ
crates/sumie-tools/           # 照合・計測・生成の道具（本番に入らない。resvg =0.48.1 などに依存してよい）。clippy.toml は別のゆるいもの
fuzz/                         # cargo-fuzz（nightly。独立の workspace。段ができるまではライブラリの doc(hidden) の fuzzing の入り口を使う。ADR-50）
tests/svg/                    # 自作の試験の SVG（コミットする）
tests/fonts/                  # 試験用のフォント（写しを許すライセンスのもの・それに表を足して作ったもの。出どころと作り方の一覧つき）
corpus/                       # 照合の集まり（取り込んだ試験の SVG と実例の SVG（real/）。ADR-21・ADR-59）
scripts/                      # heavy.py（手元の重い仕事の入り口。ADR-269）・check-goldens-append-only.sh・verify.sh など
docs/
```

- ライブラリは 1 つのクレートにまとめ、中をモジュールで段に分ける（§2）。Kura が取り込む単位を 1 つにし、段の向きは
  `tests/rules.rs` で見張る
- 厳しい `clippy.toml` は `crates/sumie/` に置く（clippy はクレートの場所から上へ設定を探すので、根に置くと道具にもかかる）。
  ライブラリの結合テストのファイルは、頭で試験に要る口（`clippy::disallowed_methods`・`disallowed_macros`・
  `arithmetic_side_effects` など）を `allow` する（`allow-*-in-tests` の設定は unwrap・expect・panic・添字にしかない）
- 照合の道具と試験の共通の道具を別のクレートにするのは、resvg などの dev の依存がライブラリの `cargo test` に入らない
  ようにするため。ライブラリの dev 依存は、BLAKE3、`sumie-testkit`、確保を数える確保器のクレート（§5.1。allocation-counter。ADR-46）
  くらいにとどめる。ライブラリにも試験にも `unsafe` を書かない

---

## 2. 段の分け方

```text
SVG のバイト列 ─────────── estimate_parse（読む段と同じ道を同じ上限で走らせて、手間・確保の山・持ち続ける量を測る。ADR-70）
  │
  ▼ 段 1  XML（xml）
  │   バイト列の字句 → 節の配列。DTD の内部の実体を上限つきで展開。名前空間を解く
  ▼ 段 2  スタイル（css・style・values）
  │   style 要素と属性から規則を集め、要素ごとの指定の値を決める。値の字句（長さ・色・変形・パス…）を型にする
  ▼ 段 3  文書（doc）                    → Document（size・needs・report。estimate_build・build は tree に置く）
  │   ID の表・参照の解決・輪の検出・展開の数の勘定・switch・大きさ
  ▼ 段 4  木（tree・text・font・geom の一部）  → Tree（size・report。estimate・plan は plan に置く）
  │   use・marker の展開、計算した値（継承）、塗り・clip・mask・filter の解決、
  │   文字の組版と字形の輪郭（文字は木の中でパスになる。描く段はフォントを知らない）
  ▼ 段 5  計画（plan）                   → Plan（estimate_region・render・render_region）
  │   倍率から、平坦化した点・線の外形・破線・節ごとの画素の範囲・層の大きさ・一時の画像の積み上げの最大を決める
  ▼ 段 6  描画（raster・paint・filter・compose・render）
  │   セルの被覆 → 塗り → フィルタ・層の合成（範囲ごと）
  ▼
RGBA8（乗算済み）
```

モジュールの層（番号の大きい層は小さい層を使ってよい。小さい層は大きい層を知らない。`tests/rules.rs` が `use crate::`
の向きを見る）：

| 層 | モジュール |
|---|---|
| 0 基礎 | `math`・`fixed`・`mem`・`budget`・`cost`・`error`・`limits`（上限）・`cancel`（中止の印）・`report`・`unicode`（生成した表と、それで決まる字の区切り・分解と合成・大文字と小文字・双方向の段と順）・`pixmap`（画素の置き場と大きさ）・`image`（画像のデコーダの口と data: の URL の読み。ADR-172） |
| 1 幾何の型 | `geom`（変形・パス・平坦化・線の外形・破線・道の弧長。字句を知らない） |
| 2 読み取り | `xml` → `css` → `values`（`geom` の型を作る）→ `style` → `doc` |
| 3 フォントと文字 | `font` → `text` |
| 4 木 | `tree`（`impl Document` の `estimate_build`・`build` もここ） |
| 5 描画 | `raster` → `paint`（塗り・blend の式）→ `filter`（feBlend は `paint` の式を使う）→ `compose`（層・clip・mask・フィルタを当てる）→ `plan`（`impl Tree` の `estimate`・`plan` もここ）→ `render` |
| 6 公開の口 | `lib.rs`・`fuzzing`（ファズの入り口。`#[doc(hidden)]`。ADR-50） |

層 1〜5 の中は矢印の向きにだけ使う。層 0 の中は互いに使ってよい（順を決めない。`mem` が `budget`・`cost`・`error` を
使い、`budget` が `cancel` を使う）。`tests/rules.rs` の `LAYERS` が同じ表を持つ。

---

## 3. 公開の口

```rust
/// 描画器の識別子。値を変える変更で数を上げる（determinism.md §8）。開発中は 0、M7 で 1 に凍結する
pub const RENDERER: &str = "sumie-render/0";

// ---- 上限（requirements.md §2.10 の表と 1 対 1）----
pub struct Limits {                    // 読む・木を作る段。Document が写して持ち、build でも使う
    pub input_bytes: u64, pub expanded_bytes: u64, pub nodes: u64, pub depth: u32,
    pub instances: u64, pub estimate_work: u64, pub estimate_bytes: u64,
    pub parse_work: u64, pub parse_bytes: u64,      // 読む段の手間と確保のピーク
    pub build_work: u64, pub build_bytes: u64,      // 木を作る段の手間と確保のピーク
}
pub struct RenderLimits {              // 計画と描く段。Plan が写して持ち、render・render_region でも使う
    pub canvas_side: u32, pub canvas_pixels: u64, pub render_nodes: u64,
    pub estimate_work: u64, pub estimate_bytes: u64,
    pub plan_work: u64, pub plan_bytes: u64,        // 計画の手間と、Plan が持ち続ける量
    pub render_work: u64, pub temp_bytes: u64,      // 描く手間と、同時に生きる一時の画像
}
pub struct FontLimits {                // FontSet::new。登録する書体の数（飛ばした書体は数えない）・手間・索引の確保（作る途中の山も）
    pub faces: u32, pub work: u64, pub index_bytes: u64,
}

// ---- 読む ----
pub fn estimate_parse(svg: &[u8], opts: &ParseOptions<'_>, cancel: &dyn Cancel) -> Result<Estimate, Error>;
pub fn parse<'s>(svg: &'s [u8], opts: &ParseOptions<'_>, cancel: &dyn Cancel) -> Result<Document<'s>, Error>;

pub struct ParseOptions<'a> {          // 借りて受ける。Document は要る分を mem で写して数える
    pub limits: Limits,
    pub style: StyleDefaults<'a>,      // 値に効く（D1 の「読みの設定」）
}
pub struct StyleDefaults<'a> {         // 既定は const の StyleDefaults::USVG（std の確保の口を使わない）
    pub font_family: &'a str,          // 既定 "Times New Roman"（usvg と同じ）
    pub font_size: f64,                // 既定 12
    pub languages: &'a [&'a str],      // switch の systemLanguage。既定 ["en"]（usvg と同じ）。ロケールは読まない
    pub generic: GenericFamilies<'a>,  // 総称ごとの書体名の並び（FR-FO-04）
    pub fallback: &'a [&'a str],       // 代わりの書体の並び（FR-FO-05）
    pub fallback_ja: &'a [&'a str], pub fallback_zh_hans: &'a [&'a str],   // 言語ごとの代わりの並び（日本語・簡体・繁体・韓国語。
    pub fallback_zh_hant: &'a [&'a str], pub fallback_ko: &'a [&'a str],   // fallback より先。既定はすべて空）
    pub color_scheme: ColorScheme,     // @media の prefers-color-scheme（既定 Light。ADR-66 (2)）
}
pub struct GenericFamilies<'a> {       // 総称をこの並びに置き換える（ADR-219 (6)）。既定 GenericFamilies::USVG は名前 1 つずつ、system_ui と math は空（見つからない書体の扱い）
    pub serif: &'a [&'a str], pub sans_serif: &'a [&'a str], pub cursive: &'a [&'a str],
    pub fantasy: &'a [&'a str], pub monospace: &'a [&'a str],
    pub system_ui: &'a [&'a str],      // system-ui と BlinkMacSystemFont
    pub math: &'a [&'a str],           // macOS の Chrome は STIX Two Math
}
pub enum ColorScheme { Light, Dark }

// ---- 報告（FR-REP-03・04）----
impl Report {
    pub fn warnings(&self) -> impl ExactSizeIterator<Item = Warning> + '_;      // 位置の順（同じ位置は足した順、位置なしは最後。D2）
    pub fn unread_refs(&self) -> impl ExactSizeIterator<Item = UnreadRef<'_>> + '_;   // 位置の順
    pub fn fonts(&self) -> &[FaceId];                   // 文字を組むのに使った書体（FontSet::faces の順。版に入る）
    pub fn missing_chars(&self) -> &[MissingChar];      // どの書体にもなかった文字（符号位置の順。4,096 種類まで。版に入る）
    pub fn image_decoder(&self) -> Option<&str>;        // 使った画像のデコーダの識別子（版に入る）
}
pub struct MissingChar { pub c: char, pub count: u64 }                         // #[non_exhaustive]（欄はほかに詰め物だけ）
pub struct Warning { pub kind: WarningKind, pub position: Option<u64> }        // #[non_exhaustive]
pub struct UnreadRef<'a> { pub href: &'a [u8], pub position: u64 }            // #[non_exhaustive]
pub enum WarningKind { UnknownElement, InvalidValue, AtRule, ReferenceCycle, InvalidSelector, …, BrokenImage,   // 壊れた画像（ADR-180）
    BrokenGlyph, ShapingLimit, UnsupportedScript }     // M5 の文字の単位が載せる（ADR-34・ADR-14 (5)）

impl<'s> Document<'s> {
    pub fn size(&self) -> Option<Size>;                 // ユーザー単位の幅・高さ（None は中身で決まる＝木が要る。ADR-63 (3)）
    pub fn pixel_size(&self, scale: f64) -> Result<Option<PixelSize>, Error>;
    pub fn needs(&self) -> Needs;                       // 文字があるか・描く木に入りうる <image> の種類（§3.1）
    pub fn report(&self) -> &Report;                    // この段までの警告・読まなかった参照
    pub fn estimate_build(&self, res: &Resources<'_>, cancel: &dyn Cancel) -> Result<Estimate, Error>;   // M3 から画像のデコーダ（ADR-172）、M5 から文字（実際に組む。§4.4）
    pub fn build(&self, res: &Resources<'_>, cancel: &dyn Cancel) -> Result<Tree, Error>;
}
#[non_exhaustive]                                      // 外では Resources::NONE・with_images・with_fonts・default で作り、もう片方を
                                                       // and_images・and_fonts で継ぎ足す
pub struct Resources<'a> {                             // 層 4 の tree::resources に置く（font の型を持つため）
    pub fonts: Option<&'a FontSet>,                    // ないか、書体が 1 つもなければ、文字のある文書は Unsupported（TextWithoutFonts）。
                                                       // あれば描ける
    pub images: Option<&'a dyn ImageDecoder>,          // なければ <image> は Unsupported（ADR-16・FR-IMG-01。href が # で始まるものは壊れた画像の警告：ADR-180）
}

// ---- フォント（ADR-23・ADR-34・ADR-40）----
pub type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;           // 中身は共有で受け、写さない（Kura の mmap をそのまま）
pub struct FontSource { pub key: FontKey, pub data: FontBytes }     // TTC は中の書体をすべて登録する
pub struct FontKey(pub [u8; 32]);                                    // 呼び手の鍵（Kura はファイルの BLAKE3）
impl FontSet {                                                       // 'static。Send + Sync。作ったあと変わらない
    pub fn new(sources: &[FontSource], limits: &FontLimits, cancel: &dyn Cancel) -> Result<FontSet, Error>;
    pub fn faces(&self) -> &[FaceId];                  // 登録した書体の並び（鍵と書体の番号）。呼び手は集まり全体のダイジェストを作れる
    pub fn report(&self) -> &FontSetReport;            // 飛ばした書体
    pub fn is_empty(&self) -> bool;                    // 登録した書体が 1 つもない（渡したものがすべて壊れていても真）
    pub fn held_bytes(&self) -> u64;                   // 持ち続ける量（渡されたバイト列そのものは含めない）
}
pub struct FaceId { pub key: FontKey, pub index: u32 }               // index は TTC の中の番号（TTC でなければ 0）
impl FontSetReport { pub fn skipped(&self) -> impl ExactSizeIterator<Item = SkippedFace> + '_; }   // 渡した順
pub struct SkippedFace { pub key: FontKey, pub index: Option<u32>, pub reason: SkipReason }         // #[non_exhaustive]
pub enum SkipReason { NotAFont, EmptyCollection, BrokenFace, TooManyFaces, TruncatedCollection }    // #[non_exhaustive]

// ---- 画像（ADR-16。M3 で作る）----
pub trait ImageDecoder: Sync {
    fn id(&self) -> &str;                               // 版に入る報告の識別子（例：Kura の "png-rs-dec/1"）
    fn size(&self, mime: &str, data: &[u8]) -> Result<PixelSize, ImageError>;   // estimate_build が使う
    fn decode(&self, mime: &str, data: &[u8], out: &mut PixmapMut<'_>) -> Result<(), ImageError>;  // RGBA8 乗算済み
}
pub enum ImageError { Unsupported, Invalid, Limit }    // Unsupported（ImageFormat）・Limit（ImageDecoder）に移す。Invalid は描かずに警告（BrokenImage）。位置は <image>（ADR-172 (2)・ADR-180）
// PixmapMut・PixelSize は層 0 の pixmap に置く（デコーダの出力に使う）。PixmapMut::stride・row_mut でデコーダが書く
// デコーダの中の手間・確保・中止は呼び手の責め（勘定の外。FR-LIM-05）。出力のバッファはこちらで確保して数える
// data: の URL の base64 は自前で解く。拡大縮小は自前で決定的に（preserveAspectRatio・image-rendering）

// ---- 描く（ADR-38）----
pub struct RenderOptions { pub scale: f64, pub limits: RenderLimits }
impl Tree {                                             // 'static。Send + Sync。作ったあと変わらない
    pub fn size(&self) -> Size;
    pub fn pixel_size(&self, scale: f64) -> Result<PixelSize, Error>;
    pub fn report(&self) -> &Report;
    pub fn held_bytes(&self) -> u64;                    // 木が持ち続ける量（Kura の held_bytes に当たる）
    pub fn estimate(&self, opts: &RenderOptions, cancel: &dyn Cancel) -> Result<RenderEstimate, Error>;
    pub fn plan(&self, opts: &RenderOptions, cancel: &dyn Cancel) -> Result<Plan, Error>;
    pub fn render(&self, opts: &RenderOptions, out: &mut PixmapMut<'_>, cancel: &dyn Cancel) -> Result<(), Error>;  // plan して全体を描く
}
pub struct RenderEstimate { pub plan: Estimate, pub render: Estimate }   // 計画（Plan が持ち続ける分）と、全体を 1 度描く分
impl Plan {                                             // 'static。Send + Sync。作ったあと変わらない。作ったときの RenderLimits を持つ
    pub fn held_bytes(&self) -> u64;
    pub fn estimate_region(&self, rect: PixelRect, cancel: &dyn Cancel) -> Result<Estimate, Error>;
    pub fn render(&self, out: &mut PixmapMut<'_>, cancel: &dyn Cancel) -> Result<(), Error>;
    pub fn render_region(&self, rect: PixelRect, out: &mut PixmapMut<'_>, cancel: &dyn Cancel) -> Result<(), Error>;  // ADR-13
}
pub struct PixmapMut<'a> { /* data: &'a mut [u8], width, height, stride（行のバイト数）。RGBA8 乗算済み */ }

// ---- 見積もり・中止・誤り ----
pub struct Estimate {
    pub work: u64,          // 手間（1 単位 ≈ 1 ns。FR-LIM-04）
    pub peak_bytes: u64,    // その段で同時に生きる確保の最大（出力のバッファを除く）
    pub result_bytes: u64,  // その段の結果が持ち続ける量（Document・Tree・Plan。描く段は 0）
}
pub trait Cancel: Sync { fn cancelled(&self) -> bool; }
impl Cancel for core::sync::atomic::AtomicBool { /* Relaxed で読む */ }
pub struct Never;  impl Cancel for Never { /* いつも偽 */ }

#[non_exhaustive]
pub enum Error {
    Limit(LimitError),           // { resource: Resource, needed: u64, allowed: u64, stage: Stage }
    Cancelled,
    Unsupported(Unsupported),    // { feature: Feature, position: Option<u64> }
    Invalid(Invalid),            // { reason: InvalidReason, position: Option<u64> }。呼び手の誤り（倍率・バッファ・範囲）は
                                 //   InvalidReason::Argument（位置なし）
}
```

- Kura の今の見積もりの口（`Plan::Tree`・`Plan::Render`）に当たるのは `estimate_build` と `Tree::estimate`。Kura はフックを
  渡す代わりに、段ごとに見積もりを読んで予算を確保してから次の段を呼ぶ（待つのは呼び手の側。ライブラリは待たない）
- 見積もりの関数は、値を変えない決定的な関数。中で要る小さな確保と手間は、上限の「見積もりの手間」の中で数え、中止の印も見る。
  その段の本物の道を走らせる見積もりだけは違う：読む段の全体は `parse_work`・`parse_bytes` で払い、`estimate_build` の文字を組む分は、
  手間を `build_work` で、確保を `estimate_bytes` で払う（見積もりは、呼び手がメモリを予約する前に走る。手間は途中で止められるが、
  取った確保は戻せない）。`Tree::estimate` の文字の分も同じで、字の型を作る手間を `plan_work` で、確保を `estimate_bytes` で払う
  （§6.1。確保は、図形の分と文字の分をそれぞれこの上限で数えるので、合わせて 2 倍まで）。範囲の見積もりが字を 1 つずつ見る手間（と、細い線の
  区間・辺を見る手間）は、図形の項目を見る手間と一緒に `estimate_work` で払う
- 読む段は 1 本の道（XML を数える → XML の節を作る → `<style>` を規則の並びに読む → 条件を照らしてカスケードする → 報告）で、
  道の全体を `parse_work`・`parse_bytes` を上限にした 1 つの `Budget` で払う。`estimate_parse` は同じ道を同じ上限で走らせ、
  払った手間・確保の山・持ち続ける量を返す（見積もりは実際とぴったり同じ）。`parse` は同じ道を 1 度走らせて結果を持つ。
  同じ道なので 2 つは同じ誤りを返し（D2）、`estimate_parse` が通れば `parse` も通る（確保器の失敗と中止を除く。ADR-70）。
  ほかの見積もりの口（`estimate_build`・`Tree::estimate`・`Plan::estimate_region`）は「その口に当たる段を呼んだときの全体」を返す：
  `build`・`plan`・`render_region` は、始めに自分の見積もりをもう 1 度走らせてから本体に入るので、返す手間は、見積もり自身の手間と本体の手間の和
  （文字の多い文書では、2 つはほぼ同じ大きさ。図形だけでも、計画の見積もりは本体の数割ある）。上限（`build_work`・`plan_work`・
  `render_work`）と比べるのも、段の `Budget` の上限にするのも、本体の手間だけなので、返った値が上限を超えていても断らない（計画の手間は、`plan_work` の 2 倍と
  `estimate_work` の和まで大きくなりうる。既定の上限なら、`plan_work` の約 2 倍）。
  上限との比べは中で済んでいるので、呼び手は返った値を上限と比べ直さない（比べると、描ける文書を断る）。
  `RenderEstimate.render` に足すのは、どの範囲でも見積もり自身の手間がこれ以下になる値
- 段に入るときは「見積もり ≤ 上限」を欄ごとに確かめ、`Budget` の上限には見積もりの値を入れる（§5.1。ADR-39）。Kura は
  `RenderEstimate.plan` を共有の分（`shared`）、`Plan::estimate_region` を範囲ごとの作業領域（`per_task`）として予算にできる
- `Document<'s>` は入力を借りる（名前・値を写さない）。`Tree`・`Plan`・`FontSet` は何も借りない（字形の輪郭は木に写す。
  フォントのバイト列は `Arc` で共有する）ので、Kura は木と計画とフォントの集まりを持っておいて、タイルを何度でも、
  複数のスレッドで同時に描ける
- 出力は乗算済み。Kura はストレートに戻す式を自分の側で凍結する（determinism.md §1.4）
- 列挙の型（`Resource`・`Feature`・`InvalidReason`・`Stage`・`WarningKind`・`SkipReason`・`ColorScheme`・`ImageError`）と、返すだけの
  構造体（`Warning`・`UnreadRef`・`MissingChar`・`SkippedFace`）は `#[non_exhaustive]` にする。呼び手が作る設定の構造体（`ParseOptions`・`StyleDefaults`・
  `Limits`）は `..DEFAULT` で書けるように付けない

### 3.1 形と、誤りを決める段（ADR-37）

Kura の「形」（値を描かずに大きさなどを読む。今の Kura は usvg で木を作り、描く前の資源の見積もり `check_render` まで通す）
に当たるのは、`parse` → `estimate_build` → `build` → `Tree::estimate`。形を通ったものは、同じ上限・同じ資源・同じ倍率なら、
`plan`・`render` で `Limit`・`Unsupported` にならない（確保の失敗と中止を除く）。範囲が全体に含まれるなら、
`Plan::estimate_region` は `RenderEstimate.render` を超えない（Kura がタイルで描いても形の約束が保てる。試験で確かめる）。
この約束は普通の入力（照合の集まり・実例・Kura の遅い入力）で守る。上限を狙って作った入力（極端な倍率・極小の破線・巨大な
半径など）では、形を通っても `plan`・`render` が `Limit` で安全に断りうる（その段の上限は見積もりの値なので、確保も手間も
上限を超えない。決定的なので D2 は保つ。ADR-100 (5)）。
大きさだけなら `parse` → `pixel_size` で足りる。ただし viewBox も幅・高さもない（か %）文書は、usvg と同じく中身の外接矩形の
右下を大きさにする（FR-OUT-01・ADR-58 (1)）ので、木を作るまで大きさが決まらない。`Document::size`・`pixel_size` はそれを
「中身で決まる（木が要る）」として `None` を返し（ADR-63 (3)）、大きさは `Tree::size`・`pixel_size` から読む。Kura の形は
もともと木まで作るので、Kura の側の手間は変わらない。

`Document::needs` の画像は「描く木に入りうる `<image>`」：参照の辺（§4.3）でたどれるものを保守的に数え、参照されない `defs`・
`display: none` の部分木・通らない `switch` の枝の中のものは除く（今の Kura は usvg が実際に解いた `<image>` だけで断るので、
これらは描ける。M1 で usvg が実際に解いた `<image>` と照らす。ADR-63 (1)）。根の svg の `display: none` と偽の条件は除く理由に
しない（根は描く。ADR-102 (1)）。feImage の画像は、描く要素の filter の並びが指す filter の直下のものだけを数え、feImage 自身の
display と条件は除く理由にしない（Chrome と同じ。use などで指した filter・feImage は描かないので数えない。ADR-203）。文字は
要素の有無で決める（Kura と同じ）。

| 誤り | 決まる段 |
|---|---|
| 入力のバイト数・符号化・svgz・DTD のパラメタ実体と外部の実体・XML の整形式 | `estimate_parse`・`parse` |
| 実体の展開・節の数・深さ・読む手間 | `estimate_parse`（読む段の道を走らせて測る。ADR-70）・`parse` |
| `<image>` があるのにデコーダがない（href が `#` で始まるものを除く：壊れた画像の警告。ADR-180）・`data:image/svg+xml` | `parse` で `Document::needs` に載り、`estimate_build` が `Unsupported` を返す |
| 文字があるのに、フォントの集まりを渡していないか空 | 同上 |
| 展開の数・木を作る手間（組版を含む）・木を作る確保 | `estimate_build` |
| まだ描かない機能（`NotYet`）：文字の書き方（§4.4 の「断る所」） | 描く木に直に入る文字は `estimate_build`、使われる pattern・marker・feImage の参照先の中の文字は `build` |
| まだ描かない機能（`NotYet`）：図形・効果 | `build` |
| キャンバスの大きさ・描く節の数・一時の画像・計画と描く手間 | `Tree::estimate` |

---

## 4. 段ごとの表し方

### 4.1 XML（段 1）

- 節は 1 本の `Frozen<Node>`（`mem` の入れ物。§5.1）に行きがけの順で並べ、番号（u32）で指す。`Node { kind, ns, flags,
  parent, first_child, next_sibling, local: 範囲, attrs: 範囲, text: 範囲, pos }`
- 文字の節と属性の値は、実体を展開して空白を決めたあとの形で 1 本のバイト列（文字の置き場）に詰め、範囲で指す。
  展開しない値は入力を借りる
- 名前は名前空間の種類（u8：なし・SVG・XLink・XML・そのほか）と局所名（入力の範囲）。「そのほか」は URI を持たない。
  既知の名前を整数にするのは style の段で行う
- ATTLIST の既定の属性値は、名前空間を解く前に書いていない属性として足す（ADR-67 (7)・ADR-69 (2)(3)）
- 隣り合う文字と CDATA は別の節のまま持つ（roxmltree はまとめる。文字の段は続く文字の節を続けて読む。ADR-69 (7)）
- 木をたどるのは `first_child`・`next_sibling`・`parent` の鎖で行う（行きがけの順のたどりは積み上げすら要らない）
- 走査はバイト列の上の位置で進め、どの枝も必ず 1 バイト以上進む（`tests/rules.rs` では見られないので、ファズと
  「すべての 3 バイトの並び」のテストで確かめる）
- 空白は XML の空白（#x20・#x9・#xD・#xA）だけ。std の `trim`・`is_whitespace` は使わない（determinism.md §4.3）
- 2 つの段で読む：数える段が整形式・名前空間・属性の重なり・実体を確かめて、節・属性・
  文字の置き場の数と作る段の手間を数え、作る段が数えた容量を最初に取って同じ歩きで節を作る（歩きの手間と確保は 2 つの段で
  同じ）。読むバイトは 1 バイト 1 単位で、読む前に塊ずつ払う（`ScanMeter`）
- 整形式の厳しさは roxmltree 0.21.1（resvg の中）に合わせる（ADR-65）。照らしは `sumie-tools wellformed`（§10）

### 4.2 スタイル（段 2）

- CSS は CSS Syntax Level 3 の字句の部分集合を自作する。規則は `(セレクタ, 宣言の範囲, 詳細度, 順)` の並び
- セレクタの範囲は Selectors 3 の全部と、Selectors 4 の `:is()`・`:where()`・`:not()`・`:lang()`・属性の印（FR-ST-07・
  ADR-66 (1)）。後ろの兄弟を見る構造の擬似クラス（`:last-child`・`:nth-last-child()`・`:only-child`・`*-of-type` の後ろの側）は、
  作り終えた節の配列から兄弟の数（要素の兄弟の数と、同じ型の兄弟の数）を照合の前に数えておくので、照合は行きがけに 1 度流す
  だけで決まる。`:is()` などの中の複合のセレクタは、同じ要素の旗として外の部分より先に決める。`:has()` は当てない（警告）
- セレクタの照合は、文書を行きがけの順に 1 度流しながら、セレクタの部分（複合のセレクタ）ごとの旗で行う（ADR-41）。
  要素 e で「部分 1〜k が当たり、部分 k が e に当たる」を `M[e][k]` とし、結合子ごとに次の旗から決める：
  - 子孫：祖先のどれかで `M[·][k-1]` が立っているか（親から受け継ぐ旗。深さごとの積み上げで持つ）
  - 子：親の `M[親][k-1]`
  - 直後の兄弟：直前の兄弟の `M[兄][k-1]`
  - 後の兄弟：前の兄弟のどれかで `M[·][k-1]` が立っているか（兄弟の並びで受け継ぐ旗）
  - 要素ごとの仕事は「セレクタの部分の数の合計」で、合計は「部分の数の合計 × 要素の数」。後戻りがなく、どう結合子を
    混ぜても爆発しない。複合ごと・単純な選択子ごとに払い、属性を探す走査は属性ごとに払う。要素の id・class・言語・
    `:link`・`:empty` は使うときだけ要素ごとに 1 度だけ求める。複合ごとに、当たる要素が必ず持つ鍵（id・class・型）を決めて
    索引にし、要素ごとに「鍵のない複合」と「要素の id・class・局所名を鍵にする複合」だけを番号の順に照らす。規則は、当たった
    右端の複合から引く（すべての規則を回らない。ADR-75 (1)）
- 見積もりは読む段の道をそのまま走らせて測る（ADR-70）。実体から来る CSS（`<style>&css;</style>`・`style="&s;"`）も、
  展開した `<style>` の中身と属性の値を読む
- 宣言を要素に当てる手間は「当たった規則の宣言の数の和」と、プロパティの欄を要素ごとに書き出す手間で、§5.2 の表に入れる
- `@media`・`@supports`・`<style media>` の条件は css が読むだけで、style の段が照らす（設定 `ParseOptions` とプロパティの表が
  そこにある。ADR-68 (4)）
- 要素ごとの指定の値は `(PropertyId, 値)` の並べた `MVec`。計算した値は全要素には持たず、木を作る段で行きがけの順に
  たどりながら「深さごとの計算した値」の積み上げで求める。1 つの要素の計算した値は `style::computed::compute`（親の計算
  した値と指定の値から。`currentColor` は計算した値でも `currentColor` のまま受け継ぎ、使うときに要素の `color` で解く。
  長さは要素の文字の大きさ・最も近い表示の領域・文書の大きさで解く）、文書の木のたどり方（根からの変形・表示の領域・
  描く木に入るか）は `doc::walk`（M1 は照合の道具と試験から使い、M2 で use の展開を足して木を作る段が使う）
- 文字だけに効くプロパティは、表を分けて持つ（`props::TEXT_PROPS`。番号は `PROPS` の続き）。値の確かめと読みは `style::text`、
  計算した値は `style::text_values::text_values`（1 つの要素の値 `TextValues`。親の値と指定から）。`text` には、受け継ぎより強い
  既定の規則がある（`white-space-collapse: collapse`・`text-wrap-mode: nowrap`）ので、祖先の `white-space`・`xml:space` は
  `text` に届かない（Chrome と同じ）
- rect・image の論理の大きさ（`inline-size`・`block-size`）は、カスケードが物理の `width`・`height` と 1 つの組として勝ちを
  決める。縦書きでは組が入れ替わるので、論理の大きさを書いた要素だけ、縦書きのときの勝ちも `Styles` に持つ（書字の向きは
  計算した値で決まるので、どちらを使うかは `style::computed` が選ぶ）
- 継承の文脈：use の中身だけは use の文脈で継承する。pattern・marker・clipPath・mask・symbol（use から参照されたときを除く）・
  filter の中身は、参照した要素でなく、自分の祖先から継承する（SVG の規則）
- カスタムプロパティと `var()`（M7 の単位 V。`style::subst`）：どの宣言が勝つかは `var()` の中身に依らないので、カスケードはそのまま
  流し、`var()` のある宣言は「展開待ち」として置く。そのあとの展開の段が、文書の順に 1 度たどって、名前ごとの今の値の表（足した分
  だけを戻す記録つき）で要素ごとにカスタムプロパティを解き（輪は強く結ばれた組の全部が壊れる）、展開した値の形を確かめて、勝った
  宣言の表を書き直す。展開した文字の置き場は `Styles` が持ち、もとの文字の 1 続きの範囲で済む値は写さない。`var()` のない文書は
  この段に入らない。CSS のプロパティでない長さの属性（`style::subst::attrs`）は、節の指定の後ろに属性の番号の行を足す（文字の位置の並びは項ごとに
  1 行。`use` の `width`・`height` は、参照先の要素に入った組で解く）。展開した値がプロパティの形に合わなければ、sumie が読まない部分を
  同じ型の読める値に置き換えて確かめ直し、読まないだけの値か壊れた値かを分ける（`style::valid::late`）。`use` の
  中身（`style::subst::copies`）は、参照先に `var()` があり、受け継ぐ組が書いた場所と違うときだけ、指定の並びの写しを影の木と
  同じ形で作る（写した節は `Limits::instances` で抑える。いまの道の上にある参照先は写さない）。
  展開した `clip-path`・`mask`・`filter` の並びは、種類と参照先が同じなら 1 つにまとめる（`doc::refs`。使う回数の 2 乗の辺を張らない）。根の `width`・`height` が `var()` の文書は、
  表示の領域を 0 × 0 とみて文書の全体を 1 度照らし、根だけを展開して大きさを決めてから（`doc::size`）、ふつうのカスケードを流す
  （照らす手間を 2 度払う）。`var()` があるかの印は、属性の値を読むバイトのついでに付ける（`xml::lex` の `CallMarks`。`(` の直前の
  名前を escape を解いて照らす。1 度に見る字数は値の長さに依らないので、手間は足さない。参照を解いて置き場に書いた値と
  ATTLIST の既定の値は、解いたあとにもう 1 度走査する（`value_calls`）：バイトの手間は解くときに払ってあるので払わず、塊ごとに
  `Budget::poll` で中止の印だけを見る）
- 数学の関数（M7 の単位 K。`values::calc`）：値は字句のまま持ち、使う所で、値を読む口（`values::Values`）が 1 度に計算する。値の木は
  作らず、入れ子は明示の積み上げ（かっこも数えて 100 段まで）。途中の値は型（長さ・角度・時間・周波数・解像度の指数）と、割合の混ざった
  長さの「px と割合の組」・それを基準で数にした値を並べて持ち、組で書けない式には印（`SPLIT`）を付ける。口を作るときに文脈
  （`values::MathAt`：em や vw を px にする口・割合の基準・単位のない数を受けるか）を渡した所だけが計算し、答えが範囲の外なら端に切る。
  - 受け継ぐ長さ（`stroke-width`・`stroke-dashoffset`・字の間・語の間）は組のまま受け継ぎ、使う要素の基準で解く。破線は、数学の関数のある
    宣言だけ、線を描く要素ごとに計算した並びを木に置く。グラデーションと pattern の長さは式の場所だけを持ち、`href` の鎖を重ねた
    あと、塗りが指した要素の文脈で 1 度計算する
  - 見積もり：数学の関数があるか（`xml::lex::CALL_MATH`。`(` の前の名前で見る）を読む段が印にし、ある文書だけ、木を作る段の値の
    1 バイトの重みと積み上げの確保を足す
- use の中身の影の木（ADR-114 (8)。`style::shadow`）：文脈で当たり方の変わる規則（結合子か、兄弟の位置・`:root`・`:empty`・
  `:lang()` の擬似クラス）があるときだけ、読む段が use の参照先ごとに部分木を影の木として照らし直して `Styles` に持つ（照合の
  索引は 1 度だけ作り、範囲ごとに流す。影の根は親も兄弟もない影の根の子。影の木に残らない要素は部分木ごと飛ばす：
  `css::matcher::kept_in_use_shadow`。refs は switch の選び方を影の木用にもう 1 つ持ち（`HIDDEN_SWITCH_USE`）、たどる段は
  use の中身でそちらを使い、残らない要素を描かない）。`:lang()` があれば、影の根は参照先と「use の側から受け継ぐ言語の
  属性の値（同じ値の属性は 1 つの代表）」の組ごと（文書の use から始めて、組ごとに 1 度だけ部分木の use を見て入れ子の組を
  足す）。use ごとに、
  use のいる文脈から中身の影の根を引く表を持ち、たどる段は use の中身で影の木の指定の値を使う（引く手間は木を作る段の
  見積もりで use ごとに数える）。参照の辺・展開の数・木を作る段の重み（宣言の数・バイト・`d`）・要るもの（display・
  content-visibility）・宣言の鍵は、文書と、節を含むどの影の木の文脈の値でも足りるように数える（辺と参照は和で重ねずに、
  属性の値は節ごとに 1 度だけ引き、重みは文脈ごとの大きい方、隠れるのはどの文脈でも隠れるとき）。影の木では `@layer` の
  順を見ず、詳細度と書いた順だけで決める（Chrome と同じ）。当たり方の変わる規則がなく、層の強さの違う規則が 2 つ以上あるだけの
  文書は、どの写しでも同じ値なので、外側の参照先だけを影の根にし、入れ子の参照先は外側の根の表を使う（`refs::layer_plan`。参照先
  ごとに持つと、入れ子の深さ × 節の手間になる。このときは、参照先から残る要素だけをたどって届く節だけを照らす：影の木に残らない要素の
  中にも参照先がありうる）。影の木の照合は壊れた値の警告を出さず（文書の照合で確かめた）、
  箱のプロパティの警告だけを文書の警告に重ねずに足す

### 4.3 文書（段 3）

- ID の表は `mem::SortedMap<名前, NodeId>`（並べた `MVec` と自前の `lower_bound`。同じ id は文書の順で最初の要素。FR-ST-13・
  ADR-66 (5)）
- 参照の辺（保守的に作る。輪を見落とさない側に倒す。辺の数は要素の数に比例する）：
  - 要素 → 子（参照先の中身を描くと子を描くので、pattern → 中身の rect のような辺もこれで張られる）
  - use・feImage の href、href の鎖（gradient・pattern・textPath。filter の href はたどらない：Chrome と同じ。ADR-198 (4)(g)・ADR-200 (4)）
  - `tref` の href には辺を張らない（Chrome は `tref` を描かない）
  - 受け継がない `url(#)`（clip-path・mask・filter）：その要素から参照先へ
  - 受け継ぐ `url(#)`（fill・stroke・marker-start・marker-mid・marker-end など。属性・style 属性・当たる CSS の規則から拾う）：
    行きがけの順に、受け継ぐプロパティごとの「最も近い祖先の指定」を深さごとの積み上げで持ち、塗る要素（図形・文字。文字の
    中の `a` も）と
    use・feImage（中身が use の文脈で継承しうるので、塗る要素とみなす）から、その計算した参照へ辺を張る。要素ごとの辺は
    受け継ぐプロパティの数（定数）以下（影の木の文脈がある文書では、文脈の値の和。写しに現れない要素は、その文脈の辺を
    持たない）
  - clipPath の中の図形は形だけを使うので、塗りと線の辺を張らない。中が絵としても使われうるとき（use・feImage がその中を
    指す・中に pattern・mask・marker がある。本当に描くかは見ない）は、その部分木の塗りと線の辺を足す（`refs::restore_held`。
    張り漏らすと pattern の塗りが黙って消える）。足した文書では、まず足す前の図の輪を、足さない文書と同じに取り除き、次に足した
    辺を通る輪を取り除く。2 度目の取り除きと展開の数えでは、節を「絵」と「切り抜きの形」の 2 つの見方に分ける（`refs::Views`）：
    clipPath から入った中は形で、形から use の先へは形のまま、ほかの参照の先は絵として入り、形の塗りと線はたどらない。分けないと、
    同じ図形を絵にも形にも使うだけの文書が輪に見える。形の marker・mask・filter も切り抜きには効かないが、Chrome は輪とみることが
    ある（mask と filter は書いた順による）ので、たどる（輪なら切って警告するか、断る。木を作る段は使わないので、数えは多めになる）
  - 例：`<g fill="url(#p)"><pattern id="p"><rect/></pattern></g>` は、rect（中身は自分の祖先から継承）→ p → rect の輪になる
  - `filter="inherit"` で `use` から受け継いだ filter は、中身の要素が辺を持たない。輪として切るかは、辺を持つ要素（`use` の側）で
    1 度だけ見て、値と一緒に受け継ぐ（ADR-247 (1)）
  - 輪は強連結成分（Tarjan。明示の積み上げ）で見つけ、輪のある成分の中の、文書の順に後ろ向きの参照の辺（子の辺はいつも
    前向き）と、受け継がない参照の並びの節に入る辺を取り除く（1 度の歩き。取り除く辺はどれももとの図の輪の上にある。
    ADR-82 (2)）。参照先の種類の合わない辺は張らない（ADR-80 (4)）。取り除いた辺は use の文脈では輪でないことがあり、M2 の
    木を作る段は文脈で確かめて、取り除いた参照の先を 1 段だけ描き直す（その中でまた取り除いた参照に当たったら描かない）。
    展開の数は 2 度数え（1 度目は取り除いた辺を飛ばし、2 度目は取り除いた辺の先を 1 度目の数で足す）、`needs` は取り除いた
    辺もたどる（ADR-86 (1)）。行き先が自分か祖先で、その間に参照の辺で入る節がない本当の輪は、M2 も描かないので足さない
    （ADR-87 (1)）
- 展開の数：輪になる参照を取り除いたあと（FR-CO-05）の辺には輪がないので、帰りがけの順に「展開したあとの要素の数」を
  飽和の足し算で求め、木を作る前に上限と比べる（展開してから数えない）。clip・mask のように参照ごとに中身を写すものも、
  この数に入れる（pattern の中身は型紙として 1 度だけ作り、計画がタイルに描く：ADR-148。数えは今も参照ごとで、緩い。G で
  直す）。子を描かない入れ物（`defs`・`symbol`・`pattern`・`marker`・
  `clipPath`・`mask`・グラデーション・`filter` など）の中身は、参照の辺で入ったときだけ数える（木を作る段も参照された
  ものだけを展開する。`defs` の中の use の鎖を n² に数えない。グラデーションは参照に依らずに文書の位置で 1 度ずつたどり、
  stop と入れ子のグラデーションだけを集めて何も展開しない：ADR-142 (1)。輪を探す図にもグラデーションの子の辺を張らない：
  ADR-144）。use・feImage の中身は use の文脈で受け継ぐので、節ごとに
  「その節の塗りを使う要素の数・marker を付ける要素の数・受け継がない参照を `inherit` の鎖で受け取る要素の数」も求め、
  use から出る塗りの辺・marker の辺・並びの辺はその数の倍で数える。marker の中の `context-fill` は marker を付けた要素の
  塗りを使うので、塗りの参照先はその数（marker の中の塗る要素は fill と stroke の両方で使えるので 2 倍）の倍で数える
  （marker の中から使われる pattern・mask・clipPath・filter の中身には文脈の要素がない。Chrome と同じ。ADR-87 (4)）。
  塗りの倍率に子は入れない（子は自分の辺で数える）。use から付く marker の中の `context-fill` は中身の要素が自分で持つ
  塗りも使うので、marker を付ける要素の自分の塗りの参照先の数の和も数える（ADR-81 (1)・ADR-82 (1)・ADR-84 (1)・
  ADR-86 (2)(3)。素朴に展開した数と乱数の文書で照らす試験がある）
- 文字のたどり（`doc::textflow`）：木を作る段は `walk_build` でたどり、描く `text` ごとに `text_flow` を呼んで、字の並び
  （`FlowChar`：符号位置・要素・文字の節の頭か）、要素の並び（`FlowElem`：字の範囲・`x`・`y`・`dx`・`dy`・`rotate` の並び・
  `textLength`・計算した値の番号）、計算した値の表を得る。空白のまとめ（要素の境をまたぐ）・`text-transform`・長さの解きは
  ここまでに済ませ、位置を字に割り当てる仕事は L が持つ。M6 の機能（textPath・装飾・基線・縦書き・右から左）は
  値を持つだけで、断るのは木を作る段（§4.4 の「断る所」）。大きさの決まらない文書の vw などの解けない長さは `TextFlow::unsure` に
  印を残し、変形の解けない要素と同じに断る。箱のない `tspan`（`display: contents`）の直の字は、塗り・線・不透明度・飾りの線・基準線を
  箱のある祖先から（`FlowElem::style`・`boxed`）、可視とほかの文字の値を自分から取る（`FlowElem::visible`・`values`）。
  基準線（`dominant-baseline`・`alignment-baseline`・`baseline-shift`）は、箱のある要素ごとに決めた形で受け継ぐ
  （`TextValues::settle`。箱のない `g` に書いた飾りの線も、中の要素が
  `text-decoration: inherit` で受けない限り、中の `text` へ届かない）。まとめる空白だけの文字の節は、同じ箱の中で
  空白で終わる文字の節のすぐ後ろにあれば、ないのと同じ（`FlowWalk::tail`）。
  1 つの `text` の仕事は、中身の節・字・位置の並び・指定の値のバイトの数に比例する（`use` の写しは、写しごとに同じだけかかる）。
  文字の段が読む属性（`lang`・`xml:space`・位置の並びなど）の場所は、カスケードのあとに文書で 1 度だけ集める
  （`style::text_values::TextAttrTable`。写しや字の節の数だけ属性をなめ直さない）
- 型紙の中の `text` の写しの上限のために、読む段の重みに「文字の節の数 ＋ `text` の中の tspan・textPath・`a` の数 ＋ 1」を持つ
  （`doc::weights::text_parts`）
- ここまでで `estimate_build` が返せる：展開の数・パスの量・文字を組む手間（木を作る段と同じ関数で実際に組んで数える。§4.4）

### 4.4 木（段 4）

- 描く木の節は 1 本の `Frozen` の配列（§5.1）。`Group { transform, opacity, blend, isolate, clip, mask, filters,
  children: 範囲 }`・`Path { geometry: PathId, fill, stroke, paint_order, anti_alias, bbox }`・`Image`（呼び手のデコーダで
  読んだもの。ADR-16）
  - M3 の C1 の形（ADR-118）：描くパスの節の平らな並び（`PathNode`。変形は根までを掛けたもの）と、層に描く群の表
    `Group { first, end, opacity, transform, blend, isolate }`（節の番号の範囲。入れ子の範囲で、始まりの順。`transform` は
    群の中身の座標系。ADR-119 (4)・ADR-120 (2)）。群の入れ子の深さの上限
    （`group_depth`）と、根の要素の群の外の混ぜ方の印（`root_blend`）も持つ
  - M3 の C2 の形（ADR-123）：参照される clipPath・mask の中身は「型紙」（`Template`：節と群の範囲・単位・mask の領域）として、
    文書の位置で 1 度だけ作る（節と群は同じ置き場で、`owner` が型紙の番号 ＋ 1）。mask の効果（`Effect`）は参照する要素の
    `mask-mode` を持ち、平らにする段が mask の要素の `mask-type` より先に使う（`mask`・`-webkit-mask` のまとめはカスケードで
    `mask-image` と `mask-mode` に分ける。ADR-136）。clip-path・mask を持つ要素は群になり、
    群は効果（`Effect`：参照先の型紙・要素の変形・外接矩形）を指す。木を作る段の終わりに、描く木と群と効果を表示の並び
    （`Op`：塗る・層を積む・下ろす・clip の被覆の始めと終わりと子の被覆・mask の始めと終わり）に平らにし（`tree::flat`。
    仕事の積み上げで、再帰しない）、型紙の節は参照ごとに変形を掛けた写しを足す（幾何は共有）。型紙の範囲の間にはほかの型紙の
    節と群が入る（入れ子の型紙・描かない入れ物の中の型紙・外の群）ので、節の並びは、平らにする段の初めに 1 度作る持ち主ごとの
    節と群の鎖でたどる：参照ごとの手間は、その型紙の自分の節と群の数だけ（見積もりの数え方と同じ。ADR-211）。mask の領域と変形は `MaskInfo`
    に持つ。効果の参照先は要素の文脈（影の木）の計算した値の url で引き、引けない効果の群は隔てだけを残す。clip の型（和か
    子ごとか）は型紙の印と自身の clip-path の鎖で平らにする段が決める（ADR-125）。CSS の基本の形の clip-path は要素ごとに
    clip の節を 1 つ持ち（持ち主は番兵）、効果が節の番号で指す（参照の箱は塗りの箱・線の箱・表示の領域。ADR-130）。層の
    要らない群の和の型の clip は、群を開くときに被覆を据え（`OP_CLIP_SET`・`OP_CLIP_POP`）、描く先への書き込みごとに掛ける（ADR-131）
  - M4 の C1 の形（ADR-201）：参照される filter の要素は、木を作る段の初めに 1 度ずつ型紙（`Tree::filters` の `FilterDef`：
    領域・単位・% の印・プリミティブの範囲）にし、プリミティブは平らな表（`Tree::prims` の `Prim`：種類・色の空間・部分領域・
    言葉の属性・色。入力は `prim_inputs`、数は `prim_nums` の範囲）に置く。CSS の関数の続き（url で区切った一続き）は、使う要素の
    続きごとに 1 つの CSS の型紙にする（色の空間は木では決めない：filter の幾何が、連鎖の前の区間の結果の空間にする。ADR-207 (17)・ADR-210 (2)）。filter を持つ群は `filters`（`Tree::effects` の範囲。種類 `TEMPLATE_FILTER`。効果は外接矩形・変形と、
    userSpaceOnUse の % の基準の表示の領域を持つ）を指す
  - M4 の C2 の形（ADR-202）：feImage が指す要素は、参照先ごとに 1 度だけ型紙（種類 `TEMPLATE_IMAGE`。中身の座標系は参照先の
    文書の親のユーザー座標系、計算した値は文書の位置のもの）にし、プリミティブ（`Prim::href`・`Prim::image`）が型紙の番号を指す
    （描かない参照先・輪で取り除いた参照は NONE で透明）。たどる段は文書の位置で参照先を訪ねたあと、もう 1 度見る段（`MODE_IMAGE`）
    で型紙の中身を作る。描く参照先と、描かない入れ物の中のそこへの道（`MODE_IMAGE_PASS`）は、filter の要素の様式と箱と同じ Chrome
    の箱の規則（`walk::box_display_ok`・`walk::box_conditions_ok`）で決める。型紙は見える矩形（`Template::region`。図形の外接矩形を
    線の太さの決まった分だけ広げ、変形で写した和。和は Chrome の矩形の和の規則で、幅か高さが 0 の箱は面積のある箱と合わせると
    消える。Chrome が参照先を描く層を切る箱。marker を付けた図形があるか箱が有限でなければ切らない：`vis_all`。ADR-209 (2)）と、
    中身に % の長さがあるかの印（`Template::rel`。描く木に入る節の、その種類に効く幾何と、図形の計算した stroke-width・
    stroke-dasharray・stroke-dashoffset の %。use の x・y と入れ子の svg・symbol の大きさは属性の単位で見る：たどる段が型紙の
    中の use の属性の x・y を引く）と、参照先の最も近い表示の領域の大きさ（`Template::view`。幅か高さが 0 なら 0 0）を持つ
    （ADR-209 (1)(e)）。描かれない入れ子の svg（大きさ 0 以下・幅か高さが 0 の viewBox）の中の型紙と参照先の % の基準は、
    幅と高さが正の viewBox があればその大きさ・なければ 0 以上にした width・height（`walk::viewport_of`。Chrome と同じ）。
    平らにする段は、filter の層の中身のあと・`OP_FILTER_END` の前に、feImage ごとに `OP_IMAGE_BEGIN`・型紙の節の写し（filter を
    使う要素の座標系を部分領域の原点へずらす。% の長さがあれば、表示の領域の矩形を部分領域へ写す拡大とずらし：
    `tree::filter::image_map`）・`OP_IMAGE_END` をプリミティブの順に並べる（M4 の単位 E1c。ADR-209 (1)）
  - M4 の C3 の形（ADR-203）：filter の直下の feImage の data: のラスターの画像は、`<image>` と同じく文書の段の一覧
    （`Document::images`）に入れ、木を作る段の初めに呼び手のデコーダで 1 度だけ読む（同じ値の `<image>` と共有）。プリミティブは
    読んだ画像の番号（`Prim::raster`。壊れた画像・外の href・一覧に入らないものは NONE で透明）と preserveAspectRatio
    （`Prim::modes` の 0・1）を持つ。外を指す href は読まなかった参照に載せ、SVG の画像は `<image>` と同じく断る
  - M4 の D1 の形（ADR-204）：計画の段の描く先を `plan::Area { grid, need }` で上から渡す（仕事 → 並びの 1 つ → marker の
    歩き → 節）。`grid` は細い線のタイルの格子と画像の歩みの左の錨（描く木はキャンバス、pattern のタイルはタイルの箱）、
    `need` はその層の要る範囲（平坦化の切り取り・節と項目の箱・節を飛ばす判定・据える clip の被覆・細い線の区間の切り取りと
    タイルの選び）で、どちらも範囲に依らず、`need` は負の原点を持ちうる（±2²² の内）。細い線の Chrome のタイルは原点 0 の錨の
    まま、要る範囲が外へ出る負の側はタイル 0 を延ばし、正の側はタイルを続ける。群の層の矩形とディザの原点は節の箱 ∩ 要る範囲
    から。D1 の作る所はすべて要る範囲 = 格子で、値は変わらない。filter の層ごとに要る範囲を替えるのは D2（filter の層だけの
    積み上げ。据える clip の被覆と画像の 1 行の見分けの箱も同じ積み上げで替える）
- 幾何（パスのデータ）は別の置き場に詰め、use で展開した節は同じ `PathId` を指す（写さない）
- clipPath・mask・pattern・marker・filter の中身は、それぞれ木の中の部分の範囲として持ち、参照は番号で指す。marker の中身は
  marker の要素ごとに 1 度だけ型紙（中身の座標系は viewBox の座標）にし、付けた節は付けた記録（`MarkerUse`：start・mid・end の
  marker・文脈の塗りの色と種類・stroke-width・paint-order の位置）を番号で指す。表示の並びは節の塗りの前後に `OP_MARKER` を置き、
  計画が節のパスから頂点（位置と向き）を求めて、頂点ごとの描く先の変形で型紙の並びをなめる（見積もりも同じ歩きで頂点をなめる。
  marker の中身の文脈の塗りは計画が付けた要素の色に置き換える。箱の切り取りは型紙の並びを据える clip で包む。ADR-156）。
  marker の中身の図形の marker（入れ子の marker）も描く：型紙の並びの `OP_MARKER` は、計画と見積もりが共有する歩き
  （`plan::marks`。付けた節ごとの段の明示の積み上げ・頂点と据える clip の矩形は 1 つの置き場を積み上げで使う）が段を積んで
  なめ、文脈の塗りは外の段の解いた記録で解く。輪は参照の段が切るが、use の中身が受け継ぐ marker の輪は型紙の間に残りうるので、
  歩きは今なめている型紙へは降りない（1 つの道の上で同じ型紙は 1 度だけ）。層の深さは入れ子の鎖に沿った型紙の深さの和の最大
  （輪があれば marker の型紙の深さの総和）。外の文脈を使う型紙の印は、中の marker が使う側だけを木の終わりに外へ伝える
  （ADR-161・ADR-162）
- 文字は「字形の並び」の節（`SHAPE_GLYPHS`）になる（M5 の単位 T）。節は図形と同じ `PathNode`：塗り・線・変形・破線は節に 1 つで、型紙の
  写し・群・グラデーションの道も同じ。`verbs`・`coords` の 2 つの範囲だけを読み替え、中身は `Tree::text`（`tree::text::TextParts`）に置く：
  - 字形の項目（`text::GlyphItem`）：輪郭の番号・線形の変形の番号・原点。輪郭の表は書体・可変の座標・合成の量・字形の番号ごとに 1 つで、
    輪郭は 1 em の座標で、図形とは別の置き場（`TextParts` の `verbs`・`coords`）に 1 度だけ書く。合成（傾き・太らせ）は掛けずに量だけを持ち、描く段が掛ける
  - 字形の原点は、かけらの箱の左上（基準線の、画面の px の整数に丸めた字の上の端の高さだけ上）を、画面の 1/64 px に 0 の側へ切り捨てた分だけ、
    並べた所からずれる（Chrome と同じ。描く段が 1/4 画素に寄せるので、このずれで隣の刻みに移る字がある。`rotate` と `textLength` の伸びは
    ずれにも掛かる）。基準の箱はずらさない
  - かけら（`GlyphPiece`）：塗りと線を重ねる順の区切り。1 つのかけらの塗りの全部 → 線の全部 → 次のかけら
  - 飾りの線（M6）は節にせず、かけらの中の線の項目（`TextLine`。何番目の字形の前に描くか）にする。描く段は
    `GlyphRun::piece_items` で、字形の並びと線を描く順に読む。M5 では線の項目を作らない
  - 節の分け方：同じ要素の直の字の続きごとに 1 つ。描く字形がない・見えない・塗りも線もない続きは節を作らない。描く節の数の上限には、
    節でなく字形と線の項目の数で数える（`Tree::drawn_count`。`use` の写しは項目を分け合う）
  - 組む順（`tree::text::compose` の `TextMaker`）：字のたどり（`doc::textflow`）→ 位置の割り当て → 組版 → 並べ方（§7.2）→ 輪郭 → 箱。
    見積もりの段と木を作る段が同じ関数を同じ順に呼ぶ。位置の割り当てと組版の間に、双方向の段と要素の境を決める（`text::bidi`。塊の切れ目が
    要るので、割り当てのあと）。覚えは 2 段で、組んだ形の全部（鍵は字・要素の形と位置の数・
    `direction`・`unicode-bidi`・その付いた要素の親子・行の向き・値の組・画面への倍率）と、組版の結果（鍵は字・段・位置の割り当てが付けた印・要素の境・値の組。位置の数と
    倍率に依らない）。鍵は、結果を決めるものの全部を値のまま比べる。値の組の番号は `text` ごとに 0 から振るので、`direction` のような、
    文書で 1 つの番号に入らない値は、番号でなく値そのものを鍵に入れる
  - 値の写し（`tree::text::values`）：書体の名前・言語・軸・feature は宣言ごとに 1 度だけ読み、同じ中身なら同じ範囲を指す。総称の書体は
    呼び手の割り当ての並びに置き換える（空なら次の名前へ）。祖先が書いた `font-size-adjust: from-font` は、書いた要素の書体の計量の
    数に直してから受け継ぐ。字の間・語の間の % には、画面への倍率も掛ける（`geometricPrecision` の字と、`em` には掛けない。Chrome と同じ）
  - 箱：`text` 全体の外接矩形（かけらごとの送りの幅 × 主な書体の高さと、描く字の形の和）を 1 つ持ち、clip-path・mask・filter・
    グラデーション・pattern の割合の基準、線の箱、feImage の参照先の見える矩形、照明の中身の箱は、`tspan` のものもこれから決める。
    高さは上と下を画面の px で別々に四捨五入して倍率で割る（Times・Helvetica・Courier の家は、足した高さの 15% を上に足す）。TrueType
    の書体（`glyf`）の高さは、先に 1 em の 16.16 の固定小数に丸め、CFF の書体は丸めない（Chrome と同じ。大きさを掛けてちょうど .5 になる
    所の向きが決まる）。大きさを
    中身で決める文書（ADR-58）だけは、送り × その字の書体の高さの箱（丸めない）で決める
    - 字の形の箱は、輪郭の制御点まで含む（合成の斜体は傾けたあとの点）。送りの箱と足してから、横に伸ばし（`spacingAndGlyphs`）、最後に回す。
      描く字は回してから伸ばすので、`rotate` と伸びの両方がある字では、箱と絵が合わない（Chrome と同じ）
    - 節が持つ、描きうる所の箱（`PathNode::bounds`）は基準の箱と別：描くとおりに回してから伸ばし、合成の太字は線の角の限り（4 倍）まで
      広げる。線の太さは含まない。描く変形そのもので写すので、かけらの原点が巨大でも字の形を覆う
    - 面積のある字が 1 つもなければ、最後のかけらの、幅か高さが 0 の箱（大きさ 0 の字なら点）を外接矩形にする。字が 1 つもなく、中に
      箱を作る要素（`display` が `none`・`contents` でない `tspan`・`a`・`textPath`）があれば、`text` の座標の原点の点を外の要素の箱に足す
      （要素もなければ何も足さない）。線の箱・照明の中身の箱・feImage の参照先の見える矩形には、どちらも足さない（どれも Chrome と同じ）
    - 入れ物（`g`・`a`・`switch`・`use`・入れ子の svg）の外接矩形は、直の子に、描く要素（図形・画像・`text`。形や字がなくてもよい）・変形
      （`use` の x・y、svg の x・y と viewBox も）のある入れ物・箱が原点の点でないか、線か marker で広がる図形を持つ入れ物の、どれかがある
      ときだけできる。どれもない入れ物（原点の点だけの箱の入れ物しかないもの）は箱がないとみて、外の要素の箱に足さない：
      `<g><g><text><tspan/></text></g></g>` の原点の点は、外の `g` の箱までは入るが、その外には出ない。`display: contents` の要素は、ないものとして
      見る。線は、太さが正で種類が none でない図形のもの（`text` の線は数えない）。marker は、パスの命令が、終わりは 1 つ、始めは 2 つ、
      中間は 3 つからあるもの（命令の数だけで見て、大きさや中身は見ない）。平行移動のない変形で写した
      原点の点は、原点のまま（中身のない marker・太さ 0 の線の marker などのごくまれな形を除いて、Chrome と同じ。`tree::build` の
      `pass_box`）
    - 線の箱（`stroke-box` と、可視の箱）は、どの要素のものでも、外接矩形を `text` の要素の線の太さの全部（図形は半分）だけ四方へ広げた箱。
      `tspan`・`a` の線は見ず、画面の単位の線も倍率で割らない。照明の中身の箱は、数える箱がこれと同じで、描く箱は続きごとの字の形の箱を、
      続きの線の太さの全部だけ広げたもの（どれも Chrome と同じ）
  - 画面への倍率：根の viewBox を含み、書き出しの倍率を含まない。型紙の中の文字の倍率は、型紙を使う所でなく置いた所で決まる（Chrome と同じ）：
    祖先の `g`・`a`・`switch`・入れ子の svg（表示しないものを除く。描かない入れ物の中のものは数える）と、marker の viewBox を含み、使う側の変形・
    clipPath の `transform`・pattern の viewBox と `patternTransform`・`markerUnits`・描かない入れ物そのものの変形を含まない
    （`doc::walk` の `TextStart::place`）。倍率 0 は 1 とみなす
  - 画面の単位の線（non-scaling-stroke）は、図形と違い、太さ・破線・位相を画面への倍率 1 つで割ったふつうの線にする（縦と横の倍率が違えば、
    太さも向きで違う。Chrome と同じ）。`text-rendering: geometricPrecision` の字では割らず、ふつうの線と同じになる（これも Chrome と同じ。
    字の直の要素の値で決まる）。破線は節の `path_length` に割る数を置き、`Tree::dash_value` が割る。書いた要素の直の字だけに効く
  - 見える `text` が子（`use` の参照先も）にある clipPath は、空の文字でも、子ごとの型で描く（Chrome と同じ）。`text` が見えなければ、中に
    見える `tspan` があっても切り抜きに入れない（mask・描く木では、見える `tspan` を描く。Chrome と同じ）。`text`・`tspan`・`use` の
    clip-path は、その要素の全部の節の被覆をまとめてから 1 度掛ける（平らにする段が、群の終わりまで子の被覆を開いておく）
  - 文字の中の効果：`tspan` と文字の中の `a` の不透明度・混ぜ方・clip-path・mask・filter は、図形の要素と同じ群にする（箱は `text` 全体）。
    中の節が 1 つだけの不透明度の群も、文字の節では α に畳まない（1 つの節の中で字が重なりうる）。文字の中の要素の混ぜ方は、外の群を
    隔てる印（部分木に混ぜ方があるか）には数えない：`isolation` や clip-path だけの外の群は隔てず、背景と混ざる。引けない mask・filter
    だけの外の群は隔てる（どれも Chrome と同じ）
  - 中身のない文字の filter（どれも Chrome と同じ）：`text` は、箱（`text` 全体の外接矩形）に面積があれば描く（隠れた字・残る空白・書体に
    ない字でも）。面積がなければ（大きさ 0 の字と幅のない字だけ）、範囲が userSpaceOnUse で、箱の右端と下端がどちらも `text` の座標の
    原点を越えるときだけ描く（ADR-227 (7)）。`tspan`・`a` は、`text` の箱に面積があり、中に見える字（幅のない字も。大きさ 0 の字は除く）が
    あるときだけ描く
  - feImage の参照先に、描く木に入る `text` があれば（空でも、隠れていても）、% の長さがなくても `Template::rel` を立てる（Chrome と同じ）
  - たどる段は `text` の中に降りない：中に置いた型紙（clipPath・mask・グラデーションなど）は使えず、中の要素を指す feImage は何も描かない
    （Chrome と同じ）
  - 見積もり：木を作る段と同じ順に、文字のある節（`use`・feImage の参照先まで含めて `text` に届く節）だけをたどって実際に組み、続きごとの
    塗りも解いて、払った手間・確保の山・持ち続ける量を足す。作ったものは捨てる。文字のほかの分だけで上限を超える文書では組まない。
    手間は `build_work`、確保は `estimate_bytes` で払う（§3）。形を読む間に、文字は 3 度組む（`estimate_build`・`build` の中の見積もり・
    `build` の本番）
  - 断る所：まだ描かない書き方（textPath・飾りの線・基準線・縦書き・右から左）は、見積もりの段で断る。どれを断るかは
    `tree::text::later` の表 1 つで決める（描けるようにした単位が、その値を組んだ形の鍵に入れてから、自分の行を消す）。使われない型紙の中のものでは断らない。
    使われる pattern・marker・feImage の参照先の中のものは、見積もりでなく `build` が断る（図形と同じ。ADR-151）
- 報告（使ったフォント・見つからなかった文字・使った画像のデコーダ・警告）は木と一緒に持つ。文字の警告（壊れた字形・組版の上限・
  対応しない文字体系とカラーの絵文字）は `text` の要素ごとに種類 1 つにつき 1 度（`use` の写しでも足さない）。見つからなかった文字の数は、描く木に
  入りうる写しの数だけ数える
- 入れ子の `Box` を持つ型を作らない（捨てるとき・`derive` の `Debug`・`Clone`・`PartialEq` で再帰する）。平らな配列と番号だけ

### 4.5 計画と描画（段 5・6。ADR-38）

- 計画（`Tree::plan`）：木の表示の並びを順になめ、倍率から、パスごとの平坦化した点・線の外形・破線（§6.1）、節ごとの画素の
  外接矩形、層の要る節（opacity・blend・isolation・clip・mask・filter）の層の矩形（描く項目の並びに、層を積む項目と下ろす
  項目として入れる。群の層の和の矩形は、いちばん近い clip・mask の層の矩形で切りながら足す。clip の被覆の層（1 画素
  1 バイト）と mask の層（RGBA）の矩形は、積んだときの下の層の和の矩形。据える clip の被覆の層（ADR-131）の矩形は、中の
  clip の節の画素の箱の和（前もって並びをなめる）∩ 描く先の上限 ∩ 下に据えた被覆の矩形で、群を閉じるまで開いた層に残り、
  塗りと子の層の和は据えた層を飛ばして下の描く先へ、据えた矩形で切って足す）を決めて、`Plan` に持つ。`Plan` は変わらないので、タイルごとに作り直さない（平坦化はタイルの数だけくり返さない）
- 描画（`Plan::render_region`）：範囲と交わる節だけを選び（§8）、範囲の見積もりが数えた「範囲で切った層の積み上げの山」の
  領域を最初に 1 度だけ確保して、層はその中に積む（描く途中で確保しない。ADR-118 (4)）
- 木のたどりは明示の積み上げ。clip・mask・pattern・feImage の中身を描くのも同じ積み上げに積む（再帰しない）

---

## 5. 手間・確保・中止

### 5.1 勘定の型と確保の口（ADR-31・ADR-39）

```rust
struct Budget<'c> {                       // 1 つの段の中で 1 つ。中は Cell（ライブラリはスレッドを作らないので Sync は要らない）
    work: Cell<u64>, work_limit: u64,     // 上限は見積もりの値（見積もり ≤ Limits を確かめてから入る）
    bytes: Cell<u64>, peak: Cell<u64>, bytes_limit: u64,
    next_check: Cell<u64>, cancel: &'c dyn Cancel,
}
impl Budget<'_> {
    fn spend(&self, units: u64) -> Result<(), Error>;   // 先に払う。上限を超えたら Limit、間隔ごとに中止を見る
    fn poll(&self) -> Result<(), Error>;                // 中止の印だけを見る（§5.3）
    fn unpaid(&self, units: u64) -> Result<(), Error>;  // 払わずに、次に印を見るのを早める（§5.3）
}
struct MVec<'b, T> { /* Vec<T> と &'b Budget。伸ばすときに数え、捨てるときに返す */ }
struct Frozen<T> { /* 数え終えた Vec<T>（取り直さない）と、数えた量。段の結果（Document・Tree・Plan・FontSet）が持つ */ }
```

- 確保は `mem` モジュールの入れ物（`MVec`・`MBytes`・`SortedVec`・`SortedMap`・`Frozen`・`FrozenShares`）と、
  `mem::stable_sort`（作業の領域を `mem` から取る自前の安定な併合の並べ替え）だけで行う
- 伸ばし方：見積もりで数が決まるものは、最初に要る量を `try_reserve_exact` でまとめて取り、伸ばさない。決まらないものは
  倍々に伸ばし、新しい領域の大きさを先に `bytes` に足してから古い領域を返す（取り直しの間の両方が `peak` に入る）
- 数える量は、頼んだ容量 × `size_of::<T>()`（`capacity()` は std の実装に依るので使わない）。`MVec`・`Frozen` に入れる型は
  すべて `#[repr(C)]` か基本の型にし、大きさを `cost` の定数と試験で照らす（D2 がツールチェーンで変わらないように）
- 捨てるとき（`Drop`）に `bytes` から引く。`peak` は `bytes` の最大。数えた量が上限を超えたら `Limit`（resource は `Memory`）、
  確保器が断ったら `Limit`（resource は `Allocator`。環境に依るので約束の外。ADR-55）
- 段を終えるとき、結果に残す `MVec` は `Frozen` にして `Budget` から切り離し、数えた量を `result_bytes`・`held_bytes` に入れる
  （容量と長さが違っても取り直さない）
- `mem` の外では、std の中で数えずに確保する口を使わない（一覧は CLAUDE.md。`disallowed-methods`・`disallowed-types`・
  `disallowed-macros` と `tests/rules.rs`。`Clone::clone` はすべて禁じ、`Arc` の共有は `mem::FrozenShares` の中だけで行う）
- 呼び手のバイト列（フォント）は写さずに `Arc` を共有し、並びを `mem::FrozenShares` に持つ。数えるのは並びの置き場だけ
  （1 つ 16 バイトの定数。`Arc` の大きさは `Plain` の型と違って決まりがないので、超えたら組むときに止める）で、
  バイト列そのものは呼び手のもの
- 禁じきれない口の漏れは、試験で見つける：試験のバイナリでは確保を数える確保器（`allocation-counter =0.8.1`。ADR-46）を
  `#[global_allocator]` にし、各段の「ヒープの実際の増え ≤ `Budget` の数えた量 ＋ 小さな定数」を照合の集まりで確かめる。
  libtest のスレッドと出力の捕まえの確保が雑音にならないよう、スレッドごとに数える（ADR-46）
- 長く回るループは `CANCEL_INTERVAL` 未満の塊に分け、塊ごとに回る前に `spend` する（後払いにしない。ループ全体を一度に前払い
  しない。中止の速さ。NFR-06）。確保したあとの 0 埋め（一時の画像を透明にするなど）も同じ塊で数える
- 手間の式は `cost` モジュールに 1 か所だけ書き、見積もりと実際の勘定の両方がその関数を呼ぶ（式が食い違わない）。
  見積もりは「これから回る数の上限」、勘定は「実際に回った数」を同じ式に入れる
- `spend` が見積もり（`work_limit`）を越えるのは見積もりの不具合。本番では `Limit` を返し、試験では落とす（見積もり ≥ 実際）。
  本番のコードに `debug_assert!` を書かない

### 5.2 手間の単位の目安

| 段 | 1 単位の目安 |
|---|---|
| XML | 入力の 1 バイト・実体の展開の 1 バイト |
| CSS | 宣言の 1 字・セレクタの照合の 1 つの旗（部分 × 要素）・宣言を要素に当てる 1 回と並べ替えの 1 歩 |
| 参照 | 辺 1 本・展開した要素 1 つ |
| フォントの集まり | `FontSet::new` で読む書体 1 つ・表の一覧の 1 行・索引の 1 項目 |
| 組版 | 文字ごと・GSUB・GPOS の lookup の 1 回の当てはめ・文脈の 1 字形の照合・`morx`・`kerx` の状態機械の 1 歩・代わりのフォントの索引の 1 回の引き |
| 計画 | 平坦化で作る点 1 つ・線の外形の点 1 つ・破線 1 本・節 1 つ |
| ラスタライズ | セル 1 つ・走査線の 1 画素 |
| 塗り・合成 | 1 画素 × 層 |
| フィルタ | 1 画素 × プリミティブ × 核の大きさ |

係数は M7 で、1 単位 ≈ 1 ns（M4 Max・release）に合うよう校正する。係数を変えても値は変わらない（版の外。determinism.md
§1.1 の D2）。

### 5.3 中止

- `CANCEL_INTERVAL` は定数（2¹⁶）。`spend` の中で、数えた手間がその倍数を越えるたびに `cancel.cancelled()` を読む
- 印が立ってから返すまでの仕事は、前払いの 1 回の分を合わせて 2 × `CANCEL_INTERVAL` 単位を超えない（FR-LIM-05）
- 手間を払ってある走査をもう 1 度するときは、塊ごとに `poll` で印だけを読む。見積もりに入れていない仕事（表の 2 分の探索など、
  節ごとに決まった小さなもの）が積もるところでは、前に `unpaid` を呼んで、その分も足して倍数を数える
- 節を含む文脈（`use` の写し）の数には上限がないので、文脈を回る輪は、文脈ごとに回る前に払う（`Shadow::pay_context`）
- 時刻を読まない。中止の印は呼び手が立てる（Kura の `Monitor::canceled()` を包む）

---

## 6. 描画の方式

### 6.1 幾何（ADR-30・ADR-38）

範囲の描画が全体の切り出しとビット単位で同じになる（ADR-13）ように、**点と線分は、切る矩形（キャンバス・範囲）に依らずに
決め、セルの値は線分の元の両端だけから決める**。

- 座標と変形は `f64`。変形は 2 × 3 の行列。変形のあとの点が有限でない節は描かない（警告しない。ADR-97 (7)・ADR-99 (3)）
- 曲線の平坦化（計画の段で 1 度だけ）：曲線の制御点・描く座標系への変形・許容の誤差（0.1 画素の予定）だけから、**分ける数を
  先に式で決めて**、t を均等に分けた位置で点を求める（適応的な再帰の分割をしない。切る矩形を見ない）。点の数は曲線の大きさの
  およそ平方根で、見積もりと一致する（大きすぎれば `Limit`）。太い線で外形の外側の誤差が大きくなる分（およそ (r + w/2)/r 倍）を、
  分ける数に線の太さとして入れるかを M2 で決める
- 字の型（`plan/glyph.rs`。ADR-219 (9)・ADR-228・ADR-270。描く大きさが 256 px 以下で、型の箱が 65,536 画素までに収まり、原点に置いた箱が ±2²² 画素の
  縁に触れず、置いた箱もその中にある字だけ）：輪郭と線形の変形が同じ字は、原点に作った 1 つの型（辺の並び）を使い回し、字の原点を、並ぶ向きに 1/4 画素・直角の
  向きに 1 画素（斜めの字は縦横とも 1/4 画素）の刻みへ寄せて、その分だけずらして置く。辺は 1/256 画素の固定小数なので、ずらした辺は
  その位置で作った辺とちょうど同じになる。曲線は、上の式と違い、弦からのずれが縦横それぞれ 0.2 画素以下になるまで半分に割る（再帰せず、
  割る深さと割る所は em の輪郭と線形の変形だけで決まり、置く所にも切る矩形にも依らない）。割る深さは 10 まで
  - 型を作る線形の変形は、4 つの成分を、字を組んだ大きさ（画面の px。`geometricPrecision` なら節の座標の大きさ）に対する 1/1024 の刻みに
    四捨五入したもの（`glyph::typed`。Chrome で測った。回した字・縦横で違う倍率の字と、`geometricPrecision` の拡大・縮小で、形がわずかに変わる）。
    並ぶ向きが軸に沿うかの 1/2048（ADR-228 (1)）も、同じ大きさに対する比で見る。寄せない字の変形は丸めない（丸めると Chrome から離れる）。
    丸めるとつぶれる変形（`geometricPrecision` で 1/2048 倍より小さく描く字）も丸めない（Chrome と照らしていない）
  - 合成の太字は、輪郭 1 つを、外側へ広げた輪 3 重と、内側へ広げた逆向きの輪 2 重で渡し、非ゼロで塗る（向きの混じる字形でも、元の塗りと
    帯の巻き数が 0 に戻らない。逆向きの輪郭が 3 つ以上重なる所だけは戻りうる）。角は尖らせ（限り 4）、曲線の途中のきつい折り返しは丸める
  - 輪郭の線（`stroke`）は、外側へ広げた輪と、内側へ広げた逆向きの輪を 1 重ずつ渡す（元の巻き数が打ち消し合い、両側の帯だけが残る）。
    角は `stroke-linejoin` に従う。描く太さが 1 画素より細くても、§6.2 の細い線の描き方にせず、本当の太さの外形を塗る（Chrome と同じ）。
    合成の太字の字の線は、太らせる前の輪郭に、線の太さと太字の幅の和の太さで引く。寄せない字（256 px を超える字など）では、太らせる前の
    輪郭と、外と内へ広げた輪郭の 3 本（輪郭が 1 つで、線だけで、凸なら、外の 1 本）に、書いた太さで引く（`GlyphShape::outline`。破線の始まる
    点と向きも Chrome で測ったもの）。破線つきの線だけは、下の線の外形を型にする
  - その 3 本の、広げた曲線の割り方も Chrome で測ったもの（とがった継ぎ目の出る所が決まるので、寄せる字より細かく合わせる）：曲線を、向きの
    変わりが 90° までで、広げた端の接線の交わりを制御点にした 2 次 1 本が、広げた真ん中の点に近くなるまで、半分ずつに割る（`GlyphShape::halved`）。
    近さは、2 次の真ん中（t = 0.5）で見て 1/256 em まで。超えたら、広げた真ん中の点の法線が 2 次に当たる所 t で見直し、許しは端に近いほど小さい
    （1/256 em × (1 − |2t − 1|)）。接線が前どうしか後ろどうしで交わらなければ、向きがどれだけ変わっても、終わりの点が始めの接線から、始めの点が
    終わりの接線から（どちらも輪郭の進む向きへ伸びる半直線）1/256 em の内にあるときだけ、線 1 本にする。
    向きがほぼ変わらない曲線は、広げた両端を結ぶ線が始めの向きに沿うか、両端の間が 1/256 em までなら、線 1 本にする。制御点の間が端の向きと
    逆へ戻る 3 次曲線は、ずれを見ずに割る（深さは 10 まで）
  - 寄せる字のとがる角では、前後が線なら、広げた線の端の点を置かずに尖りの先へ直に続ける（Chrome と同じ。端は線の途中にあり、1 点ずつ縦を 1/4 画素に
    寄せると斜めの線が折れる）。輪の始まりの点は、外側の輪では角がとがっても置き、逆向きの輪は尖りの先から始める
  - 寄せる字の線の丸い角は、輪郭の進む向きの始めから 90° で切り、2 次 1 本とのずれの見込みが 0.25 画素を超えるなら同じ角度の 2・4・8 … 本に割る
    （90° の角なら太さ 8.24・32.97 px が境。Chrome で測ったもの。`Side::round_corner`）
  - 広げる字（太字と線）の曲線は、平坦化してから広げるのでなく、広げた曲線を 2 次 1 本（ずれが 0.25 画素を超えるか 90° 以上曲がるなら半分に
    割って 2 本、それでも超えれば元の曲線の弦ごと）で置いてから割る。割り方は寄せる字の塗りと別で、Chrome の図形の塗りを測って合わせた：
    縦に単調な部分に切り、制御点を 1/64 画素へ切り捨て、上の端の縦を 1/4 画素に寄せたずれを途中の点にも足し、前の点から縦に 2 画素以上進む点は
    縦を 1 画素に寄せて横を弦の傾きの分だけずらし、近い点は縦を 1/4 画素に寄せる（`Placed::falling`）
- 字形の並びの節の計画（`plan/text.rs`。ADR-219 (13)(b)）：かけらごとに、塗りの全部 → 線の全部（`paint-order` で逆）の順に字を作る。続く
  寄せた字は、描く項目 1 つ（`RULE_GLYPHS`：型の番号とずれの並び）にまとめ、描く段が 1 字ずつ順に重ねる（半透明の塗りは重なった所が濃くなる）。
  寄せない字は、字ごとに図形と同じ項目にする。続きの分かれ方は、見積もり（色が透明な側も描くとみなす）と計画で違いうるので、描く先の層の
  矩形は、続きの箱でなく、1 字ずつ層の窓（層の限りと、据えた clip の交わり）で切った箱を足して広げる（`TextOut::window`）。型は、見た目（節の変形の線形の部分と、
  線の太さなど）・輪郭・線形の変形の組ごとに 1 つで、1 つの仕事（描く木・タイル）の間は捨てずに使い回す（組の番号は木だけで決まる。計画は
  見積もりの歩く節の一部だけを通ることがあるが、捨てる順がないので、作る型は見積もりより増えない）。clipPath の中の字も、直に描いた不透明な
  字と同じに 1 字ずつ重ねる（`ITEM_CLIP_TEXT`。図形の節の被覆は足す）。飾りの線の項目（`PieceItem::Line`）は、まだ描かない（M6 の単位 D が、
  `walk_text` の 1 か所で足す）
- 文字の見積もりは、計画と同じ歩きで同じ型を作って数え、辺は捨てる（字形ごと・線ごとの点の数は、閉じた式では小さく抑えられない）。計画と同じ
  仕事なので、手間は計画の段の上限（`plan_work`）で払う（見積もりの段の上限で払うと、描ける文書を見積もりだけで断る。確保は `estimate_bytes`
  のまま）。`estimate_work` に入る文字の分は、範囲の見積もりが見る手間だけ：続きと寄せない字の項目ごとの探す手間、字ごとの `GLYPH_DRAW`、寄せない字の
  細い線の区間と辺。だから文字の多い文書の
  `Tree::estimate` は、計画と同じくらい重い：既定の上限いっぱいで数秒。途中で中止できる（`tests/cancel.rs`）
- 制御点がすべて決まった箱（±2²² 画素。キャンバスにも範囲にも依らない）の外の同じ側にある曲線は、平坦化しない（下の規則で
  縦の線にするか落とす）。巨大な図形でも点の数が増えない
- 固定小数（1/256 画素）に直す前に、決まった箱で線分を切る（箱は全体で 1 つなので、範囲の描画でも同じ点になる）。切る点は
  境に近い方の端から内挿して求める（遠い端からだと t が 1 の近くで丸まり、巨大な線分の箱の中の部分を失う）。見積もりが見る箱と
  行の帯にかかる長さを数えるときも同じ切り方を使う。項目の画素の矩形は辺の固定小数の端から求める（ADR-98）
- 線の外形は、平坦化した折れ線に継ぎ目・端を付けて作る。曲線の内側の点と接線の続く曲線のつなぎ目（滑らかな点）は、内側の
  縁の交わる点が区間に収まらなければ頂点を通さずに縁の点どうしをつなぐ（曲線の縁を曲線のまま写すのと同じ。曲がりの半径より
  太い線で中に穴が残る。ADR-99 (2)）。多角形の頂点は頂点を通す。破線は部分パスごとに `stroke-dashoffset` の位相から始め直し、
  部分パスの平坦化した線分の長さで区切る（閉じた部分パスで頭と終わりがどちらも線の中なら、最初の破線を最後の破線の後ろに
  つないで始めの角を継ぎ目にする。ADR-91 (4)・ADR-92 (1)）。破線の数は算術で数える
- 細い線（描く座標系の太さが 1 画素以下の反エイリアスの線）は外形を作らない。区間を描く座標系の曲線（弧は 120° までの部分ごとの
  conic）にし、端を付ける部分パス（開いたものと、点がみな同じ閉じたもの）は最初と最後の区間の端の点を平坦化の前に延ばして
  （`geom/hairline.rs`。閉じた部分パスでも最初か最後の描く区間が長さ 0 ならその端。ADR-184 (1)・ADR-185 (2)）、素直でない 3 次
  曲線は曲がりの極で割ってから（ADR-185 (1)）、Chrome と同じ数に分けて平坦化し（点は描く座標系の制御点を f32 に丸めた f32 の
  係数の式。点は、写した点が 2¹³ の内で、点と変形の成分を f32 にして f32 で写した点が f64 で写した点から 1/4 画素の内なら
  f32 の点を使う。ADR-186 (2)・ADR-188 (1)。conic は割ってから 2 次曲線として分ける）、区間を Chrome の
  タイル（256 画素の正方形に縁 1 画素を付け、中身を 254 画素ごとに並べたもの。キャンバスの大きさと計画の要る範囲だけで決まる：
  要る範囲がキャンバスの外へ出るとき、負の側はタイル 0 を延ばし、正の側は同じ並びのタイルを続けて要る範囲の端で切る。要る範囲
  ⊆ キャンバスならキャンバスの格子のまま。ADR-204。pattern の型紙は 1 枚）のうち画素の届きうるものごとに、タイルの描く矩形の原点を引いた座標で 1 画素広げた箱で切って（切った端は f32 に丸める）、
  1/64 画素の整数（0 への切り捨て）にして原点を足し戻した両端とタイルの符号を持つ辺として計画に持つ（`raster::hair::HairGrid`。
  ADR-186 (1)(4)・ADR-187 (2)。項目の規則は細い線。
  継ぎ目は作らない。角でちょうど始まる破線の部分は、始めを延ばさずに角から +x の端の区間を足す。ADR-185 (5)）。
  描く段は範囲にかかる辺ごとに、主軸の列のうち範囲とその辺のタイルの中身にかかるものを閉じた式で選び、列ごとに副軸の 2 画素へ位置（Chrome と同じ
  16.16 の傾きと最初の列の丸め。ADR-185 (3)）の端数で分けた α を置いて重ねる（単色は §6.3 の細い線の合成。列の値は辺の両端だけで
  決まり、範囲に依らない。辺の探しは 1/64 画素の y で 1 画素の余白をとる。ADR-183・ADR-184）
- 範囲での描画（`Plan::render_region`）：
  - 描く項目（節の塗りか線）ごとに、計画が作った描く座標系の点の外接矩形（1 画素の余白。線の外形の点を含むので太さ・miter・
    端の分も入る）が範囲と交わらなければ、丸ごと落とす。破線の部分は、計画の段で要る範囲（描く木はキャンバス。ADR-204）を線の
    届く幅と 2 画素だけ広げた箱にかかるものだけを作る（範囲に依らない。ADR-30 (4)・ADR-94 (7)）。
    閉じた形（塗りの部分パス・線の外形の 1 周・破線の 1 つ）も同じに落とす（範囲の左にある閉じた形でも、各行の cover の
    和は整数で 0 になる）
  - 線分は切らない。各セルの `cover`・`area` は、その線分の元の両端（固定小数）だけから、整数の閉じた式で求める（どの行・
    列から始めても同じ値）。範囲の行ごとに、線分がその行にかかる x の範囲を閉じた式で求めて、範囲の中のセルだけを作る
  - 全部が範囲の左にある線分は、同じ両端の y を持つ縦の線（範囲の 1 列左）に置き換える。左の縁をまたぐ線分は、範囲の左の
    外のセルの分を cover として足す（どちらも各行の cover の和が整数で同じ）。右・上・下にあるものは落とす
- 手間：平坦化と線の外形は計画で 1 度。範囲の描画の手間は、範囲と交わる項目の数と、その項目の辺のうち範囲の行にかかりうる
  もの（y0 の順に並べた辺を 2 分の探索で選ぶ：範囲の上 − 辺の高さの最大 から範囲の下まで。範囲の右の外の辺は足さない）と、
  範囲の中のセルの数で決まる。範囲の左の外の辺は cover を足すので範囲の行ごとに回る（1 つの項目がキャンバスの全体に広がる
  と、横に並んだタイルの合計はタイルの列の数に比例する。行ごとの cover を前もって持つかは M7 で決める。ADR-98）

### 6.2 ラスタライズ（ADR-15）

- 面積の被覆の方式：辺がかかるセル（画素）ごとに、整数の `cover`（縦の通過）と `area`（面積の重み）を積み、
  走査線を左から掃いて被覆を決める。座標は 1/256 画素の固定小数
- 塗りの規則（非ゼロ・偶奇）は、積んだ巻き数の値に当てる。積む幅はあふれない整数にする（多く重なる辺でも）
- 細い線は面積の被覆でなく、§6.1 の列ごとの標本で描く（Skia の細い線と同じ。ADR-183。寄せる字の線は、細くても外形を塗る。§6.1）
- 手間はセルの数と行の幅で決まり、辺どうしの交わりの数に依らない（Kura が見た「長い辺が多く交わる形で見積もりの 5 倍」が
  起きない）
- `shape-rendering: crispEdges` は画素の中心で内外を決める（反エイリアスなし。中心が上の端・左の辺にちょうど乗れば外、下の端・
  右の辺なら内：Skia と同じ。ADR-157 (4)）。`shape-rendering: optimizeSpeed`
  は resvg と同じ扱いにする（M2 で照らした）。文字の `text-rendering` では塗り方を変えない（ADR-227 (5)）

### 6.3 塗りと合成

- 画素は RGBA8 の乗算済み。source-over・mask の合成は整数で、255 で割る丸めを 1 つの関数に決める。normal の層を不透明度
  で重ねるのは、Chrome の値から求めた 256 分の 1 の形（ADR-121 (3)）。normal 以外の混ぜ方（plus-lighter を除く）は、地と上の乗算済みの 8 ビットを乗算しない色に戻し、W3C の式を `f64` で求めて四捨五入する
  （ADR-114 (8)・ADR-118）。plus-lighter は乗算済みの和を 255 で頭打ちにする
- 細い線の単色の画素（§6.1）は、Chrome の値から求めた 256 分の 1 の形で重ねる：不透明で黒でない色は被覆 `X = cov + ⌊cov / 128⌋`
  で `d′ = ⌊(src · X + d · (256 − X)) / 256⌋` に寄せ、黒と半透明の色は `s = ⌊src · (cov + 1) / 256⌋` を `d′ = s + ⌊d · (256 − s_α) / 256⌋`
  で重ねる（重なりで丸めが積もらない。ADR-185 (4)）。グラデーションの細い線はほかの線と同じ source-over
- グラデーションは画素の中心の位置から `t` を `f64` で求め、乗算しない色で補間し（`color-interpolation="linearRGB"` なら
  linearRGB で）、乗算済みの r・g・b に 8 × 8 の順序ディザを描く先（層があれば範囲に依らない層の矩形の左上から、なければ
  キャンバス）の画素の位置で足して四捨五入する（ADR-114 (1)(2)・ADR-143 (9)）。
  stop の数・同じ offset の stop は、並べた表を 1 度作ってから 2 分の探索で引く（Kura の S2・S3 のように stop の数に比例する
  仕事を画素ごとにしない。ADR-113 (10)）
- pattern は中身を型紙として中身の座標系で 1 度だけ作り、計画が範囲に依らない格子と大きさでタイルに描いて `Plan` に持つ
  （ADR-113 (5)・ADR-148）。格子の辺はタイルの辺 × 描く変形の線形の部分の列の長さの切り上げ（面積が 2048² を超えれば縦横を
  同じ比で縮めてから切り上げる。Chrome と同じ丸めの f32 で：倍率の積は因子を f32 にして項ごとに求める。ADR-152・ADR-153）。
  同じ鍵のタイルは共有し、画素は窓（同じ仕事の同じ節で格子への写しも同じ参照だけならその項目の箱を格子に戻した区間、ほかは
  全体。空の箱の参照は数えない。ADR-150・ADR-151）に抑える。区間が格子の端をまたぐ軸は全体にする：窓はいつも格子の中の 1 つの
  矩形で、中身は 1 度だけ描く（見積もりも、格子の全体で 1 度描く手間）。格子の座標が大きすぎて余白の 1 画素か格子の辺での
  剰余が丸めで崩れうる軸（2⁵² 以上）も全体にする。窓は値に効かない（ADR-218）。
  入れ子は内のタイルを先に描く。写すのは実数の重みの双線形（ADR-114 (3)）。plan は render を使えないので、タイルの画素は
  `Tree::plan`（render のモジュール）が計画の終わりに描く
- 画像は 1/16 の重みの双線形を固定小数の歩み（双線形の軸に沿う形は反転も含め、最近傍は正の倍率だけ。Chrome のラスターのタイル（254）ごとに縦横の原点を移し、全部覆われた最初の列から 127 画素（縦に覆われきらない行は 100 画素）ごとに求め直す。回す形は項目の箱の左から 128 画素ごと）で、段（mipmap）から写す（ADR-114 (5)・ADR-172 (1)・ADR-173・ADR-175・ADR-176）。
  全部覆われた列と行は、矩形の角を f32 で写して 24.8 に丸めた縁から決める（1 つの行に収まる矩形は縁の行の扱い。ADR-177・ADR-178）。
  段は「段の大きさ ≥ 描く大きさを整数に丸めたもの」の最大で選び（丸めて 0 なら描かない）、計画が元の画像から前もって縮めて
  持つ（同じ画像・写す部分・段は 1 度だけ。段 0 も木の画素の写し）。slice は見える部分を外へ丸めた矩形を 1 枚の画像として
  写す。pattern のタイルの中は前もって縮めず、Skia の段 2 つを実数の重みの双線形で引いて混ぜる 3 線形
- 非分離の blend（hue・saturation・color・luminosity）も同じく仕様の式（SetLum・SetSat・ClipColor）を `f64` で計算する

### 6.4 フィルタ

- 一時の画像は RGBA8 の乗算済み（1 画素 4 バイト。確保の見積もりが単純）。プリミティブの中の計算は `f64` か整数（色の段の
  連鎖と feMerge の層は Chrome と同じ f32。ADR-207）。例外は 2 つ（ADR-198 (1)(2)）：色だけを変えるプリミティブの結果は区画に置かず（連鎖の深さの上限 `MAX_CHAIN` の段を除く。ADR-207 (13)）、元の 8 ビットの画像と色の式の並びで持つ。
  feGaussianBlur の軸の中の 3 つの箱の和は、行（列）ごとの u64 の作業領域に持つ（見積もりで数える）
- 色の空間と量子化の点は Chrome と同じ形（ADR-198 (1)・ADR-207）：結果は自分の色の空間（linearRGB か sRGB）の乗算済み
  8 ビットで置く。SourceGraphic と feImage の結果は sRGB の 8 ビットの画像と、自分の空間への変換の色の式で持つ。色だけを
  変えるもの（feColorMatrix・feComponentTransfer・CSS の色の関数・空間の変換）は区画に置かず、色の段の連鎖（元と段の並び）
  で持つ（feOffset（端数を整数にしたものも）・feTile・入り 1 つの feMerge・σ が両方の軸とも素通しの境の未満（0・負を含む）か壊れた値のぼかし・半径 0 の
  morphology・feFlood も間に挟める）。連鎖は Skia の f32 の道で求める（ADR-207 (2)）：元の 8 ビットを乗算を外した f32 に
  読み（α = f32(A·f32(1/255))、色 = f32(f32(C·f32(1/255))·f32(1/α))。feFlood が元なら f32(r/255)・f32(flood-opacity)）、
  段の間は f32 で乗算して外し直す（1/α が有限でない非正規数の α では色を 0 にする。Chrome と同じ）。行列は行ごとに m4 から a・b・g・r の順の f32 の fma（`math::fma32`）で 0〜1 に切り、
  転送はチャンネルごとの 256 の 8 ビットの表（添字は to8、値は表 · f32(1/255)。表は計画で 1 度作り `Plan` の `fcolors` に
  持つ）、空間の変換も段（libm の f64 の s2l・l2s を f32 の値に当てて f32 に）。読むプリミティブは乗算済み f32 を to8
  （f32(x·255) を偶数への丸め。α を先に、色は α で頭打ち）で 8 ビットに置く。連鎖を持たない値は f64 で、読むときにその
  空間の乗算済み 8 ビットに 1 度だけ丸める（ADR-198 (1)(c)）。連鎖を評価する手間（段の数 × 画素）は読むごとに見積もりに
  入れる。1 つの連鎖の色の段は版の定数 `MAX_CHAIN`（32）段までで、32 段目の色のプリミティブはそこまでの連鎖を区画に
  8 ビットで置き、次の段はそこから新しい連鎖を始める（1 画素の読みの手間を抑え、1 回の払いを中止の間隔の内にする。
  ADR-207 (13)）。feMerge は 1 つ目の入力を 8 ビットに置き、2 つ目からは乗算済み f32（連鎖でない値は、同じ空間なら 8 ビットを f32(q8·f32(1/255))、
  空間を直すなら元を f32 に読んで f32 の変換の段を当てて乗算したもの（8 ビットに丸めない））を 8 ビットの重ねに src-over して層ごとに 8 ビットに置き直す（ADR-207 (6)）。最後は sRGB に戻して 1 度だけ丸める（連鎖は
  f32 の段で戻して to8、ほかは f64）。色のプリミティブの数（tableValues・slope・intercept・amplitude・exponent・offset・
  values・k1〜k4）は Chrome と同じく f32 で 1 桁ずつ積んで読む（ADR-207 (1)。ほかの数は f64）。`auto` は sRGB
- 2 つの入り（feComposite・feBlend）は Chrome と同じく演算ごとに 8 ビット（lowp）と f32（highp）の道を選ぶ（ADR-208 (1)）：
  highp は arithmetic と feBlend の color-dodge・color-burn・soft-light・hue・saturation・color・luminosity と、どちらかの入りが
  色の段の連鎖・色を読む読み手の側で折り返すタイルを通した値・SourceAlpha・空間を直す値のとき（値の空間と違う空間の、値を
  通すだけのプリミティブ（feOffset・入り 1 つの feMerge・素通しのぼかし・feTile）を通った値も、Chrome がそこで空間を往復させる
  ので空間を直す値として数える：遅れた値の印 `PlanPrim::vcross`。feMerge の 2 つ目からの入りも同じ。ADR-208 (1)(e)）。
  lowp は読み手の空間の乗算済み 8 ビットを読み（difference・exclusion は整数の式）、highp は乗算済み f32（決まった色は
  丸めない）を読む。feComposite は f32 の演算（arithmetic は f64）、feBlend は
  `paint` の W3C の式（f64）で、結果を 8 ビットに置く（highp の feBlend の α は Chrome と同じく演算ごとの f32 の式を
  偶数へ丸める。ADR-208 (1)(c)）
- feDropShadow は計画の 3 つのプリミティブ（入りのぼかし → 影 → 影と入りの feMerge の層）に広げる（ADR-208 (2)）。影の α は
  ぼかした入りの α を端数のずらしで双線形に引き（重みは f32 の積、和は f64）、入りが 8 ビットのまま読める値なら 8 ビットに
  丸めて 8 ビットの影の色を、σ が素通しの境の未満で入りが連鎖・色を読む読み手の側で折り返すタイルを通した値・SourceAlpha・
  空間を直す値なら丸めない α に丸めない影の色を掛ける。ただし σ が素通しの境の未満で、入りが決まった色が元の値（ずらし・入り 1 つの feMerge・素通しの
  ぼかし・色の段の連鎖を通したものも）・色を読む読み手の側で折り返すタイルを通した値・透明を塗る色の段の連鎖なら、Chrome と
  同じく元の画素ごとの影を、端数を 16 段に切り捨てた重み（和 256）で整数で足して切り捨てる（`shadow_flat`。ADR-208 (2)(g)）。影と入りの重ねは feMerge
  の層と同じく入りを読むが、255 倍の f32 で足して丸める（.5 ちょうどの所が feMerge と違う。計画の `K_MERGE` の `aux` =
  `MERGE_SHADOW`。ADR-208 (2)(e)）。CSS の drop-shadow() は同じプリミティブで、ずらしを要素の座標で
  下へ丸めてから描く変形の拡大を掛け、影の色は描く空間（url の filter のあとならその結果の空間）で直さずに使う（ADR-208 (3)）
- feTile は区画に置かず、座標だけの段（入力の部分領域を内へ丸めた矩形に座標を折り返す。矩形は filter の領域で切らず、領域の
  外の所は透明のまま周期に入る）として色の段の連鎖に入る（深さの上限 `MAX_CHAIN` は色の段と合わせて数える。ADR-208 (4)）。
  ただし折り返すタイルのうち、タイルの矩形が filter の領域の画素の矩形からはみ出し、色を読む読み手の Chrome の境（下。
  ぼかした入りの影の側は除く：タイルと影の間に α を作り直す色の段がなければ、影は入りの α だけを読むので置いても同じ。その段が
  あるときは既知の差 ADR-208 (6)(m)。`PlanPrim::paint_wrap`）も折り返し、入りが自分の空間の 8 ビットのままでない
  値（色の段かタイルの連鎖・決まった色・タイル自身の空間へ直す値）なら、Chrome と同じく入りをその空間の 8 ビットに置いてから
  折り返す（折り返した値を区画に置く。領域の内に収まるタイルは、入りの元と空間が何でも置かない。ADR-208 (4)(c)・(6)(i)）。
  置かない値の空間は入りの値の空間（座標だけの段は空間を直さない。局所の面の最後の写しもその空間で混ぜる）。色を読む読み手の
  側で折り返すタイルを通した値は、2 つの入り・feMerge の 2 つ目からの入り・素通しの影の α では highp（決まった色も丸めない）、
  ぼかし・feMerge の 1 つ目・最後の写しでは 8 ビットに 1 度丸めて読む。影の側だけが折り返すタイル（`pass`・`paint_wrap` が
  ともに 0）は色を読む読み手には恒等なので、Chrome と同じく入りの値のまま読む（`Reader::wtile`。ADR-208 (1)(b)(4)(c)。
  タイルの空間が入りの値の空間と違えば、上の空間を直す値）。Chrome の境の要る範囲（計画と見積もりが読む範囲とは別にキャンバスから戻す。ぼかしは箱の届きと
  ⌈3σ⌉（素通しの境の未満の軸は 0）の大きい方、feOffset と影は端数を含めたずらしを外へ丸めるだけ、局所の面は写した外接矩形の
  まま。`filter::plan_back`。描く範囲に依らない）∩ 部分領域が
  折り返す矩形の内に収まるタイル（何も折り返さない。`PlanPrim::pass`）は、Chrome と同じく置くかより先に見て、タイルでない
  値として入りを部分領域で切って通す（自分の区画を持たず、後ろ向きは要る範囲をそのまま入りへ渡す。ADR-208 (4)(e)）。決めは
  プリミティブごと（読み手の和）で、Chrome は読み手ごとに決める（既知の差 ADR-208 (6)(m)）。計画と見積もりの読む範囲の
  後ろ向きも、ぼかしを箱の届きと ⌈3σ⌉ の大きい方で、feOffset を整数のずらしと端数のずらしを外へ丸めたものの和で広げる（描く段は
  箱の届きと整数のずらし）
- feGaussianBlur（CSS の blur() も）と feDropShadow のぼかしは、局所の面の σ が両方の軸とも素通しの境 `filter::MIN_SIGMA`
  （0.03。版に入る定数）未満なら素通しにする（Chrome と同じ。片方の軸だけ未満ならぼかす。ADR-207 (22)・ADR-208 (8)）
- feGaussianBlur は仕様の 3 つの箱の幅で、軸ごとに 3 つの箱の整数の走る和を重ね、1 度だけ丸める（局所の面の x を先、
  y を後。ADR-198 (2)）。区域を持つ擬似のプリミティブは軸ごとに 1 つ（箱ごとではない。箱の間は u64 の和で、RGBA8 に
  置かない。3 つ目の和は 255 × D（D は 3 つの幅の積。d ≤ 1000 で約 2.6 × 10¹¹）まで育つ）。箱の幅 d < 256 は固定小数点の
  式（Chrome と同じ）、d ≥ 256 は正確な割り算（固定小数点の式は 255 を超えうる）。範囲に依らない。箱の走る和は半径に
  依らない手間で求める。σ は局所の面の画素で 532 で頭打ち（d ≤ 1000。版に入る定数）。`edgeMode` は読まない
- feMorphology（ADR-198 (4)(d)・ADR-212）は、軸ごとの半径（プリミティブの座標系の値に軸の倍率を掛け、局所の面の画素へ
  `⌊v + 0.5⌋` で丸める。Chrome と同じに f32 で読み、(半径 × 単位) × 倍率 の順に f32 で掛ける：積がちょうど x.5 になる
  書き方の丸めの向きが合う。負は 0。256 で頭打ち）の窓 2r + 1 の、成分ごとの最小（erode。既定：知らない operator も）・最大
  （dilate）。入りを自分の色の空間の乗算済み 8 ビットに 1 度丸めて読み、局所の面の x を先、y を後に求めて区画に置く（両方の
  軸があれば x の段を中の区画に置く：ぼかしと同じ形。`filter::near_line`）。窓は入りの部分領域の外を透明として含める。行
  （列）ごとに、窓の幅ごとの塊の頭からと尻からの走る最小・最大を u64 の作業領域（ぼかしと同じ置き場）に作って合わせるので、
  手間は半径に依らない（`filter::morph_line`。払いは `morph_line_work`）。後ろ向きは入りを軸ごとに半径だけ広げ、区域は
  dilate が半径だけ広がり erode は入りの区域のまま。両方の半径が 0・壊れた文法（radius を書かない・空・数でない・3 つ以上・
  Chrome の断る数の書き方）は入りをそのまま通す（値を通すだけのプリミティブ：ずらし 0 の feOffset と同じ道）、片方が 0 なら
  その軸の段だけ飛ばす。erode で Chrome が結果を透明にする見切り（頭打ち前の半径の 2 倍 ≥ 入りの箱の幅・高さ。箱は図形の
  箱で、子・子孫の要素の filter が広げた分を含まない）は写さず（ユーザーの判断）、窓の結果を描く：頭打ちを超える半径は
  頭打ちの核の結果。256 以下の半径でも、子孫の filter が図形の箱の外へ広げた中身に差が出る（Chrome は透明、sumie は
  広がった中身を削った絵。既知の差。ADR-212 (4)(a)）。半径に掛ける単位と格子の倍率は sumie の f64 の幾何の値（f32 に丸めて
  掛け、0.5 は f64 で足す）。回した・斜めの群の下（局所の面）の倍率は、描く変形の線形の部分を f32 に丸めて Chrome と同じ式で
  求める（`filter::morph_scale`：f32 の列の長さの逆数を掛けた残りを f64 の行列式で逆にし、もとの行列に f32 で掛け戻した
  対角。f32・f64 の四則と sqrt だけ。積が実数でちょうど x.5 になる半径の丸めの向きが、Chrome と同じに角度ごとに変わる。
  ユーザーの判断。ADR-212 (1)(a)。幾何は f64 のまま）。局所の面の中の枠（`plan::DrawFrame`）は「面の Chrome の倍率 ÷ 面の
  倍率」の比を運び、中の filter は描く変形にその比を掛けてから同じ式で求める（回した要素の filter の層の中の子は外の層の倍率を
  受け継ぐ：変形のない子と、回転だけの層の translate だけの子・feImage が指す要素・向きのない marker の中身は Chrome と同じ
  向き。自分の回転・拡大を持つ子（向きつきの marker の中身も）と、回転に 2 の冪でない拡大か斜めを重ねた層の translate つきの子
  （`<use>` の x・y と、向きのない marker の中身も）は合わないものが残る：ADR-212 (4)(g)(iii)）。transform の数が f32 でちょうど表せない拡大（入れ子の拡大の積・回転との組）と、点から求める外接矩形で、
  Chrome の f32 の幾何の誤差が丸めの向きを決める形は写さない（ユーザーの判断。ADR-212 (4)(g)）。marker の向きと置く変形が
  Chrome と 1 ulp 違う形（端数の座標・2 次曲線・弧・変形つきの祖先の下・入れ子の marker・2 の冪でない拡大の viewBox か中身の
  拡大を持つ marker）の中身の filter も同じ類の既知の差（ADR-212 (4)(g)(iv)）。合成の層（filter・opacity つきの群）の中の子の
  filter が広げた・ずらした結果を Chrome が祖先の層の箱で切る形（拡大した層の中の縁の半端な画素・3 段以上の入れ子の filter：不透明度・混ぜ方の群も 1 段に数える）は
  写さず、窓・ずらしの結果のまま描く（ユーザーの判断。feMorphology に固有でない。ADR-212 (4)(h)）
- feConvolveMatrix（ADR-198 (4)(e)・ADR-213）は、Chrome 158 の出力から割り出した f32 の道で求める（`filter::conv`）。入りを
  自分の色の空間の乗算済み 8 ビットで中の区画に写してから（決まった色の入りは下）、区域の画素ごとに核を当てる：入りの行を上から・画素を左から、成分
  ごとに `acc = f32(acc + f32(k·c))`（核は文書の順の逆。積と和を別々に f32 に丸める：積和を 1 度に丸めない）、
  `r = f32(f32(acc·gain) + bias)` を 0〜1（色は 0〜α）に切って偶数への丸めで 8 ビットに置く。preserveAlpha は乗算を外した値
  （割り算）で R・G・B だけを求め、α はその画素の位置の入りのまま。核・divisor・bias は Chrome と同じ f32 の積み方で読み、
  gain = f32(1/divisor)（既定の divisor は文書の順の f32 の和。0 なら 1）。面積が 28 以上の核は最小〜最大の間を 8 ビットに
  量子化してから当てる（Chrome と同じ。版に入る定数）。核は計画の平らな f32 の表（`Plan` の `fkernels`：プリミティブごとに
  gain・bias・走査の順の核）に計画の FE が 1 度作り、描く段は木を読まない。核はプリミティブの座標系の画素にそのまま当てる
  （拡大・反転でも大きさと向きを変えない。回した・斜めの群の下は局所の面の画素）。文法：order は f32 の積み方で読んで 0 の
  向きに切り捨て（`2.9999999` は 3）、読めないか 1 未満なら 3 × 3。核の数が order の積と違う・面積が 256 を超える・target が
  範囲の外なら透明。target は書かなければ ⌊order/2⌋、書いて読めなければ 0。divisor は書いて読めなければ 1、0 は既定。端：
  duplicate・wrap は読む位置（preserveAlpha の中心も）を端の矩形（自分の部分領域 ∩ filter の領域を内へ丸めた整数の箱）へ
  寄せる・折り返す。出る箱は外へ丸めた部分領域のままで、縁の端数の画素も端の矩形の中の値で埋まる。端の矩形が空なら、入りを
  どこも透明として読む（preserveAlpha でない正の bias だけが出る箱を塗る）。決まった色（feFlood。値を通すだけの feOffset・
  入り 1 つの feMerge・何も折り返さないタイルを通したもの、決まった色で埋まった 1 段のタイル、1 つの端数の feOffset を通した
  ものも）を sRGB の feConvolveMatrix が読むときは、Chrome と同じく、読む箱の全体が決まった色の箱に収まれば（1 × 1 の核で
  preserveAlpha か bias が 0 なら、どの箱でも）、決まった色を 8 ビットに丸めずに乗算済み f32 のまま核を当てる（中の区画を
  持たない。読む箱の全体が決まった色なら区域のどの画素も同じ値なので、1 画素を求めて置く）。丸めるかは計画の段が決める
  （`PlanPrim` の `flat`：出る箱は計画の要る範囲から。描く範囲に依らない。決まりの全体は ADR-213 (2)(e)）。
  none は部分領域の外もそのまま読む。後ろ向きは出る箱を核の届きだけ広げ、duplicate は軸ごとに端の矩形へ寄せ、wrap は軸
  ごとに、はみ出すときだけ端の矩形の全体。区域は核の届きだけ広がり（duplicate は入りが端の矩形の縁にかかる側を部分領域の
  端まで、wrap は部分領域の全体、preserveAlpha でない正の bias も部分領域の全体）、手間は 画素 × 面積（`conv::pixel_work`）。NaN・∞ を作らない：核の絶対値の和・量子化した核の絶対値の和 ×
  |gain|・|bias| が 2¹¹⁸ を超えるか divisor が非正規数なら、核を作らず透明に描く（Chrome は f32 の成り行きの絵：∞・NaN を
  含む。既知の差。境の内は Chrome と同じ。ADR-213 (4)(a)）
- 計画に f32 の表を持つプリミティブ（ADR-217）：表の長さ・手間・作り方は種類ごとに filter 側が決め（`filter::table_len`・
  `table_work`・`build_table`）、見積もりと計画の FE は種類を見ずに呼ぶ。作り方には、描く変形・局所の面の倍率・数の単位の
  枠（外接矩形）・filter の領域・自分の部分領域を 1 つの型（`filter::PrimCx`）で渡す。描く段は計画の表だけを読む

- feDisplacementMap（M4 の単位 E2c。ADR-214。`filter::disp`）：地図（`in2`）の色の 2 つのチャンネルで、`in` のどの画素を読むかを
  決める。地図も `in` も自分の色の空間で読む（仕様では `color-interpolation-filters` は地図だけに効く。Chrome は `in` も通す）。
  画素 p は、c を地図の乗算を外した値（α が 0 なら 0）として、
  (p + 0.5) + (c − 0.5)·E の入る画素（位置がちょうど整数なら小さい側）を読む。E は scale（f32 の数 1 つ。壊れた値・書かない
  値は 0）× 単位の幅（objectBoundingBox は x も y も箱の**幅**）× 描く座標系の倍率（反転なら負）。f32 で有限でなければ全体が透明。
  チャンネルはちょうど R・G・B・A の 1 文字だけで、ほかは A
  - 地図を読む箱：出る箱（自分の部分領域 ∩ 要る範囲）と、`in` の層の箱を ⌈|E|/2⌉ 広げた箱との交わり。地図は、丸めずに読める箱
    （`disp::cover`。プリミティブごとに前向きに進める）がこれを覆えば f32 のまま、覆わなければ乗算済み 8 ビットに置いて読む
    （`PlanPrim` の `flat`。計画の段が決める）。箱は、決まった色・透明を塗る色の段・折り返すタイルで自分の部分領域になり、端数の
    feOffset で動いて縁が残り、部分領域で切れる：箱と印（端数を通ったか・縁が残るか・要る範囲に入りの箱の外があるか・途中で
    8 ビットに置いたか・画像の置き方）だけで決まる。折り返す feTile は、折り返す矩形が値の元の層の箱（決まった色は中身を置く層の
    箱。値を通すだけの段がずらした分だけ動かす：`disp::base_in`・`disp::carry`）からはみ出せば、値を 8 ビットに置く。端数の feOffset を通した値は、読む箱が箱の辺を両側とも覆うときも丸めない。
    拡大・縮小・反転して置いた data: の画像は箱を持つが、描く矩形が元の画素の途中で切れば中身と同じ（`disp::torn`。幾何の段が
    `PlanPrim` の `edge` に置く）。途中の色の段にも、入りを（入りのプリミティブの空間の）乗算済み 8 ビットに置いてから通すものが
    ある：計画の段が色の段の `flat` に `disp::F_LAID` を置き、描く段は地図として読むときだけ置き直す（`Reader` の `map`・`laid`）。
    決まりは `cover` の説明文と ADR-214 (2) に置く
  - 汚れた地図（要素を指す feImage・currentColor の色・別のところから読めない画像を通った値。木の段が `Prim::taint` と
    `FilterUse::dirty` で受け継ぐ。filter の並びで 1 度汚れたら、あとの filter が汚れた値を読まなくても汚れたまま）：Filter
    Effects 1 の tainted filter primitives のとおり、`in` をそのまま通す。Chrome と同じく、自分の部分領域でも filter の領域でも
    切らない。素通しが中身そのものを返した filter の結果は、中身と同じ扱い（次の filter の中身を汚さない。色の空間の変換を
    挟めば汚れる）
  - 届かない地図（地図の層の箱が、地図を読む箱にかからない）：Chrome と同じく地図を読まずに `in` を −E/2 だけ動かす feOffset に
    替える。中身（SourceGraphic）に依らずに決まるものは幾何の段（`disp::layer`）、残りは `zones` の頭で中身の箱から決める
    （`disp::settle`）。層の箱は区域とは別に進める箱で、透明な層も持つ（中身を置く層の箱で切る）。核の要る範囲に入りがかからない
    feConvolveMatrix も、原点に小さい箱が残る（`disp::speck`）。`wrap` の核は、折り返す前に読む範囲が端の矩形をはみ出せば部分領域の
    全体を持つ（`disp::wraps`）。中身を置く層の箱は、木の段が集めた 2 つの箱（`light::content_box`）から、描かれる図形だけの箱と、
    数える図形すべての箱を filter の終わりまで前向きに進めた箱の和にする（塗りのない・見えない図形は数えず、不透明度 0 の図形は
    数える）。木の段が決められない中身（2 つ以上の filter の並び・入れ子の filter の子・根の svg・有限でない変形）は、数える図形の箱を
    描く範囲と外接矩形の和（`disp::snug`）、描かれる図形の箱を、描く範囲を、中身に要る範囲の外へ出る辺だけ外接矩形まで
    広げたもの（`disp::beyond`）とみる。filter の要素が、層にする群（不透明度・混ぜ方。自分も）のただ 1 つの中身なら、Chrome の層はその中身の
    出る箱までしか描かないので、要る範囲を、数える図形の箱を filter の終わりまで進めた箱で切る（木の段が閉じるときに
    見える矩形の効果に印を付ける：`disp::alone`。2 つ以上の filter の並び・ほかにも描くもののある群・mask・clip は切らない：
    既知の差）。局所の面（回転・斜め）では、進めた箱を描く先へ写した外接矩形で切ってから局所へ戻す（`OutEdge::within`）。
    この箱を進めるときは、地図が幾何の段で届かないと決まり feOffset に替わったものも、替える前の ⌈|E|/2⌉ だけ広げる。
    中身をじかに読む折り返さない sRGB の feTile は、中身そのものの地図と同じに扱い、層の箱も中身の箱のまま（`disp::own_map`・
    `disp::of_source`）。feTile は入りに、折り返す矩形の全体を求める。後ろの feDisplacementMap が結果を地図に読むなら、その地図を読む箱から戻した
    範囲で決める（間に何を挟んでも）。重ね（feMerge・feBlend・feComposite）の入りのうち、読み手の要る範囲にかからないものは
    先に捨てる。中身か決まった色を読む範囲のどれかが中身を置く層の箱にかかれば「中身の層が空でない」とみて、そのときは、中身
    そのものの地図はどこでも届き、片方だけが中身そのものの feBlend・feComposite は、どちらの入りも捨てられても、捨てる前の箱の和が
    要る範囲にかかれば部分領域の全体とみる。タイルは、要る範囲が 1 周期に収まれば入りの箱を動かすだけ。片方の入りをそのまま返す
    arithmetic は、値を通すだけの feOffset とみる（`disp::mix_through`。feDisplacementMap のある filter だけ）。局所の面の出力の
    要る範囲は、計画の読む範囲（双線形の 1 画素の余白つき）でなく、写した外接矩形のちょうどの範囲（`filter::local_edge`）から
    始める。計画の `zones` は種類を替えるので、種類を数える所（走査の幅の決め `est_fx_begin`）は幾何の段の種類を、始めから
    替わったもの（`disp::spreading`）も含めて見る
  - 見積もりは `zones` でなく `zones_est`：見積もりの中身の箱は計画より広く、計画でだけ地図が届かなくなることがあるので、
    feDisplacementMap を feOffset に替えずに残し、替わったときの読み手の手間・連鎖の深さ・区画を遅れた値に重ねる（`disp::loosen`。
    値の色の空間も決まらなければ、どちらの空間の読み手も直すとみる）。色の段を前に並べた形では、見積もりが実際の 1.8 倍、回した群の
    下では 5 倍近くになる。層の箱を進める手間は `filter::settle_work` で計画の手間に足す
  - 読む画素の位置の f32 の丸めは、Chrome が `in` を置く層と結果を置く層の 2 つの原点から数える。原点（`disp::origin`）も計画で 1 度
    だけ決め、描く範囲に依らない（`PlanPrim` の `place`。式は determinism.md §2.6）
  - 後ろ向きは `in` を出る箱から ⌊|E|/2⌋ + 1 だけ広く、地図をちょうど出る箱だけ読む（読む箱が入りごとに違うただ 1 つの種類）。描く段は、
    行ごとに読む画素の位置を行の置き場（`rows`）に求めてから `in` を読む。1 画素の手間は scale に依らない（`cost::DISP_PIXEL`）
  - 読む箱の届きは 2·2²² + 2 画素で頭打ち（ADR-214 (1)）。大きな scale の要る範囲は中身の層と走査の幅を中身の箱までに抑え、要る範囲
    いっぱいの中身や連ねた大きな scale は、描く段の見積もりで断る（始めから届かない地図も同じ幅で数える）

- 照明：feDiffuseLighting・feSpecularLighting（M4 の単位 E2d。ADR-215。`filter::light`）：入りの α を高さとする面（z =
  surfaceScale × α）を、画素の中心ごとに照らす。法線はどの画素にも内側の Sobel の式（係数 1/4）を当て、仕様の端の式は使わない
  （Chrome と同じ）。隣が法線の枠（`PlanPrim` の `tile`）の外なら端の画素をくり返し、枠の内で入りの値のない所は透明（高さ 0）。
  枠は自分の部分領域 ∩ filter の領域を外へ丸めた箱で、照明の要る範囲の辺が入りの値の箱の内か同じ所にある側だけ、値の箱の辺まで
  （辺ごとに計画の段で決める：`light::frames` が `plan_back` のあとに 1 度。描く範囲に依らない）。値の箱は段ごとに前向き
  （`light::forward`・`light::bounds`）、要る範囲は値の箱で切りながら後ろ向き（`Back::Frame`）に求め、中身の箱から始める。中身の箱は
  木の段が集める（`tree::build` の `lit`）：図形と画像の箱を f32 の左・上・幅・高さで持ち、要素の変形も関数の並びから Chrome と
  同じ丸めで積み直す（`geom::Chain`。パスの数は f32 の積み方で宣言ごとに 1 度だけ読み直し、曲線と弧の箱も Chrome と同じ f32 の
  演算で求める：`geom::box32`）。箱の辺が画素の境から丸めの分だけ
  出るかどうかで、縁の 1 画素が変わるため。描かれる図形の箱は、同じ描く所（変形・切り取り・層）で続けて描く分をまとめて列に置き
  （`lit::ShapeRun`）、filter の要素か、間の層になる群（不透明度・混ぜ方など）へ 1 度に写す（`lit::drawn`・`lit::close`。混ぜ方の要素を中に
  持つときだけ層になる isolation と clip-path の群は、閉じるときに決める。入れ子の svg の切り取りで全部消えるまとまりは入れない）。
  集めた箱は、照明のある filter の効果のすぐ後ろの 2 つの効果 `EFFECT_VISIBLE`（全体と、描かれる図形だけ）に置き、`FilterUse::vis` が
  その 1 つめを指す（全体は値の箱の始まり、描かれる図形だけの箱は、中身を直に読む所の実際に絵のある範囲：`light::content_box`）。何も描かない中身は面積 0 の箱、箱を決められない形は `Rect::EMPTY` を置いて分け、決められない形は
  限りなしとみる。どれも法線の枠を決めるためだけの箱で、区画と区域の決めには使わない。同じ所で、2 つの入りの合成と、sRGB の
  照明・核 1 つの feConvolveMatrix だけが読む、照明に届く縮めた feImage を、段（mipmap）を使わない双線形で写すことに決める（`light::plain_images`）。
  照明のない filter では何もしない（ADR-215 (3)）。拡散は 定数 × N·L × 色 で不透明、鏡面は 定数 × (N·H)^指数 × 色 で α は
  3 成分の最大。どちらも入りの外も部分領域の全体に値を持つので、区域は部分領域の全体（中身の箱で狭めない）。スポットは向き
  −L·S の冪を掛け、円錐の縁を余弦の差 0.016 の幅でぼかす。画素で変わらない値
  （位置・向き・色・定数・指数。14 個）は計画の f32 の表に作る（`light::table`）：x・y は描く変形で写し、z・pointsAtZ・
  surfaceScale には横と縦の倍率の平均（符号つき）を掛け、objectBoundingBox の z の単位は箱の対角線 / √2。決まった色（feFlood）を
  読む照明は、区域の画素とその隣（枠の内）がどれも決まった色の箱に収まれば、中の区画を持たずに α を 1 つの値で読む（sRGB の
  照明は 8 ビットに丸めない。`light::flat`）。光源は直下の SVG の初めの 1 つだけで、なければ透明。kernelUnitLength は読まない。
  手間は出る画素に比例し、鏡面とスポットは冪を 1 つずつ足す（`light::pixel_work`）。Chrome との残る差は ADR-215 (8)

- feTurbulence（M4 の単位 E2e。ADR-216。`filter::turb`）：仕様（SVG 1.1 §15.24）の Perlin の雑音を、Chrome と同じ丸めの f32 で
  求める。入りを読まず、部分領域の全体を塗る。計画の表（`fkernels`）に、画素 → ユーザー単位の写し・周波数・つなぎ目の格子の数
  （頭の 10 個）、並べ替え 256 個、長さ 1 にして 16 ビットに量子化した勾配 256 × 4 成分 × 2 の 2,314 個を持つ（種は 0 の向きに
  切り捨て、±2147483520 で頭打ち。種ごとの使い回しはせず、使いごとに作る）。画素の点は、画素の中心をユーザー単位に戻して 0.5 を
  足し、周波数を掛けたもの。写しは計画の区域（部分領域 ∩ filter の領域を、あとのプリミティブが要る範囲で切った箱）の左上の
  1 画素手前からの隔たりで求める（Chrome の描く層の原点と同じ。区域は計画が決めるので、範囲の描画で値が変わらない）。つなぎ目（stitchTiles="stitch"）は、部分領域（ユーザー単位。filter の領域で
  切る前）の幅と高さを f32 に丸めてから整数へ切り捨てたタイルに格子が整数個入るように周波数を直し、格子の番号がその数に届いたら 1 度だけ引く。
  オクターブは 9 で頭打ち、負は透明、0 と周波数 0 0（書かない・読めない・片方でも負）は雑音なし（fractalNoise は半透明の灰、
  turbulence は透明）で、表を持たない。手間は 画素 × オクターブ（`turb::pixel_work`）。使う値に NaN・∞ を入れない：写しか直した周波数が
  有限でなければ表を作らず透明、点がどれかのオクターブで f32 をあふれる画素は透明（どちらも Chrome と同じ絵）

- 頭打ち（版に入る定数。ADR-198 (2)(4)）：feGaussianBlur の σ は局所の面の画素で 532、feMorphology の半径は局所の面の
  画素で 256、feConvolveMatrix は核の面積（order の積）が 256 を超えたら透明、feTurbulence のオクターブは 9（ここまで
  Chrome と同じか ±1。核の面積は sRGB の Chrome と同じで、linearRGB の Chrome の崩れた絵は真似ない既知の差）、
  specularExponent（feSpecularLighting と feSpotLight）は 1〜128 に切る、局所の面の拡大の積は行列式の絶対値の 4 倍まで（下）。
  reach はこれらで上限を持つ（越えた先は透明で絵は変わらない。ADR-198 (4)(n)）。feDisplacementMap の scale の reach は、中身を
  filter の領域で切らないので、領域の幅・高さでなく、どの箱の座標よりも遠い 2·2²² + 2 画素で頭打ち（ADR-214 (1)）。feOffset・
  feDropShadow のずらしは 2·2²² + 1 画素で頭打ち（ずらしは要る範囲を平行に動かすだけで大きさを変えない。中身も前の結果も
  幾何の決まった箱 ±2²² の内なので、越えた先は透明で絵は変わらない。ADR-205 (3)）。箱の外の中身は filter の前に箱で
  切るので、大きなずらしでキャンバスへ戻しても描かない（Chrome は描く既知の差。ADR-206 (4)(h)）
- 源（SourceGraphic・SourceAlpha）は filter の領域で切らない：読み手は領域の外の中身も読み、結果は各プリミティブの部分領域
  （⊆ 領域）で切る。部分領域で切った前の結果は外を透明として読む（Chrome と同じ。ADR-205 (3)）
- 端数の feOffset のずらしは、局所の面の画素で ⌊dx + 0.5⌋ の整数（ADR-198 (3)。値 × 単位 × 倍率の積は f64 で求め、1 度だけ f32 に
  丸めてから整数にする。ADR-245 (2)）。feDropShadow の端数のずらしは双線形（下。
  ADR-208 (2)(c)）
- 要素を指す feImage（ADR-209 (1)(2)）：参照先を `<use>` と同じに、filter を使う要素の座標系を部分領域の原点（書かなければ
  filter の領域の原点）へずらして、filter の中身のあとに自分の層へ描く。描く段は層を filter の終わりまで残し（プリミティブが
  読む順は並びの順と違う）、filter の終わりがプリミティブ `K_ELEMENT` の値として区画へ写す。層は、部分領域 ∩ filter の領域と、
  参照先の見える矩形を中身と同じ写しで写したものを、どちらも画素へ写して辺ごとに ⌊v + 0.5⌋ に丸めた箱で、反エイリアス
  なしに切る（Chrome と同じ。ほかのプリミティブの部分領域のように外へ丸めない）。marker を付けた図形を含む参照先は見える
  矩形で切らない（既知の差）。層の上限は その箱 ∩ 後ろ向きの要る範囲で、最後の結果に届かない feImage の層は空。
  参照先（子孫・use の先・symbol の中も）に % の長さがあれば、中身と見える矩形を、ずらしでなく「参照先の最も近い表示の
  領域の矩形（原点 0 0）→ filter の領域で切る前の部分領域」の写し（軸ごとの拡大とずらし。preserveAspectRatio は効かない）で
  描く（Chrome と同じ。表示の領域の幅か高さが 0 ならずらすだけ。数える % と数えない % の一覧と既知の差は
  ADR-209 (1)(e)）。参照先の中の `<image>` は、pattern のタイルの中の画像と同じ道（Skia の段の 3 線形・実数の重み。§6.3 の
  1/16 の重みの双線形でない）で写す。slice が画像を切る画像（写す元の矩形が画像の全体でない：塗りの `geom` の 5 つ目の印）
  だけは §6.3 の素の `<image>` の道のまま（Chrome と同じ。計画と見積もりは開いている feImage の層の数とこの印で見分ける：
  `plan::image::tile_path`。ADR-209 (1)(f)）。feImage を直に読む端数の feOffset は上の整数の
  ずらしのまま（Chrome は端数のずらしを参照先の描きに畳む。既知の差 ADR-209 (4)(d)）。単位と部分領域を解く `Units`・
  `image_sub` と中身の写し `image_map` は `tree::filter` に置く（平らにする段は木の層で、filter のモジュールを使えない）
- feImage の data: の画像（ADR-209 (3)。ADR-198 (4)(i) を改めた）：部分領域に preserveAspectRatio で置き、描く矩形 = 置いた
  画像 ∩ 部分領域 ∩ filter の領域（実数のまま）の縁の画素に覆いを掛ける。写す部分（描く矩形を画像の画素へ戻して外へ丸めた
  矩形）の外は縁の画素で延ばす。写し方は 3 つの道（`filter::raster_sample`。定数は版に入る）：描く面の画素への写しが整数の
  移動に近ければ（描く先の倍率が両方の軸とも 1 との差 `filter::NEAR_TOL`（0.001）未満で、置いた画像の左上が両方の軸とも
  整数との差 0.001 未満）最近傍で元の画素を写し、描く矩形の辺を整数から `filter::NEAR_EDGE`（1/32 画素）の内なら整数へ
  寄せる。そうでなく利用者の座標での倍率が両方の軸とも 1 を超えれば Mitchell の三次の核（B = C = 1/3）を段 0 から、ほかは
  pattern のタイルの中の画像と同じ 3 線形（Skia の段。実数の重み）で、乗算済みの色を引く（`<image>` の §6.3 の 1/16 の重みの
  双線形とは別。image-rendering は効かない）。filter のモジュールは計画のモジュールを使えないので、画素を引く口はトレイト
  `filter::Rasters` で受け、描く段が計画の塗りと画像の段で実装する。Chrome が別の道を通る所（写す部分が端数の三次でない
  写し・最近傍の窓の内の f32 の丸めの穴・三次のあとのずらしを重ねが読む・三次の読みが 1 画素先へずれる列と行）は既知の差
  （ADR-209 (4)）
- feTile の既定の部分領域は filter の領域（ADR-198 (4)(b)）。
  feTile に書いた部分領域も、ほかのプリミティブと同じく filter の領域で切る（Chrome は外まで描く。既知の差 ADR-208 (6)(h)）。
  SourceGraphic を直に（または sRGB の何も折り返さない feTile だけを経て）入りにした何も折り返さない feTile も、どの読み手
  でも部分領域で切る（Chrome はタイルの空間が sRGB ならどの読み手でも切らず、最後の結果では filter の領域の外まで描く。
  既知の差 ADR-208 (6)(p)）
- フィルタの計算面は、範囲に依らない格子と大きさで決める。filter を持つ要素の座標系を軸に平行な拡大と残りの変形に分け、
  拡大の後の画素の格子（局所の面）で計算して、残りの変形で描く先へ写す（ADR-197 (4)・ADR-198 (4)(a)。Chrome と同じ）：
  - 描く変形の線形の部分の項を f32 に丸めて b = c = 0（§6.3 の画像と同じ見分け。拡大・ずらし・反転・180° の回転）なら
    キャンバスの格子で求める。σ・半径は拡大の大きさで、feOffset の dx・dy と feDisplacementMap の scale は符号つきで
    写す。feConvolveMatrix の核と target は写さずにそのまま当てる。照明の光源の x・y と pointsAtX・Y は描く先へ写し、
    z・pointsAtZ・surfaceScale には横と縦の倍率の平均（符号つき。180° の回転は裏返し、大きさの同じ片方の軸だけの反転は 0 で
    平らな面）を掛け、遠い光の向きは軸ごとに倍率を掛けて正規化する（ADR-215 (5)）。feTurbulence は描く先の画素の中心を利用者の
    座標に写して 0.5 を足した点で引く
  - ほか（90° の回転を含む）は、拡大を列の長さ（M·e_x と M·e_y の長さ）にし、格子は利用者の座標の原点に揃え、区域
    （filter の領域・部分領域）は局所の面の格子で外へ丸め、描く先へは双線形で写す（feTurbulence は局所の面の画素の中心を
    利用者の座標に写して 0.5 を足した点で引く。最後の値が色の段の連鎖なら、Chrome と同じく 4 画素の元（連鎖の下の 8 ビットの
    乗算済み。元が feFlood なら丸めない乗算済みの色。区域と段の切る矩形の外は透明）を f64 で混ぜてから、描く先の画素ごとに
    段を当てる。透明を塗る段を含む連鎖では、重みのある画素が区域の外なら、区域の内の画素だけを混ぜた元に段を当てて区域の
    内の重みの和（区域の双線形の覆い）を掛け、区域の内で段の切る矩形の外なら、4 画素それぞれに段を当てた乗算済み f32 を
    混ぜる。linearRGB なら f32 の段で sRGB に戻して 1 度だけ丸める：単位の写しが格子の道と同じ値。ADR-207 (7)）。CSS の filter の並びが色の関数だけなら、回転・斜め
    の下でも局所の面を作らず、描く先の格子の画素ごとに当てる（Chrome と同じ。幾何は描く変形のずらしだけで、90° の回転でも
    領域を空にしない。逆にできない変形は描かない。ADR-207 (8)）。filter の並びは 1 つの連鎖として求める（Chrome と同じ。M4 の単位 E1d。
    ADR-210）：平らにする段が並びを前から 1 度歩いて層と区間に分け、区間ごとに `FilterUse` を並びの順に続けて置く（頭の使いの
    `segs` が区間の数、続きは 0。FB は頭を指す。先を読まない：区切りは今までの型紙だけで決まる）。url の filter は、開いた連鎖が
    あればその区間、なければ層の頭。url の filter のあとの CSS の型紙は同じ層の区間（前の区間の結果の続き。部分領域は限りなしで、
    ぼかしは url の filter の領域の外へも広がる）。並びの頭（前に生きた url の filter がない）の CSS の型紙は層の頭で、続く CSS の
    型紙（木を作る段は引けた url ごとに型紙を切るので、間の url の filter を飛ばすと 2 つ以上になる）は同じ層の区間：書かなかった
    並びの 1 つの型紙と同じ絵になる。その続きが色の関数だけなら、次の url の filter も同じ層の区間にする（頭の色の関数は部分領域が
    限りなしで、url の filter の領域で切らない。Chrome と同じく、url の filter の最後の値が色の段の連鎖なら局所の面を写したあとに、
    ぼかしなどで連鎖が切れればその前に当たる。opacity() のあとで SourceAlpha を読む url の filter と、blur()・drop-shadow() を含む
    続きは畳まず、自分だけの層にする。ADR-207 (8)）。区間がみな色の関数だけの CSS の型紙の層は、頭の使いの `pixel` の印で画素
    ごとに当てる。並びに 2 つ以上あるときの、領域が空か解けない url の filter は区間にしない（飛ばす。url 1 つだけなら使いを残し、
    幾何が空を返して要素を描かない）。全部を飛ばした並びの、描く命令が 1 つで不透明度 1 の群は層にしない（`fold_groups`）。
    絵の文脈（pattern の中身と feImage の参照先の中身）では、Chrome と同じに「層・描く命令 1 つ・層を下ろす」の並びを 2 度まで
    畳む：1 度目（いちばん内の層）は filter のない群なら実数、全部を飛ばした不透明度つきの filter の群なら 8 ビットの α
    （`tree::fold_alpha8`）で掛け、2 度目（その外の層）は、1 度目が外したのが全部を飛ばした不透明度 1 の filter の群だった
    ときだけ、filter のない群を 8 ビットで掛ける（1 度目が実数で畳んだ群なら層のまま：前からの差。ADR-210 (4)(h)）。全部を
    飛ばした不透明度 1 の filter の群はどちらでも層を外すだけ。不透明度つきの filter の群は 2 度目では畳まず、その外の群も
    畳まない。2 度目の畳みは和の型の clip-path つきの群にも掛かる（切り取りは残る）が、mask つきの群には掛からず、1 度目に
    畳んだ群が効く clip-path つきなら外の群は畳まない（木を作る段が閉じた群の種類を外へ伝え（`Open::inner`）、2 度目の群に
    `FOLD_SECOND` の印を付け、平らにする段が塗りを解いてから掛ける。ADR-210 (3)(c)）。参照先のない・種類の違う url の
    clip-path は書かなかったのと同じ。同じ url の mask は、filter のない不透明度の群では書かなかったのと同じだが、全部を飛ばした
    filter の群では Chrome が層をもう 1 つ作る（全部を飛ばした filter の群 2 つと同じ絵：絵の文脈のいちばん内でだけ層がなくなり、
    1 度だけ畳む文脈では層が 1 つ残る）。輪として切った clip-path・mask（`FILT_CUT_CLIP`・`FILT_CUT_MASK`）は、全部を飛ばした
    filter つきの群と不透明度つきの群では書かなかったのと同じに数えず（filter のない不透明度 1 の群は素通し）、全部を飛ばした
    filter つきの群は、不透明度つきでも、どの文脈でも層のままにする（Chrome は戻る参照だけを切って残りをマスクの型の
    clip・mask として掛け、畳めない層を残す。sumie は参照ごと切るので、残る層の左上は要素の外接矩形：Chrome は clip の箱・mask の
    領域との和で、和が左上へ出る形は層のディザの位置が違う。ADR-210 (4)(j)）。
    幾何（`filter::geometry`）は区間を順に 1 つのプリミティブの並びにする：url の
    filter の区間の領域・既定の部分領域・feTile の折り返す矩形は自分の型紙のもの（要素の外接矩形から）、SourceGraphic は前の区間の
    最後のプリミティブ（前の区間の領域で切った結果。自分の領域では切らない）、SourceAlpha は、前に url の filter の区間があれば、
    前の結果の α だけを残す色の段（`ALPHA_OP`）を区間の頭に足して読む。CSS の型紙の区間の色の空間は、今までの url の filter の区間の
    結果の空間（最後のプリミティブの空間。feFlood と feImage は sRGB。なければ sRGB）。返す領域は最後の url の filter の区間のもの。幾何の一時の
    置き場の容量（`fx_caps`）は層ごとの区間のプリミティブと入力の数の和の最大で、見積もりが使いを 1 歩ずつなめて求める。拡大の積 sx·sy が行列式の絶対値の 4 倍を超えれば、大きい方の拡大を
    縮めて積を行列式の絶対値の 4 倍にする（版に入る定数。局所の面の平行四辺形の面積を描く先の面積の 4 倍までに抑える。
    要る範囲（外接の箱）は抑えないので、強い斜め（1000² のキャンバスで skewX(89°) なら箱はおよそ 233 倍）では中身の層が
    大きくなり、見積もりが上限を超えれば `Limit` で断る）。局所の格子は整数 k だけずらす（k は描く先の原点を局所へ写した点
    を ⌊· + 0.5⌋。範囲に依らない整数なので格子は原点に揃ったまま、利用者の座標が大きい（5 × 10⁶ など）要素が幾何の決まった
    箱で切れない。ADR-206 (2)）。要る範囲は、描く先の要る矩形を局所へ写した平行四辺形を局所の格子で外へ丸め 1 画素広げた
    箱（双線形の 4 画素）と区域の交わりで、見積もりは局所の面の画素の数を絶対の量で数える
  - 区域（filter の領域・部分領域）は、写した座標を外へ丸める前に f32 に丸める（キャンバスの格子も同じ。Chrome の f32 の
    写しと同じで、整数の縁が 18.999999999999996 になって 1 行外へ出ない。要る範囲と出力の矩形の写しは f64 のまま外へ丸める。
    ADR-206 (2)）。辺が整数の外へ .001 画素までしか出ていなければ、その整数に置く（内へ丸めるタイルの折り返す矩形と
    feConvolveMatrix の端の矩形は、整数に .001 画素まで足りなくても。キャンバスの格子も同じ。ADR-245 (1)）
  - 部分領域と filter の領域がユーザー単位で交わらなければ（辺が触れるだけも。右と下の辺は f32 の「x + 幅」で、2⁻²⁰ までの重なりは
    重ならない）、同じ画素に掛かっていてもそのプリミティブは空。feTile（領域の外まで敷く）と、汚れた地図の feDisplacementMap（`in` を
    そのまま通す）は除く（ADR-245 (3)）
  - 局所の面の中の節の変形は、線形の部分が面を作った使いの変形とビットで同じなら、線形の部分を局所の写しそのものにし、
    ずらしだけを写す（`D·T⁻¹·T` の丸めの残りで、同じ要素の filter の並びや子の群が 1 列ずれたり局所の面になったりしない）。
    子が自分の拡大・回転を持つときの残り（b・c に 10⁻¹⁶ ほど）は許しを入れずに f32 の 0 で見分ける（ADR-206 (2)）
  - 最後の写しは、描く先の画素の中心を局所へ写し、最後の値を置いた空間（linearRGB か sRGB）の乗算済み 8 ビットの 4 画素
    （最後の区域の外は透明）を双線形で混ぜる。重みは 2 通り（Chrome と同じ。ADR-246）：sRGB に置いた画素（SourceGraphic・
    区画・その折り返し）をそのまま写すときは、`<image>` の双線形と同じ 1/16 の重みの整数（重みも和も切り捨て）。ほか（linearRGB の
    値・色の段の連鎖〔深さの上限で区画に置いた色の段も〕・空間の違う値を通したもの・α だけのもの・決まった色・`data:` の画像の
    feImage・要素を指す feImage だけで終わるものと、いちばん内側にあるものが pattern のタイルの filter）は f64 の重みで、linearRGB
    なら乗算を外して sRGB に戻し、混ぜた α を掛けて 1 度だけ丸める（ADR-206 (2)）。1/16 の重みのときは、写した点を f32 に丸めてから取る（直角の回しで画素が格子に乗るとき、丸めの残りで隣の
    画素を 1/16 混ぜない）。Chrome が縁を矩形の被覆で切る形（ぼかし・feTile・値のまま通した要素の feImage と、縮む向きの倍率が
    0.8 を下回る面。斜めなら 21.1° から）は、4 画素のどれかが最後の部分領域か、値を作った段（ぼかし・feTile・要素の feImage）の
    部分領域（通したずらしだけ動かす）の外の画素だけ f64 の重みにする（縁の画素の差は既知の差）。
    0.8 を下回る面では、最後の値の箱（計画が、中身の箱を前向きに 2 度運んで決める。`ink_box`・`light::last_box`・`PlanFilter::tight`）の
    外の画素も：影や塗りつぶしと重ねて箱が中身より広がれば、中身の縁は 1/16 のまま。中身の箱は、節のパスの外接矩形を線の角と端の
    ゆとりまで広げ、節の座標・filter の利用者の座標・局所の画素のそれぞれで外へ丸めたもので、描く範囲・clip・mask では切らない。
    絵のない値（透明な塗りつぶし・指す先のない feImage・升に絵のない feTile）は箱を広げない。ほとんど整数の移動の写し（局所 → 描く先の倍率と 1 の差・傾き・写す層の
    左上の写り先と整数の差が、どれも 0.001 以下。`filter::copies_nearest`）は、値の種類にも pattern のタイルにも依らず、重みを取らずに
    点の入る画素をそのまま写す（最近傍。sRGB に戻した 8 ビット）。写す層の左上は、中身を読まない filter では利用者の座標の原点。中身を
    読む filter・feFlood の最後の値に届く filter・端数の feOffset から値を通すだけの段だけを挟んだ値では、中身の広がり・途中の値の箱・外の
    切り抜きで動くので、中身に要る範囲・中身の和・最後の区域・キャンバスを写した箱の外接（1 画素広げる）のどこでも窓の中のときだけ
    最近傍にし、点しだいなら f64 の重みにする（`filter::copies_nearest_in`）。端数の feOffset の値は、どこも窓の外でも f64 の重み。
    `data:` の画像の feImage が最後の値に届く filter は、窓の中でも f64 の重み。どれも計画が決め、描く範囲に依らない
  - 局所の面の中の non-scaling-stroke：太い線は外形を描く先の座標で作って局所へ戻す（filter の有無で描く先の太さが
    変わらない）。描く先の太さ (w, 0)・(0, w) を描く先 → 局所で写して ADR-106 の測り方（max + min/2）で測り、両方 1 以下
    なら細い線（α は平均）にする。細い線の破線の長さは局所の画素で区切る（向きで変わる既知の近似。ADR-206 (2)）
  - pattern のタイルの中身と marker の中身の filter も、仕事ごとの枠（タイルの枠・marker の頂点ごとの枠）の中で同じ見分けで
    描く。タイルの filter の中身は、窓の要る範囲で 1 度描く（端で分けて描き直さない。ADR-206 (3) を ADR-218 が改める）
  - 逆にできない変形・行列式が 0 か有限でない変形の下の filter は描かない（Chrome と同じ。ADR-206 (2)(h)）
- 近くの画素に依るもの（ぼかし・morphology・convolve・displacement・照明・offset）は、範囲を描くときは、中で計算する範囲を
  reach の分だけ広げる。
  連鎖では reach を足し合わせる。広げる量が決まらないもの（feTile・`edgeMode` が `wrap` の feConvolveMatrix）は入力の
  部分領域の全体を求める（ADR-198 (4)(n)）。feTile の後ろ向きは軸ごとに、要る範囲が周期以上にまたがるか折り返すときだけ
  タイルの全体、ほかは写した区間にする。`wrap` の feConvolveMatrix も軸ごとに、読む箱が端の矩形（自分の部分領域 ∩ filter の
  領域を内へ丸めた箱）をはみ出すときだけ端の矩形の全体、ほかは読む箱にする（ADR-213 (5)(c)）。`duplicate` の
  feConvolveMatrix は端に寄せる読みで reach が order で決まり、feImage は入力のない源なので、全体を求めない
- 描く段の形（ADR-206 (1)）：表示の並びは filter を持つ群ごとに PUSH → FB（filter の並びの層ごとに 1 つ。後ろの層から。層は
  連鎖で、並びがふつうは 1 つの層：ADR-210 (2)）… → 中身 →
  FE … → clip → mask → POP。要素を指す feImage を持つ filter は、中身のあと・その層の FE の前に IB → 参照先の中身 → IE を
  feImage ごとに、区間の順・プリミティブの順に並べる（層は FE まで残る。見積もりと計画は残した層のバイトの和を山に数える。計画は
  層とプリミティブを前から順に照らす：同じ型紙を 2 度使う連鎖でも 1 対 1。ADR-209 (1)(6)・ADR-210 (2)）。中身のない filter の群も並びに出す（userSpaceOnUse の領域の feFlood を描く）。各プリミティブの
  区域は、範囲に依らない前向きの箱 F（入力の区域から決まる）・後ろ向きの箱 B（読み手が要る範囲。ぼかしは箱の届きと ⌈3σ⌉ の
  大きい方、feOffset は端数のずらしの外へ丸めも。ADR-208 (4)(e)）と部分領域 SR の交わり
  Z = F ∩ B ∩ SR で、filter の出力の矩形は最後の Z。範囲の描画は範囲から戻した B'（ぼかしは箱の届き、feOffset は整数のずらし。B' ⊆ B）で Z' = Z ∩ B'
  だけを求める（B' は範囲について単調なので、範囲の画素は全体の切り出しと同じ）。結果は「遅れた値」（元・整数のずらし・切る矩形）で持ち、feFlood・
  feOffset・入り 1 つの feMerge・σ が両方の軸とも素通しの境の未満（0・負を含む）か壊れた値のぼかしは区画に置かず、色の段と
  座標だけの段の feTile は連鎖に入る（深さの上限と、入りを自分の空間の 8 ビットに置く feTile は区画に置く。§6.4）。区画は filter ごとに同じ大きさで、番号は計画の
  段が最後の読み手のあとで空ける貪欲で決める。見積もり（`est_op`）と計画（`plan_op`）は同じ歩きで FB・FE を扱い、区画の
  大きさ・数・手間は `cost`・`filter` の 1 か所の式

---

## 7. 文字とフォント

### 7.1 フォントの読み取り（font。ADR-29・ADR-36）

中のモジュール（M5 は単位に分けて作る：N 足場・U Unicode の表・F 書体の表と選び方・G 輪郭・O OpenType の組版・K AAT の組版・V 可変・
H 組版の骨・L 位置・S 文字の値と節・T 木・P 描く。括弧の中はその単位）：

| モジュール | 中身 |
|---|---|
| `bytes` | 範囲を確かめる読みの口（大きい桁が先の数・範囲の切り出し・同じ大きさの記録の並び） |
| `sfnt` | 入れ物の頭（1 書体・TTC）と表の一覧 |
| `basic` | 登録した書体の記録（`FaceRecord`）と、書体を読む口（`Face`：表の範囲・送り・左の余白） |
| `varstore` | 可変の差分の置き場（GDEF・HVAR・MVAR が同じ形を持つ） |
| `set` | `FontSet`。`spec` は書体の指定（名前の並び・太さ・幅・傾き・大きさ・軸の値） |
| `cmap` | 字から字形の番号（形 0・4・6・12・13・14）と、持つ字の範囲の並び（F） |
| `name` | 書体の名前（ID 1・6・16）と、様式の名前からの太字・傾きの印（F） |
| `metrics` | 太さ・幅・傾き・高さ・可変の軸の範囲と名前つきの実体（F） |
| `set/index` | 集まりの索引：名前 → 書体、書体 → 持つ字の範囲（F） |
| `select` | 総称と名前の並び・名前の当て方・家の中の照合・太字の書体と斜体の書体の見分け方（F） |
| `fallback` | 字のまとまりごとの書体の引き：主な書体と代わりの書体（F） |
| `outline` | 字形の輪郭を 1 em の座標のパスにする口（`Outlines`・`Vary`・`Scratch`）と、点の並びを曲線にする段 |
| `glyf`・`cff` | TrueType の字形（単純・複合）を点の並びにする段と、CFF の表・Type 2 の命令の並び |
| `axes`・`var` | 書体の指定から可変の軸の値を作り、正規化して座標の番号を付ける口（`Variations`）と、座標で動く送り・高さ（V） |
| `gvar` | 可変の点の差分（`Vary` の実装。V） |
| `vert` | 縦書きの送りと原点（`vhea`・`vmtx`・`VORG`。V1。組版にはまだつないでいない） |

- sfnt の表を共有したバイト列の上で読む。読む口は `font::bytes` の範囲を確かめる関数だけ（範囲の外は `None`）。表は「あると言った長さ」で
  なく、手元のバイト列の範囲で切ったものを渡す。記録の並びも、手元に全部がある記録だけを数える
- 入れ物の決め：頭が `00 01 00 00`・`OTTO`・`true` の 1 書体と、版 1・2 の TTC を読む（`typ1` は読まない）。表の重なりは許す。同じ名前の
  表が 2 つあれば前のもの（長さ 0 の行は除く）。一覧の並び・検査和は見ない
- 要る表は `head`・`maxp`・`hhea`。ないか短い書体と、upem（1 em の大きさ）か字形の数が 0 の書体は壊れた書体として飛ばす（upem で割るので、
  0 は NaN・∞ を作る）。仕様の範囲（16〜16384）の外の upem は、0 でなければそのまま使う。`hmtx` がないか短い書体は飛ばさない
  （組が 1 つもなければ送りは「ない」、途中で切れていれば手元の最後の組の送り）
- 位置（`Offset16`・`Offset32`）の 0 は「ない」（NULL）として読む
- 壊れた 1 書体が集まり全体を断らせない：1 つの TTC の書体の数（256）と 1 書体の表の数（256）に版に入る頭打ちを持ち、超えた書体は飛ばして
  報告に載せ、超えた表はないものとみなす。`FontLimits` を超えたときだけ `Limit`
- 可変の差分：座標は正規化した F2DOT14、領域の重みと差分は 16.16 の整数で計算する。重みは軸ごとに、割り算と積で 1 度ずつ四捨五入し、
  差分を書体の単位の整数にする丸め（半分は大きい方へ）は 1 か所（`round_delta`）。重みは座標ごとに 1 度だけ求める。軸（64）か領域
  （2,048）の頭打ちを超える置き場は、ないものとみなす。列の数が 2,048 を超える差分の表は、差分 0
- 番号の型を分ける：字形（`GlyphId`）・書体（`FaceNo`）・可変の座標の組（`CoordsNo`）・輪郭（`text::OutlineNo`）・木の節
- 輪郭の鍵（`OutlineKey`）は、書体・座標の組・合成の傾きと太さ・字形の番号。輪郭は 1 em を 1 とする座標で持つので、文字の大きさは入らない
- 表：
  - 共通：head・hhea・hmtx・maxp・cmap（形式 0・4・6・12・13・14）・name・OS/2・post・glyf・loca・CFF・STAT（`trak` を当てるか
    の判定）
  - OpenType の組版：GDEF・GSUB・GPOS・`kern`（OpenType の形。版 0）
  - AAT の組版（macOS のシステムのフォントの約 2 割。787 書体のうち 165 が `morx` を持ち GSUB を持たない。Times・Helvetica・
    Courier・Apple Chancery・GeezaPro など）：`morx`（副表の形 0 並べ替え・1 文脈・2 合字・4 非文脈・5 挿入）・`kerx`
    （と `ankr`）・`trak`・`kern`（Apple の形。版 0x00010000、副表の形 0〜3）・`feat`（種類ごとの旗）・`ltag`（言語の札）
  - M6 で縦書き（vhea・vmtx・VORG）。可変フォントは fvar・gvar・avar・HVAR・MVAR（M5。ADR-219 (1)）
- 組版の方式の選び方（HarfBuzz と同じ。横書きは手元の `hb-shape` 15.2.0 と Chrome 159 で確かめた。縦書きは M6 で確かめる。ADR-36・ADR-235）：
  - 置き換え：横書きは `morx` があれば AAT（GSUB があっても）、なければ GSUB。縦書きは GSUB があれば GSUB
  - 位置（2 段。ADR-42・ADR-235）：(1) `kerx` があれば `kerx`（GSUB と GPOS の両方を当てるときを除く）、なければ GPOS (2) (1) で
    `kerx` を当てず、かつ GPOS を当てないか、その区切りの文字の種類と言語で選んだ GPOS の feature の組に `kern` がないなら、`kerx` が
    あれば `kerx`、なければ `kern` 表（OpenType の形か Apple の形）
    - Arial の GPOS はヘブライ文字とアラビア文字の組に `kern` がないので、その区切りの中の数字は `kern` 表で詰まる
    - `morx` のない書体の GPOS に `hebr` の組がなければ、ヘブライ文字の区切りには GPOS を当てない（`DFLT` の組があっても）
    - GPOS を当てたあとの `kerx`・`kern` 表（OpenType の形も）は、行に沿う対の副表だけ
    - `kern` 表は（`kerx` は違う）、文字の種類の組版の規則が許すときだけ：ラテン・ギリシャ・キリル・漢字・かな・ハングル・アラビア・ヘブライ
      などでは当て、タイ・ラオ・クメール・ミャンマー・チベット・モンゴル・インド系・ジャワ・ティフナグ・ンコなどでは当てない（どちらも
      例。178 の文字の種類は単位 O が全部測った。ADR-235 (3)）。ただし、書体の GSUB にその文字の種類の名前がなく、`DFLT` か `latn` が
      選ばれたときは、当てないのはタイ・ラオ・クメールだけ。`mymr` が選ばれたミャンマーも当てる（ADR-237 (3)）
  - `font-kerning: none` は `kern` の feature と、`kerx`・`kern` 表の、対と状態機械のカーニングを当てない（`kerx` の形 4 の結びと、行から
    離れる形 1 は残る。§7.2 の K）
  - `trak`：方式と別に、`trak` と `STAT` の両方を持つ書体だけに当てる
- 字形ごとの上限（版に入る定数。`Limits` に入れない）：CFF の字形の命令は仕様の上限（積み上げ 48・副手続きの呼び出し 10 段）と
  字形ごとの手間の上限、複合の glyf は入れ子と部品の数の上限、字形ごとの点の数の上限。超えた字形・壊れた字形は輪郭を空に
  して警告する（文書は断らない。ADR-34）
- 組版の上限（版に入る定数）：区切りの中の文字の数に比例する、GSUB・GPOS の lookup の当てはめの回数・文脈の照合の歩数・
  `morx`・`kerx` の状態機械の歩数（「進めない」旗で同じ字形に留まり続けうる）の上限と、入れ子の lookup の深さの上限（GSUB の
  型 5・6、GPOS の型 7・8 はほかの lookup を呼ぶ。拡張の型 7・9 を通しても同じ。`morx` の文脈の副表が呼ぶ置き換えも同じに
  扱う）。入れ子は明示の積み上げで書く。超えたら、それ以上当てはめずに続ける（決定的。輪郭は空にしない）
- 表が壊れていれば、その表がないものとして扱って警告する（GSUB が壊れていれば置き換えなし、など）。AAT の表は、一部だけが壊れていれば
  読めた所までを使う（`feat` だけは、一部でも壊れていれば全部を使わない。§7.2 の K）
- `FontSet::new` で書体ごとの索引を作る：基本の表の数（今ある分）と、書体名・太さ・幅・傾き・輪郭の表の有無・cmap の範囲の並び（文字
  ごとに「その文字を持つ書体」を引く）。組版の表（GSUB・`morx` など）はなめない（ADR-219 (13) (a)）。書体名は name 表の Unicode・Windows の名前
  （UTF-16BE）と Mac の名前（Mac Roman と、古い文字コードの 13 個の名前）を読み、ASCII の大文字小文字だけを無視して比べる（std の
  `to_lowercase` を使わない）。手間と確保を `FontLimits` で数え、中止の印を見る
- 組版の手間の見積もり：木を作る前に、木を作る段と同じ関数で文字を実際に組んで、払った手間とできた量を数える（ADR-219 (13) (a)）。照合の
  集まりで「手間の見積もり ≤ k × 実際」を目標にする（k は M5・M7 で決める。NFR-05）
- 絵文字の書体（Apple Color Emoji は sbix と glyf の両方を持ち、glyf の字形はほぼすべて仮の輪郭）：その文字の sbix の絵が
  ある書体は、その文字を持たないと数える（字ごとに数える。ADR-40・ADR-56 (2)）。M0 で、raster-images なしの resvg は
  Apple Color Emoji を選んで何も描かない（送りの幅だけ空く）と確かめた。glyf も CFF も持たない書体（sbix だけ・ビットマップ
  だけ）は、これまでどおり字を持つと数えない（ADR-43）

単位ごとの決め（足す単位が、自分の行の下に書く）：

- F（表の読みと索引）：
  - 索引が読むのは `cmap`・`name`・`OS/2`・`head`・`hhea`・`post`・`fvar`・`sbix` だけ
  - `cmap` の副表は、(3,10)・(0,6)・(0,4)・(3,1)・(0,3)・(0,2)・(0,1)・(0,0)・(3,0)・(1,0) の順で最初の読める形を使う。形 13 は、ほかに
    ないときだけ使って印（`last_resort`）を付ける。(3,0) があれば、U+0000〜00FF を主な副表で引けないとき、U+F000 を足して引く。(1,0) は
    字を Mac Roman のバイトに直して引く
  - 区切りは、終わりの字が減らない間だけ使い、字は終わりがその字以上の最初の区切りで引く。索引の範囲も同じ区切りから作るので、
    重なった区切りがいくつあっても 1 つの字を 1 度しか数えず、引いた答えと食い違わない
  - 字形の番号が字形の数の外なら「ない」。副表が言う長さ（`length`）は見ずに、表の終わりまで読む
  - 名前は、Unicode・Windows の UTF-16BE と Mac Roman を、すべての言語で読む。ほかの Mac の符号化は、macOS の書体の 13 個の名前
    （「华文黑体」など）だけを `name::MAC_NAMES` の表で読む。ID 16 が家の名前で、同じ言語（platform・符号化・言語）に ID 16 のある ID 1 は
    「太さまで入った家の名前」、ない ID 1 は家の名前。組の崩れた UTF-16 の名前は捨てる。まとめる家の名前は英語を優先
  - 太さは `OS/2` の値のまま（10〜1000 の外は 400）。`OS/2` のない（か、太さの欄の前で切れた）書体だけは、`macStyle` の太字の旗があれば 700、なければ 400
  - 太字の印は、旗（`fsSelection`・`macStyle`）か、様式の名前に bold・black・heavy を含むこと。傾きの印は、旗か italic・oblique・inclined を
    含むこと。ほかに、様式の名前が regular か italic そのものである印を持つ。様式の名前は、英語の ID 17 の最初、なければ英語の ID 2 の最初。
    `post` の角度では決めない。太さが 600 以上かと、印が macOS と食い違う書体の表は、選ぶ側が見る
  - 高さは `hhea`。上が 0 以下なら `OS/2` の typo、それも 0 以下なら win（USE_TYPO_METRICS の旗は見ない。Chrome の macOS と同じ）
  - 「持つ字」：輪郭の表（`glyf` と `loca`、または `CFF`）のない書体は 1 つも持たない。`sbix` の絵のある字は持たない（`cmap` を引けば
    字形はある）。サロゲートは数えない。大きさの組が 1 つでもある `sbix` を持つ書体には、印（`Metrics::pictures`）を付ける
  - 1 つのファイルの中で、`cmap`・`sbix` の位置と、字形の数と、輪郭の有無が同じ書体は、範囲を 1 度だけ作って共有する
  - 頭打ち（数は determinism.md §8.1）は「歩」（数え方も同じ所）と、できるものの数で置く。書体ごとの頭打ちか
    ファイルごとの頭打ちを超えた書体は `SkipReason::TooComplex` で飛ばし、足しかけたものを戻す。頭打ちはファイルを移ると戻るので、
    ほかのファイルの書体には響かない

- F（書体の選び方。`select`）：
  - 名前は、家の名前 → 太さまで入った家の名前（同じ言語の ID 16 がある ID 1）→ PostScript の名前の順に当てる。全体の名前（ID 4）では当てない。
    太さまで入った家の名前で当たれば、その名前の書体だけが相手。macOS の書体の一覧に出ない書体も、PostScript の名前で当てる
    （Chrome は当てない。わかっている差）
  - PostScript の名前で当たった書体は、そのまま使う。太さ 600 以上・傾き・100% より狭い幅・広い幅を求められて、その書体がそうでない
    ときだけ、同じ家の全部を相手に照合し直す。可変の書体は、軸を当てる前の姿（名前が指す既定の実体）で見る（Chrome と同じ。
    「STIXTwoText-Italic」に太字の立体を求めれば、同じ家の立体になる）
  - 家の中の照合は CSS Fonts の幅 → 傾き → 太さ。可変の書体は、傾きと太さを軸の範囲で照らす。幅は、軸があっても書いてある段
    （`usWidthClass`）だけで照らす（Chrome と同じ。`system-ui` に狭い斜体を求めると、幅の軸のない斜体の書体になる）。同じ順位なら、
    太字の書体でない方 → 様式の名前が `Regular` か `Italic` の方 → `FontSet` の順で先の方
  - 太字の書体：例外の表 → 太さ（可変なら、軸で届く値）が 600 以上か、太字の印。斜体の書体：例外の表 → 傾きの印。見分け方は
    `select` の 1 か所だけに置き、照合・選び直し・合成（単位 L。`select::face_style`）のすべてがこれを見る。例外の表（14 書体）は、
    旗とも名前とも太さとも食い違って macOS が扱う書体で、PostScript の名前で当て、集まりを作り終えるときに印を付ける
  - `wght` の軸の範囲が 1〜1000 の外に出る書体（Skia）は、目盛りが CSS と違うとみて、300・400・700・900 の段から、家の中の照合と同じ
    CSS Fonts の順で選ぶ（幅を 100% のほかに求めれば、700 の段はない）。V が軸の値に使う段は書体の名前つきの実体から選ぶが、Skia では同じになり、Chrome の答えとも同じ
  - 傾きの軸で求めた向きに傾くか（`FaceStyle::slants`）：`italic` は `slnt` か `ital`（1 に届くもの）、`oblique` は `slnt` だけで見る（V の軸の動かし方と同じ）
  - 総称は、引用符のない `serif`・`sans-serif`・`cursive`・`fantasy`・`monospace`・`math` と、引用符があっても効く `system-ui`（どれも大文字と
    小文字は同じ）・`BlinkMacSystemFont`（書いたままの形だけ）。呼び手の並びに置き換えるだけで、言語では替えない。`emoji`・
    `ui-serif` などは総称とみない（名前として当てる）

- F（代わりの書体。`fallback`）：
  - 探す順は、`font-family` の並び → 字の言語の並び（`fallback_ja` など。言語の札から 4 本のどれかを選ぶか、選ばない）→ いつもの並び
    （`fallback`）→ `FontSet` の順。答えはこの設定と `FontSet` の順だけで決まり、並びが空の言語は、言語がないのと同じ答えになる
  - 主な書体は、`font-family` で最初に当たった名前から照合した書体（字を持つかは見ない）。1 つも当たらなければ、代わりの並びの、使える書体のある
    最初の当たり、それもなければ `FontSet` で最初の、使える書体の家から（使える書体：字を 1 つでも持ち、`cmap` が形 13 だけでない）。
    使える書体が 1 つもなければ 0 番とし、何も持たないとみる
  - 1 つのまとまり（書記素）は 1 つの書体で描く。まとまりの全部を持つ書体 → 基の字（最初の、記号でない字）を持つ書体（ほかの足りない字
    （多くは記号）は、その書体の .notdef）→ 主な書体（全部が .notdef）の順に、並びの全部を見る
  - `font-family` の家では、照合で選んだ 1 書体だけを見る。それが持たなければ、同じ家のほかの書体が持っていても次の家へ進む（Chrome と
    同じ。Gill Sans のふつうの太さの文で、「đ」だけが同じ家の極太になることがない）。代わりの並びと `FontSet` の順では、その家の、
    持つ書体だけを相手に照合する
  - 字は、そのままか、正準に分解した形で持てばよい。まとまりを合成した形（NFC。見えない字も入れたまま合成する）で持ってもよい。
    字形の列を作る側が、書体の持つ形に合わせる
  - U+00A0・U+2000〜200A・U+202F・U+205F は U+0020 を、U+2010 は U+002D を、U+2011 は U+2010 か U+002D を持つ書体なら「持つ」とみる
    （その書体の空白やハイフンの字形で描く。Chrome と同じ）。字形と幅を作るのは、字形の列を作る側
  - Default_Ignorable・制御文字・U+2028・U+2029 は数えない（描かないので、これがないだけで書体を替えない）。ただし、ハングルの埋め草
    （U+115F・1160・3164・FFA0）と速記の制御（U+1BCA0〜1BCA3）は、ふつうの字と同じに数える（`font::fallback::counts`。Chrome と同じ）
  - 異体字セレクタ（U+FE00〜FE0D・U+E0100〜E01EF）の付いた字は、組を持つ書体を先に探し、なければセレクタがないものとして探す（見る
    のは、まとまりの最初の 1 組）。U+FE0E・U+FE0F は見ない
  - `sbix` の印のある書体は、2 字以上のまとまり（数えない字を除く。合成して 1 字になるものは 1 字とみる）を持たないとみる。Apple Color
    Emoji の数字と U+20E3 には輪郭があるが、組むと絵だけの字形 1 つ（キーキャップ）になり、輪郭は仮のものしかない。ADR-56 (2) の
    「字ごとに数える」だけでは選んでしまい、何も描かれず、報告にも載らない。地域の印（U+1F1E6〜1F1FF）だけのまとまり（国旗）は別で、
    持つとみる
  - 字形の列を作る側は、`sbix` の印のある書体では、書体の持つ形に合成・分解したあとの字を**1 字ずつ組む**（合字などで、何字かを 1 つの
    字形にまとめない）。国旗は、絵の字形にならずに、国の 2 文字（点線の枠の J と P）で描ける。間に U+FE0F や U+200D があっても、続けて
    並ぶ別々のまとまりでも同じ
  - 字形の列を作る側は、足りない字を `Missing` のとおりに .notdef にする（`cmap` を引き直して決めない。絵文字の書体が主な書体のとき、
    キーキャップは字形を引けるが、持たないとみる）。異体字セレクタの付いた字も、ふつうの字と同じに、書体の持つ形に分解して描く（「≉」＋
    U+FE00 を、U+2248 と U+0338 だけを持つ書体で描くとき）
  - 私用の字のあるまとまりは、`FontSet` の順では探さない（主な書体を `FontSet` の順から取ったときは、その書体だけを見る）。`cmap` が形 13 だけの書体（LastResort）と、字を 1 つも持たない書体は、
    `font-family` で名指ししたときだけ使う
  - Chrome との、わかっている差（上に書いたもののほか）：可変の書体の実体の PostScript の名前（`KefaIII-Bold`）では当たらない。Chrome が
    知らない各国語の名前（`ヒラギノ角ゴシック W6`・`黑體-簡`）でも当たる。U+FE00 の付いた数式の記号（`⊕︀`）は、その形を持つ書体で描く
    （Chrome は書いた書体のふつうの形）。U+0340・U+0341・U+0344 の付いた字は、正準に等しい字を持つ書体で描く（Chrome は、その記号を
    持たない書体なら替える）。輪郭が空の濁点・半濁点（U+3099・U+309A）だけを持つ書体も「持つ」とみる（索引は輪郭を見ない）
  - 覚えは、答えを決めるものだけを鍵にする：並びの当たり（家の番号）は名前の並び、`font-family` の並びの答えは（まとまり・名前の並び・
    太さ・幅・傾き）、代わりの並びの答えは（まとまり・言語・PostScript の名前をそのまま使うかを決める 4 つ）、`FontSet` の順の答えは
    （まとまり）、家の中の照合は（家・まとまり・太さ・幅・傾き・代わりの書体としてか）。
    並びの当たりのほかには、どれにも、何を探す回りか（異体字の組・まとまりの全部・基の字）が入る。文字の大きさは入らない。覚えの有無で答えは変わらない（試験が、
    まとまりごとに覚えを捨てた答えと照らす）。覚えは、鍵の語とビットで分かれる 2 進の木で引く。並べた配列に差し込むと、字の種類の数の
    2 乗の手間になる（漢字 4 万種 × 太さ 2 つで 2³¹ を超えた）

- G（輪郭と字形ごとの上限）：
  - 口：`Outlines::open`（書体 1 つの輪郭の表。`glyf` と `loca` がそろえばそれ、なければ `CFF `。どちらも読めなければ `None`）と
    `Outlines::draw`（字形 1 つを、置き場の命令と座標の並びの後ろに足し、状態（読めた・壊れている・上限を超えた）と厳密な外接矩形を
    返す）。座標は 1 em を 1 とし、y は上が正。2 次は 2 次、3 次は 3 次のまま。輪郭はいつも閉じる。CFF2 は読まない
  - 壊れた字形と上限を超えた字形は、輪郭を空にして状態を返す（警告は T が載せる）。部品が 1 つでも壊れていれば、字形の全部が空
  - `glyf` は 3 段：点の並びを作る → 可変の差分を足す（`Vary`。V の `gvar` が、単純な字形の点・複合の字形の部品の位置・送りと余白を
    表す仮の点 4 つに足す）→ 曲線にする
  - 横の位置（CoreText と同じ）：単純な字形は、部品として使うときも、それぞれ（左の余白 − 頭の xMin）だけ横にずらす。複合の字形
    そのものはずらさない（`USE_MY_METRICS` は輪郭に効かない）。左の余白が読めなければずらさない
  - 複合：部品のずらしに変形を掛けるのは、SCALED_COMPONENT_OFFSET があり UNSCALED_COMPONENT_OFFSET がないときだけ。点どうしの合わせは、
    親が置いた点と、変形したあとの部品の点。点が 1 つの輪郭は描かない（番号には数える）
  - CFF の命令の並び：引数の数が合わない・決まっていない命令・番号の外は壊れた字形。`endchar`・`return` がない並びと、移動のない線
    （原点から）は受ける。引数の終わりの余りは、hint の命令だけで許す。値は 16.16 の整数で、`random` は 1/2。`endchar` の 4 つの引数
    （古い合成）は、StandardEncoding の土台とアクセントを 1 段だけ重ねる（CID の書体では壊れた字形）
  - CFF の FontMatrix（CID の書体は、字形の FD のものと上の DICT のものの積）：書いてあるとおりに掛ける。ただし次のものは 1/upem 倍と
    読む：書いていない・1/upem との差が 2⁻¹⁰ の内・有限でない・つぶれる・大きさが 1/upem の 1/256〜256 倍の外・ずらしが 256 em を
    超える。既定（0.001 倍）とちょうど同じ行列は、どちらの DICT でも 1/upem 倍とみなす（両方なら 1 度だけ）
  - 輪郭の向きは、書体に書いてあるまま。CoreText は輪郭の一部を裏返して返すので、macOS の Chrome では、重なりが白く抜けるか、抜ける所が
    埋まる字がある（システムの 777 書体・約 235 万字形のうち 408。Avenir Next Condensed の DemiBold Italic の `ø` など）
  - CoreText と違うが、手元の本物の書体に 1 つも当たらないもの：点どうしの合わせ（CoreText は部品の点を変形する前に合わせる）・`roll`
    （何もしない）・`rmoveto` などの引数の余り・いちばん外の `return`（空にする）・`return` のない副手続き（そこで字形を終える）・
    つぶれた行列・上の DICT が 1 倍で FD が 0.001 倍の CID の書体（1,000 倍にする）

- V（可変の座標と差分）：
  - 口：文書に 1 つの `Variations` に、書体と指定を渡して座標の番号（`CoordsNo`）をもらい（`locate`）、その番号で、送り（`glyph_advance`）・
    高さ（`heights`）・輪郭に足す差分（`deltas`。`Outlines::draw` に渡す `Vary`。1 回の `draw` ごとに作る）を引く。（書体, 座標）が同じなら
    番号も同じで、既定の実体は 0
  - 軸の値（16.16）：CSS の値を登録済みの軸に写し（`font-weight` → `wght`・`font-stretch` → `wdth`・`font-size` → `opsz`・`font-style` →
    `ital`・`slnt`）、`font-variation-settings` で上書きし、どれも軸の範囲に収める。`italic` は、1 に届く `ital` があれば `ital` を 1 にして
    `slnt` は動かさず、なければ `slnt` を −14。`oblique a` は、角度に依らず `ital` が 0 で `slnt` が −a（Chrome と同じ）。`opsz` は変形を
    見ずに `font-size` をそのまま使い、`font-optical-sizing: none` なら書体の既定の値にする（`system-ui` でも。Chrome は `system-ui` と代わりの
    書体でだけ、`none` のとき、変形を掛けたあとの大きさに合わせる。既知の差）。`system-ui` では、Chrome の `opsz` は要素だけから決まらない（既知の差）：
    倍率が違い、画面の px が同じ文字（24 px と、2 倍で描く 12 px）が 1 つの文書にあると、先に出た方の `opsz` と `trak` で描く（太さ・傾き・書いた
    `opsz` も同じとき。`viewBox` で全体が拡大されるだけなら起きない）。文字が 1 つでも、書いた `opsz` と画面の px が（軸の範囲 17〜96 に収めて）
    同じになると、倍率が 1 でなければ（`viewBox` の倍率も）、書いた値を捨てて `font-size` に合わせる
  - 目盛りが CSS と違う書体（`wght` か `wdth` が 1〜1000 の外へ出る。macOS では Skia だけ）は、その軸を連続に動かさず、名前つきの実体を
    1 つ選んで、その値にする（CSS が決めない軸も、選んだ実体の値。登録していない軸と、`font-optical-sizing: none` の `opsz`、`ital` で
    傾けるときの `slnt`）。段の名前を 300・400・700・900 と 75%・125% とみて、CSS Fonts の照合の順（幅 → 太さ）で選ぶ。Chrome で測った
    太さ・幅・傾きの 442 通りと同じ
    （うち 1 通りは、ほかの指定と同じ文書に並べたときだけ Chrome の答えが変わった。単独の文書の答えとみる）
  - 代わりの書体として選んだ書体（`Pick::substitute`。代わりの並びと `FontSet` の順で見つけた、主な書体でない書体。主な書体は、代わりの
    並びから選んだときも偽）も、CSS の数でなく名前つきの実体の値にする：太さを 100 刻みに
    四捨五入し（100〜900 の内）、幅が 100% に近い段のうち、macOS の太さの目盛り（Regular が 0・Bold が 40・Black が 62 …）で名前がいちばん
    近い実体。`font-stretch` は見ない。`opsz`・傾き・`font-variation-settings` は CSS のとおりで、CSS が決めない軸は実体の値。段の名前の
    実体がなければ、CSS の数のまま（目盛りが CSS と違う軸は既定の値）
    （Chrome で、macOS の 9 つの書体の 100〜900 の 9 段と同じ。SF Compact の Regular は `wght` 457.9）
  - 上の 2 つに当たらない書体で、太さ（16.16 に丸めた値）が 600 以上なら、登録していない軸だけを、幅 100% の Bold の実体の値に
    する（なければ既定の値。Chrome で届くのは `system-ui` の斜体の `YAXS` だけ）
  - 座標：正規化 → `avar`（版 1）→ F2DOT14。計算は 16.16 の整数。`avar` の軸の写しは、−1→−1・0→0・1→1 の 3 つの組がなければ使わない。途中で切れた
    `avar` は、読めた軸だけ写す。元が増えない組と先が減る組は読み飛ばす
  - 点の差分：組ごとの重みと、触れていない点の補いを 16.16 の整数で求め、和を点に足す。丸めない。複合の字形は、部品のずらしと仮の点に
    足す（補わない）。差分が原点（仮の点の 1 つ目）を動かした分は、単純な字形も複合の字形も、入れ子の中でも、それぞれ逆へずらす
    （CoreText と同じ。輪郭の向きは変えない）
  - 送り：`HVAR`。なければ、`gvar` が頼まれた字形そのものの仮の点を動かす量（送りの先 − 原点。Chrome と同じ）。書体の単位の整数に丸め、
    負にはしない
  - 高さ：`MVAR` の `hasc`・`hdsc`（`hhea` の高さにも足す。CoreText と同じ）・`xhgt`・`cpht`。x の高さと大文字の高さは、`OS/2` に書いて
    いなければ（0）、差分があっても書いていないままにする（New York。使う側が字形から測る）
  - 壊れた `gvar` の字形は、差分の全部を 0 とみなす。組か差分の数の頭打ちを超えた字形は、輪郭を空にして `TooComplex` を返す。CFF2 は
    読まない
  - CoreText と違うが、差が小さいか、手元の `glyf` の可変の書体に 1 つも当たらないもの：複合の字形の点・ずらし・原点を整数に丸めること（差は
    2/1000 em の内）・送りの小数（CoreText も Chrome も丸めない。1 字 0.5 単位の内）・決まった 3 つの組のない `avar`（CoreText は使う。当たるのは
    PingFangUI だけで、輪郭が Apple の `hvgl` なのでどのみち描けない）・横と縦の境をまたぐ差分の塊（CoreText は読めない）・点の数の外の番号
    （CoreText は字形を空にする。ここは読み飛ばす）・始まりと終わりのない組の頂点が 0 でも ±1 でもないとき（CoreText は頂点を ±1 とみる）・
    頂点が全部 0 の組（CoreText は足さない。ここは重み 1 で足す）・同じ点の番号を共有する組どうし（CoreText は差分を足し合わせてから補い、
    ここは仕様どおり組ごとに補う。同じ位置の触れた点の差分が、足し合わせると違うときだけ分かれる）・点が 2 つの輪郭（CoreText は補わない。
    面積がないので見えない）・`OS/2` に x の高さを書いていない書体の x の高さ（New York。CoreText は 0 に差分だけを足した数を返す）

- V1（縦書きの送りと原点）：
  - 口：書体ごとに 1 度 `VertTables::open` で開き、字形ごとに `glyph` で値（`VertGlyph`。書体の単位）を引き、`place` で、渡した大きさと同じ
    単位の長さにする。確保しない。字形の覚えと、箱を読むことと、壊れた表（`broken`）の警告は、使う側がする。返すのは高さだけで、原点の横（横書きの
    送りの半分）は使う側が決める。`glyph` が `None`（番号が字形の数の外）なら、横の送りと同じに 0 とする
  - `place` に渡すもの：
    - `size`：その区切りを描く 1 em の大きさ（`RunLook::size`。`font-size-adjust` と縮めた大文字の倍率のあと）
    - `heights`：**その字を描く書体**の上と下の高さ（`Variations::heights`。可変の書体は、ここに `MVAR` が入る）を、`RunLook::px` に掛けて別々に
      四捨五入し、`RunLook::scale` で割ったもの。丸め方と、Times・Helvetica・Courier の家の 15% の上乗せは、§4.4 の「箱」と同じ（100 px の Times の
      縦の送りは 115 px）だが、箱は要素の主な書体と縮めない大きさで決めるので、箱の高さ（`piece_height`）をそのまま渡してはいけない。代わりの
      書体の字は、代わりの書体の高さで送る（Chrome 159 で、縦の表のない 2 つの書体を並べて測った）
    - `ink`：部品を重ね、可変の差分を足し、書体にない斜体と太字（合成）も入れた、曲線の操作点も入る点の箱（1 em の座標）。点が 1 つだけの輪郭は
      入れない。§7.2 の H の、記号を置く箱を書体の単位に丸める前のもの（`Boxes::trace_box` の答え）で、`Outlines::draw` が返す曲線の外接矩形では
      ない。`VertGlyph::OverInk` のときだけ要る
    - 組版の結果の覚えは倍率に依らず、`heights` は倍率で変わるので、組版の段が `VertGlyph` と箱の上の端を渡し、`place` は並べる段が呼ぶ形になる
  - 送り：`vmtx`。使えない書体は、上の高さ ＋ 下の高さ（1 em ではない）
  - 原点の高さ：`vmtx` が使えない書体は、上の高さ。輪郭を `glyf` から読まない書体（`CFF `）は、`VORG` があればその値（書いていない字形は既定の
    値）。ほかは、`VORG` のない `CFF ` も、`ink` の上の端 ＋ `vmtx` の上の余白（描くもののない字形の上の端は 0）。字形の頭の yMax・部品の
    USE_MY_METRICS・`glyf` の書体の `VORG` は見ない
  - 合成の太字では、箱が上へ 1/64 em 太るので、`VORG` を使わない書体は原点も同じだけ上がり、墨の上の端が動かない。`VORG` の書体と、`vmtx` の
    ない書体は、原点が動かず、墨が上へ出る（どれも Chrome の絵のとおり）
  - 縦の表のある可変の書体でも、送りと余白は動かさない（`VVAR` も、`gvar` の縦の仮の点も読まない）。箱だけが動く。縦の表のない可変の書体は、`MVAR` で
    動いた高さに従う
  - 壊れた表は、書体ごとに丸ごとないものとし、名前を返す：`vhea` と `vmtx` の片方だけ・`vhea` が短いか版の上の桁が 1 でない・組が 0 個・`vmtx` が
    全部の字形の分に足りない・`VORG` の版の上の桁が 1 でない・記録が言った数だけない・番号の順でない（重なりも）。一覧にあっても、中身がファイルの
    外にある表と空の表は、もともとない表と同じ（名前が返るのは、`vhea` と `vmtx` の片方だけになったとき）
  - 値の規則は Chrome 159 で測った：手作りの書体（`@font-face`）で決め、システムの書体では、部品の値と違う AppleMyungjo の 6 字・頭の yMax と
    違う Lantinghei の 4 字・`VORG` を持つ Hiragino の 4 書体の 24 字が、同じ規則と ±3/1000 em で合うことを見た。`VORG` の版の
    上の桁の違い・乱れた順・重なりで、`VORG` だけを捨てるのも Chrome と同じ。`vhea`・`vmtx` の壊れと、`VORG` の記録が足りないものは、Chrome が
    `@font-face` の書体を丸ごと使わないので、合わせる相手がない
  - 既知の差：`VORG` の版が 1.1 などのとき、Chrome は `@font-face` の書体ではその表を捨てる。ここは版の上の桁が 1 なら使う（本物の書体は 1.0 だけ）
  - `hb-shape` は、頭の yMax・USE_MY_METRICS・`VVAR`・`glyf` の書体の `VORG` を使い、`vmtx` のない書体と、`VORG` のない `CFF ` の書体では、字形の
    箱を送りの真ん中に置く。手元の書体のファイル 757（`/System/Library/Fonts`・`Supplemental`・AssetsV2・FontServices）のうち、縦の表のある 234
    書体・約 366 万字形（可変の書体は既定の実体）で違うのは、AppleMyungjo の 148 字形（USE_MY_METRICS）と、頭の yMax が箱と違う字形（ほかの 9 書体の
    377 字形と、点が 1 つの輪郭を持つ Apple Color Emoji の 3,708 字形）だけ

### 7.2 組版（text）

今ある型と口（M5 の足場）：

- 字形の並び（`text::buffer::GlyphBuffer`）は、読む側と書く側の 2 本。1 本の途中に差し込むと、1 → 多の置き換えのたびに後ろをずらして 2 乗の
  写しになる。lookup ごとに前から写すか置き換え、終わりに入れ替える。文脈の lookup は書いた分を読む側へ戻して当てる
- 歩数（`text::steps::Steps`）は「持ち分」と「1 歩の手間」を分ける。持ち分は値に効く（使い切ると字形が変わる）ので版に入る定数で、区切りの字の数
  だけで決まる。1 歩の手間は `cost` の係数で、校正で変えてよい。覚えに当たって仕事をしなかったときも同じだけ引く（引き方が変わると、前に
  同じ書体の文があったかどうかで字形が変わる）。字形の数の伸びにも頭打ちを持ち、1 度当たったら、あとで減っても増やす置き換えは
  しない
- 字形の送りとずれは書体の単位の i32。画面の px にして足すのは L（下の L）
- 木に入る字形の項目（`text::GlyphItem`）は、輪郭の番号・線形の変形の番号・原点

組む順：

1. 文字の塊（chunk）と文字ごとの位置の並び（x・y・dx・dy・rotate）を、SVG 2 の addressable character（符号位置ごと。畳んだ
   空白は数えない）に割り当てる（Chrome と同じ。ADR-219 (13)(d)・ADR-223 (7)）
2. 双方向（UAX #9。`direction`・`unicode-bidi` を含む。M6。ADR-14）で向きの区切りを決める
3. 文字の種類（Unicode の Script・Script_Extensions）で区切り、文字ごとに書体を選ぶ（FR-FO-03〜05）
4. 区切りごとに、組版の方式（§7.1）で字形を置き換え、位置を決める。OpenType の方式は cmap → GSUB → GPOS（HarfBuzz の
   既定に当たる feature の組を、書体の文字の種類と言語で選ぶ）、AAT の方式は cmap → `morx`（既定の旗）→ `kerx`・`kern`。
   `trak` は §7.1 の判定で当てる
5. 位置を決め、text-anchor・textLength・letter-spacing・word-spacing・textPath・装飾を当てる。textPath の弧長の精度は、倍率に
   依らない量で決める（根のユーザー単位に、参照先の path 自身と祖先の変形の拡大を掛けた座標系での誤差）。木を作る段は倍率を
   知らず、`Tree` は倍率をまたいで使うため（ADR-43）
6. 字形の輪郭を木のパスにする

単位ごとの決め（足す単位が、自分の行の下に書く）：

- U（字の区切り・分解と合成）：表と、それだけで決まる仕事を `unicode`（層 0）に置く。Unicode の版は 18.0.0
  - 字 1 つの属性は 3 段の表で引く（`unicode::props`）。`Script` の番号は表の中だけのもので、外へは ISO 15924 の 4 文字の名前を出す
  - まとまりの区切り（`unicode::cluster`）は UAX #29 の拡張書記素クラスタ。前から 1 度なめ、後ろへ戻って見る規則は状態で持つ（2 乗に
    ならない）。18.0.0 で GB9c が変わり、つながりの記号（Linker）の後ろの子音は、その前に子音がなくても切れない
  - 分解と合成（`unicode::norm`）は正準だけ。1 段の口と文字列の全体の口（NFC・NFD）を持つ。結合の記号の並べ替えは、8 個までは
    差し込み、超えれば `mem::stable_sort`。ハングルは計算で分ける。合成済みの字を分けるか戻すかを書体を見て決めるのは H
  - 大文字への写し（`unicode::case`）は 1 → 多と、トルコ語・アゼルバイジャン語の `i` → `İ`。並べ替えも正規化もしない元の並びのまま、1 字ずつ
    写す（Chrome と同じ）。小文字と語頭の大文字への写し（`text-transform` 用）も同じ形。リトアニア語の点の決まり（前の字を見る）は持たない（Chrome は持つ。既知の差）。Chrome は `lang="el"` で
    ギリシャ語のアクセントを落とし、こちらも合わせる。前後の字で決まるので、別の口（`unicode::greek`）に置き、小型の大文字の合成（`text::caps`）と
    `text-transform: uppercase`（`doc::textflow`。文字の節ごと）が使う。オランダ語（`nl`）の語頭の `ij` を `IJ` にする決まりは、`capitalize` だけが使うので
    `doc::textflow` が持つ
  - 右から左の字の印（`Props::rtl`）は、Bidi_Class が R・AL・AN・RLE・RLO・RLI の字。このどれもない左から右の段落は、並べ替えが起きない（UAX #9）。
    M6 の Y が並べ替えをつなぐまでは断る印に使う
  - 字 1 つを引く口は手間を払わない。呼び手が `cost` の係数（「U」・「S」の `UNICODE_CASE`・「B」の `UNICODE_MIRROR`）で払う

- O（OpenType の組版。ADR-237）：`text/ot/`（表の読み `table`・分類 `gdef`・計画 `plan`・可変の条件 `variations`・照合と文脈の lookup `context`・置き換え
  `gsub`・位置 `gpos`・`kern` 表 `kern`）。横書きだけ（右から左の順は下の J。縦書きは M6 の V1）。仕様で決まらない所は、本家の HarfBuzz（手元の
  `hb-shape` 15.2.0）を動かした結果に合わせる（記号の縦の位置・壊れた GDEF・ない記号の組・ハングルの `calt` は、Chrome 159 で描いた結果もそれと同じ）。harfrust は、本家の古い動きを残す所がある。方式の選び方・既定の feature の組・字の正規化・
  見えない字・記号の送りを 0 にするかは H が決め、O は渡されたとおりに当てる
  - 使う順：書体ごとに `Layout::for_face` → （書体・文字の種類・言語・feature の組・座標）ごとに `Plan::new` → 区切りごとに、持ち分から
    `Plan::steps()` を引く → `Layout::classify` で字形に分類を付ける → `gsub::substitute` → 送りを入れて `gpos::Placing` の `place` →
    この区切りで当てた GPOS に（選んだ言語の系の）`kern` がなく、文字の種類と GSUB で選ばれた名前が許せば（§7.1）`kern`（GPOS を当てない区切りでは、`place` を呼ばず、書体の GPOS に `kern` があっても当てる）→ `gpos::drop_marks` → `drop_hidden`（見えない字の送りと横のずれを 0 に）→
    `finish`。`trak` の量は送りに足さず、足す字形の印と回数で渡す（下の H。送りを 0 にした字形は、回数からも外す）。
    GDEF の記号の送りだけを 0 にする文字の種類（チベット・ミャンマー・シンハラ・ジャワなど。タイとラオは除く）では、`gpos::drop_marks` を `place` の前に呼ぶ（GPOS が
    足した送りは残る）。GSUB で `DFLT`・`latn` が選ばれた書体では、ラテンと同じ順
  - 計画は、区切りの字の数にも、feature を当てる字の範囲（`FeatureRange`。もとの字の番号で決まる）にも依らないので、覚えてよい。当てる順は
    （段・lookup の番号）で、GPOS は 1 段（`GSUB` の段はつながる文字だけ。下の J）。同じ名前の feature が言語の系に 2 度あれば前のもの、求めに 2 度あれば後のものの値（段と、つなぐ印の扱いは初めのもの）。いつも当てる
    （required の）feature は、値 0 を求めても当てる。値は下の 8 桁だけを見る。値が 2 以上の feature をいくつ並べても全部当てる（HarfBuzz と
    Chrome は、値の桁の合計が 28 ほどに達すると、名前の順で入りきらない feature を当てない既知の差：値 8 なら 7 個目、4〜7 なら 10 個目、
    2・3 なら 14 個目から）。言語の系は、求めた順の次に、名前が `dflt` のもの、既定の系
  - いくつもの feature が同じ lookup を指すとき、字ごとの値は、名前の順で初めの 0 でないもの（型 3 の選ぶ番号に効く。HarfBuzz は 2 つの値を
    つなげた番号にする既知の差）。`rand` は既定の組に入れない（HarfBuzz は既定で当て、決まった擬似乱数で選ぶ既知の差）
  - 文脈の lookup は、途中の仕事を明示の積み上げに置く。合った並びの場所は、当てた lookup が字形を増やせば増えた分をすぐ後ろに足し、減らせば
    後ろの場所から消す
  - GPOS の結び（筆記体のつなぎ・記号）は「相手の番号」で覚え、最後に 1 度だけ、相手が決まった順に足し込む。間の送りはそのときに引くので、
    あとの lookup で送りが変わっても記号は横にずれない。記号の縦の位置は、付けた時点の相手の位置（つなぎの鎖の分も足す）で決め、あとで相手が
    動いても変えない
  - 記号の付く相手（基本の字・合字）は、前の、記号でも見えない字でもない初めの字形（ZWJ は、`keep_zwj` の feature（`mark`・`mkmk`）では飛ばさず、そこで止まって付かない）。1 → 多で増えた字形の 2 つ目からは、その中身の
    カバレッジにあるときだけ。feature を切った字に当たれば、そこで止まって付けない
  - 合字の部分の数：合字をさらに合字にまとめれば、その部分の数。1 → 多で増えた 2 つ目からの字形は、合字の 2 番目からにまとめるときは
    数えない（前の字形の続き）。間と後ろの記号は、もとの字の部分に付いたまま
  - 記号の送り：GDEF の分類が記号の字形は 0 にする。記号の位置を決めうる表（GPOS か、並びと交わる向きの `kern`。縦の並びの副表も数える。その区切りで
    当てない GPOS と、文字の種類と GSUB で選ばれた名前が `kern` 表を許さないときの `kern` は数えない。feature `kern` を切っただけなら数える）のない書体では、もとの字が結合の記号（一般カテゴリ Mn）の字形も、GDEF がふつうの字に分類していても 0 にし（Georgia の U+0301 など）、その分だけ左へずらす。
    並びの始めに続く記号（前に、Mn・Mc・Me でない字がない。前の字と組になる異体字セレクタは、記号とみない）と、ほかの字と合字にまとめたものは除く（合字は字とみなす。1 つ目の字が Mc・Me の合字は、
    送りは残るが、続く記号を重ねる字には数えない）。GDEF に字形の分類がない書体では、Mn の字（見えない字を除く）を GDEF の記号とみる（並びの始めのものも 0 になる）。どちらをするかは、文字の種類と、書体の GSUB で選ばれたその名前で違う（`gpos::MarkWidths`。H が決める）。GDEF が記号に分けていない字形のうち、もとの字の結合のクラスが 0 の Mn と、見えない字が置き換えて見えるようになったものは、送りを残す（旗 `buffer::WIDE`。H が付ける）。HarfBuzz と
    Chrome は、そういう書体の記号を字形の大きさからも置く（下の H の `shape::place`）
  - 見えない字（ZWNJ・ZWJ・そのほか）を照合で飛ばすかは、feature ごとの `keep_zwj`・`keep_zwnj` で決まる（`FontFeature` の説明）。合字の別の
    部分に付いた記号どうしは続きとみなさない。その合字を飛ばす置き換えの lookup だけは、みなす
  - 可変の差分は 16.16 の整数で足す。記号の点とつなぎの縦は 2 点の差を取ってから、つなぎの横と値の記録は 1 つずつ、書体の単位の
    整数に丸める（半分は大きい方へ。HarfBuzz と同じ。Chrome は端数を残す既知の差で、値 1 つにつき半単位まで）。Device（ヒンティング）の表は
    見ない
  - lookup の旗が GDEF にない記号の組を指すときは、組の旗がないものとみて、記号の分類の桁を見る。記号の分類の表は、字形の分類の表がある
    ときだけ使う
  - 値の記録の形は下の 8 桁だけを見る（上の桁は予約）
  - 手間は、歩数と字形の数の分のほかに、2 分に探すたびに、件数の桁（見る記録のおよその数）と、16 件を超える並びでは桁ごとにもっと払う（`cost::ot_search`。大きな並びでは、
    見る所がどれもメモリの別々の所にある）。書体の表（カバレッジ・分類・組・名前）も、文書から来る並び（求めた feature・字の範囲）も同じで、
    探索は払う口 `table::search`（求めや字の範囲）と `table::find_record`（書体の表の記録）だけに書く。中で払わないループには、だれが払うかを注に書く（どちらも、試験 `loops_pay_or_say_why` が src を走査して、書き忘れを目安で拾う）。計画の lookup を順に回すときも、当てるもの（表の中身や字形）がなくても
    1 つずつ払う（計画を覚えていても、区切りごとに回る）。どちらも歩数には数えないので、値には効かない
  - `kern` 表は OpenType の形（版 0）の、形 0・2・3（形 3 は OpenType の仕様にない）。「最小」「上書き」の旗は見ない。並びと交わる向きの副表は、
    GPOS を当てる区切りでは当てない（`Placing::kern` の `gpos`。書体が GPOS を持っていても、当てないと H が決めた区切りでは当てる）。
    字形を動かしたときだけ、どの字形もすぐ前の字形に連ねる。形 2 は、左か右の値が 1 の組は動かさず、値の並びの始めから数えて奇数の位置は 1 つ前の
    値（K と同じ）。HarfBuzz と違う所：形 1（状態機械）は当てない（HarfBuzz は、仕様にない版 0 のものも当てる。手元の 1,676 書体にはない）・
    長さや数の欄が中身より大きい表（途中で切れた表など）でも、読める所を当てる（形 3 は、切れた副表だけを当てない。HarfBuzz は `kern` 表を
    丸ごと使わない。終わりの副表の長さが 6 未満のときと、前の副表の長さが違うときも同じ）
  - 書体の表の記録（カバレッジ・分類の範囲・組・文字の種類と言語の名前・`kern` の形 0）に同じ鍵がいくつもあれば、両端を含む範囲の真ん中
    （(始めの番号 ＋ 終わりの番号) ÷ 2 の切り捨て）から 2 分で探して、初めに当たったもの。Perpetua Titling MT・News Gothic MT の `kern` の組などに
    ある。可変の差し替え（FeatureTableSubstitution）だけは、初めのもの。順の崩れた並びも 2 分で探すので、見つからないことがある（HarfBuzz も
    同じ。ただし、可変の差し替えと GDEF の記号の組だけは、HarfBuzz は入っていれば見つける）
  - 壊れた GDEF：引用符（U+0022）・Ƃ（U+0182）・ː（U+02D0）・༼（U+0F3C）のどれかを結合の記号に分類する書体では、GDEF を丸ごと読まない。
    順に Times New Roman の斜体・Courier New の立体・Tahoma・Microsoft Himalaya で当たる（どれも、HarfBuzz が GDEF を使わない書体）。
    U+02CA のような字は、結合の記号と同じ字形を割り当てた正しい書体（Reggae One・Kiwi Maru など）があるので、見分けに使わない
  - 頭打ち（determinism.md §8.1）に当たれば、そこまでの字形と位置で続ける。計画の頭打ちだけは、lookup も
    `kern` 表も当てない

- K（AAT の組版。ADR-234）：`text::aat`。使い方と段の順は `aat/mod.rs` の頭に書く。仕様（Apple の TrueType Reference Manual）が言わない所は、harfrust・
  HarfBuzz・CoreText に小さな書体を組ませた出力で決めた。harfrust と HarfBuzz が食い違う所は、Chrome の中にある HarfBuzz に合わせる
  - `morx` の文脈・合字・非文脈の副表を当てる（並べ替え・挿入と右から左は、下の M）。
    縦だけの副表・知らない種類・読めない副表は飛ばす。表の版 0 は読まない
  - 副表の中の位置は、副表の外も指せる：`morx` は、いつも表の終わりまで読む。Thonburi などの合字の表は、ふつうは続かない記号の並び
    （ฬึ์）で部品の番号が大きくなると、後ろの副表の中身を部品の値として読む。`kerx`・`kern` は、並びの終わりの副表だけを表の終わりまで
    読み、途中の副表は書いてある長さで切る（どれも HarfBuzz）
  - 状態機械の副表は、始まりの状態から何かを始められる字形（クラスの表に載っていて、遷移が別の状態へ移るか、印を置くか、動く）が並びに
    1 つもなければ、副表ごと飛ばす。`morx` を当てる前の並びが 4 字形以上なら、`morx` の副表は、`morx` の初めから現れた字形の全部で見る（`kerx`・`kern` は今の並びだけ。HarfBuzz。仕様と CoreText は飛ばさない）。
    Ayuthaya・Krungthep・Sathu・Silom のタイ文字の記号の形がこれで変わる：同じ字でも、同じ区切りにほかの字があるかで形が変わりうるので、
    区切りの切り方を Chrome と揃える
  - `kerx`・`kern` の、縦だけの副表（システムの書体ではヒラギノ角ゴシック W8 の `kerx`）と可変の値の副表（Skia の `kern`。`kerx` は旗でなく組の数で
    見る）は使わない。縦だけの副表は、縦書きを作る単位が、`morx` の縦だけの副表（44 書体）と合わせて足す。`kerx` の可変の値は、HarfBuzz は
    初めの組の値を当てるが、システムの書体に例がないので使わない
  - 消した字形（0xFFFF）は、位置が決まるまで送り 0 で並びに残し、終わりに取り除く。だから `morx` で作った合字とその次の字形は、対の
    カーニングでは隣り合わない（Chrome で、Hoefler Text の「fly」が詰まらないのはこのため）。GPOS を当てるときは、位置を決める前に取り除く
  - 並びを 2 分で探すとき（字形から値の表・対・`feat`）は、当たった所で止まる。同じ鍵が 2 つある表（Hoefler Text の `kern` に 3 組）で、
    どれが効くかが探し方で変わるので、真ん中の取り方も HarfBuzz の出力に合わせた。終わりの印（0xFFFF）の行を数に入れた書体が多いので、
    字形から値の表では、それを除いてから探す
  - 対のカーニング（`kerx` の形 0・2・6 と `kern` の形 0・2・3）は、値を半分ずつ、左の字形の送りと右の字形の送り・ずれに分ける。結合の記号と
    見えない字は飛ばす。記号かどうかは、GDEF に字形のクラスがあれば、置き換えたあとの字形のクラスで決める（合字の部品として消えた字形は、
    消える前の字形のクラス）、なければ一般の分類が Mn の字だけ（Mc・Me は飛ばさない）。形 2 の値の位置はバイトで数える（値の並びの始めから数えて奇数なら 1 つ前の値。`kern` では、左か右の値が 1
    なら動かさない）。後ろから当てる旗のある `kerx` の対の副表は使わない
  - 見えない字は、Default_Ignorable の字から U+115F・1160・3164・FFA0・1BCA0〜1BCA3 を除いたもの（`text::buffer::invisible` の 1 か所で
    決める）。除いた 8 字は、ふつうの字と同じに幅を残し、カーニングで飛ばさず、`trak` の量も足す（Chrome。韓国語の書体の U+3164 は 1 字分空く）。
    見えない字の旗は、`morx` が別の字形に置き換えても残り（字形を描かず、幅も 0）、GSUB が置き換えた字形からは外れる（ンコ・モンゴルなど、
    まとまりごとに組む 11 の文字では、`hb-shape` は `akhn` までの段で置き換えた字形をまた隠す。うちは描く。手元の書体では 0）
  - 状態機械のカーニング（形 1）は、`kerx` では最後に積んだ 8 つの字形を、値の並びが終わるまで回る（1 度も積んでいなければ
    動かさない）。`kern` では奇数の値で終わる
  - 結び（`kerx` の形 4）は `ankr` の点と座標だけ。輪郭の点の番号（動き 0）は、システムの書体に例がないので動かさない。結びと、行から離れる
    動きは番号で貯め、送りが全部決まってからずれに直す（結びの縦のずれだけは、結んだときの相手のずれに足す）。並びの後ろへ 64 を超えて
    連なる結びは、64 個先の字形の結びが外れて切れる（65 字形ごと。HarfBuzz）
  - 既知の差：`kerx` の結び（形 4）と、行から離れる動きの副表の両方を持つ書体では、位置が HarfBuzz と違うことがある。HarfBuzz は、動きの当たる
    字形が並びにない副表をなかったことにし（ここでは、並びをつなぐので、結びが外れるか、後ろの字が上がる）、結びの縦に、相手が前の字形から
    引き継いだ動きも足す。どちらか片方だけなら同じ。この組を持つ書体は、macOS の書体（あとから落ちるものとアプリの中のものも）に 1 つもない
  - `font-kerning: none` で残るのは、形 4 の結びと、行から離れる形 1 だけ
  - `trak` は `STAT` もある書体だけに使い、大きさは SVG の `font-size`（変形は見ない。0 以下なら 12）。端数のまま、次の字から来た字形を
    除く字形と、並びの 1 つ目の字形の送りに足す（Chrome）：一般の分類が Mn・Mc・Me の字、ZWJ と、そのすぐ後ろの絵文字（Extended_Pictographic）、国旗の組の 2 つ目、
    肌の色、半角の濁点と半濁点。書記素の区切りとは違う（子音のつながりの 2 つ目・ハングルの字母には足す）
  - `trak` の量は、送りとずれを（書体の単位の整数, 量の個数）の組で持って数え、画面の px に直すのは
    字の位置の段（§7.2 の L。送りを 1 つずつ切り捨てて足し、量は「回数 ×（量 ×（1 em の px ÷ upem））」を足す）。`trak::reach` は試験の照らし用。結ばれた字形のずれの個数は、
    結びを直す時点の「元の字形より前の個数の和 − 自分より前の個数の和」：結ばれた字形は相手から離れない。`hb-shape` 15.2.0 は、間に
    `morx` が消した字形があると、その数だけ余計に戻す。sumie は戻さない（既知の差。`trak`・`STAT`・`morx` を全部持つ面は、システムの 4,288 面に 1 つもない。
    Chrome では確かめられない）。見えない字は、結びを直す前に、送りと横のずれを個数ごと 0 にする。結合の記号の送りを
    0 にするかと順は、文字の種類と書体の持つ表で違う（H）。数え方の全部は `text::aat` の頭の「使い方」の 4・5
  - OpenType の feature の名前は、Apple の種類と設定に写して `morx` の鎖の旗を選ぶ。書体の `feat` にない種類と、
    設定が 1 つもない種類は、求めても効かない。`feat` の行か設定の並びが 1 つでも表の外なら、`feat` の全部がないものとみなす（HarfBuzz。
    Devanagari Sangam MN・Gujarati Sangam MN）。同じ種類（設定を 1 つしか選べない種類と `aalt`）か、同じ設定の組（効かせる・切る）を 2 度
    求めたら、後のものが効く（組む本体は、Chrome 159 に合わせて、逆の順に渡す。下の H）。`aalt` の 65,535 を超える値は、どの設定にも当たらないが、前の値は消す。
    鎖の行のうち種類 39（言語）は、`feat` になくても、文の言語が `ltag` の札に当たれば効く
  - 歩数は、状態機械の遷移（同じ字形に留まるものも）・見た字形（動き出す字形を探すときも）・動き・鎖・鎖の行・副表が 1 歩ずつ。並びを 2 分で探す分は、比べ 3 回ごとに 1 歩を足す
    （クラスの表・置き換えの表・対の並び・`ankr`・求める設定の並び）。言語の札は、比べる 8 バイトごとに 1 歩

- H（区切り・方式の選び・feature）：
  - 入力（`text::input::TextInput`）は `text` 要素 1 つ分。値の組（`TextStyle`）は要素ごとに作ってよく、続けて組むかは番号でなく中身で決める。
    色・不透明度・`dx`・`dy`・`rotate` は組み方を変えないので、値の組に入れない。字の双方向の段（`level`）と、`unicode-bidi` の
    付いた要素の境（`seam`）は `text::bidi` が決める（下の Y）。縦書きの欄（値の組の立て方 `stance`・`ShapedRun::stance`〔V1〕、`PlaceInput::mode`
    〔V2〕）は、置き場と鍵だけ先にあり、使う単位が値を入れるまで、いつも 0。長さの決まらない欄（名前の並び・言語の札・軸・feature）は
    置き場の範囲で持ち、`text::book::StyleBook`（文書に 1 つ）が範囲ごとに 1 度だけ読んで、中身に番号を付ける。だから手間は、書体を選ぶ
    分を除いて、字の数と置き場の長さの和に比例する（書体を選ぶ手間と、その覚えの確保は、違う指定〔並び・太さ・幅・傾き・言語〕ごとに、並びの中で当たった家の数まで増える。覚えの確保は、
    指定ごと・指定 × 当たる家ごと・指定 × 違うまとまりごとの 3 つの分の和で、見積もりもこの 3 つの項で数える。測った目安は、山で指定 1 つに 650 バイト・家 1 つに 170 バイト・まとまり 1 つに 100 バイト〔`small-caps` では 350、記号や異体字セレクタの付いたまとまりはもっと多い。`small-caps` で、下の「両方の字を持つ書体」まで探すまとまりは、さらに 650 まで〕。手間は、違うまとまり 1 つに、
    回り〔異体字の組・全部の字・基の字の 3 つまで〕ごとに、並びの家と、代わりの並びと集まりの全部の書体を 1 度〔小型の大文字は 3 度：もとの字・写した字・両方〕見る分までで、同じまとまりの 2 度目からは覚えで済む。下の「下付きのイオタ」で分け直すまとまりは、分けた 1 つごとに、並びの家をさらに 3 度まで見て、覚えの確保は 750 バイトまで増える。木を作る段の見積もりは、この式でなく、実際に組んで数える：§4.4）。置き場は文書に 1 組で後ろに足すだけ、2 つの範囲は同じか重ならないかで、値を受け継ぐ要素は同じ範囲を指す
  - 区切り（`text::item`）：値の組の中身・`x` か `y` の付いた字・組みを切る字（`apart`。倍率が 1 でなく `geometricPrecision` でないときの、直の親の
    替わる文字の節の頭と、節の頭か、空白を残す書き方の U+200C。細目は `text::input` の注。立てるのは L）・文字の種類・書体・大文字の扱いのどれかが替わる所で切る。まとまり（UAX #29。ほかに U+200C の前でも切り、大文字に写すまとまりは、下の「下付きのイオタ」で分け直す）は値の組の続きごとに分け（`x`・`y` の付いた字と `apart` の字の前では、まとまりも切れる）、その途中では
    切らない（Chrome は、種類の違う記号の前でも切る。`A` にタイ文字の声調が付くような、文にならない並びだけの差）
  - 区切りは、代わりの書体として選んだかの印（`TextItem::substitute`。V の `Pick::substitute` のまま）を持つ。字形・送り・高さを読む側は、書体の番号とこの印を
    一緒に V の `Variations::locate` に渡す。値の組の中身が同じなら、印は書体だけで決まるので、切る所は増えない
  - 書体だけが替わる境では、並びの前の書体の区切りが、隣のまとまりも一緒に組む：Chrome は並びの前の書体で続きの全部を組んでから、足りない
    まとまりだけを後ろの書体で描き直すので、隣の字との組で変わった送りが残る（Trebuchet MS の `To` ＋ U+0323 の `T`。U+3000 は、空白の字形を
    借りて組む）。区切りの端に印（`TextItem::beside`）を付け、`TextItems::normalize` がその字も足し、組む側は組んだあとで捨てる。隣の字は、組む側の
    書体の描き方で写す（後ろの書体が大文字の合成でも、前の書体が `smcp` を持てば、もとの字）。この書体が持たない隣の字は「ない字」（字形 0）になる（Apple Chancery は
    `"日本"` の引用符を、「ない字」の後ろでは閉じる方に替える）。足すのは隣の 1 まとまりまでで、「ない字」が 2 つ続くことを見る表は当たらない（既知の差。システムの書体にはない）。書体の前後は `font-family` の並びで決まる（同じ家が
    2 度あれば初めの方。どれも当たらなければ、主な書体だけの並びとみる）。並びにない書体は、並びの書体の後ろ。並びにない書体どうしなら、もう 1 つの
    書体も字を持つまとまりを描く書体が前で、どちらの字も相手の書体になければ、分からないので組まない
  - U+2028・2029 は、書体が字形を持てばその字形で、なければ空白の幅で描く。ただし、書体だけの境のあとの区切り（`TextItem::opens` でない）では、
    書体が持っていても空白の幅（Chrome の Helvetica。手元の書体の字形は、どれも送りが 0）
  - 文字の種類の区切り（`text::script`）は `text` の全体で 1 度だけ行う。種類が 1 つに決まらない字は候補の集まり（Script_Extensions）で持ち、
    前から重ねて、空になる所で切る。閉じ括弧は、対の開き括弧（深さ 32 まで）の種類に合わせる。括弧の対は UnicodeData.txt の種類・向き・左右を写す印から
    決まるので、BidiBrackets.txt は使わない
  - 正規化（`text::normalize`）は、選んだ書体が持つ形に合わせて分けて合わせる。書体が持たない合成済みの字を分けたあと、合わせ直すのは、一度に
    組む続きの 2 字目から後ろに結合の記号（種類 M。異体字セレクタや U+034F も）が 1 つでもあるときだけ（`TextItem::joins`）。なければ分けたまま組む
    （ベトナム語の `ậ` は〔a・U+0323・U+0302〕。Charter・Iowan Old Style・Athelas・Songti SC などで、記号の位置が変わる。Chrome の実測で、
    `hb-shape` はいつも合わせ直す）。続きは、書体だけの境で、並びで同じか後ろの書体の区切りへ、両側に広げて見る。ハングルの音節と、タイ文字の「ำ」・ラオ文字の U+0EB3 は
    OpenType の書体だけの決まりを持つ（AAT の書体では `morx` に任せる）。文字の種類がハングルの区切りでも、OpenType の書体だけ、記号を
    合わせ直さず（`=` ＋ U+0338 は 2 字のまま）、音節に付かない声点（U+302E・302F）には、書体が持てば点線の丸（U+25CC）を添える（文に書いて
    ある丸のすぐ後ろでも）。ハングルの
    埋め草（U+115F・1160・3164・FFA0）と速記の制御（U+1BCA0〜1BCA3）は、見えない字の印を持つが、ふつうの字と同じに書体を選んで描く。書体の選びが「持つ」と答えた合成済みの形でも試す。
    `GSUB` に `thai` のない古いタイ文字の書体では、上と下の記号と一部の子音を、私用領域に置かれた、ぶつからない形の字形に替える（字は元のまま）
  - 字形の `cluster`（`RunGlyph::cluster`。位置と回転を一緒に受け、`textLength` の配りと字の間の単位になる続きの番号）は、書体を選ぶまとまり
    とは少し違う：ハングルの音節、AAT の書体の「ำ」と、AAT の書体の結んだ子音（GB9c がつなぐ「क्ष」など。OpenType の書体では、
    1 つの字形になるとみて分けない。結びの字形を持たない書体では、Chrome より番号が少ない。M6 の並べ替えと一緒に決める）は自分の番号で始まり、U+200B などの後ろの結合の記号と、
    ミャンマー文字の U+102C・1038 のような、まとまりの頭になる記号（Mc）は前の番号を続ける（U+200C と、大文字に写した下付きのイオタは、まとまりも番号も自分で始まる。`Normalizer::put_cluster`。Chrome の `textLength` の配りの実測）。`textLength` は、どの番号にも同じに配る。`letter-spacing` は、番号の
    最初の字が BMP の見えない字（Default_Ignorable。U+200C も、幅のあるハングルの埋め草も）か U+FFFC なら、足さない（幅が 0 かは見ない）。つながる文字の区切り
    （`marks::CURSIVE`。`10` ＋ U+202F ＋ `000` のような、U+202F と数字だけの続きも、モンゴル文字の区切りになって入る）では、語の間も入る空白の
    番号にだけ足す（`textLength` は、この区切りでも全部の番号に配る）
  - 約物の詰め（`text::trim`）は、字の分類と、前後の組の表だけで印を付ける。`、。，．：；` と引用符の分類は、書体の字形の墨の箱（`locl` と合成の
    太字・斜体と、可変の差分のあと）で決まる。その `locl` は、区切りの種類でなく、言語の札で決まる種類で引く（`trim::locl_script`）。隣の字の
    分類も、詰める字を描く書体で見る。`tspan` と `apart` の境はまたぎ、`x`・`y` の付いた字の前ではまたがない。詰める字の値の組が、字の
    幅を自分で決めていれば（`font-feature-settings` の `halt`・`hwid`・`palt`・`pwid`・`qwid`・`twid`・`valt`・`vhal`・`vpal` のどれかが、
    後に書いた値で 0 でないか、`font-variant-east-asian` に `proportional-width` があれば）、印を付けない（`trim-start` の頭も）。隣の字の
    組と、書体がその feature を持つかは見ない。書体の `GPOS` に `chws` があるときは、
    `halt` を当てる側（`shape::wish`）が分ける：続けて組む範囲の中の組は `chws` が詰め、範囲の端（書体・値の組の境）と `trim-start` の頭だけを、
    印のとおりに `halt` で詰める。並びで後ろの書体へ回る字の隣（`TextItem::beside` の側）は、「ない字」が続く範囲の中なので、端とみずに詰めない。`chws` を当てるのは、`text-spacing-trim` が `space-all` でなく、`palt` も `halt` も 0 でない値で書いて
    いないとき（ほかの 7 つの feature と `proportional-width` では止まらない。`"halt" 0` でも止まらず、詰める）で、`font-feature-settings` に `chws` を書けば、その値が勝つ
    （Chrome 159 の実測。自作の書体）
  - 小型の大文字（`text::caps`）：書体の feature で 3 つに分かれる（`CapsWay`）。値の feature があれば全部の字に当て、なくても代わりの feature
    （`petite-caps` の `smcp` など）があれば、それを当てて、大文字にすると変わる字の境で切る。どちらもなければ、大文字に写した字を
    0.7 倍で組む（値によっては、写さずに 0.7 倍だけ、またはそのまま）。あるかは、`GSUB` の文字の種類の既定の LangSys で見る（`morx` で組む書体でも）。
    `GSUB` になくても、`feat` に種類 37 の値 1 か種類 3 の値 3 がある書体（Baskerville・Didot・Hoefler Text・Big Caslon・Apple Chancery）は、どの
    文字の種類でも `smcp` を持つとみる。写しは `text` の全体で行う（ギリシャ語は前後の字を見てアクセントを落とす）。写すかは、まとまりの最初の字が
    変わるかで決める。書体は、`font-family` の並びを前から 1 つずつ、合成する書体なら写した字、ほかはもとの字を持つかで選ぶ
    （`FontSelector::pick_by`）。並びになければ、もとの字で代わりの書体を探し、それが合成するなら写した字も持つときだけ使う（だめなら、写した字で
    探し直し、それも自前の feature を持つので使えなければ、もとの字と写した字の両方を持つ書体を探す：Gill Sans・ヒラギノの `đ`。Chrome が箱にする `ɪ`（U+026A）も、
    両方を持つ書体があれば描く〔既知の差〕）。変わる字と変わらない字の境は、先に決まる方の書体までに試した書体が、どれも値の feature を持つときだけ、切らない（並びの前に
    持たない書体があれば、描く書体が持っていても切れる。`Gill Sans, Seravek` の `Τα`）。
    続けて組む並びの頭の結合の記号（結合クラスが 0 でない字）は、後ろの初めの、記号でない字の扱いに従い、なければ縮めも写しもしない。U+200B の
    ような、まとまりが必ず切れる字の後ろの記号も、写さない。頭の記号を 1 つ目の書体が持たず、すぐ後ろの字は持つとき、Chrome は記号だけを次の書体で
    1 倍に描く（既知の差。`Avenir, Times` の U+0342 `a`。`Itemizer::add_rest` の続きの頭の見方を、U+0345 だけでなく頭の記号の全部に広げれば直せる見込み）
  - 下付きのイオタ（分けて書いた U+0345。写すと記号でなくなる記号は、Unicode 18.0.0 でこの 1 字だけ）：大文字に写して描くまとまりは、写したあとの字で
    分ける（`Itemizer::add_rest`）。`α` U+0345 は〔Α〕〔Ι〕の 2 つで、書体を別に選び、字の間も `textLength` の配りも別に受ける（1 字の `ᾳ` は〔ΑΙ〕の
    まま。`x`・`dx`・`rotate` の割り当ても UAX #29 のまま）。Chrome は並びの書体を前から試し、足りないまとまりの続きだけを次の書体で組み直し、その
    続きの中で、頭の記号を写すかを決め直す。だから、前の字を描く書体が `Ι` を持たないとき、次のまとまりも足りない、大文字にすると変わる字なら `Ι` のまま
    探し、そうでなければ、写さず縮めない U+0345 を、残りの書体、並びの頭からの順に探す（`Avenir, Times` の `λόγῳ` の終わり）。写さない U+0345 は、
    全部を縮める `all-small-caps`・`all-petite-caps` でも 1 倍で描くので、同じ書体の縮める字とは区切りを分ける。写さない書体（値の
    feature を持つもの）がまとまりの全部を持てば分けないが、その前に `Ι` を描く書体があれば分ける（Chrome 159 の実測。自作の書体の乱数の並び 1,200 文と、
    macOS の 74 書体 × 5 語）
  - 見えない字だけのまとまり（U+200C・U+200B・U+00AD など）は、空白の字形を持つ、並びの初めの書体で描く。並びのどの書体にもなければ、前の字の書体を
    続ける。だから、並びの前に空白を持つ別の書体があれば、`A` U+200C `V` は 3 つの区切りになり、`A` と `V` のカーニングが効かない（Chrome 159）
  - 絵の表を持つ書体の区切りには、1 字ずつ組む印を付ける（§7.1）。国旗は国の 2 文字になり（間に U+FE0F・U+200D があっても、国旗にならない組でも同じ）、
    キーキャップはほかの書体の数字と囲みになる
  - 組む本体（`text::shape::Shaper`）は、`text` 1 つ分を区切りの順に組み、`ShapedText`（区切りごとの `ShapedRun` と字形の並び）を返す。順は
    `text/shape.rs` の頭。覚えるのは、書体の表 4・計画 6・可変の送り・座標の番号・約物の分類・字形の箱・書体と文字の種類ごとの小型の大文字の描き方と `chws` の
    ある・なし・`font-size-adjust` の寸法で、覚えていてもいなくても、答えも歩数も同じ（試しの口が、覚えを区切りごとに捨てる組み手と比べる）。
    区切りは 1 度に全部組む（1 字ずつ組む区切りだけは、字ごと）
  - 方式の選び（`shape::ways`）は §7.1 のとおり。位置の 2 段目は、1 段目で `kerx` を当てず、当てた `GPOS` に（選んだ言語の系の）`kern` がないか `GPOS` を
    当てないときに、`kerx`、なければ `kern` 表。`GPOS` を当てたあとの 2 段目は、行に沿う対の副表だけを使う。結合の記号の送りを 0 にする時と、`kern` 表を
    当てるかは、文字の種類で決まる（ラテンなどは位置のあと、ミャンマー・ジャワなどは前、ハングル・クメールはしない）。2 段目が `kerx` に回る
    区切りでは、どの種類でも 0 にしない（ヒラギノの W8 の `か゚` に `font-kerning: none`。Chrome 159。`hb-shape` は 0 にする）。Apple の形の `kern` に状態
    機械の副表（形 1。向きによらず、前から 64 個のうち）があり、その表を使う区切りでは、どの種類でも 0 にしない（Geeza Pro など。`font-kerning: none`
    でも。`GPOS` の `kern` を当てる区切りと、`kern` 表を当てない種類は除く）
  - 位置を決める表のない書体の結合の記号は、字形の箱（描く点のすべて。曲線の操作点も数え、1 点だけの輪郭は数えない）から置く（`shape::place`）。
    `hb-shape` は `glyf` の頭の箱を使うので、箱の数が中身と違う書体（Times・Hoefler Text など）では違う。Chrome 159 に合わせる。基の字形が
    カーニングで横に動いた分（`kern` 表は、対の量の半分だけ後ろの字形をずらす）は、記号に入れない：Times の `AV̄` の横棒は、V の左の端から見て `V̄` より
    0.064 em 右に出る（Chrome 159 の絵。`hb-shape` は入れる）。右から左でも同じ（手作りの書体と、Baghdad の `اَر`）
  - 書体にない斜体と太字（合成）は、記号の箱・約物の分類の箱・縦の原点を決める箱（§7.1 の V1）・`font-size-adjust: ex-height` の `x` の上の端に入れる：点（操作点も）ごとに、縦の
    1/4 だけ右へ傾け、太字は傾けたあとの輪郭に太さ 1/32 em の線（角は尖らせ、比の上限 4）を足した箱にする。操作点は太らせない。文字の大きさには
    依らない（Chrome 159 で、手作りの書体の箱の端を 1/1000 em ずつ動かして測った。描くときの太さは大きさで変わる。L）。`cap-height` は合成を見ない。
    `x` の上の端が曲線の途中にあり、そこに極値の点を持たない書体では、Chrome は太らせた曲線の操作点まで数えるので、`ex-height` と太字の合成の組で字の
    大きさが違う（既知の差。例：手元の 85 面では SignPainter の 1 家が当たり、1.5%）
  - `morx` で消えた字形（合字の 2 つ目からの部品など）は、もとの字が記号でも、見えない字と同じに扱う：記号の基を隠さず、並びの頭では、後ろの記号を
    置かない。番号 0xFFFF は消えた字形の印なので、`GSUB` がこの番号に替えた字形も落とす（書体の字形は 65,535 個までなので、正しい書体では起きない）
  - 並びに字形があれば、初めの字形は必ず `ShapedRun::chars` の初めの字から始まる：初めの字に字形がなければ（`morx` で消えた字、ギリシャ語の大文字で
    落ちた記号）、次の字形のまとまりが引き受ける
  - feature の組（`shape::wish`）は、いつも当てる 17 個（向きの 2 つを含む。アラビア文字・シリア文字では、つなぎの形 7 つと `mset`・`stch` も。ほかのつながる文字では、つなぎの形 4 つと `nukt` など 16 個も。段に分けて当てる、つながらない 7 つの文字では、その 16 個も）・`font-kerning`・`chws`・`font-variant-*`・小型の大文字・`font-feature-settings`（名前の順。同じ
    名前は後の値だけ）・`font-variant-position` の順に並べる。同じものを 2 度求めたら、OpenType の表では後のものが勝ち、`morx` では先のものが勝つ
    （Chrome 159。`hb-shape` 15.2.0 は、`morx` でも後のもの）。だから `morx` の書体では、値で点けたものは設定で消えず、値で切ったものは設定で戻らない。
    `letter-spacing` が 0 でなければ `liga`・`clig`・`calt` を切り、`dlig`・`hlig` を点けず、`font-variant-ligatures` に書いた値にも勝つ。
    `optimizeSpeed` は `liga`・`clig`・`calt` を切るが、書いた値に負ける。もとから当てない `dlig`・`hlig` を「切る」とは求めない。
    カーニングを切るかは、`kern` の値の下 8 桁が 0 かで見る（`kern` 表・`kerx` も。256 は切ったのと同じ）。
    `frac`・`numr`・`dnom` は両側に数字のある U+2044 だけに、書体の選んだ言語の系に `frac` がある（全体の値が 0 でない）か、`numr` と `dnom` の
    両方があるときに当てる。範囲の値は、`font-feature-settings` に書いた値が 0 なら当てず、なければ 1、ほかは「その値 | 1」（`hb-shape` 15.2.0）。`ljmo`・`vjmo`・`tjmo` は 1 字の音節にならなかった字母の続きだけに、同じ値の決まりで当てる。
    ハングルの字母（音節に合わさった字は除く）には、`calt` の値の 1 の桁を落として渡す（書かないときと `"calt" 1` では当たらない）
  - 区切りの途中の値：小型の大文字の合成は 0.7 倍（`ShapedRun::scale`）。`font-size-adjust` の倍率も `scale` に入る（`shape::adjust`。縮めた大文字は
    見ない。寸法が `OS/2` になければ、`ex-height` は `x` の上の端、それもなければ `x`・`o`・`H`・`O` のどれかを持つ書体で `x` と `o` の上の端の平均、`cap-height` は同じく `H` と `O` の
    平均で、足りない字は「ない字」の字形で測る。平均が 0 か、どの字も持たなければ、上の高さの 2/3 と 8/9。負の寸法は 1 em とみる。字を描かない主な書体の番号・座標・倍率・寸法は `Shaper::main_font` が答える〔T が外接矩形の高さと `from-font` の受け継ぎに使う〕。極端に大きい倍率では、Chrome は文字の大きさを頭打ちにするらしく、sumie はしない。既知の差）。`opsz` と `trak` は、倍率を掛ける前の大きさで決まる。`trak` の量は字形の送りに足さず、`ShapedRun::track` と、字形ごとの「自分の送りに足すか」・
    「前までに足した回数」（区切りの頭から、前にある「足す」字形の数）で渡す（付いた記号の回数は、付いた先に戻してある。付いた先が隣の書体の側にあって、
    並びになければ 0 で止める）
  - 長い設定（`font-feature-settings`・`font-variation-settings`）は、文書の中で中身の違うものごとに 1 度だけ並べて覚え（`StyleBook::settings`・
    `axis_values`）、組む側は多くて 256 個だけを読む。越えた区切りには `marks::CAPPED` を付ける。だから手間は、区切りの数と設定の長さの積にならない。
    軸の値は、値の組の比べと同じ f32 で渡す。文字の大きさで座標が変わるのは、`opsz` の軸を持つ書体だけ
  - 区切り 1 つの手間の上は、字の数に比例する分（歩数の持ち分）と、書体で決まる分。どれも仕事の前に払い、字の数には比例する。書体で決まる分は次の
    とおりで、見積もり（T）はその全部を項に持つ（数は、字形ごとの上限に近い、点 65,000・差分の組 15 の手作りの書体で測った最大）
    - 計画の作り直し（6 つの覚えからあふれたとき）：歩数 16,384 まで。160 万単位。座標も替わり、`GDEF` の領域の重みを求め直すと 266 万
    - 約物 10 字の箱と送り（書体 × 座標 × 合成 × `locl` の引き方〔文字の種類と、書体の言語の札〕ごと。言語の値が違っても、引き方が同じなら 1 度）：10 字を合わせて 1 億 1,500 万。`HVAR` のない書体では 2 億 1,000 万
    - 結合の記号を箱から置くときの、基と記号の字形の箱（違う字形 × 座標 × 合成ごと）：1 つ 1,070 万。座標が 1 つでも、違う字の数だけ要る（重い字形
      1 つを、小さな複合の字形が何千も指す書体。152 KB）
    - `font-size-adjust` の寸法（書体 × 座標 × 寸法の種類ごと。`ex-height` は合成ごとにも）：字形 1 つか 2 つの箱。1 つ 1,050 万、`HVAR` がなく太字を合成すると 2,000 万
    - `HVAR` のない書体の送り（違う字形 × 座標ごと。`gvar` を読む）：1 つ 870 万
    - 座標を決める分（太さ・大きさなどの値が違うごと）：名前つきの実体を探して 850 万（名前 4,096 × 実体 512）、`avar` は表の大きさに比例
    - 書体を開き直す分（4 つの覚えからあふれたとき）
    - 小型の大文字の描き方（`font-variant-caps` があるとき、書体 × 文字の種類 × 値ごと）と、`GPOS` に `chws` があるか（約物を詰めるとき、書体 ×
      文字の種類ごと）：feature 65,535 個の表で 52 万ずつ
    - `feat` に小型の大文字があるか（`font-variant-caps` があり、`morx` を持ち、`GSUB` に `smcp` のない書体ごとに 1 度）：設定 131,070 個で 52 万
  - 送りの覚えの確保は、座標 1 つに 2 KiB から（座標が 1 字ごとに違う文で、1 字 3 KB。1 字が、番号の散らばった 1,000 字形に増える手作りの書体では、
    1 字 550 KB）。これも見積もりの項
  - 書体の持たない空白とハイフンは、区切りの単位を 1/720 em に細かくして、`text::space` の幅を入れる。細かくするのは、割り切れない幅のある区切りだけ
  - `font-variant-east-asian: proportional-width` などで U+3000 が半角空白の字形に替わったら、主な書体では、その字形の送り（ヒラギノで 0.333 em）、ほかの
    書体では 1 em にする。Chrome 159 は、この字を書体が持たないとみて、並びの次の書体・システムの書体の順に描き直し、どれも同じなら主な書体に戻る。
    次の書体は探さないので、並びの後ろに替わらない書体（Songti SC・Arial Unicode MS・Osaka など）があれば、Chrome はその書体の幅になる（既知の差）
  - 書体の境をまたぐ合字（`shape::border`）：前の書体が `f` と `i` を合字にし、続く U+0323 を持たないようなとき、足りない字と 1 つのまとまりになった
    字は、まとまりごと後ろの書体で描く（Chrome 159 の Gill Sans・Optima・Futura など）。後ろの書体がその字を持たなければ、境の向こうの字を一緒に
    組まない。移す字は 32 字まで。間の区切りの字が全部移って、同じ書体の区切りが続いたら、1 つにして組む（`Hoefler Text, Arial` の
    `f̱fi̱`）。だから `ShapedRun::chars` は、区切りより広いことも狭いこともある（空の並びは出さない）
  - 断るもの（M6）：右から左の字のある区切り（`marks::LATER_BIDI`）は、字形を出さず、印だけを付ける。印のある `text` は、`Later::Direction` で断る
    （断るのは木を作る段〔T〕）
  - `morx` の並べ替え・挿入のある書体（Ayuthaya・Silom・Sathu・Krungthep の「ำ」、Lao Sangam MN の U+0EB3 など）も組む（下の M）。挿した字形の
    もとの字（`RunGlyph::source`）は、そばの字形のもの：空白の代わりに描く字（U+2003 など）のそばなら、挿した字形の送りも同じ幅になる（`hb-shape`
    15.2.0）。消した字形のそばに挿して終わりに消える字形も、記号を置く計算では、消した字形と同じに扱う。その字形の送りは、もとの字が U+2003 などでも
    代わりの幅にせず、書体の送りのまま、後ろの記号（`kerx` で結ばれた字形も）を基へ戻す幅に入れる。箱の読めない（番号が書体の字形の数の外の）
    記号は、基の字形の原点に置く
  - 頭打ちに当たった区切りは、そこまでの字形で `marks::CAPPED` を付ける。ほかの区切りには効かない

- L（位置・合成）：`text::layout`・`text::synth`。右から左の文での照らしは M6
  - 段は 2 つ。組む前の割り当て（`assign_places`。要素ごとの並びを字ごとの値にし、`x`・`y` を書いた字に `TextChar::placed`、倍率が 1 でないとき、
    直の親が替わる節の頭に `TextChar::apart` を立てる）と、組んだあとの並べ方（`arrange_text`）。入力（`PlaceInput`）は解いた数だけで、木も
    計算した値も知らない。書体のバイト列も読まない。`a` と `display: contents` の要素に書いた位置の属性と `textLength` は、Chrome が読まない
    ので渡さない
  - U+200C の前でも、倍率によらず `apart` を立てる所が 2 つある（ほかの見えない字にはない、Chrome の実測）。1 つは文字の節の頭。もう 1 つは、
    空白を残す書き方（`PlaceSpan::keeps`：`white-space` が `pre`・`pre-wrap`・`break-spaces`、`xml:space="preserve"`、`white-space-collapse` が
    `preserve`・`break-spaces`）の節の途中で、ここは
    文字の節の頭と同じに扱う（かけらも切る）。ただし、節の途中の字に `x`・`y` を書くと、そこから節の終わりまでの U+200C では切れない
    （U+200C とそれに付いた字の、すぐ後ろの字に書いたものは数えない）
  - 節の境をまたぐまとまり（合字や記号が `tspan` の境をまたぐ）は、字形を前の部分に置き、残りの字は、そこから始まる新しいかけらの、長さ 0 の
    まとまりにする。次のまとまりは、節の頭か `x`・`y` を書いた字でなければ、そのかけらに続く（書いた `rotate` は効かず、`dx`・`dy` は次へ送る）
  - 字の間はまとまりの後ろに 1 度足す。足さないのは、つながる文字（その区切りの中の U+0020 と U+00A0 には足す）と、見えない字（BMP の
    Default_Ignorable と U+FFFC）。語の間は U+0020 と U+00A0 だけ（U+1361 など、CSS Text の挙げるほかの区切りには足さない）
  - 空白を残し、折り返しもする節（`white-space` が `pre-wrap`・`break-spaces`。分けて書けば、`white-space-collapse` が空白を残し、`text-wrap-mode` が
    `wrap`。`text` は初めから `nowrap` なので、前の方だけを書いた節は `pre` と同じ）では、文の頭に続く空白のすぐ後ろも、文字の節の頭と同じに
    扱う：かけらだけを切り、組みは続く（空白は U+0020 だけで、U+00A0 は数えない。文の 2 字目から後ろのどこかに `x`・`y` を書いた字があれば
    切らない）。すぐ後ろが結合の記号なら、上の「節の境をまたぐまとまり」の残りになる
  - 組みは `placed` でも `apart` でも切れる（カーニングと合字は続かない）が、約物の詰めが止まるのは `placed` だけ（Chrome と同じ）。どちらの字も、
    必ず区切り（`ShapedRun`）の頭になる
  - 前の字に付く字（Grapheme_Extend。結合の記号・異体字の指定・半角の濁点・U+200C など。肌の色と U+200D は違う。文の頭の字は除く）には
    位置を付けない。書いた `x`・`y`・`rotate` は読み飛ばし、`dx`・`dy` は次の字に足す
  - 出力は、区切りごとの大きさ・倍率・合成の量（`RunLook`）・かけら（`TextPiece`。位置・回転・横の伸び・送りの幅）・字形ごとの原点（`PlacedGlyph`）・
    まとまりごとの送りの始めと終わり（`PlacedCell`）。かけらの中の点は、回してから横だけ伸ばす（Chrome と同じ）
  - かけらを切る所：文字の節の頭・`x`・`y`・`dx`・`dy`・`rotate` を書いた字（続く回転の値も）・正の `textLength` で `spacing` の要素の中の字と、
    その直後の字・空白を残す書き方の U+200C と頭の空白の後ろ（上のとおり）。まとまりの途中の字に書いた `dx`・`dy` は次のまとまりへ送り（その頭の字が
    `x` を持てば `dx` は、`y` を持てば `dy` は消える。前の字に付く字のものは消えない）、`rotate` は読み飛ばす。ただし、その字の見えない位置は
    書いた `dx` の和だけ動き、寄せと `textLength` の両端に入る（合字の途中に負の `dx` があると、文の全体が右へずれる）
  - 画面への倍率 s（変形の √((a² ＋ b² ＋ c² ＋ d²) ÷ 2)。成分は単精度）：画面の px で、文字の大きさは 1/100 に切り捨て、字形の送り・字の間・
    語の間は 1 つずつ単精度に丸めてから 1/65,536 に切り捨て（0 の側へ）、かけらの送りの幅は 1/64 に切り上げて、s で割って使う（Chrome と同じ。
    送りを整数で足して最後に 1 度掛ける形にはしない。かけらの長さは画面の px のまま足し、s で割って掛け戻したものを切り上げない）。字形の送りは
    「書体の単位 ×（1 em の px ÷ upem）」を倍精度で求めて 1 度だけ丸めるが、1 em が 256 px を超えると「書体の単位 ÷ upem」を単精度に丸めてから
    掛ける。字の間と語の間は、書いた値も s も単精度に丸めてから掛ける。`trak` の量は切り捨てず、「回数 ×（量 ×（1 em の px ÷ upem））」で足す
    （字形の位置の回数は `RunGlyph::tracks`。まとまり・区切り・かけらの終わりは、`glyph_flags::TRACKED` の字形の数。付いた記号で始まるまとまりの前と、
    子音のつながりなどで終わる区切りでは、次や最後の字形の `tracks` からは決まらない）。
    `geometricPrecision` は s ＝ 1 とみなし、1 との差が 4.3 × 10⁻⁸ 未満（回転の丸めの誤差）も 1 とみなす。書体の大きさの調整（`font-size-adjust`）
    は切り捨てる前に掛ける（大きさ × s × 調整。どれも単精度で、この順）。縮めた大文字だけは、大きさ × s × 0.7（単精度でこの順）を整数に四捨五入し、調整は掛からない（H が
    `ShapedRun::scale` に 0.7 だけを入れる）。s が 1 でないと、直の親が替わる文字の節の境で組みも切る（コメントや空の要素で分かれた、同じ親の節と、
    大きさ 0 の字では続く）。倍率は木を作る段の変形だけで、書き出しの倍率は含めない（木は書き出しの倍率に依らない）
  - `text-anchor` は、`x` か `y` を書いた字から次のそういう字までの塊ごとに寄せる。両端は「かけらの始めの最小」と「終わりの最大」
    （負の幅では外接の箱と違う）
  - `textLength`：内側から解く。字をなめ直すと「段 × 字」になるので、解いた要素は端だけを外へ渡し、動かす量は終わりに 1 度で配る。
    `spacingAndGlyphs` の入れ子は 16 段まで正確に求め、その外は、内側の端が同じ割合で動くとみなす
  - Chrome と違う所（照らしは `sumie-tools` の `layout-diff`。DOM の、字ごとの始め・終わり・回転。組みの側の違いは H・V の決めにある）：
    - 字形のないかけら（記号か合字の残りだけの節と、節の頭に残ったもののすぐ後ろの字が `x`・`y` を持つ所）があると、Chrome は後ろの切れ目を
      取り違える。その字が合わせて m 個（2 以上）なら、後ろの、節の頭でも `x`・`y` を書いた字でもない切れ目（`dx`・`dy`・`rotate`・`textLength`）が
      m − 1 個消える（その字は、前の字の向きに沿って並ぶ。消えたのが `textLength` の切れ目なら、その要素の後ろの字も動く）。
      1 個なら、ふつうは後ろの切れ目 1 つにつき 1/64 px までの差だけで（切れ目の 1 字あとでも切るので、幅の切り上げが増える）、後ろに負の
      送り・自分だけのまとまりになる字（U+200C と、字の間か大きさが替わって前の字から切れた記号）・入れ子の `spacingAndGlyphs` が
      あるときだけ見える
    - 倍率の違う節（`geometricPrecision` の混ざり）で、行が左右にも上下にも跳ぶ
    - 同じ文書のほかの文が先に作った、1/100 px の同じ刻みの大きさの書体を使い回す（縮めた大文字では、四捨五入の境をまたぐと 1 px 変わる）
    - 256 px より広い 2 字以上のかけらの幅が、1/64 px の境のすぐ近くのときの 1 目盛り（Chrome は送りを単精度で足す。256 px までは、1/65,536 px に
      切った送りの和に誤差が出ない）
    - 変形の数を単精度で 1 桁ずつ読む誤差（回転の行列は、倍率がちょうど 1 になるかが Chrome の誤差で決まる。6 桁より短く書いたものにも、
      sumie だけが 1 とみなすものがある）
    - 埋め込んだ書体が最初の並べ方より後に読まれると、Chrome は並べ直すときに、空白を残す書き方の U+200C の前で切らなくなることがある（同じ文書
      でも、測るたびに変わる。sumie は、書体が初めからあるときの答えに合わせる。照らしでは、書体を読み終えてから `text` を作り直して測る）
    - `font-size-adjust` の大きさが 0.01 px の境に来るときの 1 刻み（書体の寸法の終わりの桁の丸め方が、書体で違う）
    - 埋め込んだ書体（`@font-face`）だけの違い。sumie はシステムの書体の決まりに合わせる：色の表（`COLR`）を持つ書体の大きさを、画面の px で 1/64 に
      切り捨てる・`font-size-adjust` で、2 つ目からの書体も自分の寸法を使う（システムの書体では主な書体の寸法）・`font-size-adjust` のある字の
      自動の `opsz` を、倍率を掛けたあとの大きさで決める（Roboto Flex の 32 px の 19 字で 4 px）・`oblique` の角度で、斜体の書体より立体を選ぶことが
      ある
    - `system-ui` の太さ 501〜599 で、Chrome が太字に合成する大きさ（ADR-224 (5)）では、`font-size-adjust` の倍率も違う（Chrome は太らせた字で x の
      高さを測るので、字が約 3% 小さい。16 px の 19 字で 4.8 px）
    - 書体の送りとカーニングを、Chrome は別々に 1/65,536 px へ丸める（送りは切り捨て、カーニングは四捨五入）。sumie は足したあとに切り捨てるので、
      かけらの幅が 1/64 px の境のすぐ近くなら、1/64 px 違う
    - 空白の字形を持たない書体では、見えない字（U+200B・U+200C など）の字形を消して前の字とひとまとまりにするので、DOM の位置と `textLength` の配り方が
      変わる
    - 倍率を掛けた文字の大きさの、10,000 px の頭打ち（真似ない。書いた `font-size` の頭打ちは同じ。FR-ST-10・ADR-270 (7)）
    - 字形の送り・字の間・語の間のどれかか、その 3 つの和が、画面の px で ±32,768 を超えるときの頭打ち（真似ない。`letter-spacing="40000"` の字は、
      Chrome では 32,768 px ずつ進む）
    - どの書体も持たない結合の記号の付いた字は、後ろの字とのカーニングだけが効かない（前の字の送りに入った分は残る）
    - 間・大きさ・太さなどの替わる要素の境が、結びの記号（クメールの U+17D2 など）の前に来る文で、Chrome の DOM は、境の後ろの 1 つのまとまりの幅を
      2 字に割って答える（まとまりの始めと終わり、後ろの字の位置は同じ。宣言の替わらない境では割らない）
    - `font-size-adjust` で、並びに書いていない代わりの書体の大きさ（ADR-258 (15)）：sumie はどれも自分の寸法で決め、Chrome は、ヒラギノのような標準の
      書体のほかは、主な書体の寸法で決める

M6 の単位ごとの決め（足す単位が、自分の行の下に書く）：

- B（双方向の段と見た目の順・M6 の表）：`unicode::bidi`（層 0）。仕様は UAX #9 の改訂 52（Unicode 18.0.0）で、段落 1 つの字ごとの段を決める
  `levels` と、1 行の段の並びから見た目の順を作る `visual_order` の 2 つの口を持つ
  - `levels` が受けるのは、段落 1 つの字に、CSS の `direction`・`unicode-bidi` と塊の囲みを表す制御の字を差し込んだ並び。段落は `text` の全体で、
    字の U+2029・U+0085 があればそこで切る。切るのも、制御の字を差し込むのも呼び手（Y。切った先で開き直さない）。
    段落の向きは左から右・右から左・初めの強い字（P2・P3）の 3 つ。
    改行（U+000A・U+000D）も段落の区切りの種類なので、空白に直してから渡す（Chrome 159 は、`&#13;` の U+000D でも段落を切らず、空白と同じに並べる）
  - `visual_order` は段の並びだけを見るので、字でも、字のまとまりでも、字形の並びでも使える。囲みの始めと終わりの字（LRI・RLI・FSI・PDI）は並びに
    入れたまま渡し、順ができてから落とす：先に落とすと、隣り合う 2 つの囲みの中身（どちらも段 1 など）が 1 つの並びにつながり、順が入れ替わる。
    組版の区切りも同じで、囲みの字のある所では、前後の段が同じでも切る。X9 で取り除く字は、先に落としても順は変わらない
  - 1 つのまとまりの中で字の段が分かれることが、まれにある（U+0600 と数字・右から左の字と絵文字の肌の色や U+FF9E）。まとまりを切るか、基の字の段に
    そろえるかは、使う単位（Y）が決める
  - 手間は字の数に比例する。囲みの始めと終わりの対（BD9）・FSI の初めの強い字・段の区切りのつなぎ（BD13）・括弧の対（BD16）・見た目の順（L2）は、
    どれも積み上げを使って並びを 1 度なめるだけで決める。1 字あたりに頭打ちの付く手間は、閉じる括弧の相手の探し（63 歩まで）だけ。
    確保は 1 字に 30 バイトほど
  - X9 で取り除く字（埋め込みと上書きの始めと終わり・ZWJ などの BN）にも段を付ける：次の残る字の段、なければ段落の段（UAX #9 はどこに置くかを
    決めていない。Chrome 159 の DOM の、見えない字の位置に合わせた。乱数の 3,000 文で違い 0）
  - 上書き（LRO・RLO）の中の結合の記号は、括弧に付く記号（N0 の終わりの決まり）とみない。「W1 を当てる前の種類が NSM」を、X6 で変わったあとの種類で
    読む（文は、上書きの前の種類とも読める。公式の試験にこの形はない）
  - 段落の途中に段落の区切り（B）があるのは呼び手の約束違反だが、開いているものを全部閉じる中立の字として続ける（落ちない）。段落の向きはその先の
    字まで探し、FSI の向きはそこまでしか探さない
  - 接続の種類（`Props::joining`）は Joining_Type の 6 つに、シリア文字の形を選ぶのに要る Joining_Group の 2 つ（ALAPH・DALATH RISH。どちらも R）を
    足した 8 つ。縦書きの向き（`Props::vertical`）は 4 つ。鏡の字は `unicode::mirror`

- M（AAT の並べ替え・挿入・右から左）：`text::aat::morx`。仕様が言わない所は、K と同じく、小さな書体を HarfBuzz 15.2.0 に組ませた出力で決めた
  - 並べ替え（種類 0）：仕様の 16 通り。範囲の字形の数が、両端で動かす数の和より少ないか、64 を超えれば、動かさない。動かしたら、範囲の始めから
    今の字形までが 1 つのまとまりになる。終わりの字形と同じまとまりの、範囲のあとの字形も入る。始めの字形と同じまとまりの、範囲の前の字形は
    残る（どちらも、副表の進む向きに見て。HarfBuzz）。文の終わりで終わりの印が付けば、範囲は並びの最後の字形まで
  - 消した字形を部品にして合字を作っても、消えたまま（番号は合字のものになり、あとの副表と対のカーニングには見える。HarfBuzz）
  - 挿入（種類 5）：今の字形と印の字形の、前か後ろに、1 回にそれぞれ 31 字形まで。印の側を先に挿し、印を付けてから、今の字形の側に挿す：
    印は、挿す前の番号のまま付くので、挿した分だけ今の字形より前を指す。印を置いていなければ、印は 1 つ目の字形。挿す字形の並びが `morx` の
    終わりを越えるなら、1 つも挿さない。続けて同じ字形に留まるなら、挿す前に今の字形があった所から（前に挿していれば、挿した 1 つ目の
    字形から）続ける。文の終わりで挿して留まっても、挿した字形から続ける
  - 挿した字形のまとまりと、見えない字の旗は、そばの字形と同じ。消した字形（0xFFFF）のそばに挿した字形は、あとの副表と対のカーニングには
    見えるが、終わりに消える。0xFFFF を挿すと、その回のあとに挿した字形と、（前に挿すなら）そばの字形も、終わりに消える。だから、消したかは番号とは
    別に持つ（`aat::gone`）。GDEF のクラスも、前に挿すと、そばの字形が、挿した最後の字形のクラスに替わる（`aat::classed`）
  - 挿した字形がまた挿す、終わらない表は、歩数か字形の数の頭打ちで止まる。止まるまでに挿した字形は残し、組版を続ける（ADR-34）。HarfBuzz の
    頭打ちとは所が違うので、そういう表では結果が合わない（システムの書体に例はない）
  - 向きが文字の種類の本来の向きと逆の区切り（`unicode-bidi: bidi-override` のラテン文字を右から左に、左から右の段落の「א.’」の終わりの約物、
    右から左の段落の約物だけの区切りなど）は、組む前に字の並びを裏返し、本来の向きで組む。前の字に続く字（結合の記号・ZWJ・肌の色など）は、
    前の字から離さない。できた並びは、そのまま見た目の順になる。AAT だけの決まりではなく、OpenType の書体でも同じ。本来が右から左の
    文字の種類の、十進の数字か国旗の字があって字（L の分類）のない区切り（「א12」の「12」、「שלום 🇮🇱」の国旗）を左から右に組むときと、向きの
    決まっていない 4 つの文字の種類（Hung・Ital・Runr・Tfng）は、裏返さない（`text::aat` の「使い方」の 0）。裏返すのは呼び手で、正規化より前
  - 右から左：置き換えの間は、並びをもとの字の順のまま持ち、副表の進む向きだけを替える。副表の旗は見た目の順で書いてあるので、旗がなければ
    もとの字の順の終わりから、`DESCENDING`（0x40000000）があれば始めから当てる。`LOGICAL`（0x10000000）があれば、もとの字の順で読む
  - 位置（`kerx`・Apple の `kern`・`trak`）は、並びを見た目の順に裏返してから決める：対は左の字形が先で、状態機械も左から進む。あとは左から右と
    同じ。まとまりの番号は小さくなり続ける。消した字形のまとまりは、左に残る字形のほうが大きければ、そこへ移る。`trak` の量をかならず足す 1 つ目の字形は、もとの字の順で数える（見た目の終わり）
  - GPOS を当てる書体（`morx` と GPOS を持ち、`kerx` のないもの。Apple Color Emoji など）では、消した字形を先に取り除き（裏返す前なので、
    まとまりの移り先が上と違う）、GPOS をもとの字の順のまま当て、そのあとで裏返し、OpenType の形の `kern` は見た目の順で当てる。挿入の印は、
    取り除くときに消す（残すと、GPOS が合字の結びと読み、記号の付き先がずれる）。前に挿したそばの記号の、lookup の旗の分類
    （MarkAttachClassDef）は、挿した字形でなく自分の番号で引く（HarfBuzz は挿した字形のもの。実例はない）

- X1（弧長と、道の上の置き方）：弧長の計算（`geom::arclen`）だけが済み（ADR-259）。使う所と、道の上の置き方（`text/onpath.rs`）は X2。
  道を字の座標系へ写し、区間ごとに先に決めた数に分けて弦の長さを足した表（1 区間 16 バイト）を作り、道の始めからの長さで、曲線の上の点と
  進む向き（単位ベクトル）を引く。長さの昇順か降順に引けば、曲線の分け直しは区間ごとに 1 度。区間の境に等しい長さは前の区間の終わりに
  置き、曲線の途中の尖った点では回さない（どちらも Chrome と同じ）。測れない道（座標が ±2⁹⁶ の外）は None

- J（接続の形・記号の順・OpenType の右から左。ADR-261・ADR-265）：仕様が言わない所は、`hb-shape` 15.2.0 と Chrome 159 の出力で決めた。`text` の中では、右から左の
  字のある区切りをまだ断り（並びの順と裏返しを、単位 Y がつなぐまで）、右から左を組むのは照らしの口 `fuzzing::shape_run` だけ。左から右のつながる文字（モンゴル・パスパ）と、強い字のない
  記号だけの区切りは、`text` でもこの道を通る。右から左の文字の種類の、記号だけの区切り（U+07EB U+07EC など）は、断らずに、もとの順のまま左から右に組む（本家は裏返す。Y が直す）
  - 接続の形（`text::arabic`）：字ごとの `isol`・`init`・`medi`・`fina`（シリア文字のアラフは `fin2`・`fin3`・`med2` も）を、結合の記号などを飛ばした
    前後の 1 字ずつの接続の種類だけから決める。区切りの外は前後 5 字ずつまで見る（全部が記号なら、つながらない）。モンゴル文字の異体字
    セレクタは、すぐ前の字の形を写す。`hb-shape` 15.2.0 と、種類の 5 字までの並びの全部で照らした。
    形は正規化の前の字で決め、もとの字の番号で字形へ写す（分けて出た記号には付けない）
  - 形を当てるのは、`morx` のない書体の、アラビア文字（いつも）・シリア文字（`GSUB` で `DFLT` の組が選ばれないとき）・残りの 11 の文字（自分の名前か、小文字の `dflt` の
    組が選ばれるか、どの組も当たらないとき。当たらなくても、`GPOS` の `init` などは当たる）。つなぎの feature と `rtlm` は、区切りにその字がなくても範囲つきで計画に入れる（同じ文字の種類の区切りが、同じ計画を使えるように）
  - 段（`shape::wish` の `FeatureWays::stage`）：つながる文字では、`GSUB` を段ごとに分けて当てる（段の中は lookup の番号の順）。アラビア文字とシリア文字は、`rvrn` → 向きの
    feature・分数・`stch` → `ccmp`・`locl` → `isol` → `fina` → `fin2` → `fin3` → `medi` → `med2` → `init` → `rlig`（シリア文字では次の段）→ `calt` → 残り
    （`rclt` を持つ書体では `calt` と一緒）。ほかのつながる文字は、`rvrn` → 向きの feature・分数 → `ccmp`・`locl`・`nukt`・`akhn` → `rphf` → `pref` →
    `rkrf`・`abvf`・`blwf`・`half`・`pstf`・`vatu`・`cjct` → つなぎの形の全部 → 残りで、`ccmp` から `cjct` までは、字のまとまりの中だけで照らす（`GSUB` だけ）。`rphf`・`pref` で
    替わった字形の並べ替えはしない（既知の差。カローシュティー文字の U+10A3F の結びで当たるので、並べ替えの要る文字と同じに警告する）。残りの 11 の文字の `fin2`・`fin3`・`med2` は
    つなぎの形でなく、`font-feature-settings` に書けば区切りの全体に当てる。右から左にも書く文字のうち、つながらないティフナグ・ヤズィーディー・エリマイス・古ソグド・カローシュティー・
    シデティック・ガライの 7 つも、つなぎの形のないまま同じ段と組で当てる（書体で `DFLT`・`latn` のほかの組が選ばれるか、どれも当たらないとき。ティフナグは、U+2D7F をはさんで音節が
    続くので、まとまりで切らない。既知の差）。左から右だけの、音節で組む文字は、音節の規則を作る単位で同じにする
  - 点線の丸：ンコ文字・モンゴル文字などの音節で組む文字で、音節の決まりに合わない記号の前に、本家と Chrome は点線の丸（U+25CC）を補う。区切りの頭だけでなく、途中でも出る
    （ロヒンギャの U+10D0C U+10D25 U+10D27）。うちは記号だけを描く（既知の差。音節の規則を作る単位で足す）
  - 右から左の順：`GSUB` と `GPOS` は、もとの字の順のまま当てる。続け書きの横だけは、右から左の式（今の字形の送りを入口までにし、前の字形を出口の分だけ引く）。そのあと字形・
    位置・結び（`gpos::Links`）・送りの端数・`trak` の印を一緒に裏返し、`kern` の表・記号の送りを 0 にする段・`trak`・箱からの記号は、見える順（左の字形が先）で見る。
    記号の送りを 0 にするとき、左へはずらさない。箱から置く記号は、もとの字の順にたどり、合字の部分は右から数える。`GPOS` を当てず、`kerx` か Apple の形の `kern` で決める書体では、置き換えのすぐあとに裏返す。
    `morx` が消した字形のまとまりは、左に残る字形へ移す
  - 鏡の字：右から左の区切りでは、正規化で分ける前に、書体が持つ鏡の字に替える（`<` ＋ U+0338 は `≯` になる）。替えなかった字には `rtlm` を当てる。向きの feature は、右から左が
    `rtla`、左から右が `ltra`・`ltrm`。分数は、前の数字に `dnom`、後ろの数字に `numr`
  - ヘブライ文字：`GPOS` に `hebr` の組がなければ（`DFLT` の組があっても）当てない。その組がないか、`mark` が `GPOS` にも `GSUB` にもないか、`font-feature-settings` で 0 の区切りでは、
    合成の除外の字（U+FB2A など）にも合わせる
  - 前置きの字（U+0600〜0605・06DD・070F など。GB9b の書式の字）は、後ろの字と別の番号で始まる（位置を別々に受ける。書体はひとまとまりで選ぶ）
  - U+070F（シリア文字の略の印）：`stch` を持つ書体では、分けた線の字形を幅 0 で並べ（`trak` も足さない）、描かない印を付ける。語の上に線を伸ばすのは作らない（既知の差）。ほかの字の位置は変わらない。
    `stch` でほかの字（U+0600 など）を分ける書体では、分けた字形をふつうに並べる（既知の差。手元の書体は U+070F だけ）
  - 向きが文字の種類の本来の向きと逆の区切り（`text::script::turns`）は、断る（`marks::LATER_BIDI`）。字の並びを裏返して組むのは Y
  - 記号の順（`text::normalize`）：結合の記号は、正準の順を直した 57 段の順に並べる（ヘブライ・アラビア・タイ・テルグ・チベット・タイ・タムの文字の
    記号が違う）。段は、分解しない記号 998 字の全部の組を `hb-shape` に組ませた答えから求めた。OpenType の横書きでは、ヘブライ文字の
    区切りの決まった 2 つを入れ替え、アラビア文字の区切りの決まった 14 字を前へ出す。33 個以上続く記号は並べ替えない。並べ替えを
    止めた U+034F には印を付ける（組む本体が読み、書体の規則の照合で飛ばさない）

- Y（向きの区切りと見た目の順の並べ）：途中（段と要素の境まで。区切り・裏返し・並べはまだ）
  - 段（`text::bidi::settle_levels`。Chrome 159 の DOM の字の位置と、乱数の文で照らした）：段落は `text` 全体で 1 つ。向きは `text` の
    `direction`（`unicode-bidi: plaintext` なら、囲みの外の初めの強い字）。要素の `unicode-bidi` を、CSS Writing Modes の表のとおりの制御の字にして
    差し込み、`unicode::bidi::levels` の答えを字に戻す。差し込んだ字は組版の入力に入らないので、字の番号は変わらない
  - `x`・`y` の当たった字の前で塊に分け、2 つ以上あれば、どの塊も `text` の `direction` の囲みで包む。要素の囲みと上書きは、塊の終わりで閉じて次の頭で
    開き直す。次の塊の頭の字から始まる要素は、前の塊の終わりでも 1 度開いて閉じる
  - `text` に書いた `bidi-override`・`isolate-override` は塊ごとの上書きになり、`embed`・`isolate` は効かない。箱のない要素（`display: contents`）の
    `unicode-bidi` は効かない。空の要素の囲みは効く
  - 字の U+2029・U+0085 で段落を切り、開いていた囲みは、塊の囲みも含めて、次の塊か要素の始まりまで開き直さない
  - 見た目の順には、差し込んだ囲みの字の段も要るので、その前に置く字の番号と一緒に返す（`BidiMark`）
  - 125 段より深い要素の制御の字は差し込まない（段の上限を超えて、どれも効かない）。塊ごとに開き直す数が、ここで頭打ちになる
  - 右から左の字も `direction: rtl` も `unicode-bidi` も、字で書いた制御の字もない文では、字の種類を 1 度見るだけで終わる

- D（装飾と基準線。計算の部分まで。木・スタイル・組む本体・描く所につなぐのは、同じ単位の後半）：値を受けて値を返す計算だけで、式は Chrome 159 を測って決めた
  （ADR-240 の計画の §5 と ADR-253）。どの答えも有限（±2¹⁰⁰ の内）。座標は文字の座標（文字の座標系の値に倍率を
  掛けた、画面の px）で、大きさ・長さ・位置のどれも、f32 どうしを掛けて f32 に丸める `screen_px` で直す（f64 で掛けると、切り捨ての境で線が 1 px ずれる）
  - 基準線のずれ（`text::baseline`）：`Placing::settle` が、`text` の基準線の種類・字の要素の `dominant-baseline`・`alignment-baseline`・`baseline-shift` の積もりから、
    字の位置（`at`。丸めない。DOM の口の値）と、描くときだけ足す量（`nudge`。`tspan`・`a`・`textPath` の中の横書きの字だけ）と、線の乗る高さ（`line_y`。縦書きは
    `line_x`）を返す。文字の大きさは 2 つを使い分ける：`baseline-shift` の % と自動・% の太さは `font-size-adjust` の調整の前（`screen_px`）、高さと `central` の式と `from-font` の太さは主な
    書体の大きさ（`text::layout::main_px`）
  - 丸めの升：丸める和は、部分ごとに 1/64 px の升へ載せてから足す（基準線の高さは四捨五入で、ちょうど .5 は小さい方。`baseline-shift` は 1 つずつ 0 の側へ切り捨て）。まとめて丸めると、境で 1 行ずれる。
    線の高さは、`y` でなく字の箱の角（横書きは上の端、縦書きは左の端）を升へ 0 の側に切り捨てた所から数える
  - 線の高さと太さ（`text::decor` の `line_weight`・`from_font`・`line`）：種類 3 × 形 5 と、字の要素の `dominant-baseline` で決まる 2 つの式（アルファベットの基準線から数えるもの・
    字の真ん中から数えるもの。後のものは、言語の札で下線の側が替わる）
  - 線の形（`Line::form` → `LineShape`）：長方形 1 つか 2 つ・点か棒の並び・波。並びは数と周期で持ち、点を確保しない（描く側が 1 つずつ取り出す）。数は長さに比例する
    （点は 2 px に 1 つまで、波は 7 px に 1 つまで。0.5 px より細い点線・破線は、薄い通しの線にする）
  - 途切れ：見る帯（`Line::band`）→ 字の輪郭が帯に当たる所の左右の端（`ink`。幅がなければ切らない）→ 切れ目（`Line::gap`）→ 残る矩形（`keep_rects`）。帯は字のベースラインから数えるので、`ink` の答えは
    輪郭・変形・帯の組（`InkKey`）で覚えられる。`keep_rects` は、線自身の切れ目と、先に描いた同じ種類の外の線の切れ目（`Line::rows` の行だけ）を抜き、重ならない矩形に分ける。
    実線はその矩形を塗り、ほかの形はその中だけに描く。見積もりの `row_sets` は、外の線の行の違う組の数（高さの違う続きをまとめて渡せば、その分増える）
  - 途切れない文字（`text::decor::noskip`）：Chrome を 1 字ずつ測った 139 の範囲（ADR-253）
  - 手間は `ink_cost`・`keep_cost`（式は `cost`）、照らしの口は `fuzzing::decor_ops`

- X2（`textPath` をつなぐ）：まだ

- V1（縦の書体と組版）：まだ

- V2（縦の並べと描く）：まだ

- S（文字の値と節）：文書の側の仕事なので §4.2・§4.3 に書く

Unicode の表は、`sumie-tools` の `gen-unicode` が Unicode の文字のデータベース（UCD。版と SHA-256 を固定）から生成して
`src/unicode/` にコミットする。手で書き換えない（出どころ・ライセンス・版の上げ方は `src/unicode/README.md`）。生成する属性：

| UCD のファイル | 属性 | 使い道 |
|---|---|---|
| UnicodeData.txt | General_Category・Canonical_Combining_Class・正準の分解・1 → 1 の大文字・小文字・語頭の大文字 | 結合の記号・mark の並べ・書体にない合成済みの文字を分解して探す・小型の大文字の合成 |
| CompositionExclusions.txt・DerivedNormalizationProps.txt | 合成の除外（2 つを互いに照らす） | 分解した文字の合成 |
| SpecialCasing.txt | 1 → 多の大文字・小文字・語頭の大文字・言語ごとの大文字 | 小型の大文字の合成・`text-transform` |
| Scripts.txt・ScriptExtensions.txt・PropertyValueAliases.txt | Script・Script_Extensions（4 文字の名前） | 文字の種類の区切り |
| DerivedCoreProperties.txt | Default_Ignorable_Code_Point・Indic_Conjunct_Break | ZWJ・異体字セレクタなどを描かない・まとまりの区切り（GB9c） |
| auxiliary/GraphemeBreakProperty.txt | Grapheme_Cluster_Break | まとまりの区切り |
| emoji/emoji-data.txt | Extended_Pictographic | まとまりの区切り（GB11） |
| extracted/DerivedBidiClass.txt | Bidi_Class（UnicodeData.txt の値と照らす） | UAX #9 |
| BidiMirroring.txt | Bidi_Mirroring_Glyph | 右から左の鏡の文字。UAX #9 の対の括弧（N0） |
| extracted/DerivedJoiningType.txt・ArabicShaping.txt | Joining_Type（2 つを互いに照らす。載らない Mn・Me・Cf を T とする規則を含む）・Joining_Group（ALAPH・DALATH RISH だけ） | アラビア文字の接続 |
| VerticalOrientation.txt | Vertical_Orientation | 縦書き（UAX #50） |

試験だけに使うもの：auxiliary/GraphemeBreakTest.txt・NormalizationTest.txt・BidiTest.txt・BidiCharacterTest.txt。BidiBrackets.txt は使わず、
その頭に書いてある決め（種類が Ps か Pe、Bidi_Class が ON で、鏡の字を持つ字。相手は鏡の字）で導く（65 組）。

---

## 8. 範囲の描画（ADR-13・ADR-38）

- 約束：`Plan::render_region(rect)` の画素は、`Plan::render` の結果の同じ矩形とビット単位で同じ
- 方式：
  - 点・線分・線の外形・破線は計画の段で 1 度だけ、範囲に依らずに決める（§6.1）
  - 範囲と交わる節だけを選ぶ（画素の外接矩形が範囲と交わる節。フィルタは reach で広げた範囲）
  - 要る範囲は 2 つに分ける：計画の段で切るもの（平坦化の切り取り・節と項目の箱・節を飛ばす判定。描く木はキャンバス、
    filter の層の中身はその層の要る範囲。範囲に依らない）と、範囲の描画で使うもの（範囲から求める。いつも前者の内）（ADR-204）
  - 層の原点はキャンバスの画素の格子に揃え、層の矩形は「全体の描画での層の矩形 ∩ 広げた範囲」にする（フィルタの計算面は、
    回転・斜めの下では利用者の座標の原点に揃えた局所の面の格子。§6.4）
  - pattern のタイル・フィルタの計算面・mask の輝度の層・feImage の格子は、範囲に依らない格子と大きさで作る（範囲で切るのは
    最後の写しだけ）
  - セルは線分の元の両端から閉じた式で求め、範囲の左の外の分は cover だけを足す（整数なので同じ値。§6.1）
  - フィルタは reach で広げた矩形で計算して範囲を切り出す。広げられないもの（feTile・`wrap` の feConvolveMatrix）は入力の
    部分領域の全体を求める（ADR-198 (4)(n)）
- `estimate_region` は範囲ごとの手間と確保を返す。Kura はタイル 1 枚あたりの作業領域（`per_task`）として使い、`Plan` の
  `held_bytes` を共有の分（`shared`）にする
- 確かめ方：種つきのランダムな矩形（1 画素・端・空・全体・256 に揃えたタイル）で全体の切り出しと比べる性質のテスト。
  範囲の境目をまたぐ曲線・破線・太い線・巨大な図形の例を必ず入れる

---

## 9. 安全の仕組み

| 危険 | 仕組み |
|---|---|
| スタックのあふれ | 再帰しない。木のたどり・セレクタの照合・参照の解決・展開・フィルタの連鎖・CFF の副手続き・複合の glyf・入れ子の lookup は明示の積み上げ。入れ子の `Box` を持つ型を作らない（捨てるときと `derive` で再帰する）。大きな配列をスタックに置かない（`clippy::large_stack_arrays`・`large_stack_frames`）。NFR-03 の小さいスタックのテスト |
| 終わらないループ | 走査はどの枝も 1 バイト以上進む。状態機械（`morx`・`kerx`）は歩数の上限。ほかのループは回る数を先に `spend` する |
| 上限を超える確保 | `mem` の口だけで確保し、先に見積もって断る。漏れは数える確保器の試験で見つける（§5.1） |
| panic | CLAUDE.md の一覧（clippy の lint・`disallowed-*`・`tests/rules.rs`）。一覧は M0 で、std の文書の Panics の節と確保する口から機械的に作る |
| ビルドで分かれる振る舞い | `cfg(debug_assertions)`・`cfg!(debug_assertions)`・ライブラリの `[features]` を持たない（`tests/rules.rs`） |
| 壊れたフォント | §7.1。表の範囲の外を読まない。壊れた書体は `FontSet` が飛ばし、壊れた表は無いもの、壊れた字形は空として警告 |
| 巨大な数・座標 | 数は有限の `f64` だけ（FR-ST-15）。変形のあとの点が有限でない節は描かない。決まった箱の外の片側にある曲線は平坦化しない。決まった箱で切ってから固定小数にする。平坦化の点の数は見積もりで抑える（§6.1。ADR-32） |

パーサーごとに cargo-fuzz の対象と、種つきの変異のテスト（`tests/mutate.rs`。M5 の表と書体は
`mutate_unicode.rs`・`mutate_bidi.rs`・`mutate_font_index.rs`・`mutate_font_select.rs`・`mutate_outline.rs`・`mutate_font_var.rs`・`mutate_font_vert.rs`・
`mutate_shape_ot.rs`・`mutate_shape_aat.rs`・`mutate_shape_item.rs`・`mutate_shape.rs`・`mutate_layout.rs`・`mutate_decor.rs`、`var()` の展開は
`mutate_subst.rs`（素朴な実装と比べる。値は testkit の `var_gen` が作る）。種と回数を固定。`sumie-testkit` の
ChaCha8）を持つ。

---

## 10. 照合と試験の道具（sumie-tools）

M0 にあるのは `oracle`・`compare`・`bench`（と子の `bench-one`）・`corpus`（`import-resvg`・`resvg-source`・`fetch-w3c`・
`fetch-real`・`index`）・`gen-heavy`・`kura-compat`・`oracle-lock`・`gen-disallowed`・`check-lint-probe`。M1 で `probe`・`wellformed`・`latency`・`sizes`・`values`
を、M2 で `compare-sumie`・`bench-sumie` を、M5 で `check-fonts`・`check-outlines`・`check-variations`・`font-pick`・`gen-unicode`・`dom`・`shape-diff`・`layout-diff`・`box-diff`・`ot-diff`・`ot-max`・`gen-fonts`・`check-aat` を、M6 で `check-verticals` を足した。「（M5 から）」
などの印のものはまだない。描いた画素を PNG にする口と
ゴールデンの行は、道具でなく `compare-sumie` の出力（`img/<id>-s.png`）と試験（`cargo test -p sumie --test golden -- --ignored
regenerate_renders`）が受け持つ。

| 道具 | すること |
|---|---|
| `oracle resvg` | resvg 0.48.1（Kura と同じ feature）を、Kura と同じ usvg の設定（総称の書体 Times・Helvetica・Apple Chancery・Papyrus・Courier、フォントを名前の順に登録、languages、`default_size`）で描く（出力は乗算済み）。resvg の下の依存（svgtypes・roxmltree・unicode-script など）の版も Kura の Cargo.lock に揃え、`crates/sumie-tools/oracle-lock.txt`（`oracle-lock` が Kura の lock から書く。Kura の rev つき）と試験で照らす（ADR-57 (1)） |
| `oracle chrome` | 版を決めた Chrome for Testing（下の「Chrome の置き方」）のヘッドレスで描く（決めた描き方は下の「Chrome の描き方」。Chrome の版を記録）。PNG はストレートなので、決めた式で乗算済みに直す。`--fonts <フォルダ>` なら、文字のある文書に、文字の関門と同じようにそのフォルダの書体を注ぎ込み、Chrome が使った書体を出す（総称に当てる試験の書体がないフォルダは受けない。書体の爆弾は resvg だけで見る。要素の入れ子が約 30 段を超える文書は、書体を測れないので誤りになる） |
| `compare` | 2 つの描画の差を乗算済みの RGBA8 で測る（ADR-15 の基準）・差の画像・一覧の HTML。行に描いた入力の BLAKE3（`input`）を書く |
| `compare-sumie` | sumie を resvg・Chrome と比べる（M2 から。ADR-89 (2)）：ub・animation・script の印のものを外し、ほかの印のものも sumie で描く（ADR-103 (2)）。`NotYet` と描かない機能（`TextWithoutFonts`・`Image`・`NestedSvg`・`ImageFormat`・外を指す画像・壊れた画像。ADR-172 (7)・ADR-180）は理由ごとに数えて外し、ADR-78 (4) の例外の断り（マークアップを含む実体）も外す。ほかの断りは sumie だけの断り（1 件でも不合格）。細かい基準は中身で群を分けて当てる（試しの SVG は印を持たない。ADR-199 (3)・ADR-205 (1)・ADR-206 (5)）：画像を含むもの（sumie が画像のデコーダを使ったもの）は Chrome とだけ 16/255・1%、filter を含むもの（字面の印 `corpus::features` の `filter`。使わない filter の定義だけでも入る）は 16/255・1%（Chrome との平らな所の差は見ない）、グラデーションを含むもの（同じく `gradient`：`linearGradient`・`radialGradient` の要素）は 16/255・1%（Chrome との平らな所の差も見る）、ほかは図形と単色の基準（目標の 0.5% と分布はこの群だけで数える）。倍率は長い辺が 200 画素に満たなければ整数倍（試しの SVG は倍率 1）で、resvg が読む段で断ったものは sumie の倍率 1 の大きさから同じ式で決める（ADR-205 (2)）。**合否は NFR-11 の「大きな崩れ」の線で出す（ADR-267 (2)・ADR-268。読み方は、この節の「絵の合否の読み方」）。Chrome は起こさず、撮影済みの絵だけを使う。** 細かい基準は合否にせず、通った数・外れたもの・前の回より悪くなったものを並べる（外れたもの：sumie だけの断り・resvg との大きさの違い・大きな差の画素、画像を含まないものでは resvg と Chrome が通るのに sumie が両方から外れるもの、画像も filter も含まないものでは Chrome との平らな所の差、画像を含むものでは Chrome との 16/255・1% の外れ。ADR-101 (2)・ADR-103 (2)・ADR-104 (7)・ADR-113 (6)・ADR-199）。`--cache` の初めのフォルダが「前の回」で（渡さなければ撮影済みの絵の置き場）、2 つ目からは絵を借りるだけ。写しは道・入力のダイジェスト・倍率・書体の印が同じときだけ使い、Chrome の絵は版も照らす。report.jsonl は、合否（`judge`）・大きな差の画素の数（`big` は Chrome と、`big_r` は resvg と）・Chrome の絵を使えない理由（`no_shot`）・当てた細かい基準（`basis`）とその合否・一部の回か（`partial`）を書く。基準を書いていない古い写しの合否は図形と単色の基準とみなして、基準が違えば写しの絵から測り直して前の回と比べる（ADR-199 (5)） |
| `bench-sumie` | sumie の段ごとの時間（読む・木を作る・計画・描く・タイルの合計。`--repeat` 回の最小）と見積もりの手間、時間 ÷ 手間（ns／単位）を並べる（M2 から。NFR-05・NFR-07）。見積もりが断れば、断った段と要る量を書く。`--fonts none\|system\|<フォルダ>`（既定は `none`）で渡す書体を選び、頭の 1 行に集まりを作った時間・書体の数・飛ばした数・持つ量を書く。関門の `--fonts` と違って、総称の書体のないフォルダと、家の名前の重なる書体（書体の爆弾）も受ける。集まりを作る時間は 1 回だけの値なので、集まりを作る段（書体の爆弾の `font-cmap4-overlap`・`font-name-records`・`font-ttc-*`・`font-same-family-4096`、NFR の `FontSet::new`）の時間 ÷ 手間と確保の山は `check-fonts --fonts <フォルダ>` で測る |
| `corpus` | 照合の集まりの取り込み（出どころ・版・ライセンス・ダイジェストの一覧。resvg の試験・W3C・実例の SVG。ADR-21・ADR-59）と、使っている機能での分類（マイルストーンごとの範囲を選ぶ） |
| `probe` | M1 の範囲を決める照らし：CSS のセレクタ・アットルール・カスケード・SVG 2 の属性・値の書き方・大きさの端の小さな SVG を `tests/svg/m1-probe/` に書き、resvg と Chrome で描いて、決めた点の色で「効く・効かない」を表にする（`README.md`。ADR-64） |
| `wellformed` | XML の整形式の照らし：照合の集まり・Kura のファズのコーパス（`--kura-fuzz <dir>`。読むだけで、名前は BLAKE3 にする）・変異（`--mutate N`）・端の例を、roxmltree（usvg が外に出しているもの）と sumie の XML の段（`sumie::fuzzing::xml_parse`）の両方で読み、受ける・断るの食い違いと、どちらも読む文書の木（名前空間・名前・属性・文字。`sumie::fuzzing::xml_tree`。ATTLIST のある文書は比べない）の違いを `local/wellformed/`（`summary.md`・`result.jsonl`・食い違った入力の `diff/`）に書く（FR-IN-04・ADR-65） |
| `values` | 計算した値の照らし（ADR-63 (5)）：照合の集まりを Kura の設定の usvg の木と sumie の `fuzzing::computed_values` で読み、id のある要素（id がどちらにも 1 つだけのもの）ごとに、描く木に入るか・根からの変形・塗り・線（塗り・不透明度・太さ）・不透明度・表示を比べる。図形は usvg の path と、群は usvg の群と比べ、図形の不透明度は最も近い id のある祖先までの積で比べる（usvg は図形の上に名前のない群を作る）。`local/values/`（`summary.md`・`result.jsonl`）に書く。`--dump <in.svg>` で 1 つの文書の両方を並べる |
| `sizes` | 受ける・断ると大きさの照らし：照合の集まりを Kura の設定の resvg と sumie の `parse` で読み、`Document::size`・`pixel_size(1)` を resvg の木の大きさと比べる（同じ・中身で決まる（M2 から比べる）・違う・sumie が断る・resvg が断る）。`local/sizes/`（`summary.md`・`result.jsonl`）に書く（FR-OUT-02・NFR-10）。あわせて、usvg が描く木のために解こうとした画像の種類（画像の参照を解く口で記録し、読まずに捨てる）と `Document::needs` を比べる（ADR-63 (1)） |
| `latency` | 敵対的な入力（レビューで見つかった、払わない長いループや 2 乗の形を集めたもの。`--scale N` で大きくする）を `sumie::parse` に通し、手間・実時間・1 単位あたりの実時間・中止の印を読む間の実時間の最大を表にする（FR-LIM-04・FR-LIM-05・NFR-05・NFR-06。M7 の校正の資料にもする） |
| `kura-compat` | Kura の側の「描く／断る」と大きさの一覧（`corpus/kura-request.md`）と照らす（ADR-62 (4)。依頼は取り下げたので、一覧が届いたときに使う。ADR-63 (1)） |
| `oracle-lock` | 照合の相手の依存の閉包の版と checksum を Kura の Cargo.lock と照らして記録する（ADR-57 (1)・ADR-60 (5)） |
| `gen-disallowed`・`check-lint-probe` | ライブラリの禁じる口の一覧を std の文書から作る・それが本当に拾われるかを試しのクレートで確かめる（ADR-49） |
| `gen-heavy` | 重い入力の生成（下の 2 つの表）。種と引数を固定し、作った入力のダイジェストを記録する。`--small` は、文字の入力の小さい版だけを `local/heavy-small/` に作る（形を目で見るため） |
| `gen-fonts` | 試験用の AAT のフォントの生成（写しを許すフォントに fontTools 4.69.1 で `morx`・`kerx`・`ankr`・Apple の `kern`・`trak` を足す。台本は `tests/fonts/aat/gen_fonts.py`、出どころと作り方は `tests/fonts/README.md`）。`--check` は、作り直して、置いてあるものとバイトまで同じかを見る |
| `check-aat` | AAT の組版の照らし：書体の `morx`・`kerx`・`kern`・`trak` を持つもの全部と、種つきの乱数で作った表の書体を、hb-shape・harfrust と照らす（字形の番号・まとまり・送り・ずれ。どちらも出力だけを使う）。hb-shape と違うもの（理由つきの一覧 `KNOWN` にないもの）があれば誤りで終わり、harfrust とだけ違うものは数える。文字の並びは、前の段（向き・まとまり・正規化）のかからない字だけ。結合の記号を持つ書体は、字に記号を 1 つ以上付けた並びも（正規化で変わらない組だけ）、見えない字を持つ書体は、それを混ぜた並びも。右から左の字を持つ書体は、その字だけの並び・「字＋記号」の並び・見えない字を混ぜた並びを、右から左でも。向きが文字の種類の本来の向きと逆の区切り（字の並びを裏返して組む。§7.2 の M）も、どちらの向きの字でも、字のない区切り（数字・国旗・約物・絵文字）でも。あとから落ちてくる書体（`--fonts assets`）も見る。途中でやめて比べられない入力が多すぎるとき（書体が 100 を超えるとき、全体の 1%）も誤り。GPOS か OpenType の `kern` を使う書体は置き換えだけを見る。使った歩数の最大も書く |
| `bench` | resvg 単体と同じ入力で時間・確保のピークを比べる（1 件ずつ子のプロセス `bench-one`）。タイルで描いたときの合計の時間も測る（M2 から） |
| `check-fonts` | 書体の索引を JSON の行で書き出し、`FontSet::new` の時間と確保を測る（`--hostile` は、手間を使い切ろうとする書体で）。`--against skrifa` は、名前とその引き・値・可変の軸・U+0000〜10FFFF の全部の字の字形と持つ字・異体字の組・同じ家の書体・飛ばした書体を、read-fonts と skrifa の読みと照らす（索引の決めは道具の側にも別に書いてあり、違いが 1 つでもあれば誤りで終わる。副表の選び方など、決めが skrifa と違うための違いは、誤りにせず分けて数える。飛ばした書体は、索引の歩の数え方を道具の側にも書いて、飛ばすはずの書体と理由を作り、報告の全部と両方の向きで比べる） |
| `check-outlines` | 字形の輪郭の照らし：書体の全字形を sumie と skrifa で読み、書体の単位で比べる（可変の書体は既定の位置。skrifa は出力だけを使う）。輪郭の数と順・始めの点・向き・座標が同じことを見て、理由の分かっている違いは数えるだけにする：複合の字形のずれ（左の余白の扱いの差（ADR-229 (3)）から輪郭ごとに計算した量のとおりのものだけ）・CFF の座標の小数（skrifa は小さい方の整数に切り捨てる。こちらも切り捨てれば同じものだけ）。CFF は、全字形を testkit の別に書いた読みともビットで比べる。ほかの違い・壊れた字形・字形ごとの上限に当たる字形・輪郭の表があるのに読めない書体があれば誤りで終わる。`--list` で道の一覧（1 行に 1 つ）を渡せる |
| `check-variations` | 可変の書体の照らし（§7.1 の V）：`glyf` の可変の書体の全字形を、軸の端・間・名前つきの実体の値で sumie と skrifa に読ませ、座標・送り・x の高さ・大文字の高さ・輪郭を比べる（skrifa は出力だけを使う）。輪郭と 4 つの高さは、testkit の別に書いた読み（`naive_var`）ともビットで比べる。理由の分かっている違いは、計算した量のとおりのものだけを数える：左の余白の扱いと skrifa の丸め・負の送りを 0 で止めること・USE_MY_METRICS の部品の送りの差分を使わないこと・半分のきわの丸めの分かれ目。1 単位を超えるずれは、字形の数と最大を出し、一覧にも書く。`--random <数>` は、軸の数・既定の位置・目盛り・`avar`・`HVAR`・`gvar`・`MVAR`・点の番号・頂点・領域・名前つきの実体などを種つきの乱数で混ぜた書体を作り、境の両側の値でも照らして、2 軸の掛け合わせが全部出たかも見る（ADR-233 (1) の、絵に出ない単位の突き合わせ） |
| `check-verticals` | 縦書きの送りと原点の照らし（§7.1 の V1）：縦の表のある書体の全字形を、手元の `hb-shape` の縦書き（出力だけを使う。可変の書体は既定の実体）と、testkit の別に書いた読み（可変の書体は軸の端と間でも）と比べる。`hb-shape` は箱の上の端に字形の頭の yMax を使うので、上の余白に頭の yMax を足して比べ、点の箱と違う字形は数を出す。`hb-shape` に渡す一時の書体では、部品の USE_MY_METRICS の印を消す。違いか、読めない書体か、壊れた縦の表のある書体があれば誤りで終わる。`--fonts system` が見るのは 2 つのフォルダだけなので、ほかの書体は `--list` に道の一覧を渡す |
| `font-pick` | 書体の選び方の照らし（§7.1）：問いの表（家の並び・太さ・幅・傾き・言語・文字）ごとに、sumie と resvg が選んだ書体を表に書き、同じ問いの SVG を書き出す（Chrome が使った書体と比べるため） |
| `gen-unicode` | Unicode の表の生成（§7.2） |
| `dom` | Chrome の DOM の測り：字の数・字ごとの始めと終わり・箱・向き・外接矩形・計算した値・Chrome が使った書体（文字の節ごとに聞いて足す。`use` の写しは影の木をたどって `copies` に）を JSON の行で出す。1 文書ごとに Chrome を立てる（続けて測ると前の文書の組みが残る） |
| `shape-diff` | 組版の照らし：正（harfrust か、`--base hb` なら手元の本家の `hb-shape`）と、ほかの組版（`hb-shape`・sumie の `shape_run`（方式を OpenType か AAT に決めて照らせる）・確かめ用の harfrust）の、字形の番号・まとまり・送り・ずれを照らす。どちらも出力だけを使う。`--direction` で右から左・縦に組む（`--against sumie` では、縦と、`--method ot` の右から左は誤り。`--method aat` では、鏡の字の多い、矢印と数学の範囲は外す）。`--against-direction` は相手だけの向きで、向きの違いを見つけることを確かめるのに使う。右から左と縦は `--base hb` を正にする（インドの文字の記号の順・ヘブライの記号のずれ・縦の送りの表のない書体などで harfrust が違う）。正と相手が同じ組版で向きも同じなら誤り。`rtl` には、右から左に書く字も足す（左から右の字だけでは、裏返して左から右に組む道しか通らない）：方式を決めないときはシリア文字・ンコ・ティフナグ・古イタリア文字と、ほかの右から左の文字の全部、決めたときはヘブライ・ターナ（`morx` のある書体にはアラビア文字も）、どちらにも括弧の入ったヘブライの文と、`rtlm` を持つ「√」。シリア文字だけのつなぎの形・`rtla`・古イタリア文字の `rtlm`・古ハンガリー文字の `ltrm` の切り忘れ・右から左の `kerx` は、方式を決めないときだけ見える。方式を決めないときは、続けて書く文字などの、字ごとに記号の付く並び・記号の順の決まった文・「ب」200 字の鎖もいつも足し、終わりに、比べた書体と入力の数を文字の種類ごとに、`morx` のない書体とある書体に分けて出す（`morx` のない書体の入力が 0 の文字は、OpenType の組版を確かめていないので、名前を並べる）。`--items` は、文の途中を切り出した区切り（前後の字と文字の種類つき）も組む：区切りの境を越えるつなぎと、数字だけの区切りは、これがないと見えない。向きが逆の区切りは、sumie が断るので、比べずに数だけを出す |
| `box-diff` | `text` の外接矩形の照らし：木に入れる段が組む箱（`fuzzing::text_boxes`）を、Chrome の DOM の getBBox と比べる。`--axes` は文字の置き場・効果・書体の種類・値の文脈の 2 つずつの組の全部（638 枚）、`--random N --seed S` は種つきの乱数の文書。同じ書体（`--fonts system` か、フォルダ）を渡す。違いがあれば大きい順に並べて誤りで終わる（許しは 0.002 px ＋ 原点からの遠さ × 10⁻⁶）。残る違いは、合成の太字の箱（太らせる幅の差で、字の大きさの 1% ほどまで。横に伸ばした字では伸びの分だけ大きい）・代わりの書体の選び方・大きさを書かない文字の既定（12 と 16） |
| `layout-diff` | 字の位置の照らし（§7.2 の L）：種つきの乱数の文を、読む・割り当て・組版・並べ方まで sumie で通し、Chrome の DOM の、字ごとの始め・終わり・回転と比べる。文は、位置の指定の細目（カーニングなどを切る）・節の境・書体と言葉と組みの宣言を混ぜた本物の組みの 3 種類。`--fonts system` は macOS のシステムの書体（手元だけ。本物の組みの文と、`trak` をねらう文だけ）。違いは決まった理由に分け、画面で 1 px 以上のものは、ほかの違いが隠れていないことを 2 つの口で確かめる。1 つ目は、送りの幅だけの理由（書体の違い・大きさと送りの丸め方の違い）で、違ってよいまとまりの幅だけを Chrome の答えから逆に求めて入れ、同じ文のまま並べ直して、全部の字が合うときだけ認める（答えからは幅が決まらない文は、その数を印字する）。2 つ目は、理由の元だけを抜いた文を測り直す。元が 2 つ重なって起きる理由（2 つ目からの書体と `font-size-adjust` など）では、片方ずつ抜いた文の全部が合ってはじめて認める。抜き方がないか、抜いても残れば、書体を並びの初めの 1 つに、次に固定の 1 つに減らし、その書体の持たない字だけを `n` に替える（書体の境はなくなるので、そうした文の数を印字する）。失敗で終わるのは、理由の分からない違い・字の箱のはみ出し・読めずに飛ばした文のどれかがあるときと、乱数の文で、理由つきの文が理由ごとの上限を超えるか、わざと間違えた丸め方との違いが見えないとき（後の方は `--count` が 200 以上のときだけ。`--svg` で手で書いた文では、この 2 つを見ない。もとの形のまま合ったのではない文は、測り直した形の名前を全部印字する）。ほかの引数は `--count`・`--seed`・`--list`・`--keep`・`--shrink`（合わない文を縮める）。`--ink` は、位置の代わりに絵を比べる：DOM の位置は基の字に付く記号の絵を見ないので、記号の付いた短い文に位置の指定と合成を重ね、画面で 380 px 以上にして、sumie の置いた字形の輪郭をパスにした絵と、Chrome が文字を描いた絵を、画素で比べる。違ってよいのは、代わりの書体が違う文と、代わりの書体に当てる `font-size-adjust` の倍率が違う文（その宣言を抜いて描けば合うことを確かめる）だけで、乱数の文ではその数にも上限がある |
| `ot-diff` | 乱数の GDEF・GSUB・GPOS・`kern` の表を持つ書体を作り、OpenType の組版を、手元の本家の `hb-shape`（`--against harfrust` なら harfrust）と照らす。違いは、違いが残る間だけ小さくして出す。`--confirm` は、harfrust と違うもののうち `hb-shape` とも違うものだけを残す。`--direction`・`--against-direction` は向き（`auto` はない）。`rtl` では、右から左に書く文字（ターナ）として組む：sumie と比べるときは全部、harfrust と `hb-shape` を比べるときは 4 件に 3 件（残りはラテン文字）。つなぎの形・`rtla`・`rtlm`・`vert`・縦の送りの表は乱数の表に出ないので、`shape-diff` で見る（シリア文字だけのつなぎの形と `rtla` は `--method auto --direction rtl`）。`--own` で、sumie の代わりに harfrust か `hb-shape` を自分の側に置く |
| `ot-max` | OpenType の組版が実際の書体で使う量（1 字あたりの歩数・持ち分に対する割合・計画の歩数・字形の伸び・時間）の最大を測る。乱数の字の並びと、記号や字のくり返しを、既定と端の座標で組む |
| `probe --set m5` | M5 の描き方を決める照らし（`tests/svg/m5-probe/`。絵は `local/decide/m5/`）。`--dir` で、好きなフォルダの SVG を 1 枚ずつ別の Chrome で描いて測り、`result.jsonl` に書く |
| `probe --set m6` | M6 の単位 C が測った値の端の場合（`tests/svg/m6-probe/`。絵は `local/decide/m6/`）。`tests/fonts/resvg/` の書体だけを使い、resvg に渡して Chrome に注ぎ込む。Chrome がほかの書体で描いたら誤り |
| `compare-sumie --fonts` | 関門に書体を渡す：`none`（既定。前と同じ）・`system`（X2）・フォルダ（X1）。sumie・resvg に同じ書体と総称の割り当てを渡し、同じ書体で撮った Chrome の絵と比べる（絵は、書体の指定を書き換えた写しを撮り、使った書体を DOM で確かめたもの。resvg と違う書体なら要約に並べる）。書体の印を `report.jsonl` の `fonts` に書き、写しは印の同じものだけを使う。フォルダの印は、書体のバイト列と注ぎ込み方だけから作るので、macOS を更新しても撮影済みの絵を使い続けられる。`system` の印には、macOS の版・言語の並び・書体のフォルダの中身も入る（ADR-268 (4)） |

**絵の合否の読み方**（ADR-267 (2)・ADR-268）：`compare-sumie` の `summary.txt` の「絵の合否」の節。`index.html` には、同じ節と、不合格・人が見るもの・差の大きい順の絵が並ぶ。
- **不合格**：Chrome の絵と、大きな差の画素が 0.1% を超えた・sumie だけが断った・大きさが resvg と違う・撮影済みの絵のある文書がその絵と
  比べられなくなった（SVG を変えた・外した・消した）。最後のものは、調べた理由を `compare_sumie/gate.rs` の `LOST` に「何が起きたか」と一緒に
  書けば外れる（違うことが起きれば、また不合格）。名前を変えただけなら `compare_sumie.rs` の `MOVED` に書く（絵も新しい名前で使う）
- **人が見て決める**：Chrome の絵と、16/255 を超える画素が 5% を超えた・絵がなくて resvg と線を超えた・絵がなくて resvg とも比べられない（画像を
  含むもの・resvg だけが断るもの）。絵を並べてユーザーに見せる。よいと決まれば、Chrome の絵のあるものは理由と上限を `KNOWN` に書く。絵のない文書の
  分を書く所はまだない（いまは 1 件もない。初めの 1 件が出たときに作る）
- **既知の差**：線を超えるが、`KNOWN` に書いた上限（どれも）の内のもの。理由は Chrome との差なので、絵のない文書には当てない
- **不確か**：撮影済みの絵の置き場がない（別の機械など）。**参考**：一部か別の集まり・既定でない倍率。どちらも合格にしない
- 置き場（定数 `SHOTS`。`local/compare/sumie-m4-9` と、文字は `sumie-m5-p2-1`）は、渡さなくてもいつも読む。`report.jsonl` の絵のある行の数が違えば
  誤りにし、始めに前の出力を消す道具（`compare`・`compare-sumie`・`css-sweep`）の出力には選べない。新しく撮った絵の置き場も `SHOTS` に足す
- 直前の回と比べるときは、`--cache` にその回の出力を渡す（置き場を渡すか、何も渡さなければ、「前の回」は絵を撮った回になる）
- 絵のない文書で、前の回は比べたのに今回は比べていないものは、並べて知らせるだけ（集まりの増減は git に、外した理由は要約に出る）

**Chrome の置き方**（ADR-236）：照合に使う Chrome は、ふだん使うブラウザーでなく Chrome for Testing（`com.google.chrome.for.testing`）。
版は道具の定数 `oracle::CHROME_VERSION` で決め、本体のリポジトリの `local/chrome/guarded-<版>/`（git の外。どの
worktree からも同じ所。版だけの名前にしないのは、歯止めのない前の道具と台本に見つけさせないため）で、Google の配布元（`storage.googleapis.com/chrome-for-testing-public/<版>/mac-arm64/chrome-mac-arm64.zip`）の
zip を展開する（中に `chrome-mac-arm64/` がある）。出どころ・大きさ・SHA-256 は ADR と `local/chrome/README.md` に書く。置いた物がないか、`Info.plist` の版が
違えば誤りにする（起こさずに読む。`/Applications` の Chrome と `com.google.Chrome` は、`SUMIE_CHROME` で渡しても断る）。ふだんの Chrome を使わないのは、画面なしで起こしても同じアプリとして
macOS に登録され、使う人の Chrome の起動とぶつかりうることと、自動の更新で照合の相手の版が変わるため。

- 版を上げるとき（道具は定数と違う版を断るので、`SUMIE_CHROME` で新しい版を渡しても比べられない）。**いまは上げない**：写しは版が違うと使わないので、定数を替えると
  撮影済みの絵（約 3,800 枚）が全部使われなくなり、起動の上限の内では撮り直せない。古い版の絵を使い続ける口を先に作る：
  1. ユーザーの許しを得て、zip を `curl` で落とし（ブラウザーで落とすと隔離の印が付く）、大きさと、配布元の `x-goog-hash` の MD5 を照らして、
     `local/chrome/guarded-<新しい版>/` で展開する。前の版は消さない
  2. 定数だけを替えた道具を、別の作業フォルダに組み立てる
  3. 代表の絵（48 枚まで）を、今の版と新しい版で 1 回ずつの起動で撮り（1 日の上限の内。まとめて撮る口はまだないので、先に作る）、
     バイトで比べる。`dom` の測りは 1 文書に 1 回の起動が要るので、比べるなら日を分けて数件だけ
  4. 残った違いをユーザーに見せて、替えるかを決める
  5. 定数・共有の台本の道・`local/chrome/README.md` を替え、ADR に版・大きさ・ハッシュ・比べた結果を書く
- 環境変数：`SUMIE_CHROME` で実行ファイルを替えられる。本体のリポジトリの場所が分からない所（git の外）では、起動の記録を読めないので起こさない
- 起動は `launch::Guard` だけを通る（ADR-267 (1)）：1 日の上限（定数 `DAILY_LIMIT`）・同時に 1 つ・Chrome の写しの数。記録は `local/chrome/ledger.jsonl`、
  錠は `launch.lock`、止め札は `STOP`。起こす前に記録し、失敗も 1 回と数える。何回も起こす道具は、始める前に残りの回数を見て、足りなければ 1 回も
  起こさずに断る。例外が 1 つあり、上限を上げる前に直す：`layout-diff` は測り直しの分を数えない。撮影済みの絵のあるフォルダ（`local/compare/sumie-m4-9`、
  文字は `sumie-m5-p2-1`）は消さない
- Chrome は、道具の持つ管が閉じると、子ごと止める台本（`launch::SCRIPT`）を通して起こす。管が閉じたら 10 秒待ち、終わってと頼み、さらに 5 秒待ってから
  強制終了する（強制終了すると、Chrome の写しが残る）。台本は道具と別の組で動くので、道具が落ちても、Ctrl-C・`timeout`・端末が閉じる信号が起動の途中に
  来ても、Chrome のプロセスは残らない（写しは残りうる。残れば止め札を置く。ふだんの Chrome の写しでは止めない）。前の道具の Chrome がまだ動いて
  いれば次は起こさず、動いているかが分からなければ 30 秒待ってから起こす
- Chrome for Testing は窓の上に自動テストの知らせの帯（56 画素）を出して頁を縮めるので、`--disable-infobars` で消す。`dom` は窓を
  `--window-size=756,556`（頁は 756 × 469）に決める（幅・高さのない文書は窓に合わせて伸び、字の大きさと測りが変わるため）

**Chrome の描き方**（M0 で決めた。ADR-52・ADR-57 (2)・ADR-60）：SVG を HTML の `<img>`（CSS の画素で resvg の小数のままの大きさ、切り出しは resvg の整数の大きさ W・H）で
左上に置き、`--headless --disable-gpu --hide-scrollbars --disable-infobars --default-background-color=00000000 --force-device-scale-factor=1
--force-color-profile=srgb --window-size=max(W+1,800),max(H+1,600) --screenshot` で撮って、左上の W × H を切り出す。ヘッドレスの
窓の幅は 500 より小さくできず、SVG の文書を直に開くと viewBox だけの SVG が広い表示の領域の真ん中に描かれるため。
`--disable-gpu` は GPU を使わないソフトウェアのラスタ化に固定する（既定の起動では 64 × 64 の円の線で縁の α が 126 → 116
などと変わり、GPU と駆動の層に依るので、機械が変わると分布が再現しない）。Chrome が SVG を読めないときは `<img>` の
`onerror` で窓の背景を印の色（rgb(255,0,255)）にし、窓の右下の画素（切り出す領域の外）でそれを見て「Chrome が描けない」に
する（壊れた画像の印を差として数えない）。撮った絵が窓より小さいときも誤りにする。1 回の撮影の時間の上限は 120 秒で、撮れない・
時間切れでも、やり直さない（ADR-267 (1)）。
大きさは CSS の画素で小数のまま渡すが、Chrome は `<img>` を画素の格子に合わせるので、大きさが整数でない文書（`10.5`・`10mm`
など）は引き伸ばして描き、縁の値が resvg と食い違う（照合の結果に `fractional_size` の印を付ける）。Chrome の CPU のラスタは
命令の種類で縁の値が変わりうるので、照合と計測の記録に CPU の名前を書く。`prefers-color-scheme` を使う SVG は OS の見た目の
設定で変わる（今の集まりにはない）。照合の働き手は 256 MiB のスタックで回し（深い入れ子で全体が落ちないように）、前の回の
出力を消してから書く。
画像としての SVG は外の資源を読まない（resvg の `resources_dir: None` と揃う）。乗算済みに直す式は `(c × a + 127) / 255`。
M0 の照合は Chrome 157.0.8103.79。

`gen-heavy` の入力（M0 で引数を決めた。`sumie-tools gen-heavy` が `local/heavy/` に作り、`index.jsonl` に引数と BLAKE3 を書く。
超越関数を使わず（角は定数の表）、どの OS でも同じバイト列で、道具の試験が BLAKE3 を照らす。S1・S4 の 1 本・pattern の入れ子は
Kura の試験の入力（`SLOW_SHAPE`・`SLOW_DECODE`・`nested_pattern_clones_are_refused_before_usvg`）と同じ形。ほかは Kura の説明から
作った同じ性質の入力で、Kura の元の入力の写しではない。地図風の線と S5 は Kura の元の引数が分からない）。「Kura」の列は Kura の
記録の時間（S1〜S7 は Kura の `docs/editing.md` §9.5 と `svg_worker` の注釈。地図風の線は働き手を通した値の時間）。resvg 単体の
時間と確保の山は M0 の計測（下の「resvg 単体の計測」）：

| 名前 | 引数 | Kura |
|---|---|---|
| `map-lines` | 4096 × 4096・折れ線 1,000 本 × 300 区間（30 万区間）・ランダムウォーク（8 方向・1 歩 2〜12 画素）・線の幅 1.5・継ぎ目と端 round・ChaCha8 の種 1 | 4.5 秒（働き手を通した値。元の引数は分からない） |
| `map-shapes` | 4096 × 4096・閉じた path 45,000 本（1 本 20 頂点・半径 4〜20 画素を頂点ごとに 0.6〜1.0 倍に揺らす（2.4〜20 画素）・8 色の塗り）・種 2（約 14.5 MiB） | 形 0.24 秒 |
| `s1-rotated-thick-stroke` | 100 × 100・`translate(1e9)` と `rotate(-12.5)` の下の、太さ 1e7 の線の 3 次曲線 2 区間（`SLOW_SHAPE`） | 2 区間で 2.6 秒（40 区間・1.4 KB で 7 分） |
| `s2-many-stops` | 1000 × 1000・stop 10 万のグラデーションで塗った全面の rect 10 枚 | 32 秒 |
| `s3-same-offset-stops` | 100 × 100・offset がすべて 0.5 の stop 40 万（短く書いて入力の上限 16 MiB に収める） | 形 14 秒 |
| `s4-fine-dashes-one` | 1000 × 1000・3 次曲線 1 本・太さ 3・破線 `0.0005 0.000501`・丸い端（`SLOW_DECODE`） | 8.9 秒 |
| `s4-fine-dashes-37` | 同じ曲線を縦に 26 ずつずらした 37 本 | 310 秒 |
| `s5-rotated-pattern` | 4000 × 4000・`patternTransform="rotate(30)"` の 4 × 4 のタイルで塗った全面 | 102 秒（元の引数は分からない） |
| `s6-textpath-unseparated-transform` | 200 × 100・`transform="translate(10-5)"` の path へのふつうの textPath（かならず描く互換の例） | — |
| `s7-turbulence-octaves` | 1000 × 1000・`numOctaves="1000"` の feTurbulence | 18 秒（大きさは分からない） |
| `bomb-use-doubling-16` | use の倍々 16 段（2¹⁶ 個。usvg 0.48.1 の節の上限の内で受ける最大） | — |
| `bomb-use-doubling-17` | use の倍々 17 段（2¹⁷ 個。usvg が「nodes limit reached」で断る） | — |
| `bomb-pattern-nesting` | 8 × 8・objectBoundingBox の pattern の入れ子 16 段・1 段に参照 2 つ（2¹⁶ の複製。Kura の試験は 23 段で、Kura が木を作る前に断る） | — |
| `bomb-marker-dup` | 頂点 10 万の path の `marker-mid`（種 3） | — |
| `bomb-huge-tile-obb` | 16 × 12（viewBox 8 × 6）・objectBoundingBox の 3 × 2 の pattern で塗った rx・ry 46666 の楕円（M3。Kura の試験 `huge_pattern_tiles_are_refused` と同じ形。以下の `bomb-*` は `crates/sumie/tests/attacks_render.rs` と同じ形） | Kura が断る |
| `bomb-huge-tile-nested` | 同じ大きさ・40000² の userSpaceOnUse のタイルを入れ子にした 2 × 2 の pattern（同じ試験） | Kura が断る |
| `bomb-pattern-nesting-23` | `bomb-pattern-nesting` の 23 段（Kura の試験 `nested_pattern_clones_are_refused_before_usvg` と同じ形。2²³ の複製） | Kura が木を作る前に断る |
| `bomb-layer-16384` | 16384 × 16384・不透明度 .5 の群の中の 2e6 × 2e6 の rect（Kura の試験 `render_budget_refuses_resource_bombs` の `layer`） | Kura が断る |
| `bomb-far-ellipse` | 16 × 16・`rotate(11 4 3)` の下の ry 1.3e37 の楕円の線（同じ試験の `far`） | Kura が断る |
| `bomb-fine-hatch` | 256 × 256・太さ 0.01 の線 600 本の 8 × 8 の pattern を 2,000 の rect で使い、mask と不透明度 .8 を掛ける（同じ試験の `fine` からぼかしを除いたもの） | Kura が描く |
| `bomb-redraw-pattern-3000` | 64 × 64・3 次曲線 4,000 本の path の 64 × 64 の pattern を 3,000 回参照（Kura の試験 `redrawn_points_are_charged_per_reference`） | Kura が断る |
| `bomb-redraw-clip-3000` | 同じ曲線の clipPath を 3,000 回参照（同じ試験の文字の形を曲線に替えたもの） | Kura が断る（文字の形） |
| `bomb-redraw-mask-3000` | 同じ曲線の userSpaceOnUse の mask を 3,000 回参照（同上） | Kura が断る（文字の形） |
| `bomb-dashes-1` | 64 × 64・破線 0.0001 の対角線 1 本（同じ試験の破線） | Kura が描く |
| `bomb-dashes-1000` | 同じ線を 1,000 本 | Kura が断る |

文字の入力（M5 の単位 R の材料。m5-plan.md §4 の爆弾の表の全部の行と、計測の文）は、作り手を `sumie-testkit` の `text_bombs` に置く。同じ
作り手の小さい版を `crates/sumie/tests/attacks_text.rs` が公開の口で通し、書体の爆弾がそれぞれ狙いの頭打ちに当たるかを組版と輪郭の段だけでも照らす
（大きい版は `--ignored`）。**爆弾が「通った」ことは、まだ安全の根拠にしない**：文字を描くコードがない所で作ったので、
爆弾ごとに、狙いの上限か払いを 1 つだけ壊した写しで試験が落ちることを確かめる（単位 R の後半）。引数・見込み（文字を描く単位が入ったあと、既定の上限で）・見る所は
`index.jsonl` の `params`・`expect`・`look` に書く。書体の爆弾は、渡す書体を `local/heavy/fonts/<名前>/` に並べる（`index.jsonl` の
`fonts`。記録したダイジェスト（`DIGESTS`）は SVG と書体の全部から、`index.jsonl` の `blake3` は SVG だけから）ので、`bench-sumie local/heavy/<名前>.svg --fonts local/heavy/fonts/<名前>` で測る（`bench` は一覧の
`fonts` を自分で使い、SVG か書体が一覧と違う入力や古い作り手の入力は測らずに誤りにする。`bench-sumie` は、それらと、別のフォルダの書体を渡したときに、知らせてから測る）。記録として並べる resvg との比（重い入力で NFR-07 の約束にするのは `map-lines` だけ。ADR-252 (3)）は
`bench --root local/heavy --filter text-bench- --without mixed,aat --fonts tests/fonts/resvg` と、`bench-sumie` に同じファイルと同じ `--fonts` で取る
（総称と「指定がないときの書体」は、どちらも文字の関門の割り当て。`bench` の結果の `used` に、resvg が使った書体の名前を書く。`fonts_used` が 0 なら、字を描いていない）。`text-*` は試験の書体（`--fonts tests/fonts/resvg`）とシステムの書体（`--fonts system`）のどちらでも測れる。
**`text-bench-aat` だけは別に、`tests/fonts/aat` で測る**（`tests/fonts/resvg` で流すと、名指しの書体がないので Noto Serif で描き、誤りにもならない）。
`text-bench-mixed` は sumie だけの計測に使い、resvg との比には入れない（resvg は家の並びの
とおりには書体を引かず、システムの書体では Songti でなく Apple SD Gothic Neo などで描く）。`--small` の版は同じ名前なので別のフォルダに出し、`params` の頭に「小さい版」と書く。
resvg は、`font-cff-calls`・`font-ttc-count`・`font-ttc-truncated` の小さい版でも約 20 秒かかるか終わらず（`bench` の `--timeout` で切る）、`text-extreme-strokes` を試験の書体で描くと panic する：

| 名前 | 中身 | 見込み |
|---|---|---|
| `text-chunk-6000`・`text-labels-400`・`text-use-400`・`text-tspans-1000`、`text-use-wide-400` | Kura の試験 `text_layout_work_is_refused_before_usvg` の 4 つの形と、`text-use-400` の字の全部が図の中に入る形 | 描く |
| `text-redraw-pattern-3000`・`-clip-`・`-mask-` | 1,000 字の text を 3,000 回参照（Kura の試験 `redrawn_points_are_charged_per_reference` の形。300 万字。pattern の塗るタイルは 1 枚を共有する） | 描くか断る |
| `text-usual-labels-200`・`-rows-300`・`-english`・`-japanese`・`-looks`・`-map`・`-map-japanese`、`text-title-on-a-figure` | ふつうの量の文（`-looks` は見た目が 1 行ごとに替わる 300 行、`-map` は 1 枚ずつ角度の違う英文の札 2,000 枚、`-map-japanese` は和文の札 8,000 枚）と、100 万要素の図に題字 1 つ（図の高さは 700。1,000 では、文字がなくても描く段の見積もりの手間の上限で断る） | **必ず描く** |
| `text-use-doubling-size`・`-style`、`text-use-contexts-10000`・`-scales-10000`、`text-optical-sizes-10000`、`text-rotate-list-100000`、`text-marker-10000` | 覚えの鍵（書体・大きさ・計算した値・線形の変形）の数を増やすもの | 描くか断る |
| `text-families-100000`・`-inherited`、`text-settings-inherited`、`text-axes-inherited`、`text-missing-100000`、`text-length-glyphs-10000`、`text-spaces-1000000`、`text-extreme-strokes`・`-doubles`、`text-hair-strokes`、`text-fine-dashes` | 家の名前・機能と軸の札・見つからない字・横だけの倍率・空白・極端な線の太さと、f64 でもあふれる数・字ごとの線と破線 | 描くか断る |
| `text-marks-100000`・`-sorted-100000`・`-missing-100000`、`text-nested-rotate-1000`・`-rotate-outer-`・`-length-`・`-shift-`、`text-x-list-1000000`、`text-tref-10000`、`text-missing-45000`・`-3000`、`text-repeated-missing-10000`、`text-families-texts-300`・`text-settings-texts-1000`・`text-axes-texts-2000`、`text-spaces-100000`、`text-extreme-numbers`、`text-empty-tspans-100000`、`text-fe-image`、`text-filtered-tile` | 2 乗になりやすい並びと、極端な数、見積もりの漏れやすい入れ物 | 描く |
| `font-gsub-*`・`font-gpos-*`・`font-kern-wide`（単位 O の爆弾 14 と、つなぎの輪の `font-gpos-ring`、1 つの狙いだけを見る `font-gpos-cursive-chain`・`-cursive-few`・`-mark-chain-once`・`font-gsub-variations`）、`font-morx-*`・`font-kerx-stuck`・`font-kern-stuck`（単位 K の種 6 と、置き換えも何もせずに留まるだけの `font-morx-stuck-quiet`） | 組版の歩数・字形の伸び・当てはめの計画を使い切る書体と 6,000 字（`font-gsub-many-subtables` は 3,000 字。6,000 字では、頭打ちより先に見積もりの段の手間の上限を超える。`font-gsub-doubling-short`・`-plans-10000` は 1 字の text × 1 万、`-cluster-positions` は、全部の字が 1 つのまとまりになる 6,000 字 × 5） | 頭打ちで続けて描く（`far-pairs`・`one-cluster`・`kern-wide`・`morx-chains`・`cursive-few` は歩数の頭打ちに届かない。`kern` は副表 64 個までしか見ない。`-cluster-positions`・`-cursive-chain`・`-mark-chain-once` は描く。`-short`・`-plans-10000` は描くか断る） |
| `font-huge-glyphs`・`-256`・`-20`、`font-far-positions` | 1 em の 2,048 倍の字の、字の型に寄せない大きさ（1000）と寄せうる大きさ（256・20）、±2²² の境に掛かる位置と、32 ビットの整数が 1 周する位置 | 描くか断る |
| `font-cff-curves`・`-rolls`・`-curves-bold`、`font-var-regions`、`font-glyf-turned-each`・`-flags`、`font-gvar-heavy` | 命令・点・差分の数の頭打ちに近い字形と、その合成の太字と傾き、領域の多い可変の書体 | 描く（`font-var-regions` と `-turned-each` は描くか断る） |
| `font-glyf-self`・`-doubling`・`-points`、`font-cff-calls`、`font-gvar-tuples`、`font-loca-reversed`、`font-cff-fdselect` | 字形ごとの上限を超えるか、壊れている字形 | 輪郭を空にして警告 |
| `font-cmap12-count`・`font-cmap14-count`・`font-sbix-strikes`、`font-cmap13-all` | 数だけ大きい表と、全部の字を持つ正しい表 | 嘘の所を無いものとして描く（`cmap13-all` は描く） |
| `font-cmap12-ranges`、`font-name-records`・`-long`・`-same`・`-many`、`font-ttc-count`・`-truncated` | 索引の頭打ち（索引の歩数・字の範囲の数・名前の長さと数・1 つの TTC の書体の数）を超える書体と、書体の数の嘘 | その書体だけ飛ばす |
| `font-cmap4-overlap`・`font-same-family-4096`・`font-same-family-repeated`・`font-faces-4097` | 重なった区切り・同じ家の 4,096 書体（選ぶ組がどれも違うものと、10 通りのくり返し）・上限より 1 つ多い書体 | 描く・描くか断る・描く・集まりを断る |
| `text-bench-english`・`-japanese`・`-mixed`・`-large`・`-small`・`-variable`・`-aat` | ふつうの文の計測（1000 × 1000） | **必ず描く** |

**resvg 単体の計測**（M0。`sumie-tools bench`。Apple M4 Max・道具の release・数える確保器のもと・1 件ずつ子のプロセスで、
組み立てなどを止めた機械で測った。重い入力は 1 回、集まりは 3 回の最小。時間は木を作る分 ＋ 描く分、確保の山は 1 回目の
山。山は出力の画像（幅 × 高さ × 4 バイト。`s5` の 64 MB の大半・`map-lines` の 72 MB のうち 67 MB）を含む（sumie の
`peak_bytes` は出力のバッファを除くので、比べるときは引く）。フォントの集まりを作る分は数えない。ADR-57 (4)。生の結果は
`local/bench/`（`heavy-resvg.jsonl`：`bench --root local/heavy --repeat 1 --timeout 900`。M0 の一覧は図形の 14 件だけだった。いまの図形の 26 件だけを測るなら `--without text-,font-` を足す。`corpus-resvg.jsonl`：`bench --root
corpus --repeat 3 --timeout 30`。どちらも道具は 3c6233e。`real-resvg.jsonl`：`bench --root corpus --filter real/ --repeat 3
--timeout 30`。道具の bench は 3c6233e と同じ）。確保の山は allocation-counter が realloc を
「新しく確保 → 写す → 古いものを放す」として数えるので、伸ばす瞬間の新旧の和を数える。Vec を伸ばしながら使う resvg は、
`try_reserve_exact` で決めた量を確保する sumie より大きめに出る（比べるときは参考にする。ADR-60 (7)））：

| 入力 | 大きさ | 木を作る | 描く | 確保の山 | Kura の記録 |
|---|---|---|---|---|---|
| `map-lines` | 4096² | 62 ms | 445 ms | 72 MB | 4.5 秒（働き手を通した値。入力が違う） |
| `map-shapes` | 4096² | 77 ms | 364 ms | 98 MB | 形 0.24 秒 |
| `s1-rotated-thick-stroke` | 100² | 2.77 秒 | 20 ms | 1.40 GB | 2.6 秒 |
| `s2-many-stops` | 1000² | 24 ms | 33.5 秒 | 48 MB | 32 秒 |
| `s3-same-offset-stops` | 100² | 15.1 秒 | 0.1 ms | 158 MB | 形 14 秒 |
| `s4-fine-dashes-one` | 1000² | 0.1 ms | 9.4 秒 | 1.27 GB | 8.9 秒 |
| `s4-fine-dashes-37` | 1000² | 0.2 ms | 387 秒 | 2.27 GB | 310 秒 |
| `s5-rotated-pattern` | 4000² | 0.1 ms | 600 ms | 64 MB | 102 秒（入力が違う） |
| `s6-textpath-unseparated-transform` | 200 × 100 | 0.2 ms | 0.1 ms | 0.15 MB | — |
| `s7-turbulence-octaves` | 1000² | 0.1 ms | 17.1 秒 | 12 MB | 18 秒 |
| `bomb-use-doubling-16` | 200² | 286 ms | 32 ms | 196 MB | — |
| `bomb-use-doubling-17` | — | 断る（nodes limit reached） | — | — | — |
| `bomb-pattern-nesting` | 8² | 1.07 秒 | 0.02 ms | 111 MB | — |
| `bomb-marker-dup` | 1000² | 118 ms | 2.82 秒 | 97 MB | — |

照合の集まり（resvg の試験 1,739 件。描けた件のうち文字の印のある 422 件はシステムのフォント。分布の表の「文字」の群は
題に (UB) とある例を先に分けるので 408 件（描けない 1）で、数え方が違う）：描けたのは 1,736 件（読めない 3 件：大きさが
不正 2・UTF-8 でない 1）。1 件の時間は中央 0.13 ms・90% 0.77 ms・99% 3.2 ms・最大 850 ms（`filters/feMorphology/huge-radius`）・
合計 1.51 秒。確保の山は中央 184 KB・90% 605 KB・99% 1.08 MB・最大 12.2 MB（`filters/filter/huge-region`）。

重い入力の S1〜S4・S7 は Kura の記録と同じ程度の時間になり、Kura の性質を持つ入力だと確かめられた。地図風の線と S5 は Kura の
元の入力と違う（ADR-58 (2)。NFR-07 の約束は同じ入力の resvg 単体との比で見る）。

実例の SVG（1,241 件。ADR-59。倍率 1）：すべて描けた。1 件の時間は中央 0.05 ms・90% 1.2 ms・99% 3.8 ms・最大 11.3 ms・
合計 0.50 秒、確保の山は中央 18 KB・90% 1.3 MB・99% 5.4 MB・最大 6.0 MB。

**sumie の計測（M2。`sumie-tools bench-sumie <file> --repeat 3 --tile 256`。Apple M4 Max・道具の release・3 回の最小・2c8f32c
の木（係数は ADR-98 の仮の校正と ADR-103〜107 の足し分）。機械の load は 3〜6（ほかのセッションのファズ）で参考。時間はミリ秒、
ns／単位は時間 ÷ 見積もりの手間）**：

| 入力 | 読む | 木を作る | 計画 | 描く（全体） | 256 のタイルの合計 | 見積もりとの比 |
|---|---|---|---|---|---|---|
| `map-lines`（30 万区間） | 29.8 | 22.7 | 163.8 | 361.8 | 431.5 | 読む 1.14・木 0.40・計画 0.31・描く 0.26 ns／単位 |
| `map-shapes` | 209.7 | 113.8 | 127.0 | 450.8 | 427.5 | 読む 1.09・木 0.36・計画 1.35・描く 0.69 ns／単位 |
| `s1-rotated-thick-stroke` | 0.017 | 0.005 | 0.000 | 0.001 | 0.003 | 読む 1.46・木 0.41・計画 0.19・描く 0.24 ns／単位 |
| `s4-fine-dashes-one` | 0.017 | 0.006 | — | — | — | `Tree::estimate` が計画の見積もり 114 億単位で `plan_work`（2³²）を超えて断る（描く前） |
| `s4-fine-dashes-37` | 0.18 | 0.045 | — | — | — | 計画の見積もり 4,230 億単位で、`Tree::estimate` が断る |
| `bomb-use-doubling-16` | 0.059 | 76.4 | 25.6 | 9.6 | 9.6 | 木 0.53・計画 0.73・描く 0.15 ns／単位 |
| `bomb-use-doubling-17` | 0.062 | 155.0 | 57.2 | 21.3 | 21.3 | 木 0.54・計画 0.82・描く 0.16 ns／単位（usvg は断る） |

どれも時間 ≤ 見積もりの手間 × 2 ns（roadmap M2 の完了条件）。地図風の線の全体は 578 ms（読む・木・計画・描く。見積もりの
段を除く）で、resvg 単体（507 ms）と ADR-19 の目標を超える。0eb1503 の木では 356 ms だった（副走査線の重なりの求め直し・
線の外形の直しなどのあと。M7 の性能の計測と校正で詰める）。S4 の見積もりは円弧を分ける数の下限（ADR-107 (3)）で増えた。
M2 の集まり（1,445 件）の分布は ADR-98 (1)。

**sumie の計測（M3。`sumie-tools bench-sumie <file> --repeat 5 --tile 256`。Apple M4 Max・道具の release・5 回の最小・1e2ca3c
の木（係数は ADR-98 の仮の校正と M3 の足し分。細い線の破線の見積もりは ADR-191）。機械の load は 6〜8 で参考。時間はミリ秒、
ns／単位は時間 ÷ 見積もりの手間。「断る」は描く前の断り）**：

| 入力 | 読む | 木を作る | 計画 | 描く（全体） | 256 のタイルの合計 | 見積もりとの比・断り |
|---|---|---|---|---|---|---|
| `s2-many-stops` | 113.1 | 47.4 | 7.7 | 283.6 | 262.5 | 読む 0.89・木 0.36・計画 0.38・描く 0.17 ns／単位 |
| `s3-same-offset-stops` | 408.4 | 174.8 | 0.001 | 0.084 | 0.085 | 読む 0.84・木 0.44・計画 0.64・描く 0.17 ns／単位 |
| `s5-rotated-pattern` | 0.025 | 0.009 | 0.005 | 439.8 | 444.7 | 読む 1.38・木 0.32・計画 0.38・描く 0.76 ns／単位 |
| `map-lines` | 31.6 | 23.8 | 166.6 | 382.2 | 462.5 | 読む 1.21・木 0.28・計画 0.32・描く 0.27 ns／単位 |
| `map-shapes` | 216.5 | 131.9 | 134.0 | 478.0 | 470.8 | 読む 1.10・木 0.26・計画 1.42・描く 0.73 ns／単位 |
| `s1-rotated-thick-stroke` | 0.020 | 0.006 | 0.001 | 0.001 | 0.002 | 読む 1.62・木 0.31・計画 0.55・描く 0.21 ns／単位 |
| `s4-fine-dashes-one`・`-37` | 0.017・0.16 | 0.006・0.051 | — | — | — | `Tree::estimate` が計画の見積もり 114 億・4,230 億単位で断る（M2 と同じ） |
| `bomb-use-doubling-16` | 0.063 | 127.3 | 29.5 | 11.3 | 11.3 | 読む 1.04・木 0.74・計画 0.83・描く 0.17 ns／単位 |
| `bomb-use-doubling-17` | 0.065 | 254.4 | 58.4 | 22.2 | 22.3 | 読む 1.02・木 0.74・計画 0.82・描く 0.17 ns／単位 |
| `bomb-pattern-nesting` | 0.114 | 0.054 | 0.026 | 0.003 | 0.004 | 読む 0.96・木 0.00・計画 0.21・描く 0.36 ns／単位 |
| `bomb-pattern-nesting-23` | 0.151 | — | — | — | — | `estimate_build` が展開の数 4,194 万（上限 2²¹）で断る |
| `bomb-marker-dup` | 8.7 | 7.4 | 290.4 | 1037.7 | 1153.1 | 読む 1.39・木 0.23・計画 0.88・描く 0.50 ns／単位 |
| `bomb-huge-tile-obb` | 0.023 | 0.008 | 0.151 | 0.006 | 0.008 | 読む 1.62・木 0.32・計画 0.52・描く 0.11 ns／単位 |
| `bomb-huge-tile-nested` | 0.025 | 0.010 | 0.005 | 0.006 | 0.007 | 読む 1.39・木 0.32・計画 0.34・描く 0.46 ns／単位 |
| `bomb-layer-16384` | 0.016 | 0.005 | 0.001 | 498.5 | 586.3 | 読む 1.48・木 0.29・計画 0.98・描く 0.43 ns／単位 |
| `bomb-far-ellipse` | 0.017 | 0.006 | — | — | — | `Tree::estimate` が見積もりの段の手間（上限 2²⁸）で断る（見積もりの段 313 ms・1.17 ns／単位） |
| `bomb-fine-hatch` | 6.8 | 2.9 | 0.976 | 2.8 | 2.8 | 読む 0.84・木 0.001・計画 0.74・描く 0.23 ns／単位 |
| `bomb-redraw-pattern-3000` | 6.6 | 3.7 | 18.8 | 11.9 | 11.9 | 読む 0.90・木 0.003・計画 0.22・描く 0.41 ns／単位 |
| `bomb-redraw-clip-3000`・`-mask-3000` | 7.3・7.9 | 4.3・4.5 | — | — | — | `Tree::estimate` が見積もりの段の手間で断る（見積もりの段 145 ms・0.54 ns／単位） |
| `bomb-dashes-1` | 0.016 | 0.005 | 94.0 | 0.071 | 0.069 | 読む 1.58・木 0.35・計画 0.28・描く 0.002 ns／単位 |
| `bomb-dashes-1000` | 2.4 | 0.92 | — | — | — | `Tree::estimate` が計画の見積もり 3,420 億単位（上限 2³²）で断る |
| `hair-dash-1000` | 3.0 | 0.94 | 57.5 | 21.4 | 33.3 | 読む 0.83・木 0.25・計画 0.37・描く 0.56 ns／単位、見積もりの段 0.58 ms・1.49 ns／単位以下（ADR-192 の木） |

どれも時間 ≤ 見積もりの手間 × 2 ns（M3 の完了条件。S2・S3・S5 は上限の内で描く）。照合の集まり 2,980 件（描けた 2,003）を
`--repeat 15` で測ると、段の手間が 2 万単位以上のものの最大は読む 1.32・木 1.83・計画 1.44・描く 0.90 ns／単位（外れた 1 件の
読む 2.58・計画 1.89 は測り直すと 1.11・0.80）。木の段の最大は data: の画像の文書で、`bench-sumie` の木の段の時間が中で走る
見積もり（`estimate_build`・`Tree::estimate`。data: の URL を読み直す）を含み、その手間を割る数に入れないため（この表のとき。M5 の P2 からは、返す手間に中の見積もりの分も入る。中の見積もりを
引くと 1.73。ADR-191 (1)）。ゆるい所（0.1 ns／単位を下回る）は 2 つ：木の段の型紙（pattern・clipPath・mask）の中身を参照ごとに
数える所（`bomb-fine-hatch` などの木 0.001〜0.01。M7 に回す。ADR-191 (5)）と、1/64 画素より短い細い線の破線（`bomb-dashes-1`
の描く 0.002。丸めで長さ 0 になる部分を描く段の見積もりが数える。計画の見積もり 3.4 億単位が描く段の 4,500 万単位より大きく、
断るかを決めるのは計画の側）。細い線の破線は ADR-191 で詰めた（`bomb-dashes-1` の計画 0.100 → 0.28、`hair-dash-1000`（太さ 0.5・
破線 3 2 の線 1,000 本・見える部分 約 21 万）の計画 0.094 → 0.37・描く 0.077 → 0.56。前の値は ADR-191 (4)、後の値はこの表）。
破線の細い線の見積もりの段は、弦ごとのタイルの歩き（`hair_tile_cover`）の手間をタイルごとに 32 単位にした（前は 4 で、
1 万本の形で 2.2 ns／単位。ADR-192）。
`bomb-use-doubling-*` の木の段は M2 の 76・155 ms から 127・254 ms に増えた（M3 の型紙と効果の歩き。手間 × 2 ns の内。M7 の
性能の計測で見る）。

**M0 の照合の分布**（resvg 0.48.1（Kura の設定）と Chrome 157.0.8103.79（`--disable-gpu`）、Apple M4 Max。`sumie-tools compare`。
割合の分母は全画素、形の内側は平らな所、長い辺が 200 画素に満たない絵は整数倍で 200 画素以上にして比べる。ADR-56 (1)・
ADR-61）：

| 集まり・群 | 測れた件数（描けない） | 基準で通る | 割合の分布（中央・90%・95%・99%） | ほか |
|---|---|---|---|---|
| resvg の試験・図形と単色（8/255・2%・平らな所 2/255） | 640（resvg 2） | 595 | 0.03%・1.0%・3.3%・64% | 目標 0.5% で 478。もとの内側（α だけ）なら 575 |
| resvg の試験・フィルタ・グラデーション（16/255・1%） | 561（0） | 501 | 0.01%・1.6%・18.6%・64% | — |
| resvg の試験・文字（分布の外） | 407（resvg 1） | — | 4.6%・8.5%・10.2%・16.0% | 書体が両者で違う |
| resvg の試験・画像（分布の外） | 72（0） | — | 19.6%・64%・64%・64% | resvg は画像を読まない |
| resvg の試験・未定義の振る舞い（題に (UB)。分布の外） | 56（0） | — | 0.49%・31.6%・64%・64% | — |
| 実例・図形と単色 | 1,114（0） | 1,007 | 0.98%・2.0%・2.5%・3.4% | 目標 0.5% で 253。もとの内側なら 429。倍率 1 なら 283（もとの内側なら 60） |
| 実例・フィルタ・グラデーション | 127（0） | 108 | 0.63%・1.2%・1.5%・1.7% | 倍率 1 なら 9 |

実例の集まりごとに通る数：Bootstrap Icons 168/200・Tabler Icons 192/200・flag-icons 263/271・Fluent Emoji の Color 101/120・
Flat 146/150・Twemoji 245/300。resvg の試験は 1,691 件が倍率 1 のまま（拡大したのは 200 画素より小さい 45 件）。Chrome を
やり直して撮れたものは resvg の試験で 3 件・実例で 2 件、大きさが整数でないものは 0 件。回の結果は `local/compare/` に残す
（`resvg-tests`・`real` がこの表。倍率 1 は `resvg-tests-scale1`・`real-scale1`、ADR-61 を決めたときの 256 画素の回は
`real-256`・`resvg-tests-256`、GPU のラスタ化は `resvg-tests.gpu`。git の外）。

Chrome の描き方の違いの記録（倍率 1・もとの内側（α だけ）で、`resvg-tests-scale1`（ソフトウェアのラスタ化）と
`resvg-tests.gpu`（GPU のラスタ化。その回の report.jsonl を今の群分けで数え直した）を同じ 640・561 件で比べた）：図形と単色の
2%・内側 2/255 でソフトウェア 576 件・GPU 562 件、0.5% で 463 件・369 件、フィルタ・グラデーションの 1% で 500 件・502 件
（1,739 件のうち 1,706 件で 8/255 を超える画素の数が変わった）。ソフトウェアのラスタ化は、図形と単色では resvg に近く、
フィルタ・グラデーションではほぼ同じ。ADR-56 の理由の数（639 件で 575・462 など）は、Chrome のやり直しを入れる前の回
（035792c のときの §10。出力は残っていない）のもの。外れるものは、
resvg と Chrome の対応の違い（全面が違う 64% の山）と、縁の細かい違いが多い。Chrome は合否にしない（差の一覧に並べる。M0 の時点の扱い。M2 からの合否は Chrome を相手に数える：NFR-11・ADR-199）。

もとの表（下敷き）：

| 名前 | 中身 | 下敷き |
|---|---|---|
| 地図風の線 | 折れ線を合わせて 30 万区間（本数・1 本の区間の数・線の幅・継ぎ目・端・キャンバスの大きさを引数にする） | Kura の `svg_worker/mod.rs` の実測（働き手を通した値で 4.5 秒） |
| 地図風の形 | 短い path 4.5 万本・16 MiB | 同上（形 0.24 秒） |
| 遅い入力 S1〜S5・S7 | 回転の下の太い線・stop の多いグラデーション・同じ offset の stop・細かい破線の丸い端・回転した pattern・オクターブの多い feTurbulence | Kura の `docs/editing.md` §9.5 |
| 互換の例 S6 | 区切りのない数の transform（svgo の `translate(10-5)` など）を持つ path への、ふつうの textPath。かならず描く | Kura の `docs/editing.md` §9.5（Kura が断りすぎていた不具合） |
| 展開の爆弾 | use の倍々・objectBoundingBox の pattern の入れ子・marker の複製 | Kura の `svg.rs` の試験 |

---

## 11. Kura との境目

| Kura の今 | この描画器のあと（M7 で Kura に渡す案） |
|---|---|
| `codec/svg.rs` の前段の見積もり（DTD・深さ・CSS・参照・marker・数） | `estimate_parse`・`parse` の中の上限と `estimate_build` |
| `codec/svg_text.rs` の文字の手間の見積もり | 木を作る段の手間（組版の中で数える） |
| 形（`SvgCodec::shape`：usvg の木を作り `check_render` まで通す） | `parse` → `estimate_build` → `build` → `Tree::estimate`（§3.1） |
| `check_render`・`Plan::Render` | `Tree::estimate`・`Plan::estimate_region` |
| `SvgFonts`（fontdb の Database。名前の順に並べて登録） | `FontSet`（同じバイト列を `Arc` で共有。`FontKey` は Kura が作る。渡す順は D1 に入るので、Kura は今と同じく名前の順で渡す） |
| `svg_worker`（別のプロセス・2 秒・10 秒・AllocMeter） | 要らない（中止の印と手間の予算） |
| `reproducible() = false`・アンカー | Kura の `Decoder::reproducible(&self)` はデコーダごとの値で文書を受けないので、文書ごとに変えるには Kura の trait の変更（文書ごとの再現の印を返す）か、文字のある SVG を別の識別子に分けることが要る（M7 の `kura-integration.md` で案を出す）。そのうえで、文字のない SVG は真にできる。文字のある SVG は、フォントの集まり全体（`FontSet::faces` の鍵の並び）と、報告の使ったフォントで約束する（代わりのフォントは集まりの順に探すので、使っていない書体の増減でも値が変わりうる。Kura の側の判断） |
| 画素を描いてから `demultiply` | 同じ（Kura の側で凍結した式） |
| デコーダに範囲・倍率の口がない | `Plan::render_region`・倍率（Kura の側で口を足すかは Kura の判断。タイルで描くか全体で描くかは M7 で決める） |

**誤りの種類が変わる所**（Kura の `Unsupported` は次の段へ回る。ADR-24）：

| 入力 | Kura の今 | この描画器 |
|---|---|---|
| 描く前の資源の見積もりを超えるもの | `Unsupported` | `Limit` |
| 深さ 64 を超える入れ子・結合子が 32 を超えるセレクタ | `Unsupported` | 上限の内なら描く。超えれば `Limit` |
| 参照の輪 | `Unsupported` | 輪の参照を取り除いて描く（警告） |
| 絶対値が 10⁹ を超える数 | `Unsupported` | 描く（平坦化の点の数が上限を超えれば `Limit`。ADR-32） |
| UTF-8 でない符号化 | 読み取りの誤り | `Unsupported` |

SVG の次の段のデコーダ（macOS の ImageIO と見られる）が SVG を描けるかは確かめていない（要確認。M7 で Kura の側の段の並びを
確かめる）。描けないなら、`Unsupported` と `Limit` の違いの実害は小さい。
