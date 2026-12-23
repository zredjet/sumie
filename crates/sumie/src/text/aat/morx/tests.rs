//! 副表の種類ごとの手作りの表。期待値は HarfBuzz 15.2.0 の出力（harfrust 0.12.0 も、副表の外を指す位置のほかは同じ）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{
    Chain, DESCENDING, LAST, STORE, action, contextual, growing_ligature, insertion, letters, letters_and_others,
    ligature, lookup, morx, rearrangement, shorten,
};

use crate::fuzzing::AatInput;
use crate::text::aat::tests::{ALL, N, line, machine, only, places, shape};

type Entries<'a> = &'a [(u16, u16, &'a [u16])];

/// 字形と、まとまりだけ。
fn ids(kind: u32, body: Vec<u8>, text: &str) -> String {
    clusters(&line(letters(ALL).table(b"morx", only(kind, body)), text))
}

fn clusters(all: &str) -> String {
    all.split(' ').map(|g| g.split('@').next().unwrap()).collect::<Vec<_>>().join(" ")
}

fn every(v: u32) -> Vec<u8> {
    lookup(6, &(1..ALL).map(|g| (g, v)).collect::<Vec<_>>(), 2, ALL)
}

/// C（字形 3）だけにクラスのある、状態が 1 つの文脈の副表。
fn on_c(row: &[u16], entries: Entries<'_>, table: Vec<u8>, text: &str) -> String {
    ids(1, contextual(&machine(5, &[(3, 4)], &[row, row], entries), &[table], ALL), text)
}

/// 印を置いていないときの「印の置き換え」は、1 つ目の字形に当たる。
#[test]
fn contextual_without_a_mark() {
    assert_eq!(on_c(&[0, 0, 0, 0, 1], &[(0, 0, &[N, N]), (0, 0, &[0, N])], every(20), "ABCD"), "20=0 2=1 3=2 4=3");
}

/// 文の終わりの遷移は、印を置いてあるときだけ働く（今の字形は、最後の字形）。
#[test]
fn contextual_at_the_end() {
    let entries = |more| [(0, 0, &[N, N][..]), (0, 0, more), (0, 0x8000, &[N, N])];
    assert_eq!(on_c(&[1, 0, 0, 0, 0], &entries(&[N, 0]), every(20), "ABCD"), "1=0 2=1 3=2 4=3");
    assert_eq!(on_c(&[1, 0, 0, 0, 2], &entries(&[0, N]), every(20), "ABCD"), "1=0 2=1 20=2 4=3");
    assert_eq!(on_c(&[1, 0, 0, 0, 2], &entries(&[0, 0]), every(20), "ABCD"), "1=0 2=1 20=2 20=3");
    assert_eq!(on_c(&[1, 0, 0, 0, 2], &entries(&[0, 0]), every(20), "ABC"), "1=0 2=1 20=2");
}

/// 値 0 は字形 0、値 0xFFFF は消す。書体にない番号もそのまま入る。
#[test]
fn substituted_values() {
    let one = |v| on_c(&[0, 0, 0, 0, 1], &[(0, 0, &[N, N]), (0, 0, &[N, 0])], every(v), "ABCD");
    assert_eq!([one(0), one(0xffff), one(500)], ["1=0 2=1 0=2 4=3", "1=0 2=1 4=3", "1=0 2=1 500=2 4=3"]);
    let plain = |v| ids(4, lookup(6, &[(3, v)], 2, ALL), "ABCD");
    assert_eq!([plain(0), plain(0xffff), plain(500)], ["1=0 2=1 0=2 4=3", "1=0 2=1 4=3", "1=0 2=1 500=2 4=3"]);
}

/// 印の置き換え・今の置き換え・印を置く、の順。クラスは、置き換えたあとの字形で引く。
#[test]
fn contextual_order() {
    let next = || lookup(6, &(1..ALL - 1).map(|g| (g, u32::from(g) + 1)).collect::<Vec<_>>(), 2, ALL);
    let two = |entries: Entries<'_>, table| {
        ids(
            1,
            contextual(
                &machine(6, &[(2, 4), (3, 5)], &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]], entries),
                &[table],
                ALL,
            ),
            "ABCD",
        )
    };
    // 印を置き直す遷移の「印の置き換え」は、前の印に当たる
    assert_eq!(two(&[(0, 0, &[N, N]), (0, 0x8000, &[N, N]), (0, 0x8000, &[0, N])], every(20)), "1=0 20=1 3=2 4=3");
    assert_eq!(two(&[(0, 0, &[N, N]), (0, 0x8000, &[N, N]), (0, 0, &[0, 0])], next()), "1=0 3=1 4=2 4=3");
    // 印と今が同じ字形なら 2 度置き換わる
    let m = machine(
        5,
        &[(3, 4)],
        &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 2]],
        &[(0, 0, &[N, N]), (1, 0xc000, &[N, N]), (0, 0, &[0, 0])],
    );
    assert_eq!(ids(1, contextual(&m, &[next()], ALL), "ABCD"), "1=0 2=1 5=2 4=3");
    // 留まって置き換えると、次は新しい字形のクラスで動く（C → D → E）
    let m = machine(
        6,
        &[(3, 4), (4, 5)],
        &[&[0, 0, 0, 0, 1, 0], &[0, 0, 0, 0, 0, 2]],
        &[(0, 0, &[N, N]), (1, 0x4000, &[N, 0]), (0, 0, &[N, 0])],
    );
    assert_eq!(ids(1, contextual(&m, &[next()], ALL), "ABCE"), "1=0 2=1 5=2 5=3");
}

/// 置き換えの表の数を超える番号は、何もしない。
#[test]
fn contextual_tables_out_of_range() {
    assert_eq!(on_c(&[0, 0, 0, 0, 1], &[(0, 0, &[N, N]), (0, 0, &[7, 9000])], every(20), "ABCD"), "1=0 2=1 3=2 4=3");
}

/// A・B を積み、C を積んで動く合字。部品の値は字形の番号、合字 k は字形 k + 8（k は部品の和）。
fn join(actions: &[u32], text: &str) -> String {
    let m = machine(
        6,
        &[(1, 4), (2, 4), (3, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])],
    );
    ids(2, ligature_of(&m, actions), text)
}

fn ligature_of(m: &sumie_testkit::font_gen::aat::Machine, actions: &[u32]) -> Vec<u8> {
    let components: Vec<u16> = (0..ALL + 8).collect();
    let ligatures: Vec<u16> = (0..60).map(|k| k + 8).collect();
    ligature(m, actions, &components, &ligatures, ALL)
}

