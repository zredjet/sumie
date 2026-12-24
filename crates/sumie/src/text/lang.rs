//! 言語の札（BCP 47。`xml:lang`・`lang` の値）から、書体の札（OpenType の LangSys のタグ）への写し。
//!
//! `locl` のような、言語で変わる feature を選ぶのに使う。書体の代わりを選ぶ言語（`font::spec::cjk_lang`）とは別の写し。
//!
//! - 出どころは OpenType 1.9.1 の仕様の「Language system tags」の頁。いくつかある札を試す順と、長い札の読み方は、`hb-shape` 15.2.0 と
//!   Chrome 159（言語ごとに違う字形を返す書体）で、2 文字と 3 文字の札の全部と、長い札 170 個ほどを照らした
//! - 表に置くのは、2 文字の札の全部と、3 文字の札のうち答えが特別で、手元の書体が持つ札か、右から左かつながる文字で書く言語の札に関わるもの。どの行も、
//!   `hb-shape` の試す順の終わりまで同じ。ほかの 3 文字の札は、大文字にしたものだけを札とみる。だから、表にない 3 文字の札は、Chrome と違うことがある
//!   （779 個。書体がその大文字の札を別の言語に使っているか、Chrome の写す別の札を持つときだけ。手元の書体〔macOS と Office〕の、表と文字の種類ごとの札の
//!   組 108 通りでは、どれも答えが変わらない）

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::sfnt::Tag;
use crate::mem::{Plain, lower_bound};

/// 書体の札を、試す順に。どれも書体になければ（空のときも）、書体の既定の LangSys。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LangTags {
    tags: [Tag; MAX_LANG_TAGS],
    len: u32,
}

impl Plain for LangTags {}

/// 1 つの言語の札の数の上限。
pub(crate) const MAX_LANG_TAGS: usize = 3;

impl LangTags {
    pub(crate) const NONE: LangTags = LangTags { tags: [Tag(*b"dflt"); MAX_LANG_TAGS], len: 0 };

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

    /// 札の数と札（覚えの鍵に使う）。
    pub(crate) fn key(&self) -> [u32; MAX_LANG_TAGS + 1] {
        let [a, b, c] = self.tags.map(|t| u32::from_be_bytes(t.0));
        [self.len, a, b, c]
    }

    pub(crate) fn as_slice(&self) -> &[Tag] {
        usize::try_from(self.len).ok().and_then(|n| self.tags.get(..n)).unwrap_or(&[])
    }
}

