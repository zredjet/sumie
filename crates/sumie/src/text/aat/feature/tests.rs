//! feature の求め方の試験。期待値は HarfBuzz 15.2.0 の出力。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::aat::{Chain, feat, letters, lookup, ltag, morx};

use super::{NAMES, has_small_caps, wanted};
use crate::cost;
use crate::fuzzing::AatInput;
use crate::text::aat::tests::{ALL, budget, shape};

#[test]
fn names_are_sorted() {
    assert!(NAMES.windows(2).all(|w| w[0].0 < w[1].0));
}

/// 旗 k が立つと、k 番目の字（字形 k+1）が字形 k+11 になる書体で、立った旗の番号を並べる。
fn flags(default: u32, rows: &[(u16, u16, u32, u32)], kinds: &[(u16, u16)], features: &[(&[u8; 4], u32)]) -> String {
    flags_in(default, rows, kinds, features, "", None)
}

fn flags_in(
    default: u32,
    rows: &[(u16, u16, u32, u32)],
    kinds: &[(u16, u16)],
    features: &[(&[u8; 4], u32)],
    lang: &str,
    ltag: Option<&[u8]>,
) -> String {
    let subtables = (0..8u16).map(|k| (4, 1 << k, lookup(6, &[(k + 1, u32::from(k) + 11)], 2, ALL))).collect();
    let feat = feat(&kinds.iter().map(|k| (k.0, k.1, vec![0, 1])).collect::<Vec<_>>());
    let morx = morx(&[Chain { default, features: rows.to_vec(), subtables }]);
    let font = letters(ALL).table(b"feat", feat).table(b"morx", morx);
    let font = if let Some(d) = ltag { font.table(b"ltag", d.to_vec()) } else { font }.build();
    let features: Vec<([u8; 4], u32)> = features.iter().map(|f| (*f.0, f.1)).collect();
    let input = AatInput { text: "ABCDEFGH", features: &features, lang, ..AatInput::default() };
    let (_, glyphs) = shape(font, &input);
    glyphs.iter().enumerate().filter(|g| g.1.glyph > 10).map(|g| g.0.to_string()).collect()
}

const KEEP: u32 = !0;
/// `feat` の旗：この種類の設定は 1 つしか選べない
const ONE: u16 = 0x8000;

/// 鎖の行は、求めた順でなく、ファイルの順に当てる。
#[test]
fn rows_apply_in_file_order() {
    let kinds = [(1, 0)];
    assert_eq!(flags(3, &[], &kinds, &[]), "01");
    let (add, clear) = ((1, 18, 1, KEEP), (1, 3, 0, !1));
    for ask in [[(b"liga", 0), (b"clig", 1)], [(b"clig", 1), (b"liga", 0)]] {
        for default in [0, 1] {
            assert_eq!(flags(default, &[add, clear], &kinds, &ask), "");
            assert_eq!(flags(default, &[clear, add], &kinds, &ask), "0");
        }
    }
}

/// 同じ種類を 2 度求めたら、後のものが勝つ（HarfBuzz。harfrust は先のもの）。1 つしか選べない種類でなければ、組ごとに。
#[test]
fn the_last_request_wins() {
    let rows: Vec<_> = (0..8u16).map(|k| (20, k, 1 << k, KEEP)).collect();
    let (one, many) = ([(20, ONE)], [(20, 0)]);
    let (trad, smpl, jp78, jp83, jp90) = (b"trad", b"smpl", b"jp78", b"jp83", b"jp90");
    assert_eq!(flags(0, &rows, &one, &[(trad, 1), (smpl, 1)]), "1");
    assert_eq!(flags(0, &rows, &one, &[(smpl, 1), (trad, 1)]), "0");
    assert_eq!(flags(0, &rows, &one, &[(jp78, 1), (jp90, 1), (jp83, 1)]), "3");
    assert_eq!(flags(0, &rows, &many, &[(jp78, 1), (jp90, 1), (jp83, 1)]), "34");
    assert_eq!(flags(0, &rows, &many, &[(jp90, 1), (jp78, 1)]), "24");
    let rows =
        [(1, 2, 1, KEEP), (1, 3, 2, KEEP), (1, 18, 4, KEEP), (1, 19, 8, KEEP), (1, 4, 16, KEEP), (1, 5, 32, KEEP)];
    let (liga, clig, dlig) = (b"liga", b"clig", b"dlig");
    assert_eq!(flags(0, &rows, &[(1, 0)], &[(liga, 0), (clig, 0)]), "13");
    assert_eq!(flags(0, &rows, &[(1, 0)], &[(liga, 1), (dlig, 1), (liga, 0)]), "14");
    assert_eq!(flags(0, &rows, &[(1, ONE)], &[(liga, 0), (clig, 0)]), "3");
    assert_eq!(flags(0, &rows, &[(1, ONE)], &[(liga, 0), (dlig, 1), (liga, 1)]), "0");
}

