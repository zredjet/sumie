//! 組版の区切りと正規化（M5 の単位 H）の確かめ（[`shape_items`]）と、道具が答えを読む口（[`text_items`]）。

use super::{
    Check, FontQuery, FontSlope, NaiveCluster, NaiveFonts, ShapeInput, ShapedGlyph, naive_seen, query_families,
};
use crate::budget::{Budget, CANCEL_INTERVAL};
use crate::cancel::{Cancel, Never};
use crate::cost;
use crate::error::{Error, Resource, Stage};
use crate::font::fallback::{Fallbacks, FontSelector, Missing};
use crate::font::select::FamilyNames;
use crate::font::sfnt::{Table, Tag};
use crate::font::spec::{AxisValue, Slope, cjk_lang};
use crate::font::var::Variations;
use crate::font::{FaceNo, GlyphId};
use crate::mem::{MVec, Plain, stable_sort};
use crate::text::book::StyleBook;
use crate::text::caps::{CapsWay, CasedText};
use crate::text::input::{
    AdjustMetric, CapsVariant, FeatureValue, Kerning, Posture, Seam, SpacingTrim, Stance, TextChar, TextInput,
    TextRange, TextRendering, TextStyle, single, variants,
};
use crate::text::item::{Beside, COMPLEX, CURSIVE, CapsQuery, TextItem, TextItems, WholeItem, in_color};
use crate::text::normalize::{NormChar, Normalizer, ThaiForm, Ways, norm_flags, thai_form};
use crate::text::script::{MAX_BRACKETS, ORDER, ScriptRun, bracket, rightward, script_runs, wide_open};
use crate::text::shape::{Shaper, TextDocs};
use crate::text::shaped::{ShapedText, glyph_flags, marks};
use crate::text::space::stand_in;
use crate::text::trim::{Ink, Punct, PunctShapes, trimmed};
use crate::unicode::case::{CaseLang, upper};
use crate::unicode::cluster::clusters;
use crate::unicode::norm::{compose, decompose, decompose_step, nfd};
use crate::unicode::{Break, Category, Conjunct, Script, props};

/// 値の組 1 つと、その字（`text` の中の続き 1 つ）。
#[derive(Debug, Clone, Copy)]
pub struct ItemSpan<'a> {
    /// 書体の指定・言語・字
    pub font: FontQuery<'a>,
    /// `font-variant-caps`（0 なし・1 small-caps・2 all-small-caps・3 petite-caps・4 all-petite-caps・5 unicase・6 titling-caps）
    pub caps: u8,
    /// `text-spacing-trim`（0 normal・1 space-all・2 trim-start）
    pub trim: u8,
    /// `font-feature-settings`（名前と値。書いた順）と、`font-variant-east-asian: proportional-width` か
    pub features: &'a [([u8; 4], u32)],
    pub proportional: bool,
    /// `font-variation-settings`（名前と値。書いた順）
    pub axes: &'a [([u8; 4], f64)],
    /// 組版に効くほかの値の代わり（`letter-spacing`）
    pub spacing: f64,
    /// `font-synthesis` が許すもの（太字・斜体・小型の大文字）
    pub synthesis: [bool; 3],
    /// `x` か `y` の付いた字（この続きの中の番号）
    pub placed: &'a [u32],
    /// 倍率が 1 でない文字の節の頭の字（同じ）
    pub apart: &'a [u32],
    /// 段の偶奇が、前の字と替わる字（同じ。偶奇は続きをまたいで受け継ぎ、文の頭は左から右）
    pub turned: &'a [u32],
    /// `unicode-bidi` の付いた要素の境の字（同じ）と、つながりの形も切れるか
    pub seams: &'a [(u32, bool)],
    /// 組みにだけ効くほかの値
    pub values: ItemValues,
}

/// 区切りの場所を（違いのほかでは）変えない、組みにだけ効く値。`Default` は、どれも初めの値。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ItemValues {
    /// `font-size`（0 なら 16、負なら 0）
    pub size: f64,
    pub word_spacing: f64,
    /// `font-variant` の値（`text::input::variants` のビット）
    pub variants: u32,
    /// `font-kerning`（0 auto・1 normal・2 none）
    pub kerning: u8,
    /// `text-rendering`（0 auto・1 optimizeSpeed・2 optimizeLegibility・3 geometricPrecision）
    pub rendering: u8,
    /// `font-optical-sizing: none` か
    pub fixed_optical: bool,
    /// `font-size-adjust` の寸法（0 none・1 ex-height・2 cap-height・3 ch-width・4 ic-width・5 ic-height）と値（負なら `from-font`）
    pub adjust: (u8, f64),
}

/// 字のまとまり 1 つの答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemPart {
    /// 全体の字の中の始まりと終わり
    pub start: u32,
    pub end: u32,
    /// 区切りの番号
    pub item: u32,
    pub face: u32,
    /// 代わりの書体として選んだか
    pub substitute: bool,
    /// 足りないもの（0 はない・1 は記号・2 は基の字）
    pub missing: u8,
    /// 区切りの文字の種類（ISO 15924 の名前）
    pub script: [u8; 4],
    /// 区切りの印（1 太字の合成・2 斜体の合成・4 縮めた大文字・8 右から左・32 並べ替えの要る字・64 カラーの絵文字・128 つながる文字）
    pub marks: u32,
    /// 大文字に写した字で組む・1 字ずつ組む
    pub upper: bool,
    pub single: bool,
    /// 隣のまとまりも、この書体で一緒に組む（1 前・2 後ろ）
    pub beside: u8,
}

/// 組む前の字 1 つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemGlyph {
    pub item: u32,
    pub c: char,
    pub glyph: u16,
    /// 書体にない字・幅 0 の字・代わりの空白
    pub missing: bool,
    pub hidden: bool,
    pub stand_in: bool,
    pub source: u32,
    pub cluster: u32,
}

/// [`shape_items`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemOutcome {
    pub check: Check,
    /// 字・まとまり・区切り・正規化のあとの字の数
    pub chars: usize,
    pub clusters: usize,
    pub items: usize,
    pub glyphs: usize,
    /// 縮めた大文字の区切り・詰める約物・合わせたか分けた字のあるまとまり・隣のまとまりの字を足した区切り・古いタイ文字の形の数
    pub small: usize,
    pub trimmed: usize,
    pub changed: usize,
    pub beside: usize,
    pub thai: usize,
    /// 結合の記号の順を、別の書き方と比べた記号の数（早く抜けたまとまりは数えない）
    pub marks: usize,
    /// 数えた確保の山・合計・回数（照らしのために作った分を含む）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    /// 払った手間（区切りと正規化の分だけ）
    pub work: u64,
    /// 中止で止まったか
    pub cancelled: bool,
}

/// `text` 1 つ分の入力の置き場。
pub(super) struct Text<'b> {
    chars: MVec<'b, TextChar>,
    styles: MVec<'b, TextStyle>,
    names: MVec<'b, u8>,
    ends: MVec<'b, u32>,
    langs: MVec<'b, u8>,
    axes: MVec<'b, AxisValue>,
    features: MVec<'b, FeatureValue>,
    /// [`TextInput::directed`]：要素の境が 1 つでもあれば
    directed: bool,
}

impl<'b> Text<'b> {
    pub(super) fn new(
        budget: &'b Budget<'b>,
        style: &crate::StyleDefaults<'_>,
        spans: &[ItemSpan<'_>],
    ) -> Result<Text<'b>, Error> {
        let mut t = Text {
            chars: MVec::new(budget),
            styles: MVec::new(budget),
            names: MVec::new(budget),
            ends: MVec::new(budget),
            langs: MVec::new(budget),
            axes: MVec::new(budget),
            features: MVec::new(budget),
            directed: false,
        };
        let mut level = 0u8;
        let at = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let mut before: Option<(&ItemSpan<'_>, [TextRange; 5])> = None;
        for (no, s) in (0u32..).zip(spans) {
            // 前の組と同じ名前と札は、同じ範囲を分け合う（3 つに 1 つは、中身の同じ写しにする）
            let shared = before.filter(|(b, _)| {
                no % 3 != 2
                    && b.font.families == s.font.families
                    && b.font.language == s.font.language
                    && b.features == s.features
                    && b.axes == s.axes
            });
            let ranges = match shared {
                Some((_, ranges)) => ranges,
                None => {
                    let families = query_families(budget, s.font.families, &style.generic)?;
                    let from = [at(t.names.len())?, at(t.ends.len())?, at(t.langs.len())?, at(t.features.len())?];
                    let axes = at(t.axes.len())?;
                    for &(axis, value) in s.axes {
                        t.axes.push(AxisValue { axis: Tag(axis), pad: [0; 4], value })?;
                    }
                    t.names.append_slice(families.families().names)?;
                    t.ends.append_slice(families.families().ends)?;
                    t.langs.append_slice(s.font.language.as_bytes())?;
                    for &(tag, value) in s.features {
                        t.features.push(FeatureValue { tag: Tag(tag), value })?;
                    }
                    let [names, ends, langs, features] = from;
                    [
                        TextRange { from: names, to: at(t.names.len())? },
                        TextRange { from: ends, to: at(t.ends.len())? },
                        TextRange { from: langs, to: at(t.langs.len())? },
                        TextRange { from: features, to: at(t.features.len())? },
                        TextRange { from: axes, to: at(t.axes.len())? },
                    ]
                }
            };
            before = Some((s, ranges));
            let [names, name_ends, lang, features, axes] = ranges;
            let (posture, angle) = match s.font.slope {
                FontSlope::Normal => (Posture::Normal, 0.0),
                FontSlope::Italic => (Posture::Italic, 0.0),
                FontSlope::Oblique(a) => (Posture::Oblique, a),
            };
            let [synth_weight, synth_style, synth_caps] = s.synthesis;
            let v = &s.values;
            t.styles.push(TextStyle {
                names,
                name_ends,
                lang,
                axes,
                features,
                weight: s.font.weight,
                stretch: s.font.stretch,
                angle,
                size: match v.size {
                    0.0 => 16.0,
                    s if s < 0.0 => 0.0,
                    s => s,
                },
                letter_spacing: s.spacing,
                word_spacing: v.word_spacing,
                adjust: if v.adjust.1 < 0.0 { 0.0 } else { v.adjust.1 },
                variants: v.variants | if s.proportional { variants::PROPORTIONAL_WIDTH } else { 0 },
                posture,
                kerning: match v.kerning {
                    1 => Kerning::Normal,
                    2 => Kerning::None,
                    _ => Kerning::Auto,
                },
                caps: match s.caps {
                    1 => CapsVariant::SmallCaps,
                    2 => CapsVariant::AllSmallCaps,
                    3 => CapsVariant::PetiteCaps,
                    4 => CapsVariant::AllPetiteCaps,
                    5 => CapsVariant::Unicase,
                    6 => CapsVariant::TitlingCaps,
                    _ => CapsVariant::Normal,
                },
                rendering: match v.rendering {
                    1 => TextRendering::OptimizeSpeed,
                    2 => TextRendering::OptimizeLegibility,
                    3 => TextRendering::GeometricPrecision,
                    _ => TextRendering::Auto,
                },
                trim: match s.trim {
                    1 => SpacingTrim::SpaceAll,
                    2 => SpacingTrim::TrimStart,
                    _ => SpacingTrim::Normal,
                },
                adjust_metric: match v.adjust.0 {
                    1 => AdjustMetric::ExHeight,
                    2 => AdjustMetric::CapHeight,
                    3 => AdjustMetric::ChWidth,
                    4 => AdjustMetric::IcWidth,
                    5 => AdjustMetric::IcHeight,
                    _ => AdjustMetric::None,
                },
                adjust_from_font: v.adjust.1 < 0.0,
                optical: !v.fixed_optical,
                synth_weight,
                synth_style,
                synth_caps,
                stance: Stance::Flat,
            })?;
            let from = t.chars.len();
            for &c in s.font.text {
                t.chars.push(TextChar::new(c, no))?;
            }
            let mut mark = |at: &[u32], set: fn(&mut TextChar)| {
                for k in at.iter().filter_map(|&k| from.checked_add(usize::try_from(k).ok()?)) {
                    if let Some(c) = t.chars.get_mut(k) {
                        set(c);
                    }
                }
            };
            mark(s.placed, |c| c.placed = true);
            mark(s.apart, |c| c.apart = true);
            mark(s.turned, |c| c.level = 1);
            for &(k, joining) in s.seams {
                let at = usize::try_from(k).ok().and_then(|k| from.checked_add(k));
                if let Some(c) = at.and_then(|at| t.chars.get_mut(at)) {
                    c.seam = if joining { Seam::Joining } else { Seam::Shaping };
                    t.directed = true;
                }
            }
            for c in t.chars.as_mut_slice().get_mut(from..).unwrap_or(&mut []) {
                level ^= c.level;
                c.level = level;
            }
        }
        Ok(t)
    }

    pub(super) fn input(&self) -> TextInput<'_> {
        TextInput {
            chars: self.chars.as_slice(),
            styles: self.styles.as_slice(),
            names: self.names.as_slice(),
            name_ends: self.ends.as_slice(),
            langs: self.langs.as_slice(),
            axes: self.axes.as_slice(),
            features: self.features.as_slice(),
            directed: self.directed,
        }
    }
}

