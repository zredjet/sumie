# 要件

優先度：**M**＝v1 に必須／**S**＝v1 に入れたい（条件つき。各行に書く）／**C**＝v1 の外（余裕があれば）

決まったことの記録は `docs/decisions.md`（ADR-xx）。Kura の ADR は「Kura の ADR-xx」と書く。

---

## 1. 目的と前提

### 1.1 目的

静的な SVG を読んで RGBA8（乗算済み）の画素に描く Rust のライブラリ。Kura の編集のエンジン（`kura-engine`）が、
今の resvg 0.48.1 と、それを囲う次のものをやめられるようにする。

| Kura が今していること | この描画器で代わるもの |
|---|---|
| resvg（usvg・tiny-skia・harfrust・fontdb・roxmltree など 61 クレート）で読む | 依存が `libm` だけの自作の描画器 |
| OS の libm を使うので `reproducible()` を偽にし、読むたびにアンカーを残す | 決定性（D1。determinism.md）。文字のない SVG はアンカーが要らなくなる（Kura の `reproducible()` はデコーダごとの値なので、Kura の口の変更が要る。A-09）。文字のある SVG は、フォントの集まり全体（`FontSet::faces` の鍵の並び）と、報告の使ったフォントで約束する（代わりのフォントは集まりの順に探すので、使っていない書体の増減でも値が変わりうる） |
| 止められないので、別のプロセスで読み、形（大きさを読む）2 秒・値 10 秒で殺す（`svg_worker`。Kura の ADR-164） | 中止の印（決まった手間ごとに見る）と、手間の単位の予算 |
| 再帰であふれるので、生のバイト列で深さを数え、64 段で断る | 再帰しない実装（明示の積み上げ） |
| 約 3,000 行の見積もりを外から書く（DTD・use・marker の複製・CSS・文字の 2 乗・textPath の精度・破線・pattern） | 自分の実装に合わせた見積もりを、読む前・木を作る前・描く前に返す口 |

### 1.2 前提

- 利用者は Kura（Mac 用、Tauri 2 ＋ Rust）。ただしライブラリは Kura を知らない（Kura の型に依存しない）
- Rust の edition 2024・stable。OS に依存しない（Linux でも `cargo test` が通る）
- 本番の依存は `libm = "=0.2.16"`（`default-features = false`）だけ。ほかを足すときは理由を書いて承認を得る
- resvg・usvg・tiny-skia などのコードを写さない。W3C の SVG 1.1・SVG 2・CSS・OpenType・Apple の TrueType の仕様
  （AAT）・Unicode の仕様から書く。resvg は dev 依存の照合の相手として使う（`=0.48.1`。Kura と同じ）
- crates.io に公開しない（`publish = false`。ADR-11）。ライセンスは MIT OR Apache-2.0（ADR-12）。Unicode の表と試験の抜き出しは
  Unicode License v3 で、ライブラリを組み込んだものを配るときは `crates/sumie/src/unicode/LICENSE-UNICODE` の文を添える
- 「Kura が今 resvg で読めているもの」を v1 で落とさない（§3 NFR-10）

### 1.3 用語

| 用語 | 意味 |
|---|---|
| 読む（parse） | バイト列から文書（`Document`）を作る段。XML・CSS・参照の解決・大きさまで |
| 木を作る（build） | 文書から描く木（`Tree`）を作る段。use・marker の展開・塗りの解決・文字の組版と輪郭まで |
| 描く（render） | 木から画素を作る段 |
| 形 | Kura の言葉で、値を描かずに大きさと受け付けるかを読むこと（今の Kura は木を作り、描く前の資源の見積もりまで通す）。この描画器では `parse` → `estimate_build` → `build` → `Tree::estimate`（architecture.md §3.1）。大きさだけなら `parse` → `Document::pixel_size`（大きさを中身で決める文書は木が要る。ADR-58 (1)） |
| 文字・字形 | 文字は符号位置（Unicode の code point）、字形はフォントのグリフ |
| 手間 | 決めた数え方の仕事の量（§2.10）。時刻でなく手間で断る・中止を見る |
| 見積もり | 段に入る前に返す、その段の手間と確保の上限 |
| 上限（`Limits`） | 呼び手が渡す、断る基準（値は変えない） |
| 報告（`Report`） | 使ったフォント・見つからなかった文字・使った画像のデコーダ・読まなかった参照・警告 |
| フォントの集まり | 呼び手が渡すフォント（`FontSet`） |
| 照合の集まり | 見た目を resvg・Chrome と比べる試験の SVG（`tests/svg/`・`corpus/`） |
| ユーザー単位 | SVG の座標の単位。96 dpi で 1 ユーザー単位＝1 画素 |

---

## 2. 機能要件

### 2.1 入力（FR-IN）

| ID | 優先 | 要件 |
|---|---|---|
| FR-IN-01 | M | 入力は SVG のバイト列。UTF-8 だけを読む（先頭の BOM は飛ばす）。読めるかは XML の宣言の `encoding` に依らず、UTF-8 として正しいかで決める（ASCII だけの ISO-8859-1 の宣言のものなどは読む） |
| FR-IN-02 | M | UTF-8 として読めないときだけ、BOM と宣言を見て誤りの種類を分ける：UTF-16 の BOM があるもの・宣言が UTF-8 以外を名乗るものは `Unsupported`（Kura が次の段へ回せる。今の Kura は読み取りの誤り）、それ以外は `Invalid` |
| FR-IN-03 | M | svgz（gzip。先頭が `1f 8b`）は `Unsupported`（今の Kura と同じ。展開を自作するかは v1 の外） |
| FR-IN-04 | M | XML 1.0 の整形式でなければ `Invalid`（入力の位置つき）。閉じていない要素・属性の重複・不正な名前・不正な文字の参照など。roxmltree（resvg の中）が受けて描いているものを `Invalid` にしないかを、M1 で照合の集まりと Kura のファズのコーパスで照らし、受けるものは受ける（NFR-10）。細かい扱いは roxmltree 0.21.1 に合わせる（ADR-65） |
| FR-IN-05 | M | 名前空間：接頭辞は宣言で URI に解いて見る（接頭辞の文字では見ない）。描くのは SVG の名前空間の要素だけ。`href` と `xlink:href` の両方を読み、両方あれば `href` を使う |
| FR-IN-06 | M | 文字の参照（`&#…;`・`&#x…;`）と定義済みの 5 つの実体。値が u32 に入らないもの・文書の文字でないもの（`&#0;`・`&#xFFFE;` など）は `Invalid`、サロゲートと U+10FFFF を超える値は U+FFFD（roxmltree と同じ。ADR-65） |
| FR-IN-07 | M | DTD：内部のサブセットの一般の実体だけを、展開した量に上限を付けて扱う。パラメタ実体・外部の実体・マークアップか参照を含む実体は `Unsupported`（今の Kura と同じ）。外部の DTD の識別子（`SYSTEM`・`PUBLIC`）は読まずに無視する（Illustrator の DOCTYPE を読める）。ELEMENT・NOTATION の宣言は読み飛ばす。宣言の外の文字と知らない宣言は `Invalid`（ADR-65）。ATTLIST の既定の属性値は、要素が書いていない属性に当て、CDATA でない型の値は空白を揃える（XML 1.0 §3.3・§5.1。読めない ATTLIST の宣言は当てずに受ける。ADR-66 (7)・ADR-67 (7)） |
| FR-IN-08 | M | 外部の資源（ファイル・http・相対のパス・`@import`・`@font-face` の `src`）を読まない。外を指す参照（use・塗り・filter など）は描かずに（filter なら参照先がない url と同じく filter なしで要素を描く。ADR-198 (4)(g)）、報告の「読まなかった参照」に載せる。`<image>` は FR-IMG |
| FR-IN-09 | M | 外から来たバイト列を `&str` の位置で切らない。名前・値の走査はバイト列で行い、文字の節・属性の値は UTF-8 として確かめてから使う |

### 2.2 構造とスタイル（FR-ST）

