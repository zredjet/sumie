# ファズ

cargo-fuzz の対象（nightly。根の workspace とは別の workspace）。パーサーごとに対象を足す（CLAUDE.md・
architecture.md §9）。種は `seeds/<対象>/`（コミットする）、育ったコーパスは `corpus/<対象>/`（git の外）。

| 対象 | 中身 | 入り口 |
|---|---|---|
| `mem_ops` | mem の入れ物（MVec・SortedVec・SortedMap・stable_sort）を上限つきで動かし、不変の条件と、操作ごとの手間と確保の山 ≤ `cost` の式（見積もり）を確かめる。ヒープの実際の量との照らしは確保を数える確保器が要るので `crates/sumie/tests/mutate.rs` が行う | `sumie::fuzzing::mem_ops` |
| `math_ops` | math の max・min・clamp・powi の性質と、超越関数が panic しないこと | `sumie::fuzzing::math_ops` |
| `xml` | XML の段（数える段と作る段）。作る段が数える段の見積もりを超えないこと・1 回の払いが中止の間隔を超えないこと・節の鎖と属性の範囲 | `sumie::fuzzing::xml_parse` |
| `dtd` | 入力を DTD の内部のサブセットにして、実体を本文と属性から参照する文書を `xml` と同じに確かめる（頭の 1 バイトが参照する実体の名前。英小文字ならそのまま） | `sumie::fuzzing::dtd_parse` |
| `css` | 入力を CSS として、決まった文書（型・id・class・言語・名前空間・リンク・空の要素・深い入れ子）の `<style>` に入れ、`document` と同じに確かめる。あわせて鍵の索引の照合が索引を使わない照合と同じ並びを返すか（ADR-77 (2)） | `sumie::fuzzing::css_parse` |
| `values` | 値の読みの口（style の値の確かめ・values の色・塗り・長さ・変形・viewBox・preserveAspectRatio・`font`・`@media`・`@supports`・`filter` の url と関数の並び・文字の値（`style::text`：`font-family`・`font-feature-settings`・`font-variation-settings`・`font-variant`・`font-synthesis`・`font-size-adjust` と、1 バイトに読む言葉の並び）・filter のプリミティブの数の属性（`values::svgnum` の数・数 1〜2 個・整数・整数 1〜2 個・数の並び））。頭の 1 バイトでプロパティと属性かを選ぶ（下の 7 ビットが全部立っていれば、次の 1 バイトを足した番号）。1 回の払い・同じ入力で同じ結果・手間が長さにおおよそ比例すること | `sumie::fuzzing::values_parse` |
| `document` | 読む段の全体（公開の `estimate_parse`・`parse`）。2 つの誤りが同じ（D2）・見積もりが通れば読める・持ち続ける量が見積もりと同じ・数える段と本体の勘定（1 回の払い・返しすぎ）・全体の手間と山 ≤ 見積もり・上限を見積もりのちょうどにすれば読め、1 少なければ同じ `Limit`。木の見積もりの通った文書では、描く `text` の中もたどる（`check_flows`：番号と範囲が合う・値が有限・1 回の払い・返しすぎ・同じ手間） | `sumie::fuzzing::document_parse` |
| `path` | パスのデータと `points` の読み（`values::path`）と平坦化（`geom::flatten`）。頭の 1 バイトで読む口（パスのデータか `points`）と変形を選ぶ。置き場に書く量が入力の 1 バイトあたり `cost::PATH_GEOMETRY_BYTES` 以下・1 回の払い・同じ入力で同じ結果・平坦化の点の数が分ける数の和（見積もりと同じ式）・点が区間の厳密な外接矩形の中 | `sumie::fuzzing::path_ops` |
| `stroke` | 線の外形と破線（`geom::stroke`）。頭の 4 バイトで端・継ぎ目・太さ・miterlimit・破線と位相を選び、残りをパスのデータとして読む。1 回の払い・同じ入力で同じ結果・点ごとに払う（手間 ≥ 平坦化の点の数）・有限な入力の外形の点が有限。細い線（`geom/hairline.rs`・`geom/stroke.rs` の `hair_polyline`・`raster/hair.rs`。ADR-183〜ADR-189）は外形を作らないのでここを通らず、`render`・`tree` の種（`hairlines`・`hairline-caps`・`hairline-split`・`hairline-tiles`・`hairline-f32`・`hairline-pathlength`）が受け持つ | `sumie::fuzzing::stroke_ops` |
| `tree` | 木を作る段（`Document::estimate_build`・`build`）。木を作る手間の上限を 2²⁴ にして読む。見積もりが断れば `build` も同じ誤りで断る（D2・architecture.md §3.1）。見積もりが通れば、見積もり ≥ 実際（手間・確保の山・持ち続ける量）・1 回の払い・返しすぎ・同じ入力で同じ木か同じ断り・上限か中止で断らない・見積もりの上限で作っても同じ木。数えた山（生きている段の結果と走る段の山の和の最大）を返し、`crates/sumie/tests/mutate.rs` がヒープの山と照らす | `sumie::fuzzing::build_ops` |
| `render` | 木を作る段から描く段まで（`estimate_build`・`build`・`Tree::estimate`・`plan`・`Plan::render_region`・`estimate_region`）。頭の 4 バイトで倍率と範囲を選び、残りを SVG として読む（倍率は 1 バイト目の下の 3 ビットで 1・0.5・2・0.25・0.3・0.7・1.1・2.5、8 の位が立てば範囲を右下の角まで広げる。256 × 256 を超えるキャンバスは全体を描かず、見積もり・計画・範囲の描画までを確かめる。木を作る手間の上限は 2²⁴、計画と描く手間は 2²³、見積もりの段は 2²¹：既定と同じく見積もりの段がいちばん小さい）。見積もりが断れば次の段も同じ誤りで断る・見積もりが通れば次の段が上限か中止で断らない（描く段は範囲の見積もりを Budget の上限にして描き、`Limit` は見積もりの下回りとして落とす。ADR-100 (3)）・段ごとに手間・確保の山・持ち続ける量 ≤ 見積もり、1 回の払いが中止の間隔を超えない、返しすぎない・計画を 2 度作っても辺と勘定が同じ・範囲の見積もりが全体を超えない・範囲の描画が全体の同じ矩形とビット単位で同じ・同じ入力で同じ画素。数えた山と確保の合計・回数（段ごとの実際の値）と届き具合（描く項目がある・背景のほかを描いた・線・破線）を返す | `sumie::fuzzing::render_ops` |
| `render_gen` | 構造から組み立てた SVG（`sumie_testkit::svg_gen`。バイト列を選択の並びに読み替え、必ず整った SVG を書き出す。要素・属性・値は ADR-100 (3) (b)）を `render`・`tree`・`document` と同じに確かめる。頭の 4 バイトは倍率と範囲。読む段の全体（`document_parse`）は 2 バイト目で 8 件に 1 回。`crates/sumie/tests/mutate.rs` の `generated_documents_render` が同じ生成器で `seeds/render_gen` と種を固定した入力を流す（描く項目のある文書で描く段の終わりまで届く割合 7 割以上（いまは 8 割）、背景のほかを描いた・線・破線が 6 割・5 割・3 割以上） | `sumie::fuzzing::render_ops`・`build_ops`・`document_parse` ＋ `sumie_testkit::svg_gen::svg` |
| `subst` | `var()` の展開（M7 の単位 V）。入力のバイト列から、`var()` のある文書と、値を直に書いた文書の組を作り（`sumie_testkit::var_gen`。輪・受け継ぎ・`use` の写し・`href` の鎖・長さの属性・レイヤーなしの規則と `!important` を、再帰と `BTreeMap` で素朴に解く別の実装）、絵が 1 画素も違わないこと・`document`・`tree` と同じ確かめ。`crates/sumie/tests/mutate_subst.rs` が同じ生成器で種と種を固定した乱数を流す（`SUMIE_SUBST_RUNS` で件数） | `sumie::fuzzing::same_pixels`・`document_parse`・`build_ops` ＋ `sumie_testkit::var_gen::pair` |
| `calc` | 数学の関数の計算（M7 の単位 K）。入力のバイト列から式を 1 つ作り（`sumie_testkit::calc_gen`）、再帰で解く素朴な別の評価（余りは整数で求め、誤差の幅も持つ）と、読めるかどうか・型・値・割合の 3 通りの読み方を照らす。答えがいつも有限なことも見る。`crates/sumie/tests/mutate_calc.rs` が同じ生成器で種を固定した乱数を流す（`SUMIE_CALC_RUNS` で件数） | `sumie::fuzzing::calc_value` ＋ `sumie_testkit::calc_gen` |
| `font_sfnt` | フォントの集まりを作る段（sfnt・TTC の表の一覧、`head`・`maxp`・`hhea`）と、`hmtx` の送り・可変の差分の置き場（HVAR・MVAR・GDEF の指すもの。座標は入力の終わりの 8 バイトから作る）の読み。同じ入力で同じ集まりと手間・1 回の払い・返しすぎ・手間が書体の数の式の内・持ち続ける量が数えた量と同じ・表の範囲と基本の数と送りと左の余白と可変の差分が、別の書き方で読み直した値と同じ・領域の重みが 0〜1。辞書は `dict/sfnt.dict` | `sumie::fuzzing::font_sfnt` |
| `font_set` | 書体の索引（`FontSet::new` が読む `name`・`cmap`・`OS/2`・`head`・`hhea`・`post`・`fvar`・`sbix`）。入力を壊れていない書体の前と後ろに置いて集まりにする。名前・寸法・軸が、別の書き方で読み直した値と同じ・範囲が小さい順で重ならず隣り合わない・索引の名前と書体の表が両方の向きで合う・ファイルを 1 つずつ渡したものを並べたのと同じ・手間がファイルの数の式の内・持ち続ける量が数えた量と同じ・壊れていない書体が必ず登録される | `sumie::fuzzing::font_set` |
| `font_cmap` | 字の引き（`cmap` の形 0・4・6・12・13・14）と、書体が字を持つか。区切りの端と範囲の端のまわりの字で、字形・異体字の組・持つかどうかが、区切りを頭から順に読む別の書き方の答えと同じ | `sumie::fuzzing::font_cmap` |
| `font_glyf`・`font_cff` | 字形の輪郭の読み（`glyf`・`loca` と `CFF `。1 件で書体 1 つの 80 字形まで）。種だけが違う。同じ字形が 2 度目も同じ輪郭・1 回の払い・返しすぎ・1 字形の手間が上限の内・輪郭の形（移動で始まり閉じて終わる）と箱・壊れた字形が輪郭を残さない・差分を足す口に渡す点の数と、仕様から別に書いた読み（`sumie_testkit::font_gen::naive`）と座標がビット単位で同じこと | `sumie::fuzzing::font_outlines` |
| `shape_ot` | OpenType の組版（GDEF・GSUB・GPOS・`kern` と可変の条件・差分）。入力の終わりの 20 バイトが字の並び（320 字まで）・feature・字の範囲・見えない字を消すか・座標を決め、その前が書体のファイル。字形の数と歩数が頭打ちの内・手間が歩数・字形の数・可変の領域の数の式の内・まとまりの番号が小さい順・計画が頭打ちを超えたら字形の数が変わらない・1 回の払い・返しすぎ・2 度目も同じ字形と手間と確保。辞書は `dict/shape_ot.dict` | `sumie::fuzzing::shape_ot` |
| `font_select` | 書体の選び方と代わりの書体。入力のバイトから、書体の集まり（多くて 9）・代わりの並び（いつもの 1 本と言語ごとの 4 本）・問い（名前・太さ・幅・傾き・言語・文字）を組む（`sumie_testkit::font_gen::select_case`）。まとまりごとの書体が、覚えを捨てて選んだもの・並びが空の言語を落としたもの・CSS の照合を書いてあるとおりに段ごとに絞る別の書き方の答えと同じ・1 回の払い・返しすぎ | `sumie::fuzzing::font_select` |
| `shape_item` | 組版の区切りと、組む前の正規化。入力のバイトから、書体の集まり（多くて 4）・代わりの並び・`text` 1 つ分の文（値の組 1〜6 つ。名前・太さ・傾き・言語・小型の大文字・約物の詰め・字間・`x` の付いた字・倍率が 1 でない節の頭）を組む（`sumie_testkit::font_gen::item::item_case`）。文字の種類の区切り・まとまりごとの書体と足りないもの・区切りの境・隣のまとまりも組む印・合わせ直すかの印・詰める約物（幅を決める feature も）・合成の印が、別の書き方の答えと同じ・正規化のあとの字がもとの字と正準に同じで、字形が書体の `cmap`（か、古いタイ文字の形）のとおり（なければ印つき）・1 回の払い・返しすぎ | `sumie::fuzzing::shape_items` |
| `shape` | 組版の通し（書体選びから字形の並びまで）と、その組みを並べる段（位置の指定は入力のバイトから。並べた数を素朴な求め方と比べる）。入力のバイトから、`shape_item` と同じ形の書体の集まりと文に、乱数の組版の表（OpenType と AAT）・箱の字形・可変の送り・壊れた数バイトと、組みにだけ効く値（大きさ・`font-variant`・`font-kerning`・`font-size-adjust` など）を足して作る（`sumie_testkit::font_gen::shape::shape_case`。続く字の合字・頭打ち・消える字形などを狙った表と文も混ぜる）。並びが字の全部を隙間なく覆う・まとまりの順・断った並びに字形がない・字形の数の頭打ち・覚えのある組み手でも、覚えを区切りごとに捨てる組み手でも組みが同じ・1 回の払い・返しすぎ | `sumie::fuzzing::shape_texts` |
| `shape_join` | 右から左とつながる文字の組版（M6 の単位 J）。入力のバイトから、書体 1 つ（16 の文字の種類の字と、つなぎ・向き・略の線・続け書き・記号の feature につないだ、乱数か狙って作った表。Apple の表・壊れた数バイトも）と、1 つの区切りにする文・その前後の字・切れ目・文字の種類・向き・言語・`font-feature-settings` を作る（`sumie_testkit::font_gen::join::join_case`）。まとまりが見える順（右から左なら大きい順）で、区切りの初めの字から始まる・断るのは字の並びを裏返す区切りだけ・字形の数の頭打ち・間に向きや文字の種類の違う区切りを組んでも、覚えを捨てる組み手でも組みが同じ・1 回の払い・返しすぎ | `sumie::fuzzing::shape_joined` |
| `font_var` | 可変の書体の座標・高さ・送り・点の差分（`fvar`・`avar`・`gvar`・`HVAR`・`MVAR`）。入力の終わりの 20 バイトが書体の指定（太さ・幅・傾き・大きさ・代わりの書体か・`font-variation-settings` 2 つまで）で、1 件で最初の書体の 24 字形まで。座標の番号が（書体, 座標）と 1 対 1・指定を逆の順に読んでも同じ答え・既定の実体が差分なしと同じ・1 回の払い・返しすぎ・1 字形の手間が上限の内・どの答えも仕様から別に書いた読み（`sumie_testkit::font_gen::naive_var`）と同じ | `sumie::fuzzing::font_variations` |
| `font_vert` | 縦書きの送りと原点（`vhea`・`vmtx`・`VORG`。M6 の単位 V1）。1 件で書体ごとに 12 字形まで。可変の書体の指定は、`font_var` と同じく入力の終わりの 20 バイトから 2 つ作る。2 度開いても同じ・字形の数の外だけが答えなし・開く手間と引く手間が `cost` の式の内・1 回の払い・返しすぎ・送りと原点と、壊れていてないものとした表が、仕様から別に書いた読み（`sumie_testkit::font_gen::vert`）と同じ | `sumie::fuzzing::font_verticals` |
| `unicode` | 字のまとまりの区切り（UAX #29）・正準の分解と合成（UAX #15）・大文字への写し。頭の 2 バイトは旗（手間の上限・読み方・トルコ語）と手間の上限で、残りを UTF-8 か、規則に当たりやすい 64 字の番号の並びとして読む。区切りがすき間なく全部を覆うこと・規則を逐語に書いた別の口と同じ区切り・NFD・NFC（短い入力）・くり返しても変わらず互いに移り合うこと・手間と確保 ≤ `cost` の式・1 回の払い・返しすぎ・同じ入力で同じ結果 | `sumie::fuzzing::unicode_ops` |
| `bidi` | 双方向（UAX #9）の段と見た目の順（M6 の単位 B）。頭の 2 バイトは旗（手間の上限・読み方・段落の向き）と手間の上限で、残りを UTF-8 か、規則に当たりやすい 64 字の番号の並びか、段の並びとして読む。段が、規則を逐語に当てる別の口と同じ（192 字まで）・見た目の順が並べ替えになっていて、段ごとに裏返す別の口と同じ（512 個まで）・段の深さ・手間と確保 ≤ `cost` の式・1 回の払い・返しすぎ・同じ入力で同じ結果 | `sumie::fuzzing::bidi_ops` |
| `decor` | 飾りの線と基準線の計算（M6 の単位 D）。頭の 2 バイトは旗（手間の上限）と手間の上限で、残りから、書体の高さ・基準線のずれ・線 4 本まで・字の輪郭 12 個まで（狙った値・そのままの 8 バイトの数も混ぜる）を作る。答えが有限・点と棒と波の数が長さに見合う・墨の左右の端が、輪郭を細かく歩いて見た交わりを含む・残した矩形が、切れ目の端で分けた升を 1 つずつ見た答えと同じ・手間と確保 ≤ `cost` の式・1 回の払い・返しすぎ・同じ入力で同じ結果 | `sumie::fuzzing::decor_ops` |
| `shape_aat` | AAT の組版（`morx`・`kerx`・`ankr`・Apple の `kern`・`trak`。M5 の単位 K・M6 の単位 M）。頭の 3 バイトで求める feature・大きさと向き（2 バイト目の上の 2 ビット：右から左か、文字の種類の本来の向きと逆か）・字の数（下の 5 ビット）と言語（上の 3 ビット）を選び、続きが字、残りが書体（`sumie_testkit::font_gen::aat::Case`）。字形の数が頭打ちの内・消した字形と挿入の印が残らない・まとまりが順に並び（向きで大きい順か小さい順）、入力の字を指す・手間が見積もりの式の内（留まり続ける状態機械でも）・1 回の払い・返しすぎ・同じ入力で同じ結果 | `sumie::fuzzing::aat_shape` |
| `text_layout` | 字の位置（割り当て・並べ方・`text-anchor`・`textLength`）。入力のバイトから、字・要素の入れ子と位置の並び・組んだ結果（合字・記号・負の送りを含む）を作る。頭の 1 バイトは旗（手間の上限・でたらめな数・長い文・深い入れ子・前提を破った範囲）で、2 バイト目は手間の上限か、文の頭の空白の形。かけらとまとまりがすき間なく全部を覆うこと・数が有限・1 回の払い・手間と確保が見積もりの内・くり返しても位置と印のビットまで同じ・段 × 字の素朴な求め方と同じかけら・まとまり・字形の位置・区切りの大きさ（ふつうの大きさの数で、512 字・96 要素・`spacingAndGlyphs` 16 個・1 万倍の伸びまで。手間の上限で止まったものと、前提を破った範囲は照らさない。後のほうは、数が有限・払い・返しすぎだけを見る） | `sumie::fuzzing::text_layout_ops` |
| `text` | 文字のある SVG を、書体の集まりといっしょに木を作る段まで通す（M5 の単位 T）。入力のバイトから、書体 1〜3 個（glyf・CFF・可変・組版の表つき・数バイト壊したもの）・代わりの並び・整った SVG（文字の置き場〔本体・use・型紙の種類・feImage の参照先〕と効果と値の文脈を混ぜたもの）を組む（`sumie_testkit::text_gen::text_case`）。`tree` と同じ確かめ（見積もり ≥ 実際・1 回の払い・返しすぎ・同じ入力で同じ木か同じ断り・見積もりの上限で作っても同じ木）と、`text` の箱の値が有限で向きが正しいこと。描く段は `text_render` | `sumie::fuzzing::text_ops` |
| `text_render` | 文字のある SVG を、描く段まで通す（M5 の単位 P2）。頭の 4 バイトは倍率と範囲（`render` と同じ）、残りは `text` と同じ組み立て器（`sumie_testkit::text_gen::text_case`）に渡す。`render` と同じ確かめ（見積もりが通れば計画も描画も断らない・手間と確保 ≤ 見積もり・1 回の払い・返しすぎ・範囲の描画が全体の切り出しと同じ・同じ入力で同じ計画と画素） | `sumie::fuzzing::text_render_ops` |

