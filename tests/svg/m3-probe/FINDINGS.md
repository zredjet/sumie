# M3 の照らしの読み取り（単位 A）

`README.md`（`probe --set m3` が書いた表）と `local/decide/m3-diff-examples.html`（絵を並べた頁。git の外）から読み取った
こと。決めるのはユーザー（ADR-113 (9)）。

- 数は乗算済みの RGBA8 の成分の差で、「同じ」は全画素が同じこと。「塗った所」はどちらかの α が 0 でない画素（透明な地を
  数に入れない数）
- 「候補」は `crates/sumie-tools/src/probe_m3.rs`・`probe_m3_cases.rs`・`probe_m3_more.rs` の式。「基準の絵」は同じ相手で描いた、
  決まりどおりの形の SVG（変形や矢を書き下したもの）
- Chrome は 158.0.8127.37 を `--disable-gpu`（Skia の CPU 描画）で撮ったもの。1/16 の重み・ディザ・mipmap の選び方・画素の
  中心で切る切り取りは CPU 描画の振る舞いで、GPU で描く Chrome とは違いうる。照合の相手（ADR-57 (2)）と同じ描き方に寄せる
  という意味で「Chrome」と書く
- resvg は Kura の設定の 0.48.1（画像を描かない）
- 1 回目のレビュー（重大 4・中 10・軽微 11）・2 回目（重大 2・中 11・軽微 4）・3 回目（重大 1・中 9・軽微 4）を受けて試しと候補を
  足した

## グラデーション

- 補間は乗算しない色で、8 ビットへは四捨五入。resvg はこの式と ±1 で同じ（不透明な形・spread・2 つの円・objectBoundingBox・
  skew は全画素が同じ。半透明の `grad-lin-alpha` は 50%・`grad-lin-semi` は 63% の画素が同じで、残りは ±1）。乗算済みで補間
  すると、赤 → 透明な青の真ん中が (127,0,0,127) になり、resvg・Chrome の (63〜64,0,63〜64,127) と違う
- Chrome は同じ式に 8 × 8 の順序ディザを足す：x と x ^ y の下 3 ビットを互い違いに並べた番号 M（0〜63）から (2M − 63)/128 を
  乗算済みの r・g・b に足し、[0, α] に切り詰めて四捨五入する。この候補と `grad-lin-opaque`・`grad-lin-alpha`・
  `grad-rad-dither`（放射）は全画素が同じ、`grad-lin-semi` は 99.9%、`grad-dither`（黒 → #202020）は 93.8% が同じ（残りは ±1）
  - 位置はキャンバスの画素の位置：isolation の g の中で (3,5) から描いた形（`grad-layer-dither`）は、キャンバスの位置の候補と
    塗った所の 99.9% が同じで、中身の箱の左上からの位置の候補とは 49%。clip-path で層を小さくした g（`grad-layer-clip-dither`）
    もキャンバスの位置の候補と全画素が同じ
  - fill-opacity .5（`grad-fill-opacity`）は、α を先に 8 ビット（128）にし、色 × 128/255 にディザを足して四捨五入し、[0, 128] に
    切り詰める候補と全画素が同じ（実数の α .5 の stop にディザを足す候補は 50%）
  - resvg は揺らさない
- `color-interpolation="linearRGB"`（`grad-linear-rgb`）：Chrome は linearRGB で補間する（候補と ±1）。resvg は無視して sRGB で
  補間する（Chrome と最大 74）。ADR-17 の「グラデーションの color-interpolation は無視する（resvg・Chrome と同じ）」の前提は
  Chrome については誤り
- 焦点が円の外（`grad-rad-focal-out`・reflect・repeat の版）と円の上（`grad-rad-focal-edge`）：resvg・Chrome とも SVG 2 の
  2 つの円の円錐（円錐の外は透明）と同じ（±1）。焦点を円の縁や内に寄せる形とは最大 255 違う。`fr` も 2 つの円の式どおり
