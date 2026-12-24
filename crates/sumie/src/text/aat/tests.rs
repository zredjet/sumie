//! 組んだあとの始末（結び・消した字形）と、方式の全体の決まり。期待値は、小さな書体を HarfBuzz 15.2.0・harfrust 0.12.0 に組ませた
//! 出力から（両者が違う所は、その試験に書く）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::sync::Arc;

use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::aat::{
    Attach, CROSS_STREAM, Chain, DESCENDING, LAST, LOGICAL, Machine, RANDOM_GLYPHS, Track, contextual, feat, insertion,
    kern, kern0, kern1, kerx, kerx0, kerx1, kerx4, letters, letters_and_marks, letters_and_others, ligature, lookup,
    morx, random, rearrangement, trak,
};
use sumie_testkit::font_gen::ot::{Anchor, Classes, GdefSpec, LayoutSpec, Lookup, Sub};
use sumie_testkit::font_gen::{FontBuilder, stat};

use super::{DELETED, Links, NONE, PREVIOUS, classed, feature, finish, work};
use crate::budget::Budget;
use crate::cancel::Never;
use crate::cost;
use crate::error::Stage;
use crate::font::sfnt::{Table, Tag};
use crate::font::{FaceNo, GlyphId};
use crate::fuzzing::{AatInput, AatOutcome, Check, ShapedGlyph, aat_shape, aat_turns};
use crate::mem::MVec;
use crate::text::buffer::{Glyph, GlyphBuffer, GlyphPos};
use crate::text::ot::Layout;
use crate::text::ot::gdef::Combining;
use crate::text::ot::gpos::{self, MarkWidths};
use crate::text::ot::plan::{Ask, FontFeature, Plan};
use crate::text::steps::{STEPS_PER_CHAR, Steps, glyph_limit};
use crate::unicode::props;
use crate::{FontKey, FontLimits, FontSet, FontSource};

pub(super) const N: u16 = 0xffff;
pub(super) const ALL: u16 = RANDOM_GLYPHS;

pub(super) fn budget() -> Budget<'static> {
    Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never)
}

/// 書体 1 つで組む。照らしの口の中の確かめ（手間・確保・まとまりの順など）も通ること。
pub(super) fn shape(font: Vec<u8>, input: &AatInput<'_>) -> (AatOutcome, Vec<ShapedGlyph>) {
    let source = FontSource { key: FontKey([1; 32]), data: Arc::new(font) };
    let set = FontSet::new(&[source], &FontLimits::DEFAULT, &Never).unwrap();
    let mut out = Vec::new();
    let r = aat_shape(&set, 0, input, &Never, &mut |g| out.push(g));
    assert_eq!(r.check, Check::Ok, "{input:?}");
    (r, out)
}

/// 「字形=まとまり@x,y」の並び（x は並びの頭から。ずれが 0 でも書く）。
pub(super) fn line(font: FontBuilder, text: &str) -> String {
    let (r, glyphs) = shape(font.build(), &AatInput { text, ..AatInput::default() });
    assert!(r.shaped && !r.stopped, "{r:?}");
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
    joining_to(20)
}

fn joining_to(to: u16) -> Vec<u8> {
    let m = machine(
        6,
        &[(1, 4), (2, 5)],
        &[&[0, 0, 0, 0, 1, 0], &[0, 0, 0, 0, 1, 0], &[0, 0, 0, 0, 1, 2]],
        &[(0, 0, &[0]), (2, 0x8000, &[0]), (0, 0xa000, &[0])],
    );
    let components: Vec<u16> = (0..ALL).collect();
    only(2, ligature(&m, &[0, LAST], &components, &[0, 0, 0, to], ALL))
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

/// 右から左に組んだ、見た目の順（左から右）の字形。字は [`RTL`] から（字形は 1 から）。
fn turned(font: &FontBuilder, text: &str) -> String {
    let (r, glyphs) = shape(font.clone().build(), &AatInput { text, rtl: true, ..AatInput::default() });
    assert!(r.shaped && !r.stopped, "{r:?}");
    places(&glyphs)
}

/// 右から左の置き換えの向き：旗がなければ見た目の順（もとの字の順の終わり）から、`DESCENDING` か `LOGICAL` のどちらか 1 つならもとの字の順、
/// 両方なら終わりから。
#[test]
fn right_to_left_substitutions() {
    let row: &[u16] = &[0, 0, 0, 0, 1, 0];
    // 1 つ目の字形のあとに 2 つ目が来たら、2 つ目を 20 にする
    let after = |a, b, coverage| {
        let entries: &[(u16, u16, &[u16])] = &[(0, 0, &[N, N]), (2, 0, &[N, N]), (0, 0, &[N, 0])];
        let m = machine(
            6,
            &if a < b { [(a, 4), (b, 5)] } else { [(b, 5), (a, 4)] },
            &[row, row, &[0, 0, 0, 0, 1, 2]],
            entries,
        );
        let table = lookup(6, &[(b, 20)], 2, ALL);
        letters_and_others().table(b"morx", only(1 | coverage, contextual(&m, &[table], ALL)))
    };
    let both = |coverage| [after(1, 2, coverage), after(2, 1, coverage)].map(|f| turned(&f, "אבג").contains("20="));
    assert_eq!([both(0), both(LOGICAL | DESCENDING)], [[false, true]; 2]);
    assert_eq!([both(DESCENDING), both(LOGICAL)], [[true, false]; 2]);
    // 挿入の前と後ろも、進む向きで数える
    let entries: &[(u16, u16, &[u16])] = &[(0, 0, &[N, N]), (0, 0x40, &[0, N])];
    let put = insertion(&machine(6, &[(2, 4)], &[row, row], entries), &[20, 21], ALL);
    let font = |coverage| letters_and_others().table(b"morx", only(5 | coverage, put.clone()));
    assert_eq!(turned(&font(0), "אבג"), "3=2@0,0 2=1@530,0 20=1@1050,0 21=1@1750,0 1=0@2460,0");
    assert_eq!(turned(&font(DESCENDING), "אבג"), "3=2@0,0 21=1@530,0 20=1@1240,0 2=1@1940,0 1=0@2460,0");
}

/// 右から左の位置：対は見た目の順（左の字形が先）、状態機械は旗がなければ見た目の左から。
#[test]
fn right_to_left_positions() {
    let font = |tables: &[(u32, Vec<u8>)]| letters_and_others().table(b"kerx", kerx(2, tables));
    let pair = |a, b| turned(&font(&[(0, kerx0(&[(a, b, -100)]))]), "אבג");
    assert_eq!([pair(1, 2), pair(2, 1)], ["3=2@0,0 2=1@530,0 1=0@1050,0", "3=2@0,0 2=1@530,0 1=0@950,0"]);
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = machine(6, &[(1, 5), (2, 4)], &[row, row], &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0x8000, &[0])]);
    let back = 0x1000_0000;
    let stateful = |coverage| turned(&font(&[(1 | coverage, kerx1(&m, &[-10, -30, -1], ALL))]), "אבג");
    assert_eq!([stateful(0), stateful(back)], ["3=2@0,0 2=1@500,0 1=0@1010,0", "3=2@0,0 2=1@530,0 1=0@1010,0"]);
    assert_eq!(
        [stateful(CROSS_STREAM), stateful(CROSS_STREAM | back)],
        ["3=2@0,0 2=1@530,-30 1=0@1050,-40", "3=2@0,0 2=1@530,0 1=0@1050,-40"]
    );
    // 左の B に、右の A を結ぶ
    let hook = kerx4(&m, &Attach::Places(vec![[100, 50, 10, 5]]), ALL);
    let attached = |coverage| turned(&font(&[(4 | coverage, hook.clone())]), "אבג");
    assert_eq!([attached(0), attached(back)], ["3=2@0,0 2=1@530,0 1=0@620,45", "3=2@0,0 2=1@530,0 1=0@1050,0"]);
}

