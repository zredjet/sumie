#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::float_cmp,
    reason = "試験"
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

fn bx(x0: i64, y0: i64, x1: i64, y1: i64) -> PixelBox {
    PixelBox { x0, y0, x1, y1 }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn i(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn s(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.i((hi - lo + 1) as u64) as i64
    }
}

#[test]
fn reach_and_box_width() {
    assert_eq!([reach(0), reach(1), reach(2), reach(3), reach(4), reach(5)], [0, 0, 2, 3, 5, 6]);
    // d = ⌊σ·3·√(2π)/4 + 0.5⌋
    assert_eq!(box_d(1.0), 2);
    assert_eq!(box_d(2.0), 4);
    assert_eq!(box_d(0.2), 0);
    assert_eq!(box_d(10_000.0), box_d(MAX_SIGMA));
    // 届きは 3 つの箱の片側の和（奇数は 3·⌊d/2⌋、偶数は d/2 + d/2 + (d/2 − 1)）
    for d in 2..40u32 {
        let w: [u32; 3] = if d % 2 == 1 { [d, d, d] } else { [d, d, d + 1] };
        let total: i64 = w.iter().map(|&x| i64::from(x) - 1).sum();
        assert!(reach(d) * 2 >= total, "{d}");
    }
}

/// 丸めは 0〜255 に収まり、和について単調（d < 256 の固定小数と、それ以上の正確な割り算）。
#[test]
fn box_rounding_is_monotone_and_bounded() {
    for d in [2u32, 3, 4, 7, 16, 99, 255, 256, 400] {
        let prod = if d % 2 == 1 { u64::from(d).pow(3) } else { u64::from(d).pow(2) * u64::from(d + 1) };
        let mut last = 0u64;
        let step = (prod / 7).max(1);
        let mut t = 0u64;
        while t <= 255 * prod {
            let v = box_round(t, prod, d);
            assert!(v <= 255 && v >= last, "{d} {t}");
            last = v;
            t += step;
        }
        assert_eq!(box_round(255 * prod, prod, d), 255, "{d}");
        assert_eq!(box_round(0, prod, d), 0, "{d}");
    }
}

/// 乱れた filter の鎖（feFlood・feOffset・feMerge・ぼかし。入力は中身・α・前のプリミティブ）。
struct Chain {
    prims: Vec<PlanPrim>,
    inputs: Vec<u32>,
    fr: PixelBox,
}

fn random_chain(r: &mut Rng) -> Chain {
    let fr = bx(r.s(-8, 2), r.s(-8, 2), r.s(20, 34), r.s(18, 30));
    let n = 1 + r.i(6) as usize;
    let mut prims = Vec::new();
    let mut inputs = Vec::new();
    for k in 0..n {
        let mut q = PRIM_ZERO;
        q.linear = r.i(2) as u8;
        q.sub = if r.i(3) == 0 { fr } else { meet(bx(r.s(-10, 12), r.s(-10, 12), r.s(6, 40), r.s(6, 40)), fr) };
        let pick = |r: &mut Rng| -> u32 {
            match r.i(4) {
                0 => IN_SOURCE_GRAPHIC,
                1 if k > 0 => IN_SOURCE_ALPHA,
                _ if k > 0 => r.i(k as u64) as u32,
                _ => IN_SOURCE_GRAPHIC,
            }
        };
        let at = inputs.len() as u32;
        match r.i(4) {
            0 => {
                q.kind = K_FLOOD;
                q.color = [r.i(256) as f64, r.i(256) as f64, r.i(256) as f64, [0.0, 0.4, 1.0][r.i(3) as usize]];
                q.inputs = [at, 0];
            }
            1 => {
                q.kind = K_SHIFT;
                q.shift = [r.s(-6, 6), r.s(-6, 6)];
                inputs.push(pick(r));
                q.inputs = [at, 1];
            }
            2 => {
                let m = r.i(4) as u32;
                for _ in 0..m {
                    inputs.push(pick(r));
                }
                q.kind = match m {
                    0 => K_EMPTY,
                    1 => K_SHIFT,
                    _ => K_MERGE,
                };
                q.inputs = [at, m];
            }
            _ => {
                q.kind = K_BLUR;
                q.d = [r.i(9) as u32, r.i(9) as u32];
                inputs.push(pick(r));
                q.inputs = [at, 1];
            }
        }
        prims.push(q);
    }
    Chain { prims, inputs, fr }
}

/// 中身の画素（乗算済み。中身の和の矩形 `u` の外は透明）。
fn source_px(u: &PixelBox, x: i64, y: i64) -> [u8; 4] {
    if !holds(u, x, y) {
        return [0; 4];
    }
    let h = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) as u64;
    let a = (h % 256) as u8;
    let c = |s: u64| ((h >> s) % (u64::from(a) + 1)) as u8;
    [c(8), c(16), c(24), a]
}

