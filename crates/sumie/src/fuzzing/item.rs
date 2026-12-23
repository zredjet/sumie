//! 組版の区切りと正規化（M5 の単位 H）の確かめ（[`shape_items`]）と、道具が答えを読む口（[`text_items`]）。

use super::{Check, FontQuery, FontSlope, query_families};
use crate::budget::{Budget, CANCEL_INTERVAL};
use crate::cancel::{Cancel, Never};
use crate::error::{Error, Resource, Stage};
use crate::font::fallback::{Fallbacks, FontSelector, Missing};
use crate::font::select::FamilyNames;
use crate::font::spec::cjk_lang;
use crate::font::{FaceNo, GlyphId};
use crate::mem::{MVec, Plain};
use crate::text::book::StyleBook;
use crate::text::caps::CasedText;
use crate::text::input::{
    AdjustMetric, CapsVariant, Kerning, Posture, SpacingTrim, TextChar, TextInput, TextRange, TextRendering, TextStyle,
};
use crate::text::item::{COMPLEX, CURSIVE, TextItems, in_color};
use crate::text::normalize::{NormChar, Normalizer, ThaiForm, Ways, norm_flags, thai_form};
use crate::text::script::{MAX_BRACKETS, ORDER, ScriptRun, bracket, script_runs, wide_open};
use crate::text::shaped::marks;
use crate::text::space::stand_in;
use crate::text::trim::{Ink, Punct, PunctShapes, trimmed};
use crate::unicode::case::{CaseLang, upper};
use crate::unicode::cluster::clusters;
use crate::unicode::norm::nfd;
use crate::unicode::{Category, Script, props};

/// 値の組 1 つと、その字（`text` の中の続き 1 つ）。
#[derive(Debug, Clone, Copy)]
pub struct ItemSpan<'a> {
    /// 書体の指定・言語・字
    pub font: FontQuery<'a>,
    /// `font-variant-caps`（0 なし・1 small-caps・2 all-small-caps・3 petite-caps・4 all-petite-caps・5 unicase・6 titling-caps）
    pub caps: u8,
    /// `text-spacing-trim`（0 normal・1 space-all・2 trim-start）
    pub trim: u8,
    /// 組版に効くほかの値の代わり（`letter-spacing`）
    pub spacing: f64,
    /// `font-synthesis` が許すもの（太字・斜体・小型の大文字）
    pub synthesis: [bool; 3],
    /// `x` か `y` の付いた字（この続きの中の番号）
    pub placed: &'a [u32],
    /// 倍率が 1 でない文字の節の頭の字（同じ）
    pub apart: &'a [u32],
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
    /// 足りないもの（0 はない・1 は記号・2 は基の字）
    pub missing: u8,
    /// 区切りの文字の種類（ISO 15924 の名前）
    pub script: [u8; 4],
    /// 区切りの印（1 太字の合成・2 斜体の合成・4 縮めた大文字・8 右から左・32 並べ替えの要る字・64 カラーの絵文字・128 つながる文字）
    pub marks: u32,
    /// 大文字に写した字で組む・1 字ずつ組む
    pub upper: bool,
    pub single: bool,
    /// 隣の U+3000 を、空白の字形で一緒に組む（1 前・2 後ろ）
    pub blanks: u8,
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
    /// 縮めた大文字の区切り・詰める約物・合わせたか分けた字のあるまとまり・U+3000 と組む区切り・古いタイ文字の形の数
    pub small: usize,
    pub trimmed: usize,
    pub changed: usize,
    pub blanks: usize,
    pub thai: usize,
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
struct Text<'b> {
    chars: MVec<'b, TextChar>,
    styles: MVec<'b, TextStyle>,
    names: MVec<'b, u8>,
    ends: MVec<'b, u32>,
    langs: MVec<'b, u8>,
}

