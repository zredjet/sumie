//! AAT の組版（`text::aat`。M5 の単位 K）の、種つきの変異・歩数の頭打ち・中止・小さいスタックの試験。確かめの中身は
//! `sumie::fuzzing::aat_shape`。値（字形・まとまり・位置）は `text/aat/` の中の試験と `aat_fonts.rs` が確かめる。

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

use sumie::fuzzing::{AatInput, AatOutcome, Check, ShapedGlyph, aat_shape};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource, Never};
use sumie_testkit::alloc::{assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::aat::{Case, seeds, table_of};
use sumie_testkit::stack::on_small_stack;

fn set_of(font: &[u8]) -> FontSet {
    let source = FontSource { key: FontKey([1; 32]), data: Arc::new(font.to_vec()) };
    FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap()
}

fn shape(set: &FontSet, case: &Case<'_>, cancel: &dyn Cancel, out: &mut dyn FnMut(ShapedGlyph)) -> AatOutcome {
    let input = AatInput {
        text: &case.text,
        features: &case.features,
        lang: case.lang,
        classes: &case.classes,
        point_size: Some(case.size),
        rtl: case.rtl,
        turned: case.turned,
    };
    aat_shape(set, 0, &input, cancel, out)
}

/// 組んだ字形の全部のダイジェスト（FNV-1a。確保しない）。
struct Digest(u64);

impl Digest {
    const NEW: Digest = Digest(0xcbf2_9ce4_8422_2325);

    fn eat(&mut self, v: u32) {
        v.to_le_bytes().iter().for_each(|&b| self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    }

    fn glyph(&mut self, g: ShapedGlyph) {
        self.eat(g.glyph);
        self.eat(g.cluster);
        g.advance.iter().chain(&g.offset).for_each(|&v| self.eat(v.cast_unsigned()));
    }
}

/// 1 件を組む：確かめが通り、ヒープの確保が数えたものとちょうど同じで、2 度目も同じ結果。
fn run(what: &str, data: &[u8]) -> Option<AatOutcome> {
    let case = Case::read(data)?;
    let set = set_of(case.font);
    let once = || {
        let mut digest = Digest::NEW;
        let out = shape(&set, &case, &Never, &mut |g| digest.glyph(g));
        (out, digest.0)
    };
    let (first, heap) = measure(once);
    let out = first.0;
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(&heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    assert_eq!(once(), first, "{what}");
    Some(out)
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）。書き直すのは `write_shape_aat_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    let dir = format!("{}/../../fuzz/seeds/shape_aat", env!("CARGO_MANIFEST_DIR"));
    for (name, data) in seeds() {
        let file = std::fs::read(format!("{dir}/{name}")).unwrap_or_else(|e| panic!("shape_aat/{name}：{e}"));
        assert!(file == data, "shape_aat/{name}");
    }
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_shape_aat_seeds() {
    let dir = format!("{}/../../fuzz/seeds/shape_aat", env!("CARGO_MANIFEST_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, data) in seeds() {
        std::fs::write(format!("{dir}/{name}"), data).unwrap();
    }
}

/// 種そのもの：どれも組めて、留まり続ける機械だけが途中でやめる。
#[test]
fn seeds_reach_every_path() {
    let (mut stopped, mut capped) = (Vec::new(), Vec::new());
    for (name, data) in seeds() {
        let out = run(&name, &data).unwrap();
        assert!(out.shaped, "{name}");
        if out.stopped {
            stopped.push(name.clone());
        }
        if out.capped {
            capped.push(name);
        }
    }
    let named = |all: &[String], prefix: &str| all.iter().filter(|n| n.starts_with(prefix)).count();
    assert_eq!((named(&stopped, "stuck-"), named(&capped, "stuck-insert")), (8, 1), "{stopped:?}・{capped:?}");
    println!("途中でやめた {stopped:?}・そのうち字形の数 {capped:?}");
}

/// 組んだ結果が、どのターゲットでも同じ（D1）：種の全部の、字形・まとまり・位置・印と、歩数のダイジェスト。値を変える変更をしたら、版の
/// 規則（determinism.md §8）を確かめて書き直す（歩数の数え方も、持ち分に当たる所を決めるので値に入る）。
#[test]
fn shapes_have_the_pinned_values() {
    let (mut shapes, mut steps) = (Digest::NEW, Digest::NEW);
    for (_, data) in seeds() {
        let case = Case::read(&data).unwrap();
        let out = shape(&set_of(case.font), &case, &Never, &mut |g| shapes.glyph(g));
        shapes.eat(u32::from(out.capped) | u32::from(out.stopped) << 1);
        steps.eat(u32::try_from(out.steps).unwrap());
    }
    assert_eq!(format!("{:016x} {:016x}", shapes.0, steps.0), "37720643d8b121d6 c31a02432e74cda6");
}

/// 変異 1 件：3 件に 2 件は、`tags` の表のどれか 1 つの中だけに手を入れる。1〜4 か所の 1・2・4 バイトを、端の数か、小さな数か、乱数か、
/// 元の値 ± 1 に書き換え、ときどき終わりを切る。
fn mutated(rng: &mut ChaCha, seed: &[u8], tags: &[&[u8; 4]]) -> Vec<u8> {
    let mut f = seed.to_vec();
    let below = |rng: &mut ChaCha, n: usize| usize::try_from(rng.below(n as u64)).unwrap();
    let mut place = 0..f.len();
    if let Some(table) = table_of(Case::read(seed).unwrap().font, tags[below(rng, tags.len())])
        && !table.is_empty()
        && !rng.chance(1, 3)
    {
        let at = table.as_ptr().addr() - seed.as_ptr().addr();
        place = at..at + table.len();
    }
    for _ in 0..rng.range(1, 4) {
        let size = 1usize << rng.below(3);
        let Some(room) = place.len().checked_sub(size) else { break };
        let at = place.start + below(rng, room + 1);
        let slot = &mut f[at..at + size];
        let old = slot.iter().fold(0u32, |v, &b| v << 8 | u32::from(b));
        let new = match rng.below(7) {
            0 => 0,
            1 => u32::MAX,
            2 => 0x8000_0000 >> (32 - 8 * size),
            3 => old.wrapping_add(1),
            4 => old.wrapping_sub(1),
            5 => rng.next_u32() % 32,
            _ => rng.next_u32(),
        };
        slot.copy_from_slice(&new.to_be_bytes()[4 - size..]);
    }
    if rng.chance(1, 16) {
        f.truncate(below(rng, seed.len() + 1));
    }
    f
}

/// 種を `n` 件に変えて組む。組めたもの・途中でやめたもののどちらも出ること。
fn mutate(n: usize, seed: u64, tags: &[&[u8; 4]]) {
    let seeds = seeds();
    let mut rng = ChaCha::from_u64(seed);
    let (mut shaped, mut stopped, mut capped) = (0usize, 0usize, 0usize);
    for k in 0..n {
        let (name, seed) = &seeds[k % seeds.len()];
        let case = mutated(&mut rng, seed, tags);
        let Some(out) = run(&format!("{k} 件目（{name}）"), &case) else { continue };
        shaped += usize::from(out.shaped);
        stopped += usize::from(out.stopped);
        capped += usize::from(out.capped);
    }
    println!("組めた {shaped}・途中でやめた {stopped}（字形の数 {capped}） / {n}");
    assert!(shaped > n / 2 && stopped > n / 100 && capped > n / 200, "{shaped} {stopped} {capped} / {n}");
}

const SUBSTITUTION: &[&[u8; 4]] = &[b"morx", b"morx", b"morx", b"feat", b"ltag", b"cmap"];
const POSITIONING: &[&[u8; 4]] = &[b"kerx", b"kerx", b"kern", b"ankr", b"trak", b"hmtx"];

#[test]
fn substitution_survives_seeded_mutations() {
    mutate(1500, 0x5eed_0701, SUBSTITUTION);
}

#[test]
fn more_substitution_survives_seeded_mutations() {
    mutate(1500, 0x5eed_0703, SUBSTITUTION);
}

#[test]
fn positioning_survives_seeded_mutations() {
    mutate(1500, 0x5eed_0702, POSITIONING);
}

#[test]
fn more_positioning_survives_seeded_mutations() {
    mutate(1500, 0x5eed_0704, POSITIONING);
}

/// 留まり続ける機械は、歩数の持ち分を使い切って止まり、手間が見積もりの式の内で終わる。長い並びでも同じ。
#[test]
fn stuck_machines_end_at_the_step_limit() {
    for (name, data) in seeds().into_iter().filter(|s| s.0.starts_with("stuck-")) {
        let mut case = Case::read(&data).unwrap();
        for chars in [1, 40, 300] {
            case.text = "ABCDEF".chars().cycle().take(chars).collect();
            let set = set_of(case.font);
            let mut glyphs = 0;
            let out = shape(&set, &case, &Never, &mut |_| glyphs += 1);
            assert_eq!(out.check, Check::Ok, "{name}・{chars}");
            // 初めの字 A にもクラスがあるのは `stuck-replaced` だけ
            assert_eq!(out.stopped, chars > 1 || name == "stuck-replaced", "{name}・{chars}");
            let most = if name.starts_with("stuck-insert") { chars * 32 + 1024 } else { chars };
            assert!(glyphs > 0 && glyphs <= most, "{name}・{chars}：{glyphs}");
        }
    }
}

/// 組む途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn shaping_survives_cancellation() {
    let mut checked = 0;
    for (name, data) in seeds().into_iter().filter(|s| s.0.starts_with("stuck-") || s.0.starts_with("all-")) {
        let mut case = Case::read(&data).unwrap();
        case.text = "ABCDEFGHIJKLMNOP".chars().cycle().take(250).collect();
        let set = set_of(case.font);
        let full = shape(&set, &case, &Never, &mut |_| {});
        let checks = u32::try_from(full.work >> 16).unwrap();
        for calls in (0..checks).step_by(usize::try_from(checks / 6 + 1).unwrap()) {
            let c = AfterCalls { left: AtomicU32::new(calls) };
            let (out, heap) = measure(|| shape(&set, &case, &c, &mut |_| {}));
            assert_eq!((out.check, out.cancelled, heap.current), (Check::Ok, true, 0), "{name}：{calls} 回で中止");
            checked += 1;
        }
    }
    assert!(checked >= 20, "{checked}");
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

/// 種を、128 KiB のスタックで組む。
#[test]
fn shaping_on_a_small_stack() {
    for (name, data) in seeds() {
        let set = set_of(Case::read(&data).unwrap().font);
        let out = on_small_stack(move || shape(&set, &Case::read(&data).unwrap(), &Never, &mut |_| {}));
        assert_eq!(out.check, Check::Ok, "{name}");
    }
}
