//! 右から左とつながる文字の組版（M6 の単位 J）の、種つきの試験・中止・小さいスタック・手間の比例の試験。確かめの中身は
//! `sumie::fuzzing::shape_joined`。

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

use sumie::fuzzing::{Check, JoinedText, ShapeOutcome, shape_joined_with};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource, Never};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::join::{JoinCase, join_case, join_seeds};
use sumie_testkit::stack::on_small_stack;

fn font_set(file: &[u8]) -> FontSet {
    let sources = [FontSource { key: FontKey([0; 32]), data: Arc::new(file.to_vec()) }];
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap()
}

fn run(set: &FontSet, case: &JoinCase, cancel: &dyn Cancel) -> (ShapeOutcome, Heap) {
    let text = JoinedText {
        parts: case.parts.each_ref().map(Vec::as_slice),
        cuts: &case.cuts,
        script: case.script,
        rtl: case.rtl,
        language: case.language,
        features: case.features,
        size: case.size,
    };
    measure(|| shape_joined_with(set, &text, cancel))
}

/// 1 件を回して確かめる：決まりを破らない、数えた確保 = ヒープの確保、返し忘れなし（崩れたら、組を出して落とす）。
fn check_case(what: &str, set: &FontSet, case: &JoinCase) -> ShapeOutcome {
    let (out, heap) = run(set, case, &Never);
    if out.check != Check::Ok || out.ahead != 0 {
        let parts = case.parts.each_ref().map(|p| p.iter().map(|&c| format!("{:X}", u32::from(c))).collect::<Vec<_>>());
        eprintln!("{:?} 右から左 {} {:?} {parts:?}", str::from_utf8(&case.script), case.rtl, case.features);
    }
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(&heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
    // 後ろの字形にちょうど重なって付くこともありうるが、ここの種の組にはない（`trak` を数える向きの間違いは、ここで見える）
    assert_eq!(out.ahead, 0, "{what}：付いていない字形の `trak` の回数が、前の字形の数より多い");
    out
}

fn many(seed: u64) -> ([usize; 6], u64, u64) {
    let mut rng = ChaCha::from_u64(seed);
    let (mut all, mut work, mut digest) = ([0; 6], 0, 0u64);
    for k in 0..3_000 {
        let data: Vec<u8> = (0..rng.range(20, 110)).map(|_| rng.next_u32() as u8).collect();
        let case = join_case(&data);
        let o = check_case(&format!("{k} 件目"), &font_set(&case.file), &case);
        for (sum, n) in all.iter_mut().zip([o.runs, o.glyphs, o.capped, o.backward, o.missing, o.shifted]) {
            *sum += n;
        }
        work += o.work;
        digest = digest.rotate_left(5) ^ o.digest;
    }
    (all, digest, work)
}

/// 書体と文の種つきの組。答えの数を凍らせる：区切り（書体を読めなければ 0）・字形・頭打ちの区切り・右から左の区切り・足りない字・ずらした字形、
/// 並びと字形のすべての欄のダイジェスト（値が動いたら変わる）、手間（`cost` の式を直したときだけ変わる）。
#[test]
fn joined_texts_keep_the_rules_1() {
    assert_eq!(many(0x5eed_0b51), ([2_981, 44_316, 0, 2_150, 3_166, 13_724], 10_217_464_790_716_427_850, 52_708_872));
}

#[test]
fn joined_texts_keep_the_rules_2() {
    assert_eq!(many(0x5eed_0b61), ([2_980, 47_154, 3, 2_131, 3_239, 15_574], 15_757_245_951_796_619_712, 54_276_536));
}

/// 字のない区切りも、確かめが通る。
#[test]
fn empty_items_keep_the_rules() {
    for (name, data) in join_seeds() {
        let mut case = join_case(&data);
        case.parts[1].clear();
        for rtl in [false, true] {
            case.rtl = rtl;
            assert_eq!(check_case(&name, &font_set(&case.file), &case).glyphs, 0, "{name}");
        }
    }
}

fn seeds_dir() -> String {
    format!("{}/../../fuzz/seeds/shape_join", env!("CARGO_MANIFEST_DIR"))
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）で、確かめが通り、答えのダイジェストも動かない。書き直すのは `write_join_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    let (mut glyphs, mut digest) = (0, 0u64);
    for (name, data) in join_seeds() {
        let file = std::fs::read(format!("{}/{name}", seeds_dir())).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert!(file == data, "{name}");
        let case = join_case(&data);
        let o = check_case(&name, &font_set(&case.file), &case);
        glyphs += o.glyphs;
        digest = digest.rotate_left(5) ^ o.digest;
    }
    assert_eq!((glyphs, digest), (680, 10_790_601_922_884_277_022));
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_join_seeds() {
    std::fs::create_dir_all(seeds_dir()).unwrap();
    for (name, data) in join_seeds() {
        std::fs::write(format!("{}/{name}", seeds_dir()), data).unwrap();
    }
}

/// 種の書体に、`unit` をくり返した `n` 字の文を付ける。
fn long_case(seed: usize, unit: &str, n: usize) -> (FontSet, JoinCase) {
    let mut case = join_case(&join_seeds()[seed].1);
    case.parts = [vec!['ب'; 4], unit.chars().cycle().take(n).collect(), vec!['ب'; 4]];
    case.cuts = vec![];
    (font_set(&case.file), case)
}

/// 手間は字の数に比例するか、歩数の頭打ちの内。確保の山は字の数に比例する（つながる字・記号の山・線の印・前置きの字・鏡の字・分数・見えない字・合成の要る記号）。
#[test]
fn work_is_proportional_to_the_characters() {
    let units = [
        "ب",
        "بل",
        "ب\u{64b}",
        "\u{64b}",
        "\u{651}\u{64b}",
        "\u{70f}",
        "\u{600}",
        "\u{600}١",
        "(",
        "(ب)",
        "1⁄2",
        "\u{200d}",
        "ب\u{200c}",
        "\u{34f}",
        "א\u{5bc}\u{5b7}",
        "\u{5b7}",
        "ᠠ\u{180b}",
        "\u{180b}",
        "\u{1f1ef}",
    ];
    for (seed, unit) in (0..join_seeds().len()).step_by(8).flat_map(|s| units.iter().map(move |&u| (s, u))) {
        let work = |n: usize| {
            let (set, case) = long_case(seed, unit, n);
            if set.is_empty() {
                return (0, 0);
            }
            let out = check_case(unit, &set, &case);
            (out.work, out.counted_peak)
        };
        let (small, large) = (work(800), work(3_200));
        // 歩数の持ち分（1 字に 1,024 歩。1 歩は多くて 9 単位ほど）の頭打ちに近ければ、そこまでは速く増える
        let capped = large.0 > 3_200 * 5_000;
        assert!(large.0 <= small.0 * 9 / 2 || capped, "{seed} {unit}：{small:?} {large:?}");
        assert!(large.0 < 3_200 * 10_000, "{seed} {unit}：1 字あたり {}", large.0 / 3_200);
        assert!(large.1 <= small.1 * 9 / 2, "{seed} {unit}：確保の山 {small:?} {large:?}");
    }
}

/// 途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn joined_texts_survive_cancellation() {
    let seed = (0..join_seeds().len()).find(|&s| !long_case(s, "ب", 1).0.is_empty()).unwrap();
    let (set, case) = long_case(seed, "بل\u{64b}\u{600}١(1⁄2\u{70f}", 6_000);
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
fn joined_texts_on_a_small_stack() {
    let cases = join_seeds().into_iter().map(|(_, data)| join_case(&data)).map(|c| (font_set(&c.file), c));
    let cases: Vec<_> = cases.chain([long_case(0, "بل\u{64b}\u{600}١(1⁄2\u{70f}", 6_000)]).collect();
    for (set, case) in cases {
        let (out, _) = on_small_stack(move || run(&set, &case, &Never));
        assert_eq!(out.check, Check::Ok);
    }
}
