# ゴールデン

determinism.md §10。入力と画素のダイジェストを版つきで凍結した行。全ターゲットで同じファイルを照らす
（`cargo test -p sumie --test golden`、組版は `--test golden_shape`）。

| ファイル | 中身 | 書き換え |
|---|---|---|
| `render-v<N>.jsonl` | 版 `sumie-render/<N>` の描いた結果（D1） | 凍結した版は**追記だけ**（`scripts/check-goldens-append-only.sh`）。版 0 は今の版が 0 の間（M7 まで）作り直してよい（ADR-20。作り直すときはコミットを分け、差の一覧を付ける）。今の版が 1 以上になったら、版 0 も古い版として凍結する（ADR-56 (3)）。版 0 の作り直しは、版を上げる前に main に入れる（同じ枝で作り直してから版を上げると、main との比べで「古い版を変えた」になる）。今の版より古い版のファイルは追記もしない（ADR-51 (5)） |
| `shape-v<N>.jsonl` | 組版の結果（D1。字形の番号と位置の整数。画素が動いたときに、組版か塗りかを見分ける） | `render-v<N>.jsonl` と同じ |
| `estimate.jsonl` | 見積もりと警告の並び（D2。ADR-33） | rev ごとに作り直してよい |

`render-v<N>.jsonl` の 1 行（鍵はこの順。値は文字列か整数。行のバイトは正規の形＝`sumie_testkit::jsonl::Line` で読み直して
書くと同じ。ファイルは改行で終わり、CR を持たない）：

| 鍵 | 中身 |
|---|---|
| `name` | 例の名前（ファイルの中で重ならない。中身を変えたいときは新しい名前の例を足す） |
| `input` | 入力の SVG のバイト列の BLAKE3（小文字の 16 進 64 桁）。行は入力をこのダイジェストで指す |
| `path` | 入力の場所の手がかり（workspace の根からの相対の道。`tests/svg/` か `corpus/` の下。`..` なし）。照らすときはダイジェストで引くので、入力を動かしても古い行は壊れない |
| `fonts` | 渡したフォントの鍵（`tests/fonts/` の下のファイルの BLAKE3）の並びを `,` でつないだもの（なければ空）。文字のある文書の行を作るときは、`tests/fonts/` の下の書体の全部を、道の順に渡す。照らすときは行に書いた並びを渡すので、書体を足しても古い行は変わらない |
| `decoder` | 画像のデコーダの識別子（なければ空） |
| `style` | 読みの設定（architecture.md §3 の `StyleDefaults`）。既定（`StyleDefaults::USVG`）なら `default`、ほかは正規の並びの BLAKE3（並べ方は、既定でない設定の行を初めて足すときに決めてここに書く。欄の全部を入れる：言語ごとの代わりの並び 4 本（`fallback_ja`・`fallback_zh_hans`・`fallback_zh_hant`・`fallback_ko`）と、`generic` の `math` も） |
| `scale` | 倍率（正規の 10 進の字句：`1`・`0.5`。符号・指数・末尾の 0 なし） |
| `region` | 範囲（`x,y,w,h`。正規の 10 進。w・h は 1 以上で、`width`・`height` と同じ。全体なら空） |
| `width`・`height` | 画素の大きさ |
| `pixels` | 画素の BLAKE3。入力のバイト列は、幅・高さをそれぞれ u32 のリトルエンディアン（計 8 バイト）、続けて行を詰めた RGBA8 乗算済み |
| `report` | 版に入る報告（使ったフォントの鍵と書体の番号・見つからなかった文字・デコーダの識別子）の BLAKE3。並べ方：使ったフォントの数（u32 LE）と、フォントごとに鍵 32 バイトと書体の番号（u32 LE。フォントの集まりに登録した順）、見つからなかった文字の数（u32 LE）と、文字ごとに符号位置（u32 LE。小さい順）と数（u64 LE）、デコーダの識別子のバイト数（u32 LE）とバイト列。どれもなければ 12 バイトの 0（M2 で決めた。デコーダは M3、フォントと文字は M5 で中身が入った） |

今の版の行が指す入力（`tests/svg/`・`corpus/`）とフォント（`tests/fonts/`）は消さない・中身を変えない（消すときは版を上げて、
新しい版のファイルから外す）。`goldens/` には `.jsonl` と README.md だけを置く。

両方の枝が同じ版のファイルに追記したら、rebase で自分の行を後ろへ回す。合わせのコミットを作るなら、main の行を先に、枝の行を後ろに置き、
どちらの行も全部残す（見張りは、すべての親と比べる）。両方が追記した版を合わせるコミットで、版も一緒に上げない（合わせてから、別のコミットで上げる）。枝だけが追記した版を main が追い越したら（枝が版を上げたあとで、
main が古い版に追記したときも）、どう合わせても通らないので、rebase して今の版のファイルに足す。

照らすのは今の版のファイルだけ。古い版のファイルは形だけを確かめ（入力を引かない）、凍結したら変えない
（`check-goldens-append-only.sh`）。古い版の例の名前は、すべて次の版のファイルにもある（版を上げたら全部の例を描き
直す。ADR-41 (7)）。

