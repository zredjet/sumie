//! 可変の表の組み立て（M5 の単位 V）：`avar`・`gvar`、`HVAR` の番号の写し、`MVAR` の記録と、ファズの対象 `font_var` の種
//! （`fuzz/seeds/font_var/` にコミットしたものと同じ。`tests/mutate_font_var.rs` が照らす）。

use super::glyph::{Part, Pt, SCALED_OFFSET, USE_MY_METRICS, composite, simple};
use super::naive_var::{Ask, Style};
use super::{Be, FontBuilder, VarData, collection, english, fvar, name, var_store};

/// F2DOT14 の 1。
pub const D: i16 = 1 << 14;

fn count(n: usize) -> u16 {
    u16::try_from(n).expect("数")
}

/// `avar`（版 1）：軸ごとの（元, 先。F2DOT14）の並び。
pub fn avar(maps: &[Vec<(i16, i16)>]) -> Vec<u8> {
    let head = Be::new().u16(1).u16(0).u16(0).u16(count(maps.len()));
    maps.iter().fold(head, |b, m| m.iter().fold(b.u16(count(m.len())), |b, p| b.i16(p.0).i16(p.1))).0
}

/// `gvar` の組 1 つ。
#[derive(Debug, Clone, Default)]
pub struct Tuple {
    /// 頂点（空なら、共有の頂点の `shared` 番）
    pub peak: Vec<i16>,
    pub shared: u16,
    /// 領域の始まりと終わり
    pub middle: Option<[Vec<i16>; 2]>,
    /// この組だけの点の番号（空の並びは、全部の点）。`None` なら、字形の共有の点
    pub points: Option<Vec<u16>>,
    /// 点ごとの差分（共有の点も自分の点もなければ、全部の点）
    pub deltas: Vec<(i16, i16)>,
}

impl Tuple {
    /// 全部の点を動かす組。
    pub fn all(peak: &[i16], deltas: &[(i16, i16)]) -> Tuple {
        Tuple { peak: peak.to_vec(), points: Some(Vec::new()), deltas: deltas.to_vec(), ..Tuple::default() }
    }

    /// 書いた点だけを動かす組。
    pub fn some(peak: &[i16], moves: &[(u16, i16, i16)]) -> Tuple {
        let points = Some(moves.iter().map(|m| m.0).collect());
        let deltas = moves.iter().map(|m| (m.1, m.2)).collect();
        Tuple { peak: peak.to_vec(), points, deltas, ..Tuple::default() }
    }

    pub fn between(mut self, start: &[i16], end: &[i16]) -> Tuple {
        self.middle = Some([start.to_vec(), end.to_vec()]);
        self
    }
}

/// 詰めた点の番号（空の並びは、全部の点の印）。
pub fn pack_points(points: &[u16]) -> Vec<u8> {
    let n = points.len();
    let mut b = if n < 128 { Be::new().u8(n as u8) } else { Be::new().u16(count(n) | 0x8000) };
    let steps: Vec<u16> = (0..n).map(|k| points[k] - if k == 0 { 0 } else { points[k - 1] }).collect();
    let mut k = 0;
    while k < n {
        let wide = steps[k] > 255;
        let run = steps[k..].iter().take(128).take_while(|s| (**s > 255) == wide).count();
        b = b.u8((run - 1) as u8 | if wide { 0x80 } else { 0 });
        b = steps[k..k + run].iter().fold(b, |b, &s| if wide { b.u16(s) } else { b.u8(s as u8) });
        k += run;
    }
    b.0
}

/// 詰めた差分（0 の並び・1 バイト・2 バイトを使い分ける）。
pub fn pack_deltas(deltas: &[i16]) -> Vec<u8> {
    let kind = |v: i16| match i8::try_from(v) {
        Ok(0) => 0x80u8,
        Ok(_) => 0,
        Err(_) => 0x40,
    };
    let mut b = Be::new();
    let mut k = 0;
    while k < deltas.len() {
        let own = kind(deltas[k]);
        let run = deltas[k..].iter().take(64).take_while(|v| kind(**v) == own).count();
        b = b.u8((run - 1) as u8 | own);
        b = deltas[k..k + run].iter().fold(b, |b, &v| match own {
            0x80 => b,
            0 => b.i8(v as i8),
            _ => b.i16(v),
        });
        k += run;
    }
    b.0
}

