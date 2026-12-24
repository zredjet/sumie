//! 道の弧長（`textPath` の土台。M6 の単位 X1）：道の始めからの長さから、点と、進む向きの単位ベクトルを引く。
//!
//! - 長さは、道を変形で写した座標（字を置く座標系）で測る。移動は数えず、部分パスは書いた順に続けて測る。閉じの線は数える
//! - 曲線は、区間ごとに先に式で決めた数に t（弧は角）を均等に分け、弦の長さを足す。数の式は塗りの平坦化と同じ形
//!   （[`super::flatten::pieces_device`]）で、許しの誤差は [`TOL`]（拡大を掛けた座標系の画素。ADR-43 (1)）、頭打ちは
//!   [`MAX_PIECES`]。決まった箱（±2²² 画素）の外の曲線を 1 本の線にする決めは使わない（画面の外の区間の長さも、画面の中の字の位置を決める）
//! - 表が持つのは、区間の終わりまでの長さの和と、区間を読み直すための場所だけ（1 区間 16 バイト）。引くとき（[`LenCursor`]）は、使う区間を
//!   表と同じ手順で分け直し、弦ごとの和を直前の 1 区間分だけ持つ。長さの昇順に引けば、分け直しは区間ごとに 1 度
//! - 点は、弦の中の割合から t を内挿して、曲線の式で求める（弦の上でなく曲線の上に置く）。向きは導関数を長さで割ったもの（角度に直さない）
//!
//! 端の決め（どれも値を決めるので、版に入る）：
//! - 長さ 0 の区間は表に入れない。長さが区間（や弦）の境に等しければ（[`SNAP`]・[`SNAP_CHORD`] までの差は等しいとみなす）、前の区間（弦）の
//!   終わり。道の始めだけは、最初の区間の頭（Chrome と同じ。部分パスの境・角・折り返しで、字の出る所と向きが決まる）
//! - 導関数が丸めの雑音と見分けられないほど小さい所（[`NOISE`]・[`NOISE_ARC`]）の向きは、曲線の端（制御点が端の点に重なるもの）なら次の
//!   制御点への向き、途中（尖った点・行って戻る点）なら、写した座標で回さない向き (1, 0)（どちらも Chrome と同じ。道の変形が回す分も
//!   効かない）
//! - 写した道の点（弧は、始めの点からの届く距離も）が [`FAR`] の外に出るか有限でない道は測らない（[`Arclen::new`] が None）。測れた道の長さ・
//!   点・向きは、いつも有限

use super::flatten::{end_point, pieces_device};
use super::{ARC, ArcSeg, CUBIC, LINE, MOVE, MOVE_IMPLICIT, PathRef, PathSeg, Point, QUAD, Transform};
use super::{coords_of, cubic_at, quad_at, transform_seg};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::math;
use crate::mem::{MVec, Plain, lower_bound};

