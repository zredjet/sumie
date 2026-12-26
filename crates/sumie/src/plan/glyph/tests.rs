#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::geom::{ARC, CLOSE, LINE, PathWriter};
use crate::mem::MVec;
use sumie_testkit::chacha::ChaCha;

const EM: f64 = 40.0;

/// 輪を集める。
#[derive(Default, Clone, PartialEq, Debug)]
struct Rings(Vec<Vec<Point>>);

impl LoopSink for Rings {
    fn begin(&mut self) -> Result<(), Error> {
        self.0.push(Vec::new());
        Ok(())
    }

    fn point(&mut self, p: Point) -> Result<(), Error> {
        self.0.last_mut().unwrap().push(p);
        Ok(())
    }
}

impl Rings {
    fn count(&self) -> u64 {
        self.0.iter().map(|r| r.len() as u64).sum()
    }

    /// 点の巻き数。
    fn winding(&self, q: Point) -> i32 {
        let mut w = 0;
        for r in &self.0 {
            for (i, &a) in r.iter().enumerate() {
                let b = r[(i + 1) % r.len()];
                if (a.y <= q.y) != (b.y <= q.y) && a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x) > q.x {
                    w += if b.y > a.y { 1 } else { -1 };
                }
            }
        }
        w
    }

    /// 非ゼロで塗る面積（行ごとに、塗る所の長さを足す）。
    fn area(&self, step: f64) -> f64 {
        let ys = || self.0.iter().flatten().map(|p| p.y);
        let (lo, hi) = (ys().fold(f64::MAX, f64::min), ys().fold(f64::MIN, f64::max));
        let mut sum = 0.0;
        let mut y = lo + step / 2.0;
        while y < hi {
            let mut xs = Vec::new();
            for r in &self.0 {
                for (i, &a) in r.iter().enumerate() {
                    let b = r[(i + 1) % r.len()];
                    if (a.y <= y) != (b.y <= y) {
                        xs.push((a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x), if b.y > a.y { 1 } else { -1 }));
                    }
                }
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut w = 0;
            for k in 0..xs.len().saturating_sub(1) {
                w += xs[k].1;
                if w != 0 {
                    sum += (xs[k + 1].0 - xs[k].0) * step;
                }
            }
            y += step;
        }
        sum
    }
}

fn budget() -> Budget<'static> {
    Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never)
}

fn synth(slant: f64, bold: f64) -> Synth {
    Synth { slant: (slant * 65536.0) as i32, bold: (bold * 65536.0) as i32 }
}

fn upright(size: f64) -> Transform {
    Transform { a: size, b: 0.0, c: 0.0, d: -size, e: 0.0, f: 0.0 }
}

/// 組み立てた輪郭の型の輪。点が型の箱の中にあることも確かめる。
fn rings(build: &dyn Fn(&mut PathWriter<'_, '_>), s: Synth, l: &Transform) -> Rings {
    rings_at(build, s, l, None)
}

/// 字の原点が `at` に来る輪（`None` は型）。
fn rings_at(build: &dyn Fn(&mut PathWriter<'_, '_>), s: Synth, l: &Transform, at: Option<Point>) -> Rings {
    let b = budget();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    build(&mut PathWriter::new(&mut verbs, &mut coords));
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut out = Rings::default();
    GlyphShape::new(&b, path, s, l).unwrap().draw(&b, at, &mut out).unwrap();
    // 箱は、傾けたあとの点の外接矩形から作る
    let mut bounds = Rect::EMPTY;
    let mut add = |p: Point| bounds.add(Point::new(p.x + f64::from(s.slant) / 65536.0 * p.y, p.y));
    for v in path.segments() {
        match v {
            PathSeg::Move(a) => add(a),
            PathSeg::Line(a, b) | PathSeg::Close(a, b) => [a, b].into_iter().for_each(&mut add),
            PathSeg::Quad(a, b, c) => [a, b, c].into_iter().for_each(&mut add),
            PathSeg::Cubic(a, b, c, d) => [a, b, c, d].into_iter().for_each(&mut add),
            PathSeg::ArcTo(..) => panic!("弧はない"),
        }
    }
    let (f, o) = (fill_frame(l, &bounds, s), at.unwrap_or(Point::new(0.0, 0.0)));
    for p in out.0.iter().flatten() {
        assert!(p.x.is_finite() && p.y.is_finite());
        let q = Point::new(p.x - o.x, p.y - o.y);
        assert!(f.x0 <= q.x && q.x <= f.x1 && f.y0 <= q.y && q.y <= f.y1, "点 {q:?} が箱 {f:?} の外");
    }
    out
}

fn polygon(w: &mut PathWriter<'_, '_>, pts: &[(f64, f64)]) {
    for (i, &(x, y)) in pts.iter().enumerate() {
        let p = Point::new(x, y);
        if i == 0 { w.move_to(p).unwrap() } else { w.line_to(p).unwrap() }
    }
    w.close().unwrap();
}

/// 四角（`ccw` なら左回り）。
fn square(w: &mut PathWriter<'_, '_>, x: f64, y: f64, side: f64, ccw: bool) {
    let mut p = [(x, y), (x + side, y), (x + side, y + side), (x, y + side)];
    if !ccw {
        p.reverse();
    }
    polygon(w, &p);
}

/// 2 次曲線 8 本の円。
fn circle(w: &mut PathWriter<'_, '_>, c: (f64, f64), r: f64, ccw: bool) {
    let at = |k: i32, r: f64| {
        let t = f64::from(if ccw { k } else { -k }) * std::f64::consts::PI / 8.0;
        Point::new(c.0 + r * t.cos(), c.1 + r * t.sin())
    };
    let q = r / (std::f64::consts::PI / 8.0).cos();
    w.move_to(at(0, r)).unwrap();
    for k in 0..8 {
        w.quad_to(at(2 * k + 1, q), at(2 * k + 2, r)).unwrap();
    }
    w.close().unwrap();
}

const PLAIN: Synth = Synth { slant: 0, bold: 0 };

// ---- 寄せ

/// 画面の大きさで組んだ字の、組んだ大きさ（変形の縦横の 2 乗平均）。
fn em_of(l: &Transform) -> f64 {
    ((l.a * l.a + l.b * l.b + l.c * l.c + l.d * l.d) / 2.0).sqrt()
}

#[test]
fn grid_follows_the_line_of_text() {
    let s = 16.0;
    let t = |a: f64, b: f64, c: f64, d: f64| Transform { a, b, c, d, e: 0.0, f: 0.0 };
    // 傾きの境は 1/2048（倍率に対する比）
    let turn = |k: f64| {
        let (sn, cs) = (k.sin(), k.cos());
        t(s * cs, s * sn, s * sn, -s * cs)
    };
    let edge = 1.0 / 2048.0;
    for (l, want) in [
        (upright(s), Grid::Across),
        (turn(edge * 0.99999), Grid::Across),
        (turn(-edge * 0.99999), Grid::Across),
        (turn(edge * 1.0001), Grid::Both),
        // 境は f32 に丸めて比べる：f64 ではわずかに超える
        (turn(edge * (1.0 + 7e-8)), Grid::Across),
        (turn(-edge * 1.0001), Grid::Both),
        (turn(0.5), Grid::Both),
        (turn(std::f64::consts::FRAC_PI_2), Grid::Down),
        (turn(std::f64::consts::FRAC_PI_2 + edge * 0.99999), Grid::Down),
        (turn(std::f64::consts::FRAC_PI_2 + edge * 1.0001), Grid::Both),
        (turn(std::f64::consts::PI), Grid::Across),
        (turn(-std::f64::consts::FRAC_PI_2), Grid::Down),
        // 反転・縦横で違う倍率
        (t(-s, 0.0, 0.0, -s), Grid::Across),
        (t(s, 0.0, 0.0, s), Grid::Across),
        (t(s, 0.0, 0.0, -s * 9.0), Grid::Across),
        // skewX は並ぶ向きを変えない。skewY は変える
        (t(s, 0.0, s * 0.7, -s), Grid::Across),
        (t(s, s * 0.7, 0.0, -s), Grid::Both),
        // 縦横の倍率が違えば、縦横の 2 乗平均に対する比（9 倍なら √41 倍）で決まる
        (t(s, 41f64.sqrt() * s * edge * 0.999, 0.0, -s * 9.0), Grid::Across),
        (t(s, 41f64.sqrt() * s * edge * 1.001, 0.0, -s * 9.0), Grid::Both),
        // b と a のどちらも小さい（つぶれた字）なら、横が先
        (t(0.0, 0.0, s, -s), Grid::Across),
    ] {
        assert_eq!(Grid::of(&l, em_of(&l), PLAIN), Some(want), "{l:?}");
    }
}

/// 字の型の変形は、組んだ大きさに対する 1/1024 の刻みに四捨五入する（ちょうど半分は 0 から遠い側）。刻みに乗っている成分は、元の値のまま。
#[test]
fn shapes_round_their_transform() {
    let t = |a: f64, b: f64, c: f64, d: f64| Transform { a, b, c, d, e: 0.0, f: 0.0 };
    let q = |v: f64| v / 1024.0;
    let near = |m: &Transform, want: [f64; 4]| {
        [m.a, m.b, m.c, m.d].iter().zip(want).all(|(v, w)| (v - w).abs() < 1e-9 * (1.0 + w.abs()))
    };
    // 24° 回した 100 px：余弦は 935.47、正弦は 416.50 刻み
    let (sn, cs) = 24f64.to_radians().sin_cos();
    let m = typed(&t(100.0 * cs, 100.0 * sn, 100.0 * sn, -100.0 * cs), 100.0);
    assert!(near(&m, [q(93_500.0), q(41_600.0), q(41_600.0), -q(93_500.0)]), "{m:?}");
    // 節の座標の大きさで組んだ字（geometricPrecision）は、拡大・縮小も丸める：1/35 倍は 29.257 刻み
    let m = typed(&t(2520.0 / 35.0, 0.0, 0.0, -2520.0 / 35.0), 2520.0);
    assert!(near(&m, [2520.0 * q(29.0), 0.0, 0.0, -2520.0 * q(29.0)]), "{m:?}");
    // ちょうど半分は、縦も横も同じ向き（0 から遠い側）へ
    let m = typed(&t(q(29.5), q(0.5), -q(0.5), -q(29.5)), 1.0);
    assert!(near(&m, [q(30.0), q(1.0), -q(1.0), -q(30.0)]), "{m:?}");
    // 90° 回した字に残る余弦の誤差は、ちょうど 0 になる
    let (s90, c90) = std::f64::consts::FRAC_PI_2.sin_cos();
    assert!(c90 != 0.0);
    assert_eq!(typed(&t(20.0 * c90, 20.0 * s90, 20.0 * s90, -20.0 * c90), 20.0), t(0.0, 20.0, 20.0, 0.0));
    // 刻みに乗っている変形は、1 ビットも変えない：まっすぐな字（倍率を掛けた大きさの丸めの差があっても）・刻みの傾き
    for (l, em) in [
        (upright(16.0), 16.0),
        (upright(12.34 * 1.7), 12.34 * 1.7 * (1.0 + 4e-16)),
        (t(20.0, 0.0, 20.0 * q(300.0), -20.0), 20.0),
    ] {
        assert_eq!(typed(&l, em), l);
    }
    // つぶれるなら丸めない
    for l in [upright(1.0 / 3000.0), t(1.0, 0.0, 0.0, -1.0 / 5000.0)] {
        assert_eq!(typed(&l, 1.0), l);
    }
}

/// 並ぶ向きの傾きは、組んだ大きさに対する比で決める：節の座標の大きさで組んだ字を 1/35 に縮めれば、0.9° の傾きは軸に沿う。
#[test]
fn slopes_are_measured_by_the_set_size() {
    let k = 100.0 / 35.0;
    for (turn, want) in [(0.9f64, Grid::Across), (1.1, Grid::Both), (90.0, Grid::Down)] {
        let (sn, cs) = turn.to_radians().sin_cos();
        let l = Transform { a: k * cs, b: k * sn, c: k * sn, d: -k * cs, e: 0.0, f: 0.0 };
        assert_eq!(Grid::of(&l, 100.0, PLAIN), Some(want), "{turn}");
        if turn != 90.0 {
            assert_eq!(Grid::of(&l, em_of(&l), PLAIN), Some(Grid::Both), "{turn}");
        }
    }
}

#[test]
fn only_sizes_up_to_256_snap() {
    let t = |a: f64, b: f64, c: f64, d: f64| Transform { a, b, c, d, e: 0.0, f: 0.0 };
    for (l, want) in [
        (upright(256.0), true),
        (upright(256.01), false),
        (upright(255.99), true),
        // f64 の積の丸めの差は外さない
        (upright(256.0 * (1.0 + 1e-12)), true),
        // 縦と横の長い方で見る
        (t(10.0, 0.0, 0.0, -256.5), false),
        (t(256.5, 0.0, 0.0, -10.0), false),
        (t(10.0, 0.0, 0.0, -256.0), true),
        // 回しても長さは同じ
        (t(256.0 * 0.6, 256.0 * 0.8, 256.0 * 0.8, -256.0 * 0.6), true),
        (t(257.0 * 0.6, 257.0 * 0.8, 257.0 * 0.8, -257.0 * 0.6), false),
        (upright(0.0), false),
        (upright(f64::NAN), false),
        (upright(f64::INFINITY), false),
    ] {
        assert_eq!(Grid::of(&l, em_of(&l), PLAIN).is_some(), want, "{l:?}");
    }
    // 合成の斜体は、傾けたあとの長さ：1/4 の傾きなら、上限は 256 ÷ √(1 + 1/16) ≈ 248.354
    for (size, want) in [(248.35, true), (248.36, false)] {
        let turned = Transform { a: 0.0, b: size, c: size, d: 0.0, e: 0.0, f: 0.0 };
        for l in [upright(size), turned] {
            assert_eq!(Grid::of(&l, em_of(&l), synth(0.25, 0.0)).is_some(), want, "{l:?}");
            assert!(Grid::of(&l, em_of(&l), synth(0.0, 0.04)).is_some(), "{l:?}");
        }
    }
}