/// 代わりの並び（[`FontSelector`] に渡す）。
pub(super) struct FallbackLists<'b> {
    usual: FamilyNames<'b>,
    by_language: [FamilyNames<'b>; 4],
}

impl<'b> FallbackLists<'b> {
    pub(super) fn new(budget: &'b Budget<'b>, style: &crate::StyleDefaults<'_>) -> Result<FallbackLists<'b>, Error> {
        let named = |l| FamilyNames::of(budget, l);
        let usual = named(style.fallback)?;
        let [ja, hans] = [named(style.fallback_ja)?, named(style.fallback_zh_hans)?];
        let [hant, ko] = [named(style.fallback_zh_hant)?, named(style.fallback_ko)?];
        Ok(FallbackLists { usual, by_language: [ja, hans, hant, ko] })
    }

    pub(super) fn all(&self) -> Fallbacks<'_> {
        Fallbacks { usual: self.usual.families(), by_language: self.by_language.each_ref().map(FamilyNames::families) }
    }
}

/// 試しの、書体の大文字の feature（本物は、書体の置き換えの表が決める）。
fn pretend_caps(q: CapsQuery) -> CapsWay {
    match (q.face.0.wrapping_add(u32::from(q.script.number())) % 4, q.caps) {
        (0, _) => CapsWay::Own,
        (1, CapsVariant::PetiteCaps | CapsVariant::AllPetiteCaps | CapsVariant::Unicase) => CapsWay::Borrowed,
        _ => CapsWay::Synthetic,
    }
}

/// 区切りごとの、正規化のあとの字の始まり。
struct Built<'b> {
    items: TextItems<'b>,
    glyphs: MVec<'b, NormChar>,
    ends: MVec<'b, u32>,
    besides: MVec<'b, Beside>,
}

/// 試しの書体の組み方（本物は、書体の表と文字の種類が決める）。
fn pretend_ways(face: FaceNo) -> Ways {
    Ways { aat: face.0 % 4 == 3, thai: face.0 % 2 == 1, ..Ways::PLAIN }
}

/// 区切って正規化する。`caps` は書体が大文字の feature を持つか、`ways` は書体の組み方。
fn build_items<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    (selector, book): (&mut FontSelector<'_, '_>, &mut StyleBook<'_>),
    input: &TextInput<'_>,
    caps: &dyn Fn(CapsQuery) -> CapsWay,
    ways: fn(FaceNo) -> Ways,
) -> Result<Built<'b>, Error> {
    let items = TextItems::new(budget, input, set, selector, book, |q| Ok(caps(q)))?;
    let mut out = Built { items, glyphs: MVec::new(budget), ends: MVec::new(budget), besides: MVec::new(budget) };
    let mut normalizer = Normalizer::new(budget, set);
    for i in out.items.items.as_slice() {
        out.besides.push(out.items.normalize(input, i, (ways(i.face), false), &mut normalizer, &mut out.glyphs)?)?;
        out.ends.push(u32::try_from(out.glyphs.len()).map_err(|_| budget.too_large())?)?;
    }
    Ok(out)
}

/// [`super::shape_run`] の、方式を選ぶ枝：書体を選ばずに、全体を 1 つの区切りにして、描くときと同じ組み手（[`Shaper`]）で組む。文字の種類は、
/// 種類の決まった初めの字のもの（`hb-shape` と同じ）。可変の軸は、書いたもののほかは既定の値。
///
/// 照らす相手の `hb-shape` に揃えて、`trak` の量と空白の幅は書体の単位に丸め、見えない字は空白の字形で渡す。右から左なら、字形は見える順。
pub(super) fn shape_auto(
    fonts: &crate::FontSet,
    face: usize,
    ask: &ShapeInput<'_>,
    out: &mut dyn FnMut(ShapedGlyph),
) -> Result<bool, Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let budget = &budget;
    let no = FaceNo(u32::try_from(face).map_err(|_| budget.too_large())?);
    let Some(own) = fonts.face(no) else { return Ok(false) };
    let mut axes: MVec<'_, AxisSetting> = MVec::new(budget);
    if let Some(fvar) = own.fvar() {
        for axis in (0..fvar.axes()).filter_map(|k| fvar.axis(k)) {
            axes.push(AxisSetting(axis.tag.0, f64::from(axis.range.default) / 65536.0))?;
        }
    }
    for &(tag, value) in ask.variations {
        axes.push(AxisSetting(tag, f64::from(value)))?;
    }
    let mut style = plain_style();
    style.size = ask.point_size.map_or(16.0, f64::from);
    let mut chars: MVec<'_, TextChar> = MVec::new(budget);
    let mut script = Script::COMMON;
    // 前の字・組む字・後ろの字の終わり
    let mut ends = [0u32; 3];
    for (k, (part, end)) in [ask.before, ask.text, ask.after].into_iter().zip(&mut ends).enumerate() {
        for c in part.chars() {
            budget.spend(cost::UNICODE_PROPS)?;
            chars.push(TextChar::new(c, 0))?;
            if k == 1 && [Script::COMMON, Script::INHERITED, Script::UNKNOWN].contains(&script) {
                script = props(c).script();
            }
        }
        *end = u32::try_from(chars.len()).map_err(|_| budget.too_large())?;
    }
    if let Some(tag) = ask.script {
        script = Script::all().find(|s| s.tag() == tag).unwrap_or(Script::UNKNOWN);
    }
    let rtl = ask.rtl.unwrap_or_else(|| rightward(script));
    let [from, to, _] = ends;
    let whole = WholeItem { chars: TextRange { from, to }, face: no, script, rtl };
    let mut settings: MVec<'_, AxisValue> = MVec::new(budget);
    for a in axes.as_slice() {
        settings.push(AxisValue { axis: Tag(a.0), pad: [0; 4], value: a.1 })?;
    }
    let mut features: MVec<'_, FeatureValue> = MVec::new(budget);
    for &(tag, value) in ask.features {
        features.push(FeatureValue { tag: Tag(tag), value })?;
    }
    let all = |n: usize| TextRange { from: 0, to: u32::try_from(n).unwrap_or(u32::MAX) };
    (style.lang, style.axes, style.features) = (all(ask.lang.len()), all(settings.len()), all(features.len()));
    let styles = [style];
    let input = TextInput {
        chars: chars.as_slice(),
        styles: &styles,
        names: &[],
        name_ends: &[],
        langs: ask.lang.as_bytes(),
        axes: settings.as_slice(),
        features: features.as_slice(),
        directed: false,
    };
    let shaped = whole_text(budget, fonts, &input, whole)?;
    show_glyphs(budget, &own, ask.point_size, &shaped, &mut |g| {
        out(ShapedGlyph { cluster: g.cluster.saturating_sub(from), ..g });
    })
}

/// `input` の `whole` の字を、1 つの区切りとして組む。
fn whole_text<'b>(
    budget: &'b Budget<'b>,
    fonts: &crate::FontSet,
    input: &TextInput<'_>,
    whole: WholeItem,
) -> Result<ShapedText<'b>, Error> {
    let lists = FallbackLists::new(budget, &crate::StyleDefaults::USVG)?;
    let mut docs = TextDocs {
        selector: &mut FontSelector::new(budget, fonts, lists.all()),
        book: &mut StyleBook::new(budget),
        variations: &mut Variations::new(budget),
    };
    Shaper::new(budget, fonts).shape_whole(&mut docs, input, whole)
}

/// 組んだ字形を、`hb-shape` の出し方に揃えて渡す。
fn show_glyphs(
    budget: &Budget<'_>,
    own: &crate::font::basic::Face<'_>,
    size: Option<f32>,
    shaped: &ShapedText<'_>,
    out: &mut dyn FnMut(ShapedGlyph),
) -> Result<bool, Error> {
    let blank = own.glyph(budget, ' ')?.filter(|g| g.0 != 0);
    let upem = u32::from(own.record().upem);
    for run in shaped.runs.as_slice() {
        let fine = f64::from(run.em) / f64::from(upem);
        // `trak` の量は、大きさを渡したときだけ `hb-shape` と同じになる
        if run.marks & marks::CAPPED != 0 || size.is_some() && run.track != own_track(own, size) * fine {
            return Ok(false);
        }
        let whole = |x: i32| (f64::from(x) / fine + 0.5).floor() as i32;
        let track = (own_track(own, size) + 0.5).floor() as i32;
        let mut before = 0i32;
        // 渡す字形と、その前（並びの頭）で落とした字形のまとまり
        let (mut rows, mut head): (MVec<'_, ShapedGlyph>, _) = (MVec::new(budget), None::<u32>);
        let glyphs = run.glyphs.of(shaped.glyphs.as_slice());
        for (k, g) in glyphs.iter().enumerate() {
            let on = i32::from(g.flags & glyph_flags::TRACKED != 0);
            let back = i32::try_from(g.tracks).unwrap_or(0).saturating_sub(before);
            // 見えない字は空白の字形で出し、空白のない書体では出さない
            let id = if g.flags & glyph_flags::BLANK == 0 { Some(g.id) } else { blank };
            let Some(id) = id else {
                if rows.is_empty() {
                    head = Some(head.map_or(g.cluster, |c| c.min(g.cluster)));
                }
                // 番号の下がる並びで、まとまりの終わりの字形を落とせば、まとまりは左の字形に入る
                let ends = glyphs.get(k.saturating_add(1)).is_none_or(|n| n.cluster != g.cluster);
                let own = rows.last().map(|r| r.cluster).filter(|&c| ends && g.cluster < c);
                for r in rows.as_mut_slice().iter_mut().rev().take_while(|r| Some(r.cluster) == own) {
                    budget.spend(1)?;
                    r.cluster = g.cluster;
                }
                continue;
            };
            rows.push(ShapedGlyph {
                glyph: u32::from(id.0),
                cluster: g.cluster,
                advance: [whole(g.pos.x_advance).saturating_add(track.saturating_mul(on)), whole(g.pos.y_advance)],
                offset: [whole(g.pos.x_offset).saturating_add(track.saturating_mul(back)), whole(g.pos.y_offset)],
            })?;
            before = before.saturating_add(on);
        }
        // 頭で落としたまとまりは、次の字形に入る
        let first = rows.get(0).map(|r| r.cluster).filter(|&c| head.is_some_and(|h| h < c));
        for r in rows.as_mut_slice().iter_mut().take_while(|r| Some(r.cluster) == first) {
            budget.spend(1)?;
            r.cluster = head.unwrap_or(r.cluster);
        }
        rows.as_slice().iter().for_each(|&g| out(g));
    }
    Ok(true)
}

/// `hb-shape` と同じ大きさの、`trak` の量（書体の単位）。
fn own_track(face: &crate::font::basic::Face<'_>, size: Option<f32>) -> f64 {
    let stat = face.table(Table::Stat).is_some();
    let trak = face.table(Table::Trak).filter(|_| stat);
    trak.map_or(0.0, |d| crate::text::aat::trak::tracking(d, size.map(f64::from)))
}

/// 軸の名前と値。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct AxisSetting([u8; 4], f64);

impl Plain for AxisSetting {}

/// 何も書いていない値の組。
pub(super) fn plain_style() -> TextStyle {
    TextStyle {
        names: TextRange::default(),
        name_ends: TextRange::default(),
        lang: TextRange::default(),
        axes: TextRange::default(),
        features: TextRange::default(),
        weight: 400.0,
        stretch: 100.0,
        angle: 0.0,
        size: 16.0,
        letter_spacing: 0.0,
        word_spacing: 0.0,
        adjust: 0.0,
        variants: 0,
        posture: Posture::Normal,
        kerning: Kerning::Auto,
        caps: CapsVariant::Normal,
        rendering: TextRendering::Auto,
        trim: SpacingTrim::SpaceAll,
        adjust_metric: AdjustMetric::None,
        adjust_from_font: false,
        optical: true,
        synth_weight: false,
        synth_style: false,
        synth_caps: false,
        stance: Stance::Flat,
    }
}

/// 区切って正規化し、まとまりごとの答えと、組む前の字を渡す（道具と、手元の照らしが読む）。`caps` は、書体（番号）が文字の種類（名前）の
/// `font-variant-caps` の値（[`ItemSpan::caps`] の番号）をどう描くか：0 は自分の feature、1 は代わりの feature、ほかは合成。払った手間と、数えた
/// 確保の山を返す。
pub fn text_items(
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    caps: &dyn Fn(u32, [u8; 4], u8) -> u8,
    part: &mut dyn FnMut(ItemPart),
    glyph: &mut dyn FnMut(ItemGlyph),
) -> Result<(u64, u64), Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let (text, lists) = (Text::new(&budget, style, spans)?, FallbackLists::new(&budget, style)?);
    let input = text.input();
    let mut selector = FontSelector::new(&budget, set, lists.all());
    let mut book = StyleBook::new(&budget);
    let built = build_items(
        &budget,
        set,
        (&mut selector, &mut book),
        &input,
        &|q| match caps(q.face.0, q.script.tag(), q.caps as u8) {
            0 => CapsWay::Own,
            1 => CapsWay::Borrowed,
            _ => CapsWay::Synthetic,
        },
        |_| Ways::PLAIN,
    )?;
    let mut from = 0u32;
    for ((no, item), &to) in (0u32..).zip(built.items.items.as_slice()).zip(built.ends.as_slice()) {
        let mut start = item.chars.from;
        for c in item.clusters.of(built.items.clusters.as_slice()) {
            part(ItemPart {
                start,
                end: c.end,
                item: no,
                face: item.face.0,
                substitute: item.substitute,
                missing: c.missing() as u8,
                script: item.script.tag(),
                marks: item.marks,
                upper: item.upper,
                single: item.single,
                beside: item.beside,
            });
            start = c.end;
        }
        for n in (TextRange { from, to }).of(built.glyphs.as_slice()) {
            glyph(ItemGlyph {
                item: no,
                c: n.c,
                glyph: n.glyph.0,
                missing: n.flags & norm_flags::MISSING != 0,
                hidden: n.flags & norm_flags::HIDDEN != 0,
                stand_in: n.flags & norm_flags::STAND_IN != 0,
                source: n.source,
                cluster: n.cluster,
            });
        }
        from = to;
    }
    Ok((budget.work(), budget.peak()))
}

