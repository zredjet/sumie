//! 飾りの線（`text-decoration` の下線・上線・取り消し線）の計算（architecture.md §7.2 の D）。値を受けて値を返すだけで、木・スタイル・組版の
//! 型を知らない。
//!
//! 1 本の線は、字の基準線（丸めて動いたあと。`baseline::Placed::nudge`）を軸に、次の順に決まる：
//! 1. 太さ（[`line_weight`]）と、アルファベットのベースラインから見た高さ（[`line()`]）。高さの式は、字の直下の要素の `dominant-baseline` が `central`
//!    （縦書きの `auto` も）か、ほかか、の 2 つ（[`LineRule`]）
//! 2. 線の形（[`Line::form`]）：実線・二重は寄せない。点線・破線は**文字の座標**で整数の升に寄せ、波は**画面の座標**で寄せる。点・棒・波の数は、
//!    作る前に式で出る（[`LineShape::count`]）
//! 3. 途切れ：線の種類ごとの帯（[`Line::band`]）を字の輪郭が通る所の左右の端（[`ink`]）に余白を足して、切れ目（[`Line::gap`]）にする。先に描く
//!    **同じ種類の**外の線の切れ目は、外の線の行（[`Line::rows`]）だけ、後の線にも残る。残る所の矩形は [`keep_rects`]。途切れない文字の表は
//!    [`noskip`]
//!
//! 座標：長さは画面の px（文字の大きさに画面への倍率を掛けたもの）で、縦は下が正。**文字の座標**は、文字の座標系の値に倍率だけを掛けたもので、
//! 平行移動を含まない。**画面の座標**は平行移動も入れた画素の位置で、軸ごとの [`Axis`] で移る（裏返しと直角の回転は、平行移動の方を文字の
//! 向きに直して足す）。向きが逆の軸では、ちょうど .5 の寄せと、ちょうど整数に乗る端の行が、画面で決めるのと文字の側で決めるのとで違う。
//! Chrome は、切れ目（[`Line::gap`]）と外の線の行（[`Line::rows`]）は画面の側で、波（[`Line::form`]）は文字の側で決める。
//!
//! 縦書きは、字の始点 (x′, y′) に書いた**横書きの線**として渡し、答えの全部を (x′, y′) のまわりに 90 度回す。x′ は画面の x の、アルファベットの
//! ベースライン（`baseline::Placed::line_x`）、y′ は並ぶ向きの始点を 1/64 px へ切り捨てたもの（`baseline::cut64`）で、`Run::x` ＝ x′、`Run::y` ＝ y′、
//! `Run::lead` ＝ 下の高さ（箱の左の端まで）。頭の寄せは回す前の座標でするので、並ぶ向きの y を `x` に入れてはいけない。
//!
//! 字を横に伸ばす（`spacingAndGlyphs`。倍率 k）ときは、2 つの座標が混ざる：線の形（[`Line::form`]。`Run::len` も）は**伸ばす前**で、描くときに線の
//! 頭のまわりに横へ k 倍する。墨・切れ目・[`keep_rects`] は**伸ばした後**で、渡す範囲は [`LineShape::clip_area`] の左右を同じに k 倍したもの。
//!
//! どの値も Chrome 159 を測って決めた（ADR-241・ADR-253）。答えは、どんな入力でも有限で、点・棒・波の数は、位置に依らず長さに比例する上限を持つ。

use super::baseline::{Baseline, Extents, bounded, cut64, half_up, single};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::spec::{CjkLang, cjk_lang};
use crate::geom::{PathRef, PathSeg, Point, Rect, Transform, cubic_at, cubic_extrema, quad_at};
use crate::math;
use crate::mem::{MVec, Plain, stable_sort};

pub(crate) mod noskip;

/// 線の種類。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineKind {
    Under,
    Over,
    /// 取り消し線（途切れない）
    Through,
}

/// 線の形。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineStyle {
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

/// `text-decoration-thickness` の値。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Thickness {
    Auto,
    /// 書体の太さ（画面の px。[`from_font`] の答え）
    FromFont(f64),
    /// 長さ（`em` などを直した px。画面への倍率を掛けない）。`em` は、書いた数 × 飾りを書いた要素の、調整の前の `font-size` を f64 のまま渡す（積だけ
    /// を f32 に丸める）
    Length(f64),
    /// 文字の大きさ（画面の px）に対する割合。書いた数のまま（50% は 50）
    Percent(f64),
}

/// 決まった太さ。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Weight {
    /// 太さ（画面の px。0 以上）
    t: f64,
    /// 長さか % が、四捨五入して 0 以下になった（`t` は 0）。実線と二重は描かず、点線・破線は通しの 1 px、波は 1 px の線で描く
    zero: bool,
}

/// 太さを決める。`px` は文字の大きさ（`font-size-adjust` の調整の**前**の [`screen_px`](super::baseline::screen_px)）。自動と
/// 書体の太さは丸めず、長さと % は四捨五入する。
pub(crate) fn line_weight(thickness: Thickness, px: f64) -> Weight {
    let px = bounded(px);
    let (v, whole) = match thickness {
        Thickness::Auto => (px / 10.0, false),
        Thickness::FromFont(v) => (bounded(v), false),
        Thickness::Length(v) => (half_up(single(v)), true),
        // 先に掛け、1 回ごとに f32 に丸める（Chrome と同じ。先に 100 で割ると、58% × 25 が 14.5 に届かない）
        Thickness::Percent(p) => (half_up(single(single(bounded(p) * px) / 100.0)), true),
    };
    // 半分にすると 0 になるほど小さい太さは、0 とみる
    if v >= f64::MIN_POSITIVE { Weight { t: v, zero: false } } else { Weight { t: 0.0, zero: whole } }
}