/// 積んだ字形を後ろから下ろして和を取り、`last` か `store` で合字を置く。使った部品は消え、まとまりは 1 つになる。
#[test]
fn ligatures() {
    assert_eq!(join(&[0, 0, LAST], "ABCD"), "14=0 4=3");
    assert_eq!(join(&[0, LAST], "ABCD"), "1=0 13=1 4=3");
    assert_eq!(join(&[LAST], "ABCD"), "1=0 2=1 11=2 4=3");
    // 途中の `store` で置いた合字は、次の動きの部品として消える。和は戻らない
    for actions in [[STORE, 0, LAST], [0, STORE, LAST], [STORE, STORE, LAST | STORE]] {
        assert_eq!(join(&actions, "ABCD"), "14=0 4=3");
    }
    // 間に積まない字形があれば残り、同じまとまりに入る
    assert_eq!(join(&[0, LAST], "ADCE"), "12=0 4=0 5=3");
}

/// 積み上げが足りなければやめる。前の `store` で置いた合字は残る。
#[test]
fn ligatures_that_run_out() {
    assert_eq!(join(&[0, 0, 0, LAST], "ABCD"), "1=0 2=1 3=2 4=3");
    assert_eq!(join(&[0, 0, 0, LAST], "AC"), "1=0 3=1");
    assert_eq!(join(&[STORE, 0, 0, LAST], "ABCD"), "1=0 2=1 11=2 4=3");
}

/// 合字は積み上げに残り、次の合字の部品になれる（部品の値が表になければ、ならない）。
#[test]
fn a_ligature_can_join_again() {
    assert_eq!(join(&[0, LAST], "ACC"), "23=0");
    assert_eq!(join(&[0, STORE, LAST], "ABCC"), "25=0");
    let m = machine(
        6,
        &[(1, 4), (3, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])],
    );
    let few: Vec<u16> = (0..8).collect();
    let end = ligature(&m, &[0, LAST], &few, &[20; 8], ALL);
    // 合字の表を部品の並びの後ろに置くので、部品 20 番は表の外になる
    assert_eq!(ids(2, end, "ACC"), "20=0 3=2");
}

/// 部品の値の位置は、今の字形からの差（負もある）。表の外なら、そこでやめる。
#[test]
fn component_offsets() {
    assert_eq!(join(&[action(0, 1), action(LAST, 0)], "ABCD"), "1=0 14=1 4=3");
    assert_eq!(join(&[action(0, -2), action(LAST, 0)], "ABCD"), "1=0 11=1 4=3");
    for off in [1000, -100] {
        assert_eq!(join(&[action(0, off), action(LAST, 0)], "ABCD"), "1=0 2=1 3=2 4=3");
    }
    assert_eq!(join(&[action(STORE, 0), action(LAST, -100)], "ABCD"), "1=0 2=1 11=2 4=3");
}

/// 積まずに動く・文の終わりでは動かない・同じ字形を 2 度積んでも 1 つ。
#[test]
fn ligature_transitions() {
    let run = |m, actions: &[u32], text| ids(2, ligature_of(&m, actions), text);
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let glyphs = [(1, 4), (2, 4), (3, 5)];
    let m = machine(6, &glyphs, &[row, row], &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0x2000, &[0])]);
    assert_eq!(run(m, &[0, LAST], "ABCD"), "11=0 3=2 4=3");
    let row: &[u16] = &[2, 0, 0, 0, 1];
    let m = machine(5, &[(1, 4), (2, 4), (3, 4)], &[row, row], &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])]);
    assert_eq!(run(m, &[0, LAST], "ABC"), "1=0 2=1 3=2");
    let m = machine(
        6,
        &glyphs,
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 3]],
        &[(0, 0, &[0]), (0, 0x8000, &[0]), (1, 0xc000, &[0]), (0, 0xa000, &[0])],
    );
    assert_eq!(run(m, &[0, 0, LAST], "ABCD"), "14=0 4=3");
}

/// 積み上げは 64 まで。超えたら古いものから忘れる：後ろの 3 つを使う合字は、いくつ積んでいても同じ。
#[test]
fn a_deep_stack_forgets_the_oldest() {
    for n in [3usize, 62, 63, 64, 65, 200] {
        let text = "A".repeat(n) + "CD";
        let got = join(&[0, 0, LAST], &text);
        assert!(got.ends_with(&format!(" 13={} 4={}", n - 2, n + 1)), "{n}：{got}");
    }
}

/// 終わりから当てる副表は、逆の順に見る。
#[test]
fn backwards() {
    // C の次（後ろからなので、前の字形）を置き換える
    let m = || {
        machine(
            5,
            &[(3, 4)],
            &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 1], &[0, 2, 0, 0, 2]],
            &[(0, 0, &[N, N]), (2, 0, &[N, N]), (0, 0, &[N, 0])],
        )
    };
    assert_eq!(ids(1, contextual(&m(), &[every(20)], ALL), "ABCD"), "1=0 2=1 3=2 20=3");
    assert_eq!(ids(1 | 0x4000_0000, contextual(&m(), &[every(20)], ALL), "ABCD"), "1=0 20=1 3=2 4=3");
}

/// 縦だけの副表は飛ばし、両方の向きの副表は使う。旗の立たない副表も飛ばす。
#[test]
fn direction_flags() {
    let to = || lookup(6, &[(3, 20)], 2, ALL);
    assert_eq!(ids(4 | 0x8000_0000, to(), "ABC"), "1=0 2=1 3=2");
    assert_eq!(ids(4 | 0xa000_0000, to(), "ABC"), "1=0 2=1 20=2");
}

/// 挿入：A に印を置き、C で `flags` の挿入（今の字形のそばに 20 から、印の字形のそばに 22 から）。
fn puts(flags: u16, text: &str) -> String {
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = machine(6, &[(1, 5), (3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, flags, &[0, 2]), (0, 0x8000, &[N, N])]);
    ids(5, insertion(&m, &[20, 21, 22, 19], ALL), text)
}

/// 挿す所（今の字形・印の字形の、前か後ろ）と数。挿した字形のまとまりは、そばの字形と同じ。延ばしの旗は効かない。
#[test]
fn insertions() {
    let current = |flags| puts(flags, "BACD");
    assert_eq!([current(0x3000), current(0x20)], ["2=0 1=1 3=2 4=3", "2=0 1=1 3=2 20=2 4=3"]);
    assert_eq!([current(0x40), current(0x840)], ["2=0 1=1 3=2 20=2 21=2 4=3", "2=0 1=1 20=2 21=2 3=2 4=3"]);
    assert_eq!([current(1), current(2)], ["2=0 1=1 22=1 3=2 4=3", "2=0 1=1 22=1 19=1 3=2 4=3"]);
    assert_eq!([current(0x402), current(0xc22)], ["2=0 22=1 19=1 1=1 3=2 4=3", "2=0 22=1 19=1 1=1 20=2 3=2 4=3"]);
    assert_eq!(current(0x3022), "2=0 1=1 22=1 19=1 3=2 20=2 4=3");
    // 印を置いていなければ、印は 1 つ目の字形
    assert_eq!(puts(1, "BDC"), "2=0 22=0 4=1 3=2");
    // 並びの外まで数えるなら、1 つも挿さない
    assert_eq!([current(0x80), current(0xa0), current(0x23)].map(|s| s.split(' ').count()), [8, 4, 5]);
}