| ID | 優先 | 要件 |
|---|---|---|
| FR-ST-01 | M | `svg`：外側の `width`・`height`・`viewBox`・`preserveAspectRatio`。入れ子の `svg` は `x`・`y`・`width`・`height`・`viewBox`・`preserveAspectRatio` と表示の領域での切り取り（計算した `overflow-x` が hidden・scroll・clip（UA の既定は hidden。overflow-y は見ない）なら、表示の領域の矩形を要素のユーザー座標系（viewBox の前）で反エイリアスの面積の被覆で切る。use の中の symbol・svg も同じ。中の混ぜ方は隔てない。要素自身に効く clip-path か mask があれば切らない（行き先が型紙にならない参照は効かないので切る。その中で効果を作る子孫は `NotYet`（Viewport。G））。まとめと overflow-x が食い違う書き方と inherit は `NotYet`（Viewport）。矩形があふれれば描かない。大きさが 0 以下なら、切るか正しくない viewBox があれば描かず、切らなければ viewBox の変形を使わずに描く（% の基準は viewBox の大きさ、なければ 0 以上にした width・height。切って自分の clip-path・mask があれば、それが効くときだけ切らない形と同じに描く）。use に書いて読めない width・height は 0（切らない形は `NotYet`（Viewport））。Chrome と同じ。ADR-166・ADR-167・ADR-169〜ADR-171） |
| FR-ST-02 | M | `g`・`defs`・`a`（`g` と同じに描く）・`title`・`desc`・`metadata`（描かない）。知らない要素は子ごと描かない（警告。SVG の名前空間で SVG 1.1・2 の要素の表にない要素と `foreignObject` を、読む段で要素ごとに 1 度。子は見ない。ほかの名前空間の要素は警告しない。ADR-113 (4)） |
| FR-ST-03 | M | `use`：要素・`symbol`・`svg` への参照、`x`・`y`（平行移動）、`symbol`・`svg` への `width`・`height`。参照先の中身は use の文脈で継承する。中身への `<style>` の規則は影の木の中で照らす（参照先は影の根の子：`:first-child`・`:only-child` に当たり、結合子は影の根を越えず、`:root` に当たらない。symbol は symbol のまま。`:lang()` の言語は use の側から受け継ぐ。影の木には a・circle・desc・ellipse・g・image・line・metadata・path・polygon・polyline・rect・svg・switch・symbol・text・textPath・title・tspan・use だけが残り、ほかの要素は部分木ごと消える：兄弟と子に数えず、`:empty` を変えず、描かず、switch も選ばない。Chrome と同じ。ADR-114 (8)）。輪は FR-CO-05。外の文書への参照は FR-IN-08 |
| FR-ST-04 | M | `symbol`：`viewBox`・`preserveAspectRatio`・`refX`・`refY`、SVG 2 の `x`・`y`・`width`・`height` |
| FR-ST-05 | M | `switch`：`systemLanguage`（呼び手が渡す言語の並びで照らす。言語の頭で照らし、`en-US` は `en` で通る。空は偽）・`requiredExtensions`（属性がなければ真、空と知らない拡張は偽）で、通る最初の子だけを描く。`requiredFeatures` は無視する（SVG 2 で廃止。Chrome と同じ。ADR-66 (6)）。選ぶのは SVG の名前空間の子の要素で、条件の属性を持つ要素（描く要素・入れ物など）は条件が通れば、持たない要素（title・desc・知らない要素など）はそのまま選んで何も描かない。ほかの名前空間の要素と `foreignObject` は選ばない（Chrome と同じ。foreignObject は ADR-78 (6)。ADR-103 (4)） |
| FR-ST-06 | M | `style` 要素（SVG の名前空間のもので、`type` がないか空か `text/css`。`media` 属性は `@media` と同じに照らす）と `style` 属性。CDATA の中も読む（ADR-66 (3)） |
| FR-ST-07 | M | CSS のセレクタ（ADR-66 (1)）：Selectors 3 の全部（型（大文字小文字を区別する）・`*`・`#id`・`.class`・属性（`[a]`・`=`・`~=`・`\|=`・`^=`・`$=`・`*=`。名前空間のない属性だけに当たる）・構造の擬似クラス（`:first-child`・`:last-child`・`:only-child`・`:nth-child()`・`:nth-last-child()`・`*-of-type`・`:root`・`:empty`）・`:not()`、結合子の子孫・`>`・`+`・`~`）と、Selectors 4 の `:is()`・`:where()`・`:not()`（複雑なセレクタの並び。ADR-73 (7)）・`:lang()`・属性の印 `i`・`s`、名前空間のセレクタ（`@namespace`）。`:link`・`:any-link` はどの要素にも当てない（SVG を画像として描く Chrome と同じ。ADR-116 (2)）。動く擬似クラスと擬似要素は当てない。`:has()`・`:nth-child(… of S)` は確かめて読むが当てず、それを含む選択子を捨てる（警告。ADR-73 (4)）。詳細度と出てきた順で決める。並びの中の壊れたセレクタは規則ごと捨てる（CSS の仕様のとおり）。CSS の escape を解く |
| FR-ST-08 | M | アットルール（ADR-66 (2)）：`@media` は照らす（`screen`・`all` は真、`print` などは偽。`prefers-color-scheme` は呼び手の設定で既定は light。大きさの条件は文書の大きさ（FR-OUT-01 で width・height・viewBox から決まるもの）で照らし、中身で大きさが決まる文書では偽）。`@supports` は読めるプロパティと値か・`selector()` で照らす（知っているプロパティの `var()` のある値と、カスタムプロパティは、書き方が正しければ真。sumie が形を確かめずに受ける値の宣言は分からないとし、分からない条件の規則の宣言が要素の値を決めれば `NotYet`（Supports）。ADR-106 (4)(b)）。`@layer` は層の順でカスケードする。`@namespace` を読む。`@import`（外を読まない）・`@font-face`・`@charset`・`@keyframes`・`@page`・知らないものは飛ばし（警告）、そのあとの規則は当てる。`<!--`・`-->` は飛ばす |
| FR-ST-09 | M | カスケードの順（弱い順。CSS Cascade のとおり。ADR-66 (3)）：プレゼンテーション属性 ＜ `style` 要素の規則（層・詳細度・順） ＜ `style` 属性 ＜ 規則の `!important`（層は逆の順） ＜ `style` 属性の `!important`。`use` の写しの中では層の順を見ず、詳細度と順だけで決める（Chrome と同じ。ADR-251 (20)）。プロパティの名前と `!important` は大文字小文字を区別しない。`<style>` は文書のどこにあってもすべての要素に当てる。プレゼンテーション属性の一覧は SVG 2 のもの（SVG 1.1 のものと、`transform-origin`・`paint-order`・`mask-type`・`vector-effect`、幾何の `x`・`y`・`width`・`height`・`r`・`rx`・`ry`・`cx`・`cy`・`d`）。幾何のプロパティは CSS でも読む（効くのは M2 から）。`mix-blend-mode` と `isolation` は CSS のプロパティとしてだけ読み、属性としては読まない（Chrome と同じ。`isolation` は ADR-119 (1)）。`marker` のまとめのプロパティを読む（ADR-66 (4)）。全体の言葉の `revert` は SVG の既定の規則（UA の規則：根でない要素の `transform-origin: 0 0`、入れ子の svg・symbol の `overflow: hidden`、`text` の `white-space-collapse: collapse` と `text-wrap-mode: nowrap`（ADR-251 (3)））に戻し、既定の規則のないプロパティは `unset` と同じ（提示の属性にも勝つ。Chrome と同じ。ADR-116 (1)） |
| FR-ST-10 | M | 継承・`inherit`・`currentColor`（`color` の継承）。em・ex は計算した `font-size` から。書いた `font-size` の計算値は 10,000 px で頭打ち（Chrome と同じ。子は頭打ちのあとの値を継ぐ。ADR-270 (7)） |
| FR-ST-11 | M | `transform` 属性（SVG 1.1 の書き方だけ：`matrix`・`translate`・`scale`・`rotate`・`skewX`・`skewY`、名前は大文字小文字を区別、単位のない数、区切りのない数 `10-5`・`.5.5` を正しく区切る、名前と `(` の間の空白を受ける。CSS Transforms 1 §7.2・Chrome と同じ。ADR-74）と `transform-origin` 属性。CSS の `transform` プロパティ（CSS Transforms の単位つきの関数。長さはどの単位も受ける。3 次元の関数は原点の移動まで含めた 4 × 4 を掛けて 2 次元に潰す。ADR-113 (1)・ADR-114 (8)）と `transform-box` も読む（ADR-66 (4)）。`transform-box` が view-box でない図形は参照の箱（fill-box・content-box は外接矩形、stroke-box・border-box は線の輪郭の外接矩形）で原点と割合を解く（Chrome と同じ。入れ物（g・a・switch・use・svg・symbol・text）は子孫の箱が要るので `NotYet`（TransformBox。G）。線のある non-scaling-stroke の stroke-box・border-box と、3 次元の関数を含む transform の並びの中の割合（`translate3d(10%, 0, 0)`・`rotateX(60deg) translate(10%)` など）を参照の箱で解く図形も `NotYet`（TransformBox。G）。ADR-166・ADR-167・ADR-168）。`transform-origin` の既定は UA の規則の `0 0` で、根の svg だけは表示の領域の 50% 50%（参照の箱は表示の領域の箱。Chrome と同じ。ADR-85 (1)） |
| FR-ST-12 | M | `display: none`・`visibility`（`hidden`・`collapse`。子の `visible` は描く）・`opacity` |
| FR-ST-13 | M | 同じ `id` が複数あれば、文書の順で最初の要素を指す（DOM・Chrome と同じ。ADR-66 (5)） |
| FR-ST-14 | 対象外 | `tref` は描かない（SVG 2 でなくなった。Chrome と同じ。ADR-227 (8)） |
| FR-ST-15 | M | 数：字句を自前で切り出し、`f64` に読む。有限でない数（`1e999` など）は壊れた値として、その属性・宣言を無視して警告する（CSS・SVG の誤りの扱い）。数の大きさの上限は持たない（ADR-32。安全は幾何の側で守る。architecture.md §6.1） |
| FR-ST-16 | M | CSS の M2 の扱い（ADR-102・ADR-103・ADR-104）：`content-visibility: hidden` の入れ物・use・根は中身を描かない。`all` は direction・unicode-bidi と長い名前に分けるまとめのほかの名前に同じ全体の言葉を置く。入れ子の svg・symbol・marker を切るかは計算した `overflow-x` だけで決める（`overlay` は auto、`revert` は UA の hidden。ADR-167 (1)・ADR-168 (1)）。Chrome の別名 `-webkit-opacity`・`-webkit-transform`・`-webkit-transform-origin`・`-webkit-mask-image`（ADR-136）・`-webkit-filter`（ADR-200 (1)）・`-webkit-font-feature-settings`・`-epub-text-transform`（ADR-251 (19)）を読む。CSS の `width`・`height` の大きさの言葉（`stretch`・`min-content` など）と関数（Chrome が auto にする形の `calc-size()`・`anchor-size()`。ADR-105 (4)(a)・ADR-106 (4)(a)）は auto と同じ。`offset` は Motion Path の文法で確かめ、道で動かしうるものは `NotYet`（CssTransform。ADR-106 (4)(d)）。CSS の箱のプロパティ（根の border・padding・margin・角の丸み・box-shadow・border-image・position・scrollbar-gutter、どの要素の outline、文字のある文書の `text-shadow`（ADR-251 (17)））は Chrome と同じ形だけを受け、初期の値と同じ絵にならなければ、描かずに警告する（`IgnoredProperty`。既知の差。resvg と今の Kura と同じ絵。ADR-113 (2)。警告は読む段で決め、use の中身の影の木だけで効くものも出す。描かれない要素のものも出す（安全側））。論理の大きさ（`inline-size`・`block-size` と `-webkit-logical-*`）は、入れ子の svg・use・symbol を除く要素で width・height と同じ組でカスケードして描く（子の `width: inherit`・`inline-size: inherit` も受け継ぐ。ADR-114 (8)）。縦書き（`writing-mode` の vertical-*・sideways-*・tb・tb-rl）の要素では組が入れ替わる（幅の組が width と block-size、高さの組が height と inline-size。ADR-251 (9)）。根の mask の url でない形と根の `-webkit-mask-box-image` は `NotYet`（Mask。M7。根でない要素の `-webkit-mask-box-image` は Chrome と同じく効かない）。入れ子の svg・use・symbol の大きさは属性だけで決まり、CSS に書いた `width`・`height`・論理の大きさは子の `inherit` だけが受ける（Chrome と同じ。ADR-251 (9)） |
| FR-ST-17 | M | カスタムプロパティと `var()`（M7。CSS の変数の仕様と Chrome の実測）：`style` 要素の規則・`style` 属性・プレゼンテーション属性・CSS のプロパティでない長さの属性（`line` の `x1`・グラデーションの `r`・pattern・mask・filter の領域・`fe*` の `x`・`y`・`width`・`height`・marker・`use`・symbol・入れ子の `svg`・`textLength`・文字の `x`・`y`・`dx`・`dy`（空白か `,` で分けた項ごと））・根の `width`・`height`（直に書いた値と同じに決める。FR-OUT-01）で展開する。プロパティでない属性のうち長さでないもの（`d`・`transform`・`points`・`viewBox`・文字の `rotate` など）の `var()` は展開しない。使うときに壊れた値（相手がない・輪・形が合わない・2²¹ 文字を超える）は、プロパティでは `unset`、長さの属性では 0（文字の位置の並びは、その項だけ 0。根の `width`・`height` は、書いていないのと同じ）。sumie が読まないだけの値（Chrome 159 は、そのプロパティの値として読む関数・単位・言葉）は、直に書いたときと同じく次に弱い宣言へ落として警告する。使うときに壊れた値の警告は、描く所で使った宣言ごとに 1 度だけ出す（描かない `defs`・`symbol` の中身は `use` で写したときだけ。CSS のプロパティでない長さの属性では出さない）。読まなかった参照も、同じ変数の値を指すものは 1 度だけ載せる。展開したあとの単位のない長さは、プレゼンテーション属性でも、CSS で単位の要るプロパティなら受けない（直に書けば受ける）。`style` 属性の `inline-size`・`block-size` は逆に、展開した値でだけ受ける。`var()` のあるプレゼンテーション属性の終わりの `!important` は効き、どの宣言にも勝つ。ただし、幾何の属性（`x`・`y`・`width`・`height`・`rx`・`ry`・`cx`・`cy`・`r`）と CSS のプロパティでない長さの属性では、壊れた値（どれも Chrome と同じ）。`use` の中身は `use` の場所の値、`use` の `width`・`height` は参照先の `svg`・`symbol` の要素の値、`href` で受け継ぐ属性は参照する側の値で展開する。写したバイトの合計は §2.10 の上限で断る。`@property` で登録した名前を `var()` で使う宣言が効けば `NotYet`（RegisteredProperty。登録の中身は確かめない。描かない所（`defs`・`symbol`・`display: none`）の要素で効くときも断る：安全側）、使わなければ飛ばして警告。`@container style()` は読まない |
| FR-ST-18 | M | 数学の関数（M7。CSS Values 4 §10 と、5 の `progress()`。Chrome の実測）：`calc()`・`-webkit-calc()`・`min()`・`max()`・`clamp()`（`none` も）・`round()`・`mod()`・`rem()`・三角と逆三角・`atan2()`・`pow()`・`sqrt()`・`hypot()`・`log()`・`exp()`・`abs()`・`sign()`・`progress()` と、定数 `e`・`pi`・`infinity`・`NaN`。sumie の読むすべての CSS のプロパティの長さ・割合・数・角度と、色の成分・破線・変形・基本の形・フィルタの関数、CSS のプロパティでない長さの属性（FR-ST-17 と同じ範囲）、`calc-size()` の式、`@media` の値で計算する。プロパティでない属性のうち長さでないもの（`offset`・`stdDeviation`・`viewBox`・`transform`・`pathLength`・`orient`）は受けない。入れ子はかっこも数えて 100 段まで、型の合わない式と書き方の壊れた式は壊れた値。答えの NaN は 0、長さの ±∞ は ±2²⁵ px、角度の ±∞ は 0。直に書けば壊れた値になる範囲の外の答えは、範囲の端に切る（文字の大きさは 0〜10,000）。`font-weight`・`@media` の整数は近い整数。割合の混ざった長さは、px と割合の組のまま受け継ぎ、使う要素の表示の領域で解く。組で書けない式（`min(10px, 5%)` など）は、書いた要素の基準で計算し、基準の違う要素で効けば `NotYet`（TransformBox）で断る。根の `width`・`height` は、割合だけの式なら割合、混ざれば px の部分だけ（割合と vw などは 0。Chrome も頁によって値が変わる）。色の成分・`stop-opacity`・`font-variation-settings`・`font-feature-settings` の中では、em などの要素に依る単位の計算を読まない（既知の差） |

