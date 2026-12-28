//! 組む骨の試験：手作りの書体と文を、書体選びから通しで組む（組み手だけの照らしは `sumie-tools` の `shape-diff`）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use sumie_testkit::font_gen::aat::{self, Chain, Machine, Track};
use sumie_testkit::font_gen::glyph::simple;
use sumie_testkit::font_gen::item::char_font;
use sumie_testkit::font_gen::ot::{
    Anchor, Classes, Cover, GdefSpec, KernPairs, LangSys, LayoutSpec, Lookup, Script as Rules, Spec, Sub, Value,
};
use sumie_testkit::font_gen::{Be, FontBuilder, Os2, os2, sbix, stat};

use super::*;
use crate::font::fallback::Fallbacks;
use crate::font::select::FamilyNames;
use crate::font::spec::AxisValue;
use crate::text::input::{AdjustMetric, Kerning, Posture, TextRendering};
use crate::text::tests::{Doc, budget, font_set};

/// 組んで `f` に渡す。代わりの並びは「Fall」。
fn with<T>(doc: &Doc, set: &FontSet, f: impl FnOnce(&ShapedText<'_>) -> T) -> T {
    let b = budget();
    let (usual, none) = (FamilyNames::of(&b, &["Fall"]).unwrap(), FamilyNames::new(&b));
    let fallbacks = Fallbacks { usual: usual.families(), by_language: [none.families(); 4] };
    let mut docs = TextDocs {
        selector: &mut FontSelector::new(&b, set, fallbacks),
        book: &mut StyleBook::new(&b),
        variations: &mut Variations::new(&b),
    };
    let mut shaper = Shaper::new(&b, set);
    let out = shaper.shape_text(&mut docs, &doc.input()).unwrap();
    // 区切りは字も字形も、隙間も重なりもない。まとまりは後ろへ進む
    let (mut chars, mut glyphs) = (0, 0);
    for r in out.runs.as_slice() {
        assert_eq!((r.chars.from, r.glyphs.from), (chars, glyphs));
        (chars, glyphs) = (r.chars.to, r.glyphs.to);
        let own = r.glyphs.of(out.glyphs.as_slice());
        assert!(own.iter().all(|g| (r.chars.from..r.chars.to).contains(&g.cluster)));
        let backward = doc.chars[r.chars.from as usize].backward();
        assert!(own.windows(2).all(|w| if backward {
            w[0].cluster >= w[1].cluster
        } else {
            w[0].cluster <= w[1].cluster
        }));
    }
    assert_eq!((chars as usize, glyphs as usize), (doc.chars.len(), out.glyphs.len()));
    // 覚えのある組み手で、もう 1 度組んでも同じ
    let again = shaper.shape_text(&mut docs, &doc.input()).unwrap();
    assert_eq!(again.glyphs.as_slice(), out.glyphs.as_slice());
    // 覚えを区切りごとに捨てる組み手とも同じ
    let mut fresh = Shaper::new(&b, set);
    fresh.forget_always();
    let fresh = fresh.shape_text(&mut docs, &doc.input()).unwrap();
    assert_eq!(fresh.glyphs.as_slice(), out.glyphs.as_slice());
    f(&out)
}

/// 区切りを「書体の番号:字形+送り@ずれ …」で並べる（字形のない字は `?`、描くもののない字形は `_`、`trak` を足す字形は `'` を付ける）。
fn show(doc: &Doc, set: &FontSet) -> String {
    let glyph = |g: &RunGlyph| {
        let at = |on: u16, s: &'static str| if g.flags & on != 0 { s } else { "" };
        let marks =
            [at(glyph_flags::MISSING, "?"), at(glyph_flags::BLANK, "_"), at(glyph_flags::TRACKED, "'")].concat();
        let shift = match (g.pos.x_offset, g.pos.y_offset) {
            (0, 0) => String::new(),
            (x, y) => format!("@{x},{y}"),
        };
        format!("{}+{}{shift}{marks}", g.id.0, g.pos.x_advance)
    };
    with(doc, set, |out| {
        let run = |r: &ShapedRun| {
            let own = r.glyphs.of(out.glyphs.as_slice()).iter().map(glyph);
            format!("{}:{}", r.face.0, own.collect::<Vec<_>>().join(" "))
        };
        out.runs.as_slice().iter().map(run).collect::<Vec<_>>().join("|")
    })
}

/// 1 つの組み手で、同じ書体・同じ文字の種類の区切りを左から右・右から左の順に組んでも、計画を使い回さない（どちらの向きでも組む文字で）。
#[test]
fn one_shaper_keeps_the_plans_of_both_directions() {
    let b = budget();
    let spec = Spec {
        gsub: layout(&[(b"ltra", 0), (b"rtla", 1)], vec![singles(&[(1, 3)]), singles(&[(1, 4)])]),
        ..Spec::default()
    };
    let set = font_set(&[spec.tables(main("\u{2d30}\u{2d31}xy"))]);
    let doc = one("\u{2d30}\u{2d31}", |_| {});
    let none = FamilyNames::new(&b);
    let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
    let mut docs = TextDocs {
        selector: &mut FontSelector::new(&b, &set, fallbacks),
        book: &mut StyleBook::new(&b),
        variations: &mut Variations::new(&b),
    };
    let mut shaper = Shaper::new(&b, &set);
    let script = Script::all().find(|s| s.tag() == *b"Tfng").unwrap();
    let mut ids = |rtl| {
        let whole = WholeItem { chars: TextRange { from: 0, to: 2 }, face: FaceNo(0), script, rtl };
        let out = shaper.shape_whole(&mut docs, &doc.input(), whole).unwrap();
        out.glyphs.as_slice().iter().map(|g| (g.id.0, g.cluster)).collect::<Vec<_>>()
    };
    assert_eq!([ids(false), ids(true), ids(false)], [[(3, 0), (2, 1)], [(2, 1), (4, 0)], [(3, 0), (2, 1)]]);
}

/// つながりの形は、`embed`・`bidi-override` の要素の境と、倍率が 1 でない節の頭と、段の偶奇の変わり目を越える。`isolate` などの要素の境と、`x` の字の
/// 前では切れる（Chrome 159。Arial）。続け書きのほかの組み（カーニング）は、どれでも切れる。
#[test]
fn joining_forms_across_the_edges() {
    let spec = Spec {
        gsub: layout(
            &[(b"fina", 0), (b"init", 1), (b"isol", 2)],
            vec![singles(&[(1, 2)]), singles(&[(1, 3)]), singles(&[(1, 4)])],
        ),
        ..Spec::default()
    };
    let set = font_set(&[spec.tables(main("\u{628}xyz"))]);
    let forms = |text: &str| {
        let text = text.replace('b', "\u{628}");
        with(&one(&text, |_| {}), &set, |out| {
            let mut ids: Vec<_> = out.glyphs.as_slice().iter().map(|g| (g.cluster, g.id.0)).collect();
            ids.sort_unstable();
            ids.iter().map(|g| ["", "素", "終", "頭", "単"][usize::from(g.1)]).collect::<String>()
        })
    };
    for (text, want) in [
        ("⇄bb", "頭終"),
        ("⇄b┊b", "頭終"),
        ("⇄b¦b", "頭終"),
        ("⇄b┃b", "単単"),
        ("⇄b|b", "単単"),
        ("⇄b⇄b", "頭終"),
        ("b⇄b", "頭終"),
        // 左から右の区切りの中では、裏返した並びでつながる
        ("bb", "終頭"),
        ("b┊b", "頭終"),
        ("b┃b", "単単"),
    ] {
        assert_eq!(forms(text), want, "{text}");
    }
}

/// 値の組 1 つの文。
fn one(text: &str, set: impl FnOnce(&mut TextStyle)) -> Doc {
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "", set);
    doc.text(s, text);
    doc
}

fn plain(font: FontBuilder, text: &str) -> String {
    show(&one(text, |_| {}), &font_set(&[font]))
}

fn main(chars: &str) -> FontBuilder {
    char_font("Main", "Regular", 400, chars)
}

fn layout(features: &[(&[u8; 4], u16)], lookups: Vec<Lookup>) -> Option<LayoutSpec> {
    let features: Vec<_> = features.iter().map(|f| (*f.0, vec![f.1])).collect();
    Some(LayoutSpec::simple(&features, lookups))
}

fn singles(map: &[(u16, u16)]) -> Lookup {
    Lookup::new(1, vec![Sub::Single(map.to_vec())])
}

fn pairs(list: &[(u16, u16, i16)]) -> Lookup {
    let one = |&(a, b, v): &(u16, u16, i16)| (a, vec![(b, Value::advance(v), Value::default())]);
    Lookup::new(2, vec![Sub::Pairs([4, 0], list.iter().map(one).collect())])
}

/// 四角の字形（なければ空）。
fn boxed(b: Option<[i16; 4]>) -> Vec<u8> {
    let corner = |x, y| (x, y, true);
    b.map_or(Vec::new(), |[l, b, r, t]| simple(&[&[corner(l, b), corner(l, t), corner(r, t), corner(r, b)]]))
}

/// 字形の書体（字形 0 と、余りの 3 つは空）。送りは [`char_font`] のもの（300 ＋ 7 × 番号）、左の余白は `lefts`。
fn drawn(chars: &str, glyphs: &[Vec<u8>], lefts: &[i16]) -> FontBuilder {
    let none = [const { Vec::new() }; 3];
    let all: Vec<_> = none.iter().take(1).chain(glyphs).chain(&none).cloned().collect();
    let left = |g: usize| g.checked_sub(1).and_then(|g| lefts.get(g)).copied().unwrap_or(0);
    let hmtx = (0..all.len()).fold(Be::new(), |b, g| b.u16(300 + 7 * g as u16).i16(left(g)));
    main(chars).with_glyf(&all, false).table(b"hmtx", hmtx.0)
}

/// 字ごとの箱の書体。
fn boxes(chars: &str, list: &[Option<[i16; 4]>]) -> FontBuilder {
    let glyphs: Vec<_> = list.iter().map(|b| boxed(*b)).collect();
    let lefts: Vec<_> = list.iter().map(|b| b.map_or(0, |b| b[0])).collect();
    drawn(chars, &glyphs, &lefts)
}

/// タイ文字の 4 書体（Ayuthaya など）の声調記号の動き：後ろに「ป」があれば、前の記号を低い形にする。`ก` 1・`่` 2・低い形 3・`ป` 4・`a` 5・空白 6。
fn thai(weight: u16) -> FontBuilder {
    let skip = vec![u16::MAX, u16::MAX];
    let machine = Machine {
        classes: 6,
        glyphs: vec![(2, 4), (4, 5)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1, 0], vec![0, 0, 0, 0, 1, 0], vec![3, 3, 3, 3, 3, 2]],
        entries: vec![(0, 0, skip.clone()), (2, 0x8000, skip.clone()), (2, 0, vec![0, u16::MAX]), (2, 0, skip)],
    };
    let low = aat::contextual(&machine, &[aat::lookup(6, &[(2, 3)], 2, 10)], 10);
    let chain = Chain { default: 1, subtables: vec![(aat::BOTH | 1, 1, low)], ..Chain::default() };
    let style = if weight == 700 { "Bold" } else { "Regular" };
    char_font("Main", style, weight, "ก่\u{e000}ปa ").table(b"morx", aat::morx(&[chain]))
}

/// 区切りの境で組みが切れるか：Chrome 159 で、Ayuthaya・Silom・Sathu・Krungthep の 1 つ目の「ก่」の記号の高さを測った 5 つの文。
#[test]
fn shaping_stops_at_item_boundaries() {
    let set = font_set(&[thai(400), thai(700), char_font("Fall", "Regular", 400, "漢")]);
    let first = |doc: &Doc| {
        with(doc, &set, |out| match out.glyphs.as_slice()[1].id.0 {
            2 => "高い",
            3 => "低い",
            _ => "ほか",
        })
    };
    for (text, want) in [("ก่", "高い"), ("ก่ป่", "低い"), ("ก่ ป่", "低い"), ("ก่aป่", "高い"), ("ก่漢ป่", "高い")]
    {
        assert_eq!(first(&one(text, |_| {})), want, "{text}");
    }
    for (weight, want) in [(400.0, "低い"), (700.0, "高い")] {
        let mut doc = one("ก่", |_| {});
        let s = doc.style(&["Main"], "", |s| s.weight = weight);
        doc.text(s, "ป่");
        assert_eq!(first(&doc), want, "{weight}");
    }
}

/// 文書の `text` は、同じ置き場と同じ組み手で続けて組む：どの順でも、1 つずつ新しい組み手で組んだものと同じ。
#[test]
fn texts_of_one_document_do_not_disturb_each_other() {
    let font = |family, by| {
        let gsub = layout(&[(b"liga", 0), (b"ss01", 1)], vec![singles(&[(1, 2)]), singles(&[(2, 3)])]);
        let gpos = layout(&[(b"kern", 0)], vec![pairs(&[(2, 2, by), (3, 3, 2 * by)])]);
        let spec = Spec { gsub, gpos, ..Spec::default() };
        spec.tables(char_font(family, "Regular", 400, "abc"))
    };
    let set = font_set(&[font("Main", -40), font("Fall", 25)]);
    let mut doc = Doc::default();
    let mut ends = vec![0];
    for (family, on) in [("Main", 0), ("Fall", 1), ("Main", 1), ("Fall", 0), ("Main", 0)] {
        let from = doc.features.len() as u32;
        doc.features.push(FeatureValue { tag: Tag(*b"ss01"), value: on });
        let s = doc.style(&[family], "", |s| s.features = TextRange { from, to: from + 1 });
        doc.text(s, "aab a");
        ends.push(doc.chars.len());
    }
    let b = budget();
    let none = FamilyNames::new(&b);
    let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
    let texts: Vec<_> = ends.windows(2).map(|w| TextInput { chars: &doc.chars[w[0]..w[1]], ..doc.input() }).collect();
    let shape = |order: &[usize]| {
        let mut docs = TextDocs {
            selector: &mut FontSelector::new(&b, &set, fallbacks),
            book: &mut StyleBook::new(&b),
            variations: &mut Variations::new(&b),
        };
        let mut shaper = Shaper::new(&b, &set);
        let mut one = |&k: &usize| {
            let out = shaper.shape_text(&mut docs, &texts[k]).unwrap();
            (k, out.runs.as_slice()[0].face, out.glyphs.as_slice().to_vec())
        };
        let mut all: Vec<_> = order.iter().map(&mut one).collect();
        all.sort_by_key(|x| x.0);
        all
    };
    let alone: Vec<_> = (0..texts.len()).flat_map(|k| shape(&[k])).collect();
    assert_eq!(shape(&[0, 1, 2, 3, 4]), alone);
    assert_eq!(shape(&[4, 2, 0, 3, 1]), alone);
    let ids = |k: usize| alone[k].2.iter().map(|g| (g.id.0, g.pos.x_advance)).collect::<Vec<_>>();
    assert_eq!((ids(0) == ids(1), ids(0) == ids(2), ids(0) == ids(3), ids(0) == ids(4)), (false, false, false, true));
}

/// 結合の記号の位置を決める表のない書体：字形の箱から置く（値は `hb-shape` 15.2.0 の答え。Chrome 159 の絵も同じ）。
#[test]
fn marks_are_placed_from_glyph_boxes() {
    // a（送り 307、箱 0〜500）・U+0301（上）・U+0323（下）・U+0302（上）・U+0315（右上）・U+0338（重ねる）
    let list = [[0, 0, 500, 500], [10, 600, 110, 700], [0, -200, 60, -100], [0, 400, 200, 450], [5, 520, 25, 620]];
    let mut all: Vec<_> = list.map(Some).to_vec();
    all.push(Some([-40, 100, 40, 300]));
    let font = || boxes("a\u{301}\u{323}\u{302}\u{315}\u{338}", &all);
    let show = |text| plain(font(), text);
    // 横は送り（307）の真ん中。上は 1/16 em（62）空け、もとから上にあれば、下げる量は半分
    assert_eq!(show("a\u{301}"), "0:1+307 2+0@-214,-19");
    // 下の記号は、間を空けて置いた所が上なら動かさない
    assert_eq!(show("a\u{323}"), "0:1+307 3+0@-184,0");
    // 同じ置き場は外へ積み、置き場が替わると基の字形から積み直す
    assert_eq!(show("a\u{302}\u{302}"), "0:1+307 4+0@-254,162 4+0@-254,274");
    assert_eq!(show("a\u{302}\u{315}"), "0:1+307 4+0@-254,162 5+0@-25,42");
    // 重ねる記号は、横だけ
    assert_eq!(show("a\u{338}"), "0:1+307 6+0@-154,0");
    // 積み直すかは、クラスでなく置き場で見る：U+064B（27）と U+0301（230）はどちらも上の真ん中なので、続けて積む
    let two = boxes("a\u{64b}\u{301}", &[[0, 0, 500, 500], [0, 400, 200, 450], [10, 600, 110, 700]].map(Some));
    assert_eq!(plain(two, "a\u{64b}\u{301}"), "0:1+307 2+0@-254,162 3+0@-214,74");
    // 基の字形がなければ、置かない。結合の記号の送りは 0（ずらさない）
    assert_eq!(show("\u{301}a"), "0:2+0@-314,0 1+307");
}

/// `morx` が消した字形（合字の 2 つ目からの部品など）をまたいで、前の字形に記号を置く。先頭のまとまりの始まりが消えた字形なら、置かない
/// （`hb-shape` 15.2.0 の答え。手元の Times などの `fi` の後ろの記号も同じ）。
#[test]
fn marks_reach_over_deleted_glyphs() {
    let list = [[10, 0, 300, 700], [20, 0, 250, 600], [30, 550, 130, 640], [5, 560, 205, 700]];
    let show = |gone: u16, text| {
        let gone = (aat::BOTH | 4, 1, aat::lookup(6, &[(gone, 0xffff)], 2, 8));
        let morx = aat::morx(&[Chain { default: 1, subtables: vec![gone], ..Chain::default() }]);
        plain(boxes("ab\u{301}\u{302}", &list.map(Some)).table(b"morx", morx), text)
    };
    for text in ["ab\u{302}", "abb\u{302}"] {
        assert_eq!(show(2, text), "0:1+307 4+0@-259,202", "{text}");
    }
    // 消えた記号は、積む数に入らない
    assert_eq!(show(3, "a\u{301}\u{302}"), "0:1+307 4+0@-259,202");
    // 消えた基の後ろ
    assert_eq!(show(2, "b\u{302}a"), "0:4+0 1+307");
    assert_eq!(show(1, "a\u{200d}\u{302}"), "0:0+0_ 4+0");
}