種は `crates/sumie/tests/mutate.rs` の `MEM_SEEDS` と同じにする（試験 `fuzz_seeds_match_mem_seeds` が照らす）。
`font_sfnt` の種は書体の組み立て器（`sumie_testkit::font_gen::seeds`）が作る（試験 `fuzz_seeds_match_font_seeds` が照らす。組み立て器を変えたら
`cargo test -p sumie --test mutate -- --ignored write_font_seeds` で書き直す）。`font_set`・`font_cmap` の種も組み立て器が作り（`set_seeds`・
`cmap_seeds`）、`crates/sumie/tests/mutate_font_index.rs` が照らして変異の試験に使う（書き直すのは `write_font_index_seeds`）。
`shape_ot` の種は `sumie_testkit::font_gen::ot::hostile::seeds` が作り、`crates/sumie/tests/mutate_shape_ot.rs` が照らして変異にも使う。
乱数の種は、名前の型の lookup が結果に効く（その型の lookup だけを殺すと変わる）まで引き直したもの。ほかに、爆弾と、乱数がめったに通らない
道を通る手作りの表がある。書き直しは
`cargo test -p sumie --release --test mutate_shape_ot -- --ignored write_shape_ot_seeds`（歩数と手間の控えも書き直す。版の決まりは determinism.md §8）。
`font_glyf`・`font_cff` の種は `sumie_testkit::font_gen::outline_seeds` が作り、`crates/sumie/tests/mutate_outline.rs` が照らして変異にも使う
（書き直しは `cargo test -p sumie --test mutate_outline -- --ignored write_outline_seeds`）。
`font_select` の種も同じ（`select_seeds`・`crates/sumie/tests/mutate_font_select.rs`・`write_font_select_seeds`）。
`shape_item` の種も同じ（`item::item_seeds`・`crates/sumie/tests/mutate_shape_item.rs`・`write_shape_item_seeds`）。
`shape` の種も同じ（`shape::shape_seeds`・`crates/sumie/tests/mutate_shape.rs`・`write_shape_seeds`）。
`text` の種も同じ（`text_gen::text_seeds`・`crates/sumie/tests/text.rs`・`write_text_seeds`）。`text_render` の種も同じ（`text_gen::render_seeds`・`crates/sumie/tests/text_render.rs`・
`write_render_seeds`）。
`shape_join` の種も同じ（`join::join_seeds`・`crates/sumie/tests/mutate_shape_join.rs`・`write_join_seeds`）。
`text_layout` の種も同じ（`crates/sumie/tests/mutate_layout.rs` の `seeds`・`write_layout_seeds`）。
`shape_aat` の種は `sumie_testkit::font_gen::aat::seeds` が作り、`crates/sumie/tests/mutate_shape_aat.rs` が照らして変異にも使う（書き直しは
`cargo test -p sumie --test mutate_shape_aat -- --ignored write_shape_aat_seeds`）。
`font_var` の種は `sumie_testkit::font_gen::var::var_seeds` が作り、`crates/sumie/tests/mutate_font_var.rs` が照らして変異にも使う（書き直しは
`cargo test -p sumie --test mutate_font_var -- --ignored write_var_seeds`）。
`font_vert` の種も同じ（`vert::vert_seeds`・`crates/sumie/tests/mutate_font_vert.rs`・`write_vert_seeds`）。
`unicode` の種は `crates/sumie/tests/mutate_unicode.rs` の `seeds` と同じにする（`fuzz_seeds_match_unicode_seeds` が照らす。書き直すのは
`cargo test -p sumie --test mutate_unicode -- --ignored`）。
`bidi` の種は `crates/sumie/tests/mutate_bidi.rs` の `seeds` と同じにする（書き直すのは `cargo test -p sumie --test mutate_bidi -- --ignored`）。
`decor` の種も同じ（`crates/sumie/tests/mutate_decor.rs`・`write_decor_seeds`）。
`xml`・`dtd`・`css`・`values`・`document`・`path`・`stroke`・`tree`・`render`・`render_gen`・`font_sfnt` の種は `crates/sumie/tests/mutate.rs` の種つきの変異の試験も使う（`dtd` は DTD の、`css` は
CSS の目印の字句で変異させる）。`tree`・`render`・`render_gen` の種は、上限を狙って安全に断る種として名前を挙げたもの（`TREE_UNREACHED`・`RENDER_UNREACHED`。いまは無い）を除いて、確かめの終わりまで届く。libFuzzer の既定の長さ（4096 バイト）
では、長い名前・大きな実体のような長い入力の場合に届かないので、それは `crates/sumie/src/xml/tests.rs` の試験が受け持つ。
Kura のファズのコーパス（`/Users/redjet/aruma/repos/zredjet/kura/fuzz/corpus/decode_svg/`。
約 8,000 件。読むだけ）は SVG の対象の種に使う（ADR-21。写さずに、読む場所として渡す）。

