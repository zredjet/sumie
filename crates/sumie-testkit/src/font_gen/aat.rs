//! AAT の組版の表（`morx`・`kerx`・`ankr`・Apple の形の `kern`・`trak`・`feat`）の組み立て（M5 の単位 K）。表の形は Apple の
//! TrueType Reference Manual から書く。
//!
//! - [`lookup`]：分類の表の 6 つの形
//! - [`Machine`]：状態機械（`morx`・`kerx` の広い形と、`kern` の狭い形）
//! - [`morx`]・[`kerx`]・[`kern`]・[`ankr`]・[`trak`]・[`feat`]：表の全体
//! - [`random`]：乱数の小さな AAT の書体（道具が harfrust と照らし、変異の試験とファズの種になる）

use super::{Be, FontBuilder, Segment4, cmap, cmap4, cmap12, stat};
use crate::chacha::ChaCha;

fn n16(n: usize) -> u16 {
    u16::try_from(n).expect("16 ビットの数")
}

fn n32(n: usize) -> u32 {
    u32::try_from(n).expect("32 ビットの数")
}

/// 2 分の探索の頭（`size` バイトの記録が `n` 個）。
fn search_head(b: Be, size: usize, n: usize) -> Be {
    let log = n.max(1).ilog2();
    let range = size << log;
    b.u16(n16(size)).u16(n16(n)).u16(range as u16).u16(log as u16).u16((size * n).saturating_sub(range) as u16)
}

/// 値を `size` バイト（1・2・4・8）で書く。
fn value(b: Be, size: usize, v: u32) -> Be {
    match size {
        1 => b.u8(v as u8),
        2 => b.u16(v as u16),
        4 => b.u32(v),
        _ => b.u32(0).u32(v),
    }
}

/// 分類の表：`form` は 0・2・4・6・8・10。`map` は（字形, 値）を字形の小さい順に。`size` は値のバイト数（形 8 は 2 だけ、形 4 は値の
/// 並びの 1 つ）。形 0 は `glyphs` 個の字形の全部を書き、`map` にない字形は 0。形 8・10 は、間の字形を 0 で埋める。
pub fn lookup(form: u16, map: &[(u16, u32)], size: usize, glyphs: u16) -> Vec<u8> {
    let get = |g: u16| map.iter().find(|m| m.0 == g).map_or(0, |m| m.1);
    let (first, last) = (map.first().map_or(0, |m| m.0), map.last().map_or(0, |m| m.0));
    let count = if map.is_empty() { 0 } else { last - first + 1 };
    let b = Be::new().u16(form);
    match form {
        0 => (0..glyphs).fold(b, |b, g| value(b, size, get(g))).0,
        2 | 4 => {
            // 続く字形をまとめる（形 2 は値も同じものだけ）
            let mut runs: Vec<Vec<(u16, u32)>> = Vec::new();
            for &(g, v) in map {
                match runs.last_mut() {
                    Some(r) if r.last().is_some_and(|l| l.0.checked_add(1) == Some(g) && (form == 4 || l.1 == v)) => {
                        r.push((g, v));
                    }
                    _ => runs.push(vec![(g, v)]),
                }
            }
            let unit = if form == 2 { 4 + size } else { 6 };
            let mut b = search_head(b, unit, runs.len());
            let mut at = 12 + unit * (runs.len() + 1);
            for r in &runs {
                b = b.u16(r[r.len() - 1].0).u16(r[0].0);
                if form == 2 {
                    b = value(b, size, r[0].1);
                } else {
                    b = b.u16(n16(at));
                    at += r.len() * size;
                }
            }
            b = b.u16(0xffff).u16(0xffff).zeros(unit - 4);
            if form == 4 {
                b = runs.iter().flatten().fold(b, |b, m| value(b, size, m.1));
            }
            b.0
        }
        6 => {
            let b = search_head(b, 2 + size, map.len());
            map.iter().fold(b, |b, m| value(b.u16(m.0), size, m.1)).u16(0xffff).zeros(size).0
        }
        8 => (0..count).fold(b.u16(first).u16(count), |b, k| b.u16(get(first + k) as u16)).0,
        10 => (0..count).fold(b.u16(n16(size)).u16(first).u16(count), |b, k| value(b, size, get(first + k))).0,
        _ => panic!("分類の表の形 {form}"),
    }
}

/// 状態機械の遷移 1 つ：次の状態の番号・旗・表ごとの続きの欄（2 バイトずつ）。
pub type Entry = (u16, u16, Vec<u16>);

/// 状態機械。クラス 0〜3 は決まった意味（終わり・表の外・消した字形・行の終わり）、状態 0・1 は始まり。
#[derive(Debug, Clone, Default)]
pub struct Machine {
    /// クラスの数（4 以上）
    pub classes: u16,
    /// 字形のクラス（字形の小さい順）
    pub glyphs: Vec<(u16, u16)>,
    /// クラスの表の形（広い形だけ）
    pub form: u16,
    /// 状態ごとに、クラスの数だけの遷移の番号
    pub states: Vec<Vec<u16>>,
    pub entries: Vec<Entry>,
}

impl Machine {
    /// 広い形（`morx`・`kerx`）の頭と 3 つの表。頭のあとに `more` バイトを空けておく（表ごとの続きの欄）。
    fn extended(&self, more: usize, all: u16) -> Be {
        let mut b = Be::new().u32(self.classes.into()).zeros(12 + more);
        let map: Vec<(u16, u32)> = self.glyphs.iter().map(|&(g, c)| (g, c.into())).collect();
        let at = n32(b.len());
        b.put_u32(4, at);
        b = b.bytes(&lookup(self.form, &map, 2, all)).pad4();
        let at = n32(b.len());
        b.put_u32(8, at);
        b = self.states.iter().flatten().fold(b, |b, &e| b.u16(e)).pad4();
        let at = n32(b.len());
        b.put_u32(12, at);
        for (next, flags, more) in &self.entries {
            b = more.iter().fold(b.u16(*next).u16(*flags), |b, &v| b.u16(v));
        }
        b.pad4()
    }

    /// 狭い形（`kern`）の頭と 3 つの表。次の状態は、頭から行までのバイト数。
    fn classic(&self, more: usize) -> Be {
        let mut b = Be::new().u16(self.classes).zeros(6 + more);
        let first = self.glyphs.first().map_or(0, |g| g.0);
        let count = self.glyphs.last().map_or(0, |g| g.0 - first + 1);
        let at = n16(b.len());
        b.put_u16(2, at);
        b = b.u16(first).u16(count);
        for k in 0..count {
            b = b.u8(self.glyphs.iter().find(|g| g.0 == first + k).map_or(1, |g| g.1 as u8));
        }
        b = b.pad4();
        let states = n16(b.len());
        b.put_u16(4, states);
        b = self.states.iter().flatten().fold(b, |b, &e| b.u8(e as u8)).pad4();
        let at = n16(b.len());
        b.put_u16(6, at);
        for (next, flags, _) in &self.entries {
            b = b.u16(states + next * self.classes).u16(*flags);
        }
        b.pad4()
    }
}

/// `morx` の副表の coverage の旗。
pub const VERTICAL: u32 = 0x8000_0000;
pub const DESCENDING: u32 = 0x4000_0000;
pub const BOTH: u32 = 0x2000_0000;
pub const LOGICAL: u32 = 0x1000_0000;

/// `morx` の副表 1 つ：coverage（種類の番号を含む）・効かせる旗・中身。
pub type MorxSubtable = (u32, u32, Vec<u8>);

/// `morx` の鎖 1 つ。
#[derive(Debug, Clone, Default)]
pub struct Chain {
    pub default: u32,
    /// feature の（種類, 設定, 足す旗, 残す旗）
    pub features: Vec<(u16, u16, u32, u32)>,
    pub subtables: Vec<MorxSubtable>,
}