/// 右から左で消した字形：対のカーニングでは間に残り、そのまとまりは、見た目の左に残る字形へ移る（番号が小さいときだけ）。`trak` の量は、
/// もとの字の順の 1 つ目の字形には必ず足す。
#[test]
fn right_to_left_deletions_and_tracking() {
    let gone = |g: &[(u16, u32)]| letters_and_others().table(b"morx", only(4, lookup(6, g, 2, ALL)));
    let run = |g: &[u16]| turned(&gone(&g.iter().map(|&g| (g, 0xffff)).collect::<Vec<_>>()), "אבגד");
    assert_eq!([run(&[2]), run(&[2, 3])], ["4=3@0,0 3=1@540,0 1=0@1070,0", "4=1@0,0 1=0@540,0"]);
    assert_eq!([run(&[1]), run(&[1, 2, 3])], ["4=3@0,0 3=2@540,0 2=0@1070,0", "4=0@0,0"]);
    assert_eq!([run(&[4]), run(&[3, 4])], ["3=2@0,0 2=1@530,0 1=0@1050,0", "2=1@0,0 1=0@520,0"]);
    let pairs = kerx(2, &[(0, kerx0(&[(3, 1, -100), (4, 3, -7)]))]);
    assert_eq!(turned(&gone(&[(2, 0xffff)]).table(b"kerx", pairs), "אבגד"), "4=3@0,0 3=1@533,0 1=0@1063,0");
    let track = Track { sizes: vec![10 << 16, 20 << 16], tracks: vec![(0, vec![100, 100])] };
    let font = letters_and_others().table(b"trak", trak(Some(&track), None)).table(b"STAT", stat());
    assert_eq!(turned(&font, "אב"), "2=1@0,0 1=0@620,0");
    assert_eq!(turned(&font, "א\u{1f3fb}ב\u{1f3fb}"), "17=3@0,0 2=2@670,0 17=1@1290,0 1=0@1960,0");
}

/// 右から左で消した字形のまとまりは、同じまとまりの字形が次に残っていれば移さず、移すときは、前のまとまりの全部を小さくする。
#[test]
fn right_to_left_clusters_of_deleted_glyphs() {
    // `from` から `to` までの並びの頭を終わりへ動かして 1 つのまとまりにし、`gone` を消す
    let run = |from: u16, to: u16, gone: u16| {
        let start: &[u16] = &[0, 0, 0, 0, 1, 0];
        let turn = machine(
            6,
            &[(from, 4), (to, 5)],
            &[start, start, &[2, 2, 2, 2, 2, 3]],
            &[(0, 0, &[]), (2, 0x8000, &[]), (2, 0, &[]), (0, 0x2001, &[])],
        );
        let subtables = vec![(LOGICAL, 1, rearrangement(&turn, ALL)), (4, 1, lookup(6, &[(gone, 0xffff)], 2, ALL))];
        let morx = morx(&[Chain { default: 1, features: vec![], subtables }]);
        turned(&letters_and_others().table(b"morx", morx), "אבגד")
    };
    assert_eq!(run(2, 3, 2), "4=3@0,0 3=1@540,0 1=0@1070,0");
    assert_eq!(run(2, 3, 3), "4=3@0,0 2=1@540,0 1=0@1060,0");
    assert_eq!(run(3, 4, 2), "3=1@0,0 4=1@530,0 1=0@1070,0");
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

/// 見えない字の送りと横のずれは、結びを解く前になくなる（縦のずれは残る）：間の見えない字の幅も、`trak` の量も、結ばれた字形の戻る分に
/// 入らない。期待値は、字ごとのまとまりで組んだ hb-shape の出力（この書体には空白がないので、HarfBuzz は見えない字の字形を並びから除く。
/// 19 の位置はここだけのもの）。
#[test]
fn ignorable_glyphs_take_no_room_before_the_links() {
    // A を印にし、ZWJ（字形 19）と C を、印に結んで次の印にする
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = |ignorable: u16| {
        let glyphs: &[_] = if ignorable == 5 { &[(1, 4), (3, 5), (19, 5)] } else { &[(1, 4), (3, 5)] };
        machine(6, glyphs, &[row, row], &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0x8000, &[0])])
    };
    let run = |linked: u16, by: Option<i16>| {
        let hook = kerx4(&m(linked), &Attach::Places(vec![[100, 50, 10, 5]]), ALL);
        let mut font = letters_and_marks(ALL).table(b"kerx", kerx(2, &[(4, hook)]));
        if let Some(by) = by {
            let track = Track { sizes: vec![10 << 16, 20 << 16], tracks: vec![(0, vec![by, by])] };
            font = font.table(b"trak", trak(Some(&track), None)).table(b"STAT", stat());
        }
        line(font, "BA\u{200d}CB")
    };
    assert_eq!(run(0, None), "2=0@0,0 1=1@520,0 19=2@1030,0 3=3@610,45 2=4@1560,0");
    assert_eq!(run(0, Some(100)), "2=0@0,0 1=1@620,0 19=2@1230,0 3=3@710,45 2=4@1860,0");
    assert_eq!(run(5, None), "2=0@0,0 1=1@520,0 19=2@520,45 3=3@610,90 2=4@1560,0");
    assert_eq!(run(5, Some(100)), "2=0@0,0 1=1@620,0 19=2@620,45 3=3@710,90 2=4@1860,0");
}

/// 見えない字は、Default_Ignorable の字から、幅を残す 8 字を除いたもの（Default_Ignorable の全部を hb-shape に組ませて、幅が残るのはこの 8 字）。
#[test]
fn eight_ignorable_characters_keep_their_room() {
    let kept: Vec<u32> = ('\0'..=char::MAX)
        .filter(|&c| crate::unicode::props(c).ignorable() && !crate::text::buffer::invisible(c))
        .map(u32::from)
        .collect();
    assert_eq!(kept, [0x115f, 0x1160, 0x3164, 0xffa0, 0x1bca0, 0x1bca1, 0x1bca2, 0x1bca3]);
    assert!(!crate::text::buffer::invisible('A') && !crate::text::buffer::invisible('\u{301}'));
}

