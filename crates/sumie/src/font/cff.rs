//! CFF の輪郭（`CFF ` の表。Adobe の技術ノート 5176）と、Type 2 の命令の並び（技術ノート 5177）。3 次の曲線のまま書く。
//!
//! - 命令の並びは 16.16 の整数で計算し、位置は 64 ビットの整数で足す。副手続きは再帰でなく、戻る位置の積み上げで呼ぶ
//! - hint は、`hintmask` の後ろのバイト数を数えるためだけに読む。幅（引数の並びの頭に付く余りの数）は使わない（送りは `hmtx`）
//! - `endchar` の古い合成（seac）：StandardEncoding の 2 つの字を、土台・アクセントの順に描く。中でもう 1 度の合成と、CID の書体の
//!   合成は壊れ扱い
//! - 仕様に決めのないものの決め（版に入る）：
//!   - `random` は、いつも 1/2
//!   - `endchar` のないまま終わる並びは、そこで終わる。いちばん外の `return` も終わり（CoreText は、この字形を空にする）。`return` の
//!     ない副手続きは、呼び手に戻る（CoreText は、字形をそこで終える）。どちらも本物の書体では見ていない
//!   - 引数の数が合わない・決まっていない命令・0 で割る・負の平方根・置き場の外は、壊れている（輪郭を空にする）。hint の命令の
//!     余りの引数は捨てる。`put` していない所の `get` は 0
//!   - 行列（FontMatrix）は [`font_matrix`]
//! - 上限：引数の積み上げ [`MAX_STACK`]・副手続きの深さ [`MAX_CALLS`]（どちらも仕様の数）・命令と数の合計 [`MAX_STEPS`]（合成の 2 つと
//!   DICT の分も合わせて）
//! - CFF2 は v1 の外

use super::GlyphId;
use super::basic::Face;
use super::bytes::{clipped, cut, i16_at, i32_at, tail, u16_at};
use super::outline::State;
use super::sfnt::Table;
use crate::budget::Budget;
use crate::cost;
use crate::error::Error;
use crate::geom::{PathWriter, Point, Transform};
use crate::math;

/// 引数の積み上げの深さ・副手続きの呼び出しの深さ（仕様の上限。版に入る定数。実物の最大は 48 と 9）。
pub(crate) const MAX_STACK: usize = 48;
pub(crate) const MAX_CALLS: usize = 10;
/// 1 つの字形で読む命令と数の合計の頭打ち（版に入る定数。実物の最大は 6,517）。
pub(crate) const MAX_STEPS: u32 = 1 << 16;

/// 16.16 の 1。
const ONE: i32 = 1 << 16;
/// `random` の値（仕様は 0 より大きく 1 以下の乱数）。
const RANDOM: i32 = ONE / 2;

/// 読みを止めた理由。
enum Stop {
    /// 壊れているか、上限を超えた
    State(State),
    Error(Error),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Stop {
        Stop::Error(e)
    }
}

const BROKEN: Stop = Stop::State(State::Broken);

/// 残りの歩数。1 歩ごとに手間を払う。
struct Steps<'s, 'c> {
    budget: &'s Budget<'c>,
    left: u32,
}

impl Steps<'_, '_> {
    fn step(&mut self) -> Result<(), Stop> {
        self.budget.spend(cost::CFF_STEP)?;
        self.left = self.left.checked_sub(1).ok_or(Stop::State(State::TooComplex))?;
        Ok(())
    }

    /// DICT の引数の値。読めない実数は壊れている。
    fn number(&self, v: Arg<'_>) -> Result<f64, Stop> {
        match v {
            Arg::Whole(v) => Ok(v.into()),
            Arg::Real(digits) => {
                // 19 字までは f64 への読みが速い道で終わる。長いものは、作り方しだいで 1 つ 10 µs かかる
                let n = digits.len().saturating_mul(2);
                self.budget.spend(if n <= 20 { cost::number(n as u64) } else { cost::CFF_LONG_REAL })?;
                real(digits).ok_or(BROKEN)
            }
        }
    }

    /// 位置か長さ。書いていない・負の数・大きすぎる数・端数のある数なら 0（ない）になる。
    fn place(&self, v: Option<Arg<'_>>) -> Result<usize, Stop> {
        let Some(v) = v else { return Ok(0) };
        let v = self.number(v)?;
        Ok(if v >= 0.0 && v <= f64::from(i32::MAX) && v.fract() == 0.0 { v as usize } else { 0 })
    }
}

/// 項目の並び（INDEX）。
#[derive(Debug, Clone, Copy)]
struct Index<'a> {
    /// 並びの頭から、表の終わりまで
    d: &'a [u8],
    count: usize,
    /// 位置 1 つのバイト数（1〜4）
    size: usize,
}

impl<'a> Index<'a> {
    const EMPTY: Index<'static> = Index { d: &[], count: 0, size: 1 };

