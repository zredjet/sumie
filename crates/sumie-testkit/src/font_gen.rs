//! 小さな書体の組み立て器（M5 の単位 N）。試験とファズの種が、要る表だけを持つ sfnt・TTC を組み立てる。書体の表の形は
//! OpenType の仕様から書く（ほかの書体からは写さない）。
//!
//! - [`Be`]：大きい桁が先のバイト列の書き手。位置をあとから埋められる
//! - [`FontBuilder`]：基本の表（`head`・`maxp`・`hhea`・`hmtx`）を持つ書体。ほかの表は [`FontBuilder::table`] で足す（単位ごとの表の
//!   組み立ては、使う単位がこのファイルの終わりに足す）
//! - [`collection`]：TTC
//! - [`var_store`]・[`hvar`]・[`mvar`]・[`gdef_with_store`]：可変の差分の置き場と、それを指すだけの表
//!
//! 検査和と `head` の `checkSumAdjustment` は正しく入れる（ほかの道具でも読めるように）。

/// 大きい桁が先のバイト列の書き手。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Be(pub Vec<u8>);

impl Be {
    pub fn new() -> Be {
        Be::default()
    }

    pub fn bytes(mut self, b: &[u8]) -> Be {
        self.0.extend_from_slice(b);
        self
    }

    pub fn u8(self, v: u8) -> Be {
        self.bytes(&[v])
    }

    pub fn i8(self, v: i8) -> Be {
        self.bytes(&v.to_be_bytes())
    }

    pub fn u16(self, v: u16) -> Be {
        self.bytes(&v.to_be_bytes())
    }

    pub fn i16(self, v: i16) -> Be {
        self.bytes(&v.to_be_bytes())
    }

    pub fn u32(self, v: u32) -> Be {
        self.bytes(&v.to_be_bytes())
    }

    pub fn i32(self, v: i32) -> Be {
        self.bytes(&v.to_be_bytes())
    }

    /// `n` バイトの 0。
    pub fn zeros(mut self, n: usize) -> Be {
        self.0.resize(self.0.len() + n, 0);
        self
    }

    /// 長さを 4 の倍数にする。
    pub fn pad4(self) -> Be {
        let n = self.0.len().next_multiple_of(4) - self.0.len();
        self.zeros(n)
    }

    /// 書いた長さ（次に書く位置）。
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 前に空けておいた `at` の 2 バイト・4 バイトを埋める（位置を書くのに使う）。
    pub fn put_u16(&mut self, at: usize, v: u16) {
        self.0[at..at + 2].copy_from_slice(&v.to_be_bytes());
    }

    pub fn put_u32(&mut self, at: usize, v: u32) {
        self.0[at..at + 4].copy_from_slice(&v.to_be_bytes());
    }
}

/// 書体の組み立て。
#[derive(Debug, Clone)]
pub struct FontBuilder {
    version: [u8; 4],
    /// 名前の順
    tables: Vec<([u8; 4], Vec<u8>)>,
}

impl FontBuilder {
    /// 1 em が `upem` 単位で、字形ごとの（送り, 左の余白）が `metrics` の書体。
    pub fn new(upem: u16, metrics: &[(u16, i16)]) -> FontBuilder {
        FontBuilder::with_long_metrics(upem, metrics, metrics.len())
    }

