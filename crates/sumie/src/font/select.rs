//! 書体の選び方：総称と名前の並び・名前の当て方・家の中の照合・太字の書体と斜体の書体の見分け方。字ごとの代わりの書体は
//! [`super::fallback`]。
//!
//! - 名前は、家の名前（ID 16、なければ 1）・太さまで入った家の名前（同じ言語の ID 16 がある ID 1）・PostScript の名前（ID 6）の順に当てる。
//!   全体の名前（ID 4）では当てない
//! - PostScript の名前で当たった書体は、そのまま使う。太字（600 以上）・斜体・狭い幅・広い幅を求められて、その書体がそうでないときだけ、
//!   同じ家から選び直す（可変の書体は、軸を当てる前の姿で見る）
//! - 家の中は CSS Fonts の照合（幅 → 傾き → 太さ）。可変の書体の傾きと太さは、軸の範囲で照らす（幅は、書いてある段だけ）。どれも
//!   同じなら、太字の書体でない方 → 様式の名前が `Regular` か `Italic` の方 → 渡した順で先の方
//! - 太さは `OS/2` の値のまま照らす（太字の印では補わない。[`super::metrics`]）

use super::metrics::{AxisRange, Exception, Metrics, RegisteredAxis};
use super::name::NameKind;
use super::set::FontSet;
use super::spec::{Families, FontSpec, Slope};
use super::{FaceNo, basic::FaceRecord};
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::math;
use crate::mem::{MVec, Plain};

/// 印（旗と様式の名前）と太さだけでは macOS と食い違う書体（PostScript の名前。版に入る定数。determinism.md §8.1）。太字なのに印も太さも
/// ない 10、太字の旗が立つ太さ 500 の 2、斜体の旗が立つ筆記体の 2。
pub(crate) const EXCEPTIONS: [(&[u8], Exception); 14] = [
    (b"Impact", Exception::Bold),
    (b"Silom", Exception::Bold),
    (b"Krungthep", Exception::Bold),
    (b"Modak", Exception::Bold),
    (b"STHeiti", Exception::Bold),
    (b"JCHEadA", Exception::Bold),
    (b"BalooBhaijaan-Regular", Exception::Bold),
    (b"BMDoHyeon-OTF", Exception::Bold),
    (b"BMHANNAProOTF", Exception::Bold),
    (b"BMHANNA11yrsoldOTF", Exception::Bold),
    (b"Seravek-Medium", Exception::NotBold),
    (b"Seravek-MediumItalic", Exception::NotBold),
    (b"BrushScriptMT", Exception::NotSloped),
    (b"Zapfino", Exception::NotSloped),
];

/// 16.16 の 1。
const ONE: i32 = 1 << 16;
/// 太字の書体とみる太さと、太字を求めたとみる太さ（16.16）。
const BOLD: i32 = 600 * ONE;
/// CSS の太さの、狭い範囲の終わり（400〜500 は、500 までを先に探す）。
const REGULAR: i32 = 400 * ONE;
const MEDIUM: i32 = 500 * ONE;
/// ふつうの幅（%。16.16）。
const NORMAL_WIDTH: i32 = 100 * ONE;
/// 目盛りが CSS と違う書体（Skia）の、名前つきの段（Light・Regular・Bold・Black）を CSS の太さとみた値。
const STEPS: [i32; 4] = [300 * ONE, 400 * ONE, 700 * ONE, 900 * ONE];

/// 求める傾き（`oblique` の角度は見ない。向きだけを見る）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lean {
    /// 立体（`oblique 0deg` も）
    Upright,
    /// `italic`（右へ傾く。`ital` の軸も使う）
    Italic,
    /// 右へ傾く（正の角度の `oblique`。`ital` の軸は使わない）
    Forward,
    /// 左へ傾く（負の角度の `oblique`）
    Backward,
}

/// 求める太さ・幅・傾き（書体の指定のうち、書体の選び方に効くもの。覚えの鍵になるように整数で持つ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Want {
    /// 太さ（16.16。1〜1000）
    pub(crate) weight: i32,
    /// 幅（%。16.16）
    pub(crate) stretch: i32,
    pub(crate) lean: Lean,
}

