//! 区切りに求める feature の組：いつも当てる組・値の組（`font-variant-*`・`font-feature-settings` など）が足すもの・字の範囲だけに当てるもの。
//!
//! Chrome 159 が渡す順に並べる：`font-kerning`・`font-variant-*`・`font-feature-settings`（名前の順。同じ名前は後の値だけ）・`font-variant-position`。
//! 同じものを 2 度求めたら、OpenType の表では後のものが勝ち、`morx` では先のものが勝つ。

use super::super::caps::CapsWay;
use super::super::input::{CapsVariant, FeatureValue, Kerning, TextRendering, TextStyle, single, variants};
use super::super::item::{TextItem, beside};
use super::super::normalize::NormChar;
use super::super::ot::plan::{FeatureRange, FontFeature, Plan, Side};
use super::super::trim::{Punct, PunctShapes};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::sfnt::Tag;
use crate::mem::MVec;
use crate::unicode::{Break, Category, props};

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

/// `font-variant-ligatures` の組：点けるビット・切るビット・feature・もとから当てるか（当てるものは切るときだけ、当てないものは点けるときだけ求める。
/// `morx` では先に求めたものが勝つので、求めない所を設定が決める）。
static LIGATURES: [(u32, u32, Tag, bool); 5] = [
    (variants::COMMON_LIGATURES, variants::NO_COMMON_LIGATURES, Tag(*b"liga"), true),
    (variants::COMMON_LIGATURES, variants::NO_COMMON_LIGATURES, Tag(*b"clig"), true),
    (variants::DISCRETIONARY_LIGATURES, variants::NO_DISCRETIONARY_LIGATURES, Tag(*b"dlig"), false),
    (variants::HISTORICAL_LIGATURES, variants::NO_HISTORICAL_LIGATURES, Tag(*b"hlig"), false),
    (variants::CONTEXTUAL, variants::NO_CONTEXTUAL, Tag(*b"calt"), true),
];

/// `font-variant-numeric`・`-east-asian` のビットと、点ける feature。
#[rustfmt::skip]
static VARIANTS: [(u32, Tag); 17] = [
    (variants::LINING_NUMS, Tag(*b"lnum")), (variants::OLDSTYLE_NUMS, Tag(*b"onum")),
    (variants::PROPORTIONAL_NUMS, Tag(*b"pnum")), (variants::TABULAR_NUMS, Tag(*b"tnum")),
    (variants::DIAGONAL_FRACTIONS, Tag(*b"frac")), (variants::STACKED_FRACTIONS, Tag(*b"afrc")),
    (variants::ORDINAL, Tag(*b"ordn")), (variants::SLASHED_ZERO, Tag(*b"zero")),
    (variants::JIS78, Tag(*b"jp78")), (variants::JIS83, Tag(*b"jp83")),
    (variants::JIS90, Tag(*b"jp90")), (variants::JIS04, Tag(*b"jp04")),
    (variants::SIMPLIFIED, Tag(*b"smpl")), (variants::TRADITIONAL, Tag(*b"trad")),
    (variants::FULL_WIDTH, Tag(*b"fwid")), (variants::PROPORTIONAL_WIDTH, Tag(*b"pwid")),
    (variants::RUBY, Tag(*b"ruby")),
];

/// `font-variant-position` のビットと、点ける feature。
static POSITIONS: [(u32, Tag); 2] = [(variants::SUB, Tag(*b"subs")), (variants::SUPER, Tag(*b"sups"))];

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