/// 字形 1 つの差分のデータ。`shared` は、組どうしで共有する点の番号（空の並びは、全部の点）。
pub fn glyph_variations(shared: Option<&[u16]>, tuples: &[Tuple]) -> Vec<u8> {
    packed_variations(shared, tuples, false)
}

/// [`glyph_variations`]。`joined` なら、横と縦の差分を 1 本の並びとして詰める（塊が境をまたぐ。仕様は 1 本の並びとして読むが、本物の
/// 書体は境で切り、skrifa と fontTools はまたぐ塊を読まない）。
pub fn packed_variations(shared: Option<&[u16]>, tuples: &[Tuple], joined: bool) -> Vec<u8> {
    let mut heads = Be::new();
    let mut body = shared.map_or_else(Vec::new, pack_points);
    for t in tuples {
        let mut data = t.points.as_deref().map_or_else(Vec::new, pack_points);
        let (x, y): (Vec<i16>, Vec<i16>) = t.deltas.iter().copied().unzip();
        if joined {
            data.extend(pack_deltas(&[x, y].concat()));
        } else {
            data.extend([pack_deltas(&x), pack_deltas(&y)].concat());
        }
        let flags = if t.peak.is_empty() { t.shared } else { 0x8000 }
            | if t.middle.is_some() { 0x4000 } else { 0 }
            | if t.points.is_some() { 0x2000 } else { 0 };
        heads = heads.u16(count(data.len())).u16(flags);
        heads = t.peak.iter().chain(t.middle.iter().flatten().flatten()).fold(heads, |b, &v| b.i16(v));
        body.extend(data);
    }
    let first = 4 + heads.len();
    let flag = if shared.is_some() { 0x8000 } else { 0 };
    Be::new().u16(count(tuples.len()) | flag).u16(count(first)).bytes(&heads.0).bytes(&body).0
}

/// `gvar`：共有の頂点と、字形ごとのデータ（空は差分なし）。`long` は 4 バイトの位置。
pub fn gvar(axes: u16, peaks: &[Vec<i16>], glyphs: &[Vec<u8>], long: bool) -> Vec<u8> {
    let mut b = Be::new().u16(1).u16(0).u16(axes).u16(count(peaks.len())).u32(0).u16(count(glyphs.len()));
    b = b.u16(u16::from(long)).u32(0);
    let mut at = 0u32;
    for k in 0..=glyphs.len() {
        b = if long { b.u32(at) } else { b.u16(u16::try_from(at / 2).expect("2 バイトの位置")) };
        at += glyphs.get(k).map_or(0, |g| u32::try_from(g.len().next_multiple_of(2)).expect("長さ"));
    }
    let shared = u32::try_from(b.len()).expect("位置");
    b.put_u32(8, shared);
    b = peaks.iter().flatten().fold(b, |b, &v| b.i16(v));
    let data = u32::try_from(b.len()).expect("位置");
    b.put_u32(16, data);
    glyphs.iter().fold(b, |b, g| b.bytes(g).zeros(g.len() % 2)).0
}

/// 差分の番号の写し：1 つの項の大きさ（1〜4 バイト）と、下の桁のビット数（1〜16）で詰める。
pub fn index_map(form: u8, size: u8, bits: u8, entries: &[(u32, u32)]) -> Vec<u8> {
    let b = Be::new().u8(form).u8((size - 1) << 4 | (bits - 1));
    let b = if form == 0 { b.u16(count(entries.len())) } else { b.u32(u32::try_from(entries.len()).expect("数")) };
    entries.iter().fold(b, |b, e| b.bytes(&(e.0 << bits | e.1).to_be_bytes()[4 - usize::from(size)..])).0
}

