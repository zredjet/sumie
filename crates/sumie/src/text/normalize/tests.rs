//! 組む前の正規化の試験（乱数の書体と文で不変の条件を見るのは `tests/mutate_shape_item.rs`）。
#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::unwrap_used, clippy::arithmetic_side_effects)]

use sumie_testkit::font_gen::item::{char_font, char_font_with};
use sumie_testkit::font_gen::{FontBuilder, Os2, Selector, cmap14, sbix};

use super::norm_flags::{HIDDEN, HOLDS, MISSING, STAND_IN};
use super::*;
use crate::text::tests::{budget, font_set};
use crate::text::tests::{digest, every_char};
use crate::unicode::norm::decompose;

fn parts(font: FontBuilder, text: &str, missing: Missing) -> Vec<NormChar> {
    parts_with(font, text, missing, PLAIN)
}

/// ふつうの OpenType の書体。
const PLAIN: Ways = Ways::PLAIN;

/// 文の区切り（ハングルか声点があれば、ハングルの区切り）。
fn item_of(text: &str) -> ItemWays {
    let hangul = text.chars().any(|c| is_hangul(c) || is_tone(c));
    ItemWays { hangul, thai: true, opens: true, joins: true, marks: MarkRule::Plain, hebrew_forms: false }
}

fn parts_with(font: FontBuilder, text: &str, missing: Missing, ways: Ways) -> Vec<NormChar> {
    let (b, set) = (budget(), font_set(&[font]));
    let mut n = Normalizer::new(&b, &set);
    n.use_item(FaceNo(0), ways, item_of(text));
    let chars: Vec<_> = (10..).zip(text.chars()).map(|(source, c)| CasedChar { c, source }).collect();
    let mut out = MVec::new(&b);
    n.put_cluster(&chars, missing, None, &mut out).unwrap();
    out.as_slice().to_vec()
}

/// 答えを「字＝字形の番号」の並びで書く（字形の番号は書体の字の順に 1 から。`!` は書体にない・`~` は幅 0・`_` は代わりの幅・
/// `*` は並べ替えを止める）。
fn show(out: &[NormChar]) -> String {
    let mark = |f: u16| {
        [(MISSING, '!'), (HIDDEN, '~'), (STAND_IN, '_'), (HOLDS, '*')]
            .iter()
            .filter(|m| f & m.0 != 0)
            .map(|m| m.1)
            .collect()
    };
    let c = |c: char| if c.is_ascii_graphic() { c.to_string() } else { format!("{:X}", u32::from(c)) };
    let one = |n: &NormChar| {
        format!("{}={}{}", c(n.c), n.glyph.0, {
            let s: String = mark(n.flags);
            s
        })
    };
    out.iter().map(one).collect::<Vec<_>>().join(" ")
}

#[test]
fn composes_and_decomposes_to_what_the_font_has() {
    for (held, text, want) in [
        // 1 字：持てばそのまま、なければ持つ所まで浅く
        ("ée\u{301}", "é", "E9=1"),
        ("e\u{301}", "é", "e=1 301=2"),
        ("e", "é", "E9=0!"),
        ("\u{301}", "é", "E9=0!"),
        ("e\u{323}\u{302}", "\u{1ec7}", "e=1 323=2 302=3"),
        ("e\u{323}\u{302}\u{1eb9}", "\u{1ec7}", "1EB9=4 302=3"),
        ("e\u{323}\u{302}ê", "\u{1ec7}", "EA=4 323=2"),
        ("Å", "\u{212b}", "C5=1"),
        ("A\u{30a}", "\u{212b}", "A=1 30A=2"),
        ("A\u{30a}\u{212b}", "\u{212b}", "212B=3"),
        ("\u{8c48}", "\u{f900}", "8C48=1"),
        // 2 字から：分けて、並べて、持つ合成済みの字に合わせる
        ("éAe\u{301}", "e\u{301}", "E9=1"),
        ("e\u{301}", "e\u{301}", "e=1 301=2"),
        ("e\u{301}\u{323}\u{1eb9}", "e\u{301}\u{323}", "1EB9=4 301=2"),
        ("e\u{301}\u{323}\u{1eb9}é", "é\u{323}", "1EB9=4 301=2"),
        ("e\u{301}\u{323}é", "é\u{323}", "E9=4 323=3"),
        ("é\u{323}\u{1eb9}\u{301}", "é\u{323}", "E9=1 323=2"),
        ("e\u{323}\u{302}\u{1eb9}\u{1ec7}", "e\u{302}\u{323}", "1EC7=5"),
        ("e\u{323}\u{302}ê", "e\u{302}\u{323}", "EA=4 323=2"),
        // 同じクラスの記号は、先のものに塞がれる
        ("a\u{301}\u{300}á", "a\u{300}\u{301}", "a=1 300=3 301=2"),
        ("か\u{3099}が", "か\u{3099}", "304C=3"),
        ("か\u{3099}", "か\u{3099}", "304B=1 3099=2"),
        ("か\u{3099}", "が", "304B=1 3099=2"),
        // 途中の形を持たない書体では、全部を合成した形で見る
        ("한", "\u{1112}\u{1161}\u{11ab}", "D55C=1"),
        ("\u{1ec7}", "e\u{302}\u{323}", "1EC7=1"),
        ("\u{1ec7}", "ê\u{323}", "1EC7=1"),
        ("\u{1ec7}\u{301}", "e\u{302}\u{301}\u{323}", "1EC7=1 301=2"),
        // 途中の形はなくても、記号を持てば、全部を合成した形には寄せない（合成済みの 1 字なら、そのまま）
        ("e\u{302}\u{301}\u{1ebf}", "e\u{302}\u{301}", "e=1 302=2 301=3"),
        ("e\u{302}\u{301}\u{1ebf}", "\u{1ebf}", "1EBF=4"),
        // 古い記号は、分解した同じ字で描く
        ("α\u{301}\u{308}", "α\u{344}", "3B1=1 308=3 301=2"),
        ("a\u{300}", "a\u{340}", "a=1 300=2"),
        ("a\u{300}à", "a\u{340}", "E0=3"),
    ] {
        assert_eq!(show(&parts(char_font("A", "Regular", 400, held), text, Missing::Nothing)), want, "{held} / {text}");
    }
}

/// ハングル：持つ字の全部の組（32 通り）で、`hb-shape` 15.2.0 の答え。L・V・T は字母、O は終声のない音節、C は終声つきの音節、
/// `.` は書体にない字。
#[test]
fn hangul_syllables() {
    let all = [('L', '\u{1112}'), ('V', '\u{1161}'), ('T', '\u{11ab}'), ('O', '하'), ('C', '한')];
    let real = |s: &str| s.chars().map(|k| all.iter().find(|a| a.0 == k).unwrap().1).collect::<String>();
    let held = |h: &str, text: &str| text.chars().map(|c| if h.contains(c) { c } else { '.' }).collect::<String>();
    for bits in 0u32..32 {
        let h: String = (0..).zip(all).filter(|(k, _)| bits >> k & 1 != 0).map(|(_, a)| a.0).collect();
        let has = |s: &str| s.chars().all(|c| h.contains(c));
        for text in ["L", "V", "T", "LV", "LVT", "O", "OT", "C", "CT", "LT", "VT", "LLV", "LVTT", "OV", "LVLV"] {
            // 音節 1 つの答え
            let one = |s: &str| match s {
                "LV" if has("O") => "O".into(),
                "LVT" | "OT" if has("C") => "C".into(),
                "O" if !has("O") && has("LV") => "LV".into(),
                "OT" if has("LV") => held(&h, "LVT"),
                "C" if !has("C") && has("LVT") => "LVT".into(),
                "C" if !has("C") && has("OT") => "OT".into(),
                _ => held(&h, s),
            };
            let want = match text {
                "CT" => one("C") + &one("T"),
                "LLV" => one("L") + &one("LV"),
                "LVTT" => one("LVT") + &one("T"),
                "OV" => one("O") + &one("V"),
                "LVLV" => one("LV") + &one("LV"),
                _ => one(text),
            };
            let out = parts(char_font("A", "Regular", 400, &real(&h)), &real(text), Missing::Marks);
            let name = |n: &NormChar| all.iter().find(|a| a.1 == n.c).filter(|_| n.flags == 0).map_or('.', |a| a.0);
            assert_eq!(out.iter().map(name).collect::<String>(), want, "{h} / {text}");
        }
    }
    // 声点は音節の前へ（送りが 0 の書体では後ろのまま）
    let tone = |held: &str, text: &str, thin: bool| {
        let f = char_font("A", "Regular", 400, held);
        let at = held.chars().position(|c| c == '\u{302e}').map_or(0, |k| 4 * (k + 1));
        show(&parts(if thin { f.patch(b"hmtx", at, &[0, 0]) } else { f }, text, Missing::Marks))
    };
    let jamo = "\u{1112}\u{1161}\u{11ab}\u{302e}";
    assert_eq!(tone("한\u{302e}", jamo, false), "302E=2 D55C=1");
    assert_eq!(tone("한\u{302e}", jamo, true), "D55C=1 302E=2");
    assert_eq!(tone("한", "한\u{302e}", false), "302E=0! D55C=1");
    assert_eq!(tone("한", "한\u{302e}", true), "D55C=1 302E=0!");
    assert_eq!(tone("하\u{302e}\u{11ab}", "하\u{11ab}\u{302e}하", false), "D558=1 11AB=3 302E=2 D558=1");
    assert_eq!(tone(jamo, jamo, false), "302E=4 1112=1 1161=2 11AB=3");
    assert_eq!(tone("a\u{302e}", "a\u{302e}", false), "a=1 302E=2");
    // 全部を合成した形
    let out = parts(char_font("A", "Regular", 400, "한"), "\u{1112}\u{1161}\u{11ab}", Missing::Nothing);
    assert_eq!(show(&out), "D55C=1");
}