## 回し方

nightly は `fuzz/rust-toolchain.toml`（`nightly-2026-10-16`）の 1 か所で決め、`fuzz/` の中で `cargo fuzz` を回すと
それが使われる（`+nightly` は付けない）。組み立てと種の流し直しは `scripts/fuzz-seeds.sh`（CI が呼ぶ。手元の全チェックは `SUMIE_VERIFY_FULL=1` のときだけ）。

```bash
# 手元（リポジトリの根から）。中身は：cd fuzz && cargo fuzz run mem_ops <空の使い捨てのフォルダ> seeds/mem_ops -- -max_total_time=30 -rss_limit_mb=4096 -timeout=20
scripts/heavy.py fuzz mem_ops
# 落ちた入力だけを流し直す
scripts/heavy.py fuzz mem_ops fuzz/artifacts/mem_ops/<入力>
# 種を流し直すだけ（CI）
cd fuzz && cargo fuzz run mem_ops seeds/mem_ops -- -runs=0
```

この機械では、触った対象を、入り口の台本 `scripts/heavy.py` から 1 回 30 秒だけ流す（同時に 1 本。ADR-267 (3)・ADR-269）。1 つ目のフォルダは空の使い捨てにする：libFuzzer は、渡したフォルダの
中身を全部流し終えてから時間を見るので、`corpus/<対象>`（多いものは 10 万ファイル）を渡すと 30 秒で止まらず、新しい入力を 1 つも試さないことがある。
落ちたら `cargo fuzz tmin <対象> <入力>` で縮めて（入り口の台本にはまだ口がない。初めて要るときに足す）、再現を試験と `seeds/<対象>` に足してから直す。

