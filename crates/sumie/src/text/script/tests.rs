//! 文字の種類の区切りの試験。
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
use crate::text::tests::{digest, every_char};
use crate::unicode::mirror;

fn budget(work: u64) -> Budget<'static> {
    Budget::new(Stage::Build, work, 1 << 30, &Never)
}

/// 「札:字の数」を空白でつないだもの。
fn runs(text: &str) -> String {
    let b = budget(1 << 40);
    let mut out = MVec::new(&b);
    script_runs(&b, &text.chars().collect::<Vec<_>>(), |&c| c, (|_| false, false), &mut out).unwrap();
    let mut from = 0;
    let mut parts = Vec::new();
    for r in out.as_slice() {
        let tag = font_scripts(r.script).as_slice()[0].0;
        parts.push(format!("{}:{}", String::from_utf8_lossy(&tag).trim(), r.end - from));
        from = r.end;
    }
    assert_eq!(from as usize, text.chars().count(), "{text}");
    parts.join(" ")
}

/// Chrome 159 で、種類の札ごとに送りの違う書体を使って読んだ区切り（後ろの 120 行は種つきの乱数の文）。
#[rustfmt::skip]
static CHROME: [(&str, &str); 183] = [
    (".a", "latn:2"),
    ("1.", "latn:2"),
    ("A1.漢", "latn:3 hani:1"),
    ("漢1.A", "hani:3 latn:1"),
    ("(漢)A", "hani:3 latn:1"),
    ("A(漢)B", "latn:2 hani:1 latn:2"),
    ("漢(A)字", "hani:2 latn:1 hani:2"),
    ("「A」あ", "bopo:1 latn:1 bopo:1 kana:1"),
    ("あ「A」い", "kana:2 latn:1 kana:2"),
    ("A「あ」B", "latn:1 kana:3 latn:1"),
    ("。A", "bopo:1 latn:1"),
    ("A。あ", "latn:1 kana:2"),
    ("あアー漢", "kana:3 hani:1"),
    ("ーA", "kana:1 latn:1"),
    ("Aーあ", "latn:1 kana:2"),
    ("A・あ", "latn:1 kana:2"),
    ("Aя", "latn:1 cyrl:1"),
    ("αA", "grek:1 latn:1"),
    ("“漢”A", "hani:3 latn:1"),
    ("A“漢”", "latn:2 hani:2"),
    ("5漢", "hani:2"),
    ("€A", "latn:2"),
    ("한漢", "hang:1 hani:1"),
    ("ㄅ漢", "bopo:1 hani:1"),
    ("々A", "hani:1 latn:1"),
    ("〆A", "latn:2"),
    ("㍻A", "latn:2"),
    ("A㍻あ", "latn:2 kana:1"),
    ("〆", "hani:1"),
    ("：", "DFLT:1"),
    ("：：", "DFLT:2"),
    ("1：", "DFLT:2"),
    ("“", "latn:1"),
    ("““", "latn:2"),
    ("é“", "latn:2"),
    ("…☎", "DFLT:2"),
    ("—漢", "hani:2"),
    ("ā“", "latn:2"),
    ("漢（A（あ）B）字", "hani:2 latn:1 kana:3 latn:1 kana:1 hani:1"),
    ("漢(A(あ)B)字", "hani:2 latn:2 kana:1 latn:3 hani:1"),
    ("漢(A(あ)я)字", "hani:2 latn:2 kana:1 latn:1 cyrl:1 latn:1 hani:1"),
    ("A(я(漢)ก)ก)", "latn:2 cyrl:2 hani:1 cyrl:1 thai:1 cyrl:1 thai:1 cyrl:1"),
    ("あ(漢)A", "kana:2 hani:2 latn:1"),
    ("漢(あ)A", "hani:2 kana:2 latn:1"),
    ("한(漢)A", "hang:2 hani:1 hang:1 latn:1"),
    ("漢(한)A", "hani:2 hang:1 hani:1 latn:1"),
    ("(漢A)я", "hani:2 latn:1 hani:1 cyrl:1"),
    ("A（漢）B", "latn:1 hani:3 latn:1"),
    ("A(漢)B", "latn:2 hani:1 latn:2"),
    ("A[(漢)]B", "latn:3 hani:1 latn:3"),
    ("A[(漢я]B", "latn:3 hani:1 cyrl:1 latn:2"),
    ("A(漢)я)", "latn:2 hani:1 latn:1 cyrl:1 latn:1"),
    ("한（A", "hang:2 latn:1"),
    ("「한", "hang:2"),
    ("（ᠠ", "bopo:1 mong:1"),
    ("、ᠠ", "mong:2"),
    ("A[(((((((((((((((((((((((((((((((漢]", "latn:33 hani:1 latn:1"),
    ("A[((((((((((((((((((((((((((((((漢]", "latn:32 hani:1 latn:1"),
    ("A[((((((((((((((((((((((((((((((((((((((((漢]", "latn:42 hani:2"),
    ("A\u{2329}漢〉", "latn:1 hani:3"),
    ("A“漢”", "latn:2 hani:2"),
    ("A«漢»", "latn:2 hani:2"),
    ("A｟漢｠", "latn:1 hani:3"),
    ("A❪漢❫", "latn:2 hani:1 latn:1"),
    ("漢Aア)ㄅーー〆", "hani:1 latn:1 kana:2 bopo:1 kana:3"),
    ("(1あア：)", "kana:6"),
    ("漢—：ก、」「", "hani:3 thai:1 bopo:3"),
    ("[ア。・1”)11Aㄅあ", "kana:9 latn:1 bopo:1 kana:1"),
    ("ア〆ア々漢ー。 ・（", "kana:3 hani:2 kana:5"),
    (")アあ」", "kana:4"),
    ("漢「я漢1“", "hani:2 cyrl:1 hani:3"),
    ("アA 漢漢アAーA゛あㄅア", "kana:1 latn:2 hani:2 kana:1 latn:1 kana:1 latn:1 kana:2 bopo:1 kana:1"),
    ("1ㄅ漢A、漢。゛々㍻[", "bopo:2 hani:1 latn:1 hani:3 kana:1 hani:3"),
    ("：゛AAあ・한”・“", "kana:2 latn:2 kana:2 hang:4"),
    ("（я、ア“", "bopo:1 cyrl:1 kana:3"),
    ("กあ”ーก〆ア「Aя", "thai:1 kana:3 thai:2 kana:2 latn:1 cyrl:1"),
    ("々”々）", "hani:4"),
    ("「ア1「ア한、漢한한ㄅ(", "kana:5 hang:2 hani:1 hang:2 bopo:2"),
    ("(々]、ㄅア々あ）я", "hani:4 bopo:1 kana:1 hani:1 kana:2 cyrl:1"),
    ("—アA゛漢A“ア", "kana:2 latn:1 kana:1 hani:1 latn:2 kana:1"),
    ("1」：ア）ア漢한漢アー1", "kana:6 hani:1 hang:1 hani:1 kana:3"),
    ("。”」яก）한あ゛", "bopo:3 cyrl:1 thai:2 hang:1 kana:2"),
    ("（あ〆㍻)ㄅ〆あ", "kana:5 bopo:2 kana:1"),
    ("A〆1(", "latn:4"),
    ("漢・“）ア[漢ア㍻ㄅ゛)", "hani:4 kana:2 hani:1 kana:2 bopo:1 kana:2"),
    ("— 」A)", "bopo:3 latn:2"),
    ("㍻[アあAア한ー", "kana:4 latn:1 kana:1 hang:1 kana:1"),
    ("(゛))漢」〆〆あ", "kana:4 hani:4 kana:1"),
    ("AA〆ア[ア", "latn:3 kana:3"),
    ("—あ）я[", "kana:3 cyrl:2"),
    ("」。㍻яア漢）：", "bopo:3 cyrl:1 kana:1 hani:3"),
    ("〆）゛กก々あ漢、(—：あㄅ", "kana:3 thai:2 hani:1 kana:1 hani:5 kana:1 bopo:1"),
    ("한漢アя", "hang:1 hani:1 kana:1 cyrl:1"),
    ("㍻ア、㍻กあー", "kana:4 thai:1 kana:2"),
    ("한あア한。㍻（", "hang:1 kana:2 hang:4"),
    ("—「「漢я)", "hani:4 cyrl:2"),
    ("ㄅAㄅA々〆」、", "bopo:1 latn:1 bopo:1 latn:1 hani:4"),
    ("゛ก1)：“あ〆ㄅ1", "kana:1 thai:5 kana:2 bopo:2"),
    ("]A)漢)ア㍻กア", "latn:3 hani:2 kana:2 thai:1 kana:1"),
    ("ㄅ“漢A「]あア）я。Aя", "bopo:2 hani:1 latn:1 kana:5 cyrl:1 bopo:1 latn:1 cyrl:1"),
    ("あ한㍻ กア（1я。", "kana:1 hang:3 thai:1 kana:3 cyrl:1 bopo:1"),
    (")ㄅㄅ〆㍻〆한", "bopo:6 hang:1"),
    ("漢A）」Aー)A", "hani:1 latn:2 bopo:1 latn:1 kana:2 latn:1"),
    ("Aあ、A゛—」AAアア", "latn:1 kana:2 latn:1 kana:3 latn:2 kana:2"),
    ("漢ア、A（я㍻“я(한", "hani:1 kana:2 latn:1 bopo:1 cyrl:5 hang:1"),
    ("Aあ」“)々ก漢", "latn:1 kana:4 hani:1 thai:1 hani:1"),
    ("あ・Aア・アあ々）", "kana:2 latn:1 kana:4 hani:2"),
    ("ア漢々（—", "kana:1 hani:4"),
    ("゛漢—ア：я1㍻ㄅ：", "kana:1 hani:2 kana:2 cyrl:3 bopo:2"),
    ("）한ก“)ア한”」])", "hang:2 thai:3 kana:1 hang:5"),
    ("”яกー、ア я”—1한한", "cyrl:2 thai:1 kana:4 cyrl:4 hang:2"),
    ("々：]㍻ア「あ」㍻A（漢「A", "hani:4 kana:5 latn:1 hani:3 latn:1"),
    ("ㄅ[」あ1（、、 〆", "bopo:3 kana:7"),
    ("あก]]゛", "kana:1 thai:3 kana:1"),
    ("、)AA゛", "bopo:2 latn:2 kana:1"),
    ("ㄅ]あア漢漢A한あㄅ)", "bopo:2 kana:2 hani:2 latn:1 hang:1 kana:1 bopo:2"),
    ("กㄅ”한한漢AアกกA々", "thai:1 bopo:2 hang:2 hani:1 latn:1 kana:1 thai:2 latn:1 hani:1"),
    ("あ漢ーA漢々漢я", "kana:1 hani:1 kana:1 latn:1 hani:3 cyrl:1"),
    ("Aㄅㄅ(。」—", "latn:1 bopo:6"),
    ("“AAあ漢ㄅ ア", "latn:3 kana:1 hani:1 bopo:2 kana:1"),
    ("：〆—・", "bopo:4"),
    ("〆・漢）漢", "hani:5"),
    ("—กA한Aあ㍻”", "thai:2 latn:1 hang:1 latn:1 kana:3"),
    ("（(ꀀ｢A）漢ꀀ」한{⦅한(", "yi:4 latn:1 yi:1 hani:1 yi:2 hang:5"),
    ("(アㄅ（ㄅ｢〉⦅", "kana:2 bopo:6"),
    ("あกA한ꀀ〈(漢ㄅ｢｣Aꀀ", "kana:1 thai:1 latn:1 hang:1 yi:3 hani:1 bopo:3 latn:1 yi:1"),
    ("ㄅㄅ}ก[", "bopo:3 thai:2"),
    ("ก{⦆A（｢한｣ア漢⦅⦅", "thai:3 latn:1 hang:4 kana:1 hani:3"),
    ("ꀀ한я(1｣)한ア漢ก", "yi:1 hang:1 cyrl:3 bopo:1 cyrl:1 hang:1 kana:1 hani:1 thai:1"),
    ("漢ㄅ{⦆ꀀ한ก", "hani:1 bopo:3 yi:1 hang:1 thai:1"),
    ("」)한⦆Aあ한", "hang:4 latn:1 kana:1 hang:1"),
    ("）〈กア(⦅あ", "bopo:2 thai:1 kana:4"),
    ("〉{1あ}", "kana:5"),
    ("[[）ก}｢漢漢あ⦅", "thai:5 hani:3 kana:2"),
    ("ꀀ)漢กяア｢〉한ア", "yi:2 hani:1 thai:1 cyrl:1 kana:3 hang:1 kana:1"),
    ("〈漢)）アあ", "hani:4 kana:2"),
    ("{（{｣ア漢)]「〈]", "kana:5 hani:6"),
    ("1한あ｣{ก〈}漢ア漢｢", "hang:2 kana:3 thai:1 bopo:2 hani:1 kana:1 hani:2"),
    ("A1⦆｣）", "latn:3 bopo:2"),
    ("1漢)ก(）]1ก〉한", "hani:3 thai:6 hang:2"),
    ("ア{）{яя「ア（｣", "kana:4 cyrl:2 kana:4"),
    ("한)ꀀ(กя漢", "hang:2 yi:2 thai:1 cyrl:1 hani:1"),
    ("あ)｢〈1｣Aア（я⦆AA{", "kana:6 latn:1 kana:2 cyrl:2 latn:3"),
    ("｢「ก」한アア}ก）)", "bopo:2 thai:1 bopo:1 hang:1 kana:3 thai:3"),
    ("}Aア⦆]한한「｢}한〈」ア", "latn:2 kana:3 hang:8 kana:1"),
    (")｣⦆]11", "bopo:6"),
    ("Aあ漢한1⦆한〉я", "latn:1 kana:1 hani:1 hang:5 cyrl:1"),
    ("[A〈ꀀ｢}1」яя⦆", "latn:2 yi:6 cyrl:3"),
    ("ㄅ}あ)」한한〈アあ", "bopo:2 kana:3 hang:3 kana:2"),
    ("（)я漢あ漢）я", "bopo:2 cyrl:1 hani:1 kana:1 hani:2 cyrl:1"),
    ("ꀀアA⦅〉「｢ก{한)）{한", "yi:1 kana:1 latn:2 bopo:3 thai:2 hang:5"),
    ("ꀀ「あ⦅「｣[([[〈あ", "yi:2 kana:10"),
    ("（）}〉", "bopo:4"),
    ("(한〉あ한", "hang:3 kana:1 hang:1"),
    ("한(）｣あ「漢[я", "hang:4 kana:2 hani:2 cyrl:1"),
    ("〈あя]", "kana:2 cyrl:2"),
    ("）한⦆ก｢」｢〈яก", "hang:3 thai:1 bopo:4 cyrl:1 thai:1"),
    ("()한[ก「〉あกア", "hang:4 thai:1 kana:3 thai:1 kana:1"),
    ("ก한）｢])漢((]", "thai:1 hang:5 hani:4"),
    ("あ){{]⦆⦅", "kana:7"),
    (")한〈กกя〉あ", "hang:3 thai:2 cyrl:1 hang:1 kana:1"),
    ("アA〈ก」（ก}1", "kana:1 latn:1 bopo:1 thai:1 bopo:2 thai:3"),
    (")ꀀアア[]A한ꀀ「я」（", "yi:2 kana:4 latn:1 hang:1 yi:2 cyrl:1 yi:2"),
    ("{ꀀアㄅあก}あ〈ก", "yi:2 kana:1 bopo:1 kana:1 thai:1 yi:1 kana:2 thai:1"),
    ("漢ア（あก）(｣{A(]{", "hani:1 kana:3 thai:1 kana:4 latn:4"),
    ("⦅ꀀ〈([я1｣｣", "yi:5 cyrl:2 bopo:2"),
    ("漢漢）한漢⦅[漢）あ⦆)〈", "hani:3 hang:1 hani:5 kana:4"),
    ("1「(⦅｢）я（ก]AA(ア", "bopo:6 cyrl:1 bopo:1 thai:2 latn:3 kana:1"),
    ("A(ㄅꀀA〈〉漢ꀀ漢[」〈{", "latn:2 bopo:1 yi:1 latn:1 hani:3 yi:1 hani:5"),
    ("}｣ア]ꀀ（〉한⦅)[1〈あ", "kana:4 yi:3 hang:6 kana:1"),
    ("([〈(⦆[1「〉", "bopo:9"),
    ("ア〈「⦆", "kana:4"),
    ("〉あA」ㄅ｣", "kana:2 latn:1 bopo:3"),
    ("1ㄅ漢[AA한", "bopo:2 hani:2 latn:2 hang:1"),
    ("⦅กㄅꀀ〉ꀀ」」", "thai:2 bopo:1 yi:5"),
    ("あ한漢あ「ア]", "kana:1 hang:1 hani:1 kana:4"),
    ("[ア}ก〈ア⦅", "kana:3 thai:1 kana:3"),
    ("」}я〉ㄅ}あ]）〈한", "bopo:2 cyrl:1 bopo:3 kana:4 hang:1"),
    ("漢ꀀ{｣「ꀀ⦅あя{」", "hani:1 yi:6 kana:1 cyrl:2 yi:1"),
    ("Aあяก⦆ꀀ漢[）あ)｢[ก", "latn:1 kana:1 cyrl:1 thai:2 yi:1 hani:3 kana:4 thai:1"),
    ("ㄅ[「한ก한я}[[｢", "bopo:3 hang:1 thai:1 hang:1 cyrl:4 bopo:1"),
    ("[[ㄅก(漢)あ]A⦆", "bopo:3 thai:2 hani:1 thai:1 kana:2 latn:2"),
    ("한A〈1ㄅああก⦆", "hang:1 latn:1 bopo:3 kana:2 thai:2"),
];

