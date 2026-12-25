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
use crate::font::spec::cjk_lang;
use crate::limits::FontLimits;
use crate::mem::MVec;
use crate::text::input::{FeatureValue, TextRange};
use crate::text::tests::{Doc, budget, digest, every_char};

use Punct::{Middle, NarrowClose, NarrowOpen, None as No, WideClose, WideOpen};

fn ink(left: i32, right: i32, advance: i32) -> Ink {
    Ink { left, right, advance }
}

/// 全角の引用符の字形。
const FULL_QUOTES: [(char, Ink); 2] =
    [('“', Ink { left: 600, right: 900, advance: 1000 }), ('”', Ink { left: 100, right: 400, advance: 1000 })];

/// `held` の字だけを持つ書体の表。
fn shapes(held: &[(char, Ink)]) -> PunctShapes {
    PunctShapes::new(|c| Ok(held.iter().find(|h| h.0 == c).map(|h| h.1))).unwrap()
}

/// 分類の字形に `locl` を引く文字の種類：言語の札だけで決まる（Chrome 159 で、26 の札と前の字 6 通り）。
#[test]
fn scripts_for_local_forms() {
    let b = budget();
    for (langs, want) in [
        (&["", "ja", "ja-JP", "JA", "ja_JP", "ja-Hira", "ja-Kana"][..], Script::KANA),
        (&["ko", "ko-KR", "ko-Kore", "ko-Hang"], Script::HANG),
        (
            &["zh", "zh-Hans", "zh-Hant", "zh-TW", "zh-HK", "en", "fr", "vi", "th", "yue", "ja-Latn", "ko-Latn"],
            Script::HANI,
        ),
    ] {
        for lang in langs {
            let lang = lang.as_bytes();
            assert_eq!(locl_script(lang, cjk_lang(&b, lang).unwrap()), want, "{lang:?}");
        }
    }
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
            for held in [&[][..], &FULL_QUOTES] {
                assert_eq!(shapes(held).classify(c), want, "{c} U+{:04X}", u32::from(c));
            }
        }
    }
    // 表の字のほかに、全角の開き・閉じ・中点になる字はない
    let none = shapes(&[]);
    let wide = |c: char| matches!(none.classify(c), WideOpen | WideClose | Middle);
    let all: String = every_char().filter(|&c| wide(c)).collect();
    assert_eq!(all.chars().count(), 14 + 15 + 4, "{all}");
    // 詰めうる字は、全角の開きか閉じになりうる字の全部
    let filled = [('、', ink(0, 400, 1000)), ('：', ink(0, 400, 1000)), ('；', ink(0, 400, 1000))];
    let full = shapes(&[&filled[..], &FULL_QUOTES].concat());
    for c in every_char() {
        assert_eq!(may_trim(c), matches!(full.classify(c), WideOpen | WideClose), "{c}");
    }
    assert_eq!(digest(every_char().map(|c| none.classify(c) as u32)), 1_578_597_680_656_272_092);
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
            let class = shapes(&[(c, ink(left, right, advance))]).classify(c);
            assert_eq!(class, want, "{c} {left} {right} {advance}");
        }
    }
    // 端の値でもあふれない
    assert_eq!(shapes(&[('、', ink(i32::MIN, i32::MAX, i32::MAX))]).classify('、'), No);
    assert_eq!(shapes(&[('、', ink(i32::MAX, i32::MIN, i32::MIN))]).classify('、'), WideClose);
}