/// 声点が音節の前へ動く書体（`hb-shape` 15.2.0 で、持つ字の 32 通りを読んだ。持つ字だけで描けない組は見ない）。`X` は古い終声、`M` は声点。
#[test]
fn hangul_tone_marks() {
    let all = [('L', '\u{1112}'), ('V', '\u{1161}'), ('T', '\u{11ab}'), ('O', '하'), ('C', '한')];
    let more = [('X', '\u{11d9}'), ('M', '\u{302f}'), ('Y', '\u{119e}'), ('Z', '\u{a960}'), ('W', '\u{d7cb}')];
    let letters: Vec<_> = all.into_iter().chain(more).collect();
    let real = |s: &str| s.chars().map(|k| letters.iter().find(|a| a.0 == k).unwrap().1).collect::<String>();
    for bits in 0u32..32 {
        let mut h: String = (0..).zip(all).filter(|(k, _)| bits >> k & 1 != 0).map(|(_, a)| a.0).collect();
        h.push_str("XMYZW");
        let has = |s: &str| s.chars().all(|c| h.contains(c));
        for (text, before) in [
            ("OM", true),
            ("LVM", true),
            ("LVTM", true),
            ("LVXM", true),
            ("LYM", true),
            ("ZVXM", true),
            ("LVWM", true),
            ("ZVWM", true),
            ("CM", has("C") || has("LVT")),
            ("OTM", has("C") || has("LVO")),
            ("OXM", has("LVO")),
            ("CXM", false),
            ("LM", false),
            ("TM", false),
        ] {
            let out = parts(char_font("A", "Regular", 400, &real(&h)), &real(text), Missing::Marks);
            if out.iter().all(|n| n.flags == 0) {
                let at = out.iter().position(|n| n.c == '\u{302f}').unwrap();
                assert_eq!(at, if before { 0 } else { out.len() - 1 }, "{h} / {text}：{}", show(&out));
            }
        }
    }
}

/// タイ文字の「ำ」とラオ文字の U+0EB3：2 つに分け、輪を上の記号の前へ置く（`hb-shape` 15.2.0 の実測）。
#[test]
fn sara_am() {
    let thai = "ก\u{e4d}\u{e32}\u{e33}\u{e48}\u{e34}\u{e38}\u{e3a}\u{e31}";
    let lao = "ກ\u{ecd}\u{eb2}\u{eb3}\u{ec8}\u{eb8}";
    for (held, text, want) in [
        (thai, "ก\u{e33}", "E01=1 E4D=2 E32=3"),
        (thai, "ก\u{e48}\u{e33}", "E01=1 E4D=2 E48=5 E32=3"),
        (thai, "ก\u{e34}\u{e48}\u{e33}", "E01=1 E4D=2 E34=6 E48=5 E32=3"),
        // 下の母音は越えない
        (thai, "ก\u{e38}\u{e48}\u{e33}", "E01=1 E38=7 E4D=2 E48=5 E32=3"),
        (thai, "ก\u{e48}\u{e38}\u{e33}", "E01=1 E38=7 E48=5 E4D=2 E32=3"),
        (thai, "ก\u{e33}\u{e33}", "E01=1 E4D=2 E32=3 E4D=2 E32=3"),
        (thai, "ก\u{e31}\u{e33}", "E01=1 E4D=2 E31=9 E32=3"),
        (thai, "ก\u{e48}\u{e4d}\u{e33}", "E01=1 E4D=2 E48=5 E4D=2 E32=3"),
        (thai, "ก\u{e48}\u{e4d}\u{e32}", "E01=1 E48=5 E4D=2 E32=3"),
        // 下の母音は U+0E3A の前
        (thai, "ก\u{e3a}\u{e38}", "E01=1 E38=7 E3A=8"),
        (lao, "ກ\u{ec8}\u{eb3}", "E81=1 ECD=2 EC8=5 EB2=3"),
        (lao, "ກ\u{ec8}\u{ecd}\u{eb3}", "E81=1 ECD=2 EC8=5 ECD=2 EB2=3"),
        (lao, "ກ\u{eb8}\u{eb3}", "E81=1 EB8=6 ECD=2 EB2=3"),
        // 2 つを持たない書体では分けない
        ("ก\u{e4d}\u{e33}", "ก\u{e33}", "E01=1 E33=3"),
        ("ก\u{e32}\u{e33}", "ก\u{e33}", "E01=1 E33=3"),
    ] {
        assert_eq!(show(&parts(char_font("A", "Regular", 400, held), text, Missing::Nothing)), want, "{text:?}");
    }
    let out = parts(char_font("A", "Regular", 400, thai), "ก\u{e48}\u{e33}", Missing::Nothing);
    assert_eq!(out.iter().map(|n| (n.source, n.cluster)).collect::<Vec<_>>(), [(10, 10), (12, 10), (11, 10), (12, 10)]);
}

