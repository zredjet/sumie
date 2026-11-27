# M3 の照らしの読み取り（単位 A）

`README.md`（`probe --set m3` が書いた表）と `local/decide/m3-diff-examples.html`（絵を並べた頁。git の外）から読み取った
こと。決めるのはユーザー（ADR-113 (9)）。数は乗算済みの RGBA8 の成分の差。Chrome は 158.0.8127.37（`--disable-gpu`）、
resvg は Kura の設定の 0.48.1（画像を描かない）。「候補」は `crates/sumie-tools/src/probe_m3.rs` の式。

## グラデーション

- 補間は乗算しない色で、8 ビットへは四捨五入：resvg はどの試しでも候補と同じ画素（`grad-lin-*`・`grad-pad`・`grad-reflect`・
  `grad-repeat`・`grad-rad-*`・`grad-obb-ellipse`・`grad-skew`・`grad-hard`）。乗算済みで補間すると、赤 → 透明な青の真ん中が
  (127,0,0,127) になり、resvg・Chrome の (63〜64,0,63〜64,127) と違う
- Chrome は同じ式に ±1 の揺れ（ディザ）を足す：どの横のグラデーションでも行ごとに値が揺れ（`grad-lin-opaque` で 256 列のうち
  232 列）、候補との差は最大 1。揺れは位置で決まる規則的な模様（2 行ごとの格子に、色の端数で `+`・`-` が出る。周期は横 16
  画素でもない）。resvg は揺らさない
- 焦点が円の外（`grad-rad-focal-out`）：resvg・Chrome とも SVG 2 の 2 つの円の円錐（円錐の外は透明）と同じ（差 ±1）。焦点を円の
  縁に寄せる SVG 1.1 の形とは最大 255 違う。`fr`（`grad-rad-fr`・`grad-rad-fr-big`・`grad-rad-focal-fr`）も 2 つの円の式どおり
- stop の決まり（同じ offset の境・前より小さい offset を前の値に）は両方とも同じ
- 塗らない場合（点の試し）：stop が 0 なら、Chrome は代わりの色も使わず塗らない（resvg は代わりの色を使う）。
  objectBoundingBox の箱の高さが 0 なら、両方とも代わりの色があれば使い、なければ塗らない（stop が 1 つの単色でも Chrome は
  塗らず、resvg は塗る：初めの回の `grad-obb-zero-none`）。`gradientTransform="scale(0)"` は Chrome が塗らず、resvg は何かの色で
  塗る。種類の違う参照先（rect）の代わりの色は、Chrome が使い、resvg は使わない

## pattern

- Chrome はタイルを描く座標系の解像度の格子で描き、双線形（重みは細かい。下の画像の 1/16 とは違う）で繰り返して写す：
  `pat-rotate`（rotate(30)）で「8 × 8 のタイルを双線形で写す」候補と同じ画素。タイルの画素の大きさが整数でないと（`pat-frac`
  の 3.5）、4 画素に切り上げた格子に中身を引き伸ばして描き、3.5/4 で写す候補と同じ画素（全体にぼける）。タイルの原点が半端
  （`pat-offset`）でも面積の理想と同じ画素
- resvg は違う：`pat-frac` では大きさのそろわない四角（理想との平均の差 21）、`pat-offset` では画素に揃えた鋭い四角（平均 4.6）、
  `pat-rotate` は理想に近い（平均 1.5）が Chrome とは最大 26 違う
- 拡大（`pat-scale-up`）は Chrome も resvg も描く座標系の解像度のタイル（ユーザー単位の 4 × 4 の格子を引き伸ばす候補とは平均
  42〜46 違う）
- 点の試し：入れ子・viewBox・objectBoundingBox の単位・中身の単位・href の中身・幅 0（代わりの色）・タイルの外の中身を描かない
  （overflow=visible でも）は、両方とも同じ

## mask

- 輝度は sRGB の値に 0.2125・0.7154・0.0721（`mask-lum` で Chrome と候補が同じ画素。resvg は ±1）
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
  同じ）
- 重なる 2 つの子の和の縁（`clip-union`）は、Chrome が 1 つのパスに合わせた塗りと最大 49 違う（8 超が 0.30%）。子ごとの被覆を
  重ねた形（1 − (1 − a)(1 − b)）と見られる
