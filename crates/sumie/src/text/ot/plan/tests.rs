//! 計画の試験：文字の種類・言語の選び方、いつも当てる feature、可変の条件、字の範囲、段、頭打ち。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use sumie_testkit::font_gen::ot::{KernPairs, LangSys, LayoutSpec, Lookup, Script, Spec, Sub, VariationRow, lettered};

use super::{FontFeature, wanted};
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::sfnt::Tag;
use crate::text::ot::tests::{CHARS, PLAIN, TEST, Try, glyphs, glyphs_by, shape, shape_font, single};

fn lang(required: Option<u16>, features: &[u16]) -> LangSys {
    LangSys { required, features: features.to_vec() }
}

/// lookup k は a を 10＋k にする。
fn marked(n: u16) -> Vec<Lookup> {
    (0..n).map(|k| single(&[(1, 10 + k)])).collect()
}

fn table(scripts: Vec<Script>, features: &[([u8; 4], Vec<u16>)], lookups: Vec<Lookup>) -> Spec {
    let gsub = LayoutSpec { scripts, features: features.to_vec(), lookups, variations: Vec::new() };
    Spec { gsub: Some(gsub), ..Spec::default() }
}

fn layout_of(lookups: Vec<Lookup>) -> Spec {
    table(vec![Script { tag: *b"DFLT", default: Some(lang(None, &[0])), langs: vec![] }], &[(TEST, vec![0])], lookups)
}

/// 求めた順に探し、なければ `DFLT`・`dflt`・`latn`。言語も求めた順で、なければ既定の系。
#[test]
fn scripts_and_languages_fall_back() {
    let script = |tag: &[u8; 4], f: u16, langs: &[(&[u8; 4], u16)]| Script {
        tag: *tag,
        default: Some(lang(None, &[f])),
        langs: langs.iter().map(|l| (*l.0, lang(None, &[l.1]))).collect(),
    };
    let features: Vec<([u8; 4], Vec<u16>)> = (0..6).map(|k| (TEST, vec![k])).collect();
    let spec = |scripts| table(scripts, &features, marked(6));
    let all =
        spec(vec![script(b"DFLT", 0, &[]), script(b"grek", 1, &[(b"ELL ", 2), (b"PGR ", 3)]), script(b"latn", 4, &[])]);
    let by = |s: &Spec, scripts: &[[u8; 4]], langs: &[[u8; 4]]| glyphs_by(s, "a", Try { scripts, langs, ..PLAIN });
    assert_eq!(by(&all, &[*b"grek"], &[]), "11.0");
    assert_eq!(by(&all, &[*b"grek"], &[*b"XXX ", *b"PGR ", *b"ELL "]), "13.0");
    assert_eq!(by(&all, &[*b"grek"], &[*b"XXX "]), "11.0");
    assert_eq!(by(&all, &[*b"xxxx", *b"latn", *b"grek"], &[]), "14.0");
    assert_eq!(by(&all, &[*b"xxxx"], &[*b"ELL "]), "10.0");
    let old = spec(vec![script(b"dflt", 5, &[]), script(b"latn", 4, &[])]);
    assert_eq!(by(&old, &[*b"grek"], &[]), "15.0");
    assert_eq!(by(&spec(vec![script(b"latn", 4, &[])]), &[*b"grek"], &[]), "14.0");
    assert_eq!(by(&spec(vec![script(b"cyrl", 4, &[])]), &[*b"grek"], &[]), "1.0");
    // 既定の系がなければ、挙がった言語だけ
    let bare = Script { tag: *b"grek", default: None, langs: vec![(*b"ELL ", lang(None, &[2]))] };
    let bare = spec(vec![bare]);
    assert_eq!((by(&bare, &[*b"grek"], &[]), by(&bare, &[*b"grek"], &[*b"ELL "])), ("1.0".into(), "12.0".into()));
    // 一覧に `dflt` という名前の系があれば、求めた言語の次、既定の系の前（本家の HarfBuzz と同じ）
    let named = |default| Script {
        tag: *b"grek",
        default,
        langs: vec![(*b"ELL ", lang(None, &[2])), (*b"dflt", lang(None, &[3]))],
    };
    for default in [None, Some(lang(None, &[1]))] {
        let s = spec(vec![named(default)]);
        assert_eq!((by(&s, &[*b"grek"], &[]), by(&s, &[*b"grek"], &[*b"ELL "])), ("13.0".into(), "12.0".into()));
    }
}

