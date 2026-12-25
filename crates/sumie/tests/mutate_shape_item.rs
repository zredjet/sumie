//! 組版の区切りと正規化（M5 の単位 H）の、種つきの試験・中止・小さいスタック・手間の比例の試験。確かめの中身は
//! `sumie::fuzzing::shape_items`（文字の種類の区切り・書体・約物の、別の書き方の答えとの照らし）。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use sumie::fuzzing::{Check, FontQuery, FontSlope, ItemOutcome, ItemSpan, ItemValues, shape_items_with};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::item::{ItemCase, ItemCaseSpan, char_font, char_font_with, item_case, item_seeds};
use sumie_testkit::font_gen::{SelectSlope, Selector, cmap14};
use sumie_testkit::stack::on_small_stack;

fn font_set(files: &[Vec<u8>]) -> FontSet {
    let sources: Vec<_> =
        (0u8..).zip(files).map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) }).collect();
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap()
}

/// 試しの組を、集まりと一緒に回す（測りの中では、試験の側は確保しない）。
fn run(set: &FontSet, case: &ItemCase, cancel: &dyn Cancel) -> (ItemOutcome, Heap) {
    let spans: Vec<ItemSpan<'_>> = case
        .spans
        .iter()
        .map(|s| ItemSpan {
            font: FontQuery {
                families: &s.families,
                weight: s.weight,
                stretch: s.stretch(),
                slope: match s.slope {
                    SelectSlope::Normal => FontSlope::Normal,
                    SelectSlope::Italic => FontSlope::Italic,
                    SelectSlope::Oblique(a) => FontSlope::Oblique(a),
                },
                language: s.language,
                text: &s.text,
            },
            caps: s.caps,
            trim: s.trim,
            features: s.features,
            proportional: s.proportional,
            spacing: s.spacing,
            axes: s.axes,
            synthesis: s.synthesis,
            placed: &s.placed,
            apart: &s.apart,
            turned: &s.turned,
            seams: &s.seams,
            values: ItemValues::default(),
        })
        .collect();
    let style = StyleDefaults {
        fallback: &case.fallback,
        fallback_ja: &case.languages[0],
        fallback_zh_hans: &case.languages[1],
        fallback_zh_hant: &case.languages[2],
        fallback_ko: &case.languages[3],
        ..StyleDefaults::USVG
    };
    measure(|| shape_items_with(set, &style, &spans, cancel))
}

/// 数えた確保 = ヒープの確保、返し忘れなし。
fn check(what: &str, out: &ItemOutcome, heap: &Heap) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn bytes(rng: &mut ChaCha, most: u64) -> Vec<u8> {
    (0..rng.range(20, most)).map(|_| rng.next_u32() as u8).collect()
}

/// 1 件を回して確かめる（崩れたら、組を出して落とす）。
fn check_case(what: &str, set: &FontSet, case: &ItemCase) -> ItemOutcome {
    let (out, heap) = run(set, case, &Never);
    if out.check != Check::Ok {
        for s in &case.spans {
            let text: Vec<String> = s.text.iter().map(|&c| format!("{:X}", u32::from(c))).collect();
            let values = (
                &s.families,
                s.weight,
                s.slope,
                s.language,
                s.caps,
                s.trim,
                s.features,
                s.proportional,
                s.spacing,
                s.axes,
            );
            eprintln!("{values:?} {:?} {:?} {}", s.synthesis, s.placed, text.join(" "));
        }
    }
    check(what, &out, &heap);
    out
}

/// 書体の集まりと文の種つきの組（6,000 件を、並べて流せるように 3 つに分ける）。答えの数を凍らせる：字・まとまり・区切り・正規化のあとの字、
/// 縮めた大文字の区切り・詰める約物・替わった字・隣のまとまりの字を足した区切り・古いタイ文字の形と、手間（払いの抜けを見つけるため）。
#[test]
fn items_match_the_plain_reading_1() {
    assert_eq!(
        plain_reading(0x5eed_0a11),
        ([59_526, 49_464, 26_038, 63_209, 3_727, 1_548, 911, 2_173, 22], 107_123_988)
    );
}

