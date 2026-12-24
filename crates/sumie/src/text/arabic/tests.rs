//! つなぎの形の試験。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use sumie_testkit::chacha::ChaCha;

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::text::tests::{budget, digest, every_char};
use crate::unicode::Category;
use crate::unicode::norm::decompose;

/// 種類の代表の字：U・L・R・D・C・T・アラフ・ダラト（ZWJ は C、ZWNJ は U）。
const KINDS: [(char, char); 10] = [
    ('U', '\u{700}'),
    ('L', '\u{10ed9}'),
    ('R', '\u{717}'),
    ('D', '\u{712}'),
    ('C', '\u{640}'),
    ('T', '\u{730}'),
    ('A', '\u{710}'),
    ('H', '\u{715}'),
    ('J', '\u{200d}'),
    ('N', '\u{200c}'),
];

fn real(kinds: &str) -> String {
    kinds.chars().map(|k| KINDS.iter().find(|x| x.0 == k).map_or(k, |x| x.1)).collect()
}

/// `text` のうち `range` の字の形。`|` の次の字の前で切れる（`|` は数えない）。
fn forms(text: &str, from: usize, to: usize, selectors: bool) -> Vec<JoinForm> {
    let (b, mut chars, mut cut) = (budget(), Vec::new(), false);
    for c in text.chars() {
        if c == '|' {
            cut = true;
        } else {
            chars.push((c, core::mem::take(&mut cut)));
        }
    }
    let mut out = MVec::new(&b);
    // 前の答えは残らない
    out.push(JoinForm::Med2).unwrap();
    let range = TextRange { from: from.try_into().unwrap(), to: to.try_into().unwrap() };
    join_forms(&b, &chars, range, |c| *c, selectors, &mut out).unwrap();
    assert_eq!(out.len(), to - from);
    out.as_slice().to_vec()
}

/// 形を 1 字ずつ書く：`.` なし・`o` isol・`i` init・`m` medi・`f` fina・`2` fin2・`3` fin3・`x` med2。
fn show(forms: &[JoinForm]) -> String {
    forms.iter().map(|&f| char::from(b".oimf23x"[f as usize])).collect()
}

fn of(kinds: &str) -> String {
    let text = real(kinds);
    show(&forms(&text, 0, text.chars().filter(|&c| c != '|').count(), false))
}

/// 種類 8 つの、長さ `n` の並びの全部（辞書の順）。
fn every_text(n: u32) -> impl Iterator<Item = String> {
    (0..8usize.pow(n)).map(move |k| (0..n).rev().map(|d| KINDS[k / 8usize.pow(d) % 8].1).collect())
}

/// 種類の並びの全部で `hb-shape` 15.2.0 と同じ（数は、その出力から数えた）。
#[test]
fn every_sequence_of_kinds_matches_harfbuzz() {
    for (kind, c) in KINDS {
        let want = match kind {
            'U' | 'N' => Joining::None,
            'L' => Joining::Left,
            'R' => Joining::Right,
            'D' => Joining::Dual,
            'C' | 'J' => Joining::Causing,
            'T' => Joining::Transparent,
            'A' => Joining::Alaph,
            _ => Joining::DalathRish,
        };
        assert_eq!(props(c).joining(), want, "{kind}");
    }
    let mut words = Vec::new();
    for text in (1..=5).flat_map(every_text) {
        let n = text.chars().count();
        words.extend(forms(&text, 0, n, false).iter().map(|&f| f as u32));
    }
    assert_eq!(words.len(), 181_896);
    assert_eq!(digest(words), 8_229_906_590_121_235_391);
    // 4 字の、真ん中の 2 字だけの区切り
    let mut words = Vec::new();
    for (b, a) in (0..64).map(|k| (KINDS[k / 8].1, KINDS[k % 8].1)) {
        for text in every_text(2) {
            words.extend(forms(&format!("{b}{text}{a}"), 1, 3, false).iter().map(|&f| f as u32));
        }
    }
    assert_eq!(words.len(), 8192);
    assert_eq!(digest(words), 6_402_963_739_664_645_641);
}

#[test]
fn forms_have_the_names_of_the_features() {
    let all = [
        JoinForm::Unjoined,
        JoinForm::Isol,
        JoinForm::Init,
        JoinForm::Medi,
        JoinForm::Fina,
        JoinForm::Fin2,
        JoinForm::Fin3,
        JoinForm::Med2,
    ];
    let names: Vec<_> = all.iter().map(|f| f.feature().map(|t| t.0)).collect();
    let want = [b"isol", b"init", b"medi", b"fina", b"fin2", b"fin3", b"med2"];
    assert_eq!(names[0], None);
    assert!(names[1..].iter().eq(want.map(|t| Some(*t)).iter()));
}

