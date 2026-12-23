//! 字の型（architecture.md §6.1・ADR-219 (9)・ADR-228。M5 の単位 P）：字形 1 つを、描く座標の 1/4 画素の位相の位置で
//! 平坦化した輪の並び。同じ（輪郭・合成の量・線形の変形・位相）の字は 1 つの型を使い回し、整数の画素だけずらして置く。
//!
//! 順は、[`Grid::of`]（寄せるか、どの向きに寄せるか）→ [`GlyphShape::new`]（区間の数の上限。位相に依らない）→ [`GlyphShape::frame`] と
//! [`Grid::place_glyph`]（字ごとの位相と整数のずれ）→ [`GlyphShape::draw`]（位相ごとの輪）。どれも引数だけで決まり、キャンバス・描く
//! 範囲・覚えに依らない。
//!
//! - 輪郭は 1 em を 1 とする座標（y は上が正。`font::outline`）、線形の変形 `l` は em から描く座標（画素。y は下が正）へ。
//!   文字の大きさは `l` に入っている（平行移動は使わない）
//! - 合成の斜体は `l` に混ぜずに [`Synth`] で渡す：太字の線は、傾けたあとの輪郭に、傾けない丸いペンで足す（Chrome と同じ）
//! - 曲線は、弦からのずれが縦横それぞれ [`TOL`] 画素以下になるまで半分に割る。2 次は一様に、3 次は割った先ごとに止める（2 階の
//!   差は t の 1 次式なので、割った先の値も閉じた式で決まる）。分ける所は線形の変形だけで決め、位相で変わらない
//! - 合成の太字は、元の塗りと、輪郭の両側の太さの半分ずつの帯の和。輪郭 1 つを、外側へ広げた輪 [`OUTER`] 重と、内側へ広げた逆向きの
//!   輪 [`INNER`] 重で渡す（[`GlyphShape::draw_bold`]）。曲線は、先に広げた曲線にしてから割る（Chrome と同じ順。割ってから広げると、割った分の
//!   ずれが 2 度入る）。角は尖らせる（限り 4）。頂点の縦の位置は 1/4 画素に四捨五入する（Chrome は、太字を合成した字だけ、そう
//!   してから面積で塗る。合成しない字は丸めない）

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::Synth;
use crate::geom::flatten::{BOX, end_point};
use crate::geom::stroke::LoopSink;
use crate::geom::{
    CUBIC, MOVE, MOVE_IMPLICIT, PathRef, PathSeg, Point, QUAD, Rect, Transform, coords_of, cubic_at, quad_at,
    seg_tangents,
};
use crate::math;
use crate::mem::Plain;

/// 寄せる字の曲線の許し：弦からのずれの、縦と横のそれぞれ（画素。版に入る定数。ADR-219 (9)）。
pub(crate) const TOL: f64 = 0.2;
/// 許しちょうどの曲線を割るための引き（2 次の曲線の 2 階の差で。画素。版に入る定数）。2 次の曲線の弦からのずれは 2 階の差の 1/4 なので、
/// 境は 4 × [`TOL`] = 0.8 画素（Chrome で測った境も 0.7997 と 0.8005 の間）。1 em が 1000 の書体の 20・32・40 px などでは、ちょうど
/// 0.8 の曲線がよくあり、そのまま比べると f64 の丸めで割ったり割らなかったりする。Chrome でも丸めで決まり、割る側に倒すと合う数が多い。
const TIE: f64 = 1.0 / 16_384.0;
/// 寄せる字の、描く大きさ（1 em の画素）の上限（版に入る定数。ADR-228 (2)）。
const MAX_SIZE: f32 = 256.0;
/// 文字の並ぶ向きが軸に沿うとみなす傾き（倍率に対する比。版に入る定数。ADR-228 (1)）。
const ALONG: f32 = 1.0 / 2048.0;
/// 曲線を半分に割る深さの上限（版に入る定数）。256 px 以下の字で当たるのは、1 辺が 100 em を超える字形の曲線だけ（当たれば、弦からの
/// ずれが [`TOL`] を超えたままになる）。
const MAX_DEPTH: u32 = 10;
/// 型の箱の幅と高さの上限（画素。版に入る定数）。
const MAX_SPAN: f64 = 65_536.0;
/// 合成の太字の角の尖りの限り。
const MITER_LIMIT: f64 = 4.0;
/// 合成の太字で、曲線を広げる前に分ける数（版に入る定数。1・2・3・4・6 のうち、2 次も 3 次も Chrome に一番近い数）。[`parts`] は 2 で
/// あることを使う（変えるなら、分けた点の重ね方も書き直す）。
const PARTS: u32 = 2;
/// まっすぐとみなす、向きの違いの正弦（版に入る定数）。
const STRAIGHT: f64 = 1.0 / 1_048_576.0;
/// 曲線の途中の継ぎ目を丸める、向きの違いの余弦（これより大きく曲がれば丸める。版に入る定数）。約 26° で、切り落としたままの欠けは
/// 太さの半分の 2.5%。丸めた欠けは、行って戻る向きでも 7.6% まで。
const ROUND: f64 = 0.9;
/// 曲線の途中で行って戻るとみなす、向きの違いの正弦（版に入る定数）。これより小さければ、曲がる側を計算の丸めと区別しない。
const BACK: f64 = 1.0 / 1024.0;
/// 計算の丸めの残りとみなす、座標に対する比（版に入る定数）。
const NOISE: f64 = 1.0 / 1_099_511_627_776.0;
/// 型の箱の余白（画素）。太字の点が輪郭の箱（太さの尖りの限りまで広げたもの）から出るのは、位相 0.75・縦の丸め 0.125・広げた曲線を
/// 2 次で置いたずれ [`TOL`] の和の 1.075 まで。
const MARGIN: f64 = 1.25;
/// 合成の太字の、外側へ広げた輪と、内側へ広げた輪の重なりの数（版に入る定数。[`GlyphShape::draw_bold`]）。
const OUTER: u32 = 3;
const INNER: u32 = 2;

