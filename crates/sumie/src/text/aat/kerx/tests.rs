//! 副表の形ごとの手作りの表。期待値は HarfBuzz 15.2.0 の出力（harfrust 0.12.0 と違う所は、その試験に書く）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{
    Attach, Machine, VERTICAL, ankr, kerx, kerx0, kerx1, kerx2, kerx4, kerx6, letters, letters_and_marks, shorten,
};

use super::BACKWARDS;
use crate::fuzzing::AatInput;
use crate::text::aat::CROSS_STREAM as CROSS;
use crate::text::aat::tests::{ALL, N, line, machine, shape};

fn font(tables: &[(u32, Vec<u8>)]) -> sumie_testkit::font_gen::FontBuilder {
    letters(ALL).table(b"kerx", kerx(2, tables))
}

fn pairs() -> Vec<u8> {
    kerx0(&[(1, 2, -50), (2, 3, -31), (3, 4, 7), (1, 1, 100)])
}

/// 対の値は、半分ずつ、今の字形の送りと次の字形の送り・ずれに分ける。副表は重なって効く。
#[test]
fn pairs_split_the_value() {
    assert_eq!(line(font(&[(0, pairs())]), "ABCDAA"), "1=0@0,0 2=1@460,0 3=2@949,0 4=3@1486,0 1=4@2026,0 1=5@2636,0");
    assert_eq!(line(font(&[(0, pairs()), (0, pairs())]), "ABCD"), "1=0@0,0 2=1@410,0 3=2@868,0 4=3@1412,0");
}

/// 同じ対が 2 つ以上あれば、2 分で探して初めに当たったもの（真ん中は切り捨て。Hoefler Text の `kern` に 3 組ある）。順が崩れた並びも、
/// 同じ探し方で見つかるものだけが効く。
#[test]
fn repeated_and_unsorted_pairs() {
    let of = |values: &[i16]| {
        let same: Vec<_> = values.iter().map(|&v| (1, 2, v)).collect();
        line(font(&[(0, kerx0(&same))]), "ABC")
    };
    let moved = |v: i32| format!("1=0@0,0 2=1@{},0 3=2@{},0", 510 + v, 1030 + v);
    assert_eq!([of(&[10]), of(&[10, 20]), of(&[10, 20, 40])], [moved(10), moved(10), moved(20)]);
    assert_eq!([of(&[10, 20, 40, 80]), of(&[10, 20, 40, 80, 160])], [moved(20), moved(40)]);
    let mut mixed = kerx0(&[(1, 2, 20), (2, 3, 40), (3, 1, 10)]);
    mixed[16..34].rotate_right(6);
    assert_eq!(line(font(&[(0, mixed)]), "CABC"), "3=0@0,0 1=1@530,0 2=2@1060,0 3=3@1620,0");
}

/// 形 2 の、足した値の位置が奇数なら、1 つ前の値。
#[test]
fn odd_places_of_values() {
    let mut run = Vec::new();
    for (left, right) in [(0, 1), (1, 0), (1, 1), (1, 2), (3, 0), (3, 4)] {
        let mut t = kerx2(&[(1, 1)], &[(2, 0)], &[vec![10, 20, 40, 80, 160, 320]], 6, ALL);
        // 形 6 の表の、初めの行の値（頭の 12 バイトは副表の長さと旗）
        let at = |k: usize| usize::from(u16::from_be_bytes([t[k + 2], t[k + 3]])) - 12 + 12 + 2;
        let (l, r) = (at(4), at(8));
        t[l..l + 2].copy_from_slice(&u16::to_be_bytes(left));
        t[r..r + 2].copy_from_slice(&u16::to_be_bytes(right));
        run.push(line(font(&[(2, t)]), "AB"));
    }
    assert_eq!(run, [520, 520, 530, 530, 530, 590].map(|x| format!("1=0@0,0 2=1@{x},0")));
}

