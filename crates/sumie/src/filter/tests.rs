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

/// 乱れた filter の鎖（feFlood・feOffset・feMerge・ぼかし・色の段。入力は中身・α・前のプリミティブ）。
struct Chain {
    prims: Vec<PlanPrim>,
    inputs: Vec<u32>,
    fr: PixelBox,
    /// 色の段の表（[`PlanPrim::aux`] の番号）
    colors: Vec<ColorOp>,
}

impl Chain {
    fn new(prims: Vec<PlanPrim>, inputs: Vec<u32>, fr: PixelBox) -> Chain {
        Chain { prims, inputs, fr, colors: Vec::new() }
    }
}

/// 乱れた色の段（行列か表。α の行の足す項・α の表の 0 が正なら透明を色にする）。
fn random_op(r: &mut Rng) -> ColorOp {
    let mut op = color::OP_IDENTITY;
    if r.i(2) == 0 {
        const V: [f32; 8] = [-1.0, -0.5, 0.0, 0.0, 0.25, 0.5, 1.0, 1.5];
        for v in op.mat.iter_mut() {
            *v = V[r.i(8) as usize];
        }
    } else {
        op.kind = color::OP_TABLE;
        for t in op.table.chunks_mut(256) {
            let (a, b, flip) = (r.i(256), r.i(256), r.i(2) == 0);
            for (i, o) in t.iter_mut().enumerate() {
                let v = (a + b * i as u64 / 255) % 256;
                *o = if flip { 255 - v as u8 } else { v as u8 };
            }
        }
    }
    op
}

/// 色の段が透明を透明のまま返すか（[`color::keeps_clear`] と同じ規則）。
fn op_clear(op: &ColorOp) -> bool {
    if op.kind == color::OP_TABLE { op.table[3 * 256] == 0 } else { op.mat[19] <= 0.0 }
}

fn random_chain(r: &mut Rng) -> Chain {
    let fr = bx(r.s(-8, 2), r.s(-8, 2), r.s(20, 34), r.s(18, 30));
    let n = 1 + r.i(6) as usize;
    let mut prims = Vec::new();
    let mut inputs = Vec::new();
    let mut colors = Vec::new();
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
        match r.i(8) {
            // 2 つの入りを重ねる（M4 の単位 E1b）：feComposite の 7 つの演算と feBlend の 16 の mode
            5 => {
                q.kind = K_MIX;
                q.aux = if r.i(2) == 0 { r.i(7) as u32 } else { MIX_BLEND + r.i(16) as u32 };
                q.color = [0.5, [-0.5, 0.0, 0.75][r.i(3) as usize], 0.25, [-0.25, 0.0, 0.2][r.i(3) as usize]];
                inputs.push(pick(r));
                inputs.push(pick(r));
                q.inputs = [at, 2];
            }
            // feDropShadow の影（端数のずらし）
            6 => {
                q.kind = K_SHADOW;
                q.color = [r.i(256) as f64, r.i(256) as f64, r.i(256) as f64, [0.0, 0.4, 1.0][r.i(3) as usize]];
                q.frac = [r.s(-30, 30) as f64 / 7.0, r.s(-30, 30) as f64 / 7.0];
                inputs.push(pick(r));
                q.inputs = [at, 1];
            }
            // タイル（折り返す矩形は空のこともある。filter の領域で切らないので、はみ出すと geometry と同じく spill が立つ。
            // 部分領域が折り返す矩形に収まる形も混ぜる。ADR-208 (4)(c)(e)）
            7 => {
                q.kind = K_TILE;
                q.tile = if r.i(5) == 0 {
                    PixelBox::EMPTY
                } else {
                    let (x0, y0) = (r.s(-10, 20), r.s(-10, 20));
                    let t = bx(x0, y0, x0 + r.s(1, 14), y0 + r.s(1, 14));
                    if r.i(3) == 0 { meet(t, fr) } else { t }
                };
                q.spill = u8::from(!contains(&fr, &q.tile));
                if r.i(4) == 0 {
                    q.sub = meet(q.sub, q.tile);
                }
                inputs.push(pick(r));
                q.inputs = [at, 1];
            }
            4 => {
                let op = random_op(r);
                q.kind = K_COLOR;
                q.clear = u8::from(op_clear(&op));
                q.aux = colors.len() as u32;
                colors.push(op);
                inputs.push(pick(r));
                q.inputs = [at, 1];
            }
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
                // Chrome の ⌈3σ⌉ の届き（計画の読む範囲を箱の届きより広げる形も。ADR-208 (4)(e)）
                q.r3 = [r.i(14) as u32, r.i(14) as u32];
                inputs.push(pick(r));
                q.inputs = [at, 1];
            }
        }
        prims.push(q);
    }
    Chain { prims, inputs, fr, colors }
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

