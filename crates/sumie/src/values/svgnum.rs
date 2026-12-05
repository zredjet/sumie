//! SVG の属性の数（filter のプリミティブの `dx`・`stdDeviation`・`numOctaves`・`order`・`values` など）を読む（M4 の単位 B）。
//! 文法は Chrome に合わせる（SVG の DOM の反映で照らした。共有のメモの m4-unitB-design-notes.md）：
//!
//! - 数：パスのデータと同じ（`符号? (数字+ ("." 数字+)? | "." 数字+) (("e" | "E") 符号? 数字+)?`。`1.`・`1e` は壊れた数。
//!   `values::path` の走査を使う）。前後の wsp（空白・タブ・CR・LF・FF）を受ける
//! - 区切りは「wsp か、wsp に囲まれた `,` 1 つ」で、省いてもよい（`1-2` は 1 と −2、`1.5.5` は 1.5 と .5）。最後の数のあとの
//!   `,` 1 つを受ける（`1,`・`1 2 ,`）。頭の `,`・`1,,2`・数でない字句は壊れた値
//! - 値は f64 で読む。f32 に丸めると無限になる数（絶対値が 2¹²⁸ − 2¹⁰³ 以上）と、Chrome が断る書き方（正の指数が 38 を
//!   超える `0.001e39`・整数の部分が前の 0 も数えて 39 桁を超える）は壊れた値。負の指数は大きくても受ける（`1e-400` は 0）。
//!   Chrome は f32 で積んで読むので、値（`order` の `2.9999999` は Chrome では 3）と、境の近くの整数の部分の桁の多い書き方は
//!   少し違う（既知の差。f32 に丸めるかとあわせて M7 で問う。ADR-179 (2)・ADR-200 (5)）
//! - 数 1〜2 個（`stdDeviation` など）：1 つなら両方に同じ値。3 つ以上は壊れた値
//! - 整数（`numOctaves`）：空白* 符号? 数字+ 空白*（前の 0 はよい。空白は wsp と VT。Chrome と同じ）。`,`・小数・指数・i32 の外は
//!   壊れた値
//! - 整数 1〜2 個（`order`）：数 1〜2 個の文法で読み、0 の向きに切り捨てて i32 で頭打ちにする（`3.9 2.1` は 3 と 2・`3e9` は
//!   2147483647。正でなければ壊れた値なのは `order` の定めで、呼び手が確かめる）
//! - 数の並び（`values`・`tableValues`・`kernelMatrix`）：壊れた値なら空の並び（Chrome と同じ）なので、呼び手は全部を読み
//!   終えてから使う
//!
//! 読むバイトは `values::path` の走査と同じく塊ずつ払う。どの枝も 1 バイト以上進むか終わる。

use crate::budget::Budget;
use crate::error::Error;
use crate::values::path::Scanner;
use crate::xml::lex::Span;

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// 数を 1 つ読み、後ろの区切りを飛ばす（読めないか、f32 の外か、Chrome が断る書き方なら None）。
fn item(sc: &mut Scanner<'_, '_>) -> Result<Option<f64>, Error> {
    let i0 = sc.pos();
    let Some(x) = sc.number()? else { return Ok(None) };
    // `as` は最も近い f32 に丸め、f32 の外は無限にする
    if !(x as f32).is_finite() || chrome_refuses(sc, i0, sc.pos())? {
        return Ok(None);
    }
    sc.skip_comma_wsp()?;
    Ok(Some(x))
}

/// 読んだ数（`i0..i1`）が Chrome の断る書き方か：正の指数が 38 を超えるか、整数の部分が前の 0 も数えて 39 桁を超える（Chrome の
/// SVG の DOM の反映で照らした。もう払ったバイトを読み直す）。
fn chrome_refuses(sc: &mut Scanner<'_, '_>, i0: usize, i1: usize) -> Result<bool, Error> {
    let mut j = i0;
    if matches!(sc.at(j)?, Some(b'+' | b'-')) {
        j = j.saturating_add(1);
    }
    let mut digits = 0usize;
    while j < i1 && sc.digit_at(j)?.is_some() {
        digits = digits.saturating_add(1);
        j = j.saturating_add(1);
    }
    if digits > 39 {
        return Ok(true);
    }
    while j < i1 && !matches!(sc.at(j)?, Some(b'e' | b'E')) {
        j = j.saturating_add(1);
    }
    if j >= i1 {
        return Ok(false);
    }
    j = j.saturating_add(1);
    let neg = sc.at(j)? == Some(b'-');
    if matches!(sc.at(j)?, Some(b'+' | b'-')) {
        j = j.saturating_add(1);
    }
    let mut e = 0u32;
    while j < i1 {
        let Some(b) = sc.digit_at(j)? else { break };
        e = e.saturating_mul(10).saturating_add(u32::from(b.wrapping_sub(b'0'))).min(1_000);
        j = j.saturating_add(1);
    }
    Ok(!neg && e > 38)
}

