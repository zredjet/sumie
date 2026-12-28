//! 段と切れ目の試験：素朴に差し込んだ並びとの突き合わせと、手間の増え方。Chrome の答えとの照らしは `tree::text::compose` の試験が、文書から
//! 見る。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use sumie_testkit::chacha::ChaCha;

const WAYS: [BidiWay; 5] =
    [BidiWay::Embed, BidiWay::Isolate, BidiWay::Override, BidiWay::IsolateOverride, BidiWay::Plaintext];

/// `text` 1 つ（`cuts` は `placed` の字）。
#[derive(Debug, Clone)]
struct Case {
    text: Vec<char>,
    cuts: Vec<usize>,
    spans: Vec<BidiSpan>,
    rtl: bool,
    way: BidiWay,
}

/// 答え：字ごとの段と切れ目、差し込んだ囲みの字の（番号・段）。
type Answer = (Vec<u8>, Vec<Seam>, Vec<(u32, u8)>);

fn run(case: &Case) -> (Answer, u64) {
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut chars: Vec<TextChar> = case.text.iter().map(|&c| TextChar::new(c, 0)).collect();
    for (i, c) in chars.iter_mut().enumerate() {
        c.placed = i == 0 || case.cuts.contains(&i);
    }
    let input = BidiInput { spans: &case.spans, rtl: case.rtl, way: case.way };
    let marks = settle_levels(&b, &input, &mut chars).unwrap();
    let marks = marks.as_slice().iter().map(|m| (m.at, m.level)).collect();
    ((chars.iter().map(|c| c.level).collect(), chars.iter().map(|c| c.seam).collect(), marks), b.work())
}

/// 要素 `i` を含む要素の並び（外から）。
fn chain(case: &Case, i: usize) -> Vec<usize> {
    let mut out = vec![i];
    while case.spans[out[0]].parent != NO_PARENT {
        out.insert(0, case.spans[out[0]].parent as usize);
    }
    out
}

/// 素朴な求め方：字ごとに、開いている要素の並びを始めから求め、前の字との差だけ開け閉めする。空の要素は、その場で開いて閉じる。
fn naive(case: &Case) -> Answer {
    let n = case.text.len();
    let write = |s: &mut Vec<(char, Option<u32>)>, c: [Option<char>; 2], at: usize| {
        for c in c.into_iter().flatten() {
            s.push((c, Some(at as u32)));
        }
    };
    let ends = |i: &usize| case.spans[*i].way.controls(case.spans[*i].rtl);
    let (outer, forced) = (BidiWay::Isolate.controls(case.rtl), BidiWay::Override.controls(case.rtl));
    let forces = matches!(case.way, BidiWay::Override | BidiWay::IsolateOverride);
    let mut s: Vec<(char, Option<u32>)> = Vec::new();
    // 「字」と「空の要素」を、文書の順に並べる：（場所・入れ子の並び）
    let holders: Vec<Vec<usize>> = (0..n)
        .map(|k| {
            let inner =
                (0..case.spans.len()).rfind(|&i| case.spans[i].from as usize <= k && k < case.spans[i].to as usize);
            inner.map_or(vec![], |i| chain(case, i))
        })
        .collect();
    let mut open: Vec<usize> = Vec::new();
    let turn = |s: &mut Vec<_>, open: &mut Vec<usize>, want: &[usize], at: usize| {
        let same = open.iter().zip(want).take_while(|(a, b)| a == b).count();
        for i in open.drain(same..).rev() {
            write(s, ends(&i).1, at);
        }
        for i in &want[same..] {
            write(s, ends(i).0, at);
            open.push(*i);
        }
    };
    let start = |s: &mut Vec<_>, at| {
        if !case.cuts.is_empty() {
            write(s, outer.0, at);
        }
        if forces {
            write(s, forced.0, at);
        }
    };
    let stop = |s: &mut Vec<_>, at| {
        if forces {
            write(s, forced.1, at);
        }
        if !case.cuts.is_empty() {
            write(s, outer.1, at);
        }
    };
    let mut origins = Vec::new();
    start(&mut s, 0);
    for k in 0..=n {
        for (i, _) in case.spans.iter().enumerate().filter(|(_, e)| e.from == e.to && e.from as usize == k) {
            turn(&mut s, &mut open, &chain(case, i), k);
        }
        turn(&mut s, &mut open, holders.get(k).map_or(&[][..], |h| h), k);
        if k == n {
            break;
        }
        if case.cuts.contains(&k) {
            let kept = open.clone();
            turn(&mut s, &mut open, &[], k);
            stop(&mut s, k);
            start(&mut s, k);
            turn(&mut s, &mut open, &kept, k);
        }
        origins.push(s.len());
        s.push((if case.text[k] == '\n' { ' ' } else { case.text[k] }, None));
    }
    stop(&mut s, n);
    // 段落ごとに段を求める
    let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let base = match (case.way, case.rtl) {
        (BidiWay::Plaintext, _) => Base::Auto,
        (_, r) => [Base::Ltr, Base::Rtl][usize::from(r)],
    };
    let mut all = Vec::new();
    for line in s.split_inclusive(|(c, _)| matches!(c, '\u{2029}' | '\u{85}')) {
        let text: Vec<char> = line.iter().map(|x| x.0).collect();
        let mut out = MVec::new(&b);
        levels(&b, &text, base, &mut out).unwrap();
        all.extend_from_slice(out.as_slice());
    }
    let marks = s
        .iter()
        .zip(&all)
        .filter_map(|(&(c, at), &l)| at.filter(|_| matches!(c, LRI | RLI | FSI | PDI)).map(|at| (at, l)));
    let seam = |k: usize| {
        let near = case.spans.iter().filter(|e| e.from as usize == k || e.to as usize == k);
        near.map(|e| e.way.seam()).max_by_key(|&s| s as u8).unwrap_or(Seam::None)
    };
    (origins.iter().map(|&i| all[i]).collect(), (0..n).map(seam).collect(), marks.collect())
}

