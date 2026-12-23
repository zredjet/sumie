//! feature の求め方：OpenType の名前（CSS の `font-feature-settings` など）を Apple の（種類, 設定）に写し、`morx` の鎖ごとの旗に
//! 直す。写しは Apple の Font Feature Registry の意味から作り、HarfBuzz の出力と照らした。

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::bytes::{Records, cut, u16_at, u32_at};
use crate::mem::{MVec, Plain, lower_bound, stable_sort};
use crate::text::steps::Steps;

use super::lookup::{first_hit, search_steps};

/// OpenType の名前から（種類, 効かせる設定, 切る設定）。名前の順。効かせる設定が、値そのものになるのは `aalt` だけ。
#[rustfmt::skip]
const NAMES: [(&[u8; 4], u16, u16, u16); 79] = [
    (b"aalt", 17, 0, 0),
    (b"afrc", 11, 1, 0),
    (b"c2pc", 38, 2, 0),
    (b"c2sc", 38, 1, 0),
    (b"calt", 36, 0, 1),
    (b"case", 33, 0, 1),
    (b"clig", 1, 18, 19),
    (b"cpsp", 33, 2, 3),
    (b"cswh", 36, 4, 5),
    (b"dlig", 1, 4, 5),
    (b"expt", 20, 10, 16),
    (b"frac", 11, 2, 0),
    (b"fwid", 22, 1, 7),
    (b"halt", 22, 6, 7),
    (b"hist", 40, 0, 1),
    (b"hkna", 34, 0, 1),
    (b"hlig", 1, 20, 21),
    (b"hngl", 23, 1, 0),
    (b"hojo", 20, 12, 16),
    (b"hwid", 22, 2, 7),
    (b"ital", 32, 2, 3),
    (b"jp04", 20, 11, 16),
    (b"jp78", 20, 2, 16),
    (b"jp83", 20, 3, 16),
    (b"jp90", 20, 4, 16),
    (b"liga", 1, 2, 3),
    (b"lnum", 21, 1, 2),
    (b"mgrk", 15, 10, 11),
    (b"nlck", 20, 13, 16),
    (b"onum", 21, 0, 2),
    (b"ordn", 10, 3, 0),
    (b"palt", 22, 5, 7),
    (b"pcap", 37, 2, 0),
    (b"pkna", 22, 0, 7),
    (b"pnum", 6, 1, 4),
    (b"pwid", 22, 0, 7),
    (b"qwid", 22, 4, 7),
    (b"rlig", 1, 0, 1),
    (b"ruby", 28, 2, 3),
    (b"sinf", 10, 4, 0),
    (b"smcp", 37, 1, 0),
    (b"smpl", 20, 1, 16),
    (b"ss01", 35, 2, 3),
    (b"ss02", 35, 4, 5),
    (b"ss03", 35, 6, 7),
    (b"ss04", 35, 8, 9),
    (b"ss05", 35, 10, 11),
    (b"ss06", 35, 12, 13),
    (b"ss07", 35, 14, 15),
    (b"ss08", 35, 16, 17),
    (b"ss09", 35, 18, 19),
    (b"ss10", 35, 20, 21),
    (b"ss11", 35, 22, 23),
    (b"ss12", 35, 24, 25),
    (b"ss13", 35, 26, 27),
    (b"ss14", 35, 28, 29),
    (b"ss15", 35, 30, 31),
    (b"ss16", 35, 32, 33),
    (b"ss17", 35, 34, 35),
    (b"ss18", 35, 36, 37),
    (b"ss19", 35, 38, 39),
    (b"ss20", 35, 40, 41),
    (b"subs", 10, 2, 0),
    (b"sups", 10, 1, 0),
    (b"swsh", 36, 2, 3),
    (b"titl", 19, 4, 0),
    (b"tnam", 20, 14, 16),
    (b"tnum", 6, 0, 4),
    (b"trad", 20, 0, 16),
    (b"twid", 22, 3, 7),
    (b"unic", 3, 14, 15),
    (b"valt", 22, 5, 7),
    (b"vert", 4, 0, 1),
    (b"vhal", 22, 6, 7),
    (b"vkna", 34, 2, 3),
    (b"vpal", 22, 5, 7),
    (b"vrt2", 4, 0, 1),
    (b"vrtr", 4, 2, 3),
    (b"zero", 14, 4, 5),
];

/// 小型の大文字の新しい書き方（種類 37）と、古い書き方（種類 3）。古い書き方だけの書体でも `smcp` が効くようにする。
const LOWER_CASE: u16 = 37;
const SMALL_CAPS: u16 = 1;
const LETTER_CASE: u16 = 3;
const OLD_SMALL_CAPS: u16 = 3;

/// `feat` の旗：この種類の設定は 1 つしか選べない。
const EXCLUSIVE: u16 = 0x8000;