#[test]
fn runs_match_chrome() {
    let bad: Vec<_> = CHROME.iter().filter(|(t, want)| runs(t) != *want).map(|(t, w)| (t, w, runs(t))).collect();
    assert!(bad.is_empty(), "{} 件：{bad:#?}", bad.len());
}

/// 結合の記号（Chrome 159）。種類の決まった字に付いた記号は、何も変えない。数字・空白・括弧に付いた記号は、その字の種類になる。
#[test]
fn marks_match_chrome() {
    for (text, want) in [
        ("漢\u{301}漢", "hani:3"),
        ("漢\u{342}漢", "hani:3"),
        ("A\u{3099}漢", "latn:2 hani:1"),
        ("(\u{342})A", "grek:3 latn:1"),
        ("(\u{342})漢", "grek:3 hani:1"),
        ("(\u{301})漢", "cher:3 hani:1"),
        ("(\u{3099})A", "kana:3 latn:1"),
        ("(\u{20f0})A", "latn:4"),
        ("1\u{342}A", "grek:2 latn:1"),
        ("漢1\u{342}A", "hani:1 grek:2 latn:1"),
        ("1\u{301}漢", "cher:2 hani:1"),
        ("A1\u{301}", "latn:3"),
        ("A1\u{3099}A", "latn:1 kana:2 latn:1"),
        ("漢1\u{301}漢", "hani:1 cher:2 hani:1"),
        ("漢 \u{301}", "hani:1 cher:2"),
        ("я1\u{483}я", "cyrl:4"),
        // 頭の記号・2 つ目の記号・使う種類の決まりがない記号の後ろの記号は、何も決めない
        ("\u{301}漢", "hani:2"),
        ("\u{342}\u{342}A", "latn:3"),
        ("1\u{301}\u{342}A", "latn:4"),
        ("1\u{342}\u{301}A", "grek:3 latn:1"),
        ("1\u{332}\u{342}A", "latn:4"),
        ("A1\u{200d}\u{342}A", "latn:5"),
        ("漢1\u{332}漢", "hani:4"),
        // 使う種類がいくつか決まっている字に付いた記号は、何も変えない
        ("A。\u{3099}", "latn:1 bopo:2"),
        ("漢。\u{342}", "hani:3"),
        ("A「\u{342}A", "latn:1 bopo:2 latn:1"),
        // 種類が 1 つだけの共通の字・全角の開き括弧・同じ並びの中の対の閉じ括弧は、数字と同じ
        ("漢〆\u{342}A", "hani:1 grek:2 latn:1"),
        ("漢（\u{342}A", "hani:1 grek:2 latn:1"),
        ("(A)\u{342}A", "latn:2 grek:2 latn:1"),
        ("я(A)\u{342}A", "cyrl:2 latn:1 cyrl:2 latn:1"),
        ("(\u{3099}漢)A", "kana:2 hani:2 latn:1"),
        ("漢(\u{3099}A)漢", "hani:1 kana:2 latn:1 kana:1 hani:1"),
        ("〆A", "latn:2"),
        ("1〆漢", "hani:3"),
    ] {
        assert_eq!(runs(text), want, "{text:?}");
    }
    // 自分の種類を持つ括弧（チベット文字・オガム文字）は、対を探さず、いつも自分の種類
    assert_eq!(runs("ཀ༺ཀ༻ཀ"), "tibt:5");
    assert_eq!(runs("A༺A༻A"), "latn:1 tibt:1 latn:1 tibt:1 latn:1");
    assert_eq!(runs("ᚐ᚛ᚐ᚜ᚐ"), "ogam:5");
    // まとまりの途中では切らない（Chrome は、ここで切る）
    assert_eq!(runs("A\u{e48}ก"), "latn:2 thai:1");
}