/// 前の字に続く字と見えない字の、カーニングと `trak`：U+3164・1BCA0 は、ふつうの字と同じに、幅を残し、カーニングで飛ばさず、量も足す。Mn の
/// 記号と見えない字は飛ばし、Me の記号は飛ばさない。期待値は、字ごとのまとまりで組んだ hb-shape の出力。
#[test]
fn followers_and_ignorables_in_kerning_and_tracking() {
    // どの字形の対も −20 にする `kerx` の形 0
    let every: Vec<_> = (1..ALL).flat_map(|a| (1..ALL).map(move |b| (a, b, -20))).collect();
    let track = Track { sizes: vec![10 << 16, 20 << 16], tracks: vec![(0, vec![100, 100])] };
    let font = letters_and_others()
        .table(b"kerx", kerx(2, &[(0, kerx0(&every))]))
        .table(b"trak", trak(Some(&track), None))
        .table(b"STAT", stat());
    let run = |text: &str| line(font.clone(), text);
    assert_eq!(run("A\u{3164}B\u{ad}C"), "1=0@0,0 13=1@590,0 2=2@1300,0 23=3@1910,0 3=4@1900,0");
    assert_eq!(
        run("A\u{1bca0}B\u{305}C\u{20dd}D"),
        "1=0@0,0 12=1@590,0 2=2@1290,0 9=3@1900,0 3=4@2480,0 10=5@3090,0 4=6@3670,0"
    );
    assert_eq!(
        run("A\u{200d}\u{a9}\u{200d}B\u{200d}\u{ad}\u{a9}"),
        "1=0@0,0 23=1@600,0 11=2@590,0 23=3@1190,0 2=4@1180,0 23=5@1790,0 23=6@1790,0 11=7@1780,0"
    );
    assert_eq!(
        run("\u{1f1e6}\u{1f1e7}\u{1f1e6}\u{200c}\u{1f1e7}\u{1f1e6}"),
        "15=0@0,0 16=1@730,0 15=2@1370,0 23=3@2110,0 16=4@2100,0 15=5@2840,0"
    );
    assert_eq!(
        run("\u{1f3fb}\u{1f600}\u{1f3fb}A\u{ff9e}B"),
        "17=0@0,0 18=1@750,0 17=2@1510,0 1=3@2160,0 14=4@2750,0 2=5@3370,0"
    );
}

/// 並びの頭で消えた字形のまとまりは、次の字形に移る。全部消えれば何も残らない。
#[test]
fn clusters_of_deleted_glyphs_are_kept() {
    let gone = |g: &[(u16, u32)]| letters(ALL).table(b"morx", only(4, lookup(6, g, 2, ALL)));
    assert_eq!(line(gone(&[(3, 0xffff)]), "ABCD"), "1=0@0,0 2=1@510,0 4=3@1030,0");
    assert_eq!(line(gone(&[(1, 0xffff)]), "ABCD"), "2=0@0,0 3=2@520,0 4=3@1050,0");
    assert_eq!(line(gone(&[(1, 0xffff), (2, 0xffff)]), "ABCD"), "3=0@0,0 4=3@530,0");
    assert_eq!(line(gone(&[(1, 0xffff), (2, 0xffff)]), "AB"), "");
    assert_eq!(line(gone(&[(2, 0xffff)]), "ABABA"), "1=0@0,0 1=2@510,0 1=4@1020,0");
}

/// 文の全体を 1 つのまとまりにしてから、その一部を消す書体（B で始め、D で終わる）。
fn one_cluster() -> FontBuilder {
    let row = |c: &[u16]| c.to_vec();
    let m = Machine {
        classes: 6,
        glyphs: vec![(2, 4), (4, 5)],
        form: 6,
        states: vec![row(&[0, 0, 0, 0, 1, 0]), row(&[0, 0, 0, 0, 1, 0]), row(&[2, 2, 2, 2, 2, 3])],
        entries: vec![(0, 0, vec![0]), (2, 0x8000, vec![0]), (2, 0, vec![0]), (0, 0xa000, vec![0])],
    };
    let whole = ligature(&m, &[0, LAST], &[0; 32], &[1, 1], ALL);
    let subtables = vec![(2, 1, whole), (4, 1, lookup(6, &[(1, 0xffff)], 2, ALL))];
    letters(ALL).table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }]))
}

/// 頭で消した字形が多く、まとまりが長くても、片付けの手間は字形の数に比例する。
#[test]
fn deleting_the_head_of_a_long_cluster_is_linear() {
    assert_eq!(line(one_cluster(), "BAACCD"), "3=0@0,0 3=0@530,0");
    for n in [200usize, 2000, 20000] {
        let b = budget();
        let mut buffer = GlyphBuffer::new(&b, usize::MAX);
        let mut pos: MVec<'_, GlyphPos> = MVec::new(&b);
        for k in 0..n {
            let id = if k < n / 2 { DELETED } else { GlyphId(1) };
            buffer.push(Glyph { cluster: 0, ..Glyph::new(id, k as u32) }).unwrap();
            pos.push(GlyphPos::default()).unwrap();
        }
        let before = b.work();
        finish(&mut buffer, &mut pos).unwrap();
        assert_eq!((buffer.glyphs().len(), pos.len()), (n - n / 2, n - n / 2));
        let each = (b.work() - before) as f64 / n as f64;
        assert!((6.0..6.5).contains(&each), "{n}：{each}");
    }
}

/// 片付けでまとまりを移す字形も、1 つずつ手間に数える：裏返した並びで、残る字形と消した字形が 1 つおきなら、残る字形の全部が移る。
#[test]
fn moving_clusters_is_paid() {
    let work = |back: bool| {
        let b = budget();
        let mut buffer = GlyphBuffer::new(&b, usize::MAX);
        let mut pos: MVec<'_, GlyphPos> = MVec::new(&b);
        for k in 0..2000u32 {
            let id = if k % 2 == 1 { DELETED } else { GlyphId(1) };
            buffer.push(Glyph::new(id, if back { 1999 - k } else { k })).unwrap();
            pos.push(GlyphPos::default()).unwrap();
        }
        let before = b.work();
        finish(&mut buffer, &mut pos).unwrap();
        let clusters = buffer.glyphs().iter().map(|g| g.cluster);
        assert!(clusters.eq((0..1000).map(|k| if back { 1998 - 2 * k } else { 2 * k })));
        b.work() - before
    };
    assert_eq!(work(true) - work(false), 1000 * cost::OP_STEP);
}

/// GPOS を当てるときの使い方：位置を決める前に、空の `pos` で消した字形を取り除く。全部が消えても、残っても、まとまりは同じに移る。
#[test]
fn glyphs_can_be_removed_before_positions() {
    let b = budget();
    let run = |ids: &[u16]| {
        let mut buffer = GlyphBuffer::new(&b, usize::MAX);
        for (k, &id) in ids.iter().enumerate() {
            buffer.push(Glyph::new(GlyphId(id), k as u32)).unwrap();
        }
        finish(&mut buffer, &mut MVec::new(&b)).unwrap();
        buffer.glyphs().iter().map(|g| (g.id.0, g.cluster)).collect::<Vec<_>>()
    };
    assert_eq!(run(&[N, 1, N, 2]), [(1, 0), (2, 3)]);
    assert_eq!(run(&[1, 2]), [(1, 0), (2, 1)]);
    assert_eq!((run(&[N, N]), run(&[])), (vec![], vec![]));
}

