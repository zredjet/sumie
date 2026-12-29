//! 組版の通し（M5 の単位 H）の、種つきの試験・中止・小さいスタック・手間の比例の試験。確かめの中身は `sumie::fuzzing::shape_texts`。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use sumie::fuzzing::{Check, FontQuery, FontSlope, ItemSpan, ItemValues, ShapeOutcome, shape_texts_with};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::SelectSlope;
use sumie_testkit::font_gen::item::{ItemCase, ItemCaseSpan, char_font};
use sumie_testkit::font_gen::ot::{LayoutSpec, Lookup, Script, Spec, Sub, Value};
use sumie_testkit::font_gen::shape::{ShapeCase, ShapeValues, shape_case, shape_seeds};
use sumie_testkit::stack::on_small_stack;

fn font_set(files: &[Vec<u8>]) -> FontSet {
    let sources: Vec<_> =
        (0u8..).zip(files).map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) }).collect();
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap()
}

/// 試しの組を、集まりと一緒に回す（測りの中では、試験の側は確保しない）。
fn run(set: &FontSet, case: &ShapeCase, cancel: &dyn Cancel) -> (ShapeOutcome, Heap) {
    let spans: Vec<ItemSpan<'_>> = case
        .item
        .spans
        .iter()
        .zip(&case.values)
        .map(|(s, v)| ItemSpan {
            font: FontQuery {
                families: &s.families,
                weight: s.weight,
                stretch: s.stretch(),
                slope: match s.slope {
                    SelectSlope::Normal => FontSlope::Normal,
                    SelectSlope::Italic => FontSlope::Italic,
                    SelectSlope::Oblique(a) => FontSlope::Oblique(a),
                },
                language: s.language,
                text: &s.text,
            },
            caps: s.caps,
            trim: s.trim,
            features: s.features,
            proportional: s.proportional,
            spacing: s.spacing,
            axes: s.axes,
            synthesis: s.synthesis,
            placed: &s.placed,
            apart: &s.apart,
            turned: &s.turned,
            seams: &s.seams,
            values: ItemValues {
                size: v.size,
                word_spacing: v.word_spacing,
                variants: v.variants,
                kerning: v.kerning,
                rendering: v.rendering,
                fixed_optical: v.fixed_optical,
                adjust: v.adjust,
            },
        })
        .collect();
    let style = StyleDefaults {
        fallback: &case.item.fallback,
        fallback_ja: &case.item.languages[0],
        fallback_zh_hans: &case.item.languages[1],
        fallback_zh_hant: &case.item.languages[2],
        fallback_ko: &case.item.languages[3],
        ..StyleDefaults::USVG
    };
    measure(|| shape_texts_with(set, &style, &spans, cancel))
}

/// 数えた確保 = ヒープの確保、返し忘れなし。
fn check(what: &str, out: &ShapeOutcome, heap: &Heap) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn bytes(rng: &mut ChaCha, most: u64) -> Vec<u8> {
    (0..rng.range(60, most)).map(|_| rng.next_u32() as u8).collect()
}

/// 1 件を回して確かめる（崩れたら、組を出して落とす）。
fn check_case(what: &str, set: &FontSet, case: &ShapeCase) -> ShapeOutcome {
    let (out, heap) = run(set, case, &Never);
    if out.check != Check::Ok || out.ahead != 0 {
        eprintln!("{} 書体 {out:?}", set.faces().len());
        for (s, v) in case.item.spans.iter().zip(&case.values) {
            let text: Vec<String> = s.text.iter().map(|&c| format!("{:X}", u32::from(c))).collect();
            eprintln!("{:?} {} {:?} {v:?} {}", s.families, s.caps, s.features, text.join(" "));
        }
    }
    check(what, &out, &heap);
    // 後ろの字形（出力に残らないものも）にちょうど重なって付くこともありうるが、ここの種の組にはない
    assert_eq!(out.ahead, 0, "{what}：付いていない字形の `trak` の回数が、前の字形の数より多い");
    out
}

