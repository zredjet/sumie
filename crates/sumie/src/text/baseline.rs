//! 基準線のずれ（`dominant-baseline`・`alignment-baseline`・`baseline-shift`）の高さの計算（architecture.md §7.2 の D）。値を受けて値を返す
//! だけで、木・スタイル・組版の型を知らない。
//!
//! - 長さは画面の px（文字の大きさに、画面への倍率を掛けたもの）で、ずれは下が正。ユーザー単位に直す（倍率で割る）のは呼び手
//! - 上と下の高さは、名前で選んだ書体のものを、画面の px で別々に四捨五入したもの（代わりの書体で描く字でも変わらない）。`x` の高さは丸めない
//! - 基準線の高さは**字の直下の要素**の書体と大きさで決め、`baseline-shift` は書いた要素ごとの書体と大きさで決めて足す
//! - 位置の答え（[`Placed::at`]。DOM の口が返す値）は丸めない。描くときだけ、`tspan`・`a`・`textPath` の中の横書きの字を、[`Placed::nudge`] だけ
//!   縦に動かす（飾りの線も同じだけ動く）。丸めるのは箱のずれの和で、字の要素自身の `dominant-baseline` の分は入らない。和は、部分ごとに 1/64 px
//!   の升に載せてから足す（基準線の高さは四捨五入、`baseline-shift` は 1 つずつ 0 の側へ切り捨て）
//! - 飾りの線の高さは、字の箱の角（横書きは上の端、縦書きは左の端）を 1/64 px の升へ 0 の側に切り捨てた所から数える（[`Placed::line_y`]・
//!   [`Placed::line_x`]）。`y` そのものを切り捨てるのとは、箱が座標の負の側に出る字（平行移動した `g` の中の小さい `y`）で違う
//!
//! どの値も Chrome 159 を測って決めた（ADR-242・ADR-253）。答えは、どんな入力でも有限（±2⁹⁶ の内）。

use crate::math;

/// 長さ・ずれの大きさの頭打ち（`text::layout` の決めと同じ値）。足し引きと掛け算をくり返しても、f64 の範囲を出ない。
const FAR: f64 = (1u128 << 96) as f64;

/// 数を [`FAR`] の内に切る（NaN は 0）。`text::layout` の中だけの同じ名前の関数と同じ決めで、D をつなぐときに 1 つにまとめる。
pub(crate) fn bounded(v: f64) -> f64 {
    if v.is_nan() { 0.0 } else { math::clamp(v, -FAR, FAR) }
}

/// 四捨五入（ちょうど .5 は大きい方へ）。
pub(crate) fn half_up(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// 1/64 px に、0 の側へ切り捨てる。
pub(crate) fn cut64(v: f64) -> f64 {
    (v * 64.0).trunc() / 64.0
}

/// 1/64 px に四捨五入する（ちょうど .5 は小さい方へ。[`half_up`] と逆）。
fn near64(v: f64) -> f64 {
    (v * 64.0 - 0.5).ceil() / 64.0
}

/// f32 に丸める（Chrome が f32 で持つ値と同じにする）。
pub(crate) fn single(v: f64) -> f64 {
    f64::from(bounded(v) as f32)
}

/// ユーザー単位の値を、画面の px にする。Chrome は値も倍率も f32 で持つので、f32 に丸めてから掛ける（積も f32）。**文字の大きさ・長さ・位置
/// （[`Placed::line_y`] の `y`、[`Placed::line_x`] の `x`、`decor::Run::x`）のどれも、この口を通す**：f64 で掛けると、45 × 0.7（f64 では
/// 31.499…、f32 では 31.5）のような所で、線が 1 px ずれる。`dy`・`dx` は、`y`・`x` と別々にこの口を通し、足すたびに f32 に丸める。
///
/// 文字の大きさは 2 つを使い分ける（`font-size-adjust` のある字で違う。Chrome 159 の実測）：
/// - **書いた大きさ**（`font-size`。調整の前）の [`screen_px`]：`baseline-shift` の %（[`Shift::Percent`]）と、自動と % の太さ（`decor::line_weight`）。
///   `em` の長さも、調整の前の大きさで解いておく
/// - **主な書体の大きさ**（`text::layout::main_px` の答え。調整の後で、0.01 px に切り捨てたもの）：上下の高さ・`x` の高さ・`central` の線の式
///   （[`Extents`]）と、`from-font` の太さ（`decor::from_font`）
///
/// 縮めた小文字（`small-caps`）と代わりの書体の字でも、この 2 つのまま（区切りごとの `text::layout::RunLook::px` は使わない）。
#[allow(dead_code, reason = "D をつなぐ単位が使う")]
pub(crate) fn screen_px(value: f64, scale: f64) -> f64 {
    // f32 どうしの積は f64 で正確に出るので、丸めは 1 回だけ
    single(single(value) * single(scale))
}

/// 基準線の種類。`text-top`・`use-script`・`no-change`・`reset-size` は値を書いていないのと同じ（呼び手が落とす）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Baseline {
    /// `alphabetic` と、横書きの `auto`。`alignment-baseline` の `baseline` は、これではなく `auto` と同じ（[`Placing::align`] を None にする）
    Alphabetic,
    /// `x` の高さの半分
    Middle,
    /// 上と下の真ん中。縦書きの `auto`（寝かせる書き方を除く）
    Central,
    Hanging,
    Mathematical,
    /// `text-before-edge`・`before-edge`
    Top,
    /// `text-after-edge`・`after-edge`・`ideographic`
    Bottom,
}