/// `post` の太さが 0 の書体の、下の高さに対する太さ（Chrome は書体の情報を macOS から読む。実際の書体 6 種 × 6 つの大きさで 0.2361〜0.2363）。
const NO_THICKNESS: f64 = 0.2362;

/// `from-font` の太さ（画面の px）。`written` は `post` の `underlineThickness`（`font::metrics::underline_thickness`。表がなければ None）、
/// `upem` は 1 em の単位の数、`descent` は下の高さ（1 em に対する比。正）、`px` は主な書体の大きさ（`text::layout::main_px` の答え。[`line_weight`] の
/// `px` と違い、`font-size-adjust` の調整の後）。取り消し線にも同じ値を使う。
///
/// 0（と、表のないとき）は、下の高さ（比を 16.16 に四捨五入したもの）を画面の px で切り上げたものの [`NO_THICKNESS`] 倍、負の値は 1 em の 1/1000（Chrome のとおり）。
#[allow(dead_code, reason = "D をつなぐ単位が使う")]
pub(crate) fn from_font(written: Option<i16>, upem: u16, descent: f64, px: f64) -> f64 {
    let px = math::max(bounded(px), 0.0);
    let v = match written.unwrap_or(0) {
        0 => bounded(half_up(bounded(descent) * 65536.0) / 65536.0 * px).ceil() * NO_THICKNESS,
        v if v < 0 => px / 1000.0,
        // 先に掛ける（先に割ると、145/1000 × 100 px が 14.5 に届かない）
        v => f64::from(v) * px / f64::from(upem.max(1)),
    };
    math::max(v, 0.0)
}

/// 高さの式の選び。縦書きか横書きかではなく、**字の直下の要素の `dominant-baseline`**（書いたか受け継いだ値）で決まる。飾りを書いた要素の値と
/// `alignment-baseline` は関わらない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineRule {
    /// アルファベットのベースラインから数える式。`middle` なら、上線が 1 px 上がることがある
    Plain { middle: bool },
    /// 字の真ん中から数える式（ADR-241 (3)）。`above`：下線が字の上（縦書きなら右）に出る言語（[`above`]）
    Central { above: bool },
}

impl LineRule {
    /// `own` は字の直下の要素の `dominant-baseline`（`auto` なら None）、`usual` は書字方向の既定（横書きと寝かせる縦書きは
    /// [`Baseline::Alphabetic`]、ほかの縦書きは [`Baseline::Central`]。`text` 要素の値ではない）。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn of(own: Option<Baseline>, usual: Baseline, above: bool) -> LineRule {
        match own.unwrap_or(usual) {
            Baseline::Central => LineRule::Central { above },
            kind => LineRule::Plain { middle: kind == Baseline::Middle },
        }
    }
}

/// 言語の札（字の要素の `xml:lang`・`lang`。なければ空）で、[`LineRule::Central`] の下線が字の上（縦書きなら右）に出るか：札がないか、札の表す
/// 文字が日本語か韓国語。札の読み方は、代わりの書体を選ぶ [`cjk_lang`] と同じ（札 160 で確かめた）。
#[allow(dead_code, reason = "D をつなぐ単位が使う")]
pub(crate) fn above(budget: &Budget<'_>, tag: &[u8]) -> Result<bool, Error> {
    if tag.is_empty() {
        return Ok(true);
    }
    Ok(matches!(cjk_lang(budget, tag)?, Some(CjkLang::Japanese | CjkLang::Korean)))
}

/// 高さの決まった線 1 本（長さはまだ）。高さはアルファベットのベースラインから、下が正。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Line {
    kind: LineKind,
    style: LineStyle,
    weight: Weight,
    /// 上の端
    top: f64,
    /// 点線・破線の中心（寄せる前。太さが 1 px 未満なら 1 px とみた中心）
    mid: f64,
    /// 二重の 2 本目と、波の中心のずれ（ほかは 0）
    step: f64,
}