/// `smcp` は、新しい書き方（種類 37）と古い書き方（種類 3）の両方の行に当たる。切るときは新しい書き方だけ。
#[test]
fn small_capitals_have_two_spellings() {
    let rows = [(3, 3, 1, KEEP), (37, 1, 2, KEEP), (3, 0, 4, KEEP), (37, 0, 8, KEEP)];
    for kinds in [vec![(3, 0)], vec![(37, 0)], vec![(3, 0), (37, 0)]] {
        assert_eq!(flags(0, &rows, &kinds, &[(b"smcp", 1)]), "01", "{kinds:?}");
        assert_eq!(flags(0, &rows, &kinds, &[(b"smcp", 0)]), "3", "{kinds:?}");
    }
    assert_eq!(flags(0, &rows, &[(1, 0)], &[(b"smcp", 1)]), "");
}

/// `aalt` は値がそのまま設定になる。書体が載せていない種類・知らない名前・`feat` がないとき・知らない版は、何も効かない。
#[test]
fn values_and_unknown_names() {
    let rows: Vec<_> = (0..8u16).map(|k| (17, k, 1 << k, KEEP)).collect();
    for v in 0..4 {
        assert_eq!(flags(0, &rows, &[(17, ONE)], &[(b"aalt", v)]), v.to_string());
    }
    assert_eq!(flags(0, &rows, &[(17, ONE)], &[(b"aalt", 70_000)]), "");
    assert_eq!(flags(0, &rows, &[(16, ONE)], &[(b"aalt", 1), (b"zzzz", 1)]), "");
    let b = budget();
    let table = feat(&[(1, 0, vec![0])]);
    let ask = [(*b"liga", 0)];
    assert_eq!(wanted(&b, ask.iter().copied(), Some(&table)).unwrap().len(), 1);
    assert_eq!(wanted(&b, ask.iter().copied(), None).unwrap().len(), 0);
    let mut two = table.clone();
    two[1] = 2;
    assert_eq!(wanted(&b, ask.iter().copied(), Some(&two)).unwrap().len(), 0);
}