/// `text` 1 つ分を区切って正規化し、確かめる（M5 の単位 H の対象 `shape_item`）：
///
/// - 文字の種類の区切り・まとまりごとの書体・区切りの境・詰める約物が、別の書き方の答えと同じ
/// - 正規化のあとの字は、分解すると元の字と同じで、字形は書体の `cmap` のもの（なければ印が付いている）
/// - 勘定が崩れない・1 回の払いが中止の間隔の内・手間が上限（[`item_work_limit`]）の内
pub fn shape_items(set: &crate::FontSet, style: &crate::StyleDefaults<'_>, spans: &[ItemSpan<'_>]) -> ItemOutcome {
    shape_items_with(set, style, spans, &Never)
}

/// [`shape_items`] を、渡した中止の印で回す。
pub fn shape_items_with(
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    cancel: &dyn Cancel,
) -> ItemOutcome {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, cancel);
    let again = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let mut out = ItemOutcome {
        check: Check::Ok,
        chars: 0,
        clusters: 0,
        items: 0,
        glyphs: 0,
        small: 0,
        trimmed: 0,
        changed: 0,
        beside: 0,
        thai: 0,
        marks: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    match run_shape_items(&budget, &again, set, style, spans, &mut out) {
        Ok(c) => out.check = c,
        Err(Error::Cancelled) => out.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => out.check = Check::Violation("上限がないのに、組版の区切りが誤りを返した"),
    }
    if out.check == Check::Ok {
        if budget.over_released() || again.over_released() || budget.bytes() != 0 || again.bytes() != 0 {
            out.check = Check::Violation("組版の区切りで、数えた量と返した量が違う");
        } else if budget.max_spend().max(again.max_spend()) >= CANCEL_INTERVAL {
            out.check = Check::Violation("組版の区切りの 1 回の払いが中止の間隔以上");
        }
    }
    let ((total, count), (total2, count2)) = (budget.charged(), again.charged());
    ItemOutcome {
        counted_peak: budget.peak().saturating_add(again.peak()),
        charged_total: total.saturating_add(total2),
        charges: count.saturating_add(count2),
        work: budget.work(),
        ..out
    }
}

/// 区切り・正規化・約物の印の手間の目安の上限：字と値の組の数と、置き場の長さの和。置き場は 1 度しか読まない。字ごとの手間は、書体ごとに、持つかを
/// 見る手間（書体の持つ範囲の数の対数）だけ増える。係数は、わざと重くした文（いくつにも分かれる字の一部だけを、多くの書体が持ち、小型の大文字の
/// 書体を終わりまで 3 度探す）での最大（書体 1 つに、持つかを見る手間の 40 倍）の 1.5 倍ほどで、証明した上限ではない。
fn item_work_limit(input: &TextInput<'_>, set: &crate::FontSet) -> u64 {
    let units = (input.chars.len() as u64).saturating_add(input.styles.len() as u64).saturating_add(1);
    let bytes = [
        input.names.len(),
        input.name_ends.len().saturating_mul(4),
        input.langs.len(),
        input.axes.len().saturating_mul(8),
        input.features.len().saturating_mul(8),
    ];
    let bytes = bytes.into_iter().fold(0u64, |sum, n| sum.saturating_add(n as u64));
    let faces = (0u32..)
        .zip(set.faces())
        .fold(0u64, |sum, (no, _)| sum.saturating_add(cost::search(set.ranges(FaceNo(no)).len() as u64)));
    let each = 4_000u64.saturating_add(faces.saturating_mul(60));
    units.saturating_mul(each).saturating_add(bytes.saturating_mul(60))
}

fn run_shape_items<'b>(
    budget: &'b Budget<'b>,
    again: &'b Budget<'b>,
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    out: &mut ItemOutcome,
) -> Result<Check, Error> {
    let (text, lists) = (Text::new(again, style, spans)?, FallbackLists::new(again, style)?);
    let input = text.input();
    let (built, wrong) = build_twice(budget, again, set, &lists, &input, out)?;
    out.chars = input.chars.len();
    out.clusters = built.items.clusters.len();
    out.items = built.items.items.len();
    out.glyphs = built.glyphs.len();
    if let Some(what) = wrong {
        return Ok(Check::Violation(what));
    }
    let scripts = naive_scripts(again, input.chars, input.directed)?;
    let mut real: MVec<'b, ScriptRun> = MVec::new(again);
    script_runs(again, input.chars, |c| c.c, (|c| c.placed, input.directed), &mut real)?;
    if real.as_slice() != scripts.as_slice() {
        return Ok(Check::Violation("文字の種類の区切りが、候補を並べて持つ別の書き方と違う"));
    }
    if let Some(what) = check_items(again, set, (&lists, style), &input, scripts.as_slice(), &built, out)? {
        return Ok(Check::Violation(what));
    }
    Ok(check_glyphs(again, set, &input, &built, out)?.map_or(Check::Ok, Check::Violation))
}

/// 文字の種類の区切りの別の書き方：候補を並びのまま持ち、開き括弧は全部を並べて後ろから探す。
fn naive_scripts<'b>(budget: &'b Budget<'b>, chars: &[TextChar], directed: bool) -> Result<MVec<'b, ScriptRun>, Error> {
    let mut out: MVec<'b, ScriptRun> = MVec::new(budget);
    let end = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
    let latin = |c: char| u32::from(c) < 0x100 || (0x2010..0x2028).contains(&u32::from(c)) || c == '\u{fffc}';
    if !directed && chars.iter().enumerate().all(|(i, c)| latin(c.c) && (i == 0 || !c.placed)) {
        if !chars.is_empty() {
            out.push(ScriptRun { end: end(chars.len())?, script: Script::LATN, pad: [0; 3] })?;
        }
        return Ok(out);
    }
    let kana = |s: Script| if s == Script::HIRA { Script::KANA } else { s };
    let real = |s: &Script| *s != Script::COMMON && *s != Script::INHERITED;
    // 候補の並び（重なりもある）・種類の決まった字の種類・手がかり
    let mut now: MVec<'b, Script> = MVec::new(budget);
    let (mut own, mut hint) = (None::<Script>, None::<Script>);
    let choose = |now: &[Script], own: Option<Script>, hint: Option<Script>| {
        let listed = || ORDER.iter().copied().find(|s| now.contains(s));
        let least = || now.iter().copied().min_by_key(|s| s.number());
        match own.filter(|s| now.contains(s)) {
            Some(s) => s,
            None => listed().or_else(least).or(hint).unwrap_or(Script::COMMON),
        }
    };
    // 開き括弧：対の印と、入った並びの番号
    let mut opens: MVec<'b, OpenMark> = MVec::new(budget);
    let mut starts: MVec<'b, bool> = MVec::new(budget);
    let mut breaks = MVec::new(budget);
    clusters(budget, chars.iter().map(|c| c.c), &mut breaks)?;
    for c in breaks.as_slice() {
        for k in c.start..c.end {
            starts.push(k == c.start)?;
        }
    }
    for (i, c) in chars.iter().enumerate() {
        let p = props(c.c);
        let run = end(out.len())?;
        if p.script() == Script::INHERITED {
            continue;
        }
        let mut set: MVec<'b, Script> = MVec::new(budget);
        let mut kind = Some(kana(p.script())).filter(real);
        let pair = bracket(c.c, p);
        let mut open = None;
        if let Some((false, key)) = pair {
            // いちばん内の対より内は捨てる
            if let Some(at) = opens.as_slice().iter().rposition(|o| o.key == key) {
                opens.truncate(at.saturating_add(1));
                open = opens.last().copied();
            }
        }
        let outer = open.filter(|o| o.run != run).and_then(|o| out.get(usize::try_from(o.run).ok()?));
        if let Some(s) = outer.map(|r| r.script).filter(|&s| s != Script::COMMON) {
            let cjk = [Script::HANI, Script::KANA, Script::BOPO];
            let mine = choose(now.as_slice(), own, hint);
            if !now.is_empty() && cjk.contains(&s) && cjk.contains(&mine) {
                now.clear();
                now.push(mine)?;
                own = Some(mine);
                continue;
            }
            set.push(s)?;
            kind = Some(s);
        } else if open.is_none() {
            for s in p.scripts().filter(real) {
                set.push(kana(s))?;
            }
        }
        // 積むのは、この字がどの並びに入るかが決まってから（中の `break` のどの道でも通る）
        let mut placed = run;
        'fit: {
            if kind.is_none() && (set.is_empty() || p.scripts().count() == 1) {
                let alone = set.as_slice().first().copied();
                set.clear();
                let next = i.checked_add(1).and_then(|k| chars.get(k)).map(|c| props(c.c));
                for s in next.filter(|p| p.script() == Script::INHERITED).iter().flat_map(|p| p.scripts()).filter(real)
                {
                    set.push(kana(s))?;
                }
                if set.is_empty() && open.is_none() && wide_open(c.c) {
                    set.append_slice(&[Script::BOPO, Script::HANG, Script::HANI, Script::KANA, Script::YIII])?;
                }
                if set.is_empty() {
                    if now.is_empty() {
                        hint = hint.or(alone);
                    }
                    break 'fit;
                }
            }
            if now.is_empty() {
                now.append_slice(set.as_slice())?;
                own = kind;
                break 'fit;
            }
            let mut both: MVec<'b, Script> = MVec::new(budget);
            for &s in now.as_slice().iter().filter(|s| set.as_slice().contains(s)) {
                both.push(s)?;
            }
            if both.is_empty() {
                if starts.get(i).copied().unwrap_or(true) {
                    out.push(ScriptRun { end: end(i)?, script: choose(now.as_slice(), own, hint), pad: [0; 3] })?;
                    (now, own, hint) = (set, kind, None);
                    placed = placed.saturating_add(1);
                }
            } else {
                let held = |s: &Script| both.as_slice().contains(s);
                own = own.filter(held).or(kind.filter(held));
                now = both;
            }
        }
        if let Some((true, key)) = pair {
            if opens.len() == MAX_BRACKETS {
                let mut rest: MVec<'b, OpenMark> = MVec::new(budget);
                rest.append_slice(opens.as_slice().get(1..).unwrap_or(&[]))?;
                opens = rest;
            }
            opens.push(OpenMark { key, run: placed })?;
        }
    }
    out.push(ScriptRun { end: end(chars.len())?, script: choose(now.as_slice(), own, hint), pad: [0; 3] })?;
    Ok(out)
}

/// [`naive_scripts`] の開き括弧。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OpenMark {
    key: char,
    run: u32,
}

impl Plain for OpenMark {}

/// 試しの書体の表：字 `i` を描く書体は、3 字ごとに替わる。句読点の寄り・引用符の形・持たない字を、書体ごとに変える。
fn pretend_shapes(i: usize) -> Result<PunctShapes, Error> {
    let kind = i / 3 % 7;
    PunctShapes::new(|c| {
        let left = match (kind, c) {
            (0, _) => return Ok(None),
            (1, '。' | '，' | '“') => return Ok(None),
            (2, '：' | '“' | '‘') | (3, '、' | '。' | '，' | '．' | '“' | '‘') => 580,
            (2, '，') | (4, '：' | '；') => 300,
            (5, '、' | '。' | '，' | '．') => 300,
            _ => 20,
        };
        Ok(Some(Ink { left, right: left.saturating_add(400), advance: 1000 }))
    })
}

