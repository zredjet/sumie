//! 理由の仕分けと測り直しの試験：Chrome は使わず、sumie の並べ方を曲げて作った答えを、DOM の答えの代わりに渡す。

use super::retest::{Faces, extra};
use super::*;

/// 並べ方の曲げ方。
type Bend = dyn Fn(&mut [TextCell], &Walked);

/// まとまりの選び方。
type Pick = dyn Fn(&TextCell, &Walked) -> bool;

/// DOM の答えの代わり：sumie の並べ方を `bend` で曲げ、Chrome と同じ丸めをしたもの。ハングルは、渡していない書体で描いたことにする。
fn drawn(fonts: &Fonts, s: &Sample, bend: &Bend) -> DomText {
    drawn_wide(fonts, s, &|_, _| 0.0, bend)
}

/// [`drawn`] に、まとまりごとに `add` だけ送りを広げて並べることを足したもの。
fn drawn_wide(fonts: &Fonts, s: &Sample, add: &dyn Fn(&TextCell, &Walked) -> f64, bend: &Bend) -> DomText {
    let w = s.walk().unwrap();
    let more = lay(fonts, &w, s.matrix).unwrap().iter().map(|c| (c.chars[0], add(c, &w))).collect::<Vec<_>>();
    let more: Vec<_> = more.into_iter().filter(|m| m.1 != 0.0).collect();
    let mut cells = lay_with(fonts, &w, s.matrix, &more).unwrap();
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
        // 負の幅：1 字だけのかけらは点、2 字以上は左右が入れ替わる
        let (from, to) = match (x.to < x.from, x.piece_chars == 1) {
            (false, _) => (x.from, x.to),
            (true, true) => (x.from, x.from),
            (true, false) => (x.to, x.from),
        };
        let (start, end) = (point(grid(from, false)), point(grid(to, from != to)));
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
    read_file(&svg).unwrap()
}

