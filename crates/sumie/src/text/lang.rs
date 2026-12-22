//! 言語の札（BCP 47。`xml:lang`・`lang` の値）から、書体の札（OpenType の LangSys のタグ）への写し。
//!
//! `locl` のような、言語で変わる feature を選ぶのに使う。書体の代わりを選ぶ言語（`font::spec::cjk_lang`）とは別の写し。
//!
//! - 出どころは OpenType 1.9.1 の仕様の「Language system tags」の頁。いくつかある札を試す順と、長い札の読み方は、`hb-shape` 15.2.0 と
//!   Chrome 159（言語ごとに違う字形を返す書体）で、2 文字と 3 文字の札の全部と、長い札 170 個ほどを照らした
//! - 表に置くのは、2 文字の札の全部と、3 文字の札のうち答えが特別なもの（よそで使う札に写るもの・何にも写らないもの）。ほかの 3 文字の
//!   札は、大文字にしたものを札とみる。だから、表にない 3 文字の札で、書体がその大文字の札を別の言語に使っていれば、Chrome と違う（手元の
//!   書体が持つ札とは重ならないことを確かめた）

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::sfnt::Tag;
use crate::mem::lower_bound;

/// 書体の札を、試す順に（空は、言語の指定なし：書体の既定の LangSys）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LangTags {
    tags: [Tag; MAX_LANG_TAGS],
    len: usize,
}

/// 1 つの言語の札の数の上限。
pub(crate) const MAX_LANG_TAGS: usize = 3;

impl LangTags {
    const NONE: LangTags = LangTags { tags: [Tag(*b"dflt"); MAX_LANG_TAGS], len: 0 };

    /// 4 バイトずつ続けて書いた札から。
    fn of(tags: &[u8]) -> LangTags {
        let mut out = LangTags::NONE;
        for (slot, k) in out.tags.iter_mut().zip(0usize..) {
            let Some(t) = tags.get(k.saturating_mul(4)..).and_then(|t| t.first_chunk::<4>()) else { break };
            *slot = Tag(*t);
            out.len = out.len.saturating_add(1);
        }
        out
    }

    pub(crate) fn as_slice(&self) -> &[Tag] {
        self.tags.get(..self.len).unwrap_or(&[])
    }
}

