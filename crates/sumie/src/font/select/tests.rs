//! 書体の選び方の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects
)]

use std::sync::Arc;

use sumie_testkit::font_gen::{FontBuilder, Os2, english, fvar, name, named_font, os2, utf16};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::set::{FontKey, FontSource};
use crate::limits::FontLimits;

fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

fn set(fonts: &[FontBuilder]) -> FontSet {
    let sources: Vec<_> =
        fonts.iter().map(|f| FontSource { key: FontKey([0; 32]), data: Arc::new(f.build()) }).collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    assert_eq!(set.faces().len(), fonts.len());
    set
}

fn want(weight: i32, stretch: f64, lean: Lean) -> Want {
    Want { weight: weight * ONE, stretch: (stretch * 65536.0) as i32, lean }
}

/// 太さ `weight` の立体・ふつうの幅。
fn upright(weight: i32) -> Want {
    want(weight, 100.0, Lean::Upright)
}

/// 名前 `family` で `want` を求めたときの書体。
fn choose(set: &FontSet, family: &str, want: &Want) -> Option<u32> {
    let b = budget();
    let hit = Hit::of(set, &b, family.as_bytes()).unwrap()?;
    best(set, &b, hit.place(set, want), want, |_, _| Ok(true)).unwrap().map(|f| f.0)
}

fn weighted(weight: u16) -> FontBuilder {
    named_font("Alpha", &format!("W{weight}"), weight)
}

fn wide(weight: u16, class: u16) -> FontBuilder {
    weighted(weight).table(b"OS/2", os2(&Os2 { weight, width: class, ..Os2::default() }))
}

const UNIT: i32 = 1 << 16;

fn variable(axes: &[([u8; 4], [f64; 3])]) -> FontBuilder {
    let axes: Vec<_> = axes.iter().map(|(t, r)| (*t, r.map(|v| (v * 65536.0) as i32))).collect();
    weighted(400).table(b"fvar", fvar(&axes, &[]))
}

/// 太さの照合の順（CSS Fonts 4 §5.2 の段）。
#[test]
fn weights_follow_css() {
    let weights = [100u16, 300, 400, 500, 600, 900];
    let all = set(&weights.map(weighted));
    let some = |have: &[u16], w: i32| {
        let s = set(&have.iter().map(|&w| weighted(w)).collect::<Vec<_>>());
        have[choose(&s, "Alpha", &upright(w)).unwrap() as usize]
    };
    for (w, k) in [(1, 0), (100, 0), (299, 0), (300, 1), (350, 1), (400, 2), (450, 3), (500, 3), (501, 4), (700, 5)] {
        assert_eq!(choose(&all, "Alpha", &upright(w)), Some(k), "{w}");
    }
    // 400〜500 は 500 まで → 細い方 → 太い方
    assert_eq!(some(&[300, 500, 600], 400), 500);
    assert_eq!(some(&[100, 300, 600], 400), 300);
    assert_eq!(some(&[600, 900], 400), 600);
    assert_eq!(some(&[300, 400, 600], 500), 400);
    // 400 未満は細い方 → 太い方、500 を超えれば太い方 → 細い方
    assert_eq!(some(&[100, 400], 300), 100);
    assert_eq!(some(&[400, 900], 300), 400);
    assert_eq!(some(&[500, 900], 600), 900);
    assert_eq!(some(&[300, 500], 600), 500);
}

/// 幅 → 傾き → 太さの順に効く。幅は、100% 以下なら狭い方から、超えれば広い方から。
#[test]
fn width_goes_before_slope_and_weight() {
    // 0：ふつうの幅の立体 400、1：狭い 700、2：広い 900、3：ふつうの幅の斜体 100
    let italic = named_font("Alpha", "Italic", 100);
    let s = set(&[wide(400, 5), wide(700, 3), wide(900, 7), italic]);
    let at = |w, stretch, lean| choose(&s, "Alpha", &want(w, stretch, lean));
    assert_eq!(at(900, 100.0, Lean::Upright), Some(0));
    assert_eq!(at(400, 100.0, Lean::Forward), Some(3));
    assert_eq!(at(900, 100.0, Lean::Backward), Some(3));
    assert_eq!(at(400, 75.0, Lean::Forward), Some(1));
    // 87.5% は、狭い 75% が先。50% も、それより狭いものがないので 75%
    assert_eq!((at(400, 87.5, Lean::Upright), at(400, 50.0, Lean::Upright)), (Some(1), Some(1)));
    assert_eq!((at(400, 112.5, Lean::Upright), at(400, 200.0, Lean::Upright)), (Some(2), Some(2)));
    let narrow = set(&[wide(400, 3), wide(400, 7)]);
    assert_eq!(choose(&narrow, "Alpha", &upright(400)), Some(0));
}

