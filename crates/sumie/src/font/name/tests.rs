//! 名前の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects
)]

use sumie_testkit::font_gen::{Be, NameRecord, english, name, utf16};

use super::*;
use crate::budget::Budget;
use crate::cancel::Never;
use crate::cost;
use crate::error::Stage;
use crate::font::basic::MAX_FACE_STEPS;

/// 種類・文字・まとめる名前か、の並びと様式。
type Got = (Vec<(NameKind, String, bool)>, Style);

fn read(d: &[u8]) -> Result<Got, Stop> {
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let (mut quota, mut text, mut entries) = (Quota::new(&b), MVec::new(&b), MVec::new(&b));
    // 前の書体の名前が並びにあっても、混ざらない
    text.append_slice(b"before").unwrap();
    let before = NameEntry { at: 0, len: 6, face: 3, kind: NameKind::Family, main: true, alone: false };
    entries.push(before).unwrap();
    let style = read_names(d, 7, &mut quota, &mut text, &mut entries)?;
    assert_eq!(entries.as_slice()[0], before);
    let got = entries.as_slice()[1..].iter().map(|e| {
        assert_eq!(e.face, 7);
        (e.kind, String::from_utf8(e.text(text.as_slice()).to_vec()).unwrap(), e.main)
    });
    Ok((got.collect(), style))
}

fn names(records: &[NameRecord]) -> Vec<(NameKind, String, bool)> {
    read(&name(records)).unwrap().0
}

fn owned(v: &[(NameKind, &str, bool)]) -> Vec<(NameKind, String, bool)> {
    v.iter().map(|&(k, s, m)| (k, s.to_string(), m)).collect()
}

use NameKind::{Family, Legacy, Postscript};

/// ID 16 があれば ID 1 は太さまで入った名前、なければ家の名前。同じ種類の同じ名前は 1 つ。
#[test]
fn three_kinds() {
    let got = names(&[
        english(1, "Avenir Next Medium"),
        english(1, "AVENIR next medium"),
        english(2, "Regular"),
        english(4, "全体の名前"),
        english(6, "AvenirNext-Medium"),
        english(16, "Avenir Next"),
        (0, 3, 0, 1, utf16("Avenir Next")),
        (3, 1, 0x411, 16, utf16("アベニール É")),
    ]);
    let want = [
        (Legacy, "avenir next medium", false),
        (Postscript, "avenirnext-medium", false),
        (Family, "avenir next", true),
        // ASCII の外は小文字にしない
        (Family, "アベニール É", false),
    ];
    assert_eq!(got, owned(&want));
    let got = names(&[english(1, "Arial"), english(6, "ArialMT"), english(1, "Arial")]);
    assert_eq!(got, owned(&[(Family, "arial", true), (Postscript, "arialmt", false)]));
}

/// ID 16 があるかは言語ごとに見る：同じ言語に ID 16 のない ID 1 は、その言語の家の名前（ヒンディー語の `मुक्ता`。Regular と Bold は
/// ID 1 だけ、ほかの太さは ID 16 を持つ）。
#[test]
fn family_is_decided_for_each_language() {
    let hi = |id, s: &str| (3, 1, 0x439, id, utf16(s));
    let regular = [english(1, "Mukta X"), english(16, "Mukta"), hi(1, "मुक्ता")];
    let want = [(Legacy, "mukta x", false), (Family, "mukta", true), (Family, "मुक्ता", false)];
    assert_eq!(names(&regular), owned(&want));
    let medium = [hi(1, "मुक्ता मीडियम"), hi(16, "मुक्ता"), english(16, "Mukta")];
    let want = [(Legacy, "मुक्ता मीडियम", false), (Family, "मुक्ता", false), (Family, "mukta", true)];
    assert_eq!(names(&medium), owned(&want));
    // platform と符号化が違えば、別の並び。Mac の英語の ID 1 が先にあっても、まとめる名前は ID 16 から選ぶ
    let mac = [(1, 0, 0, 1, b"Next Demi".to_vec()), english(1, "Next Demi Bold"), english(16, "Next")];
    let want = [(Family, "next demi", false), (Legacy, "next demi bold", false), (Family, "next", true)];
    assert_eq!(names(&mac), owned(&want));
    // 同じ名前が、ID 16 のある言語とない言語の両方にあれば、家の名前（どちらが先でも）
    for r in [[english(1, "A"), english(16, "F"), hi(1, "a")], [hi(1, "a"), english(1, "A"), english(16, "F")]] {
        assert_eq!(names(&r).iter().filter(|n| n.1 == "a").map(|n| (n.0, n.2)).collect::<Vec<_>>(), [(Family, false)]);
    }
    // 家の名前と同じなら外す。ID 16 の文字が読めないだけなら、ある言語とみる
    assert_eq!(names(&[english(1, "F"), english(16, "F"), hi(1, "F")]), owned(&[(Family, "f", true)]));
    let broken = [hi(1, "細"), (3, 1, 0x439, 16, vec![0xd8, 0]), english(16, "F")];
    assert_eq!(names(&broken), owned(&[(Legacy, "細", false), (Family, "f", true)]));
    // 読める ID 16 が 1 つもなければ、記録があっても、ID 1 が家の名前
    for raw in [vec![0xd8, 0], vec![]] {
        let only = [english(1, "F"), (3, 1, 0x409, 16, raw)];
        assert_eq!(names(&only), owned(&[(Family, "f", true)]));
    }
}