### 2.3 図形（FR-SH）

| ID | 優先 | 要件 |
|---|---|---|
| FR-SH-01 | M | `path`：パスのデータの文法すべて（暗黙の命令の繰り返し・区切りのない数・弧の旗の詰め書き）。途中で壊れていれば、そこまでを描く（SVG の誤りの扱い）。弧は SVG 1.1 の付録 F の式で中心の形に直し、半径が足りなければ広げる |
| FR-SH-02 | M | `rect`（`rx`・`ry` の `auto` と半分への切り詰め）・`circle`・`ellipse`（SVG 2 の `auto`）・`line`・`polyline`・`polygon`（数が奇数なら最後を捨てる）。大きさが 0 か負なら描かない |
| FR-SH-03 | M | `pathLength`（破線と、textPath の `startOffset` の数に効く。`startOffset` の % は道の長さに対する割合で、`pathLength` に依らない。Chrome と同じ。resvg は読まない。ADR-91 (2)。non-scaling-stroke との組み合わせと `pathLength="0"`（破線は実線になる）は ADR-95。textPath での `pathLength="0"` は ADR-240 (3)） |
| FR-SH-04 | M | 長さの単位：数・px・in・cm・mm・Q・pt・pc・em・ex（em の半分）・ch（em の半分）・ic（1em）・cap（0.7em）・lh（`line-height` の計算した値）・rlh（根の要素の `line-height`）・rem・%（向きに応じた表示の領域の幅・高さ・対角の √2 で割ったもの）・vw・vh・vmin・vmax・vi・vb（長さを書いた要素の計算した `writing-mode` が横書きなら vi は vw、vb は vh。縦書きなら逆。ADR-251 (13)。`@media` と同じ文書の大きさから。中身で大きさが決まる文書では壊れた値）。ch・ic・cap は読む段にフォントがないので CSS Values 4 の代わりの値（ADR-74）。ex・lh・rlh も含めて、M5 でも書体の寸法では解かない（ADR-219 (10)）。単位の大文字小文字は区別しない（ADR-66 (4)）。CSS の宣言では、単位のない長さは SVG のプロパティ（x・y・r・rx・ry・cx・cy・stroke-width・stroke-dashoffset・baseline-shift・stroke-dasharray）だけが受ける（属性はどれも受ける。Chrome と同じ。ADR-74）。`style` 属性の中では font-size・letter-spacing・word-spacing・width・height も受ける（ADR-251 (2)）。`var()` は FR-ST-17、`calc()` などの数学の関数は FR-ST-18 |

### 2.4 塗りと線（FR-PT）

| ID | 優先 | 要件 |
|---|---|---|
| FR-PT-01 | M | 塗り：`none`・色・`url(#id)`（あとに代わりの色を付けられる）・`currentColor`・`context-fill`・`context-stroke`（marker の中と use の中身。SVG 2。use の中身は最も近い use の塗りと線。marker の中から使われる pattern・mask・clipPath・filter の中身と、marker と use の外には文脈の要素がなく、塗らない。Chrome と同じ。ADR-87 (4)・ADR-93 (2)） |
| FR-PT-02 | M | 色：SVG の 147 の名前・`#rgb`・`#rgba`・`#rrggbb`・`#rrggbbaa`・`rgb()`・`rgba()`・`hsl()`・`hsla()`・`transparent`。CSS Color 4 の `/` の α と `hwb()` も読む。システムの色は読まない。`lab()`・`oklch()` などは M1 では読まずに警告し、照らしてから決める（ADR-66 (4)） |
| FR-PT-03 | M | `fill-rule`・`fill-opacity`・`stroke-opacity`・`stroke-width`・`stroke-linecap`・`stroke-linejoin`（`miter`・`round`・`bevel`。SVG 2 の `miter-clip`・`arcs` は Chrome と同じく壊れた値。ADR-91 (1)）・`stroke-miterlimit`（負だけが壊れた値。1 未満は継ぎ目がいつも bevel。ADR-76）・`stroke-dasharray`（奇数個は 2 度並べる・% ・負や合計 0 は実線）・`stroke-dashoffset` |
| FR-PT-04 | M | `paint-order`・`vector-effect: non-scaling-stroke`・`shape-rendering`（`crispEdges` は反エイリアスなし。`optimizeSpeed` は resvg と同じ扱い。M2 で照らす） |
| FR-PT-04b | M | 描く座標系の太さが 1 画素以下の反エイリアスの線（256 px までの寄せる字の線を除く：FR-TX-08）は、外形を作らず、平坦化した区間を 1 本ずつ Skia の細い線と同じ塗り方で描く：区間を Chrome（GPU なし）のタイル（256 画素の正方形に縁 1 画素を付け、中身を 254 画素ごとに並べたもの。pattern の型紙は 1 枚）ごとに、タイルの描く矩形の原点を引いた座標で 1 画素広げた箱で切ってから 1/64 画素の整数（0 への切り捨て）にして原点を足し戻し、主軸の列ごとに、副軸の 2 画素へ位置の端数で分けた α をそのタイルの中身にだけ置き、src-over で重ねる（継ぎ目と重なりは 2 度塗る。Chrome・resvg の細い線と同じ。ADR-183・ADR-186 (1)(4)・ADR-187 (2)。太さは Skia と同じく変形した太さを max ＋ min/2 で測る：ADR-106 (1)(a)。α は線の色の 8 ビットの α × ⌊太さ × 256⌋ ÷ 256）。列の副軸の位置は Chrome と同じ 16.16 の傾きと最初の列の丸めで求め（ADR-185 (3)）、単色の画素は Chrome の値から求めた 256 分の 1 の形で重ねる（不透明で黒でない色は被覆で寄せ、黒と半透明の色は src-over。ADR-185 (4)。Chrome がタイルの境で切る区間の不透明の色は既知の差：ADR-187 (5)(b)。Chrome が clip の矩形でも区間を切ること、端の延びと曲線の点をタイルの中の座標で丸めることも既知の差：ADR-188 (4)。ユーザー単位の座標が大きい文書の破線の端と弧の点も既知の差：ADR-189 (2)）。点は、写した点が 2¹³ の内で、点と変形の成分を f32 にして f32 で写した点が f64 で写した点から 1/4 画素の内なら f32 の点を使う（ADR-186 (2)・ADR-188 (1)）。曲線は Chrome と同じ数に分け（素直でない 3 次曲線は曲がりの極で割ってから。素直かは f32 の内積で決める。弧は 120° までの部分ごとの conic を割って 2 次曲線として分ける）、点は f32 の係数の式で求める（ADR-183 (4)・ADR-184 (2)・ADR-185 (1)・ADR-186 (2)）。開いた部分パスと点がみな同じ閉じた部分パスは、最初と最後の区間の端を平坦化の前に、区間の点のうち端の点と違う最初（終わりは最後）の点からの向き（なければ始めは +x、終わりは −x）へ、太さによらず round なら π/8 画素、square なら 1/2 画素だけ延ばす（butt は延ばさず、長さ 0 の区間は描かない。ADR-184 (1)）。ほかの閉じた部分パスも、最初か最後の描く区間が長さ 0 ならその端を付ける（ADR-185 (2)）。破線は要素の座標系の長さで区切り（ADR-107 (2)。区間の途中の部分の両端は、延ばす前に f32 に丸める。ADR-186 (3)）、閉じた部分パスで隙間があれば最後の部分を最初の部分へつなぎ、全体が線なら開いた線として両端に端を付ける（ADR-184 (3)）。角でちょうど始まる部分（部分パスの頭からの長さが f32 で角と同じ境を含む）は、始めの点を延ばさずに角から +x へ端の長さの区間を足す（Chrome は前の区間の長さ 0 の切れ端から始める。ADR-185 (5)）。継ぎ目は作らない（角の丸みのない rect で miter・miterlimit ≥ √2・破線なし・軸にそった変形のものは、Chrome の枠の描き方と同じく本当の太さの外形で描き、書いた miter で継ぐ。ADR-103 (3)） |
| FR-PT-04c | M | 曲がりの半径より太い線は、曲線の縁を曲線のまま写したものとして描く（円の中に半径「太さの半分 − 半径」の穴が残る。多角形の頂点は頂点を通す。resvg・Chrome と同じ。ADR-99 (2)） |
| FR-PT-05 | M | `linearGradient`・`radialGradient`：`gradientUnits`・`gradientTransform`・`spreadMethod`（pad・reflect・repeat）・`href` の鎖での属性と stop の受け継ぎ（輪は FR-CO-05）・焦点（`fx`・`fy`・SVG 2 の `fr`）・stop の offset の切り詰めと単調化・`stop-color`・`stop-opacity`。stop が 1 つでもグラデーションとして描き（放射の円錐の外は塗らない。ディザも掛ける。ADR-144）、0 なら塗らない。stop が多くても・同じ offset が多くても、画素ごとの仕事は stop の数に比例しない（Kura の S2・S3）。補間は乗算しない色（`color-interpolation="linearRGB"` なら linearRGB）、Chrome と同じ 8 × 8 の順序ディザ、退化した形と塗らない場合は ADR-114 (1)(2)。使える置き場所・% と em の基準（鎖の頭の文脈）・CSS の `transform`・href の鎖の受け継ぎ（壊れた値も書いたもの）・退化の閾値・塗らない場合の判定の順（逆にできない変形と空の箱（f32 で見る）の代わりの色が stop 0 より先）・transform-box の原点は Chrome と同じ（ADR-142〜ADR-145）。href の鎖の輪・文脈の塗り（`context-fill`・`context-stroke`）のグラデーション・linearRGB の mask の中身のグラデーション・2 段の stop の inherit（使う塗りだけ）は `NotYet`（Gradient。G）、決まらない変形（解けない原点・`transform` の長さ・あふれ。ADR-146 (2)）は `NotYet`（TransformBox。G） |
| FR-PT-06 | M | `pattern`：`patternUnits`・`patternContentUnits`・`patternTransform`・`viewBox`・`preserveAspectRatio`・`x`・`y`・`width`・`height`・`href` の鎖での受け継ぎ・入れ子の pattern。タイルは描く座標系の格子（辺の切り上げ。面積が 2048² を超えれば縦横を同じ比で縮めてから切り上げる。Chrome と同じ丸めの f32 で：倍率の積は因子を f32 にして項ごとに求める。ADR-152・ADR-153）で描き、実数の重みの双線形で写す（Chrome と同じ。ADR-114 (3)）。使える置き場所・href の鎖の受け継ぎ（壊れた値も書いたもの。壊れた viewBox は書いていない）・長さの基準（鎖の頭）・代わりの色の場合は Chrome と同じ（ADR-148・ADR-149・ADR-150）。タイルは共有し、画素は窓に抑える（sumie の決め。値は窓に依らない）。href の鎖の輪・中身から自分を参照する pattern・文脈の塗りの pattern・中身（中の mask の写しも）の非スケーリングの線は `NotYet`（Pattern。G。描く木から使われる中身だけ：上書きされた鎖の元・代わりの色になる pattern の中身では断らない。中身のまだ描かない形も同じ。ADR-150・ADR-151）、transform-box が view-box でない pattern の箱に依る変形は `NotYet`（TransformBox。G） |
| FR-PT-07 | M | `marker`：`marker-start`・`marker-mid`・`marker-end` と CSS の `marker`、`orient`（角度・`auto`・`auto-start-reverse`）・`markerUnits`・`refX`・`refY`・`viewBox`・`preserveAspectRatio`・`markerWidth`・`markerHeight`・切り取り。付ける図形は SVG 2・resvg と同じ図形のすべて（`path`・`line`・`polyline`・`polygon`・`rect`・`circle`・`ellipse`。Chrome は前の 4 つだけ。ADR-87 (3)）。marker の中の marker（入れ子の marker）も描く（Chrome・resvg と同じ。輪は参照の段が輪の中の文書の順に後ろ向きの参照を切る：Chrome は深さ優先の歩きの後ろ辺だけを切るので、定義を後に書く・輪を逆の順に書く形と use を通した輪で段の数が違う：既知の差。G。型紙の中の non-scaling-stroke の付けた要素の strokeWidth の marker は `NotYet`。ADR-161・ADR-164。ADR-156 の「描かない」は改め）。頂点と向き（命令の頂点・閉じた部分パスの二等分・z のあとの暗黙の頭・長さ 0 の区間）・置き場所・marker の要素の opacity と clip-path・箱の切り取り（画素の中心）・付けた要素の不透明度の群・paint-order・文脈の塗り（付けた要素の色だけ）・visibility は Chrome と同じ（ADR-114 (7)(8)・ADR-156〜ADR-165。markerWidth・markerHeight が 0 以下でも overflow が visible・auto なら描く。箱で切るかは計算した overflow-x で決める。ADR-167 (1)）。文脈の塗りのグラデーション・pattern と marker の中身の非スケーリングの線は `NotYet`（G） |

