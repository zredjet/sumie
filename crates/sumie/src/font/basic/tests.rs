//! 基本の表の試験。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::indexing_slicing)]

use sumie_testkit::font_gen::FontBuilder;

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::sfnt::Container;

fn record(file: &[u8]) -> Option<FaceRecord> {
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    FaceRecord::read(file, Container::read(file)?.tables(&b, 0).unwrap()?, 0, 0)
}

const METRICS: &[(u16, i16)] = &[(500, 10), (600, -20), (600, 30), (600, -40)];

#[test]
fn reads_the_basics() {
    let file = FontBuilder::with_long_metrics(2048, METRICS, 2).build();
    let r = record(&file).unwrap();
    assert_eq!((r.upem, r.glyphs, r.long_metrics, r.loca_format), (2048, 4, 2, 0));
    let f = Face::new(&file, &r);
    let got: Vec<_> = (0..5).map(|g| (f.advance(GlyphId(g)), f.left_bearing(GlyphId(g)))).collect();
    let want: Vec<_> = METRICS.iter().map(|&(a, b)| (Some(a), Some(b))).chain([(None, None)]).collect();
    assert_eq!(got, want);
    assert_eq!(f.table(Table::Hmtx).unwrap().len(), 2 * 4 + 2 * 2);
}

/// 要る表がない・短い・upem か字形の数が 0 の書体は読まない。
#[test]
fn broken_faces_are_refused() {
    let good = FontBuilder::new(1000, METRICS);
    assert!(record(&good.build()).is_some());
    for tag in [b"head", b"maxp", b"hhea"] {
        assert_eq!(record(&good.clone().without(tag).build()), None);
        assert_eq!(record(&good.clone().table(tag, vec![0; 5]).build()), None);
    }
    assert_eq!(record(&FontBuilder::new(0, METRICS).build()), None);
    assert_eq!(record(&FontBuilder::new(1000, &[]).build()), None);
    // 仕様の範囲の外の upem は、0 でなければ使う
    assert_eq!(record(&FontBuilder::new(1, METRICS).build()).unwrap().upem, 1);
    assert_eq!(record(&FontBuilder::new(u16::MAX, METRICS).build()).unwrap().upem, u16::MAX);
}

/// `hmtx` がない・短い・組の数が嘘。
#[test]
fn metrics_that_lie() {
    let read = |b: &FontBuilder, g| {
        let file = b.build();
        let r = record(&file).unwrap();
        let f = Face::new(&file, &r);
        (f.advance(GlyphId(g)), f.left_bearing(GlyphId(g)))
    };
    let good = FontBuilder::new(1000, METRICS);
    assert_eq!(read(&good.clone().without(b"hmtx"), 0), (None, None));
    // 4 組と言うが、2 組と半分しかない：送りは手元の最後の組のもの、余白はない（切れた組の送りを余白と読まない）
    let short = good.clone().table(b"hmtx", vec![1, 0, 0, 1, 2, 0, 0, 2, 3, 0]);
    assert_eq!(read(&short, 1), (Some(0x200), Some(2)));
    assert_eq!((read(&short, 2), read(&short, 3)), ((Some(0x200), None), (Some(0x200), None)));
    let half = good.clone().table(b"hmtx", vec![1, 0]);
    assert_eq!(read(&half, 0), (None, None));
    // 組の数が字形より多い（余りは使わない）・0（送りがない）
    let mut hhea = vec![0u8; 36];
    hhea[34..].copy_from_slice(&u16::MAX.to_be_bytes());
    assert_eq!(read(&good.clone().table(b"hhea", hhea), 3), (Some(600), Some(-40)));
    assert_eq!(read(&good.table(b"hhea", vec![0; 36]), 0), (None, Some(500)));
}