/// 鎖を要る範囲 `need` で描く（`wide` なら区域の前向きを幾何の決まった箱の全体から始める：中身の外の値は透明なので同じ画素に
/// なるはず）。描く先は `need` の矩形。
fn run(c: &Chain, u: PixelBox, need: PixelBox, wide: bool) -> Vec<u8> {
    let bp = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let mut prims = c.prims.clone();
    let n = prims.len();
    // 計画：中身の要る範囲・区域・区画（要る範囲は filter の領域の全体）
    let mut needs = vec![PixelBox::EMPTY; n];
    backward(&prims, &c.inputs, c.fr, false, needs.as_mut_slice(), &bp).unwrap();
    let src = if wide { GEOM } else { u };
    zones(&mut prims, &c.inputs, src, &needs, &bp).unwrap();
    let mut free: MVec<'_, u32> = MVec::with_capacity(&bp, 2 * n + 2).unwrap();
    let slots = assign_slots(&mut prims, &c.inputs, &mut free, &bp).unwrap();
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let out = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
    let f = PlanFilter { region: c.fr, out, prims: [0, n as u32], slots, ninputs: c.inputs.len() as u32 };
    // 描く段：範囲の要る範囲と中身の層
    let mut work: MVec<'_, Work> = MVec::with_capacity(&b, n).unwrap();
    let s = region(&f, &prims, &c.inputs, need, &mut work, &b).unwrap();
    let s = meet(s, u);
    let mut src_px = vec![0u8; (s.area() * 4) as usize];
    for y in s.y0..s.y1 {
        for x in s.x0..s.x1 {
            let at = (((y - s.y0) * s.width() as i64 + (x - s.x0)) * 4) as usize;
            src_px[at..at + 4].copy_from_slice(&source_px(&u, x, y));
        }
    }
    let (slot_bytes, row_len) = layout(&prims, work.as_slice());
    let mut slot_px = vec![0xA5u8; (slot_bytes * u64::from(slots)) as usize];
    let mut rows = vec![0u64; (row_len * 2) as usize];
    let mut target = vec![0u8; (need.area() * 4) as usize];
    let stride = (need.width() * 4) as usize;
    execute(
        &prims,
        &c.inputs,
        work.as_slice(),
        Bufs { src: &src_px, src_b: s, slots: &mut slot_px, slot_bytes: slot_bytes as usize, rows: &mut rows },
        Target { data: &mut target, stride, b: need },
        &b,
    )
    .unwrap();
    // 払いは見積もりの式の内
    let spent = b.work();
    let bound = work_of(&prims, &c.inputs, work.as_slice(), meet(work.as_slice()[n - 1].zone, need))
        + region_work(n as u64, c.inputs.len() as u64)
        + cost::ALLOC_STEP;
    assert!(spent <= bound, "払い {spent} > 式 {bound}");
    target
}