/// 縦だけの副表・終わりから当てる対の副表（HarfBuzz。harfrust は当てる）・古い版の表は使わない。
#[test]
fn unused_subtables() {
    let plain = "1=0@0,0 2=1@510,0 3=2@1030,0 4=3@1560,0";
    assert_eq!(line(font(&[(VERTICAL, pairs())]), "ABCD"), plain);
    assert_eq!(line(font(&[(BACKWARDS, pairs())]), "ABCD"), plain);
    assert_eq!(line(letters(ALL).table(b"kerx", kerx(1, &[(0, pairs())])), "ABCD"), plain);
}

/// A を積み、B を積んで、値の並び 0 番を当てる。
fn push_and_kern() -> Machine {
    machine(
        6,
        &[(1, 4), (2, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0x8000, &[0])],
    )
}

fn stateful(m: &Machine, values: &[i16], coverage: u32, text: &str) -> String {
    line(font(&[(1 | coverage, kerx1(m, values, ALL))]), text)
}

/// 形 1：値を、最後に積んだ字形からさかのぼって 1 つずつ当てる。−1 で終わる。奇数の値もそのまま（harfrust は、奇数で終わる）。
#[test]
fn stateful_values_go_back_through_the_pushed_glyphs() {
    let m = push_and_kern();
    assert_eq!(stateful(&m, &[10, 20, -1, 40], 0, "ABAB"), "1=0@20,0 2=1@540,0 1=2@1080,0 2=3@1600,0");
    assert_eq!(stateful(&m, &[11, 21, -1, 40], 0, "ABAB"), "1=0@21,0 2=1@542,0 1=2@1083,0 2=3@1604,0");
    // 積んだ数より値が多ければ、残りは初めの字形に当たる
    assert_eq!(stateful(&m, &[10, 20, 30, 40, -1], 0, "AAB"), "1=0@70,0 1=1@600,0 2=2@1120,0");
    // 横書きの −32768 は、ただの値
    assert_eq!(stateful(&m, &[i16::MIN, 20, -1], 0, "AB"), "1=0@20,0 2=1@-32238,0");
}

/// 形 1 は、最後の 8 つより前には戻らず、値が 8 つより多ければ、8 つを回り続ける（harfrust は、積んだ数だけ当てる）。
#[test]
fn stateful_values_reach_back_eight_glyphs() {
    let values = [2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, -1];
    let got = |n: usize| stateful(&push_and_kern(), &values, 0, &("A".repeat(n - 1) + "B"));
    let eight = "1=0@16,0 1=1@540,0 1=2@1062,0 1=3@1582,0 1=4@2124,0 1=5@2662,0 1=6@3196,0 2=7@3726,0";
    assert_eq!(got(8), eight);
    // 1 を 5,000 個：全部がどこかの字形に当たる
    let long = stateful(&push_and_kern(), &vec![1; 5000], 0, "ABC");
    assert_eq!(long, "1=0@4375,0 2=1@5510,0 3=2@6030,0", "{long}");
    assert!(got(10).starts_with("1=0@0,0 1=1@510,0 1=2@1036,0 "), "{}", got(10));
}

/// 形 1 の「終わりから」と、文の終わりで当てる値。
#[test]
fn stateful_backwards_and_at_the_end() {
    assert_eq!(
        stateful(&push_and_kern(), &[10, 20, -1, 40], BACKWARDS, "BACDAB"),
        "2=0@10,0 1=1@550,0 3=2@1060,0 4=3@1590,0 1=4@2130,0 2=5@2670,0"
    );
    let end = |flags| {
        machine(
            5,
            &[(1, 4)],
            &[&[2, 0, 0, 0, 1], &[2, 0, 0, 0, 1]],
            &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, flags, &[0])],
        )
    };
    assert_eq!(stateful(&end(0), &[10, 20, -1], 0, "AABA"), "1=0@0,0 1=1@530,0 2=2@1040,0 1=3@1570,0");
    assert_eq!(stateful(&end(0x8000), &[10, 20, -1], 0, "AABA"), "1=0@0,0 1=1@510,0 2=2@1020,0 1=3@1560,0");
}