/// 線の高さを決める。描かない線（太さ 0。長さと % の 0 は、実線と二重だけ）は None。
pub(crate) fn line(
    kind: LineKind,
    style: LineStyle,
    weight: Weight,
    rule: LineRule,
    extents: &Extents,
) -> Option<Line> {
    let Weight { t, zero } = weight;
    if t <= 0.0 && !(zero && matches!(style, LineStyle::Dotted | LineStyle::Dashed | LineStyle::Wavy)) {
        return None;
    }
    let (up, down, px) = (extents.up(), extents.down(), extents.px());
    // 上に出た線は、二重と波を上へずらす
    let (top, upward) = match (kind, rule) {
        (LineKind::Through, _) => (-up / 3.0 - t / 2.0, false),
        (LineKind::Under, LineRule::Plain { .. }) => (if zero { 1.0 } else { (t / 2.0).ceil() }, false),
        (LineKind::Over, LineRule::Plain { middle }) => {
            // `x` の高さの半分（1/64 px に切り捨ててから）が整数でなければ、字は半端な高さにあるので、もう 1 px 離す
            let half = (extents.x_height() * 64.0).floor() / 128.0;
            let more = if middle && half != half.floor() { 1.0 } else { 0.0 };
            (-(up + t.floor()) - more, true)
        }
        // 字の箱（中心から上下に px の半分ずつ）の外へ
        (LineKind::Under, LineRule::Central { above: true }) => {
            (-((up - down + px) / 2.0).ceil() - t.floor() - 1.0, true)
        }
        (LineKind::Under, LineRule::Central { above: false }) | (LineKind::Over, LineRule::Central { above: true }) => {
            (((px - up + down) / 2.0).floor() + 1.0, false)
        }
        (LineKind::Over, LineRule::Central { above: false }) => {
            (-up - t.floor() - math::rem_euclid(up - down, 2.0).floor(), true)
        }
    };
    let step = match (style, kind) {
        (LineStyle::Double, LineKind::Through) => (t + 1.0).floor(),
        (LineStyle::Double | LineStyle::Wavy, LineKind::Under | LineKind::Over) => {
            if upward {
                -(t + 1.0)
            } else {
                t + 1.0
            }
        }
        _ => 0.0,
    };
    // 1 px 以上の取り消し線の中心は、太さを引いて足し戻さずに求める（上の高さが 3 の倍数なら、中心がちょうど整数になる）
    let mid = if kind == LineKind::Through && t >= 1.0 { -up / 3.0 } else { top + math::max(t, 1.0) / 2.0 };
    Some(Line { kind, style, weight, top, mid, step })
}

/// 線を引く範囲（1 つの続きの字）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Run {
    /// 線の頭とアルファベットのベースライン（文字の座標。横書きの `y` は `baseline::Placed::line_y` の答え）。どちらも 1/64 px へ切り捨てて使う
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// 線の長さ（続きの字の幅 × 倍率。`text::layout` が切り捨てて足した幅をそのまま渡し、字ごとに足し直さない。字を横に伸ばすときは、伸ばす前の
    /// 長さ）。1/64 px へ切り上げて使う
    pub(crate) len: f64,
    /// 点線・破線の頭を寄せるときに、頭から引いておく長さ：横書きは 0、縦書きは箱の端までの下の高さ（`sideways-lr` は上の高さ）
    pub(crate) lead: f64,
    /// 並ぶ向き（`x`）と、字の下の向き（`y`）の、画面への写し方
    pub(crate) across: Axis,
    pub(crate) down: Axis,
    pub(crate) snap: WaveSnap,
}

/// 文字の座標の軸 1 つの、画面の座標への写し方（平行移動・一様な倍率・裏返し・直角の回転だけ）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Axis {
    /// 平行移動（文字の向きに直したもの：画面の座標は ±(値 ＋ `by`)）。直角の倍数の向きだけなので、画面の平行移動の x か y の、符号だけを替えた
    /// 値になる。倍率で割って掛け戻さない（端数がずれて、行が替わる）
    pub(crate) by: f64,
    /// 値の増える向きが、画面では左か上になる（180 度の回転・裏返しのほか、縦書きの、字の下の向き）
    pub(crate) back: bool,
}

impl Axis {
    /// 画面の画素に四捨五入する。ちょうど .5 は、画面で大きい方へ。
    fn pixel(&self, v: f64) -> f64 {
        let by = bounded(self.by);
        if self.back { (v + by - 0.5).ceil() - by } else { half_up(v + by) - by }
    }

    /// `top` から `bottom` までが触れる画面の画素の行（画面で小さい方の端の行から、大きい方の端の行まで。大きい方の端がちょうど整数なら、その先の
    /// 1 行も入る）。
    fn lines(&self, top: f64, bottom: f64) -> (f64, f64) {
        let by = bounded(self.by);
        let (top, bottom) = (top + by, bottom + by);
        if self.back {
            (top.ceil() - 1.0 - by, bottom.ceil() - by)
        } else {
            (top.floor() - by, bottom.floor() + 1.0 - by)
        }
    }
}

/// 波を画面の画素に寄せるか。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "D をつなぐ単位が選ぶ")]
pub(crate) enum WaveSnap {
    /// 頭も高さも寄せる：文字から画面への変形が、平行移動・一様な倍率・裏返し・直角の回転だけ
    Both,
    /// 高さだけ寄せる：同じ変形で、字を横に伸ばす（`spacingAndGlyphs`。頭は、伸ばす前の座標のまま）
    Row,
    /// 寄せない：ほかの変形
    Off,
}

/// 線の形（文字の座標）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LineShape {
    Empty,
    Bars(Bars),
    Dashes(Dashes),
    Wave(Wave),
}

/// 実線（1 本）か二重（2 本）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bars {
    pub(crate) from: f64,
    pub(crate) to: f64,
    pub(crate) top: f64,
    pub(crate) t: f64,
    /// 2 本目の上の端
    pub(crate) second: Option<f64>,
}

/// 点線か破線。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Dashes {
    /// 1 本目の頭（丸い端なら、丸の中心）
    pub(crate) from: f64,
    /// 最後の終わり（丸い端なら、丸の中心）。ここで切る
    pub(crate) to: f64,
    /// 中心の高さと太さ
    pub(crate) y: f64,
    pub(crate) t: f64,
    /// 棒の長さと、頭から次の頭まで
    pub(crate) on: f64,
    pub(crate) period: f64,
    pub(crate) count: u64,
    /// 両端が丸い（半径は太さの半分。棒の長さ 0 は丸）
    pub(crate) round: bool,
}

impl Dashes {
    /// `k` 番目の棒の左右の端。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn dash(&self, k: u64) -> (f64, f64) {
        // 最後の点の頭は、刻みの丸めで端を越えうる
        let from = math::min(self.from + k as f64 * self.period, self.to);
        (from, math::min(from + self.on, self.to))
    }
}

