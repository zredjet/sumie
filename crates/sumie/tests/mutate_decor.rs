//! 飾りの線と基準線（`text::decor`・`text::baseline`。M6 の単位 D）の、種つきの変異・中止・小さいスタックの試験。入り口は `fuzzing::decor_ops`
//! （ファズの対象 `decor` と同じ）で、墨の範囲と残した矩形の、別の書き方との照らしはその中でする。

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
use sumie::fuzzing::{Check, DecorOutcome, decor_ops, decor_ops_with};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::mutate::cases;
use sumie_testkit::stack::on_small_stack;

/// 頭の 1 バイト目の旗（`fuzzing::decor_ops`）：手間の上限を 2 バイト目で小さくする。
const LIMIT: u8 = 0x80;

/// 入力の組み立て：`fuzzing::DecorBytes` の読む順に、バイトと数を並べる。
#[derive(Clone)]
struct Input(Vec<u8>);

impl Input {
    fn bytes(mut self, b: &[u8]) -> Input {
        self.0.extend_from_slice(b);
        self
    }

    /// 1/64 の倍数（±512 の内）
    fn num(self, v: f64) -> Input {
        let [a, b] = ((v * 64.0) as i16).to_le_bytes();
        self.bytes(&[8, a, b])
    }

    fn nums(self, v: &[f64]) -> Input {
        v.iter().fold(self, |s, &v| s.num(v))
    }
}

/// 頭：大きさ `px`・上 `up`・下 `down`、`text` の基準線の種類 `text`、`y` ＝ 60、`x` ＝ 20、長さ `len`。`lines` は（種類・形・太さの選びのバイト列）。
fn head(px: f64, up: f64, down: f64, text: u8, len: f64, lines: &[(u8, u8, &[u8])]) -> Input {
    let start = Input(vec![0, 0])
        .nums(&[px, 1.0]) // 大きさと倍率
        .bytes(&[0])
        .nums(&[0.5, 0.0, 0.0]) // x の高さ
        .nums(&[up, down])
        .bytes(&[1, 2]) // baseline-shift が 1 つ
        .num(2.3)
        .bytes(&[0, text, 0, 0]) // own はなし、text、align はなし、丸める
        .num(60.0)
        .nums(&[20.0, len, 0.0, 0.25, 0.5]) // x・長さ・lead・平行移動
        .bytes(&[0, 1, 1, b'j', b'a', 0x41, 0, 0]); // 寄せる・伸ばさない・画素に丸める・言語・文字
    lines
        .iter()
        .fold(start.bytes(&[lines.len() as u8 - 1]), |s, (kind, style, thick)| s.bytes(&[*kind, *style]).bytes(thick))
}

/// 字 1 つ：頭から `at` の所に、上の端が `top` の四角と、曲線の足。
fn glyph(input: Input, at: f64, top: f64, curve: u8) -> Input {
    let s = input.num(at).num(1.0).nums(&[1.0, top]).bytes(&[4]);
    let s = s.nums(&[9.0, top]).bytes(&[0]).nums(&[9.0, -7.0]).bytes(&[0]);
    match curve {
        1 => s.nums(&[1.0, -7.0]).bytes(&[1]).nums(&[5.0, -12.0]),
        _ => s.nums(&[1.0, -7.0]).bytes(&[2]).nums(&[8.0, -14.0, 2.0, 3.0]),
    }
    .nums(&[1.0, top])
    .bytes(&[0])
}

const AUTO: &[u8] = &[0];
/// 太さ 3 px・0 px（長さ）
const THREE: &[u8] = &[3, 0, 3];
const ZERO: &[u8] = &[3, 0, 0];