/// 古いタイ文字の書体：記号と子音を、私用領域に置かれた、ぶつからない形の字形に替える（`hb-shape` 15.2.0。乱数の書体と文 18,693 件でも、輪のない
/// 書体の「ำ」のほかは同じ）。
#[test]
fn old_thai_fonts() {
    let letters: String = ('\u{e01}'..='\u{e3a}').chain('\u{e40}'..='\u{e5b}').chain(['\u{200d}']).collect();
    let windows: String = ('\u{f700}'..='\u{f71a}').collect();
    let mac: String = ('\u{f884}'..='\u{f89e}').collect();
    let old = Ways { thai: false, ..PLAIN };
    let look = |held: &str, text: &str, ways: Ways| {
        let out = parts_with(char_font("A", "Regular", 400, held), text, Missing::Nothing, ways);
        let one = |n: &NormChar| match usize::from(n.glyph.0).checked_sub(1).and_then(|k| held.chars().nth(k)) {
            Some(c) => format!("{:04X}", u32::from(c)),
            None => "-".to_string(),
        };
        // 字は元のまま
        assert!(out.iter().all(|n| !('\u{e000}'..='\u{f8ff}').contains(&n.c)), "{text}");
        out.iter().map(one).collect::<Vec<_>>().join(" ")
    };
    let both = format!("{letters}{mac}{windows}");
    for (text, want) in [
        ("\u{e1b}\u{e48}", "0E1B F705"),
        ("\u{e1b}\u{e35}", "0E1B F702"),
        ("\u{e1b}\u{e31}", "0E1B F710"),
        ("\u{e1b}\u{e47}", "0E1B F712"),
        ("\u{e1b}\u{e4d}", "0E1B F711"),
        // 上の記号の 2 つ目・3 つ目
        ("\u{e1b}\u{e35}\u{e48}", "0E1B F702 F713"),
        ("\u{e1b}\u{e48}\u{e49}", "0E1B F705 F714"),
        ("\u{e1b}\u{e35}\u{e48}\u{e49}", "0E1B F702 F713 0E49"),
        ("\u{e1b}\u{e4e}\u{e48}", "0E1B 0E4E F713"),
        ("\u{e1f}\u{e37}\u{e49}", "0E1F F704 F714"),
        // ふつうの子音
        ("\u{e01}\u{e48}", "0E01 F70A"),
        ("\u{e01}\u{e35}", "0E01 0E35"),
        ("\u{e01}\u{e35}\u{e48}", "0E01 0E35 0E48"),
        ("\u{e01}\u{e48}\u{e49}", "0E01 F70A 0E49"),
        // 下の記号
        ("\u{e0d}\u{e38}", "F70F 0E38"),
        ("\u{e0d}\u{e3a}", "F70F 0E3A"),
        ("\u{e0d}\u{e48}\u{e38}", "F70F 0E38 F70A"),
        ("\u{e10}\u{e38}\u{e39}", "F700 0E38 F719"),
        ("\u{e0e}\u{e38}", "0E0E F718"),
        ("\u{e0f}\u{e39}", "0E0F F719"),
        ("\u{e01}\u{e38}", "0E01 0E38"),
        ("\u{e01}\u{e38}\u{e39}", "0E01 0E38 F719"),
        ("\u{e01}\u{e3a}\u{e38}", "0E01 F718 0E3A"),
        // 子音のないもの・母音のあと・見えない字のあと
        ("\u{e38}", "F718"),
        ("\u{e48}", "0E48"),
        ("\u{e40}\u{e48}", "0E40 0E48"),
        ("\u{e1b}\u{200d}\u{e48}", "0E1B 200D 0E48"),
        ("\u{e24}\u{e38}", "0E24 0E38"),
        // 分けた「ำ」
        ("\u{e1b}\u{e33}", "0E1B F711 0E32"),
        ("\u{e1b}\u{e48}\u{e33}", "0E1B F711 F713 0E32"),
        ("\u{e01}\u{e48}\u{e33}", "0E01 0E4D 0E48 0E32"),
    ] {
        assert_eq!(look(&format!("{letters}{windows}"), text, old), want, "{text:?}");
        assert_eq!(look(&both, text, old), want, "{text:?}");
        // `GSUB` に `thai` のある書体と、AAT の書体では替えない
        for ways in [PLAIN, Ways { aat: true, thai: false, ..PLAIN }] {
            assert!(look(&both, text, ways).split(' ').all(|w| !w.starts_with('F')), "{text:?}");
        }
    }
    for (text, want) in [
        ("\u{e1b}\u{e35}\u{e48}", "0E1B F886 F88A"),
        ("\u{e01}\u{e48}", "0E01 F88B"),
        ("\u{e10}\u{e38}\u{e39}", "F89E 0E38 F89C"),
        ("\u{e0d}\u{e48}\u{e38}", "F89A 0E38 F88B"),
    ] {
        assert_eq!(look(&format!("{letters}{mac}"), text, old), want, "{text:?}");
    }
    // 替える先を持たない字は替えないが、数には入れる
    assert_eq!(look(&format!("{letters}\u{f713}"), "\u{e1b}\u{e35}\u{e48}", old), "0E1B 0E35 F713");
    assert_eq!(look(&format!("{letters}\u{f705}\u{f88a}"), "\u{e1b}\u{e48}\u{e48}", old), "0E1B F705 F88A");
    // 異体字の組にした子音のあとは、子音がないのと同じ
    let sets = cmap14(&[Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0xe1b, 3)] }]);
    let held = "\u{e1b}\u{e48}\u{f705}";
    let font = char_font_with("A", "Regular", 400, held, Os2::default().selection, vec![(0, 5, sets)]);
    let out = parts_with(font, "\u{e1b}\u{fe00}\u{e48}", Missing::Nothing, old);
    assert_eq!(show(&out), "E1B=3 E48=2");
    let words = every_char().flat_map(|c| {
        ThaiForm::ALL.map(|f| thai_form(c, f).map_or(0, |t| t.iter().fold(0, |w, &c| w << 16 | u32::from(c))))
    });
    assert_eq!(digest(words), 2_928_810_720_347_629_346);
}

/// 音節に付かない声点と点線の丸（Chrome 159。書いてある丸のほかは、`hb-shape` 15.2.0 も同じ）。`hmtx` の送りを 0 にした書体も見る。
#[test]
fn hangul_tones_without_a_syllable() {
    let held = "가나\u{1112}\u{119e}\u{302e}\u{302f}\u{25cc}(";
    let flat: String = held.chars().filter(|&c| c != '\u{25cc}').collect();
    // 文と、声点に送りがあるとき・送りが 0 のとき・丸のない書体の答え
    for (text, wide, zero, none) in [
        ("\u{302e}", "302E=5 25CC=7", "25CC=7 302E=5", "302E=5"),
        ("(\u{302e}", "(=8 302E=5 25CC=7", "(=8 25CC=7 302E=5", "(=7 302E=5"),
        ("\u{1112}\u{302f}", "1112=3 302F=6 25CC=7", "1112=3 25CC=7 302F=6", "1112=3 302F=6"),
        ("\u{302e}\u{302f}", "302E=5 25CC=7 302F=6 25CC=7", "25CC=7 302E=5 25CC=7 302F=6", "302E=5 302F=6"),
        // 音節の後ろなら足さない。2 つ目の声点は、音節に付かない
        ("가\u{302e}", "302E=5 AC00=1", "AC00=1 302E=5", "302E=5 AC00=1"),
        ("\u{1112}\u{119e}\u{302e}", "302E=5 1112=3 119E=4", "1112=3 119E=4 302E=5", "302E=5 1112=3 119E=4"),
        ("가\u{302e}\u{302f}", "302E=5 AC00=1 302F=6 25CC=7", "AC00=1 302E=5 25CC=7 302F=6", "302E=5 AC00=1 302F=6"),
        // 書いてある丸は、ふつうの字と同じ
        ("\u{25cc}\u{302e}", "25CC=7 302E=5 25CC=7", "25CC=7 25CC=7 302E=5", ""),
        ("가\u{25cc}\u{302f}", "AC00=1 25CC=7 302F=6 25CC=7", "AC00=1 25CC=7 25CC=7 302F=6", ""),
    ] {
        let font = |held: &str, zero: bool| {
            let hmtx = (0u16..12).flat_map(|g| [if zero && matches!(g, 5 | 6) { 0 } else { 500 }, 0]);
            char_font("A", "Regular", 400, held).table(b"hmtx", hmtx.flat_map(u16::to_be_bytes).collect())
        };
        assert_eq!(show(&parts(font(held, false), text, Missing::Marks)), wide, "{text:?}");
        assert_eq!(show(&parts(font(held, true), text, Missing::Marks)), zero, "{text:?}：送り 0");
        if !none.is_empty() {
            assert_eq!(show(&parts(font(&flat, false), text, Missing::Marks)), none, "{text:?}：丸なし");
        }
        // 丸は、AAT の書体と、ほかの文字の種類の区切りでは足さない
        let aat = parts_with(font(held, false), text, Missing::Marks, Ways { aat: true, ..PLAIN });
        let written = text.chars().filter(|&c| c == '\u{25cc}').count();
        assert_eq!(aat.iter().filter(|n| n.c == '\u{25cc}').count(), written, "{text:?}：AAT");
    }
}

/// 音節の字と終声が離れて組まれるときは、後ろの声点は音節に付かない（点線の丸を添える）。
#[test]
fn tones_after_a_loose_tail() {
    let run = |held: &str| show(&parts(char_font("A", "Regular", 400, held), "가\u{11a8}\u{302e}", Missing::Marks));
    assert_eq!(run("가\u{11a8}\u{302e}\u{25cc}"), "AC00=1 11A8=2 302E=3 25CC=4");
    assert_eq!(run("가\u{11a8}\u{302e}\u{25cc}각"), "302E=3 AC01=5");
}

/// ハングルの区切りでは、記号を並べ替えるが、合わせ直さない（AAT の書体なら、ほかと同じに合わせる）。
#[test]
fn hangul_items_do_not_compose() {
    let run = |held: &str, text: &str, aat: bool, hangul: bool| {
        let (b, set) = (budget(), font_set(&[char_font("A", "Regular", 400, held)]));
        let mut n = Normalizer::new(&b, &set);
        let item = ItemWays { hangul, thai: false, ..item_of("") };
        n.use_item(FaceNo(0), Ways { aat, ..PLAIN }, item);
        let chars: Vec<_> = (0..).zip(text.chars()).map(|(source, c)| CasedChar { c, source }).collect();
        let mut out = MVec::new(&b);
        n.put_cluster(&chars, Missing::Nothing, None, &mut out).unwrap();
        show(out.as_slice())
    };
    let all = "=\u{338}≠\u{323}";
    for (held, text, hangul, other) in [
        (all, "=\u{338}", "==1 338=2", "2260=3"),
        (all, "=\u{338}\u{323}", "==1 338=2 323=4", "2260=3 323=4"),
        (all, "≠", "2260=3", "2260=3"),
        (all, "≠\u{323}", "2260=3 323=4", "2260=3 323=4"),
        ("=\u{338}", "≠", "==1 338=2", "==1 338=2"),
        ("e\u{301}\u{323}", "e\u{301}\u{323}", "e=1 323=3 301=2", "e=1 323=3 301=2"),
    ] {
        assert_eq!(run(held, text, false, true), hangul, "{text:?}");
        assert_eq!(run(held, text, false, false), other, "{text:?}：ほかの種類");
        assert_eq!(run(held, text, true, true), other, "{text:?}：AAT");
    }
}

