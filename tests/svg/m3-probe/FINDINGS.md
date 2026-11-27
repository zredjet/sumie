# M3 の照らしの読み取り（単位 A）

`README.md`（`probe --set m3` が書いた表）と `local/decide/m3-diff-examples.html`（絵を並べた頁。git の外）から読み取った
こと。決めるのはユーザー（ADR-113 (9)）。数は乗算済みの RGBA8 の成分の差で、「同じ」は全画素が同じこと。「塗った所」は
どちらかの α が 0 でない画素（透明な地を数に入れない数）。Chrome は 158.0.8127.37（`--disable-gpu`）、resvg は Kura の設定の
0.48.1（画像を描かない）。「候補」は `crates/sumie-tools/src/probe_m3.rs`・`probe_m3_cases.rs` の式、「基準の絵」は同じ相手で
描いた、決まりどおりの形の SVG（変形や矢を書き下したもの）。1 回目のレビュー（重大 4・中 10・軽微 11）を受けて試しと候補を
足し、読み取りを書き直した。

## グラデーション

- 補間は乗算しない色で、8 ビットへは四捨五入。resvg はこの式と ±1 で同じ（不透明な `grad-lin-opaque`・spread・2 つの円・
  objectBoundingBox・skew は全画素が同じ。半透明の `grad-lin-alpha` は 50%・`grad-lin-semi` は 63% の画素が同じで、残りは ±1）。
  乗算済みで補間すると、赤 → 透明な青の真ん中が (127,0,0,127) になり、resvg・Chrome の (63〜64,0,63〜64,127) と違う
- Chrome は同じ式に 8 × 8 の順序ディザを足す：x と x ^ y の下 3 ビットを互い違いに並べた番号 M（0〜63）から
  (2M − 63)/128 を乗算済みの r・g・b に足し、[0, α] に切り詰めて四捨五入する。この候補と `grad-lin-opaque`・`grad-lin-alpha`
  は全画素が同じ、`grad-lin-semi` は 99.9%、`grad-dither`（黒 → #202020）は 93.8% が同じ（残りは ±1）。足す量は画素の絶対の
  位置だけで決まる（周期は縦横とも 8）。resvg は揺らさない
- `color-interpolation="linearRGB"`（`grad-linear-rgb`）：Chrome は linearRGB で補間する（候補と ±1、差は 0.12）。resvg は無視して
  sRGB で補間する（Chrome と最大 74 違う）。ADR-17 の「グラデーションの color-interpolation は無視する（resvg・Chrome と同じ）」
  の前提は Chrome については誤り
- 焦点が円の外（`grad-rad-focal-out`・reflect・repeat の版）と円の上（`grad-rad-focal-edge`）：resvg・Chrome とも SVG 2 の
  2 つの円の円錐（円錐の外は透明）と同じ（±1）。焦点を円の縁や内に寄せる形とは最大 255 違う。`fr` も 2 つの円の式どおり
- stop の決まり（同じ offset の境・前より小さい offset を前の値に）は両方とも同じ
- 塗らない場合（点の試し）：
  - stop が 0 なら、Chrome は代わりの色も使わず塗らない（resvg は代わりの色を使う）
  - objectBoundingBox の箱の高さが 0 なら、両方とも代わりの色を使う（`grad-obb-zero-fallback`。代わりの色は青）。代わりの色が
    なければ、2 つの stop の形は両方とも塗らない。stop が 1 つの単色の形（`grad-obb-zero-onestop`）は、Chrome が塗らず、resvg
    は単色で塗る
  - `gradientTransform="scale(0)"` は Chrome が塗らず、resvg は何かの色で塗る
  - 種類の違う参照先（rect）の代わりの色は、Chrome が使い、resvg は使わない
  - href の先の属性（gradientUnits・x2）は両方とも受け継ぐ（`grad-href-attrs`）

## pattern

- Chrome はタイルを描く座標系の解像度の格子で描き、実数の重みの双線形で繰り返して写す：`pat-rotate`（rotate(30)）で
  「8 × 8 のタイルを双線形で写す」候補と全画素が同じ
- タイルの格子の大きさは切り上げ：3.3・3.5・4.2 のタイル（`pat-frac-33`・`pat-frac`・`pat-frac-42`）で、切り上げた格子（4・4・5）
  に中身を引き伸ばして描き、元の大きさに戻して双線形で写す候補と全画素が同じ。四捨五入した格子（3・4・4）は 3.3 と 4.2 で違う
  （平均 6.9・2.6）。全体にぼけるが、理想の面積の絵との差は resvg より小さい（3.5 で平均 0.6 対 21）
- 縦横で倍率の違う変形（`pat-scale-xy`）と skew（`pat-skew`）の格子の決まりは決まらない：どの候補とも平均 3.9〜14 違う
  （skew は列の長さの格子 4 × 5 がいちばん近い。平均 6.4）。拡大（`pat-scale-up`）と回して拡大（`pat-rot-scale`）は、描く座標系の
  格子の候補と平均 0.7・1.7（ユーザー単位の格子を引き伸ばす候補とは平均 42〜46）。格子の決まりの細部は単位 E で照らす
