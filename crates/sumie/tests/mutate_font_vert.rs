//! 縦書きの送りと原点（`vhea`・`vmtx`・`VORG`。M6 の単位 V1）の、種・乱数の形・種つきの変異・中止・小さいスタックの試験。確かめの中身は
//! `sumie::fuzzing::font_verticals` と、仕様から別に書いた読み（`sumie_testkit::font_gen::vert`）との照らし。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use sumie::fuzzing::{Check, OutlineOutcome, VarAsk, VertAnswer, VertUnits, font_verticals};
use sumie::{Cancel, FontKey, FontSource};
use sumie_testkit::alloc::{assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::naive::{Answer, varied};
use sumie_testkit::font_gen::naive_var::{Ask, Counts, Style, VarFace};
use sumie_testkit::font_gen::var::{TAIL, asks};
use sumie_testkit::font_gen::vert::{TABLE, Units, VertFace, listed_font, mixed, top_of, vert_seeds};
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

/// 照らすときの文字の大きさと、書体の上と下の高さ（px）。
const AT: (f64, [f64; 2]) = (37.5, [33.0, 9.0]);

/// 本体の答え 1 つを、別に書いた読みと照らす。輪郭の決まりが 1 つに定まらない字形は、箱を照らさない。
fn differs(data: &[u8], asks: &[Ask], font: &VertFace, a: &VertAnswer<'_>) -> Option<String> {
    let want = font.units.get(usize::from(a.glyph)).copied();
    let got = match a.units {
        VertUnits::FromHeights => Units::FromHeights,
        VertUnits::At { advance, origin } => Units::At(advance.into(), origin.into()),
        VertUnits::OverInk { advance, bearing } => Units::OverInk(advance.into(), bearing.into()),
    };
    if (a.broken, Some(got)) != (font.broken, want) {
        return Some(format!(
            "字形 {} が {got:?}（{:?}）、読み直しは {want:?}（{:?}）",
            a.glyph, a.broken, font.broken
        ));
    }
    let var = VarFace::open(data, a.face);
    let coords = var.as_ref().map(|v| v.coords(&asks[a.ask])).unwrap_or_default();
    let moved = coords.iter().any(|c| *c != 0);
    if a.coords != if moved { &coords[..] } else { &[] } {
        return Some(format!("座標が {:?}、読み直しは {coords:?}", a.coords));
    }
    let mut counts = Counts::default();
    let outline = varied(data, a.face, a.glyph, &mut |g, points, contours| match &var {
        Some(v) if moved => v.moves(&mut counts, g, points, contours, &coords),
        _ => Some(vec![(0.0, 0.0); points.len()]),
    });
    let top = match &outline {
        Answer::Outline(path) => top_of(path),
        Answer::Unknown => return None,
        _ => 0.0,
    };
    let want = font.place(a.glyph, AT.0, AT.1, top)?;
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * (1.0 + a.abs());
    let same = a.top == top && near(a.placed[0], want[0]) && near(a.placed[1], want[1]);
    (!same).then(|| format!("字形 {} が {:?}（上の端 {}）、読み直しは {want:?}（{top}）", a.glyph, a.placed, a.top))
}

/// ファイルの字形（書体ごとに `glyphs` の範囲）を読み、別に書いた読みと照らす。数えた確保 = ヒープの確保も。
fn compare(what: &str, data: &[u8], glyphs: Range<u32>) -> OutlineOutcome {
    let file = source(data);
    let asks = asks(data);
    let list: Vec<VarAsk<'_>> = asks.iter().map(ask_of).collect();
    let (out, heap) = measure(|| font_verticals(&file, None, &list, glyphs.clone(), AT, &Never, &mut |_| {}));
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(&heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    let mut wrong = None;
    let mut faces: BTreeMap<u32, VertFace> = BTreeMap::new();
    font_verticals(&file, None, &list, glyphs, AT, &Never, &mut |a| {
        if wrong.is_none() {
            let font = faces.entry(a.face).or_insert_with(|| VertFace::open(data, a.face).unwrap());
            wrong = differs(data, &asks, font, a).map(|w| format!("{what}・指定 {}：{w}", a.ask));
        }
    });
    if let Some(wrong) = wrong {
        panic!("{wrong}");
    }
    out
}

fn seeds_on_disk() -> Vec<(String, Vec<u8>)> {
    let dir = format!("{}/../../fuzz/seeds/font_vert", env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .map(|e| (e.file_name().into_string().unwrap(), std::fs::read(e.path()).unwrap()))
        .collect();
    files.sort();
    files
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）。書き直すのは `write_vert_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    let files = seeds_on_disk();
    for (name, data) in vert_seeds() {
        let file = files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("font_vert/{name} がない"));
        assert!(file.1 == data, "font_vert/{name}");
    }
    // 組み立て器にない、古い種が残っていない
    assert_eq!(files.len(), vert_seeds().len());
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_vert_seeds() {
    let dir = format!("{}/../../fuzz/seeds/font_vert", env!("CARGO_MANIFEST_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, data) in vert_seeds() {
        std::fs::write(format!("{dir}/{name}"), data).unwrap();
    }
}

/// 種そのもの：書体ごとの、壊れた表と、値の決まり方が狙いどおりで、別に書いた読みと合う。
#[test]
fn seeds_reach_every_path() {
    for (name, data) in vert_seeds() {
        let out = compare(name, &data, 0..100);
        if name == "cff-vorg-many" {
            assert_eq!(compare(name, &data, 1000..4000).glyphs, 2000);
        }
        let mut seen: BTreeMap<u32, (Option<[u8; 4]>, char)> = BTreeMap::new();
        let asks = asks(&data);
        let list: Vec<VarAsk<'_>> = asks.iter().map(ask_of).collect();
        font_verticals(&source(&data), None, &list, 0..100, AT, &Never, &mut |a| {
            let kind = match a.units {
                VertUnits::FromHeights => 'H',
                VertUnits::At { .. } => 'V',
                VertUnits::OverInk { .. } => 'B',
            };
            assert_eq!(*seen.entry(a.face).or_insert((a.broken, kind)), (a.broken, kind), "{name}");
        });
        let seen: Vec<_> = seen.into_values().collect();
        let want: &[(Option<[u8; 4]>, char)] = match name {
            "glyf" | "glyf-few-pairs" | "glyf-vorg" | "glyf-cff-vorg" | "cff" | "pairs-lie" | "variable"
            | "vhea-twice" => &[(None, 'B')],
            "cff-vorg" | "cff-vorg-empty" | "cff-vorg-many" => &[(None, 'V')],
            "glyf-no-tables" | "cff-vorg-alone" | "variable-no-tables" => &[(None, 'H')],
            "cff-vorg-order" | "cff-vorg-twice" | "cff-vorg-short" => &[(Some(*b"VORG"), 'B')],
            "vmtx-alone" | "no-pairs" => &[(Some(*b"vhea"), 'H')],
            "vhea-alone" | "vmtx-short" => &[(Some(*b"vmtx"), 'H')],
            "collection-shared" => &[(None, 'V'), (None, 'V'), (None, 'V'), (Some(*b"vmtx"), 'H')],
            "collection" => &[(None, 'B'), (None, 'H'), (None, 'V'), (None, 'B')],
            _ => panic!("{name}：狙いが書いていない"),
        };
        assert_eq!(seen, want, "{name}");
        // 可変の書体だけが、指定（4 つ）の数だけ来る
        let glyphs = match name {
            "variable" | "variable-no-tables" => 24,
            "cff-vorg-many" => 100,
            "collection" => 42,
            "collection-shared" => 22,
            _ => 6,
        };
        assert_eq!(out.glyphs, glyphs, "{name}");
    }
}

/// 可変の書体では、送りと余白は動かず、箱の上の端だけが動く（縦の仮の点の差分は効かない）。
#[test]
fn only_the_ink_moves_with_the_axes() {
    let (_, data) = vert_seeds().into_iter().find(|s| s.0 == "variable").unwrap();
    let ask = |weight: f64| Ask { weight, ..Ask::default() };
    let list = [ask(400.0), ask(900.0)];
    let list: Vec<VarAsk<'_>> = list.iter().map(ask_of).collect();
    let mut tops = Vec::new();
    let mut units = Vec::new();
    font_verticals(&source(&data), None, &list, 1..4, AT, &Never, &mut |a| {
        tops.push((a.top * 1000.0).round());
        units.push(a.units);
    });
    // 四角の上の 2 点は 90 と 200 動く。部品は 250 下がった上に 40 下がる
    assert_eq!(tops, [600.0, 800.0, 350.0, 800.0, 800.0, 510.0]);
    assert_eq!(units[..3], units[3..]);
}

/// 乱数の形で、別に書いた読みと同じ。軸の表の値と 2 軸の掛け合わせが全部出ること。
#[test]
fn random_fonts_match_the_naive_reading() {
    const N: u64 = 4000;
    let mut pairs = std::collections::BTreeSet::new();
    let mut broken: BTreeMap<Option<[u8; 4]>, usize> = BTreeMap::new();
    for seed in 0..N {
        let m = mixed(seed);
        compare(&format!("乱数の形 {seed}（{:?}）", m.traits), &m.data, 0..100);
        *broken.entry(VertFace::open(&m.data, 0).unwrap().broken).or_default() += 1;
        for (k, a) in m.traits.iter().enumerate() {
            pairs.extend(m.traits[k + 1..].iter().map(|b| (*a, *b)));
        }
    }
    for (k, a) in TABLE.iter().enumerate() {
        for b in &TABLE[k + 1..] {
            for (x, y) in a.1.iter().flat_map(|x| b.1.iter().map(move |y| (x, y))) {
                assert!(pairs.contains(&((a.0, *x), (b.0, *y))), "{}={x} と {}={y} が出ない", a.0, b.0);
            }
        }
    }
    let least = [None, Some(*b"vhea"), Some(*b"vmtx"), Some(*b"VORG")];
    assert!(least.iter().all(|t| broken.get(t).is_some_and(|n| *n > 120)), "{broken:?}");
}

/// 変異 1 件：ほとんどは縦の表のどれか 1 つの中の 1〜4 か所を、端の数か乱数か元の値 ± 1 に書き換える。ときどき、表の一覧の行・
/// ほかの所・終わりの指定を変え、終わりを切る。
fn mutated(rng: &mut ChaCha, seed: &[u8]) -> Vec<u8> {
    let tags: [&[u8; 4]; 7] = [b"vhea", b"vhea", b"vmtx", b"VORG", b"VORG", b"maxp", b"head"];
    let mut f = seed.to_vec();
    let number = |b: &[u8]| b.iter().fold(0usize, |v, &b| v << 8 | usize::from(b));
    let below = |rng: &mut ChaCha, n: usize| usize::try_from(rng.below(n as u64)).unwrap();
    let tag = tags[below(rng, tags.len())];
    let rows: Vec<usize> = (0..f.len().saturating_sub(16)).step_by(4).filter(|&k| &f[k..k + 4] == tag).collect();
    let mut place = 0..f.len();
    if !rows.is_empty() && !rng.chance(1, 8) {
        let row = rows[below(rng, rows.len())];
        let at = number(&f[row + 8..row + 12]);
        let end = at.saturating_add(number(&f[row + 12..row + 16]));
        place = if rng.chance(1, 4) { row + 8..row + 16 } else { at..end.min(f.len()) };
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
    if rng.chance(1, 8) {
        let at = f.len() - TAIL + below(rng, TAIL);
        f[at] = rng.next_u32() as u8;
    }
    if rng.chance(1, 16) {
        f.truncate(below(rng, seed.len() + 1));
    }
    f
}

/// 種を変えて読んでも、別に書いた読みと同じ。どの表の壊れ方も出ること。
#[test]
fn verticals_survive_seeded_mutations() {
    let mut rng = ChaCha::from_u64(0x5eed_0b01);
    let seeds = vert_seeds();
    let mut broken: BTreeMap<Option<[u8; 4]>, usize> = BTreeMap::new();
    for k in 0..6000 {
        let (name, seed) = &seeds[k % seeds.len()];
        let case = mutated(&mut rng, seed);
        let first = if *name == "cff-vorg-many" { u32::try_from(rng.below(3000)).unwrap() } else { 0 };
        let out = compare(&format!("{k} 件目（{name}）"), &case, first..first + 40);
        if out.faces > 0 {
            *broken.entry(VertFace::open(&case, 0).and_then(|f| f.broken)).or_default() += 1;
        }
    }
    let least = [None, Some(*b"vhea"), Some(*b"vmtx"), Some(*b"VORG")];
    assert!(least.iter().all(|t| broken.get(t).is_some_and(|n| *n > 300)), "{broken:?}");
}

/// 値のビットが、どのターゲットでも同じ（D1）：種のダイジェスト（FNV-1a）。値を変える変更をしたら、版の規則（determinism.md §8）を
/// 確かめて書き直す。
#[test]
fn verticals_have_the_pinned_bits() {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |v: u64| v.to_le_bytes().iter().for_each(|&b| h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    for (_, data) in vert_seeds() {
        let asks = asks(&data);
        let list: Vec<VarAsk<'_>> = asks.iter().map(ask_of).collect();
        font_verticals(&source(&data), None, &list, 0..100, AT, &Never, &mut |a| {
            eat(a.broken.map_or(0, |t| u32::from_be_bytes(t).into()));
            a.placed.iter().for_each(|v| eat(v.to_bits()));
        });
    }
    assert_eq!(format!("{h:016x}"), "d7cc8749d48fe22c");
}

/// 読む途中のどこで中止しても、勘定が崩れず、確保をすべて返す。
#[test]
fn verticals_survive_cancellation() {
    let rows: Vec<(u16, i16)> = (0..u16::MAX).map(|g| (g, 1)).collect();
    let file = source(&listed_font(0, &rows).build());
    let ask = Ask::default();
    let list = [ask_of(&ask)];
    let full = font_verticals(&file, None, &list, 0..9, AT, &Never, &mut |_| {});
    let checks = u32::try_from(full.work >> 16).unwrap();
    assert!(checks >= 2, "{checks}");
    for calls in 0..checks {
        let c = AfterCalls { left: AtomicU32::new(calls) };
        let (out, heap) = measure(|| font_verticals(&file, None, &list, 0..9, AT, &c, &mut |_| {}));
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

/// 種を、128 KiB のスタックで読む。
#[test]
fn verticals_on_a_small_stack() {
    for (name, data) in vert_seeds() {
        let file = source(&data);
        let asks = asks(&data);
        let out = on_small_stack(move || {
            let list: Vec<VarAsk<'_>> = asks.iter().map(ask_of).collect();
            font_verticals(&file, None, &list, 0..100, AT, &Never, &mut |_| {})
        });
        assert_eq!(out.check, Check::Ok, "{name}");
    }
}