/// 詰める印を、字ごとに隣を見た答えと照らす。
fn check_trims<'b>(
    budget: &'b Budget<'b>,
    input: &TextInput<'_>,
    book: &mut StyleBook<'_>,
    out: &mut ItemOutcome,
) -> Result<Option<&'static str>, Error> {
    let marks = trimmed(budget, input, book, pretend_shapes)?;
    if marks.len() != input.chars.len() {
        return Ok(Some("詰める印の数が、字の数と違う"));
    }
    let later = input.chars.iter().skip(1).any(|c| c.placed);
    for (i, (&mark, c)) in marks.as_slice().iter().zip(input.chars).enumerate() {
        let shapes = pretend_shapes(i)?;
        // 隣の字の、この字の書体での分類（`x`・`y` の境と、`unicode-bidi` の付いた要素の境の向こうは見ない）
        let seen = |k: Option<usize>, edge: Option<usize>| {
            let edge = edge.and_then(|e| input.chars.get(e)).is_none_or(|e| e.placed || e.seam != Seam::None);
            let c = k.and_then(|k| input.chars.get(k)).filter(|_| !edge);
            c.map_or(Punct::None, |c| shapes.classify(c.c))
        };
        let (before, after) = (seen(i.checked_sub(1), Some(i)), seen(i.checked_add(1), i.checked_add(1)));
        let value = input.style(c.style).filter(|s| !fixes_widths(input, s)).map_or(SpacingTrim::SpaceAll, |s| s.trim);
        let head = i == 0
            && value == SpacingTrim::TrimStart
            && !later
            && (matches!(c.c, '“' | '‘') || Punct::WideOpen == pretend_shapes(0)?.classify(c.c));
        let want = value != SpacingTrim::SpaceAll
            && match shapes.classify(c.c) {
                Punct::WideOpen => !matches!(before, Punct::None | Punct::NarrowClose),
                Punct::WideClose => matches!(after, Punct::WideClose | Punct::Middle | Punct::NarrowClose),
                _ => false,
            };
        if mark != (want || head) {
            return Ok(Some("詰める約物が、字ごとに隣を見た答えと違う"));
        }
        out.trimmed = out.trimmed.saturating_add(usize::from(mark));
    }
    Ok(None)
}

/// 区切って正規化し、詰める印と手間を確かめてから、同じ覚えで後の `text` も回す（[`check_later`]）。
fn build_twice<'b>(
    budget: &'b Budget<'b>,
    again: &'b Budget<'b>,
    set: &crate::FontSet,
    lists: &FallbackLists<'_>,
    input: &TextInput<'_>,
    out: &mut ItemOutcome,
) -> Result<(Built<'b>, Option<&'static str>), Error> {
    let (mut selector, mut book) = (FontSelector::new(budget, set, lists.all()), StyleBook::new(budget));
    let built = build_items(budget, set, (&mut selector, &mut book), input, &pretend_caps, pretend_ways)?;
    let mut wrong = check_trims(budget, input, &mut book, out)?;
    if wrong.is_none() && budget.work() > item_work_limit(input, set) {
        wrong = Some("組版の区切りの手間が、字と名前の長さに比例する上限を超えた");
    }
    if wrong.is_none() {
        wrong = check_later(budget, again, set, lists, input, (&mut selector, &mut book), &built)?;
    }
    Ok((built, wrong))
}

/// 同じ文書の後の `text`（字の後ろ半分。置き場と値の組は同じ）を、前の `text` で使った覚えのまま回す。答えは、覚えのないときと同じで、手間に
/// 置き場の長さは入らない。
fn check_later<'b>(
    budget: &'b Budget<'b>,
    again: &'b Budget<'b>,
    set: &crate::FontSet,
    lists: &FallbackLists<'_>,
    input: &TextInput<'_>,
    (selector, book): (&mut FontSelector<'_, '_>, &mut StyleBook<'_>),
    built: &Built<'_>,
) -> Result<Option<&'static str>, Error> {
    let later = TextInput { chars: input.chars.get(input.chars.len() / 2..).unwrap_or(&[]), ..*input };
    let before = budget.work();
    let items = TextItems::new(budget, &later, set, selector, book, |q| Ok(pretend_caps(q)))?;
    let marks = trimmed(budget, &later, book, pretend_shapes)?;
    let spent = budget.work().saturating_sub(before);
    let (mut selector, mut book) = (FontSelector::new(again, set, lists.all()), StyleBook::new(again));
    let fresh = TextItems::new(again, &later, set, &mut selector, &mut book, |q| Ok(pretend_caps(q)))?;
    if items.items.as_slice() != fresh.items.as_slice()
        || items.clusters.as_slice() != fresh.clusters.as_slice()
        || marks.as_slice() != trimmed(again, &later, &mut book, pretend_shapes)?.as_slice()
    {
        return Ok(Some("前の `text` の覚えで、後の `text` の答えが変わった"));
    }
    // 正規化も：前の `text` を通したものと、区切りごとに作り直したもの
    let (mut used, mut known, mut want) = (Normalizer::new(again, set), MVec::new(again), MVec::new(again));
    for i in built.items.items.as_slice() {
        let _ = built.items.normalize(input, i, (pretend_ways(i.face), false), &mut used, &mut known)?;
    }
    for i in items.items.as_slice() {
        known.clear();
        want.clear();
        let ways = pretend_ways(i.face);
        let beside = items.normalize(&later, i, (ways, false), &mut used, &mut known)?;
        if beside != items.normalize(&later, i, (ways, false), &mut Normalizer::new(again, set), &mut want)?
            || known.as_slice() != want.as_slice()
        {
            return Ok(Some("前の `text` を通した正規化で、後の `text` の答えが変わった"));
        }
    }
    let unread = TextInput { names: &[], name_ends: &[], langs: &[], axes: &[], features: &[], ..later };
    if spent > item_work_limit(&unread, set) {
        return Ok(Some("後の `text` の手間に、読み終えた置き場の長さが入っている"));
    }
    Ok(None)
}

/// 値の組に当たる feature の値（同じ名前は、いちばん後ろのもの）。
fn last_value(input: &TextInput<'_>, style: &TextStyle, tag: Tag) -> Option<u32> {
    input.features(style).iter().rev().find(|f| f.tag == tag).map(|f| f.value)
}

/// 値の組に当たる軸の値（同じ）。f32 に丸めて比べる（負の 0 は 0 と同じ）。
fn last_axis(input: &TextInput<'_>, style: &TextStyle, axis: Tag) -> Option<f32> {
    input.axes(style).iter().rev().find(|a| a.axis == axis).map(|a| single(a.value))
}

/// 値の組が、字の幅を自分で決めているか（約物を詰めない）。
fn fixes_widths(input: &TextInput<'_>, style: &TextStyle) -> bool {
    let on = |tag: &[u8; 4]| last_value(input, style, Tag(*tag)).is_some_and(|v| v != 0);
    let halves = on(b"halt") || on(b"vhal") || on(b"hwid") || on(b"twid") || on(b"qwid");
    let fitted = on(b"palt") || on(b"vpal") || on(b"pwid") || on(b"valt");
    halves || fitted || style.variants & variants::PROPORTIONAL_WIDTH != 0
}

/// 値の組の中身が同じか（番号を付けずに、中身を直に比べる）。
fn same_content(input: &TextInput<'_>, a: &TextStyle, b: &TextStyle) -> bool {
    a.fixed() == b.fixed()
        && input.lang(a).eq_ignore_ascii_case(input.lang(b))
        && a.names.of(input.names) == b.names.of(input.names)
        && a.name_ends.of(input.name_ends) == b.name_ends.of(input.name_ends)
        && input.axes(a).iter().chain(input.axes(b)).all(|x| last_axis(input, a, x.axis) == last_axis(input, b, x.axis))
        && input.features(a).iter().all(|f| last_value(input, a, f.tag) == last_value(input, b, f.tag))
        && input.features(b).iter().all(|f| last_value(input, a, f.tag) == last_value(input, b, f.tag))
}

/// [`check_items`] の、前のまとまり。
#[derive(Debug, Clone, Copy)]
struct Before {
    face: u32,
    substitute: bool,
    /// 大文字に写すか・縮めるか
    how: (bool, bool),
    way: CapsWay,
    turns: Option<bool>,
    /// 書体の、`font-family` の並びでの順（どの書体も持たないまとまりは、いちばん後ろ）
    tried: u32,
    rank: u32,
}

/// [`check_items`] の、区切り 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ItemMarks {
    rank: u32,
    marks: u32,
    head: u32,
}

impl Plain for ItemMarks {}

/// まとまりを、書体ごとに分け直した 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct GroupPart {
    end: u32,
    face: u32,
    /// 足りないもの（[`NaiveFonts::pick`]）
    missing: u32,
    substitute: bool,
    /// 大文字にすると変わる字で始まるか（描き方が分かれない値なら 2）
    turns: u8,
    /// 写さずに描く、下付きのイオタか（全部を縮める値でも縮めない）
    kept: bool,
}

impl Plain for GroupPart {}

/// まとまり 1 つの書体の、覚えを使わない選び直し。
struct Choice<'x, 'i, 'b> {
    budget: &'b Budget<'b>,
    input: &'x TextInput<'i>,
    cased: Option<&'x CasedText<'b>>,
    fonts: &'x NaiveFonts<'x, 'b>,
    own: MVec<'b, u32>,
    /// 書体が、大文字に写して縮めて描くか
    synthetic: &'x dyn Fn(u32) -> bool,
    lang: &'x [u8],
    /// 大文字に写す値か
    uppers: bool,
}

impl<'b> Choice<'_, '_, 'b> {
    fn plain_chars(&self, range: TextRange, out: &mut MVec<'b, char>) -> Result<(), Error> {
        out.clear();
        for c in range.of(self.input.chars) {
            out.push(c.c)?;
        }
        Ok(())
    }

    /// 合成する書体が描く字。
    fn chars_of_case(&self, range: TextRange, turns: Option<bool>, out: &mut MVec<'b, char>) -> Result<(), Error> {
        match self.cased.filter(|_| self.uppers && turns == Some(true)) {
            Some(cased) => {
                out.clear();
                for c in cased.within(range) {
                    out.push(c.c)?;
                }
                Ok(())
            }
            None => self.plain_chars(range, out),
        }
    }

    /// 書体 `f` が `range` の全部を持つか。
    fn holds_range(&self, f: u32, range: TextRange, turns: bool) -> Result<bool, Error> {
        let mut chars = MVec::new(self.budget);
        if turns {
            self.chars_of_case(range, Some(true), &mut chars)?
        } else {
            self.plain_chars(range, &mut chars)?
        };
        Ok(self.fonts.meets(f, &NaiveCluster::new(self.budget, chars.as_slice())?, 1))
    }

    /// 写さない書体は `whole`、写す書体は `head` を持つかで選ぶ。
    fn pick_naively(&self, whole: TextRange, head: TextRange, turns: Option<bool>) -> Result<(u32, bool, u32), Error> {
        let (mut plain, mut cased) = (MVec::new(self.budget), MVec::new(self.budget));
        self.plain_chars(whole, &mut plain)?;
        self.chars_of_case(head, turns, &mut cased)?;
        self.fonts.pick_by([plain.as_slice(), cased.as_slice()], self.synthetic)
    }

    /// `font-family` の並びの何番目か（並びになければ、いちばん後ろ）。
    fn own_place(&self, (face, _, missing): (u32, bool, u32)) -> u32 {
        let found = (0u32..).zip(self.own.as_slice()).find(|(_, f)| **f == face && missing != 2);
        found.map_or(u32::MAX, |(k, _)| k)
    }

    /// `at` の後ろで、`range` の中の初めの下付きのイオタ。
    fn next_iota(&self, range: TextRange, at: u32) -> Option<u32> {
        let mut all = (range.from..).zip(range.of(self.input.chars));
        all.find(|(k, c)| *k >= at && c.c == '\u{345}').map(|(k, _)| k)
    }

