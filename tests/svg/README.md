# 自作の試験の SVG

このリポジトリのために書いた SVG（ライセンスはリポジトリと同じ MIT OR Apache-2.0）。ゴールデンの入力にも使う
（`crates/sumie/goldens/README.md`）。取り込んだ照合の集まりは `corpus/`（出どころつき）。

| フォルダ | 中身 |
|---|---|
| `m0/` | 照合の道具を試す小さな例（大きさの決め方：width・height・viewBox だけ・どちらもない。`emoji.svg` は Kura の設定の resvg が絵文字を描かないことの確かめ（ADR-56 (2)。`sumie-tools` の無視にしてある試験 `emoji_is_not_drawn_by_resvg`）） |
| `m1-probe/`・`m2-probe/` | M1・M2 の範囲を決めた照らし（`sumie-tools probe --set m1`・`--set m2` が書く。表は各フォルダの `README.md`） |
| `m3-probe/` | M3 の描き方を決める照らし（`sumie-tools probe --set m3` が書く。表は `README.md`、読み取りは `FINDINGS.md`。ADR-113 (9)） |
| `m3/` | M3 の実装の端の場合（手で書いたもの。群：隔て・不透明度の中の混ぜ方・根の不透明度と背景・plus-lighter・不透明度 0 など）。照合の関門（`compare-sumie`）とゴールデンの入力 |
