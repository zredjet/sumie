//! 文書の大きさ（FR-OUT-01・ADR-58 (1)・ADR-63 (3)・ADR-64 (8)・ADR-74 (7)）。
//!
//! 外側の `svg` の `width`・`height`（絶対の長さか単位のない数。em・ex などは文字の大きさで解く）と `viewBox` から決める：
//!
//! - 幅と高さが絶対の長さなら、それ
//! - viewBox があれば、% は viewBox の大きさに対する割合、片方（か壊れた値）は viewBox の縦横の比で補い、どちらもなければ
//!   viewBox の大きさ（壊れた viewBox（幅か高さが 0 以下）は無いもの）
//! - viewBox がなく、どちらかが欠ける・%・壊れた値なら、大きさは中身の外接矩形で決まる（木が要る）
//! - 決まった幅か高さが 0 か負なら `Invalid`（理由 `Size`。位置は外側の svg 要素）

use crate::budget::Budget;
use crate::error::{Error, Invalid, InvalidReason};
use crate::values::{Length, MathAt, Unit, Values, view_box};
use crate::xml::lex::Span;
use crate::xml::{self, KIND_ELEMENT, NS_NONE, NS_SVG, XmlDoc};

/// ユーザー単位の大きさ。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

pub use crate::pixmap::PixelSize;

/// 文書の大きさの決まり方。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SizeRule {
    /// 属性で決まる
    Known(Size),
    /// 中身の外接矩形で決まる（木が要る）。値は % を解く表示の領域の幅・高さ（書いた絶対の幅・高さ、% は 100 に対する
    /// 割合、書いていないか壊れた側は 100。usvg・Chrome と同じ。ADR-102）と、根の svg の viewBox の幅か高さが 0 か（何も
    /// 描かず、外接矩形だけを集める。ADR-102 (8)。読む段で 1 度だけ求め、木を作る段で読み直さない）
    Content((f64, f64), bool),
}

/// 大きさを中身で決める文書の表示の領域の既定（usvg の `Options::default_size` と同じ 100 × 100）。
pub(crate) const CONTENT_SIZED_VIEWPORT: (f64, f64) = (100.0, 100.0);

impl SizeRule {
    pub(crate) fn known(self) -> Option<Size> {
        match self {
            SizeRule::Known(s) => Some(s),
            SizeRule::Content(..) => None,
        }
    }

    /// 大きさを中身で決める文書で、根の svg の viewBox の幅か高さが 0 か（ADR-78 (7)・ADR-102 (8)）。
    pub(crate) fn zero_view_box(self) -> bool {
        matches!(self, SizeRule::Content(_, true))
    }

    /// % を解く根の表示の領域（大きさが決まる文書はその大きさ）。
    pub(crate) fn viewport(self) -> (f64, f64) {
        match self {
            SizeRule::Known(s) => (s.width, s.height),
            SizeRule::Content(v, _) => v,
        }
    }
}

/// 根の幅と高さの、`var()` を展開した値（`var()` でないか書き方の壊れた属性は None：属性の値を読む）。
pub(crate) type VarSides = [Option<Dim>; 2];

/// 幅か高さの属性：絶対の大きさ、割合、なしか壊れた値。
#[derive(Debug, Clone, Copy)]
pub(crate) enum Dim {
    Abs(f64),
    Pct(f64),
    No,
}

/// `var()` を展開した幅か高さ `v`（使うときに壊れた値なら None。根の文字の大きさは `font_size`）。直に書いた値と同じに決め、壊れた値・
/// 読めない値・負の値は書いていないのと同じ。Chrome 159 は、大きさを渡さない `<img>` では 0 にする形があるが、大きさを渡せばどれも描く。
pub(crate) fn var_side(v: Option<&[u8]>, font_size: f64, budget: &Budget<'_>) -> Result<Dim, Error> {
    let Some(v) = v else { return Ok(Dim::No) };
    Ok(match read_side(v, Span::new(0, v.len()), font_size, budget)? {
        Dim::Abs(x) | Dim::Pct(x) if x < 0.0 => Dim::No,
        d => d,
    })
}

/// 幅か高さの値 `s` の `range` を読む（書き方の壊れた値は [`Dim::No`]）。数学の関数は、割合だけの式なら割合、ほかは割合と vw などを
/// 0 とみて px の部分だけにする（Chrome は、自分の幅を割合の基準にして回しながら決めるので、頁で値が変わる。始まりの値は 0）。
fn read_side(s: &[u8], range: Span, font_size: f64, budget: &Budget<'_>) -> Result<Dim, Error> {
    let unit_px = |v: f64, unit: Unit| match side(&Length::new(v, unit), font_size) {
        Dim::Abs(x) => Some(x),
        _ => unit.viewport().then_some(0.0),
    };
    let math_at = MathAt { px: &unit_px, basis: Some(0.0), numbers: true };
    let mut v = Values::new(s, range, budget_ref(budget)).with_math(math_at);
    let l = v.length(true)?;
    if !v.at_end()? {
        return Ok(Dim::No);
    }
    Ok(l.map_or(Dim::No, |l| side(&l, font_size)))
}

