//! 可変の座標（`fvar`・`avar`）と、座標で動く送り（`HVAR`・`gvar`）・高さ（`MVAR`）。
//!
//! - 書体の指定から軸の値を作り（[`super::axes`]）、正規化して `avar` を通し、F2DOT14 の座標にする。計算は 16.16 の整数で、
//!   割り算は四捨五入、最後だけ「2 を足して右へ 2 つずらす」（OpenType の仕様）
//! - 同じ書体の同じ座標の組には同じ番号（[`CoordsNo`]）を付ける。全部の軸が既定なら 0。文書に 1 つの [`Variations`] が持ち、輪郭の鍵
//!   （[`super::OutlineKey`]）はこの番号で足りる
//! - 送りは `HVAR`。ない書体（macOS では Skia と ThonburiUI）は、`gvar` が仮の点を動かす量から出す（字形そのものの仮の点だけを使い、
//!   USE_MY_METRICS の部品は見ない。この 2 書体に、その旗の部品はない）。書体の単位の整数に丸め、負にはしない
//! - 上と下の高さは `MVAR` の `hasc`・`hdsc`（仕様は `OS/2` の値の差分とだけ言うが、`hhea` の高さにも足す。CoreText と同じ）、x の高さと
//!   大文字の高さは `xhgt`・`cpht`（`OS/2` に書いていない高さには足さず、書いていないままにする）
//! - `avar` は版 1 だけを読む（版 2 は、ないものとして扱う。macOS の書体に実例はない）。頭の壊れた表は、ないものとして扱う。途中で
//!   切れた `avar` は読めた軸だけ写し、`HVAR`・`MVAR` の中の壊れた所は差分 0 とみる

use super::axes;
use super::basic::Face;
use super::bytes::{Records, i16_at, offset16_at, offset32_at, tail, u16_at, u32_at};
use super::gvar::{Deltas, Gvar, Room};
use super::metrics::{AxisRange, Fvar};
use super::outline::{Outlines, Scratch, State, Vary};
use super::sfnt::Table;
use super::spec::FontSpec;
use super::varstore::{IndexMap, VarStore, round_delta};
use super::{Coord, CoordsNo, FaceNo, GlyphId};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Point;
use crate::mem::{MVec, Plain};

/// 16.16 の 1。
const ONE: i32 = 1 << 16;

/// 座標で動く高さ（書体の単位）。壊れた書体では i32 のどの値にもなる（端で止める）ので、使う側は飽和する演算で足す。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FaceHeights {
    /// 上の高さと下の高さ（下は下向きに正。差分のために負にもなりうる）
    pub(crate) ascent: i32,
    pub(crate) descent: i32,
    /// x の高さと大文字の高さ（0 は書いていない。負にはならない）
    pub(crate) x_height: i32,
    pub(crate) cap_height: i32,
}
impl Plain for FaceHeights {}

impl FaceHeights {
    /// 既定の実体の高さ。
    fn of(face: Face<'_>) -> FaceHeights {
        let m = &face.record().metrics;
        let (x_height, cap_height) = (m.x_height.into(), m.cap_height.into());
        FaceHeights { ascent: m.ascent, descent: m.descent, x_height, cap_height }
    }
}

/// 番号を付けた座標の組 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Set {
    face: FaceNo,
    /// 座標の並びの中の始まりと数
    at: u32,
    axes: u32,
    /// `HVAR` の領域の重みの並びの中の始まりと数
    scalars_at: u32,
    scalars: u32,
    heights: FaceHeights,
}
impl Plain for Set {}

/// 番号を引く木の分かれ目：鍵の `word` 番目の語の `mask` のビットで分かれる。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Fork {
    word: u32,
    mask: u32,
    /// ビットが 0・1 のときの行き先（[`LEAF`] の印が立てば、組の番号）
    next: [u32; 2],
}
impl Plain for Fork {}

/// 行き先が組である印。
const LEAF: u32 = 1 << 31;

