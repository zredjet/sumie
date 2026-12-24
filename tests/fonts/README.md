# 試験用のフォント

写しを許すライセンスのものだけを置く。ライブラリの本番には入らない（試験と照合だけが読む）。macOS のシステムの書体は置かない。

## `resvg/`：resvg 0.48.1 の試験の書体

- 出どころ：GitHub の `linebender/resvg`、tag `v0.48.1`（コミット `68b14c4c3bccdb60344c777406486b54c36ec1a4`）の `crates/resvg/tests/fonts/`。
  2026-12-22 に、書体とライセンスと説明（`resvg/README.md`。部分集合の作り方）だけを取り、1 つずつ git の blob の値と照らした。
  **どのファイルも変えていない**（git が改行を変えないように、`tests/fonts/.gitattributes` で `-text` にしてある）。ユーザーの承認：2026-12-22
  （大きさとライセンスの一覧を見せて）
- 34 ファイルのうち 29 を置く（書体 18・ライセンス 10・説明 1）。置かないもの：Twitter Color Emoji（書体とライセンス）と、Noto Color Emoji の
  2 書体とライセンス（付いている文と出どころの説明が食い違う）。輪郭のない書体の試験は、組み立て器（`sumie-testkit` の `font_gen`）の書体でする
- Apache 2.0 の書体は CFF-and-SBIX と Yellowtail。`CFF-and-SBIX-LICENSE-APACHE.txt` は告知（Copyright 2019 Simon Cozens. All rights reserved.
  Apache License, Version 2.0）だけなので、**全文は `Yellowtail-LICENSE-Apache2.txt`** を見る
- OFL 1.1 の書体は、そのもの単独で売らず、著作権とライセンスの文を添えて配る。予約名を持つのは Source Sans Pro（「Source」）だけで、変えずに置く

