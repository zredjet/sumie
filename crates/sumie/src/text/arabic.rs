//! つながる文字（アラビア文字・シリア文字など）の、字ごとの形。書体も `GSUB` も見ない、字だけの計算（単位 J）。
//!
//! 形は、字の接続の種類（[`Joining`]）と、結合の記号など（[`Joining::Transparent`]）を飛ばした前後の 1 字ずつだけで決まる（[`join_form`]。
//! 決めの一部は Unicode の本文 §9.2 と OpenType のシリア文字の仕様、全部は `hb-shape` 15.2.0 と、種類の 5 字までの並びの全部で照らした）。
//!
//! 前後の字は、区切りの外にもありうる。色・大きさ・書体の違う `tspan` や、代わりの書体で描く字とも、形はつながる（Chrome 159）。見るのは
//! 区切りの外の [`JOIN_REACH`] 字までで、その中が全部記号なら、つながらないとみる（`hb-shape` と Chrome 159）。だから、記号 1 字だけの
//! `tspan` がいくつ並んでも、区切り 1 つで見る外の字は 10 字を超えない。つながりの切れる境より先は見ない。
//!
//! 切れる境（Chrome 159 の実測）は、`x`・`y` を書いた字の前（[`TextChar::placed`](super::input::TextChar::placed)）と `textPath` の頭と、`unicode-bidi` の `isolate`・`plaintext`・
//! `isolate-override` の始まりと終わり（中が空でも）。`dx`・`dy`・`rotate` と、[`TextChar::apart`](super::input::TextChar::apart) の境（`transform` で大きさの変わる所の `tspan` など）では
//! 切れない。`embed`・`bidi-override` でも切れないが、始まりと終わりの制御の字を、見る 5 字に数える。だから、`chars` に `unicode-bidi` の
//! 制御の字を差し込んだ並び（双方向の段が使うもの）を渡せば、囲みは接続しない字（U+2066〜2069）、埋め込みは飛ばす字（U+202A〜202E）として、どれも合う。

use super::input::TextRange;
use super::script::turning_heads;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::sfnt::Tag;
use crate::mem::{MVec, Plain};
use crate::unicode::{Joining, Script, props};

/// 字の形：当てる `GSUB` の feature。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JoinForm {
    /// どの形も当てない（つながらない字・記号）
    Unjoined,
    Isol,
    Init,
    Medi,
    Fina,
    // シリア文字のアラフだけの形
    Fin2,
    Fin3,
    Med2,
}

impl Plain for JoinForm {}

impl JoinForm {
    /// feature の名前。
    pub(crate) fn feature(self) -> Option<Tag> {
        Some(Tag(match self {
            JoinForm::Unjoined => return None,
            JoinForm::Isol => *b"isol",
            JoinForm::Init => *b"init",
            JoinForm::Medi => *b"medi",
            JoinForm::Fina => *b"fina",
            JoinForm::Fin2 => *b"fin2",
            JoinForm::Fin3 => *b"fin3",
            JoinForm::Med2 => *b"med2",
        }))
    }
}

/// 区切りの外の、見る字の数（前と後ろのそれぞれ。版に入る定数）。
pub(crate) const JOIN_REACH: usize = 5;

/// 後ろの字へつながる字か。
fn leads_on(j: Joining) -> bool {
    matches!(j, Joining::Left | Joining::Dual | Joining::Causing)
}

/// 前の字からつながる字か。
fn takes_on(j: Joining) -> bool {
    matches!(j, Joining::Right | Joining::Dual | Joining::Causing | Joining::Alaph | Joining::DalathRish)
}

/// 種類 `own` の字の形。`before`・`after` は、記号を飛ばした前後の字の種類（なければ [`Joining::None`]）。
///
/// アラフは、続く字が前の字からつながる字なら語の途中とみて、`med2`（前とつながらなければ `isol`）。語の終わりなら、前とつながれば `fina`、
/// つながらない字のうち、ダラト・リシュの後ろなら `fin3`、ほかの右だけの字とアラフの後ろなら `fin2`、それ以外は `isol`。
pub(crate) fn join_form(before: Joining, own: Joining, after: Joining) -> JoinForm {
    let joined = leads_on(before) && takes_on(own);
    let goes_on = takes_on(after);
    match own {
        Joining::None | Joining::Transparent => JoinForm::Unjoined,
        Joining::Alaph => match (joined, goes_on, before) {
            (true, true, _) => JoinForm::Med2,
            (true, false, _) => JoinForm::Fina,
            (false, false, Joining::Right | Joining::Alaph) => JoinForm::Fin2,
            (false, false, Joining::DalathRish) => JoinForm::Fin3,
            (false, _, _) => JoinForm::Isol,
        },
        _ => match (joined, goes_on && leads_on(own)) {
            (false, false) => JoinForm::Isol,
            (false, true) => JoinForm::Init,
            (true, true) => JoinForm::Medi,
            (true, false) => JoinForm::Fina,
        },
    }
}