#[test]
fn positions_round_to_quarters_and_wholes() {
    let f = Rect { x0: -5.0, y0: -20.0, x1: 20.0, y1: 5.0 };
    // 整数の画素と、1/4 画素の数に分ける
    let place = |g: Grid, x: f64, y: f64| {
        let [dx, dy] = g.place_glyph(Point::new(x, y), &f).unwrap();
        assert!(dx % 64 == 0 && dy % 64 == 0, "{dx} {dy}");
        (dx.div_euclid(256), dx.rem_euclid(256) / 64, dy.div_euclid(256), dy.rem_euclid(256) / 64)
    };
    for (x, y, want) in [
        (10.0, 20.0, (10, 0, 20, 0)),
        (10.124, 20.499, (10, 0, 20, 0)),
        (10.125, 20.5, (10, 1, 21, 0)),
        // 画素の座標は f32 で見る（倍率を掛けた誤差で、境の字が外れない）
        (10.125 - 1e-9, 20.5 - 1e-9, (10, 1, 21, 0)),
        (10.125 - 1e-5, 20.5 - 1e-5, (10, 0, 20, 0)),
        (10.374, 20.51, (10, 1, 21, 0)),
        (10.375, 19.5, (10, 2, 20, 0)),
        (10.625, 0.0, (10, 3, 0, 0)),
        (10.875, 0.0, (11, 0, 0, 0)),
        (-0.125, -0.5, (0, 0, 0, 0)),
        (-0.126, -0.501, (-1, 3, -1, 0)),
        (-3.3, -7.8, (-4, 3, -8, 0)),
    ] {
        assert_eq!(place(Grid::Across, x, y), want, "{x} {y}");
        // 縦に並ぶ字は、縦と横が入れ替わる
        assert_eq!(place(Grid::Down, y, x), (want.2, 0, want.0, want.1), "縦 {x} {y}");
        let both = place(Grid::Both, x, x);
        assert_eq!(both, (want.0, want.1, want.0, want.1), "傾き {x}");
    }
}

#[test]
fn glyphs_outside_the_box_do_not_snap() {
    let f = Rect { x0: -4.0, y0: -4.0, x1: 4.0, y1: 4.0 };
    let ok = |x: f64, y: f64, f: &Rect| Grid::Across.place_glyph(Point::new(x, y), f).is_some();
    assert!(ok(BOX - 4.0, 0.0, &f) && ok(4.0 - BOX, 4.0 - BOX, &f) && ok(0.0, BOX - 4.0, &f));
    // 1/4 画素（縦は 1 画素）でもはみ出せば寄せない
    assert!(ok(BOX - 4.1, 0.0, &f) && !ok(BOX - 3.8, 0.0, &f) && !ok(3.8 - BOX, 0.0, &f));
    assert!(!ok(0.0, BOX - 3.0, &f) && !ok(0.0, 3.0 - BOX, &f));
    for v in [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e300, BOX + 1.0] {
        assert!(!ok(v, 0.0, &f) && !ok(0.0, v, &f), "{v}");
        // 描くもののない字でも、位置が数でなければ寄せない
        assert!(!ok(v, 0.0, &Rect::EMPTY));
    }
    assert!(ok(BOX, BOX, &Rect::EMPTY));
    let wide = |w: f64| Rect { x0: 0.0, y0: 0.0, x1: w, y1: 1.0 };
    assert!(ok(0.0, 0.0, &wide(MAX_SPAN)) && !ok(0.0, 0.0, &wide(MAX_SPAN + 1.0)));
    let tall = |h: f64| Rect { x0: 0.0, y0: 0.0, x1: 1.0, y1: h };
    assert!(ok(0.0, 0.0, &tall(MAX_SPAN)) && !ok(0.0, 0.0, &tall(MAX_SPAN + 1.0)));
    // 原点に置いた箱が縁に触れる字（縁で切れたかもしれない）は、内へずらす位置でも寄せない。4 辺とも、少しでも内なら寄せる
    for gap in [0.0, 1.0 / 256.0] {
        let (near, far) = (BOX - gap, BOX - 8.0);
        let left = Rect { x0: -near, x1: -far, ..f };
        let right = Rect { x0: far, x1: near, ..f };
        let above = Rect { y0: -near, y1: -far, ..f };
        let below = Rect { y0: far, y1: near, ..f };
        for (name, x, y, frame) in [
            ("左", 100.0, 0.0, left),
            ("右", -100.0, 0.0, right),
            ("上", 0.0, 100.0, above),
            ("下", 0.0, -100.0, below),
        ] {
            assert_eq!(ok(x, y, &frame), gap > 0.0, "{name} {gap}");
        }
    }
}

// ---- 平坦化

/// 別の書き方：制御点を半分ずつに割り（明示の積み上げ）、2 階の差が許しの内になったら弦にする。
fn split(p: &[Point], limit: f64, out: &mut Vec<Point>) {
    let half = |a: Point, b: Point| Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let mut todo = vec![(p.to_vec(), 0)];
    while let Some((c, depth)) = todo.pop() {
        let d = c.windows(3).map(|w| {
            let (x, y) = (w[0].x - 2.0 * w[1].x + w[2].x, w[0].y - 2.0 * w[1].y + w[2].y);
            x.abs().max(y.abs())
        });
        if d.fold(0.0, f64::max) <= limit || depth == 10 {
            out.push(*c.last().unwrap());
            continue;
        }
        let (mut l, mut r, mut row) = (vec![c[0]], vec![*c.last().unwrap()], c.clone());
        while row.len() > 1 {
            row = row.windows(2).map(|w| half(w[0], w[1])).collect();
            l.push(row[0]);
            r.push(*row.last().unwrap());
        }
        r.reverse();
        todo.push((r, depth + 1));
        todo.push((l, depth + 1));
    }
}

fn random_transform(r: &mut ChaCha, size: f64) -> Transform {
    let mut f = || r.unit_f64() * 2.0 - 1.0;
    match (f() * 4.0) as i32 {
        0 => Transform { a: size * f(), b: size * f(), c: size * f(), d: size * f(), e: 3.0, f: 4.0 },
        1 => Transform { a: -size, b: 0.0, c: size * f(), d: size, e: 0.0, f: 0.0 },
        _ => upright(size),
    }
}

#[test]
fn curves_split_like_repeated_halving() {
    let mut r = ChaCha::from_u64(0x6C79_7068);
    let mut most = 0;
    for k in 0..4_000 {
        let size = 2.0 + r.unit_f64() * 254.0;
        let l = random_transform(&mut r, size);
        let mut p = || Point::new(r.unit_f64() * 1.4 - 0.2, r.unit_f64() * 1.4 - 0.2);
        let c = [p(), p(), p(), p()];
        let n = if k % 2 == 0 { 3 } else { 4 };
        let build = |w: &mut PathWriter<'_, '_>| {
            w.move_to(c[0]).unwrap();
            if n == 3 {
                w.quad_to(c[1], c[2]).unwrap()
            } else {
                w.cubic_to(c[1], c[2], c[3]).unwrap()
            }
            w.close().unwrap();
        };
        let got = rings(&build, PLAIN, &l);
        let to: Vec<Point> = c[..n].iter().map(|&p| l.apply_vec(p)).collect();
        let mut want = vec![to[0]];
        split(&to, (4.0 * TOL - TIE) / if n == 3 { 1.0 } else { 3.0 }, &mut want);
        assert_eq!(got.0[0].len(), want.len(), "{k} {c:?} {l:?}");
        for (g, w) in got.0[0].iter().zip(&want) {
            assert!((g.x - w.x).abs() < 1e-9 && (g.y - w.y).abs() < 1e-9, "{k} {g:?} {w:?}");
        }
        most = most.max(want.len());
    }
    assert!(most > 20, "細かく割る曲線がない（{most}）");
}

#[test]
fn a_curve_exactly_at_the_tolerance_is_split() {
    // 1 em が 1000 の書体の 32 px：2 階の差は 25 / 1000 × 32 = 0.8
    let curve = |d: f64| {
        move |w: &mut PathWriter<'_, '_>| {
            w.move_to(Point::new(0.0, 0.0)).unwrap();
            w.quad_to(Point::new(0.1, d / 2.0), Point::new(0.2, 0.0)).unwrap();
            w.close().unwrap();
        }
    };
    for (d, size, want) in [(25.0, 32.0, 3), (24.9, 32.0, 2), (25.1, 32.0, 3), (40.0, 20.0, 3), (100.0, 32.0, 5)] {
        let r = rings(&curve(d / 1000.0), PLAIN, &upright(size));
        assert_eq!(r.0[0].len(), want, "{d} {size}");
    }
}

/// 置く所へ描く輪は、原点に置いた輪をずらしたもの（太字の型は、点の縦を寄せるので割り方も違う）。
#[test]
fn a_placed_shape_only_shifts() {
    let build = |w: &mut PathWriter<'_, '_>| {
        circle(w, (0.4, 0.4), 0.35, true);
        circle(w, (0.4, 0.4), 0.2, false);
    };
    for s in [PLAIN, synth(0.25, 0.04)] {
        let base = rings_at(&build, s, &upright(EM), Some(Point::new(0.0, 0.0)));
        assert_eq!(rings(&build, s, &upright(EM)) == base, s.bold == 0);
        for (x, y) in [(0.0, 0.0), (0.25, 0.5), (-3.0, 1024.75)] {
            let r = rings_at(&build, s, &upright(EM), Some(Point::new(x, y)));
            assert_eq!(r.0.iter().map(Vec::len).collect::<Vec<_>>(), base.0.iter().map(Vec::len).collect::<Vec<_>>());
            for (p, q) in r.0.iter().flatten().zip(base.0.iter().flatten()) {
                assert!((p.x - q.x - x).abs() < 1e-9, "{p:?} {q:?}");
                assert!((p.y - q.y - y).abs() < 1e-9, "{p:?} {q:?}");
            }
        }
    }
}

// ---- 合成

#[test]
fn slant_moves_points_before_the_transform() {
    let build = |w: &mut PathWriter<'_, '_>| square(w, 0.0, 0.0, 0.5, true);
    let r = rings(&build, synth(0.25, 0.0), &upright(100.0));
    let want = [(0.0, 0.0), (50.0, 0.0), (62.5, -50.0), (12.5, -50.0)];
    assert_eq!(r.0, [want.map(|(x, y)| Point::new(x, y)).to_vec()]);
    // 傾けてから太らせる：横の縁は太さの半分だけ上下に動く
    let r = rings(&build, synth(0.25, 0.04), &upright(100.0));
    let ys = || r.0.iter().flatten().map(|p| p.y);
    assert_eq!(ys().fold(f64::MIN, f64::max), 2.0);
    assert_eq!(ys().fold(f64::MAX, f64::min), -52.0);
}

/// 1 em を `BIG` 画素にして（縦の丸めを小さくして）太らせた字形の、塗る面積（em の 2 乗）。
fn bold_area(build: &dyn Fn(&mut PathWriter<'_, '_>), half: f64) -> f64 {
    let l = Transform { a: BIG, b: 0.0, c: 0.0, d: BIG, e: 0.0, f: 0.0 };
    rings(build, synth(0.0, 2.0 * half), &l).area(1.0) / (BIG * BIG)
}

const BIG: f64 = 4096.0;

#[test]
fn bold_grows_ink_whichever_way_contours_run() {
    let h = 1.0 / 64.0;
    let area = |build: &dyn Fn(&mut PathWriter<'_, '_>)| bold_area(build, h);
    #[track_caller]
    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-3, "{a} {b}");
    }
    let grown = |side: f64| (side + 2.0 * h).powi(2);
    for (p, q) in [(true, true), (true, false), (false, true), (false, false)] {
        // 離れた 2 つ（アクセントつきの字）：向きがどうでも、どちらも太る
        near(area(&|w| (square(w, 0.0, 0.0, 0.5, p), square(w, 0.7, 0.0, 0.1, q)).0), grown(0.5) + grown(0.1));
        // 先に書いた小さい方が逆でも同じ
        near(area(&|w| (square(w, 0.7, 0.0, 0.1, q), square(w, 0.0, 0.0, 0.5, p)).0), grown(0.5) + grown(0.1));
        // 帯どうしと、帯と相手の中が重なる近さ・接する 2 つ：重なりが打ち消し合わない
        for gap in [0.02, 0.01, 0.0] {
            let both = area(&|w| (square(w, 0.0, 0.0, 0.5, p), square(w, 0.5 + gap, 0.0, 0.1, q)).0);
            near(both, grown(0.5) + grown(0.1) - (2.0 * h - gap) * (0.1 + 2.0 * h));
        }
        // 8 の字に交わる 1 つの輪郭：両方の輪が太る（交わりの帯の幅の分だけ、2 つの三角の和より小さい）
        let eight = |w: &mut PathWriter<'_, '_>| {
            let mut v = [(0.0, 0.0), (0.6, 0.6), (0.6, 0.0), (0.0, 0.6)];
            if p {
                v.reverse();
            }
            polygon(w, &v);
        };
        let two = |w: &mut PathWriter<'_, '_>| {
            polygon(w, &[(0.0, 0.0), (0.3, 0.3), (0.0, 0.6)]);
            polygon(w, &[(0.6, 0.0), (0.6, 0.6), (0.3, 0.3)]);
        };
        near(area(&eight), area(&two));
    }
    for p in [true, false] {
        // 穴は狭まる
        let ring = |w: &mut PathWriter<'_, '_>| (square(w, 0.0, 0.0, 0.5, p), square(w, 0.1, 0.1, 0.3, !p)).0;
        near(area(&ring), grown(0.5) - (0.3 - 2.0 * h).powi(2));
        // 同じ向きに重なる輪郭は穴でない
        let both = |w: &mut PathWriter<'_, '_>| (square(w, 0.0, 0.0, 0.5, p), square(w, 0.1, 0.1, 0.3, p)).0;
        near(area(&both), grown(0.5));
        // 太さより狭い穴は、すっかり埋まる（面積では見えない小さな残りも、点で見る）
        let filled = |build: &dyn Fn(&mut PathWriter<'_, '_>)| {
            let l = Transform { a: BIG, b: 0.0, c: 0.0, d: BIG, e: 0.0, f: 0.0 };
            let r = rings(build, synth(0.0, 2.0 * h), &l);
            for i in 0..900 {
                let (x, y) = (0.18 + 0.002 * f64::from(i % 30), 0.18 + 0.002 * f64::from(i / 30));
                assert!(r.winding(Point::new(x * BIG, y * BIG)) != 0, "{x} {y}");
            }
        };
        for side in [0.004, 0.02, 0.03] {
            filled(&|w| (square(w, 0.0, 0.0, 0.5, p), square(w, 0.2, 0.2, side, !p)).0);
        }
        for r in [0.004, 0.01, 0.0155] {
            filled(&|w| (square(w, 0.0, 0.0, 0.5, p), circle(w, (0.2, 0.2), r, !p)).0);
        }
    }
}