/// 局所の面（局所 → 描く先 `r`・描く先 → 局所 `inv`・計画の描く先の要る範囲 `n`。M4 の単位 D2b）。
#[derive(Debug, Clone, Copy)]
struct Loc {
    r: Transform,
    inv: Transform,
    n: PixelBox,
}

/// 鎖を要る範囲 `need` で描く（`wide` なら区域の前向きを幾何の決まった箱の全体から始める：中身の外の値は透明なので同じ画素に
/// なるはず）。描く先は `need` の矩形。
fn run(c: &Chain, u: PixelBox, need: PixelBox, wide: bool) -> Vec<u8> {
    run_at(c, u, need, wide, None)
}

/// [`run`] の局所の面も描く形（`loc` があれば鎖は局所の画素で、`need` と描く先は描く座標系）。
fn run_at(c: &Chain, u: PixelBox, need: PixelBox, wide: bool, loc: Option<Loc>) -> Vec<u8> {
    let bp = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let mut prims = c.prims.clone();
    let n = prims.len();
    // 計画：中身の要る範囲・区域・区画（要る範囲は filter の領域の全体。局所の面は計画の要る範囲を局所へ写したもの）
    let mut needs = vec![PixelBox::EMPTY; n];
    let plan_need = loc.map_or(c.fr, |l| local_need(l.n, &l.inv));
    let bound = loc.map_or(c.fr, |l| local_bound(l.n, &l.inv));
    plan_back(&mut prims, &c.inputs, plan_need, bound, needs.as_mut_slice(), &bp).unwrap();
    let src = if wide { GEOM } else { u };
    zones(&mut prims, &c.inputs, src, &needs, &bp).unwrap();
    let mut free: MVec<'_, u32> = MVec::with_capacity(&bp, 2 * n + 2).unwrap();
    let slots = assign_slots(&mut prims, &c.inputs, &mut free, &bp).unwrap();
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let o = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
    let mut f = PlanFilter::EMPTY;
    f.region = c.fr;
    f.out = o;
    f.prims = [0, n as u32];
    f.slots = slots;
    f.ninputs = c.inputs.len() as u32;
    if let Some(l) = loc {
        f.out = local_out(o, &l.r, l.n);
        f.inv = l.inv;
        f.local = 1;
    }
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
    let fin = final_of(&f, n, work.as_slice(), need);
    let mut lv: MVec<'_, Level> = MVec::with_capacity(&b, n).unwrap();
    execute(
        &prims,
        &c.inputs,
        work.as_slice(),
        (&c.colors, &NoRasters),
        Bufs {
            src: &src_px,
            src_b: s,
            slots: &mut slot_px,
            slot_bytes: slot_bytes as usize,
            rows: &mut rows,
            layers: &NoLayers,
            layer_px: &[],
        },
        &mut lv,
        (Target { data: &mut target, stride, b: need }, fin),
        &b,
    )
    .unwrap();
    // 払いは見積もりの式の内
    let spent = b.work();
    let bound = work_of(&prims, &c.inputs, work.as_slice(), &fin)
        + region_work(n as u64, c.inputs.len() as u64)
        + cost::ALLOC_STEP * 2;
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
    let c = Chain::new(vec![q], vec![IN_SOURCE_GRAPHIC], fr);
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
    let c = Chain::new(vec![q], vec![], fr);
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
    let c = Chain::new(vec![q], vec![IN_SOURCE_ALPHA], fr);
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
    let c = Chain::new(vec![q], vec![IN_SOURCE_GRAPHIC], fr);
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
    let c = Chain::new(vec![q], vec![IN_SOURCE_ALPHA], fr);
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

/// 回転・拡大の写し `r`（局所 → 描く先）と逆。
fn rotation(deg: f64, s: f64, e: f64, f: f64) -> (Transform, Transform) {
    let t = deg * crate::math::DEG_TO_RAD;
    let (sn, cs) = (crate::math::sin(t), crate::math::cos(t));
    let r = Transform { a: s * cs, b: s * sn, c: -s * sn, d: s * cs, e, f };
    (r, r.invert().unwrap())
}

/// 局所の面（M4 の単位 D2b）：区域を広げた描画と同じで、描く座標系の範囲の描画は全体の描画の同じ矩形と同じ（双線形の 4 画素は
/// 範囲から求めた局所の要る範囲の内）。払いは見積もりの式の内（[`run_at`]）。
#[test]
fn local_surfaces_match_regions() {
    let mut r = Rng(0x00f1_17e2_d2b1_0001);
    for case in 0..200 {
        let c = random_chain(&mut r);
        let u = bx(r.s(-16, 10), r.s(-16, 10), r.s(11, 46), r.s(11, 44));
        let deg = [0.0, 13.0, 30.0, 45.0, 90.0, 137.5, 200.0, 311.0][r.i(8) as usize];
        let s = [0.5, 0.8, 1.0, 1.3, 2.0][r.i(5) as usize];
        let (rt, inv) = rotation(deg, s, r.s(-20, 20) as f64 + 0.25, r.s(-20, 20) as f64 - 0.5);
        // 4 件に 1 件は直交でない R（斜め・一様でない拡大・頭打ちで縮めた辺の写し。D2b1 の 1 回目のレビュー）
        let (rt, inv) = if case % 4 == 3 {
            let k = [0.4, 1.2, -0.9, 3.5][r.i(4) as usize];
            let sy = [0.5, 1.0, 1.7][r.i(3) as usize];
            let m = Transform { a: rt.a, b: rt.b, c: rt.a * k + rt.c * sy, d: rt.b * k + rt.d * sy, e: rt.e, f: rt.f };
            (m, m.invert().unwrap())
        } else {
            (rt, inv)
        };
        // 計画の描く先の要る範囲（領域を写した外接矩形より少し広い）
        let full = expand(map_box(c.fr, &rt), 2, 2);
        let loc = Loc { r: rt, inv, n: full };
        let a = run_at(&c, u, full, false, Some(loc));
        let w = run_at(&c, u, full, true, Some(loc));
        assert!(a == w, "{case} 件目：区域を広げると画素が変わる");
        for _ in 0..4 {
            let x0 = r.s(full.x0, full.x1 - 1);
            let y0 = r.s(full.y0, full.y1 - 1);
            let need = bx(x0, y0, r.s(x0 + 1, full.x1), r.s(y0 + 1, full.y1));
            let part = run_at(&c, u, need, false, Some(loc));
            for y in need.y0..need.y1 {
                for x in need.x0..need.x1 {
                    let pa = (((y - need.y0) * need.width() as i64 + (x - need.x0)) * 4) as usize;
                    let fa = (((y - full.y0) * full.width() as i64 + (x - full.x0)) * 4) as usize;
                    assert_eq!(&part[pa..pa + 4], &a[fa..fa + 4], "{case} 件目 ({x}, {y}) 範囲 {need:?} {deg}° × {s}");
                }
            }
        }
    }
}

/// 局所の面の値：90° の回転（画素の中心が画素の中心へ写る）は、格子で求めた画素を並べ替えたものと同じ（双線形の重みが 1 と
/// 0）。単位の写しは格子と同じ。
#[test]
fn local_surface_values() {
    let mut r = Rng(0x00f1_17e2_d2b1_0002);
    for case in 0..100 {
        let c = random_chain(&mut r);
        let u = bx(r.s(-16, 10), r.s(-16, 10), r.s(11, 46), r.s(11, 44));
        let grid = run(&c, u, c.fr, false);
        let at = |b: &PixelBox, v: &[u8], x: i64, y: i64| -> [u8; 4] {
            if !holds(b, x, y) {
                return [0; 4];
            }
            let i = (((y - b.y0) * b.width() as i64 + (x - b.x0)) * 4) as usize;
            [v[i], v[i + 1], v[i + 2], v[i + 3]]
        };
        // 単位の写し
        let id = Loc { r: Transform::IDENTITY, inv: Transform::IDENTITY, n: c.fr };
        assert_eq!(run_at(&c, u, c.fr, false, Some(id)), grid, "{case} 件目：単位の写し");
        // 90°：局所 (i, j) → 描く先 (h − 1 − j, i)（h は平行移動）
        let h = 7i64;
        let rt = Transform { a: 0.0, b: 1.0, c: -1.0, d: 0.0, e: h as f64, f: 0.0 };
        let inv = rt.invert().unwrap();
        let full = map_box(c.fr, &rt);
        let rot = run_at(&c, u, full, false, Some(Loc { r: rt, inv, n: full }));
        for y in full.y0..full.y1 {
            for x in full.x0..full.x1 {
                let (i, j) = (y, h - 1 - x);
                assert_eq!(at(&full, &rot, x, y), at(&c.fr, &grid, i, j), "{case} 件目 ({x}, {y})");
            }
        }
    }
}

/// 領域を画素へ写すとき、整数の縁は変形の丸めの残りで 1 画素外へ出ない（写した座標を f32 に丸めてから外へ丸める。D2b1 の
/// 3 回目のレビュー）。
#[test]
fn regions_absorb_transform_residue() {
    // 回転の列の長さ hypot(cos, sin) = 1 − 2⁻⁵³（3°・10°・17° など）
    let s = crate::math::hypot(
        crate::math::cos(3.0 * crate::math::DEG_TO_RAD),
        crate::math::sin(3.0 * crate::math::DEG_TO_RAD),
    );
    assert!(s < 1.0);
    let m = Transform { a: s, b: 0.0, c: 0.0, d: s, e: -11.0, f: -11.0 };
    assert_eq!(to_px([30.0, 30.0, 90.0, 90.0], &m), bx(19, 19, 79, 79));
    // viewBox の 10⁻¹⁵ のずらし（幅 110・viewBox 0 0 100 100：D2a からの違い）
    let e = (110.0 - 100.0 * 1.1) / 2.0;
    assert!(e != 0.0);
    let m = Transform { a: 1.1, b: 0.0, c: 0.0, d: 1.1, e, f: e };
    assert_eq!(to_px([10.0, 10.0, 50.0, 50.0], &m), bx(11, 11, 55, 55));
    // 本当の端数の縁は外へ丸める
    let m = Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.25, f: -0.25 };
    assert_eq!(to_px([10.0, 10.0, 20.0, 20.0], &m), bx(10, 9, 21, 20));
}