/// 頭の言語（小文字。2 文字なら後ろに空白）と、その書体の札（試す順に続けて書く。空は「写らない」）。頭の言語の小さい順。
#[rustfmt::skip]
static LANGS: [([u8; 3], &[u8]); 487] = [
    (*b"aa ", b"AFR "), (*b"aao", b"ARA "), (*b"ab ", b"ABK "), (*b"abh", b"ARA "), (*b"abv", b"ARA "), (*b"acm", b"ARA "),
    (*b"acq", b"ARA "), (*b"acw", b"ARA "), (*b"acx", b"ARA "), (*b"acy", b"ACY ARA "), (*b"adf", b"ARA "), (*b"aeb", b"ARA "),
    (*b"aec", b"ARA "), (*b"af ", b"AFK "), (*b"afb", b"ARA "), (*b"afk", b""), (*b"aht", b"ATH "), (*b"aii", b"SWA SYR "),
    (*b"ajp", b"ARA "), (*b"ajt", b"ARA "), (*b"ak ", b"AKA "), (*b"am ", b"AMH "), (*b"amw", b"SYR "), (*b"an ", b"ARG "),
    (*b"apa", b"ATH "), (*b"apc", b"ARA "), (*b"apd", b"ARA "), (*b"apj", b"ATH "), (*b"apk", b"ATH "), (*b"apl", b"ATH "),
    (*b"apm", b"ATH "), (*b"apw", b"ATH "), (*b"ar ", b"ARA "), (*b"arb", b"ARA "), (*b"arq", b"ARA "), (*b"ars", b"ARA "),
    (*b"ary", b"MOR ARA "), (*b"arz", b"ARA "), (*b"as ", b"ASM "), (*b"auj", b"BBR "), (*b"auz", b"ARA "), (*b"av ", b"AVR "),
    (*b"avl", b"ARA "), (*b"ay ", b"AYM "), (*b"ayh", b"ARA "), (*b"ayl", b"ARA "), (*b"ayn", b"ARA "), (*b"ayp", b"ARA "),
    (*b"az ", b"AZE "), (*b"azb", b"AZB AZE "), (*b"azj", b"AZE "), (*b"ba ", b"BSH "), (*b"bal", b"BLI "), (*b"bbr", b""),
    (*b"bbz", b"ARA "), (*b"bcc", b"BLI "), (*b"bcr", b"ATH "), (*b"be ", b"BEL "), (*b"bea", b"ATH "), (*b"ber", b"BBR "),
    (*b"bft", b"BLT "), (*b"bfu", b"LAH "), (*b"bg ", b"BGR "), (*b"bgn", b"BLI "), (*b"bgp", b"BLI "), (*b"bgr", b"QIN "),
    (*b"bi ", b"BIS CPP "), (*b"bjn", b"MLY "), (*b"blg", b"IBA "), (*b"bli", b""), (*b"blk", b"BLK KRN "), (*b"blt", b""),
    (*b"bm ", b"BMB "), (*b"bn ", b"BEN "), (*b"bo ", b"TIB "), (*b"bqi", b"LRC "), (*b"br ", b"BRE "), (*b"bs ", b"BOS "),
    (*b"bsh", b""), (*b"btj", b"MLY "), (*b"btm", b"BTM BTK "), (*b"btx", b"BTX BTK "), (*b"bve", b"MLY "), (*b"bvu", b"MLY "),
    (*b"bwe", b"KRN "), (*b"ca ", b"CAT "), (*b"caf", b"CRR ATH "), (*b"cdo", b"ZHS "), (*b"ce ", b"CHE "), (*b"ch ", b"CHA "),
    (*b"chn", b"CPP "), (*b"chp", b"CHP SAY ATH "), (*b"cjy", b"ZHS "), (*b"ckb", b"KUR "), (*b"clc", b"ATH "), (*b"cld", b"SYR "),
    (*b"cls", b"SAN "), (*b"cmn", b"ZHS "), (*b"cnp", b"ZHS "), (*b"cnr", b"SRB "), (*b"cnu", b"BBR "), (*b"co ", b"COS "),
    (*b"coa", b"MLY "), (*b"coq", b"ATH "), (*b"cpx", b"ZHS "), (*b"cr ", b"CRE "), (*b"crh", b"CRT "), (*b"crr", b""),
    (*b"crt", b""), (*b"crx", b"CRR ATH "), (*b"cs ", b"CSY "), (*b"csp", b"ZHS "), (*b"ctc", b"ATH "), (*b"cu ", b"CSL "),
    (*b"cv ", b"CHU "), (*b"cy ", b"WEL "), (*b"czh", b"ZHS "), (*b"czo", b"ZHS "), (*b"da ", b"DAN "), (*b"de ", b"DEU "),
    (*b"den", b"SLA ATH "), (*b"dgr", b"ATH "), (*b"dhd", b"MAW "), (*b"dhv", b""), (*b"drh", b"MNG "), (*b"dri", b""),
    (*b"drw", b"DRI FAR "), (*b"dty", b"NEP "), (*b"dup", b"MLY "), (*b"dv ", b"DIV DHV "), (*b"dz ", b"DZN "), (*b"ee ", b"EWE "),
    (*b"eky", b"KRN "), (*b"el ", b"ELL "), (*b"emk", b"EMK MNK "), (*b"en ", b"ENG "), (*b"eo ", b"NTO "), (*b"es ", b"ESP "),
    (*b"et ", b"ETI "), (*b"eu ", b"EUQ "), (*b"fa ", b"FAR "), (*b"far", b""), (*b"ff ", b"FUL "), (*b"ffm", b"FUL "),
    (*b"fi ", b"FIN "), (*b"fj ", b"FJI "), (*b"fo ", b"FOS "), (*b"fr ", b"FRA "), (*b"fub", b"FUL "), (*b"fuc", b"FUL "),
    (*b"fue", b"FUL "), (*b"fuf", b"FTA FUL "), (*b"fuh", b"FUL "), (*b"fui", b"FUL "), (*b"fuq", b"FUL "), (*b"fuv", b"FUV FUL "),
    (*b"fy ", b"FRI "), (*b"ga ", b"IRI IRT "), (*b"gan", b"ZHS "), (*b"gce", b"ATH "), (*b"gd ", b"GAE "), (*b"gha", b"BBR "),
    (*b"ghk", b"KRN "), (*b"gho", b"BBR "), (*b"gl ", b"GAL "), (*b"gn ", b"GUA "), (*b"grr", b"BBR "), (*b"gu ", b"GUJ "),
    (*b"gv ", b"MNX "), (*b"gwi", b"ATH "), (*b"ha ", b"HAU "), (*b"haa", b"ATH "), (*b"hak", b"ZHS "), (*b"he ", b"IWR "),
    (*b"hi ", b"HIN "), (*b"hji", b"MLY "), (*b"hnm", b"ZHS "), (*b"hno", b"HND "), (*b"ho ", b"HMO CPP "), (*b"hoi", b"ATH "),
    (*b"hr ", b"HRV "), (*b"hsn", b"ZHS "), (*b"ht ", b"HAI CPP "), (*b"hu ", b"HUN "), (*b"hup", b"ATH "), (*b"hy ", b"HYE0HYE "),
    (*b"hyw", b"HYE "), (*b"hz ", b"HER "), (*b"ia ", b"INA "), (*b"id ", b"IND MLY "), (*b"ie ", b"ILE "), (*b"ig ", b"IBO "),
    (*b"ii ", b"YIM "), (*b"ik ", b"IPK "), (*b"ike", b"INU INUK"), (*b"in ", b"IND MLY "), (*b"ing", b"ATH "), (*b"io ", b"IDO "),
    (*b"is ", b"ISL "), (*b"it ", b"ITA "), (*b"iu ", b"INU INUK"), (*b"iw ", b"IWR "), (*b"ja ", b"JAN "), (*b"jak", b"MLY "),
    (*b"jan", b""), (*b"jax", b"MLY "), (*b"jbe", b"BBR "), (*b"jbn", b"BBR "), (*b"ji ", b"JII "), (*b"jii", b""),
    (*b"jkm", b"KRN "), (*b"jkp", b"KRN "), (*b"jud", b""), (*b"jv ", b"JAV "), (*b"jw ", b"JAV "), (*b"ka ", b"KAT "),
    (*b"kab", b"BBR "), (*b"kar", b"KRN "), (*b"kbd", b"KAB "), (*b"kg ", b"KON0"), (*b"khk", b"MNG "), (*b"khn", b""),
    (*b"kht", b"KHT KHN "), (*b"ki ", b"KIK "), (*b"kj ", b"KUA "), (*b"kjp", b"KJP KRN "), (*b"kjt", b"KRN "), (*b"kk ", b"KAZ "),
    (*b"kkz", b"ATH "), (*b"kl ", b"GRN "), (*b"km ", b"KHM "), (*b"kmr", b"KUR "), (*b"kn ", b"KAN "), (*b"ko ", b"KOR KOH "),
    (*b"koy", b"ATH "), (*b"kpp", b"KRN "), (*b"kr ", b"KNR "), (*b"krc", b"KAR BAL "), (*b"krn", b""), (*b"ks ", b"KSH "),
    (*b"ksh", b"KSH0"), (*b"ksw", b"KSW KRN "), (*b"ktw", b"ATH "), (*b"ku ", b"KUR "), (*b"kuu", b"ATH "), (*b"kv ", b"KOM "),
    (*b"kvb", b"MLY "), (*b"kvl", b"KRN "), (*b"kvq", b"KVQ KRN "), (*b"kvr", b"MLY "), (*b"kvt", b"KRN "), (*b"kvu", b"KRN "),
    (*b"kvy", b"KRN "), (*b"kw ", b"COR "), (*b"kxd", b"MLY "), (*b"kxf", b"KRN "), (*b"kxk", b"KRN "), (*b"ky ", b"KIR "),
    (*b"kyu", b"KYU KRN "), (*b"la ", b"LAT "), (*b"lad", b"JUD "), (*b"lah", b""), (*b"lb ", b"LTZ "), (*b"lce", b"MLY "),
    (*b"lcf", b"MLY "), (*b"lg ", b"LUG "), (*b"li ", b"LIM "), (*b"liw", b"MLY "), (*b"lld", b"LAD "), (*b"ln ", b"LIN "),
    (*b"lo ", b"LAO "), (*b"lt ", b"LTH "), (*b"lth", b""), (*b"lu ", b"LUB "), (*b"luh", b"ZHS "), (*b"luz", b"LRC "),
    (*b"lv ", b"LVI "), (*b"lzh", b"ZHT "), (*b"maw", b""), (*b"max", b"MLY CPP "), (*b"mch", b""), (*b"meo", b"MLY "),
    (*b"mfa", b"MFA MLY "), (*b"mfb", b"MLY "), (*b"mg ", b"MLG "), (*b"mh ", b"MAH "), (*b"mi ", b"MRI "), (*b"min", b"MIN MLY "),
    (*b"mk ", b"MKD "), (*b"ml ", b"MAL MLR "), (*b"mn ", b"MNG "), (*b"mnc", b"MCH "), (*b"mng", b""), (*b"mnp", b"ZHS "),
    (*b"mnw", b"MON MONT"), (*b"mo ", b"MOL ROM "), (*b"mor", b""), (*b"mqg", b"MLY "), (*b"mr ", b"MAR "), (*b"ms ", b"MLY "),
    (*b"msi", b"MLY CPP "), (*b"mt ", b"MTS "), (*b"mtr", b"MAW "), (*b"mui", b"MLY "), (*b"mvb", b"ATH "), (*b"mve", b"MAW "),
    (*b"mvf", b"MNG "), (*b"mwr", b"MAW "), (*b"my ", b"BRM "), (*b"mzb", b"BBR "), (*b"na ", b"NAU "), (*b"nan", b"ZHS "),
    (*b"nb ", b"NOR "), (*b"nd ", b"NDB "), (*b"ne ", b"NEP "), (*b"ng ", b"NDG "), (*b"nko", b""), (*b"nl ", b"NLD "),
    (*b"nn ", b"NYN "), (*b"no ", b"NOR "), (*b"npi", b"NEP "), (*b"nqo", b"NKO "), (*b"nr ", b"NDB "), (*b"nsm", b""),
    (*b"nv ", b"NAV ATH "), (*b"ny ", b"CHI "), (*b"oc ", b"OCI "), (*b"oj ", b"OJB "), (*b"om ", b"ORO "), (*b"or ", b"ORI "),
    (*b"orn", b"MLY "), (*b"ors", b"MLY "), (*b"os ", b"OSS "), (*b"oua", b"BBR "), (*b"pa ", b"PAN "), (*b"pal", b""),
    (*b"pas", b""), (*b"pbt", b"PAS "), (*b"pbu", b"PAS "), (*b"pdu", b"KRN "), (*b"pel", b"MLY "), (*b"pes", b"FAR "),
    (*b"pga", b"ARA CPP "), (*b"pi ", b"PAL "), (*b"pl ", b"PLK "), (*b"prp", b"GUJ "), (*b"prs", b"DRI FAR "), (*b"ps ", b"PAS "),
    (*b"pse", b"MLY "), (*b"pst", b"PAS "), (*b"pt ", b"PTG "), (*b"pwo", b"PWO KRN "), (*b"pww", b"KRN "), (*b"qu ", b"QUZ "),
    (*b"qwt", b"ATH "), (*b"rif", b"RIF BBR "), (*b"rm ", b"RMS "), (*b"rn ", b"RUN "), (*b"ro ", b"ROM "), (*b"rom", b"ROY "),
    (*b"ru ", b"RUS "), (*b"rw ", b"RUA "), (*b"rwr", b"MAW "), (*b"sa ", b"SAN "), (*b"sah", b"YAK "), (*b"sam", b"PAA "),
    (*b"sc ", b"SRD "), (*b"scs", b"SCS SLA ATH "), (*b"sd ", b"SND "), (*b"sdh", b"KUR "), (*b"sds", b"BBR "), (*b"se ", b"NSM "),
    (*b"sek", b"ATH "), (*b"sg ", b"SGO "), (*b"sh ", b"BOS HRV SRB "), (*b"shi", b"SHI BBR "), (*b"shu", b"ARA "),
    (*b"shy", b"BBR "), (*b"si ", b"SNH "), (*b"sib", b""), (*b"siz", b"BBR "), (*b"sjc", b"ZHS "), (*b"sjo", b"SIB "),
    (*b"sjs", b"BBR "), (*b"sk ", b"SKY "), (*b"skr", b"SRK "), (*b"sks", b""), (*b"sl ", b"SLV "), (*b"sla", b""),
    (*b"sm ", b"SMO "), (*b"sms", b"SKS "), (*b"sn ", b"SNA0"), (*b"so ", b"SML "), (*b"sq ", b"SQI "), (*b"sr ", b"SRB "),
    (*b"srb", b""), (*b"srk", b""), (*b"srs", b"ATH "), (*b"ss ", b"SWZ "), (*b"ssh", b"ARA "), (*b"st ", b"SOT "),
    (*b"su ", b"SUN "), (*b"sv ", b"SVE "), (*b"sw ", b"SWK "), (*b"swn", b"BBR "), (*b"swv", b"MAW "), (*b"syc", b"SYR "),
    (*b"ta ", b"TAM "), (*b"taa", b"ATH "), (*b"taq", b"TAQ TMH BBR "), (*b"tau", b"ATH "), (*b"tcb", b"ATH "), (*b"tce", b"ATH "),
    (*b"te ", b"TEL "), (*b"tez", b"BBR "), (*b"tfn", b"ATH "), (*b"tg ", b"TAJ "), (*b"tgx", b"ATH "), (*b"th ", b"THA "),
    (*b"tht", b"ATH "), (*b"thv", b"THV TMH BBR "), (*b"thz", b"THZ TMH BBR "), (*b"ti ", b"TGY "), (*b"tia", b"BBR "),
    (*b"tjo", b"BBR "), (*b"tk ", b"TKM "), (*b"tl ", b"TGL "), (*b"tmh", b"TMH BBR "), (*b"tmw", b"MLY "), (*b"tn ", b"TNA "),
    (*b"tnf", b"DRI FAR "), (*b"to ", b"TGN "), (*b"tod", b""), (*b"tol", b"ATH "), (*b"tr ", b"TRK "), (*b"trk", b""),
    (*b"tru", b"TUA SYR "), (*b"ts ", b"TSG "), (*b"tt ", b"TAT "), (*b"ttm", b"ATH "), (*b"ttq", b"TTQ TMH BBR "), (*b"tua", b""),
    (*b"tuu", b"ATH "), (*b"tw ", b"TWI AKA "), (*b"txc", b"ATH "), (*b"ty ", b"THT "), (*b"tzm", b"TZM BBR "), (*b"ug ", b"UYG "),
    (*b"uk ", b"UKR "), (*b"ur ", b"URD "), (*b"urk", b"MLY "), (*b"uz ", b"UZB "), (*b"uzn", b"UZB "), (*b"uzs", b"UZB "),
    (*b"ve ", b"VEN "), (*b"vi ", b"VIT "), (*b"vkk", b"MLY "), (*b"vkt", b"MLY "), (*b"vo ", b"VOL "), (*b"vsn", b"SAN "),
    (*b"wa ", b"WLN "), (*b"wea", b"KRN "), (*b"wlk", b"ATH "), (*b"wo ", b"WLF "), (*b"wry", b"MAW "), (*b"wuu", b"ZHS "),
    (*b"xal", b"KLM TOD "), (*b"xh ", b"XHS "), (*b"xmm", b"MLY CPP "), (*b"xsl", b"SSL SLA ATH "), (*b"xup", b"ATH "),
    (*b"xwo", b"TOD "), (*b"yak", b""), (*b"ydd", b"JII "), (*b"yi ", b"JII "), (*b"yih", b"JII "), (*b"yo ", b"YBA "),
    (*b"yue", b"ZHH "), (*b"za ", b"ZHA "), (*b"zen", b"BBR "), (*b"zgh", b"ZGH BBR "), (*b"zh ", b"ZHS "), (*b"zlm", b"MLY "),
    (*b"zmi", b"MLY "), (*b"zsm", b"MLY "), (*b"zu ", b"ZUL "), (*b"zum", b"LRC "),
];

