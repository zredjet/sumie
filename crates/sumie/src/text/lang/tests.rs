//! 言語の札の写しの試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use super::*;
use crate::budget::CANCEL_INTERVAL;
use crate::cancel::Never;
use crate::error::Stage;
use crate::text::tests::digest;

fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, 1 << 40, 1 << 30, &Never)
}

/// 札を `>` でつないだもの（空は `-`）。
fn tags(lang: &str) -> String {
    let t = font_langs(&budget(), lang.as_bytes()).unwrap();
    let v: Vec<_> = t.as_slice().iter().map(|t| String::from_utf8_lossy(&t.0).trim().to_string()).collect();
    if v.is_empty() { "-".to_string() } else { v.join(">") }
}

/// `hb-shape` 15.2.0 で、試す順の全部を読んだもの。
#[rustfmt::skip]
const ORDERED: [(&str, &str); 106] = [
    ("zh-HK", "ZHH"), ("zh-MO", "ZHTM>ZHH"), ("zh-Hant-HK", "ZHH"), ("zh-Hant-MO", "ZHTM>ZHH"), ("zh-yue", "ZHH"),
    ("yue", "ZHH"), ("zh-TW", "ZHT"), ("zh-Hant", "ZHT"), ("zh", "ZHS"), ("zh-Hans", "ZHS"), ("zh-Hans-HK", "ZHS"),
    ("cmn-HK", "ZHH"), ("cmn-MO", "ZHTM>ZHH"), ("lzh", "ZHT"), ("nan-Hant", "ZHT"), ("ga-Latg", "IRT"), ("ro-MD", "MOL>ROM"),
    ("mo", "MOL>ROM"), ("oc-provenc", "PRO"), ("syr-Syre", "SYRE"), ("syr-Syrj", "SYRJ"), ("syr-Syrn", "SYRN"),
    ("mnw-TH", "MONT"), ("mnw", "MON>MONT"), ("hy-arevmda", "HYE"), ("hyw", "HYE"), ("hy", "HYE0>HYE"), ("el-polyton", "PGR"),
    ("en-fonipa", "IPPH"), ("ar-fonipa", "IPPH"), ("no-bok", "NOR"), ("no-nyn", "NYN"), ("i-navajo", "NAV>ATH"),
    ("sh", "BOS>HRV>SRB"), ("tw", "TWI>AKA"), ("bi", "BIS>CPP"), ("id", "IND>MLY"), ("in", "IND>MLY"), ("iu", "INU>INUK"),
    ("nv", "NAV>ATH"), ("ml", "MAL>MLR"),
    // 広東語と文語には、簡体の文字体系だけが効く
    ("yue-MO", "ZHH"), ("yue-TW", "ZHH"), ("yue-Hans-MO", "ZHS"), ("lzh-HK", "ZHT"), ("lzh-MO", "ZHT"), ("lzh-Hans-TW", "ZHS"),
    // 大文字にした札が別の言語のもの・後ろの札があるもの
    ("rom", "ROY"), ("bgr", "QIN"), ("ksh", "KSH0"), ("min", "MIN>MLY"), ("acy", "ACY>ARA"), ("azb", "AZB>AZE"),
    ("chp", "CHP>SAY>ATH"), ("scs", "SCS>SLA>ATH"), ("xsl", "SSL>SLA>ATH"), ("dv", "DIV>DHV"), ("ga", "IRI>IRT"), ("ko", "KOR>KOH"),
    // すぐ次の部分が 3 文字の言語
    ("ar-ary", "MOR>ARA"), ("zh-min-nan", "ZHS"), ("zh-min", "ZHS"), ("no-bok-NO", "BOK"), ("en-deu", "DEU"), ("zh-yue-MO", "ZHTM>ZHH"),
    // どの言語でも効く部分
    ("ka-Geok", "KGE"), ("aii-Syrn", "SYRN"), ("en-provenc", "PRO"), ("en-arevmda-fonipa", "HYE"), ("el-polyton-fonnapa", "APPH"),
    ("en-Syrn-Syre", "SYRE"), ("en-provenc-arevmda", "HYE"), ("en-Geok-fonupa", "UPPH"), ("ka-GE-Geok", "KGE"),
    // 右から左かつながる文字で書く言語と、手元の書体が持つ札（大文字にした札は、別の言語のものなら使わない）
    ("mnc", "MCH"), ("sjo", "SIB"), ("xal", "KLM>TOD"), ("xwo", "TOD"), ("khk", "MNG"), ("mng", "-"), ("ckb", "KUR"), ("kmr", "KUR"),
    ("nqo", "NKO"), ("aii", "SWA>SYR"), ("syc", "SYR"), ("ydd", "JII"), ("pbt", "PAS"), ("bal", "BLI"), ("lad", "JUD"), ("lah", "-"),
    ("fuf", "FTA>FUL"), ("fuv", "FUV>FUL"), ("taq", "TAQ>TMH>BBR"), ("kab", "KAB0>BBR"), ("kar", "KRN"), ("chn", "CPP"),
    // 大文字にした札が先で、仲間の札が後ろにあるもの
    ("ksw", "KSW>KRN"), ("blk", "BLK>KRN"), ("kht", "KHT>KHN"), ("krc", "KAR>BAL"), ("emk", "EMK>MNK"), ("zgh", "ZGH>BBR"),
    ("tmh", "TMH>BBR"), ("blg", "IBA"), ("sam", "PAA"), ("tod", "TOD0"),
];