/// `morx`（版 2）。
pub fn morx(chains: &[Chain]) -> Vec<u8> {
    let mut b = Be::new().u16(2).u16(0).u32(n32(chains.len()));
    for c in chains {
        let at = b.len();
        b = b.u32(c.default).u32(0).u32(n32(c.features.len())).u32(n32(c.subtables.len()));
        b = c.features.iter().fold(b, |b, f| b.u16(f.0).u16(f.1).u32(f.2).u32(f.3));
        for (coverage, flags, body) in &c.subtables {
            b = b.u32(n32(12 + body.len())).u32(*coverage).u32(*flags).bytes(body);
        }
        let len = n32(b.len() - at);
        b.put_u32(at + 4, len);
    }
    b.0
}

/// 並べ替え（種類 0）。遷移の続きの欄はない。
pub fn rearrangement(m: &Machine, all: u16) -> Vec<u8> {
    m.extended(0, all).0
}

/// 文脈（種類 1）。遷移の続きの欄は（印の表の番号, 今の表の番号）。`tables` は置き換えの表（中身のまま）。
pub fn contextual(m: &Machine, tables: &[Vec<u8>], all: u16) -> Vec<u8> {
    let mut b = m.extended(4, all);
    let start = b.len();
    b.put_u32(16, n32(start));
    b = b.zeros(tables.len() * 4);
    for (k, t) in tables.iter().enumerate() {
        let at = n32(b.len() - start);
        b.put_u32(start + 4 * k, at);
        b = b.bytes(t).pad4();
    }
    b.0
}

/// 合字（種類 2）。遷移の続きの欄は（動きの番号）。
pub fn ligature(m: &Machine, actions: &[u32], components: &[u16], ligatures: &[u16], all: u16) -> Vec<u8> {
    let mut b = m.extended(12, all);
    let at = n32(b.len());
    b.put_u32(16, at);
    b = actions.iter().fold(b, |b, &a| b.u32(a));
    let at = n32(b.len());
    b.put_u32(20, at);
    b = components.iter().fold(b, |b, &c| b.u16(c)).pad4();
    let at = n32(b.len());
    b.put_u32(24, at);
    ligatures.iter().fold(b, |b, &g| b.u16(g)).pad4().0
}

/// 合字の動き 1 つ：旗（`LAST`・`STORE`）と、字形の番号に足す数（30 ビット）。
pub const LAST: u32 = 0x8000_0000;
pub const STORE: u32 = 0x4000_0000;

pub fn action(flags: u32, offset: i32) -> u32 {
    flags | (offset as u32 & 0x3fff_ffff)
}

/// 挿入（種類 5）。遷移の続きの欄は（今の字形の並びの番号, 印の字形の並びの番号）。
pub fn insertion(m: &Machine, glyphs: &[u16], all: u16) -> Vec<u8> {
    let mut b = m.extended(4, all);
    let at = n32(b.len());
    b.put_u32(16, at);
    glyphs.iter().fold(b, |b, &g| b.u16(g)).pad4().0
}

/// `kerx` の副表の coverage の旗。
pub const CROSS_STREAM: u32 = 0x4000_0000;
pub const VARIATION: u32 = 0x2000_0000;
pub const BACKWARDS: u32 = 0x1000_0000;

/// `kerx`：（coverage（形の番号を含む）, 頭 12 バイトのあとの中身）の並び。
pub fn kerx(version: u16, tables: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let b = Be::new().u16(version).u16(0).u32(n32(tables.len()));
    tables.iter().fold(b, |b, (c, t)| b.u32(n32(12 + t.len())).u32(*c).u32(0).bytes(t)).0
}

/// 字形の対の並び（小さい順に並べる）。
fn sorted(pairs: &[(u16, u16, i16)]) -> Vec<(u16, u16, i16)> {
    let mut p = pairs.to_vec();
    p.sort_by_key(|p| (p.0, p.1));
    p
}

/// `kerx` の形 0。
pub fn kerx0(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let n = pairs.len();
    let log = n.max(1).ilog2();
    let range = 6usize << log;
    let b = Be::new().u32(n32(n)).u32(n32(range)).u32(log).u32(n32((n * 6).saturating_sub(range)));
    sorted(pairs).iter().fold(b, |b, p| b.u16(p.0).u16(p.1).i16(p.2)).pad4().0
}

/// `kerx` の形 1。遷移の続きの欄は（値の並びの番号）。
pub fn kerx1(m: &Machine, values: &[i16], all: u16) -> Vec<u8> {
    let mut b = m.extended(4, all);
    let at = n32(b.len());
    b.put_u32(16, at);
    values.iter().fold(b, |b, &v| b.i16(v)).pad4().0
}

/// `kerx` の形 2：左の字形の行・右の字形の列（どちらも 0 から）と、行ごとの値。行の値は `rows` の長さの列。
pub fn kerx2(left: &[(u16, u16)], right: &[(u16, u16)], rows: &[Vec<i16>], form: u16, all: u16) -> Vec<u8> {
    let width = rows.first().map_or(0, Vec::len) * 2;
    // 位置は副表の頭（12 バイトの頭を含む）から
    let mut b = Be::new().u32(n32(width)).zeros(12);
    let at = n32(12 + b.len());
    b.put_u32(4, at);
    // 左の値は、並びの位置の分を含まず、行の幅だけを掛けたもの
    let map = |m: &[(u16, u16)], k: usize| m.iter().map(|&(g, c)| (g, u32::from(c) * n32(k))).collect::<Vec<_>>();
    b = b.bytes(&lookup(form, &map(left, width), 2, all)).pad4();
    let at = n32(12 + b.len());
    b.put_u32(8, at);
    b = b.bytes(&lookup(form, &map(right, 2), 2, all)).pad4();
    let at = n32(12 + b.len());
    b.put_u32(12, at);
    rows.iter().flatten().fold(b, |b, &v| b.i16(v)).pad4().0
}

/// `kerx` の形 4 の動き。
#[derive(Debug, Clone)]
pub enum Attach {
    /// 輪郭の点の番号（印・今）
    Points(Vec<[u16; 2]>),
    /// `ankr` の点の番号（印・今）
    Anchors(Vec<[u16; 2]>),
    /// 座標（印の x・y・今の x・y）
    Places(Vec<[i16; 4]>),
}

/// `kerx` の形 4。遷移の続きの欄は（動きの番号）。
pub fn kerx4(m: &Machine, attach: &Attach, all: u16) -> Vec<u8> {
    let b = m.extended(4, all);
    let at = n32(b.len());
    let (kind, b) = match attach {
        Attach::Points(p) => (0, p.iter().flatten().fold(b.clone(), |b, &v| b.u16(v))),
        Attach::Anchors(p) => (1, p.iter().flatten().fold(b.clone(), |b, &v| b.u16(v))),
        Attach::Places(p) => (2, p.iter().flatten().fold(b.clone(), |b, &v| b.i16(v))),
    };
    let mut b = b.pad4();
    b.put_u32(16, kind << 30 | at);
    b.0
}

/// `kerx` の形 6：左の字形の行・右の字形の列と、行ごとの値。`long` なら分類の表も値も 4 バイト。
pub fn kerx6(left: &[(u16, u16)], right: &[(u16, u16)], rows: &[Vec<i16>], long: bool, form: u16, all: u16) -> Vec<u8> {
    let columns = rows.first().map_or(0, Vec::len);
    let size = if long { 4 } else { 2 };
    let mut b = Be::new().u32(long.into()).u16(n16(rows.len())).u16(n16(columns)).zeros(12);
    let map = |m: &[(u16, u16)], k: usize| m.iter().map(|&(g, c)| (g, u32::from(c) * n32(k))).collect::<Vec<_>>();
    let at = n32(12 + b.len());
    b.put_u32(8, at);
    b = b.bytes(&lookup(form, &map(left, columns), size, all)).pad4();
    let at = n32(12 + b.len());
    b.put_u32(12, at);
    b = b.bytes(&lookup(form, &map(right, 1), size, all)).pad4();
    let at = n32(12 + b.len());
    b.put_u32(16, at);
    rows.iter().flatten().fold(b, |b, &v| if long { b.i32(v.into()) } else { b.i16(v) }).pad4().0
}