/// 1 つでも行か設定の並びが表の外なら、`feat` の全部がないものとみなす（Devanagari Sangam MN・Gujarati Sangam MN）。設定が 1 つもない種類は、
/// 求めても効かない。
#[test]
fn feat_is_used_only_when_whole() {
    let b = budget();
    let table = |rows: &[(u16, u16, u32)], count: u16| {
        let row = |r: &(u16, u16, u32)| {
            [&u32::to_be_bytes(u32::from(r.0) << 16 | u32::from(r.1))[..], &r.2.to_be_bytes(), &[0, 0, 1, 0]].concat()
        };
        let head = [&[0, 1, 0, 0][..], &count.to_be_bytes(), &[0; 6]].concat();
        [head, rows.iter().flat_map(row).collect(), vec![0; 12]].concat()
    };
    let asked = |d: &[u8]| wanted(&b, [(*b"liga", 0)].into_iter(), Some(d)).unwrap().len();
    let ends = 12 + 24;
    for (rows, count, want) in [
        ([(1, 1, ends), (17, 2, ends + 4)], 2, 1),
        ([(1, 1, ends), (17, 2, ends + 5)], 2, 0),
        ([(1, 1, ends), (17, 9, ends)], 2, 0),
        ([(1, 1, ends), (17, 0, ends + 12)], 2, 1),
        ([(1, 1, ends), (17, 0, ends + 13)], 2, 0),
        ([(1, 0, ends), (17, 1, ends)], 2, 0),
        ([(1, 1, ends), (17, 1, u32::MAX)], 2, 0),
        ([(1, 1, ends), (17, 1, ends)], 4, 0),
    ] {
        assert_eq!(asked(&table(&rows, count)), want, "{rows:?} {count}");
    }
    // 版は上の 16 ビットだけを見る
    let mut minor = table(&[(1, 1, ends), (17, 1, ends)], 2);
    minor[3] = 1;
    assert_eq!(asked(&minor), 1);
    // 行の数の上限（HarfBuzz にはない。実物は 11 まで）
    let many = |n: u16| {
        let all: Vec<_> = (0..n).map(|k| (k, 1, 12 + 12 * u32::from(n))).collect();
        asked(&table(&all, n))
    };
    assert_eq!([many(1024), many(1025)], [1, 0]);
}

/// `aalt` は、1 つしか選べない旗がなくても、後に求めた値だけが効く。
#[test]
fn the_last_alternate_wins() {
    let rows: Vec<_> = (0..8u16).map(|k| (17, k, 1 << k, KEEP)).collect();
    for flag in [0, ONE] {
        let of = |v: &[u32]| flags(0, &rows, &[(17, flag)], &v.iter().map(|&v| (b"aalt", v)).collect::<Vec<_>>());
        assert_eq!([of(&[1, 2]), of(&[2, 1]), of(&[1, 5, 3]), of(&[4])], ["2", "1", "3", "4"]);
        // 16 ビットに入らない値も、前の値を消す（どの設定にも当たらない）
        assert_eq!([of(&[1, 70_000]), of(&[70_000, 2]), of(&[1, 65_535])], ["", "2", ""]);
    }
}

/// 種類 39 の行（鎖の旗の番号, 設定）のうち、書体の `ltag` の札が文の言語に当たるものを並べる。
fn spoken(tags: &[&str], version: u32, lang: &str) -> String {
    let rows = (0..8u16).map(|k| (39, k, 1 << k, KEEP)).collect::<Vec<_>>();
    flags_in(0, &rows, &[], &[], lang, Some(&ltag(version, tags)))
}

/// 言語の行：設定は `ltag` の札の番号（1 から）で、文の言語が札と同じか、札に続きを足したものなら効く。当たる札の全部が効く。
#[test]
fn rows_for_a_language() {
    let of = |lang| spoken(&["sr", "sr-Latn", "zh-Hant", "sr"], 1, lang);
    assert_eq!(["sr", "SR", "sr-RS", "sr_RS", "sr-latn-RS"].map(of), ["14", "14", "14", "14", "124"]);
    assert_eq!(["zh-Hant", "zh-hant-TW"].map(of), ["3", "3"]);
    assert_eq!(["zh", "zh-Hans", "srb", "s", "en", ""].map(of), [""; 6]);
    assert_eq!(["sr-RS", "sr"].map(|l| spoken(&["SR_rs", ""], 1, l)), ["1", ""]);
    // 版 0 の表は読まない
    assert_eq!([0, 1, 2].map(|v| spoken(&["sr"], v, "sr")), ["", "1", "1"]);
}

