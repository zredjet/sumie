//! 木の中の文字の表の試験：項目の順・範囲・図形の節との見分け。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::mem::MVec;

/// 並びを凍らせる。
fn frozen<T: Plain>(v: &[T]) -> Frozen<T> {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut m = MVec::with_capacity(&b, v.len()).unwrap();
    m.append_slice(v).unwrap();
    m.freeze()
}

fn glyph(outline: u32) -> GlyphItem {
    GlyphItem { outline: OutlineNo(outline), linear: LinearNo(0), x: f64::from(outline), y: 0.0 }
}

fn line(look: u32, before: u32) -> TextLine {
    TextLine { look, before, verbs: [0; 2], coords: [0; 2] }
}

/// 項目を短い字で：字形は輪郭の番号の並び、線は `L` と見た目の番号。
fn spell(parts: &TextParts, p: &GlyphPiece) -> String {
    let run = GlyphRun { parts, glyphs: parts.glyphs.as_slice(), pieces: parts.pieces.as_slice() };
    run.piece_items(p)
        .map(|i| match i {
            PieceItem::Glyphs(g) => {
                assert!(!g.is_empty());
                g.iter().map(|g| g.outline.0.to_string()).collect::<Vec<_>>().join("")
            }
            PieceItem::Line(l) => format!("L{}", l.look),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 線の項目は、書いた番号の字形の前に挟まる。番号がかけらの外なら端に置く。
#[test]
fn lines_sit_between_glyphs_in_drawing_order() {
    let mut parts = TextParts::EMPTY;
    parts.glyphs = frozen(&(0..6).map(glyph).collect::<Vec<_>>());
    parts.lines = frozen(&[line(7, 2), line(8, 2), line(9, 5), line(1, 0), line(2, 3), line(3, 99)]);
    let all = |g: [u32; 2], l: [u32; 2]| spell(&parts, &GlyphPiece { glyphs: g, lines: l });
    // 線なし（M5 の形）・下線と上線 → 字 → 取り消し線（M6 の形）
    assert_eq!(all([0, 6], [0, 0]), "012345");
    assert_eq!(all([2, 3], [0, 3]), "L7 L8 234 L9");
    // 字の途中・かけらの前と後ろの外・字のないかけら・何もないかけら
    assert_eq!(all([2, 3], [3, 3]), "L1 2 L2 34 L3");
    assert_eq!(all([2, 0], [0, 2]), "L7 L8");
    assert_eq!(all([2, 0], [0, 0]), "");
    // 表の外の範囲は空
    assert_eq!(all([4, 9], [0, 0]), "");
    assert_eq!(all([u32::MAX, u32::MAX], [u32::MAX, 1]), "");
}

/// 線の項目の数は、かけらの範囲の始めから終わりまで。
#[test]
fn line_count_spans_the_pieces() {
    let mut parts = TextParts::EMPTY;
    let piece = |lines| GlyphPiece { glyphs: [0, 0], lines };
    let pieces = [piece([4, 2]), piece([6, 0]), piece([6, 3])];
    parts.pieces = frozen(&pieces);
    let run = |r| GlyphRun { parts: &parts, glyphs: &[], pieces: part(&pieces, r) };
    assert_eq!(run([0, 3]).line_count(), 5);
    assert_eq!(run([1, 1]).line_count(), 0);
    assert_eq!(run([2, 1]).line_count(), 3);
    assert_eq!(run([0, 0]).line_count(), 0);
}

/// 木から読む口：字形の並びの節はパスとして読めず、図形の節は字形の並びとして読めない。輪郭と変形は番号で引く。
#[test]
fn glyph_nodes_are_not_paths() {
    let src = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"><path d=\"M1 2L3 4\"/></svg>";
    let doc = crate::parse(src.as_bytes(), &crate::ParseOptions::DEFAULT, &Never).unwrap();
    let mut tree = doc.build(&crate::Resources::NONE, &Never).unwrap();
    let shape = tree.nodes.as_slice()[0];
    assert!(tree.glyph_run(&shape).is_none());
    assert_eq!(tree.path(&shape).coords, &[1.0, 2.0, 3.0, 4.0]);
    let before = tree.held_bytes();
    assert_eq!(tree.text.table_bytes(), 0, "文字のない木は何も持たない");

    let bounds = Rect { x0: 1.0, y0: 2.0, x1: 3.0, y1: 4.0 };
    tree.text.outlines =
        frozen(&[OutlineRec { verbs: [0, 2], coords: [0, 4], bounds, synth: Synth { slant: 0, bold: 0 } }]);
    tree.text.verbs = frozen(tree.verbs.as_slice());
    tree.text.coords = frozen(&[5.0, 6.0, 7.0, 8.0]);
    tree.text.linears = frozen(&[LinearRec([10.0, 0.0, 0.0, -10.0])]);
    tree.text.glyphs = frozen(&[glyph(0), glyph(1)]);
    tree.text.pieces = frozen(&[GlyphPiece { glyphs: [0, 2], lines: [0, 0] }]);
    let node = PathNode { shape: SHAPE_GLYPHS, verbs: [0, 2], coords: [0, 1], ..shape };
    assert!(tree.path(&node).verbs.is_empty() && tree.path(&node).coords.is_empty());
    let run = tree.glyph_run(&node).unwrap();
    assert_eq!((run.glyphs.len(), run.pieces.len(), run.line_count()), (2, 1, 0));
    let empty = PathNode { verbs: [0, 0], coords: [0, 0], ..node };
    assert_eq!([shape, node, empty].map(|n| tree.drawn_count(&n)), [1, 2, 1]);
    let (rec, path) = tree.outline(run.glyphs[0].outline).unwrap();
    assert_eq!((rec.bounds, path.coords), (bounds, &[5.0, 6.0, 7.0, 8.0][..]));
    assert!(tree.outline(run.glyphs[1].outline).is_none(), "表の外の番号");
    assert_eq!(tree.linear(run.glyphs[0].linear), Some([10.0, 0.0, 0.0, -10.0]));
    assert_eq!(tree.linear(LinearNo(1)), None);
    assert_eq!(tree.held_bytes() - before, tree.text.table_bytes());
    assert_eq!(
        tree.text.table_bytes(),
        (size_of::<OutlineRec>() + size_of::<LinearRec>() + 2 * size_of::<GlyphItem>() + size_of::<GlyphPiece>())
            as u64
            + 2
            + 4 * 8
    );
}

/// 節の大きさは変えない（`doc::weights` の見積もりの定数と結び付いている。変えると、文字のない文書の見積もりが全部動く）。
#[test]
fn the_node_keeps_its_size() {
    assert_eq!(size_of::<PathNode>(), 272);
}
