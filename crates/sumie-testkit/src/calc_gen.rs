//! 数学の関数の式と、その答えを作る生成器（ファズの `calc` と、種を固定した試験。M7 の単位 K）。
//!
//! バイト列を選択の並びに読み替えて `calc(…)` などの式を 1 つ作り、答えをここで短く書いた素朴な評価（再帰と、長さ・角度・時間の指数だけ。
//! 余りは整数で求める）で求める。素朴な評価は誤差の幅も持ち、幅の中で決まらない所（丸めの境・0 で割る形・∞ の先）は型だけを答える。
//!
//! 1em ＝ 10px、割合の基準は 200px（`sumie::fuzzing::calc_value` と同じ決め）。どんなバイト列でも式になる（尽きたら 0）。

use std::fmt::Write as _;

/// 式と答え。
#[derive(Clone, Debug)]
pub struct Made {
    pub text: String,
    pub want: Want,
    /// `%` を書いたか（割合を書けない所では読めない）。
    pub percent: bool,
}

/// 答え：種類（0 長さ・1 数・2 角度）と値と誤差の幅。値が決まらなければ種類だけ。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Want {
    /// 書き方か型が合わない。
    Bad,
    Value(u8, f64, f64),
    Kind(u8),
    /// 素朴な評価では読めるかどうかも決めない。
    Unsure,
}

struct Src<'a> {
    d: &'a [u8],
    i: usize,
}

impl Src<'_> {
    fn below(&mut self, n: usize) -> usize {
        let b = self.d.get(self.i).copied().unwrap_or(0);
        self.i += 1;
        usize::from(b) % n.max(1)
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == n - 1
    }
}

/// 値：長さ・角度・時間の指数、値、誤差の幅（`None` は決まらない）、割合と長さの項があるか（混ざった掛け算のあとは `None`）。
#[derive(Clone, Copy, Debug)]
struct Val {
    dims: [i32; 3],
    v: Option<(f64, f64)>,
    terms: Option<(bool, bool)>,
}

const LENGTH: [i32; 3] = [1, 0, 0];
const ANGLE: [i32; 3] = [0, 1, 0];
const PLAIN: [i32; 3] = [0, 0, 0];
const EPS: f64 = 4.5e-16;

/// 評価の答え。`None` は書き方か型が合わない。
type Got = Option<Val>;

fn plain(dims: [i32; 3], v: Option<(f64, f64)>) -> Val {
    Val { dims, v, terms: Some((false, false)) }
}

/// 小さい 2 進の小数か（整数の 2⁻²⁰ 倍。足し引きと余りがちょうどの値になる）。
fn fixed(x: f64) -> Option<i128> {
    let y = x * 1_048_576.0;
    (x.abs() < 1e9 && y == y.trunc()).then_some(y as i128)
}

/// 計算した値に、元の誤差 `e` と丸めの分を付ける。
fn rounded(v: f64, e: f64) -> Option<(f64, f64)> {
    let exact = e == 0.0 && (fixed(v).is_some() || !v.is_finite());
    let e = if exact { 0.0 } else { e + v.abs() * EPS };
    (e.is_finite()).then_some((v, e))
}

/// 値が決まっている 2 つから。`e` は誤差の幅の式。
fn both(a: Val, b: Val, f: impl Fn((f64, f64), (f64, f64)) -> Option<(f64, f64)>) -> Option<(f64, f64)> {
    f(a.v?, b.v?)
}

/// ±∞・NaN と、0 かどうか・向きの決まらない値の組か。
fn murky(a: (f64, f64), b: (f64, f64)) -> bool {
    let vague = |x: (f64, f64)| x.1 > 0.0 && x.0.abs() <= x.1;
    (!a.0.is_finite() && vague(b)) || (!b.0.is_finite() && vague(a))
}

fn merged(a: Val, b: Val) -> Option<(bool, bool)> {
    let ((p, l), (q, m)) = (a.terms?, b.terms?);
    Some((p || q, l || m))
}