impl<'b> Text<'b> {
    fn new(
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
        };
        let at = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let mut before: Option<(&ItemSpan<'_>, [TextRange; 3])> = None;
        for (no, s) in (0u32..).zip(spans) {
            // 前の組と同じ名前と札は、同じ範囲を分け合う（3 つに 1 つは、中身の同じ写しにする）
            let shared = before.filter(|(b, _)| {
                no % 3 != 2 && b.font.families == s.font.families && b.font.language == s.font.language
            });
            let ranges = match shared {
                Some((_, ranges)) => ranges,
                None => {
                    let families = query_families(budget, s.font.families, &style.generic)?;
                    let from = [at(t.names.len())?, at(t.ends.len())?, at(t.langs.len())?];
                    t.names.append_slice(families.families().names)?;
                    t.ends.append_slice(families.families().ends)?;
                    t.langs.append_slice(s.font.language.as_bytes())?;
                    let [names, ends, langs] = from;
                    [
                        TextRange { from: names, to: at(t.names.len())? },
                        TextRange { from: ends, to: at(t.ends.len())? },
                        TextRange { from: langs, to: at(t.langs.len())? },
                    ]
                }
            };
            before = Some((s, ranges));
            let [names, name_ends, lang] = ranges;
            let (posture, angle) = match s.font.slope {
                FontSlope::Normal => (Posture::Normal, 0.0),
                FontSlope::Italic => (Posture::Italic, 0.0),
                FontSlope::Oblique(a) => (Posture::Oblique, a),
            };
            let [synth_weight, synth_style, synth_caps] = s.synthesis;
            t.styles.push(TextStyle {
                names,
                name_ends,
                lang,
                axes: TextRange::default(),
                features: TextRange::default(),
                weight: s.font.weight,
                stretch: s.font.stretch,
                angle,
                size: 16.0,
                letter_spacing: s.spacing,
                word_spacing: 0.0,
                adjust: 0.0,
                variants: 0,
                posture,
                kerning: Kerning::Auto,
                caps: match s.caps {
                    1 => CapsVariant::SmallCaps,
                    2 => CapsVariant::AllSmallCaps,
                    3 => CapsVariant::PetiteCaps,
                    4 => CapsVariant::AllPetiteCaps,
                    5 => CapsVariant::Unicase,
                    6 => CapsVariant::TitlingCaps,
                    _ => CapsVariant::Normal,
                },
                rendering: TextRendering::Auto,
                trim: match s.trim {
                    1 => SpacingTrim::SpaceAll,
                    2 => SpacingTrim::TrimStart,
                    _ => SpacingTrim::Normal,
                },
                adjust_metric: AdjustMetric::None,
                adjust_from_font: false,
                optical: true,
                synth_weight,
                synth_style,
                synth_caps,
                pad: 0,
            })?;
            for (k, &c) in (0u32..).zip(s.font.text) {
                t.chars.push(TextChar { c, style: no, placed: s.placed.contains(&k), pad: [0; 3] })?;
                let (placed, apart) = (s.placed.contains(&k), s.apart.contains(&k));
                t.chars.push(TextChar { c, style: no, placed, apart, pad: [0; 2] })?;
            }
        }
        Ok(t)
    }

    fn input(&self) -> TextInput<'_> {
        TextInput {
            chars: self.chars.as_slice(),
            styles: self.styles.as_slice(),
            names: self.names.as_slice(),
            name_ends: self.ends.as_slice(),
            langs: self.langs.as_slice(),
            axes: &[],
            features: &[],
        }
    }
}

/// 代わりの並び（[`FontSelector`] に渡す）。
struct FallbackLists<'b> {
    usual: FamilyNames<'b>,
    by_language: [FamilyNames<'b>; 4],
}

impl<'b> FallbackLists<'b> {
    fn new(budget: &'b Budget<'b>, style: &crate::StyleDefaults<'_>) -> Result<FallbackLists<'b>, Error> {
        let named = |l| FamilyNames::of(budget, l);
        let usual = named(style.fallback)?;
        let [ja, hans] = [named(style.fallback_ja)?, named(style.fallback_zh_hans)?];
        let [hant, ko] = [named(style.fallback_zh_hant)?, named(style.fallback_ko)?];
        Ok(FallbackLists { usual, by_language: [ja, hans, hant, ko] })
    }

    fn all(&self) -> Fallbacks<'_> {
        Fallbacks { usual: self.usual.families(), by_language: self.by_language.each_ref().map(FamilyNames::families) }
    }
}