/// 文書で使う可変の座標の組。
///
/// どの口も、誤り（中止・上限）を返したら、呼び手は文書ごとやめ、そのあとは使わない。
pub(crate) struct Variations<'b> {
    budget: &'b Budget<'b>,
    coords: MVec<'b, Coord>,
    scalars: MVec<'b, i32>,
    /// 番号 1 からの組
    sets: MVec<'b, Set>,
    forks: MVec<'b, Fork>,
    /// 木の根（組が 1 つもなければ使わない）
    root: u32,
    /// 作業の置き場：軸の値・いま作っている座標・`gvar` の差分・送りを `gvar` から出すときの読み
    values: MVec<'b, i32>,
    now: MVec<'b, Coord>,
    room: Room<'b>,
    scratch: Scratch<'b>,
    verbs: MVec<'b, u8>,
    path: MVec<'b, f64>,
}

impl<'b> Variations<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Variations<'b> {
        Variations {
            budget,
            coords: MVec::new(budget),
            scalars: MVec::new(budget),
            sets: MVec::new(budget),
            forks: MVec::new(budget),
            root: LEAF,
            values: MVec::new(budget),
            now: MVec::new(budget),
            room: Room::new(budget),
            scratch: Scratch::new(budget),
            verbs: MVec::new(budget),
            path: MVec::new(budget),
        }
    }

    /// 書体 `no`（`face`）を、指定 `spec` で描くときの座標の組の番号。`substitute` は、代わりの書体として選んだ書体か
    /// （[`super::fallback::Pick::substitute`]。名前つきの実体の値にする。[`super::axes`]）。
    ///
    /// 番号は覚えるが、答えは覚えない：同じ指定でも、呼ぶたびに `fvar`・`avar`・`name` を読んで払う（`avar` の組の数に比例する）。
    /// 字ごとでなく、書体と指定の組ごとに 1 度だけ呼ぶ。
    pub(crate) fn locate(
        &mut self,
        no: FaceNo,
        face: Face<'_>,
        spec: &FontSpec<'_>,
        substitute: bool,
    ) -> Result<CoordsNo, Error> {
        self.budget.spend(cost::OP_STEP)?;
        let Some(fvar) = face.table(Table::Fvar).and_then(Fvar::read) else { return Ok(CoordsNo(0)) };
        axes::values(self.budget, face, &fvar, (spec, substitute), &mut self.values)?;
        normalize(self.budget, face, &fvar, self.values.as_slice(), &mut self.now)?;
        self.intern(no, face)
    }

    /// いま作っている座標（`now`）の番号。初めて見た組なら、重みと高さを求めて足す。
    fn intern(&mut self, face_no: FaceNo, face: Face<'_>) -> Result<CoordsNo, Error> {
        let budget = self.budget;
        self.budget.spend(cost::OP_STEP)?;
        if self.now.as_slice().iter().all(|c| c.0 == 0) {
            return Ok(CoordsNo(0));
        }
        let new = u32::try_from(self.sets.len()).ok().filter(|&n| n < LEAF).ok_or_else(|| budget.too_large())?;
        let key = Key { face: face_no, coords: self.now.as_slice() };
        // たどって着いた組と違えば、違いの場所。同じなら、その番号
        let mut fork = None;
        if let Some((near, known)) = self.nearest(&key)? {
            fork = known.first_difference(budget, &key)?;
            if fork.is_none() {
                return Ok(CoordsNo(near.saturating_add(1)));
            }
        }
        let place = |n: usize| u32::try_from(n).map_err(|_| budget.too_large());
        let scalars_at = place(self.scalars.len())?;
        if let Some(store) = face.table(Table::Hvar).and_then(hvar_store) {
            let scalars = store.scalars(budget, key.coords)?;
            self.scalars.append_slice(scalars.as_slice())?;
        }
        let set = Set {
            face: face_no,
            at: place(self.coords.len())?,
            axes: place(key.coords.len())?,
            scalars_at,
            scalars: place(self.scalars.len())?.saturating_sub(scalars_at),
            heights: heights(budget, face, key.coords)?,
        };
        // 組は、木につなぐ前に足す（誤りで止まっても、木がない組を指さない）
        self.coords.append_slice(self.now.as_slice())?;
        self.sets.push(set)?;
        match fork {
            None => self.root = new | LEAF,
            Some((word, mask)) => {
                // 根からの道の、違うビットより手前の分かれ目の次に、新しい分かれ目を挟む
                let (mut at, mut before) = (self.root, None);
                while let Some(f) = self.fork(at)
                    && (f.word < word || f.word == word && f.mask > mask)
                {
                    budget.spend(cost::SEARCH_STEP)?;
                    before = Some(at);
                    at = f.follow(&key);
                }
                let place = u32::try_from(self.forks.len()).map_err(|_| budget.too_large())?;
                let next = if key.word(word) & mask == 0 { [new | LEAF, at] } else { [at, new | LEAF] };
                self.forks.push(Fork { word, mask, next })?;
                let slot = before.and_then(|b| usize::try_from(b).ok()).and_then(|b| self.forks.get_mut(b));
                match slot {
                    Some(f) => {
                        let side = usize::from(key.word(f.word) & f.mask != 0);
                        if let Some(to) = f.next.get_mut(side) {
                            *to = place;
                        }
                    }
                    None => self.root = place,
                }
            }
        }
        Ok(CoordsNo(new.saturating_add(1)))
    }

    fn fork(&self, at: u32) -> Option<&Fork> {
        usize::try_from(at).ok().and_then(|k| self.forks.get(k))
    }

    /// 木をたどって着く組の番号（0 から）と、その鍵（`key` と同じ組があれば、それに着く）。組が 1 つもなければ `None`。
    fn nearest(&self, key: &Key<'_>) -> Result<Option<(u32, Key<'_>)>, Error> {
        let mut at = self.root;
        while let Some(f) = self.fork(at) {
            self.budget.spend(cost::SEARCH_STEP)?;
            at = f.follow(key);
        }
        let near = at ^ LEAF;
        let set = usize::try_from(near).ok().and_then(|k| self.sets.get(k));
        Ok(set.map(|s| (near, Key { face: s.face, coords: piece(self.coords.as_slice(), s.at, s.axes) })))
    }

    fn set(&self, no: CoordsNo) -> Option<&Set> {
        self.sets.get(usize::try_from(no.0.checked_sub(1)?).ok()?)
    }

    /// 組の座標（軸の順。既定の実体は空：足りない軸は 0 とみなす）。
    pub(crate) fn coords(&self, no: CoordsNo) -> &[Coord] {
        self.set(no).map_or(&[], |s| piece(self.coords.as_slice(), s.at, s.axes))
    }

    /// 書体の高さ。
    pub(crate) fn heights(&self, face: Face<'_>, no: CoordsNo) -> FaceHeights {
        self.set(no).map_or_else(|| FaceHeights::of(face), |s| s.heights)
    }

    /// 字形 1 つの輪郭を読むときに渡す、差分を足す口（1 度の `Outlines::draw` ごとに作る）。
    pub(crate) fn deltas<'r, 'a>(&'r mut self, face: Face<'a>, no: CoordsNo) -> Deltas<'r, 'a, 'b> {
        let set = no.0.checked_sub(1).and_then(|k| self.sets.get(usize::try_from(k).ok()?));
        let coords = set.map_or(&[][..], |s| piece(self.coords.as_slice(), s.at, s.axes));
        let gvar = if coords.is_empty() { None } else { Gvar::open(face, coords.len()) };
        Deltas::new(gvar, coords, &mut self.room)
    }

    /// 字形の横書きの送り（書体の単位の整数。0〜`i32::MAX`）。字形の番号が外か、送りの表がなければ `None`。
    pub(crate) fn glyph_advance(&mut self, face: Face<'_>, no: CoordsNo, g: GlyphId) -> Result<Option<i32>, Error> {
        let budget = self.budget;
        budget.spend(cost::OP_STEP)?;
        let Some(advance) = face.advance(g).map(i32::from) else { return Ok(None) };
        let Some(set) = self.set(no).copied() else { return Ok(Some(advance)) };
        let delta = match face.table(Table::Hvar).and_then(|d| Some((d, hvar_store(d)?))) {
            Some((d, store)) => {
                let k = usize::from(g.0);
                // 写しがなければ、字形の番号がそのまま行の番号
                let (outer, inner) = match offset32_at(d, 8).and_then(|at| IndexMap::read(tail(d, at)?)) {
                    Some(map) => map.get(k).unwrap_or((u16::MAX, u16::MAX)),
                    None => (0, g.0),
                };
                store.delta(budget, outer, inner, piece(self.scalars.as_slice(), set.scalars_at, set.scalars))?
            }
            None => self.phantom_advance(face, no, g)?,
        };
        Ok(Some(advance.saturating_add(round_delta(delta)).max(0)))
    }

    /// `gvar` が、字形の送りを動かす量（16.16）。
    fn phantom_advance(&mut self, face: Face<'_>, no: CoordsNo, g: GlyphId) -> Result<i64, Error> {
        let budget = self.budget;
        if face.table(Table::Gvar).is_none() {
            return Ok(0);
        }
        let Some(outlines @ Outlines::Glyf(_)) = Outlines::open(budget, face)? else { return Ok(0) };
        // 借りる先を分けるために、作業の置き場を持ち出して、終わったら戻す
        let mut scratch = core::mem::replace(&mut self.scratch, Scratch::new(budget));
        let mut verbs = core::mem::replace(&mut self.verbs, MVec::new(budget));
        let mut path = core::mem::replace(&mut self.path, MVec::new(budget));
        let mut probe = Probe { deltas: self.deltas(face, no), moved: 0 };
        let drawn = outlines.draw(budget, &mut scratch, g, &mut probe, &mut verbs, &mut path);
        let moved = probe.moved;
        (self.scratch, self.verbs, self.path) = (scratch, verbs, path);
        drawn.map(|_| moved)
    }
}

