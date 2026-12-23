//! 座標・送り・高さの試験（手で計算した値。全体は `tests/mutate_font_var.rs` が、別に書いた読みと照らす）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::glyph::simple;
use sumie_testkit::font_gen::var::{D, Tuple, avar, glyph_variations, gvar, hvar_mapped, index_map, mvar_records};
use sumie_testkit::font_gen::{FontBuilder, Os2, VarData, fvar, hvar, os2, var_store};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::set::FontSet;
use crate::font::sfnt::Tag;
use crate::font::spec::{AxisValue, Families, Slope};
use crate::{FontKey, FontSource};

const F: i32 = ONE;

fn weight(w: f64) -> FontSpec<'static> {
    let families = Families { names: &[], ends: &[] };
    let (slope, variations) = (Slope::Normal, &[][..]);
    FontSpec { families, weight: w, stretch: 100.0, slope, size: 16.0, optical: true, variations, language: None }
}

/// 書体 1 つと、座標の組の置き場で、試す。
fn with<R>(files: &[FontBuilder], run: impl FnOnce(&Budget<'_>, &FontSet, &mut Variations<'_>) -> R) -> R {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let sources: Vec<_> =
        files.iter().zip(0u8..).map(|(f, k)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.build()) }).collect();
    let set = FontSet::register(&b, &sources, u32::MAX).unwrap();
    let mut vars = Variations::new(&b);
    let out = run(&b, &set, &mut vars);
    drop(vars);
    assert!(!b.over_released());
    out
}

fn light_to_black() -> FontBuilder {
    FontBuilder::new(1000, &[(500, 0), (600, 0)]).table(b"fvar", fvar(&[(*b"wght", [100 * F, 400 * F, 900 * F])], &[]))
}

/// 太さ `w` の座標。
fn coord(f: &FontBuilder, w: f64) -> i16 {
    with(std::slice::from_ref(f), |_, set, vars| {
        let no = vars.locate(FaceNo(0), set.face(FaceNo(0)).unwrap(), &weight(w), false).unwrap();
        vars.coords(no).first().map_or(0, |c| c.0)
    })
}

/// 正規化：既定が 0、端が ±1。16.16 で割ってから、F2DOT14 に丸める。
#[test]
fn normalized_coordinates() {
    let f = light_to_black();
    let of = |w: f64| f64::from(coord(&f, w)) / f64::from(D);
    assert_eq!([1.0, 100.0, 250.0, 400.0, 525.0, 900.0, 1000.0].map(of), [-1.0, -1.0, -0.5, 0.0, 0.25, 1.0, 1.0]);
    // 100/300 = 21,845.33/65,536 → 21,845 → (21,845 + 2) >> 2 = 5,461、反対の側は (−21,845 + 2) >> 2 = −5,461
    let thirds = light_to_black().table(b"fvar", fvar(&[(*b"wght", [100 * F, 400 * F, 700 * F])], &[]));
    assert_eq!([coord(&thirds, 500.0), coord(&thirds, 300.0)], [5461, -5461]);
    // 半分は、下の桁の足し算で正の向きへ丸まる（6/65,536 → 2、−6/65,536 → −1）
    assert_eq!([(6 + 2) >> 2, (-6 + 2) >> 2], [2, -1]);
    // 既定が端の軸
    let one_sided = light_to_black().table(b"fvar", fvar(&[(*b"wght", [400 * F, 400 * F, 900 * F])], &[]));
    assert_eq!([coord(&one_sided, 100.0), coord(&one_sided, 900.0)], [0, D]);
}