/// 古い Mac の文字コードの名前は、表の 13 個だけを読む。
#[test]
fn old_mac_encodings_are_read_from_the_table() {
    // 表とは別に、文字コードの対応から作ったもの（簡体 25・繁体 2・韓国語 3・ヘブライ語 5）
    let known = [
        (25, "bbaacec4badacce5", "华文黑体"),
        (25, "bbaacec4b7c2cbce", "华文仿宋"),
        (25, "bbaacec4bfaccce5", "华文楷体"),
        (25, "bbaacec4cbcecce5", "华文宋体"),
        (2, "c4d7b6c22050726f", "儷黑 Pro"),
        (2, "c4d7a7ba2050726f", "儷宋 Pro"),
        (2, "c4abaa47c4d7a4a4b6c2", "蘋果儷中黑"),
        (2, "c4abaa47c4d7b2d3a7ba", "蘋果儷細宋"),
        (3, "b1c3bcadc3bc", "궁서체"),
        (3, "c7cab1e2c3bc", "필기체"),
        (3, "5043b8edc1b6", "PC명조"),
        (3, "c7ecb5e5b6f3c0ce41", "헤드라인A"),
        (5, "f8f2f0f0e4", "רעננה"),
    ];
    let held = MAC_NAMES.map(|(e, raw, name)| (e, raw.iter().map(|b| format!("{b:02x}")).collect::<String>(), name));
    assert_eq!(held, known.map(|(e, raw, name)| (e, raw.to_owned(), name)));
    for (encoding, raw, want) in MAC_NAMES {
        let got = names(&[(1, encoding, 33, 1, raw.to_vec()), english(1, "Plain")]);
        assert_eq!(got, owned(&[(Family, &want.to_ascii_lowercase(), false), (Family, "plain", true)]));
        // 符号化が違うか、バイト列が少しでも違えば読まない
        let near = [(1, encoding ^ 1, 33, 1, raw.to_vec()), (1, encoding, 33, 1, raw[1..].to_vec())];
        assert!(near.into_iter().all(|r| names(&[r]).is_empty()), "{want}");
    }
}

/// まとめる名前は、英語の家の名前の最初。なければ最初の家の名前。
#[test]
fn main_family_prefers_english() {
    let ja = (3, 1, 0x411, 1, utf16("明朝"));
    let main = |r: &[NameRecord]| names(r).into_iter().find(|n| n.2).map(|n| n.1);
    assert_eq!(main(&[ja.clone(), english(1, "Mincho"), english(1, "Second")]).unwrap(), "mincho");
    assert_eq!(main(&[ja.clone(), (1, 0, 0, 1, b"Mac".to_vec())]).unwrap(), "mac");
    assert_eq!(main(&[ja.clone(), (1, 0, 11, 1, b"Mac".to_vec())]).unwrap(), "明朝");
    // 同じ名前が、前に別の言語でも書いてあるとき
    assert_eq!(main(&[ja.clone(), (3, 1, 0x411, 1, utf16("Mincho")), english(1, "MINCHO")]).unwrap(), "mincho");
    // 前に別の言語で出た名前（A）が英語でも書いてあっても、英語の最初（B）が先
    let twice = [(3, 1, 0x411, 1, utf16("A")), (0, 3, 0, 1, utf16("B")), english(1, "A")];
    assert_eq!(main(&twice).unwrap(), "b");
    // ID 16 の英語は、ID 1 の英語が先にあっても候補になる
    assert_eq!(main(&[english(1, "L"), (3, 1, 0x411, 16, utf16("家")), english(16, "F")]).unwrap(), "f");
    // ID 16 があるときの ID 1 は、まとめる名前にならない
    assert_eq!(main(&[english(1, "Mincho W3"), (3, 1, 0x411, 16, utf16("明朝"))]).unwrap(), "明朝");
    assert_eq!(main(&[english(6, "Only-PS")]), None);
}