    /// `hmtx` の組を前の `long` 個だけにした書体（後ろの字形は左の余白だけを持ち、送りは `long` 個目と同じになる）。
    pub fn with_long_metrics(upem: u16, metrics: &[(u16, i16)], long: usize) -> FontBuilder {
        let glyphs = u16::try_from(metrics.len()).expect("字形は 65,535 まで");
        let head = Be::new()
            .u32(0x0001_0000)
            .u32(0x0001_0000) // fontRevision
            .u32(0) // checkSumAdjustment（build で入れる）
            .u32(0x5f0f_3cf5)
            .u16(0) // flags
            .u16(upem)
            .zeros(16) // created・modified
            .i16(0)
            .i16(0)
            .i16(i16::try_from(upem).unwrap_or(i16::MAX))
            .i16(i16::try_from(upem).unwrap_or(i16::MAX))
            .u16(0) // macStyle
            .u16(8) // lowestRecPPEM
            .i16(2)
            .i16(0) // indexToLocFormat
            .i16(0);
        let maxp = Be::new().u32(0x0001_0000).u16(glyphs).zeros(26);
        let widest = metrics.iter().map(|m| m.0).max().unwrap_or(0);
        let hhea = Be::new()
            .u32(0x0001_0000)
            .i16(i16::try_from(u32::from(upem) * 4 / 5).unwrap_or(i16::MAX))
            .i16(-i16::try_from(upem / 5).unwrap_or(i16::MAX))
            .i16(0)
            .u16(widest)
            .zeros(22)
            .u16(u16::try_from(long).expect("組は 65,535 まで"));
        let mut hmtx = Be::new();
        for (k, &(advance, bearing)) in metrics.iter().enumerate() {
            if k < long {
                hmtx = hmtx.u16(advance);
            }
            hmtx = hmtx.i16(bearing);
        }
        FontBuilder { version: [0, 1, 0, 0], tables: Vec::new() }
            .table(b"head", head.0)
            .table(b"maxp", maxp.0)
            .table(b"hhea", hhea.0)
            .table(b"hmtx", hmtx.0)
    }

    /// 頭の 4 バイト（既定は TrueType の `00 01 00 00`。CFF の輪郭の書体は `OTTO`）。
    pub fn version(mut self, v: &[u8; 4]) -> FontBuilder {
        self.version = *v;
        self
    }

    /// 表を足す（同じ名前があれば置き換える）。
    pub fn table(mut self, tag: &[u8; 4], data: Vec<u8>) -> FontBuilder {
        match self.tables.binary_search_by_key(tag, |t| t.0) {
            Ok(i) => self.tables[i].1 = data,
            Err(i) => self.tables.insert(i, (*tag, data)),
        }
        self
    }

    /// 表を外す。
    pub fn without(mut self, tag: &[u8; 4]) -> FontBuilder {
        self.tables.retain(|t| &t.0 != tag);
        self
    }

    /// 1 書体のファイル。
    pub fn build(&self) -> Vec<u8> {
        let mut out = Be::new();
        let head = self.write(&mut out);
        if let Some(at) = head {
            let sum = checksum(&out.0);
            out.put_u32(at + 8, 0xb1b0_afba_u32.wrapping_sub(sum));
        }
        out.0
    }

    /// `out` の終わりに表の一覧と表を書く（位置はファイルの頭から）。`head` の位置を返す。
    fn write(&self, out: &mut Be) -> Option<usize> {
        let n = self.tables.len();
        let log = n.max(1).ilog2();
        let range = 16u16 << log;
        let mut b = core::mem::take(out)
            .bytes(&self.version)
            .u16(u16::try_from(n).expect("表の数"))
            .u16(range)
            .u16(u16::try_from(log).expect("小さい"))
            .u16(u16::try_from(n).expect("表の数") * 16 - range.min(u16::try_from(n).expect("表の数") * 16));
        let dir = b.len();
        b = b.zeros(n * 16);
        let mut head = None;
        for (k, (tag, data)) in self.tables.iter().enumerate() {
            let at = b.len();
            if tag == b"head" {
                head = Some(at);
            }
            b = b.bytes(data).pad4();
            let row = dir + k * 16;
            b.0[row..row + 4].copy_from_slice(tag);
            let sum = checksum(&b.0[at..]);
            b.put_u32(row + 4, sum);
            b.put_u32(row + 8, u32::try_from(at).expect("4 GiB まで"));
            b.put_u32(row + 12, u32::try_from(data.len()).expect("4 GiB まで"));
        }
        *out = b;
        head
    }
}

/// 検査和（4 バイトごとの和。長さは 4 の倍数）。
fn checksum(d: &[u8]) -> u32 {
    d.chunks(4).fold(0u32, |s, c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        s.wrapping_add(u32::from_be_bytes(w))
    })
}