/// 後ろの字を待っている字。
#[derive(Clone, Copy)]
struct Awaiting {
    /// 形を書く所（字と、その形を写す異体字の字）
    from: usize,
    to: usize,
    before: Joining,
    own: Joining,
}

impl Awaiting {
    /// 続く字の種類 `after` で、形を決める。
    fn decide(self, budget: &Budget<'_>, after: Joining, out: &mut [JoinForm]) -> Result<(), Error> {
        let form = join_form(self.before, self.own, after);
        for slot in out.get_mut(self.from..self.to).unwrap_or(&mut []) {
            budget.spend(1)?;
            *slot = form;
        }
        Ok(())
    }
}

/// 字 `range` の形を、`out` に入れる（`out` は空にしてから。長さは `range` と同じ）。`read` は、字と、その前でつながりが切れるか。`selectors` は、
/// 文字の種類がモンゴル文字か：モンゴル文字の異体字セレクタは、すぐ前の字の形を写す（`hb-shape` 15.2.0。書体の規則が、字と組で見る）。
///
/// 正規化の前の字で決めてよい：合成済みの字の種類は、分けた頭の字の種類と同じで、残りは記号（試験が全部の字で確かめる）。使う側（[`text::shape`](super::shape)）が守ること：
///
/// - 形は、正規化のあとの字のうち、記号でないものだけに付ける。合成済みの字を分けると、記号も同じ元の字の番号を持つので、番号だけで引くと、
///   記号にも `fina` などが付く（モンゴル文字の異体字セレクタだけは、写した形を付ける）
/// - 向きが文字の種類の本来の向きと逆の、字の並びを裏返して組む区切りでは、代わりに [`turned_forms`] を使う
pub(crate) fn join_forms<T>(
    budget: &Budget<'_>,
    chars: &[T],
    range: TextRange,
    read: impl Fn(&T) -> (char, bool),
    selectors: bool,
    out: &mut MVec<'_, JoinForm>,
) -> Result<(), Error> {
    out.clear();
    let own = range.of(chars);
    let (Ok(from), Ok(to)) = (usize::try_from(range.from), usize::try_from(range.to)) else { return Ok(()) };
    let mut before = Joining::None;
    // `at` の字の前の境を越えて、1 つ前の字を見る
    for k in 0..JOIN_REACH {
        budget.spend(cost::JOIN_CHAR)?;
        let Some(at) = from.checked_sub(k).filter(|&at| chars.get(at).is_none_or(|c| !read(c).1)) else { break };
        let Some(c) = at.checked_sub(1).and_then(|at| chars.get(at)) else { break };
        let joining = props(read(c).0).joining();
        if joining != Joining::Transparent {
            before = joining;
            break;
        }
    }
    let mut awaiting: Option<Awaiting> = None;
    for (at, c) in own.iter().enumerate() {
        budget.spend(cost::JOIN_CHAR)?;
        let (c, cut) = read(c);
        if cut {
            if let Some(a) = awaiting.take() {
                a.decide(budget, Joining::None, out.as_mut_slice())?;
            }
            before = Joining::None;
        }
        let joining = props(c).joining();
        out.push(JoinForm::Unjoined)?;
        let next = at.saturating_add(1);
        if joining == Joining::Transparent {
            if let Some(a) = awaiting.as_mut().filter(|a| a.to == at && selectors && copies_form(c)) {
                a.to = next;
            }
            continue;
        }
        if let Some(a) = awaiting.take() {
            a.decide(budget, joining, out.as_mut_slice())?;
        }
        awaiting = Some(Awaiting { from: at, to: next, before, own: joining });
        before = joining;
    }
    let Some(last) = awaiting else { return Ok(()) };
    let mut after = Joining::None;
    for c in chars.get(to..).unwrap_or(&[]).iter().take(JOIN_REACH) {
        budget.spend(cost::JOIN_CHAR)?;
        let (c, cut) = read(c);
        let joining = props(c).joining();
        if cut {
            break;
        }
        if joining != Joining::Transparent {
            after = joining;
            break;
        }
    }
    last.decide(budget, after, out.as_mut_slice())
}

/// 裏返す並びの字（[`turned_forms`]）。
#[repr(C)]
#[derive(Clone, Copy)]
struct TurnedChar {
    c: char,
    cut: bool,
    pad: [u8; 3],
}

impl Plain for TurnedChar {}