fn add(a: Val, b: Val, minus: bool) -> Got {
    if a.dims != b.dims {
        return None;
    }
    let v = both(a, b, |x, y| {
        let r = if minus { x.0 - y.0 } else { x.0 + y.0 };
        rounded(r, x.1 + y.1)
    });
    Some(Val { dims: a.dims, v, terms: merged(a, b) })
}

fn product(a: Val, b: Val, divide: bool) -> Got {
    let mut dims = a.dims;
    for (d, e) in dims.iter_mut().zip(b.dims) {
        *d += if divide { -e } else { e };
    }
    let v = both(a, b, |x, y| {
        if murky(x, y) {
            return None;
        }
        if !divide {
            let e =
                if x.0.is_finite() && y.0.is_finite() { x.0.abs() * y.1 + y.0.abs() * x.1 + x.1 * y.1 } else { 0.0 };
            return rounded(x.0 * y.0, e);
        }
        // 0 の符号と 0 の近くは決めない
        if y.0.abs() <= y.1 * 4.0 {
            return None;
        }
        let r = x.0 / y.0;
        let e = if r.is_finite() && y.0.is_finite() { (x.1 + r.abs() * y.1) / (y.0.abs() - y.1) } else { 0.0 };
        rounded(r, e)
    });
    // 数を掛けた長さだけは項の種類が残る
    let number = |x: &Val| x.dims == PLAIN && x.terms == Some((false, false));
    let terms = if number(&b) {
        a.terms
    } else if number(&a) && !divide {
        b.terms
    } else {
        None
    };
    Some(Val { dims, v, terms })
}

/// `round`・`mod`・`rem`：整数の余りで。
fn stepped(a: Val, b: Val, way: usize) -> Got {
    if a.dims != b.dims {
        return None;
    }
    let v = both(a, b, |x, y| {
        let (Some(p), Some(q)) = (fixed(x.0), fixed(y.0)) else { return None };
        if x.1 != 0.0 || y.1 != 0.0 || q == 0 {
            return None;
        }
        let r = match way {
            // 近い方（ちょうど半分は上）・上・下・0 の側
            0..=3 => {
                let q = q.abs();
                let down = p.div_euclid(q) * q;
                let left = p - down;
                match way {
                    0 if left * 2 >= q => down + q,
                    1 if left != 0 => down + q,
                    3 if left != 0 && p < 0 => down + q,
                    _ => down,
                }
            }
            // 符号は割る数
            4 => p - Integer::floor_div(p, q) * q,
            _ => p % q,
        };
        rounded(r as f64 / 1_048_576.0, 0.0)
    });
    Some(Val { dims: a.dims, v, terms: merged(a, b) })
}

struct Integer;

impl Integer {
    fn floor_div(p: i128, q: i128) -> i128 {
        let d = p / q;
        if p % q != 0 && (p < 0) != (q < 0) { d - 1 } else { d }
    }
}

fn extreme(a: Val, b: Val, most: bool) -> Got {
    if a.dims != b.dims {
        return None;
    }
    let v = both(a, b, |x, y| {
        if x.0.is_nan() || y.0.is_nan() {
            return Some((f64::NAN, 0.0));
        }
        let first = if most { x.0 >= y.0 } else { x.0 <= y.0 };
        Some((if first { x.0 } else { y.0 }, x.1.max(y.1)))
    });
    Some(Val { dims: a.dims, v, terms: merged(a, b) })
}

/// 数 1 つを数にする関数。
fn smooth(x: Val, f: impl Fn(f64) -> Option<f64>, slope: impl Fn(f64) -> f64) -> Option<(f64, f64)> {
    let (v, e) = x.v?;
    if !v.is_finite() || e > 1e-3 {
        return None;
    }
    let r = f(v)?;
    // 角度の誤差は元の大きさにも比例する
    let e = e * slope(v) * 2.0 + (v.abs() * slope(v) + r.abs() + 1.0) * 1e-14;
    (r.is_finite() && e.is_finite() && e < 1e-3).then_some((r, e))
}

