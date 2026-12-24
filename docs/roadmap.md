# ロードマップ

マイルストーンは上から順に進めます。各マイルストーンの「依頼文」をそのまま Claude Code に貼れば始められます。
完了条件をすべて満たしたら、このファイルのチェックを付けてコミットします。

共通の進め方：

1. 依頼文を貼る → Claude Code が関連の docs を読み、計画（作るファイル・手順・テスト）を出す
2. 計画を確かめて承認 → 実装
3. 作業の単位ごとに、機械の総当たりを済ませてから、観点の違うまっさらなレビュー用のセッション 2〜4 人が同時に見る →
   まとめて直す、を 2 回以上くり返す（2 回は絶対。3 回目以降は、直前の回に重大があるか、直しが作り直しに近いときだけ。絵は
   4 回まで、安全は 0 になるまで。ADR-28・ADR-233）
4. `scripts/verify.sh`（全チェック）がすべて通る → 完了条件を 1 つずつ確かめた結果と、各回のレビューの指摘と直し方を
   報告してもらう
5. 仕様の判断が要る所は推測せずに質問し、決まったら `docs/decisions.md` に追記する
6. コミット（小さく。`feat(path): 弧を 3 次曲線に分ける` の形）

どのマイルストーンでも共通の完了条件：新しいロジックにテストがある／見積もり ≥ 実際（手間・確保）が試験で確かめられて
いる／その段の手間の係数を仮に校正して decisions.md に記録した（「時間 ≤ 手間 × 2 ns」はこの仮の係数で確かめる。M7 で全体を
校正し直す）／新しいパーサーにファズの対象と種つきの変異のテストがある／`cargo tree -e normal,build -p sumie` が `libm` だけ。

---

## M0　土台

- [x] `git init`・workspace（`crates/sumie`・`crates/sumie-testkit`・`crates/sumie-tools`・`fuzz/`。`[workspace.lints]` を受け継ぐのは
  `crates/sumie` だけ）・`rust-toolchain.toml`・`publish = false`・
  ライセンスのファイル・`.gitignore`
- [x] lint：`#![forbid(unsafe_code)]`、`[workspace.lints]`（CLAUDE.md の一覧）、`crates/sumie/clippy.toml`（厳しい規則。道具には
  別のゆるい設定）。禁じる口の一覧は、std の文書の Panics の節と確保する口から機械的に作る。`disallowed-macros` で `assert!`・
  `debug_assert!` を拾えるかを試験で確かめ、拾えなければ `tests/rules.rs` の走査に回す。結合テストの頭で `allow` する口を決める
- [x] `tests/rules.rs`（src の走査：`cfg(target_*)`・`std::arch`・`cfg(debug_assertions)`・`[features]`・`mul_add`・`mem` の外での
  確保・`MVec` に入れる型が `repr(C)` か基本の型か・モジュールの層の向き・自分の名前を呼ぶ関数（再帰））。禁じる口の一覧の
  観点に、LLVM に並べ替えを許す浮動小数の口（`algebraic_*` など。1.99.0 で stable かを確かめる）と `std::process::abort` も入れる
- [x] `crates/sumie-testkit`（自前の ChaCha8・種つきの変異・照合の集まりの読み込み・確保を数える確保器の包み）
- [x] 基礎のモジュールの骨組み：`math`（libm の包み・`max`・`min`・`clamp`・`powi`）・`budget`・`cost`・`mem`（`MVec`・
  `SortedVec`・`SortedMap`・`stable_sort`。捨てるときに `Budget` へ返す）・`Cancel`・`Error`
- [x] 確保を数える確保器（dev 依存のクレートを選ぶ）と、ヒープの増え ≤ `Budget` の数えた量を確かめる試験の仕組み（ADR-31。
  libtest の雑音を避けるため `harness = false` で 1 本ずつ回すか、スレッドごとに数える確保器を選ぶ）
- [x] ゴールデンの仕組み（形式・BLAKE3・`scripts/check-goldens-append-only.sh`）
- [x] ファズの仕組み（`fuzz/` の独立の workspace と最初の対象の雛形）と、種つきの変異のテストの道具（自前の ChaCha8）
- [x] 小さいスタック（128 KiB）のスレッドで試験を回す道具
- [x] `sumie-tools`：`oracle resvg`・`oracle chrome`・`compare`・`bench`・`corpus`・`gen-heavy` の骨組み
- [x] 試験の集まりの取り込み（ライセンスを確かめ、写しを許すものだけを出どころ・版・ライセンスの写しとともに。取り込む前に一覧を見せて承認を得る。ADR-21）
- [x] CI（GitHub Actions：`ubuntu-latest`・`ubuntu-24.04-arm`・`macos-15`（arm64）。非公開のリポジトリで arm の Linux が使えるかを確かめる。ADR-22）と
  手元の全チェック `scripts/verify.sh`。→ リポジトリを公開にして 3 つのターゲットで回した（ADR-54）。M0 の終わりの
  ed8c3d6 で、CI の回 45017566008 の 5 つのジョブ（3 つのターゲットの試験・checks・fuzz）が通り、手元の `scripts/verify.sh`
  の全段（release・native・x86_64・ファズ）も 22b5fbb で通った
- [x] Kura と同じ resvg（`raster-images` なし）で、sbix の絵文字（Apple Color Emoji）がどう描かれるか（代わりのフォントとして
  選ばれるか・仮の輪郭を描くか）を確かめ、絵文字の書体の数え方をユーザーに決めてもらう（ADR-14 (5)・ADR-40）。→ resvg は
  Apple Color Emoji を選んで何も描かない。(a) 字ごとに数える（ADR-56 (2)）
