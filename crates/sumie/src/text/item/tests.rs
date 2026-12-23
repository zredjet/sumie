//! 区切りの試験（乱数の文で、別の書き方と照らすのは `tests/mutate_shape_item.rs`）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use sumie_testkit::font_gen::item::{char_font, char_font_with};
use sumie_testkit::font_gen::{fvar, sbix};

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::font::fallback::Fallbacks;
use crate::font::select::FamilyNames;
use crate::text::input::{AdjustMetric, Kerning, SpacingTrim, TextRendering};
use crate::text::tests::{Doc, budget, font_set};

/// 区切って、`f` に渡す。`caps` は、書体が大文字の feature を持つか。代わりの並びは「Fall」。
fn with<T>(doc: &Doc, set: &FontSet, caps: bool, f: impl FnOnce(&TextItems<'_>, &Budget<'_>) -> T) -> T {
    let b = budget();
    let (usual, none) = (FamilyNames::of(&b, &["Fall"]).unwrap(), FamilyNames::new(&b));
    let fallbacks = Fallbacks { usual: usual.families(), by_language: [none.families(); 4] };
    let mut selector = FontSelector::new(&b, set, fallbacks);
    let items = TextItems::new(&b, &doc.input(), set, &mut selector, |_, _, _| Ok(caps)).unwrap();
    // 隙間も重なりもない
    let (mut chars, mut clusters) = (0, 0);
    for i in items.items.as_slice() {
        assert_eq!((i.chars.from, i.clusters.from), (chars, clusters));
        assert!(i.chars.to > i.chars.from && i.clusters.to > i.clusters.from);
        (chars, clusters) = (i.chars.to, i.clusters.to);
        assert_eq!(items.clusters.as_slice()[clusters as usize - 1].end, chars);
    }
    assert_eq!(chars as usize, doc.chars.len());
    f(&items, &b)
}

/// ふつうの OpenType の書体。
const OPEN_TYPE: Ways = Ways { aat: false, thai: true };

/// 区切りを「書体の番号:字」で並べる。
fn show(doc: &Doc, set: &FontSet) -> String {
    with(doc, set, false, |items, _| {
        let one = |i: &TextItem| {
            let small = if i.marks & marks::SMALL != 0 { "~" } else { "" };
            format!("{}{small}:{}", i.face.0, i.chars.of(&doc.chars).iter().map(|c| c.c).collect::<String>())
        };
        items.items.as_slice().iter().map(one).collect::<Vec<_>>().join("|")
    })
}

/// 字・かな・タイ文字を持つ書体と、漢字だけの代わりの書体。
fn fonts() -> FontSet {
    font_set(&[
        char_font("Main", "Regular", 400, " aeéAEB12.\u{301}あかがโก่ป\u{e48}\u{200b}\u{a0}яß"),
        char_font("Fall", "Regular", 400, "漢字a\u{301}"),
        char_font("Main", "Bold", 700, "aก่ป"),
    ])
}

fn plain(text: &str) -> String {
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |_| {});
    doc.text(s, text);
    show(&doc, &fonts())
}

#[test]
fn boundaries_in_one_style() {
    for (text, want) in [
        ("", ""),
        ("a", "0:a"),
        ("a e.1", "0:a e.1"),
        // 文字の種類
        ("aあa", "0:a|0:あ|0:a"),
        ("aя", "0:a|0:я"),
        ("あ1あ", "0:あ1あ"),
        // 書体（漢字とかなは種類の境でもある）
        ("a漢a", "0:a|1:漢|0:a"),
        ("漢字", "1:漢字"),
        // まとまりの全部を持つ書体へ移る
        ("ae\u{301}", "0:ae\u{301}"),
        ("漢\u{301}漢", "1:漢\u{301}漢"),
        // どこにもない字は主な書体
        ("a☃a", "0:a☃a"),
        // 空白・見えない字・改行では切れない
        ("a\u{200b}a\u{a0}a\na", "0:a\u{200b}a\u{a0}a\na"),
        // `x`・`y` の付いた字の前（まとまりも切れる。Chrome 159）
        ("a|a", "0:a|0:a"),
        ("|aa", "0:aa"),
        ("a| |a", "0:a|0: |0:a"),
        ("e|\u{301}a", "0:e|0:\u{301}a"),
        ("กำ", "0:กำ"),
        ("ก|ำa", "0:ก|0:ำ|0:a"),
        ("\u{1f1ef}|\u{1f1f5}", "0:\u{1f1ef}|0:\u{1f1f5}"),
        // タイ文字の組（区切りの切り方で、AAT の書体の字の形が変わる）
        ("ก่ ป่", "0:ก่ ป่"),
        ("ก่aป่", "0:ก่|0:a|0:ป่"),
        ("ก่漢ป่", "0:ก่|1:漢|0:ป่"),
    ] {
        assert_eq!(plain(text), want, "{text:?}");
    }
}

