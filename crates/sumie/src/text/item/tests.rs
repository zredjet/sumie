//! 区切りの試験（乱数の文で、別の書き方と照らすのは `tests/mutate_shape_item.rs`）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use sumie_testkit::font_gen::item::{char_font, char_font_with};
use sumie_testkit::font_gen::{FontBuilder, Os2, cmap, cmap12, fvar, os2, sbix};

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::cancel::Cancel;
use crate::error::Stage;
use crate::font::fallback::Fallbacks;
use crate::font::select::FamilyNames;
use crate::font::sfnt::Tag;
use crate::font::spec::{AxisValue, CjkLang, Slope};
use crate::text::input::{AdjustMetric, FeatureValue, Kerning, SpacingTrim, Stance, TextRendering};
use crate::text::tests::{Doc, budget, digest, every_char, font_set, plain_style};
use crate::text::trim::{PunctShapes, trimmed};

/// 区切って、`f` に渡す。`caps` は、書体が大文字の feature を持つか。代わりの並びは「Fall」。
fn with<T>(doc: &Doc, set: &FontSet, caps: bool, f: impl FnOnce(&TextItems<'_>, &Budget<'_>) -> T) -> T {
    with_way(doc, set, if caps { CapsWay::Own } else { CapsWay::Synthetic }, f)
}

fn with_way<T>(doc: &Doc, set: &FontSet, way: CapsWay, f: impl FnOnce(&TextItems<'_>, &Budget<'_>) -> T) -> T {
    let b = budget();
    let (usual, none) = (FamilyNames::of(&b, &["Fall"]).unwrap(), FamilyNames::new(&b));
    let fallbacks = Fallbacks { usual: usual.families(), by_language: [none.families(); 4] };
    let mut selector = FontSelector::new(&b, set, fallbacks);
    let mut book = StyleBook::new(&b);
    let items = TextItems::new(&b, &doc.input(), set, &mut selector, &mut book, |_| Ok(way)).unwrap();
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
const OPEN_TYPE: Ways = Ways::PLAIN;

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
        // 倍率が 1 でない文字の節の頭の前も、同じ
        ("a¦a", "0:a|0:a"),
        ("e¦\u{301}a", "0:e|0:\u{301}a"),
        ("\u{1f1ef}¦\u{1f1f5}", "0:\u{1f1ef}|0:\u{1f1f5}"),
        // `unicode-bidi` の付いた要素の境と、段の偶奇の変わり目も、同じ
        ("a┊a", "0:a|0:a"),
        ("a┃a", "0:a|0:a"),
        ("a⇄a", "0:a|0:a"),
        ("e┊\u{301}a", "0:e|0:\u{301}a"),
        ("e⇄\u{301}⇄a", "0:e|0:\u{301}|0:a"),
        ("\u{1f1ef}⇄\u{1f1f5}", "0:\u{1f1ef}|0:\u{1f1f5}"),
        // タイ文字の組（区切りの切り方で、AAT の書体の字の形が変わる）
        ("ก่ ป่", "0:ก่ ป่"),
        ("ก่aป่", "0:ก่|0:a|0:ป่"),
        ("ก่漢ป่", "0:ก่|1:漢|0:ป่"),
    ] {
        assert_eq!(plain(text), want, "{text:?}");
    }
}

/// 偶奇の同じ段は続けて組む。
#[test]
fn levels_of_the_same_side_go_on() {
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |_| {});
    doc.text(s, "aaaa");
    for (levels, want) in [([0, 2, 2, 0], 1), ([1, 1, 3, 1], 1), ([0, 1, 2, 3], 4), ([2, 2, 1, 1], 2)] {
        for (c, level) in doc.chars.iter_mut().zip(levels) {
            c.level = level;
        }
        assert_eq!(with(&doc, &fonts(), false, |i, _| i.items.len()), want, "{levels:?}");
    }
}

/// 数字と記号だけの文は、全体がラテン文字。`x` の字か、双方向の値があれば、種類は決まらない（Chrome 159）。
#[test]
fn digits_alone_are_latin_only_without_directions() {
    let script = |text: &str, directed: bool| {
        let mut doc = Doc::default();
        let s = doc.style(&["Main"], "", |_| {});
        doc.text(s, text);
        doc.directed |= directed;
        with(&doc, &fonts(), false, |i, _| i.items.as_slice().iter().map(|i| i.script).collect::<Vec<_>>())
    };
    assert_eq!(script("12.1", false), [Script::LATN]);
    assert_eq!(script("1¦2", false), [Script::LATN; 2]);
    assert_eq!(script("1|2", false), [Script::COMMON; 2]);
    assert_eq!(script("12.1", true), [Script::COMMON]);
    assert_eq!(script("1┊2", false), [Script::COMMON; 2]);
    assert_eq!(script("a1", true), [Script::LATN]);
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
        ("stance", |s| s.stance = Stance::Upright),
        ("nothing", |_| {}),
        ("nothing", |s| s.size = 16.0),
        ("nothing", |s| s.weight = 400.0),
        ("nothing", |s| s.angle = 0.0),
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
            let _ = items.normalize(&doc.input(), i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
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
    // `font-synthesis` が許さなければ、そのまま
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |s| (s.caps, s.synth_caps) = (CapsVariant::SmallCaps, false));
    doc.text(s, "Ae");
    assert_eq!(show(&doc, &fonts()), "0:Ae");
    // 書体が持つかは、試す書体・種類・値の組ごとに聞く（同じ問いが続くことはある）
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", |s| s.caps = CapsVariant::AllSmallCaps);
    doc.text(s, "aあ漢");
    let b = budget();
    let (set, names) = (fonts(), FamilyNames::of(&b, &["Fall"]).unwrap());
    let mut selector =
        FontSelector::new(&b, &set, Fallbacks { usual: names.families(), by_language: [names.families(); 4] });
    let mut asked = vec![];
    TextItems::new(&b, &doc.input(), &set, &mut selector, &mut StyleBook::new(&b), |q| {
        asked.push((q.face.0, q.script, q.caps));
        Ok(CapsWay::Own)
    })
    .unwrap();
    let caps = CapsVariant::AllSmallCaps;
    asked.dedup();
    assert_eq!(asked, [(0, Script::LATN, caps), (0, Script::KANA, caps), (1, Script::HANI, caps)]);
}

/// 代わりの feature で描く値：写さず縮めないが、大文字にすると変わる字の境で切れる。自分の feature なら切れない（Chrome 159 の、
/// feature の組 64 通りの答え）。
#[test]
fn borrowed_capitals() {
    use CapsVariant::*;
    use CapsWay::{Borrowed, Own, Synthetic};
    let look = |caps, way, synth, text: &str| {
        let mut doc = Doc::default();
        let s = doc.style(&["Main"], "", |s| (s.caps, s.synth_caps) = (caps, synth));
        doc.text(s, text);
        with_way(&doc, &fonts(), way, |items, _| {
            let one = |i: &TextItem| {
                let of: String = i.chars.of(&doc.chars).iter().map(|c| c.c).collect();
                let how = if i.upper { "^" } else { "" };
                format!("{how}{}{of}", if i.marks & marks::SMALL != 0 { "~" } else { "" })
            };
            let items = items.items.as_slice();
            assert!(items.iter().all(|i| i.caps == items[0].caps));
            (items.iter().map(one).collect::<Vec<_>>().join("|"), items[0].caps)
        })
    };
    for (caps, way, synth, want, kept) in [
        (Normal, Synthetic, true, "aaB1 a", Own),
        (TitlingCaps, Synthetic, true, "aaB1 a", Own),
        (SmallCaps, Own, true, "aaB1 a", Own),
        (SmallCaps, Synthetic, true, "^~aa|B1 |^~a", Synthetic),
        (SmallCaps, Synthetic, false, "aaB1 a", Synthetic),
        (PetiteCaps, Borrowed, true, "aa|B1 |a", Borrowed),
        (AllPetiteCaps, Borrowed, true, "aa|B1 |a", Borrowed),
        (PetiteCaps, Borrowed, false, "aaB1 a", Borrowed),
        (Unicase, Own, true, "aaB1 a", Own),
        // `unicase` を `smcp` で代える写しは持たない（既知の差）
        (Unicase, Borrowed, true, "aa|~B1 |a", Synthetic),
        (Unicase, Borrowed, false, "aaB1 a", Borrowed),
    ] {
        assert_eq!(look(caps, way, synth, "aaB1 a"), (want.to_string(), kept), "{caps:?} {way:?} {synth}");
    }
}

/// 書体ごとに描き方の違う集まりを、並び `families` の順に試す：`書体の番号:字`（縮めるものは `~`、大文字に写すものは `^`）。
fn show_ways(set: &FontSet, families: &[&str], caps: CapsVariant, ways: &[CapsWay], text: &str) -> String {
    let mut doc = Doc::default();
    let s = doc.style(families, "el", |s| s.caps = caps);
    doc.text(s, text);
    let b = budget();
    let none = FamilyNames::new(&b);
    let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
    let mut selector = FontSelector::new(&b, set, fallbacks);
    let way = |q: CapsQuery| Ok(ways[q.face.0 as usize]);
    let items = TextItems::new(&b, &doc.input(), set, &mut selector, &mut StyleBook::new(&b), way).unwrap();
    let one = |i: &TextItem| {
        let missing = i.clusters.of(items.clusters.as_slice()).iter().any(|c| c.missing() != Missing::Nothing);
        let [small, big] = [i.marks & marks::SMALL != 0, i.upper].map(u8::from);
        let how = format!("{}{}{}", ["", "~"][small as usize], ["", "^"][big as usize], if missing { "?" } else { "" });
        format!("{}{how}:{}", i.face.0, i.chars.of(&doc.chars).iter().map(|c| c.c).collect::<String>())
    };
    items.items.as_slice().iter().map(one).collect::<Vec<_>>().join("|")
}