/// 頭の言語（小文字。2 文字なら後ろに空白）と、その書体の札（試す順に続けて書く。空は「写らない」）。頭の言語の小さい順。
#[rustfmt::skip]
static LANGS: [([u8; 3], &[u8]); 356] = [
    (*b"aa ", b"AFR "), (*b"aao", b"ARA "), (*b"ab ", b"ABK "), (*b"abh", b"ARA "), (*b"abv", b"ARA "), (*b"acm", b"ARA "),
    (*b"acq", b"ARA "), (*b"acw", b"ARA "), (*b"acx", b"ARA "), (*b"adf", b"ARA "), (*b"aeb", b"ARA "), (*b"aec", b"ARA "),
    (*b"af ", b"AFK "), (*b"afb", b"ARA "), (*b"afk", b""), (*b"aht", b"ATH "), (*b"ajp", b"ARA "), (*b"ajt", b"ARA "),
    (*b"ak ", b"AKA "), (*b"am ", b"AMH "), (*b"an ", b"ARG "), (*b"apa", b"ATH "), (*b"apc", b"ARA "), (*b"apd", b"ARA "),
    (*b"apj", b"ATH "), (*b"apk", b"ATH "), (*b"apl", b"ATH "), (*b"apm", b"ATH "), (*b"apw", b"ATH "), (*b"ar ", b"ARA "),
    (*b"arb", b"ARA "), (*b"arq", b"ARA "), (*b"ars", b"ARA "), (*b"ary", b"MOR ARA "), (*b"arz", b"ARA "), (*b"as ", b"ASM "),
    (*b"auz", b"ARA "), (*b"av ", b"AVR "), (*b"avl", b"ARA "), (*b"ay ", b"AYM "), (*b"ayh", b"ARA "), (*b"ayl", b"ARA "),
    (*b"ayn", b"ARA "), (*b"ayp", b"ARA "), (*b"az ", b"AZE "), (*b"azj", b"AZE "), (*b"ba ", b"BSH "), (*b"bbz", b"ARA "),
    (*b"bcr", b"ATH "), (*b"be ", b"BEL "), (*b"bea", b"ATH "), (*b"bg ", b"BGR "), (*b"bi ", b"BIS CPP "), (*b"bjn", b"MLY "),
    (*b"bm ", b"BMB "), (*b"bn ", b"BEN "), (*b"bo ", b"TIB "), (*b"br ", b"BRE "), (*b"bs ", b"BOS "), (*b"bsh", b""),
    (*b"btj", b"MLY "), (*b"bve", b"MLY "), (*b"bvu", b"MLY "), (*b"ca ", b"CAT "), (*b"caf", b"CRR ATH "), (*b"cdo", b"ZHS "),
    (*b"ce ", b"CHE "), (*b"ch ", b"CHA "), (*b"chp", b"CHP SAY "), (*b"cjy", b"ZHS "), (*b"clc", b"ATH "), (*b"cls", b"SAN "),
    (*b"cmn", b"ZHS "), (*b"cnp", b"ZHS "), (*b"cnr", b"SRB "), (*b"co ", b"COS "), (*b"coa", b"MLY "), (*b"coq", b"ATH "),
    (*b"cpx", b"ZHS "), (*b"cr ", b"CRE "), (*b"crh", b"CRT "), (*b"crr", b""), (*b"crt", b""), (*b"crx", b"CRR ATH "),
    (*b"cs ", b"CSY "), (*b"csp", b"ZHS "), (*b"ctc", b"ATH "), (*b"cu ", b"CSL "), (*b"cv ", b"CHU "), (*b"cy ", b"WEL "),
    (*b"czh", b"ZHS "), (*b"czo", b"ZHS "), (*b"da ", b"DAN "), (*b"de ", b"DEU "), (*b"den", b"SLA ATH "), (*b"dgr", b"ATH "),
    (*b"dhd", b"MAW "), (*b"drw", b"DRI FAR "), (*b"dty", b"NEP "), (*b"dup", b"MLY "), (*b"dv ", b"DIV "), (*b"dz ", b"DZN "),
    (*b"ee ", b"EWE "), (*b"el ", b"ELL "), (*b"en ", b"ENG "), (*b"eo ", b"NTO "), (*b"es ", b"ESP "), (*b"et ", b"ETI "),
    (*b"eu ", b"EUQ "), (*b"fa ", b"FAR "), (*b"far", b""), (*b"ff ", b"FUL "), (*b"fi ", b"FIN "), (*b"fj ", b"FJI "),
    (*b"fo ", b"FOS "), (*b"fr ", b"FRA "), (*b"fy ", b"FRI "), (*b"ga ", b"IRI "), (*b"gan", b"ZHS "), (*b"gce", b"ATH "),
    (*b"gd ", b"GAE "), (*b"gl ", b"GAL "), (*b"gn ", b"GUA "), (*b"gu ", b"GUJ "), (*b"gv ", b"MNX "), (*b"gwi", b"ATH "),
    (*b"ha ", b"HAU "), (*b"haa", b"ATH "), (*b"hak", b"ZHS "), (*b"he ", b"IWR "), (*b"hi ", b"HIN "), (*b"hji", b"MLY "),
    (*b"hnm", b"ZHS "), (*b"ho ", b"HMO CPP "), (*b"hoi", b"ATH "), (*b"hr ", b"HRV "), (*b"hsn", b"ZHS "),
    (*b"ht ", b"HAI CPP "), (*b"hu ", b"HUN "), (*b"hup", b"ATH "), (*b"hy ", b"HYE0HYE "), (*b"hyw", b"HYE "),
    (*b"hz ", b"HER "), (*b"ia ", b"INA "), (*b"id ", b"IND MLY "), (*b"ie ", b"ILE "), (*b"ig ", b"IBO "), (*b"ii ", b"YIM "),
    (*b"ik ", b"IPK "), (*b"ike", b"INU INUK"), (*b"in ", b"IND MLY "), (*b"ing", b"ATH "), (*b"io ", b"IDO "),
    (*b"is ", b"ISL "), (*b"it ", b"ITA "), (*b"iu ", b"INU INUK"), (*b"iw ", b"IWR "), (*b"ja ", b"JAN "), (*b"jak", b"MLY "),
    (*b"jan", b""), (*b"jax", b"MLY "), (*b"ji ", b"JII "), (*b"jv ", b"JAV "), (*b"jw ", b"JAV "), (*b"ka ", b"KAT "),
    (*b"kg ", b"KON0"), (*b"ki ", b"KIK "), (*b"kj ", b"KUA "), (*b"kk ", b"KAZ "), (*b"kkz", b"ATH "), (*b"kl ", b"GRN "),
    (*b"km ", b"KHM "), (*b"kn ", b"KAN "), (*b"ko ", b"KOR "), (*b"koy", b"ATH "), (*b"kr ", b"KNR "), (*b"ks ", b"KSH "),
    (*b"ktw", b"ATH "), (*b"ku ", b"KUR "), (*b"kuu", b"ATH "), (*b"kv ", b"KOM "), (*b"kvb", b"MLY "), (*b"kvr", b"MLY "),
    (*b"kw ", b"COR "), (*b"kxd", b"MLY "), (*b"ky ", b"KIR "), (*b"la ", b"LAT "), (*b"lb ", b"LTZ "), (*b"lce", b"MLY "),
    (*b"lcf", b"MLY "), (*b"lg ", b"LUG "), (*b"li ", b"LIM "), (*b"liw", b"MLY "), (*b"ln ", b"LIN "), (*b"lo ", b"LAO "),
    (*b"lt ", b"LTH "), (*b"lth", b""), (*b"lu ", b"LUB "), (*b"luh", b"ZHS "), (*b"lv ", b"LVI "), (*b"lzh", b"ZHT "),
    (*b"maw", b""), (*b"max", b"MLY CPP "), (*b"meo", b"MLY "), (*b"mfa", b"MFA MLY "), (*b"mfb", b"MLY "), (*b"mg ", b"MLG "),
    (*b"mh ", b"MAH "), (*b"mi ", b"MRI "), (*b"mk ", b"MKD "), (*b"ml ", b"MAL MLR "), (*b"mn ", b"MNG "), (*b"mnp", b"ZHS "),
    (*b"mnw", b"MON MONT"), (*b"mo ", b"MOL ROM "), (*b"mqg", b"MLY "), (*b"mr ", b"MAR "), (*b"ms ", b"MLY "),
    (*b"msi", b"MLY CPP "), (*b"mt ", b"MTS "), (*b"mtr", b"MAW "), (*b"mui", b"MLY "), (*b"mvb", b"ATH "), (*b"mve", b"MAW "),
    (*b"mwr", b"MAW "), (*b"my ", b"BRM "), (*b"na ", b"NAU "), (*b"nan", b"ZHS "), (*b"nb ", b"NOR "), (*b"nd ", b"NDB "),
    (*b"ne ", b"NEP "), (*b"ng ", b"NDG "), (*b"nl ", b"NLD "), (*b"nn ", b"NYN "), (*b"no ", b"NOR "), (*b"npi", b"NEP "),
    (*b"nr ", b"NDB "), (*b"nsm", b""), (*b"nv ", b"NAV ATH "), (*b"ny ", b"CHI "), (*b"oc ", b"OCI "), (*b"oj ", b"OJB "),
    (*b"om ", b"ORO "), (*b"or ", b"ORI "), (*b"orn", b"MLY "), (*b"ors", b"MLY "), (*b"os ", b"OSS "), (*b"pa ", b"PAN "),
    (*b"pal", b""), (*b"pel", b"MLY "), (*b"pes", b"FAR "), (*b"pga", b"ARA CPP "), (*b"pi ", b"PAL "), (*b"pl ", b"PLK "),
    (*b"prp", b"GUJ "), (*b"prs", b"DRI FAR "), (*b"ps ", b"PAS "), (*b"pse", b"MLY "), (*b"pt ", b"PTG "), (*b"qu ", b"QUZ "),
    (*b"qwt", b"ATH "), (*b"rm ", b"RMS "), (*b"rn ", b"RUN "), (*b"ro ", b"ROM "), (*b"ru ", b"RUS "), (*b"rw ", b"RUA "),
    (*b"rwr", b"MAW "), (*b"sa ", b"SAN "), (*b"sah", b"YAK "), (*b"sc ", b"SRD "), (*b"scs", b"SCS SLA "), (*b"sd ", b"SND "),
    (*b"se ", b"NSM "), (*b"sek", b"ATH "), (*b"sg ", b"SGO "), (*b"sh ", b"BOS HRV SRB "), (*b"shu", b"ARA "),
    (*b"si ", b"SNH "), (*b"sjc", b"ZHS "), (*b"sk ", b"SKY "), (*b"sks", b""), (*b"sl ", b"SLV "), (*b"sla", b""),
    (*b"sm ", b"SMO "), (*b"sms", b"SKS "), (*b"sn ", b"SNA0"), (*b"so ", b"SML "), (*b"sq ", b"SQI "), (*b"sr ", b"SRB "),
    (*b"srb", b""), (*b"srs", b"ATH "), (*b"ss ", b"SWZ "), (*b"ssh", b"ARA "), (*b"st ", b"SOT "), (*b"su ", b"SUN "),
    (*b"sv ", b"SVE "), (*b"sw ", b"SWK "), (*b"swv", b"MAW "), (*b"ta ", b"TAM "), (*b"taa", b"ATH "), (*b"tau", b"ATH "),
    (*b"tcb", b"ATH "), (*b"tce", b"ATH "), (*b"te ", b"TEL "), (*b"tfn", b"ATH "), (*b"tg ", b"TAJ "), (*b"tgx", b"ATH "),
    (*b"th ", b"THA "), (*b"tht", b"ATH "), (*b"ti ", b"TGY "), (*b"tk ", b"TKM "), (*b"tl ", b"TGL "), (*b"tmw", b"MLY "),
    (*b"tn ", b"TNA "), (*b"tnf", b"DRI FAR "), (*b"to ", b"TGN "), (*b"tol", b"ATH "), (*b"tr ", b"TRK "), (*b"trk", b""),
    (*b"ts ", b"TSG "), (*b"tt ", b"TAT "), (*b"ttm", b"ATH "), (*b"tuu", b"ATH "), (*b"tw ", b"TWI AKA "), (*b"txc", b"ATH "),
    (*b"ty ", b"THT "), (*b"ug ", b"UYG "), (*b"uk ", b"UKR "), (*b"ur ", b"URD "), (*b"urk", b"MLY "), (*b"uz ", b"UZB "),
    (*b"ve ", b"VEN "), (*b"vi ", b"VIT "), (*b"vkk", b"MLY "), (*b"vkt", b"MLY "), (*b"vo ", b"VOL "), (*b"vsn", b"SAN "),
    (*b"wa ", b"WLN "), (*b"wlk", b"ATH "), (*b"wo ", b"WLF "), (*b"wry", b"MAW "), (*b"wuu", b"ZHS "), (*b"xh ", b"XHS "),
    (*b"xmm", b"MLY CPP "), (*b"xsl", b"SSL SLA "), (*b"xup", b"ATH "), (*b"yak", b""), (*b"yi ", b"JII "), (*b"yo ", b"YBA "),
    (*b"yue", b"ZHH "), (*b"za ", b"ZHA "), (*b"zh ", b"ZHS "), (*b"zlm", b"MLY "), (*b"zmi", b"MLY "), (*b"zsm", b"MLY "),
    (*b"zu ", b"ZUL "),
];