/// 続きの字形：進むなら、挿した字形を飛ばす。留まるなら、後ろに挿したときは同じ字形、前に挿したときは挿した 1 つ目の字形から。
#[test]
fn insertions_go_on_from() {
    // 状態 2：C なら 21、20 なら 22 を後ろに挿して、状態 3（何もしない）
    let run = |flags: u16, text: &str| {
        let start: &[u16] = &[0, 0, 0, 0, 1, 0];
        let states: [&[u16]; 4] = [start, start, &[4, 4, 4, 4, 2, 3], &[4, 4, 4, 4, 4, 4]];
        let entries: Entries<'_> =
            &[(0, 0, &[N, N]), (2, flags, &[0, N]), (3, 0x20, &[1, N]), (3, 0x20, &[2, N]), (3, 0, &[N, N])];
        ids(5, insertion(&machine(6, &[(3, 4), (20, 5)], &states, entries), &[20, 21, 22], ALL), text)
    };
    assert_eq!([run(0x20, "ACCB"), run(0x820, "ACCB")], ["1=0 3=1 20=1 3=2 21=2 2=3", "1=0 20=1 3=1 3=2 21=2 2=3"]);
    assert_eq!([run(0x4020, "ACB"), run(0x4820, "ACB")], ["1=0 3=1 21=1 20=1 2=2", "1=0 20=1 22=1 3=1 2=2"]);
}

/// 文の終わりで、最後の字形のそばに挿して留まれば、挿した 1 つ目の字形から続ける。印のそばに挿しただけなら、そこで終わる。
#[test]
fn insertions_at_the_end_go_on() {
    let start: &[u16] = &[1, 0, 0, 0, 3, 0];
    let run = |flags: u16, more: &[u16]| {
        let states: [&[u16]; 4] = [start, start, &[4, 4, 4, 4, 4, 2], &[4; 6]];
        let entries: Entries<'_> =
            &[(0, 0, &[N, N]), (2, flags, more), (3, 0x20, &[2, N]), (0, 0x8000, &[N, N]), (3, 0, &[N, N])];
        ids(5, insertion(&machine(6, &[(1, 4), (20, 5)], &states, entries), &[20, 20, 21], ALL), "ABC")
    };
    assert_eq!([run(0x4020, &[0, N]), run(0x20, &[0, N])], ["1=0 2=1 3=2 20=2 21=2", "1=0 2=1 3=2 20=2"]);
    assert_eq!([run(0x4840, &[0, N]), run(0x840, &[0, N])], ["1=0 2=1 3=2 20=2 21=2 20=2", "1=0 2=1 3=2 20=2 20=2"]);
    assert_eq!(run(0x4001, &[N, 0]), "1=0 20=0 2=1 3=2");
}

/// 動き出す字形に、もう置き換わった字形も数えるかは、挿入の前の字形の数（4 から）で決まる。
#[test]
fn insertions_do_not_make_a_run_long() {
    // C のあとに 20 を挿す → A を 19 にする → 2 つ目からの字形を 21 にする（A にだけクラスがあり、表にない字形でも動く）
    let row: &[u16] = &[0, 0, 0, 0, 1];
    let put = machine(5, &[(3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, 0x20, &[0, N])]);
    let row: &[u16] = &[0, 1, 1, 1, 1];
    let entries: Entries<'_> = &[(0, 0, &[N, N]), (2, 0, &[N, N]), (2, 0, &[N, 0])];
    let turn = machine(5, &[(1, 4)], &[row, row, &[0, 2, 2, 2, 2]], entries);
    let subtables = vec![
        (5, 1, insertion(&put, &[20], ALL)),
        (4, 1, lookup(6, &[(1, 19)], 2, ALL)),
        (1, 1, contextual(&turn, &[every(21)], ALL)),
    ];
    let font = letters(ALL).table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }]));
    let run = |text| clusters(&line(font.clone(), text));
    assert_eq!([run("ABC"), run("ABCD")], ["19=0 2=1 3=2 20=2", "19=0 21=1 21=2 21=2 21=3"]);
}

/// 印は、印のそばに挿す前の番号に付く：挿した分だけ、今の字形より前になる。
#[test]
fn a_mark_does_not_move_with_the_insertion() {
    let row: &[u16] = &[1, 0, 0, 0, 1];
    let m = machine(5, &[(3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, 0x8001, &[N, 0])]);
    let run = |text| ids(5, insertion(&m, &[20], ALL), text);
    // 2 つ目の C は、1 つ目の C（番号 0）のあとに挿す。その次からの印は、1 つ前の字形の番号
    assert_eq!(
        [run("C"), run("CC"), run("CCC")],
        ["3=0 20=0 20=0", "3=0 20=0 20=0 20=0 3=1", "3=0 20=0 20=0 20=0 3=1 20=1 3=2"]
    );
}

/// 消した字形のそばに挿した字形は、状態機械には見えるが、終わりに消える。0xFFFF を挿すと、続けて挿した字形と、（前に挿すなら）そばの
/// 字形も消える。
#[test]
fn insertions_beside_deleted_glyphs() {
    // C を消し、消した字形（クラス 2）のそばに 20 を挿し、20 の次の字形を 19 にする
    let run = |flags: u16| {
        let gone: &[u16] = &[0, 0, 1, 0];
        let put = machine(4, &[(3, 3)], &[gone, gone], &[(0, 0, &[N, N]), (0, flags, &[0, N])]);
        let start: &[u16] = &[0, 0, 0, 0, 1];
        let next = machine(
            5,
            &[(20, 4)],
            &[start, start, &[2, 2, 2, 2, 2]],
            &[(0, 0, &[N, N]), (2, 0, &[N, N]), (0, 0, &[N, 0])],
        );
        let subtables = vec![
            (4, 1, lookup(6, &[(3, 0xffff)], 2, ALL)),
            (5, 1, insertion(&put, &[20], ALL)),
            (1, 1, contextual(&next, &[every(19)], ALL)),
        ];
        clusters(&line(letters(ALL).table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }])), "ACB"))
    };
    assert_eq!([run(0), run(0x20), run(0x820)], ["1=0 2=2", "1=0 19=2", "1=0 2=2"]);
    let insert = |flags: u16, with: &[u16]| {
        let row: &[u16] = &[0, 0, 0, 0, 1];
        let m = machine(5, &[(3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, flags, &[0, N])]);
        ids(5, insertion(&m, with, ALL), "ACB")
    };
    assert_eq!([insert(0x60, &[20, N, 21]), insert(0x860, &[20, N, 21])], ["1=0 3=1 20=1 2=2", "1=0 20=1 2=2"]);
}