    /// `at` にある並び。数が 0 なら、数の 2 バイトだけ。
    fn read(table: &'a [u8], at: usize) -> Option<Index<'a>> {
        let d = tail(table, at)?;
        let count = usize::from(u16_at(d, 0)?);
        let size = if count == 0 { 1 } else { usize::from(*d.get(2)?) };
        (1..=4).contains(&size).then_some(Index { d, count, size })
    }

    /// 項目の中身の始まりの 1 つ前（位置は 1 から数える）。
    fn base(&self) -> usize {
        self.count.saturating_add(1).saturating_mul(self.size).saturating_add(2)
    }

    fn offset(&self, i: usize) -> Option<usize> {
        let bytes = cut(self.d, i.checked_mul(self.size)?.checked_add(3)?, self.size)?;
        let v = bytes.iter().fold(0u32, |v, &b| v << 8 | u32::from(b));
        self.base().checked_add(usize::try_from(v).ok().filter(|&v| v != 0)?)
    }

    /// `i` 番目の項目。
    fn get(&self, i: usize) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let (from, to) = (self.offset(i)?, self.offset(i.checked_add(1)?)?);
        cut(self.d, from, to.checked_sub(from)?)
    }

    /// 並びのすぐ後ろの位置（`at` は並びの位置）。
    fn end(&self, at: usize) -> Option<usize> {
        at.checked_add(if self.count == 0 { 2 } else { self.offset(self.count)? })
    }

    /// 副手続きの番号（偏りを足したもの）の中身。
    fn subr(&self, no: i32) -> Option<&'a [u8]> {
        let bias = match self.count {
            0..1240 => 107,
            1240..33900 => 1131,
            _ => 32768,
        };
        self.get(usize::try_from(no.checked_add(bias)?).ok()?)
    }
}

/// DICT の引数 1 つ。実数は、使うものだけを、並びを読み終えてから数にする（[`Steps::number`]）。
#[derive(Debug, Clone, Copy)]
enum Arg<'a> {
    Whole(i32),
    /// 半バイトずつの 10 進の字（終わりの印のある所まで）
    Real(&'a [u8]),
}

/// DICT から読む値。
#[derive(Debug, Clone, Copy, Default)]
struct Dict {
    charset: usize,
    char_strings: usize,
    /// 長さと位置
    private: Option<(usize, usize)>,
    subrs: usize,
    matrix: Option<[f64; 6]>,
    fd_array: usize,
    fd_select: usize,
    cid: bool,
    kind: Option<f64>,
}