/// 2 つの入りの演算の式（Chrome 158 で照らした形。M4 の単位 E1b）：lowp の difference・exclusion は整数の式、ほかは f32・f64 の式。
#[test]
fn mix_formulas() {
    let f = |v: [f32; 4]| v.map(f32::to_bits);
    let div = |x: u32| (x + 127) / 255;
    // lowp の difference：c = S + D − 2·div(min(S·da, D·sa))、α = sa + da − div(sa·da)。exclusion：c = S + D − 2·div(S·D)
    let (s, d) = ([100u32, 20, 0, 120], [30u32, 90, 60, 200]);
    let a = 120 + 200 - div(120 * 200);
    let c = |k: usize| (s[k] + d[k] - 2 * div((s[k] * 200).min(d[k] * 120))).min(a) as u8;
    assert_eq!(mix_px(MIX_BLEND + 10, &[0.0; 4], s, d, false), [c(0), c(1), c(2), a as u8]);
    let c = |k: usize| (s[k] + d[k] - 2 * div(s[k] * d[k])).min(a) as u8;
    assert_eq!(mix_px(MIX_BLEND + 11, &[0.0; 4], s, d, false), [c(0), c(1), c(2), a as u8]);
    // lowp のほかの演算は 8 ビットを f32(q·f32(1/255)) に読んだ f32 の式：over は S + D(1 − sa)
    let o = mix_px(MIX_OVER, &[0.0; 4], s, d, false);
    let fs = s.map(|v| v as f32 * INV255);
    let fd = d.map(|v| v as f32 * INV255);
    let ov = |k: usize| color::to8(fs[k] + fd[k] * (1.0 - fs[3]));
    assert_eq!(o, [ov(0).min(ov(3)), ov(1).min(ov(3)), ov(2).min(ov(3)), ov(3)]);
    // arithmetic：f64 で k1·S·D + k2·S + k3·D + k4 を 0〜1 に切り、色は α で頭打ち
    let k = [0.5, 0.25, 0.25, 0.1];
    let (s, d) = ([0.2f32, 0.4, 0.6, 0.8], [0.5f32, 0.1, 0.0, 0.5]);
    let ar = |a: f32, b: f32| {
        let (a, b) = (f64::from(a), f64::from(b));
        color::to8(crate::math::clamp(k[0] * a * b + k[1] * a + k[2] * b + k[3], 0.0, 1.0) as f32)
    };
    let al = ar(0.8, 0.5);
    assert_eq!(
        mix_px(MIX_ARITHMETIC, &k, f(s), f(d), true),
        [ar(0.2, 0.5).min(al), ar(0.4, 0.1).min(al), ar(0.6, 0.0).min(al), al]
    );
    // arithmetic の k4 > 0 は透明どうしも塗る（色は α で頭打ち）
    assert_eq!(mix_px(MIX_ARITHMETIC, &[0.0, 0.0, 0.0, 0.5], f([0.0; 4]), f([0.0; 4]), true), [128, 128, 128, 128]);
    // lighter は 1 で頭打ち
    let g = color::to8(0.2f32 + 0.1f32);
    assert_eq!(
        mix_px(MIX_LIGHTER, &[0.0; 4], f([0.7, 0.2, 0.0, 0.9]), f([0.6, 0.1, 0.0, 0.8]), true),
        [255, g, 0, 255]
    );
    // feBlend：上が透明なら下のまま、下が透明なら上のまま、normal は source-over
    let under = [0.1f32, 0.2, 0.3, 0.4];
    assert_eq!(mix_px(MIX_BLEND + 1, &[0.0; 4], f([0.0; 4]), f(under), true), [26, 51, 77, 102]);
    assert_eq!(mix_px(MIX_BLEND + 1, &[0.0; 4], f(under), f([0.0; 4]), true), [26, 51, 77, 102]);
    // 演算の選ぶ道：arithmetic と color-dodge・color-burn・soft-light・hue〜luminosity は highp
    let hp: Vec<u32> = (0..7).chain(MIX_BLEND..MIX_BLEND + 16).filter(|&op| mix_highp(op)).collect();
    assert_eq!(hp, vec![5, 22, 23, 25, 28, 29, 30, 31]);
}

