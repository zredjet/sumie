//! 組版の本体：`text` 1 つ分の字を、区切り（[`super::item`]）ごとに字形の並びにする（architecture.md §7.2 の H）。
//!
//! 区切り 1 つの順：
//!
//! 1. 正規化した字を字形の並びにし（[`super::normalize`]）、`font-variant-*`・`font-feature-settings` などから feature の組を作る（[`wish`]）
//! 2. 書体の表と文字の種類から方式を選び（[`ways`]）、置き換える（`morx` か `GSUB`）
//! 3. 送りを入れ（可変の書体では差分を足して書体の単位の整数に丸めたもの）、`kerx`・`GPOS`・`kern` 表で動かす
//! 4. `trak` を足す字形を数え、結合の記号と見えない字の送りを 0 にし、ほかの字形に付く字形の位置を決める
//! 5. 隣の書体の字を捨て、[`super::shaped`] の形で渡す
//!
//! 約物の詰め（[`super::trim`]）は、`text` の全体で先に決めた印の字にだけ、書体の `halt` を当てる。書体の `GPOS` に `chws` があれば、続けて
//! 組む範囲の中の組はそちらが詰める。
//!
//! 覚え（[`Shaper`]）は、書体の表・計画（多くて [`PLANS`] 個）・可変の送り・座標の番号・約物の分類・字形の箱・小型の大文字の描き方・`chws` の
//! ある・なし・`font-size-adjust` の寸法。どれも、覚えていてもいなくても答えは同じで、
//! 歩数も同じだけ引く。

mod adjust;
mod border;
mod place;
mod ways;
mod wish;

use super::aat::{self, DELETED, classed};
use super::arabic::{JoinForm, copies_form, join_forms, takes_joins, turned_forms};
use super::book::{StyleBook, StyleNumbers};
use super::buffer::{Glyph, GlyphBuffer, GlyphPos, HIDDEN, IGNORABLE, WIDE, ZWJ, ZWNJ, reversed};
use super::caps::CapsWay;
use super::input::{CapsVariant, FeatureValue, Seam, SpacingTrim, TextChar, TextInput, TextRange, TextStyle, single};
use super::item::{CapsQuery, TextItem, TextItems, WholeItem, synth_marks};
use super::lang::LangTags;
use super::normalize::{NormChar, Normalizer, Ways, norm_flags};
use super::ot::gdef::{Combining, MARK, MULTIPLIED};
use super::ot::gpos::{self, MarkWidths, Order};
use super::ot::plan::{Ask, FeatureRange, FontFeature, Plan, Side, VALUE_BITS};
use super::ot::{Layout, gsub};
use super::script::{ScriptTags, font_scripts, turns};
use super::shaped::{RunGlyph, RunStance, ShapedRun, ShapedText, glyph_flags, marks};
use super::space::{self, EM_PARTS, StandIn, stand_in};
use super::steps::{Steps, glyph_limit};
use super::trim::{Ink, PunctShapes, locl_script, trimmed};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::basic::Face;
use crate::font::fallback::{FontSelector, Memo};
use crate::font::outline::{Outlines, Scratch};
use crate::font::set::FontSet;
use crate::font::sfnt::Tag;
use crate::font::spec::FontSpec;
use crate::font::var::Variations;
use crate::font::vert::VertTables;
use crate::font::{CoordsNo, FaceNo, GlyphId};
use crate::geom::sbox::{Pen, add_stroke_bounds};
use crate::geom::{PathRef, Point, Rect};
use crate::mem::MVec;
use crate::unicode::{Break, Script, props};
use place::GlyphBox;
use ways::{FaceParts, FirstWay, MarkTime, ScriptWays, script_ways};
use wish::{CharForm, FeatureWays, Joins};

/// 覚える書体の表と計画の数（多ければ古いものから捨てる。答えは変わらない）。計画は 1 つで 1 MB ほどになりうる。
const FACES: usize = 4;
const PLANS: usize = 6;

/// 並びの、次の字から来た字形（結合の記号・ZWJ のつなぎの続き・国旗の 2 字目など。`trak` を足さない）の旗。
const INNER: u16 = 0x400;

/// 決まった数だけの、新しいものの覚え。
struct Recent<T, const N: usize> {
    rows: [Option<T>; N],
    next: usize,
}

impl<T, const N: usize> Recent<T, N> {
    fn new() -> Recent<T, N> {
        Recent { rows: core::array::from_fn(|_| None), next: 0 }
    }

    /// 全部を忘れる。
    fn clear(&mut self) {
        // 手間：決まった N 個
        self.rows.iter_mut().for_each(|r| *r = None);
        self.next = 0;
    }

    /// 入れて、その番号を返す（いちばん前に入れたものを捨てる）。
    fn remember(&mut self, x: T) -> usize {
        let at = self.next;
        if let Some(slot) = self.rows.get_mut(at) {
            *slot = Some(x);
        }
        self.next = at.checked_add(1).filter(|&n| n < N).unwrap_or(0);
        at
    }
}

/// 覚えた計画。
struct KnownPlan<'b> {
    face: FaceNo,
    coords: CoordsNo,
    script: Script,
    langs: LangTags,
    features: MVec<'b, FontFeature>,
    plan: Plan<'b>,
}

/// 可変の書体の、字形ごとの送りの覚え：座標の番号ごとに、字形の番号の上の 8 桁から頁を引く。
struct Advances<'b> {
    /// 頁の番号 ＋ 1（0 はまだない）
    dirs: MVec<'b, u32>,
    /// 送り ＋ 1（0 はまだない）
    pages: MVec<'b, u32>,
}

/// 頁の大きさ。
const PAGE: usize = 256;

/// 値の組の、主な書体（[`Shaper::main_font`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MainFont {
    pub(crate) face: FaceNo,
    pub(crate) coords: CoordsNo,
    /// 文字の大きさに掛ける倍率（`font-size-adjust`）
    pub(crate) scale: f64,
    /// `font-size-adjust` の計量の、1 em に対する値（計量がなければ 1）
    pub(crate) aspect: f64,
}

/// 組版が読み書きする、文書に 1 つの相手（渡す [`TextInput`] の置き場も、文書に 1 組）。
pub(crate) struct TextDocs<'r, 'a, 'b> {
    pub(crate) selector: &'r mut FontSelector<'a, 'b>,
    pub(crate) book: &'r mut StyleBook<'b>,
    pub(crate) variations: &'r mut Variations<'b>,
}

/// 組み手。文書に 1 つ作って使い回す。誤り（中止・上限）を返したら、そのあとは使わない。
pub(crate) struct Shaper<'a, 'b> {
    budget: &'b Budget<'b>,
    set: &'a FontSet,
    normalizer: Normalizer<'a, 'b>,
    faces: Recent<(FaceNo, FaceParts<'a>), FACES>,
    plans: Recent<KnownPlan<'b>, PLANS>,
    advances: Advances<'b>,
    boxes: Boxes<'b>,
    /// 終わりに使った書体の、縦の表
    vert: Option<(FaceNo, VertTables<'a>)>,
    caps: Memo<'b, CapsWay>,
    /// 書体の `feat` に小型の大文字があるか（書体ごと。文字の種類と `font-variant-caps` の値に依らない）
    small: Memo<'b, bool>,
    places: Memo<'b, CoordsNo>,
    puncts: Memo<'b, PunctShapes>,
    /// 書体の `GPOS` に `chws` があるか（書体と文字の種類ごと）
    chws: Memo<'b, bool>,
    /// `font-size-adjust` の、書体の寸法
    aspects: Memo<'b, f64>,
    room: Room<'b>,
    /// 区切りごとに覚えを捨てる（[`Shaper::forget_always`]）
    forgetful: bool,
}

/// 作業の置き場。
struct Room<'b> {
    norm: MVec<'b, NormChar>,
    asked: MVec<'b, FeatureValue>,
    features: MVec<'b, FontFeature>,
    ranges: MVec<'b, FeatureRange>,
    /// 組む前の字（もとの字の番号の順）の形と、`norm` の字ごとに当てる形
    joined: MVec<'b, JoinForm>,
    forms: MVec<'b, CharForm>,
}

/// 区切り 1 つの組み方。
#[derive(Clone, Copy)]
struct RunWay<'a, 'x> {
    no: FaceNo,
    parts: FaceParts<'a>,
    coords: CoordsNo,
    script: Script,
    scripts: ScriptTags,
    /// 合成の印（[`SYNTH`]）
    synth: u32,
    /// 書いた言語の札
    lang: &'x [u8],
    ways: ScriptWays,
    /// 位置の 1 段目
    first: FirstWay,
    /// 区切りの向きが右から左か：できた並びで、まとまりの番号が下がる
    rtl: bool,
    /// 右から左に組むか。字の並びを裏返した区切り（[`turns`]）では、区切りの向きと逆
    backward: bool,
    /// 書体が、略の印（U+070F）を語の上の線に伸ばす（`stch`）。線は描かないので（既知の差。ADR-261）、`stch` で分けた字形は、位置が決まったあとで
    /// 送りを 0 にして、描かない：線はほかの字の位置を変えない（`hb-shape` 15.2.0）
    hides_line: bool,
    /// `font-kerning: none` でない
    kern: bool,
    /// 送りとずれに掛ける数（1 か [`EM_PARTS`]）
    fine: i32,
    /// `trak` を足す書体か
    tracked: bool,
    /// 全角空白がこの字形（書体の半角空白）になったら、送りを 1 em にする（[`Shaper::wide_space`]）
    wide_space: Option<GlyphId>,
    /// `morx` に求める設定
    wanted: &'x [aat::feature::Wanted],
}

/// 組む区切り 1 つ。
#[derive(Clone, Copy)]
struct ItemRun<'x> {
    item: &'x TextItem,
    coords: CoordsNo,
    /// 出力に残す字
    keep: TextRange,
    /// 区切りの向きが右から左
    rtl: bool,
}