/// 字の位置を寄せる刻み。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grid {
    /// 横に並ぶ字：横は 1/4 画素、縦は 1 画素
    Across,
    /// 縦に並ぶ字（90° 回した字）：横は 1 画素、縦は 1/4 画素
    Down,
    /// 傾いた字：縦横とも 1/4 画素
    Both,
}

/// 位相（1/4 画素の数。0〜3）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct GlyphPhase {
    pub(crate) x: u8,
    pub(crate) y: u8,
}

impl Plain for GlyphPhase {}

/// 寄せた字の位置：型の位相と、型を置く整数の画素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlyphPlace {
    pub(crate) phase: GlyphPhase,
    pub(crate) dx: i32,
    pub(crate) dy: i32,
}

impl Grid {
    /// 線形の変形 `l`（文字の大きさを含む）の字を寄せる刻み。寄せない字（[`MAX_SIZE`] を超える・大きさがない・有限でない）は `None`。
    ///
    /// 文字の大きさは、呼び手が描く大きさで 0.01 px に切り捨てておく（ADR-228 (4)。Chrome はその大きさで境を決める）。境は f32 に
    /// 丸めて比べる（大きさと倍率の積の f64 の丸めの差で、256 px ちょうどの字が外れない）。
    pub(crate) fn of(l: &Transform) -> Option<Grid> {
        let size = math::max(math::hypot(l.a, l.b), math::hypot(l.c, l.d));
        let scale = math::hypot(math::hypot(l.a, l.b), math::hypot(l.c, l.d)) / core::f64::consts::SQRT_2;
        if !(size > 0.0 && scale > 0.0 && size as f32 <= MAX_SIZE) {
            return None;
        }
        let along = |off: f64| (off.abs() / scale) as f32 <= ALONG;
        Some(if along(l.b) {
            Grid::Across
        } else if along(l.a) {
            Grid::Down
        } else {
            Grid::Both
        })
    }

    /// 原点が描く座標の `p` に来る字の置き方。`frame` は型の箱（[`GlyphShape::frame`]）。箱が大きすぎるか、置いた箱が描く座標の
    /// 決まった箱（±2²² 画素）からはみ出す字は寄せない（`None`。型の辺を整数だけずらした値と、その位置で作った辺が違いうる）。
    pub(crate) fn place_glyph(self, p: Point, frame: &Rect) -> Option<GlyphPlace> {
        let (qx, dx) = snap(p.x, self != Grid::Down)?;
        let (qy, dy) = snap(p.y, self != Grid::Across)?;
        let fits =
            |lo: f64, hi: f64, by: i32| hi - lo <= MAX_SPAN && lo + f64::from(by) >= -BOX && hi + f64::from(by) <= BOX;
        // 空の箱（上下も左右も逆の無限大）は、どこでも収まる
        let ok = fits(frame.x0, frame.x1, dx) && fits(frame.y0, frame.y1, dy);
        ok.then_some(GlyphPlace { phase: GlyphPhase { x: qx, y: qy }, dx, dy })
    }
}

/// 座標 1 つを、1/4 画素（`fine`）か 1 画素の刻みへ四捨五入する（ちょうど半分は大きい側）。答えは 1/4 画素の位相と整数の
/// 画素。決まった箱の外と、有限でないものは `None`。
fn snap(v: f64, fine: bool) -> Option<(u8, i32)> {
    if !(-BOX..=BOX).contains(&v) {
        return None;
    }
    if !fine {
        return Some((0, (v + 0.5).floor() as i32));
    }
    let q = (v * 4.0 + 0.5).floor() as i32;
    Some((u8::try_from(q.checked_rem_euclid(4)?).ok()?, q.checked_div_euclid(4)?))
}

/// 曲線を半分に割る深さと、割る所。
struct Halves {
    /// 始めと終わりの 2 階の差（描く座標系の画素。2 次は同じ値。間は 1 次式）
    d: [Point; 2],
    /// 2 階の差の、縦横それぞれの許し
    limit: f64,
    /// 割る深さの最大（どこも割りきった数は `2^depth`）
    depth: u32,
}

/// 縦横の大きい方。
fn wide(p: Point) -> f64 {
    math::max(p.x.abs(), p.y.abs())
}