/// 小型の大文字の書体の選び：並びの書体を前から 1 つずつ、合成する書体なら大文字に写した字、ほかはもとの字を持つかで見る（Chrome 159 の
/// `Papyrus, Avenir Next` の `μέσω`。乱数の書体の並び 1,500 文でも同じ）。
#[test]
fn each_font_is_tried_its_own_way() {
    use CapsVariant::{AllPetiteCaps, Normal, SmallCaps, TitlingCaps, Unicase};
    use CapsWay::{Borrowed, Own, Synthetic};
    let set = font_set(&[
        char_font("Upper", "Regular", 400, "ΩA"),
        char_font("Real", "Regular", 400, "μέσωaΩΜΕΣ"),
        char_font("Lower", "Regular", 400, "ωa"),
        char_font("Plain", "Regular", 400, "zy"),
        char_font("Both", "Regular", 400, "zZ"),
    ]);
    let ways = [Synthetic, Own, Synthetic, Synthetic, Synthetic];
    let look = |families: &[&str], caps, text: &str| show_ways(&set, families, caps, &ways, text);
    assert_eq!(look(&["Upper", "Real"], SmallCaps, "μέσω"), "1:μέσ|0~^:ω");
    assert_eq!(look(&["Upper", "Real"], AllPetiteCaps, "μέσω"), "1:μέσ|0~^:ω");
    assert_eq!(look(&["Upper", "Real"], Normal, "μέσω"), "1:μέσω");
    // 小文字だけを持つ書体は、合成には使えない。写さない値なら使う
    assert_eq!(look(&["Lower", "Real"], SmallCaps, "ω"), "1:ω");
    for caps in [Normal, TitlingCaps, Unicase] {
        assert_eq!(look(&["Lower", "Real"], caps, "ω"), "2:ω", "{caps:?}");
    }
    // 並びの外：もとの字で探した書体が合成なら、写した字も持つこと。だめなら、写した字で探し直す
    assert_eq!(look(&["Lower"], SmallCaps, "ω"), "1:ω");
    assert_eq!(look(&["Real"], SmallCaps, "z"), "4~^:z");
    assert_eq!(look(&["Real"], SmallCaps, "y"), "1?:y");
    assert_eq!(look(&["Lower"], SmallCaps, "y"), "2~^?:y");
    // 代わりの feature は写さない
    let borrowed = [Borrowed; 5];
    assert_eq!(show_ways(&set, &["Lower", "Real"], SmallCaps, &borrowed, "ω"), "2:ω");
    // どちらで探した書体も使えなければ、両方を持つ書体（`đ` を、大文字を持たない書体と、自前の小型の大文字だけの書体の後ろで）
    let set = font_set(&[
        char_font("Main", "Regular", 400, "a"),
        char_font("Small", "Regular", 400, "đa"),
        char_font("Large", "Regular", 400, "Đ"),
        char_font("Whole", "Regular", 400, "đĐ"),
        char_font("Whole", "Bold", 700, "đĐ"),
        char_font("Last", "Regular", 400, "đĐɪ"),
    ]);
    for whole in [Own, Synthetic] {
        let ways = [Synthetic, Synthetic, Own, whole, whole, whole];
        let want = if whole == Own { "3:đ|2:Đ" } else { "3~^:đ|2:Đ" };
        assert_eq!(show_ways(&set, &["Main"], SmallCaps, &ways, "đĐ"), want);
        // 両方を持つ書体もなければ、箱
        assert_eq!(
            show_ways(&set, &["Main"], SmallCaps, &[Synthetic, Synthetic, Own, whole, whole, Synthetic], "ɪ"),
            "0~^?:ɪ"
        );
    }
}

/// 分けて書いた下付きのイオタは、大文字に写すと、前の字と別に書体を選ぶ。前の字だけが先に決まれば、`Ι` のままかは、同じく足りない後ろの字で決め直す
/// （Chrome 159 で、書体の並び 13 通り × 6 つの文と、乱数の並びの 1,700 文を照らした）。
#[test]
fn cased_iotas_choose_their_own_font() {
    use CapsVariant::{AllSmallCaps, Normal, SmallCaps, Unicase};
    use CapsWay::{Own, Synthetic};
    let set = font_set(&[
        char_font("NoIota", "Regular", 400, "αΑβΒ1 "),
        char_font("NoBeta", "Regular", 400, "αΑ1 "),
        char_font("Iota", "Regular", 400, "Ι "),
        char_font("Mark", "Regular", 400, "\u{345}"),
        char_font("All", "Regular", 400, "αΑβΒ1 \u{345}Ι\u{342}"),
        char_font("Marked", "Regular", 400, "αΑβΒ1 \u{345}"),
        char_font("Capital", "Regular", 400, "αΑβΒ1 Ι\u{342}"),
        char_font("Real", "Regular", 400, "αβ1 \u{345}"),
        char_font("Beta", "Regular", 400, "βΒ \u{345}"),
    ]);
    let ways = [Synthetic, Synthetic, Synthetic, Synthetic, Synthetic, Synthetic, Synthetic, Own, Synthetic];
    let rows: [(&[&str], CapsVariant, &str, &str); 34] = [
        (&["All"], SmallCaps, "α\u{345}β", "4~^:α\u{345}β"),
        (&["NoIota", "All"], SmallCaps, "α\u{345}β", "0~^:α|4:\u{345}|0~^:β"),
        (&["NoIota", "All"], SmallCaps, "α\u{345}\u{345}β", "0~^:α|4:\u{345}\u{345}|0~^:β"),
        // 全部を縮める値でも、写さない U+0345 は縮めない。同じ書体で描く後ろの字とも切れる
        (&["NoIota", "All"], AllSmallCaps, "α\u{345}1", "0~^:α|4:\u{345}|0~:1"),
        (&["NoIota", "All"], AllSmallCaps, "α\u{345}\u{342}Ι", "0~^:α|4:\u{345}\u{342}|4~:Ι"),
        (&["NoIota", "All"], SmallCaps, "α\u{345}\u{342}Ι", "0~^:α|4:\u{345}\u{342}Ι"),
        (&["NoIota", "All"], AllSmallCaps, "\u{345}β", "4:\u{345}|0~^:β"),
        (&["All"], AllSmallCaps, "α\u{345}1", "4~^:α\u{345}|4~:1"),
        (&["NoIota", "All"], Normal, "α\u{345}β", "4:α\u{345}|0:β"),
        (&["NoIota", "All"], Unicase, "α\u{345}β", "4:α\u{345}|0:β"),
        // 後ろの字も足りなければ、`Ι` のまま一緒に組む。大文字にして変わらない字なら、写さない
        (&["NoBeta", "All"], SmallCaps, "α\u{345}β", "1~^:α|4~^:\u{345}β"),
        (&["NoBeta", "All"], SmallCaps, "α\u{345}\u{345}β", "1~^:α|4~^:\u{345}\u{345}β"),
        (&["NoBeta", "All"], SmallCaps, "α\u{345}1", "1~^:α|4:\u{345}|1:1"),
        (&["NoBeta", "All"], SmallCaps, "α\u{345}", "1~^:α|4:\u{345}"),
        (&["NoBeta", "All"], SmallCaps, "α\u{345}|β", "1~^:α|4:\u{345}|4~^:β"),
        (&["NoBeta", "All"], SmallCaps, "α\u{345}β\u{342}", "1~^:α|4~^:\u{345}β\u{342}"),
        // 途中の書体が `Ι` か U+0345 だけを持つ
        (&["NoBeta", "Iota", "All"], SmallCaps, "α\u{345}β", "1~^:α|2~^:\u{345}|4~^:β"),
        (&["NoIota", "Iota", "All"], SmallCaps, "α\u{345}β", "0~^:α|4:\u{345}|0~^:β"),
        (&["NoIota", "Mark", "All"], SmallCaps, "α\u{345}β", "0~^:α|3:\u{345}|0~^:β"),
        // 前の字が後ろの書体へ移っても、`Ι` は前の書体が描く
        (&["Iota", "All"], SmallCaps, "α\u{345}", "4~^:α|2~^:\u{345}"),
        (&["Iota", "Real"], SmallCaps, "α\u{345}", "7:α|2~^:\u{345}"),
        (&["Capital", "All"], SmallCaps, "α\u{342}\u{345}", "6~^:α\u{342}\u{345}"),
        // 残りの書体になければ、並びの頭から
        (&["Marked", "Capital"], SmallCaps, "α\u{345}β", "5~^:α|5:\u{345}|5~^:β"),
        // 後ろの字を前の書体が描いても、残りの書体は、前の字を描いた書体の後ろから
        (&["Beta", "Mark", "NoIota"], SmallCaps, "α\u{345}β", "0~^:α|8:\u{345}|8~^:β"),
        // 後ろのまとまりは、`x` の付いた記号の前で終わる
        (&["NoBeta", "Beta", "All"], SmallCaps, "α\u{345}β\u{342}", "1~^:α|4~^:\u{345}β\u{342}"),
        (&["NoBeta", "Beta", "All"], SmallCaps, "α\u{345}β|\u{342}", "1~^:α|4:\u{345}|8~^:β|4:\u{342}"),
        // 写さない書体は、まとまりの全部を 1 つに描く
        (&["Real", "All"], SmallCaps, "α\u{345}β", "7:α\u{345}β"),
        (&["NoIota", "Real"], SmallCaps, "α\u{345}β", "0~^:α|7:\u{345}|0~^:β"),
        // 並びの頭のイオタは、後ろの字に従う
        (&["NoIota", "All"], SmallCaps, "\u{345}β", "4:\u{345}|0~^:β"),
        (&["NoBeta", "All"], SmallCaps, "\u{345}β", "4~^:\u{345}β"),
        (&["Real", "All"], SmallCaps, "\u{345}β", "7:\u{345}β"),
        (&["All"], SmallCaps, "\u{345}1", "4:\u{345}1"),
        // まとまりが必ず切れる字の後ろでは、写さない
        (&["All"], SmallCaps, "α\u{200b}\u{345}", "4~^:α|4:\u{200b}\u{345}"),
        (&["All"], SmallCaps, "α\u{200c}\u{345}", "4~^:α|4:\u{200c}\u{345}"),
    ];
    for (families, caps, text, want) in rows {
        assert_eq!(show_ways(&set, families, caps, &ways, text), want, "{families:?} {caps:?} {text:?}");
    }
}