impl Dict {
    /// DICT を読む。使う値だけを取り、ほかは飛ばす。同じ命令が 2 度あれば、後のもの。
    fn read(steps: &mut Steps<'_, '_>, d: &[u8]) -> Result<Dict, Stop> {
        let (mut charset, mut char_strings, mut subrs, mut kind) = (None, None, None, None);
        let (mut fd_array, mut fd_select, mut private, mut matrix, mut cid) = (None, None, None, None, false);
        let (mut args, mut n) = ([Arg::Whole(0); MAX_STACK], 0usize);
        let mut at = 0usize;
        while let Some(&b) = d.get(at) {
            steps.step()?;
            at = at.saturating_add(1);
            let (value, size) = match b {
                0..=21 => {
                    let args = args.get(..n).unwrap_or(&[]);
                    let op = if b == 12 {
                        let second = *d.get(at).ok_or(BROKEN)?;
                        at = at.saturating_add(1);
                        u16::from(second) | ESCAPE
                    } else {
                        u16::from(b)
                    };
                    let last = args.last().copied();
                    match op {
                        15 => charset = last,
                        17 => char_strings = last,
                        18 => {
                            private = match args {
                                [.., size, at] => Some((*size, *at)),
                                _ => None,
                            }
                        }
                        19 => subrs = last,
                        CHARSTRING_TYPE => kind = last,
                        FONT_MATRIX => matrix = <[Arg<'_>; 6]>::try_from(args).ok(),
                        ROS => cid = true,
                        FD_ARRAY => fd_array = last,
                        FD_SELECT => fd_select = last,
                        _ => {}
                    }
                    n = 0;
                    continue;
                }
                28 => (i16_at(d, at).map(|v| Arg::Whole(v.into())), 2),
                29 => (i32_at(d, at).map(Arg::Whole), 4),
                30 => {
                    let digits = real_digits(tail(d, at).unwrap_or(&[])).ok_or(BROKEN)?;
                    steps.budget.spend(cost::scan(digits.len() as u64))?;
                    (Some(Arg::Real(digits)), digits.len())
                }
                32..=254 => {
                    let (v, size) = small_number(b, d.get(at).copied()).ok_or(BROKEN)?;
                    (Some(Arg::Whole(v.into())), size)
                }
                _ => (None, 0),
            };
            *args.get_mut(n).ok_or(BROKEN)? = value.ok_or(BROKEN)?;
            n = n.saturating_add(1);
            at = at.saturating_add(size);
        }
        Ok(Dict {
            charset: steps.place(charset)?,
            char_strings: steps.place(char_strings)?,
            private: match private {
                Some((size, at)) => Some((steps.place(Some(size))?, steps.place(Some(at))?)),
                None => None,
            },
            subrs: steps.place(subrs)?,
            matrix: match matrix {
                Some([a, b, c, d, e, f]) => Some([
                    steps.number(a)?,
                    steps.number(b)?,
                    steps.number(c)?,
                    steps.number(d)?,
                    steps.number(e)?,
                    steps.number(f)?,
                ]),
                None => None,
            },
            fd_array: steps.place(fd_array)?,
            fd_select: steps.place(fd_select)?,
            cid,
            kind: match kind {
                Some(v) => Some(steps.number(v)?),
                None => None,
            },
        })
    }
}

/// 2 バイトの命令（12 の後ろの番号）の印。
const ESCAPE: u16 = 0x100;
const CHARSTRING_TYPE: u16 = ESCAPE | 6;
const FONT_MATRIX: u16 = ESCAPE | 7;
const ROS: u16 = ESCAPE | 30;
const FD_ARRAY: u16 = ESCAPE | 36;
const FD_SELECT: u16 = ESCAPE | 37;

/// 1〜2 バイトの整数（頭の `b` が 32〜254。DICT と命令の並びで同じ）と、頭の後ろのバイト数。
fn small_number(b: u8, next: Option<u8>) -> Option<(i16, usize)> {
    let (b, w) = (i16::from(b), next.map(i16::from));
    let pair = |b: i16, w: i16| b.saturating_mul(256).saturating_add(w).saturating_add(108);
    match b {
        32..=246 => Some((b.saturating_sub(139), 0)),
        247..=250 => Some((pair(b.saturating_sub(247), w?), 1)),
        251..=254 => Some((pair(b.saturating_sub(251), w?).saturating_neg(), 1)),
        _ => None,
    }
}

/// DICT の実数の、半バイトの字の数の頭打ち。超える実数のある DICT は壊れている。
const MAX_DIGITS: usize = 64;

/// 実数の、終わりの印（半バイトの 15）のある所までのバイト列。
fn real_digits(d: &[u8]) -> Option<&[u8]> {
    let near = clipped(d, 0, MAX_DIGITS / 2 + 1);
    let last = near.iter().position(|&b| b >> 4 == 15 || b & 15 == 15)?;
    let digits = near.get(..=last)?;
    // 65 字目が字で、終わりの印がその後ろなら長すぎる
    (last < MAX_DIGITS / 2 || digits.last()? >> 4 == 15).then_some(digits)
}

/// 実数の値。読めないもの・有限でないものは `None`。
fn real(digits: &[u8]) -> Option<f64> {
    // 1 字が 2 バイト（E-）になっても収まる
    let mut text = [0u8; 2 * MAX_DIGITS];
    let mut n = 0usize;
    for half in digits.iter().flat_map(|&b| [b >> 4, b & 15]).take_while(|&half| half != 15) {
        let c: &[u8] = match half {
            0..=9 => &[b'0'.saturating_add(half)],
            10 => b".",
            11 => b"E",
            12 => b"E-",
            14 => b"-",
            _ => return None,
        };
        for &c in c {
            *text.get_mut(n)? = c;
            n = n.saturating_add(1);
        }
    }
    let v: f64 = core::str::from_utf8(text.get(..n)?).ok()?.parse().ok()?;
    v.is_finite().then_some(v)
}

/// 書体の単位から 1 em の座標への変形。`None` なら 1/upem 倍。
///
/// 書体の単位は `head` の upem で決まり、行列はふつう 1/upem の丸めた書き方なので、次の行列は「1/upem」と読む：
/// - どちらの DICT にも書いていない
/// - 1/upem との違いが 2⁻¹⁰ の内（丸めた書き方。整数の座標を整数のまま保つ）
/// - 値が有限でない・つぶれる（行列式が 0）・大きさか平行移動が 1/upem・1 em から 256 倍より離れている（ありえない行列）
///
/// ほかは書いてあるとおりに掛ける（平行移動は 1 em の単位）。仕様の既定（0.001 倍）とちょうど同じ行列は、upem が 1000 でない書体に
/// 書いてあっても 1/upem 倍とみなす（両方の DICT がそうなら、1 度だけ）。CID の書体は、FD の行列のあとに上の DICT の行列を掛ける（書いてある方だけでよい）。
fn font_matrix(top: Option<[f64; 6]>, part: Option<[f64; 6]>, upem: u16) -> Option<Transform> {
    let upem = f64::from(upem);
    let default = Some([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]);
    if top == default && part == default {
        return None;
    }
    let of = |m: [f64; 6]| {
        let [a, b, c, d, e, f] = if Some(m) == default { [1.0 / upem, 0.0, 0.0, 1.0 / upem, 0.0, 0.0] } else { m };
        Transform { a, b, c, d, e, f }
    };
    let m = match (top.map(of), part.map(of)) {
        (None, None) => return None,
        (Some(m), None) | (None, Some(m)) => m,
        (Some(top), Some(part)) => top.then(&part),
    };
    let linear = [m.a, m.b, m.c, m.d].map(|v| (v * upem).abs());
    let size = linear.iter().fold(0.0, |s, &v| math::max(s, v));
    let moved = math::max(m.e.abs(), m.f.abs());
    let near = |v: f64| (v * upem - 1.0).abs() <= 1.0 / 1024.0;
    let straight = m.b == 0.0 && m.c == 0.0 && m.e == 0.0 && m.f == 0.0;
    let plain = straight && near(m.a) && near(m.d);
    let odd = !m.finite() || m.det() == 0.0 || !(1.0 / 256.0..=256.0).contains(&size) || moved > 256.0;
    (!plain && !odd).then_some(m)
}

/// 書体の `CFF ` の表。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cff<'a> {
    table: &'a [u8],
    upem: u16,
    globals: Index<'a>,
    chars: Index<'a>,
    /// `charset` の位置（0〜2 は決まった並び）
    charset: usize,
    matrix: Option<[f64; 6]>,
    fonts: Fonts<'a>,
}

/// 副手続きの組。
#[derive(Debug, Clone, Copy)]
enum Fonts<'a> {
    One(Index<'a>),
    /// CID の書体：FD の並びと、字形から FD の番号を引く表
    Many(Index<'a>, &'a [u8]),
}