/// 払う手間：軸ごと（値を決める段と正規化の段）と、`avar` の写しの組ごと。
#[test]
fn pays_by_the_axes() {
    let work = |axes: usize, map: usize| {
        let axes: Vec<_> = (0..axes).map(|k| ([b'A' + k as u8; 4], [100 * F, 400 * F, 900 * F])).collect();
        let mut f = FontBuilder::new(1000, &[(500, 0)]).table(b"fvar", fvar(&axes, &[]));
        if map > 0 {
            f = f.table(b"avar", avar(&vec![vec![(0, 0); map]; axes.len()]));
        }
        with(&[f], |b, set, vars| {
            // 既定の実体なので、番号を引く前に終わる。2 度目は置き場を確保しない
            let mut last = 0;
            for _ in 0..2 {
                let before = b.work();
                vars.locate(FaceNo(0), set.face(FaceNo(0)).unwrap(), &weight(400.0), false).unwrap();
                last = b.work() - before;
            }
            last
        })
    };
    // 軸 1 つ：軸を探す 4 度・値・正規化と、値と座標を置く手間
    let stored = 2 * cost::OP_STEP + cost::copy(4) + cost::copy(2);
    let axis = 6 * cost::VAR_AXIS + stored;
    assert_eq!([work(3, 0) - work(1, 0), work(7, 0) - work(3, 0)], [2 * axis, 4 * axis]);
    assert_eq!([work(3, 5) - work(3, 0), work(3, 9) - work(3, 5)], [15 * cost::OP_STEP, 12 * cost::OP_STEP]);
}

/// `avar` の写しと、使わない写し。
#[test]
fn axis_maps() {
    let mapped = |map: &[(i16, i16)], w: f64| coord(&light_to_black().table(b"avar", avar(&[map.to_vec()])), w);
    let bent = [(-D, -D), (0, 0), (D / 2, D / 4), (D, D)];
    assert_eq!(
        [100.0, 250.0, 525.0, 650.0, 775.0, 900.0].map(|w| mapped(&bent, w)),
        [-D, -D / 2, D / 8, D / 4, 5 * (D / 8), D]
    );
    // 元が増えない組と、先が減る組は読み飛ばす
    let noisy = [(-D, -D), (0, 0), (0, D / 8), (-D / 2, D / 8), (D / 2, D / 4), (3 * (D / 4), D / 8), (D, D)];
    assert_eq!([525.0, 650.0, 775.0].map(|w| mapped(&noisy, w)), [525.0, 650.0, 775.0].map(|w| mapped(&bent, w)));
    // 決まった 3 つの組のどれかがなければ、写さない
    for miss in [0usize, 1, 3] {
        let mut map = bent.to_vec();
        map.remove(miss);
        assert_eq!(mapped(&map, 650.0), D / 2, "{miss}");
    }
    // 軸の数が違う・版が違う・途中で切れた表
    let two = light_to_black().table(b"avar", avar(&[bent.to_vec(), bent.to_vec()]));
    assert_eq!(coord(&two, 650.0), D / 2);
    assert_eq!(
        coord(&light_to_black().table(b"avar", avar(&[bent.to_vec()])).patch(b"avar", 0, &[0, 2]), 650.0),
        D / 2
    );
    let short = avar(&[bent.to_vec()]);
    assert_eq!(coord(&light_to_black().table(b"avar", short[..short.len() - 4].to_vec()), 650.0), D / 2);
}

/// 番号：同じ書体の同じ座標は同じ番号で、既定の座標は 0。乱数の順に入れても、線形に探した答えと同じ。
#[test]
fn coordinates_are_numbered_once() {
    let axes: Vec<_> = [b"wght", b"AAAA", b"BBBB"].map(|t| (*t, [100 * F, 400 * F, 900 * F])).to_vec();
    let font = |n: usize| FontBuilder::new(1000, &[(500, 0)]).table(b"fvar", fvar(&axes[..n], &[]));
    with(&[font(3), font(1), font(3)], |_, set, vars| {
        let mut rng = ChaCha::from_u64(0x5eed_0711);
        let mut known: Vec<(u32, Vec<i16>)> = Vec::new();
        for _ in 0..9000 {
            let face = rng.below(3) as u32;
            let mut value = || [100.0, 325.0, 400.0, 401.0, 650.0, 900.0][rng.below(6) as usize];
            let axis = |tag: &[u8; 4], value| AxisValue { axis: Tag(*tag), pad: [0; 4], value };
            let list = [axis(b"AAAA", value()), axis(b"BBBB", value())];
            let spec = FontSpec { variations: &list, ..weight(value()) };
            let no = vars.locate(FaceNo(face), set.face(FaceNo(face)).unwrap(), &spec, false).unwrap();
            let coords: Vec<i16> = vars.coords(no).iter().map(|c| c.0).collect();
            let Some(k) = (no.0 as usize).checked_sub(1) else {
                assert!(coords.is_empty());
                assert!(list.iter().all(|v| v.value == 400.0 || face == 1) && spec.weight == 400.0);
                continue;
            };
            if k == known.len() {
                assert!(!known.contains(&(face, coords.clone())));
                known.push((face, coords));
            } else {
                assert_eq!(known[k], (face, coords));
            }
        }
        // 3 軸の 2 書体は 6³ − 1、1 軸は 5
        assert_eq!(known.len(), 2 * 215 + 5);
    });
}