/// 曲線を分ける数を決める許しの誤差（拡大を掛けた座標系の画素）。弦の長さの和は、曲線の長さより「曲がる角の合計（ラジアン）× この値 ÷ 3」
/// ほど短くなる：一周の円で 0.002 画素、200 周で 0.4 画素、490 周ほどで 1 画素（道に沿うずれで、隣の字との間はほとんど変わらない）。
/// 直線の上で折り返す曲線は、折り返しごとにこの値の 2 倍まで。
pub(crate) const TOL: f64 = 1.0 / 1024.0;
/// 1 つの区間を分ける数の頭打ち（ADR-240 (3)）。拡大がどれほど大きくても、1 つの区間の手間はこれで決まる。
/// 届くと誤差は [`TOL`] を超える。円の弧なら「掃く角³ × 半径 ÷ (24 × 1,024²)」で、一周の円が 1 画素に届くのは全長 60 万画素ほどから
/// （楕円の先を含む半周までの弧は、長い半径で見た同じ式の「6 ÷ 掃く角」倍までになりうるが、量は一周より小さい）。
pub(crate) const MAX_PIECES: u64 = 1024;
/// 写した点の成分の大きさの上限（2⁹⁶）。この内なら、差・長さ・和（区間は 2³² まで）が f64 の範囲を出ない。
const FAR: f64 = (1u128 << 96) as f64;
/// 長さが区間の境に等しいとみなす差（道の長さに対する比。2⁻²⁶）。左右対称の道の真ん中のように、式では境に等しい長さが、座標と和の
/// 丸めで前や後の区間に散らないようにする。点の動きは、道の長さ 10⁴ で 0.00015 画素、どれほど長い道でも許しの誤差まで
/// （[`Arclen::snap_width`]）。長さを f32 で持つ Chrome と区間の選びがいちばん合う大きさを、測って選んだ（2,150 個の境で 84%。残りは
/// Chrome 自身の丸めのばらつき）。
const SNAP: f64 = 1.0 / (1u64 << 26) as f64;
/// 区間の中の、弦の境に等しいとみなす差（[`SNAP`] の差に対する比。2⁻¹⁴ なので、道の長さの 2⁻⁴⁰ 倍）。左右対称の曲線の真ん中の尖った点を、f64 の
/// 和の丸めに依らずに拾うためだけのもので、広げると、座標の丸めで少し崩れた尖った点で、丸めの残りだけの向きが出る。
const SNAP_CHORD: f64 = 1.0 / (1u64 << 14) as f64;
/// 曲線の導関数を 0 とみなす大きさ（写した制御点の成分の最大に対する比。2⁻⁴⁸：写した座標の丸めの 16 倍）。道の大きさの 50 倍より遠く離れた道を
/// 変形の移動で原点の近くへ戻すと、元の座標の丸めの方が大きく残り、尖った点を見分けられないことがある（字の中点がちょうど当たるときだけ）。
const NOISE: f64 = 1.0 / (1u64 << 48) as f64;
/// 弧の導関数を 0 とみなす大きさ（半径の行列の成分の最大 × 掃く角（1 ラジアンまで）に対する比。2⁻²⁰）。弦が直径に等しい半円の始めの角は、
/// 座標の丸めの平方根（2⁻²⁶ × √(座標 ÷ 半径) ほど）だけずれるので、曲線より広くする（座標が半径の 1,000 倍ほどまで効く）。効くのは、短い径が
/// 長い径のこの倍に届かない（変形で線につぶれた）弧の、端と折り返しだけ。掃く角を掛けるので、半径がとても大きい短い弧でも、掛かるのは
/// 掃く角の 100 万分の 1 ほど。
const NOISE_ARC: f64 = 1.0 / (1u64 << 20) as f64;

/// 表の 1 行：区間の終わりまでの長さの和と、区間を座標の並びから読み直す場所。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct LenRow {
    end: f64,
    /// 始めの点の番号（座標 2 つで 1 つの点と数える。どの命令の座標の数も偶数）
    from: u32,
    /// 4 × 点の番号 ＋ 種類（[`LINE_TO`] など）。線（閉じも）は終わりの点、曲線は命令の座標の頭
    to: u32,
}

impl Plain for LenRow {}

const LINE_TO: u32 = 0;
const QUAD_TO: u32 = 1;
const CUBIC_TO: u32 = 2;
const ARC_TO: u32 = 3;
/// 種類の数（`to` の中の点の番号の倍）。
const KINDS: u32 = 4;

/// 命令 `verbs` 個（そのうち曲線が `curves` 個）の道の、表を作る手間と確保の上限（[`Arclen::new`]。拡大に依らない）。
pub(crate) const fn table_cost(verbs: u64, curves: u64) -> (u64, u64) {
    cost::arclen_table(verbs, curves, curves.saturating_mul(MAX_PIECES))
}