/// 名前が一覧にあれば、指す所がなくても（0 か表の外）そこで決まり、次の名前には進まない（0 の値は `hb-shape` 15.2.0 と同じ。表の外なら、本家は
/// 表を丸ごと使わない）。
#[test]
fn a_name_that_points_nowhere_applies_nothing() {
    let script = |tag, langs| Script { tag, default: Some(lang(None, &[0])), langs };
    let named = script(*b"DFLT", vec![(*b"dflt", lang(None, &[0]))]);
    let spec = table(vec![named, script(*b"latn", vec![])], &[(TEST, vec![0])], marked(1));
    let font = spec.tables(lettered(&CHARS, 24)).build();
    assert_eq!(shape_font(font.clone(), "a", false)[0].0, 10);
    for tag in [b"DFLT", b"dflt"] {
        for to in [0u16, 60_000] {
            let mut broken = font.clone();
            let at = broken.windows(4).position(|w| w == tag).unwrap();
            broken[at + 4..at + 6].copy_from_slice(&to.to_be_bytes());
            assert_eq!(shape_font(broken, "a", false)[0].0, 1, "{} → {to}", String::from_utf8_lossy(tag));
        }
    }
}

/// feature の値は下の 8 桁だけを見る（本家の HarfBuzz と同じ）：256 は切ったのと同じ。範囲の値も。
#[test]
fn only_the_low_bits_of_a_value_count() {
    let spec = layout_of(vec![Lookup::new(3, vec![Sub::Lists(vec![(1, vec![10, 11, 12])])])]);
    let by = |v| glyphs_by(&spec, "a", Try { features: &[(TEST, v, 0, false)], ..PLAIN });
    assert_eq!([1, 2, 256, 257, 258, u32::MAX].map(by), ["10.0", "11.0", "1.0", "10.0", "11.0", "1.0"]);
    let at = |v| glyphs_by(&spec, "a", Try { features: &[(TEST, 1, 0, true)], ranges: &[(TEST, 0, 1, v)], ..PLAIN });
    assert_eq!([2, 256, 258].map(at), ["11.0", "1.0", "11.0"]);
}

/// いつも当てる feature は、求めなくても、値が 0 でも当てる。段は、同じ名前を求めていればその段。
#[test]
fn required_features_always_apply() {
    let script = Script { tag: *b"DFLT", default: Some(lang(Some(1), &[0])), langs: Vec::new() };
    let lookups = vec![single(&[(1, 10), (11, 12)]), single(&[(1, 11), (10, 13)])];
    let spec = table(vec![script], &[(TEST, vec![0]), (*b"need", vec![1])], lookups);
    let by = |features: &[([u8; 4], u32, u32, bool)]| glyphs_by(&spec, "a", Try { features, ..PLAIN });
    assert_eq!(by(&[]), "11.0");
    assert_eq!(by(&[(TEST, 1, 0, false)]), "13.0");
    assert_eq!(by(&[(TEST, 1, 1, false)]), "12.0");
    assert_eq!(by(&[(TEST, 1, 1, false), (*b"need", 1, 1, false)]), "13.0");
    assert_eq!(by(&[(TEST, 1, 1, false), (*b"need", 0, 1, false)]), "12.0");
}