/// 区切りの向きが右から左か（区切りの中の段の偶奇は、どの字も同じ。[`TextChar::begins`]）。
fn runs_backward(input: &TextInput<'_>, item: &TextItem) -> bool {
    item.chars.of(input.chars).first().is_some_and(TextChar::backward)
}

/// 組む字の範囲と、出力に残すもとの字の範囲。
#[derive(Clone, Copy)]
struct RunPart {
    from: usize,
    to: usize,
    keep: TextRange,
}

impl<'a, 'b> Shaper<'a, 'b> {
    pub(crate) fn new(budget: &'b Budget<'b>, set: &'a FontSet) -> Shaper<'a, 'b> {
        Shaper {
            budget,
            set,
            normalizer: Normalizer::new(budget, set),
            faces: Recent::new(),
            plans: Recent::new(),
            advances: Advances { dirs: MVec::new(budget), pages: MVec::new(budget) },
            boxes: Boxes::new(budget),
            vert: None,
            caps: Memo::new(budget),
            small: Memo::new(budget),
            places: Memo::new(budget),
            puncts: Memo::new(budget),
            chws: Memo::new(budget),
            aspects: Memo::new(budget),
            room: Room {
                norm: MVec::new(budget),
                asked: MVec::new(budget),
                features: MVec::new(budget),
                ranges: MVec::new(budget),
                joined: MVec::new(budget),
                forms: MVec::new(budget),
            },
            forgetful: false,
        }
    }

    /// 覚えを使わない組み手にする（試しの口が、覚えの鍵に抜けがないことを照らす）。
    pub(crate) fn forget_always(&mut self) {
        self.forgetful = true;
    }

    /// 覚えを使わない組み手なら、覚えを空にする。
    fn refresh(&mut self) {
        if !self.forgetful {
            return;
        }
        let budget = self.budget;
        self.faces.clear();
        self.plans.clear();
        self.boxes = Boxes::new(budget);
        self.vert = None;
        self.advances = Advances { dirs: MVec::new(budget), pages: MVec::new(budget) };
        self.caps = Memo::new(budget);
        self.small = Memo::new(budget);
        self.places = Memo::new(budget);
        self.puncts = Memo::new(budget);
        self.chws = Memo::new(budget);
        self.aspects = Memo::new(budget);
    }

