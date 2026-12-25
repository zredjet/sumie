//! 文字の位置（`text::layout`。M5 の単位 L）の、種つきの変異・中止・小さいスタックの試験。入り口は `fuzzing::text_layout_ops`
//! （ファズの対象 `text_layout` と同じ）で、段 × 字の素朴な求め方との照らしはその中でする。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::atomic::{AtomicU32, Ordering};

use sumie::fuzzing::{
    Check, FontQuery, FontSlope, ItemSpan, ItemValues, TextCase, TextElement, TextLayoutOutcome, lay_texts_with,
    text_cells, text_layout_ops, text_layout_ops_with,
};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource, Never, StyleDefaults};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::font_gen::SelectSlope;
use sumie_testkit::font_gen::shape::{shape_case, shape_seeds};
use sumie_testkit::mutate::cases;
use sumie_testkit::stack::on_small_stack;

/// 頭の 1 バイト目の旗（`fuzzing::text_layout_ops`）。
const LIMIT: u8 = 0x80;
const WILD: u8 = 0x40;
const LONG: u8 = 0x20;
const DEEP: u8 = 0x10;
/// 前提を破った範囲（[`WILD`] がないとき）
const BROKEN: u8 = 0x08;

/// 決まった式で作った `n` バイト（値がばらければよい）。
fn noise(mut v: u32, n: usize) -> Vec<u8> {
    let step = |v: &mut u32| {
        *v = v.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*v >> 24) as u8
    };
    (0..n).map(|_| step(&mut v)).collect()
}

/// fuzz/seeds/text_layout と同じもの（名前と中身。書き直すのは `write_layout_seeds`）。
fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mixed = |head: [u8; 2], kinds: u8, chars: u8, spans: u8, seed: u32, n: usize| {
        let mut v = vec![head[0], head[1], kinds];
        // 大きさは 1 つ、字の間と語の間で 2 つの数
        v.extend(noise(seed, ((kinds & 0xf).count_ones() + 2 * (kinds >> 4).count_ones()) as usize));
        v.extend([chars, spans]);
        v.extend(noise(seed ^ 0x55, n));
        v
    };
    vec![
        ("empty", vec![]),
        // 1 つの text に x・y・rotate
        ("one", vec![0, 0, 0, 6, 1, 0, 0xff, 0x13, 0, 1, 0, 2, 0, 13, 0x10, 0x20, 0x30, 0x03, 0x10, 0x00]),
        ("mixed-1", mixed([0, 0], 0, 40, 12, 1, 200)),
        ("mixed-2", mixed([1, 0], 0x35, 80, 30, 2, 400)),
        ("mixed-3", mixed([4, 0], 0xa0, 24, 60, 3, 500)),
        ("precise", mixed([4, 0], 0xf0, 60, 20, 4, 300)),
        ("wild", mixed([WILD | 5, 0], 0xff, 60, 30, 5, 400)),
        ("wild-scale", mixed([WILD | 8, 0], 0x1f, 60, 30, 6, 400)),
        ("broken", mixed([BROKEN | 1, 0], 0x35, 90, 40, 10, 400)),
        ("long", mixed([LONG | 3, 0], 0x11, 60, 20, 7, 300)),
        ("deep", mixed([DEEP | 1, 0], 0, 100, 60, 8, 500)),
        ("limited", mixed([LIMIT | 1, 9], 0, 60, 20, 9, 300)),
        // 文の頭の空白 1 つと 2 つ。`x`・`y` はなく、字の間と `textLength` か、`dx` と、内側の要素の `rotate`
        ("indent-1", [&[1, 1, 0x10, 1, 2, 24, 1, 0, 0xff, 0x20, 5][..], &noise(12, 24)].concat()),
        (
            "indent-2",
            [&[0, 2, 0, 24, 2, 0, 0xff, 0x04, 2, 1, 2, 3, 0x0c, 9, 0x10, 1, 4, 5][..], &noise(13, 24)].concat(),
        ),
        // 双方向の段（2 バイト目の 8）と、差し込んだ囲みの字（16）
        ("bidi-1", mixed([0, 8], 0, 40, 12, 21, 300)),
        ("bidi-2", mixed([1, 24], 0x35, 80, 30, 22, 400)),
        ("bidi-3", mixed([4, 24], 0xa0, 24, 60, 23, 500)),
        ("bidi-deep", mixed([DEEP | 1, 8], 0, 100, 20, 24, 500)),
        ("bidi-wild", mixed([WILD | 5, 24], 0xff, 60, 30, 25, 400)),
        ("bidi-broken", mixed([BROKEN | 1, 24], 0x35, 90, 40, 26, 400)),
        // `textLength` の入れ子で、途中の位置が 10¹¹ を超える
        ("far", [&[1, 0, 53, 60, 117, 48, 189][..], &[36; 150]].concat()),
    ]
}