#[test]
fn items_match_the_plain_reading_2() {
    assert_eq!(
        plain_reading(0x5eed_0a21),
        ([60_041, 49_764, 26_197, 63_641, 3_605, 1_681, 917, 2_134, 26], 107_153_570)
    );
}

#[test]
fn items_match_the_plain_reading_3() {
    assert_eq!(
        plain_reading(0x5eed_0a31),
        ([60_611, 50_015, 26_452, 64_554, 3_710, 1_503, 927, 2_300, 29], 108_429_566)
    );
}

/// 分けて書いた下付きのイオタと見えない字の、書体ごとの分け直し：少ない字を、書体 1〜5 個の集まりと並びで引く。
#[test]
fn iotas_match_the_plain_reading() {
    const LETTERS: [char; 16] = [
        'α', 'β', 'ω', '1', ' ', '\u{345}', '\u{345}', '\u{345}', '\u{342}', '\u{313}', '\u{200c}', '\u{200b}',
        '\u{ad}', 'Ω', 'α', 'ᾳ',
    ];
    const HELD: &str = "αΑβΒωΩ1 Ι\u{345}\u{342}\u{313}ᾳ";
    const NAMES: [&str; 5] = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"];
    let mut rng = ChaCha::from_u64(0x5eed_0a13);
    let mut all = [0; 4];
    for k in 0..4_000 {
        let mut pick = |n: usize| usize::try_from(rng.below(n as u64)).unwrap();
        let faces = pick(5) + 1;
        let files = NAMES[..faces].iter().map(|name| {
            let few = pick(3);
            let held: String = HELD.chars().filter(|_| pick(4) > few).collect();
            char_font(name, "Regular", 400, &format!("{held}Q")).build()
        });
        let files: Vec<_> = files.collect();
        let span = ItemCaseSpan {
            families: (0..=pick(4)).map(|_| (NAMES[pick(faces)], false)).collect(),
            weight: 400.0,
            slope: SelectSlope::Normal,
            language: ["", "el"][pick(2)],
            caps: [1, 1, 1, 2, 3, 4, 5, 0][pick(8)],
            text: (0..=pick(8)).map(|_| LETTERS[pick(LETTERS.len())]).collect(),
            placed: (0..8).filter(|_| pick(24) == 0).collect(),
            ..long_case("a", 1).1.spans[0].clone()
        };
        let fallback = (0..pick(3)).map(|_| NAMES[pick(faces)]).collect();
        let case = ItemCase { spans: vec![span], fallback, ..ItemCase::default() };
        let o = check_case(&format!("{k} 件目"), &font_set(&files), &case);
        for (sum, n) in all.iter_mut().zip([o.chars, o.clusters, o.items, o.small]) {
            *sum += n;
        }
    }
    // 字・まとまり・区切り・縮めた大文字の区切り
    assert_eq!(all, [17_805, 14_583, 8_746, 2_461]);
}

fn plain_reading(seed: u64) -> ([usize; 9], u64) {
    let mut rng = ChaCha::from_u64(seed);
    let (mut all, mut work) = ([0; 9], 0);
    for k in 0..2_000 {
        let case = item_case(&bytes(&mut rng, 500));
        let o = check_case(&format!("{k} 件目"), &font_set(&case.files), &case);
        let one = [o.chars, o.clusters, o.items, o.glyphs, o.small, o.trimmed, o.changed, o.beside, o.thai];
        for (sum, n) in all.iter_mut().zip(one) {
            *sum += n;
        }
        work += o.work;
    }
    (all, work)
}

/// 壊れた書体の集まりでも同じ（読めたものだけが集まりに入る。2,000 件を 2 つに分ける）。
#[test]
fn items_survive_mutated_fonts_1() {
    mutated_fonts(0x5eed_0a12);
}

#[test]
fn items_survive_mutated_fonts_2() {
    mutated_fonts(0x5eed_0a22);
}