/// Apple の形の `kern` に状態機械（形 1）があり、その表を使う区切りでは、記号の送りを残す。使わないのは、`GPOS` の `kern` を当てるときと、
/// `kern` 表を当てない文字の種類（`hb-shape` 15.2.0。書体の作り 12 通り × 表 6 通り × 文 7 つの照らしから）。
#[test]
fn state_machines_in_kern_keep_mark_widths() {
    let still = Machine {
        classes: 4,
        glyphs: vec![],
        form: 6,
        states: vec![vec![0; 4]; 2],
        entries: vec![(0, 0, vec![u16::MAX])],
    };
    let machine = || aat::kern1(&still, &[]);
    let width = |tables: &[(u16, Vec<u8>)], gpos: &[u8; 4], kern: u32, text: &str| {
        let gpos = layout(&[(gpos, 0)], vec![pairs(&[(5, 5, 1)])]);
        let font = Spec { gpos, ..Spec::default() }.tables(main("a\u{301}ก\u{e48}"));
        let mut doc = one(text, |s| s.features = TextRange { from: 0, to: 1 });
        doc.features = vec![FeatureValue { tag: Tag(*b"kern"), value: kern }];
        let set = font_set(&[font.table(b"kern", aat::kern(tables))]);
        with(&doc, &set, |out| out.glyphs.as_slice()[1].pos.x_advance)
    };
    let pair = || (0, aat::kern0(&[(5, 5, 1)]));
    assert_eq!(width(&[pair()], b"dist", 1, "a\u{301}"), 0);
    for coverage in [1, 0x4001, 0x8001, 0x2001] {
        assert_eq!(width(&[(coverage, machine())], b"dist", 1, "a\u{301}"), 314, "{coverage:x}");
        assert_eq!(width(&[pair(), (coverage, machine())], b"dist", 0, "a\u{301}"), 314, "{coverage:x}");
    }
    assert_eq!(width(&[(1, machine())], b"kern", 1, "a\u{301}"), 0);
    assert_eq!(width(&[(1, machine())], b"kern", 0, "a\u{301}"), 314);
    let (thai, none) = (width(&[(1, machine())], b"dist", 1, "ก\u{e48}"), width(&[pair()], b"dist", 1, "ก\u{e48}"));
    assert_eq!(thai, none);
}

/// 結合のクラスごとの置き場（`hb-shape` 15.2.0 の答え。基は送り 307・箱 0〜500、記号の箱は 10〜110・300〜380）。
#[test]
fn every_class_has_its_seat() {
    let rows = [
        ('\u{1dce}', "-214,200"),
        ('\u{302b}', "-317,262"),
        ('\u{35c}', "-60,-442"),
        ('\u{361}', "-60,262"),
        ('\u{302d}', "-110,-442"),
        ('\u{302a}', "-317,-442"),
        ('\u{327}', "-214,-380"),
        ('\u{31b}', "-110,200"),
        ('\u{302c}', "-110,262"),
        ('\u{345}', "-214,0"),
        ('\u{301}', "-214,262"),
        ('\u{323}', "-214,-442"),
    ];
    for (mark, want) in rows {
        let font = boxes(&format!("a{mark}"), &[Some([0, 0, 500, 500]), Some([10, 300, 110, 380])]);
        assert_eq!(plain(font, &format!("a{mark}")), format!("0:1+307 2+0@{want}"), "{mark:?}");
    }
}

/// 箱は、描く点のすべてから作る：曲線の操作点は数え、1 点だけの輪郭は数えない（Chrome 159）。
#[test]
fn mark_boxes_count_control_points_but_not_lone_points() {
    let (on, off) = (|x, y| (x, y, true), |x, y| (x, y, false));
    let round: &[_] = &[on(0, 0), off(150, 600), on(300, 0)];
    let square: &[_] = &[on(0, 600), on(0, 700), on(100, 700), on(100, 600)];
    let glyphs = [simple(&[round]), simple(&[square, &[on(-300, -300)]])];
    let font = drawn("a\u{301}", &glyphs, &[0, -300]);
    // 上の端は、曲線の 300 でなく、操作点の 600。記号の箱は 0〜100・600〜700
    assert_eq!(plain(font, "a\u{301}"), "0:1+307 2+0@-204,62");
}

fn bold(s: &mut TextStyle) {
    s.weight = 700.0;
}

fn slanted(s: &mut TextStyle) {
    s.posture = Posture::Italic;
}

/// 書体にない太字と斜体（合成）は、記号と約物を見る箱を変える：点ごとに縦の 1/4 ずつ傾け、太さ 1/32 em の線で太らせる。記号の置き場は、Chrome 159
/// の絵の墨の端（横の始まりが 250、斜体で 233。縦の始まりが 562、太字で 578）と合う。
#[test]
fn marks_follow_the_synthesized_boxes() {
    let boxes = || {
        let font = boxes("a\u{301}", &[Some([100, 0, 500, 500]), Some([0, 560, 100, 700])]);
        font.table(
            b"hmtx",
            Be::new().u16(600).i16(0).u16(600).i16(100).u16(300).i16(0).u16(0).i16(0).u16(0).i16(0).u16(0).i16(0).0,
        )
    };
    let at = |set: fn(&mut TextStyle)| show(&one("a\u{301}", set), &font_set(&[boxes()]));
    assert_eq!(at(|_| {}), "0:1+600 2+0@-350,2");
    assert_eq!(at(slanted), "0:1+600 2+0@-508,2");
    assert_eq!(at(bold), "0:1+600 2+0@-350,34");
    // 合成を断れば、変わらない
    assert_eq!(at(|s| (s.posture, s.synth_style) = (Posture::Italic, false)), "0:1+600 2+0@-350,2");
}

/// 約物の半分に墨が収まるか：右の端を 1/1000 em ずつ動かした書体で、Chrome 159 が「、」を詰めた、いちばん右の端。
#[test]
fn synthesized_ink_decides_the_halves() {
    let (on, off) = (|x, y| (x, y, true), |x, y| (x, y, false));
    let square = |r| simple(&[&[on(100, 100), on(100, 500), on(r, 500), on(r, 100)]]);
    let corner = |r| simple(&[&[on(100, 100), on(100, 500), on(r, 100)]]);
    let low = |r| simple(&[&[on(100, -120), on(100, -20), on(r, -20), on(r, -120)]]);
    let diamond = |r| simple(&[&[on(100, 300), on(r / 2 + 50, 500), on(r, 300), on(r / 2 + 50, 100)]]);
    let hull = |r| simple(&[&[on(100, 100), on(100, 500), off(r, 300)]]);
    let round = |r| {
        let (a, b) = (on(r - 60, 500), on(r - 60, 100));
        simple(&[&[on(100, 100), on(100, 500), a, off(r, 500), on(r, 300), off(r, 100), b]])
    };
    let halves = Spec {
        gpos: layout(&[(b"halt", 0)], vec![Lookup::new(1, vec![Sub::Values(4, vec![(1, Value::advance(-500))])])]),
        ..Spec::default()
    };
    let closes = |glyph: Vec<u8>, set: fn(&mut TextStyle)| {
        let list = [glyph, boxed(Some([100, 0, 400, 700]))];
        let hmtx = (0..6).fold(Be::new(), |b, _| b.u16(1000).i16(100));
        let font = halves.tables(drawn("、」", &list, &[]).table(b"hmtx", hmtx.0));
        match show(&one("、」", set), &font_set(&[font])).as_str() {
            "0:1+500 2+1000" => true,
            "0:1+1000 2+1000" => false,
            other => panic!("{other}"),
        }
    };
    let both: fn(&mut TextStyle) = |s| {
        bold(s);
        slanted(s);
    };
    type Shape<'x> = (&'x dyn Fn(i16) -> Vec<u8>, [i16; 4]);
    let rows: [Shape<'_>; 6] = [
        (&square, [500, 375, 484, 354]),
        (&corner, [500, 475, 464, 446]),
        (&low, [500, 505, 484, 484]),
        (&diamond, [500, 425, 478, 405]),
        // 操作点は傾けるが、太らせない
        (&hull, [500, 425, 500, 425]),
        (&round, [500, 375, 484, 375]),
    ];
    // 1/4 単位の端数も見る：右の端は 375 ＋ 上の端の 1/4
    let top = |t| simple(&[&[on(100, 100), on(100, t), on(375, t), on(375, 100)]]);
    assert_eq!((closes(top(500), slanted), closes(top(501), slanted)), (true, false));
    for (k, (glyph, rights)) in rows.iter().enumerate() {
        for (set, &right) in [|_: &mut TextStyle| {}, slanted, bold, both].into_iter().zip(rights) {
            assert_eq!((closes(glyph(right), set), closes(glyph(right + 1), set)), (true, false), "{k} {right}");
        }
    }
}

/// 合字の部分ごとの置き場。基の字形がカーニングで受けたずれは、記号に入れない。
#[test]
fn marks_follow_ligature_parts_and_kerned_bases() {
    let all = [[0, 0, 300, 500], [0, 0, 300, 500], [0, 0, 300, 500], [0, 0, 100, 100]].map(Some);
    let font = || boxes("ab\u{e000}\u{334}", &all);
    let spec = Spec {
        gdef: Some(GdefSpec { classes: Some(Classes::of(&[(1, 1), (2, 1), (3, 2), (4, 3)])), ..GdefSpec::default() }),
        gsub: layout(
            &[(b"liga", 0)],
            vec![Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(3, vec![2])])])]) }],
        ),
        ..Spec::default()
    };
    // 合字の送りは 321。1 つ目の部分は 0〜160、2 つ目は 160〜320
    assert_eq!(plain(spec.tables(font()), "a\u{334}b\u{334}"), "0:3+321 4+0@-291,0 4+0@-131,0");
    // 置き場が同じでも、部分が替われば積み直す
    let high = [[0, 0, 300, 500], [0, 0, 300, 500], [0, 0, 300, 500], [0, 600, 100, 700]].map(Some);
    assert_eq!(
        plain(spec.tables(boxes("ab\u{e000}\u{301}", &high)), "a\u{301}\u{301}b\u{301}"),
        "0:3+321 4+0@-291,-19 4+0@-291,143 4+0@-131,-19"
    );
    // 3 つの部分：k 番目の始まりは、送り 335 の k/3（111・223）。送りを先に割って掛けると、3 つ目が 222 になる
    let three = Spec {
        gdef: Some(GdefSpec { classes: Some(Classes::of(&[(1, 1), (2, 1), (5, 2), (6, 3)])), ..GdefSpec::default() }),
        gsub: layout(
            &[(b"liga", 0)],
            vec![Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(5, vec![2, 1])])])]) }],
        ),
        ..Spec::default()
    };
    let wide = boxes("abcd\u{e000}\u{334}", &[&[Some([0, 0, 300, 500]); 5][..], &all[3..]].concat());
    assert_eq!(plain(three.tables(wide), "a\u{334}b\u{334}a\u{334}"), "0:5+335 6+0@-330,0 6+0@-219,0 6+0@-107,0");
    // `kern` 表は、量を前後の字形に半分ずつ分け、後ろの字形はその分ずれる。記号はずれる前の所に残る（Chrome 159。Times の
    // `AV̄` の横棒は、V の左の端から見て、`V̄` より 13 px〔200 px の字〕右。`hb-shape` は付いていく）
    let kern = Spec { kern: vec![(1, KernPairs::Sorted(vec![(1, 2, -40)]))], ..Spec::default() };
    assert_eq!(plain(kern.tables(font()), "ab\u{334}"), "0:1+287 2+294@-20,0 4+0@-187,0");
}

/// 位置の 2 段：`GPOS` に `kern` がなければ、`kerx` か `kern` 表の、行に沿う対だけを足す。
#[test]
fn second_stage_takes_only_pairs_along_the_line() {
    let gpos = |tag: &[u8; 4]| Spec { gpos: layout(&[(tag, 0)], vec![pairs(&[(1, 2, 100)])]), ..Spec::default() };
    let gsub = Spec { gsub: layout(&[(b"zzzz", 0)], vec![singles(&[(1, 1)])]), ..Spec::default() };
    let cross = |bit: u32| aat::kerx(2, &[(0, aat::kerx0(&[(1, 2, -30)])), (bit, aat::kerx0(&[(1, 2, -500)]))]);
    let with_kerx = |spec: &Spec| spec.tables(gsub.tables(main("ab"))).table(b"kerx", cross(aat::CROSS_STREAM));
    // `GPOS` の `kern` があれば、`kerx` は当てない
    assert_eq!(plain(with_kerx(&gpos(b"kern")), "ab"), "0:1+407 2+314");
    // なければ、`GPOS` のあとに `kerx` の対だけ（行から離れる −500 は当てない）
    assert_eq!(plain(with_kerx(&gpos(b"dist")), "ab"), "0:1+392 2+299@-15,0");
    // `GSUB` のない書体では `kerx` が先で、`GPOS` は当てない
    let alone = gpos(b"dist").tables(main("ab")).table(b"kerx", cross(aat::CROSS_STREAM));
    assert_eq!(plain(alone, "ab"), "0:1+292 2+299@-15,-500");
}

/// `trak` を足す字形と、字形の前までに足した回数。付いた記号は、付いた先の回数に戻す。
#[test]
fn track_counts_skip_marks_and_return_to_the_base() {
    // a・b・結合の記号（付く点あり）・U+20DD・ZWJ
    let marks = vec![(3, 0, Anchor::new(0, 0))];
    let on = |x, y| vec![Some(Anchor::new(x, y))];
    let attach = Lookup::new(4, vec![Sub::Marks(1, marks, vec![(1, on(10, 300)), (2, on(20, 300))])]);
    let spec = Spec {
        gdef: Some(GdefSpec { classes: Some(Classes::of(&[(1, 1), (2, 1), (3, 3)])), ..GdefSpec::default() }),
        gpos: layout(&[(b"mark", 0)], vec![attach]),
        ..Spec::default()
    };
    let track = Track { sizes: vec![12 << 16, 24 << 16], tracks: vec![(0, vec![-30, -60])] };
    let font = || spec.tables(main("ab\u{301}\u{20dd}\u{200d}"));
    let tracked = font().table(b"trak", aat::trak(Some(&track), None)).table(b"STAT", stat());
    let seen = |font: FontBuilder, text: &str| {
        with(&one(text, |s| s.size = 12.0), &font_set(&[font]), |out| {
            let one = |g: &RunGlyph| {
                format!("{}{}{}", g.id.0, if g.flags & glyph_flags::TRACKED != 0 { "'" } else { "." }, g.tracks)
            };
            let all: Vec<_> = out.glyphs.as_slice().iter().map(one).collect();
            (out.runs.as_slice()[0].track, all.join(" "))
        })
    };
    assert_eq!(seen(tracked, "aa\u{301}b\u{20dd}\u{200d}a"), (-30.0, "1'0 1'1 3.1 2'2 4.3 5.3 1'3".into()));
    // `STAT` がなければ足さない
    let no_stat = font().table(b"trak", aat::trak(Some(&track), None));
    assert_eq!(seen(no_stat, "aa"), (0.0, "1.0 1.0".into()));
}

/// [`every_feature`] の書体が持つ feature。
#[rustfmt::skip]
const EVERY: [&[u8; 4]; 56] = [
    b"liga", b"clig", b"calt", b"kern", b"chws", b"locl", b"ccmp", b"rlig", b"rclt", b"rvrn", b"ltra", b"ltrm", b"curs", b"dist",
    b"abvm", b"blwm", b"mark", b"mkmk", b"dlig", b"hlig", b"smcp", b"c2sc", b"pcap", b"c2pc", b"unic", b"titl", b"lnum", b"onum", b"pnum", b"tnum", b"frac", b"afrc",
    b"ordn", b"zero", b"jp78", b"jp83", b"jp90", b"jp04", b"smpl", b"trad", b"fwid", b"pwid", b"ruby", b"subs", b"sups", b"palt", b"halt", b"ss01",
    b"vert", b"numr", b"dnom", b"ljmo", b"init", b"case", b"salt", b"swsh",
];

/// 字 1 つに feature 1 つの書体（`gone` は持たない）で組んで、当たった feature を、既定の組との違い（`+足した -外した`）で並べる。
fn every_feature(gone: &[&[u8; 4]], set: impl FnOnce(&mut TextStyle), features: &[(&[u8; 4], u32)]) -> String {
    let count = EVERY.len() as u16;
    let text: String = (0u32..).take(EVERY.len()).map(|k| char::from_u32(0x250 + k).unwrap()).collect();
    let mut order: Vec<u16> = (0..count).filter(|&k| !gone.contains(&EVERY[usize::from(k)])).collect();
    order.sort_by_key(|&k| EVERY[usize::from(k)]);
    // 字形 k ＋ 1 が、当たれば k ＋ 1 ＋ 数
    let lookups = order.iter().map(|&k| singles(&[(k + 1, k + 1 + count)])).collect();
    let on: Vec<_> = order.iter().zip(0..).map(|(&k, at)| (EVERY[usize::from(k)], at)).collect();
    let spec = Spec { gsub: layout(&on, lookups), ..Spec::default() };
    let twice: String =
        text.chars().chain((0..count).map(|k| char::from_u32(0xe000 + u32::from(k)).unwrap())).collect();
    let mut doc = Doc::default();
    doc.features = features.iter().map(|f| FeatureValue { tag: Tag(*f.0), value: f.1 }).collect();
    let all = TextRange { from: 0, to: features.len() as u32 };
    let s = doc.style(&["Main"], "", |s| (s.features, _) = (all, set(s)));
    doc.text(s, &text);
    with(&doc, &font_set(&[spec.tables(main(&twice))]), |out| {
        let mut show = String::new();
        for (k, g) in out.glyphs.as_slice().iter().enumerate() {
            let (on, usual) = (g.id.0 as usize > EVERY.len(), k < 18);
            if on != usual {
                show += &format!("{}{} ", if on { "+" } else { "-" }, core::str::from_utf8(EVERY[k]).unwrap());
            }
        }
        show.trim_end().into()
    })
}

