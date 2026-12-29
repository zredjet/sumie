//! 組んだ形の鍵の試験。組んだ形そのものは `tree::build::text` の試験が見る。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::unwrap_used
)]

use super::*;
use crate::cancel::Never;
use crate::doc::textflow::text_flow;
use crate::doc::walk::walk_build;
use crate::error::Stage;
use crate::limits::FontLimits;
use crate::style::ParseOptions;
use crate::text::bidi::NO_PARENT;
use crate::text::input::{Seam, Stance, TextRange, TextStyle};
use crate::text::layout::{ChunkAnchor, KeptSpaces, LengthFit};

/// `text` 1 つの、組む前の断りと、組んだ形の鍵と組版の結果の鍵。
#[derive(Debug, Clone, PartialEq)]
struct Keys {
    later: Option<Later>,
    block: Vec<u32>,
    shape: Vec<u32>,
}

/// `body` の `text` ごとに、組版の入力を `each` に渡す。
fn with_rows(
    body: &str,
    each: &mut dyn for<'b> FnMut(&'b Budget<'b>, &TextFlow<'b>, &mut TextRows<'b>) -> Result<(), Error>,
) {
    each_text(body, &mut |b, flow, rows, _, _| each(b, flow, rows));
}

type Each<'e> = dyn for<'b> FnMut(
        &'b Budget<'b>,
        &TextFlow<'b>,
        &mut TextRows<'b>,
        &mut TextMaker<'_, '_, 'b>,
        &AlongPaths<'b>,
    ) -> Result<(), Error>
    + 'e;

fn each_text(body: &str, each: &mut Each<'_>) {
    let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{body}</svg>");
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let fonts = FontSet::new(&[], &FontLimits::DEFAULT, &Never).unwrap();
    let start = core::cell::Cell::new(None);
    with_maker(&d, &fonts, &b, &mut |m| {
        walk_build(&d, d.refs.wants.as_slice(), &[], &b, &start, &mut |item| {
            let Some(s) = start.take() else { return Ok(()) };
            let flow = text_flow(&d, item, &s, m.ids(), &b)?;
            let mut rows = m.values.copy_text(&d, &flow, 1.0)?;
            let paths = AlongPaths::read_paths(&d, &flow, item.shadow, &s.base, &b)?;
            each(&b, &flow, &mut rows, m, &paths)
        })
    })
    .unwrap();
}

