#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used
)]
//! 細い線の区間の曲線（ADR-183・ADR-184）の試験：端の決まり・conic の段と割り・弧の部分・部分パスの端の読み。

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::geom::{PathRef, PathWriter};
use crate::mem::MVec;

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn near(a: Point, b: Point, eps: f64) -> bool {
    (a.x - b.x).abs() <= eps && (a.y - b.y).abs() <= eps
}

fn assert_pts(c: &HairCurve, want: &[Point]) {
    let got = c.pts();
    assert_eq!(got.len(), want.len(), "{c:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(near(*g, *w, 1e-6), "{c:?} {want:?}");
    }
}

/// パスを書き、変形 `t` と延ばす長さ `ext` で [`HairEnds`] を歩かせた跡（`M`、描く区間は `L` と端の印 2 つ、閉じは `Z` と
/// [`HairEnds::bare_close`]）。
fn ends_trace(t: &Transform, ext: f64, f: impl FnOnce(&mut PathWriter<'_, '_>) -> Result<(), Error>) -> Vec<String> {
    let budget = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let mut verbs = MVec::new(&budget);
    let mut coords = MVec::new(&budget);
    {
        let mut w = PathWriter::new(&mut verbs, &mut coords);
        f(&mut w).unwrap();
    }
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut ends = HairEnds::new(ext);
    let mut out = Vec::new();
    let mut it = path.segments();
    while let Some(seg) = it.next() {
        match seg {
            PathSeg::Move(_) => {
                ends.begin(it.ahead(), t, &budget).unwrap();
                out.push("M".to_string());
            }
            PathSeg::Close(..) => out.push(format!("Z{}", u8::from(ends.bare_close()))),
            _ => {
                let (s, e) = ends.next();
                out.push(format!("L{}{}", u8::from(s), u8::from(e)));
            }
        }
    }
    out
}

/// 端は、端の点と違う最初（終わりは最後）の点から端の点への向きに延ばす。端の点と同じ制御点も一緒に動かす（ADR-184）。
#[test]
fn caps_follow_the_first_differing_point() {
    let mut c = HairCurve::Line([p(1.0, 2.0), p(5.0, 2.0)]);
    hair_caps(&mut c, 0.5, true, true);
    assert_pts(&c, &[p(0.5, 2.0), p(5.5, 2.0)]);
    let mut c = HairCurve::Line([p(1.0, 2.0), p(1.0, 6.0)]);
    hair_caps(&mut c, 0.5, true, false);
    assert_pts(&c, &[p(1.0, 1.5), p(1.0, 6.0)]);
    // 2 次曲線：制御点が始めの点と同じなら、向きは終わりの点から。同じ制御点も動かす
    let mut c = HairCurve::Quad([p(0.0, 0.0), p(0.0, 0.0), p(3.0, 4.0)]);
    hair_caps(&mut c, 0.5, true, false);
    assert_pts(&c, &[p(-0.3, -0.4), p(-0.3, -0.4), p(3.0, 4.0)]);
    let mut c = HairCurve::Quad([p(0.0, 0.0), p(3.0, 4.0), p(3.0, 4.0)]);
    hair_caps(&mut c, 0.5, false, true);
    assert_pts(&c, &[p(0.0, 0.0), p(3.3, 4.4), p(3.3, 4.4)]);
    // 3 次曲線：向きは制御点（接線）から。曲線の中の点は動かさない
    let mut c = HairCurve::Cubic([p(0.0, 0.0), p(0.0, 4.0), p(8.0, 4.0), p(8.0, 0.0)]);
    hair_caps(&mut c, 0.5, true, true);
    assert_pts(&c, &[p(0.0, -0.5), p(0.0, 4.0), p(8.0, 4.0), p(8.0, -0.5)]);
    // 点がみな同じ：始めは +x、終わりは −x。始めの端で動かした点は終わりの端で動かさない
    let q = p(10.3, 10.3);
    let mut c = HairCurve::Line([q, q]);
    hair_caps(&mut c, 0.5, true, true);
    assert_pts(&c, &[p(10.8, 10.3), p(9.8, 10.3)]);
    let mut c = HairCurve::Cubic([q, q, q, q]);
    hair_caps(&mut c, 0.5, true, true);
    assert_pts(&c, &[p(10.8, 10.3), p(10.8, 10.3), p(10.8, 10.3), p(9.8, 10.3)]);
    let mut c = HairCurve::Cubic([q, q, q, q]);
    hair_caps(&mut c, 0.5, false, true);
    assert_pts(&c, &[q, p(9.8, 10.3), p(9.8, 10.3), p(9.8, 10.3)]);
    // 動かした点は f32 に丸める
    let mut c = HairCurve::Line([p(0.1, 0.0), p(5.0, 0.0)]);
    hair_caps(&mut c, core::f64::consts::FRAC_PI_8, true, false);
    let x = c.start_pt().x;
    assert_eq!(x, f64::from(x as f32));
    // 延ばさない・NaN の点でも panic しない
    let mut c = HairCurve::Line([p(f64::NAN, 0.0), p(5.0, 0.0)]);
    hair_caps(&mut c, 0.5, true, true);
}