/// 値の組が求める feature を、当てる順に `out` に並べる（前の中身は捨てる）。`settings` は、並べた `font-feature-settings`
/// （[`StyleBook::settings`](super::super::book::StyleBook::settings)）。
pub(super) fn asked_features(
    budget: &Budget<'_>,
    settings: &[FeatureValue],
    style: &TextStyle,
    way: CapsWay,
    chws: bool,
    out: &mut MVec<'_, FeatureValue>,
) -> Result<(), Error> {
    out.clear();
    let rows = VARIANTS.len().saturating_add(LIGATURES.len()).saturating_add(POSITIONS.len());
    budget.spend(cost::OP_STEP.saturating_mul(rows as u64))?;
    let mut add = |tag: Tag, value: u32| out.push(FeatureValue { tag, value });
    match style.kerning {
        Kerning::Auto => {}
        Kerning::Normal => add(Tag(*b"kern"), 1)?,
        Kerning::None => add(Tag(*b"kern"), 0)?,
    }
    add(Tag(*b"chws"), chws.into())?;
    let has = |bit: u32| style.variants & bit != 0;
    let (spaced, fast) = (single(style.letter_spacing) != 0.0, style.rendering == TextRendering::OptimizeSpeed);
    // 手間：決まった数（上で払った。下の 2 つのループも同じ）
    for &(on, off, tag, usual) in &LIGATURES {
        // 字の間があれば、書いた値に依らずやめる。速さを求めれば、値を書いていないときだけやめる
        let stops = spaced || has(off) || fast && !has(on);
        match (usual, stops) {
            (true, true) => add(tag, 0)?,
            (false, false) if has(on) => add(tag, 1)?,
            _ => {}
        }
    }
    for &(_, tag) in VARIANTS.iter().filter(|v| has(v.0)) {
        add(tag, 1)?;
    }
    // 手間：多くて 2 つ
    for &tag in caps_features(style.caps, way) {
        add(tag, 1)?;
    }
    out.append_slice(settings)?;
    for &(_, tag) in POSITIONS.iter().filter(|v| has(v.0)) {
        out.push(FeatureValue { tag, value: 1 })?;
    }
    Ok(())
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
/// - `calt`：ハングルの字母（音節の字と、字母でない字は除く）。値の 1 の桁だけを落とす（`hb-shape` 15.2.0・Chrome 159）
/// - `halt`：詰める約物（`trims` はもとの字ごと）。`shapes` があれば（書体が `chws` を持つ）、続けて組む範囲の端の字だけ。この書体が持たずに
///   後ろの書体へ回る字（[`TextItem::beside`] の側）の隣は、端とみない：この書体では「ない字」が続いていて、`chws` に当たらない（Chrome 159）
/// - `frac`・`numr`・`dnom`：両側に数字のある U+2044 と、その数字の続き。続く分数は、間の数字をどちらも使う（`hb-shape` 15.2.0）
/// - `ljmo`・`vjmo`・`tjmo`：1 字の音節にならなかった、初声・中声（・終声）の続き（`hb-shape` 15.2.0）
///
/// 値は 1（`calt` は 0）。計画を作ったあとに [`settle_ranges`] が決め直す。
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
        // `chws` を持つ書体では、開きは区切りの頭、閉じは区切りの終わりだけ。並びで後ろの書体へ回る字の隣（一緒に組む側）は、範囲の中
        let edge = shapes.is_none_or(|s| {
            let (at, side) = match s.classify(n.c) {
                Punct::WideOpen | Punct::NarrowOpen => (n.source == item.chars.from, beside::BEFORE),
                _ => (n.source.checked_add(1) == Some(item.chars.to), beside::AFTER),
            };
            at && item.beside & side == 0
        });
        own && edge && n.source >= item.chars.from && n.source < item.chars.to
    };
    let kind = |k: Option<usize>| k.and_then(|k| norm.get(k)).map(|n| props(n.c).grapheme_break());
    // 初声・中声の続きの、初声の番号
    let syllable =
        |k: Option<usize>| kind(k) == Some(Break::L) && kind(k.and_then(|k| k.checked_add(1))) == Some(Break::V);
    let letter = |k: usize| matches!(kind(Some(k)), Some(Break::L | Break::V | Break::T));
    let (mut halt, mut slash, mut jamo, mut letters) = (false, false, false, false);
    for (k, n) in norm.iter().enumerate() {
        budget.spend(cost::SHAPE_CHAR)?;
        halt |= halts(n);
        slash |= n.c == '\u{2044}';
        jamo |= syllable(Some(k));
        letters |= letter(k);
    }
    let tests: [(bool, Tag); 8] = [
        (letters, Tag(*b"calt")),
        (slash, Tag(*b"dnom")),
        (slash, Tag(*b"frac")),
        (halt, Tag(*b"halt")),
        (jamo, Tag(*b"ljmo")),
        (slash, Tag(*b"numr")),
        (jamo, Tag(*b"tjmo")),
        (jamo, Tag(*b"vjmo")),
    ];
    // 手間：決まった 8 回。中のループは字ごとに払う
    for (on, tag) in tests {
        if !on {
            continue;
        }
        for (k, n) in norm.iter().enumerate() {
            budget.spend(cost::SHAPE_CHAR)?;
            let next = k.saturating_add(1);
            let own = match &tag.0 {
                b"calt" => letter(k),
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
                _ => {
                    let value = u32::from(tag != Tag(*b"calt"));
                    out.push(FeatureRange { tag, start: place(from), end: place(to), value })?;
                }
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

/// 計画 `plan` と、全体に求めた値（`asked`）から、範囲の値を決め直す（`hb-shape` 15.2.0）：
///
/// - 字母の `calt` は、全体の値（なければ 1）から 1 の桁を落とす
/// - 分数と字母のほかの feature は、全体の値が 0 と書いてあれば当てず、ほかの値なら 1 とのビットごとの和にする
/// - 自動の分数は、書体に `frac` があるか、`numr` と `dnom` の両方があるときだけ（全体の値が 0 のものは、ないと数える）
pub(super) fn settle_ranges(
    budget: &Budget<'_>,
    plan: &Plan<'_>,
    asked: &[FeatureValue],
    ranges: &mut [FeatureRange],
) -> Result<(), Error> {
    let asked_value = |tag: Tag| last_value(budget, asked, tag);
    let mut known: Option<(Tag, u32)> = None;
    let mut auto = None;
    for r in ranges {
        budget.spend(1)?;
        if r.tag == Tag(*b"halt") {
            continue;
        }
        let value = match known.filter(|k| k.0 == r.tag) {
            Some((_, value)) => value,
            None => {
                let whole = asked_value(r.tag)?;
                let calt = r.tag == Tag(*b"calt");
                let slash = matches!(&r.tag.0, b"frac" | b"numr" | b"dnom");
                let runs = match auto {
                    _ if !slash => true,
                    Some(on) => on,
                    None => {
                        let has = |tag: &[u8; 4]| {
                            let tag = Tag(*tag);
                            Ok(asked_value(tag)?.is_none_or(|v| v != 0)
                                && (plan.has(budget, Side::Gsub, tag)? || plan.has(budget, Side::Gpos, tag)?))
                        };
                        let on = has(b"frac")? || (has(b"numr")? && has(b"dnom")?);
                        auto = Some(on);
                        on
                    }
                };
                let value = match whole {
                    _ if calt => whole.unwrap_or(0) & !1,
                    None => u32::from(runs),
                    Some(v) if v != 0 && runs => v | 1,
                    Some(v) => v,
                };
                known = Some((r.tag, value));
                value
            }
        };
        r.value = value;
    }
    Ok(())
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