/// 書体を並べた TTC（版 1.0。表は共有しない）。
pub fn collection(fonts: &[FontBuilder]) -> Vec<u8> {
    let mut b =
        Be::new().bytes(b"ttcf").u16(1).u16(0).u32(u32::try_from(fonts.len()).expect("数")).zeros(fonts.len() * 4);
    for (k, f) in fonts.iter().enumerate() {
        let at = u32::try_from(b.len()).expect("4 GiB まで");
        b.put_u32(12 + k * 4, at);
        f.write(&mut b);
    }
    b.0
}

/// 可変の差分の表 1 つ（[`var_store`] に渡す）。
#[derive(Debug, Clone, Default)]
pub struct VarData {
    /// 使う領域の番号
    pub regions: Vec<u16>,
    /// 大きい方で書く列の数
    pub words: u16,
    /// 4 バイトと 2 バイトで書くか（でなければ 2 バイトと 1 バイト）
    pub long: bool,
    /// 行ごとの差分（領域の数だけ）
    pub rows: Vec<Vec<i32>>,
}

/// 可変の差分の置き場（Item Variation Store）。`regions` は領域ごとに、軸ごとの（始まり, 頂点, 終わり。F2DOT14）。
pub fn var_store(axes: u16, regions: &[Vec<[i16; 3]>], data: &[VarData]) -> Vec<u8> {
    let count = |n: usize| u16::try_from(n).expect("数");
    let mut b = Be::new().u16(1).u32(0).u16(count(data.len())).zeros(data.len() * 4);
    let at = u32::try_from(b.len()).expect("位置");
    b.put_u32(2, at);
    b = b.u16(axes).u16(count(regions.len()));
    for r in regions {
        assert_eq!(r.len(), usize::from(axes), "領域の軸の数");
        for axis in r {
            b = b.i16(axis[0]).i16(axis[1]).i16(axis[2]);
        }
    }
    for (k, d) in data.iter().enumerate() {
        let at = u32::try_from(b.len()).expect("位置");
        b.put_u32(8 + k * 4, at);
        let words = d.words | if d.long { 0x8000 } else { 0 };
        b = b.u16(count(d.rows.len())).u16(words).u16(count(d.regions.len()));
        for &r in &d.regions {
            b = b.u16(r);
        }
        for row in &d.rows {
            assert_eq!(row.len(), d.regions.len(), "差分の数");
            for (c, &v) in row.iter().enumerate() {
                b = match (d.long, c < usize::from(d.words)) {
                    (true, true) => b.i32(v),
                    (true, false) | (false, true) => b.i16(i16::try_from(v).expect("i16")),
                    (false, false) => b.i8(i8::try_from(v).expect("i8")),
                };
            }
        }
    }
    b.0
}

/// 置き場を指すだけの `HVAR`（番号の写しはない：字形の番号がそのまま行の番号）。
pub fn hvar(store: &[u8]) -> Vec<u8> {
    Be::new().u16(1).u16(0).u32(20).u32(0).u32(0).u32(0).bytes(store).0
}

/// 置き場を指すだけの `MVAR`（値の記録はない）。
pub fn mvar(store: &[u8]) -> Vec<u8> {
    Be::new().u16(1).u16(0).u16(0).u16(8).u16(0).u16(12).bytes(store).0
}

/// 置き場を指すだけの `GDEF`（版 1.3）。
pub fn gdef_with_store(store: &[u8]) -> Vec<u8> {
    Be::new().u16(1).u16(3).u16(0).u16(0).u16(0).u16(0).u16(0).u32(18).bytes(store).0
}