/// 波。`from`・`to` と `top`・`bottom` の矩形で切る。上下の端は画素に寄せない（Chrome と同じに、寄せた波の上下の端の行が薄くなる）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Wave {
    pub(crate) from: f64,
    pub(crate) to: f64,
    pub(crate) top: f64,
    pub(crate) bottom: f64,
    /// 1 つ目の周期の頭と、中心の高さ
    pub(crate) head: f64,
    pub(crate) y: f64,
    /// 線の太さ
    pub(crate) t: f64,
    /// 周期の半分と、制御点の高さ
    pub(crate) half: f64,
    pub(crate) amp: f64,
    pub(crate) count: u64,
}

impl Wave {
    /// `k` 番目の周期の 3 次曲線（下へ、上へ、の順に振れる）。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn cubic(&self, k: u64) -> [Point; 4] {
        let at = |halves: f64| self.head + (2.0 * k as f64 + halves) * self.half;
        [
            Point::new(at(0.0), self.y),
            Point::new(at(1.0), self.y + self.amp),
            Point::new(at(1.0), self.y - self.amp),
            Point::new(at(2.0), self.y),
        ]
    }
}

impl LineShape {
    /// 矩形・点・棒・周期の数。波は、長さが位置の桁に埋もれれば 0 になりうる。
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn count(&self) -> u64 {
        match self {
            LineShape::Empty => 0,
            LineShape::Bars(b) => 1u64.saturating_add(u64::from(b.second.is_some())),
            LineShape::Dashes(d) => d.count,
            LineShape::Wave(w) => w.count,
        }
    }

    /// 途切れる線の、[`keep_rects`] に渡す範囲。実線は線の矩形そのもので、残る矩形をそのまま塗る。ほかの形は、残る矩形を切り抜きに使うので、形の縁に
    /// 切り抜きの縁が重ならない（縁の画素の被覆が 2 度掛からない）ように、形より 1 px 広い。波の左右だけは、線の端でちょうど切る。
    pub(crate) fn clip_area(&self) -> Rect {
        let widened = |x0: f64, x1: f64, y0: f64, y1: f64| Rect { x0, y0: y0 - 1.0, x1, y1: y1 + 1.0 };
        match self {
            LineShape::Empty => Rect::EMPTY,
            LineShape::Bars(Bars { from, to, top, t, second: None }) => {
                Rect { x0: *from, y0: *top, x1: *to, y1: top + t }
            }
            LineShape::Bars(Bars { from, to, top, t, second: Some(second) }) => {
                widened(from - 1.0, to + 1.0, math::min(*top, *second), math::max(*top, *second) + t)
            }
            LineShape::Dashes(d) => {
                let (r, cap) = (d.t / 2.0, if d.round { d.t / 2.0 } else { 0.0 });
                widened(d.from - cap - 1.0, d.to + cap + 1.0, d.y - r, d.y + r)
            }
            LineShape::Wave(w) => Rect { x0: w.from, y0: w.top, x1: w.to, y1: w.bottom },
        }
    }
}

/// 送りの和を 1/64 px に切り上げる（`text::layout` のかけらの幅と同じに、f32 にしてから）。
fn raise64(v: f64) -> f64 {
    (f64::from(v as f32) * 64.0).ceil() / 64.0
}

/// 波の高さの、制御点の高さに対する比（√3 ÷ 6）。曲線は 3·d·s(1 − s)(1 − 2s) で、いちばん遠いのは s ＝ (3 ∓ √3)/6。
const SWING: f64 = 0.288_675_134_594_812_9;

impl Line {
    /// 線の形を作る。
    pub(crate) fn form(&self, run: &Run) -> LineShape {
        let (x, y, t) = (cut64(bounded(run.x)), cut64(bounded(run.y)), self.weight.t);
        let len = raise64(bounded(run.len));
        if len <= 0.0 {
            return LineShape::Empty;
        }
        let top = y + self.top;
        match self.style {
            LineStyle::Solid => LineShape::Bars(Bars { from: x, to: x + len, top, t, second: None }),
            LineStyle::Double => LineShape::Bars(Bars { from: x, to: x + len, top, t, second: Some(top + self.step) }),
            LineStyle::Wavy => LineShape::Wave(self.wave(x, len, top + self.step, self.reach(y), run)),
            LineStyle::Dotted | LineStyle::Dashed => {
                let lead = bounded(run.lead);
                let start = (x - lead).trunc();
                // 桁の大きな位置では、足し算の丸めで長さが伸びうる
                let long = math::min((x - lead + len).trunc() - start, len.ceil());
                if long <= 0.0 { LineShape::Empty } else { LineShape::Dashes(self.dashes(start + lead, long, y)) }
            }
        }
    }