/// 送りの番号の写しを持つ `HVAR`。
pub fn hvar_mapped(store: &[u8], map: &[u8]) -> Vec<u8> {
    let at = u32::try_from(20 + store.len()).expect("位置");
    Be::new().u16(1).u16(0).u32(20).u32(at).u32(0).u32(0).bytes(store).bytes(map).0
}

/// 記録（名前・差分の番号。名前の順）を持つ `MVAR`。
pub fn mvar_records(store: &[u8], records: &[(&[u8; 4], u16, u16)]) -> Vec<u8> {
    let n = count(records.len());
    let b = Be::new().u16(1).u16(0).u16(0).u16(8).u16(n).u16(12 + 8 * n);
    records.iter().fold(b, |b, r| b.bytes(r.0).u16(r.1).u16(r.2)).bytes(store).0
}

/// 種の終わりの、書体の指定に使うバイト数。
pub const TAIL: usize = 20;

/// 書体の指定に使える軸の名前。
const TAGS: [[u8; 4]; 6] = [*b"wght", *b"wdth", *b"opsz", *b"ital", *b"slnt", *b"GRAD"];

/// 指定を、種の終わりのバイト列に書く（[`asks`] の 1 つ目がこれに戻る）。
pub fn tail_of(ask: &Ask) -> Vec<u8> {
    let (kind, angle) = match ask.style {
        Style::Normal => (0, 0.0),
        Style::Italic => (1, 0.0),
        Style::Oblique(a) => (2, a),
    };
    let sixteenth = |v: f64| (v * 16.0) as u16;
    let mut b = Be::new().u16((ask.weight * 64.0) as u16).u16(sixteenth(ask.stretch)).u8(kind).i8(angle as i8);
    b = b.u16(sixteenth(ask.size)).u8(u8::from(ask.optical) | u8::from(ask.substitute) << 1);
    b = b.u8(ask.settings.len() as u8);
    for k in 0..2 {
        let (tag, v) = ask.settings.get(k).copied().unwrap_or((TAGS[0], 0.0));
        let at = TAGS.iter().position(|t| *t == tag).expect("知っている軸");
        b = b.u8(at as u8).i32((v * 65_536.0) as i32);
    }
    b.0
}

/// 入力の終わりの [`TAIL`] バイトから作る、書体の指定の並び：書いてあるもの・太さと幅と傾きを変えたもの・太さと幅と傾きと、代わりの書体か
/// どうかを変えたもの・既定のもの。
pub fn asks(data: &[u8]) -> Vec<Ask> {
    let mut t = [0u8; TAIL];
    if let Some(end) = data.len().checked_sub(TAIL) {
        t.copy_from_slice(&data[end..]);
    }
    let word = |k: usize| f64::from(u16::from_be_bytes([t[k], t[k + 1]]));
    let style = match t[4] % 3 {
        0 => Style::Normal,
        1 => Style::Italic,
        _ => Style::Oblique(f64::from(t[5] as i8)),
    };
    let setting = |k: usize| {
        let at = 10 + 5 * k;
        let v = i32::from_be_bytes(t[at + 1..at + 5].try_into().expect("4 バイト"));
        (TAGS[usize::from(t[at]) % TAGS.len()], f64::from(v) / 65_536.0)
    };
    let settings = (0..usize::from(t[9] % 3)).map(setting).collect();
    let first = Ask {
        weight: word(0) / 64.0,
        stretch: word(2) / 16.0,
        style,
        size: word(6) / 16.0,
        optical: t[8] & 1 != 0,
        substitute: t[8] & 2 != 0,
        settings,
    };
    let heavier = Ask { weight: first.weight + 260.5, stretch: 87.5, style: Style::Italic, ..first.clone() };
    let lean = Ask {
        weight: 250.0,
        stretch: 140.0,
        style: Style::Oblique(-first.size),
        substitute: !first.substitute,
        ..first.clone()
    };
    vec![first, heavier, lean, Ask::default()]
}

