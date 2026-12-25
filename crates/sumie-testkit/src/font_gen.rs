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

impl FontBuilder {
    /// 表の `at` バイト目から `b` を上書きする（表が短ければ伸ばす）。
    pub fn patch(mut self, tag: &[u8; 4], at: usize, b: &[u8]) -> FontBuilder {
        if let Some((_, data)) = self.tables.iter_mut().find(|t| &t.0 == tag) {
            if data.len() < at + b.len() {
                data.resize(at + b.len(), 0);
            }
            data[at..at + b.len()].copy_from_slice(b);
        }
        self
    }

    /// 中身のない輪郭の表（あることだけがわかる。どの字形も空）を足す。
    /// 1 em の単位の数だけを替える。
    pub fn with_upem(mut self, upem: u16) -> FontBuilder {
        if let Some((_, head)) = self.tables.iter_mut().find(|t| &t.0 == b"head") {
            head[18..20].copy_from_slice(&upem.to_be_bytes());
        }
        self
    }

    /// `OS/2` の小文字と大文字の高さを 0 にする。
    pub fn without_heights(mut self) -> FontBuilder {
        if let Some((_, os2)) = self.tables.iter_mut().find(|t| &t.0 == b"OS/2")
            && let Some(heights) = os2.get_mut(86..90)
        {
            heights.fill(0);
        }
        self
    }

    pub fn with_empty_outlines(self) -> FontBuilder {
        self.table(b"glyf", vec![0; 4]).table(b"loca", vec![0; 4])
    }
}

/// `cmap`：副表を（platform, encoding, 中身）の並びで渡す。
pub fn cmap(tables: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let mut b = Be::new().u16(0).u16(u16::try_from(tables.len()).expect("数")).zeros(tables.len() * 8);
    for (k, (platform, encoding, data)) in tables.iter().enumerate() {
        let at = u32::try_from(b.len()).expect("位置");
        let row = 4 + k * 8;
        b.put_u16(row, *platform);
        b.put_u16(row + 2, *encoding);
        b.put_u32(row + 4, at);
        b = b.bytes(data);
    }
    b.0
}

/// `cmap` の形 0。
pub fn cmap0(glyphs: &[u8; 256]) -> Vec<u8> {
    Be::new().u16(0).u16(262).u16(0).bytes(glyphs).0
}

/// `cmap` の形 4 の区切り 1 つ：始めと終わりの字・差・字形の並び（空なら差だけ。idRangeOffset が 0）。
#[derive(Debug, Clone)]
pub struct Segment4 {
    pub first: u16,
    pub last: u16,
    pub delta: u16,
    pub glyphs: Vec<u16>,
}

impl Segment4 {
    pub fn new(first: u16, last: u16, delta: u16) -> Segment4 {
        Segment4 { first, last, delta, glyphs: Vec::new() }
    }

    pub fn with_glyphs(first: u16, last: u16, delta: u16, glyphs: &[u16]) -> Segment4 {
        Segment4 { first, last, delta, glyphs: glyphs.to_vec() }
    }
}

/// `cmap` の形 4（渡したとおりに並べる。終わりの U+FFFF の区切りも渡す）。
pub fn cmap4(segments: &[Segment4]) -> Vec<u8> {
    let n = segments.len();
    let count = u16::try_from(n * 2).expect("区切りの数");
    let column = |b: Be, f: &dyn Fn(&Segment4) -> u16| segments.iter().fold(b, |b, s| b.u16(f(s)));
    let mut b = Be::new().u16(4).u16(0).u16(0).u16(count).zeros(6);
    b = column(b, &|s| s.last).u16(0);
    b = column(b, &|s| s.first);
    b = column(b, &|s| s.delta);
    let places = b.len();
    b = b.zeros(n * 2);
    for (k, s) in segments.iter().enumerate() {
        if !s.glyphs.is_empty() {
            let at = places + k * 2;
            let offset = u16::try_from(b.len() - at).expect("字形の並びの位置");
            b.put_u16(at, offset);
            b = s.glyphs.iter().fold(b, |b, &g| b.u16(g));
        }
    }
    // 長さは 16 ビットに入る分だけ正しく書く
    let len = u16::try_from(b.len()).unwrap_or(u16::MAX);
    b.put_u16(2, len);
    b.0
}

/// `cmap` の形 6。
pub fn cmap6(first: u16, glyphs: &[u16]) -> Vec<u8> {
    let n = u16::try_from(glyphs.len()).expect("数");
    glyphs.iter().fold(Be::new().u16(6).u16(10 + n * 2).u16(0).u16(first).u16(n), |b, &g| b.u16(g)).0
}