/// `ankr`：字形ごとの点。
pub fn ankr(glyphs: &[(u16, Vec<[i16; 2]>)], form: u16, all: u16) -> Vec<u8> {
    let mut data = Be::new();
    let mut map = Vec::new();
    for (g, points) in glyphs {
        map.push((*g, n32(data.len())));
        data = points.iter().flatten().fold(data.u32(n32(points.len())), |b, &v| b.i16(v));
    }
    let mut b = Be::new().u16(0).u16(0).u32(12).u32(0).bytes(&lookup(form, &map, 2, all)).pad4();
    let at = n32(b.len());
    b.put_u32(8, at);
    b.bytes(&data.0).0
}

/// Apple の形の `kern` の副表の coverage の旗。
pub const KERN_VERTICAL: u16 = 0x8000;
pub const KERN_CROSS_STREAM: u16 = 0x4000;
pub const KERN_VARIATION: u16 = 0x2000;

/// Apple の形の `kern`（版 1.0）：（coverage（形の番号を含む）, 頭 8 バイトのあとの中身）の並び。
pub fn kern(tables: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let b = Be::new().u32(0x0001_0000).u32(n32(tables.len()));
    tables.iter().fold(b, |b, (c, t)| b.u32(n32(8 + t.len())).u16(*c).u16(0).bytes(t)).0
}

/// `kern` の形 0。
pub fn kern0(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let n = pairs.len();
    let log = n.max(1).ilog2();
    let range = 6usize << log;
    let b = Be::new().u16(n16(n)).u16(range as u16).u16(log as u16).u16((n * 6).saturating_sub(range) as u16);
    sorted(pairs).iter().fold(b, |b, p| b.u16(p.0).u16(p.1).i16(p.2)).pad4().0
}

/// `kern` の形 1。遷移の旗の下の 14 ビットは、値の並びの番号（ここで状態機械の頭からの位置に直す。`None` は値なし）を続きの欄で渡す。
pub fn kern1(m: &Machine, values: &[i16]) -> Vec<u8> {
    let mut b = m.classic(2);
    let start = n16(b.len());
    b.put_u16(8, start);
    let entries = usize::from(u16::from_be_bytes([b.0[6], b.0[7]]));
    for (k, (_, flags, more)) in m.entries.iter().enumerate() {
        if let Some(&v) = more.first()
            && v != 0xffff
        {
            b.put_u16(entries + 4 * k + 2, flags | (start + 2 * v));
        }
    }
    values.iter().fold(b, |b, &v| b.i16(v)).pad4().0
}

/// `kern` の形 2：左の字形の行・右の字形の列と、行ごとの値。
pub fn kern2(left: &[(u16, u16)], right: &[(u16, u16)], rows: &[Vec<i16>]) -> Vec<u8> {
    let width = rows.first().map_or(0, Vec::len) * 2;
    let mut b = Be::new().u16(n16(width)).zeros(6);
    // 位置は副表の頭（8 バイトの頭を含む）から
    let side = |b: Be, m: &[(u16, u16)], f: &dyn Fn(u16) -> u16| {
        let first = m.first().map_or(0, |g| g.0);
        let count = m.last().map_or(0, |g| g.0 - first + 1);
        let class = |g: u16| m.iter().find(|m| m.0 == g).map_or(0, |m| m.1);
        (0..count).fold(b.u16(first).u16(count), |b, k| b.u16(f(class(first + k))))
    };
    let sizes = [left, right].map(|m| 4 + 2 * m.last().map_or(0, |g| usize::from(g.0 - m[0].0) + 1));
    let array = n16(8 + 8 + sizes[0] + sizes[1]);
    b.put_u16(2, 16);
    b.put_u16(4, n16(16 + sizes[0]));
    b.put_u16(6, array);
    // 左の値は、並びの位置に行の分を足したもの
    b = side(b, left, &|c| array + c * n16(width));
    b = side(b, right, &|c| c * 2);
    rows.iter().flatten().fold(b, |b, &v| b.i16(v)).pad4().0
}

/// `kern` の形 3：左と右のクラス（字形の番号の順に `all` 個）と、クラスの対ごとの値の番号。
pub fn kern3(values: &[i16], left: &[u8], right: &[u8], index: &[Vec<u8>]) -> Vec<u8> {
    assert_eq!(left.len(), right.len(), "字形の数");
    let b = Be::new().u16(n16(left.len())).u8(values.len() as u8).u8(index.len() as u8);
    let b = b.u8(index.first().map_or(0, Vec::len) as u8).u8(0);
    let b = values.iter().fold(b, |b, &v| b.i16(v)).bytes(left).bytes(right);
    index.iter().fold(b, |b, r| b.bytes(r)).pad4().0
}

/// `trak` の向き 1 つ：大きさ（16.16）の並びと、（トラックの値（16.16）, 大きさごとの値）の並び。
#[derive(Debug, Clone, Default)]
pub struct Track {
    pub sizes: Vec<i32>,
    pub tracks: Vec<(i32, Vec<i16>)>,
}

/// `trak`（横書きと、あれば縦書き）。
pub fn trak(horizontal: Option<&Track>, vertical: Option<&Track>) -> Vec<u8> {
    let mut b = Be::new().u32(0x0001_0000).u16(0).zeros(6);
    for (slot, t) in [(6, horizontal), (8, vertical)] {
        let Some(t) = t else { continue };
        let at = b.len();
        b.put_u16(slot, n16(at));
        let sizes = at + 8 + 8 * t.tracks.len();
        let mut values = sizes + 4 * t.sizes.len();
        b = b.u16(n16(t.tracks.len())).u16(n16(t.sizes.len())).u32(n32(sizes));
        for (track, v) in &t.tracks {
            b = b.i32(*track).u16(256).u16(n16(values));
            values += 2 * v.len();
        }
        b = t.sizes.iter().fold(b, |b, &s| b.i32(s));
        b = t.tracks.iter().flat_map(|t| &t.1).fold(b, |b, &v| b.i16(v)).pad4();
    }
    b.0
}

/// `feat`：feature の（種類, 旗, 設定の並び）。種類の小さい順に渡す。
pub fn feat(features: &[(u16, u16, Vec<u16>)]) -> Vec<u8> {
    let mut b = Be::new().u32(0x0001_0000).u16(n16(features.len())).zeros(6);
    let mut at = 12 + 12 * features.len();
    for (kind, flags, settings) in features {
        b = b.u16(*kind).u16(n16(settings.len())).u32(n32(at)).u16(*flags).i16(256);
        at += 4 * settings.len();
    }
    features.iter().flat_map(|f| &f.2).fold(b, |b, &s| b.u16(s).i16(256)).0
}

/// GDEF（字形のクラスだけ）。`classes` は（字形, クラス）を字形の小さい順に。
pub fn gdef(classes: &[(u16, u16)]) -> Vec<u8> {
    let b = Be::new().u16(1).u16(0).u16(12).zeros(6).u16(2).u16(n16(classes.len()));
    classes.iter().fold(b, |b, &(g, c)| b.u16(g).u16(g).u16(c)).0
}

/// `ltag`：言語の札の並び。
pub fn ltag(version: u32, tags: &[&str]) -> Vec<u8> {
    let mut b = Be::new().u32(version).u32(0).u32(n32(tags.len()));
    let mut at = 12 + 4 * tags.len();
    for t in tags {
        b = b.u16(n16(at)).u16(n16(t.len()));
        at += t.len();
    }
    tags.iter().fold(b, |b, t| b.bytes(t.as_bytes())).0
}