impl<'a> Cff<'a> {
    /// 表の頭と、いちばん上の DICT を読む（壊れていれば `None`）。
    pub(super) fn open(budget: &Budget<'_>, face: Face<'a>) -> Result<Option<Cff<'a>>, Error> {
        let Some(table) = face.table(Table::Cff) else { return Ok(None) };
        let mut steps = Steps { budget, left: MAX_STEPS };
        match Cff::read_head(&mut steps, table, face.record().upem) {
            Ok(cff) => Ok(Some(cff)),
            Err(Stop::State(_)) => Ok(None),
            Err(Stop::Error(e)) => Err(e),
        }
    }

    fn read_head(steps: &mut Steps<'_, '_>, table: &'a [u8], upem: u16) -> Result<Cff<'a>, Stop> {
        let head = (table.first(), table.get(2));
        let (Some(1), Some(&size)) = head else { return Err(BROKEN) };
        // 名前・上の DICT・文字列・共通の副手続きが、頭の後ろにこの順で並ぶ
        let after = |at: usize| Index::read(table, at).and_then(|index| Some((index, index.end(at)?)));
        let (_, at) = after(usize::from(size)).ok_or(BROKEN)?;
        let (dicts, at) = after(at).ok_or(BROKEN)?;
        let (_, at) = after(at).ok_or(BROKEN)?;
        let globals = Index::read(table, at).ok_or(BROKEN)?;
        let top = Dict::read(steps, dicts.get(0).ok_or(BROKEN)?)?;
        if top.char_strings == 0 || top.kind.is_some_and(|k| k != 2.0) {
            return Err(BROKEN);
        }
        let chars = Index::read(table, top.char_strings).ok_or(BROKEN)?;
        let fonts = if top.cid {
            if top.fd_array == 0 || top.fd_select == 0 {
                return Err(BROKEN);
            }
            let fonts = Index::read(table, top.fd_array).ok_or(BROKEN)?;
            Fonts::Many(fonts, tail(table, top.fd_select).ok_or(BROKEN)?)
        } else {
            Fonts::One(subrs(steps, table, &top)?)
        };
        Ok(Cff { table, upem, globals, chars, charset: top.charset, matrix: top.matrix, fonts })
    }

    /// 字形 `g` の輪郭を `out` に書く（途中で止まったら、書いた分は呼び手が消す）。
    pub(super) fn run(&self, budget: &Budget<'_>, g: GlyphId, out: &mut PathWriter<'_, '_>) -> Result<State, Error> {
        let mut steps = Steps { budget, left: MAX_STEPS };
        match self.glyph(&mut steps, g, out) {
            Ok(()) => Ok(State::Read),
            Err(Stop::State(s)) => Ok(s),
            Err(Stop::Error(e)) => Err(e),
        }
    }

    fn glyph(&self, steps: &mut Steps<'_, '_>, g: GlyphId, out: &mut PathWriter<'_, '_>) -> Result<(), Stop> {
        let code = self.chars.get(g.0.into()).ok_or(BROKEN)?;
        let (locals, matrix) = match self.fonts {
            Fonts::One(locals) => (locals, None),
            Fonts::Many(fonts, select) => {
                let no = select_font(steps, select, g.0).map_err(Stop::Error)?.ok_or(BROKEN)?;
                let dict = Dict::read(steps, fonts.get(no.into()).ok_or(BROKEN)?)?;
                (subrs(steps, self.table, &dict)?, dict.matrix)
            }
        };
        let mut pen = Pen {
            out,
            matrix: font_matrix(self.matrix, matrix, self.upem),
            unit: f64::from(self.upem) * f64::from(ONE),
            x: 0,
            y: 0,
            open: false,
        };
        let mut machine = Machine::new(self.globals, locals);
        let Some(accent) = machine.run(steps, code, &mut pen)? else { return Ok(()) };
        // 古い合成：土台は原点に、アクセントは書いてあるずらしに
        if matches!(self.fonts, Fonts::Many(..)) {
            return Err(BROKEN);
        }
        for (code, x, y) in [(accent.base, 0, 0), (accent.accent, accent.x, accent.y)] {
            let g = self.standard_glyph(steps, code)?;
            (pen.x, pen.y) = (x.into(), y.into());
            let mut machine = Machine::new(self.globals, locals);
            if machine.run(steps, self.chars.get(g).ok_or(BROKEN)?, &mut pen)?.is_some() {
                return Err(BROKEN);
            }
        }
        Ok(())
    }

    /// StandardEncoding の番号の字の字形の番号（`charset` を頭から探す。1 歩ずつ払うが、[`MAX_STEPS`] には数えない）。
    fn standard_glyph(&self, steps: &Steps<'_, '_>, code: u8) -> Result<usize, Stop> {
        let sid = standard_sid(code).ok_or(BROKEN)?;
        match self.charset {
            // ISOAdobe：字形の番号が、そのまま文字列の番号
            0 => return Ok(sid.into()),
            // Expert・ExpertSubset には、合成に使う字がない
            1 | 2 => return Err(BROKEN),
            _ => {}
        }
        let d = tail(self.table, self.charset).ok_or(BROKEN)?;
        let form = *d.first().ok_or(BROKEN)?;
        let (mut at, mut g) = (1usize, 1usize);
        while g < self.chars.count {
            steps.budget.spend(cost::CFF_STEP)?;
            let first = u16_at(d, at).ok_or(BROKEN)?;
            // 範囲の後ろの、残りの数
            let (more, size) = match form {
                0 => (Some(0), 2),
                1 => (d.get(at.saturating_add(2)).map(|&b| u16::from(b)), 3),
                2 => (u16_at(d, at.saturating_add(2)), 4),
                _ => (None, 0),
            };
            let more = more.ok_or(BROKEN)?;
            if let Some(k) = sid.checked_sub(first).filter(|&k| k <= more) {
                return Ok(g.saturating_add(k.into()));
            }
            g = g.saturating_add(usize::from(more)).saturating_add(1);
            at = at.saturating_add(size);
        }
        Err(BROKEN)
    }
}