/// 入れ子の要素を、親と行きがけの順の正しい並びで作る。
fn grow(rng: &mut ChaCha, case: &mut Case, parent: u32, depth: u32, alphabet: &[char]) {
    for _ in 0..rng.range(1, 3) {
        if depth < 5 && rng.below(5) < 2 {
            let (i, from) = (case.spans.len(), case.text.len() as u32);
            let (way, rtl) = (WAYS[rng.below(5) as usize], rng.below(2) == 1);
            case.spans.push(BidiSpan { from, to: from, parent, way, rtl, pad: [0; 2] });
            if rng.below(5) != 0 {
                grow(rng, case, i as u32, depth + 1, alphabet);
            }
            case.spans[i].to = case.text.len() as u32;
        } else {
            for _ in 0..rng.range(1, 4) {
                case.text.push(*rng.pick(alphabet).unwrap());
            }
        }
    }
}

#[test]
fn levels_match_the_naive_way() {
    let all: Vec<char> =
        "אבab12٣,!( )-\n\u{301}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\u{2029}\u{85}"
            .chars()
            .collect();
    let mut rng = ChaCha::from_u64(0x5eed_0b1d);
    let (mut marks, mut deep, mut joining) = (0, 0, 0);
    for k in 0..6_000 {
        let way = [BidiWay::Normal, WAYS[rng.below(5) as usize]][rng.below(2) as usize];
        let mut case = Case { text: vec![], cuts: vec![], spans: vec![], rtl: rng.below(2) == 1, way };
        // 制御の字は、半分の文だけに
        let alphabet = if k % 2 == 0 { &all[..all.len() - 11] } else { &all[..] };
        grow(&mut rng, &mut case, NO_PARENT, 0, alphabet);
        for i in 1..case.text.len() {
            if rng.below(8) == 0 {
                case.cuts.push(i);
            }
        }
        let want = naive(&case);
        let (got, _) = run(&case);
        let plain = !case.rtl && case.spans.is_empty() && !case.text.iter().any(|&c| turns_levels(props(c).bidi()));
        let skipped = plain && !matches!(case.way, BidiWay::Override | BidiWay::IsolateOverride);
        assert_eq!(got.1, want.1, "{case:?}");
        if skipped {
            // 何も書かない近道：段がどれも偶数なら、順も切れ目も、どの字も 0 のときと同じ（塊の囲みの中は 2 になる）
            assert!(got.2.is_empty() && got.0.iter().all(|&l| l == 0), "{case:?}");
            assert!(want.0.iter().chain(want.2.iter().map(|m| &m.1)).all(|l| l % 2 == 0), "{case:?}");
        } else {
            assert_eq!((&got.0, &got.2), (&want.0, &want.2), "{case:?}");
        }
        marks += got.2.len();
        deep += usize::from(got.0.iter().any(|&l| l > 4));
        joining += got.1.iter().filter(|&&s| s == Seam::Joining).count();
    }
    assert!(marks > 20_000 && deep > 1_000 && joining > 5_000, "{marks}・{deep}・{joining}");
}

