//! 組版の通し（M5 の単位 H）の、試しの組：区切りの試しの組（[`super::item`]）の書体に、乱数の組版の表・箱の字形・可変の送りを足し、組みにだけ
//! 効く値を付けたもの。表は、よく当たるように、字形の番号の小さい方だけを使う。乱数の表では通りにくい枝（続く 2 字の合字・小型の大文字などの
//! 名前・頭打ち・消える字形）は、狙って作った表（[`aimed`]）で通す。

use super::item::{ItemCase, item_case_with};
use super::ot::{Anchor, Classes, Cover, GdefSpec, LayoutSpec, Lookup, Spec, Sub, Value};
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
/// 使う数の上限（256）を超える並び。
const LONG: [([u8; 4], u32); 300] = {
    let mut all = [(*b"aaaa", 1); 300];
    let mut k = 0;
    while k < all.len() {
        all[k].0 = [b'm', b'a' + (k / 676) as u8, b'a' + (k / 26 % 26) as u8, b'a' + (k % 26) as u8];
        k += 1;
    }
    all
};

const FEATURES: [Features; 18] = [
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
    &LONG,
    &[(*b"kern", 256), (*b"frac", 0)],
    &[(*b"frac", 256), (*b"numr", 0), (*b"ljmo", 0)],
    &[(*b"dnom", 2), (*b"numr", 3)],
    &[(*b"liga", 1), (*b"calt", 0), (*b"clig", 2), (*b"dlig", 1), (*b"ss01", 2), (*b"ss02", 1), (*b"kern", 0)],
    &[(*b"smcp", 0), (*b"c2sc", 1), (*b"unic", 1)],
    &[(*b"halt", 1), (*b"chws", 0)],
    &[(*b"chws", 1), (*b"rvrn", 0), (*b"mark", 256)],
];

/// 書体が持つことのある、もう少しの字：寸法を測る字・分数・合字・いろいろな結合のクラスの記号・ほかの文字。
const MORE: &str = "xHO0水⁄fij\u{327}\u{31b}\u{331}\u{323}\u{1dce}\u{5b9}\u{302b}\u{361}\u{903}ក\u{35c}";

/// 文の途中に挟む字の並び。
const SNIPPETS: [&str; 18] = [
    "1⁄2",
    "21⁄12⁄1x",
    "f\u{331}fi\u{331}",
    "fi\u{331}",
    "f\u{323}fij",
    "f\u{323}i\u{331}",
    "f\u{331}i",
    "i\u{331}fi",
    "fi\u{301}\u{361}\u{35c}",
    "A\u{301}\u{34f}\u{323}",
    "xHO水",
    "e\u{327}\u{331}\u{1dce}\u{302b}",
    "\u{5b9}\u{1dce}\u{31b}",
    "ក\u{302b}\u{31b}",
    "क\u{94d}क\u{903}",
    "「（水）」、",
    "\u{1112}\u{119e}\u{11ab}",
    "（\u{3000}「",
];

