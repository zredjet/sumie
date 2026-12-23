//! 副表の形ごとの手作りの表。期待値は HarfBuzz 15.2.0 の出力（harfrust 0.12.0 も、書いてある所のほかは同じ）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{
    KERN_CROSS_STREAM, KERN_VARIATION, Machine, kern, kern0, kern1, kern2, kern3, letters, shorten,
};

use super::{Kinds, is_apple, kinds};
use crate::cost;
use crate::fuzzing::AatInput;
use crate::text::aat::tests::{ALL, line, machine, shape};
use crate::text::tests::budget;

fn font(tables: &[(u16, Vec<u8>)]) -> sumie_testkit::font_gen::FontBuilder {
    letters(ALL).table(b"kern", kern(tables))
}

fn pairs() -> Vec<u8> {
    kern0(&[(1, 2, -50), (2, 3, -31), (3, 4, 7)])
}

#[test]
fn only_version_one() {
    assert!(is_apple(&kern(&[])));
    assert!(!is_apple(&[0, 0, 0, 1, 0, 0]));
    assert!(!is_apple(&[0, 1]));
}

/// 形 0：対の並び。行から離れる動きと、可変の書体の値（使わない）。
#[test]
fn pair_lists() {
    assert_eq!(line(font(&[(0, pairs())]), "ABCD"), "1=0@0,0 2=1@460,0 3=2@949,0 4=3@1486,0");
    assert_eq!(line(font(&[(KERN_CROSS_STREAM, pairs())]), "ABCD"), "1=0@0,0 2=1@510,-50 3=2@1030,-81 4=3@1560,-74");
    assert_eq!(line(font(&[(KERN_VARIATION, pairs())]), "ABCD"), "1=0@0,0 2=1@510,0 3=2@1030,0 4=3@1560,0");
}

/// 形 2・3：行と列。
#[test]
fn classes_of_pairs() {
    let two = kern2(&[(1, 1), (2, 0)], &[(2, 1), (3, 0)], &[vec![5, 6], vec![7, 8]]);
    assert_eq!(line(font(&[(2, two)]), "ABC"), "1=0@0,0 2=1@518,0 3=2@1043,0");
    let side = |g: u16| (0..ALL).map(|k| u8::from(k == g)).collect::<Vec<_>>();
    let three = |all: usize| kern3(&[5, 6, 7, 8], &side(1)[..all], &side(2)[..all], &[vec![0, 1], vec![2, 3]]);
    assert_eq!(line(font(&[(3, three(ALL.into()))]), "ABC"), "1=0@0,0 2=1@518,0 3=2@1043,0");
    // 表の外の字形はクラス 0（CoreText も。harfrust は動かさない）：C は表の外だが、B との対が行 0・列 0 の 5 になる
    assert_eq!(line(font(&[(3, three(3))]), "ABC"), "1=0@0,0 2=1@518,0 3=2@1043,0");
}

/// 同じ対が 2 つ以上あるときと、順が崩れた並び（[`crate::text::aat::kerx`] と同じ探し方）。
#[test]
fn repeated_and_unsorted_pairs() {
    let of = |values: &[i16]| {
        let same: Vec<_> = values.iter().map(|&v| (1, 2, v)).collect();
        line(font(&[(0, kern0(&same))]), "ABC")
    };
    let moved = |v: i32| format!("1=0@0,0 2=1@{},0 3=2@{},0", 510 + v, 1030 + v);
    assert_eq!([of(&[10, 20]), of(&[10, 20, 40, 80]), of(&[10, 20, 40, 80, 160])], [moved(10), moved(20), moved(40)]);
    let mut mixed = kern0(&[(1, 2, 20), (2, 3, 40), (3, 1, 10)]);
    mixed[8..26].rotate_right(6);
    assert_eq!(line(font(&[(0, mixed)]), "CABC"), "3=0@0,0 1=1@530,0 2=2@1060,0 3=3@1620,0");
}

/// A を積み、B を積んで、値の並びを当てる機械（形 1 の値の位置は、組み立て器が続きの欄 0 番から直す）。
fn push_and_kern() -> Machine {
    machine(
        6,
        &[(1, 4), (2, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0x8000, &[0])],
    )
}

const N: u16 = 0xffff;

fn stateful(values: &[i16], flags: u16, text: &str) -> String {
    line(font(&[(1 | flags, kern1(&push_and_kern(), values))]), text)
}

/// 形 1：積んだ字形を下ろしながら当て、奇数の値（1 を引いて使う）で終わる。
#[test]
fn stateful_values_pop_the_stack() {
    assert_eq!(stateful(&[10, 21, 40], 0, "ABAB"), "1=0@20,0 2=1@540,0 1=2@1080,0 2=3@1600,0");
    assert_eq!(stateful(&[10, 20, 30, 41], 0, "AAB"), "1=0@30,0 1=1@560,0 2=2@1080,0");
    // 積んだ数だけの値が、副表の終わりまでに残っていなければ、何も当てない（harfrust は、ある分だけ当てる）
    assert_eq!(stateful(&[10], 0, "AAB"), "1=0@0,0 1=1@510,0 2=2@1020,0");
}