/// ファズの対象 `font_sfnt` の種（名前と中身。`fuzz/seeds/font_sfnt/` にコミットしたものと同じ。`tests/mutate.rs` が照らす）。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    const D: i16 = 1 << 14;
    let basic = || FontBuilder::with_long_metrics(1000, &[(500, 10), (600, -20), (600, 30)], 2);
    // 2 軸・3 領域。2 バイトと 1 バイトの表と、4 バイトと 2 バイトの表
    let store = var_store(
        2,
        &[vec![[0, D, D], [0, 0, 0]], vec![[-D, -D, 0], [0, D / 2, D]], vec![[0, 0, 0], [0, D, D]]],
        &[
            VarData {
                regions: vec![0, 1, 2],
                words: 1,
                long: false,
                rows: vec![vec![300, -20, 7], vec![-300, 20, -7]],
            },
            VarData { regions: vec![2, 0], words: 1, long: true, rows: vec![vec![100_000, -30_000]] },
        ],
    );
    let variable =
        || basic().table(b"HVAR", hvar(&store)).table(b"MVAR", mvar(&store)).table(b"GDEF", gdef_with_store(&store));
    // 終わりの 8 バイトは、対象が可変の座標に使う
    let at = |mut file: Vec<u8>, coords: [i16; 4]| {
        for c in coords {
            file.extend_from_slice(&c.wrapping_mul(2).to_be_bytes());
        }
        file
    };
    // 表の数と長さの嘘：表の数を 65,535 に、GDEF の行を HVAR と同じ所に、HVAR の長さを 2³²−1 にする
    let mut lies = variable().build();
    let row = |f: &[u8], tag: &[u8; 4]| (0..8).map(|k| 12 + 16 * k).find(|&r| &f[r..r + 4] == tag).expect("ある表");
    let (gdef, hvar) = (row(&lies, b"GDEF"), row(&lies, b"HVAR"));
    lies[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
    lies.copy_within(hvar + 8..hvar + 16, gdef + 8);
    lies[hvar + 12..hvar + 16].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut count = collection(&[basic(), basic()]);
    count[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    vec![
        ("basic", basic().build()),
        ("otto", basic().version(b"OTTO").table(b"CFF ", vec![1, 0, 4, 1]).build()),
        ("variable", at(variable().build(), [D / 2, D / 2, 0, 0])),
        ("variable-negative", at(variable().build(), [-D, D / 4, 0, 0])),
        ("collection", collection(&[basic(), FontBuilder::new(0, &[(1, 1)]), variable(), basic().version(b"true")])),
        ("collection-count", count),
        ("lies", at(lies, [D, D, 0, 0])),
        ("no-hmtx", basic().without(b"hmtx").build()),
        ("empty-collection", collection(&[])),
    ]
}

// ---- 単位ごとの表の組み立て（M5。使う単位が、自分の見出しの下に足す）----

// F：cmap・name・OS/2・post・STAT・fvar

// G：glyf・loca・CFF

// O：GDEF・GSUB・GPOS・kern（OpenType の形）

// K：morx・kerx・ankr・kern（Apple の形）・trak

// V：avar・gvar・HVAR と MVAR の番号の写し

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_add_up() {
        let f = FontBuilder::new(1000, &[(500, 10), (600, -20)]).build();
        // ファイル全体の和は、checkSumAdjustment を入れると決まった値になる
        assert_eq!(checksum(&f), 0xb1b0_afba);
        assert_eq!(f.len() % 4, 0);
        assert_eq!((&f[..4], u16::from_be_bytes([f[4], f[5]])), (&[0u8, 1, 0, 0][..], 4));
        // 一覧は名前の順
        assert_eq!(
            (&f[12..16], &f[28..32], &f[44..48], &f[60..64]),
            (&b"head"[..], &b"hhea"[..], &b"hmtx"[..], &b"maxp"[..])
        );
    }

    #[test]
    fn collection_points_at_each_face() {
        let a = FontBuilder::new(1000, &[(500, 0)]);
        let c = collection(&[a.clone(), a.version(b"OTTO")]);
        let at = |k: usize| u32::from_be_bytes(c[k..k + 4].try_into().unwrap()) as usize;
        assert_eq!((&c[..4], at(8)), (&b"ttcf"[..], 2));
        assert_eq!((&c[at(12)..at(12) + 4], &c[at(16)..at(16) + 4]), (&[0u8, 1, 0, 0][..], &b"OTTO"[..]));
    }
}