/// 終わりから当てる副表では、前と後ろも逆になる。
#[test]
fn insertions_from_the_end() {
    let row: &[u16] = &[0, 0, 0, 0, 1];
    let m = |flags| machine(5, &[(3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, flags, &[0, N])]);
    let run = |flags| ids(5 | DESCENDING, insertion(&m(flags), &[20, 21], ALL), "ACB");
    assert_eq!([run(0x40), run(0x840)], ["1=0 21=1 20=1 3=1 2=2", "1=0 3=1 21=1 20=1 2=2"]);
}

/// 終わらずに挿し続ける機械は、字形の数の頭打ちか歩数で止まる。止まるまでに挿した字形は残る。
#[test]
fn endless_insertions_stop() {
    let endless = |flags: u16| {
        let row: &[u16] = &[0, 0, 0, 0, 1];
        let m = machine(5, &[(3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, flags, &[0, 0])]);
        let font = letters(ALL).table(b"morx", only(5, insertion(&m, &[3; 31], ALL))).build();
        shape(font, &AatInput { text: "ABC", ..AatInput::default() })
    };
    // 今の字形のそばに 31 字形ずつ：字形の数の頭打ち（3 × 32 ＋ 1,024）の手前まで
    let (r, glyphs) = endless(0x4000 | 31 << 5);
    assert_eq!((r.stopped, r.capped, glyphs.len()), (true, true, 3 + 31 * 36));
    // 今の字形と、遠い印のそばに 1 字形ずつ：戻って進む字形も歩数に数える
    let (r, glyphs) = endless(0x4000 | 1 << 5 | 1);
    assert!(r.stopped && !r.capped && glyphs.len() < 400, "{r:?} {}", glyphs.len());
    // 印のそばへの挿入が頭打ちに当たっても、あとの副表は当てない
    let row: &[u16] = &[0, 0, 0, 0, 0];
    let marked = insertion(&machine(5, &[(1, 4)], &[row, row], &[(0, 31, &[N, 0])]), &[1; 31], ALL);
    let subtables = vec![(5, 1, marked.clone()), (5, 1, marked), (4, 1, lookup(6, &[(1, 5)], 2, ALL))];
    let table = morx(&[Chain { default: 1, features: vec![], subtables }]);
    let text = "A".repeat(100);
    let (r, glyphs) =
        shape(letters(ALL).table(b"morx", table).build(), &AatInput { text: &text, ..AatInput::default() });
    assert_eq!((r.stopped, r.capped, glyphs.len()), (true, true, 100 + 31 * 133));
    assert!(glyphs.iter().all(|g| g.glyph == 1));
}

/// 挿入の副表は、挿す数と番号の両方がある遷移を、動き出す字形が起こすときだけ当てる：起こさなければ、並びに A（クラス 1）や、文の終わりで
/// 挿す遷移があっても、副表ごと飛ばす。
#[test]
fn insertions_need_a_count_and_a_glyph_to_start() {
    let row: &[u16] = &[1, 0, 0, 0, 2];
    let run = |e: (u16, u16, &[u16])| {
        let m = machine(5, &[(3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, 0x20, &[0, N]), e]);
        ids(5, insertion(&m, &[20], ALL), "ACB")
    };
    let ends = [(0, 0x20, &[N, N]), (0, 0, &[0, N]), (0, 1, &[N, N])].map(|e| run((e.0, e.1, e.2)));
    assert_eq!(ends, ["1=0 3=1 2=2"; 3]);
    let starts = [(0, 0x8000, &[N, N]), (0, 0x8000, &[0, 0]), (1, 0, &[N, N])].map(|e| run((e.0, e.1, e.2)));
    assert_eq!(starts, ["1=0 3=1 2=2 20=2"; 3]);
    assert_eq!(run((0, 0x20, &[0, N])), "1=0 3=1 20=1 2=2 20=2");
}

/// 消した字形のそばに挿した字形も消えるので、そのまたそばに挿しても、何も残らない。
#[test]
fn insertions_beside_the_lost() {
    // 消した字形（クラス 2）のそばに 20 を、20 のそばに 21 を挿す
    let run = |first: u16, second: u16| {
        let on = |row: &[u16], flags: u16, with: u16| {
            insertion(&machine(5, &[(20, 4)], &[row, row], &[(0, 0, &[N, N]), (0, flags, &[0, N])]), &[with], ALL)
        };
        let subtables = vec![
            (4, 1, lookup(6, &[(3, 0xffff)], 2, ALL)),
            (5, 1, on(&[0, 0, 1, 0, 0], first, 20)),
            (5, 1, on(&[0, 0, 0, 0, 1], second, 21)),
        ];
        let table = morx(&[Chain { default: 1, features: vec![], subtables }]);
        clusters(&line(letters(ALL).table(b"morx", table), "ACB"))
    };
    for (first, second) in [(0x20, 0x20), (0x20, 0x820), (0x820, 0x20), (0x820, 0x820)] {
        assert_eq!(run(first, second), "1=0 2=2", "{first:x} {second:x}");
    }
}