/// 頼まれた字形の仮の点の動きだけを見て、読むのをやめる口。
struct Probe<'r, 'a, 'b> {
    deltas: Deltas<'r, 'a, 'b>,
    /// 送りの差分（16.16）
    moved: i64,
}

impl Vary for Probe<'_, '_, '_> {
    fn vary(
        &mut self,
        budget: &Budget<'_>,
        g: GlyphId,
        points: &mut [Point],
        contours: &[u32],
    ) -> Result<State, Error> {
        let width = |points: &[Point]| match points {
            [.., origin, end, _, _] => end.x - origin.x,
            _ => 0.0,
        };
        let before = width(points);
        if self.deltas.vary(budget, g, points, contours)? == State::Read {
            self.moved = ((width(points) - before) * f64::from(ONE)) as i64;
        }
        // 輪郭は要らないので、部品を読まずに終わる
        Ok(State::Broken)
    }
}

/// 並びの `at` から `len` 個。
fn piece<T>(all: &[T], at: u32, len: u32) -> &[T] {
    let (Ok(at), Ok(len)) = (usize::try_from(at), usize::try_from(len)) else { return &[] };
    all.get(at..at.saturating_add(len)).unwrap_or(&[])
}

/// 座標の組の鍵：書体の番号と、軸ごとの座標（同じ書体なら、長さは同じ）。
struct Key<'k> {
    face: FaceNo,
    coords: &'k [Coord],
}