/// 命令 `verbs` 個（そのうち曲線が `curves` 個）の道から `queries` 個の長さを引く手間と確保の、表を作る前の上限
/// （[`Arclen::queries_cost`] 以上。拡大に依らない）。`curves` は正確に渡す。
pub(crate) const fn queries_bound(queries: u64, verbs: u64, curves: u64) -> (u64, u64) {
    let most = if curves > 0 { MAX_PIECES } else { 1 };
    cost::arclen_queries(queries, verbs, curves, curves.saturating_mul(MAX_PIECES), most)
}

/// 道の上の 1 点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spot {
    pub(crate) point: Point,
    /// 道の進む向き（単位の長さ）
    pub(crate) dir: Point,
}

/// 道の弧長の表。
pub(crate) struct Arclen<'a, 'b> {
    path: PathRef<'a>,
    t: Transform,
    /// 分ける数の許しの誤差（写した座標での値）
    tol: f64,
    rows: MVec<'b, LenRow>,
    /// 表の行のうちの曲線の数・曲線を分ける数の和・1 つの行を分ける数の最大（引く手間の式に使う）
    curves: u64,
    pieces: u64,
    most: u64,
    /// 道の終わりの点（[`Arclen::last_point`]）
    end: Option<Point>,
}

impl<'a, 'b> Arclen<'a, 'b> {
    /// 道 `path` を変形 `t` で写して測る。`scale` は、写した座標から誤差を見る座標系への拡大（ADR-43 (1)）。分ける数だけに効く（有限の正の数で
    /// なければ、曲線を頭打ちの数に分ける）。点か届く距離が [`FAR`] の外に出るか有限でなければ None（呼び手は字を描かず警告する）。
    /// 手間と確保は [`table_cost`] 以下。
    ///
    /// 道は移動で始まる（パスを読む段と図形の口の約束）。始まらない道は、初めの移動までを読まない。
    pub(crate) fn new(
        path: PathRef<'a>,
        t: &Transform,
        scale: f64,
        budget: &'b Budget<'b>,
    ) -> Result<Option<Arclen<'a, 'b>>, Error> {
        let rows = MVec::with_capacity(budget, path.verbs.len())?;
        // 許しの誤差 0 は、頭打ちの数になる
        let tol = if scale > 0.0 && scale.is_finite() { TOL / scale } else { 0.0 };
        let mut a = Arclen { path, t: *t, tol, rows, curves: 0, pieces: 0, most: 0, end: None };
        // 次に読む座標の番号と、今の点・部分パスの始めの点の番号（どちらも点で数える）
        let mut at = 0usize;
        let mut ends: Option<(usize, usize)> = None;
        let mut sum = 0.0;
        for &verb in path.verbs {
            budget.spend(cost::ARCLEN_SEGMENT)?;
            let own = at;
            at = at.saturating_add(coords_of(verb) / 2);
            if verb == MOVE || verb == MOVE_IMPLICIT {
                ends = Some((own, own));
                if a.rows.is_empty() {
                    a.end = Some(t.apply(point_no(path, own)));
                }
                continue;
            }
            let Some((cur, home)) = ends else { continue };
            // 終わりの点は、命令の座標の最後の 1 点（閉じは部分パスの始め）
            let (kind, to, next) = match verb {
                LINE => (LINE_TO, own, own),
                QUAD => (QUAD_TO, own, at.saturating_sub(1)),
                CUBIC => (CUBIC_TO, own, at.saturating_sub(1)),
                ARC => (ARC_TO, own, at.saturating_sub(1)),
                _ => (LINE_TO, home, home),
            };
            ends = Some((next, home));
            let (from, to) = (point_index(budget, cur)?, point_index(budget, to)?);
            let to = to.checked_mul(KINDS).ok_or_else(|| budget.too_large())?.saturating_add(kind);
            let row = LenRow { end: 0.0, from, to };
            let seg = a.row_seg(&row);
            if !within_reach(&seg) {
                return Ok(None);
            }
            let n = a.pieces_for(&seg)?;
            let len = chord_sums(&seg, n, budget, |_| Ok(()))?;
            if len > 0.0 {
                sum += len;
                a.rows.push(LenRow { end: sum, ..row })?;
                if kind != LINE_TO {
                    a.curves = a.curves.saturating_add(1);
                    a.pieces = a.pieces.saturating_add(u64::from(n));
                }
                a.most = a.most.max(u64::from(n));
                a.end = Some(end_point(&seg));
            }
        }
        // 点だけの道の点も有限か（長さのある道の点は、上で確かめた）
        if a.end.is_some_and(|p| !far_ok(p)) {
            return Ok(None);
        }
        Ok(Some(a))
    }