/// AAT の試験の小さな書体：U+0041 から `glyphs - 1` 個の字が、字形 1 から順に対応する。送りは 500 ＋ 字形の番号 × 10。
pub fn letters(glyphs: u16) -> FontBuilder {
    let metrics: Vec<(u16, i16)> = (0..glyphs).map(|g| (500 + g * 10, 0)).collect();
    let last = 0x41 + glyphs - 2;
    let table = cmap4(&[Segment4::new(0x41, last, 0u16.wrapping_sub(0x40)), Segment4::new(0xffff, 0xffff, 1)]);
    FontBuilder::new(1000, &metrics).with_empty_outlines().table(b"cmap", cmap(&[(3, 1, table)]))
}

/// [`letters`] に、結合の記号・見えない字・消した字形の番号の字を足したもの：U+0300〜U+0303 が終わりの 4 つの字形、U+200D がその前。
pub fn letters_and_marks(glyphs: u16) -> FontBuilder {
    let marks = u32::from(glyphs) - 4;
    let groups = [[0x41, 0x41 + marks - 3, 1], [0x200d, 0x200d, marks - 1], [0x300, 0x303, marks]];
    let mut groups = groups.to_vec();
    groups.sort_by_key(|g| g[0]);
    letters(glyphs).table(b"cmap", cmap(&[(3, 10, cmap12(12, &groups))]))
}

/// 乱数の表で使う字形の数（[`letters`] の字の数 ＋ 1）。
pub const RANDOM_GLYPHS: u16 = 24;

/// [`random`] の書体が、A〜W のほかに持つ字と、その字形：空白・見えない字・見えない字と間違えやすい幅を残す字（U+3164・1BCA0）・合成しない
/// 結合の記号（Mn・Me）・前の字に続く字（絵文字・国旗・肌の色・半角の濁点）。
pub const OTHERS: [(char, u16); 16] = [
    (' ', 23),
    ('\u{a9}', 11),
    ('\u{ad}', 5),
    ('\u{305}', 9),
    ('\u{34f}', 6),
    ('\u{200c}', 7),
    ('\u{200d}', 8),
    ('\u{20dd}', 10),
    ('\u{3164}', 13),
    ('\u{ff9e}', 14),
    ('\u{1bca0}', 12),
    ('\u{1f1e6}', 15),
    ('\u{1f1e7}', 16),
    ('\u{1f3fb}', 17),
    ('\u{1f600}', 18),
    ('\u{e0061}', 19),
];

/// 右から左の字の始め（א）。
pub const RTL: char = '\u{5d0}';

/// [`letters`] に、同じ字形になる右から左の字（[`RTL`] から）と [`OTHERS`] を足したもの。
pub fn letters_and_others() -> FontBuilder {
    let runs = ['A', RTL].map(|c| [u32::from(c), u32::from(c) + u32::from(RANDOM_GLYPHS) - 2, 1]);
    let mut groups: Vec<[u32; 3]> = OTHERS.iter().map(|&(c, g)| [c.into(), c.into(), g.into()]).chain(runs).collect();
    groups.sort_by_key(|g| g[0]);
    letters(RANDOM_GLYPHS).table(b"cmap", cmap(&[(3, 10, cmap12(12, &groups))]))
}

/// 小さい順の、重ならない字形の並び。
fn some_glyphs(rng: &mut ChaCha, most: u64) -> Vec<u16> {
    let mut g: Vec<u16> = (0..rng.range(1, most)).map(|_| 1 + rng.below(u64::from(RANDOM_GLYPHS) - 1) as u16).collect();
    g.sort_unstable();
    g.dedup();
    g
}

/// lookup の形。形 10 は入れない：HarfBuzz と CoreText に合わせて値のない表とみなすので、クラスや値がなくなって何も試せない（手作りの表の
/// 試験にはある）。
fn a_form(rng: &mut ChaCha) -> u16 {
    *rng.pick(&[0, 2, 4, 6, 8]).expect("空でない")
}

/// 乱数の状態機械。`flags` は遷移の旗の候補、`more` は続きの欄を作り、`idle` は何もしない遷移の続きの欄。
///
/// 半分ほどの機械は、始まりの状態（0・1）で、決まった意味のクラス（終わり・表の外・消した字形）が何もせずに始まりへ戻る（ふつうの書体の
/// 形）。残りは、どのクラスも動きうる：動き出す字形が並びになければ副表ごと飛ばす決まり（`text::aat::state`）が結果に出る。クラスの表には、
/// クラス 1 と書いた字形と、行の幅を超えるクラスの字形も入る。
fn machine(rng: &mut ChaCha, flags: &[u16], idle: &[u16], more: &mut dyn FnMut(&mut ChaCha) -> Vec<u16>) -> Machine {
    let quiet = rng.chance(1, 2);
    let classes = rng.range(4, 7) as u16;
    let states = rng.range(2, 5) as u16;
    let entries = rng.range(2, 8) as u16;
    let glyphs = some_glyphs(rng, 12).into_iter().map(|g| (g, rng.range(1, classes.into()) as u16)).collect();
    let mut entries: Vec<Entry> = (0..entries)
        .map(|_| {
            // 留まる遷移は必ず先の状態へ進める（留まり続ける表は、頭打ちの試験で別に作る）
            let next = rng.below(states.into()) as u16;
            let stay = if next > 1 && rng.chance(1, 4) { 0x4000 } else { 0 };
            let f = flags.iter().fold(0, |f, &b| if rng.chance(1, 2) { f | b } else { f });
            (next, f | stay, more(rng))
        })
        .collect();
    entries.insert(0, (0, 0, idle.to_vec()));
    let states = (0..states)
        .map(|s| {
            (0..classes)
                .map(|c| {
                    loop {
                        let e = rng.below(entries.len() as u64) as u16;
                        let (next, flags, _) = &entries[usize::from(e)];
                        if quiet && s < 2 && c < 4 {
                            break 0;
                        }
                        if flags & 0x4000 == 0 || *next > s {
                            break e;
                        }
                    }
                })
                .collect()
        })
        .collect();
    Machine { classes, glyphs, form: a_form(rng), states, entries }
}