- [x] 非公開のリポジトリで `ubuntu-24.04-arm` が使えるか・含まれる分の時間で足りるかを確かめ、足りないときの手（QEMU の上で
  回す・公開にする・有料の分）を相談する（ADR-22・ADR-35）。→ 公開のリポジトリにした（ADR-54）
- [x] 取り込みの前提を確かめる：同じ package の 2 つの git の rev を別名の依存で入れた小さなクレートが Cargo で組めるか・
  Kura の CI が非公開のリポジトリの git の依存を取れるか（鍵の置き方）（ADR-18・ADR-35）。→ 別名の依存で組めた。公開に
  したので鍵は要らない（ADR-53・ADR-54）
- [x] `gen-heavy` の入力（地図風の線 30 万区間・地図風の形・遅い入力 S1〜S5・S7・互換の例 S6・展開の爆弾）の引数を決めて
  architecture.md §10 に追記し、
  resvg 単体の時間・確保のピークを測る（ADR-19・ADR-35）。→ architecture.md §10（ADR-57 (3)・ADR-58 (2)）
- [x] Kura の側に、照合の集まりを Kura の今の `SvgCodec` に通した「断る／描く」の一覧を作ってもらうよう、ユーザーに頼む
  （働き手を通さず、プロセスの中の `SvgCodec` で。このリポジトリからは Kura で cargo を走らせない。一覧は Kura の rev つきで
  `corpus/` の中に置く。NFR-10。依頼文は `corpus/kura-request.md`。M0 の終わりの時点で一覧は未着。のちに依頼を取り下げ、
  NFR-10 は Kura の設定の resvg と照らす（ADR-63 (1)））。Kura の手元の SVG（Kura の働き手の実測に使った 1,439 件）の置き場所をユーザーに聞き、git の
  外で Kura の `SvgCodec` と sumie の両方に通して「描く／断る」と大きさの一致を照らす仕組みを作る（結果の一覧だけを残す。
  ライセンスでコミットできないため）。→ 仕組みは `kura-compat` で作った。1,439 件は消えていて使えないので、代わりに実例の
  SVG 1,241 件を `corpus/real/` に取り込んだ（ADR-58 (3)・ADR-59）
- [x] `oracle resvg` は Kura と同じ usvg の設定（総称の書体 Times・Helvetica・Apple Chancery・Papyrus・Courier、フォントを名前の
  順に登録、languages、`default_size`）で描く。`oracle chrome` の透明の背景（`--default-background-color=00000000` など）と窓の
  大きさを決めて architecture.md §10 に追記する。→ Kura の Cargo.lock に依存の版も揃えた（ADR-52・ADR-57・ADR-60）

**完了条件**：`scripts/verify.sh` が通る／Linux でも `cargo test` が通る／`cargo tree -e normal,build -p sumie` が `libm` だけ／
照合の集まりを resvg と Chrome で描いて、差の一覧の HTML が出る／resvg と Chrome の差の分布を測り、ADR-15 の基準の値を
確定して decisions.md に追記する（ADR-15 の「全体の 0.5%」の分母を、キャンバスの全画素と「どちらかの画像で α > 0 の画素」の
両方で測って決める）／集まりと重い入力での resvg 単体の時間・確保のピークを記録する／確保を数える確保器の試験が
動く／CI の 3 つのターゲット（または相談して決めた代わり）で試験が回る

**依頼文**
> CLAUDE.md と docs/ をすべて読んで、docs/roadmap.md の M0 を実装してください。最初に計画（作るファイルと手順）を
> 出して、私の承認を待ってください。試験の集まりは、取り込む前にライセンスと出どころを一覧にして見せてください。

---

## M1　XML・CSS・文書

- [x] `xml`：字句・節の配列・名前空間・文字の参照・DTD の内部の実体（上限つき）・`xml:space`
- [x] `css`：字句・規則・セレクタ・詳細度・`!important`・照合（行きがけの順に流す部分ごとの旗。手間の勘定。右端の索引）
- [x] `values`：数・長さ・色・paint・変形・角度・並び・`viewBox`・`preserveAspectRatio`（パスのデータは M2）
- [x] `style`：プロパティの表・カスケード・継承・`currentColor`・em・ex
- [x] `doc`：ID の表・参照（保守的な辺。受け継ぐ参照と use の文脈）・輪・展開の数・`switch`・`tref`・大きさ
- [x] `estimate_parse`（読む段と同じ道を走らせて量を測る。ADR-70 で「本文を 1 度だけ字句に分けて数える」から改めた）・`estimate_build`（文字を除く）・`Report` の骨組み
- [x] NFR-10 の照らし（ADR-63 (1)）：照合の集まりで、Kura の設定の resvg が読めるもの（大きさが出るもの）を sumie の `parse` が
  断らないこと・大きさが同じこと（`sumie-tools sizes`）。外れるものは一覧にして承認を得る
- [x] 大きさを中身で決める文書（ADR-58 (1)）：`Document::size`・`pixel_size` の型（「木が要る」の返し方）と、外接矩形の細かい
  規則（線の太さを含まない・片方だけある幅と高さ・%）を resvg と照らして決める（例：resvg の試験の `structure/svg/no-size`
  は 199 × 199・`tests/svg/m0/no-size.svg` は 50 × 50・W3C の `struct-frag-01`・`04`）