/// 差し込む字は、CSS Writing Modes 4 §2.4.3 の表のとおり。
#[test]
fn controls_are_those_of_the_table() {
    let of = |way: BidiWay, rtl| {
        let (open, close) = way.controls(rtl);
        [open, close].map(|c| c.into_iter().flatten().map(|c| format!("{:x} ", u32::from(c))).collect::<String>())
    };
    for (way, ltr, rtl, close) in [
        (BidiWay::Normal, "", "", ""),
        (BidiWay::Embed, "202a ", "202b ", "202c "),
        (BidiWay::Isolate, "2066 ", "2067 ", "2069 "),
        (BidiWay::Override, "202d ", "202e ", "202c "),
        (BidiWay::IsolateOverride, "2068 202d ", "2068 202e ", "202c 2069 "),
        (BidiWay::Plaintext, "2068 ", "2068 ", "2069 "),
    ] {
        assert_eq!(of(way, false), [ltr, close], "{way:?}");
        assert_eq!(of(way, true), [rtl, close], "{way:?}");
        assert_eq!(BidiWay::of(way as u8), way);
    }
}

/// 要素の境は、`embed` と `bidi-override` ではつながりの形を切らず、ほかは切る。同じ所では強い方が残る。字のない要素でも切れる。
#[test]
fn seams_are_at_both_ends_of_the_elements() {
    let span = |from, to, parent, way| BidiSpan { from, to, parent, way, rtl: false, pad: [0; 2] };
    let of = |spans: &[BidiSpan]| {
        let case = Case {
            text: "abcdef".chars().collect(),
            cuts: vec![],
            spans: spans.to_vec(),
            rtl: false,
            way: BidiWay::Normal,
        };
        run(&case).0.1.iter().map(|&s| s as u8).collect::<Vec<_>>()
    };
    for (way, k) in WAYS.into_iter().zip([1, 2, 1, 2, 2]) {
        assert_eq!(of(&[span(1, 3, NO_PARENT, way)]), [0, k, 0, k, 0, 0], "{way:?}");
        assert_eq!(of(&[span(2, 2, NO_PARENT, way)]), [0, 0, k, 0, 0, 0], "{way:?}");
        // 文の頭と終わり
        assert_eq!(of(&[span(0, 6, NO_PARENT, way)]), [k, 0, 0, 0, 0, 0], "{way:?}");
    }
    let (e, i) = (BidiWay::Embed, BidiWay::Isolate);
    assert_eq!(of(&[span(1, 3, NO_PARENT, e), span(3, 5, NO_PARENT, i)]), [0, 1, 0, 2, 0, 2]);
    assert_eq!(of(&[span(1, 3, NO_PARENT, i), span(3, 5, NO_PARENT, e)]), [0, 2, 0, 2, 0, 1]);
    assert_eq!(of(&[span(1, 5, NO_PARENT, e), span(1, 5, 0, i)]), [0, 2, 0, 0, 0, 2]);
}

