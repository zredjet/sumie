//! 字形の並びの試験：`Vec` 1 本の手本と、乱数の操作の列で照らす。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation
)]

use sumie_testkit::alloc::measure;
use sumie_testkit::chacha::ChaCha;

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

fn glyph(id: u16, cluster: u32) -> Glyph {
    Glyph::new(GlyphId(id), cluster)
}

fn ids(b: &GlyphBuffer<'_>) -> Vec<(u16, u32)> {
    b.glyphs().iter().map(|g| (g.id.0, g.cluster)).collect()
}

fn filled<'b>(b: &'b Budget<'b>, n: u16, limit: usize) -> GlyphBuffer<'b> {
    let mut g = GlyphBuffer::new(b, limit);
    for i in 0..n {
        g.push(glyph(10 + i, u32::from(i))).unwrap();
    }
    g
}

#[test]
fn ligature_multiple_and_delete() {
    let b = budget();
    let mut g = filled(&b, 5, 100);
    g.keep(1).unwrap();
    // 2 つを 1 つに（合字）
    assert!(g.replace(2, &[GlyphId(99)]).unwrap());
    assert_eq!((g.behind(0).unwrap().id, g.behind(1).unwrap().id, g.behind(2)), (GlyphId(99), GlyphId(10), None));
    assert_eq!((g.ahead(0).unwrap().id, g.ahead(1).unwrap().id, g.ahead(2)), (GlyphId(13), GlyphId(14), None));
    // 1 つを 3 つに
    assert!(g.replace(1, &[GlyphId(1), GlyphId(2), GlyphId(3)]).unwrap());
    // 1 つを消す
    assert!(g.replace(1, &[]).unwrap());
    assert_eq!((g.rest(), g.written()), (0, 5));
    g.rewind().unwrap();
    assert_eq!(ids(&g), [(10, 0), (99, 1), (1, 3), (2, 3), (3, 3)]);
    // 残りより多い置き換え・0 個の置き換えは何もしない
    assert!(!g.replace(6, &[GlyphId(0)]).unwrap() && !g.replace(0, &[GlyphId(0)]).unwrap());
    assert_eq!((g.rest(), g.written()), (5, 0));
}

/// もとの字はいちばん小さいもの、旗は 1 つ目のもの（見えない字の旗は外れる）。
#[test]
fn replaced_glyphs_keep_the_first_character() {
    let b = budget();
    let mut g = GlyphBuffer::new(&b, 9);
    for (id, flags, cluster) in [(1, IGNORABLE | 4, 7), (2, 8, 5), (3, 0, 6)] {
        g.push(Glyph { flags, ..Glyph::new(GlyphId(id), cluster) }).unwrap();
    }
    g.replace(3, &[GlyphId(4), GlyphId(5)]).unwrap();
    for k in 0..2 {
        assert_eq!((g.behind(k).unwrap().flags, g.behind(k).unwrap().cluster), (4, 5));
    }
    // 写すだけなら、旗はそのまま
    g.push(Glyph { flags: IGNORABLE, ..Glyph::new(GlyphId(1), 8) }).unwrap();
    g.keep(1).unwrap();
    assert_eq!(g.behind(0).unwrap().flags, IGNORABLE);
}

/// 字形を作った字は、まとめても 1 つ目のもの。合字の結びは、置き換えると消える。
#[test]
fn merging_keeps_the_source() {
    let b = budget();
    let mut g = GlyphBuffer::new(&b, 9);
    for i in 0..3u16 {
        let lig = Lig { no: 1, part: 1, parts: 2 };
        g.push(Glyph { lig, ..Glyph::new(GlyphId(i), 5 - u32::from(i)) }).unwrap();
    }
    assert_eq!(g.merge(2).unwrap(), 2);
    assert_eq!(g.glyphs().iter().map(|g| (g.cluster, g.source)).collect::<Vec<_>>(), [(4, 5), (4, 4), (3, 3)]);
    g.replace(2, &[GlyphId(7)]).unwrap();
    assert_eq!(*g.behind(0).unwrap(), Glyph { cluster: 4, ..Glyph::new(GlyphId(7), 5) });
    g.keep(1).unwrap();
    assert_eq!(g.behind(0).unwrap().lig, Lig { no: 1, part: 1, parts: 2 });
}