    /// まとまり `group` を分ける。`next` は続けて組む次のまとまりの終わり、`before` は続けて組む前のまとまり。
    fn split_group(
        &self,
        group: TextRange,
        turns: Option<bool>,
        next: Option<u32>,
        before: Option<Before>,
        out: &mut MVec<'b, GroupPart>,
    ) -> Result<Option<&'static str>, Error> {
        let budget = self.budget;
        let mut add_part =
            |end: u32, (face, substitute, missing): (u32, bool, u32), turns: Option<bool>, kept: bool| {
                out.push(GroupPart { end, face, missing, substitute, turns: turns.map_or(2, u8::from), kept })
            };
        let mut add_piece = |end: u32, pick: (u32, bool, u32), turns: Option<bool>| add_part(end, pick, turns, false);
        if !group.of(self.input.chars).iter().any(|c| naive_seen(c.c)) {
            // 見えない字だけなら、空白の字形を持つ初めの書体、なければ前の字の書体
            let space = NaiveCluster::new(budget, &[' '])?;
            let listed = self.own.as_slice().iter().find(|f| self.fonts.meets(**f, &space, 1));
            let before = before.map_or((self.fonts.main, false), |b| (b.face, b.substitute));
            let (face, substitute) = listed.map_or(before, |f| (*f, false));
            add_piece(group.to, (face, substitute, 0), turns)?;
            return Ok(None);
        }
        if self.uppers && turns == Some(true) {
            let Some(cased) = self.cased else {
                return Ok(Some("大文字に写す字があるのに、写したものがない"));
            };
            // ギリシャ語でなければ、字ごとの写しをつないだもの
            if !self.lang.get(..2).is_some_and(|l| l.eq_ignore_ascii_case(b"el")) {
                let mut plain = MVec::new(budget);
                for c in group.of(self.input.chars) {
                    plain.append_slice(upper(c.c, CaseLang::of(self.lang)).as_slice())?;
                }
                if !plain.as_slice().iter().copied().eq(cased.within(group).iter().map(|c| c.c)) {
                    return Ok(Some("大文字に写した字が、字ごとの写しと違う"));
                }
            }
        }
        // 大文字に写す書体が描くなら、下付きのイオタの前で切れる（続きの頭のものは、前の字に付いたまま）
        let first = self.next_iota(group, group.from.saturating_add(u32::from(before.is_some())));
        let Some(first) = first.filter(|_| self.uppers && turns == Some(true)) else {
            add_piece(group.to, self.pick_naively(group, group, turns)?, turns)?;
            return Ok(None);
        };
        let part = |from: u32| {
            let to = self.next_iota(group, from.saturating_add(1)).unwrap_or(group.to);
            TextRange { from, to }
        };
        let any = |f: u32, range: TextRange| self.holds_range(f, range, (self.synthetic)(f));
        let small = |f: u32, range: TextRange| Ok::<_, Error>((self.synthetic)(f) && self.holds_range(f, range, true)?);
        // 並びの `from` 番目から `to` 番目までで、`test` が真の初めの書体
        let find = |from: u32, to: u32, test: &dyn Fn(u32) -> Result<bool, Error>| -> Result<Option<u32>, Error> {
            for (k, &f) in (0u32..).zip(self.own.as_slice()) {
                if from <= k && k <= to && test(f)? {
                    return Ok(Some(f));
                }
            }
            Ok(None)
        };
        let mut place = 0;
        if first > group.from {
            let head = TextRange { from: group.from, to: first };
            let mut pick = self.pick_naively(group, head, turns)?;
            if !(self.synthetic)(pick.0) {
                // まとまりの全部を写さずに描く書体より前に、`Ι` を描く書体があれば、前の字だけで選び直す
                let before = self.own_place(pick).checked_sub(1);
                let earlier = before.map(|to| find(0, to, &|f| small(f, part(first)))).transpose()?.flatten();
                if earlier.is_none() {
                    add_piece(group.to, pick, turns)?;
                    return Ok(None);
                }
                pick = self.pick_naively(head, head, turns)?;
            }
            add_piece(first, pick, turns)?;
            place = self.own_place(pick);
        }
        // `Ι` のまま探す終わり：次のまとまりも大文字にすると変わる字なら、それを描く書体まで
        let mut limit = place;
        if let Some(next) = next.map(|to| TextRange { from: group.to, to }) {
            let head = next.of(self.input.chars).first();
            if head.is_some_and(|c| upper(c.c, CaseLang::of(self.lang)).as_slice() != [c.c]) {
                let cut = self.next_iota(next, next.from.saturating_add(1)).unwrap_or(next.to);
                let pick = self.pick_naively(next, TextRange { from: next.from, to: cut }, Some(true))?;
                limit = limit.max(self.own_place(pick));
            }
        }
        let mut from = first;
        while from < group.to {
            let here = part(from);
            let mut turned = true;
            let mut found = if first > group.from {
                find(0, place, &|f| small(f, here))?
            } else {
                find(0, place, &|f| any(f, here))?
            };
            if found.is_none() {
                found = find(place.saturating_add(1), limit, &|f| any(f, here))?.filter(|_| limit > place);
            }
            if found.is_none() && limit != u32::MAX {
                turned = false;
                found = find(limit.saturating_add(1), u32::MAX, &|f| self.holds_range(f, here, false))?;
            }
            let pick = match found {
                Some(f) => (f, false, 0),
                None => self.pick_naively(here, here, Some(turned))?,
            };
            add_part(here.to, pick, Some(turned), !turned)?;
            from = here.to;
        }
        Ok(None)
    }
}

