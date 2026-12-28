//! 理由つきの違いの測り直し：理由（[`Reason`]）で許した差が画面で [`WIDE`] 以上なら、理由の元を抜いた文を測り直して、ほかの誤りが隠れていない
//! ことを確かめる。元が 2 つ重なって起きる理由（代わりの書体と `font-size-adjust` など）では、片方だけを抜いた文をそれぞれ測り、全部が合ってはじめて
//! 認める（[`ways`]）。1 つの文で両方を抜くと、残した方にかかる決まりの間違いまで消えるため。ほかの字と宣言は残す。
//!
//! 抜き方がないか、抜いた文に同じ理由がまた出たら、書体を減らす：並びの初めの 1 つだけ（[`Faces::First`]）、それでも残れば、動かない固定の 1 つ
//! （[`Faces::Fixed`]）。書体の境の決まりはここで消えるので、その数を印字する。そこまでしても残れば、合わない文に数える。
//!
//! 元そのものに効く決まりは、その文では確かめられない（文字の種類の違う記号の後ろの字の間など。Chrome の答えが、もとから違う）。

use super::*;

/// 理由つきの違いでも、画面でこれ以上（px）なら、測り直す。
pub(super) const WIDE: f64 = 1.0;

/// 可変の書体の軸を動かす宣言（`font` は、大きさ・書体の並び・`small-caps` だけを残す：[`still`]）。
const MOVES: [&str; 5] =
    ["font-variation-settings", "font-weight", "font-stretch", "font-style", "font-optical-sizing"];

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

/// 測り直す文と、もう元を抜いた理由。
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
    /// この全部が合えば、認める
    Again(Vec<Retry>),
    /// 理由のせいだと確かめられない
    Stuck,
}

/// 測り直した文の名前・そのうち [`Faces::First`] と [`Faces::Fixed`] にした数と、合わなかった文（DOM の答え・差・字の番号）。
pub(super) struct Dug {
    pub again: Vec<String>,
    pub fewer: [usize; 2],
    pub left: Vec<(Sample, DomText, f64, usize)>,
}

/// 理由 `reason` で差 `v`（ユーザー単位）のあった文 `t` に、次にすること。
pub(super) fn step(fonts: &Fonts, t: &Retry, d: &DomText, reason: Reason, v: f64) -> Result<Next, String> {
    let small = v * on_screen(t.s.matrix) < WIDE;
    let settled = match reason {
        Reason::Edge | Reason::Neighbor => true,
        // 違いの大きさを、量では決めていない
        Reason::Pulled | Reason::Renumbered | Reason::Veiled | Reason::Foreign | Reason::Crowded => false,
        // 残りを 1 字にした文では、切り上げが増えるだけ
        Reason::Shifted => small && t.done.contains(&reason) && bares(fonts, &t.s)? < 2,
        Reason::Matrix | Reason::Varied | Reason::Halved | Reason::Colored => small,
        // 書体の違いだけを見て、量は見ていない。元を抜いてもまだ出るなら、小さくなった別の誤りかもしれない
        Reason::Fallback | Reason::Adjusted => small && t.done.is_empty(),
    };
    if settled {
        return Ok(Next::Fine);
    }
    let now = t.s.svg();
    let mut next: Vec<Retry> = Vec::new();
    // 元を抜いた文に同じ理由がまた出ても、ほかの抜き方には進まない：進むと、この文で残して確かめるはずのものまで消える
    let ways = if t.done.contains(&reason) { Vec::new() } else { ways(fonts, t, d, reason)? };
    for (no, (s, faces)) in ways.into_iter().enumerate() {
        let new = |svg: String| svg != now && next.iter().all(|n| n.s.svg() != svg);
        if new(s.svg()) && !s.walk()?.chars.is_empty() {
            let s = Sample { name: format!("{}（{reason:?} の元を抜いた形 {}）", t.s.name, no + 1), ..s };
            next.push(Retry { s, done: [&t.done[..], &[reason]].concat(), faces });
        }
    }
    if !next.is_empty() {
        return Ok(Next::Again(next));
    }
    for faces in [Faces::First, Faces::Fixed] {
        if faces > t.faces {
            let s = fewer(fonts, &t.s, faces)?;
            if s.svg() != now {
                let s = Sample { name: format!("{}（書体を {faces:?} にした形）", t.s.name), ..s };
                return Ok(Next::Again(vec![Retry { s, done: t.done.clone(), faces }]));
            }
        }
    }
    Ok(Next::Stuck)
}