/// 弧の conic の並びは、最初の conic の始めと最後の conic の終わりだけを延ばす。
#[test]
fn caps_on_arcs_touch_only_the_outer_conics() {
    let budget = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let mut verbs = MVec::new(&budget);
    let mut coords = MVec::new(&budget);
    {
        let mut w = PathWriter::new(&mut verbs, &mut coords);
        w.move_to(p(10.0, 50.0)).unwrap();
        w.arc_to(40.0, 40.0, 0.0, true, false, p(50.0, 90.0)).unwrap();
    }
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let seg = path.segments().nth(1).unwrap();
    let plain = hair_curves(&seg, &Transform::IDENTITY, &budget).unwrap();
    assert_eq!(plain.as_slice().len(), 3);
    let mut capped = plain;
    capped.cap(0.5, true, true);
    let (a, b) = (plain.as_slice(), capped.as_slice());
    assert_eq!(a[1], b[1]);
    assert_eq!(a[0].pts()[1..], b[0].pts()[1..]);
    assert_eq!(a[2].pts()[..2], b[2].pts()[..2]);
    // 始めの点は接線（制御点からの向き）に沿って 0.5 外へ
    let (s0, s1) = (a[0].start_pt(), b[0].start_pt());
    assert!(((s1.x - s0.x).hypot(s1.y - s0.y) - 0.5).abs() < 1e-5, "{s0:?} {s1:?}");
    let d = direction(a[0].pts()[1], s0).unwrap();
    assert!(near(s1, p(s0.x + d.x * 0.5, s0.y + d.y * 0.5), 1e-5));
    let (e0, e1) = (a[2].end_pt(), b[2].end_pt());
    assert!(((e1.x - e0.x).hypot(e1.y - e0.y) - 0.5).abs() < 1e-5, "{e0:?} {e1:?}");
}

/// conic の段：誤差の見積もり `|w − 1| / (4(1 + w)) × |P0 − 2P1 + P2|` が 0.25 以下になるまで 4 で割る回数（5 まで）。
#[test]
fn conic_levels() {
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let quarter = |r: f64| [p(r, 0.0), p(r, r), p(0.0, r)];
    assert_eq!(hair_conic_level(&quarter(100.0), 1.0), 0);
    // 半径 4 の 4 分の 1 の円：0.0607 × 4 ≈ 0.243 ≤ 0.25
    assert_eq!(hair_conic_level(&quarter(4.0), w), 0);
    assert_eq!(hair_conic_level(&quarter(4.2), w), 1);
    // 半径 100：6.07 → 1.52 → 0.38 → 0.095
    assert_eq!(hair_conic_level(&quarter(100.0), w), 3);
    assert_eq!(hair_conic_level(&quarter(1e9), w), HAIR_CONIC_LEVEL);
    assert_eq!(hair_conic_level(&[p(f64::NAN, 0.0), p(1.0, 1.0), p(0.0, 1.0)], w), HAIR_CONIC_LEVEL);
    assert_eq!(hair_conic_level(&quarter(1e300), w), HAIR_CONIC_LEVEL);
}

