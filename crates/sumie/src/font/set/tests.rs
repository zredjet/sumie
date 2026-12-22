//! フォントの集まりの試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects
)]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use sumie_testkit::alloc::measure;
use sumie_testkit::font_gen::{Be, FontBuilder, collection};

use super::*;
use crate::cancel::Never;
use crate::font::GlyphId;

fn font() -> FontBuilder {
    FontBuilder::new(1000, &[(500, 0), (600, 1)])
}

fn source(k: u8, data: &Arc<Vec<u8>>) -> FontSource {
    FontSource { key: FontKey([k; 32]), data: data.clone() }
}

fn set(sources: &[FontSource]) -> FontSet {
    FontSet::new(sources, &FontLimits::DEFAULT, &Never).unwrap()
}

/// バイト列は写さずに共有し、集まりを捨てれば返す。持ち続ける量はヒープの増えと同じ。
#[test]
fn shares_the_bytes() {
    let mut file = font().build();
    file.resize(1 << 20, 0);
    let data = Arc::new(file);
    let sources = [source(1, &data), source(2, &data)];
    assert_eq!(Arc::strong_count(&data), 3);
    let (set, heap) = measure(|| set(&sources));
    assert_eq!(Arc::strong_count(&data), 5);
    assert!(!set.is_empty());
    assert_eq!(u64::try_from(heap.current).unwrap(), set.held_bytes());
    assert!(set.held_bytes() < 4096, "{}", set.held_bytes());
    drop(sources);
    drop(set);
    assert_eq!(Arc::strong_count(&data), 1);
}

#[test]
fn empty_set_allocates_nothing() {
    let (set, heap) = measure(|| set(&[]));
    assert!(set.is_empty() && set.faces().is_empty());
    assert_eq!((set.held_bytes(), set.report().skipped().len(), heap.count), (0, 0, 0));
}

/// 渡した順・TTC は中の順に登録し、壊れたものは理由つきで飛ばす。番号は元の番号のまま。
#[test]
fn registers_in_order_and_skips_the_broken() {
    let one = Arc::new(font().build());
    let broken = FontBuilder::new(0, &[(1, 1)]);
    let ttc =
        Arc::new(collection(&[font(), broken.clone(), FontBuilder::new(2048, &[(7, 0)]), font().version(b"typ1")]));
    let junk = Arc::new(b"not a font".to_vec());
    let empty = Arc::new(collection(&[]));
    let bad = Arc::new(broken.build());
    let s = set(&[source(1, &ttc), source(2, &junk), source(3, &one), source(4, &empty), source(5, &bad)]);
    let id = |k: u8, index| FaceId { key: FontKey([k; 32]), index };
    assert_eq!(s.faces(), [id(1, 0), id(1, 2), id(3, 0)]);
    let skipped: Vec<_> = s.report().skipped().map(|x| (x.key.0[0], x.index, x.reason)).collect();
    assert_eq!(
        skipped,
        [
            (1, Some(1), SkipReason::BrokenFace),
            (1, Some(3), SkipReason::BrokenFace),
            (2, None, SkipReason::NotAFont),
            (4, None, SkipReason::EmptyCollection),
            (5, Some(0), SkipReason::BrokenFace),
        ]
    );
    // 番号から、その書体を読める
    let face = |n| s.face(FaceNo(n)).map(|f| (f.record().upem, f.advance(GlyphId(0))));
    assert_eq!([face(0), face(1), face(2)], [Some((1000, Some(500))), Some((2048, Some(7))), Some((1000, Some(500)))]);
    assert_eq!(face(3), None);
    assert_eq!(face(u32::MAX), None);
    // 書体が 1 つも登録できなければ空
    let s = set(&[source(2, &junk), source(5, &bad)]);
    assert!(s.is_empty());
    assert_eq!(s.report().skipped().len(), 2);
}

/// 1 つの TTC の書体の数の頭打ち：超えた分だけ飛ばし、集まりは断らない。
#[test]
fn a_huge_collection_is_cut() {
    let file = font().build();
    let at = 12 + 4 * 300;
    // 同じ書体を 300 回指す（表の位置はファイルの頭からなので、書体を頭に置く形に直す）
    let mut b = Be::new().bytes(b"ttcf").u16(1).u16(0).u32(300);
    for _ in 0..300 {
        b = b.u32(at);
    }
    let mut f = file.clone();
    for row in 0..4 {
        let k = 12 + 16 * row + 8;
        let old = u32::from_be_bytes(f[k..k + 4].try_into().unwrap());
        f[k..k + 4].copy_from_slice(&(old + at).to_be_bytes());
    }
    let s = set(&[source(9, &Arc::new(b.bytes(&f).0)), source(8, &Arc::new(file))]);
    assert_eq!(s.faces().len(), 257);
    let skipped: Vec<_> = s.report().skipped().map(|x| (x.index, x.reason)).collect();
    assert_eq!(skipped, [(Some(256), SkipReason::TooManyFaces)]);
}