impl Halves {
    /// 区間 `seg`（em の座標）の割り方（線は `None`）。弦からのずれは、2 次なら 2 階の差の 1/4、3 次なら（両端の大きい方の）
    /// 3/4 以下。半分に割るごとに 1/4 になる。弧は字形にないので割らない。
    fn of(seg: &PathSeg, l: &Transform) -> Option<Halves> {
        let second =
            |a: Point, b: Point, c: Point| l.apply_vec(Point::new(a.x - 2.0 * b.x + c.x, a.y - 2.0 * b.y + c.y));
        let (d, limit) = match *seg {
            PathSeg::Quad(a, b, c) => {
                let d = second(a, b, c);
                ([d, d], 4.0 * TOL - TIE)
            }
            PathSeg::Cubic(a, b, c, e) => ([second(a, b, c), second(b, c, e)], (4.0 * TOL - TIE) / 3.0),
            _ => return None,
        };
        let [d0, d1] = d;
        let mut most = math::max(wide(d0), wide(d1));
        let mut depth = 0u32;
        while most > limit && depth < MAX_DEPTH {
            most *= 0.25;
            depth = depth.saturating_add(1);
        }
        Some(Halves { d, limit, depth })
    }

    /// どこも割りきった数（実際の数の上限）。
    fn most(&self) -> u32 {
        1u32.checked_shl(self.depth).unwrap_or(u32::MAX)
    }

    /// `at`（[`Halves::most`] を 1 とする刻みの番号）から始まる 1 本の弦の終わりの番号。
    fn after(&self, at: u32) -> u32 {
        let all = self.most();
        // ここから始まる、いちばん大きな割った先（`at` の割りきれる 2 の累乗）
        let mut size = if at == 0 { all } else { 1u32.checked_shl(at.trailing_zeros()).unwrap_or(1) };
        while size > 1 && !self.is_flat(at, size, all) {
            size >>= 1;
        }
        at.saturating_add(size)
    }

    /// 番号 `at` から `size` の部分を 1 本の弦にしてよいか。
    fn is_flat(&self, at: u32, size: u32, all: u32) -> bool {
        let [d0, d1] = self.d;
        let all = f64::from(all);
        let h = f64::from(size) / all;
        let second = |i: u32| {
            let t = f64::from(i) / all;
            wide(Point::new(d0.x + (d1.x - d0.x) * t, d0.y + (d1.y - d0.y) * t))
        };
        h * h * math::max(second(at), second(at.saturating_add(size))) <= self.limit
    }
}

/// 字形 1 つの型の元と、区間の数の上限。
pub(crate) struct GlyphShape<'a> {
    path: PathRef<'a>,
    /// 斜体の合成：縦 1 に対する横のずれ
    slant: f64,
    /// 太字の合成で広げる幅（傾けたあとの em の座標。太さの半分。0 なら広げない）
    half: f64,
    /// 字形の面積（符号つき）が正か。正なら、塗る側は進む向きの左
    left: bool,
    l: Transform,
    /// 輪の数の上限
    pub(crate) loops: u64,
    /// 輪の点の数の上限（輪は閉じるので、辺の数の上限も同じ）
    pub(crate) points: u64,
    /// [`GlyphShape::draw`] 1 回が払う手間の上限（受け取る口の中の手間と、[`GlyphShape::new`] の手間を除く）
    pub(crate) work: u64,
}