/// 区域の前向きを中身の箱から始めた描画は、filter の領域の全体から始めた描画と同じ（前向きが狭すぎると全体の描画でも黙って
/// 違う絵になる。計画 §10）。範囲の描画は全体の描画の同じ矩形と同じ。
#[test]
fn zones_are_sound_and_regions_match() {
    let mut r = Rng(0x00f1_17e2_d2a0_0001);
    for case in 0..400 {
        let c = random_chain(&mut r);
        // 中身は filter の領域の外へもはみ出す（源は領域で切らない）
        let u = bx(r.s(-16, 10), r.s(-16, 10), r.s(11, 46), r.s(11, 44));
        let full = c.fr;
        let a = run(&c, u, full, false);
        let w = run(&c, u, full, true);
        assert!(a == w, "{case} 件目：区域を広げると画素が変わる");
        // 範囲
        for _ in 0..4 {
            let x0 = r.s(full.x0, full.x1 - 1);
            let y0 = r.s(full.y0, full.y1 - 1);
            let need = bx(x0, y0, r.s(x0 + 1, full.x1), r.s(y0 + 1, full.y1));
            let part = run(&c, u, need, false);
            for y in need.y0..need.y1 {
                for x in need.x0..need.x1 {
                    let pa = (((y - need.y0) * need.width() as i64 + (x - need.x0)) * 4) as usize;
                    let fa = (((y - full.y0) * full.width() as i64 + (x - full.x0)) * 4) as usize;
                    assert_eq!(
                        &part[pa..pa + 4],
                        &a[fa..fa + 4],
                        "{case} 件目 ({x}, {y}) 範囲 {need:?} 中身 {u:?} 領域 {:?}\n{:#?}\n{:?}",
                        c.fr,
                        c.prims,
                        c.inputs
                    );
                }
            }
        }
    }
}

/// 値：feOffset は整数のずらし、feFlood は部分領域の決まった色、ぼかしは対称で α の和をおおよそ保つ。
#[test]
fn simple_values() {
    let fr = bx(0, 0, 16, 16);
    let u = bx(4, 4, 8, 8);
    // feOffset (3, −2)
    let mut q = PRIM_ZERO;
    q.kind = K_SHIFT;
    q.shift = [3, -2];
    q.sub = fr;
    q.inputs = [0, 1];
    let c = Chain { prims: vec![q], inputs: vec![IN_SOURCE_GRAPHIC], fr };
    let out = run(&c, u, fr, false);
    for y in 0..16i64 {
        for x in 0..16i64 {
            let at = ((y * 16 + x) * 4) as usize;
            assert_eq!(&out[at..at + 4], &source_px(&u, x - 3, y + 2), "({x}, {y})");
        }
    }
    // feFlood（半透明。部分領域の外は透明）
    let mut q = PRIM_ZERO;
    q.kind = K_FLOOD;
    q.color = [255.0, 0.0, 51.0, 0.5];
    q.sub = bx(2, 3, 10, 12);
    let c = Chain { prims: vec![q], inputs: vec![], fr };
    let out = run(&c, u, fr, false);
    for y in 0..16i64 {
        for x in 0..16i64 {
            let at = ((y * 16 + x) * 4) as usize;
            let want = if holds(&q.sub, x, y) { [128, 0, 26, 128] } else { [0; 4] };
            assert_eq!(&out[at..at + 4], &want, "({x}, {y})");
        }
    }
    // ぼかし（不透明な 1 画素。sRGB）：左右・上下に対称で、α の和は 255 の近く
    let mut q = PRIM_ZERO;
    q.kind = K_BLUR;
    q.d = [3, 3];
    q.sub = fr;
    q.inputs = [0, 1];
    let c = Chain { prims: vec![q], inputs: vec![IN_SOURCE_ALPHA], fr };
    let one = bx(8, 8, 9, 9);
    let out = run(&c, one, fr, false);
    let alpha = |x: i64, y: i64| out[((y * 16 + x) * 4 + 3) as usize];
    let mut sum = 0u32;
    for y in 0..16i64 {
        for x in 0..16i64 {
            sum += u32::from(alpha(x, y));
            if x >= 1 && y >= 1 && x <= 15 && y <= 15 {
                assert_eq!(alpha(x, y), alpha(16 - x, y), "({x}, {y})");
                assert_eq!(alpha(x, y), alpha(x, 16 - y), "({x}, {y})");
            }
        }
    }
    let a = source_px(&one, 8, 8)[3];
    assert!(sum.abs_diff(u32::from(a)) <= 40, "α の和 {sum}（元 {a}）");
}