    /// `text` 1 つ分を組む。
    pub(crate) fn shape_text(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
    ) -> Result<ShapedText<'b>, Error> {
        let budget = self.budget;
        let mut out = ShapedText { runs: MVec::new(budget), glyphs: MVec::new(budget) };
        let TextDocs { selector, book, variations } = docs;
        let mut items = {
            let Shaper { faces, caps, small, set, forgetful, .. } = self;
            let mut way = |q: CapsQuery| {
                if *forgetful {
                    faces.clear();
                    *caps = Memo::new(budget);
                    *small = Memo::new(budget);
                }
                caps_way(budget, set, faces, (caps, small), q)
            };
            TextItems::new(budget, input, set, selector, book, &mut way)?
        };
        // 区切りごとの、値の組の番号と座標
        let mut coords: MVec<'b, CoordsNo> = MVec::with_capacity(budget, items.items.len())?;
        for item in items.items.as_slice() {
            budget.spend(cost::ITEM)?;
            let numbers = match input.style(item.style) {
                Some(style) => Some((style, book.numbers(input, selector, style)?)),
                None => None,
            };
            coords.push(match numbers {
                Some((style, numbers)) => {
                    self.item_coords((book, variations), input, (item.face, item.substitute), style, &numbers)?
                }
                None => CoordsNo(0),
            })?;
        }
        let keeps = self.settle_borders(docs, input, &mut items, coords.as_slice())?;
        let trims = self.trims(docs, input, &items, coords.as_slice())?;
        for ((item, &at), &keep) in items.items.as_slice().iter().zip(coords.as_slice()).zip(keeps.as_slice()) {
            let run = ItemRun { item, coords: at, keep, rtl: runs_backward(input, item) };
            self.shape_item(docs, input, &items, run, trims.as_slice(), &mut out)?;
        }
        Ok(out)
    }

    /// 書体を選ばずに、`input` の `whole` の字をひと続きに組む（組み手だけを照らす口が使う）。右から左なら、字形は見える順（左から）に並ぶ。
    pub(crate) fn shape_whole(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
        whole: WholeItem,
    ) -> Result<ShapedText<'b>, Error> {
        let budget = self.budget;
        let mut out = ShapedText { runs: MVec::new(budget), glyphs: MVec::new(budget) };
        let items = TextItems::whole_text(budget, input, self.set, whole)?;
        for item in items.items.as_slice() {
            budget.spend(cost::ITEM)?;
            let Some(style) = input.style(item.style) else { break };
            let numbers = docs.book.numbers(input, docs.selector, style)?;
            let coords =
                self.item_coords((docs.book, docs.variations), input, (item.face, item.substitute), style, &numbers)?;
            let run = ItemRun { item, coords, keep: item.chars, rtl: whole.rtl };
            self.shape_item(docs, input, &items, run, &[], &mut out)?;
        }
        Ok(out)
    }

    /// 書体の表（覚えになければ読む）。
    fn parts(&mut self, no: FaceNo) -> Result<Option<FaceParts<'a>>, Error> {
        face_parts(self.budget, self.set, &mut self.faces, no)
    }

    /// 区切りの可変の座標の番号。
    fn item_coords(
        &mut self,
        (book, variations): (&StyleBook<'b>, &mut Variations<'b>),
        input: &TextInput<'_>,
        (face, substitute): (FaceNo, bool),
        style: &TextStyle,
        numbers: &StyleNumbers,
    ) -> Result<CoordsNo, Error> {
        let Some(parts) = self.parts(face)? else { return Ok(CoordsNo(0)) };
        // 文字の大きさで変わるのは `opsz` の軸だけ
        let optical = style.optical && parts.optical;
        if !parts.varies {
            return Ok(CoordsNo(0));
        }
        let kinds = (style.posture as u32) << 2 | u32::from(optical) << 1 | u32::from(substitute);
        let [weight, stretch, angle, size] =
            [style.weight, style.stretch, style.angle, style.size].map(|n| (single(n) + 0.0).to_bits());
        let key = [face.0, numbers.axes, kinds, weight, stretch, angle, if optical { size } else { 0 }];
        if let Some(known) = self.places.get(&key)? {
            return Ok(known);
        }
        let spec = FontSpec { variations: book.axis_values(numbers), ..input.spec(style, numbers.fallback) };
        let no = variations.locate(face, parts.face, &spec, substitute)?;
        self.places.put(no)?;
        Ok(no)
    }

    /// 字ごとの、詰める約物の印。
    fn trims(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
        items: &TextItems<'b>,
        coords: &[CoordsNo],
    ) -> Result<MVec<'b, bool>, Error> {
        self.refresh();
        let budget = self.budget;
        let TextDocs { selector, book, variations } = docs;
        let mut rows: MVec<'b, PunctRow> = MVec::with_capacity(budget, items.items.len())?;
        for item in items.items.as_slice() {
            budget.spend(cost::OP_STEP)?;
            rows.push(punct_row(input, selector, book, item)?)?;
        }
        // 聞かれる字は前から後ろへ進むので、区切りも前から進める
        let mut at = 0usize;
        let mut known: Option<(usize, PunctShapes)> = None;
        trimmed(budget, input, book, |i| {
            let i = u32::try_from(i).unwrap_or(u32::MAX);
            while items.items.get(at).is_some_and(|item| item.chars.to <= i) {
                budget.spend(cost::OP_STEP)?;
                at = at.saturating_add(1);
            }
            if let Some((_, shapes)) = known.filter(|k| k.0 == at) {
                return Ok(shapes);
            }
            self.refresh();
            let found = match (items.items.get(at), coords.get(at), rows.get(at)) {
                (Some(item), Some(&coords), Some(row)) => self.punct_shapes(variations, item, coords, row)?,
                _ => PunctShapes::NONE,
            };
            known = Some((at, found));
            Ok(found)
        })
    }

    /// 区切りの書体の、約物の字形で決まる分類。
    fn punct_shapes(
        &mut self,
        variations: &mut Variations<'b>,
        item: &TextItem,
        coords: CoordsNo,
        row: &PunctRow,
    ) -> Result<PunctShapes, Error> {
        let budget = self.budget;
        let Some(parts) = self.parts(item.face)? else { return Ok(PunctShapes::NONE) };
        let synth = item.marks & SYNTH;
        // 言語の札でなく、そこから決まる `locl` の引き方を鍵にする（`ja-x-0`・`ja-x-1`… で測り直さない）
        let [len, a, b, c] = row.tags.key();
        let key = [item.face.0, coords.0, synth, row.script.number().into(), len, a, b, c];
        if let Some(known) = self.puncts.get(&key)? {
            return Ok(known);
        }
        let locl = FontFeature {
            tag: Tag(*b"locl"),
            value: 1,
            stage: 0,
            ranged: false,
            keep_zwj: false,
            keep_zwnj: false,
            within: false,
        };
        self.room.features.clear();
        self.room.features.push(locl)?;
        let plan = self.plan(variations, (item.face, &parts), coords, row.script, row.tags)?;
        let outlines = Outlines::open(budget, parts.face)?;
        let Shaper { plans, advances, boxes, .. } = self;
        let plan = plans.rows.get(plan).and_then(|p| p.as_ref()).map(|p| &p.plan);
        let shapes = PunctShapes::new(|c| {
            let Some(id) = parts.face.glyph(budget, c)? else { return Ok(None) };
            let mut glyph = Glyph::new(id, 0);
            parts.layout.classify(budget, &mut glyph, Combining::No)?;
            let mut buffer = GlyphBuffer::new(budget, glyph_limit(1));
            buffer.push(glyph)?;
            if let Some(plan) = plan {
                gsub::substitute(budget, &mut Steps::new(1), &parts.layout, plan, &[], &mut buffer)?;
            }
            let id = buffer.glyphs().first().map_or(id, |g| g.id);
            let advance = advances.advance_at(budget, variations, &parts, coords, id)?;
            let drawn = match &outlines {
                Some(o) => Some(boxes.trace_box(budget, variations, (parts.face, o), (coords, synth), id)?),
                None => None,
            };
            let ink = drawn.filter(|b| !b.is_empty()).map_or((0.0, 0.0), |b| (b.x0, b.x1));
            // 1 em の座標から、書体の単位の `INK_PARTS` 分の 1 へ（差分の端数も残す）
            let scale = f64::from(parts.face.record().upem) * f64::from(INK_PARTS);
            let whole = |x: f64| (x * scale + 0.5).floor() as i32;
            Ok(Some(Ink { left: whole(ink.0), right: whole(ink.1), advance: advance.saturating_mul(INK_PARTS) }))
        })?;
        self.puncts.put(shapes)?;
        Ok(shapes)
    }

    /// `room.features` の組の計画の番号（覚えになければ作る）。
    fn plan(
        &mut self,
        variations: &Variations<'b>,
        (no, parts): (FaceNo, &FaceParts<'a>),
        coords: CoordsNo,
        script: Script,
        langs: LangTags,
    ) -> Result<usize, Error> {
        let budget = self.budget;
        let wanted = self.room.features.as_slice();
        for (k, row) in self.plans.rows.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            let Some(p) = row else { continue };
            if (p.face, p.coords, p.script, p.langs) == (no, coords, script, langs) && p.features.len() == wanted.len()
            {
                budget.spend(cost::OP_STEP.saturating_mul(wanted.len().min(MOST_SEEN) as u64))?;
                if same_features(budget, p.features.as_slice(), wanted)? {
                    return Ok(k);
                }
            }
        }
        let mut features = MVec::with_capacity(budget, wanted.len())?;
        features.append_slice(wanted)?;
        let scripts = font_scripts(script);
        let ask = Ask {
            scripts: scripts.as_slice(),
            langs: langs.as_slice(),
            features: wanted,
            coords: variations.coords(coords),
        };
        let plan = Plan::new(budget, &parts.layout, &ask)?;
        Ok(self.plans.remember(KnownPlan { face: no, coords, script, langs, features, plan }))
    }

    /// `room.norm` の字ごとに当てる形（[`wish::ranged_features`]）を `room.forms` に入れる（どれも要らなければ空）。
    ///
    /// 形は、正規化の前の字の並びで決めて、もとの字の番号で写す（[`join_forms`]）。分けて出た記号には付けない。
    fn char_forms(
        &mut self,
        input: &TextInput<'_>,
        item: &TextItem,
        (ways, turned): (FeatureWays, bool),
    ) -> Result<(), Error> {
        let Shaper { budget, room, normalizer, .. } = self;
        let budget = *budget;
        room.forms.clear();
        room.joined.clear();
        let joins = !ways.joining_tags().is_empty();
        if !(joins || ways.rtl) {
            return Ok(());
        }
        // 隣のまとまりの字も入れた範囲
        let mut range = TextRange { from: u32::MAX, to: 0 };
        for n in room.norm.as_slice() {
            budget.spend(1)?;
            range = TextRange { from: range.from.min(n.source), to: range.to.max(n.source.saturating_add(1)) };
        }
        if joins && range.from < range.to {
            let selectors = item.script.tag() == *b"Mong";
            let read = |c: &TextChar| (c.c, c.placed || c.seam == Seam::Joining);
            if turned {
                turned_forms(budget, input.chars, range, read, selectors, &mut room.joined)?;
            } else {
                join_forms(budget, input.chars, range, read, selectors, &mut room.joined)?;
            }
        }
        for n in room.norm.as_slice() {
            budget.spend(cost::SHAPE_CHAR)?;
            let mark = props(n.c).category().is_mark() && !copies_form(n.c);
            let at = usize::try_from(n.source.saturating_sub(range.from)).ok().filter(|_| !mark);
            let form = at.and_then(|k| room.joined.get(k)).copied().unwrap_or(JoinForm::Unjoined);
            let plain = usize::try_from(n.source).ok().and_then(|k| input.chars.get(k)).filter(|_| ways.rtl);
            let asks_mirror = match plain {
                Some(c) => normalizer.mirrored(c.c)?.is_none(),
                None => false,
            };
            room.forms.push(CharForm { form, asks_mirror })?;
        }
        Ok(())
    }

    /// 区切り 1 つを組んで、字 `keep` の字形を `out` の後ろに足す。
    fn shape_item(
        &mut self,
        docs: &mut TextDocs<'_, 'a, 'b>,
        input: &TextInput<'_>,
        items: &TextItems<'b>,
        ItemRun { item, coords, keep, rtl }: ItemRun<'_>,
        trims: &[bool],
        out: &mut ShapedText<'b>,
    ) -> Result<(), Error> {
        let budget = self.budget;
        if keep.from >= keep.to {
            return Ok(());
        }
        self.refresh();
        let (Some(style), Some(parts)) = (input.style(item.style), self.parts(item.face)?) else { return Ok(()) };
        let numbers = docs.book.numbers(input, docs.selector, style)?;
        let row = punct_row(input, docs.selector, docs.book, item)?;
        let scripts = font_scripts(item.script);
        let chosen = parts.layout.chosen_script(budget, Side::Gsub, scripts.as_slice())?;
        let stands = item.marks & marks::UPRIGHT != 0 && self.has_form(&parts, scripts, item.marks)?;
        let chws = style.trim != SpacingTrim::SpaceAll && !docs.book.widths(input, style)?.half;
        let settings = docs.book.settings(&numbers);
        wish::asked_features(budget, settings, style, item.caps, chws, &mut self.room.asked)?;
        if stands {
            for (tag, value) in [(*b"vert", 1), (*b"kern", 0)] {
                self.room.asked.push(FeatureValue { tag: Tag(tag), value })?;
            }
        }
        // ヘブライ文字だけは、`GPOS` にその組がなければ当てない（[`FaceParts::first`]。`morx` で置き換える書体では、ほかの文字と同じ）。`mark` を
        // 当てなければ、合成済みの字に合わせる
        let own_tags = (scripts.as_slice(), row.tags.as_slice());
        let (mut gpos, mut attaches) = (true, true);
        if item.script.tag() == *b"Hebr" && parts.morx.is_none() {
            // `GPOS` に `hebr` の組があれば、`mark` は `GSUB` にあってもよい（`hb-shape` 15.2.0）。書いた値は、8 桁に切る前の 0 だけが
            // 「当てない」
            let (mut places, mut subs) = ([false], [false]);
            parts.layout.find_features(budget, Side::Gpos, own_tags, &[Tag(*b"mark")], &mut places)?;
            parts.layout.find_features(budget, Side::Gsub, own_tags, &[Tag(*b"mark")], &mut subs)?;
            gpos = parts.layout.chosen_script(budget, Side::Gpos, scripts.as_slice())? == Some(Tag(*b"hebr"));
            let asked = wish::last_value(budget, self.room.asked.as_slice(), Tag(*b"mark"))?;
            attaches = gpos && (places == [true] || subs == [true]) && asked != Some(0);
        }
        let (mut joins, mut hides_line) = (Joins::None, false);
        if parts.morx.is_none() && takes_joins(item.script, chosen) {
            joins = if matches!(&item.script.tag(), b"Arab" | b"Syrc") {
                let (mut subs, mut places) = ([false; 2], [false]);
                parts.layout.find_features(budget, Side::Gsub, own_tags, &[Tag(*b"rclt"), Tag(*b"stch")], &mut subs)?;
                parts.layout.find_features(budget, Side::Gpos, own_tags, &[Tag(*b"rclt")], &mut places)?;
                let rclt = subs[0] || places[0];
                hides_line = subs[1];
                Joins::Arabic { syriac: item.script.tag() == *b"Syrc", rclt }
            } else {
                Joins::Clustered { joined: true, split: true }
            };
        } else if parts.morx.is_none() && wish::takes_stages(item.script, chosen) {
            joins = Joins::Clustered { joined: false, split: item.script.tag() != *b"Tfng" };
        }
        let features = FeatureWays { rtl, joins };
        // 向きが文字の種類の本来の向きと逆なら、字の並びを裏返して、本来の向きで組む。裏返すのはここだけ
        let turned = turns(budget, item.script, rtl, item.chars.of(input.chars), |c| c.c)?;
        self.room.norm.clear();
        let plain_script = chosen == Some(Tag(*b"DFLT"));
        let ways = Ways { aat: parts.morx.is_some(), thai: parts.thai, rtl, plain_script, attaches };
        // 隣のまとまりの字の数は、番号が `item.chars` の外かで見分けるので使わない
        let _ = items.normalize(input, item, (ways, turned), &mut self.normalizer, &mut self.room.norm)?;
        self.char_forms(input, item, (features, turned))?;

        let upem = parts.face.record().upem;
        let (mut fine, mut spaced) = (false, false);
        for n in self.room.norm.as_slice() {
            budget.spend(cost::SHAPE_CHAR)?;
            fine |= stand_in_of(n).is_some_and(|s| space::is_fine(s.width));
            spaced |= n.c == WIDE_SPACE;
        }
        let wide_space =
            if spaced { self.wide_space(numbers.font(input, docs.selector, style)?.main, item.face)? } else { None };
        let kern = wish::last_value(budget, self.room.asked.as_slice(), Tag(*b"kern"))?;
        let kern = kern.is_none_or(|v| v & VALUE_BITS != 0);
        let wanted = match parts.morx {
            // `wanted` は後のものを残すが、Chrome 159 は、`morx` では先に求めたものを残す（`hb-shape` 15.2.0 は後のもの）
            Some(_) => {
                let asked = self.room.asked.as_slice().iter().rev().map(|f| (f.tag.0, f.value));
                aat::feature::wanted(budget, asked, parts.feat)?
            }
            None => MVec::new(budget),
        };
        let way = RunWay {
            no: item.face,
            parts,
            coords,
            script: item.script,
            scripts,
            synth: item.marks & SYNTH,
            lang: input.lang(style),
            ways: script_ways(item.script, chosen),
            first: parts.first(gpos),
            rtl,
            backward: rtl != turned,
            hides_line,
            kern,
            fine: if fine { EM_PARTS } else { 1 },
            tracked: parts.trak.is_some(),
            wide_space,
            wanted: wanted.as_slice(),
        };
        // 詰める字。書体の `GPOS` に `chws` があれば、範囲の中の組はそちらに任せて、端の字だけに `halt` を当てる
        let own = self.puncts_in(docs.variations, item, coords, &row, trims, &way)?;
        self.room.ranges.clear();
        let Room { norm, asked, ranges, features: wanted, forms, .. } = &mut self.room;
        let forms = (forms.as_slice(), way.backward);
        wish::ranged_features(budget, item, norm.as_slice(), trims, own, forms, ranges)?;
        wish::plan_features(budget, features, asked.as_slice(), ranges.as_slice(), wanted)?;
        let plan = self.plan(docs.variations, (item.face, &parts), coords, item.script, row.tags)?;
        if let Some(p) = self.plans.rows.get(plan).and_then(|p| p.as_ref()) {
            wish::settle_ranges(budget, &p.plan, self.room.asked.as_slice(), self.room.ranges.as_mut_slice())?;
        }

        let glyphs_from = out.glyphs.len();
        let mut found = item.marks | if docs.book.cuts(&numbers) { marks::CAPPED } else { 0 };
        let len = self.room.norm.len();
        let each = if item.single { 1 } else { len.max(1) };
        let mut done = 0usize;
        let mut tracks = 0u32;
        while done < len {
            let next = done.saturating_add(each).min(len);
            // 右から左では、終わりの字から（見える順）
            let (from, to) =
                if way.backward { (len.saturating_sub(next), len.saturating_sub(done)) } else { (done, next) };
            let part = RunPart { from, to, keep };
            found |= self.shape_part(docs.variations, &way, plan, part, &mut tracks, &mut out.glyphs)?;
            done = next;
        }
        // 並びの頭の字の字形がなければ（書体が消した字・大文字にすると落ちる印）、そのまとまりは次の字形に移す
        let head = keep.from.max(item.chars.from);
        let rest = out.glyphs.as_mut_slice().get_mut(glyphs_from..).unwrap_or(&mut []);
        let first = if way.rtl { rest.last() } else { rest.first() };
        if let Some(first) = first.map(|g| g.cluster).filter(|&c| c > head) {
            for k in 0..rest.len() {
                budget.spend(1)?;
                let k = if way.rtl { rest.len().saturating_sub(k).saturating_sub(1) } else { k };
                let Some(g) = rest.get_mut(k) else { break };
                if g.cluster != first {
                    break;
                }
                g.cluster = head;
            }
        }
        if stands {
            let rest = out.glyphs.as_mut_slice().get_mut(glyphs_from..).unwrap_or(&mut []);
            self.stand_up(docs.variations, &way, rest)?;
        } else {
            found &= !marks::UPRIGHT;
        }
        let place = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let track = parts.trak.map_or(0.0, |d| aat::trak::tracking(d, Some(style.size)));
        // 縮めた大文字は `font-size-adjust` を見ない
        let small = item.marks & marks::SMALL != 0;
        let scale = if small { SMALL_SCALE } else { self.size_scale(docs, input, (item, coords), style)? };
        // 書体の境をまたぐ合字で頭が動くと、初めの字の値の組は、区切りのものと番号だけが違うことがある
        let first = usize::try_from(keep.from).ok().and_then(|k| input.chars.get(k));
        out.runs.push(ShapedRun {
            chars: keep,
            glyphs: TextRange { from: place(glyphs_from)?, to: place(out.glyphs.len())? },
            face: item.face,
            coords,
            style: first.map_or(item.style, |c| c.style),
            marks: found,
            em: u32::from(upem).saturating_mul(way.fine.unsigned_abs()),
            stance: RunStance::Flat,
            pad: [0; 3],
            scale,
            track: track * f64::from(way.fine),
        })
    }

    /// 縦書きで立てる区切りか：縦書きの字形の要る字なら、書体に `vert` があるときだけ。
    fn has_form(&self, parts: &FaceParts<'a>, scripts: ScriptTags, found: u32) -> Result<bool, Error> {
        if found & marks::NEEDS_FORM == 0 || parts.morx.is_some() {
            return Ok(true);
        }
        let mut has = [false];
        let own = (scripts.as_slice(), &[][..]);
        parts.layout.find_features(self.budget, Side::Gsub, own, &[Tag(*b"vert")], &mut has)?;
        Ok(has == [true])
    }

    /// 立てる区切りの字形の、送りとずれを、下へ進む向きに直す（`x` は下、`y` は右が正）：まとまりごとに、横の送りの真ん中を基準線に置き、縦の送りで
    /// 進む。
    #[inline(never)]
    fn stand_up(
        &mut self,
        variations: &mut Variations<'b>,
        way: &RunWay<'a, '_>,
        glyphs: &mut [RunGlyph],
    ) -> Result<(), Error> {
        let budget = self.budget;
        let face = way.parts.face;
        let tables = match self.vert.filter(|v| v.0 == way.no) {
            Some((_, known)) => known,
            None => {
                let new = VertTables::open(budget, face)?;
                self.vert = Some((way.no, new));
                new
            }
        };
        let upem = f64::from(face.record().upem);
        let heights = variations.heights(face, way.coords);
        let heights = (f64::from(heights.ascent), f64::from(heights.descent));
        let mut rest = glyphs;
        while let Some(first) = rest.first().copied() {
            let mut count = 0usize;
            let mut wide = 0i64;
            for g in rest.iter().take_while(|g| g.cluster == first.cluster) {
                budget.spend(cost::OP_STEP)?;
                count = count.saturating_add(1);
                wide = wide.saturating_add(g.pos.x_advance.into());
            }
            let (own, tail) = rest.split_at_mut_checked(count).unwrap_or((&mut [], &mut []));
            rest = tail;
            let mut place = (0.0, 0.0);
            if first.flags & glyph_flags::BLANK == 0
                && let Some(v) = tables.glyph(budget, first.id)?
            {
                let ink = self.boxes.box_at(
                    budget,
                    (variations, &mut self.advances),
                    &way.parts,
                    (way.no, way.coords, way.synth),
                    first.id,
                )?;
                let top = ink.map_or(0.0, |b| f64::from(b.top) / upem);
                place = tables.place(v, upem, heights, &Rect { x0: 0.0, y0: top - 1.0, x1: 1.0, y1: top });
            }
            let units = |v: f64| (v * f64::from(way.fine) + 0.5).floor() as i32;
            let (advance, origin) = (units(place.0), units(place.1));
            let half = i32::try_from(wide.checked_div(2).unwrap_or(0)).unwrap_or(0);
            let mut pen = 0i32;
            for g in own.iter_mut() {
                budget.spend(cost::OP_STEP)?;
                let x = pen.saturating_add(g.pos.x_offset);
                pen = pen.saturating_add(g.pos.x_advance);
                g.pos = GlyphPos {
                    x_offset: origin.saturating_sub(g.pos.y_offset),
                    y_offset: x.saturating_sub(half),
                    ..GlyphPos::default()
                };
            }
            if let Some(last) = own.last_mut() {
                last.pos.x_advance = advance;
            }
        }
        Ok(())
    }

    /// 主な書体でない書体で組む全角空白の、詰まった形とみる字形（書体の半角空白）。主な書体なら `None`。
    ///
    /// Chrome 159 は、`proportional-width` などで半角空白の字形に替わった全角空白を、書体が持たないとみて、並びの次の書体・システムの書体の順に
    /// 描き直し、どれも同じなら主な書体に戻る。主な書体が全角空白を持たなければ、幅は 1 em になる。次の書体は探さず、いつも 1 em にする。
    fn wide_space(&mut self, main: FaceNo, own: FaceNo) -> Result<Option<GlyphId>, Error> {
        match self.parts(own)?.filter(|_| main != own) {
            Some(parts) => parts.face.glyph(self.budget, ' '),
            None => Ok(None),
        }
    }

    /// 書体の `GPOS` に `chws` があれば、区切りの約物の分類（端の字を見分けるのに使う）。
    fn puncts_in(
        &mut self,
        variations: &mut Variations<'b>,
        item: &TextItem,
        coords: CoordsNo,
        row: &PunctRow,
        trims: &[bool],
        way: &RunWay<'a, '_>,
    ) -> Result<Option<PunctShapes>, Error> {
        let budget = self.budget;
        let mut any = false;
        for &t in item.chars.of(trims) {
            budget.spend(1)?;
            any |= t;
        }
        if !any || way.first != FirstWay::Gpos {
            return Ok(None);
        }
        let has = match self.chws.get(&[item.face.0, u32::from(way.script.number())])? {
            Some(known) => known,
            None => {
                let mut found = [false];
                let wanted = [Tag(*b"chws")];
                way.parts.layout.find_features(
                    budget,
                    Side::Gpos,
                    (way.scripts.as_slice(), &[]),
                    &wanted,
                    &mut found,
                )?;
                let [has] = found;
                self.chws.put(has)?;
                has
            }
        };
        if has { self.punct_shapes(variations, item, coords, row).map(Some) } else { Ok(None) }
    }

    /// `room.norm` の `part` の字をひと続きに組み、残す字形を `out` の後ろに足す。返すのは、足す区切りの印。
    fn shape_part(
        &mut self,
        variations: &mut Variations<'b>,
        way: &RunWay<'a, '_>,
        plan: usize,
        part: RunPart,
        tracks: &mut u32,
        out: &mut MVec<'b, RunGlyph>,
    ) -> Result<u32, Error> {
        let Shaper { budget, plans, advances, boxes, room, .. } = self;
        let budget = *budget;
        let Some(plan) = plans.rows.get(plan).and_then(|p| p.as_ref()).map(|p| &p.plan) else { return Ok(0) };
        let norm = room.norm.as_slice().get(part.from..part.to).unwrap_or(&[]);
        let chars = norm.len() as u64;
        let mut steps = Steps::new(chars);
        steps.take_remembered(plan.steps());
        let mut buffer = GlyphBuffer::new(budget, glyph_limit(chars));
        put_glyphs(budget, &way.parts.layout, norm, part.from, &mut buffer)?;

        // 置き換え
        let (first, backward) = (way.first, way.backward);
        if let Some(morx) = way.parts.morx {
            let asked = aat::feature::Asked { wanted: way.wanted, lang: way.lang, ltag: way.parts.ltag, rtl: backward };
            let count = way.parts.face.record().glyphs;
            // 途中でやめたか（偽）は、下の `capped` で見る
            aat::morx::substitute(morx, count, &asked, &mut buffer, &mut steps, budget)?;
            // 字形の分類は、置き換えたあとの字形で付け直す（消した字形は、消える前の字形で）
            for k in 0..buffer.rest() {
                let Some(g) = buffer.ahead_mut(k) else { break };
                let mut seen = Glyph { id: classed(g), ..*g };
                way.parts.layout.classify(budget, &mut seen, combining_of(g.flags))?;
                g.flags = seen.flags;
            }
            // 分類を引く番号の写しは、ここで空になる（残すと、GPOS が合字の結びと読む）
            if first == FirstWay::Gpos {
                aat::finish(&mut buffer, &mut MVec::new(budget))?;
            }
        } else {
            gsub::substitute(budget, &mut steps, &way.parts.layout, plan, room.ranges.as_slice(), &mut buffer)?;
        }

        // 送り
        let glyphs = buffer.glyphs();
        let mut pos: MVec<'b, GlyphPos> = MVec::with_capacity(budget, glyphs.len())?;
        // 送りの、書体の単位に入らない端数（1 em を `EM_PARTS` 倍に分けた単位）と、`trak` を足すか
        let mut extra: MVec<'b, i32> = MVec::with_capacity(budget, glyphs.len())?;
        let mut owns: MVec<'b, i32> = MVec::with_capacity(budget, glyphs.len())?;
        for (k, g) in glyphs.iter().enumerate() {
            budget.spend(cost::OP_STEP)?;
            let (advance, rest) = if g.id == DELETED {
                (0, 0)
            } else {
                let own = advances.advance_at(budget, variations, &way.parts, way.coords, g.id)?;
                let char_of = usize::try_from(g.source).ok().and_then(|k| room.norm.get(k));
                // 消した字形の続きに挿した字形は、もとの字が幅の空白でも、代わりの送りにしない（取り除くが、後ろの記号や、`kerx` で結ばれた
                // 字形を戻す幅に入る）
                let lent = g.lig.parts == 0 && !way.parts.removes(g);
                match char_of.and_then(stand_in_of).filter(|_| lent) {
                    Some(s) => {
                        let upem = way.parts.face.record().upem;
                        let whole = space::advance(s.width, upem, own, |c| {
                            let Some(id) = way.parts.face.glyph(budget, c)? else { return Ok(None) };
                            advances.advance_at(budget, variations, &way.parts, way.coords, id).map(Some)
                        })?;
                        let units = whole.checked_div(i64::from(EM_PARTS)).unwrap_or(0);
                        let rest = whole.saturating_sub(units.saturating_mul(i64::from(EM_PARTS)));
                        (i32::try_from(units).unwrap_or(i32::MAX), i32::try_from(rest).unwrap_or(0))
                    }
                    None => (own, 0),
                }
            };
            pos.push(GlyphPos { x_advance: advance, ..GlyphPos::default() })?;
            extra.push(rest)?;
            // 消した字形は送りがないので、`trak` の回数にも入らない（`hb-shape` は、結ばれた字形を戻す和にだけ 1 と数え、相手から離す）
            let takes = !way.parts.removes(g) && (k == 0 || g.flags & INNER == 0) && g.flags & IGNORABLE == 0;
            owns.push((way.tracked && takes).into())?;
        }

        // 位置。右から左は、`GPOS` のあと・`kern` と `kerx` の前に、見える順に裏返す（[`gpos`] の頭の注）
        let order = Order::of(backward, true);
        let glyphs;
        let roots = if first == FirstWay::Kerx || (first == FirstWay::Nothing && way.parts.apple_kern.is_some()) {
            if backward {
                turn(budget, &mut buffer, &mut pos, [&mut extra, &mut owns])?;
            }
            glyphs = buffer.glyphs();
            let (owns_out, extra_out) = (owns.as_mut_slice(), extra.as_mut_slice());
            let mut placing = aat::Placing {
                glyphs,
                pos: pos.as_mut_slice(),
                links: aat::Links::new(budget),
                kern: way.kern,
                pairs_only: false,
                skip: IGNORABLE | MARK,
                count: way.parts.face.record().glyphs,
            };
            if first == FirstWay::Kerx {
                let kerx = way.parts.kerx.unwrap_or(&[]);
                aat::kerx::apply_kerx(kerx, way.parts.ankr, &mut placing, &mut steps, budget)?;
            } else if let Some(d) = way.parts.apple_kern.filter(|_| way.ways.kern) {
                aat::kern::apply_kern(d, &mut placing, &mut steps, budget)?;
            }
            let links = placing.links;
            if let Some((widths, pull)) = way.zeroed(first, false) {
                gpos::drop_marks(budget, glyphs, pos.as_mut_slice(), widths, pull, order, |k| {
                    forget(owns_out, extra_out, pull && !backward, k)
                })?;
            }
            gpos::drop_ignored(budget, glyphs, pos.as_mut_slice())?;
            links.settle(pos.as_mut_slice())?
        } else {
            let mut placing = gpos::Placing::new(budget, buffer.glyphs(), pos.as_mut_slice(), backward)?;
            let gpos_on = first == FirstWay::Gpos;
            let gpos_kern = gpos_on && plan.has(budget, Side::Gpos, Tag(*b"kern"))?;
            let zeroed = way.zeroed(first, gpos_kern && way.kern);
            let early = way.ways.marks == MarkTime::Before;
            if let Some((widths, pull)) = zeroed.filter(|_| early) {
                let (glyphs, pos) = placing.parts();
                let (owns, extra) = (owns.as_mut_slice(), extra.as_mut_slice());
                gpos::drop_marks(budget, glyphs, pos, widths, pull, Order::of(backward, false), |k| {
                    forget(owns, extra, pull && !backward, k)
                })?;
            }
            if gpos_on {
                placing.place(budget, &mut steps, &way.parts.layout, plan, room.ranges.as_slice())?;
            }
            if backward {
                let mut links = placing.pause();
                links.reverse(budget)?;
                turn(budget, &mut buffer, &mut pos, [&mut extra, &mut owns])?;
                placing = gpos::Placing::resume(budget, buffer.glyphs(), pos.as_mut_slice(), true, links);
            }
            glyphs = buffer.glyphs();
            // 2 段目
            if !gpos_kern {
                let pairs = way.parts.kerx.is_some() || way.parts.apple_kern.is_some();
                if gpos_on && pairs {
                    let (glyphs, pos) = placing.parts();
                    let mut second = aat::Placing {
                        glyphs,
                        pos,
                        links: aat::Links::new(budget),
                        kern: way.kern,
                        pairs_only: true,
                        skip: IGNORABLE | MARK,
                        count: way.parts.face.record().glyphs,
                    };
                    if let Some(d) = way.parts.kerx {
                        aat::kerx::apply_kerx(d, way.parts.ankr, &mut second, &mut steps, budget)?;
                    } else if let Some(d) = way.parts.apple_kern.filter(|_| way.ways.kern) {
                        aat::kern::apply_kern(d, &mut second, &mut steps, budget)?;
                    }
                } else if way.ways.kern {
                    placing.kern(budget, &mut steps, &way.parts.layout, plan, room.ranges.as_slice(), gpos_on)?;
                }
            }
            if let Some((widths, pull)) = zeroed.filter(|_| !early) {
                let (glyphs, pos) = placing.parts();
                let (owns, extra) = (owns.as_mut_slice(), extra.as_mut_slice());
                gpos::drop_marks(budget, glyphs, pos, widths, pull, order, |k| {
                    forget(owns, extra, pull && !backward, k)
                })?;
            }
            placing.drop_hidden(budget)?;
            placing.finish(budget)?
        };
        // 位置を決める表がなければ、結合の記号を箱から置く
        let roots = if way.ways.by_char && !way.parts.places_marks(first, way.ways) {
            // 送りを 0 にするとき左へずらすのは、`RunWay::zeroed` と同じ
            let pull = way.parts.morx.is_none() && !backward;
            let gap = i32::from(way.parts.face.record().upem).checked_div(16).unwrap_or(0);
            let class = |g: &Glyph| {
                let k = usize::try_from(g.source).ok().and_then(|k| room.norm.get(k));
                (!way.parts.removes(g)).then(|| k.map_or(0, |n| props(n.c).ccc()))
            };
            place::set_marks(budget, glyphs, pos.as_mut_slice(), (gap, pull, [backward, way.rtl]), class, |id| {
                boxes.box_at(budget, (variations, advances), &way.parts, (way.no, way.coords, way.synth), id)
            })?
        } else {
            roots
        };
        if let Some(space) = way.wide_space {
            for (g, p) in glyphs.iter().zip(pos.as_mut_slice()) {
                budget.spend(cost::OP_STEP)?;
                let char_of = usize::try_from(g.source).ok().and_then(|k| room.norm.get(k));
                if g.id == space && char_of.is_some_and(|n| n.c == WIDE_SPACE) {
                    *p = GlyphPos { x_advance: way.parts.face.record().upem.into(), ..GlyphPos::default() };
                }
            }
        }
        if way.hides_line {
            // 線の字形は幅を持たないので、`trak` も数えない
            let (owns, extra) = (owns.as_mut_slice(), extra.as_mut_slice());
            for (k, (g, p)) in glyphs.iter().zip(pos.as_mut_slice()).enumerate() {
                budget.spend(1)?;
                if is_line(g, room.norm.as_slice()) {
                    p.x_advance = 0;
                    forget(owns, extra, false, k);
                }
            }
        }
        // 組み手が途中で止まるのは、持ち分を使い切ったときと、字形の数の頭打ちだけ。`morx` で置き換える書体では、置き換えの計画は使わないが、位置の
        // 計画と同じ 1 つなので、頭打ちは分けずに見る
        let capped = steps.exhausted() || buffer.capped() || plan.complex();
        let done = Placed {
            parts: &way.parts,
            glyphs,
            pos: pos.as_slice(),
            roots: roots.as_slice(),
            extra: extra.as_slice(),
            owns: owns.as_slice(),
            hides_line: way.hides_line,
            falls: way.rtl,
        };
        done.write(budget, room.norm.as_slice(), way.fine, part.keep, tracks, out)?;
        Ok(if capped { marks::CAPPED } else { 0 })
    }
}