/// 種類が揃った長さか（`atan2()`・`progress()` の決まり）。揃うか決められなければ `Err`。
fn matched(xs: &[Val]) -> Result<bool, ()> {
    if xs.windows(2).any(|w| w[0].dims != w[1].dims) {
        return Ok(false);
    }
    if xs[0].dims != LENGTH {
        return Ok(true);
    }
    let mut kinds = Vec::new();
    for x in xs {
        kinds.push(x.terms.ok_or(())?);
    }
    Ok(kinds.windows(2).all(|w| w[0] == w[1]))
}

struct Gen<'a, 'b> {
    src: &'a mut Src<'b>,
    out: String,
    percent: bool,
    unsure: bool,
    /// いまと、いちばん深い段。
    depth: usize,
    deepest: usize,
    left: usize,
    broken: bool,
}

const STEPS: [&str; 4] = ["nearest", "up", "down", "to-zero"];

impl Gen<'_, '_> {
    fn gap(&mut self) {
        match self.src.below(12) {
            0 => self.out.push(' '),
            1 => self.out.push_str("/*c*/"),
            2 => self.out.push_str("\n\t"),
            _ => {}
        }
    }

    fn open(&mut self, name: &str) {
        for c in name.chars() {
            let c = if self.src.one_in(16) { c.to_ascii_uppercase() } else { c };
            self.out.push(c);
        }
        self.out.push('(');
        self.depth += 1;
        self.deepest = self.deepest.max(self.depth);
        self.gap();
    }

    fn close(&mut self) {
        self.gap();
        self.out.push(')');
        self.depth -= 1;
    }

    fn comma(&mut self) {
        self.gap();
        self.out.push(',');
        self.gap();
    }

    /// 数・単位つきの数・言葉。`dims` の型が多い。
    fn leaf(&mut self, dims: [i32; 3]) -> Got {
        const LENGTHS: [(&str, f64, bool); 7] = [
            ("px", 1.0, true),
            ("em", 10.0, true),
            ("%", 2.0, true),
            ("in", 96.0, true),
            ("pc", 16.0, true),
            ("cm", 96.0 / 2.54, false),
            ("pt", 96.0 / 72.0, false),
        ];
        const ANGLES: [(&str, f64, bool); 4] = [
            ("deg", 1.0, true),
            ("turn", 360.0, true),
            ("grad", 0.9, false),
            ("rad", 180.0 / std::f64::consts::PI, false),
        ];
        const TIMES: [(&str, f64, bool); 2] = [("s", 1.0, true), ("ms", 0.001, false)];
        // 書いた型と違う型も少し
        let dims = if self.src.one_in(120) { [LENGTH, ANGLE, PLAIN, [0, 0, 1]][self.src.below(4)] } else { dims };
        if dims == PLAIN && self.src.one_in(10) {
            // ∞ と NaN は少し（答えがほとんど決まらなくなる）
            let words: &[(&str, f64)] = if self.src.one_in(6) {
                &[("infinity", f64::INFINITY), ("-infinity", f64::NEG_INFINITY), ("nan", f64::NAN)]
            } else {
                &[("pi", std::f64::consts::PI), ("e", std::f64::consts::E)]
            };
            let (word, v) = words[self.src.below(words.len())];
            self.out.push_str(word);
            return Some(plain(PLAIN, Some((v, if v.is_finite() { v * EPS } else { 0.0 }))));
        }
        let n = if self.src.one_in(25) {
            0.0
        } else {
            [1.0, 2.0, 3.0, 5.0, 0.5, 0.25, 10.0, 100.0, 7.5][self.src.below(9)]
        };
        let n = if self.src.one_in(4) { -n } else { n };
        let units: &[(&str, f64, bool)] = match dims {
            LENGTH => &LENGTHS,
            ANGLE => &ANGLES,
            PLAIN => &[("", 1.0, true)],
            _ => &TIMES,
        };
        let (unit, k, exact) = units[self.src.below(units.len())];
        let _ = write!(self.out, "{n}{unit}");
        self.percent |= unit == "%";
        let v = n * k;
        let terms = (unit == "%", dims == LENGTH && unit != "%");
        Some(Val { dims, v: Some((v, if exact { 0.0 } else { v.abs() * EPS })), terms: Some(terms) })
    }

