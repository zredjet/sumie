//! OpenType の組版（GDEF・GSUB・GPOS・`kern`。M5 の単位 O）の、種つきの変異・爆弾・中止・小さいスタックの試験。確かめの中身は
//! `sumie::fuzzing::shape_ot`（ファズの対象と同じ）。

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

use sumie::fuzzing::{Check, OT_TAIL, OtInput, OtOutcome, ot_shape, shape_ot};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource, Never};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::ot::hostile::{TAIL, bombs, seeds};
use sumie_testkit::stack::on_small_stack;

fn set_of(file: &[u8]) -> Option<FontSet> {
    let sources = [FontSource { key: FontKey([1; 32]), data: Arc::new(file.to_vec()) }];
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).ok().filter(|s| !s.is_empty())
}

/// 種を、書体のファイルと終わりのバイトに分ける。
fn split(seed: &[u8]) -> (Vec<u8>, [u8; OT_TAIL]) {
    let (file, tail) = seed.split_at(seed.len() - TAIL);
    (file.to_vec(), tail.try_into().unwrap())
}

/// 変異 1 件：GDEF・GSUB・GPOS・`kern` のどれか 1 つの表の中に、1〜4 か所、1・2 バイトを端の数・元の値 ± 1・乱数に書き換える。字の
/// 並びと求めも替える。
fn mutated(rng: &mut ChaCha, seed: &[u8]) -> (Vec<u8>, [u8; OT_TAIL]) {
    let (mut f, mut tail) = split(seed);
    let number = |b: &[u8]| b.iter().fold(0usize, |v, &b| v << 8 | usize::from(b));
    let rows: Vec<(usize, usize)> = (12..12 + 16 * number(&f[4..6]))
        .step_by(16)
        .filter(|&r| [b"GDEF", b"GSUB", b"GPOS", b"kern"].iter().any(|t| &f[r..r + 4] == *t))
        .map(|r| (number(&f[r + 8..r + 12]), number(&f[r + 12..r + 16])))
        .collect();
    let (at, len) = *rng.pick(&rows).unwrap();
    for _ in 0..rng.range(1, 4) {
        let size = 1 + usize::try_from(rng.below(2)).unwrap();
        // 半分は、位置と数の並ぶ頭の 96 バイトに
        let room = if rng.chance(1, 2) { (len - size).min(96) } else { len - size };
        let k = at + usize::try_from(rng.below(room as u64 + 1)).unwrap();
        let old = number(&f[k..k + size]) as u32;
        let new = match rng.below(6) {
            0 => 0,
            1 => u32::MAX,
            2 => old.wrapping_add(1),
            3 => old.wrapping_sub(1),
            4 => old ^ 1 << rng.below(8 * size as u64),
            _ => rng.next_u32(),
        };
        f[k..k + size].copy_from_slice(&new.to_be_bytes()[4 - size..]);
    }
    for b in &mut tail {
        if rng.chance(1, 4) {
            *b = rng.below(256) as u8;
        }
    }
    (f, tail)
}

/// 確かめを通り、数えた確保 = ヒープの確保、返し忘れなし（`twice` なら、2 度目も同じ）。
fn check(what: &str, twice: bool, run: &dyn Fn() -> OtOutcome) -> OtOutcome {
    let (out, heap) = measure(run);
    heap_matches(what, &out, &heap);
    assert_eq!((out.check, out.cancelled, out.limited), (Check::Ok, false, false), "{what} {out:?}");
    if twice {
        assert_eq!(run(), out, "{what}：2 度目");
    }
    out
}