/// 形 1 の、行から離れる動き。
#[test]
fn stateful_cross_stream() {
    let cross = |values: &[i16]| stateful(values, KERN_CROSS_STREAM, "ABCAB");
    assert_eq!(cross(&[10, 21, 40]), "1=0@0,20 2=1@510,30 3=2@1030,30 1=3@1560,50 2=4@2070,60");
    assert_eq!(cross(&[i16::MIN, 21, 40]), "1=0@0,20 2=1@510,0 3=2@1030,0 1=3@1560,20 2=4@2070,0");
}

/// 途中で切れた表でも、落ちずに続ける。
#[test]
fn truncated_tables() {
    let class = vec![0u8; ALL.into()];
    for (form, body) in [
        (0, pairs()),
        (1, kern1(&push_and_kern(), &[10, 21])),
        (2, kern2(&[(1, 1), (2, 0)], &[(2, 1), (3, 0)], &[vec![5, 6], vec![7, 8]])),
        (3, kern3(&[5, 6], &class, &class, &[vec![0, 1]])),
        (7, vec![0; 20]),
    ] {
        let table = kern(&[(form, body)]);
        for n in 0..table.len() {
            let font = letters(ALL).table(b"kern", table[..n].to_vec()).build();
            shape(font, &AatInput { text: "ABCDAC", ..AatInput::default() });
        }
    }
}

/// `font-kerning: none` で残るのは、行から離れる状態機械（形 1）だけ（HarfBuzz・harfrust）。
#[test]
fn no_kerning_keeps_stateful_cross_stream() {
    let off = |form: u16, body: Vec<u8>| {
        let input = AatInput { text: "ABCAB", features: &[(*b"kern", 0)], ..AatInput::default() };
        crate::text::aat::tests::places(&shape(font(&[(form, body)]).build(), &input).1)
    };
    let stateful = || kern1(&push_and_kern(), &[10, 21, 40]);
    let still = "1=0@0,0 2=1@510,0 3=2@1030,0 1=3@1560,0 2=4@2070,0";
    assert_eq!(off(1 | KERN_CROSS_STREAM, stateful()), "1=0@0,20 2=1@510,30 3=2@1030,30 1=3@1560,50 2=4@2070,60");
    assert_eq!(off(1, stateful()), still);
    assert_eq!(off(KERN_CROSS_STREAM, pairs()), still);
}

/// 形 1 は、8 つまでしか積まない。超えて積んだら、積み上げを空にして始め直す。
#[test]
fn stateful_values_overflow_the_stack() {
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = machine(6, &[(1, 4), (2, 5)], &[row, row], &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0, &[0])]);
    let values: Vec<i16> = (1..=12).map(|k| if k == 12 { 121 } else { k * 10 }).collect();
    let last = |n: usize| {
        let all = line(font(&[(1, kern1(&m, &values))]), &("A".repeat(n) + "B"));
        all.split(' ').skip(n - 1).map(str::to_owned).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(last(7), "1=6@3340,0 2=7@3850,0");
    assert_eq!(last(8), "1=7@3930,0 2=8@4440,0");
    assert_eq!(last(9), "1=8@4080,0 2=9@4590,0");
    // 9 つ目で空になり、10 個目だけが積んである
    assert_eq!(last(10), "1=9@4600,0 2=10@5110,0");
}

/// 形 2：左の表の値が、値の並びより前を指す行は、動かさない。
#[test]
fn rows_before_the_values() {
    let two = kern2(&[(1, 1), (2, 0)], &[(2, 1), (3, 0)], &[vec![5, 6], vec![7, 8]]);
    // 左の表（副表の頭の 8 バイトから数えた位置）の、A の値を書き換える
    let left = usize::from(u16::from_be_bytes([two[2], two[3]])) - 8;
    let first = usize::from(u16::from_be_bytes([two[left], two[left + 1]]));
    let at = left + 4 + 2 * (1 - first);
    for row in [0u8, 2, 8, 14] {
        let mut table = two.clone();
        table[at..at + 2].copy_from_slice(&[0, row]);
        assert_eq!(line(font(&[(2, table)]), "ABC"), "1=0@0,0 2=1@510,0 3=2@1035,0", "{row}");
    }
}