fn mutated_fonts(seed: u64) {
    let mut rng = ChaCha::from_u64(seed);
    let n = 1_000;
    let (mut faces, mut chars) = (0, 0);
    for k in 0..n {
        let mut case = item_case(&bytes(&mut rng, 500));
        for f in &mut case.files {
            for _ in 0..rng.range(1, 6) {
                let at = usize::try_from(rng.below(f.len() as u64)).unwrap();
                f[at] = if rng.chance(1, 3) { 0xff } else { rng.next_u32() as u8 };
            }
        }
        let set = font_set(&case.files);
        faces += set.faces().len();
        chars += check_case(&format!("{k} 件目"), &set, &case).chars;
    }
    assert!(faces > n / 2 && chars > 10 * n, "{faces} {chars}");
}

/// アラビア・ヘブライ・シリア・ラテン・チベットの文字の、結合の記号の並び（書体は、文の字の大半と、合成済みの字の一部を持つ）で、記号の順と
/// U+034F の印が、別の書き方と同じ。
#[test]
fn runs_of_marks_match_the_plain_reading() {
    let mut rng = ChaCha::from_u64(0x5eed_0a41);
    let sets = [
        (
            "بايو",
            "\u{64b}\u{64e}\u{650}\u{651}\u{652}\u{653}\u{654}\u{655}\u{656}\u{657}\u{658}\u{65c}\u{670}\u{6dc}\u{6e3}\u{6ed}\u{8d3}\u{8f0}",
            "أإآئؤ",
        ),
        (
            "שאוכ",
            "\u{5b0}\u{5b1}\u{5b4}\u{5b6}\u{5b7}\u{5b8}\u{5b9}\u{5bb}\u{5bc}\u{5bd}\u{5bf}\u{5c1}\u{5c2}\u{591}\u{592}\u{59a}\u{5ae}",
            "\u{fb2a}\u{fb31}",
        ),
        ("ܒܕܐ", "\u{711}\u{730}\u{731}\u{735}\u{73c}\u{654}\u{655}\u{64e}\u{651}", ""),
        (
            "aeop",
            "\u{301}\u{302}\u{308}\u{323}\u{327}\u{31b}\u{338}\u{345}\u{e38}\u{e3a}\u{5bc}\u{64e}\u{651}",
            "áạậệợ",
        ),
        (
            "ལཀక",
            "\u{f71}\u{f72}\u{f74}\u{f39}\u{f7a}\u{f80}\u{fc6}\u{c55}\u{c56}\u{c4d}\u{1a60}\u{e38}\u{e3a}\u{64e}\u{5b0}",
            "",
        ),
    ];
    let (_, plain) = long_case("a", 1);
    let (mut glyphs, mut changed, mut compared) = (0, 0, 0);
    for k in 0..1_500 {
        let (letters, marks, composed) = rng.pick(&sets).copied().unwrap();
        let of = |s: &str| s.chars().collect::<Vec<char>>();
        let (letters, marks) = (of(letters), of(marks));
        let mut text = Vec::new();
        for _ in 0..rng.range(1, 6) {
            text.push(*rng.pick(&letters).unwrap());
            for _ in 0..rng.range(0, 7) {
                text.push(if rng.chance(1, 8) { '\u{34f}' } else { *rng.pick(&marks).unwrap() });
            }
        }
        // 4 つ目の書体は、AAT のつもりで組む
        let names = ["Alpha", "Beta", "Gamma", "Delta"];
        let held = |rng: &mut ChaCha, name: &'static str| {
            let most = rng.chance(3, 4);
            let own = letters.iter().chain(&marks).filter(|_| most || rng.chance(3, 4)).collect::<String>();
            let more: String = composed.chars().filter(|_| rng.chance(1, 2)).collect();
            char_font(name, "Regular", 400, &format!("{own}\u{34f}{more}")).build()
        };
        let files: Vec<_> = names.iter().map(|n| held(&mut rng, n)).collect();
        let families = vec![(*rng.pick(&names).unwrap(), false), ("Alpha", false)];
        let span = ItemCaseSpan { families, language: "", caps: 0, text, ..plain.spans[0].clone() };
        let out = check_case(&format!("{k} 件目"), &font_set(&files), &ItemCase { spans: vec![span], ..plain.clone() });
        glyphs += out.glyphs;
        changed += out.changed;
        compared += out.marks;
    }
    // 終わりは、記号の順を本当に比べた数（比べずに抜けていないか）
    assert_eq!((glyphs, changed, compared), (25_912, 3_131, 17_704));
}

