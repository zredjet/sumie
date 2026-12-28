//! 縦書きの表（`vhea`・`vmtx`・`VORG`。M6 の単位 V1）：組み立て・仕様から本体と別に書いた読み（[`VertFace`]）・ファズの対象
//! `font_vert` の種（`fuzz/seeds/font_vert/` にコミットしたものと同じ。`tests/mutate_font_vert.rs` が照らす）・乱数の形（[`mixed`]）。
//!
//! 別に書いた読みは、表を全部の字形の値に広げてから引く（本体は引くたびに表を読む）。版に入る決め（壊れた表の見分け方と、箱の上の端から
//! 作る原点）は、ここにもう 1 度書く。

use std::collections::BTreeMap;

use super::glyph::{Cff, Part, Pt, USE_MY_METRICS, composite, simple};
use super::naive::{Font, Path, Span};
use super::naive_var::{Ask, Style};
use super::var::{D, Tuple, glyph_variations, gvar, tail_of};
use super::{Be, FontBuilder, collection, fvar};
use crate::chacha::ChaCha;

/// `vhea`（版 1.1。組の数だけが効く）。
pub fn vhea(pairs: u16) -> Vec<u8> {
    Be::new().u32(0x0001_1000).i16(500).i16(-500).zeros(26).u16(pairs).0
}

/// `vmtx`：字形ごとの（送り, 上の余白）。`pairs` 個より後ろは余白だけ。
pub fn vmtx(metrics: &[(u16, i16)], pairs: usize) -> Vec<u8> {
    let each = |b: Be, (k, m): (usize, &(u16, i16))| if k < pairs { b.u16(m.0).i16(m.1) } else { b.i16(m.1) };
    metrics.iter().enumerate().fold(Be::new(), each).0
}

/// `VORG`（版 1.0）：既定の原点の高さと、（字形の番号, 高さ）の並び。
pub fn vorg(default: i16, rows: &[(u16, i16)]) -> Vec<u8> {
    let head = Be::new().u16(1).u16(0).i16(default).u16(u16::try_from(rows.len()).expect("数"));
    rows.iter().fold(head, |b, r| b.u16(r.0).i16(r.1)).0
}

impl FontBuilder {
    /// `vhea` と `vmtx` を足す。
    pub fn with_vertical(self, metrics: &[(u16, i16)], pairs: u16) -> FontBuilder {
        self.table(b"vhea", vhea(pairs)).table(b"vmtx", vmtx(metrics, pairs.into()))
    }
}

/// 字形 1 つの縦の値：送りと、原点の決まり方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    FromHeights,
    At(i64, i64),
    OverInk(i64, i64),
}

/// 書体 1 つの縦の値の全部。
#[derive(Debug, Clone, PartialEq)]
pub struct VertFace {
    upem: f64,
    pub broken: Option<[u8; 4]>,
    pub units: Vec<Units>,
}

impl VertFace {
    /// 基本の表がなければ `None`。
    pub fn open(file: &[u8], face: u32) -> Option<VertFace> {
        let font = Font::open(file, face)?;
        let upem = font.num(font.table(b"head")?, 18, 2)? as f64;
        let glyphs = font.num(font.table(b"maxp")?, 4, 2)?;
        let answer = |broken, units| Some(VertFace { upem, broken, units });
        let heights = vec![Units::FromHeights; glyphs];
        let (vhea, vmtx) = (font.table(b"vhea"), font.table(b"vmtx"));
        if vhea.is_none() && vmtx.is_none() {
            return answer(None, heights);
        }
        let Some(pairs) = vhea.and_then(|t| pairs_in(&font, t)) else { return answer(Some(*b"vhea"), heights) };
        let Some(list) = vmtx.and_then(|t| listed(&font, t, pairs, glyphs)) else {
            return answer(Some(*b"vmtx"), heights);
        };
        let over: Vec<Units> = list.iter().map(|m| Units::OverInk(m.0, m.1)).collect();
        let glyf = font.table(b"glyf").is_some() && font.table(b"loca").is_some();
        let Some(vorg) = font.table(b"VORG").filter(|_| !glyf) else { return answer(None, over) };
        let Some((default, own)) = origins(&font, vorg) else { return answer(Some(*b"VORG"), over) };
        let at = |(g, m): (usize, &(i64, i64))| Units::At(m.0, own.get(&g).copied().unwrap_or(default));
        answer(None, list.iter().enumerate().map(at).collect())
    }