/// 札を比べる 8 バイトごとに 1 歩（文の言語より長い札は比べない）。
#[test]
fn long_tags_take_steps() {
    let steps = |tag: &str, lang: &str| {
        let subtables = vec![(4, 1, lookup(6, &[(1, 11)], 2, ALL))];
        let morx = morx(&[Chain { default: 0, features: vec![(39, 1, 2, KEEP)], subtables }]);
        let font = letters(ALL).table(b"morx", morx).table(b"ltag", ltag(1, &[tag])).build();
        shape(font, &AatInput { text: "A", lang, ..AatInput::default() }).0.steps
    };
    let lang = "sr-Latn-RS-x-abcdef";
    let base = steps("sr", lang);
    assert_eq!(["sr-Latn", "sr-Latn-", "sr-Latn-RS-x-abc", lang].map(|t| steps(t, lang) - base), [0, 1, 2, 2]);
    assert_eq!([steps("sr-Latn-RS", "sr"), steps("sr", "")], [base, base - 1]);
}

/// 言語の行も、`feat` に種類がなくても、ファイルの順に当てる。
#[test]
fn language_rows_apply_in_file_order() {
    let tags = ltag(1, &["sr"]);
    let of = |default, rows: &[_], asked: &[_], lang| flags_in(default, rows, &[(1, 0)], asked, lang, Some(&tags));
    assert_eq!(["sr", "en"].map(|l| of(2, &[(39, 1, 1, !2)], &[], l)), ["0", "1"]);
    let (off, lang) = ((1, 3, 1, KEEP), (39, 1, 2, !1));
    assert_eq!(["sr", "en"].map(|l| of(0, &[off, lang], &[(b"liga", 0)], l)), ["1", "0"]);
    assert_eq!(["sr", "en"].map(|l| of(0, &[lang, off], &[(b"liga", 0)], l)), ["01", "0"]);
}

/// 途中で切れた `ltag` でも落ちない。
#[test]
fn broken_language_tables() {
    let whole = ltag(1, &["sr", "de"]);
    for n in 0..whole.len() {
        let got = flags_in(0, &[(39, 1, 1, KEEP), (39, 2, 2, KEEP)], &[], &[], "de", Some(&whole[..n]));
        assert!(got.is_empty(), "{n}");
    }
}

/// 小型の大文字：種類 37 の値 1 か、種類 3 の値 3（設定の番号で見る。種類だけでは足りない）。
#[test]
fn small_caps_by_setting() {
    let b = budget();
    let has = |rows: &[(u16, u16, Vec<u16>)]| has_small_caps(&feat(rows), &b).unwrap();
    assert!(has(&[(1, 0, vec![2]), (37, 0, vec![0, 1])]));
    assert!(has(&[(3, 0x8000, vec![0, 3])]));
    assert!(!has(&[(37, 0, vec![0, 2])]));
    assert!(!has(&[(3, 0x8000, vec![1])]));
    assert!(!has(&[(38, 0, vec![1, 3])]));
    // 途中で切れた表は、ないものとみなす
    let whole = feat(&[(37, 0, vec![0, 1])]);
    assert!(!has_small_caps(&whole[..whole.len() - 1], &b).unwrap());
}

/// 同じ種類の行を並べて、どれも同じ設定の並びを指しても、読むのは種類ごとに 1 行分（行の数 × 設定の数にならない）。
#[test]
fn small_caps_reads_one_row_of_a_kind() {
    const SETTINGS: u16 = u16::MAX;
    for (kinds, most) in [(vec![37; 1024], 1), (vec![3; 1024], 1), ([vec![3; 512], vec![37; 512]].concat(), 2)] {
        let b = budget();
        let mut d = [&[0, 1, 0, 0][..], &1024u16.to_be_bytes(), &[0; 6]].concat();
        for kind in kinds {
            d.extend(
                [&u16::to_be_bytes(kind)[..], &SETTINGS.to_be_bytes(), &(12 + 12 * 1024u32).to_be_bytes(), &[0; 4]]
                    .concat(),
            );
        }
        d.resize(d.len() + 4 * usize::from(SETTINGS), 0);
        assert!(!has_small_caps(&d, &b).unwrap());
        let rows = 2 * 1024;
        assert!(b.work() <= cost::OP_STEP * (most * u64::from(SETTINGS) + rows), "{}", b.work());
    }
}