/// 1 軸の置き場：表 0 は 2 行（字形 0・1）、表 1 は 1 行。
fn store() -> Vec<u8> {
    let data = |rows: Vec<Vec<i32>>| VarData { regions: vec![0], words: 1, long: false, rows };
    var_store(1, &[vec![[0, D, D]]], &[data(vec![vec![10], vec![-101]]), data(vec![vec![-999]])])
}

fn advances(f: &FontBuilder, w: f64) -> [Option<i32>; 3] {
    with(std::slice::from_ref(f), |_, set, vars| {
        let face = set.face(FaceNo(0)).unwrap();
        let no = vars.locate(FaceNo(0), face, &weight(w), false).unwrap();
        [0, 1, 2].map(|g| vars.glyph_advance(face, no, GlyphId(g)).unwrap())
    })
}

/// 送り：`HVAR`（写しの有無）。半分は大きい方へ丸め、負にはしない。
#[test]
fn advances_from_hvar() {
    let f = light_to_black().table(b"HVAR", hvar(&store()));
    assert_eq!(advances(&f, 400.0), [Some(500), Some(600), None]);
    assert_eq!(advances(&f, 900.0), [Some(510), Some(499), None]);
    assert_eq!(advances(&f, 650.0), [Some(505), Some(550), None]); // −50.5 → −50
    assert_eq!(advances(&f, 100.0), [Some(500), Some(600), None]);
    let mapped = |map: Vec<u8>| advances(&light_to_black().table(b"HVAR", hvar_mapped(&store(), &map)), 900.0);
    assert_eq!(mapped(index_map(0, 1, 1, &[(1, 0), (0, 0)])), [Some(0), Some(610), None]);
    // 写しの外は、最後の項
    assert_eq!(mapped(index_map(1, 3, 9, &[(0, 1)])), [Some(399), Some(499), None]);
    // 下の桁が 9 ビット以上の写し
    assert_eq!(mapped(index_map(0, 2, 9, &[(0, 1), (1, 0)])), [Some(399), Some(0), None]);
    assert_eq!(mapped(index_map(0, 3, 16, &[(1, 0), (0, 0)])), [Some(0), Some(610), None]);
    // 差分なしの印と、ない表
    assert_eq!(mapped(index_map(1, 4, 16, &[(0xffff, 0xffff), (2, 0)])), [Some(500), Some(600), None]);
    // 読めない写しは、ないのと同じ
    assert_eq!(mapped(vec![2, 0, 0, 1, 0]), [Some(510), Some(499), None]);
}

/// `HVAR` のない書体の送りは、`gvar` が仮の点を動かす量から。
#[test]
fn advances_from_phantom_points() {
    let square = simple(&[&[(0, 0, true), (9, 0, true), (9, 9, true)]]);
    let phantom = |origin: i16, end: i16| Tuple::some(&[D], &[(3, origin, 0), (4, end, 0)]);
    let empty = Tuple::all(&[D], &[(-5, 0), (30, 0), (0, 0), (0, 0)]);
    let data = [glyph_variations(None, &[phantom(7, 50)]), glyph_variations(None, &[empty])];
    let f = light_to_black().with_glyf(&[square, vec![]], true).table(b"gvar", gvar(1, &[], &data, true));
    assert_eq!(advances(&f, 900.0), [Some(543), Some(635), None]);
    assert_eq!(advances(&f, 650.0), [Some(522), Some(618), None]); // 21.5 → 22、17.5 → 18
    // 輪郭の表か gvar がなければ、動かない
    assert_eq!(advances(&f.clone().without(b"glyf"), 900.0), [Some(500), Some(600), None]);
    assert_eq!(advances(&f.without(b"gvar"), 900.0), [Some(500), Some(600), None]);
}

