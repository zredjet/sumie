//! 可変の座標・点の差分・送り・高さを、仕様から本体と別に書いた読み（M5 の単位 V）。`tests/mutate_font_var.rs` とファズの対象
//! `font_var` が、本体の答えと照らす相手。
//!
//! [`super::naive`] と同じ流儀：ファイルの頭からの位置だけで読み、計算は i128 の分数で書く。遅くてよい。版に入る決め（16.16 への
//! 丸め方・上限・壊れ扱い・CSS の値の写し）は本体と同じものを、ここにもう 1 度書く。

use super::naive::{Answer, Font, Span, signed, varied};

const ONE: i128 = 65_536;
const MAX_AXES: usize = 64;
const MAX_REGIONS: usize = 2048;
const MAX_TUPLES: usize = 4096;
const MAX_DELTAS: usize = 1 << 20;

/// `font-style`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Normal,
    Italic,
    Oblique(f64),
}

/// 書体の指定。
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub weight: f64,
    pub stretch: f64,
    pub style: Style,
    pub size: f64,
    pub optical: bool,
    /// 代わりの書体として選んだ書体か
    pub substitute: bool,
    pub settings: Vec<([u8; 4], f64)>,
}

impl Default for Ask {
    fn default() -> Ask {
        let (style, settings) = (Style::Normal, Vec::new());
        Ask { weight: 400.0, stretch: 100.0, style, size: 16.0, optical: true, substitute: false, settings }
    }
}

/// 割り算の四捨五入（半分は大きい方へ）。
fn div(num: i128, den: i128) -> i128 {
    (2 * num + den).div_euclid(2 * den)
}

/// i32 の端で止める（送りと高さは、足すたびに止める決め）。
fn stop(v: i128) -> i128 {
    v.clamp(i32::MIN.into(), i32::MAX.into())
}

/// 16.16 の数に（端で止める）。
fn fixed(v: f64) -> i128 {
    stop((v * 65_536.0).round() as i128)
}

/// 段の名前を持つ実体 1 つ：CSS の太さ（目盛りの違う書体の段に使わない名前は `None`）・macOS の目盛りの太さ・幅（%）・実体の番号。
struct Step {
    css: Option<f64>,
    scale: i32,
    width: f64,
    at: usize,
}

/// 可変の軸 1 つ：名前と、最小・既定・最大（16.16）。
type Axis = ([u8; 4], [i128; 3]);

/// 書体 1 つの、可変の表の読み。
pub struct VarFace<'a> {
    file: &'a [u8],
    face: u32,
    font: Font<'a>,
    axes: Vec<Axis>,
    /// 名前つきの実体（名前の番号と、軸ごとの値）
    instances: Vec<(usize, Vec<i128>)>,
    /// 重みと差分の 1（本体と同じ読みでは 16.16 の 1。[`VarFace::fine`]）
    unit: i128,
}

impl<'a> VarFace<'a> {
    /// 可変の書体でなければ `None`。
    pub fn open(file: &'a [u8], face: u32) -> Option<VarFace<'a>> {
        let font = Font::open(file, face)?;
        let t = font.table(b"fvar")?;
        let num = |at: usize| font.num(t, at, 2);
        let long = |at: usize| font.num(t, at, 4).map(|v| i128::from(signed(v, 32)));
        let (first, n, size) = (num(4)?, num(8)?, num(10)?);
        if num(0)? != 1 || n == 0 || n > MAX_AXES || size < 20 {
            return None;
        }
        // 最後の軸までの全部が、表の中にある
        font.num(t, first + n * size - 1, 1)?;
        let mut axes = Vec::new();
        for k in 0..n {
            let row = first + k * size;
            let tag: [u8; 4] = std::array::from_fn(|i| font.num(t, row + i, 1).unwrap_or(0) as u8);
            let r = [long(row + 4)?, long(row + 8)?, long(row + 12)?];
            axes.push((tag, if r.is_sorted() { r } else { [r[1]; 3] }));
        }
        let each = num(14)?;
        let mut instances = Vec::new();
        for k in 0..num(12)? {
            let row = first + n * size + k * each;
            if each < 4 + 4 * n || font.num(t, row + each - 1, 1).is_none() {
                break;
            }
            let values = (0..n).filter_map(|a| long(row + 4 + 4 * a)).collect();
            instances.push((num(row)?, values));
        }
        Some(VarFace { file, face, font, axes, instances, unit: ONE })
    }

    /// 重みと差分を 2⁻⁴⁰ までの細かさで計算する読み（16.16 の丸めで分かれた答えの、本当の値を見る）。
    pub fn fine(&self) -> VarFace<'a> {
        VarFace {
            file: self.file,
            face: self.face,
            font: Font::open(self.file, self.face).expect("前に開けた"),
            axes: self.axes.clone(),
            instances: self.instances.clone(),
            unit: 1 << 40,
        }
    }

