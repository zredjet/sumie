//! 弧長の試験：答えの分かる形・別の求め方（導関数の大きさの積分）との突き合わせ・端の値・手間と確保・ビット単位の値。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::chacha::ChaCha;
use sumie_testkit::{mutate, stack};

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::cancel::{Cancel, Never};
use crate::error::Stage;
use crate::geom::{self, CLOSE, PathWriter};
use crate::values::path::path_data;

const ID: Transform = Transform::IDENTITY;

fn free() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

/// 命令と座標。
#[derive(Clone)]
struct Data(Vec<u8>, Vec<f64>);

impl Data {
    fn path(&self) -> PathRef<'_> {
        PathRef { verbs: &self.0, coords: &self.1 }
    }

    fn curves(&self) -> u64 {
        self.0.iter().filter(|v| matches!(**v, QUAD | CUBIC | ARC)).count() as u64
    }
}

fn write(f: impl FnOnce(&mut PathWriter<'_, '_>, &Budget<'_>)) -> Data {
    let b = free();
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    f(&mut PathWriter::new(&mut verbs, &mut coords), &b);
    Data(verbs.as_slice().to_vec(), coords.as_slice().to_vec())
}

/// 道のデータ（SVG の `d`）を読む。
fn data(d: &str) -> Data {
    write(|w, b| {
        path_data(d.as_bytes(), w, b).unwrap();
    })
}

/// 長さと、`at` の点と向き。
fn ask(d: &Data, t: &Transform, scale: f64, at: &[f64]) -> Option<(f64, Vec<Option<Spot>>)> {
    let b = free();
    let a = Arclen::new(d.path(), t, scale, &b).unwrap()?;
    let mut c = a.cursor().unwrap();
    Some((a.path_length(), at.iter().map(|&s| c.spot_at(s).unwrap()).collect()))
}

fn spot(x: f64, y: f64, dx: f64, dy: f64) -> Option<Spot> {
    Some(Spot { point: Point::new(x, y), dir: Point::new(dx, dy) })
}

fn dist(a: Point, b: Point) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// 線の道：境は前の区間の終わり、始めは最初の区間の頭、外は None。
#[test]
fn polylines_are_exact() {
    let d = data("M1 2L4 6V16");
    let (len, got) = ask(&d, &ID, 1.0, &[0.0, 2.5, 5.0, 10.0, 15.0]).unwrap();
    assert_eq!(len, 15.0);
    let want = [
        spot(1.0, 2.0, 0.6, 0.8),
        spot(2.5, 4.0, 0.6, 0.8),
        spot(4.0, 6.0, 0.6, 0.8),
        spot(4.0, 11.0, 0.0, 1.0),
        spot(4.0, 16.0, 0.0, 1.0),
    ];
    assert_eq!(got, want);
    let out = [-1e-6, -1.0, 15.000001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    assert_eq!(ask(&d, &ID, 1.0, &out).unwrap().1, [None; 6]);
    // 丸めの分だけ後は、境とみなす。そのすぐ後は、後の区間
    let (_, next) = ask(&d, &ID, 1.0, &[5f64.next_up(), 5.0 + 2e-7, 5.0 + 3e-7]).unwrap();
    assert_eq!(next[..2], [want[2], want[2]]);
    assert_eq!(next[2].unwrap().dir, Point::new(0.0, 1.0));
    // 始めの区間が丸めの分より短くても、始めは道の頭
    let tiny = data("M1 2h1e-6V1000");
    assert_eq!(ask(&tiny, &ID, 1.0, &[0.0]).unwrap().1, [spot(1.0, 2.0, 1.0, 0.0)]);
    // 丸めの分だけ外は、端に寄せる
    assert_eq!(ask(&d, &ID, 1.0, &[-2e-7, 15.0 + 2e-7]).unwrap().1, [want[0], want[4]]);
    // とても長い道でも、境に寄せる差は許しの誤差まで
    let long = data("M0 0H100V1e15");
    let got = ask(&long, &ID, 1.0, &[50.0, 99.99, 100.0009, 100.01]).unwrap().1;
    let want_long = [spot(50.0, 0.0, 1.0, 0.0), spot(99.99, 0.0, 1.0, 0.0), spot(100.0, 0.0, 1.0, 0.0)];
    assert_eq!(got[..3], want_long);
    assert_eq!(got[3].unwrap().dir, Point::new(0.0, 1.0));
    // 寄せる差は、手前と後ろのどちらにも、拡大を掛けた画素で許しの誤差まで
    let corner = data("M0 0H1000000V1000000");
    let at = [1e6 - 1.0 / 2048.0, 1e6 + 1.0 / 2048.0];
    assert_eq!(ask(&corner, &ID, 1.0, &at).unwrap().1, [spot(1e6, 0.0, 1.0, 0.0); 2]);
    assert_eq!(
        ask(&corner, &ID, 64.0, &at).unwrap().1,
        [spot(at[0], 0.0, 1.0, 0.0), spot(1e6, 1.0 / 2048.0, 0.0, 1.0)]
    );
    // -0 は 0 と同じ
    assert_eq!(ask(&d, &ID, 1.0, &[-0.0]).unwrap().1, [want[0]]);
}

/// 移動は長さに数えない。部分パスの境は、前の部分パスの終わり。閉じの線は数え、閉じたあとの線は部分パスの始めから。
#[test]
fn subpaths_and_closing() {
    let (len, got) = ask(&data("M0 0H10M100 0V10"), &ID, 1.0, &[9.0, 10.0, 12.0, 20.0]).unwrap();
    assert_eq!(len, 20.0);
    assert_eq!(
        got,
        [spot(9.0, 0.0, 1.0, 0.0), spot(10.0, 0.0, 1.0, 0.0), spot(100.0, 2.0, 0.0, 1.0), spot(100.0, 10.0, 0.0, 1.0)]
    );
    let (len, got) = ask(&data("M0 0H10V10H0z"), &ID, 1.0, &[30.0, 35.0, 40.0]).unwrap();
    assert_eq!(len, 40.0);
    assert_eq!(got, [spot(0.0, 10.0, -1.0, 0.0), spot(0.0, 5.0, 0.0, -1.0), spot(0.0, 0.0, 0.0, -1.0)]);
    // 閉じたあとの命令（読む段が暗黙の移動を足す）と、続けて閉じる形
    let (len, got) = ask(&data("M5 5H15V15zH8zz"), &ID, 1.0, &[20.0 + 200f64.sqrt() + 1.0]).unwrap();
    assert!((len - (20.0 + 200f64.sqrt() + 6.0)).abs() < 1e-12, "{len}");
    assert!(dist(got[0].unwrap().point, Point::new(6.0, 5.0)) < 1e-12);
    // 移動を書かずに閉じのあとを続けた並び（図形の口は書かないが、読める）
    let d = Data(vec![MOVE, LINE, CLOSE, QUAD, CLOSE], vec![1.0, 1.0, 4.0, 1.0, 1.0, 3.0, 1.0, 5.0]);
    let (len, got) = ask(&d, &ID, 1.0, &[6.0, 8.0, 10.0, 14.0]).unwrap();
    assert_eq!(len, 14.0);
    assert_eq!(
        got,
        [spot(1.0, 1.0, -1.0, 0.0), spot(1.0, 3.0, 0.0, 1.0), spot(1.0, 5.0, 0.0, 1.0), spot(1.0, 1.0, 0.0, -1.0)]
    );
}

/// 移動で始まらない並びは、初めの移動までを読まない（座標は進める）。
#[test]
fn verbs_before_the_first_move_are_skipped() {
    let d = Data(vec![LINE, QUAD, CLOSE, MOVE, LINE], vec![9.0, 9.0, 8.0, 8.0, 7.0, 7.0, 1.0, 2.0, 4.0, 6.0]);
    let (len, got) = ask(&d, &ID, 1.0, &[0.0, 5.0]).unwrap();
    assert_eq!((len, got), (5.0, vec![spot(1.0, 2.0, 0.6, 0.8), spot(4.0, 6.0, 0.6, 0.8)]));
    let b = free();
    let d = Data(vec![LINE], vec![9.0, 9.0]);
    let a = Arclen::new(d.path(), &ID, 1.0, &b).unwrap().unwrap();
    assert_eq!((a.path_length(), a.last_point()), (0.0, None));
}

/// 行って戻る線：折り返しの点は前の区間の向き。
#[test]
fn there_and_back() {
    let (len, got) = ask(&data("M0 0H10H0H10"), &ID, 1.0, &[10.0, 13.0, 20.0, 30.0]).unwrap();
    assert_eq!(len, 30.0);
    assert_eq!(
        got,
        [spot(10.0, 0.0, 1.0, 0.0), spot(7.0, 0.0, -1.0, 0.0), spot(0.0, 0.0, -1.0, 0.0), spot(10.0, 0.0, 1.0, 0.0)]
    );
    // 曲線の中で行って戻る（2 次曲線 0 → 10 → 0。頂点の t = 1/2 は x = 5）
    let (len, got) = ask(&data("M0 0Q10 0 0 0"), &ID, 1.0, &[2.5, 5.0, 7.5, 10.0]).unwrap();
    assert!((len - 10.0).abs() < 1e-9, "{len}");
    let x: Vec<(f64, f64)> = got.iter().map(|g| g.map(|g| (g.point.x, g.dir.x)).unwrap()).collect();
    assert!((x[0].0 - 2.5).abs() < 2e-3 && x[0].1 == 1.0, "{x:?}");
    // 折り返しの点は導関数が 0：回さない（戻る向きに書いた道でも）
    assert!((x[1].0 - 5.0).abs() < 2e-3 && x[1].1 == 1.0, "{x:?}");
    let (_, got) = ask(&data("M0 0Q-10 0 0 0"), &ID, 1.0, &[2.5, 5.0, 7.5]).unwrap();
    assert_eq!(got.iter().map(|g| g.unwrap().dir.x).collect::<Vec<_>>(), [-1.0, 1.0, 1.0]);
    assert!((x[2].0 - 2.5).abs() < 2e-3 && x[2].1 == -1.0, "{x:?}");
    assert_eq!(x[3], (0.0, -1.0));
}

/// 長さ 0 の区間は飛ばす。長さ 0 の道は点を返さず、終わりの点だけを持つ。
#[test]
fn zero_lengths() {
    let d = data("M5 5h0v0q0 0 0 0c0 0 0 0 0 0H9h0H15l0 0z");
    let (len, got) = ask(&d, &ID, 1.0, &[0.0, 4.0, 10.0, 20.0]).unwrap();
    assert_eq!(len, 20.0);
    assert_eq!(
        got,
        [spot(5.0, 5.0, 1.0, 0.0), spot(9.0, 5.0, 1.0, 0.0), spot(15.0, 5.0, 1.0, 0.0), spot(5.0, 5.0, -1.0, 0.0)]
    );
    let b = free();
    for (d, end) in [
        ("M3 4", Some(Point::new(3.0, 4.0))),
        ("M3 4z", Some(Point::new(3.0, 4.0))),
        ("M3 4h0", Some(Point::new(3.0, 4.0))),
        ("M3 4c0 0 0 0 0 0z", Some(Point::new(3.0, 4.0))),
        ("M1 1M3 4", Some(Point::new(3.0, 4.0))),
        ("", None),
    ] {
        let v = data(d);
        let a = Arclen::new(v.path(), &ID, 1.0, &b).unwrap().unwrap();
        assert_eq!((a.path_length(), a.last_point()), (0.0, end), "{d}");
        let mut c = a.cursor().unwrap();
        assert_eq!(
            (c.spot_at(0.0).unwrap(), c.spot_at(-0.0).unwrap(), c.spot_at(1.0).unwrap()),
            (None, None, None),
            "{d}"
        );
    }
    // 初めの弦の長さが丸めで 0 になる曲線の始め（制御点が 2 つとも始めの点に重なり、座標が大きい）
    let d = data("M1e12 1e12c0 0 0 0 60 80");
    let a = Arclen::new(d.path(), &ID, 1.0, &b).unwrap().unwrap();
    let mut c = a.cursor().unwrap();
    let got = c.spot_at(0.0).unwrap();
    assert!(c.sums.get(0) == Some(&0.0) && a.path_length() > 99.0);
    assert_eq!(got, spot(1e12, 1e12, 0.6, 0.8));
    drop(c);
    // 終わりの点は、長さのある最後の区間の終わり（あとの移動と長さ 0 の区間は見ない）
    for d in ["M0 0H7", "M0 0H7h0", "M0 0H7M50 50", "M0 0H7M50 50z"] {
        let v = data(d);
        let a = Arclen::new(v.path(), &ID, 1.0, &b).unwrap().unwrap();
        assert_eq!(a.last_point(), Some(Point::new(7.0, 0.0)), "{d}");
        assert_eq!(a.cursor().unwrap().spot_at(a.path_length()).unwrap(), spot(7.0, 0.0, 1.0, 0.0), "{d}");
    }
}

/// 円と楕円：長さと、点と向き。
#[test]
fn circles_and_ellipses() {
    let tau = core::f64::consts::TAU;
    let circle = write(|w, _| geom::ellipse(w, 10.0, 20.0, 100.0, 100.0).unwrap());
    let at: Vec<f64> = (0..=1000).map(|i| f64::from(i) * 0.6283).collect();
    let (len, got) = ask(&circle, &ID, 1.0, &at).unwrap();
    // 弦の和は、曲がる角 × TOL ÷ 3 ほど短い
    assert!(len < tau * 100.0 && tau * 100.0 - len <= tau * TOL / 3.0 + 1e-9, "{len}");
    for (s, g) in at.iter().zip(&got) {
        let (g, th) = (g.unwrap(), s / 100.0);
        let p = Point::new(10.0 + 100.0 * th.cos(), 20.0 + 100.0 * th.sin());
        assert!(dist(g.point, p) < 0.003, "{s}");
        assert!(dist(g.dir, Point::new(-th.sin(), th.cos())) < 1e-4, "{s}");
    }
    // `A` で書いた同じ半円（どちらの向きも）と、回した楕円の終わり
    for (d, y) in [("M0 0A50 50 0 0 1 100 0", -50.0), ("M0 0A50 50 0 0 0 100 0", 50.0)] {
        let (len, got) = ask(&data(d), &ID, 1.0, &[tau * 12.5, 0.0]).unwrap();
        assert!((len - tau * 25.0).abs() < 2e-3);
        let (mid, start) = (got[0].unwrap(), got[1].unwrap());
        assert!(dist(mid.point, Point::new(50.0, y)) < 2e-3 && dist(mid.dir, Point::new(1.0, 0.0)) < 1e-4);
        assert!(start.point == Point::new(0.0, 0.0) && dist(start.dir, Point::new(0.0, y.signum())) < 1e-12);
    }
    // 楕円の周（半径 80 と 30）：台形の和は周期の関数で指数の速さで集まる
    let ellipse = write(|w, _| geom::ellipse(w, 0.0, 0.0, 80.0, 30.0).unwrap());
    let n = 20_000;
    let whole: f64 = (0..n)
        .map(|i| f64::from(i) / f64::from(n) * tau)
        .map(|th| (80.0 * th.sin()).hypot(30.0 * th.cos()) * tau / f64::from(n))
        .sum();
    let (len, _) = ask(&ellipse, &ID, 1.0, &[]).unwrap();
    assert!(len < whole && whole - len < 0.01, "{len} {whole}");
}

/// 変形は、測る前に点を写す（長さは写した座標で）。つぶれる変形でも測れる。
#[test]
fn transforms_apply_before_measuring() {
    let t = Transform { a: 0.0, b: 2.0, c: -2.0, d: 0.0, e: 7.0, f: 1.0 };
    let (len, got) = ask(&data("M0 0H10"), &t, 1.0, &[5.0]).unwrap();
    assert_eq!((len, got[0]), (20.0, spot(7.0, 6.0, 0.0, 1.0)));
    // y をつぶした半円は、行って戻らない横の線（2 つの弧の端は x の両端）
    let flat = Transform { d: 0.0, ..ID };
    let (len, got) = ask(&data("M0 0A50 50 0 0 1 100 0"), &flat, 1.0, &[0.0, 50.0, 100.0]).unwrap();
    assert!((len - 100.0).abs() < 1e-9);
    assert!(got.iter().all(|g| dist(g.unwrap().dir, Point::new(1.0, 0.0)) < 1e-12), "{got:?}");
    assert!((got[1].unwrap().point.x - 50.0).abs() < 2e-3);
    // 全部が 1 点になる変形
    let point = Transform { a: 0.0, b: 0.0, c: 0.0, d: 0.0, e: 3.0, f: 4.0 };
    let v = data("M0 0A50 50 0 0 1 100 0C1 2 3 4 5 6z");
    let b = free();
    let a = Arclen::new(v.path(), &point, 1.0, &b).unwrap().unwrap();
    assert_eq!((a.path_length(), a.last_point()), (0.0, Some(Point::new(3.0, 4.0))));
}

/// 向きの決め：制御点の重なる端は次の制御点への向き、途中の尖った点は回さない。
#[test]
fn tangents_at_degenerate_points() {
    let h = core::f64::consts::FRAC_1_SQRT_2;
    let near = |a: Option<Spot>, b: (f64, f64)| dist(a.unwrap().dir, Point::new(b.0, b.1)) < 1e-12;
    // 道の始めと終わり・そのすぐ内（始めのすぐ内は、導関数が雑音を超えるので、導関数の向き）
    let ends = |d: &str, t: &Transform| {
        let v = data(d);
        let (len, _) = ask(&v, t, 1.0, &[]).unwrap();
        let (_, got) = ask(&v, t, 1.0, &[0.0, len]).unwrap();
        (got[0], got[1])
    };
    for (d, head, tail) in [
        ("M0 0C0 0 100 100 100 0", (h, h), (0.0, -1.0)),
        ("M0 0C0 100 100 0 100 0", (0.0, 1.0), (h, -h)),
        ("M0 0C0 0 100 0 100 0", (1.0, 0.0), (1.0, 0.0)),
        ("M0 0C0 0 0 0 0 -50", (0.0, -1.0), (0.0, -1.0)),
        ("M0 0C0 -50 0 -50 0 -50", (0.0, -1.0), (0.0, -1.0)),
        ("M0 0Q0 0 30 40", (0.6, 0.8), (0.6, 0.8)),
        ("M0 0Q-30 -40 -30 -40", (-0.6, -0.8), (-0.6, -0.8)),
        // 始めの点と次の制御点が同じ所に戻る閉じた曲線
        ("M10 10C10 10 10 60 10 10", (0.0, 1.0), (0.0, -1.0)),
        // 座標の丸めの分だけ離れた制御点は、重なりとみなす
        ("M100000.1 0.3C100000.10000000002 0.3 100000.1 50 100050 50", (0.0, 1.0), (1.0, 0.0)),
    ] {
        let (a, b) = ends(d, &ID);
        assert!(near(a, head) && near(b, tail), "{d} {a:?} {b:?}");
    }
    // つぶれた弧の端（2 階の導関数の向き）。どちらに進む弧でも、x の軸に沿って進む
    let flat = Transform { d: 0.0, ..ID };
    for (d, x) in [("M0 0A50 50 0 0 1 100 0", 1.0), ("M100 0A50 50 0 0 1 0 0", -1.0), ("M100 0A50 50 0 0 0 0 0", -1.0)]
    {
        let (a, b) = ends(d, &flat);
        assert!(near(a, (x, 0.0)) && near(b, (x, 0.0)), "{d} {a:?} {b:?}");
    }
    // 弦に垂直につぶした半円は、上がって、真ん中で折り返して、下がる
    let upright = Transform { a: 0.0, ..ID };
    let v = data("M0 0A50 50 0 0 1 100 0");
    let (len, _) = ask(&v, &upright, 1.0, &[]).unwrap();
    let (_, got) = ask(&v, &upright, 1.0, &[0.0, len / 2.0, len]).unwrap();
    assert!((len - 100.0).abs() < 1e-9 && dist(got[1].unwrap().point, Point::new(0.0, -50.0)) < 1e-9);
    assert!(near(got[0], (0.0, -1.0)) && near(got[1], (1.0, 0.0)) && near(got[2], (0.0, 1.0)), "{got:?}");
    // 弦が直径に等しい半円は、始めの角が丸めの平方根だけずれる（座標が半径より大きいほど大きい。900 倍まで見る）。つぶしても、端の向きは
    // x の軸に沿う
    for k in 0..2000 {
        let r = f64::from(k + 1) / 10.0;
        let x = f64::from(k % 97) / 10.0 + (f64::from(k % 4) * 300.0 * r).floor();
        for (sweep, s) in [(0, 1.0), (1, 1.0), (0, -1.0), (1, -1.0)] {
            let d = format!("M{x:.1} {x:.1}A{r} {r} 0 1 {sweep} {:.1} {x:.1}", x + s * 2.0 * r);
            let (a, b) = ends(&d, &flat);
            assert!(near(a, (s, 0.0)) && near(b, (s, 0.0)), "{d} {a:?} {b:?}");
        }
    }
    // 行って戻って、最初の弦の終わりが始めのすぐ隣に来る曲線（2 つに分ける粗さ）でも、道の始めは最初の弦の頭
    let (_, got) = ask(&data("M0 0Q-5 1e-13 10 0"), &ID, 1e-6, &[0.0]).unwrap();
    assert!(got[0].unwrap().point == Point::new(0.0, 0.0) && near(got[0], (-1.0, 0.0)), "{got:?}");
    // 端の制御点が重なる曲線の、途中の折り返し（t = 1/2 で x = ±50、そのあと ±40 か 0 へ戻る）には、端の極限の向きを使わない
    let (_, got) = ask(&data("M0 0C80 0 40 0 40 0"), &ID, 1.0, &[50.0, 60.0]).unwrap();
    assert!(near(got[0], (1.0, 0.0)) && near(got[1], (-1.0, 0.0)), "{got:?}");
    let (_, got) = ask(&data("M-40 0C-40 0 -80 0 0 0"), &ID, 1.0, &[0.0, 10.0]).unwrap();
    assert!(near(got[0], (-1.0, 0.0)) && near(got[1], (1.0, 0.0)), "{got:?}");
    // 座標が大きく、端のすぐ内でも導関数が雑音に埋もれる曲線は、端の弦の中なら端の極限の向き
    for (d, at) in [("M1e13 1e13c0 0 0 0 60 80", 1e-5), ("M1e13 1e13c60 80 60 80 60 80", -1e-5)] {
        let v = data(d);
        let (len, _) = ask(&v, &ID, 1.0, &[]).unwrap();
        let (_, got) = ask(&v, &ID, 1.0, &[if at > 0.0 { at } else { len + at }]).unwrap();
        assert!(near(got[0], (0.6, 0.8)), "{d} {got:?}");
    }
    // 導関数を 0 とみなす線は、座標の成分の最大（どの制御点のものでも）の 2⁻⁴⁸ 倍
    let (p, n) = (Point::new(1.0, 0.0), 2f64.powi(-48));
    let quad = |y: f64| PathSeg::Quad(p, Point::new(1.0, y), Point::new(1.0, 2.0 * y));
    assert_eq!(heading(&quad(1.1 * n), 0.5, false, false), Some(Point::new(0.0, 1.0)));
    assert_eq!(heading(&quad(0.9 * n), 0.5, false, false), None);
    let zero = Point::new(0.0, 0.0);
    for (b, c) in [(Point::new(0.0, 0.9 * n), p), (Point::new(0.0, 0.9 * n), Point::new(0.0, -1.0))] {
        assert_eq!(heading(&PathSeg::Quad(zero, b, c), 0.0, false, false), None);
        assert_eq!(heading(&PathSeg::Quad(zero, b, c), 0.0, true, false), Some(c));
    }
    // 弧では、長い径と掃く角（1 まで）の積の 2⁻²⁰ 倍
    for (turn, n) in [(1.0, -20), (-3.0, -20), (2f64.powi(-10), -30)] {
        let arc = |q: f64| ArcSeg { c: zero, m: [1.0, 0.0, 0.0, q], theta1: 0.0, dtheta: turn, end: zero };
        let at = |q: f64| heading(&PathSeg::ArcTo(zero, arc(q * 2f64.powi(n))), 0.0, false, false);
        assert_eq!((at(1.1), at(0.9)), (Some(Point::new(0.0, turn.signum())), None), "{turn}");
    }
    // 半径がとても大きい細い楕円の先の、短い弧（放物線とみなせる。ふくらみは 45、端の傾きは 3）
    let v = data("M0 0A1e17 1e9 0 0 1 0 60");
    let (len, _) = ask(&v, &ID, 1.0, &[]).unwrap();
    let (_, got) = ask(&v, &ID, 1.0, &[0.0, len / 2.0, len]).unwrap();
    for (g, x) in got.iter().zip([3.0, 0.0, -3.0]) {
        assert!(dist(g.unwrap().dir, unit_dir(Point::new(x, 1.0)).unwrap()) < 1e-3, "{got:?}");
    }
    // どの 1 点だけが大きくても
    let small = Point::new(0.0, 0.9 * n);
    for (seg, u) in [
        (PathSeg::Quad(p, zero, small), 1.0),
        (PathSeg::Cubic(p, zero, zero, small), 1.0),
        (PathSeg::Cubic(zero, p, zero, small), 1.0),
        (PathSeg::Cubic(zero, small, p, zero), 0.0),
        (PathSeg::Cubic(zero, small, zero, p), 0.0),
    ] {
        assert_eq!(heading(&seg, u, false, false), None, "{seg:?}");
    }
    // 境とみなす差だけ手前で曲線の終わりに寄せた所も、曲線の終わりの向き（最後の弦の外でも）
    let v = data("M0 0C6 8 6 8 6 8H1000000");
    let (len, _) = ask(&v, &ID, 1.0, &[]).unwrap();
    let (_, got) = ask(&v, &ID, 1.0, &[len - 999_994.0 - 0.0005]).unwrap();
    assert!(got[0].unwrap().point == Point::new(6.0, 8.0) && near(got[0], (0.6, 0.8)), "{got:?}");
    // 真ん中で尖る 3 次曲線（t = 1/2 で導関数が 0。上がって、下がる）
    let d = data("M0 0C90 90 0 90 90 0");
    let b = free();
    let a = Arclen::new(d.path(), &ID, 1.0, &b).unwrap().unwrap();
    let mut c = a.cursor().unwrap();
    c.spot_at(0.0).unwrap();
    // 分ける数は偶数で、尖った点は弦の境（√(6 × 90√5 × 1024 ÷ 8) = 393.1）
    assert_eq!(c.sums.len(), 394);
    let half = c.sums.as_slice()[c.sums.len() / 2 - 1];
    let got = [half * 0.9998, half, half * 1.0002].map(|s| c.spot_at(s).unwrap().unwrap());
    let y = got.map(|g| g.dir.y);
    assert!(y[0] > 0.99 && y[1] == 0.0 && y[2] < -0.99, "{y:?}");
    assert_eq!((got[1].point, got[1].dir), (Point::new(45.0, 67.5), Point::new(1.0, 0.0)));
    // 尖った点とみなすのは、道の長さの 2⁻⁴⁰ 倍まで（区間の境とみなす差 2⁻²⁶ より狭い）
    let step = a.path_length() * 2f64.powi(-40);
    let got = [-3.0, -0.5, 0.5, 3.0].map(|k| c.spot_at(half + k * step).unwrap().unwrap().dir.y);
    assert!(got[0] > 0.99 && got[1] == 0.0 && got[2] == 0.0 && got[3] < -0.99, "{got:?}");
    // 回さないのは写した座標でのこと：道の変形が回す分も効かない
    let quarter = Transform { a: 0.0, b: 1.0, c: -1.0, d: 0.0, e: 5.0, f: 6.0 };
    let (_, got) = ask(&d, &quarter, 1.0, &[half]).unwrap();
    assert_eq!(got[0], spot(5.0 - 67.5, 6.0 + 45.0, 1.0, 0.0));
    // 座標の丸めで導関数が 0 にならない尖った曲線（10⁴ だけ離し、0.1 の倍で書く。丸めの分は左向き）でも、尖った点とみなす
    let d = data("M10026.1 10000.1C10032.2 10010.1 10006.8 10010.1 10051.5 10000.1");
    let a = Arclen::new(d.path(), &ID, 1.0, &b).unwrap().unwrap();
    let seg = a.row_seg(a.rows.get(0).unwrap());
    let PathSeg::Cubic(p0, p1, p2, p3) = seg else { panic!() };
    assert!(0.25 * (p1.x - p0.x) + 0.5 * (p2.x - p1.x) + 0.25 * (p3.x - p2.x) < 0.0);
    assert_eq!(heading(&seg, 0.5, false, false), None);
    // 端の弦の中でも、制御点が端の点に重ならなければ、極限の向きを使わない
    assert_eq!(heading(&seg, 0.5, true, true), None);
}

/// 左右対称の道のちょうど真ん中は、和の丸めに依らず、いつも前の区間の終わり。尖った点と行って戻る点は、いつも回さない。
#[test]
fn middles_of_symmetric_paths() {
    let mut r = ChaCha::from_u64(0x5177);
    for _ in 0..400 {
        let mut c = |a: f64, b: f64| ((a + r.unit_f64() * (b - a)) * 10.0).round() / 10.0;
        let (w, h, x, y) = (c(10.0, 150.0), c(10.0, 150.0), c(0.0, 100.0), c(100.0, 300.0));
        let mid = |d: String| {
            let v = data(&d);
            let (len, _) = ask(&v, &ID, 1.0, &[]).unwrap();
            // 端の値も、真ん中のすぐ隣も同じ
            let (_, got) = ask(&v, &ID, 1.0, &[len * 0.5, (len * 0.5).next_up(), (len * 0.5).next_down()]).unwrap();
            assert!(got.iter().all(|g| dist(g.unwrap().point, got[0].unwrap().point) < 1e-9), "{d}");
            assert!(got.iter().all(|g| g.unwrap().dir == got[0].unwrap().dir), "{d} {got:?}");
            got[0].unwrap()
        };
        // 角（上がって、下がる）
        assert!(mid(format!("M{x} {y}l{w} -{h}l{w} {h}")).dir.y < 0.0);
        // 曲線のつなぎ目（上向きで着き、下向きで出る）
        assert_eq!(mid(format!("M{x} {y}q{w} 0 {w} -{h}q0 {h} {w} {h}")).dir, Point::new(0.0, -1.0));
        // 部分パスの境
        let g = mid(format!("M{x} {y}l{w} -{h}M{x} {}l{w} {h}", y + 50.0));
        assert!(g.dir.y < 0.0 && g.point.y < y);
        // 回して拡大し、小数 6 桁で書いた角（真ん中が、座標の丸めの分だけずれる）
        let (sn, cs) = (0.03 * x).sin_cos();
        let k = y / 60.0;
        let p = |u: f64, v: f64| format!("{:.6} {:.6}", k * (cs * u - sn * v), k * (sn * u + cs * v));
        let g = mid(format!("M{}L{}L{}", p(0.0, 0.0), p(w, -h), p(2.0 * w, 0.0)));
        let l = w.hypot(h);
        assert!(dist(g.dir, Point::new((cs * w + sn * h) / l, (sn * w - cs * h) / l)) < 1e-5, "{g:?}");
        // 尖った点・行って戻る点
        assert_eq!(mid(format!("M{x} {y}c{w} -{h} 0 -{h} {w} 0")).dir, Point::new(1.0, 0.0));
        assert_eq!(mid(format!("M{x} {y}q-{w} {h} 0 0")).dir, Point::new(1.0, 0.0));
    }
}

/// 分ける数：式の答え（偶数に切り上げる）・箱の外でも分ける・頭打ち・おかしな拡大。
#[test]
fn piece_counts() {
    let most = |d: &Data, scale: f64| {
        let b = free();
        Arclen::new(d.path(), &ID, scale, &b).unwrap().unwrap().most
    };
    // |P0 − 2P1 + P2| = 20 → √(20 × 1024 ÷ 4) = √5120 = 71.6
    let q = data("M0 0Q5 10 10 0");
    assert_eq!(most(&q, 1.0), 72);
    assert_eq!(most(&q, 4.0), 144);
    // √5 = 2.2 を 3 に、偶数の 4 に
    assert_eq!(most(&q, 1.0 / 1024.0), 4);
    // 半径 100 の 4 分の 1 の円：π/2 × √(100 × 1024 ÷ 8) = 177.7
    let circle = write(|w, _| geom::ellipse(w, 0.0, 0.0, 100.0, 100.0).unwrap());
    assert_eq!(most(&circle, 1.0), 178);
    // 箱（±2²² 画素）の外の曲線も分ける
    let far = data("M1e9 0c0 100 100 100 100 0");
    assert!(most(&far, 1.0) > 100);
    for scale in [1e6, 1e18, f64::MAX, f64::INFINITY, f64::NAN, -1.0, 0.0, -0.0] {
        assert_eq!(most(&q, scale), MAX_PIECES, "{scale}");
    }
    assert_eq!(most(&q, 1e-300), 2);
    assert_eq!(most(&data("M0 0H10"), f64::NAN), 1);
}

/// 表の置き方の約束：1 行 16 バイト、どの命令の座標も点の数で割り切れる。
#[test]
fn row_layout() {
    assert_eq!(size_of::<LenRow>() as u64, cost::ARCLEN_ROW);
    for v in 0..=u8::MAX {
        assert_eq!(coords_of(v) % 2, 0);
    }
}

// ---- 別の求め方との突き合わせ ----

/// 導関数の大きさを Gauss の 2 点の式で積んだ、区間の細かい表（`cells` 個に均等に分けた u ごとの、頭からの長さ）。
struct Fine {
    seg: PathSeg,
    ends: Vec<f64>,
}

/// 導関数（u について）。
fn derivative(seg: &PathSeg, u: f64) -> Point {
    let v = 1.0 - u;
    let mix =
        |k: &[(f64, Point)]| k.iter().fold(Point::new(0.0, 0.0), |s, (w, p)| Point::new(s.x + w * p.x, s.y + w * p.y));
    match *seg {
        PathSeg::Move(_) => Point::new(0.0, 0.0),
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => mix(&[(-1.0, a), (1.0, b)]),
        PathSeg::Quad(a, b, c) => mix(&[(-2.0 * v, a), (2.0 * v - 2.0 * u, b), (2.0 * u, c)]),
        PathSeg::Cubic(a, b, c, d) => {
            mix(&[(-3.0 * v * v, a), (3.0 * v * v - 6.0 * u * v, b), (6.0 * u * v - 3.0 * u * u, c), (3.0 * u * u, d)])
        }
        PathSeg::ArcTo(_, a) => {
            let th = a.theta1 + a.dtheta * u;
            let (s, c) = (th.sin() * a.dtheta, th.cos() * a.dtheta);
            Point::new(a.m[1] * c - a.m[0] * s, a.m[3] * c - a.m[2] * s)
        }
    }
}

fn fine(d: &Data, t: &Transform, cells: usize) -> Vec<Fine> {
    let g = 0.5 / 3f64.sqrt();
    let h = 1.0 / cells as f64;
    let mut out = Vec::new();
    for seg in d.path().segments() {
        let seg = transform_seg(&seg, t);
        let mut sum = 0.0;
        let ends: Vec<f64> = (0..cells)
            .map(|i| {
                for s in [0.5 - g, 0.5 + g] {
                    let p = derivative(&seg, (i as f64 + s) * h);
                    sum += p.x.hypot(p.y) * h / 2.0;
                }
                sum
            })
            .collect();
        if sum > 0.0 {
            out.push(Fine { seg, ends });
        }
    }
    out
}

/// 細かい表で長さ `s` の点と、導関数の向き（導関数が小さければ None）。
fn fine_at(f: &[Fine], mut s: f64) -> (Point, Option<Point>) {
    for (k, x) in f.iter().enumerate() {
        let len = *x.ends.last().unwrap();
        if s > len && k + 1 < f.len() {
            s -= len;
            continue;
        }
        let i = x.ends.partition_point(|&e| e < s).min(x.ends.len() - 1);
        let lo = if i == 0 { 0.0 } else { x.ends[i - 1] };
        let u = ((i as f64 + (s - lo) / (x.ends[i] - lo)) / x.ends.len() as f64).clamp(0.0, 1.0);
        let d = derivative(&x.seg, u);
        let l = d.x.hypot(d.y);
        return (at_part(&x.seg, u), (l > 1.0).then(|| Point::new(d.x / l, d.y / l)));
    }
    panic!("空の道");
}

/// 乱数の道のデータ（座標は 0〜400、命令 1〜12）。
fn random_path(r: &mut ChaCha, sharp: bool) -> String {
    let mut c = |k: f64| (r.unit_f64() * k * 100.0).round() / 100.0;
    let mut d = format!("M{} {}", c(400.0), c(400.0));
    let n = 1 + (c(11.99)) as usize;
    for _ in 0..n {
        let kind = if sharp { 9 } else { c(9.0) as u32 };
        let p = (c(400.0), c(400.0));
        d += &match kind {
            0 | 1 => format!("L{} {}", p.0, p.1),
            2 | 3 => format!("Q{} {} {} {}", c(400.0), c(400.0), p.0, p.1),
            4 | 5 => format!("C{} {} {} {} {} {}", c(400.0), c(400.0), c(400.0), c(400.0), p.0, p.1),
            6 | 7 => format!(
                "A{} {} {} {} {} {} {}",
                c(300.0),
                c(300.0),
                c(360.0),
                c(2.0) as u32 % 2,
                c(2.0) as u32 % 2,
                p.0,
                p.1
            ),
            8 => (if c(2.0) < 1.0 { format!("M{} {}", p.0, p.1) } else { "z".to_string() }).to_string(),
            // 尖った曲線：制御点を交差させ、両端を結ぶ線の長さから外れる量を小さくする（0 なら導関数が 0 の点がある）
            _ => {
                let (w, h, e) = (20.0 + c(200.0), 20.0 + c(200.0), [0.0, 0.01, 0.1, 1.0, 5.0][c(5.0) as usize % 5]);
                format!("c{} {h} {} {h} {w} 0", w + e, -e)
            }
        };
    }
    d
}

/// 突き合わせの結果。
#[derive(Default)]
struct Diffs {
    /// 位置と全体の長さの差（拡大を掛けた画素）の、道ごとの最大。頭打ちに届いた区間のない道と、ある道
    free: Vec<f64>,
    capped: Vec<f64>,
    /// 向きの差（ラジアン）の最大
    turn: f64,
}

fn compare(seed: u64, count: usize, sharp: bool) -> Diffs {
    let mut r = ChaCha::from_u64(seed);
    let mut out = Diffs::default();
    for _ in 0..count {
        let d = random_path(&mut r, sharp);
        let v = data(&d);
        let scale = [0.25, 1.0, 1.0, 2.0, 8.0][r.below(5) as usize];
        let t = if r.chance(1, 2) { ID } else { Transform { a: 0.8, b: 0.3, c: -0.5, d: 1.1, e: 13.0, f: -7.0 } };
        let f = fine(&v, &t, 1024);
        let b = free();
        let a = Arclen::new(v.path(), &t, scale, &b).unwrap().unwrap();
        assert_eq!(f.is_empty(), a.path_length() == 0.0, "{d}");
        if f.is_empty() {
            continue;
        }
        // 細かい表の、区間の終わりまでの長さ
        let ends: Vec<f64> = f
            .iter()
            .scan(0.0, |z, x| {
                *z += x.ends.last().unwrap();
                Some(*z)
            })
            .collect();
        let mut most = (ends.last().unwrap() - a.path_length()).abs() * scale;
        let mut c = a.cursor().unwrap();
        for k in 0..40 {
            let s = a.path_length() * (f64::from(k) + 0.37) / 40.0;
            let got = c.spot_at(s).unwrap().unwrap();
            // 区間の境のすぐそばは、どちらの区間に入るかが長さの差で変わる
            if ends.iter().any(|z| (z - s).abs() * scale < 0.3) {
                continue;
            }
            let (p, dir) = fine_at(&f, s);
            most = most.max(dist(got.point, p) * scale);
            if let Some(dir) = dir
                && !sharp
                && a.most < MAX_PIECES
            {
                out.turn = out.turn.max(dist(got.dir, dir));
            }
        }
        let capped = a.most == MAX_PIECES;
        assert!(most < if capped { 0.25 } else { 0.02 }, "{most} {d} ×{scale}");
        if capped { out.capped.push(most) } else { out.free.push(most) }
    }
    out.free.sort_by(f64::total_cmp);
    out.capped.sort_by(f64::total_cmp);
    out
}

fn spread(v: &[f64]) -> String {
    let q = |p: f64| v.get((v.len().saturating_sub(1) as f64 * p) as usize).copied().unwrap_or(0.0);
    format!("{} 本：中央 {:.5}・95% {:.5}・99% {:.5}・最大 {:.5}", v.len(), q(0.5), q(0.95), q(0.99), q(1.0))
}

/// 乱数の道と、細かく分けた積分の突き合わせ。目標は字の大きさ（16 画素）の 1/64 ＝ 0.25 画素（頭打ちに届かなければ 0.02 画素）。
#[test]
fn random_paths_match_fine_integration() {
    let v = compare(0x1A5C, 1200, false);
    println!("乱数の道 {}", spread(&v.free));
    println!("  頭打ちに届いた道 {}", spread(&v.capped));
    println!("  向きの差（ラジアン）の最大 {:.5}", v.turn);
    assert!(v.free.len() + v.capped.len() > 1100 && v.turn < 0.02);
    let v = compare(0x54A8, 400, true);
    assert_eq!(v.free.len() + v.capped.len(), 400);
    println!("尖った曲線 {}", spread(&v.free));
    println!("  頭打ちに届いた道 {}", spread(&v.capped));
}

// ---- 端の値 ----

/// 値の約束：長さは有限で、点は有限、向きは単位の長さ。引く順で値が変わらない。払いと確保は見積もり以下。
fn check(d: &Data, t: &Transform, scale: f64) -> bool {
    let b = free();
    let Some(a) = Arclen::new(d.path(), t, scale, &b).unwrap() else { return false };
    let (work, bytes) = table_cost(d.0.len() as u64, d.curves());
    assert!(b.work() <= work && b.peak() <= bytes, "{} ≤ {work}、{} ≤ {bytes}", b.work(), b.peak());
    let total = a.path_length();
    assert!(total.is_finite() && total >= 0.0);
    assert!(a.last_point().is_none_or(|p| p.finite()));
    // 長さの割合と、区間の境とその隣
    let mut at: Vec<f64> = (0..=16).map(|k| total * (f64::from(k) / 16.0)).collect();
    for r in a.rows.as_slice().iter().take(40) {
        // 境と、境とみなす差のちょうどの所と、その両隣
        let edge = r.end + a.snap_width();
        at.extend(
            [r.end, r.end.next_up(), r.end.next_down(), edge, edge.next_up(), edge.next_down()].map(|s| s.min(total)),
        );
    }
    at.extend([total, f64::MIN_POSITIVE.min(total), 5e-324f64.min(total)]);
    at.sort_by(f64::total_cmp);
    let (w0, b0) = (b.work(), b.bytes());
    let mut c = a.cursor().unwrap();
    let mut no = 0;
    let mut got: Vec<Option<Spot>> = Vec::new();
    for &s in &at {
        got.push(c.spot_at(s).unwrap());
        // 長さを増やすと、区間は戻らない
        let next = c.open.map_or(0, |o| o.no);
        assert!(next >= no, "{s}");
        no = next;
    }
    let (work, bytes) = a.queries_cost(at.len() as u64);
    let bound = queries_bound(at.len() as u64, d.0.len() as u64, d.curves());
    assert!(work <= bound.0 && bytes <= bound.1, "{work} {bytes} {bound:?}");
    assert!(b.work() - w0 <= work, "{} ≤ {work}", b.work() - w0);
    // 表の確保は 1 度きりなので、山は表の大きさ ＋ 覚え
    assert!(b.peak() <= b0 + bytes && c.sums.counted_bytes() <= bytes, "{} ≤ {b0} ＋ {bytes}", b.peak());
    for (s, g) in at.iter().zip(&got) {
        assert_eq!(g.is_some(), total > 0.0, "{s}");
        if let Some(g) = g {
            assert!(g.point.finite(), "{s} {g:?}");
            assert!((g.dir.x.hypot(g.dir.y) - 1.0).abs() < 1e-12, "{s} {g:?}");
        }
    }
    // 道の終わりは、書いたとおりの終わりの点（最後の区間が、境とみなす差より短いときは、その前の区間の終わりになりうる）
    let last = a.rows.len().checked_sub(2).and_then(|k| a.rows.get(k)).map_or(0.0, |r| r.end);
    assert!(last + a.snap_width() >= total || got.last().unwrap().unwrap().point == a.last_point().unwrap());
    // 逆の順でも、行き来しても（端の問いと交互に）、同じ値。折り返して降りる払いも、もう 1 回分の見積もりの内
    let w0 = b.work();
    for (s, g) in at.iter().zip(&got).rev() {
        assert_eq!(c.spot_at(*s).unwrap(), *g);
    }
    assert!(b.work() - w0 <= work, "{} ≤ {work}", b.work() - w0);
    for (s, g) in at.iter().zip(&got).step_by(at.len() / 8 + 1) {
        c.spot_at(total).unwrap();
        assert_eq!(c.spot_at(*s).unwrap(), *g, "{s}");
        c.spot_at(0.0).unwrap();
        assert_eq!(c.spot_at(*s).unwrap(), *g, "{s}");
    }
    drop(c);
    drop(a);
    assert!(b.bytes() == 0 && !b.over_released() && b.max_spend() < CANCEL_INTERVAL);
    true
}

/// f64 の端の座標・とても小さい座標・大きな拡大で、値が有限か、測らないと答える。
#[test]
fn extreme_values() {
    // 大きさの上限の外は測らない
    for d in ["M0 0H1e200", "M0 0C1.7e308 0 0 0 1 0", "M-1.7e308 0H1.7e308", "M1e30 0", "M0 0Q1 1e29 2 2"] {
        assert!(!check(&data(d), &ID, 1.0), "{d}");
    }
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(!check(&Data(vec![MOVE, LINE], vec![0.0, 0.0, v, 1.0]), &ID, 1.0));
        assert!(!check(&Data(vec![MOVE], vec![v, 1.0]), &ID, 1.0));
        assert!(!check(&data("M0 0H1"), &Transform { a: v, ..ID }, 1.0));
        assert!(!check(&data("M0 0H1"), &Transform { f: v, ..ID }, 1.0));
    }
    // 3 次曲線のどの点でも
    for d in
        ["M0 0C1e29 1 1 1 2 2", "M0 0C1 1 1 1e29 2 2", "M0 0C1 1 1 1 2 1e29", "M0 1e29C1 1 1 1 2 2", "M0 0Q1 1 1e29 2"]
    {
        assert!(!check(&data(d), &ID, 1.0), "{d}");
    }
    // 上限はちょうど 2⁹⁶
    let far = 2f64.powi(96);
    assert!(check(&Data(vec![MOVE, LINE], vec![0.0, 0.0, far, -far]), &ID, 1.0));
    assert!(!check(&Data(vec![MOVE, LINE], vec![0.0, 0.0, far.next_up(), 0.0]), &ID, 1.0));
    // 弧の行列・角・終わりの点のどれかが有限でない（中心は使わない）
    let arc = data("M0 0A50 50 0 0 1 100 0");
    // 角の和があふれる弧
    let mut d = arc.clone();
    d.1.splice(4..10, [1e-300, 0.0, 0.0, 1e-300, 1.0e308, 1.5955e308]);
    assert!(!check(&d, &ID, 1.0));
    for k in 4..12 {
        for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut d = arc.clone();
            d.1[k] = v;
            assert!(!check(&d, &ID, 1.0), "{k} {v}");
        }
    }
    // 使わない移動の点は見ない
    assert!(check(&Data(vec![MOVE, MOVE, LINE], vec![f64::MAX, 0.0, 0.0, 0.0, 1.0, 1.0]), &ID, 1.0));
    // 上限の内
    let far = FAR;
    for d in [
        format!("M-{far} -{far}L{far} {far}"),
        format!("M-{far} 0C{far} {far} -{far} {far} {far} 0"),
        format!("M0 0h{far}h-{far}h{far}q1 1 2 0"),
        "M0 0L5e-324 5e-324".to_string(),
        "M0 0C5e-324 0 0 5e-324 5e-324 5e-324".to_string(),
        "M0 0Q1e-300 2e-300 3e-300 0L1 1".to_string(),
        "M0 0A1e-300 1e-300 0 0 1 1e-300 0".to_string(),
        // ほとんどまっすぐな弧：中心は遠く、半径は大きい
        "M0 0A1e12 1e12 0 0 1 10 0".to_string(),
        "M0 0A1e300 1e300 0 0 1 10 0".to_string(),
        "M1e28 1e28l1 1c1 2 3 4 5 6".to_string(),
    ] {
        for scale in [1.0, 1e18, 1e-18, 1e300, f64::MAX, 0.0, f64::NAN, f64::INFINITY, 5e-324] {
            assert!(check(&data(&d), &ID, scale), "{d} {scale}");
        }
    }
    // 弧の届く距離が上限の外（2 つ目は、足りない半径を広げて長い径が 10³⁰⁰ ほどになる）
    for d in ["M0 0A1e40 1e40 0 1 1 10 0", "M0 0A1e150 1e-150 30 1 0 10 5"] {
        assert!(!check(&data(d), &ID, 1.0), "{d}");
    }
    // 行列の成分が f64 の端に近い弧の向き（足すとあふれる）
    let m = 1.7e308;
    let arc =
        ArcSeg { c: Point::new(0.0, 0.0), m: [m, -m, m, m], theta1: 0.5, dtheta: 1e-300, end: Point::new(1.0, 1.0) };
    let seg = PathSeg::ArcTo(Point::new(0.0, 0.0), arc);
    assert!(within_reach(&seg));
    let g = heading(&seg, 0.5, false, false).unwrap();
    assert!((g.x.hypot(g.y) - 1.0).abs() < 1e-15);
}