/// 区切りを、まとまりごとに別の書き方で選び直した答えと照らす。
fn check_items<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    (lists, defaults): (&FallbackLists<'_>, &crate::StyleDefaults<'_>),
    input: &TextInput<'_>,
    scripts: &[ScriptRun],
    built: &Built<'_>,
    out: &mut ItemOutcome,
) -> Result<Option<&'static str>, Error> {
    let cased = CasedText::new(budget, input)?;
    let style_at = |i: usize| input.chars.get(i).map(|c| c.style);
    let same_style = |a: usize, b: usize| match style_at(a).zip(style_at(b)) {
        Some((a, b)) => a == b || input.style(a).zip(input.style(b)).is_some_and(|(a, b)| same_content(input, a, b)),
        None => false,
    };
    let swerves = |i: usize| {
        let odd = |i: usize| input.chars.get(i).map(|c| c.level % 2);
        i.checked_sub(1).is_some_and(|before| odd(before) != odd(i))
    };
    let split = |i: usize| input.chars.get(i).is_none_or(|c| c.placed || c.apart || c.seam != Seam::None) || swerves(i);
    // 値の組の中身が同じ続きを、`placed`・`apart`・`seam` の字と、段の偶奇の替わる字の前でも切ってから、まとまりに分ける
    let mut want: MVec<'b, u32> = MVec::new(budget);
    let mut from = 0usize;
    while from < input.chars.len() {
        let mut to = from.saturating_add(1);
        while !split(to) && same_style(from, to) {
            to = to.saturating_add(1);
        }
        let mut found = MVec::new(budget);
        clusters(budget, input.chars.get(from..to).unwrap_or(&[]).iter().map(|c| c.c), &mut found)?;
        for c in found.as_slice() {
            // U+200C の前でも切る
            let number = |n: u32| u32::try_from(from).unwrap_or(u32::MAX).saturating_add(n);
            for at in number(c.start).saturating_add(1)..number(c.end) {
                if usize::try_from(at).ok().and_then(|k| input.chars.get(k)).is_some_and(|c| c.c == '\u{200c}') {
                    want.push(at)?;
                }
            }
            want.push(number(c.end))?;
        }
        from = to;
    }
    let all = built.items.clusters.as_slice();
    // 文字の種類の境（まとまりの途中に来たら、次のまとまりの頭）
    let mut edges: MVec<'b, u32> = MVec::new(budget);
    let mut ends = want.as_slice().iter().copied();
    for r in scripts {
        if edges.as_slice().last().is_none_or(|&e| e < r.end) {
            edges.push(ends.find(|&e| e >= r.end).unwrap_or(u32::MAX))?;
        }
    }
    // 続けて組まない字か（全体の頭も）
    let is_cut = |i: usize| {
        i.checked_sub(1).is_none_or(|before| !same_style(before, i))
            || split(i)
            || edges.as_slice().iter().any(|&e| usize::try_from(e) == Ok(i))
    };
    // 区切りごとの、まとまりの印を合わせたものと、隣のまとまりも組む端
    let mut wanted: MVec<'b, u32> = MVec::new(budget);
    let mut sides: MVec<'b, u8> = MVec::new(budget);
    // 続きの初めの区切りか・大文字の描き方
    let mut opens: MVec<'b, u8> = MVec::new(budget);
    let mut ways: MVec<'b, u8> = MVec::new(budget);
    // 区切りごとの、書体の前後・結合の記号の数・頭が結合の記号か
    let mut ranks: MVec<'b, ItemMarks> = MVec::new(budget);
    let mut last: Option<Before> = None;
    // 前のまとまりの、組む字
    let mut old: MVec<'b, char> = MVec::new(budget);
    let (mut start, mut item_no, mut chars) = (0usize, 0usize, MVec::new(budget));
    let mut built_clusters = (0usize..).zip(all);
    for (no, &group_end) in want.as_slice().iter().enumerate() {
        let group_from = start;
        let group_to = usize::try_from(group_end).unwrap_or(usize::MAX);
        let script = scripts.iter().find(|r| usize::try_from(r.end).is_ok_and(|e| e > start)).map(|r| r.script);
        let script = script.unwrap_or(Script::COMMON);
        let group = input.chars.get(start..group_to).unwrap_or(&[]);
        let Some(style) = group.first().and_then(|c| input.style(c.style)) else {
            return Ok(Some("まとまりの字か値の組が引けない"));
        };
        let mut selector = FontSelector::new(budget, set, lists.all());
        let spec = input.spec(style, cjk_lang(budget, input.lang(style))?);
        let font = selector.font(&spec)?;
        let lean = match spec.slope {
            Slope::Normal => 0,
            Slope::Italic => 1,
            Slope::Oblique(a) => i8::from(a > 0.0).saturating_sub(i8::from(a < 0.0)),
        };
        let asked = (spec.weight, spec.stretch, lean, matches!(spec.slope, Slope::Italic));
        let fonts = NaiveFonts::asked_for(budget, set, defaults, &spec.families, asked, spec.language)?;
        let lang = CaseLang::of(input.lang(style));
        // 頭の結合の記号は、続けて組む字のうち、初めの記号でない字に従う
        let mut lead = start;
        while is_cut(start) && input.chars.get(lead).is_some_and(|c| props(c.c).ccc() > 0) {
            lead = lead.saturating_add(1);
            if is_cut(lead) {
                lead = usize::MAX;
            }
        }
        let plain = matches!(style.caps, CapsVariant::Normal | CapsVariant::TitlingCaps);
        // 続きの途中の、記号で始まるまとまり（必ず切れる字の後ろ）は、写さない
        let follows = !is_cut(start) && group.first().is_some_and(|c| props(c.c).category().is_mark());
        let turns = input.chars.get(lead).filter(|_| style.synth_caps && !plain);
        let turns = turns.map(|c| !follows && upper(c.c, lang).as_slice() != [c.c]);
        let way_in = |f: u32| match pretend_caps(CapsQuery { face: FaceNo(f), script, caps: style.caps }) {
            _ if plain => CapsWay::Own,
            CapsWay::Borrowed if style.caps == CapsVariant::Unicase && style.synth_caps => CapsWay::Synthetic,
            way => way,
        };
        let next = want.as_slice().get(no.saturating_add(1)).filter(|_| !is_cut(group_to));
        // 2 度書いた家は、初めの 1 度だけ試す
        let mut own: MVec<'b, u32> = MVec::new(budget);
        for &f in fonts.own_faces()?.as_slice() {
            if !own.as_slice().contains(&f) {
                own.push(f)?;
            }
        }
        let choice = Choice {
            budget,
            input,
            cased: cased.as_ref(),
            fonts: &fonts,
            own,
            synthetic: &|f| way_in(f) == CapsWay::Synthetic,
            lang: input.lang(style),
            uppers: style.synth_caps && !plain && style.caps != CapsVariant::Unicase,
        };
        let group = TextRange { from: u32::try_from(start).unwrap_or(u32::MAX), to: group_end };
        let mut pieces: MVec<'b, GroupPart> = MVec::new(budget);
        if let Some(what) =
            choice.split_group(group, turns, next.copied(), last.filter(|_| !is_cut(start)), &mut pieces)?
        {
            return Ok(Some(what));
        }
        for piece in pieces.as_slice() {
            let GroupPart { face, substitute, missing, .. } = *piece;
            let turns = (piece.turns < 2).then_some(piece.turns == 1);
            let Some((k, c)) = built_clusters.next().filter(|(_, c)| c.end == piece.end) else {
                return Ok(Some("まとまりが、切れ目ごとに UAX #29 で分け、書体ごとに分け直した答えと違う"));
            };
            let end = usize::try_from(c.end).unwrap_or(usize::MAX);
            let range = TextRange { from: u32::try_from(start).unwrap_or(u32::MAX), to: c.end };
            let group = range.of(input.chars);
            choice.plain_chars(range, &mut chars)?;
            let mut cased_chars: MVec<'b, char> = MVec::new(budget);
            choice.chars_of_case(range, turns, &mut cased_chars)?;
            let way = way_in(face);
            // （大文字に写す、縮める）
            let own = turns.filter(|_| way == CapsWay::Synthetic && !piece.kept);
            let (big, small) = match (style.caps, own) {
                (CapsVariant::SmallCaps | CapsVariant::PetiteCaps, Some(changes)) => (changes, changes),
                (CapsVariant::AllSmallCaps | CapsVariant::AllPetiteCaps, Some(changes)) => (changes, true),
                (CapsVariant::Unicase, Some(changes)) => (false, !changes),
                _ => (false, false),
            };
            let shaped = if big { cased_chars.as_slice() } else { chars.as_slice() };
            // `font-family` の並びでの順（並びにない書体は、いちばん後ろ）
            let own_faces = fonts.own_faces()?;
            let rank = (0u32..).zip(own_faces.as_slice()).find(|(_, f)| **f == face).map_or(u32::MAX, |(k, _)| k);
            let tried = if missing == 2 { u32::MAX } else { rank };
            let now = Before { face, substitute, how: (big, small), way, turns, tried, rank };
            // 書体のほかは続けて組める、前のまとまり
            let near = last.filter(|b| {
                let turned = b.turns.zip(turns).is_some_and(|(a, b)| a != b);
                (start > group_from || !is_cut(start)) && (turned || b.face != face || b.how == now.how)
            });
            let near = match near {
                // 大文字にすると変わる字と変わらない字の間は、先に決まる書体までに試した書体が、どれも値の feature を持つときだけ続く
                Some(b) if b.turns.zip(turns).is_some_and(|(a, b)| a != b) => {
                    let known = b.tried.min(now.tried);
                    let mut faces = (0u32..).zip(own_faces.as_slice());
                    let lacks = faces.find(|(_, f)| way_in(**f) != CapsWay::Own).is_some_and(|(k, _)| k <= known);
                    let outside = known == u32::MAX && [b.way, way].iter().any(|w| *w != CapsWay::Own);
                    near.filter(|_| !lacks && !outside)
                }
                near => near,
            };
            let joined = last.is_none() || near.is_some_and(|b| b.face == face);
            if !joined {
                item_no = item_no.saturating_add(1);
            }
            if !joined || last.is_none() {
                opens.push(u8::from(near.is_none()))?;
                ways.push(way as u8)?;
            }
            if let Some(b) = near.filter(|_| !joined) {
                // 並びの前の書体の側が、隣も組む。並びにない書体どうしなら、もう 1 つの書体も持つまとまりを描く書体が前
                let all_in = |f: u32, chars: &[char]| -> Result<bool, Error> {
                    let mut all = true;
                    for &c in chars.iter().filter(|c| naive_seen(**c)) {
                        all &= set.has(budget, FaceNo(f), c)?;
                    }
                    Ok(all)
                };
                let first = if b.rank != now.rank {
                    Some(b.rank < now.rank)
                } else if all_in(face, old.as_slice())? {
                    Some(true)
                } else {
                    all_in(b.face, shaped)?.then_some(false)
                };
                if first == Some(true) {
                    match sides.last_mut() {
                        Some(b) => *b |= 2,
                        None => return Ok(Some("前の区切りがない")),
                    }
                }
                sides.push(u8::from(first == Some(false)))?;
            } else if sides.len() <= item_no {
                sides.push(0)?;
            }
            let is_joining = |c: &char| props(*c).category().is_mark();
            let found = u32::try_from(shaped.iter().filter(|c| is_joining(c)).count()).unwrap_or(u32::MAX);
            match ranks.as_mut_slice().get_mut(item_no) {
                Some(rank) => rank.marks = rank.marks.saturating_add(found),
                None => {
                    let head = u32::from(shaped.first().is_some_and(is_joining));
                    ranks.push(ItemMarks { rank: now.rank, marks: found, head })?;
                }
            }
            old.clear();
            old.append_slice(shaped)?;
            last = Some(now);
            let missing = [Missing::Nothing, Missing::Marks, Missing::Base].get(usize::try_from(missing).unwrap_or(0));
            let (face, Some(&missing)) = (FaceNo(face), missing) else {
                return Ok(Some("足りないものの番号が違う"));
            };
            let Some(item) = built.items.items.get(item_no) else { return Ok(Some("区切りの数が足りない")) };
            let inside = usize::try_from(item.clusters.from).is_ok_and(|a| a <= k)
                && usize::try_from(item.clusters.to).is_ok_and(|b| k < b);
            if !inside {
                return Ok(Some("区切りの境が、まとまりごとに見た答えと違う"));
            }
            if (item.face, c.missing()) != (face, missing) {
                return Ok(Some("区切りの書体が、覚えを捨てて選んだ答えと違う"));
            }
            if item.substitute != substitute {
                return Ok(Some("代わりの書体かの印が、まとまりごとに探した答えと違う"));
            }
            // 区切りの値の組は、初めの字のもの
            let head = usize::try_from(item.chars.from).ok().and_then(|k| input.chars.get(k));
            if head.is_none_or(|c| c.style != item.style) {
                return Ok(Some("区切りの値の組の番号が、初めの字のものでない"));
            }
            if (item.script, item.upper) != (script, big) {
                return Ok(Some("区切りの種類か、大文字の扱いが違う"));
            }
            let mut found = synthesis(style, &selector, &font, face);
            for (mark, on) in [
                (marks::SMALL, small),
                (marks::WARN_COMPLEX, COMPLEX.contains(&script)),
                (marks::CURSIVE, CURSIVE.contains(&script)),
                (marks::LATER_BIDI, group.iter().any(|c| props(c.c).rtl())),
            ] {
                found |= if on { mark } else { 0 };
            }
            for (k, c) in (1usize..).zip(group) {
                let color = in_color(c.c, props(c.c).pictographic(), group.get(k).map(|n| n.c));
                found |= if color { marks::WARN_EMOJI } else { 0 };
            }
            match wanted.get_mut(item_no) {
                Some(all) => *all |= found,
                None => wanted.push(found)?,
            }
            start = end;
        }
    }
    if built_clusters.next().is_some() {
        return Ok(Some("まとまりの数が多い"));
    }
    if item_no.saturating_add(usize::from(!all.is_empty())) != built.items.items.len() {
        return Ok(Some("区切りの数が多い"));
    }
    if built.items.items.as_slice().iter().zip(wanted.as_slice()).any(|(i, &w)| i.marks != w) {
        return Ok(Some("区切りの印が、まとまりごとに見た印を合わせたものと違う"));
    }
    if !built.items.items.as_slice().iter().map(|i| u8::from(i.opens)).eq(opens.as_slice().iter().copied()) {
        return Ok(Some("続きの初めの印が、まとまりごとに見た答えと違う"));
    }
    if !built.items.items.as_slice().iter().map(|i| i.caps as u8).eq(ways.as_slice().iter().copied()) {
        return Ok(Some("大文字の描き方が、書体の答えと違う"));
    }
    if !built.items.items.as_slice().iter().map(|i| i.beside).eq(sides.as_slice().iter().copied()) {
        return Ok(Some("隣のまとまりも組む端が、まとまりごとに見た答えと違う"));
    }
    // 合わせ直すか：区切りごとに、並びで同じか後ろの書体の区切りへ両側に広げて、頭の 1 字のほかの記号を数える
    let ranks = ranks.as_slice();
    let opens = |k: usize| opens.as_slice().get(k).is_none_or(|&o| o == 1);
    let rank = |k: usize| ranks.get(k).map_or(0, |r| r.rank);
    for (k, item) in built.items.items.as_slice().iter().enumerate() {
        let (mut from, mut to) = (k, k);
        while !opens(from) && from.checked_sub(1).is_some_and(|before| rank(before) >= rank(k)) {
            from = from.saturating_sub(1);
        }
        while !opens(to.saturating_add(1)) && rank(to.saturating_add(1)) >= rank(k) {
            to = to.saturating_add(1);
        }
        let marks = ranks.get(from..=to).unwrap_or(&[]).iter().fold(0u32, |sum, r| sum.saturating_add(r.marks));
        if item.joins != (marks > ranks.get(from).map_or(0, |r| r.head)) {
            return Ok(Some("合わせ直すかが、両側に広げて記号を数えた答えと違う"));
        }
    }
    let small = built.items.items.as_slice().iter().filter(|i| i.marks & marks::SMALL != 0).count();
    out.small = out.small.saturating_add(small);
    Ok(None)
}

/// 合成の印。
fn synthesis(
    style: &TextStyle,
    selector: &FontSelector<'_, '_>,
    font: &crate::font::fallback::Font,
    face: FaceNo,
) -> u32 {
    let Some(f) = selector.style(face, font) else { return 0 };
    let bold = style.synth_weight && single(style.weight) > 500.0 && !(f.bold || f.reached);
    let leans = style.posture == Posture::Italic || (style.posture == Posture::Oblique && single(style.angle) != 0.0);
    let slant = style.synth_style && leans && !(f.sloped || f.slants);
    (if bold { marks::EMBOLDEN } else { 0 }) | if slant { marks::SLANT } else { 0 }
}

/// 正規化のあとの字：もとの字と正準に同じ・字形と印が書体のとおり・もとの字の番号がまとまりの中。隣のまとまりの字も同じに見る。
fn check_glyphs<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    input: &TextInput<'_>,
    built: &Built<'_>,
    out: &mut ItemOutcome,
) -> Result<Option<&'static str>, Error> {
    let cased = CasedText::new(budget, input)?;
    let all = built.items.clusters.as_slice();
    let mut from = 0u32;
    let items = built.items.items.as_slice().iter().zip(built.ends.as_slice()).zip(built.besides.as_slice());
    for ((item, &to), &Beside { before, after }) in items {
        let glyphs = (TextRange { from, to }).of(built.glyphs.as_slice());
        let (first, last) = (from.saturating_add(before), to.saturating_sub(after));
        let [head, own, tail] = [(from, first), (first, last), (last, to)]
            .map(|(from, to)| (TextRange { from, to }).of(built.glyphs.as_slice()));
        from = to;
        out.beside = out.beside.saturating_add(usize::from(before > 0 || after > 0));
        let Some(face) = set.face(item.face) else {
            if glyphs.iter().any(|g| g.glyph != GlyphId(0)) {
                return Ok(Some("書体がないのに、字形がある"));
            }
            continue;
        };
        let one = OneCluster { budget, set, input, cased: cased.as_ref(), item, face: &face };
        // 隣のまとまり
        let start_of = |k: u32| {
            let before = k.checked_sub(1).and_then(|k| all.get(usize::try_from(k).ok()?));
            before.map_or(0, |c| c.end)
        };
        for (side, here) in [(1, head), (2, tail)] {
            let k = if side == 1 { item.clusters.from.checked_sub(1) } else { Some(item.clusters.to) };
            let next = k.and_then(|k| Some((k, all.get(usize::try_from(k).ok()?)?)));
            let Some((k, next)) = next.filter(|_| item.beside & side != 0 && !item.single) else {
                if !here.is_empty() {
                    return Ok(Some("印のない端に、隣のまとまりの字がある"));
                }
                continue;
            };
            let range = TextRange { from: start_of(k), to: next.end };
            if here.is_empty() {
                // 足さないのは、この書体が 1 字も描けないときだけ
                let drawn = |c: char| -> Result<bool, Error> {
                    let shown = !props(c).ignorable() || c == '\u{3164}';
                    let control = matches!(props(c).category(), Category::Cc | Category::Zl | Category::Zp);
                    Ok(shown && !control && set.has(budget, item.face, c)?)
                };
                let mut any = false;
                match cased.as_ref().filter(|_| item.upper) {
                    Some(cased) => {
                        for c in cased.within(range) {
                            any |= drawn(c.c)?;
                        }
                    }
                    None => {
                        for c in range.of(input.chars) {
                            any |= drawn(c.c)?;
                        }
                    }
                }
                if any {
                    return Ok(Some("この書体が描ける隣のまとまりを足していない"));
                }
            } else if let Err(what) = one.check(range, Missing::Marks, None, here, out)? {
                return Ok(Some(what));
            }
        }
        let (mut start, mut rest, mut before) = (item.chars.from, own, None);
        for c in item.clusters.of(all) {
            let n = rest.iter().take_while(|g| g.source < c.end).count();
            let (here, after) = (rest.get(..n).unwrap_or(&[]), rest.get(n..).unwrap_or(&[]));
            match one.check(TextRange { from: start, to: c.end }, c.missing(), before, here, out)? {
                Ok(last) => before = last,
                Err(what) => return Ok(Some(what)),
            }
            (start, rest) = (c.end, after);
        }
        if !rest.is_empty() {
            return Ok(Some("区切りより後ろの字の字形がある"));
        }
    }
    Ok(None)
}