/// 試しの「書体が大文字の feature を持つか」（本物は、書体の置き換えの表が決める）。
fn pretend_caps(face: FaceNo, script: Script) -> bool {
    face.0.wrapping_add(u32::from(script.number())) % 4 == 0
}

/// 区切りごとの、正規化のあとの字の始まり。
struct Built<'b> {
    items: TextItems<'b>,
    glyphs: MVec<'b, NormChar>,
    ends: MVec<'b, u32>,
}

/// 試しの書体の組み方（本物は、書体の表と文字の種類が決める）。
fn pretend_ways(face: FaceNo) -> Ways {
    Ways { aat: face.0 % 4 == 3, thai: face.0 % 2 == 1 }
}

/// 区切って正規化する。`caps` は書体が大文字の feature を持つか、`ways` は書体の組み方。
fn build_items<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    lists: &FallbackLists<'_>,
    input: &TextInput<'_>,
    caps: fn(FaceNo, Script) -> bool,
    ways: fn(FaceNo) -> Ways,
) -> Result<Built<'b>, Error> {
    let (mut selector, mut book) = (FontSelector::new(budget, set, lists.all()), StyleBook::new(budget));
    let items = TextItems::new(budget, input, set, &mut selector, &mut book, |q| Ok(caps(q.face, q.script)))?;
    let mut out = Built { items, glyphs: MVec::new(budget), ends: MVec::new(budget) };
    let mut normalizer = Normalizer::new(budget, set);
    for i in out.items.items.as_slice() {
        out.items.normalize(input, i, ways(i.face), &mut normalizer, &mut out.glyphs)?;
        out.ends.push(u32::try_from(out.glyphs.len()).map_err(|_| budget.too_large())?)?;
    }
    Ok(out)
}

