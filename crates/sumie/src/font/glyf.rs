//! TrueType の輪郭（`glyf`・`loca`）。単純な字形と複合の字形を、点の並びにする（曲線にするのは [`super::outline`]）。
//!
//! - 複合の字形は再帰でなく積み上げで組み立てる。部品は書いてある順に置き、変形はその部品の中を組み終えてから掛ける
//! - 横の位置：**単純な字形は、部品として使うときも、それぞれ（左の余白 − 頭の xMin）だけ横にずらす。複合の字形そのものは、頭の
//!   xMin・左の余白・USE_MY_METRICS に依らず、ずらさない**（CoreText ＝ macOS の Chrome がシステムの書体に使う描き方。ふつうの
//!   書体はこの差が 0 で、効くのは差のある一部の字形だけ）。可変の差分が原点（仮の点の 1 つ目）を動かした分は、単純な字形でも複合の
//!   字形でも、入れ子の中でも、それぞれ逆へずらす（CoreText と同じ）
//! - 部品のずらしは変形を掛けない。SCALED_COMPONENT_OFFSET があり UNSCALED_COMPONENT_OFFSET がないときだけ、変形を掛ける
//! - 点どうしの合わせは、親がそこまでに置いた点と、変形した部品の点の番号で合わせる（点が 1 つの輪郭も数える。仮の点は数えない）
//! - hinting の命令・ROUND_XY_TO_GRID・重なりの印は読み飛ばす（ADR-14）
//! - 壊れている：表が途中で切れた・輪郭の終わりの番号が戻る・`loca` が逆順・字形や点の番号が外。上限：点の合計と
//!   輪郭の合計 [`MAX_POINTS`]・入れ子 [`MAX_NESTING`]・部品の合計 [`MAX_PARTS`]（自分を部品にする字形は、入れ子の上限で止まる）

use super::GlyphId;
use super::basic::Face;
use super::bytes::{Records, clipped, i8_at, i16_at, tail, u16_at, u32_at};
use super::outline::{MAX_POINTS, Scratch, State, Vary};
use super::sfnt::Table;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::Point;
use crate::mem::Plain;

/// 複合の字形の入れ子の深さの頭打ち（版に入る定数。実物の最大は 4）。
pub(crate) const MAX_NESTING: usize = 16;
/// 1 つの字形の部品の数の頭打ち（入れ子の中も合わせて。版に入る定数。実物の最大は 52）。
pub(crate) const MAX_PARTS: usize = 1024;

/// 書体の `glyf`・`loca`。
#[derive(Clone, Copy)]
pub(crate) struct Glyf<'a> {
    face: Face<'a>,
    glyf: &'a [u8],
    loca: &'a [u8],
}

/// 部品 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GlyphPart {
    /// 部品の点 (x, y) を (xx·x + xy·y, yx·x + yy·y) に変形してから置く
    xx: f64,
    yx: f64,
    xy: f64,
    yy: f64,
    /// ずらし（点を合わせる部品では使わない）
    offset: Point,
    /// 合わせる点の番号（親・部品）
    anchors: [u16; 2],
    anchored: bool,
    /// ずらしにも変形を掛けるか
    scaled_offset: bool,
    glyph: GlyphId,
}
impl Plain for GlyphPart {}

/// 組み立てている複合の字形 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct GlyphFrame {
    /// 部品の並びの中の、自分の始め・次に置く部品・終わり
    first: u32,
    next: u32,
    end: u32,
    /// 自分の点の始め
    points: u32,
    /// 可変の差分が原点を横に動かした分（自分の部品を、この分だけ逆へずらす）
    drift: f64,
}
impl Plain for GlyphFrame {}

// 単純な字形の旗（下の 1 ビットは outline の ON_CURVE）
const X_SHORT: u8 = 0x02;
const Y_SHORT: u8 = 0x04;
const REPEAT: u8 = 0x08;
/// 短い差なら正の印、でなければ前と同じ印
const X_SAME: u8 = 0x10;
const Y_SAME: u8 = 0x20;

// 部品の旗
const ARGS_ARE_WORDS: u16 = 0x0001;
const ARGS_ARE_XY: u16 = 0x0002;
const HAS_SCALE: u16 = 0x0008;
const MORE_PARTS: u16 = 0x0020;
const HAS_X_AND_Y_SCALE: u16 = 0x0040;
const HAS_MATRIX: u16 = 0x0080;
const SCALED_OFFSET: u16 = 0x0800;
const UNSCALED_OFFSET: u16 = 0x1000;

/// 字形の頭（輪郭の数と箱）の長さ。
const HEADER: usize = 10;