/// 同じ順位なら、太字の書体でない方 → 様式の名前が Regular・Italic の方 → 渡した順。
#[test]
fn ties_prefer_plain_faces() {
    // Hoefler Text のように、どれも太さ 400：飾り・太字の名前・ふつう
    let s = set(&[named_font("Alpha", "Ornaments", 400), named_font("Alpha", "Black", 400), weighted(400)]);
    assert_eq!(choose(&s, "Alpha", &upright(400)), Some(0));
    let fonts = ["Bold", "Ornaments", "Regular", "Regular"].map(|n| named_font("Alpha", n, 400));
    assert_eq!(choose(&set(&fonts), "Alpha", &upright(400)), Some(2));
    // 太字を求めても、太さの欄が同じなら太字でない方（Bangla MN：OS/2 が 400 の Bold は選ばれない）
    assert_eq!(choose(&set(&fonts), "Alpha", &upright(700)), Some(2));
}

/// 可変の書体の太さは軸の範囲で照らす。範囲に入れば、同じ太さの書体と同じに近い。幅は、軸があっても書いてある段だけを見る。
#[test]
fn variable_faces_match_by_their_ranges() {
    let s = set(&[weighted(700), variable(&[(*b"wght", [300.0, 400.0, 650.0])]), weighted(900)]);
    for (w, k) in [(100, 1), (400, 1), (650, 1), (651, 0), (700, 0), (800, 2)] {
        assert_eq!(choose(&s, "Alpha", &upright(w)), Some(k), "{w}");
    }
    let s = set(&[wide(400, 3), variable(&[(*b"wdth", [80.0, 100.0, 125.0])])]);
    for (stretch, k) in [(100.0, 1), (99.0, 0), (80.0, 0), (75.0, 0), (125.0, 1), (150.0, 1)] {
        assert_eq!(choose(&s, "Alpha", &want(400, stretch, Lean::Upright)), Some(k), "{stretch}");
    }
    // 幅の軸を持つ立体と、持たない斜体（macOS の画面の書体の形）：狭い斜体を求めれば斜体
    let italic = named_font("Alpha", "Italic", 400);
    let s = set(&[variable(&[(*b"wdth", [30.0, 100.0, 150.0])]), italic]);
    assert_eq!(choose(&s, "Alpha", &want(400, 75.0, Lean::Forward)), Some(1));
    assert_eq!(choose(&s, "Alpha", &want(400, 75.0, Lean::Upright)), Some(0));
}

/// 名前の当て方：家の名前 → 太さまで入った家の名前 → PostScript の名前。全体の名前（ID 4）では当てない。
#[test]
fn names_are_tried_by_kind() {
    let heavy = name(&[
        english(16, "Alpha"),
        english(1, "Alpha Medium"),
        english(4, "Alpha Medium Full"),
        english(6, "Alpha-Medium"),
        (3, 1, 0x411, 16, utf16("アルファ")),
    ]);
    // 1 番の PostScript の名前は、2 番の家の名前と同じ
    let beta = name(&[english(1, "Beta"), english(6, "Gamma")]);
    let s = set(&[
        weighted(400),
        weighted(500).table(b"name", heavy),
        weighted(400).table(b"name", beta),
        named_font("Gamma", "Regular", 400),
    ]);
    let at = |n: &str| choose(&s, n, &upright(500));
    assert_eq!(
        (at("alpha"), at("アルファ"), at("ALPHA MEDIUM"), at("alpha-medium")),
        (Some(1), Some(1), Some(1), Some(1))
    );
    assert_eq!((at("gamma"), at("Beta")), (Some(3), Some(2)));
    assert_eq!((at("Alpha Medium Full"), at(""), at("Alpha ")), (None, None, None));
    // 太さまで入った家の名前では、その家の中だけで照らす
    assert_eq!(choose(&s, "Alpha Medium", &upright(400)), Some(1));
}