/// 文を Chrome で測る口（試験では、代わりのもの）。
type Measure<'a> = dyn FnMut(&[&Sample]) -> Result<Vec<DomText>, String> + 'a;

/// 文 `todo` を、合うか、差が小さくなるか、合わないと分かるまで測り直す。
pub(super) fn dig(fonts: &Fonts, mut todo: Vec<Retry>, measure: &mut Measure<'_>) -> Result<Dug, String> {
    let mut out = Dug { again: Vec::new(), fewer: [0; 2], left: Vec::new() };
    // 違う抜き方で同じ文になったものは、1 度だけ測る
    let mut seen: BTreeSet<String> = BTreeSet::new();
    loop {
        todo.retain(|t| seen.insert(t.s.svg()));
        if todo.is_empty() {
            return Ok(out);
        }
        out.again.extend(todo.iter().map(|t| t.s.name.clone()));
        for (n, faces) in out.fewer.iter_mut().zip([Faces::First, Faces::Fixed]) {
            *n += todo.iter().filter(|t| t.faces == faces).count();
        }
        let texts = measure(&todo.iter().map(|t| &t.s).collect::<Vec<_>>())?;
        for (t, d) in std::mem::take(&mut todo).into_iter().zip(texts) {
            let (v, at) = match judge(fonts, &t.s, &d)? {
                Verdict::Bad(v, at) => (v, at),
                Verdict::Near(_, Sides::Outside(v)) => (v, 0),
                Verdict::Near(..) => continue,
                Verdict::Known(r, v) => match step(fonts, &t, &d, r, v)? {
                    Next::Fine => continue,
                    Next::Again(next) => {
                        todo.extend(next);
                        continue;
                    }
                    Next::Stuck => (v, 0),
                },
            };
            out.left.push((t.s, d, v, at));
        }
    }
}