/// 頭打ち：増やす置き換えだけを断る。1 度当たったら、減ったあとも増やさない。
#[test]
fn growth_is_capped() {
    let b = budget();
    let mut g = filled(&b, 4, 5);
    assert!(g.replace(1, &[GlyphId(1), GlyphId(2)]).unwrap());
    // 残りが足りないのは、頭打ちではない
    assert!(!g.replace(9, &[GlyphId(1)]).unwrap() && !g.capped());
    assert!(!g.replace(1, &[GlyphId(1), GlyphId(2)]).unwrap() && g.capped());
    assert_eq!((g.rest(), g.written()), (3, 2));
    assert!(g.replace(1, &[GlyphId(9)]).unwrap());
    assert!(g.replace(2, &[GlyphId(3)]).unwrap());
    g.rewind().unwrap();
    assert_eq!(g.rest(), 4);
    assert!(!g.replace(1, &[GlyphId(1), GlyphId(2)]).unwrap() && g.capped());
}

/// 挿入：今の字形は変えず、書いた側に足す。旗・もとの字・字形を作った字は、渡した字形のもの（合字の結びは写さない）。頭打ちは
/// 置き換えと同じ。
#[test]
fn adds_new_glyphs_beside_the_current() {
    let b = budget();
    let mut g = GlyphBuffer::new(&b, 5);
    for i in 0..2 {
        g.push(Glyph { flags: IGNORABLE, ..Glyph::new(GlyphId(10 + i), u32::from(i)) }).unwrap();
    }
    // 1 つ目の前に 1 つ、後ろに 2 つ
    let plain = glyph(77, 0);
    let like = Glyph { flags: IGNORABLE | ZWJ, cluster: 0, source: 1, lig: Lig { no: 5, part: 1, parts: 2 }, ..plain };
    assert!(g.add_new(&[GlyphId(1)], plain).unwrap());
    g.keep(1).unwrap();
    assert!(g.add_new(&[GlyphId(2), GlyphId(3)], like).unwrap());
    assert_eq!((g.rest(), g.written(), g.capped()), (1, 4, false));
    assert!(!g.add_new(&[GlyphId(4)], plain).unwrap() && g.capped());
    assert!(g.add_new(&[], plain).unwrap());
    g.rewind().unwrap();
    assert_eq!(ids(&g), [(1, 0), (10, 0), (2, 0), (3, 0), (11, 1)]);
    let own = |g: &Glyph| (g.flags, g.source, g.lig);
    let none = Lig::default();
    let want = [(0, 0), (IGNORABLE, 0), (IGNORABLE | ZWJ, 1), (IGNORABLE | ZWJ, 1), (IGNORABLE, 1)];
    assert_eq!(g.glyphs().iter().map(own).collect::<Vec<_>>(), want.map(|(f, s)| (f, s, none)));
}

