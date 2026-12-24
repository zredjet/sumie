//! 方式の選び方の試験。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used)]

use sumie_testkit::font_gen::aat;
use sumie_testkit::font_gen::item::char_font;
use sumie_testkit::font_gen::ot::{LayoutSpec, Spec};
use sumie_testkit::font_gen::stat;

use super::*;
use crate::font::FaceNo;
use crate::text::tests::{budget, digest, font_set};

/// 書体が持つ表の組ごとの、位置の 1 段目（architecture.md §7.1）。
#[test]
fn first_stage_by_tables() {
    let empty = || Some(LayoutSpec::simple(&[], vec![]));
    let first = |tables: &str, gpos: bool| {
        let has = |t: &str| tables.split(' ').any(|x| x == t);
        let spec =
            Spec { gsub: empty().filter(|_| has("GSUB")), gpos: empty().filter(|_| has("GPOS")), ..Spec::default() };
        let mut font = spec.tables(char_font("Main", "Regular", 400, "a"));
        for (tag, data) in [(b"morx", aat::morx(&[])), (b"kerx", aat::kerx(2, &[])), (b"kern", aat::kern(&[]))] {
            if has(core::str::from_utf8(tag).unwrap()) {
                font = font.table(tag, data);
            }
        }
        let (b, set) = (budget(), font_set(&[font]));
        let face = set.face(FaceNo(0)).unwrap();
        FaceParts::new(&b, face, Layout::for_face(&face, &b).unwrap(), false).unwrap().first(gpos)
    };
    for (tables, want) in [
        ("", FirstWay::Nothing),
        ("GSUB", FirstWay::Nothing),
        ("kern", FirstWay::Nothing),
        ("morx kern", FirstWay::Nothing),
        ("GPOS", FirstWay::Gpos),
        ("morx GPOS", FirstWay::Gpos),
        ("GSUB GPOS kern", FirstWay::Gpos),
        ("kerx", FirstWay::Kerx),
        ("GSUB kerx", FirstWay::Kerx),
        ("GPOS kerx", FirstWay::Kerx),
        ("morx GPOS kerx", FirstWay::Kerx),
        ("morx GSUB GPOS kerx", FirstWay::Kerx),
        // GSUB と GPOS の両方を当てる書体だけ、GPOS が先
        ("GSUB GPOS kerx", FirstWay::Gpos),
    ] {
        assert_eq!(first(tables, true), want, "{tables}");
    }
    // ヘブライ文字の区切りで、`GPOS` に `hebr` の組がないとき
    for (tables, want) in [
        ("GPOS", FirstWay::Nothing),
        ("GSUB GPOS kern", FirstWay::Nothing),
        ("GSUB GPOS kerx", FirstWay::Kerx),
        ("morx GPOS", FirstWay::Nothing),
    ] {
        assert_eq!(first(tables, false), want, "{tables}");
    }
}

/// 位置を決める表（`kerx`・`GPOS`・並びと交わる `kern`）と、`trak`（`STAT` も持つ書体だけ）。
#[test]
fn tables_that_place_marks() {
    let b = budget();
    let track = || aat::trak(None, None);
    let parts = |font: sumie_testkit::font_gen::FontBuilder, f: &dyn Fn(FaceParts<'_>) -> bool| {
        let set = font_set(&[font]);
        let face = set.face(FaceNo(0)).unwrap();
        f(FaceParts::new(&b, face, Layout::for_face(&face, &b).unwrap(), false).unwrap())
    };
    let font = || char_font("Main", "Regular", 400, "a");
    let apple = |bits: &[u16]| {
        let all: Vec<_> = bits.iter().map(|&bit| (bit, aat::kern0(&[(1, 1, 5)]))).collect();
        font().table(b"kern", aat::kern(&all))
    };
    let places = |p: FaceParts<'_>| p.places_marks(p.first(true), PLAIN);
    assert!(!parts(font(), &places));
    assert!(!parts(apple(&[0, 0]), &places));
    assert!(parts(apple(&[0, aat::KERN_CROSS_STREAM]), &places));
    // タイ・ラオなどの種類は `kern` 表を使わないので、数えない
    assert!(!parts(apple(&[aat::KERN_CROSS_STREAM]), &|p| p.places_marks(p.first(true), THAI)));
    assert!(parts(font().table(b"kerx", aat::kerx(2, &[])), &places));
    assert!(!parts(font().table(b"trak", track()), &|p| p.trak.is_some()));
    assert!(parts(font().table(b"trak", track()).table(b"STAT", stat()), &|p| p.trak.is_some()));
}

/// 文字の種類と、`GSUB` で選ばれた名前ごとの決め（`hb-shape` 15.2.0 に 178 の種類を組ませた表。単位 O・K）。
#[test]
fn ways_of_scripts() {
    let of = |s: &[u8; 4], chosen: Option<&[u8; 4]>| {
        let [script] = Script::all_named(&[*s]);
        script_ways(script, chosen.map(|t| Tag(*t)))
    };
    for (script, chosen, want) in [
        (b"Latn", None, PLAIN),
        (b"Hani", Some(b"hani"), PLAIN),
        (b"Hang", Some(b"DFLT"), HANGUL),
        (b"Thai", Some(b"DFLT"), THAI),
        (b"Laoo", None, THAI),
        (b"Khmr", Some(b"latn"), KHMER),
        (b"Deva", None, KHMER),
        (b"Deva", Some(b"dev2"), KHMER),
        (b"Deva", Some(b"dev3"), CLUSTERED),
        (b"Deva", Some(b"DFLT"), PLAIN),
        (b"Mymr", Some(b"mym2"), CLUSTERED),
        (b"Mymr", Some(b"mymr"), PLAIN),
        (b"Sinh", None, CLUSTERED),
        (b"Tibt", Some(b"latn"), PLAIN),
        (b"Hebr", None, SEMITIC),
        (b"Hebr", Some(b"DFLT"), SEMITIC),
        (b"Arab", Some(b"DFLT"), SEMITIC),
        (b"Syrc", Some(b"syrc"), SEMITIC),
        (b"Thaa", Some(b"thaa"), PLAIN),
        (b"Samr", None, PLAIN),
    ] {
        assert_eq!(of(script, chosen), want, "{script:?} {chosen:?}");
    }
    // 種類の一覧を凍らせる（変えたら、わけを確かめてから書き直す）
    assert_eq!(digest(INDIC.iter().chain(&OTHERS).map(|s| u32::from_be_bytes(s.tag()))), 2_093_693_961_772_163_494);
}