/// 形 2：左の表の値も右の表の値もバイトの位置。どちらかにない字形の対は動かない。分類の表の形には依らない。
#[test]
fn classes_of_pairs() {
    let (left, right) = ([(1, 1), (2, 0)], [(2, 1), (3, 0)]);
    let rows = [vec![5, 6], vec![7, 8]];
    for form in [0, 2, 4, 6, 8] {
        let wide = kerx2(&left, &right, &rows, form, ALL);
        assert_eq!(line(font(&[(2, wide)]), "ABC"), "1=0@0,0 2=1@518,0 3=2@1043,0", "形 {form}");
        for long in [false, true] {
            if long && form == 8 {
                continue; // 4 バイトの値を持てない形
            }
            let six = kerx6(&left, &right, &rows, long, form, ALL);
            assert_eq!(line(font(&[(6, six)]), "ABC"), "1=0@0,0 2=1@518,0 3=2@1043,0", "形 {form}・{long}");
        }
    }
    let sparse = kerx2(&left, &right, &rows, 6, ALL);
    assert_eq!(line(font(&[(2, sparse)]), "ACDB"), "1=0@0,0 3=1@517,0 4=2@1047,0 2=3@1587,0");
}

/// A を印にし、B を結ぶ。
fn mark_and_attach() -> Machine {
    machine(
        6,
        &[(1, 4), (2, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0, &[0])],
    )
}

fn attached(m: &Machine, attach: &Attach, coverage: u32, text: &str) -> String {
    line(font(&[(4 | coverage, kerx4(m, attach, ALL))]), text)
}

/// 形 4：座標での結び。今の字形の点が、印の字形の点に重なる。印がなければ何もしない。
#[test]
fn attachment_by_coordinates() {
    let places = Attach::Places(vec![[100, 200, 7, 9]]);
    let m = mark_and_attach();
    assert_eq!(attached(&m, &places, 0, "ABCB"), "1=0@0,0 2=1@93,191 3=2@1030,0 2=3@93,191");
    assert_eq!(attached(&m, &places, 0, "CBC"), "3=0@0,0 2=1@530,0 3=2@1050,0");
    assert_eq!(attached(&m, &places, BACKWARDS, "BCAC"), "2=0@1143,191 3=1@520,0 1=2@1050,0 3=3@1560,0");
    // 結んだ字形も印になれる
    let chain = machine(
        6,
        &[(1, 4), (2, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0x8000, &[0])],
    );
    assert_eq!(attached(&chain, &places, 0, "ABBB"), "1=0@0,0 2=1@93,191 2=2@186,382 2=3@279,573");
}

/// 形 4：`ankr` の点での結び。点や表がなければ、点は原点。輪郭の点（システムの書体に例がない）では動かさない。
#[test]
fn attachment_by_anchors() {
    let anchors = || {
        let of = |g: u16| (g, vec![[g as i16, 100 + g as i16], [200 + g as i16, 300 + g as i16]]);
        ankr(&(1..ALL).map(of).collect::<Vec<_>>(), 6, ALL)
    };
    let with = |a: u16, b: u16| {
        font(&[(4, kerx4(&mark_and_attach(), &Attach::Anchors(vec![[a, b]]), ALL))]).table(b"ankr", anchors())
    };
    assert_eq!(line(with(1, 0), "ABCB"), "1=0@0,0 2=1@199,199 3=2@1030,0 2=3@199,199");
    assert_eq!(line(with(5, 0), "ABCB"), "1=0@0,0 2=1@-2,-102 3=2@1030,0 2=3@-2,-102");
    let zero = "1=0@0,0 2=1@0,0 3=2@1030,0 2=3@0,0";
    assert_eq!(attached(&mark_and_attach(), &Attach::Anchors(vec![[1, 0]]), 0, "ABCB"), zero);
    assert_eq!(attached(&mark_and_attach(), &Attach::Points(vec![[1, 0]]), 0, "AB"), "1=0@0,0 2=1@510,0");
}