/// `reason` の起きる元を 1 つずつ抜いた文の並びと、その書体の減らし方（抜くものがなければ、同じ文）。
fn ways(fonts: &Fonts, t: &Retry, d: &DomText, reason: Reason) -> Result<Vec<(Sample, Faces)>, String> {
    let (s, w) = (&t.s, t.s.walk()?);
    let system = fonts.kinds.is_empty();
    let made = |change: &dyn Fn(&mut Elem)| {
        let mut out = s.clone();
        change(&mut out.root);
        out
    };
    let to_n = |cells: &[TextCell]| {
        made(&|e| change_chars(e, &w, cells.iter().flat_map(|c| c.chars[0]..c.chars[1]), Some('n')))
    };
    let cells = lay(fonts, &w, s.matrix)?;
    let only = |keep: &dyn Fn(&TextCell) -> bool| cells.iter().filter(|c| keep(c)).copied().collect::<Vec<_>>();
    let first =
        |s: &Sample| Ok::<_, String>(if t.faces < Faces::First { fewer(fonts, s, Faces::First)? } else { s.clone() });
    let least = t.faces.max(Faces::First);
    Ok(match reason {
        Reason::Edge | Reason::Neighbor => Vec::new(),
        // 倍率を、近くの、どう読んでも同じ数だけのものにした文と、1 倍にした文
        Reason::Matrix => {
            let steady = |v: f64| {
                let near = (0..64).flat_map(|k| [k, -k]).map(|k| ((v * 64.0).round() + f64::from(k)) / 64.0);
                near.into_iter().find(|&v| chrome_number(v) == v).unwrap_or(v.round())
            };
            let of = |matrix| Sample { matrix, transform: None, ..s.clone() };
            vec![(of(s.matrix.map(steady)), t.faces), (of([1.0, 0.0, 0.0, 1.0]), t.faces)]
        }
        // 残りを抜いた文と、残りを 1 字だけにした文（切れ目が消えないので、切り過ぎも切り足りないのも見える）
        Reason::Shifted => {
            let mut out = vec![(relieve(fonts, s.clone())?, t.faces)];
            for matrix in [s.matrix, chrome_matrix(s)] {
                let mut lone = s.clone();
                drop_chars(&mut lone.root, &w, extra(&lay(fonts, &w, matrix)?, &w).into_iter());
                out.push((lone, t.faces));
            }
            out
        }
        // 記号を抜いた文
        Reason::Crowded => vec![(made(&|e| drop_chars(e, &w, crowded(&cells, &w).into_iter())), t.faces)],
        // 残りを抜いた文と、残りはそのままで、すぐ後ろの区切りの替わり目をなくした文
        Reason::Renumbered => {
            let mut after = Vec::new();
            for matrix in [s.matrix, chrome_matrix(s)] {
                let cells = lay(fonts, &w, matrix)?;
                let on = renumbered(&cells);
                after.extend(cells.iter().zip(on).filter(|(c, on)| *on && !c.tail).map(|(c, _)| *c));
            }
            vec![(relieve(fonts, s.clone())?, t.faces), (to_n(&after), t.faces)]
        }
        // 残りを抜いた文と、残りはそのままで、きっかけを抜いた文
        Reason::Pulled => {
            let mut out = vec![(relieve(fonts, s.clone())?, t.faces)];
            for matrix in [s.matrix, chrome_matrix(s)] {
                out.extend(calmed(s, &w, &lay(fonts, &w, matrix)?).into_iter().map(|s| (s, t.faces)));
            }
            out
        }
        // 前の字を、縮まない数字か、主な書体の字に替えた文（見えない字は残す）と、見えない字を抜いた文と、字は全部残して、見えない字の前後で切れる
        // もの（カーニングと合字）を切った文
        Reason::Veiled => {
            let before = |i: usize| (0..i).rev().find(|&k| !is_veil(w.chars[k])).filter(|&k| shrinks(&w, k));
            let veils: Vec<u32> = (0..w.chars.len()).filter(|&i| is_veil(w.chars[i])).map(|i| i as u32).collect();
            let small: Vec<u32> = veils.iter().filter_map(|&i| before(i as usize)).map(|i| i as u32).collect();
            let plain = match small.is_empty() {
                true => (first(s)?, least),
                false => (made(&|e| change_chars(e, &w, small.iter().copied(), Some('1'))), t.faces),
            };
            vec![plain, (made(&|e| drop_chars(e, &w, veils.iter().copied())), t.faces), (made(&no_joins), t.faces)]
        }
        Reason::Foreign => {
            let marks = foreign(&w);
            let found = || (0..w.chars.len() as u32).filter(|&i| marks[i as usize]);
            vec![(made(&|e| change_chars(e, &w, found(), Some('n'))), t.faces)]
        }
        // 倍率を残して、2 つ目からの書体と、軸の値と、合成するかどうかの変わる太さを抜いた文と、書体を残して、倍率を抜いた文。初めの文が元と
        // 同じなら（初めの書体が、色の表か、自動で動く `opsz` を持つ）、倍率の残る文がなくなるので、書体を固定する
        Reason::Adjusted => {
            let light = made(&|e| each(e, &still));
            let mut kept = (first(&light)?, least);
            if kept.0.svg() == s.svg() {
                kept = (fewer(fonts, &light, Faces::Fixed)?, Faces::Fixed);
            }
            vec![kept, (unadjusted(s), t.faces)]
        }
        // 軸を既定の値に戻す（`system-ui` の `opsz` の既定は 28 で、書かなければ文字の大きさになる）
        Reason::Varied => {
            let fixed = [("font-optical-sizing", "none"), ("font-variation-settings", "'opsz' 28")];
            let (name, value) = fixed[usize::from(system)];
            let default = |e: &mut Elem| {
                each(e, &still);
                e.declare(name, value);
            };
            vec![(made(&default), t.faces)]
        }
        Reason::Halved => {
            let mut out = to_n(&only(&|c| c.offset[0] != 0.0));
            no_pairs(&mut out.root);
            vec![(out, t.faces)]
        }
        // 画面の px を、0.01 px と 1/64 px の両方の倍数にした文（少し足した分は、0.01 px への切り捨てで消える。倍率も抜く）と、色の表を持つ書体の字を
        // 抜いた文
        Reason::Colored => {
            let scale = own_scale(s);
            let whole = |v: f64| ((v * scale * 4.0).round() / 4.0).max(0.25) / scale * (1.0 + 1e-6);
            let mut out = unadjusted(s);
            out.root.size = Some(out.root.size.unwrap_or(16.0));
            each(&mut out.root, &|e| e.size = e.size.map(|v| if v == 0.0 { v } else { whole(v) }));
            vec![(out, t.faces), (to_n(&only(&|c| fonts.colored(c))), t.faces)]
        }
        Reason::Fallback => {
            let found = replaced(fonts, s, &w, d, &cells)?;
            vec![(to_n(&found), t.faces)]
        }
    })
}

