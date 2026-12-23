//! 組版の通し（M5 の単位 H）：`text` 1 つ分を、書体選びから字形の並びまで組む口（[`shape_spans`]）と、その確かめ（[`shape_texts`]）。

use super::Check;
use super::item::{FallbackLists, ItemSpan, Text};
use crate::budget::{Budget, CANCEL_INTERVAL};
use crate::cancel::{Cancel, Never};
use crate::error::{Error, Resource, Stage};
use crate::font::CoordsNo;
use crate::font::fallback::FontSelector;
use crate::font::var::Variations;
use crate::text::book::StyleBook;
use crate::text::input::TextInput;
use crate::text::shape::{Shaper, TextDocs};
use crate::text::shaped::{ShapedText, glyph_flags, marks};
use crate::text::steps::glyph_limit;

/// 続けて描く字形の並び 1 つ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanRun {
    /// 全体の字の中の始まりと終わり
    pub start: u32,
    pub end: u32,
    pub face: u32,
    /// 可変の座標の番号（0 は既定の実体）
    pub coords: u32,
    /// 初めの字の値の組の番号
    pub style: u32,
    /// `text::shaped` の `marks` のビット
    pub marks: u32,
    /// 送りとずれの、1 em
    pub em: u32,
    /// 文字の大きさに掛ける倍率
    pub scale: f64,
    /// `trak` の量
    pub track: f64,
}

/// 字形 1 つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpanGlyph {
    /// 並びの番号
    pub run: u32,
    pub glyph: u16,
    /// `text::shaped` の `glyph_flags` のビット
    pub flags: u16,
    pub cluster: u32,
    pub source: u32,
    pub advance: [i32; 2],
    pub offset: [i32; 2],
    /// この字形までに `trak` の量を足す回数
    pub tracks: u32,
}

/// [`shape_texts`] の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeOutcome {
    pub check: Check,
    pub chars: usize,
    pub runs: usize,
    pub glyphs: usize,
    /// 頭打ちに当たった並び・M6 で描く並び・足りない字の字形・ほかの字形からずらした字形の数
    pub capped: usize,
    pub later: usize,
    pub missing: usize,
    pub shifted: usize,
    /// 数えた確保の山・合計・回数（入力の置き場を含む）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    /// 払った手間（1 度目の組みの分だけ）
    pub work: u64,
    /// 中止で止まったか
    pub cancelled: bool,
}

/// 組む相手の表を作って、`f` を呼ぶ。
fn with_docs<'a, 'b, T>(
    budget: &'b Budget<'b>,
    set: &'a crate::FontSet,
    lists: &'a FallbackLists<'_>,
    f: impl FnOnce(&mut Shaper<'a, 'b>, &mut TextDocs<'_, 'a, 'b>) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut docs = TextDocs {
        selector: &mut FontSelector::new(budget, set, lists.all()),
        book: &mut StyleBook::new(budget),
        variations: &mut Variations::new(budget),
    };
    f(&mut Shaper::new(budget, set), &mut docs)
}

/// `text` 1 つ分を、書体選びから通しで組み、並びと字形を渡す（道具が Chrome と照らす）。払った手間と、数えた確保の山を返す。
pub fn shape_spans(
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    run: &mut dyn FnMut(SpanRun),
    glyph: &mut dyn FnMut(SpanGlyph),
) -> Result<(u64, u64), Error> {
    let own = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let (text, lists) = (Text::new(&own, style, spans)?, FallbackLists::new(&own, style)?);
    with_docs(&budget, set, &lists, |shaper, docs| {
        let shaped = shaper.shape_text(docs, &text.input())?;
        for (no, r) in (0u32..).zip(shaped.runs.as_slice()) {
            run(SpanRun {
                start: r.chars.from,
                end: r.chars.to,
                face: r.face.0,
                coords: r.coords.0,
                style: r.style,
                marks: r.marks,
                em: r.em,
                scale: r.scale,
                track: r.track,
            });
            for g in r.glyphs.of(shaped.glyphs.as_slice()) {
                glyph(SpanGlyph {
                    run: no,
                    glyph: g.id.0,
                    flags: g.flags,
                    cluster: g.cluster,
                    source: g.source,
                    advance: [g.pos.x_advance, g.pos.y_advance],
                    offset: [g.pos.x_offset, g.pos.y_offset],
                    tracks: g.tracks,
                });
            }
        }
        Ok(())
    })?;
    Ok((budget.work(), budget.peak()))
}

/// `text` 1 つ分を通しで 2 度組んで（2 度目は、覚えのある組み手で）、確かめる（対象 `shape`）：
///
/// - 並びは、字の順に隙間も重なりもなく、字の全部を覆う（書体が 1 つもなければ、並びはない）。まとまりは小さい順で、自分の並びの字を指す
/// - 字形の数は頭打ちの内。倍率・量は有限
/// - 覚えがあってもなくても、答えは同じ
/// - 勘定が崩れない・1 回の払いが中止の間隔の内
pub fn shape_texts(set: &crate::FontSet, style: &crate::StyleDefaults<'_>, spans: &[ItemSpan<'_>]) -> ShapeOutcome {
    shape_texts_with(set, style, spans, &Never)
}