/// 値の組の境：組版に効く値が 1 つでも違えば切れ、番号が違うだけなら切れない。まとまりも、そこで切れる。
#[test]
fn boundaries_between_styles() {
    type Set = fn(&mut TextStyle);
    let changes: [(&str, Set); 24] = [
        ("weight", |s| s.weight = 700.0),
        ("stretch", |s| s.stretch = 75.0),
        ("posture", |s| s.posture = Posture::Italic),
        ("angle", |s| s.angle = 5.0),
        ("size", |s| s.size = 17.0),
        ("letter", |s| s.letter_spacing = 1.0),
        ("word", |s| s.word_spacing = 1.0),
        ("adjust", |s| s.adjust = 0.5),
        ("variants", |s| s.variants = 1),
        ("kerning", |s| s.kerning = Kerning::Normal),
        ("caps", |s| s.caps = CapsVariant::TitlingCaps),
        ("rendering", |s| s.rendering = TextRendering::OptimizeSpeed),
        ("trim", |s| s.trim = SpacingTrim::SpaceAll),
        ("metric", |s| s.adjust_metric = AdjustMetric::CapHeight),
        ("from-font", |s| s.adjust_from_font = true),
        ("optical", |s| s.optical = false),
        ("synth-weight", |s| s.synth_weight = false),
        ("synth-style", |s| s.synth_style = false),
        ("synth-caps", |s| s.synth_caps = false),
        ("nothing", |_| {}),
        ("nothing", |s| s.size = 16.0),
        ("nothing", |s| s.weight = 400.0),
        ("nothing", |s| s.angle = 0.0),
        ("nothing", |s| s.pad = 0),
    ];
    let alone = font_set(&[char_font("Main", "Regular", 400, "a\u{301}")]);
    for (name, set) in changes {
        let mut doc = Doc::default();
        let one = doc.style(&["Main"], "en", |_| {});
        let two = doc.style(&["Main"], "en", set);
        doc.text(one, "a");
        doc.text(two, "\u{301}a");
        let n = with(&doc, &alone, false, |i, _| i.items.len());
        assert_eq!(n, if name == "nothing" { 1 } else { 2 }, "{name}");
    }
    // 名前の並びと言語
    for (families, lang, n) in [
        (&["Main"][..], "en", 1),
        (&["Main"], "fr", 2),
        (&["Main"], "", 2),
        (&["Main", "Fall"], "en", 2),
        (&["Fall"], "en", 2),
    ] {
        let mut doc = Doc::default();
        let one = doc.style(&["Main"], "en", |_| {});
        let two = doc.style(families, lang, |_| {});
        doc.text(one, "a");
        doc.text(two, "a");
        doc.text(one, "a");
        assert_eq!(
            with(&doc, &fonts(), false, |i, _| i.items.len()),
            if n == 1 { 1 } else { 3 },
            "{families:?} {lang}"
        );
    }
    // 太さで書体が替わる
    let mut doc = Doc::default();
    let one = doc.style(&["Main"], "", |_| {});
    let bold = doc.style(&["Main"], "", |s| s.weight = 700.0);
    doc.text(one, "ก่");
    doc.text(bold, "ป่");
    assert_eq!(show(&doc, &fonts()), "0:ก่|2:ป่");
}