    /// `dims` の型の項（多くは）。
    fn term(&mut self, dims: [i32; 3], deep: usize) -> Got {
        if deep == 0 || self.left == 0 || self.src.below(5) < 2 {
            return self.leaf(dims);
        }
        self.left -= 1;
        let deep = deep - 1;
        // 引数が数で、答えが数か角度の関数
        let numeric = dims == PLAIN;
        match self.src.below(if numeric || dims == ANGLE { 20 } else { 12 }) {
            0..=2 => self.wrap("", dims, deep),
            3 => self.wrap("calc", dims, deep),
            k @ 4..=6 => {
                let n = 1 + self.src.below(3);
                self.open(["min", "max", "hypot"][k - 4]);
                let mut all = self.sum(dims, deep);
                let mut squares = all.map(|x| if k == 6 { squared(x) } else { x });
                for _ in 1..n {
                    self.comma();
                    let x = self.sum(dims, deep);
                    all = pair(all, x).and_then(|(a, b)| extreme(a, b, k == 5));
                    squares = pair(squares, x)
                        .and_then(|(a, b)| add(a, squared(b), false).map(|s| Val { terms: merged(a, b), ..s }));
                }
                self.close();
                if k == 6 { squares.map(rooted) } else { all }
            }
            7 => {
                self.open("clamp");
                let least = if self.word("none") { None } else { Some(self.sum(dims, deep)) };
                self.comma();
                let v = self.sum(dims, deep);
                self.comma();
                let most = if self.word("none") { None } else { Some(self.sum(dims, deep)) };
                self.close();
                let v = most.map_or(v, |m| pair(v, m).and_then(|(a, b)| extreme(a, b, false)));
                least.map_or(v, |l| pair(l, v).and_then(|(a, b)| extreme(a, b, true)))
            }
            8 | 9 => {
                self.open("round");
                let way = self.src.below(5);
                if way < 4 {
                    self.out.push_str(STEPS[way]);
                    self.comma();
                }
                let way = way % 4;
                let a = self.sum(dims, deep);
                let bare = a.is_some_and(|a| a.dims == PLAIN);
                let b = if self.src.one_in(if bare { 4 } else { 100 }) {
                    // 刻みを省けるのは数だけ
                    a.filter(|a| a.dims == PLAIN).map(|_| plain(PLAIN, Some((1.0, 0.0))))
                } else {
                    self.comma();
                    self.sum(dims, deep)
                };
                self.close();
                pair(a, b).and_then(|(a, b)| stepped(a, b, way))
            }
            10 => {
                let way = 4 + self.src.below(2);
                self.open(["mod", "rem"][way - 4]);
                let a = self.sum(dims, deep);
                self.comma();
                let b = self.sum(dims, deep);
                self.close();
                pair(a, b).and_then(|(a, b)| stepped(a, b, way))
            }
            11 => {
                self.open("abs");
                let x = self.sum(dims, deep);
                self.close();
                x.map(|x| Val { v: x.v.map(|(v, e)| (v.abs(), e)), ..x })
            }
            k if numeric => self.number_function(k, deep),
            k => self.angle_function(k, deep),
        }
    }

    fn word(&mut self, w: &str) -> bool {
        let yes = self.src.one_in(4);
        if yes {
            self.out.push_str(w);
        }
        yes
    }

    fn wrap(&mut self, name: &str, dims: [i32; 3], deep: usize) -> Got {
        self.open(name);
        let x = self.sum(dims, deep);
        self.close();
        x
    }