/// 読んで分かる例。
#[test]
fn reads_the_neighbors_through_marks() {
    for (kinds, want) in [
        ("DDD", "imf"),
        ("DTDTTD", "i.m..f"),
        ("DRD", "ifo"),
        ("DUD", "o.o"),
        // ZWJ はつなぎ、ZWNJ は切る
        ("DJ", "if"),
        ("JD", "if"),
        ("DND", "o.o"),
        // アラフ
        ("A", "o"),
        ("DA", "if"),
        ("DAD", "ixo"),
        ("RA", "o2"),
        ("HA", "o3"),
        ("HTAU", "o.3."),
        ("HAD", "ooo"),
        ("UAL", ".oo"),
        ("", ""),
        ("TT", ".."),
        // `x`・`y` の前で切れる
        ("DD|DD", "ifif"),
        ("D|TD", "o.o"),
        ("DT|D", "o.o"),
        ("|DD", "if"),
        ("H|A", "oo"),
    ] {
        assert_eq!(of(kinds), want, "{kinds}");
    }
}

/// 区切りの外は、境を越えて 5 字まで見る（`hb-shape` の `--text-before`・`--text-after` と、大きさの違う `tspan` を描いた Chrome 159）。
#[test]
fn sees_five_characters_beyond_the_item() {
    for marks in 0..9 {
        let (t, reach) = ("T".repeat(marks), marks < 5);
        let text = real(&format!("D{t}D"));
        assert_eq!(show(&forms(&text, 1 + marks, 2 + marks, false)), if reach { "f" } else { "o" }, "前 {marks}");
        assert_eq!(show(&forms(&text, 0, 1, false)), if reach { "i" } else { "o" }, "後ろ {marks}");
        // 同じ区切りの中なら、いくつあってもつながる
        assert_eq!(show(&forms(&text, 0, 2 + marks, false)), format!("i{}f", ".".repeat(marks)));
    }
    let at = |kinds: &str, from: usize, to: usize| show(&forms(&real(kinds), from, to, false));
    // すぐ外の 1 字だけを見る：前の字の、そのまた前は形に効かない
    assert_eq!(at("DRA", 2, 3), "2");
    assert_eq!(at("DUD", 2, 3), "o");
    // 境の前後で切れる
    assert_eq!(at("D|D", 1, 2), "o");
    assert_eq!(at("D|D", 0, 1), "o");
    assert_eq!(at("DT|TD", 0, 2), "o.");
    assert_eq!(at("DT|TD", 2, 4), ".o");
    // 頭の字の前で切れる印は、自分の区切りの外だけを隠す
    assert_eq!(at("D|DD", 1, 3), "if");
    // 外れた範囲
    assert_eq!(at("DD", 2, 2), "");
}

/// `unicode-bidi` の制御の字：囲みでは切れ、埋め込みと上書きでは切れないが、見る 5 字に数える（Chrome 159 で、大きさの違う字の間に、記号
/// 0〜4 個の入った `isolate`・`embed`・`bidi-override` の `tspan` と、2 重・3 重の `embed` をはさんで確かめた）。
#[test]
fn bidi_controls_break_or_count() {
    let beh = '\u{628}';
    let ends = |inner: &str| {
        let text = format!("{beh}{inner}{beh}");
        let n = text.chars().count();
        show(&forms(&text, 0, 1, false)) + &show(&forms(&text, n - 1, n, false))
    };
    for open in ['\u{2066}', '\u{2067}', '\u{2068}'] {
        assert_eq!(ends(&format!("{open}\u{2069}")), "oo");
        assert_eq!(show(&forms(&format!("{beh}{open}{beh}\u{2069}{beh}"), 0, 5, false)), "o.o.o");
    }
    for open in ['\u{202a}', '\u{202b}', '\u{202d}', '\u{202e}'] {
        for marks in 0..5 {
            let inner = format!("{open}{}\u{202c}", "\u{64e}".repeat(marks));
            assert_eq!(ends(&inner), if marks < 3 { "if" } else { "oo" }, "{open:?} {marks}");
        }
        assert_eq!(ends(&format!("{open}{open}\u{202c}\u{202c}")), "if");
        assert_eq!(ends(&format!("{open}{open}\u{64e}\u{202c}\u{202c}")), "oo");
        assert_eq!(show(&forms(&format!("{beh}{open}{beh}\u{202c}{beh}"), 0, 5, false)), "i.m.f");
    }
}