/// conic を割る木：節は `2^(段 + 1) − 1`、葉は `2^段` で端がつながり、割った点は円の上（f32 の丸めの内）。
#[test]
fn conic_walk_chops_in_order() {
    let budget = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let w = hair_round(core::f64::consts::FRAC_1_SQRT_2);
    let ctrl = [p(100.0, 0.0), p(100.0, 100.0), p(0.0, 100.0)];
    let mut leaves = Vec::new();
    let nodes = conic_walk(ctrl, w, &budget, &mut |q| {
        leaves.push(q);
        Ok(())
    })
    .unwrap();
    assert_eq!(nodes, 15);
    assert_eq!(leaves.len(), 8);
    assert_eq!(leaves[0][0], ctrl[0]);
    assert_eq!(leaves[7][2], ctrl[2]);
    for k in 1..leaves.len() {
        assert_eq!(leaves[k - 1][2], leaves[k][0]);
        let q = leaves[k][0];
        assert!((q.x.hypot(q.y) - 100.0).abs() < 1e-3, "{q:?}");
    }
    // 角を左回りに進む
    for k in 1..leaves.len() {
        assert!(leaves[k][0].y > leaves[k - 1][0].y);
    }
    // 節ごとに払う：足りなければ止まる
    let small = Budget::new(Stage::Plan, HAIR_CONIC_NODE * 3, u64::MAX, &Never);
    assert!(conic_walk(ctrl, w, &small, &mut |_| Ok(())).is_err());
    // 1 つの葉なら節は 1
    assert_eq!(conic_walk(ctrl, 1.0, &budget, &mut |_| Ok(())).unwrap(), 1);
}

/// 弧は `⌈|Δθ| ÷ 120°⌉` 個（1〜4）の conic。制御点は両端の接線の交わる点、重みは半角の cos（f32）。
#[test]
fn arcs_become_conics() {
    let third = 2.0 * core::f64::consts::FRAC_PI_3;
    assert_eq!(arc_parts(0.0), 1);
    assert_eq!(arc_parts(0.1), 1);
    assert_eq!(arc_parts(third), 1);
    assert_eq!(arc_parts(-third * 1.0001), 2);
    assert_eq!(arc_parts(core::f64::consts::PI), 2);
    assert_eq!(arc_parts(core::f64::consts::TAU), 3);
    assert_eq!(arc_parts(1e300), HAIR_ARC_PARTS);
    assert_eq!(arc_parts(f64::NAN), HAIR_ARC_PARTS);
    let budget = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let mut verbs = MVec::new(&budget);
    let mut coords = MVec::new(&budget);
    {
        let mut w = PathWriter::new(&mut verbs, &mut coords);
        w.move_to(p(38.0, 6.0)).unwrap();
        w.arc_to(4.0, 4.0, 0.0, false, true, p(42.0, 10.0)).unwrap();
        w.move_to(p(10.0, 50.0)).unwrap();
        w.arc_to(40.0, 40.0, 0.0, true, false, p(50.0, 90.0)).unwrap();
    }
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let segs: Vec<PathSeg> = path.segments().collect();
    // 4 分の 1 の円（中心 (38, 10)）：制御点は (42, 6)
    let cs = hair_curves(&segs[1], &Transform::IDENTITY, &budget).unwrap();
    let [c] = cs.as_slice() else { panic!("{cs:?}") };
    let HairCurve::Conic([a, b, e], w) = *c else { panic!("{c:?}") };
    assert_eq!((a, e), (p(38.0, 6.0), p(42.0, 10.0)));
    assert!(near(b, p(42.0, 6.0), 1e-5), "{b:?}");
    assert_eq!(w, f64::from(core::f64::consts::FRAC_1_SQRT_2 as f32));
    // 270°：3 つの conic が端でつながり、両端は書いたとおりの点
    let t = Transform { a: 2.0, b: 0.0, c: 0.0, d: 2.0, e: 1.0, f: 0.0 };
    let cs = hair_curves(&segs[3], &t, &budget).unwrap();
    let cs = cs.as_slice();
    assert_eq!(cs.len(), 3);
    assert_eq!(cs[0].start_pt(), p(21.0, 100.0));
    assert_eq!(cs[2].end_pt(), p(101.0, 180.0));
    assert_eq!(cs[0].end_pt(), cs[1].start_pt());
    assert_eq!(cs[1].end_pt(), cs[2].start_pt());
    // 部分ごとに払う
    let small = Budget::new(Stage::Plan, HAIR_ARC_PART_WORK * 2, u64::MAX, &Never);
    assert!(hair_curves(&segs[3], &t, &small).is_err());
}