/// 影の α：整数のずらしは入りの α のまま、端数は f32 の重みの双線形を f64 で足す。lowp は偶数へ丸めた 8 ビット、highp は
/// 丸めない（M4 の単位 E1b）。
#[test]
fn shadow_alpha_samples() {
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let u = bx(0, 0, 8, 8);
    let mut px = vec![0u8; 8 * 8 * 4];
    for (i, p) in px.chunks_mut(4).enumerate() {
        p[3] = (i * 4) as u8;
    }
    let mut prims = vec![PRIM_ZERO];
    prims[0].kind = K_SHIFT;
    let inputs = [IN_SOURCE_GRAPHIC];
    let env = Env { prims: &prims, inputs: &inputs, work: &[], src: (&px, u), colors: &[] };
    let mut slots = [0u8; 0];
    let (view, _) = split_slots(&mut slots, NO_SLOT, 0);
    let mut lv: MVec<'_, Level> = MVec::with_capacity(&b, 1).unwrap();
    let rd = Reader::new(&env, (V_SOURCE, 0, NO_SLOT, [0; 2], GEOM, 0), 0, &view, &mut lv).unwrap();
    let at = |x: usize, y: usize| px[(y * 8 + x) * 4 + 3];
    let q = |v: u8| f32::from(v) * INV255;
    for hp in [false, true] {
        assert_eq!(shadow_alpha(&rd, [2.0, 1.0], 4, 3, hp), q(at(2, 2)));
        assert_eq!(shadow_alpha(&rd, [-1.0, 0.0], 0, 0, hp), q(at(1, 0)));
        // 外は透明
        assert_eq!(shadow_alpha(&rd, [20.0, 0.0], 3, 2, hp), 0.0);
    }
    // 端数 0.5・0.125：lowp は 8 ビットの和を偶数へ丸め、highp は丸めない
    let v = (f64::from(at(2, 2)) + f64::from(at(3, 2))) / 2.0;
    assert_eq!(shadow_alpha(&rd, [0.5, 0.0], 3, 2, false), q(v.round_ties_even() as u8));
    let w = (f64::from(q(at(2, 2))) + f64::from(q(at(3, 2)))) * 0.5;
    assert_eq!(shadow_alpha(&rd, [0.5, 0.0], 3, 2, true), w as f32);
    let v = f64::from(at(2, 2)) * 0.125 + f64::from(at(3, 2)) * 0.875;
    assert!(v.fract() == 0.5);
    assert_eq!(shadow_alpha(&rd, [0.125, 0.0], 3, 2, false), q(v.round_ties_even() as u8));
    let w = f64::from(q(at(2, 2))) * 0.125 + f64::from(q(at(3, 2))) * 0.875;
    assert!(shadow_alpha(&rd, [0.125, 0.0], 3, 2, true) == w as f32 && w * 255.0 != v.round_ties_even());
}