/// 略の印（U+070F）を分けた、線の字形か（[`RunWay::hides_line`]）。
fn is_line(g: &Glyph, norm: &[NormChar]) -> bool {
    g.flags & MULTIPLIED != 0
        && usize::try_from(g.source).ok().and_then(|k| norm.get(k)).is_some_and(|n| n.c == '\u{70f}')
}

/// 字形の並びと、それと同じ数の並び（位置・送りの端数・`trak` の回数）を、一緒に裏返す。
fn turn(
    budget: &Budget<'_>,
    buffer: &mut GlyphBuffer<'_>,
    pos: &mut MVec<'_, GlyphPos>,
    more: [&mut MVec<'_, i32>; 2],
) -> Result<(), Error> {
    buffer.reverse()?;
    reversed(pos.as_mut_slice(), budget)?;
    // 手間：2 つ（中で払う）
    for list in more {
        reversed(list.as_mut_slice(), budget)?;
    }
    Ok(())
}

/// 全角空白。
const WIDE_SPACE: char = '\u{3000}';

/// 縮めた大文字の倍率（Chrome 159）。
const SMALL_SCALE: f64 = 0.7;

/// 墨の箱を測る細かさ。
const INK_PARTS: i32 = 256;

/// 輪郭に掛ける合成の印。
const SYNTH: u32 = marks::EMBOLDEN | marks::SLANT;

/// 斜体の合成の傾き（縦 1 に対する横のずれ。Chrome 159）。
const SLANT: f64 = 0.25;

/// 太字の合成を、箱を測るときに太らせる線：太さ 1/32 em（1 em の座標）で、角はとがらせる。描くときの太さは、文字の大きさで変わる（L）。
const EMBOLDENING: Pen = Pen { half: 1.0 / 64.0, cap: 0, join: 0, miter_limit: 4.0 };

/// 箱の端が整数かを見る余裕（書体の単位）。
const SLACK: f64 = 1.0 / 1024.0;

/// 同じ組かを比べるとき、先にまとめて払う数の上限。
const MOST_SEEN: usize = 64;

/// 約物の分類と計画に要る、値の組の言語。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct PunctRow {
    /// 約物の `locl` を引く文字の種類
    script: Script,
    tags: LangTags,
}