/// 小型の大文字：書体が feature を持てば 1 つの区切り、持たなければ縮める字の境で切る。大文字にした字で書体を選び直す。
#[test]
fn small_capitals() {
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |s| s.caps = CapsVariant::SmallCaps);
    doc.text(s, "Ae 1é\u{301}Bß漢");
    assert_eq!(show(&doc, &fonts()), "0:A|0~:e|0: 1|0~:é\u{301}|0:B|0~:ß|1:漢");
    with(&doc, &fonts(), true, |items, _| {
        let all: Vec<_> = items.items.as_slice().iter().map(|i| (i.chars.to, i.upper, i.marks)).collect();
        assert_eq!(all, [(8, false, 0), (9, false, 0)]);
    });
    // 組む字：もとの字の番号のまま、大文字に替わる（`ß` は `SS`）
    with(&doc, &fonts(), false, |items, b| {
        let set = fonts();
        let mut n = Normalizer::new(b, &set);
        let mut out = MVec::new(b);
        for i in items.items.as_slice() {
            items.normalize(&doc.input(), i, OPEN_TYPE, &mut n, &mut out).unwrap();
        }
        let got: Vec<_> = out.as_slice().iter().map(|c| (c.c, c.source, c.cluster)).collect();
        let want = [
            ('A', 0, 0),
            ('E', 1, 1),
            (' ', 2, 2),
            ('1', 3, 3),
            ('E', 4, 4),
            ('\u{301}', 4, 4),
            ('\u{301}', 5, 4),
            ('B', 6, 6),
            ('S', 7, 7),
            ('S', 7, 7),
            ('漢', 8, 8),
        ];
        assert_eq!(got, want);
    });
    // 基の字のない、値の組の頭の記号は縮めない（結合クラスが 0 の記号は、ふつうの字と同じ。Chrome 159）
    for caps in [CapsVariant::AllSmallCaps, CapsVariant::Unicase] {
        let mut doc = Doc::default();
        let (plain, s) = (doc.style(&["Main"], "", |_| {}), doc.style(&["Main"], "", |s| s.caps = caps));
        doc.text(s, "\u{301}\u{323}1");
        doc.text(plain, "1");
        doc.text(s, "\u{301}1\u{301}");
        doc.text(plain, "1");
        doc.text(s, "\u{fe0f}\u{301}\u{ad}\u{301}|\u{301}1");
        assert_eq!(
            show(&doc, &fonts()),
            "0:\u{301}\u{323}|0~:1|0:1|0:\u{301}|0~:1\u{301}|0:1|0~:\u{fe0f}\u{301}\u{ad}\u{301}|0:\u{301}|0~:1"
        );
    }
    // `font-synthesis` が許さなければ、そのまま
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |s| (s.caps, s.synth_caps) = (CapsVariant::SmallCaps, false));
    doc.text(s, "Ae");
    assert_eq!(show(&doc, &fonts()), "0:Ae");
    // 書体が持つかは、書体・種類・値の組ごとに聞く
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |s| s.caps = CapsVariant::AllSmallCaps);
    doc.text(s, "aあ漢");
    let b = budget();
    let (set, names) = (fonts(), FamilyNames::of(&b, &["Fall"]).unwrap());
    let mut selector =
        FontSelector::new(&b, &set, Fallbacks { usual: names.families(), by_language: [names.families(); 4] });
    let mut asked = vec![];
    TextItems::new(&b, &doc.input(), &set, &mut selector, |face, script, style| {
        asked.push((face.0, script, style));
        Ok(true)
    })
    .unwrap();
    assert_eq!(asked, [(0, Script::LATN, 0), (0, Script::KANA, 0), (1, Script::HANI, 0)]);
}