- [x] M1 で resvg と照らして決める項目を確かめ、decisions.md に追記する：同じ id の扱い・`requiredFeatures`・輪の参照の扱い・
  大きさの端（0・負・1 未満・%）・CSS のセレクタとアットルールの範囲・XML の整形式の厳しさ（roxmltree が受けるもの）・ATTLIST の
  既定の属性値を当てないこと（XML 1.0 §5.1 と違うが roxmltree と同じ）・`Document::needs` の `<image>` の判定を usvg が実際に解いた `<image>` と照らす（ADR-63 (1)）
- [x] ファズの対象：`xml`・`dtd`・`css`・`values`・`document`
- [x] `sumie-tools` に計算した値の照合（usvg 0.48.1 の木と、節の数・変形・塗り・不透明度などを比べる）
- [x] CSS の `@scope` を当てるマイルストーンを決めて、この表に足す（M1 では飛ばして警告する。2026-11-23、ユーザーの判断
  「後のマイルストーンで」。ADR-78 (3)。M7 に足した。ADR-83 (3)）
- [x] CSS の `calc()`・`var()`（カスタムプロパティ）を読むマイルストーンを決めて、この表に足す（M1 では壊れた値として警告する。
  2026-11-22、ユーザーの判断「後のマイルストーンで」。ADR-74。M7 に足した。ADR-83 (3)）

**完了条件**：集まりのすべてで大きさが resvg と同じ（FR-OUT-02）／計算した値の照合の差の一覧が承認済み／Kura の
`svg.rs` の試験にある攻撃の例（実体の爆弾・深さ 10 万段・CSS の組み合わせの爆発・8 万の宣言・参照の輪・巨大な数・
DTD のまわりの多バイト文字・英数字と記号の 15 字のすべての 3 文字の並び（数の走査が終わること））を通す（断るか、上限の内で読む）／128 KiB のスタックの試験／
見積もり ≥ 実際／ヒープの増え ≤ 数えた量／ファズを対象ごとに 1 時間

**依頼文**
> docs/roadmap.md の M1 を実装してください。最初に計画を出して承認を待ってください。CSS のセレクタと SVG 2 の
> プレゼンテーション属性の最終の範囲は、resvg と照らした結果を見せてから決めてください。

---

## M2　パスの幾何とラスタライズ

- [x] パスのデータの解析・弧（中心の形への変換）・基本の図形をパスに・変形
- [x] 木を作る段（`build`）は use の x・y を CSS のプロパティとしても読む（M1 の walk は属性だけを読む。ADR-84 (6)）
- [x] 平坦化（分ける数を曲線と変形と誤差だけで先に決める。線の太さを入れるかを決める）・決まった箱での切り取り・箱の外の片側の
  曲線を平坦化しない・セルを線分の元の両端から閉じた式で求める・範囲の左の外の分を cover だけ足す（ADR-30・ADR-38）
- [x] 線の外形（端・継ぎ目・`miterlimit`）・破線・`non-scaling-stroke`
- [x] ラスタライズ（面積の被覆・非ゼロ・偶奇・`crispEdges`）
- [x] 単色の塗りと線・source-over の合成・出力のバッファ
- [x] 計画（`Tree::plan` → `Plan`。平坦化と線の外形は計画で 1 度）・`render`・`estimate`（ここまでの機能。ADR-38）
- [x] 範囲の描画（`Plan::render_region`・`estimate_region`。範囲と交わらないパスは平坦化の前の外接矩形で落とす）と、全体の
  切り出しとの一致の性質のテスト（ADR-13）。タイルで描いたときの合計の時間を測る
- [x] ゴールデン（版 0）をターゲットをまたいで照らし始める（版 0 は作り直してよい。ADR-20）
- [x] ファズの対象：`path`・`render`（図形）

**完了条件**：図形と単色だけの集まりで ADR-15 の基準を満たす（合否の線は ADR-101 (2)：Chrome と通る数 ≥ resvg と Chrome が通る数、
不具合の候補はすべて既知の差。`compare-sumie` が出す）／ゴールデンが 3 つのターゲットで同じ／release・debug・
`target-cpu=native` で同じ／範囲の描画の一致（境目をまたぐ曲線・破線・太い線・巨大な図形を含む）／Kura の S1（回転の下の
太い線）・S4（細かい破線の丸い端）を見積もりの内で描くか描く前に断り、時間 ≤ 手間 × 2 ns／地図風の線 30 万区間の時間を
記録する（目標は ADR-19）

**依頼文**
> docs/roadmap.md の M2 を実装してください。最初に計画を出して承認を待ってください。ラスタライズの方式と
> 平坦化の誤差は、resvg との差の例を見せてから確定してください。

---

## M3　塗り・合成・marker

- [x] `linearGradient`・`radialGradient`（焦点・`fr`）・`spreadMethod`・`href` の鎖（塊 C3。ADR-142〜ADR-147。レビュー 5 回）
- [x] `pattern`（入れ子・単位・変形・`viewBox`）（塊 C4。ADR-148〜ADR-155。レビュー 7 回）
- [x] 層の計画（積み上げの最大）・描く途中で確保しない（塊 C1・C2a。ADR-118〜ADR-128）
- [x] グループの `opacity`・`clipPath`・`mask`（輝度・アルファ）・`mix-blend-mode`・`isolation`（塊 C1・C2a・C2b・C2c。ADR-118〜ADR-141）
- [x] `marker`（`orient`・単位・`viewBox`・`context-fill`・`context-stroke`）（塊 C5 と入れ子の marker。ADR-156〜ADR-165。文脈の塗りの
  グラデーションと pattern は `NotYet`）
