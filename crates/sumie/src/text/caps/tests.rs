//! 小型の大文字の写しの試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::text::tests::{Doc, budget};
use crate::text::tests::{digest, every_char};
use crate::unicode::case::{is_case_ignorable, is_cased};
use crate::unicode::greek::{is_accent, is_dropped};
use crate::unicode::norm::decompose;
use crate::unicode::props;

/// `el` の `small-caps` の文を写したもの（`<` から `>` までは言語が英語、`{` から `}` までは `font-variant-caps: normal`、`|` の次の字は `x`
/// つき）。
fn greek(text: &str) -> String {
    let mut doc = Doc::default();
    let el = doc.style(&[], "el", |s| s.caps = CapsVariant::SmallCaps);
    let en = doc.style(&[], "en", |s| s.caps = CapsVariant::SmallCaps);
    let normal = doc.style(&[], "el", |_| {});
    let mut now = el;
    for part in text.split_inclusive(['<', '>', '{', '}']) {
        let end = part.chars().last().unwrap();
        doc.text(now, part.trim_end_matches(['<', '>', '{', '}']));
        now = match end {
            '<' => en,
            '{' => normal,
            _ => el,
        };
    }
    cased(&doc)
}

/// 写した文。写しを使うのは、基の字が変わるまとまりだけ（記号は基の字に従う）。
fn cased(doc: &Doc) -> String {
    let b = budget();
    let input = doc.input();
    let out = CasedText::new(&b, &input).unwrap();
    let Some(out) = out else { return doc.chars.iter().map(|c| c.c).collect() };
    let n = u32::try_from(doc.chars.len()).unwrap();
    // 1 字ずつ引いたものをつなぐと、全体と同じ
    let one: Vec<CasedChar> =
        (0..n).flat_map(|i| out.within(TextRange { from: i, to: i + 1 }).iter().copied()).collect();
    let all = out.within(TextRange { from: 0, to: n });
    assert_eq!(one, all);
    assert!(all.is_sorted_by_key(|c| c.source));
    assert!(out.within(TextRange { from: n, to: n + 1 }).is_empty());
    let mut text = String::new();
    let mut base = false;
    for (i, c) in (0..n).zip(&doc.chars) {
        if !props(c.c).category().is_mark() || i == 0 {
            base = changes(c.c, CaseLang::of(input.lang(input.style(c.style).unwrap())));
        }
        if base {
            text.extend(out.within(TextRange { from: i, to: i + 1 }).iter().map(|c| c.c));
        } else {
            text.push(c.c);
        }
    }
    text
}

