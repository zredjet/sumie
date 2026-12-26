//! 字の型（architecture.md §6.1・ADR-219 (9)・ADR-228。M5 の単位 P）：字形 1 つを、描く座標の原点に置いて平坦化した輪の並び。同じ
//! （輪郭・合成の量・線形の変形）の字は 1 つの型を使い回し、1/4 画素の倍数だけずらして置く（型の辺は 1/256 画素の固定小数なので、
//! ずらした辺は、その位置で作った辺とちょうど同じ形になる）。
//!
//! 順は、[`Grid::of`]（寄せるか、どの向きに寄せるか）→ [`GlyphShape::new`] → [`fill_frame`] と [`Grid::place_glyph`]（字ごとの
//! ずれ）→ [`GlyphShape::draw`]（輪）。どれも引数だけで決まり、キャンバス・描く範囲・覚えに依らない。
//!
//! - 輪郭は 1 em を 1 とする座標（y は上が正。`font::outline`）、線形の変形 `l` は em から描く座標（画素。y は下が正）へ。
//!   文字の大きさは `l` に入っている（平行移動は使わない）
//! - 合成の斜体は `l` に混ぜずに [`Synth`] で渡す：太字の線は、傾けたあとの輪郭に、傾けない丸いペンで足す（Chrome と同じ）
//! - 曲線は、弦からのずれが縦横それぞれ [`TOL`] 画素以下になるまで半分に割る。2 次は一様に、3 次は割った先ごとに止める（2 階の
//!   差は t の 1 次式なので、割った先の値も閉じた式で決まる）。分ける所は線形の変形だけで決め、置く所で変わらない
//! - 合成の太字は、元の塗りと、輪郭の両側の太さの半分ずつの帯の和。輪郭 1 つを、外側へ広げた輪 [`OUTER`] 重と、内側へ広げた逆向きの
//!   輪 [`INNER`] 重で渡す（[`GlyphShape::draw_wide`]）。角は尖らせる（限り 4）
//! - 輪郭の線は、外側へ広げた輪と、内側へ広げた逆向きの輪を 1 重ずつ（両側の帯だけが残る。破線のない線だけ）。滑らかな所では、内側の縁を
//!   頂点に通さない：曲がりの半径より太い線は、中に穴が残る（図形の線・Chrome と同じ。ADR-99 (2)）
//! - 寄せない字の、合成の太字の線は、太らせた輪郭（元と、両側へ広げた 2 本）のそれぞれに引く（[`GlyphShape::outline`]。Chrome と同じ）
//! - 広げる字（太字と線）は、先に広げた曲線にしてから割る（Chrome と同じ順。割ってから広げると、割った分のずれが 2 度入る）。割り方は
//!   寄せる字の塗りとは別で、点の縦の位置を 1/4 画素か 1 画素に寄せる（[`Placed::falling`]。Chrome は、広げた字だけ、図形と同じ道で
//!   塗る）

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::Synth;
use crate::geom::flatten::{BOX, end_point};
use crate::geom::stroke::{Join, LoopSink};
use crate::geom::{
    CLOSE, CUBIC, LINE, MOVE, MOVE_IMPLICIT, PathRef, PathSeg, Point, QUAD, Rect, Transform, coords_of, cubic_at,
    quad_at, same_direction, seg_tangents,
};
use crate::math;
use crate::mem::MVec;
use crate::raster::ONE;

/// 寄せる字の曲線の許し：弦からのずれの、縦と横のそれぞれ（画素。版に入る定数。ADR-219 (9)）。
pub(crate) const TOL: f64 = 0.2;
/// 広げた曲線を 2 次 1 本で置くずれの許し（画素。版に入る定数。Chrome で測ると、3 次の曲線の線が 1 本から 2 本に変わる境は 0.24 と
/// 0.27 の間）。
const WIDE_TOL: f64 = 0.25;
/// 寄せない字の、太字に広げた曲線のずれの許し（em。Chrome で測ると、2 次 1 本で置く境も、線で置く境も、0.003887 と 0.003907 の間。64 px の字の
/// 1/4 画素とみられる）。
const FREE_TOL: f64 = 1.0 / 256.0;
/// 丸い角の弧を 2 次 1 本で置くずれの見込みの許し（画素。版に入る定数。Chrome で測ると、90° の角が 1 本から 2 本に変わる境は太さ 8.2 と 8.3、
/// 2 本から 4 本は 32.8 と 33、60° の角は 47 と 49 の間。模型の値は 8.24・32.97・48.3）と、割る回数の限り（32 本。もう弧と見分けられない）。
const ARC_TOL: f64 = 0.25;
const ARC_DEPTH: u32 = 5;
/// 許しちょうどの曲線を割るための引き（2 次の曲線の 2 階の差で。画素。版に入る定数）。2 次の曲線の弦からのずれは 2 階の差の 1/4 なので、
/// 境は 4 × [`TOL`] = 0.8 画素（Chrome で測った境も 0.7997 と 0.8005 の間）。1 em が 1000 の書体の 20・32・40 px などでは、ちょうど
/// 0.8 の曲線がよくあり、そのまま比べると f64 の丸めで割ったり割らなかったりする。Chrome でも丸めで決まり、割る側に倒すと合う数が多い。
const TIE: f64 = 1.0 / 16_384.0;
/// 寄せる字の、描く大きさ（1 em の画素）の上限（版に入る定数。ADR-228 (2)）。
const MAX_SIZE: f32 = 256.0;
/// 文字の並ぶ向きが軸に沿うとみなす傾き（倍率に対する比。版に入る定数。ADR-228 (1)）。
const ALONG: f32 = 1.0 / 2048.0;
/// 字の型を作る変形の刻み（組んだ大きさに対する比。版に入る定数。[`typed`]）と、刻みに乗っているとみなす差（刻みに対する比）。
const STEPS: f64 = 1024.0;
const ON_STEP: f64 = 1.0 / 1_048_576.0;
/// 曲線を半分に割る深さの上限（版に入る定数）。256 px 以下の字で当たるのは、1 辺が 100 em を超える字形の曲線だけ（当たれば、弦からの
/// ずれが [`TOL`] を超えたままになる）。
const MAX_DEPTH: u32 = 10;
/// 広げた曲線の途中の点を 1 画素の刻みに寄せる、弦の高さの下限（画素。版に入る定数。[`Placed::falling`]）。
const TALL: f64 = 2.0;
/// 広げた曲線の制御点を切り捨てる刻み（1 画素を割る数。版に入る定数）。
const CUT: f64 = 64.0;
/// 型の箱の幅と高さの上限（画素。版に入る定数）。
const MAX_SPAN: f64 = 65_536.0;
/// 合成の太字の角の尖りの限り。
const MITER_LIMIT: f64 = 4.0;
/// 1 本では広げられない曲線を、広げる前に分ける数（版に入る定数。Chrome も同じ数に分ける）。[`parts`] は 2 であることを使う（変えるなら、
/// 分けた点の重ね方も書き直す）。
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
/// 型の箱の余白（画素）。広げた曲線の点が、輪郭の箱（太さの尖りの限りまで広げたもの）から出るのは、2 次で置いたずれ [`WIDE_TOL`] と、
/// 点を寄せる分の和まで。寄せる分は、縦が 0.125、横が 0.18（弦を 1/4 だけ延ばした先は、次の弦の曲線から 2 階の差の 0.16 倍 ≤ 0.16
/// 画素より離れない。あとの 0.02 は [`CUT`] の切り捨て）。
const MARGIN: f64 = 1.0;
/// 合成の太字の、外側へ広げた輪と、内側へ広げた輪の重なりの数（版に入る定数。[`GlyphShape::draw_wide`]）。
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

