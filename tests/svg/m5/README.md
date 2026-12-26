# M5（文字）の例

FR-TX の項目ごとの例（手で書いたもの）。`tests/fonts/` の書体を渡せば、どの OS でも同じ書体で描ける（`tests/fonts/resvg`。`aat.svg` だけは
`tests/fonts/aat` も）。使うのは M5 で描く機能だけで、`textPath`・飾りの線・基線は `../m6/`。縦書きと右から左の文字（FR-TX-11・12）は M6 の計画で
作る。システムの書体を名指しする例（X2）は、まだない。

- 照合の関門とゴールデン（`render-v0.jsonl`。全体と、範囲 2 つ）の入力に使う
- 「見込み」は、Chrome for Testing 159.0.8154.113 の絵を目で見て確かめた形。撮り方は、`sumie-tools oracle chrome <in.svg> <out.png>
  --fonts tests/fonts/resvg`（文字の関門と同じ注ぎ込み）。絵そのものは置かない
- `aat.svg` は、`tests/fonts/resvg` だけを渡すと名指しの書体がなく、Noto Sans で描けてしまう（AAT を試したことにならない）。2 つのフォルダの書体を
  1 つのフォルダに並べて渡す（`tests/fonts/aat` だけでは、総称に当てる書体がなく `oracle chrome` が受けない）
- 書体の指定で、注ぎ込みの Chrome では試せないもの：PostScript の名前（`NotoSans-Bold` など）・太さまで入った家の名前（`Noto Sans Light` など。ウェブの書体は
  ひとまとめの家の名前でしか引けない）と、どの書体にもない字（Chrome はシステムの書体で描く。私用の字は四角）。どれも単位の試験か、システムの書体で見る
- 描く大きさが整数で 18 px 以下の字は、Chrome が高さを合わせるので既知の差になる（ADR-228 (5)）。それを避けるため、`small.svg` と、
  大きさを試す行のほかは、大きさに端数を付けてある
- 重い文と敵対的な書体（爆弾）はここには置かず、`gen-heavy` が作る（`docs/architecture.md` §10）。狙いの上限か払いを 1 つずつ
  壊して落ちることを、文字を描くコードで確かめる（M5 の単位 R の後半）まで、爆弾が「通った」ことを安全の根拠にしない
- `font-size-words.svg` は、この表に入らない（文字のない、実装の端の場合。`../README.md`）

