//! 共有の表の形の試験：カバレッジと分類の定義は、2 つの形とも手本（一覧の線形の探し）と照らす。壊れた表は「ない」。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::ot::{Classes, Cover, LayoutSpec, Lookup as LookupSpec, Node, Sub};

use super::*;
use crate::Never;
use crate::error::Stage;

fn free<T>(f: impl Fn(&Budget<'_>) -> Result<T, Error>) -> T {
    f(&Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)).unwrap()
}

fn find_cover(d: &[u8], g: GlyphId) -> Option<u16> {
    free(|b| cover_index(b, d, g))
}

fn find_class(d: &[u8], g: GlyphId) -> u16 {
    free(|b| glyph_class(b, d, g))
}

/// 探索は、件数の桁（16 個を超える並びでは桁ごとにもっと）を先に払う。答えは線形の探しと同じで、並びが崩れていても止まる。
#[test]
fn searches_pay_first() {
    for n in [0usize, 1, 16, 17, 32, 33, 4096, 1 << 20] {
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        assert_eq!(search(&b, n, |i| i < n / 3).unwrap(), n / 3);
        assert_eq!(b.work(), cost::ot_search(n as u64), "{n}");
        let none = Budget::new(Stage::Build, 0, u64::MAX, &Never);
        assert_eq!(search(&none, n, |_| n <= 1 || panic!("払う前に見た")).is_err(), n > 1, "{n}");
        assert!(free(|b| search(b, n, |i| i % 2 == 0)) <= n);
    }
    for n in [0u16, 1, 16, 17, 4096] {
        let list: Vec<u8> = (0..n).flat_map(|k| (2 * k + 1).to_be_bytes()).collect();
        let records = Records::new(&list, 0, usize::from(n), 2);
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let place = |key: u16| move |r: &[u8]| Some(key.cmp(&u16_at(r, 0)?));
        for (k, key) in [
            (None, 0),
            (None, 2),
            (None, 2 * n),
            ((n > 0).then_some(0), 1),
            (n.checked_sub(1), (2 * n).saturating_sub(1)),
        ] {
            assert_eq!(find_record(&b, &records, place(key)).unwrap(), k.map(usize::from), "{n} {key}");
        }
        assert_eq!(b.work(), 5 * cost::ot_search(u64::from(n)), "{n}");
        let none = Budget::new(Stage::Build, 0, u64::MAX, &Never);
        assert_eq!(find_record(&none, &records, |_| (n <= 1).then_some(Ordering::Less)).is_err(), n > 1, "{n}");
    }
}

/// 始めが終わりより後ろの範囲には、どの字形も入らない（わざと壊した並び。`hb-shape` と同じ）。隣の範囲は、探す道にあれば見つかる。
#[test]
fn backward_ranges_hold_nothing() {
    let d = [[3, 4, 1], [9, 6, 2], [12, 13, 3]];
    let d = d.iter().flatten().fold(Node::new().u16(2).u16(3), |n, &v| n.u16(v)).build();
    assert_eq!([3, 6, 7, 9, 12].map(|g| find_class(&d, GlyphId(g))), [1, 0, 0, 0, 3]);
}

/// 同じ鍵がいくつもあれば、両端を含む範囲の真ん中から探して、初めに当たったもの：カバレッジ・分類の範囲・名前（`hb-shape` 15.2.0 で、前後の
/// 記録の数を変えて測った）。可変の差し替えだけは初めのもの（`variations` の試験）。
#[test]
fn repeated_keys_stop_at_the_middle() {
    let middle = |n: usize, hits: core::ops::Range<usize>| {
        let (mut lo, mut hi) = (0, n - 1);
        loop {
            let mid = usize::midpoint(lo, hi);
            match mid {
                m if m < hits.start => lo = m + 1,
                m if m >= hits.end => hi = m - 1,
                m => return m,
            }
        }
    };
    for before in 0..4u16 {
        for same in 1..6u16 {
            for after in 0..4u16 {
                let n = before + same + after;
                let key = |k: u16| {
                    if k < before {
                        5
                    } else if k < before + same {
                        7
                    } else {
                        9
                    }
                };
                let want = middle(usize::from(n), usize::from(before)..usize::from(before + same)) as u16;
                let glyphs = (0..n).fold(Node::new().u16(1).u16(n), |d, k| d.u16(key(k))).build();
                assert_eq!(find_cover(&glyphs, GlyphId(7)), Some(want));
                let ranges = (0..n).fold(Node::new().u16(2).u16(n), |d, k| d.u16(key(k)).u16(key(k)).u16(k)).build();
                assert_eq!(find_cover(&ranges, GlyphId(7)), Some(want));
                assert_eq!(find_class(&ranges, GlyphId(7)), want);
                let mut names = n.to_be_bytes().to_vec();
                (0..n).for_each(|k| names.extend([&[key(k) as u8; 4][..], &(100 + k).to_be_bytes()].concat()));
                names.resize(200, 0);
                let found = free(|b| first_tagged(b, &names, 0, &[Tag([7; 4])])).unwrap();
                assert_eq!(200 - found.len(), usize::from(100 + want));
            }
        }
    }
}

