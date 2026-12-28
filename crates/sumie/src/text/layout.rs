//! 字の位置（SVG 2 の「文字の位置を決める手順」と、Chrome の実測）。木も計算した値も知らない：T が S の値を写して渡す。
//!
//! 順は「S の節のたどり → **割り当て**（[`assign_places`]）→ 組版（H）→ **並べ方**（[`arrange_text`]）」。割り当ては書体を知らず、並べ方は
//! 組んだ結果の数だけを使う。組んだ結果が拡大の倍率と字の位置に依るのは、割り当ての立てる 2 つの印だけを通して：`TextChar::placed`（`x`・`y`
//! を書いた字）と `TextChar::apart`（倍率が 1 でないときの節の境と、一部の U+200C）。倍率が違えば、組んだ結果も使い回せない。
//!
//! 言葉：
//! - **かけら**（[`TextPiece`]）：位置と回転を 1 度に受ける、続きの字。塗りと線を重ねる順の区切りでもある（P が、かけらごとに塗りの全部 →
//!   線の全部の順で描く）
//! - **まとまり**（[`PlacedCell`]）：分けられない 1 つ（結合の記号の付いた字・合字）。H の `RunGlyph::cluster` が同じ字形
//! - **塊**：`x` か `y` を書いた字から、次のそういう字まで。`text-anchor` はこの単位で寄せる
//!
//! 節の境をまたぐまとまり（合字や記号が `tspan` の境をまたぐ）は、字形を前の部分に置き、残りの字は、そこから始まる新しいかけらの、長さ 0 の
//! まとまりにする（[`Builder::run`]）。字形が 1 つもないかけらもできる。

mod assign;
mod length;

pub(crate) use assign::{CharPlace, assign_places, place_bits};

use super::input::{TextInput, TextRange, TextRendering, TextStyle};
use super::shaped::{RunGlyph, ShapedRun, ShapedText, glyph_flags, marks};
use super::synth::synth_amount;
use crate::budget::{Budget, chunk_len};
use crate::cost::{self, ArrangeSize};
use crate::error::Error;
use crate::font::Synth;
use crate::math;
use crate::mem::{MVec, Plain};
use crate::unicode;
pub(crate) use length::STRETCH_LEVELS;
use length::settle_lengths;

/// [`assign_places`] の手間と確保の上限：`chars` 字・`spans` 要素・`x`・`y`・`dx`・`dy` の並びの長さの合計 `numbers`（同じ範囲を 2 つの
/// 並びが指せば 2 度数える）・文字の節 `nodes`。
#[allow(dead_code, reason = "T が見積もりに使う")]
pub(crate) const fn places_bound(chars: u64, spans: u64, numbers: u64, nodes: u64) -> (u64, u64) {
    cost::text_places(chars, spans, numbers, nodes, (size_of::<CharPlace>() as u64, assign::OPEN_SIZE))
}

/// [`arrange_text`] の手間と確保の上限（区切りの字と字形の範囲は、互いに重ならないこと）。`n.levels` には `spacingAndGlyphs` の要素の数を
/// 渡す（ここで段の上限に切る）。
#[allow(dead_code, reason = "T が見積もりに使う")]
pub(crate) const fn arrange_bound(mut n: ArrangeSize) -> (u64, u64) {
    let sizes = [
        size_of::<RunLook>() as u64,
        size_of::<TextPiece>() as u64,
        size_of::<PlacedGlyph>() as u64,
        size_of::<PlacedCell>() as u64,
        size_of::<Work>() as u64,
        length::FITTED_SIZE,
    ];
    if n.levels > STRETCH_LEVELS as u64 {
        n.levels = STRETCH_LEVELS as u64;
    }
    cost::text_arrange(n, sizes)
}

/// `text-anchor`。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) enum ChunkAnchor {
    Start,
    Middle,
    End,
}

impl Plain for ChunkAnchor {}

/// 空白の残し方：`white-space-collapse` が空白を残すか（`preserve`・`break-spaces`）と、残すなら `text-wrap-mode` が `wrap` か（Chrome の実測。
/// `text` は初めから `nowrap`）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) enum KeptSpaces {
    /// まとめる（`white-space` の `normal`・`nowrap`・`pre-line`）
    None,
    /// 残して、折り返さない（`pre` と、`xml:space="preserve"`）
    Pre,
    /// 残して、折り返す（`pre-wrap`・`break-spaces`）
    Wrap,
}

impl Plain for KeptSpaces {}

/// `lengthAdjust`。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) enum LengthFit {
    /// `spacing`：字の間を広げる
    Spacing,
    /// `spacingAndGlyphs`：字形も横に伸ばす
    SpacingAndGlyphs,
}

impl Plain for LengthFit {}