/// DICT が指す Private の中の、副手続きの並び（なければ空）。
fn subrs<'a>(steps: &mut Steps<'_, '_>, table: &'a [u8], dict: &Dict) -> Result<Index<'a>, Stop> {
    let Some((size, at)) = dict.private else { return Ok(Index::EMPTY) };
    let private = Dict::read(steps, cut(table, at, size).ok_or(BROKEN)?)?;
    if private.subrs == 0 {
        return Ok(Index::EMPTY);
    }
    // Private の頭からの位置
    Index::read(table, at.saturating_add(private.subrs)).ok_or(BROKEN)
}

/// 字形の FD の番号（FDSelect の形 0 と 3）。
fn select_font(steps: &Steps<'_, '_>, d: &[u8], g: u16) -> Result<Option<u8>, Error> {
    match d.first() {
        Some(0) => Ok(d.get(usize::from(g).saturating_add(1)).copied()),
        Some(3) => {
            let count = usize::from(u16_at(d, 1).unwrap_or(0));
            let first = |k: usize| u16_at(d, k.saturating_mul(3).saturating_add(3));
            // g より後ろから始まる最初の範囲（始まりは増える順。数の 1 つ後ろは、終わりの次の字形）
            let (mut lo, mut hi) = (0usize, count);
            while lo < hi {
                steps.budget.spend(cost::SEARCH_STEP)?;
                let mid = lo.saturating_add(hi.saturating_sub(lo) / 2);
                if first(mid).is_some_and(|f| f <= g) {
                    lo = mid.saturating_add(1);
                } else {
                    hi = mid;
                }
            }
            let inside = first(count).is_some_and(|end| g < end);
            let row = lo.checked_sub(1).filter(|_| inside);
            Ok(row.and_then(|k| d.get(k.saturating_mul(3).saturating_add(5)).copied()))
        }
        _ => Ok(None),
    }
}

/// StandardEncoding の番号の、文字列の番号（SID。技術ノート 5176 の付録 A・B）。
fn standard_sid(code: u8) -> Option<u16> {
    /// （始まり, 終わり, 始まりの文字列の番号）
    const RUNS: [(u8, u8, u8); 14] = [
        (32, 126, 1),
        (161, 175, 96),
        (177, 180, 111),
        (182, 189, 115),
        (191, 191, 123),
        (193, 200, 124),
        (202, 203, 132),
        (205, 208, 134),
        (225, 225, 138),
        (227, 227, 139),
        (232, 235, 140),
        (241, 241, 144),
        (245, 245, 145),
        (248, 251, 146),
    ];
    let &(first, _, sid) = RUNS.iter().find(|r| (r.0..=r.1).contains(&code))?;
    Some(u16::from(code.checked_sub(first)?).saturating_add(sid.into()))
}

/// 今の点を持ち、輪郭を書く口。
struct Pen<'p, 'v, 'b> {
    out: &'p mut PathWriter<'v, 'b>,
    matrix: Option<Transform>,
    /// 16.16 の 1 em（行列がないとき、これで割る）
    unit: f64,
    /// 今の点（16.16 の書体の単位）
    x: i64,
    y: i64,
    /// 輪郭を書き始めたか
    open: bool,
}

impl Pen<'_, '_, '_> {
    fn move_by(&mut self, dx: i64, dy: i64) -> Point {
        self.x = self.x.saturating_add(dx);
        self.y = self.y.saturating_add(dy);
        self.here()
    }

    fn here(&self) -> Point {
        let (x, y) = (self.x as f64, self.y as f64);
        match &self.matrix {
            None => Point::new(x / self.unit, y / self.unit),
            Some(m) => m.apply(Point::new(x / f64::from(ONE), y / f64::from(ONE))),
        }
    }

    /// 開いている輪郭を閉じる。
    fn close(&mut self) -> Result<(), Error> {
        if self.open {
            self.out.close()?;
            self.open = false;
        }
        Ok(())
    }

    /// 移動は、次に描くときに書く（何も描かない輪郭を残さない）。
    fn begin(&mut self) -> Result<(), Error> {
        if !self.open {
            let p = self.here();
            self.out.move_to(p)?;
            self.open = true;
        }
        Ok(())
    }

    fn line_by(&mut self, dx: i32, dy: i32) -> Result<(), Error> {
        self.begin()?;
        let p = self.move_by(dx.into(), dy.into());
        self.out.line_to(p)
    }

    /// 差は、前の点から順に。
    fn curve_by(&mut self, [dxa, dya, dxb, dyb, dxc, dyc]: [i64; 6]) -> Result<(), Error> {
        self.begin()?;
        let (a, b) = (self.move_by(dxa, dya), self.move_by(dxb, dyb));
        let c = self.move_by(dxc, dyc);
        self.out.cubic_to(a, b, c)
    }
}