/// 裏返し：まだ読んでいないものだけを逆順にする。2 度で元に戻る。位置の並びも同じ関数で裏返す。
#[test]
fn reverses_what_is_left() {
    for n in 0..6u16 {
        let b = budget();
        let mut g = filled(&b, n, 100);
        g.keep(1).unwrap();
        g.reverse().unwrap();
        let mut want: Vec<(u16, u32)> = (0..n).map(|i| (10 + i, u32::from(i))).collect();
        want[usize::from(n.min(1))..].reverse();
        g.rewind().unwrap();
        assert_eq!(ids(&g), want);
        g.reverse().unwrap();
        g.reverse().unwrap();
        assert_eq!(ids(&g), want);
        // 位置の並び
        let mut pos: Vec<GlyphPos> =
            (0..n).map(|i| GlyphPos { x_advance: i.into(), y_offset: 7, ..GlyphPos::default() }).collect();
        reversed(&mut pos, &b).unwrap();
        let back: Vec<i32> = (0..n).rev().map(i32::from).collect();
        assert_eq!(pos.iter().map(|p| p.x_advance).collect::<Vec<_>>(), back);
        assert!(pos.iter().all(|p| p.y_offset == 7));
    }
    // 払いは字形ごと
    let b = budget();
    let mut g = filled(&b, 1001, 2000);
    let w = b.work();
    g.reverse().unwrap();
    assert_eq!(b.work() - w, cost::OP_STEP + 1000);
}

/// 文脈の lookup の形：先へ進んで増やしてから、増やす前の位置へ戻る。
#[test]
fn goes_back_past_the_room() {
    let b = budget();
    let mut g = filled(&b, 3, 100);
    g.keep(1).unwrap();
    let many: Vec<GlyphId> = (0..8).map(GlyphId).collect();
    assert!(g.replace(1, &many).unwrap());
    // 読んだのは 2 つ、書いたのは 9 つ：全部戻すには置き場が足りない
    g.back(9).unwrap();
    assert_eq!((g.rest(), g.written()), (10, 0));
    assert_eq!(g.ahead(0).unwrap().id, GlyphId(10));
    assert_eq!(g.ahead(8).unwrap().id, GlyphId(7));
    assert_eq!(g.ahead(9).unwrap().id, GlyphId(12));
    // 書いた数より多く戻すのは、全部戻すのと同じ
    g.keep(2).unwrap();
    g.back(usize::MAX).unwrap();
    assert_eq!((g.rest(), g.written()), (10, 0));
}

/// 置き場は、戻る数と残りの数の大きい方だけ空ける（書いた数に合わせると、少し戻るたびに書いた分の全部を確保する）。
#[test]
fn room_does_not_grow_with_the_written() {
    let b = budget();
    let mut g = filled(&b, 3, 100_000);
    let many: Vec<GlyphId> = vec![GlyphId(1); 1000];
    assert!(g.replace(1, &many).unwrap());
    let before = b.charged().0;
    g.back(2).unwrap();
    assert_eq!((g.rest(), g.written()), (4, 998));
    assert_eq!(b.charged().0 - before, 4 * size_of::<Glyph>() as u64);
}

/// 1 つの操作。
enum Op {
    Keep(usize),
    Replace(usize, Vec<GlyphId>),
    Back(usize),
    Merge(usize),
    Rewind,
    Add(Vec<GlyphId>),
    Reverse,
}

fn random_ops(rng: &mut ChaCha) -> Vec<Op> {
    (0..60)
        .map(|_| {
            let k = rng.below(5) as usize;
            match rng.below(9) {
                7 => Op::Add((0..k).map(|_| GlyphId(rng.below(500) as u16)).collect()),
                8 => Op::Reverse,
                0 | 1 => Op::Keep(k),
                6 => Op::Merge(k),
                2 | 3 => Op::Replace(k, (0..rng.below(7)).map(|_| GlyphId(rng.below(500) as u16)).collect()),
                4 if rng.below(3) == 0 => Op::Rewind,
                _ => Op::Back(k * 3),
            }
        })
        .collect()
}

