//! 双方向の段と見た目の順（`unicode::bidi`。M6 の単位 B）の、種つきの変異・中止・小さいスタックの試験。入り口は `fuzzing::bidi_ops`
//! （ファズの対象 `bidi` と同じ）で、UAX #9 の規則を逐語に当てる別の口との照らしはその中でする（192 字まで）。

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
use sumie::fuzzing::{BidiOutcome, Check, bidi_ops, bidi_ops_with};
use sumie_testkit::alloc::{assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::mutate::cases;
use sumie_testkit::stack::on_small_stack;

/// 頭の 1 バイト目の旗（`fuzzing::bidi_ops`）：手間の上限を 2 バイト目で小さくする・残りを決まった字の番号として読む・残りを段の並びと
/// して読む。下の 2 ビットは段落の向き。
const LIMIT: u8 = 0x80;
const PICK: u8 = 0x40;
const LEVELS: u8 = 0x20;
const RTL: u8 = 1;
const AUTO: u8 = 2;

// 決まった字の番号（`fuzzing::BIDI_PICKS`）
const L: u8 = 0;
const R: u8 = 4;
const AL: u8 = 7;
const EN: u8 = 10;
const AN: u8 = 13;
const CS: u8 = 18;
const ET: u8 = 22;
const NSM: u8 = 25;
const BN: u8 = 28;
const WS: u8 = 31;
const TAB: u8 = 34;
const PARAGRAPH: u8 = 36;
const ON: u8 = 37;
const LRE: u8 = 40;
const RLE: u8 = 41;
const LRO: u8 = 42;
const RLO: u8 = 43;
const PDF: u8 = 44;
const LRI: u8 = 46;
const RLI: u8 = 47;
const FSI: u8 = 48;
const PDI: u8 = 49;
const OPEN: u8 = 51;
const CLOSE: u8 = 52;
const SQUARE: u8 = 55;
const SQUARE_CLOSE: u8 = 56;

/// fuzz/seeds/bidi と同じもの（名前と中身。書き直すのは `write_bidi_seeds`）。
fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let text = |flags: u8, s: &str| [&[flags, 0], s.as_bytes()].concat();
    let picks = |flags: u8, v: &[u8]| [&[PICK | flags, 0], v].concat();
    let deep = |start: &[u8], end: &[u8]| -> Vec<u8> {
        let fill = |v: &[u8], n: usize| v.iter().copied().cycle().take(n).collect::<Vec<u8>>();
        [&[R][..], &fill(start, 70), &[AL, EN], &fill(end, 70), &[L]].concat()
    };
    vec![
        ("empty", vec![]),
        ("latin", text(0, "Total: 1,234.50 (+3%) \u{201c}ok\u{201d}. ")),
        ("hebrew", text(RTL, "\u{5e9}\u{5dc}\u{5d5}\u{5dd} (hello [1+2] world) 12.5%, \u{5d0}\u{5b0}! ")),
        (
            "arabic",
            text(
                AUTO,
                "\u{627}\u{644}\u{633}\u{639}\u{631}: 1,250.00 $ / \u{661}\u{66b}\u{662} - iPhone 15\t(\u{646})\n",
            ),
        ),
        ("japanese", text(0, "値段は「\u{5e9}\u{5dc}\u{5d5}\u{5dd} 12」（税込）です。")),
        (
            "controls",
            text(
                AUTO,
                "a\u{2068}\u{5d0} 1\u{2069}\u{202b}b\u{202e}c(d)\u{301}\u{202c}\u{200d}\u{202c} \u{2067}x\u{2066}\u{5d1}\u{2069}",
            ),
        ),
        ("brackets", text(RTL, "a(\u{5d0}[b)c]{\u{2329}x\u{3009}\u{301}\u{ad}\u{301}} <\u{5d1}> \u{fd3e}1\u{fd3f}")),
        ("broken", b"\x02\0\xd7\x90\xe2\x81\xa7(\xd7\xe2\x80\xae\xff1\xe2\x81".to_vec()),
        // 決まった字の番号の並び：全部を 1 度ずつ・数字の記号・深さの上限をまたぐ入れ子・囲みのつながり・閉じる括弧の探し
        ("picks-all", picks(0, &(0..64).collect::<Vec<u8>>())),
        (
            "picks-numbers",
            picks(RTL, &[EN, CS, EN, ET, ET, AL, EN, CS, NSM, EN, AN, CS, AN, ET, EN, L, ET, EN, 16, EN]),
        ),
        ("picks-deep-embeddings", picks(0, &deep(&[LRE, LRO], &[PDF]))),
        ("picks-deep-isolates", picks(AUTO, &deep(&[LRI, FSI], &[PDI]))),
        ("picks-deep-mixed", picks(RTL, &deep(&[RLI, RLO, RLE], &[PDI, PDF, PDF]))),
        (
            "picks-isolates",
            picks(AUTO, &[FSI, WS, LRI, L, PDI, R, PDI, EN, RLI, PDI, NSM, LRO, FSI, AL, PDI, PDI, ON, PDF, RLI, AN]),
        ),
        (
            "picks-brackets",
            picks(
                RTL,
                &[L, OPEN, SQUARE, R, SQUARE_CLOSE, NSM, BN, NSM, CLOSE, NSM, OPEN, L, LRI, CLOSE, PDI, CLOSE, NSM],
            ),
        ),
        ("picks-ends", picks(RTL, &[L, WS, LRI, TAB, WS, BN, PDI, R, WS, PARAGRAPH, L, RLI, WS, RLO, WS])),
        ("levels", [&[LEVELS, 0][..], &[0, 0, 1, 2, 2, 1, 3, 5, 4, 1, 0, 2, 126, 9, 9, 3, 255, 0]].concat()),
        ("limited", [&[PICK | LIMIT, 10][..], &(0..64).rev().collect::<Vec<u8>>()].concat()),
    ]
}