/// 値ごとに当たる feature（同じ作りの書体で、Chrome 159 が当てた組。初めの 18 が既定の組）。
#[test]
fn features_of_each_value_match_chrome() {
    use crate::text::input::variants as v;
    type Set = fn(&mut TextStyle);
    type Row = (Set, &'static [(&'static [u8; 4], u32)], &'static str);
    let speed = |s: &mut TextStyle| s.rendering = TextRendering::OptimizeSpeed;
    let rows: &[Row] = &[
        (|_| {}, &[], ""),
        (|s| s.word_spacing = 2.0, &[], ""),
        // 字の間は、書いた合字の値にも勝つ
        (|s| s.letter_spacing = 2.0, &[], "-liga -clig -calt"),
        (|s| s.letter_spacing = -1.0, &[], "-liga -clig -calt"),
        (|s| (s.letter_spacing, s.variants) = (2.0, v::COMMON_LIGATURES | v::CONTEXTUAL), &[], "-liga -clig -calt"),
        (|s| (s.letter_spacing, s.variants) = (2.0, v::DISCRETIONARY_LIGATURES), &[], "-liga -clig -calt"),
        (|s| s.letter_spacing = 2.0, &[(b"liga", 1)], "-clig -calt"),
        (|s| s.letter_spacing = 2.0, &[(b"dlig", 1)], "-liga -clig -calt +dlig"),
        // 速さは、書いた値に負ける
        (|s| s.rendering = TextRendering::OptimizeSpeed, &[], "-liga -clig -calt"),
        (|s| s.variants = v::COMMON_LIGATURES, &[(b"calt", 0)], "-calt"),
        (|s| s.variants = v::NO_COMMON_LIGATURES, &[], "-liga -clig"),
        (|s| s.variants = v::NO_CONTEXTUAL, &[], "-calt"),
        (|s| s.variants = v::DISCRETIONARY_LIGATURES | v::HISTORICAL_LIGATURES, &[], "+dlig +hlig"),
        (|s| s.kerning = Kerning::None, &[], "-kern"),
        (|s| s.kerning = Kerning::None, &[(b"kern", 1)], ""),
        (|s| s.kerning = Kerning::Normal, &[(b"kern", 0)], "-kern"),
        (|s| s.variants = v::TABULAR_NUMS, &[(b"tnum", 0)], ""),
        (|s| s.variants = v::SUPER | v::SLASHED_ZERO, &[], "+zero +sups"),
        // `font-variant-position` だけは、`font-feature-settings` より後
        (|s| s.variants = v::SUPER, &[(b"sups", 0), (b"zero", 1)], "+zero +sups"),
        (|s| s.variants = v::SUB | v::SLASHED_ZERO, &[(b"subs", 0), (b"zero", 0)], "+subs"),
        (|s| s.caps = CapsVariant::SmallCaps, &[], "+smcp"),
        (|s| s.caps = CapsVariant::AllSmallCaps, &[], "+smcp +c2sc"),
        (|s| s.caps = CapsVariant::PetiteCaps, &[], "+pcap"),
        (|s| s.caps = CapsVariant::AllPetiteCaps, &[], "+pcap +c2pc"),
        (|s| s.caps = CapsVariant::Unicase, &[], "+unic"),
        (|s| s.caps = CapsVariant::TitlingCaps, &[], "+titl"),
        (|s| s.caps = CapsVariant::SmallCaps, &[(b"smcp", 0)], ""),
        // `chws` は、`space-all` か、0 でない `palt`・`halt` で外れる
        (|s| s.trim = SpacingTrim::SpaceAll, &[], "-chws"),
        (|s| s.trim = SpacingTrim::SpaceAll, &[(b"chws", 1)], ""),
        (|_| {}, &[(b"palt", 1)], "-chws +palt"),
        (|_| {}, &[(b"halt", 1)], "-chws +halt"),
        (|_| {}, &[(b"palt", 0)], ""),
        (|_| {}, &[(b"palt", 1), (b"palt", 0)], ""),
        // 同じ名前は後が勝つ。既定の組も外せる
        (|_| {}, &[(b"ss01", 1), (b"ss01", 0)], ""),
        (|_| {}, &[(b"ss01", 0), (b"ss01", 1)], "+ss01"),
        (|_| {}, &[(b"locl", 0), (b"rlig", 0), (b"rvrn", 0), (b"mark", 0)], "-locl -rlig -rvrn -mark"),
    ];
    for (k, (set, features, want)) in rows.iter().enumerate() {
        assert_eq!(every_feature(&[], set, features), *want, "{k}");
    }
    let both = |bits: u32| every_feature(&[], |s| (s.variants, _) = (bits, speed(s)), &[]);
    assert_eq!(both(v::COMMON_LIGATURES), "-calt");
    assert_eq!(both(v::CONTEXTUAL), "-liga -clig");
    assert_eq!(both(v::DISCRETIONARY_LIGATURES), "-liga -clig -calt +dlig");
    // ほかの幅の feature では、`chws` は外れない
    for tag in [b"pwid", b"fwid", b"hwid", b"twid", b"qwid", b"vhal", b"vpal"] {
        assert!(!every_feature(&[], |_| {}, &[(tag, 1)]).contains("-chws"), "{tag:?}");
    }
}

/// `GPOS` で、字形 `g` の送りに `by` を足す表。
fn widen(g: u16, by: i16) -> Lookup {
    Lookup::new(1, vec![Sub::Values(4, vec![(g, Value::advance(by))])])
}

fn marked(classes: &[(u16, u16)]) -> Option<GdefSpec> {
    Some(GdefSpec { classes: Some(Classes::of(classes)), ..GdefSpec::default() })
}

/// 結合の記号の送りを 0 にする時：ジャワなどは `GPOS` の前なので、足した送りが残る。ふつうの文字の種類は後。
#[test]
fn marks_lose_their_width_before_or_after_placing() {
    let show = |chars: &str| {
        let spec =
            Spec { gdef: marked(&[(2, 3)]), gpos: layout(&[(b"dist", 0)], vec![widen(2, 50)]), ..Spec::default() };
        plain(spec.tables(main(chars)), chars)
    };
    assert_eq!(show("a\u{301}"), "0:1+307 2+0");
    assert_eq!(show("\u{a98f}\u{a980}"), "0:1+307 2+50");
}

/// `morx` で置き換える書体は、`GDEF` で記号の字形だけを 0 にし、左へはずらさない（行と交わる向きの `kern` があり、箱から置かないとき）。タイ文字は
/// どれも残す。
#[test]
fn marks_of_apple_fonts_lose_their_width_by_class() {
    let show = |chars: &str, class: u16| {
        let same = aat::morx(&[Chain { default: 1, ..Chain::default() }]);
        let cross = aat::kern(&[(0x4000, aat::kern0(&[(1, 1, 5)]))]);
        let spec = Spec { gdef: marked(&[(1, 1), (2, class)]), ..Spec::default() };
        plain(spec.tables(main(chars)).table(b"morx", same).table(b"kern", cross), chars)
    };
    assert_eq!(show("a\u{301}", 3), "0:1+307 2+0");
    assert_eq!(show("a\u{301}", 1), "0:1+307 2+314");
    assert_eq!(show("ก\u{e48}", 3), "0:1+307 2+314");
}

/// `GPOS` と `kerx` を持つ書体で、`GPOS` の `kern` を当てなければ、書体の記号の送りが残る（ヒラギノの W8 の `か゚` に `font-kerning: none`。
/// Chrome 159）。`GPOS` に `kern` がない書体は、いつも残る。
#[test]
fn marks_keep_their_width_when_kerx_takes_over() {
    let show = |tag: &[u8; 4], kerning: Kerning| {
        let spec = Spec {
            gdef: marked(&[(1, 1), (2, 3)]),
            gsub: layout(&[(b"zzzz", 0)], vec![singles(&[(1, 1)])]),
            gpos: layout(&[(tag, 0)], vec![pairs(&[(1, 1, -40)])]),
            ..Spec::default()
        };
        let font = spec.tables(main("a\u{301}")).table(b"kerx", aat::kerx(2, &[(0, aat::kerx0(&[(1, 1, -40)]))]));
        show(&one("a\u{301}", |s| s.kerning = kerning), &font_set(&[font]))
    };
    assert_eq!(show(b"kern", Kerning::Auto), "0:1+307 2+0");
    assert_eq!(show(b"kern", Kerning::None), "0:1+307 2+314");
    assert_eq!(show(b"zzzz", Kerning::Auto), "0:1+307 2+314");
}

/// 見えない字のうち、置き換えの照合で飛ばさないもの：モンゴル文字の選び・旗のタグと、記号の並べ替えを止めている U+034F。
#[test]
fn some_hidden_characters_are_not_skipped() {
    // 字形 1・2 の合字（間に見えない字）
    let joined = |first: char, hidden: char, last: char| {
        let pair = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(3, vec![2])])])]);
        let spec = Spec { gsub: layout(&[(b"ccmp", 0)], vec![pair]), ..Spec::default() };
        let font = spec.tables(main(&format!("{first}{last}\u{e000}")));
        let doc = one(&format!("{first}{hidden}{last}"), |_| {});
        with(&doc, &font_set(&[font]), |out| out.glyphs.as_slice()[0].id == GlyphId(3))
    };
    for skipped in ['\u{200b}', '\u{2060}', '\u{34f}'] {
        assert!(joined('a', skipped, 'b'), "{skipped:?}");
    }
    for seen in ['\u{180b}', '\u{180d}', '\u{180f}', '\u{e0020}', '\u{e007f}'] {
        assert!(!joined('a', seen, 'b'), "{seen:?}");
    }
    // U+034F が、上の記号（230）を下の記号（220）の前に留めている
    assert!(!joined('\u{301}', '\u{34f}', '\u{323}'));
    assert!(joined('\u{323}', '\u{34f}', '\u{301}'));
    // 後ろが記号でなければ、並べ替えは起きず、留めてもいない
    assert!(joined('\u{301}', '\u{34f}', 'b'));
    // タイ文字の U+0E38（103）は、並べ替えでは 3 とみる（U+0E3A は 9）
    assert!(joined('\u{e38}', '\u{34f}', '\u{e3a}'));
    assert!(!joined('\u{e3a}', '\u{34f}', '\u{e38}'));
    // チベット文字の母音（132・130）とテルグ文字の長さの印（84）も、並べ替えの順で決まる（どれも `hb-shape` 15.2.0 と同じ）
    assert!(joined('\u{f74}', '\u{34f}', '\u{f72}'));
    assert!(!joined('\u{f72}', '\u{34f}', '\u{f74}'));
    assert!(joined('\u{c55}', '\u{34f}', '\u{c4d}'));
    assert!(!joined('\u{c4d}', '\u{34f}', '\u{c55}'));
    // 留めた記号が前の字と 1 字に合わさっても、留めたまま（字形 3 は「é」、4 が合字）
    let held = |text: &str| {
        let pair = Lookup::new(4, vec![Sub::Ligatures(vec![(3, vec![(4, vec![2])])])]);
        let spec = Spec { gsub: layout(&[(b"ccmp", 0)], vec![pair]), ..Spec::default() };
        plain(spec.tables(main("e\u{323}é\u{e000}")), text)
    };
    assert_eq!([held("é\u{323}"), held("e\u{301}\u{34f}\u{323}")], ["0:4+328", "0:3+321 0+0_ 2+0@-161,-62"]);
}

/// ほかの字形を借りる空白は、合字に入ったら自分の幅を失う。付いた記号は、1/720 em の端数まで空白の頭に戻る。
#[test]
fn borrowed_spaces_carry_their_fractions() {
    let font = |spec: Spec| spec.tables(main("a b\u{301}"));
    // U+2009 は 1/5 em
    assert_eq!(plain(font(Spec::default()), "a\u{2009}b"), "0:1+221040 2+144000 3+231120");
    let pair = Lookup::new(4, vec![Sub::Ligatures(vec![(2, vec![(4, vec![3])])])]);
    let joined = Spec { gsub: layout(&[(b"liga", 0)], vec![pair]), ..Spec::default() };
    assert_eq!(plain(font(joined), "a\u{2009}b"), "0:1+221040 4+236160");
    let marks = Sub::Marks(1, vec![(4, 0, Anchor::new(0, 0))], vec![(2, vec![Some(Anchor::new(10, 20))])]);
    let on = Spec {
        gdef: marked(&[(2, 1), (4, 3)]),
        gpos: layout(&[(b"mark", 0)], vec![Lookup::new(4, vec![marks])]),
        ..Spec::default()
    };
    // U+2006 は 1/6 em（166 と 2/3 単位）
    assert_eq!(plain(font(on), "a\u{2006}\u{301}"), "0:1+221040 2+120000 4+0@-112800,14400");
}

/// 記号の箱の端は、1 em の座標との行き来の誤差で 1 単位ずれない。
#[test]
fn box_edges_are_whole_units() {
    // 1001〜1023 の奇数は、1/1000 倍して 1000 倍すると、もとの数にならない
    for low in (1..300).chain(1_001..1_024) {
        let font = boxes("a\u{301}", &[Some([0, 0, 500, 700 + low]), Some([0, low, 100, low + 20])]);
        assert_eq!(plain(font, "a\u{301}"), "0:1+307 2+0@-204,762", "{low}");
    }
}

/// 頭で消えた字形のまとまりは、次の字形が引き受ける。
#[test]
fn a_deleted_head_hands_over_its_cluster() {
    let gone = (aat::BOTH | 4, 1, aat::lookup(6, &[(1, 0xffff)], 2, 6));
    let font = main("ab").table(b"morx", aat::morx(&[Chain { default: 1, subtables: vec![gone], ..Chain::default() }]));
    let seen = |text: &str| {
        with(&one(text, |_| {}), &font_set(core::slice::from_ref(&font)), |out| {
            out.glyphs.as_slice().iter().map(|g| (g.id.0, g.cluster)).collect::<Vec<_>>()
        })
    };
    assert_eq!(seen("aabb"), [(2, 0), (2, 3)]);
    assert_eq!(seen("bab"), [(2, 0), (2, 2)]);
}

/// 合字に入って消えた記号の抜けがらは、対のカーニングが飛ばす：`kerx` でも、記号を飛ばす `GPOS` でも（`hb-shape` 15.2.0）。
#[test]
fn kerning_skips_marks_taken_into_ligatures() {
    // `a`（1）＋ U+0301（2）→ 4、`b`（3）
    let machine = Machine {
        classes: 6,
        glyphs: vec![(1, 4), (2, 5)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1, 0], vec![0, 0, 0, 0, 1, 0], vec![0, 0, 0, 0, 1, 2]],
        entries: vec![(0, 0, vec![0]), (2, 0x8000, vec![0]), (0, 0xa000, vec![0])],
    };
    let actions = [aat::action(0, -2), aat::action(0xc000_0000, -1)];
    let made = aat::ligature(&machine, &actions, &[0, 0, 0], &[4], 8);
    let chain = Chain { default: 1, subtables: vec![(aat::BOTH | 2, 1, made)], ..Chain::default() };
    let spec = Spec { gdef: marked(&[(1, 1), (2, 3), (3, 1), (4, 2)]), ..Spec::default() };
    let morx = aat::morx(&[chain]);
    let font = |spec: &Spec| spec.tables(main("a\u{301}b\u{e000}")).table(b"morx", morx.clone());
    let kerx = font(&spec).table(b"kerx", aat::kerx(2, &[(0, aat::kerx0(&[(4, 3, -30)]))]));
    assert_eq!(plain(kerx, "a\u{301}b"), "0:4+313 3+306@-15,0");
    let gpos = layout(&[(b"kern", 0)], vec![Lookup { flag: 8, ..pairs(&[(4, 3, -30)]) }]);
    let gpos = font(&Spec { gpos, ..spec });
    assert_eq!(plain(gpos, "a\u{301}b"), "0:4+298 3+321");
}

/// `chws` を持つ書体では、範囲の中の約物は `chws` だけが詰める（`halt` を重ねない）。
#[test]
fn chws_replaces_halt_inside_a_run() {
    let show = |features: &[(&[u8; 4], u16)], text: &str| {
        let lookups = vec![pairs(&[(1, 2, -40)]), widen(1, -100), widen(2, -100)];
        // 閉じは左、開きは右に寄せた墨
        let ink = if text.starts_with('、') { [0, 0, 100, 100] } else { [200, 0, 300, 100] };
        let list = [Some(ink), Some(ink)];
        let spec = Spec { gpos: layout(features, lookups), ..Spec::default() };
        plain(spec.tables(boxes(text, &list)), text)
    };
    assert_eq!(show(&[(b"halt", 1)], "、」"), "0:1+207 2+314");
    assert_eq!(show(&[(b"chws", 0), (b"halt", 1)], "、」"), "0:1+267 2+314");
    // 開きは、範囲の頭だけが端
    assert_eq!(show(&[(b"halt", 2)], "（「"), "0:1+307 2+214");
    assert_eq!(show(&[(b"chws", 0), (b"halt", 2)], "（「"), "0:1+267 2+314");
    // 全角とみなさない開きの引用符も、開き（墨が左にあるので、詰めると右が減る。Chrome 159 の `trim-start`）
    let quote = |features: &[(&[u8; 4], u16)]| {
        let spec = Spec { gpos: layout(features, vec![pairs(&[]), widen(1, -100)]), ..Spec::default() };
        let font = spec.tables(boxes("“か", &[Some([0, 0, 100, 100]), Some([0, 0, 300, 300])]));
        self::show(&one("“か", |s| s.trim = SpacingTrim::TrimStart), &font_set(&[font]))
    };
    assert_eq!(quote(&[(b"halt", 1)]), quote(&[(b"chws", 0), (b"halt", 1)]));
    assert_eq!(quote(&[(b"halt", 1)]), "0:1+207 2+314");
}

/// `chws` を持つ書体は、並びで後ろの書体へ回る字の隣では詰めない（続けて組む範囲の中で「ない字」が続く）。並びで前の書体が描く字の隣は範囲の端で、
/// `halt` が詰める。`chws` がなければ、どちらの隣でも詰める（Chrome 159）。
#[test]
fn chws_keeps_the_side_facing_a_later_font() {
    let show = |chws: bool, families: &[&str], text: &str| {
        let chws = chws.then(|| (*b"chws", vec![2]));
        let features: Vec<_> = chws.into_iter().chain([(*b"halt", vec![0, 1])]).collect();
        let lookups = vec![widen(1, -100), widen(2, -100), pairs(&[])];
        let spec = Spec { gpos: Some(LayoutSpec::simple(&features, lookups)), ..Spec::default() };
        // 閉じは左、開きは右に寄せた墨
        let main = spec.tables(boxes("」「", &[Some([0, 0, 100, 100]), Some([200, 0, 300, 100])]));
        let set = font_set(&[main, char_font("Fall", "Regular", 400, "『』")]);
        let mut doc = Doc::default();
        let s = doc.style(families, "", |_| {});
        doc.text(s, text);
        self::show(&doc, &set)
    };
    for (families, chws, [open, close]) in [
        (["Main", "Fall"], true, [314, 307]),
        (["Main", "Fall"], false, [214, 207]),
        (["Fall", "Main"], true, [214, 207]),
        (["Fall", "Main"], false, [214, 207]),
    ] {
        assert_eq!(show(chws, &families, "』「"), format!("1:2+314|0:2+{open}"), "{families:?} {chws}");
        assert_eq!(show(chws, &families, "」』"), format!("0:1+{close}|1:2+314"), "{families:?} {chws}");
    }
}

