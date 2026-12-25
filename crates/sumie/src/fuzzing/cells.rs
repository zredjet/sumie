//! 字の位置の照らし（M5 の単位 L。道具 `layout-diff` が読む）：`text` 1 つ分を、書体選びから通しで組んで並べ、まとまりごとの位置（[`text_cells`]）
//! か、置いた字形の輪郭（[`text_ink`]）を渡す。

use super::item::{FallbackLists, ItemSpan, Text};
use super::{
    Asked, Before, Check, PLACE_SCALES, PlaceBytes, TextLayoutOutcome, layout_digest, settle_layout, verify_layout,
};
use crate::budget::Budget;
use crate::cancel::{Cancel, Never};
use crate::cost;
use crate::error::{Error, Stage};
use crate::font::fallback::FontSelector;
use crate::font::outline::{Outlines, Scratch};
use crate::font::var::Variations;
use crate::mem::MVec;
use crate::text::bidi::{BidiInput, BidiSpan, BidiWay, NO_PARENT, settle_levels};
use crate::text::book::StyleBook;
use crate::text::buffer::GlyphPos;
use crate::text::input::{Seam, TextChar, TextInput, TextRange, TextStyle, WritingMode};
use crate::text::layout::{
    ChunkAnchor, KeptSpaces, LengthFit, PlaceInput, PlaceSpan, PlacedGlyph, TextLayout, arrange_bound, arrange_text,
    assign_places, places_bound, text_scale,
};
use crate::text::shape::{Shaper, TextDocs};
use crate::text::shaped::{RunGlyph, ShapedRun, ShapedText, glyph_flags, marks};

/// 照らしの要素 1 つの、位置の指定と、組みに効く値のうち単位の要るもの（行きがけの順）。
#[derive(Debug, Clone, Copy)]
pub struct TextElement<'a> {
    pub chars: [u32; 2],
    /// `x`・`y`・`dx`・`dy`・`rotate`
    pub lists: [&'a [f64]; 5],
    /// `textLength`（0 は書いていない）と、`spacingAndGlyphs` か
    pub length: f64,
    pub stretch: bool,
    /// `text-anchor`：0 start・1 middle・2 end
    pub anchor: u8,
    /// 空白の残し方：まとめる・`pre`・`pre-wrap` か `break-spaces`
    pub keeps: u8,
    /// 大きさ・字の間・語の間
    pub size: f64,
    pub letter: f64,
    pub word: f64,
    /// `direction: rtl` か・`unicode-bidi`（`TextValues::bidi` の番号。箱のない要素では 0）・親の要素の番号（`text` では何でもよい）
    pub rtl: bool,
    pub bidi: u8,
    pub parent: u32,
}

/// [`text_cells`] の入力。
#[derive(Debug, Clone, Copy)]
pub struct TextCase<'a> {
    pub chars: &'a [char],
    /// 字ごとの、いちばん内側の要素の番号
    pub owners: &'a [u32],
    /// 文字の節の始めの字
    pub nodes: &'a [u32],
    pub spans: &'a [TextElement<'a>],
    /// 要素ごとの、書体の指定と組みに効くほかの値（`spans` と同じ並び。字・印・大きさ・間は読まない）
    pub looks: &'a [ItemSpan<'a>],
    /// 描く変形の線形の部分
    pub linear: [f64; 4],
    /// 送りを少しだけ変えるまとまり：頭の字の番号（小さい順。字の間の入る字）と、足す長さ（ユーザー単位）
    pub nudges: &'a [(u32, f64)],
}

