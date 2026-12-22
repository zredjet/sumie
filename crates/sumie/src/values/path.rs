//! パスのデータ（`d`。SVG 2 §9.3.9 の文法）と `points`（§10.6・§10.7）を読む（FR-SH-01・FR-SH-02・ADR-90）。
//!
//! - バイト列のまま走査し、読むバイトを塊ずつ払う（`ScanMeter`）。どの枝も 1 バイト以上進むか終わる
//! - 空白は SVG 2 の wsp（空白・タブ・CR・LF・FF）。引数の間は「空白か、空白に囲まれた `,` 1 つ」で、省いてもよい（数の
//!   符号・`.` で区切れる）。命令の字のすぐあとの `,` は誤り。最後の引数のあとの `,` は受ける（resvg・Chrome と同じ）
//! - 数：`符号? (数字+ ("." 数字+)? | "." 数字+) (("e" | "E") 符号? 数字+)?`。整数の部分のすぐあとの `.` には数字が要り、
//!   指数の字のあとにも数字が要る：`10.`・`90e` は壊れた数で、その数を含む命令ごと描かない（Chrome と同じ。ADR-90・
//!   単位 4 の 3 回目のレビュー）。小数の部分のあとの `.` は次の数の始め（`10.5.5` は 10.5 と .5）。値は CSS の字句と同じ
//!   口（`css::lex::number_value`）で正しく丸めて読み、有限でなければ誤り
//! - 弧の旗は 1 字（`0` か `1`）。`1190` は旗 1・1 と 90
//! - 誤り：そこを含む命令の前まで（引数の足りない命令は、最後の正しい区間まで）を描く（SVG 2 §9.5.4）。初めの命令が `M`・
//!   `m` でなければ何も描かない。`Z` のあとの数は誤り
//! - `Z` のあとに `M` 以外の命令が来れば、部分パスの始めの点から新しい部分パスを始める（書き手は暗黙の移動 MOVE_IMPLICIT を
//!   足す。marker の頂点にしない）
//! - `points`：数の組の並び。途中に誤りがあれば何も描かない（Chrome と同じ。ADR-90）。数が奇数なら最後を捨てる
//!   （SVG 2 §10.6。resvg・Chrome と同じ）。終わりの `,` は受ける（resvg・Chrome と同じ。ADR-92 (3)）
//!
//! 置き場に書く量は入力の 1 バイトあたり [`cost::PATH_GEOMETRY_BYTES`] バイト以下（`estimate_build` が使う。最も多いのは
//! `zh1` の繰り返し：3 バイトで閉じ・始まり・線の 35 バイト）。

use crate::budget::Budget;
use crate::css::lex::{NumScan, number_value};
use crate::error::Error;
use crate::geom::{PathWriter, Point};
use crate::mem::MVec;
use crate::xml::lex::ScanMeter;

/// パスのデータを読んだ結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Parsed {
    /// 終わりまで読めた（空を含む）
    Complete,
    /// この位置（値の中のバイト）で誤り（そこまでを描く）
    Error(usize),
}

/// Chrome の f32 の積み方で読み直す数の字句の長さの上限（[`Scanner::read_number`]）。
const N32_BYTES: usize = 256;

/// 走査（読むバイトを塊ずつ払う）。filter のプリミティブの数の属性（`values::svgnum`）も使う。
pub(crate) struct Scanner<'s, 'b> {
    s: &'s [u8],
    i: usize,
    meter: ScanMeter,
    budget: &'b Budget<'b>,
}

