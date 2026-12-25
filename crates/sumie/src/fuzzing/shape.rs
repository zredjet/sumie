//! 組版の通し（M5 の単位 H）：`text` 1 つ分を、書体選びから字形の並びまで組む口（[`shape_spans`]）と、その確かめ（[`shape_texts`]）。

use super::Check;
use super::item::{FallbackLists, ItemSpan, Text, plain_style};
use crate::budget::{Budget, CANCEL_INTERVAL};
use crate::cancel::{Cancel, Never};
use crate::error::{Error, Resource, Stage};
use crate::font::fallback::FontSelector;
use crate::font::sfnt::Tag;
use crate::font::var::Variations;
use crate::font::{CoordsNo, FaceNo, GlyphId};
use crate::mem::MVec;
use crate::text::book::StyleBook;
use crate::text::buffer::GlyphPos;
use crate::text::input::{FeatureValue, Seam, TextChar, TextInput, TextRange, TextStyle};
use crate::text::item::WholeItem;
use crate::text::script::{rightward, turns};
use crate::text::shape::{Shaper, TextDocs};
use crate::text::shaped::{RunGlyph, ShapedRun, ShapedText, glyph_flags, marks};
use crate::text::space::EM_PARTS;
use crate::text::steps::glyph_limit;
use crate::unicode::cluster::Breaker;
use crate::unicode::{Category, Script, props};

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
    /// 頭打ちに当たった並び・右から左の並び・足りない字の字形・ほかの字形からずらした字形の数
    pub capped: usize,
    pub backward: usize,
    pub missing: usize,
    pub shifted: usize,
    /// ほかの字形からずらしていないのに、前の字形の数より多く `trak` の量を足した字形の数（後ろの字形にちょうど重なって付いた字形だけにあるはず）
    pub ahead: usize,
    /// 並びと字形のすべての欄のダイジェスト（FNV-1a。値が動いたことだけを見る）
    pub digest: u64,
    /// 数えた確保の山・合計・回数（入力の置き場を含む）
    pub counted_peak: u64,
    pub charged_total: u64,
    pub charges: u64,
    /// 払った手間（1 度目の組みの分だけ）
    pub work: u64,
    /// 中止で止まったか
    pub cancelled: bool,
}

impl ShapeOutcome {
    const EMPTY: ShapeOutcome = ShapeOutcome {
        check: Check::Ok,
        chars: 0,
        runs: 0,
        glyphs: 0,
        capped: 0,
        backward: 0,
        missing: 0,
        shifted: 0,
        ahead: 0,
        digest: 0xcbf2_9ce4_8422_2325,
        counted_peak: 0,
        charged_total: 0,
        charges: 0,
        work: 0,
        cancelled: false,
    };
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

/// `text` 1 つ分を通しで 3 度組んで（2 度目は覚えのある組み手で、3 度目は覚えを区切りごとに捨てる組み手で）、確かめる（対象 `shape`）：
///
/// - 並びは、字の順に隙間も重なりもなく、字の全部を覆う（書体が 1 つもなければ、並びはない）。まとまりは小さい順で、自分の並びの字を指し、
///   初めの字形は並びの初めの字から始まる。もとの字は、全体の字の中
/// - 並びの中では、段の偶奇がそろう。右から左の並びでは、まとまりは大きい順。書体の持たない字の印は、.notdef にだけ付く
/// - 字形の数は頭打ちの内。1 em・倍率・量も決まった範囲。主な書体で描く並びの座標と倍率は、[`Shaper::main_font`] の答えと同じ
/// - 並びの字の値の組は、番号が違っても中身が同じ
/// - 覚えがあってもなくても、答えは同じ。文の後ろ半分だけを組んだ答えは、全体を先に組んだ組み手と、新しい組み手とで同じ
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
    let mut out = ShapeOutcome::EMPTY;
    let checked = run_shape_texts(&budget, set, style, spans, &mut out);
    finished(&budget, checked, out)
}

