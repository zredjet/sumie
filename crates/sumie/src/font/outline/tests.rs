//! 曲線にする段・差分を足す口・書体の選び。字形の表そのものは `glyf`・`cff` の試験。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::panic,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::set::FontSet;
use crate::font::{FaceNo, GlyphId};
use crate::geom::PathSeg;
use crate::{FontKey, FontSource};
use std::fmt::Write;
use std::sync::Arc;
use sumie_testkit::font_gen::FontBuilder;
use sumie_testkit::font_gen::glyph::{Cff as CffFont, Part as P, Pt, composite, simple};

/// 字形 `g` を読んだ答え：状態と、書体の単位（× upem）に戻した輪郭（`M x y`・`L`・`Q`・`C`・`Z`）と箱。
pub(in crate::font) fn draw(file: &[u8], g: u16, vary: &mut dyn Vary) -> (State, String, Rect) {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(file.to_vec()) };
    let set = FontSet::register(&b, &[source], u32::MAX).unwrap();
    let face = set.face(FaceNo(0)).unwrap();
    let upem = f64::from(face.record().upem);
    let outlines = Outlines::open(&b, face).unwrap().unwrap();
    let mut scratch = Scratch::new(&b);
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    let out = outlines.draw(&b, &mut scratch, GlyphId(g), vary, &mut verbs, &mut coords).unwrap();
    let path = PathRef { verbs: verbs.as_slice(), coords: coords.as_slice() };
    let mut text = String::new();
    for seg in path.segments() {
        // 1 em の座標は 1 度割っただけなので、掛け戻して 10⁻⁶ で丸めれば元の数になる
        let unit = |v: f64| (v * upem * 1e6).round() / 1e6 + 0.0;
        let (verb, points) = match seg {
            PathSeg::Move(p) => ("M", vec![p]),
            PathSeg::Line(_, to) => ("L", vec![to]),
            PathSeg::Quad(_, c, to) => ("Q", vec![c, to]),
            PathSeg::Cubic(_, c1, c2, to) => ("C", vec![c1, c2, to]),
            PathSeg::Close(..) => ("Z", vec![]),
            PathSeg::ArcTo(..) => panic!("字形に弧はない"),
        };
        text += verb;
        for p in points {
            write!(text, " {} {}", unit(p.x), unit(p.y)).unwrap();
        }
        text += " ";
    }
    (out.state, text.trim_end().to_string(), out.bounds)
}

/// 左の余白が 0（字形の xMin も 0 になるように、試す輪郭は 0 から始める）の書体の、1 番の字形の輪郭。
fn one(contours: &[&[Pt]]) -> String {
    let file = FontBuilder::new(1000, &[(500, 0); 2]).with_glyf(&[vec![], simple(contours)], true).build();
    let (state, path, _) = draw(&file, 1, &mut Fixed);
    assert_eq!(state, State::Read);
    path
}

/// 始めの点の選び方と、続く曲線の外の点の真ん中。
#[test]
fn contours_become_quadratics() {
    let on = |x, y| (x, y, true);
    let off = |x, y| (x, y, false);
    assert_eq!(one(&[&[on(0, 0), on(100, 0), on(100, 100)]]), "M 0 0 L 100 0 L 100 100 Z");
    assert_eq!(one(&[&[on(0, 0), on(100, 0), off(100, 100)]]), "M 0 0 L 100 0 Q 100 100 0 0 Z");
    // 始めが外：終わりが上ならそこから、外なら 2 つの真ん中から
    assert_eq!(one(&[&[off(0, 0), on(100, 0), on(100, 100)]]), "M 100 100 Q 0 0 100 0 Z");
    assert_eq!(one(&[&[off(0, 0), on(100, 0), off(100, 101)]]), "M 50 50.5 Q 0 0 100 0 Q 100 101 50 50.5 Z");
    assert_eq!(one(&[&[off(0, 0), off(100, 0), off(100, 100)]]), "M 50 50 Q 0 0 50 0 Q 100 0 100 50 Q 100 100 50 50 Z");
    // 点が 1 つの輪郭と、点のない輪郭は描かない。2 つなら描く
    let line: &[Pt] = &[on(0, 5), on(7, 5)];
    assert_eq!(one(&[&[on(0, 9)], line, &[], &[off(0, 9)], line]), "M 0 5 L 7 5 Z M 0 5 L 7 5 Z");
    assert_eq!(one(&[&[off(0, 0), off(40, 20)]]), "M 20 10 Q 0 0 20 10 Q 40 20 20 10 Z");
}

/// 箱は曲線の張り出しまでで、制御点は入らない。1 em が 1。
#[test]
fn bounds_are_tight() {
    let file = FontBuilder::new(2000, &[(500, 0); 2])
        .with_glyf(&[vec![], simple(&[&[(0, 0, true), (100, 200, false), (200, 0, true)]])], true)
        .build();
    let (_, path, b) = draw(&file, 1, &mut Fixed);
    assert_eq!(path, "M 0 0 Q 100 200 200 0 Z");
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (0.0, 0.0, 0.1, 0.05));
    let (state, path, b) = draw(&file, 0, &mut Fixed);
    assert_eq!((state, path.as_str(), b.is_empty()), (State::Read, "", true));
}