    /// 頭 `from` から長さ `long`（1 以上の整数）の点線か破線。
    fn dashes(&self, from: f64, long: f64, y: f64) -> Dashes {
        let t = self.weight.t;
        let dotted = self.style == LineStyle::Dotted;
        let row = (y + self.mid).floor();
        let one_piece =
            |y: f64, t: f64| Dashes { from, to: from + long, y, t, on: long, period: long, count: 1, round: false };
        if self.weight.zero {
            return one_piece(row, 1.0);
        }
        if t < 0.5 {
            // 細かすぎる縞（点は t と t、棒は 3t と 2t）は、並べずに、同じ量の墨の通しの線にする（細いほど数が増えるのを止める）
            return one_piece(row, if dotted { t / 2.0 } else { t * 3.0 / 5.0 });
        }
        let w = math::max(half_up(t), 1.0);
        let y = row + if math::rem_euclid(w, 2.0) == 1.0 { 0.5 } else { 0.0 };
        if dotted {
            return self.dots(from, long, y, w);
        }
        let (on, off) = if w < 3.0 { (3.0 * w, 2.0 * w) } else { (2.0 * w, w) };
        if long <= 2.0 * on {
            return one_piece(y, t);
        }
        let pair = 2.0 * on + off;
        if long < pair {
            let k = long / pair;
            return Dashes { on: on * k, period: (on + off) * k, count: 2, ..one_piece(y, t) };
        }
        // 両端が棒で終わるように、間がいちばん `off` に近い数にする：間 n − 1 個のときの余りは long ＋ off − n(on ＋ off)
        let n = ((long + off) / (on + off)).floor();
        let n = nearer(n - 1.0, (long + off) - n * (on + off), on + off) + 1.0;
        // 同じ近さで多い方が、間のない 1 本になってしまうときは、少ない方（長さが棒 3 つ分ちょうど）
        let n = if long - n * on <= 0.0 { n - 1.0 } else { n };
        let gap = (long - n * on) / (n - 1.0);
        Dashes { on, period: on + gap, count: n as u64, ..one_piece(y, t) }
    }

    /// 点線（太さが 0.5 px 以上）。`w` は四捨五入した太さ。
    fn dots(&self, from: f64, long: f64, y: f64, w: f64) -> Dashes {
        let t = self.weight.t;
        let square = Dashes { from, to: from + long, y, t, on: long, period: long, count: 1, round: false };
        if w <= 3.0 {
            // 四角い点
            return if long <= 2.0 * w {
                square
            } else if long < 3.0 * w {
                Dashes { on: long / 3.0, period: long * 2.0 / 3.0, count: 2, ..square }
            } else {
                Dashes { on: w, period: 2.0 * w, count: (long / (2.0 * w)).ceil() as u64, ..square }
            };
        }
        // 丸い点。両端の丸が線の端に触れるように並べる
        let (from, room) = (from + w / 2.0, long - w);
        let one = Dashes { from, to: from, y, t, on: 0.0, period: 2.0 * w, count: 1, round: true };
        if room < w {
            return one;
        }
        if room == w {
            return Dashes { to: from + room, on: room, ..one };
        }
        let n = (room / (2.0 * w)).floor();
        let n = nearer(n, room - n * (2.0 * w), 2.0 * w);
        Dashes { to: from + room, period: room / n, count: (n + 1.0) as u64, ..one }
    }

    /// 波（`x` から `len` だけ。`mid` は寄せる前の中心、`reach` はそのまわりの升の上下の端）。
    fn wave(&self, x: f64, len: f64, mid: f64, reach: (f64, f64), run: &Run) -> Wave {
        let to = x + len;
        let base = math::max(self.weight.t, 1.0);
        let half = (2.0 * base + 1.0).floor() + 0.5;
        let amp = (3.0 * base + 1.0).floor() + 0.5;
        let t = if self.weight.zero { 1.0 } else { self.weight.t };
        // 向きが逆の軸でも、ちょうど .5 は文字の側で大きい方へ（Chrome の実測）
        let (dx, dy) = (bounded(run.across.by), bounded(run.down.by));
        let snapped = |v: f64, d: f64| half_up(v + d) - d;
        let (head, y) = match run.snap {
            WaveSnap::Both => (snapped(x, dx), snapped(mid, dy)),
            WaveSnap::Row => (x, snapped(mid, dy)),
            WaveSnap::Off => (x, mid),
        };
        // 線の端の外の周期も、太さの分だけ中へ出る
        let first = ((x - t - head) / (2.0 * half)).floor();
        let last = ((to + t - head) / (2.0 * half)).ceil();
        // 桁の大きな位置では、足し算の丸めで長さが伸びうる
        let most = ((len + 2.0 * t) / (2.0 * half)).ceil() + 1.0;
        let count = math::clamp(last - first, 0.0, most) as u64;
        let (top, bottom) = reach;
        Wave { from: x, to, top, bottom, head: head + first * 2.0 * half, y: y + 0.5, t, half, amp, count }
    }

    /// 途切れを見る帯の、縮める前の上下の端（文字の座標）。`y` は 1/64 px の升に載ったベースライン。
    fn reach(&self, y: f64) -> (f64, f64) {
        let t = self.weight.t;
        match self.style {
            LineStyle::Solid => (y + self.top, y + self.top + t),
            LineStyle::Double => {
                let (a, b) = (y + self.top, y + self.top + self.step);
                (math::min(a, b), math::max(a, b) + t)
            }
            LineStyle::Dotted | LineStyle::Dashed => {
                let (row, w) = ((y + self.mid).floor(), half_up(t));
                (row - w / 2.0, row + w / 2.0)
            }
            LineStyle::Wavy => {
                let amp = (3.0 * math::max(t, 1.0) + 1.0).floor() + 0.5;
                let (mid, h) = (y + self.top + self.step, amp * SWING + t / 2.0);
                (mid + (0.5 - h).floor(), mid + (0.5 + h).ceil())
            }
        }
    }

