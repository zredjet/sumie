//! 送りの当てはめ：送りの幅だけが違うという理由（書体の違い・大きさと送りの丸め方の違い）の文で、違ってよいまとまりの幅を、Chrome の答えから逆に
//! 求めて入れ、同じ文のまま並べ直して、全部の字が合うかを見る。幅のほかの決まり（切れ目・ずらし・回転・寄せ・`textLength`・節と書体の境）は、違う幅
//! から全部決まるので、間違っていれば、ここで残る。
//!
//! 見えないもの：違ってよいまとまりの幅そのものに効く決まり（そこに足す字の間など）と、Chrome の答えから幅が決まらない文（[`Fit::Unsure`]）。
//! こちらは、元を抜いた文の測り直し（[`super::retest`]）で見る。

use super::*;

/// 横の伸びを求め直す回数の上限。
const ROUNDS: usize = 40;

/// 送りの幅が Chrome と違ってよい量（ユーザー単位）：まとまりの頭の字ごと。
pub(super) type Limits = BTreeMap<u32, f64>;

/// 当てはめの答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fit {
    /// 幅のほかは、全部合う
    Good,
    /// Chrome の答えからは幅が決まらず、合うとも合わないともいえない：いくらでも違ってよい字だけのかけらの送りが負で、答えが点になるか、伸びが
    /// 見えない（[`hidden`]）
    Unsure,
    /// 幅のほかの所が合わない
    Bad,
}

/// 違ってよいまとまりの幅を Chrome の答えに当てはめて並べ直すと、`near` より小さい差で合うか。
///
/// `spacingAndGlyphs` の伸びは幅の和で決まり、幅は伸びで割って求めるので、伸びが動かなくなるまで繰り返す。動かない幅の和が小さい要素では、
/// 並べ方の伸びから始めると遅いか離れていくので、答えから直に読んだ伸び（[`read_off`]）から始める。幅に依らない所（[`fixed`]）が違えば、
/// 当てはめるまでもなく合わない。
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
    // 右から左の字のある文は、当てはめない
    if base.iter().any(|c| c.level != 0) {
        return Ok(Fit::Unsure);
    }
    if fixed(&base, w, d, limits) >= near {
        return Ok(Fit::Bad);
    }
    let mut unsure = hidden(&base, w, limits);
    // 2 字以上の 1 まとまりだけのかけらでは、幅の正負が答えから分からないので、sumie の並べ方の正負も、全部が正のも試す
    let positive: Vec<TextCell> = base.iter().map(|c| TextCell { from: 0.0, to: 0.0, ..*c }).collect();
    for signs in [&base, &positive] {
        let mut now = read_off(&base, w, d, limits);
        for _ in 0..ROUNDS {
            let (added, blind) = refit([&base, signs], &now, w, d, limits);
            unsure |= blind;
            let cells = lay_with(fonts, w, matrix, &added)?;
            if worst(&cells, w, d, Look::Strict, 0.0).0 < near {
                return Ok(Fit::Good);
            }
            let then: Vec<f64> = cells.iter().map(|c| c.stretch).collect();
            if then.iter().zip(&now).all(|(b, a)| (b - a).abs() <= 1e-7 * a.abs()) {
                break;
            }
            now = then;
        }
    }
    Ok(if unsure { Fit::Unsure } else { Fit::Bad })
}

/// まとまりごとの、初めの字と終わりの字の Chrome の答え。
fn ends<'a>(cells: &[TextCell], w: &Walked, d: &'a DomText) -> Vec<[&'a DomChar; 2]> {
    let place = |at: &mut usize, c: &char| Some(std::mem::replace(at, *at + c.len_utf16()));
    let units: Vec<usize> = w.chars.iter().scan(0, place).collect();
    cells.iter().map(|c| [c.chars[0], c.chars[1] - 1].map(|i| &d.chars[units[i as usize]])).collect()
}

