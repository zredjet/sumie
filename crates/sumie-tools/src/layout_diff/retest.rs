//! 理由つきの違いの測り直し：理由（[`Reason`]）で許した差が画面で [`WIDE`] 以上なら、理由の元を抜いた文を測り直して、ほかの誤りが隠れていない
//! ことを確かめる。抜けない文（書体を全部入れ替えないといけないものなど）と、抜いても同じ理由の残る文は、組みの違いが起きない文（[`bare`]）にして、
//! 位置の規則だけを確かめる。それでも残れば、合わない文に数える。

use super::*;

/// 理由つきの違いでも、画面でこれ以上（px）なら、測り直す。
pub(super) const WIDE: f64 = 1.0;

/// 測り直す文と、もう抜いた理由・[`bare`] にしたか。
#[derive(Debug, Clone)]
pub(super) struct Retry {
    pub s: Sample,
    pub done: Vec<Reason>,
    pub bare: bool,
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

/// 測り直した数・そのうち [`bare`] にした数と、合わなかった文（DOM の答え・差・字の番号）。
pub(super) struct Dug {
    pub again: usize,
    pub bare: usize,
    pub left: Vec<(Sample, DomText, f64, usize)>,
}

/// 理由 `reason` で差 `v`（ユーザー単位）のあった文 `t` に、次にすること。
pub(super) fn step(fonts: &Fonts, t: &Retry, d: &DomText, reason: Reason, v: f64) -> Result<Next, String> {
    let settled = match reason {
        Reason::Matrix | Reason::Edge | Reason::Neighbor => true,
        // 違いの大きさを、量では決めていない
        Reason::Shifted | Reason::Pulled | Reason::Renumbered | Reason::Veiled | Reason::Foreign => false,
        Reason::Varied | Reason::Halved | Reason::Fallback | Reason::Colored | Reason::Adjusted => {
            v * matrix_scale(t.s.matrix) < WIDE
        }
    };
    if settled {
        return Ok(Next::Fine);
    }
    let named = |s: Sample| Sample { name: format!("{}（{reason:?} の元を抜いた形）", t.s.name), ..s };
    if !t.bare && !t.done.contains(&reason) {
        let s = without(fonts, &t.s, d, reason)?;
        if s.svg() != t.s.svg() && !s.walk()?.chars.is_empty() {
            let done = [&t.done[..], &[reason]].concat();
            return Ok(Next::Again(Box::new(Retry { s: named(s), done, bare: false })));
        }
    }
    let s = bare(fonts, &t.s);
    if t.bare || s.svg() == t.s.svg() {
        return Ok(Next::Stuck);
    }
    Ok(Next::Again(Box::new(Retry { s: named(s), done: t.done.clone(), bare: true })))
}

/// 文を Chrome で測る口（試験では、代わりのもの）。
type Measure<'a> = dyn FnMut(&[&Sample]) -> Result<Vec<DomText>, String> + 'a;

/// 文 `todo` を、合うか、差が小さくなるか、合わないと分かるまで測り直す。
pub(super) fn dig(fonts: &Fonts, mut todo: Vec<Retry>, measure: &mut Measure<'_>) -> Result<Dug, String> {
    let mut out = Dug { again: 0, bare: 0, left: Vec::new() };
    while !todo.is_empty() {
        out.again += todo.len();
        out.bare += todo.iter().filter(|t| t.bare).count();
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

/// `reason` の起きる元だけを抜いた文（抜くものがなければ、同じ文）。
fn without(fonts: &Fonts, s: &Sample, d: &DomText, reason: Reason) -> Result<Sample, String> {
    let mut out = s.clone();
    let system = fonts.kinds.is_empty();
    match reason {
        Reason::Matrix | Reason::Edge | Reason::Neighbor => {}
        Reason::Shifted | Reason::Pulled | Reason::Renumbered => return relieve(fonts, out),
        Reason::Veiled => each(&mut out.root, &|e| {
            for k in &mut e.kids {
                if let Kid::Text(t) = k {
                    t.retain(|c| !matches!(c, '\u{200b}' | '\u{200c}'));
                }
            }
        }),
        Reason::Foreign => {
            let w = s.walk()?;
            let marks = foreign(&w);
            drop_chars(&mut out.root, &w, (0..w.chars.len() as u32).filter(|&i| marks[i as usize]));
        }
        Reason::Adjusted => each(&mut out.root, &|e| e.css.retain(|c| c.0 != "font-size-adjust")),
        // 軸を既定の値に戻す（`system-ui` の `opsz` の既定は 28 で、書かなければ文字の大きさになる）
        Reason::Varied => {
            const MOVES: [&str; 6] =
                ["font", "font-variation-settings", "font-weight", "font-stretch", "font-style", "font-optical-sizing"];
            each(&mut out.root, &|e| e.css.retain(|c| !MOVES.contains(&c.0.as_str())));
            let fixed = [("font-optical-sizing", "none"), ("font-variation-settings", "'opsz' 28")];
            let (name, value) = fixed[usize::from(system)];
            out.root.declare(name, value);
        }
        Reason::Halved => {
            let w = s.walk()?;
            let mut cells = lay(fonts, &w, s.matrix)?;
            cells.retain(|c| c.offset[0] != 0.0);
            drop_cells(&mut out.root, &w, &cells);
            let pairs = |c: &(String, String)| c.0 == "font-feature-settings" && c.1.contains("kern");
            each(&mut out.root, &|e| e.css.retain(|c| c.0 != "font-kerning" && !pairs(c)));
            out.root.declare("font-kerning", "none");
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
            drop_cells(&mut out.root, &w, &cells);
        }
    }
    Ok(out)
}

/// 組みの違いが起きない文：空白のほかの字を全部 `n` に、書体を固定の 1 つにして、組みに効く宣言を抜いたもの。字と節の数・位置の指定・大きさ・間・
/// 寄せ・`textLength`・変形はそのまま残る。
fn bare(fonts: &Fonts, s: &Sample) -> Sample {
    const KEPT: [&str; 5] = ["font-size", "letter-spacing", "word-spacing", "white-space", "text-rendering"];
    let mut out = s.clone();
    each(&mut out.root, &|e| {
        (e.families, e.face, e.language) = (None, None, None);
        e.css.retain(|c| KEPT.contains(&c.0.as_str()));
        for k in &mut e.kids {
            if let Kid::Text(t) = k {
                *t = t.chars().map(|c| if c == ' ' { c } else { 'n' }).collect();
            }
        }
    });
    out.root.families = Some(if fonts.kinds.is_empty() { "Helvetica" } else { "'Noto Sans'" }.into());
    out.root.declare("font-kerning", "none");
    out
}