/// 中国語の仲間（文字体系と地域で、札が変わる言語）。小さい順。
#[rustfmt::skip]
const CHINESE: [[u8; 3]; 18] = [
    *b"cdo", *b"cjy", *b"cmn", *b"cnp", *b"cpx", *b"csp", *b"czh", *b"czo", *b"gan", *b"hak", *b"hnm", *b"hsn", *b"luh", *b"mnp",
    *b"nan", *b"sjc", *b"wuu", *b"zh ",
];

/// どの言語でも、どこにあっても効く部分と、その札。先の行が勝つ。
#[rustfmt::skip]
const ANYWHERE: [(&[u8], &[u8; 4]); 10] = [
    // 発音の記号と、言語ごとの書き方
    (b"fonnapa", b"APPH"), (b"polyton", b"PGR "), (b"arevmda", b"HYE "), (b"provenc", b"PRO "), (b"fonipa", b"IPPH"), (b"fonupa", b"UPPH"),
    // 文字体系
    (b"geok", b"KGE "), (b"syre", b"SYRE"), (b"syrj", b"SYRJ"), (b"syrn", b"SYRN"),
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

/// 言語の札から、書体の札を決める。英数字・`-`・`_` でない字から後ろは読まない（`ja.UTF-8` や `en,ja` は、`ja`・`en`。Chrome 159。
/// 書体の代わりを選ぶ `cjk_lang` は切らない）。大文字と小文字、`-` と `_` は区別しない。`x` や `a` のような 1 文字の部分から後ろは見ない。手間は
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
        let ends = !b.is_ascii_alphanumeric() && b != b'-' && b != b'_';
        if !ends && b != b'-' && b != b'_' {
            match now.get_mut(len) {
                Some(to) => *to = lower(b),
                None => now = [0xff; 8],
            }
            len = len.saturating_add(1);
            continue;
        }
        budget.spend(cost::LANG_PART)?;
        if index == 0 {
            head = now;
            // `i-navajo` のような古い札は、全体で引く
            if len == 1 && !ends {
                return Ok(old_tag(now, tag.get(i.saturating_add(1)..).unwrap_or(&[])));
            }
        } else if len == 1 {
            break;
        } else {
            found.see(now, index);
        }
        if ends {
            break;
        }
        (now, len, index) = ([0; 8], 0, index.saturating_add(1));
    }
    Ok(found.answer(head))
}

