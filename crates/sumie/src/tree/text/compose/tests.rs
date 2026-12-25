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
use crate::text::input::{Seam, Stance, TextRange, TextStyle};
use crate::text::layout::{ChunkAnchor, KeptSpaces, LengthFit};

/// `text` 1 つの、組む前の断りと、組んだ形の鍵と組版の結果の鍵。
#[derive(Debug, Clone, PartialEq)]
struct Keys {
    later: Option<Later>,
    block: Vec<u32>,
    shape: Vec<u32>,
}

/// `body` の `text` ごとの鍵（組版の入力を `set` で変えたあと）。
fn keys(body: &str, set: &dyn Fn(&mut TextRows<'_>)) -> Vec<Keys> {
    let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{body}</svg>");
    let d = crate::doc::parse(svg.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let fonts = FontSet::new(&[], &FontLimits::DEFAULT, &Never).unwrap();
    let start = core::cell::Cell::new(None);
    let mut out = Vec::new();
    with_maker(&d, &fonts, &b, &mut |m| {
        walk_build(&d, d.refs.wants.as_slice(), &[], &b, &start, &mut |item| {
            let Some(s) = start.take() else { return Ok(()) };
            let flow = text_flow(&d, item, &s, m.ids(), &b)?;
            let mut rows = m.values.copy_text(&d, &flow, 1.0)?;
            set(&mut rows);
            m.write_key(&flow, &rows, 1.0)?;
            let block = m.key.as_slice().to_vec();
            m.write_shape_key(&rows)?;
            let later = later::of_flow(&flow, &b)?.map(|(l, _)| l);
            out.push(Keys { later, block, shape: m.key.as_slice().to_vec() });
            Ok(())
        })
    })
    .unwrap();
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
            "<text writing-mode='vertical-rl' text-orientation='upright'>ab</text>",
        ),
        ("<text writing-mode='vertical-lr'>ab</text>", "<text writing-mode='vertical-rl'>ab</text>"),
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

/// 要素の語は、欄の値の組ごとに違い、`unicode-bidi` のために空けたビット（終わりのバイトの 1〜3）には何も書かない。
#[test]
fn span_words_keep_every_field() {
    let none = TextRange { from: 0, to: 0 };
    let (mut seen, mut n) = (std::collections::BTreeSet::new(), 0);
    for fit in [LengthFit::Spacing, LengthFit::SpacingAndGlyphs] {
        for anchor in [ChunkAnchor::Start, ChunkAnchor::Middle, ChunkAnchor::End] {
            for keeps in [KeptSpaces::None, KeptSpaces::Pre, KeptSpaces::Wrap] {
                for (rtl, mode) in [false, true].into_iter().flat_map(|r| MODES.map(|m| (r, m))) {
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
                    let word = span_word(&s, mode);
                    assert_eq!(word >> 24 & 0b1110, 0);
                    seen.insert(word);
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