/// 命令と座標を乱数で並べた道（座標は端の値を混ぜる）と、道のデータの種つきの変異。
#[test]
fn random_and_mutated_paths_keep_the_promises() {
    let mut r = ChaCha::from_u64(0xA2C1_E17E);
    let special = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.1,
        1e-8,
        5e-324,
        -5e-324,
        1e-308,
        1e-160,
        1e16,
        1e20,
        7e28,
        -7e28,
        8e28,
        1e154,
        1e200,
        1.7e308,
        -1.7e308,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        3.0,
        100.0,
        4_194_304.0,
        1e9,
        core::f64::consts::PI,
        6.3,
        -3.2,
    ];
    let mut measured = 0;
    for round in 0..3000 {
        // 端の値の割合を変える（多いと、ほとんどの道が測れない）
        let odd = [0, 2, 10, 60][round % 4];
        let v = |r: &mut ChaCha| {
            if r.chance(odd, 100) { *r.pick(&special).unwrap() } else { (r.unit_f64() - 0.5) * 100.0 }
        };
        let n = r.range(0, 12);
        let verbs: Vec<u8> = (0..n).map(|k| if k == 0 && r.chance(19, 20) { MOVE } else { r.below(8) as u8 }).collect();
        let want: usize = verbs.iter().map(|&v| coords_of(v)).sum();
        // ときどき、座標が足りない
        let have = if r.chance(1, 20) { want / 2 } else { want };
        let coords: Vec<f64> = (0..have).map(|_| v(&mut r)).collect();
        let t = if r.chance(1, 3) {
            Transform { a: v(&mut r), b: v(&mut r), c: v(&mut r), d: v(&mut r), e: v(&mut r), f: v(&mut r) }
        } else {
            ID
        };
        let scale = if r.chance(1, 4) { v(&mut r) } else { 1.0 };
        measured += u32::from(check(&Data(verbs, coords), &t, scale));
    }
    assert!(measured > 1000, "{measured}");
    let seeds: [&[u8]; 5] = [
        b"M0 0C100 100 0 100 100 0s-50 80 20 20z",
        b"M10 10A50 30 20 0 1 60 40a80 30 20 1 0 60 -40",
        b"M0 0q30 80 70 -80t50 10zl5 5",
        b"M0 0h0v0H9h0zM5 5",
        b"M0 0C1e28 0 0 0 1 0",
    ];
    let dict: [&[u8]; 6] = [b"1e200", b"1.7e308", b"1e-300", b"z", b"A1 1 0 0 1", b"m0 0"];
    let mut measured = 0;
    for m in mutate::cases(0x5EED_A2C1, 2000, &seeds, &dict, 256) {
        let d = write(|w, b| {
            path_data(&m, w, b).unwrap();
        });
        measured += u32::from(check(&d, &ID, 1.0));
    }
    assert!(measured > 1500, "{measured}");
}