/// `hb-shape` 15.2.0 で、最初に試す札だけを読んだもの（読む書体に、言語の表で使う札の全部を入れた。そこに札のない `zho`・`jpn` などの
/// 答えは「なし」と読め、大文字にした札と見分けられないので、ここに入れない）。
#[rustfmt::skip]
static FIRST: [(&str, &str); 150] = [
    ("zh-CN", "ZHS"), ("zh-SG", "ZHS"), ("zh-Hant-TW", "ZHT"), ("zh-Hans-TW", "ZHS"), ("zh-Latn", "ZHS"), ("zh-Hant-CN", "ZHT"),
    ("zh-min-nan", "ZHS"), ("zh_TW", "ZHT"), ("zh_Hant", "ZHT"), ("ZH-hk", "ZHH"), ("zh-HK-x-a", "ZHH"),
    ("zh-Hant-x-foo", "ZHT"), ("zh-Bopo", "ZHS"), ("cmn-Hant", "ZHT"), ("cmn-TW", "ZHT"), ("yue-Hans", "ZHS"),
    ("yue-Hant", "ZHH"), ("nan", "ZHS"), ("nan-TW", "ZHT"), ("hak-TW", "ZHT"), ("hak-Hant", "ZHT"), ("wuu-Hant", "ZHT"),
    ("lzh-Hans", "ZHS"), ("chi", "CHI"), ("ja", "JAN"),
    ("ja-JP", "JAN"), ("ja-Latn", "JAN"), ("ja-JP-hepburn", "JAN"), ("ko-KP", "KOR"), ("kor", "KOR"), ("en-US-fonipa", "IPPH"),
    ("und-fonipa", "IPPH"), ("en-fonnapa", "APPH"), ("en-fonupa", "UPPH"), ("el-GR-polyton", "PGR"), ("el-monoton", "ELL"),
    ("ell", "ELL"), ("ga-IE-Latg", "IRI"), ("ro-RO", "ROM"), ("mo-MD", "MOL"),
    ("sr-Latn", "SRB"), ("sr-Cyrl", "SRB"), ("sr-Latn-RS", "SRB"), ("sr-ME", "SRB"), ("sh-Latn", "BOS"),
    ("hr-Cyrl", "HRV"), ("oc-FR", "OCI"), ("syr", "SYR"), ("hy-arevela", "HYE0"), ("hye", "HYE"), ("nl-BE", "NLD"),
    ("nld", "NLD"), ("tr-TR", "TRK"), ("tr-CY", "TRK"), ("az-Arab", "AZE"), ("az-Cyrl", "AZE"),
    ("crh", "CRT"), ("kk-Arab", "KAZ"), ("uz-Cyrl", "UZB"), ("pa-Arab", "PAN"), ("pa-PK", "PAN"), ("ur-PK", "URD"),
    ("mr-IN", "MAR"), ("hi-IN", "HIN"), ("sa-IN", "SAN"), ("ne-NP", "NEP"), ("ks-Deva", "KSH"), ("sd-Deva", "SND"),
    ("bg-BG", "BGR"), ("mk-MK", "MKD"), ("se-NO", "NSM"), ("sms", "SKS"),
    ("x-default", "-"), ("i-default", "-"), ("i-lux", "LTZ"), ("i-klingon", "-"), ("nb-NO", "NOR"),
    ("iu-Cans", "INU"), ("iu-Latn", "INU"), ("ike", "INU"), ("a", "-"), ("abcd", "-"),
    ("zh-Hant-SG", "ZHT"), ("zh-Hans-MO", "ZHS"), ("zh-HK-Hant", "ZHH"), ("zh-x-HK", "ZHS"), ("zh-Hani-HK", "ZHH"),
    ("zh-a-HK", "ZHS"), ("zh-CN-HK", "ZHH"), ("zh-cmn-HK", "ZHH"), ("zh-cmn-Hant", "ZHS"), ("zh-gan", "ZHS"),
    ("zh-gan-HK", "ZHH"), ("gan-HK", "ZHH"), ("gan-Hant", "ZHT"), ("hak-HK", "ZHH"), ("yue-HK", "ZHH"), ("yue-CN", "ZHH"),
    ("yue-Hans-HK", "ZHS"), ("lzh-Hant", "ZHT"), ("wuu-HK", "ZHH"), ("wuu-TW", "ZHT"), ("wuu-MO", "ZHTM"), ("hsn-Hant", "ZHT"),
    ("cdo-TW", "ZHT"), ("czh-Hant", "ZHT"), ("ga-Latg-IE", "IRT"), ("ro-Latn-MD", "MOL"), ("ro-MD-x", "MOL"), ("mo-RO", "MOL"),
    ("hy-AM-arevmda", "HYE"), ("hy-Armn-arevmda", "HYE"), ("oc-FR-provenc", "PRO"), ("oc-provenc-x", "PRO"),
    ("syr-SY-Syre", "SYRE"), ("syr-Syre-SY", "SYRE"), ("mnw-MM", "MON"), ("mnw-Mymr-TH", "MONT"), ("el-Grek-polyton", "PGR"),
    ("en-fonipax", "ENG"), ("en-xfonipa", "ENG"), ("en-fonipa-x", "IPPH"), ("fonipa", "-"), ("de-x-fonipa", "DEU"),
    ("en-a-fonipa", "ENG"), ("sr-Latn-fonipa", "IPPH"), ("zh-Hant-fonipa", "IPPH"), ("ja-fonnapa-fonipa", "APPH"),
    ("ja-fonipa-polyton", "PGR"), ("no-NO", "NOR"), ("no-bokk", "NOR"), ("no-nynorsk", "NOR"), ("zh-min", "ZHS"),
    ("zh-xiang", "ZHS"), ("zh-guoyu", "ZHS"), ("zh-hakka", "ZHS"), ("en--US", "ENG"), ("-en", "-"),
    ("en-", "ENG"), ("tr_", "TRK"), ("TR-tr", "TRK"), ("hy-Latn", "HYE0"), ("i-lux-a", "-"), ("i-navajo-x", "-"),
    ("i-hak", "ZHS"), ("i-mingo", "-"), ("cmn", "ZHS"), ("cmn-Hans-TW", "ZHS"),
    ("zh-Hant-Hans", "ZHT"), ("zh-Hans-Hant", "ZHS"),
];

