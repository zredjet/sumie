//! 可変の書体（`fvar`・`avar`・`gvar`・`HVAR`・`MVAR`。M5 の単位 V）の、種つきの変異・上限・中止・小さいスタックの試験。確かめの
//! 中身は `sumie::fuzzing::font_variations` と、仕様から別に書いた読み（`sumie_testkit::font_gen::naive_var`）との照らし。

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

use sumie::fuzzing::{Check, GlyphState, OutlineOutcome, VAR_GLYPH_WORK, VarAsk, VarGlyph, font_variations};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::alloc::{assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::naive::{Answer, Path, varied};
use sumie_testkit::font_gen::naive_var::{Ask, Counts, Style, VarFace};
use sumie_testkit::font_gen::var::{TAIL, asks, heaviest, numbered, var_seeds};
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

fn ask_of(a: &Ask) -> VarAsk<'_> {
    let style = match a.style {
        Style::Normal => (0, 0.0),
        Style::Italic => (1, 0.0),
        Style::Oblique(v) => (2, v),
    };
    let (weight, stretch, size) = (a.weight, a.stretch, a.size);
    VarAsk { weight, stretch, style, size, optical: a.optical, substitute: a.substitute, settings: &a.settings }
}

/// 本体の答え 1 つを、別に書いた読みと照らす。
fn differs(data: &[u8], asks: &[Ask], g: &VarGlyph<'_>) -> Option<String> {
    let o = &g.outline;
    let Some(font) = VarFace::open(data, o.face) else {
        return Some(format!("書体 {} は、読み直しでは可変でない", o.face));
    };
    let coords = font.coords(&asks[g.ask]);
    let moved = coords.iter().any(|c| *c != 0);
    if (if moved { &coords[..] } else { &[] }) != g.coords {
        return Some(format!("座標が {:?}、読み直しは {coords:?}（{:?}）", g.coords, asks[g.ask]));
    }
    let heights = font.heights(g.default_heights, &coords);
    if heights != g.heights.map(i128::from) {
        return Some(format!("高さが {:?}、読み直しは {heights:?}", g.heights));
    }
    let advance = font.advance(o.glyph, &coords);
    if advance != g.advance.map(i128::from) {
        return Some(format!("字形 {} の送りが {:?}、読み直しは {advance:?}", o.glyph, g.advance));
    }
    let mut counts = Counts::default();
    let want = varied(data, o.face, o.glyph, &mut |g, points, contours| {
        if moved { font.moves(&mut counts, g, points, contours, &coords) } else { Some(vec![(0.0, 0.0); points.len()]) }
    });
    let got = match o.state {
        GlyphState::Read => Answer::Outline(Path { verbs: o.verbs.to_vec(), coords: o.coords.to_vec() }),
        GlyphState::Broken => Answer::Broken,
        GlyphState::TooComplex => Answer::TooMuch,
    };
    let same = got == want || want == Answer::Unknown || (want == Answer::NoTable && got == Answer::Broken);
    (!same).then(|| format!("字形 {} が {got:?}、読み直しは {want:?}", o.glyph))
}