#[test]
fn bold_points_sit_on_quarter_rows() {
    // 太字だけ、縦の位置を 1/4 画素に四捨五入する（ちょうど半分は大きい側）。横はそのまま
    let build = |w: &mut PathWriter<'_, '_>| square(w, 0.1, 0.0, 0.5, true);
    let r = rings(&build, synth(0.0, 1.0 / 32.0), &upright(40.0));
    let want: Vec<(f64, f64)> = vec![(3.375, 0.75), (24.625, 0.75), (24.625, -20.5), (3.375, -20.5)];
    for ring in &r.0[..2] {
        let mut got: Vec<(f64, f64)> = ring.iter().map(|p| (p.x, p.y)).collect();
        got.dedup();
        for w in &want {
            assert!(got.iter().any(|g| (g.0 - w.0).abs() < 1e-9 && g.1 == w.1), "{w:?} {got:?}");
        }
    }
    let round = |w: &mut PathWriter<'_, '_>| circle(w, (0.4, 0.4), 0.35, true);
    let on = |r: &Rings| r.0.iter().flatten().all(|p| (p.y * 4.0).fract() == 0.0);
    assert!(on(&rings(&round, synth(0.0, 0.03), &upright(37.3))));
    assert!(!on(&rings(&round, PLAIN, &upright(37.3))));
    // 寄せない字（置く所が決まっている輪）は丸めない
    assert!(!on(&rings_at(&round, synth(0.0, 0.03), &upright(37.3), Some(Point::new(0.0, 0.0)))));
}

/// 広げた曲線の途中の点（点の決め方だけを、同じ決まりの別の書き方〔Python〕で求めた値と照らす。Chrome で測った曲線 600 本のうち、
/// 462 本は最大の差が 8/255 以内）。
#[test]
fn widened_curves_land_on_the_measured_rows() {
    type Row<'a> = ([(f64, f64); 3], &'a [(f64, f64)]);
    #[rustfmt::skip]
    let rows: [Row<'_>; 5] = [
        ([(15.37, 8.74), (5.13, 10.99), (4.58, 13.86)], &[(10.847656, 10.0), (7.546875, 11.25), (5.457031, 12.5)]),
        ([(5.74, 4.87), (4.71, 5.85), (4.28, 9.15)], &[(4.851562, 6.25)]),
        ([(9.54, 6.17), (8.66, 6.79), (6.98, 7.19)], &[(8.453125, 6.75)]),
        ([(18.22, 10.93), (18.65, 28.53), (29.98, 29.84)], &[(18.485040, 15.0), (19.148769, 19.0), (20.097709, 22.0), (21.603558, 25.0), (23.292129, 27.0), (24.986328, 28.25), (27.307129, 29.25)]),
        ([(6.77, 5.0), (12.19, 8.57), (12.48, 15.84)], &[(9.140200, 7.0), (10.557754, 9.0), (11.846429, 12.0)]),
    ];
    for (c, want) in rows {
        let [a, k, b] = c.map(|(x, y)| Point::new(x, y));
        for (from, to, want) in [(a, b, want.to_vec()), (b, a, want.iter().rev().copied().collect())] {
            let (b, mut out) = (budget(), Rings::default());
            let at = Point::new(0.0, 0.0);
            let mut placed =
                Placed { l: Transform::IDENTITY, at, quarter: true, budget: &b, to: To::Loops(&mut out), held: None };
            placed.begin_ring().unwrap();
            placed.bend(&PathSeg::Quad(from, k, to)).unwrap();
            let got = &out.0[0];
            assert_eq!(got.len(), want.len() + 1, "{got:?}");
            for (g, w) in got.iter().zip(&want) {
                assert!((g.x - w.0).abs() < 1e-6 && g.y == w.1, "{got:?} {want:?}");
            }
            assert_eq!(got[want.len()], Point::new(to.x, quarter(to.y)));
        }
    }
}

/// 縦に行って戻る曲線は、戻る先で切ってから割る：先の点が輪に入り、縦は先を越えない。
#[test]
fn widened_curves_are_cut_where_they_turn() {
    let (b, mut out) = (budget(), Rings::default());
    let at = Point::new(0.0, 0.0);
    let mut placed =
        Placed { l: Transform::IDENTITY, at, quarter: true, budget: &b, to: To::Loops(&mut out), held: None };
    placed.begin_ring().unwrap();
    // 先は (8, 6)
    placed.bend(&PathSeg::Quad(Point::new(0.0, 0.0), Point::new(8.0, 12.0), Point::new(16.0, 0.0))).unwrap();
    let got = &out.0[0];
    assert!(got.contains(&Point::new(8.0, 6.0)), "{got:?}");
    assert!(got.iter().all(|p| p.y <= 6.0));
    for (p, q) in got.iter().zip(got.iter().rev().skip(1)) {
        assert!((p.x + q.x - 16.0).abs() < 1e-9 && p.y == q.y, "{got:?}");
    }
}

/// 線の型の輪。
fn stroke_rings(
    build: &dyn Fn(&mut PathWriter<'_, '_>),
    s: Synth,
    l: &Transform,
    (half, join, limit): (f64, Join, f64),
) -> Rings {
    let b = budget();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    build(&mut PathWriter::new(&mut verbs, &mut coords));
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut out = Rings::default();
    GlyphShape::stroke(&b, path, s, l, (half, join, limit)).unwrap().draw(&b, None, &mut out).unwrap();
    out
}

/// 輪郭の線は、輪郭の両側の帯だけを塗る（字の中は、どちら回りでも、重なる輪郭でも空く）。
#[test]
fn stroke_rings_fill_only_the_bands() {
    let l = upright(EM);
    for ccw in [true, false] {
        let build = |w: &mut PathWriter<'_, '_>| {
            square(w, 0.0, 0.0, 1.0, ccw);
            circle(w, (0.5, 0.5), 0.3, !ccw);
            square(w, 0.5, 0.5, 1.0, ccw);
        };
        for join in [Join::Miter, Join::Round, Join::Bevel] {
            let r = stroke_rings(&build, PLAIN, &l, (0.05, join, 4.0));
            for (x, y) in [(0.1, 0.1), (0.5, 0.45), (0.9, 0.9), (1.2, 1.2), (-0.1, 0.5)] {
                assert_eq!(r.winding(Point::new(x * EM, -y * EM)), 0, "{ccw} {x} {y}");
            }
            for (x, y) in [(0.03, 0.3), (-0.03, 0.3), (0.23, 0.5), (0.17, 0.5), (1.0, 0.97), (1.0, 0.7), (0.7, 1.46)] {
                assert_ne!(r.winding(Point::new(x * EM, -y * EM)), 0, "{ccw} {x} {y}");
            }
        }
    }
}

/// 線の角：尖り（限りを超えれば切り落とす）・丸・切り落とし。
#[test]
fn stroke_rings_follow_the_join() {
    let build = |w: &mut PathWriter<'_, '_>| square(w, 0.0, 0.0, 1.0, true);
    let l = Transform { a: 1000.0, b: 0.0, c: 0.0, d: -1000.0, e: 0.0, f: 0.0 };
    // 角 (0, 0) から外の斜めへ、塗りの縁までの長さ（太さの半分は 100 画素）
    let reach = |join, limit| {
        let r = stroke_rings(&build, PLAIN, &l, (0.1, join, limit));
        (0..2_000)
            .map(|i| f64::from(i) * 0.1)
            .take_while(|d| {
                let k = d * core::f64::consts::FRAC_1_SQRT_2;
                r.winding(Point::new(-k - 0.01, k + 0.02)) != 0
            })
            .last()
            .unwrap()
    };
    for (join, limit, want) in [
        (Join::Miter, 4.0, 100.0 * 2f64.sqrt()),
        (Join::Miter, 1.4, 100.0 * 0.5f64.sqrt()),
        (Join::Round, 4.0, 100.0),
        (Join::Bevel, 4.0, 100.0 * 0.5f64.sqrt()),
    ] {
        assert!((reach(join, limit) - want).abs() < 0.7, "{join:?} {limit} {}", reach(join, limit));
    }
}

/// 曲線は、広げた曲線が 2 次 1 本で足りる（許しは 0.25 画素。90° 未満）なら 1 本で、足りなければ 2 本で広げる。
#[test]
fn curves_widen_whole_when_one_quad_is_enough() {
    let turn = |deg: f64, size: f64| {
        let (s, c) = deg.to_radians().sin_cos();
        let build = move |w: &mut PathWriter<'_, '_>| {
            w.move_to(Point::new(0.0, 0.0)).unwrap();
            w.quad_to(Point::new(0.5, 0.0), Point::new(0.5 + 0.5 * c, 0.5 * s)).unwrap();
            w.close().unwrap();
        };
        let b = budget();
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        build(&mut PathWriter::new(&mut verbs, &mut coords));
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let l = upright(size);
        let shape = GlyphShape::stroke(&b, path, PLAIN, &l, (0.02, Join::Miter, 4.0)).unwrap();
        let seg = path.segments().nth(1).unwrap();
        let (u, v) = seg_tangents(&seg).unwrap();
        let pen = Side {
            h: 0.02,
            join: Join::Miter,
            limit: 4.0,
            back: false,
            cover: true,
            first: None,
            last: None,
            trim: false,
        };
        shape.widened(&pen, &seg, (unit(u), unit(v))).is_some()
    };
    assert!(turn(30.0, 60.0) && turn(80.0, 60.0));
    assert!(!turn(90.0, 60.0) && !turn(120.0, 60.0));
}

/// 寄せる字のとがる角は、前後の線の端を置かずに尖りの先だけを通る：端は線の途中にあり、1 点ずつ縦を寄せると斜めの線が折れる。輪の始まり
/// （順にたどる輪だけ）と、曲線の側・とがらない角の端は置く。
#[test]
fn snapped_miters_keep_straight_lines_straight() {
    let corners: [(f64, f64); 3] = [(0.1, 0.1), (0.83, 0.27), (0.31, 0.9)];
    let l = upright(53.0);
    let near = |ring: &[Point], x: f64, y: f64| {
        ring.iter().filter(|p| (p.x - x * 53.0).abs() < 1e-6 && (p.y + y * 53.0).abs() <= 0.1251).count()
    };
    // 辺 `i` を右へ 0.03 em 広げた端（始めと終わり）
    let ends = |i: usize| {
        let ((x0, y0), (x1, y1)) = (corners[i], corners[(i + 1) % 3]);
        let n = 0.03 / (x1 - x0).hypot(y1 - y0);
        let (dx, dy) = ((y1 - y0) * n, (x0 - x1) * n);
        [(x0 + dx, y0 + dy), (x1 + dx, y1 + dy)]
    };
    let build = |w: &mut PathWriter<'_, '_>| polygon(w, &corners);
    for (join, kept) in [(Join::Miter, 1), (Join::Bevel, 6), (Join::Round, 6)] {
        let r = stroke_rings(&build, PLAIN, &l, (0.03, join, 9.0));
        assert_eq!(r.0.len(), 2);
        let outer = &r.0[0];
        let found = (0..3).flat_map(ends).filter(|&(x, y)| near(outer, x, y) > 0).count();
        assert_eq!(found, kept, "{join:?}：{outer:?}");
        // 尖りの先は、どれも通る
        if join == Join::Miter {
            let far = |&(x, y): &(f64, f64)| {
                outer.iter().any(|p| {
                    let d = (p.x / 53.0 - x).hypot(-p.y / 53.0 - y);
                    d > 0.032 && d < 0.09
                })
            };
            assert!(corners.iter().all(far), "{outer:?}");
        }
    }
}

/// 縦の四捨五入は f32 に丸めてから見る：計算の残りで、ちょうど半分の点が逆の側へ寄らない。
#[test]
fn halves_survive_the_noise_of_the_arithmetic() {
    for half in [0.125, 7.375, 61.625, 200.875, -0.125, -33.375] {
        for noise in [-1e-9, 0.0, 1e-9] {
            assert_eq!(quarter(half + noise), half + 0.125);
        }
        assert_eq!(quarter(half - 1e-3), half - 0.125);
    }
}

#[test]
fn bold_corners_are_mitred_up_to_the_limit() {
    // 太さは 1/65536 em の刻み
    let h = f64::from(synth(0.0, 0.04).bold) / 65536.0 / 2.0;
    let l = Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
    // 頂角 2 asin(1/4) ≈ 28.96° が限り
    for (deg, sharp) in [(90.0, true), (30.0, true), (28.9, false), (10.0, false)] {
        let t = f64::to_radians(deg) / 2.0;
        let tri = |w: &mut PathWriter<'_, '_>| polygon(w, &[(0.0, 0.0), (t.cos(), -t.sin()), (t.cos(), t.sin())]);
        let r = rings(&tri, synth(0.0, 0.04), &l);
        let tip = r.0.iter().flatten().map(|p| p.x).fold(f64::MAX, f64::min);
        let want = if sharp { -h / t.sin() } else { -h * t.sin() };
        assert!((tip - want).abs() < 1e-9, "{deg} {tip} {want}");
    }
    // 行って戻る線は、両側を覆う四角になる
    let line = |w: &mut PathWriter<'_, '_>| polygon(w, &[(0.0, 0.0), (1.0, 0.0)]);
    assert!((bold_area(&line, 0.02) - 0.04).abs() < 1e-3);
}

/// `build` の輪郭の、合成の太字（幅の半分は em の 0.015）の線を引く道の輪ごとの、点と命令。
fn bold_outline(build: &dyn Fn(&mut PathWriter<'_, '_>), s: Synth) -> Vec<(Vec<[f64; 2]>, Vec<u8>)> {
    let b = budget();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    build(&mut PathWriter::new(&mut verbs, &mut coords));
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let (mut v, mut c) = (MVec::new(&b), MVec::new(&b));
    GlyphShape::outline(&b, path, s, &upright(300.0), 1000.0, &mut RingPath::new(&mut v, &mut c)).unwrap();
    let mut points = c.as_slice().chunks(2).map(|p| [p[0], p[1]]);
    let mut out: Vec<(Vec<[f64; 2]>, Vec<u8>)> = Vec::new();
    for &verb in v.as_slice() {
        if verb == MOVE {
            out.push((Vec::new(), Vec::new()));
        }
        let ring = out.last_mut().unwrap();
        ring.0.extend(points.by_ref().take(coords_of(verb) / 2));
        ring.1.push(verb);
    }
    assert!(points.next().is_none());
    out
}

