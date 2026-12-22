//! 状態機械の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{contextual, letters, lookup};

use super::{Act, Entry, Machine, index, run_machine};
use crate::budget::Budget;
use crate::error::Error;
use crate::font::GlyphId;
use crate::text::aat::tests::{ALL, N, budget, machine, only, shape};
use crate::text::steps::Steps;

/// 何が来たかを書き留めるだけの動き。
#[derive(Default)]
struct Trace {
    glyphs: Vec<u16>,
    replaced: Vec<u16>,
    seen: Vec<(usize, u16, bool)>,
}

impl Act for Trace {
    fn glyph(&self, at: usize) -> Option<GlyphId> {
        self.glyphs.get(at).map(|&g| GlyphId(g))
    }

    fn replaced(&self, k: usize) -> Option<GlyphId> {
        self.replaced.get(k).map(|&g| GlyphId(g))
    }

    fn moves(&self, e: &Entry<'_>) -> bool {
        e.flags & 0xff != 0
    }

    fn act(&mut self, at: usize, e: &Entry<'_>, end: bool, _: &mut Steps, _: &Budget<'_>) -> Result<bool, Error> {
        self.seen.push((at, e.flags & 0xff, end));
        Ok(true)
    }
}

/// 遷移の旗の下の 8 ビットに、その遷移の番号を書いた表を動かす。
fn trace(d: &[u8], glyphs: &[u16], steps: &mut Steps) -> (bool, Vec<(usize, u16, bool)>) {
    let mut t = Trace { glyphs: glyphs.to_vec(), ..Trace::default() };
    let done = run_machine(&Machine::wide(d, 0, ALL).unwrap(), &mut t, steps, &budget()).unwrap();
    (done, t.seen)
}

fn wide(m: &sumie_testkit::font_gen::aat::Machine) -> Vec<u8> {
    sumie_testkit::font_gen::aat::rearrangement(m, ALL)
}

/// クラス：終わり 0・表にない字形 1・消した字形 2・表の字形。行の幅を超えるクラスは 1。
#[test]
fn classes_have_fixed_meanings() {
    let m = machine(
        5,
        &[(3, 4), (5, 9)],
        &[&[0, 1, 2, 3, 4]],
        &[(0, 0, &[]), (0, 1, &[]), (0, 2, &[]), (0, 3, &[]), (0, 4, &[])],
    );
    let (done, seen) = trace(&wide(&m), &[3, 1, 0xffff, 5, 500], &mut Steps::new(9));
    assert!(done);
    assert_eq!(seen, [(0, 4, false), (1, 1, false), (2, 2, false), (3, 1, false), (4, 1, false), (5, 0, true)]);
}

/// 留まる遷移は同じ字形をもう 1 度見る。文の終わりでは、留まる旗があっても 1 度だけ。
#[test]
fn staying_and_the_end() {
    let m = machine(
        5,
        &[(3, 4)],
        &[&[1, 0, 0, 0, 2], &[1, 0, 0, 0, 0]],
        &[(0, 9, &[]), (0, 0x4007, &[]), (1, 0x4005, &[])],
    );
    let (_, seen) = trace(&wide(&m), &[3, 3], &mut Steps::new(2));
    assert_eq!(seen, [(0, 5, false), (0, 9, false), (1, 5, false), (1, 9, false), (2, 7, true)]);
}

/// 行・遷移が表の外なら、そこで静かに終わる。
#[test]
fn out_of_range_rows_end_the_machine() {
    let m = machine(5, &[(3, 4)], &[&[0, 0, 0, 0, 1]], &[(0, 0, &[]), (900, 1, &[])]);
    let (done, seen) = trace(&wide(&m), &[1, 3, 1], &mut Steps::new(3));
    assert!(done);
    assert_eq!(seen, [(0, 0, false), (1, 1, false)]);
    let m = machine(5, &[(3, 4), (4, 1)], &[&[0, 1, 0, 0, 5000]], &[(0, 0, &[]), (0, 1, &[])]);
    assert_eq!(trace(&wide(&m), &[4, 3, 1], &mut Steps::new(3)).1, [(0, 1, false)]);
}

