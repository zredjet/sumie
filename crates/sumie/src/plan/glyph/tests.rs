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

/// 組み立てた輪郭の型を作り、輪と、上限（輪・点・手間）を返す。実際が上限の内にあることも確かめる。
fn rings(build: &dyn Fn(&mut PathWriter<'_, '_>), s: Synth, l: &Transform, phase: GlyphPhase) -> (Rings, [u64; 3]) {
    let b = budget();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    build(&mut PathWriter::new(&mut verbs, &mut coords));
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let shape = GlyphShape::new(&b, path, s, l).unwrap();
    let mut out = Rings::default();
    let start = b.work();
    shape.draw(&b, phase, &mut out).unwrap();
    let work = b.work() - start;
    assert!(out.0.len() as u64 <= shape.loops, "輪 {} > {}", out.0.len(), shape.loops);
    assert!(out.count() <= shape.points, "点 {} > {}", out.count(), shape.points);
    assert!(work <= shape.work, "手間 {work} > {}", shape.work);
    let mut bounds = Rect::EMPTY;
    for v in path.segments() {
        match v {
            PathSeg::Move(a) => bounds.add(a),
            PathSeg::Line(a, b) | PathSeg::Close(a, b) => [a, b].iter().for_each(|&p| bounds.add(p)),
            PathSeg::Quad(a, b, c) => [a, b, c].iter().for_each(|&p| bounds.add(p)),
            PathSeg::Cubic(a, b, c, d) => [a, b, c, d].iter().for_each(|&p| bounds.add(p)),
            PathSeg::ArcTo(..) => panic!("弧はない"),
        }
    }
    let f = shape.frame(&bounds);
    for p in out.0.iter().flatten() {
        assert!(p.x.is_finite() && p.y.is_finite());
        assert!(f.x0 <= p.x && p.x <= f.x1 && f.y0 <= p.y && p.y <= f.y1, "点 {p:?} が箱 {f:?} の外");
    }
    (out, [shape.loops, shape.points, shape.work])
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

const NONE: GlyphPhase = GlyphPhase { x: 0, y: 0 };
const PLAIN: Synth = Synth { slant: 0, bold: 0 };

// ---- 寄せ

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
        assert_eq!(Grid::of(&l), Some(want), "{l:?}");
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
        assert_eq!(Grid::of(&l).is_some(), want, "{l:?}");
    }
}

#[test]
fn positions_round_to_quarters_and_wholes() {
    let f = Rect { x0: -5.0, y0: -20.0, x1: 20.0, y1: 5.0 };
    let place = |g: Grid, x: f64, y: f64| {
        let p = g.place_glyph(Point::new(x, y), &f).unwrap();
        (p.dx, p.phase.x, p.dy, p.phase.y)
    };
    for (x, y, want) in [
        (10.0, 20.0, (10, 0, 20, 0)),
        (10.124, 20.499, (10, 0, 20, 0)),
        (10.125, 20.5, (10, 1, 21, 0)),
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
    assert!(!ok(BOX - 3.0, 0.0, &f) && !ok(3.0 - BOX, 0.0, &f) && !ok(0.0, BOX - 3.0, &f) && !ok(0.0, 3.0 - BOX, &f));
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
        let (got, _) = rings(&build, PLAIN, &l, NONE);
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
        let (r, _) = rings(&curve(d / 1000.0), PLAIN, &upright(size), NONE);
        assert_eq!(r.0[0].len(), want, "{d} {size}");
    }
}

#[test]
fn phase_only_shifts_the_shape() {
    let build = |w: &mut PathWriter<'_, '_>| {
        circle(w, (0.4, 0.4), 0.35, true);
        circle(w, (0.4, 0.4), 0.2, false);
    };
    for s in [PLAIN, synth(0.25, 0.04)] {
        let (base, bound) = rings(&build, s, &upright(EM), NONE);
        for x in 0..4u8 {
            for y in 0..4u8 {
                let (r, b) = rings(&build, s, &upright(EM), GlyphPhase { x, y });
                assert_eq!(b, bound);
                for (p, q) in r.0.iter().flatten().zip(base.0.iter().flatten()) {
                    assert_eq!((p.x, p.y), (q.x + f64::from(x) / 4.0, q.y + f64::from(y) / 4.0));
                }
                assert_eq!(r.count(), base.count());
            }
        }
    }
}

// ---- 合成

#[test]
fn slant_moves_points_before_the_transform() {
    let build = |w: &mut PathWriter<'_, '_>| square(w, 0.0, 0.0, 0.5, true);
    let (r, _) = rings(&build, synth(0.25, 0.0), &upright(100.0), NONE);
    let want = [(0.0, 0.0), (50.0, 0.0), (62.5, -50.0), (12.5, -50.0)];
    assert_eq!(r.0, [want.map(|(x, y)| Point::new(x, y)).to_vec()]);
    // 傾けてから太らせる：横の縁は太さの半分だけ上下に動く
    let (r, _) = rings(&build, synth(0.25, 0.04), &upright(100.0), NONE);
    let ys = || r.0.iter().flatten().map(|p| p.y);
    assert_eq!(ys().fold(f64::MIN, f64::max), 2.0);
    assert_eq!(ys().fold(f64::MAX, f64::min), -52.0);
}