#[test]
fn every_set_in_the_table_has_a_listed_winner() {
    // 表にない順で選ぶことがない（番号の順は版で変わる）
    for c in ('\0'..=char::MAX).filter(|&c| props(c).scripts().nth(1).is_some()) {
        let own = props(c).script();
        let decided = own != Script::COMMON && own != Script::INHERITED;
        assert!(decided || props(c).scripts().any(|s| ORDER.contains(&kana(s))), "{:04x}", u32::from(c));
    }
    for (tag, s) in ORDER_TAGS.iter().zip(ORDER) {
        assert_eq!(s.tag(), *tag);
    }
    for (s, tag) in [
        (Script::BOPO, b"Bopo"),
        (Script::HANG, b"Hang"),
        (Script::HANI, b"Hani"),
        (Script::HIRA, b"Hira"),
        (Script::KANA, b"Kana"),
        (Script::LATN, b"Latn"),
        (Script::YIII, b"Yiii"),
    ] {
        assert_eq!(s.tag(), *tag);
    }
}

#[test]
fn font_tags() {
    let tags = |c: char| {
        let t = font_scripts(props(c).script());
        t.as_slice().iter().map(|t| String::from_utf8_lossy(&t.0).into_owned()).collect::<Vec<_>>().join(",")
    };
    assert_eq!(tags('A'), "latn");
    assert_eq!(tags('क'), "dev3,dev2,deva");
    assert_eq!(tags('က'), "mym2,mymr");
    assert_eq!(tags('ກ'), "lao ");
    assert_eq!(tags('ꀀ'), "yi  ");
    assert_eq!(tags('あ'), "kana");
    assert_eq!(tags('1'), "DFLT");
    assert_eq!(tags('\u{e000}'), "DFLT");
}