- [x] 画像のデコーダを注入する口（`ImageDecoder`・`data:` の URL・決定的な拡大縮小。ADR-16・ADR-172〜ADR-179。レビュー 7 回）。壊れた画像は描かずに警告（ADR-180〜ADR-182。レビュー 2 回）
- [x] 知らない要素と `foreignObject` の警告（FR-ST-02・requirements §4。M2 のレビューで見つけた漏れ。ADR-98 (11)・ADR-113 (4)）
- [x] use の中身への CSS のセレクタを影の木の中で照らす（Chrome と同じ。ADR-102 (3)）・CSS の個別の変形・3 次元の変形の関数（2 次元に潰す）・`display: contents`・`transform-box`・rect の論理の大きさ・`clip-path` の基本の形と `shape()`・`mask` のまとめの url の形（M2 は NotYet。ADR-102 (6)(7)・ADR-113 (1)。`offset` と CSS の画像の層は M7）（単位 B・塊 C2b。
  ADR-114〜ADR-116・ADR-130〜ADR-141。入れ物の transform-box は下の「G：」）
- [x] CSS の箱のプロパティ（根の border・padding・margin・角の丸み・box-shadow・position、要素の outline）は既知の差にして、描かずに
  警告する（M2 は初期の値と同じ絵でなければ NotYet。resvg と今の Kura と同じ絵。2026-11-27、ユーザーの判断。ADR-113 (2)。単位 B）
- [x] 中身の外接矩形の右か下が 0 以下の文書を resvg と同じ 100 × 100 にする（M2 は `Invalid`。ADR-113 (3)）
- [x] 細い線（太さ 1 画素以下）を区間ごとに Skia と同じ塗り方（主軸の列ごとの標本と src-over の重ね）で描く（M2 は区間を
  合わせた形の面積の被覆で、45° の線の鋭さ・継ぎ目・密な折れ線・重なりが既知の差。2026-11-24、ユーザーの判断。ADR-107 (7)(a)）。
  単位 F で果たした（ADR-183〜ADR-189。長い線は Chrome のタイルまで真似る。レビュー 6 回。6 回目で重大が出ずに終えた）。残る差（ちょうど
  120°・180°・240° の弧・巨大な円・矩形の形の閉じた破線の始めの角・曲線の破線・半透明の色の合成の ±1〜6・タイルの境で切る不透明の色の合成の ±1〜2・
  f32 で表せない大きな座標・タイルの中の座標で丸める端の延びと曲線の点・clip の矩形で切る区間・ユーザー単位の座標が大きい文書の
  破線の端と弧・小さな弧の pathLength）は ADR-183 (6)・ADR-184 (4)・ADR-185 (6)・ADR-186 (6)・ADR-187 (5)・ADR-188 (4)・ADR-189 の
  既知の差
- [x] G：大きなキャンバスの破線の細い線の見積もりを詰める（破線の部分ごとの端の延びとタイルの足しを重ねて数えていて、実線の
  約 3 倍ゆるい。部分と弦の対応から閉じた式にする。ADR-187 (4)。部分の数は f32 の弦の長さでも数える：ADR-188 (2)）。単位 G で
  果たした（弦と見えるタイルの組ごとに数える。ADR-191〜ADR-193）
- 残りの「G：」の項（細い線の Chrome との細かな差・参照の輪の切り方・入れ物の transform-box・切らない svg の中の効果・不透明度の
  畳み・画像の残り・型紙の中の non-scaling-stroke の marker）は M7 へ移した（2026-12-05、ユーザーの判断。ADR-197 (2)）

**完了条件**：ここまでの機能の集まりで基準を満たす／Kura の pattern・mask の爆弾（巨大なタイル・objectBoundingBox の
入れ子 24 段・曲線をタイルいっぱいに 3,000 回描き直す形・0.0001 の破線 1,000 本）を描く前に断るか、上限の内で描く／Kura の
S2（stop の多いグラデーション）・S3（同じ offset の stop）・S5（回転した pattern）を見積もりの内で描くか描く前に断り、
時間 ≤ 手間 × 2 ns／範囲の描画の一致／見積もり ≥ 実際

**依頼文**
> docs/roadmap.md の M3 を実装してください。最初に計画を出して承認を待ってください。グラデーションの補間と
> pattern の標本の取り方は、resvg と Chrome との差を見せてから決めてください。

---

## M4　フィルタ

- [x] filter の領域・部分領域・`primitiveUnits`・`in`・`result`・`color-interpolation-filters`（ADR-198・ADR-205〜ADR-211）
- [x] プリミティブのすべて（FR-FI-01）と CSS の filter 関数（ADR-207〜ADR-216。単位どうしの組と締めは ADR-248）
- [x] 範囲の描画の reach
- [ ] 単位 F：爆弾と S7 の時間 ≤ 手間 × 2 ns の計測と手間の校正（feDisplacementMap の画素の払いを含む）・攻撃の例の試験・ファズの
  対象と長い回・M4 の完了条件の確かめ

**完了条件**：フィルタの集まりで基準を満たす／Kura の資源の爆弾（feFlood × 2 万・半径 10⁶ の feMorphology・
numOctaves 4e9 の feTurbulence・1e30 のぼかし・order 200 の feConvolveMatrix）を描く前に断るか、上限の内で描く／Kura の S7（オクターブの多い
feTurbulence）を見積もりの内で描くか描く前に断り、時間 ≤ 手間 × 2 ns／範囲の描画の一致