/// AAT の組版（`morx`）で組む書体では、ハングルとタイ文字の特別な決まりを使わない（`morx` が分けて合わせる）。
#[test]
fn letters_are_left_to_morx() {
    for (held, text, want) in [
        ("ก\u{e4d}\u{e32}\u{e33}\u{e48}", "ก\u{e48}\u{e33}", "E01=1 E48=5 E33=4"),
        ("하한\u{11ab}\u{302e}", "하\u{11ab}", "D558=1 11AB=3"),
        ("하한\u{11ab}\u{302e}", "한\u{302e}", "D55C=2 302E=4"),
        ("\u{1112}\u{1161}하한\u{11ab}", "\u{1112}\u{1161}\u{11ab}", "1112=1 1161=2 11AB=5"),
        ("e\u{301}é", "e\u{301}", "E9=3"),
    ] {
        let out = parts_with(
            char_font("A", "Regular", 400, held),
            text,
            Missing::Marks,
            Ways { aat: true, thai: false, ..PLAIN },
        );
        assert_eq!(show(&out), want, "{text:?}");
    }
}

/// 分ける深さは、記号が付くかで決まる。異体字セレクタがあれば、付かない字と同じ。
#[test]
fn depth_depends_on_the_marks() {
    let held = "e\u{301}\u{327}cçḉ\u{212b}Å\u{200d}";
    for (text, want) in [
        ("ḉ\u{200d}", "1E09=6 200D=9~"),
        ("\u{212b}\u{200d}", "212B=7 200D=9~"),
        ("\u{212b}\u{301}", "C5=8 301=2"),
        ("\u{212b}\u{fe00}", "212B=7 FE00=0~"),
        ("\u{212b}\u{301}\u{fe00}", "212B=7 301=2 FE00=0~"),
    ] {
        assert_eq!(show(&parts(char_font("A", "Regular", 400, held), text, Missing::Nothing)), want, "{text:?}");
    }
}

/// もとの字の番号：分けた字は元の字、合わせた字は最初の字、まとまりは頭の字。
#[test]
fn sources_and_clusters() {
    let source = |held: &str, text: &str| -> Vec<(u32, u32)> {
        let out = parts(char_font("A", "Regular", 400, held), text, Missing::Nothing);
        out.iter().map(|n| (n.source, n.cluster)).collect()
    };
    assert_eq!(source("e\u{301}\u{323}", "é\u{323}"), [(10, 10), (11, 10), (10, 10)]);
    assert_eq!(source("\u{1eb9}\u{301}", "e\u{301}\u{323}"), [(10, 10), (11, 10)]);
    assert_eq!(source("한", "\u{1112}\u{1161}\u{11ab}"), [(10, 10)]);
    assert_eq!(source("\u{1112}\u{1161}\u{11ab}", "\u{1112}\u{1161}\u{11ab}"), [(10, 10), (11, 10), (12, 10)]);
    assert_eq!(source("\u{1112}\u{1161}\u{11ab}", "하\u{11ab}"), [(10, 10), (10, 10), (11, 11)]);
    assert_eq!(source("하\u{11ab}", "하\u{11ab}"), [(10, 10), (11, 11)]);
    assert_eq!(source("하\u{11ab}", "한"), [(10, 10), (10, 10)]);
    assert_eq!(source("e\u{301}", "é"), [(10, 10), (10, 10)]);
}

/// 位置を一緒に受ける続きの番号（字形ごと）。番号の境は、Chrome 159 の `textLength` の配りの境（Verdana・Tahoma・Ayuthaya・AppleGothic・
/// Hiragino Sans など）と `hb-shape` 15.2.0 の番号。インド系とミャンマーの文字は、`letter-spacing` の入る数（Devanagari MT・Myanmar MN・
/// Noto Sans Myanmar など 23 家）。
#[test]
fn numbers_of_positions() {
    let aat = Ways { aat: true, ..PLAIN };
    let held = "abx\u{301}\u{323}กข\u{e48}\u{e4d}\u{e32}\u{e33}가\u{1112}\u{1161}\u{119e}\u{11ab}\u{302e}👩\u{1f3fb}\
        क\u{94d}ष\u{93f}က\u{102c}\u{1038}\u{103c}";
    let numbers = |text: &str, ways: Ways| {
        let (b, set) = (budget(), font_set(&[char_font("A", "Regular", 400, held)]));
        let mut n = Normalizer::new(&b, &set);
        n.use_item(FaceNo(0), ways, item_of(text));
        let mut ends = MVec::new(&b);
        crate::unicode::cluster::clusters(&b, text.chars(), &mut ends).unwrap();
        let chars: Vec<_> = (0..).zip(text.chars()).map(|(source, c)| CasedChar { c, source }).collect();
        let mut out: MVec<'_, NormChar> = MVec::new(&b);
        for c in ends.as_slice() {
            let before = out.last().map(|n| n.cluster);
            n.put_cluster(&chars[c.start as usize..c.end as usize], Missing::Nothing, before, &mut out).unwrap();
        }
        out.as_slice().iter().map(|n| n.cluster).collect::<Vec<_>>()
    };
    for (text, open_type, morx) in [
        ("ab", &[0, 1][..], &[0, 1][..]),
        ("a\u{323}\u{301}b", &[0, 0, 0, 3], &[0, 0, 0, 3]),
        // U+200C
        ("a\u{200c}b", &[0, 1, 2], &[0, 1, 2]),
        ("a\u{200c}\u{301}b", &[0, 1, 1, 3], &[0, 1, 1, 3]),
        ("a\u{301}\u{200c}b", &[0, 0, 2, 3], &[0, 0, 2, 3]),
        ("a\u{200c}\u{200d}b", &[0, 1, 1, 3], &[0, 1, 1, 3]),
        ("a\u{200d}\u{200c}b", &[0, 0, 2, 3], &[0, 0, 2, 3]),
        ("a\u{200c}\u{200c}b", &[0, 1, 2, 3], &[0, 1, 2, 3]),
        ("\u{200c}\u{301}b", &[0, 0, 2], &[0, 0, 2]),
        ("👩\u{200c}👩b", &[0, 1, 2, 3], &[0, 1, 2, 3]),
        ("👩\u{1f3fb}\u{200d}👩b", &[0, 0, 0, 0, 4], &[0, 0, 0, 0, 4]),
        // まとまりの必ず切れる字の後ろ
        ("x\u{200b}\u{301}b", &[0, 1, 1, 3], &[0, 1, 1, 3]),
        ("x\u{ad}\u{301}b", &[0, 1, 1, 3], &[0, 1, 1, 3]),
        ("x\u{2060}\u{301}b", &[0, 1, 1, 3], &[0, 1, 1, 3]),
        ("x\u{200b}\u{200d}b", &[0, 1, 1, 3], &[0, 1, 1, 3]),
        ("x\u{200b}\u{200c}b", &[0, 1, 2, 3], &[0, 1, 2, 3]),
        ("x\u{200c}\u{200b}\u{301}b", &[0, 1, 2, 2, 4], &[0, 1, 2, 2, 4]),
        ("\u{200b}\u{301}b", &[0, 0, 2], &[0, 0, 2]),
        // タイ文字の「ำ」（字形は輪と「า」の 2 つ。AAT の書体では分けない）
        ("ก\u{e33}ข", &[0, 0, 0, 2], &[0, 1, 2]),
        ("ก\u{e48}\u{e33}ข", &[0, 0, 0, 0, 3], &[0, 0, 2, 3]),
        ("ก\u{200c}\u{e33}ข", &[0, 1, 1, 1, 3], &[0, 1, 2, 3]),
        // ハングル
        ("\u{1112}\u{1161}\u{11ab}b", &[0, 0, 0, 3], &[0, 1, 2, 3]),
        ("\u{1112}\u{119e}b", &[0, 0, 2], &[0, 1, 2]),
        ("\u{1112}\u{1112}\u{1161}b", &[0, 1, 1, 3], &[0, 1, 2, 3]),
        ("\u{1112}\u{1161}\u{200c}\u{11ab}b", &[0, 0, 2, 3, 4], &[0, 1, 2, 3, 4]),
        ("\u{1112}\u{1161}\u{11ab}\u{11ab}b", &[0, 0, 0, 3, 4], &[0, 1, 2, 3, 4]),
        ("가\u{11ab}b", &[0, 1, 2], &[0, 1, 2]),
        ("가\u{302e}b", &[0, 0, 2], &[0, 0, 2]),
        // 結ぶ子音（AAT の書体では、子音ごとに始まる）
        ("क\u{94d}ष\u{93f}b", &[0, 0, 0, 0, 4], &[0, 0, 2, 2, 4]),
        ("क\u{94d}\u{200d}षb", &[0, 0, 0, 0, 4], &[0, 0, 0, 3, 4]),
        ("क\u{94d}\u{200c}षb", &[0, 0, 2, 3, 4], &[0, 0, 2, 3, 4]),
        // UAX #29 のまとまりが切れる、ミャンマー文字の記号
        ("က\u{103c}\u{102c}\u{1038}က", &[0, 0, 0, 0, 4], &[0, 0, 0, 0, 4]),
        ("\u{1038}\u{102c}b", &[0, 0, 2], &[0, 0, 2]),
    ] {
        assert_eq!(numbers(text, PLAIN), open_type, "{text:?}");
        assert_eq!(numbers(text, aat), morx, "{text:?} AAT");
    }
    // どの書体も持たないまとまり
    for (text, ways, want) in [
        ("क\u{94d}ष", PLAIN, [10, 10, 10]),
        ("क\u{94d}ष", aat, [10, 10, 12]),
        ("ก\u{e33}\u{e48}", aat, [10, 11, 11]),
        ("\u{1112}\u{1161}\u{11ab}", PLAIN, [10, 10, 10]),
        ("\u{1112}\u{1161}\u{11ab}", aat, [10, 11, 12]),
        // 前置きの字の後ろは、自分の番号で始まる（書式の字でないものは AAT の書体だけ）
        ("\u{600}ب\u{64b}", PLAIN, [10, 11, 11]),
        ("\u{600}ب\u{64b}", aat, [10, 11, 11]),
        ("\u{d4e}ക\u{d3e}", PLAIN, [10, 10, 10]),
        ("\u{d4e}ക\u{d3e}", aat, [10, 11, 11]),
    ] {
        let out = parts_with(char_font("A", "Regular", 400, "a"), text, Missing::Base, ways);
        assert_eq!(out.iter().map(|n| n.cluster).collect::<Vec<_>>(), want, "{text:?} {}", ways.aat);
    }
}