### 2.5 合成（FR-CO）

| ID | 優先 | 要件 |
|---|---|---|
| FR-CO-01 | M | グループの `opacity`（層に描いてから掛ける） |
| FR-CO-02 | M | `clipPath`：`clipPathUnits`・`clip-rule`・clipPath と子の `transform`・clipPath への `clip-path`・中の `use`・`text`。中の塗り・線・不透明度は見ない。子の和は、描く子の要素（visibility が visible の図形と、参照先が visible の図形の use。形が空でも数える）が 42 以下で、none でない clip-path を持つ描く子（use は use か参照先）がなく、clipPath 自身の clip-path が none か引けた和の型の clipPath なら 1 つの形（shape-rendering を見ない）、ほかは子ごとの被覆を重ねる（Chrome と同じ。ADR-114 (6)・ADR-124 (6)・ADR-125 (1)(2)）。層の要らない群の和の型の clip は描くたびに掛ける（ADR-131）。none でない clip-path・mask の要素は参照が引けなくても隔てる（ADR-125 (4)）。変形が逆にできない子も 42 の境に数え、display: contents の use は使わない。display: none の g の中の clipPath・mask も使う。根の svg の clip-path・mask は根の CSS の箱の座標系と箱（ADR-126）。型紙にする clipPath・mask と、そこへの道は SVG の子を置く入れ物（svg・g・a・switch・defs・symbol・marker・mask・clipPath・pattern）の子だけ（ADR-127 (2)）。CSS の基本の形（clip-path の `circle()`・`ellipse()`・`inset()`・`rect()`・`xywh()`・`polygon()`・`path()` と参照の箱。中の数学の関数も計算する。`polygon()` の `round`・`shape()` はまだ。ADR-130）|
| FR-CO-03 | M | `mask`：`maskUnits`・`maskContentUnits`・`x`・`y`・`width`・`height`・`mask-type`（`luminance`・`alpha`。SVG 2）・`color-interpolation`（linearRGB：中身の要素ごとの計算した値で、色を 8 ビットの linearRGB に直して描く。ADR-125 (6)）。`<mask>` 要素の `mask` 属性は使わない（Chrome と同じ。ADR-114 (4)）。輝度は Rec.709 の重み、領域の縁は画素の中心で切る（ADR-114 (7)(8)）。参照する側は `mask`（属性も。属性は単位のない数も受ける）・`-webkit-mask` のまとめと `mask-image`（`-webkit-mask-image` は別名）・`mask-mode` を Chrome と同じ文法で読み、カスケードでまとめを `mask-image` と `mask-mode` に分ける。層 1 つの url（mask の要素）を描き、`mask-mode` の alpha・luminance は `mask-type` に勝つ（match-source は `mask-type`）。層 1 つなら位置・大きさ・繰り返し・箱・合成は効かない。層 2 つ以上・画像の関数（グラデーションなど）・`data:` の画像・位置と大きさの数学の関数は `NotYet`（Mask。M7。ADR-136・ADR-137） |
| FR-CO-04 | M | `mix-blend-mode`（16 種）・`isolation` |
| FR-CO-05 | M | 参照の輪（clip・mask・pattern・filter・marker・use・祖先から受け継いだ塗りで自分を描き直す pattern）は、保守的に作った参照の辺（architecture.md §4.3）の上で明示の積み上げで見つけ、resvg と同じ扱いにする（usvg は輪になる参照を取り除いて残りを描く。M1 で照らして決め、警告を出す）。保守的な辺で取り除いた参照のうち use の文脈では輪でないものは、M2 が先を 1 段だけ描き直す（ADR-78 (8)・ADR-86 (1)）。グラデーションの href の輪は取り除いて描かず、まだ描かない（`NotYet`（Gradient）。Chrome はたどり始めた所から戻るまでを使う。ADR-142 (5)） |
| FR-CO-06 | M | 今の Kura は輪を前段で `Unsupported` にしているが、この描画器は受ける側に倒す（ADR-24） |
| FR-CO-07 | M | 参照先がない・種類が違う参照は、仕様の誤りの扱い（塗りなら代わりの色、clip・mask なら効果なしで描く（隔てだけを残す。ADR-125 (4)）、filter なら filter なしで要素を描く（Chrome・Filter Effects 1。resvg は要素を描かない。ADR-198 (4)(g)）） |

### 2.6 フィルタ（FR-FI）

| ID | 優先 | 要件 |
|---|---|---|
| FR-FI-01 | M | プリミティブ：feGaussianBlur・feOffset・feFlood・feBlend・feComposite・feMerge・feColorMatrix・feComponentTransfer・feMorphology・feConvolveMatrix・feTurbulence・feDisplacementMap・feTile・feImage（要素への参照と data: の画像。ADR-197 (1)・ADR-198 (4)(i)・ADR-209）・feDropShadow・feDiffuseLighting・feSpecularLighting（feDistantLight・fePointLight・feSpotLight、`lighting-color`） |
| FR-FI-02 | M | filter の領域（`filterUnits`・既定の −10%・120%）・`primitiveUnits`・プリミティブの部分領域・`in`・`in2`・`result`（SourceGraphic・SourceAlpha は組み込みの入力。ほかの名前は前で最も近い同じ名前の `result` を引き、なければ既定の入力（前のプリミティブの結果。初めなら SourceGraphic）：BackgroundImage・BackgroundAlpha・FillPaint・StrokePaint も同じ名前の `result` があればそれを引く。ADR-201 (4)）。領域と部分領域は外へ丸め（整数から .001 画素までのはみ出しは、その整数とみる。ユーザー単位で領域と交わらない部分領域は、feTile と汚れた地図の feDisplacementMap のほかは何も出さない。ADR-245）、既定の部分領域は入力の部分領域の和（feTile・入力のないもの・標準の入力を読むものは filter の領域）。部分領域の読めない x・y・width・height は、書いた 0・0・100%・100% とみる（書いていない属性とは違う。FR-ST-15 のあふれる数も）。外接矩形の幅か高さが 0 の要素でも、primitiveUnits の objectBoundingBox は箱の位置と 0 でない側の大きさを使う（ADR-248 (2)）。Chrome と同じ。resvg は BackgroundImage などを SourceGraphic にし、既定の部分領域を filter の領域にする。ADR-198 (4)(b)(h)）。プリミティブの属性の文法（数・数 1〜2 個・整数・整数 1〜2 個・数の並び・`in`・`result`・言葉・真偽）は Chrome と同じ（ADR-200 (5)） |
| FR-FI-03 | M | `color-interpolation-filters`（既定 linearRGB・sRGB・auto（sRGB と同じ）。受け継ぐ。変換の形は Chrome と同じ。ADR-198 (1)）。`flood-color`（初期の値は黒）・`lighting-color`（白）の currentColor は計算した値でも currentColor のまま受け継ぎ、使う要素の color で解く。`flood-opacity` は 0〜1 に切る（3 つとも受け継がない。Chrome と同じ。ADR-200 (3)） |
| FR-FI-04 | M | `filter` の並び（複数の filter）と CSS の filter 関数（`blur()`・`drop-shadow()`・`grayscale()`・`sepia()`・`saturate()`・`hue-rotate()`・`invert()`・`opacity()`・`brightness()`・`contrast()`）。式は Chrome と同じ（sRGB の中の SVG の同じ式。`drop-shadow()` の 3 つ目の長さは σ）。関数だけの filter の領域は限りがない。並びは Chrome と同じく 1 つの連鎖として求める（中間の結果を 8 ビットに置かず、回転・斜めの下の局所の面も並びで 1 つ。続く url の filter の領域・既定の部分領域は自分の型紙のもの、SourceGraphic は前の結果、SourceAlpha は前の結果の α。url の filter のあとの関数の色の空間は、いちばん近い前の効いた url の filter の結果の空間。前に効いた url の filter がなく、次の url の filter の頭に畳めない関数の続き（blur()・drop-shadow() を含むものと、SourceAlpha を読む url の filter の前の opacity() を含むもの）だけは自分の層。ADR-207 (8)(17)・ADR-210）。url と関数の並びの中の参照先がない url・filter でない要素を指す url・プリミティブのない filter は飛ばして残りを効かせ、残りがなければ filter なし。並びに 2 つ以上あるときは、領域が空か解けない url の filter も、書かなかったのと同じに飛ばす（前後の関数は 1 つの続きになる。url 1 つだけなら要素を描かない。入れ子の svg・symbol の表示の領域は、生きた url の filter か `blur()`・`drop-shadow()` があれば切らず、色だけを変える関数と飛ばす url の filter だけなら切る。ADR-201 (6)・ADR-210 (3)）。none でない値は、何も残らなくても中身を隔てる（clipPath の中身と display: contents の要素では使わず隔てない。ADR-198 (4)(b)(j)・ADR-201 (5)(6)）。値の文法は Chrome と同じ（`none` か url と関数の並び。`,` の区切りは壊れた値。関数の引数の文法と頭打ち。`-webkit-filter` は `filter` の別名。壊れた宣言は捨てて前の宣言を勝たせる。ADR-200 (1)(2)） |
| FR-FI-05 | M | 壊れた filter（参照先がない・不正なプリミティブ）の扱いは Chrome と同じにする（url だけの filter で参照先がないときは filter なしで描く、プリミティブのない filter は透明、壊れた属性はプリミティブごとの扱い。様式を持たない feFlood・feDropShadow・照明は飛ばす。ADR-198 (4)(g)・ADR-201 (3)）。ぼかしの σ（532。Chrome とは ±1）・morphology の半径（256）・turbulence のオクターブ（9）は局所の面の画素などで頭打ちにし（半径とオクターブは Chrome と同じ）、核の面積（order の積）が 256 を超える feConvolveMatrix は透明にする。局所の面の拡大の積は行列式の絶対値の 4 倍までに縮める（ADR-198 (2)(4)(a)(c)〜(e)） |
| FR-FI-06 | M | feTurbulence は仕様の擬似乱数と雑音の式を使い（写すのは仕様の文書の式で、resvg のコードではない）、数の丸めと計算の順は Chrome に合わせる（f32 で求め、長さ 1 にした勾配は 16 ビットに量子化する。長さ 0 の勾配は 0 で割らずに (0, 0) を量子化する。stitchTiles のつなぎ目は比べてから格子の番号を畳む。baseFrequency は片方でも負なら両方 0。ADR-198 (4)(c)・ADR-216）。オクターブは 9 で頭打ちにし、手間は見積もりで抑える（Kura の S7） |