/// `trak` は、旗の組の 2 つ目と、つないだ絵文字の後ろの字の前では足さない。
#[test]
fn track_counts_treat_flags_and_joined_pictures_as_one() {
    let track = Track { sizes: vec![12 << 16, 24 << 16], tracks: vec![(0, vec![-30, -60])] };
    let font = main("\u{1f1ef}\u{2603}\u{200d}\u{1f3fb}\u{ff71}\u{ff9e}\u{ff9f} ")
        .table(b"trak", aat::trak(Some(&track), None))
        .table(b"STAT", stat());
    let seen = |text: &str| {
        with(&one(text, |s| s.size = 12.0), &font_set(core::slice::from_ref(&font)), |out| {
            out.glyphs.as_slice().iter().map(|g| g.flags & glyph_flags::TRACKED != 0).collect::<Vec<_>>()
        })
    };
    assert_eq!(seen("\u{1f1ef}\u{1f1ef}\u{1f1ef}\u{1f1ef}"), [true, false, true, false]);
    assert_eq!(seen("\u{2603}\u{200d}\u{2603}\u{2603}"), [true, false, false, true]);
    // 肌の色の印は、頭にあれば足す
    assert_eq!(seen("\u{1f3fb}\u{2603}\u{1f3fb}"), [true, true, false]);
    // 半角の濁点と半濁点も、前の字と 1 つ
    assert_eq!(seen("\u{ff71}\u{ff9e}\u{ff71}\u{ff9f}\u{ff71}"), [true, false, true, false, true]);
    // 見えない字（空白の字形を幅 0 で描く）には足さない
    assert_eq!(seen("\u{2603}\u{200b}\u{2603}"), [true, false, true]);
    // 1 字ずつ組む書体（絵の表がある）でも、前までの回数は区切りの頭から数える
    let font = main("ab").table(b"trak", aat::trak(Some(&track), None)).table(b"STAT", stat());
    let set = font_set(&[font.table(b"sbix", sbix(3, &[vec![1, 2]]))]);
    let counts = with(&one("abab", |s| s.size = 12.0), &set, |out| {
        out.glyphs.as_slice().iter().map(|g| g.tracks).collect::<Vec<_>>()
    });
    assert_eq!(counts, [0, 1, 2, 3]);
}

/// `trak` の量は、書いた文字の大きさで決まる（`font-size-adjust` の倍率を掛ける前。Chrome 159 で、`system-ui` の 9・12・30 px の長さを測った）。
#[test]
fn track_sizes_ignore_the_adjustment() {
    let track = Track { sizes: vec![12 << 16, 24 << 16], tracks: vec![(0, vec![-30, -60])] };
    let font = main("ab").table(b"trak", aat::trak(Some(&track), None)).table(b"STAT", stat());
    let set = font_set(&[font]);
    let seen = |size: f64, adjust: f64| {
        let doc = one("ab", |s| (s.size, s.adjust_metric, s.adjust) = (size, AdjustMetric::ExHeight, adjust));
        with(&doc, &set, |out| (out.runs.as_slice()[0].scale, out.runs.as_slice()[0].track))
    };
    // `x` がないので、OS/2 の 500 から
    assert_eq!([seen(12.0, 1.0), seen(24.0, 0.25)], [(2.0, -30.0), (0.5, -60.0)]);
}

/// 私用領域の古いタイ文字の形は、`GSUB` に `thai` の組がない書体でだけ使う（Sukhumvit Set は両方を持つ）。
#[test]
fn old_thai_shapes_need_a_font_without_thai() {
    let font = |tag: [u8; 4]| {
        let mut gsub = LayoutSpec::simple(&[(*b"liga", vec![0])], vec![singles(&[(9, 9)])]);
        gsub.scripts[0].tag = tag;
        Spec { gsub: Some(gsub), ..Spec::default() }.tables(main("\u{e1b}\u{e48}\u{f705}"))
    };
    let mark = |font: FontBuilder| {
        with(&one("\u{e1b}\u{e48}", |_| {}), &font_set(&[font]), |out| out.glyphs.as_slice()[1].id.0)
    };
    assert_eq!([mark(font(*b"DFLT")), mark(font(*b"thai"))], [3, 2]);
}

/// 消した字形は、`trak` の回数に入らない。消した字形をまたいで付いた字形（`kerx` の形 4）の回数も、付いた先より前の旗の数。後ろから読む表では、文の
/// 終わりの字形が、消した後ろの字形に付き、その前の字形の全部（自分も）を数える。
#[test]
fn track_counts_leave_out_deleted_glyphs() {
    const BACKWARD: u32 = 0x1000_0000;
    let gone = (aat::BOTH | 4, 1, aat::lookup(6, &[(2, 0xffff)], 2, 7));
    let hook = Machine {
        classes: 6,
        glyphs: vec![(1, 4), (3, 5)],
        form: 2,
        states: vec![vec![0, 0, 0, 0, 1, 2]; 2],
        entries: vec![(0, 0, vec![0xffff]), (0, 0x8000, vec![0xffff]), (0, 0, vec![0])],
    };
    // `a` を、消した `b`（字形の分類 2）に付ける
    let back = Machine { glyphs: vec![(1, 5)], states: vec![vec![0, 0, 1, 0, 1, 2]; 2], ..hook.clone() };
    let track = Track { sizes: vec![12 << 16, 24 << 16], tracks: vec![(0, vec![-30, -60])] };
    let font = |form: u32, hook: &Machine| {
        let hooked = aat::kerx4(hook, &aat::Attach::Places(vec![[30, 40, 0, 0]]), 7);
        let chain = Chain { default: 1, subtables: vec![gone.clone()], ..Chain::default() };
        let font = main("abc").table(b"morx", aat::morx(&[chain])).table(b"kerx", aat::kerx(2, &[(form, hooked)]));
        font_set(&[font.table(b"trak", aat::trak(Some(&track), None)).table(b"STAT", stat())])
    };
    let seen = |set: &FontSet, text: &str| {
        with(&one(text, |s| s.size = 12.0), set, |out| {
            let one = |g: &RunGlyph| {
                let own = if g.flags & glyph_flags::TRACKED != 0 { "'" } else { "." };
                format!("{}{own}{}@{}", g.id.0, g.tracks, g.pos.x_offset)
            };
            out.glyphs.as_slice().iter().map(one).collect::<Vec<_>>().join(" ")
        })
    };
    let set = font(4, &hook);
    assert_eq!(seen(&set, "aba"), "1'0@0 1'1@0");
    // `c` は `a` の頭（回数 1）へ戻る
    assert_eq!(seen(&set, "aaca"), "1'0@0 1'1@0 3'1@-277 1'3@0");
    assert_eq!(seen(&set, "aabca"), "1'0@0 1'1@0 3'1@-277 1'3@0");
    let set = font(4 | BACKWARD, &back);
    assert_eq!([seen(&set, "ab"), seen(&set, "abc")], ["1'1@337", "1'1@337 3'1@0"]);
}

/// 一緒に組んだ後ろの字の字形に付いた字形（後ろから読む `kerx` の形 4）は、付いた先が代わりの書体で描かれて並びに出なくても、付いた先までの間の
/// 送りと `trak` の回数をそのまま持つ：回数は、並びの足す字形の数を超える。
#[test]
fn track_counts_reach_glyphs_drawn_by_another_font() {
    const BACKWARD: u32 = 0x1000_0000;
    let hook = Machine {
        classes: 6,
        glyphs: vec![(1, 5), (4, 4)],
        form: 2,
        states: vec![vec![0, 0, 0, 0, 1, 2]; 2],
        entries: vec![(0, 0, vec![0xffff]), (0, 0x8000, vec![0xffff]), (0, 0, vec![0])],
    };
    let hooked = aat::kerx4(&hook, &aat::Attach::Places(vec![[30, 40, 0, 0]]), 7);
    let track = Track { sizes: vec![12 << 16, 24 << 16], tracks: vec![(0, vec![-30, -60])] };
    // グジャラートの ka 1・ga 2・つなぎ 3・la 4。U+0A81 はない
    let font = main("\u{a95}\u{a97}\u{acd}\u{ab2}")
        .table(b"kerx", aat::kerx(2, &[(4 | BACKWARD, hooked)]))
        .table(b"trak", aat::trak(Some(&track), None))
        .table(b"STAT", stat());
    let set = font_set(&[font, char_font("Fall", "Regular", 400, "\u{a97}\u{acd}\u{ab2}\u{a81}")]);
    let seen = |text: &str| {
        with(&one(text, |s| s.size = 12.0), &set, |out| {
            let own = |g: &RunGlyph| (g.id.0, g.pos.x_offset, g.flags & glyph_flags::TRACKED != 0, g.tracks);
            let row =
                |r: &ShapedRun| (r.face.0, r.glyphs.of(out.glyphs.as_slice()).iter().map(own).collect::<Vec<_>>());
            out.runs.as_slice().iter().map(row).collect::<Vec<_>>()
        })
    };
    // 全部を同じ書体で描く：ka は、ga（314）とつなぎ（321）を越えて la に付く。ka と ga の 2 回を足したあとの位置
    let ahead = (1, 307 + 314 + 321 + 30, true, 2);
    let rest = [(2, 0, true, 1), (3, 0, false, 2), (4, 0, true, 2)];
    assert_eq!(seen("\u{a95}\u{a97}\u{acd}\u{ab2}"), [(0, [&[ahead], &rest[..]].concat())]);
    // 後ろのまとまりが丸ごと代わりの書体に移っても、ka は同じ所
    let runs = seen("\u{a95}\u{a97}\u{acd}\u{ab2}\u{a81}");
    assert_eq!((runs.len(), &runs[0]), (2, &(0, vec![ahead])));
}

/// 送りを 0 にして左へ戻した字形（位置を決める表のない書体で、`GDEF` の分類が記号の、ふつうの字）は、`trak` の 1 回分も戻し、幅の端数も残さない
/// （`hb-shape` 15.2.0）。
#[test]
fn dropped_widths_take_their_track_and_fraction_along() {
    let track = Track { sizes: vec![12 << 16, 24 << 16], tracks: vec![(0, vec![-30, -60])] };
    // a 1・b 2（記号）・空白 3（記号）
    let spec = Spec { gdef: marked(&[(1, 1), (2, 3), (3, 3)]), ..Spec::default() };
    let font = spec.tables(main("ab ")).table(b"trak", aat::trak(Some(&track), None)).table(b"STAT", stat());
    let set = font_set(&[font]);
    let seen = |text: &str| {
        with(&one(text, |s| s.size = 12.0), &set, |out| {
            let em = out.runs.as_slice()[0].em;
            let row = |g: &RunGlyph| (g.pos.x_advance, g.pos.x_offset, g.flags & glyph_flags::TRACKED != 0, g.tracks);
            (em, out.glyphs.as_slice().iter().map(row).collect::<Vec<_>>())
        })
    };
    assert_eq!(seen("aba"), (1_000, vec![(307, 0, true, 0), (0, -314, false, 0), (307, 0, true, 1)]));
    // U+2004 は 1/3 em
    let (em, glyphs) = seen("a\u{2004}a");
    assert!(em > 1_000);
    assert_eq!((glyphs[1].0, glyphs[1].2, glyphs[1].3), (0, false, 0));
    // 左へ戻した字に付く記号は、戻す前の頭から置く（Chrome 159 の絵。`hb-shape` は、戻した分だけ記号も戻す）。
    // 戻した 1 回分（-1）は、回数の和に入れない
    let spec = Spec { gdef: marked(&[(1, 1), (2, 3), (3, 3)]), ..Spec::default() };
    let list = [[0, 0, 500, 500], [0, 0, 400, 400], [10, 600, 110, 700]].map(Some);
    let font = spec.tables(boxes("ab\u{301}", &list));
    let font = font.table(b"trak", aat::trak(Some(&track), None)).table(b"STAT", stat());
    let set = font_set(&[font]);
    let seen = |text: &str| {
        with(&one(text, |s| s.size = 12.0), &set, |out| {
            out.glyphs.as_slice().iter().map(|g| (g.id.0, g.pos.x_offset, g.tracks)).collect::<Vec<_>>()
        })
    };
    assert_eq!(seen("aab\u{301}a"), [(1, 0, 0), (1, 0, 1), (2, -314, 1), (3, 97, 2), (1, 0, 2)]);
    // 並びの頭で戻しても、回数は 0 より小さくならない
    assert_eq!(seen("ba"), [(2, -314, 0), (1, 0, 0)]);
}

/// 境をまたいだまとまりの「足りない字」は、そのまとまりのものだけを見る。
#[test]
fn a_crossed_border_looks_at_its_own_cluster_only() {
    let glyph = |cluster: u32, missing: bool| RunGlyph {
        id: GlyphId(u16::from(!missing)),
        flags: if missing { glyph_flags::MISSING } else { 0 },
        cluster,
        source: cluster,
        pos: GlyphPos::default(),
        tracks: 0,
    };
    let item = item_of(0, TextRange { from: 0, to: 3 });
    let crossed = |glyphs: &[RunGlyph]| border::crossed(&budget(), glyphs, &item, true).unwrap();
    assert_eq!(crossed(&[glyph(0, true), glyph(1, false), glyph(4, false)]), Some((1, false)));
    assert_eq!(crossed(&[glyph(0, false), glyph(1, false), glyph(1, true), glyph(4, false)]), Some((1, true)));
    assert_eq!(crossed(&[glyph(1, true), glyph(3, true)]), None);
    // 大きい順（右から左）でも同じ：またがない後ろのまとまりと、もっと前のまとまりの足りない字は見ない
    assert_eq!(crossed(&[glyph(4, true), glyph(1, false), glyph(0, true)]), Some((1, false)));
    assert_eq!(crossed(&[glyph(4, false), glyph(1, true), glyph(1, false), glyph(0, false)]), Some((1, true)));
    // 前の境：次のまとまりは、字形の並ぶ順（右から左では大きい順）によらず、番号のいちばん小さいもの
    let item = item_of(0, TextRange { from: 2, to: 9 });
    let crossed = |glyphs: &[RunGlyph]| border::crossed(&budget(), glyphs, &item, false).unwrap();
    assert_eq!(crossed(&[glyph(1, false), glyph(4, false), glyph(6, false)]), Some((4, false)));
    assert_eq!(crossed(&[glyph(6, false), glyph(4, false), glyph(1, true)]), Some((4, true)));
}

/// 1 字ずつ組む区切り（絵文字の書体）は、右から左でも、見える順（終わりの字が左）に並べる。
#[test]
fn single_items_are_in_visual_order() {
    let b = budget();
    let set = font_set(&[main("abc")]);
    let doc = one("abca", |_| {});
    let none = FamilyNames::new(&b);
    let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
    let mut docs = TextDocs {
        selector: &mut FontSelector::new(&b, &set, fallbacks),
        book: &mut StyleBook::new(&b),
        variations: &mut Variations::new(&b),
    };
    let mut shaper = Shaper::new(&b, &set);
    let whole = WholeItem { chars: TextRange { from: 0, to: 4 }, face: FaceNo(0), script: Script::LATN, rtl: false };
    let items = TextItems::whole_text(&b, &doc.input(), &set, whole).unwrap();
    let item = TextItem { single: true, ..*items.items.as_slice().first().unwrap() };
    let mut seen = |rtl| {
        let mut out = ShapedText { runs: MVec::new(&b), glyphs: MVec::new(&b) };
        let run = ItemRun { item: &item, coords: CoordsNo(0), keep: item.chars, rtl };
        shaper.shape_item(&mut docs, &doc.input(), &items, run, &[], &mut out).unwrap();
        out.glyphs.as_slice().iter().map(|g| (g.id.0, g.cluster)).collect::<Vec<_>>()
    };
    assert_eq!(seen(false), [(1, 0), (2, 1), (3, 2), (1, 3)]);
    assert_eq!(seen(true), [(1, 3), (3, 2), (2, 1), (1, 0)]);
}

/// 書体 `face` の、字 `chars` の区切り（続きの途中）。
fn item_of(face: u32, chars: TextRange) -> TextItem {
    TextItem {
        chars,
        clusters: chars,
        face: FaceNo(face),
        style: 0,
        marks: 0,
        script: Script::LATN,
        caps: CapsWay::Own,
        upper: false,
        single: false,
        opens: false,
        joins: false,
        beside: 0,
        substitute: false,
    }
}

/// 間の区切りが消えて続いた 2 つを 1 つに組むのは、描き方が全部同じで、どちらも縮んでも広がってもいないときだけ。
#[test]
fn touching_runs_join_only_when_everything_agrees() {
    // 字 0〜2・（全部移った 2〜3）・3〜5。2 つ目の境は動いて、初めの区切りは 0〜3 に広がっている
    type Change = fn(&mut [TextItem; 3], &mut [TextRange; 3], &mut [CoordsNo; 3]);
    let joined = |change: Change| {
        let at = |from, to| TextRange { from, to };
        let mut items = [item_of(7, at(0, 3)), item_of(8, at(2, 3)), item_of(7, at(3, 5))];
        let mut keeps = [at(0, 3), at(3, 3), at(3, 5)];
        let mut coords = [CoordsNo(4), CoordsNo(5), CoordsNo(4)];
        change(&mut items, &mut keeps, &mut coords);
        border::join_touching(&budget(), &mut items, &mut keeps, &coords).unwrap();
        (keeps[0], keeps[2], items[0].chars) == (at(0, 5), at(5, 5), at(0, 5))
    };
    assert!(joined(|_, _, _| ()));
    let apart: [Change; 10] = [
        |i, _, _| i[2].face = FaceNo(9),
        |i, _, _| i[2].marks = marks::EMBOLDEN,
        |i, _, _| i[2].caps = CapsWay::Synthetic,
        |i, _, _| i[2].upper = true,
        |i, _, _| i[2].opens = true,
        |i, _, _| (i[0].single, i[2].single) = (true, true),
        |_, _, c| c[2] = CoordsNo(6),
        // 初めの区切りが前の端で縮んだ、後ろの区切りが後ろの端で縮んだ、間に字が残った
        |_, k, _| k[0].from = 1,
        |_, k, _| k[2].to = 4,
        |i, k, _| (i[0].chars.to, k[0].to, k[1]) = (2, 2, TextRange { from: 2, to: 3 }),
    ];
    for (k, change) in apart.into_iter().enumerate() {
        assert!(!joined(change), "{k}");
    }
}

/// 半角空白の字形に替わった全角空白（`proportional-width` など）は、主な書体でなければ 1 em のまま（Chrome 159 で、`Helvetica, "Hiragino Sans"` の
/// ような並びの乱数の文 1,200 個を照らした）。
#[test]
fn narrowed_wide_spaces_of_later_families_stay_one_em() {
    let font = |family: &str, chars: &str, to: u16| {
        let kern = pairs(&[(1, to, -40), (to, 1, -40)]);
        let spec = Spec {
            gsub: layout(&[(b"pwid", 0)], vec![singles(&[(3, to)])]),
            gpos: layout(&[(b"kern", 0)], vec![kern]),
            ..Spec::default()
        };
        spec.tables(char_font(family, "Regular", 400, chars))
    };
    let wide = "漢 \u{3000}\u{e000}";
    let shown = |families: &[&str], to: u16, on: u32| {
        let mut doc = Doc::default();
        doc.features = vec![FeatureValue { tag: Tag(*b"pwid"), value: on }];
        let s = doc.style(families, "", |s| s.features = TextRange { from: 0, to: 1 });
        doc.text(s, "漢\u{3000}漢");
        show(&doc, &font_set(&[font("Main", "ab", to), font("Next", wide, to), font("Fall", wide, to)]))
    };
    // 主な書体（当たらない名前は数えない）は、詰まった送り（314 − 40）
    assert_eq!(shown(&["Next", "Main"], 2, 1), "1:1+267 2+274 1+307");
    assert_eq!(shown(&["Nope", "Next"], 2, 1), "1:1+267 2+274 1+307");
    // `font-family` の 2 つ目からと、代わりの書体
    assert_eq!(shown(&["Main", "Next"], 2, 1), "1:1+267 2+1000 1+307");
    assert_eq!(shown(&["Main"], 2, 1), "2:1+267 2+1000 1+307");
    // 半角空白の字形でなければ、書体の送り
    assert_eq!(shown(&["Main", "Next"], 4, 1), "1:1+267 4+288 1+307");
    assert_eq!(shown(&["Main", "Next"], 2, 0), "1:1+307 3+321 1+307");
}