/// 乱数の `morx` の副表の中身（種類の番号と）。
fn random_subtable(rng: &mut ChaCha) -> (u32, Vec<u8>) {
    let all = RANDOM_GLYPHS;
    // 置き換え先：ふつうの字形・ときどき消す印と 0
    let to = |rng: &mut ChaCha| match rng.below(16) {
        0 => 0xffff,
        1 => 0,
        // 書体にない番号
        2 if rng.chance(1, 4) => u32::from(all) + rng.below(40) as u32,
        _ => rng.range(1, u64::from(all) - 1) as u32,
    };
    let map = |rng: &mut ChaCha| some_glyphs(rng, 10).into_iter().map(|g| (g, to(rng))).collect::<Vec<_>>();
    match rng.below(9) {
        0 | 1 | 7 => {
            let tables: Vec<Vec<u8>> = (0..rng.range(1, 3)).map(|_| lookup(a_form(rng), &map(rng), 2, all)).collect();
            let n = tables.len() as u64;
            let pick = move |rng: &mut ChaCha| if rng.chance(1, 2) { 0xffff } else { rng.below(n) as u16 };
            let m = machine(rng, &[0x8000], &[0xffff, 0xffff], &mut |rng| vec![pick(rng), pick(rng)]);
            (1, contextual(&m, &tables, all))
        }
        5 => {
            let verb = rng.range(1, 15) as u16;
            let mut m = machine(rng, &[0x8000, 0x2000, 0x2000, verb], &[], &mut |_| vec![]);
            // ときどき、遷移ごとに違う動き
            if rng.chance(1, 3) {
                for e in m.entries.iter_mut().filter(|e| e.1 & 0xf != 0) {
                    e.1 = e.1 & !0xf | rng.range(1, 15) as u16;
                }
            }
            (0, rearrangement(&m, all))
        }
        6 => {
            // 挿す所・前か後ろか・数（ときどき、並びが表の外）。挿す字形には、消す印もある。ときどき、数は 31 まで
            let many = rng.chance(1, 8);
            let with: Vec<u16> = (0..if many { 36 } else { 6 }).map(|_| to(rng) as u16).collect();
            let pick = |rng: &mut ChaCha| if rng.chance(1, 2) { 0xffff } else { rng.below(7) as u16 };
            let some = |rng: &mut ChaCha| {
                if many { rng.range(1, 31) as u16 } else { 1 << rng.below(2) | u16::from(rng.chance(1, 3)) }
            };
            // 0x2000・0x1000 は、結果に効かない旗
            let flags = [0x8000, 0x800, 0x400, 0x2000, 0x1000, some(rng) << 5, some(rng)];
            let m = machine(rng, &flags, &[0xffff, 0xffff], &mut |rng| vec![pick(rng), pick(rng)]);
            (5, insertion(&m, &with, all))
        }
        2 | 3 | 8 => {
            let actions: Vec<u32> = (0..rng.range(1, 8))
                .map(|k| {
                    let flags = [0, 0, STORE, LAST, LAST | STORE][rng.below(5) as usize];
                    // 部品の番号が、だいたい表の中に入るように。ときどき、後ろの表の中身を部品の値として読む
                    let far = if rng.chance(1, 24) { rng.below(400) as i32 } else { 0 };
                    // ときどき、消した字形（0xFFFF）が部品になる
                    let far = if rng.chance(1, 8) { -0xffff } else { far };
                    let offset = far + rng.range(0, 6) as i32 - rng.range(0, 6) as i32;
                    action(if k == 7 { LAST } else { flags }, offset)
                })
                .chain([action(LAST, 0)])
                .collect();
            let components: Vec<u16> = (0..all + 8).map(|_| rng.below(4) as u16).collect();
            let ligatures: Vec<u16> = (0..24).map(|_| rng.range(1, u64::from(all) - 1) as u16).collect();
            let n = actions.len() as u64;
            let m = machine(rng, &[0x8000, 0x8000, 0x2000], &[0], &mut |rng| vec![rng.below(n) as u16]);
            (2, ligature(&m, &actions, &components, &ligatures, all))
        }
        _ => (4, lookup(a_form(rng), &map(rng), 2, all)),
    }
}

/// 乱数の鎖の行に入る（種類, 設定）と、[`random_feat`] に入る種類。
const ROWS: [(u16, u16); 18] = [
    (1, 2),
    (1, 3),
    (1, 18),
    (1, 19),
    (3, 3),
    (17, 0),
    (17, 3),
    (21, 0),
    (21, 1),
    (36, 0),
    (36, 1),
    (37, 0),
    (37, 1),
    (39, 0),
    (39, 1),
    (39, 2),
    (39, 3),
    (39, 4),
];

/// 乱数の書体の `ltag` に入る札と、[`Case`] の言語。
pub const LANGS: [&str; 8] = ["", "sr", "sr-Latn", "SR_latn-RS", "zh-Hant", "pl", "p", "en-US"];

/// 乱数の `ltag`。
pub fn random_ltag(rng: &mut ChaCha) -> Vec<u8> {
    let tags: Vec<&str> = (0..rng.range(1, 4)).map(|_| *rng.pick(&LANGS).expect("空でない")).collect();
    ltag(1, &tags)
}

/// 乱数の `feat`。
pub fn random_feat(rng: &mut ChaCha) -> Vec<u8> {
    let kinds = [1u16, 3, 17, 21, 36, 37, 39].into_iter().filter(|_| rng.chance(2, 3)).collect::<Vec<_>>();
    // ときどき、設定のない種類（効かない）
    let rows: Vec<_> = kinds
        .iter()
        .map(|&k| {
            let flags = if rng.chance(1, 2) { 0x8000 } else { 0 };
            (k, flags, if rng.chance(1, 8) { vec![] } else { vec![0, 1] })
        })
        .collect();
    let mut d = feat(&rows);
    // ときどき、終わりの設定が表の外（表の全部が効かない）
    if rng.chance(1, 8) {
        d.pop();
    }
    d
}

/// 乱数の `morx`。
pub fn random_morx(rng: &mut ChaCha) -> Vec<u8> {
    let chains: Vec<Chain> = (0..rng.range(1, 2))
        .map(|_| Chain {
            // 副表の旗は下の 3 ビット
            default: rng.range(1, 7) as u32 | 1,
            features: (0..rng.below(8))
                .map(|_| {
                    let (kind, setting) = *rng.pick(&ROWS).expect("空でない");
                    (kind, setting, rng.below(8) as u32, !(rng.below(8) as u32))
                })
                .collect(),
            subtables: (0..rng.range(1, 3))
                .map(|_| {
                    let (kind, body) = random_subtable(rng);
                    let back = if rng.chance(1, 3) { DESCENDING } else { 0 };
                    let both = if rng.chance(1, 2) { BOTH } else { 0 };
                    let logical = if rng.chance(1, 3) { LOGICAL } else { 0 };
                    // ときどき、縦だけの副表（使わない）
                    let tall = if rng.chance(1, 16) { VERTICAL } else { 0 };
                    (kind | back | both | logical | tall, 1 << rng.below(3), body)
                })
                .collect(),
        })
        .collect();
    morx(&chains)
}

fn a_value(rng: &mut ChaCha) -> i16 {
    rng.range(0, 400) as i16 - 200
}

/// 乱数の対の並び。3 つに 1 つの並びは、同じ対を何度も持つ（実物の Hoefler Text にもある）。
fn random_pairs(rng: &mut ChaCha) -> Vec<(u16, u16, i16)> {
    let most = if rng.chance(1, 3) { 6 } else { u64::from(RANDOM_GLYPHS) - 1 };
    let g = |rng: &mut ChaCha| rng.range(1, most) as u16;
    (0..rng.range(1, 60)).map(|_| (g(rng), g(rng), a_value(rng))).collect()
}

/// 字形とクラスの対の並び。
type Classes = Vec<(u16, u16)>;

/// 乱数のクラスの表 2 つと、値の表。
fn random_grid(rng: &mut ChaCha) -> (Classes, Classes, Vec<Vec<i16>>) {
    let (rows, columns) = (rng.range(1, 4), rng.range(1, 4));
    let side = |rng: &mut ChaCha, n: u64| some_glyphs(rng, 14).into_iter().map(|g| (g, rng.below(n) as u16)).collect();
    let (left, right) = (side(rng, rows), side(rng, columns));
    let grid = (0..rows).map(|_| (0..columns).map(|_| a_value(rng)).collect()).collect();
    (left, right, grid)
}

/// 乱数の値の並びの集まり（どの並びも終わりの印で終わる）と、並びの始まりの番号。`odd` なら終わりは最後の値の奇数、でなければ −1 の値。
fn random_lists(rng: &mut ChaCha, odd: bool, cross: bool) -> (Vec<i16>, Vec<u16>) {
    let (mut values, mut starts) = (Vec::new(), Vec::new());
    for _ in 0..rng.range(1, 4) {
        starts.push(n16(values.len()));
        // ときどき、積み上げの深さ（8）より長い並び
        let most = if rng.chance(1, 4) { 14 } else { 4 };
        for _ in 0..rng.range(1, most) {
            let reset = cross && rng.chance(1, 4);
            values.push(if reset { i16::MIN } else { a_value(rng) & !1 });
        }
        if odd {
            *values.last_mut().expect("1 つ以上") |= 1;
        } else {
            values.push(-1);
        }
    }
    (values, starts)
}

fn one_of(rng: &mut ChaCha, starts: &[u16]) -> Vec<u16> {
    vec![if rng.chance(1, 2) { 0xffff } else { *rng.pick(starts).expect("空でない") }]
}

/// 乱数の `ankr`（字形ごとに 3 点）。
pub fn random_ankr(rng: &mut ChaCha) -> Vec<u8> {
    let glyphs: Vec<_> =
        some_glyphs(rng, 40).into_iter().map(|g| (g, (0..3).map(|_| [a_value(rng), a_value(rng)]).collect())).collect();
    ankr(&glyphs, a_form(rng), RANDOM_GLYPHS)
}