/// 要素 1 つ（`text`・`tspan`・`a` など）の、位置の指定。[`PlaceInput::spans`] に行きがけの順で並ぶ。`a` と `display: contents` の要素は、位置の
/// 並びも `textLength` も空にして渡す（Chrome は、書いてあっても読まない。159 の実測）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) struct PlaceSpan {
    /// 要素の中の字（`TextInput::chars` の範囲。子孫の字を含む）
    pub(crate) chars: TextRange,
    /// `x`・`y`・`dx`・`dy` の並び（[`PlaceInput::numbers`] の範囲。ユーザー単位に解いた数。書いていなければ空）
    pub(crate) x: TextRange,
    pub(crate) y: TextRange,
    pub(crate) dx: TextRange,
    pub(crate) dy: TextRange,
    /// `rotate` の並び（同じく。度）
    pub(crate) rotate: TextRange,
    /// `textLength`（ユーザー単位。0 以下は、書いていないのと同じ）
    pub(crate) length: f64,
    pub(crate) fit: LengthFit,
    /// `text-anchor` の計算した値
    pub(crate) anchor: ChunkAnchor,
    /// 残す要素に直に入る字では、U+200C の前などで切れる（[`assign_places`]）
    pub(crate) keeps: KeptSpaces,
    pub(crate) pad: [u8; 5],
}

impl Plain for PlaceSpan {}

/// `text` 要素 1 つ分の、位置の指定。
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "T が作り、L が読む")]
pub(crate) struct PlaceInput<'a> {
    /// 要素（行きがけの順。1 つ目は `text` 自身）。位置の指定がなくても、直の子に文字の節のある要素はすべて並べる（直の親が替わる所で組みが
    /// 切れるため。`display: contents` の要素も）
    pub(crate) spans: &'a [PlaceSpan],
    /// 並びの置き場
    pub(crate) numbers: &'a [f64],
    /// 文字の節の始めの字（増える順。同じ番号が続いてもよい）
    pub(crate) nodes: &'a [u32],
    /// 画面への倍率（[`text_scale`]）。書き出しの倍率は含めない
    pub(crate) scale: f64,
    /// 縦書きか。`spans` の `x`・`dx` には書いた `y`・`dy` を、`y`・`dy` には書いた `x`・`dx` を入れて渡す
    pub(crate) vertical: bool,
}

/// 区切り（`ShapedRun`）1 つの、描く大きさと合成の量。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct RunLook {
    /// 1 em の大きさ（ユーザー単位。書体の大きさの調整か縮めた大文字の倍率を掛け、画面の px で切り捨てか四捨五入をしたもの）。0 にもなる
    /// （負の大きさ・小さな縮めた大文字など）
    pub(crate) size: f64,
    /// 使った画面への倍率（`geometricPrecision` は 1）
    pub(crate) scale: f64,
    /// 画面の px の、1 em の大きさ（`size` は、これを `scale` で割ったもの。四捨五入や切り捨ての元には、`size × scale` でなくこちらを使う）
    pub(crate) px: f64,
    pub(crate) synth: Synth,
}

impl Plain for RunLook {}

/// かけら 1 つ。中の点 (u, v)（u は字の進む向き、v は下向き。原点はかけらの頭のベースライン）は、
/// `(x + stretch × (u cos θ − v sin θ), y + u sin θ + v cos θ)` に置く（回してから横に伸ばす。Chrome と同じ）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct TextPiece {
    /// 字（`TextInput::chars` の範囲）
    pub(crate) chars: TextRange,
    /// 字形（[`TextLayout::glyphs`] の範囲）
    pub(crate) glyphs: TextRange,
    /// まとまり（[`TextLayout::cells`] の範囲）
    pub(crate) cells: TextRange,
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// 回転（度）
    pub(crate) rotate: f64,
    /// 横の伸び（`textLength`。ふつうは 1）
    pub(crate) stretch: f64,
    /// 送りの幅（伸ばす前。画面の 1/64 px に切り上げたもの）。送りの箱は u が 0 から `width` まで（0 以下なら箱はない）
    pub(crate) width: f64,
    /// 中の全部を下（v の向き）へずらす量（基準線の指定と、縦書きの基準線。並べ方は 0 を入れ、T が書体の高さから決める）
    pub(crate) sink: f64,
    /// 縦書きか（1 か 0）：u は下、v は左へ向く（回して伸ばしてから、さらに 90 度回す）
    pub(crate) vertical: u32,
    pub(crate) pad: u32,
}

impl Plain for TextPiece {}

/// 字形 1 つの原点。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct PlacedGlyph {
    /// 原点（ユーザー単位）
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// 字形（`ShapedText::glyphs` の番号）
    pub(crate) glyph: u32,
    /// 区切り（`ShapedText::runs` と [`TextLayout::runs`] の番号）
    pub(crate) run: u32,
    /// かけら（[`TextLayout::pieces`] の番号）
    pub(crate) piece: u32,
    pub(crate) pad: u32,
}

impl Plain for PlacedGlyph {}

/// まとまり 1 つの、送りの箱の左右（かけらの中の u。字の間・語の間を含み、横の伸びを含まない。負の間で `to < from` になりうる）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct PlacedCell {
    pub(crate) chars: TextRange,
    pub(crate) run: u32,
    pub(crate) piece: u32,
    pub(crate) from: f64,
    pub(crate) to: f64,
}

impl Plain for PlacedCell {}

/// `text` 要素 1 つ分の並べた結果。かけら・まとまり・字形は、それぞれ字の全部・まとまりの全部・字形の全部を、順にすき間なく覆う（組んだ結果が
/// [`arrange_text`] の前提を守るとき）。数はどれも有限で、大きさ・位置・幅は ±2⁹⁶ の内。
#[allow(dead_code, reason = "L が作り、T が読む")]
pub(crate) struct TextLayout<'b> {
    /// `ShapedText::runs` と同じ並び
    pub(crate) runs: MVec<'b, RunLook>,
    /// 字の順
    pub(crate) pieces: MVec<'b, TextPiece>,
    pub(crate) glyphs: MVec<'b, PlacedGlyph>,
    pub(crate) cells: MVec<'b, PlacedCell>,
}