/// 結びと対のカーニングの順：後の副表の対は、結んだ字形のずれにも効く。結びは、相手の始めから数え直す。
#[test]
fn attachment_and_pairs() {
    let hook = || (4, kerx4(&mark_and_attach(), &Attach::Places(vec![[100, 200, 7, 9]]), ALL));
    assert_eq!(line(font(&[hook(), (0, pairs())]), "ABCB"), "1=0@0,0 2=1@68,191 3=2@949,0 2=3@93,191");
    assert_eq!(line(font(&[(0, pairs()), hook()]), "ABCB"), "1=0@0,0 2=1@93,191 3=2@949,0 2=3@93,191");
    let mark = machine(
        6,
        &[(1, 4), (20, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0, &[0])],
    );
    let marks = letters_and_marks(ALL)
        .table(b"kerx", kerx(2, &[(4, kerx4(&mark, &Attach::Places(vec![[100, 200, 7, 9]]), ALL))]));
    assert_eq!(line(marks, "A\u{300}B"), "1=0@0,0 20=1@93,191 2=2@1210,0");
}

/// `font-kerning: none` は、対と状態機械のカーニングを止めるが、結びは止めない（文字の記号の置き方だから）。
#[test]
fn no_kerning_keeps_attachments() {
    let hook = kerx4(&mark_and_attach(), &Attach::Places(vec![[100, 200, 7, 9]]), ALL);
    let all = font(&[(0, pairs()), (1, kerx1(&push_and_kern(), &[10, 20, -1], ALL)), (4, hook)]);
    let input = AatInput { text: "ABCB", features: &[(*b"kern", 0)], ..AatInput::default() };
    let (_, glyphs) = shape(all.build(), &input);
    assert_eq!(crate::text::aat::tests::places(&glyphs), "1=0@0,0 2=1@93,191 3=2@1030,0 2=3@93,191");
}

/// 行から離れる副表のうち、形 1（状態機械）だけは `font-kerning: none` でも効く（HarfBuzz・harfrust）。
#[test]
fn no_kerning_keeps_stateful_cross_stream() {
    let off = |form: u32, body: Vec<u8>| {
        let input = AatInput { text: "ABCB", features: &[(*b"kern", 0)], ..AatInput::default() };
        crate::text::aat::tests::places(&shape(font(&[(form | CROSS, body)]).build(), &input).1)
    };
    let stateful = kerx1(&push_and_kern(), &[10, 20, -1], ALL);
    let still = "1=0@0,0 2=1@510,0 3=2@1030,0 2=3@1560,0";
    assert_eq!(off(1, stateful.clone()), line(font(&[(1 | CROSS, stateful)]), "ABCB"));
    assert_eq!(off(0, pairs()), still);
    assert_eq!(off(2, kerx2(&[(1, 1), (2, 0)], &[(2, 1), (3, 0)], &[vec![5, 6], vec![7, 8]], 6, ALL)), still);
}

/// 途中で切れた表・歩数の切れ目でも、落ちずに続ける。
#[test]
fn truncated_tables() {
    let places = Attach::Places(vec![[100, 200, 7, 9]]);
    for (form, body) in [
        (0, pairs()),
        (1, kerx1(&push_and_kern(), &[10, 20, -1], ALL)),
        (2, kerx2(&[(1, 1), (2, 0)], &[(2, 1), (3, 0)], &[vec![5, 6], vec![7, 8]], 2, ALL)),
        (4, kerx4(&mark_and_attach(), &places, ALL)),
        (6, kerx6(&[(1, 1), (2, 0)], &[(2, 1), (3, 0)], &[vec![5, 6], vec![7, 8]], true, 4, ALL)),
        (9, vec![0; 30]),
    ] {
        let table = kerx(2, &[(form, body)]);
        for n in (0..table.len()).step_by(3) {
            let font = letters(ALL).table(b"kerx", table[..n].to_vec()).build();
            shape(font, &AatInput { text: "ABCDAC", ..AatInput::default() });
        }
    }
}