/// 合成の太字の線を引く道：曲線は曲線のまま、輪郭ごとに、元の輪郭と、外と内の閉じた輪 1 つずつ。
#[test]
fn bold_outlines_keep_their_curves() {
    let round = |w: &mut PathWriter<'_, '_>| circle(w, (0.5, 0.5), 0.3, true);
    let rings = bold_outline(&round, synth(0.0, 0.03));
    let half = 1000.0 * f64::from(synth(0.0, 0.03).bold) / 65536.0 / 2.0;
    let mut far: Vec<f64> = Vec::new();
    for (points, verbs) in &rings {
        let curves = verbs.iter().filter(|&&v| v == QUAD || v == CUBIC).count();
        assert!(curves >= 4 && verbs.last() == Some(&CLOSE), "{verbs:?}");
        far.push(math::hypot(points[0][0] - 500.0, points[0][1] - 500.0) - 300.0);
    }
    far.sort_by(f64::total_cmp);
    assert!(far.len() == 3 && far.iter().zip([-half, 0.0, half]).all(|(a, b)| (a - b).abs() < 0.1), "{far:?} {half}");
}

/// 線を引く道の本数と、輪ごとの始まりの点と次の点（破線の位相を決める。どれも Chrome 159 で測ったもの）。
#[test]
fn bold_outlines_start_where_chrome_does() {
    type Ends = [[f64; 2]; 2];
    let bold = synth(0.0, 0.03);
    let ends = |p: &[(f64, f64)], s: Synth| -> Vec<Ends> {
        let build = |w: &mut PathWriter<'_, '_>| {
            polygon(w, &p.iter().map(|&(x, y)| (x / 1000.0, y / 1000.0)).collect::<Vec<_>>());
        };
        bold_outline(&build, s).iter().map(|(p, _)| [p[0], p[1]]).collect()
    };
    let same = |got: &[Ends], want: &[Ends], what: &str| {
        let near =
            got.iter().flatten().flatten().zip(want.iter().flatten().flatten()).all(|(a, b)| (a - b).abs() < 0.1);
        assert!(got.len() == want.len() && near, "{what}：{got:?}");
    };
    let turned = |p: &[(f64, f64)], k: usize| [&p[k..], &p[..k]].concat();
    let back = |p: &[(f64, f64)]| p.iter().rev().copied().collect::<Vec<_>>();

    // 長方形 1 つは、外の 1 本だけを、いつも左上の角から（一直線の点や、始点によらない）
    let rect = [(100.0, 100.0), (100.0, 600.0), (300.0, 600.0), (300.0, 100.0)];
    for k in 0..4 {
        same(&ends(&turned(&rect, k), bold), &[[[85.0, 615.0], [315.0, 615.0]]], "長方形");
        same(&ends(&back(&turned(&rect, k)), bold), &[[[85.0, 615.0], [85.0, 85.0]]], "逆の長方形");
    }
    let five = [(100.0, 100.0), (100.0, 300.0), (100.0, 600.0), (300.0, 600.0), (300.0, 100.0)];
    same(&ends(&five, bold), &[[[85.0, 615.0], [315.0, 615.0]]], "一直線の点");
    // 長方形 2 つは、どちらも 3 本ずつ。面積のない形も 3 本
    let two = |w: &mut PathWriter<'_, '_>| {
        for x in [0.1, 0.5] {
            polygon(w, &[(x, 0.1), (x, 0.6), (x + 0.2, 0.6), (x + 0.2, 0.1)]);
        }
    };
    assert_eq!(bold_outline(&two, bold).len(), 6);
    assert_eq!(ends(&[(100.0, 100.0), (100.0, 600.0)], bold).len(), 3);
    // 傾けた長方形・三角は、外の 1 本だけを、始点から
    let slanted = ends(&rect, synth(0.25, 0.03));
    assert!(slanted.len() == 1 && slanted[0][0][0] < 125.0 && slanted[0][0][1] < 110.0, "{slanted:?}");
    let triangle = [(100.0, 100.0), (300.0, 600.0), (500.0, 100.0)];
    for t in [triangle.to_vec(), back(&triangle)] {
        let got = ends(&t, bold);
        assert!(got.len() == 1 && (got[0][0][0] - t[0].0).abs() < 15.1, "{got:?}");
    }
    // 2 周する星は、凸ではない
    let star = [(0.0, 300.0), (500.0, 300.0), (100.0, 0.0), (250.0, 500.0), (400.0, 0.0)];
    assert_eq!(ends(&star, bold).len(), 3);

    // かぎ形：元・左・右（逆向きで、始点の角を初めに通る）
    let hook = [(100.0, 100.0), (100.0, 600.0), (200.0, 600.0), (200.0, 200.0), (400.0, 200.0), (400.0, 100.0)];
    let want = [[[100.0, 100.0], [100.0, 600.0]], [[85.0, 100.0], [85.0, 600.0]], [[115.0, 100.0], [100.0, 100.0]]];
    same(&ends(&hook, bold), &want, "かぎ形");
    // くぼんだ角から：右の輪は、尖りの先から
    let want = [[[200.0, 200.0], [400.0, 200.0]], [[200.0, 215.0], [400.0, 215.0]], [[185.0, 185.0], [185.0, 585.0]]];
    let got = ends(&turned(&hook, 3), bold);
    same(&got.iter().map(|r| [r[0], r[0]]).collect::<Vec<_>>(), &want.map(|r| [r[0], r[0]]), "くぼみから");
    // 反時計回り：元は、最後の点から逆向きに
    let want = [[[100.0, 100.0], [100.0, 600.0]], [[385.0, 100.0], [400.0, 100.0]], [[415.0, 85.0], [85.0, 85.0]]];
    let got = ends(&back(&hook), bold);
    same(&got.iter().map(|r| [r[0], r[0]]).collect::<Vec<_>>(), &want.map(|r| [r[0], r[0]]), "反時計回り");
}

/// 線を引く道の元の輪郭の向きは、いちばん下まで届く輪郭で決まる（同じ低さなら後の方）。
#[test]
fn bold_outlines_follow_the_lowest_contour() {
    let big = [(0.1, 0.1), (0.1, 0.6), (0.3, 0.6), (0.3, 0.1)];
    for (y, swapped, forward) in [(0.05, false, false), (0.25, false, true), (0.1, false, false), (0.1, true, true)] {
        let mut small = [(0.4, y), (0.4, y + 0.15), (0.5, y + 0.15), (0.5, y)];
        small.reverse();
        let build = |w: &mut PathWriter<'_, '_>| {
            for one in if swapped { [&small, &big] } else { [&big, &small] } {
                polygon(w, one);
            }
        };
        let rings = bold_outline(&build, synth(0.0, 0.03));
        assert_eq!(rings.len(), 6);
        // 大きい輪郭の元の輪は、そのままなら (100, 100)、逆なら最後の点 (300, 100) から
        let from = |x: f64| rings.iter().any(|(p, _)| (p[0][0] - x).abs() < 1e-6 && (p[0][1] - 100.0).abs() < 1e-6);
        assert_eq!((from(100.0), from(300.0)), (forward, !forward), "{y} {swapped}");
    }
}

/// 始点の片側が曲線の角：逆向きの初めの区間が曲線なら、尖りの先でなく、広げた端から始まる。
#[test]
fn bold_outlines_enter_curved_corners() {
    let p = |x: f64, y: f64| Point::new(x / 1000.0, y / 1000.0);
    let last_curved = |w: &mut PathWriter<'_, '_>| {
        w.move_to(p(500.0, 100.0)).unwrap();
        w.line_to(p(500.0, 500.0)).unwrap();
        w.line_to(p(100.0, 500.0)).unwrap();
        w.line_to(p(100.0, 100.0)).unwrap();
        w.quad_to(p(300.0, -60.0), p(500.0, 100.0)).unwrap();
        w.close().unwrap();
    };
    let first_curved = |w: &mut PathWriter<'_, '_>| {
        w.move_to(p(500.0, 100.0)).unwrap();
        w.quad_to(p(660.0, 300.0), p(500.0, 500.0)).unwrap();
        w.line_to(p(100.0, 500.0)).unwrap();
        w.line_to(p(100.0, 100.0)).unwrap();
        w.close().unwrap();
    };
    for (build, want) in
        [(&last_curved as &dyn Fn(&mut PathWriter<'_, '_>), [515.0, 100.0]), (&first_curved, [507.2, 85.0])]
    {
        let rings = bold_outline(build, synth(0.0, 0.03));
        let start = rings[2].0[0];
        assert!((start[0] - want[0]).abs() < 0.2 && (start[1] - want[1]).abs() < 0.2, "{start:?} {want:?}");
    }
}

#[test]
fn walking_backwards_reverses_every_segment() {
    let build = |w: &mut PathWriter<'_, '_>| {
        w.move_to(Point::new(0.0, 0.1)).unwrap();
        w.line_to(Point::new(1.0, 0.2)).unwrap();
        w.quad_to(Point::new(2.0, 0.3), Point::new(3.0, 0.4)).unwrap();
        w.cubic_to(Point::new(4.0, 0.5), Point::new(5.0, 0.6), Point::new(6.0, 0.7)).unwrap();
        w.close().unwrap();
    };
    let b = budget();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    build(&mut PathWriter::new(&mut verbs, &mut coords));
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut want: Vec<PathSeg> = path
        .segments()
        .filter_map(|s| match s {
            PathSeg::Line(a, b) | PathSeg::Close(a, b) => Some(PathSeg::Line(b, a)),
            PathSeg::Quad(a, b, c) => Some(PathSeg::Quad(c, b, a)),
            PathSeg::Cubic(a, b, c, d) => Some(PathSeg::Cubic(d, c, b, a)),
            _ => None,
        })
        .collect();
    want.reverse();
    assert_eq!(Backwards::of(path).collect::<Vec<_>>(), want);
}

/// 点から折れ線（閉じた輪）までの近さ。
fn distance(ring: &[Point], q: Point) -> f64 {
    let near = |i: usize| {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx * dx + dy * dy;
        let t = if len == 0.0 { 0.0 } else { (((q.x - a.x) * dx + (q.y - a.y) * dy) / len).clamp(0.0, 1.0) };
        (q.x - a.x - dx * t).hypot(q.y - a.y - dy * t)
    };
    (0..ring.len()).map(near).fold(f64::MAX, f64::min)
}

/// 滑らかな曲線の広げた点は、どの曲がり方でも（1 つの曲線で 180° より大きく回る・制御点が片寄る・端の近くだけ曲がる）、元の曲線
/// から太さの半分までを塗り、その外を塗らない。
#[test]
fn widened_curves_keep_their_distance() {
    let p = Point::new;
    let cases: [[Point; 4]; 6] = [
        [p(0.0, 0.0), p(1.6, 1.2), p(-1.0, 1.2), p(0.6, 0.0)],
        [p(0.0, 0.0), p(1.2, 1.0), p(-1.2, 1.0), p(0.05, 0.0)],
        [p(0.0, 0.0), p(0.0, 0.05), p(0.4, 0.6), p(0.9, 0.6)],
        [p(0.0, 0.0), p(0.0, 0.7), p(0.0, 0.7), p(0.8, 0.7)],
        [p(0.0, 0.0), p(0.02, 0.5), p(0.5, 0.52), p(0.9, 0.0)],
        [p(0.0, 0.0), p(0.0, 0.9), p(0.9, 0.9), p(0.9, 0.0)],
    ];
    let size = 256.0;
    for (k, c) in cases.iter().enumerate() {
        for flip in [false, true] {
            let build = |w: &mut PathWriter<'_, '_>| {
                let c = if flip { [c[3], c[2], c[1], c[0]] } else { *c };
                w.move_to(c[0]).unwrap();
                w.cubic_to(c[1], c[2], c[3]).unwrap();
                w.line_to(p(c[3].x, -0.4)).unwrap();
                w.line_to(p(c[0].x, -0.4)).unwrap();
                w.close().unwrap();
            };
            let fine: Vec<Point> = (0..=4000)
                .map(|i| cubic_at(c[0], c[1], c[2], c[3], f64::from(i) / 4000.0))
                .map(|q| p(q.x * size, -q.y * size))
                .collect();
            let r = rings(&build, synth(0.0, 1.0 / 32.0), &upright(size));
            let plain = rings(&build, PLAIN, &upright(size));
            let half = 4.0;
            let mut seen = 0;
            for w in fine.windows(2).step_by(9) {
                // 角の近くは見ない
                let corner = |e: Point| (w[0].x - e.x).hypot(w[0].y - e.y) < 24.0;
                if corner(fine[0]) || corner(fine[4000]) {
                    continue;
                }
                let d = p(w[1].x - w[0].x, w[1].y - w[0].y);
                let n = d.x.hypot(d.y);
                let off = |by: f64| p(w[0].x - d.y / n * by, w[0].y + d.x / n * by);
                for side in [-1.0, 1.0] {
                    // 許し（縦横 0.2）の対角と、縦の丸め 0.125 の余裕
                    let q = off(side * (half - 0.45));
                    assert!(r.winding(q) != 0, "{k} {flip}：帯の内 {q:?} が抜けた");
                    let q = off(side * (half + 0.45));
                    if plain.winding(q) == 0 && distance(&fine, q) > half + 0.44 {
                        seen += 1;
                        assert!(r.winding(q) == 0, "{k} {flip}：帯の外 {q:?} を塗った");
                    }
                }
            }
            assert!(seen > 100, "{k} {seen}");
        }
    }
}

/// 太さよりずっと細かいぎざぎざの縁でも、元の塗りと、縁から太さの半分より近い所は、どこも塗る。
#[test]
fn fine_teeth_leave_no_holes_in_bold() {
    let half = 1.0 / 64.0;
    for (step, deep) in [(0.004, 0.003), (0.004, 0.012), (0.01, 0.002), (0.011, 0.03)] {
        for up in [false, true] {
            let teeth = |w: &mut PathWriter<'_, '_>| {
                let mut v = vec![(0.0, 0.0), (0.5, 0.0)];
                let n = (0.5 / step) as i32;
                v.extend((0..=n).rev().map(|i| (f64::from(i) * step, if i % 2 == 0 { 0.3 } else { 0.3 - deep })));
                if up {
                    v.reverse();
                }
                polygon(w, &v);
            };
            let l = Transform { a: BIG, b: 0.0, c: 0.0, d: BIG, e: 0.0, f: 0.0 };
            let r = rings(&teeth, synth(0.0, 2.0 * half), &l);
            for i in 0..300 {
                let x = 0.05 + f64::from(i) * 0.4 / 300.0;
                for j in 0..40 {
                    let y = 0.24 + f64::from(j) * (0.06 - deep + half - 0.001) / 40.0;
                    assert!(r.winding(Point::new(x * BIG, y * BIG)) != 0, "{step} {deep} {up} {x} {y}");
                }
            }
        }
    }
}