/// `cmap` の形 12（続きの字形）か 13（同じ字形）。群は [始めの字, 終わりの字, 字形]。
pub fn cmap12(form: u16, groups: &[[u32; 3]]) -> Vec<u8> {
    let n = u32::try_from(groups.len()).expect("数");
    let head = Be::new().u16(form).u16(0).u32(16 + n * 12).u32(0).u32(n);
    groups.iter().fold(head, |b, g| b.u32(g[0]).u32(g[1]).u32(g[2])).0
}

/// 異体字セレクタ 1 つの組。
#[derive(Debug, Clone, Default)]
pub struct Selector {
    pub selector: u32,
    /// ふつうの字形と同じ字の並び（始めの字と、その後ろの数）
    pub defaults: Vec<(u32, u8)>,
    /// 字と字形
    pub glyphs: Vec<(u32, u16)>,
}

/// `cmap` の形 14。
pub fn cmap14(selectors: &[Selector]) -> Vec<u8> {
    let u24 = |b: Be, v: u32| b.bytes(&v.to_be_bytes()[1..]);
    let n = selectors.len();
    let mut b = Be::new().u16(14).u32(0).u32(u32::try_from(n).expect("数"));
    for s in selectors {
        b = u24(b, s.selector).zeros(8);
    }
    for (k, s) in selectors.iter().enumerate() {
        let row = 10 + k * 11;
        if !s.defaults.is_empty() {
            let at = u32::try_from(b.len()).expect("位置");
            b.put_u32(row + 3, at);
            b = b.u32(u32::try_from(s.defaults.len()).expect("数"));
            b = s.defaults.iter().fold(b, |b, &(c, more)| u24(b, c).u8(more));
        }
        if !s.glyphs.is_empty() {
            let at = u32::try_from(b.len()).expect("位置");
            b.put_u32(row + 7, at);
            b = b.u32(u32::try_from(s.glyphs.len()).expect("数"));
            b = s.glyphs.iter().fold(b, |b, &(c, g)| u24(b, c).u16(g));
        }
    }
    let len = u32::try_from(b.len()).expect("長さ");
    b.put_u32(2, len);
    b.0
}

/// UTF-16（大きい桁が先）。
pub fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// `name` の記録 1 つ：platform・encoding・言語・ID・文字のバイト列。
pub type NameRecord = (u16, u16, u16, u16, Vec<u8>);

/// 英語の Windows の名前。
pub fn english(id: u16, s: &str) -> NameRecord {
    (3, 1, 0x409, id, utf16(s))
}

/// `name`（形 0）。
pub fn name(records: &[NameRecord]) -> Vec<u8> {
    let n = u16::try_from(records.len()).expect("数");
    let mut b = Be::new().u16(0).u16(n).u16(6 + n * 12);
    let mut at = 0u16;
    for (platform, encoding, language, id, s) in records {
        let len = u16::try_from(s.len()).expect("名前の長さ");
        b = b.u16(*platform).u16(*encoding).u16(*language).u16(*id).u16(len).u16(at);
        at += len;
    }
    records.iter().fold(b, |b, r| b.bytes(&r.4)).0
}

/// `OS/2` に書く値。
#[derive(Debug, Clone, Copy)]
pub struct Os2 {
    pub version: u16,
    pub weight: u16,
    pub width: u16,
    pub selection: u16,
    pub typo: (i16, i16),
    pub win: (u16, u16),
    pub x_height: i16,
    pub cap_height: i16,
}

impl Default for Os2 {
    fn default() -> Os2 {
        Os2 {
            version: 4,
            weight: 400,
            width: 5,
            selection: 0x40,
            typo: (750, -250),
            win: (900, 300),
            x_height: 0,
            cap_height: 0,
        }
    }
}

/// `OS/2`（版 1 までは、x の高さと大文字の高さの欄がない）。
pub fn os2(v: &Os2) -> Vec<u8> {
    let b = Be::new().u16(v.version).i16(0).u16(v.weight).u16(v.width).zeros(54).u16(v.selection).zeros(4);
    let b = b.i16(v.typo.0).i16(v.typo.1).i16(0).u16(v.win.0).u16(v.win.1).zeros(8);
    if v.version < 2 { b.0 } else { b.i16(v.x_height).i16(v.cap_height).zeros(6).0 }
}

/// `post`（形 3。`angle` は 16.16 の度）。
pub fn post(angle: i32) -> Vec<u8> {
    Be::new().u32(0x0003_0000).i32(angle).zeros(24).0
}