    /// 途切れを見る帯（ベースライン `y` から測る）。取り消し線は途切れないので None。
    pub(crate) fn band(&self, y: f64) -> Option<Band> {
        if self.kind == LineKind::Through {
            return None;
        }
        let y = cut64(bounded(y));
        // 点線・破線のほかは `y` に依らない（引いて足し戻す丸めを、覚えの鍵に入れない）
        let (top, bottom) = match self.style {
            LineStyle::Solid | LineStyle::Double | LineStyle::Wavy => self.reach(0.0),
            LineStyle::Dotted | LineStyle::Dashed => {
                let (top, bottom) = self.reach(y);
                (top - y, bottom - y)
            }
        };
        let lo = top + 0.5;
        Some(Band { lo, hi: math::max(bottom - 0.5, lo) })
    }

    /// この線の切れ目が、後に描く線にも残る行（文字の座標。画面の行 `floor(上の端)` から `floor(下の端)` まで）。`down` は [`Run::down`]。
    pub(crate) fn rows(&self, y: f64, down: Axis) -> (f64, f64) {
        let (top, bottom) = self.reach(cut64(bounded(y)));
        // 1 px より細い線は、上の端から 1 px とみる
        down.lines(top, math::max(bottom, top + 1.0))
    }

    /// 字の墨から切れ目を作る。字の原点は、線の頭 `head`（[`Run::x`]。1/64 px へ切り捨てる）から `at` だけ先（送りの和。丸めない）。`stretch` は
    /// 字を横に伸ばす倍率（余白も伸びる。`ink` と `at` は伸ばした後の値を渡す）、`across` は [`Run::across`] で、画面の画素に丸めない（斜めの字・
    /// 道の上の字）なら None。
    pub(crate) fn gap(&self, ink: InkSpan, head: f64, at: f64, stretch: f64, across: Option<Axis>) -> Option<Gap> {
        let margin = math::min(self.weight.t, MARGIN_MOST) * bounded(stretch).abs();
        let x = cut64(bounded(head)) + bounded(at);
        let (from, to) = (x + ink.left - margin, x + ink.right + margin);
        let (from, to) = across.map_or((from, to), |a| (a.pixel(from), a.pixel(to)));
        (from < to).then_some(Gap { from, to })
    }
}

/// 途切れの余白の上限（px）。余白は線の太さで、これより太い線でも広がらない。
const MARGIN_MOST: f64 = 13.0;

/// 数 `n`（0 以上の整数）と `n + 1` のうち、同じ長さを分けた 1 つ分が目安に近い方（同じ近さなら多い方）。`rest` は、目安の大きさを `n` 個並べた
/// 余り（0 以上 `unit` 未満）、`unit` は 1 つ増やすのに要る長さ。
fn nearer(n: f64, rest: f64, unit: f64) -> f64 {
    // n 個なら 1 つあたり rest/n 広く、n + 1 個なら (unit − rest)/(n + 1) 狭い
    if n < 1.0 || (unit - rest) * n <= rest * (n + 1.0) { n + 1.0 } else { n }
}

/// 途切れを見る帯（字のベースラインから、下が正。`lo ≤ hi`。同じなら 1 点の高さ）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Band {
    pub(crate) lo: f64,
    pub(crate) hi: f64,
}

/// 帯の中の墨の左右の端（字の原点から）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct InkSpan {
    pub(crate) left: f64,
    pub(crate) right: f64,
}

impl Plain for InkSpan {}

/// 墨の覚えの鍵：輪郭（合成の量も含めた番号）と線形の変形の番号（同じ変形なら同じ番号）と、広げる前の帯。字形の縦のずれ（結合の記号など）は、[`ink`] の変形に入れると鍵に入らない
/// ので、帯の方から引いておく。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct InkKey {
    outline: u32,
    linear: u32,
    /// 帯の上下の端のビット（並べる順は、大きさの順ではない）
    lo: u64,
    hi: u64,
}

impl Plain for InkKey {}

impl InkKey {
    #[allow(dead_code, reason = "D をつなぐ単位が使う")]
    pub(crate) fn new(outline: u32, linear: u32, band: Band) -> InkKey {
        // −0 と 0 を同じにする
        InkKey { outline, linear, lo: (band.lo + 0.0).to_bits(), hi: (band.hi + 0.0).to_bits() }
    }
}

