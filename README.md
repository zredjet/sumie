# sumie

静的な SVG を読み、RGBA8（乗算済み）の画素に描く Rust のライブラリ。同じ入力なら、どの対象の環境でも同じ画素になるように作ってある。
壊れた入力や重い入力は、落ちずに誤りを返す。本番の依存は `libm` だけで、XML・CSS・ラスタライズ・フォント・文字の組版まで自作。

## 使い方

ライブラリはファイルを開かず、フォントも探さない。文字のある SVG には、呼び手がフォントのバイト列を渡す。

```rust
use std::sync::Arc;
use sumie::*;

fn draw(svg: &[u8], font: Vec<u8>) -> Result<(u32, u32, Vec<u8>), Error> {
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(font) };
    let fonts = FontSet::new(&[source], &FontLimits::DEFAULT, &Never)?;
    let doc = parse(svg, &ParseOptions::DEFAULT, &Never)?;
    let tree = doc.build(&Resources::with_fonts(&fonts), &Never)?;
    let opts = RenderOptions::DEFAULT;
    let size = tree.pixel_size(opts.scale)?;
    let mut data = vec![0; size.width as usize * size.height as usize * 4];
    let mut out = PixmapMut::new(&mut data, size.width, size.height, size.width as usize * 4)?;
    tree.render(&opts, &mut out, &Never)?;
    Ok((size.width, size.height, data))
}
```

PNG に描いて見るだけなら：
`cargo run --release -p sumie-tools -- render --fonts tests/fonts/resvg --scale 2 in.svg out.png`

## できること

- **図形と塗り**：path と基本の図形、線と破線、グラデーション、pattern、marker
- **合成**：不透明度、clip-path、mask、ブレンド、filter、`use`・`symbol`・入れ子の svg。`<image>` は、呼び手がデコーダを渡せば描く
- **CSS**：`<style>` のセレクタと `@media`、変形、`calc()` などの数学の関数、`var()`
- **文字**：OpenType と AAT の組版、代わりのフォント、可変フォント、飾り線、縦書き、右から左の文字、`textPath`、基準線の指定
  （`dominant-baseline`・`alignment-baseline`・`baseline-shift`）
- **安全のための口**：手間とメモリの前もっての見積もり、上限、途中の中止、範囲だけの描画

見本は `tests/svg/` にある。

## 未対応

**文書ごと断る**（誤りを返し、絵は出ない）。全部の一覧は `docs/differences.md` の §6。

- `writing-mode: sideways-lr` の文字と、縦書きの中の `textPath`
- SVG を画像として使う `<image>`、圧縮した SVG（svgz）、UTF-8 でない SVG
- `offset-path`、CSS の画像（`mask` のグラデーションや画像、根の背景の画像）、`@property` で登録した変数を使う値
- まれな形：グループや `use` の `transform-box`、`context-fill` で引き継ぐグラデーション、自分に戻る参照 など

**そこだけ効かない**（残りは描く）

- `color-mix()`・`oklch()` などの新しい色、CSS の入れ子、`attr()`、`@scope`、`foreignObject`、`@font-face`、アニメーション
- 飾り線：太さと線だけの色の指定、`text-decoration-style` だけの指定、字の下に出る所での途切れ、`non-scaling-stroke`
- 縦書き：`tspan` だけに書いた `writing-mode`、`glyph-orientation-vertical`、約物の詰め
- カラーの絵文字、インド系の文字の並べ替え、文字の折り返し

## 既知の問題

- 文字の新しい機能（飾り線から基準線まで）と `calc()`・`var()` は、「代表的な SVG が見て分かる程度に描ける」ことを目標に作った。
  まとめたあとの版では、Chrome の絵との照合・重ねてのレビュー・ファズの追加をしていない。細かい位置は Chrome と違うことがある
- 縦書きで字を立てるか寝かせるかは、おおまかな文字の範囲で決めている
- 右から左の文字で、重なり合う字の塗る順は、見た目の順でなく文字の順。縦書きとの組み合わせは絵で確かめていない
- `textPath` の `lengthAdjust="spacingAndGlyphs"` は字の位置だけに効く。道が見つからないときは、警告を出さずに字を描かない
- 飾り線の高さは、`dominant-baseline` に合わせた Chrome の細かい式を使わず、字と一緒に動かすだけ
- 文字の `x`・`y`・`dx`・`dy` では、空白の入った `calc(50% + 10px)` は効かない（`calc(10%*5)` は効く。Chrome も同じ）
- 描画器の版は `sumie-render/0`（開発中）のまま。凍結していないので、同じ値を保つ約束は同じ rev の中だけ
- 手間の見積もりの係数と上限の既定値は仮のもの。性能の目標の確認と、Kura への組み込みの案は作っていない（M7 の残り）

Chrome との違いの詳しい一覧は `docs/differences.md`。

## 開発

- 決まりは `CLAUDE.md`、仕様と設計は `docs/`。試験は `cargo test --release -p sumie`
- ライセンスは MIT OR Apache-2.0。Unicode のデータから作った表だけは Unicode License v3。試験のフォントと SVG は、それぞれの置き場に書いてある