/// 中国語の仲間（文字体系と地域で、札が変わる言語）。小さい順。
#[rustfmt::skip]
const CHINESE: [[u8; 3]; 20] = [
    *b"cdo", *b"cjy", *b"cmn", *b"cnp", *b"cpx", *b"csp", *b"czh", *b"czo", *b"gan", *b"hak", *b"hnm", *b"hsn", *b"luh", *b"lzh", *b"mnp",
    *b"nan", *b"sjc", *b"wuu", *b"yue", *b"zh ",
];

/// 札の部分の頭の 8 文字（小文字。残りは 0）。9 文字からの部分は、どれとも合わない印（全部 `0xff`）にする。
type Part = [u8; 8];

/// ASCII の文字の小文字。
pub(crate) fn lower(b: u8) -> u8 {
    if b.is_ascii_uppercase() { b | 0x20 } else { b }
}

fn part(s: &[u8]) -> Part {
    let mut out = [0u8; 8];
    if s.len() > out.len() {
        return [0xff; 8];
    }
    for (to, b) in out.iter_mut().zip(s) {
        *to = lower(*b);
    }
    out
}

/// 1 度に払って読む札のバイト数。
const TAG_CHUNK: usize = 1 << 12;

/// 言語の札から、書体の札を決める。大文字と小文字、`-` と `_` は区別しない。`x` や `a` のような 1 文字の部分から後ろは見ない。手間は
/// 札の長さに比例する。
pub(crate) fn font_langs(budget: &Budget<'_>, tag: &[u8]) -> Result<LangTags, Error> {
    budget.spend(cost::LANG_TAG)?;
    let mut head = [0u8; 8];
    let mut found = LangParts::default();
    let (mut now, mut len, mut index) = ([0u8; 8], 0usize, 0usize);
    let mut paid = 0usize;
    // 終わりにも区切りがあるとみて、最後の部分も閉じる
    for (i, &b) in tag.iter().chain(core::iter::once(&b'-')).enumerate() {
        if i == paid {
            let n = tag.len().saturating_add(1).saturating_sub(i).min(TAG_CHUNK);
            budget.spend((n as u64).saturating_mul(cost::LANG_BYTE))?;
            paid = paid.saturating_add(n);
        }
        if b != b'-' && b != b'_' {
            match now.get_mut(len) {
                Some(to) => *to = lower(b),
                None => now = [0xff; 8],
            }
            len = len.saturating_add(1);
            continue;
        }
        if index == 0 {
            head = now;
            // `i-navajo` のような古い札は、全体で引く
            if len == 1 {
                return Ok(old_tag(now, tag.get(i.saturating_add(1)..).unwrap_or(&[])));
            }
        } else if len == 1 {
            break;
        } else {
            found.see(now, index);
        }
        (now, len, index) = ([0; 8], 0, index.saturating_add(1));
    }
    Ok(found.answer(head))
}