/// `body` の `text` ごとの鍵（組版の入力を `set` で変えたあと）。
fn keys(body: &str, set: &dyn Fn(&mut TextRows<'_>)) -> Vec<Keys> {
    let mut out = Vec::new();
    each_text(body, &mut |b, flow, rows, m, paths| {
        set(rows);
        m.write_key(flow, rows, paths, 1.0)?;
        let block = m.key.as_slice().to_vec();
        m.write_shape_key(rows)?;
        let later = later::of_flow(flow, b)?.map(|(l, _)| l);
        out.push(Keys { later, block, shape: m.key.as_slice().to_vec() });
        Ok(())
    });
    out
}

/// `direction` と行の向きだけの違う `text` は、別の組んだ形になる（値の組の番号は同じ）。組版は、どちらにも依らない。
#[test]
fn directions_have_their_own_blocks() {
    let row = "<text>1<tspan>2</tspan></text>";
    let of = |set: &dyn Fn(&mut TextRows<'_>)| keys(row, set).remove(0);
    let turn = |r: &mut TextRows<'_>, i: usize| r.spans.get_mut(i).unwrap().rtl = true;
    let mode = |m| move |r: &mut TextRows<'_>| r.mode = m;
    let all = [
        of(&|_| ()),
        of(&|r| turn(r, 0)),
        of(&|r| turn(r, 1)),
        of(&|r| (turn(r, 0), turn(r, 1)).0),
        of(&mode(WritingMode::VerticalRl)),
        of(&mode(WritingMode::VerticalLr)),
        of(&mode(WritingMode::SidewaysRl)),
        of(&mode(WritingMode::SidewaysLr)),
    ];
    for (i, a) in all.iter().enumerate() {
        for (j, b) in all.iter().enumerate() {
            assert_eq!(a.block == b.block, i == j, "{i} {j}");
            assert_eq!(a.shape, b.shape);
        }
    }
}

/// `direction`・`unicode-bidi`・要素の親子だけが違う、同じ字の `text` は、どれも別の組んだ形になる。
#[test]
fn bidi_values_have_their_own_blocks() {
    let ways = ["normal", "embed", "isolate", "bidi-override", "isolate-override", "plaintext"];
    let mut rows = Vec::new();
    for d in ["ltr", "rtl"] {
        for w in ways {
            rows.push(format!("<text direction='{d}' unicode-bidi='{w}'>12<tspan direction='ltr'>3</tspan></text>"));
            rows.push(format!("<text>12<tspan direction='{d}' unicode-bidi='{w}'>3</tspan></text>"));
        }
    }
    let (empty, close) = ("<tspan unicode-bidi='isolate'", "</tspan>");
    rows.push(format!("<text>123{empty}/>{empty}/></text>"));
    rows.push(format!("<text>123{empty}>{empty}/>{close}</text>"));
    rows.push(format!("<text>12{empty}>3{close}{empty}/></text>"));
    rows.push(format!("<text>12{empty}>3{empty}/>{close}</text>"));
    let all = keys(&rows.concat(), &|_| ());
    for (i, a) in all.iter().enumerate() {
        for (j, b) in all.iter().enumerate().skip(i + 1) {
            // 初めの 2 つは、どちらも `ltr` と `normal`（書いていないのと同じ）
            assert_eq!(a.block == b.block, (i, j) == (0, 1), "{}\n{}", rows[i], rows[j]);
        }
    }
}

/// 数字だけの `text` の、双方向の値があるか（あれば、文字の種類がラテンに決まらない。Chrome 159 で、種類の札ごとに送りの違う書体で読んだ）。
/// 組版の結果も使い回さない。
#[test]
fn digits_know_the_directions() {
    let own = |v: &str| format!("<text>1<tspan {v}>1</tspan></text>");
    let whole = |v: &str| format!("<text {v}>11</text>");
    let rows = [
        (whole(""), false),
        (whole("direction='rtl'"), true),
        (whole("unicode-bidi='bidi-override'"), true),
        (whole("unicode-bidi='isolate-override'"), true),
        (whole("unicode-bidi='isolate'"), false),
        (whole("unicode-bidi='embed'"), false),
        (whole("unicode-bidi='plaintext'"), false),
        (own("direction='rtl'"), false),
        (own("unicode-bidi='isolate'"), true),
        (own("unicode-bidi='embed'"), true),
        (own("unicode-bidi='bidi-override'"), true),
        (own("unicode-bidi='plaintext'"), true),
        (own("style='display:contents;unicode-bidi:isolate'"), false),
        ("<text>11<tspan unicode-bidi='isolate'/></text>".into(), true),
        ("<text>11<tspan display='none' unicode-bidi='isolate'>1</tspan></text>".into(), false),
    ];
    for (row, want) in rows {
        let mut seen = vec![];
        each_text(&row, &mut |b, flow, rows, m, _| {
            settle_bidi(b, flow, rows)?;
            m.write_shape_key(rows)?;
            let own = m.key.as_slice().to_vec();
            seen.push(m.values.input(rows).directed);
            rows.directed = !rows.directed;
            m.write_shape_key(rows)?;
            assert_ne!(own, m.key.as_slice());
            Ok(())
        });
        assert_eq!(seen, [want], "{row}");
    }
}

/// 段の計算に渡す要素：`unicode-bidi` の付いた、箱のある要素だけ。親は、渡す中でいちばん近い祖先。
#[test]
fn bidi_spans_skip_the_boxless_and_the_plain() {
    let body = "<text>a<tspan unicode-bidi='embed' direction='rtl'>b<tspan>c<a unicode-bidi='isolate'/>\
                <tspan style='display:contents;unicode-bidi:bidi-override'>d<tspan unicode-bidi='plaintext'>e</tspan></tspan>\
                </tspan></tspan><tspan unicode-bidi='isolate'>f</tspan></text>";
    let mut seen = Vec::new();
    with_rows(body, &mut |_, _, rows| {
        seen.extend(rows.bidi.as_slice().iter().map(|s| (s.from, s.to, s.parent, s.way, s.rtl)));
        Ok(())
    });
    assert_eq!(
        seen,
        [
            (1, 5, NO_PARENT, BidiWay::Embed, true),
            (3, 3, 0, BidiWay::Isolate, true),
            (4, 5, 0, BidiWay::Plaintext, true),
            (5, 6, NO_PARENT, BidiWay::Isolate, false),
        ]
    );
}

/// 段・差し込んだ囲みの字・見た目の順（囲みの字は、順ができてから落とす）が、Chrome の字の並びと合う。
#[test]
fn visual_order_is_that_of_chrome() {
    let mut n = 0;
    for line in include_str!("testdata/bidi.txt").lines().filter(|l| !l.starts_with('#')) {
        let (body, want) = line.split_once('\t').unwrap();
        let chunks: Vec<Vec<u32>> =
            want.split('|').map(|c| c.split_ascii_whitespace().map(|i| i.parse().unwrap()).collect()).collect();
        let (order, cuts) = visual(body);
        assert_eq!(cuts.len() + 1, chunks.len(), "{body}");
        for (k, want) in chunks.iter().enumerate() {
            let from = k.checked_sub(1).map_or(0, |k| cuts[k]);
            let to = cuts.get(k).copied().unwrap_or(u32::MAX);
            // 幅のない字（制御の字など）は、Chrome の答えに載せていない
            let got: Vec<u32> = order.iter().copied().filter(|&i| from <= i && i < to && want.contains(&i)).collect();
            assert_eq!(&got, want, "{body}");
        }
        n += 1;
    }
    assert_eq!(n, 90);
}

/// 文書 1 つ（`text` 1 つ）の、左からの字の番号と、塊の切れ目。
fn visual(body: &str) -> (Vec<u32>, Vec<u32>) {
    let mut out = (Vec::new(), Vec::new());
    with_rows(body, &mut |b, flow, rows| {
        settle_places(b, flow, rows, 1.0)?;
        let marks = settle_bidi(b, flow, rows)?;
        let (chars, marks) = (rows.chars.as_slice(), marks.as_slice());
        let mut row: Vec<(u32, u8, Option<u32>)> = marks.iter().map(|m| (m.at, m.level, None)).collect();
        row.extend((0..).zip(chars).map(|(i, c)| (i, c.level, Some(i))));
        // 囲みの字は、その番号の字の前
        row.sort_by_key(|&(at, _, c)| (at, c.is_some()));
        let levels: Vec<u8> = row.iter().map(|r| r.1).collect();
        let mut order = MVec::new(b);
        crate::unicode::bidi::visual_order(b, &levels, &mut order)?;
        out.0 = order.as_slice().iter().filter_map(|&i| row[i as usize].2).collect();
        out.1 = (1..).zip(&chars[1..]).filter(|(_, c)| c.placed).map(|(i, _)| i).collect();
        Ok(())
    });
    out
}

/// まだ描かない機能だけが違う 2 つの `text` は、断るか、鍵が違う。断りの行を消したのに、値を鍵に入れ忘れると、隣の `text` の形を使い回す。
/// 値の組の数が同じ 2 つを並べる（数が違えば、値が鍵になくても鍵は別になる）。飾りの線など、鍵に入れないと決めたものは、消した単位がここから外す。
#[test]
fn refused_or_keyed_apart() {
    let path = "<path id='p' d='M0 5H99'/><path id='q' d='M0 5V99'/>";
    for (one, two) in [
        ("<text><tspan>ab</tspan></text>", "<text><textPath href='#p'>ab</textPath></text>"),
        ("<text><textPath href='#p'>ab</textPath></text>", "<text><textPath href='#q'>ab</textPath></text>"),
        (
            "<text><textPath href='#p'>ab</textPath></text>",
            "<text><textPath href='#p' startOffset='9'>ab</textPath></text>",
        ),
        (
            "<text><textPath href='#p'>ab</textPath></text>",
            "<text><textPath href='#p' side='right'>ab</textPath></text>",
        ),
        ("<text><textPath path='M0 5H99'>ab</textPath></text>", "<text><textPath path='M0 5V99'>ab</textPath></text>"),
        ("<text>ab</text>", "<text writing-mode='vertical-rl'>ab</text>"),
        ("<text writing-mode='vertical-rl'>ab</text>", "<text writing-mode='sideways-rl'>ab</text>"),
        (
            "<text writing-mode='vertical-rl'>ab</text>",
            "<text writing-mode='vertical-rl' style='text-orientation:upright'>ab</text>",
        ),
        ("<text>ab</text>", "<text direction='rtl'>ab</text>"),
        ("<text>a<tspan>b</tspan></text>", "<text>a<tspan direction='rtl' unicode-bidi='embed'>b</tspan></text>"),
        ("<text direction='rtl'>ab</text>", "<text direction='rtl' unicode-bidi='bidi-override'>ab</text>"),
        (
            "<text direction='rtl' unicode-bidi='embed'>ab</text>",
            "<text direction='rtl' unicode-bidi='bidi-override'>ab</text>",
        ),
        (
            "<text>a<tspan direction='rtl' unicode-bidi='embed'>b</tspan></text>",
            "<text>a<tspan direction='rtl' unicode-bidi='isolate'>b</tspan></text>",
        ),
        ("<text>ab</text>", "<text dominant-baseline='middle'>ab</text>"),
        ("<text dominant-baseline='hanging'>ab</text>", "<text dominant-baseline='middle'>ab</text>"),
        (
            "<text>a<tspan alignment-baseline='hanging'>b</tspan></text>",
            "<text>a<tspan alignment-baseline='middle'>b</tspan></text>",
        ),
        ("<text>a<tspan>b</tspan></text>", "<text>a<tspan baseline-shift='5'>b</tspan></text>"),
        ("<text>a<tspan baseline-shift='9'>b</tspan></text>", "<text>a<tspan baseline-shift='5'>b</tspan></text>"),
        ("<text>ab</text>", "<text text-decoration='underline'>ab</text>"),
    ] {
        let of = keys(&[path, one, two].concat(), &|_| ());
        let [a, b] = of.as_slice() else { panic!("{one}") };
        assert!(a.later.is_some() || b.later.is_some() || a.block != b.block, "{one}\n{two}");
    }
}

const MODES: [WritingMode; 5] = [
    WritingMode::Horizontal,
    WritingMode::VerticalRl,
    WritingMode::VerticalLr,
    WritingMode::SidewaysRl,
    WritingMode::SidewaysLr,
];

const WAYS: [BidiWay; 6] = [
    BidiWay::Normal,
    BidiWay::Embed,
    BidiWay::Isolate,
    BidiWay::Override,
    BidiWay::IsolateOverride,
    BidiWay::Plaintext,
];

/// 要素の語は、欄の値の組ごとに違う。
#[test]
fn span_words_keep_every_field() {
    let none = TextRange { from: 0, to: 0 };
    let (mut seen, mut n) = (std::collections::BTreeSet::new(), 0);
    for fit in [LengthFit::Spacing, LengthFit::SpacingAndGlyphs] {
        for anchor in [ChunkAnchor::Start, ChunkAnchor::Middle, ChunkAnchor::End] {
            for keeps in [KeptSpaces::None, KeptSpaces::Pre, KeptSpaces::Wrap] {
                let ways = [false, true].into_iter().flat_map(|r| WAYS.map(|w| (r, w)));
                for ((rtl, way), mode) in ways.flat_map(|w| MODES.map(|m| (w, m))) {
                    let s = PlaceSpan {
                        chars: none,
                        x: none,
                        y: none,
                        dx: none,
                        dy: none,
                        rotate: none,
                        length: 0.0,
                        fit,
                        anchor,
                        keeps,
                        rtl,
                        pad: [0; 4],
                    };
                    seen.insert(span_word(&s, way, mode));
                    n += 1;
                }
            }
        }
    }
    assert_eq!(seen.len(), n);
}

/// 字の語は、欄のビットが重ならない。段か境だけの違う字は、別の組版になる。
#[test]
fn char_words_keep_every_field() {
    let zero = TextChar::new('\0', 0);
    let parts = [
        TextChar { c: char::MAX, ..zero },
        TextChar { level: 126, ..zero },
        TextChar { level: 1, ..zero },
        TextChar { seam: Seam::Shaping, ..zero },
        TextChar { seam: Seam::Joining, ..zero },
        TextChar { apart: true, ..zero },
        TextChar { placed: true, ..zero },
    ]
    .map(|c| char_word(&c));
    assert!(parts.iter().all(|&w| w != 0));
    assert_eq!(parts.iter().fold(0, |a, w| a ^ w), parts.iter().sum::<u32>());
    let full = TextChar { c: char::MAX, style: 0, placed: true, apart: true, level: 126, seam: Seam::Joining };
    assert_eq!(char_word(&full), parts[0] | parts[1] | parts[4] | parts[5] | parts[6]);
    let levels: std::collections::BTreeSet<u32> =
        (0..=126).map(|level| char_word(&TextChar { level, ..zero })).collect();
    assert_eq!(levels.len(), 127);
    let of = |set: fn(&mut TextChar)| keys("<text>ab</text>", &|r| set(r.chars.get_mut(1).unwrap())).remove(0).shape;
    let plain = of(|_| ());
    let sets: [fn(&mut TextChar); 3] = [|c| c.level = 2, |c| c.seam = Seam::Shaping, |c| c.seam = Seam::Joining];
    for set in sets {
        assert_ne!(of(set), plain);
    }
}

/// 向きと縦の欄は、空いていたバイトに入る（表の大きさ＝見積もりの確保の量が変わらない）。
#[test]
fn rows_keep_their_sizes() {
    let sizes = [size_of::<TextChar>(), size_of::<PlaceSpan>(), size_of::<ShapedRun>(), size_of::<TextStyle>()];
    assert_eq!(sizes, [12, 64, 56, 112]);
    assert_eq!(size_of::<Stance>(), 1);
}