/// ファイルの字形（書体ごとに `most` 個まで）を、指定ごとに読み、別に書いた読みと照らす。数えた確保 = ヒープの確保も。
fn compare(what: &str, data: &[u8], asks: &[Ask], most: u32) -> OutlineOutcome {
    let file = source(data);
    let list: Vec<VarAsk<'_>> = asks.iter().map(ask_of).collect();
    let mut wrong = None;
    let (out, heap) = measure(|| font_variations(&file, None, &list, 0..most, &Never, &mut |_| {}));
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(&heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    font_variations(&file, None, &list, 0..most, &Never, &mut |g| {
        if wrong.is_none() {
            wrong = differs(data, asks, g).map(|w| format!("{what}・指定 {}：{w}", g.ask));
        }
    });
    if let Some(wrong) = wrong {
        panic!("{wrong}");
    }
    let set = FontSet::new(std::slice::from_ref(&file), &FontLimits::default(), &Never).unwrap();
    let faces = set.faces().iter().filter(|f| VarFace::open(data, f.index).is_some()).count();
    assert_eq!(out.faces, faces, "{what}：可変の書体の数が、読み直しと違う");
    out
}

fn seeds_on_disk() -> Vec<(String, Vec<u8>)> {
    let dir = format!("{}/../../fuzz/seeds/font_var", env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .map(|e| (e.file_name().into_string().unwrap(), std::fs::read(e.path()).unwrap()))
        .collect();
    files.sort();
    files
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）。書き直すのは `write_var_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    let files = seeds_on_disk();
    for (name, data) in var_seeds() {
        let file = files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("font_var/{name} がない"));
        assert!(file.1 == data, "font_var/{name}");
    }
    // 組み立て器にない、古い種が残っていない
    assert_eq!(files.len(), var_seeds().len());
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_var_seeds() {
    let dir = format!("{}/../../fuzz/seeds/font_var", env!("CARGO_MANIFEST_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, data) in var_seeds() {
        std::fs::write(format!("{dir}/{name}"), data).unwrap();
    }
}

/// 種そのもの：（可変の書体の数, 読んだ字形の数, 上限を超えた数）が狙いどおりで、どれも別に書いた読みと合う。
#[test]
fn seeds_reach_every_path() {
    let seeds = var_seeds();
    for (name, data) in &seeds {
        let out = compare(name, data, &asks(data), 100);
        let want = match *name {
            "crowded" => (1, 12, 0),
            // 組は、重みが 0 でも数に入る（差分は入らない）
            "too-crowded" => (1, 12, 3),
            "swollen" => (1, 8, 0),
            "too-swollen" => (1, 8, 2),
            // 点の番号だけでも数に入る（並びが途中で切れていても。重みが 0 の組の並びは読まない）
            "numbered" => (1, 12, 0),
            "too-numbered" => (1, 12, 2),
            "stretched" => (1, 8, 0),
            "collection" => (2, 72, 0),
            _ => (1, 36, 0),
        };
        assert_eq!((out.faces, out.glyphs, out.complex), want, "{name}");
    }
}

/// `tests/fonts/` の可変の書体（名前の順）。
fn font_files() -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(format!("{}/../../tests/fonts", env!("CARGO_MANIFEST_DIR")))];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "ttf" || x == "otf" || x == "ttc") {
                let data = std::fs::read(&p).unwrap();
                if VarFace::open(&data, 0).is_some() {
                    files.push((p.file_name().unwrap().to_string_lossy().into_owned(), data));
                }
            }
        }
    }
    files.sort();
    assert!(!files.is_empty());
    files
}

/// 本物の書体に使う指定：軸の端・間・登録していない軸の値・光学の大きさ。
fn real_asks() -> Vec<Ask> {
    let ask = |weight: f64, stretch: f64| Ask { weight, stretch, ..Ask::default() };
    let axes = |s: &[(&[u8; 4], f64)]| s.iter().map(|v| (*v.0, v.1)).collect();
    vec![
        ask(1000.0, 25.0),
        Ask { size: 144.0, style: Style::Italic, ..ask(100.0, 151.0) },
        Ask { size: 8.5, style: Style::Oblique(4.25), ..ask(637.3, 88.8) },
        Ask { settings: axes(&[(b"GRAD", 150.0), (b"XTRA", 323.0), (b"YTLC", 570.0)]), ..ask(400.0, 100.0) },
        Ask { settings: axes(&[(b"YOPQ", 25.0), (b"XOPQ", 175.0), (b"YTAS", 649.0)]), ..ask(300.0, 110.0) },
    ]
}

/// `tests/fonts/` の可変の書体の全字形が、別に書いた読みと合う。壊れた字形も、上限に当たる字形もない（最後の番号の 1 つ外だけが壊れ扱い）。
#[test]
fn whole_fonts_match_the_naive_reading() {
    for (name, data) in font_files() {
        let asks = real_asks();
        // 指定ごとに分けて、並べて読む
        std::thread::scope(|s| {
            for (k, ask) in asks.iter().enumerate() {
                let (name, data) = (&name, &data);
                s.spawn(move || {
                    let list = [ask_of(ask)];
                    let (mut wrong, mut moved) = (None, false);
                    let out = font_variations(&source(data), None, &list, 0..65_536, &Never, &mut |g| {
                        moved |= !g.coords.is_empty();
                        if wrong.is_none() {
                            wrong = differs(data, std::slice::from_ref(ask), g);
                        }
                    });
                    assert_eq!((out.check, wrong), (Check::Ok, None), "{name}・指定 {k}");
                    assert_eq!((out.faces, out.broken, out.complex, moved), (1, 1, 0, true), "{name}・指定 {k}");
                });
            }
        });
    }
}

/// 座標・高さ・送り・輪郭のビットが、どのターゲットでも同じ（D1）：`tests/fonts/` の可変の書体と種のダイジェスト（FNV-1a）。
/// 値を変える変更をしたら、版の規則（determinism.md §8）を確かめて書き直す。
#[test]
fn variations_have_the_pinned_bits() {
    let digest = |files: &mut dyn Iterator<Item = (Vec<u8>, Vec<Ask>)>| {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat =
            |v: u64| v.to_le_bytes().iter().for_each(|&b| h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        for (data, asks) in files {
            let list: Vec<VarAsk<'_>> = asks.iter().map(ask_of).collect();
            font_variations(&source(&data), None, &list, 0..500, &Never, &mut |g| {
                g.coords.iter().for_each(|c| eat(*c as u64));
                g.heights.iter().for_each(|h| eat(*h as u64));
                eat(g.advance.map_or(u64::MAX, |v| v as u64));
                eat(g.outline.state as u64);
                g.outline.verbs.iter().for_each(|&v| eat(u64::from(v)));
                g.outline.coords.iter().chain(g.outline.bounds.iter().flatten()).for_each(|c| eat(c.to_bits()));
            });
        }
        h
    };
    let fonts = digest(&mut font_files().into_iter().map(|f| (f.1, real_asks())));
    let seeds = digest(&mut var_seeds().into_iter().map(|s| (s.1.clone(), asks(&s.1))));
    assert_eq!(format!("{fonts:016x} {seeds:016x}"), "d1cf9280c8b50ec8 69c9745addf9a16a");
}

/// 変異 1 件：3 件に 2 件は可変の表のどれか 1 つの中だけに、1〜4 か所の 1・2・4 バイトを、端の数か乱数か元の値 ± 1 に書き換える。
/// ときどき、終わりの指定の書いてある所も変え、ときどき終わりを切る。
fn mutated(rng: &mut ChaCha, seed: &[u8]) -> Vec<u8> {
    let tags: [&[u8; 4]; 8] = [b"gvar", b"gvar", b"gvar", b"HVAR", b"MVAR", b"avar", b"fvar", b"name"];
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
    if rng.chance(1, 4) {
        let at = f.len() - TAIL + below(rng, TAIL);
        f[at] = rng.next_u32() as u8;
    }
    if rng.chance(1, 16) {
        f.truncate(below(rng, seed.len() + 1));
    }
    f
}

/// 種を変えて読んでも、別に書いた読みと同じ。座標が動いた字形が十分に出て、上限に当たる字形も出ること。
#[test]
fn variations_survive_seeded_mutations() {
    let seeds = seeds_on_disk();
    let heavy = ["crowded", "too-crowded", "swollen", "too-swollen", "numbered", "too-numbered"];
    let (heavy, light): (Vec<_>, Vec<_>) = seeds.iter().partition(|s| heavy.contains(&s.0.as_str()));
    const N: usize = 1000;
    let run = |lane: usize| {
        let mut rng = ChaCha::from_u64(0x5eed_0700 + lane as u64);
        let (mut faces, mut read, mut complex) = (0usize, 0usize, 0usize);
        for k in 0..N {
            let from = if k % 50 == 49 { &heavy } else { &light };
            let (name, seed) = from[(k / 50 + k + lane) % from.len()];
            let case = mutated(&mut rng, seed);
            // 書いてある指定と、太くしたものか左へ傾けたもの
            let mut list = asks(&case);
            list.swap(1, 1 + k % 2);
            let out = compare(&format!("{lane} の {k} 件目（{name}）"), &case, &list[..2], 40);
            faces += out.faces;
            read += out.glyphs - out.broken - out.complex;
            complex += out.complex;
        }
        assert!(faces > N * 2 / 3 && read > 8 * N, "{faces} {read} / {N}");
        complex
    };
    // 勘定の照らしはスレッドごとに数えるので、並べて回せる
    let complex: usize = std::thread::scope(|s| {
        let lanes = [0, 1, 2, 3].map(|lane| s.spawn(move || run(lane)));
        lanes.into_iter().map(|l| l.join().unwrap()).sum()
    });
    assert!(complex > 10, "{complex}");
}

/// 1 つの字形の手間は、いちばん重く作った字形でも上限の内で、上限も 4 倍までは離れていない。差分のない点の番号の並びを何度も
/// 読ませても（壊れていても）、頭打ちで止まる。
#[test]
fn the_heaviest_glyph_stays_within_the_bound() {
    let bold = Ask { weight: 900.0, ..Ask::default() };
    let work = |data: &[u8], glyphs: u32, want: GlyphState| {
        let (mut most, mut last) = (0, GlyphState::Broken);
        let out = font_variations(&source(data), None, &[ask_of(&bold)], 0..glyphs, &Never, &mut |g| {
            last = g.outline.state;
            most = most.max(g.outline.work).max(g.advance_work);
        });
        assert_eq!((out.check, last), (Check::Ok, want));
        most
    };
    let most = work(&heaviest(), 1, GlyphState::Read);
    assert!(most <= VAR_GLYPH_WORK && VAR_GLYPH_WORK / 4 < most, "{most} / {VAR_GLYPH_WORK}");
    let list = vec![0; 32_767];
    for own in [false, true] {
        let numbers = work(&numbered(&list, 1024, own).build(), 2, GlyphState::TooComplex);
        assert!(numbers < most, "{numbers} / {most}");
    }
}

/// 読む途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn variations_survive_cancellation() {
    let mut checked = 0;
    let files = var_seeds().into_iter().filter(|s| ["crowded", "swollen", "too-swollen", "numbered"].contains(&s.0));
    for (name, data) in files.chain([("heaviest", [heaviest(), vec![0xff; TAIL]].concat())]) {
        let file = source(&data);
        let asks = asks(&data);
        let list: Vec<VarAsk<'_>> = asks.iter().map(ask_of).collect();
        let full = font_variations(&file, None, &list, 0..9, &Never, &mut |_| {});
        let checks = u32::try_from(full.work >> 16).unwrap();
        for calls in (0..checks).step_by(usize::try_from(checks / 8 + 1).unwrap()) {
            let c = AfterCalls { left: AtomicU32::new(calls) };
            let (out, heap) = measure(|| font_variations(&file, None, &list, 0..9, &c, &mut |_| {}));
            assert_eq!((out.check, out.cancelled, heap.current), (Check::Ok, true, 0), "{name}：{calls} 回で中止");
            assert!(out.work < (u64::from(calls) + 2) << 16, "{name}：{calls} 回で {} 単位まで回った", out.work);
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

/// 種を、128 KiB のスタックで読む。
#[test]
fn variations_on_a_small_stack() {
    for (name, data) in var_seeds() {
        let file = source(&data);
        let asks = asks(&data);
        let out = on_small_stack(move || {
            let list: Vec<VarAsk<'_>> = asks.iter().map(ask_of).collect();
            font_variations(&file, None, &list, 0..100, &Never, &mut |_| {})
        });
        assert_eq!(out.check, Check::Ok, "{name}");
    }
}