**ここから下（長く回す形 `-max_total_time=3600` と、`scripts/fuzz-corpus.sh`、回したあとの届き具合の測り）は、この機械では流さない。** GitHub の側などで長く回すとき（ADR-100 (3)）は、先に `scripts/fuzz-corpus.sh` で `tests/svg/`・`corpus/` の SVG（16 KiB 以下）を `render`・`tree`
のコーパス（git の外の `corpus/<対象>`）に流し込み、SVG の辞書 `dict/svg.dict` を渡す。

```bash
scripts/fuzz-corpus.sh
cd fuzz
mkdir -p corpus/render_gen
cargo fuzz run -s none render_gen corpus/render_gen seeds/render_gen -- -max_len=2048 -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
cargo fuzz run -s none render corpus/render seeds/render -- -dict=dict/svg.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
cargo fuzz run -s none tree corpus/tree seeds/tree -- -dict=dict/svg.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/font_sfnt
cargo fuzz run -s none font_sfnt corpus/font_sfnt seeds/font_sfnt -- -dict=dict/sfnt.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/font_set corpus/font_cmap
cargo fuzz run -s none font_set corpus/font_set seeds/font_set -- -dict=dict/font_index.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
cargo fuzz run -s none font_cmap corpus/font_cmap seeds/font_cmap -- -dict=dict/font_index.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/font_glyf corpus/font_cff
cargo fuzz run -s none font_glyf corpus/font_glyf seeds/font_glyf -- -dict=dict/sfnt.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
cargo fuzz run -s none font_cff corpus/font_cff seeds/font_cff -- -dict=dict/sfnt.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/shape_ot
cargo fuzz run -s none shape_ot corpus/shape_ot seeds/shape_ot -- -dict=dict/shape_ot.dict -max_len=8192 -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/font_select
cargo fuzz run -s none font_select corpus/font_select seeds/font_select -- -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/shape_item
cargo fuzz run -s none shape_item corpus/shape_item seeds/shape_item -- -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/shape
cargo fuzz run -s none shape corpus/shape seeds/shape -- -max_len=2048 -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/text
cargo fuzz run -s none text corpus/text seeds/text -- -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/shape_join
cargo fuzz run -s none shape_join corpus/shape_join seeds/shape_join -- -max_len=512 -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/font_var
cargo fuzz run -s none font_var corpus/font_var seeds/font_var -- -dict=dict/sfnt.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/font_vert
cargo fuzz run -s none font_vert corpus/font_vert seeds/font_vert -- -dict=dict/sfnt.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/unicode
cargo fuzz run -s none unicode corpus/unicode seeds/unicode -- -dict=dict/unicode.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/bidi
cargo fuzz run -s none bidi corpus/bidi seeds/bidi -- -dict=dict/bidi.dict -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/decor
cargo fuzz run -s none decor corpus/decor seeds/decor -- -max_len=1024 -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
mkdir -p corpus/shape_aat
cargo fuzz run -s none shape_aat corpus/shape_aat seeds/shape_aat -- -dict=dict/sfnt.dict -max_len=8192 -max_total_time=3600 -rss_limit_mb=4096 -timeout=20
```