/// 1 文字の部分で始まる札。`i-` の 2 つだけを知っている（`i-hak` は中国語）。
fn old_tag(head: Part, rest: &[u8]) -> LangTags {
    // 知っている札より長い分は見ない
    let rest = rest.get(..rest.len().min(9)).unwrap_or(rest);
    let end = rest.iter().position(|b| !b.is_ascii_alphanumeric() && *b != b'-' && *b != b'_');
    let rest = end.and_then(|n| rest.get(..n)).unwrap_or(rest);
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
    /// [`ANYWHERE`] の部分（行ごとのビット）
    anywhere: u32,
    /// すぐ次の部分と、その次の部分、部分の数（頭は数えない）
    second: Part,
    third: Part,
    count: usize,
    // 地域（どこにあっても）
    hong_kong: bool,
    macau: bool,
    taiwan: bool,
    moldova: bool,
    thailand: bool,
}

impl LangParts {
    fn see(&mut self, p: Part, index: usize) {
        for (k, (name, _)) in (0u32..).zip(ANYWHERE) {
            if p == part(name) {
                self.anywhere |= 1u32.checked_shl(k).unwrap_or(0);
            }
        }
        match index {
            1 => self.second = p,
            2 => self.third = p,
            _ => {}
        }
        self.count = index;
        let is = |name: &[u8]| p == part(name);
        self.hong_kong |= is(b"hk");
        self.macau |= is(b"mo");
        self.taiwan |= is(b"tw");
        self.moldova |= is(b"md");
        self.thailand |= is(b"th");
    }