/// Chrome 159 の答え（字ごとに幅の違う書体で読んだ。書体の側の合成は、合成した字と同じに書く）。
const CHROME: &[(&str, &str)] = &[
    ("άυλος μαΐου ή", "ΑΫΛΟΣ ΜΑΪΟΥ Ή"),
    ("ΆΫΛΟΣ", "ΆΫΛΟΣ"),
    ("ᾖ", "ΗΙ"),
    ("ἡ", "Η"),
    ("ἥ", "Ή"),
    ("ΐ", "Ϊ"),
    ("ΰ", "Ϋ"),
    ("ῒ", "Ϊ"),
    ("ῗ", "Ϊ"),
    ("ϊ", "Ϊ"),
    ("ά", "Α"),
    ("ή", "Ή"),
    ("ᾳ", "ΑΙ"),
    ("ᾴ", "ΑΙ"),
    ("ᾼ", "ΑΙ"),
    ("ᾄ", "ΑΙ"),
    ("ᾶ", "Α"),
    ("ἀ", "Α"),
    ("ὰ", "Α"),
    ("ῥ", "Ρ"),
    ("ς", "Σ"),
    ("Αή", "ΑΗ"),
    ("ήΑ", "ΗΑ"),
    ("Αήα", "ΑΗΑ"),
    ("ή’α", "Η’Α"),
    ("α’ή", "Α’Η"),
    ("ή·α", "Η·Α"),
    ("α·ή", "Α·Η"),
    ("ή.α", "Η.Α"),
    ("α.ή", "Α.Η"),
    ("ή-α", "Ή-Α"),
    ("α ή", "Α Ή"),
    ("ή1α", "Ή1Α"),
    ("Aή", "AΗ"),
    ("ήA", "ΗA"),
    ("ἤα", "ΗΑ"),
    ("αἤ", "ΑΗ"),
    ("ήή", "ΗΗ"),
    ("ὴ ἣ", "Ή Ή"),
    ("άι", "ΑΪ"),
    ("έυ", "ΕΫ"),
    ("ήι", "ΗΪ"),
    ("ίυ", "ΙΫ"),
    ("όι", "ΟΪ"),
    ("ύι", "ΥΪ"),
    ("ώι", "ΩΪ"),
    ("ὰι", "ΑΪ"),
    ("ᾶυ", "ΑΫ"),
    ("ἄι", "ΑΪ"),
    ("ἀι", "ΑΙ"),
    ("ᾴι", "ΑΙΙ"),
    ("ΐυ", "ΪΥ"),
    ("ϊυ", "ΪΥ"),
    ("αυ", "ΑΥ"),
    ("Άυ", "ΆΫ"),
    ("Έϊ", "ΈΪ"),
    ("άϊ", "ΑΪ"),
    ("άΐ", "ΑΪ"),
    ("άί", "ΑΪ"),
    ("άύ", "ΑΫ"),
    ("άἰ", "ΑΪ"),
    ("άὶ", "ΑΪ"),
    ("άῖ", "ΑΪ"),
    ("άΙ", "ΑΙ"),
    ("άΥ", "ΑΥ"),
    ("άα", "ΑΑ"),
    ("άὐ", "ΑΫ"),
    ("άυι", "ΑΫΙ"),
    ("άιυ", "ΑΪΥ"),
    ("άα υ", "ΑΑ Υ"),
    ("ά υ", "Α Υ"),
    ("ά’υ", "Α’Υ"),
    ("άιι", "ΑΪΙ"),
    ("μάιος", "ΜΑΪΟΣ"),
    ("Μάιος", "ΜΑΪΟΣ"),
    ("ΜΆΙΟΣ", "ΜΆΙΟΣ"),
    ("ρολόι", "ΡΟΛΟΪ"),
    ("ἄϋλος", "ΑΫΛΟΣ"),
    ("προϋπόθεση", "ΠΡΟΫΠΟΘΕΣΗ"),
    ("Ἅιδης", "ἍΪΔΗΣ"),
    ("ᾍδης", "ΑΙΔΗΣ"),
    ("άυᾳ", "ΑΥΑΙ"),
    ("ᾳάυ", "ΑΙΑΥ"),
    ("άυ ᾳ", "ΑΥ ΑΙ"),
    ("ᾳ άυ", "ΑΙ ΑΥ"),
    ("άυ.ᾳ", "ΑΥ.ΑΙ"),
    ("άυ 漢 ᾳ", "ΑΥ 漢 ΑΙ"),
    ("άυᾼ", "ΑΥΑΙ"),
    ("άυ ᾼ", "ΑΥ ΑΙ"),
    ("άυ Αᾳ", "ΑΥ ΑΑΙ"),
    ("άυ ΐ", "ΑΫ Ϊ"),
    ("άυ ΰ", "ΑΫ Ϋ"),
    ("άυ ὖ", "ΑΫ Υ"),
    ("άυ ᾶ", "ΑΫ Α"),
    ("αή ᾳ", "ΑΉ ΑΙ"),
    ("ῥά", "ΡΑ"),
    ("ώϊόν", "ΩΪΟΝ"),
    ("άὑ", "ΑΫ"),
    ("ῤῥ", "ΡΡ"),
    ("άυ ϰϱϕϖϲϵ", "ΑΫ ΚΡΦΠϹΕ"),
    ("ϲή", "ϹΗ"),
    ("α\u{301}", "Ά"),
    ("η\u{301}", "Ή"),
    ("ά\u{301}", "Ά"),
    ("α\u{345}", "ΑΙ"),
    ("η\u{345}", "ΗΙ"),
    ("ή\u{345}", "ΗΙ"),
    ("α\u{301}ή", "ΆΉ"),
    ("η\u{301}α", "ΉΑ"),
    ("αη\u{301}", "ΑΉ"),
    ("ή\u{308}", "Ή\u{308}"),
    ("ή\u{308}α", "Η\u{308}Α"),
    ("ή\u{200b}α", "ΗΑ"),
    ("ά\u{200b}υ", "ΑΥ"),
    ("ά\u{308}υ", "Α\u{308}Ϋ"),
    ("άυ\u{308}", "ΑΫ"),
    ("άυ\u{301}", "ΑΎ"),
    ("ά\u{304}υ", "ᾹΥ"),
    ("άυ\u{304}", "ΑῩ"),
    ("α\u{304}ή", "ᾹΉ"),
    ("α\u{308}ή", "Α\u{308}Η"),
    ("ὰ\u{308}ι", "Α\u{308}Ϊ"),
    ("ι\u{308} άυ", "Ϊ ΑΫ"),
    ("α\u{301}υ ᾳ", "ΆΥ ΑΙ"),
    ("ά\u{301}υ", "ΆΥ"),
    ("άυ\u{308} αή", "ΑΫ ΑΉ"),
    ("άι\u{308} αή", "ΑΪ ΑΉ"),
    ("άϋ αή", "ΑΫ ΑΗ"),
    ("άυ\u{308}\u{301} αή", "ΑΫ\u{301} ΑΉ"),
    ("άυ\u{301} αή", "ΑΎ ΑΉ"),
    ("άυ\u{301}\u{308} αή", "ΑΎ\u{308} ΑΉ"),
    ("άι\u{342} αή", "ΑΙ\u{342} ΑΉ"),
    ("άυ\u{344} αή", "ΑΫ\u{301} ΑΉ"),
    ("αυ\u{308} αή", "ΑΫ ΑΗ"),
    ("α\u{301}υ\u{308} αή", "ΆΫ ΑΉ"),
    ("α\u{301}ι\u{308} αή", "ΆΪ ΑΉ"),
    ("ά\u{308}υ\u{308} αή", "Α\u{308}Ϋ ΑΉ"),
    ("άυ\u{308}υ αή", "ΑΫΥ ΑΉ"),
    ("άυ\u{308}ι αή", "ΑΫΙ ΑΉ"),
    ("άϋι αή", "ΑΫΙ ΑΗ"),
    ("άίι αή", "ΑΪΙ ΑΗ"),
    ("άυι\u{308} αή", "ΑΫΪ ΑΗ"),
    ("άυ\u{304} αή", "ΑῩ ΑΉ"),
    ("άυ\u{304}\u{308} αή", "ΑῩ\u{308} ΑΉ"),
    ("άϊ\u{308} αή", "ΑΪ\u{308} ΑΉ"),
    ("Άι\u{308} αή", "ΆΪ ΑΉ"),
    ("άΙ\u{308} αή", "ΑΪ ΑΉ"),
    ("άυ\u{308} α\u{301} αή", "ΑΫ Ά ΑΉ"),
    ("άυ\u{308}άυ αή", "ΑΫΑΥ ΑΉ"),
    ("αϊ\u{308} αή", "ΑΪ\u{308} ΑΉ"),
    ("ϊ\u{308} αή", "Ϊ\u{308} ΑΉ"),
    ("ϋ\u{308} αή", "Ϋ\u{308} ΑΉ"),
    ("άυ\u{308}\u{308} ᾳ αή", "ΑΫ\u{308} ΑΙ ΑΉ"),
    ("ΐ\u{308} αή", "Ϊ\u{308} ΑΉ"),
    ("υ\u{308}\u{308} αή", "Ϋ\u{308} ΑΉ"),
    ("α\u{301}υ\u{308} ᾳᾳ αή", "ΆΫ ΑΙΑΙ ΑΉ"),
    ("α\u{301}ϋ\u{308} αή", "ΆΫ\u{308} ΑΉ"),
    ("α\u{301}ϋ\u{308} ᾳ αή", "ΆΫ\u{308} ΑΙ ΑΉ"),
    ("ᾱϊ\u{308} αή", "ΑΪ\u{308} ΑΉ"),
    ("ά\u{308} αή", "Α\u{308} ΑΗ"),
    ("ά\u{308} ᾳ αή", "Α\u{308} ΑΙ ΑΉ"),
    ("άυ\u{344} ᾳᾳ αή", "ΑΫ\u{301} ΑΙΑΙ ΑΉ"),
    ("α\u{345}\u{345} αή", "ΑΙΙ ΑΗ"),
    ("α\u{345}\u{345} ᾳ αή", "ΑΙΙ ΑΙ ΑΉ"),
    ("ᾳ\u{345} αή", "ΑΙΙ ΑΉ"),
    ("ᾳ\u{345} ᾳ αή", "ΑΙΙ ΑΙ ΑΉ"),
    ("η\u{308}\u{301} αή", "Ή\u{308} ΑΗ"),
    ("η\u{308}\u{301} ᾳ αή", "Ή\u{308} ΑΙ ΑΉ"),
    ("β\u{301} αή", "Β\u{301} ΑΉ"),
    ("α αή", "Α ΑΗ"),
    ("άυ αή", "ΑΫ ΑΗ"),
    ("άυάυ αή", "ΑΫΑΫ ΑΗ"),
    ("α\u{301} αή", "Ά ΑΉ"),
    ("α\u{301}α\u{301} αή", "ΆΆ ΑΉ"),
    ("α\u{301}υ ᾳ αή", "ΆΥ ΑΙ ΑΉ"),
    ("άυ ᾳ αή", "ΑΥ ΑΙ ΑΉ"),
    ("α\u{301}α\u{301} ᾳ αή", "ΆΆ ΑΙ ΑΉ"),
    ("α\u{301} ᾳᾳ αή", "Ά ΑΙΑΙ ΑΉ"),
    ("α\u{301}υα\u{301} αή", "ΆΥΆ ΑΉ"),
    ("ά\u{301}υ αή", "ΆΥ ΑΉ"),
    ("ὰ\u{308}ι αή", "Α\u{308}Ϊ ΑΗ"),
    ("ά\u{301} αή", "Ά ΑΉ"),
    ("ά\u{304} αή", "Ᾱ ΑΉ"),
    ("ὰ\u{308} αή", "Α\u{308} ΑΗ"),
    ("α\u{308}υ αή", "Α\u{308}Υ ΑΗ"),
    ("ϋ\u{301} αή", "Ϋ\u{301} ΑΉ"),
    ("υ\u{308}\u{301} αή", "Ϋ\u{301} ΑΉ"),
    ("ι\u{301} αή", "Ί ΑΉ"),
    ("η\u{301} αή", "Ή ΑΗ"),
    ("ήη\u{301} αή", "ΉΉ ΑΉ"),
    ("ή\u{301} αή", "Ή\u{301} ΑΉ"),
    ("ή\u{301}υ αή", "Ή\u{301}Υ ΑΉ"),
    ("α\u{304} αή", "Ᾱ ΑΉ"),
    ("α\u{344} αή", "Α\u{308} ΑΗ"),
    ("α\u{344}υ αή", "Ά\u{308}Υ ΑΉ"),
    ("ε\u{313}\u{301} αή", "Ἔ ΑΉ"),
    ("α\u{313}\u{301}υ αή", "ἌΥ ΑΉ"),
    ("α\u{301} α\u{301}υ αή", "Ά ΆΥ ΑΉ"),
    ("ᾳ αή", "ΑΙ ΑΉ"),
    ("|ία\u{200b}ιϊὴA", "ΙΑΙΪΗA"),
    ("Άήύ\u{313}ύἄ", "ΆΉΥ\u{313}ΥΑ"),
    ("ΉίΆιυ|ή\u{345}Ά", "ΉΪΆΪΥΗΙΆ"),
    ("-α漢-ύ<|ὐἰἄ>", "-Α漢-ΥΥ\u{313}ἸἌ"),
    ("ύάᾳϊή\u{308}|Ηύ\u{301}ά\u{342}", "ΥΑΑΙΪΉ\u{308}ΗΎΑ\u{342}"),
    ("υ| {ΐ}ι {|ι}υ{ι}", "Υ ΐΙ ιΥι"),
    ("ὴ\u{345}υΰιυ\u{308}σ\u{301}<·>", "ΉΙΥΫΙΫΣ\u{301}·"),
    ("ἄα<ᾶΐσ.ύϊ>", "ΑΑΑ\u{342}Ϊ\u{301}Σ.ΎΪ"),
    ("Ά<ς’ΉΐΆ>", "ΆΣ’ΉΪ\u{301}Ά"),
    ("ἰᾶ\u{314}ᾴύύςἰ", "ΙΑΑΙΫΥΣΙ"),
    ("υ\u{200b}|ι\u{342}", "ΥΙ\u{342}"),
    ("\u{200b}-ήαΐᾶυ", "-ΗΑΪΑΫ"),
    ("ΐσ-ςA<ὐΐ >", "ΪΣ-ΣAΥ\u{313}Ϊ\u{301} "),
    ("σ ’{ηA}|ς\u{200b}", "Σ ’ηAΣ"),
    ("|ϊ漢Ή<η|ΰάιὴ>", "Ϊ漢ΉΗΫ\u{301}ΆΙῊ"),
    ("Aᾳϊὴ\u{314}ϊὴα", "AΑΙΪΗΪΗΑ"),
    ("<σηαήᾶ漢>", "ΣΗΑΉΑ\u{342}漢"),
    ("ὐ<ήᾳι\u{301}σ>", "ΥΉΑΙΊΣ"),
    ("α|α\u{300}Άηἄ漢", "ΑᾺΆΗΑ漢"),
    ("’ᾳι|ἰΗ\u{200b}σ", "’ΑΙΙΙΗΣ"),
    ("ι’άύά-\u{200b}", "Ι’ΑΫΑ-"),
    ("1ι-·ΰ \u{200b}", "1Ι-·Ϋ "),
    ("{ύ\u{301}ΰἄΰυυ\u{301}}", "ύ\u{301}ΰἄΰυύ"),
    ("|άύ\u{342}<ᾖίήΉ\u{342}|ἄ>", "ΑΥ\u{342}ἮΙΊΉΉ\u{342}Ἄ"),
    ("Aς<ϊᾶι|ὴίή>", "AΣΪΑ\u{342}ΙῊΊΉ"),
    (" ΉΰA\u{200b}ι1", " ΉΫAΙ1"),
    ("ᾳυ\u{342}υ", "ΑΙΥ\u{342}Υ"),
    ("ΰ|ἄϊ’\u{200b}ςΉη", "ΫΑΪ’ΣΉΗ"),
    ("ά\u{301}αή\u{342}Ή", "ΆΑΉ\u{342}Ή"),
    ("ή\u{345}η<ιᾴᾶι>|Η", "ΉΙΗΙΆΙΑ\u{342}ΙΗ"),
    (".|\u{200b}{ϋαάύΰ}", ".ϋαάύΰ"),
    ("η<ᾶὐ>", "ΗΑ\u{342}Υ\u{313}"),
    ("ΰ漢ίη\u{200b}{ήϊ}", "Ϋ漢ΙΗήϊ"),
    ("漢ηιΆ<ή\u{342}>", "漢ΗΙΆΉ\u{342}"),
    ("ΰ|ι<ί\u{301}υA>", "ΫΙΊ\u{301}ΥA"),
    ("·ᾶὴΗάΆή\u{200b}", "·ΑΗΗΑΆΗ"),
    ("άϊᾴΰιήα\u{300}", "ΑΪΑΙΫΙΗΑ"),
    ("\u{200b}ύ’ΐ1<σή>", "Υ’Ϊ1ΣΉ"),
    ("σ\u{342}ὴ<ηίA>", "Σ\u{342}ΉΗΊA"),
    ("ιΉ\u{342}ί|ϊ", "ΙΉ\u{342}ΙΪ"),
    ("ΐᾳήυί\u{308}ΰ", "ΪΑΙΉΥΪΫ"),
    ("|αἰι\u{300}ήΉί", "ΑΙῚΉΉΙ"),
    ("ϊααα漢\u{200b}υΉ", "ΪΑΑΑ漢ΥΉ"),
    ("\u{200b}’ή\u{301}ὴύ", "’Ή\u{301}ΉΥ"),
    ("{ή|ά|ΐΉ\u{200b}ὐ}", "ήάΐΉὐ"),
    ("άἰὐ\u{200b}ς{σϊ}", "ΑΪΥΣσϊ"),
    ("A<Ηᾶήΐ漢>", "AΗΑ\u{342}ΉΪ\u{301}漢"),
    ("Ά\u{200b}漢σσᾶ漢", "Ά漢ΣΣΑ漢"),
    ("ᾖα\u{304}\u{200b}.", "ΗΙΑ."),
    ("{Ά| ἰσ\u{342}Ά}", "Ά ἰσ\u{342}Ά"),
    ("ή\u{308}ι\u{313}ᾳ-", "Η\u{308}ΪΑΙ-"),
    ("ὴ\u{342}ιϋA<-ά>", "Ή\u{342}ΙΫA-Ά"),
    ("漢-άA\u{200b}ϋιι", "漢-ΑAΫΙΙ"),
    ("Η\u{314}漢<ή漢1η\u{308}ι’>", "Ἡ漢Ή漢1Η\u{308}Ι’"),
    ("ίι\u{200b}υΗάάή", "ΙΪΥΗΑΑΗ"),
    ("ά{ἄαα\u{301}ᾴηύΗ}", "ΑἄαάᾴηύΗ"),
    ("<ᾶΰϋΆ-.ὴι>", "Α\u{342}Ϋ\u{301}ΫΆ-.ῊΙ"),
    ("ήἰίὴ\u{200b}ι1", "ΗΪΙΗΙ1"),
    ("Η\u{313}Ηᾳήήα|ᾴ", "ἨΗΑΙΉΉΑΑΙ"),
    ("ήη\u{342}ι\u{301}1άή", "ΉΗ\u{342}Ί1ΑΉ"),
    ("|ίΆ’<α\u{301}ᾴ>", "ΙΆ’ΆΆΙ"),
    ("ςΆςA\u{200b}ςή", "ΣΆΣAΣΗ"),
    ("ύά\u{200b}υύιΗ", "ΥΑΥΥΪΗ"),
    (" 1ὴί.<ΐΰ>", " 1ΗΪ.Ϊ\u{301}Ϋ\u{301}"),
    ("ὴ{ςι1α\u{345}Ηἰ}", "Ηςι1ᾳΗἰ"),
    ("|’Η\u{342}ἄ", "’Η\u{342}Α"),
    ("ᾖύςήᾖ|ὴ\u{301}", "ΗΙΥΣΉΗΙΉ\u{301}"),
    ("|ὴ\u{342}ήὴαΆΐ", "Ή\u{342}ΉΉΑΆΪ"),
    ("’ι<ΰϋ’ΗΉ>", "’ΙΫ\u{301}Ϋ’ΗΉ"),
    ("ϊ\u{200b}ή|\u{200b}ᾴ", "ΪΉΑΙ"),
];