/// `morx` の書体では、同じ種類の設定は先に求めたものが勝つ：値・設定（名前の順）・`font-variant-position` の順（Chrome 159 で、Hoefler Text・
/// Apple Chancery・Skia・Zapfino などに同じ組を当てて読んだ。`hb-shape` 15.2.0 は後のものが勝つ）。
#[test]
fn earlier_requests_win_in_apple_fonts() {
    use crate::text::input::variants as v;
    // 字形 1〜6 は、`liga`（既定で入る）・`dlig`・`tnum`・`pnum`・`sups`・`ordn` が効いていれば 7〜12 になる
    let one_of = |kind, setting, bit: u32, all: u32| (kind, setting, bit, !all);
    let features = vec![
        (1, 2, 1, !0),
        (1, 3, 0, !1),
        (1, 4, 2, !0),
        (1, 5, 0, !2),
        one_of(6, 0, 4, 12),
        one_of(6, 1, 8, 12),
        one_of(10, 0, 0, 48),
        one_of(10, 1, 16, 48),
        one_of(10, 3, 32, 48),
    ];
    let turn = |g: u16| (aat::BOTH | 4, 1 << (g - 1), aat::lookup(6, &[(g, u32::from(g) + 6)], 2, 16));
    let morx = aat::morx(&[Chain { default: 1, features, subtables: (1..7).map(turn).collect() }]);
    let feat = aat::feat(&[(1, 0, vec![2, 3, 4, 5]), (6, 0x8000, vec![0, 1]), (10, 0x8000, vec![0, 1, 3])]);
    let font = main("abcdef\u{e000}\u{e001}\u{e002}\u{e003}\u{e004}\u{e005}");
    let set = font_set(&[font.table(b"morx", morx).table(b"feat", feat)]);
    let on = |bits: u32, spacing: f64, settings: &[(&[u8; 4], u32)]| {
        let mut doc = Doc::default();
        doc.features = settings.iter().map(|f| FeatureValue { tag: Tag(*f.0), value: f.1 }).collect();
        let all = TextRange { from: 0, to: settings.len() as u32 };
        let s = doc.style(&["Main"], "", |s| (s.features, s.variants, s.letter_spacing) = (all, bits, spacing));
        doc.text(s, "abcdef");
        with(&doc, &set, |out| {
            let names = ["liga", "dlig", "tnum", "pnum", "sups", "ordn"];
            let shown = out.glyphs.as_slice().iter().zip(names).filter(|(g, _)| g.id.0 > 6);
            shown.map(|(_, name)| name).collect::<Vec<_>>().join(" ")
        })
    };
    type Row = (u32, f64, &'static [(&'static [u8; 4], u32)], &'static str);
    let rows: &[Row] = &[
        (0, 0.0, &[], "liga"),
        (0, 0.0, &[(b"liga", 0), (b"liga", 1)], "liga"),
        (0, 0.0, &[(b"liga", 1), (b"liga", 0)], ""),
        // 字の間・値が切った合字は、設定で戻らない（OpenType の書体では戻る）
        (0, 2.0, &[(b"liga", 1)], ""),
        (v::NO_COMMON_LIGATURES, 0.0, &[(b"liga", 1)], ""),
        (v::COMMON_LIGATURES, 0.0, &[(b"liga", 0)], ""),
        // もとから当てない合字を「切る」とは求めない
        (0, 2.0, &[(b"dlig", 1)], "dlig"),
        (v::NO_DISCRETIONARY_LIGATURES, 0.0, &[(b"dlig", 1)], "liga dlig"),
        (v::DISCRETIONARY_LIGATURES, 0.0, &[(b"dlig", 0)], "liga dlig"),
        (v::DISCRETIONARY_LIGATURES, 2.0, &[], ""),
        // 1 つしか選べない種類。設定どうしは、名前の順で先のもの
        (v::TABULAR_NUMS, 0.0, &[(b"pnum", 1)], "liga tnum"),
        (0, 0.0, &[(b"tnum", 1), (b"pnum", 1)], "liga pnum"),
        (0, 0.0, &[(b"tnum", 1), (b"pnum", 0)], "liga"),
        (v::SUPER, 0.0, &[], "liga sups"),
        (v::SUPER, 0.0, &[(b"sups", 0)], "liga"),
        (v::SUPER | v::ORDINAL, 0.0, &[], "liga ordn"),
    ];
    for (k, (bits, spacing, settings, want)) in rows.iter().enumerate() {
        assert_eq!(on(*bits, *spacing, settings), *want, "{k}");
    }
}

/// 両側に数字のある U+2044 だけが分数で、続く分数は間の数字をどちらも使う。初声と中声の続きだけが字母の形になる（`hb-shape` 15.2.0）。
#[test]
fn fractions_and_jamo_take_whole_groups() {
    // 1・U+2044・a と、`numr`・`dnom` の数字
    let turn = |features: &[(&[u8; 4], u16)], chars: &str, lookups: Vec<Lookup>, text: &str| {
        let spec = Spec { gsub: layout(features, lookups), ..Spec::default() };
        let set = font_set(&[spec.tables(main(chars))]);
        with(&one(text, |_| {}), &set, |out| {
            out.glyphs.as_slice().iter().map(|g| g.id.0.to_string()).collect::<String>()
        })
    };
    let parts = |text| {
        let lookups = vec![singles(&[(2, 6)]), singles(&[(1, 4)]), singles(&[(1, 5)])];
        turn(&[(b"dnom", 2), (b"frac", 0), (b"numr", 1)], "1\u{2044}a\u{e000}\u{e001}\u{e002}", lookups, text)
    };
    for (text, want) in [
        ("\u{2044}", "2"),
        ("1\u{2044}", "12"),
        ("\u{2044}1", "21"),
        ("1\u{2044}a", "123"),
        ("11\u{2044}1", "4465"),
        ("a1\u{2044}11", "34655"),
        ("1\u{2044}1\u{2044}1", "46465"),
        ("1\u{2044}1\u{2044}\u{2044}1", "465221"),
    ] {
        assert_eq!(parts(text), want, "{text}");
    }
    // 初声 1・中声 2・終声 3 が、形を変えると 4・5・6
    let jamo = |text| {
        let lookups = vec![singles(&[(1, 4)]), singles(&[(2, 5)]), singles(&[(3, 6)])];
        let on: [(&[u8; 4], u16); 3] = [(b"ljmo", 0), (b"tjmo", 2), (b"vjmo", 1)];
        turn(&on, "\u{1100}\u{1161}\u{11a8}\u{e000}\u{e001}\u{e002}", lookups, text)
    };
    for (text, want) in [
        ("\u{1100}", "1"),
        ("\u{1161}\u{11a8}", "23"),
        ("\u{1100}\u{1161}", "45"),
        ("\u{1100}\u{1161}\u{11a8}", "456"),
        ("\u{1100}\u{1100}\u{1161}\u{1161}\u{11a8}", "14523"),
        ("\u{1100}\u{11a8}", "13"),
    ] {
        assert_eq!(jamo(text), want, "{text}");
    }
    // `calt` は字母に当てない（音節の字と、ほかの字には当てる）。値の 1 の桁だけなので、2 なら当たる
    let calt = |value: Option<u32>| {
        let change = singles(&[(1, 5), (2, 6), (3, 7), (4, 8)]);
        let spec = Spec { gsub: layout(&[(b"calt", 0)], vec![change]), ..Spec::default() };
        let font = spec.tables(main("\u{1100}\u{1161}가a\u{e000}\u{e001}\u{e002}\u{e003}"));
        let mut doc = one("\u{1100}\u{1100}\u{1161}\u{1161}a", |s| {
            s.features = TextRange { from: 0, to: value.is_some().into() };
        });
        doc.features = value.map(|value| FeatureValue { tag: Tag(*b"calt"), value }).into_iter().collect();
        with(&doc, &font_set(&[font]), |out| {
            out.glyphs.as_slice().iter().map(|g| g.id.0.to_string()).collect::<String>()
        })
    };
    assert_eq!([None, Some(0), Some(1), Some(2)].map(calt), ["1728", "1324", "1728", "5768"]);
}

/// 分数と字母の範囲の値：全体の値が 0 なら当てず、ほかの値なら 1 との和。自動の分数は、`frac` か、`numr` と `dnom` の両方がある書体だけ
/// （`hb-shape` 15.2.0。3 つの値 4 通りずつの組から）。
#[test]
fn fractions_follow_the_settings_and_the_font() {
    // 字形：1 が 1・2 が 2・U+2044 が 3・a が 4。`numr` は 1 から 5・6・7、`dnom` は 2 から 8・9・10、`frac` は U+2044 から 11・12・13
    let shaped = |on: &[&str], settings: &[(&[u8; 4], u32)]| {
        let from = |tag: &str| match tag {
            "numr" => (1, 5),
            "dnom" => (2, 8),
            _ => (3, 11),
        };
        let lookups = on.iter().map(|t| from(t)).map(|(g, to)| {
            Lookup::new(3, vec![Sub::Lists(vec![(g, vec![to, to + 1, to + 2]), (4, vec![to, to + 1, to + 2])])])
        });
        let lookups = lookups.collect::<Vec<_>>();
        let tags: Vec<[u8; 4]> = on.iter().map(|t| t.as_bytes().try_into().unwrap()).collect();
        let features: Vec<_> = tags.iter().zip(0u16..).collect();
        let more: String = ('\u{e000}'..='\u{e008}').collect();
        let spec = Spec { gsub: layout(&features, lookups), ..Spec::default() };
        let set = font_set(&[spec.tables(main(&format!("12\u{2044}a{more}")))]);
        let mut doc = one("a1\u{2044}2a", |_| {});
        doc.features = settings.iter().map(|&(tag, value)| FeatureValue { tag: Tag(*tag), value }).collect();
        doc.styles[0].features = TextRange { from: 0, to: settings.len() as u32 };
        with(&doc, &set, |out| out.glyphs.as_slice().iter().map(|g| g.id.0).collect::<Vec<_>>())
    };
    let all: &[&str] = &["dnom", "frac", "numr"];
    for (on, settings, want) in [
        (all, &[] as &[(&[u8; 4], u32)], [4, 5, 11, 8, 4]),
        (all, &[(b"frac", 0)], [4, 5, 3, 8, 4]),
        (all, &[(b"numr", 0)], [4, 1, 11, 8, 4]),
        (all, &[(b"dnom", 0)], [4, 5, 11, 2, 4]),
        (all, &[(b"frac", 0), (b"numr", 0)], [4, 1, 3, 2, 4]),
        (all, &[(b"frac", 0), (b"dnom", 0)], [4, 1, 3, 2, 4]),
        (all, &[(b"numr", 2)], [6, 7, 11, 8, 6]),
        (all, &[(b"numr", 256)], [4, 5, 11, 8, 4]),
        (all, &[(b"frac", 0), (b"numr", 2)], [6, 7, 3, 8, 6]),
        (all, &[(b"frac", 2)], [12, 5, 13, 8, 12]),
        (&["dnom", "numr"], &[], [4, 5, 3, 8, 4]),
        (&["dnom", "numr"], &[(b"frac", 0)], [4, 5, 3, 8, 4]),
        (&["dnom", "numr"], &[(b"dnom", 0)], [4, 1, 3, 2, 4]),
        (&["dnom", "numr"], &[(b"numr", 2), (b"dnom", 0)], [6, 6, 3, 2, 6]),
        (&["numr"], &[], [4, 1, 3, 2, 4]),
        (&["dnom"], &[], [4, 1, 3, 2, 4]),
        (&["frac", "numr"], &[], [4, 5, 11, 2, 4]),
        (&["frac", "numr"], &[(b"frac", 0)], [4, 1, 3, 2, 4]),
    ] {
        assert_eq!(shaped(on, settings), want, "{on:?} {settings:?}");
    }
    // 字母も同じ
    let jamo = |value: Option<u32>| {
        let lookups = vec![Lookup::new(3, vec![Sub::Lists(vec![(1, vec![3, 4, 5]), (2, vec![3, 4, 5])])])];
        let spec = Spec { gsub: layout(&[(b"ljmo", 0)], lookups), ..Spec::default() };
        let set = font_set(&[spec.tables(main("\u{1100}\u{1161}\u{e000}\u{e001}\u{e002}"))]);
        let mut doc = one("\u{1100}\u{1161}", |_| {});
        doc.features = value.iter().map(|&value| FeatureValue { tag: Tag(*b"ljmo"), value }).collect();
        doc.styles[0].features = TextRange { from: 0, to: doc.features.len() as u32 };
        with(&doc, &set, |out| out.glyphs.as_slice().iter().map(|g| g.id.0).collect::<Vec<_>>())
    };
    let seen = [None, Some(0), Some(1), Some(2), Some(256)].map(jamo);
    assert_eq!(seen, [[3, 2], [1, 2], [3, 3], [5, 4], [3, 2]]);
}

/// 書体の寸法（1 em に対する比）：同じ形の書体を Chrome 159 に組ませて、倍率の逆数を測ったもの。
#[test]
fn size_adjust_measures_match_chrome() {
    use AdjustMetric::{CapHeight, ChWidth, ExHeight, IcHeight, IcWidth};
    const UP: [i16; 4] = [0, 0, 500, 400];
    let font = |chars: &str, tops: &[i16], x_height: i16, cap_height: i16| {
        let list: Vec<_> = tops.iter().map(|&t| (t != 0).then_some([0, t.min(0) - 50, 500, t])).collect();
        boxes(chars, &list).table(b"OS/2", os2(&Os2 { x_height, cap_height, ..Os2::default() }))
    };
    let scale = |font: &FontBuilder, metric: AdjustMetric, value: f64| {
        let doc = one("a", |s| (s.adjust_metric, s.adjust) = (metric, value));
        with(&doc, &font_set(core::slice::from_ref(font)), |out| out.runs.as_slice()[0].scale)
    };
    let all = font("axHO0水", &[UP[3], 400, 650, 661, 600, 800], 500, 700);
    // `x` の上の端（表の 500 でなく）、表の 700、`0` と `水` の送り、いつも 1
    for (metric, aspect) in [(ExHeight, 0.4), (CapHeight, 0.7), (ChWidth, 0.335), (IcWidth, 0.342), (IcHeight, 1.0)] {
        assert_eq!(scale(&all, metric, 1.0), 1.0 / aspect, "{metric:?}");
        assert_eq!(scale(&all, metric, 0.5), 0.5 / aspect, "{metric:?}");
        assert_eq!(scale(&all, metric, 0.0), 0.0, "{metric:?}");
    }
    assert_eq!(scale(&all, AdjustMetric::None, 3.0), 1.0);
    let rows = [
        // 表に大文字の高さがなければ、`H` と `O` の平均（切り捨て。片方だけなら、もう片方は 0）
        (font("aHO", &[400, 650, 661], 0, 0), CapHeight, 0.655),
        (font("aH", &[400, 650], 0, 0), CapHeight, 0.325),
        (font("aO", &[400, 661], 0, 0), CapHeight, 0.33),
        (font("aH", &[400, -50], 0, 0), CapHeight, 1.0),
        // どちらもなければ、上の高さから
        (font("a", &[400], 0, 0), CapHeight, 0.711),
        (font("a", &[400], 500, 0), ExHeight, 0.5),
        (font("a", &[400], 0, 0), ExHeight, 0.533),
        // 描くもののない `x`、上の端が負の `x`
        (font("ax", &[400, 0], 500, 0), ExHeight, 1.0),
        (font("ax", &[400, -100], 500, 0), ExHeight, 1.0),
        (font("a", &[400], 0, 0), ChWidth, 0.5),
        (font("a", &[400], 0, 0), IcWidth, 1.0),
    ];
    for (k, (font, metric, aspect)) in rows.iter().enumerate() {
        assert_eq!(scale(font, *metric, 1.0), 1.0 / aspect, "{k}");
    }
    assert_eq!(scale(&all, ExHeight, 1e30), 65_536.0);
    // 合成の太字は `x` の上の端に効き（400 ＋ 1/64 em）、`H`・`O` には効かない
    let synth = |font: &FontBuilder, metric: AdjustMetric| {
        let doc = one("a", |s| (s.adjust_metric, s.adjust, s.weight) = (metric, 1.0, 700.0));
        with(&doc, &font_set(core::slice::from_ref(font)), |out| out.runs.as_slice()[0].scale)
    };
    assert_eq!(synth(&all, ExHeight), 1.0 / 0.415_625);
    assert_eq!(synth(&font("aHO", &[400, 650, 661], 0, 0), CapHeight), 1.0 / 0.655);
}

/// 表に高さのない書体の、`x`・`o`・`H`・`O` のうち、ない字は「ない字」の字形で測る（Chrome 159 で、持ち方 16 通りと「ない字」の 3 通りを測った）。
#[test]
fn heights_of_missing_letters_come_from_the_missing_glyph() {
    use AdjustMetric::{CapHeight, ExHeight};
    let scale = |none: i16, letters: &[(char, i16)], (x_height, cap_height): (i16, i16), metric: AdjustMetric| {
        let square = |t: i16| if t == 0 { boxed(None) } else { boxed(Some([0, 0, 500, t])) };
        let chars: String = letters.iter().map(|l| l.0).chain(['a']).collect();
        let tops = letters.iter().map(|l| l.1).chain([600, 0, 0, 0]);
        let glyphs: Vec<_> = core::iter::once(none).chain(tops).map(square).collect();
        let font = main(&chars).with_glyf(&glyphs, false);
        let font = font.table(b"OS/2", os2(&Os2 { x_height, cap_height, ..Os2::default() }));
        let doc = one("a", |s| (s.adjust_metric, s.adjust) = (metric, 1.0));
        with(&doc, &font_set(&[font]), |out| out.runs.as_slice()[0].scale)
    };
    type Row<'a> = (i16, &'a [(char, i16)], (i16, i16), AdjustMetric, f64);
    let rows: [Row<'_>; 15] = [
        (400, &[('H', 700)], (0, 0), CapHeight, 0.55),
        (400, &[('O', 900)], (0, 0), CapHeight, 0.65),
        (400, &[('x', 500)], (0, 0), CapHeight, 0.4),
        (400, &[('o', 555)], (0, 0), CapHeight, 0.4),
        (400, &[('H', 700)], (0, 0), ExHeight, 0.4),
        (400, &[('o', 555)], (0, 0), ExHeight, 0.477),
        (0, &[('o', 555)], (0, 0), ExHeight, 0.277),
        // どの字もなければ見ない。ほかの字は引き金にならない
        (400, &[('E', 700)], (0, 0), CapHeight, 0.711),
        (400, &[('E', 700)], (0, 0), ExHeight, 0.533),
        // 平均が 0 なら、上の高さから
        (400, &[('H', 0), ('O', 0)], (0, 0), CapHeight, 0.711),
        (400, &[('H', 0)], (0, 0), CapHeight, 0.2),
        // 表の値が先。負の値は 1 em（macOS の Corsiva Hebrew・Raanana など）
        (400, &[('H', 700)], (300, 650), CapHeight, 0.65),
        (400, &[('H', 700)], (300, 650), ExHeight, 0.3),
        (400, &[('H', 700)], (-300, -650), CapHeight, 1.0),
        (400, &[('H', 700)], (-300, -650), ExHeight, 1.0),
    ];
    for (k, (none, letters, table, metric, aspect)) in rows.into_iter().enumerate() {
        assert_eq!(scale(none, letters, table, metric), 1.0 / aspect, "{k}");
    }
    // 高さの欄があるのは版 2 から：版 1 の表では、後ろに続くバイトを負の高さとみない
    let square = |t: i16| boxed(Some([0, 0, 500, t]));
    let font = main("xa").with_glyf(&[square(400), square(500), square(600)], false);
    for (version, aspect) in [(1, 0.4), (2, 1.0)] {
        let mut table = os2(&Os2 { version: 2, x_height: -300, cap_height: -650, ..Os2::default() });
        table[1] = version;
        let doc = one("a", |s| (s.adjust_metric, s.adjust) = (AdjustMetric::CapHeight, 1.0));
        let seen = with(&doc, &font_set(&[font.clone().table(b"OS/2", table)]), |out| out.runs.as_slice()[0].scale);
        assert_eq!(seen, 1.0 / aspect, "版 {version}");
    }
}

