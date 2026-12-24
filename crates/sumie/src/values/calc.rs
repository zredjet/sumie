//! 段 2：数学の関数（`calc()`・`min()`・`round()`・`sin()` など。CSS Values 4 §10 と、5 の `progress()`）。
//!
//! - 字句を読みながら計算する。入れ子は明示の積み上げ（[`MATH_DEPTH`] 段まで。かっこも 1 段。Chrome 159 と同じ）で、値の木は持たない
//! - 値は型（長さ・角度・時間・周波数・解像度・割合の指数）を持つ。足し引きと比べは同じ型だけ、掛け算と割り算は指数を足し引き
//!   する。`calc(1px*1px/1px)`・`calc(1px*(1turn/1deg))` は受け、`calc(1px*2px)` のように余った型は呼び手が断る
//! - 割合の読み方は所による（[`Percents`]）：長さになる所では「数 ＋ 割合」の組と、基準で数にした値の両方を持って進め、組で
//!   書けない式（`min(1px,5%)` など）に [`SPLIT`] の印を付ける（組は受け継いだ先の基準で解き直せる。印のある値は、その基準でしか
//!   正しくない）
//! - NaN と ±∞ は計算の中だけで許す。外へは [`Num::as_number`]・[`Num::as_length`]・[`Num::as_angle`] が有限の値にして出す（NaN は 0。
//!   長さは ±2²⁵、角度の ∞ は 0。Chrome 159 で測った）
//! - 演算の順は書いた順。`round`・`mod`・`rem` の余りは正確な余り（f64 の `%`）で求める

use super::{Unit, Values};
use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind, Nest, Token, ident_is};
use crate::error::Error;
use crate::math;
use crate::mem::{MVec, Plain};

/// 数学の関数の入れ子の上限（かっこも 1 段。超えれば壊れた値。Chrome 159 と同じ）。
pub(crate) const MATH_DEPTH: usize = 100;
/// 長さの絶対値の上限（Chrome と同じ。2²⁵）。
pub(crate) const LENGTH_MAX: f64 = 33_554_432.0;
/// 角度の絶対値の上限（[`Num::as_angle`]）。
const ANGLE_MAX: f64 = 2_867_080_569_122_160.0;
/// 余りを求める商の大きさの上限（2 の冪）。これより大きい商の余りは 0 とみる（余りの桁の回しを決まった数で止める）。
const QUOTIENT_BITS: u32 = 256;

/// 型の並びの番号。
const LENGTH: usize = 0;
const ANGLE: usize = 1;
const TIME: usize = 2;
const FREQUENCY: usize = 3;
const RESOLUTION: usize = 4;

/// 型（基本の型ごとの指数。割合は長さとして数える）。
type Dims = [i8; 5];
const NUMBER: Dims = [0; 5];

const fn unit_dims(k: usize) -> Dims {
    match k {
        LENGTH => [1, 0, 0, 0, 0],
        ANGLE => [0, 1, 0, 0, 0],
        TIME => [0, 0, 1, 0, 0],
        FREQUENCY => [0, 0, 0, 1, 0],
        _ => [0, 0, 0, 0, 1],
    }
}

/// 長さの項があった・割合の項があった・組で書けない式だった（`full` だけが正しい）。
pub(crate) const HAS_LENGTH: u8 = 1;
pub(crate) const HAS_PERCENT: u8 = 2;
pub(crate) const SPLIT: u8 = 4;
/// `pct` を使っている（`v` ＋ `pct`% の組）。
const PAIR: u8 = 8;

/// 割合の読み方。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Percents {
    /// 書けない（角度・`font-weight` など）
    No,
    /// 割合という型（`opacity`・色の成分など）。基準が 100 の長さとみて計算し、答えが割合だけなら割合（`calc(50% + 1px)` は
    /// 読めず、`calc(1px/50%)` は 0.02。Chrome 159 と同じ）
    Own,
    /// 長さになる。基準（100% の長さ）が分かっていれば渡す
    Of(Option<f64>),
}

/// 計算の文脈。`px` は文脈の要る長さの単位（em・vw など）を px にする口（値と単位の字句。知らない単位なら None。形だけを確かめる段は何か有限の値を返す）。
pub(crate) struct Scene<'f> {
    pub(crate) percents: Percents,
    pub(crate) px: &'f dyn Fn(f64, Unit) -> Option<f64>,
    /// `size` という言葉の px（`calc-size()` の式だけ。ほかでは書けない）
    pub(crate) size: Option<f64>,
}

/// 計算の途中と結果の値：`v`（px・度・秒・Hz・dppx・割合の数）と長さになる割合の係数 `pct`、それを基準で数にした `full`（割合が
/// なければ `v` と同じ。基準が分からなければ NaN）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Num {
    pub(crate) v: f64,
    pub(crate) pct: f64,
    pub(crate) full: f64,
    dims: [i8; 5],
    pub(crate) flags: u8,
    pad: [u8; 2],
}

impl Plain for Num {}