    /// 道の全体の長さ（長さのある区間がなければ 0）。
    pub(crate) fn path_length(&self) -> f64 {
        self.rows.last().map_or(0.0, |r| r.end)
    }

    /// 境に等しいとみなす長さの差：道の長さの [`SNAP`] 倍。ただし、とても長い道でも、許しの誤差までにする。
    fn snap_width(&self) -> f64 {
        math::min(self.path_length() * SNAP, self.tol)
    }

    /// 道の終わりの点：長さのある最後の区間の終わり。長さ 0 の道なら、最後の移動の点（点のない道は None）。
    pub(crate) fn last_point(&self) -> Option<Point> {
        self.end
    }

    /// 長さから点を引く口。覚えを 1 度だけ確保する。
    pub(crate) fn cursor(&self) -> Result<LenCursor<'_, 'a, 'b>, Error> {
        let most = usize::try_from(self.most).unwrap_or(usize::MAX);
        Ok(LenCursor { table: self, sums: MVec::with_capacity(self.rows.budget(), most)?, open: None })
    }

    /// `queries` 個の長さを、1 つの [`LenCursor`] で昇順か降順に引く手間と確保の上限。行き来する並びでは、昇順か降順の続きごとの
    /// 上限の和まで（戻るときに通る区間も、もう 1 度ずつ分け直す）。
    pub(crate) fn queries_cost(&self, queries: u64) -> (u64, u64) {
        cost::arclen_queries(queries, self.rows.len() as u64, self.curves, self.pieces, self.most)
    }

    /// 表の行の区間（写した座標）。
    fn row_seg(&self, row: &LenRow) -> PathSeg {
        let at = usize::try_from(row.to / KINDS).unwrap_or(usize::MAX);
        let p = |k: usize| point_no(self.path, at.saturating_add(k));
        let from = point_no(self.path, usize::try_from(row.from).unwrap_or(usize::MAX));
        let seg = match row.to % KINDS {
            LINE_TO => PathSeg::Line(from, p(0)),
            QUAD_TO => PathSeg::Quad(from, p(0), p(1)),
            CUBIC_TO => PathSeg::Cubic(from, p(0), p(1), p(2)),
            _ => {
                let i = at.saturating_mul(2);
                let c = self.path.coords.get(i..i.saturating_add(coords_of(ARC))).unwrap_or(&[]);
                PathSeg::ArcTo(from, ArcSeg::from_coords(c))
            }
        };
        transform_seg(&seg, &self.t)
    }

    /// 区間を分ける数（線は 1、曲線は 2〜[`MAX_PIECES`] の偶数）。
    fn pieces_for(&self, seg: &PathSeg) -> Result<u32, Error> {
        if let PathSeg::Line(..) = seg {
            return Ok(1);
        }
        self.rows.budget().spend(cost::ARCLEN_CURVE)?;
        // 届く距離を ∞ にすると、決まった箱の外に出ているとはみなさない。偶数に切り上げるのは、左右対称の曲線の真ん中（t = 1/2。尖った点が
        // ここに来やすい）を弦の境にするため
        let n = pieces_device(seg, self.tol, f64::INFINITY).min(MAX_PIECES);
        Ok(u32::try_from(n.saturating_add(n % 2)).unwrap_or(2))
    }
}

/// 引く口（[`Arclen::cursor`]）。直前に使った 1 区間の、弦ごとの和を覚える（値は、引く順にも覚えにも依らない）。
pub(crate) struct LenCursor<'t, 'a, 'b> {
    table: &'t Arclen<'a, 'b>,
    /// 覚えている区間の、頭から弦の終わりごとの長さ
    sums: MVec<'b, f64>,
    open: Option<OpenSeg>,
}