/// 小文字と結合の記号だけの文では、全部を縮める値も、小文字だけを縮める値と同じ組みになる：写さずに描く U+0345 は、どちらでも縮めない（分けて
/// 書いた「λόγῳ」を Futura・Avenir と Times で描いた Chrome 159）。
#[test]
fn all_small_caps_match_small_caps_without_capitals() {
    use CapsVariant::{AllPetiteCaps, AllSmallCaps, PetiteCaps, SmallCaps};
    let set = font_set(&[
        char_font("NoIota", "Regular", 400, "λόγωΛΌΓΩοΟ\u{301} "),
        char_font("Mark", "Regular", 400, "λόγωοΛΌΓΩΟ\u{301}\u{345} "),
    ]);
    let ways = [CapsWay::Synthetic; 2];
    for text in ["λόγω\u{345}", "λο\u{301}γω\u{345}", "λόγω\u{345}λόγω"] {
        for (some, all) in [(SmallCaps, AllSmallCaps), (PetiteCaps, AllPetiteCaps)] {
            let [some, all] = [some, all].map(|caps| show_ways(&set, &["NoIota", "Mark"], caps, &ways, text));
            assert_eq!(some, all, "{text:?}");
            assert!(all.contains("|1:\u{345}"), "{all}");
        }
    }
}

/// U+200C は前の字と別のまとまりで、U+00AD などと同じく、空白の字形を持つ最初の書体に残る（Chrome 159 で、並び 15 通り × 見えない字 11 種）。
#[test]
fn joiners_stay_in_the_first_font_with_a_space() {
    let set = font_set(&[
        char_font("Other", "Regular", 400, "Q"),
        char_font("Space", "Regular", 400, "Q "),
        char_font("Latin", "Regular", 400, "AV "),
        char_font("Narrow", "Regular", 400, "AV"),
        char_font("Mark", "Regular", 400, "\u{301}"),
    ]);
    let ways = [CapsWay::Own; 5];
    for hidden in ["\u{200c}", "\u{ad}", "\u{200b}", "\u{2060}", "\u{200c}\u{200c}", "\u{200c}\u{200d}"] {
        for (families, want) in [
            (&["Latin"][..], "2:A_V"),
            (&["Space", "Latin"], "2:A|1:_|2:V"),
            (&["Other", "Latin"], "2:A_V"),
            (&["Other", "Space", "Latin"], "2:A|1:_|2:V"),
            (&["Latin", "Space"], "2:A_V"),
            // 並びのどの書体にも空白がなければ、前の字の書体
            (&["Other", "Narrow"], "3:A_V"),
        ] {
            let seen = show_ways(&set, families, CapsVariant::Normal, &ways, &format!("A{hidden}V"));
            assert_eq!(seen, want.replace('_', hidden), "{families:?} {hidden:?}");
        }
    }
    let look = |text: &str| show_ways(&set, &["Space", "Latin", "Mark"], CapsVariant::Normal, &ways, text);
    // U+200D・U+034F は前の字に付く。U+200C の後ろの記号は、U+200C と 1 つ
    assert_eq!([look("A\u{200d}V"), look("A\u{34f}V")], ["2:A\u{200d}V", "2:A\u{34f}V"]);
    assert_eq!(look("A\u{200c}\u{301}V"), "2:A|4:\u{200c}\u{301}|2:V");
}

/// 並びがどれも当たらず、言語ごとに主な書体が違うとき：前の言語で選んだ答えを使い回さない。
#[test]
fn main_fonts_of_two_languages_with_small_caps() {
    let set = font_set(&[char_font("Ja", "Regular", 400, "aA\u{301}"), char_font("Ko", "Regular", 400, "aA\u{301}")]);
    let mut doc = Doc::default();
    for lang in ["ja", "ko", "ja"] {
        let s = doc.style(&["None"], lang, |s| s.caps = CapsVariant::SmallCaps);
        doc.text(s, "a\u{301}");
    }
    let b = budget();
    let (usual, mut japanese, mut korean) = (FamilyNames::new(&b), FamilyNames::new(&b), FamilyNames::new(&b));
    japanese.add(b"Ja").unwrap();
    korean.add(b"Ko").unwrap();
    let mut by_language = [usual.families(); 4];
    by_language[CjkLang::Japanese as usize] = japanese.families();
    by_language[CjkLang::Korean as usize] = korean.families();
    let mut selector = FontSelector::new(&b, &set, Fallbacks { usual: usual.families(), by_language });
    let way = |_: CapsQuery| Ok(CapsWay::Synthetic);
    let items = TextItems::new(&b, &doc.input(), &set, &mut selector, &mut StyleBook::new(&b), way).unwrap();
    let faces: Vec<_> = items.items.as_slice().iter().map(|i| i.face.0).collect();
    assert_eq!(faces, [0, 1, 0]);
}

/// 大文字にすると変わる字と変わらない字の境：先に決まる書体までに試した書体に、値の feature を持たないものが 1 つでもあれば切れる
/// （Chrome 159 の `Gill Sans, Seravek` の `Τα`）。
#[test]
fn an_earlier_font_cuts_the_case() {
    use CapsWay::{Borrowed, Own, Synthetic};
    let set = font_set(&[
        char_font("Other", "Regular", 400, "x"),
        char_font("Real", "Regular", 400, "Aa1"),
        char_font("Late", "Regular", 400, "Bb"),
        char_font("Away", "Regular", 400, "Cc"),
    ]);
    let look = |families: &[&str], ways: [CapsWay; 4], text: &str| {
        show_ways(&set, families, CapsVariant::SmallCaps, &ways, text)
    };
    let all = ["Other", "Real", "Late"];
    for first in [Synthetic, Borrowed] {
        assert_eq!(look(&all, [first, Own, Own, Own], "Aa1"), "1:A|1:a|1:1", "{first:?}");
        assert_eq!(look(&all[1..], [first, Own, Own, Own], "Aa1"), "1:Aa1", "{first:?}");
        // 後ろの書体は、試す前に決まる
        assert_eq!(look(&all, [Own, Own, first, Own], "Aa1"), "1:Aa1", "{first:?}");
    }
    assert_eq!(look(&all, [Own; 4], "Aa1Bb"), "1:Aa1|2:Bb");
    // 並びの外の書体は、並びの全部と、その書体
    assert_eq!(look(&all, [Own; 4], "Cc"), "3:Cc");
    assert_eq!(look(&all, [Own, Own, Synthetic, Own], "Cc"), "3:C|3:c");
    assert_eq!(look(&all, [Own, Own, Own, Borrowed], "Cc"), "3:C|3:c");
}