const TRIANGLE: &[Pt] = &[(100, 0, true), (300, 0, true), (200, 250, true)];
const SQUARE: &[Pt] = &[(0, 0, true), (100, 0, true), (100, 100, true), (0, 100, true)];
/// 同じ x の点と、間の点を持つ輪郭（補いの場合分けに当たる）。
const COMB: &[Pt] = &[
    (0, 0, true),
    (50, 0, false),
    (100, 0, true),
    (100, 40, true),
    (100, 90, false),
    (60, 90, true),
    (30, 120, true),
    (0, 90, true),
];

/// 種の字形：空・三角・四角・くし・ずらした部品・点を合わせた部品・入れ子（部品の余白を使う印つき）・2 本の輪郭。
fn shapes() -> Vec<Vec<u8>> {
    let none = [0; 4];
    vec![
        vec![],
        simple(&[TRIANGLE]),
        simple(&[SQUARE]),
        simple(&[COMB]),
        composite(none, &[Part::at(1, 10, -20), Part::at(2, 300, 400).matrix(&[8192])]),
        composite(none, &[Part::at(2, 50, 60), Part::anchored(1, 2, 1).matrix(&[8192])]),
        composite(
            none,
            &[Part::at(4, 10, 0).matrix(&[8192, 4096, -2048, 16384]).flags(SCALED_OFFSET | USE_MY_METRICS)],
        ),
        simple(&[TRIANGLE, &[], COMB]),
    ]
}

/// 2 軸の、字形ごとの差分（[`shapes`] の順）。`joined` は [`packed_variations`] に渡す。
fn moves(joined: bool) -> Vec<Vec<u8>> {
    let glyph_variations = |shared: Option<&[u16]>, tuples: &[Tuple]| packed_variations(shared, tuples, joined);
    let (x, y) = ([D, 0], [0, D]);
    let phantom = [(0, 0), (40, 0), (0, 0), (0, 0)];
    let with = |own: &[(i16, i16)]| [own, &phantom].concat();
    vec![
        glyph_variations(None, &[Tuple::all(&x, &[(0, 0), (77, 0), (0, 0), (0, 0)])]),
        // 全部の点・左の余白も動く・共有の頂点
        glyph_variations(
            None,
            &[
                Tuple::all(&x, &[(-30, 0), (30, 0), (5, 300), (-12, 0), (60, 0), (0, 0), (0, 0)]),
                Tuple { shared: 1, points: Some(vec![]), deltas: with(&[(1, 2), (3, 4), (5, 6)]), ..Tuple::default() },
            ],
        ),
        // 一部の点（1 つだけ・2 つ・仮の点だけ）
        glyph_variations(
            None,
            &[
                Tuple::some(&x, &[(2, 25, -13)]),
                Tuple::some(&y, &[(0, -10, 5), (2, 200, 300), (5, 33, 0)]),
                Tuple::some(&[-D, 0], &[(5, -9, 0)]),
                Tuple::some(&[D, D], &[(1, 7, 7), (1, 6, 5), (3, -200, 1), (9, 100, 100)]),
            ],
        ),
        // 共有の点と、間の領域
        glyph_variations(
            Some(&[0, 2, 5, 7, 9]),
            &[
                Tuple {
                    peak: vec![D / 2, 0],
                    deltas: vec![(-7, 0), (90, 11), (31, 140), (0, 9), (55, 0)],
                    ..Tuple::default()
                }
                .between(&[0, 0], &[D, 0]),
                Tuple { shared: 0, deltas: vec![(0, 0); 5], ..Tuple::default() },
                Tuple::all(&[-D, D], &[(1, -1); 12]).between(&[-D, 0], &[0, D]),
            ],
        ),
        // 部品の位置と、複合の字形の原点（入れ子の内と外・点どうしの合わせのある字形）
        glyph_variations(
            None,
            &[Tuple::all(&x, &with(&[(13, 5), (-300, 256)])), Tuple::some(&y, &[(1, 9, 9), (2, -15, 3)])],
        ),
        glyph_variations(
            None,
            &[Tuple::all(&x, &with(&[(13, 5), (100, 100)])), Tuple::some(&[D, D], &[(2, 45, 0), (3, 45, 0)])],
        ),
        glyph_variations(None, &[Tuple::some(&x, &[(0, 21, 22), (1, 37, 0), (2, 23, 24)])]),
        glyph_variations(
            Some(&[]),
            &[
                Tuple { peak: x.to_vec(), deltas: vec![(3, 3); 15], ..Tuple::default() },
                Tuple::some(&y, &[(4, 50, 60)]),
            ],
        ),
    ]
}

