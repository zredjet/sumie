//! 区切りに求める feature の組：いつも当てる組・値の組（`font-variant-*`・`font-feature-settings` など）が足すもの・字の範囲だけに当てるもの。
//!
//! 同じ名前は後のものが勝つので、この順に並べる。`font-variant-*` と `font-kerning` は `font-feature-settings` より前（CSS Fonts 4 の順）。

use super::super::caps::CapsWay;
use super::super::input::{CapsVariant, FeatureValue, Kerning, TextInput, TextRendering, TextStyle, single, variants};
use super::super::item::TextItem;
use super::super::normalize::NormChar;
use super::super::ot::plan::{FeatureRange, FontFeature};
use super::super::trim::{Punct, PunctShapes};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::sfnt::Tag;
use crate::mem::MVec;
use crate::unicode::{Break, Category, Script, props};

/// いつも当てる組（横書きの左から右。HarfBuzz の既定の組のうち、`rand` を除く。`hb-shape` 15.2.0 の動き）。名前の順。
static ALWAYS_ON: [Tag; 17] = [
    Tag(*b"abvm"),
    Tag(*b"blwm"),
    Tag(*b"calt"),
    Tag(*b"ccmp"),
    Tag(*b"clig"),
    Tag(*b"curs"),
    Tag(*b"dist"),
    Tag(*b"kern"),
    Tag(*b"liga"),
    Tag(*b"locl"),
    Tag(*b"ltra"),
    Tag(*b"ltrm"),
    Tag(*b"mark"),
    Tag(*b"mkmk"),
    Tag(*b"rclt"),
    Tag(*b"rlig"),
    Tag(*b"rvrn"),
];

/// `font-variant-ligatures`・`-numeric`・`-east-asian`・`-position` のビットと、当てる feature。
#[rustfmt::skip]
static VARIANTS: [(u32, Tag, u32); 29] = [
    (variants::COMMON_LIGATURES, Tag(*b"liga"), 1), (variants::COMMON_LIGATURES, Tag(*b"clig"), 1),
    (variants::NO_COMMON_LIGATURES, Tag(*b"liga"), 0), (variants::NO_COMMON_LIGATURES, Tag(*b"clig"), 0),
    (variants::DISCRETIONARY_LIGATURES, Tag(*b"dlig"), 1), (variants::NO_DISCRETIONARY_LIGATURES, Tag(*b"dlig"), 0),
    (variants::HISTORICAL_LIGATURES, Tag(*b"hlig"), 1), (variants::NO_HISTORICAL_LIGATURES, Tag(*b"hlig"), 0),
    (variants::CONTEXTUAL, Tag(*b"calt"), 1), (variants::NO_CONTEXTUAL, Tag(*b"calt"), 0),
    (variants::LINING_NUMS, Tag(*b"lnum"), 1), (variants::OLDSTYLE_NUMS, Tag(*b"onum"), 1),
    (variants::PROPORTIONAL_NUMS, Tag(*b"pnum"), 1), (variants::TABULAR_NUMS, Tag(*b"tnum"), 1),
    (variants::DIAGONAL_FRACTIONS, Tag(*b"frac"), 1), (variants::STACKED_FRACTIONS, Tag(*b"afrc"), 1),
    (variants::ORDINAL, Tag(*b"ordn"), 1), (variants::SLASHED_ZERO, Tag(*b"zero"), 1),
    (variants::JIS78, Tag(*b"jp78"), 1), (variants::JIS83, Tag(*b"jp83"), 1),
    (variants::JIS90, Tag(*b"jp90"), 1), (variants::JIS04, Tag(*b"jp04"), 1),
    (variants::SIMPLIFIED, Tag(*b"smpl"), 1), (variants::TRADITIONAL, Tag(*b"trad"), 1),
    (variants::FULL_WIDTH, Tag(*b"fwid"), 1), (variants::PROPORTIONAL_WIDTH, Tag(*b"pwid"), 1),
    (variants::RUBY, Tag(*b"ruby"), 1), (variants::SUB, Tag(*b"subs"), 1), (variants::SUPER, Tag(*b"sups"), 1),
];