/// 前の番号を続ける記号は、前の字に付いた記号と同じに分ける（後ろに異体字セレクタがあれば分けない。`hb-shape` 15.2.0 の答え）。
#[test]
fn marks_after_a_break_are_split() {
    for (text, before, want) in [
        ("\u{344}", Some(3), "308=2 301=1"),
        ("\u{344}\u{301}", Some(3), "308=2 301=1 301=1"),
        ("\u{344}\u{fe00}", Some(3), "344=3 FE00=0~"),
        ("\u{fe00}\u{344}", Some(3), "FE00=0~ 344=3"),
        ("\u{344}", None, "344=3"),
        ("a", Some(3), "a=0!"),
    ] {
        let (b, set) = (budget(), font_set(&[char_font("A", "Regular", 400, "\u{301}\u{308}\u{344}")]));
        let mut n = Normalizer::new(&b, &set);
        n.use_item(FaceNo(0), PLAIN, item_of(text));
        let chars: Vec<_> = (10..).zip(text.chars()).map(|(source, c)| CasedChar { c, source }).collect();
        let mut out = MVec::new(&b);
        n.put_cluster(&chars, Missing::Nothing, before, &mut out).unwrap();
        assert_eq!(show(out.as_slice()), want, "{text:?}");
        let number = before.filter(|_| text != "a").unwrap_or(10);
        assert!(out.as_slice().iter().all(|n| n.cluster == number), "{text:?}");
    }
}

/// 書体にない字：足りないものの答えに従う（`cmap` を引き直して決めない）。
#[test]
fn missing_characters() {
    let f = || char_font("A", "Regular", 400, "e\u{301}1");
    assert_eq!(show(&parts(f(), "e\u{323}", Missing::Marks)), "e=1 323=0!");
    assert_eq!(show(&parts(f(), "é\u{323}", Missing::Marks)), "e=1 323=0! 301=2");
    assert_eq!(show(&parts(f(), "漢\u{301}", Missing::Base)), "6F22=0! 301=0!");
    assert_eq!(show(&parts(f(), "漢\u{200d}\u{e0100}\n", Missing::Base)), "6F22=0! 200D=0~ E0100=0~ A=0~");
    // 絵の表を持つ書体のキーキャップ：字形は引けるが、選びの答えは「ない」
    assert_eq!(show(&parts(f(), "1\u{301}", Missing::Base)), "1=0! 301=0!");
    // 絵だけの字は、書体にないとみる
    let picture = f().table(b"sbix", sbix(7, &[vec![3]]));
    assert_eq!(show(&parts(picture, "1", Missing::Nothing)), "1=0!");
    assert_eq!(parts(f(), "", Missing::Nothing), []);
}

/// 見えない字と制御文字は、書体が持つ字形のまま幅 0 の印を付ける。ハングルの埋め草と速記の制御は、ふつうの字と同じ。
#[test]
fn invisible_characters() {
    for (held, c, want) in [
        ("a\u{200d}", '\u{200d}', "200D=2~"),
        ("a", '\u{200d}', "200D=0~"),
        ("a\u{ad}", '\u{ad}', "AD=2~"),
        ("a\n", '\n', "A=2~"),
        ("a\u{7f}", '\u{7f}', "7F=2~"),
        ("a\u{85}", '\u{85}', "85=2~"),
        ("a", '\u{9f}', "9F=0~"),
        ("a\u{fe0f}", '\u{fe0f}', "FE0F=2~"),
        ("a\u{115f}", '\u{115f}', "115F=2"),
        ("a\u{1160}", '\u{1160}', "1160=2"),
        ("a\u{3164}", '\u{3164}', "3164=2"),
        ("a\u{ffa0}", '\u{ffa0}', "FFA0=2"),
        ("a\u{1bca3}", '\u{1bca3}', "1BCA3=2"),
        ("a", '\u{115f}', "115F=0!"),
        ("a", '\u{3164}', "3164=0!"),
        ("a", '\u{1bca0}', "1BCA0=0!"),
        // 行と段落の区切りは、書体の字形か、空白の幅
        ("a ", '\u{2028}', "2028=2_"),
        ("a \u{2028}", '\u{2028}', "2028=3"),
        ("a\u{2029}", '\u{2029}', "2029=2"),
        ("a", '\u{2029}', "2029=0~"),
    ] {
        let out = parts(char_font("A", "Regular", 400, held), &c.to_string(), Missing::Nothing);
        assert_eq!(show(&out), want, "{held:?}");
    }
    let f = char_font("A", "Regular", 400, "e\u{200d}\u{301}é");
    assert_eq!(show(&parts(f, "e\u{200d}\u{301}", Missing::Nothing)), "e=1 200D=2~ 301=3");
}

/// 書体が持たない空白とハイフン。正準の分解でつながる字を持てば、その字で描く。
#[test]
fn spaces_and_hyphens() {
    for (held, c, want) in [
        (" -\u{2003}", '\u{2003}', "2003=3"),
        (" -", '\u{2003}', "2003=1_"),
        (" -\u{2003}", '\u{2001}', "2003=3"),
        (" -\u{2002}", '\u{2000}', "2002=3"),
        (" -\u{2001}", '\u{2003}', "2003=1_"),
        (" -", '\u{a0}', "A0=1_"),
        (" -\u{2010}", '\u{2011}', "2011=3_"),
        (" -", '\u{2011}', "2011=2_"),
        (" -", '\u{2010}', "2010=2_"),
        ("a", '\u{2003}', "2003=0!"),
        (" ", '\u{2010}', "2010=0!"),
        (" -", '\u{3000}', "3000=0!"),
    ] {
        let out = parts(char_font("A", "Regular", 400, held), &c.to_string(), Missing::Nothing);
        assert_eq!(show(&out), want, "{held:?} {c:?}");
    }
    // 記号の付いた空白も同じ
    let f = char_font("A", "Regular", 400, " \u{301}");
    assert_eq!(show(&parts(f, "\u{2003}\u{301}", Missing::Nothing)), "2003=1_ 301=2");
}