/// SVG を 1 つの `text` として読む。
fn read_file(svg: &str) -> Result<Sample, String> {
    let dir = std::env::temp_dir().join(format!("sumie-layout-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let name = svg.bytes().fold(0u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let file = dir.join(format!("{name:x}.svg"));
    std::fs::write(&file, svg).unwrap();
    let all = read_svg(&file);
    let _ = std::fs::remove_file(&file);
    let mut all = all?;
    assert_eq!(all.len(), 1);
    Ok(all.remove(0))
}

/// 答え合わせの理由と、測り直しまで済ませたあとに、合わない文が残ったか。
fn settle(fonts: &Fonts, s: &Sample, bend: &Bend) -> (Option<Reason>, bool) {
    follow(fonts, s, judge(fonts, s, &drawn(fonts, s, bend)).unwrap(), bend)
}

/// [`settle`] の、送りの当てはめでは決められない文の道：測り直しだけで確かめる。当てはめまでしても残ることも確かめる。
fn dig_only(fonts: &Fonts, s: &Sample, bend: &Bend) -> (Option<Reason>, bool) {
    let found = follow(fonts, s, reason_of(fonts, s, &drawn(fonts, s, bend)).unwrap(), bend);
    assert_eq!(settle(fonts, s, bend).1, found.1, "{}", s.svg());
    found
}

fn follow(fonts: &Fonts, s: &Sample, found: Verdict, bend: &Bend) -> (Option<Reason>, bool) {
    let d = drawn(fonts, s, bend);
    let (reason, v) = match found {
        Verdict::Near(..) => return (None, false),
        Verdict::Bad(..) => return (None, true),
        Verdict::Known(reason, v) => (reason, v),
    };
    let first = Retry::new(s);
    match step(fonts, &first, &d, reason, v).unwrap() {
        Next::Fine => (Some(reason), false),
        Next::Stuck => (Some(reason), true),
        Next::Again(next) => {
            let mut measure = |list: &[&Sample]| Ok(list.iter().map(|s| drawn(fonts, s, bend)).collect());
            (Some(reason), !dig(fonts, next, &mut measure).unwrap().left.is_empty())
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
        assert!(!dig_only(&fonts, &s, &as_is).1, "{text}");
        let (reason, left) = dig_only(&fonts, &s, &drift(by));
        assert!(reason.is_some() && left, "{text}：{reason:?}・{left}");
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
    assert_eq!(settle(&fonts, &s, &down), (None, true));
    assert_eq!(settle(&fonts, &s, &turned), (None, true));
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
    assert_eq!(settle(&fonts, &s, &other), (Some(Reason::Fallback), false));
}

/// 節の境の残りの後ろで、見えない字に続く U+200C も、後ろの切れ目が消えるきっかけになる。
#[test]
fn a_joiner_after_an_invisible_character_pulls_too() {
    let fonts = Fonts::embedded().unwrap();
    // 後ろの字の切れ目が消えて、回らない
    let upright = |cells: &mut [TextCell], w: &Walked| {
        let tail = cells.iter().any(|c| c.tail);
        let joiner = w.chars.iter().position(|&c| c == '\u{200c}');
        if let Some(at) = joiner.filter(|_| tail) {
            cells.iter_mut().filter(|c| c.chars[0] as usize == at + 1).for_each(|c| c.rotate = 0.0);
        }
    };
    for before in ["b", "\u{feff}", "\u{200b}"] {
        let text = format!("a<!---->\u{34f}<tspan rotate=\"30\">{before}\u{200c}vw</tspan>");
        let s = read(ONE, &format!("{HANGUL}>{text}</text>"));
        assert_eq!(settle(&fonts, &s, &as_is), (None, false), "{text}");
        assert_eq!(settle(&fonts, &s, &upright), (Some(Reason::Pulled), false), "{text}");
    }
}

/// U+FE0F の付いた字は、Chrome がカラーの絵文字の書体で描くので、書体の違いの元として替える。
#[test]
fn an_emoji_is_taken_out_of_the_retest() {
    let fonts = Fonts::embedded().unwrap();
    let s = read(ONE, &format!("{HANGUL}>ab1\u{fe0f}c</text>"));
    let d = drawn(&fonts, &s, &as_is);
    let Next::Again(next) = step(&fonts, &Retry::new(&s), &d, Reason::Fallback, 9.0).unwrap() else { panic!() };
    let texts: Vec<String> = next.iter().map(|t| t.s.walk().unwrap().chars.iter().collect()).collect();
    assert_eq!(texts, ["abnnc"]);
}

/// 量で決めていない理由は、1 px 以上の違いを、そのまま通さない。決めた理由も、1 px からは測り直す。
#[test]
fn every_reason_is_followed_up() {
    let fonts = Fonts::embedded().unwrap();
    // 縦と横の伸びが違えば、大きい方で見る（平均の倍率では 11.3 倍）
    for matrix in [ONE, [16.0, 0.0, 0.0, 0.1], [0.0, 16.0, 0.1, 0.0]] {
        let s = read(matrix, "<text x=\"2\" y=\"20\" font-size=\"20\" font-family=\"'Noto Mono'\">n</text>");
        let d = drawn(&fonts, &s, &as_is);
        let px = on_screen(matrix);
        let fine = |reason, v: f64| matches!(step(&fonts, &Retry::new(&s), &d, reason, v / px).unwrap(), Next::Fine);
        for reason in [Reason::Shifted, Reason::Pulled, Reason::Renumbered, Reason::Veiled, Reason::Foreign] {
            assert!(!fine(reason, 0.5) && !fine(reason, 1.01), "{reason:?}");
        }
        for reason in [Reason::Varied, Reason::Halved, Reason::Fallback, Reason::Colored, Reason::Adjusted] {
            assert!(fine(reason, 0.99) && !fine(reason, 1.01), "{reason:?}");
        }
        // 測り直した文では、量を見ていない理由は、小さくても確かめる
        let again = Retry { done: vec![Reason::Adjusted], ..Retry::new(&s) };
        for (reason, fine) in [(Reason::Fallback, false), (Reason::Adjusted, false), (Reason::Halved, true)] {
            let next = step(&fonts, &again, &d, reason, 0.5 / px).unwrap();
            assert_eq!(matches!(next, Next::Fine), fine, "{reason:?}");
        }
    }
    assert!((on_screen([16.0, 0.0, 0.0, 0.1]) - 16.0).abs() < 1e-9);
    assert!((on_screen([3.0, 4.0, -8.0, 6.0]) - 10.0).abs() < 1e-9);
    // 斜めの変形：黄金比
    assert!((on_screen([1.0, 0.0, 1.0, 1.0]) - (1.0 + 5.0f64.sqrt()) / 2.0).abs() < 1e-9);
}

/// 理由の元を抜いても、記号・合字・見えない字・縮めた大文字・`font-size-adjust`・節の境の決まりは残り、その間違いが見つかる。
#[test]
fn the_rules_survive_the_retest() {
    let fonts = Fonts::embedded().unwrap();
    // 字 `of` より後ろの字を、ずらす
    fn after(of: char, by: f64) -> Box<Bend> {
        Box::new(move |cells, w| {
            let from = w.chars.iter().position(|&c| c == of).map_or(u32::MAX, |i| i as u32);
            cells.iter_mut().filter(|c| c.chars[0] > from).for_each(|c| c.origin[0] += by);
        })
    }
    let each_cell = |change: fn(&TextCell) -> f64| -> Box<Bend> {
        Box::new(move |cells, _| {
            let mut by = 0.0;
            for c in cells {
                c.origin[0] += by;
                by += change(c);
            }
        })
    };
    // 書体の境の前の字に、字の間が付かない
    let seams = |cells: &mut [TextCell], _: &Walked| {
        let mut by = 0.0;
        for i in 0..cells.len() {
            cells[i].origin[0] -= by;
            by += f64::from(u8::from(cells.get(i + 1).is_some_and(|n| n.run != cells[i].run))) * 10.0;
        }
    };
    // 残りに書いた `dx` が、次の字へ移らない
    let tails = |cells: &mut [TextCell], _: &Walked| {
        let from = cells.iter().position(|c| c.tail).map_or(cells.len(), |i| i + 1);
        cells[from..].iter_mut().for_each(|c| c.origin[0] -= 20.0);
    };
    // 縮めた大文字の後ろの見えない字から後ろが、左へずれる
    let veils = |cells: &mut [TextCell], w: &Walked| {
        let from = (1..w.chars.len()).find(|&i| is_veil(w.chars[i]) && shrinks(w, i - 1));
        let from = from.map_or(u32::MAX, |i| i as u32);
        cells.iter_mut().filter(|c| c.chars[0] >= from).for_each(|c| c.origin[0] -= 12.0);
    };
    let glyphs = "textLength=\"90\" lengthAdjust=\"spacingAndGlyphs\"";
    let tail = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Mplus 1p','Noto Sans'\">abe<tspan dx=\"20\">\u{323}</tspan>";
    let latin = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono'\"";
    let list = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono','Noto Sans','Mplus 1p'\"";
    let liga = "style=\"font-family:'Mplus 1p';font-variant-ligatures:common-ligatures\"";
    let caps = "style=\"font-variant-caps:small-caps\" letter-spacing=\"6\"";
    let adjust = "style=\"font-size-adjust:0.6\" letter-spacing=\"6\"";
    let short = "letter-spacing=\"6\" style=\"font:20px 'Noto Mono','Mplus 1p';font-size-adjust:0.6\"";
    let cases = [
        (Reason::Fallback, format!("{latin}>AV\u{d55c}a\u{a0}b c</text>"), after('\u{a0}', 9.0)),
        (Reason::Fallback, format!("{latin}>\u{d55c}\u{ae00}n\u{200b}nn</text>"), after('\u{200b}', 6.0)),
        (Reason::Fallback, format!("{latin}>AV\u{d55c}<tspan {liga}>fixyz</tspan></text>"), after('x', 9.0)),
        (
            Reason::Fallback,
            format!("{latin} {caps}>AV\u{d55c}ab</text>"),
            each_cell(|c| f64::from(u8::from(c.small)) * 6.0),
        ),
        (Reason::Adjusted, format!("{list} {adjust}>AV\u{3042}Toabcde</text>"), each_cell(|c| (c.grow - 1.0) * 6.0)),
        (Reason::Veiled, format!("{latin} {caps}>a\u{200c}bn\u{200b}nn</text>"), after('\u{200b}', 6.0)),
        // 縮めた大文字の後ろの、見えない字の所だけに効く間違い
        (Reason::Veiled, format!("{latin} {caps}>na\u{200c}bc</text>"), Box::new(veils)),
        (Reason::Foreign, format!("{list}>a\u{3099}be\u{323}cd</text>"), after('\u{323}', 12.0)),
        // 書体の境
        (Reason::Fallback, format!("{list}>nn\u{3042}\u{3042}nn\u{d55c}</text>"), Box::new(seams)),
        (Reason::Adjusted, format!("{list} {adjust}>nn\u{3042}\u{3042}nn</text>"), Box::new(seams)),
        (Reason::Adjusted, format!("<text y=\"40\" {short}>nn\u{3042}\u{3042}nn</text>"), Box::new(seams)),
        // 節の境をまたいだまとまりの残り
        (Reason::Pulled, format!("{tail}xy<tspan>\u{200c}</tspan>zz<tspan dx=\"5\">k</tspan></text>"), Box::new(tails)),
        (
            Reason::Pulled,
            format!("{tail}xy<tspan {glyphs}>a<tspan {glyphs}>bc</tspan></tspan>nn</text>"),
            Box::new(tails),
        ),
        (
            Reason::Pulled,
            format!("{tail}xy<tspan letter-spacing=\"-40\">zz</tspan><tspan x=\"300\">z</tspan></text>"),
            Box::new(tails),
        ),
        (Reason::Renumbered, tail.replace("</tspan>", "\u{3042}</tspan></text>"), Box::new(tails)),
    ];
    for (reason, text, bend) in cases {
        let s = read(ONE, &text);
        assert_eq!(dig_only(&fonts, &s, &bend), (Some(reason), true), "{text}");
    }
}

/// 字の間に `font-size-adjust` の倍率まで掛ける間違いは、軸の値や、要素ごとの書体が重なっても見つかる。
#[test]
fn an_adjusted_gap_is_found_beside_axes_and_other_faces() {
    let grown = |cells: &mut [TextCell], _: &Walked| {
        let mut by = 0.0;
        for c in cells {
            c.origin[0] += by;
            by += (c.grow - 1.0) * 12.0;
        }
    };
    let head = "<text x=\"9\" y=\"40\" font-size=\"20\" letter-spacing=\"12\"";
    let axes = "font-size-adjust:0.7;font-variation-settings:'wght' 555";
    let flex = format!("{head} font-family=\"'Roboto Flex','Mplus 1p'\" style=\"{axes}\">AV\u{3042}To</text>");
    let mono = format!("{head} font-family=\"'Noto Mono'\" style=\"font-size-adjust:0.7\">AV");
    let two = format!("{mono}<tspan font-family=\"'Noto Sans'\">To\u{3042}</tspan></text>");
    let one = format!("{mono}<tspan font-family=\"'Noto Sans'\">To</tspan></text>");
    let web = Fonts::embedded().unwrap();
    // システムの書体と同じく、並びのどれの書体かが分からない
    let mut system = Fonts::embedded().unwrap();
    system.kinds.clear();
    // 初めの書体が、自動の `opsz` か色の表を持つと、書体を減らしても、同じ文のまま
    let alone = |family: &str, text: &str| {
        format!("{head} font-family=\"'{family}'\" style=\"font-size-adjust:0.7\">{text}</text>")
    };
    let cases = [
        (&web, alone("Roboto Flex", "AVTo"), Some(Reason::Adjusted)),
        (&web, alone("Noto Znamenny Musical Notation", "\u{1cf50}\u{1cf51}\u{1cf60}"), Some(Reason::Adjusted)),
        (&web, flex, Some(Reason::Adjusted)),
        (&web, two.clone(), Some(Reason::Adjusted)),
        (&system, two, Some(Reason::Adjusted)),
        // どの要素も主な書体だけなら、書体のせいにしない
        (&system, one, None),
    ];
    for (fonts, text, reason) in cases {
        let s = read(ONE, &text);
        assert_eq!(settle(fonts, &s, &as_is), (None, false), "{text}");
        assert_eq!(dig_only(fonts, &s, &grown), (reason, true), "{text}");
    }
}

/// 送りの丸め方の違いを許す理由は、どれも、縦のずれを許さない。横に大きく伸ばした文でも。
#[test]
fn no_allowance_covers_a_shift_across_the_line() {
    let mut fonts = Fonts::embedded().unwrap();
    fonts.paired.fill(true);
    let big = [16.0, 0.0, 0.0, 16.0];
    let cases = [
        // カーニングの半単位（200 px の字で 0.1）
        (big, "font-size=\"200\" font-family=\"'Noto Sans'\">nnnnn".to_string(), 0.05),
        // 2 つ目からの書体の倍率（量に上限がない）
        (
            ONE,
            "font-size=\"20\" font-family=\"'Noto Mono','Mplus 1p'\" style=\"font-size-adjust:0.6\">AV\u{3042}".into(),
            0.5,
        ),
        // 横の伸びで広がる、単精度の誤差（300 倍で 0.08）
        (
            big,
            "font-size=\"6\" font-family=\"'Noto Sans'\" textLength=\"500\" lengthAdjust=\"spacingAndGlyphs\">i".into(),
            1.05 / 16.0,
        ),
        // 違う書体で描く字（量に上限がない）
        (ONE, "font-size=\"20\" font-family=\"'Noto Mono'\">AV\u{d55c}To".into(), 0.5),
    ];
    for (matrix, text, by) in cases {
        let s = read(matrix, &format!("<text x=\"2\" y=\"20\" {text}</text>"));
        assert_eq!(settle(&fonts, &s, &as_is), (None, false), "{text}");
        let down = move |cells: &mut [TextCell], _: &Walked| cells.iter_mut().for_each(|c| c.origin[1] += by);
        assert_eq!(settle(&fonts, &s, &down), (None, true), "{text}");
    }
}

/// 横に大きく伸ばした字の許しは、同じ文のほかの字には及ばない。
#[test]
fn a_stretch_gives_no_allowance_to_the_other_characters() {
    let fonts = Fonts::embedded().unwrap();
    let wide = "textLength=\"700\" lengthAdjust=\"spacingAndGlyphs\"";
    let text = "<text x=\"9\" y=\"40\" font-size=\"3\" font-family=\"'Noto Sans'\">";
    let s = read(ONE, &format!("{text}<tspan {wide}>i</tspan><tspan x=\"9\" y=\"60\">nnnn</tspan></text>"));
    let last = |by: f64| move |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] += by;
    let first = |by: f64| move |cells: &mut [TextCell], _: &Walked| cells[0].origin[0] += by;
    assert_eq!(settle(&fonts, &s, &first(0.1)), (None, false));
    assert_eq!(settle(&fonts, &s, &last(0.1)), (None, true));
}

/// 回した文の、見えない U+200C を、Chrome の DOM が回さずに次のかけらの頭に置くのは、違いに数えない。縦に離れていれば数える。
#[test]
fn an_upright_joiner_in_a_turned_text_is_the_same() {
    let fonts = Fonts::embedded().unwrap();
    let head = "<text x=\"9\" y=\"40\" rotate=\"30\" font-size=\"20\" font-family=\"'Noto Mono'\"";
    let s = read(ONE, &format!("{head}>ab\u{200c}cd</text>"));
    let mut d = drawn(&fonts, &s, &as_is);
    let next = d.chars[3].start;
    (d.chars[2].start, d.chars[2].end, d.chars[2].rotation) = (next, next, 0.0);
    assert!(matches!(judge(&fonts, &s, &d).unwrap(), Verdict::Near(..)));
    (d.chars[2].start[1], d.chars[2].end[1]) = (next[1] + 0.05, next[1] + 0.05);
    assert!(matches!(judge(&fonts, &s, &d).unwrap(), Verdict::Bad(..)));
}

/// 前へ動く記号のある音節の前の、見えない U+200C だけのまとまりは、次のかけらの頭にあってもよい。
#[test]
fn a_joiner_may_sit_at_the_next_head() {
    let fonts = Fonts::embedded().unwrap();
    let s = read(ONE, &format!("{HANGUL}>ab\u{200c}<tspan dx=\"30\">cd</tspan></text>"));
    let mut d = drawn(&fonts, &s, &as_is);
    let next = d.chars[3].start;
    (d.chars[2].start, d.chars[2].end) = (next, next);
    assert!(matches!(judge(&fonts, &s, &d).unwrap(), Verdict::Near(..)));
    (d.chars[2].start[0], d.chars[2].end[0]) = (next[0] + 3.0, next[0] + 3.0);
    assert!(matches!(judge(&fonts, &s, &d).unwrap(), Verdict::Bad(..)));
}

/// 違う書体で描いた字があっても、並びに書いた書体で描いた、合っているはずの字の幅は、違ってよいことにしない。
#[test]
fn a_listed_face_is_not_free() {
    let web = Fonts::embedded().unwrap();
    // システムの書体と同じく、並びのどれの書体かが分からない
    let mut system = Fonts::embedded().unwrap();
    system.kinds.clear();
    let of = |from: char, to: char, by: f64| {
        move |c: &TextCell, w: &Walked| {
            if (from..to).contains(&w.chars[c.chars[0] as usize]) { by } else { 0.0 }
        }
    };
    let (kana, hangul) = (('\u{3041}', '\u{3100}'), ('\u{ac00}', '\u{d7a4}'));
    let list = "<text x=\"20\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono','Mplus 1p'\"";
    let both = read(ONE, &format!("{list}>A\u{3042}\u{d55c}V</text>"));
    for fonts in [&web, &system] {
        let fine = drawn_wide(fonts, &both, &of(hangul.0, hangul.1, 5.0), &as_is);
        assert!(matches!(judge(fonts, &both, &fine).unwrap(), Verdict::Known(Reason::Fallback, _)));
        let wrong = drawn_wide(fonts, &both, &of(kana.0, hangul.1, 5.0), &as_is);
        assert!(matches!(judge(fonts, &both, &wrong).unwrap(), Verdict::Bad(..)));
    }
    // 倍率は、並びに書いた書体なら合うはず（システムの書体）
    let sized = read(ONE, &format!("{list} style=\"font-size-adjust:0.6\">A\u{3042}V</text>"));
    let wrong = drawn_wide(&system, &sized, &of(kana.0, kana.1, 5.0), &as_is);
    assert!(matches!(judge(&system, &sized, &wrong).unwrap(), Verdict::Bad(..)));
    // 並びに書いていない書体（ハングルは、どれも持たない字なので、並べ方の答えだけを替える）
    let w = sized.walk().unwrap();
    let cells = lay(&system, &w, ONE).unwrap();
    assert!(unlisted(&system, &sized, &w, &cells).unwrap().is_empty());
    let other = read(ONE, "<text x=\"20\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono'\">A\u{3042}V</text>");
    let (w, cells) = (other.walk().unwrap(), cells);
    let found: Vec<u32> = unlisted(&system, &other, &w, &cells).unwrap().iter().map(|c| c.chars[0]).collect();
    assert_eq!(found, [1]);
}

/// 節の境の残りで切れ目が消える文でも、切り過ぎと、残りの後ろの決まりの間違いは、残りを 1 字にした文で見つかる。
#[test]
fn a_cut_too_many_is_found_beside_leftovers() {
    let fonts = Fonts::embedded().unwrap();
    let head = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Mplus 1p','Noto Sans'\">abe";
    let s = read(ONE, &format!("{head}<tspan>\u{323}\u{302}</tspan><tspan dx=\"7 5\">xyz</tspan></text>"));
    // Chrome と同じに、残りが 2 字以上なら、後ろの切れ目が消える
    fn gone(cells: &mut [TextCell], w: &Walked) {
        let fused = fuse(cells, w);
        cells.copy_from_slice(&fused);
    }
    assert_eq!(settle(&fonts, &s, &gone), (Some(Reason::Shifted), false));
    // sumie の方が、書いていない所でも切って、5 px ずらす間違い（残りが 1 字になると、消えずに見える）
    let more = |cells: &mut [TextCell], w: &Walked| {
        gone(cells, w);
        if bare_chars(cells).len() < 2 {
            cells.last_mut().unwrap().origin[0] -= 5.0;
        }
    };
    assert_eq!(settle(&fonts, &s, &more), (Some(Reason::Shifted), true));
    // 小さい差で認めるのは、元を抜いた文で、残りが 1 字のときだけ
    let one = read(ONE, &format!("{head}<tspan>\u{323}</tspan><tspan dx=\"7 5\">xyz</tspan></text>"));
    for (s, done, fine) in [(&s, true, false), (&one, true, true), (&one, false, false)] {
        let done = if done { vec![Reason::Shifted] } else { Vec::new() };
        let t = Retry { s: s.clone(), done, faces: Faces::Listed };
        let next = step(&fonts, &t, &drawn(&fonts, s, &as_is), Reason::Shifted, 0.1).unwrap();
        assert_eq!(matches!(next, Next::Fine), fine, "{}", s.svg());
    }
    // 切れ目の消え方が [`fuse`] と違うもの（終わりの切れ目が消えずに残る）は、元を抜いて確かめる
    let kept = |cells: &mut [TextCell], w: &Walked| {
        let last = cells.last().unwrap().origin;
        gone(cells, w);
        cells.last_mut().unwrap().origin = last;
    };
    assert!(matches!(judge(&fonts, &s, &drawn(&fonts, &s, &kept)).unwrap(), Verdict::Known(Reason::Pulled, _)));
    // 切れ目が多いと、切り上げの分だけで 1 px を超えるので、32 個までにして確かめる
    let many = read(
        ONE,
        &format!("{head}<tspan dx=\"1.5\">\u{323}</tspan><tspan rotate=\"0\">{}</tspan></text>", "n".repeat(130)),
    );
    let w = many.walk().unwrap();
    let cut = extra(&lay(&fonts, &w, ONE).unwrap(), &w);
    assert_eq!((cut.first(), cut.last()), (Some(&36), Some(&133)));
}

/// 幅が 1/64 px の境にあるかは、色の表のある書体では、書体の 1 単位の長さの丸めの分だけ広く見る。
#[test]
fn a_color_font_reaches_the_edge_earlier() {
    let mut fonts = Fonts::embedded().unwrap();
    let text = "\u{1cf51}\u{1cf01}\u{1cf30} \u{1cf50}";
    let head = "<text x=\"563\" y=\"99\" font-size=\"41\" font-family=\"'Noto Znamenny Musical Notation'\"";
    let s = read(ONE, &format!("{head}><tspan>{text}</tspan></text>"));
    let found = |fonts: &Fonts| {
        let cells = lay(fonts, &s.walk().unwrap(), ONE).unwrap();
        let ticks = cells.last().unwrap().to * 64.0;
        ((ticks - ticks.round()).abs(), edges(fonts, &cells).len())
    };
    let (far, count) = found(&fonts);
    assert!(far > 0.006 && far < 0.03, "{far}");
    assert_eq!(count, 1);
    fonts.kinds.iter_mut().for_each(|k| k.colored = false);
    assert_eq!(found(&fonts).1, 0);
}

/// 描かない要素の字は、替える字の番号に数えない。
#[test]
fn hidden_characters_are_not_counted() {
    let s = read(
        ONE,
        &format!(
            "{HANGUL}>AV<tspan style=\"display:none\">xx</tspan>\u{d55c}n<tspan display=\"none\">y</tspan>c</text>"
        ),
    );
    let w = s.walk().unwrap();
    let mut root = s.root.clone();
    change_chars(&mut root, &w, [2u32, 4].into_iter(), Some('n'));
    let s = Sample { root, ..s };
    assert_eq!(s.walk().unwrap().chars.iter().collect::<String>(), "AVnnn");
}

/// カーニングと合字を切ってある文では、見えない字を理由にしない（どちらかを要素か機能の札で入れてあれば、理由になる）。
#[test]
fn veils_are_a_reason_only_where_shaping_joins() {
    let fonts = Fonts::embedded().unwrap();
    let wide = |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] += 5.0;
    let off = "font-kerning:none;font-variant-ligatures:none";
    for (more, inner, known) in [
        ("", "", false),
        (";font-kerning:auto", "", true),
        (";font-variant-ligatures:common-ligatures", "", true),
        (";font-variant-ligatures:no-common-ligatures", "", true),
        (";font-feature-settings:'liga' 1", "", true),
        (";font-feature-settings:'smcp' 1", "", false),
        ("", " style=\"font-kerning:normal\"", true),
    ] {
        let head = "<text x=\"9\" y=\"40\" font-family=\"'Mplus 1p'\"";
        let s = read(
            ONE,
            &format!(
                "{head} style=\"font-variant-caps:small-caps;{off}{more}\">na\u{200c}<tspan{inner}>bc</tspan></text>"
            ),
        );
        let found = reason_of(&fonts, &s, &drawn(&fonts, &s, &wide)).unwrap();
        assert_eq!(matches!(found, Verdict::Known(Reason::Veiled, _)), known, "{more}{inner}");
    }
}

/// 元を抜いた文に同じ理由がまた出たら、ほかの抜き方には進まずに書体を減らす。減らせなければ、合わない文に数える。
#[test]
fn a_reason_that_comes_back_takes_fewer_faces() {
    let fonts = Fonts::embedded().unwrap();
    let lists = [
        "font-family=\"'Mplus 1p','Noto Mono'\"",
        // 初めの書体が `n` を持たなければ、持つものまで進む
        "font-family=\"'Sumie Test Chws','Mplus 1p'\"",
    ];
    let wide = |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] += 5.0;
    for list in lists {
        let s = read(ONE, &format!("<text {list}>A\u{3042}\u{d55c}V</text>"));
        let d = drawn(&fonts, &s, &as_is);
        for reason in [Reason::Adjusted, Reason::Fallback, Reason::Veiled, Reason::Colored] {
            let t = Retry { done: vec![reason], ..Retry::new(&s) };
            let Next::Again(next) = step(&fonts, &t, &d, reason, 9.0).unwrap() else { panic!("{reason:?}") };
            let next: Vec<_> = next.iter().map(|t| (t.s.svg(), t.faces)).collect();
            let first = "<text font-family=\"'Mplus 1p'\">A&#x3042;nV</text>";
            assert_eq!(
                next,
                [(format!("<g transform=\"matrix(1 0 0 1 0 0)\">{first}</g>"), Faces::First)],
                "{reason:?}"
            );
        }
        // もう減らせない文（ハングルが残っていて、同じ理由がまた出る）
        let last = Sample { root: Elem { families: Some("'Noto Sans'".into()), ..s.root.clone() }, ..s.clone() };
        let t = Retry { done: vec![Reason::Fallback], faces: Faces::Fixed, ..Retry::new(&last) };
        let mut measure = |list: &[&Sample]| Ok(list.iter().map(|s| drawn(&fonts, s, &wide)).collect());
        let found = reason_of(&fonts, &last, &drawn(&fonts, &last, &wide)).unwrap();
        assert!(matches!(found, Verdict::Known(Reason::Fallback, _)));
        assert_eq!(dig(&fonts, vec![t], &mut measure).unwrap().left.len(), 1);
    }
}

/// 書体の名前は、続きのある別の書体の名前と取り違えない。
#[test]
fn a_longer_name_is_another_face() {
    let f = |name: &str| DomFont { family: String::new(), post_script: name.into(), web: false, glyphs: 1 };
    let same = [
        ("Helvetica", "helvetica"),
        (".SFNS-Regular_wdth_opsz110000_GRAD_wght", ".sfns-regular"),
        (".SFNS-Bold", ".sfns-regular"),
        (".SFNS-BoldItalic", ".sfns-regularitalic"),
        ("STIXTwoText_Bold", "stixtwotext"),
    ];
    for (own, name) in same {
        assert!(is_face(&f(own), name), "{own}");
    }
    let other = [
        ("HelveticaNeue", "helvetica"),
        ("Helvetica-Bold", "helvetica"),
        (".SFNS-BoldItalic", ".sfns-regular"),
        ("Helvetica", ".sfns-regular"),
        ("STIXTwoText-Italic", "stixtwotext"),
    ];
    for (own, name) in other {
        assert!(!is_face(&f(own), name), "{own}");
    }
}

/// `text` にかかる変形は、先祖のものも `viewBox` の倍率も、全部読む。別の文として読んでしまうものは、断る。
#[test]
fn every_transform_above_the_text_is_read() {
    let svg =
        |head: &str, body: &str| read_file(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {head}>{body}</svg>"));
    let text = "<text font-size=\"20\">A</text>";
    let nested = format!("<g transform=\"scale(2)\"><g><g transform=\"translate(3 4) scale(3 1)\">{text}</g></g></g>");
    let sized = "width=\"2000\" height=\"1000\" viewBox=\"0 0 125 125\"";
    let cases = [
        (svg("", text), ONE),
        (svg("", &nested), [6.0, 0.0, 0.0, 2.0]),
        (svg("", "<text transform=\"scale(16)\">A</text>"), [16.0, 0.0, 0.0, 16.0]),
        (svg(sized, &nested), [48.0, 0.0, 0.0, 16.0]),
        (svg(&format!("{sized} preserveAspectRatio=\"none\""), text), [16.0, 0.0, 0.0, 8.0]),
        (svg(&format!("{sized} preserveAspectRatio=\"xMinYMin slice\""), text), [16.0, 0.0, 0.0, 16.0]),
        (svg("viewBox=\"0 0 125 125\"", text), ONE),
    ];
    for (s, matrix) in cases {
        let s = s.unwrap();
        assert_eq!(s.matrix, matrix, "{}", s.svg());
        // 印字した文も、同じ変形で読める
        let again = read_file(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{}</svg>", s.svg())).unwrap();
        assert_eq!((again.matrix, again.svg()), (matrix, s.svg()));
    }
    let refused = [
        svg("width=\"50%\" viewBox=\"0 0 9 9\"", text),
        svg("", "<text style=\"transform:scale(2)\">A</text>"),
        svg("", &format!("<g text-rendering=\"optimizeSpeed\">{text}</g>")),
        svg("xml:lang=\"ja\"", text),
        svg("width=\"2000\" viewBox=\"0 0 100 100\"", text),
        svg("", &format!("<g dominant-baseline=\"hanging\">{text}</g>")),
        svg("", &format!("<symbol id=\"s\" viewBox=\"0 0 9 9\">{text}</symbol>")),
        svg("", &format!("<defs>{text}</defs>")),
        svg("", &format!("<g id=\"g\">{text}</g><use href=\"#g\" transform=\"scale(2)\"/>")),
        svg("", &format!("<style>@font-face{{font-family:A}}text{{dx:3}}</style>{text}")),
        svg("", "<text>A<title>B</title></text>"),
        svg("", "<text>A<textPath href=\"#p\">B</textPath></text>"),
        svg("", "<text text-anchor=\"last\">A</text>"),
        svg("", "<text style=\"text-anchor:end !important\">A</text>"),
        svg("", "<text style=\"white-space:pre-line\">A</text>"),
        svg("", "<text x=\"50%\">A</text>"),
        svg("", "<text textLength=\"9\" lengthAdjust=\"glyphs\">A</text>"),
    ];
    for (i, s) in refused.iter().enumerate() {
        assert!(s.is_err(), "{i}：{s:?}");
    }
    let kept = [
        (svg("", &format!("<style> @font-face{{font-family:A}} @font-face{{font-family:B}} </style>{text}")), "<text"),
        (svg("", "<text text-anchor=\" end\">A</text>"), "text-anchor=\"end\""),
        (svg("", "<text style=\"font:20px A;font-size:33px\">A</text>"), "font:20px A;font-size:33px"),
    ];
    for (s, part) in kept {
        let svg = s.unwrap().svg();
        assert!(svg.contains(part), "{svg}");
    }
}

/// 数でない位置と `textLength` は、書いてあるまま写り、並べ方も同じ。
#[test]
fn values_that_are_not_numbers_are_kept_as_written() {
    let fonts = Fonts::embedded().unwrap();
    let em = "<text x=\"1em 3em\" y=\"40\" font-size=\"20\" textLength=\"10em\" lengthAdjust=\"spacingAndGlyphs\" \
              style=\"letter-spacing:0.1em\"><tspan dy=\"50em\">ab</tspan>c</text>";
    let px = "<text x=\"20 60\" y=\"40\" font-size=\"20\" textLength=\"200\" lengthAdjust=\"spacingAndGlyphs\" \
              style=\"letter-spacing:2px\"><tspan dy=\"1000\">ab</tspan>c</text>";
    let (em, px) = (read(ONE, em), read(ONE, px));
    let svg = em.svg();
    for part in ["x=\"1em 3em\"", "textLength=\"10em\"", "lengthAdjust=\"spacingAndGlyphs\"", "dy=\"50em\""] {
        assert!(svg.contains(part), "{svg}");
    }
    let origins = |s: &Sample| {
        let cells = lay(&fonts, &s.walk().unwrap(), s.matrix).unwrap();
        cells.iter().map(|c| (c.origin, c.stretch, c.from, c.to)).collect::<Vec<_>>()
    };
    assert_eq!(origins(&em), origins(&px));
    // 属性と `style` の両方に書いたもの・`style` では効かない位置の属性
    let cases = [
        ("letter-spacing=\"0.1em\" style=\"letter-spacing:3px\"", "letter-spacing=\"3\""),
        ("letter-spacing=\"3\" style=\"letter-spacing:0.1em\"", "style=\"letter-spacing:0.1em\""),
        ("style=\"word-spacing:0.2em;word-spacing:3px\"", "word-spacing=\"3\""),
        ("font-size=\"20\" style=\"font-size:30\"", "font-size=\"30\""),
        ("font-size=\"20\" style=\"x:100px;dx:9\"", "font-size=\"20\""),
        ("x=\"5\" style=\"letter-spacing:0\"", "x=\"5\" letter-spacing=\"0\""),
    ];
    for (written, same) in cases {
        let [a, b] = [written, same].map(|v| origins(&read(ONE, &format!("<text y=\"40\" {v}>ab c</text>"))));
        assert_eq!(a, b, "{written}");
    }
}

/// 送りの当てはめは、違ってよい字の幅だけの違い（後ろの字・寄せ・`textLength` への響きも）を認め、ほかの所の違いが重なれば認めない。
#[test]
fn only_the_free_widths_are_fitted() {
    let fonts = Fonts::embedded().unwrap();
    let hangul = |c: &TextCell, w: &Walked| w.chars[c.chars[0] as usize] > '\u{ac00}';
    let kana = |c: &TextCell, w: &Walked| ('\u{3041}'..'\u{3100}').contains(&w.chars[c.chars[0] as usize]);
    let head = "<text x=\"300\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono','Mplus 1p'\"";
    let adjust = "style=\"font-size-adjust:0.6\"";
    let glyphs = "lengthAdjust=\"spacingAndGlyphs\"";
    let ems = "<text x=\"15em\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono','Mplus 1p'\"";
    let cases: [(String, Reason, &Pick); 9] = [
        (format!("{head}>AV\u{d55c}\u{ae00}To</text>"), Reason::Fallback, &hangul),
        (format!("{ems}>AV\u{d55c}\u{ae00}To</text>"), Reason::Fallback, &hangul),
        (format!("{head} rotate=\"90\">AV\u{d55c}\u{ae00}To</text>"), Reason::Fallback, &hangul),
        (
            format!("{head} text-anchor=\"middle\">AV\u{d55c}<tspan dx=\"3\">\u{ae00}T</tspan>o</text>"),
            Reason::Fallback,
            &hangul,
        ),
        (format!("{head} textLength=\"400\">AV\u{d55c}\u{ae00}To</text>"), Reason::Fallback, &hangul),
        (format!("{head} textLength=\"400\" {glyphs}>AV\u{d55c}\u{ae00}To</text>"), Reason::Fallback, &hangul),
        (format!("{head} letter-spacing=\"-30\">AV\u{d55c}\u{ae00}To</text>"), Reason::Fallback, &hangul),
        (format!("{head} rotate=\"40\">AV\u{d55c}\u{ae00}To</text>"), Reason::Fallback, &hangul),
        (
            format!("{head} {adjust}>AV\u{3042}<tspan textLength=\"200\" {glyphs}>\u{3044}To</tspan></text>"),
            Reason::Adjusted,
            &kana,
        ),
    ];
    for (text, reason, free) in cases {
        let s = read(ONE, &text);
        for by in [4.0, -3.0, 25.0] {
            let add = |c: &TextCell, w: &Walked| if free(c, w) { by } else { 0.0 };
            let d = drawn_wide(&fonts, &s, &add, &as_is);
            let found = judge(&fonts, &s, &d).unwrap();
            assert!(matches!(found, Verdict::Known(r, _) if r == reason), "{by}：{text}");
            assert_eq!(fitted(&fonts, &s, &d, &found).unwrap(), Fit::Good, "{by}：{text}");
            // 違ってはいけない 1 字の幅・終わりの字だけ・全部の字の並び（寄せなど）のずれ
            let wrong =
                |c: &TextCell, w: &Walked| if free(c, w) { by } else { f64::from(u8::from(c.chars[0] == 0)) * 1.7 };
            let last = |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] += 1.2;
            let all = |cells: &mut [TextCell], _: &Walked| cells.iter_mut().for_each(|c| c.origin[0] += 1.2);
            for (no, d) in [
                drawn_wide(&fonts, &s, &wrong, &as_is),
                drawn_wide(&fonts, &s, &add, &last),
                drawn_wide(&fonts, &s, &add, &all),
            ]
            .iter()
            .enumerate()
            {
                assert!(matches!(judge(&fonts, &s, d).unwrap(), Verdict::Bad(..)), "{no}・{by}：{text}");
            }
        }
    }
    // 送りが負の 1 字だけのかけらは、答えが点になるので決められない
    let s = read(ONE, &format!("{head} dx=\"0 9 9\" letter-spacing=\"-40\">\u{d55c}\u{ae00}\u{d55c}</text>"));
    let d = drawn_wide(&fonts, &s, &|_, _| 6.0, &as_is);
    let found = reason_of(&fonts, &s, &d).unwrap();
    assert_eq!(fitted(&fonts, &s, &d, &found).unwrap(), Fit::Unsure);
}

/// 当てはめの答え：理由つきになる文 `text` の、`free` の字を `by` だけ広げ、`bend` で曲げた答えのもの。
fn fit_of(fonts: &Fonts, text: &str, add: &dyn Fn(&TextCell, &Walked) -> f64, bend: &Bend) -> Fit {
    let s = read(ONE, text);
    let d = drawn_wide(fonts, &s, add, bend);
    let found = reason_of(fonts, &s, &d).unwrap();
    assert!(matches!(found, Verdict::Known(..)), "{text}");
    fitted(fonts, &s, &d, &found).unwrap()
}

/// 横に伸ばす要素では、伸びも当てはめる：全部の字の幅が違ってよいときは、回した字の縦の長さから、動かない幅が少ししかないときは、行き先を推し量って。
#[test]
fn stretches_are_fitted_too() {
    let fonts = Fonts::embedded().unwrap();
    let head = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono'\" lengthAdjust=\"spacingAndGlyphs\"";
    let hangul =
        |by: f64| move |c: &TextCell, w: &Walked| if w.chars[c.chars[0] as usize] > '\u{ac00}' { by } else { 0.0 };
    let turned = format!("{head} rotate=\"4 -6 -20\" textLength=\"300\">\u{d55c}\u{ae00}\u{d55c}\u{ae00}</text>");
    let many = format!("{head} textLength=\"30000\">A{}</text>", "\u{d55c}".repeat(120));
    for by in [7.0, -5.0] {
        for text in [&turned, &many] {
            assert_eq!(fit_of(&fonts, text, &hangul(by), &as_is), Fit::Good, "{by}：{text}");
        }
    }
    // 決まった幅の和が 0 に近いと、長さからは伸びが決まらない：決まった幅の字のうち、いちばん広い字から直に読む（`h` は間を足すと 1 px より狭い）
    for known in [" WMi.", " WMi.h"] {
        let even = format!(
            "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Noto Sans'\" letter-spacing=\"-13\" textLength=\"200\" \
             lengthAdjust=\"spacingAndGlyphs\">{known}\u{d55c}\u{d55c}</text>"
        );
        assert_eq!(fit_of(&fonts, &even, &hangul(6.0), &as_is), Fit::Good, "{known}");
    }
    // 読んだ伸びも、幅が少しだけ違ってよい字では粗いので、繰り返して詰める
    let rough = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Roboto Flex'\" style=\"font-variation-settings:'wght' 555\" \
                 textLength=\"12000\" lengthAdjust=\"spacingAndGlyphs\">amber quick folks \u{d55c}</text>";
    let mixed = |c: &TextCell, w: &Walked| if c.varied { -0.4 * c.unit } else { hangul(6.0)(c, w) };
    assert_eq!(fit_of(&fonts, rough, &mixed, &as_is), Fit::Good);
    // どの字の幅も少しずつ違ってよければ、1 字からでなく、合計から読む。幅の決まった字があれば、狭くてもそちらから
    let flex = |inner: &str| {
        format!(
            "<text x=\"9\" y=\"900\" font-size=\"400\" font-family=\"'Roboto Flex','Mplus 1p'\" \
             style=\"font-variation-settings:'wght' 555\"><tspan textLength=\"7000\" lengthAdjust=\"spacingAndGlyphs\">\
             {inner}</tspan><tspan y=\"1400\">nn</tspan><tspan x=\"9\" y=\"1900\">{}</tspan></text>",
            "n".repeat(30)
        )
    };
    let turns = |c: &TextCell, _: &Walked| if c.chars[0] < 30 && c.chars[0] % 2 == 1 { -0.45 } else { 0.45 } * c.unit;
    assert_eq!(fit_of(&fonts, &flex(&"n".repeat(30)), &turns, &as_is), Fit::Good);
    let wide = |c: &TextCell, _: &Walked| if c.varied { 0.45 * c.unit } else { 0.0 };
    let fixed = flex(&format!("<tspan font-size=\"100\">\u{6f22}</tspan>{}", "n".repeat(30)));
    assert_eq!(fit_of(&fonts, &fixed, &wide, &as_is), Fit::Good);
    // 伸ばす前の長さが短ければ、かけらの終わりの半目盛りの違いも、大きく伸びる
    let tiny = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Roboto Flex'\" letter-spacing=\"-11\" \
                style=\"font-variation-settings:'wght' 555\" textLength=\"600\" lengthAdjust=\"spacingAndGlyphs\">naen</text>";
    assert_eq!(fit_of(&fonts, tiny, &wide, &as_is), Fit::Good);
}

/// 主な書体の送りで決まる倍率（`ch-width`）は、可変の書体の送りの丸めの分だけ、ほかの書体の字の幅も変える。足した負の間は、その量を減らさない。
#[test]
fn a_rounded_ratio_reaches_the_other_faces() {
    let fonts = Fonts::embedded().unwrap();
    let of = |first: &str, adjust: &str, gap: &str| {
        let text = format!(
            "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'{first}','Mplus 1p'\" letter-spacing=\"{gap}\" \
             style=\"font-variation-settings:'wght' 555;font-size-adjust:{adjust}\">a\u{6f22}\
             <tspan style=\"font-size-adjust:ch-width 0.5\">a</tspan></text>"
        );
        let s = read(ONE, &text);
        let w = s.walk().unwrap();
        let cells = lay(&fonts, &w, ONE).unwrap();
        assert!(cells[0].varied == (first == "Roboto Flex") && !cells[1].varied);
        (roundings(&fonts, &cells, &w, &mains(&fonts, &s, &w, ONE).unwrap())[1], cells[1].size)
    };
    let (wide, em) = of("Roboto Flex", "ch-width 0.6", "0");
    // 送りの半単位（Roboto Flex は 2,048 単位）を、0 の送り（0.6 em）で割った割合
    let ratio = 0.5 / 2048.0 / 0.6 * em / 20.0;
    assert!((wide / em - ratio - 0.01 / em).abs() < 1e-5, "{wide} {em} {ratio}");
    assert!(of("Roboto Flex", "ch-width 0.6", "-15").0 >= wide);
    // その分だけ広い答えを認める（システムの書体。埋め込んだ書体では、2 つ目からの書体の幅は、いくらでも違ってよい）
    let mut system = Fonts::embedded().unwrap();
    system.kinds.clear();
    let many = format!(
        "<text x=\"9\" y=\"99\" font-size=\"90\" font-family=\"'Roboto Flex','Mplus 1p'\" \
         style=\"font-variation-settings:'wght' 555;font-size-adjust:ch-width 0.6\">{}</text>",
        "\u{6f22}".repeat(50)
    );
    let grown = |by: f64| move |c: &TextCell, _: &Walked| by * ratio * (c.to - c.from);
    assert_eq!(fit_of(&system, &many, &grown(0.8), &as_is), Fit::Good);
    let s = read(ONE, &many);
    assert!(matches!(judge(&system, &s, &drawn_wide(&system, &s, &grown(2.0), &as_is)).unwrap(), Verdict::Bad(..)));
    // ほかの寸法と、動かない書体では、大きさの切り捨ての分だけ
    for (first, adjust) in [("Roboto Flex", "cap-height 0.6"), ("Noto Sans", "ch-width 0.6")] {
        assert!(of(first, adjust, "0").0 < 0.0101, "{first} {adjust}");
    }
}

/// 1 まとまりだけのかけらの幅の正負は、sumie の並べ方と違うことがある。
#[test]
fn a_lone_cluster_may_turn_positive() {
    let fonts = Fonts::embedded().unwrap();
    let text = "<text x=\"300\" y=\"40\" dx=\"0 0 5 5 5\" font-size=\"20\" letter-spacing=\"-30\" \
                font-family=\"'Noto Mono','Mplus 1p'\" style=\"font-size-adjust:0.6\">Ae\u{304b}\u{3099}e</text>";
    let kana = |c: &TextCell, w: &Walked| if w.chars[c.chars[0] as usize] == '\u{304b}' { 25.0 } else { 0.0 };
    let w = read(ONE, text).walk().unwrap();
    let cells = lay(&fonts, &w, ONE).unwrap();
    assert!(cells[2].head && cells[2].last && cells[2].piece_chars == 2 && cells[2].to < cells[2].from);
    assert_eq!(fit_of(&fonts, text, &kana, &as_is), Fit::Good);
    // 負のままのこともある
    let kana = |c: &TextCell, w: &Walked| if w.chars[c.chars[0] as usize] == '\u{304b}' { 4.0 } else { 0.0 };
    assert_eq!(fit_of(&fonts, text, &kana, &as_is), Fit::Good);
    // 1 字だけのかけらは、答えが点でなければ正（`Ae` と `e` は負のまま）
    let single = "<text x=\"300\" y=\"40\" dx=\"0 0 5 5 5 5\" font-size=\"20\" letter-spacing=\"-30\" \
                  font-family=\"'Noto Mono','Mplus 1p'\" style=\"font-size-adjust:0.6\">Ae\u{304b}\u{3099}\u{3042}e</text>";
    let mixed = |c: &TextCell, w: &Walked| match w.chars[c.chars[0] as usize] {
        '\u{304b}' => 4.0,
        '\u{3042}' => 25.0,
        _ => 0.0,
    };
    assert_eq!(fit_of(&fonts, single, &mixed, &as_is), Fit::Good);
    // 続く字のあるかけらの頭が、負に変わることもある（次の字につながる方の端が、字の終わり）
    let turned = "<text x=\"300\" y=\"40\" font-size=\"20\" letter-spacing=\"-8\" \
                  font-family=\"'Noto Mono'\">\u{d55c}To</text>";
    let hangul = |c: &TextCell, _: &Walked| if c.chars[0] == 0 { -9.0 } else { 0.0 };
    assert_eq!(fit_of(&fonts, turned, &hangul, &as_is), Fit::Good);
    // 回した字でも、負の幅のかけらの始まりと終わりは入れ替わる
    let slanted = "<text x=\"300\" y=\"40\" rotate=\"30\" font-size=\"20\" letter-spacing=\"-30\" \
                   font-family=\"'Noto Mono','Mplus 1p'\">\u{304b}\u{3099}\u{d55c}e</text>";
    let hangul = |c: &TextCell, w: &Walked| if w.chars[c.chars[0] as usize] == '\u{d55c}' { 25.0 } else { 0.0 };
    assert_eq!(fit_of(&fonts, slanted, &hangul, &as_is), Fit::Good);
}

/// 違ってよい字は、手前の字の小さいずれを吸わない：半 px より小さくても、積もれば見つかる。
#[test]
fn a_free_width_does_not_take_up_the_shift_before_it() {
    let fonts = Fonts::embedded().unwrap();
    let text = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono','Mplus 1p'\" \
                style=\"font-size-adjust:0.6\">A\u{3042}A\u{3042}A\u{3042}A\u{3042}A\u{3042}A</text>";
    let of = |plain: f64| move |c: &TextCell, w: &Walked| if w.chars[c.chars[0] as usize] == 'A' { plain } else { 4.0 };
    assert_eq!(fit_of(&fonts, text, &of(0.0), &as_is), Fit::Good);
    assert_eq!(fit_of(&fonts, text, &of(0.3), &as_is), Fit::Bad);
}

/// 許す量は、かけらの頭から積もった分を 1 度だけ使える。
#[test]
fn an_allowance_is_used_once() {
    let fonts = Fonts::embedded().unwrap();
    let text = format!(
        "<text x=\"2\" y=\"20\" font-size=\"800\" font-family=\"'Roboto Flex'\" \
         style=\"font-variation-settings:'wght' 555,'wdth' 91\">{}</text>",
        "n".repeat(60)
    );
    // 半単位（この大きさで 0.195 px）の、`first` と `second` 倍を、11 字目と 21 字目に
    let of = |first: f64, second: f64| {
        move |c: &TextCell, _: &Walked| {
            let half = c.unit / 2.0;
            if c.chars[0] == 10 {
                first * half
            } else if c.chars[0] == 20 {
                second * half
            } else {
                0.0
            }
        }
    };
    assert_eq!(fit_of(&fonts, &text, &of(10.0, 10.0), &as_is), Fit::Good);
    assert_eq!(fit_of(&fonts, &text, &of(10.0, 20.0), &as_is), Fit::Bad);
    // 目盛りの切り上げの違いが、字の数だけ積もることはない
    let small = format!(
        "<text x=\"2\" y=\"20\" font-size=\"20\" font-family=\"'Roboto Flex'\" \
         style=\"font-variation-settings:'wght' 555\">{}</text>",
        "a".repeat(700)
    );
    let each = |c: &TextCell, _: &Walked| 0.4 * c.unit / 2.0;
    assert_eq!(fit_of(&fonts, &small, &each, &as_is), Fit::Good);
}

/// 1 字ずつのかけらでは、送りの小さな違いが、1/64 px の切り上げの 1 目盛りの違いになって積もる。
#[test]
fn a_tick_may_add_up_over_lone_chars() {
    let fonts = Fonts::embedded().unwrap();
    let of = |c: char, px: u32| {
        format!(
            "<text x=\"2\" y=\"20\" rotate=\"0\" font-size=\"{px}\" font-family=\"'Roboto Flex'\" \
             style=\"font-variation-settings:'wght' 555\">{}</text>",
            c.to_string().repeat(120)
        )
    };
    // 目盛りを少しだけ超える送りと、目盛りにちょうど載る送り
    for (text, by) in [(of('n', 10), -0.9), (of('0', 12), 0.9)] {
        let add = |c: &TextCell, _: &Walked| by * c.unit / 2.0;
        assert_eq!(fit_of(&fonts, &text, &add, &as_is), Fit::Good, "{text}");
        let last = move |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] -= 0.9 * by;
        assert_eq!(fit_of(&fonts, &text, &add, &last), Fit::Bad, "{text}");
    }
}

/// 送りの丸め方の違いの、許す量の内でも、字の幅でない所の違いは認めない。
#[test]
fn a_shift_within_the_allowance_is_an_error() {
    let mut fonts = Fonts::embedded().unwrap();
    // カーニングの表のある書体とみる
    fonts.paired.fill(true);
    let last = |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] += 1.2;
    let colored = format!(
        "<text x=\"2\" y=\"40\" rotate=\"0\" font-size=\"10.1\" font-family=\"'Noto Znamenny Musical Notation'\">{}</text>",
        "\u{1cf50}\u{1cf51}".repeat(60)
    );
    let paired = "<text x=\"2\" y=\"3000\" dx=\"0 0 5\" font-size=\"4000\" font-family=\"'Noto Sans'\">AVA</text>";
    for (text, reason) in [(&colored[..], Reason::Colored), (paired, Reason::Halved)] {
        let s = read(ONE, text);
        let d = drawn(&fonts, &s, &last);
        assert!(matches!(reason_of(&fonts, &s, &d).unwrap(), Verdict::Known(r, _) if r == reason), "{reason:?}");
        assert!(matches!(judge(&fonts, &s, &d).unwrap(), Verdict::Bad(..)), "{reason:?}");
    }
}