impl Num {
    const ZERO: Num = Num::made(0.0, NUMBER, 0);

    const fn made(v: f64, dims: Dims, flags: u8) -> Num {
        Num { v, pct: 0.0, full: v, dims, flags, pad: [0; 2] }
    }

    /// 単位のない数か（`full`）。
    pub(crate) fn as_number(&self) -> Option<f64> {
        (self.dims == NUMBER).then(|| calm(self.full, f64::from(f32::MAX)))
    }

    /// 割合（[`Percents::Own`] の所。基準が 100 なので `full` が割合の数）。
    pub(crate) fn as_percent(&self) -> Option<f64> {
        let only = self.flags & HAS_PERCENT != 0 && self.flags & HAS_LENGTH == 0;
        (self.dims == unit_dims(LENGTH) && only).then(|| calm(self.full, f64::from(f32::MAX)))
    }

    /// 長さ：px と割合の係数。組で書けない式なら `full`（[`SPLIT`] を見て分ける）。
    pub(crate) fn as_length(&self) -> Option<(f64, f64)> {
        let v = if self.flags & SPLIT != 0 { self.full } else { self.v };
        (self.dims == unit_dims(LENGTH)).then(|| (calm(v, LENGTH_MAX), calm(self.pct, f64::from(f32::MAX))))
    }

    /// 長さを基準で数にした px。
    pub(crate) fn as_px(&self) -> Option<f64> {
        (self.dims == unit_dims(LENGTH)).then(|| calm(self.full, LENGTH_MAX))
    }

    /// 角度（度）。大きすぎれば 0（Chrome 159 は ±2867080569122160 度 ＝ 360 の倍数に切るので、向きは 0 度と同じ）。
    pub(crate) fn as_angle(&self) -> Option<f64> {
        self.as_angle_raw().map(|v| if v.abs() < ANGLE_MAX { v } else { 0.0 })
    }

    /// 角度（度）。±∞ をそのまま返す（`oblique` は ±90 度に切る）。NaN は 0。
    pub(crate) fn as_angle_raw(&self) -> Option<f64> {
        (self.dims == unit_dims(ANGLE)).then(|| if self.full.is_nan() { 0.0 } else { self.full })
    }

    /// 時間か。
    pub(crate) fn is_time(&self) -> bool {
        self.dims == unit_dims(TIME)
    }

    /// 解像度（dppx）。
    pub(crate) fn as_dppx(&self) -> Option<f64> {
        (self.dims == unit_dims(RESOLUTION)).then(|| calm(self.full, f64::from(f32::MAX)))
    }

    /// 割合の項だけでできているか（基準に依らず、割合のまま計算できる）。
    pub(crate) fn pure_percent(&self) -> bool {
        self.paired() && self.flags & HAS_LENGTH == 0 && self.v == 0.0
    }

    fn paired(&self) -> bool {
        self.flags & PAIR != 0
    }

    /// 割合の項だけで、長さの項のない式の答えか（組で書けない式も）。
    pub(crate) fn is_percentage(&self) -> bool {
        self.flags & (HAS_PERCENT | HAS_LENGTH) == HAS_PERCENT
    }

    /// 値が基準に依るか（組か、組で書けない式か）。
    pub(crate) fn needs_basis(&self) -> bool {
        self.flags & (PAIR | SPLIT) != 0
    }

    /// 組では書けない値にする（あとは `full` だけを使う）。
    fn needing_basis(self) -> Num {
        Num { v: self.full, pct: 0.0, flags: self.flags & !PAIR | SPLIT, ..self }
    }

    fn negated(self) -> Num {
        Num { v: -self.v, pct: -self.pct, full: -self.full, ..self }
    }
}

/// 計算の結果を有限の値にする。
fn calm(v: f64, most: f64) -> f64 {
    if v.is_nan() { 0.0 } else { math::clamp(v, -most, most) }
}

/// 関数の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Func {
    /// `calc()` とただのかっこ
    Calc,
    Min,
    Max,
    Clamp,
    Round,
    Mod,
    Rem,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Pow,
    Sqrt,
    Hypot,
    Log,
    Exp,
    Abs,
    Sign,
    Progress,
}

impl Plain for Func {}

const FUNCTIONS: &[(&[u8], Func)] = &[
    (b"calc", Func::Calc),
    (b"-webkit-calc", Func::Calc),
    (b"min", Func::Min),
    (b"max", Func::Max),
    (b"clamp", Func::Clamp),
    (b"round", Func::Round),
    (b"mod", Func::Mod),
    (b"rem", Func::Rem),
    (b"sin", Func::Sin),
    (b"cos", Func::Cos),
    (b"tan", Func::Tan),
    (b"asin", Func::Asin),
    (b"acos", Func::Acos),
    (b"atan", Func::Atan),
    (b"atan2", Func::Atan2),
    (b"pow", Func::Pow),
    (b"sqrt", Func::Sqrt),
    (b"hypot", Func::Hypot),
    (b"log", Func::Log),
    (b"exp", Func::Exp),
    (b"abs", Func::Abs),
    (b"sign", Func::Sign),
    (b"progress", Func::Progress),
];

