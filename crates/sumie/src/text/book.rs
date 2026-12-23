//! 値の組の中身の番号（[`StyleBook`]）：長さの決まらない欄（書体の名前の並び・言語の札・軸・feature）を文書で 1 度だけ読み、中身に番号を
//! 付ける。
//!
//! 値の組は要素ごとに作られるので、長い `font-family` を多くの `tspan` が受け継ぐと、組ごと・境ごとに読む作りでは、手間が「字の数 × 名前の
//! 長さ」になる。ここでは、置き場の範囲ごとに 1 度だけ読む。2 度目からの手間は、長さに依らない。
//!
//! 呼び手は、文書に 1 つだけ作り、同じ [`FontSelector`] といっしょに使う。範囲で覚えるので、文書の中では、同じ範囲はいつも同じ中身を指す
//! こと（置き場は文書に 1 組で、後ろに足すだけにする）。値を受け継ぐ要素には、同じ範囲を渡す（写しを作ると、写した長さだけ読む）。
//! 誤り（中止・上限）を返したあとは、[`FontSelector`] と同じく、もう使わない（番号と答えがずれうる）。

use super::input::{TextInput, TextRange, TextStyle, single};
use super::lang::{LangTags, font_langs, lower as ascii_lower};
use super::trim::OWN_WIDTHS;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::fallback::{FamilyList, Font, FontSelector, Interner, Memo};
use crate::font::select::Want;
use crate::font::spec::{CjkLang, cjk_lang};
use crate::mem::{MVec, Plain, stable_sort};

/// 言語の札から決まるもの。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LangRow {
    /// 札の番号（大文字と小文字は区別しない。`-` と `_` は区別する）
    no: u32,
    tags: LangTags,
    /// 代わりの書体の並びを替える言語（[`CJK`] の番号。なければその外）
    fallback: u32,
}

impl Plain for LangRow {}

/// [`LangRow::fallback`] の番号の順。
const CJK: [CjkLang; 4] = [CjkLang::Japanese, CjkLang::Simplified, CjkLang::Traditional, CjkLang::Korean];

/// 値の組 1 つの、長さの決まらない欄の番号。番号が同じなら、中身も同じ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StyleNumbers {
    pub(crate) families: FamilyList,
    pub(crate) lang: u32,
    pub(crate) axes: u32,
    pub(crate) features: u32,
    /// 言語の札が写る書体の札と、代わりの書体の並びを替える言語
    pub(crate) tags: LangTags,
    pub(crate) fallback: Option<CjkLang>,
}

/// 文書に 1 つの、値の組の中身の番号。
pub(crate) struct StyleBook<'b> {
    budget: &'b Budget<'b>,
    /// 範囲ごとの答え
    families: Memo<'b, FamilyList>,
    langs: Memo<'b, LangRow>,
    axes: Memo<'b, u32>,
    features: Memo<'b, u32>,
    /// 範囲の feature が、字の幅を自分で決めるか
    widths: Memo<'b, bool>,
    /// 中身ごとの番号
    lang_texts: Interner<'b, u8>,
    axis_words: Interner<'b, u32>,
    feature_words: Interner<'b, u32>,
}

