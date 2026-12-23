//! 書体の指定（[`FontSpec`]）から、可変の軸の値（`fvar` の目盛り。16.16）を作る。正規化と `avar` は [`super::var`]。
//!
//! 順は、(1) CSS の値の決める軸はその値、ほかの軸は、名前つきの実体を 1 つ選ぶ書体ではその値・選ばない書体では既定の値 →
//! (2) `font-variation-settings`（同じ軸はあとの指定が勝つ）。どれも軸の範囲に収める（ADR の決め。Chrome の答えと照らした）。
//!
//! - `font-weight` → `wght`・`font-stretch`（%）→ `wdth`：CSS の数のまま連続に動かす。名前つきの実体を選ぶのは、下の 3 つ
//! - `font-style` → `ital`・`slnt`：`italic` は、`ital` の軸（1 に届くもの）があれば 1 で、`slnt` は動かさない。なければ `slnt` を −14
//!   （CSS の `oblique` の既定の角度）。`oblique a` は、角度に依らず `ital` が 0 で、`slnt` が −a（CSS は時計回りに正、`slnt` は
//!   反時計回りに正）
//! - `font-size` → `opsz`：`font-optical-sizing: auto` のとき、文字の大きさ（ユーザー単位）をそのまま使う。変形は見ない
//!
//! 名前つきの実体を選ぶのは（[`Seek`]。名前は [`step_of`] が読む）：
//!
//! - 代わりの書体として選んだ書体：太さを 100 刻みに丸め、macOS の太さの目盛りで名前のいちばん近い実体にする。`wght`・`wdth` も
//!   その値で、`font-stretch` は見ない（SF Compact の Regular は `wght` 457.9、CJK Symbols Fallback の Regular は 542 で、CSS の
//!   数とは違う。Thonburi UI の 500 は Bold）
//! - `wght` か `wdth` の目盛りが CSS と違う（1〜1000 の外に出る）書体：段の名前（Light・Regular・Bold・Black と Condensed・Extended）を
//!   300・400・700・900 と 75%・125% とみて、CSS Fonts の照合の順（幅 → 太さ）で選ぶ（macOS では Skia だけ。`wght` は 0.48〜3.2、
//!   `wdth` は 0.62〜1.3）。「いちばん近い段」ではない：狭い段と広い段に太字がなく、600 は Black に当たる
//! - 太さ 600 以上で、登録していない軸のある書体：Bold の実体。その値にするのは、登録していない軸だけ（macOS で太字の値が既定と違うのは、`system-ui` の斜体と
//!   SF Mono の `YAXS`。Chrome で届くのは `system-ui` の斜体だけ）

use super::basic::Face;
use super::bytes::{Records, cut, tail, u16_at};
use super::metrics::{AxisRange, Fvar};
use super::select::weight_axis_is_css;
use super::sfnt::Table;
use super::spec::{FontSpec, Slope};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::MVec;

/// 名前つきの段を探すとき、前から見る実体の数と名前の記録の数（版に入る定数。Skia は 10 個と 1,032 個で、使う名前は 56 番目まで。
/// macOS でいちばん多いのは SFNS と ADTNumeric の 369 個で、ADTNumeric の段の名前は 205 番から）。
pub(crate) const MAX_STEPS: usize = 512;
pub(crate) const MAX_STEP_NAMES: usize = 4096;

/// 16.16 の 1。
const ONE: i32 = 1 << 16;
/// ふつうの幅（%）と、CSS Fonts の照合で太さの探し方が変わる境（16.16）。
const NORMAL_WIDTH: i32 = 100 * ONE;
const MEDIUM: i32 = 500 * ONE;
/// 登録していない軸を、太字の実体の値にする太さ。
const BOLD_FROM: i32 = 600 * ONE;
/// `italic` を `slnt` で傾ける角度（度）。CSS の `oblique` の既定の角度と同じ。
const ITALIC_ANGLE: i32 = 14 * ONE;

/// 段の名前の語と、CSS の太さ（目盛りの違う書体の段に使う 4 つだけ。[`super::select`] の段とそろえる）・macOS の太さの目盛り
/// （Regular が 0、Bold が 40）。`thin` は、SF では 100（Ultralight）の次の 200 の段、Noto では 200（ExtraLight）の前の 100 の段の
/// 名前なので、間に置く。
const WEIGHTS: [(&[u8], Option<i32>, i32); 12] = [
    (b"ultralight", None, -80),
    (b"thin", None, -70),
    (b"extralight", None, -60),
    (b"light", Some(300), -40),
    (b"regular", Some(400), 0),
    (b"medium", None, 23),
    (b"semibold", None, 30),
    (b"demibold", None, 30),
    (b"bold", Some(700), BOLD),
    (b"heavy", None, 56),
    (b"extrabold", None, 56),
    (b"black", Some(900), 62),
];
const BOLD: i32 = 40;
/// CSS の太さ 100・200・…・900 の、macOS の太さの目盛り。
const SCALE: [i32; 9] = [-80, -60, -40, 0, 23, 30, BOLD, 56, 62];

