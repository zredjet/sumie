//! 可変の書体の乱数の形（M5 の単位 V）：軸の表（[`Mixed::traits`]）の値を種つきの乱数で混ぜて書体を 1 つ組み、当てる軸の値の並びも作る。
//! `check-variations --random` が skrifa と [`super::naive_var`] に照らす。
//!
//! 入れない形（skrifa と違うことが分かっていて、単体の試験が見るもの）：横と縦の境をまたぐ差分の塊・ずらしに行列を掛ける部品・点どうしを
//! 合わせる部品・点のない輪郭・3 つの組のない `avar`・壊れた表。

use super::glyph::{Part, Pt, USE_MY_METRICS, composite, simple};
use super::naive_var::{Ask, Style};
use super::var::{D, Tuple, avar, glyph_variations, gvar, hvar_mapped, index_map, mvar_records};
use super::{FontBuilder, NameRecord, Os2, VarData, english, fvar, hvar, name, os2, var_store};
use crate::chacha::ChaCha;

/// 軸の名前と、目盛り（最小・最大）の候補。
const AXES: [([u8; 4], [f64; 2]); 6] = [
    (*b"wght", [100.0, 900.0]),
    (*b"wdth", [50.0, 200.0]),
    (*b"slnt", [-15.0, 15.0]),
    (*b"ital", [0.0, 1.0]),
    (*b"opsz", [8.0, 144.0]),
    (*b"GRAD", [-1000.0, 1000.0]),
];
/// 段の名前になる語（名前つきの実体に付ける）。
const NAMES: [&str; 17] = [
    "Light",
    "Regular",
    "Bold",
    "Black",
    "Condensed",
    "Extended",
    "Black Condensed",
    "Light Extended",
    "Ultralight",
    "Thin",
    "ExtraLight",
    "Medium",
    "SemiBold",
    "Heavy",
    "Bold Italic",
    "Bold Extended",
    "Regular G1",
];
const GLYPHS: usize = 6;
/// 当てる軸の値の軸（[`TABLE`]）の名前。
pub const PLACE: &str = "当てる値";
/// 軸の表：軸の名前と、値の全部。形を組む側もここから選ぶ。終わりの 1 本は、当てる軸の値。
pub const TABLE: &[(&str, &[&str])] = &[
    ("軸の数", &["1", "2", "3", "5"]),
    ("既定の位置", &["中", "最小", "最大", "混ざる"]),
    ("目盛り", &["CSS", "CSS でない"]),
    ("実体", &["ない", "ある"]),
    ("avar", &["ない", "そのまま", "曲げる", "一部の軸だけ"]),
    ("左の余白", &["xMin と同じ", "ずれる"]),
    ("gvar", &["ない", "一部の字形", "全部の字形"]),
    ("位置の表", &["2 バイト", "4 バイト"]),
    ("点の番号", &["全部", "共有", "組ごと", "混ざる"]),
    ("頂点", &["共有", "組ごと", "混ざる"]),
    ("領域", &["端まで", "間", "混ざる"]),
    ("HVAR", &["ない", "写しなし", "写しつき", "短い写し"]),
    ("MVAR", &["ない", "ある"]),
    (PLACE, &["既定", "端", "外", "隣", "頂点の両側", "乱数", "折れ点の両側", "実体"]),
];

/// [`TABLE`] の 2 つの値が、1 つの形に一緒に出ようがないか：軸が 1 つの書体に「混ざる」「一部の軸」はなく、`gvar` がなければ差分の形も、
/// `avar` がなければ折れ点も、名前つきの実体がなければその値もない。
pub fn excluded(a: (&str, &str), b: (&str, &str)) -> bool {
    let one = |a: (&str, &str), b: (&str, &str)| match a {
        ("軸の数", "1") => matches!(b, ("既定の位置", "混ざる") | ("avar", "一部の軸だけ")),
        ("gvar", "ない") => matches!(b.0, "点の番号" | "頂点" | "領域"),
        ("avar", "ない") => b == (PLACE, "折れ点の両側"),
        ("実体", "ない") => b == (PLACE, "実体"),
        _ => false,
    };
    one(a, b) || one(b, a)
}

/// 軸ごとの名前と、目盛りの値。
pub type Values = Vec<([u8; 4], f64)>;