/// 同じ名前が書体の言語の系に 2 度あれば前のもの、求めに 2 度あれば後のものの値。段は初めのもの（値は `hb-shape` 15.2.0 と同じ）。
#[test]
fn repeated_names() {
    let script = Script { tag: *b"DFLT", default: Some(lang(None, &[1, 0])), langs: Vec::new() };
    let spec = table(vec![script], &[(TEST, vec![0]), (TEST, vec![1])], marked(2));
    assert_eq!(glyphs(&spec, "a"), "11.0");
    let by = |v: [u32; 2]| glyphs_by(&spec, "a", Try { features: &v.map(|v| (TEST, v, 0, false)), ..PLAIN });
    assert_eq!((by([1, 0]), by([0, 1])), ("1.0".into(), "11.0".into()));
    // 段 0 の `rvrn` が a を b にしてから、段 1 の合字が当たる
    let join = Lookup::new(4, vec![Sub::Ligatures(vec![(2, vec![(20, vec![2])])])]);
    let gsub = LayoutSpec::simple(&[(*b"liga", vec![0]), (*b"rvrn", vec![1])], vec![join, single(&[(1, 2)])]);
    let spec = Spec { gsub: Some(gsub), ..Spec::default() };
    let asked = [(*b"liga", 1, 1, false), (*b"rvrn", 1, 0, false), (*b"rvrn", 1, 1, false)];
    assert_eq!([2, 3].map(|n| glyphs_by(&spec, "ab", Try { features: &asked[..n], ..PLAIN })), ["20.0", "20.0"]);
    // 印の扱いも初めのもの。範囲だけの求めは、全体の値を写せば、範囲の外が変わらない
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let ask = |value, ranged, keep| FontFeature {
        tag: Tag(TEST),
        value,
        stage: 0,
        ranged,
        keep_zwj: keep,
        keep_zwnj: !keep,
        within: false,
    };
    for keep in [false, true] {
        let all = wanted(&budget, &[ask(1, false, keep), ask(2, true, !keep)]).unwrap();
        assert_eq!(all.as_slice().iter().map(|w| w.feature).collect::<Vec<_>>(), [ask(2, true, keep)]);
    }
    let ranges = [(TEST, 0, 1, 0)];
    let asked = [(TEST, 1, 0, false), (TEST, 1, 0, true)];
    let spec = layout_of(vec![single(&[(1, 10)])]);
    assert_eq!(glyphs_by(&spec, "aa", Try { features: &asked, ranges: &ranges, ..PLAIN }), "1.0 10.1");
}

/// 字の範囲の feature：範囲の中はその値、外は全体の値。合字は 1 つ目の字、型 3 は値で選ぶ。
#[test]
fn ranged_features() {
    let lookups = vec![
        Lookup::new(3, vec![Sub::Lists(vec![(1, vec![10, 11, 12])])]),
        Lookup::new(4, vec![Sub::Ligatures(vec![(2, vec![(13, vec![2])])])]),
    ];
    let spec = Spec { gsub: Some(LayoutSpec::simple(&[(TEST, vec![0, 1])], lookups)), ..Spec::default() };
    let by = |v: u32, ranges: &[(u32, u32, u32)], text: &str| {
        let ranges: Vec<_> = ranges.iter().map(|r| (TEST, r.0, r.1, r.2)).collect();
        glyphs_by(&spec, text, Try { features: &[(TEST, v, 0, true)], ranges: &ranges, ..PLAIN })
    };
    assert_eq!(by(0, &[(1, 2, 1), (2, 4, 3)], "aaaaa"), "1.0 10.1 12.2 12.3 1.4");
    assert_eq!(by(2, &[(1, 2, 0)], "aaa"), "11.0 1.1 11.2");
    assert_eq!(by(0, &[(0, 1, 1)], "bbbb"), "2.0 2.1 2.2 2.3");
    assert_eq!(by(0, &[(1, 3, 1)], "bbbb"), "2.0 13.1 2.3");
}

/// 1 つの lookup を 2 つの feature が指すとき、値は名前の順で初めの 0 でないもの。
#[test]
fn shared_lookups_take_the_first_value() {
    let lookups = vec![Lookup::new(3, vec![Sub::Lists(vec![(1, vec![10, 11, 12])])])];
    let features = [(*b"aaaa", vec![0]), (*b"bbbb", vec![0])];
    let spec = Spec { gsub: Some(LayoutSpec::simple(&features, lookups)), ..Spec::default() };
    let by =
        |a, b| glyphs_by(&spec, "a", Try { features: &[(*b"aaaa", a, 0, false), (*b"bbbb", b, 0, false)], ..PLAIN });
    assert_eq!([by(2, 1), by(0, 3), by(0, 0)], ["11.0", "12.0", "1.0"]);
}

