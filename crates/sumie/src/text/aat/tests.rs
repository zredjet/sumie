//! 組んだあとの始末（結び・消した字形）と、方式の全体の決まり。期待値は、小さな書体を HarfBuzz 15.2.0・harfrust 0.12.0 に組ませた
//! 出力から（両者が違う所は、その試験に書く）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::aat::{
    Attach, CROSS_STREAM, Chain, LAST, Machine, RANDOM_GLYPHS, Track, kerx, kerx0, kerx1, kerx4, letters,
    letters_and_marks, ligature, lookup, morx, random, rearrangement, trak,
};
use sumie_testkit::font_gen::{FontBuilder, stat};

use super::{Links, NONE, PREVIOUS, work};
use crate::budget::Budget;
use crate::cancel::Never;
use crate::cost;
use crate::error::Stage;
use crate::fuzzing::{AatInput, AatOutcome, Check, ShapedGlyph, aat_shape};
use crate::text::buffer::GlyphPos;
use crate::{FontKey, FontLimits, FontSet, FontSource};

pub(super) const N: u16 = 0xffff;
pub(super) const ALL: u16 = RANDOM_GLYPHS;

pub(super) fn budget() -> Budget<'static> {
    Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never)
}

/// 書体 1 つで組む。照らしの口の中の確かめ（手間・確保・まとまりの順など）も通ること。
pub(super) fn shape(font: Vec<u8>, input: &AatInput<'_>) -> (AatOutcome, Vec<ShapedGlyph>) {
    let source = FontSource { key: FontKey([1; 32]), data: std::sync::Arc::new(font) };
    let set = FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap();
    let mut out = Vec::new();
    let r = aat_shape(&set, 0, input, &Never, &mut |g| out.push(g));
    assert_eq!(r.check, Check::Ok, "{input:?}");
    (r, out)
}

/// 「字形=まとまり@x,y」の並び（x は並びの頭から。ずれが 0 でも書く）。
pub(super) fn line(font: FontBuilder, text: &str) -> String {
    let (r, glyphs) = shape(font.build(), &AatInput { text, ..AatInput::default() });
    assert!(r.shaped && !r.later && !r.stopped, "{r:?}");
    places(&glyphs)
}

pub(super) fn places(glyphs: &[ShapedGlyph]) -> String {
    let mut x = 0;
    let one = |g: &ShapedGlyph| {
        let s = format!("{}={}@{},{}", g.glyph, g.cluster, x + g.offset[0], g.offset[1]);
        x += g.advance[0];
        s
    };
    glyphs.iter().map(one).collect::<Vec<_>>().join(" ")
}

/// 状態機械：クラスの数・字形のクラス・状態の行・遷移（次の状態・旗・続きの欄）。
pub(super) fn machine(
    classes: u16,
    glyphs: &[(u16, u16)],
    states: &[&[u16]],
    entries: &[(u16, u16, &[u16])],
) -> Machine {
    Machine {
        classes,
        glyphs: glyphs.to_vec(),
        form: 6,
        states: states.iter().map(|s| s.to_vec()).collect(),
        entries: entries.iter().map(|e| (e.0, e.1, e.2.to_vec())).collect(),
    }
}

pub(super) fn only(kind: u32, body: Vec<u8>) -> Vec<u8> {
    morx(&[Chain { default: 1, features: vec![], subtables: vec![(kind, 1, body)] }])
}

/// A と B を字形 20 の合字にする `morx`（B の字形は消える）。
fn joining() -> Vec<u8> {
    let m = machine(
        6,
        &[(1, 4), (2, 5)],
        &[&[0, 0, 0, 0, 1, 0], &[0, 0, 0, 0, 1, 0], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[0]), (2, 0x8000, &[0]), (0, 0xa000, &[0])],
    );
    let components: Vec<u16> = (0..ALL).collect();
    only(2, ligature(&m, &[0, LAST], &components, &[0, 0, 0, 20], ALL))
}