/// Mac Roman・UTF-16 の読みと、読めない名前。
#[test]
fn decoding() {
    let one =
        |platform, encoding, b: &[u8]| names(&[(platform, encoding, 0, 1, b.to_vec())]).into_iter().map(|n| n.1).next();
    assert_eq!(one(1, 0, b"Caf\x8e \xd2X\xd3 \xdb").as_deref(), Some("café “x” €"));
    assert_eq!(one(3, 1, &utf16("😀 Ａ字")).as_deref(), Some("😀 Ａ字"));
    assert_eq!(one(3, 0, &utf16("Sym")).as_deref(), Some("sym"));
    assert_eq!(one(0, 4, &utf16("Uni")).as_deref(), Some("uni"));
    // ほかの Mac の符号化（1 は日本語）と、知らない platform
    assert_eq!((one(1, 1, b"\x96\xbe"), one(2, 1, &utf16("Iso")), one(4, 0, b"X")), (None, None, None));
    // 空・半端なバイト・組の崩れたサロゲート
    for b in [&b""[..], b"\0A\0", b"\xd8\x00", b"\xd8\x00\0A", b"\xdc\x00", b"\xd8\x00\xd8\x00\xdc\x00"] {
        assert_eq!(one(3, 1, b), None, "{b:?}");
    }
    // どの長さの UTF-8 も std と同じ
    for c in ['\u{7f}', '\u{80}', '\u{7ff}', '\u{800}', '\u{ffff}', '\u{10000}', '\u{10ffff}'] {
        assert_eq!(one(3, 1, &utf16(&c.to_string())), Some(c.to_string()));
    }
}

/// 文字が表の外・記録が途中で切れている・表がない。
#[test]
fn broken_tables() {
    let mut d = name(&[english(1, "First"), english(6, "Second")]);
    let whole = d.len();
    d.truncate(whole - 1);
    assert_eq!(read(&d).unwrap().0, owned(&[(Family, "first", true)]));
    d.truncate(6 + 12 + 11);
    assert_eq!(read(&d).unwrap().0, []);
    for d in [&[][..], &[0, 0, 0xff], &[0, 0, 0xff, 0xff, 0, 0]] {
        assert_eq!(read(d).unwrap(), (vec![], Style::default()));
    }
}

/// 様式の名前からの、太字・傾き・ふつうの名前の印。
#[test]
fn styles() {
    let style = |r: &[NameRecord]| {
        let s = read(&name(r)).unwrap().1;
        [s.bold, s.sloped, s.plain]
    };
    for (name, want) in [
        ("Regular", [false, false, true]),
        ("ITALIC", [false, true, true]),
        ("Bold", [true, false, false]),
        ("BOLD Italic", [true, true, false]),
        ("Semibold", [true, false, false]),
        ("ExtraBlack", [true, false, false]),
        ("85 Heavy Oblique", [true, true, false]),
        ("Inclined", [false, true, false]),
        ("Regular ", [false; 3]),
        ("Medium", [false; 3]),
        ("Bol", [false; 3]),
        ("Itali", [false; 3]),
        ("Blac Heav Obliqu Incline Bbo ld", [false; 3]),
    ] {
        assert_eq!(style(&[english(2, name)]), want, "{name}");
    }
    // 英語の名前だけを見る（Windows・Mac・Unicode のどれでも）
    assert_eq!(style(&[(3, 1, 0x407, 2, utf16("Bold")), (1, 0, 2, 17, b"Italic".to_vec())]), [false; 3]);
    assert_eq!(style(&[(3, 1, 0x407, 17, utf16("Fett")), english(2, "Bold")]), [true, false, false]);
    assert_eq!(style(&[(1, 0, 0, 2, b"Heavy".to_vec())]), [true, false, false]);
    assert_eq!(style(&[(0, 3, 0, 2, utf16("Oblique"))]), [false, true, false]);
    // 同じ番号は最初のもの。英語の ID 17 が 1 つでもあれば、ID 2 は見ない
    assert_eq!(style(&[english(2, "Regular"), english(2, "Bold")]), [false, false, true]);
    assert_eq!(style(&[english(2, "Bold Italic"), english(17, "Medium")]), [false; 3]);
    // 読めない名前と空の名前は、ないのと同じ
    assert_eq!(style(&[(3, 1, 0x409, 17, vec![0xd8, 0]), english(17, ""), english(2, "Black")]), [true, false, false]);
}

