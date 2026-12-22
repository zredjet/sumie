//! SVG の属性の数（filter のプリミティブの `dx`・`stdDeviation`・`numOctaves`・`order`・`values` など）を読む（M4 の単位 B）。
//! 文法は Chrome に合わせる（SVG の DOM の反映で照らした。共有のメモの m4-unitB-design-notes.md）：
//!
//! - 数：パスのデータと同じ（`符号? (数字+ ("." 数字+)? | "." 数字+) (("e" | "E") 符号? 数字+)?`。`1.`・`1e` は壊れた数。
//!   `values::path` の走査を使う）。前後の wsp（空白・タブ・CR・LF・FF）を受ける
//! - 区切りは「wsp か、wsp に囲まれた `,` 1 つ」で、省いてもよい（`1-2` は 1 と −2、`1.5.5` は 1.5 と .5）。最後の数のあとの
//!   `,` 1 つを受ける（`1,`・`1 2 ,`）。頭の `,`・`1,,2`・数でない字句は壊れた値
//! - 値は f64 で読む。f32 に丸めると無限になる数（絶対値が 2¹²⁸ − 2¹⁰³ 以上）と、Chrome が断る書き方（正の指数が 38 を
//!   超える `0.001e39`・整数の部分が前の 0 も数えて 39 桁を超える）は壊れた値。負の指数は大きくても受ける（`1e-400` は 0）。
//!   Chrome は f32 で積んで読むので、f32 の口で読まない数は、境の近くの整数の部分の桁の多い書き方が少し違う（既知の差。
//!   f32 に丸めるかとあわせて M7 で問う。ADR-179 (2)・ADR-200 (5)）
//! - filter の色のプリミティブの数（feColorMatrix の `values`・feComponentTransfer の関数の数・feComposite の `k1`〜`k4`）と、
//!   feMorphology の `radius`（ADR-212）・feConvolveMatrix の `divisor`・`bias`・`kernelMatrix`（ADR-213）は `*_f32` の口で、
//!   Chrome と同じに f32 で 1 桁ずつ積んで読む（`0.9` は正しく丸めた 0.9 より 1 ulp 大きい。転送の表の境がこれで Chrome と
//!   合う。積んだ値が有限でなければ壊れた値。ADR-207）
//! - 数 1〜2 個（`stdDeviation` など）：1 つなら両方に同じ値。3 つ以上は壊れた値
//! - 整数（`numOctaves`）：空白* 符号? 数字+ 空白*（前の 0 はよい。空白は wsp と VT。Chrome と同じ）。`,`・小数・指数・i32 の外は
//!   壊れた値
//! - 整数 1〜2 個（`order`）：数 1〜2 個の文法を Chrome と同じ f32 の積み方で読み、0 の向きに切り捨てて i32 で頭打ちにする
//!   （`3.9 2.1` は 3 と 2・`3e9` は 2147483647・`2.9999999` は f32 で 3.0 になるので 3：Chrome 158 と同じ。ADR-213 (1)。1 未満の
//!   ときの扱いは `order` の定めで、呼び手が決める）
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

/// 数を 1 つ読み、後ろの区切りを飛ばす（読めないか、f32 の外か、Chrome が断る書き方なら None）。`f32` なら値を Chrome の
/// f32 の積み方（[`chrome_f32`]）で求め、それが有限でなければ壊れた値。
fn item(sc: &mut Scanner<'_, '_>, f32: bool) -> Result<Option<f64>, Error> {
    let i0 = sc.pos();
    let Some(x) = sc.number()? else { return Ok(None) };
    let i1 = sc.pos();
    if chrome_refuses(sc, i0, i1)? {
        return Ok(None);
    }
    let x = if f32 {
        let v = chrome_f32(sc, i0, i1)?;
        if !v.is_finite() {
            return Ok(None);
        }
        f64::from(v)
    } else {
        // `as` は最も近い f32 に丸め、f32 の外は無限にする
        if !(x as f32).is_finite() {
            return Ok(None);
        }
        x
    };
    sc.skip_comma_wsp()?;
    Ok(Some(x))
}