/// `fvar`：軸の（名前, [最小, 既定, 最大]）と、名前つきの実体の（名前の番号, 軸ごとの値）。値は 16.16。
pub fn fvar(axes: &[([u8; 4], [i32; 3])], instances: &[(u16, Vec<i32>)]) -> Vec<u8> {
    let count = |n: usize| u16::try_from(n).expect("数");
    let mut b = Be::new().u16(1).u16(0).u16(16).u16(2).u16(count(axes.len())).u16(20);
    b = b.u16(count(instances.len())).u16(count(axes.len() * 4 + 4));
    for (tag, [min, default, max]) in axes {
        b = b.bytes(tag).i32(*min).i32(*default).i32(*max).u16(0).u16(256);
    }
    for (name, coords) in instances {
        assert_eq!(coords.len(), axes.len(), "軸の数");
        b = coords.iter().fold(b.u16(*name).u16(0), |b, &v| b.i32(v));
    }
    b.0
}

/// 中身のない `STAT`（版 1.2。軸も値もない）。
pub fn stat() -> Vec<u8> {
    Be::new().u16(1).u16(2).u16(8).u16(0).u32(0).u16(0).u32(0).u16(2).0
}

/// `sbix`：大きさの組ごとに、絵のある字形の番号の並び（絵の中身は 8 バイトの 0）。
pub fn sbix(glyphs: u16, strikes: &[Vec<u16>]) -> Vec<u8> {
    let mut b = Be::new().u16(1).u16(1).u32(u32::try_from(strikes.len()).expect("数")).zeros(strikes.len() * 4);
    for (k, pictures) in strikes.iter().enumerate() {
        let at = u32::try_from(b.len()).expect("位置");
        b.put_u32(8 + k * 4, at);
        b = b.u16(20 + u16::try_from(k).expect("数")).u16(72);
        let first = 4 + (u32::from(glyphs) + 1) * 4;
        let mut next = first;
        b = b.u32(next);
        for g in 0..glyphs {
            next += if pictures.contains(&g) { 8 } else { 0 };
            b = b.u32(next);
        }
        b = b.zeros(usize::try_from(next - first).expect("長さ"));
    }
    b.0
}

/// 形 4 の区切り `n` 個が、どれも U+0000〜FFFF を持つと言う `cmap`（1 字ずつ引く数が n × 65,536 と言う。引く字形の並びは 1 つ）。
pub fn cmap4_bomb(n: u16) -> Vec<u8> {
    // どの区切りの位置も、表の頭からの同じ所（並びの始まり）を指させるので、後ろの区切りほど小さい
    let mut b = Be::new().u16(4).u16(u16::MAX).u16(0).u16(n * 2).zeros(6);
    b = (0..n).fold(b, |b, _| b.u16(u16::MAX)).u16(0);
    b = b.zeros(usize::from(n) * 4);
    b = (0..n).fold(b, |b, k| b.u16((n - k) * 2));
    for g in 0..=u16::MAX {
        b = b.u16(1 + g % 2);
    }
    cmap(&[(3, 1, b.0)])
}

/// 名前・太さ・傾き・可変の軸・持つ字のある書体（`font_set` の種と試験）。
pub fn named_font(family: &str, style: &str, weight: u16) -> FontBuilder {
    let postscript = format!("{}-{style}", family.replace(' ', ""));
    FontBuilder::new(1000, &[(500, 0), (600, 10), (620, 0), (300, 0)])
        .with_empty_outlines()
        .table(b"cmap", cmap(&[(3, 1, cmap4(&[Segment4::new(0x41, 0x43, 0xffc0), Segment4::new(0xffff, 0xffff, 1)]))]))
        .table(b"name", name(&[english(1, family), english(2, style), english(6, &postscript)]))
        .table(b"OS/2", os2(&Os2 { weight, x_height: 500, cap_height: 700, ..Os2::default() }))
        .table(b"post", post(0))
}

/// 同じ `cmap` を指す 2 書体の TTC（2 つ目の一覧の `cmap` の行を、1 つ目と同じ所に直したもの）。
pub fn shared_cmap(first: &FontBuilder, second: &FontBuilder) -> Vec<u8> {
    let mut c = collection(&[first.clone(), second.clone()]);
    let at = |c: &[u8], k: usize| u32::from_be_bytes(c[k..k + 4].try_into().expect("4 バイト")) as usize;
    let row = |c: &[u8], dir: usize| {
        (0..32).map(|k| dir + 12 + 16 * k).find(|&r| &c[r..r + 4] == b"cmap").expect("cmap の行")
    };
    let (a, b) = (row(&c, at(&c, 12)), row(&c, at(&c, 16)));
    c.copy_within(a + 8..a + 16, b + 8);
    c
}