/// 字の書体の高さと大きさ（画面の px）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Extents {
    up: f64,
    down: f64,
    x_height: f64,
    px: f64,
}

impl Extents {
    /// `up`・`down` は、画面の px で別々に四捨五入した上と下の高さ（下も正）。`x_height` は [`x_height`] の答え。`px` は、主な書体の大きさ
    /// （`text::layout::main_px` の答え。[`screen_px`] だと、12.5 px × 1.2 が f32 で 15 をわずかに超え、`central` の線が 1 px ずれる）。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn new(up: f64, down: f64, x_height: f64, px: f64) -> Extents {
        Extents { up: bounded(up), down: bounded(down), x_height: bounded(x_height), px: math::max(bounded(px), 0.0) }
    }

    pub(crate) fn up(&self) -> f64 {
        self.up
    }

    pub(crate) fn down(&self) -> f64 {
        self.down
    }

    pub(crate) fn x_height(&self) -> f64 {
        self.x_height
    }

    pub(crate) fn px(&self) -> f64 {
        self.px
    }

    /// 基準線を `y` に合わせるために、アルファベットのベースラインを動かす量（下が正）。
    pub(crate) fn drop(&self, kind: Baseline) -> f64 {
        match kind {
            Baseline::Alphabetic => 0.0,
            Baseline::Middle => self.x_height / 2.0,
            Baseline::Central => (self.up - self.down) / 2.0,
            Baseline::Hanging => self.up * 0.8,
            Baseline::Mathematical => self.up * 0.5,
            Baseline::Top => self.up,
            Baseline::Bottom => -self.down,
        }
    }

    /// `baseline-shift` の動かす量（下が正）。書いた要素の書体と大きさの [`Extents`] で呼び、[`Shifts::with`] で足していく。
    pub(crate) fn shift_of(&self, shift: Shift) -> f64 {
        match shift {
            Shift::Sub => (self.up + self.down) / 2.0,
            Shift::Super => -(self.up + self.down) / 2.0,
            Shift::Length { len, scale } => -screen_px(len, scale),
            // % は、四捨五入した文字の大きさに対する割合。Chrome は大きさをユーザー単位に戻してから割合を取り、1 回ごとに f32 に丸める（58% × 25 が
            // 14.5 に届くか、−50% × 15 px × 1.5 倍が 11.5 に届かないかは、この順で決まる）
            Shift::Percent { percent, px, scale } => {
                let user = single(half_up(bounded(px)) / single(scale));
                let part = single(single(user * bounded(percent)) / 100.0);
                -screen_px(part, scale)
            }
        }
    }
}

/// `baseline-shift` の値（`baseline` は 0 の長さ）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Shift {
    Sub,
    Super,
    /// ユーザー単位の長さと、画面への倍率。正は上へ。`em` は、書いた数 × 調整の**前**の `font-size` を f64 のまま渡す（積だけを f32 に
    /// 丸める。書いた数を先に f32 に丸めると、0.59em × 50 が 29.5 に届かない）
    Length {
        len: f64,
        scale: f64,
    },
    /// `percent` は書いた数のまま（50% は 50）、`px` は、書いた要素の文字の大きさ（調整の**前**の [`screen_px`]）、`scale` は
    /// 画面への倍率
    Percent {
        percent: f64,
        px: f64,
        scale: f64,
    },
}

/// `baseline-shift` の積もり（画面の px。下が正）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shifts {
    /// 丸めない和
    sum: f64,
    /// 1 つずつ 1/64 px へ切り捨ててから足した和（描くときの丸めに使う）
    cut: f64,
}

impl Shifts {
    /// 1 つも書いていない
    pub(crate) const NONE: Shifts = Shifts { sum: 0.0, cut: 0.0 };

    /// 1 つ足す（[`Extents::shift_of`] の答えを、外の要素から内の要素へ。`text` 自身のものも入れる）。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn with(self, one: f64) -> Shifts {
        let one = bounded(one);
        Shifts { sum: bounded(self.sum + one), cut: bounded(self.cut + cut64(one)) }
    }
}

