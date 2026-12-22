//! 書体の索引（`FontSet::new` が読む `cmap`・`name`・`OS/2`・`post`・`fvar`・`sbix`。M5 の単位 F）の、種つきの変異・中止・小さい
//! スタックの試験。確かめの中身は `sumie::fuzzing::font_set`・`font_cmap`（別の書き方の読み直しとの照らし）。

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

use sumie::fuzzing::{Check, FontIndexOutcome, font_cmap, font_set, font_set_with};
use sumie::{Cancel, FontKey, FontSource};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::{FontBuilder, cmap_seeds, cmap4_bomb, collection, named_font, set_seeds};
use sumie_testkit::stack::on_small_stack;

fn source(key: u8, data: &[u8]) -> FontSource {
    FontSource { key: FontKey([key; 32]), data: Arc::new(data.to_vec()) }
}

/// 試す入力を、壊れていない書体の前と後ろに置いた集まり（ファズの対象 `font_set` と同じ並び）。
fn around_good(data: &[u8]) -> [FontSource; 3] {
    let file = source(1, data);
    let good = source(2, &named_font("Good", "Regular", 400).build());
    let again = FontSource { key: FontKey([3; 32]), data: Arc::clone(&file.data) };
    [file, good, again]
}

/// 変異 1 件：3 件に 2 件は、`tags` の表のどれか 1 つの中だけに手を入れる（頭が壊れて止まる件を減らす）。1〜4 か所の
/// 1・2・4 バイトを、端の数か乱数か元の値 ± 1 に書き換え、ときどき終わりを切る。
fn mutated(rng: &mut ChaCha, seed: &[u8], tags: &[&[u8; 4]]) -> Vec<u8> {
    let mut f = seed.to_vec();
    let number = |b: &[u8]| b.iter().fold(0usize, |v, &b| v << 8 | usize::from(b));
    // 表の一覧の行を頭から探す（TTC でも、4 バイトの並びがそのまま見つかる）
    let tag = tags[usize::try_from(rng.below(tags.len() as u64)).unwrap()];
    let rows: Vec<usize> = (0..f.len().saturating_sub(16)).step_by(4).filter(|&k| &f[k..k + 4] == tag).collect();
    let mut place = 0..f.len();
    if !rows.is_empty() && !rng.chance(1, 3) {
        let row = rows[usize::try_from(rng.below(rows.len() as u64)).unwrap()];
        let at = number(&f[row + 8..row + 12]);
        let end = at.saturating_add(number(&f[row + 12..row + 16]));
        if at < end && end <= f.len() {
            place = at..end;
        }
    }
    for _ in 0..rng.range(1, 4) {
        let size = 1usize << rng.below(3);
        let Some(room) = place.len().checked_sub(size) else { break };
        // 半分は、数の並ぶ頭の 64 バイトに
        let room = if rng.chance(1, 2) { room.min(64) } else { room };
        let at = place.start + usize::try_from(rng.below(room as u64 + 1)).unwrap();
        let slot = &mut f[at..at + size];
        let old = u32::try_from(number(slot)).unwrap();
        let new = match rng.below(6) {
            0 => 0,
            1 => u32::MAX,
            2 => 0x8000_0000 >> (32 - 8 * size),
            3 => old.wrapping_add(1),
            4 => old.wrapping_sub(1),
            _ => rng.next_u32(),
        };
        slot.copy_from_slice(&new.to_be_bytes()[4 - size..]);
    }
    if rng.chance(1, 16) {
        f.truncate(usize::try_from(rng.below(f.len() as u64 + 1)).unwrap());
    }
    f
}

