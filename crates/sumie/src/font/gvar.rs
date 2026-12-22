//! 点の差分（`gvar`。OpenType の仕様）：可変の座標での、字形の点・複合の部品の位置・仮の点の動きを、点の並びに足す
//! （[`super::outline::Vary`]）。
//!
//! - 差分の組ごとに、座標から重み（16.16。[`super::varstore`] と同じ三角）を求め、差分に掛けて 16.16 の整数で足す。足し終えて
//!   から 1 度だけ点に足し、丸めない（CoreText は、複合の字形の点とずらしと原点を整数に丸める。差は 2/1000 em の内）
//! - 横の差分の全部のあとに縦の差分の全部が並ぶ、1 本の並びとして読む（仕様の文のとおり。塊が横と縦の境をまたいでもよい）
//! - 単純な字形で、組が一部の点だけを動かすときは、触れていない点の差分を、輪郭ごとに両隣の触れた点から補う（元の位置で、横と
//!   縦を別々に）。複合の字形の部品と仮の点は補わない
//! - 表が壊れている字形（途中で切れた・ない組を指す・決まりのない差分の形）は、差分の全部を 0 とみなす（途中までは足さない）。
//!   組か差分の数が頭打ちを超えた字形は [`State::TooComplex`]

use super::basic::Face;
use super::bytes::{Records, cut, i8_at, i16_at, tail, u16_at, u32_at};
use super::outline::{State, Vary};
use super::sfnt::Table;
use super::varstore::{axis_scalar, times};
use super::{Coord, GlyphId};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Point;
use crate::mem::{MVec, Plain};

/// 1 度に読む字形（部品のくり返しも合わせて）の、組の数と差分の数の頭打ち（版に入る定数）。組は、重みが 0 のものも数える。
///
/// 差分の数は、次の 2 つの和。どちらも、読む前に足す（途中で壊れていても、読んだ分は減らない）。
/// - 読む点の番号の並びごとに、書いてある番号の数。共有の並びは字形を読むたびに 1 度、組の並びは重みが 0 でない組ごと
/// - 重みが 0 でない組ごとに、字形の点の数（仮の点 4 つを含む）・輪郭の数・番号の並びの点の数（並びがなければ 0）
pub(crate) const MAX_TUPLES: usize = 1 << 12;
pub(crate) const MAX_DELTAS: usize = 1 << 20;

/// 16.16 の 1。
const ONE: i64 = 1 << 16;

// 字形の頭の旗と、組の旗
const SHARED_POINTS: u16 = 0x8000;
const COUNT: u16 = 0x0fff;
const OWN_PEAK: u16 = 0x8000;
const MIDDLE: u16 = 0x4000;
const OWN_POINTS: u16 = 0x2000;
const SHARED_PEAK: u16 = 0x0fff;

/// 書体の `gvar`。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gvar<'a> {
    axes: usize,
    /// 頂点の並び（1 つは軸ごとの F2DOT14）
    peaks: Records<'a>,
    /// 字形ごとのデータの始まりの並び（最後の 1 つは終わり）と、その 1 つが 4 バイトか
    offsets: Records<'a>,
    long: bool,
    data: &'a [u8],
}

impl<'a> Gvar<'a> {
    /// 表の頭。形が 1 でない・軸の数が `fvar`（`axes`）と違う・短いなら `None`。
    pub(crate) fn open(face: Face<'a>, axes: usize) -> Option<Gvar<'a>> {
        let d = face.table(Table::Gvar)?;
        let word = |at| u16_at(d, at).map(usize::from);
        let far = |at| u32_at(d, at).and_then(|v| usize::try_from(v).ok());
        if word(0)? != 1 || word(4)? != axes {
            return None;
        }
        let long = word(14)? & 1 != 0;
        Some(Gvar {
            axes,
            peaks: Records::new(d, far(8)?, word(6)?, axes.saturating_mul(2)),
            offsets: Records::new(d, 20, word(12)?.saturating_add(1), if long { 4 } else { 2 }),
            long,
            data: tail(d, far(16)?)?,
        })
    }

    /// 字形 `g` のデータ（差分のない字形は空）。
    fn glyph(&self, g: GlyphId) -> Option<&'a [u8]> {
        let at = |k: usize| {
            let r = self.offsets.get(k)?;
            let v = if self.long { u32_at(r, 0)? } else { u32::from(u16_at(r, 0)?).checked_mul(2)? };
            usize::try_from(v).ok()
        };
        let k = usize::from(g.0);
        let start = at(k)?;
        cut(self.data, start, at(k.checked_add(1)?)?.checked_sub(start)?)
    }