// ---- 手間・確保・中止 ----

/// 1 区間に 10 万の問い：分け直しは 1 度。区間 2 万の道：手間は区間と問いの数に比例する。
#[test]
fn work_is_proportional() {
    let paid = |d: &Data, scale: f64, queries: u32| {
        let b = free();
        let a = Arclen::new(d.path(), &ID, scale, &b).unwrap().unwrap();
        let table = b.work();
        let mut c = a.cursor().unwrap();
        for k in 0..queries {
            c.spot_at(a.path_length() * (f64::from(k) / f64::from(queries - 1))).unwrap().unwrap();
        }
        let (work, bytes) = a.queries_cost(u64::from(queries));
        let used = b.work() - table;
        assert!(used <= work, "{used} {work}");
        assert!(c.sums.counted_bytes() == bytes && bytes <= MAX_PIECES * 8);
        (table, used)
    };
    let one = data("M0 0C100 200 300 -200 400 0");
    let (table, few) = paid(&one, 1e18, 100);
    let (_, many) = paid(&one, 1e18, 100_000);
    // 頭打ちの 1 区間を分ける手間は 1 度だけ
    assert_eq!(table, 64 + 2 * 32 + 5 + 64 + 1024 * cost::ARCLEN_POINT);
    let each = cost::ARCLEN_QUERY + cost::search(MAX_PIECES);
    assert_eq!(many - few, (100_000 - 100) * each);
    // 終わりの問いだけでも、探し直さない
    let b = free();
    let a = Arclen::new(one.path(), &ID, 1.0, &b).unwrap().unwrap();
    let mut c = a.cursor().unwrap();
    c.spot_at(a.path_length()).unwrap();
    let w = b.work();
    c.spot_at(a.path_length()).unwrap();
    assert_eq!(b.work() - w, cost::ARCLEN_QUERY + cost::search(a.most));
    // 区間の数に比例（曲線と、長さ 0 だらけの折れ線）
    for unit in ["c10 20 30 -20 40 0", "l3 4h0v0h0"] {
        let big = |n: usize| data(&format!("M0 0{}", unit.repeat(n)));
        let ((t1, q1), (t2, q2)) = (paid(&big(2_000), 1.0, 5_000), paid(&big(20_000), 1.0, 5_000));
        assert!(t2 < t1 * 11, "{t1} {t2}");
        assert!(q2 < q1 * 11, "{q1} {q2}");
    }
    let (t, _) = paid(&data(&format!("M0 0{}", "l3 4".repeat(20_000))), 1.0, 5_000);
    assert!(t < 20_000 * 80, "{t}");
}