impl<'a> Glyf<'a> {
    /// 表がそろっていれば読む口。
    pub(super) fn open(face: Face<'a>) -> Option<Glyf<'a>> {
        Some(Glyf { face, glyf: face.table(Table::Glyf)?, loca: face.table(Table::Loca)? })
    }

    pub(super) fn upem(&self) -> u16 {
        self.face.record().upem
    }

    /// 字形のデータ（空なら描くものがない。`None` は壊れている）。
    fn data(&self, g: GlyphId) -> Option<&'a [u8]> {
        let record = self.face.record();
        if g.0 >= record.glyphs {
            return None;
        }
        let k = usize::from(g.0);
        let at = |k: usize| {
            let v = if record.loca_format == 0 {
                u32::from(u16_at(self.loca, k.checked_mul(2)?)?).checked_mul(2)?
            } else {
                u32_at(self.loca, k.checked_mul(4)?)?
            };
            usize::try_from(v).ok()
        };
        let start = at(k)?;
        // 最後の位置が切れていれば、表の終わりまで
        let end = at(k.checked_add(1)?).unwrap_or(self.glyf.len());
        match end.checked_sub(start)? {
            0 => Some(&[]),
            len => tail(self.glyf, start).filter(|d| !d.is_empty()).map(|d| clipped(d, 0, len)),
        }
    }

    /// 字形 `g` を組み立てて、点・旗・輪郭ごとの点の数を `s` に入れる（`s` は空で渡す）。
    pub(super) fn assemble(
        &self,
        budget: &Budget<'_>,
        s: &mut Scratch<'_>,
        g: GlyphId,
        vary: &mut dyn Vary,
    ) -> Result<State, Error> {
        let mut next = Some(g);
        loop {
            // 次に読む字形（頼まれた字形か、積み上げのいちばん上の次の部品）。読んだものが複合なら積み上げが 1 つ増える
            let (depth, points) = (s.frames.len(), s.points.len());
            if let Some(g) = next {
                let state = self.load(budget, s, g, vary)?;
                if state != State::Read {
                    return Ok(state);
                }
                if s.frames.len() == depth && !place(budget, s, points)? {
                    return Ok(State::Broken);
                }
            }
            let Some(&top) = s.frames.last() else { return Ok(State::Read) };
            next = s.parts.as_slice().get(at(top.next)..at(top.end)).and_then(|p| p.first()).map(|p| p.glyph);
            if next.is_none() {
                // 組み終えた複合の字形を、親の部品として置く
                s.frames.pop();
                s.parts.truncate(at(top.first));
                if !place(budget, s, at(top.points))? {
                    return Ok(State::Broken);
                }
            }
        }
    }

    /// 字形 1 つを読み、差分を足す：単純な字形なら点を足して横にずらし、複合なら部品の並びを積む。
    fn load(&self, budget: &Budget<'_>, s: &mut Scratch<'_>, g: GlyphId, vary: &mut dyn Vary) -> Result<State, Error> {
        budget.spend(cost::GLYPH)?;
        let (points, contours, parts) = (s.points.len(), s.contours.len(), s.parts.len());
        let Some(d) = self.data(g) else { return Ok(State::Broken) };
        let count = if d.is_empty() { Some(0) } else { i16_at(d, 0) };
        let Some(count) = count else { return Ok(State::Broken) };
        let state = match (usize::try_from(count), tail(d, HEADER)) {
            (Ok(0), _) => State::Read,
            (Ok(n), Some(body)) => read_points(budget, s, body, n)?,
            // 負の数は複合（仕様は −1 を勧めるだけ）
            (Err(_), Some(body)) => read_parts(budget, s, body)?,
            (_, None) => State::Broken,
        };
        if state != State::Read {
            return Ok(state);
        }

        for p in s.parts.as_slice().get(parts..).unwrap_or(&[]) {
            s.points.push(p.offset)?;
        }
        let own = s.points.len();
        let x_min = f64::from(i16_at(d, 2).unwrap_or(0));
        let origin = self.face.left_bearing(g).map_or(0.0, |b| x_min - f64::from(b));
        let advance = f64::from(self.face.advance(g).unwrap_or(0));
        s.points.append_slice(&[Point::new(origin, 0.0), Point::new(origin + advance, 0.0), ZERO, ZERO])?;
        let own_contours = s.contours.as_slice().get(contours..).unwrap_or(&[]);
        let state = vary.vary(budget, g, s.points.as_mut_slice().get_mut(points..).unwrap_or(&mut []), own_contours)?;
        if state != State::Read {
            return Ok(state);
        }

        if count < 0 {
            let drift = s.points.get(own).map_or(0.0, |p| p.x - origin);
            let moved = s.points.as_slice().get(points..own).unwrap_or(&[]);
            for (part, p) in s.parts.as_mut_slice().get_mut(parts..).unwrap_or(&mut []).iter_mut().zip(moved) {
                part.offset = *p;
            }
            s.points.truncate(points);
            if s.frames.len() >= MAX_NESTING {
                return Ok(State::TooComplex);
            }
            let first = small(parts);
            let end = small(s.parts.len());
            s.frames.push(GlyphFrame { first, next: first, end, points: small(points), drift })?;
            return Ok(State::Read);
        }
        let shift = s.points.get(own).map_or(0.0, |p| p.x);
        s.points.truncate(own);
        if shift != 0.0 {
            for p in s.points.as_mut_slice().get_mut(points..).unwrap_or(&mut []) {
                budget.spend(cost::OP_STEP)?;
                p.x -= shift;
            }
        }
        Ok(State::Read)
    }
}

