//! 理由つきの違いの測り直し：理由（[`Reason`]）で許した差が画面で [`WIDE`] 以上なら、理由の元を抜いた文を測り直して、ほかの誤りが隠れていない
//! ことを確かめる。抜くのは元だけで、ほかの字と宣言（記号・合字・見えない字・縮めた大文字など）は残す。抜いても理由つきの違いが残る文は、書体を減らす：
//! 並びの初めの 1 つだけ（[`Faces::First`]）、それでも残れば、動かない固定の 1 つ（[`Faces::Fixed`]）。そこまでしても残れば、合わない文に数える。
//!
//! 替えた字そのものに効く決まりは、その文では確かめられない（文字の種類の違う記号の後ろの、字の間など。Chrome の答えが、もとから違う）。

use super::*;

/// 理由つきの違いでも、画面でこれ以上（px）なら、測り直す。
pub(super) const WIDE: f64 = 1.0;

/// 可変の書体の軸を動かす宣言。
const MOVES: [&str; 6] =
    ["font", "font-variation-settings", "font-weight", "font-stretch", "font-style", "font-optical-sizing"];

/// 測り直す文の、書体の減らし方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Faces {
    /// 書いてあるまま
    Listed,
    /// 要素ごとに、並びの初めの 1 つだけ。その書体の持たない字は `n`
    First,
    /// どの要素でも、軸も色の表もない同じ 1 つ。その書体の持たない字は `n`
    Fixed,
}

/// 測り直す文と、もう抜いた理由。
#[derive(Debug, Clone)]
pub(super) struct Retry {
    pub s: Sample,
    pub done: Vec<Reason>,
    pub faces: Faces,
}

impl Retry {
    pub(super) fn new(s: &Sample) -> Retry {
        Retry { s: s.clone(), done: Vec::new(), faces: Faces::Listed }
    }
}

/// 理由つきの違いの、次にすること。
#[derive(Debug)]
pub(super) enum Next {
    /// 確かめ終わった（差が小さいか、並べ直しでちょうど合うと確かめてある）
    Fine,
    Again(Box<Retry>),
    /// 理由のせいだと確かめられない
    Stuck,
}

/// 測り直した数・そのうち [`Faces::Fixed`] にした数と、合わなかった文（DOM の答え・差・字の番号）。
pub(super) struct Dug {
    pub again: usize,
    pub fixed: usize,
    pub left: Vec<(Sample, DomText, f64, usize)>,
}

/// 理由 `reason` で差 `v`（ユーザー単位）のあった文 `t` に、次にすること。
pub(super) fn step(fonts: &Fonts, t: &Retry, d: &DomText, reason: Reason, v: f64) -> Result<Next, String> {
    let settled = match reason {
        Reason::Matrix | Reason::Edge | Reason::Neighbor => true,
        // 違いの大きさを、量では決めていない
        Reason::Shifted | Reason::Pulled | Reason::Renumbered | Reason::Veiled | Reason::Foreign => false,
        Reason::Varied | Reason::Halved | Reason::Fallback | Reason::Colored | Reason::Adjusted => {
            v * on_screen(t.s.matrix) < WIDE
        }
    };
    if settled {
        return Ok(Next::Fine);
    }
    let named = |s: Sample| Sample { name: format!("{}（{reason:?} の元を抜いた形）", t.s.name), ..s };
    let again = |s: Sample, done: &[Reason], faces| {
        let done = [&t.done[..], done].concat();
        Ok(Next::Again(Box::new(Retry { s: named(s), done, faces })))
    };
    let now = t.s.svg();
    if !t.done.contains(&reason) {
        let (s, faces) = without(fonts, t, d, reason)?;
        if s.svg() != now && !s.walk()?.chars.is_empty() {
            return again(s, &[reason], faces);
        }
    }
    for faces in [Faces::First, Faces::Fixed] {
        if faces > t.faces {
            let s = fewer(fonts, &t.s, faces)?;
            if s.svg() != now {
                return again(s, &[], faces);
            }
        }
    }
    Ok(Next::Stuck)
}

/// 文を Chrome で測る口（試験では、代わりのもの）。
type Measure<'a> = dyn FnMut(&[&Sample]) -> Result<Vec<DomText>, String> + 'a;

/// 文 `todo` を、合うか、差が小さくなるか、合わないと分かるまで測り直す。
pub(super) fn dig(fonts: &Fonts, mut todo: Vec<Retry>, measure: &mut Measure<'_>) -> Result<Dug, String> {
    let mut out = Dug { again: 0, fixed: 0, left: Vec::new() };
    while !todo.is_empty() {
        out.again += todo.len();
        out.fixed += todo.iter().filter(|t| t.faces == Faces::Fixed).count();
        let texts = measure(&todo.iter().map(|t| &t.s).collect::<Vec<_>>())?;
        for (t, d) in std::mem::take(&mut todo).into_iter().zip(texts) {
            let (v, at) = match judge(fonts, &t.s, &d)? {
                Verdict::Bad(v, at) => (v, at),
                Verdict::Near(_, Sides::Outside(v)) => (v, 0),
                Verdict::Near(..) => continue,
                Verdict::Known(r, v) => match step(fonts, &t, &d, r, v)? {
                    Next::Fine => continue,
                    Next::Again(next) => {
                        todo.push(*next);
                        continue;
                    }
                    Next::Stuck => (v, 0),
                },
            };
            out.left.push((t.s, d, v, at));
        }
    }
    Ok(out)
}