/// 留まり続ける形 1 は、歩数の持ち分で止まって続く。
#[test]
fn a_stuck_machine_is_stopped() {
    let m = machine(5, &[(1, 4)], &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 1]], &[(0, 0, &[N]), (0, 0x4000, &[0])]);
    let font = font(&[(1, kerx1(&m, &[i16::MAX, -1], ALL))]).build();
    let (r, glyphs) = shape(font, &AatInput { text: "CAB", ..AatInput::default() });
    assert!(r.stopped);
    assert_eq!(glyphs.len(), 3);
}

/// 可変の書体の値の副表（組の数が 0 でない）は使わない。旗だけでは決めない。HarfBuzz は初めの組の値を当てる（システムの書体に例は
/// ない。ここの期待値は HarfBuzz の出力でなく、使わないと決めたもの）。
#[test]
fn variation_tuples() {
    let plain = kerx0(&[(1, 2, -50), (2, 3, -31), (3, 4, 7)]);
    assert_eq!(line(font(&[(0x2000_0000, plain.clone())]), "ABCD"), "1=0@0,0 2=1@460,0 3=2@949,0 4=3@1486,0");
    let mut tuples = kerx(2, &[(0, plain)]);
    tuples[8 + 11] = 2;
    let font = letters(ALL).table(b"kerx", tuples);
    assert_eq!(line(font, "ABCD"), "1=0@0,0 2=1@510,0 3=2@1030,0 4=3@1560,0");
}

/// 形 1：1 度も積んでいなければ、値があっても何も動かさない（HarfBuzz・CoreText）。
#[test]
fn values_need_a_pushed_glyph() {
    let run = |flags| {
        let m = machine(5, &[(2, 4)], &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 1]], &[(0, 0, &[N]), (0, flags, &[0])]);
        stateful(&m, &[30, -1], 0, "ABC")
    };
    assert_eq!(run(0), "1=0@0,0 2=1@510,0 3=2@1030,0");
    assert_eq!(run(0x8000), "1=0@0,0 2=1@540,0 3=2@1060,0");
}

/// 印にした字形に留まって、同じ字形を結ぶ：横は自分の始めから、縦は 2 度足される（HarfBuzz。harfrust は 1 度）。
#[test]
fn a_glyph_attached_to_itself() {
    let m = machine(
        5,
        &[(1, 4)],
        &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 1], &[0, 0, 0, 0, 2]],
        &[(0, 0, &[N]), (2, 0xc000, &[N]), (0, 0, &[0])],
    );
    let places = Attach::Places(vec![[100, 200, 7, 9]]);
    assert_eq!(attached(&m, &places, 0, "BAB"), "2=0@0,0 1=1@613,382 2=2@1030,0");
}

/// 結びの縦のずれは、結んだときの相手のずれに足す：相手があとの副表で動いても、ついて行かない。横は、あとで動いた相手に付く。
#[test]
fn later_subtables_move_only_the_horizontal_offset() {
    let hook = |mark: u16, to: u16, y: i16| {
        let row: &[u16] = &[0, 0, 0, 0, 1, 2];
        let m = machine(6, &[(mark, 4), (to, 5)], &[row, row], &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0, &[0])]);
        (4, kerx4(&m, &Attach::Places(vec![[100, y, 0, 0]]), ALL))
    };
    // C を B に結んでから、B を A に結ぶ。逆の順なら、縦も続く
    assert_eq!(line(font(&[hook(2, 3, 30), hook(1, 2, 50)]), "ABC"), "1=0@0,0 2=1@100,50 3=2@200,30");
    assert_eq!(line(font(&[hook(1, 2, 50), hook(2, 3, 30)]), "ABC"), "1=0@0,0 2=1@100,50 3=2@200,80");
}