/// 並べ替えの上限（32 個）を超えて続く記号と、ハングルの区切りの中のチベット文字の記号：確かめの口が、正しい答えを誤りと言わない。長い並びでは、
/// 正準の順なら塞がれる記号も合わさる（`hb-shape` 15.2.0 も、`é` と `ḷ` にする）。
#[test]
fn long_runs_and_deep_marks_are_not_mistaken() {
    let marks = "\u{305}\u{323}\u{301}\u{304}\u{334}\u{64e}\u{651}\u{654}\u{653}\u{5b7}\u{5b0}\u{5bd}\u{315}\u{327}\u{f71}\u{f72}\u{f74}\u{f39}";
    let held = format!("elé\u{1e37}\u{1e39}باآשལ가\u{1100}\u{1161}\u{34f}{marks}");
    let long = |head: &str, unit: &str, n: usize, tail: &str| {
        let run: String = unit.chars().cycle().take(n).collect();
        format!("{head}{run}{tail}")
    };
    let names = ["Alpha", "Beta", "Gamma", "Delta"];
    let files: Vec<_> = names.iter().map(|n| char_font(n, "Regular", 400, &held).build()).collect();
    let (_, plain) = long_case("a", 1);
    // 答えの字の数は `hb-shape` 15.2.0 と同じ（終わりの記号が、始まりの字に合わさるか）。「가」の行だけは、`morx` の書体（Delta）の本家は 6：音節を字母に
    // 分ける（うちは、書体が持てば分けない）
    for (text, glyphs) in [
        ("e\u{305}\u{323}\u{301}".to_owned(), 4),
        (long("e", "\u{305}\u{323}", 31, "\u{301}"), 33),
        (long("e", "\u{305}\u{323}", 32, "\u{301}"), 33),
        (long("l", "\u{304}\u{334}", 34, "\u{323}"), 35),
        (long("ا", "\u{64e}\u{651}\u{654}", 40, "\u{653}"), 41),
        (long("ש", "\u{5bd}\u{5b0}\u{5b7}", 40, ""), 41),
        ("가\u{315}\u{f73}\u{327}".to_owned(), 5),
        ("ལ\u{f74}\u{f72}\u{f39}\u{34f}\u{f71}".to_owned(), 6),
    ] {
        for name in ["Alpha", "Delta"] {
            let span = ItemCaseSpan {
                families: vec![(name, false)],
                language: "",
                caps: 0,
                text: text.chars().collect(),
                ..plain.spans[0].clone()
            };
            let case = ItemCase { spans: vec![span], ..plain.clone() };
            assert_eq!(check_case(&text, &font_set(&files), &case).glyphs, glyphs, "{name} {text:?}");
        }
    }
    // レビューで、正しい答えを誤りと言った形：前へ出す記号とヘブライ文字の入れ替えが、U+0FC6 に当たらない・分けた「ำ」の輪が記号の並びを切る
    // （輪は、下の記号は飛び越えない）・まとまりを合成した形で見たときの、もとから書いてある輪
    // （字の並びは `hb-shape` 15.2.0 と同じ）
    let held = "باשกກञ\u{301}\u{34f}\u{e4d}\u{e32}\u{e48}\u{e38}\u{ecd}\u{eb2}\u{ec8}\u{fc6}\u{8cd}\u{8d3}\u{648}\u{64e}\u{5b4}\u{5b8}e\u{305}\u{323}é\u{a960}\u{c48}";
    let files: Vec<_> = names.iter().map(|n| char_font(n, "Regular", 400, held).build()).collect();
    // 書体が「U+0305 か U+0323 ＋ U+FE00」の組を持つと、セレクタが消えて、33 個以上の並びになる
    let selector = Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0x305, 2), (0x323, 2)] };
    let table = || vec![(0, 5, cmap14(std::slice::from_ref(&selector)))];
    let pairs: Vec<_> = names.iter().map(|n| char_font_with(n, "Regular", 400, held, 0x40, table()).build()).collect();
    let part = "\u{305}\u{323}".repeat(10);
    for (text, set) in [
        ("ب\u{8cd}\u{fc6}\u{8d3}".to_owned(), &files),
        ("ا\u{648}\u{fc6}\u{64e}\u{8d3}".to_owned(), &files),
        ("ש\u{5b4}\u{fc6}\u{5b8}".to_owned(), &files),
        ("ก\u{301}\u{34f}\u{e48}\u{e33}".to_owned(), &files),
        ("ก\u{301}\u{e48}\u{e33}".to_owned(), &files),
        ("ກ\u{301}\u{ec8}\u{eb3}".to_owned(), &files),
        ("ก\u{e48}\u{e33}ກ\u{ec8}\u{eb3}".to_owned(), &files),
        ("ก\u{e38}\u{e48}\u{e33}".to_owned(), &files),
        ("\u{a960}\u{c46}\u{c56}\u{e4d}".to_owned(), &files),
        ("ก\u{e48}\u{e38}\u{e33}".to_owned(), &files),
        ("ก\u{e48}\u{e38}\u{e48}\u{e33}".to_owned(), &files),
        (format!("e{part}\u{305}\u{fe00}{part}\u{301}"), &pairs),
    ] {
        for name in ["Alpha", "Delta"] {
            let span = ItemCaseSpan {
                families: vec![(name, false)],
                language: "",
                caps: 0,
                text: text.chars().collect(),
                ..plain.spans[0].clone()
            };
            let case = ItemCase { spans: vec![span], ..plain.clone() };
            check_case(&text, &font_set(set), &case);
        }
    }
    // 値の中身が同じ 2 つの組で、33 個を超える並びになる、ファズの入力（レビューで見つかった）
    let mut data = vec![1u8, 0, 0, 98];
    data.extend([1; 26]);
    data.extend([0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 23, 5, 21, 13, 9]);
    data.extend([9, 13].iter().cycle().take(19));
    data.extend([9, 0, 23]);
    data.extend([9, 13].iter().cycle().take(23));
    let case = item_case(&data);
    assert_eq!(case.spans.iter().map(|s| s.text.len()).sum::<usize>(), 46);
    check_case("ファズの入力", &font_set(&case.files), &case);
}