const F: i32 = 1 << 16;

/// 太さと幅の 2 軸（値は 16.16）。
fn two_axes() -> Vec<u8> {
    fvar(&[(*b"wght", [100 * F, 400 * F, 900 * F]), (*b"wdth", [50 * F, 100 * F, 200 * F])], &[])
}

/// 字形 8 個・差分つきの書体（`HVAR`・`MVAR` はまだない）。`long` でなければ 2 バイトの位置で、差分の塊は横と縦の境をまたぐ。
fn base(long: bool) -> FontBuilder {
    let metrics = [(500, 0), (400, 100), (110, 0), (120, 4), (600, 0), (600, 7), (700, 0), (800, 90)];
    FontBuilder::new(1000, &metrics)
        .with_glyf(&shapes(), long)
        .table(b"fvar", two_axes())
        .table(b"gvar", gvar(2, &[vec![D, 0], vec![0, D]], &moves(!long), long))
}

/// 2 軸・3 領域、差分の表 2 つ（8 行と 2 行）の置き場。
fn store() -> Vec<u8> {
    let rows = |n: i32| (0..n).map(|k| vec![k * 40 - 100, 7 - k, k]).collect();
    var_store(
        2,
        &[vec![[0, D, D], [0, 0, 0]], vec![[0, 0, 0], [0, D, D]], vec![[-D, -D, 0], [0, 0, 0]]],
        &[
            VarData { regions: vec![0, 1, 2], words: 1, long: false, rows: rows(8) },
            VarData { regions: vec![2, 0], words: 2, long: true, rows: vec![vec![-900_000, 30_001], vec![5, -7]] },
        ],
    )
}

/// 差分が i32 の端の置き場（8 行。2 つの領域が重なると、端の 2 倍になる）。
fn ends() -> Vec<u8> {
    let (low, high) = (i32::MIN, i32::MAX);
    let rows = [[high, high], [low, low], [high, 0], [low, 0], [high, low], [low, high], [0, high], [0, low]];
    let data = VarData { regions: vec![0, 1], words: 2, long: true, rows: rows.map(Vec::from).to_vec() };
    var_store(2, &[vec![[0, D, D], [0, 0, 0]], vec![[0, 0, 0], [0, D, D]]], &[data])
}

/// 目盛りが CSS でない 2 軸と、名前つきの段（Skia と同じ作り。値は別）。
fn stepped() -> FontBuilder {
    let axes = [(*b"wght", [F / 2, F, 3 * F]), (*b"wdth", [F / 2, F, F * 3 / 2])];
    let at = |w: i32, s: i32| vec![w * F / 100, s * F / 100];
    let steps = [
        ("Black", at(300, 100)),
        ("Extended", at(100, 130)),
        ("Condensed", at(100, 60)),
        ("Light", at(50, 100)),
        ("Regular", at(100, 100)),
        ("Black Extended", at(300, 120)),
        ("Light Condensed", at(50, 70)),
        ("Black Condensed", at(290, 70)),
        ("Bold", at(200, 100)),
        ("Heavy", at(250, 100)),
    ];
    let instances: Vec<_> = steps.iter().zip(256u16..).map(|(s, id)| (id, s.1.clone())).collect();
    let mut names: Vec<_> = steps.iter().zip(256u16..).map(|(s, id)| english(id, s.0)).collect();
    // 1 バイトの符号の記録と、別の言語の記録（読まない）
    names.push((1, 0, 0, 264, b"BOLD".to_vec()));
    names.push((3, 1, 0x411, 265, super::utf16("Bold")));
    base(true).table(b"fvar", fvar(&axes, &instances)).table(b"name", name(&names))
}