/// `、。，．` は 4 字で 1 つに決まり、`：` と `；` は 1 字ずつ（Chrome 159 で、手作りの書体の字を減らしたり、形を変えたりして読んだ）。
#[test]
fn stops_are_decided_together() {
    let (left, middle, right, wide) =
        (ink(50, 350, 1000), ink(350, 650, 1000), ink(650, 950, 1000), ink(100, 900, 1000));
    let narrow = ink(50, 350, 800);
    for (held, stops, colons) in [
        (vec![('、', left)], WideClose, [No, No]),
        (vec![('．', left)], WideClose, [No, No]),
        (vec![('、', left), ('。', left)], WideClose, [No, No]),
        (vec![('，', middle)], Middle, [No, No]),
        (vec![('、', right), ('。', right), ('，', right), ('．', right)], WideOpen, [No, No]),
        (vec![('、', left), ('。', left), ('，', middle), ('．', left)], No, [No, No]),
        (vec![('、', left), ('。', left), ('，', left), ('．', wide)], No, [No, No]),
        (vec![('、', left), ('。', left), ('，', left), ('．', narrow)], No, [No, No]),
        // 分類がそろわなくなったあとで、もとの形が続いても戻らない
        (vec![('、', left), ('。', middle), ('，', left), ('．', left)], No, [No, No]),
        (vec![('、', wide), ('。', left), ('，', left), ('．', left)], No, [No, No]),
        // 墨のない字形は、左寄りと同じ
        (vec![('、', left), ('。', ink(0, 0, 1000))], WideClose, [No, No]),
        (vec![('：', middle), ('；', left)], No, [Middle, WideClose]),
        (vec![('、', left), ('：', wide), ('；', middle)], WideClose, [No, Middle]),
        (vec![], No, [No, No]),
    ] {
        let s = shapes(&held);
        assert_eq!("、。，．".chars().map(|c| s.classify(c)).collect::<Vec<_>>(), [stops; 4], "{held:?}");
        assert_eq!(['：', '；'].map(|c| s.classify(c)), colons, "{held:?}");
    }
    let failed = PunctShapes::new(|c| if c == '；' { Err(crate::error::Error::Cancelled) } else { Ok(None) });
    assert!(failed.is_err());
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
    let (narrow, full) = (shapes(&[]), shapes(&FULL_QUOTES));
    assert_eq!(['“', '‘', '”', '’'].map(|c| narrow.classify(c)), [NarrowOpen, NarrowOpen, NarrowClose, NarrowClose]);
    assert_eq!(['“', '‘', '”', '’'].map(|c| full.classify(c)), [WideOpen, WideOpen, WideClose, WideClose]);
}

/// 組の表の全部の枡：`1` は前の字、`2` は後ろの字を詰める。
#[test]
fn every_pair() {
    let all = [WideOpen, WideClose, Middle, NarrowOpen, NarrowClose, No];
    let table = ["2-----", "211-1-", "2-----", "2-----", "------", "------"];
    for (first, row) in all.into_iter().zip(table) {
        for (second, want) in all.into_iter().zip(row.chars()) {
            let got = (first == WideClose && second.trims_before(), second == WideOpen && first.trims_next());
            assert_eq!(got, (want == '1', want == '2'), "{first:?} {second:?}");
        }
    }
}

/// ヒラギノの形の書体。
fn hiragino() -> PunctShapes {
    let (left, middle) = (ink(50, 350, 1000), ink(350, 650, 1000));
    shapes(&[('、', left), ('。', left), ('，', left), ('．', left), ('：', middle), ('；', middle)])
}

/// `font` の書体で組んだ印（詰める字を `[ ]` で囲んで返す）。値の組は、`<` から `>` までが `space-all`、`{` から `}` までが
/// `trim-start`、ほかが `normal`。`|` の次の字は `x` つき。
fn marked_in(text: &str, font: impl Fn(char) -> PunctShapes) -> String {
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
    let b = budget();
    let mut asked = vec![];
    let out = trimmed(&b, &doc.input(), &mut StyleBook::new(&b), |i| {
        asked.push(i);
        Ok(font(doc.chars[i].c))
    })
    .unwrap();
    assert_eq!(out.len(), doc.chars.len());
    // 書体を聞くのは、詰めうる字に 1 度ずつ
    assert!(asked.is_sorted_by(|a, b| a < b) && asked.iter().all(|&i| may_trim(doc.chars[i].c)), "{asked:?}");
    let one = |(c, &t): (&crate::text::input::TextChar, &bool)| if t { format!("[{}]", c.c) } else { c.c.into() };
    doc.chars.iter().zip(out.as_slice()).map(one).collect()
}