/// `data` から、書体の集まり・文・値を作る（どんなバイト列でも作れる）。
pub fn shape_case(data: &[u8]) -> ShapeCase {
    let (item, rest) = item_case_with(data, MORE, &mut dressed);
    let mut d = Dice(rest);
    let mut case = ShapeCase { item, values: Vec::new() };
    for s in &mut case.item.spans {
        let kept = case.values.last().copied().filter(|_| d.below(3) != 0);
        let v = kept.unwrap_or_else(|| ShapeValues {
            // 0 は 16 px、負は 0 px のこと
            size: d.pick(&[0.0, -1.0, 12.0, 0.001, 1000.0, 1e30]),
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
        // 2 つに 1 つは、決まった並びを挟む
        for _ in 0..d.below(4).saturating_sub(1) {
            let at = d.below(s.text.len() + 1);
            s.text.splice(at..at, d.pick(&SNIPPETS).chars());
        }
    }
    case
}

/// 表の名前と、乱数の作り手。
type Made = (&'static [u8; 4], fn(&mut ChaCha) -> Vec<u8>);

/// 合字にする 2 字（[`SNIPPETS`] に続けて出る字）。
const JOINED: [[char; 2]; 5] = [['f', 'i'], ['i', 'j'], ['x', 'H'], ['O', '水'], ['A', 'e']];

/// 狙って作った組版の表：`kinds` の下 3 桁で、どれを入れるか。`held` は書体の持つ字（字形 1 から）。
fn aimed(rng: &mut ChaCha, kinds: u8, held: &str, glyphs: usize) -> Spec {
    let glyphs = u16::try_from(glyphs).expect("少ない");
    let all = || 1..glyphs;
    let next = |g: u16, by: u16| 1 + (g - 1 + by) % (glyphs - 1);
    let at = |c| (1..).zip(held.chars()).find(|h| h.1 == c).map(|h| h.0);
    let known: Vec<(u16, u16)> = JOINED.iter().filter_map(|&[a, b]| Some((at(a)?, at(b)?))).collect();
    // 合字にする字は、先に別の字形へ替えない
    let free = |g: &u16| kinds & 1 == 0 || !known.iter().any(|k| k.0 == *g || k.1 == *g);
    let single = |by: u16| Lookup::new(1, vec![Sub::Single(all().filter(free).map(|g| (g, next(g, by))).collect())]);
    let mut lookups = vec![single(1), single(2), single(5)];
    let mut features: Vec<([u8; 4], Vec<u16>)> = Vec::new();
    let names = [
        *b"c2pc", *b"c2sc", *b"ccmp", *b"chws", *b"dnom", *b"frac", *b"halt", *b"liga", *b"ljmo", *b"locl", *b"numr",
        *b"palt", *b"pcap", *b"pwid", *b"smcp", *b"tjmo", *b"unic", *b"vjmo",
    ];
    for tag in names {
        if rng.chance(1, 2) {
            features.push((tag, vec![rng.below(3) as u16]));
        }
    }
    let mut add = |features: &mut Vec<([u8; 4], Vec<u16>)>, tag: [u8; 4], on: Vec<Lookup>| {
        let from = lookups.len() as u16;
        let own = (from..).take(on.len()).collect();
        lookups.extend(on);
        features.retain(|f| f.0 != tag);
        features.push((tag, own));
        features.sort_unstable();
        from
    };
    if kinds & 1 != 0 {
        // 決まった 2 字と、続く番号の 2 字の合字（記号を飛ばすものと、飛ばさないもの）
        let skip = if rng.chance(1, 2) { 8 } else { 0 };
        let second = |g| known.iter().find(|k| k.0 == g).map(|k| k.1).or((g % 3 != 0).then(|| next(g, 1)));
        let pairs = all().filter_map(|g| Some((g, vec![(next(g, 7), vec![second(g)?])]))).collect();
        add(&mut features, *b"liga", vec![Lookup { flag: skip, ..Lookup::new(4, vec![Sub::Ligatures(pairs)]) }]);
    }
    if kinds & 6 == 6 {
        // 字形の数の頭打ち（64 倍を 2 度）か、歩数の頭打ち（3 段の入れ子で 1 字を 64³ 回見る）
        let some = Cover { glyphs: all().filter(|g| g % 5 == 1).collect(), ranges: false };
        if rng.chance(1, 4) {
            // 計画の歩数の頭打ち
            add(&mut features, *b"calt", vec![]);
            features.iter_mut().filter(|f| &f.0 == b"calt").for_each(|f| f.1 = vec![0; 17_000]);
        } else if rng.chance(1, 2) {
            let grow = || Lookup::new(2, vec![Sub::Lists(some.glyphs.iter().map(|&g| (g, vec![g; 64])).collect())]);
            add(&mut features, *b"ccmp", vec![grow(), grow()]);
        } else {
            let from = add(&mut features, *b"ccmp", vec![]);
            let call =
                |to: u16| Lookup::new(5, vec![Sub::Covers([vec![], vec![some.clone()], vec![]], vec![(0, to); 64])]);
            add(&mut features, *b"calt", vec![call(from + 1), call(from + 2), call(from + 3), single(0)]);
            // 当てるのは、入れ子の頭だけ
            features.iter_mut().filter(|f| &f.0 == b"calt").for_each(|f| f.1.truncate(1));
        }
    }
    // 合字の行き先は、合字・ふつうの字・分類なしに分ける（合字の部分に記号を置くのは、合字の分類だけ）
    let joined = |g: u16| kinds & 1 != 0 && next(g, 7 * (glyphs - 2)) % 3 != 0;
    let class = |rng: &mut ChaCha, g: u16| match (rng.chance(1, 3), g % 4) {
        (true, _) => Some(3),
        (_, 0 | 1) if joined(g) => Some(2),
        (_, 2) if joined(g) => None,
        _ => Some(1),
    };
    let classes = all().filter_map(|g| Some((g, class(rng, g)?))).collect();
    let mut spec = Spec {
        gsub: Some(LayoutSpec::simple(&features, lookups)),
        gdef: rng
            .chance(1, 2)
            .then(|| GdefSpec { classes: Some(Classes { list: classes, ranges: false }), ..GdefSpec::default() }),
        ..Spec::default()
    };
    if rng.chance(1, 4)
        && let Some(gsub) = &mut spec.gsub
    {
        // 組み方が文字の種類の名前で変わるもの
        let default = gsub.scripts.first().and_then(|s| s.default.clone());
        for tag in [*b"dev3", *b"khmr", *b"thai"] {
            gsub.scripts.push(ot::Script { tag, default: default.clone(), langs: Vec::new() });
        }
    }
    if kinds & 2 != 0 {
        let marks: Vec<_> = all().filter(|g| g % 3 == 0).map(|g| (g, 0, Anchor::new(5, 7))).collect();
        let bases = all().map(|g| (g, vec![Some(Anchor::new(30, 400))])).collect();
        let kerns = all().map(|g| (g, vec![(next(g, 1), Value::advance(-40), Value::default())])).collect();
        let on = [(*b"chws", vec![1]), (*b"kern", vec![1]), (*b"mark", vec![0])];
        let from = rng.below(3) as usize;
        spec.gpos = Some(LayoutSpec::simple(
            &on[from..],
            vec![Lookup::new(4, vec![Sub::Marks(1, marks, bases)]), Lookup::new(2, vec![Sub::Pairs([4, 0], kerns)])],
        ));
    }
    spec
}

/// 書体に組版の表などを足して、ファイルにする。
fn dressed(d: &mut Dice<'_>, mut font: FontBuilder, held: &str, glyphs: usize) -> Vec<u8> {
    let kinds = d.byte();
    let rng = &mut ChaCha::from_u64(u64::from_le_bytes([d.byte(), d.byte(), d.byte(), 0, 0, 0, 0, 0]));
    // 組版の表を持つ書体を多めに
    if kinds & 3 != 0 {
        font = ot::random::spec(rng, &ot::random::Want { varied: kinds & 64 != 0, ..ot::random::ALL }).tables(font);
    }
    // 4 つに 1 つは、狙って作った表に替える
    let aim = d.byte();
    if aim & 0x18 == 0 {
        font = aimed(rng, aim, held, glyphs).tables(font);
        if aim & 0x20 != 0 {
            // 字形のいくつかを消す `morx`
            let gone: Vec<(u16, u32)> = (1..).take(glyphs - 1).filter(|g| g % 4 == 2).map(|g| (g, 0xffff)).collect();
            let all = u16::try_from(glyphs).expect("少ない");
            let subtables = vec![(aat::BOTH | 4, 1, aat::lookup(6, &gone, 2, all))];
            font = font.table(b"morx", aat::morx(&[aat::Chain { default: 1, subtables, ..aat::Chain::default() }]));
        }
    }
    if aim & 0x90 == 0x90 {
        font = font.without_heights();
    }
    if aim & 0xc0 == 0xc0 {
        font = font.with_upem([16, 2_048, 16_384, 999][usize::from(aim & 3)]);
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
        // 範囲の端に既定のある軸、幅のない軸、表せる端までの軸
        let wide = [i32::MIN, 0, i32::MAX];
        let weight = match aim >> 5 & 7 {
            0 => [400 * ONE; 3],
            1 => wide,
            2 => [400 * ONE, 400 * ONE, 900 * ONE],
            _ => [100 * ONE, 400 * ONE, 900 * ONE],
        };
        let axes = [(*b"wght", weight), (*b"opsz", [8 * ONE, 12 * ONE, 72 * ONE])];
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

/// 乱数では通りにくい枝を通る種（1 万件に数件しかない組を、数を回して探した）：合字の部分に置く記号、部分に置かない合字の記号、2 字にまたがる記号、
/// 基の字形が消えた記号、1 em に縮める全角の空白。
const FOUND: [u64; 9] = [9_337, 31_214, 41_533, 42_990, 44_111, 59_625, 25_075, 16_435, 25_313];

/// ファズの対象 `shape` の種。
pub fn shape_seeds() -> Vec<(String, Vec<u8>)> {
    let bytes = |rng: &mut ChaCha, n| (0..n).map(|_| rng.next_u32() as u8).collect();
    let mut rng = ChaCha::from_u64(0x5eed_0a40);
    let any = (0..32).map(|k| (format!("case-{k:02}"), bytes(&mut rng, 100 + 14 * k)));
    let found = FOUND.iter().map(|&seed| (format!("found-{seed}"), bytes(&mut ChaCha::from_u64(seed), 300)));
    // ファズで見つけた、並びの終わりの字形が、代わりの書体で描く後ろの字の字形に付く形と、消した後ろの字形に付く形
    let beyond = ("beyond-1".to_string(), include_bytes!("shape/beyond.bin").to_vec());
    let deleted = ("deleted-1".to_string(), include_bytes!("shape/deleted.bin").to_vec());
    any.chain(found).chain([beyond, deleted]).collect()
}