/// 変異で差し込む断片（要素の頭・`textLength`・字の種類）。
const DICT: &[&[u8]] = &[
    &[0x00, 0xff, 0x20, 0x0a],
    &[0x00, 0xff, 0x60, 0x04],
    &[0x01, 0x08, 0x24, 0x04, 0x01, 0x02],
    &[0x40, 0xff, 0x01, 0x00, 0x04],
    &[0x06, 0x0b, 0x06],
    &[0xa0, 0xa1, 0xc0, 0xf4],
    &[0xe3, 0xe8, 0xf0],
];

fn assert_ok(out: &TextLayoutOutcome, heap: &Heap, what: &str) {
    assert_eq!(out.check, Check::Ok, "{what}");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_eq!(heap.total, out.charged_total, "{what}：確保の合計が、数えた合計と違う");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn seed_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/text_layout")
}

/// fuzz/seeds/text_layout の種が、ここの種と同じ（ずれない）。
#[test]
fn fuzz_seeds_match_layout_seeds() {
    let want = seeds();
    for (name, data) in &want {
        assert_eq!(&std::fs::read(seed_dir().join(name)).unwrap(), data, "{name}");
    }
    assert_eq!(std::fs::read_dir(seed_dir()).unwrap().count(), want.len());
}

#[test]
#[ignore = "手で回す：種を変えたときに、fuzz/seeds/text_layout を書き直す"]
fn write_layout_seeds() {
    std::fs::create_dir_all(seed_dir()).unwrap();
    for (name, data) in seeds() {
        std::fs::write(seed_dir().join(name), data).unwrap();
    }
}

/// 種そのもの：上限を狙ったもののほかは、確かめの終わりまで届く。
#[test]
fn layout_seeds_reach_the_end() {
    for (name, data) in seeds() {
        let (out, heap) = measure(|| text_layout_ops(&data));
        assert_ok(&out, &heap, name);
        assert_eq!(out.limited, name == "limited", "{name}");
        assert_eq!(
            out.compared,
            name.starts_with("mixed")
                || name.starts_with("indent")
                || matches!(name, "bidi-1" | "bidi-2" | "bidi-3" | "bidi-deep")
                || matches!(name, "empty" | "one" | "precise" | "far"),
            "{name} {out:?}"
        );
    }
}

#[test]
fn layout_survives_seeded_mutations() {
    let seeds = seeds();
    let seeds: Vec<&[u8]> = seeds.iter().map(|(_, d)| &d[..]).collect();
    let all = cases(0x5eed_0701, 20_000, &seeds, DICT, 600);
    let [mut limited, mut compared, mut fitted, mut many, mut indented] = [0usize; 5];
    let [mut turned, mut turned_fitted] = [0usize; 2];
    for (n, case) in all.iter().enumerate() {
        let (out, heap) = measure(|| text_layout_ops(case));
        assert_ok(&out, &heap, &format!("{n} 件目 {case:02x?}"));
        limited += usize::from(out.limited);
        compared += usize::from(out.compared);
        fitted += usize::from(out.compared && out.fitted);
        indented += usize::from(out.indented);
        turned += usize::from(out.turned);
        turned_fitted += usize::from(out.turned && out.fitted);
        many += usize::from(out.compared && out.pieces > 8 && out.pieces < out.chars);
    }
    // どの道も十分に通る
    let n = all.len();
    assert!(limited > n / 100 && limited < n / 2, "上限で止まった件 {limited}");
    assert!(compared > n / 4 && fitted > n / 8 && many > n / 8, "{compared}・{fitted}・{many}");
    assert!(indented > n / 50, "頭の空白の後ろで切れた件 {indented}");
    assert!(
        turned > n / 16 && turned_fitted > n / 16,
        "見た目の順が違った件 {turned}・そのうち textLength の {turned_fitted}"
    );
}