/// ファズで落ちた入力（`fuzz/fuzz_targets/shape.rs` と同じ読み方）：大文字にすると落ちる記号が並びの頭に来る形、字母に分かれる音節 1 字が頭打ちまで
/// 増える形、1 字ずつ組む書体で、字ごとの頭打ちの和が全体の 1 度の頭打ちを超える形、値の組の境のある区切りが、合字で丸ごと後ろの書体へ移る形。
#[test]
fn inputs_found_by_fuzzing_keep_the_rules() {
    let found: [&[u8]; 4] = [
        include_bytes!("data/shape_found_1.bin"),
        include_bytes!("data/shape_found_2.bin"),
        include_bytes!("data/shape_found_3.bin"),
        include_bytes!("data/shape_found_4.bin"),
    ];
    let seen = found.map(|data| {
        let case = shape_case(data);
        let o = check_case("ファズの入力", &font_set(&case.item.files), &case);
        (o.runs, o.glyphs, o.capped)
    });
    assert_eq!(seen, [(5, 18, 0), (17, 1_116, 1), (22, 24_247, 14), (2, 31, 0)]);
}

fn many(seed: u64) -> ([usize; 7], u64, u64) {
    let mut rng = ChaCha::from_u64(seed);
    let (mut all, mut work, mut digest) = ([0; 7], 0, 0u64);
    for k in 0..1_000 {
        let case = shape_case(&bytes(&mut rng, 600));
        let o = check_case(&format!("{k} 件目"), &font_set(&case.item.files), &case);
        for (sum, n) in all.iter_mut().zip([o.chars, o.runs, o.glyphs, o.capped, o.backward, o.missing, o.shifted]) {
            *sum += n;
        }
        work += o.work;
        digest = digest.rotate_left(5) ^ o.digest;
    }
    (all, digest, work)
}

/// 書体の集まりと文の種つきの組。答えの数を凍らせる：字・並び・字形・頭打ちの並び・右から左の並び・足りない字・ずらした字形、並びと字形の
/// すべての欄のダイジェスト（値が動いたら変わる）、手間（払いの抜けを見つける。`cost` の式を直したときだけ変わる）。
#[test]
fn texts_keep_the_rules_1() {
    assert_eq!(
        many(0x5eed_0a51),
        ([38_270, 12_832, 68_611, 388, 5_024, 8_572, 10_984], 5_846_764_328_320_664_247, 153_278_277)
    );
}

#[test]
fn texts_keep_the_rules_2() {
    assert_eq!(
        many(0x5eed_0a61),
        ([40_253, 13_345, 62_667, 400, 5_261, 9_115, 7_621], 8_754_831_770_117_146_622, 156_432_164)
    );
}