fn heap_matches(what: &str, out: &OtOutcome, heap: &Heap) {
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn seed_dir() -> String {
    format!("{}/../../fuzz/seeds/shape_ot", env!("CARGO_MANIFEST_DIR"))
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）。書き直すのは `write_shape_ot_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    assert_eq!(TAIL, OT_TAIL);
    let want = seeds();
    for (name, data) in &want {
        assert!(std::fs::read(format!("{}/{name}", seed_dir())).unwrap() == *data, "{name}");
    }
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_shape_ot_seeds() {
    std::fs::create_dir_all(seed_dir()).unwrap();
    for (name, data) in seeds() {
        std::fs::write(format!("{}/{name}", seed_dir()), data).unwrap();
    }
}

/// 表の変異。
#[test]
fn shaping_survives_seeded_mutations() {
    let seeds = seeds();
    let mut rng = ChaCha::from_u64(0x5eed_0710);
    let (mut shaped, mut changed, mut most) = (0usize, 0usize, 0u64);
    let n = 12_000;
    for k in 0..n {
        let (name, seed) = &seeds[k % seeds.len()];
        let (file, tail) = mutated(&mut rng, seed);
        let Some(fonts) = set_of(&file) else { continue };
        let what = format!("{k} 件目（{name}）");
        let out = check(&what, k % 8 == 0, &|| shape_ot(&fonts, &tail, &Never));
        shaped += 1;
        changed += usize::from(out.steps > out.plan_steps + out.chars as u64);
        most = most.max(out.work);
    }
    assert!(shaped > n * 9 / 10 && changed > n / 2, "{shaped} {changed} {most} / {n}");
}

/// 爆弾の書体を、その字の並びで組む求め。
fn on_bomb(fonts: &FontSet, text: &str, cancel: &dyn Cancel) -> OtOutcome {
    let all = [b"ccmp", b"kern", b"liga", b"mark", b"rvrn", b"ss01", b"ss02"].map(|t| (*t, 1, 0, false));
    let input = OtInput {
        text,
        scripts: &[*b"latn"],
        langs: &[],
        features: &all,
        ranges: &[],
        coords: &[0, -1],
        join_marks: true,
        hide: false,
    };
    ot_shape(fonts, 0, &input, cancel, &mut |_| ())
}

/// 爆弾は、版に入る頭打ちで続く：断らず、落ちず、手間は歩数の持ち分で抑えられる。
#[test]
fn bombs_stop_at_the_limits() {
    for (name, font, text) in bombs(1000) {
        let fonts = set_of(&font.build()).unwrap();
        let out = check(name, true, &|| on_bomb(&fonts, &text, &Never));
        println!("{name}：{out:?}");
        let chars = text.chars().count() as u64;
        let most = 80 * ((chars << 10) + (1 << 14)) + 64 * ((1 << 14) + 33 * chars + (1 << 10)) + (1 << 14);
        assert!(out.work <= most, "{name} {out:?}");
        let hit = (out.capped, out.complex, out.exhausted);
        let want = match name {
            "doubling" | "nested-doubling" => (true, false, false),
            "shared-features" | "repeated-feature" => (false, true, false),
            // 飛ばす字形は lookup ごとに 1 度しか見ないので、頭打ちに届かない
            "far-pairs" => (false, false, false),
            _ => (false, false, true),
        };
        assert_eq!(hit, want, "{name} {out:?}");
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

/// 途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn shaping_survives_cancellation() {
    let mut checked = 0;
    for (name, font, text) in bombs(60) {
        let fonts = set_of(&font.build()).unwrap();
        let full = on_bomb(&fonts, &text, &Never);
        let checks = u32::try_from(full.work >> 16).unwrap();
        for calls in (0..checks).step_by(usize::try_from(checks / 8 + 1).unwrap()) {
            let c = AfterCalls { left: AtomicU32::new(calls) };
            let (out, heap) = measure(|| on_bomb(&fonts, &text, &c));
            assert_eq!((out.check, out.cancelled, heap.current), (Check::Ok, true, 0), "{name}：{calls} 回で中止");
            assert!(out.work < (u64::from(calls) + 2) << 16, "{name}：{calls} 回で {} 単位まで回った", out.work);
            checked += 1;
        }
    }
    assert!(checked > 40, "{checked}");
}

/// 種と爆弾を、128 KiB のスタックで組む。
#[test]
fn shaping_on_a_small_stack() {
    for (name, seed) in seeds() {
        let (file, tail) = split(&seed);
        let out = on_small_stack(move || shape_ot(&set_of(&file).unwrap(), &tail, &Never));
        assert_eq!(out.check, Check::Ok, "{name}");
    }
    for (name, font, text) in bombs(60) {
        let file = font.build();
        let out = on_small_stack(move || on_bomb(&set_of(&file).unwrap(), &text, &Never));
        assert_eq!(out.check, Check::Ok, "{name}");
    }
}