| ファイル | 項目 | 見込み |
|---|---|---|
| `elements.svg` | FR-TX-01 | tspan の入れ子の色と太さ。`display: none` は詰め、`visibility: hidden` は幅を残す。実体と CDATA は字になる。`title`・`desc`・図形・`g`・入れ子の `text`・`switch` と、`tref` の中身は出ない。text の外の tspan も出ない |
| `positions.svg` | FR-TX-02 | `x`・`y`・`dx`・`dy`・`rotate` の並びが符号位置ごとに当たる。`rotate` の最後の値は続く。畳んだ空白は数えない。結合の記号は位置の値を使うが、前の字に付いたまま。`x` が途中にある合字（ffi）はほどけ（残った「fi」は合字のまま）、`dx`・`dy`・`rotate` だけならほどけない。ほどけない合字の途中の字の `dx`・`dy` は捨てず、次の字形からずれる（`office` の行の 2 つ目の ffi から後ろが、右へ 6・下へ 3。resvg はずらさない）。子の tspan の値が親より優先。% と em。基本の面の外の漢字（𠮷・𠮟）も 1 字と数える |
| `anchor.svg` | FR-TX-02 | 塊ごとの `text-anchor`。塊の中の tspan に書いても効かない。終わりの空白は、畳まれるものは幅に入らず、残るもの（`&nbsp;`。`white-space.svg` の `end` の行も）は入る。`letter-spacing` の最後の間と、途中の `dx`（塊の頭の `dx` は、全体が動くだけ）も入る。幅のない字は数えても変わらず、斜体のはみ出しは入らない（ADR-227 の B12）。最後の行（`dx="0 -60"`）は、幅が負になっても start のままで、B が線の位置、A がその右に来る（ADR-223 (7)） |
| `family.svg` | FR-TX-03 | 指定なしは serif、総称 5 つ（Noto Serif・Noto Sans・Noto Mono・Yellowtail・Sedgwick Ave Display）。ない名前の次は、大文字と小文字を区別せずに Noto Mono に当たる。名前の中の続く空白。`style` 要素の規則の `font` は、属性の `font-family` に勝つ。`system-ui` は、試験の書体では代わりの並びの頭の Noto Serif に落ちる（関門は sumie にも同じ並びを渡す）。字ごとの代わりの書体（和文だけ M PLUS 1p。M PLUS 1p を先に書いた行は、全部が M PLUS 1p。`BCB: …` の行は、B と空白だけが CFF の書体で、ほかは Noto Serif）。壊れた宣言は捨てる |
| `weight.svg` | FR-TX-03 | Noto Sans の 5 つの太さへの割り当て（200 は 100、500 は 400、600 は 700、800 は 900 の書体）と `bolder`・`lighter`。範囲の外の 0 は捨てる。傾きと、300 の斜体（斜体の書体は 1 つ）。幅の違う書体はないので、`condensed` は何も変えない |
| `size.svg` | FR-TX-03 | 単位と名前の大きさ。負の大きさは捨てて受け継ぎ、0 は出ない。`font` の一括（書かないものは戻る・家がなければ大きさも含めて全部捨てる）。`font-size-adjust`（x の高さを合わせる。書体ごとの高さで割る）。`scale` と viewBox の下 |
| `ex.svg` | FR-TX-02・03 | **既知の差**：Chrome の ex は書体の x の高さ（Noto Sans で 0.536em）、sumie は 0.5em（ADR-219 (10)）。大きさ・`dx`・`letter-spacing` の ex。ほかの例には ex を使わない |
| `variant.svg` | FR-TX-03 | Source Sans Pro の小型の大文字・数字の形・分数・序数・上付きと下付き。合字を止める 3 つの書き方（この行だけ Noto Serif。ffi が離れる）。unicase は大文字だけが小さくなる。この書体は petite-caps（`pcap`）を持たないので、小型の大文字（`smcp`）になる。titling-caps（`titl`）で変わるのは数字だけ（差が小さく、関門の数え方では見つからない。組版の試験で見る）。M PLUS 1p は東アジアの feature を持たないので変わらない。Noto Sans の数字は初めから等幅で高さがそろっているので、`tabular-nums`・`lining-nums` では変わらず、`oldstyle-nums proportional-nums` で変わる。壊れた値は捨てる |
| `features.svg` | FR-TX-03 | `font-kerning: none` で間が広がる。`smcp`・`onum`・`zero`・`liga 0` は `font-variant` の同じ名前の指定と同じ形。`ss01` は I・Ï に上下の線、`cv02` は g の形、`case` は @ の高さ、`sups`・`subs`・`numr` は数字（と x）の大きさと高さ、`frac` は分数。`font-feature-settings` は `font-variant`・`font-kerning` より後に当たる。`font-kerning: none` でも `'kern' 1` を書けば詰まる。値は代わりの番号（`'aalt' 2`）・`on`・`off` も。`'vert' 1` は横書きでも当たる（鉤括弧と長音が縦の形になる）。カーニングは tspan の境をまたいで効く。知らない札（zzzz）と壊れた宣言は何も変えない |
| `spacing.svg` | FR-TX-04 | `letter-spacing` が 0 でなければ合字をほどく（0 と `normal` は残す）。em は px で、% は割合のまま受け継ぐ（% は文字の大きさに対する）。`word-spacing` は切れない空白にも当たる。結合の記号は離れない |
| `text-length.svg` | FR-TX-04 | 左右の線に合う（字の間を伸ばす・縮める、字ごと伸ばす・縮める）。0 と負は無視。tspan だけ・入れ子・`text-anchor: end`・% 。右の線に合わないのは 3 行（0 と負のほかに）：tspan だけの指定（線に合わせていない。後ろの字は、間 1 つ分だけ余分に離れる）、塊 2 つ（`x` で 2 つ目が動くので、右の線を越える）、`letter-spacing` つきの `spacingAndGlyphs`（最後の字の後ろの間も長さに数えるので、字は右の線の手前で終わる。`letter-spacing` のため合字もほどける）。入れ子では、外側の広げが内側の 1 字目の後ろに入る（ADR-227 (2)） |
| `white-space.svg` | FR-TX-07 | 畳む・残す。空白は tspan の境をまたいで畳む。改行とタブは空白 1 つ。`white-space`・`white-space-collapse` が `xml:space` に勝つ（どちらも逆の値の `xml:space` を付けてある）。切れない空白・全角の空白・em 空白は畳まない（全角の空白だけは M PLUS 1p から来る）。`pre-line` は畳み、`break-spaces` は残す |
| `style.svg` | FR-TX-03・07 | 根の `xml:space` と `g` の `white-space` は text に届かず、空白は畳む。`text-transform`（CSS だけ。属性は効かない）の大文字（ß は SS、ﬁ は FI、ŉ は ʼN、ǰ は J̌、ΐ は Ϊ́）・語頭だけ・小文字（語の終わりの Σ は ς）。`style` 属性の `font-size`・`letter-spacing` は単位のない数を受ける。`display: contents` の tspan は、書いた色と `x` を無視して中の字を描く。text に付けたら何も描かない |
| `empty.svg` | FR-TX-08 | 塗りつぶす filter を、字のある text（A）・空（B）・畳まれて消える空白（C）・残した空白（D）・大きさ 0（E）・`display: none` の tspan だけ（F）に掛ける。塗られるのは A・D・E（ADR-227 (7)：大きさ 0 の字でも、範囲が `userSpaceOnUse` なら描く。resvg は 6 つとも塗る）。箱の割合の範囲（下の段）では、大きさ 0（H）と幅のない字だけ（J）は塗られず、`visibility: hidden`（I）と残した空白（K）は塗られる。hidden は `userSpaceOnUse` でも塗られる（L）。箱の空な群（変形のない `g` の中身が E だけ）の中では、Chrome は E も塗らない（この形は、文字では決めていないので、例に入れていない） |
| `paint.svg` | FR-TX-08 | グラデーションと pattern の箱は text 全体。線・`paint-order`・破線・継ぎ目。半透明の塗りと線は字ごとに重なって濃くなり、`opacity` では濃くならない。反転 |
| `large.svg` | FR-TX-08・16 | 画素の格子に寄せない大きな字（256 px 超）を、窓から一部だけ見せる：合成の太字・合成の斜体・丸い角の太い線・細い線・点線・太字の破線。下は、字を詰めて重ねた `clipPath`・字の入った pattern で塗った太字・`geometricPrecision` の字・回した字・`font-size` 20000（10000 で頭打ちになり、`scale(.001)` で 10 px）。**見込みは Chrome で撮っていない**（決まりは 1 つずつ Chrome で測ったもの。ADR-267 の起動の上限のため）。ゴールデンの入力 |
| `overlap.svg` | FR-TX-08 | 詰めて重ねた太い線つきの字。塗りと線の順は、`letter-spacing` だけなら字の並び全体で「塗り → 線」、tspan の境・`x`・`dx`・`rotate` で分かれた区切りの境では、後の区切りの塗りが前の区切りの線に重なる（ADR-227 (4)）。`paint-order: stroke` ではその逆。下の 3 行：同じ色の空の tspan と `a` の境・`dy` の当たる字（`0` でも）・`textLength` の字ごとでは区切り、代わりの書体への切り替わり（片仮名）・合成の小型の大文字では区切らない |
| `tspan-effects.svg` | FR-TX-08 | tspan と文字の中の `a` の `opacity`・`filter`・`mask`・`clip-path`・`mix-blend-mode` が、その字だけに効く。割合で書いた範囲（objectBoundingBox の clipPath）は、tspan でなく text 全体の箱で解く |
| `placement.svg` | FR-TX-08 | 1/8 画素ずつずらした字（横は 1/4 画素・縦は整数に寄せる）、回転・傾き・反転・拡大、256 px を超える字、図の端で切れる字 |
| `small.svg` | FR-TX-08 | 0.8〜18 px の字・細い線・縮める変形。整数の大きさは既知の差 |
| `containers.svg` | FR-TX-08 | clipPath・mask・pattern・marker・symbol（viewBox の幅で字が切れる）・`use`（文脈から書体と大きさを受け継ぐ）・filter・入れ子の svg・`switch`・objectBoundingBox の clipPath・群の不透明度・tspan に付けたグラデーション（箱は text 全体） |
| `use-context.svg` | FR-TX-08 | 同じ text を違う文脈から使う `use`（覚えの鍵に要るもの。m5-plan.md §3.4）。規則 `g > text`・`g > text > tspan` は影の木の中で照らすので、`g` を通した 1 行目と 3 行目は太字と赤い斜体、text を直に指す 2 行目はどちらも当たらない（resvg は 3 行とも当てる）。symbol の中の `x="20%"`・`x="100%"`（終わり揃え）・`textLength="30%"` と、入れ子の svg の中の `dx="5%"` は、その `use` か svg の幅の割合 |
| `fe-image.svg` | FR-TX-08 | feImage の参照先の文字。**Chrome は、参照先に文字があると、参照先の全体を「プリミティブの領域 ÷ 図の大きさ」の比（この例は 0.75 × 0.4）で縮める**（図形だけなら縮めない。resvg はどちらも縮めない）。参照先に描く木の `text` があれば（空の `text`・見えない `text`・`use` の中の `text` でも。`display: none`・`defs`・clipPath の中は数えない）、% がなくても、% の長さを書いた参照先と同じ道（ADR-209 (1)(e)）を通す（ADR-251 (11)。コードは T） |
| `japanese.svg` | FR-TX-09 | かな・漢字・約物・半角と全角・濁点の合成・異体字（右の字だけ形が違う 5 組）・英文との混ざり・合成の太字の線。根の `lang="ja"` は、この書体では何も変えない |
| `japanese-trim.svg` | FR-TX-09 | 約物の並び。試験の書体は `halt` を持たないので、`text-spacing-trim` のどの値でも**詰まらない**（ADR-226 (3)）。詰まる例は、システムの書体か組み立て器の書体で作る |
| `latin.svg` | FR-TX-10 | カーニング・合字・分数・合成済みの字と結合の記号（2 つ重ね・ベトナム語）・ギリシャ・キリル・`locl`（セルビア語の斜体・ルーマニア語のコンマ。`lang` と `xml:lang`。ルーマニア語は差が小さく、関門の数え方では見つからない。組版の試験で見る）・見えない字（ソフトハイフンなど）。点線の丸 ◌ だけは Amiri から来る |
| `spaces.svg` | FR-TX-07・10 | 幅の違う空白とハイフン 16 字。Yellowtail はほとんどを持たないが、書体を替えずに、決まった幅の空きと `-` の字形で描く（下の Noto Sans は全部を持つ）。U+2012・3000 は、ふつうの字と同じに持つ書体を探す（U+2212 は Yellowtail が持つ） |
| `separators.svg` | FR-TX-07 | 行と段落の区切りの字（U+2028・2029）。Chrome は、ウェブの書体では、書体が字形を持っていても空白 1 つ分。sumie は書体の字形の送り（ADR-223 (6)。システムの書体の Chrome と同じ）なので、Noto Sans の行は**試験の書体だけの既知の差**になる。Source Sans Pro の行の見込みは、どちらも空白 1 つ分（字形がない） |
| `indic.svg` | FR-TX-13 | **既知の差**：Chrome は、インド系の文字を並べ替えて組む。sumie は v1 では並べ替えず、警告を付けて描く |
| `aat.svg` | FR-TX-10 | `tests/fonts/aat/` の書体の `morx`（序数・時刻のコロンと、x か文の終わりの前の斜線つきの 0・矢・合字・消す ~）・`kerx`（対・記号の結び）・Apple の `kern`（上がる数字）・`trak`（大きさで変わる字の間）。resvg の絵と `crates/sumie/tests/aat_fonts.rs` の期待値で確かめた：Chrome はウェブの書体の AAT の表を読まない。だから AAT と AAT Kern（GSUB・GPOS も持たない）の行は素の並びになり（`Ham 19` の行の小型の大文字は、Chrome は合成、resvg と sumie は `morx` の字形）、下の 2 行（Mixed・Track。GPOS の `kern` を持つ）は、GPOS のカーニングだけが効いて、`morx`・`trak` は効かない |
| `variable.svg` | FR-TX-14 | Roboto Flex の `wght`・`wdth`（25〜151 に収まる。`30%` は 30、`180%` は 151）・`slnt`（`italic` と `oblique` は軸の端の −10、`5deg` は −5。`-5deg` は軸が正に動かないので立ったまま。軸で傾くので合成では傾けない）・`opsz`（大きさで変わる。`font-optical-sizing: none` で止まる）。`font-variation-settings` が太さの指定に勝つ。知らない軸は無視 |
| `formats.svg` | FR-TX-15 | CFF の字（この書体の B は、下に小さな「CFF」の字がある）の塗り・詰めた字・合成の斜体・glyf の書体との混ざり。TTC は試験の書体にない |
| `sbix-stroke.svg` | FR-TX-15 | 上と同じ CFF の書体は `sbix` も持つ。**Chrome は、`sbix` を持つ書体の字の線を引かず、線の色で字を塗る**（`fill: none` でも塗る）。合成の太字にもならない（斜体の合成はする）。sumie がどう描くかの決めは、まだない |
| `rendering.svg` | FR-TX-16 | `optimizeSpeed` は合字だけをやめる。`font-variant-ligatures: common-ligatures` か `'liga' 1` も書けば、合字は残る。塗り方はどれも同じで、`shape-rendering` も効かない。文字の大きさ × 変形の倍率は 1/100 画素に切るので、縮めた小さい字の長い行は、切らない `geometricPrecision` の行と右の端で 1 画素ほどずれる（ADR-228 (4)。関門の 2% には掛からないほど小さい差） |
| `synthesis.svg` | FR-TX-17 | 太字・斜体・両方の合成と `font-synthesis` で止めること。500 は太らせず、600 は太らせる（間の 501〜599 は、Chrome はウェブの書体では太らせず、sumie は太らせる既知の差。ADR-227 (1)）。小型の大文字の合成（é は É、ß は SS、合字の ﬁ は FI。縮めた大きさは画面の px で整数に四捨五入する：24.5 px の 0.7 倍は 17 px。Chrome と同じ。ADR-250 (4)）。`el` ではアクセントを落とす（`άυ` は ΑΫ、`ΐ` は Ϊ。1 字の語の ή だけは Ή のまま）。合成の太字の線・`oblique 30deg`（傾きは角度に依らず `italic` と同じ）。`oblique 0deg` だけは傾けない（Chrome は、ウェブの書体では 14 度に足りない角度も傾けない。システムの書体では傾けるので、sumie はそちらに合わせる。ADR-227 (1)。この例には入れていない）。太らせの幅は、描く大きさ 9 px 以下で大きさの 1/24、36 px 以上で 1/32。変形で縮めた字は、縮めたあとの大きさで決まる |
| `chart.svg` | 全体 | よくある棒グラフ（題・目盛り・値・回した軸の名前・指数・出どころ）。和文と英文の混ざった太字の題 |