/// 乱数の輪郭 1 つ（線・2 次・3 次。交わってよい）の、折れ線の点。
fn random_contour(r: &mut ChaCha, w: &mut PathWriter<'_, '_>, c: (f64, f64), size: f64) {
    let n = 3 + (r.unit_f64() * 5.0) as i32;
    let sign = if r.unit_f64() < 0.5 { 1.0 } else { -1.0 };
    let mut at = |k: f64| {
        let t = sign * k / f64::from(n) * std::f64::consts::TAU;
        let d = size * (0.3 + 0.7 * r.unit_f64());
        Point::new(c.0 + d * t.cos(), c.1 + d * t.sin())
    };
    let start = at(0.0);
    w.move_to(start).unwrap();
    for k in 0..n {
        let k = f64::from(k);
        let end = if k as i32 == n - 1 { start } else { at(k + 1.0) };
        match (at(k).x * 1e6) as i64 % 3 {
            0 => w.line_to(end).unwrap(),
            1 => w.quad_to(at(k + 0.5), end).unwrap(),
            _ => w.cubic_to(at(k + 0.3), at(k + 0.7), end).unwrap(),
        }
    }
    w.close().unwrap();
}

/// 乱数の字形で、太字の塗りを、点ごとの別の求め方と照らす：元の塗りの内と、塗らない側の弦の帯の内（弦に下ろした足が弦の上にあり、
/// 距離が太さの半分より小さい）は必ず塗り、元の塗りから尖りの限りより遠い所は塗らない。
#[test]
fn bold_covers_the_glyph_and_its_bands_and_nothing_far() {
    let mut r = ChaCha::from_u64(0x626F_6C64);
    let size = 200.0;
    let (mut inside, mut band, mut far) = (0, 0, 0);
    for k in 0..400 {
        let seed = r.unit_f64();
        let small = k % 4 == 0;
        let build = |w: &mut PathWriter<'_, '_>| {
            let mut q = ChaCha::from_u64((seed * 1e15) as u64);
            random_contour(&mut q, w, (0.5, 0.5), 0.45);
            if small {
                // 太さと同じくらいの大きさの輪郭
                random_contour(&mut q, w, (0.5, 0.5), 0.02);
                random_contour(&mut q, w, (1.3, 0.5), 0.03);
            }
        };
        let half = 1.0 / 64.0;
        let l = Transform { a: size, b: 0.0, c: 0.0, d: size, e: 0.0, f: 0.0 };
        let plain = rings(&build, PLAIN, &l);
        let bold = rings(&build, synth(0.0, 2.0 * half), &l);
        let h = half * size;
        // 平坦化の差（許し 0.2 画素の縦横）を引いた余裕
        let slack = 0.7;
        for _ in 0..300 {
            let q = Point::new(r.unit_f64() * 340.0 - 10.0, r.unit_f64() * 220.0 - 10.0);
            let ink = plain.winding(q) != 0;
            let mut near = f64::MAX;
            let mut on_band = false;
            for ring in &plain.0 {
                for (i, &a) in ring.iter().enumerate() {
                    let b = ring[(i + 1) % ring.len()];
                    let (d, v) = (Point::new(b.x - a.x, b.y - a.y), Point::new(q.x - a.x, q.y - a.y));
                    let len = d.x.hypot(d.y);
                    if len == 0.0 {
                        continue;
                    }
                    let t = (d.x * v.x + d.y * v.y) / (len * len);
                    let c = t.clamp(0.0, 1.0);
                    let dist = (v.x - d.x * c).hypot(v.y - d.y * c);
                    near = near.min(dist);
                    // 弦の、塗る所と塗らない所の境にある部分だけ
                    let foot = Point::new(a.x + d.x * c, a.y + d.y * c);
                    let (nx, ny) = (-d.y / len * 0.01, d.x / len * 0.01);
                    let w = |s: f64| plain.winding(Point::new(foot.x + nx * s, foot.y + ny * s)) != 0;
                    let inner = t > 0.05 && t < 0.95 && dist < h - slack;
                    if inner && !ink && w(1.0) != w(-1.0) {
                        on_band = true;
                    }
                }
            }
            let got = bold.winding(q) != 0;
            // 交わる輪郭は、1 つの輪の途中で塗る側が替わるので、帯は交わらない輪郭だけで確かめる
            if ink && near > slack {
                inside += 1;
                assert!(got, "{k}：元の塗りの内 {q:?} が抜けた");
            }
            if on_band && simple(&plain) {
                band += 1;
                assert!(got, "{k}：帯の内 {q:?} が抜けた");
            }
            if !ink && near > h * MITER_LIMIT + slack {
                far += 1;
                assert!(!got, "{k}：遠い {q:?} を塗った");
            }
        }
    }
    assert!(inside > 5_000 && band > 200 && far > 5_000, "{inside} {band} {far}");
}

/// どの輪も自分と、ほかの輪と交わらないか。
fn simple(r: &Rings) -> bool {
    let edges: Vec<(Point, Point)> =
        r.0.iter().flat_map(|r| (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()]))).filter(|(a, b)| a != b).collect();
    let side = |a: Point, b: Point, p: Point| ((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)).signum();
    edges.iter().enumerate().all(|(i, &(a, b))| {
        edges[..i].iter().all(|&(c, d)| {
            a == c || a == d || b == c || b == d || side(a, b, c) == side(a, b, d) || side(c, d, a) == side(c, d, b)
        })
    })
}

#[test]
fn odd_outlines_are_handled() {
    let s = synth(0.25, 0.04);
    let p = Point::new;
    let cases: [&dyn Fn(&mut PathWriter<'_, '_>); 8] = [
        // 空
        &|_| {},
        // 1 点だけ・長さ 0 の線と曲線
        &|w| polygon(w, &[(0.3, 0.3)]),
        &|w| polygon(w, &[(0.3, 0.3), (0.3, 0.3)]),
        &|w| {
            w.move_to(p(0.3, 0.3)).unwrap();
            w.quad_to(p(0.3, 0.3), p(0.3, 0.3)).unwrap();
            w.cubic_to(p(0.3, 0.3), p(0.3, 0.3), p(0.3, 0.3)).unwrap();
            w.close().unwrap();
        },
        // 制御点が端に重なる曲線
        &|w| {
            w.move_to(p(0.0, 0.0)).unwrap();
            w.quad_to(p(0.0, 0.0), p(0.5, 0.0)).unwrap();
            w.cubic_to(p(0.5, 0.0), p(0.5, 0.5), p(0.5, 0.5)).unwrap();
            w.close().unwrap();
        },
        // 行って戻る曲線・尖点・輪になる 3 次
        &|w| {
            w.move_to(p(0.0, 0.0)).unwrap();
            w.quad_to(p(0.9, 0.0), p(0.1, 0.0)).unwrap();
            w.cubic_to(p(0.9, 0.9), p(0.0, 0.9), p(0.8, 0.0)).unwrap();
            w.cubic_to(p(-0.9, 0.9), p(2.0, 0.9), p(0.3, 0.0)).unwrap();
            w.close().unwrap();
        },
        // 始めの点と真ん中の点が重なる（長さ 0 の弦ができる）小さい輪
        &|w| {
            w.move_to(p(0.0, 0.0)).unwrap();
            w.cubic_to(p(0.01, 0.0), p(-0.01, 0.01), p(0.0, -0.03)).unwrap();
            w.close().unwrap();
        },
        // 太さよりずっと小さい波
        &|w| {
            w.move_to(p(0.0, 0.0)).unwrap();
            for k in 0..60 {
                let x = f64::from(k) * 0.002;
                w.quad_to(p(x + 0.001, if k % 2 == 0 { 0.004 } else { -0.004 }), p(x + 0.002, 0.0)).unwrap();
            }
            w.line_to(p(0.06, 0.4)).unwrap();
            w.close().unwrap();
        },
    ];
    for (i, build) in cases.iter().enumerate() {
        for size in [0.5, 12.0, 256.0] {
            for s in [PLAIN, s] {
                let r = rings(build, s, &upright(size));
                assert!(r.0.iter().all(|r| !r.is_empty()), "{i}");
            }
        }
    }
}

/// 字形の一部だけが逆を向き、逆向きの輪郭どうし（か、1 つの輪郭の 2 周）が重なる字：元の塗りも、縁から太さの半分までの帯も抜けない。
/// システムの書体では、隸變の 韡（U+97E1）や Damascus の ﷻ がこの形。
#[test]
fn overlapping_reversed_contours_leave_no_gaps_in_bold() {
    let half = 1.0 / 64.0;
    let l = Transform { a: 512.0, b: 0.0, c: 0.0, d: 512.0, e: 0.0, f: 0.0 };
    for ccw in [true, false] {
        // 大きい体と、離れた所の逆向きの重なる 2 つ
        let two = |w: &mut PathWriter<'_, '_>| {
            square(w, 0.0, 0.0, 0.6, ccw);
            square(w, 0.7, 0.0, 0.2, !ccw);
            square(w, 0.8, 0.1, 0.2, !ccw);
        };
        // 逆向きの 1 つの輪郭が 2 周して、自分と重なる
        let twice = |w: &mut PathWriter<'_, '_>| {
            square(w, 0.0, 0.0, 0.6, ccw);
            let mut v = [
                (0.7, 0.0),
                (0.95, 0.0),
                (0.95, 0.25),
                (0.75, 0.25),
                (0.75, 0.05),
                (0.9, 0.05),
                (0.9, 0.2),
                (0.7, 0.2),
            ];
            if ccw {
                v.reverse();
            }
            polygon(w, &v);
        };
        // 逆向きの 1 つの中に、太さより狭い隙間で並ぶ逆向きの 2 つ：隙間には、内側へ広げた帯だけが 2 つ重なる
        let beside = |w: &mut PathWriter<'_, '_>| {
            square(w, 0.0, 0.0, 0.6, ccw);
            square(w, 0.7, 0.0, 0.25, !ccw);
            square(w, 0.73, 0.05, 0.08, !ccw);
            square(w, 0.83, 0.05, 0.08, !ccw);
        };
        for (name, build) in [("2 つ", &two as &dyn Fn(&mut PathWriter<'_, '_>)), ("2 周", &twice), ("隙間", &beside)]
        {
            let plain = rings(build, PLAIN, &l);
            let bold = rings(build, synth(0.0, 2.0 * half), &l);
            // 逆向きに 2 重の所がある（試験の形の確かめ）
            let mut deep = 0;
            for i in 0..160 {
                for j in 0..160 {
                    let q = Point::new(340.3 + f64::from(i), f64::from(j) - 9.6);
                    let w = plain.winding(q);
                    deep += i32::from(w.abs() == 2);
                    let near = plain.0.iter().map(|r| distance(r, q)).fold(f64::MAX, f64::min);
                    if w != 0 || near < half * 512.0 - 0.3 {
                        assert!(bold.winding(q) != 0, "{name} {ccw} {q:?} が抜けた（元の巻き数 {w}）");
                    }
                }
            }
            assert!(deep > 500, "{name} {deep}");
        }
    }
}

/// 同じ向きに 3 つ重なる字も、どちら回りでも抜けない（字形全体の向きを逆に決めると、中が抜ける形）。
#[test]
fn nested_contours_of_one_direction_stay_filled_in_bold() {
    for ccw in [true, false] {
        let build = |w: &mut PathWriter<'_, '_>| {
            for k in 0..3 {
                let k = f64::from(k);
                square(w, 0.1 * k, 0.1 * k, 0.6 - 0.2 * k, ccw);
            }
        };
        let l = Transform { a: 200.0, b: 0.0, c: 0.0, d: 200.0, e: 0.0, f: 0.0 };
        let r = rings(&build, synth(0.0, 1.0 / 24.0), &l);
        for i in 0..14_400 {
            let q = Point::new(f64::from(i % 120) + 0.4, f64::from(i / 120) + 0.4);
            assert!(r.winding(q) != 0, "{ccw} {q:?}");
        }
    }
}

/// 面積の式は、細かい折れ線の和に合う（曲線も）。
#[test]
fn signed_area_matches_fine_chords() {
    let mut r = ChaCha::from_u64(0x6172_6561);
    for _ in 0..200 {
        let mut p = || Point::new(r.unit_f64() * 2.0 - 1.0, r.unit_f64() * 2.0 - 1.0);
        for seg in [PathSeg::Line(p(), p()), PathSeg::Quad(p(), p(), p()), PathSeg::Cubic(p(), p(), p(), p())] {
            let at = |i: i32| point_at(&seg, f64::from(i) / 2000.0);
            let sum: f64 = (0..2000).map(|i| cross(at(i), at(i + 1))).sum();
            assert!((twice_area(&seg) - sum).abs() < 1e-5, "{seg:?} {sum}");
        }
    }
}

/// 負の太字の量は、太らせない。
#[test]
fn negative_bold_is_plain() {
    let build = |w: &mut PathWriter<'_, '_>| circle(w, (0.4, 0.4), 0.35, true);
    let plain = rings(&build, PLAIN, &upright(EM));
    for bold in [-1, -2_048, i32::MIN] {
        assert_eq!(rings(&build, Synth { slant: 0, bold }, &upright(EM)), plain);
    }
}