### 2.7 文字（FR-TX）

| ID | 優先 | 要件 |
|---|---|---|
| FR-TX-01 | M | `text`・`tspan`・`textPath`（`href`・`startOffset`・`side`・SVG 2 の `path` 属性）。`path` 属性が読めれば `href` より優先する。参照先は `path` 要素だけで、ほかの図形なら描かず警告する。あとに続く字は道の終わりから始める（どれも Chrome と同じ。ADR-240 (4)・ADR-244）。textPath の弧長の精度は倍率に依らない量で決め（木を作る段は倍率を知らない。ADR-43）、1 つの区間を分ける数に頭打ちを置く（ADR-240 (3)）。`tref` は描かない（ADR-227 (8)） |
| FR-TX-02 | M | `x`・`y`・`dx`・`dy`・`rotate` の並び（SVG 2 の addressable character ごと。符号位置ごとで、畳んだ空白は数えない。前の字に付く字（Grapheme_Extend。結合の記号・異体字の指定・半角の濁点と半濁点・U+200C など。文の頭に残った字を除く）には位置を付けず、`x`・`y` が途中にある合字はほどく。Chrome と同じ。ADR-219 (13)(d)・ADR-223 (7)・ADR-249 (21)）・text の塊（chunk）ごとの `text-anchor` |
| FR-TX-03 | M | `font-family`・`font-size`・`font-weight`・`font-style`・`font-stretch`・`font` の一括の書き方・`font-variant`（合字・数字・小型の大文字・東アジア・上付きと下付き。小型の大文字を書体が持たなければ合成する：FR-TX-17）・`font-kerning`・`font-feature-settings`・`font-size-adjust`・`font-synthesis`（後ろの 4 つは CSS だけで読む。ADR-223 (9)）。`font-size` の言葉は、既定の文字の大きさが 9〜16 の整数なら Chrome と同じ表、ほかは CSS Fonts 4 の倍率（ADR-251 (18)） |
| FR-TX-04 | M | `letter-spacing`・`word-spacing`・`textLength`・`lengthAdjust`（`spacing`・`spacingAndGlyphs`）。`letter-spacing` が 0 でなければ合字をやめる。% は文字の大きさに対する割合（ADR-223 (8)）。CSS の `text-transform`（`uppercase`・`lowercase`・`capitalize`・`math-auto`。属性では読まない。ADR-251 (1)）。`textLength` は SVG 2 の手順で、0 と負は無視する（ADR-227 (2)） |
| FR-TX-05 | M | `text-decoration`（下線・上線・取り消し線。線の形は実線・二重・点・破線・波）（M6）。Chrome と同じに描く：太さは文字の大きさ ÷ 10（`text-decoration-thickness` の `from-font`・長さ・% も読む）、下線と上線は字の輪郭に当たる所を途切れさせ、塗りと線（stroke）は、その字に届く装飾のうちいちばん内側の、装飾を書いた要素のもの。`text-decoration-color`・`text-decoration-skip-ink`・`text-underline-offset`・`text-underline-position` は読まない（ADR-241） |
| FR-TX-06 | M | `dominant-baseline`・`alignment-baseline`・`baseline-shift`（M6。値は Chrome と同じ：ADR-242） |
| FR-TX-07 | M | 空白の扱い：`xml:space` と CSS の `white-space`・`white-space-collapse`（両方あれば CSS）。続く空白は tspan の境をまたいで数え、改行とタブは空白 1 つ（Chrome と同じ。ADR-219 (13)(d)・ADR-223 (6)）。根・`g`・`a` に書いた `xml:space`・`white-space` は `text` に届かない（Chrome と同じ。ADR-251 (3)） |
| FR-TX-08 | M | 文字の塗りと線は他の図形と同じ（グラデーションの外接矩形は text 全体）。`paint-order` も効く。寄せる字の線は、細くても本当の太さの外形を塗る（FR-PT-04b の描き方にしない。ADR-270 (3)）。寄せない大きな字の線は図形と同じ。`fill-rule`（字形はいつも非ゼロ）と `shape-rendering` は効かない（Chrome と同じ）。字形の位置の寄せ（軸に沿った字形は横 1/4 画素・縦は整数、回した字形は縦横 1/4 画素、描く大きさが 256 px〔合成の斜体は、傾けた長さで測るので 248.35 px〕を超える字形は寄せない。境は ADR-228 (1)〜(3)）と、寄せる字形の曲線の粗さ（弦からのずれが縦横それぞれ 0.2 画素以下。線と合成の太字の、広げた曲線は別の割り方：architecture.md §6.1）は macOS の Chrome と同じにする。Chrome の字形の太らせと、描く大きさ（変形と倍率のあと）が整数で 18 px 以下のときの高さの合わせは、真似ない（高さの合わせは、M5 の照らしで単純な規則が見つからなかった。ADR-228 (5)）。ADR-219 (8)(9)。文字の外接矩形は、送りの箱と字の形の和（ADR-227 (3)）で、装飾の線は入れない（ADR-241）。半透明の塗りと線は 1 字ずつ重ねる（ADR-227 (4)）。tspan と文字の中の `a` の `opacity`・`filter`・`mask`・`clip-path`・`mix-blend-mode` も効く（ADR-227 (8)） |
| FR-TX-09 | M | 和文の横書き（かな・漢字・全角の約物。異体字セレクタ（cmap の形式 14）を含む）（M5）。約物の並びを既定で詰める（`text-spacing-trim: space-all` で止め、`trim-start` で文の頭の開き括弧も詰める。ADR-223 (9)・ADR-226）。言語（`lang`・`xml:lang`）の指定がない文は、書体の言語の札は既定（`dflt`）、約物の詰め方は日本語とみる。動かす機械の言語の設定は読まない（Chrome は OS の言語で決めるので、日本語でない機械の Chrome とは約物の形が違いうる。既知の差。ADR-249 (16)） |
| FR-TX-10 | M | ラテン文字・ギリシャ文字・キリル文字（M5）：OpenType の書体ではカーニング（GPOS のペアと OpenType の `kern`）・合字（GSUB の `liga`・`clig`）・文脈の置き換え（`calt`・`ccmp`・`locl`。`locl` は `lang`・`xml:lang` の言語で切り替える：ADR-223 (10)）・結合の記号の位置（GPOS の mark・mkmk）。AAT だけの書体（Times・Helvetica・Courier・Apple Chancery など。macOS のシステムのフォント 787 書体のうち 165）では `morx` の非文脈・合字・文脈の副表・`kerx`（`ankr`）・Apple の形の `kern`・`trak`（ADR-29）。組版の方式の選び方は HarfBuzz・harfrust と同じにし（architecture.md §7.1。ADR-36）、`trak` は `trak` と `STAT` の両方を持つ書体に当てる（Chrome の `system-ui` と同じ。ADR-219 (12)） |
| FR-TX-11 | M | 双方向（UAX #9）・ヘブライ文字・アラビア文字（接続の形 `init`・`medi`・`fina`・`isol`・`rlig`、AAT の書体（GeezaPro・Raanana など）では `morx` の並べ替え・挿入を含むすべての副表）。接続のあるほかの文字（シリア文字・ンコ文字など）も、断らずに同じ仕組みで組む。Kura は今 resvg（harfrust）でこれらを描けている（M6。ADR-14・ADR-29・ADR-240 (5)(6)） |
| FR-TX-12 | M | 縦書き（`writing-mode` の `tb`・`tb-rl`・`vertical-rl`・`vertical-lr`・`sideways-rl`・`sideways-lr` と `text-orientation`。`vert`・`VORG`・vmtx・UAX #50 の向き）。Chrome に合わせる：`vrt2`・`vkrn`・`vpal` は `font-feature-settings` に書かれたときだけ当て、`tspan` に書いた `writing-mode` は効かせない（M6。ADR-240 (1)・ADR-243・ADR-244） |
| FR-TX-13 | C | インド系の文字の並べ替え・カラーの絵文字（sbix・CBDT・COLR）（ADR-14。sbix は画像のデコードが要るので、あとで ADR-16 の口を使える） |
| FR-TX-14 | M | 可変フォント（fvar・gvar・avar・HVAR・MVAR）：`wght`・`wdth`・`slnt`・`ital`・`opsz` の軸を CSS の値と文字の大きさに合わせて動かし、`font-variation-settings` を当てる（M5。resvg も Chrome も軸を動かすことを確かめた。ADR-219 (1)）。CFF2 は v1 の外 |
| FR-TX-15 | M | フォントの形式：TrueType（glyf）・OpenType CFF・TTC。cmap は形式 0・4・6・12・13・14。WOFF・WOFF2・CFF2・ビットマップだけのフォントは v1 の外 |
| FR-TX-16 | M | `text-rendering` は塗り方を変えず、`optimizeSpeed` は合字だけをやめ、`geometricPrecision` は送りと字形の大きさを変形の倍率に依らせず、字の `vector-effect: non-scaling-stroke` も効かなくする（Chrome と同じ。ADR-223 (9)・ADR-227 (5)・ADR-270 (8)）。`direction`・`unicode-bidi` は、resvg と Chrome が違えば Chrome に寄せ（ADR-219 (13)(d)）、`-webkit-isolate`・`-webkit-isolate-override`・`-webkit-plaintext` はもとの値と同じに扱う（M6。ADR-240 (5)） |
| FR-TX-17 | M | 合成：太字・斜体の書体がないときの太らせと傾け、小型の大文字がないときの `small-caps`（0.7 倍に縮め、画面の px で整数に四捨五入した大きさの大文字）（M5。ADR-219 (7)・ADR-223 (9)・ADR-224・ADR-227 (1)・ADR-250 (4)） |