**依頼文**
> docs/roadmap.md の M4 を実装してください。最初に計画を出して承認を待ってください。

---

## M5　フォントの読み取りと文字の組版

新しいモジュールだけの単位は、M4 の残りと並べて先に始める。`style`・`doc`・`tree`・`plan` に触る単位は、M4 の E2 が m0 に
入ったあと（例外：足場の、`Resources` の移しと `GenericFamilies` の型の変更の 2 コミットと、共有のファイルの目印。ADR-219 (2)）。

- [x] 始める前に、resvg 0.48.1 が可変フォントの軸（`wght`・`wdth`）を動かすかを確かめ、decisions.md に追記する（ADR-14 (4)。
  resvg も Chrome も動かす。ADR-219）
- [ ] sfnt・cmap（形式 0・4・6・12・13・14）・hmtx・name・OS/2・post・glyf・loca・CFF
- [ ] OpenType の組版：GDEF・GSUB・GPOS・OpenType の `kern`
- [ ] AAT の組版（ラテン文字・和文の分）：`morx` の非文脈・合字・文脈の副表・`kerx`（`ankr`）・Apple の形の `kern`・`trak`。
  状態機械の歩数の上限（ADR-29）
- [ ] 可変フォント（`wght`・`wdth`・`slnt`・`ital`・`opsz`・`font-variation-settings`。CFF2 は v1 の外。ADR-219 (1)）
- [ ] 太字・斜体・small-caps の合成（ADR-219 (7)）
- [ ] 字形の位置の寄せと曲線の粗さ（macOS の Chrome と同じ。ADR-219 (9)）
- [x] `white-space` のまとめの新しい値（`collapse`・`preserve nowrap` など。M2 は壊れた値。ADR-107 (5)。ADR-251）
- [ ] M6 の機能（`textPath`・双方向・縦書きなど）を含む文字は `NotYet` で断る（ADR-219 (13)(c)）。断りは、M6 の単位が m0 に入る時に外す
  （M5 の終わりを待たない。M5 の締めは、M6 の機能を使う文書を除いて測る。ADR-240 (2)）
- [ ] 字形ごとの上限と組版の上限（版に入る定数）。字形ごとの上限を超えた字形・壊れた字形は輪郭を空にして警告、組版の上限を
  超えたらそれ以上当てはめずに続ける（ADR-34）
- [ ] 試験用の AAT のフォントを作る（`gen-fonts`：写しを許すフォントに fontTools で `morx`・`kerx`・Apple の `kern`・`trak` を足す。
  作り方と出どころを `tests/fonts/` の一覧に書く。AAT の方式をすべてのターゲットのゴールデンで照らすため）
- [x] `FontSet`（`Arc` で共有するバイト列・索引・`FontLimits` と中止・選び方・総称の書体・代わりの並び・輪郭の表のない書体を
  数えない）・`FontKey`・報告（ADR-263）
- [ ] 組版（addressable character への位置の割り当て・塊・`text-anchor`・spacing・`textLength`・組版の方式の選び方（OpenType・
  AAT。ADR-36）・当てはめと上限・入れ子の lookup の積み上げ）・組版の手間の見積もり（木を作る前に、実際に組んで
  数える。ADR-219 (13)(a)）。位置の割り当て・塊・`text-anchor`・spacing・`textLength` は済み（ADR-250・ADR-266）
- [ ] 和文の横書きとラテン系（FR-TX-09・10）
- [x] 縦書き（`writing-mode` の vertical-*・sideways-*・tb・tb-rl）の rect・image の論理の大きさ（inline-size が高さになる組）を
  描く（M3 では `NotYet(WritingMode)`。単位 B の 2 回目のレビュー。ADR-251 (9)）
- [ ] Unicode の表の生成（`gen-unicode`）
- [ ] ファズの対象：フォントの各表・CFF・`morx`・`kerx`・組版

**完了条件**：文字の集まりで基準（ADR-219 (11)）を満たす（試験用のフォントと、手元の macOS のシステムのフォントの両方。
AAT だけの Times・Helvetica・Apple Chancery のカーニング、Courier などの `morx` の合字、SF の `trak` を含む）／New York の `trak` は、照らせる
Chrome の絵がないので `hb-shape` と照らす（ADR-219 (12)）／AAT の試験用のフォントは `hb-shape`・harfrust・resvg で照らし、
食い違えば `hb-shape` に合わせる（Chrome はウェブの書体の AAT の表を読まない。ADR-219 (13)(e)・ADR-234 (1)）／Kura の文字の
攻撃の例（6,000 字の塊・100 字の text × 400・1,000 字の text を use で 400 回・1 字の tspan × 1,000・1,000 字の text を
pattern・clipPath・mask の中身にして 3,000 回参照）を上限の内で描くか断る／壊れたフォントで panic しない／
文字の爆弾と計測の文 120 件（`sumie-testkit` の `text_bombs`）を 1 件ずつ、狙った上限か払いを 1 つだけ壊した写しで流し、その爆弾の試験が落ちる
（それまでは、爆弾が通ったことを安全の根拠にしない。ADR-256 (2)）／フォントのファズを各 1 時間

**依頼文**
> docs/roadmap.md の M5 を実装してください。最初に計画を出して承認を待ってください。見つからない字の描き方と
> 代わりのフォントの順は、resvg と Chrome の例を見せてから決めてください。

---

## M6　文字の残り