/// 区間ごとに形が同じ道なら、払いと見積もりはぴったり同じ（式がゆるすぎず、払い忘れもない）。問いが区間より多い・同じ・少ない組で見る。
#[test]
fn estimates_are_exact_for_uniform_paths() {
    for unit in ["c10 20 30 -20 40 0", "l3 4"] {
        let n = 200u64;
        let d = data(&format!("M0 0{}", unit.repeat(n as usize)));
        for queries in [3, n, 5 * n] {
            let b = free();
            let a = Arclen::new(d.path(), &ID, 1.0, &b).unwrap().unwrap();
            let used = cost::arclen_table(n + 1, d.curves(), a.pieces);
            // 移動の命令は、行を足さない
            assert_eq!((b.work() + cost::OP_STEP + cost::copy(cost::ARCLEN_ROW), b.peak()), used, "{unit}");
            let (w0, b0) = (b.work(), b.bytes());
            let mut c = a.cursor().unwrap();
            for k in 0..queries {
                c.spot_at(a.path_length() * ((k as f64 + 0.5) / queries as f64)).unwrap().unwrap();
            }
            assert_eq!((b.work() - w0, b.bytes() - b0), a.queries_cost(queries), "{unit} {queries}");
            // 道の外の問いも、決まった手間は払う
            let w = b.work();
            assert_eq!(c.spot_at(-1.0).unwrap(), None);
            assert_eq!(b.work() - w, cost::ARCLEN_QUERY);
        }
    }
    // どの曲線も頭打ちの数に分けるなら、表を作る前の上限も同じ（移動の 1 行だけ多い）
    let n = 200u64;
    let d = data(&format!("M0 0{}", "c10 20 30 -20 40 0".repeat(n as usize)));
    let b = free();
    let a = Arclen::new(d.path(), &ID, 1e18, &b).unwrap().unwrap();
    assert_eq!((b.work() + cost::OP_STEP + cost::copy(cost::ARCLEN_ROW), b.peak()), table_cost(n + 1, n));
    assert_eq!(queries_bound(n, n + 1, n), cost::arclen_queries(n, n + 1, n, a.pieces, 1024));
    assert_eq!(queries_bound(5, 7, 0), cost::arclen_queries(5, 7, 0, 0, 1));
    // 弦を測る手間は、測る前に払う
    let d = data("M0 0C100 200 300 -200 400 0");
    let b = free();
    let a = Arclen::new(d.path(), &ID, 1e18, &b).unwrap().unwrap();
    let mut paid = 0;
    let r = chord_sums(&a.row_seg(a.rows.get(0).unwrap()), 1024, &Budget::new(Stage::Build, 1000, 0, &Never), |_| {
        paid += 1;
        Ok(())
    });
    assert!(matches!(r, Err(Error::Limit { .. })) && paid == 0);
}