- resvg は違う：画素に揃えて描くので、`pat-frac` では大きさのそろわない四角（理想との平均 21）、`pat-offset` では鋭い四角
  （平均 4.6）。`pat-rotate` は理想に近い（平均 1.5）が Chrome とは最大 26 違う
- 点の試し：入れ子・viewBox・objectBoundingBox の単位（タイル 50 の繰り返し）・中身の単位・href の中身・幅 0（代わりの色）・
  箱の高さが 0（代わりの色）・タイルの外の中身を描かない（overflow=visible でも）は、両方とも同じ

## mask

- 輝度は sRGB の値に 0.2126・0.7152・0.0722（Rec.709）の実数の重み：丸めの分かれる 12 色（`mask-lum-coef`・`mask-lum-coef2`）で
  Chrome と全画素が同じ。0.2125・0.7154・0.0721 の組とも、8 ビットの整数の重み 54・183・19 ÷ 256 とも ±1 違う色がある。
  resvg は ±1
- mask に `color-interpolation="linearRGB"` があると、Chrome は linearRGB に直してから輝度を求める（灰 #808080 で α 55。resvg は
  無視して 128）
- `mask-type: alpha` は α だけ（両方とも同じ）。輝度 × 中身の α も同じ式（±1）
- `<mask>` の `mask` 属性（mask の上の mask）は、Chrome が使わない（resvg は使う。要件 FR-CO-03 は「mask への mask」と書いて
  いる）
- CSS の `-webkit-mask: url(#m)`・`mask-image: url(#m)` は Chrome が使う（resvg は使わない）。見つからない mask・clip-path の参照
  は、両方とも参照がないものとして描く
- 領域（既定の −10%〜120%・userSpaceOnUse）・中身の objectBoundingBox は両方とも同じ

## clip

- 1 つの子の縁は、同じ形を塗った縁とほぼ同じ（`clip-edge`：Chrome は自分の塗りと最大 3、`clip-rotated-rect` は最大 1。resvg は
  同じ）。入れ子の svg の切り取りの縁は、同じ矩形の clipPath と同じ（両方とも）
- 子の和：子が少ないと、Chrome は 1 つの形に合わせる。x=50.5 で接する 2 つの rect（`clip-seam`）の継ぎ目は α 255 で、全面の
  rect と全画素が同じ。同じ円を 2 つ持つ clipPath（`clip-twice`）は、1 つの円の clipPath と全画素が同じ。重なる 2 つの円
  （`clip-union`）は 1 つのパスにした塗りと最大 49（8 超は 0.30%。形を合わせる計算の丸めと見られる）。resvg は子ごとの被覆を
  重ねる（継ぎ目は α 191）
- 子が多いと、Chrome も子ごとに重ねる：同じ継ぎ目にキャンバスの外の小さな rect を 60 足すと（`clip-seam-many`）、継ぎ目は
  α 191 ほど（最大 63）。切り替わる子の数は照らしていない
- 点の試し：
  - 両方とも同じ：clip-rule・clipPath への clip-path・子の clip-path・単位・中の use・子の線を使わない・子の opacity を使わない・
    visibility=hidden の子を使わない・子の g を使わない
  - CSS の基本の形（circle・inset・polygon・path・xywh・shape）は Chrome だけが描く
  - 参照の箱（Chrome）：書かなければ stroke-box（線の外の半分も残る。`clip-css-default-box`）、`fill-box` は線の外を切り、
    `stroke-box` は残す。% はその箱に対して（`clip-css-percent-box`：50..100 の rect の `inset(0 50% 0 0)` は 50..75 が残る）、
    `view-box` なら表示の領域に対して（`clip-css-view-box`）

## 不透明度と混ぜ方

- 不透明度は四捨五入（.5 で α 128、.5 × .5 で 64。両方とも）
- 塗りだけ・線だけのパスの opacity は、fill-opacity・stroke-opacity で描いたのと全画素が同じ（両方とも）。塗りと線のある
  パス・重なる子の g は層に描く（重なりも 1 度）
- 16 の混ぜ方は W3C の式（`f64`・四捨五入）と Chrome が ±1 で同じ。resvg は分離できない 4 つのうち 3 つ（hue 最大 7・
  saturation 2・color 17）で式と違う（luminosity は ±1）
- 隔てた群を作るもの（Chrome）：opacity < 1・isolation: isolate・clip-path・mask・filter。作らないもの：ふつうの g・transform・
  mix-blend-mode: normal・use・入れ子の svg（resvg は入れ子の svg も隔てる）。根の background-color は混ぜ方の地にならない
  （Chrome。resvg は地にする）

## marker

