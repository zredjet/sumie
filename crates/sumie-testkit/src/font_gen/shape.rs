//! 組版の通し（M5 の単位 H）の、試しの組：区切りの試しの組（[`super::item`]）の書体に、乱数の組版の表・箱の字形・可変の送りを足し、組みにだけ
//! 効く値を付けたもの。表は、よく当たるように、字形の番号の小さい方だけを使う。

use super::item::{ItemCase, item_case_with};
use super::{Be, Dice, FontBuilder, VarData, aat, fvar, glyph, hvar, ot, stat, var_store};
use crate::chacha::ChaCha;

/// 値の組 1 つの、組みにだけ効く値（`sumie::fuzzing::ItemValues` と同じ欄）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShapeValues {
    pub size: f64,
    pub word_spacing: f64,
    pub variants: u32,
    pub kerning: u8,
    pub rendering: u8,
    pub fixed_optical: bool,
    pub adjust: (u8, f64),
}

/// 組版の通しの試しの組。`values` は `item.spans` と同じ並び。
#[derive(Debug, Clone, Default)]
pub struct ShapeCase {
    pub item: ItemCase,
    pub values: Vec<ShapeValues>,
}

/// `font-feature-settings` の候補（[`ot::random::TAGS`] の、頼んだときだけ当てる名前も）。
type Features = &'static [([u8; 4], u32)];
const FEATURES: [Features; 10] = [
    &[],
    &[(*b"ss01", 1)],
    &[(*b"ss02", 3), (*b"ss01", 1)],
    &[(*b"liga", 0)],
    &[(*b"kern", 0)],
    &[(*b"kern", 1), (*b"dlig", 1)],
    &[(*b"smcp", 1), (*b"tnum", 1)],
    &[(*b"mark", 0), (*b"mkmk", 0)],
    &[(*b"palt", 1), (*b"ss01", 65_535)],
    &[(*b"frac", 1), (*b"ccmp", 0), (*b"locl", 0)],
];

/// `data` から、書体の集まり・文・値を作る（どんなバイト列でも作れる）。
pub fn shape_case(data: &[u8]) -> ShapeCase {
    let (item, rest) = item_case_with(data, &mut dressed);
    let mut d = Dice(rest);
    let mut case = ShapeCase { item, values: Vec::new() };
    for s in &mut case.item.spans {
        let kept = case.values.last().copied().filter(|_| d.below(3) != 0);
        let v = kept.unwrap_or_else(|| ShapeValues {
            size: d.pick(&[0.0, 0.0, 12.0, 0.001, 1000.0, 1e30]),
            word_spacing: d.pick(&[0.0, 0.0, -3.0, 7.5]),
            // 決まったビット（32 個のうち 27 個）の 1 つか 2 つ
            variants: if d.below(3) == 0 { 1 << d.below(27) | 1 << d.below(27) } else { 0 },
            kerning: d.pick(&[0, 0, 1, 2]),
            rendering: d.pick(&[0, 0, 1, 2, 3]),
            fixed_optical: d.below(5) == 0,
            adjust: (d.pick(&[0, 0, 0, 1, 2, 3, 4, 5]), d.pick(&[0.5, 0.0, -1.0, 1e30, 1e-30])),
        });
        case.values.push(v);
        if d.below(3) == 0 {
            s.features = d.pick(&FEATURES);
        }
    }
    case
}

/// 表の名前と、乱数の作り手。
type Made = (&'static [u8; 4], fn(&mut ChaCha) -> Vec<u8>);

/// 書体に組版の表などを足して、ファイルにする。
fn dressed(d: &mut Dice<'_>, mut font: FontBuilder, glyphs: usize) -> Vec<u8> {
    let kinds = d.byte();
    let rng = &mut ChaCha::from_u64(u64::from_le_bytes([d.byte(), d.byte(), d.byte(), 0, 0, 0, 0, 0]));
    // 組版の表を持つ書体を多めに
    if kinds & 3 != 0 {
        font = ot::random::spec(rng, &ot::random::Want { varied: kinds & 64 != 0, ..ot::random::ALL }).tables(font);
    }
    if kinds & 12 == 12 {
        // Apple の表は、OpenType の `kern` 表と入れ替わる
        let some: [Made; 7] = [
            (b"morx", aat::random_morx),
            (b"kerx", aat::random_kerx),
            (b"kern", aat::random_kern),
            (b"ankr", aat::random_ankr),
            (b"feat", aat::random_feat),
            (b"ltag", aat::random_ltag),
            (b"trak", aat::random_trak),
        ];
        for (tag, make) in some {
            if rng.chance(2, 3) {
                font = font.table(tag, make(rng));
            }
        }
        if rng.chance(2, 3) {
            font = font.table(b"STAT", stat());
        }
    }
    if kinds & 16 != 0 {
        let mut coordinate = |most: u64| rng.below(most) as i16 - 300;
        let list: Vec<Vec<u8>> = (0..glyphs)
            .map(|g| {
                let (x, y) = (coordinate(900), coordinate(1_200));
                let (right, top) = (x + coordinate(700).max(1), y + coordinate(700).max(1));
                let corners = [(x, y, true), (x, top, true), (right, top, g % 3 != 0), (right, y, true)];
                if g % 7 == 0 { Vec::new() } else { glyph::simple(&[&corners]) }
            })
            .collect();
        font = font.with_glyf(&list, false);
    }
    if kinds & 96 != 0 {
        const ONE: i32 = 1 << 16;
        let axes = [(*b"wght", [100 * ONE, 400 * ONE, 900 * ONE]), (*b"opsz", [8 * ONE, 12 * ONE, 72 * ONE])];
        let up = [0, 1 << 14, 1 << 14];
        let regions = [vec![up, [0; 3]], vec![[-(1 << 14), -(1 << 14), 0], up]];
        let rows = (0..glyphs).map(|_| (0..2).map(|_| rng.below(500) as i32 - 250).collect()).collect();
        let store = var_store(2, &regions, &[VarData { regions: vec![0, 1], words: 2, long: false, rows }]);
        font = font.table(b"fvar", fvar(&axes, &[])).table(b"HVAR", hvar(&store));
    }
    if kinds & 128 != 0 {
        // 4 倍の送りの表（字形 2 から 5 まで）：長い送りと 0 の送り
        let wide = |g: usize| if g % 4 == 1 { 0 } else { 60_000u16.wrapping_mul(g as u16) };
        let hmtx = (0..glyphs).fold(Be::new(), |b, g| b.u16(wide(g)).i16(g as i16 - 5));
        font = font.table(b"hmtx", hmtx.0);
    }
    let mut file = font.build();
    // ときどき、数バイトを壊す
    if d.below(4) == 0 {
        for _ in 0..d.below(5) {
            let at = usize::from(d.byte()) << 8 | usize::from(d.byte());
            let len = file.len();
            file[at % len] = d.byte();
        }
    }
    file
}

/// ファズの対象 `shape` の種。
pub fn shape_seeds() -> Vec<(String, Vec<u8>)> {
    let mut rng = ChaCha::from_u64(0x5eed_0a40);
    (0..32).map(|k| (format!("case-{k:02}"), (0..100 + 14 * k).map(|_| rng.next_u32() as u8).collect())).collect()
}