impl Want {
    pub(crate) fn of(spec: &FontSpec<'_>) -> Want {
        let fixed = |x: f64, lo: f64, hi: f64| (math::clamp(x, lo, hi) * 65536.0).round() as i32;
        Want {
            weight: fixed(spec.weight, 1.0, 1000.0),
            stretch: fixed(spec.stretch, 0.0, 10000.0),
            lean: match spec.slope {
                Slope::Italic => Lean::Italic,
                Slope::Oblique(a) if a > 0.0 => Lean::Forward,
                Slope::Oblique(a) if a < 0.0 => Lean::Backward,
                Slope::Oblique(_) | Slope::Normal => Lean::Upright,
            },
        }
    }

    /// 覚えの鍵（太さと幅は 0 以上）。
    pub(super) fn words(&self) -> [u32; 3] {
        [self.weight.unsigned_abs(), self.stretch.unsigned_abs(), self.lean as u32]
    }

    /// PostScript の名前で当たった書体をそのまま使うか（[`satisfies`]）を決めるもの：太字・狭い・広い・傾きのどれを求めるか。
    pub(super) fn asks(&self) -> u32 {
        u32::from(self.weight >= BOLD)
            | u32::from(self.stretch < NORMAL_WIDTH) << 1
            | u32::from(self.stretch > NORMAL_WIDTH) << 2
            | (self.lean as u32) << 3
    }
}

/// 書体が、求めた値に対してどうなるか。合成（太らせ・傾け）をするかは、これを見て位置の単位が決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FaceStyle {
    /// 太さ（16.16）。可変の書体は、`wght` の軸で届くいちばん近い値（CSS の目盛り。代わりの書体が実際に描く `wght` は、
    /// 名前つきの実体の値なので、これと違う）
    pub(crate) weight: i32,
    /// 求めた太さに `wght` の軸が届いたか（軸のない書体は偽）。届いたなら太らせない
    pub(crate) reached: bool,
    /// 太字の書体か
    pub(crate) bold: bool,
    /// 斜体の書体か
    pub(crate) sloped: bool,
    /// 傾きの軸（`slnt`・`ital`）を持つか
    pub(crate) slant_axis: bool,
    /// 傾きの軸で、求めた向きへ傾くか（立体を求めたら偽）。傾くなら、合成でもう一度傾けない
    pub(crate) slants: bool,
}

/// 軸の目盛りが CSS の太さ（1〜1000）か。違う書体（Skia の `wght` は 0.48〜3.2）は、名前つきの段から選ぶ。
pub(crate) fn weight_axis_is_css(r: &AxisRange) -> bool {
    r.min >= ONE && r.max <= 1000 * ONE
}

/// 書体の幅（%。16.16）。幅の軸があっても、書いてある段（`usWidthClass`）だけを見る（Chrome と同じ）。元は 0.1% の単位（多くて 2000）
/// なので、あふれない。
fn static_width(m: &Metrics) -> i32 {
    i32::try_from((i64::from(m.stretch) << 16) / 10).unwrap_or(NORMAL_WIDTH)
}

/// 軸を当てる前の太さ（16.16）。
fn static_weight(m: &Metrics) -> i32 {
    i32::from(m.weight).saturating_mul(ONE)
}

/// 太さ `weight`（16.16）で描くとき、太字の書体か：例外の表 → 太さが 600 以上か、太字の印（旗か様式の名前）。
fn is_bold(m: &Metrics, weight: i32) -> bool {
    match m.exception {
        Exception::Bold => true,
        Exception::NotBold => false,
        Exception::NotSloped | Exception::None => weight >= BOLD || m.bold,
    }
}

/// 斜体の書体か：例外の表 → 傾きの印（旗か様式の名前）。
fn is_sloped(m: &Metrics) -> bool {
    m.sloped && m.exception != Exception::NotSloped
}

/// 書体の太さの範囲（16.16）。
fn weight_range(m: &Metrics, want: &Want) -> (i32, i32) {
    match m.axis(RegisteredAxis::Weight) {
        Some(r) if weight_axis_is_css(&r) => (r.min, r.max),
        Some(_) => {
            let w = nearest_step(want);
            (w, w)
        }
        None => (static_weight(m), static_weight(m)),
    }
}

