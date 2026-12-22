//! `glyf`・`loca` の読みの試験。値は、手で求めたものと、同じ書体を CoreText に描かせたもの（どちらでもないものはそう書く）。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::FontBuilder;
use sumie_testkit::font_gen::glyph::{
    Part as P, Pt, SCALED_OFFSET, UNSCALED_OFFSET, USE_MY_METRICS, composite, simple,
};

use super::*;
use crate::cancel::Never;
use crate::fuzzing::{Check, GlyphState, font_outlines};
use std::sync::Arc;
use sumie_testkit::font_gen::naive::text;

const TRIANGLE: &[Pt] = &[(100, 0, true), (300, 0, true), (200, 250, true)];
const SQUARE: &[Pt] = &[(0, 0, true), (100, 0, true), (100, 100, true), (0, 100, true)];

/// `g` 番の字形の、状態と書体の単位の輪郭。
fn draw(file: &[u8], upem: u16, g: u16) -> (GlyphState, String) {
    let source = crate::FontSource { key: crate::FontKey([0; 32]), data: Arc::new(file.to_vec()) };
    let mut got = None;
    let one = u32::from(g)..u32::from(g) + 1;
    let out = font_outlines(&source, None, one, &Never, &mut |o| got = Some((o.state, text(o.verbs, o.coords, upem))));
    assert_eq!((out.check, out.glyphs), (Check::Ok, 1));
    got.unwrap()
}

/// 0 番が空、1 番が三角、2 番が四角、3 番から後ろが `more` の書体（左の余白は xMin と同じ）の、`g` 番の答え。
fn with(more: &[Vec<u8>], g: u16) -> (GlyphState, String) {
    let glyphs = [&[vec![], simple(&[TRIANGLE]), simple(&[SQUARE])], more].concat();
    let metrics: Vec<_> = glyphs.iter().map(|d| (500, i16_at(d, 2).unwrap_or(0))).collect();
    draw(&FontBuilder::new(1000, &metrics).with_glyf(&glyphs, true).build(), 1000, g)
}

fn parts(p: &[P]) -> (GlyphState, String) {
    with(&[composite([0; 4], p)], 3)
}

/// 部品の置き方。CoreText と同じ値（回す行列の、ずらしにも掛ける形だけは OpenType の式どおり）。
#[test]
fn parts_are_turned_then_placed() {
    let ok = |p: &[P], want: &str| assert_eq!(parts(p), (GlyphState::Read, want.into()));
    ok(&[P::at(1, 10, -300)], "M 110 -300 L 310 -300 L 210 -50 Z");
    ok(&[P::at(1, 50, 60).matrix(&[8192])], "M 100 60 L 200 60 L 150 185 Z");
    ok(&[P::at(1, 50, 60).matrix(&[8192, 16384])], "M 100 60 L 200 60 L 150 310 Z");
    // xx・yx・xy・yy ＝ 0.5・0.25・−0.125・1
    let m = [8192, 4096, -2048, 16384];
    ok(&[P::at(1, 50, 60).matrix(&m)], "M 100 85 L 200 135 L 118.75 360 Z");
    ok(&[P::at(1, 50, 60).matrix(&[8192]).flags(SCALED_OFFSET)], "M 75 30 L 175 30 L 125 155 Z");
    ok(&[P::at(1, 50, 60).matrix(&[8192]).flags(SCALED_OFFSET | UNSCALED_OFFSET)], "M 100 60 L 200 60 L 150 185 Z");
    ok(&[P::at(1, 50, 60).matrix(&m).flags(SCALED_OFFSET)], "M 67.5 97.5 L 167.5 147.5 L 86.25 372.5 Z");
    // 親の 2 番の点 (100, 100) に、部品の 2 番の点 (200, 250) を合わせる
    ok(&[P::at(2, 0, 0), P::anchored(1, 2, 2)], "M 0 0 L 100 0 L 100 100 L 0 100 Z M 0 -150 L 200 -150 L 100 100 Z");
    // 親の点は置いたあとの所、部品の点は変形したあとの所（CoreText は別の値になる。仕様の文どおり）
    ok(
        &[P::at(2, 50, 60), P::anchored(1, 2, 1).matrix(&[8192])],
        "M 50 60 L 150 60 L 150 160 L 50 160 Z M 50 160 L 150 160 L 100 285 Z",
    );
}