/// どの書体の寸法で決まるか（Chrome 159）：`font-family` の 2 つ目からの書体は主な書体の寸法、代わりの書体は自分の寸法。縮めた大文字は見ない。
#[test]
fn size_adjust_of_later_families_follows_the_main_font() {
    let font = |family: &str, chars: &str, top: i16| {
        let glyphs: Vec<_> = chars.chars().map(|_| boxed(Some([0, 0, 500, top]))).collect();
        let none = [const { Vec::new() }; 3];
        let all: Vec<_> = none.iter().take(1).chain(&glyphs).chain(&none).cloned().collect();
        char_font(family, "Regular", 400, chars).with_glyf(&all, false)
    };
    let set = font_set(&[font("Main", "axA", 400), font("Next", "bx", 800), font("Fall", "cx", 200)]);
    let scales = |families: &[&str], set_style: fn(&mut TextStyle)| {
        let mut doc = Doc::default();
        let s = doc.style(families, "", set_style);
        doc.text(s, "abcA");
        with(&doc, &set, |out| out.runs.as_slice().iter().map(|r| (r.face.0, r.scale)).collect::<Vec<_>>())
    };
    let one = |s: &mut TextStyle| (s.adjust_metric, s.adjust) = (AdjustMetric::ExHeight, 1.0);
    let from = |s: &mut TextStyle| (s.adjust_metric, s.adjust_from_font) = (AdjustMetric::ExHeight, true);
    assert_eq!(scales(&["Main", "Next"], one), [(0, 2.5), (1, 2.5), (2, 5.0), (0, 2.5)]);
    assert_eq!(scales(&["Next", "Main"], one), [(0, 1.25), (1, 1.25), (2, 5.0), (0, 1.25)]);
    assert_eq!(scales(&["Main", "Next"], from), [(0, 1.0), (1, 1.0), (2, 2.0), (0, 1.0)]);
    // 当たる名前がなければ、代わりの書体が主な書体
    assert_eq!(scales(&["Nope"], one)[2], (2, 5.0));
    let small =
        |s: &mut TextStyle| (s.adjust_metric, s.adjust, s.caps) = (AdjustMetric::ExHeight, 1.0, CapsVariant::SmallCaps);
    let small = scales(&["Main", "Next"], small);
    assert_eq!((small.first(), small.last()), (Some(&(0, 0.7)), Some(&(0, 2.5))));
}

/// 主な書体の口：字を描かない書体でも、番号・座標・倍率・寸法を答える（外接矩形の高さと、`from-font` の受け継ぎに使う）。
#[test]
fn the_main_font_answers_without_a_run() {
    use sumie_testkit::font_gen::{VarData, fvar, hvar, var_store};
    let store = var_store(
        1,
        &[vec![[0, 1 << 14, 1 << 14]]],
        &[VarData { regions: vec![0], words: 1, long: false, rows: vec![vec![0]; 8] }],
    );
    let varying = |font: FontBuilder| {
        font.table(b"fvar", fvar(&[(*b"wght", [400 << 16, 400 << 16, 900 << 16])], &[])).table(b"HVAR", hvar(&store))
    };
    let next = char_font("Next", "Regular", 400, "bx").with_glyf(
        &[vec![], boxed(Some([0, 0, 500, 700])), boxed(Some([0, 0, 500, 800])), vec![], vec![], vec![]],
        false,
    );
    let set = font_set(&[varying(boxes("ax", &[Some([0, 0, 500, 700]), Some([0, 0, 500, 400])])), next]);
    let main = |families: &[&str], set_style: &dyn Fn(&mut TextStyle)| {
        let mut doc = Doc::default();
        let s = doc.style(families, "", |s| set_style(s));
        doc.text(s, "b");
        let b = budget();
        let none = FamilyNames::new(&b);
        let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
        let mut docs = TextDocs {
            selector: &mut FontSelector::new(&b, &set, fallbacks),
            book: &mut StyleBook::new(&b),
            variations: &mut Variations::new(&b),
        };
        let input = doc.input();
        let m = Shaper::new(&b, &set).main_font(&mut docs, &input, input.style(s).unwrap()).unwrap();
        (m.face.0, m.coords.0, m.scale, m.aspect)
    };
    let adjust = |value: f64| move |s: &mut TextStyle| (s.adjust_metric, s.adjust) = (AdjustMetric::ExHeight, value);
    let from = |s: &mut TextStyle| (s.adjust_metric, s.adjust_from_font) = (AdjustMetric::ExHeight, true);
    // 文の「b」は 2 つ目の書体が描くが、主な書体は並びの初めのまま
    assert_eq!(main(&["Main", "Next"], &|_| ()), (0, 0, 1.0, 1.0));
    assert_eq!(main(&["Main", "Next"], &adjust(1.0)), (0, 0, 2.5, 0.4));
    assert_eq!(main(&["Next", "Main"], &adjust(1.0)), (1, 0, 1.25, 0.8));
    assert_eq!(main(&["Main"], &adjust(0.0)), (0, 0, 0.0, 0.4));
    assert_eq!(main(&["Main"], &adjust(1e30)), (0, 0, 65_536.0, 0.4));
    // `from-font` は、倍率は 1 で、寸法だけを答える
    assert_eq!(main(&["Main", "Next"], &from), (0, 0, 1.0, 0.4));
    // 可変の書体は、太さの座標で答える
    assert_eq!(main(&["Main"], &|s| s.weight = 900.0), (0, 1, 1.0, 1.0));
}

/// 書体の境をまたぐ合字（Chrome 159 の Gill Sans・Optima など）：足りない字と 1 つのまとまりになった字は、足りない字の書体で描く。
#[test]
fn ligatures_across_a_font_border_go_to_the_other_font() {
    // f 1・i 2・a 3・合字 4
    let joined = |ligatures| {
        let spec = Spec { gsub: layout(&[(b"liga", 0)], vec![Lookup::new(4, vec![ligatures])]), ..Spec::default() };
        spec.tables(main("fia"))
    };
    let usual = || joined(Sub::Ligatures(vec![(1, vec![(4, vec![2])])]));
    let fall = |chars: &str| char_font("Fall", "Regular", 400, chars);
    let show = |first: FontBuilder, fall: FontBuilder, text: &str| show(&one(text, |_| {}), &font_set(&[first, fall]));
    // 記号は合字に入る字に付く：`fi` ＋ U+0323 の全部が、代わりの書体になる
    assert_eq!(show(usual(), fall("\u{323}fi"), "afi\u{323}"), "0:3+321|1:2+314 3+321 1+0@-161,-62");
    // 合字がなければ、足りない字のまとまりだけ
    assert_eq!(show(usual(), fall("\u{323}fi"), "aai\u{323}"), "0:3+321 3+321|1:3+321 1+0@-161,-62");
    // 代わりの書体が `f` を持たなければ、境を動かさない
    assert_eq!(show(usual(), fall("\u{323}i"), "afi\u{323}"), "0:3+321 1+307|1:2+314 1+0@-157,-62");
    // 前の境：記号を飛ばす合字で、`a` ＋ U+0323 と 1 つになった `i`
    let skip = Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(3, vec![(4, vec![2])])])]) };
    let spec = Spec { gsub: layout(&[(b"liga", 0)], vec![skip]), ..Spec::default() };
    let front = spec.tables(main("fia"));
    assert_eq!(show(front, fall("\u{323}fia"), "a\u{323}if"), "1:4+328 1+0@-164,-62 3+321|0:1+307");
}

/// 間の区切りの字が全部移って、同じ書体の区切りが続いたら、ひと続きに組む：間のカーニングも合字も効く（Chrome 159。Hoefler Text・Zapfino などの
/// 99 件）。
#[test]
fn runs_that_touch_after_a_border_moved_are_shaped_together() {
    // f 1・i 2・a 3・合字 4
    let joined = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(4, vec![2])])])]);
    let spec = Spec { gsub: layout(&[(b"liga", 0)], vec![joined]), ..Spec::default() };
    let first = || spec.tables(main("fia"));
    // U+0331 1・f 2・i 3
    let across = Lookup { flag: 8, ..pairs(&[(2, 2, -50)]) };
    let kerned = Spec { gdef: marked(&[(1, 3)]), gpos: layout(&[(b"kern", 0)], vec![across]), ..Spec::default() };
    let set = font_set(&[first(), kerned.tables(char_font("Fall", "Regular", 400, "\u{331}fia"))]);
    let runs = |doc: &Doc| {
        with(doc, &set, |out| {
            let row = |r: &ShapedRun| {
                let widths = r.glyphs.of(out.glyphs.as_slice()).iter().map(|g| (g.id.0, g.pos.x_advance));
                (r.face.0, (r.chars.from, r.chars.to), widths.collect::<Vec<_>>())
            };
            out.runs.as_slice().iter().map(row).collect::<Vec<_>>()
        })
    };
    let plain = |text: &str| runs(&one(text, |_| {}));
    let all = vec![(2, 264), (1, 0), (2, 314), (3, 321), (1, 0)];
    assert_eq!(plain("f\u{331}fi\u{331}"), [(1, (0, 5), all)]);
    // つないだ区切りは、どちらかにあれば、分けた字を合わせる
    let set_of = |next| font_set(&[first(), char_font("Fall", "Regular", 400, next)]);
    let composed = one("xfi\u{301}", |_| {});
    assert_eq!(show(&composed, &set_of("xfi\u{301}\u{ed}")), "1:1+307 2+314 5+335");
    // 後ろの続きは、つないだ後ろの側の区切りのもの：3 つ目の書体の記号が続く所で、間のカーニングが切れない
    let marks = |g| marked(&[(1, g)]);
    let across = Lookup { flag: 8, ..pairs(&[(3, 4, -50)]) };
    let next = Spec { gdef: marks(3), gpos: layout(&[(b"kern", 0)], vec![across]), ..Spec::default() };
    let next = next.tables(char_font("Next", "Regular", 400, "\u{331}fia"));
    let three = font_set(&[first(), next, char_font("Fall", "Regular", 400, "\u{331}fia\u{323}")]);
    let mut doc = Doc::default();
    let s = doc.style(&["Main", "Next"], "", |_| {});
    doc.text(s, "f\u{331}fi\u{331}a\u{323}");
    assert_eq!(self::show(&doc, &three), "1:2+314 1+0 2+314 3+271 1+0|2:4+328 5+0@-164,-62");
    // 間に残る字があれば、つながない
    let faces = |text: &str| plain(text).iter().map(|r| (r.0, r.1)).collect::<Vec<_>>();
    assert_eq!(faces("f\u{331}afi\u{331}"), [(1, (0, 2)), (0, (2, 3)), (1, (3, 6))]);
    // 値の組が違う境は、越えない
    let mut doc = Doc::default();
    for (size, text) in [(16.0, "f\u{331}"), (20.0, "fi\u{331}")] {
        let s = doc.style(&["Main"], "", |s| s.size = size);
        doc.text(s, text);
    }
    assert_eq!(runs(&doc).iter().map(|r| r.1).collect::<Vec<_>>(), [(0, 2), (2, 5)]);
    // 縮める字と縮めない字の境も、越えない
    let mut doc = Doc::default();
    let s = doc.style(&["Caps"], "", |s| s.caps = CapsVariant::SmallCaps);
    doc.text(s, "F\u{331}fi\u{331}");
    let upper = |family: &str, chars: &str| spec.tables(char_font(family, "Regular", 400, chars));
    let set = font_set(&[upper("Caps", "FI"), char_font("Fall", "Regular", 400, "FI\u{331}")]);
    let seen =
        with(&doc, &set, |out| out.runs.as_slice().iter().map(|r| (r.face.0, r.chars.to, r.scale)).collect::<Vec<_>>());
    assert_eq!(seen, [(1, 2, 1.0), (1, 5, 0.7)]);
}

/// 前の書体の字は、後ろの書体で描く字を「ない字」（字形 0）として組んだものになる（Chrome 159。Apple Chancery は `"日本"` の引用符を、「ない字」の
/// 後ろでは閉じる方に替え、Waseem は `.` の後ろの「ない字」を詰める）。
#[test]
fn missing_neighbours_take_part_in_the_earlier_font() {
    // 引用符 1・`a` 2・閉じる方 3
    let only = |g| vec![Cover::of(&[g])];
    let close = Sub::Covers([only(0), only(1), vec![]], vec![(0, 1)]);
    let spec = Spec {
        gsub: layout(&[(b"calt", 0)], vec![Lookup::new(6, vec![close]), singles(&[(1, 3)])]),
        gpos: layout(&[(b"kern", 0)], vec![pairs(&[(2, 0, -50), (0, 2, -30)])]),
        ..Spec::default()
    };
    let set = font_set(&[spec.tables(main("\"a")), char_font("Fall", "Regular", 400, "日本đ")]);
    let look = |text| show(&one(text, |_| {}), &set);
    assert_eq!(look("\"日本\""), "0:1+307|1:1+307 2+314|0:3+321");
    assert_eq!(look("ađa"), "0:2+264|1:3+321|0:2+314");
}

/// 境を越えて移すのは 32 字まで（書体が 1 つずつ違う区切りが続いても、手間が字の数に比例する）。
#[test]
fn long_groups_stay_on_their_side_of_the_border() {
    // f 1・i 2・U+0307 3・合字 4（記号を飛ばす）
    let skip = Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(4, vec![2])])])]) };
    let spec = Spec { gsub: layout(&[(b"liga", 0)], vec![skip]), ..Spec::default() };
    let set = font_set(&[spec.tables(main("fi\u{307}")), char_font("Fall", "Regular", 400, "fi\u{307}\u{323}")]);
    let runs = |marks: usize| {
        let doc = one(&format!("f{}i\u{323}", "\u{307}".repeat(marks)), |_| {});
        with(&doc, &set, |out| out.runs.as_slice().iter().map(|r| (r.face.0, r.chars.to)).collect::<Vec<_>>())
    };
    assert_eq!(runs(31), [(1, 34)]);
    assert_eq!(runs(32), [(0, 33), (1, 35)]);
}

/// 絵の表（`sbix`）を持つ書体は、合字を使わず 1 字ずつ組む：国旗は国の 2 文字（間に U+FE0F・U+200D があっても、国旗にならない組でも同じ）、
/// キーキャップはほかの書体の数字と囲み。
#[test]
fn picture_fonts_shape_one_char_at_a_time() {
    // J・P・Q・U+FE0F・U+200D・`1`・U+20E3 が 1〜7、J と P の合字が 8、数字と囲みの合字が 9
    let chars = "\u{1f1ef}\u{1f1f5}\u{1f1f6}\u{fe0f}\u{200d}1\u{20e3}";
    let flags =
        vec![(1, vec![(8, vec![2]), (8, vec![4, 2]), (8, vec![5, 2])]), (6, vec![(9, vec![7]), (9, vec![4, 7])])];
    let ligatures = Lookup::new(4, vec![Sub::Ligatures(flags)]);
    let spec = Spec { gsub: layout(&[(b"ccmp", 0)], vec![ligatures]), ..Spec::default() };
    let emoji = |pictures: &[Vec<u16>]| {
        spec.tables(char_font("Fall", "Regular", 400, chars)).table(b"sbix", sbix(11, pictures))
    };
    let set = |pictures| font_set(&[main("1\u{20e3}"), emoji(pictures)]);
    let seen = |pictures, text: &str| show(&one(text, |_| {}), &set(pictures));
    let pictures: &[Vec<u16>] = &[vec![8, 9]];
    for (text, want) in [
        ("\u{1f1ef}\u{1f1f5}", "1:1+307 2+314"),
        ("\u{1f1ef}\u{fe0f}\u{1f1f5}", "1:1+307 4+0_ 2+314"),
        ("\u{1f1ef}\u{200d}\u{1f1f5}", "1:1+307 5+0_ 2+314"),
        ("\u{1f1ef}\u{1f1f6}", "1:1+307 3+321"),
        ("1\u{20e3}", "0:1+307 2+314"),
        ("1\u{fe0f}\u{20e3}", "0:1+307 0+0_ 2+314"),
    ] {
        assert_eq!(seen(pictures, text), want, "{text:?}");
    }
    // 絵のない同じ書体なら、合字になる
    assert_eq!(seen(&[], "\u{1f1ef}\u{1f1f5}"), "1:8+356");
}

/// `morx` の並べ替えが要る語（Ayuthaya・Silom・Sathu・Krungthep の「ำ」）は、入れ替えて組む。1 つのまとまりになり、ほかの語は動かない。
#[test]
fn words_that_need_reordering_are_shaped() {
    // `ก`（クラス 4）で始め、`ำ`（クラス 5）で終わって、2 つを入れ替える
    let start = vec![0, 0, 0, 0, 1, 0];
    let machine = Machine {
        classes: 6,
        glyphs: vec![(1, 4), (2, 5)],
        form: 6,
        states: vec![start.clone(), start, vec![2, 2, 2, 2, 1, 3]],
        entries: [(0, 0), (2, 0x8000), (2, 0), (0, 0x2001)].map(|(to, flags)| (to, flags, vec![])).to_vec(),
    };
    let chain =
        Chain { default: 1, subtables: vec![(aat::BOTH, 1, aat::rearrangement(&machine, 9))], ..Chain::default() };
    let set =
        font_set(&[main("ก\u{e33}าa ").table(b"morx", aat::morx(&[chain])), char_font("Fall", "Regular", 400, "漢")]);
    let seen = |text: &str| show(&one(text, |_| {}), &set);
    assert_eq!(seen("กา"), "0:1+307 3+321");
    assert_eq!(seen("ก\u{e33}"), "0:2+314 1+307");
    assert_eq!(seen("\u{e33}ก"), "0:2+314 1+307");
    assert_eq!(seen("ก\u{e33}漢กา"), "0:2+314 1+307|1:1+307|0:1+307 3+321");
    let clusters = |text: &str| {
        with(&one(text, |_| {}), &set, |out| out.glyphs.as_slice().iter().map(|g| g.cluster).collect::<Vec<_>>())
    };
    assert_eq!([clusters("กาก\u{e33}"), clusters("\u{e33}ก")], [vec![0, 1, 2, 2], vec![0, 1]]);
}

