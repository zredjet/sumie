//! フォントの集まりの試験。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types, clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use sumie_testkit::alloc::measure;

use super::*;
use crate::cancel::Never;
use crate::error::Resource;

fn source(k: u8, data: &Arc<Vec<u8>>) -> FontSource {
    FontSource { key: FontKey([k; 32]), data: data.clone() }
}

/// バイト列は写さずに共有し、集まりを捨てれば返す。数えた量はヒープの増えと同じ。
#[test]
fn shares_the_bytes() {
    let data = Arc::new(vec![7u8; 1 << 20]);
    let sources = [source(1, &data), source(2, &data)];
    assert_eq!(Arc::strong_count(&data), 3);
    let (set, heap) = measure(|| FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap());
    assert_eq!(Arc::strong_count(&data), 5);
    assert!(!set.is_empty());
    assert_eq!(set.held_bytes(), 2 * (32 + 16));
    assert_eq!(u64::try_from(heap.current).unwrap(), set.held_bytes());
    assert_eq!(heap.total, set.held_bytes());
    drop(sources);
    drop(set);
    assert_eq!(Arc::strong_count(&data), 1);
}

#[test]
fn empty_set_allocates_nothing() {
    let (set, heap) = measure(|| FontSet::new(&[], &FontLimits::DEFAULT, &Never).unwrap());
    assert!(set.is_empty());
    assert_eq!(set.held_bytes(), 0);
    assert_eq!(heap.count, 0);
}

/// 索引の確保と手間の上限・中止の印。
#[test]
fn limits_and_cancel() {
    let data = Arc::new(vec![0u8; 4]);
    let sources = [source(1, &data)];
    let limits = FontLimits { index_bytes: 47, ..FontLimits::DEFAULT };
    let e = FontSet::new(&sources, &limits, &Never).unwrap_err();
    assert!(matches!(e, Error::Limit(l) if l.resource == Resource::Memory && l.stage == Stage::FontSet), "{e:?}");
    let e = FontSet::new(&sources, &FontLimits { work: 1, ..FontLimits::DEFAULT }, &Never).unwrap_err();
    assert!(matches!(e, Error::Limit(l) if l.resource == Resource::Work && l.stage == Stage::FontSet), "{e:?}");
    assert_eq!(Arc::strong_count(&data), 2, "断ったら共有を持ち続けない");
    // 印は CANCEL_INTERVAL ごとに見る（数の多い集まりなら途中で止まる）
    let many: Vec<FontSource> = (0..20_000).map(|_| source(3, &data)).collect();
    let flag = AtomicBool::new(true);
    assert_eq!(FontSet::new(&many, &FontLimits::DEFAULT, &flag).unwrap_err(), Error::Cancelled);
    assert!(FontSet::new(&many, &FontLimits::DEFAULT, &Never).is_ok());
}

/// 何も借りず、スレッドをまたげる（呼び手がプロセスで 1 つを共有する。ADR-34 (2)）。
#[test]
fn is_static_send_sync() {
    fn check<T: Send + Sync + 'static>() {}
    check::<FontSet>();
    check::<FontSource>();
}
