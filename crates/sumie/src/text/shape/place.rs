//! 位置を決める表（`kerx`・`GPOS`・並びと交わる `kern`）のない書体で、結合の記号を、字形の箱から基の字形の上下に置く。
//!
//! 仕様はない。結合のクラスを 1 つずつ持つ手作りの書体を `hb-shape` 15.2.0 に組ませて読んだ（カーニングのずれのほかは、Chrome 159 の絵も同じ）：
//!
//! - 基の字形は、前にある初めの、もとの字が結合の記号でない字形（見えない字の後ろでは替わらない。旗のタグとモンゴル文字の選びは、
//!   置き換えて見えるようになっても同じ）。横の幅は、箱でなく送り
//! - 基の字形の箱が読めなければ（`morx` が消した字形・輪郭の表のない書体）置かず、もとの字が Mn の字形の送りだけを、結合のクラスが 0 でも 0 にする
//! - 合字（`GDEF` に分類があれば、その分類が合字のもの）では、記号の付く部分の幅だけを使う（部分の幅は、送りを部分の数で割ったもの。付く部分が分からなければ、終わりの部分）
//! - 基の字形がカーニングで横にずれていても、記号はずらさない。右から左でも同じ（Chrome 159 の絵。`hb-shape` は同じだけずらす）
//! - 縦は 1/16 em 離して、同じ置き場の記号を外へ積む。置き場か部分が替わると、基の字形の箱から積み直す
//! - 右から左に組む並びでは、見える順で基の字形の左に記号が並ぶ：2 字にかかる記号は幅の左の端をまたぎ、合字の部分は右から数える
//! - 上に置く記号が、箱の置き場より上にもとから描いてあれば、下げる量を半分にする。下に置く記号は、上げない

use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::font::GlyphId;
use crate::mem::{MVec, Plain};
use crate::text::buffer::{Glyph, GlyphPos, HIDDEN, IGNORABLE};
use crate::text::ot::gdef::{Combining, LIGATURE};

/// 字形の箱と送り（書体の単位）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct GlyphBox {
    pub(super) advance: i32,
    pub(super) left: i32,
    pub(super) bottom: i32,
    pub(super) right: i32,
    pub(super) top: i32,
}

impl Plain for GlyphBox {}

/// 横の置き場。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Across {
    Center,
    Left,
    Right,
    /// 幅の終わりの端（左から右なら右、右から左なら左）をまたぐ（2 字にかかる記号）
    Double,
}

/// 縦の置き場。くっつくものは、すきまを空けない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Along {
    /// 動かさない
    Keep,
    Above {
        gap: bool,
    },
    Below {
        gap: bool,
    },
}

/// 結合のクラスごとの置き場。
fn seat_of(ccc: u8) -> (Across, Along) {
    let (above, below) = (Along::Above { gap: true }, Along::Below { gap: true });
    match ccc {
        10..=18 | 20 | 22 | 29 | 32 | 118 | 129 | 132 | 220 => (Across::Center, below),
        26..=28 | 30 | 31 | 33..=36 | 122 | 130 | 230 => (Across::Center, above),
        202 => (Across::Center, Along::Below { gap: false }),
        23 | 214 => (Across::Center, Along::Above { gap: false }),
        216 => (Across::Right, Along::Above { gap: false }),
        218 => (Across::Left, below),
        103 | 222 => (Across::Right, below),
        19 | 25 | 228 => (Across::Left, above),
        24 | 107 | 232 => (Across::Right, above),
        233 => (Across::Double, below),
        234 => (Across::Double, above),
        _ => (Across::Center, Along::Keep),
    }
}

/// 基の字形と、その上下に積んだところ。
struct Stack {
    base: usize,
    glyph: Glyph,
    size: GlyphBox,
    /// 右から左に組むか
    rtl: bool,
    /// 区切りの向きが右から左か（字の並びを裏返した区切りでは、`rtl` と逆）
    falls: bool,
    /// 基の字形の原点（ずれる前）から、いまの字形の原点まで
    pen: i32,
    /// 前に置いた記号のクラスの置き場と、合字の部分
    last: Option<(u8, u8)>,
    top: i32,
    bottom: i32,
}

