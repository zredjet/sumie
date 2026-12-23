//! 状態機械。字形を 1 つずつクラスに分け、状態とクラスから遷移を引く。`morx`・`kerx` の広い形（番号は 16 ビット、位置は 32 ビット）と、
//! `kern` の狭い形（行はバイト、次の状態は行の位置）の 2 つがあり、違いはここで吸収する。

use super::lookup::Lookup;
use super::{DELETED, DONT_ADVANCE, SET_MARK};
use crate::budget::Budget;
use crate::error::Error;
use crate::font::GlyphId;
use crate::font::bytes::{Records, cut, tail, u16_at, u32_at};
use crate::text::steps::Steps;

/// 決まった意味のクラス：文の終わり・クラスの表にない字形・消した字形（3 は行の終わりで、組版では現れない）。
const END: u16 = 0;
const OUTSIDE: u16 = 1;
const GONE: u16 = 2;

/// `morx` を当てる前の並びがこの数の字形以上なら、もう置き換わった字形も、動き出す字形とみなす（[`any_start`]）。
pub(super) const MANY: usize = 4;

/// 字形のクラスの引き方。
#[derive(Debug, Clone, Copy)]
enum Classes<'a> {
    Wide(Lookup<'a>),
    /// 初めの字形と、そこから順に並んだクラス
    Narrow {
        first: u16,
        classes: &'a [u8],
    },
}

/// 遷移 1 つ。
#[derive(Debug, Clone, Copy)]
pub(super) struct Entry<'a> {
    /// 次の状態（行の番号。行の外を指していれば `None`）
    next: Option<usize>,
    pub(super) flags: u16,
    /// 副表の種類ごとの続きの欄
    pub(super) more: &'a [u8],
}

/// 状態機械 1 つ。
#[derive(Debug, Clone, Copy)]
pub(super) struct Machine<'a> {
    classes: Classes<'a>,
    /// 1 行のクラスの数（4 以上）
    width: usize,
    /// 狭い形なら、行の並びの始め（頭からの位置）
    narrow: Option<usize>,
    rows: &'a [u8],
    entries: Records<'a>,
}

impl<'a> Machine<'a> {
    /// 広い形。`d` は状態機械の頭から。`more` は遷移の続きの欄のバイト数。
    pub(super) fn wide(d: &'a [u8], more: usize, glyphs: u16) -> Option<Machine<'a>> {
        let at = |k: usize| usize::try_from(u32_at(d, k)?).ok();
        Some(Machine {
            classes: Classes::Wide(Lookup::new(tail(d, at(4)?)?, 2, glyphs)?),
            width: at(0).filter(|&n| n >= 4)?,
            narrow: None,
            rows: tail(d, at(8)?)?,
            entries: entries(tail(d, at(12)?)?, more),
        })
    }

    /// 狭い形。
    pub(super) fn narrow(d: &'a [u8]) -> Option<Machine<'a>> {
        let at = |k: usize| u16_at(d, k).map(usize::from);
        let classes = tail(d, at(2)?)?;
        let count = usize::from(u16_at(classes, 2)?);
        Some(Machine {
            classes: Classes::Narrow {
                first: u16_at(classes, 0)?,
                classes: crate::font::bytes::clipped(classes, 4, count),
            },
            width: at(0).filter(|&n| n >= 4)?,
            narrow: Some(at(4)?),
            rows: tail(d, at(4)?)?,
            entries: entries(tail(d, at(6)?)?, 0),
        })
    }

    /// 遷移 1 つの歩数（クラスの表を探す分を含む）。
    fn each(&self) -> u64 {
        match &self.classes {
            Classes::Wide(l) => l.search().saturating_add(1),
            Classes::Narrow { .. } => 1,
        }
    }

    /// 表に載っている字形のクラス。表が言う行の幅を超えるクラスは、表にない字形と同じ。
    fn listed(&self, g: GlyphId) -> Option<usize> {
        if g == DELETED {
            return Some(GONE.into());
        }
        let class = match self.classes {
            Classes::Wide(l) => l.u16(g).map(usize::from),
            Classes::Narrow { first, classes } => {
                g.0.checked_sub(first).and_then(|k| classes.get(usize::from(k))).map(|&c| c.into())
            }
        };
        class.filter(|&c| c < self.width)
    }

    fn class(&self, g: GlyphId) -> usize {
        self.listed(g).unwrap_or(OUTSIDE.into())
    }

    /// 始まりの状態から何かを始められる字形か：クラスの表に載っていて（クラス 1 と書いてあってもよい）、始まりの行の遷移が、始まりの
    /// ほかの状態へ進むか、印を付けるか、動きを持つ。
    fn can_start(&self, g: GlyphId, a: &dyn Act) -> bool {
        self.listed(g)
            .and_then(|c| self.transition(0, c))
            .is_some_and(|e| e.next != Some(0) || e.flags & SET_MARK != 0 || a.moves(&e))
    }

    fn transition(&self, state: usize, class: usize) -> Option<Entry<'a>> {
        let cell = state.checked_mul(self.width)?.checked_add(class)?;
        let no = match self.narrow {
            None => usize::from(u16_at(self.rows, cell.checked_mul(2)?)?),
            Some(_) => (*self.rows.get(cell)?).into(),
        };
        let e = self.entries.get(no)?;
        let next = usize::from(u16_at(e, 0)?);
        let next = match self.narrow {
            None => Some(next),
            Some(start) => next.checked_sub(start).and_then(|k| k.checked_div(self.width)),
        };
        Some(Entry { next, flags: u16_at(e, 2)?, more: tail(e, 4)? })
    }
}

/// 遷移の並び（番号は 16 ビットなので、それより多くは指せない）。
fn entries(d: &[u8], more: usize) -> Records<'_> {
    Records::new(d, 0, 1 << 16, more.saturating_add(4))
}