    /// 大きさ `size` px の、縦の送りと原点の高さ。`top` は箱の上の端（1 em の座標）。
    pub fn place(&self, glyph: u16, size: f64, heights: [f64; 2], top: f64) -> Option<[f64; 2]> {
        Some(match *self.units.get(usize::from(glyph))? {
            Units::FromHeights => [heights[0] + heights[1], heights[0]],
            Units::At(advance, origin) => [advance as f64 / self.upem * size, origin as f64 / self.upem * size],
            Units::OverInk(advance, bearing) => {
                [advance as f64 / self.upem * size, (top + bearing as f64 / self.upem) * size]
            }
        })
    }
}

/// 使える `vhea` の、組の数。
fn pairs_in(font: &Font<'_>, t: Span) -> Option<usize> {
    let major = font.num(t, 0, 4)? >> 16;
    let pairs = font.num(t, 34, 2)?;
    (major == 1 && pairs > 0).then_some(pairs)
}

/// 全部の字形の（送り, 余白）。途中で表が終われば `None`。
fn listed(font: &Font<'_>, t: Span, pairs: usize, glyphs: usize) -> Option<Vec<(i64, i64)>> {
    let mut at = 0;
    let mut advance = 0;
    let mut list = Vec::new();
    for g in 0..glyphs {
        if g < pairs {
            advance = i64::try_from(font.num(t, at, 2)?).expect("2 バイト");
            at += 2;
        }
        list.push((advance, font.int(t, at)?));
        at += 2;
    }
    Some(list)
}

/// `VORG` の既定の値と、字形ごとの値。
fn origins(font: &Font<'_>, t: Span) -> Option<(i64, BTreeMap<usize, i64>)> {
    if font.num(t, 0, 2)? != 1 {
        return None;
    }
    let rows = (0..font.num(t, 6, 2)?)
        .map(|k| Some((font.num(t, 8 + 4 * k, 2)?, font.int(t, 10 + 4 * k)?)))
        .collect::<Option<Vec<_>>>()?;
    let sorted = rows.windows(2).all(|w| w[0].0 < w[1].0);
    let default = font.int(t, 4)?;
    sorted.then(|| (default, rows.into_iter().collect()))
}

/// 輪郭の点（操作点も）の上の端（1 em の座標。描くものがなければ 0）。
pub fn top_of(path: &Path) -> f64 {
    path.coords.iter().skip(1).step_by(2).copied().reduce(f64::max).unwrap_or(0.0)
}

/// 種と乱数の形の字形の、四角（下の端と上の端）。
fn block(bottom: i16, top: i16) -> [Pt; 4] {
    [(100, bottom, true), (100, top, true), (900, top, true), (900, bottom, true)]
}

/// 種の字形：空・四角・操作点の方が高い丸・四角をずらした部品（余白と送りを部品のものにする印つき）・下にある四角・点が 1 つの輪郭つき。
fn shapes() -> Vec<Vec<u8>> {
    let round: [Pt; 5] = [(100, 0, true), (100, 200, true), (500, 800, false), (900, 200, true), (900, 0, true)];
    vec![
        Vec::new(),
        simple(&[&block(0, 600)]),
        simple(&[&round]),
        composite([100, -250, 900, 350], &[Part::at(1, 0, -250).flags(USE_MY_METRICS)]),
        simple(&[&block(-300, -100)]),
        simple(&[&block(0, 400), &[(0, 950, true)]]),
    ]
}