impl<'a> GlyphShape<'a> {
    /// 輪郭 `path`（em の座標）・合成の量・線形の変形から、型の元を作る。区間の数の上限は、位相に依らない。
    ///
    /// 輪郭はどれも移動で始まり、閉じている（`CLOSE` で終わる。`font::outline` の輪郭はいつもそう）。そうでない輪郭も落ちず、上限も
    /// 守るが、太字の点が型の箱を出うる。負の太字の量は 0 とみなす。
    pub(crate) fn new(
        budget: &'a Budget<'a>,
        path: PathRef<'a>,
        synth: Synth,
        l: &Transform,
    ) -> Result<GlyphShape<'a>, Error> {
        let ratio = |v: i32| f64::from(v) / 65536.0;
        let mut s = GlyphShape {
            path,
            slant: ratio(synth.slant),
            half: math::max(ratio(synth.bold) / 2.0, 0.0),
            left: true,
            l: *l,
            loops: 0,
            points: 0,
            work: 0,
        };
        if s.half > 0.0 {
            let mut area = 0.0;
            for seg in s.slanted(path.segments()) {
                budget.spend(cost::GLYPH_AREA)?;
                area += twice_area(&seg);
            }
            s.left = area > 0.0;
        }
        // 点を作らずに、描くときと同じ道をたどって数える。描くときに足されるのは、点ごとの手間だけ
        let mut n = Counted::default();
        let start = budget.work();
        s.trace(budget, &mut n)?;
        let points = n.points.saturating_add(n.loops).saturating_mul(cost::FLATTEN_POINT);
        (s.loops, s.points) = (n.loops, n.points);
        s.work = budget.work().saturating_sub(start).saturating_add(points);
        Ok(s)
    }

    /// 区間の並びを、合成の斜体の分だけ傾ける。
    fn slanted<I: Iterator<Item = PathSeg>>(&self, segs: I) -> impl Iterator<Item = PathSeg> + use<I> {
        let k = self.slant;
        let f = move |p: Point| Point::new(p.x + k * p.y, p.y);
        segs.map(move |seg| match seg {
            PathSeg::Move(a) => PathSeg::Move(f(a)),
            PathSeg::Line(a, b) => PathSeg::Line(f(a), f(b)),
            PathSeg::Quad(a, b, c) => PathSeg::Quad(f(a), f(b), f(c)),
            PathSeg::Cubic(a, b, c, d) => PathSeg::Cubic(f(a), f(b), f(c), f(d)),
            // 字形の輪郭に弧はない（あれば終わりの点への線）
            PathSeg::ArcTo(a, arc) => PathSeg::Line(f(a), f(arc.end)),
            PathSeg::Close(a, b) => PathSeg::Close(f(a), f(b)),
        })
    }

    /// 型の箱（描く座標。位相の分の余白を含む）。`bounds` は輪郭の外接矩形（em の座標。`font::outline::Drawn`）。
    pub(crate) fn frame(&self, bounds: &Rect) -> Rect {
        if bounds.is_empty() {
            return Rect::EMPTY;
        }
        // 角の尖りの限りまで
        let by = self.half * MITER_LIMIT;
        let k = self.slant;
        let mut out = Rect::EMPTY;
        for (x, y) in [(bounds.x0, bounds.y0), (bounds.x1, bounds.y0), (bounds.x0, bounds.y1), (bounds.x1, bounds.y1)] {
            for (ex, ey) in [(-by, -by), (by, -by), (-by, by), (by, by)] {
                out.add(self.l.apply_vec(Point::new(x + k * y + ex, y + ey)));
            }
        }
        Rect { x0: out.x0 - MARGIN, y0: out.y0 - MARGIN, x1: out.x1 + MARGIN, y1: out.y1 + MARGIN }
    }

    /// 位相 `phase` の型の輪を `sink` に渡す（描く座標。字の原点が位相の位置に来る。輪は閉じ、非ゼロで塗る）。
    pub(crate) fn draw(&self, budget: &Budget<'_>, phase: GlyphPhase, sink: &mut dyn LoopSink) -> Result<(), Error> {
        let at = Point::new(f64::from(phase.x) * 0.25, f64::from(phase.y) * 0.25);
        let mut out = Placed { l: self.l, at, quarter: self.half > 0.0, budget, sink };
        self.trace(budget, &mut out)
    }

    fn trace(&self, budget: &Budget<'_>, out: &mut dyn Loops) -> Result<(), Error> {
        if self.half > 0.0 { self.draw_bold(budget, out) } else { self.draw_plain(budget, out) }
    }

    fn draw_plain(&self, budget: &Budget<'_>, out: &mut dyn Loops) -> Result<(), Error> {
        for seg in self.slanted(self.path.segments()) {
            budget.spend(cost::OP_STEP)?;
            match seg {
                PathSeg::Move(p) => {
                    out.begin()?;
                    out.point(p)?;
                }
                PathSeg::Close(..) => {}
                _ => self.bend(budget, &seg, out)?,
            }
        }
        Ok(())
    }

    /// 線か曲線の、始めの点を除く点を渡す。
    fn bend(&self, budget: &Budget<'_>, seg: &PathSeg, out: &mut dyn Loops) -> Result<(), Error> {
        match Halves::of(seg, &self.l) {
            Some(h) => {
                budget.spend(cost::FLATTEN_CURVE)?;
                out.curve(seg, &h)
            }
            None => out.point(end_point(seg)),
        }
    }

    /// 輪郭ごとに、外側へ広げた輪を [`OUTER`] 重と、内側へ広げた逆向きの輪を [`INNER`] 重、渡す（外側は、字形全体の向きで決める）。
    ///
    /// 広げた輪 1 つの巻き数は、輪郭そのものに、区間ごとの片側の帯と、継ぎ目の三角・尖りを、いつも同じ符号で足したもの。だから和は
    /// 「元の巻き数 + 外側の帯 × 3 + 内側の帯 × 2」（字形全体が逆向きなら符号が逆）で、元の巻き数が 0 以上なら、元の塗りでも帯でも
    /// 正になる。
    ///
    /// 字形の中で一部だけが逆を向く所では、元の巻き数が負になる（システムの書体の字形の約 0.8%。アクセントや点が逆を向く・1 つの
    /// 輪郭が 8 の字に交わる・逆を向く画が重なる）。帯の足す数は 2・3・4 …なので、−1 の所は 0 に戻らない。−2 の所（逆向きの 2 つの
    /// 重なり）は、どちらの輪郭から見ても中なので、縁の帯は外側の 3 になり、やはり 0 に戻らない。0 に戻りうるのは、逆向きの 3 つ
    /// 以上が重なる所だけ（−2 に、3 つ目の外の縁の 2）。帯が裏返らないように、内側の角は頂点を通し、広げた曲線が元と逆に進む所は
    /// 弦ごとに広げる。
    fn draw_bold(&self, budget: &Budget<'_>, out: &mut dyn Loops) -> Result<(), Error> {
        let (mut verbs, mut coords) = (self.path.verbs, self.path.coords);
        while !verbs.is_empty() {
            // 次の輪郭：移動から、次の移動の前まで
            let (mut len, mut n) = (0usize, 0usize);
            for &v in verbs {
                if len > 0 && (v == MOVE || v == MOVE_IMPLICIT) {
                    break;
                }
                budget.spend(cost::OP_STEP)?;
                len = len.saturating_add(1);
                n = n.saturating_add(coords_of(v));
            }
            let (Some((v, rest)), Some((c, after))) = (verbs.split_at_checked(len), coords.split_at_checked(n)) else {
                return Ok(());
            };
            (verbs, coords) = (rest, after);
            let one = PathRef { verbs: v, coords: c };
            for _ in 0..OUTER {
                self.ring(budget, self.slanted(one.segments()), out)?;
            }
            for _ in 0..INNER {
                self.ring(budget, self.slanted(Backwards::of(one)), out)?;
            }
        }
        Ok(())
    }

    /// 輪郭 1 つ（閉じている）を、字形全体の向きで外になる側へ広げた輪を渡す。
    fn ring<I: Iterator<Item = PathSeg>>(
        &self,
        budget: &Budget<'_>,
        segs: I,
        out: &mut dyn Loops,
    ) -> Result<(), Error> {
        let mut pen = Side { h: if self.left { -self.half } else { self.half }, first: None, last: None };
        for seg in segs {
            budget.spend(cost::OP_STEP)?;
            let Some((u, v)) = seg_tangents(&seg) else { continue };
            budget.spend(cost::JOIN_TANGENT)?;
            let (a, u, v) = (start_point(&seg), unit(u), unit(v));
            match pen.last {
                Some(last) => pen.turn(a, last, u, true, out)?,
                None => {
                    out.begin()?;
                    out.point(pen.off(a, u))?;
                    pen.first = Some((a, u));
                }
            }
            pen.last = Some(v);
            match seg {
                PathSeg::Quad(..) | PathSeg::Cubic(..) => {
                    let mut last = u;
                    for part in parts(&seg) {
                        let Some((s, e)) = seg_tangents(&part) else { continue };
                        let (s, e) = (unit(s), unit(e));
                        // 部分の間で向きが飛ぶのは、曲線の真ん中に尖点があるときだけ
                        pen.turn(start_point(&part), last, s, false, out)?;
                        self.widen(budget, &pen, &part, (s, e), out)?;
                        last = e;
                    }
                    pen.last = Some(last);
                }
                _ => out.point(pen.off(end_point(&seg), v))?,
            }
        }
        if let (Some((a, u)), Some(last)) = (pen.first, pen.last) {
            pen.turn(a, last, u, true, out)?;
        }
        Ok(())
    }

    /// 曲線の 1 部分（始めと終わりの向き `u`・`v`）を広げた、始めの点を除く点を渡す。
    fn widen(
        &self,
        budget: &Budget<'_>,
        pen: &Side,
        part: &PathSeg,
        (u, v): (Point, Point),
        out: &mut dyn Loops,
    ) -> Result<(), Error> {
        budget.spend(cost::GLYPH_WIDEN)?;
        let (a, b) = (start_point(part), end_point(part));
        let (wa, wb) = (pen.off(a, u), pen.off(b, v));
        if dot(u, v) > 0.0 && onward(part, u, v) {
            if let Some(c) = meet(wa, u, wb, v)
                && self.close_enough(part, pen, wa, c, wb)
            {
                return self.bend(budget, &PathSeg::Quad(wa, c, wb), out);
            }
            // まっすぐな部分（戻らないことは上で見た）
            let along = Point::new(b.x - a.x, b.y - a.y);
            let flat = STRAIGHT * math::hypot(along.x, along.y);
            if cross(u, v).abs() <= STRAIGHT && cross(u, along).abs() <= flat {
                return out.point(wb);
            }
        }
        // 広げた曲線が裏返る（曲がりの半径が広げる幅より小さい）か、向きが 90° 以上変わるか、途中で戻るか、2 次で足りない：元の曲線の
        // 弦ごとに広げる
        let Some(h) = Halves::of(part, &self.l) else { return out.point(wb) };
        out.chords(part, &h, pen, u, v)
    }

    /// 広げた部分 `part` を 2 次 `a`・`c`・`b` で置いたずれが、部分の真ん中で、描く座標で縦横それぞれ [`TOL`] 以下か。真ん中の点を
    /// 広げた点と、2 次の上で向きが同じになる点とを比べる。
    fn close_enough(&self, part: &PathSeg, pen: &Side, a: Point, c: Point, b: Point) -> bool {
        let Some((_, along)) = parts(part).next().and_then(|half| seg_tangents(&half)) else { return false };
        let along = unit(along);
        let first = cross(Point::new(c.x - a.x, c.y - a.y), along);
        let last = cross(Point::new(b.x - c.x, b.y - c.y), along);
        // 向きが同じになる所がない（真ん中が端より外へ曲がっている）なら、足りない
        if first * last >= 0.0 {
            return false;
        }
        let q = quad_at(a, c, b, first / (first - last));
        let m = pen.off(point_at(part, 0.5), along);
        wide(self.l.apply_vec(Point::new(q.x - m.x, q.y - m.y))) <= TOL
    }
}

