//! 表が元のデータのままであることと、区切り・分解と合成・大文字の例。元のデータ（リポジトリの外）との全件の照らしは
//! `gen-unicode --check` がする。ここはその結果のダイジェスト（`DIGESTS.txt`）と、試験の抜き出し（`testdata/`）で見る。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation
)]

use super::bidi::{Base, CHAR_BYTES, GROUP_BYTES, MAX_BRACKETS, RUN_BYTES, levels, visual_order};
use super::case::{CaseLang, MAX_UPPER, lower, title, upper};
use super::cluster::clusters;
use super::norm::{MAX_DECOMPOSED, canonical_order, compose, decompose, decompose_step, nfc, nfd};
use super::{
    Bidi, Break, Category, Cluster, Conjunct, Joining, MAX_SCRIPTS, Script, Vertical, describe, mirror, props,
};
use crate::Never;
use crate::budget::{Budget, chunk_len};
use crate::cost;
use crate::error::{Error, Stage};
use crate::mem::{MVec, Plain};

const DIGESTS: &str = include_str!("DIGESTS.txt");
const GRAPHEMES: &str = include_str!("testdata/graphemes.txt");
const NORMALIZATION: &str = include_str!("testdata/normalization.txt");
const BIDI: &str = include_str!("testdata/bidi.txt");

fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

/// `DIGESTS.txt` の行の終わりの欄。
fn digest(head: &str) -> &'static str {
    DIGESTS.lines().find_map(|l| l.strip_prefix(head)?.strip_prefix(' ')).unwrap_or_else(|| panic!("{head} の行がない"))
}

fn codes(s: &str) -> Vec<char> {
    s.split_ascii_whitespace().map(|x| char::from_u32(u32::from_str_radix(x, 16).unwrap()).unwrap()).collect()
}

/// まとまりの長さの並び。
fn lens(text: &[char]) -> Vec<usize> {
    let b = budget();
    let mut out = MVec::new(&b);
    clusters(&b, text.iter().copied(), &mut out).unwrap();
    let mut at = 0;
    out.as_slice()
        .iter()
        .map(|c| {
            assert_eq!(c.start, at);
            at = c.end;
            (c.end - c.start) as usize
        })
        .collect()
}

fn form(text: &[char], composed: bool) -> Vec<char> {
    let b = budget();
    let mut out = MVec::new(&b);
    let chars = text.iter().copied();
    if composed { nfc(&b, chars, &mut out) } else { nfd(&b, chars, &mut out) }.unwrap();
    out.as_slice().to_vec()
}

fn s(text: &str) -> Vec<char> {
    text.chars().collect()
}

#[test]
fn generated_files_are_unchanged() {
    let files: [(&str, &[u8]); 4] = [
        ("output tables.rs", include_bytes!("tables.rs")),
        ("output testdata/graphemes.txt", GRAPHEMES.as_bytes()),
        ("output testdata/normalization.txt", NORMALIZATION.as_bytes()),
        ("output testdata/bidi.txt", BIDI.as_bytes()),
    ];
    for (name, bytes) in files {
        assert_eq!(
            blake3::hash(bytes).to_hex().as_str(),
            digest(name),
            "{name} が手で変わった（gen-unicode で作り直す）"
        );
    }
}

/// 全部の字の属性（種類・クラス・文字の種類・区切り・旗・分解・大文字）が、元のデータから作ったダイジェストと同じ。
#[test]
fn properties_of_every_char_match_the_digest() {
    let mut h = blake3::Hasher::new();
    let mut last = Vec::new();
    for c in '\0'..=char::MAX {
        let mut d = Vec::new();
        describe(c, &mut |b| d.extend_from_slice(b));
        if d != last {
            h.update(&u32::from(c).to_be_bytes());
            h.update(&d);
            last = d;
        }
    }
    assert_eq!(h.finalize().to_hex().as_str(), digest("properties"));
}

#[test]
fn official_grapheme_tests() {
    let mut n = 0;
    for l in GRAPHEMES.lines().filter(|l| !l.starts_with('#')) {
        let want: Vec<usize> = l
            .split('÷')
            .map(|c| c.split_ascii_whitespace().filter(|&x| x != "×").count())
            .filter(|&n| n != 0)
            .collect();
        assert_eq!(lens(&codes(&l.replace(['÷', '×'], " "))), want, "{l}");
        n += 1;
    }
    assert_eq!(n, 853);
}

#[test]
fn official_normalization_tests() {
    let mut n = 0;
    for l in NORMALIZATION.lines().filter(|l| !l.starts_with('#')) {
        let v: Vec<Vec<char>> = l.split(';').map(codes).collect();
        let [source, c, d, kc, kd] = &v[..] else { panic!("{l}") };
        for (from, want_c, want_d) in [(source, c, d), (c, c, d), (d, c, d), (kc, kc, kd), (kd, kc, kd)] {
            assert_eq!(form(from, true), *want_c, "{l}");
            assert_eq!(form(from, false), *want_d, "{l}");
        }
        n += 1;
    }
    assert!(n > 500, "{n}");
}

/// 段落の段と、字ごとの段。
fn bidi_of(text: &[char], base: Base) -> (u8, Vec<u8>) {
    let b = budget();
    let mut out = MVec::new(&b);
    let paragraph = levels(&b, text, base, &mut out).unwrap();
    (paragraph, out.as_slice().to_vec())
}

fn order_of(levels: &[u8]) -> Vec<u32> {
    let b = budget();
    let mut out = MVec::new(&b);
    visual_order(&b, levels, &mut out).unwrap();
    out.as_slice().to_vec()
}

#[test]
fn official_bidi_tests() {
    let mut n = 0;
    for l in BIDI.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = l.split(';').collect();
        let [text, base, paragraph, want, order] = f[..] else { panic!("{l}") };
        let base = [Base::Ltr, Base::Rtl, Base::Auto][base.parse::<usize>().unwrap()];
        let (got_paragraph, got) = bidi_of(&codes(text), base);
        assert!(paragraph.is_empty() || paragraph.parse() == Ok(got_paragraph), "{l}");
        // `x` は取り除く字
        let want: Vec<Option<u8>> = want.split(' ').map(|x| x.parse().ok()).collect();
        assert_eq!(got.len(), want.len(), "{l}");
        assert!(got.iter().zip(&want).all(|(g, w)| w.is_none_or(|w| w == *g)), "{l}：{got:?}");
        let order: Vec<u32> = order.split_ascii_whitespace().map(|x| x.parse().unwrap()).collect();
        let kept: Vec<u32> = order_of(&got).into_iter().filter(|&i| want[i as usize].is_some()).collect();
        assert_eq!(kept, order, "{l}");
        n += 1;
    }
    assert!(n > 900, "{n}");
}