/// 記号を置く。`gap` は積む間、`pull` は、箱の読めない基の後ろの記号を、0 にした送りの分だけ左へずらすか、`class` は字形のもとの字の結合の
/// クラス（消した字形なら `None`）、`rtl` は右から左に組むか（並びは見える順：記号は基の前）、`falls` は区切りの向きが右から左か、`size` は字形の箱（読めなければ `None`。基がそうなら、後ろの記号を置かない。記号がそうなら、基の原点に置く）。
/// 送りは、カーニングと見えない字の分まで決まっていること。
///
/// 返すのは、字形ごとの、置いた先の字形の番号（置かなければ自分。1 つも置かなければ空。[`super::Placed`] の `roots`）。
pub(super) fn set_marks<'b>(
    budget: &'b Budget<'b>,
    glyphs: &[Glyph],
    pos: &mut [GlyphPos],
    (gap, pull, [rtl, falls]): (i32, bool, [bool; 2]),
    class: impl Fn(&Glyph) -> Option<u8>,
    mut size: impl FnMut(GlyphId) -> Result<Option<GlyphBox>, Error>,
) -> Result<MVec<'b, u32>, Error> {
    let mut roots: MVec<'b, u32> = MVec::new(budget);
    let mut any = false;
    for g in glyphs {
        budget.spend(1)?;
        any |= is_combining(g);
    }
    if !any {
        return Ok(roots);
    }
    // 手間：`push` が 1 つずつ
    for k in 0..glyphs.len() {
        roots.push(u32::try_from(k).unwrap_or(u32::MAX))?;
    }
    let mut now: Option<Stack> = None;
    // 箱の読めない基の字形の後ろか
    let mut lost = false;
    for n in 0..glyphs.len() {
        budget.spend(cost::SHAPE_CHAR)?;
        // もとの字の順に見る
        let k = if rtl { glyphs.len().saturating_sub(n).saturating_sub(1) } else { n };
        let (Some(g), Some(p)) = (glyphs.get(k), pos.get_mut(k)) else { continue };
        let mut fresh = false;
        // 消した字形（`morx` の合字の 2 つ目からの部品など）は、もとの字が記号でも、見えない字と同じに扱う
        let ccc = class(g);
        let mark = is_combining(g) && ccc.is_some();
        let hidden = ccc.is_none() || g.flags & (IGNORABLE | HIDDEN) != 0;
        if !mark && (!hidden || (now.is_none() && !lost)) {
            let found = size(g.id)?;
            (lost, fresh) = (found.is_none(), true);
            now = found.map(|size| Stack {
                base: k,
                glyph: *g,
                size,
                rtl,
                falls,
                pen: 0,
                last: None,
                top: size.top,
                bottom: size.bottom,
            });
        }
        let Some(stack) = now.as_mut() else {
            if lost && g.flags & Combining::Spaceless as u16 != 0 {
                if pull {
                    p.x_offset = p.x_offset.saturating_sub(p.x_advance);
                }
                (p.x_advance, p.y_advance) = (0, 0);
            }
            continue;
        };
        if mark && let Some(ccc) = ccc.filter(|&c| c != 0) {
            // 箱の読めない記号は、基の字形の原点へ（描くものはない。`hb-shape` 15.2.0）
            let pen = stack.pen;
            (p.x_offset, p.y_offset) =
                size(g.id)?.map_or((pen.saturating_neg(), 0), |own| stack.seat(g, own, ccc, gap));
            (p.x_advance, p.y_advance) = (0, 0);
            if let Some(root) = roots.get_mut(k) {
                *root = u32::try_from(stack.base).unwrap_or(u32::MAX);
            }
        }
        // 右から左では、字形の左に次の字形が来るので、離れるのは次の字形の送りの分（基の送りは入らない）
        if !rtl {
            stack.pen = stack.pen.saturating_add(p.x_advance);
        } else if !fresh {
            stack.pen = stack.pen.saturating_sub(p.x_advance);
        }
    }
    Ok(roots)
}

/// もとの字が結合の記号（Mn・Mc・Me）か。
fn is_combining(g: &Glyph) -> bool {
    g.flags & (Combining::Spaceless as u16 | Combining::Spacing as u16) != 0
}

/// 半分（0 の側へ切る）。
fn half(x: i32) -> i32 {
    x.checked_div(2).unwrap_or(0)
}

impl Stack {
    /// 記号 `g`（箱は `own`）のずれ。
    fn seat(&mut self, g: &Glyph, own: GlyphBox, ccc: u8, gap: i32) -> (i32, i32) {
        let (across, along) = seat_of(ccc);
        // 付く部分（1 から。合字でなければ 0）と、その始まりと幅
        let parts = if self.glyph.flags & LIGATURE != 0 { self.glyph.lig.parts } else { 0 };
        let whole = self.size.advance;
        let part = match parts {
            0 => 0,
            n if self.glyph.lig.no != 0 && g.lig.no == self.glyph.lig.no && (1..=n).contains(&g.lig.part) => g.lig.part,
            n => n,
        };
        let share = |n: i32| n.checked_div(i32::from(parts)).unwrap_or(0);
        let (from, width) = match part.checked_sub(1) {
            Some(before) => {
                // 向きが右から左の区切りでは、1 つ目の部分がいちばん右（字の並びを裏返したかには依らない。`hb-shape` 15.2.0）
                let before = if self.falls { parts.saturating_sub(part) } else { before };
                (share(whole.saturating_mul(before.into())), share(whole))
            }
            None => (0, whole),
        };
        if self.last.replace((ccc, part)).is_some_and(|(c, n)| seat_of(c) != (across, along) || n != part) {
            (self.top, self.bottom) = (self.size.top, self.size.bottom);
        }
        let wide = own.right.saturating_sub(own.left);
        let shift = match across {
            Across::Center => half(width.saturating_sub(wide)),
            Across::Left => 0,
            Across::Right => width.saturating_sub(wide),
            Across::Double => (if self.rtl { 0 } else { width }).saturating_sub(half(wide)),
        };
        let x = from.saturating_add(shift).saturating_sub(own.left).saturating_sub(self.pen);
        let space = |on: bool| if on { gap } else { 0 };
        let y = match along {
            Along::Keep => 0,
            Along::Above { gap } => {
                let up = self.top.saturating_add(space(gap)).saturating_sub(own.bottom);
                let y = if up < 0 { up.saturating_add(half(up.saturating_neg())) } else { up };
                self.top = y.saturating_add(own.top);
                y
            }
            Along::Below { gap } => {
                let y = self.bottom.saturating_sub(space(gap)).saturating_sub(own.top).min(0);
                self.bottom = y.saturating_add(own.bottom);
                y
            }
        };
        (x, y)
    }
}