/// `glyf` と `loca` がそろえばそれ、なければ `CFF `。
#[test]
fn chooses_the_table() {
    let truetype = [vec![], simple(&[&[(0, 0, true), (1, 0, true), (1, 1, true)]])];
    let cff = CffFont::new(&["endchar", "0 0 rmoveto 5 hlineto 6 vlineto endchar"]);
    let base = FontBuilder::new(1000, &[(500, 0); 2]);
    let both = base.clone().with_cff(&cff).with_glyf(&truetype, true);
    assert_eq!(draw(&both.build(), 1, &mut Fixed).1, "M 0 0 L 1 0 L 1 1 Z");
    assert_eq!(draw(&both.clone().without(b"loca").build(), 1, &mut Fixed).1, "M 0 0 L 5 0 L 5 6 Z");
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    for f in [base.clone(), base.clone().with_glyf(&truetype, true).without(b"glyf"), base.table(b"CFF ", vec![1, 0])] {
        let source = FontSource { key: FontKey([0; 32]), data: Arc::new(f.build()) };
        let set = FontSet::register(&b, &[source], u32::MAX).unwrap();
        assert!(Outlines::open(&b, set.face(FaceNo(0)).unwrap()).unwrap().is_none());
    }
}

/// 決めた差分を足し、呼ばれた順と渡された点を覚える。
#[derive(Default)]
struct Deltas {
    add: Vec<(u16, usize, f64, f64)>,
    seen: Vec<(u16, Vec<(f64, f64)>, Vec<u32>)>,
}

impl Vary for Deltas {
    fn vary(&mut self, _: &Budget<'_>, g: GlyphId, points: &mut [Point], contours: &[u32]) -> Result<(), Error> {
        self.seen.push((g.0, points.iter().map(|p| (p.x, p.y)).collect(), contours.to_vec()));
        for &(_, k, x, y) in self.add.iter().filter(|a| a.0 == g.0) {
            points[k].x += x;
            points[k].y += y;
        }
        Ok(())
    }
}

/// 差分は、単純な字形の点と仮の点、複合の字形の部品の位置に当たる。部品のずらしの差分は、変形のあとに足した形になる。
#[test]
fn deltas_move_points_origins_and_parts() {
    let tri: &[Pt] = &[(10, 0, true), (30, 0, true), (20, 40, false)];
    let glyphs = [
        vec![],
        simple(&[tri]),
        composite([10, 0, 30, 40], &[P::at(1, 100, 200).matrix(&[8192]), P::anchored(1, 1, 0), P::at(0, 9, 9)]),
    ];
    // 三角の左の余白は 4（xMin は 10）：原点は 6 にあり、輪郭は左へ 6 動く。複合の余白 7 は効かない
    let file = FontBuilder::new(1000, &[(500, 0), (510, 4), (520, 7)]).with_glyf(&glyphs, true).build();
    let mut d = Deltas::default();
    assert_eq!(draw(&file, 1, &mut d).1, "M 4 0 L 24 0 Q 14 40 4 0 Z");
    let origin = [(6.0, 0.0), (516.0, 0.0), (0.0, 0.0), (0.0, 0.0)];
    let points = [&[(10.0, 0.0), (30.0, 0.0), (20.0, 40.0)][..], &origin].concat();
    assert_eq!(d.seen, vec![(1, points.clone(), vec![3])]);

    let mut d = Deltas::default();
    let still = "M 102 200 L 112 200 Q 107 220 102 200 Z M 112 200 L 132 200 Q 122 240 112 200 Z";
    assert_eq!(draw(&file, 2, &mut d).1, still);
    // 頼まれた複合の字形が先、部品は使われる順に、使われるたびに
    assert_eq!(d.seen.iter().map(|s| s.0).collect::<Vec<_>>(), [2, 1, 1, 0]);
    // 部品の位置（点を合わせる部品は (0, 0)）のあとに仮の点（原点は 10 − 7）
    let places = [(100.0, 200.0), (0.0, 0.0), (9.0, 9.0), (3.0, 0.0), (523.0, 0.0), (0.0, 0.0), (0.0, 0.0)];
    assert_eq!((&d.seen[0].1[..], d.seen[0].2.len()), (&places[..], 0));
    // 空の字形も、仮の点 4 つで来る
    assert_eq!(d.seen[3], (0, vec![(0.0, 0.0), (500.0, 0.0), (0.0, 0.0), (0.0, 0.0)], vec![]));

    // 点 1 を (0.5, 1)、原点を 2、部品 0 の位置を (10, −20) 動かす。合わせる部品の位置と複合の原点の差分は効かない
    let add = vec![(1, 1, 0.5, 1.0), (1, 3, 2.0, 0.0), (2, 0, 10.0, -20.0), (2, 1, 77.0, 77.0), (2, 3, 77.0, 0.0)];
    let mut d = Deltas { add, ..Deltas::default() };
    let moved =
        "M 111 180 L 121.25 180.5 Q 116 200 111 180 Z M 121.25 180.5 L 141.75 181.5 Q 131.25 220.5 121.25 180.5 Z";
    assert_eq!(draw(&file, 2, &mut d).1, moved);
}