/// 幅が決まらない文でも、幅に依らない所（回転・縦の位置・違ってよい初めの字の始まりまで）の違いは認めない。
#[test]
fn what_no_width_moves_is_compared_first() {
    let fonts = Fonts::embedded().unwrap();
    let head = "<text x=\"300\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono'\"";
    let free = |c: &TextCell, w: &Walked| if w.chars[c.chars[0] as usize] > '\u{ac00}' { 6.0 } else { 0.0 };
    let from = |at: u32, change: fn(&mut TextCell)| {
        move |cells: &mut [TextCell], _: &Walked| cells.iter_mut().filter(|c| c.chars[0] >= at).for_each(change)
    };
    let dots = format!("{head} letter-spacing=\"-40\" dy=\"0 0 30\" rotate=\"10\">AV\u{d55c}\u{ae00}To</text>");
    let near = format!("{head} letter-spacing=\"-22\" dx=\"0 0 9 9 9\">AV\u{d55c}\u{ae00}To</text>");
    for text in [&dots, &near] {
        assert_eq!(fit_of(&fonts, text, &free, &as_is), Fit::Unsure, "{text}");
        assert_eq!(fit_of(&fonts, text, &free, &from(2, |c| c.origin[0] += 9.0)), Fit::Bad, "{text}");
        assert_eq!(fit_of(&fonts, text, &free, &from(1, |c| c.origin[0] += 9.0)), Fit::Bad, "{text}");
    }
    // 違ってよい初めの字より前の字だけ・1 つ前の塊の全部
    let second = |cells: &mut [TextCell], _: &Walked| cells[1].origin[0] += 9.0;
    assert_eq!(fit_of(&fonts, &near, &free, &second), Fit::Bad);
    let two = format!(
        "{head}>A\u{d55c}V<tspan x=\"300\" dx=\"0 9 9\" letter-spacing=\"-40\">\u{d55c}\u{ae00}\u{d55c}</tspan></text>"
    );
    let before = |cells: &mut [TextCell], _: &Walked| cells[..3].iter_mut().for_each(|c| c.origin[0] += 9.0);
    assert_eq!(fit_of(&fonts, &two, &free, &as_is), Fit::Unsure);
    assert_eq!(fit_of(&fonts, &two, &free, &before), Fit::Bad);
    let turned = |cells: &mut [TextCell], _: &Walked| cells[3].rotate += 3.0;
    let raised = |cells: &mut [TextCell], _: &Walked| cells[3].origin[1] += 3.0;
    for bend in [&turned as &Bend, &raised] {
        let s = read(ONE, &dots);
        assert!(matches!(judge(&fonts, &s, &drawn_wide(&fonts, &s, &free, bend)).unwrap(), Verdict::Bad(..)));
    }
    // 頭より左から始まる字があると、寄せが `start` でも、塊の全部が動く
    let low = format!("{head}><tspan x=\"300\">A\u{d55c}<tspan dx=\"-40\">V</tspan></tspan></text>");
    let behind = format!("{head}>AV<tspan x=\"500\">A\u{d55c}<tspan dx=\"-40\">V</tspan></tspan></text>");
    for text in [&low, &behind] {
        assert_eq!(fit_of(&fonts, text, &free, &as_is), Fit::Good, "{text}");
        let last = |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] += 1.6;
        assert_eq!(fit_of(&fonts, text, &free, &last), Fit::Bad, "{text}");
    }
    // 大きく伸ばした多くの字でも
    let wide = format!(
        "{head}>AV<tspan dx=\"1.5\" textLength=\"5000\" lengthAdjust=\"spacingAndGlyphs\">{}</tspan></text>",
        "\u{d55c}n".repeat(20)
    );
    assert_eq!(fit_of(&fonts, &wide, &free, &as_is), Fit::Good);
    let last = |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] += 1.6;
    assert_eq!(fit_of(&fonts, &wide, &free, &last), Fit::Bad);
}