/// 真ん中に尖点のある曲線（3 次の尖点・行って戻る 2 次）でも、両側の帯が先まで続く。
#[test]
fn a_cusp_in_the_middle_of_a_curve_keeps_both_bands() {
    let p = Point::new;
    let mut r = ChaCha::from_u64(0x6375_7370);
    let size = 256.0;
    let l = Transform { a: size, b: 0.0, c: 0.0, d: size, e: 0.0, f: 0.0 };
    for k in 0..200 {
        // 始めの点 a から先 tip へ、向き u で着いて戻る。3 次は、制御点を先の両側に振る
        let mut at = || p(r.unit_f64(), r.unit_f64());
        let (a, tip) = (at(), at());
        let (dx, dy) = (tip.x - a.x, tip.y - a.y);
        let len = dx.hypot(dy);
        if len < 0.2 {
            continue;
        }
        let u = p(dx / len, dy / len);
        let build = |w: &mut PathWriter<'_, '_>| {
            w.move_to(a).unwrap();
            if k % 2 == 0 {
                w.quad_to(p(a.x + 2.0 * dx, a.y + 2.0 * dy), a).unwrap();
            } else {
                // 端が (−s, 0)・(s, 0)、制御点が (s, c)・(−s, c) なら、真ん中が尖点（高さは c の 3/4）
                let (s, c) = (0.3 * len, 4.0 / 3.0 * len);
                let q = |x: f64, y: f64| p(a.x + u.x * y - u.y * x, a.y + u.y * y + u.x * x);
                w.cubic_to(q(2.0 * s, c), q(0.0, c), q(2.0 * s, 0.0)).unwrap();
            }
            w.close().unwrap();
        };
        // 3 次の先は、横に s だけずれる
        let tip = if k % 2 == 0 { tip } else { p(tip.x - u.y * 0.3 * len, tip.y + u.x * 0.3 * len) };
        let bold = rings(&build, synth(0.0, 1.0 / 32.0), &l);
        // 先から少し戻った所の、両側（太さの半分は 4 画素）
        for back in [0.6, 1.0, 2.0, 4.0] {
            for side in [-3.0, -1.5, 0.0, 1.5, 3.0] {
                let q = p(tip.x * size - u.x * back - u.y * side, tip.y * size - u.y * back + u.x * side);
                assert!(bold.winding(q) != 0, "{k} {a:?} {tip:?} {back} {side}");
            }
        }
        // 先は、太さの半分（4 画素）の半円に丸める（Chrome と同じ）
        for (out, side, ink) in [
            (3.2, 0.0, true),
            (2.1, 2.3, true),
            (2.1, -2.3, true),
            (4.7, 0.0, false),
            (3.5, 3.5, false),
            (3.5, -3.5, false),
        ] {
            let q = p(tip.x * size + u.x * out - u.y * side, tip.y * size + u.y * out + u.x * side);
            assert_eq!(bold.winding(q) != 0, ink, "{k} {a:?} {tip:?} の先 {out} {side}");
        }
    }
}

/// 一直線の上で行って戻る曲線は、先が曲線のどこにあっても丸まり、欠けない（曲がる側が計算の丸めだけで決まる所でも）。
#[test]
fn folded_curves_keep_their_round_tips() {
    let p = Point::new;
    let mut r = ChaCha::from_u64(0x666f_6c64);
    let size = 256.0;
    let l = Transform { a: size, b: 0.0, c: 0.0, d: size, e: 0.0, f: 0.0 };
    let mut tips = 0;
    for k in 0..1_600 {
        // 1000 単位の格子の、向き (x, y) の直線の上の位置。1 つおきの 3 次は、線からわずかに外す
        let mut int = |lo: i32, n: u32| f64::from(lo) + (r.unit_f64() * f64::from(n)).floor();
        let (a, d) = (p(int(300, 200), int(300, 200)), p(int(-12, 25), int(-12, 25)));
        let even = d.x.abs().max(d.y.abs()) >= 4.0;
        // 半分は、その弦の両端（向きの 3 倍の所）を原点に置く：両端の座標からは、丸めの残りの大きさが分からない
        let a = if even && k % 8 == 0 { p(-3.0 * d.x, -3.0 * d.y) } else { a };
        let len = d.x.hypot(d.y);
        if len < 3.0 {
            continue;
        }
        let (u, reach) = (p(d.x / len, d.y / len), (300.0 / len).floor());
        let on = |t: f64, side: f64| p((a.x + d.x * t - u.y * side) / 1000.0, (a.y + d.y * t + u.x * side) / 1000.0);
        let mut at = |lo: f64, hi: f64| (reach * (lo + (hi - lo) * r.unit_f64())).round();
        let seg = match k % 4 {
            // 先（t = 7/16）が、弦の両端（3/8 と 1/2）の真ん中：弦の長さがほとんど 0 になる
            0 if even => PathSeg::Quad(on(0.0, 0.0), on(7.0, 0.0), on(-2.0, 0.0)),
            0 | 1 => PathSeg::Quad(on(0.0, 0.0), on(at(0.5, 1.0), 0.0), on(at(-0.2, 0.4), 0.0)),
            n => {
                let off = if n == 2 { 0.0 } else { 0.5 };
                PathSeg::Cubic(on(0.0, 0.0), on(at(0.02, 0.1), off), on(at(-0.6, -0.3), -off), on(reach, 0.0))
            }
        };
        let build = |w: &mut PathWriter<'_, '_>| {
            w.move_to(start_point(&seg)).unwrap();
            match seg {
                PathSeg::Quad(_, b, c) => w.quad_to(b, c).unwrap(),
                PathSeg::Cubic(_, b, c, d) => w.cubic_to(b, c, d).unwrap(),
                _ => panic!("曲線だけ"),
            }
            // 先を隠さないように、横から閉じる
            w.line_to(on(0.3 * reach, 300.0)).unwrap();
            w.close().unwrap();
        };
        let bold = rings(&build, synth(0.0, 1.0 / 32.0), &l);
        // 曲線の、線の向きに一番遠い点（3 次は後ろ）
        let sign = if k % 4 < 2 { 1.0 } else { -1.0 };
        let far = |q: &Point| sign * dot(*q, u);
        let tip = (0..=4_000).map(|i| point_at(&seg, f64::from(i) / 4000.0)).max_by(|a, b| far(a).total_cmp(&far(b)));
        let tip = tip.unwrap();
        // 端と重なる先は、輪郭の角
        if (far(&tip) - far(&start_point(&seg)).max(far(&end_point(&seg)))) * size < 1.5 {
            continue;
        }
        tips += 1;
        for (out, side) in [(3.2, 0.0), (2.1, 2.3), (2.1, -2.3), (1.0, 3.2), (1.0, -3.2)] {
            let q = p(tip.x * size + sign * u.x * out - u.y * side, tip.y * size + sign * u.y * out + u.x * side);
            assert!(bold.winding(q) != 0, "{k} {seg:?} {tip:?} の先 {out} {side}");
        }
    }
    assert!(tips > 700, "{tips}");
}

/// 真ん中の尖点が、曲線の端の点に戻る 3 次（制御点が 0・b・−2b・3b の並びと、その逆）も、先が丸まる：分けた点と端の点が、計算の
/// 丸めの分だけ違っても、その差を向きとして読まない。どこに置いても（原点では、端の座標から丸めの大きさが分からない）。
#[test]
fn cusps_at_an_end_keep_their_round_tips() {
    let p = Point::new;
    let l = Transform { a: 256.0, b: 0.0, c: 0.0, d: 256.0, e: 0.0, f: 0.0 };
    let mut bad = Vec::new();
    // 閉じる側（字形の向き）の両方と、逆の並びで。閉じる線は、角の尖りが先を覆わないように、ほとんど折り返す
    let places = [(0, 0), (0, 611), (37, 611), (1300, -701)];
    for (at, side, back) in places.iter().flat_map(|&at| [(at, -0.01, false), (at, 0.01, false), (at, 0.01, true)]) {
        for (x, y) in (-40..=40).flat_map(|x| (-40..=40).map(move |y| (x, y))) {
            let len = f64::from(x).hypot(f64::from(y));
            if len < 30.0 {
                continue;
            }
            let u = p(f64::from(x) / len, f64::from(y) / len);
            let on = |t: i32| p(f64::from(at.0 + x * t) / 1000.0, f64::from(at.1 + y * t) / 1000.0);
            let away = p(on(3).x - u.y * side, on(3).y + u.x * side);
            let build = |w: &mut PathWriter<'_, '_>| {
                if back {
                    w.move_to(on(0)).unwrap();
                    w.cubic_to(on(1), on(-2), on(3)).unwrap();
                    w.line_to(away).unwrap();
                } else {
                    w.move_to(on(3)).unwrap();
                    w.cubic_to(on(-2), on(1), on(0)).unwrap();
                    w.line_to(away).unwrap();
                }
                w.close().unwrap();
            };
            let bold = rings(&build, synth(0.0, 1.0 / 32.0), &l);
            // 外は −u の向き
            let tip = p(on(0).x * 256.0, on(0).y * 256.0);
            if [(3.2, 0.0), (2.1, 2.3), (2.1, -2.3)].iter().any(|&(out, side)| {
                bold.winding(p(tip.x - u.x * out - u.y * side, tip.y - u.y * out + u.x * side)).abs() != 5
            }) {
                bad.push((at, x, y, side, back));
            }
        }
    }
    assert!(bad.is_empty(), "{} {:?}", bad.len(), bad.iter().step_by(97).collect::<Vec<_>>());
}

/// 後ろか前の 3 点が重なる 3 次曲線（まっすぐな辺）の四角は、線で書いた四角と同じに太る（角の向きを丸めの残りから読まない）。
#[test]
fn cubics_with_three_equal_points_widen_like_lines() {
    let mut r = ChaCha::from_u64(0x6263_6465);
    let size = 256.0;
    for k in 0..200 {
        let mut f = |lo: f64, by: f64| lo + by * r.unit_f64();
        let v = [(0.1, 0.1), (0.7, 0.1), (0.7, 0.7), (0.1, 0.7)].map(|(x, y)| Point::new(f(x, 0.2), f(y, 0.2)));
        let square = |cubic: bool| {
            move |w: &mut PathWriter<'_, '_>| {
                w.move_to(v[0]).unwrap();
                for i in 0..4 {
                    let (a, b) = (v[i], v[(i + 1) % 4]);
                    match (cubic, (i + k) % 2) {
                        (false, _) => w.line_to(b).unwrap(),
                        (true, 0) => w.cubic_to(b, b, b).unwrap(),
                        (true, _) => w.cubic_to(a, a, b).unwrap(),
                    }
                }
                w.close().unwrap();
            }
        };
        // 分けた部分の制御点は、端にちょうど重なる（丸めの残りより離れていれば、重ねない）
        let (a, b) = (v[0], v[2]);
        assert!(
            matches!(parts(&PathSeg::Cubic(a, a, a, b)).next(), Some(PathSeg::Cubic(p, q, r, _)) if p == q && p == r)
        );
        assert!(
            matches!(parts(&PathSeg::Cubic(a, b, b, b)).last(), Some(PathSeg::Cubic(_, p, q, r)) if p == q && p == r)
        );
        let near = Point::new(a.x + 1e-9, a.y);
        assert!(matches!(parts(&PathSeg::Cubic(a, near, b, b)).next(), Some(PathSeg::Cubic(p, q, ..)) if p != q));
        let draw = |cubic| rings(&square(cubic), synth(0.0, 1.0 / 32.0), &upright(size));
        let (want, got) = (draw(false), draw(true));
        for c in v {
            for i in 0..400 {
                let q = Point::new(c.x * size + f64::from(i % 20) - 9.6, -c.y * size + f64::from(i / 20) - 9.6);
                let near = want.0.iter().map(|ring| distance(ring, q)).fold(f64::MAX, f64::min);
                assert!(near < 0.4 || (want.winding(q) != 0) == (got.winding(q) != 0), "{k} {q:?}");
            }
        }
    }
}

/// 縦に並ぶ字の 3 次曲線で、広げた曲線のずれと縦の丸めが重なっても、点は型の箱を出ない（箱は曲線そのものの箱から作る）。
#[test]
fn bold_points_stay_in_the_frame_of_the_curve() {
    let p = |x: f64, y: f64| Point::new(x / 100.0, y / 100.0);
    let c = [p(-13321.0, -11439.0), p(-148.0, -21333.0), p(7887.0, -3221.0), p(1192.0, 4534.0)];
    let b = budget();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    let mut w = PathWriter::new(&mut verbs, &mut coords);
    w.move_to(c[0]).unwrap();
    w.cubic_to(c[1], c[2], c[3]).unwrap();
    w.close().unwrap();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut bounds = Rect::EMPTY;
    (0..=20_000).for_each(|i| bounds.add(cubic_at(c[0], c[1], c[2], c[3], f64::from(i) / 20_000.0)));
    let mut most = f64::MIN;
    for k in 0..800 {
        let size = 0.02 + f64::from(k) * 0.0001;
        let l = Transform { a: 0.0, b: size, c: size, d: 0.0, e: 0.0, f: 0.0 };
        let bold = Synth { slant: 0, bold: 2731 };
        let shape = GlyphShape::new(&b, path, bold, &l).unwrap();
        let f = fill_frame(&l, &bounds, bold);
        let mut out = Rings::default();
        shape.draw(&b, None, &mut out).unwrap();
        for q in out.0.iter().flatten() {
            most = [q.x - f.x1, f.x0 - q.x, q.y - f.y1, f.y0 - q.y].into_iter().fold(most, f64::max);
        }
    }
    // 余白が要る例なので、箱の余白に入る
    assert!(most <= 0.0 && most > -0.75, "{most}");
}

/// でたらめな曲線の、太字と線（角は丸と切り落とし：余白だけが頼り）の点は、曲線そのものの箱から作った型の箱を出ない。
#[test]
fn random_wide_points_stay_in_the_frame() {
    let mut r = ChaCha::from_u64(0x6d61_7267);
    let mut most = [f64::MIN; 2];
    for k in 0..12_000u32 {
        let mut p = || Point::new(r.unit_f64() * 1.4 - 0.2, r.unit_f64() * 1.4 - 0.2);
        let (c, quad) = ([p(), p(), p(), p()], k % 2 == 0);
        let b = budget();
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        let mut w = PathWriter::new(&mut verbs, &mut coords);
        w.move_to(c[0]).unwrap();
        if quad {
            w.quad_to(c[1], c[2]).unwrap()
        } else {
            w.cubic_to(c[1], c[2], c[3]).unwrap()
        }
        w.close().unwrap();
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let mut bounds = Rect::EMPTY;
        for i in 0..=400 {
            let t = f64::from(i) / 400.0;
            bounds.add(if quad { quad_at(c[0], c[1], c[2], t) } else { cubic_at(c[0], c[1], c[2], c[3], t) });
        }
        let size = [3.0, 16.0, 60.0, 256.0][k as usize / 2 % 4];
        let (sin, cos) = (f64::from(k % 7) * 0.3).sin_cos();
        let l = Transform { a: size * cos, b: size * sin, c: size * sin, d: -size * cos, e: 0.0, f: 0.0 };
        for (side, half) in [(0, 0.02), (1, [0.005, 0.05, 0.4][k as usize % 3])] {
            let (shape, f) = if side == 0 {
                let bold = synth(0.0, half * 2.0);
                (GlyphShape::new(&b, path, bold, &l).unwrap(), fill_frame(&l, &bounds, bold))
            } else {
                let (join, by) = (if k % 4 < 2 { Join::Round } else { Join::Bevel }, half * size);
                let f = frame_of(&l, &bounds, 0.0);
                let f = Rect { x0: f.x0 - by, y0: f.y0 - by, x1: f.x1 + by, y1: f.y1 + by };
                (GlyphShape::stroke(&b, path, PLAIN, &l, (half, join, 4.0)).unwrap(), f)
            };
            let mut out = Rings::default();
            shape.draw(&b, None, &mut out).unwrap();
            for q in out.0.iter().flatten() {
                let off = [q.x - f.x1, f.x0 - q.x, q.y - f.y1, f.y0 - q.y].into_iter().fold(f64::MIN, f64::max);
                assert!(off <= 0.0, "{k} {side} {off} {c:?} {l:?}");
                most[side] = off.max(most[side]);
            }
        }
    }
    // 余白をどこまで使うか（いちばん出る所でも、余白の半分は残る）
    assert!(most[1] > -0.95 && most.iter().all(|&m| m < -0.5), "{most:?}");
}