| ファイル | バイト | ライセンス | 著作権（書体の中の表示） | 中身 | SHA-256 |
|---|---|---|---|---|---|
| `Amiri-Regular.ttf` | 536,984 | OFL 1.1（`Amiri-LICENSE-OFL.txt`） | Copyright (c) 2010-2016, Khaled Hosny <khaledhosny@eglug.org>. Portions copyright (c) 2010, Sebastian Kosch <sebastian@aldusleaf.org>. | アラビア文字とラテン文字 | `f3615b08cc3d78409474c28ed7c9e0fb5cc42435e12080a385e1a4163ab46708` |
| `CFF-and-SBIX.otf` | 38,872 | Apache 2.0（告知 `CFF-and-SBIX-LICENSE-APACHE.txt`・全文 `Yellowtail-LICENSE-Apache2.txt`） | （書体の中になし。告知の文に Copyright 2019 Simon Cozens. All rights reserved.） | A・B だけの小さな試験の書体。CFF の輪郭と、A の絵（sbix） | `f717b87deba80a58bca6d47b90c179ac24820e10c4c02156a8e8d0978aab1122` |
| `MPLUS1p-Regular.ttf` | 1,754,732 | OFL 1.1（`MPLUS1p-LICENSE-OFL.txt`） | Copyright 2016 The M+ Project Authors. | 和文（縦書きの字形つき） | `c6a5f15dcbce870497c580de7fa578a75eb8846d2b5603a65eb8fb69ab949892` |
| `NotoMono-Regular.ttf` | 107,848 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2007 Google Inc. All Rights Reserved. | 等幅 | `41fd7ccc82375e2a1e47f0cc2c941c14d7c99ba2f57cf69c9f738d07fb257686` |
| `NotoSans-Black.ttf` | 469,760 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2015 Google Inc. All Rights Reserved. | ラテン・ギリシャ・キリル | `d82477c7cf4f3de0b9b946639ccf5695b8f150b5ed4c5f0f14301738f7eefff0` |
| `NotoSans-Bold.ttf` | 455,164 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2015 Google Inc. All Rights Reserved. | ラテン・ギリシャ・キリル | `7c15ac396d2ce6bc33a3b4efacdbd322c9e46376599a725c6f790d8036052cab` |
| `NotoSans-Italic.ttf` | 470,472 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2015 Google Inc. All Rights Reserved. | ラテン・ギリシャ・キリル | `35600501daadd3e9030ee6ed8098fd3c7f31bfd898ca58da8edf793a3231c48b` |
| `NotoSans-Light.ttf` | 443,040 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2015 Google Inc. All Rights Reserved. | ラテン・ギリシャ・キリル | `539961bfcb5dd4257bfd62edfd754e5a9b303f6c535984c63d1d15e39e8f57a5` |
| `NotoSans-Regular.ttf` | 455,188 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2015 Google Inc. All Rights Reserved. | ラテン・ギリシャ・キリル | `6b04c8dd65af6b73eb4279472ed1580b29102d6496a377340e80a40cdb3b22c9` |
| `NotoSans-Thin.ttf` | 435,740 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2015 Google Inc. All Rights Reserved. | ラテン・ギリシャ・キリル | `7aa7005d6d306c572da543a1eb99e13b209ff9ac0989d6e952df2fcb3b1f5077` |
| `NotoSansDevanagari-Regular.ttf` | 190,960 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2022 The Noto Project Authors (https://github.com/notofonts/devanagari) | デーヴァナーガリー（描いて警告。v1 の外） | `84cda635b5395e22f428c5802b6c36eaeec66750c8b387279424a48545ac1d74` |
| `NotoSansMalayalam-Regular.ttf` | 106,808 | OFL 1.1（`NotoSansMalayalam-LICENSE-OFL.txt`） | Copyright 2022 The Noto Project Authors (https://github.com/notofonts/malayalam) | マラヤーラム（同上） | `68cbfeac7177700d87671f2a3bdb3db70fa26016e41cdac24e20877bf3736485` |
| `NotoSerif-Regular.ttf` | 552,144 | OFL 1.1（`Noto-LICENSE-OFL.txt`） | Copyright 2015 Google Inc. All Rights Reserved. | 明朝風のラテン（総称 `serif` の割り当てに使う） | `0fa6d56e4d826f72c1bc6c287b43fa1ae85b4369339f989cfa5bdf1595f22673` |
| `NotoZnamennyMusicalNotation-Regular.ttf` | 102,220 | OFL 1.1（`NotoZnamennyMusicalNotation-OFL.txt`） | Copyright 2022 The Noto Project Authors (https://github.com/notofonts/znamenny) | 楽譜の記号（mark の位置が多い） | `e19a2fe098969583ab92e7bdfa3968b883fa130ca1182a2bbba68772f70b2d91` |
| `RobotoFlex.subset.ttf` | 377,180 | OFL 1.1（`RobotoFlex-LICENSE-OFL.txt`） | Copyright 2017 The Roboto Flex Project Authors (https://github.com/TypeNetwork/Roboto-Flex) | 可変（13 軸）。英字だけに切ったもの | `724582eca27d1159d06bf62f5f9cb10322e6c2229db28850c42be79a4d8f496e` |
| `SedgwickAveDisplay-Regular.ttf` | 135,996 | OFL 1.1（`SedgwickAveDisplay-LICENSE-OFL.txt`） | Copyright 2017 The Sedgwick Ave Project Authors (https://github.com/googlefonts/sedgwickave) | 手書き風 | `3938a6df923b0a560b385014903f8ed64317bd456dc0cc8af287216f08b59696` |
| `SourceSansPro-Regular.ttf` | 290,156 | OFL 1.1（予約名「Source」）（`SourceSansPro-LICENSE-OFL.md`） | © 2010 - 2019 Adobe Systems Incorporated (http://www.adobe.com/), with Reserved Font Name ‘Source’. | ラテン（small-caps などの feature が多い） | `30e35dda7a179dadec11c58e89835b5006ee69d3bd43b55a91dd52f1f02a8cac` |
| `Yellowtail-Regular.ttf` | 60,864 | Apache 2.0（`Yellowtail-LICENSE-Apache2.txt`） | Copyright (c) 2011 by Brian J. Bonislawsky DBA Astigmatic (AOETI). All rights reserved. Available under the Apache 2.0 licence. | 筆記体 | `ae76ccb0d3371de6bcf794a63dd5806e75e9f418aa23d8543d118577988e0703` |

ライセンスと説明の文：

| ファイル | バイト | SHA-256 |
|---|---|---|
| `Amiri-LICENSE-OFL.txt` | 4,460 | `1f91c5ef4a18a747526f9c527d8e39337d31d3f37a8472c89fbdfe874c2d0d69` |
| `CFF-and-SBIX-LICENSE-APACHE.txt` | 579 | `ff6ca0d7171ae547c3595fa617fb49fd8b40cd20b1b4ce2121369951195ff9f5` |
| `MPLUS1p-LICENSE-OFL.txt` | 4,393 | `7f18ec1ebb6b50e3ed0f74b2c61f25b8d7cd69e43f4de66e991bcfd3c419a8bb` |
| `Noto-LICENSE-OFL.txt` | 4,301 | `6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2` |
| `NotoSansMalayalam-LICENSE-OFL.txt` | 4,478 | `e2564e3c6bf166a5d01889c664ea9850422d9a3c58534b71b596c13ebf6bb638` |
| `NotoZnamennyMusicalNotation-OFL.txt` | 4,384 | `3431bed556374e65057e6c4940de639cfd76cc58fd080fd5317cebf93089c880` |
| `README.md` | 1,500 | `9d059ea75c3ee5b10a29759146cf2a7411ecb9d53328b4a8fd7da3698aef2823` |
| `RobotoFlex-LICENSE-OFL.txt` | 4,395 | `454ec26838f2b8f2e2588e759dd3742577e0d305d3359a7b81c86641fcab7d21` |
| `SedgwickAveDisplay-LICENSE-OFL.txt` | 4,489 | `7727a792e40376a1a6ef139e2b94a8199692de5a2ea48a3d72e7161bf672753d` |
| `SourceSansPro-LICENSE-OFL.md` | 4,579 | `e1d1fdcefb57985226c06fa9500d29caacfa2b1f8b8c74db911f13c6cad186a1` |
| `Yellowtail-LICENSE-Apache2.txt` | 11,560 | `3ddf9be5c28fe27dad143a5dc76eea25222ad1dd68934a047064e56ed2fa40c5` |

## `aat/`：AAT の試験の書体（自作の表を足したもの）

macOS のシステムの書体の約 2 割は AAT の表（`morx`・`kerx`・Apple の `kern`・`trak`）で組むが、写しを置けない。そこで、`resvg/` の Noto Sans に
自分で書いた表を足した書体を、道具で作って置く。

- 元の書体：`resvg/NotoSans-Regular.ttf`（2.000、SHA-256 `6b04c8dd65af6b73eb4279472ed1580b29102d6496a377340e80a40cdb3b22c9`）。字は ASCII と
  少しの記号だけに切り、hint を除いた。輪郭と送りは元のまま
- 作り方：`aat/gen_fonts.py`（fontTools 4.69.1。PyPI の wheel、SHA-256 `20e9dfac71694d9eeae48bb53c877bdf43b914794d69a769940728a1929cc835`、
  MIT。リポジトリには入れない）。`cargo run -p sumie-tools -- gen-fonts` で作り直し、`--check` で、作り直したものと置いてあるものがバイトまで
  同じかを見る（`--python <道>` で、fontTools の入った Python を渡す）
- ライセンス：OFL 1.1（`aat/OFL.txt`。著作権・変えたという断り・全文）。元の書体に予約名の指定はないが、「Noto」は商標なので名前に使わない。
  書体の中の著作権・ライセンスの文は残し、商標・作り手・URL は外した
- ユーザーの承認：2026-12-23（大きさ・元の書体・ライセンスの一覧を見せて）

| ファイル | バイト | 字形 | 足した表 | 使い道 | SHA-256 |
|---|---|---|---|---|---|
| `SumieTestAAT-Regular.ttf` | 30,188 | 161 | `morx`（文脈・合字・非文脈・後ろから）・`feat`・`kerx`（形 0・1・4・6）・`ankr`・`trak`・`STAT` | AAT だけの書体 | `e39dd6817ffc42c1afe433fde9968aa9da732500743bd81b4747471c55b837a2` |
| `SumieTestAATKern-Regular.ttf` | 21,140 | 161 | Apple の `kern`（形 0〜3、行から離れる動き）・`trak`（`STAT` がないので効かない） | 古い形のカーニングだけの書体 | `7a73881ee2e07383086f3537ad8865bf987e6d612814ad53b35a5f6422b1e228` |
| `SumieTestAATLater-Regular.ttf` | 14,372 | 161 | `morx` の並べ替えと挿入 | 並べ替えと挿入だけの書体（当たる字は k＋i と = だけ） | `4a0d8792aa0ae559dc1c6e7d242392306d904228caef6b70bafd238709288aec` |
| `SumieTestAATMixed-Regular.ttf` | 35,480 | 180 | `morx`・`feat`（GDEF・GSUB・GPOS は元の部分集合） | 置き換えは AAT・位置は OpenType の書体 | `e86a7501f335a4c3b9e5737018621a8ad1f1ee7c7def4baacdf71ee5b3610a3c` |
| `SumieTestAATTrack-Regular.ttf` | 21,432 | 180 | `trak`・`STAT`（GDEF・GSUB・GPOS は元の部分集合） | OpenType で組み、字の間だけ AAT の書体 | `7b196553ee721053ebc6f1218e04231f360be2ef7fe8144af2db1cff36d316c9` |

組んだ結果の期待値は `crates/sumie/tests/aat_fonts.rs` に置く（はじめの 4 つは、hb-shape と harfrust の両方と同じ）。`kerx` の形 2 は、harfrust と
HarfBuzz で読みが違うので入れていない（組み立て器の書体で試す）。

## `made/`：約物を詰める書体と、右から左・つながる文字の書体（全部自作）

`resvg/`・`aat/` には、約物の詰め（`halt`・`chws`）を持つ書体がない。そこで、`sumie-testkit` の組み立て器で、表も字形（角の丸い四角）も自分で書いた
書体を作って置く。ほかの書体から取ったものは何もなく、ライセンスはこのリポジトリと同じ（MIT OR Apache-2.0）。

- 字は「」（）、。・漢 の 8 つ。1 em は 1,000 で、送りはどれも 1 em。`」` の墨の右端は、ちょうど半分に置く
- 作り方：`crates/sumie/tests/golden_shape.rs` の `made_fonts`。置いてあるものがバイトまで同じかを、試験 `made_fonts_match_the_builder` が見る。
  作り直しは `cargo test -p sumie --test golden_shape -- --ignored write_made_fonts`（ファイルが変われば、組版のゴールデンの行の鍵も変わる）
- 使うのは組版のゴールデン（`goldens/shape-v<N>.jsonl` の `halt/`・`chws/`）。12 行とも、詰め方は Chrome 159 と同じ（2026-12-24 に照らした）

| ファイル | バイト | 位置の表 | SHA-256 |
|---|---|---|---|
| `SumieTestHalt-Regular.ttf` | 1,220 | `GPOS` の `halt` だけ | `78f275d84efd22296ff3ca7bf15aca71232224e3ade2035f695bc0c57d16f12e` |
| `SumieTestChws-Regular.ttf` | 1,236 | `GPOS` の `halt` と `chws` | `b694144dd57da780b48d75878eb6ea0a637d694216fcae7049b91c2e26eabbd8` |

右から左とつながる文字（M6 の単位 J）の書体も、同じ作り方で置く（`joined_fonts`）。`resvg/` には、ヘブライ文字の組を持つ書体と、アラビア文字のほかの
つながる文字の書体がない。字形は大きさの違う四角で、つなぎの形ごとに別の番号を持つ。ゴールデンの `joined/` の行の答えは、`hb-shape` 15.2.0 と同じ
（2026-12-24 に照らした）。

| ファイル | バイト | 組版の表 | 使い道 | SHA-256 |
|---|---|---|---|---|
| `SumieTestHebrew-Regular.ttf` | 1,748 | `hebr` の `GPOS`（`kern`・`mark`・`mkmk`）と `GSUB` の `rtlm` | 記号を `GPOS` が置くヘブライ文字の書体 | `5826027140d319a8d5fbbf8c1a5f2b1a632027c4b27e623c76587dc9ea97b852` |
| `SumieTestHebrewBare-Regular.ttf` | 1,328 | なし | 合成済みの字に合わせ、残りの記号を箱から置くヘブライ文字の書体 | `66d370d8b072d5b2e6bad05107ef7c27a0fc427eb69ca8c0b8d93c5dee570760` |
| `SumieTestJoined-Regular.ttf` | 5,864 | `syrc`・`nko `・`mong` の `GSUB`（`isol`・`init`・`medi`・`fina`・`fin2`・`fin3`・`med2`）と `GPOS`（`curs`・`mark`） | つながる文字の書体 | `e9549217fa7d5bbfbfcfa662be8cabd1e2bfd3a2f003892f7283bba69c097603` |

## 機能 × 書体（`resvg/` の 18 書体）

足りない機能は、組み立て器（`sumie-testkit` の `font_gen`）か、`gen-fonts`（`aat/`）で作る。

| 機能 | ある書体 | 足りない分 |
|---|---|---|
| glyf の輪郭（複合の字形を含む） | CFF-and-SBIX のほかの 17 | |
| CFF の輪郭 | CFF-and-SBIX（字形は 4 つだけ） | 命令・副手続き・hint の試験は、組み立て器で作る（単位 G） |
| 輪郭のない書体・字ごとの絵（sbix） | CFF-and-SBIX（A に絵、B は輪郭だけ） | 絵だけの書体は組み立て器 |
| TTC | なし | 組み立て器 |
| cmap の形 4・12 | 4 は全部。12 は Amiri・M PLUS 1p・Znamenny・Source Sans Pro | |
| cmap の形 6・14 | 6 は Source Sans Pro、14（異体字）は M PLUS 1p | |
| cmap の形 0・13 | なし | 組み立て器（単位 F） |
| 和文 | M PLUS 1p（8,662 字形。`vert`・`vhea`・`vmtx` もある） | |
| 太さ・傾きの選び方 | Noto Sans（Thin・Light・Regular・Bold・Black・Italic） | 幅の違いは RobotoFlex の軸と組み立て器 |
| GSUB の型 1〜6 | 1・2・4・6 は多く、3 は Noto Sans など、5 は Devanagari・Malayalam | 7（拡張）・8（後ろからの文脈）は組み立て器（単位 O） |
| GPOS の型 1〜6・8・9 | 3（筆記体のつなぎ）は Amiri、5（合字への mark）は Noto Sans・Znamenny、9（拡張）は Amiri・Noto Serif・Source Sans Pro | 7（文脈）は組み立て器（単位 O） |
| 結合の記号の位置（mark・mkmk） | Amiri・M PLUS 1p・Noto・Source Sans Pro | |
| OpenType の `kern` 表 | なし | 組み立て器（単位 O） |
| 可変（fvar・avar・gvar・HVAR・MVAR・STAT） | RobotoFlex（13 軸） | |
| AAT（`morx`・`kerx`・`ankr`・`kern`・`trak`） | なし（`aat/` の 5 書体） | 崩れた表・`kerx` の形 2 は組み立て器 |
| 双方向・接続（M6） | Amiri | |