/// 並びの終わりの副表は、書いてある長さで切らず、表の終わりまで読む。途中の副表は、書いてある長さまで。
#[test]
fn the_last_subtable_runs_to_the_end_of_the_table() {
    let (left, right, rows) = ([(1, 1), (2, 0)], [(2, 1), (3, 0)], [vec![5, 6], vec![7, 8]]);
    for (form, body) in [
        (0, pairs()),
        (1, kerx1(&push_and_kern(), &[10, 20, -1], ALL)),
        (2, kerx2(&left, &right, &rows, 6, ALL)),
        (4, kerx4(&mark_and_attach(), &Attach::Places(vec![[100, 200, 7, 9]]), ALL)),
        (6, kerx6(&left, &right, &rows, true, 6, ALL)),
    ] {
        let whole = line(font(&[(form, body.clone())]), "ABC");
        assert_ne!(whole, "1=0@0,0 2=1@510,0 3=2@1030,0", "形 {form}");
        for by in [2, 8, 1000] {
            let mut table = kerx(2, &[(form, body.clone())]);
            shorten(&mut table, 8, 1, 12, by);
            assert_eq!(line(letters(ALL).table(b"kerx", table), "ABC"), whole, "形 {form}・{by}");
        }
    }
    // 値の位置が、副表の終わりから 12 バイト後ろ（次の副表の対の数の、下の 16 ビットか、表の終わりに足した 77）を指す
    let far = {
        let mut t = kerx2(&[(1, 0)], &[(2, 0)], &[vec![5, 6]], 6, ALL);
        let end = u32::try_from(12 + t.len()).unwrap();
        let place = u32::from_be_bytes([t[12], t[13], t[14], t[15]]);
        // 右の表（形 6）の、初めの行の値
        let at = usize::from(u16::from_be_bytes([t[10], t[11]])) + 2;
        t[at..at + 2].copy_from_slice(&u16::try_from(end - place + 14).unwrap().to_be_bytes());
        t
    };
    let other = || (0, kerx0(&[(9, 9, 1)]));
    assert_eq!(line(font(&[(2, far.clone()), other()]), "AB"), "1=0@0,0 2=1@510,0");
    let mut table = kerx(2, &[other(), (2, far)]);
    table.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 77]);
    assert_eq!(line(letters(ALL).table(b"kerx", table), "AB"), "1=0@0,0 2=1@587,0");
}

/// 歩の数え方のうち、種の固定値に出ないもの：形 2・6 の対は、行と列の両方の表を探す分を払う。形 4 は、座標なら 1 歩、`ankr` の番号なら、
/// それに 2 つの字形の点を探す分。
#[test]
fn searches_take_steps() {
    let steps = |tables: &[(u32, Vec<u8>)], glyphs: u16| {
        let of = |g: u16| (g, vec![[0, 0]]);
        let anchors = ankr(&(1..=glyphs).map(of).collect::<Vec<_>>(), 6, ALL);
        let font = font(tables).table(b"ankr", anchors).build();
        shape(font, &AatInput { text: "AB", ..AatInput::default() }).0.steps
    };
    let many: Vec<_> = (1..=16).map(|g| (g, 0)).collect();
    let one = [(1, 0)];
    for form in [2, 6] {
        let grid = |left: &[_], right: &[_]| {
            let rows = [vec![1]];
            let body =
                if form == 2 { kerx2(left, right, &rows, 6, ALL) } else { kerx6(left, right, &rows, true, 6, ALL) };
            steps(&[(form, body)], 1)
        };
        let least = grid(&one, &one);
        let (rows, columns) = (grid(&many, &one) - least, grid(&one, &many) - least);
        assert!(rows > 0 && rows == columns, "形 {form}：{rows}・{columns}");
        assert_eq!(grid(&many, &many) - least, rows + columns);
    }
    let hook = |attach: Attach| [(4, kerx4(&mark_and_attach(), &attach, ALL))];
    let places = || hook(Attach::Places(vec![[0; 4]]));
    let anchors = || hook(Attach::Anchors(vec![[0, 0]]));
    let still = steps(&hook(Attach::Places(vec![])), 1);
    assert_eq!([steps(&places(), 1), steps(&places(), 16)], [still, still]);
    let [few, all] = [1, 16].map(|n| steps(&anchors(), n) - still);
    assert_eq!([few, all], [0, 2]);
}
