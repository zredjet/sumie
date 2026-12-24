//! 理由の仕分けと測り直しの試験：Chrome は使わず、sumie の並べ方を曲げて作った答えを、DOM の答えの代わりに渡す。

use super::*;

/// DOM の答えの代わり：sumie の並べ方を `bend` で曲げ、Chrome と同じ丸めをしたもの。ハングルは、渡していない書体で描いたことにする。
fn drawn(fonts: &Fonts, s: &Sample, bend: &dyn Fn(&mut [TextCell], &Walked)) -> DomText {
    let w = s.walk().unwrap();
    let mut cells = lay(fonts, &w, s.matrix).unwrap();
    bend(&mut cells, &w);
    let heads = grapheme_heads(&cells, &w);
    let mut chars = Vec::new();
    for (i, c) in w.chars.iter().enumerate() {
        let cell = cells.iter().find(|x| (x.chars[0] as usize..x.chars[1] as usize).contains(&i)).unwrap();
        let x = part(cell, &heads, i);
        let (sin, cos) = x.rotate.to_radians().sin_cos();
        let grid = |v: f64, up: bool| {
            let v = f64::from((v * x.scale) as f32) * 64.0;
            (if up { v.ceil() } else { v.floor() }) / 64.0 / x.scale
        };
        let point = |u: f64| [x.origin[0] + x.stretch * u * cos, x.origin[1] + u * sin];
        let (start, end) = (point(grid(x.from, false)), point(grid(x.to, true)));
        chars.extend((0..c.len_utf16()).map(|_| DomChar { start, end, extent: [0.0; 4], rotation: x.rotate }));
    }
    let mut used: BTreeMap<String, u64> = BTreeMap::new();
    for c in &cells {
        let hangul = ('\u{ac00}'..='\u{d7a3}').contains(&w.chars[c.chars[0] as usize]);
        let name = if hangul { "AppleSDGothicNeo-Regular" } else { &fonts.names[c.face as usize] };
        *used.entry(name.into()).or_default() += u64::from(c.glyphs);
    }
    let of = |(name, glyphs)| DomFont { family: String::new(), post_script: name, web: true, glyphs };
    let ends = cells.iter().filter(|c| c.head).map(|c| (c.origin[0], c.origin[0] + c.stretch * c.width));
    let (from, to) = ends.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap();
    DomText {
        text: w.chars.iter().collect(),
        drawn: true,
        length: 0.0,
        bbox: [from, 0.0, to - from, 1.0],
        chars,
        styles: Vec::new(),
        fonts: used.into_iter().map(of).collect(),
    }
}