/// 乱数の `kerx`。
pub fn random_kerx(rng: &mut ChaCha) -> Vec<u8> {
    let all = RANDOM_GLYPHS;
    // 行から離れる動きと結び（形 4）は混ぜない（architecture.md §7.2 の K の「既知の差」）：システムの書体に例がなく（`kerx` に行から離れる副表はない）、HarfBuzz は、動きの当たる
    // 字形がなければ副表がなかったことにするなど、細かい所が違う
    let crossing = rng.chance(1, 3);
    let tables: Vec<(u32, Vec<u8>)> = (0..rng.range(1, 3))
        .map(|_| {
            let cross = crossing && rng.chance(1, 2);
            let form = if crossing {
                *rng.pick(&[0, 1, 2, 6]).expect("空でない")
            } else {
                *rng.pick(&[0, 1, 2, 4, 6]).expect("空でない")
            };
            let (form, body) = match form {
                0 => (0, kerx0(&random_pairs(rng))),
                1 => {
                    let (values, starts) = random_lists(rng, false, cross);
                    let m = machine(rng, &[0x8000, 0x8000, 0x2000], &[0xffff], &mut |rng| one_of(rng, &starts));
                    (1, kerx1(&m, &values, all))
                }
                2 => {
                    let (l, r, rows) = random_grid(rng);
                    (2, kerx2(&l, &r, &rows, a_form(rng), all))
                }
                4 => {
                    let m = machine(rng, &[0x8000], &[0xffff], &mut |rng| {
                        vec![if rng.chance(1, 2) { 0xffff } else { rng.below(3) as u16 }]
                    });
                    let attach = if rng.chance(1, 2) {
                        Attach::Anchors((0..3).map(|_| [rng.below(4) as u16, rng.below(4) as u16]).collect())
                    } else {
                        Attach::Places((0..3).map(|_| [(); 4].map(|()| a_value(rng))).collect())
                    };
                    (4, kerx4(&m, &attach, all))
                }
                _ => {
                    let (l, r, rows) = random_grid(rng);
                    let form = a_form(rng);
                    // 値が 4 バイトの表の lookup 形 8 は、harfrust・HarfBuzz・CoreText で読み方が違う（実物に例はない）
                    (6, kerx6(&l, &r, &rows, form != 8 && rng.chance(1, 2), form, all))
                }
            };
            let back = if rng.chance(1, 3) { BACKWARDS } else { 0 };
            (form | back | if cross { CROSS_STREAM } else { 0 }, body)
        })
        .collect();
    kerx(2, &tables)
}

/// 乱数の Apple の形の `kern`。
pub fn random_kern(rng: &mut ChaCha) -> Vec<u8> {
    let tables: Vec<(u16, Vec<u8>)> = (0..rng.range(1, 3))
        .map(|_| {
            let cross = rng.chance(1, 4);
            let (form, body) = match rng.below(4) {
                0 => (0, kern0(&random_pairs(rng))),
                1 => {
                    let (values, starts) = random_lists(rng, true, cross);
                    let m = machine(rng, &[0x8000, 0x8000], &[0xffff], &mut |rng| one_of(rng, &starts));
                    (1, kern1(&m, &values))
                }
                2 => {
                    let (l, r, rows) = random_grid(rng);
                    (2, kern2(&l, &r, &rows))
                }
                _ => {
                    let (l, r, rows) = random_grid(rng);
                    let values: Vec<i16> = rows.iter().flatten().copied().collect();
                    let columns = rows[0].len();
                    let index: Vec<Vec<u8>> =
                        (0..rows.len()).map(|i| (0..columns).map(|j| (i * columns + j) as u8).collect()).collect();
                    let side = |m: &[(u16, u16)]| {
                        (0..RANDOM_GLYPHS).map(|g| m.iter().find(|m| m.0 == g).map_or(0, |m| m.1 as u8)).collect()
                    };
                    let (l, r): (Vec<u8>, Vec<u8>) = (side(&l), side(&r));
                    (3, kern3(&values, &l, &r, &index))
                }
            };
            (form | if cross { KERN_CROSS_STREAM } else { 0 }, body)
        })
        .collect();
    kern(&tables)
}

/// 乱数の `trak`。
pub fn random_trak(rng: &mut ChaCha) -> Vec<u8> {
    let mut sizes: Vec<i32> = (0..rng.range(1, 5)).map(|_| (rng.range(4, 90) as i32) << 16).collect();
    sizes.sort_unstable();
    sizes.dedup();
    let mut tracks: Vec<i32> = [-1, 0, 1, 2].into_iter().filter(|_| rng.chance(1, 2)).map(|t| t << 16).collect();
    if tracks.is_empty() {
        tracks.push(0);
    }
    let tracks = tracks.into_iter().map(|t| (t, sizes.iter().map(|_| a_value(rng)).collect())).collect();
    trak(Some(&Track { sizes, tracks }), None)
}

/// 終わりの副表の、書いてある長さを `by` だけ短くする（中身はそのまま。副表の頭の `head` バイトより短くはしない）。`table` の `at` から
/// `count` 個の副表が並ぶ。長さが表の外を指していれば、何もしない。
pub fn shorten(table: &mut [u8], at: usize, count: u32, head: u32, by: u32) {
    let length = |t: &[u8], at: usize| Some(u32::from_be_bytes(*t.get(at..)?.first_chunk()?));
    let mut at = at;
    for _ in 1..count {
        let Some(n) = length(table, at) else { return };
        at += n as usize;
    }
    if let Some(n) = length(table, at) {
        table[at..at + 4].copy_from_slice(&n.saturating_sub(by).max(head.min(n)).to_be_bytes());
    }
}

/// `morx` の、鎖ごとの終わりの副表の長さを短くする。
fn shorten_chains(rng: &mut ChaCha, table: &mut [u8]) {
    let number = |t: &[u8], at: usize| u32::from_be_bytes(*t[at..].first_chunk().expect("組み立てた表"));
    let mut at = 8;
    for _ in 0..number(table, 4) {
        let (size, rows, count) = (number(table, at + 4), number(table, at + 8), number(table, at + 12));
        shorten(table, at + 16 + 12 * rows as usize, count, 12, rng.below(120) as u32);
        at += size as usize;
    }
}

/// 乱数の AAT の書体（`morx`・`kerx` と `ankr` か `kern`・`trak` と `STAT` を、それぞれ半分ほどの割合で持つ）。
pub fn random(rng: &mut ChaCha) -> Vec<u8> {
    let mut f = letters_and_others();
    let morx = rng.chance(2, 3);
    if morx {
        let mut d = random_morx(rng);
        // ときどき、副表の書いてある長さより後ろを読ませる
        if rng.chance(1, 6) {
            shorten_chains(rng, &mut d);
        }
        f = f.table(b"morx", d);
        if rng.chance(1, 2) {
            f = f.table(b"feat", random_feat(rng));
        }
        if rng.chance(1, 2) {
            f = f.table(b"ltag", random_ltag(rng));
        }
    }
    let place = rng.below(4);
    match place {
        0 | 1 => {
            let mut d = random_kerx(rng);
            if rng.chance(1, 6) {
                let count = u32::from(d[7]);
                shorten(&mut d, 8, count, 12, rng.below(120) as u32);
            }
            f = f.table(b"kerx", d).table(b"ankr", random_ankr(rng));
        }
        2 => {
            let mut d = random_kern(rng);
            if rng.chance(1, 6) {
                let count = u32::from(d[7]);
                shorten(&mut d, 8, count, 8, rng.below(80) as u32);
            }
            f = f.table(b"kern", d);
        }
        _ => {}
    }
    if rng.chance(1, 4) {
        let classes: Vec<_> = (1..RANDOM_GLYPHS).map(|g| (g, if rng.chance(1, 4) { 3 } else { 1 })).collect();
        f = f.table(b"GDEF", gdef(&classes));
    }
    // AAT の表が 1 つもない書体は作らない
    if rng.chance(1, 3) || !morx && place > 2 {
        f = f.table(b"trak", random_trak(rng)).table(b"STAT", stat());
    }
    f.build()
}