/// 公式の試験にない決め（取り除く字の段・途中の段落の区切り・上限）と、規則ごとの例。大文字はヘブライ文字、
/// `0`〜`9` は数字のまま、決まった記号は制御の字。
#[test]
fn bidi_rules() {
    let text = |t: &str| -> Vec<char> {
        t.chars()
            .map(|c| match c {
                'A'..='Z' => char::from_u32(0x5d0 + u32::from(c) - 0x41).unwrap(),
                '«' => '\u{202b}', // RLE
                '‹' => '\u{202a}', // LRE
                '¤' => '\u{202e}', // RLO
                '»' => '\u{202c}', // PDF
                '<' => '\u{2067}', // RLI
                '>' => '\u{2066}', // LRI
                '?' => '\u{2068}', // FSI
                '=' => '\u{2069}', // PDI
                '~' => '\u{200d}', // ZWJ（BN）
                '^' => '\u{301}',  // NSM
                '¶' => '\u{2029}',
                c => c,
            })
            .collect()
    };
    let mut wrong = Vec::new();
    for (t, base, want) in [
        ("", Base::Auto, "0:"),
        ("", Base::Rtl, "1:"),
        ("ab 12", Base::Auto, "0:00000"),
        ("ab 12", Base::Rtl, "1:22222"),
        ("AB 12, c", Base::Auto, "1:11122112"),
        // P2：囲みの中は見ない。FSI は中の強い字で決まる（なければ左から右）
        ("<a=B", Base::Auto, "1:1411"),
        ("?A=a", Base::Auto, "0:0100"),
        ("?1=a", Base::Auto, "0:0200"),
        ("?>A=a=A", Base::Auto, "1:1252211"),
        // L1：終わりと区切りの前の空白
        ("aB ", Base::Rtl, "1:211"),
        ("Ab ", Base::Rtl, "1:121"),
        ("aB<c >", Base::Rtl, "1:211411"),
        ("a «B »", Base::Ltr, "0:000100"),
        ("aB «C ", Base::Ltr, "0:011110"),
        ("aB \tC ", Base::Ltr, "0:010010"),
        // `x` か `y` で改行した塊は、囲みで包んで渡す（行の端の約物が反対の端へ移らない）
        ("<AB !=<cd ,=", Base::Rtl, "1:133331144331"),
        // X9：取り除く字は、前の残る字の段、頭では次の残る字の段、それもなければ段落の段
        ("~A~b~", Base::Ltr, "0:11100"),
        ("«»~", Base::Rtl, "1:111"),
        ("«~A»b", Base::Ltr, "0:11110"),
        // N0：括弧の中の段落の向きの字・前の文脈・付いた記号・正準に同じ括弧・囲みをまたぐ対
        ("a(B)c", Base::Rtl, "1:21112"),
        ("A (b) c", Base::Ltr, "0:1000000"),
        ("A(b)^ C", Base::Rtl, "1:1121111"),
        ("a(<B=)C", Base::Rtl, "1:2113111"),
        ("A\u{2329}b\u{3009}", Base::Ltr, "0:1000"),
        // 上書きの中の記号は、括弧に付く記号とみない
        ("«a(b)»¤^»", Base::Ltr, "0:222222211"),
        // 途中の段落の区切りは、開いているものを全部閉じる
        ("a¤b¶c=d", Base::Ltr, "0:0010000"),
    ] {
        let (paragraph, got) = bidi_of(&text(t), base);
        let got = format!("{paragraph}:{}", got.iter().map(u8::to_string).collect::<String>());
        if got != want {
            wrong.push(format!("{t}：{got}（{want} のはず）"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // 深さの上限：62 回の RLE で段は 123、もう 1 回で 125、その先は変わらない。数字は 1 つ深くなる
    for (n, want) in [(62, 124), (63, 126), (64, 126), (1000, 126)] {
        let t = "«".repeat(n) + "1" + &"»".repeat(n) + "a";
        let got = bidi_of(&text(&t), Base::Ltr).1;
        assert_eq!((got[n], got[2 * n + 1]), (want, 0), "{n}");
    }
    // 括弧の積み上げ：63 個の入れ子までは対を使い、64 個では 1 つも使わない
    for (n, want) in [(63, 0), (64, 1)] {
        let t = "A".to_string() + &"(".repeat(n) + "bC" + &")".repeat(n) + "D";
        assert_eq!(bidi_of(&text(&t), Base::Ltr).1[n + 3], want, "{n}");
        // あふれる前に閉じた対も使わない（BD16 は空の一覧を返す）
        let t = "A(B)a".to_string() + &"(".repeat(n);
        assert_eq!(bidi_of(&text(&t), Base::Ltr).1[3], 1 - want, "{n}");
    }
}

#[test]
fn visual_orders() {
    for (levels, want) in [
        (&[][..], &[][..]),
        (&[0, 0, 0], &[0, 1, 2]),
        (&[1, 1, 1], &[2, 1, 0]),
        (&[0, 1, 1, 0], &[0, 2, 1, 3]),
        (&[1, 2, 2, 1], &[3, 1, 2, 0]),
        (&[0, 2, 1, 2, 0], &[0, 3, 2, 1, 4]),
        (&[2, 2, 3, 3, 2], &[0, 1, 3, 2, 4]),
        (&[3, 0, 3, 3], &[0, 1, 3, 2]),
        (&[5, 4, 2, 5, 5], &[0, 1, 2, 4, 3]),
        (&[1, 3, 2, 3, 1], &[4, 1, 2, 3, 0]),
    ] {
        assert_eq!(order_of(levels), want, "{levels:?}");
    }
}

/// 手間と確保が、どの長さでも `cost` の式の内（短い並びの、最小の容量や決まった分を含む）。
#[test]
fn bidi_within_estimates() {
    // 大きさが変わると、見積もりが変わる（D2）
    assert_eq!((size_of::<Bidi>(), RUN_BYTES, CHAR_BYTES, GROUP_BYTES), (1, 16, 12, 12));
    let scan = "(".repeat(MAX_BRACKETS) + &"]".repeat(200);
    let isolates = "\u{2067}\u{2069}\u{2068}a".repeat(60);
    let texts = [scan, "\u{2068}".repeat(200), isolates, "(".repeat(200), "\u{5d0}\u{202a}a\u{202c}".repeat(60)];
    for t in &texts {
        let t: Vec<char> = t.chars().collect();
        for n in (0..=20).chain([63, 64, 65, 200]) {
            for base in [Base::Ltr, Base::Auto] {
                let b = budget();
                let mut out = MVec::new(&b);
                levels(&b, &t[..n], base, &mut out).unwrap();
                let (work, bytes) = cost::bidi_levels(n as u64);
                assert!(b.work() <= work && b.peak() <= bytes, "{n}：{}・{} > {work}・{bytes}", b.work(), b.peak());
                let b2 = budget();
                let mut order = MVec::new(&b2);
                visual_order(&b2, out.as_slice(), &mut order).unwrap();
                let (work, bytes) = cost::bidi_order(n as u64);
                assert!(b2.work() <= work && b2.peak() <= bytes, "{n}：{}・{} > {work}・{bytes}", b2.work(), b2.peak());
            }
        }
    }
    // 段が行き来する並び
    let zigzag: Vec<u8> = (0..=255).chain((0..=255).rev()).cycle().take(2000).collect();
    for n in (0..=20).chain([255, 256, 257, 511, 512, 2000]) {
        let b = budget();
        let mut order = MVec::new(&b);
        visual_order(&b, &zigzag[..n], &mut order).unwrap();
        let (work, bytes) = cost::bidi_order(n as u64);
        assert!(b.work() <= work && b.peak() <= bytes, "{n}：{}・{} > {work}・{bytes}", b.work(), b.peak());
    }
}

/// 規則ごとの例。GB9c は 18.0.0 で、前の子音が要らなくなった（17 までは「つながりの記号・子音」だけでは切れた）。
#[test]
fn cluster_rules() {
    for (text, want) in [
        ("", &[][..]),
        ("ab", &[1, 1]),
        ("\r\n\n\r", &[2, 1, 1]),                                      // GB3〜GB5
        ("\n\u{301}", &[1, 1]),                                        // GB4：制御文字には付かない
        ("e\u{301}\u{323}x", &[3, 1]),                                 // GB9
        ("\u{1100}\u{1161}\u{11a8}\u{1100}", &[3, 1]),                 // GB6〜GB8
        ("\u{ac00}\u{11a8}\u{ac01}\u{1161}", &[2, 1, 1]),              // LVT の後ろの V は切れる
        ("\u{915}\u{903}\u{915}", &[2, 1]),                            // GB9a
        ("\u{600}1", &[2]),                                            // GB9b
        ("\u{915}\u{94d}\u{937}", &[3]),                               // GB9c
        ("\u{915}\u{94d}\u{200d}\u{937}", &[4]),                       // 間の ZWJ・結合の記号を飛ばす
        ("\u{94d}\u{937}", &[2]),                                      // 前の子音がなくても（18.0.0）
        ("a\u{94d}\u{937}", &[3]),                                     // 同じ
        ("\u{915}\u{200d}\u{937}", &[2, 1]),                           // つながりの記号がなければ切れる
        ("\u{915}\u{94d}\u{903}\u{937}", &[3, 1]),                     // 間に別の記号があれば切れる
        ("\u{1f468}\u{200d}\u{1f469}\u{200d}a", &[4, 1]),              // GB11
        ("\u{2764}\u{fe0f}\u{200d}\u{1f525}", &[4]),                   // GB11：間の異体字セレクタ
        ("a\u{200d}\u{1f468}", &[2, 1]),                               // 絵文字でない字の後ろ
        ("\u{1f468}\u{200d}\u{301}\u{1f468}", &[3, 1]),                // つなぎと絵文字の間に記号
        ("\u{1f468}\u{200d}\u{200d}\u{1f468}", &[3, 1]),               // ZWJ が 2 つ
        ("\u{1f468}\u{1f3fd}", &[2]),                                  // 肌の色は Extend
        ("\u{1f1ef}\u{1f1f5}\u{1f1fa}\u{1f1f8}\u{1f1ef}", &[2, 2, 1]), // GB12・GB13
        ("\u{1f1ef}a\u{1f1f5}\u{1f1fa}", &[1, 1, 2]),
        ("\u{1f1ef}\u{200d}\u{1f1f5}\u{1f1fa}", &[2, 2]), // 間に ZWJ があれば数え直す
    ] {
        assert_eq!(lens(&s(text)), want, "{text:?}");
    }
}

/// `out` に前からあるものは変えず、番号は渡した字の頭から。
#[test]
fn appends_after_what_is_there() {
    let b = budget();
    let mut out = MVec::new(&b);
    clusters(&b, "ab".chars(), &mut out).unwrap();
    clusters(&b, "e\u{301}".chars(), &mut out).unwrap();
    let c = |start, end| Cluster { start, end };
    assert_eq!(out.as_slice(), &[c(0, 1), c(1, 2), c(0, 2)]);
    let mut out = MVec::new(&b);
    out.push('e').unwrap();
    nfc(&b, "\u{301}o\u{308}".chars(), &mut out).unwrap();
    nfd(&b, "\u{f6}".chars(), &mut out).unwrap();
    assert_eq!(out.as_slice(), s("e\u{301}\u{f6}o\u{308}"));
}

#[test]
fn decomposition_and_composition() {
    let all = |c: char| decompose(c).as_slice().to_vec();
    assert_eq!(decompose_step('a'), None);
    assert_eq!(decompose_step('\u{e9}'), Some(('e', Some('\u{301}'))));
    assert_eq!(decompose_step('\u{212b}'), Some(('\u{c5}', None))); // 1 字への分解
    assert_eq!(all('\u{212b}'), s("A\u{30a}"));
    assert_eq!(all('\u{1ed9}'), s("o\u{323}\u{302}"));
    assert_eq!(all('\u{1f82}'), s("\u{3b1}\u{313}\u{300}\u{345}")); // いちばん長い 4 字
    // ハングル：LVT は LV と T に、LV は L と V に。端の字
    assert_eq!(decompose_step('\u{d7a3}'), Some(('\u{d788}', Some('\u{11c2}'))));
    assert_eq!(decompose_step('\u{ac00}'), Some(('\u{1100}', Some('\u{1161}'))));
    assert_eq!(decompose_step('\u{d7a4}'), None);
    assert_eq!(all('\u{d7a3}'), s("\u{1112}\u{1175}\u{11c2}"));
    assert_eq!(compose('\u{1112}', '\u{1175}'), Some('\u{d788}'));
    assert_eq!(compose('\u{d788}', '\u{11c2}'), Some('\u{d7a3}'));
    assert_eq!(compose('\u{ac00}', '\u{11a7}'), None); // T の 1 つ前は、終わりの子音でない
    assert_eq!(compose('\u{ac00}', '\u{11c3}'), None);
    assert_eq!(compose('\u{ac01}', '\u{11a8}'), None);
    assert_eq!(compose('\u{1113}', '\u{1161}'), None);
    assert_eq!(compose('\u{1100}', '\u{1176}'), None);
    // 合成の除外：載っているもの・1 字への分解・クラスが 0 でない字の絡むもの
    assert_eq!(compose('\u{915}', '\u{93c}'), None);
    assert_eq!(all('\u{958}'), s("\u{915}\u{93c}"));
    assert_eq!(compose('\u{308}', '\u{301}'), None);
    assert_eq!(form(&s("\u{212b}"), true), s("\u{c5}"));
    // 2 つ目もクラス 0 の字
    assert_eq!(compose('\u{9c7}', '\u{9be}'), Some('\u{9cb}'));
    assert_eq!(form(&s("\u{9c7}\u{300}\u{9be}"), true), s("\u{9c7}\u{300}\u{9be}"));
    // 遮る字：同じクラスは遮り、小さいクラスは遮らない
    assert_eq!(form(&s("a\u{323}\u{301}"), true), s("\u{1ea1}\u{301}"));
    assert_eq!(form(&s("a\u{334}\u{301}"), true), s("\u{e1}\u{334}"));
    assert_eq!(form(&s("a\u{305}\u{301}"), true), s("a\u{305}\u{301}"));
    assert_eq!(form(&s("a\u{34f}\u{301}"), true), s("a\u{34f}\u{301}")); // クラス 0 の結合の記号
    assert_eq!(form(&s("\u{301}a"), true), s("\u{301}a")); // 頭の記号に相手はない
    assert_eq!(form(&s("\u{16d63}\u{16d67}\u{16d67}"), true), s("\u{16d6a}")); // 続けて合成
}

/// 1 段の分解と合成は、除外の字を除いて逆の写し。分解の長さと、その先の字は上限の内。
#[test]
fn decomposition_round_trips() {
    let (mut pairs, mut longest) = (0, 0);
    for c in '\0'..=char::MAX {
        let all = decompose(c);
        longest = longest.max(all.as_slice().len());
        assert!(all.as_slice().iter().all(|&d| decompose_step(d).is_none()), "{c:?}");
        if let Some((a, Some(b))) = decompose_step(c) {
            assert_eq!(decompose_step(b), None, "{c:?}");
            if let Some(x) = compose(a, b) {
                assert_eq!(x, c);
                pairs += 1;
            }
        }
    }
    assert_eq!(longest, MAX_DECOMPOSED);
    assert_eq!(pairs, 961 + 11172);
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Marked {
    ccc: u8,
    id: u32,
}

impl Plain for Marked {}

/// 並べ替えは、クラス 0 の字を境に、続く並びの中だけで安定（差し込みと併合の境の長さも）。手間と確保は見積もりの内。
#[test]
fn canonical_order_is_stable_within_runs() {
    let classes = [230u8, 220, 230, 1, 9, 220, 7, 202, 230, 1];
    for run in [0usize, 1, 2, 7, 8, 9, 10, 100, 3000] {
        for tail in [0usize, 3] {
            let mut v: Vec<Marked> = Vec::new();
            for _ in 0..3 {
                v.push(Marked { ccc: 0, id: 0 });
                v.extend((0..run).map(|i| Marked { ccc: classes[(i * 7 + i / 10) % classes.len()], id: 0 }));
            }
            v.extend((0..tail).map(|_| Marked { ccc: 0, id: 0 }));
            for (i, m) in v.iter_mut().enumerate() {
                m.id = i as u32;
            }
            let mut want = v.clone();
            for part in want.split_mut(|m| m.ccc == 0) {
                part.sort_by_key(|m| m.ccc);
            }
            let b = budget();
            canonical_order(&b, &mut v, |m| m.ccc).unwrap();
            assert_eq!(v, want, "{run}");
            let (work, bytes) = cost::unicode_order(v.len() as u64, size_of::<Marked>() as u64);
            assert!(b.work() <= work && b.peak() <= bytes, "{run}：{} > {work}・{} > {bytes}", b.work(), b.peak());
            assert_eq!(b.bytes(), 0);
        }
    }
}

/// 手間を払う塊の境の前後で、逆順が 1 か所だけの並びも並べる（塊をまたいでも、前の字のクラスを覚えている）。
#[test]
fn canonical_order_across_chunks() {
    let chunk = chunk_len(cost::UNICODE_ORDER);
    for at in [chunk - 1, chunk, chunk + 1, 2 * chunk] {
        for n in [at + 1, at + 5] {
            let mut v: Vec<Marked> = (0..n).map(|i| Marked { ccc: 230, id: i as u32 }).collect();
            v[at].ccc = 220;
            let mut want = v.clone();
            want.sort_by_key(|m| m.ccc);
            canonical_order(&budget(), &mut v, |m| m.ccc).unwrap();
            assert_eq!(v, want, "{at} 番目だけが逆順の {n} 個");
        }
    }
}

/// 長い並びも 2 乗にならない：クラスを見る回数は、比べる手間を払った分の内（払わずに回る差し込みを、長い並びに使わない）。
#[test]
fn canonical_order_does_not_go_quadratic() {
    for n in [8usize, 9, 1000, 20_000] {
        let mut v: Vec<Marked> = (0..n).map(|i| Marked { ccc: 240 - (i * 239 / n) as u8, id: i as u32 }).collect();
        let looked = core::cell::Cell::new(0u64);
        let b = budget();
        canonical_order(&b, &mut v, |m| {
            looked.set(looked.get() + 1);
            m.ccc
        })
        .unwrap();
        assert!(v.windows(2).all(|w| (w[0].ccc, w[0].id) < (w[1].ccc, w[1].id)));
        assert!(looked.get() <= b.work(), "{n} 個：クラスを {} 回見て、払いは {}", looked.get(), b.work());
    }
}

/// どの長さ・どの並びでも、払う手間と確保の山は `cost` の式の内（空の入れ物の伸ばしの段差を全部通る）。長さに比例する。
#[test]
fn work_stays_within_the_formulas() {
    let patterns: [&[char]; 6] = [
        &['a'],
        &['\u{1f82}'],
        &['\u{301}', '\u{323}'],
        &[
            'a', '\u{301}', '\u{323}', '\u{327}', '\u{301}', '\u{334}', '\u{301}', '\u{323}', '\u{1}', '\u{345}',
            '\u{300}',
        ],
        &['\u{ac01}'],
        &['\u{1100}', '\u{1161}', '\u{11a8}'],
    ];
    for p in patterns {
        for n in (0..70).chain([127, 128, 129, 1000, 4096, 4097, 50_000]) {
            let text: Vec<char> = p.iter().copied().cycle().take(n).collect();
            let b = budget();
            let mut out = MVec::new(&b);
            clusters(&b, text.iter().copied(), &mut out).unwrap();
            let (work, bytes) = cost::unicode_clusters(n as u64);
            assert!(b.work() <= work && b.peak() <= bytes, "{p:?} × {n}");
            for composed in [false, true] {
                let b = budget();
                let mut out = MVec::new(&b);
                let chars = text.iter().copied();
                if composed { nfc(&b, chars, &mut out) } else { nfd(&b, chars, &mut out) }.unwrap();
                let (work, bytes) = cost::unicode_normalize(n as u64);
                assert!(b.work() <= work && b.peak() <= bytes, "{p:?} × {n}：{} {work}", b.work());
            }
        }
    }
    let per = |n: u64| cost::unicode_normalize(n).0 / n;
    assert!(per(1 << 24) < 2 * per(1 << 10), "手間が長さに比例しない");
}

/// 手間が足りなければ、属性を引く前に断る（終わらない並びでも止まる）。
#[test]
fn refuses_when_the_budget_runs_out() {
    let b = Budget::new(Stage::Build, 1000, 1 << 20, &Never);
    let mut read = 0usize;
    let mut out = MVec::new(&b);
    let endless = core::iter::repeat('a').inspect(|_| read += 1);
    assert!(matches!(clusters(&b, endless, &mut out), Err(Error::Limit(_))));
    assert!(read as u64 <= 1000 / cost::UNICODE_CLUSTER + 1, "{read}");
}

#[test]
fn uppercase() {
    let root = |c: char| upper(c, CaseLang::Root).as_slice().to_vec();
    assert_eq!(root('a'), ['A']);
    assert_eq!(root('i'), ['I']);
    assert_eq!(root('A'), ['A']);
    assert_eq!(root('1'), ['1']);
    assert_eq!(root('\u{df}'), ['S', 'S']);
    assert_eq!(root('\u{fb03}'), ['F', 'F', 'I']); // 合字の ffi
    assert_eq!(root('\u{1f80}'), ['\u{1f08}', '\u{399}']);
    assert_eq!(root('\u{1c6}'), ['\u{1c4}']); // 見出しの字でなく、大文字
    assert_eq!(root('\u{131}'), ['I']);
    assert_eq!(root('\u{10d0}'), ['\u{1c90}']); // グルジア文字
    assert_eq!(root('\u{3c2}'), ['\u{3a3}']);
    // 元の並びのまま 1 字ずつ：イオタの後ろの記号は、大文字の Ι に付く（Chrome と同じ）
    let each = |text: &str| text.chars().flat_map(root).collect::<String>();
    assert_eq!(each("\u{1f80}\u{304}"), "\u{1f08}\u{399}\u{304}");
    assert_eq!(each("\u{3b1}\u{345}\u{301}"), "\u{391}\u{399}\u{301}");
    let turkic = |c: char| upper(c, CaseLang::Turkic).as_slice().to_vec();
    assert_eq!(turkic('i'), ['\u{130}']);
    assert_eq!(turkic('\u{131}'), ['I']);
    assert_eq!(turkic('a'), ['A']);
    assert!(upper('a', CaseLang::Root).changed('a') && !upper('A', CaseLang::Root).changed('A'));
    let mut longest = 0;
    for c in '\0'..=char::MAX {
        for lang in [CaseLang::Root, CaseLang::Turkic] {
            let u = upper(c, lang);
            longest = longest.max(u.as_slice().len());
            assert!(!u.as_slice().is_empty() && u.as_slice().iter().all(|&x| !upper(x, lang).changed(x)), "{c:?}");
        }
    }
    assert_eq!(longest, MAX_UPPER);
}

#[test]
fn lowercase() {
    let root = |c: char| lower(c, CaseLang::Root).as_slice().to_vec();
    assert_eq!(root('A'), ['a']);
    assert_eq!(root('a'), ['a']);
    assert_eq!(root('I'), ['i']);
    assert_eq!(root('\u{130}'), ['i', '\u{307}']); // 点のある İ
    assert_eq!(root('\u{3a3}'), ['\u{3c3}']); // 語の終わりの ς は、並びを見る呼び手が決める
    assert_eq!(root('\u{1e9e}'), ['\u{df}']);
    assert_eq!(root('\u{1c5}'), ['\u{1c6}']);
    assert_eq!(root('\u{1f88}'), ['\u{1f80}']);
    let turkic = |c: char| lower(c, CaseLang::Turkic).as_slice().to_vec();
    assert_eq!(turkic('I'), ['\u{131}']);
    assert_eq!(turkic('\u{130}'), ['i']);
    assert_eq!(turkic('A'), ['a']);
    for c in '\0'..=char::MAX {
        for lang in [CaseLang::Root, CaseLang::Turkic] {
            let l = lower(c, lang);
            // 小文字にしたものを、もう 1 度小文字にしても変わらない（トルコ語の `I` は ı）
            assert!(!l.as_slice().is_empty() && l.as_slice().iter().all(|&x| !lower(x, lang).changed(x)), "{c:?}");
        }
    }
}

#[test]
fn titlecase() {
    let root = |c: char| title(c, CaseLang::Root).as_slice().to_vec();
    assert_eq!(root('a'), ['A']);
    assert_eq!(root('A'), ['A']);
    assert_eq!(root('\u{df}'), ['S', 's']);
    assert_eq!(root('\u{fb03}'), ['F', 'f', 'i']);
    assert_eq!(root('\u{1c6}'), ['\u{1c5}']); // 大文字でなく見出しの字
    assert_eq!(root('\u{1c4}'), ['\u{1c5}']);
    assert_eq!(root('\u{1f80}'), ['\u{1f88}']);
    assert_eq!(root('\u{149}'), ['\u{2bc}', 'N']);
    assert_eq!(root('\u{10d0}'), ['\u{10d0}']); // グルジア文字は語頭でも変えない
    assert_eq!(title('i', CaseLang::Turkic).as_slice(), ['\u{130}']);
    assert_eq!(title('b', CaseLang::Turkic).as_slice(), ['B']);
    for c in '\0'..=char::MAX {
        let t = title(c, CaseLang::Root);
        // 見出しにしても大文字にしても、大文字にすれば同じ
        let up = |s: &[char]| s.iter().flat_map(|&x| upper(x, CaseLang::Root).as_slice().to_vec()).collect::<Vec<_>>();
        assert_eq!(up(t.as_slice()), up(&[c]), "{c:?}");
    }
}

#[test]
fn case_languages() {
    for lang in ["tr", "TR", "tr-TR", "az", "Az_Latn", "az-"] {
        assert_eq!(CaseLang::of(lang.as_bytes()), CaseLang::Turkic, "{lang}");
    }
    for lang in ["", "t", "en", "tra", "trk-TR", "lt", "x-tr", " tr", "tr "] {
        assert_eq!(CaseLang::of(lang.as_bytes()), CaseLang::Root, "{lang}");
    }
}

#[test]
fn properties() {
    // 表の番号の約束：列挙の並びと、決まった 3 つの文字の種類
    for (i, (c, _)) in super::CATEGORIES.iter().enumerate() {
        assert_eq!(*c as usize, i);
    }
    assert!(super::BREAKS.iter().enumerate().all(|(i, b)| *b as usize == i));
    assert!(super::CONJUNCTS.iter().enumerate().all(|(i, c)| *c as usize == i));
    let tags = [Script::COMMON, Script::INHERITED, Script::UNKNOWN].map(Script::tag);
    assert_eq!(tags, [*b"Zyyy", *b"Zinh", *b"Zzzz"]);

    let script = |c: char| props(c).script().tag();
    let scripts =
        |c: char| props(c).scripts().map(|s| String::from_utf8(s.tag().to_vec()).unwrap()).collect::<Vec<_>>();
    assert_eq!(script('a'), *b"Latn");
    assert_eq!(script('漢'), *b"Hani");
    assert_eq!(script('あ'), *b"Hira");
    assert_eq!(props('1').script(), Script::COMMON);
    assert_eq!(props('\u{301}').script(), Script::INHERITED);
    assert_eq!(props('\u{378}').script(), Script::UNKNOWN);
    assert_eq!(scripts('a'), ["Latn"]);
    assert_eq!(scripts('1'), ["Zyyy"]);
    assert_eq!(scripts('ー'), ["Hira", "Kana"]);
    assert!(scripts('。').contains(&"Hani".to_string()) && scripts('。').contains(&"Kana".to_string()));

    assert_eq!(props('A').category(), Category::Lu);
    assert_eq!(props('\u{301}').category(), Category::Mn);
    assert_eq!(props('\u{e000}').category(), Category::Co);
    assert_eq!(props('\u{378}').category(), Category::Cn);
    assert_eq!(props(char::MAX).category(), Category::Cn);
    assert!(Category::Mc.is_mark() && Category::Me.is_mark() && Category::Mn.is_mark() && !Category::Lo.is_mark());
    assert_eq!((props('\u{301}').ccc(), props('\u{3099}').ccc(), props('a').ccc()), (230, 8, 0));
    // クラスが 0 でない字は結合の記号だけ、割り当てのない字の文字の種類はわからない。文字の種類の数の上限
    let mut most = 0;
    for c in '\0'..=char::MAX {
        let p = props(c);
        assert!(p.ccc() == 0 || p.category().is_mark(), "{c:?}");
        assert!(p.category() != Category::Cn || p.script() == Script::UNKNOWN, "{c:?}");
        most = most.max(p.scripts().count());
    }
    assert_eq!(most, MAX_SCRIPTS);

    for (c, ignorable) in [('\u{200d}', true), ('\u{fe0f}', true), ('\u{ad}', true), ('\u{e0100}', true), (' ', false)]
    {
        assert_eq!(props(c).ignorable(), ignorable, "{c:?}");
    }
    // 右から左：ヘブライ・アラビアの字と数字・向きを変える字・割り当てのない右から左の範囲
    for c in ['\u{5d0}', '\u{627}', '\u{661}', '\u{200f}', '\u{202e}', '\u{202b}', '\u{2067}', '\u{7bf}', '\u{10fff}'] {
        assert!(props(c).rtl(), "{c:?}");
    }
    for c in ['a', '1', ' ', '(', '\u{301}', '漢', '\u{200e}', '\u{202a}', '\u{2066}', '\u{2068}', '\u{6f1}'] {
        assert!(!props(c).rtl(), "{c:?}");
    }
    // 双方向・鏡・対の括弧・接続・縦書きの向き
    assert!(super::BIDIS.iter().enumerate().all(|(i, b)| *b as usize == i));
    assert!(super::JOININGS.iter().enumerate().all(|(i, j)| *j as usize == i));
    assert!(super::VERTICALS.iter().enumerate().all(|(i, v)| *v as usize == i));
    let mut brackets = [0; 2];
    for c in '\0'..=char::MAX {
        let p = props(c);
        if let Some(open) = p.bracket() {
            // 鏡の字は互いに相手を指し、反対の向きの括弧
            let m = mirror(c).unwrap();
            assert!(mirror(m) == Some(c) && props(m).bracket() == Some(!open), "{c:?}");
            brackets[usize::from(open)] += 1;
        }
        if matches!(p.joining(), Joining::Transparent) {
            assert!(matches!(p.category(), Category::Mn | Category::Me | Category::Cf | Category::Lm), "{c:?}");
        }
    }
    // BidiBrackets.txt の頭の決めで導いた 65 組（ファイルそのものとは照らしていない）
    assert_eq!(brackets, [65, 65]);
    assert_eq!((mirror('('), mirror('»'), mirror('a'), mirror('∑')), (Some(')'), Some('«'), None, None));
    assert_eq!((props('<').bracket(), props('「').bracket(), props('﴾').bracket()), (None, Some(true), None));
    assert_eq!((props('\u{61c}').bidi(), props('€').bidi(), props('\u{7ff}').bidi()), (Bidi::Al, Bidi::Et, Bidi::R));
    let joining =
        ['\u{628}', '\u{627}', '\u{640}', '\u{64b}', '\u{710}', '\u{715}', '\u{717}', '\u{a872}', 'a', '\u{200c}'];
    assert_eq!(
        joining.map(|c| props(c).joining()),
        [
            Joining::Dual,
            Joining::Right,
            Joining::Causing,
            Joining::Transparent,
            Joining::Alaph,
            Joining::DalathRish,
            Joining::Right,
            Joining::Left,
            Joining::None,
            Joining::None
        ]
    );
    assert_eq!(props('\u{200d}').joining(), Joining::Causing);
    assert_eq!(
        ['a', '漢', 'ー', '。', '（', '℃'].map(|c| props(c).vertical()),
        [
            Vertical::Rotated,
            Vertical::Upright,
            Vertical::ReplacedOrRotated,
            Vertical::ReplacedOrUpright,
            Vertical::ReplacedOrRotated,
            Vertical::Upright
        ]
    );
    assert!(props('\u{1f600}').pictographic() && props('\u{a9}').pictographic() && !props('1').pictographic());
    assert_eq!(props('\u{1f1ef}').grapheme_break(), Break::RegionalIndicator);
    assert_eq!(props('\u{94d}').conjunct(), Conjunct::Linker);
}

/// 手間の係数の目安（1 単位 ≈ 1 ns）：1 字あたりの時間と、払った手間。いちばん重い並びで測る。
#[test]
#[ignore = "手で回す：cargo test -p sumie --release --lib -- --ignored unicode::tests::calibrate --nocapture"]
fn calibrate() {
    use std::hint::black_box;
    use std::time::Instant;
    const N: usize = 1 << 16;
    let fill = |p: &[char]| -> Vec<char> { p.iter().copied().cycle().take(N).collect() };
    // 表の広い範囲をとびとびに引く（覚えの外れを含む）
    let wide: Vec<char> = (0..N as u32).filter_map(|i| char::from_u32(i.wrapping_mul(0x9e37) % 0x3_0000)).collect();
    let decomposing: Vec<char> =
        ('\0'..=char::MAX).filter(|&c| decompose_step(c).is_some_and(|d| d.1.is_some())).collect();
    let texts: [(&str, Vec<char>); 7] = [
        ("英字", fill(&['a', 'b', ' '])),
        ("とびとび", wide),
        ("4 字に分かれる字", fill(&['\u{1f82}'])),
        ("分解する字のすべて", fill(&decomposing)),
        ("結合の記号の長い並び", fill(&['\u{301}', '\u{323}', '\u{327}', '\u{334}', '\u{345}'])),
        ("短い逆順の並び", fill(&['a', '\u{301}', '\u{323}', '\u{327}', '\u{334}'])),
        ("ハングル", fill(&['\u{ac01}', '\u{d7a3}'])),
    ];
    let time = |f: &dyn Fn() -> u64| {
        let mut best = (f64::MAX, 0);
        for _ in 0..15 {
            let t = Instant::now();
            let work = f();
            best = (best.0.min(t.elapsed().as_nanos() as f64), work);
        }
        format!("{:6.1} ns（払い {:5.1}）", best.0 / N as f64, best.1 as f64 / N as f64)
    };
    let each = |text: &[char], per: u64, f: &dyn Fn(char) -> usize| {
        time(&|| {
            black_box(text.iter().map(|&c| f(c)).sum::<usize>());
            per * text.len() as u64
        })
    };
    for (name, text) in &texts {
        println!("{name}");
        println!("  属性    {}", each(text, cost::UNICODE_PROPS, &|c| usize::from(props(c).ccc())));
        println!("  分解    {}", each(text, cost::UNICODE_DECOMPOSE, &|c| decompose(c).as_slice().len()));
        println!("  大文字  {}", each(text, cost::UNICODE_UPPER, &|c| upper(c, CaseLang::Turkic).as_slice().len()));
        let pairs: Vec<(char, char)> = text
            .iter()
            .map(|&c| match decompose_step(c) {
                Some((a, Some(b))) => (a, b),
                _ => (c, '\u{301}'),
            })
            .collect();
        println!(
            "  合成    {}",
            time(&|| {
                black_box(pairs.iter().filter(|p| compose(p.0, p.1).is_some()).count());
                cost::UNICODE_COMPOSE * N as u64
            })
        );
        println!(
            "  区切り  {}",
            time(&|| {
                let b = budget();
                let mut out = MVec::new(&b);
                clusters(&b, text.iter().copied(), &mut out).unwrap();
                black_box(out.len());
                b.work()
            })
        );
        for (form, composed) in [("NFD", false), ("NFC", true)] {
            println!(
                "  {form}     {}",
                time(&|| {
                    let b = budget();
                    let mut out = MVec::new(&b);
                    let chars = text.iter().copied();
                    if composed { nfc(&b, chars, &mut out) } else { nfd(&b, chars, &mut out) }.unwrap();
                    black_box(out.len());
                    b.work()
                })
            );
        }
    }
}

/// 段と順の計算が、どの処理でも 1 字ずつ払っている：並びごとの 1 字あたりの手間（10 倍）が変わらない（係数を変えたら数を書き直す）。
#[test]
fn bidi_pays_for_every_step() {
    let scan = format!("\u{2067}{}{}\u{2069}", "(".repeat(63), "]".repeat(959));
    let mut got = Vec::new();
    for t in ["a", " ", "%", "\u{301}", "\u{202b}", "\u{2068}", "\u{2067}\u{2069}", "\u{202b}a\u{202c}b", "(a)", &scan]
    {
        let pays = |n: usize| {
            let text: Vec<char> = t.chars().cycle().take(n).collect();
            let (b, b2) = (budget(), budget());
            let (mut found, mut order) = (MVec::new(&b), MVec::new(&b2));
            levels(&b, &text, Base::Ltr, &mut found).unwrap();
            visual_order(&b2, found.as_slice(), &mut order).unwrap();
            [b.work(), b2.work()]
        };
        let (one, two) = (pays(1 << 14), pays(1 << 15));
        got.push([0, 1].map(|k| ((two[k] - one[k]) * 10) >> 14));
    }
    assert_eq!(
        got,
        [
            [660, 125],
            [660, 125],
            [660, 125],
            [660, 125],
            [290, 125],
            [713, 125],
            [685, 125],
            [560, 137],
            [743, 125],
            [1266, 125]
        ]
    );
}

/// 前に使った並びを渡しても、新しい並びに書いたのと同じ段と順になり、見積もりを超えない。
#[test]
fn bidi_reuses_the_output() {
    let within = |b: &Budget<'_>, (work, bytes, peak): (u64, u64, u64), est: (u64, u64), what: &str| {
        assert!(
            b.work() - work <= est.0 && b.peak() <= peak.max(bytes + est.1),
            "{what}：{} {}",
            b.peak(),
            bytes + est.1
        );
    };
    // 段がいろいろに分かれる文と、確保が見積もりに届く文（どの字も段の区切りを作りうる）
    let texts = ["\u{2067}a1(\u{5d0})\u{2069}% ", "\u{2068}"];
    for (n, t) in [0usize, 1, 2, 5, 64, 1000, 3000].into_iter().flat_map(|n| texts.map(|t| (n, t))) {
        for before in [0, n / 2, n.saturating_sub(1), n, 2 * n + 1] {
            let text: Vec<char> = t.chars().cycle().take(n.max(before)).collect();
            let (b, b2) = (budget(), budget());
            let (mut found, mut order) = (MVec::new(&b), MVec::new(&b2));
            for len in [before, n] {
                let fresh = bidi_of(&text[..len], Base::Auto);
                let was = (b.work(), b.bytes(), b.peak());
                let paragraph = levels(&b, &text[..len], Base::Auto, &mut found).unwrap();
                within(&b, was, cost::bidi_levels(len as u64), &format!("段 {before} → {n}"));
                assert_eq!((paragraph, found.as_slice().to_vec()), fresh, "{before} → {n}");
                let was = (b2.work(), b2.bytes(), b2.peak());
                visual_order(&b2, found.as_slice(), &mut order).unwrap();
                within(&b2, was, cost::bidi_order(len as u64), &format!("順 {before} → {n}"));
                assert_eq!(order.as_slice(), order_of(found.as_slice()), "{before} → {n}");
            }
        }
    }
}

/// 双方向の手間の係数の目安（1 単位 ≈ 1 ns）：いちばん重い並びごとの、1 字あたりの時間と払った手間。
#[test]
#[ignore = "手で回す：cargo test -p sumie --release --lib -- --ignored unicode::tests::calibrate_bidi --nocapture"]
fn calibrate_bidi() {
    use std::hint::black_box;
    use std::time::Instant;
    const N: usize = 1 << 16;
    let time = |f: &dyn Fn() -> u64| {
        let mut best = (f64::MAX, 0);
        for _ in 0..15 {
            let t = Instant::now();
            let work = f();
            best = (best.0.min(t.elapsed().as_nanos() as f64), work);
        }
        format!("{:6.1} ns（払い {:5.1}）", best.0 / N as f64, best.1 as f64 / N as f64)
    };
    let scan: String = "(".repeat(MAX_BRACKETS) + &"]".repeat(N);
    let dive: String = "\u{2067}".repeat(62) + "a" + &"\u{2069}".repeat(62);
    for (name, t) in [
        ("英字", "ab "),
        ("ヘブライ文字", "\u{5d0}\u{5d1} "),
        ("アラビア文字と数字", "\u{627}1,2% (\u{661}) "),
        ("囲みの始めだけ", "\u{2068}"),
        ("囲みの始めと終わり", "\u{2067}\u{2069}"),
        ("1 字ごとの段", "\u{202b}a\u{202c}b"),
        ("深い囲み", &dive),
        ("括弧の対", "(a\u{5d0})"),
        ("合わない閉じる括弧", &scan),
        ("結合の記号", "\u{301}"),
        ("離れた囲みのつながり", &("\u{2067}".to_string() + &"\u{202b}a\u{202c}b".repeat(16) + "\u{2069}")),
        ("深い囲みと段落の区切り", &("\u{2067}".repeat(62) + "\u{2029}")),
    ] {
        let text: Vec<char> = t.chars().cycle().take(N).collect();
        let level = bidi_of(&text, Base::Rtl).1;
        println!(
            "{name}\n  段  {}\n  順  {}",
            time(&|| {
                let b = budget();
                let mut out = MVec::new(&b);
                levels(&b, &text, Base::Rtl, &mut out).unwrap();
                black_box(out.len());
                b.work()
            }),
            time(&|| {
                let b = budget();
                let mut out = MVec::new(&b);
                visual_order(&b, &level, &mut out).unwrap();
                black_box(out.len());
                b.work()
            })
        );
    }
    // 印を読む間（約束は 131 µs まで）：同じ種類が長く続く文。読む番号ごとの、何度か回した最小の、最大
    struct Clock(std::sync::Mutex<Vec<Instant>>);
    impl crate::cancel::Cancel for Clock {
        fn cancelled(&self) -> bool {
            self.0.lock().unwrap().push(Instant::now());
            false
        }
    }
    let far = "\u{2067}".to_string() + &"\u{202b}a\u{202c}b".repeat(16) + "\u{2069}";
    // 離れ方のばらばらなつながり（1〜128 回。決まった種の掛け算で散らす）
    let gap = |k: u32| "\u{202b}a\u{202c}b".repeat((k.wrapping_mul(0x9e37_79b1) >> 25) as usize + 1);
    let uneven: String = (0..500).map(|k| format!("\u{2067}{}\u{2069}", gap(k))).collect();
    for c in ["a", "!", " ", "%", "\u{301}", "\u{2068}", "\u{200d}", &far, &uneven] {
        let text: Vec<char> = c.chars().cycle().take(4_000_000).chain(['a']).collect();
        let mut gaps: Vec<f64> = Vec::new();
        for _ in 0..7 {
            let clock = Clock(std::sync::Mutex::new(vec![Instant::now()]));
            let b = Budget::new(Stage::Build, u64::MAX, u64::MAX, &clock);
            let (mut found, mut order) = (MVec::new(&b), MVec::new(&b));
            levels(&b, &text, Base::Ltr, &mut found).unwrap();
            visual_order(&b, found.as_slice(), &mut order).unwrap();
            let at = clock.0.lock().unwrap();
            let now: Vec<f64> = at.windows(2).map(|w| (w[1] - w[0]).as_nanos() as f64 / 1e3).collect();
            gaps = if gaps.is_empty() { now } else { gaps.iter().zip(now).map(|(a, b)| a.min(b)).collect() };
        }
        let c: String = c.chars().take(9).collect();
        println!("{c:?} × 400 万：印を読む間 {:.0} µs まで", gaps.iter().copied().fold(0.0, f64::max));
    }
}