/// 異体字の組：書体が持てば、組の字形にして消す。持たなければ、ふつうの字形と、幅 0 のセレクタ。
#[test]
fn variation_sequences() {
    let sets = cmap14(&[
        Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0x6f22, 9)] },
        Selector { selector: 0xe0100, defaults: vec![(0x6f22, 0)], glyphs: vec![(0xe9, 8)] },
    ]);
    let held = "漢\u{301}\u{e0101}e漢字12".replace("漢字", "字");
    let font = || char_font_with("A", "Regular", 400, &held, Os2::default().selection, vec![(0, 5, sets.clone())]);
    for (text, want) in [
        ("漢\u{fe00}", "6F22=9"),
        ("漢\u{e0100}", "6F22=1"),
        ("漢\u{e0101}", "6F22=1 E0101=3~"),
        ("漢\u{fe01}", "6F22=1 FE01=0~"),
        ("漢\u{fe00}\u{301}", "6F22=9 301=2"),
        ("漢\u{fe00}\u{fe00}", "6F22=9 FE00=0~"),
        ("漢\u{301}\u{fe00}", "6F22=1 301=2 FE00=0~"),
        ("字\u{fe00}", "5B57=5 FE00=0~"),
        // 組の字形は分けない
        ("é\u{e0100}\u{301}", "E9=8 301=2"),
        ("e\u{e0100}", "e=4 E0100=0~"),
        // モンゴル文字の形の選びは、書体の置き換えの規則に任せる
        ("漢\u{180b}", "6F22=1 180B=0~"),
    ] {
        assert_eq!(show(&parts(font(), text, Missing::Nothing)), want, "{text:?}");
    }
    // 組のあとに記号が続けば、合成済みの字に合わせる（`hb-shape` 15.2.0。異体の形は消える）
    let sets = cmap14(&[Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0x65, 9)] }]);
    for (held, text, want) in [
        ("eé\u{301}12345", "e\u{fe00}\u{301}", "E9=2"),
        ("eé\u{301}12345", "e\u{fe01}\u{301}", "e=1 FE01=0~ 301=3"),
        ("e\u{301}123456", "e\u{fe00}\u{301}", "e=9 301=2"),
        ("eéẹ\u{301}12345", "e\u{fe00}\u{323}\u{301}", "1EB9=3 301=4"),
    ] {
        let tables = vec![(0, 5, sets.clone())];
        let font = char_font_with("A", "Regular", 400, held, Os2::default().selection, tables);
        assert_eq!(show(&parts(font, text, Missing::Marks)), want, "{held} {text:?}");
    }
}

/// 書体のない集まり・外れた番号でも落ちない。
#[test]
fn without_a_face() {
    let (b, set) = (budget(), font_set(&[]));
    let mut n = Normalizer::new(&b, &set);
    let mut out = MVec::new(&b);
    for pass in 0..2 {
        n.put_cluster(&[CasedChar { c: 'é', source: pass }], Missing::Nothing, None, &mut out).unwrap();
        n.use_item(FaceNo(9), PLAIN, item_of(""));
    }
    assert_eq!(show(out.as_slice()), "E9=0! E9=0!");
}

/// 結合の記号が並ぶ長いまとまりでも、手間は字の数に比例する（並べ替えの対数の分だけ増える）。
#[test]
fn long_clusters_are_not_quadratic() {
    let work = |n: usize| {
        let (b, set) = (budget(), font_set(&[char_font("A", "Regular", 400, "e\u{301}\u{323}")]));
        let mut x = Normalizer::new(&b, &set);
        x.use_item(FaceNo(0), PLAIN, item_of(""));
        let marks = ['\u{301}', '\u{323}'].into_iter().cycle().take(n);
        let chars: Vec<_> =
            (0..).zip(['e'].into_iter().chain(marks)).map(|(source, c)| CasedChar { c, source }).collect();
        let mut out = MVec::new(&b);
        let before = b.work();
        x.put_cluster(&chars, Missing::Nothing, None, &mut out).unwrap();
        assert_eq!(out.len(), n + 1);
        assert!(b.max_spend() < crate::budget::CANCEL_INTERVAL);
        b.work() - before
    };
    let (small, large) = (work(3_000), work(24_000));
    assert!(large < small * 10, "{small} {large}");
}

/// 版に入る表を凍らせる：書体が持つかを見る字・異体字セレクタ・上の記号。
#[test]
fn tables_are_frozen() {
    let words = every_char().map(|c| {
        let bits = [is_seen(c), is_selector(c), is_above(c)];
        bits.iter().fold(0, |w, &b| w << 1 | u32::from(b))
    });
    assert_eq!(digest(words), 1_234_333_237_037_662_329);
}

/// 異体字の組にした記号も、結合のクラスで並ぶ。
#[test]
fn marks_with_a_sequence_are_ordered() {
    let sets = cmap14(&[Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0x323, 2)] }]);
    let font = char_font_with("A", "Regular", 400, "a\u{301}\u{323}", Os2::default().selection, vec![(0, 5, sets)]);
    assert_eq!(show(&parts(font, "a\u{301}\u{323}\u{fe00}", Missing::Nothing)), "a=1 323=2 301=2");
}

/// まとまりの全部を合成した字の番号は、初めの字のもの。
#[test]
fn source_of_a_whole_cluster() {
    let out = parts(char_font("A", "Regular", 400, "\u{1ec7}"), "e\u{302}\u{323}", Missing::Nothing);
    assert_eq!(out.iter().map(|n| (n.c, n.source, n.cluster)).collect::<Vec<_>>(), [('\u{1ec7}', 10, 10)]);
}

/// 小さなまとまりの手間を、数のまま照らす（払いの抜けを見つけるため）。
#[test]
fn work_of_small_clusters() {
    let old = Ways { thai: false, ..PLAIN };
    let held = "가각\u{1100}\u{1161}\u{11a8}\u{e01}\u{e48}\u{e4d}\u{e32}\u{e1b}\u{f70a}e\u{301}é";
    let texts = [
        "각",
        "\u{1100}\u{1161}\u{11a8}",
        "\u{115f}\u{1161}",
        "\u{e01}\u{e48}\u{e33}",
        "\u{e01}\u{e48}",
        "e\u{302}",
        "\u{1ebf}",
        "e\u{200c}\u{301}",
    ];
    let got = texts.map(|text| {
        let (b, set) = (budget(), font_set(&[char_font("A", "Regular", 400, held)]));
        let mut n = Normalizer::new(&b, &set);
        n.use_item(FaceNo(0), old, item_of(text));
        let chars: Vec<_> = (0..).zip(text.chars()).map(|(source, c)| CasedChar { c, source }).collect();
        let mut out = MVec::new(&b);
        let before = b.work();
        n.put_cluster(&chars, Missing::Nothing, None, &mut out).unwrap();
        b.work() - before
    });
    assert_eq!(got, [693, 488, 1_304, 1_747, 973, 1_671, 1_364, 1_337]);
}

/// 記号の並びの試験の、文の答え（`held` の字を持つ書体で）。
fn marks_of(held: &str, item: ItemWays, aat: bool, texts: impl Iterator<Item = String>) -> Vec<Vec<NormChar>> {
    let (b, set) = (budget(), font_set(&[char_font("A", "Regular", 400, held)]));
    let mut n = Normalizer::new(&b, &set);
    n.use_item(FaceNo(0), Ways { aat, ..PLAIN }, item);
    let one = |text: String| {
        let chars: Vec<_> = (0..).zip(text.chars()).map(|(source, c)| CasedChar { c, source }).collect();
        let mut out = MVec::new(&b);
        n.put_cluster(&chars, Missing::Nothing, None, &mut out).unwrap();
        // 字が増えたり減ったりせず、番号も字と一緒に動く（合わせた字と分けた字のほか）
        for p in out.as_slice() {
            let c = chars[p.source as usize].c;
            assert!(p.c == c || decompose(c).as_slice() != [c] || decompose(p.c).as_slice().contains(&c), "{text}");
        }
        out.as_slice().to_vec()
    };
    texts.map(one).collect()
}

fn with_marks(marks: MarkRule) -> ItemWays {
    ItemWays { marks, ..item_of("") }
}

/// 分けられない結合の記号。
fn every_mark() -> impl Iterator<Item = char> {
    every_char().filter(|&c| props(c).ccc() != 0 && decompose(c).as_slice() == [c])
}

fn hebrew_marks() -> Vec<char> {
    every_mark().filter(|c| ('\u{591}'..'\u{5c8}').contains(c)).collect()
}

fn arabic_marks() -> Vec<char> {
    let arabic = |c: &char| ('\u{610}'..'\u{6ee}').contains(c) || ('\u{8ca}'..'\u{900}').contains(c);
    every_mark().filter(arabic).collect()
}

/// `marks` から `n` 個の並びの全部（先頭が一番遅く変わる）。
fn every_run(marks: &[char], n: u32) -> impl Iterator<Item = String> {
    let m = marks.len();
    (0..m.pow(n)).map(move |k| (0..n).rev().map(|d| marks[k / m.pow(d) % m]).collect())
}

