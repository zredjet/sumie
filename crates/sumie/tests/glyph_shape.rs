//! 字の型（M5 の単位 P。`plan::glyph`）を、試験の書体と壊した書体の字形で通す試験。点が型の箱の内にあることは、
//! `sumie::fuzzing::glyph_shape` の中で確かめる。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use sumie::fuzzing::{Check, GlyphShapeInput, GlyphShapeOutcome, glyph_shape};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::outline_seeds::{cff_seeds, glyf_seeds};
use sumie_testkit::stack::on_small_stack;

struct Never;

impl Cancel for Never {
    fn cancelled(&self) -> bool {
        false
    }
}

fn set(data: Vec<u8>) -> Option<FontSet> {
    let source = FontSource { key: FontKey([1; 32]), data: Arc::new(data) };
    FontSet::new(&[source], &FontLimits::DEFAULT, &Never).ok()
}

/// 試験の書体（`tests/fonts/resvg/`。名前の順）。
fn fonts() -> Vec<(String, FontSet)> {
    let dir = format!("{}/../../tests/fonts/resvg", env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.retain(|p| p.extension().is_some_and(|x| x == "ttf" || x == "otf"));
    files.sort();
    let sets: Vec<_> = files
        .iter()
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), set(std::fs::read(p).unwrap())?)))
        .collect();
    assert!(sets.len() >= 15, "{}", sets.len());
    sets
}

type Rings = Vec<Vec<[f64; 2]>>;

fn shape(what: &str, set: &FontSet, input: &GlyphShapeInput) -> (GlyphShapeOutcome, Rings) {
    let mut rings: Rings = Vec::new();
    let r = glyph_shape(set, input, &mut |p| match p {
        None => rings.push(Vec::new()),
        Some(p) => rings.last_mut().unwrap().push(p),
    })
    .unwrap();
    assert_eq!(r.check, Check::Ok, "{what} {input:?} {r:?}");
    (r, rings)
}

/// 線形の変形：まっすぐ・縦並び・傾き・反転・縦横で違う倍率・斜め。
fn linears(size: f64) -> [[f64; 4]; 6] {
    let (s, c) = (size * 0.6, size * 0.8);
    [
        [size, 0.0, 0.0, -size],
        [0.0, size, size, 0.0],
        [c, s, s, -c],
        [-size, 0.0, 0.0, -size],
        [size, 0.0, 0.0, -size * 0.3],
        [size, 0.0, size * 0.4, -size * 0.7],
    ]
}

const SYNTHS: [(i32, i32); 4] = [(0, 0), (16_384, 0), (0, 2_048), (16_384, 2_731)];

/// 字形ごとに、1/4 画素の位置 16 通りに置いた字が、同じ型をずらしたものになる（刻みはまっすぐな字なら縦が 1 画素、縦並びなら横が
/// 1 画素。区間の数も手間も同じ）。
#[test]
fn places_shift_the_same_shape() {
    let mut drawn = 0;
    for (name, set) in fonts() {
        for glyph in (1..400).step_by(37) {
            for (k, linear) in linears(23.7).into_iter().enumerate() {
                let (slant, bold) = SYNTHS[k % 4];
                let at = |origin| GlyphShapeInput { face: 0, glyph, slant, bold, linear, origin };
                let (base, rings) = shape(&name, &set, &at([100.0, 50.0]));
                assert_eq!(base.place, Some([100 * 256, 50 * 256]));
                drawn += rings.len();
                let (fine_x, fine_y) = (linear[1] == 0.0 || linear[0] != 0.0, linear[1] != 0.0);
                for q in 1..16i32 {
                    let to = [q % 4, q / 4];
                    let (r, moved) =
                        shape(&name, &set, &at([100.0 + f64::from(to[0]) / 4.0, 50.0 + f64::from(to[1]) / 4.0]));
                    // 1 画素の刻みは、半分から上へ
                    let snap = |v: i32, fine: bool| if fine { v * 64 } else { (v + 2) / 4 * 256 };
                    let by = [snap(to[0], fine_x), snap(to[1], fine_y)];
                    assert_eq!(r.place, Some([100 * 256 + by[0], 50 * 256 + by[1]]), "{name} {glyph} {k}");
                    assert_eq!((r.points, r.loops, r.work), (base.points, base.loops, base.work), "{name} {glyph}");
                    assert_eq!(moved.len(), rings.len());
                    let by = by.map(|v| f64::from(v) / 256.0);
                    for (a, b) in moved.iter().flatten().zip(rings.iter().flatten()) {
                        assert!((a[0] - b[0] - by[0]).abs() < 1e-9 && (a[1] - b[1] - by[1]).abs() < 1e-9, "{name}");
                    }
                }
            }
        }
    }
    assert!(drawn > 2_000, "{drawn}");
}

