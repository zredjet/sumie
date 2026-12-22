//! 字形の輪郭を、1 em を 1 とする座標のパス（木の幾何と同じ、命令と座標の並び）にする口（architecture.md §7.1）。
//!
//! 読み方は 3 段に分かれる：
//! 1. 点の並びを作る（[`super::glyf`]。書体の単位の点・曲線の上かどうか・輪郭ごとの点の数・仮の点 4 つ）
//! 2. 可変の差分を足す（[`Vary`]。V の `gvar`。単純な字形は点に、複合の字形は部品の位置に）
//! 3. 曲線にする（[`contours`]。2 次は 2 次のまま、3 次（[`super::cff`]）は 3 次のまま書く）
//!
//! - 座標は書体の向き（y は上が正）。裏返すのは字を置く線形の変形で、ここではしない
//! - 書体の単位の値は f64 で持つ（整数と 2 進の分数なので、深い入れ子の変形のほかは正確）。割るのは書くときの 1 度だけ
//! - 輪郭はいつも閉じる。点が 1 つだけの輪郭は描かない（CoreText と同じ）
//! - 壊れた字形と、字形ごとの上限（版に入る定数）を超えた字形は、輪郭を空にして印を返す（ADR-34 (1)。警告は T が載せる）。
//!   途中まで書いた分は消す。誤り（`Err`）は、手間・確保の上限と中止だけ

use super::GlyphId;
use super::basic::Face;
use super::cff::Cff;
use super::glyf::{Glyf, GlyphFrame, GlyphPart};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::{self, PathRef, PathWriter, Point, Rect};
use crate::mem::MVec;

/// 1 つの字形の点の数と、輪郭の数の頭打ち（複合は部品の合計。版に入る定数。実物の最大は点 4,970・輪郭 258）。
pub(crate) const MAX_POINTS: usize = 1 << 16;

/// 字形を読んだ答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// 読めた（描くものがない字形も）
    Read,
    /// 壊れている（表が足りない・番号が外・命令の誤り）
    Broken,
    /// 字形ごとの上限を超えた
    TooComplex,
}

/// 1 つの字形を書いた答え。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Drawn {
    pub(crate) state: State,
    /// 輪郭の厳密な外接矩形（1 em の座標。描くものがなければ [`Rect::EMPTY`]）
    pub(crate) bounds: Rect,
}

/// 可変の差分を足す口（V が `gvar` で作る）。
pub(crate) trait Vary {
    /// 字形 `g` の点（書体の単位）に差分を足す。
    ///
    /// - 単純な字形：`points` は輪郭の点のあとに仮の点 4 つ、`contours` は輪郭ごとの点の数（前から順。0 もある）
    /// - 複合の字形：`points` は部品ごとの位置のあとに仮の点 4 つ、`contours` は空。点どうしを合わせる部品の位置は (0, 0) で、
    ///   足しても使わない
    /// - 仮の点は、原点（xMin − 左の余白, 0）・送りの先（原点 ＋ 送り, 0）・縦の 2 つ（(0, 0)。縦書きは v1 の外）の順。単純な字形は、
    ///   差分を足したあとの原点が 0 に来るように横にずらす。複合の字形は、差分が原点を動かした分だけを逆へずらす（[`super::glyf`]）
    /// - 1 回の読みでは、頼まれた字形そのものがいちばん先に来る（送りの差分をここから取るときの目印）。部品は使われる順に、使われる
    ///   回数だけ来る。点も部品もない空の字形は、仮の点 4 つだけで来る
    /// - [`State::Read`] でない答えを返せば、そこで読むのをやめ、字形の全部がその答えになる（輪郭は空）
    fn vary(&mut self, budget: &Budget<'_>, g: GlyphId, points: &mut [Point], contours: &[u32])
    -> Result<State, Error>;
}

/// 既定の実体（差分なし）。
pub(crate) struct Fixed;

impl Vary for Fixed {
    fn vary(&mut self, _: &Budget<'_>, _: GlyphId, _: &mut [Point], _: &[u32]) -> Result<State, Error> {
        Ok(State::Read)
    }
}

/// 字形を読む作業の置き場（字形と書体をまたいで使い回す）。
pub(crate) struct Scratch<'b> {
    /// 点（書体の単位）
    pub(super) points: MVec<'b, Point>,
    /// 点の旗（下の 1 ビットが曲線の上）
    pub(super) flags: MVec<'b, u8>,
    /// 輪郭ごとの点の数
    pub(super) contours: MVec<'b, u32>,
    /// 組み立てている複合の字形の部品と、その積み上げ
    pub(super) parts: MVec<'b, GlyphPart>,
    pub(super) frames: MVec<'b, GlyphFrame>,
    /// 読んだ部品の数（入れ子の中も合わせて）
    pub(super) parts_read: usize,
}

impl<'b> Scratch<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Scratch<'b> {
        Scratch {
            points: MVec::new(budget),
            flags: MVec::new(budget),
            contours: MVec::new(budget),
            parts: MVec::new(budget),
            frames: MVec::new(budget),
            parts_read: 0,
        }
    }

    fn clear(&mut self) {
        self.points.clear();
        self.flags.clear();
        self.contours.clear();
        self.parts.clear();
        self.frames.clear();
        self.parts_read = 0;
    }
}