/// 1 em を `BIG` 画素にして（縦の丸めを小さくして）太らせた字形の、塗る面積（em の 2 乗）。
fn bold_area(build: &dyn Fn(&mut PathWriter<'_, '_>), half: f64) -> f64 {
    let l = Transform { a: BIG, b: 0.0, c: 0.0, d: BIG, e: 0.0, f: 0.0 };
    rings(build, synth(0.0, 2.0 * half), &l, NONE).0.area(1.0) / (BIG * BIG)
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
            let (r, _) = rings(build, synth(0.0, 2.0 * h), &l, NONE);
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
    let (r, _) = rings(&build, synth(0.0, 1.0 / 32.0), &upright(40.0), NONE);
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
    for y in 0..4 {
        let at = GlyphPhase { x: 1, y };
        assert!(on(&rings(&round, synth(0.0, 0.03), &upright(37.3), at).0));
        assert!(!on(&rings(&round, PLAIN, &upright(37.3), at).0));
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
        let (r, _) = rings(&tri, synth(0.0, 0.04), &l, NONE);
        let tip = r.0.iter().flatten().map(|p| p.x).fold(f64::MAX, f64::min);
        let want = if sharp { -h / t.sin() } else { -h * t.sin() };
        assert!((tip - want).abs() < 1e-9, "{deg} {tip} {want}");
    }
    // 行って戻る線は、両側を覆う四角になる
    let line = |w: &mut PathWriter<'_, '_>| polygon(w, &[(0.0, 0.0), (1.0, 0.0)]);
    assert!((bold_area(&line, 0.02) - 0.04).abs() < 1e-3);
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
            let (r, _) = rings(&build, synth(0.0, 1.0 / 32.0), &upright(size), NONE);
            let (plain, _) = rings(&build, PLAIN, &upright(size), NONE);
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
            let (r, _) = rings(&teeth, synth(0.0, 2.0 * half), &l, NONE);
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
        let plain = rings(&build, PLAIN, &l, NONE).0;
        let bold = rings(&build, synth(0.0, 2.0 * half), &l, NONE).0;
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
                let (r, _) = rings(build, s, &upright(size), GlyphPhase { x: 3, y: 1 });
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
            let plain = rings(build, PLAIN, &l, NONE).0;
            let bold = rings(build, synth(0.0, 2.0 * half), &l, NONE).0;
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
        let (r, _) = rings(&build, synth(0.0, 1.0 / 24.0), &l, NONE);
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
    let plain = rings(&build, PLAIN, &upright(EM), NONE);
    for bold in [-1, -2_048, i32::MIN] {
        assert_eq!(rings(&build, Synth { slant: 0, bold }, &upright(EM), NONE), plain);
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
        let (bold, _) = rings(&build, synth(0.0, 1.0 / 32.0), &l, NONE);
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
        let (bold, _) = rings(&build, synth(0.0, 1.0 / 32.0), &l, NONE);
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
            let (bold, _) = rings(&build, synth(0.0, 1.0 / 32.0), &l, NONE);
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
        let draw = |cubic| rings(&square(cubic), synth(0.0, 1.0 / 32.0), &upright(size), NONE).0;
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

/// 縦に並ぶ字の 3 次曲線で、広げた曲線のずれと縦の丸めと位相が重なっても、点は型の箱を出ない（箱は曲線そのものの箱から作る）。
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
        let shape = GlyphShape::new(&b, path, Synth { slant: 0, bold: 2731 }, &l).unwrap();
        let f = shape.frame(&bounds);
        for y in 0..4 {
            let mut out = Rings::default();
            shape.draw(&b, GlyphPhase { x: 0, y }, &mut out).unwrap();
            for q in out.0.iter().flatten() {
                most = [q.x - f.x1, f.x0 - q.x, q.y - f.y1, f.y0 - q.y].into_iter().fold(most, f64::max);
            }
        }
    }
    // 余白が 1 画素では足りない例なので、箱の縁の近くまで来る
    assert!(most <= 0.0 && most > -0.25, "{most}");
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
        assert_eq!(rings(&build, PLAIN, &upright(256.0), NONE).0.0[0].len(), want + 1, "{height}");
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
    assert_eq!(rings(&build, PLAIN, &upright(EM), NONE).0.0.len(), 2);
    let (bold, bound) = rings(&build, synth(0.0, 0.04), &upright(EM), NONE);
    assert_eq!((bold.0.len() as u64, bound[0]), (u64::from(2 * (OUTER + INNER)), u64::from(2 * (OUTER + INNER))));
}