/// 消した字形を部品にして合字を作っても、消えたまま：番号は変わるので、あとの副表はふつうの字形として読み、その合字の部品にもなる。
#[test]
fn deleted_glyphs_stay_lost_as_ligatures() {
    let step: &[u16] = &[0, 0, 0, 0, 1, 2];
    let pair = |a: (u16, u16), b: (u16, u16), to: u16| {
        let m = machine(6, &[a, b], &[step, step], &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])]);
        (2, 1, ligature(&m, &[0, LAST], &[0; 32], &[to], ALL))
    };
    // 消した字形（クラス 2）と、すぐ後ろの C を合わせる。消した字形の部品は 0 番目
    let over = |to: u16| {
        let states: [&[u16]; 3] = [&[0, 0, 1, 0, 0], &[0; 5], &[0, 0, 0, 0, 2]];
        let m = machine(5, &[(3, 4)], &states, &[(0, 0, &[0]), (2, 0x8000, &[0]), (0, 0xa000, &[0])]);
        (2, 1, ligature(&m, &[0, action(LAST, -0xffff)], &[0; 32], &[to], ALL))
    };
    let run = |subtables: Vec<(u32, u32, Vec<u8>)>| {
        let table = morx(&[Chain { default: 1, features: vec![], subtables }]);
        clusters(&line(letters(ALL).table(b"morx", table), "ABCD"))
    };
    let to = |g: u16, v: u32| (4, 1, lookup(6, &[(g, v)], 2, ALL));
    // B を、合字 20 の部品として消すか、置き換えで消す
    for (first, rest) in [(pair((1, 4), (2, 5), 20), "20=0"), (to(2, 0xffff), "1=0")] {
        for then in [vec![], vec![to(21, 5)]] {
            assert_eq!(run([vec![first.clone(), over(21)], then].concat()), format!("{rest} 4=3"));
        }
        // その合字 21 と D を 22 にしても、21 の所に置くので残らない
        assert_eq!(run(vec![first, over(21), pair((4, 5), (21, 4), 22)]), rest);
    }
    // 残る字形に置いた合字は残る
    assert_eq!(run(vec![pair((1, 4), (2, 5), 20), over(21), pair((20, 4), (21, 5), 22)]), "22=0 4=3");
}

/// 途中で切れた表・知らない種類でも、落ちずに続ける。
#[test]
fn truncated_tables() {
    let m = machine(
        6,
        &[(1, 4), (3, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])],
    );
    for table in [
        only(2, ligature_of(&m, &[0, LAST])),
        only(1, contextual(&m, &[every(5)], ALL)),
        only(4, every(5)),
        only(0, rearrangement(&m, ALL)),
        only(5, insertion(&m, &[1, 2], ALL)),
        only(3, vec![0; 40]),
    ] {
        for n in (0..table.len()).step_by(3) {
            shape(
                letters(ALL).table(b"morx", table[..n].to_vec()).build(),
                &AatInput { text: "ABCDAC", ..AatInput::default() },
            );
        }
    }
}

/// 部品はちょうど 64 まで。
#[test]
fn a_ligature_takes_sixty_four_glyphs() {
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = machine(6, &[(1, 4), (3, 5)], &[row, row], &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])]);
    let run = |n: usize| {
        let actions: Vec<u32> = (1..=n).map(|k| if k == n { LAST } else { 0 }).collect();
        ids(2, ligature(&m, &actions, &[0; 32], &[20, 20], ALL), &("A".repeat(n - 1) + "CD"))
    };
    assert_eq!((run(63).as_str(), run(64).as_str()), ("20=0 4=63", "20=0 4=64"));
    // 65 は積みきれず、合字にならない（HarfBuzz は 64 個を回り続けて、どれも消してしまう。システムの書体に例はない）
    assert_eq!(run(65).split(' ').count(), 66);
}

/// 合字は、端の字形と同じまとまりの、範囲の外の字形も巻き込む（前も後ろも。後ろから当てても同じ）。
#[test]
fn ligatures_take_whole_clusters() {
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let join = |a: u16, b: u16, to: u16| {
        let m = machine(6, &[(a, 4), (b, 5)], &[row, row], &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])]);
        ligature(&m, &[0, LAST], &[0; 32], &[to, to], ALL)
    };
    let run = |kind: u32, second: Vec<u8>, text: &str| {
        let subtables = vec![(2, 1, join(2, 3, 20)), (kind, 1, second)];
        let table = morx(&[Chain { default: 1, features: vec![], subtables }]);
        clusters(&line(letters(ALL).table(b"morx", table), text))
    };
    // B D C → 20（D は同じまとまりに残る）のあと、A と 20、D と E
    assert_eq!(run(2, join(1, 20, 21), "ABDCE"), "21=0 4=0 5=4");
    assert_eq!(run(2, join(4, 5, 22), "ABDCEF"), "1=0 20=1 22=1 6=5");
    assert_eq!(run(2 | DESCENDING, join_back(), "ABDCEF"), "1=0 20=1 22=1 6=5");
    // 範囲の外の字形も、1 つが 1 歩：動き 2・範囲の 2 字形・外の 2 字形（D と、C の抜けがら）
    let steps = |second: Vec<u8>| {
        let table =
            morx(&[Chain { default: 1, features: vec![], subtables: vec![(2, 1, join(2, 3, 20)), (2, 1, second)] }]);
        let font = letters(ALL).table(b"morx", table).build();
        shape(font, &AatInput { text: "ABDCE", ..AatInput::default() }).0.steps
    };
    assert_eq!([steps(join(1, 20, 21)), steps(join(1, 9, 21))], [23 + 6, 23]);
}

/// 向きが文字の種類と逆の区切りでは、合字のまとまりが、進む向きの始めの側へ伸びていく：そこを見る字形も 1 つが 1 歩（数えないと、
/// 字の数の 2 乗のループが、手間を払わずに回る）。
#[test]
fn ligatures_growing_in_a_turned_run_take_steps() {
    let font = letters(ALL).table(b"morx", only(2, growing_ligature(ALL))).build();
    let steps = |n: usize, turned: bool| {
        let text = "A".repeat(n);
        let r = shape(font.clone(), &AatInput { text: &text, turned, ..AatInput::default() }).0;
        (r.steps, r.stopped)
    };
    assert_eq!([100, 1000].map(|n| steps(n, false)), [(599, false), (5999, false)]);
    assert_eq!([100, 1000, 3000].map(|n| steps(n, true)), [(5450, false), (504_500, false), (3_088_384, true)]);
}

/// 終わりから：E を積んで、D で動く。
fn join_back() -> Vec<u8> {
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = machine(6, &[(4, 5), (5, 4)], &[row, row], &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])]);
    ligature(&m, &[0, LAST], &[0; 32], &[22, 22], ALL)
}

/// 版 1 の表も当てる（HarfBuzz・harfrust・CoreText）。版 0 は読まない。版 3 で字形の覆いの表がないもの（壊れた表）も当てる（HarfBuzz は
/// 当てない。実物の版 3 にはある）。
#[test]
fn table_versions() {
    let run = |version: u8| {
        let mut table = only(4, lookup(6, &[(3, 20)], 2, ALL));
        table[1] = version;
        clusters(&line(letters(ALL).table(b"morx", table), "ABCD"))
    };
    assert_eq!([run(1), run(2), run(3)], ["1=0 2=1 20=2 4=3"; 3]);
    assert_eq!(run(0), "1=0 2=1 3=2 4=3");
}