/// [`STEPS`] のうち、CSS Fonts の照合の順でいちばん先の段。狭い段と広い段に太字はない（軸の値を作る [`super::axes`] は、書体の名前つきの
/// 実体から、同じ順で選ぶ）。
fn nearest_step(want: &Want) -> i32 {
    let mut best = (Gap::weight(want.weight, (REGULAR, REGULAR)), REGULAR);
    for s in STEPS {
        let gap = Gap::weight(want.weight, (s, s));
        if gap < best.0 && (s != STEPS[2] || want.stretch == NORMAL_WIDTH) {
            best = (gap, s);
        }
    }
    best.1
}

/// 書体が、求めた値に対してどうなるか（傾きの照らし・同点の決め・合成が使う）。太字の書体・斜体の書体の見分け方は [`is_bold`]・[`is_sloped`]
/// だけに置き、太さは、可変の書体なら軸を当てたあとで見る。
pub(crate) fn face_style(m: &Metrics, want: &Want) -> FaceStyle {
    let axis = m.axis(RegisteredAxis::Weight);
    let (min, max) = weight_range(m, want);
    let weight = want.weight.max(min).min(max);
    let (slnt, ital) = (m.axis(RegisteredAxis::Slant), m.axis(RegisteredAxis::Italic));
    // `slnt` は、右へ傾くのが負の角度
    let slants = match want.lean {
        Lean::Upright => false,
        Lean::Italic => slnt.is_some_and(|r| r.min < 0) || ital.is_some_and(|r| r.max >= ONE),
        Lean::Forward => slnt.is_some_and(|r| r.min < 0),
        Lean::Backward => slnt.is_some_and(|r| r.max > 0),
    };
    FaceStyle {
        weight,
        reached: match axis {
            Some(r) if weight_axis_is_css(&r) => weight == want.weight,
            // 目盛りの違う書体は、段の並びの内なら届いたとみる
            Some(_) => (STEPS[0]..=STEPS[3]).contains(&want.weight),
            None => false,
        },
        bold: is_bold(m, weight),
        sloped: is_sloped(m),
        slant_axis: slnt.is_some() || ital.is_some(),
        slants,
    }
}

/// 求めた値と範囲の離れ方（CSS Fonts の照合の 1 段）。小さいほどよい：範囲に入る → 先に探す側 → 後に探す側。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Gap {
    side: u8,
    distance: u32,
}

impl Gap {
    /// `below`・`above` は、範囲が求めた値より小さい側・大きい側にあるときの順。
    fn of(want: i32, (min, max): (i32, i32), below: u8, above: u8) -> Gap {
        if want < min {
            Gap { side: above, distance: min.abs_diff(want) }
        } else if want > max {
            Gap { side: below, distance: want.abs_diff(max) }
        } else {
            Gap { side: 0, distance: 0 }
        }
    }

    /// 幅：100% 以下を求めたら狭い方から、超えれば広い方から。
    fn width(want: i32, width: i32) -> Gap {
        let (below, above) = if want <= NORMAL_WIDTH { (1, 2) } else { (2, 1) };
        Gap::of(want, (width, width), below, above)
    }

    /// 太さ：400〜500 は 500 まで → 細い方 → 太い方、400 未満は細い方から、500 を超えれば太い方から。
    fn weight(want: i32, range: (i32, i32)) -> Gap {
        if want < REGULAR {
            Gap::of(want, range, 1, 2)
        } else if want > MEDIUM {
            Gap::of(want, range, 2, 1)
        } else {
            Gap::of(want, range, 2, if range.0 <= MEDIUM { 1 } else { 3 })
        }
    }
}

/// 家の中の照合の順位（小さいほどよい。欄の順に比べる）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Rank {
    width: Gap,
    /// 求めた傾きと違うか
    slope: bool,
    weight: Gap,
    bold: bool,
    /// 様式の名前が `Regular`・`Italic` でないか
    other: bool,
}

impl Rank {
    pub(super) fn of(m: &Metrics, want: &Want) -> Rank {
        let style = face_style(m, want);
        Rank {
            width: Gap::width(want.stretch, static_width(m)),
            slope: match want.lean {
                Lean::Upright => style.sloped,
                Lean::Italic | Lean::Forward | Lean::Backward => !(style.sloped || style.slants),
            },
            weight: Gap::weight(want.weight, weight_range(m, want)),
            bold: style.bold,
            other: !m.plain,
        }
    }
}