/// 高さ：`hdsc` は上向きの差分なので、下の高さからは引く。x の高さと大文字の高さは 0 未満にならない。
#[test]
fn heights_from_mvar() {
    let v = Os2 { x_height: 480, cap_height: 700, ..Os2::default() };
    let records = [(b"cpht", 1, 0), (b"hasc", 0, 0), (b"hdsc", 0, 1), (b"xhgt", 0, 0)];
    let f = light_to_black().table(b"OS/2", os2(&v)).table(b"MVAR", mvar_records(&store(), &records));
    let at = |f: &FontBuilder, w: f64| {
        with(std::slice::from_ref(f), |_, set, vars| {
            let face = set.face(FaceNo(0)).unwrap();
            let no = vars.locate(FaceNo(0), face, &weight(w), false).unwrap();
            let h = vars.heights(face, no);
            [h.ascent, h.descent, h.x_height, h.cap_height]
        })
    };
    assert_eq!(at(&f, 400.0), [800, 200, 480, 700]);
    assert_eq!(at(&f, 900.0), [810, 301, 490, 0]);
    assert_eq!(at(&f, 650.0), [805, 250, 485, 201]); // hdsc −50.5 → −50、cpht −499.5 → −499
    let none = light_to_black().table(b"OS/2", os2(&v)).table(b"MVAR", mvar_records(&store(), &[]));
    assert_eq!(at(&none, 900.0), [800, 200, 480, 700]);
    // 記録の大きさは表に書いてある（8 より大きければ、余りを読み飛ばす。小さければ、記録はない）
    let sized = |size: usize| {
        let short = mvar_records(&store(), &records);
        let mut d = short[..12].to_vec();
        d[6..8].copy_from_slice(&(size as u16).to_be_bytes());
        d[10..12].copy_from_slice(&((12 + 4 * size) as u16).to_be_bytes());
        for r in short[12..12 + 4 * 8].chunks(8) {
            d.extend(r.iter().copied().chain([0xff; 4]).take(size));
        }
        d.extend(&short[12 + 4 * 8..]);
        at(&light_to_black().table(b"OS/2", os2(&v)).table(b"MVAR", d), 900.0)
    };
    assert_eq!([8, 10, 12].map(sized), [[810, 301, 490, 0]; 3]);
    assert_eq!(sized(6), [800, 200, 480, 700]);
    // `OS/2` に書いていない高さは、書いていないまま（x の高さだけがない書体は New York）
    let missing = light_to_black()
        .table(b"OS/2", os2(&Os2 { x_height: 0, ..v }))
        .table(b"MVAR", mvar_records(&store(), &records));
    assert_eq!(at(&missing, 900.0), [810, 301, 0, 0]);
    assert_eq!(at(&missing, 650.0), [805, 250, 0, 201]);
}

/// 印を立てたあとの、最初の確かめでだけ止める。
#[derive(Default)]
struct Once(std::sync::atomic::AtomicBool);

impl crate::cancel::Cancel for Once {
    fn cancelled(&self) -> bool {
        self.0.swap(false, std::sync::atomic::Ordering::Relaxed)
    }
}

/// 印を立てる口を受けて試し、途中で止まったかを返す。
type Try<'t> = &'t dyn Fn(&mut Variations<'_>, Face<'_>, &dyn Fn()) -> bool;