/// `morx` の挿した字形も描く：空白の代わりに描く字のそばなら同じ幅で（`hb-shape` 15.2.0）、1 字ずつ組む書体でも。消した字形のそばに挿した字形は
/// 消える。
#[test]
fn inserted_glyphs_are_drawn() {
    // `b` の後ろに `a` を挟む
    let put = |g: u16| Machine {
        classes: 5,
        glyphs: vec![(g, 4)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1]; 2],
        entries: vec![(0, 0, vec![0xffff; 2]), (0, 1 << 5, vec![0, 0xffff])],
    };
    let font = |g: u16, gone: u16| {
        let gone = (aat::BOTH | 4, 1, aat::lookup(6, &[(gone, 0xffff)], 2, 7));
        let insert = (aat::BOTH | 5, 1, aat::insertion(&put(g), &[1], 7));
        let chain = Chain { default: 1, subtables: vec![gone, insert], ..Chain::default() };
        main("abc ").table(b"morx", aat::morx(&[chain]))
    };
    for font in [font(2, 6), font(2, 6).table(b"sbix", sbix(7, &[vec![5]]))] {
        assert_eq!(plain(font, "abc"), "0:1+307 2+314 1+307 3+321");
    }
    // U+2003（1 em）の後ろ。送りの単位は 1/720
    let [em, c] = [1_000, 321].map(|x| x * 720);
    assert_eq!(plain(font(4, 6), "c\u{2003}c"), format!("0:3+{c} 4+{em} 1+{em} 3+{c}"));
    // 消した字形（クラス 2）の後ろに挿す
    let mut after = put(2);
    after.states = vec![vec![0, 0, 1, 0, 0]; 2];
    let insert = (aat::BOTH | 5, 1, aat::insertion(&after, &[1], 7));
    let gone = (aat::BOTH | 4, 1, aat::lookup(6, &[(2, 0xffff)], 2, 7));
    let chain = Chain { default: 1, subtables: vec![gone, insert], ..Chain::default() };
    assert_eq!(plain(main("abc").table(b"morx", aat::morx(&[chain])), "abc"), "0:1+307 3+321");
}

/// 頭の字の字形が消えたら、そのまとまりは次の字形に移す：ひと続きに組む書体でも、1 字ずつ組む書体でも。
#[test]
fn the_first_cluster_survives_a_deleted_glyph() {
    let gone = (aat::BOTH | 4, 1, aat::lookup(6, &[(2, 0xffff)], 2, 7));
    let chain = Chain { default: 1, subtables: vec![gone], ..Chain::default() };
    let font = || main("abc").table(b"morx", aat::morx(core::slice::from_ref(&chain)));
    for font in [font(), font().table(b"sbix", sbix(7, &[vec![5]]))] {
        let set = font_set(&[font]);
        let seen = |text: &str| {
            with(&one(text, |_| {}), &set, |out| {
                out.glyphs.as_slice().iter().map(|g| (g.id.0, g.cluster)).collect::<Vec<_>>()
            })
        };
        assert_eq!(seen("bac"), [(1, 0), (3, 2)]);
        assert_eq!(seen("bbac"), [(1, 0), (3, 3)]);
        assert_eq!(seen("abc"), [(1, 0), (3, 2)]);
        assert_eq!(seen("bb"), []);
    }
}

/// 大文字にすると落ちる印が並びの頭にあれば、そのまとまりも次の字形に移す（ファズの見つけた形）。ギリシャ語の記号は、写した全体の字の数が
/// 変わらないときだけ落ちる（下付きのイオタが 1 字増やす）。
#[test]
fn a_mark_dropped_by_greek_capitals_hands_over_its_cluster() {
    let mut doc = Doc::default();
    let s = doc.style(&["Main"], "el", |s| s.caps = CapsVariant::AllSmallCaps);
    doc.text(s, "\u{3b1}|\u{342}\u{1fb3}");
    let seen = with(&doc, &font_set(&[main("\u{391}\u{399}")]), |out| {
        let row = |r: &ShapedRun| {
            let own = r.glyphs.of(out.glyphs.as_slice()).iter().map(|g| (g.id.0, g.cluster, g.source));
            ((r.chars.from, r.chars.to), own.collect::<Vec<_>>())
        };
        out.runs.as_slice().iter().map(row).collect::<Vec<_>>()
    });
    assert_eq!(seen, [((0, 1), vec![(1, 0, 0)]), ((1, 3), vec![(1, 1, 2), (2, 1, 2)])]);
}

/// `feat` に小型の大文字があるかは、書体ごとに 1 度だけ読む（文字の種類の数と `font-variant-caps` の値の数を掛けない）。
#[test]
fn feat_is_searched_for_small_caps_once_per_font() {
    const LETTERS: &str = "a\u{3b1}\u{430}\u{561}\u{10d0}\u{2c81}\u{13a0}\u{10a0}";
    let work = |settings: usize, values: &[CapsVariant]| {
        let table = aat::feat(&[(3, 0, vec![0; settings]), (37, 0, vec![0; settings])]);
        let none = Chain { default: 0, features: vec![], subtables: vec![] };
        let set = font_set(&[main(LETTERS).table(b"morx", aat::morx(&[none])).table(b"feat", table)]);
        let mut doc = Doc::default();
        for &caps in values {
            let s = doc.style(&["Main"], "", |s| s.caps = caps);
            doc.text(s, LETTERS);
        }
        let b = budget();
        let none = FamilyNames::new(&b);
        let fallbacks = Fallbacks { usual: none.families(), by_language: [none.families(); 4] };
        let mut docs = TextDocs {
            selector: &mut FontSelector::new(&b, &set, fallbacks),
            book: &mut StyleBook::new(&b),
            variations: &mut Variations::new(&b),
        };
        drop(Shaper::new(&b, &set).shape_text(&mut docs, &doc.input()).unwrap());
        b.work()
    };
    use CapsVariant::{AllPetiteCaps, AllSmallCaps, PetiteCaps, SmallCaps, Unicase};
    let once = 2 * 65_000 * cost::OP_STEP;
    for values in [&[SmallCaps][..], &[SmallCaps, AllSmallCaps, PetiteCaps, AllPetiteCaps, Unicase]] {
        let more = work(65_000, values) - work(0, values);
        // 読むときの分のほかに、表の大きさで変わるもの（開くときの確かめ）を少し見込む
        assert!((once..once + once / 8).contains(&more), "{} 個：{more}（1 度なら {once}）", values.len());
    }
}

/// 軸の値は、値の組の比べと同じ f32 で書体に渡す（同じ番号の値の組が、どちらを先に組んでも同じ送りになる）。文字の大きさは、`opsz` の軸のある
/// 書体でだけ座標を変える。
#[test]
fn axis_values_are_the_compared_ones() {
    use sumie_testkit::font_gen::{VarData, fvar, hvar, var_store};
    let set = |axis: &[u8; 4], most: i32| {
        let store = var_store(
            1,
            &[vec![[0, 1 << 14, 1 << 14]]],
            &[VarData { regions: vec![0], words: 1, long: false, rows: vec![vec![32_767]; 8] }],
        );
        let axes = [(*axis, [0, 0, most << 16])];
        font_set(&[main("ab").table(b"fvar", fvar(&axes, &[])).table(b"HVAR", hvar(&store))])
    };
    // 16.16 では違い、f32 では同じ 2 つ
    let near = [39_321_499.0 / 65_536.0, 39_321_500.0 / 65_536.0];
    let advances = |order: &[f64]| {
        let mut doc = Doc::default();
        for (k, &value) in order.iter().enumerate() {
            doc.axes.push(AxisValue { axis: Tag(*b"XXXX"), pad: [0; 4], value });
            let at = TextRange { from: k as u32, to: k as u32 + 1 };
            let s = doc.style(&["Main"], "", |s| s.axes = at);
            doc.text(s, "a");
            doc.chars.last_mut().unwrap().placed = true;
        }
        with(&doc, &set(b"XXXX", 1_000), |out| {
            out.glyphs.as_slice().iter().map(|g| g.pos.x_advance).collect::<Vec<_>>()
        })
    };
    let one = advances(&near[..1])[0];
    assert!(one > 10_000);
    for order in [[0, 1], [1, 0], [1, 1]] {
        assert_eq!(advances(&order.map(|k| near[k])), [one, one]);
    }
    let coords = |axis: &[u8; 4], optical: bool| {
        let mut doc = Doc::default();
        for size in [16.0, 32.0, 48.0] {
            let s = doc.style(&["Main"], "", |s| (s.size, s.optical) = (size, optical));
            doc.text(s, "a");
        }
        with(&doc, &set(axis, 64), |out| out.runs.as_slice().iter().map(|r| r.coords.0).collect::<Vec<_>>())
    };
    assert_eq!(coords(b"opsz", true), [1, 2, 3]);
    assert_eq!(coords(b"opsz", false), [0, 0, 0]);
    assert_eq!(coords(b"XXXX", true), [0, 0, 0]);
}

/// 同じ書体で 1 つの値だけが違う隣どうしが、どちらの順でも、1 つで組んだときと同じ形になる（覚えの鍵に、その値が入っている）。
#[test]
fn neighbours_that_differ_in_one_value_keep_their_own_shape() {
    use sumie_testkit::font_gen::{VarData, fvar, hvar, var_store};
    // トルコ語だけ、a を b にする。結合の記号は箱から置く。大きさの軸と `trak` で送りが変わる
    let mut gsub = LayoutSpec::simple(&[(*b"locl", vec![0])], vec![singles(&[(1, 2)])]);
    gsub.scripts[0].langs = vec![(*b"TRK ", gsub.scripts[0].default.take().unwrap())];
    let region = vec![[0, 1 << 14, 1 << 14]];
    let data = VarData { regions: vec![0], words: 1, long: false, rows: vec![vec![200]; 8] };
    let track = Track { sizes: vec![12 << 16, 48 << 16], tracks: vec![(0, vec![-30, -60])] };
    let font = boxes(
        "ab\u{301}、A",
        &[Some([100, 0, 500, 500]), Some([0, 0, 300, 700]), Some([0, 560, 100, 700]), Some([0, 0, 497, 100])],
    )
    .table(b"fvar", fvar(&[(*b"opsz", [16 << 16, 16 << 16, 48 << 16])], &[]))
    .table(b"HVAR", hvar(&var_store(1, &[region], &[data])))
    .table(b"trak", aat::trak(Some(&track), None))
    .table(b"STAT", stat());
    let set = font_set(&[Spec { gsub: Some(gsub), ..Spec::default() }.tables(font)]);
    type Way = (&'static str, fn(&mut TextStyle));
    let ways: [Way; 9] = [
        ("", |s| s.size = 32.0),
        ("tr", |s| s.size = 32.0),
        ("", |s| (s.size, s.optical) = (32.0, false)),
        ("", |s| s.size = 48.0),
        ("", |s| (s.size, s.weight) = (32.0, 700.0)),
        ("", |s| (s.size, s.posture) = (32.0, Posture::Italic)),
        ("", |s| (s.size, s.posture, s.synth_style) = (32.0, Posture::Italic, false)),
        ("", |s| (s.size, s.caps) = (32.0, CapsVariant::SmallCaps)),
        ("", |s| (s.size, s.adjust_metric, s.adjust) = (32.0, AdjustMetric::ExHeight, 1.0)),
    ];
    let shapes = |order: &[usize]| {
        let mut doc = Doc::default();
        for &k in order {
            let s = doc.style(&["Main"], ways[k].0, ways[k].1);
            doc.text(s, "|a\u{301}a、");
        }
        with(&doc, &set, |out| {
            let run = |r: &ShapedRun| {
                let own = r.glyphs.of(out.glyphs.as_slice()).iter().map(|g| (g.id, g.pos, g.flags, g.tracks));
                (r.scale, r.track, r.marks, own.collect::<Vec<_>>())
            };
            out.runs.as_slice().iter().map(run).collect::<Vec<_>>()
        })
    };
    let alone: Vec<_> = (0..ways.len()).map(|k| shapes(&[k])).collect();
    for a in 0..ways.len() {
        for b in (0..ways.len()).filter(|&b| b != a) {
            // 合成を断った斜体は、立った字と同じ形
            assert_eq!(alone[a] == alone[b], [a, b] == [0, 6] || [a, b] == [6, 0], "{a} {b}");
            assert_eq!(shapes(&[a, b, a]), [&*alone[a], &*alone[b], &*alone[a]].concat(), "{a} {b}");
        }
    }
}

/// `kern` の値は下の 8 桁だけを見る：256 は切ったのと同じ（`hb-shape` 15.2.0。`kern` 表・`kerx`・`GPOS` とも）。
#[test]
fn kern_values_are_read_by_their_low_byte() {
    let table = || main("ab").table(b"kern", aat::kern(&[(0, aat::kern0(&[(1, 2, -40)]))]));
    let kerx = || main("ab").table(b"kerx", aat::kerx(2, &[(0, aat::kerx0(&[(1, 2, -40)]))]));
    let gpos =
        Spec { gpos: layout(&[(b"kern", 0)], vec![pairs(&[(1, 2, -40)])]), ..Spec::default() }.tables(main("ab"));
    for font in [table(), kerx(), gpos] {
        let set = font_set(&[font]);
        let width = |value: u32| {
            let mut doc = one("ab", |s| s.features = TextRange { from: 0, to: 1 });
            doc.features = vec![FeatureValue { tag: Tag(*b"kern"), value }];
            with(&doc, &set, |out| out.glyphs.as_slice().iter().map(|g| g.pos.x_advance).sum::<i32>())
        };
        assert_eq!([1, 0, 256, 257, 512].map(width), [581, 621, 621, 581, 621]);
    }
}

/// 使う設定の数の頭打ち：名前の順で初めの 256 個だけを当て、警告の印を付ける。
#[test]
fn too_many_settings_are_cut_and_marked() {
    let spec = Spec { gsub: layout(&[(b"zzzz", 0)], vec![singles(&[(1, 2)])]), ..Spec::default() };
    let set = font_set(&[spec.tables(main("ab"))]);
    let seen = |others: u32| {
        let mut doc = Doc::default();
        let zzzz = FeatureValue { tag: Tag(*b"zzzz"), value: 1 };
        let others = (0..others).map(|k| FeatureValue { tag: Tag((k + (1 << 24)).to_be_bytes()), value: 1 });
        doc.features = core::iter::once(zzzz).chain(others).collect();
        let all = TextRange { from: 0, to: doc.features.len() as u32 };
        let s = doc.style(&["Main"], "", |s| s.features = all);
        doc.text(s, "a");
        with(&doc, &set, |out| (out.glyphs.as_slice()[0].id.0, out.runs.as_slice()[0].marks & marks::CAPPED != 0))
    };
    assert_eq!(seen(255), (2, false));
    assert_eq!(seen(256), (1, true));
    // 軸も同じ
    let axes = |n: u32| {
        let mut doc = Doc::default();
        let axis = |k: u32| AxisValue { axis: Tag(k.to_be_bytes()), pad: [0; 4], value: 1.0 };
        doc.axes = (0..n).map(axis).collect();
        let s = doc.style(&["Main"], "", |s| s.axes = TextRange { from: 0, to: n });
        doc.text(s, "a");
        with(&doc, &set, |out| out.runs.as_slice()[0].marks & marks::CAPPED != 0)
    };
    assert_eq!([256, 257].map(axes), [false, true]);
}

/// 計画を作る歩数も、区切りの持ち分から引く。計画の頭打ちを超えた書体は、何も当てずに印を付ける。
#[test]
fn plans_count_against_the_quota() {
    // 2 段の入れ子で、1 字を 64² 回見る
    let call = |to: Vec<(u16, u16)>| Lookup::new(5, vec![Sub::Covers([vec![], vec![Cover::of(&[1])], vec![]], to)]);
    let seen = |repeats: usize| {
        let lookups = vec![call(vec![(0, 1); 64]), call(vec![(0, 2); 64]), singles(&[(2, 2)])];
        let on = LayoutSpec::simple(&[(*b"liga", vec![0; repeats])], lookups);
        let font = Spec { gsub: Some(on), ..Spec::default() }.tables(main("ab"));
        with(&one("a", |_| {}), &font_set(&[font]), |out| out.runs.as_slice()[0].marks & marks::CAPPED != 0)
    };
    // 持ち分は 1,024 ＋ 16,384。当てるのに 8,000 歩ほど、計画に 16,384 歩まで
    assert_eq!([1, 5_000, 15_000, 17_000].map(seen), [false, false, true, true]);
}

/// 持ち分を使い切った区切りと、字形の数の頭打ちに当たった区切りは、そこまでの字形のまま印を付ける。ほかの区切りには効かない。
#[test]
fn runs_that_hit_a_limit_are_marked() {
    let gsub =
        |on: Vec<u16>, lookups| Spec { gsub: Some(LayoutSpec::simple(&[(*b"liga", on)], lookups)), ..Spec::default() };
    let call = |to: Vec<(u16, u16)>| Lookup::new(5, vec![Sub::Covers([vec![], vec![Cover::of(&[1])], vec![]], to)]);
    // 1 字を 64 字に増やすのを、2 度くり返す（64 × 64 は、1 字の頭打ち 32 ＋ 1,024 を超える）
    let grow = Lookup::new(2, vec![Sub::Lists(vec![(1, vec![1; 64])])]);
    let glyphs = gsub(vec![0, 1], vec![grow.clone(), grow]);
    // 4 段の入れ子で、1 字を 64⁴ 回見る（持ち分は 1,024 ＋ 16,384）
    let deep = (1..5).map(|k| call(vec![(0, k); 64])).chain([singles(&[(2, 2)])]).collect();
    let steps = gsub(vec![0], deep);
    for (spec, most) in [(glyphs, 1056), (steps, 1)] {
        let set = font_set(&[spec.tables(main("ab")), char_font("Fall", "Regular", 400, "漢")]);
        let seen = with(&one("a漢b", |_| {}), &set, |out| {
            let one = |r: &ShapedRun| (r.marks & marks::CAPPED != 0, r.glyphs.to - r.glyphs.from);
            out.runs.as_slice().iter().map(one).collect::<Vec<_>>()
        });
        let [(true, n), (false, 1), (false, 1)] = seen[..] else { panic!("{seen:?}") };
        assert!((1..=most).contains(&n), "{n}");
    }
}

/// 手間は、区切りの数と、値や書体の表の長さの積にならない：長い `font-feature-settings`・`font-variation-settings` を多くの区切りが分け合い、
/// 覚えきれない数の書体が 1 字ずつ替わるとき。
#[test]
fn work_is_not_a_product_of_runs_and_lengths() {
    use sumie_testkit::font_gen::{fvar, sbix};
    let names = ["A", "B", "C", "D", "E"];
    // 5 書体が 1 字ずつ持つ。`tables` は、書体ごとに足す表
    let set = |tables: &dyn Fn(FontBuilder) -> FontBuilder| {
        let one = |(name, c): (&&str, char)| tables(char_font(name, "Regular", 400, &c.to_string()));
        font_set(&names.iter().zip("abcde".chars()).map(one).collect::<Vec<_>>())
    };
    // `chars` 字。`split` なら、値の組が 1 字ごとに違う（設定と軸の範囲は同じ）
    let work = |set: &FontSet, chars: usize, settings: usize, split: bool| {
        let mut doc = Doc::default();
        let tag = |k: usize| Tag((0x2020_2020 + k as u32).to_be_bytes());
        doc.features = (0..settings).map(|k| FeatureValue { tag: tag(k), value: 1 }).collect();
        doc.axes = (0..settings).map(|k| AxisValue { axis: tag(k), pad: [0; 4], value: 1.0 }).collect();
        let all = TextRange { from: 0, to: settings as u32 };
        let base = doc.style(&names, "", |s| (s.features, s.axes) = (all, all));
        for (k, c) in "abcde".chars().cycle().take(chars).enumerate() {
            let mut style = base;
            if split {
                style = doc.styles.len() as u32;
                doc.styles.push(TextStyle { weight: 100.0 + k as f64 / 8.0, size: 8.0 + k as f64, ..doc.styles[0] });
            }
            doc.text(style, &c.to_string());
        }
        let b = budget();
        let none = FamilyNames::new(&b);
        let mut docs = TextDocs {
            selector: &mut FontSelector::new(
                &b,
                set,
                Fallbacks { usual: none.families(), by_language: [none.families(); 4] },
            ),
            book: &mut StyleBook::new(&b),
            variations: &mut Variations::new(&b),
        };
        let out = Shaper::new(&b, set).shape_text(&mut docs, &doc.input()).unwrap();
        assert_eq!(out.runs.len(), chars);
        b.work()
    };
    let feat = aat::feat(&[(1, 0, vec![2, 3])]);
    let morx = aat::morx(&[Chain { default: 1, ..Chain::default() }]);
    let one_by_one = |f: FontBuilder| {
        f.table(b"morx", morx.clone()).table(b"feat", feat.clone()).table(b"sbix", sbix(5, &[vec![2]]))
    };
    let varied = |f: FontBuilder| f.table(b"fvar", fvar(&[(*b"wght", [100 << 16, 400 << 16, 900 << 16])], &[]));
    for (what, set) in [("ふつう", set(&|f| f)), ("1 字ずつ", set(&one_by_one)), ("可変", set(&varied))] {
        for split in [false, true] {
            let (small, large) = (work(&set, 400, 400, split), work(&set, 1_600, 1_600, split));
            assert!(large < small * 9 / 2, "{what} {split}：{small} {large}");
        }
    }
}

/// `rvrn` は、ほかの置き換えより先に当てる（lookup の番号の順ではない）。
#[test]
fn rvrn_runs_before_the_other_substitutions() {
    let show = |first: &[u8; 4]| {
        let gsub = layout(&[(b"ccmp", 0), (first, 1)], vec![singles(&[(2, 3)]), singles(&[(1, 2)])]);
        plain(Spec { gsub, ..Spec::default() }.tables(main("abc")), "a")
    };
    assert_eq!(show(b"rvrn"), "0:3+321");
    assert_eq!(show(b"rlig"), "0:2+314");
}

/// 記号の相手を探すとき、ZWJ では止まって付かず、ZWNJ は飛ばす（`hb-shape` 15.2.0）。
#[test]
fn marks_do_not_reach_over_a_joiner() {
    let on = |x, y| vec![Some(Anchor::new(x, y))];
    let marks = || vec![(2, 0, Anchor::new(0, 0))];
    let base = Lookup::new(4, vec![Sub::Marks(1, marks(), vec![(1, on(10, 300))])]);
    let onto = Lookup::new(6, vec![Sub::Marks(1, marks(), vec![(2, on(5, 100))])]);
    let gpos = layout(&[(b"mark", 0), (b"mkmk", 1)], vec![base, onto]);
    let spec = Spec { gdef: marked(&[(1, 1), (2, 3)]), gpos, ..Spec::default() };
    let show = |text| plain(spec.tables(main("a\u{301}\u{200d}\u{200c}")), text);
    assert_eq!(show("a\u{200d}\u{301}"), "0:1+307 3+0_ 2+0");
    assert_eq!(show("a\u{301}\u{200d}\u{301}"), "0:1+307 2+0@-297,300 3+0_ 2+0");
    assert_eq!(show("a\u{200c}\u{301}"), "0:1+307 4+0_ 2+0@-297,300");
    assert_eq!(show("a\u{301}\u{200c}\u{301}"), "0:1+307 2+0@-297,300 4+0_ 2+0@-292,400");
}

/// 並びの始めの記号は、`GDEF` が記号と分けていなければ送りを残す。前の字と組になる異体字セレクタは記号とみないので、その後ろの記号は始めに続く
/// 記号ではなくなる（`hb-shape` 15.2.0）。
#[test]
fn a_paired_selector_ends_the_leading_marks() {
    let spec = Spec { gdef: marked(&[(1, 1), (2, 1), (3, 1)]), ..Spec::default() };
    let list = [Some([100, 550, 200, 700]), Some([60, 560, 260, 680]), None];
    let show = |text| plain(spec.tables(boxes("\u{301}\u{302}\u{fe0f}", &list)), text);
    assert_eq!(show("\u{301}\u{302}"), "0:1+307 2+314");
    assert_eq!(show("\u{301}\u{fe0f}\u{302}"), "0:1+307 3+0_ 2+0@0,-249");
    assert_eq!(show("\u{fe0f}\u{302}"), "0:3+0_ 2+314");
}

/// 書体が約物の詰める幅を持てば、`font-feature-settings: "halt" 0` でも詰める（Chrome 159。日中の 4 書体と自作の書体）。
#[test]
fn turning_halt_off_does_not_stop_the_trimming() {
    let list = [Some([0, 0, 100, 100]); 2];
    let spec = Spec { gpos: layout(&[(b"halt", 0)], vec![widen(1, -100)]), ..Spec::default() };
    let set = font_set(&[spec.tables(boxes("、」", &list))]);
    let show = |value| {
        let mut doc = one("、」", |s| s.features = TextRange { from: 0, to: 1 });
        doc.features = vec![FeatureValue { tag: Tag(*b"halt"), value }];
        show(&doc, &set)
    };
    assert_eq!((show(0), show(1)), ("0:1+207 2+314".into(), "0:1+207 2+314".into()));
}

/// 合字の部分に記号を置くのは、合字の字形を `GDEF` が合字に分けているか、`GDEF` の分類がないときだけ（`hb-shape` 15.2.0 と Chrome 159）。
#[test]
fn marks_seat_on_parts_of_classed_ligatures_only() {
    let list = [Some([10, 0, 300, 700]), Some([20, 0, 250, 600]), Some([30, 0, 430, 700]), Some([5, -100, 105, -20])];
    let show = |class: Option<u16>| {
        let classes: Vec<(u16, u16)> =
            [(1, 1), (2, 1)].into_iter().chain(class.map(|c| (3, c))).chain([(4, 3)]).collect();
        let liga = Lookup { flag: 8, ..Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(3, vec![2])])])]) };
        let spec = Spec { gdef: marked(&classes), gsub: layout(&[(b"liga", 0)], vec![liga]), ..Spec::default() };
        ["fi\u{323}", "f\u{323}i"].map(|text| plain(spec.tables(boxes("fi\u{e000}\u{323}", &list)), text))
    };
    assert_eq!(
        [Some(2), Some(1), None].map(show),
        [["0:3+321 4+0@-136,-42", "0:3+321 4+0@-296,-42"], ["0:3+321 4+0@-216,-42"; 2], ["0:3+321 4+0@-216,-42"; 2]]
    );
}