- 閉じた部分パスの頭と尻（`marker-closed`・`marker-polygon`）：Chrome は頭も尻も、閉じる区間と最初の区間の二等分に向ける
  （矢を変形で置いた基準の絵と、塗った所の 91% が同じ。残りは回した矢の縁）。resvg は頭を最初の区間・尻を閉じる区間に
  向ける（基準の絵と最大 255）。部分パスが 2 つの形（`marker-closed-two`）と `z` のあとに続く区間（`marker-after-z`）は絵を見る
- 弧（`marker-arc`）：resvg は弧を分けた 3 次曲線のつなぎ目にも mid の marker を描き、Chrome は命令の頂点だけ（SVG 2 のとおり）
- viewBox と `preserveAspectRatio` の slice（`marker-viewbox-par`）：Chrome は marker の箱で切り、resvg は切らない
- rect の marker（`marker-on-rect`）：Chrome は描かず、resvg は描く（ADR-87 (3) で SVG 2・resvg に合わせると決めたもの）
- ほかの形（折れ線・曲線の向き・単位・overflow・文脈の塗り・CSS のまとめ・refX の言葉）は、縁の反エイリアスのほか同じ

## 画像（resvg は描かないので Chrome とだけ）

- 拡大（既定・optimizeSpeed・optimizeQuality・`-webkit-optimize-contrast`）：双線形で、重みを 1/16 刻みに切り捨て、8 ビットの
  整数で混ぜて切り捨てる。この候補と 97% の画素が同じ（残りは境の列の 1 段のずれ。最大 16）。実数の重みの双線形とは平均
  3.7・双 3 次とは平均 4.9 以上違う。回したとき（`img-rotate`）も同じ候補と、塗った所の 95% が同じ（残りは画像の縁）
- `pixelated`・`crisp-edges` の拡大は最近傍（全画素が同じ）
- 縮小：縮める比が 1/2 以下（元 ÷ 描く大きさが 2 以上）なら、2 × 2 の和を 4 で割って切り捨てる段（mipmap）を選び、その段から
  1/16 の双線形で写す。16・24・32 画素への縮小と、`-webkit-optimize-contrast` の縮小は全画素が同じ。比が 1/2 より大きい
  縮小（40・48・56 画素と、縦横で比の違う 24 × 48）は段を選ばずに 1/16 の双線形で全画素が同じ（24 × 48 から、段は縮める比の
  小さい方か相乗平均で選ぶと見られるが、どちらかは決まらない）
- `pixelated` の縮小は段を選ばない最近傍：標本の位置は floor((x + 0.5) × 比) で、比を 1/65536 の刻みに切り捨ててから掛ける
  （全画素が同じ。実数の比のままだと 44% しか同じでない）

## 細い線

- resvg と Chrome は太さ 1 の線（`hair-angles`）で全画素が同じ、太さ 0.5・折れ線・重なり・密な折れ線で ±1
- 区間ごとに主軸の列で 2 画素に分ける候補は、塗った所の 15〜30% しか同じでない（最大 20）。差は端だけでなく線の胴にもある
  （y=8.4 の水平の線で Chrome は 27/228、候補は 25/230。Skia が小数の位置を刻んでいると見られる）。式は単位 F で照らして決める

## CSS

- use の中身への CSS（Chrome。地は規則に当たらない path にした）：参照先は影の根の子として照らす（`:first-child`・
  `:only-child` に当たる、`svg rect`・`defs > rect`・`svg #g rect`・`:not(defs) > rect`（親が要素でない）・`use > rect`・use に書いた
  属性の規則（`[data-x] rect`）は当たらない、写した g の中の `>`・`+` は当たる、symbol は `symbol > rect` に当たり
  `svg > rect` には当たらない）。resvg は元の位置で照らす。結果の細部は README の「影の木の照合」の表を見る
- 個別の変形（translate・rotate・scale）は Chrome が translate → rotate → scale の順に掛け、そのあとに transform を掛ける
  （`css-order`・`css-indiv-and-transform`。resvg は読まない）
- 3 次元の関数：Chrome は原点の移動まで含めて 4 × 4 の行列を掛け、2 次元の 6 項（m00・m10・m01・m11・m03・m13）を取る（w の行は
  捨てる）。この決まりで書き下した matrix の基準の絵と、`css-3d-perspective`・`css-3d-rotatex`・`css-3d-matrix3d`・
  `css-3d-persp-origin`（原点 50 50 で (−25, −25) ずれる）・`css-3d-persp-rotatey-origin0` の全画素が同じ
- `transform-box`（fill-box・content-box・view-box・stroke-box・g の fill-box）は Chrome が描く。stroke-box は線の箱の左上
  （20,20）を原点にした基準の絵と全画素が同じ
- `display: contents`：g・use・入れ子の svg は子を描き、rect・a は描かない（Chrome。resvg は rect も a も描く）
- rect の `inline-size`・`block-size` は幅・高さになる（Chrome）
- 根の border・padding・margin・border-radius・position と rect の outline は、Chrome が中身をずらすか切って描く（ADR-113 (2) で
  既知の差にすると決めたもの）