/// 10 の e 乗を最も近い f32 に丸めた値（e = −45〜38。f32 の字句は正しく丸める。−46 以下は 0 に丸まる）。
const POW10_F32: [f32; 84] = [
    1e-45, 1e-44, 1e-43, 1e-42, 1e-41, 1e-40, 1e-39, 1e-38, 1e-37, 1e-36, 1e-35, 1e-34, 1e-33, 1e-32, 1e-31, 1e-30,
    1e-29, 1e-28, 1e-27, 1e-26, 1e-25, 1e-24, 1e-23, 1e-22, 1e-21, 1e-20, 1e-19, 1e-18, 1e-17, 1e-16, 1e-15, 1e-14,
    1e-13, 1e-12, 1e-11, 1e-10, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 1e-1, 1e0, 1e1, 1e2, 1e3, 1e4, 1e5,
    1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22, 1e23, 1e24, 1e25,
    1e26, 1e27, 1e28, 1e29, 1e30, 1e31, 1e32, 1e33, 1e34, 1e35, 1e36, 1e37, 1e38,
];

/// 読んだ数（`i0..i1`。文法は [`Scanner::number`] で確かめたもの）を Chrome の積み方で f32 にする（filter の色のプリミティブの
/// 数。Chrome 158 の出力で照らした。共有のメモの m4-unitE1-design-notes.md）：整数の部分は下の桁から `v = v + w·d`・
/// `w = w·10`（位の重み w は 1 から 10 倍ずつ f32 に丸める：重み 10²⁵（下から 26 桁目）から正しく丸めた 10 の冪と違う）、小数の部分は
/// `f = f·0.1; dec = dec + d·f` を積んで `v = v + dec`、指数は `v = v·10^e`（10^e は f32 に丸めた冪）で、どれも f32 の演算
/// （積と和を別々に丸める）。0.9 は正しく丸めた 0.9 より 1 ulp 大きい。もう払ったバイトを読み直す。
pub(crate) fn chrome_f32(sc: &mut Scanner<'_, '_>, i0: usize, i1: usize) -> Result<f32, Error> {
    let mut j = i0;
    let neg = sc.at(j)? == Some(b'-');
    if matches!(sc.at(j)?, Some(b'+' | b'-')) {
        j = j.saturating_add(1);
    }
    // 整数の部分は下の桁から積む（E1a の 2 回目のレビュー：上の桁から積む形は 10⁸ を超える整数で Chrome と違った）。桁は
    // `chrome_refuses` が 39 までに抑えるので w は有限のまま使い終わる。0 の桁は足さない（w が ∞ でも NaN にしない）
    let start = j;
    while j < i1 && sc.digit_at(j)?.is_some() {
        j = j.saturating_add(1);
    }
    let mut v = 0.0f32;
    let (mut k, mut w) = (j, 1.0f32);
    while k > start {
        k = k.saturating_sub(1);
        let Some(b) = sc.digit_at(k)? else { break };
        let d = b.wrapping_sub(b'0');
        if d != 0 {
            v += w * f32::from(d);
        }
        w *= 10.0;
    }
    if j < i1 && sc.at(j)? == Some(b'.') {
        j = j.saturating_add(1);
        let (mut f, mut dec) = (1.0f32, 0.0f32);
        while j < i1 {
            let Some(b) = sc.digit_at(j)? else { break };
            f *= 0.1;
            dec += f32::from(b.wrapping_sub(b'0')) * f;
            j = j.saturating_add(1);
        }
        v += dec;
    }
    if neg {
        v = -v;
    }
    if j < i1 && matches!(sc.at(j)?, Some(b'e' | b'E')) {
        j = j.saturating_add(1);
        let eneg = sc.at(j)? == Some(b'-');
        if matches!(sc.at(j)?, Some(b'+' | b'-')) {
            j = j.saturating_add(1);
        }
        let mut e = 0i32;
        while j < i1 {
            let Some(b) = sc.digit_at(j)? else { break };
            e = e.saturating_mul(10).saturating_add(i32::from(b.wrapping_sub(b'0'))).min(1_000);
            j = j.saturating_add(1);
        }
        // 表の外：負なら 0、正なら無限（正の指数が 38 を超える書き方は chrome_refuses が先に断る）
        let k = if eneg { 45i32.saturating_sub(e) } else { 45i32.saturating_add(e) };
        let p = match usize::try_from(k) {
            Ok(k) => POW10_F32.get(k).copied().unwrap_or(f32::INFINITY),
            Err(_) => 0.0,
        };
        v *= p;
    }
    Ok(v)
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
    number_as(s, range, budget, false)
}