/// 源（SourceGraphic・SourceAlpha）は filter の領域で切らない（Chrome と同じ）：feOffset は領域の外の中身を運び込み、ぼかしは
/// 領域の外の中身を読む。結果は部分領域（⊆ 領域）で切る。
#[test]
fn sources_are_not_cut_by_the_region() {
    let fr = bx(0, 0, 16, 16);
    // 中身はすべて領域の右の外。(−8, 0) のずらしで x 8..12 に入る
    let u = bx(16, 4, 20, 8);
    let mut q = PRIM_ZERO;
    q.kind = K_SHIFT;
    q.shift = [-8, 0];
    q.sub = fr;
    q.inputs = [0, 1];
    let c = Chain { prims: vec![q], inputs: vec![IN_SOURCE_GRAPHIC], fr };
    let out = run(&c, u, fr, false);
    let mut painted = 0;
    for y in 0..16i64 {
        for x in 0..16i64 {
            let at = ((y * 16 + x) * 4) as usize;
            let want = source_px(&u, x + 8, y);
            assert_eq!(&out[at..at + 4], &want, "({x}, {y})");
            painted += usize::from(want[3] != 0);
        }
    }
    assert!(painted > 0);
    // ぼかし：領域のすぐ外（x 16..18）だけの不透明な中身が、領域の右の縁の列ににじむ
    let mut q = PRIM_ZERO;
    q.kind = K_BLUR;
    q.d = [3, 0];
    q.sub = fr;
    q.inputs = [0, 1];
    let c = Chain { prims: vec![q], inputs: vec![IN_SOURCE_ALPHA], fr };
    let out = run(&c, bx(16, 0, 18, 16), fr, false);
    let alpha = |x: i64, y: i64| out[((y * 16 + x) * 4 + 3) as usize];
    assert!((0..16).all(|y| alpha(15, y) > 0), "右の縁の列ににじまない");
    assert!((0..16).all(|y| alpha(0, y) == 0));
    // 大きなずらしは頭打ちでも絵が変わらない（箱の外は透明）
    assert_eq!(round_shift(1e300), round_shift(SHIFT_CAP));
    assert!(round_shift(-1e300) < -(2 * BOX as i64));
    assert_eq!(round_shift(f64::NAN), 0);
}

/// 1 本のぼかしは、3 つの箱の重みを畳み込んだ素朴な和を 1 度だけ丸めたものと同じ（位置の中心・偶数の幅の非対称を含む）。
#[test]
fn blur_line_matches_the_kernel() {
    let mut r = Rng(0x0b1a_7e11_0000_0002);
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    for _ in 0..300 {
        let d = 2 + r.i(12) as u32;
        let len = 1 + r.i(30) as usize;
        let from = r.s(-20, 20);
        let src: Vec<[u8; 4]> = (0..80)
            .map(|_| {
                let a = r.i(256) as u8;
                [r.i(u64::from(a) + 1) as u8, r.i(u64::from(a) + 1) as u8, r.i(u64::from(a) + 1) as u8, a]
            })
            .collect();
        let base = from - 40;
        let read = |x: i64| src.get((x - base) as usize).copied().unwrap_or([0; 4]);
        let rr = reach(d);
        let mut rows = vec![0u64; (len + 2 * rr as usize) * 8];
        let mut got = vec![[0u8; 4]; len];
        let mut o = |x: i64, v: [u8; 4]| got[(x - from) as usize] = v;
        blur_line(&read, from, from + len as i64, d, 4, &mut rows, &mut o, &b).unwrap();
        // 重み：3 つの箱の畳み込み
        let widths: [usize; 3] = if d % 2 == 1 { [d as usize; 3] } else { [d as usize, d as usize, d as usize + 1] };
        let mut k = vec![1u64];
        for w in widths {
            let mut n = vec![0u64; k.len() + w - 1];
            for (i, &v) in k.iter().enumerate() {
                for j in 0..w {
                    n[i + j] += v;
                }
            }
            k = n;
        }
        assert_eq!(k.len() as i64, 2 * rr + 1, "{d}");
        let prod: u64 = widths.iter().map(|&w| w as u64).product();
        for (j, g) in got.iter().enumerate() {
            let x = from + j as i64;
            let mut want = [0u8; 4];
            for (c, o) in want.iter_mut().enumerate() {
                let t: u64 = k.iter().enumerate().map(|(q, &w)| w * u64::from(read(x - rr + q as i64)[c])).sum();
                *o = box_round(t, prod, d).min(255) as u8;
            }
            let a = want[3];
            for o in want.iter_mut().take(3) {
                *o = (*o).min(a);
            }
            assert_eq!(*g, want, "d {d} x {x}");
        }
    }
}