/// 輪郭 1 つ（移動で始まり、閉じる）を終わりから逆にたどる歩き。移動は渡さない。
struct Backwards<'a> {
    path: PathRef<'a>,
    /// 今の点（輪郭の始めの点から始まる）
    cur: Point,
}

impl<'a> Backwards<'a> {
    fn of(path: PathRef<'a>) -> Backwards<'a> {
        Backwards { path, cur: Backwards::pair_at(path.coords, 0) }
    }

    fn pair_at(c: &[f64], i: usize) -> Point {
        let at = |i: usize| c.get(i).copied().unwrap_or(0.0);
        Point::new(at(i), at(i.saturating_add(1)))
    }
}

impl Iterator for Backwards<'_> {
    type Item = PathSeg;

    fn next(&mut self) -> Option<PathSeg> {
        let (&v, verbs) = self.path.verbs.split_last()?;
        let own = coords_of(v);
        let at = self.path.coords.len().checked_sub(own)?;
        let c = self.path.coords.get(at..)?;
        // 区間の始めの点は、前の命令の終わりの点（移動の前には何もない）
        let to = Backwards::pair_at(self.path.coords, at.checked_sub(2)?);
        self.path = PathRef { verbs, coords: self.path.coords.get(..at)? };
        let p = |i: usize| Backwards::pair_at(c, i);
        let seg = match v {
            QUAD => PathSeg::Quad(self.cur, p(0), to),
            CUBIC => PathSeg::Cubic(self.cur, p(2), p(0), to),
            _ => PathSeg::Line(self.cur, to),
        };
        self.cur = to;
        Some(seg)
    }
}