/// 乱数の操作の列を、1 本の `Vec` と位置で書いた手本と照らす。
#[test]
fn matches_a_flat_model() {
    let mut rng = ChaCha::from_u64(0x5eed_0a02);
    let (mut rooms, mut merged) = (0, 0);
    for round in 0..400 {
        let b = budget();
        let n = rng.below(12) as u16;
        let limit = 8 + rng.below(60) as usize;
        let mut g = filled(&b, n, limit);
        let mut model: Vec<(u16, u32)> = (0..n).map(|i| (10 + i, u32::from(i))).collect();
        // まとまりが大きい順に並ぶ形（右から左・並べ替えのあと）も混ぜる
        if round % 2 == 1 {
            for (m, g) in model.iter_mut().zip(g.input.as_mut_slice()) {
                m.1 = 20 - m.1 / 2;
                g.cluster = m.1;
            }
        }
        let (mut at, mut capped) = (0usize, false);
        for op in random_ops(&mut rng) {
            match op {
                Op::Keep(k) => {
                    g.keep(k).unwrap();
                    at = (at + k).min(model.len());
                }
                Op::Replace(k, with) => {
                    let there = k > 0 && at + k <= model.len();
                    let grows = with.len() > k;
                    capped |= there && grows && model.len() - k + with.len() > limit;
                    let fits = there && !(grows && capped);
                    assert_eq!(g.replace(k, &with).unwrap(), fits, "{round}");
                    if fits {
                        let c = model[at..at + k].iter().map(|m| m.1).min().unwrap();
                        model.splice(at..at + k, with.iter().map(|w| (w.0, c)));
                        at += with.len();
                    }
                }
                Op::Back(n) => {
                    rooms += usize::from(n.min(at) > g.at);
                    g.back(n).unwrap();
                    at -= n.min(at);
                }
                Op::Merge(k) => {
                    // 端の字形と同じ字の並びまで広げてから、いちばん小さい字にそろえる
                    let (mut from, mut to) = (at, (at + k).min(model.len()));
                    let mut want = 0;
                    if from < to {
                        let low = model[from..to].iter().map(|m| m.1).min().unwrap();
                        let (first, last) = (model[from].1, model[to - 1].1);
                        while low != first && from > 0 && model[from - 1].1 == first {
                            from -= 1;
                        }
                        while low != last && to < model.len() && model[to].1 == last {
                            to += 1;
                        }
                        model[from..to].iter_mut().for_each(|m| m.1 = low);
                        want = to - from;
                        merged += usize::from(want > k);
                    }
                    assert_eq!(g.merge(k).unwrap(), want as u64, "{round}");
                }
                Op::Rewind => {
                    g.rewind().unwrap();
                    at = 0;
                }
                Op::Add(with) => {
                    capped |= !with.is_empty() && model.len() + with.len() > limit;
                    let fits = with.is_empty() || !capped;
                    assert_eq!(g.add_new(&with, glyph(0, 3)).unwrap(), fits, "{round}");
                    if fits {
                        model.splice(at..at, with.iter().map(|w| (w.0, 3)));
                        at += with.len();
                    }
                }
                Op::Reverse => {
                    g.reverse().unwrap();
                    model[at..].reverse();
                }
            }
            assert_eq!((g.written(), g.rest(), g.capped()), (at, model.len() - at, capped), "{round}");
            let peek = |x: Option<&Glyph>| x.map(|g| (g.id.0, g.cluster));
            assert_eq!(peek(g.ahead(1)), model.get(at + 1).copied());
            assert_eq!(peek(g.behind(1)), at.checked_sub(2).map(|i| model[i]));
        }
        g.rewind().unwrap();
        assert_eq!(ids(&g), model, "{round}");
    }
    assert!(rooms > 20, "置き場を作る道の例が少ない（{rooms}）");
    assert!(merged > 100, "まとまりを前後に広げる例が少ない（{merged}）");
}