/// 覚えている区間。
#[derive(Clone, Copy)]
struct OpenSeg {
    /// 表の行の番号
    no: usize,
    seg: PathSeg,
    /// 分けた数
    n: u32,
    /// 区間の頭と終わりまでの長さ
    base: f64,
    end: f64,
}

impl LenCursor<'_, '_, '_> {
    /// 道の始めからの長さ `s` の点と向き。`s` が 0 から道の長さまでの外（NaN も。丸めの分 [`SNAP`] だけ外なら、端に寄せて受ける：Chrome も、
    /// 中点が端にちょうど来る字を描く）か、長さ 0 の道なら None。昇順か降順に呼べば、合計の手間は
    /// [`Arclen::queries_cost`] 以下（行き来しても値は同じで、前の区間に戻るたびに分け直す）。
    ///
    /// 道を裏返して（`side="right"`）引くときは、`全長 − s` で引いて向きを反す。境では裏返した道の後の区間、尖った点では (1, 0) を反した向きに
    /// なるが、Chrome 159 も同じ。
    pub(crate) fn spot_at(&mut self, s: f64) -> Result<Option<Spot>, Error> {
        let budget = self.sums.budget();
        budget.spend(cost::ARCLEN_QUERY)?;
        let total = self.table.path_length();
        let near = self.table.snap_width();
        if !(s >= -near && s <= total + near && total > 0.0) {
            return Ok(None);
        }
        // 終わりの外は、下で終わりの点になる
        let s = math::max(s, 0.0);
        // 境は前の区間のもの（道の始めだけは、最初の区間のもの）
        let open = match self.open {
            Some(o) if (o.base + near < s || o.no == 0) && s <= o.end + near => o,
            _ => self.open_at(s, near)?,
        };
        budget.spend(cost::search(u64::from(open.n)))?;
        let sums = self.sums.as_slice();
        // 終わりが s に届く、長さのある最初の弦（区間の終わりの少し外なら、どれも届かず、下で終わりの点になる）。頭は s より前か道の始めなので、
        // lo < hi
        let fine = near * SNAP_CHORD;
        let i = lower_bound(sums, |&c| c <= 0.0 || open.base + c + fine < s);
        let sum = |k: usize| sums.get(k).copied().unwrap_or(0.0);
        let lo = open.base + i.checked_sub(1).map_or(0.0, sum);
        let hi = open.base + sum(i);
        // 区間と弦の終わりは、割合を足さずに、ちょうどの t にする（終わりの点は書いたとおりになり、尖った点の導関数は 0 になる）
        let u = if s > lo && open.end - s <= near {
            1.0
        } else if s > lo && hi - s <= fine {
            (i as f64 + 1.0) / f64::from(open.n)
        } else {
            // 割合は 1 以下で、足して割った丸めも 1 を越えない
            (i as f64 + (s - lo) / (hi - lo)) / f64::from(open.n)
        };
        let last = u >= 1.0 || hi >= open.end;
        let dir = heading(&open.seg, u, lo <= open.base, last).unwrap_or(Point::new(1.0, 0.0));
        Ok(Some(Spot { point: at_part(&open.seg, u), dir }))
    }

    /// 長さ `s`（0 〜 道の長さ）のある区間（終わりが `s` に届く最初の行）を分け直して覚える。
    fn open_at(&mut self, s: f64, near: f64) -> Result<OpenSeg, Error> {
        let budget = self.sums.budget();
        let rows = self.table.rows.as_slice();
        budget.spend(cost::search(rows.len() as u64).saturating_add(cost::ARCLEN_SEGMENT))?;
        let no = lower_bound(rows, |r| r.end + near < s);
        let row = rows.get(no).copied().unwrap_or(LenRow { end: 0.0, from: 0, to: 0 });
        let base = no.checked_sub(1).and_then(|k| rows.get(k)).map_or(0.0, |r| r.end);
        let seg = self.table.row_seg(&row);
        let n = self.table.pieces_for(&seg)?;
        self.open = None;
        self.sums.clear();
        let sums = &mut self.sums;
        chord_sums(&seg, n, budget, |c| sums.push(c))?;
        let open = OpenSeg { no, seg, n, base, end: row.end };
        self.open = Some(open);
        Ok(open)
    }
}

