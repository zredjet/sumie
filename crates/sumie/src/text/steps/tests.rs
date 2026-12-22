//! 歩数の試験。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use super::*;
use crate::cancel::Never;
use crate::error::{Resource, Stage};

/// 持ち分は字の数だけで決まり、足りなければ使い切ったことにして止まる。払うのは引いた分だけ。
#[test]
fn quota_runs_out_once() {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut s = Steps::new(0);
    assert!(s.take(&b, STEPS_BASE - 2).unwrap());
    assert_eq!(b.work(), cost::SHAPE_STEP * (STEPS_BASE - 2));
    assert!(!s.exhausted() && b.max_spend() < crate::budget::CANCEL_INTERVAL);
    // 残り 2 に 3 歩：引けない。残りも捨てる（あとの小さな仕事だけが当たることはない）
    assert!(!s.take(&b, 3).unwrap());
    assert!(s.exhausted() && !s.take(&b, 1).unwrap() && !s.take_remembered(0));
    assert_eq!(b.work(), cost::SHAPE_STEP * (STEPS_BASE - 2));
}

/// ちょうど使い切ったのは、止まったのではない（全部当てはめた）。
#[test]
fn spending_it_all_is_not_exhausted() {
    let mut s = Steps::new(0);
    assert!(s.take_remembered(STEPS_BASE) && !s.exhausted());
    assert!(s.take_remembered(0) && !s.take_remembered(1) && s.exhausted());
}

/// 覚えに当たっても、残りの減り方は同じ（手間だけが違う）。
#[test]
fn remembered_steps_count_the_same() {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let (mut a, mut c) = (Steps::new(3), Steps::new(3));
    for n in [1, 100, 5000, 0] {
        assert!(a.take(&b, n).unwrap() && c.take_remembered(n));
        assert_eq!(a.left, c.left);
    }
    assert_eq!(b.work(), cost::SHAPE_STEP * 5101);
}

#[test]
fn extremes_do_not_overflow() {
    assert_eq!(Steps::new(u64::MAX).left, u64::MAX);
    assert_eq!(glyph_limit(0), usize::try_from(GLYPHS_BASE).unwrap());
    assert_eq!(glyph_limit(u64::MAX), usize::MAX);
    // 手間の上限に当たれば誤り（持ち分とは別）
    let b = Budget::new(Stage::Build, cost::SHAPE_STEP, u64::MAX, &Never);
    let mut s = Steps::new(1);
    assert!(s.take(&b, 1).unwrap());
    assert!(matches!(s.take(&b, 1), Err(Error::Limit(l)) if l.resource == Resource::Work));
}

/// 決まった持ち分は、字の数に依らない。
#[test]
fn fixed_quota_is_exact() {
    let mut s = Steps::fixed(10);
    assert!(s.take_remembered(7) && s.left() == 3);
    assert!(!s.take_remembered(4) && s.exhausted());
}

/// 軽い仕事は 16 個で 1 歩（端数は切り上げ）。手間は 1 個ずつ払う。
#[test]
fn light_work_shares_a_step() {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut s = Steps::fixed(5);
    for (n, left) in [(1, 4), (16, 3), (17, 1), (0, 1)] {
        assert!(s.take_light(&b, n).unwrap());
        assert_eq!(s.left(), left);
    }
    assert_eq!(b.work(), cost::SHAPE_LIGHT * 34);
    assert!(!s.take_light(&b, 17).unwrap() && s.exhausted());
    assert_eq!(b.work(), cost::SHAPE_LIGHT * 34);
    let mut s = Steps::fixed(u64::MAX);
    assert!(s.take_light(&b, 1 << 16).unwrap() && b.max_spend() < crate::budget::CANCEL_INTERVAL);
}