- 退化した形（点の試し）：
  - x1 = x2・y1 = y2 の linearGradient と r = 0 の radialGradient は、pad なら最後の stop の色（両方とも）。repeat と reflect は
    stop の平均の色（青と緑で (0,64,128)。linearGradient は両方とも、r = 0 の repeat は Chrome が平均・resvg が最後の stop）
  - 同じ中心で fr = r は、円の内が最初の stop の色、外が最後の stop の色（両方とも。`grad-degenerate-fr`・`grad-degenerate-fr-out`）
- stop の決まり（同じ offset の境・前より小さい offset を前の値に）は両方とも同じ
- 塗らない場合（点の試し）：
  - stop が 0 なら、Chrome は代わりの色も使わず塗らない（resvg は代わりの色を使う）
  - objectBoundingBox の箱の高さが 0 なら、両方とも代わりの色を使う（代わりの色は青）。代わりの色がなければ、2 つの stop の
    形は両方とも塗らない。stop が 1 つの単色の形は、Chrome が塗らず、resvg は単色で塗る
  - `gradientTransform="scale(0)"` は Chrome が塗らず、resvg は何かの色で塗る
  - 種類の違う参照先（rect）の代わりの色は、Chrome が使い、resvg は使わない
  - href の先の属性（gradientUnits・x2）は両方とも受け継ぐ

## pattern

- Chrome はタイルを描く座標系の解像度の格子で描き、実数の重みの双線形で繰り返して写す。`pat-rotate`（rotate(30)）で「8 × 8
  のタイルを双線形で写す」候補と全画素が同じ
- 格子の大きさ：タイルの辺ごとに、patternTransform（と描く倍率）の線形の部分の列の長さ（x は (a, b) の長さ、y は (c, d) の
  長さ）を掛けて切り上げる。中身は格子に合うように引き伸ばして描く
  - 3.3・3.5・4.2 のタイル（`pat-frac-33`・`pat-frac`・`pat-frac-42`）は切り上げた格子（4・4・5）と全画素が同じ。四捨五入した
    格子（3・4・4）は 3.3 と 4.2 で違う（平均 6.9・2.6）。全体にぼけるが、理想の面積の絵との差は resvg より小さい（3.5 で平均
    0.6 対 21）
  - skewX(30) の矩形のタイル（`pat-skew-rect`）は列の長さの格子 4 × 5 と ±1（86% が同じ）。4 × 4・5 × 4・特異値の 6 × 4・4 × 6
    とは平均 1.4〜6.3
  - scale(3 1.5)（`pat-scale-xy-rect`）は軸ごとの 12 × 6 と ±1（大きい方の倍率の 12 × 12 も ±1 で、この形では見分けにくい。
    6 × 6 とは平均 3.0）
  - 縮小 scale(0.3)（`pat-down`。タイル 1.2 画素）は切り上げた 2 × 2 と ±1（ユーザー単位の 4 × 4 とは平均 11）
  - 3000 × 3000 画素のタイル（`pat-huge`）は、2048 × 2048 に縮めた格子を双線形で写す候補と ±1（等倍の理想とは最大 91）。
    4000 × 1000 のタイル（`pat-huge-wide`。面積は 2048² より小さい）は縮めない候補と ±1（横だけ 2048 に縮める候補とは最大 67）。
    抑えるのは格子の面積（2048 × 2048 まで。超えれば縦横を同じ比で縮めると見られる）
- 円の中身の試し（`pat-scale-xy`・`pat-skew`）は、円の縁の反エイリアスの差が格子の差より大きく、見分けに使えない（矩形の試しに
  代えた）。`pat-rot-scale` は描く座標系の 12 × 12 の格子の候補と平均 1.7
- resvg は違う：画素に揃えて描くので、`pat-frac` では大きさのそろわない四角（理想との平均 21）、`pat-offset` では鋭い四角
  （平均 4.6）。`pat-rotate` は理想に近い（平均 1.5）が Chrome とは最大 26 違う
- 点の試し：入れ子・viewBox・objectBoundingBox の単位（タイル 50 の繰り返し）・中身の単位・href の中身・幅 0（代わりの色）・
  箱の高さが 0（代わりの色）・タイルの外の中身を描かない（overflow=visible でも）は、両方とも同じ