/// 分ける数の桁の違う区間が混ざる道で、重い区間だけを少ない問いで引く：余るのは、使わない線の弦の和の分だけ。
#[test]
fn estimates_hold_when_queries_hit_heavy_segments() {
    let d = data(&format!("M0 0{}", "h1h1h1h1c1 2 3 -2 4 0c3000 9000 6000 -9000 9000 0".repeat(5)));
    for queries in 1..=5u64 {
        let b = free();
        let a = Arclen::new(d.path(), &ID, 1.0, &b).unwrap().unwrap();
        assert!(a.most == 1024 && a.pieces < 5 * 1100);
        let w0 = b.work();
        let mut c = a.cursor().unwrap();
        for k in 0..queries as usize {
            let row = k * 6 + 5;
            let mid = (a.rows.get(row - 1).unwrap().end + a.rows.get(row).unwrap().end) / 2.0;
            c.spot_at(mid).unwrap().unwrap();
        }
        let spare = queries * (cost::OP_STEP + cost::copy(8));
        assert_eq!(b.work() - w0 + spare, a.queries_cost(queries).0, "{queries}");
    }
}

/// 見積もりの値を上限にして通り、1 つでも足りなければ断る。確保は残らない。
#[test]
fn limits_hold() {
    let d = data(&format!("M0 0{}", "c10 20 30 -20 40 0a30 20 0 0 1 9 9h4".repeat(50)));
    let run = |work: u64, bytes: u64| {
        let b = Budget::new(Stage::Build, work, bytes, &Never);
        let r = (|| {
            let a = Arclen::new(d.path(), &ID, 1.0, &b)?.unwrap();
            let mut c = a.cursor()?;
            (0..500).try_for_each(|k| c.spot_at(a.path_length() * (f64::from(k) / 499.0)).map(|_| ()))
        })();
        assert!(b.bytes() == 0 && !b.over_released());
        (r, b.work(), b.peak())
    };
    let (r, work, peak) = run(u64::MAX, u64::MAX);
    r.unwrap();
    run(work, peak).0.unwrap();
    assert!(matches!(run(work - 1, peak).0, Err(Error::Limit { .. })));
    assert!(matches!(run(work, peak - 1).0, Err(Error::Limit { .. })));
}