/// 古い合成で頼まれた 2 つの字（StandardEncoding の番号）と、アクセントのずらし（16.16）。
struct Accent {
    base: u8,
    accent: u8,
    x: i32,
    y: i32,
}

/// 命令の並びを動かすもの。
struct Machine<'a> {
    globals: Index<'a>,
    locals: Index<'a>,
    /// 引数の積み上げ（16.16）
    stack: [i32; MAX_STACK],
    n: usize,
    /// 副手続きから戻ったときに読む残り
    calls: [&'a [u8]; MAX_CALLS],
    depth: usize,
    /// `put`・`get` の置き場
    store: [i32; 32],
    stems: usize,
    /// 幅の付きうる命令（積み上げを空にする命令の 1 つ目）を過ぎたか
    begun: bool,
}

/// 並びの頭から `N` 個を取る（足りなければ `None`。並びは変えない）。
fn take<const N: usize>(a: &mut &[i32]) -> Option<[i32; N]> {
    let (head, rest) = a.split_first_chunk::<N>()?;
    *a = rest;
    Some(*head)
}

/// 足りなければ壊れている。
fn need<const N: usize>(a: &mut &[i32]) -> Result<[i32; N], Stop> {
    take(a).ok_or(BROKEN)
}

impl<'a> Machine<'a> {
    fn new(globals: Index<'a>, locals: Index<'a>) -> Machine<'a> {
        Machine {
            globals,
            locals,
            stack: [0; MAX_STACK],
            n: 0,
            calls: [&[]; MAX_CALLS],
            depth: 0,
            store: [0; 32],
            stems: 0,
            begun: false,
        }
    }

    fn push(&mut self, v: i32) -> Result<(), Stop> {
        *self.stack.get_mut(self.n).ok_or(Stop::State(State::TooComplex))? = v;
        self.n = self.n.saturating_add(1);
        Ok(())
    }

    fn pop(&mut self) -> Result<i32, Stop> {
        self.n = self.n.checked_sub(1).ok_or(BROKEN)?;
        self.stack.get(self.n).copied().ok_or(BROKEN)
    }

    /// 移動の命令の引数（1 つ目の命令なら、頭に幅が付いてよい）。
    fn moves<const N: usize>(&mut self) -> Result<[i32; N], Stop> {
        let mut a = self.stack.get(..self.n).unwrap_or(&[]);
        if !self.begun && a.len() == N.saturating_add(1) {
            need::<1>(&mut a)?;
        }
        let v = need(&mut a)?;
        if a.is_empty() { Ok(v) } else { Err(BROKEN) }
    }

    /// 命令の並び `code` を終わりまで動かす。古い合成で終わったら、その 2 つの字を返す。
    fn run(
        &mut self,
        steps: &mut Steps<'_, '_>,
        code: &'a [u8],
        pen: &mut Pen<'_, '_, '_>,
    ) -> Result<Option<Accent>, Stop> {
        let mut code = code;
        loop {
            let Some((&b, mut rest)) = code.split_first() else {
                // 命令の並びの終わり：副手続きなら戻り、いちばん外なら終わり
                match self.back() {
                    Some(outer) => code = outer,
                    None => break,
                }
                continue;
            };
            steps.step()?;
            match b {
                28 => {
                    self.push(i32::from(i16_at(rest, 0).ok_or(BROKEN)?).saturating_mul(ONE))?;
                    rest = tail(rest, 2).ok_or(BROKEN)?;
                }
                32..=254 => {
                    let (v, size) = small_number(b, rest.first().copied()).ok_or(BROKEN)?;
                    self.push(i32::from(v).saturating_mul(ONE))?;
                    rest = tail(rest, size).ok_or(BROKEN)?;
                }
                255 => {
                    self.push(i32_at(rest, 0).ok_or(BROKEN)?)?;
                    rest = tail(rest, 4).ok_or(BROKEN)?;
                }
                // callsubr・callgsubr
                10 | 29 => {
                    let from = if b == 10 { self.locals } else { self.globals };
                    let inner = from.subr(self.pop()? >> 16).ok_or(BROKEN)?;
                    *self.calls.get_mut(self.depth).ok_or(Stop::State(State::TooComplex))? = rest;
                    self.depth = self.depth.saturating_add(1);
                    rest = inner;
                }
                // return
                11 => match self.back() {
                    Some(outer) => rest = outer,
                    None => break,
                },
                12 => {
                    let (&op, after) = rest.split_first().ok_or(BROKEN)?;
                    rest = after;
                    self.two_byte(steps, op, pen)?;
                }
                14 => return self.end(pen),
                _ => rest = self.clearing(b, rest, pen)?,
            }
            code = rest;
        }
        pen.close()?;
        Ok(None)
    }

    /// 副手続きから戻る（いちばん外なら `None`）。
    fn back(&mut self) -> Option<&'a [u8]> {
        self.depth = self.depth.checked_sub(1)?;
        self.calls.get(self.depth).copied()
    }

    /// endchar。引数が 4 つ（と幅）あれば、古い合成。
    fn end(&mut self, pen: &mut Pen<'_, '_, '_>) -> Result<Option<Accent>, Stop> {
        pen.close()?;
        if self.n == 0 || (self.n == 1 && !self.begun) {
            return Ok(None);
        }
        let [x, y, base, accent] = self.moves()?;
        let code = |v: i32| u8::try_from(v >> 16).map_err(|_| BROKEN);
        Ok(Some(Accent { base: code(base)?, accent: code(accent)?, x, y }))
    }

    /// 積み上げを空にする 1 バイトの命令（hint・移動・線・曲線）。命令の後ろの残りを返す。
    fn clearing(&mut self, op: u8, rest: &'a [u8], pen: &mut Pen<'_, '_, '_>) -> Result<&'a [u8], Stop> {
        let mut rest = rest;
        match op {
            // hstem・vstem・hstemhm・vstemhm・hintmask・cntrmask（後ろの 2 つの前の引数は、書かれていない vstemhm）
            1 | 3 | 18 | 23 | 19 | 20 => {
                self.stems = self.stems.saturating_add(self.n / 2);
                if op == 19 || op == 20 {
                    rest = tail(rest, self.stems.saturating_add(7) / 8).ok_or(BROKEN)?;
                }
            }
            4 | 21 | 22 => {
                let [dx, dy] = match op {
                    21 => self.moves()?,
                    22 => self.moves::<1>().map(|[dx]| [dx, 0])?,
                    _ => self.moves::<1>().map(|[dy]| [0, dy])?,
                };
                pen.close()?;
                pen.move_by(dx.into(), dy.into());
            }
            _ => draw_segments(op, self.stack.get(..self.n).unwrap_or(&[]), pen)?,
        }
        self.n = 0;
        self.begun = true;
        Ok(rest)
    }

    /// 12 で始まる 2 バイトの命令（flex・計算・dotsection）。
    fn two_byte(&mut self, steps: &Steps<'_, '_>, op: u8, pen: &mut Pen<'_, '_, '_>) -> Result<(), Stop> {
        let truth = |t: bool| if t { ONE } else { 0 };
        let fixed = |v: i64| i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX });
        let answer = match op {
            // dotsection（使わなくなった hint）と flex は、積み上げを空にする
            0 | 34..=37 => {
                if op != 0 {
                    draw_flex(op, self.stack.get(..self.n).unwrap_or(&[]), pen)?;
                }
                self.n = 0;
                self.begun = true;
                return Ok(());
            }
            3 | 4 | 10 | 11 | 12 | 15 | 24 => {
                let (b, a) = (self.pop()?, self.pop()?);
                let (wide_a, wide_b) = (i64::from(a), i64::from(b));
                match op {
                    3 => truth(a != 0 && b != 0),
                    4 => truth(a != 0 || b != 0),
                    10 => a.saturating_add(b),
                    11 => a.saturating_sub(b),
                    // 商も積も、いちばん近い数へ（半分は大きい方へ）
                    12 => {
                        // 割る数を正にしてから、⌊(2a + b) ÷ 2b⌋
                        let (a, b) =
                            if b < 0 { (wide_a.saturating_neg(), wide_b.saturating_neg()) } else { (wide_a, wide_b) };
                        let twice = a.saturating_mul(1 << 17).saturating_add(b);
                        fixed(twice.checked_div_euclid(b.saturating_mul(2)).ok_or(BROKEN)?)
                    }
                    15 => truth(a == b),
                    _ => fixed(wide_a.saturating_mul(wide_b).saturating_add(1 << 15) >> 16),
                }
            }
            5 => truth(self.pop()? == 0),
            9 => self.pop()?.saturating_abs(),
            14 => self.pop()?.saturating_neg(),
            18 => {
                self.pop()?;
                return Ok(());
            }
            20 => {
                let (i, v) = (self.pop()?, self.pop()?);
                *self.slot(i)? = v;
                return Ok(());
            }
            21 => {
                let i = self.pop()?;
                *self.slot(i)?
            }
            22 => {
                let (v2, v1, s2, s1) = (self.pop()?, self.pop()?, self.pop()?, self.pop()?);
                if v1 <= v2 { s1 } else { s2 }
            }
            23 => RANDOM,
            26 => {
                let v = self.pop()?;
                if v < 0 {
                    return Err(BROKEN);
                }
                (f64::from(v) * f64::from(ONE)).sqrt().round() as i32
            }
            27 => {
                let v = self.pop()?;
                self.push(v)?;
                v
            }
            28 => {
                let (b, a) = (self.pop()?, self.pop()?);
                self.push(b)?;
                a
            }
            29 => {
                // 負の番号は、いちばん上
                let i = usize::try_from(self.pop()? >> 16).unwrap_or(0);
                let k = self.n.checked_sub(i.saturating_add(1)).ok_or(BROKEN)?;
                self.stack.get(k).copied().ok_or(BROKEN)?
            }
            30 => return self.roll(steps),
            _ => return Err(BROKEN),
        };
        self.push(answer)
    }

    /// `put`・`get` の置き場。
    fn slot(&mut self, i: i32) -> Result<&mut i32, Stop> {
        usize::try_from(i >> 16).ok().and_then(|i| self.store.get_mut(i)).ok_or(BROKEN)
    }

    /// 上の N 個を、J だけ上へ回す。
    fn roll(&mut self, steps: &Steps<'_, '_>) -> Result<(), Stop> {
        let (j, n) = (self.pop()? >> 16, self.pop()? >> 16);
        steps.budget.spend(cost::CFF_STEP.saturating_mul(8))?;
        let size = usize::try_from(n).map_err(|_| BROKEN)?;
        let first = self.n.checked_sub(size).ok_or(BROKEN)?;
        // 0 個なら何もしない
        let Some(by) = j.checked_rem_euclid(n).and_then(|j| usize::try_from(j).ok()) else { return Ok(()) };
        let old = self.stack;
        let old = old.get(first..self.n).unwrap_or(&[]);
        let turned = old.iter().cycle().skip(size.saturating_sub(by));
        for (to, &v) in self.stack.get_mut(first..self.n).unwrap_or(&mut []).iter_mut().zip(turned) {
            *to = v;
        }
        Ok(())
    }
}