/// 決まった色・タイル・透明を塗る連鎖が元の影（M4 の単位 E1b の 3 回目のレビュー。ADR-208 (2)(g)）：元の画素ごとの影を、端数を
/// 16 段に切り捨てた重み（和 256）で整数で足して 256 で割って切り捨てる。整数のずらしは元の画素の影のまま。
#[test]
fn shadow_flat_samples() {
    // 端数の 16 段：切り捨て、ちょうど 1/16、f32 で 1 に丸まる端数は 16
    assert_eq!([0.0, 0.0625, 0.3, 0.7, 0.999_999].map(sixteenths), [0, 1, 4, 11, 15]);
    assert_eq!(sixteenths(1.0 - 1e-12), 16);
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    let u = bx(0, 0, 8, 8);
    let mut px = vec![0u8; 8 * 8 * 4];
    for (i, p) in px.chunks_mut(4).enumerate() {
        p[3] = (i * 4) as u8;
    }
    let mut prims = vec![PRIM_ZERO];
    prims[0].kind = K_SHIFT;
    let inputs = [IN_SOURCE_GRAPHIC];
    let env = Env { prims: &prims, inputs: &inputs, work: &[], src: (&px, u), colors: &[] };
    let mut slots = [0u8; 0];
    let (view, _) = split_slots(&mut slots, NO_SLOT, 0);
    let mut lv: MVec<'_, Level> = MVec::with_capacity(&b, 1).unwrap();
    let rd = Reader::new(&env, (V_SOURCE, 0, NO_SLOT, [0; 2], GEOM, 0), 0, &view, &mut lv).unwrap();
    let paint = [0.2f32, 0.4, 0.6, 0.8];
    let at = |x: usize, y: usize| px[(y * 8 + x) * 4 + 3];
    let shade = |x: usize, y: usize| paint.map(|f| u32::from(color::to8(f32::from(at(x, y)) * INV255 * f)));
    // 整数のずらしは元の画素の影のまま（重み 256 の 1 画素）
    assert_eq!(shadow_flat(&rd, [2.0, 1.0], 4, 3, false, paint), shade(2, 2).map(|v| v as u8));
    // dx 0.3：標本 2.7 は画素 2 に 16 − 11 = 5、画素 3 に 11（縦は 16）。和を 256 で割って切り捨てる
    let (s2, s3) = (shade(2, 2), shade(3, 2));
    let want: [u8; 4] = std::array::from_fn(|k| ((80 * s2[k] + 176 * s3[k]) >> 8) as u8);
    assert_eq!(shadow_flat(&rd, [0.3, 0.0], 3, 2, false, paint), want);
    // 縦横の端数（dx −0.45・dy 0.6）：重み (16 − 7)(16 − 6)・7(16 − 6)・(16 − 7)·6・7·6
    let w = [(90u32, 3usize, 1usize), (70, 4, 1), (54, 3, 2), (42, 4, 2)];
    let want: [u8; 4] =
        std::array::from_fn(|k| (w.iter().map(|&(w, x, y)| w * shade(x, y)[k]).sum::<u32>() >> 8) as u8);
    assert_eq!(shadow_flat(&rd, [-0.45, 0.6], 3, 2, false, paint), want);
    // 外は透明
    assert_eq!(shadow_flat(&rd, [20.0, 0.0], 3, 2, true, paint), [0; 4]);
}

