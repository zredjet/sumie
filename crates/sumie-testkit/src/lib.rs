//! sumie の試験の共通の道具（architecture.md §1。ADR-39 (5)）。ライブラリの試験・道具・ファズから使う。
//!
//! 本番に入らないので、ライブラリの厳しい規則（clippy.toml・`tests/rules.rs`）はかからない。ただし `unsafe` は書かない。
//!
//! - [`chacha`]：自前の ChaCha（種つきの擬似乱数）
//! - [`mutate`]：種つきの変異（壊れた入力の試験）
//! - [`alloc`]：確保を数える確保器の包み（feature `count-alloc`）
//! - [`stack`]：小さいスタック（128 KiB）のスレッドで回す道具
//! - [`jsonl`]：平らな JSON の行（ゴールデン・一覧）
//! - [`corpus`]：照合の集まりの一覧（index.jsonl）の読み込み
//! - [`rustscan`]：Rust のソースの字句（`tests/rules.rs`・`gen-disallowed`）
//! - [`svg_gen`]：構造から整った SVG を組み立てる生成器（ファズの `render_gen` と試験。ADR-100 (3)）
//! - [`font_gen`]：小さな書体の組み立て器（M5。試験とファズの種）
//! - [`text_bombs`]：文字の爆弾と、文字の計測の入力（M5 の単位 R。`gen-heavy` と `tests/attacks_text.rs`）
//! - [`text_gen`]：文字のある文書と書体の集まりの生成器（ファズの `text` と試験。M5 の単位 T）
//! - [`var_gen`]：`var()` のある SVG と、値を直に書いた同じ絵の SVG の組（ファズの `subst` と試験。M7 の単位 V）
//! - [`calc_gen`]：数学の関数の式と、素朴な別の評価で求めた答え（ファズの `calc` と試験。M7 の単位 K）
//! - [`png_stored`]：無圧縮の PNG だけを読み書きする試験の画像のデコーダ（M3 の C7。ADR-172）

#[cfg(feature = "count-alloc")]
pub mod alloc;
pub mod calc_gen;
pub mod chacha;
pub mod corpus;
pub mod font_gen;
pub mod jsonl;
pub mod mutate;
pub mod png_stored;
pub mod rustscan;
pub mod stack;
pub mod svg_gen;
pub mod text_bombs;
pub mod text_gen;
pub mod var_gen;