/// 数を 16.16 に（四捨五入。収まらなければ端）。
fn fixed(v: f64) -> i32 {
    (v * f64::from(ONE)).round() as i32
}

/// 軸の範囲に収める。
fn within(v: i32, r: &AxisRange) -> i32 {
    v.max(r.min).min(r.max)
}

/// 軸の目盛りが CSS の幅（%）か。
fn is_percent(r: &AxisRange) -> bool {
    r.min >= ONE && r.max <= 1000 * ONE
}

/// `font-style` に当たる、`ital` と `slnt` の値（16.16。`slnt` は度で、右へ傾くのが負。動かさなければ `None`）。`ital` は書体の軸の範囲。
fn slope(style: Slope, ital: Option<AxisRange>) -> (i32, Option<i32>) {
    match style {
        Slope::Normal => (0, Some(0)),
        Slope::Italic if ital.is_some_and(|r| r.max >= ONE) => (ONE, None),
        Slope::Italic => (0, Some(ITALIC_ANGLE.saturating_neg())),
        Slope::Oblique(a) => (0, Some(fixed(a).saturating_neg())),
    }
}

/// 書体の指定 `spec` に当たる軸の値を、軸の順に `out` に入れる（前の中身は消す）。`substitute` は、代わりの書体として選んだ書体か。
pub(crate) fn values(
    budget: &Budget<'_>,
    face: Face<'_>,
    fvar: &Fvar<'_>,
    (spec, substitute): (&FontSpec<'_>, bool),
    out: &mut MVec<'_, i32>,
) -> Result<(), Error> {
    out.clear();
    // 軸を 4 度たどる：名前つきの 3 つの軸と、登録していない軸を探す
    budget.spend(cost::VAR_AXIS.saturating_mul(fvar.axes() as u64).saturating_mul(4))?;
    let axes = || (0..fvar.axes()).filter_map(|i| fvar.axis(i));
    // 同じ名前の軸が 2 つあれば、前のもので決める（書体の選び方と同じ）
    let range = |tag: &[u8; 4]| axes().find(|a| &a.tag.0 == tag).map(|a| a.range);
    let (weight, width) = (range(b"wght"), range(b"wdth"));
    let css_weight = weight.is_none_or(|r| weight_axis_is_css(&r));
    let percent = width.is_none_or(|r| is_percent(&r));
    let (ital, slnt) = slope(spec.slope, range(b"ital"));

    let seek = if substitute {
        Some(Seek::Near(scale(spec.weight)))
    } else if !css_weight || !percent {
        Some(Seek::Css(fixed(spec.weight), fixed(spec.stretch)))
    } else if fixed(spec.weight) >= BOLD_FROM && axes().any(|a| !is_registered(&a.tag.0)) {
        Some(Seek::Bold)
    } else {
        None
    };
    let step = match seek {
        Some(seek) => step_for(budget, face, fvar, seek)?.and_then(|k| fvar.instance(k)),
        None => None,
    };
    // 太さで選んだ太字の実体は、登録していない軸だけに使う。ほかの 2 つは、CSS が決めない軸の全部（`opsz` と `slnt` も）
    let own_only = matches!(seek, Some(Seek::Bold));
    // 代わりの書体は、太さと幅も実体の値（段の名前の実体がなければ、CSS の数）
    let by_css = !substitute || step.is_none();

    for i in 0..fvar.axes() {
        budget.spend(cost::VAR_AXIS)?;
        let Some(axis) = fvar.axis(i) else { break };
        let value = match &axis.tag.0 {
            b"wght" if css_weight && by_css => Some(fixed(spec.weight)),
            b"wdth" if percent && by_css => Some(fixed(spec.stretch)),
            b"opsz" if spec.optical => Some(fixed(spec.size)),
            b"ital" => Some(ital),
            b"slnt" => slnt,
            _ => None,
        };
        let step = step.filter(|_| !own_only || !is_registered(&axis.tag.0));
        let value = value.or_else(|| step.and_then(|s| s.coord(i))).unwrap_or(axis.range.default);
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

/// 登録済みの軸か。
fn is_registered(tag: &[u8; 4]) -> bool {
    matches!(tag, b"wght" | b"wdth" | b"opsz" | b"ital" | b"slnt")
}

/// 太さ（CSS の数）を 100 刻みに四捨五入し（100〜900 の内）、macOS の太さの目盛りにする。
fn scale(weight: f64) -> i32 {
    let hundreds = fixed(weight).saturating_add(50 * ONE).checked_div(100 * ONE).unwrap_or(0);
    let place = usize::try_from(hundreds).unwrap_or(0).saturating_sub(1);
    SCALE.get(place).or(SCALE.last()).copied().unwrap_or(0)
}

/// 名前つきの実体の選び方。
#[derive(Debug, Clone, Copy)]
enum Seek {
    /// 太さと幅（16.16）に、CSS Fonts の照合の順でいちばん先に当たるもの
    Css(i32, i32),
    /// 幅が 100% にいちばん近いもののうち、macOS の目盛りの太さがいちばん近いもの
    Near(i32),
    /// 幅が 100% の Bold
    Bold,
}

/// 名前つきの段：CSS の太さ（16.16。目盛りの違う書体の段に使わない名前は `None`）・macOS の目盛りの太さ・幅（16.16）。
#[derive(Debug, Clone, Copy)]
struct Step {
    css: Option<i32>,
    scale: i32,
    width: i32,
}

impl Seek {
    /// 段の、求めたものとの離れ方（小さいほどよい）。求めたものになりえなければ `None`。
    fn gap(self, step: Step) -> Option<(u8, u32, u8, u32)> {
        match self {
            Seek::Css(weight, width) => Some(css_gap((weight, width), (step.css?, step.width))),
            Seek::Near(scale) => Some((0, step.width.abs_diff(NORMAL_WIDTH), 0, step.scale.abs_diff(scale))),
            Seek::Bold => (step.width == NORMAL_WIDTH && step.scale == BOLD).then_some((0, 0, 0, 0)),
        }
    }
}

/// `seek` に当たる名前つきの実体の番号。当たる段の名前を持つ実体がなければ `None`。
fn step_for(budget: &Budget<'_>, face: Face<'_>, fvar: &Fvar<'_>, seek: Seek) -> Result<Option<usize>, Error> {
    let names = face.table(Table::Name).unwrap_or(&[]);
    let count = usize::from(u16_at(names, 2).unwrap_or(0));
    let rows = Records::new(names, 6, count.min(MAX_STEP_NAMES), 12);
    let mut best = None;
    for k in 0..rows.len() {
        budget.spend(cost::OP_STEP)?;
        let Some((id, text)) = rows.get(k).and_then(|r| english(names, r)) else { continue };
        budget.spend(cost::LOOKUP)?;
        let Some(gap) = step_of(text).and_then(|s| seek.gap(s)) else { continue };
        for i in 0..fvar.instances().min(MAX_STEPS) {
            budget.spend(cost::OP_STEP)?;
            // 同じ近さなら、前の実体
            let rank = (gap, i);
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

/// 段の名前（語は [`WEIGHTS`] と Condensed・Extended。傾きの Italic・Oblique は読み飛ばす。大文字と小文字は区別しない）を読む。ほかの
/// 語（SF の G1 など）があれば `None`。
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
        let twice = match word {
            b"italic" | b"oblique" => false,
            b"condensed" => width.replace(75).is_some(),
            b"extended" => width.replace(125).is_some(),
            _ => weight.replace(WEIGHTS.iter().find(|w| w.0 == word)?).is_some(),
        };
        if twice {
            return None;
        }
    }
    let (css, scale) = weight.map_or((Some(400), 0), |w| (w.1, w.2));
    let whole = |v: i32| v.saturating_mul(ONE);
    Some(Step { css: css.map(whole), scale, width: whole(width.unwrap_or(100)) })
}

/// 求めた太さと幅からの離れ方（CSS Fonts の照合の順。小さいほどよい）：幅の側・幅の差・太さの側・太さの差。
fn css_gap((weight, width): (i32, i32), step: (i32, i32)) -> (u8, u32, u8, u32) {
    // 太さは、500 までを求めたら細い方から、超えれば太い方から（500 の段の名前はないので、CSS の「400〜500 はまず 500 まで」は要らない）。
    // 幅は、100% 以下を求めたら狭い方から、超えれば広い方から
    let side = |have: i32, want: i32, turn: i32| match have {
        h if h == want => 0u8,
        h if (h < want) == (want <= turn) => 1,
        _ => 2,
    };
    let (w, s) = (side(step.0, weight, MEDIUM), side(step.1, width, NORMAL_WIDTH));
    (s, step.1.abs_diff(width), w, step.0.abs_diff(weight))
}

#[cfg(test)]
mod tests;