/// まとまり 1 つの答え。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextCell {
    pub chars: [u32; 2],
    /// かけらの中の、送りの始めと終わり（回す前・伸ばす前）
    pub from: f64,
    pub to: f64,
    /// かけらの頭の位置・回転（度）・横の伸び
    pub origin: [f64; 2],
    pub rotate: f64,
    pub stretch: f64,
    /// かけらの送りの幅（切り上げたもの）
    pub width: f64,
    pub piece_chars: u32,
    /// かけらの頭のまとまりか・終わりのまとまりか
    pub head: bool,
    pub last: bool,
    /// 節の境をまたいだまとまりの残り（字形は前の部分にある）か、字形のない字
    pub tail: bool,
    /// 縮めた大文字の区切りか
    pub small: bool,
    /// ここで組みが切れるか（`x`・`y` を書いた字と、倍率が 1 でないときの直の親が替わる節の頭と、一部の U+200C）
    pub apart: bool,
    /// 区切り・書体の番号と、文字の大きさに掛けた倍率（縮めた大文字か `font-size-adjust`）
    pub run: u32,
    pub face: u32,
    pub grow: f64,
    /// 可変の書体の軸を動かしたか・書体の単位 1 つの長さ（ユーザー単位）・字形の数
    pub varied: bool,
    pub unit: f64,
    pub glyphs: u32,
    /// 書体の持たない字の字形（`.notdef`）があるか
    pub missing: bool,
    /// 使った画面への倍率（幅を切り上げる単位）
    pub scale: f64,
    /// 1 em の大きさ（ユーザー単位）と、画面の px のもの
    pub size: f64,
    pub px: f64,
    /// いちばん左の字形の原点（回して伸ばしたあと）と、組版が決めた、送りの左の端からのずれ（回す前・伸ばす前）。字形がなければ、ない
    pub glyph: Option<[f64; 2]>,
    pub offset: [f64; 2],
    /// 双方向の段（奇数なら右から左。かけらの中のまとまりは、字の順に右の端から並ぶ）
    pub level: u8,
}

/// 区切りの字が右から左か。
fn backward(chars: &[TextChar], run: &ShapedRun) -> bool {
    chars.get(run.chars.from as usize).is_some_and(TextChar::backward)
}

/// `glyphs` のうち、`trak` を足した字形の数。
fn tracked(shaped: &ShapedText<'_>, glyphs: TextRange) -> u32 {
    let on = |g: &&RunGlyph| g.flags & glyph_flags::TRACKED != 0;
    u32::try_from(glyphs.of(shaped.glyphs.as_slice()).iter().filter(on).count()).unwrap_or(u32::MAX)
}

/// 組んだ区切り `run` を、`nudges` のまとまりだけが別の区切りになるように分ける（字の順。右から左の区切りでは、字形の並びの終わりから）。分けた
/// 区切りの値の組は、字の間に足した長さだけが違う。
fn split_run<'b>(
    (run, back): (&ShapedRun, bool),
    shaped: &mut ShapedText<'b>,
    runs: &mut MVec<'b, ShapedRun>,
    styles: &mut MVec<'b, TextStyle>,
    nudges: &[(u32, f64)],
) -> Result<(), Error> {
    let first = runs.len();
    let mut rest = *run;
    // いまの部分が、間を変えるまとまりか
    let (mut held, mut before) = (false, u32::MAX);
    for k in 0..run.glyphs.to.saturating_sub(run.glyphs.from) {
        let g =
            if back { run.glyphs.to.saturating_sub(k).saturating_sub(1) } else { run.glyphs.from.saturating_add(k) };
        let Some(cluster) = shaped.glyphs.get(g as usize).map(|g| g.cluster) else { break };
        let nudge = nudges.iter().find(|n| n.0 == cluster).map(|n| n.1);
        if cluster != before && (held || nudge.is_some()) {
            if k > 0 {
                let TextRange { from, to } = rest.glyphs;
                let past = g.saturating_add(1);
                let (done, left) = if back { ([past, to], [from, past]) } else { ([from, g], [g, to]) };
                let range = |r: [u32; 2]| TextRange { from: r[0], to: r[1] };
                let chars = TextRange { from: rest.chars.from, to: cluster };
                if chars.from < chars.to {
                    runs.push(ShapedRun { chars, glyphs: range(done), ..rest })?;
                }
                (rest.chars.from, rest.glyphs) = (cluster, range(left));
            }
            (held, rest.style) = (nudge.is_some(), run.style);
            if let (Some(by), Some(mut s)) = (nudge, styles.get(run.style as usize).copied()) {
                s.letter_spacing += by;
                rest.style = u32::try_from(styles.len()).unwrap_or(u32::MAX);
                styles.push(s)?;
            }
        }
        before = cluster;
    }
    runs.push(rest)?;
    // `trak` を足した回数は、分けた区切りの左の端から数え直す
    for part in runs.as_slice().get(first..).unwrap_or(&[]) {
        let base = tracked(shaped, TextRange { from: run.glyphs.from, to: part.glyphs.from });
        let own = part.glyphs.from as usize..part.glyphs.to as usize;
        for g in shaped.glyphs.as_mut_slice().get_mut(own).unwrap_or(&mut []) {
            g.tracks = g.tracks.saturating_sub(base);
        }
    }
    Ok(())
}