/// 軸を動かす宣言を抜く（`font` の `small-caps` は残す）。
pub(super) fn still(e: &mut Elem) {
    e.css.retain(|c| !MOVES.contains(&c.0.as_str()));
    for (_, font) in e.css.iter_mut().filter(|c| c.0 == "font") {
        if let Some([before, size, list]) = font_parts(font) {
            let small = if before.split_ascii_whitespace().any(|v| v == "small-caps") { "small-caps " } else { "" };
            *font = format!("{small}{size} {list}");
        }
    }
}

/// 書体の並び（`font-family` の属性と宣言・まとめて書く `font`）を替える。
fn relist(e: &mut Elem, change: &dyn Fn(&str) -> String) {
    let css = e.css.iter_mut().filter(|c| c.0 == "font-family").map(|c| &mut c.1);
    for list in e.families.iter_mut().chain(css) {
        *list = change(list);
    }
    for (_, font) in e.css.iter_mut().filter(|c| c.0 == "font") {
        if let Some([before, size, list]) = font_parts(font) {
            *font = format!("{before} {size} {}", change(list)).trim_start().into();
        }
    }
}

/// `font-size-adjust` を抜いた文。
pub(super) fn unadjusted(s: &Sample) -> Sample {
    let mut out = s.clone();
    each(&mut out.root, &|e| e.css.retain(|c| c.0 != "font-size-adjust"));
    out
}

/// 節の境をまたいだまとまりの残りは残して、[`Reason::Pulled`] のきっかけを抜いた文：残りの後ろの、自分だけのまとまりになった付く字を抜き、負の間を
/// 正に、`spacingAndGlyphs` の入れ子を外の 1 つだけにする。残りが 2 字以上なら、残りを 1 字にした文も。`spacing` の `textLength` が残りの後ろまで
/// あるときは、初めの文からは、それも抜く。
fn calmed(s: &Sample, w: &Walked, cells: &[TextCell]) -> Vec<Sample> {
    let bare = bare_chars(cells);
    let Some(&first) = bare.first() else { return Vec::new() };
    let mut out = s.clone();
    let lone = lone_chars(cells, w, first);
    if cells.iter().any(|c| c.to < c.from) {
        each(&mut out.root, &|e| {
            (e.letter, e.word) = (e.letter.map(f64::abs), e.word.map(f64::abs));
            for c in e.css.iter_mut().filter(|c| c.0.ends_with("-spacing")) {
                c.1 = c.1.trim_start_matches('-').into();
            }
        });
    }
    outermost(&mut out.root, &mut false);
    if bare.len() < 2 {
        drop_chars(&mut out.root, w, lone.into_iter());
        return vec![out];
    }
    let (mut loose, mut single) = (out.clone(), out);
    if w.spans.iter().any(|s| !s.glyphs && s.length > 0.0 && s.to > first) {
        each(&mut loose.root, &|e| {
            if !e.glyphs {
                e.length = None;
                e.attrs.retain(|a| a.0 != "textLength");
            }
        });
    }
    drop_chars(&mut loose.root, w, lone.iter().copied());
    drop_chars(&mut single.root, w, lone.into_iter().chain(extra(cells, w)));
    vec![loose, single]
}