/// [`shapes`] と同じ高さの、CFF の命令の並び（部品の字形は、ずらした四角）。
const PROGRAMS: [&str; 6] = [
    "endchar",
    "100 0 rmoveto 600 vlineto 800 hlineto -600 vlineto endchar",
    "100 0 rmoveto 200 vlineto 0 600 800 0 0 -600 rrcurveto -200 vlineto endchar",
    "100 -250 rmoveto 600 vlineto 800 hlineto -600 vlineto endchar",
    "100 -300 rmoveto 200 vlineto 800 hlineto -200 vlineto endchar",
    "100 0 rmoveto 400 vlineto 800 hlineto -400 vlineto endchar",
];
const GLYPHS: usize = 6;
const METRICS: [(u16, i16); GLYPHS] = [(900, 0), (1000, 50), (1100, -70), (1200, 90), (1300, 110), (1400, 130)];

fn glyf() -> FontBuilder {
    FontBuilder::new(1000, &[(1000, 100); GLYPHS]).with_glyf(&shapes(), true)
}

fn cff() -> FontBuilder {
    FontBuilder::new(1000, &[(1000, 100); GLYPHS]).with_cff(&Cff::new(&PROGRAMS))
}

/// `vhea`・`vmtx`・`VORG` のある CFF の書体（字形は 6 つ。記録は字形より多くてよい）。
pub fn listed_font(default: i16, rows: &[(u16, i16)]) -> FontBuilder {
    cff().with_vertical(&METRICS, 6).table(b"VORG", vorg(default, rows))
}

/// 記録が 3,000 個の `VORG` と、同じ数の字形のある書体（組は 1 つ）。
fn many() -> FontBuilder {
    const N: u16 = 3000;
    let metrics: Vec<(u16, i16)> = (0..N).map(|k| (1000, k as i16)).collect();
    let rows: Vec<(u16, i16)> = (0..N).map(|k| (k, k as i16 - 1500)).collect();
    FontBuilder::with_long_metrics(1000, &metrics, 1)
        .with_cff(&Cff::new(&["endchar"; N as usize]))
        .with_vertical(&metrics, 1)
        .table(b"VORG", vorg(880, &rows))
}

/// 表の一覧（ファイルの `dir` から）の、名前が `tag` の行の位置。
fn row_of(file: &[u8], dir: usize, tag: &[u8; 4]) -> usize {
    let n = usize::from(u16::from_be_bytes([file[dir + 4], file[dir + 5]]));
    (0..n).map(|k| dir + 12 + 16 * k).find(|&r| &file[r..r + 4] == tag).expect("表がある")
}

/// 書体を並べた TTC の、2 つ目からの縦の表を、1 つ目のものと同じ所にする。
fn shared(fonts: &[FontBuilder]) -> Vec<u8> {
    let mut file = collection(fonts);
    let dir = |file: &[u8], k: usize| u32::from_be_bytes(file[12 + 4 * k..16 + 4 * k].try_into().expect("4")) as usize;
    for tag in [b"vhea", b"vmtx", b"VORG"] {
        let from = row_of(&file, dir(&file, 0), tag);
        let place = file[from + 8..from + 16].to_vec();
        for k in 1..fonts.len() {
            let to = row_of(&file, dir(&file, k), tag);
            file[to + 8..to + 16].copy_from_slice(&place);
        }
    }
    file
}

/// 四角の上の端と、縦の仮の点を動かす可変の書体（太さ 400〜900。仮の点は、値に効かない）。
fn variable() -> FontBuilder {
    let mut own = vec![Vec::new(); GLYPHS];
    let up = [(1, 0, 90), (2, 0, 200), (6, 0, 777), (7, 0, -333)];
    own[1] = glyph_variations(None, &[Tuple::some(&[D], &up)]);
    own[3] = glyph_variations(None, &[Tuple::some(&[D], &[(0, 0, -40), (3, 0, 555)])]);
    glyf()
        .table(b"fvar", fvar(&[(*b"wght", [400 << 16, 400 << 16, 900 << 16])], &[]))
        .table(b"gvar", gvar(1, &[vec![D]], &own, true))
}