/// 同じ字形に留まり続ける機械は、歩数の持ち分で止まり、組版はそのまま続く（字形は残る）。
#[test]
fn a_machine_that_never_moves_is_stopped() {
    let m = machine(5, &[(3, 4)], &[&[0, 0, 0, 0, 1]], &[(0, 0, &[]), (0, 0x4001, &[])]);
    let mut steps = Steps::new(4);
    let (done, seen) = trace(&wide(&m), &[1, 3, 1, 1], &mut steps);
    assert!(!done && steps.exhausted());
    // 動き出す字形を探す 2 歩を除いた全部
    assert_eq!(seen.len(), 4 * 1024 + (1 << 14) - 2);

    let m = machine(5, &[(3, 4)], &[&[0, 0, 0, 0, 1], &[0, 0, 0, 0, 1]], &[(0, 0, &[N, N]), (0, 0x4000, &[N, 0])]);
    let swap = lookup(6, &[(3, 4), (4, 3)], 2, ALL);
    let mut both = m.clone();
    both.glyphs = vec![(3, 4), (4, 4)];
    let font = letters(ALL).table(b"morx", only(1, contextual(&both, &[swap], ALL)));
    let (r, glyphs) = shape(font.build(), &crate::fuzzing::AatInput { text: "ABCE", ..Default::default() });
    assert!(r.stopped);
    assert_eq!(glyphs.len(), 4);
    assert_eq!([glyphs[0].glyph, glyphs[1].glyph, glyphs[3].glyph], [1, 2, 5]);
}

/// 始まりの状態から何かを始められる字形が並びに 1 つもなければ、副表ごと飛ばす（期待値は HarfBuzz の出力）。4 字形以上なら、もう
/// 置き換わった字形も数える。
#[test]
fn a_machine_starts_only_with_a_glyph_that_can_start() {
    // 字形 3 がクラス 4、字形 5 がクラス 9（行の幅の外）、字形 6 がクラス 1。クラス 1 は、いつも動く
    let run = |start: (u16, u16), glyphs: &[u16], replaced: &[u16]| {
        let entries: [(u16, u16, &[u16]); 3] = [(0, 0, &[]), (0, 1, &[]), (start.0, start.1, &[])];
        let m = machine(5, &[(3, 4), (5, 9), (6, 1)], &[&[0, 1, 0, 0, 2], &[0, 1, 0, 0, 2]], &entries);
        let mut t = Trace { glyphs: glyphs.to_vec(), replaced: replaced.to_vec(), ..Trace::default() };
        let d = wide(&m);
        assert!(run_machine(&Machine::wide(&d, 0, ALL).unwrap(), &mut t, &mut Steps::new(9), &budget()).unwrap());
        !t.seen.is_empty()
    };
    // 進む・印・動きのどれかがあれば始められる。留まるだけ・何もしない遷移では始められない
    assert_eq!([(1, 0), (0, 0x8000), (0, 2)].map(|e| run(e, &[1, 3], &[])), [true; 3]);
    assert_eq!([(0, 0), (0, 0x4000), (0, 0x2000)].map(|e| run(e, &[1, 3], &[])), [false; 3]);
    // 表にない字形と、行の幅を超えるクラスの字形は、クラス 1 が動いても数えない。クラス 1 と書いてある字形は数える
    assert_eq!([&[1, 2][..], &[1, 5], &[1, 6]].map(|g| run((0, 0), g, &[])), [false, false, true]);
    // 置き換わった字形は、4 字形から
    for (n, want) in [(1, false), (3, false), (4, true), (9, true)] {
        assert_eq!(run((1, 0), &vec![1; n], &[2, 3]), want, "{n}");
        assert!(!run((1, 0), &vec![1; n], &[2, 5]), "{n}");
    }
}

/// 続きの欄：0xFFFF は「ない」、欄の外も「ない」。
#[test]
fn indexes_after_the_entry() {
    let e = Entry { next: None, flags: 0, more: &[0, 7, 0xff, 0xff, 1] };
    assert_eq!([index(&e, 0), index(&e, 1), index(&e, 2), index(&e, 9)], [Some(7), None, None, None]);
}