/// 変異で差し込む断片（UTF-8 の字。番号の並びでも、値がばらける）。
const DICT: &[&[u8]] = &[
    "\u{2067}".as_bytes(),
    "\u{2068}\u{5d0}".as_bytes(),
    "\u{2069}".as_bytes(),
    "\u{202e}".as_bytes(),
    "\u{202a}".as_bytes(),
    "\u{202c}".as_bytes(),
    "\u{627}1".as_bytes(),
    "\u{5d0}".as_bytes(),
    "(".as_bytes(),
    ")\u{301}".as_bytes(),
    "\u{2329}\u{3009}".as_bytes(),
    " \u{200d}\t".as_bytes(),
    &[FSI, R, PDI],
    &[RLI, OPEN],
    &[CLOSE, PDI, NSM],
];

fn assert_ok(out: &BidiOutcome, heap: &sumie_testkit::alloc::Heap, what: &str) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_eq!(heap.total, out.charged_total, "{what}：確保の合計が、数えた合計と違う");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn seed_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/bidi")
}

/// fuzz/seeds/bidi の種が、ここの種と同じ（ずれない）。
#[test]
fn fuzz_seeds_match_bidi_seeds() {
    let want = seeds();
    for (name, data) in &want {
        assert_eq!(&std::fs::read(seed_dir().join(name)).unwrap(), data, "{name}");
    }
    assert_eq!(std::fs::read_dir(seed_dir()).unwrap().count(), want.len());
}

#[test]
#[ignore = "手で回す：種を変えたときに、fuzz/seeds/bidi を書き直す"]
fn write_bidi_seeds() {
    std::fs::create_dir_all(seed_dir()).unwrap();
    for (name, data) in seeds() {
        std::fs::write(seed_dir().join(name), data).unwrap();
    }
}

/// 種そのもの：上限を狙ったもののほかは、確かめの終わりまで届き、段を逐語の書き方と照らす。
#[test]
fn seeds_reach_the_end() {
    for (name, data) in seeds() {
        let (out, heap) = measure(|| bidi_ops(&data));
        assert_ok(&out, &heap, name);
        assert_eq!(out.limited, name == "limited", "{name}");
        assert_eq!(out.compared, name != "limited" && name != "levels", "{name}");
        assert!(!name.starts_with("picks-deep") || out.deepest >= 124, "{name}：{}", out.deepest);
    }
}

#[test]
fn bidi_survives_seeded_mutations() {
    let seeds = seeds();
    let seeds: Vec<&[u8]> = seeds.iter().map(|(_, d)| &d[..]).collect();
    let all = cases(0x5eed_0601, 12_000, &seeds, DICT, 400);
    let [mut limited, mut moved, mut compared, mut deep] = [0usize; 4];
    for (n, case) in all.iter().enumerate() {
        let (out, heap) = measure(|| bidi_ops(case));
        assert!(out.check == Check::Ok, "{n} 件目：{:?} {:02x?}", out.check, shrunk(case.clone()));
        assert_ok(&out, &heap, &format!("{n} 件目 {case:02x?}"));
        limited += usize::from(out.limited);
        moved += usize::from(out.moved > 0);
        compared += usize::from(out.compared);
        deep += usize::from(out.compared && out.deepest > 8);
    }
    // どの道も十分に通る
    let n = all.len();
    assert!(limited > n / 100 && limited < n / 2, "上限で止まった件 {limited}");
    assert!(moved > n / 2 && compared > n / 2 && deep > n / 20, "{moved}・{compared}・{deep}");
}