/// ファズの対象 `font_set` の種。
pub fn set_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let plain = || named_font("Test Sans", "Regular", 400);
    let typographic = plain().table(
        b"name",
        name(&[
            (0, 3, 0, 16, utf16("テスト 😀")),
            english(16, "Test Sans"),
            english(1, "Test Sans Black"),
            (1, 0, 0, 1, b"Test Sans Bl\x8ack".to_vec()),
            (1, 0, 0, 6, b"TestSans-Black".to_vec()),
            english(17, "Bold Oblique"),
            english(4, "Test Sans Black Oblique"),
            (3, 1, 0x411, 1, vec![0xd8, 0, 0, 0x41]),
        ]),
    );
    let one = 1 << 16;
    let variable = plain()
        .table(
            b"fvar",
            fvar(
                &[
                    (*b"wght", [100 * one, 400 * one, 900 * one]),
                    (*b"opsz", [8 * one, 12 * one, 144 * one]),
                    (*b"slnt", [one, 0, 0]),
                ],
                &[(256, vec![100 * one, 12 * one, 0]), (257, vec![900 * one, 12 * one, 0])],
            ),
        )
        .table(b"STAT", stat());
    let shared = shared_cmap(&plain(), &named_font("Test Sans", "Bold", 700));
    // 同じ 60,000 バイトの文字を 5,000 回指す家の名前
    let long = {
        let mut n = Be::new().u16(0).u16(5000).u16(6 + 5000 * 12);
        for _ in 0..5000 {
            n = n.u16(3).u16(1).u16(0x409).u16(1).u16(60_000).u16(0);
        }
        plain().table(b"name", n.zeros(60_000).0)
    };
    let nested = {
        let faces = [plain(), long.clone(), named_font("Test Sans", "Italic", 400)];
        collection(&faces)
    };
    let every = cmap(&[(3, 10, cmap12(12, &[[0, 0x10_ffff, 1]]))]);
    // 名前を 2 つ読んだあとで、長すぎる名前で飛ばす書体（足しかけた名前を戻す）
    let half = {
        let bad = [english(1, "Half"), english(6, "Half-Regular"), (1, 0, 0, 1, vec![b'x'; 1100])];
        collection(&[plain(), plain().table(b"name", name(&bad)), named_font("Test Sans", "Italic", 400)])
    };
    // 印を決める様式の名前は、英語の最初の 1 つ（ほかの言語と、2 つ目からは見ない）
    let styles = [
        english(1, "Test Sans"),
        (3, 1, 0x411, 17, utf16("Italic")),
        english(2, "Extra Black"),
        english(2, "Regular"),
        (1, 0, 0, 2, b"Heavy Oblique".to_vec()),
    ];
    // ID 17 と ID 2 で印が違う。英語の家の名前より先に、ほかの言語の名前がある
    let both = [
        english(2, "Regular"),
        english(17, "Semi Bold Inclined"),
        (3, 1, 0x411, 1, utf16("テスト")),
        english(1, "Test Sans"),
    ];
    // 古い Mac の文字コードの名前：読むもの（繁体・簡体）と、バイト列か符号化の違うもの
    let old = [
        (1, 0, 0, 1, b"Test Sans".to_vec()),
        (1, 2, 19, 1, b"\xc4\xd7\xb6\xc2 Pro".to_vec()),
        (1, 2, 19, 6, b"\xc4\xd7\xb6\xc2 Pro2".to_vec()),
        (1, 3, 33, 1, b"\xbb\xaa\xce\xc4\xcb\xce\xcc\xe5".to_vec()),
        (1, 25, 33, 16, b"\xbb\xaa\xce\xc4\xcb\xce\xcc\xe5".to_vec()),
        (1, 25, 33, 1, b"\xbb\xaa\xce\xc4\xba\xda\xcc\xe5".to_vec()),
    ];
    vec![
        ("plain", plain().build()),
        ("typographic", typographic.build()),
        ("old-mac-names", plain().table(b"name", name(&old)).build()),
        ("style-names", plain().table(b"name", name(&styles)).build()),
        ("style-both", plain().table(b"name", name(&both)).build()),
        ("style-regular-wide", named_font("Test Sans", "Regular Wide", 400).build()),
        ("variable", variable.build()),
        ("collection-shared", shared),
        ("collection-too-complex", nested),
        ("collection-half-read", half),
        ("sbix", plain().table(b"sbix", sbix(4, &[vec![2], vec![], vec![3]])).build()),
        // 全部の字を、組が 1 つもない絵の表と照らす
        ("sbix-no-strikes", plain().table(b"cmap", every).table(b"sbix", sbix(4, &[])).build()),
        ("no-outlines", plain().without(b"glyf").build()),
        ("no-names", plain().without(b"name").without(b"OS/2").without(b"cmap").build()),
    ]
}