/// SVG 2 の wsp。
pub(crate) fn is_wsp(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

impl<'s, 'b> Scanner<'s, 'b> {
    pub(crate) fn new(s: &'s [u8], budget: &'b Budget<'b>) -> Scanner<'s, 'b> {
        Scanner { s, i: 0, meter: ScanMeter::new(0, s.len()), budget }
    }

    /// 今の位置。
    pub(crate) fn pos(&self) -> usize {
        self.i
    }

    /// 今の位置を `j` にする（`j` までのバイトは読んで払ったもの）。
    pub(crate) fn set_pos(&mut self, j: usize) {
        self.i = j;
    }

    /// 終わりか。
    pub(crate) fn at_end(&mut self) -> Result<bool, Error> {
        Ok(self.at(self.i)?.is_none())
    }

    pub(crate) fn at(&mut self, j: usize) -> Result<Option<u8>, Error> {
        self.meter.pay(self.budget, j)?;
        Ok(self.s.get(j).copied())
    }

    pub(crate) fn digit_at(&mut self, j: usize) -> Result<Option<u8>, Error> {
        Ok(self.at(j)?.filter(u8::is_ascii_digit))
    }

    pub(crate) fn skip_wsp(&mut self) -> Result<(), Error> {
        while self.at(self.i)?.is_some_and(is_wsp) {
            self.i = self.i.saturating_add(1);
        }
        Ok(())
    }

    /// 引数の間の区切り（`wsp* ","? wsp*`）を飛ばす。`,` を飛ばしたら真。
    pub(crate) fn skip_comma_wsp(&mut self) -> Result<bool, Error> {
        self.skip_wsp()?;
        let comma = self.at(self.i)? == Some(b',');
        if comma {
            self.i = self.i.saturating_add(1);
            self.skip_wsp()?;
        }
        Ok(comma)
    }

    /// 数が始まるか（符号・数字・`.` と数字）。
    fn starts_number(&mut self) -> Result<bool, Error> {
        let mut j = self.i;
        if matches!(self.at(j)?, Some(b'+' | b'-')) {
            j = j.saturating_add(1);
        }
        Ok(match self.at(j)? {
            Some(b) if b.is_ascii_digit() => true,
            Some(b'.') => self.digit_at(j.saturating_add(1))?.is_some(),
            _ => false,
        })
    }

    /// 数を読む（数でないか有限でなければ None で、進まない）。
    pub(crate) fn number(&mut self) -> Result<Option<f64>, Error> {
        let i0 = self.i;
        let mut j = i0;
        let mut d = NumScan::default();
        let neg = self.at(j)? == Some(b'-');
        if matches!(self.at(j)?, Some(b'+' | b'-')) {
            j = j.saturating_add(1);
        }
        let mut any = false;
        while let Some(b) = self.digit_at(j)? {
            d.digit(b, j, false);
            j = j.saturating_add(1);
            any = true;
        }
        // 整数の部分のすぐあとの `.` に数字がなければ壊れた数（`10.`。Chrome と同じ）
        if any && self.at(j)? == Some(b'.') && self.digit_at(j.saturating_add(1))?.is_none() {
            return Ok(None);
        }
        if self.at(j)? == Some(b'.') && self.digit_at(j.saturating_add(1))?.is_some() {
            j = j.saturating_add(1);
            while let Some(b) = self.digit_at(j)? {
                d.digit(b, j, true);
                j = j.saturating_add(1);
            }
            any = true;
        }
        if !any {
            return Ok(None);
        }
        // 指数の字は、後ろにバイトがあり、それが小文字の m・x（em・ex の単位）でないときだけ指数として読む（ほかは e の前で数を
        // 終え、e は次の字句：Chrome と同じ。単位 1 の 8 回目のレビュー）
        let exp_follows = matches!(self.at(j.saturating_add(1))?, Some(c) if c != b'm' && c != b'x');
        if matches!(self.at(j)?, Some(b'e' | b'E')) && exp_follows {
            let k = j.saturating_add(1);
            let sign = self.at(k)?;
            let digits = if matches!(sign, Some(b'+' | b'-')) { k.saturating_add(1) } else { k };
            // 指数の字のあとに数字がなければ壊れた数（`90e`。Chrome と同じ）
            if self.digit_at(digits)?.is_none() {
                return Ok(None);
            }
            d.exp_neg = sign == Some(b'-');
            j = digits;
            while let Some(b) = self.digit_at(j)? {
                d.exp_digit(b);
                j = j.saturating_add(1);
            }
        }
        let v = number_value(self.s, i0, j, &d, neg, self.budget)?;
        if !v.is_finite() {
            return Ok(None);
        }
        self.i = j;
        Ok(Some(v))
    }

    /// [`Scanner::number`]。`f32` なら、読んだ字句を Chrome の f32 の積み方で値にする（`values::svgnum::chrome_f32`。[`N32_BYTES`] を
    /// 超える字句は最も近い f32。有限でなければ読めない数）。
    fn read_number(&mut self, f32: bool) -> Result<Option<f64>, Error> {
        let i0 = self.i;
        let Some(v) = self.number()? else { return Ok(None) };
        if !f32 {
            return Ok(Some(v));
        }
        let i1 = self.i;
        let n = i1.saturating_sub(i0);
        // 長い字句は最も近い f32（払わずに長く回らない）
        if n > N32_BYTES {
            let v = v as f32;
            return Ok(v.is_finite().then_some(f64::from(v)));
        }
        self.budget.spend(crate::cost::reread32(n as u64))?;
        let v = crate::values::svgnum::chrome_f32(self, i0, i1)?;
        Ok(v.is_finite().then_some(f64::from(v)))
    }

    /// 弧の旗（1 字の `0`・`1`）。
    fn flag(&mut self) -> Result<Option<bool>, Error> {
        let f = match self.at(self.i)? {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return Ok(None),
        };
        self.i = self.i.saturating_add(1);
        Ok(Some(f))
    }
}

/// ASCII の英字の大文字（ほかはそのまま）。
trait Upper {
    fn upper(self) -> u8;
}

impl Upper for u8 {
    fn upper(self) -> u8 {
        if self.is_ascii_lowercase() { self ^ 0x20 } else { self }
    }
}

/// 命令の引数の数（数と旗）。
fn args_of(cmd: u8) -> usize {
    match cmd.upper() {
        b'M' | b'L' | b'T' => 2,
        b'H' | b'V' => 1,
        b'C' => 6,
        b'S' | b'Q' => 4,
        b'A' => 7,
        _ => 0,
    }
}

/// 命令の字か。
fn is_command(b: u8) -> bool {
    matches!(b.upper(), b'M' | b'L' | b'H' | b'V' | b'C' | b'S' | b'Q' | b'T' | b'A' | b'Z')
}

/// パスのデータ `s` を読んで `w` に書く（[`Parsed`] を返す。誤りの前までは書く）。
pub(crate) fn path_data(s: &[u8], w: &mut PathWriter<'_, '_>, budget: &Budget<'_>) -> Result<Parsed, Error> {
    path_data_as(s, w, false, budget)
}

/// [`path_data`]。`f32` なら数を Chrome の f32 の積み方で読み（[`Scanner::read_number`]）、相対の点と映しの点を足すたびに f32 に
/// 丸める（Chrome のパスの点の値。照明の中身の箱の縁を画素まで合わせる。M4 の単位 E2d。ADR-215 (3)(イ)）。
pub(crate) fn path_data_as(
    s: &[u8],
    w: &mut PathWriter<'_, '_>,
    f32: bool,
    budget: &Budget<'_>,
) -> Result<Parsed, Error> {
    let budget = budget_ref(budget);
    let mut sc = Scanner::new(s, budget);
    sc.skip_wsp()?;
    match sc.at(sc.i)? {
        None => return Ok(Parsed::Complete),
        Some(b'M' | b'm') => {}
        Some(_) => return Ok(Parsed::Error(sc.i)),
    }
    // 前の命令（暗黙の繰り返しと、S・T の制御点の映し）
    let mut prev: u8 = 0;
    // 前の区間の制御点（S の映しには 3 次の 2 つ目、T の映しには 2 次の制御点）
    let mut last_ctrl = Point::new(0.0, 0.0);
    // Z のあと、M でない命令は部分パスの始めの点から始める
    let mut after_close = false;
    loop {
        sc.skip_wsp()?;
        // 命令の始まり（足した点が有限でなければ、ここを誤りにする）
        let at = sc.i;
        let Some(c) = sc.at(sc.i)? else { return Ok(Parsed::Complete) };
        let cmd = if is_command(c) {
            sc.i = sc.i.saturating_add(1);
            sc.skip_wsp()?;
            c
        } else if prev != 0 && !matches!(prev, b'Z' | b'z') && sc.starts_number()? {
            // 同じ命令の繰り返し（M のあとは L）
            match prev {
                b'M' => b'L',
                b'm' => b'l',
                p => p,
            }
        } else {
            return Ok(Parsed::Error(sc.i));
        };
        let n = args_of(cmd);
        let mut a = [0.0f64; 7];
        for k in 0..n {
            if k > 0 {
                sc.skip_comma_wsp()?;
            }
            let v = if cmd.upper() == b'A' && (k == 3 || k == 4) {
                sc.flag()?.map(|f| if f { 1.0 } else { 0.0 })
            } else {
                sc.read_number(f32)?
            };
            let Some(v) = v else { return Ok(Parsed::Error(sc.i)) };
            if let Some(x) = a.get_mut(k) {
                *x = v;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let cur = w.current();
        // 足した値（`f32` なら f32 に丸める：f32 の和と同じ値。あふれれば無限で、下の確かめが誤りにする）
        let put = |v: f64| if f32 { f64::from(v as f32) } else { v };
        let pt = |x: f64, y: f64| if rel { Point::new(put(cur.x + x), put(cur.y + y)) } else { Point::new(x, y) };
        let mirror = |c: Point| {
            let p = reflect(c, cur);
            Point::new(put(p.x), put(p.y))
        };
        let upper = cmd.upper();
        if after_close && !matches!(upper, b'M' | b'Z') {
            w.move_implicit()?;
        }
        after_close = false;
        let [a0, a1, a2, a3, a4, a5, a6] = a;
        // 相対の足し算と映しの点が有限か（一つ一つの数は有限でも、足すとあふれうる。NaN・±∞ を値に入れない。単位 1 の
        // 2 回目のレビュー）
        let fin = |ps: &[Point]| ps.iter().all(|p| p.finite());
        match upper {
            b'M' | b'L' => {
                let p = pt(a0, a1);
                if !fin(&[p]) {
                    return Ok(Parsed::Error(at));
                }
                if upper == b'M' { w.move_to(p)? } else { w.line_to(p)? }
            }
            b'H' | b'V' => {
                let p = if upper == b'H' {
                    Point::new(if rel { put(cur.x + a0) } else { a0 }, cur.y)
                } else {
                    Point::new(cur.x, if rel { put(cur.y + a0) } else { a0 })
                };
                if !fin(&[p]) {
                    return Ok(Parsed::Error(at));
                }
                w.line_to(p)?
            }
            b'C' => {
                let (c1, c2, p) = (pt(a0, a1), pt(a2, a3), pt(a4, a5));
                if !fin(&[c1, c2, p]) {
                    return Ok(Parsed::Error(at));
                }
                w.cubic_to(c1, c2, p)?;
                last_ctrl = c2;
            }
            b'S' => {
                let c1 = if matches!(prev.upper(), b'C' | b'S') { mirror(last_ctrl) } else { cur };
                let (c2, p) = (pt(a0, a1), pt(a2, a3));
                if !fin(&[c1, c2, p]) {
                    return Ok(Parsed::Error(at));
                }
                w.cubic_to(c1, c2, p)?;
                last_ctrl = c2;
            }
            b'Q' => {
                let (c1, p) = (pt(a0, a1), pt(a2, a3));
                if !fin(&[c1, p]) {
                    return Ok(Parsed::Error(at));
                }
                w.quad_to(c1, p)?;
                last_ctrl = c1;
            }
            b'T' => {
                let c1 = if matches!(prev.upper(), b'Q' | b'T') { mirror(last_ctrl) } else { cur };
                let p = pt(a0, a1);
                if !fin(&[c1, p]) {
                    return Ok(Parsed::Error(at));
                }
                w.quad_to(c1, p)?;
                last_ctrl = c1;
            }
            b'A' => {
                let p = pt(a5, a6);
                if !fin(&[p]) {
                    return Ok(Parsed::Error(at));
                }
                let (large, sweep) = (a3 != 0.0, a4 != 0.0);
                if f32 {
                    // 箱だけを持つ弧（[`crate::geom::box32`]）
                    match crate::geom::box32::arc(cur, a0, a1, a2, large, sweep, p) {
                        Some(a) => w.arc(a)?,
                        None => w.line_to(p)?,
                    }
                } else {
                    w.arc_to(a0, a1, a2, large, sweep, p)?
                }
            }
            _ => {
                w.close()?;
                after_close = true;
            }
        }
        prev = cmd;
        // 引数のあとの区切り（最後の引数のあとの `,` も受ける）
        if n > 0 {
            sc.skip_comma_wsp()?;
        }
    }
}

/// `c` を `about` について映した点。
fn reflect(c: Point, about: Point) -> Point {
    Point::new(2.0 * about.x - c.x, 2.0 * about.y - c.y)
}

/// `points` を読んで点の並びを `out` に足す。途中に誤りがあれば偽を返す（呼び手は何も描かない）。数が奇数なら最後を
/// 捨てる。
pub(crate) fn points(s: &[u8], out: &mut MVec<'_, Point>, budget: &Budget<'_>) -> Result<bool, Error> {
    points_as(s, out, false, budget)
}

/// [`points`]。`f32` なら数を Chrome の f32 の積み方で読む（[`path_data_as`]）。
pub(crate) fn points_as(s: &[u8], out: &mut MVec<'_, Point>, f32: bool, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let mut sc = Scanner::new(s, budget);
    sc.skip_wsp()?;
    let mut first = true;
    let mut pending: Option<f64> = None;
    loop {
        if !first {
            sc.skip_comma_wsp()?;
            if sc.at(sc.i)?.is_none() {
                // 終わりの `,` は受ける（resvg・Chrome と同じ。単位の 1 回目のレビュー）
                return Ok(true);
            }
        }
        if sc.at(sc.i)?.is_none() {
            return Ok(true);
        }
        let Some(v) = sc.read_number(f32)? else { return Ok(false) };
        first = false;
        match pending.take() {
            Some(x) => out.push(Point::new(x, v))?,
            None => pending = Some(v),
        }
    }
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