    pub fn axes(&self) -> &[Axis] {
        &self.axes
    }

    fn axis(&self, tag: &[u8; 4]) -> Option<[i128; 3]> {
        self.axes.iter().find(|a| &a.0 == tag).map(|a| a.1)
    }

    /// 段の名前を持つ実体（名前の記録の順）。
    fn steps(&self) -> Vec<Step> {
        let mut found = Vec::new();
        let Some(t) = self.font.table(b"name") else { return found };
        let num = |at: usize| self.font.num(t, at, 2);
        for row in (0..num(2).unwrap_or(0).min(4096)).map(|k| 6 + 12 * k) {
            let field = |k: usize| num(row + 2 * k);
            // 途中で切れた記録で終わる
            let (Some(p), Some(e), Some(l), Some(id), Some(len), Some(at), Some(texts)) =
                (field(0), field(1), field(2), field(3), field(4), field(5), num(4))
            else {
                break;
            };
            if !((p == 0 && l == 0) || (p, e, l) == (1, 0, 0) || (p == 3 && l == 0x409)) || len > 64 {
                continue;
            }
            let Some(text) = (0..len).map(|k| self.font.num(t, texts + at + k, 1)).collect::<Option<Vec<_>>>() else {
                continue;
            };
            let text: String =
                text.into_iter().filter(|b| *b != 0).map(|b| (b as u8 as char).to_ascii_lowercase()).collect();
            if text.chars().count() > 32 {
                continue;
            }
            // 傾きの語は読み飛ばし、太さの語と幅の語が 1 つまで。ほかの語があれば段でない
            let (mut weights, mut widths, mut other) = (Vec::new(), Vec::new(), false);
            for word in text.split(' ') {
                match word {
                    "italic" | "oblique" => {}
                    "condensed" => widths.push(75.0),
                    "extended" => widths.push(125.0),
                    "ultralight" => weights.push((None, -80)),
                    "thin" => weights.push((None, -70)),
                    "extralight" => weights.push((None, -60)),
                    "light" => weights.push((Some(300.0), -40)),
                    "regular" => weights.push((Some(400.0), 0)),
                    "medium" => weights.push((None, 23)),
                    "semibold" | "demibold" => weights.push((None, 30)),
                    "bold" => weights.push((Some(700.0), 40)),
                    "heavy" | "extrabold" => weights.push((None, 56)),
                    "black" => weights.push((Some(900.0), 62)),
                    _ => other = true,
                }
            }
            if other || weights.len() > 1 || widths.len() > 1 {
                continue;
            }
            let (css, scale) = weights.first().copied().unwrap_or((Some(400.0), 0));
            let width = widths.first().copied().unwrap_or(100.0);
            for (at, i) in self.instances.iter().enumerate().take(512) {
                if i.0 == id {
                    found.push(Step { css, scale, width, at });
                }
            }
        }
        found
    }