/// ファズの対象 `font_cmap` の種。
pub fn cmap_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let font = |c: Vec<u8>| FontBuilder::new(1000, &[(500, 0); 40]).with_empty_outlines().table(b"cmap", c).build();
    let mut bytes = [0u8; 256];
    for (k, b) in bytes.iter_mut().enumerate() {
        *b = (k % 41) as u8;
    }
    let four = cmap4(&[
        Segment4::with_glyphs(0x20, 0x24, 1, &[3, 0, 5, 38, 39]),
        Segment4::new(0x41, 0x5a, 0u16.wrapping_sub(0x40)),
        // 重なる区切り・始めが終わりより後ろの区切り
        Segment4::new(0x50, 0x60, 0u16.wrapping_sub(0x4a)),
        Segment4::new(0x70, 0x65, 0),
        // 65,536 で折り返す差
        Segment4::new(0x100, 0x140, 0xfef0),
        Segment4::new(0xd700, 0xe010, 0u16.wrapping_sub(0xd6f0)),
        Segment4::with_glyphs(0xffff, 0xffff, 1, &[]),
    ]);
    let variants = cmap14(&[
        Selector { selector: 0xfe00, defaults: vec![(0x41, 3)], glyphs: vec![(0x46, 7), (0x5b, 99)] },
        Selector { selector: 0xe0100, defaults: vec![], glyphs: vec![(0x4e00, 9)] },
    ]);
    let mut huge = cmap12(12, &[[0x41, 0x5a, 1]]);
    huge[12..16].copy_from_slice(&u32::MAX.to_be_bytes());
    vec![
        ("form-0-mac", font(cmap(&[(1, 0, cmap0(&bytes))]))),
        ("form-4-14", font(cmap(&[(0, 5, variants), (3, 1, four)]))),
        ("form-6", font(cmap(&[(0, 3, cmap6(0xfffa, &[1, 2, 0, 4, 5, 6, 7, 40]))]))),
        (
            "form-12",
            font(cmap(&[
                (3, 1, cmap6(0x41, &[1])),
                (
                    3,
                    10,
                    cmap12(
                        12,
                        &[[0x20, 0x3f, 0], [0x30, 0x50, 3], [0x1_f600, 0x1_f640, 20], [0x10_fff0, 0x11_0010, 1]],
                    ),
                ),
            ])),
        ),
        ("form-12-count", font(cmap(&[(3, 10, huge)]))),
        ("form-13", font(cmap(&[(0, 4, cmap12(13, &[[0, 0x10_ffff, 4]]))]))),
        (
            "symbol",
            font(cmap(&[
                (0, 3, cmap4(&[Segment4::new(0x61, 0x63, 0u16.wrapping_sub(0x60)), Segment4::new(0xffff, 0xffff, 1)])),
                (
                    3,
                    0,
                    cmap4(&[
                        Segment4::new(0xf020, 0xf040, 0u16.wrapping_sub(0xf018)),
                        // U+F0FF まで（U+0100 は引けない）
                        Segment4::new(0xf0fe, 0xf102, 0u16.wrapping_sub(0xf0e0)),
                        Segment4::new(0xffff, 0xffff, 1),
                    ]),
                ),
            ])),
        ),
        ("overlapping", font(cmap4_bomb(6))),
        // 同じ cmap でも、2 つ目の書体だけに絵の表がある・輪郭がない
        ("shared-sbix", {
            let plain = named_font("Test Sans", "Regular", 400);
            shared_cmap(&plain, &plain.clone().table(b"sbix", sbix(4, &[vec![2]])))
        }),
        ("shared-no-outlines", {
            let plain = named_font("Test Sans", "Regular", 400);
            shared_cmap(&plain, &plain.clone().without(b"glyf"))
        }),
        ("shared-fewer-glyphs", {
            // 同じ cmap でも、字形の数の少ない書体は持つ字が減る
            let small = FontBuilder::new(1000, &[(500, 0); 3]).with_empty_outlines().table(b"cmap", vec![]);
            let table = cmap(&[(3, 1, cmap6(0x41, &[1, 2, 3, 4, 5]))]);
            shared_cmap(&FontBuilder::new(1000, &[(500, 0); 40]).with_empty_outlines().table(b"cmap", table), &small)
        }),
        ("descending", font(cmap(&[(3, 10, cmap12(12, &[[0x41, 0x42, 1], [0x61, 0x62, 3], [0x51, 0x52, 5]]))]))),
    ]
}