/// GDEF に字形のクラスがあれば、対のカーニングが飛ばす記号は、置き換えたあとの字形のクラスで決まる。合字の部品として消えた字形だけは、
/// 消える前の字形のクラスのまま（合字とその次の字形が隣り合うようになる）。
#[test]
fn marks_are_classified_after_the_substitutions() {
    let pairs = [(1, 3, -100), (1, 4, -50), (2, 3, -60), (20, 3, -200), (21, 3, -70)];
    let to = |g: u16, v: u32| (4, 1, lookup(6, &[(g, v)], 2, ALL));
    let run = |morx_table: Vec<u8>, marks: &[u16]| {
        let classes: Vec<u8> = (0..ALL).map(|g| if marks.contains(&g) { 3 } else { 1 }).collect();
        let font = letters(ALL).table(b"morx", morx_table).table(b"kerx", kerx(2, &[(0, kerx0(&pairs))]));
        places(&shape(font.build(), &AatInput { text: "ABC", classes: &classes, ..AatInput::default() }).1)
    };
    let chain = |subtables| morx(&[Chain { default: 1, features: vec![], subtables }]);
    let turned = || chain(vec![to(2, 21)]);
    assert_eq!(run(turned(), &[2]), "1=0@0,0 21=1@510,0 3=2@1150,0");
    // B（510 の次）は、記号の字形 21 になって飛ばされ、A と C の対が当たる（字形 21 の送り 710 は、試験の書体のまま）
    assert_eq!(run(turned(), &[21]), "1=0@0,0 21=1@460,0 3=2@1120,0");
    // 置き換えで消した字形は、もとが記号でも、間に残る
    assert_eq!(run(chain(vec![to(2, 0xffff)]), &[2]), "1=0@0,0 3=2@510,0");
    assert_eq!(run(chain(vec![to(2, 21), to(21, 0xffff)]), &[2, 21]), "1=0@0,0 3=2@510,0");
    // 合字の部品が記号だったら、合字と次の字形の対が当たる
    assert_eq!(run(joining(), &[2]), "20=0@0,0 3=2@500,0");
    assert_eq!(run(joining(), &[21]), "20=0@0,0 3=2@700,0");
}

/// 挿した字形と、前に挿したそばの字形の GDEF のクラス：そばの字形は、置き換わるまで、挿した終わりの字形のクラスになる。0xFFFF を挿すと、
/// 挿した所のもとの字形のクラスのまま。
#[test]
fn classes_beside_insertions() {
    let row: &[u16] = &[0, 0, 0, 0, 1];
    // 字形 `on` の前に挿す
    let put = |on: u16, with: &[u16]| {
        let entries: &[(u16, u16, &[u16])] = &[(0, 0, &[N, N]), (0, 0x800 | (with.len() as u16) << 5, &[0, N])];
        (5, 1, insertion(&machine(5, &[(on, 4)], &[row, row], entries), with, ALL))
    };
    let to = |g: u16, v: u32| (4, 1, lookup(6, &[(g, v)], 2, ALL));
    // A と C を、間の字形を残して合字 20 にする
    let start: &[u16] = &[0, 0, 0, 0, 1, 0];
    let over = machine(
        6,
        &[(1, 4), (3, 5)],
        &[start, start, &[0, 3, 3, 0, 1, 2]],
        &[(0, 0, &[0]), (2, 0x8000, &[0]), (0, 0xa000, &[0]), (2, 0, &[0])],
    );
    let join = || (2, 1, ligature(&over, &[0, LAST], &(0..ALL).collect::<Vec<_>>(), &[0, 0, 0, 0, 20], ALL));
    let mut classes = vec![0u8; ALL.into()];
    [1, 2, 3, 4, 20].iter().for_each(|&g: &usize| classes[g] = 1);
    classes[9] = 3;
    let gdef = [(1, 1), (2, 1), (3, 1), (4, 1), (9, 3), (20, 1)];
    let gdef = GdefSpec { classes: Some(Classes::of(&gdef)), ..GdefSpec::default() }.build();
    let pairs: Vec<_> =
        [(1, 2), (1, 3), (1, 4), (3, 2), (4, 2), (20, 2)].iter().zip(1..).map(|(&(a, b), k)| (a, b, -k * 10)).collect();
    let run = |subtables, text: &str| {
        let pairs = [&pairs[..], &[(1, 20, -70)]].concat();
        let font = letters_and_others()
            .table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }]))
            .table(b"kerx", kerx(2, &[(0, kerx0(&pairs))]))
            .table(b"GDEF", gdef.clone());
        places(&shape(font.build(), &AatInput { text, classes: &classes, ..AatInput::default() }).1)
    };
    assert_eq!(run(vec![put(3, &[9])], "ACB"), "1=0@0,0 9=1@505,0 3=1@1095,0 2=2@1620,0");
    assert_eq!(run(vec![put(3, &[9]), to(3, 4)], "ACB"), "1=0@0,0 9=1@495,0 4=1@1070,0 2=2@1560,0");
    assert_eq!(run(vec![put(3, &[9]), join()], "ACB"), "20=0@0,0 9=0@670,0 2=2@1230,0");
    assert_eq!(run(vec![put(9, &[N])], "A\u{305}B"), "1=0@0,0 2=2@500,0");
    assert_eq!(run(vec![put(9, &[4, N])], "A\u{305}B"), "1=0@0,0 4=1@480,0 2=2@1020,0");
    assert_eq!(run(vec![put(3, &[N])], "ACB"), "1=0@0,0 2=2@490,0");
    // 前に挿されてクラスの替わった字形の前に 0xFFFF を挿すと、替わったクラスを継ぐ
    assert_eq!(run(vec![put(3, &[9]), put(3, &[N])], "ACB"), "1=0@0,0 9=1@505,0 2=2@1090,0");
    // 消した C のそばに挿した 20（いっしょに消える）も、前に記号 9 を挿せば、位置を決める間は記号
    let row: &[u16] = &[0, 0, 1, 0, 0];
    let lost = || {
        let m = machine(5, &[], &[row, row], &[(0, 0, &[N, N]), (0, 0x820, &[0, N])]);
        vec![to(3, 0xffff), (5, 1, insertion(&m, &[20], ALL))]
    };
    assert_eq!(run(lost(), "ACB"), "1=0@0,0 2=2@475,0");
    assert_eq!(run([lost(), vec![put(20, &[9])]].concat(), "ACB"), "1=0@0,0 2=2@510,0");
}

/// 右から左で GPOS のある書体は、消した字形を、裏返す前に取り除く（使い方の 3）：まとまりの移り先が違う。
#[test]
fn deleted_glyphs_leave_before_the_run_is_turned() {
    let run = |gpos: bool| {
        let to = lookup(6, &[(3, 0xffff)], 2, ALL);
        let mut font = letters_and_others().table(b"morx", only(4, to));
        if gpos {
            font = font.table(b"GPOS", LayoutSpec::simple(&[], vec![]).build(true));
        }
        let input = AatInput { text: "\u{5d0}\u{5d2}\u{5d1}", rtl: true, ..AatInput::default() };
        places(&shape(font.build(), &input).1)
    };
    assert_eq!([run(false), run(true)], ["2=1@0,0 1=0@520,0", "2=2@0,0 1=0@520,0"]);
}

/// 裏返す単位：前の字に続く字は、タグの字も、前の字から離れない。
#[test]
fn turned_runs_keep_following_characters() {
    let font = || letters_and_others().table(b"morx", only(4, lookup(6, &[(5, 5)], 2, ALL))).build();
    let run = |text: &str| {
        let glyphs = shape(font(), &AatInput { text, turned: true, ..AatInput::default() }).1;
        glyphs.iter().map(|g| (g.glyph, g.cluster)).collect::<Vec<_>>()
    };
    assert_eq!(run("A\u{e0061}B"), [(2, 2), (1, 0), (23, 0)]);
    assert_eq!(run("A\u{305}\u{200d}B\u{200c}"), [(23, 4), (2, 3), (1, 0), (9, 0), (23, 0)]);
    assert_eq!(run("\u{1f1e6}\u{1f1e7}\u{1f1e6}A"), [(1, 3), (15, 2), (15, 0), (16, 0)]);
}