/// 様式の名前は、英語の最初の 1 つだけを読む（読まない名前は、長くても数えない）。
#[test]
fn one_style_name_is_paid() {
    let work = |r: &[NameRecord]| {
        let d = name(r);
        let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
        let (mut text, mut entries) = (MVec::new(&b), MVec::new(&b));
        let before = b.work();
        read_names(&d, 0, &mut Quota::new(&b), &mut text, &mut entries).unwrap();
        assert_eq!((text.len(), entries.len()), (0, 0));
        b.work() - before
    };
    let one = work(&[english(2, "Bold")]);
    // 記録 2 歩と、2 バイトの文字 4 つ（ほかに、置き場に書く分）
    assert!(one >= (2 + 4) * crate::cost::INDEX_STEP, "{one}");
    let more = [english(2, "Bold"), english(2, &"x".repeat(2000)), (3, 1, 0x411, 17, utf16(&"x".repeat(2000)))];
    assert_eq!(work(&more), one + 2 * 2 * crate::cost::INDEX_STEP);
}

/// 名前の頭打ち：書体ごとの数と、1 つの長さ。使わない ID の名前は、長くても数えない。
#[test]
fn caps() {
    let many = |n: usize| {
        let r: Vec<_> = (0..n).map(|k| english(1, &format!("F{k}"))).collect();
        read(&name(&r)).map(|g| g.0.len())
    };
    assert_eq!((many(MAX_FACE_NAMES), many(MAX_FACE_NAMES + 1)), (Ok(MAX_FACE_NAMES), Err(Stop::TooComplex)));
    let long = |id, bytes: usize| read(&name(&[(1, 0, 0, id, vec![b'x'; bytes])])).map(|g| g.0.len());
    assert_eq!((long(1, MAX_NAME_BYTES), long(1, MAX_NAME_BYTES + 1)), (Ok(1), Err(Stop::TooComplex)));
    assert_eq!((long(4, 60_000), long(2, MAX_NAME_BYTES + 1)), (Ok(0), Err(Stop::TooComplex)));
}

/// 同じ文字を 65,535 回指す表：同じ名前は 1 つだけ持つ。長ければ歩数の頭打ちで止まる。
#[test]
fn one_string_named_many_times() {
    let table = |len: u16| {
        let mut d = Be::new().u16(0).u16(u16::MAX).u16(0);
        for _ in 0..u16::MAX {
            d = d.u16(1).u16(0).u16(0).u16(1).u16(len).u16(100);
        }
        d.0
    };
    assert_eq!(read(&table(2)).unwrap().0.len(), 1);
    // 256 個の違う名前のあとに、最後の名前を何万回も指す：比べる数も歩に数えるので、頭打ちで止まる
    let mut d = Be::new().u16(0).u16(u16::MAX).u16(0);
    for k in 0..u16::MAX {
        d = d.u16(1).u16(0).u16(0).u16(1).u16(2).u16(6 + k.min(255) * 12 + 4);
    }
    // 名前の文字は、記録の中の言語の欄（0 と、記録ごとの番号）を借りる
    for k in 0..256usize {
        d.put_u16(6 + k * 12 + 4, u16::try_from(k).unwrap());
    }
    assert_eq!(read(&d.0), Err(Stop::TooComplex));
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let (mut quota, mut text, mut entries) = (Quota::new(&b), MVec::new(&b), MVec::new(&b));
    let got = read_names(&table(1000), 0, &mut quota, &mut text, &mut entries);
    assert_eq!(got, Err(Stop::TooComplex));
    // 払いは歩数の頭打ちに比例する（文字を書く分と、比べる分を足しても 4 倍まで）
    assert!(b.work() < 4 * u64::from(MAX_FACE_STEPS) * cost::INDEX_STEP, "{}", b.work());
}

#[test]
fn compares_ignoring_ascii_case() {
    use core::cmp::Ordering::{Equal, Greater, Less};
    assert_eq!(cmp_name(b"ARIAL Black", b"arial black"), Equal);
    assert_eq!((cmp_name(b"Arial", b"arial black"), cmp_name(b"B", b"arial")), (Less, Greater));
    // ASCII の外は、そのまま比べる
    assert_ne!(cmp_name("É".as_bytes(), "é".as_bytes()), Equal);
}