/// 座標の並びの `no` 番目の点（足りなければ 0）。
fn point_no(path: PathRef<'_>, no: usize) -> Point {
    let i = no.saturating_mul(2);
    let c = |k: usize| path.coords.get(k).copied().unwrap_or(0.0);
    Point::new(c(i), c(i.saturating_add(1)))
}

/// 点の番号を表に入れる形に（u32 に入らなければ、大きすぎる）。
fn point_index(budget: &Budget<'_>, no: usize) -> Result<u32, Error> {
    u32::try_from(no).map_err(|_| budget.too_large())
}

/// 点が [`FAR`] の内か（NaN は偽）。
fn far_ok(p: Point) -> bool {
    p.x.abs() <= FAR && p.y.abs() <= FAR
}

/// 区間の点がどれも測れる大きさか。弧は、始めの点からの差（どの点でも「行列の成分 × 掃く角」以下）で見る：中心と半径は、ほとんど
/// まっすぐな弧ではいくらでも遠く、大きくなる。
fn within_reach(seg: &PathSeg) -> bool {
    match *seg {
        PathSeg::Move(p) => far_ok(p),
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => far_ok(a) && far_ok(b),
        PathSeg::Quad(a, b, c) => far_ok(a) && far_ok(b) && far_ok(c),
        PathSeg::Cubic(a, b, c, d) => far_ok(a) && far_ok(b) && far_ok(c) && far_ok(d),
        PathSeg::ArcTo(p, a) => {
            far_ok(p)
                && far_ok(a.end)
                && (a.theta1 + a.dtheta).is_finite()
                && a.m.iter().all(|v| (v * a.dtheta).abs() <= FAR)
        }
    }
}

/// 区間の始めの点。
fn first_point(seg: &PathSeg) -> Point {
    match *seg {
        PathSeg::Move(p)
        | PathSeg::Line(p, _)
        | PathSeg::Quad(p, ..)
        | PathSeg::Cubic(p, ..)
        | PathSeg::ArcTo(p, _)
        | PathSeg::Close(p, _) => p,
    }
}

/// 区間の `u`（0〜1。線は長さの割合、曲線は t、弧は掃く角の割合）の点。1 なら書いたとおりの終わりの点。
fn at_part(seg: &PathSeg, u: f64) -> Point {
    if u >= 1.0 {
        return end_point(seg);
    }
    match *seg {
        PathSeg::Move(p) => p,
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => Point::new(a.x + (b.x - a.x) * u, a.y + (b.y - a.y) * u),
        PathSeg::Quad(a, b, c) => quad_at(a, b, c, u),
        PathSeg::Cubic(a, b, c, d) => cubic_at(a, b, c, d, u),
        PathSeg::ArcTo(from, a) => a.at_offset(from, a.dtheta * u),
    }
}

/// 区間を `n` 個の弦に分け、頭から弦の終わりごとの長さの和を順に `out` に渡して、全体の長さを返す。`n` は [`MAX_PIECES`] までなので、手間は
/// 1 度に前払いする（`CANCEL_INTERVAL` 未満）。
fn chord_sums(
    seg: &PathSeg,
    n: u32,
    budget: &Budget<'_>,
    mut out: impl FnMut(f64) -> Result<(), Error>,
) -> Result<f64, Error> {
    if n > 1 {
        budget.spend(u64::from(n).saturating_mul(cost::ARCLEN_POINT))?;
    }
    let nf = f64::from(n);
    let mut from = first_point(seg);
    let mut sum = 0.0;
    for i in 1..=n {
        let p = at_part(seg, f64::from(i) / nf);
        sum += math::hypot(p.x - from.x, p.y - from.y);
        out(sum)?;
        from = p;
    }
    Ok(sum)
}