    /// 目盛りが CSS と違う書体の段：CSS Fonts の照合で当たる実体。
    fn css_step(&self, ask: &Ask) -> Option<usize> {
        let mut found: Vec<(f64, f64, usize)> =
            self.steps().iter().filter_map(|s| Some((s.css?, s.width, s.at))).collect();
        // 探す順に並べた値のうち、最初に当たるもの
        let order = |want: f64, up_first: bool, have: Vec<f64>| -> Option<f64> {
            let near = |up: bool| {
                have.iter()
                    .copied()
                    .filter(|v| if up { *v >= want } else { *v <= want })
                    .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()))
            };
            near(up_first).or(near(!up_first))
        };
        // 16.16 にした値で比べる
        let (want_w, want_s) = (fixed(ask.weight) as f64 / 65_536.0, fixed(ask.stretch) as f64 / 65_536.0);
        let width = order(want_s, want_s > 100.0, found.iter().map(|f| f.1).collect())?;
        found.retain(|f| f.1 == width);
        let have: Vec<f64> = found.iter().map(|f| f.0).collect();
        let weight = if (400.0..=500.0).contains(&want_w) {
            let middle: Vec<f64> = have.iter().copied().filter(|v| *v >= want_w && *v <= 500.0).collect();
            order(want_w, true, middle).or(order(want_w, false, have))
        } else {
            order(want_w, want_w > 500.0, have)
        }?;
        found.iter().filter(|f| f.0 == weight).map(|f| f.2).min()
    }

    /// 代わりの書体の段：幅が 100% に近いもののうち、丸めた太さに近い実体。
    fn near_step(&self, ask: &Ask) -> Option<usize> {
        let hundreds = (fixed(ask.weight) + 50 * ONE).div_euclid(100 * ONE);
        let want = match hundreds {
            ..=1 => -80,
            2 => -60,
            3 => -40,
            4 => 0,
            5 => 23,
            6 => 30,
            7 => 40,
            8 => 56,
            _ => 62,
        };
        let steps = self.steps();
        let width = steps.iter().map(|s| (s.width - 100.0).abs()).min_by(f64::total_cmp)?;
        let same = || steps.iter().filter(|s| (s.width - 100.0).abs() == width);
        let near = same().map(|s| (s.scale - want).abs()).min()?;
        same().filter(|s| (s.scale - want).abs() == near).map(|s| s.at).min()
    }

    /// 指定に当たる軸の値（`fvar` の目盛り。16.16）。
    pub fn values(&self, ask: &Ask) -> Vec<i128> {
        let css = |tag| self.axis(tag).is_none_or(|r| r[0] >= ONE && r[2] <= 1000 * ONE);
        let (css_weight, percent) = (css(b"wght"), css(b"wdth"));
        let own = |tag: &[u8; 4]| ![b"wght", b"wdth", b"opsz", b"ital", b"slnt"].contains(&tag);
        let mut named = false;
        let step = if ask.substitute {
            let near = self.near_step(ask);
            named = near.is_some();
            near
        } else if !css_weight || !percent {
            self.css_step(ask)
        } else if fixed(ask.weight) >= fixed(600.0) && self.axes.iter().any(|a| own(&a.0)) {
            self.steps().iter().filter(|s| s.scale == 40 && s.width == 100.0).map(|s| s.at).min()
        } else {
            None
        };
        // 太字の実体は、登録していない軸だけに使う
        let bold_only = !ask.substitute && css_weight && percent;
        let italic_axis = self.axis(b"ital").is_some_and(|r| r[2] >= ONE);
        let mut out = Vec::new();
        for (k, (tag, [min, default, max])) in self.axes.iter().enumerate() {
            let rest = step.filter(|_| !bold_only || own(tag)).map_or(*default, |s| self.instances[s].1[k]);
            let v = match (tag, ask.style) {
                (b"wght", _) if css_weight && !named => fixed(ask.weight),
                (b"wdth", _) if percent && !named => fixed(ask.stretch),
                (b"opsz", _) if ask.optical => fixed(ask.size),
                (b"ital", Style::Italic) if italic_axis => ONE,
                (b"ital", _) => 0,
                (b"slnt", Style::Italic) if !italic_axis => -14 * ONE,
                (b"slnt", Style::Oblique(a)) => fixed(-a),
                (b"slnt", Style::Normal) => 0,
                _ => rest,
            };
            let chosen = ask.settings.iter().rev().find(|s| &s.0 == tag).map_or(v, |s| fixed(s.1));
            out.push(chosen.clamp(*min, *max));
        }
        out
    }

    /// 指定に当たる座標（F2DOT14）。
    pub fn coords(&self, ask: &Ask) -> Vec<i16> {
        let maps = self.maps();
        let of = |(k, v): (usize, &i128)| {
            let [min, default, max] = self.axes[k].1;
            let mut c = match v.cmp(&default) {
                std::cmp::Ordering::Less => -div((default - v) * ONE, default - min),
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => div((v - default) * ONE, max - default),
            };
            if let Some(map) = maps.get(k)
                && [-ONE, 0, ONE].iter().all(|v| map.contains(&(*v, *v)))
                && let Some(at) = map.iter().position(|m| m.0 >= c)
            {
                c = match at.checked_sub(1).map(|p| map[p]) {
                    Some(p) if map[at].0 > c => p.1 + div((c - p.0) * (map[at].1 - p.1), map[at].0 - p.0),
                    _ => map[at].1,
                };
                c = c.clamp(-ONE, ONE);
            }
            i16::try_from((c + 2).div_euclid(4)).expect("−1〜1")
        };
        self.values(ask).iter().enumerate().map(of).collect()
    }

    /// `avar` の軸ごとの写し（16.16。増えない組を除いたもの）。
    fn maps(&self) -> Vec<Vec<(i128, i128)>> {
        let Some(t) = self.font.table(b"avar") else { return Vec::new() };
        let num = |at: usize| self.font.num(t, at, 2);
        if num(0) != Some(1) || num(6) != Some(self.axes.len()) {
            return Vec::new();
        }
        let mut at = 8;
        let mut out = Vec::new();
        for _ in 0..self.axes.len() {
            let Some(n) = num(at) else { break };
            let mut map: Vec<(i128, i128)> = Vec::new();
            for k in 0..n {
                let pair = |k: usize| self.font.int(t, at + 2 + 2 * k).map(|v| i128::from(v) * 4);
                let (Some(from), Some(to)) = (pair(2 * k), pair(2 * k + 1)) else { break };
                if map.last().is_none_or(|l| from > l.0 && to >= l.1) {
                    map.push((from, to));
                }
            }
            out.push(map);
            at += 2 + 4 * n;
        }
        out
    }

    // ---- 差分の置き場 ----

    /// `s` にある置き場の、番号（`outer`, `inner`）の差分（16.16）。読めなければ 0。
    fn delta(&self, s: Span, outer: usize, inner: usize, coords: &[i16]) -> i128 {
        self.item(s, outer, inner, coords).unwrap_or(0)
    }

    fn item(&self, s: Span, outer: usize, inner: usize, coords: &[i16]) -> Option<i128> {
        let num = |at: usize, n: usize| self.font.num(s, at, n);
        let list = num(2, 4).filter(|v| *v != 0)?;
        let (axes, regions) = (num(list, 2)?, num(list + 2, 2)?);
        if num(0, 2)? != 1 || axes > MAX_AXES || regions > MAX_REGIONS || s.lo + list > s.hi || outer >= num(6, 2)? {
            return None;
        }
        let d = num(8 + 4 * outer, 4).filter(|v| *v != 0)?;
        let (rows, words, n) = (num(d, 2)?, num(d + 2, 2)?, num(d + 4, 2)?);
        let (big, small) = if words >= 0x8000 { (4, 2) } else { (2, 1) };
        let words = words & 0x7fff;
        if inner >= rows || words > n || n > MAX_REGIONS || n == 0 {
            return None;
        }
        let size = |k: usize| if k < words { big } else { small };
        let whole: usize = (0..n).map(size).sum();
        let mut at = d + 6 + 2 * n + inner * whole;
        num(at + whole - 1, 1)?;
        let mut sum = 0;
        for k in 0..n {
            let v = signed(num(at, size(k))?, 8 * size(k) as u32);
            at += size(k);
            let r = num(d + 6 + 2 * k, 2)?;
            let row = list + 4 + 6 * axes * r;
            // 番号が外か、途中で切れた領域は効かない
            if r >= regions || axes == 0 || num(row + 6 * axes - 1, 1).is_none() {
                continue;
            }
            let edge = |a: usize, k: usize| self.font.int(s, row + 6 * a + 2 * k).unwrap_or(0);
            let axis = |a: usize| (coord(coords, a), [edge(a, 0), edge(a, 1), edge(a, 2)]);
            sum += i128::from(v) * weight((0..axes).map(axis), self.unit);
        }
        Some(sum)
    }

    fn sub(&self, t: Span, at: usize, size: usize) -> Option<Span> {
        let o = self.font.num(t, at, size).filter(|v| *v != 0)?;
        (t.lo + o <= t.hi).then_some(Span { lo: t.lo + o, hi: t.hi })
    }

    /// 置き場の頭が読めるか（読めなければ、表がないのと同じ）。
    fn whole(&self, s: Span) -> Option<Span> {
        let num = |at: usize, n: usize| self.font.num(s, at, n);
        let list = num(2, 4).filter(|v| *v != 0)?;
        let fits = num(0, 2)? == 1 && num(list, 2)? <= MAX_AXES && num(list + 2, 2)? <= MAX_REGIONS;
        num(6, 2)?;
        fits.then_some(s)
    }

    /// 字形の送り（書体の単位の整数。負にはしない）。
    pub fn advance(&self, glyph: u16, coords: &[i16]) -> Option<i128> {
        self.signed_advance(glyph, coords).map(|v| v.max(0))
    }

    /// 0 で止める前の送り。
    pub fn signed_advance(&self, glyph: u16, coords: &[i16]) -> Option<i128> {
        self.advance_parts(glyph, coords).map(|(base, delta)| stop(base + stop(div(delta, self.unit))))
    }

    /// 丸める前の、送りの差分（書体の単位）。
    pub fn exact_advance(&self, glyph: u16, coords: &[i16]) -> Option<f64> {
        self.advance_parts(glyph, coords).map(|(_, delta)| delta as f64 / self.unit as f64)
    }

    /// 既定の実体の送りと、丸める前の差分（1 は `unit`）。
    fn advance_parts(&self, glyph: u16, coords: &[i16]) -> Option<(i128, i128)> {
        let g = usize::from(glyph);
        let (hmtx, hhea, maxp) = (self.font.table(b"hmtx")?, self.font.table(b"hhea")?, self.font.table(b"maxp")?);
        let glyphs = self.font.num(maxp, 4, 2)?;
        let have = (hmtx.hi - hmtx.lo) / 4;
        let last = self.font.num(hhea, 34, 2)?.min(glyphs).min(have).checked_sub(1)?;
        if g >= glyphs {
            return None;
        }
        let base = self.font.num(hmtx, 4 * g.min(last), 2)? as i128;
        if coords.iter().all(|c| *c == 0) {
            return Some((base, 0));
        }
        let hvar = self.font.table(b"HVAR").filter(|t| self.font.num(*t, 0, 2) == Some(1));
        let delta = match hvar.and_then(|t| Some((t, self.whole(self.sub(t, 4, 4)?)?))) {
            Some((t, store)) => {
                let (outer, inner) = self.sub(t, 8, 4).and_then(|m| self.mapped(m, g)).unwrap_or((0, g));
                self.delta(store, outer, inner, coords)
            }
            None => self.phantom(g, coords),
        };
        Some((base, delta))
    }

    /// 番号の写し（読めないか、項がなければ `None`）。
    fn mapped(&self, m: Span, g: usize) -> Option<(usize, usize)> {
        let (form, entry) = (self.font.num(m, 0, 1)?, self.font.num(m, 1, 1)?);
        let (count, first) = match form {
            0 => (self.font.num(m, 2, 2)?, 4),
            1 => (self.font.num(m, 2, 4)?, 6),
            _ => return None,
        };
        let size = (entry >> 4 & 3) + 1;
        // 手元にある項だけを数える
        let have = (m.hi - m.lo).saturating_sub(first) / size;
        let k = g.min(count.min(have).checked_sub(1)?);
        let v = self.font.num(m, first + size * k, size)?;
        let split = 1 << ((entry & 15) + 1);
        Some((v / split, v % split))
    }

    /// `gvar` の仮の点から：字形そのものの、送りの先と原点の動きの差。
    fn phantom(&self, g: usize, coords: &[i16]) -> i128 {
        let glyph = u16::try_from(g).expect("16 ビット");
        let mut out = None;
        let mut state = Counts::default();
        // 頼んだ字形は、いちばん先に来る。1 つ見たら、上限を超えたことにして終わる
        let _: Answer = varied(self.file, self.face, glyph, &mut |g, points, contours| {
            let moves = self.moves(&mut state, g, points, contours, coords)?;
            let n = moves.len();
            out.get_or_insert(((moves[n - 3].0 - moves[n - 4].0) * self.unit as f64) as i128);
            None
        });
        out.unwrap_or(0)
    }

    /// 高さ：上・下（下向きに正）・x の高さ・大文字の高さ。`default` は既定の実体のもの。書いていない x の高さと大文字の高さ（0）は、
    /// 差分があっても書いていないまま。
    pub fn heights(&self, default: [i32; 4], coords: &[i16]) -> [i128; 4] {
        let by = self.height_moves(coords);
        std::array::from_fn(|k| match i128::from(default[k]) {
            own if k < 2 => stop(own + by[k]),
            own if own > 0 => stop(own + by[k]).max(0),
            own => own,
        })
    }

    /// 高さの差分（下の高さは下向きに正）。
    fn height_moves(&self, coords: &[i16]) -> [i128; 4] {
        let [up, down, x, cap] = self.height_deltas(coords).map(|v| stop(div(v, self.unit)));
        [up, stop(-down), x, cap]
    }

    /// 丸める前の、高さの差分（書体の単位。`hasc`・`hdsc`・`xhgt`・`cpht` のまま）。
    pub fn exact_heights(&self, coords: &[i16]) -> [f64; 4] {
        self.height_deltas(coords).map(|v| v as f64 / self.unit as f64)
    }

    fn height_deltas(&self, coords: &[i16]) -> [i128; 4] {
        let none = [0; 4];
        let Some(t) = self.font.table(b"MVAR").filter(|t| self.font.num(*t, 0, 2) == Some(1)) else { return none };
        let Some(store) = self.sub(t, 10, 2).and_then(|s| self.whole(s)) else { return none };
        let (Some(size), Some(count)) = (self.font.num(t, 6, 2), self.font.num(t, 8, 2)) else { return none };
        if size < 8 || coords.iter().all(|c| *c == 0) {
            return none;
        }
        let rows = count.min((t.hi - t.lo).saturating_sub(12) / size);
        let field = |k: usize, at: usize, n: usize| self.font.num(t, 12 + size * k + at, n).expect("表の中");
        let of = |tag: &[u8; 4]| {
            let name = u32::from_be_bytes(*tag) as usize;
            // 名前の順に並んでいない表は、二分探索の道の答えになる
            let (mut lo, mut hi) = (0, rows);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if field(mid, 0, 4) < name { lo = mid + 1 } else { hi = mid }
            }
            if lo >= rows || field(lo, 0, 4) != name {
                return 0;
            }
            self.delta(store, field(lo, 4, 2), field(lo, 6, 2), coords)
        };
        [b"hasc", b"hdsc", b"xhgt", b"cpht"].map(of)
    }

    // ---- gvar ----

    /// 字形の点ごとの動き（[`super::naive::Moves`]）。
    pub fn moves(
        &self,
        counts: &mut Counts,
        g: usize,
        points: &[(f64, f64)],
        contours: &[usize],
        coords: &[i16],
    ) -> Option<Vec<(f64, f64)>> {
        let mut sum = vec![(0i128, 0i128); points.len()];
        let done = self.glyph_data(g).and_then(|d| self.tuples(counts, d, points, contours, coords, &mut sum));
        if counts.tuples > MAX_TUPLES || counts.deltas > MAX_DELTAS {
            return None;
        }
        if done.is_none() {
            // 壊れているか、データがない
            return Some(vec![(0.0, 0.0); points.len()]);
        }
        let unit = self.unit as f64;
        Some(sum.iter().map(|m| (m.0 as f64 / unit, m.1 as f64 / unit)).collect())
    }

    /// 字形のデータの範囲（ないか、空なら `None`）。
    fn glyph_data(&self, g: usize) -> Option<Span> {
        let t = self.font.table(b"gvar")?;
        let num = |at: usize, n: usize| self.font.num(t, at, n);
        if num(0, 2)? != 1 || num(4, 2)? != self.axes.len() || num(8, 4).is_none() || g + 1 > num(12, 2)? {
            return None;
        }
        let base = num(16, 4)?;
        let at = |k: usize| if num(14, 2)? & 1 != 0 { num(20 + 4 * k, 4) } else { num(20 + 2 * k, 2).map(|v| 2 * v) };
        let (lo, hi) = (t.lo + base + at(g)?, t.lo + base + at(g + 1)?);
        (lo < hi && hi <= t.hi).then_some(Span { lo, hi })
    }

    fn tuples(
        &self,
        counts: &mut Counts,
        d: Span,
        points: &[(f64, f64)],
        contours: &[usize],
        coords: &[i16],
        sum: &mut [(i128, i128)],
    ) -> Option<()> {
        let axes = self.axes.len();
        let head = self.font.num(d, 0, 2)?;
        let mut body = Reader { face: self, s: d, at: self.font.num(d, 2, 2)? };
        if d.lo + body.at > d.hi {
            return None;
        }
        let shared = if head & 0x8000 != 0 { body.points(counts)? } else { None };
        let mut at = 4;
        for _ in 0..head & 0xfff {
            counts.tuples += 1;
            if counts.tuples > MAX_TUPLES {
                return None;
            }
            let (size, flags) = (self.font.num(d, at, 2)?, self.font.num(d, at + 2, 2)?);
            at += 4;
            let mut list = |own: bool| -> Option<Vec<i64>> {
                if own {
                    at += 2 * axes;
                    (0..axes).map(|a| self.font.int(d, at - 2 * axes + 2 * a)).collect()
                } else {
                    let t = self.font.table(b"gvar")?;
                    let k = flags & 0xfff;
                    let base = self.font.num(t, 8, 4)? + 2 * axes * k;
                    (k < self.font.num(t, 6, 2)?).then_some(())?;
                    (0..axes).map(|a| self.font.int(t, base + 2 * a)).collect()
                }
            };
            let peak = list(flags & 0x8000 != 0)?;
            let middle = if flags & 0x4000 != 0 { Some((list(true)?, list(true)?)) } else { None };
            let from = body.at;
            body.at += size;
            if d.lo + body.at > d.hi {
                return None;
            }
            let axis = |a: usize| {
                let p = peak[a];
                let (lo, hi) = middle.as_ref().map_or((p.min(0), p.max(0)), |m| (m.0[a], m.1[a]));
                (coord(coords, a), [lo, p, hi])
            };
            let scalar = weight((0..axes).map(axis), self.unit);
            if scalar == 0 {
                continue;
            }
            let mut r = Reader { face: self, s: Span { lo: d.lo + from, hi: d.lo + from + size }, at: 0 };
            let which = if flags & 0x2000 != 0 { r.points(counts)? } else { shared.clone() };
            counts.deltas += points.len() + contours.len() + which.as_ref().map_or(0, Vec::len);
            if counts.deltas > MAX_DELTAS {
                return None;
            }
            let n = which.as_ref().map_or(points.len(), Vec::len);
            let values = r.deltas(2 * n)?;
            let (xs, ys) = values.split_at(n);
            for (vertical, values) in [(false, xs), (true, ys)] {
                let place: Vec<i128> =
                    points.iter().map(|p| if vertical { p.1 as i128 } else { p.0 as i128 }).collect();
                let full = spread(which.as_deref(), values, &place, contours, self.unit);
                for (s, by) in sum.iter_mut().zip(full) {
                    let to = if vertical { &mut s.1 } else { &mut s.0 };
                    *to += div(by * scalar, self.unit);
                }
            }
        }
        Some(())
    }
}