/// 部分パスの頭で先を読み、開いた部分パスと点がみな同じ閉じた部分パスだけ、最初と最後の描く区間に端を付ける。
#[test]
fn hair_ends_read_each_subpath() {
    let id = Transform::IDENTITY;
    let open = ends_trace(&id, 0.5, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.line_to(p(10.0, 0.0))?;
        w.quad_to(p(10.0, 5.0), p(10.0, 10.0))?;
        w.line_to(p(0.0, 10.0))?;
        w.move_to(p(20.0, 0.0))?;
        w.line_to(p(30.0, 0.0))
    });
    assert_eq!(open, ["M", "L10", "L00", "L01", "M", "L11"]);
    let closed = ends_trace(&id, 0.5, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.line_to(p(10.0, 0.0))?;
        w.line_to(p(10.0, 10.0))?;
        w.close()
    });
    assert_eq!(closed, ["M", "L00", "L00", "Z0"]);
    // 点がみな同じ閉じた部分パス・描く区間のない閉じ・続く閉じ（暗黙の移動）
    let same = ends_trace(&id, 0.5, |w| {
        w.move_to(p(5.0, 5.0))?;
        w.line_to(p(5.0, 5.0))?;
        w.close()?;
        w.move_to(p(7.0, 7.0))?;
        w.close()?;
        w.move_implicit()?;
        w.close()
    });
    assert_eq!(same, ["M", "L11", "Z0", "M", "Z1", "M", "Z1"]);
    // 延ばす長さが 0（butt）なら付けない
    let butt = ends_trace(&id, 0.0, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.line_to(p(10.0, 0.0))?;
        w.move_to(p(7.0, 7.0))?;
        w.close()
    });
    assert_eq!(butt, ["M", "L00", "M", "Z0"]);
    // 描く座標系で点がみな同じ（倍率 0）なら、弧のある閉じた部分パスも端を付ける
    let flat = Transform { a: 0.0, b: 0.0, c: 0.0, d: 0.0, e: 5.0, f: 5.0 };
    let squashed = ends_trace(&flat, 0.5, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.arc_to(4.0, 4.0, 0.0, false, true, p(4.0, 4.0))?;
        w.close()
    });
    assert_eq!(squashed, ["M", "L11", "Z0"]);
    let round = ends_trace(&id, 0.5, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.arc_to(4.0, 4.0, 0.0, false, true, p(4.0, 4.0))?;
        w.close()
    });
    assert_eq!(round, ["M", "L00", "Z0"]);
    // 閉じた部分パスの最初（最後）の描く区間が長さ 0 なら、その区間に始め（終わり）の端を付ける（ADR-185）
    let zfirst = ends_trace(&id, 0.5, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.line_to(p(0.0, 0.0))?;
        w.line_to(p(10.0, 0.0))?;
        w.line_to(p(10.0, 10.0))?;
        w.close()
    });
    assert_eq!(zfirst, ["M", "L10", "L00", "L00", "Z0"]);
    let zlast = ends_trace(&id, 0.5, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.line_to(p(10.0, 0.0))?;
        w.line_to(p(10.0, 10.0))?;
        w.line_to(p(10.0, 10.0))?;
        w.close()
    });
    assert_eq!(zlast, ["M", "L00", "L00", "L01", "Z0"]);
    // 描く座標系で長さ 0 になる区間も同じ（倍率で潰れる 2 次曲線）
    let squash = Transform { a: 1.0, b: 0.0, c: 0.0, d: 0.0, e: 0.0, f: 0.0 };
    let zsq = ends_trace(&squash, 0.5, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.quad_to(p(0.0, 5.0), p(0.0, 9.0))?;
        w.line_to(p(10.0, 0.0))?;
        w.line_to(p(20.0, 10.0))?;
        w.close()
    });
    assert_eq!(zsq, ["M", "L10", "L00", "L00", "Z0"]);
    // 延ばさない（butt）なら付けない
    let zbutt = ends_trace(&id, 0.0, |w| {
        w.move_to(p(0.0, 0.0))?;
        w.line_to(p(0.0, 0.0))?;
        w.line_to(p(10.0, 0.0))?;
        w.close()
    });
    assert_eq!(zbutt, ["M", "L00", "L00", "Z0"]);
}