/// 位置・長さの大きさの頭打ち。外から来た数はここで切る：足し引きと掛け算をくり返しても、f64 の範囲を出ない。
const FAR: f64 = (1u128 << 96) as f64;
/// 倍率として使う範囲（外なら 1 とみなす。描けば点にもならないか、画面に入らない）。
const SCALE_MIN: f64 = 1.0 / (1u64 << 60) as f64;
const SCALE_MAX: f64 = (1u64 << 60) as f64;

/// 数を [`FAR`] の内に切る（NaN は 0）。
fn bounded(v: f64) -> f64 {
    if v.is_nan() { 0.0 } else { math::clamp(v, -FAR, FAR) }
}

/// 数の決まった回りを、塊ごとに前払いする。回る前に 1 度ずつ [`Toll::step`] を呼ぶ（払う合計は「数 × 1 つの手間」ちょうど）。
struct Toll {
    left: u64,
    paid: u64,
    per: u64,
}

impl Toll {
    fn new(count: usize, per: u64) -> Toll {
        Toll { left: count as u64, paid: 0, per }
    }

    fn step(&mut self, budget: &Budget<'_>) -> Result<(), Error> {
        if self.paid == 0 {
            // 数えた回りを超えたら 1 つずつ払う（呼び手の数え違いでも、払わずには回らない）
            let n = self.left.min(chunk_len(self.per) as u64).max(1);
            budget.spend(n.saturating_mul(self.per))?;
            self.left = self.left.saturating_sub(n);
            self.paid = n;
        }
        self.paid = self.paid.saturating_sub(1);
        Ok(())
    }
}

/// 番号を並びの添字にする。
fn at(no: u32) -> usize {
    usize::try_from(no).unwrap_or(usize::MAX)
}

/// 並びの数を番号にする（u32 に入らなければ、大きすぎる）。
fn number(budget: &Budget<'_>, n: usize) -> Result<u32, Error> {
    u32::try_from(n).map_err(|_| budget.too_large())
}

/// 画面への倍率：`text` の座標から文書の画素までの変形（根の viewBox を含み、書き出しの倍率を含まない）の線形の部分 [a, b, c, d] から
/// √((a² + b² + c² + d²) ÷ 2)（B4）。Chrome は変形の数を f32 で持つので、先に f32 に丸める。
#[allow(dead_code, reason = "T が呼ぶ")]
pub(crate) fn text_scale(linear: [f64; 4]) -> f64 {
    let [a, b, c, d] = linear.map(|v| f64::from(v as f32));
    ((a * a + b * b + c * c + d * d) / 2.0).sqrt()
}

/// 倍率 1 とみなす、1 との差。回転の成分を f32 に丸めたときの倍率の誤差の上限（√2 × 2⁻²⁵ ≒ 4.215 × 10⁻⁸）のすぐ上。これより広げない：
/// 桁を落として書いた回転の行列（6 桁なら 1 との差は 10⁻⁷ ほど）は、ふつう Chrome でも 1 にならない。
const SCALE_NOISE: f64 = 4.3e-8;

/// 倍率を使える範囲に直す。回転の丸めの誤差は 1 にする：倍率がちょうど 1 かどうかで、節の境で組みが切れるかが変わる（[`assign_places`]）。
pub(crate) fn usable_scale(s: f64) -> f64 {
    let turn = s > 1.0 - SCALE_NOISE && s < 1.0 + SCALE_NOISE;
    if turn || !(SCALE_MIN..=SCALE_MAX).contains(&s) { 1.0 } else { s }
}

/// 文字の大きさ `size`（ユーザー単位）を、画面の px に直し、書体の大きさの調整 `scale` を掛けて、0.01 px の下へ切り捨てる（B4）。数も、積も、100 を
/// 掛けた積も f32 に丸める。掛ける順は Chrome の実測：0.01 px の境に来る 40 形（Menlo の `font-size-adjust`）の全部で、この順だけが合う。
fn cut_px(size: f64, s: f64, scale: f64) -> f64 {
    let hundredths = f64::from(size as f32 * s as f32 * scale as f32 * 100.0_f32);
    if hundredths.is_finite() { hundredths.floor() / 100.0 } else { size * s * scale }
}

/// 区切りの 1 em の大きさ（画面の px）：書体の大きさの調整を掛けてから、0.01 px へ切り捨てる。縮めた大文字だけは、整数の px へ四捨五入する（.5 は
/// 上。0 にもなる。積は f32 で、画面の px にしてから 0.7 を掛ける。大きさの調整は掛からないので、H は `run.scale` に 0.7 だけを入れる。どちらも
/// Chrome の実測）。
fn run_px(size: f64, s: f64, run: &ShapedRun) -> f64 {
    let size = math::max(bounded(size), 0.0);
    let scale = math::max(bounded(run.scale), 0.0);
    if run.marks & marks::SMALL == 0 {
        return cut_px(size, s, scale);
    }
    let small = f64::from(size as f32 * s as f32 * scale as f32);
    if small.is_finite() { (small + 0.5).floor() } else { size * s * scale }
}