fn marked(text: &str) -> String {
    marked_in(text, |_| hiragino())
}

/// 隣の字の分類は、詰める字を描く書体で見る（Chrome 159。欧文の書体が引用符を描き、中文の書体が括弧を描く形など）。
#[test]
fn neighbours_are_seen_by_the_trimmed_font() {
    let (left, right) = (ink(50, 350, 1000), ink(650, 950, 1000));
    let latin = shapes(&[('“', ink(50, 300, 350)), ('”', ink(50, 300, 350))]);
    let chinese = shapes(&FULL_QUOTES);
    // 引用符は欧文の書体、ほかは、全角の引用符も持つ中文の書体
    let mixed = |c: char| if matches!(c, '“' | '”') { latin } else { chinese };
    assert_eq!(marked_in("”（", mixed), "”[（]");
    assert_eq!(marked_in("”（", |_| latin), "”（");
    assert_eq!(marked_in("（“", mixed), "（“");
    assert_eq!(marked_in("（“", |_| chinese), "（[“]");
    assert_eq!(marked_in("）“", mixed), "）“");
    assert_eq!(marked_in("）“", |c| if c == '“' { chinese } else { latin }), "）[“]");
    // 句読点の寄りが違う 2 つの書体：両方が詰まるか、どちらも詰まらない
    let (low, high) = (shapes(&[('、', left)]), shapes(&[('、', right)]));
    assert_eq!(marked_in("」、", |c| if c == '」' { low } else { high }), "[」][、]");
    assert_eq!(marked_in("」、", |c| if c == '」' { high } else { low }), "」、");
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
        // `unicode-bidi` の付いた要素の境でも詰めない。段の替わり目と、倍率が 1 でない節の頭では詰める
        ("」┊「", "」「"),
        ("」┃「", "」「"),
        ("（┊（（", "（（[（]"),
        ("」⇄「", "」[「]"),
        ("」¦「", "」[「]"),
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
        // 引用符は、書体が全角の形でなくても
        ("{“あ}", "[“]あ"),
        ("{‘「}", "[‘][「]"),
        ("{”あ}", "”あ"),
        ("“あ", "“あ"),
        ("", ""),
    ] {
        assert_eq!(marked(text), want, "{text}");
    }
}