/// 外の `textLength` は、`x` を書いた後ろの塊があると、中の要素の伸ばす前の幅で、間の詰め方を決める：中の字の幅が全部違ってよく、伸びが見えないと、
/// 決められない。回した字があれば決まる。詰めると、塊の頭も動く。
#[test]
fn a_hidden_stretch_is_not_an_error() {
    let fonts = Fonts::embedded().unwrap();
    let head = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Noto Mono'\"";
    let free = |c: &TextCell, w: &Walked| if w.chars[c.chars[0] as usize] > '\u{ac00}' { 6.0 } else { 0.0 };
    let glyphs = "textLength=\"40\" lengthAdjust=\"spacingAndGlyphs\"";
    let inner = |more: &str| {
        format!(
            "{head} textLength=\"70\"><tspan {glyphs} {more}\u{d55c}\u{ae00}\u{d55c}</tspan><tspan x=\"207\">Tyxo</tspan></text>"
        )
    };
    assert_eq!(fit_of(&fonts, &inner(">"), &free, &as_is), Fit::Unsure);
    assert_eq!(fit_of(&fonts, &inner("rotate=\"20\">"), &free, &as_is), Fit::Good);
    // 伸びが決まるか、外に響かなければ、ほかの違いは見つかる
    let last = |cells: &mut [TextCell], _: &Walked| cells.last_mut().unwrap().origin[0] += 3.0;
    let alone = format!("{head} {glyphs}>\u{d55c}\u{ae00}<tspan dx=\"1\">\u{d55c}</tspan></text>");
    for text in [inner("rotate=\"20\">"), inner(">A"), alone] {
        assert_eq!(fit_of(&fonts, &text, &free, &last), Fit::Bad, "{text}");
    }
    // `y` だけを書いた後ろの塊は、伸ばす前の終わりから始まる。`x` もあれば決まる。長さ 0 の字からは、伸びは読めない
    let below = |at: &str, more: &str| {
        format!("{head}><tspan {glyphs}>\u{d55c}\u{ae00}{more}</tspan><tspan {at}>To</tspan></text>")
    };
    for more in ["", "\u{200c}"] {
        assert_eq!(fit_of(&fonts, &below("y=\"70\"", more), &free, &as_is), Fit::Unsure, "{more:?}");
        assert_eq!(fit_of(&fonts, &below("x=\"90\" y=\"70\"", more), &free, &last), Fit::Bad, "{more:?}");
    }
    // 幅が少しだけ違ってよい字の答えが点でも、決められる
    let point = "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Roboto Flex'\" style=\"font-variation-settings:'wght' 555\">\
         <tspan dx=\"0 9\" letter-spacing=\"-40\">nn</tspan><tspan dx=\"60\">\u{d55c}n</tspan></text>";
    assert_eq!(fit_of(&fonts, point, &free, &as_is), Fit::Good);
    assert_eq!(fit_of(&fonts, point, &free, &last), Fit::Bad);
    // 詰めた長さより広い終わりの字も違ってよいと、`x` を書いた頭も動く
    let packed = format!("{head} textLength=\"5\">\u{d55c}AV\u{ae00}</text>");
    assert_eq!(fit_of(&fonts, &packed, &free, &as_is), Fit::Good);
}