fn func_of(s: &[u8], t: &Token) -> Option<Func> {
    if t.kind != Kind::Function {
        return None;
    }
    FUNCTIONS.iter().find(|(n, _)| ident_is(s, t.inner, t.escaped, n)).map(|&(_, f)| f)
}

/// 字句が数学の関数の始まりか。
pub(crate) fn is_math(s: &[u8], t: &Token) -> bool {
    func_of(s, t).is_some()
}

/// `round()` の丸め方。
const NEAREST: u8 = 0;
const UP: u8 = 1;
const DOWN: u8 = 2;
const TO_ZERO: u8 = 3;

/// [`Frame::open`] の印：`clamp()` の下が `none`・上が `none`・言葉を読んだので次は決まった区切りだけ。
const NO_LEAST: u8 = 1;
const NO_MOST: u8 = 2;
const HOLD: u8 = 4;

/// 待っている演算。
const NONE: u8 = 0;
const ADD: u8 = 1;
const SUB: u8 = 2;
const MUL: u8 = 3;
const DIV: u8 = 4;

/// 入れ子の 1 段：和・積・終わった引数（`a`・`b`。`min`・`max`・`hypot` は走る値だけ）。
#[repr(C)]
#[derive(Clone, Copy)]
struct Frame {
    sum: Num,
    prod: Num,
    a: Num,
    b: Num,
    func: Func,
    /// 終わった引数の数（2 で止める `min` などは 255 まで）
    args: u8,
    add: u8,
    mul: u8,
    way: u8,
    open: u8,
    pad: [u8; 2],
}

impl Plain for Frame {}

/// 積み上げの 1 段の大きさ（木を作る段の確保の見積もりに使う）。
pub(crate) const MATH_FRAME_BYTES: u64 = size_of::<Frame>() as u64;

impl Frame {
    const fn new(func: Func) -> Frame {
        Frame {
            sum: Num::ZERO,
            prod: Num::ZERO,
            a: Num::ZERO,
            b: Num::ZERO,
            func,
            args: 0,
            add: NONE,
            mul: NONE,
            way: NEAREST,
            open: 0,
            pad: [0; 2],
        }
    }

    /// 引数の代わりの言葉（`round()` の丸め方・`clamp()` の `none`）なら読む。
    fn take_word(&mut self, s: &[u8], t: &Token) -> Option<()> {
        let is = |w: &[u8]| ident_is(s, t.inner, t.escaped, w);
        if self.add != NONE || self.mul != NONE {
            return None;
        }
        match (self.func, self.args) {
            (Func::Round, 0) if self.open == 0 => {
                self.way = if is(b"nearest") {
                    NEAREST
                } else if is(b"up") {
                    UP
                } else if is(b"down") {
                    DOWN
                } else if is(b"to-zero") {
                    TO_ZERO
                } else {
                    return None;
                };
                // 丸め方は 1 度だけ
                self.open = NO_LEAST;
            }
            (Func::Clamp, 0) if is(b"none") => {
                self.open |= NO_LEAST;
                self.prod = Num::ZERO;
            }
            (Func::Clamp, 2) if is(b"none") => {
                self.open |= NO_MOST;
                self.prod = self.b;
            }
            _ => return None,
        }
        self.open |= HOLD;
        Some(())
    }

    /// 言葉のあとの区切りが合っているか。丸め方のあとの `,` なら、引数を数えずに次の項へ（`Some(true)`）。
    fn after_word(&mut self, k: Kind) -> Option<bool> {
        if self.open & HOLD == 0 {
            return Some(false);
        }
        self.open &= !HOLD;
        match (self.func, self.args, k) {
            (Func::Round, _, Kind::Comma) => Some(true),
            (Func::Clamp, 0, Kind::Comma) | (Func::Clamp, 2, Kind::RParen | Kind::Eof) => Some(false),
            _ => None,
        }
    }

    /// 項を 1 つ受ける（待っている掛け算・割り算を先に）。
    fn take_term(&mut self, x: Num) -> Option<()> {
        self.prod = match self.mul {
            MUL => times(self.prod, x)?,
            DIV => over(self.prod, x)?,
            _ => x,
        };
        self.mul = NONE;
        Some(())
    }

    /// 積を和に足す。
    fn gather(&mut self) -> Option<()> {
        self.sum = match self.add {
            ADD => plus(self.sum, self.prod)?,
            SUB => plus(self.sum, self.prod.negated())?,
            _ => self.prod,
        };
        Some(())
    }
}

/// 長さでなくなった値から、割合と長さの項の印を落とす。
fn tidied(mut x: Num) -> Num {
    if x.dims[LENGTH] == 0 && !x.paired() {
        x.flags &= !(HAS_LENGTH | HAS_PERCENT);
    }
    x
}