/// `reason` の起きる元だけを抜いた文（抜くものがなければ、同じ文）と、その書体の減らし方。
fn without(fonts: &Fonts, t: &Retry, d: &DomText, reason: Reason) -> Result<(Sample, Faces), String> {
    let s = &t.s;
    let mut out = s.clone();
    let to_n = |out: &mut Sample, w: &Walked, cells: &[TextCell]| {
        change_chars(&mut out.root, w, cells.iter().flat_map(|c| c.chars[0]..c.chars[1]), Some('n'));
    };
    let system = fonts.kinds.is_empty();
    match reason {
        Reason::Matrix | Reason::Edge | Reason::Neighbor => {}
        Reason::Shifted | Reason::Pulled | Reason::Renumbered => out = relieve(fonts, out)?,
        // 見えない字は残し、その前の、縮めた大文字にする小文字を、縮まない数字に替える。主な書体が持たない字の後ろのものは、書体を減らせば、
        // 違いの元がなくなる
        Reason::Veiled => {
            let w = s.walk()?;
            let before = |i: usize| (0..i).rev().find(|&k| !is_veil(w.chars[k])).filter(|&k| shrinks(&w, k));
            let found = (0..w.chars.len()).filter(|&i| is_veil(w.chars[i])).filter_map(before);
            let found: Vec<u32> = found.map(|i| i as u32).collect();
            if found.is_empty() && t.faces == Faces::Listed {
                return Ok((fewer(fonts, s, Faces::First)?, Faces::First));
            }
            change_chars(&mut out.root, &w, found.into_iter(), Some('1'));
        }
        Reason::Foreign => {
            let w = s.walk()?;
            let marks = foreign(&w);
            change_chars(&mut out.root, &w, (0..w.chars.len() as u32).filter(|&i| marks[i as usize]), Some('n'));
        }
        // 倍率は残し、違いの元（2 つ目からの書体と、合成するかどうかの変わる太さ）を抜く
        Reason::Adjusted => {
            each(&mut out.root, &|e| e.css.retain(|c| c.0 != "font-weight"));
            let faces = t.faces.max(Faces::First);
            return Ok((if t.faces == faces { out } else { fewer(fonts, &out, faces)? }, faces));
        }
        // 軸を既定の値に戻す（`system-ui` の `opsz` の既定は 28 で、書かなければ文字の大きさになる）
        Reason::Varied => {
            each(&mut out.root, &|e| e.css.retain(|c| !MOVES.contains(&c.0.as_str())));
            let fixed = [("font-optical-sizing", "none"), ("font-variation-settings", "'opsz' 28")];
            let (name, value) = fixed[usize::from(system)];
            out.root.declare(name, value);
        }
        Reason::Halved => {
            let w = s.walk()?;
            let mut cells = lay(fonts, &w, s.matrix)?;
            cells.retain(|c| c.offset[0] != 0.0);
            to_n(&mut out, &w, &cells);
            no_pairs(&mut out.root);
        }
        // 画面の px を、0.01 px と 1/64 px の両方の倍数にする（少し足した分は、0.01 px への切り捨てで消える）
        Reason::Colored => {
            let scale = own_scale(s);
            let whole = |v: f64| ((v * scale * 4.0).round() / 4.0).max(0.25) / scale * (1.0 + 1e-6);
            out.root.size = Some(out.root.size.unwrap_or(16.0));
            each(&mut out.root, &|e| {
                e.size = e.size.map(|v| if v == 0.0 { v } else { whole(v) });
                e.css.retain(|c| c.0 != "font-size-adjust");
            });
        }
        Reason::Fallback => {
            let w = s.walk()?;
            let mut cells = lay(fonts, &w, s.matrix)?;
            let (ours, theirs) = font_names_of(fonts, &cells, d);
            cells.retain(|c| ours.difference(&theirs).any(|n| *n == fonts.names[c.face as usize]));
            to_n(&mut out, &w, &cells);
        }
    }
    Ok((out, t.faces))
}

/// カーニングを切る。
fn no_pairs(root: &mut Elem) {
    let pairs = |c: &(String, String)| c.0 == "font-feature-settings" && c.1.contains("kern");
    each(root, &|e| e.css.retain(|c| c.0 != "font-kerning" && !pairs(c)));
    root.declare("font-kerning", "none");
}

/// 書体を減らした文。減らした書体の持たない字は `n` に替え、ほかの字・節・位置の指定・宣言は残す。
fn fewer(fonts: &Fonts, s: &Sample, faces: Faces) -> Result<Sample, String> {
    let mut out = s.clone();
    if faces == Faces::Fixed {
        let system = fonts.kinds.is_empty();
        each(&mut out.root, &|e| {
            (e.families, e.face) = (None, None);
            e.css.retain(|c| !MOVES.contains(&c.0.as_str()));
        });
        out.root.families = Some(if system { "Helvetica" } else { "'Noto Sans'" }.into());
        // Helvetica は、奇数の組の値を持つ
        if system {
            no_pairs(&mut out.root);
        }
    } else {
        each(&mut out.root, &|e| {
            if let Some((first, _)) = e.families.as_ref().and_then(|f| f.split_once(',')) {
                e.families = Some(first.trim_end().into());
            }
        });
    }
    // 要素ごとの書体は、`n` を描く書体で分かる
    let w = out.walk()?;
    let mut plain = out.clone();
    change_chars(&mut plain.root, &w, 0..w.chars.len() as u32, Some('n'));
    let (cells, mains) = (lay(fonts, &w, out.matrix)?, lay(fonts, &plain.walk()?, out.matrix)?);
    let main = |i: u32| mains.iter().find(|c| (c.chars[0]..c.chars[1]).contains(&i)).map(|c| c.face);
    let foreign = cells.iter().filter(|c| c.missing || main(c.chars[0]) != Some(c.face));
    change_chars(&mut out.root, &w, foreign.flat_map(|c| c.chars[0]..c.chars[1]), Some('n'));
    Ok(out)
}