/// 記号の並びの全部で、`hb-shape` 15.2.0 と同じ順（印は、その出力の字の並び）。
#[test]
fn marks_are_ordered_like_harfbuzz() {
    let order = |base: char, marks: &[char], n: u32, rule: MarkRule, aat: bool| {
        let held: String = marks.iter().copied().chain([base]).collect();
        let out = marks_of(&held, with_marks(rule), aat, every_run(marks, n).map(|r| format!("{base}{r}")));
        let words: Vec<u32> = out.iter().flatten().map(|p| u32::from(p.c)).collect();
        assert!(out.iter().flatten().all(|p| p.flags == 0));
        (words.len(), digest(words))
    };
    let (hebrew, arabic) = (hebrew_marks(), arabic_marks());
    assert_eq!((hebrew.len(), arabic.len()), (51, 105));
    let pairs = (7803, 6_696_013_402_613_436_608);
    assert_eq!(order('ש', &hebrew, 2, MarkRule::Hebrew, false), pairs);
    assert_eq!(order('ש', &hebrew, 2, MarkRule::Hebrew, true), pairs);
    // クラスごとに 1 つずつの、3 つの並び
    let mut classes: Vec<char> = Vec::new();
    for &c in &hebrew {
        if classes.iter().all(|&k| props(k).ccc() != props(c).ccc()) {
            classes.push(c);
        }
    }
    assert_eq!(classes.len(), 20);
    assert_eq!(order('ש', &classes, 3, MarkRule::Hebrew, false), (32_000, 2_575_387_546_995_503_833));
    let plain = (32_000, 17_487_716_355_305_101_281);
    assert_eq!(order('ש', &classes, 3, MarkRule::Hebrew, true), plain);
    assert_eq!(order('ש', &classes, 3, MarkRule::Plain, false), plain);
    assert_eq!(order('ب', &arabic, 2, MarkRule::Arabic, false), (33_075, 7_601_980_037_251_098_065));
    assert_eq!(order('ب', &arabic, 2, MarkRule::Arabic, true), (33_075, 18_111_383_753_714_946_769));
    // 前へ出す記号と、クラス 220・230・ほかの記号の、4 つの並び
    let some = |c: &char| "\u{654}\u{655}\u{658}\u{6dc}\u{6e3}\u{651}\u{64e}\u{656}\u{653}\u{670}\u{8f0}".contains(*c);
    let some: Vec<char> = arabic.iter().copied().filter(some).collect();
    assert_eq!(order('ب', &some, 4, MarkRule::Arabic, false), (73_205, 5_174_509_342_602_915_123));
}

/// 全部の結合の記号の、順の段。印は、記号 2 つの全部の組（995,006）を `hb-shape` 15.2.0 に組ませ、入れ替わるかだけから求めた段の番号
/// （0 から。57 段の順で、全部の組が説明できた）。
#[test]
fn every_mark_has_the_rank_of_harfbuzz() {
    let marks: Vec<char> = every_mark().collect();
    let mut classes: Vec<u8> = marks.iter().map(|&c| mark_class(c)).collect();
    classes.sort_unstable();
    classes.dedup();
    assert_eq!((marks.len(), classes.len()), (998, 57));
    let rank = |c: char| classes.binary_search(&mark_class(c)).unwrap() as u32;
    assert_eq!(digest(marks.iter().flat_map(|&c| [u32::from(c), rank(c)])), 6_358_311_695_056_541_278);
    assert!(every_char().all(|c| (mark_class(c) == 0) == (props(c).ccc() == 0)));
    // 前へ出す記号のクラスは、正準で 220 か 230
    let led = |class: u8| marks.iter().filter(|&&c| leads_marks(c) && props(c).ccc() == class).count();
    assert_eq!((led(220), led(230)), (4, 10));
}

/// 読んで分かる例（どれも `hb-shape` 15.2.0）。
#[test]
fn orders_of_marks() {
    let show = |rule: MarkRule, text: &str| {
        show(&marks_of(text, with_marks(rule), false, [text.to_owned()].into_iter())[0])
            .split(' ')
            .map(|s| s.split_once('=').unwrap())
            .map(|(c, g)| format!("{c}{}", g.trim_matches(|c: char| c.is_ascii_digit())))
            .collect::<Vec<_>>()
            .join(" ")
    };
    for (rule, text, want) in [
        // シャッダは母音の前。上のハムザは、その前
        (MarkRule::Arabic, "ب\u{64e}\u{651}", "628 651 64E"),
        (MarkRule::Arabic, "ب\u{64e}\u{651}\u{654}", "628 654 651 64E"),
        (MarkRule::Arabic, "ب\u{64e}\u{654}\u{655}", "628 655 654 64E"),
        (MarkRule::Plain, "ب\u{64e}\u{651}\u{654}", "628 651 64E 654"),
        // 同じクラスの、前へ出さない記号の後ろのものは動かない
        (MarkRule::Arabic, "ب\u{64e}\u{653}\u{654}", "628 64E 653 654"),
        // ダゲシュは母音の前
        (MarkRule::Hebrew, "ש\u{5b8}\u{5bc}\u{5c1}", "5E9 5C1 5BC 5B8"),
        // パタハ・シュワー・メテグは、メテグが前
        (MarkRule::Hebrew, "ש\u{5b7}\u{5b0}\u{5bd}", "5E9 5B7 5BD 5B0"),
        (MarkRule::Plain, "ש\u{5b7}\u{5b0}\u{5bd}", "5E9 5B7 5B0 5BD"),
        // U+034F は並べ替えを止める。止めなくても同じ順なら、印は付かない
        (MarkRule::Arabic, "ب\u{64e}\u{34f}\u{651}", "628 64E 34F~* 651"),
        (MarkRule::Arabic, "ب\u{651}\u{34f}\u{64e}", "628 651 34F~ 64E"),
        (MarkRule::Arabic, "ب\u{64e}\u{34f}\u{654}", "628 64E 34F~* 654"),
        (MarkRule::Plain, "ب\u{64e}\u{34f}\u{654}", "628 64E 34F~ 654"),
        // 前へ出した下の記号（クラスの付け替えのあと）は、クブツより大きく、メテグとは同じ
        (MarkRule::Arabic, "ب\u{655}\u{34f}\u{5bb}", "628 655 34F~* 5BB"),
        (MarkRule::Arabic, "ب\u{655}\u{34f}\u{5bd}", "628 655 34F~ 5BD"),
        // チベット文字：下の母音が、上の母音の前。ツァ・プルが、どちらよりも前
        (MarkRule::Plain, "ལ\u{f7a}\u{f74}", "F63 F74 F7A"),
        (MarkRule::Plain, "ཕ\u{f74}\u{f39}", "F55 F39 F74"),
        (MarkRule::Plain, "ཀ\u{fc6}\u{f74}\u{f71}\u{345}", "F40 F71 F74 345 FC6"),
        // テルグ文字の長さの印は、ビラーマの前
        (MarkRule::Plain, "క\u{c4d}\u{c56}\u{c55}", "C15 C55 C56 C4D"),
        // 印は、並べたあとのすぐ前の記号で決まる
        (MarkRule::Plain, "a\u{301}\u{323}\u{34f}\u{323}", "a 323 301 34F~* 323"),
        (MarkRule::Plain, "a\u{34f}\u{323}", "a 34F~ 323"),
        (MarkRule::Plain, "a\u{301}\u{34f}", "a 301 34F~"),
        (MarkRule::Plain, "a\u{301}\u{34f}\u{34f}\u{323}", "a 301 34F~ 34F~ 323"),
    ] {
        assert_eq!(show(rule, text), want, "{text}");
    }
    // 合成で前の記号が消えても、印は残る
    let out = marks_of(
        "aá\u{301}\u{34f}\u{323}",
        with_marks(MarkRule::Plain),
        false,
        ["a\u{301}\u{34f}\u{323}".to_owned()].into_iter(),
    );
    assert_eq!(
        out[0].iter().map(|p| (p.c, p.flags)).collect::<Vec<_>>(),
        [('á', 0), ('\u{34f}', HIDDEN | HOLDS), ('\u{323}', 0)]
    );
}