impl<'b> StyleBook<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> StyleBook<'b> {
        StyleBook {
            budget,
            families: Memo::new(budget),
            langs: Memo::new(budget),
            axes: Memo::new(budget),
            features: Memo::new(budget),
            widths: Memo::new(budget),
            lang_texts: Interner::new(budget),
            axis_words: Interner::new(budget),
            feature_words: Interner::new(budget),
        }
    }

    /// 値の組 `style`（`input` のもの）の番号。
    pub(crate) fn numbers(
        &mut self,
        input: &TextInput<'_>,
        selector: &mut FontSelector<'_, '_>,
        style: &TextStyle,
    ) -> Result<StyleNumbers, Error> {
        let budget = self.budget;
        budget.spend(cost::OP_STEP)?;
        let [names, ends] = [style.names, style.name_ends];
        let families = match self.families.get(&[names.from, names.to, ends.from, ends.to])? {
            Some(known) => known,
            None => {
                let list = selector.family_list(input.families(style))?;
                self.families.put(list)?;
                list
            }
        };
        let lang = match self.langs.get(&words(style.lang))? {
            Some(known) => known,
            None => {
                let row = self.read_lang(input.lang(style))?;
                self.langs.put(row)?;
                row
            }
        };
        let axes = match self.axes.get(&words(style.axes))? {
            Some(known) => known,
            None => {
                let mut key: MVec<'b, Setting> = MVec::new(budget);
                for a in input.axes(style) {
                    // 負の 0 は 0 と同じ
                    let (name, value) = (u32::from_be_bytes(a.axis.0), (single(a.value) + 0.0).to_bits());
                    key.push(Setting { name, value })?;
                }
                let no = self.axis_words.number(settle(budget, &mut key)?.as_slice())?.0;
                self.axes.put(no)?;
                no
            }
        };
        let features = match self.features.get(&words(style.features))? {
            Some(known) => known,
            None => {
                let mut key: MVec<'b, Setting> = MVec::new(budget);
                for f in input.features(style) {
                    key.push(Setting { name: u32::from_be_bytes(f.tag.0), value: f.value })?;
                }
                let no = self.feature_words.number(settle(budget, &mut key)?.as_slice())?.0;
                self.features.put(no)?;
                no
            }
        };
        let fallback = usize::try_from(lang.fallback).ok().and_then(|k| CJK.get(k)).copied();
        Ok(StyleNumbers { families, lang: lang.no, axes, features, tags: lang.tags, fallback })
    }

    /// 値の組の `font-feature-settings` が、字の幅を自分で決めるか（[`OWN_WIDTHS`] のどれかの、後に書いた値が 0 でない）。
    pub(super) fn own_widths(&mut self, input: &TextInput<'_>, style: &TextStyle) -> Result<bool, Error> {
        if let Some(known) = self.widths.get(&words(style.features))? {
            return Ok(known);
        }
        let mut on = [false; OWN_WIDTHS.len()];
        for f in input.features(style) {
            self.budget.spend(cost::WIDTH_FEATURE)?;
            for (slot, _) in on.iter_mut().zip(&OWN_WIDTHS).filter(|(_, tag)| **tag == f.tag) {
                *slot = f.value != 0;
            }
        }
        let own = on.contains(&true);
        self.widths.put(own)?;
        Ok(own)
    }

    fn read_lang(&mut self, tag: &[u8]) -> Result<LangRow, Error> {
        let budget = self.budget;
        let mut lower: MVec<'b, u8> = MVec::new(budget);
        for &b in tag {
            lower.push(ascii_lower(b))?;
        }
        Ok(LangRow {
            no: self.lang_texts.number(lower.as_slice())?.0,
            tags: font_langs(budget, tag)?,
            fallback: cjk_lang(budget, tag)?.map_or(u32::MAX, |l| l as u32),
        })
    }
}

impl StyleNumbers {
    /// 値の組の書体（`style` は、この番号を引いた組）。
    pub(crate) fn font(
        &self,
        input: &TextInput<'_>,
        selector: &mut FontSelector<'_, '_>,
        style: &TextStyle,
    ) -> Result<Font, Error> {
        selector.font_in(self.families, Want::of(&input.spec(style, self.fallback)), self.fallback)
    }

    /// 2 つの値の組の中身が同じか（境をまたいで続けて組むか）。どれか 1 つでも違えば、そこで区切る：`font-kerning` の `auto` と
    /// `normal`、`letter-spacing` の値、言語の札の違いでも切れる（Chrome 159 の実測。色・`opacity`・`dx`・`rotate` は組に入らない）。言語の札は、
    /// 大文字と小文字だけの違いなら同じ。手間は決まった量（[`cost::STYLE_ALIKE`]。呼び手が払う）。
    pub(crate) fn alike(&self, x: &TextStyle, other: &StyleNumbers, y: &TextStyle) -> bool {
        self == other && x.fixed() == y.fixed()
    }
}

/// 軸か feature の 1 組。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Setting {
    name: u32,
    value: u32,
}

impl Plain for Setting {}

/// 計算した値の形にする：名前の順に並べ、同じ名前は後に書いたものだけを残す（CSS Fonts 4。Chrome 159 も、順と重なりだけの違いでは切れない）。
fn settle<'b>(budget: &'b Budget<'b>, all: &mut MVec<'b, Setting>) -> Result<MVec<'b, u32>, Error> {
    stable_sort(budget, all.as_mut_slice(), |a, b| a.name < b.name)?;
    let mut out: MVec<'b, u32> = MVec::new(budget);
    let nexts = all.as_slice().iter().skip(1).map(Some).chain(core::iter::once(None));
    for (one, next) in all.as_slice().iter().zip(nexts) {
        // 同じ名前が続く間は何も書かないので、ここで払う
        budget.spend(cost::OP_STEP)?;
        if next.is_none_or(|n| n.name != one.name) {
            out.append_slice(&[one.name, one.value])?;
        }
    }
    Ok(out)
}

/// 範囲の、覚えの鍵。
fn words(range: TextRange) -> [u32; 2] {
    [range.from, range.to]
}

#[cfg(test)]
mod tests;
