//! 文字の、まだ描かない機能（M6）の断りの表。機能を描けるようにした単位は、ここの行を消す。消す前に、その機能の値を、組んだ形の鍵
//! （`TextMaker::write_key`）に入れる（覚えの外で作るものは除く）：いまは断りが先にあるので、鍵にない値だけが違う `text` でも、形を使い回さずに
//! 済んでいる。`compose` の試験 `refused_or_keyed_apart` が見張るのは、そこに並べた組だけなので、値の種類を増やす単位は、組も足す。
//!
//! 決める順：`text` と中の要素の値（行きがけの順）→ 字を直に持つ要素の値（字の順）。先に当たったものが、誤りに載る機能と
//! 位置になる。断る `text` は組まない。

use crate::budget::Budget;
use crate::cost;
use crate::doc::textflow::{FlowElem, TextFlow};
use crate::error::{Error, Later};
use crate::style::computed::SIDE_UP;
use crate::style::text_values::TextValues;
use crate::xml::NONE;

/// 要素の値で断る行。
type ByValue = (fn(&FlowElem, &TextValues) -> bool, Later);

/// `text` の値で断る行（中に字があるときだけ）。
const WHOLE: &[ByValue] = &[(|_, v| v.vertical == SIDE_UP, Later::VerticalText)];

/// 字を直に持つ要素の値で断る行（上の行が先）。基準線は、見える字だけに効く。
const CHARS: &[ByValue] = &[(|e, v| e.visible != 0 && v.baseline != 0, Later::Baseline)];

fn first_of(rows: &[ByValue], e: &FlowElem, v: &TextValues) -> Option<Later> {
    rows.iter().find(|(uses, _)| uses(e, v)).map(|&(_, l)| l)
}

/// 組む前にわかる、まだ描かない機能と、使う要素の節。
pub(crate) fn of_flow(flow: &TextFlow<'_>, budget: &Budget<'_>) -> Result<Option<(Later, u32)>, Error> {
    if let Some(e) = flow.elems.get(0).filter(|e| e.from < e.to)
        && let Some(v) = flow.values.get(e.values as usize)
        && let Some(l) = first_of(WHOLE, e, v)
    {
        return Ok(Some((l, e.node)));
    }
    let whole = flow.elems.get(0).and_then(|e| flow.values.get(e.values as usize));
    let vertical = whole.is_some_and(|v| v.vertical != 0);
    let mut seen = NONE;
    for c in flow.chars.as_slice() {
        budget.spend(cost::OP_STEP)?;
        if c.elem == seen {
            continue;
        }
        seen = c.elem;
        let Some(e) = flow.elems.get(seen as usize) else { continue };
        let Some(v) = flow.values.get(e.values as usize) else { continue };
        // 縦書きの道は描かない
        if vertical && e.on_path != 0 {
            return Ok(Some((Later::TextPath, e.node)));
        }
        if let Some(l) = first_of(CHARS, e, v) {
            return Ok(Some((l, e.node)));
        }
    }
    Ok(None)
}