/// 確かめの答えと、勘定の確かめを、結果に入れる。
fn finished(budget: &Budget<'_>, checked: Result<Check, Error>, mut out: ShapeOutcome) -> ShapeOutcome {
    match checked {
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
        let chars = TextRange { from: 0, to: u32::try_from(input.chars.len()).unwrap_or(0) };
        let seen = SeenItem { chars, rtl: None };
        if let Some(what) = broken(set, &input, seen, &shaped, out) {
            return Ok(Check::Violation(what));
        }
        for r in shaped.runs.as_slice() {
            let Some(style) = input.style(r.style) else { continue };
            let head = docs.book.numbers(&input, docs.selector, style)?;
            for c in r.chars.of(input.chars).iter().filter(|c| c.style != r.style) {
                let Some(other) = input.style(c.style) else { continue };
                let numbers = docs.book.numbers(&input, docs.selector, other)?;
                if !head.alike(style, &numbers, other) {
                    return Ok(Check::Violation("並びの中に、中身の違う値の組がある"));
                }
            }
            let main = shaper.main_font(docs, &input, style)?;
            if !(main.scale >= 0.0 && main.scale <= MOST_SCALE && main.aspect > 0.0 && main.aspect.is_finite()) {
                return Ok(Check::Violation("主な書体の倍率か寸法がおかしい"));
            }
            // 縮めた大文字の倍率は、いつも 0.7
            let small = r.marks & marks::SMALL != 0;
            if r.face == main.face && (r.coords != main.coords || !small && r.scale.to_bits() != main.scale.to_bits()) {
                return Ok(Check::Violation("主な書体の並びの座標か倍率が、主な書体の口の答えと違う"));
            }
        }
        let again = shaper.shape_text(docs, &input)?;
        if again.glyphs.as_slice() != shaped.glyphs.as_slice() || again.runs.as_slice() != shaped.runs.as_slice() {
            return Ok(Check::Violation("組み手の覚えで、組みが変わった"));
        }
        let half = input.chars.get(input.chars.len() / 2..).unwrap_or(&[]);
        let half = TextInput { chars: half, ..input };
        let after = shaper.shape_text(docs, &half)?;
        let same = with_docs(budget, set, &lists, |fresh, own| {
            let first = fresh.shape_text(own, &half)?;
            // 座標の番号は組み手ごとに違うので、中身で比べる
            let mut runs = first.runs.as_slice().iter().zip(after.runs.as_slice());
            Ok(first.glyphs.as_slice() == after.glyphs.as_slice()
                && first.runs.len() == after.runs.len()
                && runs.all(|(a, b)| {
                    *a == ShapedRun { coords: a.coords, ..*b }
                        && own.variations.coords(a.coords) == docs.variations.coords(b.coords)
                }))
        })?;
        if !same {
            return Ok(Check::Violation("前に組んだ文で、組みが変わった"));
        }
        shaper.forget_always();
        let plain = shaper.shape_text(docs, &input)?;
        if plain.glyphs.as_slice() != shaped.glyphs.as_slice() || plain.runs.as_slice() != shaped.runs.as_slice() {
            return Ok(Check::Violation("覚えのない組み手と、組みが違う"));
        }
        Ok(Check::Ok)
    })
}

/// [`shape_joined`] の入力：書体 1 つと、1 つの区切りにする文。
#[derive(Debug, Clone, Copy)]
pub struct JoinedText<'a> {
    /// 前の字・組む字・後ろの字（つなぎの形が見る）
    pub parts: [&'a [char]; 3],
    /// 前でつながりが切れる字（`x`・`y` を書いた字。全体の字の番号）。組む字の中では、初めの字だけ（途中の字では、組みが分かれるはず）
    pub cuts: &'a [u32],
    /// 文字の種類の名前
    pub script: [u8; 4],
    pub rtl: bool,
    /// BCP 47（空なら指定なし）
    pub language: &'a str,
    /// `font-feature-settings`
    pub features: &'a [([u8; 4], u32)],
    pub size: f64,
}

