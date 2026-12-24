//! 組版の歩数（ADR-34・architecture.md §7.2）。悪い書体で終わらない組版を止めるための数え。
//!
//! 2 つを分ける：
//! - **持ち分**は値に効く（使い切ると、それ以上当てはめずに続けるので字形が変わる）。版に入る定数で、区切りの字の数だけで決まる
//! - **1 歩の手間**は `cost::SHAPE_STEP`。見積もりだけに効き、校正で変えてよい
//!
//! 1 歩は、lookup を 1 つの字形に当てること・文脈の 1 字形の照合・飛ばした 1 字形・2 つ目の値の合った規則の候補 1 つ・状態機械の 1 遷移（O・K）。lookup の
//! 中身を開いてカバレッジを見るのと、候補の 2 つ目の値を次の字形と比べるだけの軽い仕事は、[`LIGHT_PER_STEP`] 個で 1 歩（[`Steps::take_light`]）：中身が
//! 2,479 個ある lookup を持つ書体（BM Kirang Haerang）と、1 字に数千の候補がある書体（DecoType Nastaleeq Urdu）があり、1 個を 1 歩にすると、10 字ほどで
//! 持ち分を使い切る。
//! 区切りの始めの仕事（lookup を集める・可変の条件・副表に入る）も数える（H）。覚えに当たって仕事をしなかったときも、同じだけ
//! 引く（[`Steps::take_remembered`]）：引き方が変わると、前に同じ書体の文があったかどうかで字形が変わる。

use crate::budget::{Budget, chunk_len};
use crate::cost;
use crate::error::Error;

/// 歩数の持ち分：字の数 × これ ＋ [`STEPS_BASE`]（版に入る定数）。手元の書体で多いのは、続け書きの書体：実際の文の
/// 最大は 732 歩（DecoType Nastaleeq Urdu）と 383 歩（Noto Nastaliq Urdu）、同じ字を 200 字つなげた人工の文は 845 歩と 1,048 歩。AAT は 429 歩。
pub(crate) const STEPS_PER_CHAR: u64 = 1024;
pub(crate) const STEPS_BASE: u64 = 1 << 14;
/// 字形の数の頭打ち：字の数 × これ ＋ [`GLYPHS_BASE`]（同じく版に入る）。
pub(crate) const GLYPHS_PER_CHAR: u64 = 32;
pub(crate) const GLYPHS_BASE: u64 = 1 << 10;

/// 軽い仕事の、1 歩あたりの数（版に入る定数）。
pub(crate) const LIGHT_PER_STEP: u64 = 16;

/// 1 つの区切りの、残りの歩数。
#[derive(Debug)]
pub(crate) struct Steps {
    left: u64,
    /// 引けなかったことがあるか
    out: bool,
}

impl Steps {
    /// `chars` 字の区切りの持ち分。
    pub(crate) fn new(chars: u64) -> Steps {
        Steps { left: chars.saturating_mul(STEPS_PER_CHAR).saturating_add(STEPS_BASE), out: false }
    }

    /// 字の数に依らない、決まった持ち分（組む計画を作る仕事など。計画の中身は、使う区切りの長さで変えない）。
    pub(crate) fn fixed(n: u64) -> Steps {
        Steps { left: n, out: false }
    }

    /// 残りの歩数。
    pub(crate) fn left(&self) -> u64 {
        self.left
    }

    /// `n` 歩を引いて、その手間を塊に分けて払う（長い仕事の途中で中止を見るには、仕事の側を分けて何度も呼ぶ）。残りが足りなければ、
    /// 何も払わずに偽を返し、あとはいつも偽：呼び手は当てはめるループをそこでやめ（払わずに回し続けない）、今の字形のまま次の段へ
    /// 進む。
    pub(crate) fn take(&mut self, budget: &Budget<'_>, n: u64) -> Result<bool, Error> {
        Ok(self.take_remembered(n) && pay(budget, n, cost::SHAPE_STEP)?)
    }

    /// 軽い仕事 `n` 個：[`LIGHT_PER_STEP`] 個まとめて 1 歩（端数は切り上げ）を引き、手間は 1 個ずつの分を払う。足りないときは
    /// [`Steps::take`] と同じ。
    pub(crate) fn take_light(&mut self, budget: &Budget<'_>, n: u64) -> Result<bool, Error> {
        let steps = n.saturating_add(LIGHT_PER_STEP - 1).checked_div(LIGHT_PER_STEP).unwrap_or(n);
        Ok(self.take_remembered(steps) && pay(budget, n, cost::SHAPE_LIGHT)?)
    }

    /// `n` 歩を引くだけ。手間は、覚えに当たって仕事をしなかったときは覚えを引いた側が、AAT の挿入では、字形を写す並び
    /// （[`super::buffer::GlyphBuffer`]）の口が払う。
    pub(crate) fn take_remembered(&mut self, n: u64) -> bool {
        match self.left.checked_sub(n) {
            Some(left) if !self.out => {
                self.left = left;
                true
            }
            _ => {
                self.out = true;
                false
            }
        }
    }

    /// 足りずに止まったことがあるか（ちょうど使い切って全部当てはめたときは偽。H が見て、T が警告を載せる）。
    pub(crate) fn exhausted(&self) -> bool {
        self.out
    }
}

/// 1 個 `each` 単位の仕事 `n` 個の手間を、塊に分けて払う。
fn pay(budget: &Budget<'_>, n: u64, each: u64) -> Result<bool, Error> {
    let most = chunk_len(each) as u64;
    let mut rest = n;
    while rest > 0 {
        let k = rest.min(most);
        budget.spend(each.saturating_mul(k))?;
        rest = rest.saturating_sub(k);
    }
    Ok(true)
}

/// `chars` 字の区切りの、字形の数の頭打ち（[`super::buffer::GlyphBuffer::new`] に渡す）。
pub(crate) fn glyph_limit(chars: u64) -> usize {
    let n = chars.saturating_mul(GLYPHS_PER_CHAR).saturating_add(GLYPHS_BASE);
    usize::try_from(n).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests;