/// 索引を作る手間を使い切ろうとする TTC（道ごとに 1 つ。`faces` 書体を並べる。書体ごとに別の位置の表なので共有しない）。中止の試験と、`check-fonts --hostile` の時間の測りが使う。
pub fn hostile_fonts(faces: usize) -> Vec<(&'static str, Vec<u8>)> {
    let base = || named_font("Bomb", "Regular", 400);
    let wide = |glyphs: u16| FontBuilder::new(1000, &vec![(1, 0); usize::from(glyphs)]).with_empty_outlines();
    let all = |f: FontBuilder| collection(&vec![f; faces]);
    // 字形 1〜65,534 を、全部の字に折り返して割り当てる
    let every: Vec<[u32; 3]> = (0..17).map(|k| [k * 65_534, (k * 65_534 + 65_533).min(0x10_ffff), 1]).collect();
    let every = || cmap(&[(3, 10, cmap12(12, &every))]);
    let groups: Vec<_> = (0..130_000u32).map(|k| [k * 2, k * 2, 1]).collect();
    // 0xAA（™）は UTF-8 で 3 バイト：表の長さのわりに、書く文字と見る文字がいちばん多い
    let mac = |id: u16, n: usize, len: usize| {
        let text = |k: usize| [&vec![0xaa; len][..], format!("{k:04}").as_bytes()].concat();
        name(&(0..n).map(|k| (1, 0, 0, id, text(k))).collect::<Vec<_>>())
    };
    // 最後で組が崩れる英語の様式の名前：読めた名前が 1 つもないので、どの記録も終わりまで読む
    let cut_style = || {
        let text = [[0x30, 0x42].repeat(511), vec![0xd8, 0]].concat();
        name(&vec![(3, 1, 0x409, 2, text); 60])
    };
    vec![
        ("重なった区切り", all(base().table(b"cmap", cmap4_bomb(200)))),
        ("区切りの数", all(base().table(b"cmap", cmap(&[(3, 10, cmap12(12, &groups))])))),
        ("絵の組 0 個", all(wide(u16::MAX).table(b"cmap", every()).table(b"sbix", sbix(0, &[])))),
        ("絵の組 1 個", all(wide(u16::MAX).table(b"cmap", every()).table(b"sbix", sbix(0, &[vec![]])))),
        ("絵の組 200 個", all(wide(2000).table(b"cmap", every()).table(b"sbix", sbix(2000, &vec![vec![]; 200])))),
        ("長い名前", all(base().table(b"name", mac(1, 60, 990)))),
        ("短い名前", all(base().table(b"name", mac(1, 250, 0)))),
        ("様式の名前", all(base().table(b"name", mac(2, 1, 990)))),
        ("崩れた様式の名前", all(base().table(b"name", cut_style()))),
    ]
}

/// 書体の選び方の試しの組（ファズの対象 `font_select` と、種つきの試験）。
#[derive(Debug, Clone, Default)]
pub struct SelectCase {
    pub files: Vec<Vec<u8>>,
    /// いつもの代わりの並びと、言語ごとの 4 本（日本語・簡体・繁体・韓国語）
    pub fallback: Vec<&'static str>,
    pub languages: [Vec<&'static str>; 4],
    pub queries: Vec<SelectQuery>,
}

/// 選び方の問い 1 つ。
#[derive(Debug, Clone)]
pub struct SelectQuery {
    /// 名前と、引用符つきか
    pub families: Vec<(&'static str, bool)>,
    pub weight: f64,
    pub stretch: f64,
    /// 傾き（なし・斜体・角度）
    pub slope: SelectSlope,
    pub language: &'static str,
    pub text: Vec<char>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SelectSlope {
    Normal,
    Italic,
    Oblique(f64),
}

/// 書体の持つ字の候補（[`select_case`] が、書体ごとにこの中から選ぶ）。
const SELECT_CHARS: [char; 28] = [
    'A',
    'e',
    '\u{e9}',
    '\u{301}',
    '\u{323}',
    '\u{1eb9}',
    '\u{1ec7}',
    '\u{302}',
    '漢',
    'か',
    'が',
    '\u{3099}',
    '\u{e000}',
    '\u{f0001}',
    '\u{1f469}',
    '\u{200d}',
    '\u{1112}',
    '\u{1161}',
    '\u{11ab}',
    '\u{d55c}',
    '\u{c5}',
    '\u{20d7}',
    '\u{f900}',
    ' ',
    '-',
    '\u{1f1ef}',
    '\u{2010}',
    '\u{2003}',
];

/// 問いの文字の候補（まとまりごと）。
const SELECT_TEXT: [&str; 44] = [
    "A",
    "e",
    "\u{e9}",
    "e\u{301}",
    "\u{1ec7}",
    "e\u{323}\u{302}",
    "e\u{302}\u{323}",
    "\u{1eb9}\u{302}",
    "\u{ea}\u{323}",
    "漢",
    "漢\u{e0100}",
    "漢\u{fe00}",
    "漢\u{e0101}\u{301}",
    "漢\u{200d}\u{e0100}",
    "漢\u{34f}\u{fe00}",
    "\u{301}\u{301}",
    "A\u{fe0f}",
    "か\u{3099}",
    "が",
    "\u{e000}",
    "\u{f0001}",
    "\u{e000}\u{301}",
    "\u{1f469}\u{200d}\u{1f469}",
    "\u{1112}\u{1161}\u{11ab}",
    "\u{d55c}",
    "\u{212b}",
    "A\u{30a}",
    "A\u{20d7}",
    "\u{301}",
    "\u{ad}",
    "\u{200d}",
    "\n",
    "\u{2028}",
    "\u{2029}",
    "\r\n",
    "\u{f900}",
    " ",
    "\u{a0}",
    "\u{1f1ef}\u{1f1ef}",
    "\u{2001}",
    "\u{200a}\u{301}",
    "\u{205f}",
    "\u{2010}",
    "\u{2011}",
];

/// 家・太さまで入った家・PostScript の名前と、当たらない名前・総称。
const SELECT_NAMES: [&str; 24] = [
    "Alpha",
    "Beta",
    "gamma",
    "Alpha Medium",
    "Alpha  Medium",
    "ALPHA-ONE",
    "Alpha-Two",
    "Beta-Bold",
    "Impact",
    "Zapfino",
    "Seravek-Medium",
    "BrushScriptMT",
    "serif",
    "sans-serif",
    "system-ui",
    "BlinkMacSystemFont",
    "blinkmacsystemfont",
    "MONOSPACE",
    "Nowhere",
    "",
    " Beta ",
    "細明朝",
    "LastResort",
    "cursive",
];

/// 太さ（照合の段の境のまわり）。
const SELECT_WEIGHTS: [f64; 14] =
    [400.0, 400.0, 700.0, 1.0, 100.0, 300.0, 350.0, 450.0, 500.0, 500.5, 550.0, 599.0, 600.0, 900.0];

/// 入力のバイトを前から読む（尽きたら 0）。
struct Dice<'a>(&'a [u8]);

impl Dice<'_> {
    fn byte(&mut self) -> u8 {
        let (&b, rest) = self.0.split_first().unwrap_or((&0, &[]));
        self.0 = rest;
        b
    }