/// data: の画像の feImage の写し方の決め（ADR-209 (3)(c)。境は Chrome 158 の絵から）：プリミティブの座標系の画素への写しが整数の
/// 移動に近ければ最近傍（利用者の倍率に依らない）、そうでなく利用者の倍率が両方の軸とも 1 を超えれば三次、ほかは 3 線形。
#[test]
fn raster_sample_rules() {
    // 16 × 16 の画像を、左上 (x0, y0)・描く先の倍率 (sx, sy)・利用者の倍率 (kx, ky) で置く
    let at = |x0: f64, y0: f64, sx: f64, sy: f64, kx: f64, ky: f64| {
        raster_sample([x0, y0, x0 + 16.0 * sx, y0 + 16.0 * sy], 16.0, 16.0, kx, ky)
    };
    // 等倍・整数の置き場は、利用者の倍率に依らず最近傍（viewBox や群の縮小で描く先が等倍になる 2 倍・3 倍も）
    for k in [0.5, 1.0, 2.0, 3.0] {
        assert_eq!(at(10.0, 6.0, 1.0, 1.0, k, k), SAMPLE_NEAR, "{k}");
    }
    // 倍率の窓の境（1.0009999 と 0.9990000 は最近傍、1.0010001 と 0.9989999 は窓の外）
    assert_eq!(at(10.0, 6.0, 1.000_999_9, 1.000_999_9, 2.0, 2.0), SAMPLE_NEAR);
    assert_eq!(at(10.0, 6.0, 0.999, 0.999, 2.0, 2.0), SAMPLE_NEAR);
    assert_eq!(at(10.0, 6.0, 1.001_000_1, 1.0, 2.0, 2.0), SAMPLE_CUBIC);
    assert_eq!(at(10.0, 6.0, 1.0, 0.998_999_9, 2.0, 2.0), SAMPLE_CUBIC);
    // 置き場の窓の境（整数から 0.0009 は最近傍、0.0011 は窓の外。片方の軸だけでも外）
    assert_eq!(at(10.0009, 5.9991, 1.0, 1.0, 2.0, 2.0), SAMPLE_NEAR);
    assert_eq!(at(10.0011, 6.0, 1.0, 1.0, 2.0, 2.0), SAMPLE_CUBIC);
    assert_eq!(at(10.0, 5.9989, 1.0, 1.0, 2.0, 2.0), SAMPLE_CUBIC);
    assert_eq!(at(10.5, 6.0, 1.0, 1.0, 1.0, 1.0), SAMPLE_LINEAR);
    // 裏返しは窓に入らない
    assert_eq!(raster_sample([26.0, 6.0, 10.0, 22.0], 16.0, 16.0, 2.0, 2.0), SAMPLE_CUBIC);
    // 窓の外：利用者の倍率が両方の軸とも 1 を超えれば三次（1.0005 倍でも。f32 で 1 に丸まる倍率は超えない）
    assert_eq!(at(10.5, 6.25, 1.0005, 1.0005, 1.0005, 1.0005), SAMPLE_CUBIC);
    assert_eq!(at(10.0, 6.0, 2.001, 2.001, 1.0005, 1.0005), SAMPLE_CUBIC);
    assert_eq!(at(10.0, 6.0, 2.0, 2.0, 1.0 + 1e-9, 1.0 + 1e-9), SAMPLE_LINEAR);
    assert_eq!(at(10.0, 6.0, 2.0, 2.0, 1.0, 1.0), SAMPLE_LINEAR);
    assert_eq!(at(10.0, 6.0, 1.5, 1.0, 1.5, 1.0), SAMPLE_LINEAR);
    assert_eq!(at(10.0, 6.0, 1.5, 0.8, 1.5, 0.8), SAMPLE_LINEAR);
    assert_eq!(at(10.0, 6.0, 0.5, 0.5, 0.5, 0.5), SAMPLE_LINEAR);
}

/// 最近傍で写す矩形の辺は、整数から 1/32 の内なら整数へ寄せる（Chrome 158：0.031 は寄せ、0.032 は覆いどおり）。
#[test]
fn near_edges_snap_within_a_32nd() {
    for (v, want) in [
        (26.0, 26.0),
        (26.031, 26.0),
        (25.969, 26.0),
        (26.031_25, 26.0),
        (26.032, 26.032),
        (25.968, 25.968),
        (10.5, 10.5),
        (-0.01, 0.0),
        (-3.02, -3.0),
    ] {
        assert_eq!(near_edge(v), want, "{v}");
    }
}