/// 本来が右から左の文字の種類の、左から右に組む区切りを裏返すか（使い方の 0 の例外）。同じ決めを、`check-aat` が hb-shape と照らす。
#[test]
fn numbers_and_flags_alone_are_not_turned() {
    for text in ["12", "\u{661}\u{662}", "1.5%", "\u{1f1ee}\u{1f1f1}", "\u{1f600}\u{1f1ee}\u{1f1f1}!", "\u{1f1ee}"] {
        assert!(!aat_turns(text), "{text}");
    }
    for text in ["", "!", "\u{bd}", "\u{2163}", "\u{1f600}", "\u{5d0}1", "1a", "\u{1f1ee}\u{1f1f1}\u{5d0}", "1\u{ff9e}"]
    {
        assert!(aat_turns(text), "{text}");
    }
}

/// 合字の値で消した字形も、どのクラスでもない（字形 0 のクラスにならない）：間に残るので、D と C の対は当たらない。
#[test]
fn a_ligature_can_delete_itself() {
    let pairs = kerx0(&[(4, 3, -100), (4, N, -10), (N, 3, -20)]);
    let run = |to: u16, marks: &[u16]| {
        let classes: Vec<u8> = (0..ALL).map(|g| if marks.contains(&g) { 3 } else { 1 }).collect();
        let font = letters(ALL).table(b"morx", joining_to(to)).table(b"kerx", kerx(2, &[(0, pairs.clone())]));
        places(&shape(font.build(), &AatInput { text: "DABC", classes: &classes, ..AatInput::default() }).1)
    };
    for marks in [&[][..], &[0], &[2], &[0, 2], &[0, 1, 2]] {
        assert_eq!(run(0xffff, marks), "4=0@0,0 3=3@525,0", "{marks:?}");
    }
    assert_eq!([run(20, &[0]), run(20, &[0, 2])], ["4=0@0,0 20=1@540,0 3=3@1230,0", "4=0@0,0 20=1@540,0 3=3@1240,0"]);
}

/// 副表のない鎖だけを並べた大きな表でも、鎖の数だけ歩数を引き、使い切ったら止まる。
#[test]
fn empty_chains_take_steps() {
    let run = |n: usize| {
        let chains = (0..n).map(|_| Chain { default: 1, features: vec![], subtables: vec![] }).collect::<Vec<_>>();
        shape(letters(ALL).table(b"morx", morx(&chains)).build(), &AatInput { text: "A", ..AatInput::default() }).0
    };
    assert_eq!((run(3).steps, run(300).steps), (3, 300));
    let r = run(20_000);
    assert!(r.stopped && r.steps == 1024 + (1 << 14), "{r:?}");
}

/// 1 つの字形が次々に新しい番号になっても、手間は見積もりの式の内（[`shape`] の中で確かめる）。置き換わった字形の並びは、字の数でなく
/// 番号の数まで伸びるので、短い並びほど重い。
#[test]
fn many_replaced_glyphs_stay_in_the_estimate() {
    // 留まり続ける文脈の機械が、g を g + 1 にする
    for n in [800u16, 10_000, 30_000] {
        let m = Machine {
            classes: 5,
            glyphs: (1..=n).map(|g| (g, 4)).collect(),
            form: 8,
            states: vec![vec![0, 0, 0, 0, 1]; 2],
            entries: vec![(0, 0, vec![N, N]), (1, 0x4000, vec![N, 0])],
        };
        let next = lookup(8, &(1..=n).map(|g| (g, u32::from(g % n) + 1)).collect::<Vec<_>>(), 2, ALL);
        let font = letters(ALL).table(b"morx", only(1, contextual(&m, &[next], ALL))).build();
        let r = shape(font, &AatInput { text: "ABCD", ..AatInput::default() }).0;
        assert!(r.stopped, "{n}");
    }
    // 副表ごとに、並びの全部の字形を新しい番号にする。48 字からは、番号の全部（65,536 個）に届く
    for n in [4u16, 48, 200] {
        let share = STEPS_PER_CHAR as u32 * u32::from(n) + (1 << 14);
        let g = u32::from(n);
        let count = (share / (g + 1)).min(65535 / g - 1);
        let turn = |k: u32| {
            let from = if k == 0 { 1 } else { k * g };
            let map: Vec<_> = (0..g).map(|i| ((from + i) as u16, (k + 1) * g + i)).collect();
            (4, 1, lookup(8, &map, 2, 0))
        };
        let subtables = (0..count).map(turn).collect();
        let font = letters(n + 1).table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }])).build();
        let text: String = ('A'..).take(n.into()).collect();
        let r = shape(font, &AatInput { text: &text, ..AatInput::default() }).0;
        assert!(r.work > r.steps * cost::SHAPE_STEP);
        // 式は、番号の全部に届いたときの手間に近い（低く見積もれば落ちる）
        let room = work(g.into(), g.into(), 0) - r.work;
        assert!(n != 48 || room * 30 < r.work, "{room}・{}", r.work);
    }
}

/// 挿した字形の分の手間（送りを読む・始末する）は、字の数の式には入らない：字形の数で見積もる。
#[test]
fn inserted_glyphs_stay_in_the_estimate() {
    // 1 字ごとに挿した 31 字形を消し、`kerx` の形 1 は、同じ字形に留まって歩数を使い切る
    let row: &[u16] = &[0, 0, 0, 0, 1];
    let put = machine(5, &[(3, 4)], &[row, row], &[(0, 0, &[N, N]), (0, 31 << 5, &[0, N])]);
    let stay = machine(5, &[(3, 4), (20, 4)], &[&[1; 5], &[1; 5]], &[(0, 0, &[N]), (0, 0xc000, &[0])]);
    let gone = lookup(6, &[(20, 0xffff)], 2, ALL);
    let subtables = vec![(5, 1, insertion(&put, &[20; 31], ALL)), (4, 1, gone)];
    let kerned = [(CROSS_STREAM, kerx0(&[(23, 23, 1)])), (1, kerx1(&stay, &[1, -1], ALL))];
    let font = letters(ALL)
        .table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }]))
        .table(b"kerx", kerx(2, &kerned));
    let n = 400;
    let (r, glyphs) = shape(font.build(), &AatInput { text: &"C".repeat(n), ..AatInput::default() });
    assert!(r.stopped && !r.capped && glyphs.len() == n, "{r:?}");
    let within = |glyphs| work(n as u64, glyphs, 0);
    assert!((within(n as u64)..=within(n as u64 * 32)).contains(&r.work), "{r:?}・{}", within(n as u64));
}

/// `feat` の行を上限まで読み、歩数を使い切っても、手間は見積もりの式の内。
#[test]
fn a_long_feat_stays_in_the_estimate() {
    let stay = Machine {
        classes: 5,
        glyphs: vec![(1, 4)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1]; 2],
        entries: vec![(0, 0, vec![N, N]), (0, 0x4000, vec![N, 0])],
    };
    let table = only(1, contextual(&stay, &[lookup(6, &[(1, 1)], 2, ALL)], ALL));
    let rows: Vec<_> = (0..1024).map(|k| (k, 0, vec![0])).collect();
    let font = letters(ALL).table(b"morx", table).table(b"feat", feat(&rows)).build();
    let r = shape(font, &AatInput { text: "A", features: &[(*b"liga", 0)], ..AatInput::default() }).0;
    let room = work(1, 1, 1) - r.work;
    assert!(r.stopped && room < 1024 * cost::OP_STEP, "{room}・{}", r.work);
}

