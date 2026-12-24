//! 書体の太さ・幅・傾き・高さ（`OS/2`・`head`・`hhea`・`post`）と、可変の軸と名前つきの実体（`fvar`）。
//!
//! - 上と下の高さは `hhea`（Chrome と同じ。`USE_TYPO_METRICS` の旗は見ない）。`hhea` の上が 0 以下なら `OS/2` の typo、それも 0 以下
//!   なら win。下は符号を外した大きさ
//! - 太さは `OS/2` の値のまま（10〜1000 の外は 400）。`OS/2` を 400 のままにした太字の書体が macOS に多いが、太さは補わずに太字の印
//!   （`bold`）を付ける（家の中の太さの照らしは、Chrome も書いてある値でする）。`OS/2` のない（か、太さの欄の前で切れた）書体だけは、`head` の太字の旗があれば 700、
//!   なければ 400（Chrome は、`OS/2` のない Courier の太字を Courier-Bold で描く）
//! - 太字の印は、旗（`head`・`OS/2`）か様式の名前。傾きの印も同じ。`post` の角度だけが 0 でない書体（筆記体など）は、傾いた書体と
//!   みなさない。太さが 600 以上か（可変の書体では、選んだ軸の値で見る）と合わせて決めるのは、選ぶ側（`select::face_style`）

use super::basic::{Quota, Stop};
use super::bytes::{Records, i16_at, i32_at, u16_at};
use super::name::Style;
use super::sfnt::{Table, TableDir, Tag};
use super::varstore::MAX_AXES;
use crate::mem::Plain;

/// 可変の軸の範囲（16.16。`fvar` の単位のまま）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AxisRange {
    pub(crate) min: i32,
    pub(crate) default: i32,
    pub(crate) max: i32,
}

impl Plain for AxisRange {}

/// 索引に範囲を持つ登録済みの軸（[`Metrics::axis`] の番号）。書体の選び方は `Width` を見ない（[`super::select`]）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegisteredAxis {
    Weight,
    Width,
    Slant,
    Italic,
}

/// 登録済みの軸の名前と、`Metrics::present` のビット（[`RegisteredAxis`] の順）。
const REGISTERED: [(&[u8; 4], u8); 4] = [(b"wght", 1), (b"wdth", 2), (b"slnt", 4), (b"ital", 8)];

/// 印（[`Metrics::bold`]・[`Metrics::sloped`]）が macOS と食い違う書体の印。[`super::select::EXCEPTIONS`] の名前で付ける。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exception {
    None,
    /// 太字の書体とみる
    Bold,
    /// 太字の書体とみない
    NotBold,
    /// 斜体の書体とみない
    NotSloped,
}

impl Plain for Exception {}

/// 書体 1 つの、選び方と位置に使う値。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Metrics {
    /// 上の高さと下の高さ（書体の単位。下は下向きに正）
    pub(crate) ascent: i32,
    pub(crate) descent: i32,
    /// `post` の傾きの角度（16.16。度。反時計回りに正で、右へ傾く書体は負）
    pub(crate) angle: i32,
    /// 登録済みの軸の範囲（ない軸は 0。あるかは `present`）
    axes: [AxisRange; 4],
    /// x の高さと大文字の高さ（書体の単位。0 は書いていない）
    pub(crate) x_height: i16,
    pub(crate) cap_height: i16,
    /// 太さ（`OS/2` の値。10〜1000）
    pub(crate) weight: u16,
    /// 幅（0.1% の単位。1000 がふつう）
    pub(crate) stretch: u16,
    /// 可変の軸の数（可変の書体でなければ 0）
    pub(crate) axis_count: u16,
    /// 登録済みの軸があるか（`RegisteredAxis` の番号のビット）
    present: u8,
    /// 太字の印：旗か様式の名前（太さは見ない）
    pub(crate) bold: bool,
    /// 傾きの印：旗か様式の名前（斜体と oblique を分けない）
    pub(crate) sloped: bool,
    /// 様式の名前が `Regular` か `Italic` か（太さも傾きも幅も同じ書体から選ぶときに使う）
    pub(crate) plain: bool,
    /// 上の印より先に見る例外（集まりを作り終えるときに付ける）
    pub(crate) exception: Exception,
    /// 絵の表（`sbix`）に、大きさの組が 1 つでもあるか（索引が付ける。絵文字は、何字かを絵だけの字形 1 つにまとめる）
    pub(crate) pictures: bool,
}

