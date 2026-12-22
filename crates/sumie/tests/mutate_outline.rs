//! 字形の輪郭（`glyf`・`CFF `。M5 の単位 G）の、種つきの変異・上限・中止・小さいスタックの試験。確かめの中身は
//! `sumie::fuzzing::font_outlines` と、仕様から別に書いた読み（`sumie_testkit::font_gen::naive`）との照らし。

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

use sumie::fuzzing::{Check, GLYPH_WORK, GlyphState, OutlineOutcome, font_outlines};
use sumie::{Cancel, FontKey, FontSource};
use sumie_testkit::alloc::{assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::naive::{self, Answer, Path};
use sumie_testkit::font_gen::outline_seeds::{cff_seeds, glyf_seeds, heaviest};
use sumie_testkit::stack::on_small_stack;

struct Never;

impl Cancel for Never {
    fn cancelled(&self) -> bool {
        false
    }
}

fn source(data: &[u8]) -> FontSource {
    FontSource { key: FontKey([1; 32]), data: Arc::new(data.to_vec()) }
}

/// ファイルの字形（書体ごとに `most` 個まで）を読み、別に書いた読みと照らす。数えた確保 = ヒープの確保も。
fn compare(what: &str, data: &[u8], most: u32) -> OutlineOutcome {
    let file = source(data);
    let mut wrong = None;
    let (out, heap) = measure(|| font_outlines(&file, None, 0..most, &Never, &mut |_| {}));
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(&heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    font_outlines(&file, None, 0..most, &Never, &mut |g| {
        let want = naive::outline(data, g.face, g.glyph);
        let got = match g.state {
            GlyphState::Read => Answer::Outline(Path { verbs: g.verbs.to_vec(), coords: g.coords.to_vec() }),
            GlyphState::Broken => Answer::Broken,
            GlyphState::TooComplex => Answer::TooMuch,
        };
        if want != Answer::Unknown && got != want && wrong.is_none() {
            wrong = Some(format!("{what}：字形 {} が {got:?}、読み直しは {want:?}", g.glyph));
        }
    });
    if let Some(wrong) = wrong {
        panic!("{wrong}");
    }
    out
}

/// `tests/fonts/` の書体（名前の順）。
fn font_files() -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(format!("{}/../../tests/fonts", env!("CARGO_MANIFEST_DIR")))];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "ttf" || x == "otf" || x == "ttc") {
                files.push(p);
            }
        }
    }
    files.sort();
    assert!(files.len() >= 18, "{}", files.len());
    files
}

/// `tests/fonts/` の書体の全字形。壊れた字形も、上限に当たる字形もない（最後の番号の 1 つ外だけが壊れ扱い）。
#[test]
fn whole_fonts_match_the_naive_reading() {
    for p in font_files() {
        let name = p.to_string_lossy();
        let out = compare(&name, &std::fs::read(&p).unwrap(), 65_536);
        assert!(out.faces >= 1 && out.glyphs > 4, "{name} {out:?}");
        assert_eq!((out.broken, out.complex), (out.faces, 0), "{name}");
    }
}

/// 輪郭のビットが、どのターゲットでも同じ（D1）：`tests/fonts/resvg/` の全字形と種の、命令・座標・箱・状態のダイジェスト（FNV-1a）。
/// 値を変える変更をしたら、版の規則（determinism.md §8）を確かめて書き直す。
#[test]
fn outlines_have_the_pinned_bits() {
    let digest = |files: &mut dyn Iterator<Item = Vec<u8>>| {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat =
            |v: u64| v.to_le_bytes().iter().for_each(|&b| h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        for data in files {
            font_outlines(&source(&data), None, 0..65_536, &Never, &mut |g| {
                eat(g.state as u64);
                g.verbs.iter().for_each(|&v| eat(u64::from(v)));
                g.coords.iter().chain(g.bounds.iter().flatten()).for_each(|c| eat(c.to_bits()));
            });
        }
        h
    };
    // 値を固定するのは `resvg/` の書体だけ（ほかの単位が書体を足しても、値が動かない）
    let pinned = |p: &&std::path::PathBuf| p.parent().is_some_and(|d| d.ends_with("resvg"));
    let fonts = digest(&mut font_files().iter().filter(pinned).map(|p| std::fs::read(p).unwrap()));
    let seeds = digest(&mut glyf_seeds().into_iter().chain(cff_seeds()).map(|s| s.1));
    assert_eq!(format!("{fonts:016x} {seeds:016x}"), "2b2b0fd17daecc26 493da12c1184aa83");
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

/// ファズの種が、組み立て器の出すものと同じ（ずれない）。書き直すのは `write_outline_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    for (target, want) in [("font_glyf", glyf_seeds()), ("font_cff", cff_seeds())] {
        let files = seeds_of(target);
        for (name, data) in want {
            let file = files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("{target}/{name} がない"));
            assert!(file.1 == data, "{target}/{name}");
        }
    }
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_outline_seeds() {
    for (target, seeds) in [("font_glyf", glyf_seeds()), ("font_cff", cff_seeds())] {
        let dir = format!("{}/../../fuzz/seeds/{target}", env!("CARGO_MANIFEST_DIR"));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, data) in seeds {
            std::fs::write(format!("{dir}/{name}"), data).unwrap();
        }
    }
}

