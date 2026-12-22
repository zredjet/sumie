//! 約物の詰め：全角の括弧と句読点が隣り合うとき、どの字を半分の幅に詰めるか（`text-spacing-trim`）。
//!
//! 決めるのは印（どの字を詰めるか）まで。詰めるのは、書体の `halt` を当てる組版の側（H の後半）で、書体がその字の詰め幅を
//! 持たなければ、印があっても変わらない。
//!
//! 1. 字を 6 つに分ける（[`classify`]）。決まった字と、字形の墨の箱で決まる字（`、`・`。`・`，`・`．`・`：`・`；`）と、書体で決まる字
//!    （`“`・`”`・`‘`・`’`。[`wide_quotes`]）がある。字形は、言語で替える feature（`locl`）を当てたあとのもの
//! 2. 隣り合う 2 字の組で決める（[`pair`]）。`tspan`・`dx`・`rotate` の境はまたぎ、`x`・`y` の付いた字の前では詰めない
//! 3. `text-spacing-trim` は、詰める字の側の値を見る（[`trimmed`]）
//!
//! どれも Chrome 159 の実測（字ごとの送り。墨の箱は、手で書いた箱の書体で境を読んだ）で、版に入る（determinism.md §8.1）。

use super::input::{SpacingTrim, TextInput};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{MVec, Plain};
use crate::unicode::{Category, props};

/// 約物の分類。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Punct {
    /// 詰めに関わらない
    None,
    /// 全角の開き・閉じ
    WideOpen,
    WideClose,
    /// 全角の中点（`・`・全角の空白など）
    Middle,
    /// 狭い開き・閉じ（自分は詰めないが、隣を詰めさせる）
    NarrowOpen,
    NarrowClose,
}

impl Plain for Punct {}

/// 字形の墨の左右の端と、送り（書体の単位）。描くもののない字形は、箱を 0 とする。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ink {
    pub(crate) left: i32,
    pub(crate) right: i32,
    pub(crate) advance: i32,
}

impl Ink {
    fn twice(x: i32) -> i64 {
        i64::from(x).saturating_mul(2)
    }

    /// 墨が送りの左半分に収まる（ちょうど半分も）。
    fn in_left_half(self) -> bool {
        Ink::twice(self.right) <= i64::from(self.advance)
    }

    /// 墨が送りの右半分に収まる。
    fn in_right_half(self) -> bool {
        Ink::twice(self.left) >= i64::from(self.advance)
    }

    /// 左から 1/4 詰めても墨が欠けず、墨の幅が半分まで。
    fn in_middle(self) -> bool {
        Ink::twice(self.left).saturating_mul(2) >= i64::from(self.advance)
            && Ink::twice(self.right).saturating_sub(Ink::twice(self.left)) <= i64::from(self.advance)
    }
}

/// 分類に、字形の墨の箱が要る字か。
pub(crate) fn needs_ink(c: char) -> bool {
    matches!(c, '、' | '。' | '，' | '．' | '：' | '；')
}

/// 分類が、書体の引用符の形で決まる字か（[`wide_quotes`]）。
pub(crate) fn is_quote(c: char) -> bool {
    matches!(c, '“' | '”' | '‘' | '’')
}

/// 書体の引用符が全角の形か。`open` は `“`・`‘`、`close` は `”`・`’` の字形（書体にない字は `None`）。
///
/// 開きと閉じが 1 つずつはあり、開きの墨はどれも右半分に、閉じの墨はどれも左半分にあり、送りが向きごとにそろっているとき。
pub(crate) fn wide_quotes(open: [Option<Ink>; 2], close: [Option<Ink>; 2]) -> bool {
    let all = |two: [Option<Ink>; 2], fits: fn(Ink) -> bool| match two {
        [Some(a), Some(b)] => fits(a) && fits(b) && a.advance == b.advance,
        [Some(a), None] | [None, Some(a)] => fits(a),
        [None, None] => false,
    };
    all(open, Ink::in_right_half) && all(close, Ink::in_left_half)
}