/// モンゴル文字の異体字セレクタは、すぐ前の字の形を写す（同じ区切りの中だけ。`hb-shape` 15.2.0）。
#[test]
fn mongolian_selectors_copy_the_form() {
    let (a, v, w) = ('\u{1820}', '\u{180b}', '\u{180f}');
    let of = |t: &[char], from: usize| show(&forms(&t.iter().collect::<String>(), from, t.len(), true));
    assert_eq!(of(&[a, v], 0), "oo");
    assert_eq!(of(&[a, v, a], 0), "iif");
    assert_eq!(of(&[a, v, w, a, v], 0), "iiiff");
    // 4 つとも
    assert_eq!(of(&[a, '\u{180c}', a, '\u{180d}', a, '\u{180f}', a, '\u{180b}'], 0), "iimmmmff");
    assert_eq!(of(&[v, a], 0), ".o");
    // ほかの記号・つながらない字の後ろでは写さない
    assert_eq!(of(&[a, '\u{730}', v, a], 0), "i..f");
    assert_eq!(of(&[a, ' ', v, a], 0), "o..o");
    assert_eq!(of(&[a, '\u{200d}', v], 0), "iff");
    // 区切りの外の字の形は写さない
    assert_eq!(of(&[a, v, a], 1), ".f");
    // ほかの文字の種類では、ふつうの記号
    assert_eq!(show(&forms(&[a, v, a].iter().collect::<String>(), 0, 3, false)), "i.f");
}

/// 合成済みの字の種類は、分けた頭の字と同じで、残りの字は記号（だから、正規化の前の字で決めてよい）。
#[test]
fn composed_letters_join_like_their_parts() {
    let mut seen = 0;
    for c in every_char() {
        let parts = decompose(c);
        let [first, rest @ ..] = parts.as_slice() else { panic!("{c:?}") };
        if parts.as_slice() == [c] {
            continue;
        }
        // 分けると記号から始まる字（カンナダ文字の U+0CC0 など）は、つながる文字の種類にない
        let (own, script) = (props(c).joining(), props(c).script());
        if !takes_joins(script, Some(Tag(*b"syrc"))) {
            assert!(own == Joining::None || own == Joining::Transparent, "{c:?}");
            continue;
        }
        assert_eq!(props(*first).joining(), own, "{c:?}");
        if own != Joining::None {
            seen += 1;
            assert!(rest.iter().all(|&r| props(r).joining() == Joining::Transparent), "{c:?}");
        }
    }
    assert_eq!(seen, 8, "U+0622〜0626・06C0・06C2・06D3");
}

/// つながる字を持つ文字の種類は、表の 13（どの種類とも使う字を除く）。
#[test]
fn scripts_with_joining_letters() {
    let mut found = [false; 256];
    for c in every_char() {
        let p = props(c);
        found[usize::from(p.script().number())] |= !matches!(p.joining(), Joining::None | Joining::Transparent);
    }
    let shared = |s: Script| [Script::COMMON, Script::INHERITED, Script::UNKNOWN].contains(&s);
    for s in Script::all().filter(|&s| !shared(s)) {
        let (tag, joins) = (s.tag(), found[usize::from(s.number())]);
        let lower = Some(Tag(tag.map(|b| b.to_ascii_lowercase())));
        assert_eq!(takes_joins(s, lower), joins, "{tag:?}");
        // 小文字の `dflt` だけの書体でも当てる（`hb-shape` 15.2.0 で、ンコ・アドラム・マンダ・シリア文字の書体の名前を付け替えて確かめた）
        assert_eq!(takes_joins(s, Some(Tag(*b"dflt"))), joins, "{tag:?}");
        let (dflt, latn) = (Some(Tag(*b"DFLT")), Some(Tag(*b"latn")));
        assert_eq!(takes_joins(s, dflt), &tag == b"Arab", "{tag:?}");
        assert_eq!(takes_joins(s, latn), matches!(&tag, b"Arab" | b"Syrc"), "{tag:?}");
        assert_eq!(takes_joins(s, None), matches!(&tag, b"Arab" | b"Syrc"), "{tag:?}");
    }
    // ンコの本当の名前
    let nkoo = Script::all().find(|s| s.tag() == *b"Nkoo").unwrap();
    assert!(takes_joins(nkoo, Some(Tag(*b"nko "))));
}

