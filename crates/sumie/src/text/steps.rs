//! 組版の歩数（ADR-34・architecture.md §7.2）。悪い書体で終わらない組版を止めるための数え。
//!
//! 2 つを分ける：
//! - **持ち分**は値に効く（使い切ると、それ以上当てはめずに続けるので字形が変わる）。版に入る定数で、区切りの字の数だけで決まる
//! - **1 歩の手間**は `cost::SHAPE_STEP`。見積もりだけに効き、校正で変えてよい
//!
//! 1 歩は、lookup を 1 つの字形に当てること・文脈の 1 字形の照合・飛ばした 1 字形・規則の候補 1 つ・状態機械の 1 遷移（O・K）。
//! 区切りの始めの仕事（lookup を集める・可変の条件・副表に入る）も数える（H）。覚えに当たって仕事をしなかったときも、同じだけ
//! 引く（[`Steps::take_remembered`]）：引き方が変わると、前に同じ書体の文があったかどうかで字形が変わる。

use crate::budget::{Budget, chunk_len};
use crate::cost;
use crate::error::Error;

/// 歩数の持ち分：字の数 × これ ＋ [`STEPS_BASE`]（版に入る定数。仮の値で、O・K・H が 787 書体の最大に余裕を付けて決め直す）。
pub(crate) const STEPS_PER_CHAR: u64 = 1024;
pub(crate) const STEPS_BASE: u64 = 1 << 14;
/// 字形の数の頭打ち：字の数 × これ ＋ [`GLYPHS_BASE`]（同じく版に入る仮の値）。
pub(crate) const GLYPHS_PER_CHAR: u64 = 32;
pub(crate) const GLYPHS_BASE: u64 = 1 << 10;

/// 1 つの区切りの、残りの歩数。
#[derive(Debug)]
pub(crate) struct Steps {
    left: u64,
    /// 引けなかったことがあるか
    out: bool,
}

#[allow(dead_code, reason = "H が区切りごとに作り、O・K が引く")]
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
        if !self.take_remembered(n) {
            return Ok(false);
        }
        let most = chunk_len(cost::SHAPE_STEP) as u64;
        let mut rest = n;
        while rest > 0 {
            let k = rest.min(most);
            budget.spend(cost::SHAPE_STEP.saturating_mul(k))?;
            rest = rest.saturating_sub(k);
        }
        Ok(true)
    }

    /// `n` 歩を引くだけ（覚えに当たって、仕事をしなかったとき。手間は覚えを引いた側が払う）。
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

/// `chars` 字の区切りの、字形の数の頭打ち（[`super::buffer::GlyphBuffer::new`] に渡す）。
#[allow(dead_code, reason = "H が区切りごとに求める")]
pub(crate) fn glyph_limit(chars: u64) -> usize {
    let n = chars.saturating_mul(GLYPHS_PER_CHAR).saturating_add(GLYPHS_BASE);
    usize::try_from(n).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests;