/// 合わない入力を、合わないまま字を 1 つずつ抜いて縮める。
fn shrunk(mut data: Vec<u8>) -> Vec<u8> {
    let mut at = 2;
    while at < data.len() {
        let mut less = data.clone();
        less.remove(at);
        if bidi_ops(&less).check == Check::Ok {
            at += 1;
        } else {
            (data, at) = (less, 2);
        }
    }
    data
}

/// 乱数で並べた字を、逐語の書き方と照らす：重みの付け方を並びごとに変える（全部から・囲みと括弧だけ・数字とその記号だけ・
/// 上書きと括弧と記号だけ・決まった数種だけ）。
#[test]
fn random_texts_match_the_rules() {
    let isolates =
        [L, R, AL, EN, NSM, WS, ON, LRI, RLI, FSI, FSI, PDI, PDI, PDI, OPEN, CLOSE, SQUARE, SQUARE_CLOSE, BN];
    let numbers = [L, R, AL, EN, EN, AN, CS, CS, 16, ET, ET, NSM, NSM, BN, ON, WS, LRO, RLO, PDF, LRE, RLE];
    let forced = [L, R, EN, NSM, NSM, ON, BN, OPEN, CLOSE, SQUARE, SQUARE_CLOSE, LRO, RLO, RLE, PDF, PDF, RLI, PDI];
    let mut rng = ChaCha::from_u64(0x5eed_0602);
    let mut moved = 0;
    let runs: usize = std::env::var("SUMIE_BIDI_RUNS").ok().map_or(10_000, |s| s.parse().unwrap());
    for n in 0..runs {
        let few: Vec<u8> = (0..4).map(|_| rng.below(64) as u8).collect();
        let longest = if rng.below(8) == 0 { 192 } else { 24 };
        let len = 1 + rng.below(longest) as usize;
        let mut data = vec![PICK | rng.below(4) as u8, 0];
        for _ in 0..len {
            data.push(match n % 5 {
                0 => rng.below(64) as u8,
                1 => isolates[rng.below(isolates.len() as u64) as usize],
                2 => numbers[rng.below(numbers.len() as u64) as usize],
                3 => forced[rng.below(forced.len() as u64) as usize],
                _ => few[rng.below(4) as usize],
            });
        }
        let out = bidi_ops(&data);
        assert!(out.check == Check::Ok && out.compared, "{n} 件目：{:?} {:?}", out.check, shrunk(data));
        moved += usize::from(out.moved > 0);
    }
    assert!(moved > runs / 3, "{moved}");
}

/// 深さの上限の前後での、あふれた埋め込みと囲みの数え方（X2〜X7）：深い入れ子の後ろに、制御の字と括弧を乱数でつなぐ。
#[test]
fn overflows_match_the_rules() {
    let picks = [LRE, RLE, LRO, RLO, LRI, RLI, FSI, PDF, PDF, PDF, PDI, PDI, PDI, L, R, EN, ON, OPEN, CLOSE];
    let mut rng = ChaCha::from_u64(0x5eed_0604);
    let mut deep = 0;
    for n in 0..4_000 {
        let start = [LRE, RLE, LRO, RLO, LRI, RLI][rng.below(6) as usize];
        let mut data = vec![PICK | rng.below(2) as u8, 0];
        data.extend(std::iter::repeat_n(start, 58 + rng.below(8) as usize));
        for _ in 0..rng.below(40) {
            data.push(picks[rng.below(picks.len() as u64) as usize]);
        }
        let out = bidi_ops(&data);
        assert!(out.check == Check::Ok && out.compared, "{n} 件目：{:?} {:?}", out.check, shrunk(data));
        deep += usize::from(out.deepest >= 124);
    }
    assert!(deep > 1_500, "{deep}");
}