/// ファズの対象 `font_vert` の種（終わりの 20 バイトは、可変の書体の指定）。
pub fn vert_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let bold = tail_of(&Ask { weight: 760.0, style: Style::Normal, ..Ask::default() });
    let with = |f: FontBuilder| [f.build(), bold.clone()].concat();
    let rows: &[(u16, i16)] = &[(1, 700), (3, -760), (4, 640)];
    let full = |f: FontBuilder| f.with_vertical(&METRICS, 6);
    let cut = |t: Vec<u8>, n: usize| t[..n].to_vec();
    // 同じ名前の行が 2 つ（後ろの行は、組が 1 つと言う）
    let twice = {
        let mut file = full(glyf()).table(b"vhfa", vhea(1)).build();
        let row = row_of(&file, 0, b"vhfa");
        file[row..row + 4].copy_from_slice(b"vhea");
        file
    };
    // 字形の数だけが違う（少ない・同じ・多い）書体が、縦の表を共有する
    let of = |glyphs: u16| listed_font(880, rows).patch(b"maxp", 4, &glyphs.to_be_bytes());
    vec![
        ("glyf", with(full(glyf()))),
        ("glyf-few-pairs", with(glyf().with_vertical(&METRICS, 2))),
        ("glyf-no-tables", with(glyf())),
        ("glyf-vorg", with(full(glyf()).table(b"VORG", vorg(880, rows)))),
        ("glyf-cff-vorg", with(full(glyf()).with_cff(&Cff::new(&PROGRAMS)).table(b"VORG", vorg(880, rows)))),
        ("cff", with(full(cff()))),
        ("cff-vorg", with(listed_font(880, rows))),
        ("cff-vorg-empty", with(listed_font(-880, &[]))),
        ("cff-vorg-many", with(many())),
        ("cff-vorg-alone", with(cff().table(b"VORG", vorg(880, rows)))),
        ("cff-vorg-order", with(listed_font(880, &[(1, 700), (4, 640), (3, 650)]))),
        ("cff-vorg-twice", with(listed_font(880, &[(1, 700), (1, 710)]))),
        ("cff-vorg-short", with(full(cff()).table(b"VORG", cut(vorg(880, rows), 18)))),
        ("vhea-twice", [twice, bold.clone()].concat()),
        ("vhea-alone", with(glyf().table(b"vhea", vhea(6)))),
        ("vmtx-alone", with(glyf().table(b"vmtx", vmtx(&METRICS, 6)))),
        ("vmtx-short", with(full(glyf()).table(b"vmtx", cut(vmtx(&METRICS, 6), 23)))),
        ("pairs-lie", with(full(glyf()).table(b"vhea", vhea(u16::MAX)))),
        ("no-pairs", with(full(glyf()).table(b"vhea", vhea(0)))),
        ("variable", with(full(variable()))),
        ("variable-no-tables", with(variable())),
        (
            "collection",
            [collection(&[full(glyf()), cff(), listed_font(880, rows), full(variable())]), bold.clone()].concat(),
        ),
        ("collection-shared", [shared(&[of(6), of(3), of(6), of(7)]), bold.clone()].concat()),
    ]
}

/// 乱数の形の軸の表：軸の名前と、値の全部。
pub const TABLE: &[(&str, &[&str])] = &[
    ("輪郭", &["glyf", "CFF", "両方", "両方で loca がない"]),
    ("可変", &["ない", "ある"]),
    ("vhea", &["ある", "ない", "短い", "版が 1 でない", "版 1.0"]),
    ("組の数", &["全部", "少ない", "1", "0", "字形より多い"]),
    ("vmtx", &["ある", "ない", "足りない", "余る"]),
    ("VORG", &["ない", "ある", "空", "全部の字形", "版が 1 でない", "数の嘘", "切れた頭", "乱れた順", "重なり"]),
    ("字形", &["ふつう", "字形の数の外の記録"]),
];