/// 区間の `u` での進む向き。導関数が 0 とみなせる（[`NOISE`]・[`NOISE_ARC`]）所は、制御点が端の点に重なる端の弦の中
/// （`first` は始め、`last` は終わり）ならその端の極限の向き（端の点と違う、最も近い制御点との向き。つぶれた弧は 2 階の導関数の向き）、ほかは None。
fn heading(seg: &PathSeg, u: f64, first: bool, last: bool) -> Option<Point> {
    let v = 1.0 - u;
    let d = |a: Point, b: Point| Point::new(b.x - a.x, b.y - a.y);
    let zero = Point::new(0.0, 0.0);
    // 導関数（向きだけが要る）・大きさの物差し・始めと終わりの極限の向きの候補（近い制御点から。頭は、端の点の隣）
    let (tan, pts, heads, tails) = match *seg {
        PathSeg::Move(_) => return None,
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => return unit_dir(d(a, b)),
        PathSeg::Quad(a, b, c) => {
            let (p, q) = (d(a, b), d(b, c));
            let tan = Point::new(v * p.x + u * q.x, v * p.y + u * q.y);
            (tan, [a, b, c, c], [p, d(a, c), zero], [q, d(a, c), zero])
        }
        PathSeg::Cubic(a, b, c, e) => {
            let (p, q, r) = (d(a, b), d(b, c), d(c, e));
            let (i, j, k) = (v * v, 2.0 * v * u, u * u);
            let tan = Point::new(i * p.x + j * q.x + k * r.x, i * p.y + j * q.y + k * r.y);
            (tan, [a, b, c, e], [p, d(a, c), d(a, e)], [r, d(b, e), d(a, e)])
        }
        PathSeg::ArcTo(_, a) => {
            // 行列は、ほとんどまっすぐな弧では f64 の端に近い大きさにもなるので、成分の最大で割ってから掛ける
            let m = a.m.iter().fold(0.0, |m, v| math::max(m, v.abs()));
            let [m0, m1, m2, m3] = a.m.map(|v| v / m);
            let th = a.theta1 + a.dtheta * u;
            let (sn, cs) = (math::sin(th), math::cos(th));
            let sign = if a.dtheta < 0.0 { -1.0 } else { 1.0 };
            let tan = Point::new(sign * (m1 * cs - m0 * sn), sign * (m3 * cs - m2 * sn));
            let turn = Point::new(-(m0 * cs + m1 * sn), -(m2 * cs + m3 * sn));
            (tan, [Point::new(1.0, 1.0); 4], [zero, turn, zero], [zero, d(turn, zero), zero])
        }
    };
    let most = |p: Point| math::max(p.x.abs(), p.y.abs());
    let noise = if let PathSeg::ArcTo(_, a) = seg { NOISE_ARC * math::min(a.dtheta.abs(), 1.0) } else { NOISE };
    let least = pts.iter().fold(0.0, |m, p| math::max(m, most(*p))) * noise;
    let clear = |p: &Point| most(*p) > least;
    if clear(&tan) {
        return unit_dir(tan);
    }
    let end = |[near, rest @ ..]: [Point; 3]| if clear(&near) { None } else { rest.into_iter().find(clear) };
    let limit = if first { end(heads) } else { None };
    limit.or(if last { end(tails) } else { None }).and_then(unit_dir)
}

/// 単位の長さの向き（0 なら None）。成分の大きさの最大で割ってから長さを求める（非正規化数でも単位の長さになる）。
fn unit_dir(p: Point) -> Option<Point> {
    let m = math::max(p.x.abs(), p.y.abs());
    if !(m > 0.0 && m.is_finite()) {
        return None;
    }
    let (x, y) = (p.x / m, p.y / m);
    let l = math::hypot(x, y);
    Some(Point::new(x / l, y / l))
}

#[cfg(test)]
mod tests;
