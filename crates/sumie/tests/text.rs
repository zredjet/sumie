//! 文字のある文書を木に入れる段の、安全の試験（M5 の単位 T）：乱数の文書と書体（`sumie_testkit::text_gen`）・計画の爆弾の例・途中で
//! 止める試験。どれも 128 KiB のスタックで回し、見積もり ≥ 実際・ヒープの山と確保 ≤ 数えた量・返していない確保がないことを確かめる。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use sumie::fuzzing::{Check, StageOutcome, text_boxes, text_ops, text_ops_limited};
use sumie::{Cancel, Error, FontKey, FontLimits, FontSet, FontSource, Never, ParseOptions, Resources, StyleDefaults};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::stack::on_small_stack;
use sumie_testkit::text_gen::{TextCase, text_case, text_seeds};

fn font_set(files: &[Vec<u8>]) -> FontSet {
    let sources: Vec<_> =
        (0u8..).zip(files).map(|(k, f)| FontSource { key: FontKey([k; 32]), data: Arc::new(f.clone()) }).collect();
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap()
}

/// 段の確かめのヒープ（`tests/mutate.rs` と同じ）。
#[track_caller]
fn assert_stage_heap(heap: &Heap, out: &StageOutcome, what: &str) {
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert!(heap.total <= out.counted_total, "{what}：確保の合計 {} > 数えた {}", heap.total, out.counted_total);
    assert!(heap.count <= out.counted_count, "{what}：確保の回数 {} > 数えた {}", heap.count, out.counted_count);
    assert_eq!(heap.current, 0, "{what}：返していない確保");
}

/// 1 組を通し、確かめの終わりまで届いたかを返す。
fn run_case(name: &str, case: TextCase) -> bool {
    let shown = String::from_utf8_lossy(&case.svg).into_owned();
    let (out, heap) = on_small_stack(move || {
        let set = font_set(&case.files);
        let style = StyleDefaults { fallback: &case.fallback, fallback_ja: &case.japanese, ..StyleDefaults::USVG };
        measure(|| text_ops(&case.svg, &Resources::with_fonts(&set), &style))
    });
    assert_eq!(out.check, Check::Ok, "{name}：{shown}");
    assert_stage_heap(&heap, &out, name);
    out.reached
}

/// 種を固定した乱数の文書と書体。8 割は木ができる（残りは、まだ描かない機能と書体のない文書）。
#[test]
fn generated_documents_and_fonts_are_built() {
    let mut rng = ChaCha::from_u64(0x5eed_07e2);
    let n = 1_500;
    let (mut reached, mut joined) = (0, 0);
    for k in 0..n {
        let data: Vec<u8> = (0..40 + rng.below(360)).map(|_| rng.next_u32() as u8).collect();
        let case = text_case(&data);
        // つながる字（モンゴル文字）があり、つなぎの形の feature を持つ書体を渡した文書（別の書体が選ばれることもある。`char_forms` に数え口を入れて
        // 測ると、およそ 7 割で字に形が付く）
        let has = |data: &[u8], what: &[u8]| data.windows(what.len()).any(|w| w == what);
        let joins = has(&case.svg, "ᠠ".as_bytes()) && case.files.iter().any(|f| has(f, b"mong") && has(f, b"init"));
        let built = run_case(&format!("{k} 件目"), case);
        reached += usize::from(built);
        joined += usize::from(built && joins);
    }
    eprintln!("木ができた {reached}/{n}（つながる字と書体のある文書 {joined}）");
    assert!(joined * 40 >= n, "つながる字と書体のある文書が少ない：{joined}/{n}");
    assert!(reached * 10 >= n * 8, "木ができた {reached}/{n}");
}