/// feature を多く求め、歩数を使い切っても、手間は見積もりの式の内（写す分と、並べ替える分のどちらが欠けても超える）。
#[test]
fn many_features_stay_in_the_estimate() {
    let stay = Machine {
        classes: 5,
        glyphs: vec![(1, 4)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1]; 2],
        entries: vec![(0, 0, vec![N, N]), (0, 0x4000, vec![N, 0])],
    };
    let table = only(1, contextual(&stay, &[lookup(6, &[(1, 1)], 2, ALL)], ALL));
    let font = letters(ALL).table(b"morx", table).table(b"feat", feat(&[(1, 0, vec![0])])).build();
    for n in [1u64, 128, 10_000] {
        let features = vec![(*b"liga", 1); n as usize];
        let r = shape(font.clone(), &AatInput { text: "A", features: &features, ..AatInput::default() }).0;
        let room = work(1, 1, n) - r.work;
        // どちらの分も、それだけ低く見積もれば超える
        assert!(r.stopped && (n < 10_000 || room < cost::stable_sort(n, 8).min(n * cost::AAT_FEATURE)), "{n}：{room}");
    }
}

/// 歩数の数え方のうち、種の固定値に出ないもの：同じ番号への置き換えは、置き換わった字形に数えない・非文脈の副表の途中で
/// 使い切っても止まる。
#[test]
fn steps_of_quiet_paths() {
    let run = |subtables: Vec<(u32, u32, Vec<u8>)>, text: &str| {
        let font = letters(ALL).table(b"morx", morx(&[Chain { default: 1, features: vec![], subtables }])).build();
        shape(font, &AatInput { text, ..AatInput::default() }).0
    };
    let turn = |v: fn(u16) -> u32| (4, 1, lookup(0, &(1..ALL).map(|g| (g, v(g))).collect::<Vec<_>>(), 2, ALL));
    // どこからも始められない機械は、並びの字形と、前に置き換わった字形の全部を見て飛ばす
    let idle = || {
        let m = machine(4, &[], &[&[0; 4], &[0; 4]], &[(0, 0, &[N, N])]);
        (1, 1, contextual(&m, &[], ALL))
    };
    let of = |v: fn(u16) -> u32| run(vec![turn(v), idle()], "ABCDEF").steps;
    assert_eq!(of(|g| g.into()) + 6, of(|g| u32::from(g) + 1), "同じ番号への置き換え");
    let many = run((0..20_000).map(|_| turn(|g| g.into())).collect(), "ABCDEF");
    assert!(many.stopped && many.steps <= STEPS_PER_CHAR * 6 + (1 << 14), "{many:?}");
}

/// 歩数の数え方そのもの（種の固定値を書き直すときに、引き忘れがいっしょに通らないように、数で書く）。探す分は、並びの長さの 2 進の桁数 ÷ 3。
#[test]
fn steps_are_counted_one_by_one() {
    let steps = |tag: &[u8; 4], table: Vec<u8>, text: &str| {
        shape(letters(ALL).table(tag, table).build(), &AatInput { text, ..AatInput::default() }).0.steps
    };
    // 使わない副表も 1 つ 1 歩（どちらも、縦だけの旗）
    let apart = |n: usize| {
        let wide = kerx(2, &vec![(0x8000_0000, kerx0(&[(1, 2, 1)])); n]);
        let narrow = kern(&vec![(0x8000, kern0(&[(1, 2, 1)])); n]);
        [steps(b"kerx", wide, "AB"), steps(b"kern", narrow, "AB")]
    };
    assert_eq!([1, 3].map(apart), [[1; 2], [3; 2]]);
    // 対：副表・見る字形 3 つ・対 2 つの、値を探す分
    let pairs = |n: u16| {
        let all: Vec<_> = (1..=n).map(|g| (g, g, 1)).collect();
        [steps(b"kerx", kerx(2, &[(0, kerx0(&all))]), "ABC"), steps(b"kern", kern(&[(0, kern0(&all))]), "ABC")]
    };
    assert_eq!([1, 4].map(pairs), [[4; 2], [6; 2]]);
    let row: &[u16] = &[0, 0, 0, 0, 1];
    // 状態機械：副表・動き出す字形を見る 1 つ・遷移 3 つ（A・B・文の終わり）・値
    let each = |rows: u16| {
        machine(
            5,
            &(0..rows).map(|k| (1 + 2 * k, 4)).collect::<Vec<_>>(),
            &[row, row],
            &[(0, 0, &[N]), (0, 0x8000, &[0])],
        )
    };
    let wide = |rows, values: &[i16]| steps(b"kerx", kerx(2, &[(1, kerx1(&each(rows), values, ALL))]), "AB");
    assert_eq!([wide(1, &[-1]), wide(1, &[5, -1]), wide(1, &[5, 6, 7, -1])], [5, 6, 8]);
    assert_eq!(wide(4, &[-1]), 5 + 4, "クラスを探す分");
    // `kern` の値は、積んだ字形の数だけか、1 の位の立った値まで
    let both = machine(
        5,
        &[(1, 4), (2, 4)],
        &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 2]],
        &[(0, 0, &[N]), (1, 0x8000, &[N]), (0, 0x8000, &[0])],
    );
    let narrow = |values: &[i16]| steps(b"kern", kern(&[(1, kern1(&both, values))]), "AB");
    assert_eq!([narrow(&[3, 2]), narrow(&[2, 2])], [6, 7]);
    // 文脈の置き換え：鎖・副表・動き出す字形を見る 1 つ・遷移 3 つと、置き換えの 1 歩・値の表を探す分。同じ番号への置き換えなので、覚える
    // 分はない
    let swap = |rows: u16| {
        let map: Vec<_> = (0..rows).map(|k| (1 + 2 * k, u32::from(1 + 2 * k))).collect();
        let m = machine(5, &[(1, 4)], &[row, row], &[(0, 0, &[N, N]), (0, 0, &[N, 0])]);
        steps(b"morx", only(1, contextual(&m, &[lookup(6, &map, 2, ALL)], ALL)), "AB")
    };
    assert_eq!([1, 4].map(swap), [7, 8]);
}

