//! 字の区切り・分解と合成・大文字（`unicode`。M5 の単位 U）の、種つきの変異・中止・小さいスタックの試験。入り口は
//! `fuzzing::unicode_ops`（ファズの対象 `unicode` と同じ）で、規則を逐語に書いた別の口との照らしはその中でする。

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
use sumie::fuzzing::{Check, UnicodeOutcome, unicode_ops, unicode_ops_with};
use sumie_testkit::alloc::{assert_heap_within, measure};
use sumie_testkit::mutate::cases;
use sumie_testkit::stack::on_small_stack;

/// 頭の 1 バイト目の旗（`fuzzing::unicode_ops`）：手間の上限を 2 バイト目で小さくする・残りを決まった字の番号として読む・大文字を
/// トルコ語で写す。
const LIMIT: u8 = 0x80;
const PICK: u8 = 0x40;
const TURKIC: u8 = 0x20;

/// fuzz/seeds/unicode と同じもの（名前と中身。書き直すのは `write_unicode_seeds`）。
fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let text = |s: &str| [&[0, 0], s.as_bytes()].concat();
    let picks = |head: [u8; 2], v: &[u8]| [&head[..], v].concat();
    vec![
        ("empty", vec![]),
        ("latin", text("Ça\u{300} a\u{323}\u{302} \u{212b} ﬁ ß ŉ 1ª\r\n\tz\u{334}\u{31b}\u{301}")),
        ("hangul", text("한국어 \u{1112}\u{1161}\u{11ab}\u{1100}\u{1160}\u{11a7}가\u{11a8}\u{11a8}힣\u{1175}")),
        ("indic", text("क्षत्रिय क्\u{200d}ष ক্ষ ো\u{9c7}\u{9be} \u{958}\u{94d}\u{93c}த்ரீ \u{113c2}\u{113b8}")),
        ("emoji", text("👨\u{200d}👩\u{200d}👧\u{fe0f}🏽❤\u{fe0f}\u{200d}🔥🇯🇵🇺🇸🇯a\u{200d}👨1\u{fe0f}\u{20e3}")),
        ("japanese", text("か\u{3099}き\u{3099}\u{3099}ハ\u{309a}ー「漢\u{e0100}字」𠮷")),
        ("rtl", text("\u{600}1\u{5d0}\u{5b0}\u{5bc}\u{fb2a}\u{202e}ا\u{655}\u{653}آ\u{6f1}")),
        ("turkic", [&[TURKIC, 0], "iIıİi\u{307} ßﬁ".as_bytes()].concat()),
        ("broken", b"\0\0a\xcc\x81\xcc\xf0\x9f\x91\xed\xa0\x80\xc0\x80\xff e\xcc".to_vec()),
        // 決まった字の番号の並び：全部を 1 度ずつ・結合の記号の長い並び・国旗・つながり・分解の記号の取り合わせ
        ("picks-all", picks([PICK, 0], &(0..64).collect::<Vec<u8>>())),
        (
            "picks-marks",
            picks([PICK, 0], &[4, 17, 19, 22, 16, 24, 20, 23, 21, 25, 26, 27, 18, 19, 30, 31, 29, 28, 17, 4]),
        ),
        ("picks-flags", picks([PICK, 0], &[42, 43, 42, 42, 47, 43, 43, 42, 28, 42])),
        (
            "picks-joins",
            picks([PICK, 0], &[32, 34, 33, 34, 47, 35, 34, 37, 32, 44, 48, 47, 45, 46, 47, 44, 47, 47, 44]),
        ),
        (
            "picks-pairs",
            picks([PICK, 0], &[57, 56, 56, 58, 59, 59, 38, 39, 38, 16, 39, 60, 25, 8, 9, 10, 12, 10, 13, 10]),
        ),
        ("limited", picks([PICK | LIMIT, 11], &[4, 17, 19, 22, 16, 24, 20, 23, 21, 25, 26, 27, 18, 19, 30, 31])),
    ]
}

/// 変異で差し込む断片（UTF-8 の字。番号の並びでも、値がばらける）。
const DICT: &[&[u8]] = &[
    "\u{301}".as_bytes(),
    "\u{323}\u{301}".as_bytes(),
    "\u{94d}".as_bytes(),
    "\u{937}".as_bytes(),
    "\u{200d}".as_bytes(),
    "👨\u{200d}".as_bytes(),
    "🇯".as_bytes(),
    "\u{1100}\u{1161}\u{11a8}".as_bytes(),
    "\u{1f82}".as_bytes(),
    "\u{16d63}\u{16d67}".as_bytes(),
    "\r\n".as_bytes(),
    &[0xf0, 0x9f],
    &[17, 19, 22],
];

fn assert_ok(out: &UnicodeOutcome, heap: &sumie_testkit::alloc::Heap, what: &str) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_eq!(heap.total, out.charged_total, "{what}：確保の合計が、数えた合計と違う");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn seed_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/unicode")
}