/// 求める設定 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wanted {
    kind: u16,
    setting: u16,
    /// 同じ種類の中で、1 つしか選べない組（選べない種類なら 0、選べる種類なら、効かせる設定と切る設定の組の番号）
    group: u16,
    /// 0 でなければ、どの設定にも当たらない（65,535 を超える `aalt`。同じ組の前の求めは、これでも消える）
    never: u16,
}

impl Plain for Wanted {}

fn key(w: &Wanted) -> (u16, u16) {
    (w.kind, w.group)
}

/// 読む `feat` の行の数の上限（システムの書体では 11 行まで。種類は 40 ほどしかない）。もっと多ければ、`feat` がないものとみなす。
pub(super) const FEAT_ROWS: u16 = 1024;

/// 書体の `feat` の行。版 1 でないか、行か、どれか 1 つの行の設定の並びが表の外なら、表の全部がないものとみなす（HarfBuzz。Devanagari
/// Sangam MN と Gujarati Sangam MN の `feat` は、終わりの行が表の外を指すので、どの feature も効かない）。
fn kinds<'a>(feat: &'a [u8], budget: &Budget<'_>) -> Result<Option<Records<'a>>, Error> {
    let count = u16_at(feat, 4).filter(|&n| u16_at(feat, 0) == Some(1) && n <= FEAT_ROWS).unwrap_or(0);
    let rows = Records::new(feat, 12, count.into(), 12);
    budget.spend(cost::OP_STEP.saturating_mul(count.into()))?;
    let inside = |r: &[u8]| {
        let settings = usize::from(u16_at(r, 2)?).checked_mul(4)?;
        let end = usize::try_from(u32_at(r, 4)?).ok()?.checked_add(settings)?;
        Some(end <= feat.len())
    };
    let whole = rows.len() == count.into() && (0..rows.len()).all(|k| rows.get(k).and_then(inside) == Some(true));
    Ok(whole.then_some(rows))
}

/// 種類の行（行は種類の順に並ぶ）。
fn row_of<'a>(rows: Records<'a>, kind: u16) -> Option<&'a [u8]> {
    rows.get(first_hit(rows.len(), |k| Some(kind.cmp(&u16_at(rows.get(k)?, 0)?)))?)
}

/// `feat` に種類があり、設定が 1 つ以上あれば、その旗。
fn exposed(rows: Records<'_>, kind: u16) -> Option<u16> {
    let row = row_of(rows, kind)?;
    u16_at(row, 8).filter(|_| u16_at(row, 2) != Some(0))
}

/// OpenType の名前と値の並びから、`morx` に求める設定を作る（種類と設定の順。同じ組を 2 度求めたら後のもの）。書体の `feat` に
/// ない種類は求めても効かない。
pub(crate) fn wanted<'b>(
    budget: &'b Budget<'b>,
    features: impl Iterator<Item = ([u8; 4], u32)>,
    feat: Option<&[u8]>,
) -> Result<MVec<'b, Wanted>, Error> {
    let mut all: MVec<'b, Wanted> = MVec::new(budget);
    let mut features = features.peekable();
    let Some(feat) = feat.filter(|_| features.peek().is_some()) else { return Ok(all) };
    let Some(feat) = kinds(feat, budget)? else { return Ok(all) };
    for (name, value) in features {
        budget.spend(cost::AAT_FEATURE)?;
        let Some(&(tag, kind, on, off)) = NAMES.get(lower_bound(&NAMES, |n| *n.0 < name)) else { continue };
        if *tag != name {
            continue;
        }
        let (setting, never) = match (&name, value) {
            (b"aalt", v) => u16::try_from(v).map_or((0, 1), |v| (v, 0)),
            (_, 0) => (off, 0),
            _ => (on, 0),
        };
        let old = || if (kind, on) == (LOWER_CASE, SMALL_CAPS) { exposed(feat, LETTER_CASE) } else { None };
        let Some(flags) = exposed(feat, kind).or_else(old) else { continue };
        // `aalt` は、書体の旗に依らず 1 つしか選べない（HarfBuzz）
        let group = if flags & EXCLUSIVE != 0 || &name == b"aalt" { 0 } else { setting & !1 };
        all.push(Wanted { kind, setting, group, never })?;
    }
    stable_sort(budget, all.as_mut_slice(), |a, b| key(a) < key(b))?;
    // 同じ組は、後に求めたものだけを残す
    let mut out: MVec<'b, Wanted> = MVec::with_capacity(budget, all.len())?;
    for w in all.as_slice() {
        match out.last_mut() {
            Some(last) if key(last) == key(w) => *last = *w,
            _ => out.push(*w)?,
        }
    }
    Ok(out)
}