/// 輪を受け取る口（em の座標）：数えるものと、描く座標に写して渡すもの。
trait Loops {
    fn begin(&mut self) -> Result<(), Error>;
    fn point(&mut self, p: Point) -> Result<(), Error>;
    /// 曲線の弦の終わりの点。
    fn curve(&mut self, seg: &PathSeg, h: &Halves) -> Result<(), Error>;
    /// 曲線を弦ごとに広げた点（始めと終わりの向き `u`・`v`）。
    fn chords(&mut self, seg: &PathSeg, h: &Halves, pen: &Side, u: Point, v: Point) -> Result<(), Error>;
}

/// 輪と点の数の上限を数える口（曲線 1 本を決まった手間で数える）。
#[derive(Default)]
struct Counted {
    loops: u64,
    points: u64,
}

impl Loops for Counted {
    fn begin(&mut self) -> Result<(), Error> {
        self.loops = self.loops.saturating_add(1);
        Ok(())
    }

    fn point(&mut self, _: Point) -> Result<(), Error> {
        self.points = self.points.saturating_add(1);
        Ok(())
    }

    fn curve(&mut self, _: &PathSeg, h: &Halves) -> Result<(), Error> {
        self.points = self.points.saturating_add(h.most().into());
        Ok(())
    }

    fn chords(&mut self, _: &PathSeg, h: &Halves, _: &Side, _: Point, _: Point) -> Result<(), Error> {
        // 弦ごとに終わりの点 1 つ、始め・弦の間・終わりの継ぎ目に、丸める 3 つと次の始めの 1 つまで
        self.points = self.points.saturating_add(u64::from(h.most()).saturating_mul(5).saturating_add(4));
        Ok(())
    }
}

/// 描く座標の位相の位置に写して渡す口。
struct Placed<'s, 'b> {
    l: Transform,
    at: Point,
    /// 縦の位置を 1/4 画素に四捨五入するか（位相も整数のずれも 1/4 画素の倍数なので、置く所に依らない）
    quarter: bool,
    budget: &'s Budget<'b>,
    sink: &'s mut dyn LoopSink,
}

impl Loops for Placed<'_, '_> {
    fn begin(&mut self) -> Result<(), Error> {
        self.budget.spend(cost::FLATTEN_POINT)?;
        self.sink.begin()
    }

    fn point(&mut self, p: Point) -> Result<(), Error> {
        self.budget.spend(cost::FLATTEN_POINT)?;
        let mut d = self.l.apply_vec(p);
        if self.quarter {
            d.y = (d.y * 4.0 + 0.5).floor() / 4.0;
        }
        self.sink.point(Point::new(d.x + self.at.x, d.y + self.at.y))
    }

    fn curve(&mut self, seg: &PathSeg, h: &Halves) -> Result<(), Error> {
        let all = h.most();
        let mut at = 0u32;
        while at < all {
            at = h.after(at);
            self.point(if at >= all { end_point(seg) } else { point_at(seg, f64::from(at) / f64::from(all)) })?;
        }
        Ok(())
    }