/// 区切って正規化し、まとまりごとの答えと、組む前の字を渡す（道具と、手元の照らしが読む）。`caps` は、大文字の feature を書体が持つと
/// みるか。払った手間と、数えた確保の山を返す。
pub fn text_items(
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    caps: bool,
    part: &mut dyn FnMut(ItemPart),
    glyph: &mut dyn FnMut(ItemGlyph),
) -> Result<(u64, u64), Error> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let (text, lists) = (Text::new(&budget, style, spans)?, FallbackLists::new(&budget, style)?);
    let input = text.input();
    let built = build_items(&budget, set, &lists, &input, if caps { |_, _| true } else { |_, _| false }, |_| Ways {
        aat: false,
        thai: true,
    })?;
    let mut from = 0u32;
    for ((no, item), &to) in (0u32..).zip(built.items.items.as_slice()).zip(built.ends.as_slice()) {
        let mut start = item.chars.from;
        for c in item.clusters.of(built.items.clusters.as_slice()) {
            part(ItemPart {
                start,
                end: c.end,
                item: no,
                face: item.face.0,
                missing: c.missing() as u8,
                script: item.script.tag(),
                marks: item.marks,
                upper: item.upper,
                single: item.single,
                blanks: item.blanks,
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
        blanks: 0,
        thai: 0,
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

/// 区切り・正規化・約物の印の手間の上限：字と値の組の数（書体の数だけ、選ぶ手間が増える）と、置き場の長さの和。置き場は 1 度しか読まない。係数は、
/// 乱数の文での最大の 1.5 倍ほど。
fn item_work_limit(input: &TextInput<'_>, faces: usize) -> u64 {
    let units = (input.chars.len() as u64).saturating_add(input.styles.len() as u64).saturating_add(1);
    let bytes = [input.names.len(), input.name_ends.len().saturating_mul(4), input.langs.len()];
    let bytes = bytes.into_iter().fold(0u64, |sum, n| sum.saturating_add(n as u64));
    let each = 4_000u64.saturating_add((faces as u64).saturating_mul(200));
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
    let built = build_items(budget, set, &lists, &input, pretend_caps, pretend_ways)?;
    let marks = check_trims(budget, &input, out)?;
    out.chars = input.chars.len();
    out.clusters = built.items.clusters.len();
    out.items = built.items.items.len();
    out.glyphs = built.glyphs.len();
    if let Some(what) = marks {
        return Ok(Check::Violation(what));
    }
    if budget.work() > item_work_limit(&input, set.faces().len()) {
        return Ok(Check::Violation("組版の区切りの手間が、字と名前の長さに比例する上限を超えた"));
    }
    let scripts = naive_scripts(again, input.chars)?;
    let mut real: MVec<'b, ScriptRun> = MVec::new(again);
    script_runs(again, input.chars, |c| c.c, &mut real)?;
    if real.as_slice() != scripts.as_slice() {
        return Ok(Check::Violation("文字の種類の区切りが、候補を並べて持つ別の書き方と違う"));
    }
    if let Some(what) = check_items(again, set, &lists, &input, scripts.as_slice(), &built, out)? {
        return Ok(Check::Violation(what));
    }
    Ok(check_glyphs(again, set, &input, &built, out)?.map_or(Check::Ok, Check::Violation))
}

/// 文字の種類の区切りの別の書き方：候補を並びのまま持ち、開き括弧は全部を並べて後ろから探す。
fn naive_scripts<'b>(budget: &'b Budget<'b>, chars: &[TextChar]) -> Result<MVec<'b, ScriptRun>, Error> {
    let mut out: MVec<'b, ScriptRun> = MVec::new(budget);
    let end = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
    let latin = |c: char| u32::from(c) < 0x100 || (0x2010..0x2028).contains(&u32::from(c)) || c == '\u{fffc}';
    if chars.iter().all(|c| latin(c.c)) {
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
    out: &mut ItemOutcome,
) -> Result<Option<&'static str>, Error> {
    let marks = trimmed(budget, input, pretend_shapes)?;
    if marks.len() != input.chars.len() {
        return Ok(Some("詰める印の数が、字の数と違う"));
    }
    let later = input.chars.iter().skip(1).any(|c| c.placed);
    for (i, (&mark, c)) in marks.as_slice().iter().zip(input.chars).enumerate() {
        let shapes = pretend_shapes(i)?;
        // 隣の字の、この字の書体での分類（`x`・`y` の境の向こうは見ない）
        let seen = |k: Option<usize>, edge: Option<usize>| {
            let edge = edge.and_then(|e| input.chars.get(e)).is_none_or(|e| e.placed);
            let c = k.and_then(|k| input.chars.get(k)).filter(|_| !edge);
            c.map_or(Punct::None, |c| shapes.classify(c.c))
        };
        let (before, after) = (seen(i.checked_sub(1), Some(i)), seen(i.checked_add(1), i.checked_add(1)));
        let value = input.style(c.style).map(|s| s.trim);
        let head = i == 0
            && value == Some(SpacingTrim::TrimStart)
            && !later
            && (matches!(c.c, '“' | '‘') || Punct::WideOpen == pretend_shapes(0)?.classify(c.c));
        let want = value != Some(SpacingTrim::SpaceAll)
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

/// 値の組の中身が同じか（番号を付けずに、中身を直に比べる）。
fn same_content(input: &TextInput<'_>, a: &TextStyle, b: &TextStyle) -> bool {
    a.fixed() == b.fixed()
        && input.lang(a).eq_ignore_ascii_case(input.lang(b))
        && a.names.of(input.names) == b.names.of(input.names)
        && a.name_ends.of(input.name_ends) == b.name_ends.of(input.name_ends)
        && input.axes(a) == input.axes(b)
        && input.features(a) == input.features(b)
}

/// 区切りを、まとまりごとに覚えを捨てて選び直した答えと照らす。
fn check_items<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    lists: &FallbackLists<'_>,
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
    let split = |c: &TextChar| c.placed || c.apart;
    // 値の組の中身が同じ続きを、`placed` と `apart` の字の前でも切ってから、まとまりに分ける
    let mut want: MVec<'b, u32> = MVec::new(budget);
    let mut from = 0usize;
    while from < input.chars.len() {
        let mut to = from.saturating_add(1);
        while input.chars.get(to).is_some_and(|c| !split(c)) && same_style(from, to) {
            to = to.saturating_add(1);
        }
        let mut found = MVec::new(budget);
        clusters(budget, input.chars.get(from..to).unwrap_or(&[]).iter().map(|c| c.c), &mut found)?;
        for c in found.as_slice() {
            want.push(u32::try_from(from).unwrap_or(u32::MAX).saturating_add(c.end))?;
        }
        from = to;
    }
    let all = built.items.clusters.as_slice();
    if all.len() != want.len() || all.iter().zip(want.as_slice()).any(|(c, &w)| c.end != w) {
        return Ok(Some("まとまりが、切れ目ごとに UAX #29 で分けた答えと違う"));
    }
    // 続けて組まない字か（全体の頭も）
    let is_cut = |i: usize| {
        i.checked_sub(1).is_none_or(|before| !same_style(before, i))
            || input.chars.get(i).is_none_or(split)
            || scripts.iter().any(|r| usize::try_from(r.end) == Ok(i))
    };
    // 区切りごとの、まとまりの印を合わせたものと、U+3000 の印
    let mut wanted: MVec<'b, u32> = MVec::new(budget);
    let mut blanks: MVec<'b, u8> = MVec::new(budget);
    // 前のまとまりの、書体・縮めるか・大文字か・種類と、区切りの番号
    let mut last: Option<(usize, FaceNo, bool, bool, Script)> = None;
    let (mut start, mut item_no, mut chars) = (0usize, 0usize, MVec::new(budget));
    for (k, c) in all.iter().enumerate() {
        let end = usize::try_from(c.end).unwrap_or(usize::MAX);
        let script = scripts.iter().find(|r| usize::try_from(r.end).is_ok_and(|e| e > start)).map(|r| r.script);
        let script = script.unwrap_or(Script::COMMON);
        let group = input.chars.get(start..end).unwrap_or(&[]);
        let Some(style) = group.first().and_then(|c| input.style(c.style)) else {
            return Ok(Some("まとまりの字か値の組が引けない"));
        };
        chars.clear();
        for c in group {
            chars.push(c.c)?;
        }
        let mut selector = FontSelector::new(budget, set, lists.all());
        let font = selector.font(&input.spec(style, cjk_lang(budget, input.lang(style))?))?;
        let mut pick = selector.pick(&font, chars.as_slice())?;
        let lang = CaseLang::of(input.lang(style));
        // 頭の結合の記号は、続けて組む字のうち、初めの記号でない字に従う
        let mut lead = start;
        while is_cut(start) && input.chars.get(lead).is_some_and(|c| props(c.c).ccc() > 0) {
            lead = lead.saturating_add(1);
            if is_cut(lead) {
                lead = usize::MAX;
            }
        }
        let lead = input.chars.get(lead).map(|c| c.c);
        let changes = lead.is_some_and(|c| upper(c, lang).as_slice() != [c]);
        let own = style.synth_caps && !pretend_caps(pick.face, script) && lead.is_some();
        // （大文字に写す、縮める）
        let (big, small) = match style.caps {
            CapsVariant::SmallCaps | CapsVariant::PetiteCaps if own => (changes, changes),
            CapsVariant::AllSmallCaps | CapsVariant::AllPetiteCaps if own => (changes, true),
            CapsVariant::Unicase if own => (false, !changes),
            _ => (false, false),
        };
        if big {
            let number = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
            let range = TextRange { from: number(start), to: number(end) };
            let Some(cased) = &cased else {
                return Ok(Some("大文字に写す字があるのに、写したものがない"));
            };
            chars.clear();
            for c in cased.within(range) {
                chars.push(c.c)?;
            }
            // ギリシャ語でなければ、字ごとの写しをつないだもの
            if !input.lang(style).get(..2).is_some_and(|l| l.eq_ignore_ascii_case(b"el")) {
                let mut plain = MVec::new(budget);
                for c in group {
                    plain.append_slice(upper(c.c, lang).as_slice())?;
                }
                if plain.as_slice() != chars.as_slice() {
                    return Ok(Some("大文字に写した字が、字ごとの写しと違う"));
                }
            }
            pick = selector.pick(&font, chars.as_slice())?;
        }
        // 書体のほかは続けて組める、前のまとまり
        let near = last.filter(|&(_, _, s, b, sc)| !is_cut(start) && (s, b, sc) == (small, big, script));
        let joined = last.is_none() || near.is_some_and(|l| l.1 == pick.face);
        if !joined {
            item_no = item_no.saturating_add(1);
        }
        if let Some((before, face, ..)) = near.filter(|_| !joined) {
            // 主な書体が描くか、U+3000 の書体も持つまとまりなら、空白の字形と一緒に組む
            let first = |face: FaceNo, blank: FaceNo, from: usize, to: usize| -> Result<bool, Error> {
                let mut all = true;
                for c in input.chars.get(from..to).unwrap_or(&[]) {
                    all &= set.has(budget, blank, c.c)?;
                }
                Ok(all || face == font.main)
            };
            let blank = |i: Option<usize>| i.and_then(|i| input.chars.get(i)).is_some_and(|c| c.c == '\u{3000}');
            if blank(Some(start)) && first(face, pick.face, before, start)? {
                match blanks.last_mut() {
                    Some(b) => *b |= 2,
                    None => return Ok(Some("前の区切りがない")),
                }
            }
            let two = blank(start.checked_sub(1)) && first(pick.face, face, start, end)?;
            blanks.push(u8::from(two))?;
        } else if blanks.len() <= item_no {
            blanks.push(0)?;
        }
        let Some(item) = built.items.items.get(item_no) else { return Ok(Some("区切りの数が足りない")) };
        let inside = usize::try_from(item.clusters.from).is_ok_and(|a| a <= k)
            && usize::try_from(item.clusters.to).is_ok_and(|b| k < b);
        if !inside {
            return Ok(Some("区切りの境が、まとまりごとに見た答えと違う"));
        }
        if (item.face, c.missing()) != (pick.face, pick.missing) {
            return Ok(Some("区切りの書体が、覚えを捨てて選んだ答えと違う"));
        }
        if (item.script, item.upper) != (script, big) {
            return Ok(Some("区切りの種類か、大文字の扱いが違う"));
        }
        let mut found = synthesis(style, &selector, &font, pick.face);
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
        last = Some((start, pick.face, small, big, script));
        start = end;
    }
    if item_no.saturating_add(usize::from(!all.is_empty())) != built.items.items.len() {
        return Ok(Some("区切りの数が多い"));
    }
    if built.items.items.as_slice().iter().zip(wanted.as_slice()).any(|(i, &w)| i.marks != w) {
        return Ok(Some("区切りの印が、まとまりごとに見た印を合わせたものと違う"));
    }
    if !built.items.items.as_slice().iter().map(|i| i.blanks).eq(blanks.as_slice().iter().copied()) {
        return Ok(Some("U+3000 の隣の印が、まとまりごとに見た答えと違う"));
    }
    let small = built.items.items.as_slice().iter().filter(|i| i.marks & marks::SMALL != 0).count();
    out.small = out.small.saturating_add(small);
    out.blanks = out.blanks.saturating_add(blanks.as_slice().iter().filter(|&&b| b != 0).count());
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
    let bold = style.synth_weight && style.weight > 500.0 && !(f.bold || f.reached);
    let leans = style.posture == Posture::Italic || (style.posture == Posture::Oblique && style.angle != 0.0);
    let slant = style.synth_style && leans && !(f.sloped || f.slants);
    (if bold { marks::EMBOLDEN } else { 0 }) | if slant { marks::SLANT } else { 0 }
}

/// 正規化のあとの字：もとの字と正準に同じ・字形と印が書体のとおり・もとの字の番号がまとまりの中。
fn check_glyphs<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    input: &TextInput<'_>,
    built: &Built<'_>,
    out: &mut ItemOutcome,
) -> Result<Option<&'static str>, Error> {
    let cased = CasedText::new(budget, input)?;
    // 声点は音節の前へ動き、異体字セレクタは消えることがある
    let counted =
        |c: &char| !matches!(c, '\u{302e}' | '\u{302f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
    let mut from = 0u32;
    for (item, &to) in built.items.items.as_slice().iter().zip(built.ends.as_slice()) {
        let glyphs = (TextRange { from, to }).of(built.glyphs.as_slice());
        from = to;
        let Some(face) = set.face(item.face) else {
            if glyphs.iter().any(|g| g.glyph != GlyphId(0)) {
                return Ok(Some("書体がないのに、字形がある"));
            }
            continue;
        };
        let (mut start, mut rest) = (item.chars.from, glyphs);
        for c in item.clusters.of(built.items.clusters.as_slice()) {
            let range = TextRange { from: start, to: c.end };
            let n = rest.iter().take_while(|g| g.source < c.end).count();
            let (here, after) = (rest.get(..n).unwrap_or(&[]), rest.get(n..).unwrap_or(&[]));
            (start, rest) = (c.end, after);
            let (mut a, mut b): (MVec<'b, char>, MVec<'b, char>) = (MVec::new(budget), MVec::new(budget));
            let mut original: MVec<'b, char> = MVec::new(budget);
            match cased.as_ref().filter(|_| item.upper) {
                Some(cased) => {
                    for c in cased.within(range) {
                        original.push(c.c)?;
                    }
                }
                None => {
                    for c in range.of(input.chars) {
                        original.push(c.c)?;
                    }
                }
            }
            nfd(budget, original.as_slice().iter().copied().filter(counted), &mut a)?;
            nfd(budget, here.iter().map(|g| g.c).filter(counted), &mut b)?;
            if !same_letters(a.as_slice(), b.as_slice()) {
                return Ok(Some("正規化のあとの字が、もとの字と正準に同じでない"));
            }
            let same = here.len() == original.len() && here.iter().zip(original.as_slice()).all(|(g, c)| g.c == *c);
            out.changed = out.changed.saturating_add(usize::from(!same));
            for g in here {
                let first = here.first().map_or(0, |g| g.cluster);
                if g.cluster != first || !(range.from..range.to).contains(&g.source) || first > g.source {
                    return Ok(Some("もとの字の番号が、まとまりの外"));
                }
                if let Some(what) = check_glyph(budget, set, item.face, &face, c.missing(), g, &mut out.thai)? {
                    return Ok(Some(what));
                }
            }
        }
        if !rest.is_empty() {
            return Ok(Some("区切りより後ろの字の字形がある"));
        }
    }
    Ok(None)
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
    missing: Missing,
    g: &NormChar,
    old_thai: &mut usize,
) -> Result<Option<&'static str>, Error> {
    let glyph = |c: char| -> Result<Option<GlyphId>, Error> {
        Ok(if set.has(budget, no, c)? { face.glyph(budget, c)? } else { None })
    };
    let p = props(g.c);
    let unseen = p.ignorable() || matches!(p.category(), Category::Cc | Category::Zl | Category::Zp);
    if missing == Missing::Base {
        let want = (GlyphId(0), if unseen { norm_flags::HIDDEN } else { norm_flags::MISSING });
        return Ok(((g.glyph, g.flags) != want).then_some("基の字のないまとまりの字形が .notdef でない"));
    }
    let own = glyph(g.c)?;
    Ok(match g.flags {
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
                for form in ThaiForm::ALL.into_iter().filter(|_| !ways.aat && !ways.thai) {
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
                Some(s) => glyph(s.glyph[0])?.or(glyph(s.glyph[1])?),
                None => None,
            };
            let line = matches!(g.c, '\u{2028}' | '\u{2029}');
            (lent != Some(g.glyph) || (own.is_some() && !line)).then_some("代わりの空白の字形が違う")
        }
        _ => Some("印が 2 つ付いている"),
    })
}
