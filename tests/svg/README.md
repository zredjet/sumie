# 自作の試験の SVG

このリポジトリのために書いた SVG（ライセンスはリポジトリと同じ MIT OR Apache-2.0）。ゴールデンの入力にも使う
（`crates/sumie/goldens/README.md`）。取り込んだ照合の集まりは `corpus/`（出どころつき）。

| フォルダ | 中身 |
|---|---|
| `m0/` | 照合の道具を試す小さな例（大きさの決め方：width・height・viewBox だけ・どちらもない。`emoji.svg` は Kura の設定の resvg が絵文字を描かないことの確かめ（ADR-56 (2)。`sumie-tools` の無視にしてある試験 `emoji_is_not_drawn_by_resvg`）） |
| `m1-probe/`・`m2-probe/` | M1・M2 の範囲を決めた照らし（`sumie-tools probe --set m1`・`--set m2` が書く。表は各フォルダの `README.md`） |
| `m3-probe/` | M3 の描き方を決める照らし（`sumie-tools probe --set m3` が書く。表は `README.md`、読み取りは `FINDINGS.md`。ADR-113 (9)） |
| `m3/` | M3 の実装の端の場合（手で書いたもの。群：隔て・不透明度の中の混ぜ方・根の不透明度と背景・plus-lighter・不透明度 0 など、細い線のタイル、画像）と、機能を組み合わせた例（グラデーション・pattern・clip と mask・marker・層と混ぜ方・入れ子の svg と symbol の切り取り。600 × 520 のものは 256 のタイルの継ぎ目をまたぐ）。照合の関門（`compare-sumie`）とゴールデンの入力（全体と、範囲の行：右下の 4 分の 1・1 画素の列） |
| `m4-probe/` | M4（filter）の描き方を決める照らし（`sumie-tools probe --set m4` が書く。表は `README.md`。共有のメモの m4-plan.md §7 の B 群・ADR-197） |
| `m4/` | M4（filter）の実装の端の場合（手で書いたもの。`d2a/`：源を filter の領域で切らない・根と入れ子の svg の filter の座標系（ADR-205 (3)(4)）、`local/`：回転・斜めの下の局所の面（ADR-198 (4)(a)。filter のない同じ絵の `*-nofilter`・`*_nofx`・`nss-*-n`（`nss-*-f` は回した filter の中の non-scaling-stroke の線）と、利用者の座標が大きいもの・極端な斜め・逆にできない変形も。`r3-*` は単位 D2b1 の 3 回目のレビューの照らし。端数と整数の feOffset の回したもの `rot37-*`）。`d2a/thin-lines-across-tiles.svg` は filter の中の細い線がタイルの継ぎ目とキャンバスの端をまたぐもの（B17）、`d2a/offset-far-inside-box.svg`・`offset-from-beyond-box.svg` は幾何の決まった箱（±2²² 画素）の内と外の中身を大きな feOffset で戻すもの（外は描かない既知の差。ADR-206 (4)(h)）、`e1/` は色のプリミティブ（M4 の単位 E1a。ADR-207）：feColorMatrix の種類（sRGB と linearRGB）・feComponentTransfer の関数（α も）・CSS の色の関数・色の段の連鎖（feOffset・入り 1 つの feMerge・ぼかしを挟むもの、空間をまたぐもの、feFlood が元のもの）・feMerge の層・回した群の連鎖（局所の面）・透明を色にする行列と転送・端の値（数の違う行列・値のない saturate・知らない type・f32 の積みの境・f32 の外の数）・連鎖の深さの上限（`deep-chain.svg`：40 段と CSS の 34 の関数。ADR-207 (13)）・段の切る矩形の外の画素（`level-crop.svg`：前の段の部分領域で切れた所を透明を塗る段が読む回した群。ADR-207 (7)）・url の filter のあとの CSS の関数（`post-space.svg`：その filter の結果の色の空間で末に続くもの。feFlood が最後のもの・領域の外へ広がる blur()・2 つの url の並び・回した群と斜め。ADR-207 (17)）、`marker-filter-opacity.svg` は opacity < 1 の marker の要素のぼかし（Chrome は一部しか描かない既知の差。ADR-206 (4)(a)）、ほかは pattern のタイルの中身の filter：窓が格子の端をまたぐタイル・回した pattern・タイルの中の回した filter、marker の中身の filter・marker の要素自身の filter・回した filter の群の中の marker・pattern の中の marker の filter。600 × 520 のものは 256 のタイルの継ぎ目をまたぐ。M4 の単位 D2b2）。照合の関門（`compare-sumie`）とゴールデンの入力（全体と、範囲の行：右下の 4 分の 1・1 画素の列） |