/// 字 1 つの基準線の決まり。どの値も、`auto` をほかの値に直してから渡す（`text` の `auto` は、横書きと寝かせる縦書きなら
/// [`Baseline::Alphabetic`]、ほかの縦書きなら [`Baseline::Central`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placing {
    /// `text` 要素の `dominant-baseline`
    pub(crate) text: Baseline,
    /// 字の直下の要素の `dominant-baseline`（書いたか受け継いだ値）。`auto` なら None（`text` の値に戻る）
    pub(crate) own: Option<Baseline>,
    /// 字の直下の要素の `alignment-baseline`（`auto`・`baseline`・効かない値・`text` に書いたものは None）
    pub(crate) align: Option<Baseline>,
    /// 書字方向の既定（`text` の `auto` を直した値）
    pub(crate) usual: Baseline,
    pub(crate) shifts: Shifts,
    /// 描くときに丸めるか：横書きで、字が `tspan`・`a`・`textPath` の中にある（`text` の直下でない）
    pub(crate) snapped: bool,
}

/// 字 1 つの、アルファベットのベースラインの置き場（画面の px。`y`・`dy` で決まる点から、下が正）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed {
    /// 丸めない位置（DOM の口の値）
    pub(crate) at: f64,
    /// 字を描くときだけ足す量。およそ ±0.5 の内（升に載せる分だけ、部分 1 つにつき 1/64 まで広がる）。`tspan` などの中でなければ 0
    pub(crate) nudge: f64,
    /// 部分ごとに 1/64 px の升に載せて足した位置（丸める前）
    shift: f64,
    /// `shift` から、丸めて動く量（丸めなければ 0）
    snap: f64,
    /// 字の箱の上下の高さ
    up: f64,
    down: f64,
}

impl Placed {
    /// 横書きの、飾りの線が乗るベースライン（`decor::Run::y`）。`y` は、`y`・`dy` で決まる点の画面の px（[`screen_px`] の答え。文字の座標）。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn line_y(&self, y: f64) -> f64 {
        bounded(cut64(bounded(y) + self.shift - self.up) + self.up + self.snap)
    }

    /// 縦書きの、アルファベットのベースラインの x（`decor::Run::x`。このとき `decor::Run::lead` は下の高さ）。`x` は、`x`・`dx` で決まる点の画面の
    /// px（文字の座標）。ずれは字の上の向き ＝ 右へ動く。字の上が左を向く `sideways-lr` には使えない（測っていない）。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn line_x(&self, x: f64) -> f64 {
        bounded(cut64(bounded(x) - self.shift - self.down) + self.down)
    }
}

impl Placing {
    /// 字の直下の要素の書体と大きさの `extents` で、置き場を決める。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn settle(&self, extents: &Extents) -> Placed {
        // 位置と、丸める箱のずれの和（どちらも `baseline-shift` の前）。`alignment-baseline` は、字の要素の箱を `text` の基準線から外して合わせる。
        // そのとき、要素自身の `dominant-baseline`（`auto` なら書字方向の既定）の分は箱のずれから引かれる（ふつうは `text` の値と同じで消える）
        let on_grid = |grid: fn(f64) -> f64| {
            let text = grid(extents.drop(self.text));
            let own = self.own.map(|k| grid(extents.drop(k)));
            match self.align.map(|k| grid(extents.drop(k))) {
                Some(align) => {
                    let boxes = align + (text - own.unwrap_or_else(|| grid(extents.drop(self.usual))));
                    (if own.is_none() { boxes } else { align }, boxes)
                }
                None => (own.unwrap_or(text), text),
            }
        };
        let at = bounded(on_grid(|v| v).0 + self.shifts.sum);
        let (on, boxes) = on_grid(near64);
        let moved = boxes + self.shifts.cut;
        let shift = bounded(on + self.shifts.cut);
        let snap = if self.snapped { half_up(moved) - moved } else { 0.0 };
        let nudge = if self.snapped { shift + snap - at } else { 0.0 };
        Placed { at, nudge, shift, snap, up: extents.up, down: extents.down }
    }
}

/// `x` の高さ（画面の px。丸めない）。`glyph`・`written`・`ascent` は書体の単位で、`upem` は 1 em の単位の数：`glyph` は「x」の字形の上の端（字形は
/// あるが輪郭がなければ 0、字形がなければ None）、`written` は `OS/2` の `sxHeight`（`font::metrics::Metrics::x_height`。版 1 までの表と 0 以下の値は、
/// 読む側が落としているので 0）、`ascent` は上の高さ。`px` は主な書体の大きさ（`text::layout::main_px` の答え）。
#[allow(dead_code, reason = "D をつなぐ単位が使う")]
pub(crate) fn x_height(glyph: Option<f64>, written: f64, ascent: f64, upem: f64, px: f64) -> f64 {
    let top = match glyph {
        Some(top) => bounded(top),
        None if written > 0.0 => bounded(written),
        None => bounded(ascent) * 2.0 / 3.0,
    };
    // 先に掛ける（先に割ると、1 em が 2 のべきでない書体の半分が、1/64 px のちょうど .5 を外れる）
    bounded(top * bounded(px) / bounded(upem))
}

#[cfg(test)]
mod tests;