### 2.8 フォント（FR-FO）

| ID | 優先 | 要件 |
|---|---|---|
| FR-FO-01 | M | ライブラリはファイルを開かず、フォントを探さない。呼び手がフォントのバイト列の集まり（`FontSet`）を渡す。バイト列は `Arc` で共有して受け、写さない（Kura は mmap したものを渡す） |
| FR-FO-02 | M | フォントは信用しない入力として読む（範囲の外を読まない・表の大きさで確保しない）。字形ごとの上限（CFF の字形の命令は仕様の上限（積み上げ 48・副手続きの入れ子 10）と手間の上限・複合の glyf の入れ子と部品の数・字形ごとの点の数）と、組版の上限（区切りの中の文字の数に比例する、GSUB・GPOS の当てはめの回数・文脈の照合の歩数・`morx`・`kerx` の状態機械の歩数と、入れ子の lookup の深さ）は、版に入る定数にする（`Limits` に入れない）。字形ごとの上限を超えた字形・壊れた字形は輪郭を空にして警告する。組版の上限を超えたら、それ以上当てはめずに続ける（輪郭は空にしない）。どちらも文書は断らない（ADR-34）。壊れた表は無いものとして警告。`FontSet::new` で壊れた書体は飛ばして報告に数える |
| FR-FO-03 | M | 選び方：`font-family` の並びを前から、CSS Fonts 3 の照合（幅 → 傾き → 太さ）で選ぶ。書体名は name 表の ID 16・1（家の名前と、太さまで入った家の名前）と ID 6（PostScript の名前）のすべての言語（「ヒラギノ角ゴシック」でも当たる）で、全体の名前（ID 4）では当てない。Unicode・Windows の名前（UTF-16BE）と Mac の名前（Mac Roman と、古い Mac の文字コードの 13 個の名前）を読み、ASCII の大文字小文字だけを無視して比べる。同じ言語に ID 16 がある ID 1（太さまで入った家の名前）と PostScript の名前は、家の名前と分けて引く（ADR-222 (4)・ADR-232 (1)(2)(14)）。幅は、可変の書体でも書いてある段（`usWidthClass`）で照らす（ADR-232 (4)）。同点なら、太字でない方・副の名前が Regular か Italic の方・`FontSet` の順（ADR-223 (3)・ADR-224） |
| FR-FO-04 | M | 総称の書体（`serif`・`sans-serif`・`cursive`・`fantasy`・`monospace`・`system-ui`・`math`）の割り当ては、総称ごとの書体名の並びで呼び手が渡す（例：`serif` = Times → Hiragino Mincho ProN。`BlinkMacSystemFont` は `system-ui` と同じ。ADR-219 (6)・ADR-232 (5)）。既定は名前 1 つずつ（Times New Roman・Arial・Comic Sans MS・Impact・Courier New）で、`system-ui` と `math` は空（見つからない書体の扱い）。今の Kura は Times・Helvetica・Apple Chancery・Papyrus・Courier |
| FR-FO-05 | M | 代わりのフォント：選んだ書体にない文字は、文字のまとまり（基の文字と、それに付く結合の記号などの組。分けずに 1 つの書体で描く）ごとに、`font-family` の続き → 呼び手が渡す言語ごとの代わりの並び（日本語・簡体・繁体・韓国語。字の言語に当たる 1 本。ADR-225）→ いつもの代わりの並び（例：Hiragino Kaku Gothic ProN）→ `FontSet` の順、でその文字を持つ最初の書体を使う（Chrome と同じ探し方。ADR-219 (5)）。`font-family` の家では、照合で選んだ 1 書体だけを見る（ADR-232 (7)）。空白とハイフンの 16 字は、元の字（U+0020・U+002D・U+2010）を持つ書体なら替えない（ADR-232 (13)）。異体字は、その形を持つ書体を同じ順で探す。私用の字は `FontSet` の順では探さない（主な書体をその順から取ったときは、その書体だけを見る。ADR-223 (5)(11)・ADR-232 (10)）。どの字にも箱を返す LastResort は代わりに使わない。絵文字の書体（Apple Color Emoji は sbix と、ほぼ仮の輪郭だけの glyf の両方を持つ）は、その文字の sbix の絵があれば、その文字を持たないと数える（字ごとに数える。ADR-40・ADR-56 (2)）。絵の表を持つ書体は、2 字以上のまとまり（国旗を除く）も持たないとみる（ADR-232 (12)）。glyf も CFF も持たない書体（sbix だけ・ビットマップだけ）は字を持つと数えない（ADR-43）。見つからなければ報告の「見つからなかった文字」に載せ、主な書体の .notdef を描く（ADR-219 (5)） |
| FR-FO-06 | M | 報告に、使ったフォント（呼び手の鍵と書体の番号）を並べる。鍵は呼び手が `FontSource` に 32 バイトで付ける（Kura はファイルの BLAKE3）。ライブラリはハッシュを持たない（ADR-23） |
| FR-FO-07 | M | `FontSet` の索引（書体名・太さ・幅・太字と傾きの印・高さ・可変の軸の範囲・輪郭の表の有無・絵の表の有無・持つ字の範囲）は `FontSet::new` で作る（手間と確保を `FontLimits` で数え、中止の印を見る。書体ごと・ファイルごとの頭打ちを超えた書体は飛ばして報告に載せ、集まりは断らない）。文書ごとの手間は、木を作る前に文字を実際に組んで数え（ADR-219 (13)(a)）、内部の覚え（キャッシュ）の有無で見積もり・断るかどうかが変わらない（D2） |

### 2.9 画像（FR-IMG）

| ID | 優先 | 要件 |
|---|---|---|
| FR-IMG-01 | M | 呼び手がデコーダを渡さなければ、描く木に入りうる `<image>`（外部・`data:` のラスター・入れ子の SVG。pattern・mask・feImage の中も）は `Unsupported`（今の Kura と同じ。Kura は次の段のデコーダへ回す）。href が `#` で始まる `<image>` は、デコーダがなくても描かずに壊れた画像の警告にする（ADR-180）。参照されない `defs`・`display: none` の部分木・通らない `switch` の枝の中の `<image>` は数えない（今の Kura は usvg が実際に解いた `<image>` だけで断る。architecture.md §3.1。M1 で Kura の一覧と照らす） |
| FR-IMG-02 | M | 呼び手がデコーダを渡したとき：`data:` のラスターの画像は、そのデコーダで読み、`preserveAspectRatio`・`image-rendering` に従って決定的に拡大・縮小して描く。報告に呼び手のデコーダの識別子を入れる。外を指す `<image>` は描かずに「読まなかった参照」に載せる。`data:image/svg+xml` は `Unsupported`（FR-IMG-03 まで）（M3。ADR-16）。拡大縮小は Chrome（CPU 描画）と同じ 1/16 の重みの双線形と mipmap、`pixelated`・`crisp-edges` は最近傍（ADR-114 (5)）。段の選び方・段の画素の作り方・slice の切り出し・デコーダの誤りの移し・同じ href の値は 1 度だけ読むことは ADR-172。壊れた画像（壊れた data: の URL・デコーダが壊れていると言う画像・`#` で始まる href）は描かずに警告（ADR-180） |
| FR-IMG-03 | C | `data:image/svg+xml` の入れ子の SVG を、上限と手間を親と分け合って自前で描く |

### 2.10 上限・見積もり・中止（FR-LIM）

| ID | 優先 | 要件 |
|---|---|---|
| FR-LIM-01 | M | 上限（`Limits`・`RenderLimits`・`FontLimits`。architecture.md §3）を呼び手が渡す。段に入る前に「見積もり ≤ 上限」を確かめ、超えれば確保・仕事の前に `Limit`（何が・いくつ要り・上限はいくつか）を返す。段の中の勘定の上限は見積もりの値で、それを越えるのは見積もりの不具合（本番では `Limit`、試験では落とす）。木を作る段の上限は、`parse` に渡した `Limits` を `Document` が持つ |
| FR-LIM-02 | M | 見積もりを返す口が 3 つある：読む前（`estimate_parse`。読む段と同じ道（XML の節を作り、規則を読み、カスケードする）を `parse` と同じ上限で走らせて量を測る。見積もりは実際とぴったり同じ。ADR-70）・木を作る前（`Document::estimate_build`）・計画と描く前（`Tree::estimate` は計画の分と全体を描く分を分けて返す・`Plan::estimate_region`）。どれも値を変えない決定的な関数で、手間・確保のピーク・持ち続ける量を返す。見積もり自身の手間と確保も上限で数え、中止の印を見る |
| FR-LIM-03 | M | 見積もりは、自分の実装が実際に確保する大きさ・回る数の上限にする（キャンバスに比べた相対でなく絶対の量）。数えた手間・確保の量が見積もりを超えないことを、照合の集まりのすべてで確かめる |
| FR-LIM-04 | M | 手間の単位は、どの段でも M4 Max の release で 1 単位 ≈ 1 ns になるように係数を決める（Kura の見積もりと同じ目安）。M7 で校正して記録する |
| FR-LIM-05 | M | 中止：呼び手が渡す中止の印（`Cancel`）を、決まった手間（`CANCEL_INTERVAL`、2¹⁶ 単位）ごとに確かめ、立っていれば `Cancelled` を返す。読む前の見積もり・読む・木を作る・計画・描く・`FontSet::new` のどの段のどのループも、印が立ってから 2 × `CANCEL_INTERVAL` 単位を超えて回らない。呼び手が注入した画像のデコーダの中は勘定の外（呼び手の責め） |
| FR-LIM-06 | M | `Limit`・`Cancelled` のとき、出力の画素の中身は決めない（呼び手は使わない）。`Tree`・`Document` は作られない |

**上限の既定値**（M7 で校正する。Kura は自分の値を渡す）