impl crate::mem::Plain for PunctRow {}

fn punct_row(
    input: &TextInput<'_>,
    selector: &mut FontSelector<'_, '_>,
    book: &mut StyleBook<'_>,
    item: &TextItem,
) -> Result<PunctRow, Error> {
    let Some(style) = input.style(item.style) else {
        return Ok(PunctRow { script: Script::KANA, tags: LangTags::NONE });
    };
    let n = book.numbers(input, selector, style)?;
    Ok(PunctRow { script: locl_script(input.lang(style), n.fallback), tags: n.tags })
}

/// 書体の表（覚えになければ読む）。
fn face_parts<'a>(
    budget: &Budget<'_>,
    set: &'a FontSet,
    faces: &mut Recent<(FaceNo, FaceParts<'a>), FACES>,
    no: FaceNo,
) -> Result<Option<FaceParts<'a>>, Error> {
    budget.spend(cost::OP_STEP)?;
    if let Some((_, parts)) = faces.rows.iter().flatten().find(|f| f.0 == no) {
        return Ok(Some(*parts));
    }
    let Some(face) = set.face(no) else { return Ok(None) };
    let layout = Layout::for_face(&face, budget)?;
    let thai = layout.chosen_script(budget, Side::Gsub, &[Tag(*b"thai")])? == Some(Tag(*b"thai"));
    let parts = FaceParts::new(budget, face, layout, thai)?;
    faces.remember((no, parts));
    Ok(Some(parts))
}