/// 3 次曲線は、素直でなければ（制御点が両端の外へ出る）曲がりの極（`B′·B″ = 0` の (0, 1) の根）で順に割る（ADR-185）。
#[test]
fn cubics_split_at_curvature_extremes() {
    let budget = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let mut ts = [0.0f64; HAIR_CUBIC_SPLITS];
    // 素直な曲線は割らない
    let nice = [p(0.0, 0.0), p(10.0, 10.0), p(20.0, 10.0), p(30.0, 0.0)];
    assert!(cubic_nice(&nice));
    assert_eq!(hair_split(&HairCurve::Cubic(nice), 1e9, &budget).unwrap().as_slice().len(), 1);
    // 2 次曲線・直線・conic はそのまま
    let q = HairCurve::Quad([p(0.0, 0.0), p(50.0, -40.0), p(10.0, 0.0)]);
    assert_eq!(hair_split(&q, 1e9, &budget).unwrap().as_slice().len(), 1);
    // 両端の外へ出る制御点：根は 0.0518・0.5・0.9483（Chrome の画素で確かめた割り方。plan/tests/hairline.rs）
    // 描く座標系の点は f32 に丸めた点（[`hair_curves`]）
    let u = [p(10.3, 100.3), p(8.3, 45.3), p(192.3, 45.3), p(190.3, 100.3)].map(hair_point);
    assert!(!cubic_nice(&u));
    assert_eq!(cubic_max_curv(&u, &mut ts), 3);
    for (got, want) in ts.iter().zip([0.0518, 0.5, 0.9483]) {
        assert!((got - want).abs() < 1e-3, "{ts:?}");
    }
    let parts = hair_split(&HairCurve::Cubic(u), 1e9, &budget).unwrap();
    let parts = parts.as_slice();
    assert_eq!(parts.len(), 4);
    // 割った曲線はつながり、両端はもとの点、新しい点は f32 に丸めた点
    assert_eq!(parts[0].pts()[0], u[0]);
    assert_eq!(parts[3].pts()[3], u[3]);
    for w in parts.windows(2) {
        assert_eq!(w[0].pts()[3], w[1].pts()[0]);
    }
    for c in parts {
        for q in c.pts() {
            assert_eq!(hair_point(*q), *q);
        }
    }
    // 割った点はもとの曲線の上（t = 0.5 の点）
    let mid = parts[1].pts()[3];
    assert!(near(mid, p(100.3, 59.05), 0.01), "{mid:?}");
    // 輪になる曲線：根は (0, 1) の内で増える
    let lp = [p(0.0, 0.0), p(30.0, 30.0), p(-10.0, 30.0), p(20.0, 0.0)];
    assert!(!cubic_nice(&lp));
    let n = cubic_max_curv(&lp, &mut ts);
    assert!((1..=3).contains(&n), "{n}");
    for i in 0..n {
        assert!(ts[i] > 0.0 && ts[i] < 1.0);
        if i > 0 {
            assert!(ts[i] > ts[i - 1]);
        }
    }
    // 点がみな同じ・NaN・巨大な座標は根を返さないか (0, 1) の内
    assert_eq!(cubic_max_curv(&[p(1.0, 1.0); 4], &mut ts), 0);
    let nan = [p(f64::NAN, 0.0), p(1.0, 1.0), p(2.0, 0.0), p(3.0, 0.0)];
    assert!(!cubic_nice(&nan));
    assert_eq!(cubic_max_curv(&nan, &mut ts), 0);
    let huge = [p(0.0, 0.0), p(-1e300, 1e300), p(1e300, 1e300), p(1.0, 0.0)];
    let n = cubic_max_curv(&huge, &mut ts);
    assert!(ts.iter().take(n).all(|&t| t > 0.0 && t < 1.0));
    // 決まった箱を広げた矩形の外の同じ側にある曲線は割らない
    let far = [p(1e12, 0.0), p(1e12 - 5.0, 9.0), p(1e12 + 50.0, 9.0), p(1e12 + 1.0, 0.0)];
    assert_eq!(hair_split(&HairCurve::Cubic(far), 10.0, &budget).unwrap().as_slice().len(), 1);
}