/// 目盛りが CSS の太さの軸と、登録していない軸と、名前つきの実体（代わりの書体と、太字の実体の値に使う）。
fn named() -> FontBuilder {
    let axes = [(*b"wght", [100 * F, 400 * F, 900 * F]), (*b"GRAD", [-50 * F, 0, 50 * F])];
    let steps = [
        ("Thin", 130, 0),
        ("Regular", 440, 0),
        ("Medium", 530, 10),
        ("Bold G1", 700, 40),
        ("Bold Italic", 690, 25),
        ("ExtraBold Extended", 800, 30),
        ("Heavy", 850, 35),
    ];
    let instances: Vec<_> = steps.iter().zip(256u16..).map(|(s, id)| (id, vec![s.1 * F, s.2 * F])).collect();
    let names: Vec<_> = steps.iter().zip(256u16..).map(|(s, id)| english(id, s.0)).collect();
    base(true).table(b"fvar", fvar(&axes, &instances)).table(b"name", name(&names))
}

/// 組が多い字形：0 番は、組が `tuples` 個。1 番は、それを部品に `parts` 個並べる。
pub fn crowded(tuples: usize, parts: usize) -> FontBuilder {
    let glyphs = [simple(&[SQUARE]), composite([0; 4], &vec![Part::at(0, 3, 0); parts])];
    let many = glyph_variations(Some(&[]), &vec![Tuple { deltas: vec![(1, 1); 8], ..Tuple::default() }; tuples]);
    FontBuilder::new(1000, &[(500, 0); 2])
        .with_glyf(&glyphs, true)
        .table(b"fvar", two_axes())
        .table(b"gvar", gvar(2, &[vec![D, 0]], &[many, vec![]], true))
}

/// 差分が多い字形：点 `points` 個（全部同じ所）の輪郭に、全部の点を 0 だけ動かす組を `tuples` 個。
pub fn swollen(points: usize, tuples: usize) -> FontBuilder {
    let dots = vec![(0, 0, true); points];
    let zeros = Tuple { deltas: vec![(0, 0); points + 4], ..Tuple::default() };
    let data = glyph_variations(Some(&[]), &vec![zeros; tuples]);
    FontBuilder::new(1000, &[(500, 0)])
        .with_glyf(&[simple(&[&dots])], true)
        .table(b"fvar", two_axes())
        .table(b"gvar", gvar(2, &[vec![D, 0]], &[data], true))
}

/// 点の番号ばかり多い字形：差分のない番号の並び `list` を持つ部品を、`parts` 回使う。`own` なら、並びは組のもので、終わりの 1 バイトが
/// 切れている（壊れているので、差分は足されない）。
pub fn numbered(list: &[u16], parts: usize, own: bool) -> FontBuilder {
    let mut numbers = pack_points(list);
    let data = if own {
        numbers.pop();
        let size = u16::try_from(numbers.len()).expect("組の大きさ");
        Be::new().u16(1).u16(8).u16(size).u16(0x2000).bytes(&numbers).0
    } else {
        Be::new().u16(0x8000).u16(4).bytes(&numbers).0
    };
    let glyphs = [simple(&[SQUARE]), composite([0; 4], &vec![Part::at(0, 3, 0); parts])];
    FontBuilder::new(1000, &[(500, 0); 2])
        .with_glyf(&glyphs, true)
        .table(b"fvar", two_axes())
        .table(b"gvar", gvar(2, &[vec![D, 0]], &[data, vec![]], true))
}