fn seeds_dir() -> String {
    format!("{}/../../fuzz/seeds/text", env!("CARGO_MANIFEST_DIR"))
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）で、確かめが通る。書き直すのは `write_text_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    for (name, data) in text_seeds() {
        let file = std::fs::read(format!("{}/{name}", seeds_dir())).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert!(file == data, "{name}");
        run_case(&name, text_case(&data));
    }
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種を書き直す"]
fn write_text_seeds() {
    std::fs::create_dir_all(seeds_dir()).unwrap();
    for (name, data) in text_seeds() {
        std::fs::write(format!("{}/{name}", seeds_dir()), data).unwrap();
    }
}

fn noto() -> FontSet {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg/");
    let files = ["NotoSans-Regular", "NotoSerif-Regular", "MPLUS1p-Regular", "RobotoFlex.subset"]
        .map(|n| std::fs::read(format!("{dir}{n}.ttf")).unwrap());
    font_set(&files)
}

const STYLE: StyleDefaults<'static> = StyleDefaults {
    font_family: "Noto Sans",
    font_size: 10.0,
    fallback: &["Mplus 1p", "Noto Serif"],
    ..StyleDefaults::USVG
};

fn svg(body: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"900\" height=\"900\">\
         {body}</svg>"
    )
}

/// `n` 字の文（語の長さと字は決まった順）。
fn words(n: usize) -> String {
    "the quick brown fox jumps over a lazy dog and runs away ".chars().cycle().take(n).collect()
}

/// `n` 段の倍々の use。`change` は段と左右から、use の属性を作る。
fn doubled(n: usize, leaf: &str, change: impl Fn(usize, usize) -> String) -> String {
    let mut s = format!("<defs>{leaf}");
    for i in 1..=n {
        let j = i - 1;
        let (a, b) = (change(i, 0), change(i, 1));
        let _ = write!(s, "<g id=\"g{i}\"><use xlink:href=\"#g{j}\" {a}/><use xlink:href=\"#g{j}\" {b}/></g>");
    }
    let _ = write!(s, "</defs><use xlink:href=\"#g{n}\"/>");
    s
}

/// 計画の爆弾の例（大きさは debug で回せるように小さくしたもの。元の大きさは `bench-sumie` の重い入力）。名前・文書・木ができるはずか。
fn bombs() -> Vec<(&'static str, String)> {
    let each = |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<String>();
    let part = |head: &str, tail: &str, using: &str| {
        let text = words(200);
        format!("{head}<text font-size=\"8\" y=\"8\">{text}</text>{tail}")
            + &each(300, &|i| format!("<rect {using} x=\"{i}\" width=\"9\" height=\"9\"/>"))
    };
    vec![
        ("長い文", format!("<text y=\"20\">{}</text>", words(6_000))),
        ("100 字 × 100", each(100, &|i| format!("<text y=\"{i}\">{}</text>", words(100)))),
        (
            "use で 100 回",
            format!("<text id=\"t\">{}</text>", words(300))
                + &each(100, &|i| format!("<use xlink:href=\"#t\" y=\"{i}\"/>")),
        ),
        (
            "倍率の違う use",
            format!("<defs><text id=\"t\">{}</text></defs>", words(200))
                + &each(100, &|i| format!("<use xlink:href=\"#t\" transform=\"scale({})\"/>", 1.0 + i as f64 / 100.0)),
        ),
        ("1 字の tspan", format!("<text y=\"9\">{}</text>", "<tspan>a</tspan>".repeat(1_000))),
        (
            "pattern の中",
            part(
                "<pattern id=\"p\" width=\"9\" height=\"9\" patternUnits=\"userSpaceOnUse\">",
                "</pattern>",
                "fill=\"url(#p)\"",
            ),
        ),
        ("clipPath の中", part("<clipPath id=\"p\">", "</clipPath>", "clip-path=\"url(#p)\"")),
        ("mask の中", part("<mask id=\"p\">", "</mask>", "mask=\"url(#p)\"")),
        (
            "図と題字",
            format!(
                "<text y=\"20\">題字 Title</text>{}",
                doubled(11, "<rect id=\"g0\" width=\"1\" height=\"1\"/>", |_, k| format!("x=\"{k}\""))
            ),
        ),
        ("倍々の文字", doubled(10, "<text id=\"g0\">ab</text>", |_, k| format!("x=\"{k}\""))),
        (
            "段ごとに大きさの違う倍々",
            doubled(8, "<text id=\"g0\">Hello World</text>", |i, k| {
                format!("style=\"font-size:{}%\"", 100 + k * (i + 1))
            }),
        ),
        (
            "段ごとに倍率の違う倍々",
            doubled(8, "<text id=\"g0\">Hello World</text>", |i, k| {
                format!("transform=\"scale({})\"", 1.0 + (k * (i + 1)) as f64 / 100.0)
            }),
        ),
        (
            "可変の書体の、大きさの違う tspan",
            format!(
                "<text font-family=\"Roboto Flex\">{}</text>",
                each(400, &|i| format!("<tspan font-size=\"{}\">a</tspan>", 9.0 + i as f64 / 50.0))
            ),
        ),
        ("結合文字の列", format!("<text>a{}</text>", "\u{301}".repeat(10_000))),
        (
            "長い書体の並び",
            format!(
                "<text font-family=\"{}q\">{}</text>",
                each(5_000, &|i| format!("f{i},")),
                "<tspan>a</tspan>".repeat(100)
            ),
        ),
        (
            "見つからない字",
            format!("<text>{}</text>", (0xf0000..0xf0000 + 10_000).filter_map(char::from_u32).collect::<String>()),
        ),
        (
            "rotate の入れ子",
            format!("<text>{}{}{}</text>", "<tspan rotate=\"5\">".repeat(300), words(1_000), "</tspan>".repeat(300)),
        ),
        (
            "textLength の入れ子",
            format!(
                "<text>{}{}{}</text>",
                "<tspan textLength=\"500\">".repeat(300),
                words(1_000),
                "</tspan>".repeat(300)
            ),
        ),
        ("長い x の並び", format!("<text x=\"{}\">a</text>", "1 ".repeat(100_000))),
        (
            "字ごとに違う rotate",
            format!("<text rotate=\"{}\">{}</text>", each(5_000, &|i| format!("{} ", i as f64 / 100.0)), words(5_000)),
        ),
        (
            "向きつきの marker",
            format!(
                "<marker id=\"m\" orient=\"auto\" markerWidth=\"9\" markerHeight=\"9\"><text font-size=\"4\">ab</text></marker>\
                 <path marker-mid=\"url(#m)\" fill=\"none\" d=\"M0 0{}\"/>",
                each(1_000, &|i| format!("L{} {}", i * 7 % 900, i * 13 % 900))
            ),
        ),
        (
            "影の木の文脈の違う use",
            each(40, &|i| {
                format!("<symbol id=\"s{i}\" viewBox=\"0 0 {} 100\"><text x=\"50%\">Hello</text></symbol>", 100 + i)
            }) + &each(500, &|i| format!("<use xlink:href=\"#s{}\" width=\"{}\" height=\"50\"/>", i % 40, 50 + i % 77)),
        ),
        (
            "tref",
            format!("<text id=\"t\">{}</text><text>{}</text>", words(5_000), "<tref xlink:href=\"#t\"/>".repeat(1_000)),
        ),
        (
            "feImage の参照先",
            format!(
                "<filter id=\"f\"><feImage xlink:href=\"#t\"/></filter><defs><text id=\"t\" y=\"20\">{}</text></defs>{}",
                words(200),
                "<rect width=\"9\" height=\"9\" filter=\"url(#f)\"/>".repeat(30)
            ),
        ),
        ("長い id の塗り", {
            let id = "z".repeat(2_000);
            let text = "a<tspan>b</tspan>".repeat(500);
            format!(
                "<linearGradient id=\"{id}\"/><text id=\"t\" y=\"20\" fill=\"url(#{id})\" stroke=\"url(#{id})\">{text}</text>{}",
                "<use xlink:href=\"#t\"/>".repeat(5)
            )
        }),
        ("escape の塗り", {
            let text = "a<tspan>b</tspan>".repeat(500);
            format!("<text y=\"20\" fill=\"url(#{}) red\" stroke=\"red\">{text}</text>", "\\7a ".repeat(5_000))
        }),
        (
            "たくさんの id と塗り",
            each(3_000, &|i| format!("<linearGradient id=\"k{i}\"/>"))
                + &format!(
                    "<text y=\"20\" fill=\"url(#k0)\" stroke=\"url(#k9)\">{}</text>",
                    "a<tspan>b</tspan>".repeat(5_000)
                ),
        ),
        (
            "塗りの辺の多い続き",
            format!(
                "<linearGradient id=\"g\"/><g fill=\"url(#g)\" stroke=\"url(#g)\">{}</g>",
                "<text y=\"9\">a<a>b</a>c</text>".repeat(2_000)
            ),
        ),
        (
            "細かい破線",
            format!(
                "<text y=\"20\" fill=\"none\" stroke=\"red\" stroke-width=\".1\" stroke-dasharray=\".1\">{}</text>",
                words(1_000)
            ),
        ),
    ]
}

/// 爆弾の例は、既定の上限の内で木ができる（計画の表では断ってもよいものも、この大きさなら断らない）。
#[test]
fn text_bombs_are_built_within_estimates() {
    let set = Arc::new(noto());
    for (name, body) in bombs() {
        let (src, set) = (svg(&body), Arc::clone(&set));
        let (out, heap) = on_small_stack(move || {
            let opts = ParseOptions { style: STYLE, ..ParseOptions::DEFAULT };
            measure(|| text_ops_limited(src.as_bytes(), &Resources::with_fonts(&set), &opts))
        });
        assert_eq!(out.check, Check::Ok, "{name}");
        assert_stage_heap(&heap, &out, name);
        assert!(out.reached, "{name}：断った");
    }
}

/// `tests/svg/` と `corpus/` の、文字のある SVG。名前の順。
fn documents_with_text() -> Vec<(String, Vec<u8>)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut stack = vec![root.join("tests/svg"), root.join("corpus")];
    let mut out = Vec::new();
    while let Some(dir) = stack.pop() {
        for p in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "svg") {
                let b = std::fs::read(&p).unwrap();
                if b.windows(5).any(|w| w == b"<text") {
                    out.push((p.strip_prefix(&root).unwrap().display().to_string(), b));
                }
            }
        }
    }
    out.sort();
    out
}

/// 照合の集まりの、文字のある SVG を全部、試験の書体で木にする。上限で断るものはない（木ができないのは、
/// まだ描かない機能のあるもの）。
#[test]
fn comparison_documents_with_text_are_built() {
    let set = Arc::new(noto());
    let files = documents_with_text();
    let (n, mut reached) = (files.len(), 0usize);
    for (name, src) in files {
        let set = Arc::clone(&set);
        let shown = name.clone();
        let (out, heap) = on_small_stack(move || {
            let opts = ParseOptions { style: STYLE, ..ParseOptions::DEFAULT };
            let res = sumie::fuzzing::fuzz_resources().and_fonts(&set);
            let e = sumie::parse(&src, &opts, &Never).and_then(|d| d.estimate_build(&res, &Never).map(drop));
            assert!(!matches!(e, Err(Error::Limit(_))), "{shown}：{e:?}");
            measure(|| text_ops_limited(&src, &res, &opts))
        });
        assert_eq!(out.check, Check::Ok, "{name}");
        assert_stage_heap(&heap, &out, &name);
        reached += usize::from(out.reached);
    }
    eprintln!("照合の集まり：木ができた {reached}/{n}");
    assert!(n > 600 && reached * 2 > n, "木ができた {reached}/{n}");
}

/// `left` 回読まれたあとから立つ中止の印（`tests/cancel.rs` と同じ）。
struct From {
    left: AtomicU32,
    after: AtomicU32,
}

impl From {
    fn new(left: u32) -> From {
        From { left: AtomicU32::new(left), after: AtomicU32::new(0) }
    }
}

impl Cancel for From {
    fn cancelled(&self) -> bool {
        if self.left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok() {
            return false;
        }
        self.after.fetch_add(1, Ordering::Relaxed);
        true
    }
}

/// 覚えた組み方の使い回し：まとまりになりうる字（合字・カーニング）の `text` を、置き方・要素の切れ目・倍率・値を変えて 1 つの文書に並べても、
/// 箱は 1 つずつの文書と同じ（前の `text` の組み方が、違う置き方の `text` に漏れない）。
#[test]
fn remembered_shapes_do_not_leak_between_texts() {
    let shapes = [
        "<text y=\"20\">fi</text>",
        "<text x=\"5 20\" y=\"20\">fi</text>",
        "<text x=\"5\" y=\"20\">fi</text>",
        "<text y=\"20 24\">fi</text>",
        "<text y=\"20\" dx=\"0 3\">fi</text>",
        "<text y=\"20\" dx=\"0 0\">fi</text>",
        "<text y=\"20\" rotate=\"0 10\">fi</text>",
        "<text y=\"20\" rotate=\"10\">fi</text>",
        "<text y=\"20\">f<tspan>i</tspan></text>",
        "<text y=\"20\">f<tspan x=\"5\">i</tspan></text>",
        "<text y=\"20\">f<tspan dy=\"0\">i</tspan></text>",
        "<text y=\"20\">f<tspan font-weight=\"700\">i</tspan></text>",
        "<text y=\"20\">f<tspan fill=\"red\">i</tspan></text>",
        "<text y=\"20\" letter-spacing=\"2\">fi</text>",
        "<text y=\"20\" letter-spacing=\"0\">fi</text>",
        "<text y=\"20\" textLength=\"40\">fi</text>",
        "<text y=\"20\" textLength=\"40\" lengthAdjust=\"spacingAndGlyphs\">fi</text>",
        "<text y=\"20\" style=\"font-variant-ligatures:none\">fi</text>",
        "<text y=\"20\" style=\"font-kerning:none\">fi</text>",
        "<text y=\"20\" style=\"font-feature-settings:'liga' 0\">fi</text>",
        "<text y=\"20\" text-rendering=\"geometricPrecision\">fi</text>",
        "<text y=\"20\" font-size=\"21\">fi</text>",
        "<text y=\"20\" transform=\"scale(2)\">fi</text>",
        "<text y=\"20\" transform=\"scale(2)\">f<tspan>i</tspan></text>",
        "<text y=\"20\" transform=\"scale(2)\" x=\"5 20\">fi</text>",
        "<text y=\"20\">AVf</text>",
        "<text y=\"20\">A<tspan>V</tspan>f</text>",
        "<text y=\"20\">f</text>",
        "<text y=\"20\">i</text>",
    ];
    let names = ["NotoSerif-Regular", "SourceSansPro-Regular", "Amiri-Regular", "Yellowtail-Regular"];
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg");
    let files: Vec<Vec<u8>> = names.iter().map(|n| std::fs::read(format!("{dir}/{n}.ttf")).unwrap()).collect();
    let set = font_set(&files);
    let boxes = |body: &str| {
        let source = svg(body);
        let doc = sumie::parse(source.as_bytes(), &ParseOptions::DEFAULT, &Never).unwrap();
        let mut seen = Vec::new();
        text_boxes(&doc, &set, &mut |b| seen.push((b.bounds, b.advance))).unwrap();
        seen
    };
    for family in ["Noto Serif", "Source Sans Pro", "Amiri", "Yellowtail"] {
        let group = |body: &str| format!("<g font-family=\"{family}\" font-size=\"20\">{body}</g>");
        let one = |t: &&str| match boxes(&group(t))[..] {
            [b @ (Some(_), _)] => b,
            ref b => panic!("{family} の {t}：{b:?}"),
        };
        let alone: Vec<_> = shapes.iter().map(one).collect();
        assert_eq!(boxes(&group(&shapes.concat())), alone, "{family}");
        // 逆の順と、2 度ずつ
        let back: String = shapes.iter().rev().flat_map(|t| [*t, *t]).collect();
        let twice: Vec<_> = alone.iter().rev().flat_map(|b| [*b, *b]).collect();
        assert_eq!(boxes(&group(&back)), twice, "{family}：逆の順");
    }
}

/// 文字の見積もりと木を作る段は、印が立てばすぐ `Cancelled` を返し、印を読み直さず、確保をすべて返す。組版の間も、払った手間が
/// `CANCEL_INTERVAL`（2¹⁶）の倍数を越えるたびに印を読む（1 度に払う手間が 2¹⁶ 未満なのは `text_ops` が見る）。
#[test]
fn text_stages_stop_when_cancelled() {
    let set = noto();
    let res = Resources::with_fonts(&set);
    let parts = bombs();
    let body: String =
        ["長い文", "見つからない字", "倍率の違う use", "字ごとに違う rotate", "可変の書体の、大きさの違う tspan"]
            .iter()
            .map(|n| parts.iter().find(|p| p.0 == *n).unwrap().1.as_str())
            .collect();
    let src = svg(&body);
    let d = sumie::parse(src.as_bytes(), &ParseOptions { style: STYLE, ..ParseOptions::DEFAULT }, &Never).unwrap();
    let work = d.estimate_build(&res, &Never).unwrap().work;
    type Run<'a> = &'a dyn Fn(&dyn Cancel) -> Result<(), Error>;
    // 返す手間は、木を作る段の全体（中で走らせる見積もりと、本体）。見積もりの段が払うのは、その半分ほど
    let stages: [(&str, u64, Run<'_>); 2] = [
        ("見積もり", work / 2, &|c| d.estimate_build(&res, c).map(drop)),
        ("木を作る段", work, &|c| d.build(&res, c).map(drop)),
    ];
    for (name, work, run) in stages {
        let whole = From::new(u32::MAX);
        run(&whole).unwrap();
        let polls = u32::MAX - whole.left.load(Ordering::Relaxed);
        assert!(polls > 20, "{name}：印を読んだ回数 {polls}");
        // 手間のほとんどは文字を組む分なので、払った量に近い
        assert!(u64::from(polls) << 17 > work, "{name}：手間 {work} で、印を読んだ回数 {polls}");
        for at in (0..polls).step_by((polls / 24).max(1) as usize) {
            let flag = From::new(at);
            let (r, heap) = measure(|| run(&flag));
            assert!(matches!(r, Err(Error::Cancelled)), "{name} {at}/{polls}：{r:?}");
            assert_eq!(flag.after.load(Ordering::Relaxed), 1, "{name} {at}：立ってから読み直した");
            assert_eq!(heap.current, 0, "{name} {at}：返していない確保");
        }
    }
}