/// 値の組 `style` の主な書体の、1 em の大きさ（画面の px）と、使った画面への倍率（外接の箱の高さを決める。`adjust` は、主な書体の
/// `font-size-adjust` の倍率、`scale` は [`PlaceInput::scale`]）。縮めた大文字の区切りでも、箱の高さは縮めない大きさで決まる。
pub(crate) fn main_px(style: &TextStyle, adjust: f64, scale: f64) -> (f64, f64) {
    let s = if style.rendering == TextRendering::GeometricPrecision { 1.0 } else { usable_scale(scale) };
    let (size, adjust) = (math::max(bounded(style.size), 0.0), math::max(bounded(adjust), 0.0));
    (bounded(cut_px(size, s, adjust)), s)
}

/// f32 に丸めた値（あふれれば、そのまま）。
fn narrow(v: f64) -> f64 {
    let narrow = f64::from(v as f32);
    if narrow.is_finite() { narrow } else { v }
}

/// 進んだ長さに足す 1 つ（字形の送り・字の間・語の間。画面の px）：f32 に丸めてから、1/65,536 px の 0 の側へ切り捨てる（Chrome の実測）。
/// かけらの幅の切り上げ（[`cut_width`]）が 1/64 px の境のどちらに来るかは、この切り捨てで決まる。字ごとに切れる文では、その 1 目盛りが字の数だけ
/// 積もる。
fn cut_step(px: f64) -> f64 {
    (narrow(px) * 65536.0).trunc() / 65536.0
}

/// 送りの丸めの順が替わる、1 em の大きさ（画面の px）。Chrome の実測：255.99 px と 256.01 px で分かれる（256 px ちょうどでは、どちらの順でも同じ値）。
const BIG_PX: f64 = 256.0;

/// かけらの幅（画面の px）を、1/64 px の上へ切り上げる（Chrome は、かけらごとに切り上げた幅で次のかけらを置く。1 字ずつ切れる文では
/// 積もって見える）。2²⁵ px 以上（1/64 px を単位とする 32 ビットの整数に入らない長さ）は、そのまま。
fn cut_width(px: f64) -> f64 {
    let narrow = f64::from(px as f32);
    if math::max(narrow, -narrow) < (1u32 << 25) as f64 { (narrow * 64.0).ceil() / 64.0 } else { px }
}

/// まとまりの後ろに、字の間と語の間を足すか（`c` はまとまりの始めの字）。語の間は U+0020 と U+00A0 だけ。字の間は、つながる文字
/// （[`marks::CURSIVE`]。語の間も入る 2 つの空白には足す）と、見えない字（BMP の Default_Ignorable と U+FFFC）には足さない（Chrome 159 の実測）。
fn takes_spacing(c: char, run_marks: u32) -> (bool, bool) {
    if c == ' ' || c == '\u{a0}' {
        return (true, true);
    }
    let hidden = c == '\u{fffc}' || (c <= '\u{ffff}' && unicode::props(c).ignorable());
    (run_marks & marks::CURSIVE == 0 && !hidden, false)
}

/// `trak` を足した回数の、`from` から `to` までの分（ほかの字形に結ぶ記号では、負にもなる）。
fn since(to: u32, from: u32) -> i64 {
    i64::from(to).saturating_sub(from.into())
}

fn char_at(input: &TextInput<'_>, i: u32) -> char {
    input.chars.get(at(i)).map_or('\0', |c| c.c)
}

/// 続きの字の、進んだ長さの数え：送りの和（画面の px。[`cut_step`] の値を、字形の順に足す）・`trak` を足した回数・字の間と語の間の数。
#[derive(Debug, Clone, Copy, Default)]
struct Advance {
    px: f64,
    tracks: i64,
    letters: u32,
    words: u32,
}

/// 区切りの、長さの物差し（`unit` だけがユーザー単位で、ほかは画面の px）。
#[derive(Debug, Clone, Copy)]
struct Ruler {
    /// 書体の単位 1 つ（ユーザー単位）
    unit: f64,
    /// 1 em の大きさ（画面の px。f32）と、1 em の単位の数
    px: f64,
    em: u32,
    /// `trak` で足す長さ（画面の px）と、字の間・語の間（画面の px。[`cut_step`] の値）
    track: f64,
    letter: f64,
    word: f64,
}

impl Ruler {
    /// `px` は 1 em の大きさ（画面の px）、`s` は画面への倍率。文字の大きさがちょうど 0 のときだけ、字の間と語の間は倍率で割れる
    /// （Chrome の実測）。間も倍率も、f32 に丸めてから掛ける。
    fn new(run: &ShapedRun, style: Option<&TextStyle>, px: f64, s: f64) -> Ruler {
        let thin = style.is_some_and(|s| bounded(s.size) == 0.0);
        let space = |v: f64| cut_step(narrow(bounded(v)) * if thin { 1.0 } else { narrow(s) });
        Ruler {
            unit: if run.em == 0 { 0.0 } else { px / s / f64::from(run.em) },
            px: narrow(px),
            em: run.em,
            track: if run.em == 0 { 0.0 } else { bounded(run.track) * (px / f64::from(run.em)) },
            letter: style.map_or(0.0, |s| space(s.letter_spacing)),
            word: style.map_or(0.0, |s| space(s.word_spacing)),
        }
    }