/// 書体を固定しても同じ理由が残る文は、合わない文に数える。
#[test]
fn a_reason_left_after_everything_is_an_error() {
    let fonts = Fonts::embedded().unwrap();
    let s = read(ONE, "<text x=\"9\" y=\"40\" font-size=\"20\" font-family=\"'Noto Sans'\">A\u{d55c}V</text>");
    // 代わりの書体の字が広い
    let grown = |cells: &mut [TextCell], w: &Walked| {
        if w.chars[1] == 'n' {
            return;
        }
        cells[1].to += 5.0;
        (cells[2].from, cells[2].to) = (cells[2].from + 5.0, cells[2].to + 5.0);
    };
    assert_eq!(settle(&fonts, &s, &grown), (Some(Reason::Fallback), false));
    let last = Retry { s, done: vec![Reason::Fallback], faces: Faces::Fixed };
    let mut measure = |all: &[&Sample]| Ok(all.iter().map(|s| drawn(&fonts, s, &grown)).collect());
    let left = dig(&fonts, vec![last], &mut measure).unwrap().left;
    assert_eq!(left.len(), 1);
}

/// 太さと傾きは、まとめて書く `font` に書いてあっても、その書体を埋め込む。
#[test]
fn styled_faces_are_embedded_for_a_shorthand() {
    let fonts = Fonts::embedded().unwrap();
    let of = |css: &str| fonts.head(&format!("<text style=\"{css}\">a</text>")).len();
    assert!(of("font:bold 20px 'Noto Sans'") > of("font-size:20px;font-family:'Noto Sans'"));
}