- 入れ子の pattern のタイルの解像度（`pat-nested-visual`）は絵だけで、候補はない

## mask

- 輝度は sRGB の値に 0.2126・0.7152・0.0722（Rec.709）の実数の重み：丸めの分かれる 12 色（`mask-lum-coef`・`mask-lum-coef2`）で
  Chrome と全画素が同じ。0.2125・0.7154・0.0721 の組とも、8 ビットの整数の重み 54・183・19 ÷ 256 とも ±1 違う色がある。
  resvg は ±1
- 中身が半透明なら、描いた乗算済みの 8 ビットの色（fill-opacity .5 なら α 128）の輝度を、丸めは 1 度で求める
  （`mask-lum-alpha` で全画素が同じ）
- mask に `color-interpolation="linearRGB"` があると、Chrome は linearRGB に直してから輝度を求める（灰 #808080 で α 55。resvg は
  無視して 128）
- `mask-type: alpha` は α だけ（両方とも同じ）
- mask の領域（x・y・width・height）の縁は画素の中心で切る（反エイリアスなし。`clip-aa-mask-region` で全画素が同じ。面積で
  切る候補とは最大 112）
- `<mask>` の `mask` 属性（mask の上の mask）は、Chrome が使わない（resvg は使う。要件 FR-CO-03 は「mask への mask」と書いて
  いる）
- CSS の `-webkit-mask: url(#m)`・`mask-image: url(#m)` は Chrome が使う（resvg は使わない）。見つからない mask・clip-path の参照
  は、両方とも参照がないものとして描く
- 領域の決まり（既定の −10%〜120%・userSpaceOnUse）・中身の objectBoundingBox は両方とも同じ

## clip と切り取り

- clipPath の 1 つの子の縁は、同じ形を塗った縁とほぼ同じ（`clip-edge`：Chrome は自分の塗りと最大 3、`clip-rotated-rect` は最大 1。
  resvg は同じ）
- 子の和：
  - 子が 42 以下なら、Chrome は 1 つの形に合わせる。x=50.5 で接する 2 つの rect（`clip-seam`）の継ぎ目は α 255 で、全面の rect と
    全画素が同じ。同じ円を 2 つ持つ clipPath（`clip-twice`）は、1 つの円の clipPath と全画素が同じ。重なる 2 つの円（`clip-union`）
    は 1 つのパスにした塗りと最大 49（8 超は 0.30%。形を合わせる計算の丸めと見られる）。外に小さな rect を足して子 42 でも合わせる
    （`clip-seam-42`）。中の use も合わせる（`clip-seam-use`）。display: none の子は数えない（子 43 のうち 1 つが display: none
    なら合わせる。`clip-seam-43-hidden`）
  - 子が 43 以上か、clip-path を持つ子があると、子ごとの被覆を重ねる（継ぎ目は α 191 ほど。`clip-seam-43`・`clip-seam-many`・
    `clip-seam-clipchild`）
  - resvg はいつも子ごとに重ねる
- 表示の領域と画像の切り取りの縁（Chrome）：
  - 入れ子の svg（`viewport-clip-edge`・回した `clip-aa-rotated-svg`）と use の symbol（`clip-aa-symbol`）は面積で切る
    （反エイリアスあり。面積の候補と最大 22〜32、画素の中心の候補とは最大 128〜138）
  - image の slice の箱（`clip-aa-image-slice`）は面積で切る（最大 6）
  - marker の箱（`clip-aa-marker`）は画素の中心で切る（全画素が同じ。面積の候補とは最大 125）
  - mask の領域は画素の中心で切る（上の mask の節）