/// 比べる形：分解して、続く記号を番号の順に並べる（測りの書体では記号の順が読めない）。幅のない U+200B も読めないので除く。
fn readable(s: &str) -> String {
    let mut all: Vec<(usize, char)> = vec![];
    let mut base = 0;
    for c in s.chars().filter(|&c| c != '\u{200b}').flat_map(|c| decompose(c).as_slice().to_vec()) {
        base += usize::from(!props(c).category().is_mark());
        all.push((base, c));
    }
    all.sort_by_key(|&(k, c)| (k, props(c).category().is_mark(), c));
    all.into_iter().map(|(_, c)| c).collect()
}

#[test]
fn greek_matches_chrome() {
    let bad: Vec<_> = CHROME
        .iter()
        .map(|(t, want)| (t, want, greek(t)))
        .filter(|(_, want, got)| readable(want) != readable(got))
        .collect();
    assert!(bad.is_empty(), "{} 件：{bad:#?}", bad.len());
}

/// 全体の字の数がたまたま変わらないと、Chrome は字と位置のずれた文を描く（ここでは `Α  Ι`）。sumie は、もとの字ごとに写す（既知の差）。
#[test]
fn letters_stay_with_their_source() {
    assert_eq!(greek("α\u{301} ᾳ"), "Α ΑΙ");
    let mut doc = Doc::default();
    let s = doc.style(&[], "el", |s| s.caps = CapsVariant::SmallCaps);
    doc.text(s, "α\u{301} ᾳ");
    let (b, input) = (budget(), doc.input());
    let out = CasedText::new(&b, &input).unwrap().unwrap();
    let of = |i: u32| out.within(TextRange { from: i, to: i + 1 }).iter().map(|c| c.c).collect::<String>();
    assert_eq!([0, 1, 2, 3].map(of), ["Α", "", " ", "ΑΙ"]);
}