#[test]
fn matches_the_measured_tags() {
    let bad: Vec<_> = ORDERED.iter().filter(|(l, want)| tags(l) != *want).map(|(l, w)| (l, w, tags(l))).collect();
    assert!(bad.is_empty(), "{bad:?}");
    let first = |l: &str| tags(l).split('>').next().unwrap().to_string();
    let bad: Vec<_> = FIRST.iter().filter(|(l, want)| first(l) != *want).map(|(l, w)| (l, w, tags(l))).collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn table_is_sorted_and_well_formed() {
    assert!(LANGS.windows(2).all(|w| w[0].0 < w[1].0));
    assert!(CHINESE.windows(2).all(|w| w[0] < w[1]));
    for (k, v) in LANGS {
        assert!(v.len() % 4 == 0 && v.len() <= 4 * MAX_LANG_TAGS, "{k:?}");
        assert!(v.iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b' '), "{k:?}");
    }
}

#[test]
fn letters_and_odd_shapes() {
    assert_eq!(tags(""), "-");
    assert_eq!(tags("JA"), "JAN");
    assert_eq!(tags("Zh_hAnT"), "ZHT");
    // 表にない 3 文字は、大文字にしたものを札とみる
    assert_eq!(tags("aab"), "AAB");
    assert_eq!(tags("a1b"), "-");
    assert_eq!(tags("日本"), "-");
    assert_eq!(tags("ja-verylongsubtag-fonipa"), "IPPH");
    // `zh-min-nan` は、それで全体のときだけの古い札
    assert_eq!(tags("zh-min-nan").split('>').next().unwrap(), "ZHS");
    assert_eq!(tags("zh-min-nan-tw").split('>').next().unwrap(), "ZHT");
    // 書体の札でなく言語の名前なので、`jan` は日本語でない
    assert_eq!(tags("jan"), "-");
}