/// 並べ替え：A で始め、B で終わって `verb` の動き。
fn between(verb: u16) -> Vec<u8> {
    let start: &[u16] = &[0, 0, 0, 0, 1, 0];
    let m = machine(
        6,
        &[(1, 4), (2, 5)],
        &[start, start, &[2, 2, 2, 2, 2, 3]],
        &[(0, 0, &[]), (2, 0x8000, &[]), (2, 0, &[]), (0, 0x2000 | verb, &[])],
    );
    rearrangement(&m, ALL)
}

/// 並べ替えの 16 通り。範囲の全部が 1 つのまとまりになる。動かす数より短い範囲と、64 字形を超える範囲は、そのまま。
#[test]
fn rearrangements() {
    let all: Vec<String> = (0..16).map(|verb| clusters(&ids(0, between(verb), "FACDEBF"))).collect();
    let moved = [
        "1=1 3=2 4=3 5=4 2=5", // 動かさない
        "3=1 4=1 5=1 2=1 1=1", // Ax → xA
        "2=1 1=1 3=1 4=1 5=1", // xD → Dx
        "2=1 3=1 4=1 5=1 1=1", // AxD → DxA
        "4=1 5=1 2=1 1=1 3=1", // ABx → xAB
        "4=1 5=1 2=1 3=1 1=1", // ABx → xBA
        "5=1 2=1 1=1 3=1 4=1", // xCD → CDx
        "2=1 5=1 1=1 3=1 4=1", // xCD → DCx
        "5=1 2=1 3=1 4=1 1=1", // AxCD → CDxA
        "2=1 5=1 3=1 4=1 1=1", // AxCD → DCxA
        "2=1 4=1 5=1 1=1 3=1", // ABxD → DxAB
        "2=1 4=1 5=1 3=1 1=1", // ABxD → DxBA
        "5=1 2=1 4=1 1=1 3=1", // ABxCD → CDxAB
        "5=1 2=1 4=1 3=1 1=1", // ABxCD → CDxBA
        "2=1 5=1 4=1 1=1 3=1", // ABxCD → DCxAB
        "2=1 5=1 4=1 3=1 1=1", // ABxCD → DCxBA
    ];
    assert_eq!(all, moved.map(|m| format!("6=0 {m} 6=6")));
    let run = |verb, text: &str| ids(0, between(verb), text);
    assert_eq!([run(12, "ACB"), run(12, "ACCB")], ["1=0 3=1 2=2", "3=0 2=0 1=0 3=0"]);
    let long = |n: usize| run(1, &("A".to_owned() + &"C".repeat(n - 2) + "B"));
    assert!(long(64).ends_with(" 2=0 1=0") && long(65).ends_with(" 3=63 2=64"));
}

/// 重なる範囲のまとまり。
#[test]
fn overlapping_rearrangements() {
    // 後ろから当てると、始めの側の外（D）は、もとのまとまりに残る
    let overlap = |back: bool| {
        let start: &[u16] = &[0, 0, 0, 0, 1, 0, 0];
        let glyphs = if back { [(2, 6), (3, 5), (4, 4)] } else { [(1, 4), (2, 5), (3, 6)] };
        let states: [&[u16]; 5] =
            [start, start, &[0, 0, 0, 0, 0, 2, 0], &[0, 0, 0, 0, 0, 3, 0], &[0, 0, 0, 0, 0, 0, 4]];
        let entries: Entries<'_> =
            &[(0, 0, &[]), (2, 0x8000, &[]), (3, 0x6004, &[]), (4, 0xa004, &[]), (0, 0x2004, &[])];
        ids(if back { DESCENDING } else { 0 }, rearrangement(&machine(7, &glyphs, &states, entries), ALL), "ABCDE")
    };
    assert_eq!(overlap(false), "1=0 2=0 3=0 4=3 5=4");
    assert_eq!(overlap(true), "1=0 2=1 3=1 4=2 5=4");
}

/// 前の副表で範囲の端の字形と 1 つのまとまりになった、範囲の外の字形も、同じまとまりに入る。後ろから当てる副表の、始めの側の外だけは残る。
#[test]
fn rearrangements_take_the_clusters_at_the_ends() {
    let run = |back: bool| {
        let swap = |from: u16, to: u16| {
            let start: &[u16] = &[0, 0, 0, 0, 1, 0];
            let mut glyphs = [(from, 4), (to, 5)];
            glyphs.sort_by_key(|g| g.0);
            let states = [start, start, &[2, 2, 2, 2, 2, 3]];
            let entries: Entries<'_> = &[(0, 0, &[]), (2, 0x8000, &[]), (2, 0, &[]), (0, 0x2001, &[])];
            rearrangement(&machine(6, &glyphs, &states, entries), ALL)
        };
        // DE を ED にしてから、A と E を両端にして動かす
        let next = if back { (DESCENDING, 1, swap(5, 1)) } else { (0, 1, swap(1, 5)) };
        let subtables = vec![(0, 1, swap(4, 5)), next];
        clusters(&line(
            letters(ALL).table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }])),
            "ABCDE",
        ))
    };
    assert_eq!([run(false), run(true)], ["2=0 3=0 5=0 1=0 4=0", "5=0 1=0 2=0 3=0 4=3"]);
}

/// 向きが文字の種類と逆の区切りでは、まとまりの番号が小さくなっていく：並べ替えのまとまりは、どちらの向きの副表でも、進む向きの始めの側の外を
/// 入れず、先の側の外を入れる。
#[test]
fn rearrangements_in_a_turned_run() {
    // 組む順は C、A ＋ U+0305、B。U+0305 と B を入れ替える
    let run = |back: bool| {
        let start: &[u16] = &[0, 0, 0, 0, 1, 0];
        let glyphs = if back { [(2, 4), (9, 5)] } else { [(2, 5), (9, 4)] };
        let states = [start, start, &[2, 2, 2, 2, 2, 3]];
        let entries: Entries<'_> = &[(0, 0, &[]), (2, 0x8000, &[]), (2, 0, &[]), (0, 0x2001, &[])];
        let body = rearrangement(&machine(6, &glyphs, &states, entries), ALL);
        let font = letters_and_others().table(b"morx", only(if back { DESCENDING } else { 0 }, body));
        let input = AatInput { text: "BA\u{305}C", turned: true, ..AatInput::default() };
        clusters(&places(&shape(font.build(), &input).1))
    };
    assert_eq!([run(false), run(true)], ["3=3 1=1 2=0 9=0", "3=3 1=0 2=0 9=0"]);
}