/// PostScript の名前で当たった書体を、そのまま使ってよいか（求めた太字・斜体・狭い幅・広い幅を満たすか）。可変の書体の名前は既定の実体を
/// 指すので、軸は当てずに見る（Chrome と同じ）。選び直しても、家の中の照合は軸を当てて見るので、たいていは同じ書体に戻る。
fn satisfies(m: &Metrics, want: &Want) -> bool {
    let width = static_width(m);
    (want.weight < BOLD || is_bold(m, static_weight(m)))
        && (want.lean == Lean::Upright || is_sloped(m))
        && (want.stretch >= NORMAL_WIDTH || width < NORMAL_WIDTH)
        && (want.stretch <= NORMAL_WIDTH || width > NORMAL_WIDTH)
}

/// 総称の書体の名前。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "S が `font-family` の名前を見分け、T が呼び手の並びに置き換える")]
pub(crate) enum Generic {
    Serif,
    SansSerif,
    Cursive,
    Fantasy,
    Monospace,
    SystemUi,
    Math,
}

/// `font-family` の名前 1 つ（escape を解き、引用符のない名前は空白を 1 つにまとめたもの）が総称か。引用符つきの名前は総称でないが、
/// `system-ui`（大文字と小文字は同じ）と `BlinkMacSystemFont`（書いたままの形だけ）は引用符があっても効く（Chrome と同じ）。言語では
/// 替えない。
#[allow(dead_code, reason = "S が `font-family` の名前を見分ける")]
pub(crate) fn generic(name: &[u8], quoted: bool) -> Option<Generic> {
    if name == b"BlinkMacSystemFont" || name.eq_ignore_ascii_case(b"system-ui") {
        return Some(Generic::SystemUi);
    }
    if quoted {
        return None;
    }
    let is = |s: &[u8]| name.eq_ignore_ascii_case(s);
    Some(match () {
        () if is(b"serif") => Generic::Serif,
        () if is(b"sans-serif") => Generic::SansSerif,
        () if is(b"cursive") => Generic::Cursive,
        () if is(b"fantasy") => Generic::Fantasy,
        () if is(b"monospace") => Generic::Monospace,
        () if is(b"math") => Generic::Math,
        () => return None,
    })
}

/// 名前の並びを組む入れ物（`font-family` の計算した値と、呼び手の並びから [`Families`] を作る）。
pub(crate) struct FamilyNames<'b> {
    names: MVec<'b, u8>,
    ends: MVec<'b, u32>,
}

#[allow(dead_code, reason = "T が書体の指定を作る")]
impl<'b> FamilyNames<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> FamilyNames<'b> {
        FamilyNames { names: MVec::new(budget), ends: MVec::new(budget) }
    }

    /// 呼び手の並びから。
    pub(crate) fn of(budget: &'b Budget<'b>, names: &[&str]) -> Result<FamilyNames<'b>, Error> {
        let mut out = FamilyNames::new(budget);
        for n in names {
            out.add(n.as_bytes())?;
        }
        Ok(out)
    }

    /// 名前を 1 つ足す（書いたまま。引用符つきの名前はこれ）。
    pub(crate) fn add(&mut self, name: &[u8]) -> Result<(), Error> {
        self.names.append_slice(name)?;
        self.end()
    }

    /// 引用符のない名前を足す：語（識別子）を空白 1 つでつなぐ。
    pub(crate) fn add_words<'w>(&mut self, words: impl Iterator<Item = &'w [u8]>) -> Result<(), Error> {
        for (i, w) in words.enumerate() {
            if i > 0 {
                self.names.push(b' ')?;
            }
            self.names.append_slice(w)?;
        }
        self.end()
    }

    /// 並びをそのまま後ろに足す（総称を、呼び手の割り当ての並びに置き換える）。
    pub(crate) fn add_all(&mut self, names: Families<'_>) -> Result<(), Error> {
        for i in 0..names.ends.len() {
            self.ends.budget().spend(cost::OP_STEP)?;
            if let Some(n) = names.get(i) {
                self.add(n)?;
            }
        }
        Ok(())
    }

    fn end(&mut self) -> Result<(), Error> {
        let end = u32::try_from(self.names.len()).map_err(|_| self.names.budget().too_large())?;
        self.ends.push(end)
    }

    pub(crate) fn families(&self) -> Families<'_> {
        Families { names: self.names.as_slice(), ends: self.ends.as_slice() }
    }
}