    fn answer(&self, head: Part) -> LangTags {
        for (k, (_, tag)) in (0u32..).zip(ANYWHERE) {
            if self.anywhere.checked_shr(k).unwrap_or(0) & 1 != 0 {
                return LangTags::of(tag);
            }
        }
        let Some(key) = language(head) else { return LangTags::NONE };
        let next = |name: &[u8]| self.second == part(name);
        let chinese = CHINESE.contains(&key);
        let own = chinese || matches!(&key, b"lzh" | b"yue");
        let special: Option<&[u8]> = match &key {
            // 簡体・繁体の文字体系（すぐ次の部分だけ）が先で、なければ地域。どちらもなければ、頭の言語で決める
            _ if own && next(b"hans") => Some(b"ZHS "),
            _ if chinese && self.hong_kong => Some(b"ZHH "),
            _ if chinese && self.macau => Some(b"ZHTMZHH "),
            _ if chinese && (next(b"hant") || self.taiwan) => Some(b"ZHT "),
            b"ga " if next(b"latg") => Some(b"IRT "),
            b"ro " if self.moldova => Some(b"MOL ROM "),
            b"mnw" if self.thailand => Some(b"MONT"),
            // 全体が決まった古い札
            b"no " if self.count == 1 && next(b"bok") => Some(b"NOR "),
            b"no " if self.count == 1 && next(b"nyn") => Some(b"NYN "),
            b"zh " if self.count == 1 && next(b"min") => Some(b"ZHS "),
            b"zh " if self.count == 2 && next(b"min") && self.third == part(b"nan") => Some(b"ZHS "),
            _ => None,
        };
        if let Some(tags) = special {
            return LangTags::of(tags);
        }
        // すぐ次の部分が 3 文字なら、言語はそちら（`zh-yue`・`ar-ary`）
        let key = language(self.second).filter(|k| !k.ends_with(b" ")).unwrap_or(key);
        let at = lower_bound(&LANGS, |r| r.0 < key);
        match (LANGS.get(at), key) {
            (Some((k, tags)), _) if *k == key => LangTags::of(tags),
            (_, [_, _, b' ']) => LangTags::NONE,
            (_, [a, b, c]) => LangTags::of(&[a & 0xdf, b & 0xdf, c & 0xdf, b' ']),
        }
    }
}

/// 2 文字か 3 文字の、英字の部分（2 文字なら後ろに空白）。
fn language(p: Part) -> Option<[u8; 3]> {
    let [a, b, c, 0, ..] = p else { return None };
    let letters = [a, b, if c == 0 { b'z' } else { c }].iter().all(u8::is_ascii_lowercase);
    letters.then_some([a, b, if c == 0 { b' ' } else { c }])
}

#[cfg(test)]
mod tests;