計画は承認済み（2026-12-23。ADR-240〜ADR-244）。始める条件は、M5 の締めでなく、要る単位ごとに決める（締めだけが M5 の締めを待つ。
ADR-240 (2)）。描き方は Chrome に合わせる。

- [ ] 照らし：Chrome の細かい値の測りと例の SVG（`tests/svg/m6-probe/`）、`shape-diff`・`ot-diff`・`layout-diff` の右から左と縦
- [x] 双方向（UAX #9。公式の試験）と、双方向・鏡の字・接続・縦の向きの表の生成（ADR-240 (5)・ADR-254）
- [x] `morx` の並べ替え・挿入の副表と、AAT の右から左（ADR-29・ADR-257）
- [ ] ヘブライ文字・アラビア文字の接続（ADR-14 (2)。OpenType の書体と、GeezaPro・Raanana などの AAT の書体の両方）。接続の
  あるほかの文字も断らずに組む（ADR-240 (6)）。組版の本体は済み（ADR-257・ADR-261・ADR-265）。右から左の字のある文を
  `text` で断らなくなるのは、右から左の並べ（次の行）が入ってから
- [ ] 右から左の並べ（位置で分かれる塊の囲み・見た目の順・`text-anchor`）と、`unicode-bidi` の `-webkit-` の別名（もとの値と同じ。
  ADR-240 (5)）
- [ ] `textPath`（`path` 属性・`side`・`startOffset`・あとに続く字。弧長の精度は倍率に依らない量で決める：根のユーザー単位に、
  参照先の path 自身と祖先の変形の拡大を掛けた座標系での誤差。木を作る段は倍率を知らないため。ADR-43・ADR-240 (3)(4)・ADR-244）
- [ ] `text-decoration`（線の太さ・途切れ・形。ADR-241）と、基準線の類（ADR-242）
- [ ] 縦書き（全部を v1 に入れる。最後に作る。ADR-240 (1)・ADR-243）
- [ ] filter の領域・プリミティブの領域・関数の長さの `vi`・`vb` を、縦書きの要素では縦の向きで解く

**完了条件**：文字の集まりの残りで基準を満たす（GeezaPro のアラビア文字の接続を含む。アラビア文字・ヘブライ文字・`textPath`・装飾・
縦書きの自作の例を、システムの書体で描く例に足す）／Kura の textPath の攻撃の例（拡大 10¹⁸・区間 2 万に 5,000 字・相対の命令の
積み重ね）を見積もりの内で描く（時間 ≤ 手間 × 2 ns）／Kura の互換の例 S6（区切りのない数の transform を持つ path へのふつうの
textPath）をかならず描く／文字の `Later` 5 つ（`TextPath`・`TextDecoration`・`Baseline`・`Direction`・`VerticalText`）と、
文字の種類の表の M6 の断りの印（`LATER_BIDI`）を返す所がなくなる／文字のない文書の
`render-v0.jsonl`・`estimate.jsonl` が 1 行も動かない／新しいファズの対象（双方向・弧長・縦の書体）を足し、長いファズを各 1 時間

**依頼文**
> docs/roadmap.md の M6 を実装してください。最初に計画を出して承認を待ってください。

---

## M7　Kura に入れる仕上げ

- [ ] 手間の係数の校正のし直し（1 単位 ≈ 1 ns。各マイルストーンの仮の校正をまとめ直す）と上限の既定値の校正
- [ ] NFR-10・A-02 を、Kura の設定の resvg と照らす（照合の集まりと実例の SVG。Kura の側の一覧は取り下げた。ADR-58 (3)・ADR-59・
  ADR-63 (1)）
- [ ] 版の凍結（`sumie-render/1`）とゴールデンの凍結（以後は追記だけ）
- [ ] 性能の計測と目標の確認（ADR-19）
- [ ] Kura がタイルで描くか全体で描くかを決め、形の段（`Tree::estimate`）の層の山の比べ方（いまは全体を 1 度に描く量。大きな
  キャンバスの全面の群は temp_bytes の近くで断る）を見直す（2026-11-27、ユーザーの判断。ADR-119 (2)）
- [ ] resvg・Chrome との差の記録（`docs/differences.md`。A-04・ADR-199 (4)）
- [ ] CSS の `calc()`・`var()`（カスタムプロパティ）・`attr()`（ADR-103 (5)(e)）と `@scope` を読む・当てる（M1 では壊れた値・飛ばすアットルールとして警告
  する。2026-11-23、ユーザーの判断。ADR-83 (3)）
- [ ] `offset`（Motion Path）と CSS の画像の層（根の背景のグラデーションと data: の画像・`mask-image` のグラデーションと画像・mask の層の
  位置・大きさ・繰り返し・合成）を描く（M3 では NotYet。2026-11-27、ユーザーの判断。ADR-113 (1)）
- [ ] `@supports` の知らないプロパティの名前を、版を固定した Chrome のプロパティの名前の表で照らす（M2 は偽。ADR-107 (4)(b)）
- [ ] M3 の単位 B で断ることにした CSS の互換：`-webkit-transform-origin-x`・`-y`・`-z`（M3 は直接書けば全体の言葉でも、変形を
  解けないとして断る。`all` が置いたものは transform-origin と同じ）、
  switch の子の `display: contents`（`NotYet(DisplayContents)`）、translate・rotate・scale の `calc()`（M3 は壊れた値）。
  前からの違いとして一覧にしたもの：use の影の木の中の `:host`・`:host()`・`:host-context()`（Chrome は use を主として当てる。
  M3 は当てない）、use・入れ子の svg の CSS の width・height と論理の大きさを子の `width: inherit` などが受け継ぐ形（Chrome は
  受け継ぐ。M3 は捨てる。単位 B の 4 回目のレビュー。M5 の単位 S で受け継ぐようにした：ADR-251 (9)）