/// 字と要素が倍になれば、手間も倍まで：交互の向き・深い入れ子・塊ごとの開き直し・開くだけの囲み。
#[test]
fn work_is_linear() {
    let chars = |n: usize, s: &str| s.chars().cycle().take(n).collect::<Vec<_>>();
    // 1 つの字を、`n` 段に包む
    let nest = |n: usize, way: BidiWay| -> Vec<BidiSpan> {
        let mut out = Vec::new();
        for i in 0..n as u32 {
            let parent = i.checked_sub(1).unwrap_or(NO_PARENT);
            out.push(BidiSpan { from: 0, to: 2 * n as u32, parent, way, rtl: i % 2 == 0, pad: [0; 2] });
        }
        out
    };
    let row = |n: usize, way: BidiWay| -> Vec<BidiSpan> {
        let one = |i| BidiSpan { from: i, to: i + 1, parent: NO_PARENT, way, rtl: i % 2 == 0, pad: [0; 2] };
        (0..n as u32).map(one).collect()
    };
    type Make<'a> = &'a dyn Fn(usize) -> (Vec<char>, Vec<usize>, Vec<BidiSpan>);
    let makes: [(&str, Make<'_>); 8] = [
        ("交互", &|n| (chars(n, "aא"), vec![], vec![])),
        ("囲みの始め", &|n| (chars(n, "\u{2067}"), vec![], vec![])),
        ("埋め込みの始め", &|n| (chars(n, "\u{202b}a"), vec![], vec![])),
        ("囲みの並び", &|n| (chars(n, "אa"), vec![], row(n, BidiWay::IsolateOverride))),
        ("深い入れ子", &|n| (chars(2 * n, "אa"), vec![], nest(n, BidiWay::Embed))),
        ("字ごとの塊", &|n| (chars(n, "אa"), (1..n).collect(), vec![])),
        ("深い入れ子と字ごとの塊", &|n| {
            (chars(2 * n, "אa"), (1..2 * n).collect(), nest(n, BidiWay::IsolateOverride))
        }),
        ("段落の区切り", &|n| (chars(n, "\u{2029}א"), vec![], vec![])),
    ];
    for (name, make) in makes {
        let work = |n: usize| {
            let (text, cuts, spans) = make(n);
            run(&Case { text, cuts, spans, rtl: true, way: BidiWay::Override }).1
        };
        let (one, two) = (work(1_500), work(3_000));
        assert!(two * 10 < one * 21, "{name}：{one} → {two}");
    }
}

/// 範囲も親も正しくない要素（中の誤り）でも、落ちず、どの字の段も上限までで、字は 1 度ずつ書かれる。
#[test]
fn broken_spans_are_harmless() {
    let mut rng = ChaCha::from_u64(0x5eed_0b1e);
    for _ in 0..4_000 {
        let n = rng.below(12);
        let text = (0..n).map(|_| ['א', 'a', '1', '\u{2029}', ' '][rng.below(5) as usize]).collect();
        let mut spans = Vec::new();
        for _ in 0..rng.below(8) {
            let mut no = |top| {
                let n = if rng.below(9) == 0 { u64::from(u32::MAX) - rng.below(2) } else { rng.below(top) };
                n as u32
            };
            let (from, to, parent) = (no(14), no(14), no(9));
            let way = WAYS[rng.below(5) as usize];
            spans.push(BidiSpan { from, to, parent, way, rtl: rng.below(2) == 0, pad: [0; 2] });
        }
        let cuts = (1..n as usize).filter(|_| rng.below(4) == 0).collect();
        let case = Case { text, cuts, spans, rtl: rng.below(2) == 0, way: BidiWay::Normal };
        let (levels, _, marks) = run(&case).0;
        assert!(levels.iter().all(|&l| l <= MAX_DEPTH + 1), "{case:?}");
        assert!(marks.iter().all(|m| u64::from(m.0) <= n) && marks.is_sorted_by_key(|m| m.0), "{case:?}");
    }
}