| 項目 | 既定 | 見る段 | 由来・注 |
|---|---|---|---|
| 入力のバイト数 | 16 MiB | 読む前 | Kura の `MAX_SOURCE` |
| 実体を展開したあとのバイト数 | 64 MiB | 読む前（読む段の道を走らせて測る。ADR-70）・読む | `MAX_EXPANDED`。`var()` の展開で写したバイトの合計も、同じ上限で別に数える |
| XML の節の数 | 2²¹ | 読む前・読む | `MAX_ELEMENTS`（roxmltree の `nodes_limit`） |
| 入れ子の深さ | 1,024 | 読む前・読む | Kura は 64（usvg の再帰のため）。再帰しないので広げる。深さに比べた手間は数える |
| 展開したあとの要素の数（use・marker・複製） | 2²¹ | 木を作る前（`estimate_build`。`Resource::Instances`）。`var()` のために `use` ごとに写す要素の数も、同じ上限で読む段に見る | `MAX_ELEMENTS` |
| 描く節の数（pattern などの描き直しを含む。文字は、字形と飾りの線 1 つずつを 1 と数える） | 2²² | 描く前 | `MAX_RENDER_NODES` |
| キャンバスの 1 辺 | 32,768 画素 | 描く前 | Kura の `max_dim` |
| キャンバスの画素の数 | 2²⁸ | 描く前 | Kura の `max_pixels` |
| 同時に生きる一時の画像のバイト数 | 1 GiB | 描く前 | Kura は `max_value_bytes`（4 GiB）を渡す |
| 見積もりの手間・確保 | 2²⁸・256 MiB | 各見積もり | 見積もり自身の仕事（`Limits` と `RenderLimits` の両方にある）。`estimate_parse` は読む段と同じ道を走らせるので、読む段の上限（`parse_work`・`parse_bytes`）で払い、これは使わない（ADR-70）。`estimate_build` のうち文字を組む分は、木を作る段と同じ関数を走らせるので、手間だけを木を作る手間（`build_work`）で払う。`Tree::estimate` のうち字の型を作る分も、計画と同じ関数を走らせるので、手間だけを計画の手間（`plan_work`）で払う（範囲の見積もりが字を 1 つずつ見る手間・細い線の区間と辺を見る手間は、この 2²⁸ の内）。確保は、どちらも、呼び手がメモリを予約する前に走るので、この 256 MiB で数える（`Tree::estimate` は図形の分と文字の分を別々に数えるので、合わせて 512 MiB まで） |
| 読む段の確保のピーク | 1 GiB | 読む前・読む | |
| 読む手間 | 2³¹ | 読む前・読む | |
| 木を作る手間（文字の組版を含む。文字を組む見積もりの手間も、同じ上限で別に払う。返す見積もりの手間は、木を作る本体・文字を組む見積もり・残りの見積もりの和） | 2³¹ | 木を作る前 | Kura の文字は 1 件 10⁸。自作の組版は字の数の 2 乗の手間を持たない |
| 木を作る確保のピーク | 4 GiB | 木を作る前 | |
| 計画の手間（文字を描く見積もりの手間も、同じ上限で別に払う。返す見積もりの手間は、計画の本体・文字の見積もり・残りの見積もりの和）・`Plan` が持ち続ける量 | 2³²・1 GiB | 描く前 | 平坦化した点・線の外形・字の型・層の計画 |
| 描く手間 | 2³³ | 描く前 | Kura は max(2³², 64 × 画素) |
| フォントの集まりの書体の数・手間・索引のバイト数 | 4,096・2³⁰・64 MiB | `FontSet::new` | Kura のシステムのフォントは 370 ファイル・787 書体 |

数の絶対値の上限（Kura の `MAX_NUMBER` 10⁹）は持たない（FR-ST-15・ADR-32）。

### 2.11 出力（FR-OUT）

| ID | 優先 | 要件 |
|---|---|---|
| FR-OUT-01 | M | 大きさ：外側の svg の `width`・`height`（単位つき、96 dpi）。ない・% なら `viewBox` から。どちらもなければ、usvg と同じく中身の外接矩形の右下を大きさにする（usvg 0.48.1 の振る舞い。100 × 100 ではない。ADR-58 (1)）。その文書の大きさは木を作るまで決まらない（`Document::size` は `None` を返し、大きさは `Tree` から読む。ADR-63 (3)）。resvg と照らして決めた規則（ADR-64 (8)）：viewBox がなく、幅か高さが欠ける・%・壊れた値なら、幅と高さの両方を中身の外接矩形の右下にする（片方だけある値も使わない）。外接矩形は線の太さを含まず、`visibility: hidden` は含め、`display: none` は含めない（どの要素を入れるかは sumie が描く要素のとおり：根の display と条件・`content-visibility`・switch の選び方も描くとおり。usvg と大きさが違う文書がある。ユーザーの判断。ADR-104）。移動の点は、続く移動に置き換わるものと描く区間のないパスのものを含めない（末尾の移動は含める。ADR-98 (8)）。中身がないか、中身の外接矩形の右か下が 0 以下なら 100 × 100（resvg と同じ。ADR-113 (3)）。この文書の % の長さは、書いた幅・高さ（絶対の値。% は 100 に対する割合）、書いていないか壊れた側は 100 の表示の領域で解く（usvg・Chrome と同じ。ADR-102 (2) が ADR-99 (1) の 100 × 100 を置き換える）。viewBox があれば、% は viewBox の大きさに対する割合、片方だけなら viewBox の縦横の比で補う。幅か高さが 0 か負なら `Invalid`（`var()` を展開した値が負なら、断らずに、書いていないのと同じとみる。Chrome と同じ。0 は同じく `Invalid`）。壊れた viewBox（幅か高さが 0 以下）は大きさを決めるときは無いものとする（描く段では、幅か高さが 0 の viewBox の要素を描かない。SVG 2 §8.2。ADR-78 (7)）。画素は倍率を掛けたものを f32 にしてから四捨五入する（0.5 は遠い側。最小 1。resvg の `to_int_size` と同じ。10.5 は 11・0.3 は 1・233.33 は 233。ADR-78 (5)） |
| FR-OUT-02 | M | 大きさは、照合の集まりのすべての入力で resvg 0.48.1 と同じ画素になる（Kura の編集の文書は画素の座標を持つので、大きさが変わると壊れる）。resvg の 32 ビットの丸めに合わせる必要があれば、大きさの計算だけ合わせる（M1 で確かめる）。例外：大きさを中身の外接矩形で決める文書（FR-OUT-01）のうち文字を含むものは、代わりの書体・合成・字の間の分だけ resvg と変わりうる（ADR-219 (13)(h)。照合の集まりに、文字を含むものは 2026-12-22 の時点で 1 件もない） |
| FR-OUT-03 | M | 倍率（正の有限の数）。描く座標系は「ユーザー単位 × 倍率」。倍率・出力のバッファの大きさと行のバイト数・範囲が正しくなければ `Invalid`（理由は呼び手の誤り。位置なし） |
| FR-OUT-04 | M | 出力は呼び手が渡す RGBA8 の乗算済みのバッファ（幅・高さ・行のバイト数）。描く前に全体を透明にする。色は sRGB のまま（色の管理をしない。ADR-17） |
| FR-OUT-04b | M | 根の svg の CSS の `background-color`（属性でなくプロパティ。`currentColor` は根の `color`）で、描く前にキャンバスの全体を塗る（resvg・Chrome と同じ。ADR-97 (4)）。`background` のまとめは最後の層の色を `background-color` として読む（ADR-99 (4)）。画像の層は、外の url の画像は描かず（Chrome も img では読まない）、グラデーション・`data:` の画像・`image()` の層は `NotYet`（ADR-102 (6)・ADR-103。描くのは M7。ADR-113 (1)）。根の `display: none` と偽の条件でも塗る（ADR-102 (1)） |
| FR-OUT-05 | M | 範囲の描画（`render_region`・`estimate_region`）：全体を描いて同じ範囲を切り出したものとビット単位で同じ（ADR-13） |
| FR-OUT-06 | M | 形（§1.3）を通ったものは、同じ上限・同じ資源・同じ倍率なら、計画と描く段で `Limit`・`Unsupported` にならない（確保の失敗と中止を除く）。どの誤りをどの段で決めるかは architecture.md §3.1（ADR-37）。範囲が全体に含まれるなら、範囲の見積もりは全体の描画の見積もりを超えない |

### 2.12 報告と誤り（FR-REP）

| ID | 優先 | 要件 |
|---|---|---|
| FR-REP-01 | M | 誤りは 4 種：`Limit`（上限）・`Cancelled`（中止）・`Unsupported`（この描画器では描かない。Kura は次の段へ回す）・`Invalid`（壊れた入力。位置つき） |
| FR-REP-02 | M | `Unsupported` にするもの：FR-IN-02・03・07、FR-IMG-01・02 の `data:image/svg+xml`、文字があるのにフォントの集まりを渡していないか空のもの。そのほかの対応しない要素・属性・値は、描かずに警告にする（今の Kura で resvg が黙って飛ばしているものを、断るようにしない）（ADR-24）。壊れた画像も描かずに警告にする（ADR-180）。Kura の今と誤りの種類が変わる所は architecture.md §11 |
| FR-REP-03 | M | 報告：使ったフォント（鍵・書体の番号）・見つからなかった文字（文字と数）・使った画像のデコーダの識別子・読まなかった参照（href と要素の位置）・警告（種類と位置）。並びは決まった順（D1・D2） |
| FR-REP-04 | M | 警告の種類は列挙の型で返す。文言は持たない（呼び手が訳す） |

---

## 3. 非機能要件