/// 1 つの区切りを組む入力：頭の 3 バイトは、求める feature の旗・大きさ（下の 6 ビット）と本来と逆の向きの印と右から左の印（上の 2 ビット）・字の数（下の 5 ビット）と
/// 言語（上の 3 ビット。[`LANGS`]）、続く字の数だけのバイトが字、残りが書体。
/// 種つきの変異の試験とファズの対象 `shape_aat` が使う。
#[derive(Debug, Clone)]
pub struct Case<'a> {
    pub text: String,
    pub features: Vec<([u8; 4], u32)>,
    pub size: f64,
    pub rtl: bool,
    /// 向きが、文字の種類の本来の向き（`rtl`）と逆の区切りか
    pub turned: bool,
    pub lang: &'static str,
    /// 書体の GDEF の字形のクラス（字形の番号の順。なければ空）。組み立て器の [`gdef`] の形だけを読む
    pub classes: Vec<u8>,
    pub font: &'a [u8],
}

/// [`Case`] の旗のビットごとの feature。
const ASKED: [([u8; 4], u32); 8] = [
    (*b"kern", 0),
    (*b"liga", 0),
    (*b"smcp", 1),
    (*b"onum", 1),
    (*b"calt", 0),
    (*b"dlig", 1),
    (*b"aalt", 3),
    (*b"clig", 0),
];

impl<'a> Case<'a> {
    /// 頭が切れていれば `None`。
    pub fn read(data: &'a [u8]) -> Option<Case<'a>> {
        let (&[flags, size, count], rest) = data.split_first_chunk::<3>()?;
        let (text, font) = rest.split_at_checked((count & 31).into())?;
        // 組み立て器の書体の字（A から）と、記号・見えない字・書体にない字
        let others = ['\u{300}', '\u{301}', '\u{302}', '\u{200d}', '\u{200c}', ' ', '\u{34f}', '\u{fe0f}'];
        let one = |&b: &u8| match b {
            0..0xc0 => char::from(b'A' + b % 24),
            0xc0..0xe0 => others[usize::from(b % 8)],
            _ => OTHERS[usize::from(b % 16)].0,
        };
        let features = ASKED.iter().enumerate().filter(|f| flags >> f.0 & 1 != 0).map(|f| *f.1).collect();
        Some(Case {
            text: text.iter().map(one).collect(),
            features,
            size: f64::from(size & 63) / 2.0,
            rtl: size > 127,
            turned: size & 64 != 0,
            lang: LANGS[usize::from(count >> 5)],
            classes: table_of(font, b"GDEF").map(classes_of).unwrap_or_default(),
            font,
        })
    }

    /// `size` のいちばん上のビットは右から左の印、その次は本来と逆の向きの印、`lang` は [`LANGS`] の番号、`text` は字の番号（0 が A。0xC0 からは記号など）。
    pub fn write(flags: u8, size: u8, lang: u8, text: &[u8], font: &[u8]) -> Vec<u8> {
        let count = u8::try_from(text.len()).ok().filter(|&n| n < 32).expect("字は 31 まで");
        [&[flags, size, lang << 5 | count], text, font].concat()
    }
}

/// [`gdef`] の書いた、字形のクラス。
fn classes_of(d: &[u8]) -> Vec<u8> {
    let mut out = vec![0; RANDOM_GLYPHS.into()];
    for row in d.get(16..).unwrap_or(&[]).as_chunks::<6>().0 {
        if let Some(c) = out.get_mut(usize::from(u16::from_be_bytes([row[0], row[1]]))) {
            *c = row[5];
        }
    }
    out
}

/// 書体の中の表（なければ `None`。組み立て器の書体と、それを変異させたもの）。
pub fn table_of<'a>(font: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let number = |at: usize| usize::try_from(u32::from_be_bytes(*font.get(at..)?.first_chunk::<4>()?)).ok();
    let count = usize::from(u16::from_be_bytes(*font.get(4..)?.first_chunk::<2>()?));
    let row = (0..count).map(|k| 12 + 16 * k).find(|&at| font.get(at..at + 4) == Some(tag))?;
    font.get(number(row + 8)?..)?.get(..number(row + 12)?)
}

/// 同じ字形に留まり続ける状態機械。
fn stuck(more: &[u16], flags: u16) -> Machine {
    Machine {
        classes: 5,
        glyphs: vec![(3, 4)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1]; 2],
        entries: vec![(0, 0, vec![0xffff; more.len()]), (0, 0x4000 | flags, more.to_vec())],
    }
}

/// 「A」の並びを次々に合字（字形 1 のまま）にする `morx` の合字の副表：2 つ目からは、すぐ前の消した字形と次の A を合わせるので、まとめる範囲は
/// いつも 2 字形で、同じまとまりの外の字形だけが増えていく。
pub fn growing_ligature(all: u16) -> Vec<u8> {
    let m = Machine {
        classes: 5,
        glyphs: vec![(1, 4)],
        form: 6,
        states: vec![
            vec![0, 0, 0, 0, 1],
            vec![0, 0, 0, 0, 1],
            vec![0, 0, 0, 0, 2],
            vec![0, 0, 3, 0, 0],
            vec![0, 0, 0, 0, 4],
        ],
        entries: vec![
            (0, 0, vec![0]),
            (2, 0x8000, vec![0]),
            (3, 0xe000, vec![0]),
            (4, 0x8000, vec![0]),
            (3, 0xe000, vec![2]),
        ],
    };
    // 後の組の動きは、消した字形（0xFFFF）の部品を 0 番目から引く
    ligature(&m, &[0, LAST, 0, action(LAST, -0xffff)], &[0; 32], &[1, 1], all)
}