/// PostScript の名前で当たった書体は、求めた太字・斜体・狭い幅・広い幅を満たさないときだけ、同じ家から選び直す。
#[test]
fn postscript_names_are_reselected_only_when_needed() {
    // 0：W400、1：W700、2：斜体、3：狭い、4：広い、5：W100
    let named = |style: &str, os2_value: Os2| named_font("Alpha", style, 400).table(b"OS/2", os2(&os2_value));
    let s = set(&[
        weighted(400),
        weighted(700),
        named("Italic", Os2::default()),
        named("Narrow", Os2 { width: 3, ..Os2::default() }),
        named("Wide", Os2 { width: 7, ..Os2::default() }),
        weighted(100),
    ]);
    let at = |n: &str, w: Want| choose(&s, n, &w);
    // 満たせば、太さや幅が違ってもそのまま
    assert_eq!(at("Alpha-W100", upright(400)), Some(5));
    assert_eq!(at("Alpha-W700", upright(100)), Some(1));
    assert_eq!(at("Alpha-W400", upright(599)), Some(0));
    assert_eq!(at("Alpha-Italic", upright(400)), Some(2));
    assert_eq!(at("Alpha-Narrow", upright(400)), Some(3));
    assert_eq!(at("Alpha-Narrow", want(400, 99.0, Lean::Upright)), Some(3));
    // 満たさなければ、家から
    assert_eq!(at("Alpha-W100", upright(600)), Some(1));
    assert_eq!(at("Alpha-W100", want(400, 100.0, Lean::Forward)), Some(2));
    assert_eq!(at("Alpha-W400", want(400, 99.0, Lean::Upright)), Some(3));
    assert_eq!(at("Alpha-Narrow", want(400, 101.0, Lean::Upright)), Some(4));
    // 家の名前のない書体は、満たさなくてもそのまま
    let alone = set(&[weighted(400).table(b"name", name(&[english(6, "Alone")])), weighted(700)]);
    assert_eq!(choose(&alone, "Alone", &upright(700)), Some(0));
}

/// PostScript の名前で当てた可変の書体は、軸を当てる前の姿で見る（`STIXTwoText-Italic` に太字の立体を求めれば、同じ家の立体）。
#[test]
fn postscript_names_point_at_the_default_instance() {
    let of = |style: &str, axes: &[([u8; 4], [f64; 3])]| {
        let records = [english(1, "Alpha"), english(2, style), english(6, &format!("Alpha-{style}"))];
        variable(axes).table(b"name", name(&records))
    };
    let axes = [(*b"wght", [400.0, 400.0, 700.0]), (*b"wdth", [75.0, 100.0, 125.0])];
    let s = set(&[of("Regular", &axes), of("Italic", &axes)]);
    let at = |n: &str, w: Want| choose(&s, n, &w);
    assert_eq!((at("Alpha-Italic", upright(400)), at("Alpha-Italic", upright(599))), (Some(1), Some(1)));
    assert_eq!(
        (at("Alpha-Italic", upright(700)), at("Alpha-Italic", want(700, 100.0, Lean::Forward))),
        (Some(0), Some(1))
    );
    // 幅も同じ。立体の名前に傾きを求めても、傾きの軸でなく家の斜体を先に使う
    assert_eq!(
        (at("Alpha-Italic", want(400, 80.0, Lean::Upright)), at("Alpha-Italic", want(400, 120.0, Lean::Upright))),
        (Some(0), Some(0))
    );
    let leaning = set(&[of("Regular", &[(*b"slnt", [-10.0, 0.0, 0.0])]), of("Italic", &axes)]);
    assert_eq!(choose(&leaning, "Alpha-Regular", &want(400, 100.0, Lean::Forward)), Some(0));
    assert_eq!(choose(&leaning, "Alpha-Regular", &want(700, 100.0, Lean::Forward)), Some(1));
}