/// 途中のどこで止まっても、数えた量は合い、続けて呼んでも落ちない（止まったあとの番号は決めない：使う側は文書ごとやめる）。持ち出した
/// 置き場は戻っている。
#[test]
fn interrupted_calls_leave_the_tables_whole() {
    let dots: Vec<(i16, i16, bool)> = (0..60).map(|k| (k * 3, k % 7, true)).collect();
    let data = [glyph_variations(None, &[Tuple::some(&[D], &[(3, 5, 6), (60, 7, 0), (61, 50, 0)])]), vec![]];
    let plain = light_to_black().with_glyf(&[simple(&[&dots]), vec![]], true).table(b"gvar", gvar(1, &[], &data, true));
    let every = crate::budget::CANCEL_INTERVAL;
    let try_all = |f: FontBuilder, most: u64, run: Try<'_>| {
        let bytes = Arc::new(f.build());
        (1..most)
            .filter(|before| {
                let c = Once::default();
                let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &c);
                let source = FontSource { key: FontKey([0; 32]), data: bytes.clone() };
                let set = FontSet::register(&b, &[source], u32::MAX).unwrap();
                let held = b.bytes();
                let mut vars = Variations::new(&b);
                // 確かめの境の `before` 単位手前まで払ってから、印を立てる
                let arm = || {
                    while !(b.work() + before).is_multiple_of(every) {
                        b.spend((every - (b.work() + before) % every).min(every / 2)).unwrap();
                    }
                    c.0.store(true, std::sync::atomic::Ordering::Relaxed);
                };
                let stopped = run(&mut vars, set.face(FaceNo(0)).unwrap(), &arm);
                drop(vars);
                assert!(b.bytes() == held && !b.over_released(), "{before}");
                stopped
            })
            .count()
    };
    let locate = |vars: &mut Variations<'_>, face: Face<'_>, w: f64| {
        vars.locate(FaceNo(0), face, &weight(w), false).map(|n| n.0)
    };
    let stopped = try_all(light_to_black().table(b"HVAR", hvar(&store())), 400, &|vars, face, arm| {
        let first = [500.0, 600.0].map(|w| locate(vars, face, w).unwrap());
        arm();
        // 止まらずに終われば、印が残っている
        if locate(vars, face, 700.0).is_ok() {
            return false;
        }
        let again = [500.0, 600.0, 700.0, 800.0].map(|w| locate(vars, face, w).unwrap());
        assert_eq!(again[..2], first);
        true
    });
    assert!(stopped > 50, "{stopped}");
    let stopped = try_all(plain, 3000, &|vars, face, arm| {
        let no = CoordsNo(locate(vars, face, 900.0).unwrap());
        arm();
        if vars.glyph_advance(face, no, GlyphId(0)).is_ok() {
            return false;
        }
        assert_eq!(vars.glyph_advance(face, no, GlyphId(0)).unwrap(), Some(543));
        true
    });
    assert!(stopped > 300, "{stopped}");
}

/// `f` の書体に、太さ `first` の番号を作ったあと、`last` の番号と、それを引く手間。
fn located(f: FontBuilder, first: &[f64], last: f64) -> (u32, u64) {
    with(&[f], |b, set, vars| {
        let face = set.face(FaceNo(0)).unwrap();
        for &w in first {
            vars.locate(FaceNo(0), face, &weight(w), false).unwrap();
        }
        let before = b.work();
        let no = vars.locate(FaceNo(0), face, &weight(last), false).unwrap();
        (no.0, b.work() - before)
    })
}

/// 番号を引く手間：軸のない書体は 1 歩で 0 番。組があれば、鍵の語を並べる分・木の分かれ目ごと・鍵の語を比べる分。
#[test]
fn pays_for_the_numbers() {
    assert_eq!(located(FontBuilder::new(1000, &[(500, 0)]), &[], 900.0), (0, cost::OP_STEP));
    let base = located(light_to_black(), &[400.0], 400.0).1;
    // 組が 1 つ：分かれ目はなく、鍵の 2 語（書体と座標）を並べて比べる（比べの始めに 1）
    let key = 2 * (cost::OP_STEP + cost::copy(4)) + 1 + 2;
    assert_eq!(located(light_to_black(), &[900.0], 900.0), (1, base + key));
    // 900 は 0x4000、650 は 0x2000、525 は 0x1000：上のビットから分かれる
    let deep = |w| located(light_to_black(), &[900.0, 650.0, 525.0], w).1 - base - key;
    assert_eq!([900.0, 650.0, 525.0].map(deep), [1, 2, 2].map(|n| n * cost::SEARCH_STEP));
    // 新しい組を挟む所まで下りる分：900・650 のあとの 525 は分かれ目 1 つの下、650・525 のあとの 900 は根の上に入る
    let under = located(light_to_black(), &[900.0, 650.0], 525.0).1;
    assert_eq!(under - located(light_to_black(), &[650.0, 525.0], 900.0).1, cost::SEARCH_STEP);
}