/// 形 2 の表の、値の並びの始め（`None` なら書いたまま）と、字形 1（左）と字形 2（右）の値を書き換える。`values` は値の並び（1 行）の前から。
fn placed(start: Option<u16>, left: u16, right: u16, values: &[i16]) -> Vec<u8> {
    let mut t = kern2(&[(1, 0)], &[(2, 0)], &[values.to_vec()]);
    if let Some(start) = start {
        t[6..8].copy_from_slice(&start.to_be_bytes());
    }
    // 位置は副表の頭（8 バイトの頭を含む）から。表は、初めの字形・数・値
    let at = |t: &[u8], k: usize| usize::from(u16::from_be_bytes([t[k], t[k + 1]])) - 8 + 4;
    let (l, r) = (at(&t, 2), at(&t, 4));
    t[l..l + 2].copy_from_slice(&left.to_be_bytes());
    t[r..r + 2].copy_from_slice(&right.to_be_bytes());
    t
}

/// 形 2：足した位置が、値の並びの始めから数えて奇数なら、1 つ前の値。左か右の値が 1 なら、動かさない。
#[test]
fn odd_places_of_values() {
    let values = [10, 20, 40, 80, 160, 320];
    let start = {
        let t = placed(None, 0, 0, &values);
        u16::from_be_bytes([t[6], t[7]])
    };
    assert_eq!(start, 28);
    let run = |left: u16, right: u16| {
        let x = line(font(&[(2, placed(None, left, right, &values))]), "AB");
        x.strip_prefix("1=0@0,0 2=1@").unwrap().strip_suffix(",0").unwrap().parse::<i32>().unwrap() - 510
    };
    assert_eq!([0, 2, 3, 4, 5].map(|k| run(start, k)), [10, 20, 20, 40, 40]);
    assert_eq!([1, 2, 3].map(|k| run(start + k, 0)), [10, 20, 20]);
    assert_eq!([run(start + 1, 2), run(start + 1, 3), run(start + 3, 3)], [20, 40, 80]);
    assert_eq!([run(start, 1), run(start + 2, 1), run(1, start), run(1, start + 1), run(0, start)], [0, 0, 0, 0, 10]);
    // 始めが奇数でも、数えるのは始めから（10・20・40 を 1 バイトずらして読む。hb-shape の出力）
    let shifted = |left: u16, right: u16| line(font(&[(2, placed(Some(29), left, right, &values))]), "AB");
    let at = |by: i32| format!("1=0@0,0 2=1@{},0", 510 + by);
    assert_eq!([(29, 0), (30, 0)].map(|(l, r)| shifted(l, r)), [at(10 << 8), at(10 << 8)]);
    assert_eq!([(31, 0), (29, 3)].map(|(l, r)| shifted(l, r)), [at(20 << 8), at(20 << 8)]);
}

/// 並びの終わりの副表は、書いてある長さで切らず、表の終わりまで読む。途中の副表は、書いてある長さまで。
#[test]
fn the_last_subtable_runs_to_the_end_of_the_table() {
    let class = |g: u16| (0..ALL).map(|k| u8::from(k == g)).collect::<Vec<_>>();
    for (form, body) in [
        (0, pairs()),
        (1, kern1(&push_and_kern(), &[10, 21])),
        (2, placed(None, 28, 0, &[5, 6])),
        (3, kern3(&[5, 6, 7, 8], &class(1), &class(2), &[vec![0, 1], vec![2, 3]])),
    ] {
        let whole = line(font(&[(form, body.clone())]), "ABC");
        assert_ne!(whole, "1=0@0,0 2=1@510,0 3=2@1030,0", "形 {form}");
        for by in [2, 8, 1000] {
            let mut table = kern(&[(form, body.clone())]);
            shorten(&mut table, 8, 1, 8, by);
            assert_eq!(line(letters(ALL).table(b"kern", table), "ABC"), whole, "形 {form}・{by}");
        }
    }
    // 値の位置が、副表の終わりから 8 バイト後ろ（次の副表の対の数か、表の終わりに足した 77）を指す
    let far = placed(None, 28, 12, &[5, 6]);
    let other = || (0, kern0(&[(9, 9, 1)]));
    assert_eq!(line(font(&[(2, far.clone()), other()]), "AB"), "1=0@0,0 2=1@510,0");
    let mut table = kern(&[other(), (2, far)]);
    table.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 77]);
    assert_eq!(line(letters(ALL).table(b"kern", table), "AB"), "1=0@0,0 2=1@587,0");
}

/// 副表の種類は、前から 64 個だけを見る（書体を開くたびに読むので、表の大きさに依らない）。
#[test]
fn only_the_first_subtables_are_searched() {
    let seen = |plain: usize| {
        let mut tables = vec![(0, vec![]); plain];
        tables.push((KERN_CROSS_STREAM | 1, vec![]));
        let b = budget();
        (kinds(&kern(&tables), &b).unwrap(), b.work())
    };
    let work = |n: u64| n * cost::SHAPE_STEP;
    let (all, none) = (Kinds { crosses: true, machine: true }, Kinds::default());
    assert_eq!([0, 63, 64, 6_400].map(seen), [(all, work(1)), (all, work(64)), (none, work(64)), (none, work(64))]);
}