/// 太字の書体と斜体の書体の見分け方：印か太さ 600 以上。14 書体は PostScript の名前の表が先（旗も太さも見ない）。
#[test]
fn bold_and_sloped_faces() {
    let style = |f: FontBuilder, w: &Want| {
        let s = set(&[f]);
        face_style(&s.record(FaceNo(0)).unwrap().metrics, w)
    };
    let mark = |f: FontBuilder| {
        let s = style(f, &upright(400));
        (s.bold, s.sloped)
    };
    assert_eq!(mark(weighted(599)), (false, false));
    assert_eq!(mark(weighted(600)), (true, false));
    assert_eq!(mark(named_font("Alpha", "Heavy Oblique", 400)), (true, true));
    let flags = Os2 { selection: 0x21, ..Os2::default() };
    assert_eq!(mark(weighted(400).table(b"OS/2", os2(&flags))), (true, true));
    // 全体の名前と PostScript の名前の中の Bold は見ない
    let rounded = name(&[english(1, "Rounded MT"), english(4, "Rounded MT Bold"), english(6, "RoundedMTBold")]);
    assert_eq!(mark(weighted(400).table(b"name", rounded)), (false, false));
    let (mut on, mut off) = (0, 0);
    for (n, e) in EXCEPTIONS {
        let ps = core::str::from_utf8(n).unwrap();
        let named = |flags: Os2, ps: &str| {
            weighted(400).table(b"name", name(&[english(1, "X"), english(6, ps)])).table(b"OS/2", os2(&flags))
        };
        let (plain, flagged) = (mark(named(Os2::default(), ps)), mark(named(flags_all(), ps)));
        match e {
            Exception::Bold => assert_eq!((plain, flagged), ((true, false), (true, true)), "{ps}"),
            Exception::NotBold => assert_eq!((plain, flagged), ((false, false), (false, true)), "{ps}"),
            Exception::NotSloped => assert_eq!((plain, flagged), ((false, false), (true, false)), "{ps}"),
            Exception::None => panic!("{ps}"),
        }
        // 名前は大文字と小文字を区別しない。頭が同じだけの名前は別の書体
        assert_eq!(mark(named(Os2::default(), &ps.to_lowercase())), plain, "{ps}");
        assert_eq!(mark(named(Os2::default(), &format!("{ps}x"))), (false, false), "{ps}");
        on += usize::from(e == Exception::Bold);
        off += usize::from(e != Exception::Bold);
    }
    assert_eq!((on, off), (10, 4));
}

fn flags_all() -> Os2 {
    Os2 { selection: 0x21, ..Os2::default() }
}

/// 可変の書体：届く太さ・届いたか・太字の書体か。目盛りの違う `wght`（Skia）は 4 段で、CSS Fonts の照合の順に選ぶ（Chrome で測った答え）。
#[test]
fn variable_styles() {
    let one = |axes: &[([u8; 4], [f64; 3])]| set(&[variable(axes)]);
    let of = |s: &FontSet, w: &Want| face_style(&s.record(FaceNo(0)).unwrap().metrics, w);
    let s = one(&[(*b"wght", [300.0, 400.0, 700.0])]);
    for (w, weight, reached, bold) in [
        (100, 300, false, false),
        (300, 300, true, false),
        (550, 550, true, false),
        (600, 600, true, true),
        (900, 700, false, true),
    ] {
        let x = of(&s, &upright(w));
        assert_eq!((x.weight, x.reached, x.bold), (weight * UNIT, reached, bold), "{w}");
    }
    let skia = one(&[(*b"wght", [0.48, 1.0, 3.2]), (*b"wdth", [0.62, 1.0, 1.3])]);
    for (w, normal, other) in [
        (100, 300, 300),
        (300, 300, 300),
        (399, 300, 300),
        (400, 400, 400),
        (500, 400, 400),
        (501, 700, 900),
        (600, 700, 900),
        (700, 700, 900),
        (701, 900, 900),
        (900, 900, 900),
        (1000, 900, 900),
    ] {
        // 狭い段と広い段に太字はない
        for (stretch, step) in [(100.0, normal), (75.0, other), (99.0, other), (101.0, other)] {
            let x = of(&skia, &want(w, stretch, Lean::Upright));
            assert_eq!((x.weight, x.reached), (step * UNIT, (300..=900).contains(&w)), "{w} {stretch}");
        }
    }
    // 目盛りが CSS かの境：1〜1000 はそのまま、少しでも外に出れば段
    for (min, max, css) in [(1.0, 1000.0, true), (0.5, 1000.0, false), (1.0, 1000.5, false), (100.0, 1001.0, false)] {
        let x = of(&one(&[(*b"wght", [min, 400.0, max])]), &upright(500));
        assert_eq!(x.weight, if css { 500 } else { 400 } * UNIT, "{min}〜{max}");
    }
    // 傾きの軸：持つか、求めた向きへ傾くか
    let lean = |axes: &[([u8; 4], [f64; 3])]| {
        let s = one(axes);
        let at = |l| of(&s, &want(400, 100.0, l)).slants;
        assert!(!at(Lean::Upright));
        (of(&s, &upright(400)).slant_axis, at(Lean::Italic), at(Lean::Forward), at(Lean::Backward))
    };
    assert_eq!(lean(&[(*b"wght", [1.0, 400.0, 1000.0])]), (false, false, false, false));
    assert_eq!(lean(&[(*b"slnt", [-10.0, 0.0, 0.0])]), (true, true, true, false));
    assert_eq!(lean(&[(*b"slnt", [0.0, 0.0, 10.0])]), (true, false, false, true));
    // `ital` の軸を動かすのは `italic` だけ（Chrome と同じ）
    assert_eq!(lean(&[(*b"ital", [0.0, 0.0, 1.0])]), (true, true, false, false));
    // 1 に届かない `ital` は動かない（軸の値を作る `axes` と同じ）
    assert_eq!(lean(&[(*b"ital", [0.0, 0.0, 0.5])]), (true, false, false, false));
}

