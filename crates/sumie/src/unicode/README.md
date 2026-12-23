# Unicode の表

このフォルダの `tables.rs`・`DIGESTS.txt`・`testdata/` は、Unicode の文字のデータベース（UCD）**18.0.0** から
`sumie-tools` の `gen-unicode` が作る。手で変えない。

## 出どころとライセンス

- 元のデータ：`https://www.unicode.org/Public/18.0.0/ucd/` の 20 ファイル（名前と SHA-256 は `DIGESTS.txt` の `source` の行。
  取った日は 2026-12-22。双方向・接続・縦書きの 6 つは 2026-12-23）。リポジトリには入れない（git の外の `local/unicode-18.0.0/` に、同じ並びのフォルダで置く）
- ライセンス：Unicode License v3（SPDX は `Unicode-3.0`。全文は [`LICENSE-UNICODE`](LICENSE-UNICODE)）。リポジトリのほかの所の MIT・Apache-2.0 とは
  別で、表（`tables.rs`）と試験の抜き出し（`testdata/`）に掛かる。**表を組み込んだものを配るときは、この著作権の表示と許諾の文を
  添える**（添えた文書の中でもよい）。`crates/sumie/Cargo.toml` の `license` は `(MIT OR Apache-2.0) AND Unicode-3.0`
- コード（`tables.rs` のほかの `.rs`）は、仕様（UAX #9・#15・#24・#29・#44・#50、Unicode の本文 §3.11・§3.12・§9.2）から書いた。ICU・HarfBuzz などのコードは使っていない

## 作り方と照らし方

```bash
cargo run -p sumie-tools --release -- gen-unicode --ucd local/unicode-18.0.0
```

```bash
cargo run -p sumie-tools --release -- gen-unicode --check --ucd local/unicode-18.0.0
```

1 つ目は、元のデータの SHA-256 と形を確かめてから 5 つのファイルを書く。2 つ目は何も書かず、次を確かめる（組み込んだライブラリを
見るので、書いたあとに組み直して流す）：

- 作り直したものが、コミットしたものと同じ
- 全部の字（1,112,064）の属性が、読んだ元のデータと同じ（表への詰め方と引き方の照らし。元のデータの読みは、作る道と共通）
- 公式の試験 `GraphemeBreakTest.txt` の全件と、`NormalizationTest.txt` の全件（NFC・NFD の分）に合う。部 1 に載らない字は変わらない
- 双方向の公式の試験 `BidiTest.txt`（種類の並びを、種類ごとに決めた字に直す）と `BidiCharacterTest.txt` の全件に、段・段落の段・見た目の順が合う

元のデータの読みの取り違えは、書く前に、元のデータの中の別の欄とで照らす：双方向の種類（UnicodeData.txt と DerivedBidiClass.txt）・
合成の除外（UAX #15 の決めから求めたものと DerivedNormalizationProps.txt）・大文字・小文字・語頭の大文字（写しのある字と
DerivedCoreProperties.txt の Changes_When_Uppercased・Changes_When_Lowercased・Changes_When_Titlecased）・鏡の字を持つ字（BidiMirroring.txt と
UnicodeData.txt の Bidi_Mirrored）・接続の種類（DerivedJoiningType.txt と ArabicShaping.txt）。対の括弧は BidiBrackets.txt を読まずに鏡の字と
種類から導き、互いに相手を指すことと、正準に同じ組が 1 つだけなことを確かめる。区切り・分解・合成・双方向は公式の試験が見る。
種類・文字の種類・見えない字・縦書きの向きは `tests.rs` の例だけなので、版を上げるときは行の形の変わりを見る。

どちらも手で流す（元のデータがリポジトリにないので CI では流せない）。CI では `tests.rs` が、書いたファイルの BLAKE3 と、全部の字の属性の
ダイジェスト（`DIGESTS.txt` の `output`・`properties` の行）、`testdata/` の試験を照らす。

## 版を上げるとき

1. 新しい版のファイルを `local/unicode-<版>/` に取り、`gen_unicode.rs` の `VERSION` と `SOURCES` を直す
2. UAX #9・#15・#24・#29・#44・#50 の改訂の節を読み、規則の変わった所を直す（18.0.0 では #29 の GB9c が変わった）
3. 上の 2 つの命令を流す。形の知らない行・増えた属性の値・上限を超えた数は、誤りで止まる
4. 字形が変わりうるので、版（`sumie-render/<N>`）を上げる（`docs/determinism.md` §8）

## 持つもの・持たないもの

持つ属性は `docs/architecture.md` §7.2 の一覧。接続の組（Joining_Group）は、シリア文字の形を選ぶのに要る 2 つだけを、接続の種類の中に持つ。
互換の分解（NFKC・NFKD）は、使う所がないので持たない。
