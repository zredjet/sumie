//! 書体の指定（文字の 1 区切りの、書体の選び方に効く計算した値）。S の計算した値（層 2）を T が写して作り、F が書体を選ぶのに、
//! V が可変の座標を作るのに、H が区切りを分けるのに使う。

use super::name::lower;
use super::sfnt::Tag;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::mem::{Plain, lower_bound};

/// 書体の名前の並び（`font-family`。前ほど先）。総称は、T が呼び手の割り当て（`GenericFamilies`）の名前に置き換えてから入れる。
/// 名前は 1 本のバイト列（UTF-8）に続けて置き、終わりの位置だけを並べる（借りた文字列の並びは `mem` の入れ物に入らない）。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "T が作り、F が名前を照らす")]
pub(crate) struct Families<'a> {
    pub(crate) names: &'a [u8],
    pub(crate) ends: &'a [u32],
}

#[allow(dead_code, reason = "T が作り、F が名前を照らす")]
impl<'a> Families<'a> {
    /// `i` 番目の名前。
    pub(crate) fn get(&self, i: usize) -> Option<&'a [u8]> {
        let end = *self.ends.get(i)?;
        let start = match i.checked_sub(1) {
            None => 0,
            Some(p) => *self.ends.get(p)?,
        };
        self.names.get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)
    }
}

/// `font-style`。
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "S の値を T が写し、F が照らし、V が軸に写す")]
pub(crate) enum Slope {
    Normal,
    Italic,
    /// 角度（度。時計回りに正）
    Oblique(f64),
}

/// `font-variation-settings` の 1 組。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "S の値を T が写し、V が軸に写す")]
pub(crate) struct AxisValue {
    pub(crate) axis: Tag,
    pub(crate) pad: [u8; 4],
    pub(crate) value: f64,
}

impl Plain for AxisValue {}

/// 代わりの書体の並びを替える言語（`StyleDefaults` の言語ごとの 4 本のどれを、いつもの並びより先に探すか）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(dead_code, reason = "S が字の言語から決め、F が並びを選ぶ")]
pub(crate) enum CjkLang {
    Japanese,
    /// 中国語の簡体
    Simplified,
    /// 中国語の繁体（香港・マカオ・広東語なども）
    Traditional,
    Korean,
}

/// 書体の指定。数はすべて有限（S が確かめる）。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "T が作り、F・V・H が使う")]
pub(crate) struct FontSpec<'a> {
    pub(crate) families: Families<'a>,
    /// 太さ（1〜1000）
    pub(crate) weight: f64,
    /// 幅（%。100 がふつう）
    pub(crate) stretch: f64,
    pub(crate) slope: Slope,
    /// 文字の大きさ（ユーザー単位。`opsz` と `trak` に効く）
    pub(crate) size: f64,
    /// `font-optical-sizing: auto` か
    pub(crate) optical: bool,
    pub(crate) variations: &'a [AxisValue],
    /// 字の言語が当たる、代わりの並び（[`cjk_lang`]。`None` は当てない）
    pub(crate) language: Option<CjkLang>,
}

/// 4 本のどれにも当てない文字体系の札（版に入る定数。determinism.md §8.1）。小文字で、小さい順。Chrome 159 で `zh-` ＋ 4 文字の
/// 全部を測った答えで、文字体系の札でもここにないもの（`Hanb`・`Zinh`・`Hatr` など）は、文字体系とみずに読み飛ばす。
#[rustfmt::skip]
const OTHER_SCRIPTS: [[u8; 4]; 98] = [
    *b"arab", *b"aran", *b"armn", *b"bali", *b"batk", *b"beng", *b"blis", *b"bopo", *b"brah", *b"brai", *b"bugi", *b"buhd", *b"cans", *b"cham",
    *b"cher", *b"cirt", *b"copt", *b"cprt", *b"cyrl", *b"cyrs", *b"deva", *b"dsrt", *b"egyd", *b"egyh", *b"egyp", *b"ethi", *b"geok", *b"geor",
    *b"glag", *b"goth", *b"grek", *b"gujr", *b"guru", *b"hani", *b"hano", *b"hebr", *b"hmng", *b"hung", *b"inds", *b"ital", *b"java", *b"kali",
    *b"khar", *b"khmr", *b"knda", *b"laoo", *b"latf", *b"latg", *b"latn", *b"lepc", *b"limb", *b"lina", *b"linb", *b"mand", *b"maya", *b"mero",
    *b"mlym", *b"mong", *b"mymr", *b"nkoo", *b"ogam", *b"orkh", *b"orya", *b"osma", *b"perm", *b"phag", *b"phnx", *b"plrd", *b"qaai", *b"roro",
    *b"runr", *b"sara", *b"shaw", *b"sinh", *b"sylo", *b"syrc", *b"syre", *b"syrj", *b"syrn", *b"tagb", *b"tale", *b"talu", *b"taml", *b"telu",
    *b"teng", *b"tfng", *b"tglg", *b"thaa", *b"thai", *b"tibt", *b"ugar", *b"vaii", *b"visp", *b"xpeo", *b"xsux", *b"yiii", *b"zxxx", *b"zyyy",
];