/// 数を 1 つ、Chrome の f32 の積み方で（[`chrome_f32`]。filter の色のプリミティブの数・feTurbulence の seed など。値は f32 で表せる f64）。
pub(crate) fn number_f32(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<f64>, Error> {
    number_as(s, range, budget, true)
}

fn number_as(s: &[u8], range: Span, budget: &Budget<'_>, f32: bool) -> Result<Option<f64>, Error> {
    let mut sc = Scanner::new(range.of(s), budget_ref(budget));
    sc.skip_wsp()?;
    let Some(x) = item(&mut sc, f32)? else { return Ok(None) };
    Ok(sc.at_end()?.then_some(x))
}

/// 数 1〜2 個（1 つなら両方に同じ値）。
pub(crate) fn number_pair(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<(f64, f64)>, Error> {
    number_pair_as(s, range, budget, false)
}

/// 数 1〜2 個を、Chrome の f32 の積み方で（[`chrome_f32`]。feMorphology の radius・feTurbulence の baseFrequency。
/// 値は f32 で表せる f64。ADR-212 (1)(a)・ADR-216 (1)(a)）。
pub(crate) fn number_pair_f32(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<(f64, f64)>, Error> {
    number_pair_as(s, range, budget, true)
}

fn number_pair_as(s: &[u8], range: Span, budget: &Budget<'_>, f32: bool) -> Result<Option<(f64, f64)>, Error> {
    let mut sc = Scanner::new(range.of(s), budget_ref(budget));
    sc.skip_wsp()?;
    let Some(x) = item(&mut sc, f32)? else { return Ok(None) };
    if sc.at_end()? {
        return Ok(Some((x, x)));
    }
    let Some(y) = item(&mut sc, f32)? else { return Ok(None) };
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

/// 整数 1〜2 個（数 1〜2 個の文法を Chrome の f32 の積み方で読み、0 の向きに切り捨てて i32 で頭打ち。feConvolveMatrix の
/// `order`。ADR-213 (1)）。
pub(crate) fn integer_pair(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<Option<(i32, i32)>, Error> {
    // `as` は 0 の向きに切り捨て、i32 の外は端に頭打ちにする（数は有限）
    Ok(number_pair_f32(s, range, budget)?.map(|(x, y)| (x as i32, y as i32)))
}

/// 数の並び。数を順に `f` に渡し、並びの長さを返す（壊れた値なら途中まで渡したあとで None）。木の数の並び（`values`・
/// `tableValues`・`kernelMatrix`）はどれも f32 の口（[`number_list_f32`]）で読むので、この f64 の口を呼ぶのは並びの文法の
/// 試験とファズの対象だけ（f32 に丸めない並びを読む属性が入るまで、文法の基準として残す）。
pub(crate) fn number_list(
    s: &[u8],
    range: Span,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(f64) -> Result<(), Error>,
) -> Result<Option<usize>, Error> {
    number_list_as(s, range, budget, false, f)
}

/// 数の並び、Chrome の f32 の積み方で（[`number_f32`] と同じ）。
pub(crate) fn number_list_f32(
    s: &[u8],
    range: Span,
    budget: &Budget<'_>,
    f: &mut dyn FnMut(f64) -> Result<(), Error>,
) -> Result<Option<usize>, Error> {
    number_list_as(s, range, budget, true, f)
}

fn number_list_as(
    s: &[u8],
    range: Span,
    budget: &Budget<'_>,
    f32: bool,
    f: &mut dyn FnMut(f64) -> Result<(), Error>,
) -> Result<Option<usize>, Error> {
    let mut sc = Scanner::new(range.of(s), budget_ref(budget));
    sc.skip_wsp()?;
    let mut n = 0usize;
    while !sc.at_end()? {
        let Some(x) = item(&mut sc, f32)? else { return Ok(None) };
        f(x)?;
        n = n.saturating_add(1);
    }
    Ok(Some(n))
}

#[cfg(test)]
mod tests;