/// 線と曲線の命令。引数はちょうど使い切る（1 つも描かないのも壊れている）。
fn draw_segments(op: u8, args: &[i32], pen: &mut Pen<'_, '_, '_>) -> Result<(), Stop> {
    let mut a = args;
    match op {
        // rlineto・rlinecurve（終わりの 6 つが曲線）
        5 | 25 => {
            let end = if op == 5 { 0 } else { 6 };
            loop {
                let [dx, dy] = need(&mut a)?;
                pen.line_by(dx, dy)?;
                if a.len() <= end {
                    break;
                }
            }
            if op == 25 {
                pen.curve_by(need(&mut a)?.map(i64::from))?;
            }
        }
        // hlineto・vlineto：横と縦を交互に
        6 | 7 => {
            let mut across = op == 6;
            loop {
                let [d] = need(&mut a)?;
                if across {
                    pen.line_by(d, 0)?
                } else {
                    pen.line_by(0, d)?
                }
                across = !across;
                if a.is_empty() {
                    break;
                }
            }
        }
        // rrcurveto・rcurveline（終わりの 2 つが線）
        8 | 24 => {
            let end = if op == 8 { 0 } else { 2 };
            loop {
                pen.curve_by(need(&mut a)?.map(i64::from))?;
                if a.len() <= end {
                    break;
                }
            }
            if op == 24 {
                let [dx, dy] = need(&mut a)?;
                pen.line_by(dx, dy)?;
            }
        }
        // vvcurveto・hhcurveto：始めと終わりが縦（横）を向く。余りの 1 つは、1 本目の始めの向きの横（縦）
        26 | 27 => {
            let mut side = 0;
            if a.len() % 4 == 1 {
                [side] = need(&mut a)?;
            }
            loop {
                let [d1, dxb, dyb, d3] = need(&mut a)?;
                let d = if op == 26 { [side, d1, dxb, dyb, 0, d3] } else { [d1, side, dxb, dyb, d3, 0] };
                pen.curve_by(d.map(i64::from))?;
                side = 0;
                if a.is_empty() {
                    break;
                }
            }
        }
        // vhcurveto・hvcurveto：始めの向きが縦と横で交互。余りの 1 つは、終わりの曲線の終わりの向きのずれ
        30 | 31 => {
            let mut across = op == 31;
            loop {
                let [d1, dxb, dyb, d3] = need(&mut a)?;
                let mut side = 0;
                if a.len() == 1 {
                    [side] = need(&mut a)?;
                }
                let d = if across { [d1, 0, dxb, dyb, side, d3] } else { [0, d1, dxb, dyb, d3, side] };
                pen.curve_by(d.map(i64::from))?;
                across = !across;
                if a.is_empty() {
                    break;
                }
            }
        }
        _ => return Err(BROKEN),
    }
    if a.is_empty() { Ok(()) } else { Err(BROKEN) }
}