/// 1 字ずつ、前後の字を素朴に探した答えと同じ。
#[test]
fn matches_a_search_from_every_character() {
    let mut rng = ChaCha::from_u64(31);
    for _ in 0..4000 {
        let n = usize::try_from(rng.range(1, 24)).unwrap();
        let chars: Vec<(char, bool)> = (0..n)
            .map(|_| {
                let kind = if rng.chance(1, 3) { KINDS[5] } else { *rng.pick(&KINDS).unwrap() };
                (kind.1, rng.chance(1, 8))
            })
            .collect();
        let from = usize::try_from(rng.below(n as u64)).unwrap();
        let to = from + usize::try_from(rng.range(0, (n - from) as u64)).unwrap();
        let b = budget();
        let mut out = MVec::new(&b);
        let range = TextRange { from: from.try_into().unwrap(), to: to.try_into().unwrap() };
        join_forms(&b, &chars, range, |c| *c, false, &mut out).unwrap();
        let find = |at: usize, step: isize| {
            let mut k = at;
            loop {
                // 越える境は、後ろの字の印
                let edge = if step < 0 { k } else { k + 1 };
                let next = k.checked_add_signed(step)?;
                let (c, _) = chars.get(next)?;
                let beyond = if step < 0 { from.saturating_sub(next) } else { (next + 1).saturating_sub(to) };
                if chars[edge].1 || beyond > JOIN_REACH {
                    return None;
                }
                k = next;
                if props(*c).joining() != Joining::Transparent {
                    return Some(props(*c).joining());
                }
            }
        };
        let want: Vec<_> = (from..to)
            .map(|k| {
                let near = |step| find(k, step).unwrap_or(Joining::None);
                join_form(near(-1), props(chars[k].0).joining(), near(1))
            })
            .collect();
        assert_eq!(out.as_slice(), want, "{chars:?} {from}..{to}");
    }
}

/// 記号 1 字だけの区切りが 10 万個続いても、手間は字の数に比例する。手間の上限と中止で止まる。
#[test]
fn one_mark_items_cost_in_proportion() {
    let work = |n: u32| {
        let chars: Vec<char> = core::iter::once('\u{628}').chain((1..n).map(|_| '\u{64e}')).collect();
        let b = budget();
        let mut out = MVec::new(&b);
        for k in 0..n {
            join_forms(&b, &chars, TextRange { from: k, to: k + 1 }, |&c| (c, false), false, &mut out).unwrap();
        }
        b.work()
    };
    let (small, large) = (work(1000), work(100_000));
    assert!(large <= 100 * small + 1000, "{small} {large}");
    assert!(large <= 100_000 * (12 * cost::JOIN_CHAR + 64), "{large}");
    let chars = vec!['\u{628}'; 10_000];
    let b = Budget::new(Stage::Build, 5000, u64::MAX, &Never);
    let mut out = MVec::new(&b);
    let got = join_forms(&b, &chars, TextRange { from: 0, to: 10_000 }, |&c| (c, false), false, &mut out);
    assert!(got.is_err());
}

/// 小さな区切りの手間を、数のまま照らす（払いの抜けを見つけるため）：なし・1 字・3 字・記号つき・前後の字と記号のある 1 字・異体字セレクタつき。
#[test]
fn work_of_small_items() {
    let of = |kinds: &str, from: u32, to: u32| {
        let b = budget();
        let chars: Vec<char> = real(kinds).chars().chain(['\u{180b}'; 2]).collect();
        let mut out = MVec::with_capacity(&b, 8).unwrap();
        let before = b.work();
        join_forms(&b, &chars, TextRange { from, to }, |&c| (c, false), true, &mut out).unwrap();
        b.work() - before
    };
    let got = [of("", 0, 0), of("DUU", 0, 1), of("DDDU", 0, 3), of("DTTDU", 0, 4), of("DTTDTTD", 3, 4), of("D", 0, 3)];
    assert_eq!(got, [8, 30, 58, 70, 62, 50]);
}

/// 透明な字は、結合の記号と、見えない字の一部だけ（文の約物が透明だと、語の境でつながる）。
#[test]
fn transparent_characters_are_marks_or_invisible() {
    for c in every_char().filter(|&c| props(c).joining() == Joining::Transparent) {
        let k = props(c).category();
        assert!(
            matches!(k, Category::Mn | Category::Me | Category::Cf) || c == '\u{1b34}' || k == Category::Lm,
            "{c:?} {k:?}"
        );
    }
}