/// 合成済みの字だけを持つ書体は、分けて書いた字でも替わらず、合成済みの字で組む（Chrome 159。手元の書体の 86 組で同じ）。代わりの
/// 書体は記号も持つ。
#[test]
fn composed_letters_keep_the_font() {
    let set = font_set(&[
        char_font("Main", "Regular", 400, "xeéñnがかйи"),
        char_font("Fall", "Regular", 400, "eénかиxが\u{301}\u{303}\u{3099}\u{306}"),
    ]);
    for (apart, whole) in [("e\u{301}", 'é'), ("n\u{303}", 'ñ'), ("か\u{3099}", 'が'), ("и\u{306}", 'й')] {
        for around in ["", "x"] {
            let mut doc = Doc::default();
            let s = doc.style(&["Main"], "", |_| {});
            doc.text(s, &format!("{around}{apart}{around}"));
            with(&doc, &set, false, |items, b| {
                assert!(items.items.as_slice().iter().all(|i| i.face.0 == 0), "{apart}");
                assert!(items.clusters.as_slice().iter().all(|c| c.missing() == Missing::Nothing), "{apart}");
                let (mut n, mut out) = (Normalizer::new(b, &set), MVec::new(b));
                for i in items.items.as_slice() {
                    items.normalize(&doc.input(), i, OPEN_TYPE, &mut n, &mut out).unwrap();
                }
                let got: String = out.as_slice().iter().map(|c| c.c).collect();
                assert_eq!(got, format!("{around}{whole}{around}"));
            });
        }
    }
}

/// 太字と斜体の合成の印。
#[test]
fn synthesis_marks() {
    let one = 1 << 16;
    let axis = |name: &[u8; 4], range: [i32; 3]| {
        char_font("Main", "Regular", 400, "a").table(b"fvar", fvar(&[(*name, range)], &[]))
    };
    let upright = || char_font("Main", "Regular", 400, "a");
    let bold = || char_font("Main", "Bold", 700, "a");
    let italic = || char_font_with("Main", "Italic", 400, "a", 0x01, vec![]);
    let (bold_mark, lean) = (marks::EMBOLDEN, marks::SLANT);
    type Set = fn(&mut TextStyle);
    let cases: [(_, Set, u32); 15] = [
        (upright(), |_| {}, 0),
        (upright(), |s| s.weight = 500.0, 0),
        (upright(), |s| s.weight = 500.5, bold_mark),
        (upright(), |s| s.weight = 900.0, bold_mark),
        (upright(), |s| (s.weight, s.synth_weight) = (900.0, false), 0),
        (bold(), |s| s.weight = 900.0, 0),
        (axis(b"wght", [100 * one, 400 * one, 900 * one]), |s| s.weight = 900.0, 0),
        (upright(), |s| s.posture = Posture::Italic, lean),
        (upright(), |s| s.posture = Posture::Oblique, 0),
        (upright(), |s| (s.posture, s.angle) = (Posture::Oblique, 14.0), lean),
        (upright(), |s| (s.posture, s.synth_style) = (Posture::Italic, false), 0),
        (italic(), |s| s.posture = Posture::Italic, 0),
        (axis(b"slnt", [-10 * one, 0, 0]), |s| s.posture = Posture::Italic, 0),
        (upright(), |s| (s.weight, s.posture) = (700.0, Posture::Italic), bold_mark | lean),
        (bold(), |s| (s.weight, s.posture) = (700.0, Posture::Italic), lean),
    ];
    for (k, (font, set, want)) in cases.into_iter().enumerate() {
        let mut doc = Doc::default();
        let style = doc.style(&["Main"], "", set);
        doc.text(style, "a");
        let got = with(&doc, &font_set(&[font]), false, |i, _| i.items.as_slice()[0].marks);
        assert_eq!(got, want, "{k}");
    }
}