/// 通しの終わり。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellsDone {
    /// 並べたか（並べた結果の形が崩れていれば、`false`）
    pub drawn: bool,
    /// 払った手間と、数えた確保の山（割り当て・組版・並べ方の全部。入力の置き場を含む）
    pub work: u64,
    pub peak: u64,
}

/// 書体選びから通しで組んで並べ、まとまりごとの位置を渡す。
pub fn text_cells(
    fonts: &crate::FontSet,
    defaults: &crate::StyleDefaults<'_>,
    case: &TextCase<'_>,
    out: &mut dyn FnMut(TextCell),
) -> Result<CellsDone, Error> {
    with_layout(fonts, defaults, case, &mut |_, t| Ok(show_cells(t.chars, t.shaped, t.laid, out)))
}

/// 置いた字形 1 つ（[`text_ink`]）。
#[derive(Debug, Clone, Copy)]
pub struct InkGlyph<'a> {
    /// 登録した書体の番号・字形の番号・まとまりの頭の字・まとまりの中の何番目の字形か
    pub face: u32,
    pub glyph: u16,
    pub cluster: u32,
    pub nth: u32,
    /// 輪郭（1 em の座標。y は上が正。描くものがなければ空）：命令（移動 0・線 1・2 次 2・3 次 3・閉じる 5）と座標
    pub verbs: &'a [u8],
    pub coords: &'a [f64],
    /// 1 em の座標からユーザー単位への変形 `matrix(a b c d e f)`。`slant` は、その前に掛ける傾き（縦 1 に対する横のずれ）
    pub matrix: [f64; 6],
    pub slant: f64,
    /// 太らせる幅（1 em に対する比。輪郭の線を、この幅で塗りに足す）
    pub bold: f64,
}