/// とても大きな字形の曲線は、決まった深さまで割る。
#[test]
fn huge_curves_split_down_to_the_depth_limit() {
    for (height, want) in [(900.0, 1024), (40.0, 256), (9_000.0, 1024)] {
        let build = |w: &mut PathWriter<'_, '_>| {
            w.move_to(Point::new(0.0, 0.0)).unwrap();
            w.quad_to(Point::new(1.0, height), Point::new(2.0, 0.0)).unwrap();
            w.close().unwrap();
        };
        assert_eq!(rings(&build, PLAIN, &upright(256.0)).0[0].len(), want + 1, "{height}");
    }
}

/// 閉じたあとの暗黙の移動も、輪郭の区切り。
#[test]
fn an_implicit_move_starts_a_new_contour() {
    let build = |w: &mut PathWriter<'_, '_>| {
        square(w, 0.0, 0.0, 0.5, true);
        w.move_implicit().unwrap();
        w.line_to(Point::new(-0.5, 0.0)).unwrap();
        w.line_to(Point::new(-0.5, -0.5)).unwrap();
        w.close().unwrap();
    };
    assert_eq!(rings(&build, PLAIN, &upright(EM)).0.len(), 2);
    assert_eq!(rings(&build, synth(0.0, 0.04), &upright(EM)).0.len() as u32, 2 * (OUTER + INNER));
}

/// 払いは仕事の前：手間の上限をどこに置いても、足りなければ止まり、足りれば終わる。太字の塗る側を決める分も払う。
#[test]
fn shapes_stop_at_the_work_limit() {
    let make = |b: &Budget<'_>, bold: f64| -> Result<(u64, u64), Error> {
        let free = budget();
        let (mut verbs, mut coords) = (MVec::new(&free), MVec::new(&free));
        let mut w = PathWriter::new(&mut verbs, &mut coords);
        circle(&mut w, (0.4, 0.4), 0.35, true);
        square(&mut w, 0.3, 0.3, 0.2, false);
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let shape = GlyphShape::new(b, path, synth(0.0, bold), &upright(EM))?;
        // 太字だけ、塗る側を決める分を払う
        assert_eq!(b.work(), if bold > 0.0 { path.segments().count() as u64 * cost::GLYPH_AREA } else { 0 });
        shape.draw(b, None, &mut Rings::default())?;
        Ok((b.work(), path.segments().count() as u64))
    };
    for bold in [0.0, 0.04] {
        let (total, segments) = make(&budget(), bold).unwrap();
        assert!(total > segments * (cost::OP_STEP + cost::FLATTEN_POINT));
        for limit in (0..total).step_by(13).chain([total - 1]) {
            assert!(make(&Budget::new(Stage::Plan, limit, u64::MAX, &Never), bold).is_err(), "{bold} {limit}");
        }
        assert!(make(&Budget::new(Stage::Plan, total, u64::MAX, &Never), bold).is_ok());
    }
}