/// 集まりの初めの書体で、文を 1 つの区切りとして、右から左か左から右に組んで、確かめる（対象 `shape_join`。M6 の単位 J）。決まりは
/// [`shape_texts`] と同じで、右から左の区切りでは、字形は見える順（まとまりは大きい順）に並ぶ。ほかに：
///
/// - 向きが文字の種類の本来の向きと逆の区切りも、字の並びを裏返して組む（裏返すかの決めは、別の書き方と同じ）
/// - 間に、向き・文字の種類・切れ目の違う区切りを組んでも、答えは同じ（覚えの鍵に、向きとつなぎの分がある）
pub fn shape_joined(set: &crate::FontSet, text: &JoinedText<'_>) -> ShapeOutcome {
    shape_joined_with(set, text, &Never)
}

/// [`shape_joined`] を、渡した中止の印で回す。
pub fn shape_joined_with(set: &crate::FontSet, text: &JoinedText<'_>, cancel: &dyn Cancel) -> ShapeOutcome {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, cancel);
    let mut out = ShapeOutcome::EMPTY;
    let checked = run_shape_joined(&budget, set, text, &mut out);
    finished(&budget, checked, out)
}

fn run_shape_joined<'b>(
    budget: &'b Budget<'b>,
    set: &crate::FontSet,
    text: &JoinedText<'_>,
    out: &mut ShapeOutcome,
) -> Result<Check, Error> {
    if set.is_empty() {
        return Ok(Check::Ok);
    }
    let mut chars: MVec<'_, TextChar> = MVec::new(budget);
    let mut ends = [0u32; 3];
    for (part, end) in text.parts.into_iter().zip(&mut ends) {
        for &c in part {
            budget.spend(1)?;
            chars.push(TextChar::new(c, 0))?;
        }
        *end = u32::try_from(chars.len()).map_err(|_| budget.too_large())?;
    }
    for &k in text.cuts {
        budget.spend(1)?;
        if let Some(c) = usize::try_from(k).ok().and_then(|k| chars.get_mut(k)) {
            c.placed = true;
        }
    }
    let mut features: MVec<'_, FeatureValue> = MVec::new(budget);
    for &(tag, value) in text.features {
        budget.spend(1)?;
        features.push(FeatureValue { tag: Tag(tag), value })?;
    }
    let all = |n: usize| TextRange { from: 0, to: u32::try_from(n).unwrap_or(u32::MAX) };
    // 言語の置き場には、間に組む区切りの 2 つも続けて置く（置き場は 1 つにする。[`TextInput`]）
    let mut langs: MVec<'_, u8> = MVec::new(budget);
    for b in text.language.bytes().chain(*b"urhe") {
        budget.spend(1)?;
        langs.push(b)?;
    }
    let mut style = plain_style();
    (style.size, style.lang, style.features) = (text.size, all(text.language.len()), all(features.len()));
    let styles = [style];
    let input = TextInput {
        chars: chars.as_slice(),
        styles: &styles,
        names: &[],
        name_ends: &[],
        langs: langs.as_slice(),
        axes: &[],
        features: features.as_slice(),
        directed: false,
    };
    let script = Script::all().find(|s| s.tag() == text.script).unwrap_or(Script::UNKNOWN);
    let [from, to, _] = ends;
    let whole = WholeItem { chars: TextRange { from, to }, face: FaceNo(0), script, rtl: text.rtl };
    let lists = FallbackLists::new(budget, &crate::StyleDefaults::USVG)?;
    with_docs(budget, set, &lists, |shaper, docs| {
        let before = budget.work();
        let shaped = shaper.shape_whole(docs, &input, whole)?;
        out.work = budget.work().saturating_sub(before);
        if let Some(what) = broken(set, &input, SeenItem { chars: whole.chars, rtl: Some(whole.rtl) }, &shaped, out) {
            return Ok(Check::Violation(what));
        }
        let own = whole.chars.of(input.chars);
        if turns(budget, whole.script, whole.rtl, own, |c| c.c)? != naive_turns(whole, own) {
            return Ok(Check::Violation("裏返す区切りの決めが、別の書き方と違う"));
        }
        // 逆の向き・ほかの文字の種類・後ろ半分と、言語だけ・feature だけの違う区切りを、間に組む。新しい組み手とも比べる
        let half = TextRange { from: from.midpoint(to), to };
        let own = style.lang.to;
        let lang = |from: u32, to: u32| TextRange { from: own.saturating_add(from), to: own.saturating_add(to) };
        for (whole, lang, features) in [
            (WholeItem { rtl: !whole.rtl, ..whole }, style.lang, style.features),
            (WholeItem { script: Script::COMMON, ..whole }, style.lang, style.features),
            (WholeItem { chars: half, ..whole }, style.lang, style.features),
            (whole, lang(0, 2), style.features),
            (whole, lang(2, 4), style.features),
            (whole, style.lang, TextRange::default()),
        ] {
            let styles = [TextStyle { lang, features, ..style }];
            let other = TextInput { styles: &styles, ..input };
            let ours = shaper.shape_whole(docs, &other, whole)?;
            let fresh = Shaper::new(budget, set).shape_whole(docs, &other, whole)?;
            if ours.glyphs.as_slice() != fresh.glyphs.as_slice() || ours.runs.as_slice() != fresh.runs.as_slice() {
                return Ok(Check::Violation("前に組んだ区切りの覚えで、組みが変わった"));
            }
        }
        let again = shaper.shape_whole(docs, &input, whole)?;
        if again.glyphs.as_slice() != shaped.glyphs.as_slice() || again.runs.as_slice() != shaped.runs.as_slice() {
            return Ok(Check::Violation("組み手の覚えで、組みが変わった"));
        }
        shaper.forget_always();
        let plain = shaper.shape_whole(docs, &input, whole)?;
        if plain.glyphs.as_slice() != shaped.glyphs.as_slice() || plain.runs.as_slice() != shaped.runs.as_slice() {
            return Ok(Check::Violation("覚えのない組み手と、組みが違う"));
        }
        Ok(Check::Ok)
    })
}