/// 文字の種類・言語の名前は、探すたびに、1 つ見る分と一覧の探索の分を払う。
#[test]
fn names_pay_for_every_search() {
    let name = |k: u32| Tag((0x6100_0000 + k).to_be_bytes());
    for n in [1u32, 17, 5000] {
        let mut list = vec![0; 2];
        list.extend(u16::try_from(n).unwrap().to_be_bytes());
        (0..n).for_each(|k| list.extend([&name(2 * k).0[..], &[0, 0]].concat()));
        let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let asked = [name(1), name(9999), name(2 * n - 2), name(0)];
        assert_eq!(first_tagged(&b, &list, 2, &asked).unwrap(), Some(&[][..]));
        assert_eq!(b.work(), 3 * (cost::OP_STEP + cost::ot_search(u64::from(n))), "{n}");
    }
}

/// 乱数の一覧で、カバレッジの番号と分類が手本と同じ。
#[test]
fn coverage_and_classes_match_a_plain_search() {
    let mut r = ChaCha::from_u64(1);
    for _ in 0..300 {
        let mut glyphs: Vec<u16> = (0..r.below(12)).map(|_| u16::try_from(r.below(30)).unwrap() + 65_505).collect();
        glyphs.sort_unstable();
        glyphs.dedup();
        let list: Vec<(u16, u16)> = glyphs.iter().map(|&g| (g, u16::try_from(r.below(3)).unwrap())).collect();
        for ranges in [false, true] {
            let cover = Cover { glyphs: glyphs.clone(), ranges }.build();
            let classes = Classes { list: list.clone(), ranges }.build();
            for g in 65_500..=u16::MAX {
                let at = glyphs.iter().position(|&x| x == g).map(|i| u16::try_from(i).unwrap());
                assert_eq!(find_cover(&cover, GlyphId(g)), at);
                assert_eq!(find_class(&classes, GlyphId(g)), list.iter().find(|x| x.0 == g).map_or(0, |x| x.1));
            }
        }
    }
}

/// 途中で切れた表・知らない形・並びの崩れた表でも、答えが 1 つに決まる。
#[test]
fn broken_tables_have_no_glyphs() {
    for ranges in [false, true] {
        let cover = Cover { glyphs: vec![2, 3, 4, 9], ranges }.build();
        let whole: Vec<_> = (0..12).map(|g| find_cover(&cover, GlyphId(g))).collect();
        for n in 0..cover.len() {
            let cut = cover.get(..n).unwrap();
            for (g, full) in (0u16..12).zip(&whole) {
                let found = find_cover(cut, GlyphId(g));
                assert!(found.is_none() || found == *full);
            }
        }
    }
    assert_eq!(find_cover(&[0, 3, 0, 1, 0, 2], GlyphId(2)), None);
    assert_eq!(find_class(&[0, 3, 0, 1, 0, 2, 0, 1], GlyphId(1)), 0);
    // 番号があふれる範囲
    let overflow = [0, 2, 0, 1, 0, 0, 0xff, 0xff, 0xff, 0xf0];
    assert_eq!(find_cover(&overflow, GlyphId(15)), Some(u16::MAX));
    assert_eq!(find_cover(&overflow, GlyphId(16)), None);
}

/// 位置の先に置いた lookup は、どの中身も同じ型でなければ、違う中身だけを飛ばす。
#[test]
fn extension_lookups_carry_one_kind() {
    let subs = vec![Sub::Shift(Cover::of(&[1]), 1), Sub::Shift(Cover::of(&[2]), 1)];
    let lookup = LookupSpec { extended: true, flag: 8, filter: Some(3), ..LookupSpec::new(1, subs) };
    let d = LayoutSpec::simple(&[], vec![lookup]).build(false);
    let table = LayoutTable::read(&d).unwrap();
    let l = table.lookup(0, 7).unwrap();
    assert_eq!((l.kind, l.len(), l.props), (1, 2, LookupProps { flag: 0x18, filter: Some(3) }));
    assert!(l.sub(0).is_some() && l.sub(1).is_some() && l.sub(2).is_none());
    assert!(table.lookup(1, 7).is_none());
    // 外の型の番号が違えば、知らない型の lookup
    assert_eq!(table.lookup(0, 9).unwrap().kind, 7);
    let part = |kind| Some(Node::new().u16(1).u16(kind).link32(Some(vec![0; 4])).build());
    let mixed = Node::new().u16(7).u16(0).u16(3).link(part(1)).link(part(4)).link(part(1)).build();
    let list = Node::new().u16(1).link(Some(mixed)).build();
    let d = Node::new().u16(1).u16(0).link(None).link(None).link(Some(list)).build();
    let l = LayoutTable::read(&d).unwrap().lookup(0, 7).unwrap();
    assert_eq!((l.kind, [0, 1, 2].map(|i| l.sub(i).is_some())), (1, [true, false, true]));
}

/// 大きい方の版が 1 の表だけを読む。
#[test]
fn only_major_version_one() {
    let d = LayoutSpec::simple(&[], vec![]).build(false);
    assert!(LayoutTable::read(&d).is_some());
    let mut other = d.clone();
    *other.get_mut(1).unwrap() = 2;
    assert!(
        LayoutTable::read(&other).is_none() && LayoutTable::read(&[]).is_none() && LayoutTable::read(&[0]).is_none()
    );
}