/// 数字と記号だけの文は、2 字目からに `x`・`y` があると、種類の決まらない並び（`DFLT`）になる（Chrome 159）。
#[test]
fn moved_digits_have_no_script() {
    let run = |text: &str, moved: &[usize]| {
        let b = budget(1 << 40);
        let chars: Vec<_> = text.chars().enumerate().map(|(k, c)| (c, moved.contains(&k))).collect();
        let mut out = MVec::new(&b);
        script_runs(&b, &chars, |c| c.0, (|c| c.1, false), &mut out).unwrap();
        let tag = |r: &ScriptRun| font_scripts(r.script).as_slice()[0].0;
        out.as_slice().iter().map(|r| format!("{}:{}", tag(r).escape_ascii(), r.end)).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(run("11", &[]), "latn:2");
    assert_eq!(run("11", &[0]), "latn:2");
    assert_eq!(run("11", &[0, 1]), "DFLT:2");
    assert_eq!(run("1.", &[1]), "DFLT:2");
    // ラテン文字があれば、いつもラテン文字
    assert_eq!(run("1a", &[0, 1]), "latn:2");
    assert_eq!(run("1é", &[1]), "latn:2");
}

#[test]
fn work_is_linear_and_paid() {
    // 閉じ括弧ばかり・対のない括弧ばかり・種類の多い字ばかり・1 字ごとに切れる並び
    for unit in ["(", ")", "A(漢)", "[(", "\u{965}", "A漢", "〆"] {
        let work = |n: usize| {
            let b = budget(1 << 40);
            let mut out = MVec::new(&b);
            script_runs(&b, &unit.chars().cycle().take(n).collect::<Vec<_>>(), |&c| c, (|_| false, false), &mut out)
                .unwrap();
            assert!(b.max_spend() < CANCEL_INTERVAL);
            b.work()
        };
        let (a, b) = (work(3_000), work(6_000));
        assert!(b <= a * 2 + 4_000, "{unit}: {a} {b}");
        assert!(b < 6_000 * 200, "{unit}: {b}");
    }
    // 上限で断る
    let b = budget(100);
    let mut out = MVec::new(&b);
    assert!(script_runs(&b, &['漢'; 1000], |&c| c, (|_| false, false), &mut out).is_err());
}

/// 括弧の対が、双方向の計算と鏡の字に使う表（`unicode` の生成した表）と合う。自分の種類を持つ 3 組は、こちらでは対にしない。
#[test]
fn brackets_match_the_generated_tables() {
    let mut pairs = 0;
    for c in every_char() {
        let p = props(c);
        let common = p.script() == Script::COMMON;
        assert_eq!(bracket(c, p).map(|b| b.0), p.bracket().filter(|_| common), "{c:?}");
        if let Some((true, _)) = bracket(c, p) {
            let close = mirror(c).unwrap();
            assert_eq!(bracket(close, props(close)).map(|b| b.1), bracket(c, p).map(|b| b.1), "{c:?}");
            pairs += 1;
        }
    }
    assert_eq!(pairs, 62);
}

/// 版に入る表を凍らせる：括弧の対・全角の開き・種類の順と札。
#[test]
fn tables_are_frozen() {
    let brackets = every_char().flat_map(|c| {
        let word = bracket(c, props(c)).map_or(0, |(open, key)| u32::from(key) << 1 | u32::from(open));
        [word, u32::from(wide_open(c)), u32::from(plain_latin(c))]
    });
    assert_eq!(digest(brackets), 15_092_634_260_514_413_762, "括弧");
    let order = ORDER.iter().map(|s| u32::from_be_bytes(s.tag()));
    assert_eq!(digest(order), 2_956_612_762_724_609_720, "順");
    let mut all: Vec<_> = every_char().map(|c| props(c).script()).collect();
    all.sort_by_key(|s| s.number());
    all.dedup();
    let tags = all.into_iter().flat_map(|s| {
        let tags: Vec<_> = font_scripts(s).as_slice().iter().map(|t| u32::from_be_bytes(t.0)).collect();
        [u32::from_be_bytes(s.tag())].into_iter().chain(tags)
    });
    assert_eq!(digest(tags), 3_030_446_164_825_456_821, "札");
}

/// 小さな文の手間を、数のまま照らす（払いの抜けを見つけるため）。
#[test]
fn work_of_small_texts() {
    let got = ["abc", "漢", "漢A", "(漢)", "A(漢)", "漢))))", "、。", "\u{965}"].map(|text| {
        let b = budget(1 << 40);
        let mut out = MVec::new(&b);
        script_runs(&b, &text.chars().collect::<Vec<_>>(), |&c| c, (|_| false, false), &mut out).unwrap();
        b.work()
    });
    assert_eq!(got, [81, 185, 306, 321, 607, 585, 269, 209]);
}

/// 覚える開き括弧は 32 個まで（Chrome 159：31 個は漢字のまま、32 個からラテン文字）。超えたら、いちばん外から忘れる。
#[test]
fn brackets_are_remembered_to_a_depth() {
    let last = |n: usize| runs(&format!("漢[я{}a]", "(".repeat(n))).rsplit(' ').next().unwrap().to_string();
    assert_eq!((last(31), last(32)), ("hani:1".into(), "latn:2".into()));
    // 忘れたあとも、いちばん内の括弧が先に当たる
    assert_eq!(runs(&format!("漢{}я(a)", "(".repeat(32))), "hani:33 cyrl:2 latn:1 cyrl:1");
}

/// 手がかりは初めのもの。候補を重ねて狭めたあとも、自分の種類のある字の種類を選ぶ（U+0964 と U+0BE6 は Chrome 159 と同じ）。
#[test]
fn hints_and_own_scripts() {
    assert_eq!(runs("〆\u{1cf5}"), "hani:2");
    assert_eq!(runs("\u{1cf5}〆"), "bng3:2");
    assert_eq!(runs("\u{964}\u{be6}"), "tml3:2");
}