/// 違ってよい幅に依らない所の、いちばん大きい差：後ろの幅が響かない文の、幅が違ってよい初めの字の始まりまで（響く文では 0。どの字の回転と縦の
/// 位置も、理由を決めるときに比べてある）。頭より左から始まるかけら（負の送り・負の `dx`・詰める `textLength`）のある塊は、寄せが `start` でも幅で
/// 動くので、塊の頭からの位置だけを見る。
fn fixed(cells: &[TextCell], w: &Walked, d: &DomText, limits: &Limits) -> f64 {
    let free = |c: &TextCell| limits.get(&c.chars[0]).is_some_and(|&l| l > 0.0);
    let Some(no) = cells.iter().position(free).filter(|&no| steady(w, cells[no].chars[0])) else { return 0.0 };
    let ends = ends(cells, w, d);
    let from = (0..=no).rev().find(|&i| written(w, cells[i].chars[0])).unwrap_or(0);
    let to = (from + 1..cells.len()).find(|&i| written(w, cells[i].chars[0])).unwrap_or(cells.len());
    let left = |i: usize| cells[i].origin[0] < cells[from].origin[0] || ends[i][0].start[0] < ends[from][0].start[0];
    // 幅が負の字では、始まりは、答えの左右のどちらか
    let seen = |i: usize| [ends[i][0].start[0], ends[i][0].end[0], ends[i][1].end[0]].map(|x| x - cells[i].origin[0]);
    let along = |shift: f64| {
        let mut moved = cells.to_vec();
        moved[from..to].iter_mut().for_each(|c| c.origin[0] += shift);
        let before = worst(&moved, w, d, Look::Before(cells[no].chars[0]), 0.0).0;
        let start =
            seen(no).map(|x| (x - shift).abs()).into_iter().fold(f64::INFINITY, |a, b| if b < a { b } else { a });
        if cells[no].head && start > before { start } else { before }
    };
    let shifts = if (from..to).any(left) { seen(from) } else { [0.0; 3] };
    shifts.map(along).into_iter().fold(f64::INFINITY, |a, b| if b < a { b } else { a })
}

/// 伸びの見えない要素の、伸ばす前の幅が、ほかの字の位置に響くか：全部の字の幅がいくらでも違ってよく、回した字のない `spacingAndGlyphs` では、伸びと、
/// 伸ばす前の幅が決まらない。外の `textLength` は伸ばす前の幅で詰め方を決め、後ろの、`y` だけを書いた塊は伸ばす前の終わりから始まる。
fn hidden(cells: &[TextCell], w: &Walked, limits: &Limits) -> bool {
    let seen = |c: &TextCell| {
        let free = limits.get(&c.chars[0]).is_some_and(|l| l.is_infinite());
        c.glyphs > 0 && c.to != c.from && (!free || c.rotate.to_radians().sin().abs() > 0.01)
    };
    let long = |s: &&Span| s.length > 0.0;
    w.spans.iter().enumerate().filter(|(_, s)| s.glyphs && long(s)).any(|(no, s)| {
        let outer = |(i, o): (usize, &Span)| i != no && long(&o) && o.from <= s.from && s.to <= o.to;
        let after = (s.to..w.chars.len() as u32).find(|&i| written(w, i)).is_some_and(|i| !listed(w, i, 0));
        let far = after || w.spans.iter().enumerate().any(outer);
        far && !cells.iter().any(|c| (s.from..s.to).contains(&c.chars[0]) && seen(c))
    })
}

/// 字ごとの伸びを、Chrome の答えから直に読む：幅の決まっている字なら横の長さと幅の比、回した字なら縦と横の長さの比（縦は伸びない）。伸びの同じ字
/// ごとに、いちばん細かく読める字か、幅の決まっている字の合計（どの字の幅も少しずつ違ってよいと、1 字より細かい）を使う。そういう字がなければ、
/// 並べ方の伸びのまま。
fn read_off(cells: &[TextCell], w: &Walked, d: &DomText, limits: &Limits) -> Vec<f64> {
    // 読んだ伸びと、使った長さが、ずれてよい量の何倍か
    let mut best: BTreeMap<u64, (f64, f64)> = BTreeMap::new();
    let mut take = |key: u64, seen: f64, sharp: f64| {
        let best = best.entry(key).or_insert((0.0, f64::from_bits(key)));
        if sharp > best.0 && seen > 0.0 && seen.is_finite() {
            *best = (sharp, seen);
        }
    };
    // 幅の決まっている字の、横の長さ・幅・目盛りの和と、違ってよい量の 2 乗の和
    let mut sums: BTreeMap<u64, [f64; 4]> = BTreeMap::new();
    for (c, [first, last]) in cells.iter().zip(ends(cells, w, d)) {
        let [x, y] = [0, 1].map(|k| last.end[k] - first.start[k]);
        let (sin, cos) = c.rotate.to_radians().sin_cos();
        if cos.abs() <= 0.01 {
            continue;
        }
        let (tick, limit) = (1.0 / 64.0 / c.scale, limits.get(&c.chars[0]).copied().unwrap_or(0.0));
        let (long, own, key) = ((x / cos).abs(), (c.to - c.from).abs(), c.stretch.to_bits());
        take(key, long / own, x.abs() / (tick + limit));
        take(key, x * sin / (y * cos), if sin.abs() > 0.01 { y.abs() / tick } else { 0.0 });
        if limit.is_finite() {
            let sum = sums.entry(key).or_default();
            *sum = [sum[0] + long, sum[1] + own, sum[2] + tick, sum[3] + limit * limit];
        }
    }
    for (key, [long, own, tick, limit]) in sums {
        take(key, long / own, long / (tick + limit.sqrt()));
    }
    cells.iter().map(|c| best.get(&c.stretch.to_bits()).map_or(c.stretch, |b| b.1)).collect()
}