/// fuzz/seeds/decor と同じもの（名前と中身。書き直すのは `write_decor_seeds`）。
fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let glyphs = |s: Input| glyph(glyph(glyph(s, 0.0, 6.0, 1), 14.0, 40.0, 2), 40.0, 6.0, 1);
    let one = |style: u8, thick: &[u8]| glyphs(head(20.0, 16.0, 4.0, 0, 80.0, &[(0, style, thick)])).0;
    let mut limited = one(3, THREE);
    limited[..2].copy_from_slice(&[LIMIT, 9]);
    let wild: Vec<u8> = (0..16u8).flat_map(|k| [15 | k << 4; 3]).collect();
    vec![
        ("empty", vec![]),
        ("solid", one(0, AUTO)),
        ("double", one(1, THREE)),
        ("dotted", one(2, THREE)),
        ("dashed", one(3, AUTO)),
        ("wavy", one(4, THREE)),
        ("zero", one(4, ZERO)),
        ("over-middle", glyphs(head(27.0, 25.0, 6.0, 1, 90.0, &[(2, 2, &[3, 0, 5])])).0),
        ("central", glyphs(head(16.0, 13.0, 4.0, 2, 64.0, &[(0, 3, THREE), (2, 0, AUTO), (4, 4, THREE)])).0),
        (
            "nested",
            glyphs(head(20.0, 16.0, 4.0, 0, 90.0, &[(0, 0, THREE), (0, 3, THREE), (0, 4, AUTO), (0, 1, THREE)])).0,
        ),
        ("wild", [&[0, 0][..], &wild, &one(2, AUTO)].concat()),
        ("limited", limited),
    ]
}

/// 変異で差し込む断片（狙った数・線と字の頭）。
const DICT: &[&[u8]] = &[
    &[0x0f],
    &[0x8f],
    &[0x6f],
    &[0xaf],
    &[0xbf],
    &[0xdf],
    &[8, 0, 0],
    &[8, 0x20, 0],
    &[14, 0, 0, 0, 0, 0, 0, 0xf0, 0x43],
    &[0, 2, 3],
    &[2, 4, 0],
    &[0, 3, 2, 8, 0x30, 0],
];

fn assert_ok(out: &DecorOutcome, heap: &Heap, what: &str) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_eq!(heap.total, out.charged_total, "{what}：確保の合計が、数えた合計と違う");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn seed_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/decor")
}

/// fuzz/seeds/decor の種が、ここの種と同じ（ずれない）。
#[test]
fn fuzz_seeds_match_decor_seeds() {
    let want = seeds();
    for (name, data) in &want {
        assert_eq!(&std::fs::read(seed_dir().join(name)).unwrap(), data, "{name}");
    }
    assert_eq!(std::fs::read_dir(seed_dir()).unwrap().count(), want.len());
}

#[test]
#[ignore = "手で回す：種を変えたときに、fuzz/seeds/decor を書き直す"]
fn write_decor_seeds() {
    std::fs::create_dir_all(seed_dir()).unwrap();
    for (name, data) in seeds() {
        std::fs::write(seed_dir().join(name), data).unwrap();
    }
}

/// 種そのもの：線を引き、字の墨で切れ目ができ、確かめの終わりまで届く。
#[test]
fn seeds_reach_the_end() {
    for (name, data) in seeds() {
        let (out, heap) = measure(|| decor_ops(&data));
        assert_ok(&out, &heap, name);
        assert_eq!(out.limited, name == "limited", "{name}");
        if !matches!(name, "empty" | "wild" | "limited") {
            assert!(out.lines > 0 && out.inks > 0 && out.cuts > 0 && out.rects > 1, "{name}：{out:?}");
        }
    }
    let nested = seeds().into_iter().find(|(name, _)| *name == "nested").unwrap().1;
    let out = decor_ops(&nested);
    assert!(out.lines == 4 && out.cuts > out.inks, "外の線の切れ目が後の線に残る：{out:?}");
}