/// `font-variant-caps` の値ごとの、変わる字と変わらない字。
#[test]
fn treatments() {
    use CapsVariant::*;
    let t = |upper, small| Treat { upper, small };
    for (caps, changed, kept) in [
        (Normal, t(false, false), t(false, false)),
        (SmallCaps, t(true, true), t(false, false)),
        (PetiteCaps, t(true, true), t(false, false)),
        (AllSmallCaps, t(true, true), t(false, true)),
        (AllPetiteCaps, t(true, true), t(false, true)),
        (Unicase, t(false, false), t(false, true)),
        (TitlingCaps, t(false, false), t(false, false)),
    ] {
        assert_eq!((treat(caps, true), treat(caps, false)), (changed, kept), "{caps:?}");
    }
}

/// ギリシャ語のほかの言語は、Unicode の写しのまま（記号は落とさない）。写さない値の組の字は、そのまま。
#[test]
fn other_languages_use_the_unicode_mapping() {
    for (lang, text, want) in [
        ("en", "straße ŉ ﬁ ά ᾳ", "STRASSE ʼN FI Ά ΑΙ"),
        ("", "a\u{301}1あ", "A\u{301}1あ"),
        ("tr", "iı", "İI"),
        ("az-Latn", "i", "İ"),
        ("grc", "ά", "Ά"),
        ("ell", "ά", "Ά"),
        ("el", "ά", "Α"),
        ("EL-gr", "ά", "Α"),
        ("el_GR", "ά", "Α"),
    ] {
        let mut doc = Doc::default();
        let s = doc.style(&[], lang, |s| s.caps = CapsVariant::AllSmallCaps);
        doc.text(s, text);
        assert_eq!(cased(&doc), want, "{lang}");
    }
    // 大文字にしない値・合成を許さない値なら、写しを作らない
    for (caps, synth) in [
        (CapsVariant::Normal, true),
        (CapsVariant::Unicase, true),
        (CapsVariant::TitlingCaps, true),
        (CapsVariant::SmallCaps, false),
    ] {
        let mut doc = Doc::default();
        let s = doc.style(&[], "el", |s| (s.caps, s.synth_caps) = (caps, synth));
        doc.text(s, "ά");
        let b = budget();
        assert!(CasedText::new(&b, &doc.input()).unwrap().is_none(), "{caps:?}");
    }
}