/// まとめて書く `font` は、大きさの前・大きさと行の高さ・書体の並びに分けて読む。
#[test]
fn a_font_shorthand_is_split() {
    let cases = [
        ("20px Helvetica,'Hiragino Sans'", Some(["", "20px", "Helvetica,'Hiragino Sans'"])),
        ("italic 550 1.5em/1.2 'Noto Sans', serif", Some(["italic 550", "1.5em/1.2", "'Noto Sans', serif"])),
        ("oblique 10deg 20px / 1.2 A", Some(["oblique 10deg", "20px / 1.2", "A"])),
        ("20px/ 1.2 A", Some(["", "20px/ 1.2", "A"])),
        ("20px /1.2 A", Some(["", "20px /1.2", "A"])),
        ("bold x-large A B", Some(["bold", "x-large", "A B"])),
        ("caption", None),
        ("bold 20px", None),
        ("550 A", None),
    ];
    for (value, parts) in cases {
        assert_eq!(font_parts(value), parts, "{value}");
    }
    // 軸を動かす分だけを抜く
    for (value, kept) in [
        ("italic small-caps 550 20px A,B", "small-caps 20px A,B"),
        ("550 20px/1.2 A", "20px/1.2 A"),
        ("20px A", "20px A"),
    ] {
        let mut e = Elem { css: vec![("font".into(), value.into())], ..Elem::default() };
        retest::still(&mut e);
        assert_eq!(e.css[0].1, kept);
    }
    let of = |style: &str| {
        read_file(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><text style=\"{style}\">a</text></svg>"))
    };
    assert!(of("font:20px 'Noto Sans'").is_ok() && of("font:caption").is_err());
}