/// 求める値の写し：範囲の外は端に、`oblique 0deg` は立体に。
#[test]
fn wants_are_fixed_point() {
    let of = |weight, stretch, slope| {
        Want::of(&FontSpec {
            families: Families { names: &[], ends: &[] },
            weight,
            stretch,
            slope,
            size: 16.0,
            optical: true,
            variations: &[],
            language: None,
        })
    };
    assert_eq!(of(400.0, 100.0, Slope::Normal), upright(400));
    assert_eq!(of(0.0, 100.0, Slope::Oblique(0.0)), upright(1));
    assert_eq!(of(1e300, 87.5, Slope::Italic), want(1000, 87.5, Lean::Italic));
    assert_eq!(of(500.5, 1e300, Slope::Oblique(-0.1)).lean, Lean::Backward);
    assert_eq!(of(500.5, 1e300, Slope::Oblique(90.0)).weight, 500 * ONE + ONE / 2);
}

/// 総称の名前（Chrome と同じ）：大文字と小文字は区別しない。`system-ui` と `BlinkMacSystemFont` は引用符つきでも効き、
/// `BlinkMacSystemFont` だけは大文字と小文字を区別する。
#[test]
fn generic_names() {
    use Generic::{Cursive, Fantasy, Math, Monospace, SansSerif, Serif, SystemUi};
    for (n, quoted, want) in [
        ("serif", false, Some(Serif)),
        ("Sans-Serif", false, Some(SansSerif)),
        ("CURSIVE", false, Some(Cursive)),
        ("fantasy", false, Some(Fantasy)),
        ("monospace", false, Some(Monospace)),
        ("SYSTEM-UI", false, Some(SystemUi)),
        ("system-ui", true, Some(SystemUi)),
        ("SYSTEM-ui", true, Some(SystemUi)),
        ("BlinkMacSystemFont", false, Some(SystemUi)),
        ("BlinkMacSystemFont", true, Some(SystemUi)),
        ("blinkmacsystemfont", false, None),
        ("BLINKMACSYSTEMFONT", true, None),
        ("serif", true, None),
        ("-apple-system", false, None),
        ("ui-serif", false, None),
        ("Math", false, Some(Math)),
        ("math", true, None),
        ("emoji", false, None),
        ("sans serif", false, None),
        ("", false, None),
    ] {
        assert_eq!(generic(n.as_bytes(), quoted), want, "{n:?} {quoted}");
    }
}

/// 名前の並びを組む：語は空白 1 つでつなぎ、引用符つきの名前はそのまま、総称は並びに置き換える。
#[test]
fn family_names_are_joined() {
    let b = budget();
    let serif = FamilyNames::of(&b, &["Times", "ヒラギノ明朝"]).unwrap();
    let mut f = FamilyNames::new(&b);
    f.add_words([&b"Avenir"[..], b"Next"].into_iter()).unwrap();
    f.add(b"Avenir   Next").unwrap();
    f.add_all(serif.families()).unwrap();
    f.add_all(FamilyNames::new(&b).families()).unwrap();
    f.add_words(core::iter::empty()).unwrap();
    let all = f.families();
    let got: Vec<_> = (0..all.ends.len()).map(|i| core::str::from_utf8(all.get(i).unwrap()).unwrap()).collect();
    assert_eq!(got, ["Avenir Next", "Avenir   Next", "Times", "ヒラギノ明朝", ""]);
}

/// 同じ家の書体が 4,096 個あっても作れて、1 度の照合は書体の数だけ払う。
#[test]
fn many_faces_of_one_family() {
    let data = Arc::new(weighted(400).build());
    let last = Arc::new(weighted(500).build());
    let source = |d: &Arc<Vec<u8>>| FontSource { key: FontKey([0; 32]), data: d.clone() };
    let mut sources: Vec<_> = (0..4095).map(|_| source(&data)).collect();
    sources.push(source(&last));
    let s = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    assert_eq!(s.faces().len(), 4096);
    let b = budget();
    let hit = Hit::of(&s, &b, b"Alpha").unwrap().unwrap();
    let before = b.work();
    let w = upright(500);
    assert_eq!(best(&s, &b, hit.place(&s, &w), &w, |_, _| Ok(true)).unwrap(), Some(FaceNo(4095)));
    assert_eq!(b.work() - before, 4096 * cost::MATCH_FACE);
}