/// 字の分類。`ink` は [`needs_ink`] の字の字形、`quotes` は [`wide_quotes`] の答え（[`is_quote`] の字だけが見る）。手間は
/// [`cost::PUNCT`]（呼び手が払う）。
pub(crate) fn classify(c: char, ink: Option<Ink>, quotes: bool) -> Punct {
    match c {
        '〈' | '《' | '「' | '『' | '【' | '〔' | '〖' | '〘' | '〚' | '〝' | '（' | '［' | '｛' | '｟' => {
            Punct::WideOpen
        }
        '〉' | '》' | '」' | '』' | '】' | '〕' | '〗' | '〙' | '〛' | '〞' | '〟' | '）' | '］' | '｝' | '｠' => {
            Punct::WideClose
        }
        '・' | '\u{b7}' | '\u{2027}' | '\u{3000}' => Punct::Middle,
        '“' | '‘' => {
            if quotes {
                Punct::WideOpen
            } else {
                Punct::NarrowOpen
            }
        }
        '”' | '’' => {
            if quotes {
                Punct::WideClose
            } else {
                Punct::NarrowClose
            }
        }
        _ if needs_ink(c) => match ink {
            Some(i) if i.in_left_half() => Punct::WideClose,
            Some(i) if i.in_right_half() => Punct::WideOpen,
            Some(i) if i.in_middle() => Punct::Middle,
            _ => Punct::None,
        },
        _ => match props(c).category() {
            Category::Ps => Punct::NarrowOpen,
            Category::Pe => Punct::NarrowClose,
            _ => Punct::None,
        },
    }
}

/// 隣り合う 2 字の、どちらを詰めるか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pair {
    Neither,
    First,
    Second,
}

/// 組の表：後ろの全角の開きは、前が開き・全角の閉じ・中点なら詰める。前の全角の閉じは、後ろが閉じか中点なら詰める。
pub(crate) fn pair(first: Punct, second: Punct) -> Pair {
    match (first, second) {
        (Punct::WideOpen | Punct::WideClose | Punct::Middle | Punct::NarrowOpen, Punct::WideOpen) => Pair::Second,
        (Punct::WideClose, Punct::WideClose | Punct::Middle | Punct::NarrowClose) => Pair::First,
        _ => Pair::Neither,
    }
}

/// 字ごとの、詰める印。`classes` はもとの字（[`TextInput::chars`]）と同じ数の分類（足りない分は [`Punct::None`]）。
///
/// `trim-start` の全体の頭の開きも詰める：全体の 1 字目が全角の開きで、2 字目から後ろに `x`・`y` の付いた字が 1 つもないとき。
pub(crate) fn trimmed<'b>(
    budget: &'b Budget<'b>,
    input: &TextInput<'_>,
    classes: &[Punct],
) -> Result<MVec<'b, bool>, Error> {
    let mut out: MVec<'b, bool> = MVec::new(budget);
    let value = |i: usize| input.chars.get(i).and_then(|c| input.style(c.style)).map(|s| s.trim);
    let mut chunks = false;
    for (i, c) in input.chars.iter().enumerate() {
        budget.spend(cost::PUNCT)?;
        out.push(false)?;
        let Some(before) = i.checked_sub(1) else { continue };
        chunks |= c.placed;
        if c.placed {
            continue;
        }
        let class = |k: usize| classes.get(k).copied().unwrap_or(Punct::None);
        let which = match pair(class(before), class(i)) {
            Pair::Neither => continue,
            Pair::First => before,
            Pair::Second => i,
        };
        if value(which).is_some_and(|v| v != SpacingTrim::SpaceAll)
            && let Some(slot) = out.get_mut(which)
        {
            *slot = true;
        }
    }
    if !chunks
        && classes.first() == Some(&Punct::WideOpen)
        && value(0) == Some(SpacingTrim::TrimStart)
        && let Some(slot) = out.get_mut(0)
    {
        *slot = true;
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
