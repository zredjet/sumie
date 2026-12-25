//! 文字の、まだ描かない機能（M6）の断りの表。機能を描けるようにした単位は、ここの行を消す。消す前に、その機能の値を、組んだ形の鍵
//! （`TextMaker::write_key`）に入れる（覚えの外で作るものは除く）：いまは断りが先にあるので、鍵にない値だけが違う `text` でも、形を使い回さずに
//! 済んでいる。`compose` の試験 `refused_or_keyed_apart` が見張るのは、そこに並べた組だけなので、値の種類を増やす単位は、組も足す。
//!
//! 決める順：`text` と中の要素の値（行きがけの順）→ 字を直に持つ要素の値（字の順）→ 組んだ区切りの印。先に当たったものが、誤りに載る機能と
//! 位置になる。断る `text` は組まない（区切りの印で断るものだけは、組んでから捨てる）。

use crate::budget::Budget;
use crate::cost;
use crate::doc::textflow::{FlowElem, TextFlow};
use crate::error::{Error, Later};
use crate::style::text_values::TextValues;
use crate::text::shaped::marks;
use crate::xml::NONE;

/// 要素の値で断る行。
type ByValue = (fn(&FlowElem, &TextValues) -> bool, Later);

/// `text` の値で断る行（中に字があるときだけ）。段落の向きは、字の要素の向きに依らず、中の字の全部の並びを変える。
const WHOLE: &[ByValue] = &[(|_, v| v.vertical != 0, Later::VerticalText), (|_, v| v.rtl != 0, Later::Direction)];

/// 中の要素の値で断る行（同じく、中に字があるときだけ）。行の中に作った右から左の部分も、中の字の全部の並びを変える。
const INNER: &[ByValue] = &[(|e, v| v.rtl != 0 && v.bidi != 0 && e.boxless == 0, Later::Direction)];

/// 字を直に持つ要素の値で断る行（上の行が先）。飾りと基準線は、見える字だけに効く。`unicode-bidi` だけでは順が変わらない（右から左の字は
/// [`RUNS`] の印）。
const CHARS: &[ByValue] = &[
    (|e, _| e.on_path != 0, Later::TextPath),
    (|_, v| v.vertical != 0, Later::VerticalText),
    (|_, v| v.rtl != 0, Later::Direction),
    (|e, v| e.visible != 0 && v.baseline != 0, Later::Baseline),
    (|e, v| e.visible != 0 && v.lines != 0, Later::TextDecoration),
];

/// 組んだ区切りの印で断る行。
const RUNS: &[(u32, Later)] = &[(marks::LATER_BIDI, Later::Direction)];

fn first_of(rows: &[ByValue], e: &FlowElem, v: &TextValues) -> Option<Later> {
    rows.iter().find(|(uses, _)| uses(e, v)).map(|&(_, l)| l)
}

/// 組む前にわかる、まだ描かない機能と、使う要素の節。
pub(crate) fn of_flow(flow: &TextFlow<'_>, budget: &Budget<'_>) -> Result<Option<(Later, u32)>, Error> {
    for (i, e) in flow.elems.as_slice().iter().enumerate() {
        budget.spend(cost::OP_STEP)?;
        let Some(v) = flow.values.get(e.values as usize).filter(|_| e.from < e.to) else { continue };
        if let Some(l) = first_of(if i == 0 { WHOLE } else { INNER }, e, v) {
            return Ok(Some((l, e.node)));
        }
    }
    let mut seen = NONE;
    for c in flow.chars.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if c.elem == seen {
            continue;
        }
        seen = c.elem;
        let Some(e) = flow.elems.get(seen as usize) else { continue };
        let Some(v) = flow.values.get(e.values as usize) else { continue };
        if let Some(l) = first_of(CHARS, e, v) {
            return Ok(Some((l, e.node)));
        }
    }
    Ok(None)
}

/// 組んだ区切りの印の和 `found` で断る行の番号 ＋ 1（[`of_code`] が機能に戻す）。
pub(super) fn of_runs(found: u32) -> Option<u32> {
    let k = RUNS.iter().position(|(bit, _)| found & bit != 0)?;
    Some((k as u32).saturating_add(1))
}

/// [`of_runs`] の番号の機能（0 は、断らない）。
pub(super) fn of_code(code: u32) -> Option<Later> {
    RUNS.get((code as usize).checked_sub(1)?).map(|&(_, l)| l)
}