/// 書体選びから通しで組んで並べ、置いた字形を、描く輪郭と変形で渡す（絵の照らし。道具 `layout-diff --ink`）。
pub fn text_ink(
    fonts: &crate::FontSet,
    defaults: &crate::StyleDefaults<'_>,
    case: &TextCase<'_>,
    out: &mut dyn FnMut(&InkGlyph<'_>),
) -> Result<CellsDone, Error> {
    with_layout(fonts, defaults, case, &mut |budget, t| show_ink(budget, fonts, t, out))
}

/// 並べた結果と、それを作った字・組んだ字形・可変の座標。
struct Laid<'r, 'b> {
    chars: &'r MVec<'b, TextChar>,
    shaped: &'r ShapedText<'b>,
    laid: &'r TextLayout<'b>,
    variations: &'r mut Variations<'b>,
}

/// 並べた結果を見る口（`false` は、並べた結果の形が崩れている）。
type See<'s> = &'s mut dyn for<'r, 'b> FnMut(&'b Budget<'b>, Laid<'r, 'b>) -> Result<bool, Error>;

fn with_layout(
    fonts: &crate::FontSet,
    defaults: &crate::StyleDefaults<'_>,
    case: &TextCase<'_>,
    see: See<'_>,
) -> Result<CellsDone, Error> {
    let own = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let budget = &Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    let no = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let (text, lists) = (Text::new(&own, defaults, case.looks)?, FallbackLists::new(&own, defaults)?);
    let (mut spans, mut numbers, mut styles) = (MVec::new(budget), MVec::new(budget), MVec::new(budget));
    for (e, look) in case.spans.iter().zip(text.input().styles) {
        let mut ranges = [TextRange { from: 0, to: 0 }; 5];
        for (range, list) in ranges.iter_mut().zip(e.lists) {
            let from = no(numbers.len());
            numbers.append_slice(list)?;
            *range = TextRange { from, to: no(numbers.len()) };
        }
        let [x, y, dx, dy, rotate] = ranges;
        spans.push(PlaceSpan {
            chars: TextRange { from: e.chars[0], to: e.chars[1] },
            x,
            y,
            dx,
            dy,
            rotate,
            length: e.length,
            fit: if e.stretch { LengthFit::SpacingAndGlyphs } else { LengthFit::Spacing },
            anchor: match e.anchor {
                0 => ChunkAnchor::Start,
                1 => ChunkAnchor::Middle,
                _ => ChunkAnchor::End,
            },
            keeps: match e.keeps {
                0 => KeptSpaces::None,
                1 => KeptSpaces::Pre,
                _ => KeptSpaces::Wrap,
            },
            rtl: e.rtl,
            pad: [0; 4],
        })?;
        styles.push(TextStyle { size: e.size, letter_spacing: e.letter, word_spacing: e.word, ..*look })?;
    }
    let mut chars = MVec::new(budget);
    for (&c, &style) in case.chars.iter().zip(case.owners) {
        chars.push(TextChar::new(c, style))?;
    }
    let scale = text_scale(case.linear);
    let (nodes, mode) = (case.nodes, WritingMode::Horizontal);
    let place = PlaceInput { spans: spans.as_slice(), numbers: numbers.as_slice(), nodes, scale, mode };
    let places = assign_places(budget, &place, styles.as_slice(), chars.as_mut_slice())?;
    let ways = bidi_spans(budget, case.spans)?;
    let (rtl, way) = case.spans.first().map_or((false, BidiWay::Normal), |e| (e.rtl, BidiWay::of(e.bidi)));
    let bidi = BidiInput { spans: ways.as_slice(), rtl, way };
    let isolates = settle_levels(budget, &bidi, chars.as_mut_slice())?;
    let directed = bidi.directed();
    let input = TextInput { chars: chars.as_slice(), styles: styles.as_slice(), directed, ..text.input() };
    let variations = &mut Variations::new(budget);
    let mut shaped = shape_once(budget, fonts, &lists, variations, &input)?;
    if !case.nudges.is_empty() {
        let mut runs = MVec::new(budget);
        for i in 0..shaped.runs.len() {
            if let Some(run) = shaped.runs.get(i).copied() {
                let back = backward(chars.as_slice(), &run);
                split_run((&run, back), &mut shaped, &mut runs, &mut styles, case.nudges)?;
            }
        }
        shaped.runs = runs;
    }
    let input = TextInput { chars: chars.as_slice(), styles: styles.as_slice(), directed, ..text.input() };
    let laid = arrange_text(budget, &input, &shaped, &place, places.as_slice(), isolates.as_slice())?;
    let drawn = see(budget, Laid { chars: &chars, shaped: &shaped, laid: &laid, variations })?;
    Ok(CellsDone { drawn, work: budget.work(), peak: budget.peak() })
}

/// `unicode-bidi` の付いた要素（本番は `tree::text::values` の同じ名前の関数）。
fn bidi_spans<'b>(budget: &'b Budget<'b>, spans: &[TextElement<'_>]) -> Result<MVec<'b, BidiSpan>, Error> {
    let mut out: MVec<'b, BidiSpan> = MVec::new(budget);
    // 要素ごとの、自分か、それを含むいちばん近い、値の付いた要素
    let mut near: MVec<'b, u32> = MVec::new(budget);
    for (i, e) in spans.iter().enumerate() {
        let parent = near.get(e.parent as usize).copied().unwrap_or(NO_PARENT);
        let way = if i == 0 { BidiWay::Normal } else { BidiWay::of(e.bidi) };
        if way == BidiWay::Normal {
            near.push(parent)?;
            continue;
        }
        near.push(u32::try_from(out.len()).unwrap_or(NO_PARENT))?;
        let [from, to] = e.chars;
        out.push(BidiSpan { from, to, parent, way, rtl: e.rtl, pad: [0; 2] })?;
    }
    Ok(out)
}

