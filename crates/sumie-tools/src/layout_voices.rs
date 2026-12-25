//! `layout-diff` の、本物の組みで照らす文の材料：書体の並びと、その書体（か、並びの後ろの書体）が持つ字の言葉と、組みに効く宣言。
//!
//! 右から左の文字は、双方向の文（[`EMBEDDED_TURNED`]・[`SYSTEM_TURNED`]）だけ。字形の並べ替えの要る文字は、`morx` で組む書体だけ（`GSUB` の
//! 書体の並べ替えは M6）。

use sumie_testkit::chacha::ChaCha;

/// 書体の並び 1 つ。
#[derive(Debug)]
pub struct Voice {
    /// `font-family` の値（中の引用符は `'`）
    pub families: &'static str,
    /// 言葉の組（組を選んでから、言葉を選ぶ）
    pub words: &'static [&'static [&'static str]],
}

/// カーニングのある並び・`f` の合字・数字・記号。
const LATIN: &[&str] = &[
    "AVATAR", "To", "Ty.", "Wa", "P.", "LT", "Yo", "r.", "f.", "11", "Aw", "VA", "T-shirt", "RT", "xo", "kv", "office",
    "affine", "fluffy", "first", "flat", "fi", "ff", "fjord", "The", "act", "star", "(AV)", "f)", "Qu", "gj", "50%",
    "3/4", "1/2", "2026", "A", "b", "i", "l", "&", "W,",
];
/// ASCII の外の英字と記号。
const SIGNS: &[&str] = &[
    "\u{201c}T\u{201d}",
    "\u{2018}A\u{2019}",
    "x\u{2013}y",
    "A\u{2014}V",
    "\u{c9}t\u{e9}",
    "na\u{ef}ve",
    "\u{df}",
    "\u{f8}",
    "\u{a9}",
    "50\u{a0}%",
    "\u{b7}",
    "\u{fb01}",
    "\u{2026}",
    "\u{a7}3",
    "1\u{202f}000",
];
/// 結合の記号（合成済みの字になるもの・重なるもの・前の字だけでは決まらないもの）。
const MARKS: &[&str] = &[
    "e\u{301}",
    "A\u{30a}",
    "n\u{303}",
    "a\u{323}\u{302}",
    "o\u{302}\u{301}",
    "q\u{301}",
    "x\u{323}",
    "f\u{308}",
    "i\u{308}",
    "T\u{323}V",
    "\u{ea}\u{301}",
    "u\u{31b}\u{323}",
];
const VIETNAMESE: &[&str] = &["Vi\u{1ec7}t", "\u{1ea9}m", "\u{1b0}\u{1edb}c", "\u{110}\u{1ed3}ng", "Ph\u{1edf}"];
const GREEK: &[&str] = &[
    "\u{391}\u{3cd}\u{3c4}\u{3b7}",
    "\u{3a4}\u{391}",
    "\u{3ce}",
    "\u{3b1}\u{301}",
    "\u{393}.",
    "\u{39f}\u{3b4}\u{3cc}\u{3c2}",
];
const CYRILLIC: &[&str] = &[
    "\u{410}\u{442}\u{443}",
    "\u{413}\u{410}\u{417}",
    "\u{415}\u{308}",
    "\u{438}\u{306}",
    "\u{422}\u{430}",
    "\u{443}.",
    "\u{416}\u{443}\u{43a}",
];
/// 和文：約物・かな・漢字・半角カナ・全角の英数字。
const JAPANESE: &[&str] = &[
    "\u{300c}\u{6f22}\u{5b57}\u{300d}",
    "\u{ff08}\u{4e00}\u{ff09}",
    "\u{3002}\u{300d}\u{300c}",
    "\u{3001}\u{ff08}",
    "\u{3002}",
    "\u{3001}",
    "\u{30fb}",
    "\u{30fc}",
    "\u{304b}\u{3099}",
    "\u{304c}",
    "\u{30ab}\u{30bf}\u{30ab}\u{30ca}",
    "\u{ff76}\u{ff9e}",
    "\u{ff8a}\u{ff9f}\u{ff70}",
    "\u{ff11}\u{ff12}",
    "\u{ff21}\u{ff36}",
    "\u{ff01}\u{ff1f}",
    "\u{3000}",
    "\u{6771}\u{4eac}",
    "\u{306e}",
    "\u{300e}\u{672c}\u{300f}",
    "\u{301c}",
    "\u{3005}",
    "\u{ff09}\u{ff08}",
    "\u{ff1a}",
];
const KOREAN: &[&str] =
    &["\u{d55c}\u{ad6d}\u{c5b4}", "\u{ac00}", "\u{1112}\u{1161}\u{11ab}", "\u{ac12}.", "\u{c11c}\u{c6b8}"];
const CHINESE: &[&str] = &[
    "\u{4f60}\u{597d}\u{ff0c}",
    "\u{4e16}\u{754c}\u{3002}",
    "\u{300a}\u{4e66}\u{300b}",
    "\u{ff1b}",
    "\u{5317}\u{4eac}",
];
/// タイ文字：声調と母音の重なり・「ำ」。
const THAI: &[&str] = &[
    "\u{e44}\u{e17}\u{e22}",
    "\u{e01}\u{e35}\u{e48}",
    "\u{e1b}\u{e39}\u{e48}",
    "\u{e19}\u{e49}\u{e33}",
    "\u{e17}\u{e35}\u{e48}\u{e19}\u{e35}\u{e48}",
    "\u{e0d}\u{e38}",
    "\u{e1b}\u{e49}\u{e32}",
];
/// ラオ文字：声調と母音の重なり・「ຳ」（書体の `morx` が字形を挿す）。
const LAO: &[&str] = &[
    "\u{ea5}\u{eb2}\u{ea7}",
    "\u{e99}\u{ec9}\u{eb3}",
    "\u{e94}\u{eb5}",
    "\u{e81}\u{eb4}\u{e99}",
    "\u{e84}\u{eb3}",
    "\u{e97}\u{eb5}\u{ec8}",
    "\u{ea2}\u{eb9}\u{ec8}",
];
/// デーヴァナーガリー：前に回る母音・結んだ子音・頭の「र्」。
const DEVANAGARI: &[&str] = &[
    "\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940}",
    "\u{915}\u{94d}\u{937}\u{924}\u{94d}\u{930}\u{93f}\u{92f}",
    "\u{915}\u{93f}\u{924}\u{93e}\u{92c}",
    "\u{92a}\u{94d}\u{930}\u{947}\u{92e}",
    "\u{927}\u{930}\u{94d}\u{92e}",
    "\u{938}\u{94d}\u{924}\u{94d}\u{930}\u{940}",
    "\u{915}\u{93f}",
    "\u{928}\u{92e}\u{903}",
    "\u{91c}\u{94d}\u{91e}\u{93e}\u{928}",
    "\u{967}\u{968}",
];
/// ベンガル：前に回る母音と、左右に分かれる母音。
const BENGALI: &[&str] = &[
    "\u{9ac}\u{9be}\u{982}\u{9b2}\u{9be}",
    "\u{995}\u{9bf}",
    "\u{995}\u{9cb}",
    "\u{995}\u{9cd}\u{9b7}\u{9ae}\u{9be}",
    "\u{9a6}\u{9c7}\u{9b6}",
    "\u{995}\u{9b0}\u{9cd}\u{9ae}",
    "\u{9b8}\u{9cd}\u{9a4}\u{9cd}\u{9b0}\u{9c0}",
];
/// タミル：前に回る母音と、左右に分かれる母音。
const TAMIL: &[&str] = &[
    "\u{ba4}\u{bae}\u{bbf}\u{bb4}\u{bcd}",
    "\u{b95}\u{bca}",
    "\u{b95}\u{bc8}",
    "\u{ba8}\u{bc0}",
    "\u{bb8}\u{bcd}\u{bb0}\u{bc0}",
    "\u{baa}\u{bcb}",
];
/// ミャンマー：前に回る母音・囲む子音・まとまりの頭になる記号。
const MYANMAR: &[&str] = &[
    "\u{1019}\u{103c}\u{1014}\u{103a}\u{1019}\u{102c}",
    "\u{1000}\u{102d}\u{102f}",
    "\u{1000}\u{103c}\u{1031}\u{102c}\u{1004}\u{103a}\u{1038}",
    "\u{1005}\u{102c}",
    "\u{101b}\u{1031}\u{1038}",
    "\u{101e}\u{103d}\u{102c}\u{1038}",
];
/// クメール：下に付く子音と、前に回る母音。
const KHMER: &[&str] = &[
    "\u{1781}\u{17d2}\u{1798}\u{17c2}\u{179a}",
    "\u{1797}\u{17b6}\u{179f}\u{17b6}",
    "\u{178f}\u{17d2}\u{179a}\u{17b8}",
    "\u{1780}\u{17be}\u{178f}",
    "\u{179f}\u{17d2}\u{179a}\u{17bb}\u{1780}",
    "\u{1791}\u{17c5}",
];
/// 楽譜の記号（基の字と、上下に付く記号）。
const NEUMES: &[&str] = &[
    "\u{1cf50}",
    "\u{1cf50}\u{1cf00}",
    "\u{1cf51}\u{1cf01}\u{1cf30}",
    "\u{1cf60}\u{1cf42}",
    "\u{1cf55}\u{1cf33}\u{1cf00}",
    "\u{1cf70}\u{1cf05}",
];

/// ヘブライ文字（試験の書体の持つ字だけ）：点の付いた字・かっこ・数字。
const HEBREW: &[&str] = &[
    "\u{5d0}\u{5d1}",
    "\u{5e9}\u{5dc}\u{5d1}",
    "\u{5d1}\u{5bc}\u{5b7}\u{5dc}",
    "\u{5dc}\u{5d0}",
    "(\u{5d0}\u{5d1})",
    "1\u{5d0}",
    "\u{5d0}\u{5b7}\u{5d1}\u{5b0}",
    "\u{5e9}\u{5c1}",
    "\u{5d1}",
];
/// ヘブライ文字の、ふつうの言葉と、数・記号の混ざったもの。
const HEBREW_WORDS: &[&str] = &[
    "\u{5e9}\u{5dc}\u{5d5}\u{5dd}",
    "\u{5e2}\u{5d5}\u{5dc}\u{5dd}",
    "\u{5d1}\u{5bc}\u{5b0}\u{5e8}\u{5b5}\u{5d0}\u{5e9}\u{5b4}\u{5c1}\u{5d9}\u{5ea}",
    "\u{5d1}\u{5b5}\u{5bc}\u{5d9}\u{5ea}\u{5be}\u{5dc}\u{5b6}\u{5d7}\u{5b6}\u{5dd}",
    "\u{5d0}-\u{5d1}",
    "(\u{5d2}\u{5d3})",
    "\u{20aa}5",
    "12.5%",
    "\u{5d4}\u{5f3}",
    "\u{5d0}\u{5f4}\u{5d1}",
    "!",
];
/// アラビア文字：つながる形・ラームアリフ・母音の点・2 種類の数字・記号。
const ARABIC: &[&str] = &[
    "\u{633}\u{644}\u{627}\u{645}",
    "\u{644}\u{627}",
    "\u{627}\u{644}\u{639}\u{631}\u{628}\u{64a}\u{629}",
    "\u{643}\u{650}\u{62a}\u{64e}\u{627}\u{628}",
    "\u{645}\u{62d}\u{645}\u{62f}",
    "\u{661}\u{662}\u{663}",
    "12",
    "(\u{628})",
    "\u{61f}",
    "\u{60c}",
    "\u{628}\u{640}\u{628}",
    "\u{67e}\u{686}",
    "\u{6f4}\u{6f5}",
];
/// 右から左の文に混ざる、左から右の言葉。
const MIXED_IN: &[&str] = &["AV", "To", "abc", "fi", "x.", "12", "(a)", "3,4", "1-2", "$5", "%", "a b"];

const WESTERN: &[&[&str]] = &[LATIN, LATIN, SIGNS, MARKS, GREEK, CYRILLIC, VIETNAMESE];
const EUROPEAN: &[&[&str]] = &[LATIN, LATIN, SIGNS];
const ENGLISH: &[&[&str]] = &[LATIN];
const EASTERN: &[&[&str]] = &[JAPANESE, JAPANESE, LATIN];

/// 埋め込む書体（`tests/fonts/`）の並び。どれも、終わりの 2 つがほとんどの字を持つ。
pub const EMBEDDED: &[Voice] = &[
    Voice { families: "'Noto Sans','Mplus 1p'", words: WESTERN },
    Voice { families: "'Noto Serif','Noto Sans','Mplus 1p'", words: WESTERN },
    Voice { families: "'Source Sans Pro','Noto Sans','Mplus 1p'", words: WESTERN },
    Voice { families: "'Source Sans Pro','Noto Sans','Mplus 1p'", words: &[LATIN, JAPANESE, CYRILLIC] },
    Voice { families: "'Mplus 1p','Noto Sans'", words: EASTERN },
    Voice { families: "'Mplus 1p','Noto Sans'", words: &[JAPANESE] },
    Voice { families: "'Noto Mono','Noto Sans','Mplus 1p'", words: EUROPEAN },
    Voice { families: "'Roboto Flex','Noto Sans','Mplus 1p'", words: ENGLISH },
    Voice { families: "'Sedgwick Ave Display','Noto Sans','Mplus 1p'", words: EUROPEAN },
    Voice { families: "Yellowtail,'Noto Sans','Mplus 1p'", words: ENGLISH },
    Voice { families: "Amiri,'Noto Sans','Mplus 1p'", words: EUROPEAN },
    Voice { families: "'Sumie Test Chws','Mplus 1p','Noto Sans'", words: EASTERN },
    Voice { families: "'Sumie Test Halt','Mplus 1p','Noto Sans'", words: EASTERN },
    Voice { families: "'Noto Znamenny Musical Notation','Noto Sans','Mplus 1p'", words: &[NEUMES, NEUMES, LATIN] },
];

/// macOS のシステムの書体の並び（手元だけ）。
pub const SYSTEM: &[Voice] = &[
    Voice { families: "Times", words: WESTERN },
    Voice { families: "Helvetica", words: WESTERN },
    Voice { families: "Courier", words: EUROPEAN },
    Voice { families: "'Hoefler Text'", words: EUROPEAN },
    Voice { families: "'STIX Two Text'", words: WESTERN },
    Voice { families: "system-ui", words: WESTERN },
    Voice { families: "system-ui", words: &[LATIN, MARKS] },
    Voice { families: "Arial", words: WESTERN },
    Voice { families: "'Times New Roman'", words: WESTERN },
    Voice { families: "'Helvetica Neue'", words: WESTERN },
    Voice { families: "Georgia", words: WESTERN },
    Voice { families: "Verdana", words: WESTERN },
    Voice { families: "'Avenir Next'", words: EUROPEAN },
    Voice { families: "Palatino", words: EUROPEAN },
    Voice { families: "Baskerville", words: EUROPEAN },
    Voice { families: "Didot", words: EUROPEAN },
    Voice { families: "Futura", words: EUROPEAN },
    Voice { families: "'Gill Sans'", words: EUROPEAN },
    Voice { families: "Optima", words: EUROPEAN },
    Voice { families: "'Apple Chancery'", words: EUROPEAN },
    Voice { families: "Zapfino", words: ENGLISH },
    Voice { families: "Menlo", words: EUROPEAN },
    Voice { families: "'Hiragino Sans'", words: EASTERN },
    Voice { families: "'Hiragino Mincho ProN'", words: EASTERN },
    Voice { families: "'Hiragino Maru Gothic ProN'", words: EASTERN },
    Voice { families: "Helvetica,'Hiragino Sans'", words: EASTERN },
    Voice { families: "system-ui,'Hiragino Sans'", words: EASTERN },
    Voice { families: "'Hoefler Text','Hiragino Mincho ProN'", words: EASTERN },
    Voice { families: "Thonburi", words: &[THAI, THAI, LATIN] },
    Voice { families: "Helvetica,Thonburi", words: &[THAI, LATIN] },
    Voice { families: "Tahoma", words: &[THAI, LATIN] },
    Voice { families: "Ayuthaya", words: &[THAI, THAI, LATIN] },
    Voice { families: "Silom", words: &[THAI] },
    Voice { families: "'Lao Sangam MN'", words: &[LAO] },
    Voice { families: "'Devanagari Sangam MN'", words: &[DEVANAGARI] },
    Voice { families: "'Devanagari MT'", words: &[DEVANAGARI] },
    Voice { families: "'Bangla Sangam MN'", words: &[BENGALI] },
    Voice { families: "'Tamil MN'", words: &[TAMIL] },
    Voice { families: "'Myanmar Sangam MN'", words: &[MYANMAR] },
    Voice { families: "'Khmer Sangam MN'", words: &[KHMER] },
    Voice { families: "'Apple SD Gothic Neo'", words: &[KOREAN, KOREAN, LATIN] },
    Voice { families: "'Songti SC'", words: &[CHINESE, CHINESE, LATIN] },
];

/// 双方向の文の、埋め込む書体の並び。
pub const EMBEDDED_TURNED: &[Voice] = &[
    Voice { families: "'Sumie Test Hebrew','Noto Sans','Mplus 1p'", words: &[HEBREW, HEBREW, MIXED_IN] },
    Voice { families: "'Noto Sans','Sumie Test Hebrew','Mplus 1p'", words: &[HEBREW, MIXED_IN] },
    Voice { families: "Amiri,'Noto Sans','Mplus 1p'", words: &[ARABIC, ARABIC, MIXED_IN] },
    Voice { families: "'Noto Sans',Amiri,'Mplus 1p'", words: &[ARABIC, MIXED_IN] },
    Voice { families: "'Sumie Test Hebrew',Amiri,'Mplus 1p'", words: &[HEBREW, ARABIC, MIXED_IN] },
];

/// 同じく、macOS のシステムの書体の並び。
pub const SYSTEM_TURNED: &[Voice] = &[
    Voice { families: "Arial", words: &[HEBREW_WORDS, ARABIC, MIXED_IN] },
    Voice { families: "'Times New Roman'", words: &[HEBREW_WORDS, ARABIC, MIXED_IN] },
    Voice { families: "'Arial Hebrew'", words: &[HEBREW_WORDS, HEBREW_WORDS, MIXED_IN] },
    Voice { families: "'Lucida Grande'", words: &[HEBREW_WORDS, MIXED_IN] },
    Voice { families: "'Geeza Pro'", words: &[ARABIC, ARABIC, MIXED_IN] },
    Voice { families: "Tahoma", words: &[HEBREW_WORDS, ARABIC, MIXED_IN] },
    Voice { families: "'Al Nile'", words: &[ARABIC, MIXED_IN] },
    Voice { families: "Baghdad", words: &[ARABIC, MIXED_IN] },
    Voice { families: "'SF Arabic'", words: &[ARABIC, MIXED_IN] },
    Voice { families: "'SF Hebrew'", words: &[HEBREW_WORDS, MIXED_IN] },
    Voice { families: "Helvetica,'Arial Hebrew','Geeza Pro'", words: &[HEBREW_WORDS, ARABIC, MIXED_IN] },
];

/// 組みに効く宣言と、その値。`opsz` は 1 つの値だけ：`system-ui` では、書いた値が画面の px と（軸の範囲に収めたあとで）ちょうど同じなら、Chrome が
/// 指定を捨てて、倍率を掛ける前の文字の大きさに合わせる。`unicase` は入れない（`smcp` だけを持つ書体の大文字が違う。ADR-249 の既知の差）。
/// `oblique` の角度は書かない：家に斜体の書体があるとき、Chrome は、ウェブの書体では角度に近い方（立体のこともある）を、システムの書体では
/// 斜体を選ぶ（sumie は後の方）。
const VALUES: &[(&str, &[&str])] = &[
    ("font-kerning", &["none", "normal", "auto"]),
    (
        "font-variant-ligatures",
        &[
            "none",
            "no-common-ligatures",
            "common-ligatures",
            "discretionary-ligatures",
            "historical-ligatures",
            "no-contextual",
        ],
    ),
    ("text-spacing-trim", &["space-all", "trim-start", "normal"]),
    (
        "font-feature-settings",
        &[
            "'kern' 0", "'liga' 0", "'palt'", "'halt'", "'pwid'", "'hwid'", "'smcp'", "'c2sc'", "'onum'", "'tnum'",
            "'frac'", "'dlig'", "'ss01'", "'zero'", "'chws' 0", "'chws'", "'calt' 0", "'swsh'", "'salt'", "'sups'",
            "'ccmp' 0", "'mark' 0", "'dist' 0",
        ],
    ),
    (
        "font-variant-numeric",
        &[
            "oldstyle-nums",
            "tabular-nums",
            "proportional-nums",
            "diagonal-fractions",
            "slashed-zero",
            "ordinal",
            "lining-nums",
        ],
    ),
    ("font-variant-east-asian", &["proportional-width", "full-width", "jis78", "traditional", "ruby"]),
    ("font-variant-position", &["sub", "super"]),
    ("font-variant-caps", &["small-caps", "all-small-caps", "petite-caps", "titling-caps"]),
    ("font-weight", &["100", "300", "500", "550", "600", "700", "900"]),
    ("font-weight", &["700", "300"]),
    ("font-style", &["italic", "oblique"]),
    ("font-stretch", &["75%", "125%"]),
    ("font-size-adjust", &["0.5", "0.6", "cap-height 0.7", "ch-width 0.6", "ex-height 0.45"]),
    ("font-synthesis", &["none", "weight", "style", "small-caps"]),
    ("font-optical-sizing", &["none"]),
    ("font-variation-settings", &["'wght' 550", "'wdth' 80", "'opsz' 24", "'wght' 720.5"]),
    ("text-rendering", &["optimizeLegibility", "optimizeSpeed", "geometricPrecision", "auto"]),
    ("letter-spacing", &["0", "0.5px", "-1px"]),
];
const LANGUAGES: &[&str] = &["en", "ja", "zh-Hans", "zh-Hant", "ko", "tr", "sr", "el", "vi", "nl", "de", "ro"];

/// 宣言 1 つ。
pub fn declaration(r: &mut ChaCha) -> (&'static str, &'static str) {
    let (name, values) = r.pick(VALUES).unwrap();
    (name, r.pick(values).unwrap())
}

pub fn language(r: &mut ChaCha) -> &'static str {
    r.pick(LANGUAGES).unwrap()
}

/// まとまりが必ず切れる、見えない字。
const HIDDEN: [char; 5] = ['\u{200b}', '\u{ad}', '\u{2060}', '\u{feff}', '\u{200e}'];

/// `count` 個までの言葉をつないだ文（ときどき空白・U+200C・見えない字をはさむ）。
pub fn line(r: &mut ChaCha, voice: &Voice, count: u64) -> String {
    let mut out = String::new();
    for _ in 0..r.range(1, count) {
        match r.below(20) {
            0..6 => out.push(' '),
            // 空白の字形を持たない書体では、Chrome は見えない字の字形を消し、前の字とひとまとまりにする（既知の差）
            6 if !voice.families.contains("Sumie Test") => out.push('\u{200c}'),
            7 if !voice.families.contains("Sumie Test") => out.push(*r.pick(&HIDDEN).unwrap()),
            _ => {}
        }
        let words = r.pick(voice.words).unwrap();
        out.push_str(r.pick(words).unwrap());
    }
    if r.chance(1, 8) {
        out.push(' ');
    }
    out
}