/// 寄せる字の型を作る線形の変形：`l`（文字の大きさを含む）の 4 つの成分を、組んだ大きさ `em`（[`Grid::of`]）で割って 1/1024 に四捨五入し、
/// 掛け戻したもの（Chrome と同じ。寄せない字には掛けない）。回した字・縦横で違う倍率の字と、`geometricPrecision` の拡大・縮小で、字の形が
/// わずかに変わる。はじめから刻みに乗っている成分は、元の値のまま（割って掛け戻す誤差を入れない）。ほとんど 0 の成分は、ちょうど 0 にする
/// （90° 回した字に残る、余弦の計算の誤差を消す）。
///
/// 丸めるとつぶれる変形（`geometricPrecision` で 1/2048 倍より小さく描く字など）は丸めない（Chrome と照らしていない）。
pub(crate) fn typed(l: &Transform, em: f64) -> Transform {
    let near = |v: f64| {
        let n = v / em * STEPS;
        let whole = (n.abs() + 0.5).floor();
        let whole = if n < 0.0 { -whole } else { whole };
        if whole.abs() > 0.0 && (n - whole).abs() <= ON_STEP { v } else { whole / STEPS * em }
    };
    let m = Transform { a: near(l.a), b: near(l.b), c: near(l.c), d: near(l.d), ..*l };
    if m.finite() && (m.a * m.d - m.b * m.c).abs() > 0.0 { m } else { *l }
}

impl Grid {
    /// 線形の変形 `l`（文字の大きさを含む）と合成の斜体の字を寄せる刻み。寄せない字（[`MAX_SIZE`] を超える・大きさがない・有限でない）は
    /// `None`。大きさは、傾けたあとの変形で測る（Chrome の斜体は、塗りも線も 248.35 px で変わる）。`em` は字を組んだ大きさ（描く座標の
    /// px。`geometricPrecision` なら節の座標の大きさ。ADR-228 (1)(4)）で、並ぶ向きが軸に沿うかは、これに対する比で決める。
    ///
    /// 文字の大きさは、呼び手が描く大きさで 0.01 px に切り捨てておく（ADR-228 (4)。Chrome はその大きさで境を決める）。境は f32 に
    /// 丸めて比べる（大きさと倍率の積の f64 の丸めの差で、256 px ちょうどの字が外れない）。
    pub(crate) fn of(l: &Transform, em: f64, synth: Synth) -> Option<Grid> {
        let l = l.then(&Transform { c: slant_of(synth), ..Transform::IDENTITY });
        let size = math::max(math::hypot(l.a, l.b), math::hypot(l.c, l.d));
        if !(size > 0.0 && em > 0.0 && size as f32 <= MAX_SIZE) {
            return None;
        }
        let along = |off: f64| (off.abs() / em) as f32 <= ALONG;
        Some(if along(l.b) {
            Grid::Across
        } else if along(l.a) {
            Grid::Down
        } else {
            Grid::Both
        })
    }

    /// 原点が描く座標の `p` に来る字の、型のずれ（辺の固定小数。1/4 画素の倍数）。`frame` は型の箱（[`fill_frame`]）。箱が
    /// 大きすぎるか、置いた箱が描く座標の決まった箱（±2²² 画素）からはみ出す字は寄せない（`None`。型の辺をずらした値と、その位置で
    /// 作った辺が違いうる）。原点に置いた箱が決まった箱の縁に触れる字も寄せない：縁で切った辺をずらすと、切り口が画面に入りうる。
    pub(crate) fn place_glyph(self, p: Point, frame: &Rect) -> Option<[i32; 2]> {
        let x = snap(p.x, self != Grid::Down)?;
        let y = snap(p.y, self != Grid::Across)?;
        let fits = |lo: f64, hi: f64, by: i32| {
            let by = f64::from(by) / ONE as f64;
            hi - lo <= MAX_SPAN && lo > -BOX && hi < BOX && lo + by >= -BOX && hi + by <= BOX
        };
        // 空の箱（上下も左右も逆の無限大）は、どこでも収まる
        (fits(frame.x0, frame.x1, x) && fits(frame.y0, frame.y1, y)).then_some([x, y])
    }
}