/// `font` に書いた並びの書体も、並びに書いた書体。
#[test]
fn a_shorthand_lists_its_faces() {
    let mut system = Fonts::embedded().unwrap();
    system.kinds.clear();
    let kana = |c: &TextCell, w: &Walked| if w.chars[c.chars[0] as usize] == '\u{3042}' { 5.0 } else { 0.0 };
    for list in ["font-family:'Noto Mono','Mplus 1p';font-size:20px", "font:20px 'Noto Mono','Mplus 1p'"] {
        let s = read(ONE, &format!("<text x=\"20\" y=\"40\" style=\"{list};font-size-adjust:0.6\">A\u{3042}V</text>"));
        let d = drawn_wide(&system, &s, &kana, &as_is);
        assert!(matches!(judge(&system, &s, &d).unwrap(), Verdict::Bad(..)), "{list}");
    }
}

/// `font-size-adjust` で大きさの違ってよい書体：埋め込んだ書体では自動の `opsz` を持つもの、システムの書体では、合成した太字の `system-ui`。
#[test]
fn an_adjusted_size_may_differ() {
    let web = Fonts::embedded().unwrap();
    let mut system = Fonts::embedded().unwrap();
    system.kinds.clear();
    system.names.fill(".sfns-regular".into());
    let free = |fonts: &Fonts, family: &str, css: &str| {
        let text = format!("<text font-size=\"14\" font-family=\"'{family}'\" style=\"{css}\">ab</text>");
        let w = read(ONE, &text).walk().unwrap();
        lay(fonts, &w, ONE).unwrap().iter().all(|c| unlike(fonts, &w, c))
    };
    let adjust = "font-size-adjust:0.6";
    assert!(free(&web, "Roboto Flex", adjust));
    assert!(!free(&web, "Roboto Flex", &format!("{adjust};font-optical-sizing:none")));
    assert!(!free(&web, "Roboto Flex", "") && !free(&web, "Noto Sans", adjust));
    assert!(free(&system, "Noto Sans", &format!("{adjust};font-weight:550")));
    assert!(
        !free(&system, "Noto Sans", &format!("{adjust};font-weight:600"))
            && !free(&system, "Noto Sans", "font-weight:550")
    );
}

/// Chrome の読まない属性は、`style` に書き替えずに断る。
#[test]
fn attributes_chrome_does_not_read_are_refused() {
    let of = |k: &str, v: &str| {
        read_file(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><text {k}=\"{v}\">a</text></svg>")).is_ok()
    };
    for (k, v) in [("font-weight", "700"), ("font-variant", "small-caps"), ("fill", "red"), ("letter-spacing", "2")] {
        assert!(of(k, v), "{k}");
    }
    for (k, v) in [("font-kerning", "none"), ("font-size-adjust", "0.6"), ("white-space", "pre"), ("font", "20px A")] {
        assert!(!of(k, v), "{k}");
    }
    // 位置に関わらない属性と、ほかの名前空間の属性は読み飛ばす。`a` の位置の属性は、Chrome が読まない
    let same = [
        "stroke-width=\"2\" fill-opacity=\"0.5\" clip-path=\"none\" aria-label=\"a\" data-x=\"1\" role=\"img\"",
        "xmlns:i=\"urn:i\" i:label=\"b\" i:font-size=\"99\" i:x=\"5\"",
    ];
    let head = "<svg xmlns=\"http://www.w3.org/2000/svg\">";
    let plain = read_file(&format!("{head}<text><a><tspan>a</tspan></a></text></svg>")).unwrap().svg();
    for more in same {
        let s = read_file(&format!("{head}<g {more}><text {more}><a><tspan {more}>a</tspan></a></text></g></svg>"));
        assert_eq!(s.unwrap().svg(), plain, "{more}");
    }
    for (more, fine) in
        [("x=\"5\"", false), ("rotate=\"5\"", false), ("textLength=\"5\"", false), ("font-size=\"5\"", true)]
    {
        assert_eq!(read_file(&format!("{head}<text><a {more}>a</a></text></svg>")).is_ok(), fine, "{more}");
    }
}