- [ ] ファズ：全部の対象の時間の合計で 24 時間以上（文書の全体を描く対象は、そのうち 8 時間以上）
- [ ] Kura に渡す口の確定と、Kura の側の変更の案（`docs/kura-integration.md`：Kura の今の SVG の呼び出しの一覧と、そのすべての
  置き換え先の口。Kura のリポジトリには書かない）
- [ ] M3 から移した項（ADR-197 (2)）：細い線の曲線の破線を Chrome と同じに、曲線のまま破線に切ってから、切った曲線ごとに細い線として平らにする（今は細い線の
  折れ線に破線を置くので、短い破線の弦が曲線からずれる。試しで最大 133。ADR-184 (4)(b)・ADR-186 (6)(b)）
- [ ] M3 から移した項（ADR-197 (2)）：Chrome がタイルの境で切る不透明で黒でない色の細い線を、寄せる式と src-over の式のどちらで重ねるかの規則を画素から
  解いて合わせる（切った端の位置の端数に依る。今は寄せる式だけで、乗算済みで ±1〜2。ADR-187 (5)(b)）
- [ ] M3 から移した項（ADR-197 (2)）：細い線の端の延び・長さ 0 の部分パスの横の区間・平坦化の点を、Chrome と同じにタイルごとにタイルの中の座標で求めて
  f32 に丸める（今は全体の座標で丸めるので、1/64 画素の整数が 1 違う所で最大 3〜4。大きなキャンバスの曲線ほど離れる。ADR-188 (4)(a)）
- [ ] M3 から移した項（ADR-197 (2)）：Chrome と同じに clip の矩形で細い線の区間を切る（切った端から 16.16 の傾きを求める。今はタイルの矩形だけで切り、
  clip の中の長い線で最大 3。mask・層の矩形で切るかもまとめて照らす。ADR-188 (4)(b)）
- [ ] M3 から移した項（ADR-197 (2)）：ユーザー単位の座標が大きい文書の細い線の破線の部分の端と弧の点を Chrome と同じにする（Chrome はユーザー単位の f32 で
  求めているらしい。原点 400 万の `4.3 3.3` の破線で最大 48、原点 100 万の弧で最大 28。まず原因を画素で確かめる。ADR-189 (2)）
- [ ] M3 から移した項（ADR-197 (2)）：pathLength のある細い線の長さの測り方を Chrome と合わせる（今は f64 の長さか、それを 1 ＋ 1/64 倍を超えて上回る細い線の
  歩きの長さ。半径 3 画素ほどより小さな円で Chrome とまだ違う。ADR-188 (3)・ADR-189 (1)）
- [ ] M3 から移した項（ADR-197 (2)）：参照の輪の切り方を Chrome と同じにする（文書の順の深さ優先の歩きの後ろ辺だけを切る。use・clip・mask・filter・pattern・
  marker の輪をまとめて Chrome で照らしてから refs の `remove_cycles` を変える。clip・mask の輪の既知の差（ADR-123 (7)）と入れ子の
  marker の段の数の差。2026-11-29、ユーザーの判断。ADR-164 (2)）
- [ ] M3 から移した項（ADR-197 (2)）：入れ物（g・a・switch・use・svg・symbol・text）の transform-box（view-box でない参照の箱。子孫の外接矩形を求める前の歩きが要る。
  M3 は `NotYet`（TransformBox）。図形は描く。ADR-166 (3)）と、線のある non-scaling-stroke の図形の stroke-box・border-box（Chrome の規則を
  照らしてから。ADR-167 (4)）と、3 次元の関数を含む transform の並びの中の割合を参照の箱で解く図形（4 × 4 で割合の係数を求めて解く。ADR-168 (4)）
- [ ] M3 から移した項（ADR-197 (2)）：要素自身の clip-path・mask で表示の領域で切らない入れ子の svg・symbol の中の、効果を作る子孫を外の表示の領域で切る（子孫の群を
  開く前に切り取りの群で包む。M3 は `NotYet`（Viewport）。ADR-167 (2)）。`overflow: inherit` とまとめと overflow-x の食い違う書き方を
  親の計算した overflow-x とカスケードの勝ち負けで解く（M3 は `NotYet`（Viewport）。marker の inherit の親が g・根の svg・文書に置いた symbol・
  pattern・display: contents の svg の形（ADR-158 (5)・ADR-169 (5)）もまとめて。ADR-167 (1)）。use に書いて読めない width・height の
  切らない形（Chrome は値で描き方が違う。M3 は `NotYet`（Viewport）。ADR-169 (2)）
- [ ] M3 から移した項（ADR-197 (2)）：不透明度の畳みの Chrome との差：自分の塗りが none でない line（Chrome は塗りと線の両方とみなして畳まない）、行き先の効かない
  clip-path の群の外の群（Chrome は畳む）、表示の領域で切る svg の中の畳まない層の丸め（段の数で積もる。7 段で 3）（ADR-169 (5)・ADR-171 (4)）
