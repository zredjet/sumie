//! 副表の種類ごとの手作りの表。期待値は HarfBuzz 15.2.0 と harfrust 0.12.0 の出力（この 2 つは、ここの全部で同じ）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{
    LAST, STORE, action, contextual, insertion, letters, ligature, lookup, rearrangement,
};

use crate::fuzzing::AatInput;
use crate::text::aat::tests::{ALL, N, line, machine, only, shape};

type Entries<'a> = &'a [(u16, u16, &'a [u16])];

/// 字形と、まとまりだけ。
fn ids(kind: u32, body: Vec<u8>, text: &str) -> String {
    let all = line(letters(ALL).table(b"morx", only(kind, body)), text);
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

/// 挿入が本当に起きる並びだけが「M6 が要る」になる（消した字形・歩数とは別）。
#[test]
fn insertion_is_for_later() {
    let m = |count: u16| {
        machine(5, &[(3, 4)], &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 1]], &[(0, 0, &[N, N]), (0, count << 5, &[0, N])])
    };
    let run = |count, text| {
        let font = letters(ALL).table(b"morx", only(5, insertion(&m(count), &[7, 8], ALL))).build();
        shape(font, &AatInput { text, ..AatInput::default() }).0.later
    };
    assert!(run(1, "ABC"));
    assert!(!run(1, "ABD"));
    assert!(!run(0, "ABC"));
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
