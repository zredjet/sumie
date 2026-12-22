//! 書体の指定（[`FontSpec`]）から、可変の軸の値（`fvar` の目盛り。16.16）を作る。正規化と `avar` は [`super::var`]。
//!
//! 順は、(1) 書体の既定の値（目盛りの違う書体は、名前つきの段の値）→ (2) CSS の値を登録済みの軸へ → (3) `font-variation-settings`
//! （同じ軸はあとの指定が勝つ）。どれも軸の範囲に収める（ADR の決め。Chrome の答えと照らした）。
//!
//! - `font-weight` → `wght`・`font-stretch`（%）→ `wdth`：連続に動かす。目盛りが CSS と違う（1〜1000 の外に出る）書体は、名前つきの
//!   実体を 1 つ選んで、その値を全部の軸に使う（macOS では Skia だけ。`wght` は 0.48〜3.2、`wdth` は 0.62〜1.3）。段の名前（Light・
//!   Regular・Bold・Black と Condensed・Extended）を 300・400・700・900 と 75%・125% とみて、CSS Fonts の照合の順（幅 → 太さ）で選ぶ。
//!   「いちばん近い段」ではない：狭い段と広い段に太字がなく、600 は Black に当たる（Chrome と同じ）
//! - `font-style` → `ital`・`slnt`：`italic` は、`ital` があれば 1、なければ `slnt` を −14（CSS の `oblique` の既定の角度）。`oblique a` は
//!   `slnt` を −a（CSS は時計回りに正、`slnt` は反時計回りに正）。右へ傾ける `oblique` で、`slnt` が右へ動かず `ital` があれば、`ital` を
//!   1 にする。求めた向きに傾くかの境は、書体の選び方（単位 F）の答えと同じ
//! - `font-size` → `opsz`：`font-optical-sizing: auto` のとき、文字の大きさ（ユーザー単位）をそのまま使う。変形は見ない

use super::basic::Face;
use super::bytes::{Records, cut, tail, u16_at};
use super::metrics::{AxisRange, Fvar};
use super::sfnt::Table;
use super::spec::{FontSpec, Slope};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;

/// 名前つきの段を探すとき、前から見る実体の数と名前の記録の数（版に入る定数。Skia は 10 個と 1,032 個で、使う名前は 56 番目まで）。
pub(crate) const MAX_STEPS: usize = 64;
pub(crate) const MAX_STEP_NAMES: usize = 4096;

/// 16.16 の 1。
const ONE: i32 = 1 << 16;
/// ふつうの幅（%）と、CSS Fonts の照合で太さの探し方が変わる境（16.16）。
const NORMAL_WIDTH: i32 = 100 * ONE;
const REGULAR: i32 = 400 * ONE;
const MEDIUM: i32 = 500 * ONE;
/// `italic` を `slnt` で傾ける角度（度。CSS の `oblique` の既定の角度と同じ）。
const ITALIC_ANGLE: i32 = 14 * ONE;

/// 数を 16.16 に（四捨五入。収まらなければ端）。
fn fixed(v: f64) -> i32 {
    (v * f64::from(ONE)).round() as i32
}

/// 軸の範囲に収める。
fn within(v: i32, r: &AxisRange) -> i32 {
    v.max(r.min).min(r.max)
}

/// 軸の目盛りが CSS の太さ（1〜1000）か。書体の選び方（単位 F）と同じ境。
fn is_css_weight(r: &AxisRange) -> bool {
    r.min >= ONE && r.max <= 1000 * ONE
}

/// 軸の目盛りが CSS の幅（%）か。
fn is_percent(r: &AxisRange) -> bool {
    r.min >= ONE && r.max <= 1000 * ONE
}

/// `font-style` に当たる、`ital` と `slnt` の値（16.16。`slnt` は度で、右へ傾くのが負）。`ital`・`slnt` は書体の軸の範囲。
fn slope(style: Slope, ital: Option<AxisRange>, slnt: Option<AxisRange>) -> (i32, i32) {
    let has_italic = ital.is_some_and(|r| r.max > 0);
    match style {
        Slope::Normal => (0, 0),
        Slope::Italic if has_italic => (ONE, 0),
        Slope::Italic => (0, ITALIC_ANGLE.saturating_neg()),
        Slope::Oblique(a) if a > 0.0 && has_italic && slnt.is_none_or(|r| r.min >= 0) => (ONE, 0),
        Slope::Oblique(a) => (0, fixed(-a)),
    }
}