/// 伸びが `stretches` のとき、まとまりの終わりを Chrome の答えに合わせるのに足す長さ。違ってよい量は、かけらの頭から積もる。いくらでも違ってよい
/// まとまりは、自分の幅だけを合わせる（手前のずれを吸わない）。2 字以上の 1 まとまりだけのかけらの幅の正負は、`signs` の並べ方と同じとみる。幅の
/// 見えないものがあったかも返す。
fn refit(
    [cells, signs]: [&Vec<TextCell>; 2],
    stretches: &[f64],
    w: &Walked,
    d: &DomText,
    limits: &Limits,
) -> (Vec<(u32, f64)>, bool) {
    let ends = ends(cells, w, d);
    let wide = |no: usize| cells[no].to - cells[no].from;
    let mut out: Vec<(u32, f64)> = Vec::new();
    let mut blind = false;
    let (mut head, mut at, mut left, mut edge) = ([0.0; 2], 0.0, 0.0, 0.0);
    for (no, (c, stretch)) in cells.iter().zip(stretches).enumerate() {
        let [first, last] = ends[no];
        if c.head {
            // かけらの頭の字の幅が負なら、Chrome の答えの左右は入れ替わっている：次の字につながる方の端が、字の終わり
            let next = cells.get(no + 1).filter(|n| !n.head).map(|_| ends[no + 1]);
            let near = |p: [f64; 2]| {
                let far = |q: [f64; 2]| (p[0] - q[0]).hypot(p[1] - q[1]);
                next.map_or(0.0, |[a, b]| far(a.start).min(far(b.end)))
            };
            let back = match next.is_some() {
                true => near(first.start) < near(last.end),
                false => c.piece_chars > 1 && signs[no].to < signs[no].from,
            };
            (head, at, left, edge) = (if back { last.end } else { first.start }, 0.0, 0.0, 0.0);
        }
        let limit = limits.get(&c.chars[0]).copied().unwrap_or(0.0);
        let (sin, cos) = c.rotate.to_radians().sin_cos();
        let along = |p: [f64; 2]| match (cos * stretch).abs() >= sin.abs() {
            true => (p[0] - head[0]) / (stretch * cos),
            false => (p[1] - head[1]) / sin,
        };
        // 送りの始まり（`edge`）は、手前のまとまりの終わり。負の幅では答えの左右が入れ替わるので、始まりに近い端で見分ける（正か負かが sumie と
        // 違うことがある）。1 字だけのかけらでは、点の答えになって見えない
        let (start, end, own) = (along(first.start), along(last.end), wide(no));
        let from = edge;
        edge = if (end - from).abs() < (start - from).abs() { start } else { end };
        let by = match () {
            () if c.tail || c.glyphs == 0 || limit == 0.0 => 0.0,
            () if c.head && c.last && first.start == last.end => {
                blind |= limit.is_infinite();
                0.0
            }
            () if limit.is_finite() => {
                left += limit;
                let by = (edge - (at + own)).clamp(-left, left);
                left -= by.abs();
                by
            }
            () => edge - from - own,
        };
        if by != 0.0 && by.is_finite() {
            out.push((c.chars[0], by));
            at += by;
        }
        at += own;
    }
    (out, blind)
}