/// 字の並びを裏返す区切りか（[`turns`](crate::text::script::turns) の別の書き方）：本来の向きと違う。どちらの向きでも組む種類と、右から左の種類を左から右に
/// 組む、字のない数字か国旗の区切りは除く。
fn naive_turns(whole: WholeItem, chars: &[TextChar]) -> bool {
    if matches!(&whole.script.tag(), b"Hung" | b"Ital" | b"Runr" | b"Tfng") {
        return false;
    }
    let is = |f: &dyn Fn(char) -> bool| chars.iter().any(|c| f(c.c));
    let letter = is(&|c| {
        let c = props(c).category();
        [Category::Lu, Category::Ll, Category::Lt, Category::Lm, Category::Lo].contains(&c)
    });
    let number = is(&|c| matches!(c, '\u{1f1e6}'..='\u{1f1ff}') || props(c).category() == Category::Nd);
    match (rightward(whole.script), whole.rtl) {
        (true, false) => letter || !number,
        (false, true) => true,
        _ => false,
    }
}

/// `font-size-adjust` の倍率の上限。
const MOST_SCALE: f64 = 65_536.0;

/// ダイジェストに値を 1 つ混ぜる。
fn stir(digest: &mut u64, x: u64) {
    for b in x.to_le_bytes() {
        *digest = (*digest ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
    }
}

/// いちばん長いまとまりの、字の数。
fn longest_cluster(input: &TextInput<'_>) -> u64 {
    let (mut state, mut longest, mut now) = (Breaker::new(), 1u64, 0u64);
    for c in input.chars {
        now = if state.next(props(c.c)) { 1 } else { now.saturating_add(1) };
        if longest < now {
            longest = now;
        }
    }
    longest
}

/// 組んだ字の範囲と、向き（`text` なら、並びごとに段で決まる）。
#[derive(Clone, Copy)]
struct SeenItem {
    chars: TextRange,
    rtl: Option<bool>,
}

impl SeenItem {
    /// 字 `at` の前の字と、`at` の字を、一緒に組みうるか。
    fn joins(self, input: &TextInput<'_>, at: u32) -> bool {
        let char_at = |at: u32| usize::try_from(at).ok().and_then(|at| input.chars.get(at));
        let cut = match (char_at(at.saturating_sub(1)), char_at(at)) {
            (Some(before), Some(c)) => {
                let turned = self.rtl.is_none() && before.level % 2 != c.level % 2;
                turned || c.placed || c.apart || c.seam != Seam::None
            }
            _ => true,
        };
        self.chars.from < at && at < self.chars.to && !cut
    }
}

/// 並びと字形の決まりの、破れた所。
fn broken(
    set: &crate::FontSet,
    input: &TextInput<'_>,
    seen: SeenItem,
    shaped: &ShapedText<'_>,
    out: &mut ShapeOutcome,
) -> Option<&'static str> {
    let longest = longest_cluster(input);
    let (mut chars, mut glyphs) = (seen.chars.from, 0u32);
    (out.chars, out.runs, out.glyphs) = (input.chars.len(), shaped.runs.len(), shaped.glyphs.len());
    for r in shaped.runs.as_slice() {
        if r.chars.from != chars || r.chars.to <= chars || r.glyphs.from != glyphs || r.glyphs.to < glyphs {
            return Some("並びに、隙間か重なりがある");
        }
        (chars, glyphs) = (r.chars.to, r.glyphs.to);
        // 続けて組むのは、位置の付いた字と、組みを切る字の手前まで
        let own = r.chars.of(input.chars);
        if own.iter().skip(1).any(|c| c.placed || c.apart || c.seam != Seam::None) {
            return Some("組みを切る字が、並びの途中にある");
        }
        let odd = own.first().is_some_and(|c| c.level % 2 == 1);
        if seen.rtl.is_none() && own.iter().any(|c| (c.level % 2 == 1) != odd) {
            return Some("段の偶奇の違う字が、並びの中にある");
        }
        let rtl = seen.rtl.unwrap_or(odd);
        if own.first().is_some_and(|c| c.style != r.style) {
            return Some("並びの値の組が、初めの字のものでない");
        }
        let Some(record) = set.record(r.face) else { return Some("並びの書体が、集まりにない") };
        let fine = u32::from(record.upem).checked_mul(EM_PARTS.unsigned_abs());
        if input.style(r.style).is_none() || !(r.em == record.upem.into() || Some(r.em) == fine) {
            return Some("並びの値の組か、1 em の大きさがおかしい");
        }
        if !(r.scale >= 0.0 && r.scale <= MOST_SCALE && r.track.is_finite()) {
            return Some("並びの倍率か、`trak` の量がおかしい");
        }
        if r.coords != CoordsNo(0) && set.face(r.face).is_none_or(|f| f.fvar().is_none()) {
            return Some("可変でない書体に、座標が付いている");
        }
        out.capped = out.capped.saturating_add(usize::from(r.marks & marks::CAPPED != 0));
        out.backward = out.backward.saturating_add(usize::from(rtl));
        for x in [r.chars.from, r.chars.to, r.glyphs.to, r.face.0, r.coords.0, r.style, r.marks, r.em] {
            stir(&mut out.digest, x.into());
        }
        stir(&mut out.digest, r.scale.to_bits());
        stir(&mut out.digest, r.track.to_bits());
        let own = r.glyphs.of(shaped.glyphs.as_slice());
        // 右から左では、初めの字の字形は終わりにある
        let (head, mut cluster) = if rtl { (own.last(), r.chars.to) } else { (own.first(), r.chars.from) };
        if head.is_some_and(|g| g.cluster != r.chars.from) {
            return Some("初めの字の字形が、並びの初めの字から始まらない");
        }
        let mut count = 0usize;
        for g in own {
            let ordered = if rtl { g.cluster <= cluster } else { g.cluster >= cluster };
            if !ordered || g.cluster < r.chars.from || g.cluster >= r.chars.to {
                return Some("字形のまとまりが、字の順（右から左なら逆の順）でないか、並びの外");
            }
            if usize::try_from(g.source).is_ok_and(|s| s >= input.chars.len()) {
                return Some("字形のもとの字が、全体の字の外");
            }
            if g.source < g.cluster {
                return Some("字形のもとの字が、まとまりの始めより前");
            }
            if g.pos.y_advance != 0 {
                return Some("横の並びの字形に、縦の送りがある");
            }
            if g.flags & glyph_flags::BLANK != 0 && g.pos.x_advance != 0 {
                return Some("描くもののない字形に、送りがある");
            }
            if g.flags & glyph_flags::MISSING != 0 && g.id != GlyphId(0) {
                return Some("書体の持たない字の印が、.notdef でない字形に付いている");
            }
            cluster = g.cluster;
            count = count.saturating_add(1);
            let GlyphPos { x_advance, y_advance, x_offset, y_offset } = g.pos;
            for x in [g.id.0.into(), g.flags.into(), g.cluster, g.source, g.tracks] {
                stir(&mut out.digest, x.into());
            }
            for x in [x_advance, y_advance, x_offset, y_offset] {
                stir(&mut out.digest, i64::from(x).cast_unsigned());
            }
            out.missing = out.missing.saturating_add(usize::from(g.flags & glyph_flags::MISSING != 0));
            out.shifted = out.shifted.saturating_add(usize::from(g.pos.x_offset != 0 || g.pos.y_offset != 0));
        }
        // 字形の数の頭打ちは、組む 1 回ごと。1 字は、大文字に写して 3 字まで、それぞれ分解して 4 字まで（音節は字母 3 つまで）になる。1 字ずつ組む
        // 書体では、できた字ごとに 1 回。ほかは 1 回で、書体の境をまたぐ合字で両側に 32 字までと、隣のまとまりも一緒に組む
        let own_chars = u64::from(r.chars.to.saturating_sub(r.chars.from)).saturating_mul(12);
        let beside = longest.saturating_add(32).saturating_mul(24);
        let most = if record.metrics.pictures {
            glyph_limit(1).saturating_mul(usize::try_from(own_chars).unwrap_or(usize::MAX))
        } else {
            glyph_limit(own_chars.saturating_add(beside))
        };
        if count > most {
            return Some("字形の数が、頭打ちを超えた");
        }
        let own = r.glyphs.of(shaped.glyphs.as_slice());
        let tracked = |g: &&RunGlyph| g.flags & glyph_flags::TRACKED != 0;
        // 記号が、一緒に組んだ後ろの字（ほかの書体で描き、この並びに出ない）の字形に付くと、その前までの字形も数える。右から左では、見える順で
        // 後ろに来るのは前の字。区切りの終わりと、組みを切る字の境では、一緒に組む字がない（終わりの字形が、消した後ろの字形に
        // 付くことはある）
        let behind = seen.joins(input, if rtl { r.chars.from } else { r.chars.to });
        let sum = own.iter().filter(tracked).count();
        let most = sum.saturating_add(if behind { glyph_limit(beside) } else { 0 });
        let over = |g: &RunGlyph, most: usize| usize::try_from(g.tracks).is_ok_and(|n| n > most);
        if own.iter().any(|g| over(g, most)) {
            return Some("`trak` の量を足す回数が、並びと隣の足す字形の数より多い");
        }
        // ずれのない字形の回数は、前の字形の数を超えない（送りを消して左へ戻した字形では、1 つ少ない）
        let mut before = 0usize;
        for g in own {
            let still = g.pos.x_offset == 0 && g.pos.y_offset == 0;
            out.ahead = out.ahead.saturating_add(usize::from(still && over(g, before)));
            before = before.saturating_add(usize::from(tracked(&g)));
        }
    }
    // 書体が 1 つもなければ、並びは出ない
    let whole = seen.chars.to == chars || set.is_empty() && chars == 0;
    let all = u32::try_from(shaped.glyphs.len()).ok() == Some(glyphs);
    if !(whole && all) {
        return Some("並びが、字か字形の全部を覆わない");
    }
    None
}