    /// 進んだ長さ（画面の px）。`trak` を足した回数は [`Builder::run`] が数える。
    fn length(&self, a: &Advance) -> f64 {
        a.px + f64::from(a.letters) * self.letter + f64::from(a.words) * self.word + a.tracks as f64 * self.track
    }

    /// 字形 1 つの送り（画面の px）。[`BIG_PX`] を超える字は、1 em に対する比を f32 に丸めてから掛ける。その下は f64 で、割ってから掛ける
    /// （掛けてから割ると、f32 への丸めのちょうど真ん中に来る値で、Chrome と 1 桁違うことがある）。
    fn step(&self, units: i32) -> f64 {
        let (units, em) = (f64::from(units), f64::from(self.em));
        if self.em == 0 {
            0.0
        } else if self.px > BIG_PX {
            cut_step(narrow(units / em) * self.px)
        } else {
            cut_step(units * (self.px / em))
        }
    }
}

/// 並べる途中のかけら。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Work {
    /// 頭の位置。横は [`settle_lengths`] まで、書いた `x` を入れる前の仮の座標。縦は [`Builder::finish`] で決める
    x: f64,
    /// 2 字目より後ろの字の位置（幅のない点）の、いちばん左と右。Chrome は寄せと `textLength` の端に数える。1 字のかけらでは使わない。
    /// ふつうは頭と同じで、まとまりの途中の字に書いた `dx` の分だけ離れる
    rest: f64,
    rest_end: f64,
    y: f64,
    width: f64,
    stretch: f64,
    /// 頭の字の指定（[`CharPlace`] と、前のまとまりから送られたもの）
    head: CharPlace,
    /// 頭の字の番号
    head_char: u32,
    /// いちばん内側の、効く `textLength` の要素（[`length`] の番号）
    owner: u32,
    many: bool,
    pad: [u8; 7],
}

impl Plain for Work {}

impl Work {
    /// 2 字目より後ろの字の位置を 1 つ入れる。
    fn add_point(&mut self, x: f64) {
        let (lo, hi) = if self.many { (self.rest, self.rest_end) } else { (x, x) };
        (self.rest, self.rest_end, self.many) = (math::min(lo, x), math::max(hi, x), true);
    }
}

/// 横の端から端（左, 右）。空は `None`。左は始めの最小、右は終わりの最大で、別々に取る（Chrome と同じ。負の幅では、右が左より左に
/// 来る）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Extent(Option<(f64, f64)>);

impl Extent {
    fn add(&mut self, from: f64, to: f64) {
        self.0 = Some(self.0.map_or((from, to), |(lo, hi)| (math::min(lo, from), math::max(hi, to))));
    }

    fn unite(&mut self, other: Extent, shift: f64) {
        if let Some((lo, hi)) = other.0 {
            self.add(lo + shift, hi + shift);
        }
    }

    /// かけら 1 つの始めと終わり。
    fn add_piece(&mut self, w: &Work) {
        self.add(w.x, w.x + w.width);
    }

    /// 2 字以上のかけらの、見えない字の位置（幅のない点）。
    fn add_rest(&mut self, w: &Work) {
        if w.many {
            self.add(w.rest, w.rest_end);
        }
    }
}

/// 並べている途中の全体。
struct Builder<'a, 'b> {
    budget: &'b Budget<'b>,
    places: &'a [CharPlace],
    works: MVec<'b, Work>,
    out: TextLayout<'b>,
    /// 閉じたかけらまでの、進んだ長さ：倍率が変わるまでは画面の px（1/64 の倍数）で足し、変わったらユーザー単位に直して移す
    pen: f64,
    pen_px: f64,
    scale: f64,
    /// 書いた `dx` の和（縦は [`Builder::finish`] で足す）
    drift_x: f64,
    /// まとまりの途中の字に書いた `dx`・`dy`（次のまとまりの頭の字のものになる。その字が `x`・`y` を持てば、その向きは消える）
    carry: CharPlace,
    /// 前のかけらに続いた頭の字の `dx`・`dy`：その字は動かず、後ろの字だけが動く（次の字が `x`・`y` を持てば、その向きは消える）
    sunk: CharPlace,
    /// 前のまとまりが、節の境から始まる字形のない残りだった（[`Builder::run`]）
    glue: bool,
    /// いまのかけらの中の長さ（画面の px）と、その px の倍率
    length: f64,
    length_scale: f64,
    /// [`PlaceInput::vertical`]
    vertical: bool,
}