/// 消した字形は、位置が決まるまで並びに残る：合字とその次の字形は、対のカーニングでは隣り合わない（Chrome で Hoefler Text の
/// 「fly」が詰まらない）。
#[test]
fn deleted_glyphs_stand_between_a_ligature_and_the_next_glyph() {
    let font = || letters(ALL).table(b"morx", joining());
    assert_eq!(line(font(), "ABC"), "20=0@0,0 3=2@700,0");
    let pairs = kerx0(&[(3, 3, 100), (3, 20, 100), (20, 3, 100), (20, 20, 100)]);
    let kerned = || font().table(b"kerx", kerx(2, &[(0, pairs.clone())]));
    assert_eq!(line(kerned(), "ABC"), "20=0@0,0 3=2@700,0");
    // 前の字形との対・合字のない所の対は当たる
    assert_eq!(line(kerned(), "CABCC"), "3=0@0,0 20=1@630,0 3=3@1330,0 3=4@1960,0");
    // 消した字形を名指す対は当たるが、その字形の送りは残らない
    let named = kerx(2, &[(0, kerx0(&[(20, N, 40), (N, 3, 60)]))]);
    assert_eq!(line(font().table(b"kerx", named), "ABC"), "20=0@0,0 3=2@750,0");
}

/// 結びは、消した字形も並びにあるうちに解く（`trak` が消した字形にも足した分だけ、相手まで戻る）。
#[test]
fn links_are_resolved_before_deleted_glyphs_go() {
    let m = machine(
        6,
        &[(3, 5), (20, 4)],
        &[&[0, 0, 0, 0, 1, 0], &[0, 0, 0, 0, 1, 0], &[0, 0, 3, 0, 1, 2]],
        &[(0, 0, &[N]), (2, 0x8000, &[N]), (0, 0, &[0]), (2, 0, &[N])],
    );
    let font = letters(ALL)
        .table(b"morx", joining())
        .table(b"kerx", kerx(2, &[(4, kerx4(&m, &Attach::Places(vec![[100, 50, 10, 5]]), ALL))]));
    assert_eq!(line(font.clone(), "ABCD"), "20=0@0,0 3=2@90,45 4=3@1230,0");
    let track = Track { sizes: vec![10 << 16, 20 << 16], tracks: vec![(0, vec![100, 100])] };
    let font = font.table(b"trak", trak(Some(&track), None)).table(b"STAT", stat());
    assert_eq!(line(font, "ABCD"), "20=0@0,0 3=2@-10,45 4=3@1430,0");
}

/// 並びの頭で消えた字形のまとまりは、次の字形に移る。全部消えれば何も残らない。
#[test]
fn clusters_of_deleted_glyphs_are_kept() {
    let gone = |g: &[(u16, u32)]| letters(ALL).table(b"morx", only(4, lookup(6, g, 2, ALL)));
    assert_eq!(line(gone(&[(3, 0xffff)]), "ABCD"), "1=0@0,0 2=1@510,0 4=3@1030,0");
    assert_eq!(line(gone(&[(1, 0xffff)]), "ABCD"), "2=0@0,0 3=2@520,0 4=3@1050,0");
    assert_eq!(line(gone(&[(1, 0xffff), (2, 0xffff)]), "ABCD"), "3=0@0,0 4=3@530,0");
    assert_eq!(line(gone(&[(1, 0xffff), (2, 0xffff)]), "AB"), "");
}

fn at(x_advance: i32, x_offset: i32, y_offset: i32) -> GlyphPos {
    GlyphPos { x_advance, y_advance: 0, x_offset, y_offset }
}

fn resolved(to: &[u32], pos: &[GlyphPos]) -> Vec<(i32, i32)> {
    let b = budget();
    let mut links = Links::new(&b);
    for (k, &l) in to.iter().enumerate() {
        links.set(to.len(), k, l).unwrap();
    }
    let mut pos = pos.to_vec();
    links.settle(&mut pos).unwrap();
    pos.iter().map(|p| (p.x_offset, p.y_offset)).collect()
}

/// 結びの連なり・後ろへの結び・輪・自分への結び・外を指す結びでも、終わって、同じ値になる。
#[test]
fn links_are_followed_without_recursion() {
    let pos = [at(100, 1, 1), at(200, 2, 20), at(300, 3, 300), at(400, 4, 4000)];
    assert_eq!(resolved(&[NONE; 4], &pos), [(1, 1), (2, 20), (3, 300), (4, 4000)]);
    // 3 → 2 → 1 → 0：相手の始めまで戻り、相手のずれを足す
    let chain = [(1, 1), (2 + 1 - 100, 21), (3 + 2 + 1 - 300, 321), (4 + 3 + 2 + 1 - 600, 4321)];
    assert_eq!(resolved(&[NONE, 0, 1, 2], &pos), chain);
    // 0 → 3（後ろの字形）
    assert_eq!(resolved(&[3, NONE, NONE, NONE], &pos)[0], (1 + 4 + 600, 4001));
    // 前の字形から、行から離れる動きだけを引き継ぐ
    assert_eq!(resolved(&[PREVIOUS; 4], &pos), [(1, 1), (2, 21), (3, 321), (4, 4321)]);
    // 輪は、初めに着いた字形を、まだ動いていないものとみなして始める
    assert_eq!(resolved(&[1, 0, NONE, NONE], &pos)[..2], [(1 - 97 + 100, 22), (2 + 1 - 100, 21)]);
    assert_eq!(resolved(&[0, NONE, NONE, 9], &pos), [(1 + 1, 2), (2, 20), (3, 300), (4, 4000)]);
}