/// 書体 1 つの輪郭の表。
#[derive(Clone, Copy)]
pub(crate) enum Outlines<'a> {
    Glyf(Glyf<'a>),
    Cff(Cff<'a>),
}

impl<'a> Outlines<'a> {
    /// 書体の輪郭の表の頭を読む。`glyf` と `loca` があればそれ、なければ `CFF `（どちらもないか、`CFF ` の頭が壊れていれば
    /// `None`）。
    pub(crate) fn open(budget: &Budget<'_>, face: Face<'a>) -> Result<Option<Outlines<'a>>, Error> {
        if let Some(glyf) = Glyf::open(face) {
            return Ok(Some(Outlines::Glyf(glyf)));
        }
        Ok(Cff::open(budget, face)?.map(Outlines::Cff))
    }

    /// 字形 `g` の輪郭を `verbs`・`coords` の後ろに足す。`vary` は可変の差分（CFF は CFF2 でないので使わない）。
    pub(crate) fn draw<'b>(
        &self,
        budget: &Budget<'_>,
        scratch: &mut Scratch<'b>,
        g: GlyphId,
        vary: &mut dyn Vary,
        verbs: &mut MVec<'b, u8>,
        coords: &mut MVec<'b, f64>,
    ) -> Result<Drawn, Error> {
        budget.spend(cost::GLYPH)?;
        let (v0, c0) = (verbs.len(), coords.len());
        let mut out = PathWriter::new(verbs, coords);
        let state = match self {
            Outlines::Glyf(glyf) => {
                scratch.clear();
                let state = glyf.assemble(budget, scratch, g, vary)?;
                if state == State::Read {
                    contours(budget, scratch, glyf.upem(), &mut out)?;
                }
                state
            }
            Outlines::Cff(cff) => cff.run(budget, g, &mut out)?,
        };
        if state != State::Read {
            verbs.truncate(v0);
            coords.truncate(c0);
            return Ok(Drawn { state, bounds: Rect::EMPTY });
        }
        let path = PathRef {
            verbs: verbs.as_slice().get(v0..).unwrap_or(&[]),
            coords: coords.as_slice().get(c0..).unwrap_or(&[]),
        };
        let mut bounds = Rect::EMPTY;
        for seg in path.segments() {
            budget.spend(cost::GLYPH_POINT)?;
            geom::add_bounds(&mut bounds, &seg);
        }
        Ok(Drawn { state, bounds })
    }
}

/// 点の並び（[`Scratch`]）を、輪郭ごとの 2 次の曲線と線にする。
///
/// 始めの点は、輪郭の最初の点が曲線の上ならそれ、でなければ最後の点、どちらも外なら 2 つの真ん中。曲線の外の点が続けば、その
/// 真ん中に曲線の上の点があるとみなす（TrueType の決め）。
fn contours(budget: &Budget<'_>, s: &Scratch<'_>, upem: u16, out: &mut PathWriter<'_, '_>) -> Result<(), Error> {
    let upem = f64::from(upem);
    let em = |p: Point| Point::new(p.x / upem, p.y / upem);
    let mut end = 0usize;
    for &n in s.contours.as_slice() {
        budget.spend(cost::OP_STEP)?;
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        let at = end;
        end = at.saturating_add(n);
        let points = s.points.as_slice().get(at..end).unwrap_or(&[]);
        let flags = s.flags.as_slice().get(at..end).unwrap_or(&[]);
        let on = |k: usize| flags.get(k).is_some_and(|f| f & ON_CURVE != 0);
        let (Some(&first), Some(&last), Some(tail @ 1..)) = (points.first(), points.last(), n.checked_sub(1)) else {
            continue;
        };
        let (start, from, to) = if on(0) {
            (first, 1, n)
        } else if on(tail) {
            (last, 0, tail)
        } else {
            (middle(first, last), 0, n)
        };
        out.move_to(em(start))?;
        // 前の点が曲線の外なら、その点
        let mut control: Option<Point> = None;
        for k in from..to {
            budget.spend(cost::GLYPH_POINT)?;
            let Some(&p) = points.get(k) else { break };
            match (control, on(k)) {
                (None, true) => out.line_to(em(p))?,
                (None, false) => control = Some(p),
                (Some(c), true) => {
                    out.quad_to(em(c), em(p))?;
                    control = None;
                }
                (Some(c), false) => {
                    out.quad_to(em(c), em(middle(c, p)))?;
                    control = Some(p);
                }
            }
        }
        if let Some(c) = control {
            out.quad_to(em(c), em(start))?;
        }
        out.close()?;
    }
    Ok(())
}

/// 旗の、点が曲線の上にある印（`glyf` の旗と同じビット）。
pub(super) const ON_CURVE: u8 = 1;

fn middle(a: Point, b: Point) -> Point {
    Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
}

#[cfg(test)]
mod tests;