/// 字の輪郭（`path` を `t` で写したもの。原点は字のベースラインの頭、下が正）が帯に当たる所の左右の端。当たらないか、幅がなければ None。
///
/// 端に数えるのは、輪郭が帯の上下の端を横切る点と、帯の中（端を含まない）にある、線の端の点と曲線の制御点（曲線の上にない点でも。Chrome と
/// 同じ）。帯の端に触れるだけでも当たる：直線は始めの点、曲線は両端の点で（帯の端に沿ってまっすぐ横に走る線は数えない）。当たった点が左右に離れて
/// いれば切る（足が 2 本触れる「#」は切り、1 点で触れる字や、帯の中に点が 1 つだけの字は切らない）。手間は [`ink_cost`] 以下。
///
/// `grow` は、合成の太字で太らせる幅の半分（画面の px。`text::synth::synth_amount` の比 × 大きさ ÷ 2。太字でなければ 0）。帯と左右をその分だけ広げる：
/// 角の尖りまでは見ないので、合成の太字の字の 10 に 1 つほどで、切れ目が Chrome と 1 px 違う（既知の差）。合成の斜体の傾きは `t` に入れる。
///
/// `t` は線形の部分だけにする：横の送りは [`Line::gap`] の `at` に、縦のずれは `band` から引いて渡す（答えを [`InkKey`] で覚えられるように）。
pub(crate) fn ink(
    path: PathRef<'_>,
    t: &Transform,
    band: Band,
    grow: f64,
    budget: &Budget<'_>,
) -> Result<Option<InkSpan>, Error> {
    let grow = math::max(bounded(grow), 0.0);
    let band = Band { lo: band.lo - grow, hi: band.hi + grow };
    let mut found = InkWalk { band, left: f64::INFINITY, right: f64::NEG_INFINITY };
    let put = |p: Point| {
        let q = t.apply(p);
        Point::new(bounded(q.x), bounded(q.y))
    };
    for seg in path.segments() {
        budget.spend(cost::INK_SEGMENT)?;
        match seg {
            PathSeg::Move(_) => {}
            PathSeg::Line(a, b) | PathSeg::Close(a, b) => found.line(put(a), put(b)),
            // 輪郭に弧はない（あれば弦とみる）
            PathSeg::ArcTo(a, arc) => found.line(put(a), put(arc.end)),
            PathSeg::Quad(a, b, c) => found.quad(put(a), put(b), put(c)),
            PathSeg::Cubic(a, b, c, d) => {
                budget.spend(cost::INK_CUBIC)?;
                found.cubic(put(a), put(b), put(c), put(d), budget)?;
            }
        }
    }
    Ok((found.right - found.left > INK_LEAST).then_some(InkSpan { left: found.left - grow, right: found.right + grow }))
}

/// 当たった点の左右の幅が、これより広ければ切る（画面の px）。同じ点を式で 2 度求めたときの差を、幅とみないため。
const INK_LEAST: f64 = 1.0 / 65_536.0;

/// 命令 `verbs` 個（そのうち 3 次曲線が `cubics` 個）の輪郭の [`ink`] の手間の上限。
#[allow(dead_code, reason = "D をつなぐ単位の見積もりが使う")]
pub(crate) const fn ink_cost(verbs: u64, cubics: u64) -> u64 {
    cost::decor_ink(verbs, cubics)
}

/// [`ink`] の途中の答え。
struct InkWalk {
    band: Band,
    left: f64,
    right: f64,
}

impl InkWalk {
    fn hit(&mut self, x: f64) {
        self.left = math::min(self.left, x);
        self.right = math::max(self.right, x);
    }

    /// 帯の中の点（端の点か制御点）。
    fn point(&mut self, p: Point) {
        if p.y > self.band.lo && p.y < self.band.hi {
            self.hit(p.x);
        }
    }

    /// 曲線の両端のうち、高さ `y` にちょうど乗る点。
    fn meet(&mut self, ends: [Point; 2], y: f64) {
        for p in ends {
            if p.y == y {
                self.hit(p.x);
            }
        }
    }

    /// 帯の上下の端の高さ（同じなら 1 つ）。
    fn band_ends(&self) -> [Option<f64>; 2] {
        [Some(self.band.lo), (self.band.hi != self.band.lo).then_some(self.band.hi)]
    }

    fn line(&mut self, a: Point, b: Point) {
        for p in [a, b] {
            self.point(p);
        }
        for y in self.band_ends().into_iter().flatten() {
            let k = (y - a.y) / (b.y - a.y);
            // 始めの点で触れれば数え、終わりの点で触れれば数えない（次の線の始めで数える）
            if a.y != b.y && (0.0..1.0).contains(&k) {
                self.hit(a.x + k * (b.x - a.x));
            }
        }
    }

    fn quad(&mut self, a: Point, b: Point, c: Point) {
        for p in [a, b, c] {
            self.point(p);
        }
        if a.y == b.y && b.y == c.y {
            return;
        }
        for y in self.band_ends().into_iter().flatten() {
            self.meet([a, c], y);
            for k in quad_roots(a.y - 2.0 * b.y + c.y, 2.0 * (b.y - a.y), a.y - y).into_iter().flatten() {
                self.hit(quad_at(a, b, c, k).x);
            }
        }
    }

    fn cubic(&mut self, a: Point, b: Point, c: Point, d: Point, budget: &Budget<'_>) -> Result<(), Error> {
        for p in [a, b, c, d] {
            self.point(p);
        }
        if a.y == b.y && b.y == c.y && c.y == d.y {
            return Ok(());
        }
        for y in self.band_ends().into_iter().flatten() {
            self.meet([a, d], y);
        }
        let at = |k: f64| cubic_at(a, b, c, d, k);
        // 縦に単調な区間に分ける
        let ends = match cubic_extrema(a.y, b.y, c.y, d.y) {
            [Some(p), Some(q)] if q < p => [Some(q), Some(p)],
            ends => ends,
        };
        let mut from = (0.0, a);
        for (k, p) in ends.into_iter().flatten().map(|k| (k, at(k))).chain([(1.0, d)]) {
            for y in self.band_ends().into_iter().flatten() {
                let ((lo, start), hi) = (from, k);
                if start.y == y {
                    self.hit(start.x);
                } else if (start.y < y && p.y > y) || (start.y > y && p.y < y) {
                    budget.spend(cost::INK_ROOT)?;
                    self.hit(at(cross(lo, hi, |k| (at(k).y < y) == (start.y < y))).x);
                }
            }
            from = (k, p);
        }
        Ok(())
    }
}