/// 1 つの字形を読む間に数えたもの（部品のくり返しも合わせて）。
#[derive(Debug, Clone, Copy, Default)]
pub struct Counts {
    pub tuples: usize,
    pub deltas: usize,
}

fn coord(coords: &[i16], a: usize) -> i64 {
    coords.get(a).copied().unwrap_or(0).into()
}

/// 領域の重み（1 は `unit`）：軸ごとの（座標, 始まり・頂点・終わり）の三角の積。1 度掛けるごとに四捨五入する。
fn weight(axes: impl Iterator<Item = (i64, [i64; 3])>, unit: i128) -> i128 {
    axes.fold(unit, |w, (c, [lo, peak, hi])| {
        let one = if peak == 0 || lo > peak || peak > hi || (lo < 0 && hi > 0) || c == peak {
            unit
        } else if c <= lo || c >= hi {
            0
        } else if c < peak {
            div(i128::from(c - lo) * unit, i128::from(peak - lo))
        } else {
            div(i128::from(hi - c) * unit, i128::from(hi - peak))
        };
        div(w * one, unit)
    })
}

/// 1 つの向きの、全部の点の差分（1 は `unit`）：書いてある点の差分から、触れていない点の分を補う。
fn spread(which: Option<&[usize]>, values: &[i64], place: &[i128], contours: &[usize], unit: i128) -> Vec<i128> {
    let Some(list) = which else { return values.iter().map(|v| i128::from(*v) * unit).collect() };
    let mut known: Vec<Option<i128>> = vec![None; place.len()];
    for (&k, &v) in list.iter().zip(values) {
        if let Some(slot) = known.get_mut(k) {
            *slot = Some(slot.unwrap_or(0) + i128::from(v) * unit);
        }
    }
    let mut out: Vec<i128> = known.iter().map(|k| k.unwrap_or(0)).collect();
    let mut start = 0;
    for &n in contours {
        let own = start..start + n;
        start += n;
        let touched: Vec<usize> = own.clone().filter(|k| known[*k].is_some()).collect();
        if touched.is_empty() {
            continue;
        }
        for k in own.filter(|k| known[*k].is_none()) {
            // 前後のいちばん近い触れた点（輪郭を回る）
            let before = *touched.iter().rev().find(|t| **t < k).unwrap_or(&touched[touched.len() - 1]);
            let after = *touched.iter().find(|t| **t > k).unwrap_or(&touched[0]);
            let ((p, a), (q, b)) = ((place[before], out[before]), (place[after], out[after]));
            let ((p, a), (q, b)) = if p <= q { ((p, a), (q, b)) } else { ((q, b), (p, a)) };
            out[k] = match place[k] {
                _ if p == q => {
                    if a == b {
                        a
                    } else {
                        0
                    }
                }
                at if at <= p => a,
                at if at >= q => b,
                at => a + div((b - a) * (at - p), q - p),
            };
        }
    }
    out
}