/// 決まった回数だけ読むと立つ中止の印。
struct After(std::sync::atomic::AtomicU32);

impl Cancel for After {
    fn cancelled(&self) -> bool {
        let n = self.0.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        n == 0
    }
}

/// どこで中止しても、そこで止まり、確保は残らない。
#[test]
fn cancels_midway() {
    let d = data(&format!("M0 0{}", "c10 20 30 -20 40 0a30 20 0 0 1 9 9h4".repeat(20)));
    let mut stops = 0;
    for n in 0.. {
        let flag = After(std::sync::atomic::AtomicU32::new(n));
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &flag);
        let r = (|| {
            let a = Arclen::new(d.path(), &ID, 1e9, &b)?.unwrap();
            let mut c = a.cursor()?;
            (0..1000).try_for_each(|k| c.spot_at(a.path_length() * (f64::from(k) / 999.0)).map(|_| ()))
        })();
        assert!(b.bytes() == 0 && b.max_spend() < CANCEL_INTERVAL);
        match r {
            Ok(()) => break,
            Err(e) => assert!(matches!(e, Error::Cancelled), "{e:?}"),
        }
        assert!(b.work() < (u64::from(n) + 2) * CANCEL_INTERVAL);
        stops += 1;
    }
    assert!(stops > 25, "{stops}");
}

