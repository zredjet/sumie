//! 送りの当てはめ：送りの幅だけが違うという理由（書体の違い・大きさと送りの丸め方の違い）の文で、違ってよいまとまりの幅を、Chrome の答えから逆に
//! 求めて入れ、同じ文のまま並べ直して、全部の字が合うかを見る。幅のほかの決まり（切れ目・ずらし・回転・寄せ・`textLength`・節と書体の境）は、違う幅
//! から全部決まるので、間違っていれば、ここで残る。
//!
//! 見えないもの：違ってよいまとまりの幅そのものに効く決まり（そこに足す字の間など）と、Chrome の答えから幅が決まらない文（[`Fit::Unsure`]）。
//! こちらは、元を抜いた文の測り直し（[`super::retest`]）で見る。

use super::retest::unadjusted;
use super::*;

/// 横の伸びを求め直す回数の上限（2 回の並べ直しで 1 回）。
const ROUNDS: usize = 40;

/// 送りの幅が Chrome と違ってよい量（ユーザー単位）：まとまりの頭の字ごと。
pub(super) type Limits = BTreeMap<u32, f64>;

/// 当てはめの答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fit {
    /// 幅のほかは、全部合う
    Good,
    /// Chrome の答えからは幅が決まらず、合うとも合わないともいえない：いくらでも違ってよい字だけのかけらの送りが負で、答えが点になる・伸びが
    /// 動き続ける・残った差が、当てはめたまとまりの数だけ積もった半目盛りより小さい
    Unsure,
    /// 幅のほかの所が合わない
    Bad,
}

/// 違ってよいまとまりの幅を Chrome の答えに当てはめて並べ直すと、`near` より小さい差で合うか。
///
/// `spacingAndGlyphs` の伸びは幅の和で決まり、幅は伸びで割って求めるので、伸びが動かなくなるまで繰り返す。そのまま繰り返すと、動かない幅が少ない
/// 要素では遅いか離れていくので、2 回の並べ直しから行き先を推し量る（エイトケンの加速）。全部の字の幅が違ってよい要素では、幅からは伸びが決まらない
/// ので、`font-size-adjust` を抜いて並べた伸び（Chrome が代わりの書体に使う大きさ）からも始める。
pub(super) fn fits(
    fonts: &Fonts,
    s: &Sample,
    d: &DomText,
    matrix: [f64; 4],
    limits: &Limits,
    near: f64,
) -> Result<Fit, String> {
    let w = &s.walk()?;
    let base = lay(fonts, w, matrix)?;
    let plain = lay(fonts, &unadjusted(s).walk()?, matrix)?;
    let plain = if plain.len() == base.len() { plain } else { base.clone() };
    let (mut unsure, mut least) = (false, f64::INFINITY);
    // 1 字だけのかけらの幅の正負は、答えからは分からないので、どちらの並べ方の正負も、全部が正のも試す
    let positive: Vec<TextCell> = base.iter().map(|c| TextCell { from: 0.0, to: 0.0, ..*c }).collect();
    for (start, signs) in [(&base, &base), (&plain, &plain), (&base, &positive)] {
        let mut settled = false;
        let mut now: Vec<f64> = start.iter().map(|c| c.stretch).collect();
        for _ in 0..ROUNDS {
            let mut path = [now.clone(), Vec::new(), Vec::new()];
            for i in 1..3 {
                let (added, blind) = refit([&base, &plain, signs], &path[i - 1], w, d, limits);
                unsure |= blind;
                let cells = lay_with(fonts, w, matrix, &added)?;
                let v = worst(&cells, w, d, Look::Strict, 0.0).0;
                if v < near {
                    return Ok(Fit::Good);
                }
                least = least.min(v);
                path[i] = cells.iter().map(|c| c.stretch).collect();
            }
            let [a, b, c] = &path;
            let next = a.iter().zip(b).zip(c).map(|((&a, &b), &c)| {
                let bend = c - 2.0 * b + a;
                let far = a - (b - a) * (b - a) / bend;
                if bend.abs() > 1e-12 && far.is_finite() && far > 0.0 { far } else { c }
            });
            let next: Vec<f64> = next.collect();
            settled = next.iter().zip(&now).all(|(a, b)| (a - b).abs() <= 1e-9 * b.abs());
            if settled {
                break;
            }
            now = next;
        }
        unsure |= !settled;
    }
    // まとまり 1 つの幅は、Chrome の答えの半目盛りの内でしか決まらない
    let free = base.iter().filter(|c| limits.get(&c.chars[0]).is_some_and(|&l| l > 0.0));
    unsure |= least < near + free.map(|c| 0.5 / 64.0 / c.scale * c.stretch.max(1.0)).sum::<f64>();
    Ok(if unsure { Fit::Unsure } else { Fit::Bad })
}