/// 字形のないかけらの字を 1 字だけにし、その後ろの切れ目を 32 個までにするために抜く字（切り上げが 1 回ずつ増えても、画面で半 px まで）。
pub(super) fn extra(cells: &[TextCell], w: &Walked) -> Vec<u32> {
    let bare = bare_chars(cells);
    let Some(&first) = bare.first() else { return Vec::new() };
    let mut cuts = cells.iter().filter(|c| c.head && c.chars[0] > first && !bare.contains(&c.chars[0]));
    let end = cuts.nth(32).map_or(w.chars.len() as u32, |c| c.chars[0]);
    bare.into_iter().skip(1).filter(|&i| i < end).chain(end..w.chars.len() as u32).collect()
}

/// 字形のないかけらの字の数（書いた行列と、Chrome の読み方の行列の、多い方）。
fn bares(fonts: &Fonts, s: &Sample) -> Result<usize, String> {
    let w = s.walk()?;
    let count = |matrix| Ok::<_, String>(bare_chars(&lay(fonts, &w, matrix)?).len());
    Ok(count(s.matrix)?.max(count(chrome_matrix(s))?))
}

/// 横に伸ばす `textLength` を、文書の順で初めの 1 つだけ残す。
fn outermost(e: &mut Elem, seen: &mut bool) {
    if e.glyphs && (e.length.is_some() || e.attrs.iter().any(|a| a.0 == "textLength")) {
        if *seen {
            (e.length, e.glyphs) = (None, false);
            e.attrs.retain(|a| a.0 != "textLength");
        }
        *seen = true;
    }
    for k in &mut e.kids {
        if let Kid::Elem(inner) = k {
            outermost(inner, seen);
        }
    }
}

/// カーニングを切る。
fn no_pairs(root: &mut Elem) {
    let pairs = |c: &(String, String)| c.0 == "font-feature-settings" && c.1.contains("kern");
    each(root, &|e| e.css.retain(|c| c.0 != "font-kerning" && !pairs(c)));
    root.declare("font-kerning", "none");
}

/// カーニング・合字・約物の詰めを、どの要素でも切る（書いてあるものの後ろに足すので、もう切ってある文でも、元とは違う文になる）。
fn no_joins(root: &mut Elem) {
    let joins = |c: &(String, String)| {
        c.0 == "font-feature-settings" && ["kern", "lig", "calt"].iter().any(|tag| c.1.contains(tag))
    };
    each(root, &|e| {
        e.css.retain(|c| !joins(c));
        OFF.iter().for_each(|(name, value)| e.declare(name, value));
    });
}

/// 書体を減らした文。減らした書体の持たない字は `n` に替え、ほかの字・節・位置の指定・宣言は残す。
fn fewer(fonts: &Fonts, s: &Sample, faces: Faces) -> Result<Sample, String> {
    let mut out = s.clone();
    if faces == Faces::Fixed {
        let system = fonts.kinds.is_empty();
        let fixed = if system { "Helvetica" } else { "'Noto Sans'" };
        each(&mut out.root, &|e| {
            (e.families, e.face) = (None, None);
            e.css.retain(|c| c.0 != "font-family");
            still(e);
            relist(e, &|_| fixed.into());
        });
        out.root.families = Some(fixed.into());
        // Helvetica は、奇数の組の値を持つ
        if system {
            no_pairs(&mut out.root);
        }
    } else {
        each(&mut out.root, &|e| relist(e, &|list| main_family(fonts, list).into()));
    }
    let w = out.walk()?;
    let others = others(fonts, &w, &lay(fonts, &w, out.matrix)?, &with_n(&out, &w, None)?, out.matrix)?;
    change_chars(&mut out.root, &w, others.iter().flat_map(|c| c.chars[0]..c.chars[1]), Some('n'));
    Ok(out)
}

