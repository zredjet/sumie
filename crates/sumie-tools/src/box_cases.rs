//! `box-diff` と見積もりの照らしが使う、文字の文書の作り手：軸の表（文字の置き場・効果・書体の種類・値の文脈の、2 つずつの組の全部）と、
//! 種つきの乱数で混ぜたもの。どちらも、書体の名前は macOS のシステムの書体（試験の書体を渡せば、代わりの書体で組む）。

use std::fmt::Write as _;

use sumie_testkit::chacha::ChaCha;

use crate::box_diff::Case;

/// 文字の置き場：名前・前に置くもの・後ろに置くもの（間に `text` を書く）。
const PLACES: [(&str, &str, &str); 10] = [
    ("body", "", ""),
    ("group", "<g transform='translate(3 5) rotate(7)' font-weight='bold'>", "</g>"),
    ("use", "<g id='u'>", "</g><use href='#u' x='4' y='90' font-size='31' xml:lang='zh'/>"),
    ("symbol", "<symbol id='s' viewBox='0 0 400 400'>", "</symbol><use href='#s' width='300' height='150'/>"),
    ("svg", "<svg x='5' y='6' width='200' height='150' viewBox='0 0 400 200'>", "</svg>"),
    ("clip", "<clipPath id='p'>", "</clipPath><rect width='400' height='200' clip-path='url(#p)'/>"),
    ("mask", "<mask id='p'>", "</mask><rect width='400' height='200' mask='url(#p)'/>"),
    (
        "pattern",
        "<pattern id='p' width='.5' height='.5' viewBox='0 0 300 200'>",
        "</pattern><rect width='400' height='200' fill='url(#p)'/>",
    ),
    (
        "marker",
        "<marker id='p' markerWidth='90' markerHeight='90' viewBox='0 0 300 200'>",
        "</marker><path d='M20 20H200V100' marker-start='url(#p)' marker-mid='url(#p)'/>",
    ),
    (
        "feimage",
        "<g id='p'>",
        "</g><filter id='pf'><feImage href='#p'/></filter><rect width='400' height='200' filter='url(#pf)'/>",
    ),
];

/// 効果（`text` に付ける属性）。
const EFFECTS: [(&str, &str); 12] = [
    ("none", ""),
    ("opacity", "opacity='.5'"),
    ("clip", "clip-path='url(#ec)'"),
    ("mask", "mask='url(#em)'"),
    ("blur", "filter='url(#eb)'"),
    ("light", "filter='url(#el)'"),
    ("gradient", "fill='url(#eg)'"),
    ("pattern", "fill='url(#ep)'"),
    ("stroke", "stroke='url(#eg)' stroke-width='3' stroke-linejoin='round'"),
    ("dash", "fill='none' stroke='#070' stroke-width='2' stroke-dasharray='4 2'"),
    ("blend", "class='b'"),
    ("hidden", "visibility='hidden'"),
];

const DEFS: &str = "<style>.b{mix-blend-mode:multiply}</style><defs><clipPath id='ec' clipPathUnits='objectBoundingBox'><rect x='.1' y='.2' width='.6' height='.6'/>\
</clipPath><mask id='em' maskContentUnits='objectBoundingBox'><rect width='.7' height='1' fill='#fff'/></mask>\
<filter id='eb'><feGaussianBlur stdDeviation='2'/></filter><filter id='el'><feDiffuseLighting><fePointLight x='50' y='20' z='30'/>\
</feDiffuseLighting></filter><linearGradient id='eg'><stop stop-color='red'/><stop offset='1' stop-color='#00f'/></linearGradient>\
<pattern id='ep' width='.1' height='.2'><rect width='4' height='4' fill='#808'/></pattern></defs>";

/// 書体：名前・`text` に付ける属性・中身。
const FONTS: [(&str, &str, &str); 8] = [
    ("static", "font-family='Helvetica' font-size='26'", "Hamburg &amp; <tspan dy='3'>fine</tspan>"),
    (
        "serif",
        "font-family='Times' font-size='30' font-style='italic'",
        "Tj <tspan font-weight='bold'>figs</tspan> fly",
    ),
    ("variable", "font-family='system-ui' font-size='24' font-weight='640'", "Variable 0.5"),
    ("tall", "font-family='Zapfino' font-size='14'", "Zapf &amp; f"),
    ("fallback", "font-family='Courier, Hiragino Sans' font-size='22'", "mix 漢字 かな"),
    ("lost", "font-family='Helvetica' font-size='22'", "a&#xE123;b"),
    ("slant", "font-family='Hiragino Maru Gothic ProN' font-size='25' font-style='italic'", "丸い Maru 7"),
    ("bold", "font-family='Hiragino Maru Gothic ProN' font-size='25' font-weight='700'", "太い Bold 7"),
];