/// 段の並びだけの見た目の順を、段ごとに裏返す書き方と照らす。
#[test]
fn random_levels_match_reversal() {
    let mut rng = ChaCha::from_u64(0x5eed_0603);
    for n in 0..20_000 {
        let top = [2, 3, 5, 9, 126, 256][n % 6];
        let longest = if rng.below(16) == 0 { 512 } else { 20 };
        let len = rng.below(longest) as usize;
        let data: Vec<u8> = [LEVELS, 0].into_iter().chain((0..len).map(|_| rng.below(top) as u8)).collect();
        let out = bidi_ops(&data);
        assert_eq!((out.check, out.chars), (Check::Ok, len), "{n} 件目 {data:?}");
    }
}

/// 決まった回数だけ読んだら立つ中止の印。
struct AfterCalls(AtomicU32);

impl Cancel for AfterCalls {
    fn cancelled(&self) -> bool {
        self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// 同じ番号の並びを `n` 字まで繰り返した入力。
fn repeated(flags: u8, p: &[u8], n: usize) -> Vec<u8> {
    [PICK | flags, 0].into_iter().chain(p.iter().copied().cycle().take(n)).collect()
}

/// 途中で止めても、印が立った次の確かめで返り、確保を全部返す。止まる前に終われば、止めないときと同じ。
#[test]
fn bidi_survives_cancellation() {
    let data = repeated(AUTO, &[L, FSI, OPEN, AL, EN, CS, EN, NSM, CLOSE, PDI, RLE, L, WS, PDF, TAB, BN], 20_000);
    let full = bidi_ops(&data);
    assert_eq!(full.check, Check::Ok);
    let polls = u32::try_from(full.work >> 16).unwrap();
    assert!(polls > 20, "{polls}");
    let mut cancelled = 0;
    for calls in (0..12).chain([polls / 2, polls - 1, polls + 2]) {
        let (out, heap) = measure(|| bidi_ops_with(&data, &AfterCalls(AtomicU32::new(calls))));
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

/// 長い並び（10 万字）を 128 KiB のスタックで通す：囲みの始めだけ・終わりだけ・開く括弧だけ・閉じる括弧の探しの最悪・1 字ごとの段の
/// 区切り・深い段と浅い段の行き来など。どれも手間は長さにほぼ比例する（2 乗にならない）。
#[test]
fn long_runs_on_a_small_stack() {
    // 開く括弧が 64 個になると探しをやめるので、囲みで分ける
    let scans: Vec<u8> = [&[RLI][..], &[OPEN; 63], &[SQUARE_CLOSE; 935], &[PDI]].concat();
    let dives: Vec<u8> = [&[RLI; 62][..], &[L], &[PDI; 62], &[L]].concat();
    let texts: [&[u8]; 24] = [
        &[FSI],
        &[LRI],
        &[RLI],
        &[PDI],
        &[OPEN],
        &[CLOSE],
        &[OPEN, CLOSE],
        &[OPEN, L, SQUARE, R, SQUARE_CLOSE, CLOSE],
        &scans,
        &dives,
        &[RLI, PDI],
        &[FSI, L, PDI],
        &[LRI, R, PDI, RLI, L, PDI],
        &[RLE, L, PDF, R],
        &[RLO],
        &[PDF],
        &[NSM],
        &[ET],
        &[EN, CS],
        &[ON],
        &[WS],
        &[BN],
        &[PARAGRAPH, RLI, R],
        &[TAB, WS],
    ];
    for p in texts {
        for flags in [0, RTL, AUTO] {
            let run = |n: usize| {
                let data = repeated(flags, p, n);
                let out = on_small_stack(move || bidi_ops(&data));
                assert_eq!((out.check, out.limited, out.chars), (Check::Ok, false, n), "{p:?}");
                out.work
            };
            let (short, long) = (run(10_000), run(100_000));
            assert!(long < 11 * short, "{p:?}：1 万字 {short}・10 万字 {long}");
        }
    }
    // 段だけの並び：上り・下り・行き来
    let up_down: Vec<u8> = (0..=255).chain((0..255).rev()).collect();
    for p in [&up_down[..], &[1, 2], &[0, 255], &[255, 254, 253, 0]] {
        let run = |n: usize| {
            let data: Vec<u8> = [LEVELS, 0].into_iter().chain(p.iter().copied().cycle().take(n)).collect();
            let out = on_small_stack(move || bidi_ops(&data));
            assert_eq!((out.check, out.chars), (Check::Ok, n), "{p:?}");
            out.work
        };
        let (short, long) = (run(10_000), run(100_000));
        assert!(long < 11 * short, "{p:?}：1 万 {short}・10 万 {long}");
    }
}