/// 書体の並びのうち、`n` を持つ初めの 1 つ（埋め込んだ書体。`n` のない書体だけにすると、`n` に替えた字を、Chrome が渡していない書体で描く）。
fn main_family<'a>(fonts: &Fonts, list: &'a str) -> &'a str {
    let families = || list.split(',').map(str::trim);
    let own = |family: &&str| {
        let root = Elem { families: Some((*family).into()), kids: vec![node("n")], ..Elem::default() };
        let matrix = [1.0, 0.0, 0.0, 1.0];
        let s = Sample { name: String::new(), root, matrix, transform: None, precise: false, aim: None };
        let cells = s.walk().and_then(|w| lay(fonts, &w, s.matrix));
        let name = family.trim_matches(['\'', '"']);
        cells.is_ok_and(|c| fonts.kinds.get(c[0].face as usize).is_none_or(|k| k.family == name))
    };
    families().find(own).or(families().next()).unwrap_or(list)
}

/// U+FE0F の付いた字か。
fn emoji(w: &Walked, c: &TextCell) -> bool {
    w.chars[c.chars[0] as usize..c.chars[1] as usize].contains(&'\u{fe0f}')
}

/// Chrome が違う書体で描いたとみてよいまとまり：どの書体も持たない字・プロポーショナルにする全角空白・U+FE0F の付いた字（Chrome は、カラーの
/// 絵文字の書体で描く）と、要素の主な書体で描かない字のうち、その書体の字形が Chrome の方が少ないもの。
pub(super) fn replaced(
    fonts: &Fonts,
    s: &Sample,
    w: &Walked,
    d: &DomText,
    cells: &[TextCell],
) -> Result<Vec<TextCell>, String> {
    let ours = |c: &TextCell| cells.iter().filter(|x| x.face == c.face).map(|x| u64::from(x.glyphs)).sum::<u64>();
    let theirs = |c: &TextCell| {
        let own = |f: &&DomFont| is_face(f, &fonts.names[c.face as usize]);
        d.fonts.iter().filter(own).map(|f| f.glyphs).sum::<u64>()
    };
    let other: BTreeSet<u32> =
        others(fonts, w, cells, &with_n(s, w, None)?, s.matrix)?.iter().map(|c| c.chars[0]).collect();
    let odd = |c: &&TextCell| {
        c.missing || wide_space(w, c) || emoji(w, c) || other.contains(&c.chars[0]) && ours(c) > theirs(c)
    };
    Ok(cells.iter().filter(odd).copied().collect())
}

/// 要素の書体の並びに書いたどの書体でも描かないまとまり（書いた書体は、`n` を 1 つずつの書体で描いて見分ける）。
pub(super) fn unlisted(fonts: &Fonts, s: &Sample, w: &Walked, cells: &[TextCell]) -> Result<Vec<TextCell>, String> {
    let mut left = cells.to_vec();
    let mut before = String::new();
    for at in 0.. {
        let one = with_n(s, w, Some(at))?;
        // 足りない並びは終わりの 1 つのままなので、いちばん長い並びの先では、文が変わらない
        if left.is_empty() || one.svg() == before {
            break;
        }
        (left, before) = (others(fonts, w, &left, &one, s.matrix)?, one.svg());
    }
    Ok(left)
}

/// 全部の字を `n` にした文。`only` があれば、書体の並びの、その番号の 1 つ（足りなければ終わりの 1 つ）だけにする。
pub(super) fn with_n(s: &Sample, w: &Walked, only: Option<usize>) -> Result<Sample, String> {
    let mut out = s.clone();
    change_chars(&mut out.root, w, 0..w.chars.len() as u32, Some('n'));
    if let Some(at) = only {
        let one = |list: &str| {
            let names: Vec<&str> = list.split(',').map(str::trim).collect();
            names[at.min(names.len() - 1)].into()
        };
        each(&mut out.root, &|e| relist(e, &one));
    }
    Ok(out)
}

/// `cells` のうち、同じ字を `plain` で描く書体と違う書体のもの。
fn others(
    fonts: &Fonts,
    w: &Walked,
    cells: &[TextCell],
    plain: &Sample,
    matrix: [f64; 4],
) -> Result<Vec<TextCell>, String> {
    let mains = lay(fonts, &plain.walk()?, matrix)?;
    let main = |i: u32| mains.iter().find(|c| (c.chars[0]..c.chars[1]).contains(&i)).map(|c| c.face);
    let other = |c: &&TextCell| c.missing || emoji(w, c) || main(c.chars[0]) != Some(c.face);
    Ok(cells.iter().filter(other).copied().collect())
}
