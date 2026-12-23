//! 書体の選び方と代わりの書体（M5 の単位 F）の、種つきの試験・中止・小さいスタックの試験。確かめの中身は
//! `sumie::fuzzing::font_select`（覚えの有無と、別の書き方の答えとの照らし）。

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

use sumie::fuzzing::{Check, FontQuery, FontSelectOutcome, FontSlope, font_picks, font_select_with};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::{
    SelectCase, SelectQuery, SelectSlope, cmap, cmap12, fvar, named_font, select_case, select_seeds,
};
use sumie_testkit::stack::on_small_stack;

fn font_set(files: &[Vec<u8>]) -> FontSet {
    let sources: Vec<_> =
        (0u8..).zip(files).map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) }).collect();
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap()
}

/// 試しの組を、集まりと一緒に回す（測りの中では、試験の側は確保しない）。
fn run(set: &FontSet, case: &SelectCase, cancel: &dyn Cancel) -> (FontSelectOutcome, Heap) {
    let families: Vec<Vec<(&str, bool)>> = case.queries.iter().map(|q| q.families.clone()).collect();
    let queries: Vec<FontQuery<'_>> = case
        .queries
        .iter()
        .zip(&families)
        .map(|(q, families)| FontQuery {
            families,
            weight: q.weight,
            stretch: q.stretch,
            slope: match q.slope {
                SelectSlope::Normal => FontSlope::Normal,
                SelectSlope::Italic => FontSlope::Italic,
                SelectSlope::Oblique(a) => FontSlope::Oblique(a),
            },
            language: q.language,
            text: &q.text,
        })
        .collect();
    let style = StyleDefaults {
        fallback: &case.fallback,
        fallback_ja: &case.languages[0],
        fallback_zh_hans: &case.languages[1],
        fallback_zh_hant: &case.languages[2],
        fallback_ko: &case.languages[3],
        ..StyleDefaults::USVG
    };
    measure(|| font_select_with(set, &style, &queries, cancel))
}

/// 数えた確保 = ヒープの確保、返し忘れなし。
fn check(what: &str, out: &FontSelectOutcome, heap: &Heap) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn bytes(rng: &mut ChaCha, most: u64) -> Vec<u8> {
    (0..rng.range(20, most)).map(|_| rng.next_u32() as u8).collect()
}

/// 書体の集まり・並び・問いの種つきの組。どの道（代わりの書体・記号の足りないもの・基の字のないもの）も通る。
#[test]
fn selection_matches_the_plain_reading() {
    let mut rng = ChaCha::from_u64(0x5eed_0f21);
    let n = 5_000;
    let (mut picks, mut substituted, mut marks, mut base) = (0, 0, 0, 0);
    for k in 0..n {
        let case = select_case(&bytes(&mut rng, 400));
        let (out, heap) = run(&font_set(&case.files), &case, &Never);
        if out.check != Check::Ok {
            eprintln!("{:?}", SelectCase { files: vec![], ..case });
        }
        check(&format!("{k} 件目"), &out, &heap);
        picks += out.picks;
        substituted += out.substituted;
        marks += out.no_marks;
        base += out.no_base;
    }
    assert!(picks > 10 * n && substituted > n && marks > n / 5 && base > n, "{picks} {substituted} {marks} {base}");
}

/// 道具に渡す答えの印（代わりの書体か・軸で傾くか）は、取り違えない。
#[test]
fn picks_carry_their_own_flags() {
    let face = |family: &str, c: u32| {
        named_font(family, "Regular", 400).table(b"cmap", cmap(&[(3, 10, cmap12(12, &[[c, c, 1]]))]))
    };
    let slanted = face("Main", 0x41).table(b"fvar", fvar(&[(*b"slnt", [-10 << 16, 0, 0])], &[]));
    let set = font_set(&[slanted.build(), face("Far", 0x42).build()]);
    let ask = |slope| FontQuery {
        families: &[("Main", false)],
        weight: 400.0,
        stretch: 100.0,
        slope,
        language: "",
        text: &['A', 'B'],
    };
    let queries = [ask(FontSlope::Normal), ask(FontSlope::Italic)];
    let mut got = vec![];
    font_picks(&set, &StyleDefaults::USVG, &queries, &mut |k, p| got.push((k, p.face, p.substitute, p.slants)))
        .unwrap();
    assert_eq!(got, [(0, 0, false, false), (0, 1, true, false), (1, 0, false, true), (1, 1, true, false)]);
}