/// 種そのもの：（書体の数, 読んだ字形の数, 壊れた数, 上限を超えた数）が狙いどおり。壊れた数は、番号の 1 つ外の字形を含む。
#[test]
fn seeds_reach_every_path() {
    let want = [
        ("shapes", (1, 35, 7, 1)),
        ("short-loca", (1, 35, 7, 1)),
        ("bearings", (1, 5, 1, 0)),
        ("few-metrics", (1, 5, 1, 0)),
        ("no-hmtx", (1, 5, 1, 0)),
        ("doubling", (1, 13, 1, 2)),
        ("chain", (1, 19, 1, 1)),
        ("many-parts", (1, 4, 1, 0)),
        ("too-many-parts", (1, 4, 1, 1)),
        ("full", (1, 5, 1, 1)),
        ("hollow", (1, 6, 1, 1)),
        ("lies", (1, 5, 2, 0)),
        ("collection", (2, 40, 8, 1)),
        ("programs", (1, 70, 24, 2)),
        ("programs-2048", (1, 70, 24, 2)),
        ("accents", (1, 11, 5, 0)),
        ("accents-ranges", (1, 11, 5, 0)),
        ("accents-wide-ranges", (1, 11, 5, 0)),
        ("accents-iso", (1, 11, 8, 0)),
        ("accents-expert", (1, 11, 8, 0)),
        ("calls", (1, 2, 1, 1)),
        ("deep", (1, 3, 1, 1)),
        ("long", (1, 3, 1, 1)),
        ("cid", (1, 5, 1, 0)),
        ("cid-both", (1, 5, 1, 0)),
        ("cid-skew", (1, 5, 1, 0)),
        ("cid-one-em", (1, 5, 2, 0)),
        ("cid-outside", (1, 5, 3, 0)),
        ("matrix-default", (1, 3, 1, 0)),
        ("matrix-rounded", (1, 3, 1, 0)),
        ("matrix-skew", (1, 3, 1, 0)),
        ("matrix-zero", (1, 3, 1, 0)),
        ("matrix-long", (1, 3, 1, 0)),
        ("matrix-huge", (1, 3, 1, 0)),
        ("kind-1", (0, 0, 0, 0)),
        ("kind-2", (1, 5, 1, 0)),
    ];
    let seeds: Vec<_> = glyf_seeds().into_iter().chain(cff_seeds()).collect();
    assert_eq!(seeds.len(), want.len());
    for (name, data) in seeds {
        let out = compare(name, &data, 100);
        let of = want.iter().find(|w| w.0 == name).unwrap_or_else(|| panic!("{name} の狙いがない")).1;
        assert_eq!((out.faces, out.glyphs, out.broken, out.complex), of, "{name}");
    }
}

/// 変異 1 件：3 件に 2 件は、`tags` の表のどれか 1 つの中だけに手を入れる。1〜4 か所の 1・2・4 バイトを、端の数か乱数か元の値 ± 1 に
/// 書き換え、ときどき終わりを切る。
fn mutated(rng: &mut ChaCha, seed: &[u8], tags: &[&[u8; 4]]) -> Vec<u8> {
    let mut f = seed.to_vec();
    let number = |b: &[u8]| b.iter().fold(0usize, |v, &b| v << 8 | usize::from(b));
    let below = |rng: &mut ChaCha, n: usize| usize::try_from(rng.below(n as u64)).unwrap();
    let tag = tags[below(rng, tags.len())];
    let rows: Vec<usize> = (0..f.len().saturating_sub(16)).step_by(4).filter(|&k| &f[k..k + 4] == tag).collect();
    let mut place = 0..f.len();
    if !rows.is_empty() && !rng.chance(1, 3) {
        let row = rows[below(rng, rows.len())];
        let at = number(&f[row + 8..row + 12]);
        let end = at.saturating_add(number(&f[row + 12..row + 16]));
        if at < end && end <= f.len() {
            place = at..end;
        }
    }
    for _ in 0..rng.range(1, 4) {
        let size = 1usize << rng.below(3);
        let Some(room) = place.len().checked_sub(size) else { break };
        let at = place.start + below(rng, room + 1);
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
        f.truncate(below(rng, seed.len() + 1));
    }
    f
}

