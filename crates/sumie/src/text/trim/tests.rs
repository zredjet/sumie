//! 約物の分類と、詰める字の印の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::cancel::Never;
use crate::font::FaceNo;
use crate::font::outline::{Fixed, Outlines, Scratch};
use crate::font::set::{FontKey, FontSet, FontSource};
use crate::limits::FontLimits;
use crate::mem::MVec;
use crate::text::tests::{Doc, budget};

use Punct::{Middle, NarrowClose, NarrowOpen, None as No, WideClose, WideOpen};

fn ink(left: i32, right: i32, advance: i32) -> Ink {
    Ink { left, right, advance }
}

/// 字だけで決まる分類の、全部の字（Chrome 159。101 字と、珍しい括弧）。
#[test]
fn fixed_characters() {
    let rows = [
        (WideOpen, "〈《「『【〔〖〘〚〝（［｛｟"),
        (WideClose, "〉》」』】〕〗〙〛〞〟）］｝｠"),
        (Middle, "・·‧\u{3000}"),
        (NarrowOpen, "([{｢„‚⦅﹁︵༺⟨\u{2329}❨⁅⌈"),
        (NarrowClose, ")]}｣⦆﹂︶༻⟩\u{232a}❩⁆⌉"),
        (No, "！？—…ー«»‹›‟‛､｡･•,.:;\u{a0}\u{2003}漢あア ー々〜～'\"\u{200b}\u{3099}\u{fe00}1A"),
    ];
    for (want, chars) in rows {
        for c in chars.chars() {
            assert!(!needs_ink(c) && !is_quote(c));
            for quotes in [false, true] {
                assert_eq!(classify(c, None, quotes), want, "{c} U+{:04X}", u32::from(c));
                assert_eq!(classify(c, Some(ink(0, 1, 1000)), quotes), want, "{c}");
            }
        }
    }
    // 表の字のほかに、全角の開き・閉じ・中点になる字はない
    let wide = |c: char| matches!(classify(c, None, false), WideOpen | WideClose | Middle);
    let all: String = ('\0'..=char::MAX).filter(|&c| wide(c)).collect();
    assert_eq!(all.chars().count(), 14 + 15 + 4, "{all}");
}

/// 墨の箱で決まる字：箱の左（行）と右（列）を振って、Chrome 159 で読んだ格子（送り 1,000）。`、` と `：` で同じだった。
#[test]
fn ink_decides_stops() {
    let rights = [200, 400, 499, 500, 501, 550, 650, 750, 900, 1000];
    // c は閉じ・o は開き・m は中点・- はなし・空白は測っていない
    let grid = [
        (0, "cccc------"),
        (100, "cccc------"),
        (250, " cccmmmm--"),
        (350, " cccmmmm--"),
        (450, "  ccmmmmm-"),
        (499, "   cmmmmm-"),
        (500, "    oooooo"),
        (501, "     ooooo"),
        (600, "      oooo"),
        (800, "        oo"),
    ];
    let mut cases = vec![];
    for (left, row) in grid {
        for (right, want) in rights.into_iter().zip(row.chars()).filter(|r| r.1 != ' ') {
            cases.push((left, right, 1000, want));
        }
    }
    // 端と、1 em でない送り（1 em は 1,000）
    cases.extend([
        (249, 550, 1000, '-'),
        (250, 750, 1000, 'm'),
        (250, 751, 1000, '-'),
        (400, 900, 1000, 'm'),
        (400, 901, 1000, '-'),
        (499, 999, 1000, 'm'),
        (-50, 400, 1000, 'c'),
        (-100, 550, 1000, '-'),
        (0, 0, 1000, 'c'),
        (125, 375, 500, 'm'),
        (124, 375, 500, '-'),
        (200, 500, 500, '-'),
        (250, 400, 500, 'o'),
        (10, 480, 500, '-'),
        (100, 475, 900, '-'),
        (475, 800, 900, 'o'),
        (225, 675, 900, 'm'),
        (225, 676, 900, '-'),
        (300, 900, 1200, 'm'),
        (250, 700, 1200, '-'),
        (550, 1100, 1200, 'm'),
        (100, 900, 2000, 'c'),
        (500, 1500, 2000, 'm'),
    ]);
    assert_eq!(cases.len(), 70 + 23);
    for (left, right, advance, want) in cases {
        let want = match want {
            'c' => WideClose,
            'o' => WideOpen,
            'm' => Middle,
            _ => No,
        };
        for c in "、。，．：；".chars() {
            assert!(needs_ink(c));
            assert_eq!(classify(c, Some(ink(left, right, advance)), false), want, "{c} {left} {right} {advance}");
        }
    }
    assert_eq!(classify('、', None, true), No);
    // 端の値でもあふれない
    assert_eq!(classify('、', Some(ink(i32::MIN, i32::MAX, i32::MAX)), false), No);
    assert_eq!(classify('、', Some(ink(i32::MAX, i32::MIN, i32::MIN)), false), WideClose);
}