/// fuzz/seeds/unicode の種が、ここの種と同じ（ずれない）。
#[test]
fn fuzz_seeds_match_unicode_seeds() {
    let want = seeds();
    for (name, data) in &want {
        assert_eq!(&std::fs::read(seed_dir().join(name)).unwrap(), data, "{name}");
    }
    assert_eq!(std::fs::read_dir(seed_dir()).unwrap().count(), want.len());
}

#[test]
#[ignore = "手で回す：種を変えたときに、fuzz/seeds/unicode を書き直す"]
fn write_unicode_seeds() {
    std::fs::create_dir_all(seed_dir()).unwrap();
    for (name, data) in seeds() {
        std::fs::write(seed_dir().join(name), data).unwrap();
    }
}

/// 種そのもの：上限を狙ったもののほかは、確かめの終わりまで届く。
#[test]
fn seeds_reach_the_end() {
    for (name, data) in seeds() {
        let (out, heap) = measure(|| unicode_ops(&data));
        assert_ok(&out, &heap, name);
        assert_eq!(out.limited, name == "limited", "{name}");
    }
}

#[test]
fn unicode_survives_seeded_mutations() {
    let seeds = seeds();
    let seeds: Vec<&[u8]> = seeds.iter().map(|(_, d)| &d[..]).collect();
    let all = cases(0x5eed_0501, 12_000, &seeds, DICT, 400);
    let [mut limited, mut merged, mut split, mut joined] = [0usize; 4];
    for (n, case) in all.iter().enumerate() {
        let (out, heap) = measure(|| unicode_ops(case));
        assert_ok(&out, &heap, &format!("{n} 件目 {case:02x?}"));
        limited += usize::from(out.limited);
        merged += usize::from(!out.limited && out.clusters < out.chars);
        split += usize::from(out.split > 0);
        joined += usize::from(out.joined > 0);
    }
    // どの道も十分に通る
    let n = all.len();
    assert!(limited > n / 100 && limited < n / 2, "上限で止まった件 {limited}");
    assert!(merged > n / 2 && split > n / 4 && joined > n / 4, "{merged}・{split}・{joined}");
}

/// 決まった回数だけ読んだら立つ中止の印。
struct AfterCalls(AtomicU32);

impl Cancel for AfterCalls {
    fn cancelled(&self) -> bool {
        self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// 同じ番号の並びを `n` 字まで繰り返した入力。
fn repeated(p: &[u8], n: usize) -> Vec<u8> {
    [PICK, 0].into_iter().chain(p.iter().copied().cycle().take(n)).collect()
}

/// 途中で止めても、印が立った次の確かめで返り、確保を全部返す。止まる前に終われば、止めないときと同じ。
#[test]
fn unicode_survives_cancellation() {
    let data = repeated(&[4, 17, 19, 22, 16, 24, 20, 23, 21, 25, 26, 27, 18, 44, 47, 13], 3000);
    let full = unicode_ops(&data);
    assert_eq!(full.check, Check::Ok);
    let polls = u32::try_from(full.work >> 16).unwrap();
    assert!(polls > 20, "{polls}");
    let mut cancelled = 0;
    for calls in (0..12).chain([polls / 2, polls - 1, polls + 2]) {
        let (out, heap) = measure(|| unicode_ops_with(&data, &AfterCalls(AtomicU32::new(calls))));
        assert_ok(&out, &heap, &format!("{calls} 回で中止"));
        if out.cancelled {
            cancelled += 1;
            assert!(out.work < (u64::from(calls) + 2) << 16, "{calls} 回で中止：{} 単位まで回った", out.work);
        } else {
            assert_eq!(out, full, "{calls} 回");
        }
    }
    assert!((12..15).contains(&cancelled), "{cancelled}");
}

/// 長い並び（10 万字）を 128 KiB のスタックで通す：結合の記号・国旗・子音のつながり・絵文字のつなぎ・ハングル・分解の長い字。
/// どれも手間は長さにほぼ比例する（2 乗にならない）。
#[test]
fn long_runs_on_a_small_stack() {
    let marks: &[u8] = &[17, 19, 22, 16, 24, 20, 23, 21, 25, 26, 27, 18];
    for p in [marks, &[17], &[42], &[32, 34], &[34, 28], &[44, 47], &[47], &[8, 9, 10], &[53, 17], &[61], &[29, 30]] {
        let run = |n: usize| {
            let data = repeated(p, n);
            let out = on_small_stack(move || unicode_ops(&data));
            assert_eq!((out.check, out.limited, out.chars), (Check::Ok, false, n), "{p:?}");
            out.work
        };
        let (short, long) = (run(10_000), run(100_000));
        assert!(long < 14 * short, "{p:?}：1 万字 {short}・10 万字 {long}");
    }
}