/// 歩数を使い切り、結び・消去・`trak` を重ねても、歩数の外の手間は 1 字あたりの分（[`cost::AAT_GLYPH`]）に収まる。
#[test]
fn work_outside_the_steps_stays_in_its_share() {
    let stay = Machine {
        classes: 5,
        glyphs: (1..23).map(|g| (g, 4)).collect(),
        form: 0,
        states: vec![vec![1; 5]; 2],
        entries: vec![(0, 0, vec![N]), (0, 0xc000, vec![0])],
    };
    let hook = Machine {
        states: vec![vec![0, 0, 1, 0, 1]; 2],
        entries: vec![(0, 0, vec![N]), (0, 0x8000, vec![0])],
        ..stay.clone()
    };
    let stuck = || (1, kerx1(&stay, &[1, 2, 3, -1], ALL));
    let linked = (4, kerx4(&hook, &Attach::Places(vec![[1, 2, 3, 4]]), ALL));
    let crossed = (CROSS_STREAM, kerx0(&[(23, 23, 1)]));
    let track = Track { sizes: vec![10 << 16, 20 << 16], tracks: vec![(0, vec![100, 100])] };
    let mut most = 0;
    for first in [linked, crossed] {
        let gone = only(4, lookup(6, &[(1, 0xffff)], 2, ALL));
        let font = letters(ALL).table(b"morx", gone).table(b"kerx", kerx(2, &[first, stuck()]));
        let font = font.table(b"trak", trak(Some(&track), None)).table(b"STAT", stat()).build();
        for (n, pattern) in [(1, "B"), (300, "BA"), (300, "B"), (300, "BBBA"), (400, "AB"), (400, "A")] {
            let text: String = pattern.chars().cycle().take(n).collect();
            let r = shape(font.clone(), &AatInput { text: &text, ..AatInput::default() }).0;
            let n = n as u64;
            let free = r.work - r.steps * cost::SHAPE_STEP;
            let share = work(n, n, 0) - work(n - 1, n - 1, 0) - STEPS_PER_CHAR * cost::SHAPE_STEP;
            assert_eq!(share, cost::AAT_GLYPH);
            assert!(r.stopped && free <= n * share + cost::ALLOC_STEP * 64, "{n} {pattern}：{free}");
            most = most.max(free / n * u64::from(n > 100));
        }
    }
    // 分は、測った最大の 3 倍より大きくない
    assert!((cost::AAT_GLYPH / 3..=cost::AAT_GLYPH).contains(&most), "{most}");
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
    // 3 → 2 → 1 → 0：相手の始めまで戻り、相手の横のずれを足す（縦は、結んだときに足してある）
    let chain = [(1, 1), (2 + 1 - 100, 20), (3 + 2 + 1 - 300, 300), (4 + 3 + 2 + 1 - 600, 4000)];
    assert_eq!(resolved(&[NONE, 0, 1, 2], &pos), chain);
    // 0 → 3（後ろの字形）
    assert_eq!(resolved(&[3, NONE, NONE, NONE], &pos)[0], (1 + 4 + 600, 1));
    // 前の字形から、行から離れる動きだけを引き継ぐ
    assert_eq!(resolved(&[PREVIOUS; 4], &pos), [(1, 1), (2, 21), (3, 321), (4, 4321)]);
    // 輪は、初めに着いた字形を、まだ動いていないものとみなして始める
    assert_eq!(resolved(&[1, 0, NONE, NONE], &pos)[..2], [(1 - 97 + 100, 1), (2 + 1 - 100, 20)]);
    assert_eq!(resolved(&[0, NONE, NONE, 9], &pos), [(1 + 1, 1), (2, 20), (3, 300), (4, 4000)]);
}

/// 結びの元の番号：連なりは初めの字形まで。行から離れる動きの引き継ぎは、横に結ばれていない。結びがなければ空。
#[test]
fn roots_of_the_links() {
    let roots = |to: &[u32]| {
        let b = budget();
        let mut links = Links::new(&b);
        for (k, &l) in to.iter().enumerate().filter(|l| *l.1 != NONE) {
            links.set(to.len(), k, l).unwrap();
        }
        links.settle(&mut vec![at(100, 0, 0); to.len()]).unwrap().as_slice().to_vec()
    };
    assert_eq!(roots(&[NONE, 0, 1, 2]), [0; 4]);
    assert_eq!(roots(&[3, NONE, 1, NONE]), [3, 1, 1, 3]);
    assert_eq!(roots(&[NONE, 0, PREVIOUS, 2]), [0, 0, 2, 2]);
    assert_eq!(roots(&[1, 0, 0, 9]), [0, 0, 0, 3]);
    assert_eq!(roots(&[NONE; 4]), []);
}

/// 後ろへ連なる結びは、64 個までたどる：65 個目を持つ字形は、結びのないものとして残り、その次から新しく始まる。期待値は hb-shape の出力。
/// 前へ連なる結びは、いくつでもつながる。
#[test]
fn links_are_followed_sixty_four_deep() {
    let row: &[u16] = &[0, 0, 0, 0, 1];
    let m = machine(5, &[(1, 4)], &[row, row], &[(0, 0, &[N]), (0, 0x8000, &[0])]);
    let hook = kerx4(&m, &Attach::Places(vec![[100, 50, 10, 5]]), ALL);
    let run = |back: u32, n: usize| {
        let font = letters(ALL).table(b"kerx", kerx(2, &[(4 | back, hook.clone())]));
        let text = "A".repeat(n);
        let glyphs = shape(font.build(), &AatInput { text: &text, ..AatInput::default() }).1;
        glyphs.iter().map(|g| g.offset[0]).collect::<Vec<_>>()
    };
    assert_eq!(run(0, 200)[199], -420 * 199);
    // どの字形も次の字形に結ばれる（1 つにつき 600）
    assert_eq!(run(0x1000_0000, 65)[..2], [600 * 64, 600 * 63]);
    let long = run(0x1000_0000, 67);
    assert_eq!((long[0], &long[62..]), (90 + 600 * 64, &[90 + 600 * 2, 90 + 600, 90, 600, 0][..]));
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
    let roots = links.settle(&mut pos).unwrap();
    assert_eq!((pos[0].x_offset, pos[0].y_offset), (64, 1));
    assert!(roots.as_slice().iter().enumerate().all(|(k, &r)| r as usize == (k / 65 * 65 + 64).min(n - 1)));
    let each = (b.work() - before) as f64 / n as f64;
    // どの段の払いが抜けても、1 字形の分（`OP_STEP`）だけ減る
    assert!((35.5..36.0).contains(&each), "{each}");
}

/// 位置が 32 ビットを超えれば、端の値。
#[test]
fn offsets_stop_at_the_ends() {
    let big = i32::MAX;
    assert_eq!(resolved(&[NONE, 0], &[at(big, big, 0), at(0, big, 0)])[1].0, big);
    assert_eq!(resolved(&[NONE, NONE, 0], &[at(big, 0, 0), at(big, 0, 0), at(0, 0, 0)])[2].0, i32::MIN);
}

/// 行から離れる動きの初めの副表で、前の結びは外れる。あとの結びは、その字形だけ引き継ぎを切る。
#[test]
fn cross_stream_and_attachments() {
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = machine(6, &[(1, 4), (2, 5)], &[row, row], &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0, &[0])]);
    let hook = || (4, kerx4(&m, &Attach::Places(vec![[100, 200, 7, 9]]), ALL));
    let cross = || (CROSS_STREAM, kerx0(&[(3, 4, 7)]));
    let run = |tables: &[(u32, Vec<u8>)]| line(letters(ALL).table(b"kerx", kerx(2, tables)), "ABCDA");
    assert_eq!(run(&[hook(), cross()]), "1=0@0,0 2=1@603,191 3=2@1030,191 4=3@1560,198 1=4@2100,198");
    assert_eq!(run(&[cross(), hook()]), "1=0@0,0 2=1@93,191 3=2@1030,191 4=3@1560,198 1=4@2100,198");
}

