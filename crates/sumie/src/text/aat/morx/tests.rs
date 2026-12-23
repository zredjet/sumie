//! 副表の種類ごとの手作りの表。期待値は HarfBuzz 15.2.0 の出力（harfrust 0.12.0 も、副表の外を指す位置のほかは同じ）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{
    Chain, DESCENDING, LAST, STORE, action, contextual, insertion, letters, ligature, lookup, morx, rearrangement,
    shorten,
};

use crate::fuzzing::AatInput;
use crate::text::aat::tests::{ALL, N, line, machine, only, shape};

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

/// 並べ替えのうち、動かす字形しかない範囲を反対の端へ送るものは、字形が動かず、まとまりだけが 1 つになる。本当に動く並びと、64 字形を
/// 超える範囲（動かさない）の境目。
#[test]
fn rearrangements_that_move_nothing() {
    for verb in [4, 6] {
        assert_eq!(ids(0, between(verb), "ABC"), "1=0 2=0 3=2");
    }
    let later = |verb: u16, text: &str| {
        let input = AatInput { text, ..AatInput::default() };
        shape(letters(ALL).table(b"morx", only(0, between(verb))).build(), &input).0.later
    };
    assert!(later(1, "AB") && later(2, "AB") && later(4, "ACB") && later(6, "ACB"));
    // 動かす数より短い範囲は、何も起きない
    assert!(!later(12, "ACB") && later(12, "ACCB"));
    let long = |n: usize| "A".to_owned() + &"C".repeat(n - 2) + "B";
    assert!(later(1, &long(64)) && !later(1, &long(65)));
    // 重なる範囲：後ろから当てると、始めの側の外（D）は、もとのまとまりに残る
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