    /// `n` 未満の数。
    fn below(&mut self, n: usize) -> usize {
        usize::from(self.byte()) % n
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}

/// 選び方の試しの書体 1 つ。
fn select_face(d: &mut Dice<'_>) -> FontBuilder {
    let one = 1 << 16;
    let family = d.pick(&["Alpha", "Beta", "Alpha", "Gamma", "細明朝", "Alpha Medium"]);
    let style = d.pick(&["Regular", "Bold", "Italic", "Medium", "Black Oblique", "Condensed", "Semibold Italic"]);
    let ps = ["Alpha-One", "Alpha-Two", "Beta-Bold", "Impact", "Zapfino", "Seravek-Medium", "BrushScriptMT", "Beta"];
    let shape = d.byte();
    let mut names = vec![english(1, family), english(2, style), english(6, d.pick(&ps))];
    match shape & 7 {
        0 => names[0] = english(16, family),
        1 | 2 => names.extend([english(16, family), (3, 1, 0x409, 1, utf16("Alpha Medium"))]),
        3 => names.truncate(1),
        _ => {}
    }
    if shape & 7 == 1 || shape & 7 == 2 {
        names.remove(0);
    }
    // 字の候補ごとに 1 ビット
    const { assert!(SELECT_CHARS.len() <= 32) };
    let chars = u32::from_le_bytes([d.byte(), d.byte(), d.byte(), d.byte()]);
    let mut held: Vec<u32> =
        (0..).zip(SELECT_CHARS).filter(|(k, _)| chars >> k & 1 != 0).map(|(_, c)| c.into()).collect();
    held.sort_unstable();
    let groups: Vec<[u32; 3]> = held.iter().map(|&c| [c, c, 1]).collect();
    let mut tables = vec![(3, 10, cmap12(12, &groups))];
    match shape >> 3 & 7 {
        0 => tables = vec![(3, 10, cmap12(13, &[[0, 0x10_ffff, 1]]))],
        1 => tables
            .insert(0, (0, 5, cmap14(&[Selector { selector: 0xe0100, defaults: vec![(0x6f22, 0)], glyphs: vec![] }]))),
        2 => tables.insert(
            0,
            (
                0,
                5,
                cmap14(&[
                    Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0x6f22, 2)] },
                    Selector { selector: 0xe0101, defaults: vec![(0x6f22, 3)], glyphs: vec![] },
                ]),
            ),
        ),
        _ => {}
    }
    let weight = d.pick(&[400, 400, 400, 100, 300, 500, 600, 700, 900, 5]);
    let (width, flags) = (d.pick(&[5, 5, 5, 3, 7, 1]), d.pick(&[0x40, 0x40, 0x20, 0x01, 0x21, 0x200]));
    let mut f = FontBuilder::new(1000, &[(500, 0), (600, 10), (620, 0), (300, 0)])
        .table(b"cmap", cmap(&tables))
        .table(b"name", name(&names))
        .table(b"post", post(0));
    if shape >> 6 & 3 != 3 {
        f = f.with_empty_outlines();
    }
    // 絵の表（どの字の字形にも絵はないので、1 字ずつなら持つ）
    if shape >> 3 & 7 == 3 {
        f = f.table(b"sbix", sbix(4, &[vec![3]]));
    }
    if flags != 0x21 {
        f = f.table(b"OS/2", os2(&Os2 { weight, width, selection: flags, ..Os2::default() }));
    } else {
        f = f.patch(b"head", 44, &[0, 1]);
    }
    let axes: &[([u8; 4], [i32; 3])] = match d.below(12) {
        0 => &[(*b"wght", [100 * one, 400 * one, 900 * one])],
        1 => &[(*b"wght", [300 * one, 400 * one, 550 * one]), (*b"wdth", [50 * one, 100 * one, 200 * one])],
        2 => &[(*b"wght", [31457, one, 209_715]), (*b"wdth", [40631, one, 85197])],
        3 => &[(*b"slnt", [-10 * one, 0, 0])],
        4 => &[(*b"slnt", [0, 0, 10 * one]), (*b"wdth", [100 * one, 100 * one, 150 * one])],
        5 => &[(*b"ital", [0, 0, one])],
        6 => &[(*b"wght", [100 * one, 400 * one, 1001 * one])],
        // 1 に届かない（`italic` が使わない）
        7 => &[(*b"ital", [0, 0, one / 2])],
        _ => &[],
    };
    if axes.is_empty() { f } else { f.table(b"fvar", fvar(axes, &[])) }
}