/// 小さいスタック（128 KiB）で回る。
#[test]
fn small_stack() {
    stack::on_small_stack(|| {
        let d = data(&format!("M0 0{}", "c10 20 30 -20 40 0a30 20 0 0 1 9 9h4z".repeat(3000)));
        assert!(check(&d, &ID, 1.0));
        work_is_proportional();
    });
}

// ---- ビット単位の値 ----

/// 答えのダイジェスト（FNV-1a）。どのターゲット・どのビルドの設定でも同じ値（determinism.md §1.1）。変わったら、値が変わっている。
#[test]
fn digest_is_the_same_everywhere() {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    let mut put = |v: f64| {
        for b in v.to_bits().to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
        }
    };
    let mut r = ChaCha::from_u64(0xD16E_57A2);
    for k in 0..600 {
        let v = data(&random_path(&mut r, k % 4 == 3));
        let t = if k % 2 == 0 { ID } else { Transform { a: 0.7, b: 0.2, c: -0.4, d: 1.3, e: 5.0, f: -3.0 } };
        let b = free();
        let a = Arclen::new(v.path(), &t, [1.0, 0.3, 7.5][k % 3], &b).unwrap().unwrap();
        put(a.path_length());
        let mut c = a.cursor().unwrap();
        for i in 0..=24 {
            if let Some(g) = c.spot_at(a.path_length() * (f64::from(i) / 24.0)).unwrap() {
                [g.point.x, g.point.y, g.dir.x, g.dir.y].into_iter().for_each(&mut put);
            }
        }
    }
    assert_eq!(format!("{h:016x}"), "4d7808625396caec");
}