/// 番号がない印。
pub(super) const NONE: u32 = u32::MAX;

/// 照合の相手になる書体の組：名前の組（`group`）か、書体 1 つ（`group` が [`NONE`] のとき `face`）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Place {
    group: u32,
    face: u32,
}

impl Plain for Place {}

impl Place {
    /// 相手のない組。
    pub(super) const NONE: Place = Place { group: NONE, face: NONE };

    /// 覚えの鍵。
    pub(super) fn words(self) -> [u32; 2] {
        [self.group, self.face]
    }

    fn one(no: FaceNo) -> Place {
        Place { group: NONE, face: no.0 }
    }

    /// 書体の家（家の名前がなければ、その書体だけ）。
    pub(super) fn family(set: &FontSet, no: FaceNo) -> Place {
        match set.family_no(no) {
            Some(group) => Place { group, face: NONE },
            None => Place::one(no),
        }
    }

    /// 相手の書体（渡した順）。
    pub(super) fn faces<'a>(&'a self, set: &'a FontSet) -> impl Iterator<Item = (FaceNo, &'a FaceRecord)> {
        let one = [FaceNo(self.face)];
        let (group, one) = if self.group == NONE { (&[][..], Some(one)) } else { (set.group(self.group), None) };
        group.iter().copied().chain(one.into_iter().flatten()).filter_map(|no| Some((no, set.record(no)?)))
    }
}

/// 名前 1 つの当たり。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Hit {
    /// 当たった組（PostScript の名前なら、その書体の家）
    place: Place,
    /// PostScript の名前で当たった書体（ほかの名前なら [`NONE`]）
    named: u32,
}

impl Plain for Hit {}

impl Hit {
    /// 同じ当たりを見分ける鍵。
    pub(super) fn words(self) -> [u32; 3] {
        let [group, face] = self.place.words();
        [group, face, self.named]
    }

    /// 名前を当てる（家の名前 → 太さまで入った家の名前 → PostScript の名前）。
    pub(super) fn of(set: &FontSet, budget: &Budget<'_>, name: &[u8]) -> Result<Option<Hit>, Error> {
        for kind in [NameKind::Family, NameKind::Legacy] {
            if let Some(group) = set.find(budget, kind, name)? {
                return Ok(Some(Hit { place: Place { group, face: NONE }, named: NONE }));
            }
        }
        let first = set.named(budget, NameKind::Postscript, name)?.first();
        Ok(first.map(|&no| Hit { place: Place::family(set, no), named: no.0 }))
    }

    /// 求めた値での相手。
    pub(super) fn place(&self, set: &FontSet, want: &Want) -> Place {
        let no = FaceNo(self.named);
        match set.record(no) {
            Some(r) if self.named != NONE && satisfies(&r.metrics, want) => Place::one(no),
            _ => self.place,
        }
    }
}

/// `place` の書体のうち `holds` が真のものから、CSS の照合で 1 つを選ぶ（どれも同じ順位なら、渡した順で先のもの）。順位がよくなる
/// ときだけ `holds` を聞く。
pub(super) fn best(
    set: &FontSet,
    budget: &Budget<'_>,
    place: Place,
    want: &Want,
    mut holds: impl FnMut(FaceNo, &FaceRecord) -> Result<bool, Error>,
) -> Result<Option<FaceNo>, Error> {
    let mut found: Option<(Rank, FaceNo)> = None;
    for (no, r) in place.faces(set) {
        budget.spend(cost::MATCH_FACE)?;
        let rank = Rank::of(&r.metrics, want);
        if found.is_none_or(|(b, _)| rank < b) && holds(no, r)? {
            found = Some((rank, no));
        }
    }
    Ok(found.map(|(_, no)| no))
}

#[cfg(test)]
mod tests;