- 点の試し：
  - 両方とも同じ：clip-rule・clipPath への clip-path・子の clip-path・単位・中の use・子の線を使わない・子の opacity を使わない・
    visibility=hidden の子を使わない・子の g を使わない
  - CSS の基本の形（circle・inset・polygon・path・xywh・shape）は Chrome だけが描く
  - 参照の箱（Chrome）：書かなければ stroke-box（線の外の半分も残る。`clip-css-default-box`）、`fill-box` は線の外を切り、
    `stroke-box` は残す。% はその箱に対して（`clip-css-percent-box`：50..100 の rect の `inset(0 50% 0 0)` は 50..75 が残る）、
    `view-box` なら表示の領域に対して（`clip-css-view-box`）

## 不透明度と混ぜ方

- 不透明度は四捨五入（.5 で α 128、.5 × .5 で 64。両方とも）
- 塗りだけ・線だけのパスの opacity と、子が 1 つの g の opacity は、fill-opacity・stroke-opacity で描いたのと全画素が同じ（両方
  とも。縁の反エイリアスの所も）。塗りと線のあるパス・重なる子の g は層に描く（重なりも 1 度）
- 16 の混ぜ方は W3C の式で、入力を描いた乗算済みの 8 ビット（地も上も）から乗算しない色に戻し、四捨五入する。この候補と 14 の
  混ぜ方で Chrome と全画素が同じ。difference と exclusion は ±1。resvg は分離できない 4 つのうち 3 つ（hue 最大 7・saturation 2・
  color 17）で式と違う
- 隔てた群を作るもの（Chrome）：opacity < 1・isolation: isolate・clip-path・mask・filter。作らないもの：ふつうの g・transform（属性・
  CSS・translateZ(0)）・mix-blend-mode: normal・use・入れ子の svg（resvg は入れ子の svg も隔てる）。根の background-color は
  混ぜ方の地にならない（Chrome。resvg は地にする）

## marker

- 閉じた部分パスの頭と尻（`marker-closed`・`marker-polygon`）：Chrome は頭も尻も、閉じる区間と最初の区間の二等分に向ける
  （基準の絵と、塗った所の 91% が同じ）。resvg は頭を最初の区間・尻を閉じる区間に向ける
  - 閉じた部分パスが 2 つ（`marker-closed-two-ref`）：それぞれの頭と閉じる頂点を二等分に向けた基準の絵と、塗った所の 97% が同じ
  - `z` のあとに続く区間（`marker-after-z-*`）：Chrome は続く部分パスの暗黙の頭には marker を描かない（頭と z の頂点の 2 つは
    閉じた部分パスの二等分）。暗黙の頭に描かない 5 個の基準の絵（`marker-after-z-five`）がいちばん近く（塗った所の 91.7%）、中身を
    fill-opacity .5 にして重なりを濃さに出した版でも、5 個の基準（91.7%・最大 104）が 6 個の基準（86.2%・最大 139）より近い
  - 残りの差は、矢の後ろの辺を marker の箱で画素の中心で切ること（clip の節）と、回した矢の斜めの縁（±20 ほど。原因は未確かめ）
- 弧（`marker-arc`）：resvg は弧を分けた 3 次曲線のつなぎ目にも mid の marker を描き、Chrome は命令の頂点だけ（SVG 2 のとおり）
- viewBox と `preserveAspectRatio` の slice（`marker-viewbox-par`）：Chrome は marker の箱で切り、resvg は切らない
- rect の marker（`marker-on-rect`）：Chrome は描かず、resvg は描く（ADR-87 (3) で SVG 2・resvg に合わせると決めたもの）
- ほかの形（折れ線・曲線の向き・単位・overflow・文脈の塗り・CSS のまとめ・refX の言葉）は、縁の反エイリアスのほか同じ

## 画像（resvg は描かないので Chrome とだけ）