fn plus(a: Num, b: Num) -> Option<Num> {
    if a.dims != b.dims {
        return None;
    }
    let out = Num { v: a.v + b.v, pct: a.pct + b.pct, full: a.full + b.full, flags: a.flags | b.flags, ..a };
    Some(if out.flags & SPLIT != 0 { out.needing_basis() } else { out })
}

fn times(a: Num, b: Num) -> Option<Num> {
    let mut dims = a.dims;
    for (d, e) in dims.iter_mut().zip(b.dims) {
        *d = d.checked_add(e)?;
    }
    let out = Num { v: a.v * b.v, pct: 0.0, full: a.full * b.full, dims, flags: a.flags | b.flags, pad: [0; 2] };
    Some(match (a.paired(), b.paired()) {
        _ if out.flags & SPLIT != 0 => out.needing_basis(),
        (false, false) => tidied(out),
        (true, false) => Num { pct: a.pct * b.v, ..out },
        (false, true) => Num { pct: a.v * b.pct, ..out },
        (true, true) => out.needing_basis(),
    })
}

fn over(a: Num, b: Num) -> Option<Num> {
    let mut dims = a.dims;
    for (d, e) in dims.iter_mut().zip(b.dims) {
        *d = d.checked_sub(e)?;
    }
    let out = Num { v: a.v / b.v, pct: 0.0, full: a.full / b.full, dims, flags: a.flags | b.flags, pad: [0; 2] };
    Some(match (a.paired(), b.paired()) {
        _ if out.flags & SPLIT != 0 => out.needing_basis(),
        (false, false) => tidied(out),
        (true, false) => Num { pct: a.pct / b.v, ..out },
        // 割合どうしの比は基準に依らない（ただの数なので、割合の印も落とす）
        (true, true) if a.pure_percent() && b.pure_percent() => {
            let v = a.pct / b.pct;
            tidied(Num { v, full: v, flags: out.flags & !PAIR, ..out })
        }
        _ => out.needing_basis(),
    })
}

/// 2 つの値をそのまま比べられる軸：どちらも基準に依らなければ `v`、どちらも割合だけなら `pct`。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Value,
    Percent,
}

fn axis_of(a: &Num, b: &Num) -> Option<Axis> {
    if !a.needs_basis() && !b.needs_basis() {
        Some(Axis::Value)
    } else if a.pure_percent() && b.pure_percent() {
        Some(Axis::Percent)
    } else {
        None
    }
}

/// 同じ型の 2 つの値から、同じ型の 1 つを求める。
fn alike(a: Num, b: Num, f: impl Fn(f64, f64) -> f64) -> Option<Num> {
    if a.dims != b.dims {
        return None;
    }
    let full = f(a.full, b.full);
    let out = Num { v: full, pct: 0.0, full, flags: a.flags | b.flags, ..a };
    Some(match axis_of(&a, &b) {
        Some(Axis::Value) => out,
        Some(Axis::Percent) => Num { v: 0.0, pct: f(a.pct, b.pct), ..out },
        None => out.needing_basis(),
    })
}

/// 同じ型の 2 つの値から、数か角度を求める（割合だけ・長さだけ・両方の和のどれかに揃っていなければ読めない。Chrome と同じ）。
fn against(a: Num, b: Num, dims: Dims, f: impl Fn(f64, f64) -> f64) -> Option<Num> {
    let kind = |x: &Num| x.flags & (HAS_PERCENT | HAS_LENGTH);
    if a.dims != b.dims || a.dims == unit_dims(LENGTH) && kind(&a) != kind(&b) {
        return None;
    }
    Some(match axis_of(&a, &b) {
        Some(Axis::Percent) => Num::made(f(a.pct, b.pct), dims, 0),
        Some(Axis::Value) => Num::made(f(a.full, b.full), dims, 0),
        None => Num::made(f(a.full, b.full), dims, SPLIT),
    })
}

/// NaN があれば NaN の、小さい方・大きい方（`math::min`・`max` は NaN でない方を返す）。
fn least_of(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { math::min(a, b) }
}

fn most_of(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { math::max(a, b) }
}

/// 2 進の指数（0・NaN・∞ は使わない。非正規数は小さい側に数える）。
fn exponent_of(x: f64) -> u32 {
    (x.to_bits() >> 52 & 0x7FF) as u32
}

/// 正確な余り（符号は `a`）。`a` は有限、`b` は 0 でも NaN でもない。商が大きすぎれば 0。
fn remainder_of(a: f64, b: f64) -> f64 {
    if b.is_infinite() {
        a
    } else if exponent_of(a).saturating_sub(exponent_of(b)) > QUOTIENT_BITS {
        0.0
    } else {
        a % b
    }
}

/// 余りを求める手間（商の桁ごとの回し）。
fn remainder_steps(a: f64, b: f64) -> u64 {
    u64::from(exponent_of(a).saturating_sub(exponent_of(b)).min(QUOTIENT_BITS))
}

fn rem_of(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() || a.is_infinite() || b == 0.0 { f64::NAN } else { remainder_of(a, b) }
}