/// 乱数の形 1 つ。
pub struct Mixed {
    pub data: Vec<u8>,
    /// 軸の表（[`TABLE`]）の、この形の値（軸の名前と値。この形に効かない軸は入れない）
    pub traits: Vec<(&'static str, &'static str)>,
    /// 当てる軸の値（何の値かと、軸ごとの目盛りの値）
    pub places: Vec<(&'static str, Values)>,
    /// CSS の指定（座標だけを、別に書いた読みと照らす）
    pub css: Vec<Ask>,
    /// 頂点の数：座標の動けない側（効かない）・動ける側
    pub peaks: [usize; 2],
}

struct Mix {
    rng: ChaCha,
    traits: Vec<(&'static str, &'static str)>,
    /// 軸ごとの、既定の値から動ける側（負・正）
    sides: Vec<[bool; 2]>,
    /// 置いた頂点（0 でないもの）の数：動けない側・動ける側
    peaks: [usize; 2],
}

impl Mix {
    /// 軸の表の 1 本から、これまでの値と一緒に出る値を 1 つ選んで覚える。その軸がこの形に効かないなら、覚えずにはじめの値を返す。
    fn choose(&mut self, axis: &'static str) -> &'static str {
        let row = TABLE.iter().find(|t| t.0 == axis).expect("軸の表にある名前");
        let fits = |v: &&&'static str| !self.traits.iter().any(|t| excluded(*t, (axis, **v)));
        let values: Vec<&'static str> = row.1.iter().filter(fits).copied().collect();
        if values.is_empty() {
            return row.1[0];
        }
        let v = self.pick(&values);
        self.traits.push((axis, v));
        v
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        *self.rng.pick(of).expect("候補")
    }

    fn int(&mut self, lo: i32, hi: i32) -> i32 {
        lo + i32::try_from(self.rng.below(u64::try_from(hi - lo).expect("範囲") + 1)).expect("範囲")
    }

    fn i16(&mut self, lo: i16, hi: i16) -> i16 {
        i16::try_from(self.int(lo.into(), hi.into())).expect("範囲")
    }

    /// 差分 1 つ：0・小さい数・大きい数。
    fn delta(&mut self) -> i16 {
        match self.int(0, 5) {
            0 | 1 => 0,
            2..=4 => self.i16(-127, 127),
            _ => self.i16(-900, 900),
        }
    }

    fn move_by(&mut self) -> (i16, i16) {
        (self.delta(), self.delta())
    }

    /// 頂点 1 つ（`k` 番目の軸の分）。座標が動けない側の頂点は、効かないので 8 つに 1 つだけにする。
    fn peak(&mut self, k: usize) -> i16 {
        let p = match self.int(0, 6) {
            0 | 1 => 0,
            2 | 3 => D,
            4 => -D,
            _ => self.i16(-D, D),
        };
        self.reachable(k, p)
    }

    fn reachable(&mut self, k: usize, p: i16) -> i16 {
        let able = |p: i16| self.sides[k][usize::from(p > 0)];
        let p = if able(p) || self.rng.chance(1, 8) { p } else { -p };
        if p != 0 {
            self.peaks[usize::from(self.sides[k][usize::from(p > 0)])] += 1;
        }
        p
    }

    fn peaks(&mut self, axes: usize) -> Vec<i16> {
        let mut p: Vec<i16> = (0..axes).map(|k| self.peak(k)).collect();
        if p.iter().all(|v| *v == 0) {
            let k = self.int(0, axes as i32 - 1) as usize;
            let top = self.pick(&[D, -D]);
            p[k] = self.reachable(k, top);
        }
        p
    }

    /// 頂点を含む領域（0 をまたがない）。
    fn around(&mut self, peak: &[i16]) -> [Vec<i16>; 2] {
        peak.iter()
            .map(|&p| match p {
                0 => (0, 0),
                p if p > 0 => (self.i16(0, p), self.i16(p, D)),
                p => (self.i16(-D, p), self.i16(p, 0)),
            })
            .unzip::<i16, i16, Vec<_>, Vec<_>>()
            .into()
    }

    /// 輪郭 1 つ。`flat` なら、同じ横の位置の点が多い。
    fn contour(&mut self, flat: bool) -> Vec<Pt> {
        let n = self.int(3, 11);
        (0..n)
            .map(|k| {
                let x = if flat { self.pick(&[0, 100, 100, 250]) } else { self.i16(-200, 900) };
                (x, self.i16(-250, 900), k == 0 || self.rng.chance(2, 3))
            })
            .collect()
    }

    fn part(&mut self, glyph: u16) -> Part {
        let wide = if self.rng.chance(1, 4) { 700 } else { 100 };
        let p = Part::at(glyph, self.int(-wide, wide), self.int(-wide, wide));
        match self.int(0, 5) {
            0 => p.matrix(&[self.pick(&[D / 2, -D, D + D / 4])]),
            1 => p.matrix(&[self.i16(-D, D), D]),
            2 => p.matrix(&[D, D / 4, self.i16(-D / 2, D / 2), -D]),
            _ => p,
        }
    }
}

/// 種 `seed` の形。
pub fn mixed(seed: u64) -> Mixed {
    let mut m = Mix { rng: ChaCha::from_u64(seed), traits: Vec::new(), sides: Vec::new(), peaks: [0; 2] };
    let fixed = |v: f64| (v * 65_536.0).round() as i32;

    // 軸
    let count = match m.choose("軸の数") {
        "1" => 1,
        "2" => 2,
        "3" => 3,
        _ => 5,
    };
    let rest = m.choose("既定の位置");
    let scale = m.choose("目盛り");
    let mut pool = AXES.to_vec();
    let axes: Vec<([u8; 4], [i32; 3])> = (0..count)
        .map(|k| {
            // はじめの軸は、目盛りの違いを当てるので wght にする
            let (tag, [mut lo, mut hi]) =
                pool.remove(if k == 0 { 0 } else { m.int(0, pool.len() as i32 - 1) as usize });
            if scale != "CSS" && (tag == *b"wght" || tag == *b"wdth") {
                (lo, hi) = (lo / 150.0, hi / 150.0);
            }
            // 1 に届かない `ital` は、`italic` が使わない
            if tag == *b"ital" && m.rng.chance(1, 4) {
                hi = 0.5;
            }
            let at = if rest == "混ざる" { m.pick(&["中", "最小", "最大"]) } else { rest };
            let default = match at {
                "最小" => lo,
                "最大" => hi,
                _ => lo + (hi - lo) * f64::from(m.int(1, 63)) / 64.0,
            };
            (tag, [lo, default, hi].map(fixed))
        })
        .collect();
    m.sides = axes.iter().map(|a| [a.1[0] < a.1[1], a.1[1] < a.1[2]]).collect();
    let value = |v: i32| f64::from((f64::from(v) / 65_536.0) as f32);

    // 名前つきの実体
    let mut instances: Vec<(u16, Vec<i32>)> = Vec::new();
    let mut names: Vec<NameRecord> = Vec::new();
    if m.choose("実体") == "ある" {
        for id in 300..300 + m.int(1, 6) as u16 {
            let at = axes.iter().map(|a| m.int(a.1[0], a.1[2])).collect();
            instances.push((id, at));
            names.push(english(id, m.pick(&NAMES)));
        }
    }

    // avar：軸ごとの写し。折れ点（元）は、当てる軸の値に使う
    let mut maps: Vec<Vec<(i16, i16)>> = vec![Vec::new(); count];
    let bend = m.choose("avar");
    for (k, map) in maps.iter_mut().enumerate().filter(|_| bend != "ない") {
        if bend == "一部の軸だけ" && k % 2 == 1 {
            continue;
        }
        let mut from: Vec<i16> = vec![-D, 0, D];
        if bend != "そのまま" {
            from.extend((0..m.int(1, 5)).map(|_| m.i16(-D, D)));
        }
        from.sort_unstable();
        from.dedup();
        let mut to = from.clone();
        for k in 1..from.len() - 1 {
            if from[k] != 0 {
                let top = if from[k] < 0 { 0 } else { D };
                to[k] = m.i16(to[k - 1], top);
            }
        }
        *map = from.into_iter().zip(to).collect();
    }

    // 字形
    let mut contours: [Vec<Vec<Pt>>; GLYPHS] = Default::default();
    contours[1] = vec![m.contour(false)];
    contours[2] = (0..m.int(2, 3)).map(|_| m.contour(false)).collect();
    contours[5] = vec![m.contour(true)];
    let mut glyphs: Vec<Vec<u8>> = contours
        .iter()
        .map(|c| if c.is_empty() { Vec::new() } else { simple(&c.iter().map(Vec::as_slice).collect::<Vec<_>>()) })
        .collect();
    let mut points: Vec<usize> = contours.iter().map(|c| c.iter().map(Vec::len).sum()).collect();
    let bbox = |m: &mut Mix| [m.i16(-50, 50), 0, 0, 0];
    let parts: Vec<Part> = (0..m.int(1, 3))
        .map(|_| {
            let g = m.pick(&[1, 2, 5]);
            m.part(g)
        })
        .collect();
    (glyphs[3], points[3]) = (composite(bbox(&mut m), &parts), parts.len());
    let whole = if m.rng.chance(1, 2) { USE_MY_METRICS } else { 0 };
    let parts = [m.part(3).flags(whole), m.part(1)];
    (glyphs[4], points[4]) = (composite(bbox(&mut m), &parts), parts.len());

    // 送りと左の余白（頭の xMin と同じか、ずれるか）
    let gap = m.choose("左の余白");
    let metrics: Vec<(u16, i16)> = glyphs
        .iter()
        .map(|g| {
            let left = if g.is_empty() { 0 } else { i16::from_be_bytes([g[2], g[3]]) };
            (m.int(0, 1000) as u16, if gap == "ずれる" { left + m.i16(-40, 40) } else { left })
        })
        .collect();

    // gvar
    let which = m.choose("gvar");
    let long = m.choose("位置の表") == "4 バイト";
    let numbers = m.choose("点の番号");
    let tops = m.choose("頂点");
    let region = m.choose("領域");
    let shared_peaks: Vec<Vec<i16>> = (0..3).map(|_| m.peaks(count)).collect();
    // 領域の始まり・頂点・終わり（どれも `avar` を通したあとの値）。当てる軸の値に使う
    let mut knots: Vec<Vec<i16>> = Vec::new();
    let variations: Vec<Vec<u8>> = (0..GLYPHS)
        .map(|g| {
            if which == "ない" || which == "一部の字形" && m.rng.chance(1, 2) {
                return Vec::new();
            }
            let total = points[g] + 4;
            let some = |m: &mut Mix| -> Vec<u16> {
                let mut s: Vec<u16> = (0..m.int(1, 6)).map(|_| m.int(0, total as i32 - 1) as u16).collect();
                s.sort_unstable();
                s.dedup();
                s
            };
            let common = if m.rng.chance(1, 4) { Vec::new() } else { some(&mut m) };
            let mut shares = false;
            let tuples: Vec<Tuple> = (0..m.int(1, 5))
                .map(|_| {
                    let mut t = Tuple::default();
                    let own = tops == "組ごと" || tops == "混ざる" && m.rng.chance(1, 2);
                    t.shared = m.int(0, 2) as u16;
                    let peak = if own { m.peaks(count) } else { shared_peaks[usize::from(t.shared)].clone() };
                    if region == "間" || region == "混ざる" && m.rng.chance(1, 2) {
                        let middle = m.around(&peak);
                        knots.extend(middle.clone());
                        t.middle = Some(middle);
                    }
                    knots.push(peak.clone());
                    if own {
                        t.peak = peak;
                    }
                    let form =
                        if numbers == "混ざる" { m.pick(&["全部", "共有", "組ごと"]) } else { numbers };
                    let n = match form {
                        "全部" => {
                            t.points = Some(Vec::new());
                            total
                        }
                        "共有" => {
                            shares = true;
                            if common.is_empty() { total } else { common.len() }
                        }
                        _ => {
                            let own = some(&mut m);
                            let n = own.len();
                            t.points = Some(own);
                            n
                        }
                    };
                    t.deltas = (0..n).map(|_| m.move_by()).collect();
                    t
                })
                .collect();
            glyph_variations(shares.then_some(&common[..]), &tuples)
        })
        .collect();

    // 送りと高さの差分
    let mut store = |m: &mut Mix| {
        let regions: Vec<Vec<[i16; 3]>> = (0..3)
            .map(|_| {
                let peak = m.peaks(count);
                let [start, end] = m.around(&peak);
                knots.extend([start.clone(), peak.clone(), end.clone()]);
                (0..count).map(|k| [start[k], peak[k], end[k]]).collect()
            })
            .collect();
        let data: Vec<VarData> = (0..2)
            .map(|k| VarData {
                regions: if k == 0 { vec![0, 1, 2] } else { vec![2, 0] },
                words: m.int(0, 2) as u16,
                long: false,
                rows: (0..GLYPHS).map(|_| (0..3 - k).map(|_| m.int(-120, 120)).collect()).collect(),
            })
            .collect();
        var_store(count as u16, &regions, &data)
    };
    let mut f = FontBuilder::new(1000, &metrics)
        .with_glyf(&glyphs, long)
        .table(b"fvar", fvar(&axes, &instances))
        .table(b"OS/2", os2(&Os2 { x_height: m.pick(&[0, 480]), cap_height: m.pick(&[0, 700]), ..Os2::default() }));
    if !names.is_empty() {
        f = f.table(b"name", name(&names));
    }
    if bend != "ない" {
        f = f.table(b"avar", avar(&maps));
    }
    if which != "ない" {
        f = f.table(b"gvar", gvar(count as u16, &shared_peaks, &variations, long));
    }
    match m.choose("HVAR") {
        "ない" => {}
        "写しなし" => f = f.table(b"HVAR", hvar(&store(&mut m))),
        form => {
            // 短い写しは、終わりの項を残りの字形に使う
            let n = if form == "短い写し" { m.int(1, GLYPHS as i32 - 1) } else { GLYPHS as i32 };
            let entries: Vec<_> = (0..n).map(|_| (m.int(0, 1) as u32, m.int(0, GLYPHS as i32 - 1) as u32)).collect();
            let (size, bits) = m.pick(&[(1, 3), (1, 4), (2, 8), (3, 12), (4, 16)]);
            f = f.table(b"HVAR", hvar_mapped(&store(&mut m), &index_map(0, size, bits, &entries)));
        }
    }
    if m.choose("MVAR") == "ある" {
        let records: [(&[u8; 4], u16, u16); 4] = [(b"cpht", 0, 1), (b"hasc", 0, 2), (b"hdsc", 1, 0), (b"xhgt", 1, 3)];
        f = f.table(b"MVAR", mvar_records(&store(&mut m), &records));
    }

    // 当てる軸の値
    let per = |f: &mut dyn FnMut(usize, [i32; 3]) -> i32| -> Values {
        axes.iter().enumerate().map(|(k, a)| (a.0, value(f(k, a.1)))).collect()
    };
    // 正規化した値（F2DOT14。端で止める）の、もとの目盛り。ずらすのは正規化した値の側：もとの目盛りの 16.16 で 1 ずらしても、正規化の
    // 丸めで同じ値になる
    let back = |c: i32, [lo, default, hi]: [i32; 3]| {
        let c = c.clamp((-D).into(), D.into());
        let side = if c < 0 { i64::from(default) - i64::from(lo) } else { i64::from(hi) - i64::from(default) };
        default + (i64::from(c) * side / i64::from(D)) as i32
    };
    // `avar` を通すと `c` になる、通す前の値（平らな所は、その始まり）
    let before = |c: i16, map: &[(i16, i16)]| -> i32 {
        let after = map.iter().position(|p| p.1 >= c).filter(|k| *k > 0 && map[*k].1 > c);
        match after.map(|k| (map[k - 1], map[k])) {
            Some((p, q)) => {
                let at = |v: i16| i32::from(v);
                at(p.0) + (at(c) - at(p.1)) * (at(q.0) - at(p.0)) / (at(q.1) - at(p.1))
            }
            None => map.iter().find(|p| p.1 == c).map_or(c, |p| p.0).into(),
        }
    };
    let mut places = vec![
        ("既定", per(&mut |_, a| a[1])),
        ("端", per(&mut |_, a| m.pick(&[a[0], a[2]]))),
        ("外", per(&mut |_, a| if m.rng.chance(1, 2) { a[0] - 40_000 } else { a[2] + 40_000 })),
        ("隣", per(&mut |_, a| back(m.pick(&[1 - i32::from(D), -1, 1, i32::from(D) - 1]), a))),
    ];
    for _ in 0..2 {
        if !knots.is_empty() {
            let peak = m.pick(&knots.iter().map(Vec::as_slice).collect::<Vec<_>>()).to_vec();
            places.push(("頂点の両側", per(&mut |k, a| back(before(peak[k], &maps[k]) + m.int(-2, 2), a))));
        }
        places.push(("乱数", per(&mut |_, a| m.int(a[0], a[2]))));
    }
    if bend != "ない" {
        places.push((
            "折れ点の両側",
            per(&mut |k, a| {
                let from = if maps[k].is_empty() { 0 } else { m.pick(&maps[k]).0 };
                back(i32::from(from) + m.int(-2, 2), a)
            }),
        ));
    }
    if !instances.is_empty() {
        let own = m.pick(&instances.iter().map(|i| i.1.as_slice()).collect::<Vec<_>>()).to_vec();
        places.push(("実体", per(&mut |k, _| own[k])));
    }
    let css = (0..3)
        .map(|_| Ask {
            weight: f64::from(m.int(1, 1000)),
            stretch: f64::from(m.pick(&[50, 75, 87, 100, 100, 101, 125, 200])),
            style: match m.int(0, 3) {
                0 => Style::Normal,
                1 => Style::Italic,
                _ => Style::Oblique(f64::from(m.pick(&[-20, -1, 0, 1, 13, 14, 15, 30]))),
            },
            size: f64::from(m.int(1, 3200)) / 16.0,
            optical: m.rng.chance(3, 4),
            substitute: m.rng.chance(1, 2),
            settings: if m.rng.chance(1, 3) { vec![(m.pick(&axes).0, f64::from(m.int(-20, 950)))] } else { Vec::new() },
        })
        .collect();
    Mixed { data: f.build(), traits: m.traits, places, css, peaks: m.peaks }
}