/// TTC の書体の並びが途中で切れている：ある分は登録し、そこから後ろをまとめて 1 件載せる。
#[test]
fn a_cut_collection_says_where_it_stops() {
    let run = |claimed: u32, offsets: usize| {
        let head = 12 + 4 * u32::try_from(offsets).unwrap();
        let mut b = Be::new().bytes(b"ttcf").u16(1).u16(0).u32(claimed);
        for _ in 0..offsets {
            b = b.u32(head);
        }
        let s = set(&[source(1, &Arc::new(b.0))]);
        s.report().skipped().map(|x| (x.index, x.reason)).collect::<Vec<_>>()
    };
    let broken = |i| (Some(i), SkipReason::BrokenFace);
    assert_eq!(run(3, 2), [broken(0), broken(1), (Some(2), SkipReason::TruncatedCollection)]);
    assert_eq!(run(1000, 1), [broken(0), (Some(1), SkipReason::TruncatedCollection)]);
    assert_eq!(run(1000, 0), [(Some(0), SkipReason::TruncatedCollection)]);
    assert_eq!(run(0, 0), [(None, SkipReason::EmptyCollection)]);
}

/// 書体の数の上限は、登録する書体だけを数える。
#[test]
fn face_limit() {
    let ttc = Arc::new(collection(&[font(), FontBuilder::new(0, &[(1, 1)]), font()]));
    let sources = [source(1, &ttc), source(2, &ttc)];
    let with = |faces| FontSet::new(&sources, &FontLimits { faces, ..FontLimits::DEFAULT }, &Never);
    assert_eq!(with(4).unwrap().faces().len(), 4);
    let e = with(3).unwrap_err();
    assert!(
        matches!(e, Error::Limit(l) if (l.resource, l.needed, l.allowed, l.stage) == (Resource::Faces, 4, 3, Stage::FontSet)),
        "{e:?}"
    );
}

/// 手間と索引の確保の上限：どこで止まっても、共有を持ち続けず、ヒープに残さない。払うのは要る分ちょうど。
#[test]
fn limits_at_every_step() {
    let data = Arc::new(collection(&[font(), FontBuilder::new(0, &[(1, 1)]), font()]));
    let sources = [source(1, &data), source(2, &data)];
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let held = FontSet::register(&b, &sources, 9).unwrap().held_bytes();
    let (work, peak) = (b.work(), b.peak());
    assert!(peak >= held);
    let mut errors = [0u32; 2];
    for (limits, resource) in (0..work)
        .map(|w| (FontLimits { work: w, ..FontLimits::DEFAULT }, Resource::Work))
        .chain((0..peak).step_by(7).map(|m| (FontLimits { index_bytes: m, ..FontLimits::DEFAULT }, Resource::Memory)))
    {
        let (e, heap) = measure(|| FontSet::new(&sources, &limits, &Never).unwrap_err());
        assert!(matches!(e, Error::Limit(l) if l.resource == resource && l.stage == Stage::FontSet), "{e:?}");
        assert_eq!((Arc::strong_count(&data), heap.current), (3, 0), "{limits:?}");
        errors[usize::from(resource == Resource::Memory)] += 1;
    }
    assert!(errors.iter().all(|&n| n > 100), "{errors:?}");
    assert!(FontSet::new(&sources, &FontLimits { faces: 4, work, index_bytes: peak }, &Never).is_ok());
}

/// 払いは、共有・ファイルごと・書体ごと・表の一覧の行ごと・並びに足す分の和ちょうど。
#[test]
fn pays_per_file_face_and_table() {
    let (good, bad) = (Arc::new(font().build()), Arc::new(b"junk".to_vec()));
    let sources = [source(1, &good), source(2, &bad), source(3, &good)];
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let set = FontSet::register(&b, &sources, 9).unwrap();
    // 同じ共有と、同じ並びを作る手間
    let parts = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let _shares = FrozenShares::of(&parts, &sources, |s| &s.data).unwrap();
    let (mut faces, mut records, mut skipped) = (MVec::new(&parts), MVec::new(&parts), MVec::new(&parts));
    for no in 0..2 {
        faces.push(set.faces()[no]).unwrap();
        records.push(*set.face(FaceNo(u32::try_from(no).unwrap())).unwrap().record()).unwrap();
    }
    skipped.push(set.report.skipped.as_slice()[0]).unwrap();
    _ = (faces.freeze(), records.freeze(), skipped.freeze());
    let tables = u64::from(u16::from_be_bytes([good[4], good[5]]));
    let want = 3 * cost::OP_STEP + 2 * (cost::FONT_FACE + tables * cost::OP_STEP);
    assert_eq!(b.work() - parts.work(), want);
}

/// 中止の印は `CANCEL_INTERVAL` ごとに見る（数の多い集まりなら途中で止まり、共有を返す）。
#[test]
fn cancels_midway() {
    let data = Arc::new(font().build());
    let many: Vec<FontSource> = (0..4000).map(|_| source(3, &data)).collect();
    let flag = AtomicBool::new(true);
    let limits = FontLimits { faces: 4000, ..FontLimits::DEFAULT };
    let (e, heap) = measure(|| FontSet::new(&many, &limits, &flag).unwrap_err());
    assert_eq!((e, heap.current, Arc::strong_count(&data)), (Error::Cancelled, 0, 4001));
    assert_eq!(FontSet::new(&many, &limits, &Never).unwrap().faces().len(), 4000);
}

/// 何も借りず、スレッドをまたげる（呼び手がプロセスで 1 つを共有する。ADR-34 (2)）。
#[test]
fn is_static_send_sync() {
    fn check<T: Send + Sync + 'static>() {}
    check::<FontSet>();
    check::<FontSource>();
}