fn seeds_dir() -> String {
    format!("{}/../../fuzz/seeds/shape_item", env!("CARGO_MANIFEST_DIR"))
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）で、確かめが通る。書き直すのは `write_shape_item_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    let mut items = 0;
    for (name, data) in item_seeds() {
        let file = std::fs::read(format!("{}/{name}", seeds_dir())).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert!(file == data, "{name}");
        let case = item_case(&data);
        items += check_case(&name, &font_set(&case.files), &case).items;
    }
    assert!(items > 100, "{items}");
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_shape_item_seeds() {
    std::fs::create_dir_all(seeds_dir()).unwrap();
    for (name, data) in item_seeds() {
        std::fs::write(format!("{}/{name}", seeds_dir()), data).unwrap();
    }
}

/// わざと重くした文でも、手間は確かめの口の上限の内：字の数より、書体・並び・分かれる字の数が効く短い文と、書体の持つ範囲が多い集まり。
#[test]
fn heavy_choices_are_within_the_limit() {
    // 2 字（`ϊΐ`）・書体 3・小型の大文字。並びと代わりに、同じ家が重なる
    let data = [
        153, 0, 0, 247, 57, 85, 0, 131, 204, 33, 19, 180, 14, 167, 0, 115, 67, 203, 0, 0, 131, 91, 0, 0, 0, 195, 0, 0,
        194, 0, 0, 218, 0, 0, 0, 74, 0, 79, 0, 119, 0, 0, 0, 0, 136, 226, 21, 157, 0, 5, 91, 0, 19, 0, 107, 0, 0, 191,
        0, 0, 43, 0, 0, 126, 0, 0, 0, 0, 0, 0, 23, 0, 199, 0, 0, 0, 130, 0, 119, 0, 155, 0, 0, 0, 0, 176, 109, 53, 0,
        2, 0, 0, 86, 0, 114, 0, 143, 0, 0, 218, 0, 0, 0, 0, 22, 0, 0, 0, 42, 0, 0, 67, 0, 87, 0, 0, 0, 95, 0, 194, 0,
        106, 0, 42, 0, 56, 0, 0, 157, 0, 223, 0, 134, 0, 0, 230, 0, 0, 0, 0, 87, 0, 0, 0, 0, 0, 37, 102, 0, 0, 0, 0,
        146, 24, 18,
    ];
    let case = item_case(&data);
    check_case("短い文", &font_set(&case.files), &case);
    // どの書体も持つのは、記号と飛び飛びの漢字だけ。4 段に分かれる字を、並びの全部の書体に、分け方ごとに尋ねる
    let marks = || ('\u{300}'..='\u{36f}').chain('\u{20d0}'..='\u{20dc}');
    let deep = || ('\u{1f80}'..='\u{1faf}').filter(|&c| u32::from(c) & 7 >= 2);
    // どのまとまりも違う（同じまとまりは、2 度目から覚えで済む）
    let text: Vec<char> = marks().step_by(9).flat_map(|m| deep().flat_map(move |c| [c, m])).take(300).collect();
    for (faces, gaps) in [(4, 0), (4, 300), (60, 0), (60, 300)] {
        let held: String = marks().chain((0..gaps).filter_map(|k| char::from_u32(0x4e00 + 2 * k))).collect();
        let names: Vec<&'static str> = (0..faces).map(|k| &*format!("Font{k}").leak()).collect();
        let files: Vec<Vec<u8>> = names.iter().map(|n| char_font(n, "Regular", 400, &held).build()).collect();
        let (_, case) = long_case("a", 1);
        let families = names.iter().map(|&n| (n, false)).collect();
        let span = ItemCaseSpan { families, language: "", caps: 1, text: text.clone(), ..case.spans[0].clone() };
        let case = ItemCase { spans: vec![span], fallback: names, ..case };
        check_case(&format!("書体 {faces}・飛び飛びの字 {gaps}"), &font_set(&files), &case);
        // 小文字だけの書体と、自前の小型の大文字を持つ大文字だけの書体が集まりの終わりにあると、両方の字を持つ書体も終わりまで探す（自前のものを
        // 持つかは書体の番号で決まるので、間に書体を挟んで 4 通り。1 つだけが当たる）
        let lower: String = marks().chain(deep()).collect();
        let upper: String = marks().chain('Α'..='Ω').collect();
        let work = [0, 1, 2, 3].map(|k| {
            let pad = (0..k).map(|k| (format!("Pad{k}"), &held));
            let more = pad.chain([("Lower".to_owned(), &lower), ("Upper".to_owned(), &upper)]);
            let more = more.map(|(name, held)| char_font(&name, "Regular", 400, held).build());
            let files: Vec<_> = files.iter().cloned().chain(more).collect();
            check_case(&format!("書体 {faces}・終わりの {k}"), &font_set(&files), &case).work
        });
        assert!(work[3] > work[2] * 3 / 2, "{work:?}");
    }
}

/// 国旗の 2 字の組が境でずれて、文字の種類の境がまとまりの途中に来る文。
#[test]
fn odd_flags_before_marks() {
    let (set, case) = long_case("a", 1);
    let span = |text: &str, placed: Vec<u32>, apart: Vec<u32>| ItemCaseSpan {
        text: text.chars().collect(),
        placed,
        apart,
        ..case.spans[0].clone()
    };
    let other = |text: &str| ItemCaseSpan { weight: 400.0, ..span(text, vec![], vec![]) };
    for spans in [
        vec![span("а\u{1f1e6}\u{1f1e7}\u{1f1e8}\u{342}", vec![2], vec![])],
        vec![span("а\u{1f1e6}\u{1f1e7}\u{1f1e8}\u{342}", vec![], vec![2])],
        vec![span("β\u{1f1f7}", vec![], vec![]), other("\u{1f1e9}\u{1f1e9}\u{32d}")],
        vec![span("ま\u{1f1ea}\u{1f1f1}\u{1f1f4}", vec![], vec![2]), other("\u{302a}")],
    ] {
        check_case("国旗", &set, &ItemCase { spans, ..case.clone() });
    }
}

/// `unit` をくり返した `n` 字の文。
fn long_case(unit: &str, n: usize) -> (FontSet, ItemCase) {
    let span = ItemCaseSpan {
        families: vec![("Alpha", false)],
        weight: 700.0,
        slope: SelectSlope::Italic,
        language: "el",
        caps: 2,
        trim: 0,
        features: &[],
        proportional: false,
        spacing: 0.0,
        axes: &[],
        synthesis: [true; 3],
        text: unit.chars().cycle().take(n).collect(),
        placed: vec![],
        apart: vec![],
        turned: vec![],
        seams: vec![],
    };
    let fonts = [
        char_font("Alpha", "Regular", 400, "aeé\u{301}\u{323}άυΑΥ1 (「).").build(),
        char_font("Beta", "Regular", 400, "漢かก\u{e48}」、").build(),
    ];
    (font_set(&fonts), ItemCase { files: vec![], fallback: vec!["Beta"], spans: vec![span], ..ItemCase::default() })
}

/// 手間と確保の山は字の数に比例する（同じ字・種類が毎字替わる文・深い括弧・余った閉じ括弧・記号が並ぶ 1 つのまとまり・大文字の写し・ほかの書体の
/// U+3000・`x` か `apart` が毎字付く文）。
#[test]
fn work_is_proportional_to_the_characters() {
    let plain =
        ["a", "aか漢ก", "(「", "(」", "「(a]", "\u{301}\u{323}", "άυ", "、」「", "é\u{e0100}", "ᄒ\u{1161}\u{11ab}"];
    let more = ["a\u{3000}漢\u{3000}", "a\u{200c}\u{301}", "\u{1f1e6}", "กำ", "\u{3164}", "\u{115f}\u{1160}"];
    // `x`・`apart` の付いた字は、何字おきか
    let marked = [("a", 1, 0), ("a", 0, 1), ("、", 0, 1), ("(「", 1, 0), ("\u{301}\u{323}", 0, 2), ("\u{1f1e6}", 3, 0)];
    for (unit, placed, apart) in plain.into_iter().chain(more).map(|u| (u, 0, 0)).chain(marked) {
        let work = |n: usize| {
            let (set, mut case) = long_case(unit, n);
            let every =
                |step: usize| (0..n as u32).filter(|&k| step > 0 && (k as usize).is_multiple_of(step)).collect();
            (case.spans[0].placed, case.spans[0].apart) = (every(placed), every(apart));
            let (out, heap) = run(&set, &case, &Never);
            check(unit, &out, &heap);
            assert_eq!(out.chars, n);
            (out.work, out.counted_peak)
        };
        let (small, large) = (work(1_500), work(6_000));
        let what = format!("{unit} {placed} {apart}");
        assert!(large.0 < small.0 * 9 / 2, "{what}：{small:?} {large:?}");
        assert!(large.0 < 6_000 * 3_000, "{what}：1 字あたり {}", large.0 / 6_000);
        assert!(large.1 < small.1 * 9 / 2 && large.1 < 6_000 * 1_000, "{what}：確保の山 {small:?} {large:?}");
    }
}

/// ハングルの埋め草と速記の制御だけが続く文：書体を 1 つずつ探す字でも、手間は「字の数 × 書体の数」の上限（確かめの口が見る）の内で、字の数に
/// 比例する。どの書体も持たない・最後の書体だけが持つ、の両方。
#[test]
fn long_fillers_with_many_fonts() {
    let all = "\u{115f}\u{1160}\u{3164}\u{ffa0}\u{1bca0}\u{1bca1}\u{1bca2}\u{1bca3}";
    let name = |k: usize| format!("Font{}{}", char::from(b'A' + (k / 26) as u8), char::from(b'a' + (k % 26) as u8));
    for last in ["b", all] {
        let files: Vec<_> =
            (0..60).map(|k| char_font(&name(k), "Regular", 400, if k == 59 { last } else { "a" }).build()).collect();
        let set = font_set(&files);
        assert_eq!(set.faces().len(), 60);
        let units = all.split_inclusive(|_: char| true).chain([all, "a\u{3164}", "가\u{1160}"]);
        for unit in units {
            let work = |n: usize| {
                let (_, mut case) = long_case(unit, n);
                case.spans[0].families = vec![("FontAa", false)];
                case.fallback = vec!["FontAb"];
                let (out, heap) = run(&set, &case, &Never);
                check(unit, &out, &heap);
                out.work
            };
            let (small, large) = (work(1_000), work(4_000));
            assert!(large < small * 9 / 2, "{unit:?}：{small} {large}");
        }
    }
}

/// 小型の大文字の書体の選び（書体ごとに見る字が替わる）：家の多い並びで、長いまとまり・違うまとまりが続く文でも、手間は上限（確かめの口が
/// 見る）の内で、字の数に比例する。確保は、数えた量が実際以上（同じく）。どの書体も持たない・最後の書体だけが持つ、の両方。
#[test]
fn small_caps_with_many_fonts() {
    let all: String = ('а'..='я').chain('А'..='Я').chain('\u{300}'..='\u{33f}').collect();
    let name = |k: usize| format!("Font{}{}", char::from(b'A' + (k / 26) as u8), char::from(b'a' + (k % 26) as u8));
    let names: Vec<&'static str> = (0..60).map(|k| &*name(k).leak()).collect();
    // 始まりの字の後ろの、記号の数
    for (last, marks) in [("b", 1), ("b", 200), (&*all, 0), (&*all, 200)] {
        let held = |k: usize| match k % 4 {
            _ if k == 59 => last,
            0 => "жЖ",
            1 => "ж\u{301}",
            2 => "Ж\u{301}",
            _ => "a",
        };
        let files: Vec<_> = (0..60).map(|k| char_font(names[k], "Regular", 400, held(k)).build()).collect();
        let set = font_set(&files);
        for caps in [1, 4] {
            let work = |n: usize| {
                let (_, mut case) = long_case("a", 1);
                let mut rng = ChaCha::from_u64(7);
                let mut text = Vec::new();
                while text.len() < n {
                    text.push(char::from_u32(0x430 + rng.below(32) as u32).unwrap());
                    text.extend((0..marks).map(|_| char::from_u32(0x300 + rng.below(64) as u32).unwrap()));
                }
                text.truncate(n);
                case.spans[0].families = names.iter().map(|n| (*n, false)).collect();
                (case.spans[0].caps, case.spans[0].text) = (caps, text);
                case.fallback = vec!["FontAb", "FontAc"];
                let (out, heap) = run(&set, &case, &Never);
                check(&format!("{last:.3} {marks} {caps}"), &out, &heap);
                (out.work, out.counted_peak)
            };
            let (small, large) = (work(400), work(1_600));
            assert!(large.0 < small.0 * 9 / 2, "{last:.3} {marks} {caps}：{small:?} {large:?}");
            assert!(large.1 < small.1 * 9 / 2, "{last:.3} {marks} {caps}：確保の山 {small:?} {large:?}");
        }
    }
}

/// 途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn items_survive_cancellation() {
    let (set, case) = long_case("ά漢「(ก\u{e48}", 6_000);
    let (full, _) = run(&set, &case, &Never);
    let checks = u32::try_from(full.work >> 16).unwrap();
    assert!(checks > 8, "{checks}");
    for calls in (0..checks).step_by(usize::try_from(checks / 40 + 1).unwrap()) {
        let c = AfterCalls { left: AtomicU32::new(calls) };
        let (out, heap) = run(&set, &case, &c);
        assert_eq!((out.check, out.cancelled, heap.current), (Check::Ok, true, 0), "{calls} 回で中止");
        assert!(out.work < (u64::from(calls) + 2) << 16, "{calls} 回で {} 単位まで回った", out.work);
    }
}

/// 決まった回数だけ読んだら立つ中止の印。
struct AfterCalls {
    left: AtomicU32,
}

impl Cancel for AfterCalls {
    fn cancelled(&self) -> bool {
        self.left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// 種と長い文を、128 KiB のスタックで区切る。
#[test]
fn items_on_a_small_stack() {
    let cases = item_seeds().into_iter().map(|(_, data)| item_case(&data));
    let cases: Vec<_> = cases.map(|c| (font_set(&c.files), c)).chain([long_case("ά漢「(ก\u{e48}", 6_000)]).collect();
    for (set, case) in cases {
        let (out, _) = on_small_stack(move || run(&set, &case, &Never));
        assert_eq!(out.check, Check::Ok);
    }
}