/// 文 1 つを組む。
fn shape_once<'b>(
    budget: &'b Budget<'b>,
    fonts: &crate::FontSet,
    lists: &FallbackLists<'_>,
    variations: &mut Variations<'b>,
    input: &TextInput<'_>,
) -> Result<ShapedText<'b>, Error> {
    let mut docs = TextDocs {
        selector: &mut FontSelector::new(budget, fonts, lists.all()),
        book: &mut StyleBook::new(budget),
        variations,
    };
    Shaper::new(budget, fonts).shape_text(&mut docs, input)
}

/// 置いた字形の輪郭を読んで渡す。
fn show_ink<'b>(
    budget: &'b Budget<'b>,
    fonts: &crate::FontSet,
    t: Laid<'_, 'b>,
    out: &mut dyn FnMut(&InkGlyph<'_>),
) -> Result<bool, Error> {
    let mut scratch = Scratch::new(budget);
    let (mut verbs, mut coords) = (MVec::new(budget), MVec::new(budget));
    let ratio = |v: i32| f64::from(v) / 65536.0;
    let (mut before, mut nth) = (None, 0u32);
    for g in t.laid.glyphs.as_slice() {
        let (Some(p), Some(look)) = (t.laid.pieces.get(g.piece as usize), t.laid.runs.get(g.run as usize)) else {
            return Ok(false);
        };
        let (Some(run), Some(s)) = (t.shaped.runs.get(g.run as usize), t.shaped.glyphs.get(g.glyph as usize)) else {
            return Ok(false);
        };
        nth = if before == Some((g.run, s.cluster)) { nth.saturating_add(1) } else { 0 };
        before = Some((g.run, s.cluster));
        verbs.clear();
        coords.clear();
        if s.flags & glyph_flags::BLANK == 0
            && let Some(face) = fonts.face(run.face)
            && let Some(outlines) = Outlines::open(budget, face)?
        {
            let mut vary = t.variations.deltas(face, run.coords);
            outlines.draw(budget, &mut scratch, s.id, &mut vary, &mut verbs, &mut coords)?;
        }
        let [a, b, c, d] = p.linear(look.size);
        out(&InkGlyph {
            face: run.face.0,
            glyph: s.id.0,
            cluster: s.cluster,
            nth,
            verbs: verbs.as_slice(),
            coords: coords.as_slice(),
            matrix: [a, b, c, d, g.x, g.y],
            slant: ratio(look.synth.slant),
            bold: ratio(look.synth.bold),
        });
    }
    Ok(true)
}

