//! 文字の位置（`text::layout`。M5 の単位 L）の、種つきの変異・中止・小さいスタックの試験。入り口は `fuzzing::text_layout_ops`
//! （ファズの対象 `text_layout` と同じ）で、段 × 字の素朴な求め方との照らしはその中でする。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::atomic::{AtomicU32, Ordering};

use sumie::Cancel;
use sumie::fuzzing::{Check, TextLayoutOutcome, text_layout_ops, text_layout_ops_with};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::mutate::cases;
use sumie_testkit::stack::on_small_stack;

/// 頭の 1 バイト目の旗（`fuzzing::text_layout_ops`）。
const LIMIT: u8 = 0x80;
const WILD: u8 = 0x40;
const LONG: u8 = 0x20;
const DEEP: u8 = 0x10;
/// 前提を破った範囲（[`WILD`] がないとき）
const BROKEN: u8 = 0x08;

/// 決まった式で作った `n` バイト（値がばらければよい）。
fn noise(mut v: u32, n: usize) -> Vec<u8> {
    let step = |v: &mut u32| {
        *v = v.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*v >> 24) as u8
    };
    (0..n).map(|_| step(&mut v)).collect()
}

/// fuzz/seeds/text_layout と同じもの（名前と中身。書き直すのは `write_layout_seeds`）。
fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mixed = |head: [u8; 2], kinds: u8, chars: u8, spans: u8, seed: u32, n: usize| {
        let mut v = vec![head[0], head[1], kinds];
        // 大きさは 1 つ、字の間と語の間で 2 つの数
        v.extend(noise(seed, ((kinds & 0xf).count_ones() + 2 * (kinds >> 4).count_ones()) as usize));
        v.extend([chars, spans]);
        v.extend(noise(seed ^ 0x55, n));
        v
    };
    vec![
        ("empty", vec![]),
        // 1 つの text に x・y・rotate
        ("one", vec![0, 0, 0, 6, 1, 0, 0xff, 0x13, 0, 1, 0, 2, 0, 13, 0x10, 0x20, 0x30, 0x03, 0x10, 0x00]),
        ("mixed-1", mixed([0, 0], 0, 40, 12, 1, 200)),
        ("mixed-2", mixed([1, 0], 0x35, 80, 30, 2, 400)),
        ("mixed-3", mixed([4, 0], 0xa0, 24, 60, 3, 500)),
        ("precise", mixed([4, 0], 0xf0, 60, 20, 4, 300)),
        ("wild", mixed([WILD | 5, 0], 0xff, 60, 30, 5, 400)),
        ("wild-scale", mixed([WILD | 8, 0], 0x1f, 60, 30, 6, 400)),
        ("broken", mixed([BROKEN | 1, 0], 0x35, 90, 40, 10, 400)),
        ("long", mixed([LONG | 3, 0], 0x11, 60, 20, 7, 300)),
        ("deep", mixed([DEEP | 1, 0], 0, 100, 60, 8, 500)),
        ("limited", mixed([LIMIT | 1, 9], 0, 60, 20, 9, 300)),
        // 文の頭の空白 1 つと 2 つ。`x`・`y` はなく、字の間と `textLength` か、`dx` と、内側の要素の `rotate`
        ("indent-1", [&[1, 1, 0x10, 1, 2, 24, 1, 0, 0xff, 0x20, 5][..], &noise(12, 24)].concat()),
        (
            "indent-2",
            [&[0, 2, 0, 24, 2, 0, 0xff, 0x04, 2, 1, 2, 3, 0x0c, 9, 0x10, 1, 4, 5][..], &noise(13, 24)].concat(),
        ),
        // `textLength` の入れ子で、途中の位置が 10¹¹ を超える
        ("far", [&[1, 0, 53, 60, 117, 48, 189][..], &[36; 150]].concat()),
    ]
}

/// 変異で差し込む断片（要素の頭・`textLength`・字の種類）。
const DICT: &[&[u8]] = &[
    &[0x00, 0xff, 0x20, 0x0a],
    &[0x00, 0xff, 0x60, 0x04],
    &[0x01, 0x08, 0x24, 0x04, 0x01, 0x02],
    &[0x40, 0xff, 0x01, 0x00, 0x04],
    &[0x06, 0x0b, 0x06],
    &[0xa0, 0xa1, 0xc0, 0xf4],
    &[0xe3, 0xe8, 0xf0],
];

fn assert_ok(out: &TextLayoutOutcome, heap: &Heap, what: &str) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_eq!(heap.total, out.charged_total, "{what}：確保の合計が、数えた合計と違う");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn seed_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/text_layout")
}

/// fuzz/seeds/text_layout の種が、ここの種と同じ（ずれない）。
#[test]
fn fuzz_seeds_match_layout_seeds() {
    let want = seeds();
    for (name, data) in &want {
        assert_eq!(&std::fs::read(seed_dir().join(name)).unwrap(), data, "{name}");
    }
    assert_eq!(std::fs::read_dir(seed_dir()).unwrap().count(), want.len());
}