/// 幅か高さの長さ（px）。em・ex などは `font_size` で解く。
fn side(l: &Length, font_size: f64) -> Dim {
    let px = match l.unit {
        Unit::Percent => return Dim::Pct(l.value),
        Unit::Em | Unit::Rem | Unit::Ic => Some(l.value * font_size),
        Unit::Ex | Unit::Ch => Some(l.value * font_size * 0.5),
        Unit::Cap => Some(l.value * font_size * 0.7),
        _ => l.absolute_px(),
    };
    px.filter(|x| x.is_finite()).map_or(Dim::No, Dim::Abs)
}

/// 文書の大きさを決める。`font_size` は em・ex などを解く文字の大きさ（px）、`vars` は `var()` を展開した幅と高さ。
pub(crate) fn size_rule(
    doc: &XmlDoc,
    input: &[u8],
    font_size: f64,
    vars: VarSides,
    budget: &Budget<'_>,
) -> Result<SizeRule, Error> {
    let budget = budget_ref(budget);
    let Some(root) = doc.nodes.as_slice().first().filter(|n| n.kind == KIND_ELEMENT) else {
        return Ok(SizeRule::Content(CONTENT_SIZED_VIEWPORT, false));
    };
    if root.ns != NS_SVG || root.local.of(input) != b"svg" {
        return Ok(SizeRule::Content(CONTENT_SIZED_VIEWPORT, false));
    }
    let len = |name: &[u8], var: Option<Dim>| -> Result<Dim, Error> {
        if let Some(d) = var {
            return Ok(d);
        }
        let Some(a) = doc.find_attr(input, root, NS_NONE, name, budget)? else { return Ok(Dim::No) };
        let (buf, span) = attr_buf(doc, input, a);
        read_side(buf, span, font_size, budget)
    };
    let [var_w, var_h] = vars;
    let w = len(b"width", var_w)?;
    let h = len(b"height", var_h)?;
    let mut zero_vb = false;
    let vb = match doc.find_attr(input, root, NS_NONE, b"viewBox", budget)? {
        Some(a) => {
            let (buf, span) = attr_buf(doc, input, a);
            let v = view_box(buf, span, budget)?;
            zero_vb = v.is_some_and(|v| v.w <= 0.0 || v.h <= 0.0);
            v.filter(|v| v.w > 0.0 && v.h > 0.0)
        }
        None => None,
    };
    let size = match (w, h, vb) {
        (Dim::Abs(w), Dim::Abs(h), _) => (w, h),
        (w, h, Some(v)) => {
            let resolve = |d: Dim, full: f64| match d {
                Dim::Abs(x) => Some(x),
                Dim::Pct(p) => Some(full * p / 100.0),
                Dim::No => None,
            };
            match (resolve(w, v.w), resolve(h, v.h)) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, w * v.h / v.w),
                (None, Some(h)) => (h * v.w / v.h, h),
                (None, None) => (v.w, v.h),
            }
        }
        (w, h, None) => {
            // 大きさを中身で決める：% を解く表示の領域は書いた幅・高さ（% は 100 に対する割合）、ないか壊れた側は 100
            let base = |d: Dim, full: f64| match d {
                Dim::Abs(x) if x > 0.0 && x.is_finite() => x,
                Dim::Pct(p) if p > 0.0 && p.is_finite() => full * p / 100.0,
                _ => full,
            };
            let (fw, fh) = CONTENT_SIZED_VIEWPORT;
            return Ok(SizeRule::Content((base(w, fw), base(h, fh)), zero_vb));
        }
    };
    if !(size.0.is_finite() && size.1.is_finite() && size.0 > 0.0 && size.1 > 0.0) {
        return Err(Error::Invalid(Invalid { reason: InvalidReason::Size, position: Some(u64::from(root.pos)) }));
    }
    Ok(SizeRule::Known(Size { width: size.0, height: size.1 }))
}

/// 画素の大きさ（倍率を掛けたものを f32 にしてから四捨五入する。0.5 は遠い側・最小 1。resvg の `to_int_size` と同じ。
/// ADR-78 (5)）。倍率が有限で正でないか、画素の数が u32 を超えれば `Invalid`（`Argument`）。
pub(crate) fn to_pixels(size: Size, scale: f64) -> Result<PixelSize, Error> {
    let arg = || Error::Invalid(Invalid { reason: InvalidReason::Argument, position: None });
    if !(scale.is_finite() && scale > 0.0) {
        return Err(arg());
    }
    let px = |v: f64| -> Result<u32, Error> {
        // f32 にしてから丸める（resvg は大きさを f32 で持つ）
        let x = f64::from(((v * scale) as f32).round());
        let positive = v * scale > 0.0;
        if !(x.is_finite() && x <= f64::from(u32::MAX) && positive) {
            return Err(arg());
        }
        // 0 より大きく 0.5 未満は 1 にする
        Ok(if x < 1.0 { 1 } else { x as u32 })
    };
    Ok(PixelSize { width: px(size.width)?, height: px(size.height)? })
}

/// 属性の値の置き場と範囲。
fn attr_buf<'a>(doc: &'a XmlDoc, input: &'a [u8], a: &xml::Attr) -> (&'a [u8], Span) {
    if a.flags & xml::FLAG_IN_STORE != 0 { (doc.store.as_slice(), a.value) } else { (input, a.value) }
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

#[cfg(test)]
mod tests;