/// 英数字・`-`・`_` でない字から後ろは読まない（Chrome 159 の、`GSUB` の札ごとに字形の違う書体での答え）。
#[test]
fn a_tag_ends_at_an_odd_character() {
    for (lang, want) in [
        ("ja ", "JAN"),
        ("ja.UTF-8", "JAN"),
        ("ja;q=1", "JAN"),
        ("ja\u{a0}", "JAN"),
        ("en,ja", "ENG"),
        ("tr.x", "TRK"),
        ("zh-TW ", "ZHT"),
        ("zh_TW.UTF-8", "ZHT"),
        ("ja_JP.UTF-8", "JAN"),
        ("i-navajo.x", "NAV"),
        ("i-lux ", "LTZ"),
        ("i-lux-x", "-"),
        ("i.lux", "-"),
        ("en.fonipa", "ENG"),
        // 頭に付くと、札がない
        (" ja", "-"),
        ("(ja)", "-"),
        ("あja", "-"),
    ] {
        assert_eq!(tags(lang).split('>').next().unwrap(), want, "{lang:?}");
    }
}

#[test]
fn work_follows_the_length() {
    let work = |n: usize| {
        let b = budget();
        font_langs(&b, &b"en-abc".repeat(n)).unwrap();
        assert!(b.max_spend() < CANCEL_INTERVAL);
        b.work()
    };
    assert!(work(200_000) <= work(100_000) * 2 + 1_000);
    assert!(work(100_000) >= 600_000);
    // 空の部分ばかりでも、部分ごとに払う
    let b = budget();
    font_langs(&b, &b"-".repeat(200_000)).unwrap();
    assert!(b.max_spend() < CANCEL_INTERVAL && b.work() >= 200_000 * cost::LANG_PART);
}

/// 版に入る表を凍らせる：2 文字と 3 文字の札の全部と、知っている部分の組。
#[test]
fn tables_are_frozen() {
    let letters = || (b'a'..=b'z').map(char::from);
    let two = letters().flat_map(|a| letters().map(move |b| format!("{a}{b}")));
    let three = letters().flat_map(|a| letters().flat_map(move |b| letters().map(move |c| format!("{a}{b}{c}"))));
    let parts = [
        "HK", "MO", "TW", "SG", "MD", "TH", "Hans", "Hant", "Latg", "Syre", "Syrj", "Syrn", "arevmda", "polyton",
        "provenc", "fonipa", "fonnapa", "fonupa", "bok", "nyn", "yue", "x-hk",
    ];
    let heads =
        ["zh", "cmn", "yue", "nan", "lzh", "hak", "wuu", "ga", "ro", "oc", "syr", "mnw", "hy", "el", "en", "no", "art"];
    let joined = heads.iter().flat_map(|h| parts.iter().map(move |p| format!("{h}-{p}")));
    let b = budget();
    let words = two.chain(three).chain(joined).flat_map(|tag| {
        let t = font_langs(&b, tag.as_bytes()).unwrap();
        let tags: Vec<_> = t.as_slice().iter().map(|t| u32::from_be_bytes(t.0)).collect();
        [tags.len() as u32].into_iter().chain(tags)
    });
    assert_eq!(digest(words), 338_619_292_834_268_509);
}