/// 書体が `font-variant-caps` の値をどう描くか（[`CapsQuery`] の決まり）。
fn caps_way<'a, 'b>(
    budget: &'b Budget<'b>,
    set: &'a FontSet,
    faces: &mut Recent<(FaceNo, FaceParts<'a>), FACES>,
    (memo, small): (&mut Memo<'b, CapsWay>, &mut Memo<'b, bool>),
    q: CapsQuery,
) -> Result<CapsWay, Error> {
    if matches!(q.caps, CapsVariant::Normal | CapsVariant::TitlingCaps) {
        return Ok(CapsWay::Own);
    }
    let key = [q.face.0, u32::from(q.script.number()), q.caps as u32];
    if let Some(known) = memo.get(&key)? {
        return Ok(known);
    }
    let Some(parts) = face_parts(budget, set, faces, q.face)? else {
        memo.put(CapsWay::Synthetic)?;
        return Ok(CapsWay::Synthetic);
    };
    let wanted = [*b"smcp", *b"c2sc", *b"pcap", *b"c2pc", *b"unic"].map(Tag);
    let mut found = [false; 5];
    let scripts = font_scripts(q.script);
    parts.layout.find_features(budget, Side::Gsub, (scripts.as_slice(), &[]), &wanted, &mut found)?;
    let [mut smcp, c2sc, pcap, c2pc, unic] = found;
    if !smcp && let Some(feat) = parts.feat.filter(|_| parts.morx.is_some()) {
        smcp = match small.get(&[q.face.0])? {
            Some(known) => known,
            None => {
                let has = aat::feature::has_small_caps(feat, budget)?;
                small.put(has)?;
                has
            }
        };
    }
    let (own, borrowed) = match q.caps {
        CapsVariant::Normal | CapsVariant::TitlingCaps => (true, false),
        CapsVariant::SmallCaps => (smcp, false),
        CapsVariant::AllSmallCaps => (smcp && c2sc, false),
        CapsVariant::PetiteCaps => (pcap, smcp),
        CapsVariant::AllPetiteCaps => (pcap && c2pc, smcp && c2sc),
        CapsVariant::Unicase => (unic, smcp),
    };
    let way = if own {
        CapsWay::Own
    } else if borrowed {
        CapsWay::Borrowed
    } else {
        CapsWay::Synthetic
    };
    memo.put(way)?;
    Ok(way)
}

/// 2 つの feature の組が同じか。
fn same_features(budget: &Budget<'_>, a: &[FontFeature], b: &[FontFeature]) -> Result<bool, Error> {
    for (x, y) in a.iter().zip(b) {
        budget.spend(1)?;
        if x != y {
            return Ok(false);
        }
    }
    Ok(a.len() == b.len())
}

/// ほかの字の字形を借りる空白とハイフンなら、その代わり。
fn stand_in_of(n: &NormChar) -> Option<StandIn> {
    if n.flags & norm_flags::STAND_IN == 0 {
        return None;
    }
    // U+3000 は、隣の書体の字として、空白の字形をそのままの幅で借りる
    stand_in(n.c).or(Some(StandIn { glyph: [' ', ' '], width: space::Width::Same }))
}

/// 送りを 0 にした字形の、`trak` の回数と端数もなくす。0 にした分だけ左へずらすなら、回数は -1 にする（[`Placed::owns`]）。
fn forget(owns: &mut [i32], extra: &mut [i32], pull: bool, k: usize) {
    if let Some(slot) = owns.get_mut(k) {
        *slot = if pull && *slot > 0 { -1 } else { 0 };
    }
    if let Some(slot) = extra.get_mut(k) {
        *slot = 0;
    }
}

/// 旗から、もとの字の記号の種類。
fn combining_of(flags: u16) -> Combining {
    if flags & Combining::Spaceless as u16 != 0 {
        Combining::Spaceless
    } else if flags & Combining::Spacing as u16 != 0 {
        Combining::Spacing
    } else {
        Combining::No
    }
}

/// 正規化した字を、旗を付けて字形の並びにする。`from` は、1 つ目の字の番号（字形の `source` に入れる）。
fn put_glyphs(
    budget: &Budget<'_>,
    layout: &Layout<'_>,
    norm: &[NormChar],
    from: usize,
    buffer: &mut GlyphBuffer<'_>,
) -> Result<(), Error> {
    let mut before: Option<NormChar> = None;
    let (mut paired, mut flag) = (false, false);
    for (k, n) in norm.iter().enumerate() {
        budget.spend(cost::SHAPE_CHAR)?;
        let own = props(n.c);
        let source = u32::try_from(from.saturating_add(k)).unwrap_or(u32::MAX);
        let mut g = Glyph { cluster: n.cluster, ..Glyph::new(n.glyph, source) };
        if n.flags & norm_flags::HIDDEN != 0 {
            g.flags = IGNORABLE
                | WIDE
                | match n.c {
                    '\u{200c}' => ZWNJ,
                    '\u{200d}' => ZWJ,
                    '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{e0020}'..='\u{e007f}' => HIDDEN,
                    // 記号の並べ替えを止めている U+034F は、照合で飛ばさない
                    _ if n.flags & norm_flags::HOLDS != 0 => HIDDEN,
                    _ => 0,
                };
        }
        if own.ccc() == 0 {
            g.flags |= WIDE;
        }
        // 国旗の組の 2 つ目
        let regional = own.grapheme_break() == Break::RegionalIndicator;
        let second = regional && flag;
        flag = regional && !flag;
        let joined = before.is_some_and(|b| b.c == '\u{200d}') && own.pictographic();
        let extends = matches!(n.c, '\u{200d}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{ff9e}' | '\u{ff9f}');
        if own.category().is_mark() || extends || joined || second {
            g.flags |= INNER;
        }
        // 異体字セレクタは、前の字と組になれば記号ではない
        let selector = matches!(n.c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
        let pairs = selector && !paired && before.is_some();
        paired = selector && (paired || pairs);
        layout.classify(budget, &mut g, if pairs { Combining::No } else { Combining::of(own.category()) })?;
        buffer.push(g)?;
        before = Some(*n);
    }
    Ok(())
}

impl RunWay<'_, '_> {
    /// 結合の記号の送りを 0 にするか：どの字形を記号とみるかと、0 にした分だけ左へずらすか。`gpos_kern` は、`GPOS` の `kern` を当てるか。
    fn zeroed(&self, first: FirstWay, gpos_kern: bool) -> Option<(MarkWidths, bool)> {
        let ScriptWays { marks, by_char, kern, keeps_aat } = self.ways;
        match first {
            // `kerx` で位置を決める書体は、文字の種類によらず残す
            FirstWay::Kerx => None,
            // `GPOS` で始めても、その `kern` を当てずに `kerx` に回る区切りは残す（ヒラギノの W8 の `font-kerning: none`。Chrome 159）
            _ if self.parts.kerx.is_some() && !gpos_kern => None,
            // 状態機械のある Apple の形の `kern` を使う区切りも残す（`font-kerning: none` でも）
            _ if self.parts.apple_kinds.machine && kern && !gpos_kern => None,
            // `morx` で置き換える書体は、ふつうの文字の種類だけ。左へはずらさない
            _ if self.parts.morx.is_some() => {
                (!keeps_aat).then_some((MarkWidths { by_class: true, by_char: false }, false))
            }
            _ => {
                let pull = !self.parts.places_marks(first, self.ways);
                Some((MarkWidths { by_class: marks != MarkTime::Never, by_char }, pull))
            }
        }
    }
}

impl<'b> Advances<'b> {
    /// 字形の送り（書体の単位の整数。送りの表がなければ 0）。
    fn advance_at(
        &mut self,
        budget: &Budget<'_>,
        variations: &mut Variations<'b>,
        parts: &FaceParts<'_>,
        coords: CoordsNo,
        g: GlyphId,
    ) -> Result<i32, Error> {
        budget.spend(cost::OP_STEP)?;
        let Some(set) = coords.0.checked_sub(1) else {
            return Ok(parts.face.advance(g).map_or(0, i32::from));
        };
        let [high, low] = g.0.to_be_bytes().map(usize::from);
        let too_large = || budget.too_large();
        let at =
            usize::try_from(set).ok().and_then(|s| s.checked_mul(PAGE)?.checked_add(high)).ok_or_else(too_large)?;
        if at >= self.dirs.len() {
            self.dirs.resize_to(at.saturating_sub(high).saturating_add(PAGE), 0)?;
        }
        let page = match self.dirs.get(at).copied().and_then(|p| p.checked_sub(1)) {
            Some(page) => usize::try_from(page).map_err(|_| budget.too_large())?,
            None => {
                let page = self.pages.len().checked_div(PAGE).unwrap_or(0);
                self.pages.resize_to(self.pages.len().saturating_add(PAGE), 0)?;
                if let Some(slot) = self.dirs.get_mut(at) {
                    *slot = u32::try_from(page.saturating_add(1)).map_err(|_| budget.too_large())?;
                }
                page
            }
        };
        let at = page.saturating_mul(PAGE).saturating_add(low);
        if let Some(known) = self.pages.get(at).and_then(|x| x.checked_sub(1)) {
            return Ok(i32::try_from(known).unwrap_or(i32::MAX));
        }
        let found = variations.glyph_advance(parts.face, coords, g)?.unwrap_or(0).max(0);
        if let Some(slot) = self.pages.get_mut(at) {
            *slot = found.unsigned_abs().saturating_add(1);
        }
        Ok(found)
    }
}

/// 字形の箱の覚え。
struct Boxes<'b> {
    known: Memo<'b, GlyphBox>,
    scratch: Scratch<'b>,
    verbs: MVec<'b, u8>,
    points: MVec<'b, f64>,
}

impl<'b> Boxes<'b> {
    fn new(budget: &'b Budget<'b>) -> Boxes<'b> {
        let (scratch, verbs, points) = (Scratch::new(budget), MVec::new(budget), MVec::new(budget));
        Boxes { known: Memo::new(budget), scratch, verbs, points }
    }

    /// 字形を読んで、描くものの点の箱（1 em の座標。なければ空）を返す。
    ///
    /// 曲線の操作点も数え、1 点だけの輪郭（取り付けの目印）は数えない。`synth` の合成のあとの形で、点ごとに傾けてから、[`EMBOLDENING`] の線で太らせる
    /// （操作点は太らせない）。Chrome 159 が結合の記号と約物を見る箱（2048 px で測った。Apple Chancery・Baskerville の斜体は操作点の分だけ、曲線の
    /// 箱と違う。合成は、手作りの書体の箱の端を 1/1000 em ずつ動かして測り、文字の大きさに依らない）。
    fn trace_box(
        &mut self,
        budget: &Budget<'_>,
        variations: &mut Variations<'b>,
        (face, outlines): (Face<'_>, &Outlines<'_>),
        (coords, synth): (CoordsNo, u32),
        id: GlyphId,
    ) -> Result<Rect, Error> {
        self.verbs.clear();
        self.points.clear();
        let mut vary = variations.deltas(face, coords);
        let drawn = outlines.draw(budget, &mut self.scratch, id, &mut vary, &mut self.verbs, &mut self.points)?;
        if drawn.bounds.is_empty() {
            return Ok(Rect::EMPTY);
        }
        let slant = if synth & marks::SLANT != 0 { SLANT } else { 0.0 };
        let mut found = Rect::EMPTY;
        let mut rest = self.points.as_mut_slice();
        while let [x, y, tail @ ..] = rest {
            budget.spend(cost::GLYPH_POINT)?;
            *x += *y * slant;
            found.add(Point::new(*x, *y));
            rest = tail;
        }
        if synth & marks::EMBOLDEN != 0 {
            let path = PathRef { verbs: self.verbs.as_slice(), coords: self.points.as_slice() };
            add_stroke_bounds(&mut found, path, &EMBOLDENING, budget)?;
        }
        Ok(found)
    }

    /// 字形の箱と送り（書体の単位の整数。箱は外へ丸める。描くもののない字形は、大きさのない箱）。
    fn box_at(
        &mut self,
        budget: &Budget<'_>,
        (variations, advances): (&mut Variations<'b>, &mut Advances<'b>),
        parts: &FaceParts<'_>,
        (no, coords, synth): (FaceNo, CoordsNo, u32),
        id: GlyphId,
    ) -> Result<Option<GlyphBox>, Error> {
        // 消した字形も、書体の字形の数の外
        if id.0 >= parts.face.record().glyphs {
            return Ok(None);
        }
        if let Some(known) = self.known.get(&[no.0, coords.0, synth, id.0.into()])? {
            return Ok(Some(known));
        }
        let advance = advances.advance_at(budget, variations, parts, coords, id)?;
        let bounds = match Outlines::open(budget, parts.face)? {
            Some(o) => self.trace_box(budget, variations, (parts.face, &o), (coords, synth), id)?,
            None => Rect::EMPTY,
        };
        let upem = f64::from(parts.face.record().upem);
        // 1 em の座標にしてから戻した整数の、丸めの誤差を外へ広げない
        let edge = |x: f64, slack: f64| x * upem + slack;
        let found = if bounds.is_empty() {
            GlyphBox { advance, ..GlyphBox::default() }
        } else {
            GlyphBox {
                advance,
                left: edge(bounds.x0, SLACK).floor() as i32,
                bottom: edge(bounds.y0, SLACK).floor() as i32,
                right: edge(bounds.x1, -SLACK).ceil() as i32,
                top: edge(bounds.y1, -SLACK).ceil() as i32,
            }
        };
        self.known.put(found)?;
        Ok(Some(found))
    }
}