#[test]
fn decor_survives_seeded_mutations() {
    let seeds = seeds();
    let seeds: Vec<&[u8]> = seeds.iter().map(|(_, d)| &d[..]).collect();
    let all = cases(0x5eed_0d01, 30_000, &seeds, DICT, 500);
    let [mut limited, mut inks, mut cuts, mut nested] = [0usize; 4];
    for (n, case) in all.iter().enumerate() {
        let (out, heap) = measure(|| decor_ops(case));
        assert_ok(&out, &heap, &format!("{n} 件目 {case:02x?}"));
        limited += usize::from(out.limited);
        inks += usize::from(out.inks > 0);
        cuts += usize::from(out.cuts > 0 && out.rects > 1);
        nested += usize::from(out.lines > 1 && out.cuts > out.inks);
    }
    let n = all.len();
    assert!(limited > n / 200 && limited < n / 2, "上限で止まった件 {limited}");
    assert!(inks > n / 5 && cuts > n / 8 && nested > n / 100, "{n} 件のうち {inks}・{cuts}・{nested}");
}

/// ふつうの大きさの数だけで組んだ乱数の入力。どれも墨の範囲と残した矩形を別の書き方と照らす。
#[test]
fn random_lines_match_the_plain_form() {
    let mut rng = ChaCha::from_u64(0x5eed_0d02);
    let (mut inks, mut rects) = (0usize, 0usize);
    for n in 0..20_000 {
        let mut u = |n: u64| rng.below(n) as f64;
        let (px, up, down, text, len) = (u(40) + 6.0, u(40), u(12), u(7) as u8, u(400));
        let thick: Vec<Vec<u8>> = (0..4)
            .map(|_| match u(3) as u8 {
                0 => vec![0],
                1 => vec![2, 6, u(40) as u8],
                _ => vec![3, 0, u(20) as u8],
            })
            .collect();
        let lines: Vec<(u8, u8, &[u8])> =
            thick.iter().take(1 + u(4) as usize).map(|t| (u(5) as u8, u(5) as u8, &t[..])).collect();
        let mut s = head(px, up, down, text, len, &lines);
        for _ in 0..1 + u(8) as u64 {
            s = s.num(u(12_000) / 64.0).num(0.5 + u(64) / 64.0);
            s = s.nums(&[u(20) - 10.0, u(3000) / 64.0 - 23.0]);
            let segs = 1 + u(8) as u8;
            s = s.bytes(&[segs]);
            for _ in 0..segs {
                let mut p = || [u(1280) / 64.0 - 10.0, u(3000) / 64.0 - 23.0];
                let (a, b, c) = (p(), p(), p());
                let verb = u(3) as u8;
                s = s.nums(&a).bytes(&[verb]);
                s = match verb {
                    0 => s,
                    1 => s.nums(&b),
                    _ => s.nums(&b).nums(&c),
                };
            }
        }
        let out = decor_ops(&s.0);
        assert_eq!(out.check, Check::Ok, "{n} 件目 {:02x?}", s.0);
        inks += usize::from(out.inks > 0);
        rects += usize::from(out.rects > 2);
    }
    assert!(inks > 10_000 && rects > 5_000, "{inks}・{rects}");
}

/// 決まった回数だけ読んだら立つ中止の印。
struct AfterCalls(AtomicU32);

impl Cancel for AfterCalls {
    fn cancelled(&self) -> bool {
        self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// 手間の上限を 1 段ずつ変えても、初めから中止しても、確保を全部返す。小さいスタックで回る。
#[test]
fn decor_stops_anywhere() {
    on_small_stack(|| {
        for (name, data) in seeds() {
            for shift in 0..24u8 {
                let mut data = data.clone();
                if data.len() < 2 {
                    continue;
                }
                data[..2].copy_from_slice(&[LIMIT, shift]);
                let (out, heap) = measure(|| decor_ops(&data));
                assert_ok(&out, &heap, &format!("{name}：上限 2^{shift}"));
            }
            for calls in 0..3 {
                let (out, heap) = measure(|| decor_ops_with(&data, &AfterCalls(AtomicU32::new(calls))));
                assert_ok(&out, &heap, &format!("{name}：{calls} 回で中止"));
            }
        }
    });
}
