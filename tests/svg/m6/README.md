# M6（文字の残り）の例

M6 で描く文字の機能の例（手で書いたもの）。`../m5/` と同じく、書体は `tests/fonts/` のものだけ。M5 の間は断る（`NotYet`）。縦書きと
右から左の文字（FR-TX-11・12）の例は、M6 の計画で作る。見込みの確かめ方は `../m5/README.md` と同じ。

| ファイル | 項目 | 見込み |
|---|---|---|
| `text-path.svg` | FR-TX-01 | 曲線・途中で切れた道・閉じた円（始まりの点で止まり、残りの字は出ない）・path の `transform`・終わりからはみ出す字は出ない・`startOffset`（長さと %）と `text-anchor`・中の tspan の `dy`・後に続く字・text の `x`・ない道は何も出ない。`startOffset` は path の `pathLength` の単位で数える（Chrome。resvg は無視する） |
| `text-path-attribute.svg` | FR-TX-01 | SVG 2 の口。Chrome は textPath の `path` 属性と `side="right"` を受け、rect を指す `href` は受けない（何も出ない）。resvg は逆に、前の 2 つを無視し、rect に沿って描く |
| `decoration.svg` | FR-TX-05 | 下線・上線・取り消し線。線の塗りは、`text-decoration` をいちばん近くで書いた要素のもの（塗りだけを替えた子では変わらず、取り消し線も書いた子では、親の下線も子の塗りになる）。太さと位置は、字の大きさごとに変わる。g・y・p の下に出る所では下線が切れる。子の `none` では消えない。`dy` と `rotate` の字では線も動く。塊ごと。まとめの指定の太さは効き、色は効かない（字の塗りのまま） |
| `baseline.svg` | FR-TX-06 | `dominant-baseline`・`alignment-baseline` の値ごとの上下と、`baseline-shift`（sub・super・長さ・%・入れ子・`dy` との組） |