impl Key<'_> {
    /// 鍵の `k` 番目の語：0 は書体の番号、後ろは 1 軸ずつ。
    fn word(&self, k: u32) -> u32 {
        let Some(axis) = k.checked_sub(1) else { return self.face.0 };
        let coord = usize::try_from(axis).ok().and_then(|a| self.coords.get(a));
        coord.map_or(0, |c| u32::from(c.0.cast_unsigned()))
    }

    /// 最初に違う語と、その中のいちばん上の違うビット。同じ鍵なら `None`。
    fn first_difference(&self, budget: &Budget<'_>, other: &Key<'_>) -> Result<Option<(u32, u32)>, Error> {
        let words = u32::try_from(self.coords.len().max(other.coords.len())).unwrap_or(u32::MAX).saturating_add(1);
        budget.spend(u64::from(words).saturating_mul(cost::OP_STEP))?;
        for k in 0..words {
            let different = self.word(k) ^ other.word(k);
            if different != 0 {
                return Ok(Some((k, (LEAF).wrapping_shr(different.leading_zeros()))));
            }
        }
        Ok(None)
    }
}

impl Fork {
    /// 鍵の行き先。
    fn follow(&self, key: &Key<'_>) -> u32 {
        let [zero, one] = self.next;
        if key.word(self.word) & self.mask == 0 { zero } else { one }
    }
}