/// 組んだ結果を並べる。`places` は [`assign_places`] の答え（同じ字の並び・同じ `place`）。`TextChar::placed`・`apart` の字は、必ず
/// 区切り（[`ShapedRun`]）の頭にあること：そうでないと、その字に字形がないとき、書いた `x`・`y` を読まない。区切りは、字も字形も、
/// 0 から終わりまで順にすき間なく並び、区切りの中の字形は `cluster` の小さい順に並ぶこと：そうでなければ、答えにもすき間や重なりができる
/// （重なりで見積もりを超えれば `Limit` で止まる）。
#[allow(dead_code, reason = "T が呼ぶ")]
pub(crate) fn arrange_text<'b>(
    budget: &'b Budget<'b>,
    input: &TextInput<'_>,
    shaped: &ShapedText<'_>,
    place: &PlaceInput<'_>,
    places: &[CharPlace],
) -> Result<TextLayout<'b>, Error> {
    let mut b = Builder {
        budget,
        places,
        works: MVec::new(budget),
        out: TextLayout {
            runs: MVec::with_capacity(budget, shaped.runs.len())?,
            pieces: MVec::new(budget),
            glyphs: MVec::with_capacity(budget, shaped.glyphs.len())?,
            cells: MVec::new(budget),
        },
        pen: 0.0,
        pen_px: 0.0,
        scale: 1.0,
        drift_x: 0.0,
        carry: CharPlace::EMPTY,
        sunk: CharPlace::EMPTY,
        glue: false,
        length: 0.0,
        length_scale: 1.0,
        vertical: place.vertical,
    };
    let screen = usable_scale(place.scale);
    for (no, run) in shaped.runs.as_slice().iter().enumerate() {
        budget.spend(cost::PLACE_RUN)?;
        let style = input.style(run.style);
        let precise = style.is_some_and(|s| s.rendering == TextRendering::GeometricPrecision);
        let s = if precise { 1.0 } else { screen };
        let px = run_px(style.map_or(0.0, |s| s.size), s, run);
        let look = RunLook { size: bounded(px / s), scale: s, px: bounded(px), synth: synth_amount(run.marks, px) };
        b.out.runs.push(look)?;
        let ruler = Ruler::new(run, style, px, s);
        b.run(number(budget, no)?, run, input, shaped.glyphs.as_slice(), &ruler, s)?;
    }
    b.close_piece()?;
    settle_lengths(budget, place.spans, b.works.as_mut_slice())?;
    b.finish()
}

