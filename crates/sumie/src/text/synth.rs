//! 書体に太字・斜体がないときの合成の量（B3・B4。Chrome の実測）。合成するかどうかは H が決めて印（[`marks`]）で渡す。
//!
//! 量は 1 em に対する比の 16.16 で持つ（輪郭の鍵 `font::OutlineKey` に入るので、丸めるのはここの 1 か所だけ）。

use super::shaped::marks;
use crate::font::Synth;
use crate::math;

/// 斜体の合成の傾き：縦 1 に対して横 1/4。
const SLANT: i32 = 1 << 14;
/// 太らせる幅の比が変わらなくなる大きさ（画面の px）と、その外の比。間は比を直線でつなぐ。
const SMALL_PX: f64 = 9.0;
const LARGE_PX: f64 = 36.0;
const SMALL_RATIO: f64 = 1.0 / 24.0;
const LARGE_RATIO: f64 = 1.0 / 32.0;

/// 区切りの印と、画面での大きさ `px`（文字の大きさ × 倍率。有限）から、合成の量を決める。
#[allow(dead_code, reason = "arrange_text が呼ぶ")]
pub(crate) fn synth_amount(run_marks: u32, px: f64) -> Synth {
    let slant = if run_marks & marks::SLANT == 0 { 0 } else { SLANT };
    let bold = if run_marks & marks::EMBOLDEN == 0 { 0 } else { bold_ratio(px) };
    Synth { slant, bold }
}

/// 太らせる幅の、文字の大きさに対する比（16.16。.5 は上へ）。
fn bold_ratio(px: f64) -> i32 {
    let t = math::clamp((px - SMALL_PX) / (LARGE_PX - SMALL_PX), 0.0, 1.0);
    let ratio = SMALL_RATIO + t * (LARGE_RATIO - SMALL_RATIO);
    (ratio * 65536.0 + 0.5).floor() as i32
}

#[cfg(test)]
mod tests;
