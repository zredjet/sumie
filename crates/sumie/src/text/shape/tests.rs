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
use sumie_testkit::font_gen::ot::{Anchor, Classes, GdefSpec, KernPairs, LayoutSpec, Lookup, Spec, Sub, Value};
use sumie_testkit::font_gen::{Be, FontBuilder, stat};

use super::*;
use crate::font::fallback::Fallbacks;
use crate::font::select::FamilyNames;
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
        assert!(own.windows(2).all(|w| w[0].cluster <= w[1].cluster));
    }
    assert_eq!((chars as usize, glyphs as usize), (doc.chars.len(), out.glyphs.len()));
    // 覚えのある組み手で、もう 1 度組んでも同じ
    let again = shaper.shape_text(&mut docs, &doc.input()).unwrap();
    assert_eq!(again.glyphs.as_slice(), out.glyphs.as_slice());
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
    // 基の字形がなければ、置かない。結合の記号の送りは 0（ずらさない）
    assert_eq!(show("\u{301}a"), "0:2+0@-314,0 1+307");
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

/// 合字の部分ごとの置き場と、基の字形がカーニングで受けたずれ。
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
    // `kern` 表は、量を前後の字形に半分ずつ分け、後ろの字形はその分ずれる。記号も付いていく
    let kern = Spec { kern: vec![(1, KernPairs::Sorted(vec![(1, 2, -40)]))], ..Spec::default() };
    assert_eq!(plain(kern.tables(font()), "ab\u{334}"), "0:1+287 2+294@-20,0 4+0@-207,0");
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