/// 数えた確保はヒープの増えと同じで、捨てれば 0 に戻る。1 回の払いは小さい。
#[test]
fn counts_what_it_allocates() {
    let mut rng = ChaCha::from_u64(0x5eed_0a03);
    for _ in 0..100 {
        let ops = random_ops(&mut rng);
        let b = budget();
        let ((), heap) = measure(|| {
            let mut g = filled(&b, 9, 200);
            for op in &ops {
                match op {
                    Op::Keep(k) => g.keep(*k).unwrap(),
                    Op::Replace(k, with) => _ = g.replace(*k, with).unwrap(),
                    Op::Back(n) => g.back(*n).unwrap(),
                    Op::Merge(k) => _ = g.merge(*k).unwrap(),
                    Op::Rewind => g.rewind().unwrap(),
                    Op::Add(with) => _ = g.add_new(with, glyph(0, 0)).unwrap(),
                    Op::Reverse => g.reverse().unwrap(),
                }
            }
        });
        assert_eq!((heap.current, b.bytes(), b.over_released()), (0, 0, false));
        assert_eq!((heap.total, heap.count), b.charged());
        assert!(heap.peak <= b.peak() && b.max_spend() < 200, "{} {}", b.peak(), b.max_spend());
    }
}

/// 払いは、読む字形・写す字形ごと。長い置き換えも塊に分けて払う。
#[test]
fn pays_per_glyph() {
    let b = budget();
    let mut g = GlyphBuffer::new(&b, usize::MAX);
    let n = 150_000usize;
    for i in 0..n {
        g.push(glyph(1, i as u32)).unwrap();
    }
    let paid = |f: &mut dyn FnMut()| {
        let w = b.work();
        f();
        b.work() - w
    };
    assert_eq!(paid(&mut || assert!(g.replace(n, &[]).unwrap())), n as u64);
    assert!(b.max_spend() < crate::budget::CANCEL_INTERVAL);

    let mut g = filled(&b, 1000, 1000);
    // 写す：1 回の決まった手間と、置き場を作る手間と、16 バイトごと（字形は 16 バイト）
    let keep = cost::OP_STEP + cost::ALLOC_STEP + cost::copy(1000 * 16);
    assert_eq!(paid(&mut || g.keep(1000).unwrap()), keep);
    assert_eq!(paid(&mut || g.back(1000).unwrap()), cost::OP_STEP + 1000);
}

/// 1 → 多をくり返しても、手間は書いた字形の数に比例する（2 乗にならない）。広げては頭まで戻る形は、読む側の前の置き場を
/// 作り直すので、置き場を残りの数だけ余分に取らないと 2 乗になる。
#[test]
fn growing_is_linear() {
    let work = |n: u16, back: usize, keep: usize| {
        let b = budget();
        let mut g = filled(&b, n, usize::MAX);
        let w = b.work();
        for _ in 0..n {
            assert!(g.replace(1, &[GlyphId(1), GlyphId(2)]).unwrap());
            g.back(back).unwrap();
            g.keep(keep).unwrap();
        }
        g.rewind().unwrap();
        b.work() - w
    };
    for (back, keep) in [(1, 1), (2, 0)] {
        let (a, c) = (work(500, back, keep), work(4000, back, keep));
        assert!(c < a * 9, "{back} {keep}：{a} {c}");
    }
}

/// 1 つを、作った字形の並びに替える。頭打ちに当たれば何も書かない。
#[test]
fn expanding_makes_each_glyph() {
    let b = budget();
    let mut g = filled(&b, 3, 5);
    g.keep(1).unwrap();
    assert!(g.expand(3, |k| Ok(glyph(100 + k as u16, 7))).unwrap());
    assert_eq!((g.behind(0).unwrap().id.0, g.rest(), g.written()), (102, 1, 4));
    g.behind_mut(1).unwrap().cluster = 9;
    assert!(g.behind_mut(4).is_none());
    assert!(!g.expand(2, |_| Ok(glyph(0, 0))).unwrap() && g.capped());
    g.rewind().unwrap();
    assert_eq!(ids(&g), [(10, 0), (100, 7), (101, 9), (102, 7), (12, 2)]);
    let mut none = filled(&b, 0, 5);
    assert!(!none.expand(2, |_| Ok(glyph(0, 0))).unwrap() && !none.capped());
}