/// 行から離れる対の副表が 2 つあれば、あとの値に置き換わる（足さない）。
#[test]
fn a_later_cross_stream_value_replaces() {
    let cross = |p: &[_]| (CROSS_STREAM, kerx0(p));
    let font = letters(ALL).table(b"kerx", kerx(2, &[cross(&[(1, 2, 30)]), cross(&[(1, 2, 70), (2, 3, 5)])]));
    assert_eq!(line(font, "ABC"), "1=0@0,0 2=1@510,70 3=2@1030,75");
}

/// 字形をつなぎ直すのは、行から離れる動きの初めの副表だけ：行に戻した字形は、次の副表でも前の字形から離れたまま。
#[test]
fn only_the_first_cross_stream_links_the_line() {
    let row: &[u16] = &[0, 0, 0, 0, 1, 2];
    let m = machine(6, &[(1, 4), (2, 5)], &[row, row], &[(0, 0, &[N]), (0, 0x8000, &[N]), (0, 0x8000, &[0])]);
    // −32768 は行に戻す印
    let back = || (1 | CROSS_STREAM, kerx1(&m, &[i16::MIN, 20, -1], ALL));
    let pairs = || (CROSS_STREAM, kerx0(&[(3, 4, 7)]));
    let run = |tables: &[(u32, Vec<u8>)]| line(letters(ALL).table(b"kerx", kerx(2, tables)), "CABCDA");
    let want = "3=0@0,0 1=1@530,20 2=2@1040,0 3=3@1560,0 4=4@2090,7 1=5@2630,7";
    assert_eq!([run(&[back(), pairs()]), run(&[pairs(), back()])], [want, want]);
    // 副表が多くても、歩数の外の手間は、字形の数の分だけ
    let many = kerx(2, &vec![(5 | CROSS_STREAM, vec![]); 3000]);
    let r =
        shape(letters(ALL).table(b"kerx", many).build(), &AatInput { text: &"A".repeat(400), ..AatInput::default() }).0;
    assert!(r.work - r.steps * cost::SHAPE_STEP < 400 * cost::AAT_GLYPH, "{r:?}");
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
    }
}

/// 記号（結合文字）を持つ書体でも同じ：記号は対のカーニングで飛ばす。
#[test]
fn marks_are_skipped_by_pairs() {
    let pairs = kerx0(&[(1, 2, -50), (2, 3, -31)]);
    let font = letters_and_marks(ALL).table(b"kerx", kerx(2, &[(0, pairs)]));
    assert_eq!(line(font, "A\u{300}BC"), "1=0@0,0 20=1@485,0 2=2@1160,0 3=3@1649,0");
}

/// `morx` のあとに GPOS を当てた並び（使い方の 1〜3。GDEF に字形のクラスのある書体）。
fn with_gpos(font: Vec<u8>, text: &str) -> String {
    let set = FontSet::new(&[FontSource { key: FontKey([1; 32]), data: Arc::new(font) }], &FontLimits::DEFAULT, &Never)
        .unwrap();
    let face = set.face(FaceNo(0)).unwrap();
    let b = budget();
    let layout = Layout::for_face(&face, &b).unwrap();
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len() as u64;
    let mut steps = Steps::new(n);
    let mut buffer = GlyphBuffer::new(&b, glyph_limit(n));
    for (k, &c) in chars.iter().enumerate() {
        buffer.push(Glyph::new(face.glyph(&b, c).unwrap().unwrap(), k as u32)).unwrap();
    }
    let morx = face.table(Table::Morx).unwrap();
    let asked = feature::Asked::default();
    assert!(super::morx::substitute(morx, face.record().glyphs, &asked, &mut buffer, &mut steps, &b).unwrap());
    for k in 0..buffer.rest() {
        let g = buffer.ahead_mut(k).unwrap();
        let mut own = Glyph { id: classed(g), ..*g };
        layout.classify(&b, &mut own, Combining::of(props(chars[g.source as usize]).category())).unwrap();
        g.flags = own.flags;
    }
    finish(&mut buffer, &mut MVec::new(&b)).unwrap();
    let line = buffer.glyphs();
    let advance = |g: &Glyph| GlyphPos { x_advance: face.advance(g.id).unwrap().into(), ..GlyphPos::default() };
    let mut pos: Vec<GlyphPos> = line.iter().map(advance).collect();
    let on = |tag: &[u8; 4]| FontFeature {
        tag: Tag(*tag),
        value: 1,
        stage: 0,
        ranged: false,
        keep_zwj: true,
        keep_zwnj: true,
        within: false,
    };
    let features = [on(b"mark"), on(b"mkmk")];
    let plan = Plan::new(&b, &layout, &Ask { scripts: &[], langs: &[], features: &features, coords: &[] }).unwrap();
    let mut placing = gpos::Placing::new(&b, line, &mut pos, false).unwrap();
    placing.place(&b, &mut steps, &layout, &plan, &[]).unwrap();
    placing.drop_mark_advances(&b, MarkWidths { by_class: true, by_char: true }, false).unwrap();
    placing.finish(&b).unwrap();
    let glyphs = line.iter().zip(&pos).map(|(g, p)| ShapedGlyph {
        glyph: g.id.0.into(),
        cluster: g.cluster,
        advance: [p.x_advance, p.y_advance],
        offset: [p.x_offset, p.y_offset],
    });
    places(&glyphs.collect::<Vec<_>>())
}

/// 挿入の印（[`super::COPIED`] など）は、GPOS には残らない：記号の前に記号を挿す書体で、挿した記号も、もとの記号も、字か前の記号に付く。
#[test]
fn insertions_leave_nothing_for_gpos() {
    let at = |x, y| Some(Anchor::new(x, y));
    let row: &[u16] = &[0, 0, 0, 0, 1];
    let marks = vec![(9, 0, Anchor::new(10, 20)), (20, 0, Anchor::new(30, 40)), (21, 0, Anchor::new(3, 4))];
    let base = Sub::Marks(1, marks.clone(), vec![(1, vec![at(250, 700)])]);
    let mark = Sub::Marks(1, marks, vec![(9, vec![at(11, 300)]), (20, vec![at(12, 310)]), (21, vec![at(13, 320)])]);
    let gpos = LayoutSpec::simple(
        &[(*b"mark", vec![0]), (*b"mkmk", vec![1])],
        vec![Lookup::new(4, vec![base]), Lookup::new(6, vec![mark])],
    )
    .build(true);
    let gdef = GdefSpec { classes: Some(Classes::of(&[(1, 1), (9, 3), (20, 3), (21, 3)])), ..GdefSpec::default() };
    let run = |flags: u16, with: &[u16], text: &str| {
        let m = machine(5, &[(9, 4)], &[row, row], &[(0, 0, &[N, N]), (0, flags, &[0, N])]);
        let font = letters_and_others()
            .table(b"morx", only(5, insertion(&m, with, ALL)))
            .table(b"GPOS", gpos.clone())
            .table(b"GDEF", gdef.build())
            .build();
        with_gpos(font, text)
    };
    assert_eq!(run(0x820, &[20], "A\u{305}"), "1=0@0,0 20=1@220,660 9=1@222,950");
    assert_eq!(run(0x20, &[20], "A\u{305}"), "1=0@0,0 9=1@240,680 20=1@221,940");
    assert_eq!(
        run(0x840, &[20, 21], "A\u{305}\u{305}"),
        "1=0@0,0 20=1@220,660 21=1@229,966 9=1@232,1266 20=2@213,1526 21=2@222,1832 9=2@225,2132"
    );
}