/// 書いた SVG の `text`（`g` に `matrix` を掛ける）。
fn read(matrix: [f64; 4], text: &str) -> Sample {
    let [a, b, c, d] = matrix;
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><g transform=\"matrix({a} {b} {c} {d} 0 0)\">{text}</g></svg>"
    );
    let dir = std::env::temp_dir().join(format!("sumie-layout-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let name = svg.bytes().fold(0u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let file = dir.join(format!("{name:x}.svg"));
    std::fs::write(&file, svg).unwrap();
    let mut all = read_svg(&file).unwrap();
    let _ = std::fs::remove_file(&file);
    assert_eq!(all.len(), 1);
    all.remove(0)
}

/// 答え合わせの理由と、測り直しまで済ませたあとに残った文の数・[`Dug::bare`]。
fn settle(fonts: &Fonts, s: &Sample, bend: &dyn Fn(&mut [TextCell], &Walked)) -> (Option<Reason>, usize, usize) {
    let d = drawn(fonts, s, bend);
    let (reason, v) = match judge(fonts, s, &d).unwrap() {
        Verdict::Near(..) => return (None, 0, 0),
        Verdict::Bad(..) => return (None, 1, 0),
        Verdict::Known(reason, v) => (reason, v),
    };
    let first = Retry { s: s.clone(), done: Vec::new(), bare: false };
    match step(fonts, &first, &d, reason, v).unwrap() {
        Next::Fine => (Some(reason), 0, 0),
        Next::Stuck => (Some(reason), 1, 0),
        Next::Again(next) => {
            let mut measure = |list: &[&Sample]| Ok(list.iter().map(|s| drawn(fonts, s, bend)).collect());
            let dug = dig(fonts, vec![*next], &mut measure).unwrap();
            (Some(reason), dug.left.len(), dug.bare)
        }
    }
}

const ONE: [f64; 4] = [1.0, 0.0, 0.0, 1.0];
const HANGUL: &str = "<text x=\"20\" y=\"40\" font-size=\"20\" font-family=\"Noto Mono\"";

/// 1 字ごとに、書いてあるより `by` ずつ先へずれる並べ方（`textLength` の配り方の間違いなど）。
fn drift(by: f64) -> impl Fn(&mut [TextCell], &Walked) {
    move |cells, _| {
        for c in cells {
            c.origin[0] += by * f64::from(c.chars[0]);
        }
    }
}

fn as_is(_: &mut [TextCell], _: &Walked) {}

/// どの理由の起きる文でも、同じ並べ方なら合い、並べ方の間違いで 1 px 以上ずれれば、理由つきのまま終わらない。
#[test]
fn a_reason_does_not_hide_a_wide_error() {
    // `kern` を持つ書体があることにして、カーニングの半単位を許す形も見る
    let mut fonts = Fonts::embedded().unwrap();
    fonts.paired.fill(true);
    let flex = "<text x=\"2\" y=\"20\" font-size=\"20\" font-family=\"'Roboto Flex'\" \
                style=\"font-variation-settings:'wght' 555,'wdth' 91\"";
    let n = "n".repeat(60);
    let cases = [
        // 数でない位置
        (
            ONE,
            "<text x=\"1em\" y=\"40\" font-size=\"20\" font-family=\"Noto Mono, 'Noto Sans', 'Mplus 1p'\" \
               style=\"font-size-adjust:0.6\" textLength=\"300\">AV\u{3042}To\u{306b}</text>"
                .to_string(),
            2.0,
        ),
        // 一部の字・全部の字が、渡していない書体で描かれる
        (ONE, format!("{HANGUL} textLength=\"300\">AV\u{d55c}\u{ae00}</text>"), 9.0),
        (ONE, format!("{HANGUL} textLength=\"300\">\u{d55c}\u{ae00}\u{d55c}\u{ae00}</text>"), 9.0),
        // 許す量が、字の数だけ積もる
        ([16.0, 0.0, 0.0, 16.0], format!("{flex}>{n}</text>"), 0.003),
        // 許す量（カーニングの半単位）が、文字の大きさと変形で 1 px を超える
        (
            [16.0, 0.0, 0.0, 16.0],
            "<text x=\"2\" y=\"20\" font-size=\"200\" font-family=\"'Noto Sans'\">nnnnn</text>".into(),
            0.02,
        ),
    ];
    for (matrix, text, by) in cases {
        let s = read(matrix, &text);
        assert_eq!(settle(&fonts, &s, &as_is).1, 0, "{text}");
        let (reason, left, _) = settle(&fonts, &s, &drift(by));
        assert!(reason.is_some() && left == 1, "{text}：{reason:?}・{left}");
    }
}

/// 送りの丸め方の違いは、縦の位置と回転の違いの理由にならない（小さい差でも）。
#[test]
fn rounding_is_no_reason_for_a_shift_across_the_line() {
    let fonts = Fonts::embedded().unwrap();
    let n = "n".repeat(60);
    let style = "font-variation-settings:'wght' 555";
    let s = read(
        ONE,
        &format!("<text x=\"2\" y=\"20\" font-size=\"20\" font-family=\"'Roboto Flex'\" style=\"{style}\">{n}</text>"),
    );
    let down = |cells: &mut [TextCell], _: &Walked| cells.iter_mut().skip(9).for_each(|c| c.origin[1] += 0.03);
    let turned = |cells: &mut [TextCell], _: &Walked| cells.iter_mut().skip(9).for_each(|c| c.rotate += 0.05);
    let along = |cells: &mut [TextCell], _: &Walked| cells.iter_mut().skip(9).for_each(|c| c.origin[0] += 0.03);
    assert_eq!(settle(&fonts, &s, &down), (None, 1, 0));
    assert_eq!(settle(&fonts, &s, &turned), (None, 1, 0));
    assert_eq!(settle(&fonts, &s, &along).0, Some(Reason::Varied));
}

/// 理由の元の字だけがずれる違いは、1 px 以上でも、元を抜けば合うので残らない。
#[test]
fn a_wide_difference_of_the_reason_itself_is_settled() {
    let fonts = Fonts::embedded().unwrap();
    let s = read(ONE, &format!("{HANGUL}>AV\u{d55c}\u{ae00}n</text>"));
    // 渡していない書体の字は、送りが違う
    let other = |cells: &mut [TextCell], w: &Walked| {
        let mut by = 0.0;
        for c in cells {
            c.from += by;
            by += f64::from(u8::from(w.chars[c.chars[0] as usize] > '\u{ac00}')) * 5.0;
            c.to += by;
        }
    };
    let (reason, left, bare) = settle(&fonts, &s, &other);
    assert_eq!((reason, left), (Some(Reason::Fallback), 0));
    assert!(bare == 1, "抜く字が分からないので、字を n にして確かめる");
}

/// 数でない位置と `textLength` は、書いてあるまま写り、並べ方も同じ。
#[test]
fn values_that_are_not_numbers_are_kept_as_written() {
    let fonts = Fonts::embedded().unwrap();
    let em = "<text x=\"1em 3em\" y=\"40\" font-size=\"20\" textLength=\"10em\" lengthAdjust=\"spacingAndGlyphs\" \
              style=\"letter-spacing:0.1em\"><tspan dy=\"50%\">ab</tspan>c</text>";
    let px = "<text x=\"20 60\" y=\"40\" font-size=\"20\" textLength=\"200\" lengthAdjust=\"spacingAndGlyphs\" \
              style=\"letter-spacing:2px\"><tspan dy=\"1000\">ab</tspan>c</text>";
    let (em, px) = (read(ONE, em), read(ONE, px));
    let svg = em.svg();
    for part in ["x=\"1em 3em\"", "textLength=\"10em\"", "lengthAdjust=\"spacingAndGlyphs\"", "dy=\"50%\""] {
        assert!(svg.contains(part), "{svg}");
    }
    let origins = |s: &Sample| {
        let cells = lay(&fonts, &s.walk().unwrap(), s.matrix).unwrap();
        cells.iter().map(|c| (c.origin, c.stretch, c.from, c.to)).collect::<Vec<_>>()
    };
    assert_eq!(origins(&em), origins(&px));
}