/// `data` から、書体の集まり・代わりの並び・問いを作る（どんなバイト列でも作れる）。
pub fn select_case(data: &[u8]) -> SelectCase {
    let mut d = Dice(data);
    let mut case = SelectCase::default();
    for _ in 0..d.below(10) {
        case.files.push(select_face(&mut d).build());
    }
    let list = |d: &mut Dice<'_>| -> Vec<&'static str> { (0..d.below(4)).map(|_| d.pick(&SELECT_NAMES)).collect() };
    case.fallback = list(&mut d);
    for l in &mut case.languages {
        *l = list(&mut d);
    }
    for _ in 0..d.below(6) + 1 {
        // 半分は、前の問いの 1 か所だけを変える（覚えの鍵に入れ忘れた欄を見つけるため）
        let change = d.below(10);
        let mut q = case.queries.last().filter(|_| change < 5).cloned().unwrap_or_else(|| SelectQuery {
            families: vec![],
            weight: 400.0,
            stretch: 100.0,
            slope: SelectSlope::Normal,
            language: "",
            text: vec![],
        });
        let all = change >= 5 || case.queries.is_empty();
        if all || change == 0 {
            q.families = (0..d.below(5)).map(|_| (d.pick(&SELECT_NAMES), d.byte() & 1 != 0)).collect();
        }
        if all || change == 1 {
            q.weight = d.pick(&SELECT_WEIGHTS);
        }
        if all || change == 2 {
            q.stretch = d.pick(&[100.0, 100.0, 100.0, 50.0, 87.5, 125.0, 200.0, 0.0]);
        }
        if all || change == 3 {
            let (up, italic, oblique) = (SelectSlope::Normal, SelectSlope::Italic, SelectSlope::Oblique);
            q.slope = d.pick(&[up, up, italic, oblique(0.0), oblique(14.0), oblique(-14.0)]);
        }
        if all || change == 4 {
            q.language = d.pick(&["", "", "ja", "zh-Hant", "zh-CN", "ko", "en", "ja-Latn"]);
        }
        if all {
            q.text = (0..d.below(12) + 1).flat_map(|_| d.pick(&SELECT_TEXT).chars()).collect();
        }
        case.queries.push(q);
    }
    case
}

/// ファズの対象 `font_select` の種。
pub fn select_seeds() -> Vec<(String, Vec<u8>)> {
    let mut rng = crate::chacha::ChaCha::from_u64(0x5eed_0f20);
    (0..24).map(|k| (format!("case-{k:02}"), (0..60 + 14 * k).map(|_| rng.next_u32() as u8).collect())).collect()
}

// G：glyf・loca・CFF

pub mod glyph;
pub mod item;
pub mod join;
pub mod naive;
pub mod outline_seeds;
pub mod shape;

// O：GDEF・GSUB・GPOS・kern（OpenType の形）

pub mod ot;

// K：morx・kerx・ankr・kern（Apple の形）・trak

pub mod aat;

// V：avar・gvar・HVAR と MVAR の番号の写し

pub mod naive_var;
pub mod var;
pub mod var_mix;

// V1：縦書きの表

pub mod vert;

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
