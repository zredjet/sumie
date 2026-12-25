//! 縦の表の試験。原点と送りの値は、Chrome 159 に同じ形の書体（1 em が 1000、上下の高さが 900・250）を縦書きに描かせて測ったもの。

#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::glyph::{Cff, Part, USE_MY_METRICS, composite, simple};
use sumie_testkit::font_gen::vert::{vhea, vmtx, vorg};
use sumie_testkit::font_gen::{Be, FontBuilder};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::FaceNo;
use crate::fuzzing::{Check, font_verticals};
use std::sync::Arc;

const METRICS: [(u16, i16); 6] = [(900, 0), (1000, 50), (1100, 70), (1200, 90), (1300, 110), (900, 0)];
const ROWS: &[(u16, i16)] = &[(1, 700), (2, 760)];

fn block(bottom: i16, top: i16) -> [(i16, i16, bool); 4] {
    [(100, bottom, true), (100, top, true), (900, top, true), (900, bottom, true)]
}

/// 空・四角（上の端 600）・四角（500）・600 の四角を 250 下げた部品・丸（操作点が 800、曲線は 500）・空。
fn glyf(flags: u16) -> FontBuilder {
    let round = [(100, 0, true), (100, 200, true), (500, 800, false), (900, 200, true), (900, 0, true)];
    let shapes = [
        vec![],
        simple(&[&block(0, 600)]),
        simple(&[&block(100, 500)]),
        composite([100, -250, 900, 350], &[Part::at(1, 0, -250).flags(flags)]),
        simple(&[&round]),
        vec![],
    ];
    FontBuilder::new(1000, &[(1000, 100); 6]).with_glyf(&shapes, true)
}

/// 同じ形の CFF（部品の代わりに上の端が 300 の四角、丸は 3 次で、操作点が 800）。
fn cff() -> FontBuilder {
    let square = |bottom: i32, top: i32| {
        let h = top - bottom;
        format!("100 {bottom} rmoveto {h} vlineto 800 hlineto -{h} vlineto endchar")
    };
    let round = "100 0 rmoveto 200 vlineto 0 600 800 0 0 -600 rrcurveto -200 vlineto endchar";
    let list = ["endchar", &square(0, 600), &square(100, 500), &square(-200, 300), round, "endchar"];
    FontBuilder::new(1000, &[(1000, 100); 6]).with_cff(&Cff::new(&list))
}

/// 字形 1〜4 の、1000 px での（送り, 原点の高さ）と、壊れていた表。
fn read(f: &FontBuilder) -> (Vec<(f64, f64)>, Option<[u8; 4]>) {
    let source = crate::FontSource { key: crate::FontKey([0; 32]), data: Arc::new(f.build()) };
    let ask = crate::fuzzing::VarAsk {
        weight: 400.0,
        stretch: 100.0,
        style: (0, 0.0),
        size: 16.0,
        optical: true,
        substitute: false,
        settings: &[],
    };
    let (mut got, mut broken) = (Vec::new(), None);
    let out = font_verticals(&source, None, &[ask], 1..5, (1000.0, [900.0, 250.0]), &Never, &mut |a| {
        got.push((a.placed[0], a.placed[1]));
        broken = a.broken;
    });
    assert_eq!((out.check, out.glyphs), (Check::Ok, 4));
    (got, broken)
}

/// 表のない書体の値。
const PLAIN: [(f64, f64); 4] = [(1150.0, 900.0); 4];
/// `vmtx` だけの値（箱の上の端 ＋ 余白）。
const OVER: [(f64, f64); 4] = [(1000.0, 650.0), (1100.0, 570.0), (1200.0, 440.0), (1300.0, 910.0)];
const OVER_CFF: [(f64, f64); 4] = [(1000.0, 650.0), (1100.0, 570.0), (1200.0, 390.0), (1300.0, 910.0)];
/// `VORG` の値（番号 3 と 4 は既定）。
const LISTED: [(f64, f64); 4] = [(1000.0, 700.0), (1100.0, 760.0), (1200.0, 880.0), (1300.0, 880.0)];