/// 割り当てと並べた結果のビットが、どのターゲットでも同じ（D1）：種と変異（どちらも、端の数と破った範囲を含む）の全部の数のダイジェスト。
/// 値を変える変更をしたら、版の規則（determinism.md §8）を確かめて書き直す。
#[test]
fn layouts_have_the_pinned_bits() {
    let seeds = seeds();
    let seeds: Vec<&[u8]> = seeds.iter().map(|(_, d)| &d[..]).collect();
    let mut all = 0u64;
    for case in cases(0x5eed_0702, 4_000, &seeds, DICT, 600) {
        all = (all ^ text_layout_ops(&case).digest).wrapping_mul(0x100_0000_01b3);
    }
    assert_eq!(format!("{all:016x}"), "3c3596c39fb343d8");
}

/// 決まった回数だけ読んだら立つ中止の印。
struct AfterCalls(AtomicU32);

impl Cancel for AfterCalls {
    fn cancelled(&self) -> bool {
        self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// 16,320 字・深い入れ子の要素（1,020 段）の入力。
fn heavy() -> Vec<u8> {
    let mut v = vec![LONG | DEEP | 1, 0, 0, 255, 255];
    v.extend(noise(77, 6_000));
    v
}

/// 途中で止めても、印が立った次の確かめで返り、確保を全部返す。止まる前に終われば、止めないときと同じ。
#[test]
fn layout_survives_cancellation() {
    let data = heavy();
    let full = text_layout_ops(&data);
    assert_eq!((full.check, full.cancelled, full.limited), (Check::Ok, false, false), "{full:?}");
    let polls = u32::try_from(full.work >> 16).unwrap();
    assert!(polls > 20, "{polls}");
    let mut cancelled = 0;
    for calls in (0..40).chain([polls / 2, polls - 1, polls + 2]) {
        let (out, heap) = measure(|| text_layout_ops_with(&data, &AfterCalls(AtomicU32::new(calls))));
        assert_ok(&out, &heap, &format!("{calls} 回で中止"));
        if out.cancelled {
            cancelled += 1;
            assert!(out.work < (u64::from(calls) + 2) << 16, "{calls} 回で中止：{} 単位まで回った", out.work);
        } else {
            assert_eq!(out, full, "{calls} 回");
        }
    }
    assert!((20..43).contains(&cancelled), "{cancelled}");
}

#[test]
fn layout_runs_on_a_small_stack() {
    let all: Vec<Vec<u8>> = seeds().into_iter().map(|(_, d)| d).chain([heavy()]).collect();
    on_small_stack(move || {
        for d in &all {
            assert_eq!(text_layout_ops(d).check, Check::Ok);
        }
    });
}

/// 書体の集まりと文の組（対象 `shape` と同じ読み方）を、組版から並べ方まで通す。位置の指定も、同じバイト列から作る。
fn lay(data: &[u8], cancel: &dyn Cancel) -> (TextLayoutOutcome, Heap) {
    let case = shape_case(data);
    let source = |(k, f): (u8, &Vec<u8>)| FontSource { key: FontKey([k; 32]), data: std::sync::Arc::new(f.clone()) };
    let sources: Vec<_> = (0u8..).zip(&case.item.files).map(source).collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    let spans: Vec<ItemSpan<'_>> = case
        .item
        .spans
        .iter()
        .zip(&case.values)
        .map(|(s, v)| ItemSpan {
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
            placed: &[],
            apart: &[],
            turned: &[],
            seams: &[],
            values: ItemValues {
                size: v.size,
                word_spacing: v.word_spacing,
                variants: v.variants,
                kerning: v.kerning,
                rendering: v.rendering,
                fixed_optical: v.fixed_optical,
                adjust: v.adjust,
            },
        })
        .collect();
    let style = StyleDefaults { fallback: &case.item.fallback, ..StyleDefaults::USVG };
    measure(|| lay_texts_with(&set, &style, &spans, data, cancel))
}

/// 組み立てた書体の、本物の組み結果（合字・記号の山・書体の替わり・字形のない字・`trak`）を並べても、いつでも成り立つことが崩れず、素朴な求め方と
/// 同じ。数のビットも、どのターゲットでも同じ（組みの答えが変われば、ここも書き直す）。
#[test]
fn shaped_texts_are_laid_out_like_the_naive_way() {
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(0x5eed_0703);
    let made = (0..1_500).map(|k| {
        let n = rng.range(60, 600);
        (format!("{k} 件目"), (0..n).map(|_| rng.next_u32() as u8).collect())
    });
    let [mut count, mut compared, mut fitted, mut many, mut turned] = [0usize; 5];
    let mut all = 0u64;
    for (name, data) in shape_seeds().into_iter().map(|(n, d)| (n.to_string(), d)).chain(made) {
        let (out, heap) = lay(&data, &Never);
        assert_ok(&out, &heap, &name);
        assert!(!out.limited && !out.cancelled, "{name}");
        count += 1;
        compared += usize::from(out.compared);
        fitted += usize::from(out.compared && out.fitted);
        many += usize::from(out.compared && out.pieces > 4 && out.pieces < out.chars);
        turned += usize::from(out.compared && out.turned);
        all = (all ^ out.digest).wrapping_mul(0x100_0000_01b3);
    }
    assert_eq!(format!("{all:016x}"), "5d8b83a944afcbd1");
    assert!(compared > count / 4 && fitted > count / 6 && many > count / 5, "{count}・{compared}・{fitted}・{many}");
    assert!(turned > count / 20, "見た目の順が違った文 {turned} / {count}");
}

/// 置き換えの重なりで字形が増え、かけらが画面で 2²⁵ px を超える文（[`shape_case`] の入力。16 進）。幅は 1/64 px に切り上げない。
const WIDE: &str = "\
    676f8792a4e6c9dab85c5da58b0b80da11840d29303c44deb66d69676124f53d84b7f851844b291d99ec81b9d88dc3acefaa\
    b7debbd46bf7735deb20421ef13e69b55473aae16440303a639a0b8e28ae333d7f66ba24f8c25f089d95c828f5f5c828f54e\
    8b00020676082e76ab87b404268dd005f52ad8f341621893e0636c6967fdc542070b9804b9f3f9acf0bdc2015cebc98802f6\
    9300f5a3f1890386dcfa7548ef66e60a39a45bfcf6c14e0ac313105541debbd46bf7735d5deb6f2aec462995dd8d1da3f089\
    03860d0000000000000000000000000010000000000000000000000000004ef62fee4f02462995dd3600462995dd36000000\
    00000000a686";

#[test]
fn very_wide_pieces_match_the_naive_way() {
    let digits: Vec<u32> = WIDE.chars().map(|c| c.to_digit(16).unwrap()).collect();
    let data: Vec<u8> = digits.chunks(2).map(|d| (d[0] * 16 + d[1]) as u8).collect();
    let (out, heap) = lay(&data, &Never);
    assert_ok(&out, &heap, "広いかけら");
    assert!(out.compared && out.pieces == 2, "{out:?}");
}

/// 本物の組みから並べ方までを、途中のどこで止めても、勘定が崩れず、確保を全部返す。小さいスタックでも回る。
#[test]
fn shaped_texts_survive_cancellation_on_a_small_stack() {
    let seeds: Vec<Vec<u8>> = shape_seeds().into_iter().map(|(_, d)| d).collect();
    on_small_stack(move || {
        let full: Vec<_> = seeds.iter().map(|d| lay(d, &Never).0).collect();
        let (data, full) = seeds.iter().zip(&full).max_by_key(|(_, o)| o.work).unwrap();
        let polls = u32::try_from(full.work >> 16).unwrap();
        for calls in 0..=polls.saturating_add(1) {
            let (out, heap) = lay(data, &AfterCalls(AtomicU32::new(calls)));
            assert_ok(&out, &heap, &format!("{calls} 回で中止"));
            assert!(out.cancelled || out == *full, "{calls} 回");
        }
        assert!(polls > 0 && lay(data, &AfterCalls(AtomicU32::new(0))).0.cancelled, "{polls}");
    });
}

/// 本物の書体（カーニング・合字・記号・約物・小型の大文字のあるもの）の集まり。
fn real_fonts() -> FontSet {
    let read = |name: &str| {
        let path = format!("{}/../../tests/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
        FontSource { key: FontKey([0; 32]), data: std::sync::Arc::new(std::fs::read(path).unwrap()) }
    };
    let names = ["resvg/NotoSans-Regular.ttf", "resvg/MPLUS1p-Regular.ttf", "made/SumieTestHalt-Regular.ttf"];
    FontSet::new(&names.map(read), &FontLimits::DEFAULT, &Never).unwrap()
}

/// 位置の指定の書き方。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Placed {
    Plain,
    /// 字ごとの `x`・`dy`・`rotate`
    Lists,
    /// 字の間と `textLength`
    Fitted,
    /// 字ごとに別の `tspan`（字の間がどれも違う）
    Split,
    /// 途中までの入れ子（`textLength` つき）
    Nested,
}

/// `unit` を繰り返した `n` 字の文を、割り当て・組版・並べ方まで通した手間と、確保の山。
fn through(fonts: &FontSet, unit: &str, caps: u8, placed: Placed, n: usize) -> (u64, u64) {
    let chars: Vec<char> = unit.chars().cycle().take(n).collect();
    let all: Vec<f64> = (0..n).map(|i| i as f64 * 7.3).collect();
    let empty: &[f64] = &[];
    let root = TextElement {
        chars: [0, n as u32],
        lists: [empty; 5],
        length: 0.0,
        stretch: false,
        anchor: 1,
        keeps: 0,
        size: 13.3,
        letter: 0.0,
        word: 0.0,
        rtl: false,
        bidi: 0,
        parent: 0,
    };
    let mut spans = vec![root];
    let (mut owners, mut nodes) = (vec![0u32; n], vec![0u32]);
    match placed {
        Placed::Plain => {}
        Placed::Lists => spans[0].lists = [&all, empty, empty, &all, &all],
        Placed::Fitted => (spans[0].letter, spans[0].length) = (1.5, 9_000.0),
        Placed::Split => {
            for i in 0..n as u32 {
                spans.push(TextElement { chars: [i, i + 1], letter: f64::from(i % 7), ..root });
                owners[i as usize] = i + 1;
            }
            nodes = (0..n as u32).collect();
        }
        Placed::Nested => {
            for i in 1..40u32 {
                let stretch = i % 2 == 0;
                spans.push(TextElement { chars: [i, n as u32], length: 5_000.0 + f64::from(i), stretch, ..root });
                owners[i as usize..].fill(i);
                nodes.push(i);
            }
        }
    }
    let look = ItemSpan {
        font: FontQuery {
            families: &[("Noto Sans", false), ("Sumie Test Halt", false), ("Mplus 1p", false)],
            weight: 400.0,
            stretch: 100.0,
            slope: FontSlope::Normal,
            language: "",
            text: &[],
        },
        caps,
        trim: 0,
        features: &[],
        proportional: false,
        spacing: 0.0,
        axes: &[],
        synthesis: [true; 3],
        placed: &[],
        apart: &[],
        turned: &[],
        seams: &[],
        values: ItemValues::default(),
    };
    let looks = vec![look; spans.len()];
    let case = TextCase {
        chars: &chars,
        owners: &owners,
        nodes: &nodes,
        spans: &spans,
        looks: &looks,
        linear: [1.7, 0.0, 0.0, 1.7],
        nudges: &[],
    };
    let mut seen = 0;
    let done = text_cells(fonts, &StyleDefaults::USVG, &case, &mut |c| seen = c.chars[1]).unwrap();
    assert!(done.drawn && seen == n as u32, "{unit} {placed:?}");
    (done.work, done.peak)
}

/// 割り当てから組版・並べ方まで通した手間と確保の山は、字の数に比例する（本物の書体。合字・記号の山・書体が毎字替わる文・約物・縮めた大文字を、
/// 字ごとの位置・`textLength`・字ごとの要素・入れ子と掛け合わせる）。
#[test]
fn shaping_and_layout_work_is_proportional() {
    let fonts = real_fonts();
    let units = [
        ("AVATAR office ", 0),
        ("e\u{301}\u{323}", 0),
        ("a\u{3042}", 0),
        ("\u{3002}\u{300d}\u{300c}", 0),
        ("Aa\u{200c}", 1),
    ];
    for (unit, caps) in units {
        for placed in [Placed::Plain, Placed::Lists, Placed::Fitted, Placed::Split, Placed::Nested] {
            let [small, large] = [1_500, 6_000].map(|n| through(&fonts, unit, caps, placed, n));
            assert!(large.0 < small.0 * 17 / 4, "{unit} {placed:?}：{small:?} {large:?}");
            assert!(large.0 < 6_000 * 4_500, "{unit} {placed:?}：1 字あたり {}", large.0 / 6_000);
            assert!(
                large.1 < small.1 * 17 / 4 && large.1 < 6_000 * 1_000,
                "{unit} {placed:?}：確保の山 {small:?} {large:?}"
            );
        }
    }
}