/// 位置の決まった並び。どれも同じ数（`roots` は、結びがなければ空）。
struct Placed<'x, 'a> {
    parts: &'x FaceParts<'a>,
    glyphs: &'x [Glyph],
    pos: &'x [GlyphPos],
    roots: &'x [u32],
    extra: &'x [i32],
    /// `trak` の量を足す回数（1 か 0）。-1 は、足した分ごと左へ戻した字形
    owns: &'x [i32],
    /// [`RunWay::hides_line`]
    hides_line: bool,
    /// まとまりの番号が、並びの順に下がる（区切りの向きが右から左）
    falls: bool,
}

impl Placed<'_, '_> {
    /// 残す字形を `out` に書く。送りとずれは `fine` 倍し、結ばれた字形は、間の端数と `trak` の分だけ元へ戻す。番号の下がる並びでは、続けて消した
    /// 字形のまとまりを、左に残る字形へ移す（番号の上がる並びでは、番号の順で前の字形のまとまりに入る。並びの頭の字のものは、呼び手が移す）。
    fn write(
        &self,
        budget: &Budget<'_>,
        norm: &[NormChar],
        fine: i32,
        keep: TextRange,
        tracks: &mut u32,
        out: &mut MVec<'_, RunGlyph>,
    ) -> Result<(), Error> {
        // 字形の前までの、量の個数と端数の和
        let mut before: MVec<'_, Sums> = MVec::new(budget);
        if !self.roots.is_empty() {
            let mut sum = Sums::default();
            // 手間：`push` が 1 つずつ
            for (own, extra) in self.owns.iter().zip(self.extra) {
                before.push(sum)?;
                sum.count = sum.count.saturating_add((*own).max(0).into());
                sum.extra = sum.extra.saturating_add(i64::from(*extra));
            }
        }
        let rows = self.glyphs.iter().zip(self.pos).zip(self.extra.iter().zip(self.owns));
        // 続けて消した字形のうち、次の字形と違うまとまりの、いちばん小さいもの（番号の下がる並び）
        let (start, mut lost) = (out.len(), None::<u32>);
        for (k, ((g, p), (&extra, &own))) in rows.enumerate() {
            budget.spend(cost::SHAPE_CHAR)?;
            if g.cluster < keep.from || g.cluster >= keep.to {
                continue;
            }
            if self.parts.removes(g) {
                let next = self.glyphs.get(k.saturating_add(1));
                if self.falls && next.is_none_or(|n| n.cluster != g.cluster) {
                    lost = Some(lost.map_or(g.cluster, |c| c.min(g.cluster)));
                }
                continue;
            }
            take_lost(budget, out.as_mut_slice().get_mut(start..), lost.take())?;
            let root = self.roots.get(k).and_then(|&r| usize::try_from(r).ok()).filter(|&r| r != k);
            let back = match root.map(|r| (before.get(r), before.get(k))) {
                Some((Some(a), Some(b))) => {
                    Sums { count: a.count.saturating_sub(b.count), extra: a.extra.saturating_sub(b.extra) }
                }
                _ => Sums::default(),
            };
            let source = usize::try_from(g.source).ok().and_then(|k| norm.get(k));
            let missing = g.id == GlyphId(0) && source.is_some_and(|n| n.flags & norm_flags::MISSING != 0);
            let flags = (if missing { glyph_flags::MISSING } else { 0 })
                | (if g.flags & IGNORABLE != 0 || (self.hides_line && is_line(g, norm)) {
                    glyph_flags::BLANK
                } else {
                    0
                })
                | if own > 0 { glyph_flags::TRACKED } else { 0 };
            let back_x = i32::try_from(back.extra).unwrap_or(0);
            // 端数は、細かい単位の区切りにだけある
            let (extra, back_x) = if fine == 1 { (0, 0) } else { (extra, back_x) };
            let pos = GlyphPos {
                x_advance: p.x_advance.saturating_mul(fine).saturating_add(extra),
                y_advance: p.y_advance.saturating_mul(fine),
                x_offset: p.x_offset.saturating_mul(fine).saturating_add(back_x),
                y_offset: p.y_offset.saturating_mul(fine),
            };
            let at = i64::from(*tracks).saturating_add(back.count).saturating_add(own.min(0).into()).max(0);
            out.push(RunGlyph {
                id: g.id,
                flags,
                cluster: g.cluster,
                source: source.map_or(g.cluster, |n| n.source),
                pos,
                tracks: u32::try_from(at).unwrap_or(u32::MAX),
            })?;
            *tracks = tracks.saturating_add((own > 0).into());
        }
        take_lost(budget, out.as_mut_slice().get_mut(start..), lost)
    }
}

/// 消した字形のまとまり `lost` を、並び `rest` の終わりの字形（同じまとまりの全部）へ移す。手間は、まとまりが移るたびに小さくなるので、字形の数に比例する。
fn take_lost(budget: &Budget<'_>, rest: Option<&mut [RunGlyph]>, lost: Option<u32>) -> Result<(), Error> {
    let (Some(rest), Some(lost)) = (rest, lost) else { return Ok(()) };
    let Some(own) = rest.last().map(|g| g.cluster).filter(|&c| lost < c) else { return Ok(()) };
    for g in rest.iter_mut().rev().take_while(|g| g.cluster == own) {
        budget.spend(1)?;
        g.cluster = lost;
    }
    Ok(())
}

/// 字形の前までの和。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    /// `trak` の量を足した回数
    count: i64,
    /// 送りの端数
    extra: i64,
}

impl crate::mem::Plain for Sums {}

#[cfg(test)]
mod tests;