/// 分けた字を合わせ直すのは、一度に組む続きの 2 字目から後ろに、結合の記号があるときだけ。書体だけの境は、並びで後ろの書体へだけ越える
/// （Chrome 159。`hb-shape` はいつも合わせ直す。乱数の書体の並び 400 文でも同じ）。
#[test]
fn joins_only_with_a_mark_in_the_run() {
    let set = font_set(&[
        char_font("A", "Regular", 400, "aâx \u{302}\u{323}\u{34f}\u{200d}"),
        char_font("B", "Regular", 400, "y\u{301}"),
        char_font("C", "Regular", 400, "z\u{301}"),
    ]);
    let look = |families: &[&str], text: &str| {
        let mut doc = Doc::default();
        let s = doc.style(families, "", |_| {});
        doc.text(s, text);
        with(&doc, &set, false, |items, b| {
            let mut n = Normalizer::new(b, &set);
            let mut one = |i: &TextItem| {
                let mut out = MVec::new(b);
                let found = items.normalize(&doc.input(), i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
                let own = &out.as_slice()[found.before as usize..out.len() - found.after as usize];
                let split = own.iter().any(|g| g.c == 'a');
                assert!(!(split && i.joins), "{text:?}");
                format!("{}{}", if i.joins { "+" } else { "-" }, own.iter().map(|g| g.c).collect::<String>())
            };
            items.items.as_slice().iter().map(&mut one).collect::<Vec<_>>().join("|")
        })
    };
    let (split, whole) = ("a\u{323}\u{302}", "â\u{323}");
    for (families, text, want) in [
        (&["A"][..], "ậ", format!("-{split}")),
        (&["A"], "x ậx", format!("-x {split}x")),
        (&["A"], "ậx\u{323}", format!("+{whole}x\u{323}")),
        (&["A"], "x\u{302} ậ", format!("+x\u{302} {whole}")),
        // 頭の 1 字は数えない。クラス 0 の記号は数え、ほかの見えない字は数えない
        (&["A"], "\u{323}xậ", format!("-\u{323}x{split}")),
        (&["A"], "\u{323}\u{323}xậ", format!("+\u{323}\u{323}x{whole}")),
        (&["A"], "x\u{34f}ậ", format!("+x\u{34f}{whole}")),
        (&["A"], "x\u{200d}ậ", format!("-x\u{200d}{split}")),
        // 続けて組まない所の向こうは見ない
        (&["A"], "ậ|x\u{323}", format!("-{split}|+x\u{323}")),
        // 書体だけの境
        (&["A", "B"], "ậy\u{301}", format!("+{whole}|+y\u{301}")),
        (&["B", "A"], "ậy\u{301}", format!("-{split}|+y\u{301}")),
        (&["B", "A"], "ậyx\u{323}", format!("-{split}|+y|+x\u{323}")),
        (&["A", "B"], "ậyx\u{323}", format!("+{whole}|-y|+x\u{323}")),
        (&["B", "A", "C"], "ậz\u{301}yậ", format!("+{whole}|+z\u{301}|+y|-{split}")),
        (&["A", "B", "C"], "zyậz\u{301}", format!("-z|-y|+{whole}|+z\u{301}")),
    ] {
        assert_eq!(look(families, text), want, "{families:?} {text:?}");
    }
}

/// 続けて組む並びの頭の結合の記号は、後ろの初めの、記号でない字の扱いに従う。なければ、どの値でもそのままの大きさ（Chrome 159 で、記号の
/// 送りを 0 にしない書体の幅を読んだ）。
#[test]
fn marks_at_the_head() {
    let (small, all, uni) = (CapsVariant::SmallCaps, CapsVariant::AllSmallCaps, CapsVariant::Unicase);
    for (text, wants) in [
        ("\u{301}", ["0:\u{301}"; 3]),
        ("\u{301}a", ["0~:\u{301}a", "0~:\u{301}a", "0:\u{301}a"]),
        ("\u{301}A", ["0:\u{301}A", "0~:\u{301}A", "0~:\u{301}A"]),
        ("\u{301}\u{323}1", ["0:\u{301}\u{323}1", "0~:\u{301}\u{323}1", "0~:\u{301}\u{323}1"]),
        (
            "\u{301}\u{ad}\u{301}a",
            ["0:\u{301}\u{ad}\u{301}|0~:a", "0~:\u{301}\u{ad}\u{301}|0~:a", "0~:\u{301}\u{ad}\u{301}|0:a"],
        ),
        // 結合クラスが 0 の記号は、ふつうの字と同じ
        ("\u{fe0f}\u{301}a", ["0:\u{fe0f}\u{301}|0~:a", "0~:\u{fe0f}\u{301}|0~:a", "0~:\u{fe0f}\u{301}|0:a"]),
        // 続けて組まない字には従わない：`x` の字・倍率が 1 でない節の頭・文字の種類の境
        ("\u{301}|1", ["0:\u{301}|0:1", "0:\u{301}|0~:1", "0:\u{301}|0~:1"]),
        ("\u{301}¦a", ["0:\u{301}|0~:a", "0:\u{301}|0~:a", "0:\u{301}|0:a"]),
        ("1|\u{301}1", ["0:1|0:\u{301}1", "0~:1|0~:\u{301}1", "0~:1|0~:\u{301}1"]),
        // 文字の種類の境の向こう（U+0E48 はタイ文字の記号）
        ("\u{e48}E", ["0:\u{e48}|0:E", "0:\u{e48}|0~:E", "0:\u{e48}|0~:E"]),
    ] {
        for (caps, want) in [small, all, uni].into_iter().zip(wants) {
            let mut doc = Doc::default();
            let s = doc.style(&["Main"], "", |s| s.caps = caps);
            doc.text(s, text);
            assert_eq!(show(&doc, &fonts()), want, "{caps:?} {text:?}");
        }
    }
    // 値の違う字には従わない
    let mut doc = Doc::default();
    let styles = [16.0, 17.0].map(|size| doc.style(&["Main"], "", |s| (s.caps, s.size) = (all, size)));
    for (style, text) in [(styles[0], "\u{301}"), (styles[1], "1"), (styles[0], "\u{301}1")] {
        doc.text(style, text);
    }
    assert_eq!(show(&doc, &fonts()), "0:\u{301}|0~:1|0~:\u{301}1");
}

/// 書体だけが替わる境では、並びの前の書体の区切りが、隣のまとまりも一緒に組む（U+3000 は、空白の字形を借りて）。
#[test]
fn neighbors_in_the_earlier_font() {
    let set = font_set(&[
        char_font("Latin", "Regular", 400, "AaéΩ\u{301}Q o"),
        char_font("Kanji", "Regular", 400, "AaΩ漢 \u{3000}o\u{323}T"),
        char_font("Space", "Regular", 400, "\u{3000}"),
        char_font("Fall", "Regular", 400, "é\u{3000}"),
    ]);
    // 後ろの隣も組む区切りは `字>隣`、前なら `隣<字`（隣の字がなければ、足す字がない）
    let look = |families: &[&str], caps: CapsVariant, text: &str| {
        let mut doc = Doc::default();
        let s = doc.style(families, "", |s| s.caps = caps);
        let red = doc.style(families, "", |s| s.caps = caps);
        let bold = doc.style(families, "", |s| (s.caps, s.weight) = (caps, 700.0));
        for part in text.split_inclusive(['[', '{', ']']) {
            let before = text.as_bytes()[..part.as_ptr() as usize - text.as_ptr() as usize].last();
            let style = match before {
                Some(b'[') => red,
                Some(b'{') => bold,
                _ => s,
            };
            doc.text(style, part.trim_end_matches(['[', '{', ']']));
        }
        with(&doc, &set, false, |items, b| {
            let mut n = Normalizer::new(b, &set);
            let mut one = |i: &TextItem| {
                let mut out = MVec::new(b);
                let found = items.normalize(&doc.input(), i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
                let show =
                    |g: &[NormChar]| g.iter().map(|g| if g.glyph.0 == 0 { '?' } else { g.c }).collect::<String>();
                let (before, rest) = out.as_slice().split_at(found.before as usize);
                let (own, after) = rest.split_at(rest.len() - found.after as usize);
                let sides = [(beside::BEFORE, "<"), (beside::AFTER, ">")];
                let [a, z] = sides.map(|(side, mark)| if i.beside & side != 0 { mark } else { "" });
                format!("{}{a}{}{z}{}", show(before), show(own), show(after))
            };
            items.items.as_slice().iter().map(&mut one).collect::<Vec<_>>().join("|")
        })
    };
    let plain = CapsVariant::Normal;
    for (families, text, want) in [
        (&["Latin", "Kanji"][..], "A\u{3000}", "A>\u{3000}|\u{3000}"),
        (&["Latin", "Kanji"], "\u{3000}A", "\u{3000}|\u{3000}<A"),
        (&["Latin", "Kanji"], "A\u{3000}\u{3000}A", "A>\u{3000}|\u{3000}\u{3000}|\u{3000}<A"),
        (&["Latin", "Kanji"], "A\u{3000}Q\u{3000}", "A>\u{3000}|\u{3000}|\u{3000}<Q>\u{3000}|\u{3000}"),
        (&["Latin", "Kanji"], "A \u{3000}", "A >\u{3000}|\u{3000}"),
        (&["Latin", "Kanji"], "é\u{3000}", "é>\u{3000}|\u{3000}"),
        (&["Latin", "Kanji"], "Aa", "Aa"),
        (&["Latin"], "A\u{3000}", "A>\u{3000}|\u{3000}"),
        // 基の字だけを持つ：隣は、書体にない記号も入れて組む
        (&["Latin", "Kanji"], "Ao\u{323}A", "A>o?|o\u{323}|o?<A"),
        // 1 字も持たない隣も、「ない字」の字形で足す
        (&["Latin", "Kanji"], "ATA", "A>?|T|?<A"),
        // 文字の種類が替われば、続けて組まない
        (&["Latin", "Kanji"], "A漢A", "A|漢|A"),
        (&["Latin", "Kanji"], "AT\u{301}", "A>?\u{301}|T?"),
        // 隣の書体が前にあるか、同じ書体
        (&["Kanji", "Latin"], "Q\u{3000}é", "Q|?<\u{3000}>?|é"),
        (&["Kanji", "Latin"], "A\u{3000}A", "A\u{3000}A"),
        (&["Space", "Latin"], "A\u{3000}A", "A|?<\u{3000}>?|A"),
        // 主な書体でなくても、隣の書体が字を持てば、前にある
        (&["Fall", "Latin", "Kanji"], "A\u{3000}", "A|?<\u{3000}"),
        (&["Nowhere", "Latin", "Kanji"], "A\u{3000}", "A>\u{3000}|\u{3000}"),
        // 続けて組まない所
        (&["Latin", "Kanji"], "A|\u{3000}", "A|\u{3000}"),
        (&["Latin", "Kanji"], "A¦\u{3000}¦A", "A|\u{3000}|A"),
        (&["Latin", "Kanji"], "A[\u{3000}]A", "A>\u{3000}|\u{3000}|\u{3000}<A"),
        (&["Latin", "Kanji"], "A{\u{3000}]A", "A|\u{3000}|A"),
    ] {
        assert_eq!(look(families, plain, text), want, "{families:?} {text:?}");
    }
    // 縮める字とは続かない。大文字に写す区切りの隣は、写した字
    let small = CapsVariant::SmallCaps;
    assert_eq!(look(&["Latin", "Kanji"], small, "a\u{3000}A\u{3000}a"), "A|\u{3000}|\u{3000}<A>\u{3000}|\u{3000}|A");
    assert_eq!(look(&["Latin", "Kanji"], small, "aa\u{323}a"), "A>A?|A\u{323}|A?<A");
    let all = CapsVariant::AllSmallCaps;
    assert_eq!(look(&["Latin", "Kanji"], all, "a\u{3000}A\u{3000}a"), "A|\u{3000}|\u{3000}<A>\u{3000}|\u{3000}|A");
}

/// 主な書体でない 2 つの書体の前後：`font-family` の並びにあれば、並びの順。どちらも並びになければ、もう 1 つの書体が字を持つとき、字を描く
/// 書体が前（どちらも持たなければ分からない）。
#[test]
fn the_order_of_two_later_fonts() {
    let set = font_set(&[
        char_font("Main", "Regular", 400, "x"),
        char_font("Latin", "Regular", 400, "AQe\u{301}"),
        char_font("Kanji", "Regular", 400, "Ae\u{3000}"),
    ]);
    for (text, listed, unlisted) in [
        ("A\u{3000}", [2, 0], [2, 0]),
        ("Q\u{3000}", [2, 0], [0, 0]),
        ("e\u{301}\u{3000}", [2, 0], [0, 0]),
        ("\u{3000}Q", [0, 1], [0, 0]),
        ("\u{3000}A", [0, 1], [0, 1]),
        ("x\u{3000}", [2, 0], [2, 0]),
        ("\u{3000}x", [0, 1], [0, 1]),
        ("Qx", [0, 1], [0, 1]),
    ] {
        for (families, want) in [(&["Main", "Latin", "Kanji"][..], listed), (&["Main"], unlisted)] {
            let mut doc = Doc::default();
            let s = doc.style(families, "", |_| {});
            doc.text(s, text);
            let got = with(&doc, &set, false, |i, _| i.items.as_slice().iter().map(|i| i.beside).collect::<Vec<_>>());
            assert_eq!(got, want, "{families:?} {text:?}");
        }
    }
}

/// U+2028・2029 は、続きの初めの区切りでだけ、書体の字形で描く。後ろの書体の字が間に出たあとは、空白の幅（Chrome 159 の
/// Helvetica。小型の大文字の境では、続きも切れる）。
#[test]
fn line_separators() {
    let set = font_set(&[
        char_font("Main", "Regular", 400, "aAbB \u{2028}"),
        char_font("Later", "Regular", 400, "☃\u{2028}"),
        char_font("Plain", "Regular", 400, "aAb "),
    ]);
    let look = |families: &[&str], caps: CapsVariant, text: &str| {
        let mut doc = Doc::default();
        let s = doc.style(families, "", |s| s.caps = caps);
        let bold = doc.style(families, "", |s| (s.caps, s.weight) = (caps, 700.0));
        for (k, part) in text.split('|').enumerate() {
            doc.text(if k == 0 { s } else { bold }, part);
        }
        with(&doc, &set, false, |items, b| {
            let (mut n, mut out) = (Normalizer::new(b, &set), MVec::new(b));
            for i in items.items.as_slice() {
                let _ = items.normalize(&doc.input(), i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
            }
            let lines = out.as_slice().iter().filter(|g| g.c == '\u{2028}');
            lines.map(|g| if g.flags == 0 { '0' } else { '_' }).collect::<String>()
        })
    };
    let (plain, small) = (CapsVariant::Normal, CapsVariant::SmallCaps);
    for (families, caps, text, want) in [
        (&["Main", "Later"][..], plain, "A\u{2028}B", "0"),
        (&["Main", "Later"], plain, "☃\u{2028}B", "_"),
        (&["Main", "Later"], plain, "A\u{2028}☃A\u{2028}B", "0_"),
        (&["Main", "Later"], plain, "☃|\u{2028}", "0"),
        (&["Main", "Later"], small, "☃a\u{2028}b", "0"),
        (&["Main", "Later"], small, "☃A\u{2028}b", "_"),
        (&["Nowhere", "Main"], plain, "A\u{2028}B", "0"),
        // 主な書体が字形を持たなければ、空白の幅
        (&["Plain", "Main"], plain, "A\u{2028}B", "_"),
    ] {
        assert_eq!(look(families, caps, text), want, "{families:?} {text:?}");
    }
}

/// ハングルの区切りだけの正規化の決まり（声点の点線の丸・合わせ直さない記号）は、文字の種類の区切りに従う。埋め草は、持つ書体で描く。
#[test]
fn hangul_items() {
    let set = font_set(&[
        char_font("Main", "Regular", 400, "가a=\u{338}≠\u{302e}\u{25cc} "),
        char_font("Korean", "Regular", 400, "가\u{3164}"),
    ]);
    let look = |text: &str| {
        let mut doc = Doc::default();
        let s = doc.style(&["Main", "Korean"], "", |_| {});
        doc.text(s, text);
        with(&doc, &set, false, |items, b| {
            let (mut n, mut out) = (Normalizer::new(b, &set), MVec::new(b));
            let mut faces = Vec::new();
            for i in items.items.as_slice() {
                // 隣のまとまりは足さない
                let i = TextItem { beside: 0, ..*i };
                let _ = items.normalize(&doc.input(), &i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
                faces.resize(out.len(), i.face.0);
            }
            assert!(out.as_slice().iter().all(|g| g.flags == 0), "{text:?}");
            let one = |(g, f): (&crate::text::normalize::NormChar, &u32)| format!("{:X}@{f}", u32::from(g.c));
            out.as_slice().iter().zip(&faces).map(one).collect::<Vec<_>>().join(" ")
        })
    };
    assert_eq!(look("가 \u{302e}"), "AC00@0 20@0 302E@0 25CC@0");
    assert_eq!(look("가=\u{338}"), "AC00@0 3D@0 338@0");
    assert_eq!(look("a=\u{338}"), "61@0 2260@0");
    assert_eq!(look("가\u{3164}가"), "AC00@0 3164@1 AC00@0");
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
                    let _ = items.normalize(&doc.input(), i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
                }
                let got: String = out.as_slice().iter().map(|c| c.c).collect();
                assert_eq!(got, format!("{around}{whole}{around}"));
            });
        }
    }
}