`-s none` は AddressSanitizer を外す（ライブラリは `forbid(unsafe_code)` で依存は libm だけなので、拾うものがほぼなく、
1 秒あたりの回数が約 2 倍になる。debug-assertions と overflow-checks は残る）。`render_gen` の入力は生成器の選択の並び
なので、2 KiB を超えても文書は大きくならない（`-max_len=2048`）。

長く回したあとは届き具合を測る（ADR-100 (3) (e)。何万ものファイルを流すので、この機械では流さない）。育ったコーパスを流してヒープの照らし（山と確保の合計・回数 ≤ 数えた量）と
届いた・描いた・線・破線のある件数を出す試験（回している間に流すと、縮めて消えたファイルは飛ばす）と、行の覆い
（`cargo fuzz coverage`。llvm-tools の部品が要る：`rustup component add llvm-tools-preview` を fuzz の nightly に入れる。
取り込みは手で行う）。覆いは `llvm-cov report` で数を、`llvm-cov show` で plan・raster・geom/stroke の枝を見る：

```bash
cargo test -p sumie --release --test mutate -- --ignored corpus_reach --nocapture
cd fuzz
for t in render render_gen; do cargo fuzz coverage $t corpus/$t; done
LLVM=$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin
for t in render render_gen; do
  $LLVM/llvm-cov report target/*/coverage/*/release/$t -instr-profile=coverage/$t/coverage.profdata \
    --ignore-filename-regex='/.cargo/|/rustc/|sumie-testkit' | tail -1
done
$LLVM/llvm-cov show target/*/coverage/*/release/render -instr-profile=coverage/render/coverage.profdata \
  ../crates/sumie/src/plan/mod.rs ../crates/sumie/src/raster/mod.rs ../crates/sumie/src/geom/stroke.rs > ../local/coverage-render.txt
```

`cargo fuzz` の既定（debug-assertions と overflow-checks が入る）で回し、示しそこなったあふれを panic として見つける
（determinism.md §3）。見つかったものは直して、`crates/sumie/tests/` の試験に足す。