/// 太らせた 3 次曲線の点のビット（D1。FNV-1a）。広げ方の場合分けは、どれを通っても許しの内に収まるので、点の値で見張る。
#[test]
fn widened_cubics_have_the_pinned_bits() {
    let mut r = ChaCha::from_u64(0x3363_7562);
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for k in 0..6_000 {
        let size = [16.0, 60.0, 256.0][k % 3];
        let mut p = || Point::new(r.unit_f64() * 1.4 - 0.2, r.unit_f64() * 1.4 - 0.2);
        let c = [p(), p(), p(), p()];
        let build = |w: &mut PathWriter<'_, '_>| {
            w.move_to(c[0]).unwrap();
            w.cubic_to(c[1], c[2], c[3]).unwrap();
            w.close().unwrap();
        };
        for q in rings(&build, synth(0.0, 0.04), &upright(size)).0.iter().flatten() {
            for b in q.x.to_bits().to_le_bytes().into_iter().chain(q.y.to_bits().to_le_bytes()) {
                h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
        }
    }
    assert_eq!(format!("{h:016x}"), "bcc737fdf9202de3");
}

/// 手間の内訳：区間・曲線・点ごとに払う（式は `cost`）。
#[test]
fn shapes_pay_for_every_step() {
    let build = |w: &mut PathWriter<'_, '_>| {
        // 移動・線・2 次・閉じる線
        w.move_to(Point::new(0.1, 0.1)).unwrap();
        w.line_to(Point::new(0.7, 0.1)).unwrap();
        w.quad_to(Point::new(0.7, 0.6), Point::new(0.2, 0.6)).unwrap();
        w.close().unwrap();
    };
    for bold in [0.0, 0.04] {
        let b = budget();
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        build(&mut PathWriter::new(&mut verbs, &mut coords));
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let shape = GlyphShape::new(&b, path, synth(0.0, bold), &upright(EM)).unwrap();
        let (start, mut out) = (b.work(), Rings::default());
        shape.draw(&b, None, &mut out).unwrap();
        let points = (out.count() + out.0.len() as u64) * cost::FLATTEN_POINT;
        let want = if bold == 0.0 {
            4 * cost::OP_STEP + cost::FLATTEN_CURVE
        } else {
            // 命令 4 つを数え、輪ごとに、区間（移動を除く）3 つの向きと、2 次の全体の試しと、2 つの部分
            let ring = 3 * cost::JOIN_TANGENT + 3 * cost::GLYPH_WIDEN + 2 * cost::FLATTEN_CURVE;
            let forward = u64::from(OUTER) * (4 * cost::OP_STEP + ring);
            // 逆向きの輪の、始点に入る向き（移動と、初めの区間を見る）
            let entry = 2 * cost::OP_STEP;
            4 * cost::OP_STEP + forward + entry + u64::from(INNER) * (3 * cost::OP_STEP + ring)
        };
        assert_eq!(b.work() - start, want + points, "{bold}");
    }
}

/// 点を置かずに飛ばす弦も、点 1 つの手間を払う。
#[test]
fn skipped_chords_pay_too() {
    let b = budget();
    // 行って戻る先が、始めの半分の 3 本目の弦の真ん中：輪ごとに 1 本を飛ばす
    let coords = [0.3, 0.3, 0.37, 0.3, 0.28, 0.3, 0.3, 0.7];
    let path = PathRef { verbs: &[MOVE, QUAD, LINE, CLOSE], coords: &coords };
    let shape = GlyphShape::new(&b, path, synth(0.0, 1.0 / 32.0), &upright(256.0)).unwrap();
    let (start, mut out) = (b.work(), Rings::default());
    shape.draw(&b, None, &mut out).unwrap();
    let points = (out.count() + out.0.len() as u64) * cost::FLATTEN_POINT;
    let ring = 3 * cost::JOIN_TANGENT + 3 * cost::GLYPH_WIDEN;
    let forward = u64::from(OUTER) * (4 * cost::OP_STEP + ring);
    let paid = 4 * cost::OP_STEP + forward + 2 * cost::OP_STEP + u64::from(INNER) * (3 * cost::OP_STEP + ring);
    assert_eq!(b.work() - start - points - paid, u64::from(OUTER + INNER) * cost::FLATTEN_POINT);
}

/// 半分の中で S の字に曲がる 3 次は、端の向きが揃っていても、まっすぐとみなさない（外の輪は曲線のすぐ横を通る）。
#[test]
fn an_s_shaped_half_is_not_straight() {
    let p = Point::new;
    let seg = PathSeg::Cubic(p(0.0, 0.0), p(0.2, 0.0), p(0.6, 0.6), p(1.0, -0.6));
    let build = |w: &mut PathWriter<'_, '_>| {
        w.move_to(p(0.0, 0.0)).unwrap();
        w.cubic_to(p(0.2, 0.0), p(0.6, 0.6), p(1.0, -0.6)).unwrap();
        w.close().unwrap();
    };
    let r = rings(&build, Synth { slant: 0, bold: 1_311 }, &upright(256.0));
    for i in 0..=400 {
        let q = point_at(&seg, f64::from(i) / 400.0);
        // 太さの半分は 2.56 画素
        let d = distance(&r.0[0], p(q.x * 256.0, -q.y * 256.0));
        assert!(d < 2.56 + 0.4, "{i} {d}");
    }
}

/// 命令と座標がでたらめな輪郭（弧・知らない命令・移動や閉じる命令のない列・数の食い違い・有限でない数）でも、落ちず、渡した点と輪の
/// 分は払っている。
#[test]
fn raw_outlines_are_survived() {
    let mut r = ChaCha::from_u64(0x7261_7770);
    for k in 0..20_000 {
        let verbs: Vec<u8> = (0..r.below(9))
            .map(|_| [MOVE, LINE, QUAD, CUBIC, ARC, CLOSE, MOVE_IMPLICIT, 200][r.below(8) as usize])
            .collect();
        let want: usize = verbs.iter().map(|&v| coords_of(v)).sum();
        let len = if k % 4 == 0 { r.below(60) as usize } else { want };
        let mut number = || match r.below(if k % 3 == 0 { 24 } else { 8 }) {
            0..=15 => (r.unit_f64() * 1000.0).floor() / 1000.0,
            16 => 0.0,
            17 => f64::NAN,
            18 => f64::INFINITY,
            19 => f64::NEG_INFINITY,
            20 => f64::MIN_POSITIVE / 8.0,
            21 => 1e300,
            _ => -1e9 * r.unit_f64(),
        };
        let coords: Vec<f64> = (0..len).map(|_| number()).collect();
        let l = if k % 5 == 0 {
            Transform { a: number(), b: number(), c: number(), d: number(), e: 0.0, f: 0.0 }
        } else {
            upright(40.0)
        };
        let s = [PLAIN, synth(0.25, 0.04), Synth { slant: i32::MIN, bold: i32::MAX }][k / 3 % 3];
        let b = budget();
        let shape = GlyphShape::new(&b, PathRef { verbs: &verbs, coords: &coords }, s, &l).unwrap();
        let (start, mut out) = (b.work(), Count::default());
        shape.draw(&b, if k % 2 == 0 { None } else { Some(Point::new(0.3, 7.0)) }, &mut out).unwrap();
        let paid = b.work() - start;
        assert!((out.loops + out.points) * cost::FLATTEN_POINT <= paid, "{verbs:?} {coords:?} {l:?}");
        // 曲線 1 本は輪ごとに 2 つに分け、1 つあたり弦 1,024 本まで
        assert!(paid <= verbs.len() as u64 * 5 * 2 * 1_024 * 5 * cost::FLATTEN_POINT, "{verbs:?} {coords:?} {l:?}");
    }
}

/// 輪と点の数だけを数える口（始まりのない点も受ける）。
#[derive(Default)]
struct Count {
    loops: u64,
    points: u64,
}

impl LoopSink for Count {
    fn begin(&mut self) -> Result<(), Error> {
        self.loops += 1;
        Ok(())
    }

    fn point(&mut self, _: Point) -> Result<(), Error> {
        self.points += 1;
        Ok(())
    }
}

/// 字形の輪郭に来ないはずの弧は、終わりの点への線として扱う。
#[test]
fn arcs_become_lines() {
    let b = budget();
    let coords = [0.1, 0.1, 0.4, 0.4, 0.3, 0.0, 0.0, 0.3, 0.2, 1.4, 0.7, 0.6, 0.2, 0.7];
    let arc = PathRef { verbs: &[MOVE, ARC, LINE, CLOSE], coords: &coords };
    let Some(PathSeg::ArcTo(_, to)) = arc.segments().nth(1) else { panic!("弧でない") };
    let coords = [0.1, 0.1, to.end.x, to.end.y, 0.2, 0.7];
    let line = PathRef { verbs: &[MOVE, LINE, LINE, CLOSE], coords: &coords };
    for s in [PLAIN, synth(0.0, 0.04)] {
        let [x, y] = [arc, line].map(|path| {
            let mut out = Rings::default();
            GlyphShape::new(&b, path, s, &upright(40.0)).unwrap().draw(&b, None, &mut out).unwrap();
            out
        });
        assert_eq!(x, y);
    }
}

/// 寄せない字の曲線の割り方：曲がる角度（度）と、制御点までの長さ 2 つ（em の 1/1000）で決まる曲線を、進む向きの左と右へ広げたときの、
/// 2 次（Q）と線（L）の並び。どれも Chrome 159 で 9,000 px の字に描いて測ったもの。
#[test]
fn free_curves_split_where_chrome_does() {
    type Case = (f64, f64, f64, &'static str, &'static str);
    let cases: &[Case] = &[
        // ちょうど 90° は割らない
        (90.0, 6.0, 6.0, "Q", "Q"),
        (90.0, 20.0, 20.0, "Q", "Q"),
        (122.2, 23.3, 25.8, "QQ", "LL"),
        (67.6, 9.6, 11.5, "Q", "L"),
        (64.0, 25.8, 11.8, "Q", "Q"),
        (80.9, 48.5, 8.8, "Q", "QQQ"),
        (84.1, 9.4, 20.4, "Q", "QQ"),
        (168.8, 49.1, 33.3, "QQQQQ", "QQQQQ"),
        (159.0, 6.9, 49.9, "QQQQ", "QQQQ"),
        (168.8, 28.9, 39.0, "QQQQQ", "QQQQLQ"),
        (117.4, 20.2, 13.3, "QQ", "LQ"),
        (169.3, 8.3, 12.3, "QQQQQ", "LQQQL"),
        (112.4, 14.8, 29.0, "QQ", "QQ"),
        (166.5, 43.5, 22.5, "QQQQQ", "QQQQL"),
        (110.4, 12.7, 16.1, "QQ", "QL"),
        (150.4, 44.6, 47.8, "QQ", "QQQQ"),
        (117.3, 25.1, 10.9, "QQQ", "QQQ"),
        (127.6, 4.7, 30.0, "QQQQ", "QQLQ"),
        (57.3, 21.0, 8.0, "Q", "QL"),
        (166.2, 31.9, 30.7, "QQQ", "QLQQQ"),
        (112.9, 10.5, 44.0, "QQQ", "QLQ"),
        (168.2, 23.2, 29.1, "QQQQQ", "QQQQQQ"),
        (140.9, 26.6, 51.1, "QQQ", "LQQ"),
        (118.5, 34.8, 50.2, "QQ", "QQQ"),
        (135.0, 10.8, 16.2, "QQQ", "QQL"),
        (166.5, 24.9, 25.9, "QQQ", "QQQQ"),
        (55.8, 7.9, 28.5, "Q", "LQ"),
        (150.0, 10.0, 10.0, "QQ", "LQQL"),
        (150.0, 20.0, 60.0, "QQQ", "QQLQ"),
        (150.0, 30.0, 90.0, "QQQ", "LQQQQ"),
        (150.0, 60.0, 20.0, "QQQ", "QLQQ"),
        // 終わりの側が短い曲線は、端の間が 1/256 em を超えても、互いの接線に近ければ線
        (60.3, 13.2, 4.9, "Q", "L"),
        (87.5, 18.5, 11.6, "Q", "L"),
        (56.057, 13.0, 3.826, "Q", "L"),
        (56.057, 14.0, 3.826, "Q", "QQ"),
        (67.3, 15.2, 6.3, "Q", "QQ"),
        (82.0, 18.0, 9.0, "Q", "QQ"),
        // 真ん中の点が、広げた 2 次の端の近くに当たる曲線は、小さいずれでも割る
        (90.0, 5.0 / 2.048, 13.0 / 2.048, "Q", "Q"),
        (90.0, 5.0 / 2.048, 14.0 / 2.048, "Q", "QL"),
        (90.0, 100.0 / 2.048, 40.0 / 2.048, "Q", "Q"),
        (90.0, 100.0 / 2.048, 37.0 / 2.048, "Q", "QL"),
        (87.9, 17.5, 35.0, "Q", "LQ"),
        (88.4, 18.3, 35.7, "Q", "Q"),
        // 90° を超えて曲がっても、接線が片側でしか交わらず、両端が互いの接線に近ければ、割らずに線
        (104.75, 19.32, 20.65, "QQ", "L"),
        (91.14, 17.5, 14.85, "QQ", "L"),
        (98.41, 16.93, 21.11, "QQ", "L"),
        (138.5, 46.03, 38.62, "QQ", "L"),
        // 接線がどちらも同じ側で交わるか、片方でも離れれば、割る
        (108.92, 22.22, 22.71, "QQ", "LL"),
        (98.41, 13.3, 18.58, "QQ", "QL"),
        (108.56, 26.56, 20.32, "QQ", "QL"),
        // 終わりの点が、始めの接線の後ろへ来る（直線までの距離なら近い）ときは、割る
        (121.1, 24.3, 31.3, "QQ", "QQQ"),
        (163.2, 22.6, 14.3, "QQQQ", "QLQQL"),
        (38.6, 11.6, 3.0, "Q", "QQ"),
        (26.2, 3.1, 11.1, "Q", "LQ"),
        // 線のずれが、許しをわずかに（1 割まで）超える
        (94.1, 18.6, 12.8, "QQ", "QQ"),
        (54.8, 4.0, 39.1, "Q", "QQQ"),
        (139.2, 17.1, 23.8, "QQQ", "LQQQ"),
        // 2 次の真ん中のずれが、許しをわずかに（1 割まで）超える
        (72.1, 9.0, 4.3, "Q", "LQ"),
        (79.6, 5.6, 10.9, "Q", "QL"),
        (90.7, 10.4, 40.2, "QQ", "QLQ"),
        (158.5, 45.0, 12.7, "QQQQ", "QQQQQ"),
        // 曲がらない曲線は、長くても線 1 本
        (0.0, 19.9, 5.3, "L", "L"),
        (0.0, 30.1, 45.2, "L", "L"),
    ];
    for &(turn, r1, r2, outer, inner) in cases {
        for (h, want) in [(1.0, outer), (-1.0, inner)] {
            assert_eq!(free_pieces(turn, (r1, r2), h, false), want, "{turn} {r1} {r2} {h}");
            // 輪郭を逆向きにたどる側の輪でも、割る所は同じ
            let back: String = free_pieces(turn, (r1, r2), h, true).chars().rev().collect();
            assert_eq!(back, want, "逆向き：{turn} {r1} {r2} {h}");
        }
    }
}

/// 曲線 1 つを、寄せない字の割り方で左（`h` が正）か右へ 1/64 em 広げた並び。`back` なら、終わりの点から逆向きにたどる。
fn free_pieces(turn: f64, (r1, r2): (f64, f64), h: f64, back: bool) -> String {
    let (sin, cos) =
        if turn == 90.0 { (1.0, 0.0) } else { (math::sin(turn.to_radians()), math::cos(turn.to_radians())) };
    // 測ったときの書体の座標（1 em が 16,384）に丸める
    let p = |x: f64, y: f64| Point::new((x * 16.384).round() / 16_384.0, (y * 16.384).round() / 16_384.0);
    let (a, c, b_) = (p(250.0 - r1, 300.0), p(250.0, 300.0), p(250.0 + r2 * cos, 300.0 - r2 * sin));
    let (seg, side) = if back { (PathSeg::Quad(b_, c, a), -h) } else { (PathSeg::Quad(a, c, b_), h) };
    free_run(&seg, side / 64.0, back).0
}

/// 曲線 1 つを、寄せない字の割り方で左（`h` が正）か右へ `h` だけ広げた並びと、その点。`back` なら、輪郭を逆向きにたどる側の輪とみなす。
fn free_run(seg: &PathSeg, h: f64, back: bool) -> (String, Vec<[f64; 2]>) {
    let b = budget();
    let (u, v) = seg_tangents(seg).unwrap();
    let (u, v) = (unit(u), unit(v));
    let empty = PathRef { verbs: &[], coords: &[] };
    let shape = GlyphShape {
        free: true,
        ..GlyphShape::new(&b, empty, synth(0.0, 2.0 * h.abs()), &Transform::IDENTITY).unwrap()
    };
    assert_eq!(shape.half, h.abs());
    let pen = Side { h, join: Join::Miter, limit: 4.0, back, cover: false, first: None, last: None, trim: false };
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    let mut path = RingPath::new(&mut verbs, &mut coords);
    let mut out = Placed {
        l: Transform::IDENTITY,
        at: Point::new(0.0, 0.0),
        quarter: false,
        budget: &b,
        to: To::Path(&mut path),
        held: None,
    };
    out.begin_ring().unwrap();
    out.point(pen.off(start_point(seg), u)).unwrap();
    let last = shape.halved(&b, &pen, seg, u, &mut out).unwrap();
    assert!((last.x - v.x).abs() < 0.02 && (last.y - v.y).abs() < 0.02);
    // 終わりは、広げた終わりの点にちょうど着く
    let want = pen.off(end_point(seg), last);
    let end = coords.as_slice().last_chunk::<2>().unwrap();
    assert!((end[0] - want.x).abs() < 1e-12 && (end[1] - want.y).abs() < 1e-12);
    let kinds = verbs.as_slice()[1..].iter().map(|&v| if v == QUAD { 'Q' } else { 'L' }).collect();
    (kinds, coords.as_slice().as_chunks::<2>().0.to_vec())
}

/// 行って戻る曲線は、広げた端どうしが近くても線 1 本にしない：先まで届く。向きが逆の 2 次と、端の向きは同じで途中だけ戻る 3 次。
#[test]
fn free_curves_that_turn_back_keep_their_tips() {
    let p = Point::new;
    let there = PathSeg::Quad(p(0.0, 0.0), p(1.0, 0.0), p(0.0, 0.0));
    let loops = PathSeg::Cubic(p(0.0, 0.0), p(1.0, 0.0), p(-1.0, 0.0), p(0.01, 0.0));
    // 端の間は 1/512 em で、線にしてよい近さ（1/256 em）の内
    for h in [1.0 / 1024.0, -1.0 / 1024.0] {
        for (seg, low, high) in [(there, 0.0, 0.5), (loops, -0.28, 0.28)] {
            let (kinds, pts) = free_run(&seg, h, false);
            let of = |f: fn(f64, f64) -> f64| pts.iter().map(|q| q[0]).fold(0.0, f);
            let (least, most) = (of(f64::min), of(f64::max));
            assert!(least <= low && most >= high, "{seg:?} {h}：{kinds} {least} {most}");
        }
    }
}

/// 端の向きが同じで、横へずれるだけの曲線は、端の間が 1/256 em までなら線 1 本、超えれば割る。
#[test]
fn short_free_curves_are_one_line() {
    let of = |k: f64| {
        let p = |x: f64, y: f64| Point::new(x * k, y * k);
        free_run(&PathSeg::Cubic(p(0.0, 0.0), p(1.0, 0.0), p(1.0, 2.0), p(2.0, 2.0)), 1.0 / 64.0, false).0
    };
    assert_eq!(of(0.001), "L");
    assert!(of(0.004).len() > 1, "{}", of(0.004));
}

/// 1 本の輪で描く「凸」は、輪郭が 1 つで、曲がりの向きがそろい、1 周だけ回るもの。軸に平行な長方形は箱が付く。
#[test]
fn only_one_convex_ring_is_convex() {
    // 多角形の頂点の並び
    type Ring<'a> = &'a [(f64, f64)];
    let turn = |k: usize| {
        let t = (90.0 + 144.0 * k as f64).to_radians();
        (t.cos(), t.sin())
    };
    let star = [0, 1, 2, 3, 4].map(turn);
    let cases: [(&str, &[Ring<'_>], [bool; 2]); 7] = [
        ("長方形", &[&[(0.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)]], [true, true]),
        ("三角", &[&[(0.0, 0.0), (2.0, 0.0), (1.0, 1.0)]], [true, false]),
        ("へこみ", &[&[(0.0, 0.0), (2.0, 0.0), (0.5, 0.5), (0.0, 2.0)]], [false; 2]),
        ("行って戻る線", &[&[(0.0, 0.0), (2.0, 0.0)]], [false; 2]),
        ("行き過ぎて戻る角", &[&[(0.0, 0.0), (3.0, 0.0), (2.0, 0.0), (2.0, 1.0), (0.0, 1.0)]], [false; 2]),
        ("2 周の星", &[&star], [false; 2]),
        (
            "2 つの長方形",
            &[&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)], &[(3.0, 0.0), (4.0, 0.0), (4.0, 1.0), (3.0, 1.0)]],
            [false; 2],
        ),
    ];
    for (name, contours, [convex, flat]) in cases {
        let b = budget();
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        let mut w = PathWriter::new(&mut verbs, &mut coords);
        contours.iter().for_each(|c| polygon(&mut w, c));
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let shape = GlyphShape::new(&b, path, synth(0.0, 1.0 / 32.0), &Transform::IDENTITY).unwrap();
        let got = shape.convex_box(&b).unwrap();
        assert_eq!([got.is_some(), got.flatten().is_some()], [convex, flat], "{name}");
    }
}

/// 丸い角の割り方は、Chrome で測ったとおり：90° の角は太さ 8.24・32.97 px で 1 → 2 → 4 本、60° は 48.3 px で 2 本。90° を超える角は、輪郭の
/// 進む向きの始めから 90° で切る（逆向きにたどっても同じ所）。
#[test]
fn round_corners_split_where_chrome_does() {
    // `deg` 度の角を、太さ `width` px で回る弧の、2 次の終わりごとの、始めから回った角度（四捨五入）。1 em は 100 px
    let ends = |deg: f64, width: f64, side: f64, back: bool| {
        let b = budget();
        let h = width / 200.0 * side;
        let pen = Side { h, join: Join::Round, limit: 4.0, back, cover: false, first: None, last: None, trim: false };
        let to = |turn: f64| {
            let turn = (-turn * side).to_radians();
            Point::new(math::cos(turn), math::sin(turn))
        };
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        let mut path = RingPath::new(&mut verbs, &mut coords);
        let l = Transform { a: 100.0, d: -100.0, ..Transform::IDENTITY };
        let mut out =
            Placed { l, at: Point::new(0.0, 0.0), quarter: false, budget: &b, to: To::Path(&mut path), held: None };
        let p = Point::new(0.0, 0.0);
        out.begin_ring().unwrap();
        out.point(pen.off(p, to(0.0))).unwrap();
        pen.round_corner(p, to(0.0), to(deg), &mut out).unwrap();
        assert!(verbs.as_slice()[1..].iter().all(|&v| v == QUAD));
        let quads = coords.as_slice()[2..].chunks(4);
        quads
            .map(|q| {
                // 終わりの点は、頂点から太さの半分の所にある
                assert!((q[2] * q[2] + q[3] * q[3] - width * width / 4.0).abs() < 1e-9 * width * width);
                // 始めの点は、頂点の左（`side` が負なら右）＝描く座標の真上（真下）
                let (sin, cos) = (q[2] * side, -q[3] * side);
                (math::atan2(sin, cos).to_degrees() * side).round() as i32
            })
            .collect::<Vec<_>>()
    };
    for side in [1.0, -1.0] {
        for back in [false, true] {
            let of = |deg: f64, width: f64| ends(deg, width, side, back);
            assert_eq!((of(90.0, 8.2), of(90.0, 8.3)), (vec![90], vec![45, 90]));
            assert_eq!((of(90.0, 32.8).len(), of(90.0, 33.0).len()), (2, 4));
            assert_eq!((of(60.0, 47.0), of(60.0, 49.0)), (vec![60], vec![30, 60]));
            assert_eq!(of(45.0, 90.0), [45]);
            assert_eq!(of(120.0, 8.0), if back { [30, 120] } else { [90, 120] });
            assert_eq!(of(120.0, 20.0), if back { [30, 75, 120] } else { [45, 90, 120] });
            // 行って戻る角
            assert_eq!(of(180.0, 8.0), [90, 180]);
            // どんなに太くても 32 本ずつまで
            assert_eq!(of(90.0, 1e9).len(), 32);
        }
    }
}