/// 乱数の形 1 つ：ファイル（終わりの 20 バイトは指定）と、軸の表の値。
pub struct Mixed {
    pub data: Vec<u8>,
    pub traits: Vec<(&'static str, &'static str)>,
}

/// 種 `seed` の形。
pub fn mixed(seed: u64) -> Mixed {
    let mut rng = ChaCha::from_u64(seed);
    // 半分は、壊れた値を 1 つまでにする（壊れた表が重なると、後ろの表の決めまで届かない）
    let calm = rng.chance(1, 2);
    let kept = if calm { usize::try_from(rng.below(TABLE.len() as u64)).expect("小さい") } else { TABLE.len() };
    let traits: Vec<(&'static str, &'static str)> = TABLE
        .iter()
        .enumerate()
        .map(|(k, (axis, values))| {
            let sound: &[&'static str] = match *axis {
                "vhea" => &["ある", "版 1.0"],
                "組の数" => &["全部", "少ない", "1", "字形より多い"],
                "vmtx" => &["ある", "余る"],
                "VORG" => &["ない", "ある", "空", "全部の字形"],
                _ => values,
            };
            let from = if calm && k != kept { sound } else { values };
            (*axis, *rng.pick(from).expect("値"))
        })
        .collect();
    let of = |axis: &str| traits.iter().find(|t| t.0 == axis).expect("軸").1;
    let int = |rng: &mut ChaCha, lo: i32, hi: i32| {
        lo + i32::try_from(rng.below(u64::try_from(hi - lo + 1).expect("範囲"))).expect("範囲")
    };

    let glyphs = int(&mut rng, 1, 40) as usize;
    let upem = *rng.pick(&[16u16, 1000, 1024, 2048, 2179, 16_384, u16::MAX]).expect("候補");
    let side: Vec<(u16, i16)> = (0..glyphs).map(|_| (int(&mut rng, 0, 2000) as u16, 0)).collect();
    let mut f = FontBuilder::new(upem, &side);
    let pick_box = |rng: &mut ChaCha| {
        let (a, b) = (int(rng, -900, 1500) as i16, int(rng, -900, 1500) as i16);
        (a.min(b), a.max(b))
    };
    let moving = of("可変") == "ある" && matches!(of("輪郭"), "glyf" | "両方");
    if of("輪郭") != "CFF" {
        let mut list: Vec<Vec<u8>> = Vec::new();
        let mut own: Vec<Vec<u8>> = Vec::new();
        for g in 0..glyphs {
            let kind = int(&mut rng, 0, 5);
            // 部品は前の字形だけを指すので、輪にならない
            let (shape, points) = if kind == 0 {
                (Vec::new(), 0)
            } else if kind == 1 && g > 0 {
                let part = Part::at(int(&mut rng, 0, g as i32 - 1) as u16, 0, int(&mut rng, -400, 400));
                let flags = if rng.chance(1, 2) { USE_MY_METRICS } else { 0 };
                (composite([0, 0, 0, int(&mut rng, -999, 999) as i16], &[part.flags(flags)]), 1)
            } else {
                let (lo, hi) = pick_box(&mut rng);
                let mut c = block(lo, hi);
                // 高い方の点を、ときどき操作点にする
                c[1].2 = rng.chance(1, 2);
                (simple(&[&c]), 4)
            };
            let moves: Vec<(i16, i16)> = (0..points + 4).map(|_| (0, int(&mut rng, -300, 300) as i16)).collect();
            own.push(glyph_variations(None, &[Tuple::all(&[D], &moves)]));
            list.push(shape);
        }
        f = f.with_glyf(&list, true);
        if moving {
            let axis = (*b"wght", [100 << 16, 400 << 16, 900 << 16]);
            f = f.table(b"fvar", fvar(&[axis], &[])).table(b"gvar", gvar(1, &[vec![D]], &own, true));
        }
    }
    if of("輪郭") != "glyf" {
        let programs: Vec<String> = (0..glyphs)
            .map(|_| {
                let (lo, hi) = pick_box(&mut rng);
                let h = i32::from(hi) - i32::from(lo);
                match int(&mut rng, 0, 3) {
                    0 => "endchar".to_string(),
                    1 => format!("0 {lo} rmoveto 0 {h} 500 0 0 -{h} rrcurveto endchar"),
                    _ => format!("0 {lo} rmoveto {h} vlineto 500 hlineto -{h} vlineto endchar"),
                }
            })
            .collect();
        f = f.with_cff(&Cff::new(&programs.iter().map(String::as_str).collect::<Vec<_>>()));
    }
    if of("輪郭") == "両方で loca がない" {
        f = f.without(b"loca");
    }

    let pairs = match of("組の数") {
        "全部" => glyphs,
        "少ない" => int(&mut rng, 1, glyphs as i32) as usize,
        "1" => 1,
        "0" => 0,
        _ => glyphs + int(&mut rng, 1, 60_000) as usize,
    };
    let head = {
        let mut t = vhea(pairs as u16);
        match of("vhea") {
            "短い" => t.truncate(int(&mut rng, 1, 35) as usize),
            "版が 1 でない" => t[1] = *rng.pick(&[0, 2]).expect("版"),
            "版 1.0" => t[2] = 0,
            _ => {}
        }
        t
    };
    let metrics: Vec<(u16, i16)> =
        (0..glyphs).map(|_| (rng.next_u32() as u16, int(&mut rng, -2000, 2000) as i16)).collect();
    let mut body = vmtx(&metrics, pairs);
    match of("vmtx") {
        "足りない" => body.truncate(int(&mut rng, 1, body.len() as i32 - 1) as usize),
        "余る" => body.extend(vec![0xa5; int(&mut rng, 1, 9) as usize]),
        _ => {}
    }
    if of("vhea") != "ない" {
        f = f.table(b"vhea", head);
    }
    if of("vmtx") != "ない" {
        f = f.table(b"vmtx", body);
    }

    let whole = of("VORG") == "全部の字形";
    let most = if of("字形") == "ふつう" { glyphs } else { glyphs + 50 };
    let mut rows: Vec<(u16, i16)> = (0..most)
        .filter(|_| whole || rng.chance(1, 3))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|g| (g as u16, int(&mut rng, -3000, 3000) as i16))
        .collect();
    let default = int(&mut rng, -3000, 3000) as i16;
    let first = |rows: &[(u16, i16)]| rows.first().copied().unwrap_or((0, 7));
    let table = match of("VORG") {
        "ない" => None,
        "空" => Some(vorg(default, &[])),
        "版が 1 でない" => {
            let mut t = vorg(default, &rows);
            t[1] = *rng.pick(&[0, 2]).expect("版");
            Some(t)
        }
        "数の嘘" => {
            let mut t = vorg(default, &rows);
            let n = rows.len() as i32;
            t[6..8].copy_from_slice(&(int(&mut rng, n + 1, 65_535) as u16).to_be_bytes());
            Some(t)
        }
        "切れた頭" => Some(vorg(default, &[])[..int(&mut rng, 1, 7) as usize].to_vec()),
        "乱れた順" => {
            rows = vec![(9, 1), first(&rows), (2, 5)];
            Some(vorg(default, &rows))
        }
        "重なり" => {
            let again = (first(&rows).0, 1234);
            rows.insert(rows.len().min(1), again);
            rows.insert(0, again);
            Some(vorg(default, &rows))
        }
        _ => Some(vorg(default, &rows)),
    };
    if let Some(t) = table {
        f = f.table(b"VORG", t);
    }
    let ask = Ask { weight: f64::from(int(&mut rng, 50, 1000)), ..Ask::default() };
    Mixed { data: [f.build(), tail_of(&ask)].concat(), traits }
}