/// 書体の指定 `spec` に当たる軸の値を、軸の順に `out` に入れる（前の中身は消す）。
pub(crate) fn values(
    budget: &Budget<'_>,
    face: Face<'_>,
    fvar: &Fvar<'_>,
    spec: &FontSpec<'_>,
    out: &mut MVec<'_, i32>,
) -> Result<(), Error> {
    out.clear();
    // 同じ名前の軸が 2 つあれば、前のもので決める（書体の選び方と同じ）
    let range =
        |tag: &[u8; 4]| (0..fvar.axes()).filter_map(|i| fvar.axis(i)).find(|a| &a.tag.0 == tag).map(|a| a.range);
    budget.spend(cost::VAR_AXIS.saturating_mul(fvar.axes() as u64).saturating_mul(4))?;
    let (weight, width) = (range(b"wght"), range(b"wdth"));
    let css_weight = weight.is_none_or(|r| is_css_weight(&r));
    let percent = width.is_none_or(|r| is_percent(&r));
    let step = if css_weight && percent { None } else { step_for(budget, face, fvar, spec)? };
    let step = step.and_then(|k| fvar.instance(k));
    let (ital, slnt) = slope(spec.slope, range(b"ital"), range(b"slnt"));

    for i in 0..fvar.axes() {
        budget.spend(cost::VAR_AXIS)?;
        let Some(axis) = fvar.axis(i) else { break };
        let value = match &axis.tag.0 {
            b"wght" if css_weight => fixed(spec.weight),
            b"wdth" if percent => fixed(spec.stretch),
            b"opsz" if spec.optical => fixed(spec.size),
            b"ital" => ital,
            b"slnt" => slnt,
            _ => step.and_then(|s| s.coord(i)).unwrap_or(axis.range.default),
        };
        out.push(within(value, &axis.range))?;
    }
    for v in spec.variations {
        budget.spend(cost::OP_STEP.saturating_mul(fvar.axes() as u64))?;
        for i in 0..fvar.axes() {
            if let (Some(axis), Some(to)) = (fvar.axis(i), out.get_mut(i))
                && axis.tag == v.axis
            {
                *to = within(fixed(v.value), &axis.range);
            }
        }
    }
    Ok(())
}

/// 名前つきの段の太さと幅（CSS の値とみた 16.16）。
type Step = (i32, i32);

/// 指定に当たる名前つきの実体の番号。段の名前を持つ実体がなければ `None`（軸は既定の値のまま）。
fn step_for(budget: &Budget<'_>, face: Face<'_>, fvar: &Fvar<'_>, spec: &FontSpec<'_>) -> Result<Option<usize>, Error> {
    let want = (fixed(spec.weight), fixed(spec.stretch));
    let names = face.table(Table::Name).unwrap_or(&[]);
    let count = usize::from(u16_at(names, 2).unwrap_or(0));
    let rows = Records::new(names, 6, count.min(MAX_STEP_NAMES), 12);
    let mut best = None;
    for k in 0..rows.len() {
        budget.spend(cost::OP_STEP)?;
        let Some((id, text)) = rows.get(k).and_then(|r| english(names, r)) else { continue };
        budget.spend(cost::LOOKUP)?;
        let Some(step) = step_of(text) else { continue };
        for i in 0..fvar.instances().min(MAX_STEPS) {
            budget.spend(cost::OP_STEP)?;
            // 同じ近さなら、前の実体
            let rank = (gap(want, step), i);
            if fvar.instance(i).is_some_and(|v| v.name == id) && best.is_none_or(|b| rank < b) {
                best = Some(rank);
            }
        }
    }
    Ok(best.map(|b| b.1))
}

/// 英語の名前の記録なら、名前の番号と文字（2 バイトずつの符号なら、そのバイト列）。
fn english<'a>(names: &'a [u8], row: &[u8]) -> Option<(u16, &'a [u8])> {
    let number = |at| u16_at(row, at);
    if !matches!((number(0)?, number(2)?, number(4)?), (0, _, 0) | (1, 0, 0) | (3, _, 0x0409)) {
        return None;
    }
    let storage = tail(names, usize::from(u16_at(names, 4)?))?;
    Some((number(6)?, cut(storage, usize::from(number(10)?), usize::from(number(8)?))?))
}

/// 段の名前（語は Light・Regular・Bold・Black・Condensed・Extended だけ。大文字と小文字は区別しない）を読む。ほかの語があれば `None`。
fn step_of(text: &[u8]) -> Option<Step> {
    // 2 バイトずつの符号は、上の桁の 0 を除く（1 バイトの符号の名前に 0 は出ない）。小文字にする `| 0x20` でほかの字が英字にはならない
    let mut name = [0u8; 32];
    if text.len() > name.len().saturating_mul(2) {
        return None;
    }
    let mut len = 0usize;
    for &b in text.iter().filter(|b| **b != 0) {
        *name.get_mut(len)? = b | 0x20;
        len = len.saturating_add(1);
    }
    let (mut weight, mut width) = (None, None);
    for word in name.get(..len)?.split(|b| *b == b' ') {
        let (slot, value) = match word {
            b"light" => (&mut weight, 300),
            b"regular" => (&mut weight, 400),
            b"bold" => (&mut weight, 700),
            b"black" => (&mut weight, 900),
            b"condensed" => (&mut width, 75),
            b"extended" => (&mut width, 125),
            _ => return None,
        };
        if slot.replace(fixed(f64::from(value))).is_some() {
            return None;
        }
    }
    Some((weight.unwrap_or(REGULAR), width.unwrap_or(NORMAL_WIDTH)))
}

/// 求めた値との離れ方（CSS Fonts の照合の順。小さいほどよい）：幅の側・幅の差・太さの側・太さの差。
fn gap((weight, width): Step, step: Step) -> (u8, u32, u8, u32) {
    let side = |below_first: bool, below: bool| if below == below_first { 1u8 } else { 2 };
    let of_width = match step.1 {
        w if w == width => 0,
        // 100% 以下を求めたら狭い方から、超えれば広い方から
        w => side(width <= NORMAL_WIDTH, w < width),
    };
    let of_weight = match step.0 {
        w if w == weight => 0,
        // 400〜500 は、500 まで → 細い方 → 太い方
        w if (REGULAR..=MEDIUM).contains(&weight) => match w {
            _ if w < weight => 2,
            _ if w <= MEDIUM => 1,
            _ => 3,
        },
        w => side(weight < REGULAR, w < weight),
    };
    (of_width, step.1.abs_diff(width), of_weight, step.0.abs_diff(weight))
}

#[cfg(test)]
mod tests;