/// 送りの口は 1 歩から。高さは、4 つの名前のそれぞれを二分探索で探す（記録がなくても、見終わるまでの歩数を払う）。
#[test]
fn pays_for_advances_and_heights() {
    with(&[light_to_black()], |b, set, vars| {
        let face = set.face(FaceNo(0)).unwrap();
        let before = b.work();
        vars.glyph_advance(face, CoordsNo(0), GlyphId(0)).unwrap();
        assert_eq!(b.work() - before, cost::OP_STEP);
    });
    let none = located(light_to_black(), &[], 900.0).1;
    let empty = located(light_to_black().table(b"MVAR", mvar_records(&store(), &[])), &[], 900.0).1;
    assert!(empty - none >= 4 * 16 * cost::SEARCH_STEP + cost::VAR_AXIS, "{}", empty - none);
}

/// 版の違う `MVAR`・`HVAR` と、記録の大きさが 8 バイトに満たない `MVAR` は、ないのと同じ。項が 0 個の写しも、ないのと同じ。
#[test]
fn heads_of_other_versions() {
    let ascent = |at: usize, v: u8| {
        let mut d = mvar_records(&store(), &[(b"hasc", 0, 0)]);
        d[at] = v;
        with(&[light_to_black().table(b"MVAR", d)], |_, set, vars| {
            let face = set.face(FaceNo(0)).unwrap();
            let no = vars.locate(FaceNo(0), face, &weight(900.0), false).unwrap();
            vars.heights(face, no).ascent - vars.heights(face, CoordsNo(0)).ascent
        })
    };
    assert_ne!(ascent(1, 1), 0);
    assert_eq!([ascent(1, 2), ascent(7, 6)], [0, 0]);

    let mut d = hvar(&store());
    d[1] = 2;
    assert_eq!(advances(&light_to_black().table(b"HVAR", d), 900.0), [Some(500), Some(600), None]);
    let empty = light_to_black().table(b"HVAR", hvar_mapped(&store(), &index_map(0, 1, 1, &[])));
    assert_eq!(advances(&empty, 900.0), advances(&light_to_black().table(b"HVAR", hvar(&store())), 900.0));
}

/// 送りを `gvar` から読む置き場は使い回す：2 度目からは確保の手間がなく、同じ手間になる。
#[test]
fn the_room_for_advances_is_reused() {
    let square = simple(&[&[(0, 0, true), (9, 0, true), (9, 9, true)]]);
    let data = [glyph_variations(None, &[Tuple::some(&[D], &[(4, 50, 0)])]), vec![]];
    let f = light_to_black().with_glyf(&[square, vec![]], true).table(b"gvar", gvar(1, &[], &data, true));
    with(&[f], |b, set, vars| {
        let face = set.face(FaceNo(0)).unwrap();
        let no = vars.locate(FaceNo(0), face, &weight(900.0), false).unwrap();
        let mut read = || {
            let (work, bytes) = (b.work(), b.bytes());
            assert_eq!(vars.glyph_advance(face, no, GlyphId(0)).unwrap(), Some(550));
            (b.work() - work, b.bytes() - bytes)
        };
        let [first, second, third] = [read(), read(), read()];
        // 手間の半分より多くが、初めの確保の 0 埋め
        assert!(second.0 * 2 < first.0 && first.1 > 0, "{first:?} {second:?}");
        assert_eq!((second.1, third), (0, second));
    });
}