    /// 答えが数の関数。
    fn number_function(&mut self, k: usize, deep: usize) -> Got {
        let kind = [LENGTH, PLAIN, ANGLE][self.src.below(3)];
        match k {
            12 => {
                let x = self.wrap("sign", kind, deep)?;
                let v = x.v.and_then(|(v, e)| {
                    let sign = if v > 0.0 {
                        1.0
                    } else if v < 0.0 {
                        -1.0
                    } else {
                        v
                    };
                    (e == 0.0 || v.abs() > e).then_some((sign, 0.0))
                });
                Some(plain(PLAIN, v))
            }
            13..=15 => {
                let name = ["sin", "cos", "tan"][k - 13];
                let dims = if self.src.one_in(3) { PLAIN } else { ANGLE };
                let x = self.wrap(name, dims, deep)?;
                let by = match x.dims {
                    ANGLE => std::f64::consts::PI / 180.0,
                    PLAIN => 1.0,
                    _ => return None,
                };
                // 角度は 1 回りに直してから
                let turn = move |v: f64| if by == 1.0 { v } else { (v % 360.0) * by };
                let v = smooth(
                    x,
                    |v| match k {
                        13 => Some(turn(v).sin()),
                        14 => Some(turn(v).cos()),
                        _ => (turn(v).cos().abs() > 0.05).then(|| turn(v).tan()),
                    },
                    |_| by * if k == 15 { 400.0 } else { 1.0 },
                );
                Some(plain(PLAIN, v))
            }
            16 => {
                let x = self.wrap("sqrt", PLAIN, deep)?;
                number(x).then(|| plain(PLAIN, smooth(x, |v| (v > 0.01).then(|| v.sqrt()), |_| 5.0)))
            }
            17 => {
                let x = self.wrap("exp", PLAIN, deep)?;
                number(x).then(|| plain(PLAIN, smooth(x, |v| (v.abs() < 10.0).then(|| v.exp()), |v| v.exp())))
            }
            18 => {
                self.open("pow");
                let a = self.sum(PLAIN, deep);
                self.comma();
                let b = self.sum(PLAIN, deep);
                self.close();
                let (a, b) = pair(a, b)?;
                if !number(a) || !number(b) {
                    return None;
                }
                let v = both(a, b, |x, y| {
                    let r = x.0.powf(y.0);
                    let fine = x.1 == 0.0 && y.1 == 0.0 && x.0 > 0.0 && x.0.is_finite() && y.0.is_finite();
                    (fine && r.is_finite() && r > 1e-200).then_some((r, r * 1e-13))
                });
                Some(plain(PLAIN, v))
            }
            _ => {
                self.open("log");
                let a = self.sum(PLAIN, deep);
                let base = self.src.one_in(2).then(|| {
                    self.comma();
                    self.sum(PLAIN, deep)
                });
                self.close();
                let a = a.filter(|a| number(*a))?;
                let log = |x: Val| smooth(x, |v| (v > 0.01).then(|| v.ln()), |v| 1.0 / v);
                let Some(base) = base else { return Some(plain(PLAIN, log(a))) };
                let base = base.filter(|b| number(*b))?;
                let v = both(plain(PLAIN, log(a)), plain(PLAIN, log(base)), |x, y| {
                    let r = x.0 / y.0;
                    (y.0.abs() > 0.1).then_some((r, (x.1 + r.abs() * y.1) * 20.0 + 1e-13))
                });
                Some(plain(PLAIN, v))
            }
        }
    }