fn mod_of(a: f64, b: f64) -> f64 {
    let r = rem_of(a, b);
    if b.is_infinite() {
        // 符号（0 の符号も）が違えば決まらない（CSS Values 4 §10.4.1）
        return if a.is_sign_negative() != b.is_sign_negative() { f64::NAN } else { r };
    }
    if r == 0.0 {
        // 0 の符号は b に合わせる
        if b.is_sign_negative() { -0.0 } else { 0.0 }
    } else if r.is_sign_negative() != b.is_sign_negative() {
        r + b
    } else {
        r
    }
}

fn round_to(a: f64, step: f64, way: u8) -> f64 {
    let b = step.abs();
    if a.is_nan() || b.is_nan() || b == 0.0 || (a.is_infinite() && b.is_infinite()) {
        return f64::NAN;
    }
    if a.is_infinite() {
        return a;
    }
    let zero = if a.is_sign_negative() { -0.0 } else { 0.0 };
    if b.is_infinite() {
        return match way {
            UP if a > 0.0 => f64::INFINITY,
            DOWN if a < 0.0 => f64::NEG_INFINITY,
            _ => zero,
        };
    }
    let r = remainder_of(a, b);
    if r == 0.0 {
        return a;
    }
    let up = |m: f64| a - m + b;
    // 正の余り
    let m = if r < 0.0 { r + b } else { r };
    let v = match way {
        UP => up(m),
        DOWN => a - m,
        TO_ZERO => a - r,
        _ if m < b / 2.0 => a - m,
        _ => up(m),
    };
    if v == 0.0 { zero } else { v }
}

/// 角度（度。単位のない数はラジアンから直して渡す）の三角関数。1 回りに直してから求め、90 度の倍数はちょうどの値にする（0 は
/// いつも +0。大きな数も Chrome と同じ角度になる）。
fn trig_of(func: Func, deg: f64) -> f64 {
    if !deg.is_finite() {
        return f64::NAN;
    }
    let turn = remainder_of(deg, 360.0);
    let quarter = turn / 90.0;
    if quarter == quarter.trunc() {
        let q = quarter as i32;
        let sin = match q {
            1 | -3 => 1.0,
            -1 | 3 => -1.0,
            _ => 0.0,
        };
        let cos = match q {
            0 => 1.0,
            2 | -2 => -1.0,
            _ => 0.0,
        };
        return match func {
            Func::Sin => sin,
            Func::Cos => cos,
            _ if cos == 0.0 => sin * f64::INFINITY,
            _ => 0.0,
        };
    }
    let rad = turn * math::DEG_TO_RAD;
    match func {
        Func::Sin => math::sin(rad),
        Func::Cos => math::cos(rad),
        _ => math::tan(rad),
    }
}

fn power_of(a: f64, b: f64) -> f64 {
    // libm の pow(1, NaN)・pow(1, ±∞)・pow(NaN, 0) は 1 だが、CSS では決まらない（Chrome は 0）
    if a.is_nan() || b.is_nan() || a.abs() == 1.0 && b.is_infinite() { f64::NAN } else { math::pow(a, b) }
}

fn logarithm(a: f64, base: Option<f64>) -> f64 {
    match base {
        None => math::ln(a),
        // 底が 1 なら決まらず、1 の対数は底が何でも +0（Chrome 159 で測った。比で求めると ±∞・−0・NaN になる）
        Some(1.0) => f64::NAN,
        Some(_) if a == 1.0 => 0.0,
        Some(2.0) => math::log2(a),
        Some(10.0) => math::log10(a),
        Some(b) => math::ln(a) / math::ln(b),
    }
}

fn progress_of(v: f64, from: f64, to: f64) -> f64 {
    let t = (v - from) / (to - from);
    // 0 と 1 で切る（−0 と NaN はそのまま）
    if t < 0.0 {
        return 0.0;
    }
    if t > 1.0 { 1.0 } else { t }
}

/// 引数を受けて、終われば関数の値を返す（`last` は閉じのかっこか終わりに当たったか）。
enum Step {
    More,
    Done(Num),
    Bad,
}

impl Frame {
    /// いまの引数を終える。`last` なら関数を閉じる。
    fn end_argument(&mut self, last: bool, budget: &Budget<'_>) -> Result<Step, Error> {
        if self.gather().is_none() {
            return Ok(Step::Bad);
        }
        budget.spend(self.argument_work())?;
        let x = self.sum;
        (self.add, self.mul) = (NONE, NONE);
        Ok(self.take_argument(x, last).unwrap_or(Step::Bad))
    }