/// 後の段が描くもの・警告の印と、書体に足りないもの。
#[test]
fn warnings_and_missing() {
    let found = |text: &str| {
        let mut doc = Doc::default();
        let s = doc.style(&["Main"], "", |_| {});
        doc.text(s, text);
        with(&doc, &fonts(), false, |i, _| i.items.as_slice().iter().fold(0, |m, i| m | i.marks))
    };
    let (bidi, cursive) = (marks::LATER_BIDI, marks::CURSIVE);
    let (complex, emoji) = (marks::WARN_COMPLEX, marks::WARN_EMOJI);
    for (text, want) in [
        ("aあ漢ก่한", 0),
        ("aשa", bidi),
        ("م", bidi | cursive),
        ("ᠠ1", cursive),
        ("ꡀ", cursive),
        ("क", complex),
        ("ம", complex),
        ("ක", complex),
        ("ខ", complex),
        ("😀", emoji),
        ("⌚", emoji),
        ("☺", 0),
        ("☺\u{fe0f}", emoji),
        ("⌚\u{fe0e}", 0),
        ("1\u{fe0f}\u{20e3}", emoji),
        ("1\u{20e3}", 0),
        ("🇯🇵", emoji),
        ("©", 0),
        ("a\u{fe0f}", 0),
    ] {
        assert_eq!(found(text), want, "{text}");
    }
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |_| {});
    doc.text(s, "a☃a\u{20e3}");
    with(&doc, &fonts(), false, |i, _| {
        let all: Vec<_> = i.clusters.as_slice().iter().map(|c| (c.end, c.missing())).collect();
        assert_eq!(all, [(1, Missing::Nothing), (2, Missing::Base), (4, Missing::Marks)]);
    });
    // 絵の表を持つ書体は、1 字ずつ組む
    let set = font_set(&[char_font("Main", "Regular", 400, "a1\u{20e3}").table(b"sbix", sbix(8, &[vec![7]]))]);
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |_| {});
    doc.text(s, "a1\u{20e3}");
    with(&doc, &set, false, |i, _| {
        assert!(i.items.as_slice().iter().all(|i| i.single));
        assert_eq!(i.clusters.as_slice()[1].missing(), Missing::Base);
    });
}

/// 誤った入力（番号の外れた値の組・書体のない集まり）でも落ちない。
#[test]
fn bad_input() {
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |_| {});
    doc.text(s, "aa");
    doc.text(7, "a");
    let b = budget();
    let none = FamilyNames::new(&b);
    for set in [fonts(), font_set(&[])] {
        let mut selector =
            FontSelector::new(&b, &set, Fallbacks { usual: none.families(), by_language: [none.families(); 4] });
        TextItems::new(&b, &doc.input(), &set, &mut selector, |_, _, _| Ok(false)).unwrap();
    }
}

/// 手間は字の数に比例する：同じ字の並び・字ごとに違う値の組・種類が毎字替わる文・記号が並ぶ 1 つのまとまり・閉じ括弧の並び。
#[test]
fn work_is_linear() {
    let work = |kind: usize, n: usize| {
        let mut doc = Doc::default();
        let styles: Vec<_> = (0..8).map(|k| doc.style(&["Main"], "", |s| s.letter_spacing = f64::from(k))).collect();
        match kind {
            0 => doc.text(styles[0], &"a".repeat(n)),
            1 => (0..n).for_each(|k| doc.text(styles[k % 8], "a")),
            2 => doc.text(styles[0], &"aあ漢я".repeat(n / 4)),
            3 => doc.text(styles[0], &format!("a{}", "\u{301}".repeat(n - 1))),
            _ => doc.text(styles[0], &format!("{}{}", "(「".repeat(n / 4), "」]".repeat(n / 4))),
        }
        assert_eq!(doc.chars.len(), n);
        with(&doc, &fonts(), false, |_, b| {
            assert!(b.max_spend() < CANCEL_INTERVAL);
            b.work()
        })
    };
    for kind in 0..5 {
        let (small, large) = (work(kind, 6_000), work(kind, 24_000));
        assert!(large < small * 9 / 2, "{kind}：{small} {large}");
        assert!(small < 6_000 * 2_500, "{kind}：1 字あたり {}", small / 6_000);
    }
}