/// `feat` が、小型の大文字を持つか：種類 37（小文字）の値 1 か、種類 3（大文字と小文字）の値 3（`CapsQuery` の決まり）。種類ごとに 1 行だけを
/// 見る（行の数と、行が分け合える設定の数の積にしない）。多くて 131,070 個の設定を読むので、呼ぶ側は書体ごとに覚える。
pub(crate) fn has_small_caps(feat: &[u8], budget: &Budget<'_>) -> Result<bool, Error> {
    let Some(rows) = kinds(feat, budget)? else { return Ok(false) };
    for (kind, wanted) in [(LOWER_CASE, SMALL_CAPS), (LETTER_CASE, OLD_SMALL_CAPS)] {
        budget.spend(cost::AAT_FEATURE)?;
        let Some(r) = row_of(rows, kind) else { continue };
        let (count, at) = (u16_at(r, 2).unwrap_or(0), u32_at(r, 4).and_then(|o| usize::try_from(o).ok()));
        let settings = Records::new(feat, at.unwrap_or(usize::MAX), count.into(), 4);
        for i in 0..settings.len() {
            budget.spend(cost::OP_STEP)?;
            if settings.get(i).and_then(|s| u16_at(s, 0)) == Some(wanted) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// 鎖に求めるもの。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Asked<'a> {
    /// [`wanted`] の並び
    pub(crate) wanted: &'a [Wanted],
    /// 文の言語の札（`lang`。空なら指定なし）
    pub(crate) lang: &'a [u8],
    /// 書体の `ltag`
    pub(crate) ltag: Option<&'a [u8]>,
    /// 右から左の区切りか（副表の進む向きだけに効く）
    pub(crate) rtl: bool,
}

/// 言語で字形を選ぶ種類。設定は、`ltag` の札の番号（1 から）。
const LANGUAGE: u16 = 39;

/// `ltag` の `setting` 番目（1 から）の札。
fn tag(ltag: &[u8], setting: u16) -> Option<&[u8]> {
    if u32_at(ltag, 0)? == 0 {
        return None;
    }
    let count = usize::try_from(u32_at(ltag, 8)?).unwrap_or(usize::MAX);
    let row = Records::new(ltag, 12, count, 4).get(usize::from(setting).checked_sub(1)?)?;
    cut(ltag, u16_at(row, 0)?.into(), u16_at(row, 2)?.into())
}

/// 文の言語が、書体の札と同じか、それに `-` で続きを足したものか（ASCII の大文字と小文字、`_` と `-` は区別しない）。
fn speaks(lang: &[u8], tag: &[u8]) -> bool {
    let plain = |b: &u8| match *b {
        b'_' => b'-',
        b if b.is_ascii_uppercase() => b | 0x20,
        b => b,
    };
    let Some((head, rest)) = lang.split_at_checked(tag.len()) else { return false };
    !tag.is_empty() && rest.first().is_none_or(|b| plain(b) == b'-') && head.iter().map(plain).eq(tag.iter().map(plain))
}

/// 求めた設定に、鎖の行の（種類, 設定）があるか（1 つしか選べない種類の組は 0 なので、2 か所を見る）。
fn asked(wanted: &[Wanted], kind: u16, setting: u16) -> bool {
    [0, setting & !1].into_iter().any(|group| {
        wanted
            .get(lower_bound(wanted, |w| key(w) < (kind, group)))
            .is_some_and(|w| (w.kind, w.setting, w.never) == (kind, setting, 0))
    })
}

/// 鎖の旗：既定の旗から始め、求めた設定と、文の言語に当たる行ごとに、行の順に、残す旗と足す旗を当てる。1 行が 1 歩と、求めた設定を
/// 探す分。言語の行は、`feat` に種類がなくても効き（HarfBuzz・harfrust）、札を比べる 8 バイトごとに 1 歩を足す。歩数を使い切ったら
/// `None`。
pub(super) fn chain_flags(
    default: u32,
    rows: Records<'_>,
    of: &Asked<'_>,
    steps: &mut Steps,
    budget: &Budget<'_>,
) -> Result<Option<u32>, Error> {
    let mut flags = default;
    let wanted = of.wanted;
    let ltag = of.ltag.filter(|_| !of.lang.is_empty());
    if wanted.is_empty() && ltag.is_none() {
        return Ok(Some(flags));
    }
    let each = search_steps(wanted.len()).saturating_mul(2).saturating_add(1);
    for k in 0..rows.len() {
        if !steps.take(budget, each)? {
            return Ok(None);
        }
        let Some(r) = rows.get(k) else { break };
        let (Some(kind), Some(setting), Some(enable), Some(disable)) =
            (u16_at(r, 0), u16_at(r, 2), u32_at(r, 4), u32_at(r, 8))
        else {
            break;
        };
        let old = (kind, setting) == (LETTER_CASE, OLD_SMALL_CAPS) && asked(wanted, LOWER_CASE, SMALL_CAPS);
        // 文の言語より長い札は、当たらない
        let name = ltag.filter(|_| kind == LANGUAGE).and_then(|d| tag(d, setting)).filter(|t| t.len() <= of.lang.len());
        if !steps.take(budget, name.map_or(0, |t| (t.len() >> 3) as u64))? {
            return Ok(None);
        }
        if old || asked(wanted, kind, setting) || name.is_some_and(|t| speaks(of.lang, t)) {
            flags = flags & disable | enable;
        }
    }
    Ok(Some(flags))
}

#[cfg(test)]
mod tests;