/// 見えない字を `GSUB` が見える字形に替えると、もとの字が結合の記号でも送りが残る。旗のタグは、替えても記号の基にならない（`hb-shape` 15.2.0）。
#[test]
fn hidden_characters_that_become_visible_keep_their_width() {
    let list = [Some([10, 0, 300, 700]), Some([20, 0, 250, 600]), Some([5, 560, 205, 700]), None, None];
    let swap = singles(&[(4, 2), (5, 2)]);
    let spec = Spec { gsub: layout(&[(b"ccmp", 0)], vec![swap]), ..Spec::default() };
    let show = |text| plain(spec.tables(boxes("ab\u{301}\u{34f}\u{e0041}", &list)), text);
    assert_eq!(
        ["a\u{34f}b", "a\u{34f}\u{301}b", "a\u{e0041}\u{301}b"].map(show),
        ["0:1+307 2+314 2+314", "0:1+307 2+314 3+0@-573,202 2+314", "0:1+307 2+314 3+0@-573,202 2+314"]
    );
}

/// 基の字形を `morx` が消していれば、記号は置かず、もとの字が Mn の字形だけ送りを 0 にする（囲みの記号 Me と、送りのある Mc は残す。`hb-shape`
/// 15.2.0）。
#[test]
fn marks_without_their_base_lose_only_plain_widths() {
    let list = [
        [10, 0, 300, 700],
        [20, 0, 250, 600],
        [5, 560, 205, 700],
        [5, -60, 205, 700],
        [5, 10, 205, 700],
        [5, -90, 205, -10],
    ];
    let del = (aat::BOTH | 4, 1, aat::lookup(6, &[(1, 0xffff)], 2, 9));
    let morx = aat::morx(&[Chain { default: 1, subtables: vec![del], ..Chain::default() }]);
    let spec = Spec { gdef: marked(&[(1, 1), (2, 1), (3, 1), (4, 1), (5, 1), (6, 1)]), ..Spec::default() };
    let show = |text| {
        plain(spec.tables(boxes("ab\u{301}\u{20dd}\u{903}\u{941}", &list.map(Some))).table(b"morx", morx.clone()), text)
    };
    assert_eq!(
        ["a\u{301}\u{20dd}\u{903}\u{941}b", "ba\u{301}\u{301}"].map(show),
        ["0:3+0 4+328 5+335 6+0 2+314", "0:2+314 3+0@-262,102 3+0@-262,304"]
    );
}

/// `GDEF` がふつうの字に分けた、結合のクラスが 0 の記号（U+0941）は、基の字形があれば送りを残す。続く記号は、その分だけ左へ戻って基に付く
/// （`hb-shape` 15.2.0）。
#[test]
fn classless_marks_keep_their_width_after_a_base() {
    let list = [Some([20, 0, 250, 600]), Some([5, 560, 205, 700]), Some([5, -90, 205, -10])];
    let show = |class: u16| {
        let spec = Spec { gdef: marked(&[(1, 1), (2, class), (3, class)]), ..Spec::default() };
        ["b\u{941}", "b\u{941}\u{301}b"].map(|text| plain(spec.tables(boxes("b\u{301}\u{941}", &list)), text))
    };
    assert_eq!(show(1), ["0:1+307 3+321", "0:1+307 3+321 2+0@-580,102 1+307"]);
    assert_eq!(show(3), ["0:1+307 3+0@-321,0", "0:1+307 3+0@-321,0 2+0@-259,102 1+307"]);
}

/// 消した記号のそばに `morx` が挿した字形は消え、後ろの記号は、消えたものを飛ばして基に付く（`hb-shape` 15.2.0）。
#[test]
fn marks_reach_over_glyphs_put_beside_a_deleted_one() {
    let glyphs = [Some([0, 0, 300, 500]), Some([0, 560, 100, 700]), Some([0, 560, 120, 720]), Some([20, 0, 280, 900])];
    for (name, flags, alone) in [("after", 0, "0:3+0"), ("before", 0x0800, "0:3+0@100,222")] {
        // U+0301（クラス 2＝消した字形）のそばに、字形 3 を挿す
        let put = Machine {
            classes: 5,
            glyphs: vec![(2, 4)],
            form: 6,
            states: vec![vec![0, 0, 1, 0, 0]; 2],
            entries: vec![(0, 0, vec![0xffff; 2]), (0, 1 << 5 | flags, vec![0, 0xffff])],
        };
        let gone = (aat::BOTH | 4, 1, aat::lookup(6, &[(2, 0xffff)], 2, 8));
        let insert = (aat::BOTH | 5, 1, aat::insertion(&put, &[3], 8));
        let chain = Chain { default: 1, subtables: vec![gone, insert], ..Chain::default() };
        let font = boxes("a\u{301}\u{302}b", &glyphs).table(b"morx", aat::morx(&[chain]));
        assert_eq!(plain(font.clone(), "a\u{301}\u{302}"), "0:1+307 3+0@-214,2", "{name}");
        assert_eq!(plain(font.clone(), "a\u{302}\u{301}\u{302}"), "0:1+307 3+0@-214,2 3+0@-214,224", "{name}");
        assert_eq!(plain(font, "\u{301}\u{302}"), alone, "{name}");
    }
}

/// 消した幅の空白のそばに `morx` が挿した字形は、空白の代わりの幅を持たない：消えるが、後ろの記号は、その字形の書体の送りだけ戻って基に付く。
/// `kerx` の形 4 で結ばれた字形も同じ（`hb-shape` 15.2.0）。
#[test]
fn glyphs_put_beside_a_deleted_space_keep_their_own_width() {
    let glyphs = [Some([0, 0, 300, 500]), Some([0, 560, 100, 700]), None, Some([20, 0, 280, 900])];
    // 書体は U+2003 を持たず、U+0020（字形 3）を代わりに描く。そのそばに、字形 4 を挿す
    let font = |gone: u16| {
        let put = Machine {
            classes: 5,
            glyphs: vec![(3, 4)],
            form: 6,
            states: vec![vec![0, 0, 1, 0, 1]; 2],
            entries: vec![(0, 0, vec![0xffff; 2]), (0, 1 << 5, vec![0, 0xffff])],
        };
        let gone = (aat::BOTH | 4, 1, aat::lookup(6, &[(gone, 0xffff)], 2, 8));
        let insert = (aat::BOTH | 5, 1, aat::insertion(&put, &[4], 8));
        let chain = Chain { default: 1, subtables: vec![gone, insert], ..Chain::default() };
        boxes("a\u{301} b", &glyphs).table(b"morx", aat::morx(&[chain]))
    };
    fn units<const N: usize>(list: [i32; N]) -> [i32; N] {
        list.map(|x| x * 720)
    }
    // 送りの単位は 1/720。消した空白のそば：1 em（1,000）でなく、字形 4 の送り（328）だけ戻る
    let [a, x, y] = units([307, -532, 2]);
    assert_eq!(plain(font(3), "a\u{2003}\u{301}"), format!("0:1+{a} 2+0@{x},{y}"));
    // 消していない空白のそばでは、挿した字形も 1 em
    let [em, x, y] = units([1_000, -886, 402]);
    assert_eq!(plain(font(8), "a\u{2003}\u{301}"), format!("0:1+{a} 3+{em} 4+{em} 2+0@{x},{y}"));
    // `kerx` の形 4 で、字形 2 を字形 1 に結ぶ（相手の 30,40 に、自分の 0,0 を合わせる）
    let hook = Machine {
        classes: 6,
        glyphs: vec![(1, 4), (2, 5)],
        form: 2,
        states: vec![vec![0, 0, 0, 0, 1, 2]; 2],
        entries: vec![(0, 0, vec![0xffff]), (0, 0x8000, vec![0xffff]), (0, 0, vec![0])],
    };
    let hooked = aat::kerx4(&hook, &aat::Attach::Places(vec![[30, 40, 0, 0]]), 8);
    let hooked = |gone: u16| font(gone).table(b"kerx", aat::kerx(2, &[(4, hooked.clone())]));
    let [a, x, y, mark] = units([307, -605, 40, 314]);
    assert_eq!(plain(hooked(3), "a\u{2003}\u{301}"), format!("0:1+{a} 2+{mark}@{x},{y}"));
    let [em, x] = units([1_000, -2_277]);
    assert_eq!(plain(hooked(8), "a\u{2003}\u{301}"), format!("0:1+{a} 3+{em} 4+{em} 2+{mark}@{x},{y}"));
}

/// 箱の読めない記号（書体にない番号の字形）は、送り 0 で基の字形の原点に置き、後ろの記号の置き場を動かさない（`hb-shape` 15.2.0。置き場のクラスの
/// 違う記号の間に入ったときは、積み直しが `hb-shape` と違う。壊れた書体だけ）。
#[test]
fn marks_without_a_box_sit_at_the_origin_of_the_base() {
    let glyphs = [Some([0, 0, 300, 500]), Some([0, 560, 100, 700]), Some([0, 560, 120, 720])];
    let font = Spec { gsub: layout(&[(b"ccmp", 0)], vec![singles(&[(2, 500)])]), ..Spec::default() }
        .tables(boxes("a\u{301}\u{302}", &glyphs));
    assert_eq!(plain(font.clone(), "a\u{301}"), "0:1+307 500+0@-307,0");
    assert_eq!(plain(font, "a\u{301}\u{302}a"), "0:1+307 500+0@-307,0 3+0@-214,2 1+307");
}

/// 約物の分類は文字の種類ごとに覚える：`locl` が `kana` にだけあり、言語の札からは同じ引き方になる 2 つの文（分けないと、前の文の答えが混ざる）。
#[test]
fn punct_shapes_are_kept_apart_by_script() {
    let mut gsub = LayoutSpec::simple(&[(*b"locl", vec![0])], vec![singles(&[(1, 3)])]);
    let on = gsub.scripts[0].default.take().unwrap();
    let off = LangSys { required: None, features: vec![] };
    gsub.scripts = [(*b"DFLT", off), (*b"kana", on)]
        .map(|(tag, default)| Rules { tag, default: Some(default), langs: vec![] })
        .to_vec();
    let gpos = LayoutSpec::simple(&[(*b"halt", vec![0, 1])], vec![widen(1, -100), widen(2, -100)]);
    let spec = Spec { gsub: Some(gsub), gpos: Some(gpos), ..Spec::default() };
    let list = [Some([0, 0, 100, 100]), Some([200, 0, 300, 100]), Some([0, 0, 300, 300])];
    let set = font_set(&[spec.tables(boxes("、「\u{e000}", &list))]);
    let seen = |langs: &[&str]| {
        let mut doc = Doc::default();
        for lang in langs {
            let style = doc.style(&["Main"], lang, |_| {});
            doc.text(style, "、「");
        }
        show(&doc, &set)
    };
    let (plain, other) = (seen(&[""]), seen(&["xx"]));
    assert_eq!([&*plain, &*other], ["0:1+307 2+314", "0:1+307 2+214"]);
    assert_eq!(seen(&["", "xx"]), format!("{plain}|{other}"));
    assert_eq!(seen(&["xx", ""]), format!("{other}|{plain}"));
}