/// 輪のビットと手間が、どのターゲットでも同じ（D1・D2）：試験の書体の字形の、ずれと点のダイジェスト（FNV-1a）と、点の数と手間の
/// ダイジェスト。前の方が変わったら、版の規則（determinism.md §8）を確かめて書き直す。後の方は、手間の定数の校正で変わってよい。
#[test]
fn shapes_have_the_pinned_bits() {
    let eat = |h: &mut u64, v: u64| {
        v.to_le_bytes().iter().for_each(|&b| *h = (*h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    };
    let (mut h, mut work) = (0xcbf2_9ce4_8422_2325u64, 0xcbf2_9ce4_8422_2325u64);
    // 3 次曲線は、CFF の種の書体から（programs の 33〜52 番）
    let cubic = cff_seeds().into_iter().filter(|(name, _)| ["programs", "programs-2048", "accents"].contains(name));
    let cubic: Vec<_> = cubic.map(|(name, data)| (name.to_owned(), set(data).unwrap(), (1..56).step_by(1))).collect();
    assert_eq!(cubic.len(), 3);
    for (name, set, glyphs) in fonts().into_iter().map(|(name, set)| (name, set, (1..900).step_by(29))).chain(cubic) {
        for (n, glyph) in glyphs.enumerate() {
            // 傾けても寄せる大きさまで（合成の斜体は 248.35 px まで）
            let size = [9.5, 16.0, 40.0, 248.0][n % 4];
            for (k, linear) in linears(size).into_iter().enumerate() {
                let (slant, bold) = SYNTHS[(n / 4 + k) % 4];
                let origin = [300.3 + 0.37 * f64::from(glyph), 200.7 - 0.61 * f64::from(glyph)];
                let (r, rings) = shape(&name, &set, &GlyphShapeInput { face: 0, glyph, slant, bold, linear, origin });
                r.place.unwrap().iter().for_each(|&v| eat(&mut h, u64::from(v.cast_unsigned())));
                [r.points, r.work].iter().for_each(|&v| eat(&mut work, v));
                rings.iter().for_each(|ring| {
                    eat(&mut h, ring.len() as u64);
                    ring.iter().flatten().for_each(|v| eat(&mut h, v.to_bits()));
                });
            }
        }
    }
    assert_eq!([h, work].map(|h| format!("{h:016x}")), ["780604096f741ecf", "ac6d34c05f770fd9"]);
}

fn number(rng: &mut ChaCha) -> f64 {
    let wide = [0.0, -0.0, 1.0, 255.99, 256.0, 1e-300, 1e300, f64::MAX, f64::NAN, f64::INFINITY, 4_194_304.0];
    if rng.chance(1, 6) {
        return *rng.pick(&wide).unwrap();
    }
    (rng.unit_f64() * 2.0 - 1.0) * [1.0, 40.0, 300.0][usize::try_from(rng.below(3)).unwrap()]
}

/// 壊した書体と、端の数を混ぜた変形・合成の量・位置で、落ちない。
#[test]
fn broken_outlines_and_extreme_transforms() {
    let mut rng = ChaCha::from_u64(0x5348_4150);
    let seeds: Vec<_> = glyf_seeds().into_iter().chain(cff_seeds()).collect();
    let (mut placed, mut points) = (0, 0);
    for k in 0..6_000 {
        let (name, seed) = rng.pick(&seeds).unwrap();
        let mut data = seed.clone();
        for _ in 0..rng.below(4) {
            let at = usize::try_from(rng.below(data.len() as u64)).unwrap();
            data[at] = [0, 0x7f, 0x80, 0xff, rng.next_u32().to_le_bytes()[0]][usize::try_from(rng.below(5)).unwrap()];
        }
        let Some(set) = set(data) else { continue };
        // 曲線のある字形（CFF の種の 33〜52 番）も通す
        for glyph in (0..3).chain([(); 3].map(|()| u16::try_from(rng.below(56)).unwrap())) {
            let usual = rng.chance(1, 2);
            let synth = |rng: &mut ChaCha| match rng.below(5) {
                0 => i32::MAX,
                1 => i32::MIN,
                2 => rng.next_u32().cast_signed(),
                3 => 0,
                _ => 2_048,
            };
            let input = GlyphShapeInput {
                face: 0,
                glyph,
                slant: if usual { SYNTHS[k % 4].0 } else { synth(&mut rng) },
                bold: if usual { SYNTHS[k % 4].1 } else { synth(&mut rng) },
                linear: if usual {
                    linears(1.0 + rng.unit_f64() * 255.0)[k % 6]
                } else {
                    [(); 4].map(|()| number(&mut rng))
                },
                origin: [number(&mut rng), number(&mut rng)],
            };
            let (r, rings) = shape(name, &set, &input);
            placed += u32::from(r.place.is_some());
            points += rings.iter().map(Vec::len).sum::<usize>();
            assert!(rings.iter().flatten().flatten().all(|v| v.is_finite()), "{name} {input:?}");
        }
    }
    assert!(placed > 5_000 && points > 50_000, "{placed} {points}");
}

#[test]
fn shapes_on_a_small_stack() {
    for (name, data) in glyf_seeds().into_iter().chain(cff_seeds()) {
        let Some(set) = set(data) else { continue };
        on_small_stack(move || {
            for glyph in 0..56 {
                let input = GlyphShapeInput {
                    face: 0,
                    glyph,
                    slant: 16_384,
                    bold: 2_048,
                    linear: linears(200.0)[2],
                    origin: [0.3, 0.6],
                };
                shape(name, &set, &input);
            }
        });
    }
}