/// 値の文脈：名前・`text` の前後・`text` に付ける属性。
const CONTEXTS: [(&str, &str, &str, &str); 13] = [
    ("plain", "", "", "x='20' y='60'"),
    ("small", "<g transform='scale(.37)'>", "</g>", "x='20' y='60'"),
    ("large", "<g transform='scale(3.3)'>", "</g>", "x='20' y='60'"),
    ("uneven", "<g transform='scale(2.5 .6)'>", "</g>", "x='20' y='60'"),
    ("skew", "", "", "x='20' y='60' transform='rotate(30) skewX(20)'"),
    ("percent", "", "", "x='5%' y='30%' dx='1% 2%' letter-spacing='.1em'"),
    ("japanese", "", "", "x='20' y='60' xml:lang='ja'"),
    ("chinese", "", "", "x='20' y='60' lang='zh-Hans'"),
    ("lists", "", "", "x='20 50 90' y='60 70' rotate='0 20 -45'"),
    ("end", "", "", "x='300' y='60' text-anchor='end' textLength='200' lengthAdjust='spacingAndGlyphs'"),
    ("middle", "", "", "x='200' y='60' text-anchor='middle' textLength='150' word-spacing='5'"),
    ("spaced", "<g transform='scale(1.7)'>", "</g>", "x='20' y='60' letter-spacing='12%' word-spacing='35%'"),
    (
        "precise",
        "<g transform='scale(1.7)'>",
        "</g>",
        "x='20' y='60' letter-spacing='12%' word-spacing='35%' text-rendering='geometricPrecision'",
    ),
];

/// 軸の番号 4 つ（置き場・効果・書体・文脈）から文書を作る。
fn document([p, e, f, c]: [usize; 4]) -> Case {
    let (place, before, after) = PLACES[p];
    let (effect, attributes) = EFFECTS[e];
    let (font, face, content) = FONTS[f];
    let (context, open, close, at) = CONTEXTS[c];
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='400' height='200'>{DEFS}{before}{open}\
         <text {at} {face} {attributes}>{content}</text>{close}{after}</svg>"
    );
    Case { name: format!("{place}-{effect}-{font}-{context}"), svg: svg.into_bytes() }
}

/// 軸の表：どの 2 つの軸の、どの値の組も、少なくとも 1 枚に出る（ほかの軸の値は順に回す）。
pub fn axes() -> Vec<Case> {
    let sizes = [PLACES.len(), EFFECTS.len(), FONTS.len(), CONTEXTS.len()];
    let mut seen = std::collections::BTreeSet::new();
    let mut turn = 0usize;
    for a in 0..4 {
        for b in a + 1..4 {
            for i in 0..sizes[a] {
                for j in 0..sizes[b] {
                    let mut at: [usize; 4] = std::array::from_fn(|k| (turn * [1, 5, 3, 7][k]) % sizes[k]);
                    (at[a], at[b]) = (i, j);
                    turn += 1;
                    seen.insert(at);
                }
            }
        }
    }
    seen.into_iter().map(document).collect()
}

/// 種つきの乱数の文書 `n` 枚。
pub fn random(seed: u64, n: usize) -> Vec<Case> {
    (0..n as u64)
        .map(|i| {
            let mut r = ChaCha::from_u64(seed.wrapping_mul(1 << 32).wrapping_add(i));
            Case { name: format!("random-{seed}-{i}"), svg: mixed(&mut r).into_bytes() }
        })
        .collect()
}

const FAMILIES: [&str; 12] = [
    "Helvetica",
    "Times",
    "Courier",
    "Arial",
    "Georgia",
    "system-ui",
    "Hiragino Sans",
    "Hiragino Maru Gothic ProN",
    "Zapfino",
    "Menlo",
    "Nowhere, Verdana",
    "sans-serif",
];
const WORDS: [&str; 14] = [
    "Ab",
    "fi",
    "Wave ",
    " To",
    "漢字",
    "かな、",
    "「x」",
    "e\u{301}",
    "12.5",
    "&amp;",
    "\u{a0}",
    "ﾊﾝ",
    "g\u{ad}j",
    "Q",
];

fn pick<'a>(r: &mut ChaCha, v: &[&'a str]) -> &'a str {
    r.pick(v).copied().unwrap_or("")
}

/// `lo` から `hi` の、0.1 刻みの数。
fn tenths(r: &mut ChaCha, lo: i64, hi: i64) -> f64 {
    (lo * 10 + r.below(((hi - lo) * 10 + 1) as u64) as i64) as f64 / 10.0
}

fn list(r: &mut ChaCha, name: &str, lo: i64, hi: i64, out: &mut String) {
    let n = r.range(1, 4);
    let v: Vec<String> = (0..n).map(|_| tenths(r, lo, hi).to_string()).collect();
    let _ = write!(out, " {name}='{}'", v.join(" "));
}

