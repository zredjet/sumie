# Unicode の表

このフォルダの `tables.rs`・`DIGESTS.txt`・`testdata/` は、Unicode の文字のデータベース（UCD）**18.0.0** から
`sumie-tools` の `gen-unicode` が作る。手で変えない。

## 出どころとライセンス

- 元のデータ：`https://www.unicode.org/Public/18.0.0/ucd/` の 14 ファイル（名前と SHA-256 は `DIGESTS.txt` の `source` の行。
  取った日は 2026-12-22）。リポジトリには入れない（git の外の `local/unicode-18.0.0/` に、同じ並びのフォルダで置く）
- ライセンス：Unicode License v3（SPDX は `Unicode-3.0`。全文は [`LICENSE-UNICODE`](LICENSE-UNICODE)）。リポジトリのほかの所の MIT・Apache-2.0 とは
  別で、表（`tables.rs`）と試験の抜き出し（`testdata/`）に掛かる。**表を組み込んだものを配るときは、この著作権の表示と許諾の文を
  添える**（添えた文書の中でもよい）
- コード（`tables.rs` のほかの `.rs`）は、仕様（UAX #15・#24・#29・#44、Unicode の本文 §3.11・§3.12）から書いた。ICU・HarfBuzz などのコードは使っていない

## 作り方と照らし方

```bash
cargo run -p sumie-tools --release -- gen-unicode --ucd local/unicode-18.0.0
```

```bash
cargo run -p sumie-tools --release -- gen-unicode --check --ucd local/unicode-18.0.0
```

1 つ目は、元のデータの SHA-256 と形を確かめてから 4 つのファイルを書く。2 つ目は何も書かず、次を確かめる（組み込んだライブラリを
見るので、書いたあとに組み直して流す）：

- 作り直したものが、コミットしたものと同じ
- 全部の字（1,112,064）の属性が、元のデータを別に読んだものと同じ
- 公式の試験 `GraphemeBreakTest.txt` の全件と、`NormalizationTest.txt` の全件（NFC・NFD の分）に合う。部 1 に載らない字は変わらない

どちらも手で流す（元のデータがリポジトリにないので CI では流せない）。CI では `tests.rs` が、書いたファイルの BLAKE3 と、全部の字の属性の
ダイジェスト（`DIGESTS.txt` の `output`・`properties` の行）、`testdata/` の試験を照らす。

## 版を上げるとき

1. 新しい版のファイルを `local/unicode-<版>/` に取り、`gen_unicode.rs` の `VERSION` と `SOURCES` を直す
2. UAX #15・#24・#29・#44 の改訂の節を読み、規則の変わった所を直す（18.0.0 では #29 の GB9c が変わった）
3. 上の 2 つの命令を流す。形の知らない行・増えた属性の値・上限を超えた数は、誤りで止まる
4. 字形が変わりうるので、版（`sumie-render/<N>`）を上げる（`docs/determinism.md` §8）

## 持つもの・持たないもの

持つ属性は `docs/architecture.md` §7.2 の一覧。双方向（UAX #9）は「右から左の字か」の印だけで、アラビア文字の接続・縦書きの向きは持たない
（M6）。互換の分解（NFKC・NFKD）と小文字への写しは、使う所がないので持たない。