/// 払いは仕事の前：手間の上限をどこに置いても、足りなければ止まり、足りれば終わる。太字の塗る側を決める分も払う。
#[test]
fn shapes_stop_at_the_work_limit() {
    let make = |b: &Budget<'_>, bold: f64| -> Result<(u64, u64, u64), Error> {
        let free = budget();
        let (mut verbs, mut coords) = (MVec::new(&free), MVec::new(&free));
        let mut w = PathWriter::new(&mut verbs, &mut coords);
        circle(&mut w, (0.4, 0.4), 0.35, true);
        square(&mut w, 0.3, 0.3, 0.2, false);
        let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
        let shape = GlyphShape::new(b, path, synth(0.0, bold), &upright(EM))?;
        let made = b.work();
        shape.draw(b, NONE, &mut Rings::default())?;
        let counted = shape.work - (shape.points + shape.loops) * cost::FLATTEN_POINT;
        Ok((made - counted, path.segments().count() as u64, b.work()))
    };
    for bold in [0.0, 0.04] {
        let (area, segments, total) = make(&budget(), bold).unwrap();
        assert_eq!(area, if bold > 0.0 { segments * cost::GLYPH_AREA } else { 0 });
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
        for q in rings(&build, synth(0.0, 0.04), &upright(size), NONE).0.0.iter().flatten() {
            for b in q.x.to_bits().to_le_bytes().into_iter().chain(q.y.to_bits().to_le_bytes()) {
                h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
        }
    }
    assert_eq!(format!("{h:016x}"), "898613e4e1a77532");
}

/// 弦ごとに広げる曲線の点の数は、上限（弦 1 本に 5 つと 4 つ）に近づいても超えない。
#[test]
fn chords_come_close_to_the_point_limit() {
    let p = |x: f64, y: f64| Point::new(x / 1000.0, y / 1000.0);
    let build = |w: &mut PathWriter<'_, '_>| {
        w.move_to(p(5.0, 22.0)).unwrap();
        w.cubic_to(p(10.0, -30.0), p(7.0, -8.0), p(8.0, -11.0)).unwrap();
        w.close().unwrap();
    };
    let (r, [_, points, _]) = rings(&build, Synth { slant: 0, bold: 2_731 }, &upright(16.0), NONE);
    assert_eq!((r.count(), points), (71, 75));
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
        shape.draw(&b, NONE, &mut out).unwrap();
        let points = (out.count() + out.0.len() as u64) * cost::FLATTEN_POINT;
        let want = if bold == 0.0 {
            4 * cost::OP_STEP + cost::FLATTEN_CURVE
        } else {
            // 命令 4 つを数え、輪ごとに、区間（移動を除く）3 つの向きと、2 次の 2 つの部分
            let ring = 3 * cost::JOIN_TANGENT + 2 * (cost::GLYPH_WIDEN + cost::FLATTEN_CURVE);
            let forward = u64::from(OUTER) * (4 * cost::OP_STEP + ring);
            4 * cost::OP_STEP + forward + u64::from(INNER) * (3 * cost::OP_STEP + ring)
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
    shape.draw(&b, NONE, &mut out).unwrap();
    let points = (out.count() + out.0.len() as u64) * cost::FLATTEN_POINT;
    let ring = 3 * cost::JOIN_TANGENT + 2 * cost::GLYPH_WIDEN;
    let forward = u64::from(OUTER) * (4 * cost::OP_STEP + ring);
    let paid = 4 * cost::OP_STEP + forward + u64::from(INNER) * (3 * cost::OP_STEP + ring);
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
    let (r, _) = rings(&build, Synth { slant: 0, bold: 1_311 }, &upright(256.0), NONE);
    for i in 0..=400 {
        let q = point_at(&seg, f64::from(i) / 400.0);
        // 太さの半分は 2.56 画素
        let d = distance(&r.0[0], p(q.x * 256.0, -q.y * 256.0));
        assert!(d < 2.56 + 0.4, "{i} {d}");
    }
}

/// 命令と座標がでたらめな輪郭（弧・知らない命令・移動や閉じる命令のない列・数の食い違い・有限でない数）でも、落ちず、輪・点・手間の
/// 上限を守る。
#[test]
fn raw_outlines_stay_in_the_limits() {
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
        shape.draw(&b, GlyphPhase { x: 1, y: 2 }, &mut out).unwrap();
        assert!(out.loops <= shape.loops && out.points <= shape.points, "{verbs:?} {coords:?} {l:?}");
        assert!(b.work() - start <= shape.work, "{verbs:?} {coords:?} {l:?}");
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
            GlyphShape::new(&b, path, s, &upright(40.0)).unwrap().draw(&b, NONE, &mut out).unwrap();
            out
        });
        assert_eq!(x, y);
    }
}