/// 1 度に払って読む札のバイト数。
const TAG_CHUNK: usize = 1 << 12;

/// 言語の札（`xml:lang`・`lang` の値。なければ空）から、代わりの並びを決める。
///
/// - 札を `-` と `_` で分ける（空の部分も 1 つに数える）。ASCII の大文字と小文字は区別しない。空白は取らない
/// - 2 つ目からの部分に文字体系の札があれば、最後のものだけで決める（`x-`・`u-` の後ろも見る）
/// - なければ、頭の言語で決める。`zh` は、すぐ次の部分が台湾・香港・マカオか、繁体で書く中国語の札なら繁体、ほかは簡体
///
/// 手間は札の長さに比例する。
#[allow(dead_code, reason = "S が字の言語から決める")]
pub(crate) fn cjk_lang(budget: &Budget<'_>, tag: &[u8]) -> Result<Option<CjkLang>, Error> {
    let mut read = TagReader { head: Head::Other(None), script: None, at: 0 };
    // 今の部分の頭の 4 文字（小文字）と長さ
    let (mut part, mut len) = ([0u8; 4], 0usize);
    let mut paid = 0usize;
    for (i, &b) in tag.iter().enumerate() {
        if i == paid {
            let n = tag.len().saturating_sub(i).min(TAG_CHUNK);
            budget.spend((n as u64).saturating_mul(cost::LANG_BYTE))?;
            paid = paid.saturating_add(n);
        }
        if b == b'-' || b == b'_' {
            read.part(part, len);
            (part, len) = ([0; 4], 0);
            continue;
        }
        if let Some(slot) = part.get_mut(len) {
            *slot = lower(b);
        }
        len = len.saturating_add(1);
    }
    budget.spend(cost::LANG_TAG)?;
    read.part(part, len);
    Ok(read.script.unwrap_or(match read.head {
        Head::Chinese => Some(CjkLang::Simplified),
        Head::Other(lang) => lang,
    }))
}

/// 札の頭の言語。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Head {
    /// `zh`（次の部分を見るまでは簡体）
    Chinese,
    Other(Option<CjkLang>),
}

/// 札の部分を前から読むもの。
struct TagReader {
    head: Head,
    /// 最後の文字体系の札の答え（当てない札なら `Some(None)`）
    script: Option<Option<CjkLang>>,
    /// 読んだ部分の数
    at: usize,
}

impl TagReader {
    /// 部分 1 つ（小文字の頭の 4 文字と、長さ）。
    fn part(&mut self, part: [u8; 4], len: usize) {
        let text = part.get(..len);
        match self.at {
            0 => self.head = text.map_or(Head::Other(None), Head::of),
            1 if self.head == Head::Chinese && text.is_some_and(is_traditional) => {
                self.head = Head::Other(Some(CjkLang::Traditional));
            }
            _ => {}
        }
        if self.at > 0
            && len == 4
            && let Some(answer) = script(part)
        {
            self.script = Some(answer);
        }
        self.at = self.at.saturating_add(1);
    }
}

impl Head {
    fn of(tag: &[u8]) -> Head {
        Head::Other(Some(match tag {
            b"zh" => return Head::Chinese,
            b"ja" => CjkLang::Japanese,
            b"ko" => CjkLang::Korean,
            b"yue" | b"nan" | b"hak" | b"lzh" => CjkLang::Traditional,
            b"cmn" | b"wuu" | b"gan" | b"hsn" | b"cdo" | b"cjy" | b"mnp" | b"czh" | b"cpx" | b"czo" => {
                CjkLang::Simplified
            }
            _ => return Head::Other(None),
        }))
    }
}

/// `zh` のすぐ次にあれば繁体とみる部分（台湾・香港・マカオと、繁体で書く中国語）。
fn is_traditional(part: &[u8]) -> bool {
    matches!(part, b"tw" | b"hk" | b"mo" | b"yue" | b"nan" | b"hak" | b"lzh")
}

/// 文字体系の札の答え（`Some(None)` は当てない。文字体系とみない 4 文字は `None`）。
fn script(tag: [u8; 4]) -> Option<Option<CjkLang>> {
    match &tag {
        b"hans" => Some(Some(CjkLang::Simplified)),
        b"hant" => Some(Some(CjkLang::Traditional)),
        b"jpan" | b"hira" | b"kana" | b"hrkt" => Some(Some(CjkLang::Japanese)),
        b"kore" | b"hang" => Some(Some(CjkLang::Korean)),
        _ => {
            let k = lower_bound(&OTHER_SCRIPTS, |s| *s < tag);
            (OTHER_SCRIPTS.get(k) == Some(&tag)).then_some(None)
        }
    }
}

#[cfg(test)]
mod tests;