    fn take_argument(&mut self, x: Num, last: bool) -> Option<Step> {
        use Func::*;
        let n = self.args;
        self.args = n.saturating_add(1);
        let number = |x: &Num| (x.dims == NUMBER).then_some(x.full);
        let plain = |v: f64, x: &Num| Num::made(v, NUMBER, if x.needs_basis() { SPLIT } else { 0 });
        let done = |v: Option<Num>| v.map(Step::Done);
        match self.func {
            Calc if last => Some(Step::Done(x)),
            Min | Max | Hypot => {
                let op = self.func;
                self.a = if n == 0 {
                    x
                } else {
                    alike(self.a, x, |a, b| match op {
                        Min => least_of(a, b),
                        Max => most_of(a, b),
                        _ => pythagoras(a, b),
                    })?
                };
                if !last {
                    return Some(Step::More);
                }
                // 引数が 1 つの hypot() は絶対値
                done(if op == Hypot { alike(self.a, self.a, |a, _| a.abs()) } else { Some(self.a) })
            }
            Sin | Cos | Tan if last && n == 0 => {
                let deg = if x.dims == unit_dims(ANGLE) { x.full } else { number(&x)? * math::RAD_TO_DEG };
                done(Some(plain(trig_of(self.func, deg), &x)))
            }
            Asin | Acos | Atan if last && n == 0 => {
                let v = number(&x)?;
                let rad = match self.func {
                    Asin => math::asin(v),
                    Acos => math::acos(v),
                    _ => math::atan(v),
                };
                done(Some(Num { dims: unit_dims(ANGLE), ..plain(rad * math::RAD_TO_DEG, &x) }))
            }
            Sqrt if last && n == 0 => done(Some(plain(number(&x)?.sqrt(), &x))),
            Exp if last && n == 0 => done(Some(plain(math::exp(number(&x)?), &x))),
            Abs if last && n == 0 => done(alike(x, x, |a, _| a.abs())),
            Sign if last && n == 0 => {
                let sign = |v: f64| {
                    if v > 0.0 {
                        1.0
                    } else if v < 0.0 {
                        -1.0
                    } else {
                        v
                    }
                };
                // 割合だけの値の符号は基準に依らない
                Some(Step::Done(if x.pure_percent() {
                    Num::made(sign(x.pct), NUMBER, 0)
                } else {
                    plain(sign(x.full), &x)
                }))
            }
            Log if n == 0 => {
                number(&x)?;
                self.a = x;
                if last { done(Some(plain(logarithm(x.full, None), &x))) } else { Some(Step::More) }
            }
            Log if last && n == 1 => {
                let (a, b) = (number(&self.a)?, number(&x)?);
                let either = if x.needs_basis() { x } else { self.a };
                done(Some(plain(logarithm(a, Some(b)), &either)))
            }
            Pow | Mod | Rem | Atan2 | Clamp | Progress | Round if n == 0 && !last => {
                self.a = x;
                Some(Step::More)
            }
            Round if n == 0 => {
                // 刻みを省けるのは数だけ（1）
                number(&x)?;
                let way = self.way;
                done(alike(x, Num::made(1.0, NUMBER, 0), |a, b| round_to(a, b, way)))
            }
            Pow if last && n == 1 => {
                let (a, b) = (number(&self.a)?, number(&x)?);
                let either = if x.needs_basis() { x } else { self.a };
                done(Some(plain(power_of(a, b), &either)))
            }
            Mod if last && n == 1 => done(alike(self.a, x, mod_of)),
            Rem if last && n == 1 => done(alike(self.a, x, rem_of)),
            Round if last && n == 1 => {
                let way = self.way;
                done(alike(self.a, x, |a, b| round_to(a, b, way)))
            }
            Atan2 if last && n == 1 => {
                done(against(self.a, x, unit_dims(ANGLE), |a, b| math::atan2(a, b) * math::RAD_TO_DEG))
            }
            Clamp | Progress if n == 1 && !last => {
                self.b = x;
                Some(Step::More)
            }
            Clamp if last && n == 2 => {
                // max(下, min(値, 上))
                let v = if self.open & NO_MOST != 0 { self.b } else { alike(self.b, x, least_of)? };
                done(if self.open & NO_LEAST != 0 { Some(v) } else { alike(self.a, v, most_of) })
            }
            Progress if last && n == 2 => {
                let (v, from) = (self.a, self.b);
                let flat = against(v, from, NUMBER, |_, _| 0.0)?;
                let end = against(from, x, NUMBER, |_, _| 0.0)?;
                // 割合だけなら割合のまま（3 つとも同じ種類）
                let pure = v.pure_percent() && from.pure_percent() && x.pure_percent();
                let at = |x: &Num| if pure { x.pct } else { x.full };
                let out = progress_of(at(&v), at(&from), at(&x));
                Some(Step::Done(Num::made(out, NUMBER, flat.flags | end.flags)))
            }
            _ => None,
        }
    }