/// 細い線の点は点と変形の成分を f32 にして f32 で写し、3 次曲線が素直かは f32 の内積で決める（ADR-186 (2)）。手が弦に
/// 直角な曲線（内積がちょうど 0）を回すと、f64 で写して f64 の内積では負になり、f32 では 0 で素直（Chrome は割らない。
/// plan/tests/hairline.rs の画素）。
#[test]
fn rotated_cubics_decide_with_f32() {
    let budget = Budget::new(Stage::Plan, u64::MAX, u64::MAX, &Never);
    let r = 17.0f64.to_radians();
    let (c, s) = (crate::math::cos(r) * 0.7, crate::math::sin(r) * 0.7);
    let t = Transform { a: c, b: s, c: -s, d: c, e: 60.0, f: 60.0 };
    let user = [p(-50.0, -50.0), p(0.0, -100.0), p(50.0, 0.0), p(50.0, 50.0)];
    let f32map = user.map(|q| hair_map(&t, q));
    assert!(cubic_nice(&f32map));
    assert_eq!(hair_split(&HairCurve::Cubic(f32map), 1e9, &budget).unwrap().as_slice().len(), 1);
    // f64 で写して f64 の内積なら負（境に乗る入力）
    let f64map = user.map(|q| t.apply(q));
    let (p0, p1, p3) = (f64map[0], f64map[1], f64map[3]);
    let dot = (p1.x - p0.x) * (p3.x - p0.x) + (p1.y - p0.y) * (p3.y - p0.y);
    assert!(dot < 0.0, "{dot}");
    // 写した点は f32 の値で、f64 の式を丸めた点と 1 ulp ほどしか違わない。箱の外は f64 の式を丸めない
    for (a, b) in f32map.iter().zip(f64map.iter()) {
        assert_eq!(hair_point(*a), *a);
        assert!(near(*a, *b, 1e-4), "{a:?} {b:?}");
    }
    let big = hair_map(&Transform { a: 1e6, b: 0.0, c: 0.0, d: 1e6, e: 0.0, f: 0.0 }, p(0.1, 0.3));
    assert_eq!(big, Transform { a: 1e6, b: 0.0, c: 0.0, d: 1e6, e: 0.0, f: 0.0 }.apply(p(0.1, 0.3)));
    // f32 にすると有限でない点は f64 の式で
    let inf = hair_map(&Transform { a: 1e-300, b: 0.0, c: 0.0, d: 1e-300, e: 0.0, f: 0.0 }, p(1e300, 1e300));
    assert!(inf.finite());
}

/// f32 の写しが f64 の写しから [`HAIR_MAP_DEV`] を超えてずれる点は f64 で写す（ADR-188 (1)）：項が打ち消し合う点を f32 で
/// 写すと 1,000 画素ほどずれる。ずれが上限の内なら、項が大きくても f32 で写す（viewBox の原点が大きな文書を Chrome と同じに）。
#[test]
fn far_points_map_with_f32_unless_they_drift() {
    let t = Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: -8_589_934_804.0, f: -8_589_934_804.0 };
    let q = p(8_589_935_103.9, 8_589_935_104.1);
    assert_eq!(hair_map(&t, q), hair_point(t.apply(q)));
    assert!(near(hair_map(&t, q), Point::new(299.9, 300.1), 1e-5));
    let t = Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: -100_000.0, f: 0.0 };
    let q = p(100_101.43, 100.0);
    let m = hair_map(&t, q);
    assert_eq!(m, Point::new(f64::from((100_101.43f64 as f32) + (-100_000.0f32)), 100.0));
    // 項が 2¹⁷ を超える地図の形（レビューの c07）：y は f32 で 1/4 の倍に丸まる
    let t = Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: -500_000.0, f: -4_000_000.0 };
    assert_eq!(hair_map(&t, p(500_100.5, 4_000_253.9)), Point::new(100.5, 254.0));
    let mut r = 0x2545_f491_4f6c_dd1du64;
    let mut f32_path = 0;
    for _ in 0..20000 {
        let mut next = || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            (r >> 11) as f64 / (1u64 << 53) as f64
        };
        let s = 4_000_000.0;
        let (a, b, c, d) = (next() * 4.0 - 2.0, next() * 4.0 - 2.0, next() * 4.0 - 2.0, next() * 4.0 - 2.0);
        let q = p((next() * 2.0 - 1.0) * s, (next() * 2.0 - 1.0) * s);
        // 写した点がキャンバスの近くに来るように平行移動を選ぶ（f32 の道を通る）
        let (u, v) = (next() * 2000.0 - 1000.0, next() * 2000.0 - 1000.0);
        let t = Transform { a, b, c, d, e: u - (a * q.x + c * q.y), f: v - (b * q.x + d * q.y) };
        let (m, f) = (hair_map(&t, q), t.apply(q));
        assert!((m.x - f.x).abs() <= HAIR_MAP_DEV && (m.y - f.y).abs() <= HAIR_MAP_DEV, "{t:?} {q:?} {m:?} {f:?}");
        if m != hair_point(f) {
            f32_path += 1;
        }
    }
    assert!(f32_path > 1000, "{f32_path}");
}