/// `font-variant-caps` の値に当てる feature（`way` が [`CapsWay::Borrowed`] なら代わりのもの）。
fn caps_features(caps: CapsVariant, way: CapsWay) -> &'static [Tag] {
    static SMALL: [Tag; 2] = [Tag(*b"smcp"), Tag(*b"c2sc")];
    static PETITE: [Tag; 2] = [Tag(*b"pcap"), Tag(*b"c2pc")];
    static UNICASE: [Tag; 1] = [Tag(*b"unic")];
    static TITLING: [Tag; 1] = [Tag(*b"titl")];
    let first = |all: &'static [Tag]| all.get(..1).unwrap_or(&[]);
    match (caps, way) {
        (_, CapsWay::Synthetic) | (CapsVariant::Normal, _) => &[],
        (CapsVariant::SmallCaps, _) | (CapsVariant::PetiteCaps | CapsVariant::Unicase, CapsWay::Borrowed) => {
            first(&SMALL)
        }
        (CapsVariant::AllSmallCaps, _) | (CapsVariant::AllPetiteCaps, CapsWay::Borrowed) => &SMALL,
        (CapsVariant::PetiteCaps, CapsWay::Own) => first(&PETITE),
        (CapsVariant::AllPetiteCaps, CapsWay::Own) => &PETITE,
        (CapsVariant::Unicase, CapsWay::Own) => &UNICASE,
        (CapsVariant::TitlingCaps, _) => &TITLING,
    }
}

/// 値の組が求める feature を、当てる順に `out` に並べる（前の中身は捨てる）。
pub(super) fn asked_features(
    budget: &Budget<'_>,
    input: &TextInput<'_>,
    style: &TextStyle,
    way: CapsWay,
    chws: bool,
    out: &mut MVec<'_, FeatureValue>,
) -> Result<(), Error> {
    out.clear();
    budget.spend(cost::OP_STEP.saturating_mul(VARIANTS.len() as u64))?;
    let mut add = |tag: Tag, value: u32| out.push(FeatureValue { tag, value });
    match style.kerning {
        Kerning::Auto => {}
        Kerning::Normal => add(Tag(*b"kern"), 1)?,
        Kerning::None => add(Tag(*b"kern"), 0)?,
    }
    let ligatures = [*b"liga", *b"clig", *b"dlig", *b"hlig", *b"calt"].map(Tag);
    // 速さを求めれば、合字をやめる（`font-variant-ligatures` に書いた値が勝つ）
    if style.rendering == TextRendering::OptimizeSpeed {
        // 手間：決まった数
        for tag in ligatures {
            add(tag, 0)?;
        }
    }
    add(Tag(*b"chws"), chws.into())?;
    // 手間：決まった数（上で払った）
    for &(bit, tag, value) in &VARIANTS {
        if style.variants & bit != 0 {
            add(tag, value)?;
        }
    }
    // 字の間があれば、`font-variant-ligatures` に書いた値に依らずやめる
    if single(style.letter_spacing) != 0.0 {
        // 手間：決まった数
        for tag in ligatures {
            add(tag, 0)?;
        }
    }
    // 手間：多くて 2 つ
    for &tag in caps_features(style.caps, way) {
        add(tag, 1)?;
    }
    out.append_slice(input.features(style))
}

/// 並び `asked` の、`tag` の終わりの値。
pub(super) fn last_value(budget: &Budget<'_>, asked: &[FeatureValue], tag: Tag) -> Result<Option<u32>, Error> {
    let mut found = None;
    for f in asked {
        budget.spend(1)?;
        if f.tag == tag {
            found = Some(f.value);
        }
    }
    Ok(found)
}

/// 数字（Nd）か。
fn is_digit(c: char) -> bool {
    props(c).category() == Category::Nd
}