/// [`shape_texts`] を、渡した中止の印で回す。
pub fn shape_texts_with(
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    cancel: &dyn Cancel,
) -> ShapeOutcome {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, cancel);
    let mut out = ShapeOutcome {
        check: Check::Ok,
        chars: 0,
        runs: 0,
        glyphs: 0,
        capped: 0,
        later: 0,
        missing: 0,
        shifted: 0,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
    match run_shape_texts(&budget, set, style, spans, &mut out) {
        Ok(c) => out.check = c,
        Err(Error::Cancelled) => out.cancelled = true,
        Err(Error::Limit(l)) if l.resource == Resource::Allocator => {}
        Err(_) => out.check = Check::Violation("上限がないのに、組版が誤りを返した"),
    }
    if out.check == Check::Ok {
        if budget.over_released() || budget.bytes() != 0 {
            out.check = Check::Violation("組版で、数えた量と返した量が違う");
        } else if budget.max_spend() >= CANCEL_INTERVAL {
            out.check = Check::Violation("組版の 1 回の払いが中止の間隔以上");
        }
    }
    let (total, count) = budget.charged();
    ShapeOutcome { counted_peak: budget.peak(), charged_total: total, charges: count, ..out }
}

fn run_shape_texts<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    style: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    out: &mut ShapeOutcome,
) -> Result<Check, Error> {
    let (text, lists) = (Text::new(budget, style, spans)?, FallbackLists::new(budget, style)?);
    let input = text.input();
    with_docs(budget, set, &lists, |shaper, docs| {
        let before = budget.work();
        let shaped = shaper.shape_text(docs, &input)?;
        out.work = budget.work().saturating_sub(before);
        if let Some(what) = broken(set, &input, &shaped, out) {
            return Ok(Check::Violation(what));
        }
        let again = shaper.shape_text(docs, &input)?;
        if again.glyphs.as_slice() != shaped.glyphs.as_slice() || again.runs.as_slice() != shaped.runs.as_slice() {
            return Ok(Check::Violation("組み手の覚えで、組みが変わった"));
        }
        Ok(Check::Ok)
    })
}

/// 並びと字形の決まりの、破れた所。
fn broken(
    set: &crate::FontSet,
    input: &TextInput<'_>,
    shaped: &ShapedText<'_>,
    out: &mut ShapeOutcome,
) -> Option<&'static str> {
    let (mut chars, mut glyphs) = (0u32, 0u32);
    (out.chars, out.runs, out.glyphs) = (input.chars.len(), shaped.runs.len(), shaped.glyphs.len());
    for r in shaped.runs.as_slice() {
        if r.chars.from != chars || r.chars.to <= chars || r.glyphs.from != glyphs || r.glyphs.to < glyphs {
            return Some("並びに、隙間か重なりがある");
        }
        (chars, glyphs) = (r.chars.to, r.glyphs.to);
        if set.record(r.face).is_none() {
            return Some("並びの書体が、集まりにない");
        }
        if input.style(r.style).is_none() || r.em == 0 {
            return Some("並びの値の組か、1 em の大きさがおかしい");
        }
        if !(r.scale.is_finite() && r.scale >= 0.0 && r.track.is_finite()) {
            return Some("並びの倍率か、`trak` の量がおかしい");
        }
        if r.coords != CoordsNo(0) && set.face(r.face).is_none_or(|f| f.fvar().is_none()) {
            return Some("可変でない書体に、座標が付いている");
        }
        out.capped = out.capped.saturating_add(usize::from(r.marks & marks::CAPPED != 0));
        let later = marks::LATER_BIDI | marks::LATER_REORDER;
        out.later = out.later.saturating_add(usize::from(r.marks & later != 0));
        let mut cluster = r.chars.from;
        let mut count = 0usize;
        for g in r.glyphs.of(shaped.glyphs.as_slice()) {
            if g.cluster < cluster || g.cluster >= r.chars.to {
                return Some("字形のまとまりが、小さい順でないか、並びの外");
            }
            cluster = g.cluster;
            count = count.saturating_add(1);
            out.missing = out.missing.saturating_add(usize::from(g.flags & glyph_flags::MISSING != 0));
            out.shifted = out.shifted.saturating_add(usize::from(g.pos.x_offset != 0 || g.pos.y_offset != 0));
        }
        // 1 字ずつ組む並びは、字ごとに頭打ちがある
        let each = usize::try_from(r.chars.to.saturating_sub(r.chars.from)).unwrap_or(usize::MAX);
        if count > glyph_limit(1).saturating_mul(each) {
            return Some("字形の数が、頭打ちを超えた");
        }
        // 付いた先が、隣の書体の側の字形（この並びにない）のこともある
        let all = glyph_limit(input.chars.len().try_into().unwrap_or(u64::MAX));
        if r.glyphs.of(shaped.glyphs.as_slice()).iter().any(|g| usize::try_from(g.tracks).is_ok_and(|n| n > all)) {
            return Some("`trak` の量を足す回数が、ありうる字形の数より多い");
        }
    }
    // 書体が 1 つもなければ、並びは出ない
    let whole = u32::try_from(input.chars.len()).ok() == Some(chars) || set.is_empty() && chars == 0;
    let all = u32::try_from(shaped.glyphs.len()).ok() == Some(glyphs);
    if !(whole && all) {
        return Some("並びが、字か字形の全部を覆わない");
    }
    None
}