/// 状態機械が動かすもの。`at` は進む向きに数えた字形の番号。
pub(super) trait Act {
    /// 今の字形（終わりなら `None`）
    fn glyph(&self, at: usize) -> Option<GlyphId>;
    /// 前の副表が置き換えて、並びから消えた字形の `k` 番目（`morx` だけ）
    fn replaced(&self, _k: usize) -> Option<GlyphId> {
        None
    }
    /// 遷移が、副表の種類ごとの動きを持つか
    fn moves(&self, e: &Entry<'_>) -> bool;
    /// 遷移の動き。終わりの遷移では `end` が真（`at` は字形の数）。歩数を使い切ったら偽
    fn act(
        &mut self,
        at: usize,
        e: &Entry<'_>,
        end: bool,
        steps: &mut Steps,
        budget: &Budget<'_>,
    ) -> Result<bool, Error>;
    /// 動きのあとの、今の字形の番号（挿入だけが動かす）
    fn now(&self, at: usize) -> usize {
        at
    }
}

/// 並びに、始まりの状態から何かを始められる字形があるか。見る字形 1 つが、遷移 1 つと同じ歩数。歩数を使い切ったら `None`。
///
/// 1 つもなければ、HarfBuzz（Chrome）は副表ごと飛ばす。仕様と CoreText は飛ばさないので、「表にない字形」のクラスで動き出す副表では
/// 結果が変わる：Ayuthaya などのタイ文字の書体で、声調の記号の形が、同じ区切りのほかの字で変わる。`morx` を当てる前の並びが
/// 4 字形以上のときは、初めから現れた字形の全部（もう置き換わったものも）で見る。
pub(super) fn any_start(
    m: &Machine<'_>,
    a: &dyn Act,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<Option<bool>, Error> {
    let each = m.each();
    let mut len = 0usize;
    while let Some(g) = a.glyph(len) {
        if !steps.take(budget, each)? {
            return Ok(None);
        }
        if m.can_start(g, a) {
            return Ok(Some(true));
        }
        len = len.saturating_add(1);
    }
    let mut k = 0usize;
    while let Some(g) = a.replaced(k) {
        if !steps.take(budget, each)? {
            return Ok(None);
        }
        if m.can_start(g, a) {
            return Ok(Some(true));
        }
        k = k.saturating_add(1);
    }
    Ok(Some(false))
}

/// 動き出す字形があれば（[`any_start`]）、初めの字形から終わりまで動かす（[`drive`]）。歩数を使い切ったら偽。
pub(super) fn run_machine(
    m: &Machine<'_>,
    a: &mut dyn Act,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<bool, Error> {
    match any_start(m, a, steps, budget)? {
        None => Ok(false),
        Some(false) => Ok(true),
        Some(true) => drive(m, a, steps, budget),
    }
}

/// 初めの字形から終わりまで動かす。1 つの遷移が 1 歩と、クラスの表を探す分（同じ字形に留まる遷移も）。全部の字形のあとに、文の終わりの
/// クラスで 1 度だけ動く。行か遷移が表の外なら、そこで終わる。歩数を使い切ったら偽。
pub(super) fn drive(m: &Machine<'_>, a: &mut dyn Act, steps: &mut Steps, budget: &Budget<'_>) -> Result<bool, Error> {
    let (mut state, mut at) = (0usize, 0usize);
    let each = m.each();
    loop {
        if !steps.take(budget, each)? {
            return Ok(false);
        }
        let g = a.glyph(at);
        let Some(e) = m.transition(state, g.map_or(END.into(), |g| m.class(g))) else { return Ok(true) };
        if !a.act(at, &e, g.is_none(), steps, budget)? {
            return Ok(false);
        }
        let Some(next) = e.next else { return Ok(true) };
        state = next;
        at = a.now(at);
        if e.flags & DONT_ADVANCE == 0 {
            at = at.saturating_add(1);
        }
        // 文の終わりで挿して留まれば、挿した字形から続ける
        if g.is_none() && a.glyph(at).is_none() {
            return Ok(true);
        }
    }
}

/// 遷移の続きの欄の `k` 番目の番号（0xFFFF は「ない」）。
pub(super) fn index(e: &Entry<'_>, k: usize) -> Option<usize> {
    let v = cut(e.more, k.checked_mul(2)?, 2).and_then(|v| u16_at(v, 0))?;
    if v == 0xffff { None } else { Some(v.into()) }
}

#[cfg(test)]
mod tests;