#[test]
fn the_tables_decide_the_origin() {
    let full = |f: FontBuilder| f.with_vertical(&METRICS, 6);
    let own = || vorg(880, ROWS);
    assert_eq!(read(&glyf(0)), (PLAIN.to_vec(), None));
    assert_eq!(read(&full(glyf(0))), (OVER.to_vec(), None));
    // 部品の余白を使う印は、縦では見ない
    assert_eq!(read(&full(glyf(USE_MY_METRICS))), (OVER.to_vec(), None));
    // `glyf` の書体の `VORG` は見ない（壊れていても、壊れた表と言わない）
    assert_eq!(read(&full(glyf(0)).table(b"VORG", own())), (OVER.to_vec(), None));
    assert_eq!(read(&full(glyf(0)).table(b"VORG", vec![0])), (OVER.to_vec(), None));
    assert_eq!(read(&full(cff())), (OVER_CFF.to_vec(), None));
    assert_eq!(read(&full(cff()).table(b"VORG", own())), (LISTED.to_vec(), None));
    // 輪郭を `glyf` から読む書体なら、`CFF ` もあっても `VORG` は見ない
    let both = |f: FontBuilder| full(f).table(b"CFF ", vec![0; 4]).table(b"VORG", own());
    assert_eq!(read(&both(glyf(0))), (OVER.to_vec(), None));
    // `vmtx` がなければ、`VORG` だけあっても見ない
    assert_eq!(read(&cff().table(b"VORG", own())), (PLAIN.to_vec(), None));
    // 輪郭の表のない書体の `VORG` も見る
    let bare = || full(FontBuilder::new(1000, &[(1000, 100); 6]));
    let empty: Vec<_> = METRICS[1..5].iter().map(|m| (f64::from(m.0), f64::from(m.1))).collect();
    assert_eq!(read(&bare()), (empty, None));
    assert_eq!(read(&bare().table(b"VORG", own())), (LISTED.to_vec(), None));
    // `glyf` と `loca` の片方しかない書体の輪郭は `CFF ` から読むので、`VORG` も見る
    for tag in [b"glyf", b"loca"] {
        assert_eq!(read(&full(cff()).table(tag, vec![0; 28]).table(b"VORG", own())), (LISTED.to_vec(), None));
    }
}

/// 組が字形より少なければ、送りは最後の組のもので、余白は字形ごと。多ければ、字形の数まで。
#[test]
fn fewer_pairs_than_glyphs() {
    let mut want = OVER;
    want[2].0 = 1100.0;
    want[3].0 = 1100.0;
    assert_eq!(read(&glyf(0).with_vertical(&METRICS, 3)), (want.to_vec(), None));
    want.iter_mut().for_each(|w| w.0 = 900.0);
    assert_eq!(read(&glyf(0).with_vertical(&METRICS, 1)), (want.to_vec(), None));
    let more = glyf(0).with_vertical(&METRICS, 6).table(b"vhea", vhea(u16::MAX));
    assert_eq!(read(&more), (OVER.to_vec(), None));
    // 余りのバイトは読まない
    let loose = [vmtx(&METRICS, 6), vec![9; 5]].concat();
    assert_eq!(read(&glyf(0).with_vertical(&METRICS, 6).table(b"vmtx", loose)), (OVER.to_vec(), None));
}

/// `vhea` か `vmtx` が壊れていれば、縦の表のない書体と同じ値になり、壊れた表の名前が残る。
#[test]
fn broken_metrics_are_as_if_absent() {
    let full = || cff().with_vertical(&METRICS, 6).table(b"VORG", vorg(880, ROWS));
    let plain = |f: FontBuilder, tag: &[u8; 4]| assert_eq!(read(&f), (PLAIN.to_vec(), Some(*tag)));
    plain(full().without(b"vhea"), b"vhea");
    plain(full().without(b"vmtx"), b"vmtx");
    plain(full().table(b"vhea", vhea(0)), b"vhea");
    plain(full().table(b"vhea", vhea(6)[..35].to_vec()), b"vhea");
    plain(full().table(b"vhea", vec![0; 1]), b"vhea");
    let version = |major: u16| [&major.to_be_bytes()[..], &vhea(6)[2..]].concat();
    plain(full().table(b"vhea", version(0)), b"vhea");
    plain(full().table(b"vhea", version(2)), b"vhea");
    // 下の桁は見ない（1.0・1.1 のほかも）
    for minor in [0, 0x1000, 0xffff_u16] {
        let t = [&[0, 1][..], &minor.to_be_bytes(), &vhea(6)[4..]].concat();
        assert_eq!(read(&full().table(b"vhea", t)), (LISTED.to_vec(), None));
    }
    // 全部の字形の分に 1 バイトでも足りなければ、使わない
    for pairs in [6u16, 2, 1] {
        let t = vmtx(&METRICS, pairs.into());
        let f = full().table(b"vhea", vhea(pairs));
        assert_eq!(read(&f.clone().table(b"vmtx", t.clone())).1, None, "{pairs}");
        plain(f.table(b"vmtx", t[..t.len() - 1].to_vec()), b"vmtx");
    }
}