    /// 組の重み（16.16）。`middle` は、書いてあるときの始まりと終わりの並び（なければ 0 から頂点まで）。
    fn scalar(&self, coords: &[Coord], peak: &[u8], middle: Option<(&[u8], &[u8])>) -> i64 {
        let mut s = ONE;
        for a in 0..self.axes {
            let at = |d: &[u8]| i16_at(d, a.saturating_mul(2)).unwrap_or(0);
            let p = at(peak);
            let (start, end) = middle.map_or((p.min(0), p.max(0)), |(start, end)| (at(start), at(end)));
            s = times(s, axis_scalar(coords.get(a).map_or(0, |c| c.0), start, p, end));
        }
        s
    }
}

/// 点 1 つの差分（16.16）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Move {
    x: i64,
    y: i64,
}
impl Plain for Move {}

/// 1 つの組の、点 1 つの差分（16.16。重みを掛ける前）と、組が触れた点か。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Touch {
    by: Move,
    touched: bool,
}
impl Plain for Touch {}

/// 差分を足す作業の置き場（字形と書体をまたいで使い回す）。
pub(crate) struct Room<'b> {
    /// 点ごとの、差分の和
    total: MVec<'b, Move>,
    /// 1 つの組の、点ごとの差分
    steps: MVec<'b, Touch>,
    /// 組どうしで共有する点の番号と、組ごとの点の番号
    shared: MVec<'b, u16>,
    own: MVec<'b, u16>,
}

impl<'b> Room<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Room<'b> {
        Room { total: MVec::new(budget), steps: MVec::new(budget), shared: MVec::new(budget), own: MVec::new(budget) }
    }
}

/// 1 つの字形を読む間、差分を足す口（字形ごとに作り直す：頭打ちまでの残りを持つ）。
pub(crate) struct Deltas<'r, 'a, 'b> {
    /// `None` は差分なし（既定の実体・`gvar` のない書体）
    gvar: Option<Gvar<'a>>,
    coords: &'r [Coord],
    room: &'r mut Room<'b>,
    tuples: usize,
    deltas: usize,
}

/// 組を読むのをやめる理由。
enum Stop {
    Broken,
    TooComplex,
    Error(Error),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Stop {
        Stop::Error(e)
    }
}

/// 組が触れる点。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Points {
    All,
    Listed,
}