impl Plain for Metrics {}

/// `usWidthClass`（1〜9）の幅（0.1%）。
const STRETCH: [u16; 9] = [500, 625, 750, 875, 1000, 1125, 1250, 1500, 2000];

impl Metrics {
    pub(crate) const NONE: Metrics = Metrics {
        ascent: 0,
        descent: 0,
        angle: 0,
        axes: [AxisRange { min: 0, default: 0, max: 0 }; 4],
        x_height: 0,
        cap_height: 0,
        weight: 400,
        stretch: 1000,
        axis_count: 0,
        present: 0,
        bold: false,
        sloped: false,
        plain: false,
        exception: Exception::None,
        pictures: false,
    };

    /// 表を読む。`style` は様式の名前から読んだもの。
    pub(crate) fn read(file: &[u8], tables: &TableDir, style: Style, quota: &mut Quota<'_>) -> Result<Metrics, Stop> {
        let table = |t| tables.get(file, t).unwrap_or(&[]);
        let (os2, head, hhea) = (table(Table::Os2), table(Table::Head), table(Table::Hhea));
        let mut m = Metrics::NONE;

        let (mac, selection) = (u16_at(head, 44).unwrap_or(0), u16_at(os2, 62).unwrap_or(0));
        // fsSelection：0 は斜体・5 は太字・9 は oblique。macStyle：0 は太字・1 は斜体
        m.weight = match u16_at(os2, 4) {
            Some(w @ 10..=1000) => w,
            None if mac & 1 != 0 => 700,
            _ => 400,
        };
        m.bold = mac & 1 != 0 || selection & (1 << 5) != 0 || style.bold;
        m.sloped = mac & 2 != 0 || selection & (1 | 1 << 9) != 0 || style.sloped;
        m.plain = style.plain;
        let class = u16_at(os2, 6).and_then(|w| w.checked_sub(1)).map(usize::from);
        m.stretch = class.and_then(|k| STRETCH.get(k)).copied().unwrap_or(1000);
        m.angle = i32_at(table(Table::Post), 4).unwrap_or(0);

        let signed = |d: &[u8], at: usize| i32::from(i16_at(d, at).unwrap_or(0));
        let win = |at: usize| i32::from(u16_at(os2, at).unwrap_or(0));
        for (up, down) in [(signed(hhea, 4), signed(hhea, 6)), (signed(os2, 68), signed(os2, 70)), (win(74), win(76))] {
            if up > 0 {
                // 16 ビットの数の絶対値なので、あふれない
                (m.ascent, m.descent) = (up, down.saturating_abs());
                break;
            }
        }
        if u16_at(os2, 0).is_some_and(|version| version >= 2) {
            let height = |at: usize| i16_at(os2, at).filter(|&h| h > 0).unwrap_or(0);
            (m.x_height, m.cap_height) = (height(86), height(88));
        }

        if let Some(fvar) = tables.get(file, Table::Fvar).and_then(Fvar::read) {
            m.axis_count = u16::try_from(fvar.axes()).unwrap_or(0);
            quota.take(m.axis_count.into())?;
            for axis in (0..fvar.axes()).filter_map(|i| fvar.axis(i)) {
                let Some(k) = REGISTERED.iter().position(|t| *t.0 == axis.tag.0) else { continue };
                let bit = REGISTERED.get(k).map_or(0, |t| t.1);
                // 同じ軸が 2 つあれば、前のもの
                if let Some(r) = m.axes.get_mut(k)
                    && m.present & bit == 0
                {
                    *r = axis.range;
                    m.present |= bit;
                }
            }
        }
        Ok(m)
    }