`shape-v<N>.jsonl` の 1 行（M5 の単位 H。鍵はこの順。行のバイトは正規の形）。組む入力を全部持ち、`cargo test -p sumie --test golden_shape` が
行だけから組み直して照らす（どの書体も `tests/fonts/` のもの）：

| 鍵 | 中身 |
|---|---|
| `name` | 例の名前（ファイルの中で重ならない） |
| `fonts` | 書体のファイルの BLAKE3 を、集まりに入れる順に `,` でつないだもの |
| `fallback` | いつもの代わりの並び（家の名前を `,` でつないだもの。なければ空。言語ごとの並びは空） |
| `spans` | `text` の中身。値の組 1 つを `鍵=値` の `;` つなぎにし、組と組は `/` でつなぐ。鍵は `font`（家の名前を `,` で）・`size`・`weight`・`stretch`・`italic`・`lang`・`caps`・`trim`・`features`・`axes`（どちらも `名前 値` を `,` で）・`proportional`・`letter-spacing`・`no-synthesis`（合成を止めるものの番号を空白で）・`placed`・`apart`・`turned`（段の偶奇が前の字と替わる字。どれも字の番号を空白で）・`seams`（`unicode-bidi` の付いた要素の境の字の番号を空白で。後ろに `x` を付けたものは、つながりの形も切れる）・`variants`・`kerning`・`rendering`・`adjust`（寸法と値）・`text`（字の 16 進を空白で）。書いていない鍵は初めの値。`whole`（文字の種類と `ltr`・`rtl`）があれば、文を 1 つの区切りとして、その向きで組む照らしの口（`fuzzing::shape_run`）で組み、ほかの鍵は `features`・`before`・`after`（前と後ろの字。`text` と同じ書き方）・`text` だけを読む。番号の意味は `sumie::fuzzing` の `ItemSpan`・`ItemValues` |
| `runs`・`glyphs` | 続けて描く並びの数と、字形の数 |
| `shape` | 並びと字形の BLAKE3。どれもリトルエンディアンで、並びの数（u32）、並びごとに始まり・終わりの字・書体・座標・値の組・印・1 em（u32）・倍率・`trak` の量（f64 のビット）、字形の数（u32）、字形ごとに並び・番号・旗・まとまり・もとの字・`trak` を足す回数・送り x・y・ずれ x・y（i64）。`whole` の行は、並びの数が 1 で並びの欄がなく、字形の欄は番号・まとまり・送り・ずれのほかが 0 |

版 0 の間は、組みを変えたら `cargo test -p sumie --test golden_shape -- --ignored regenerate_shapes` で作り直し、直しとは別のコミットに、変わった
行の一覧を付けて入れる（`render-v0.jsonl` と同じ。determinism.md §8.3）。例の一覧は `tests/golden_shape.rs` の `cases` で、ファイルと同じ名前・同じ順
（試験が照らす）。版 1 からは後ろに足すだけ。

`estimate.jsonl` の 1 行（D2。ADR-63 (4)。鍵はこの順で、値はすべて文字列。行のバイトは正規の形）：

| 鍵 | 中身 |
|---|---|
| `name` | 入力の道（workspace の根からの相対）。文字のある文書は、フォントを渡さない行（文字を断る）のほかに、`tests/fonts/` の下の書体の全部を道の順に渡した行を持つ（名前の終わりに `#fonts` を付ける） |
| `input` | 入力の SVG のバイト列の BLAKE3 |
| `parse` | 既定の設定（`ParseOptions::DEFAULT`）の `estimate_parse` の結果：`ok 手間 山 持ち続ける量` か `err 誤り`（誤りは `Debug` の字句。`parse` も同じ誤りを返す） |
| `build` | `estimate_build` の結果（同じ書き方。読めなければ `-`） |
| `report` | 警告（`w 種類 位置` を位置の順）と読まなかった参照（`u 中身の 16 進 位置`）と使ったフォント（`f 鍵の 16 進 書体の番号`）と見つからなかった文字（`m 符号位置の 16 進 数`）の行の数と、行をつないだものの BLAKE3（木を作れたら木の報告：木を作る段の警告を含む。作れなければ文書の報告。ADR-182 (1)） |
| `needs` | 要るもの（文字・ラスターの画像・SVG の画像を `0`・`1` で） |
| `size` | `Document::size`（Rust の `{}` の字句で `幅 高さ`）か、中身で決まるなら `content` |
| `tree` | `build` の結果：`ok 幅 高さ`（`Tree::size`）か `err 誤り`（NotYet は木を作る段で決まる。読めなければ `-`） |
| `render` | 倍率 1・既定の上限の `Tree::estimate`：`ok 計画の手間 山 持ち続ける量 描く手間 一時の量` か `err 誤り`（木がなければ `-`） |
| `region` | 計画の左上の 64 × 64（キャンバスの内）の `Plan::estimate_region`：`ok 手間 山 0` か `err 誤り`（計画がなければ `-`） |

入れる入力は `tests/svg/` のすべてと、`corpus/` のうち BLAKE3 の頭の 16 進が 0・1・2 のもの（3/16）。全ターゲット
（debug・release・`target-cpu=native`・x86_64）で `cargo test -p sumie --test golden` が照らす。見積もりの式・警告・誤りの
変わる rev では `cargo test -p sumie --test golden -- --ignored regenerate_estimates` で作り直し、同じコミットに入れる。