impl<'r, 'a, 'b> Deltas<'r, 'a, 'b> {
    pub(crate) fn new(gvar: Option<Gvar<'a>>, coords: &'r [Coord], room: &'r mut Room<'b>) -> Deltas<'r, 'a, 'b> {
        Deltas { gvar, coords, room, tuples: 0, deltas: 0 }
    }

    /// 字形のデータ `d` の、全部の組の差分を `room.total` に足し合わせる。
    fn sum(
        &mut self,
        budget: &Budget<'_>,
        gvar: &Gvar<'a>,
        d: &[u8],
        points: &[Point],
        contours: &[u32],
    ) -> Result<(), Stop> {
        self.room.total.clear();
        self.room.total.resize_to(points.len(), Move::default())?;
        let (count, from) = (u16_at(d, 0).ok_or(Stop::Broken)?, u16_at(d, 2).ok_or(Stop::Broken)?);
        // 点の番号と差分は、組の頭の並びの後ろにまとまっている
        let body = tail(d, usize::from(from)).ok_or(Stop::Broken)?;
        let (mut head, mut at) = (4usize, 0usize);
        let shared = if count & SHARED_POINTS != 0 {
            read_points(budget, body, &mut at, &mut self.deltas, &mut self.room.shared)?
        } else {
            Points::All
        };
        let size = gvar.axes.saturating_mul(2);
        for _ in 0..count & COUNT {
            budget.spend(cost::VAR_AXIS.saturating_mul((gvar.axes as u64).saturating_add(1)))?;
            self.tuples = self.tuples.saturating_add(1);
            if self.tuples > MAX_TUPLES {
                return Err(Stop::TooComplex);
            }
            let mut take = |n: usize| {
                let r = cut(d, head, n).ok_or(Stop::Broken);
                head = head.saturating_add(n);
                r
            };
            let start = take(4)?;
            let (len, flags) = (u16_at(start, 0).unwrap_or(0), u16_at(start, 2).unwrap_or(0));
            let peak = if flags & OWN_PEAK != 0 {
                take(size)?
            } else {
                gvar.peaks.get(usize::from(flags & SHARED_PEAK)).ok_or(Stop::Broken)?
            };
            let middle = if flags & MIDDLE != 0 { Some((take(size)?, take(size)?)) } else { None };
            let data = cut(body, at, usize::from(len)).ok_or(Stop::Broken)?;
            at = at.saturating_add(data.len());
            let scalar = gvar.scalar(self.coords, peak, middle);
            if scalar != 0 {
                let own = flags & OWN_POINTS != 0;
                self.tuple(budget, data, (own, shared), scalar, points, contours)?;
            }
        }
        Ok(())
    }

    /// 1 つの組（`d` は点の番号と差分）を、重み `scalar` を掛けて `room.total` に足す。
    fn tuple(
        &mut self,
        budget: &Budget<'_>,
        d: &[u8],
        (own, shared): (bool, Points),
        scalar: i64,
        points: &[Point],
        contours: &[u32],
    ) -> Result<(), Stop> {
        let room = &mut *self.room;
        let mut at = 0usize;
        let which = if own { read_points(budget, d, &mut at, &mut self.deltas, &mut room.own)? } else { shared };
        let list = if own { room.own.as_slice() } else { room.shared.as_slice() };
        let listed = if which == Points::Listed { list.len() } else { 0 };
        self.deltas = self.deltas.saturating_add(points.len()).saturating_add(contours.len()).saturating_add(listed);
        if self.deltas > MAX_DELTAS {
            return Err(Stop::TooComplex);
        }
        let mut values = Values { d, at, left: 0, kind: 0 };
        // 横の差分の全部のあとに、縦の差分の全部が並ぶ
        let axes: [fn(&mut Move) -> &mut i64; 2] = [|m| &mut m.x, |m| &mut m.y];
        if which == Points::All {
            for axis in axes {
                for total in room.total.as_mut_slice() {
                    budget.spend(cost::VAR_DELTA)?;
                    let v = values.next().ok_or(Stop::Broken)?;
                    let sum = axis(total);
                    *sum = sum.saturating_add(i64::from(v).saturating_mul(scalar));
                }
            }
            return Ok(());
        }
        room.steps.clear();
        room.steps.resize_to(points.len(), Touch::default())?;
        for axis in axes {
            for &k in list {
                budget.spend(cost::VAR_DELTA)?;
                let v = i64::from(values.next().ok_or(Stop::Broken)?).saturating_mul(ONE);
                // 同じ点が 2 度出れば、差分を足し合わせる。ない点の差分は読み飛ばす
                if let Some(step) = room.steps.get_mut(usize::from(k)) {
                    step.touched = true;
                    let sum = axis(&mut step.by);
                    *sum = sum.saturating_add(v);
                }
            }
        }
        let mut end = 0usize;
        for &n in contours {
            budget.spend(cost::OP_STEP)?;
            let start = end;
            end = start.saturating_add(usize::try_from(n).unwrap_or(usize::MAX));
            if let (Some(p), Some(s)) = (points.get(start..end), room.steps.as_mut_slice().get_mut(start..end)) {
                infer(budget, p, s)?;
            }
        }
        for (total, step) in room.total.as_mut_slice().iter_mut().zip(room.steps.as_slice()) {
            budget.spend(cost::VAR_DELTA)?;
            total.x = total.x.saturating_add(times(step.by.x, scalar));
            total.y = total.y.saturating_add(times(step.by.y, scalar));
        }
        Ok(())
    }
}

impl Vary for Deltas<'_, '_, '_> {
    fn vary(
        &mut self,
        budget: &Budget<'_>,
        g: GlyphId,
        points: &mut [Point],
        contours: &[u32],
    ) -> Result<State, Error> {
        let Some(gvar) = self.gvar else { return Ok(State::Read) };
        budget.spend(cost::OP_STEP)?;
        let Some(d) = gvar.glyph(g).filter(|d| !d.is_empty()) else { return Ok(State::Read) };
        match self.sum(budget, &gvar, d, points, contours) {
            Ok(()) => {}
            Err(Stop::Broken) => return Ok(State::Read),
            Err(Stop::TooComplex) => return Ok(State::TooComplex),
            Err(Stop::Error(e)) => return Err(e),
        }
        for (p, by) in points.iter_mut().zip(self.room.total.as_slice()) {
            budget.spend(cost::VAR_DELTA)?;
            p.x += by.x as f64 / ONE as f64;
            p.y += by.y as f64 / ONE as f64;
        }
        Ok(State::Read)
    }
}

/// 詰めた点の番号を `at` から `out` に読む（前の中身は消す）。番号は前の番号からの差で書いてある。書いてある数を、先に `deltas` へ足す。
fn read_points(
    budget: &Budget<'_>,
    d: &[u8],
    at: &mut usize,
    deltas: &mut usize,
    out: &mut MVec<'_, u16>,
) -> Result<Points, Stop> {
    out.clear();
    let mut byte = || {
        let b = d.get(*at).copied().ok_or(Stop::Broken);
        *at = at.saturating_add(1);
        b.map(u16::from)
    };
    let first = byte()?;
    let count = match first {
        0 => return Ok(Points::All),
        // 上の 1 ビットが立てば、数は 2 バイト
        128.. => usize::from((first & 0x7f) << 8 | byte()?),
        n => usize::from(n),
    };
    *deltas = deltas.saturating_add(count);
    if *deltas > MAX_DELTAS {
        return Err(Stop::TooComplex);
    }
    let mut point = 0u16;
    while out.len() < count {
        let run = byte()?;
        for _ in 0..=run & 0x7f {
            budget.spend(cost::VAR_DELTA)?;
            let step = if run & 0x80 != 0 { byte()? << 8 | byte()? } else { byte()? };
            // 数より長い並びは壊れている。16 ビットを超える番号の点はない（仮の点を含めて 65,540 までだが、番号は 65,535 まで）
            point = point.checked_add(step).filter(|_| out.len() < count).ok_or(Stop::Broken)?;
            out.push(point)?;
        }
    }
    Ok(Points::Listed)
}