/// 1 文字の部分で始まる札。`i-` の 2 つだけを知っている（`i-hak` は中国語）。
fn old_tag(head: Part, rest: &[u8]) -> LangTags {
    if head != part(b"i") {
        return LangTags::NONE;
    }
    match part(rest) {
        p if p == part(b"navajo") => LangTags::of(b"NAV ATH "),
        p if p == part(b"lux") => LangTags::of(b"LTZ "),
        p if p == part(b"hak") => LangTags::of(b"ZHS "),
        _ => LangTags::NONE,
    }
}

/// 後ろの部分で見つけたもの。
#[derive(Debug, Clone, Copy, Default)]
struct LangParts {
    // 発音の記号と、古いギリシャ語の書き方
    ipa: bool,
    americanist: bool,
    uralic: bool,
    polytonic: bool,
    // すぐ次の部分の文字体系
    simplified: bool,
    traditional: bool,
    gaelic: bool,
    // 地域（どこにあっても）
    hong_kong: bool,
    macau: bool,
    taiwan: bool,
    moldova: bool,
    thailand: bool,
    // 言語ごとの書き方
    western_armenian: bool,
    provencal: bool,
    bokmal: bool,
    nynorsk: bool,
    /// 広東語（`zh-yue`）
    yue: bool,
    syriac: Option<&'static [u8]>,
}