    /// いまの関数を閉じるときの手間（字句の払いとは別）。
    fn argument_work(&self) -> u64 {
        use Func::*;
        match self.func {
            Calc | Min | Max | Clamp | Abs | Sign | Progress | Sqrt | Hypot => cost::OP_STEP,
            Sin | Cos | Tan => cost::POW
                .saturating_add(remainder_steps(self.sum.full, if self.sum.dims == NUMBER { 1.0 } else { 360.0 })),
            Asin | Acos | Atan | Atan2 | Exp | Pow => cost::POW,
            Log => cost::POW.saturating_mul(if self.args > 0 { 2 } else { 1 }),
            // 余りの桁の回し（引数は閉じる前の積と、終わった引数）
            Mod | Rem | Round => {
                let one = |a: &Num, b: &Num| {
                    let (full, pct) = (remainder_steps(a.full, b.full), remainder_steps(a.pct, b.pct));
                    full.saturating_add(if a.paired() && b.paired() { pct } else { 0 })
                };
                cost::OP_STEP.saturating_add(match self.args {
                    0 => one(&self.sum, &Num::made(1.0, NUMBER, 0)),
                    _ => one(&self.a, &self.sum),
                })
            }
        }
    }
}

/// 2 乗の和の平方根（大きい方でそろえる。NaN があれば NaN、∞ があれば ∞）。
fn pythagoras(a: f64, b: f64) -> f64 {
    let (a, b) = (a.abs(), b.abs());
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    if hi == 0.0 || !hi.is_finite() || !lo.is_finite() {
        return hi + lo;
    }
    let r = lo / hi;
    hi * (1.0 + r * r).sqrt()
}

/// 数の言葉。
fn math_constant(s: &[u8], t: &Token) -> Option<f64> {
    const WORDS: &[(&[u8], f64)] = &[
        (b"e", std::f64::consts::E),
        (b"pi", std::f64::consts::PI),
        (b"infinity", f64::INFINITY),
        (b"-infinity", f64::NEG_INFINITY),
        (b"nan", f64::NAN),
    ];
    WORDS.iter().find(|(w, _)| ident_is(s, t.inner, t.escaped, w)).map(|&(_, v)| v)
}

impl Values<'_, '_> {
    /// 次が数学の関数なら、閉じのかっこか値の終わりまで計算して読む。関数でなければ [`Read::Other`]（何も読まない）、書き方か型が
    /// 合わなければ [`Read::Bad`]（位置は決まらないので、呼び手は値ごと捨てる）。
    pub(crate) fn math(&mut self, scene: &Scene<'_>) -> Result<Read, Error> {
        let t = self.peek()?;
        let Some(first) = func_of(self.s, &t) else { return Ok(Read::Other) };
        self.next()?;
        let x = self.math_body(first, scene, false)?;
        // 長さでない値に割合が残っていれば、組では書けない
        Ok(x.map_or(Read::Bad, |x| {
            Read::Value(if x.paired() && x.dims != unit_dims(LENGTH) { x.needing_basis() } else { x })
        }))
    }

    /// `calc-size()` の 2 つ目の引数を、関数の閉じのかっこまで読む。式のあとの字句は、閉じのかっこまで見ない（Chrome と同じ）。
    pub(super) fn size_sum(&mut self, scene: &Scene<'_>) -> Result<Option<Num>, Error> {
        self.math_body(Func::Calc, scene, true)
    }

    /// `first` は読んだ `(`・`,` の前の関数。`loose` なら、いちばん外の段の式は知らない字句で終わり、閉じのかっこまで飛ばす。
    fn math_body(&mut self, first: Func, scene: &Scene<'_>, loose: bool) -> Result<Option<Num>, Error> {
        let budget = self.budget;
        let mut stack: MVec<'_, Frame> = MVec::new(budget);
        let mut top = Frame::new(first);
        // 次に来るのは項か（そうでなければ演算子か区切り）
        let mut want = true;
        loop {
            budget.spend(cost::OP_STEP)?;
            let mut space = false;
            let mut t = self.lex.next()?;
            while t.kind == Kind::Whitespace {
                space = true;
                t = self.lex.next()?;
            }
            if want {
                want = false;
                let x = match t.kind {
                    Kind::Number | Kind::Percentage | Kind::Dimension => self.math_leaf(&t, scene),
                    Kind::Ident if top.take_word(self.s, &t).is_some() => continue,
                    Kind::Ident => match scene.size {
                        Some(px) if ident_is(self.s, t.inner, t.escaped, b"size") => {
                            Some(Num::made(px, unit_dims(LENGTH), HAS_LENGTH))
                        }
                        _ => math_constant(self.s, &t).map(|v| Num::made(v, NUMBER, 0)),
                    },
                    Kind::LParen | Kind::Function => {
                        let f = if t.kind == Kind::LParen { Some(Func::Calc) } else { func_of(self.s, &t) };
                        // 積み上げといまの段と新しい段で MATH_DEPTH 段まで
                        let Some(f) = f.filter(|_| stack.len().saturating_add(2) <= MATH_DEPTH) else {
                            return Ok(None);
                        };
                        stack.push(top)?;
                        top = Frame::new(f);
                        want = true;
                        continue;
                    }
                    _ => None,
                };
                if x.and_then(|x| top.take_term(x)).is_none() {
                    return Ok(None);
                }
                continue;
            }
            match top.after_word(t.kind) {
                Some(false) => {}
                Some(true) => {
                    want = true;
                    continue;
                }
                None => return Ok(None),
            }
            let operator = matches!(t.kind, Kind::RParen | Kind::Eof) || b"*/+-".iter().any(|&c| t.is_delim(c));
            if loose && stack.is_empty() && !operator {
                self.skip_rest(t)?;
                return Ok(match top.end_argument(true, budget)? {
                    Step::Done(x) => Some(x),
                    _ => None,
                });
            }
            match t.kind {
                Kind::Delim if t.is_delim(b'*') || t.is_delim(b'/') => {
                    top.mul = if t.is_delim(b'*') { MUL } else { DIV };
                    want = true;
                }
                Kind::Delim if t.is_delim(b'+') || t.is_delim(b'-') => {
                    // 前と後ろに空白が要る（注釈は空白でない）
                    if !space || self.lex.next()?.kind != Kind::Whitespace || top.gather().is_none() {
                        return Ok(None);
                    }
                    top.add = if t.is_delim(b'+') { ADD } else { SUB };
                    want = true;
                }
                Kind::Comma | Kind::RParen | Kind::Eof => loop {
                    match top.end_argument(t.kind != Kind::Comma, budget)? {
                        Step::Bad => return Ok(None),
                        Step::More => {
                            want = true;
                            break;
                        }
                        Step::Done(x) => {
                            let Some(f) = stack.pop() else { return Ok(Some(x)) };
                            top = f;
                            if top.take_term(x).is_none() {
                                return Ok(None);
                            }
                            // 値の終わりは、開いているかっこをすべて閉じる
                            if t.kind != Kind::Eof {
                                break;
                            }
                        }
                    }
                },
                _ => return Ok(None),
            }
        }
    }