/// 並べ替えと挿入の歩の数え方（determinism.md §8.1 の M）。
#[test]
fn steps_of_rearrangements_and_insertions() {
    let steps = |kind: u32, body: Vec<u8>, text: &str| {
        let font = letters(ALL).table(b"morx", only(kind, body)).build();
        shape(font, &AatInput { text, ..AatInput::default() }).0.steps
    };
    // 範囲の字形 1 つと、まとめる字形 1 つ
    let turned = |text: &str| steps(0, between(1), text) - steps(0, between(0), text);
    assert_eq!([turned("ACB"), turned("ACCCCCB")], [6, 14]);
    // 挿す字形 1 つと、前に挿した所（初めは並びの頭）から挿す所までの字形 1 つ。動き出す字形（C）があれば、並びの字形 1 つと 64
    let row: &[u16] = &[0, 0, 0, 0, 1];
    let put = |on: u16, count: u16, most: usize| {
        let m = machine(5, &[(on, 4)], &[row, row], &[(0, 0, &[N, N]), (0, count << 5, &[0, N])]);
        insertion(&m, &vec![20; most], ALL)
    };
    // 動き出す字形を探す 1〜5・写す 5 ＋ 64・遷移 6 のほか
    let added = |count, text: &str, found: u64| steps(5, put(3, count, 3), text) - (found + 5 + 64 + 6);
    let quiet = steps(5, put(4, 1, 3), "AAAAC") - 5;
    let all = [added(1, "CAAAA", 1), added(1, "AAAAC", 5), added(3, "AAAAC", 5), added(1, "CAAAC", 1)];
    assert_eq!(all.map(|n| n - quiet), [1, 1 + 4, 3 + 4, 2 + 3]);
    // 終わりから当てる副表では、終わりから探す
    let back = |text: &str| steps(5 | DESCENDING, put(3, 1, 3), text);
    assert_eq!(back("CAAAA") - back("AAAAC"), 4 + 4);
    // 印のそばへ戻って挿す：書き終わった所との差。後ろに挿したあとは、そばの字形も書いた側に入る
    let back_to = |text: &str, flags: u16| {
        let row: &[u16] = &[0, 0, 0, 0, 1, 2];
        let m =
            machine(6, &[(1, 5), (3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, 0x8000, &[N, N]), (0, flags, &[N, 0])]);
        steps(5, insertion(&m, &[20], ALL), text)
    };
    let more = |flags: u16| ["CA", "CAA", "CAAA"].map(|t| back_to(t, flags) - back_to(t, 0x20));
    assert_eq!([more(1), more(0x401)], [[1, 4, 7], [1, 3, 5]]);
    // 合字の両端がもう前の字形のまとまりに入っていれば、外は見ない（C のあとに 20 を `count` 個挿し、C と 1 つ目の 20 を合わせる：まとめる
    // 字形 2 つと、動き 2 つ）
    let join = |count: u16, perform: u16| {
        let start: &[u16] = &[0, 0, 0, 0, 1, 0];
        let entries: [(u16, u16, &[u16]); 3] = [(0, 0, &[0]), (2, 0x8000, &[0]), (0, perform, &[0])];
        let m = machine(6, &[(3, 4), (20, 5)], &[start, start, &[0, 0, 0, 0, 0, 2]], &entries);
        let subtables = vec![(5, 1, put(3, count, 31)), (2, 1, ligature(&m, &[0, LAST], &[0; 32], &[22, 22], ALL))];
        let font = letters(ALL).table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }])).build();
        let (r, glyphs) = shape(font, &AatInput { text: "C", ..AatInput::default() });
        assert_eq!(glyphs.len(), usize::from(count) + if perform & 0x2000 != 0 { 0 } else { 1 });
        r.steps
    };
    assert_eq!([3, 30].map(|n| join(n, 0xa000) - join(n, 0x8000)), [4; 2]);
}

/// 終わりの印のあとに進んでから動かすと、動かす範囲の外でも、今の字形までが 1 つのまとまりになる。その先と、文の終わりの動きは、並びの
/// 終わりまで。後ろから当てても、進む向きの先の側は、もとのまとまりの全部を入れる。
#[test]
fn rearrangements_after_the_last_mark() {
    // A で始め、B で終わり、`at` の字形（なければ文の終わり）で動かす
    let run = |back: bool, at: Option<u16>, text: &str| {
        let start: &[u16] = &[0, 0, 0, 0, 1, 0, 0];
        let mut glyphs = vec![(1, 4), (2, 5)];
        glyphs.extend(at.map(|g| (g, 6)));
        let wait: &[u16] = if at.is_some() { &[3, 3, 3, 3, 3, 3, 4] } else { &[4, 3, 3, 3, 3, 3, 3] };
        let m = machine(
            7,
            &glyphs,
            &[start, start, &[2, 2, 2, 2, 2, 5, 2], wait],
            &[(0, 0, &[]), (2, 0x8000, &[]), (2, 0, &[]), (3, 0, &[]), (0, 1, &[]), (3, 0x2000, &[])],
        );
        ids(if back { DESCENDING } else { 0 }, rearrangement(&m, ALL), text)
    };
    assert_eq!(run(false, Some(4), "EACBCDE"), "5=0 3=1 2=1 1=1 3=1 4=1 5=6");
    assert_eq!(run(true, Some(4), "EDCBCAE"), "5=0 4=1 3=1 1=1 2=1 3=1 5=6");
    assert_eq!(run(false, None, "EACBCDE"), "5=0 3=1 2=1 1=1 3=1 4=1 5=1");
    assert_eq!(run(true, None, "EDCBCAE"), "5=0 4=0 3=0 1=0 2=0 3=0 5=6");
}

/// 文の終わりで終わりの印が付けば、範囲は並びの最後の字形まで（期待値は HarfBuzz の出力）。
#[test]
fn rearrangements_ending_at_the_end_of_the_text() {
    let run = |back: bool, text: &str, verb: u16| {
        let start: &[u16] = &[0, 0, 0, 0, 1];
        let entries: [(u16, u16, &[u16]); 4] = [(0, 0, &[]), (2, 0x8000, &[]), (2, 0, &[]), (0, 0x2000 | verb, &[])];
        let m = machine(5, &[(1, 4)], &[start, start, &[3, 2, 2, 2, 2]], &entries);
        ids(if back { DESCENDING } else { 0 }, rearrangement(&m, ALL), text)
    };
    let short = [1, 2, 3, 5].map(|v| run(false, "ABC", v));
    assert_eq!(short, ["2=0 3=0 1=0", "3=0 1=0 2=0", "3=0 2=0 1=0", "3=0 2=0 1=0"]);
    let long = [1, 3, 5].map(|v| run(false, "BACDE", v));
    assert_eq!(long, ["2=0 3=1 4=1 5=1 1=1", "2=0 5=1 3=1 4=1 1=1", "2=0 4=1 5=1 3=1 1=1"]);
    let back = [1, 3, 5].map(|v| run(true, "EDCAB", v));
    assert_eq!(back, ["1=0 5=0 4=0 3=0 2=4", "1=0 4=0 3=0 5=0 2=4", "1=0 3=0 5=0 4=0 2=4"]);
}