/// 整数の前後の空白（wsp と VT。Chrome と同じ）を飛ばす。
fn skip_int_space(sc: &mut Scanner<'_, '_>) -> Result<(), Error> {
    while sc.at(sc.pos())?.is_some_and(|b| crate::values::path::is_wsp(b) || b == 0x0B) {
        sc.set_pos(sc.pos().saturating_add(1));
    }
    Ok(())
}

/// 数を 1 つ（前後の wsp と、後ろの `,` 1 つを受ける）。
pub(crate) fn number(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<f64>, Error> {
    let mut sc = Scanner::new(range.of(s), budget_ref(budget));
    sc.skip_wsp()?;
    let Some(x) = item(&mut sc)? else { return Ok(None) };
    Ok(sc.at_end()?.then_some(x))
}

/// 数 1〜2 個（1 つなら両方に同じ値）。
pub(crate) fn number_pair(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<(f64, f64)>, Error> {
    let mut sc = Scanner::new(range.of(s), budget_ref(budget));
    sc.skip_wsp()?;
    let Some(x) = item(&mut sc)? else { return Ok(None) };
    if sc.at_end()? {
        return Ok(Some((x, x)));
    }
    let Some(y) = item(&mut sc)? else { return Ok(None) };
    Ok(sc.at_end()?.then_some((x, y)))
}

/// 整数（空白* 符号? 数字+ 空白*。i32 の外は壊れた値）。
pub(crate) fn integer(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<i32>, Error> {
    let mut sc = Scanner::new(range.of(s), budget_ref(budget));
    skip_int_space(&mut sc)?;
    let mut j = sc.pos();
    let neg = sc.at(j)? == Some(b'-');
    if matches!(sc.at(j)?, Some(b'+' | b'-')) {
        j = j.saturating_add(1);
    }
    // i32 の外とわかれば、それ以上は大きくしない（あふれない）
    const OUT: i64 = 1 << 32;
    let mut x = 0i64;
    let mut any = false;
    while let Some(b) = sc.digit_at(j)? {
        x = x.saturating_mul(10).saturating_add(i64::from(b.wrapping_sub(b'0'))).min(OUT);
        any = true;
        j = j.saturating_add(1);
    }
    if !any {
        return Ok(None);
    }
    sc.set_pos(j);
    skip_int_space(&mut sc)?;
    if !sc.at_end()? {
        return Ok(None);
    }
    let x = if neg { 0i64.saturating_sub(x) } else { x };
    Ok(i32::try_from(x).ok())
}

/// 整数 1〜2 個（数 1〜2 個の文法で読み、0 の向きに切り捨てて i32 で頭打ち）。
pub(crate) fn integer_pair(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<(i32, i32)>, Error> {
    // `as` は 0 の向きに切り捨て、i32 の外は端に頭打ちにする（数は有限）
    Ok(number_pair(s, range, budget)?.map(|(x, y)| (x as i32, y as i32)))
}

/// 数の並び。数を順に `f` に渡し、並びの長さを返す（壊れた値なら途中まで渡したあとで None）。
pub(crate) fn number_list(
    s: &[u8],
    range: Span,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(f64) -> Result<(), Error>,
) -> Result<Option<usize>, Error> {
    let mut sc = Scanner::new(range.of(s), budget_ref(budget));
    sc.skip_wsp()?;
    let mut n = 0usize;
    while !sc.at_end()? {
        let Some(x) = item(&mut sc)? else { return Ok(None) };
        f(x)?;
        n = n.saturating_add(1);
    }
    Ok(Some(n))
}

#[cfg(test)]
mod tests;