/// 補いの積が 64 ビットに入らない字形：`points` 点が右上へ 32,767 ずつ離れ、端の 2 点だけを `times` 回ずつ、逆の向きへいっぱいに動かす。
pub fn stretched(points: u16, times: usize) -> FontBuilder {
    let mut glyph = Be::new().i16(1).zeros(8).u16(points - 1).u16(0);
    // 旗：曲線の上の点・同じ旗のくり返し。横と縦は 2 バイトずつの差
    for from in (0..points).step_by(256) {
        glyph = glyph.u8(0x09).u8((points - from).min(256).wrapping_sub(1) as u8);
    }
    for _ in 0..2 {
        glyph = (0..points).fold(glyph, |g, k| g.i16(if k == 0 { 0 } else { i16::MAX }));
    }
    let mut moves = vec![(0, i16::MIN, i16::MAX); times];
    moves.extend(vec![(points - 1, i16::MAX, i16::MIN); times]);
    FontBuilder::new(1000, &[(500, 0)])
        .with_glyf(&[glyph.0], true)
        .table(b"fvar", two_axes())
        .table(b"gvar", gvar(2, &[], &[glyph_variations(None, &[Tuple::some(&[D, 0], &moves)])], true))
}

/// 1 つの字形の手間がいちばん大きくなるように作った書体（種にはしない）：差分の頭打ちの手前まで、いちばん長い輪郭の終わりの 1 点だけに
/// 触れて、残りを補わせる組。
pub fn heaviest() -> Vec<u8> {
    let points = 65_532u32;
    let dots: Vec<Pt> = (0..points).map(|k| ((k * 7 % 199) as i16, (k * 11 % 211) as i16, true)).collect();
    let one = Tuple { shared: 0, ..Tuple::some(&[], &[(count(dots.len()) - 1, 3, 4)]) };
    let data = glyph_variations(None, &vec![one; 15]);
    FontBuilder::new(1000, &[(500, 0)])
        .with_glyf(&[simple(&[&dots])], true)
        .table(b"fvar", two_axes())
        .table(b"gvar", gvar(2, &[vec![D, 0]], &[data], true))
        .build()
}