/// [`join_forms`] の、字の並びを裏返して組む区切り（[`turns`](super::script::turns)）：隣の字は、裏返した並びで見る。区切りの外の前後の字は入れ替えない。
/// `out` の順は、もとの字の順。
///
/// 裏返す単位は [`Followers`](super::script::Followers) で、字のまとまり（`TextCluster`）ではない：まとまりは前置きの字（U+0600 など）を後ろの字から離さないので、
/// それで裏返すと、「ب U+0600 ب」の、U+0600 で切れていた字がつながる。区切りの頭の切れ目は、裏返した並びの頭に付け直す（区切りの途中に切れ目はない）。
pub(crate) fn turned_forms<T>(
    budget: &Budget<'_>,
    chars: &[T],
    range: TextRange,
    read: impl Fn(&T) -> (char, bool),
    selectors: bool,
    out: &mut MVec<'_, JoinForm>,
) -> Result<(), Error> {
    out.clear();
    let own = range.of(chars);
    let (Ok(from), Ok(to)) = (usize::try_from(range.from), usize::try_from(range.to)) else { return Ok(()) };
    let mut heads: MVec<'_, u32> = MVec::new(budget);
    turning_heads(budget, own, |c| read(c).0, &mut heads)?;
    let row = |c: &T, cut: Option<bool>| {
        let (c, own) = read(c);
        TurnedChar { c, cut: cut.unwrap_or(own), pad: [0; 3] }
    };
    let mut line: MVec<'_, TurnedChar> = MVec::new(budget);
    // 裏返した並びの順の、もとの字の番号
    let mut order: MVec<'_, u32> = MVec::with_capacity(budget, own.len())?;
    let before = from.saturating_sub(JOIN_REACH);
    for c in chars.get(before..from).unwrap_or(&[]) {
        line.push(row(c, None))?;
    }
    let base = line.len();
    let mut end = own.len();
    let head_cut = own.first().is_some_and(|c| read(c).1);
    for &head in heads.as_slice().iter().rev() {
        let head = usize::try_from(head).unwrap_or(0);
        for (k, c) in (head..).zip(own.get(head..end).unwrap_or(&[])) {
            budget.spend(cost::JOIN_CHAR)?;
            line.push(row(c, Some(head_cut && line.len() == base)))?;
            order.push(u32::try_from(k).map_err(|_| budget.too_large())?)?;
        }
        end = head;
    }
    let turned = TextRange {
        from: u32::try_from(base).map_err(|_| budget.too_large())?,
        to: u32::try_from(line.len()).map_err(|_| budget.too_large())?,
    };
    for c in chars.get(to..).unwrap_or(&[]).iter().take(JOIN_REACH) {
        line.push(row(c, None))?;
    }
    let mut found: MVec<'_, JoinForm> = MVec::new(budget);
    join_forms(budget, line.as_slice(), turned, |c| (c.c, c.cut), selectors, &mut found)?;
    out.resize_to(own.len(), JoinForm::Unjoined)?;
    for (&k, &form) in order.as_slice().iter().zip(found.as_slice()) {
        budget.spend(1)?;
        if let Some(slot) = usize::try_from(k).ok().and_then(|k| out.get_mut(k)) {
            *slot = form;
        }
    }
    Ok(())
}

/// モンゴル文字の異体字セレクタ（すぐ前の字の形を写すもの）。
pub(crate) fn copies_form(c: char) -> bool {
    matches!(c, '\u{180b}'..='\u{180d}' | '\u{180f}')
}

/// アラビア文字とシリア文字のほかに、つながる字を持つ文字の種類。
#[rustfmt::skip]
static JOINED: [Script; 11] = Script::all_named(&[
    *b"Adlm", *b"Chrs", *b"Mand", *b"Mani", *b"Mong", *b"Nkoo", *b"Ougr", *b"Phag", *b"Phlp", *b"Rohg", *b"Sogd",
]);

/// 文字の種類 `script` の区切りに、つなぎの形を当てるか（OpenType の書体の、横書き。`hb-shape` 15.2.0）。`chosen` は、書体の `GSUB` で選ばれた文字の
/// 種類の名前（`GSUB` がないか、どの名前も当たらなければ `None`）：アラビア文字はいつも、シリア文字は `DFLT` のほか、残りは `DFLT` と `latn` の
/// ほか（その種類の名前・小文字の `dflt`・`None`。`None` でも、`GPOS` の `init` などが当たる）。
pub(crate) fn takes_joins(script: Script, chosen: Option<Tag>) -> bool {
    match (&script.tag(), chosen.map(|t| t.0)) {
        (b"Arab", _) => true,
        (b"Syrc", chosen) => chosen != Some(*b"DFLT"),
        (_, Some([b'D', b'F', b'L', b'T'] | [b'l', b'a', b't', b'n'])) => false,
        _ => JOINED.contains(&script),
    }
}

#[cfg(test)]
mod tests;