    /// 読んだ字句 `t` から、開いているかっこの閉じまで飛ばす。
    fn skip_rest(&mut self, mut t: Token) -> Result<(), Error> {
        let mut nest = Nest::new(self.budget);
        while t.kind != Kind::Eof && !(t.kind == Kind::RParen && nest.top()) {
            nest.feed(&t)?;
            t = self.lex.next()?;
        }
        Ok(())
    }

    /// 数・割合・単位のある数（有限でない数は ±∞ として読む）。
    fn math_leaf(&self, t: &Token, scene: &Scene<'_>) -> Option<Num> {
        // 字句は有限でない数の値を持たないので、符号だけを見る
        let v = if t.finite {
            t.value
        } else if t.span.of(self.s).first() == Some(&b'-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
        match t.kind {
            Kind::Number => return Some(Num::made(v, NUMBER, 0)),
            Kind::Percentage => {
                let basis = match scene.percents {
                    Percents::No => return None,
                    Percents::Own => Some(100.0),
                    Percents::Of(basis) => basis,
                };
                let full = basis.map_or(f64::NAN, |b| v * b / 100.0);
                return Some(Num { pct: v, full, ..Num::made(0.0, unit_dims(LENGTH), HAS_PERCENT | PAIR) });
            }
            _ => {}
        }
        // 絶対の単位（比は Chrome と同じ順で求める。`round()` のちょうど半分の所が 1 刻み違う）
        const PX: f64 = 96.0 / 2.54;
        let absolute = match self.unit(t) {
            None => None,
            Some(Unit::Px) => Some(1.0),
            Some(Unit::In) => Some(96.0),
            Some(Unit::Cm) => Some(PX),
            Some(Unit::Mm) => Some(PX / 10.0),
            Some(Unit::Q) => Some(PX / 40.0),
            Some(Unit::Pt) => Some(96.0 / 72.0),
            Some(Unit::Pc) => Some(16.0),
            Some(_) => None,
        };
        if let Some(k) = absolute {
            return Some(Num::made(v * k, unit_dims(LENGTH), HAS_LENGTH));
        }
        if let Some(u) = self.unit(t) {
            return (scene.px)(v, u).map(|v| Num::made(v, unit_dims(LENGTH), HAS_LENGTH));
        }
        const UNITS: &[(&[u8], usize, f64)] = &[
            (b"deg", ANGLE, 1.0),
            (b"rad", ANGLE, math::RAD_TO_DEG),
            (b"grad", ANGLE, 0.9),
            (b"turn", ANGLE, 360.0),
            (b"s", TIME, 1.0),
            (b"ms", TIME, 0.001),
            (b"hz", FREQUENCY, 1.0),
            (b"khz", FREQUENCY, 1000.0),
            (b"dppx", RESOLUTION, 1.0),
            (b"x", RESOLUTION, 1.0),
            (b"dpi", RESOLUTION, 1.0 / 96.0),
            (b"dpcm", RESOLUTION, 2.54 / 96.0),
        ];
        let &(_, k, by) = UNITS.iter().find(|(w, ..)| ident_is(self.s, t.inner, t.escaped, w))?;
        Some(Num::made(v * by, unit_dims(k), 0))
    }
}

/// [`Values::math`] の答え。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Read {
    /// 数学の関数ではない（何も読んでいない）
    Other,
    Value(Num),
    Bad,
}

#[cfg(test)]
mod tests;