/// 軸の値（`fvar` の目盛り。16.16）を正規化して `avar` を通し、座標を軸の順に `out` に入れる（前の中身は消す）。
fn normalize(
    budget: &Budget<'_>,
    face: Face<'_>,
    fvar: &Fvar<'_>,
    values: &[i32],
    out: &mut MVec<'_, Coord>,
) -> Result<(), Error> {
    out.clear();
    // 版と軸の数が合う `avar` だけ
    let avar = face
        .table(Table::Avar)
        .filter(|d| u16_at(d, 0) == Some(1) && u16_at(d, 6).map(usize::from) == Some(fvar.axes()));
    // 次の軸の写しの位置（途中で切れていれば、残りの軸は写さない）
    let mut at = avar.map(|_| 8usize);
    for (i, &v) in values.iter().enumerate() {
        budget.spend(cost::VAR_AXIS)?;
        let Some(axis) = fvar.axis(i) else { break };
        let mut c = scale(v, &axis.range);
        if let (Some(d), Some(from)) = (avar, at) {
            let count = u16_at(d, from).map(usize::from);
            let first = from.saturating_add(2);
            if let Some(n) = count {
                c = remap(budget, &Records::new(d, first, n, 4), c)?;
            }
            at = count.map(|n| first.saturating_add(n.saturating_mul(4)));
        }
        // 16.16 から F2DOT14 へ（仕様の書き方）
        out.push(Coord(i16::try_from(c.saturating_add(2) >> 2).unwrap_or(0)))?;
    }
    Ok(())
}

/// 軸の値を −1〜1（16.16）にする：既定が 0、両端が ±1。
fn scale(v: i32, r: &AxisRange) -> i32 {
    let (v, min, default, max) = (i64::from(v), i64::from(r.min), i64::from(r.default), i64::from(r.max));
    let part = |num: i64, den: i64| match den {
        1.. => ratio(num.saturating_mul(ONE.into()), den).min(ONE.into()),
        _ => 0,
    };
    let c = if v < default {
        part(default.saturating_sub(v), default.saturating_sub(min)).saturating_neg()
    } else {
        part(v.saturating_sub(default), max.saturating_sub(default))
    };
    i32::try_from(c).unwrap_or(0)
}

/// 割り算の四捨五入（どちらも 0 以上で、割る数は正）。
fn ratio(num: i64, den: i64) -> i64 {
    num.saturating_add(den / 2).checked_div(den).unwrap_or(0)
}