/// 文字の要素に付ける属性。
fn attributes(r: &mut ChaCha, out: &mut String) {
    if r.chance(1, 3) {
        // 代わりの書体の選び方は Chrome と違う（既知の差）ので、和文の書体も名指しする
        let _ = write!(out, " font-family='{}, Hiragino Sans'", pick(r, &FAMILIES));
    }
    if r.chance(1, 4) {
        let _ = write!(out, " font-size='{}'", tenths(r, 4, 60));
    }
    if r.chance(1, 5) {
        let _ = write!(out, " font-weight='{}'", pick(r, &["bold", "300", "550", "900"]));
    }
    if r.chance(1, 6) {
        out.push_str(" font-style='italic'");
    }
    if r.chance(1, 8) {
        let unit = pick(r, &["", "", "%", "em"]);
        let (lo, hi) = if unit == "%" { (-9, 40) } else { (-2, 6) };
        let _ = write!(out, " letter-spacing='{}{unit}'", tenths(r, lo, hi) / if unit == "em" { 20.0 } else { 1.0 });
    }
    if r.chance(1, 8) {
        let (unit, times) = if r.chance(1, 3) { ("%", 6.0) } else { ("", 1.0) };
        let _ = write!(out, " word-spacing='{}{unit}'", tenths(r, -3, 9) * times);
    }
    if r.chance(1, 8) {
        list(r, "dx", -9, 20, out);
    }
    if r.chance(1, 8) {
        list(r, "dy", -9, 20, out);
    }
    if r.chance(1, 9) {
        list(r, "rotate", -90, 180, out);
    }
    if r.chance(1, 9) {
        let _ = write!(out, " text-anchor='{}'", pick(r, &["start", "middle", "end"]));
    }
    if r.chance(1, 10) {
        let how = pick(r, &["spacing", "spacingAndGlyphs"]);
        let _ = write!(out, " textLength='{}' lengthAdjust='{how}'", tenths(r, 10, 300));
    }
    if r.chance(1, 9) {
        let _ = write!(out, " xml:lang='{}'", pick(r, &["ja", "zh-Hant", "en", "ko"]));
    }
    if r.chance(1, 12) {
        let _ = write!(out, " style='visibility:{}'", pick(r, &["hidden", "visible"]));
    }
}

fn mixed(r: &mut ChaCha) -> String {
    let mut s = format!("<svg xmlns='http://www.w3.org/2000/svg' width='400' height='200'>{DEFS}");
    for _ in 0..r.range(1, 4) {
        let (_, before, after) = if r.chance(1, 2) { PLACES[0] } else { PLACES[r.below(PLACES.len() as u64) as usize] };
        // 置き場の名前は 1 つの文書で 1 度だけ使う
        let (before, after) = if s.contains("id='p'") || s.contains("id='u'") || s.contains("id='s'") {
            ("", "")
        } else {
            (before, after)
        };
        s.push_str(before);
        let turned = r.chance(1, 2);
        if turned {
            let (a, b, c) = (tenths(r, 1, 4), tenths(r, 1, 3), tenths(r, -60, 60));
            let _ = write!(s, "<g transform='rotate({c}) scale({a} {b})'>");
        }
        let (x, y) = (tenths(r, 0, 200), tenths(r, 10, 180));
        let _ = write!(s, "<g font-family='Times, Hiragino Sans' font-size='16'><text x='{x}' y='{y}'");
        attributes(r, &mut s);
        let _ = write!(s, " {}>", EFFECTS[r.below(EFFECTS.len() as u64) as usize].1);
        let mut depth = 0;
        for _ in 0..r.range(1, 7) {
            if depth < 3 && r.chance(1, 3) {
                s.push_str("<tspan");
                if r.chance(1, 5) {
                    list(r, "x", 0, 300, &mut s);
                }
                attributes(r, &mut s);
                s.push('>');
                depth += 1;
            }
            s.push_str(pick(r, &WORDS));
            if depth > 0 && r.chance(1, 3) {
                s.push_str("</tspan>");
                depth -= 1;
            }
        }
        s.push_str(&"</tspan>".repeat(depth));
        s.push_str("</text></g>");
        if turned {
            s.push_str("</g>");
        }
        s.push_str(after);
    }
    s.push_str("</svg>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pair_of_the_axes_is_covered() {
        let cases = axes();
        for (p, ..) in PLACES {
            for (e, _) in EFFECTS {
                assert!(cases.iter().any(|c| c.name.starts_with(&format!("{p}-{e}-"))), "{p}・{e}");
            }
        }
        for (f, ..) in FONTS {
            for (c, ..) in CONTEXTS {
                assert!(cases.iter().any(|x| x.name.ends_with(&format!("-{f}-{c}"))), "{f}・{c}");
            }
        }
        assert!(cases.len() < 900);
    }

    #[test]
    fn the_documents_are_well_formed() {
        for c in axes().iter().chain(&random(3, 200)) {
            let text = std::str::from_utf8(&c.svg).unwrap();
            resvg::usvg::roxmltree::Document::parse(text).unwrap_or_else(|e| panic!("{}：{e}：{text}", c.name));
        }
    }
}