/// flex の命令（浅い曲線 2 つ。線に置き換えず、いつも曲線で描く）。
fn draw_flex(op: u8, args: &[i32], pen: &mut Pen<'_, '_, '_>) -> Result<(), Stop> {
    let mut a = args;
    let sum = |v: &[i64]| v.iter().fold(0i64, |s, &d| s.saturating_add(d));
    let (first, second) = match op {
        34 => {
            let [dx1, dx2, dy2, dx3, dx4, dx5, dx6] = need(&mut a)?.map(i64::from);
            ([dx1, 0, dx2, dy2, dx3, 0], [dx4, 0, dx5, dy2.saturating_neg(), dx6, 0])
        }
        35 => {
            let (first, second) = (need(&mut a)?.map(i64::from), need(&mut a)?.map(i64::from));
            // 線に置き換える深さ。使わない
            need::<1>(&mut a)?;
            (first, second)
        }
        36 => {
            let [dx1, dy1, dx2, dy2, dx3, dx4, dx5, dy5, dx6] = need(&mut a)?.map(i64::from);
            // 始めの高さに戻る
            ([dx1, dy1, dx2, dy2, dx3, 0], [dx4, 0, dx5, dy5, dx6, sum(&[dy1, dy2, dy5]).saturating_neg()])
        }
        _ => {
            let first @ [dx1, dy1, dx2, dy2, dx3, dy3] = need(&mut a)?.map(i64::from);
            let [dx4, dy4, dx5, dy5, d6] = need(&mut a)?.map(i64::from);
            let (dx, dy) = (sum(&[dx1, dx2, dx3, dx4, dx5]), sum(&[dy1, dy2, dy3, dy4, dy5]));
            // 終わりは、始めから大きく動いた向きに d6 だけ動き、もう片方は始めに戻る
            let along = dx.unsigned_abs() > dy.unsigned_abs();
            let (dx6, dy6) = if along { (d6, dy.saturating_neg()) } else { (dx.saturating_neg(), d6) };
            (first, [dx4, dy4, dx5, dy5, dx6, dy6])
        }
    };
    if !a.is_empty() {
        return Err(BROKEN);
    }
    pen.curve_by(first)?;
    pen.curve_by(second)?;
    Ok(())
}

#[cfg(test)]
mod tests;