impl<'b> Builder<'_, 'b> {
    /// 区切り 1 つの、まとまりと字形を足す。
    ///
    /// まとまりの途中に文字の節の頭（か、それと同じに扱う字。[`place_bits::NODE`]）があれば、字形は前の部分に置き、残りの字は、そこから始まる
    /// 新しいかけらの、長さ 0 のまとまりにする。次のまとまりは、`x`・`y` を書いた字か節の頭でなければ、そのかけらに続く（書いた `rotate` は
    /// 効かず、`dx`・`dy` はさらに次へ送る）。Chrome 159 の実測。
    ///
    /// `trak` を足した回数は、字形の位置では [`RunGlyph::tracks`]（付いた記号では、付いた先の字形の前まで）、まとまりとかけらの終わりでは
    /// [`glyph_flags::TRACKED`] の字形の数。
    fn run(
        &mut self,
        no: u32,
        run: &ShapedRun,
        input: &TextInput<'_>,
        all: &[RunGlyph],
        ruler: &Ruler,
        s: f64,
    ) -> Result<(), Error> {
        let glyphs = run.glyphs.of(all);
        let end = run.chars.to.min(number(self.budget, input.chars.len())?);
        let mut char_toll = Toll::new(at(end.saturating_sub(run.chars.from)), cost::PLACE_CELL);
        let mut glyph_toll = Toll::new(glyphs.len(), cost::PLACE_GLYPH);
        let (mut from, mut g) = (run.chars.from, 0usize);
        // かけらの中の、この区切りの始まりまでの長さと、そこからの進み
        let (mut base, mut gone) = (self.length_on(s), Advance::default());
        // 区切りの頭から `trak` を足した回数：ここまでと、いまのかけらの始まりまで
        let (mut tracks, mut origin) = (0u32, 0u32);
        // いまのまとまりが、前のまとまりの残りか
        let mut tail = false;
        while from < end {
            if self.starts_piece(from) {
                self.close_piece()?;
                self.open_piece(from, s)?;
                (base, gone, origin) = (0.0, Advance::default(), tracks);
            }
            self.glue = tail;
            // まとまりの字 [from, next)：字形のない字は前のまとまりに入る（区切りの頭なら次のまとまりに）
            let key = glyphs.get(g).map_or(from, |x| x.cluster.max(from));
            let piece = number(self.budget, self.works.len().saturating_sub(1))?;
            let start = (base + ruler.length(&gone)) / s;
            while let Some(glyph) = glyphs.get(g) {
                if tail || (glyph.cluster > key && glyph.cluster < end) {
                    break;
                }
                glyph_toll.step(self.budget)?;
                gone.tracks = since(glyph.tracks, origin);
                let x = (base + ruler.length(&gone)) / s + f64::from(glyph.pos.x_offset) * ruler.unit;
                let y = -f64::from(glyph.pos.y_offset) * ruler.unit;
                let source = number(self.budget, at(run.glyphs.from).saturating_add(g))?;
                self.out.glyphs.push(PlacedGlyph { x, y, glyph: source, run: no, piece, pad: 0 })?;
                gone.px += ruler.step(glyph.pos.x_advance);
                tracks = tracks.saturating_add(u32::from(glyph.flags & glyph_flags::TRACKED != 0));
                g = g.saturating_add(1);
            }
            gone.tracks = since(tracks, origin);
            if !tail {
                let (letter, word) = takes_spacing(char_at(input, from), run.marks);
                gone.letters = gone.letters.saturating_add(u32::from(letter));
                gone.words = gone.words.saturating_add(u32::from(word));
            }
            (self.length, self.length_scale) = (base + ruler.length(&gone), s);
            let next = glyphs.get(g).map_or(end, |x| x.cluster);
            let to = self.pass_chars(from, next, &mut char_toll)?;
            self.out.cells.push(PlacedCell {
                chars: TextRange { from, to },
                run: no,
                piece,
                from: bounded(start),
                to: bounded(self.length / s),
            })?;
            tail = to < next;
            from = to;
        }
        Ok(())
    }

    /// いまのかけらの長さを、倍率 `s` の画面の px で。倍率が同じなら、割って掛け戻さない（f64 の終わりの桁が動くだけで、幅の切り上げが
    /// 1 目盛り変わることがある）。
    fn length_on(&self, s: f64) -> f64 {
        if s == self.length_scale { self.length } else { self.length / self.length_scale * s }
    }

    /// `from` から始まるまとまりの前で、かけらを切るか（切らずに前のかけらに続くなら、書いた `dx`・`dy` は後ろの字だけを動かす）。
    fn starts_piece(&mut self, from: u32) -> bool {
        let Some(p) = self.places.get(at(from)) else { return self.works.is_empty() };
        if self.glue && p.set & (place_bits::X | place_bits::Y | place_bits::NODE) == 0 {
            self.sunk.take_shift(&self.carry);
            self.sunk.take_shift(p);
            self.carry = CharPlace::EMPTY;
            return false;
        }
        self.works.is_empty() || p.set & place_bits::CUT != 0 || (self.carry.set | self.sunk.set) != 0
    }

    /// かけらを始める。
    fn open_piece(&mut self, from: u32, s: f64) -> Result<(), Error> {
        self.budget.spend(cost::PLACE_PIECE)?;
        let mut head = self.places.get(at(from)).copied().unwrap_or(CharPlace::EMPTY);
        // `x`・`y` を書いた字では、前から送られてきたその向きのずれは消える
        if head.set & place_bits::X != 0 {
            (self.carry.dx, self.sunk.dx) = (0.0, 0.0);
        }
        if head.set & place_bits::Y != 0 {
            (self.carry.dy, self.sunk.dy) = (0.0, 0.0);
        }
        head.take_shift(&self.carry);
        head.take_shift(&self.sunk);
        (self.carry, self.sunk) = (CharPlace::EMPTY, CharPlace::EMPTY);
        if s != self.scale {
            self.pen += self.pen_px / self.scale;
            (self.pen_px, self.scale) = (0.0, s);
        }
        if head.set & place_bits::X != 0 {
            self.drift_x = 0.0;
        }
        self.drift_x = bounded(self.drift_x + head.dx);
        let x = self.pen + self.pen_px / self.scale + self.drift_x;
        self.works.push(Work {
            x,
            rest: x,
            rest_end: x,
            y: 0.0,
            width: 0.0,
            stretch: 1.0,
            head,
            head_char: from,
            owner: u32::MAX,
            many: false,
            pad: [0; 7],
        })?;
        let glyphs = number(self.budget, self.out.glyphs.len())?;
        let cells = number(self.budget, self.out.cells.len())?;
        self.out.pieces.push(TextPiece {
            chars: TextRange { from, to: from },
            glyphs: TextRange { from: glyphs, to: glyphs },
            cells: TextRange { from: cells, to: cells },
            x: 0.0,
            y: 0.0,
            rotate: if head.set & place_bits::ROTATE == 0 { 0.0 } else { head.rotate },
            stretch: 1.0,
            width: 0.0,
            sink: 0.0,
            vertical: self.vertical.into(),
            pad: 0,
        })?;
        (self.length, self.length_scale) = (0.0, s);
        Ok(())
    }

    /// いまのかけらを閉じる（幅を決めて、次の位置へ進む）。
    fn close_piece(&mut self) -> Result<(), Error> {
        let glyphs = number(self.budget, self.out.glyphs.len())?;
        let cells = number(self.budget, self.out.cells.len())?;
        let length = self.length_on(self.scale);
        let (Some(work), Some(piece)) = (self.works.last_mut(), self.out.pieces.last_mut()) else { return Ok(()) };
        let px = cut_width(length);
        work.width = px / self.scale;
        piece.width = bounded(work.width);
        piece.glyphs.to = glyphs;
        piece.cells.to = cells;
        self.pen_px += px;
        Ok(())
    }

    /// まとまりの字 [from, next) をかけらに入れる。途中に節の頭があれば、その手前まで。入れた終わりの次の字を返す。2 字目より後ろの字に
    /// 書いた `dx`・`dy` は次へ送り、`rotate` は読み飛ばす（`x`・`y` を書いた字は、必ず区切りの頭なので、ここには来ない）。字形は動かないが、
    /// 見えない位置（長さの両端に入る）は、書いた `dx` の和だけ動く。
    fn pass_chars(&mut self, from: u32, next: u32, toll: &mut Toll) -> Result<u32, Error> {
        let mut to = from;
        while to < next {
            if to > from
                && let Some(p) = self.places.get(at(to))
            {
                if p.set & place_bits::NODE != 0 {
                    break;
                }
                self.carry.take_shift(p);
            }
            toll.step(self.budget)?;
            if let Some(w) = self.works.last_mut()
                && to > w.head_char
            {
                w.add_point(bounded(w.x + self.sunk.dx + self.carry.dx));
            }
            to = to.saturating_add(1);
        }
        if let Some(piece) = self.out.pieces.last_mut() {
            piece.chars.to = to;
        }
        Ok(to)
    }

    /// 書いた `x`・`y` と寄せを入れ、字形を最後の位置に置く。
    fn finish(mut self) -> Result<TextLayout<'b>, Error> {
        let works = self.works.as_mut_slice();
        // 書いた x・y：書いた字の位置に移し、後ろも同じだけ動かす
        let (mut shift, mut y, mut first) = (0.0, 0.0, true);
        let mut toll = Toll::new(works.len(), cost::LENGTH_STEP);
        for w in works.iter_mut() {
            toll.step(self.budget)?;
            let head = w.head;
            if first || head.set & place_bits::X != 0 {
                shift = head.x + head.dx - w.x;
            }
            y = if first || head.set & place_bits::Y != 0 { head.y + head.dy } else { y + head.dy };
            w.x += shift;
            (w.rest, w.rest_end) = (w.rest + shift, w.rest_end + shift);
            w.y = y;
            first = false;
        }
        // 寄せ：塊ごとに（端を求めるのと、動かすのとで 2 度）
        let mut toll = Toll::new(works.len().saturating_mul(2), cost::LENGTH_STEP);
        let mut from = 0usize;
        while let Some(head) = works.get(from) {
            let (pen, anchor) = (head.x, head.head.anchor);
            let mut extent = Extent::default();
            let mut to = from;
            while let Some(w) = works.get(to) {
                if to > from && w.head.set & (place_bits::X | place_bits::Y) != 0 {
                    break;
                }
                toll.step(self.budget)?;
                extent.add_piece(w);
                extent.add_rest(w);
                to = to.saturating_add(1);
            }
            let (lo, hi) = extent.0.unwrap_or((pen, pen));
            let shift = match anchor {
                ChunkAnchor::Start => pen - lo,
                ChunkAnchor::Middle => pen - (lo + hi) / 2.0,
                ChunkAnchor::End => pen - hi,
            };
            for w in works.get_mut(from..to).into_iter().flatten() {
                toll.step(self.budget)?;
                w.x += shift;
            }
            from = to;
        }
        let mut toll = Toll::new(self.out.glyphs.len(), cost::PLACE_GLYPH);
        let glyphs = self.out.glyphs.as_mut_slice();
        let mut turns = Toll::new(works.len(), cost::PLACE_TURN);
        for (piece, w) in self.out.pieces.as_mut_slice().iter_mut().zip(works.iter()) {
            turns.step(self.budget)?;
            (piece.x, piece.y, piece.stretch) = (bounded(w.x), bounded(w.y), w.stretch);
            if self.vertical {
                (piece.x, piece.y) = (piece.y, piece.x);
            }
            let turn = turn_of(piece.rotate);
            for glyph in glyphs.get_mut(at(piece.glyphs.from)..at(piece.glyphs.to)).into_iter().flatten() {
                toll.step(self.budget)?;
                (glyph.x, glyph.y) = piece.point(turn, glyph.x, glyph.y);
            }
        }
        Ok(self.out)
    }
}