/// ファズの対象 `font_var` の種。
pub fn var_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let ask = |weight: f64, stretch: f64| Ask { weight, stretch, ..Ask::default() };
    let with = |f: FontBuilder, a: &Ask| [f.build(), tail_of(a)].concat();
    let store = store();
    let hvar = |f: FontBuilder| f.table(b"HVAR", super::hvar(&store));
    let records: [(&[u8; 4], u16, u16); 5] =
        [(b"cpht", 0, 7), (b"hasc", 0, 1), (b"hdsc", 0, 6), (b"undo", 0, 0), (b"xhgt", 1, 0)];
    let heights = super::Os2 { x_height: 480, cap_height: 700, ..super::Os2::default() };
    // 途中で折れ、範囲の外へも増える写し。2 軸目は決まった 3 つの組のうち 1→1 がないので使わない
    let bent = avar(&[
        vec![
            (-D, -D),
            (-D / 2, -D / 4),
            (0, 0),
            (D / 4, D / 2),
            (D / 8, D / 3),
            (D / 2, D / 3),
            (D / 4 * 3, D / 2),
            (D, D),
        ],
        vec![(-D, -D), (0, 0), (D / 2, 0)],
    ]);
    let slanted = |ital: bool| {
        let mut axes = vec![(*b"slnt", [-10 * F, 0, 0]), (*b"opsz", [8 * F, 14 * F, 144 * F])];
        if ital {
            axes[0] = (*b"ital", [0, 0, F]);
        }
        hvar(base(true)).table(b"fvar", fvar(&axes, &[]))
    };
    // 壊れた差分：形が決まりのない並び・ない共有の頂点・途中で切れた組・点の数より長い点の並び・戻る位置
    let mut odd = moves(false);
    let last = odd[1].len() - 1;
    odd[1][last] = 0xff;
    odd[2] = glyph_variations(
        None,
        &[Tuple { shared: 9, points: Some(vec![]), deltas: vec![(1, 1); 8], ..Tuple::default() }],
    );
    odd[3].truncate(30);
    odd[4] = Be::new().u16(0x8001).u16(8).u16(4).u16(0).u8(1).u8(0x05).zeros(8).0;
    let broken = base(true).table(b"gvar", gvar(2, &[vec![D, 0], vec![0, D]], &odd, true));
    let same = fvar(&[(*b"wght", [400 * F; 3]), (*b"wdth", [200 * F, 100 * F, 50 * F])], &[]);
    let map0 = index_map(0, 2, 4, &[(0, 7), (1, 0), (0, 3), (1, 1)]);
    let map1 = index_map(1, 1, 3, &[(0, 7), (0, 0), (1, 1), (2, 0), (0, 1), (0, 2), (0, 3), (0, 4)]);
    let settings = |s: &[([u8; 4], f64)]| Ask { settings: s.to_vec(), ..ask(300.0, 100.0) };
    vec![
        ("plain", with(hvar(base(true)), &ask(900.0, 100.0))),
        ("short", with(hvar(base(false)), &ask(650.0, 150.0))),
        ("phantom", with(base(true), &ask(777.0, 110.0))),
        ("map-0", with(base(true).table(b"HVAR", hvar_mapped(&store, &map0)), &ask(150.0, 130.0))),
        ("map-1", with(base(true).table(b"HVAR", hvar_mapped(&store, &map1)), &ask(850.0, 60.0))),
        (
            "heights",
            with(
                hvar(base(true)).table(b"MVAR", mvar_records(&store, &records)).table(b"OS/2", super::os2(&heights)),
                &ask(800.0, 180.0),
            ),
        ),
        (
            "ends",
            with(
                base(true)
                    .table(b"HVAR", super::hvar(&ends()))
                    .table(
                        b"MVAR",
                        mvar_records(&ends(), &[(b"cpht", 0, 0), (b"hasc", 0, 1), (b"hdsc", 0, 1), (b"xhgt", 0, 5)]),
                    )
                    .table(b"OS/2", super::os2(&heights)),
                &ask(900.0, 200.0),
            ),
        ),
        ("bent", with(hvar(base(true)).table(b"avar", bent), &ask(520.0, 170.0))),
        ("slant", with(slanted(false), &Ask { style: Style::Oblique(6.0), size: 40.0, ..Ask::default() })),
        ("italic", with(slanted(true), &Ask { style: Style::Oblique(6.0), size: 9.0, ..Ask::default() })),
        ("steps", with(stepped(), &ask(600.0, 90.0))),
        ("substitute", with(hvar(named()), &Ask { substitute: true, ..ask(449.5, 80.0) })),
        ("bold", with(hvar(named()), &ask(640.0, 100.0))),
        ("settings", with(hvar(base(true)), &settings(&[(*b"wght", 5000.0), (*b"wght", 512.25)]))),
        ("broken", with(broken, &ask(900.0, 200.0))),
        ("same-range", with(hvar(base(true)).table(b"fvar", same), &ask(700.0, 200.0))),
        ("crowded", with(crowded(1024, 4), &ask(900.0, 100.0))),
        ("too-crowded", with(crowded(1024, 5), &ask(900.0, 100.0))),
        ("swollen", with(swollen(4091, 255), &ask(900.0, 100.0))),
        ("too-swollen", with(swollen(4091, 257), &ask(900.0, 100.0))),
        ("numbered", with(numbered(&[0; 1100], 953, false), &ask(900.0, 100.0))),
        ("too-numbered", with(numbered(&[0; 1100], 954, true), &ask(900.0, 100.0))),
        ("stretched", with(stretched(256, 300), &ask(900.0, 100.0))),
        (
            "collection",
            [collection(&[base(false), stepped(), FontBuilder::new(16, &[(9, 0)])]), tail_of(&ask(700.0, 75.0))]
                .concat(),
        ),
    ]
}