/// 壊れた書体の集まりでも同じ（読めたものだけが集まりに入る）。
#[test]
fn selection_survives_mutated_fonts() {
    let mut rng = ChaCha::from_u64(0x5eed_0f22);
    let n = 2_000;
    let (mut faces, mut picks) = (0, 0);
    for k in 0..n {
        let mut case = select_case(&bytes(&mut rng, 400));
        for f in &mut case.files {
            for _ in 0..rng.range(1, 6) {
                let at = usize::try_from(rng.below(f.len() as u64)).unwrap();
                f[at] = if rng.chance(1, 3) { 0xff } else { rng.next_u32() as u8 };
            }
        }
        let set = font_set(&case.files);
        faces += set.faces().len();
        let (out, heap) = run(&set, &case, &Never);
        check(&format!("{k} 件目"), &out, &heap);
        picks += out.picks;
    }
    assert!(faces > n && picks > 10 * n, "{faces} {picks}");
}

fn seeds_dir() -> String {
    format!("{}/../../fuzz/seeds/font_select", env!("CARGO_MANIFEST_DIR"))
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）で、確かめが通る。書き直すのは `write_font_select_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    let mut substituted = 0;
    for (name, data) in select_seeds() {
        let file = std::fs::read(format!("{}/{name}", seeds_dir())).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert!(file == data, "{name}");
        let case = select_case(&data);
        let (out, heap) = run(&font_set(&case.files), &case, &Never);
        check(&name, &out, &heap);
        substituted += out.substituted;
    }
    assert!(substituted > 20, "{substituted}");
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_font_select_seeds() {
    std::fs::create_dir_all(seeds_dir()).unwrap();
    for (name, data) in select_seeds() {
        std::fs::write(format!("{}/{name}", seeds_dir()), data).unwrap();
    }
}

/// 同じ家の書体が 4,096 個ある集まりと、どの書体も持たない字の並び（引きごとに、並びの全部と集まりの全部を見る）。
fn heavy_case() -> (FontSet, SelectCase) {
    let data = Arc::new(named_font("Alpha", "Regular", 400).build());
    let sources: Vec<_> = (0..4096).map(|_| FontSource { key: FontKey([0; 32]), data: data.clone() }).collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    assert_eq!(set.faces().len(), 4096);
    let query = |weight| SelectQuery {
        families: vec![("Alpha", false), ("Alpha-Regular", false)],
        weight,
        stretch: 100.0,
        slope: SelectSlope::Italic,
        language: "ja",
        text: "漢字e\u{301}".chars().collect(),
    };
    let case = SelectCase {
        files: vec![],
        fallback: vec!["Alpha"],
        languages: [vec!["Alpha"], vec![], vec![], vec![]],
        queries: vec![query(400.0), query(700.0)],
    };
    (set, case)
}

/// 同じ家の名前の書体が 4,096 個あっても選べて、手間を払っている。
#[test]
fn many_faces_of_one_family() {
    let (set, case) = heavy_case();
    let (out, heap) = run(&set, &case, &Never);
    check("4,096 書体", &out, &heap);
    assert_eq!((out.picks, out.no_base), (6, 6));
    assert!(out.work > 4096 * 100, "{}", out.work);
}

/// 選ぶ途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn selection_survives_cancellation() {
    let (set, case) = heavy_case();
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

/// 種と、書体の多い集まりを、128 KiB のスタックで選ぶ。
#[test]
fn selection_on_a_small_stack() {
    let cases = select_seeds().into_iter().map(|(_, data)| select_case(&data));
    let cases: Vec<_> = cases.map(|c| (font_set(&c.files), c)).chain([heavy_case()]).collect();
    for (set, case) in cases {
        let (out, _) = on_small_stack(move || run(&set, &case, &Never));
        assert_eq!(out.check, Check::Ok);
    }
}