/// 詰めた並びの読み。
struct Reader<'r, 'a> {
    face: &'r VarFace<'a>,
    s: Span,
    at: usize,
}

impl Reader<'_, '_> {
    fn take(&mut self, n: usize) -> Option<usize> {
        let v = self.face.font.num(self.s, self.at, n)?;
        self.at += n;
        Some(v)
    }

    /// 点の番号の並び（`None` の中身は、全部の点）。
    #[allow(clippy::option_option)]
    fn points(&mut self, counts: &mut Counts) -> Option<Option<Vec<usize>>> {
        let mut n = self.take(1)?;
        if n == 0 {
            return Some(None);
        }
        if n > 127 {
            n = (n - 128) * 256 + self.take(1)?;
        }
        counts.deltas += n;
        if counts.deltas > MAX_DELTAS {
            return None;
        }
        let mut steps = Vec::new();
        while steps.len() < n {
            let run = self.take(1)?;
            for _ in 0..run % 128 + 1 {
                steps.push(self.take(if run > 127 { 2 } else { 1 })?);
            }
        }
        let mut now = 0;
        let list: Vec<usize> = steps
            .iter()
            .map(|s| {
                now += s;
                now
            })
            .collect();
        (list.len() == n && now <= 65_535).then_some(Some(list))
    }

    /// 差分 `n` 個。
    fn deltas(&mut self, n: usize) -> Option<Vec<i64>> {
        let mut out = Vec::new();
        while out.len() < n {
            let run = self.take(1)?;
            for _ in 0..(run % 64 + 1).min(n - out.len()) {
                out.push(match run / 64 {
                    0 => signed(self.take(1)?, 8),
                    1 => signed(self.take(2)?, 16),
                    2 => 0,
                    _ => return None,
                });
            }
        }
        Some(out)
    }
}