/// 測り直す文は、理由ごとに、元を 1 つずつ抜いたもの：どの抜き方も欠けず、ほかの字と宣言は残る。
#[test]
fn every_way_takes_out_one_cause() {
    let fonts = Fonts::embedded().unwrap();
    let mono = "font-family=\"'Noto Mono','Mplus 1p'\"";
    let flex = "font-family=\"'Roboto Flex','Mplus 1p'\"";
    let color = "font-family=\"'Noto Znamenny Musical Notation','Noto Sans'\"";
    let plus = "font-family=\"'Mplus 1p','Noto Sans'\"";
    let axes = "font-variation-settings:'wght' 555";
    // 理由・行列・文・抜いた文の全部
    let glyphs = "lengthAdjust=\"spacingAndGlyphs\"";
    let off = "font-kerning:none;font-variant-ligatures:none;text-spacing-trim:space-all;";
    let cases: [(Reason, [f64; 4], String, Vec<String>); 20] = [
        (
            Reason::Matrix,
            [0.3, 0.0, 0.0, 1.7],
            format!("<text x=\"9\" {mono}>AV</text>"),
            vec![
                format!("<g transform=\"matrix(0.3125 0 0 1.703125 0 0)\"><text x=\"9\" {mono}>AV</text></g>"),
                format!("<g transform=\"matrix(1 0 0 1 0 0)\"><text x=\"9\" {mono}>AV</text></g>"),
            ],
        ),
        (Reason::Edge, ONE, format!("<text {mono}>AV</text>"), vec![]),
        // 残りを抜いた文と、1 字にした文
        (
            Reason::Shifted,
            ONE,
            format!("<text {plus}>abe<tspan>&#x323;&#x302;</tspan><tspan dx=\"2 2\">xy</tspan></text>"),
            vec![
                format!("<text {plus}>abe<tspan></tspan><tspan dx=\"2 2\">xy</tspan></text>"),
                format!("<text {plus}>abe<tspan>&#x323;</tspan><tspan dx=\"2 2\">xy</tspan></text>"),
            ],
        ),
        // 残りを抜いた文と、きっかけ（入れ子の伸び）を抜いた文
        (
            Reason::Pulled,
            ONE,
            format!("<text {plus} letter-spacing=\"-40\">abe<tspan>&#x323;</tspan>x&#x200c;y</text>"),
            vec![
                format!("<text letter-spacing=\"-40\" {plus}>abe<tspan></tspan>x&#x200c;y</text>"),
                format!("<text letter-spacing=\"40\" {plus}>abe<tspan>&#x323;</tspan>xy</text>"),
            ],
        ),
        // 残りが 2 字以上：残りはそのままで、きっかけ（負の間・後ろの `textLength`・付く字）を抜いた文と、残りも 1 字にした文
        (
            Reason::Pulled,
            ONE,
            format!(
                "<text letter-spacing=\"-40\" {plus}>abe<tspan>&#x323;&#x302;</tspan>x&#x200c;<tspan textLength=\"90\">yz</tspan></text>"
            ),
            vec![
                format!(
                    "<text letter-spacing=\"-40\" {plus}>abe<tspan></tspan>x&#x200c;<tspan textLength=\"90\">yz</tspan></text>"
                ),
                format!("<text letter-spacing=\"40\" {plus}>abe<tspan>&#x323;&#x302;</tspan>x<tspan>yz</tspan></text>"),
                format!(
                    "<text letter-spacing=\"40\" {plus}>abe<tspan>&#x323;</tspan>x<tspan textLength=\"90\">yz</tspan></text>"
                ),
            ],
        ),
        // きっかけが、横に伸ばす要素の入れ子なら、外の 1 つだけにする
        (
            Reason::Pulled,
            ONE,
            format!(
                "<text textLength=\"300\" {glyphs} {plus}>abe<tspan>&#x323;</tspan>x<tspan textLength=\"90\" {glyphs}>yz</tspan></text>"
            ),
            vec![
                format!(
                    "<text textLength=\"300\" {glyphs} {plus}>abe<tspan></tspan>x<tspan textLength=\"90\" {glyphs}>yz</tspan></text>"
                ),
                format!("<text textLength=\"300\" {glyphs} {plus}>abe<tspan>&#x323;</tspan>x<tspan>yz</tspan></text>"),
            ],
        ),
        (
            Reason::Renumbered,
            ONE,
            format!("<text {plus}>abe<tspan>&#x323;&#x3042;</tspan>x</text>"),
            vec![
                format!("<text {plus}>abe<tspan>&#x3042;</tspan>x</text>"),
                format!("<text {plus}>abe<tspan>&#x323;n</tspan>x</text>"),
            ],
        ),
        // 前の字を替えた文と、見えない字を抜いた文
        (
            Reason::Veiled,
            ONE,
            format!("<text style=\"font-variant-caps:small-caps;\" {mono}>a&#x200c;b</text>"),
            vec![
                format!("<text style=\"font-variant-caps:small-caps;\" {mono}>1&#x200c;b</text>"),
                format!("<text style=\"font-variant-caps:small-caps;\" {mono}>ab</text>"),
                format!("<text style=\"font-variant-caps:small-caps;{off}\" {mono}>a&#x200c;b</text>"),
            ],
        ),
        (
            Reason::Veiled,
            ONE,
            format!("<text {mono}>&#x3042;&#x200c;b</text>"),
            vec![
                "<text font-family=\"'Noto Mono'\">n&#x200c;b</text>".into(),
                format!("<text {mono}>&#x3042;b</text>"),
                format!("<text style=\"{off}\" {mono}>&#x3042;&#x200c;b</text>"),
            ],
        ),
        // 要素ごとの宣言と、合字を入れる機能の札も
        (
            Reason::Veiled,
            ONE,
            format!("<text {mono}>&#x3042;&#x200c;<tspan style=\"font-feature-settings:'liga' 1;font-kerning:normal;\">b</tspan></text>"),
            vec![
                "<text font-family=\"'Noto Mono'\">n&#x200c;<tspan style=\"font-feature-settings:'liga' 1;font-kerning:normal;\">b</tspan></text>".into(),
                format!("<text {mono}>&#x3042;<tspan style=\"font-feature-settings:'liga' 1;font-kerning:normal;\">b</tspan></text>"),
                format!("<text style=\"{off}\" {mono}>&#x3042;&#x200c;<tspan style=\"font-kerning:normal;{off}\">b</tspan></text>"),
            ],
        ),
        (Reason::Foreign, ONE, format!("<text {mono}>a&#x3099;b</text>"), vec![format!("<text {mono}>anb</text>")]),
        // 書体を減らした文と、倍率を抜いた文
        (
            Reason::Adjusted,
            ONE,
            format!("<text style=\"font-size-adjust:0.6;{axes};\" {flex}>A&#x3042;</text>"),
            vec![
                "<text style=\"font-size-adjust:0.6;\" font-family=\"'Roboto Flex'\">An</text>".into(),
                format!("<text style=\"{axes};\" {flex}>A&#x3042;</text>"),
            ],
        ),
        // 書体を減らしても同じ文なら、倍率を残したまま、書体を固定する
        (
            Reason::Adjusted,
            ONE,
            "<text style=\"font-size-adjust:0.6;\" font-family=\"'Roboto Flex'\">AV</text>".into(),
            vec![
                "<text style=\"font-size-adjust:0.6;\" font-family=\"'Noto Sans'\">AV</text>".into(),
                "<text font-family=\"'Roboto Flex'\">AV</text>".into(),
            ],
        ),
        // まとめて書く `font` は、大きさと並びを残す
        (
            Reason::Adjusted,
            ONE,
            "<text style=\"font:550 20px/2 'Roboto Flex','Mplus 1p';font-size-adjust:0.6;\">A&#x3042;</text>".into(),
            vec![
                "<text style=\"font:20px/2 'Roboto Flex';font-size-adjust:0.6;\">An</text>".into(),
                "<text style=\"font:550 20px/2 'Roboto Flex','Mplus 1p';\">A&#x3042;</text>".into(),
            ],
        ),
        (
            Reason::Varied,
            ONE,
            "<text style=\"font:550 20px 'Roboto Flex','Mplus 1p';\">A&#x3042;</text>".into(),
            vec!["<text style=\"font:20px 'Roboto Flex','Mplus 1p';font-optical-sizing:none;\">A&#x3042;</text>".into()],
        ),
        // 要素ごとの軸の値も
        (
            Reason::Varied,
            ONE,
            format!("<text style=\"{axes};\" {flex}>A<tspan style=\"font-weight:300;\">V</tspan></text>"),
            vec![format!("<text style=\"font-optical-sizing:none;\" {flex}>A<tspan>V</tspan></text>")],
        ),
        // カーニングを、どの書き方でも切る
        (
            Reason::Halved,
            ONE,
            format!(
                "<text style=\"font-kerning:normal;\" {mono}>AV<tspan style=\"font-feature-settings:'kern' 1;\">To</tspan></text>"
            ),
            vec![format!("<text style=\"font-kerning:none;\" {mono}>AV<tspan>To</tspan></text>")],
        ),
        // 大きさを丸めた文と、色の表のある書体の字を替えた文
        (
            Reason::Colored,
            ONE,
            format!("<text style=\"font-size-adjust:0.6;\" font-size=\"20.3\" {color}>AV</text>"),
            vec![
                format!("<text font-size=\"20.25002025\" {color}>AV</text>"),
                format!("<text style=\"font-size-adjust:0.6;\" font-size=\"20.3\" {color}>nn</text>"),
            ],
        ),
        // 違う書体で描いた字だけ（ほかの、主でない書体の字は残す）
        (
            Reason::Fallback,
            ONE,
            format!("<text {mono}>A&#x3042;&#xd55c;V</text>"),
            vec![format!("<text {mono}>A&#x3042;nV</text>")],
        ),
        (Reason::Neighbor, ONE, format!("<text {mono}>AV</text>"), vec![]),
    ];
    for (reason, matrix, text, expect) in cases {
        let s = read(matrix, &text);
        let d = drawn(&fonts, &s, &as_is);
        let Next::Again(next) = step(&fonts, &Retry::new(&s), &d, reason, 9.0).unwrap() else {
            assert!(expect.is_empty(), "{reason:?}");
            continue;
        };
        let next: Vec<String> = next.iter().map(|t| t.s.svg()).collect();
        let whole = |t: &String| match t.starts_with("<g") {
            true => t.clone(),
            false => format!("<g transform=\"matrix(1 0 0 1 0 0)\">{t}</g>"),
        };
        assert_eq!(next, expect.iter().map(whole).collect::<Vec<_>>(), "{reason:?}");
    }
}