/// 積み上げに入れる番号（点は 65,536、部品は 1,024 までなので収まる）と、その戻し。
fn small(v: usize) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

fn at(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

const ZERO: Point = Point::new(0.0, 0.0);

/// 単純な字形の点（`d` は頭の後ろから）を `s` に足す。
fn read_points(budget: &Budget<'_>, s: &mut Scratch<'_>, d: &[u8], contours: usize) -> Result<State, Error> {
    // 点のない輪郭も作れるので、輪郭の数も同じ頭打ちで切る（点のある輪郭は、点より多くならない）
    if s.contours.len().saturating_add(contours) > MAX_POINTS {
        return Ok(State::TooComplex);
    }
    let ends = Records::new(d, 0, contours, 2);
    let mut n = 0usize;
    for k in 0..contours {
        budget.spend(cost::OP_STEP)?;
        // 終わりの番号の 1 つ後ろ。前と同じ番号なら、点のない輪郭
        let end = ends.get(k).and_then(|r| u16_at(r, 0)).map(|e| usize::from(e).saturating_add(1));
        let Some(count) = end.and_then(|e| e.checked_sub(n)) else { return Ok(State::Broken) };
        s.contours.push(u32::try_from(count).unwrap_or(u32::MAX))?;
        n = n.saturating_add(count);
    }
    let first = s.points.len();
    let end = first.saturating_add(n);
    if end > MAX_POINTS {
        return Ok(State::TooComplex);
    }
    // hinting の命令を飛ばす
    let at = contours.saturating_mul(2);
    let skip = u16_at(d, at).map(usize::from);
    let Some(d) = skip.and_then(|skip| tail(d, at.saturating_add(2).saturating_add(skip))) else {
        return Ok(State::Broken);
    };
    // 旗：くり返しは 2 バイトで 256 点まで作れるので、点の数で切る
    let mut at = 0usize;
    while s.flags.len() < end {
        budget.spend(cost::GLYPH_POINT)?;
        let Some(&flag) = d.get(at) else { return Ok(State::Broken) };
        at = at.saturating_add(1);
        let mut run = 1usize;
        if flag & REPEAT != 0 {
            let Some(&more) = d.get(at) else { return Ok(State::Broken) };
            at = at.saturating_add(1);
            run = run.saturating_add(usize::from(more));
        }
        let to = s.flags.len().saturating_add(run);
        s.flags.resize_to(if to < end { to } else { end }, flag)?;
    }
    // 横の差のあとに縦の差が並ぶ
    s.points.resize_to(end, ZERO)?;
    let points = s.points.as_mut_slice().get_mut(first..).unwrap_or(&mut []);
    let flags = s.flags.as_slice().get(first..).unwrap_or(&[]);
    let Some(at) = read_axis(budget, points, flags, d, at, (X_SHORT, X_SAME), |p, v| p.x = v)? else {
        return Ok(State::Broken);
    };
    Ok(match read_axis(budget, points, flags, d, at, (Y_SHORT, Y_SAME), |p, v| p.y = v)? {
        Some(_) => State::Read,
        None => State::Broken,
    })
}

/// 1 つの向きの座標を `at` から読み、`set` で点に入れる。読み終えた位置を返す（途中で切れていれば `None`）。
fn read_axis(
    budget: &Budget<'_>,
    points: &mut [Point],
    flags: &[u8],
    d: &[u8],
    mut at: usize,
    (short, same): (u8, u8),
    set: fn(&mut Point, f64),
) -> Result<Option<usize>, Error> {
    let mut v = 0i32;
    for (p, &flag) in points.iter_mut().zip(flags) {
        budget.spend(cost::GLYPH_POINT)?;
        let (delta, size) = match (flag & short != 0, flag & same != 0) {
            (true, true) => (d.get(at).map(|&b| i32::from(b)), 1),
            (true, false) => (d.get(at).map(|&b| i32::from(b).saturating_neg()), 1),
            (false, true) => (Some(0), 0),
            (false, false) => (i16_at(d, at).map(i32::from), 2),
        };
        let Some(delta) = delta else { return Ok(None) };
        at = at.saturating_add(size);
        v = v.saturating_add(delta);
        set(p, f64::from(v));
    }
    Ok(Some(at))
}

/// 複合の字形の部品の並び（`d` は頭の後ろから）を `s` に足す。
fn read_parts(budget: &Budget<'_>, s: &mut Scratch<'_>, d: &[u8]) -> Result<State, Error> {
    let mut at = 0usize;
    loop {
        budget.spend(cost::GLYPH_POINT)?;
        if s.parts_read >= MAX_PARTS {
            return Ok(State::TooComplex);
        }
        s.parts_read = s.parts_read.saturating_add(1);
        let Some((part, flags, size)) = tail(d, at).and_then(read_part) else { return Ok(State::Broken) };
        s.parts.push(part)?;
        at = at.saturating_add(size);
        if flags & MORE_PARTS == 0 {
            return Ok(State::Read);
        }
    }
}

/// 部品 1 つと、その旗と長さ。
fn read_part(d: &[u8]) -> Option<(GlyphPart, u16, usize)> {
    let (flags, glyph) = (u16_at(d, 0)?, GlyphId(u16_at(d, 2)?));
    let has = |bit: u16| flags & bit != 0;
    let anchored = !has(ARGS_ARE_XY);
    let mut at = 4usize;
    // 引数 2 つ：ずらしは正負の数、点の番号は正の数
    let (mut offset, mut anchors) = (ZERO, [0u16; 2]);
    match (has(ARGS_ARE_WORDS), anchored) {
        (true, true) => anchors = [u16_at(d, 4)?, u16_at(d, 6)?],
        (false, true) => anchors = [u16::from(*d.get(4)?), u16::from(*d.get(5)?)],
        (true, false) => offset = Point::new(f64::from(i16_at(d, 4)?), f64::from(i16_at(d, 6)?)),
        (false, false) => offset = Point::new(f64::from(i8_at(d, 4)?), f64::from(i8_at(d, 5)?)),
    }
    at = at.saturating_add(if has(ARGS_ARE_WORDS) { 4 } else { 2 });
    let number = |k: usize| i16_at(d, at.saturating_add(k)).map(|v| f64::from(v) / 16384.0);
    // 印が 2 つ以上あれば、前のものを読む
    let ((xx, yx, xy, yy), size) = if has(HAS_SCALE) {
        let v = number(0)?;
        ((v, 0.0, 0.0, v), 2)
    } else if has(HAS_X_AND_Y_SCALE) {
        ((number(0)?, 0.0, 0.0, number(2)?), 4)
    } else if has(HAS_MATRIX) {
        ((number(0)?, number(2)?, number(4)?, number(6)?), 8)
    } else {
        ((1.0, 0.0, 0.0, 1.0), 0)
    };
    let scaled_offset = has(SCALED_OFFSET) && !has(UNSCALED_OFFSET);
    let part = GlyphPart { xx, yx, xy, yy, offset, anchors, anchored, scaled_offset, glyph };
    Some((part, flags, at.saturating_add(size)))
}

/// 組み終えた部品（`child` から後ろの点）を、積み上げのいちばん上の字形の次の部品として変形して置く（いちばん外なら何もしない）。
/// 合わせる点の番号が外なら `false`。
fn place(budget: &Budget<'_>, s: &mut Scratch<'_>, child: usize) -> Result<bool, Error> {
    let Some(top) = s.frames.last_mut() else { return Ok(true) };
    let Some(&part) = s.parts.get(at(top.next)) else { return Ok(false) };
    top.next = top.next.saturating_add(1);
    let top = *top;
    let turn = |p: Point| Point::new(part.xx * p.x + part.xy * p.y, part.yx * p.x + part.yy * p.y);
    let offset = if part.anchored {
        let of = |points: Option<&[Point]>, k: u16| points?.get(usize::from(k)).copied();
        let [parent_no, child_no] = part.anchors;
        let points = s.points.as_slice();
        let (Some(p), Some(c)) = (of(points.get(at(top.points)..child), parent_no), of(points.get(child..), child_no))
        else {
            return Ok(false);
        };
        let c = turn(c);
        Point::new(p.x - c.x, p.y - c.y)
    } else if part.scaled_offset {
        let p = turn(part.offset);
        Point::new(p.x - top.drift, p.y)
    } else {
        Point::new(part.offset.x - top.drift, part.offset.y)
    };
    for p in s.points.as_mut_slice().get_mut(child..).unwrap_or(&mut []) {
        budget.spend(cost::GLYPH_POINT)?;
        let q = turn(*p);
        *p = Point::new(q.x + offset.x, q.y + offset.y);
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