/// 長い連なりでもスタックを使わず、手間は字形の数に比例する。
#[test]
fn long_chains_are_linear() {
    let n = 100_000usize;
    let to: Vec<u32> = (0..n).map(|k| if k + 1 < n { k as u32 + 1 } else { NONE }).collect();
    let b = budget();
    let mut links = Links::new(&b);
    for (k, &l) in to.iter().enumerate() {
        links.set(n, k, l).unwrap();
    }
    let before = b.work();
    let mut pos = vec![at(1, 0, 1); n];
    links.settle(&mut pos).unwrap();
    assert_eq!((pos[0].x_offset, pos[0].y_offset), (n as i32 - 1, n as i32));
    let each = (b.work() - before) / n as u64;
    assert!(each < 16 * cost::OP_STEP, "{each}");
}

/// 行から離れる動きは、そこから後ろの字形に続く。
#[test]
fn cross_stream_moves_the_rest_of_the_line() {
    let font = |t| letters(ALL).table(b"kerx", kerx(2, &[t]));
    let pairs = kerx0(&[(1, 2, -50), (2, 3, -31), (3, 4, 7), (1, 1, 100)]);
    assert_eq!(
        line(font((CROSS_STREAM, pairs)), "ABCDAA"),
        "1=0@0,0 2=1@510,-50 3=2@1030,-81 4=3@1560,-74 1=4@2100,-74 1=5@2610,26"
    );
    let m = machine(
        6,
        &[(1, 4), (2, 5)],
        &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0x8000, &[0])],
    );
    // −32768 は行に戻す印
    let back = kerx1(&m, &[i16::MIN, 20, -1], ALL);
    assert_eq!(
        line(font((1 | CROSS_STREAM, back)), "ABCDAB"),
        "1=0@0,20 2=1@510,0 3=2@1030,0 4=3@1560,0 1=4@2100,20 2=5@2610,0"
    );
}

/// 並べ替えが本当に起きる並びだけが「M6 が要る」になる。
#[test]
fn later_only_when_something_moves() {
    // A で始め、B で終わり、入れ替える（動き 1：Ax → xA）
    let m = |verb: u16| {
        machine(
            6,
            &[(1, 4), (2, 5)],
            &[&[0, 0, 0, 0, 1, 2], &[0, 0, 0, 0, 1, 2]],
            &[(0, 0, &[]), (0, 0x8000, &[]), (0, 0x2000 | verb, &[])],
        )
    };
    let run = |verb, text| {
        shape(
            letters(ALL).table(b"morx", only(0, rearrangement(&m(verb), ALL))).build(),
            &AatInput { text, ..AatInput::default() },
        )
        .0
    };
    assert!(run(1, "ABCD").later);
    assert!(!run(1, "CDCD").later);
    assert!(!run(0, "ABCD").later);
}

/// 乱数の AAT の表で、口の中の確かめ（まとまり・手間・確保）が通り、1 字あたりの手間が見積もりの式に収まる。2 度組んでも同じ。
#[test]
fn random_tables_keep_the_promises() {
    let mut rng = ChaCha::from_u64(20);
    for _ in 0..400 {
        let font = random(&mut rng);
        let text: String = (0..rng.range(0, 40)).map(|_| char::from(b'A' + rng.below(23) as u8)).collect();
        let input = AatInput { text: &text, point_size: Some(rng.range(1, 90) as f64), ..AatInput::default() };
        let (a, one) = shape(font.clone(), &input);
        let (b, two) = shape(font, &input);
        assert_eq!((a, &one), (b, &two));
        assert!(a.work <= work(text.chars().count() as u64, 0));
    }
}

/// 記号（結合文字）を持つ書体でも同じ：記号は対のカーニングで飛ばす。
#[test]
fn marks_are_skipped_by_pairs() {
    let pairs = kerx0(&[(1, 2, -50), (2, 3, -31)]);
    let font = letters_and_marks(ALL).table(b"kerx", kerx(2, &[(0, pairs)]));
    assert_eq!(line(font, "A\u{300}BC"), "1=0@0,0 20=1@485,0 2=2@1160,0 3=3@1649,0");
}