/// 位置を一緒に受ける続きの番号は、区切りごとに始まる（文字の種類が替わる所では、U+200B の後ろの記号も自分の番号。Chrome 159 の `textLength` の
/// 配りで、Arial の 4 項目と 3 項目）。
#[test]
fn numbers_start_in_each_item() {
    let set = font_set(&[char_font("Main", "Regular", 400, "xbж\u{301}\u{483}\u{200b}")]);
    for (text, want) in
        [("x\u{200b}\u{483}b", [0, 1, 2, 3]), ("x\u{200b}\u{301}b", [0, 1, 1, 3]), ("ж\u{200b}\u{483}b", [0, 1, 1, 3])]
    {
        let mut doc = Doc::default();
        let s = doc.style(&["Main"], "", |_| {});
        doc.text(s, text);
        with(&doc, &set, false, |items, b| {
            let (mut n, mut out) = (Normalizer::new(b, &set), MVec::new(b));
            for i in items.items.as_slice() {
                let _ = items.normalize(&doc.input(), i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
            }
            assert_eq!(out.as_slice().iter().map(|c| c.cluster).collect::<Vec<_>>(), want, "{text:?}");
        });
    }
}

/// 国旗の 2 字の組が、値の組の境か `x` の字の前で始め直されて、文字の種類の境がまとまりの途中に来ても、まとまりの途中では切らない。
#[test]
fn script_edges_wait_for_the_cluster() {
    let set = font_set(&[char_font("Main", "Regular", 400, "aβб\u{1f1e6}\u{342}\u{483}")]);
    // `A` は国旗の字、`X` は `x` の付いた国旗の字
    for (text, want) in [
        // 種類の境は、4 字目の前（全体の組は 2・3 字目と、4 字目から）
        ("бAAA\u{342}", "Cyrl:бAA|Grek:A\u{342}"),
        ("бAXA\u{342}", "Cyrl:бA|Cyrl:AA\u{342}"),
        ("бAXA\u{342}a", "Cyrl:бA|Cyrl:AA\u{342}|Latn:a"),
        ("бAXA\u{342}β", "Cyrl:бA|Cyrl:AA\u{342}|Grek:β"),
        ("бA|AA\u{342}a", "Cyrl:бA|Cyrl:AA\u{342}|Latn:a"),
    ] {
        let mut doc = Doc::default();
        for (k, part) in text.split('|').enumerate() {
            let s = doc.style(&["Main"], "", |s| s.size = 16.0 + k as f64);
            doc.text(s, &part.replace(['A', 'X'], "\u{1f1e6}"));
        }
        for (k, c) in text.chars().filter(|&c| c != '|').enumerate() {
            doc.chars[k].placed = c == 'X';
        }
        with(&doc, &set, false, |items, _| {
            let one = |i: &TextItem| {
                let chars: String = i.chars.of(&doc.chars).iter().map(|c| c.c).collect();
                format!("{}:{}", core::str::from_utf8(&i.script.tag()).unwrap(), chars.replace('\u{1f1e6}', "A"))
            };
            assert_eq!(items.items.as_slice().iter().map(one).collect::<Vec<_>>().join("|"), want, "{text:?}");
        });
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
        // U+202F は、使う種類が限られる
        ("10\u{202f}000", cursive),
        ("100\u{202f}%", cursive),
        ("руб\u{202f}10", cursive),
        ("a\u{202f}10", 0),
        ("10 000", 0),
        ("ꡀ", cursive),
        ("क", complex),
        ("ம", complex),
        ("ක", complex),
        ("ខ", complex),
        ("\u{10a11}", bidi | complex),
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

/// どの字にも箱を返す書体は、小型の大文字でも、名指ししたときだけ使う。
#[test]
fn small_caps_and_the_last_resort() {
    let every =
        char_font("LastResort", "Regular", 400, "").table(b"cmap", cmap(&[(3, 10, cmap12(13, &[[0, 0x10_ffff, 1]]))]));
    let set = font_set(&[every]);
    for (family, want) in [("Nowhere", Missing::Base), ("LastResort", Missing::Nothing)] {
        for text in ["a", "a\u{301}", "漢"] {
            let mut doc = Doc::default();
            let s = doc.style(&[family], "", |s| s.caps = CapsVariant::SmallCaps);
            doc.text(s, text);
            with(&doc, &set, false, |i, _| assert_eq!(i.clusters.as_slice()[0].missing(), want, "{family} {text}"));
        }
    }
}

/// 太さ・幅・傾きの印だけを替えた書体。
fn styled_font(family: &str, style: &str, (weight, width, italic): (u16, u16, bool), chars: &str) -> FontBuilder {
    let selection = if italic { 0x01 } else { 0x40 };
    let table = Os2 { weight, width, selection, x_height: 500, cap_height: 700, ..Os2::default() };
    char_font(family, style, weight, chars).table(b"OS/2", os2(&table))
}

/// 書体の選びと並びの順の覚えは、太さ・幅・傾きごと。
#[test]
fn picks_are_remembered_by_weight_width_and_slope() {
    type Change = ((u16, u16, bool), fn(&mut TextStyle));
    let changes: [Change; 3] = [
        ((700, 5, false), |s| s.weight = 700.0),
        ((400, 3, false), |s| s.stretch = 75.0),
        ((400, 5, true), |s| s.posture = Posture::Italic),
    ];
    for (other, change) in changes {
        let set = font_set(&[
            char_font("Main", "Regular", 400, "a"),
            styled_font("Fall", "Regular", (400, 5, false), "漢Ж"),
            styled_font("Fall", "Other", other, "x"),
            char_font("Other", "Regular", 400, "字жЖ"),
        ]);
        let look = |changed: [bool; 2], caps: CapsVariant, text: &str| {
            let mut doc = Doc::default();
            for changed in changed {
                let s = doc.style(&["Main", "Fall"], "", |s| {
                    s.caps = caps;
                    if changed {
                        change(s);
                    }
                });
                doc.text(s, text);
            }
            let all = |i: &TextItems<'_>, _: &Budget<'_>| {
                i.items.as_slice().iter().map(|i| (i.face.0, i.beside)).collect::<Vec<_>>()
            };
            with(&doc, &set, false, all)
        };
        // 替えた方の家族の書体は「漢」を持たないので、「漢」を描くふつうの書体は、並びの外
        let (first, then) = ([(1, beside::AFTER), (3, 0)], [(1, 0), (3, 0)]);
        assert_eq!(look([false, true], CapsVariant::Normal, "漢字"), [first, then].concat(), "{other:?}");
        assert_eq!(look([true, false], CapsVariant::Normal, "漢字"), [then, first].concat(), "{other:?}");
        assert_eq!(look([false, true], CapsVariant::SmallCaps, "ж"), [(1, 0), (3, 0)], "{other:?}");
        assert_eq!(look([true, false], CapsVariant::SmallCaps, "ж"), [(3, 0), (1, 0)], "{other:?}");
    }
}

/// 代わりの書体の印：`font-family` の並びの書体と主な書体は偽、代わりの並びと集まりの順で見つけた、ほかの書体は真。書体ごとに描き方を試す
/// 小型の大文字の選びでも同じ。
#[test]
fn substitutes_are_marked() {
    let set = font_set(&[
        char_font("Main", "Regular", 400, "aA"),
        char_font("Fall", "Regular", 400, "жЖ"),
        char_font("Far", "Regular", 400, "яЯ"),
    ]);
    let look = |families: &[&str], caps: CapsVariant, way: CapsWay| {
        let mut doc = Doc::default();
        let s = doc.style(families, "", |s| s.caps = caps);
        doc.text(s, "aжя");
        with_way(&doc, &set, way, |items, _| {
            items.items.as_slice().iter().map(|i| (i.face.0, i.substitute)).collect::<Vec<_>>()
        })
    };
    for (caps, way) in [
        (CapsVariant::Normal, CapsWay::Synthetic),
        (CapsVariant::SmallCaps, CapsWay::Synthetic),
        (CapsVariant::SmallCaps, CapsWay::Own),
    ] {
        let what = format!("{caps:?} {way:?}");
        assert_eq!(look(&["Main"], caps, way), [(0, false), (1, true), (2, true)], "{what}");
        assert_eq!(look(&["Main", "Fall"], caps, way), [(0, false), (1, false), (2, true)], "{what}");
        assert_eq!(look(&["Main", "Far", "Fall"], caps, way), [(0, false), (1, false), (2, false)], "{what}");
        // 代わりの並びから取った主な書体は、代わりの書体とみない
        assert_eq!(look(&[], caps, way), [(0, true), (1, false), (2, true)], "{what}");
        assert_eq!(look(&["Nowhere"], caps, way), [(0, true), (1, false), (2, true)], "{what}");
    }
    // どこにもない字を描く主な書体も
    let mut doc = Doc::default();
    let s = doc.style(&["Nowhere"], "", |_| {});
    doc.text(s, "☃");
    with(&doc, &set, false, |items, _| {
        let all: Vec<_> = items.items.as_slice().iter().map(|i| (i.face.0, i.substitute)).collect();
        assert_eq!(all, [(1, false)]);
    });
}

/// 小型の大文字の書体の選びの覚えは、もとの字・写した字・家の並び・`font-variant-caps` の値ごと：1 つだけが違う 2 つを続けて選ぶ。
#[test]
fn small_caps_picks_are_remembered_by_everything() {
    let set = font_set(&[
        char_font("Main", "Regular", 400, "a"),
        char_font("Fall", "Regular", 400, "σIЖ"),
        char_font("Other", "Regular", 400, "ςİЖΣ"),
    ]);
    // 家の並び・言語・値・字
    type Side<'a> = (&'a [&'a str], &'a str, CapsVariant, &'a str);
    let look = |sides: [Side<'_>; 2], way: fn(CapsQuery) -> CapsWay| {
        let mut doc = Doc::default();
        for (families, lang, caps, text) in sides {
            let s = doc.style(families, lang, |s| s.caps = caps);
            doc.text(s, text);
        }
        let b = budget();
        let none = FamilyNames::new(&b);
        let mut selector =
            FontSelector::new(&b, &set, Fallbacks { usual: none.families(), by_language: [none.families(); 4] });
        let items =
            TextItems::new(&b, &doc.input(), &set, &mut selector, &mut StyleBook::new(&b), |q| Ok(way(q))).unwrap();
        items.items.as_slice().iter().map(|i| i.face.0).collect::<Vec<_>>()
    };
    let (small, all) = (CapsVariant::SmallCaps, CapsVariant::AllSmallCaps);
    let (fall, both): (&[&str], &[&str]) = (&["Main", "Fall"], &["Main", "Fall", "Other"]);
    let other: &[&str] = &["Main", "Other"];
    let own: fn(CapsQuery) -> CapsWay = |_| CapsWay::Own;
    let made: fn(CapsQuery) -> CapsWay = |_| CapsWay::Synthetic;
    let by_caps = |q: CapsQuery| if q.caps == CapsVariant::SmallCaps { CapsWay::Own } else { CapsWay::Synthetic };
    for (what, a, b, way, [x, y]) in [
        ("もとの字", (both, "", small, "σ"), (both, "", small, "ς"), own, [1, 2]),
        ("写した字", (both, "", small, "i"), (both, "tr", small, "i"), made, [1, 2]),
        ("並び", (fall, "", small, "ж"), (other, "", small, "ж"), made, [1, 2]),
        ("値", (both, "", small, "σ"), (both, "", all, "σ"), by_caps, [1, 2]),
    ] {
        assert_eq!(look([a, b], way), [x, y], "{what}");
        assert_eq!(look([b, a], way), [y, x], "{what}");
    }
}

/// 太さと角度の境は、続けて組むかと同じく f32 で見る（500.00001 は 500 と同じ）。
#[test]
fn nearly_equal_values_are_drawn_alike() {
    let set = fonts();
    let look = |weight: f64, angle: f64| {
        let mut doc = Doc::default();
        let s = doc.style(&["Fall"], "", |s| (s.weight, s.posture, s.angle) = (weight, Posture::Oblique, angle));
        doc.text(s, "a");
        with(&doc, &set, false, |i, _| i.items.as_slice()[0].marks & (marks::EMBOLDEN | marks::SLANT))
    };
    assert_eq!(look(500.000_01, 1e-60), 0);
    assert_eq!(look(500.001, 1e-30), marks::EMBOLDEN | marks::SLANT);
}

/// 書体の指定の 4 つの数は、f32 に丸めて同じなら、同じ数になる。
#[test]
fn nearly_equal_values_make_the_same_spec() {
    let doc = Doc::default();
    let input = doc.input();
    let numbers = |n: f64| {
        let mut style = plain_style();
        (style.weight, style.stretch, style.angle, style.size, style.posture) = (n, n, n, n, Posture::Oblique);
        let spec = input.spec(&style, None);
        let Slope::Oblique(angle) = spec.slope else { panic!("{:?}", spec.slope) };
        [spec.weight, spec.stretch, angle, spec.size].map(f64::to_bits)
    };
    for (a, b) in [(500.0, 500.000_01), (100.000_007, 100.000_008), (0.0, 1e-60), (1e300, f64::MAX)] {
        assert_eq!(numbers(a), numbers(b), "{a} {b}");
        assert!(numbers(b).map(f64::from_bits).iter().all(|n| n.is_finite()));
    }
    // f32 で違う数は、違うまま
    assert_ne!(numbers(500.0), numbers(500.001));
}

/// f32 に丸めて同じ値の組は、書体の選びでも同じ指定：続けて組み、どちらの順でも、別々に見た答えと同じ。
#[test]
fn nearly_equal_values_choose_alike() {
    let set = font_set(&[
        styled_font("Fall", "Regular", (400, 5, false), "a"),
        styled_font("Fall", "Bold", (700, 5, false), "aжЖ"),
        styled_font("Lean", "Regular", (400, 5, false), "a"),
        styled_font("Lean", "Italic", (400, 5, true), "aжЖ"),
        styled_font("Wide", "Condensed", (400, 3, false), "жЖ"),
        styled_font("Wide", "Expanded", (400, 7, false), "жЖ"),
    ]);
    // 太さ・角度・幅
    let look = |family: &str, caps: CapsVariant, values: &[(f64, f64, f64)]| {
        let mut doc = Doc::default();
        for &(weight, angle, stretch) in values {
            let s = doc.style(&[family], "", |s| {
                (s.caps, s.weight, s.posture, s.angle, s.stretch) = (caps, weight, Posture::Oblique, angle, stretch);
            });
            doc.text(s, "ж");
        }
        with(&doc, &set, false, |items, _| {
            let one = |i: &TextItem| (i.face.0, i.substitute, i.chars.of(&doc.chars).len());
            items.items.as_slice().iter().map(one).collect::<Vec<_>>()
        })
    };
    for caps in [CapsVariant::Normal, CapsVariant::SmallCaps] {
        for (family, a, b) in [
            ("Fall", (500.0, 0.0, 100.0), (500.000_01, 0.0, 100.0)),
            ("Lean", (400.0, 0.0, 100.0), (400.0, 1e-60, 100.0)),
            ("Wide", (400.0, 0.0, 100.000_007), (400.0, 0.0, 100.000_008)),
        ] {
            let [one, other] = [look(family, caps, &[a]), look(family, caps, &[b])];
            assert_eq!(one, other, "{family} {caps:?}");
            let both = vec![(one[0].0, one[0].1, 2)];
            assert_eq!(
                [look(family, caps, &[a, b]), look(family, caps, &[b, a])],
                [both.clone(), both],
                "{family} {caps:?}"
            );
        }
    }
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
        let items =
            TextItems::new(&b, &doc.input(), &set, &mut selector, &mut StyleBook::new(&b), |_| Ok(CapsWay::Synthetic))
                .unwrap();
        // 番号の外れた字は、区切りに入らない
        assert_eq!(items.items.as_slice().iter().map(|i| i.chars).collect::<Vec<_>>(), [TextRange { from: 0, to: 2 }]);
    }
}

/// 手間は字の数に比例する：同じ字の並び・字ごとに違う値の組・種類が毎字替わる文・記号が並ぶ 1 つのまとまり・閉じ括弧の並び。
#[test]
fn work_is_linear() {
    let latin = fonts();
    let greek = font_set(&[
        char_font("Greek", "Regular", 400, "αΑ1 "),
        char_font("Whole", "Regular", 400, "αΑβΒ1 \u{345}\u{342}"),
    ]);
    let work = |kind: usize, n: usize| {
        let mut doc = Doc::default();
        let styles: Vec<_> = (0..8).map(|k| doc.style(&["Main"], "", |s| s.letter_spacing = f64::from(k))).collect();
        match kind {
            0 => doc.text(styles[0], &"a".repeat(n)),
            1 => (0..n).for_each(|k| doc.text(styles[k % 8], "a")),
            2 => doc.text(styles[0], &"aあ漢я".repeat(n / 4)),
            3 => doc.text(styles[0], &format!("a{}", "\u{301}".repeat(n - 1))),
            // 小型の大文字：毎字書体が替わる文・記号だけのまとまり・記号の並ぶまとまり
            5..=7 => {
                let small = doc.style(&["Main", "Fall"], "", |s| s.caps = CapsVariant::SmallCaps);
                let marks = "\u{301}".repeat(n - 1);
                let texts = ["a漢é字".repeat(n / 4), format!("\u{301}{marks}"), format!("a{marks}")];
                doc.text(small, &texts[kind - 5]);
            }
            // 分けて書いた下付きのイオタ：1 字ごと・1 つのまとまりに並ぶ・頭から並ぶ・後ろに長いまとまり（`Ι` を持たない書体が前）
            8..=11 => {
                let small = doc.style(&["Greek", "Whole"], "", |s| s.caps = CapsVariant::SmallCaps);
                let iotas = "\u{345}".repeat(n - 1);
                let long = format!("α\u{345}β{}", "\u{342}".repeat(97));
                let texts =
                    ["α\u{345}β1".repeat(n / 4), format!("α{iotas}"), format!("{iotas}β"), long.repeat(n / 100)];
                doc.text(small, &texts[kind - 8]);
            }
            _ => doc.text(styles[0], &format!("{}{}", "(「".repeat(n / 4), "」]".repeat(n / 4))),
        }
        assert_eq!(doc.chars.len(), n);
        with(&doc, if kind < 8 { &latin } else { &greek }, false, |_, b| {
            assert!(b.max_spend() < CANCEL_INTERVAL);
            b.work()
        })
    };
    for kind in 0..12 {
        let (small, large) = (work(kind, 6_000), work(kind, 24_000));
        assert!(large < small * 9 / 2, "{kind}：{small} {large}");
        assert!(small < 6_000 * 2_500, "{kind}：1 字あたり {}", small / 6_000);
    }
}

/// 手間は、書体の名前と言語の札の長さには比例しない：1 つの範囲を分け合う値の組・中身の同じ 2 つの範囲が交互に来る文・`text` が多い文書。
#[test]
fn work_does_not_follow_the_names() {
    let work = |kind: usize, long: usize| {
        let name = "n".repeat(long);
        let mut doc = Doc::default();
        let a = doc.style(&[&name, "Main"], &name, |_| {});
        let b = doc.style(&[&name, "Main"], &name, |_| {});
        let n = 2_000;
        for k in 0..n {
            let from = if kind == 1 { [a, b][k % 2] } else { a };
            let mut style = doc.styles[from as usize];
            if kind == 0 {
                style.weight = 1.0 + (k % 1000) as f64;
            }
            doc.styles.push(style);
            doc.text(doc.styles.len() as u32 - 1, "a");
        }
        let (budget, set) = (budget(), fonts());
        let none = FamilyNames::new(&budget);
        let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
        let mut selector = FontSelector::new(&budget, &set, fallbacks);
        let mut book = StyleBook::new(&budget);
        let input = doc.input();
        // `text` が 1 つか、1 字ずつの 2,000 個
        for chars in doc.chars.chunks(if kind == 2 { 1 } else { n }) {
            let one = TextInput { chars, ..input };
            let items =
                TextItems::new(&budget, &one, &set, &mut selector, &mut book, |_| Ok(CapsWay::Synthetic)).unwrap();
            assert_eq!(items.items.len(), if kind == 0 { n } else { 1 });
        }
        assert!(budget.max_spend() < CANCEL_INTERVAL);
        budget.work()
    };
    for kind in 0..3 {
        // 名前と札を読むのは、範囲の数（2 つまで）の分だけ
        let (short, long) = (work(kind, 100), work(kind, 100_000));
        assert!(long - short < 2 * 100_000 * 30, "{kind}：{short} {long}");
        assert!(short < 2_000 * 3_000, "{kind}：1 字あたり {}", short / 2_000);
    }
}

/// 中止の印。見られるたびに時計を読み、前に見られてからの間を並べる。
struct Gaps {
    all: Mutex<(Instant, Vec<Duration>)>,
}

impl Gaps {
    fn new() -> Gaps {
        Gaps { all: Mutex::new((Instant::now(), Vec::with_capacity(1 << 14))) }
    }
}

impl Cancel for Gaps {
    fn cancelled(&self) -> bool {
        let mut all = self.all.lock().unwrap();
        let gap = all.0.elapsed();
        all.1.push(gap);
        all.0 = Instant::now();
        false
    }
}

/// [`gaps_between_checks`] の、長くする所：字か、置き場の並び（同じものの続きか、違うものか）。
#[derive(Debug, Clone, Copy)]
enum Long {
    Chars,
    Features { same: bool },
    Axes { same: bool },
    Names { same: bool },
    Lang,
}

/// 中止を見ずに回る間が、入力の長さで延びない。払い忘れたループは手間の数にも [`Budget::max_spend`] にも出ないので、時計で見る（時計に依るので、
/// ふだんは回さない。区切り・正規化・約物の印の払いを変えたら、手で回す）。
///
/// 見つかるのは、長い方（字 200,000・並び 800,000）で、短い方の間の 1.5 倍 ＋ 0.5 ms を超えて延びる忘れだけ。1 字に 1 ns ほどの軽いループの
/// 忘れは、この長さでは 1 ms に満たないので見つからない。
#[test]
#[ignore = "手で回す：cargo test -p sumie --lib -- --ignored text::item::tests::gaps_between_checks --nocapture --test-threads 1"]
fn gaps_between_checks() {
    #[rustfmt::skip]
    let units = [
        "a", "a漢", "\u{301}", "\u{200b}", "\u{3164}", "\u{1100}", "가\u{302e}", "\u{e48}", "\u{e33}", "「", "」、", "(", ")", "\u{1f1e6}",
        "\u{200d}", "\u{3b7}\u{301}", "\u{fb01}", " ", "\u{2009}", "|a", "¦a", "\u{3b1}\u{301}\u{3b9}",
    ];
    let set = fonts();
    let longest = |unit: &str, lang: &str, caps: CapsVariant, aat: bool, long: Long, n: usize, enough: Duration| {
        let mut doc = Doc::default();
        let name = |same: bool, k: usize| if same { *b"wght" } else { (k as u32).to_be_bytes() };
        match long {
            Long::Features { same } => {
                doc.features = (0..n).map(|k| FeatureValue { tag: Tag(name(same, k)), value: 1 }).collect();
            }
            Long::Axes { same } => {
                let axis = |k| AxisValue { axis: Tag(name(same, k)), pad: [0; 4], value: 1.0 };
                doc.axes = (0..n).map(axis).collect();
            }
            _ => {}
        }
        // 名前と札は、長さをバイトでそろえる
        let families: Vec<String> = match long {
            Long::Names { same } => {
                (0..n / 8).map(|k| if same { "Nowhere".into() } else { format!("n{k:07}") }).collect()
            }
            _ => vec!["Main".into(), "Fall".into()],
        };
        let families: Vec<&str> = families.iter().map(String::as_str).collect();
        let lang = if matches!(long, Long::Lang) { "ab-".repeat(n / 3) } else { lang.into() };
        let whole = |n: usize| TextRange { from: 0, to: n as u32 };
        let (axes, features) = (whole(doc.axes.len()), whole(doc.features.len()));
        let s = doc.style(&families, &lang, |s| (s.caps, s.axes, s.features) = (caps, axes, features));
        let count = if matches!(long, Long::Chars) { n / unit.chars().count() } else { 1 };
        doc.text(s, &unit.repeat(count));
        doc.text(s, "a");
        let one = || {
            let gaps = Gaps::new();
            let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &gaps);
            let none = FamilyNames::new(&b);
            let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
            let (mut selector, mut book) = (FontSelector::new(&b, &set, fallbacks), StyleBook::new(&b));
            let input = doc.input();
            let way = |_| Ok(CapsWay::Synthetic);
            let items = TextItems::new(&b, &input, &set, &mut selector, &mut book, way).unwrap();
            let (mut normalizer, mut out) = (Normalizer::new(&b, &set), MVec::new(&b));
            for i in items.items.as_slice() {
                let _ = items
                    .normalize(&input, i, (Ways { aat, thai: !aat, ..Ways::PLAIN }, false), &mut normalizer, &mut out)
                    .unwrap();
            }
            trimmed(&b, &input, &mut book, |_| PunctShapes::new(|_| Ok(None))).unwrap();
            gaps.cancelled();
            gaps.all.lock().unwrap().1.clone()
        };
        // 同じ入力なら、k 番目の間はいつも同じ仕事。機械の混みを除くため、間ごとに、何度か回したうちのいちばん短いものを取る。`enough` を
        // 切るまで回す（ほんとうに長ければ、何度回しても切らない）
        let mut best = one();
        for run in 1..15 {
            if run >= 4 && best.iter().all(|&gap| gap < enough) {
                break;
            }
            let next = one();
            assert_eq!(best.len(), next.len());
            best.iter_mut().zip(next).for_each(|(a, b)| *a = (*a).min(b));
        }
        best.into_iter().max().unwrap()
    };
    let (usual, small) = (CapsVariant::Normal, CapsVariant::SmallCaps);
    let lists = [true, false].into_iter().flat_map(|same| {
        [Long::Features { same }, Long::Axes { same }, Long::Names { same }].map(|long| ("「", "", usual, false, long))
    });
    let texts = units.iter().flat_map(|&u| {
        [(u, "", usual, false), (u, "el", small, false), (u, "", usual, true)]
            .map(|(u, l, c, a)| (u, l, c, a, Long::Chars))
    });
    let mut bad = vec![];
    for (unit, lang, caps, aat, long) in lists.chain([("「", "", usual, false, Long::Lang)]).chain(texts) {
        let n = if matches!(long, Long::Chars) { 50_000 } else { 200_000 };
        let short = longest(unit, lang, caps, aat, long, n, Duration::from_millis(2));
        let enough = short * 3 / 2 + Duration::from_micros(500);
        let more = longest(unit, lang, caps, aat, long, 4 * n, enough);
        println!("{unit:?} {lang:?} {caps:?} {aat} {long:?}：{short:?} {more:?}");
        if more >= enough {
            bad.push((unit, lang, caps, aat, long, short, more));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// 小さな文の手間を、数のまま照らす（払いの抜けを見つけるため）。
#[test]
fn work_of_small_items() {
    let got = ["", "a", "a漢a", "A\u{301}|a", "漢\u{3000}a", "a\u{3000}漢"].map(|text| {
        let mut doc = Doc::default();
        let s = doc.style(&["Main"], "ja", |s| s.caps = CapsVariant::SmallCaps);
        doc.text(s, text);
        let (b, set) = (budget(), fonts());
        let none = FamilyNames::new(&b);
        let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
        let mut selector = FontSelector::new(&b, &set, fallbacks);
        let items =
            TextItems::new(&b, &doc.input(), &set, &mut selector, &mut StyleBook::new(&b), |_| Ok(CapsWay::Synthetic))
                .unwrap();
        let split = b.work();
        let (mut n, mut out) = (Normalizer::new(&b, &set), MVec::new(&b));
        for i in items.items.as_slice() {
            let _ = items.normalize(&doc.input(), i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
        }
        (split, b.work() - split)
    });
    assert_eq!(got, [(0, 0), (3_678, 572), (6_313, 1_433), (5_807, 1_683), (7_202, 1_329), (7_296, 1_079)]);
}

/// 版に入る表を凍らせる：並べ替えの要る種類・つながる種類・色の絵で描かれるはずの字。
#[test]
fn tables_are_frozen() {
    let tags = |list: &[Script]| digest(list.iter().map(|s| u32::from_be_bytes(s.tag())));
    assert_eq!((tags(&COMPLEX), tags(&CURSIVE)), (16_550_045_603_835_103_842, 1_698_539_093_172_139_212));
    // 本来が右から左の種類は、`hb-shape` 15.2.0 に 178 種類を組ませて読んだものと同じ
    let turned: Vec<_> = Script::all().filter(|s| crate::text::script::rightward(*s)).collect();
    assert_eq!((turned.len(), tags(&turned)), (36, 2_385_627_641_633_503_297));
    let color = every_char().map(|c| {
        let of = |next| u32::from(in_color(c, props(c).pictographic(), next));
        of(None) | of(Some('\u{fe0e}')) << 1 | of(Some('\u{fe0f}')) << 2
    });
    assert_eq!(digest(color), 9_130_607_290_098_971_817);
}

/// 古い書体の形に替えるのは、タイ文字の区切りだけ。
#[test]
fn old_thai_shapes_only_in_thai_items() {
    let set = font_set(&[char_font("Main", "Regular", 400, "a\u{e01}\u{e38}\u{f718}")]);
    let look = |text: &str| {
        let mut doc = Doc::default();
        let s = doc.style(&["Main"], "", |_| {});
        doc.text(s, text);
        with(&doc, &set, false, |items, b| {
            let (mut n, mut out) = (Normalizer::new(b, &set), MVec::new(b));
            for i in items.items.as_slice() {
                let _ = items
                    .normalize(&doc.input(), i, (Ways { thai: false, ..Ways::PLAIN }, false), &mut n, &mut out)
                    .unwrap();
            }
            out.as_slice().iter().map(|g| g.glyph.0).collect::<Vec<_>>()
        })
    };
    assert_eq!(look("\u{e01}\u{e38}\u{e38}"), [2, 3, 4]);
    assert_eq!(look("a\u{e38}"), [1, 3]);
}

/// 書体の選びが「全部を持つ」と答えたハングルのまとまりは、書体が持つ形（音節の字と終声）で描く。.notdef は出ない。
#[test]
fn syllables_the_pick_accepts_are_drawn() {
    let set = font_set(&[
        char_font("Main", "Regular", 400, "가\u{11ab}"),
        char_font("Fall", "Regular", 400, "\u{1100}\u{1161}\u{11ab}간"),
    ]);
    for text in ["\u{1100}\u{1161}\u{11ab}", "간", "가\u{11ab}"] {
        let mut doc = Doc::default();
        let s = doc.style(&["Main"], "", |_| {});
        doc.text(s, text);
        with(&doc, &set, false, |items, b| {
            let (mut n, mut out) = (Normalizer::new(b, &set), MVec::new(b));
            for i in items.items.as_slice() {
                let _ = items.normalize(&doc.input(), i, (OPEN_TYPE, false), &mut n, &mut out).unwrap();
            }
            assert_eq!(
                out.as_slice().iter().map(|g| (g.glyph.0, g.flags)).collect::<Vec<_>>(),
                [(1, 0), (2, 0)],
                "{text:?}"
            );
        });
    }
}