    /// 答えが角度の関数と、`progress()`（答えは数）。
    fn angle_function(&mut self, k: usize, deep: usize) -> Got {
        let deg = 180.0 / std::f64::consts::PI;
        match k {
            12..=14 => {
                let x = self.wrap(["asin", "acos", "atan"][k - 12], PLAIN, deep)?;
                let f = |v: f64| match k {
                    12 => (v.abs() < 0.9).then(|| v.asin() * deg),
                    13 => (v.abs() < 0.9).then(|| v.acos() * deg),
                    _ => Some(v.atan() * deg),
                };
                number(x).then(|| plain(ANGLE, smooth(x, f, |_| deg * 3.0)))
            }
            15..=17 => {
                let kind = [LENGTH, PLAIN][self.src.below(2)];
                self.open("atan2");
                let a = self.sum(kind, deep);
                self.comma();
                let b = self.sum(kind, deep);
                self.close();
                let (a, b) = pair(a, b)?;
                if !self.same(&[a, b]) {
                    return None;
                }
                let v = both(a, b, |x, y| {
                    let far = x.0.hypot(y.0);
                    let fine = far.is_finite()
                        && far > 1e-3
                        && (x.1 + y.1) < far * 1e-9
                        && x.0.abs() > x.1 * 2.0
                        && x.0 != 0.0;
                    fine.then(|| (x.0.atan2(y.0) * deg, (x.1 + y.1) / far * deg * 2.0 + 1e-12))
                });
                Some(plain(ANGLE, v))
            }
            _ => {
                let kind = [LENGTH, PLAIN][self.src.below(2)];
                self.open("progress");
                let v = self.sum(kind, deep);
                self.comma();
                let from = self.sum(kind, deep);
                self.comma();
                let to = self.sum(kind, deep);
                self.close();
                let ((v, from), to) = (pair(v, from)?, to?);
                if !self.same(&[v, from, to]) {
                    return None;
                }
                let t = product(add(v, from, true)?, add(to, from, true)?, true)?;
                let v = t.v.and_then(|(t, e)| t.is_finite().then_some((t.clamp(0.0, 1.0), e)));
                Some(plain(PLAIN, v))
            }
        }
    }

    fn same(&mut self, xs: &[Val]) -> bool {
        matched(xs).unwrap_or_else(|()| {
            self.unsure = true;
            true
        })
    }

    /// 積：項と、数の倍・割り算（たまに同じ型どうしの比を掛ける）。
    fn product(&mut self, dims: [i32; 3], deep: usize) -> Got {
        let mut x = self.term(dims, deep);
        for _ in 0..self.src.below(3) {
            self.gap();
            let divide = self.src.one_in(3);
            self.out.push(if divide { '/' } else { '*' });
            self.gap();
            if self.src.one_in(6) {
                // `* a / b`・`/ a * b`
                let other = [LENGTH, ANGLE, [0, 0, 1]][self.src.below(3)];
                let a = self.term(other, deep);
                x = pair(x, a).and_then(|(x, a)| product(x, a, divide));
                self.gap();
                self.out.push(if divide { '*' } else { '/' });
                self.gap();
                let b = self.term(other, deep);
                x = pair(x, b).and_then(|(x, b)| product(x, b, !divide));
            } else {
                let b = self.term(PLAIN, deep);
                x = pair(x, b).and_then(|(x, b)| product(x, b, divide));
            }
        }
        x
    }

    fn sum(&mut self, dims: [i32; 3], deep: usize) -> Got {
        let mut x = self.product(dims, deep);
        for _ in 0..self.src.below(3) {
            let minus = self.src.one_in(2);
            let sign = if minus { '-' } else { '+' };
            // たまに空白を欠く（読めない）
            match self.src.below(200) {
                0 => {
                    let _ = write!(self.out, "{sign} ");
                    self.broken = true;
                }
                1 => {
                    let _ = write!(self.out, " {sign}");
                    self.broken = true;
                }
                _ => {
                    let _ = write!(self.out, " {sign} ");
                }
            }
            let y = self.product(dims, deep);
            x = pair(x, y).and_then(|(x, y)| add(x, y, minus));
        }
        x
    }
}

fn number(x: Val) -> bool {
    x.dims == PLAIN
}

fn pair(a: Got, b: Got) -> Option<(Val, Val)> {
    Some((a?, b?))
}

/// `hypot()` の途中：2 乗（型は元のまま運ぶ）。
fn squared(x: Val) -> Val {
    Val { v: x.v.and_then(|(v, e)| v.is_finite().then(|| (v * v, 2.0 * v.abs() * e + e * e + v * v * EPS))), ..x }
}

fn rooted(x: Val) -> Val {
    let v = x.v.and_then(|(v, e)| {
        let r = v.sqrt();
        if v == 0.0 && e == 0.0 {
            Some((0.0, 0.0))
        } else {
            (v > 1e-6 && e < v * 1e-6).then_some((r, e / r + r * EPS * 4.0))
        }
    });
    Val { v, ..x }
}