/// a t² ＋ b t ＋ c ＝ 0 の、0 以上 1 未満の根。
fn quad_roots(a: f64, b: f64, c: f64) -> [Option<f64>; 2] {
    let in_unit = |t: f64| (0.0..1.0).contains(&t).then_some(t);
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return [None, None];
    }
    // 桁の落ちない根の公式（`geom::cubic_extrema` と同じ形）
    let k = -(b + if b < 0.0 { -disc.sqrt() } else { disc.sqrt() }) / 2.0;
    if k == 0.0 {
        // b ＝ 0 で a c ＝ 0：曲線なら、始めの点で触れている。まっすぐ横の線は、横切らない
        return [(a != 0.0).then_some(0.0), None];
    }
    [if a == 0.0 { None } else { in_unit(k / a) }, in_unit(c / k)]
}

/// `lo` の側にいるか（`before`）が 1 度だけ替わる区間の、替わる所。
fn cross(lo: f64, hi: f64, before: impl Fn(f64) -> bool) -> f64 {
    let (mut lo, mut hi) = (lo, hi);
    for _ in 0..cost::INK_STEPS {
        let mid = (lo + hi) / 2.0;
        if before(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

/// 切れ目 1 つの左右の端（文字の座標。`from < to`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Gap {
    pub(crate) from: f64,
    pub(crate) to: f64,
}

/// 線を消す矩形：線自身の切れ目は、線の高さの全部。先に描いた外の線の切れ目は、外の線の行（[`Line::rows`]）だけ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct InkCut {
    from: f64,
    to: f64,
    top: f64,
    bottom: f64,
}

impl Plain for InkCut {}

impl InkCut {
    /// `rows` は、先に描いた**同じ種類の**外の線の切れ目なら、その線の行。線自身の切れ目なら None。種類の違う線の切れ目は渡さない。
    pub(crate) fn new(gap: Gap, rows: Option<(f64, f64)>) -> InkCut {
        let (top, bottom) = rows.map_or((-f64::MAX, f64::MAX), |(top, bottom)| (bounded(top), bounded(bottom)));
        InkCut { from: bounded(gap.from), to: bounded(gap.to), top, bottom }
    }

    /// 消す矩形（線自身の切れ目は、上下が f64 の端まで）。
    pub(crate) fn rect(&self) -> Rect {
        Rect { x0: self.from, y0: self.top, x1: self.to, y1: self.bottom }
    }
}

/// `area` から `cuts` を抜いた残りを、重ならない矩形に分けて `out` に書く（前の中身は捨てる。上から下、左から右の順）。実線はこの矩形をそのまま塗り、ほかの形は、
/// この矩形の中だけに描く。切れ目の順は問わない。手間と確保は、行の組の数（違う `rows` の数。線自身の切れ目は数えない）を
/// `row_sets` として [`keep_cost`] 以下。
pub(crate) fn keep_rects(
    area: Rect,
    cuts: &[InkCut],
    out: &mut MVec<'_, Rect>,
    budget: &Budget<'_>,
) -> Result<(), Error> {
    out.clear();
    if !area.has_area() {
        return Ok(());
    }
    let mut near: MVec<'_, InkCut> = MVec::with_capacity(budget, cuts.len())?;
    let mut edges: MVec<'_, f64> = MVec::with_capacity(budget, cuts.len().saturating_mul(2).saturating_add(2))?;
    edges.push(area.y0)?;
    edges.push(area.y1)?;
    for cut in cuts {
        budget.spend(cost::KEEP_CUT)?;
        if cut.from < cut.to && cut.from < area.x1 && cut.to > area.x0 && cut.top < area.y1 && cut.bottom > area.y0 {
            near.push(*cut)?;
            for y in [cut.top, cut.bottom] {
                if y > area.y0 && y < area.y1 {
                    edges.push(y)?;
                }
            }
        }
    }
    stable_sort(budget, edges.as_mut_slice(), |a, b| a.total_cmp(b).is_lt())?;
    stable_sort(budget, near.as_mut_slice(), |a, b| a.from.total_cmp(&b.from).is_lt())?;
    let mut top = area.y0;
    for &bottom in edges.as_slice() {
        budget.spend(cost::KEEP_CUT)?;
        if bottom <= top {
            continue;
        }
        // 切れ目の上下の端で分けたので、この行の組の中では、どの切れ目も全部を覆うか、まったく掛からない
        let mut x = area.x0;
        for cut in near.as_slice() {
            budget.spend(cost::KEEP_CUT)?;
            if cut.top <= top && cut.bottom >= bottom {
                if cut.from > x {
                    out.push(Rect { x0: x, y0: top, x1: cut.from, y1: bottom })?;
                }
                x = math::max(x, cut.to);
            }
        }
        if x < area.x1 {
            out.push(Rect { x0: x, y0: top, x1: area.x1, y1: bottom })?;
        }
        top = bottom;
    }
    Ok(())
}

/// 切れ目 `cuts` 個の [`keep_rects`] の手間と確保の上限。`row_sets` は、外の線の行（[`Line::rows`]）の**違う組の数**：外の線が 1 本でも、高さの違う
/// 続き（`y`・`dy`・`baseline-shift` の違う字）の切れ目をまとめて渡せば、続きの数だけある（少なく渡すと、上限にならない）。
#[allow(dead_code, reason = "D をつなぐ単位の見積もりが使う")]
pub(crate) const fn keep_cost(cuts: u64, row_sets: u64) -> (u64, u64) {
    cost::decor_keep(cuts, row_sets, size_of::<InkCut>() as u64, size_of::<Rect>() as u64)
}

#[cfg(test)]
mod tests;