/// 字の範囲だけに当てる feature を、名前・始まりの順に `out` に並べる（番号は `norm` の中の番号）：
///
/// - `halt`：詰める約物（`trims` はもとの字ごと）。`shapes` があれば（書体が `chws` を持つ）、続けて組む範囲の端の字だけ
/// - `frac`・`numr`・`dnom`：両側に数字のある U+2044 と、その数字の続き。続く分数は、間の数字をどちらも使う（`hb-shape` 15.2.0）
/// - `ljmo`・`vjmo`・`tjmo`：1 字の音節にならなかった、初声・中声（・終声）の続き（`hb-shape` 15.2.0）
pub(super) fn ranged_features(
    budget: &Budget<'_>,
    item: &TextItem,
    norm: &[NormChar],
    trims: &[bool],
    shapes: Option<PunctShapes>,
    out: &mut MVec<'_, FeatureRange>,
) -> Result<(), Error> {
    let halts = |n: &NormChar| {
        let own = usize::try_from(n.source).ok().and_then(|k| trims.get(k)).copied().unwrap_or(false);
        // `chws` を持つ書体では、開きは区切りの頭、閉じは区切りの終わりだけ
        let edge = shapes.is_none_or(|s| match s.classify(n.c) {
            Punct::WideOpen => n.source == item.chars.from,
            _ => n.source.checked_add(1) == Some(item.chars.to),
        });
        own && edge && n.source >= item.chars.from && n.source < item.chars.to
    };
    let kind = |k: Option<usize>| k.and_then(|k| norm.get(k)).map(|n| props(n.c).grapheme_break());
    // 初声・中声の続きの、初声の番号
    let syllable =
        |k: Option<usize>| kind(k) == Some(Break::L) && kind(k.and_then(|k| k.checked_add(1))) == Some(Break::V);
    let hangul = item.script == Script::HANG;
    let (mut halt, mut slash, mut jamo) = (false, false, false);
    for (k, n) in norm.iter().enumerate() {
        budget.spend(cost::SHAPE_CHAR)?;
        halt |= halts(n);
        slash |= n.c == '\u{2044}';
        jamo |= hangul && syllable(Some(k));
    }
    let tests: [(bool, Tag); 7] = [
        (slash, Tag(*b"dnom")),
        (slash, Tag(*b"frac")),
        (halt, Tag(*b"halt")),
        (jamo, Tag(*b"ljmo")),
        (slash, Tag(*b"numr")),
        (jamo, Tag(*b"tjmo")),
        (jamo, Tag(*b"vjmo")),
    ];
    // 手間：決まった 7 回。中のループは字ごとに払う
    for (on, tag) in tests {
        if !on {
            continue;
        }
        for (k, n) in norm.iter().enumerate() {
            budget.spend(cost::SHAPE_CHAR)?;
            let next = k.saturating_add(1);
            let own = match &tag.0 {
                b"halt" => halts(n),
                b"ljmo" => syllable(Some(k)),
                b"vjmo" => syllable(k.checked_sub(1)),
                b"tjmo" => kind(Some(k)) == Some(Break::T) && syllable(k.checked_sub(2)),
                _ => false,
            };
            let (from, to) = if own {
                (k, next)
            } else if n.c == '\u{2044}' {
                let Some((from, to)) = fraction_at(budget, norm, k)? else { continue };
                match &tag.0 {
                    b"numr" => (from, k),
                    b"dnom" => (next, to),
                    b"frac" => (from, to),
                    _ => continue,
                }
            } else {
                continue;
            };
            let place = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
            // 続く分数の `frac` は、間の数字で重なるので 1 つにする
            match out.last_mut().filter(|_| tag.0 == *b"frac") {
                Some(last) if last.tag == tag && last.end >= place(from) => last.end = place(to),
                _ => out.push(FeatureRange { tag, start: place(from), end: place(to), value: 1 })?,
            }
        }
    }
    Ok(())
}

/// `at` の U+2044 と、前と後ろの数字の続きを合わせた範囲（どちらかに数字がなければ `None`）。
fn fraction_at(budget: &Budget<'_>, norm: &[NormChar], at: usize) -> Result<Option<(usize, usize)>, Error> {
    let digit = |k: usize| norm.get(k).is_some_and(|n| is_digit(n.c));
    let mut from = at;
    while let Some(k) = from.checked_sub(1).filter(|&k| digit(k)) {
        budget.spend(cost::SHAPE_CHAR)?;
        from = k;
    }
    let after = at.saturating_add(1);
    let mut to = after;
    while digit(to) {
        budget.spend(cost::SHAPE_CHAR)?;
        to = to.saturating_add(1);
    }
    Ok((from < at && to > after).then_some((from, to)))
}

/// 計画に渡す組：いつも当てる組・求めたもの・字の範囲だけに当てるもの（`ranges` の名前。全体の値は、求めた値のまま）。
pub(super) fn plan_features(
    budget: &Budget<'_>,
    asked: &[FeatureValue],
    ranges: &[FeatureRange],
    out: &mut MVec<'_, FontFeature>,
) -> Result<(), Error> {
    out.clear();
    let feature = |tag: Tag, value: u32, stage: u32, ranged: bool| {
        // `mark`・`mkmk` は、つなぐ印を飛ばさない
        let keep = tag == Tag(*b"mark") || tag == Tag(*b"mkmk");
        FontFeature { tag, value, stage, ranged, keep_zwj: keep, keep_zwnj: keep }
    };
    // 手間：`push` が 1 つずつ
    for &tag in &ALWAYS_ON {
        out.push(feature(tag, 1, u32::from(tag != Tag(*b"rvrn")), false))?;
    }
    // 手間：同じ
    for f in asked {
        out.push(feature(f.tag, f.value, 1, false))?;
    }
    let mut before = None;
    for r in ranges {
        budget.spend(1)?;
        if before.replace(r.tag) != Some(r.tag) {
            let known = ALWAYS_ON.contains(&r.tag);
            let value = last_value(budget, asked, r.tag)?.unwrap_or(u32::from(known));
            out.push(feature(r.tag, value, 1, true))?;
        }
    }
    Ok(())
}