    /// 登録済みの軸の範囲（ない軸は `None`）。
    pub(crate) fn axis(&self, a: RegisteredAxis) -> Option<AxisRange> {
        let bit = REGISTERED.get(a as usize)?.1;
        self.axes.get(a as usize).copied().filter(|_| self.present & bit != 0)
    }
}

/// `post` の `underlineThickness`（書体の単位。飾りの線の `from-font` の太さ）。表がないか、欄の前で切れていれば None。書体ごとの索引
/// （[`Metrics`]）には入れず、使う線のある書体だけ、描くときに読む。
#[allow(dead_code, reason = "飾りの線をつなぐ単位が読む")]
pub(crate) fn underline_thickness(post: &[u8]) -> Option<i16> {
    i16_at(post, 10)
}

/// 可変の軸 1 つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Axis {
    pub(crate) tag: Tag,
    /// 最小 ≤ 既定 ≤ 最大。そうでない軸は、既定の値に固定する（3 つとも既定の値）
    pub(crate) range: AxisRange,
}

/// 名前つきの実体 1 つ。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Instance<'a> {
    /// 名前の番号（`name` の ID）
    pub(crate) name: u16,
    coords: Records<'a>,
}

impl Instance<'_> {
    /// `axis` 番目の軸の値（16.16。`fvar` の単位）。
    pub(crate) fn coord(&self, axis: usize) -> Option<i32> {
        i32_at(self.coords.get(axis)?, 0)
    }
}

/// `fvar` の表。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fvar<'a> {
    axes: Records<'a>,
    instances: Records<'a>,
}

impl<'a> Fvar<'a> {
    /// 頭を読む。形が 1 でない・軸がないか [`MAX_AXES`] を超える・軸の並びが途中で切れているなら `None`（可変の書体とみなさない）。
    pub(crate) fn read(d: &'a [u8]) -> Option<Fvar<'a>> {
        let number = |k| u16_at(d, k).map(usize::from);
        let (at, n, size) = (number(4)?, number(8)?, number(10)?);
        if number(0)? != 1 || n == 0 || n > MAX_AXES || size < 20 {
            return None;
        }
        let axes = Records::new(d, at, n, size);
        if axes.len() != n {
            return None;
        }
        // 実体は軸の並びのすぐ後ろ。1 つに、番号・旗と、軸ごとの値がある（後ろに PostScript の名前の番号が付くことがある）
        let size = number(14)?;
        let whole = size >= n.saturating_mul(4).saturating_add(4);
        let from = at.saturating_add(n.saturating_mul(number(10)?));
        let instances = Records::new(d, from, if whole { number(12)? } else { 0 }, size);
        Some(Fvar { axes, instances })
    }

    /// 軸の数。
    pub(crate) fn axes(&self) -> usize {
        self.axes.len()
    }

    pub(crate) fn axis(&self, i: usize) -> Option<Axis> {
        let row = self.axes.get(i)?;
        let tag = Tag(row.first_chunk::<4>().copied()?);
        let (min, default, max) = (i32_at(row, 4)?, i32_at(row, 8)?, i32_at(row, 12)?);
        let ordered = min <= default && default <= max;
        let range =
            if ordered { AxisRange { min, default, max } } else { AxisRange { min: default, default, max: default } };
        Some(Axis { tag, range })
    }

    /// 名前つきの実体の数。
    pub(crate) fn instances(&self) -> usize {
        self.instances.len()
    }

    pub(crate) fn instance(&self, i: usize) -> Option<Instance<'a>> {
        let row = self.instances.get(i)?;
        Some(Instance { name: u16_at(row, 0)?, coords: Records::new(row, 4, self.axes.len(), 4) })
    }
}

#[cfg(test)]
mod tests;