/// 4 字形からの並びでは、置き換わった字形しか動き出せない機械も流す（期待値は HarfBuzz の出力）。並びにはもう A がないので、3 字形までは
/// 副表ごと飛ばす。
#[test]
fn replaced_glyphs_can_start_a_machine_from_four() {
    // A を E にしたあと：A がクラス 4 で動き出し、クラス 1（表にない字形）は E を T にする
    let turn = lookup(6, &[(1, 5)], 2, ALL);
    let row: &[u16] = &[0, 2, 0, 0, 1];
    let m = machine(5, &[(1, 4)], &[row, row], &[(0, 0, &[N, N]), (1, 0, &[N, N]), (0, 0, &[N, 0])]);
    let body = contextual(&m, &[lookup(6, &[(5, 20)], 2, ALL)], ALL);
    let run = |text: &str| {
        let subtables = vec![(4, 1, turn.clone()), (1, 1, body.clone())];
        let table = morx(&[Chain { default: 1, features: vec![], subtables }]);
        clusters(&line(letters(ALL).table(b"morx", table), text))
    };
    assert_eq!(run("AAA"), "5=0 5=1 5=2");
    assert_eq!(run("AAAA"), "20=0 20=1 20=2 20=3");
}

/// 合字の部品が足りなければ、積み上げを空にする：A と B のどちらでも積んで動く機械では、A で足りずに空になるので、B でも合字にならない
/// （期待値は HarfBuzz の出力）。
#[test]
fn missing_components_empty_the_stack() {
    let components: Vec<u16> = (0..ALL).collect();
    let run = |first: u16| {
        let row: &[u16] = &[0, 0, 0, 0, 1, 2];
        let m = machine(6, &[(1, 4), (2, 5)], &[row, row], &[(0, 0, &[0]), (0, first, &[0]), (0, 0xa000, &[0])]);
        ids(2, ligature(&m, &[0, LAST], &components, &[0, 0, 0, 20], ALL), "AB")
    };
    assert_eq!([0x8000, 0xa000].map(run), ["20=0", "1=0 2=1"]);
}

/// 歩の数え方のうち、種の固定値に出ないもの：非文脈の副表は、見る字形ごとに、1 歩と、値の表を探す分（並びの長さの 2 進の桁数 ÷ 3）。
#[test]
fn substitutions_take_search_steps() {
    let steps = |form: u16, rows: u16| {
        // 隣り合わない字形なので、どの形でも 1 つが 1 行になる
        let map: Vec<_> = (0..rows).map(|k| (1 + 2 * k, 2)).collect();
        let font = letters(ALL).table(b"morx", only(4, lookup(form, &map, 2, ALL))).build();
        shape(font, &AatInput { text: "XXXXX", ..AatInput::default() }).0.steps
    };
    for form in [2, 4, 6] {
        assert_eq!([1, 3, 4, 11].map(|n| steps(form, n) - steps(form, 1)), [0, 0, 5, 5], "形 {form}");
    }
    assert_eq!(steps(8, 11), steps(8, 1));
}

/// 副表の中の位置は、副表の外も指せる：`morx` の終わりまで読む（Thonburi などの合字の表は、ふつうは続かない記号の並びで、後ろの副表の中身を
/// 部品の値として読む）。
#[test]
fn positions_reach_past_the_subtable() {
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = machine(6, &[(1, 4), (2, 5)], &[row, row], &[(0, 0, &[0]), (0, 0x8000, &[0]), (0, 0xa000, &[0])]);
    let components: Vec<u16> = (0..ALL).collect();
    let join = |offset| ligature(&m, &[0, action(LAST, offset)], &components, &[0, 0, 0, 20, 21, 22], ALL);
    let next = lookup(6, &[(1, 20), (2, 21)], 2, ALL);
    let swap = machine(5, &[(1, 4)], &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 1]], &[(0, 0, &[N, N]), (0, 0, &[N, 0])]);
    let all: Vec<_> = (0..ALL).map(|g| (g, if g < 3 { [0, 20, 21][usize::from(g)] } else { g.into() })).collect();
    for (kind, body, want) in [
        (1, contextual(&swap, std::slice::from_ref(&next), ALL), "20=0 2=1 3=2"),
        (2, join(0), "20=0 3=2"),
        (4, lookup(0, &all, 2, ALL), "20=0 21=1 3=2"),
        (4, lookup(2, &[(1, 20), (2, 21)], 2, ALL), "20=0 21=1 3=2"),
        (4, lookup(8, &[(1, 20), (2, 21)], 2, ALL), "20=0 21=1 3=2"),
        (4, lookup(4, &[(1, 20), (2, 21)], 2, ALL), "20=0 21=1 3=2"),
        (4, next, "20=0 21=1 3=2"),
    ] {
        // 種類 4 は、頭の 4 バイト（形 0 なら字形 0 の値まで）だけを残して切るのも：使う値の全部が副表の外になる
        let most = if kind == 4 { u32::try_from(body.len()).unwrap() - 4 } else { 0 };
        for by in [0, 2, 4, 8, most] {
            let mut table = only(kind, body.clone());
            shorten(&mut table, 24, 1, 12, by);
            let got = clusters(&line(letters(ALL).table(b"morx", table), "ABC"));
            assert_eq!(got, want, "種類 {kind}・{by}");
        }
    }
    // A の部品の値を、次の副表か、次の鎖の副表の中身（字形 9 を 2 にする表の、値の 2）から読む：B の 2 と足して、合字は 4 番（21）
    for two_chains in [false, true] {
        let build = |offset| {
            let other = (4, 1, lookup(6, &[(9, 2)], 2, ALL));
            let chain = |subtables| Chain { default: 1, features: vec![], subtables };
            let first = (2, 1, join(offset));
            morx(&if two_chains {
                vec![chain(vec![first]), chain(vec![other])]
            } else {
                vec![chain(vec![first, other])]
            })
        };
        let plain = build(0);
        // 副表の中身は 36 バイト目から。部品の並びの位置は、その 20 バイト目に書いてある
        let start = 36 + usize::try_from(u32::from_be_bytes(*plain[56..].first_chunk().unwrap())).unwrap();
        let value = plain.windows(4).rposition(|w| w == [0, 9, 0, 2]).unwrap() + 2;
        let far = build(i32::try_from((value - start) / 2).unwrap() - 1);
        let got = clusters(&line(letters(ALL).table(b"morx", far), "ABC"));
        assert_eq!(got, "21=0 3=2", "{two_chains}");
    }
}