/// 手間の係数の校正（`cargo test --release -p sumie --lib arclen::tests::calibrate -- --ignored --nocapture`）。
#[test]
#[ignore = "計測"]
fn calibrate() {
    use std::time::Instant;
    let arcs = "a50 30 20 0 1 60 40a80 30 20 0 0 60 -40";
    let cubics = "c30 80 70 -80 100 10c30 80 70 -80 100 10";
    let quads = "q30 80 70 -80q50 90 70 30";
    for (name, seg, scale) in [
        ("弧", arcs, 1.0),
        ("弧（拡大）", arcs, 1e18),
        ("3 次", cubics, 1.0),
        ("3 次（拡大）", cubics, 1e18),
        ("2 次（拡大）", quads, 1e18),
        ("短い 3 次", "c1 2 2 -1 3 0c1 2 2 -1 3 0", 0.01),
        ("線", "l3 4h2", 1.0),
        ("長さ 0", "h0v0", 1.0),
        ("移動", "m1 1m2 2", 1.0),
    ] {
        let k = if scale > 1.0 { 500 } else { 20_000 };
        let d = data(&format!("M0 0{}", seg.repeat(k)));
        let path = d.path();
        let mut best = (f64::INFINITY, 0u64);
        for _ in 0..5 {
            let b = free();
            let t = Instant::now();
            let a = Arclen::new(path, &ID, scale, &b).unwrap().unwrap();
            let ns = t.elapsed().as_nanos() as f64;
            std::hint::black_box(a.path_length());
            if ns < best.0 {
                best = (ns, b.work());
            }
        }
        println!("表 {name}：{:.3} ns/単位（{:.0} ns、{} 単位）", best.0 / best.1 as f64, best.0, best.1);
        let b = free();
        let a = Arclen::new(path, &ID, scale, &b).unwrap().unwrap();
        for (what, q, n) in [("ばらばら", 200_000u64, 1.0), ("1 区間", 200_000, 0.0)] {
            let mut best = (f64::INFINITY, 0u64);
            for _ in 0..5 {
                let w = b.work();
                let t = Instant::now();
                let mut cur = a.cursor().unwrap();
                let far = if n == 0.0 { a.rows.get(0).map_or(0.0, |r| r.end) } else { a.path_length() };
                for i in 0..q {
                    std::hint::black_box(cur.spot_at(far * (i as f64 / q as f64)).unwrap());
                }
                let ns = t.elapsed().as_nanos() as f64;
                if ns < best.0 {
                    best = (ns, b.work() - w);
                }
            }
            println!("  引く（{what}）：{:.3} ns/単位（1 つ {:.0} ns）", best.0 / best.1 as f64, best.0 / q as f64);
        }
    }
}