- 拡大（既定・optimizeSpeed・optimizeQuality・`-webkit-optimize-contrast`）：重みが 1/16 刻みの双線形。位置は Skia の CPU 描画の
  固定小数の歩み：逆の倍率を f32 で持ち、y は行ごとに (y + 0.5) × 逆の倍率を 32.32 の固定小数に、x は始めの列の (始め + 0.5) ×
  逆の倍率から 32.32 の刻みを足していく。刻みの上の 4 ビットが重みで、8 ビットの整数で混ぜて切り捨てる。始めの列を画像の左の
  縁（ここでは 0）にすると、`img-up-auto` で全画素が同じ（実数の位置で 1/16 に丸める候補は 97%）
  - 試しはどれも画像が (0,0) にあり、移動の項（画像の x・y と変形の移動）の入り方は照らしていない
  - Chrome の始めの列が何で決まるか（描く span の左がタイルや切り取りで変わるか）は、表の数からは言えない（推測）。sumie が
    寄せるなら、始めを決まった所（画像の左の縁など）に決めて閉じた式（始め ＋ (x − 始め) × 刻み）で求めれば、範囲の描画と両立する
  - 回したとき（`img-rotate`）も 1/16 の双線形の候補と塗った所の 95% が同じ（残りは画像の縁）
  - 小数の位置に等倍で置いた画像（`img-frac-pos`）は、画像の箱の面積の被覆 × 端の画素を延ばす 1/16 の双線形の候補と ±1（塗った
    所の 74% が同じ）。画像の縁は面積で切り、外は端の画素を延ばして標本を取る
- `pixelated`・`crisp-edges` の拡大は最近傍（全画素が同じ）
- 縮小：
  - 元 ÷ 描く大きさ（縦横の小さい方）が 2 以上なら、2 × 2 の和を 4 で割って切り捨てる段（mipmap）を選び、そこから 1/16 の
    双線形で写す。16・24・32 画素への縮小、α のある画像（`img-down-alpha`）、`-webkit-optimize-contrast` の縮小は全画素が同じ
  - 2 未満なら段を選ばない：40・48・56・34（1.88）・33（1.94）画素と、縦横で比の違う 24 × 48・16 × 56（`img-down-xy2`：縦横の
    比 4 と 1.14。相乗平均の 2.14 なら段 1 のはずが段 0）は全画素が同じ。段は縮みの少ない軸の比で選ぶ
  - 縮小も拡大と同じ固定小数の歩みで写す：100 → 30 は段 1（50 × 50）から固定小数の歩み（逆の倍率は f32 の 50/30）で全画素が
    同じ（実数の位置で 1/16 に丸める候補は 70%）。合わないのは奇数の辺の段（63 → 16：どの候補とも平均 11 以上）で、奇数の辺の
    段の作り方が違うと見られる
  - 回した縮小（`img-down-rotate`）は絵だけで、候補はない
- `pixelated` の縮小は段を選ばない最近傍：標本の位置は floor((x + 0.5) × 比) で、比を 1/65536 の刻みに切り捨ててから掛ける
  （全画素が同じ。実数の比のままだと 44% しか同じでない）