/// `data` から式を 1 つ作る。
pub fn made(data: &[u8]) -> Made {
    let mut src = Src { d: data, i: 0 };
    let dims = [LENGTH, LENGTH, PLAIN, ANGLE][src.below(4)];
    let deep = 1 + src.below(6);
    let extra = if src.one_in(24) { 90 + src.below(16) } else { 0 };
    let shut = src.below(8);
    let mut g = Gen {
        src: &mut src,
        out: String::new(),
        percent: false,
        unsure: false,
        depth: 0,
        deepest: 0,
        left: 40,
        broken: false,
    };
    g.open("calc");
    for _ in 0..extra {
        g.open("");
    }
    let x = g.sum(dims, deep);
    for _ in 0..extra {
        g.close();
    }
    g.close();
    let Gen { mut out, percent, unsure, deepest, broken, .. } = g;
    // 閉じのかっこは、値の終わりなら省ける
    if shut == 0 {
        out.truncate(out.trim_end_matches(')').len());
    }
    let want = match x {
        _ if broken || deepest > 100 => Want::Bad,
        _ if unsure => Want::Unsure,
        None => Want::Bad,
        Some(x) => {
            let kind = match x.dims {
                LENGTH => 0,
                PLAIN => 1,
                ANGLE => 2,
                _ => 3,
            };
            match x.v {
                _ if kind == 3 => Want::Bad,
                Some((v, e)) if e < 1e-3 * (1.0 + v.abs()) => settled(kind, v, e),
                _ => Want::Kind(kind),
            }
        }
    };
    Made { text: out, want, percent }
}

/// 計算の外へ出す有限の値（長さは ±2²⁵、NaN と角度の ∞ は 0、数は ±f32 の最大）。
fn settled(kind: u8, v: f64, e: f64) -> Want {
    let most = if kind == 0 { 33_554_432.0 } else { f64::from(f32::MAX) };
    let v = if v.is_nan() || (kind == 2 && v.is_infinite()) { 0.0 } else { v };
    if kind == 2 && v.abs() > 1e15 {
        return Want::Kind(kind);
    }
    Want::Value(kind, v.clamp(-most, most), e)
}

/// 式を計算した答え（`sumie::fuzzing::calc_value`。割合は 200px を基準にした長さ・（px, 割合）の組・書けない、の 3 通り）を、素朴な
/// 評価と比べる。違えばそのわけ。
pub fn compare(m: &Made, calc: impl Fn(&[u8], u8) -> Option<(u8, f64, f64)>) -> Option<&'static str> {
    let at = |percents: u8| calc(m.text.as_bytes(), percents);
    let (based, apart, bare) = (at(3), at(2), at(0));
    let near = |a: f64, b: f64, e: f64| (a - b).abs() <= e * 4.0 + b.abs() * 1e-12;
    if based.is_some_and(|x| !x.1.is_finite()) || apart.is_some_and(|x| !(x.1.is_finite() && x.2.is_finite())) {
        return Some("有限でない答え");
    }
    match (m.want, based) {
        (Want::Bad, Some(_)) => return Some("読めないはずの式を読んだ"),
        (Want::Value(..) | Want::Kind(_), None) => return Some("読めるはずの式を読めない"),
        (Want::Value(k, ..) | Want::Kind(k), Some(x)) if x.0 != k => return Some("型が違う"),
        (Want::Value(_, v, e), Some(x)) if !near(x.1, v, e) => return Some("値が違う"),
        _ => {}
    }
    if based.is_some() != apart.is_some() {
        return Some("基準の有無で、読めるかどうかが違う");
    }
    if bare.is_some() != (based.is_some() && !m.percent) {
        return Some("割合を書けない所の答えが違う");
    }
    // 組の答えは、基準で解けば数の答えと同じ
    if let (Want::Value(0, v, e), Some((0, px, pct))) = (m.want, apart)
        && px.abs() < 1e6
        && pct.abs() < 1e6
        && !near(px + pct * 2.0, v, e + 1e-9)
    {
        return Some("px と割合の組が、基準で数にした値と違う");
    }
    None
}