    fn chords(&mut self, seg: &PathSeg, h: &Halves, pen: &Side, u: Point, v: Point) -> Result<(), Error> {
        let all = h.most();
        let (mut at, mut from, mut last) = (0u32, start_point(seg), u);
        // 点の計算の丸めの残りは、弦の両端でなく、制御点の座標の大きさで決まる（両端は原点に来うる）
        let noise = NOISE * spread(seg);
        while at < all {
            at = h.after(at);
            let to = if at >= all { end_point(seg) } else { point_at(seg, f64::from(at) / f64::from(all)) };
            let along = Point::new(to.x - from.x, to.y - from.y);
            // 行って戻る先をまたぐ弦は、長さがほとんど 0 になりうる：丸めの残りを向きとして読まない
            if wide(along) > noise {
                let along = unit(along);
                pen.turn(from, last, along, false, self)?;
                self.point(pen.off(to, along))?;
                (from, last) = (to, along);
            } else {
                // 点を置かない弦の分（数える側は、弦ごとに 5 つの点を見込んでいる）
                self.budget.spend(cost::FLATTEN_POINT)?;
            }
        }
        pen.turn(from, last, v, false, self)
    }
}

/// 輪郭 1 つを片側へ広げるペン。
struct Side {
    /// 進む向きの左へ広げる幅（右なら負）
    h: f64,
    /// 最初の区間の始めの点と向き
    first: Option<(Point, Point)>,
    /// 前の区間の終わりの向き
    last: Option<Point>,
}

impl Side {
    /// 点 `p` を、向き `d`（長さ 1）の横へ広げた点。
    fn off(&self, p: Point, d: Point) -> Point {
        Point::new(p.x - d.y * self.h, p.y + d.x * self.h)
    }

    /// 向き `u` から、広げる側と逆へ曲がって `v` になる途中の、真ん中の向き（行って戻る向きどうしでも決まる）。
    fn halfway(&self, u: Point, v: Point) -> Point {
        if dot(u, v) > 0.0 {
            return unit(Point::new(u.x + v.x, u.y + v.y));
        }
        let d = unit(Point::new(u.x - v.x, u.y - v.y));
        if self.h > 0.0 { Point::new(d.y, -d.x) } else { Point::new(-d.y, d.x) }
    }

    /// 頂点 `p` で、向き `u` から `v` に変わる継ぎ目。前の区間の広げた終わりの点のあとに、間の点と、次の区間の広げた始めの点を
    /// 渡す（向きが変わらなければ渡さない）。`sharp` なら角を尖らせ、そうでなければ（曲線の途中の継ぎ目）丸める。
    fn turn(&self, p: Point, u: Point, v: Point, sharp: bool, out: &mut dyn Loops) -> Result<(), Error> {
        let (bend, along) = (cross(u, v), dot(u, v));
        if bend.abs() <= STRAIGHT && along > 0.0 {
            return Ok(());
        }
        // ほぼ行って戻る曲線の先は、曲がる側が計算の丸めで決まる（外と内の輪で食い違いうる）ので、どちらの輪でも丸める
        let back = !sharp && along < 0.0 && bend.abs() <= BACK;
        if bend * self.h > 0.0 && !back {
            // 広げる側へ曲がる（内側の角）：帯が裏返らないように、頂点を通す
            out.point(p)?;
        } else if sharp && (1.0 + along) * (MITER_LIMIT * MITER_LIMIT) >= 2.0 {
            // 尖りの長さと太さの比の 2 乗は 2 / (1 + cos)
            let k = self.h / (1.0 + along);
            out.point(Point::new(p.x - (u.y + v.y) * k, p.y + (u.x + v.x) * k))?;
        } else if !sharp && along < ROUND {
            // きつく折り返す所：向きを 4 つに割った間の点を通す
            let mid = self.halfway(u, v);
            for d in [self.halfway(u, mid), mid, self.halfway(mid, v)] {
                out.point(self.off(p, d))?;
            }
        }
        out.point(self.off(p, v))
    }
}