/// 並べたまとまりを、組んだ字形と突き合わせて渡す。まとまりと字形の順が合わなければ、`false`。
fn show_cells(
    chars: &MVec<'_, TextChar>,
    shaped: &ShapedText<'_>,
    laid: &TextLayout<'_>,
    out: &mut dyn FnMut(TextCell),
) -> bool {
    let no = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    // かけらと、その字形のうち、まだ渡していないもの
    let (mut piece, mut rest) = (u32::MAX, &[][..]);
    for (i, c) in laid.cells.as_slice().iter().enumerate() {
        let (Some(p), Some(look), Some(run)) =
            (laid.pieces.get(c.piece as usize), laid.runs.get(c.run as usize), shaped.runs.get(c.run as usize))
        else {
            continue;
        };
        if piece != c.piece {
            if !rest.is_empty() {
                return false;
            }
            (piece, rest) = (c.piece, p.glyphs.of(laid.glyphs.as_slice()));
        }
        let level = chars.get(c.chars.from as usize).map_or(0, |c| c.level);
        let unit = look.size / f64::from(run.em);
        // まとまりの字形は続いて並ぶ。かけらの中は左から右なので、右から左なら、まとまりは終わりから取る
        let own = |g: &&PlacedGlyph| {
            shaped.glyphs.get(g.glyph as usize).is_some_and(|s| g.run == c.run && s.cluster == c.chars.from)
        };
        let mine = if level & 1 == 0 {
            let (mine, more) = cut(rest, rest.iter().take_while(own).count());
            rest = more;
            mine
        } else {
            let (more, mine) = cut(rest, rest.len().saturating_sub(rest.iter().rev().take_while(own).count()));
            rest = more;
            mine
        };
        let (mut glyph, mut offset, mut missing) = (None, [0.0; 2], false);
        for g in mine {
            let Some(s) = shaped.glyphs.get(g.glyph as usize) else { break };
            if glyph.is_none() {
                glyph = Some([g.x, g.y]);
                let before = tracked(shaped, TextRange { from: run.glyphs.from, to: g.glyph });
                let more = f64::from(s.tracks) - f64::from(before);
                offset = [(f64::from(s.pos.x_offset) + more * run.track) * unit, -f64::from(s.pos.y_offset) * unit];
            }
            missing |= s.flags & (glyph_flags::MISSING | glyph_flags::BLANK) == glyph_flags::MISSING;
        }
        out(TextCell {
            chars: [c.chars.from, c.chars.to],
            from: c.from,
            to: c.to,
            origin: [p.x, p.y],
            rotate: p.rotate,
            stretch: p.stretch,
            width: p.width,
            piece_chars: p.chars.to.saturating_sub(p.chars.from),
            head: p.cells.from == no(i),
            last: p.cells.to == no(i).saturating_add(1),
            tail: glyph.is_none(),
            small: run.marks & marks::SMALL != 0,
            apart: chars.get(c.chars.from as usize).is_some_and(|c| c.placed || c.apart),
            run: c.run,
            face: run.face.0,
            grow: run.scale,
            varied: run.coords.0 != 0,
            unit,
            glyphs: no(mine.len()),
            missing,
            scale: look.scale,
            size: look.size,
            px: look.px,
            glyph,
            offset,
            level,
        });
    }
    // 残った字形があれば、まとまりの順が崩れている
    rest.is_empty()
}

/// `list` を `at` 番目の前で分ける。
fn cut<T>(list: &[T], at: usize) -> (&[T], &[T]) {
    (list.get(..at).unwrap_or(list), list.get(at..).unwrap_or(&[]))
}

/// `text` 1 つ分を、割り当て・組版・並べ方まで通して確かめる（対象 `shape`）。要素は、文の全体のものと、その子の `spans` で、位置の指定は `places` の
/// バイト列から作る。確かめることは [`super::text_layout_ops`] と同じ（組み結果だけが本物）。
pub fn lay_texts(
    fonts: &crate::FontSet,
    defaults: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    places: &[u8],
) -> TextLayoutOutcome {
    lay_texts_with(fonts, defaults, spans, places, &Never)
}

/// [`lay_texts`] を、渡した中止の印で回す。
pub fn lay_texts_with(
    fonts: &crate::FontSet,
    defaults: &crate::StyleDefaults<'_>,
    spans: &[ItemSpan<'_>],
    places: &[u8],
    cancel: &dyn Cancel,
) -> TextLayoutOutcome {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, cancel);
    let mut out = TextLayoutOutcome::NONE;
    let done = run_lay_texts(&budget, fonts, defaults, spans, places, &mut out);
    settle_layout(&budget, done, true, &mut out);
    out
}