#[test]
#[ignore = "手で回す：種を変えたときに、fuzz/seeds/text_layout を書き直す"]
fn write_layout_seeds() {
    std::fs::create_dir_all(seed_dir()).unwrap();
    for (name, data) in seeds() {
        std::fs::write(seed_dir().join(name), data).unwrap();
    }
}

/// 種そのもの：上限を狙ったもののほかは、確かめの終わりまで届く。
#[test]
fn layout_seeds_reach_the_end() {
    for (name, data) in seeds() {
        let (out, heap) = measure(|| text_layout_ops(&data));
        assert_ok(&out, &heap, name);
        assert_eq!(out.limited, name == "limited", "{name}");
        assert_eq!(
            out.compared,
            name.starts_with("mixed")
                || name.starts_with("indent")
                || matches!(name, "empty" | "one" | "precise" | "far"),
            "{name} {out:?}"
        );
    }
}

#[test]
fn layout_survives_seeded_mutations() {
    let seeds = seeds();
    let seeds: Vec<&[u8]> = seeds.iter().map(|(_, d)| &d[..]).collect();
    let all = cases(0x5eed_0701, 20_000, &seeds, DICT, 600);
    let [mut limited, mut compared, mut fitted, mut many, mut indented] = [0usize; 5];
    for (n, case) in all.iter().enumerate() {
        let (out, heap) = measure(|| text_layout_ops(case));
        assert_ok(&out, &heap, &format!("{n} 件目 {case:02x?}"));
        limited += usize::from(out.limited);
        compared += usize::from(out.compared);
        fitted += usize::from(out.compared && out.fitted);
        indented += usize::from(out.indented);
        many += usize::from(out.compared && out.pieces > 8 && out.pieces < out.chars);
    }
    // どの道も十分に通る
    let n = all.len();
    assert!(limited > n / 100 && limited < n / 2, "上限で止まった件 {limited}");
    assert!(compared > n / 4 && fitted > n / 8 && many > n / 8, "{compared}・{fitted}・{many}");
    assert!(indented > n / 50, "頭の空白の後ろで切れた件 {indented}");
}

/// 割り当てと並べた結果のビットが、どのターゲットでも同じ（D1）：種と変異（どちらも、端の数と破った範囲を含む）の全部の数のダイジェスト。
/// 値を変える変更をしたら、版の規則（determinism.md §8）を確かめて書き直す。
#[test]
fn layouts_have_the_pinned_bits() {
    let seeds = seeds();
    let seeds: Vec<&[u8]> = seeds.iter().map(|(_, d)| &d[..]).collect();
    let mut all = 0u64;
    for case in cases(0x5eed_0702, 4_000, &seeds, DICT, 600) {
        all = (all ^ text_layout_ops(&case).digest).wrapping_mul(0x100_0000_01b3);
    }
    assert_eq!(format!("{all:016x}"), "f677202d4189a32b");
}

/// 決まった回数だけ読んだら立つ中止の印。
struct AfterCalls(AtomicU32);

impl Cancel for AfterCalls {
    fn cancelled(&self) -> bool {
        self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// 16,320 字・深い入れ子の要素（1,020 段）の入力。
fn heavy() -> Vec<u8> {
    let mut v = vec![LONG | DEEP | 1, 0, 0, 255, 255];
    v.extend(noise(77, 6_000));
    v
}

/// 途中で止めても、印が立った次の確かめで返り、確保を全部返す。止まる前に終われば、止めないときと同じ。
#[test]
fn layout_survives_cancellation() {
    let data = heavy();
    let full = text_layout_ops(&data);
    assert_eq!((full.check, full.cancelled, full.limited), (Check::Ok, false, false), "{full:?}");
    let polls = u32::try_from(full.work >> 16).unwrap();
    assert!(polls > 20, "{polls}");
    let mut cancelled = 0;
    for calls in (0..40).chain([polls / 2, polls - 1, polls + 2]) {
        let (out, heap) = measure(|| text_layout_ops_with(&data, &AfterCalls(AtomicU32::new(calls))));
        assert_ok(&out, &heap, &format!("{calls} 回で中止"));
        if out.cancelled {
            cancelled += 1;
            assert!(out.work < (u64::from(calls) + 2) << 16, "{calls} 回で中止：{} 単位まで回った", out.work);
        } else {
            assert_eq!(out, full, "{calls} 回");
        }
    }
    assert!((20..43).contains(&cancelled), "{cancelled}");
}

#[test]
fn layout_runs_on_a_small_stack() {
    let all: Vec<Vec<u8>> = seeds().into_iter().map(|(_, d)| d).chain([heavy()]).collect();
    on_small_stack(move || {
        for d in &all {
            assert_eq!(text_layout_ops(d).check, Check::Ok);
        }
    });
}