/// 太字の曲線を [`PARTS`] に分けた部分。
fn parts(seg: &PathSeg) -> impl Iterator<Item = PathSeg> + use<> {
    let seg = *seg;
    // 点の計算の丸めの残りは、部分の点でなく、分ける前の制御点の座標の大きさで決まる（部分の点は原点に集まりうる）
    let noise = NOISE * spread(&seg);
    (0..PARTS).map(move |i| {
        let step = 1.0 / f64::from(PARTS);
        let (s, e) = (f64::from(i) * step, f64::from(i.saturating_add(1)) * step);
        let first = i == 0;
        let (p, q) = (point_at(&seg, s), if first { point_at(&seg, e) } else { end_point(&seg) });
        // ほとんど同じ点（真ん中の尖点・後ろの 3 点が重なる曲線）は、ちょうど重ねる：丸めの残りを向きとして読まない
        let snap = |k: Point, to: Point| {
            let off = wide(Point::new(k.x - to.x, k.y - to.y));
            if off <= noise { to } else { k }
        };
        // 分けた点（[`PARTS`] が 2 なので、真ん中の 1 つだけ）は曲線の端に、制御点は部分の端に重ねる
        let (p, q) = if first { (p, snap(q, p)) } else { (snap(p, q), q) };
        match seg {
            // 部分の制御点は、始めの点から、始めの傾き × 幅 / 次数だけ進んだ点（終わりからも同じ）
            PathSeg::Quad(a, b, c) => {
                let k = Point::new(
                    (1.0 - s) * ((1.0 - e) * a.x + e * b.x) + s * ((1.0 - e) * b.x + e * c.x),
                    (1.0 - s) * ((1.0 - e) * a.y + e * b.y) + s * ((1.0 - e) * b.y + e * c.y),
                );
                PathSeg::Quad(p, snap(snap(k, p), q), q)
            }
            PathSeg::Cubic(a, b, c, d) => {
                let slope = |t: f64| {
                    let (u, w) = (1.0 - t, 2.0 * t * (1.0 - t));
                    let f = |a: f64, b: f64, c: f64, d: f64| u * u * (b - a) + w * (c - b) + t * t * (d - c);
                    Point::new(f(a.x, b.x, c.x, d.x) * step, f(a.y, b.y, c.y, d.y) * step)
                };
                let (u, v) = (slope(s), slope(e));
                let (b, c) = (Point::new(p.x + u.x, p.y + u.y), Point::new(q.x - v.x, q.y - v.y));
                PathSeg::Cubic(p, snap(snap(b, p), q), snap(snap(c, q), p), q)
            }
            _ => seg,
        }
    })
}

/// 点 `a` から向き `u` に進む半直線と、点 `b` に向き `v` で着く半直線の交わり。平行か、逆に進まないと交わらなければ `None`。
fn meet(a: Point, u: Point, b: Point, v: Point) -> Option<Point> {
    let c = cross(u, v);
    if c.abs() <= STRAIGHT {
        return None;
    }
    let ab = Point::new(b.x - a.x, b.y - a.y);
    let (s, t) = (cross(ab, v) / c, cross(u, ab) / c);
    (s > 0.0 && t > 0.0).then(|| Point::new(a.x + u.x * s, a.y + u.y * s))
}

/// 部分の制御点の間が、始めと終わりのどちらの向きにも戻らないか（戻る 3 次は、端の向きだけでは途中の形が分からない）。
fn onward(part: &PathSeg, u: Point, v: Point) -> bool {
    let PathSeg::Cubic(_, b, c, _) = *part else { return true };
    let leg = Point::new(c.x - b.x, c.y - b.y);
    dot(leg, u) >= 0.0 && dot(leg, v) >= 0.0
}

fn cross(u: Point, v: Point) -> f64 {
    u.x * v.y - u.y * v.x
}

fn dot(u: Point, v: Point) -> f64 {
    u.x * v.x + u.y * v.y
}

/// 長さ 1 の向き（長さ 0 でないもの）。
fn unit(d: Point) -> Point {
    let n = math::hypot(d.x, d.y);
    Point::new(d.x / n, d.y / n)
}

fn start_point(seg: &PathSeg) -> Point {
    match *seg {
        PathSeg::Move(a)
        | PathSeg::Line(a, _)
        | PathSeg::Quad(a, ..)
        | PathSeg::Cubic(a, ..)
        | PathSeg::ArcTo(a, _)
        | PathSeg::Close(a, _) => a,
    }
}

/// 曲線の点の座標の大きさの和（縦横の大きい方）。
fn spread(seg: &PathSeg) -> f64 {
    match *seg {
        PathSeg::Quad(a, b, c) => wide(a) + wide(b) + wide(c),
        PathSeg::Cubic(a, b, c, d) => wide(a) + wide(b) + wide(c) + wide(d),
        _ => wide(start_point(seg)) + wide(end_point(seg)),
    }
}

/// 線か曲線の、媒介変数 `t` の点。
fn point_at(seg: &PathSeg, t: f64) -> Point {
    match *seg {
        PathSeg::Quad(a, b, c) => quad_at(a, b, c, t),
        PathSeg::Cubic(a, b, c, d) => cubic_at(a, b, c, d, t),
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t),
        PathSeg::Move(a) | PathSeg::ArcTo(a, _) => a,
    }
}

/// 区間と原点が囲む符号つきの面積の 2 倍（`∮ x dy − y dx`。曲線も厳密な式）。
fn twice_area(seg: &PathSeg) -> f64 {
    let x = |a: Point, b: Point| a.x * b.y - a.y * b.x;
    match *seg {
        PathSeg::Move(_) | PathSeg::ArcTo(..) => 0.0,
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => x(a, b),
        PathSeg::Quad(a, b, c) => (2.0 * x(a, b) + x(a, c) + 2.0 * x(b, c)) / 3.0,
        PathSeg::Cubic(a, b, c, d) => {
            (6.0 * x(a, b) + 3.0 * x(a, c) + x(a, d) + 3.0 * x(b, c) + 3.0 * x(b, d) + 6.0 * x(c, d)) / 10.0
        }
    }
}

#[cfg(test)]
mod tests;
