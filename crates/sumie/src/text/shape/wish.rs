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
    // 字の間があるか、速さを求めれば、合字をやめる（`font-variant-ligatures` に書いた値が勝つ）
    if single(style.letter_spacing) != 0.0 || style.rendering == TextRendering::OptimizeSpeed {
        // 手間：決まった数
        for tag in [*b"liga", *b"clig", *b"dlig", *b"hlig", *b"calt"] {
            add(Tag(tag), 0)?;
        }
    }
    add(Tag(*b"chws"), chws.into())?;
    // 手間：決まった数（上で払った）
    for &(bit, tag, value) in &VARIANTS {
        if style.variants & bit != 0 {
            add(tag, value)?;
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
/// - `frac`・`numr`・`dnom`：U+2044 の前後の数字の続き（HarfBuzz の既定の動き）
/// - `ljmo`・`vjmo`・`tjmo`：ハングルの字母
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
    let kinds = |c: char| props(c).grapheme_break();
    let mut fractions = false;
    let mut found = [false; 4];
    for n in norm {
        budget.spend(cost::SHAPE_CHAR)?;
        fractions |= n.c == '\u{2044}';
        let kind = kinds(n.c);
        for (slot, on) in found.iter_mut().zip([halts(n), kind == Break::L, kind == Break::T, kind == Break::V]) {
            *slot |= on;
        }
    }
    let hangul = item.script == Script::HANG;
    let [halt, lead, tail, vowel] = found;
    let tests: [(bool, Tag); 7] = [
        (fractions, Tag(*b"dnom")),
        (fractions, Tag(*b"frac")),
        (halt, Tag(*b"halt")),
        (lead && hangul, Tag(*b"ljmo")),
        (fractions, Tag(*b"numr")),
        (tail && hangul, Tag(*b"tjmo")),
        (vowel && hangul, Tag(*b"vjmo")),
    ];
    // 手間：決まった 7 回。中のループは字ごとに払う
    for (on, tag) in tests {
        if !on {
            continue;
        }
        // 前の分数の終わり（続く分数は、前の分数の数字を使わない）
        let mut free = 0usize;
        for (k, n) in norm.iter().enumerate() {
            budget.spend(cost::SHAPE_CHAR)?;
            let one = (k, k.saturating_add(1));
            let range = match &tag.0 {
                b"halt" => halts(n).then_some(one),
                b"ljmo" => (kinds(n.c) == Break::L).then_some(one),
                b"tjmo" => (kinds(n.c) == Break::T).then_some(one),
                b"vjmo" => (kinds(n.c) == Break::V).then_some(one),
                _ if n.c == '\u{2044}' && k >= free => {
                    let (from, to) = fraction_at(budget, norm, free, k)?;
                    free = to;
                    match &tag.0 {
                        b"numr" => Some((from, k)),
                        b"dnom" => Some((one.1, to)),
                        _ => Some((from, to)),
                    }
                }
                _ => None,
            };
            if let Some((from, to)) = range.filter(|r| r.0 < r.1) {
                let place = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
                out.push(FeatureRange { tag, start: place(from), end: place(to), value: 1 })?;
            }
        }
    }
    Ok(())
}

/// `at` の U+2044 の、前（`free` から）と後ろの数字の続きを合わせた範囲。
fn fraction_at(budget: &Budget<'_>, norm: &[NormChar], free: usize, at: usize) -> Result<(usize, usize), Error> {
    let digit = |k: usize| norm.get(k).is_some_and(|n| is_digit(n.c));
    let mut from = at;
    while let Some(k) = from.checked_sub(1).filter(|&k| k >= free && digit(k)) {
        budget.spend(cost::SHAPE_CHAR)?;
        from = k;
    }
    let mut to = at.saturating_add(1);
    while digit(to) {
        budget.spend(cost::SHAPE_CHAR)?;
        to = to.saturating_add(1);
    }
    Ok((from, to))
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