/// 引用符は、書体の 4 つの字形の組で決まる（Chrome 159 で、手作りの書体 31 通りを読んだ）。
#[test]
fn quotes_are_decided_by_the_font() {
    // 字形の形：R は右半分、L は左半分、M は真ん中、W は広い、N は墨なし（どれも 1 em）、小さい字は半角の幅、9 は 990、. は字がない
    let shape = |s: char| match s {
        'R' => Some(ink(600, 900, 1000)),
        'L' => Some(ink(100, 400, 1000)),
        'M' => Some(ink(300, 700, 1000)),
        'W' => Some(ink(100, 900, 1000)),
        'N' => Some(ink(0, 0, 1000)),
        'r' => Some(ink(250, 400, 500)),
        'l' => Some(ink(50, 200, 500)),
        '9' => Some(ink(600, 900, 990)),
        '6' => Some(ink(100, 400, 990)),
        // ちょうど半分と、1 だけ越えたもの
        'E' => Some(ink(500, 900, 1000)),
        'F' => Some(ink(100, 500, 1000)),
        'X' => Some(ink(499, 900, 1000)),
        'Y' => Some(ink(100, 501, 1000)),
        _ => None,
    };
    // “ ” ‘ ’ の順
    for (shapes, wide) in [
        ("RLRL", true),
        ("RL..", true),
        ("LLLL", false),
        ("RRRR", false),
        ("LR..", false),
        ("MMMM", false),
        ("Rl..", true),
        ("rL..", true),
        ("96..", true),
        ("WW..", false),
        ("..RL", true),
        ("RLrl", false),
        ("RLRl", false),
        ("RLrL", false),
        ("rlrl", true),
        ("rlRL", false),
        ("RLr.", false),
        ("RL.l", false),
        ("RLMM", false),
        ("RLM.", false),
        ("MMRL", false),
        ("XL..", false),
        ("RY..", false),
        ("EF..", true),
        ("R...", false),
        (".L..", false),
        ("R.R.", false),
        ("R..L", true),
        ("NN..", false),
        ("RN..", true),
        ("....", false),
    ] {
        let s: Vec<_> = shapes.chars().map(shape).collect();
        assert_eq!(wide_quotes([s[0], s[2]], [s[1], s[3]]), wide, "{shapes}");
    }
    for (c, narrow, full) in [
        ('“', NarrowOpen, WideOpen),
        ('‘', NarrowOpen, WideOpen),
        ('”', NarrowClose, WideClose),
        ('’', NarrowClose, WideClose),
    ] {
        assert!(is_quote(c));
        assert_eq!((classify(c, None, false), classify(c, None, true)), (narrow, full));
    }
}

/// 組の表の全部の枡。
#[test]
fn every_pair() {
    let all = [WideOpen, WideClose, Middle, NarrowOpen, NarrowClose, No];
    let table = ["2-----", "211-1-", "2-----", "2-----", "------", "------"];
    for (first, row) in all.into_iter().zip(table) {
        for (second, want) in all.into_iter().zip(row.chars()) {
            let want = match want {
                '1' => Pair::First,
                '2' => Pair::Second,
                _ => Pair::Neither,
            };
            assert_eq!(pair(first, second), want, "{first:?} {second:?}");
        }
    }
}

/// ヒラギノの形の字形で分けた印（詰める字を `[ ]` で囲んで返す）。値の組は、`<` から `>` までが `space-all`、`{` から `}` までが
/// `trim-start`、ほかが `normal`。`|` の次の字は `x` つき。
fn marked(text: &str) -> String {
    let mut doc = Doc::default();
    let styles = [SpacingTrim::Normal, SpacingTrim::SpaceAll, SpacingTrim::TrimStart]
        .map(|t| doc.style(&[], "", |s| s.trim = t));
    let mut now = styles[0];
    for part in text.split_inclusive(['<', '>', '{', '}']) {
        doc.text(now, part.trim_end_matches(['<', '>', '{', '}']));
        now = match part.chars().last() {
            Some('<') => styles[1],
            Some('{') => styles[2],
            _ => styles[0],
        };
    }
    let class = |c: char| {
        let shape = if matches!(c, '：' | '；') { ink(350, 650, 1000) } else { ink(50, 350, 1000) };
        classify(c, needs_ink(c).then_some(shape), false)
    };
    let classes: Vec<_> = doc.chars.iter().map(|c| class(c.c)).collect();
    let b = budget();
    let out = trimmed(&b, &doc.input(), &classes).unwrap();
    assert_eq!(out.len(), doc.chars.len());
    let one = |(c, &t): (&crate::text::input::TextChar, &bool)| if t { format!("[{}]", c.c) } else { c.c.into() };
    doc.chars.iter().zip(out.as_slice()).map(one).collect()
}

