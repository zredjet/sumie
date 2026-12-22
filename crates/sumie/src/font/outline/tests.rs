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
use crate::{FontKey, FontSource};
use std::sync::Arc;
use sumie_testkit::font_gen::FontBuilder;
use sumie_testkit::font_gen::glyph::{Cff as CffFont, Part as P, Pt, composite, simple};
use sumie_testkit::font_gen::naive::text;

/// 字形 `g` を読んだ答え：状態と、書体の単位の輪郭（[`text`]）と、箱。
fn draw(file: &[u8], g: u16, vary: &mut dyn Vary) -> (State, String, Rect) {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let source = FontSource { key: FontKey([0; 32]), data: Arc::new(file.to_vec()) };
    let set = FontSet::register(&b, &[source], u32::MAX).unwrap();
    let face = set.face(FaceNo(0)).unwrap();
    let outlines = Outlines::open(&b, face).unwrap().unwrap();
    let mut scratch = Scratch::new(&b);
    let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
    let out = outlines.draw(&b, &mut scratch, GlyphId(g), vary, &mut verbs, &mut coords).unwrap();
    (out.state, text(verbs.as_slice(), coords.as_slice(), face.record().upem), out.bounds)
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

/// 口が 1 度呼ばれたときの、字形・点・輪郭ごとの点の数。
type Seen = (u16, Vec<(f64, f64)>, Vec<u32>);

/// 決めた差分を足し、呼ばれた順と渡された点を覚える。
#[derive(Default)]
struct Deltas {
    add: Vec<(u16, usize, f64, f64)>,
    seen: Vec<Seen>,
}

impl Vary for Deltas {
    fn vary(&mut self, _: &Budget<'_>, g: GlyphId, points: &mut [Point], contours: &[u32]) -> Result<State, Error> {
        self.seen.push((g.0, points.iter().map(|p| (p.x, p.y)).collect(), contours.to_vec()));
        for &(_, k, x, y) in self.add.iter().filter(|a| a.0 == g.0) {
            points[k].x += x;
            points[k].y += y;
        }
        Ok(State::Read)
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

    // 点 1 を (0.5, 1)、原点を 2、部品 0 の位置を (10, −20) 動かす。合わせる部品の位置の差分は効かない。
    // 複合の原点を 77 動かせば、全部が左へ 77 動く
    let add = vec![(1, 1, 0.5, 1.0), (1, 3, 2.0, 0.0), (2, 0, 10.0, -20.0), (2, 1, 55.0, 55.0), (2, 3, 77.0, 0.0)];
    let mut d = Deltas { add, ..Deltas::default() };
    let moved = "M 34 180 L 44.25 180.5 Q 39 200 34 180 Z M 44.25 180.5 L 64.75 181.5 Q 54.25 220.5 44.25 180.5 Z";
    assert_eq!(draw(&file, 2, &mut d).1, moved);
}

/// 差分が原点を動かした分は、入れ子の中でも、どの字形も自分の分だけ左へずれる（部品の変形は、中のずれにも掛かる）。
#[test]
fn every_glyph_slides_by_its_own_origin() {
    let glyphs = [
        vec![],
        simple(&[&[(0, 0, true), (40, 0, true)]]),
        composite([0; 4], &[P::at(1, 0, 0)]),
        composite([0; 4], &[P::at(2, 100, 0).matrix(&[8192])]),
    ];
    let file = FontBuilder::new(1000, &[(500, 0); 4]).with_glyf(&glyphs, true).build();
    let at = |add| draw(&file, 3, &mut Deltas { add, ..Deltas::default() }).1;
    assert_eq!(at(vec![]), "M 100 0 L 120 0 Z");
    assert_eq!(at(vec![(1, 2, 8.0, 0.0)]), "M 96 0 L 116 0 Z");
    assert_eq!(at(vec![(2, 1, 8.0, 0.0)]), "M 96 0 L 116 0 Z");
    assert_eq!(at(vec![(3, 1, 8.0, 0.0)]), "M 92 0 L 112 0 Z");
    // 縦と、送りの先の点は効かない
    assert_eq!(at(vec![(2, 1, 8.0, 5.0), (3, 1, -8.0, 5.0), (3, 2, 9.0, 0.0)]), "M 104 0 L 124 0 Z");
}

/// 手間は、点・輪郭・部品の数だけ払う（置き場が伸び終わった、2 度目の読みで見る）。
#[test]
fn pays_by_the_counts() {
    let work = |glyphs: &[Vec<u8>], g: u16, bearing: i16| {
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let file = FontBuilder::new(1000, &vec![(500, bearing); glyphs.len()]).with_glyf(glyphs, true).build();
        let set =
            FontSet::register(&b, &[FontSource { key: FontKey([0; 32]), data: Arc::new(file) }], u32::MAX).unwrap();
        let outlines = Outlines::open(&b, set.face(FaceNo(0)).unwrap()).unwrap().unwrap();
        let mut scratch = Scratch::new(&b);
        let (mut verbs, mut coords) = (MVec::new(&b), MVec::new(&b));
        let mut last = 0;
        for _ in 0..2 {
            verbs.clear();
            coords.clear();
            let before = b.work();
            outlines.draw(&b, &mut scratch, GlyphId(g), &mut Fixed, &mut verbs, &mut coords).unwrap();
            last = b.work() - before;
        }
        last
    };
    // 旗がくり返さない点（曲線の上）
    let points = |n: i16| -> Vec<Pt> { (0..n).map(|k| (k * 3, k % 2 * 5, true)).collect() };
    let simple_work = |contours: &[&[Pt]]| work(&[simple(contours)], 0, 0);
    let (few, more) = (simple_work(&[&points(20)]), simple_work(&[&points(30)]));
    // 点 1 つ：旗・横・縦・曲線・箱の 5 度と、旗と点の置き場・書く命令と座標（どれも 16 バイトまで）
    let stored = (cost::OP_STEP + cost::fill(1)) + cost::fill(16) + 2 * (cost::OP_STEP + cost::copy(16));
    assert_eq!(more - few, 10 * (5 * cost::GLYPH_POINT + stored));
    // 横にずらすときは、点ごとにもう 1 度
    assert_eq!(work(&[simple(&[&points(20)])], 0, 9) - few, 20 * cost::OP_STEP);
    // 点のない輪郭 1 つ：終わりの番号・覚える数・曲線にする段
    let empty = simple_work(&[&points(20), &[], &[], &[]]);
    assert_eq!(empty - few, 3 * (3 * cost::OP_STEP + cost::copy(4)));
    // 部品 1 つ：その字形の全部と、部品の記録・位置と、点ごとの変形
    let part = P::at(0, 1, 0);
    let turned = |n: usize| work(&[simple(&[&points(20)]), composite([0; 4], &vec![part.clone(); n])], 1, 0);
    let record = cost::GLYPH_POINT + cost::OP_STEP + cost::copy(size_of::<GlyphPart>() as u64);
    let place = cost::OP_STEP + cost::copy(16) + 20 * cost::GLYPH_POINT;
    assert_eq!(turned(3) - turned(2), few - cost::GLYPH + record + place);
}