/// まとまり 1 つの、正規化のあとの字の確かめ。
struct OneCluster<'x, 'i, 'b> {
    budget: &'b Budget<'b>,
    set: &'x crate::FontSet,
    input: &'x TextInput<'i>,
    cased: Option<&'x CasedText<'b>>,
    item: &'x TextItem,
    face: &'x crate::font::basic::Face<'x>,
}

impl<'b> OneCluster<'_, '_, 'b> {
    /// まとまり `range` の字が `here` か。`before` は、前のまとまりの最後の番号。答えは、このまとまりの最後の番号。
    fn check(
        &self,
        range: TextRange,
        missing: Missing,
        before: Option<u32>,
        here: &[NormChar],
        out: &mut ItemOutcome,
    ) -> Result<Result<Option<u32>, &'static str>, Error> {
        let (budget, item) = (self.budget, self.item);
        // 声点は音節の前へ動き、異体字セレクタは消えることがある
        let counted =
            |c: &char| !matches!(c, '\u{302e}' | '\u{302f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
        let mut original: MVec<'b, char> = MVec::new(budget);
        let mut sources: MVec<'b, u32> = MVec::new(budget);
        match self.cased.filter(|_| item.upper) {
            Some(cased) => {
                for c in cased.within(range) {
                    original.push(c.c)?;
                    sources.push(c.source)?;
                }
            }
            None => {
                for (source, c) in (range.from..).zip(range.of(self.input.chars)) {
                    original.push(c.c)?;
                    sources.push(source)?;
                }
            }
        }
        let mut heads: MVec<'b, u32> = MVec::new(budget);
        let held = |c: char| self.set.has(budget, item.face, c);
        let kept = |source: u32, c: char| here.iter().any(|g| g.source == source && g.c == c);
        let texts = (original.as_slice(), sources.as_slice());
        naive_heads(texts, before, pretend_ways(item.face).aat, missing, held, kept, &mut heads)?;
        let (mut a, mut b): (MVec<'b, char>, MVec<'b, char>) = (MVec::new(budget), MVec::new(budget));
        nfd(budget, original.as_slice().iter().copied().filter(counted), &mut a)?;
        // 声点に添えた点線の丸は、もとの字にない（もとの字の番号は声点のもの）
        let written = |g: &NormChar| {
            let at = sources.as_slice().iter().position(|&s| s == g.source).and_then(|k| original.as_slice().get(k));
            at == Some(&g.c)
        };
        let added = |g: &NormChar| g.c == '\u{25cc}' && !written(g);
        for g in here.iter().filter(|g| added(g)) {
            // 並べ替えで離れることがあるので、隣とは限らない
            let tone = here.iter().any(|t| t.source == g.source && matches!(t.c, '\u{302e}' | '\u{302f}'));
            if !tone || item.script != Script::HANG || pretend_ways(item.face).aat {
                return Ok(Err("声点のない所に、点線の丸がある"));
            }
        }
        nfd(budget, here.iter().filter(|g| !added(g)).map(|g| g.c).filter(counted), &mut b)?;
        // 長く続く記号は並べ替えないので、正準の順なら塞がれる記号も合わさる。前へ出した記号も、同じクラスの後ろの記号の合成を塞がない（どちらも
        // `hb-shape` 15.2.0）。正準で同じクラスの記号とは違う所に並ぶ 3 字もあり、分けた「ำ」の輪は、記号の並びを切る。どれかがあれば、分け直すと
        // 入れ替わることがあるので、順を見ない
        let long = longest_run(budget, original.as_slice())? > MARK_LIMIT;
        let leads = matches!(&item.script.tag(), b"Arab" | b"Syrc")
            && !pretend_ways(item.face).aat
            && a.as_slice().iter().any(|&c| naive_lead(c));
        let apart = a.as_slice().iter().any(|c| matches!(c, '\u{f39}' | '\u{fc6}' | '\u{1a60}'));
        let ring = has_ring(item.face, original.as_slice());
        if long || leads || apart || ring {
            stable_sort(budget, a.as_mut_slice(), |a, b| a < b)?;
            stable_sort(budget, b.as_mut_slice(), |a, b| a < b)?;
        }
        if !same_letters(a.as_slice(), b.as_slice()) {
            return Ok(Err("正規化のあとの字が、もとの字と正準に同じでない"));
        }
        if missing != Missing::Base
            && let Some(what) = self.check_marks(original.as_slice(), here, missing, &mut out.marks)?
        {
            return Ok(Err(what));
        }
        // 分けた「ำ」の輪は、すぐ前に続く上の記号より前にある
        let above = |c: char| matches!(u32::from(c), 0xe31 | 0xe34..=0xe37 | 0xe47..=0xe4e | 0xeb1 | 0xeb4..=0xeb7 | 0xebb | 0xec8..=0xece);
        let at = |g: &NormChar| sources.as_slice().iter().position(|&s| s == g.source);
        for (mark, ring) in here.iter().zip(here.iter().skip(1)) {
            // 「ำ」との間に下の記号があったものは、並べ替えで輪のすぐ前に来ることがある
            let run = at(mark).zip(at(ring)).and_then(|(from, to)| original.as_slice().get(from..to));
            let next = run.is_some_and(|run| !run.is_empty() && run.iter().all(|&c| above(c)));
            if matches!(ring.c, '\u{e4d}' | '\u{ecd}') && !written(ring) && above(mark.c) && next {
                return Ok(Err("分けた「ำ」の輪が、上の記号の後ろにある"));
            }
        }
        // 輪は、上の記号のほかは飛び越えない：輪と「า」の間にあるのは、上の記号だけ（まとまりの全部を合成した形で見た字は、どれも頭の字の番号を
        // 持つので、もとの字が「ำ」のものだけを見る）
        let of_am = |g: &NormChar| {
            at(g).and_then(|k| original.as_slice().get(k)).is_some_and(|c| matches!(c, '\u{e33}' | '\u{eb3}'))
        };
        for (k, ring) in here.iter().enumerate().filter(|(_, g)| matches!(g.c, '\u{e4d}' | '\u{ecd}') && of_am(g)) {
            let after = || here.iter().skip(k).skip(1);
            let own = |g: &&NormChar| g.source == ring.source && matches!(g.c, '\u{e32}' | '\u{eb2}');
            if after().any(|g| own(&g)) && after().take_while(|g| !own(g)).any(|g| !above(g.c)) {
                return Ok(Err("分けた「ำ」の輪が、上の記号のほかの字を飛び越えている"));
            }
        }
        // 合わせ直さない区切りの字は、もとの字を分けていく途中のどれか（前置きの字に続くハングルの字母は、合わせる）
        let hangul = |g: &NormChar| matches!(g.c, '\u{ac00}'..='\u{d7a3}');
        for g in here.iter().filter(|g| !item.joins && item.script != Script::HANG && !added(g) && !hangul(g)) {
            let reached = |c: char| {
                let mut head = Some(c);
                while let Some(c) = head {
                    let next = decompose_step(c);
                    if c == g.c || next.is_some_and(|(_, tail)| tail == Some(g.c)) {
                        return true;
                    }
                    head = next.map(|n| n.0);
                }
                matches!((c, g.c), ('\u{e33}', '\u{e4d}' | '\u{e32}') | ('\u{eb3}', '\u{ecd}' | '\u{eb2}'))
            };
            let mut from = sources.as_slice().iter().zip(original.as_slice()).filter(|(s, _)| **s == g.source);
            if !from.any(|(_, &c)| reached(c)) {
                return Ok(Err("合わせ直さない区切りに、合わせた字がある"));
            }
        }
        // 合わせ直す区切りでは、書体が合成済みの字を持つ隣どうしが、分けたまま残らない（どの書体も持たないまとまりは、もとの字のまま）
        for (a, b) in here
            .iter()
            .zip(here.iter().skip(1))
            .filter(|_| item.joins && item.script != Script::HANG && missing != Missing::Base && !long)
        {
            if let Some(c) = compose(a.c, b.c)
                && !added(a)
                && self.set.has(budget, item.face, c)?
            {
                return Ok(Err("合わせ直す区切りに、分けたままの字がある"));
            }
        }
        let same = here.len() == original.len() && here.iter().zip(original.as_slice()).all(|(g, c)| g.c == *c);
        out.changed = out.changed.saturating_add(usize::from(!same));
        for g in here {
            if !(range.from..range.to).contains(&g.source) {
                return Ok(Err("もとの字の番号が、まとまりの外"));
            }
            let head = sources.as_slice().iter().position(|&s| s == g.source).and_then(|k| heads.get(k));
            if head != Some(&g.cluster) {
                return Ok(Err("位置を一緒に受ける続きの番号が違う"));
            }
            if missing == Missing::Nothing && g.flags & norm_flags::MISSING != 0 {
                return Ok(Err("書体の選びは全部を持つと答えたのに、書体にない字がある"));
            }
            let about = (missing, item.script.tag() == *b"Thai", item.opens);
            if let Some(what) = check_glyph(budget, self.set, item.face, self.face, about, g, &mut out.thai)? {
                return Ok(Err(what));
            }
        }
        Ok(Ok(heads.last().copied().or(before)))
    }

    /// 結合の記号の順と、U+034F の印の確かめ：分け切ったもとの字を、別の書き方（[`naive_marks`]）で並べて、`here` に残った記号の順と比べる。
    /// 書体にない字のうち、書体の選びが全部を持つと答えたもの（全部を合成した形で見るので、並べる組が変わる）と、分けて出るもの（分けきれない）が
    /// あるとき・動く字や消える字があるとき・分けた「ำ」の輪があるとき（並びを切る）は見ない。ハングルの区切りは、字を分け切らないので、長い並びと、
    /// 分けると記号だけになるクラス 0 の字（チベット文字の 3 つ）があれば見ない。
    /// U+034F の印も、ハングルの区切りでは見ない（分け切った並びと、分け切らない並びで、前後の記号が変わる）。
    fn check_marks(
        &self,
        original: &[char],
        here: &[NormChar],
        missing: Missing,
        seen: &mut usize,
    ) -> Result<Option<&'static str>, Error> {
        let budget = self.budget;
        let mut want: MVec<'b, u64> = MVec::new(budget);
        let hangul = self.item.script == Script::HANG;
        let deep = |c: &char| matches!(c, '\u{f73}' | '\u{f75}' | '\u{f81}');
        if has_ring(self.item.face, original)
            || hangul && (longest_run(budget, original)? > MARK_LIMIT || original.iter().any(deep))
        {
            return Ok(None);
        }
        let tag = if pretend_ways(self.item.face).aat { *b"Zyyy" } else { self.item.script.tag() };
        for &whole in original {
            let parts = decompose(whole);
            let parts = parts.as_slice();
            for &c in parts {
                let moves = matches!(c, '\u{302e}' | '\u{302f}') || is_selector(c);
                let apart = missing == Missing::Nothing || parts != [whole];
                if moves || apart && !self.set.has(budget, self.item.face, c)? {
                    return Ok(None);
                }
                want.push(u64::from(c))?;
            }
        }
        naive_marks(budget, tag, want.as_mut_slice())?;
        let mut left = want.as_slice().iter().map(|&w| naive_mark(w).0).filter(|&c| props(c).ccc() != 0);
        for g in here.iter().filter(|g| props(g.c).ccc() != 0) {
            if !decompose(g.c).as_slice().iter().all(|&c| left.any(|w| w == c)) {
                return Ok(Some("記号の順が、別の書き方と違う"));
            }
            *seen = seen.saturating_add(1);
        }
        let holds = |k: usize| {
            let rank = |k: Option<usize>| k.and_then(|k| want.as_slice().get(k)).map_or(0, |&w| naive_mark(w).1);
            let (before, after) = (rank(k.checked_sub(1)), rank(k.checked_add(1)));
            after != 0 && before > after
        };
        let joiners = want.as_slice().iter().enumerate().filter(|(_, w)| naive_mark(**w).0 == '\u{34f}');
        let marked = here.iter().filter(|g| g.c == '\u{34f}').map(|g| g.flags & norm_flags::HOLDS != 0);
        let same = marked.eq(joiners.map(|(k, _)| holds(k)));
        Ok((!same && !hangul).then_some("並べ替えを止める U+034F の印が、別の書き方と違う"))
    }
}

/// 並べ替える記号の並びの、長さの上限（`text::normalize::MARK_RUN` の写し）。
const MARK_LIMIT: usize = 32;