/// 詰めた差分の並び（横と縦は続けて読む：並びの切れ目が 2 つの境に来るとは限らない）。
struct Values<'a> {
    d: &'a [u8],
    at: usize,
    /// いまの並びの残りと、その旗
    left: u8,
    kind: u8,
}

impl Values<'_> {
    /// 次の差分。途中で切れているか、決まりのない形（両方の旗）なら `None`。
    fn next(&mut self) -> Option<i32> {
        if self.left == 0 {
            let head = *self.d.get(self.at)?;
            self.at = self.at.saturating_add(1);
            self.kind = head & 0xc0;
            self.left = (head & 0x3f).saturating_add(1);
        }
        self.left = self.left.saturating_sub(1);
        let (v, size) = match self.kind {
            0x80 => (0, 0),
            0x40 => (i32::from(i16_at(self.d, self.at)?), 2),
            0 => (i32::from(i8_at(self.d, self.at)?), 1),
            _ => return None,
        };
        self.at = self.at.saturating_add(size);
        Some(v)
    }
}

/// 1 つの輪郭の、触れていない点の差分を、触れた点から補う。
///
/// 前後（輪郭を回って）のいちばん近い触れた点 2 つから、横と縦を別々に決める。触れた点が 1 つなら、どの点もその差分になり、
/// 1 つもなければ動かない。
fn infer(budget: &Budget<'_>, points: &[Point], steps: &mut [Touch]) -> Result<(), Error> {
    let n = steps.len();
    let mut first = 0usize;
    while steps.get(first).is_some_and(|s| !s.touched) {
        budget.spend(cost::OP_STEP)?;
        first = first.saturating_add(1);
    }
    if first >= n {
        return Ok(());
    }
    let after = |k: usize| if k.saturating_add(1) >= n { 0 } else { k.saturating_add(1) };
    // 触れた点 `from` の次から、次の触れた点の手前までを補う（輪郭を 1 周する）
    let mut from = first;
    let mut left = n;
    while left > 0 {
        budget.spend(cost::OP_STEP)?;
        let mut to = after(from);
        let mut gap = 0usize;
        while steps.get(to).is_some_and(|s| !s.touched) {
            budget.spend(cost::OP_STEP)?;
            to = after(to);
            gap = gap.saturating_add(1);
        }
        let ends = (points.get(from), points.get(to), steps.get(from).copied(), steps.get(to).copied());
        let (Some(a), Some(b), Some(da), Some(db)) = ends else { break };
        let mut k = after(from);
        for _ in 0..gap {
            budget.spend(cost::VAR_DELTA.saturating_mul(2))?;
            if let (Some(p), Some(s)) = (points.get(k), steps.get_mut(k)) {
                s.by.x = between(p.x, (a.x, da.by.x), (b.x, db.by.x));
                s.by.y = between(p.y, (a.y, da.by.y), (b.y, db.by.y));
            }
            k = after(k);
        }
        left = left.saturating_sub(gap.saturating_add(1));
        from = to;
    }
    Ok(())
}

/// 位置 `t` の差分を、触れた点 2 つの（位置, 差分）から。間なら比で分け、外なら近い方の差分（位置は書体の単位の整数）。
fn between(t: f64, a: (f64, i64), b: (f64, i64)) -> i64 {
    let (low, high) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    if low.0 == high.0 {
        // 同じ位置で差分が違えば、動かさない（仕様の決め）
        return if low.1 == high.1 { low.1 } else { 0 };
    }
    if t <= low.0 {
        return low.1;
    }
    if t >= high.0 {
        return high.1;
    }
    // 点の間は 2³¹、差分は 2⁴⁷ に届く（同じ点の番号を何度も書いた字形）。積は 64 ビットに入らない
    let (part, whole) = (i128::from((t - low.0) as i64), i128::from((high.0 - low.0) as i64));
    let by = i128::from(high.1).saturating_sub(i128::from(low.1));
    let share = by.saturating_mul(part).saturating_add(whole / 2).checked_div_euclid(whole).unwrap_or(0);
    low.1.saturating_add(i64::try_from(share).unwrap_or(0))
}

#[cfg(test)]
mod tests;