| ID | 要件（M4 Max、release、1 スレッド） |
|---|---|
| NFR-01 | 決定性：determinism.md の D1（値）と D2（勘定）。対象のターゲットで、D1 は版ごと、D2 は rev ごとにビット単位で同じ |
| NFR-02 | 安全：どんな入力（SVG・フォントの両方）でも panic・スタックのあふれ・終わらないループ・上限を超える確保をしない。`unsafe` は `forbid` |
| NFR-03 | スタック：使う量が入力に依らず一定。上限を広げた設定で、debug と release の両方の 128 KiB のスタックのスレッドで、10 万段の入れ子・10 万段の参照の鎖・10 万個のセレクタの結合子を、読む・木を作る・描くの最後まで通して落ちない |
| NFR-04 | 確保：数えた確保のピーク ≤ 見積もり（必ず）。確保を数える確保器で測ったヒープの増え ≤ 数えた量 ＋ 小さな定数（必ず）。照合の集まりで 見積もり ≤ 2 × 実際 ＋ 1 MiB（目標）。（Kura の予算の判定は 実測 ≤ 予算 で、見積もり × 1.25 ＋ 4 MiB は Kura の `mem_smoke` の上限） |
| NFR-05 | 手間：数えた手間 ≤ 見積もり（必ず）。敵対的な入力の集まり（Kura の遅い入力 S1〜S5・S7・Kura の試験の攻撃の例・ファズで見つけた遅い入力）で、時間 ≤ 手間 × 2 ns（目標）。Kura の S6（区切りのない数の transform を持つ path へのふつうの textPath）は、かならず描く互換の例。照合の集まりで 手間の見積もり ≤ k × 実際（目標。k は M5・M7 で決める。見積もりが大きすぎて、ふつうの文書を断らないため） |
| NFR-06 | 中止の速さ：印が立ってから、2 × `CANCEL_INTERVAL` 単位の手間のうちに `Cancelled` を返す（目安 0.15 ms 以下） |
| NFR-07 | 性能：resvg 単体と同じ入力で、時間の比（この描画器 ÷ resvg）の幾何平均 ≤ 1.5、どの 1 件も 3 倍以内か resvg ＋ 10 ms 以内。比は `corpus/` の全件を、NFR-11 の照合と同じ倍率（長い辺が 200 画素に満たない絵は 200 画素以上になる最小の整数倍、ほかは倍率 1）で描いて取る。sumie か resvg が断る文書は外し、件数と理由を書く（ADR-252）。Kura の重い例「地図風の線 30 万区間」は、`gen-heavy` の `map-lines`（architecture.md §10）で、同じ入力の resvg 単体の時間（M0 で 0.51 秒）以下。Kura の元の入力の引数は分からないので、Kura の記録の 4.5 秒（働き手を通した値の時間。入力が違う）は記録として並べるだけにする（ADR-58 (2)。もとの「4.5 秒以内・目標 2 秒」は、入力が分からないので約束にしない）。確保のピークは参考として記録する（ADR-19・ADR-35） |
| NFR-08 | 移植性：OS に依存しない。Linux（x86_64・aarch64）でも `cargo test` が通る。`cfg(target_*)` で処理を分けない |
| NFR-09 | 依存：本番は `libm` だけ（`cargo tree -e normal,build -p sumie` で確かめる）。libm の `arch` の feature が入っていないことを `cargo tree -e features -i libm` で確かめる |
| NFR-10 | 互換：照合の集まり（実例の SVG を含む。ADR-59）のうち、Kura の設定の resvg 0.48.1（`sumie-tools oracle resvg`）が描くものは、既定の上限で描ける（断らない）。Kura の今の `SvgCodec` は「Kura の前段の見積もり ＋ resvg 0.48.1」なので、Kura が描くものはこれに含まれ、Kura の側の一覧より厳しい側から確かめる（ADR-63 (1)。Kura の側の一覧の依頼は取り下げた）。外れるものは一覧にして承認を得る。Kura の手元の SVG（1,439 件）は消えていて使えない（ADR-58 (3)） |
| NFR-11 | 一致：照合の集まりを sumie・resvg・Chrome で描いて比べる。基準（ADR-15。数は M0 の分布で確定した。ADR-56 (1)・ADR-61）：割合の分母はキャンバスの全画素。図形と単色は「差が 8/255 を超える画素が 2% 以下」かつ「形の内側（両方の画像で 3 × 3 の近傍の画素がすべて同じ値の平らな所）の差が 2/255 以下」、フィルタ・グラデーションを含むものはその代わりに「16/255 を超える画素が 1% 以下」だけ（ADR-35 (1)。平らな所の差を基準に入れない。不具合の候補にするかは下のとおり）。長い辺が 200 画素に満たない絵は、整数の倍率で 200 画素以上にし、どれも同じ倍率で描いて比べる（このリポジトリの試しの SVG は倍率 1。ADR-103 (2)）。sumie と resvg の差の 0.5% は目標として差の一覧に並べる。**合否（ADR-267。関門は `sumie-tools compare-sumie`。外す入力と数え方は architecture.md §10）**：撮影済みの Chrome の絵がある文書で、「大きな崩れ」の線（下の「大きな差の画素」が全画素の 0.1% を超える）を超えるものがすべて既知の差で、前の回に線を超えなかったものが新しく超えず、sumie だけが断るものと大きさが resvg と違うものがない。線の内でも、16/255 を超える画素が 5% を超えるものは人が絵を見て決める。撮影済みの絵のない文書は resvg と比べ、同じ線を超えたものを人が見て、数を報告に書く（絵がないことは不合格にしない）。resvg とも比べられないもの（画像を含むもの・resvg だけが断るもの）も人が見る。撮影済みの絵のある文書がその絵と比べられなくなったら、調べた理由を書くまで不合格にする（ADR-268）。**この項の細かい基準と次の (a)〜(c) は合否にせず、少しずつのずれに気づくための数として毎回報告し、前の回より悪くなれば理由を書く**（ADR-101 (2)・ADR-103 (2)・ADR-104 (7)・ADR-199）：(a) Chrome を撮れたもののうち、sumie と Chrome が基準で通る数 ≥ resvg と Chrome が基準で通る数、(b) 不具合の候補がすべて既知の差、(c) 同じ入力・倍率の前の回の写しと比べ、前の回に Chrome と通ったものが外れず、前の回に集まりの内だったものを外さない（断らない・大きさを resvg と違えない）。不具合の候補（道具の表示では「細かい基準で外れたもの」）は、sumie だけが断るもの・大きさが resvg と違うもの・Chrome と大きな差の画素（どれかの成分が 128/255 以上違い、どちらかの向きで相手の 3 × 3 の近傍に 64/255 以内の画素がない画素）があるもの、画像を含まないもので resvg と Chrome は基準の内なのに sumie が両方から外れるもの、画像も filter も含まないもので Chrome との平らな所の差が 2/255 を超えるもの（グラデーションだけを含むものにも当てる。filter を含むものには当てない：ADR-205 (1)・ADR-206 (5)）、画像を含むもので Chrome と 16/255・1% で外れるもの。既知の差は道・理由（ADR）・認めたときの値（sumie と Chrome・sumie と resvg の、8/255 を超える画素の割合 ＋ 0.5%・平らな所の差・大きな差の画素の数）で一覧に持ち、値の内のときだけ認める（超えれば候補に戻す）。sumie だけが断るものと大きさが resvg と違うものは Chrome と測れないので既知の差にできず、1 件でもあれば不合格（集まりの例外はいま ADR-78 (4) のマークアップを含む実体だけ）。撮影済みの絵の置き場がない回は「不確か」（ADR-268）、集まりの一部か別の集まり（`--filter`・`--limit`・`--root`・`--all`）や既定でない倍率で流した回は「参考」で、どちらも合格にしない。resvg との画素の差そのものは合否にしない（大きさの一致と「両方から外れる」の判定には使う。差の一覧に並べ、今の Kura の絵と変わるものは A-04 の記録に書く）。基準の群は中身で分ける（試しの SVG は印を持たない。ADR-199 (3)・ADR-206 (5)）：画像を含むもの（sumie が画像のデコーダを使ったもの）は Chrome とだけ 16/255・1% で比べ、resvg と Chrome が通る数から外す（Kura の設定の resvg は画像を描かない。ADR-113 (6)）。filter を含むもの（字面の印。使わない filter の定義だけでも入る）とグラデーションを含むもの（`linearGradient`・`radialGradient` の要素）は 16/255・1%、ほかは図形と単色の基準。resvg が読む段で断ったものは、sumie の倍率 1 の大きさから同じ式で倍率を決める（ADR-205 (2)）。M3 までの関門は画像を含まないものすべてに図形と単色の基準を当てていた（M3 のグラデーションを含む文書の判定は決めのとおりには確かめていない。ADR-199 (3)）。D2c で上の分け方に直した（ADR-206 (5)）。文字を含むもの（M5）も上の数え方で見る。Chrome は `-webkit-font-smoothing: antialiased` で字形の太らせを切ったものと比べる。試験の書体は上の群ごとの基準のまま、システムの書体は、それに加えて 8/255 を超える画素の割合（1 枚ごとに 0.5% が目安）と、撮影済みの測りか代表の絵の分の、字ごとの位置と Chrome の DOM の値との差を報告する（どれも合否にしない。ADR-267）。描く大きさが整数で 18 px 以下の字は、値つきの既知の差にする。AAT の試験の書体は、Chrome でなく harfrust と resvg で照らす（ADR-219 (8)(11)(13)(e)）。resvg の試験の未定義の振る舞いの例（題に (UB)）をどの基準で見るかは、見ることにしたマイルストーンで決める（ADR-56 (1) で外したのは M0 の resvg と Chrome の分布だけ。関門はいま ub・animation・script の印のものを外す） |
| NFR-12 | ファズ：パーサーごと（XML・DTD・CSS・値・パス・フォントの各表・CFF・`morx`・`kerx`・組版・描画の全体）に cargo-fuzz の対象と種つきの変異のテストがある。触った対象を 1 回 30 秒流し、見つかったものを直して試験に足す（この機械では長く流さない。長く流すなら GitHub の側で。ADR-267） |

**NFR-10 の判定の範囲**：Kura の今の前段は usvg の都合で断りすぎている所がある（深さ 64・CSS の結合子 32・marker の中の
`style` の `url(#)`・`<style>` に「transform」の文字があれば textPath を断る、など）。新しい描画器はこれらを受ける。
Kura が断っていて新しい描画器が描くものは、差として記録するだけでよい。

---

## 4. 対象外（v1）

- アニメーション（SMIL）・スクリプト・操作への反応（`:hover` など）
- 外部の資源の読み込み（FR-IN-08）
- SVG の書き出し・編集の API
- `<image>` のラスター画像を自前で展開すること（呼び手のデコーダを注入する口は作る。ADR-16）・入れ子の SVG の `<image>`
- svgz・UTF-8 でない符号化
- 色の管理（ICC・`color-profile`）・CSS Color 4 の広い色域
- SVG フォント（`<font>`）・`@font-face`・WOFF・WOFF2・CFF2
- `foreignObject`（描かない。警告。中（直下の svg の中も）の clipPath・mask は参照がないのと同じ。ADR-129）
- 文字の折り返し（SVG 2 の `inline-size`・`shape-inside`）
- インド系の文字の並べ替え・カラーの絵文字（ADR-14）・可変フォントのうち CFF2（ほかは M5 に入れる。ADR-219 (1)）

---

## 5. 受け入れの条件（v1 の全体）

| ID | 条件 |
|---|---|
| A-01 | 対象のすべてのターゲットで、ゴールデン（`goldens/render-v1.jsonl`）と D2 の照らし（`goldens/estimate.jsonl`）がすべて一致する |
| A-02 | NFR-10 の互換を、Kura の側で作った一覧で満たす（外れの一覧は承認済み） |
| A-03 | 大きさが照合の集まりのすべてで resvg と同じ（FR-OUT-02） |
| A-04 | 照合の集まりで NFR-11 の合否を満たす（撮影済みの Chrome の絵を相手に数え、絵のない文書の数を添える。ADR-199 (4)・ADR-267）。既知の差（Chrome との差）と、sumie と resvg が基準の外になるもの（今の Kura の絵と変わるもの）を、一つずつ理由とともに `docs/differences.md`（M7 で作る）に書く（画像を含むもの・resvg だけが断るものを一つずつ書くか群でまとめるかは M7 で決める） |
| A-05 | 見積もり ≥ 実際（手間・確保）と、ヒープの増え ≤ 数えた量が、照合の集まりと敵対的な入力の集まりのすべてで成り立つ |
| A-06 | 範囲の描画の、全体の切り出しとの一致の性質のテストが通る（ADR-13） |
| A-07 | NFR-03 のスタックのテスト、NFR-12 のファズの対象があり、30 秒ずつ流して落ちない |
| A-08 | 性能の目標（NFR-07・ADR-19） |
| A-09 | `docs/kura-integration.md`（M7 で作る）に、Kura の今の SVG の呼び出し（`codec/svg.rs`・`svg_text.rs`・`fonts.rs`・`svg_worker`・`Plan` のフック）の一覧があり、そのすべてに置き換え先の口が書かれている。Kura の `Decoder::reproducible` を文書ごとの印に変える案（または文字のある SVG を別の識別子に分ける案）を含む |
