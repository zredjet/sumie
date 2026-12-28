# M6（文字の残り）の例

M6 で描く文字の機能の例（手で書いたもの）。`../m5/` と同じく、書体は `tests/fonts/` のものだけ。まだ描かないものは断る（`NotYet`）。
見込みの確かめ方は `../m5/README.md` と同じ。

| ファイル | 項目 | 見込み |
|---|---|---|
| `text-path.svg` | FR-TX-01 | 曲線・途中で切れた道・閉じた円（始まりの点で止まり、残りの字は出ない）・path の `transform`・終わりからはみ出す字は出ない・`startOffset`（長さと %）と `text-anchor`・中の tspan の `dy`。後に続く字は、道の終わりの点から並ぶ。text の `x` は、道の始まりからのずれになる。ない道の textPath は何も出さず、**後に続く字は y = 0 へ落ちる**（図では「before」の右上の「after」。sumie も真似る。M6 の計画の Q5）。`textPath` の `opacity`。`startOffset` は path の `pathLength` の単位で数える（Chrome。resvg は無視する）。`pathLength="0"` では、長さの `startOffset` は何も出ず、% は道の本当の長さに対する |
| `text-path-attribute.svg` | FR-TX-01 | SVG 2 の口。Chrome は textPath の `path` 属性と `side="right"` を受け、rect を指す `href` は受けない（何も出ない）。resvg は逆に、前の 2 つを無視し、rect に沿って描く |
| `decoration.svg` | FR-TX-05 | 下線・上線・取り消し線。線の塗りは、`text-decoration` をいちばん近くで書いた要素のもの（塗りだけを替えた子では変わらず、取り消し線も書いた子では、親の下線も子の塗りになる）。太さと位置は、字の大きさごとに変わる。g・y・p の下に出る所では下線が切れる。子の `none` では消えない。`dy` と `rotate` の字では線も動く。塊ごと。まとめの指定の太さは効き、色は効かない（字の塗りのまま）。線の形（二重・点・破線・波）も効く |
| `baseline.svg` | FR-TX-06 | `dominant-baseline`・`alignment-baseline` の値ごとの上下と、`baseline-shift`（sub・super・長さ・%・入れ子・`dy` との組）。灰色の線が `y`。`middle`・`central`・`mathematical`・`hanging`・`text-before-edge`（`before-edge`）は、この順に大きく下へ動き、`ideographic`・`text-after-edge`（`after-edge`）は上へ動く。`auto`・`alphabetic`・`baseline` は動かない。`baseline-shift` は正の値と super が上、負の値と sub が下。`text` に直に書いた `baseline-shift` も、tspan に書いたのと同じに動く（resvg は動かさない） |
| `vertical.svg` | FR-TX-11 | 縦書き。右から：句読点とかぎ括弧（縦の字形）・和文と寝かせたラテン文字・中央と下の寄せ・字の間・`text-orientation` の upright と sideways・下線と大きさの違う字・`textLength`・`x` で並べた 2 行。灰色の縦線が `x` で、字の真ん中が乗る（sideways はベースライン） |
| `rtl.svg` | FR-TX-12・16 | 右から左の文字。つながったアラビア文字・右寄せの始まり（`direction="rtl"`）・中央と終わりの寄せ・ラテン文字と数字と括弧の混ざり・色を替えた tspan・下線・`bidi-override`・`textLength`・字の間・`x` で並べた 2 行・`rotate`。ヘブライ文字の四角は、試験用の書体（`tests/fonts/made/`）の字形 |
