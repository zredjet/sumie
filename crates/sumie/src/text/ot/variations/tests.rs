//! 可変の条件の表の試験（組んだ書体での試験は `plan` の隣）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use sumie_testkit::font_gen::ot::Node;

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

/// 行：条件の組（`None` は位置 0）と、差し替える feature の番号。
fn table(rows: &[(Option<Vec<Vec<u8>>>, u16)]) -> Vec<u8> {
    let n = Node::new().u16(1).u16(0).u32(u32::try_from(rows.len()).unwrap());
    let set = |c: &Vec<Vec<u8>>| c.iter().fold(Node::new().count(c.len()), |n, c| n.link32(Some(c.clone()))).build();
    let swap = |f: u16| {
        let feature = Node::new().u16(0).u16(1).u16(f).build();
        Node::new().u16(1).u16(0).u16(1).u16(f).link32(Some(feature)).build()
    };
    rows.iter().fold(n, |n, r| n.link32(r.0.as_ref().map(set)).link32(Some(swap(r.1)))).build()
}

fn condition(format: u16, axis: u16, min: i16, max: i16) -> Vec<u8> {
    Node::new().u16(format).u16(axis).i16(min).i16(max).build()
}

/// 合った行の差し替える feature の番号と、使った歩数。
fn chosen(d: &[u8], coords: &[i16], quota: u64) -> (Option<u16>, u64) {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut steps = Steps::fixed(quota);
    let coords: Vec<Coord> = coords.iter().map(|&c| Coord(c)).collect();
    let s = select(&b, &mut steps, d, &coords).unwrap();
    let found = s.and_then(|s| (0..100).find(|&i| s.feature(&b, i).unwrap().is_some()));
    (found, quota.saturating_sub(steps.left()))
}

#[test]
fn the_first_matching_row_wins() {
    let d = table(&[
        (Some(vec![condition(1, 0, 10, 20), condition(1, 5, 0, 0)]), 1),
        (Some(vec![condition(2, 0, -99, 99)]), 2),
        (Some(vec![condition(1, 0, -5, 5)]), 3),
        (Some(vec![]), 4),
        (None, 5),
    ]);
    // 書いていない軸の座標は 0。行と条件を見るたびに 1 歩
    assert_eq!(chosen(&d, &[15], 100), (Some(1), 3));
    // 知らない形の条件は、合わない
    assert_eq!(chosen(&d, &[0], 100), (Some(3), 6));
    // 条件のない組と、組のない行は、いつも合う
    assert_eq!(chosen(&d, &[30], 100), (Some(4), 7));
    assert_eq!(chosen(&table(&[(None, 5)]), &[30], 100), (Some(5), 1));
    // 歩数が尽きれば、どれも選ばない
    assert_eq!(chosen(&d, &[30], 6).0, None);
}

/// 差し替えの表に同じ番号がいくつもあれば、初めのもの（`hb-shape` 15.2.0 で測った。表の記録のほかの並びとは違う）。
#[test]
fn repeated_swaps_take_the_first() {
    let swap = |mark: u16| Some(Node::new().u16(0).u16(1).u16(mark).build());
    for (before, same) in [(0u16, 1u16), (0, 2), (0, 5), (1, 3), (3, 2), (2, 6)] {
        let numbers = (0..before).chain((0..same).map(|_| 7)).chain([8, 9]);
        let n = Node::new().u16(1).u16(0).count(usize::from(before + same) + 2);
        let d = numbers.enumerate().fold(n, |n, (k, f)| n.u16(f).link32(swap(100 + k as u16))).build();
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let found = Substitution::read(&d).unwrap().feature(&b, 7).unwrap().unwrap();
        assert_eq!(u16_at(found, 4), Some(100 + before), "{before} {same}");
    }
}

/// 途中で切れた表でも、止まって 1 つに決まる。行の数の嘘は、表の長さで切る。
#[test]
fn broken_tables_end() {
    let d = table(&[(Some(vec![condition(1, 0, 0, 0), condition(1, 1, 0, 0)]), 1), (None, 2)]);
    for n in 0..d.len() {
        assert!(chosen(d.get(..n).unwrap(), &[], 1000).1 <= 4);
    }
    let mut many = d;
    many.splice(4..8, [0xff; 4]);
    assert!(chosen(&many, &[], 1000).1 < 200);
    let mut other = table(&[(None, 5)]);
    *other.get_mut(1).unwrap() = 2;
    assert_eq!(chosen(&other, &[], 100), (None, 0));
}