impl LangParts {
    fn see(&mut self, p: Part, index: usize) {
        let is = |name: &[u8]| p == part(name);
        self.ipa |= is(b"fonipa");
        self.americanist |= is(b"fonnapa");
        self.uralic |= is(b"fonupa");
        self.polytonic |= is(b"polyton");
        if index == 1 {
            self.simplified = is(b"hans");
            self.traditional = is(b"hant");
            self.gaelic = is(b"latg");
            self.bokmal = is(b"bok");
            self.nynorsk = is(b"nyn");
            self.yue = is(b"yue");
        }
        self.hong_kong |= is(b"hk");
        self.macau |= is(b"mo");
        self.taiwan |= is(b"tw");
        self.moldova |= is(b"md");
        self.thailand |= is(b"th");
        self.western_armenian |= is(b"arevmda");
        self.provencal |= is(b"provenc");
        if self.syriac.is_none() {
            self.syriac = match () {
                () if is(b"syre") => Some(b"SYRE"),
                () if is(b"syrj") => Some(b"SYRJ"),
                () if is(b"syrn") => Some(b"SYRN"),
                () => None,
            };
        }
    }

    fn answer(&self, head: Part) -> LangTags {
        // 発音の記号と古いギリシャ語の書き方は、どの言語でも先
        for (yes, tag) in
            [(self.polytonic, b"PGR "), (self.americanist, b"APPH"), (self.ipa, b"IPPH"), (self.uralic, b"UPPH")]
        {
            if yes {
                return LangTags::of(tag);
            }
        }
        let [a, b, c, 0, ..] = head else { return LangTags::NONE };
        let key = [a, b, if c == 0 { b' ' } else { c }];
        if !key.iter().take(if c == 0 { 2 } else { 3 }).all(u8::is_ascii_lowercase) {
            return LangTags::NONE;
        }
        if CHINESE.contains(&key)
            && let Some(tags) = self.chinese(key == *b"yue")
        {
            return LangTags::of(tags);
        }
        let special: Option<&[u8]> = match &key {
            b"ga " if self.gaelic => Some(b"IRT "),
            b"ro " if self.moldova => Some(b"MOL ROM "),
            b"oc " if self.provencal => Some(b"PRO "),
            b"hy " if self.western_armenian => Some(b"HYE "),
            b"mnw" if self.thailand => Some(b"MONT"),
            b"no " if self.nynorsk => Some(b"NYN "),
            b"no " if self.bokmal => Some(b"NOR "),
            b"syr" => self.syriac,
            _ => None,
        };
        if let Some(tags) = special {
            return LangTags::of(tags);
        }
        let at = lower_bound(&LANGS, |r| r.0 < key);
        match LANGS.get(at) {
            Some((k, tags)) if *k == key => LangTags::of(tags),
            _ if c == 0 => LangTags::NONE,
            _ => LangTags::of(&[a, b, c, b' '].map(|b| if b.is_ascii_lowercase() { b & 0xdf } else { b })),
        }
    }

    /// 中国語の札。簡体・繁体の文字体系（すぐ次の部分だけ）が先で、なければ地域。どちらもなければ、頭の言語で決める。
    /// `yue` は頭の言語が広東語か（繁体と書いても香港の札）。
    fn chinese(&self, yue: bool) -> Option<&'static [u8]> {
        match () {
            () if self.simplified => Some(b"ZHS "),
            () if self.hong_kong => Some(b"ZHH "),
            () if self.macau => Some(b"ZHTMZHH "),
            () if self.traditional && yue => Some(b"ZHH "),
            () if self.traditional || self.taiwan => Some(b"ZHT "),
            () if self.yue => Some(b"ZHH "),
            () => None,
        }
    }
}

#[cfg(test)]
mod tests;