/// 数えた確保 = ヒープの確保、返し忘れなし。
fn check(what: &str, out: &FontIndexOutcome, heap: &Heap) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn seeds_of(target: &str) -> Vec<(String, Vec<u8>)> {
    let dir = format!("{}/../../fuzz/seeds/{target}", env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .map(|e| (e.file_name().into_string().unwrap(), std::fs::read(e.path()).unwrap()))
        .collect();
    files.sort();
    files
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）。書き直すのは `write_font_index_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    for (target, want) in [("font_set", set_seeds()), ("font_cmap", cmap_seeds())] {
        let files = seeds_of(target);
        for (name, data) in want {
            let file = files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("{target}/{name} がない"));
            assert!(file.1 == data, "{target}/{name}");
        }
    }
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_font_index_seeds() {
    for (target, seeds) in [("font_set", set_seeds()), ("font_cmap", cmap_seeds())] {
        let dir = format!("{}/../../fuzz/seeds/{target}", env!("CARGO_MANIFEST_DIR"));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, data) in seeds {
            std::fs::write(format!("{dir}/{name}"), data).unwrap();
        }
    }
}

/// 種そのもの：確かめが通り、狙った道（登録・飛ばし・頭打ち・名前）を通る。
#[test]
fn seeds_reach_every_path() {
    for (name, data) in seeds_of("font_set") {
        let sources = around_good(&data);
        let (out, heap) = measure(|| font_set(&sources));
        check(&name, &out, &heap);
        let want = match name.as_str() {
            "collection-shared" => (5, 0),
            "collection-too-complex" | "collection-half-read" => (5, 2),
            _ => (3, 0),
        };
        assert_eq!((out.faces, out.complex), want, "{name}");
        assert!(out.names > 0);
    }
    for (name, data) in seeds_of("font_cmap") {
        let file = source(1, &data);
        let (out, heap) = measure(|| font_cmap(&file));
        check(&name, &out, &heap);
        assert!(out.faces >= 1 && out.chars > 15, "{name} {out:?}");
    }
}

/// 名前・寸法・範囲の読みの変異。壊れた書体の前後にある書体は、いつも登録される。
#[test]
fn font_set_survives_seeded_mutations() {
    let seeds = seeds_of("font_set");
    // 1 件が重い種（文字が 60,000 バイト）は、回数を減らす
    let (light, heavy): (Vec<_>, Vec<_>) = seeds.iter().partition(|s| s.1.len() < 8192);
    let mut rng = ChaCha::from_u64(0x5eed_0f11);
    let tags = [b"name", b"cmap", b"OS/2", b"fvar", b"sbix", b"hhea", b"head", b"post"];
    let (mut faces, mut skipped, mut names) = (0usize, 0usize, 0usize);
    let n = 6000;
    for k in 0..n {
        let from = if k % 100 == 99 { &heavy } else { &light };
        let (name, seed) = from[k % from.len()];
        let case = mutated(&mut rng, seed, &tags);
        let sources = around_good(&case);
        let (out, heap) = measure(|| font_set(&sources));
        check(&format!("{k} 件目（{name}）"), &out, &heap);
        // 壊れていない 1 書体は、いつも残る
        assert!(out.faces >= 1 && out.names >= 1, "{k} 件目");
        faces += usize::from(out.faces > 1);
        skipped += usize::from(out.skipped > 0);
        names += out.names;
    }
    assert!(faces > n / 2 && skipped > n / 50 && names > 4 * n, "{faces} {skipped} {names} / {n}");
}

/// 字の引きの変異。
#[test]
fn font_cmap_survives_seeded_mutations() {
    let seeds = seeds_of("font_cmap");
    let mut rng = ChaCha::from_u64(0x5eed_0f12);
    let (mut faces, mut chars) = (0usize, 0usize);
    let n = 8000;
    for k in 0..n {
        let (name, seed) = &seeds[k % seeds.len()];
        let file = source(1, &mutated(&mut rng, seed, &[b"cmap", b"cmap", b"cmap", b"maxp"]));
        let (out, heap) = measure(|| font_cmap(&file));
        check(&format!("{k} 件目（{name}）"), &out, &heap);
        faces += out.faces;
        chars += out.chars;
    }
    assert!(faces > n / 2 && chars > 20 * n, "{faces} {chars} / {n}");
}

/// 重なった区切り（どの区切りも全部の字を持つと言う `cmap`）を持つ書体を並べた TTC。書体ごとに別の位置の `cmap` なので共有しない。
fn bombs(faces: usize) -> Vec<u8> {
    let one: FontBuilder = named_font("Bomb", "Regular", 400).table(b"cmap", cmap4_bomb(200));
    collection(&vec![one; faces])
}

/// 集まりを作る途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn index_survives_cancellation() {
    let file = [source(1, &bombs(4))];
    let full = font_set(&file);
    assert_eq!((full.check, full.faces, full.cancelled), (Check::Ok, 4, false));
    let checks = u32::try_from(full.work >> 16).unwrap();
    assert!(checks > 20, "{}", full.work);
    for calls in 0..checks {
        let c = AfterCalls { left: AtomicU32::new(calls) };
        let (out, heap) = measure(|| font_set_with(&file, &c));
        assert_eq!((out.check, out.cancelled, heap.current), (Check::Ok, true, 0), "{calls} 回で中止");
        assert!(out.work < (u64::from(calls) + 2) << 16, "{calls} 回：{} 単位まで回った", out.work);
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

/// 種と、重い TTC を、128 KiB のスタックで読む。
#[test]
fn index_on_a_small_stack() {
    let files: Vec<_> = set_seeds().into_iter().chain(cmap_seeds()).chain([("bombs", bombs(3))]).collect();
    for (name, data) in files {
        let sources = around_good(&data);
        let file = source(1, &data);
        let (a, b) = on_small_stack(move || (font_set(&sources), font_cmap(&file)));
        assert_eq!((a.check, b.check), (Check::Ok, Check::Ok), "{name}");
    }
}