/// 伸びが `stretches` のとき、まとまりの終わりを Chrome の答えに合わせるのに足す長さ。違ってよい量は、かけらの頭から積もる。いくらでも違ってよい
/// まとまりは、自分の幅だけを合わせる（手前のずれを吸わない）。幅の見えないものは、同じ書体の見える字から推し量る：字の大きさだけが違うなら、幅は、
/// いまの幅と `plain`（`font-size-adjust` を抜いて並べたもの）の幅の間の、同じ割合の所にある。1 字だけのかけらの幅の正負は、
/// `signs` の並べ方と同じとみる。幅の見えないものがあったかも返す。
fn refit(
    [cells, plain, signs]: [&Vec<TextCell>; 3],
    stretches: &[f64],
    w: &Walked,
    d: &DomText,
    limits: &Limits,
) -> (Vec<(u32, f64)>, bool) {
    let place = |at: &mut usize, c: &char| Some(std::mem::replace(at, *at + c.len_utf16()));
    let units: Vec<usize> = w.chars.iter().scan(0, place).collect();
    let ends = |c: &TextCell| [c.chars[0], c.chars[1] - 1].map(|i| &d.chars[units[i as usize]]);
    let wide = |no: usize| cells[no].to - cells[no].from;
    let gap = |no: usize| plain[no].to - plain[no].from - wide(no);
    let mut out: Vec<(u32, f64)> = Vec::new();
    // 書体と大きさごとの、割合の和と数・幅の見えないまとまり
    let mut parts: BTreeMap<(u32, u64), (f64, f64)> = BTreeMap::new();
    let mut dots = Vec::new();
    let kind = |c: &TextCell| (c.face, c.px.to_bits());
    let (mut head, mut at, mut left) = ([0.0; 2], 0.0, 0.0);
    for (no, (c, stretch)) in cells.iter().zip(stretches).enumerate() {
        let [first, last] = ends(c);
        if c.head {
            // かけらの頭の字の幅が負なら、Chrome の答えの左右は入れ替わっている：次の字につながる方の端が、字の終わり
            let next = cells.get(no + 1).filter(|n| !n.head).map(ends);
            let near = |p: [f64; 2]| {
                let far = |q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
                next.map_or(0.0, |[a, b]| far(a.start).min(far(b.end)))
            };
            let back = if next.is_some() { near(first.start) < near(last.end) } else { signs[no].to < signs[no].from };
            (head, at, left) = (if back { last.end } else { first.start }, 0.0, 0.0);
        }
        let limit = limits.get(&c.chars[0]).copied().unwrap_or(0.0);
        let (sin, cos) = c.rotate.to_radians().sin_cos();
        let along = |p: [f64; 2]| match (cos * stretch).abs() >= sin.abs() {
            true => (p[0] - head[0]) / (stretch * cos),
            false => (p[1] - head[1]) / sin,
        };
        // 送りの端は、Chrome の答えの 1 目盛りの内のどこか。負の幅では左右が入れ替わり（Chrome の答えの、いまの所に近い端で見分ける。正か負かが
        // sumie と違うことがある）、1 字だけのかけらでは、点の答えになって見えない
        let half = 0.5 / 64.0 / c.scale;
        let (start, end) = (along(first.start), along(last.end));
        let back = (end - at).abs() < (start - at).abs();
        let (from, to) = if back { (end - half, start + half) } else { (start + half, end - half) };
        let own = wide(no);
        let by = match () {
            () if c.tail || c.glyphs == 0 || limit == 0.0 => 0.0,
            () if c.head && c.last && first.start == last.end => {
                if !limit.is_finite() {
                    dots.push(no);
                }
                0.0
            }
            () if limit.is_finite() => {
                left += limit;
                let short = to - (at + own);
                let by = if short.abs() <= half { 0.0 } else { short.clamp(-left, left) };
                left -= by.abs();
                by
            }
            // 始まりの 1 目盛りの違いは、ずれではない
            () => {
                let by = to - own - if (from - at).abs() <= 3.0 * half { at } else { from };
                if gap(no).abs() > 8.0 * half && by.is_finite() {
                    let sum = parts.entry(kind(c)).or_default();
                    *sum = (sum.0 + by / gap(no), sum.1 + 1.0);
                }
                by
            }
        };
        if by != 0.0 && by.is_finite() {
            out.push((c.chars[0], by));
            at += by;
        }
        at += own;
    }
    for &no in &dots {
        if let Some((sum, count)) = parts.get(&kind(&cells[no])) {
            out.push((cells[no].chars[0], gap(no) * sum / count));
        }
    }
    (out, !dots.is_empty())
}