- [ ] M3 から移した項（ADR-197 (2)）：画像（C7。ADR-172）：計画の段 0 の画素を木と共有するか見える範囲に切る（今は写す。描く段は木を借りない）・transform-box の要る画像（今は `NotYet`）・画素ごとの写しと前もって縮める手間の係数の校正・slice の前もって縮める丸めの 1 列 ±8 と 45° の内側の 3% の差（既知の差）・1/16 の境目でずれる残りの形（不透明度の層・viewBox で 2 倍した meet など：最大 7〜11。ADR-173・ADR-175）・変形を重ねた形（use の x・y と transform、入れ子の svg の viewBox、g の translate の中の画像など）のラスターのタイルの原点の丸め（Chrome は原点を行列のいちばん外で足す：最大 15。ADR-177 (3)）と clip-path で切った画像の歩みの始め（Chrome は clip の全部覆われた最初の列から歩み直す。矩形は最大 15、円などの反エイリアスの clip は中の画素も変わり最大 23：丸く切ったアイコンでよく出る）（ADR-176 (5)・ADR-178 (5)）・画像の縁の部分の被覆の ±1（Chrome は画像の塗りの縁を別の式で混ぜる）・回す画像の歩みとラスターのタイルの関わり（未確認）・照らしの窓の大きさとラスターのタイルの大きさ（800×600 以上で 256。ほかは未確認）（ADR-175・ADR-176）・照合の道具が外を指す画像の文書を外す範囲（参照されない defs・display:none の中の画像でも外す。道具だけ）・SVG の transform 属性の数をすべて f32 で読むか（Chrome は f32。今は rotate の角度だけ f32。画像に限らずすべての図形の値に効くのでユーザーが決める。ADR-179 (2)）・デコーダの `Invalid` と `Unsupported` の分け方（照合の道具のデコーダは PNG・JPEG・GIF の頭でない中身を `Unsupported` にして文書全体を断る。Kura のデコーダと合わせて M7 で決める。ADR-181 (5)）・照合の道具のデコーダの gAMA・iCCP・EXIF の向き（Chrome は直す。道具だけ。Kura のデコーダの扱いと合わせて決める。ADR-179 (5)）
- [ ] M3 から移した項（ADR-197 (2)）：型紙（marker・pattern の中身）の non-scaling-stroke の付けた要素の strokeWidth の marker（M3 は `NotYet`）を、marker・pattern の
  要素の置き場所の CTM（defs と display: none の要素自身の transform を除く祖先の変形）で割って描く。mask の中身の non-scaling-stroke
  （線と marker。M3 は参照する要素の変形込みで割る：Chrome は mask の要素の置き場所の CTM）も同じ形で直す（ADR-164 (1)・ADR-165 (3)）
- [ ] M4 の E2 の締めから移した項（ADR-248 (4)）：filter の照らしで見つかった前からの差 14（等倍の画像の 1/16 画素のずれ・8 ビットに置く丸めの向き・片側だけの arithmetic・
  折り返しのあとの端数のずらし・marker の中身の箱・transform の数の f32・領域の外の feTile・とても長い pattern のタイル・`use` の中身の
  `clip-path`・`mask` の inherit・縮む面の縁・中身の空の群の中の filter・大きさ 0 のものの箱と部分領域・画像の feImage を次の段が直に読む形）を、直すか既知の差にするかを決める。
  最後の 1 つは**ユーザーに問う**（いまは既知の差。合わせるなら層の描き方・見積もり・範囲の 3 か所の仕事で、縮めた画像はいまの
  sumie のほうが滑らかに見える。ADR-248 (3)(b)）

**完了条件**：requirements.md の A-01〜A-09

**依頼文**
> docs/roadmap.md の M7 を実装してください。最初に計画を出して承認を待ってください。版を凍結する前に、resvg・
> Chrome との差の一覧を見せてください。

---

## 案　補助のクレート（Kura のほかでも使いやすくする）

2026-12-23、ユーザーの求めで足した案。まだ決定ではなく、M7 までの完了条件にも v1 の範囲にも入らない。始められるのは文字を描ける
ようになる M5 のあとで、M6・M7 との順は始める前に決める。

ねらい：個人のほかのプロジェクトから、数行で SVG を画像にできるようにする。`crates/sumie` は小さいまま（本番の依存は `libm` だけ、
ファイルを開かない、フォントを探さない）にし、外に触る仕事はすべて別のクレート（仮の名前 `sumie-easy`）に置く。

- [ ] 1 回で描く関数：SVG のバイト列と大きさから、読む・木を作る・計画・描くをまとめて行い、RGBA8 と報告を返す。上限の既定値を持つ
- [ ] 書体集め：システムのフォントと、指定したフォルダのフォントを集めて `FontSet` を作る。並びの順を決める（文字のある SVG の値は
  集まり全体に依るので、システムのフォントを使うと機械ごとに絵が変わりうることを文書に書く）
- [ ] 画像の読み書き：SVG の中の PNG・JPEG などのデコーダと、PNG への書き出し
- [ ] 使い方の例と、最小の README
- [ ] WebAssembly で本体が組み立てられ、同じ画素になるかの確かめ（未確認。D1 の対象のターゲットに足すかは別に決める）

始める前に決めること：クレートの名前／置き場所（この workspace の中か別のリポジトリか）／足す依存（フォント探しとデコーダ。
理由を書いてユーザーに聞く）／D1・D2 をどこまで約束するか

**完了条件（案）**：ほかのプロジェクトから git の rev を固定した依存で取り込み、文字と画像のある SVG を数行で PNG にできる／
`scripts/check-deps.sh` が通り、`crates/sumie` の依存が `libm` だけのまま

**依頼文**
> docs/roadmap.md の「案　補助のクレート」の計画を出してください。始める前に決めることを、推奨を添えて先に質問してください。