/// 異体字セレクタ（モンゴル文字の 4 つを除く）。
fn is_selector(c: char) -> bool {
    matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

/// 「ำ」（タイ文字・ラオ文字）を、輪と「า」に分けて組む書体か。
fn has_ring(face: FaceNo, text: &[char]) -> bool {
    !pretend_ways(face).aat && text.iter().any(|c| matches!(c, '\u{e33}' | '\u{eb3}'))
}

/// 分け切った `text` の中で、続く記号のいちばん長い並び。異体字セレクタは、記号と組になって消えることがあるので、ないものとして数える（多めになる）。
fn longest_run(budget: &Budget<'_>, text: &[char]) -> Result<usize, Error> {
    let (mut run, mut longest) = (0usize, 0);
    for &c in text.iter().filter(|&&c| !is_selector(c)) {
        budget.spend(cost::UNICODE_PROPS)?;
        for &c in decompose(c).as_slice() {
            run = if props(c).ccc() == 0 { 0 } else { run.saturating_add(1) };
            longest = longest.max(run);
        }
    }
    Ok(longest)
}

/// 前へ出す記号か（`text::normalize::leads_marks` の別の書き方）。
fn naive_lead(c: char) -> bool {
    matches!(
        u32::from(c),
        0x654 | 0x655 | 0x658 | 0x6dc | 0x6e3 | 0x6e7 | 0x6e8 | 0x8ca | 0x8cb | 0x8cd | 0x8ce | 0x8cf | 0x8d3 | 0x8f3
    )
}

/// [`naive_marks`] の答えの 1 つ：字と、並べる順位（0 は並べない字）。
fn naive_mark(w: u64) -> (char, u64) {
    let c = u32::try_from(w & 0x1f_ffff).ok().and_then(char::from_u32).unwrap_or(' ');
    (c, w >> 32 & 0xffff)
}

/// 記号の順の別の書き方：クラスの順の表から順位を決め、並びごとに、前へ出すかを先に決めて 1 度で並べる（[`MARK_LIMIT`] を超える並びは、書いた順の
/// まま）。`text` は字で、答えは [`naive_mark`] で読む。
fn naive_marks(budget: &Budget<'_>, script: [u8; 4], text: &mut [u64]) -> Result<(), Error> {
    const HEBREW: [u8; 16] = [24, 25, 21, 23, 19, 11, 12, 13, 15, 16, 17, 18, 10, 14, 20, 22];
    // U+0FC6 は、正準では下の記号（220）だが、前へ出す記号を止めず、ヘブライ文字の入れ替えにも当たらない
    let class = |w: u64| if naive_mark(w).0 == '\u{fc6}' { u8::MAX } else { props(naive_mark(w).0).ccc() };
    for w in text.iter_mut() {
        let class = class(*w);
        let rank = match HEBREW.iter().position(|&k| k == class) {
            Some(at) => (at as u64).saturating_mul(10).saturating_add(100),
            None if class == 33 => 265,
            None if class == 103 => 30,
            None if class == 84 => 40,
            None if class == 91 => 50,
            // チベット文字：U+0F39 は 129 の前、132 は 130 の前。U+0FC6 と、タイ・タム文字の U+1A60 は終わり
            None if naive_mark(*w).0 == '\u{f39}' => 1285,
            None if class == 132 => 1295,
            None if class == u8::MAX || naive_mark(*w).0 == '\u{1a60}' => 2_550,
            None => u64::from(class).saturating_mul(10),
        };
        *w |= rank << 32;
    }
    for run in text.split_mut(|&w| class(w) == 0).filter(|r| (1..=MARK_LIMIT).contains(&r.len())) {
        // 前へ出さない記号が出てからは、出さない
        let (mut below, mut above) = (matches!(&script, b"Arab" | b"Syrc"), matches!(&script, b"Arab" | b"Syrc"));
        for w in run.iter_mut() {
            let leads = naive_lead(naive_mark(*w).0);
            let place: u64 = match class(*w) {
                220 => {
                    below = below && leads;
                    if below { 0 } else { 2 }
                }
                230 => {
                    above = above && leads;
                    if above { 1 } else { 2 }
                }
                _ => 2,
            };
            if place < 2 {
                *w = *w & 0x1f_ffff | [250u64, 260].get(usize::try_from(place).unwrap_or(0)).map_or(0, |r| r << 32);
            }
            *w |= place << 48;
        }
        stable_sort(budget, run, |a, b| a >> 32 < b >> 32)?;
        if script == *b"Hebr" {
            let at = (2..run.len()).find(|&k| {
                let is = |back: usize, of: &[u8]| {
                    k.checked_sub(back).and_then(|k| run.get(k)).is_some_and(|&w| of.contains(&class(w)))
                };
                is(2, &[17, 18]) && is(1, &[10, 14]) && is(0, &[22, 220])
            });
            if let Some(at) = at
                && let Some([a, b]) = at.checked_sub(1).and_then(|k| run.get_mut(k..=at))
            {
                core::mem::swap(a, b);
            }
        }
    }
    Ok(())
}

/// 字ごとの、位置を一緒に受ける続きの番号（まとまり 1 つ。`texts` は字と、もとの字の番号）を、前から 1 字ずつ見て出す。`before` は前のまとまりの
/// 最後の番号、`kept` は、その字がそのままの形で残っているか。
fn naive_heads(
    (chars, sources): (&[char], &[u32]),
    before: Option<u32>,
    aat: bool,
    missing: Missing,
    held: impl Fn(char) -> Result<bool, Error>,
    kept: impl Fn(u32, char) -> bool,
    out: &mut MVec<'_, u32>,
) -> Result<(), Error> {
    let lead = |c: char| matches!(c, '\u{1100}'..='\u{115f}' | '\u{a960}'..='\u{a97c}');
    let vowel = |c: char| matches!(c, '\u{1160}'..='\u{11a7}' | '\u{d7b0}'..='\u{d7c6}');
    let tail = |c: char| matches!(c, '\u{11a8}'..='\u{11ff}' | '\u{d7cb}'..='\u{d7fb}');
    let open = |c: char| matches!(c, '\u{ac00}'..='\u{d7a3}') && u32::from(c).wrapping_sub(0xac00) % 28 == 0;
    let conjunct = |c: char| aat && props(c).conjunct() == Conjunct::Consonant;
    // 後ろの字と離れる前置きの字
    let prefix = |c: char| match c {
        '\u{600}'..='\u{605}'
        | '\u{6dd}'
        | '\u{70f}'
        | '\u{890}'
        | '\u{891}'
        | '\u{8e2}'
        | '\u{110bd}'
        | '\u{110cd}' => true,
        _ => aat && props(c).grapheme_break() == Break::Prepend,
    };
    let mut now = before;
    // 今の音節の、残りの字の数
    let mut inside = 0u32;
    for (k, (&c, &source)) in chars.iter().zip(sources).enumerate() {
        let next = |n: usize| k.checked_add(n).and_then(|k| chars.get(k)).copied().unwrap_or(' ');
        let hangul = lead(c) || vowel(c) || tail(c) || matches!(c, '\u{ac00}'..='\u{d7a3}');
        let own = if inside > 0 {
            inside = inside.saturating_sub(1);
            false
        } else if missing == Missing::Base {
            c == '\u{200c}'
                || conjunct(c)
                || matches!(c, '\u{e33}' | '\u{eb3}')
                || (hangul && (aat || !(vowel(c) || tail(c))))
                || (k == 0 && matches!(props(c).grapheme_break(), Break::V | Break::T))
        } else if hangul {
            if !aat && lead(c) && vowel(next(1)) {
                inside = if tail(next(2)) { 2 } else { 1 };
            } else if !aat && open(c) && tail(next(1)) {
                let index = u32::from(c).wrapping_sub(0xac00);
                let part = |first: u32, n: u32| char::from_u32(first.wrapping_add(n)).unwrap_or(' ');
                let (l, v) = (part(0x1100, index / 588), part(0x1161, index % 588 / 28));
                let whole = u32::from(next(1)).wrapping_sub(0x11a7);
                let joined = (1..28).contains(&whole) && held(part(u32::from(c), whole))?;
                inside = u32::from(joined || (held(l)? && held(v)? && held(c)?));
            }
            true
        } else if matches!(c, '\u{e33}' | '\u{eb3}') {
            kept(source, c)
        } else {
            c == '\u{200c}' || conjunct(c)
        };
        let sticks = props(c).category().is_mark()
            || matches!(props(c).grapheme_break(), Break::Extend | Break::Zwj | Break::SpacingMark);
        let goes_on = sticks || (k > 0 && !k.checked_sub(1).and_then(|k| chars.get(k)).is_some_and(|&b| prefix(b)));
        now = now.filter(|_| goes_on && !own).or(Some(source));
        out.push(now.unwrap_or(source))?;
    }
    Ok(())
}

/// 正準に分けた 2 つの並びが同じか。タイ文字の「ำ」とラオ文字の U+0EB3 は、輪と「า」に分かれることがある（輪は動くので見ない）。
fn same_letters(a: &[char], b: &[char]) -> bool {
    let kept = |c: &&char| !matches!(**c, '\u{e4d}' | '\u{ecd}');
    let plain = |c: &char| match *c {
        '\u{e33}' => '\u{e32}',
        '\u{eb3}' => '\u{eb2}',
        c => c,
    };
    a.iter().filter(kept).map(plain).eq(b.iter().filter(kept).map(plain))
}

/// 字 1 つの字形と印。
fn check_glyph(
    budget: &Budget<'_>,
    set: &crate::FontSet,
    no: FaceNo,
    face: &crate::font::basic::Face<'_>,
    (missing, in_thai, opens): (Missing, bool, bool),
    g: &NormChar,
    old_thai: &mut usize,
) -> Result<Option<&'static str>, Error> {
    let glyph = |c: char| -> Result<Option<GlyphId>, Error> {
        Ok(if set.has(budget, no, c)? { face.glyph(budget, c)? } else { None })
    };
    let p = props(g.c);
    // ハングルの埋め草と速記の制御は、見える字と同じ
    let filler = [0x115f, 0x1160, 0x3164, 0xffa0, 0x1bca0, 0x1bca1, 0x1bca2, 0x1bca3].contains(&u32::from(g.c));
    let unseen = p.ignorable() && !filler || matches!(p.category(), Category::Cc | Category::Zl | Category::Zp);
    if missing == Missing::Base {
        let want = (GlyphId(0), if unseen { norm_flags::HIDDEN } else { norm_flags::MISSING });
        return Ok(((g.glyph, g.flags) != want).then_some("基の字のないまとまりの字形が .notdef でない"));
    }
    let own = glyph(g.c)?;
    if matches!(g.c, '\u{2028}' | '\u{2029}') {
        let want = match glyph(' ')? {
            _ if own.is_some() && opens => 0,
            Some(_) => norm_flags::STAND_IN,
            None => norm_flags::HIDDEN,
        };
        if g.flags != want {
            return Ok(Some("行の区切りの字の描き方が違う"));
        }
    }
    // 並べ替えを止める印は [`OneCluster::check_marks`] が見る。付くのは U+034F だけ
    let flags = if g.c == '\u{34f}' { g.flags & !norm_flags::HOLDS } else { g.flags };
    Ok(match flags {
        0 => {
            // 異体字の組の字形は、書体の形 14 の表が決める
            let sequence = || {
                let selectors = ('\u{fe00}'..='\u{fe0f}').chain('\u{e0100}'..='\u{e01ef}');
                for s in selectors {
                    if face.variant(budget, g.c, s)? == crate::font::cmap::Variant::Glyph(g.glyph) {
                        return Ok(true);
                    }
                }
                Ok::<_, Error>(false)
            };
            // 古いタイ文字の書体（替えるのは、タイ文字の区切りだけ）
            let mut thai = || {
                let ways = pretend_ways(no);
                for form in ThaiForm::ALL.into_iter().filter(|_| in_thai && !ways.aat && !ways.thai) {
                    for c in thai_form(g.c, form).into_iter().flatten() {
                        if glyph(c)? == Some(g.glyph) {
                            *old_thai = old_thai.saturating_add(1);
                            return Ok(true);
                        }
                    }
                }
                Ok::<_, Error>(false)
            };
            (own != Some(g.glyph) && !sequence()? && !thai()?).then_some("字形が、書体の `cmap` と違う")
        }
        norm_flags::MISSING => {
            let lent = stand_in(g.c)
                .map_or(Ok(false), |s| Ok::<_, Error>(glyph(s.glyph[0])?.or(glyph(s.glyph[1])?).is_some()))?;
            (own.is_some() || lent || g.glyph != GlyphId(0) || unseen).then_some("書体にある字が、ないとされた")
        }
        norm_flags::HIDDEN => (!unseen || g.glyph != own.unwrap_or(GlyphId(0))).then_some("見える字が、幅 0 とされた"),
        norm_flags::STAND_IN => {
            let lent = match stand_in(g.c) {
                // 隣のまとまりの U+3000
                None if g.c == '\u{3000}' => glyph(' ')?,
                Some(s) => glyph(s.glyph[0])?.or(glyph(s.glyph[1])?),
                None => None,
            };
            let line = matches!(g.c, '\u{2028}' | '\u{2029}');
            (lent != Some(g.glyph) || (own.is_some() && !line)).then_some("代わりの空白の字形が違う")
        }
        _ => Some("印が 2 つ付いている"),
    })
}