- C7 の照らし（2026-11-29。ADR-172。試しは `tests/svg/m3/img-*.svg`。単位 A の「奇数の辺の段は合わない」の答え）：
  - 段の大きさは ceil の半分のくり返し（63 → 32 → 16）で、「段の幅と高さが描く大きさ以上」の最大の段を選ぶ。描く大きさは行列の
    列の長さ × 画像の辺（回した形でも。`diag(.3, .1) · rotate(45)` は段 2、`rotate(45) · diag(.3, .1)` は段 1）
  - 段の画素は元から前もって縮める：Skia の段（floor の半分、軸ごとに偶数は 2 つ・奇数は 1・2・1 の重み、切り捨て）を
    floor(log2(元 ÷ 段)) 段作り、大きさが違えば実数の重みの双線形（四捨五入）で段の大きさへ写す。そこから 1/16 の双線形で描く
  - 移動の項は固定小数の歩みのまま（逆の移動は f32(−移動 × 逆の倍率)）。回す・斜め・反転は画素ごとの f32 の位置（逆の行列は
    項を f32 に丸めてから f64 で求めて f32 に丸める）
  - slice は見える部分を外へ丸めた整数の矩形を 1 枚の画像として段を作る。overflow は効かない
  - pattern のタイルの中の画像は実数の重みの双線形（1/16 でない）
  - 不透明度は乗算済みの値 × (α₈ + 1) >> 8
  - C7 の 1 回目のレビューの照らし（ADR-173）：preserveAspectRatio の縮めた幅は f32 の 高さ ÷ (高さ ÷ 幅)（逆の比を掛けると 1 ulp
    ずれて 4/3 倍の境目の列がまるごと違う）。歩みは全部覆われた最初の列から 128 画素ごとに求め直す。回す形も 32.32 で歩む。細い画像の
    Skia の段は相乗平均。pattern のタイルの中は Skia の段から実数の双線形。属性の width・height が `auto`・壊れた値なら描かない
  - C7 の 2 回目のレビューの照らし（ADR-174）：読まない画像（外を指す・`#` の・href のない）も width・height があれば群の
    objectBoundingBox に入る（`tests/svg/m3/img-bbox-unread.svg`）。壊れた data: の URL・読めない中身・`#` の href には壊れた画像の
    アイコンを描く（外を指す href・空・href なしは描かない）
  - C7 の 3 回目のレビューの照らし（ADR-175）：段は描く大きさを整数に丸めて選ぶ（丸めて 0 なら描かない）。pattern のタイルの中は
    L = −log₂(√(sx·sy)) − 0.5 の 3 線形。軸に沿う歩みはラスターのタイル（254）ごとに原点を移して 127 画素ごと。反転は軸ごとの逆数
  - C7 の 4 回目のレビューの照らし（ADR-176）：タイルの中の 3 線形の倍率は逆の行列の列の長さの逆数。軸に沿う歩みは反転も同じで、
    縦のタイルも原点を移し、縁の行は 100 画素ごと。最近傍の軸に沿う形も同じ歩みで 2⁻¹⁶ だけ下へ寄せる
  - C7 の 5 回目のレビューの照らし（ADR-177）：全部覆われた列と行は、矩形の角を f32 で写して 24.8 に丸めた縁から決める（上の縁
    5.0015 は全部覆われた行、5.0025 は縁の行。scale(100) の 0.05 は f32 で 5）
  - C7 の 6 回目のレビューの照らし（ADR-178）：1 つの行に収まる矩形は縁の行の扱い。slice の行列は元の画像の座標で作ってから
    写す部分へ移す。rotate(180) はちょうどの −1（matrix で書いたものと同じ絵）。40000 幅のキャンバスでも縁は飽和しない
  - C7 の 7 回目のレビューの照らし（ADR-179）：1 つの行の見分けはキャンバスで切った矩形で。SVG の transform 属性の角度は f32 で
    読む（CSS は倍精度）。marker の orient の回転はちょうどの値にしない

## 細い線

- resvg と Chrome は太さ 1 の線（`hair-angles`）で全画素が同じ、太さ 0.5・折れ線・重なり・密な折れ線で ±1
- 区間ごとに主軸の列で 2 画素に分ける候補は、塗った所で `hair-angles` 15%・`hair-half` 30%・`hair-polyline` 24%・`hair-overlap`
  50%・`hair-dense` 75% しか同じでない（最大 20）。差は端だけでなく線の胴にもある（y=8.4 の水平の線で Chrome は 27/228、候補は
  25/230。Skia が小数の位置を刻んでいると見られる）。式は単位 F で照らして決める

## CSS

- use の中身への CSS（Chrome。地は規則に当たらない path にした）：参照先は影の根の子として照らす（`:first-child`・
  `:only-child` に当たる、`svg rect`・`defs > rect`・`svg #g rect`・`:not(defs) > rect`（親が要素でない）・`use > rect`・use に書いた
  属性の規則（`[data-x] rect`）は当たらない、写した g の中の `>`・`+` は当たる、symbol は `symbol > rect` に当たり
  `svg > rect` には当たらない）。`:lang()` の言語は影の根の主の use の側（use と祖先）から受け継ぎ、参照先の祖先からは
  受け継がない（`use-shadow-lang-host`・`use-shadow-lang-target`。単位 B で足した）。影の木には a・circle・desc・ellipse・g・
  image・line・metadata・path・polygon・polyline・rect・svg・switch・symbol・text・textPath・title・tspan・use だけが残り、ほかの
  要素（defs・グラデーション・style・ほかの名前空間など）は部分木ごと消える：兄弟と子に数えず、switch も選ばない
  （`use-shadow-removed-*`・`use-shadow-switch-removed`。title は残る。単位 B の 1 回目のレビュー）。resvg は元の位置で照らす