/// `VORG` が壊れていれば、`VORG` のない書体と同じ値になる。
#[test]
fn a_broken_vorg_is_as_if_absent() {
    let full = |t: Vec<u8>| cff().with_vertical(&METRICS, 6).table(b"VORG", t);
    let over = |t: Vec<u8>| assert_eq!(read(&full(t)), (OVER_CFF.to_vec(), Some(*b"VORG")));
    over(vorg(880, &[(4, 640), (3, 650), (2, 760), (1, 700)]));
    over(vorg(880, &[(1, 700), (1, 710), (2, 760)]));
    over(vorg(880, &[(1, 700), (2, 760), (2, 760)]));
    // 払いの塊（1,024 個）の境でも、前の記録と比べる
    let long: Vec<(u16, i16)> = (0..3000).map(|g| (g, 0)).collect();
    for k in [1, 1023, 1024, 1025, 2047, 2048, 2999] {
        let mut rows = long.clone();
        rows[k].0 = rows[k - 1].0;
        over(vorg(880, &rows));
        rows[k].0 = 0;
        over(vorg(880, &rows));
    }
    let good = vorg(880, ROWS);
    (1..good.len()).for_each(|n| over(good[..n].to_vec()));
    let version = |major: u16| [&major.to_be_bytes()[..], &good[2..]].concat();
    over(version(0));
    over(version(2));
    over([&good[..6], &[0, 3], &good[8..]].concat());
    // 数より後ろのバイトは読まない。下の桁の版も見ない（Chrome は 1.1 の `@font-face` の `VORG` を捨てる。本物の書体にはない）
    assert_eq!(read(&full([&good[..], &[0; 7]].concat())), (LISTED.to_vec(), None));
    assert_eq!(read(&full([&[0, 1, 0, 1], &good[4..]].concat())), (LISTED.to_vec(), None));
    // 記録が 0 個なら、全部が既定
    let all = LISTED.map(|v| (v.0, -20.0));
    assert_eq!(read(&full(vorg(-20, &[]))), (all.to_vec(), None));
}

/// 65,535 個の字形と記録：どの番号も自分の値を引き、手間は式のとおり。字形の数の外は値がない。
#[test]
fn every_record_is_found() {
    let n = u16::MAX;
    let rows: Vec<(u16, i16)> = (0..n).filter(|g| g % 3 != 1).map(|g| (g, g as i16)).collect();
    let metrics = vec![(7, -7); usize::from(n)];
    let side = Be::new().u16(1000).i16(0).zeros(2 * (usize::from(n) - 1)).0;
    let f = FontBuilder::with_long_metrics(1000, &metrics, 1)
        .table(b"hmtx", side)
        .with_cff(&Cff::new(&["endchar"]))
        .with_vertical(&metrics, 1)
        .table(b"VORG", vorg(-9, &rows));
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let source = crate::FontSource { key: crate::FontKey([0; 32]), data: Arc::new(f.build()) };
    let set = crate::FontSet::register(&b, core::slice::from_ref(&source), u32::MAX).unwrap();
    let start = b.work();
    let v = VertTables::open(&b, set.face(FaceNo(0)).unwrap()).unwrap();
    assert_eq!(b.work() - start, cost::OP_STEP + cost::vert_rows(rows.len() as u64));
    let start = b.work();
    for g in 0..n {
        let origin = if g % 3 == 1 { -9 } else { g as i16 };
        assert_eq!(v.glyph(&b, GlyphId(g)).unwrap(), Some(VertGlyph::At { advance: 7, origin }));
    }
    assert_eq!(v.glyph(&b, GlyphId(n)).unwrap(), None);
    assert_eq!(b.work() - start, cost::vert_glyph(rows.len() as u64) * (u64::from(n) + 1));
    // 式そのもの：確かめるのは記録 1 つで 2 単位、引くのは見る記録（⌈log₂ (n + 1)⌉ 個）1 つで 8 単位と、決まった 5 単位
    assert_eq!(cost::vert_rows(1000), 2000);
    assert_eq!([0, 1, 65_535].map(cost::vert_glyph), [5, 13, 133]);
}

/// 大きさと 1 em の単位の掛け方。上下の高さと箱は、そのまま使う。
#[test]
fn values_scale_with_the_size() {
    let f = FontBuilder::new(2048, &[(0, 0); 2]).with_cff(&Cff::new(&["endchar", "endchar"]));
    let source = crate::FontSource { key: crate::FontKey([0; 32]), data: Arc::new(f.build()) };
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let set = crate::FontSet::register(&b, core::slice::from_ref(&source), u32::MAX).unwrap();
    let v = VertTables::open(&b, set.face(FaceNo(0)).unwrap()).unwrap();
    let ink = Rect { x0: 0.0, y0: -1.0, x1: 1.0, y1: 0.75 };
    let place = |g, ink: &Rect| v.place(g, 64.0, (57.0, 13.0), ink);
    assert_eq!(place(VertGlyph::FromHeights, &ink), (70.0, 57.0));
    assert_eq!(place(VertGlyph::At { advance: 2048, origin: -512 }, &ink), (64.0, -16.0));
    assert_eq!(place(VertGlyph::OverInk { advance: 1024, bearing: 256 }, &ink), (32.0, 56.0));
    // 描くもののない字形の上の端は 0
    assert_eq!(place(VertGlyph::OverInk { advance: 1024, bearing: 256 }, &Rect::EMPTY), (32.0, 8.0));
}