/// `font-feature-settings` の並び（名前と値）。
type Settings<'a> = &'a [(&'a [u8; 4], u32)];

/// 字の幅を自分で決める値の組の字は、詰めない。見るのは詰める字の側だけ（`」「`・`・「`・`「「` は後の字、`））`・`」・`・`」。` は前の字）。
#[test]
fn styles_that_fix_their_widths() {
    let mark = |parts: &[(&str, SpacingTrim, Settings<'_>, u32)]| {
        let mut doc = Doc::default();
        for &(text, trim, list, variants) in parts {
            let from = doc.features.len() as u32;
            doc.features.extend(list.iter().map(|&(tag, value)| FeatureValue { tag: Tag(*tag), value }));
            let features = TextRange { from, to: doc.features.len() as u32 };
            let no = doc.style(&[], "", |s| (s.trim, s.features, s.variants) = (trim, features, variants));
            doc.text(no, text);
        }
        let b = budget();
        let out = trimmed(&b, &doc.input(), &mut StyleBook::new(&b), |_| Ok(hiragino())).unwrap();
        let one = |(c, &t): (&crate::text::input::TextChar, &bool)| if t { format!("[{}]", c.c) } else { c.c.into() };
        doc.chars.iter().zip(out.as_slice()).map(one).collect::<String>()
    };
    use SpacingTrim::{Normal, SpaceAll, TrimStart};
    let text = "漢」「字）。漢（「字、。";
    let (usual, all) = ("漢」[「]字[）]。漢（[「]字[、]。", text);
    let one = |list: Settings<'_>, variants: u32| mark(&[(text, Normal, list, variants)]);
    for tag in [b"halt", b"hwid", b"palt", b"pwid", b"qwid", b"twid", b"valt", b"vhal", b"vpal"] {
        assert_eq!(one(&[(tag, 1)], 0), all, "{tag:?}");
        assert_eq!(one(&[(tag, 2)], 0), all, "{tag:?}");
        assert_eq!(one(&[(tag, 0)], 0), usual, "{tag:?}");
        // 同じ名前は後の値
        assert_eq!(one(&[(tag, 1), (b"kern", 1), (tag, 0)], 0), usual, "{tag:?}");
        assert_eq!(one(&[(tag, 0), (b"kern", 0), (tag, 1)], 0), all, "{tag:?}");
    }
    assert_eq!(one(&[(b"palt", 1), (b"halt", 0)], 0), all);
    for tag in
        [b"fwid", b"ruby", b"vert", b"vrt2", b"chws", b"vchw", b"kern", b"trad", b"jp78", b"ss01", b"liga", b"tnum"]
    {
        assert_eq!(one(&[(tag, 1)], 0), usual, "{tag:?}");
    }
    use crate::text::input::variants::{FULL_WIDTH, JIS78, PROPORTIONAL_WIDTH, RUBY, SIMPLIFIED};
    assert_eq!(one(&[], PROPORTIONAL_WIDTH), all);
    assert_eq!(one(&[(b"pwid", 0)], PROPORTIONAL_WIDTH | RUBY), all);
    assert_eq!(one(&[], FULL_WIDTH | JIS78 | RUBY), usual);
    assert_eq!(one(&[], SIMPLIFIED), usual);
    // 片側だけ
    let on: Settings<'_> = &[(b"palt", 1)];
    for (a, b, [first, second]) in [
        ("漢」", "「字", ["漢」[「]字", "漢」「字"]),
        ("漢・", "「字", ["漢・[「]字", "漢・「字"]),
        ("漢「", "「字", ["漢「[「]字", "漢「「字"]),
        ("漢）", "）字", ["漢））字", "漢[）]）字"]),
        ("漢」", "・字", ["漢」・字", "漢[」]・字"]),
        ("漢」", "。字", ["漢」。字", "漢[」]。字"]),
    ] {
        assert_eq!(mark(&[(a, Normal, on, 0), (b, Normal, &[], 0)]), first);
        assert_eq!(mark(&[(a, Normal, &[], 0), (b, Normal, on, 0)]), second);
    }
    // 頭も
    assert_eq!(mark(&[("「漢」「", TrimStart, &[], 0)]), "[「]漢」[「]");
    assert_eq!(mark(&[("「漢」「", TrimStart, on, 0)]), "「漢」「");
    assert_eq!(mark(&[("「漢」「", TrimStart, &[], PROPORTIONAL_WIDTH)]), "「漢」「");
    assert_eq!(mark(&[("「漢」「", SpaceAll, &[(b"palt", 0)], 0)]), "「漢」「");
    assert_eq!(mark(&[("「", TrimStart, &[], 0), ("漢」「", Normal, on, 0)]), "[「]漢」「");
}

/// 長い feature の並びを受け継ぐ値の組が、字ごとに替わっても、並びを読むのは 1 度だけ。
#[test]
fn long_feature_lists_are_read_once() {
    let work = |n: usize| {
        let mut doc = Doc::default();
        doc.features = vec![FeatureValue { tag: Tag(*b"kern"), value: 1 }; n];
        for _ in 0..n {
            let no = doc.style(&[], "", |s| s.features = TextRange { from: 0, to: n as u32 });
            doc.text(no, "「");
        }
        let b = budget();
        let out = trimmed(&b, &doc.input(), &mut StyleBook::new(&b), |_| Ok(hiragino())).unwrap();
        assert_eq!(out.as_slice().iter().filter(|&&t| t).count(), n - 1);
        assert!(b.max_spend() < CANCEL_INTERVAL);
        b.work()
    };
    let (small, large) = (work(1_000), work(8_000));
    assert!(large < small * 9, "{small} {large}");
}

/// 長い feature の並びを、1 字ずつの `text` の多くが受け継いでも、文書で 1 度だけ読む。読む分は払う。
#[test]
fn feature_lists_are_read_once_in_a_document() {
    let work = |texts: usize, long: usize| {
        let mut doc = Doc::default();
        doc.features = vec![FeatureValue { tag: Tag(*b"kern"), value: 1 }; long];
        let no = doc.style(&[], "", |s| s.features = TextRange { from: 0, to: long as u32 });
        doc.text(no, &"「".repeat(texts));
        let b = budget();
        let mut book = StyleBook::new(&b);
        for chars in doc.chars.chunks(1) {
            let one = TextInput { chars, ..doc.input() };
            assert_eq!(trimmed(&b, &one, &mut book, |_| Ok(hiragino())).unwrap().as_slice(), [false]);
        }
        assert!(b.max_spend() < CANCEL_INTERVAL);
        b.work()
    };
    let (few, many) = (work(1, 50_000) - work(1, 0), work(2_000, 50_000) - work(2_000, 0));
    assert_eq!(few, 50_000 * crate::cost::WIDTH_FEATURE);
    assert_eq!(many, few);
}

/// 手間は字の数に比例する。番号の外れた値の組の字は詰めず、書体も聞かない。
#[test]
fn work_and_bad_styles() {
    let mut doc = Doc::default();
    let s = doc.style(&[], "", |_| {});
    doc.text(s, &"「".repeat(6_000));
    let b = budget();
    let out = trimmed(&b, &doc.input(), &mut StyleBook::new(&b), |_| Ok(hiragino())).unwrap();
    assert_eq!(out.as_slice().iter().filter(|&&t| t).count(), 5_999);
    let work = b.work();
    assert!(work < 6_000 * 30 && b.max_spend() < CANCEL_INTERVAL, "{work}");
    let small = Budget::new(crate::error::Stage::Build, 1_000, u64::MAX, &crate::cancel::Never);
    assert!(trimmed(&small, &doc.input(), &mut StyleBook::new(&small), |_| Ok(hiragino())).is_err());
    doc.chars.truncate(2);
    doc.chars[1].style = 9;
    let out = trimmed(&b, &doc.input(), &mut StyleBook::new(&b), |i| {
        if i == 0 { Ok(hiragino()) } else { Err(crate::error::Error::Cancelled) }
    });
    assert_eq!(out.unwrap().as_slice(), [false, false]);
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
    let s = PunctShapes::new(|c| Ok(read(c))).unwrap();
    for (chars, want) in [("、。，．", WideClose), ("：；", Middle), ("“‘", NarrowOpen), ("”’", NarrowClose)]
    {
        for c in chars.chars() {
            // 引用符は欧文の幅の形
            assert_eq!(s.classify(c), want, "{c}");
        }
    }
}

/// 約物 1 つごとに払う。
#[test]
fn work_is_paid() {
    let mut doc = Doc::default();
    let s = doc.style(&[], "", |_| {});
    doc.text(s, &"「".repeat(6_000));
    let b = budget();
    trimmed(&b, &doc.input(), &mut StyleBook::new(&b), |_| Ok(hiragino())).unwrap();
    assert!(b.work() >= 6_000 * crate::cost::PUNCT);
}

/// `trim-start` で頭を詰めるのは、開き括弧だけ（右に寄った形の句読点は詰めない）。
#[test]
fn only_brackets_are_trimmed_at_the_start() {
    let mut doc = Doc::default();
    let s = doc.style(&[], "", |s| s.trim = SpacingTrim::TrimStart);
    doc.text(s, "、「");
    let b = budget();
    let open = Ink { left: 600, right: 900, advance: 1000 };
    let out = trimmed(&b, &doc.input(), &mut StyleBook::new(&b), |_| {
        PunctShapes::new(|_| Ok::<_, crate::error::Error>(Some(open)))
    })
    .unwrap();
    assert!(!out.as_slice()[0]);
}