/// 入れ子の中を組み終えてから、外の変形を掛ける。
#[test]
fn nested_parts_turn_together() {
    let inner = composite([0; 4], &[P::at(1, 0, 0), P::at(2, 300, 0)]);
    let outer = composite([0; 4], &[P::at(3, 10, 20).matrix(&[8192]), P::at(2, 0, 0)]);
    let want = "M 60 20 L 160 20 L 110 145 Z M 160 20 L 210 20 L 210 70 L 160 70 Z M 0 0 L 100 0 L 100 100 L 0 100 Z";
    assert_eq!(with(&[inner, outer], 4), (GlyphState::Read, want.into()));
}

/// 点の合わせは、その複合の字形が置いた点だけを数える（外の字形が先に置いた点は数えない）。
#[test]
fn anchors_count_from_the_inner_glyph() {
    // 内側：四角と、その 2 番の点 (100, 100) に 0 番の点 (100, 0) を合わせた三角
    let inner = composite([0; 4], &[P::at(2, 0, 0), P::anchored(1, 2, 0)]);
    let outer = composite([0; 4], &[P::at(1, 1000, 0), P::at(3, 10, 20)]);
    let want = "M 1100 0 L 1300 0 L 1200 250 Z M 10 20 L 110 20 L 110 120 L 10 120 Z M 110 120 L 310 120 L 210 370 Z";
    assert_eq!(with(&[inner, outer], 4), (GlyphState::Read, want.into()));
}

/// 単純な字形は、部品のときも、自分の左の余白へ横にずれる。複合の字形そのものはずれない（macOS のシステムの書体と CoreText で
/// 確かめた決め）。
#[test]
fn simple_glyphs_sit_on_their_bearing() {
    let glyphs = [
        vec![],
        simple(&[TRIANGLE]),
        composite([100, 0, 300, 250], &[P::at(1, 0, 0)]),
        composite([100, 0, 300, 250], &[P::at(1, 0, 0).flags(USE_MY_METRICS)]),
    ];
    let font = FontBuilder::new(1000, &[(500, 0), (500, 130), (500, 0), (500, 0)]).with_glyf(&glyphs, true);
    for g in 1..4 {
        assert_eq!(draw(&font.build(), 1000, g).1, "M 130 0 L 330 0 L 230 250 Z", "{g}");
    }
    // 余白を読めなければずらさない
    assert_eq!(draw(&font.clone().without(b"hmtx").build(), 1000, 1).1, "M 100 0 L 300 0 L 200 250 Z");
}

/// 壊れた字形は空になる（部品が 1 つでも壊れていれば、字形の全部が）。
#[test]
fn broken_glyphs_are_empty() {
    let broken = (GlyphState::Broken, String::new());
    let good = P::at(1, 0, 0);
    assert_eq!(parts(&[good.clone(), P::at(99, 0, 0)]), broken);
    assert_eq!(parts(&[good.clone(), P::anchored(1, 3, 0)]), broken);
    assert_eq!(parts(&[good.clone(), P::anchored(1, 2, 3)]), broken);
    let mut cut = simple(&[TRIANGLE]);
    cut.pop();
    assert_eq!(with(&[cut.clone(), composite([0; 4], &[good, P::at(3, 0, 0)])], 3), broken);
    assert_eq!(with(&[cut, composite([0; 4], &[P::at(1, 0, 0), P::at(3, 0, 0)])], 4), broken);
    // 頭だけ・頭が途中で切れた
    assert_eq!(with(&[vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0]], 3), broken);
    assert_eq!(with(&[vec![0xff, 0xff, 0]], 3), broken);
    assert_eq!(with(&[], 3), broken);
}