/// 大文字に写して、結合の記号でなくなる字は下付きのイオタだけで、記号になる字はない（写したあとの字でまとまりを分けるときの約束）。
#[test]
fn only_the_iota_subscript_stops_being_a_mark() {
    let is_mark = |c: char| props(c).category().is_mark();
    for lang in [CaseLang::Root, CaseLang::Turkic] {
        let marks = |c: char| upper(c, lang).as_slice().iter().map(|&u| is_mark(u)).collect::<Vec<_>>();
        let seen: Vec<_> = every_char().filter(|&c| marks(c)[0] != is_mark(c)).collect();
        assert_eq!(seen, ['\u{345}']);
        assert_eq!(upper('\u{345}', lang).as_slice(), ['Ι']);
    }
}

/// 手間は字の数に比例し、1 度の払いは中止の間隔より小さい。
#[test]
fn work_is_linear_and_paid() {
    for unit in ["ή", "η\u{301}", "η\u{2019}", "ᾳ", "άυ", "a", "η ", "\u{301}", "ή."] {
        let work = |n: usize| {
            let mut doc = Doc::default();
            let s = doc.style(&[], "el", |s| s.caps = CapsVariant::SmallCaps);
            doc.text(s, &unit.chars().cycle().take(n).collect::<String>());
            let b = budget();
            CasedText::new(&b, &doc.input()).unwrap().unwrap();
            assert!(b.max_spend() < CANCEL_INTERVAL);
            b.work()
        };
        let (a, b) = (work(3_000), work(6_000));
        assert!(b <= a * 2 + 20_000, "{unit}: {a} {b}");
        assert!(b < 6_000 * 600, "{unit}: {b}");
    }
}