/// 座標 1 つを、1/4 画素（`fine`）か 1 画素の刻みへ四捨五入した固定小数（ちょうど半分は大きい側）。先に f32 に丸める
/// （Chrome は画素の座標を f32 で持つ。倍率を掛けて割った誤差で、ちょうど境に来る字が外れない）。決まった箱の外と、有限でないものは
/// `None`。
fn snap(v: f64, fine: bool) -> Option<i32> {
    if !(-BOX..=BOX).contains(&v) {
        return None;
    }
    let steps = if fine { 4.0 } else { 1.0 };
    Some(((f64::from(v as f32) * steps + 0.5).floor() * (ONE as f64 / steps)) as i32)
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

/// 1/4 画素に四捨五入する（ちょうど半分は大きい側）。f32 に丸めてから見る（Chrome の座標の精度。f64 の計算の残りで、ちょうど半分の点が
/// 逆の側へ寄らないように）。f32 の範囲を超える値は、そのまま（無限大にすると、その点の辺が黙って消える）。
pub(crate) fn quarter(v: f64) -> f64 {
    let near = f64::from(v as f32);
    if near.is_finite() { (near * 4.0 + 0.5).floor() / 4.0 } else { v }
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

/// 字形 1 つの型の元。
pub(crate) struct GlyphShape<'a> {
    path: PathRef<'a>,
    /// 斜体の合成：縦 1 に対する横のずれ
    slant: f64,
    /// 太字の合成で広げる幅（傾けたあとの em の座標。太さの半分。0 なら広げない）
    half: f64,
    /// 広げた角の作り方と、尖りの限り
    join: Join,
    limit: f64,
    /// 外側へ広げた輪と、内側へ広げた逆向きの輪の重なりの数（太字は [`OUTER`]・[`INNER`]、線は 1 と 1）
    rings: [u32; 2],
    /// 字形の面積（符号つき）が正か。正なら、塗る側は進む向きの左
    left: bool,
    /// 寄せない字の線を引く道か（広げた曲線の割り方が違う。[`GlyphShape::halved`]）
    free: bool,
    l: Transform,
}

impl<'a> GlyphShape<'a> {
    /// 輪郭 `path`（em の座標）・合成の量・線形の変形から、型の元を作る。
    ///
    /// 輪郭はどれも移動で始まり、閉じている（`CLOSE` で終わる。`font::outline` の輪郭はいつもそう）。そうでない輪郭でも落ちないが、
    /// 太字の点が型の箱を出うる。負の太字の量は 0 とみなす。
    pub(crate) fn new(
        budget: &Budget<'_>,
        path: PathRef<'a>,
        synth: Synth,
        l: &Transform,
    ) -> Result<GlyphShape<'a>, Error> {
        GlyphShape {
            path,
            slant: slant_of(synth),
            half: half_of(synth),
            join: Join::Miter,
            limit: MITER_LIMIT,
            rings: [OUTER, INNER],
            left: true,
            free: false,
            l: *l,
        }
        .turned(budget)
    }

    /// 輪郭の線（太さの半分 `half` は、傾けたあとの em の座標で、0 より大きい）の型の元。輪は、外側へ広げたものと、内側へ広げた
    /// 逆向きのものを 1 重ずつ：元の巻き数が打ち消し合い、両側の帯だけが残る。
    pub(crate) fn stroke(
        budget: &Budget<'_>,
        path: PathRef<'a>,
        synth: Synth,
        l: &Transform,
        (half, join, limit): (f64, Join, f64),
    ) -> Result<GlyphShape<'a>, Error> {
        let slant = slant_of(synth);
        GlyphShape { path, slant, half, join, limit, rings: [1, 1], left: true, free: false, l: *l }.turned(budget)
    }

    /// 合成の太字の字の、線を引く道：輪郭ごとに、元の輪郭と、外と内へ太さの半分ずつ広げた輪の 3 本を、曲線のまま `out` に足す
    /// （傾けたあとの em の座標に `scale` を掛けたもの。どれも閉じる）。`l` は描く座標への線形の変形（広げた曲線のずれの許しだけに使う）。
    ///
    /// 本数と、破線の位相を決める始まりの点と向きは、Chrome で測ったもの：
    /// - 輪郭が 1 つで、線だけで、凸なら（「I」「一」）、外へ広げた 1 本だけ。軸に平行な長方形は、いつも左上の角から
    /// - 元の輪郭は、字形の向き（[`GlyphShape::reversed`]）が時計回りならそのまま、逆なら最後の点から逆向きに
    /// - 進む向きの左へ広げた輪はそのまま、右へ広げた輪は逆向きで、始点の角を初めに通る（[`Entry`]）
    pub(crate) fn outline(
        budget: &Budget<'_>,
        path: PathRef<'a>,
        synth: Synth,
        l: &Transform,
        scale: f64,
        out: &mut RingPath<'_, '_>,
    ) -> Result<(), Error> {
        let s = GlyphShape { rings: [1, 1], free: true, ..GlyphShape::new(budget, path, synth, l)? };
        let l = Transform { a: scale, d: scale, ..Transform::IDENTITY };
        let mut to = Placed { l, at: Point::new(0.0, 0.0), quarter: false, budget, to: To::Path(out), held: None };
        match s.convex_box(budget)? {
            Some(Some(b)) => s.draw_box(&b, &mut to)?,
            Some(None) => s.ring(budget, (s.slanted(path.segments()), false), None, &mut to)?,
            None => {
                let back = s.reversed(budget)?;
                let s = GlyphShape { left: false, ..s };
                let mut rest = path;
                while let Some(one) = first_contour(budget, &mut rest)? {
                    s.copy_contour(budget, one, back, &mut to)?;
                    s.ring(budget, (s.slanted(one.segments()), false), None, &mut to)?;
                    s.ring(budget, (s.slanted(Backwards::of(one)), true), s.entry(budget, one)?, &mut to)?;
                }
            }
        }
        out.end_ring()
    }

    /// 輪郭が 1 つで、線だけで、凸なら `Some`。中身は、辺がどれも（傾けたあとで）軸に平行なときの箱。
    fn convex_box(&self, budget: &Budget<'_>) -> Result<Option<Option<Rect>>, Error> {
        let (mut head, mut last, mut bend): (Option<Point>, Option<Point>, f64) = (None, None, 0.0);
        // 横の向きの、初めと今と、変わった数（1 周だけ回る凸の形なら 2 まで）
        let (mut x_head, mut x_last, mut flips, mut moves) = (0.0, 0.0, 0u32, 0u32);
        let (mut flat, mut span) = (self.slant == 0.0, Rect::EMPTY);
        let mut follows = |d: Point| {
            if let Some(p) = last {
                let c = cross(p, d);
                if c == 0.0 && dot(p, d) < 0.0 || c * bend < 0.0 {
                    return false;
                }
                bend = if c == 0.0 { bend } else { c };
            }
            if d.x != 0.0 {
                flips = flips.saturating_add(u32::from(d.x * x_last < 0.0));
                x_last = d.x;
                x_head = if x_head == 0.0 { d.x } else { x_head };
            }
            last = Some(d);
            true
        };
        for seg in self.path.segments() {
            budget.spend(cost::OP_STEP)?;
            let (a, b) = match seg {
                PathSeg::Move(_) => {
                    moves = moves.saturating_add(1);
                    continue;
                }
                PathSeg::Line(a, b) | PathSeg::Close(a, b) => (a, b),
                _ => return Ok(None),
            };
            let d = Point::new(b.x - a.x, b.y - a.y);
            if d.x == 0.0 && d.y == 0.0 {
                continue;
            }
            head = head.or(Some(d));
            flat &= d.x == 0.0 || d.y == 0.0;
            span.add(b);
            if !follows(d) {
                return Ok(None);
            }
        }
        let closed = head.is_some_and(&mut follows);
        let round = closed && moves == 1 && bend != 0.0 && flips <= 2;
        Ok(round.then_some(flat.then_some(span)))
    }

    /// 字形の向きが（em の座標で）反時計回りか：いちばん下まで届く輪郭の向き（同じ低さなら後の方）。
    fn reversed(&self, budget: &Budget<'_>) -> Result<bool, Error> {
        let (mut rest, mut low, mut back) = (self.path, f64::INFINITY, false);
        while let Some(one) = first_contour(budget, &mut rest)? {
            let (mut area, mut foot) = (0.0, f64::INFINITY);
            for seg in one.segments() {
                budget.spend(cost::GLYPH_AREA)?;
                area += twice_area(&seg);
                // 始めの点は、前の区間の終わり
                let y = match seg {
                    PathSeg::Move(p) | PathSeg::Line(_, p) | PathSeg::Close(_, p) => p.y,
                    PathSeg::Quad(_, b, c) => math::min(b.y, c.y),
                    PathSeg::Cubic(_, b, c, d) => math::min(b.y, math::min(c.y, d.y)),
                    PathSeg::ArcTo(..) => f64::INFINITY,
                };
                foot = math::min(foot, y);
            }
            if foot <= low {
                (low, back) = (foot, area > 0.0);
            }
        }
        Ok(back)
    }

    /// 軸に平行な長方形の、外へ広げた輪：左上の角から、元の輪郭の向きに。
    fn draw_box(&self, b: &Rect, out: &mut Placed<'_, '_>) -> Result<(), Error> {
        let (x0, y0, x1, y1) = (b.x0 - self.half, b.y0 - self.half, b.x1 + self.half, b.y1 + self.half);
        let (second, fourth) = if self.left { ((x0, y0), (x1, y1)) } else { ((x1, y1), (x0, y0)) };
        out.begin_ring()?;
        for (x, y) in [(x0, y1), second, (x1, y0), fourth] {
            out.point(Point::new(x, y))?;
        }
        Ok(())
    }

    /// 元の輪郭 1 つ。`back` なら、最後の点から逆向きに（閉じる線は終わりに回る）。
    fn copy_contour(
        &self,
        budget: &Budget<'_>,
        one: PathRef<'_>,
        back: bool,
        out: &mut Placed<'_, '_>,
    ) -> Result<(), Error> {
        if !back {
            return self.copy_segments(budget, self.slanted(one.segments()), out);
        }
        let mut segs = self.slanted(Backwards::of(one));
        let Some(closing) = segs.next() else { return Ok(()) };
        out.begin_ring()?;
        out.point(end_point(&closing))?;
        self.copy_segments(budget, segs, out)
    }

    fn copy_segments<I: Iterator<Item = PathSeg>>(
        &self,
        budget: &Budget<'_>,
        segs: I,
        out: &mut Placed<'_, '_>,
    ) -> Result<(), Error> {
        for seg in segs {
            budget.spend(cost::OP_STEP)?;
            match seg {
                PathSeg::Move(p) => {
                    out.begin_ring()?;
                    out.point(p)?;
                }
                PathSeg::Close(..) => {}
                PathSeg::Quad(..) | PathSeg::Cubic(..) => out.bend(&seg)?,
                _ => out.point(end_point(&seg))?,
            }
        }
        Ok(())
    }

    /// 輪郭 `one` を逆向きにたどる輪の、始点に入る向き（元の、初めの区間の逆）。
    fn entry(&self, budget: &Budget<'_>, one: PathRef<'_>) -> Result<Option<Entry>, Error> {
        let mut from = None;
        for seg in self.slanted(one.segments()) {
            budget.spend(cost::OP_STEP)?;
            if let Some((u, _)) = seg_tangents(&seg) {
                from = Some(Point::new(-u.x, -u.y));
                break;
            }
        }
        Ok(from.map(|d| Entry { from: unit(d) }))
    }

    /// 字形の向きを求める（広げるときだけ）。
    fn turned(self, budget: &Budget<'_>) -> Result<GlyphShape<'a>, Error> {
        let mut s = self;
        if s.half > 0.0 {
            let mut area = 0.0;
            for seg in s.slanted(s.path.segments()) {
                budget.spend(cost::GLYPH_AREA)?;
                area += twice_area(&seg);
            }
            s.left = area > 0.0;
        }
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

    /// 字の原点が `at` に来る輪を `sink` に渡す（描く座標。輪は閉じ、非ゼロで塗る）。`None` は型（原点に置き、広げた字の点の縦を
    /// 寄せる）。
    pub(crate) fn draw(&self, budget: &Budget<'_>, at: Option<Point>, sink: &mut dyn LoopSink) -> Result<(), Error> {
        let quarter = at.is_none() && self.half > 0.0;
        let at = at.unwrap_or(Point::new(0.0, 0.0));
        let mut out = Placed { l: self.l, at, quarter, budget, to: To::Loops(sink), held: None };
        if self.half > 0.0 { self.draw_wide(budget, &mut out) } else { self.draw_plain(budget, &mut out) }
    }

    fn draw_plain(&self, budget: &Budget<'_>, out: &mut Placed<'_, '_>) -> Result<(), Error> {
        for seg in self.slanted(self.path.segments()) {
            budget.spend(cost::OP_STEP)?;
            match seg {
                PathSeg::Move(p) => {
                    out.begin_ring()?;
                    out.point(p)?;
                }
                PathSeg::Close(..) => {}
                _ => out.bend(&seg)?,
            }
        }
        Ok(())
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
    fn draw_wide(&self, budget: &Budget<'_>, out: &mut Placed<'_, '_>) -> Result<(), Error> {
        let mut rest = self.path;
        while let Some(one) = first_contour(budget, &mut rest)? {
            let [outer, inner] = self.rings;
            for _ in 0..outer {
                self.ring(budget, (self.slanted(one.segments()), false), None, out)?;
            }
            // 逆向きの輪は、始点の角も初めに通る（とがる角の先から始まる。[`Side::enter`]）
            let entry = self.entry(budget, one)?;
            for _ in 0..inner {
                self.ring(budget, (self.slanted(Backwards::of(one)), true), entry, out)?;
            }
        }
        Ok(())
    }

    /// 輪郭 1 つ（閉じている）を、字形全体の向きで外になる側へ広げた輪を渡す。始点の角は終わりに通る（`entry` があれば初めに）。
    /// `segs` は区間の並びと、それが輪郭を逆向きにたどるものか。
    ///
    /// 寄せる字では、とがる角の前後の線は、広げた端の点を置かずに尖りの先へ直に続ける（Chrome と同じ）。端の点は線の途中にあり、1 点ずつ
    /// 縦を 1/4 画素に寄せると、斜めの線が折れる。輪の始まりの点は、角がとがっても置く（`entry` のある輪は、始点の角を初めに通るので、
    /// 尖りの先から始まる）。
    fn ring<I: Iterator<Item = PathSeg>>(
        &self,
        budget: &Budget<'_>,
        (segs, back): (I, bool),
        entry: Option<Entry>,
        out: &mut Placed<'_, '_>,
    ) -> Result<(), Error> {
        let h = if self.left { -self.half } else { self.half };
        let cover = self.rings != [1, 1];
        let mut pen = Side { h, join: self.join, limit: self.limit, back, cover, first: None, last: None, trim: false };
        for seg in segs {
            budget.spend(cost::OP_STEP)?;
            let Some((u, v)) = seg_tangents(&seg) else { continue };
            budget.spend(cost::JOIN_TANGENT)?;
            let (a, u, v) = (start_point(&seg), unit(u), unit(v));
            pen.trim = !self.free && matches!(seg, PathSeg::Line(..) | PathSeg::Close(..));
            match pen.last {
                Some(last) => pen.turn(a, last, u, true, out)?,
                None => {
                    out.begin_ring()?;
                    match entry {
                        Some(e) => pen.enter(a, e.from, u, matches!(seg, PathSeg::Line(..)), out)?,
                        None => {
                            out.point(pen.off(a, u))?;
                            pen.first = Some((a, u));
                        }
                    }
                }
            }
            pen.last = Some(v);
            let line = pen.trim;
            pen.trim = false;
            match seg {
                PathSeg::Quad(..) | PathSeg::Cubic(..) if self.free => {
                    pen.last = Some(self.halved(budget, &pen, &seg, u, out)?);
                }
                PathSeg::Quad(..) | PathSeg::Cubic(..) => {
                    budget.spend(cost::GLYPH_WIDEN)?;
                    if let Some(q) = self.widened(&pen, &seg, (u, v)) {
                        out.bend(&q)?;
                        continue;
                    }
                    // 全体を 2 次 1 本で広げられない曲線は、2 つに分ける（Chrome と同じ）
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
                _ if line => out.hold(pen.off(end_point(&seg), v))?,
                _ => out.point(pen.off(end_point(&seg), v))?,
            }
        }
        if let (Some((a, u)), Some(last)) = (pen.first, pen.last) {
            pen.turn(a, last, u, true, out)?;
        }
        out.let_go()
    }

    /// 寄せない字の曲線 `seg`（始めの向き `u`）を広げた、始めの点を除く点を渡し、終わりの向きを返す。Chrome で測った割り方：全体を
    /// 2 次 1 本か線 1 本で置けなければ（[`GlyphShape::laid`]）、半分ずつに割ってくり返す。
    fn halved(
        &self,
        budget: &Budget<'_>,
        pen: &Side,
        seg: &PathSeg,
        u: Point,
        out: &mut Placed<'_, '_>,
    ) -> Result<Point, Error> {
        // まだ置いていない部分と、割った回数（後の半分が下）
        let mut wait = [(*seg, 0u32); MAX_DEPTH as usize + 1];
        let (mut n, mut last) = (1usize, u);
        while let Some((part, depth)) = n.checked_sub(1).and_then(|top| wait.get(top)).copied() {
            n = n.saturating_sub(1);
            budget.spend(cost::GLYPH_WIDEN)?;
            let Some((s, e)) = seg_tangents(&part) else { continue };
            let (s, e) = (unit(s), unit(e));
            let laid = self.laid(pen, &part, (s, e));
            if let (None, true) = (&laid, depth < MAX_DEPTH) {
                let mut two = parts(&part);
                let (first, second) = (two.next(), two.next());
                for half in [second, first].into_iter().flatten() {
                    if let Some(slot) = wait.get_mut(n) {
                        *slot = (half, depth.saturating_add(1));
                        n = n.saturating_add(1);
                    }
                }
                continue;
            }
            // 部分の間で向きが飛ぶのは、曲線の中に尖点があるときだけ
            pen.turn(start_point(&part), last, s, false, out)?;
            match laid {
                Some(PathSeg::Quad(a, c, b)) => out.bend(&PathSeg::Quad(a, c, b))?,
                Some(line) => out.point(end_point(&line))?,
                None => self.widen(budget, pen, &part, (s, e), out)?,
            }
            last = e;
        }
        Ok(last)
    }

    /// 寄せない字の曲線の部分 `part`（始めと終わりの向き `u`・`v`）を広げたものを、2 次 1 本か線 1 本で置けるなら、それ：
    ///
    /// - 広げた端の接線が片側でしか交わらなければ（向きがどれだけ変わっても）、終わりの点と始めの接線、始めの点と終わりの接線（どちらも、
    ///   輪郭の進む向きへ伸びる半直線）の距離が、どちらも [`FREE_TOL`] 以下のときだけ線（測った 256 形で外れ 0。端の間の距離では、曲がる
    ///   側が短い形で外れる）
    /// - どちらも前か、どちらも後ろで交われば、向きの変わりが 90° まで（ちょうどは置く）のときだけ、交わりを制御点にした 2 次。真ん中の点を
    ///   広げた所から [`FREE_TOL`] より離れるなら置かない。離れは、2 次の真ん中（t = 0.5）で見て、超えたら、広げた所の法線が 2 次に当たる点
    ///   （t）で見直す。見直すときの許しは、当たる点が端に近いほど小さい（1 − |2t − 1| 倍。測った 252 形で外れ 0）
    fn laid(&self, pen: &Side, part: &PathSeg, (u, v): (Point, Point)) -> Option<PathSeg> {
        if !onward(part, u, v) {
            return None;
        }
        let sharp = dot(u, v) < 0.0;
        let (a, b) = (pen.off(start_point(part), u), pen.off(end_point(part), v));
        let ab = Point::new(b.x - a.x, b.y - a.y);
        let bend = cross(u, v);
        if bend.abs() <= STRAIGHT {
            if sharp {
                return None;
            }
            let straight = cross(u, ab).abs() <= STRAIGHT;
            return (straight || length(ab) <= FREE_TOL).then_some(PathSeg::Line(a, b));
        }
        let (s, t) = (cross(ab, v) / bend, cross(u, ab) / bend);
        if s * t <= 0.0 {
            // `p` から、原点から `d`（輪郭の進む向き）へ伸びる半直線までの距離
            let far = |p: Point, d: Point| {
                let on = dot(p, d) * if pen.back { -1.0 } else { 1.0 };
                if on < 0.0 { length(p) } else { cross(d, p).abs() }
            };
            let near = far(ab, u) <= FREE_TOL && far(Point::new(-ab.x, -ab.y), v) <= FREE_TOL;
            return near.then_some(PathSeg::Line(a, b));
        }
        if sharp {
            return None;
        }
        let c = Point::new(a.x + u.x * s, a.y + u.y * s);
        let (_, along) = parts(part).next().and_then(|half| seg_tangents(&half))?;
        let along = unit(along);
        let m = pen.off(point_at(part, 0.5), along);
        let ahead = |p: Point| dot(Point::new(p.x - m.x, p.y - m.y), along);
        let miss = |t: f64| {
            let q = quad_at(a, c, b, t);
            length(Point::new(q.x - m.x, q.y - m.y))
        };
        let near = miss(0.5) <= FREE_TOL
            || level(ahead(a), ahead(c), ahead(b)).is_some_and(|t| miss(t) <= FREE_TOL * (1.0 - (2.0 * t - 1.0).abs()));
        near.then_some(PathSeg::Quad(a, c, b))
    }

    /// 曲線の 1 部分（始めと終わりの向き `u`・`v`）を広げた、始めの点を除く点を渡す。
    fn widen(
        &self,
        budget: &Budget<'_>,
        pen: &Side,
        part: &PathSeg,
        (u, v): (Point, Point),
        out: &mut Placed<'_, '_>,
    ) -> Result<(), Error> {
        budget.spend(cost::GLYPH_WIDEN)?;
        if let Some(q) = self.widened(pen, part, (u, v)) {
            return out.bend(&q);
        }
        let (a, b) = (start_point(part), end_point(part));
        let wb = pen.off(b, v);
        if dot(u, v) > 0.0 && onward(part, u, v) {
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

    /// 曲線 `part`（始めと終わりの向き `u`・`v`）を広げた曲線を、端の接線の交わりを制御点にした 2 次 1 本で置けるなら、その 2 次。
    /// 向きが 90° 以上変わる・途中で戻る・裏返る・ずれが許しを超えるなら `None`。
    fn widened(&self, pen: &Side, part: &PathSeg, (u, v): (Point, Point)) -> Option<PathSeg> {
        if dot(u, v) <= 0.0 || !onward(part, u, v) {
            return None;
        }
        let (wa, wb) = (pen.off(start_point(part), u), pen.off(end_point(part), v));
        let c = meet(wa, u, wb, v)?;
        self.close_enough(part, pen, wa, c, wb).then_some(PathSeg::Quad(wa, c, wb))
    }

    /// 広げた部分 `part` を 2 次 `a`・`c`・`b` で置いたずれが、部分の真ん中で、描く座標で縦横それぞれ [`WIDE_TOL`] 以下か。真ん中の点を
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
        wide(self.l.apply_vec(Point::new(q.x - m.x, q.y - m.y))) <= WIDE_TOL
    }
}

/// 字の塗りの型の箱（描く座標。字の原点が 0）。`bounds` は傾けたあとの輪郭の外接矩形（em の座標）。
pub(crate) fn fill_frame(l: &Transform, bounds: &Rect, synth: Synth) -> Rect {
    frame_of(l, bounds, bold_reach(synth))
}

/// 合成の太字の縁が、輪郭から届く幅（em の座標。角の尖りの限りまで）。
pub(crate) fn bold_reach(synth: Synth) -> f64 {
    half_of(synth) * MITER_LIMIT
}

/// 合成の斜体の、縦 1 に対する横のずれ。
fn slant_of(synth: Synth) -> f64 {
    f64::from(synth.slant) / 65536.0
}

/// 合成の太字で広げる幅（em の座標。太さの半分。負の量は 0）。
fn half_of(synth: Synth) -> f64 {
    math::max(f64::from(synth.bold) / 65536.0 / 2.0, 0.0)
}

/// 傾けたあとの輪郭の外接矩形 `bounds`（em の座標）を、縦横に `by` ずつ広げて線形の変形 `l` で写した箱に、余白（[`MARGIN`]）を足した
/// もの（字の原点が 0）。
pub(crate) fn frame_of(l: &Transform, bounds: &Rect, by: f64) -> Rect {
    if bounds.is_empty() {
        return Rect::EMPTY;
    }
    let mut out = Rect::EMPTY;
    for x in [bounds.x0 - by, bounds.x1 + by] {
        for y in [bounds.y0 - by, bounds.y1 + by] {
            out.add(l.apply_vec(Point::new(x, y)));
        }
    }
    Rect { x0: out.x0 - MARGIN, y0: out.y0 - MARGIN, x1: out.x1 + MARGIN, y1: out.y1 + MARGIN }
}

/// 初めの輪郭（移動から、次の移動の前まで）を `rest` から切り出す。
fn first_contour<'a>(budget: &Budget<'_>, rest: &mut PathRef<'a>) -> Result<Option<PathRef<'a>>, Error> {
    let (mut len, mut n) = (0usize, 0usize);
    for &v in rest.verbs {
        if len > 0 && (v == MOVE || v == MOVE_IMPLICIT) {
            break;
        }
        budget.spend(cost::OP_STEP)?;
        len = len.saturating_add(1);
        n = n.saturating_add(coords_of(v));
    }
    let (Some((verbs, v)), Some((coords, c))) = (rest.verbs.split_at_checked(len), rest.coords.split_at_checked(n))
    else {
        return Ok(None);
    };
    *rest = PathRef { verbs: v, coords: c };
    Ok((len > 0).then_some(PathRef { verbs, coords }))
}

/// 始点の角を初めに通る輪の、始点に入る向き。
#[derive(Clone, Copy)]
struct Entry {
    from: Point,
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

/// 輪（em の座標）を、描く座標に写して渡す口。
struct Placed<'s, 'b> {
    l: Transform,
    at: Point,
    /// 縦の位置を寄せるか（広げた字の型）
    quarter: bool,
    budget: &'s Budget<'b>,
    to: To<'s>,
    /// 置くのを待っている、広げた線の終わりの点（em の座標）。次の継ぎ目がとがるなら置かない（[`GlyphShape::ring`]）
    held: Option<Point>,
}

/// 輪の渡し先：割った点の並びか、曲線のままの道。
enum To<'s> {
    Loops(&'s mut dyn LoopSink),
    Path(&'s mut dyn PathSink),
}

/// 道の受け取り口（輪の始め・線・2 次の曲線。[`RingPath`]）。
trait PathSink {
    fn start_ring(&mut self) -> Result<(), Error>;
    fn add_line(&mut self, p: Point) -> Result<(), Error>;
    fn add_quad(&mut self, c: Point, p: Point) -> Result<(), Error>;
    fn add_cubic(&mut self, c: Point, d: Point, p: Point) -> Result<(), Error>;
}

/// 曲線のままの輪を足していく道（命令と座標）。
pub(crate) struct RingPath<'s, 'b> {
    verbs: &'s mut MVec<'b, u8>,
    coords: &'s mut MVec<'b, f64>,
    /// 次の点が輪の始めか・閉じていない輪があるか
    fresh: bool,
    open: bool,
}

impl<'s, 'b> RingPath<'s, 'b> {
    pub(crate) fn new(verbs: &'s mut MVec<'b, u8>, coords: &'s mut MVec<'b, f64>) -> RingPath<'s, 'b> {
        RingPath { verbs, coords, fresh: false, open: false }
    }

    fn end_ring(&mut self) -> Result<(), Error> {
        if self.open {
            self.verbs.push(CLOSE)?;
        }
        self.open = false;
        Ok(())
    }

    fn add(&mut self, verb: u8, points: &[Point]) -> Result<(), Error> {
        self.verbs.push(verb)?;
        for p in points {
            self.coords.push(p.x)?;
            self.coords.push(p.y)?;
        }
        Ok(())
    }
}

impl PathSink for RingPath<'_, '_> {
    fn start_ring(&mut self) -> Result<(), Error> {
        self.end_ring()?;
        self.fresh = true;
        Ok(())
    }

    fn add_line(&mut self, p: Point) -> Result<(), Error> {
        let verb = if self.fresh { MOVE } else { LINE };
        (self.fresh, self.open) = (false, true);
        self.add(verb, &[p])
    }

    fn add_quad(&mut self, c: Point, p: Point) -> Result<(), Error> {
        self.add(QUAD, &[c, p])
    }

    fn add_cubic(&mut self, c: Point, d: Point, p: Point) -> Result<(), Error> {
        self.add(CUBIC, &[c, d, p])
    }
}

impl Placed<'_, '_> {
    fn begin_ring(&mut self) -> Result<(), Error> {
        self.budget.spend(cost::FLATTEN_POINT)?;
        match &mut self.to {
            To::Loops(sink) => sink.begin(),
            To::Path(rings) => rings.start_ring(),
        }
    }

    fn point(&mut self, p: Point) -> Result<(), Error> {
        self.let_go()?;
        self.put_rounded(p)
    }

    /// 広げた線の終わりの点 `p` を、次の継ぎ目を見るまで待つ。
    fn hold(&mut self, p: Point) -> Result<(), Error> {
        self.let_go()?;
        self.held = Some(p);
        Ok(())
    }

    /// 待っている点があれば置く。
    fn let_go(&mut self) -> Result<(), Error> {
        self.held.take().map_or(Ok(()), |p| self.put_rounded(p))
    }

    fn put_rounded(&mut self, p: Point) -> Result<(), Error> {
        self.budget.spend(cost::FLATTEN_POINT)?;
        let mut d = self.l.apply_vec(p);
        if self.quarter {
            d.y = quarter(d.y);
        }
        self.pass_on(d)
    }

    /// 描く座標の点を渡す。
    fn pass_on(&mut self, d: Point) -> Result<(), Error> {
        let p = Point::new(d.x + self.at.x, d.y + self.at.y);
        match &mut self.to {
            To::Loops(sink) => sink.point(p),
            To::Path(rings) => rings.add_line(p),
        }
    }

    /// 線か曲線の、始めの点を除く点を渡す。
    fn bend(&mut self, seg: &PathSeg) -> Result<(), Error> {
        self.let_go()?;
        if let To::Path(rings) = &mut self.to {
            self.budget.spend(cost::FLATTEN_CURVE)?;
            let l = &self.l;
            return match *seg {
                PathSeg::Quad(_, c, b) => rings.add_quad(l.apply_vec(c), l.apply_vec(b)),
                PathSeg::Cubic(_, c, d, b) => rings.add_cubic(l.apply_vec(c), l.apply_vec(d), l.apply_vec(b)),
                _ => rings.add_line(l.apply_vec(end_point(seg))),
            };
        }
        if let (true, &PathSeg::Quad(a, c, b)) = (self.quarter, seg) {
            self.budget.spend(cost::FLATTEN_CURVE)?;
            return self.snapped([a, c, b]);
        }
        match Halves::of(seg, &self.l) {
            Some(h) => {
                self.budget.spend(cost::FLATTEN_CURVE)?;
                self.curve(seg, &h)
            }
            None => self.point(end_point(seg)),
        }
    }

    /// 広げた字の、2 次の曲線の弦の終わりの点：縦の向きが変わる所で 2 つに切り、それぞれを [`Placed::falling`] で割る。
    fn snapped(&mut self, seg: [Point; 3]) -> Result<(), Error> {
        let [a, c, b] = seg.map(|p| self.l.apply_vec(p));
        let (down, on) = (c.y - a.y, b.y - c.y);
        if down * on < 0.0 {
            // 頂点の縦は、切った両側でちょうど同じ値にする
            let t = down / (down - on);
            let mix = |p: f64, q: f64| p + (q - p) * t;
            let (left, right) = (mix(a.x, c.x), mix(c.x, b.x));
            let top = mix(a.y, c.y);
            let mid = Point::new(mix(left, right), top);
            self.falling(a, Point::new(left, top), mid)?;
            return self.falling(mid, Point::new(right, top), b);
        }
        self.falling(a, c, b)
    }

    /// 縦に戻らない 2 次の曲線の、弦の終わりの点（Chrome の折れ線の作り方。測って求めた）：
    ///
    /// - 上の端から下の端へたどる。制御点を 1/[`CUT`] 画素へ切り捨て、上の端の縦を 1/4 画素に四捨五入したずれを、途中の点にも足す
    /// - 分ける数は、2 階の差の大きい方と小さい方の半分の和で決める（弦からのずれの許しが 1/4 画素）
    /// - 前の点から縦に [`TALL`] 画素以上進む点は、縦を 1 画素に四捨五入し、横を弦の傾きに沿ってずらす。近い点は、縦だけを 1/4 画素に
    ///   四捨五入する
    fn falling(&mut self, a: Point, c: Point, b: Point) -> Result<(), Error> {
        let up = a.y > b.y;
        let cut = |p: Point| Point::new((p.x * CUT).floor() / CUT, (p.y * CUT).floor() / CUT);
        let [top, turn, low] = if up { [b, c, a] } else { [a, c, b] }.map(cut);
        let (dx, dy) = ((top.x - 2.0 * turn.x + low.x).abs(), (top.y - 2.0 * turn.y + low.y).abs());
        // 境は、測ると 1・4・16 … 画素より 1/4 画素ほど低い
        let off = math::max(dx, dy) + math::min(dx, dy) / 2.0 + 0.25;
        let (mut all, mut limit) = (1u32, 1.0);
        while off > limit && all < 1 << MAX_DEPTH {
            limit *= 4.0;
            all = all.saturating_mul(2);
        }
        let (from, to) = (quarter(top.y), quarter(low.y));
        let (left, right) = (math::min(math::min(top.x, turn.x), low.x), math::max(math::max(top.x, turn.x), low.x));
        for i in 1..all {
            let i = if up { all.saturating_sub(i) } else { i };
            let at = |i: u32| {
                let p = quad_at(top, turn, low, f64::from(i) / f64::from(all));
                Point::new(p.x, p.y + (from - top.y))
            };
            let (last, p) = (at(i.saturating_sub(1)), at(i));
            let tall = p.y - last.y;
            let (y, lean) =
                if tall >= TALL { ((p.y + 0.5).floor(), (p.x - last.x) / tall) } else { (quarter(p.y), 0.0) };
            let y = math::max(math::min(y, to), from);
            self.put(Point::new(math::max(math::min(p.x + lean * (y - p.y), right), left), y))?;
        }
        self.put(Point::new(b.x, quarter(b.y)))
    }

    /// 払ってから、描く座標の点を渡す。
    fn put(&mut self, d: Point) -> Result<(), Error> {
        self.budget.spend(cost::FLATTEN_POINT)?;
        self.pass_on(d)
    }

    /// 曲線の弦の終わりの点。
    fn curve(&mut self, seg: &PathSeg, h: &Halves) -> Result<(), Error> {
        let all = h.most();
        let mut at = 0u32;
        while at < all {
            at = h.after(at);
            self.point(if at >= all { end_point(seg) } else { point_at(seg, f64::from(at) / f64::from(all)) })?;
        }
        Ok(())
    }

    /// 曲線を弦ごとに広げた点（始めと終わりの向き `u`・`v`）。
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
                // 点を置かない弦の分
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
    /// 角の作り方と、尖りの限り
    join: Join,
    limit: f64,
    /// 輪郭を逆向きにたどっているか（丸い角を切る所が、もとの進む向きの始めで決まる）
    back: bool,
    /// 滑らかな所でも、内側の縁を頂点に通して、帯が裏返らないようにするか（合成の太字の塗り。線はしない）
    cover: bool,
    /// 最初の区間の始めの点と向き
    first: Option<(Point, Point)>,
    /// 前の区間の終わりの向き
    last: Option<Point>,
    /// 次の区間が、とがる角のあとに始めの点を置かない線か（[`GlyphShape::ring`]）
    trim: bool,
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
    fn turn(&self, p: Point, u: Point, v: Point, sharp: bool, out: &mut Placed<'_, '_>) -> Result<(), Error> {
        let (bend, along) = (cross(u, v), dot(u, v));
        if bend.abs() <= STRAIGHT && along > 0.0 {
            return Ok(());
        }
        // ほぼ行って戻る曲線の先は、曲がる側が計算の丸めで決まる（外と内の輪で食い違いうる）ので、どちらの輪でも丸める
        let back = !sharp && along < 0.0 && bend.abs() <= BACK;
        if bend * self.h > 0.0 && !back {
            // 広げる側へ曲がる（内側の角）：帯が裏返らないように、頂点を通す
            if self.cover || sharp && !same_direction(u, v) {
                out.point(p)?;
            }
        } else if sharp && self.join == Join::Round {
            return self.round_corner(p, u, v, out);
        } else if let (true, Some(tip)) = (sharp, self.tip_of(p, u, v)) {
            // 前が線なら、待っている終わりの点は置かない
            out.held = None;
            out.point(tip)?;
            if self.trim {
                return Ok(());
            }
        } else if !sharp && along < ROUND {
            // きつく折り返す所：向きを 4 つに割った間の点を通す
            let mid = self.halfway(u, v);
            for d in [self.halfway(u, mid), mid, self.halfway(mid, v)] {
                out.point(self.off(p, d))?;
            }
        }
        out.point(self.off(p, v))
    }

    /// 広げる側と逆へ曲がる角の、尖りの先（限りを超えるか、尖らせないなら `None`）。
    fn tip_of(&self, p: Point, u: Point, v: Point) -> Option<Point> {
        let along = dot(u, v);
        // 尖りの長さと太さの比の 2 乗は 2 / (1 + cos)
        let fits = self.join == Join::Miter && (1.0 + along) * (self.limit * self.limit) >= 2.0;
        let k = self.h / (1.0 + along);
        fits.then_some(Point::new(p.x - (u.y + v.y) * k, p.y + (u.x + v.x) * k))
    }

    /// 輪の初めに、始点 `p` の角（向き `from` から `u`）を通る。初めの区間が線（`line`）なら、尖りの先から始める（Chrome と同じ）。
    fn enter(&self, p: Point, from: Point, u: Point, line: bool, out: &mut Placed<'_, '_>) -> Result<(), Error> {
        let (bend, along) = (cross(from, u), dot(from, u));
        if bend.abs() <= STRAIGHT && along > 0.0 {
            return out.point(self.off(p, u));
        }
        if !line || bend * self.h > 0.0 || self.tip_of(p, from, u).is_none() {
            out.point(self.off(p, from))?;
        }
        self.turn(p, from, u, true, out)
    }

    /// 頂点 `p` のまわりの、向き `u` から `v` までの丸い角の、始めの点を除く点（Chrome で測った割り方）：輪郭の進む向きの始めから 90° で
    /// 1 度切り、それぞれを [`Side::round_part`] で置く。
    fn round_corner(&self, p: Point, u: Point, v: Point, out: &mut Placed<'_, '_>) -> Result<(), Error> {
        // 広げる側と逆へ 90° 曲がった向き
        let on = |d: Point| if self.h > 0.0 { Point::new(d.y, -d.x) } else { Point::new(-d.y, d.x) };
        let cut = if self.back {
            let d = on(v);
            Point::new(-d.x, -d.y)
        } else {
            on(u)
        };
        if dot(u, v) < 0.0 {
            self.round_part(p, u, cut, out)?;
            return self.round_part(p, cut, v, out);
        }
        self.round_part(p, u, v, out)
    }

    /// 90° までの丸い角。端の接線の交わりを制御点にした 2 次 1 本と弧とのずれの見込みが [`ARC_TOL`] を超えるなら、同じ角度の 2・4・8 …
    /// 本に割る（1 度割るごとに見込みは 1/4）。
    fn round_part(&self, p: Point, u: Point, v: Point, out: &mut Placed<'_, '_>) -> Result<(), Error> {
        let bow = |u: Point, v: Point| {
            let k = self.h / (1.0 + dot(u, v));
            [self.off(p, u), Point::new(p.x - (u.y + v.y) * k, p.y + (u.x + v.x) * k), self.off(p, v)]
        };
        let [a, c, b] = bow(u, v);
        let d = out.l.apply_vec(Point::new(a.x - 2.0 * c.x + b.x, a.y - 2.0 * c.y + b.y));
        // 曲がる角の半分の余弦
        let w = (math::max(1.0 + dot(u, v), 0.0) / 2.0).sqrt();
        let mut miss = (d.x * d.x + d.y * d.y).sqrt() * (1.0 - w) / (4.0 * (1.0 + w));
        let mut depth = 0u32;
        while miss > ARC_TOL && depth < ARC_DEPTH {
            miss /= 4.0;
            depth = depth.saturating_add(1);
        }
        // まだ置いていない部分と、あと何度割るか（後の半分が下）
        let mut wait = [(u, v, depth); ARC_DEPTH as usize + 1];
        let mut n = 1usize;
        while let Some((u, v, depth)) = n.checked_sub(1).and_then(|top| wait.get(top)).copied() {
            n = n.saturating_sub(1);
            let Some(less) = depth.checked_sub(1) else {
                let [a, c, b] = bow(u, v);
                out.bend(&PathSeg::Quad(a, c, b))?;
                continue;
            };
            let mid = self.halfway(u, v);
            for half in [(mid, v, less), (u, mid, less)] {
                if let Some(slot) = wait.get_mut(n) {
                    *slot = half;
                    n = n.saturating_add(1);
                }
            }
        }
        Ok(())
    }
}

/// 曲線を [`PARTS`] に分けた部分。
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

/// 係数 `a`・`c`・`b` の 2 次が 0 になる所（0〜1）。両端の符号が同じ（当たらないか 2 度当たる）なら `None`。
fn level(a: f64, c: f64, b: f64) -> Option<f64> {
    if a * b > 0.0 {
        return None;
    }
    let (two, one) = (a - 2.0 * c + b, c - a);
    let root = math::max(one * one - two * a, 0.0).sqrt();
    let k = if one < 0.0 { root - one } else { -root - one };
    let t = if k == 0.0 { 0.0 } else { a / k };
    let t = if (0.0..=1.0).contains(&t) || two == 0.0 { t } else { k / two };
    Some(math::clamp(t, 0.0, 1.0))
}

fn length(d: Point) -> f64 {
    math::hypot(d.x, d.y)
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
