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

/// 乱れた filter の鎖（feFlood・feOffset・feMerge・ぼかし・色の段・ほかの種類（feImage と feConvolveMatrix を除く）。入力は中身・
/// α・前のプリミティブ）。
struct Chain {
    prims: Vec<PlanPrim>,
    inputs: Vec<u32>,
    fr: PixelBox,
    /// 色の段の表（[`PlanPrim::aux`] の番号）
    colors: Vec<ColorOp>,
    /// プリミティブの f32 の表（[`PlanPrim::aux`] の位置から [`table_len`] 個）
    tables: Vec<f32>,
}

impl Chain {
    fn new(prims: Vec<PlanPrim>, inputs: Vec<u32>, fr: PixelBox) -> Chain {
        Chain { prims, inputs, fr, colors: Vec::new(), tables: Vec::new() }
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

/// 乱れた f32 の表（プリミティブ `q` の [`table_len`] 個）を足し、[`PlanPrim::aux`] を返す（5 つに 1 つは作れなかったもの）。
fn random_table(r: &mut Rng, q: &PlanPrim, tables: &mut Vec<f32>) -> u32 {
    if r.i(5) == 0 {
        return TABLE_VOID;
    }
    let at = tables.len() as u32;
    for _ in 0..table_len(q) {
        tables.push(r.s(-40, 40) as f32 / 8.0);
    }
    at
}

fn random_chain(r: &mut Rng) -> Chain {
    let fr = bx(r.s(-8, 2), r.s(-8, 2), r.s(20, 34), r.s(18, 30));
    let n = 1 + r.i(6) as usize;
    let mut prims = Vec::new();
    let mut inputs = Vec::new();
    let mut colors = Vec::new();
    let mut tables: Vec<f32> = Vec::new();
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
        match r.i(12) {
            // E2c：feDisplacementMap（ずらしの大きさは負も。[`disp::shape`] と同じ届き）
            9 => {
                q.kind = K_DISP;
                q.frac = [r.s(-30, 30) as f64 / 2.0, r.s(-30, 30) as f64 / 2.0];
                q.d = q.frac.map(|v| ((v.abs() / 2.0).ceil() + 1.0) as u32);
                inputs.push(pick(r));
                inputs.push(pick(r));
                q.inputs = [at, 2];
            }

            // E2d：照明（光源の種類・拡散と鏡面。5 つに 1 つは表を作れなかったもの：透明）
            10 => {
                q.kind = K_LIGHT;
                q.edge = 1 + r.i(3) as u8;
                q.keep = r.i(2) as u8;
                q.aux = random_table(r, &q, &mut tables);
                // 縮める側を決めた法線の枠（[`light::frames`] が置く）
                if r.i(3) == 0 {
                    q.tile = bx(r.s(-12, 12), r.s(-12, 12), r.s(13, 40), r.s(13, 40));
                }
                inputs.push(pick(r));
                q.inputs = [at, 1];
            }

            // E2e：feTurbulence（入りはない。オクターブ 0 は表のない灰、ほかは 5 つに 1 つが表を作れなかったもの：透明）
            11 => {
                q.kind = K_TURB;
                q.d = [r.i(4) as u32, 0];
                q.keep = r.i(2) as u8;
                q.aux = random_table(r, &q, &mut tables);
                q.inputs = [at, 0];
            }

            // feMorphology（M4 の単位 E2a）：片方の軸だけの半径も、区域より大きい半径も
            8 => {
                q.kind = K_MORPH;
                q.aux = r.i(2) as u32;
                q.d = match r.i(4) {
                    0 => [1 + r.i(5) as u32, 0],
                    1 => [0, 1 + r.i(5) as u32],
                    2 => [1 + r.i(40) as u32, 1 + r.i(3) as u32],
                    _ => [1 + r.i(4) as u32, 1 + r.i(4) as u32],
                };
                inputs.push(pick(r));
                q.inputs = [at, 1];
            }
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
    Chain { prims, inputs, fr, colors, tables }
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

/// 格子の要る範囲。
fn flat(need: PixelBox) -> OutEdge {
    OutEdge { need, local: None, read: GEOM }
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
    let edge = loc.map_or(flat(c.fr), |l| OutEdge { need: l.n, local: Some([l.r, l.inv]), read: GEOM });
    plan_back(&mut prims, &c.inputs, plan_need, bound, needs.as_mut_slice(), &bp).unwrap();
    if wide {
        // feDisplacementMap の地図が届くか・層の原点・地図の読み方・途中で 8 ビットに置く色の段（[`disp`]）は値の一部で、中身の箱で
        // 決まる：区域だけを広げる
        let mut base = prims.clone();
        zones(&mut base, &c.inputs, (u, edge), &needs, &bp).unwrap();
        for (p, q) in prims.iter_mut().zip(&base).filter(|(p, q)| (p.kind, q.kind) == (K_DISP, K_SHIFT)) {
            (p.kind, p.inputs, p.shift, p.frac) = (q.kind, q.inputs, q.shift, q.frac);
            (p.edge, p.keep, p.aux) = (q.edge, q.keep, q.aux);
        }
        zones(&mut prims, &c.inputs, (GEOM, edge), &needs, &bp).unwrap();
        for (p, q) in prims.iter_mut().zip(&base) {
            p.place = if p.kind == K_DISP { q.place } else { p.place };
            p.flat = if matches!(p.kind, K_DISP | K_COLOR) { q.flat } else { p.flat };
        }
    } else {
        zones(&mut prims, &c.inputs, (u, edge), &needs, &bp).unwrap();
    }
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
    let before = b.work();
    execute(
        &prims,
        &c.inputs,
        work.as_slice(),
        (&c.colors, &c.tables, &NoRasters),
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
    // 照明のある鎖は余裕なしで比べる（決まった色の α を 1 度だけ読む手間のような小さな項の漏れも拾う）
    if prims.iter().any(|p| p.kind == K_LIGHT) {
        let (paid, bound) = (spent - before, work_of(&prims, &c.inputs, work.as_slice(), &fin));
        assert!(paid <= bound, "画素の払い {paid} > 式 {bound}");
        // 払いの下側：照らす画素の数に、画素ごとの手間（鏡面とスポットは冪を 1 つずつ）を掛けたもの
        let least: u64 = prims
            .iter()
            .zip(work.as_slice())
            .filter(|(p, _)| p.kind == K_LIGHT)
            .map(|(p, w)| {
                let pows = u64::from(p.keep != 0) + u64::from(p.edge == crate::tree::filter::LIGHT_SPOT);
                w.zone.area() * (cost::LIGHT_PIXEL + cost::POW * pows + cost::FILTER_PUT)
            })
            .sum();
        assert!(paid >= least, "画素の払い {paid} < 照らす画素の手間 {least}");
    }
    target
}

/// 決まった色だけを照らす鎖（feFlood → 照明、feFlood → sRGB の feTile → 照明）：どちらも α を 1 つの値で読む道を通り、払いは式の内
/// （[`run_at`] が余裕なしで比べる）で、範囲の描画は全体の切り出しと同じ。
#[test]
fn flat_lights_pay_within_the_work() {
    let fr = bx(0, 0, 24, 20);
    for (linear, tiled, edge) in (0..12).map(|i| (i as u8 % 2, i % 4 > 1, 1 + (i / 4) as u8)) {
        let mut flood = PRIM_ZERO;
        flood.kind = K_FLOOD;
        flood.sub = fr;
        flood.linear = linear;
        flood.color = [10.0, 20.0, 30.0, 0.4];
        let mut tile = PRIM_ZERO;
        tile.kind = K_TILE;
        tile.sub = fr;
        tile.tile = fr;
        tile.inputs = [0, 1];
        let mut q = PRIM_ZERO;
        q.kind = K_LIGHT;
        q.edge = edge;
        q.linear = linear;
        q.sub = bx(3, 2, 20, 17);
        q.inputs = [u32::from(tiled), 1];
        let mut c = Chain::new(vec![flood], vec![0, 1], fr);
        if tiled {
            c.prims.push(tile);
        }
        c.tables = (0..table_len(&q)).map(|i| 0.5 + i as f32 / 8.0).collect();
        c.prims.push(q);
        let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
        let (mut prims, mut needs) = (c.prims.clone(), vec![PixelBox::EMPTY; c.prims.len()]);
        plan_back(&mut prims, &c.inputs, fr, fr, needs.as_mut_slice(), &b).unwrap();
        zones(&mut prims, &c.inputs, (fr, flat(fr)), &needs, &b).unwrap();
        assert!(prims.last().unwrap().flat != 0, "α を 1 つの値で読まない（{linear}・{tiled}・{edge}）");
        let all = run(&c, fr, fr, false);
        let part = bx(5, 4, 9, 11);
        let cut = run(&c, fr, part, false);
        for y in part.y0..part.y1 {
            let (at, from) = ((((y - part.y0) * 4) * 4) as usize, ((y * 24 + part.x0) * 4) as usize);
            assert_eq!(cut[at..at + 16], all[from..from + 16], "{y} 行目（{linear}・{tiled}・{edge}）");
        }
    }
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

/// 鎖 `c` の区画の数・区画と行の置き場の大きさ・描く手間（描く先が格子のときと局所の面のとき）。`est` なら見積もりの数え方で。
fn counted(c: &Chain, u: PixelBox, est: bool) -> ([u64; 5], Vec<PlanPrim>) {
    let b = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let mut prims = c.prims.clone();
    let n = prims.len();
    let mut needs = vec![PixelBox::EMPTY; n];
    plan_back(&mut prims, &c.inputs, c.fr, c.fr, needs.as_mut_slice(), &b).unwrap();
    let zones = if est { zones_est } else { zones };
    zones(&mut prims, &c.inputs, (u, flat(c.fr)), &needs, &b).unwrap();
    let mut free: MVec<'_, u32> = MVec::with_capacity(&b, 2 * n + 2).unwrap();
    let slots = assign_slots(&mut prims, &c.inputs, &mut free, &b).unwrap();
    let (bytes, rows) = layout(&prims, prims.as_slice());
    let out = prims.last().map_or(PixelBox::EMPTY, |p| p.zone);
    let work = [None, Some(Transform::IDENTITY)].map(|inv| {
        work_of(&prims, &c.inputs, prims.as_slice(), &Final { out, inv, copy: super::COPY_SIXTEENTHS, tight: GEOM })
    });
    ([u64::from(slots), bytes, rows, work[0], work[1]], prims)
}

/// 見積もりの数え方（広い中身の箱。地図の届かない feDisplacementMap も残す）は、狭い箱の計画の区画・置き場・手間を下回らない：
/// feDisplacementMap が計画で feOffset に替わり、読み手が `in` の連鎖をじかに読むことになっても（M4 の単位 E2c。ADR-214）。
#[test]
fn estimated_zones_bound_every_plan() {
    let mut r = Rng(0x00e2_c0e5_7100_0003);
    let (mut stills, mut chained) = (0, 0);
    for case in 0..5000 {
        let mut c = random_chain(&mut r);
        // feDisplacementMap と色の段を足す：間に長い連鎖を挟む形も（深さの上限をまたぐ）
        for _ in 0..r.i(4) {
            let k = c.prims.len() as u32;
            let pick = |r: &mut Rng| if r.i(4) == 0 { IN_SOURCE_GRAPHIC } else { r.i(u64::from(k)) as u32 };
            let mut flood = PRIM_ZERO;
            (flood.kind, flood.color, flood.sub) = (K_FLOOD, [0.2, 0.7, 0.4, 1.0], bx(-30, -30, -24, 60));
            flood.linear = r.i(2) as u8;
            c.prims.push(flood);
            let mut p = PRIM_ZERO;
            // 狭い部分領域も（自分の手間が小さく、あとのタイルの読む手間が効く）
            let (x0, y0) = (r.s(-10, 20), r.s(-10, 20));
            let sub = if r.i(2) == 0 { c.fr } else { meet(bx(x0, y0, x0 + 4, y0 + 4), c.fr) };
            (p.kind, p.sub, p.linear) = (K_DISP, sub, r.i(2) as u8);
            let e = r.s(-40, 40) as f64;
            (p.frac, p.d) = ([e; 2], [(e.abs() / 2.0) as u32 + 1; 2]);
            p.inputs = [c.inputs.len() as u32, 2];
            let map = if r.i(4) == 0 { pick(&mut r) } else { k };
            let from = match r.i(5) {
                0 => IN_SOURCE_ALPHA,
                _ if k == 0 => IN_SOURCE_GRAPHIC,
                _ => pick(&mut r),
            };
            c.inputs.extend([from, map]);
            c.prims.push(p);
            let long = [0, 0, r.i(4), 20 + r.i(30)][r.i(4) as usize];
            for _ in 0..long {
                let mut q = PRIM_ZERO;
                (q.kind, q.clear, q.sub, q.linear) = (K_COLOR, u8::from(r.i(5) != 0), c.fr, r.i(2) as u8);
                (q.aux, q.inputs) = (0, [c.inputs.len() as u32, 1]);
                c.inputs.push(c.prims.len() as u32 - 1);
                c.prims.push(q);
            }
            // 折り返すタイルの連なり（空間を変えながら）で終わるか、feMerge で終わる
            if r.i(2) == 0 {
                for _ in 0..1 + r.i(3) {
                    let mut q = PRIM_ZERO;
                    let (x0, y0) = (r.s(-10, 20), r.s(-10, 20));
                    (q.kind, q.sub, q.linear) = (K_TILE, c.fr, r.i(2) as u8);
                    q.tile = bx(x0, y0, x0 + r.s(1, 14), y0 + r.s(1, 14));
                    q.spill = u8::from(!contains(&c.fr, &q.tile));
                    q.inputs = [c.inputs.len() as u32, 1];
                    c.inputs.push(c.prims.len() as u32 - 1);
                    c.prims.push(q);
                }
                continue;
            }
            let mut m = PRIM_ZERO;
            (m.kind, m.sub, m.linear) = (K_MERGE, c.fr, r.i(2) as u8);
            m.inputs = [c.inputs.len() as u32, 3];
            let last = c.prims.len() as u32 - 1;
            c.inputs.extend([last, k + 1, last]);
            c.prims.push(m);
        }
        let wide = bx(r.s(-16, 10), r.s(-16, 10), r.s(11, 46), r.s(11, 44));
        let (est, seen) = counted(&c, wide, true);
        assert_eq!(
            seen.iter().filter(|p| p.kind == K_DISP).count(),
            c.prims.iter().filter(|p| p.kind == K_DISP).count(),
            "{case}：見積もりでは feOffset に替えない"
        );
        chained += u32::from(seen.iter().any(|p| p.kind == K_DISP && p.vbase == V_CHAIN));
        for _ in 0..4 {
            let (x0, y0) = (r.s(wide.x0, wide.x1), r.s(wide.y0, wide.y1));
            let u = bx(x0, y0, r.s(x0, wide.x1), r.s(y0, wide.y1));
            let (plan, got) = counted(&c, u, false);
            stills += u32::from(got.iter().zip(&c.prims).any(|(a, b)| a.kind != b.kind));
            assert!(
                plan.iter().zip(&est).all(|(p, e)| p <= e),
                "{case}：計画 {plan:?} > 見積もり {est:?}（中身 {u:?} ⊆ {wide:?}）\n{:?}\n{:?}",
                got.iter().map(|p| (p.kind, p.linear, p.vbase, p.vdepth, p.slot, p.zone)).collect::<Vec<_>>(),
                seen.iter().map(|p| (p.kind, p.linear, p.vbase, p.vdepth, p.slot, p.zone)).collect::<Vec<_>>(),
            );
        }
    }
    assert!(stills > 500 && chained > 250, "{stills} {chained}");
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

/// 1 本の feMorphology は、窓 2r + 1 の成分ごとの素朴な最小・最大と同じ（窓の幅の塊の境・出る数より大きい半径・1 画素の行）。
#[test]
fn morph_line_matches_the_window() {
    let mut r = Rng(0x0e2a_3041_0000_0001);
    let b = Budget::new(Stage::Render, u64::MAX, u64::MAX, &Never);
    for case in 0..600 {
        let rad = match r.i(4) {
            0 => 1,
            1 => 1 + r.i(4) as u32,
            2 => 1 + r.i(40) as u32,
            _ => MORPH_CAP - r.i(3) as u32,
        };
        let len = 1 + r.i(if case % 3 == 0 { 3 } else { 70 }) as usize;
        let from = r.s(-20, 20);
        let dilate = r.i(2) == 1;
        // 入る画素：決まった長さの外は透明。平らな所と乱れた所を混ぜる
        let flat = r.i(3) == 0;
        let src: Vec<[u8; 4]> = (0..140)
            .map(|k| {
                let a = if flat && k % 9 < 7 { 200 } else { r.i(256) as u8 };
                [r.i(u64::from(a) + 1) as u8, r.i(u64::from(a) + 1) as u8, r.i(u64::from(a) + 1) as u8, a]
            })
            .collect();
        let base = from - 30;
        let read = |x: i64| usize::try_from(x - base).ok().and_then(|k| src.get(k)).copied().unwrap_or([0; 4]);
        let n_in = len + 2 * rad as usize;
        let mut rows = vec![0u64; n_in * 8];
        let mut got = vec![[1u8; 4]; len];
        let mut o = |x: i64, v: [u8; 4]| got[(x - from) as usize] = v;
        let before = b.work();
        morph_line(&read, from, from + len as i64, (rad, dilate), 4, &mut rows, &mut o, &b).unwrap();
        // 払いは式と同じ
        assert_eq!(b.work() - before, morph_line_work(n_in as u64, len as u64, 4), "{case}");
        for (j, g) in got.iter().enumerate() {
            let x = from + j as i64;
            let mut want = if dilate { [0u8; 4] } else { [255u8; 4] };
            for q in -i64::from(rad)..=i64::from(rad) {
                let v = read(x + q);
                for (o, c) in want.iter_mut().zip(v) {
                    *o = if dilate { (*o).max(c) } else { (*o).min(c) };
                }
            }
            assert_eq!(*g, want, "{case} 件目 半径 {rad} 長さ {len} x {x}");
        }
        // 行の置き場が足りなければ誤り（黙って違う絵にしない）
        let mut short = vec![0u64; n_in * 8 - 2];
        let mut none = |_: i64, _: [u8; 4]| {};
        assert!(morph_line(&read, from, from + len as i64, (rad, dilate), 4, &mut short, &mut none, &b).is_err());
    }
}

/// feMorphology の値：窓 (2rx + 1) × (2ry + 1) の成分ごとの最小（erode）・最大（dilate）。中身は filter の領域で切らずに読み、
/// 中身の外は透明として窓に入る（窓を切らない）。結果は部分領域で切る。前のプリミティブの値は、その部分領域の外が透明。
#[test]
fn morph_values() {
    let fr = bx(0, 0, 20, 18);
    // 中身は領域の左と上へはみ出す
    let u = bx(-5, -3, 14, 12);
    let window = |x: i64, y: i64, (rx, ry): (i64, i64), dilate: bool, at: &dyn Fn(i64, i64) -> [u8; 4]| {
        let mut want = if dilate { [0u8; 4] } else { [255u8; 4] };
        for dy in -ry..=ry {
            for dx in -rx..=rx {
                for (o, c) in want.iter_mut().zip(at(x + dx, y + dy)) {
                    *o = if dilate { (*o).max(c) } else { (*o).min(c) };
                }
            }
        }
        want
    };
    for (rx, ry) in [(1u32, 1u32), (2, 0), (0, 3), (3, 1), (1, 30), (30, 2)] {
        for dilate in [false, true] {
            let mut q = PRIM_ZERO;
            q.kind = K_MORPH;
            q.d = [rx, ry];
            q.aux = u32::from(dilate);
            q.sub = bx(1, 0, 19, 17);
            q.inputs = [0, 1];
            let c = Chain::new(vec![q], vec![IN_SOURCE_GRAPHIC], fr);
            let out = run(&c, u, fr, false);
            let r = (i64::from(rx), i64::from(ry));
            let mut painted = 0;
            for y in 0..18i64 {
                for x in 0..20i64 {
                    let at = ((y * 20 + x) * 4) as usize;
                    let want =
                        if holds(&q.sub, x, y) { window(x, y, r, dilate, &|x, y| source_px(&u, x, y)) } else { [0; 4] };
                    assert_eq!(&out[at..at + 4], &want, "半径 {rx} {ry} dilate {dilate} ({x}, {y})");
                    painted += usize::from(want[3] != 0);
                }
            }
            assert!(painted > 0 || !dilate || rx.max(ry) == 0, "半径 {rx} {ry}：何も塗らない");
            // 前のプリミティブ（部分領域の狭い feOffset）を読む：その部分領域の外は透明
            let mut o = PRIM_ZERO;
            o.kind = K_SHIFT;
            o.sub = bx(3, 2, 12, 11);
            o.inputs = [0, 1];
            let mut q2 = q;
            q2.sub = fr;
            q2.inputs = [1, 1];
            let c = Chain::new(vec![o, q2], vec![IN_SOURCE_GRAPHIC, 0], fr);
            let out = run(&c, u, fr, false);
            let inner = |x: i64, y: i64| if holds(&o.sub, x, y) { source_px(&u, x, y) } else { [0; 4] };
            for y in 0..18i64 {
                for x in 0..20i64 {
                    let at = ((y * 20 + x) * 4) as usize;
                    assert_eq!(&out[at..at + 4], &window(x, y, r, dilate, &inner), "前の値 半径 {rx} {ry} ({x}, {y})");
                }
            }
        }
    }
    // 半径：軸ごとに四捨五入、負・NaN は 0、256 で頭打ち
    let r1 = |v: f64| morph_radius(v, 1.0, 1.0);
    assert_eq!([r1(0.0), r1(0.49), r1(0.5), r1(1.49), r1(1.5)], [0, 0, 1, 1, 2]);
    assert_eq!([r1(-3.0), r1(f64::NAN), r1(255.4), r1(255.5)], [0, 0, 255, 256]);
    assert_eq!([r1(1e6), r1(1e300), r1(f64::INFINITY)], [MORPH_CAP; 3]);
    // 単位と拡大を掛ける（拡大は大きさだけ）。箱が 0・NaN なら 0、あふれれば頭打ち
    assert_eq!([morph_radius(0.1, 30.0, 1.0), morph_radius(1.0, 1.0, -2.5), morph_radius(1.0, 1.0, 2.4)], [3, 3, 2]);
    assert_eq!([morph_radius(2.0, 0.0, 3.0), morph_radius(2.0, f64::NAN, 3.0), morph_radius(-2.0, -1.0, 1.0)], [0; 3]);
    assert_eq!([morph_radius(2.0, 1e300, 1.0), morph_radius(1e30, 1e30, 1e30)], [MORPH_CAP; 2]);
}

/// feMorphology の半径は Chrome 158 と同じに f32 で読み、単位（objectBoundingBox の箱の幅）・拡大の順に f32 で掛けて丸める
/// （ADR-212 (1)(a)。E2a の 1 回目のレビューの重大 1）。表は Chrome の絵で測った半径（半径の字句・単位・拡大・画素）：積がちょうど
/// x.5 になる書き方で、f64 の積（頭の 15 行）・最も近い f32 の読み（次の 3 行）・掛ける順の違う f32 の積（終わりの 16 行）は外れる。
#[test]
fn morph_radius_follows_chrome_f32() {
    const CHROME: &[(&str, f64, f64, u32)] = &[
        ("1.16", 1.0, 12.5, 15),
        ("2.12", 1.0, 12.5, 26),
        ("2.1", 1.0, 15.0, 31),
        ("2.1", 1.0, 25.0, 52),
        ("1.06", 1.0, 25.0, 26),
        ("0.57", 1.0, 50.0, 29),
        ("1.17", 1.0, 50.0, 59),
        ("1.14", 1.0, 25.0, 29),
        ("0.59", 1.0, 50.0, 30),
        ("2.34", 1.0, 25.0, 58),
        ("2.3", 1.0, 25.0, 58),
        ("2.28", 1.0, 12.5, 29),
        ("1.18", 1.0, 25.0, 30),
        ("4.1", 1.0, 15.0, 62),
        ("0.29", 1.0, 50.0, 15),
        ("0.58", 1.0, 25.0, 15),
        ("15", 1.0, 2.1, 31),
        ("11.25", 1.0, 2.8, 32),
        ("0.36", 1.0, 12.5, 5),
        ("0.7", 1.0, 25.0, 18),
        ("0.26", 1.0, 25.0, 7),
        ("3.24", 1.0, 12.5, 41),
        ("1.64", 1.0, 12.5, 21),
        ("0.3", 1.0, 25.0, 8),
        ("1.8", 1.0, 2.5, 5),
        ("3.08", 1.0, 12.5, 39),
        ("0.71", 1.0, 50.0, 36),
        ("1.54", 1.0, 25.0, 39),
        ("0.89", 1.0, 50.0, 45),
        ("0.38", 1.0, 25.0, 10),
        ("0.116", 30.0, 12.5, 44),
        ("0.165", 60.0, 5.0, 50),
        ("0.145", 60.0, 5.0, 44),
        ("0.26", 35.0, 5.0, 45),
        ("0.195", 60.0, 5.0, 59),
        ("0.225", 56.0, 2.5, 31),
        ("0.165", 24.0, 12.5, 49),
        ("0.26", 70.0, 2.5, 45),
        ("0.26", 90.0, 2.5, 59),
        ("0.375", 30.0, 2.8, 32),
        ("0.225", 60.0, 3.0, 41),
        ("0.14", 30.0, 12.5, 52),
        ("0.225", 24.0, 2.5, 13),
        ("0.13", 70.0, 5.0, 45),
        ("0.13", 90.0, 5.0, 59),
        ("0.195", 24.0, 12.5, 58),
    ];
    let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let (mut f64_differs, mut order_differs) = (0, 0);
    for &(text, u, s, want) in CHROME {
        let span = crate::xml::lex::Span::new(0, text.len());
        let (v, _) = crate::values::svgnum::number_pair_f32(text.as_bytes(), span, &b).unwrap().unwrap();
        assert_eq!(morph_radius(v, u, s), want, "半径 {text} 単位 {u} 拡大 {s}");
        // 表が丸めの向きを見分けていること（f64 の積・掛ける順を替えた f32 の積とは食い違う行がある）
        let exact: f64 = text.parse().unwrap();
        f64_differs += usize::from((exact * u * s + 0.5).floor() as u32 != want);
        order_differs += usize::from(((v as f32) * ((u as f32) * (s as f32)) + 0.5).floor() as u32 != want);
    }
    assert!(f64_differs >= 15 && order_differs >= 8, "{f64_differs} {order_differs}");
    // 積が 0.5 のすぐ下の f32（0.49999997）は 0（f32 で 0.5 を足すと和が 1.0 に丸まる。Chrome で測った：2 回目のレビュー）
    for &(text, s, want) in &[
        ("0.49999997", 1.0, 0),
        ("0.99999994", 0.5, 0),
        ("0.24999998", 2.0, 0),
        ("0.49999994", 1.0, 0),
        ("0.49999998", 1.0, 1),
        ("0.5", 1.0, 1),
        ("0.50000006", 1.0, 1),
        ("1.4999999", 1.0, 1),
        ("1.5", 1.0, 2),
    ] {
        let span = crate::xml::lex::Span::new(0, text.len());
        let (v, _) = crate::values::svgnum::number_pair_f32(text.as_bytes(), span, &b).unwrap().unwrap();
        assert_eq!(morph_radius(v, 1.0, s), want, "半径 {text} 拡大 {s}");
    }
    assert_eq!(morph_radius(f64::from(0.499_999_97_f32), 1.0, 1.0), 0);
    assert_eq!(morph_radius(f64::from(1.499_999_9_f32), 1.0, 1.0), 1);
    assert_eq!(morph_radius(f64::from(8_388_607.5_f32), 1.0, 1.0 / 16_777_216.0), 0);
}

/// 回した・斜めの群の下の feMorphology の半径に掛ける倍率は、Chrome 158 と同じ f32 の式（[`morph_scale`]。ADR-212 (1)(a)。E2a の
/// 2 回目のレビューの重大 1）。表は Chrome の絵の面積から読んだ半径：変形の書式（`{}` に角度）・角度の刻み・頭の角度・軸・半径と、
/// 角度ごとの Chrome の半径（1 字。`?` は面積から読めなかった形と測っていない角度）。変形の属性は sumie の読み手で行列にする
/// （sin・cos は `crate::math`）。読めた 2,686 件の全部に合い、列の長さ（f64 の hypot を f32 に丸めたもの）を掛ける式は 550 件外れる。
#[test]
fn morph_scale_follows_chrome() {
    const CHROME: &[(&str, f64, f64, usize, f64, &str)] = &[
        (
            "rotate({})",
            0.25,
            0.0,
            0,
            1.5,
            "\
      2122112221212112221221221212212212222222112211222222222222221221222212222122212222211211221222222222\
      2122222221121212222222222222212222221222212222122221222122222222222222222222222212222222222222222222\
      2222212221222212222122221222222122222222222222121211222222212222222222122112112222212221222212222122\
      1222222222222221122112222222122122121221221222112121222112212122112221212112221221221212212212222222\
      1122112222222222222212212222122221222122222112112212222222222122222221121212222222222222212222221222\
      2122221222212221222222222222222222222222122222222222222222222222212221222212222122221222222122222222\
      2222221212112222222122222222221221121122222122212222122221221222222222222221122112222222122122121221\
      221222112121222112212\
    ",
        ),
        (
            "rotate({})",
            0.25,
            0.0,
            1,
            1.5,
            "\
      2122112221212112221221221212212212222222112211222222222222221221222212222122212222211211221222222222\
      2122222221121212222222222222212222221222212222122221222122222222222222222222222212222222222222222222\
      2222212221222212222122221222222122222222222222121211222222212222222222122112112222212221222212222122\
      1222222222222221122112222222122122121221221222112121222112212122112221212112221221221212212212222222\
      1122112222222222222212212222122221222122222112112212222222222122222221121212222222222222212222221222\
      2122221222212221222222222222222222222222122222222222222222222222212221222212222122221222222122222222\
      2222221212112222222122222222221221121122222122212222122221221222222222222221122112222222122122121221\
      221222112121222112212\
    ",
        ),
        (
            "rotate({})",
            1.0,
            0.0,
            0,
            0.5,
            "\
      1011110101001110101110111111011111011111111110111111111101111101111110111010111001010111101011110101\
      001110101110111111011111011111111110111111111101111101111110111010111001010111101\
    ",
        ),
        (
            "rotate({})",
            1.0,
            0.0,
            0,
            2.5,
            "\
      3233332323223332323332333333233333233333333332333333333323333323333332333232333223232333323233332323\
      223332323332333333233333233333333332333333333323333323333332333232333223232333323\
    ",
        ),
        (
            "rotate({})",
            1.0,
            0.0,
            0,
            3.5,
            "\
      4344443434334443434443444444344444344444444443444444444434444434444443444343444334343444434344443434\
      334443434443444444344444344444444443444444444434444434444443444343444334343444434\
    ",
        ),
        (
            "rotate({})",
            1.0,
            0.0,
            0,
            6.5,
            "\
      7677776767667776767776777777677777677777777776777777777767777767777776777676777667676777767677776767\
      667776767776777777677777677777777776777777777767777767777776777676777667676777767\
    ",
        ),
        (
            "rotate({}) scale(2.5)",
            1.0,
            0.0,
            0,
            1.0,
            "\
      3333323333333333333333333333333333333323333333333333233333333333333333333333333333333233333\
    ",
        ),
        (
            "scale(2.5) rotate({})",
            1.0,
            0.0,
            0,
            1.0,
            "\
      3333323333333333333333333333333333333323333333333333233333333333333333333333333333333233333\
    ",
        ),
        (
            "rotate({}) scale(1.5)",
            1.0,
            0.0,
            0,
            1.0,
            "\
      ?22221111122122212122122122221122222221222122122122212222222112222122122121222122111112222?\
    ",
        ),
        (
            "rotate({}) scale(2.5 1.5)",
            1.0,
            0.0,
            0,
            1.0,
            "\
      3333323333333333333333333333333333333323333333333333233333333333333333333333333333333233333\
    ",
        ),
        (
            "rotate({}) scale(2.5 1.5)",
            1.0,
            0.0,
            1,
            1.0,
            "\
      ?22221111122122112122122122212212222121222122122122212122221221222122122121122122111112222?\
    ",
        ),
        (
            "skewX({})",
            2.5,
            -45.0,
            0,
            1.5,
            "\
      ?22222222222222222?22222222222222222?\
    ",
        ),
        (
            "skewY({})",
            2.5,
            -45.0,
            1,
            1.5,
            "\
      ?22222222222222222?222222222222222222\
    ",
        ),
    ];
    let b = Budget::new(Stage::Parse, u64::MAX, u64::MAX, &Never);
    let (mut n, mut naive) = (0, 0);
    for &(form, step, first, axis, radius, digits) in CHROME {
        for (k, ch) in digits.chars().enumerate() {
            let Some(want) = ch.to_digit(10) else { continue };
            let text = form.replace("{}", &(first + step * k as f64).to_string());
            let span = crate::xml::lex::Span::new(0, text.len());
            let m = crate::values::transform_attr(text.as_bytes(), span, &b).unwrap().unwrap();
            let ms = morph_scale(&m).unwrap();
            assert_eq!(morph_radius(radius, 1.0, f64::from(ms[axis])), want, "{text} 軸 {axis} 半径 {radius}");
            let len = if axis == 0 { crate::math::hypot(m.a, m.b) } else { crate::math::hypot(m.c, m.d) };
            n += 1;
            naive += usize::from(morph_radius(radius, 1.0, len) != want);
        }
    }
    assert_eq!((n, naive), (2686, 550));
}

/// [`morph_scale`]：軸に平行な変形は成分の大きさそのまま、回転だけの変形は 1 の前後 1 ulp、列の長さが f32 で 0 か有限でない
/// 変形は None（呼び手は面の倍率を使う）。
#[test]
fn morph_scale_edges() {
    let t = |a: f64, b: f64, c: f64, d: f64| Transform { a, b, c, d, e: 3.0, f: -7.0 };
    assert_eq!(morph_scale(&t(2.5, 0.0, 0.0, -0.75)), Some([2.5, 0.75]));
    // f32 に丸めて 0 の斜めの成分は、軸に平行（格子の分けと同じ）
    assert_eq!(morph_scale(&t(3.0, 1e-60, -1e-60, 2.0)), Some([3.0, 2.0]));
    assert_eq!(morph_scale(&t(0.0, 1.0, -1.0, 0.0)), Some([1.0, 1.0]));
    assert_eq!(morph_scale(&t(0.0, 4.0, -0.5, 0.0)), Some([4.0, 0.5]));
    for deg in [1.0, 13.0, 30.0, 45.0, 60.0, 89.0, 137.5, 200.0, 311.0] {
        let (r, _) = rotation(deg, 1.0, 0.0, 0.0);
        let [x, y] = morph_scale(&r).unwrap();
        assert!((x - 1.0).abs() <= f32::EPSILON && (y - 1.0).abs() <= f32::EPSILON, "{deg}: {x} {y}");
    }
    // 列の長さの 2 乗が f32 であふれる・0 に潰れる・行列式が 0
    assert_eq!(morph_scale(&t(1e30, 1e30, -1e30, 1e30)), None);
    assert_eq!(morph_scale(&t(1e-30, 1e-30, -1e-30, 1e-30)), None);
    assert_eq!(morph_scale(&t(1.0, 1.0, 1.0, 1.0)), None);
    assert_eq!(morph_scale(&t(1.0, 1.0, 0.0, 0.0)), None);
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

/// 部分領域と filter の領域の重なり（ADR-245 (3)）：左右・上下のどの側でも、2⁻²⁰ までの重なりは重ならない。
#[test]
fn boxes_overlap_beyond_the_least_width_on_every_side() {
    let least = 1.0f32 / 1_048_576.0;
    for (d, want) in [(0.0, false), (least, false), (least * 1.25, true), (0.5, true), (-0.25, false)] {
        // 1〜2 の箱に、右・左・下・上から `d` だけ重なる箱
        for b in
            [[2.0 - d, 1.0, 1.0, 1.0], [0.5, 1.0, 0.5 + d, 1.0], [1.0, 2.0 - d, 1.0, 1.0], [1.0, 0.5, 1.0, 0.5 + d]]
        {
            assert_eq!(overlaps([1.0; 4], b), want, "{d} {b:?}");
        }
    }
}

/// 局所の面の最後の写しを最近傍にする窓（ADR-246 (8)）：倍率と 1 の差・傾き・点の写り先と整数の差の、6 つのどれも f32 で .001 以下。
/// どれか 1 つが超えれば窓の外。
#[test]
fn nearest_copies_need_every_term_in_the_window() {
    let at = crate::geom::Point { x: 0.0, y: 0.0 };
    let by = |k: usize, v: f64| {
        let mut m = [1.0, 0.0, 0.0, 1.0, 7.0, -3.0];
        m[k] += v;
        copies_nearest(&Transform { a: m[0], b: m[1], c: m[2], d: m[3], e: m[4], f: m[5] }, at)
    };
    for k in 0..6 {
        for sign in [1.0, -1.0] {
            // f32 に丸めて .001 になる値（.00100000001）は中
            assert!(by(k, 0.000_999 * sign) && by(k, 0.001_000_000_01 * sign), "{k} {sign}");
            assert!(!by(k, 0.001_000_1 * sign) && !by(k, 0.5 * sign), "{k} {sign}");
        }
    }
    // 点は写した先で見る：傾き .0009 の下では、原点から 1 画素までが中、2 画素は外（x の傾きは y を、y の傾きは x を動かす）
    let turn = Transform { a: 1.0, b: 0.0009, c: -0.0009, d: 1.0, e: 0.0, f: 0.0 };
    for (x, y, want) in [(1.0, 0.0, true), (0.0, 1.0, true), (2.0, 0.0, false), (0.0, 2.0, false), (0.0, -1.0, true)] {
        assert_eq!(copies_nearest(&turn, crate::geom::Point { x, y }), want, "{x} {y}");
    }
}

/// 点が箱の中のどこかとしか決まらないときの窓（ADR-246 (8)）：「どこでも最近傍」は箱の整数の点のすべてで [`copies_nearest`]、
/// 「どこでも最近傍でない」はどの点でも違う（箱の点を総当たり）。
#[test]
fn nearest_copies_in_a_box_agree_with_every_point() {
    let mut r = Rng(0x5eed_e2f0_0003);
    let mut seen = [0u32; 3];
    for _ in 0..4000 {
        let s = [1e-6, 3e-5, 2e-4, 1.05e-3][r.i(4) as usize];
        let shift = [0.0, 0.0012][r.i(2) as usize];
        let mut v = |k: f64| r.s(-1000, 1000) as f64 / 1000.0 * k;
        let m = Transform { a: 1.0 + v(s), b: v(s), c: v(s), d: 1.0 + v(s), e: 4.0 + v(shift), f: v(shift) - 9.0 };
        let (x0, y0) = (r.s(-60, 60), r.s(-60, 60));
        let b = PixelBox { x0, y0, x1: x0 + r.s(1, 12), y1: y0 + r.s(1, 12) };
        let near = |x: i64, y: i64| copies_nearest(&m, crate::geom::Point { x: x as f64, y: y as f64 });
        let hits = (b.y0..=b.y1).flat_map(|y| (b.x0..=b.x1).map(move |x| (x, y))).filter(|&(x, y)| near(x, y)).count();
        let all = usize::try_from((b.width() + 1) * (b.height() + 1)).expect("箱は小さい");
        match copies_nearest_in(&m, b) {
            Some(true) => assert_eq!(hits, all, "{m:?} {b:?}"),
            Some(false) => assert_eq!(hits, 0, "{m:?} {b:?}"),
            None => assert!(hits < all, "{m:?} {b:?}"),
        }
        seen[copies_nearest_in(&m, b).map_or(2, usize::from)] += 1;
    }
    assert!(seen.iter().all(|&n| n > 200), "{seen:?}");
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

/// feOffset のずらしが整数かの比べ（[`shift_whole`]。ADR-213 (2)(e)(vi)）：f32 に丸めた値の、最も近い整数からの差を f32 の 0.001 と
/// 比べる。f64 の差で比べると、`4.001 − 4`（0.001000000000000334）・`0.999 − 1` が 0.001 を超え、`8.001`（f32 で 8.0010004…）が
/// 0.001 以下になる：どちらも Chrome 158 と逆。
#[test]
fn shifts_near_integers_are_whole() {
    // 整数のずらし（Chrome 158 は決まった色を丸めずに読む）
    for v in [
        0.0,
        3.0,
        -7.0,
        0.001,
        -0.001,
        1e-9,
        0.0005,
        2.001,
        3.001,
        4.001,
        7.001,
        16.001,
        17.001,
        -4.001,
        -7.001,
        -16.001,
        0.999,
        -0.999,
        2.999,
        7.999,
        2.999_999_9,
        8_388_609.0,
        -8_388_609.0,
        // 倍率を掛けた値（2 × 3.5005）
        3.5005 * 2.0,
    ] {
        assert!(shift_whole(v), "{v}");
    }
    // 端数のずらし（8 ビットに置いて読む）
    for v in [
        0.002,
        -0.002,
        0.001_000_5,
        2.998,
        8.001,
        8.999,
        9.001,
        12.001,
        15.001,
        15.999,
        0.25,
        0.5,
        -2.5,
        1234.5,
        // 倍率を掛けた値（0.5 × 16.002）
        16.002 * 0.5,
    ] {
        assert!(!shift_whole(v), "{v}");
    }
    // f32 に丸めた値で比べる：f32 の 1.001（1.00100004…）・1.999・−8.001 は幅を超える（Chrome は読み手の側の箱の縁の座標に
    // 足した値で比べるとみられ、差が 0.001 のごく近くは Chrome と決めが違いうる帯：ADR-213 (4)(j)。照らした位置（縁 −20）では
    // この 3 つを Chrome は整数とみる）
    assert!(!shift_whole(1.001));
    assert!(!shift_whole(1.999));
    assert!(!shift_whole(-8.001));
    // 境：f32 の 0.001 ちょうどは整数、次の f32 は端数
    let w = f64::from(FRAC_WHOLE);
    assert!(shift_whole(w));
    assert!(!shift_whole(f64::from(f32::from_bits(FRAC_WHOLE.to_bits() + 1))));
    assert!(shift_whole(-w));
}