fn seeds_dir() -> String {
    format!("{}/../../fuzz/seeds/shape", env!("CARGO_MANIFEST_DIR"))
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）で、確かめが通り、答えのダイジェストも動かない。書き直すのは `write_shape_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    let (mut glyphs, mut digest) = (0, 0u64);
    for (name, data) in shape_seeds() {
        let file = std::fs::read(format!("{}/{name}", seeds_dir())).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert!(file == data, "{name}");
        let case = shape_case(&data);
        let o = check_case(&name, &font_set(&case.item.files), &case);
        glyphs += o.glyphs;
        digest = digest.rotate_left(5) ^ o.digest;
    }
    assert_eq!((glyphs, digest), (1_426, 7_174_373_541_073_974_228));
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_shape_seeds() {
    std::fs::create_dir_all(seeds_dir()).unwrap();
    for (name, data) in shape_seeds() {
        std::fs::write(format!("{}/{name}", seeds_dir()), data).unwrap();
    }
}

/// 組版の表を持つ書体 2 つと、`unit` をくり返した `n` 字の文。
fn long_case(unit: &str, n: usize) -> (FontSet, ShapeCase) {
    let span = ItemCaseSpan {
        families: vec![("Alpha", false)],
        weight: 400.0,
        slope: SelectSlope::Normal,
        language: "",
        caps: 0,
        trim: 0,
        features: &[],
        proportional: false,
        spacing: 0.0,
        axes: &[],
        synthesis: [true; 3],
        text: unit.chars().cycle().take(n).collect(),
        placed: vec![],
        apart: vec![],
        turned: vec![],
        seams: vec![],
    };
    // f 1・i 2・記号 3・4、合字 `fi` と、`f` の対のカーニング
    let ligature = Lookup::new(4, vec![Sub::Ligatures(vec![(1, vec![(5, vec![2])])])]);
    let kerning = vec![(1, vec![(1, Value::advance(-30), Value::default())])];
    let spec = Spec {
        gsub: Some(LayoutSpec::simple(&[(*b"liga", vec![0])], vec![ligature])),
        gpos: Some(LayoutSpec::simple(&[(*b"kern", vec![0])], vec![Lookup::new(2, vec![Sub::Pairs([4, 0], kerning)])])),
        ..Spec::default()
    };
    let fonts = [
        spec.tables(char_font("Alpha", "Regular", 400, "fi\u{301}\u{323}aA1⁄2 (「).")).build(),
        char_font("Beta", "Regular", 400, "fi\u{302}漢かก\u{e48}」、\u{1f1ef}\u{1f1f5}").build(),
    ];
    let item = ItemCase { fallback: vec!["Beta"], spans: vec![span], ..ItemCase::default() };
    (font_set(&fonts), ShapeCase { item, values: vec![ShapeValues::default()] })
}

/// 手間と確保の山は字の数に比例する（同じ字・合字・記号の山・書体が毎字替わる文・境をまたぐ合字・分数・書体にない空白・国旗・字母）。
#[test]
fn work_is_proportional_to_the_characters() {
    let units = [
        "f",
        "fi",
        "a漢",
        "f\u{301}\u{323}",
        "\u{301}",
        "\u{302}",
        "fi\u{302}",
        "1⁄2",
        "1⁄1",
        "a\u{2003}\u{2009}",
        "\u{1f1ef}\u{1f1f5}",
        "\u{1f1ef}",
        "(「",
        "、」「",
        "ก\u{e48}",
        "\u{200d}",
        "\u{1112}\u{1161}\u{11ab}",
        "Aa",
    ];
    for (unit, caps) in units.into_iter().flat_map(|u| [(u, 0), (u, 1)]) {
        let work = |n: usize| {
            let (set, mut case) = long_case(unit, n);
            case.item.spans[0].caps = caps;
            let (out, heap) = run(&set, &case, &Never);
            check(unit, &out, &heap);
            assert_eq!(out.chars, n);
            (out.work, out.counted_peak)
        };
        let (small, large) = (work(1_500), work(6_000));
        assert!(large.0 < small.0 * 9 / 2, "{unit} {caps}：{small:?} {large:?}");
        assert!(large.0 < 6_000 * 6_000, "{unit} {caps}：1 字あたり {}", large.0 / 6_000);
        assert!(large.1 < small.1 * 9 / 2 && large.1 < 6_000 * 1_000, "{unit}：確保の山 {small:?} {large:?}");
    }
}

/// 記号 1 字だけの `tspan` が `n` 個並ぶ文（つなぎの形を持つ書体と、位置の表のない書体）。頭の字は `first`。
fn mark_spans(first: char, mark: char, n: usize) -> (FontSet, ShapeCase) {
    let text: String = [first, mark].iter().collect();
    let base = char_font("Alpha", "Regular", 400, &text);
    let forms = [*b"fina", *b"init", *b"isol", *b"medi"];
    let lookups = (0..4u16).map(|k| Lookup::new(1, vec![Sub::Single(vec![(1, 3 + k % 2)])])).collect();
    let features: Vec<_> = (0u16..).zip(forms).map(|(k, t)| (t, vec![k])).collect();
    let mut gsub = LayoutSpec::simple(&features, lookups);
    let default = gsub.scripts[0].default.clone();
    gsub.scripts = [b"arab", b"mong"].map(|t| Script { tag: *t, default: default.clone(), langs: vec![] }).into();
    let font = Spec { gsub: Some(gsub), ..Spec::default() }.tables(base).build();
    let (_, mut case) = long_case("f", 0);
    let span = case.item.spans.remove(0);
    let texts = std::iter::once(vec![first]).chain(std::iter::repeat_with(|| vec![mark]).take(n));
    case.item.spans = texts.map(|text| ItemCaseSpan { text, ..span.clone() }).collect();
    case.values = vec![ShapeValues::default(); n + 1];
    (font_set(&[font]), case)
}

/// 計画の覚えは、feature を当てる字が範囲で決まるかも見る：ハングルの字母の字には `calt` を当てない（音節の字には当てる）。書いた `calt` のある音節の
/// 区切りと、書かない字母の区切りは、feature の組が同じで、そこだけが違う。
#[test]
fn plans_tell_jamo_from_syllables() {
    static CALT: &[([u8; 4], u32)] = &[(*b"calt", 1)];
    let base = char_font("Alpha", "Regular", 400, "\u{ac00}a\u{1100}");
    let to = Lookup::new(1, vec![Sub::Single(vec![(1, 2), (3, 2)])]);
    let mut gsub = LayoutSpec::simple(&[(*b"calt", vec![0])], vec![to]);
    let default = gsub.scripts[0].default.clone();
    gsub.scripts = [b"DFLT", b"hang"].map(|t| Script { tag: *t, default: default.clone(), langs: vec![] }).into();
    let set = font_set(&[Spec { gsub: Some(gsub), ..Spec::default() }.tables(base).build()]);
    let (_, mut case) = long_case("f", 0);
    let span = case.item.spans.remove(0);
    let spans = [
        ItemCaseSpan { text: vec!['\u{ac00}'], features: CALT, ..span.clone() },
        ItemCaseSpan { text: vec!['\u{1100}'], ..span },
    ];
    case.values = vec![ShapeValues::default(); 2];
    for order in [[0, 1], [1, 0]] {
        case.item.spans = order.map(|k| spans[k].clone()).to_vec();
        assert_eq!(check_case("音節と字母", &set, &case).runs, 2, "{order:?}");
    }
}

/// 記号 1 字だけの `tspan` がいくつ並んでも、手間は個数に比例する（つなぎの形は、区切りごとに外の 10 字までしか見ない）。
#[test]
fn work_is_proportional_to_spans_of_marks() {
    let most = if std::env::var_os("SUMIE_LARGE").is_some() { 100_000 } else { 6_000 };
    for (first, mark) in [('\u{1820}', '\u{18a9}'), ('\u{64e}', '\u{64b}'), ('a', '\u{301}'), ('\u{5b0}', '\u{5b1}')] {
        let work = |n: usize| {
            let (set, case) = mark_spans(first, mark, n);
            let (out, heap) = run(&set, &case, &Never);
            check("記号だけの tspan", &out, &heap);
            assert_eq!(out.chars, n + 1);
            println!(
                "{mark:?} {n} 個：並び {}・字形 {}・手間 {}・山 {}",
                out.runs, out.glyphs, out.work, out.counted_peak
            );
            (out.work, out.counted_peak)
        };
        let (small, large) = (work(most / 4), work(most));
        assert!(large.0 < small.0 * 9 / 2, "{mark:?}：{small:?} {large:?}");
        assert!(large.0 < most as u64 * 40_000, "{mark:?}：1 個あたり {}", large.0 / most as u64);
        assert!(large.1 < small.1 * 9 / 2, "{mark:?}：確保の山 {small:?} {large:?}");
    }
}

/// 途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn texts_survive_cancellation() {
    let (set, case) = long_case("fi\u{302}漢「(a\u{301}1⁄2", 6_000);
    let (full, _) = run(&set, &case, &Never);
    let checks = u32::try_from(full.work >> 16).unwrap();
    assert!(checks > 8, "{checks}");
    for calls in (0..checks).step_by(usize::try_from(checks / 40 + 1).unwrap()) {
        let c = AfterCalls { left: AtomicU32::new(calls) };
        let (out, heap) = run(&set, &case, &c);
        assert_eq!((out.check, out.cancelled, heap.current), (Check::Ok, true, 0), "{calls} 回で中止");
        assert!(out.work < (u64::from(calls) + 2) << 16, "{calls} 回で {} 単位まで回った", out.work);
    }
}

/// 決まった回数だけ読んだら立つ中止の印。
struct AfterCalls {
    left: AtomicU32,
}

impl Cancel for AfterCalls {
    fn cancelled(&self) -> bool {
        self.left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// 種と長い文を、128 KiB のスタックで組む。
#[test]
fn texts_on_a_small_stack() {
    let long = long_case("fi\u{302}漢「(a\u{301}1⁄2", 6_000);
    let cases = shape_seeds().into_iter().map(|(_, data)| shape_case(&data));
    let cases: Vec<_> = cases.map(|c| (font_set(&c.item.files), c)).chain([long]).collect();
    for (set, case) in cases {
        let (out, _) = on_small_stack(move || run(&set, &case, &Never));
        assert_eq!(out.check, Check::Ok);
    }
}