/// 並べ方が組みの結果に求めること：字と字形を隙間なく覆う・まとまりは並びの頭から順（右から左では、終わりから）・位置の付いた字と組みを切る字と、
/// 段の偶奇の変わり目は並びの頭だけ。破れると、本体と素朴な求め方が同じ値を読み落として、比べでは分からない。
fn broken_runs(chars: &[TextChar], shaped: &ShapedText<'_>) -> Option<&'static str> {
    let (mut next, mut glyphs) = (0u32, 0u32);
    for r in shaped.runs.as_slice() {
        if r.chars.from != next || r.chars.to <= next || r.glyphs.from != glyphs || r.glyphs.to < glyphs {
            return Some("並べる組みに、隙間か重なりがある");
        }
        (next, glyphs) = (r.chars.to, r.glyphs.to);
        if r.chars.of(chars).iter().skip(1).any(|c| c.placed || c.apart) {
            return Some("組みを切る字が、並べる並びの途中にある");
        }
        let back = backward(chars, r);
        if r.chars.of(chars).iter().any(|c| c.backward() != back) {
            return Some("並べる並びの途中で、向きが替わる");
        }
        let (mut last, own) = (r.chars.from, r.glyphs.of(shaped.glyphs.as_slice()));
        for k in 0..own.len() {
            let at = if back { own.len().saturating_sub(k).saturating_sub(1) } else { k };
            let Some(g) = own.get(at) else { break };
            if g.cluster < last || g.cluster >= r.chars.to || k == 0 && g.cluster != last {
                return Some("並べるまとまりの順が崩れた");
            }
            last = g.cluster;
        }
    }
    let whole = |n: usize, to: u32| u32::try_from(n).ok() == Some(to);
    (!(whole(chars.len(), next) && whole(shaped.glyphs.len(), glyphs))).then_some("並べる組みが、全部を覆わない")
}

fn run_lay_texts<'b>(
    budget: &'b Budget<'b>,
    fonts: &crate::FontSet,
    defaults: &crate::StyleDefaults<'_>,
    items: &[ItemSpan<'_>],
    data: &[u8],
    out: &mut TextLayoutOutcome,
) -> Result<Check, Error> {
    let no = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let (text, lists) = (Text::new(budget, defaults, items)?, FallbackLists::new(budget, defaults)?);
    let mut chars = MVec::new(budget);
    for &c in text.input().chars {
        chars.push(TextChar { placed: false, apart: false, ..c })?;
    }
    let mut b = PlaceBytes { data: data.iter(), wild: false };
    let head = b.byte();
    let scale = PLACE_SCALES.get(usize::from(head & 7)).copied().unwrap_or(1.0);
    // 要素に双方向の値を書くか（書かなければ、段と境は `items` のまま）
    let turned = head & 0x18 == 0x18;
    let (mut ways, mut root) = (MVec::new(budget), (false, BidiWay::Normal));
    let (mut spans, mut numbers, mut nodes) = (MVec::new(budget), MVec::new(budget), MVec::new(budget));
    let (mut fitted, mut levels, mut at) = (0u64, 0u64, 0u32);
    let all = [chars.len()].into_iter().chain(items.iter().map(|i| i.font.text.len()));
    for (i, count) in all.enumerate() {
        let (what, more) = (b.byte(), b.byte());
        let chars = TextRange { from: at, to: at.saturating_add(no(count)) };
        if i > 0 {
            nodes.push(at)?;
            at = chars.to;
        }
        let rtl = turned && more & 0x10 != 0;
        // 初めの要素が `text`。ほかは、どれもその子
        let way = BidiWay::of(if turned { more >> 5 } else { 0 });
        if i == 0 {
            root = (rtl, way);
        } else if way != BidiWay::Normal {
            ways.push(BidiSpan { from: chars.from, to: chars.to, parent: NO_PARENT, way, rtl, pad: [0; 2] })?;
        }
        let length = if what & 0x20 != 0 { b.number() } else { 0.0 };
        fitted = fitted.saturating_add(u64::from(length > 0.0));
        levels = levels.saturating_add(u64::from(length > 0.0 && what & 0x40 != 0));
        spans.push(PlaceSpan {
            chars,
            x: b.list(what & 1 != 0, &mut numbers)?,
            y: b.list(what & 2 != 0, &mut numbers)?,
            dx: b.list(what & 4 != 0, &mut numbers)?,
            dy: b.list(what & 8 != 0, &mut numbers)?,
            rotate: b.list(what & 16 != 0, &mut numbers)?,
            length,
            fit: if what & 0x40 != 0 { LengthFit::SpacingAndGlyphs } else { LengthFit::Spacing },
            anchor: match more & 3 {
                0 | 1 => ChunkAnchor::Start,
                2 => ChunkAnchor::Middle,
                _ => ChunkAnchor::End,
            },
            keeps: match more >> 2 & 3 {
                0 | 1 => KeptSpaces::None,
                2 => KeptSpaces::Pre,
                _ => KeptSpaces::Wrap,
            },
            rtl,
            pad: [0; 4],
        })?;
    }
    let (starts, mode) = (nodes.as_slice(), WritingMode::Horizontal);
    let place = PlaceInput { spans: spans.as_slice(), numbers: numbers.as_slice(), nodes: starts, scale, mode };
    let before = Before::of(budget);
    let places = assign_places(budget, &place, text.input().styles, chars.as_mut_slice())?;
    let listed = spans.as_slice().iter().flat_map(|s| [s.x, s.y, s.dx, s.dy]);
    let listed = listed.fold(0u64, |n, l| n.saturating_add(l.of(numbers.as_slice()).len() as u64));
    let est = places_bound(chars.len() as u64, spans.len() as u64, listed, nodes.len() as u64);
    if !before.within(budget, est) {
        return Ok(Check::Violation("割り当ての手間か確保が見積もりを超えた"));
    }
    let (mut isolates, mut directed) = (MVec::new(budget), text.input().directed);
    if turned {
        for c in chars.as_mut_slice() {
            (c.level, c.seam) = (0, Seam::None);
        }
        let bidi = BidiInput { spans: ways.as_slice(), rtl: root.0, way: root.1 };
        (isolates, directed) = (settle_levels(budget, &bidi, chars.as_mut_slice())?, bidi.directed());
    }
    let input = TextInput { chars: chars.as_slice(), directed, ..text.input() };
    let shaped = shape_once(budget, fonts, &lists, &mut Variations::new(budget), &input)?;
    if shaped.runs.is_empty() {
        // 書体が 1 つもない
        return Ok(Check::Ok);
    }
    if let Some(v) = broken_runs(input.chars, &shaped) {
        return Ok(Check::Violation(v));
    }
    let before = Before::of(budget);
    let laid = arrange_text(budget, &input, &shaped, &place, places.as_slice(), isolates.as_slice())?;
    out.digest = layout_digest(chars.as_slice(), places.as_slice(), &laid);
    let size = cost::ArrangeSize {
        chars: chars.len() as u64,
        glyphs: shaped.glyphs.len() as u64,
        runs: shaped.runs.len() as u64,
        spans: spans.len() as u64,
        fitted,
        levels,
        depth: chars.as_slice().iter().map(|c| u64::from(c.level)).max().unwrap_or(0),
        isolates: isolates.len() as u64,
    };
    if !before.within(budget, arrange_bound(size)) {
        return Ok(Check::Violation("並べる手間か確保が見積もりを超えた"));
    }
    // 端の大きさ・間・倍率と、壊れた書体のとても大きい送りは、比べる誤差の幅の外
    let large = |v: f64, top: f64| !(-top..=top).contains(&v);
    let wild = |s: &TextStyle| [s.size, s.letter_spacing, s.word_spacing].iter().any(|&v| large(v, 1e3));
    let wild = input.styles.iter().any(wild) || shaped.runs.as_slice().iter().any(|r| large(r.scale, 8.0));
    let far = |r: &ShapedRun, v: i32| large(f64::from(v), f64::from(r.em) * 64.0);
    let strayed = |r: &ShapedRun, p: &GlyphPos| far(r, p.x_advance) || far(r, p.x_offset) || far(r, p.y_offset);
    let strayed = |r: &ShapedRun| r.glyphs.of(shaped.glyphs.as_slice()).iter().any(|g| strayed(r, &g.pos));
    let few = !wild && !shaped.runs.as_slice().iter().any(strayed);
    let asked = Asked { input: &input, shaped: &shaped, place: &place, isolates: isolates.as_slice() };
    verify_layout(budget, &asked, &laid, (few, fitted > 0, levels), out)
}