- 個別の変形（translate・rotate・scale）は Chrome が translate → rotate → scale の順に掛け、そのあとに transform を掛ける
  （`css-order`・`css-indiv-and-transform`。resvg は読まない）。rotate の角度は単位が要り（`rotate: 0` は壊れた値）、軸の数 3 つは
  0 で始まってもよい（`css-rotate-unitless-zero`・`css-rotate-axis-zero`。単位 B の 2 回目のレビュー）
- 3 次元の関数：Chrome は原点の移動まで含めて 4 × 4 の行列を掛け、2 次元の 6 項（m00・m10・m01・m11・m03・m13）を取る（w の行は
  捨てる）。この決まりで書き下した matrix の基準の絵と、`css-3d-perspective`・`css-3d-rotatex`・`css-3d-matrix3d`・
  `css-3d-persp-origin`（原点 50 50 で (−25, −25) ずれる）・`css-3d-persp-rotatey-origin0` の全画素が同じ
- `transform-box`（fill-box・content-box・view-box・stroke-box・border-box・g の fill-box）は Chrome が描く。stroke-box は線の箱の
  左上（20,20）を原点にした基準の絵と全画素が同じ。border-box は stroke-box と同じ（`transform-box-border-b` の点 (30,60) が
  線の箱なら塗らず、Chrome は塗らない）
- `display: contents`：g・use・入れ子の svg は子を描き、rect・a は描かない（Chrome。resvg は rect も a も描く）。子を描く要素は
  箱を作らない：その transform・opacity・use の x・入れ子の svg の viewBox と切り取りは効かない。受け継ぎは残る（g の fill は子に
  受け継ぐ。`display-contents-inherit`）。計算した値は contents のままで、子の `display: inherit` も contents（none と同じ。
  `display-contents-inherit-display`）。箱がないので content-visibility: hidden も効かない（`display-contents-cv`）。use の中の
  symbol の contents は none と同じ（`display-contents-symbol`。単位 B の 1 回目のレビュー）。contents の要素の不透明度と効果は
  自分には効かないが、子の `inherit` はその値を受け継ぐ（`display-contents-opacity-inherit`。単位 B の 2 回目のレビュー）。
  contents の要素の条件（systemLanguage など）は見ずに子を描き（`display-contents-conditional`）、switch の子の contents は
  その子孫が switch の選び方に入る（sumie は断る：`NotYet(DisplayContents)`。単位 B の 3 回目のレビュー）
- rect の `inline-size`・`block-size` は幅・高さになる（Chrome）。width との勝ち負けはカスケードで決まる（論理と物理の組）：提示の
  属性の width より style の inline-size が勝ち、同じ style では後ろの宣言が勝つ（`rect-inline-size-then-width`・
  `rect-width-then-inline-size`）。縦書き（`writing-mode: vertical-rl` など）では inline-size が高さになる（`css-logical-vertical`・
  `-below`。sumie は M5 まで断る：`NotYet(WritingMode)`。`-webkit-writing-mode`・`-epub-writing-mode` も writing-mode の欄に置くが、受ける言葉は horizontal-tb・vertical-rl・
  vertical-lr だけで、ほかは捨てる：`css-webkit-writing-mode`・`-top`・`-lr`。単位 B の 4 回目のレビュー）。image の
  inline-size も幅になる（単位 B の 2 回目のレビュー）。g の inline-size を rect の `inline-size: inherit`・`width: inherit` が受け
  継ぐ（`css-logical-inherit`。単位 B の 3 回目のレビュー）
- 根の border・padding・margin・border-radius・position・box-shadow（`box-shadow-visible` で内側の影）と rect の outline は、Chrome
  が描くか中身をずらすか切る（ADR-113 (2) で既知の差にすると決めたもの）