/// 版に入る表を凍らせる：大文字の写しで変わる字と、ギリシャ語の写しが見る字の種類。
#[test]
fn tables_are_frozen() {
    let words = every_char().map(|c| {
        let bits = [
            changes(c, CaseLang::Root),
            changes(c, CaseLang::Turkic),
            is_accent(c),
            is_dropped(c),
            is_cased(c),
            is_case_ignorable(c),
        ];
        bits.iter().fold(0, |w, &b| w << 1 | u32::from(b))
    });
    assert_eq!(digest(words), 8_640_509_794_358_197_565);
}

/// アクセントを落とした母音の後ろに分音記号を足すのは、続けて組む字のすぐ隣だけ（`x` の付いた字の前と、知らない記号の後ろでは足さない。
/// Chrome 159 と同じ）。
#[test]
fn accents_stop_at_the_edge() {
    assert_eq!(greek("άυ"), "ΑΫ");
    assert_eq!(greek("ά|υ"), "ΑΥ");
    assert_eq!(greek("ά\u{20dd}υ"), "Α\u{20dd}Υ");
}

/// 小さな文の手間を、数のまま照らす（払いの抜けを見つけるため）。
#[test]
fn work_of_small_texts() {
    let got = ["ά", "ή", "ή α", "ά\u{301}"].map(|text| {
        let mut doc = Doc::default();
        let s = doc.style(&[], "el", |s| s.caps = CapsVariant::SmallCaps);
        doc.text(s, text);
        let b = budget();
        CasedText::new(&b, &doc.input()).unwrap();
        b.work()
    });
    assert_eq!(got, [583, 583, 1_499, 1_033]);
}