#[test]
fn runs_of_punctuation() {
    for (text, want) in [
        ("「あ」「い」", "「あ」[「]い」"),
        ("あ。」（い", "あ[。]」[（]い"),
        ("「「「", "「[「][「]"),
        ("」」」。", "[」][」][」]。"),
        ("「」", "「」"),
        ("、、", "[、]、"),
        ("・「・", "・[「]・"),
        ("」・」", "[」]・」"),
        ("：「；", "：[「]；"),
        ("(「)」)", "([「])[」])"),
        ("」(", "」("),
        ("“「”", "“[「]”"),
        ("」”「", "[」]”「"),
        // 間に字があれば詰めない
        ("」 「", "」 「"),
        ("」\u{200b}「", "」\u{200b}「"),
        ("」\u{3000}「", "[」]\u{3000}[「]"),
        // `x` の付いた字の前では詰めない（`x` の次の字からは、また詰める）
        ("」|「「", "」「[「]"),
        ("」。|」", "[」]。」"),
        // 詰める字の側の値
        ("」<「>", "」「"),
        ("<」>「", "」[「]"),
        ("<」>。", "」。"),
        ("」<。>", "[」]。"),
        // `trim-start`：全体の頭の開き
        ("{「あ}", "[「]あ"),
        ("{「}あ", "[「]あ"),
        ("{|「あ}", "[「]あ"),
        ("「{「あ}", "「[「]あ"),
        ("{あ「}", "あ「"),
        ("{「あ|い}", "「あい"),
        ("{「「|い}", "「[「]い"),
        ("{」あ}", "」あ"),
        ("{・あ}", "・あ"),
        ("{(「}", "([「]"),
        ("", ""),
    ] {
        assert_eq!(marked(text), want, "{text}");
    }
}

/// 分類の並びが足りなくても落ちず、手間は字の数に比例する。
#[test]
fn short_classes_and_work() {
    let mut doc = Doc::default();
    let s = doc.style(&[], "", |_| {});
    doc.text(s, &"「".repeat(6_000));
    let b = budget();
    let out = trimmed(&b, &doc.input(), &[WideOpen; 3]).unwrap();
    assert_eq!(out.as_slice().iter().filter(|&&t| t).count(), 2);
    let work = b.work();
    assert!(work < 6_000 * 30 && b.max_spend() < CANCEL_INTERVAL, "{work}");
    let small = Budget::new(crate::error::Stage::Build, 1_000, u64::MAX, &crate::cancel::Never);
    assert!(trimmed(&small, &doc.input(), &[WideOpen; 3]).is_err());
}

/// 実際の書体（M PLUS 1p）の字形の箱を読んで分類するまで。この書体は `halt` を持たないので Chrome は詰めない：Chrome との照らしは
/// [`ink_decides_stops`] の格子の方。
#[test]
fn classes_in_a_real_font() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/MPLUS1p-Regular.ttf");
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(std::fs::read(file).unwrap()) };
    let set = FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap();
    let b = budget();
    let face = set.face(FaceNo(0)).unwrap();
    let upem = f64::from(face.record().upem);
    let outlines = Outlines::open(&b, face).unwrap().unwrap();
    let mut scratch = Scratch::new(&b);
    let mut read = |c: char| {
        let g = face.glyph(&b, c).unwrap()?;
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        let drawn = outlines.draw(&b, &mut scratch, g, &mut Fixed, &mut verbs, &mut coords).unwrap();
        let unit = |x: f64| (x * upem).round() as i32;
        Some(ink(unit(drawn.bounds.x0), unit(drawn.bounds.x1), i32::from(face.advance(g).unwrap())))
    };
    // 箱そのもの（書体の `glyf` の点から、別の道具で読んだ値）
    assert_eq!(read('、'), Some(ink(58, 319, 1000)));
    assert_eq!(read('：'), Some(ink(453, 547, 1000)));
    for (chars, want) in [("、。，．", WideClose), ("：；", Middle)] {
        for c in chars.chars() {
            assert_eq!(classify(c, read(c), false), want, "{c}");
        }
    }
    // 引用符は欧文の幅の形
    assert!(!wide_quotes([read('“'), read('‘')], [read('”'), read('’')]));
}