/// 回転（度）の (cos, sin)。
pub(crate) fn turn_of(degrees: f64) -> (f64, f64) {
    if degrees == 0.0 {
        return (1.0, 0.0);
    }
    let r = degrees * math::DEG_TO_RAD;
    (math::cos(r), math::sin(r))
}

#[allow(dead_code, reason = "T が呼ぶ")]
impl TextPiece {
    /// かけらの中の点 (u, v) をユーザー単位の座標にする（(cos, sin) は `rotate` の [`turn_of`]）。
    pub(crate) fn point(&self, (cos, sin): (f64, f64), u: f64, v: f64) -> (f64, f64) {
        let v = v + self.sink;
        let (along, down) = (self.stretch * (u * cos - v * sin), u * sin + v * cos);
        let (x, y) = if self.vertical != 0 { (-down, along) } else { (along, down) };
        (bounded(self.x + x), bounded(self.y + y))
    }

    /// 字形の線形の変形 [a, b, c, d]：1 em の座標（縦は上向き）の輪郭を、大きさ `size`（[`RunLook::size`]）で回し、横に伸ばす（縦は下向きになる）。原点は
    /// [`PlacedGlyph`]。
    pub(crate) fn linear(&self, size: f64) -> [f64; 4] {
        let (cos, sin) = turn_of(self.rotate);
        let [a, b, c, d] = [size * self.stretch * cos, size * sin, size * self.stretch * sin, -size * cos];
        if self.vertical != 0 { [-b, a, -d, c] } else { [a, b, c, d] }
    }

    /// 縦書きで立てる字形の、線形の変形（[`TextPiece::linear`] と同じ形）。
    pub(crate) fn upright(&self, size: f64) -> [f64; 4] {
        let (cos, sin) = turn_of(self.rotate);
        [size * cos, size * self.stretch * sin, size * sin, -size * self.stretch * cos]
    }
}

#[cfg(test)]
mod tests;