/// 種を `n` 件に変えて読む。読めた字形と壊れた字形の両方が、十分に出ること。
fn mutate(target: &str, n: usize, seed: u64, tags: &[&[u8; 4]]) {
    let seeds = seeds_of(target);
    // 1 件が重い種（上限まで回る）は、回数を減らす
    let heavy = ["full", "long", "calls", "doubling", "many-parts", "too-many-parts", "hollow"];
    let (heavy, light): (Vec<_>, Vec<_>) = seeds.iter().partition(|s| heavy.contains(&s.0.as_str()));
    let mut rng = ChaCha::from_u64(seed);
    let (mut read, mut broken, mut complex) = (0usize, 0usize, 0usize);
    for k in 0..n {
        let from = if k % 100 == 99 { &heavy } else { &light };
        let (name, seed) = from[(k / 100 + k) % from.len()];
        let case = mutated(&mut rng, seed, tags);
        let out = compare(&format!("{target} の {k} 件目（{name}）"), &case, 80);
        read += out.glyphs - out.broken - out.complex;
        broken += out.broken;
        complex += out.complex;
    }
    assert!(read > 4 * n && broken > n && complex > n / 40, "{target}：{read} {broken} {complex} / {n}");
}

#[test]
fn glyf_survives_seeded_mutations() {
    mutate("font_glyf", 4000, 0x5eed_0601, &[b"glyf", b"glyf", b"glyf", b"loca", b"hmtx", b"head", b"maxp"]);
}

#[test]
fn cff_survives_seeded_mutations() {
    mutate("font_cff", 4000, 0x5eed_0602, &[b"CFF ", b"CFF ", b"CFF ", b"CFF ", b"head"]);
}

/// 1 つの字形の手間は、いちばん重く作った字形でも上限の内で、上限も 8 倍までは離れていない。
#[test]
fn the_heaviest_glyphs_stay_within_the_bound() {
    let mut most = 0;
    for (name, data) in heaviest() {
        let out = font_outlines(&source(&data), None, 0..1, &Never, &mut |g| {
            assert_eq!(g.state, GlyphState::Read, "{name}");
            most = most.max(g.work);
        });
        assert_eq!((out.check, out.glyphs), (Check::Ok, 1), "{name}");
    }
    assert!(most <= GLYPH_WORK && GLYPH_WORK / 8 < most, "{most} / {GLYPH_WORK}");
}

/// 読む途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn outlines_survive_cancellation() {
    let mut checked = 0;
    let files = heaviest()
        .into_iter()
        .chain(glyf_seeds())
        .chain(cff_seeds())
        .filter(|s| ["turned", "curves", "rolls", "full", "long", "calls", "doubling"].contains(&s.0));
    for (name, data) in files {
        let file = source(&data);
        let full = font_outlines(&file, None, 0..9, &Never, &mut |_| {});
        let checks = u32::try_from(full.work >> 16).unwrap();
        for calls in (0..checks).step_by(usize::try_from(checks / 6 + 1).unwrap()) {
            let c = AfterCalls { left: AtomicU32::new(calls) };
            let (out, heap) = measure(|| font_outlines(&file, None, 0..9, &c, &mut |_| {}));
            assert_eq!((out.check, out.cancelled, heap.current), (Check::Ok, true, 0), "{name}：{calls} 回で中止");
            assert!(out.work < (u64::from(calls) + 2) << 16, "{name}：{calls} 回で {} 単位まで回った", out.work);
            checked += 1;
        }
    }
    assert!(checked >= 30, "{checked}");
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

/// 種（入れ子と副手続きの深いものを含む）を、128 KiB のスタックで読む。
#[test]
fn outlines_on_a_small_stack() {
    for (name, data) in glyf_seeds().into_iter().chain(cff_seeds()) {
        let file = source(&data);
        let out = on_small_stack(move || font_outlines(&file, None, 0..100, &Never, &mut |_| {}));
        assert_eq!(out.check, Check::Ok, "{name}");
    }
}