/// `avar` の 1 軸の写し（組は（元, 先）の F2DOT14。間は比で分ける）。元が増えない組と先が減る組は読み飛ばし、−1→−1・0→0・1→1 の
/// どれかがなければ写さない（仕様）。
fn remap(budget: &Budget<'_>, maps: &Records<'_>, c: i32) -> Result<i32, Error> {
    // 決まった 3 つの組のうち、見たもの
    let mut seen = [false; 3];
    let mut before: Option<(i32, i32)> = None;
    let mut to = None;
    for k in 0..maps.len() {
        budget.spend(cost::OP_STEP)?;
        let Some(row) = maps.get(k) else { break };
        let at = |k: usize| i32::from(i16_at(row, k).unwrap_or(0)) << 2;
        let here = (at(0), at(2));
        if before.is_some_and(|b| here.0 <= b.0 || here.1 < b.1) {
            continue;
        }
        if let Some(k) = [-ONE, 0, ONE].iter().position(|&v| here == (v, v))
            && let Some(s) = seen.get_mut(k)
        {
            *s = true;
        }
        if to.is_none() && c <= here.0 {
            to = Some(match before {
                Some(b) if c < here.0 => {
                    let wide = |a: i32, b: i32| i64::from(a).saturating_sub(b.into());
                    let up = wide(c, b.0).saturating_mul(wide(here.1, b.1));
                    b.1.saturating_add(i32::try_from(ratio(up, wide(here.0, b.0))).unwrap_or(0))
                }
                _ => here.1,
            });
        }
        before = Some(here);
    }
    // 3 つの組があり、先は減らないので、−1〜1 の値は −1〜1 に写る
    Ok(if seen == [true; 3] { to.unwrap_or(c) } else { c })
}

/// `HVAR` の差分の置き場（版 1 だけ）。
fn hvar_store(d: &[u8]) -> Option<VarStore<'_>> {
    VarStore::read(tail(d, offset32_at(d, 4).filter(|_| u16_at(d, 0) == Some(1))?)?)
}

/// 座標での高さ（`MVAR`。版 1 だけ）。
fn heights(budget: &Budget<'_>, face: Face<'_>, coords: &[Coord]) -> Result<FaceHeights, Error> {
    let mut h = FaceHeights::of(face);
    let Some(d) = face.table(Table::Mvar).filter(|d| u16_at(d, 0) == Some(1)) else { return Ok(h) };
    let Some(store) = offset16_at(d, 10).and_then(|at| VarStore::read(tail(d, at)?)) else { return Ok(h) };
    let size = u16_at(d, 6).map_or(0, usize::from);
    let rows = Records::new(d, 12, if size >= 8 { usize::from(u16_at(d, 8).unwrap_or(0)) } else { 0 }, size);
    let scalars = store.scalars(budget, coords)?;
    // 記録は名前の順に並ぶ
    for (tag, sign) in [(b"cpht", 1i32), (b"hasc", 1), (b"hdsc", -1), (b"xhgt", 1)] {
        budget.spend(cost::SEARCH_STEP.saturating_mul(16))?;
        let (mut lo, mut hi) = (0usize, rows.len());
        let name = u32::from_be_bytes(*tag);
        let tag_at = |k: usize| rows.get(k).and_then(|r| u32_at(r, 0));
        while lo < hi {
            let mid = lo.saturating_add(hi.saturating_sub(lo) / 2);
            if tag_at(mid).is_some_and(|t| t < name) {
                lo = mid.saturating_add(1);
            } else {
                hi = mid;
            }
        }
        let Some(row) = rows.get(lo).filter(|_| tag_at(lo) == Some(name)) else { continue };
        let (Some(outer), Some(inner)) = (u16_at(row, 4), u16_at(row, 6)) else { continue };
        let by = round_delta(store.delta(budget, outer, inner, scalars.as_slice())?).saturating_mul(sign);
        match tag {
            // 書いていない高さ（0）に差分だけを足すと、書いてあるように見える（New York の x の高さがそう）
            b"cpht" if h.cap_height <= 0 => {}
            b"xhgt" if h.x_height <= 0 => {}
            b"cpht" => h.cap_height = h.cap_height.saturating_add(by).max(0),
            b"hasc" => h.ascent = h.ascent.saturating_add(by),
            b"hdsc" => h.descent = h.descent.saturating_add(by),
            _ => h.x_height = h.x_height.saturating_add(by).max(0),
        }
    }
    Ok(h)
}

#[cfg(test)]
mod tests;