- 入れ子の svg の切り取りの縁は、同じ矩形の clipPath と同じ（両方とも）
- 点の試し：clip-rule・clipPath への clip-path・子の clip-path・単位・中の use・子の線を使わない・子の opacity を使わない・
  visibility=hidden の子を使わない・子の g を使わないは、両方とも同じ。CSS の基本の形（circle・inset・polygon・path・xywh・shape、
  % は fill-box、`view-box` の箱）は Chrome だけが描く

## 不透明度と混ぜ方

- 不透明度は四捨五入（.5 で α 128、.5 × .5 で 64。両方とも）。塗りか線の片方だけのパスの opacity は、fill-opacity で描いたのと
  同じ画素（両方とも）。塗りと線のあるパス・重なる子の g は層に描く（重なりも 1 度）
- 16 の混ぜ方は W3C の式（`f64`・四捨五入）と Chrome が ±1 で同じ。resvg は分離できない 4 つ（hue 最大 7・saturation 2・color 17）
  で式と違う
- 隔てた群を作るもの（Chrome）：opacity < 1・isolation: isolate・clip-path・mask・filter。作らないもの：ふつうの g・transform・
  mix-blend-mode: normal・use・入れ子の svg（resvg は入れ子の svg も隔てる）。根の background-color は混ぜ方の地にならない
  （Chrome。resvg は地にする）

## marker

- 弧（`marker-arc`）：resvg は弧を分けた 3 次曲線のつなぎ目にも mid の marker を描き、Chrome は命令の頂点だけ（SVG 2 のとおり）
- viewBox と `preserveAspectRatio` の slice（`marker-viewbox-par`）：Chrome は marker の箱で切り、resvg は切らない
- rect の marker（`marker-on-rect`）：Chrome は描かず、resvg は描く（ADR-87 (3) で SVG 2・resvg に合わせると決めたもの）
- ほかの形（向き・単位・overflow・文脈の塗り・CSS のまとめ・refX の言葉）は縁の反エイリアスのほか同じ

## 画像（resvg は描かないので Chrome とだけ）

- 拡大（既定・optimizeSpeed・optimizeQuality・`-webkit-optimize-contrast`）：双線形で、重みを 1/16 刻みに切り捨て、8 ビットの整数で混ぜて切り捨てる候補と
  97% の画素が同じ（残りは境の列の 1 段のずれ。最大 16）。f64 の双線形とは平均 3.7・双 3 次とは平均 4.9 以上違う
- `pixelated`・`crisp-edges` は最近傍（同じ画素）
- 縮小：比が 1/2 以下なら 2 × 2 の平均の段（mipmap）を選び、その段から 1/16 の双線形で写す候補と ±1（16・24・32 画素へ）。
  少しの縮小（56）は 1/16 の双線形と同じ画素

## 細い線

- resvg と Chrome は太さ 1・0.5 の線で同じ画素か ±1（`hair-angles` は同じ）。区間ごとに主軸の列で 2 画素に分ける候補は 95% が
  同じで最大 20（端の扱いが違う）。単位 F で端と継ぎ目を詰める

## CSS

- use の中身への CSS（Chrome）：参照先は影の根の子として照らす（`:first-child`・`:only-child` に当たる、`svg rect`・
  `defs > rect`・`svg #g rect`・`:not(defs) > rect`（親が要素でない）・`use` の属性の規則は当たらない、写した g の中の `>`・`+` は
  当たる、symbol は `symbol > rect` に当たり `svg > rect` には当たらない）。resvg は元の位置で照らす
- 個別の変形（translate・rotate・scale）は Chrome が translate → rotate → scale → transform の順に掛ける（resvg は読まない）
- 3 次元の関数：Chrome は 2 次元に潰す。rotateY(60deg) は横が半分、translateZ と perspective(100px) translateZ(50px) は絵を
  変えない（遠近で 2 倍にしない）。perspective(200px) rotateY(45deg) と matrix3d は平行四辺形（台形にならない）
- `transform-box`（fill-box・content-box・view-box・stroke-box・g の fill-box）は Chrome が描く
- `display: contents`：g・use・入れ子の svg は子を描き、rect・a は描かない（Chrome。resvg は a も描く）
- rect の `inline-size`・`block-size` は幅・高さになる（Chrome）
- 根の border・padding・margin・border-radius・position と rect の outline は、Chrome が中身をずらすか切って描く（ADR-113 (2) で
  既知の差にすると決めたもの）