/// 前へ出した記号にも、合成は塞がれる（`hb-shape` 15.2.0）。
#[test]
fn led_marks_and_composition() {
    for (held, text, want) in [
        ("ا\u{655}\u{654}\u{653}\u{625}\u{623}\u{622}\u{64e}", "ا\u{64e}\u{655}", "625=5 64E=8"),
        ("ا\u{655}\u{654}\u{653}\u{623}\u{622}\u{64e}", "ا\u{654}\u{655}", "623=5 655=2"),
        ("ا\u{655}\u{654}\u{653}\u{623}\u{622}\u{64e}", "ا\u{64e}\u{653}", "622=6 64E=7"),
        ("ا\u{656}\u{655}\u{625}", "ا\u{656}\u{655}", "627=1 656=2 655=3"),
    ] {
        let gid = |c: char| held.chars().position(|h| h == c).unwrap() + 1;
        let got = &marks_of(held, with_marks(MarkRule::Arabic), false, [text.to_owned()].into_iter())[0];
        let got: Vec<_> = got.iter().map(|p| format!("{:X}={}", u32::from(p.c), gid(p.c))).collect();
        assert_eq!(got.join(" "), want, "{text}");
    }
}

/// U+034F をはさんだ記号の組の全部で、書体の規則が U+034F を飛ばすかが `hb-shape` 15.2.0 と同じ。
#[test]
fn grapheme_joiners_hold_like_harfbuzz() {
    let holds = |base: char, marks: &[char], rule: MarkRule| {
        let held: String = marks.iter().copied().chain([base, '\u{34f}']).collect();
        let texts = marks.iter().flat_map(|x| marks.iter().map(move |y| format!("{base}{x}\u{34f}{y}")));
        let out = marks_of(&held, with_marks(rule), false, texts);
        let words: Vec<u32> = out.iter().map(|o| u32::from(o[2].flags & HOLDS != 0)).collect();
        (words.iter().sum::<u32>(), digest(words))
    };
    let (hebrew, arabic) = (hebrew_marks(), arabic_marks());
    assert_eq!(holds('ש', &hebrew, MarkRule::Hebrew), (1046, 7_776_366_924_336_482_493));
    assert_eq!(holds('ب', &arabic, MarkRule::Arabic), (3556, 445_932_080_196_720_077));
    assert_eq!(holds('a', &arabic, MarkRule::Plain), (2898, 17_134_062_092_598_447_467));
}

/// ヘブライ文字の字と記号の組の全部で、合わさる字が `hb-shape` 15.2.0 と同じ（`GPOS` のない書体）。
#[test]
fn hebrew_presentation_forms() {
    let letters: Vec<char> = ('\u{5d0}'..='\u{5f2}')
        .filter(|&c| !matches!(c, '\u{5eb}'..='\u{5ee}'))
        .chain(('\u{fb1d}'..='\u{fb4f}').filter(|&c| props(c).script().tag() == *b"Hebr"))
        .collect();
    let marks = hebrew_marks();
    let held: String = letters.iter().chain(&marks).collect();
    let texts = || letters.iter().flat_map(|a| marks.iter().map(move |b| format!("{a}{b}")));
    let on = ItemWays { hebrew_forms: true, ..with_marks(MarkRule::Hebrew) };
    let mut words = Vec::new();
    for o in marks_of(&held, on, false, texts()) {
        words.extend(o.iter().map(|p| u32::from(p.c)));
        words.push(u32::from('|'));
    }
    assert_eq!((letters.len(), words.len()), (77, 11_745));
    assert_eq!(digest(words), 3_822_862_089_862_805_535);
    // 頼まれたときの、OpenType の書体だけ
    let two = |item: ItemWays, aat: bool| marks_of(&held, item, aat, ["ש\u{5c1}".to_owned()].into_iter())[0].len();
    assert_eq!((two(on, false), two(on, true), two(with_marks(MarkRule::Hebrew), false)), (1, 2, 2));
    // 書体が持つものだけ
    let part = |held: &str, text: &str| show(&marks_of(held, on, false, [text.to_owned()].into_iter())[0]);
    assert_eq!(part("ש\u{5c1}\u{5bc}\u{fb2a}", "ש\u{5bc}\u{5c1}"), "FB2A=4 5BC=3");
    assert_eq!(part("ש\u{5c1}\u{5bc}\u{fb2a}\u{fb2c}", "ש\u{5bc}\u{5c1}"), "FB2C=5");
    assert_eq!(part("ש\u{5c1}\u{5bc}\u{fb49}", "ש\u{5bc}\u{5c1}"), "FB49=4 5C1=2");
}

/// ヘブライ文字の合成済みの字の表は、字と記号の全部の組で 36 個。どれも割り当てのある字で、正準に同じ。
#[test]
fn hebrew_forms_are_equivalent() {
    let (mut seen, marks) = (0, every_mark().collect::<Vec<_>>());
    for a in ('\u{590}'..='\u{5ff}').chain('\u{fb1d}'..='\u{fb4f}') {
        for &b in &marks {
            let Some(c) = hebrew_form(a, b) else { continue };
            seen += 1;
            let mut parts = decompose(a).as_slice().to_vec();
            parts.push(b);
            parts.sort_by_key(|&c| props(c).ccc());
            assert_eq!(decompose(c).as_slice(), parts, "{a:?} {b:?}");
        }
    }
    assert_eq!(seen, 36);
}

/// 全部を合成した形で見る字（途中の形を書体が持たない）でも、残った記号は同じ順に並ぶ。
#[test]
fn marks_of_a_whole_cluster_are_ordered() {
    let text = "e\u{302}\u{301}\u{64e}\u{34f}\u{64e}\u{651}";
    let got = parts(char_font("A", "Regular", 400, "\u{1ebf}\u{64e}\u{651}"), text, Missing::Nothing);
    assert_eq!(show(&got), "1EBF=1 64E=2 34F=0~* 651=3 64E=2");
}

/// 記号の並びの手間を、数のまま照らす（払いの抜けを見つけるため）。
#[test]
fn work_of_marks() {
    let got = [
        (MarkRule::Plain, "ب\u{64e}\u{651}\u{654}"),
        (MarkRule::Arabic, "ب\u{64e}\u{651}\u{654}"),
        (MarkRule::Arabic, "ب\u{64e}\u{651}\u{654}\u{655}"),
        (MarkRule::Hebrew, "ש\u{5b7}\u{5b0}\u{5bd}"),
        (MarkRule::Plain, "a\u{301}\u{34f}\u{323}"),
    ]
    .map(|(marks, text)| {
        let (b, set) = (budget(), font_set(&[char_font("A", "Regular", 400, text)]));
        let mut n = Normalizer::new(&b, &set);
        n.use_item(FaceNo(0), PLAIN, with_marks(marks));
        let chars: Vec<_> = (0..).zip(text.chars()).map(|(source, c)| CasedChar { c, source }).collect();
        let mut out = MVec::with_capacity(&b, 8).unwrap();
        let before = b.work();
        n.put_cluster(&chars, Missing::Nothing, None, &mut out).unwrap();
        b.work() - before
    });
    assert_eq!(got, [1688, 1696, 2180, 1691, 1658]);
}

/// 32 個を超えて続く記号は、並べ替えない（`hb-shape` 15.2.0。直しも、U+034F をはさんだ別の並びごと）。
#[test]
fn long_runs_keep_their_order() {
    let run = |n: usize| ['\u{64e}', '\u{651}', '\u{654}'].into_iter().cycle().take(n).collect::<String>();
    let held = "ب\u{64e}\u{651}\u{654}\u{34f}";
    for n in [31, 32, 33, 34, 64, 65] {
        for aat in [false, true] {
            let text = ["ب", &run(n), "\u{34f}", &run(6)].concat();
            let got = &marks_of(held, with_marks(MarkRule::Arabic), aat, [text.clone()].into_iter())[0];
            let got: String = got.iter().map(|p| p.c).collect();
            let sorted = |n: usize| -> String {
                let count = |c: char| run(n).chars().filter(|&r| r == c).collect::<String>();
                let order = if aat { ['\u{651}', '\u{64e}', '\u{654}'] } else { ['\u{654}', '\u{651}', '\u{64e}'] };
                order.map(count).concat()
            };
            let first = if n <= 32 { sorted(n) } else { run(n) };
            assert_eq!(got, format!("ب{first}\u{34f}{}", sorted(6)), "{n} {aat}");
        }
    }
}

/// 文字の種類ごとの直し。
#[test]
fn mark_rules_of_scripts() {
    for s in Script::all() {
        for plain_script in [false, true] {
            let want = match &s.tag() {
                b"Hebr" => MarkRule::Hebrew,
                b"Arab" => MarkRule::Arabic,
                // `DFLT` の組で組むシリア文字は、前へ出さない
                b"Syrc" if !plain_script => MarkRule::Arabic,
                _ => MarkRule::Plain,
            };
            assert_eq!(MarkRule::of(s, plain_script), want);
        }
    }
}