/// ファズの対象 `shape_aat` の種（名前と、[`Case`] の形の入力）。
pub fn seeds() -> Vec<(String, Vec<u8>)> {
    let all = RANDOM_GLYPHS;
    let mut out = Vec::new();
    let mut add = |name: &str, flags: u8, text: &[u8], font: Vec<u8>| {
        let lang = u8::from(name.starts_with("lang"));
        let size = match name.split('-').next() {
            Some("rtl") => 24 | 128,
            Some("against") => 24 | 64,
            Some("both") => 24 | 192,
            _ => 24,
        };
        out.push((name.to_owned(), Case::write(flags, size, lang, text, &font)));
    };
    let words: Vec<Vec<u8>> = {
        let mut rng = ChaCha::from_u64(7);
        (0..6).map(|_| (0..rng.range(4, 28)).map(|_| rng.below(all.into()) as u8).collect()).collect()
    };
    let mut rng = ChaCha::from_u64(11);
    for (k, word) in words.iter().enumerate() {
        add(&format!("morx-{k}"), 0, word, letters(all).table(b"morx", random_morx(&mut rng)).build());
        let kerx = letters(all).table(b"kerx", random_kerx(&mut rng)).table(b"ankr", random_ankr(&mut rng));
        add(&format!("kerx-{k}"), 0, word, kerx.build());
        add(&format!("kern-{k}"), 0, word, letters(all).table(b"kern", random_kern(&mut rng)).build());
        add(&format!("all-{k}"), 0, word, random(&mut rng));
    }
    let abc: Vec<u8> = (0..12).chain(0..12).collect();
    let trak = letters(all).table(b"trak", random_trak(&mut rng)).table(b"STAT", stat()).build();
    add("trak", 0, &abc, trak);
    // 留まり続ける機械（歩数を使い切る）
    let one = |kind, body| morx(&[Chain { default: 1, features: vec![], subtables: vec![(kind, 1, body)] }]);
    let swap = lookup(6, &[(3, 3)], 2, all);
    add(
        "stuck-morx",
        0,
        &abc,
        letters(all).table(b"morx", one(1, contextual(&stuck(&[0xffff, 0], 0), &[swap], all))).build(),
    );
    // 留まりながら、1 つの字形を次々に新しい番号にする（置き換わった字形の並びが伸びる）
    let grow = Machine {
        classes: 5,
        glyphs: (1..=1000).map(|g| (g, 4)).collect(),
        form: 8,
        states: vec![vec![0, 0, 0, 0, 1]; 2],
        entries: vec![(0, 0, vec![0xffff; 2]), (1, 0x4000, vec![0xffff, 0])],
    };
    let next = lookup(8, &(1..=1000).map(|g| (g, u32::from(g % 1000) + 1)).collect::<Vec<_>>(), 2, all);
    add(
        "stuck-replaced",
        0,
        &[0, 1, 2, 3],
        letters(all).table(b"morx", one(1, contextual(&grow, &[next], all))).build(),
    );
    let ligatures: Vec<u16> = (0..all).collect();
    let join = ligature(&stuck(&[0], 0xa000), &[0, 0, LAST], &ligatures, &ligatures, all);
    add("stuck-ligature", 0, &abc, letters(all).table(b"morx", one(2, join)).build());
    let shifts = kerx(2, &[(1, kerx1(&stuck(&[0], 0x8000), &[1, 2, 3, -1], all))]);
    add("stuck-kerx", 0, &abc, letters(all).table(b"kerx", shifts).build());
    let narrow = kern(&[(1, kern1(&stuck(&[0], 0x8000), &[2, 4, 7]))]);
    add("stuck-kern", 0, &abc, letters(all).table(b"kern", narrow).build());
    // 今の字形のそばに 31 字形ずつ（字形の数の頭打ち）と、今の字形と遠い印のそばに 1 字形ずつ（歩数の頭打ち）
    for (name, flags) in [("stuck-insert", 31 << 5), ("stuck-insert-far", 1 << 5 | 1)] {
        let put = insertion(&stuck(&[0, 0], flags), &[3; 31], all);
        add(name, 0, &abc, letters(all).table(b"morx", one(5, put)).build());
    }
    // 1 字形の範囲を並べ替え続ける
    let still = rearrangement(&stuck(&[], 0xa001), all);
    add("stuck-rearrange", 0, &abc, letters(all).table(b"morx", one(0, still)).build());
    // 逆の向きの区切りで、合字のまとまりが、始めの側へ伸びていく（そのたびに全部を見る）
    add("against-grow", 0, &[0; 31], letters(all).table(b"morx", one(2, growing_ligature(all))).build());
    // 右から左
    let mut turned = ChaCha::from_u64(9);
    for (k, word) in words.iter().enumerate() {
        add(&format!("rtl-{k}"), 0, word, random(&mut turned));
    }
    // 向きが、文字の種類の本来の向きと逆の区切り
    let mut against = ChaCha::from_u64(10);
    for (k, word) in words.iter().enumerate() {
        add(&format!("{}-{k}", if k % 2 == 0 { "against" } else { "both" }), 0, word, random(&mut against));
    }
    // 並べ替え・挿入
    let turn = Machine {
        states: vec![vec![0, 0, 0, 0, 1], vec![0, 0, 0, 0, 1], vec![0, 2, 0, 0, 1]],
        entries: vec![(0, 0, vec![]), (2, 0x8000, vec![]), (0, 0x2001, vec![])],
        ..stuck(&[], 0)
    };
    let put =
        Machine { entries: vec![(0, 0, vec![0xffff; 2]), (1, 0x8000 | 1 << 5, vec![0, 0xffff])], ..stuck(&[], 0) };
    add("rearrange", 0, &abc, letters(all).table(b"morx", one(0, rearrangement(&turn, all))).build());
    add("insert", 0, &abc, letters(all).table(b"morx", one(5, insertion(&put, &[1, 2], all))).build());
    // 同じことを終わりから（`DESCENDING`）
    add("insert-back", 0, &abc, letters(all).table(b"morx", one(5 | 1 << 30, insertion(&put, &[1, 2], all))).build());
    // 記号・見えない字と、結び
    let hook = Machine {
        classes: 6,
        glyphs: vec![(1, 4), (2, 4), (20, 5), (21, 5)],
        form: 2,
        states: vec![vec![0, 0, 0, 0, 1, 2]; 2],
        entries: vec![(0, 0, vec![0xffff]), (0, 0x8000, vec![0xffff]), (0, 0x8000, vec![0])],
    };
    let marks = letters_and_marks(all)
        .table(
            b"kerx",
            kerx(2, &[(0, kerx0(&[(1, 2, -50), (2, 1, 31)])), (4, kerx4(&hook, &Attach::Anchors(vec![[1, 0]]), all))]),
        )
        .table(b"ankr", random_ankr(&mut rng));
    add("marks", 0, &[0, 0xc0, 1, 0xc1, 0xc2, 0, 0xc3, 1, 0xc4, 0, 0xc6, 1, 0xc7, 1], marks.build());
    // feature：旗ごとに副表 1 つ
    let rows =
        [(1, 2, 1, !0), (1, 3, 0, !1), (3, 3, 2, !0), (37, 1, 4, !0), (21, 0, 8, !0), (17, 3, 16, !0), (36, 1, 0, !32)];
    let subtables = (0..6u16).map(|k| (4, 1 << k, lookup([0, 2, 4, 6, 8, 10][usize::from(k)], &[(k + 1, 12)], 2, all)));
    let chains = [Chain { default: 33, features: rows.to_vec(), subtables: subtables.collect() }];
    let kinds: Vec<_> =
        [(1, 0), (17, 0x8000), (21, 0x8000), (36, 0x8000), (37, 0x8000)].map(|k| (k.0, k.1, vec![0, 1])).into();
    let asked = letters(all).table(b"morx", morx(&chains)).table(b"feat", feat(&kinds)).build();
    add("features", 0b1111_1110, &abc, asked);
    // 言語の行
    let rows = [(39, 1, 1, !0), (39, 2, 2, !0), (39, 3, 4, !1)];
    let subtables = (0..3u16).map(|k| (4, 1 << k, lookup(6, &[(k + 1, 12)], 2, all))).collect();
    let spoken = morx(&[Chain { default: 0, features: rows.to_vec(), subtables }]);
    let tags = ltag(1, &["sr", "sr-Latn", "SR"]);
    add("lang", 0, &abc, letters(all).table(b"morx", spoken).table(b"ltag", tags).build());
    // 副表のない鎖だけの並び（鎖ごとに歩数を引く）
    let empty: Vec<Chain> = (0..200).map(|_| Chain { default: 1, features: vec![], subtables: vec![] }).collect();
    add("chains", 0, &abc, letters(all).table(b"morx", morx(&empty)).build());
    // 全体を 1 つのまとまりにしてから、頭を消す
    let whole = Machine {
        classes: 6,
        glyphs: vec![(2, 4), (4, 5)],
        form: 6,
        states: vec![vec![0, 0, 0, 0, 1, 0], vec![0, 0, 0, 0, 1, 0], vec![2, 2, 2, 2, 2, 3]],
        entries: vec![(0, 0, vec![0]), (2, 0x8000, vec![0]), (2, 0, vec![0]), (0, 0xa000, vec![0])],
    };
    let zeros = vec![0; usize::from(all) + 8];
    let join = ligature(&whole, &[0, LAST], &zeros, &[1, 1], all);
    let subtables = vec![(2, 1, join), (4, 1, lookup(6, &[(1, 0xffff)], 2, all))];
    let head = morx(&[Chain { default: 1, features: vec![], subtables }]);
    let word: Vec<u8> = [1].into_iter().chain([0; 14]).chain([2; 14]).chain([3]).collect();
    add("head", 0, &word, letters(all).table(b"morx", head).build());
    out
}