/// 可変の条件：端を含む範囲に全部入る、初めの行の差し替え。
#[test]
fn feature_variations() {
    let mut gsub = LayoutSpec::simple(&[(TEST, vec![0]), (*b"zzzz", vec![])], marked(4));
    gsub.variations = vec![
        VariationRow { conditions: vec![(0, 100, 200), (1, -5, 5)], swaps: vec![(0, vec![1])] },
        VariationRow { conditions: vec![(0, 150, 300)], swaps: vec![(1, vec![3])] },
        VariationRow { conditions: vec![(0, 201, 400)], swaps: vec![(0, vec![2])] },
    ];
    let spec = Spec { gsub: Some(gsub), ..Spec::default() };
    let by = |coords: &[i16]| glyphs_by(&spec, "a", Try { coords, ..PLAIN });
    assert_eq!([by(&[]), by(&[99, 0]), by(&[100, 0]), by(&[200, 5])], ["10.0", "10.0", "11.0", "11.0"]);
    // 1 行目の 2 つ目の条件を外れれば 2 行目。`test` を差し替えない行でも、そこで決まる
    assert_eq!([by(&[200, 6]), by(&[300, 0]), by(&[301, 0]), by(&[401, 0])], ["10.0", "10.0", "12.0", "10.0"]);
}

/// 頭打ちを超える計画は、lookup を 1 つも当てない（求めと書体だけで決まり、字の数には依らない）。
#[test]
fn too_complex_plans_apply_nothing() {
    let spec = |features: usize| {
        let list: Vec<([u8; 4], Vec<u16>)> = (0..features)
            .map(|k| {
                let k = u8::try_from(k).unwrap();
                ([b'a', b'a', b'0' + k / 10, b'0' + k % 10], vec![0; 1000])
            })
            .collect();
        Spec { gsub: Some(LayoutSpec::simple(&list, marked(1))), ..Spec::default() }
    };
    let ask: Vec<([u8; 4], u32, u32, bool)> =
        (0..40u8).map(|k| ([b'a', b'a', b'0' + k / 10, b'0' + k % 10], 1, 0, false)).collect();
    let by = |n, text: &str| shape(&spec(n), text, Try { features: &ask, ..PLAIN });
    let (out, seen) = by(10, "a");
    assert_eq!((out.first().unwrap().glyph, seen.complex), (10, false));
    for text in ["a", "aaaaaaaa"] {
        let (out, seen) = by(40, text);
        assert!(out.iter().all(|g| g.glyph == 1) && seen.complex && !seen.exhausted);
    }
}

/// 頭打ちを超える計画では、`kern` 表も当てない（GPOS に `kern` があるかを見終えていない）。
#[test]
fn too_complex_plans_do_not_kern() {
    let spec = |lookups: usize| {
        let gsub = LayoutSpec::simple(&[(TEST, vec![0; lookups])], marked(1));
        let gpos = LayoutSpec::simple(&[(*b"kern", vec![])], vec![]);
        let kern = vec![(1, KernPairs::Sorted(vec![(2, 2, -100)]))];
        Spec { gsub: Some(gsub), gpos: Some(gpos), kern, ..Spec::default() }
    };
    let by = Try { features: &[(TEST, 1, 0, false), (*b"kern", 1, 0, false)], ..PLAIN };
    // 言語の系の feature 2 つと、lookup 16,382 個で、ちょうど計画の歩数の頭打ち
    for (lookups, complex) in [(10, false), (16_382, false), (16_383, true), (20_000, true)] {
        let (out, seen) = shape(&spec(lookups), "bb", by);
        assert_eq!((out.iter().map(|g| g.advance[0]).collect::<Vec<_>>(), seen.complex), (vec![506, 506], complex));
    }
    // GPOS がなければ、頭打ちの内では当てる
    let (out, _) = shape(&Spec { gpos: None, ..spec(10) }, "bb", by);
    assert_eq!(out.iter().map(|g| g.advance[0]).collect::<Vec<_>>(), [456, 456]);
}