/// 位置の表：2 バイトと 4 バイト・逆順・表の外・終わりの位置がない。
#[test]
fn locations() {
    let glyphs = [vec![], simple(&[TRIANGLE]), simple(&[SQUARE])];
    let font = |long| FontBuilder::new(1000, &[(500, 0), (500, 100), (500, 0)]).with_glyf(&glyphs, long);
    let square = (GlyphState::Read, "M 0 0 L 100 0 L 100 100 L 0 100 Z");
    let read = |f: &FontBuilder, g| draw(&f.build(), 1000, g);
    let same = |got: (GlyphState, String), want: (GlyphState, &str)| assert_eq!((got.0, got.1.as_str()), want);
    same(read(&font(true), 2), square);
    same(read(&font(false), 2), square);
    let at = |v: [u32; 4]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
    let size = u32::try_from(glyphs[1].len().next_multiple_of(4)).unwrap();
    // 終わりの位置が切れていれば、表の終わりまで
    same(read(&font(true).table(b"loca", at([0, 0, size, 0])[..12].to_vec()), 2), square);
    same(read(&font(true).table(b"loca", at([0, 0, size, u32::MAX])), 2), square);
    // 同じ位置は空、戻るものと表の外から始まるものは壊れている
    same(read(&font(true).table(b"loca", at([0, 0, size, size])), 2), (GlyphState::Read, ""));
    same(read(&font(true).table(b"loca", at([0, 0, size, size - 1])), 2), (GlyphState::Broken, ""));
    same(read(&font(true).table(b"loca", at([0, 0, 9999, 10000])), 2), (GlyphState::Broken, ""));
    same(read(&font(true).table(b"loca", at([0, 0, 9999, 9999])), 2), (GlyphState::Read, ""));
}

/// 上限：入れ子 16・部品 1,024 はよく、1 つ超えると空になる。
#[test]
fn limits() {
    // 3 番から後ろが、1 つ前の字形を部品にする：n 番の入れ子は n − 2 段
    let chain: Vec<_> = (0..17).map(|k| composite([0; 4], &[P::at(if k == 0 { 1 } else { k + 2 }, 1, 0)])).collect();
    assert_eq!(with(&chain, 18), (GlyphState::Read, "M 116 0 L 316 0 L 216 250 Z".into()));
    assert_eq!(with(&chain, 19).0, GlyphState::TooComplex);
    let many = |n: usize| composite([0; 4], &vec![P::at(0, 0, 0); n]);
    assert_eq!((MAX_NESTING, MAX_PARTS), (16, 1024));
    assert_eq!(parts(&vec![P::at(0, 0, 0); 1024]).0, GlyphState::Read);
    assert_eq!(parts(&vec![P::at(0, 0, 0); 1025]).0, GlyphState::TooComplex);
    // 入れ子の中も合わせて数える
    assert_eq!(with(&[many(1022), composite([0; 4], &[P::at(3, 0, 0), P::at(0, 0, 0)])], 4).0, GlyphState::Read);
    assert_eq!(with(&[many(1023), composite([0; 4], &[P::at(3, 0, 0), P::at(0, 0, 0)])], 4).0, GlyphState::TooComplex);
    // 点のない輪郭も、輪郭の数に入れる
    let hollow = simple(&[&[SQUARE][..], &vec![&[][..]; 32_766]].concat());
    let twice = |more: P| [hollow.clone(), composite([0; 4], &[P::at(3, 0, 0), P::at(3, 0, 0), P::at(2, 0, 0), more])];
    assert_eq!(with(&twice(P::at(2, 0, 0)), 4).0, GlyphState::Read);
    assert_eq!(with(&[&twice(P::at(5, 0, 0))[..], &[simple(&[SQUARE, SQUARE])]].concat(), 4).0, GlyphState::TooComplex);
    // 自分を部品にする字形
    assert_eq!(parts(&[P::at(3, 0, 0)]).0, GlyphState::TooComplex);
}
